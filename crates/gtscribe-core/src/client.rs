//! The paired `/down` + `/up` recognition session.

use crate::control::{CancelToken, Control, Emitter, POLL};
use crate::error::{Error, Result};
use crate::http::{Conn, Endpoint, Proxy, Timeouts};
use crate::wire::{self, BYTES_PER_SECOND, CHUNK_BYTES, END_FRAME};
use std::io::{self, Read};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::time::{Duration, Instant};

/// Which HTTP response carried the completed result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Up,
    Down,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Up => "up",
            Channel::Down => "down",
        }
    }
}

/// A completed recognition.
#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    /// Committed text. Can legitimately be empty (for example on silence).
    pub text: String,
    pub channel: Channel,
    /// Which profile produced it: 0 for [`Options::profile`], `n` for
    /// `Options::fallback_profiles[n - 1]`. Anything but 0 means the service
    /// no longer accepts the primary profile (see `docs/api-drift.md`).
    pub profile: usize,
    /// The stretches of speech `text` is made of (its segments' texts joined
    /// with spaces), with their place in the audio, the service's confidence
    /// and its other readings. See [`Transcript::pauses`].
    pub segments: Vec<wire::Segment>,
}

impl Transcript {
    /// The silence after each whitespace-separated word of `text`, in
    /// seconds: after the last word of a segment, the gap before the next
    /// segment starts; 0 after every other word. The service closes a
    /// segment where the speaker pauses, so these are the pauses in the
    /// speech, placed on the right words whatever the speed the audio was
    /// sent at. Made for punctuation (`gtscribe_auto::auto_format_timed`).
    pub fn pauses(&self) -> Vec<f32> {
        let mut out = Vec::new();
        for (i, segment) in self.segments.iter().enumerate() {
            let words = segment.text.split_whitespace().count();
            out.extend(std::iter::repeat_n(0.0, words));
            let gap = match (segment.end, self.segments.get(i + 1).and_then(|n| n.start)) {
                (Some(end), Some(next)) => next.saturating_sub(end).as_secs_f32(),
                _ => 0.0,
            };
            if let (Some(last), true) = (out.last_mut(), words > 0) {
                *last = gap;
            }
        }
        out
    }

    /// The service's confidence in the whole text: the segments'
    /// confidences weighted by their length in words. `None` when no
    /// segment carries one.
    pub fn confidence(&self) -> Option<f32> {
        let (mut sum, mut words) = (0.0f32, 0usize);
        for s in &self.segments {
            if let Some(c) = s.confidence {
                let n = s.text.split_whitespace().count();
                sum += c * n as f32;
                words += n;
            }
        }
        (words > 0).then(|| sum / words as f32)
    }
}

/// `s` as a JSON string, quotes included.
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Transcript {
    /// The segments as a JSON array: `start_s` and `end_s` in seconds of
    /// audio, `confidence`, `text` and `alternatives` (`text`,
    /// `confidence`); `null` for what the service did not give.
    pub fn segments_json(&self) -> String {
        let seconds = |d: Option<Duration>| d.map_or("null".to_owned(), |d| format!("{:.2}", d.as_secs_f64()));
        let number = |c: Option<f32>| c.map_or("null".to_owned(), |c| format!("{c:.3}"));
        let items: Vec<String> = self
            .segments
            .iter()
            .map(|s| {
                let others: Vec<String> = s
                    .alternatives
                    .iter()
                    .map(|a| format!("{{\"text\": {}, \"confidence\": {}}}", json_string(&a.text), number(a.confidence)))
                    .collect();
                format!(
                    "{{\"start_s\": {}, \"end_s\": {}, \"confidence\": {}, \"text\": {}, \"alternatives\": [{}]}}",
                    seconds(s.start),
                    seconds(s.end),
                    number(s.confidence),
                    json_string(&s.text),
                    others.join(", ")
                )
            })
            .collect();
        format!("[{}]", items.join(", "))
    }

    /// The whole result as one JSON object: `text`, `confidence` (or
    /// `null`), `channel` and `segments` (as [`Transcript::segments_json`]).
    /// This is what the C, Java and .NET interfaces return as "details".
    pub fn to_json(&self) -> String {
        format!(
            "{{\"text\": {}, \"confidence\": {}, \"channel\": \"{}\", \"segments\": {}}}",
            json_string(&self.text),
            self.confidence().map_or("null".to_owned(), |c| format!("{c:.3}")),
            self.channel.as_str(),
            self.segments_json()
        )
    }
}

/// A raw record of one session, for diagnosing a change in the service.
/// The byte buffers are capped at [`Capture::LIMIT`] each.
#[derive(Debug, Default, Clone)]
pub struct Capture {
    /// The `/up` request body exactly as sent (it contains the audio).
    pub up_request: Vec<u8>,
    pub up_status: Option<u16>,
    pub up_response: Vec<u8>,
    pub down_status: Option<u16>,
    pub down_response: Vec<u8>,
    /// Response fields the decoder did not use: (level, number, wire type).
    pub unused_fields: std::collections::BTreeSet<(u8, u32, u8)>,
    /// How many sessions were started (more than one means a retry).
    pub attempts: u32,
    /// Why each earlier session was given up and started again (failure
    /// class and message), oldest first.
    pub retried_after: Vec<String>,
    /// For TLS connections: whether each one resumed an earlier TLS
    /// session (no certificate verification) or made a full handshake.
    pub down_tls_resumed: Option<bool>,
    pub up_tls_resumed: Option<bool>,
    /// The `/down` connection was opened ahead of time by [`preconnect`].
    pub down_preconnected: bool,
    /// The `/up` connection was opened ahead of time by [`preconnect`].
    pub up_preconnected: bool,
    /// When the first audio frame of the last session was sent: the zero of
    /// audio time for paced input, to line partial results up with speech.
    pub audio_started: Option<Instant>,
}

impl Capture {
    pub const LIMIT: usize = 8 << 20;

    fn push(buf: &mut Vec<u8>, data: &[u8]) {
        let room = Self::LIMIT.saturating_sub(buf.len());
        buf.extend_from_slice(&data[..data.len().min(room)]);
    }
}

type Shared = Option<std::sync::Arc<std::sync::Mutex<Capture>>>;

fn with_capture(c: &Shared, f: impl FnOnce(&mut Capture)) {
    if let Some(c) = c {
        f(&mut c.lock().unwrap_or_else(|p| p.into_inner()));
    }
}

/// Copies everything read from a response body into the capture.
struct Tee<'a, R> {
    inner: R,
    capture: &'a Shared,
    down: bool,
    /// Told about every byte that arrives, as a sign the session is alive.
    heard: Option<&'a Heard>,
}

/// When `/down` last delivered anything.
struct Heard {
    since: Instant,
    last_ms: std::sync::atomic::AtomicU64,
}

impl Heard {
    fn new() -> Self {
        Heard { since: Instant::now(), last_ms: std::sync::atomic::AtomicU64::new(u64::MAX) }
    }

    fn now(&self) {
        self.last_ms.store(self.since.elapsed().as_millis() as u64, std::sync::atomic::Ordering::Relaxed);
    }

    /// Did anything arrive within the last `window`?
    fn within(&self, window: Duration) -> bool {
        let last = self.last_ms.load(std::sync::atomic::Ordering::Relaxed);
        last != u64::MAX && (self.since.elapsed().as_millis() as u64).saturating_sub(last) < window.as_millis() as u64
    }
}

impl<R: Read> Read for Tee<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let (Some(heard), true) = (self.heard, n > 0) {
            heard.now();
        }
        with_capture(self.capture, |c| Capture::push(if self.down { &mut c.down_response } else { &mut c.up_response }, &buf[..n]));
        Ok(n)
    }
}

/// The final text and its segments.
type Decoded = (String, Vec<wire::Segment>);

fn decode(src: &mut dyn Read, opts: &Options, emitter: &Emitter<'_>) -> Result<Decoded> {
    let capture = &opts.capture;
    let mut decoder = wire::ResultDecoder::new();
    decoder.settled_words = opts.settled_words.clone();
    decoder.audio_micros = opts.audio_micros.clone();
    let r = wire::read_results_into(src, &mut decoder, &mut |t| emitter.emit(t));
    with_capture(capture, |c| c.unused_fields.extend(decoder.unused_fields.iter().copied()));
    r.map(|text| (text, std::mem::take(&mut decoder.segments)))
}

/// Session settings. `Options::default()` matches the reference client.
#[derive(Clone, Debug)]
pub struct Options {
    /// Overall deadline for the whole session.
    pub timeout: Option<Duration>,
    /// Cancels the session when triggered from any thread.
    pub cancel: CancelToken,
    pub proxy: Proxy,
    /// TCP connect timeout per connection (reference: 8 s).
    pub connect_timeout: Duration,
    /// Socket read/write timeout (reference: 18 s).
    pub read_timeout: Duration,
    /// Wait for the `/down` request to be sent (reference: 10 s).
    pub startup_timeout: Duration,
    /// Wait for `/down` completion after an empty `/up` response (reference: 22 s).
    pub completion_timeout: Duration,
    /// How many times to start over with a fresh session when the connection
    /// is dropped before any result was delivered. Audio already sent is
    /// replayed, so nothing is lost or duplicated. Default 2; 0 disables.
    pub retries: u32,
    /// How long `/down` may stay silent after audio has started flowing
    /// before the session is considered lost and restarted (default 5 s;
    /// it normally answers within half a second).
    pub down_ready_timeout: Duration,
    /// Silence sent after the last audio, before the end marker. The
    /// recognizer drops a short utterance when the audio stops right after
    /// the last word; see docs/accuracy.md for the measurements behind the
    /// default. Nothing is added when no audio was sent. Zero disables.
    pub trailing_silence: Duration,
    /// When set, it holds, each time the partial callback runs, how many
    /// words at the start of that partial the service marks as settled
    /// (they rarely change again; the words after them often do). An
    /// application can show the two parts differently.
    pub settled_words: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    /// When set, it holds, each time the partial callback runs, how far into
    /// the audio that partial reaches, in microseconds from the first
    /// sample. With audio sent as it is spoken, the time since the first
    /// sample went out minus this is how far recognition is behind the
    /// speaker.
    pub audio_micros: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// When set, the raw exchange is recorded here (see [`Capture`]).
    pub capture: Option<std::sync::Arc<std::sync::Mutex<Capture>>>,
    /// Configuration values and request paths (locale, client metadata...).
    pub profile: wire::Profile,
    /// Profiles tried in order when the service rejects the one before in a
    /// way that points at a change on its side (HTTP 4xx, rejected status,
    /// framing or protobuf errors) and nothing has been delivered to the app
    /// yet. The audio is replayed. Empty by default.
    pub fallback_profiles: Vec<wire::Profile>,
    pub endpoint: Endpoint,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            timeout: None,
            cancel: CancelToken::new(),
            proxy: Proxy::FromEnv,
            connect_timeout: Duration::from_secs(8),
            read_timeout: Duration::from_secs(18),
            startup_timeout: Duration::from_secs(10),
            completion_timeout: Duration::from_secs(22),
            retries: 2,
            down_ready_timeout: Duration::from_secs(5),
            trailing_silence: Duration::from_millis(500),
            settled_words: None,
            audio_micros: None,
            capture: None,
            profile: wire::Profile::default(),
            fallback_profiles: Vec::new(),
            endpoint: Endpoint::default(),
        }
    }
}

fn uuid_v4() -> Result<[u8; 16]> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| Error::Io(io::Error::other(e.to_string())))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    Ok(b)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A dashed, lowercase UUID v4 string.
pub fn new_request_id() -> Result<String> {
    let h = hex(&uuid_v4()?);
    Ok(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

// ------------------------------------------------------------ PCM sources

trait PcmSource {
    /// Next nonempty, even-length chunk of at most `CHUNK_BYTES`; `None` at EOF.
    fn next_chunk(&mut self, control: &Control) -> Result<Option<Vec<u8>>>;
}

/// Adds silence after the last audio of `inner` ([`Options::trailing_silence`]).
struct Padded<'a> {
    inner: &'a mut dyn PcmSource,
    /// Bytes of silence still to send once `inner` has ended.
    left: usize,
    heard: bool,
    ended: bool,
}

impl<'a> Padded<'a> {
    fn new(inner: &'a mut dyn PcmSource, silence: Duration) -> Self {
        let samples = (silence.as_secs_f64() * 16_000.0).round() as usize;
        Padded { inner, left: samples.min(16_000 * 30) * 2, heard: false, ended: false }
    }
}

impl PcmSource for Padded<'_> {
    fn next_chunk(&mut self, control: &Control) -> Result<Option<Vec<u8>>> {
        if !self.ended {
            match self.inner.next_chunk(control)? {
                Some(chunk) => {
                    self.heard = true;
                    return Ok(Some(chunk));
                }
                None => self.ended = true,
            }
        }
        if !self.heard || self.left == 0 {
            return Ok(None);
        }
        control.check()?;
        let n = self.left.min(CHUNK_BYTES);
        self.left -= n;
        Ok(Some(vec![0; n]))
    }
}

struct ReaderSource<R>(R);

fn read_some<R: Read>(r: &mut R, buf: &mut [u8]) -> Result<usize> {
    loop {
        match r.read(buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Io(e)),
            Ok(n) => return Ok(n),
        }
    }
}

impl<R: Read> PcmSource for ReaderSource<R> {
    fn next_chunk(&mut self, control: &Control) -> Result<Option<Vec<u8>>> {
        control.check()?;
        let mut buf = vec![0u8; CHUNK_BYTES];
        let mut n = read_some(&mut self.0, &mut buf)?;
        if n == 0 {
            return Ok(None);
        }
        // A pipe can return an odd short read even when the whole stream is valid.
        if n % 2 == 1 {
            let mut extra = [0u8; 1];
            if read_some(&mut self.0, &mut extra)? == 0 {
                return Err(Error::protocol("PCM input ends in half a 16-bit sample"));
            }
            if n == buf.len() {
                buf.push(0);
            }
            buf[n] = extra[0];
            n += 1;
        }
        buf.truncate(n);
        control.check()?;
        Ok(Some(buf))
    }
}

struct ChannelSource {
    rx: Receiver<Vec<u8>>,
    pending: Vec<u8>,
    closed: bool,
}

impl PcmSource for ChannelSource {
    fn next_chunk(&mut self, control: &Control) -> Result<Option<Vec<u8>>> {
        loop {
            control.check()?;
            // Drain whatever is already queued without blocking.
            while !self.closed && self.pending.len() < CHUNK_BYTES {
                match self.rx.try_recv() {
                    Ok(v) => self.pending.extend_from_slice(&v),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => self.closed = true,
                }
            }
            let take = self.pending.len().min(CHUNK_BYTES) & !1;
            if take > 0 {
                let rest = self.pending.split_off(take);
                return Ok(Some(std::mem::replace(&mut self.pending, rest)));
            }
            if self.closed {
                return match self.pending.len() {
                    0 => Ok(None),
                    _ => Err(Error::protocol("PCM input ends in half a 16-bit sample")),
                };
            }
            match self.rx.recv_timeout(POLL) {
                Ok(v) => self.pending.extend_from_slice(&v),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => self.closed = true,
            }
        }
    }
}

/// Keep the audio handed to the network until results start arriving, so a
/// session dropped at startup can be replayed on a fresh connection.
const REPLAY_LIMIT: usize = 60 * BYTES_PER_SECOND as usize;

#[derive(Default)]
struct Replay {
    chunks: Vec<Vec<u8>>,
    bytes: usize,
    next: usize,
    overflowed: bool,
}

struct ReplaySource<'a, 'e> {
    inner: &'a mut dyn PcmSource,
    replay: &'a mut Replay,
    emitter: &'a Emitter<'e>,
}

impl PcmSource for ReplaySource<'_, '_> {
    fn next_chunk(&mut self, control: &Control) -> Result<Option<Vec<u8>>> {
        let r = &mut *self.replay;
        // Once the app has seen a result a retry is ruled out, so the copy
        // of the audio is no longer needed: free it and stop keeping one.
        if !r.overflowed && r.next == r.chunks.len() && self.emitter.emitted() {
            r.overflowed = true;
            r.chunks = Vec::new();
            r.next = 0;
        }
        if r.next < r.chunks.len() {
            r.next += 1;
            return Ok(Some(r.chunks[r.next - 1].clone()));
        }
        let chunk = self.inner.next_chunk(control)?;
        if let Some(c) = &chunk {
            if !r.overflowed && r.bytes + c.len() <= REPLAY_LIMIT {
                r.bytes += c.len();
                r.chunks.push(c.clone());
                r.next = r.chunks.len();
            } else {
                r.overflowed = true;
                r.chunks = Vec::new();
                r.next = 0;
            }
        }
        Ok(chunk)
    }
}

/// Build the complete `/up` body for `source` (offline; for inspection/tests).
pub fn build_request<R: Read>(source: R, request_id: &str) -> Result<Vec<u8>> {
    let control = Control::new(CancelToken::new(), None);
    let mut src = ReaderSource(source);
    let mut out = wire::upload_prefix(request_id);
    while let Some(pcm) = src.next_chunk(&control)? {
        out.extend_from_slice(&wire::audio_frame(&pcm)?);
    }
    out.extend_from_slice(&END_FRAME);
    Ok(out)
}

// ------------------------------------------------------------ the session

fn request_head(path: &str, pair: &str, host: &str, tail: &str) -> String {
    format!(
        "POST {path}?pair={pair} HTTP/1.1\r\nHost: {host}\r\nAccept-Encoding: identity\r\n\
         Content-Type: application/octet-stream\r\nCache-Control: no-cache, no-store\r\n{tail}\r\n\r\n"
    )
}

/// Progress of the `/down` request, shared with the uploading side.
const DOWN_PENDING: u8 = 0;
const DOWN_READY: u8 = 1;
const DOWN_DROPPED: u8 = 2;
const DOWN_FAILED: u8 = 3;

fn download(
    opts: &Options,
    control: &Control,
    emitter: &Emitter<'_>,
    pair: &str,
    sent: mpsc::Sender<()>,
    state: &std::sync::atomic::AtomicU8,
    heard: &Heard,
) -> Result<Decoded> {
    let t = Timeouts { connect: opts.connect_timeout, read: opts.read_timeout };
    let mut conn = Conn::open(&opts.endpoint, &opts.proxy, control, &t)?;
    with_capture(&opts.capture, |c| (c.down_tls_resumed, c.down_preconnected) = (conn.resumed, conn.preconnected));
    conn.send(request_head(&opts.profile.down_path, pair, &opts.endpoint.host, "Content-Length: 0").as_bytes())?;
    // Signal after sending the empty request, before waiting for a response.
    let _ = sent.send(());
    drop(sent);
    let head = conn.read_head()?;
    with_capture(&opts.capture, |c| c.down_status = Some(head.status));
    if head.status != 200 {
        return Err(Error::Http { route: "down", status: head.status });
    }
    state.store(DOWN_READY, std::sync::atomic::Ordering::SeqCst);
    decode(&mut Tee { inner: conn.body(&head), capture: &opts.capture, down: true, heard: Some(heard) }, opts, emitter)
}

/// `replayed` bytes are audio being re-sent after a retry: they go out at
/// once and pacing resumes after them.
fn upload(
    conn: &mut Conn,
    source: &mut dyn PcmSource,
    paced: bool,
    replayed: u64,
    control: &Control,
    opts: &Options,
    session_lost: &dyn Fn(Option<Instant>) -> Option<Error>,
) -> Result<()> {
    let capture = &opts.capture;
    let prefix = wire::upload_prefix_for(&opts.profile, &new_request_id()?);
    with_capture(capture, |c| Capture::push(&mut c.up_request, &prefix));
    conn.send_chunk(&prefix)?;
    let start = Instant::now();
    let mut sent: u64 = 0;
    let pace = |sent: u64| -> Result<()> {
        if paced && sent > replayed {
            let due = start + Duration::from_micros((sent - replayed) * 1_000_000 / BYTES_PER_SECOND);
            control.wait(due.saturating_duration_since(Instant::now()))?;
        }
        Ok(())
    };
    let mut first_audio: Option<Instant> = None;
    while let Some(pcm) = source.next_chunk(control)? {
        pace(sent)?;
        // Stop early if the other connection shows this session is lost,
        // rather than sending audio nobody is listening to.
        if let Some(e) = session_lost(first_audio) {
            return Err(e);
        }
        if first_audio.is_none() {
            let now = Instant::now();
            first_audio = Some(now);
            with_capture(capture, |c| c.audio_started = Some(now));
        }
        let frame = wire::audio_frame(&pcm)?;
        with_capture(capture, |c| Capture::push(&mut c.up_request, &frame));
        conn.send_chunk(&frame)?;
        sent += pcm.len() as u64;
    }
    pace(sent)?;
    control.check()?;
    with_capture(capture, |c| Capture::push(&mut c.up_request, &END_FRAME));
    conn.send_chunk(&END_FRAME)?;
    conn.send(b"0\r\n\r\n")
}

/// Marks the error raised when `/down` shows the session cannot succeed.
const LOST: &str = "session lost";

/// Where an attempt failed, which decides whether starting over is safe.
enum Failed {
    /// The audio source or the caller (bad PCM, cancel, deadline, ...).
    Local(Error),
    /// The network or the server.
    Remote(Error),
}

fn dropped(e: &Error) -> bool {
    match e {
        // A server-side failure at the end of a session that produced nothing.
        Error::Http { route: "up", status } => (500..600).contains(status),
        // No connection was made, e.g. while a phone changes networks.
        Error::Io(e) if crate::error::connect_failed(e) => true,
        Error::Io(e) => matches!(
            e.kind(),
            io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::UnexpectedEof
        ),
        Error::Protocol(m) => {
            m.contains("connection closed before HTTP response") || m.contains("EOF before completion") || m.contains(LOST)
        }
        _ => false,
    }
}

/// A failure that suggests the service no longer accepts this profile, as
/// opposed to a network problem or a server having a bad moment.
fn profile_rejected(e: &Error) -> bool {
    match e {
        Error::Http { status, .. } => (400..500).contains(status),
        e => matches!(e.drift_class(), "rejected-status" | "framing" | "protobuf"),
    }
}

fn run(source: &mut dyn PcmSource, paced: bool, opts: &Options, on_partial: Box<dyn FnMut(&str) + Send + '_>) -> Result<Transcript> {
    if opts.timeout.is_some_and(|t| t.is_zero()) {
        return Err(Error::protocol("timeout must be positive"));
    }
    let control = Control::new(opts.cancel.clone(), opts.timeout);
    control.check()?;
    let emitter = Emitter::new(control.clone(), on_partial);
    let trailing = opts.profile.trailing_silence.unwrap_or(opts.trailing_silence);
    let source: &mut dyn PcmSource = &mut Padded::new(source, trailing);
    let mut replay = Replay::default();
    let mut attempt = 0;
    let mut profile = 0;
    let mut fallback: Option<Options> = None;
    let mut first = true;
    let result = loop {
        let replayed = replay.bytes as u64;
        replay.next = 0;
        let mut src = ReplaySource { inner: source, replay: &mut replay, emitter: &emitter };
        let active = fallback.as_ref().unwrap_or(opts);
        let outcome = attempt_once(&mut src, paced, replayed, active, &control, &emitter, first);
        first = false;
        match outcome {
            Ok(t) => break Ok(Transcript { profile, ..t }),
            Err(Failed::Local(e)) => break Err(e),
            Err(Failed::Remote(e)) => {
                if let Some(abort) = control.aborted() {
                    break Err(abort);
                }
                // Starting over is safe only if the app has seen nothing yet
                // and every byte sent so far can be sent again.
                let replayable = !emitter.emitted() && !replay.overflowed && control.check().is_ok();
                let note = |e: &Error| with_capture(&opts.capture, |c| c.retried_after.push(format!("{}: {e}", e.drift_class())));
                if replayable && profile < opts.fallback_profiles.len() && profile_rejected(&e) {
                    note(&e);
                    fallback = Some(Options { profile: opts.fallback_profiles[profile].clone(), ..opts.clone() });
                    profile += 1;
                    attempt = 0;
                    continue;
                }
                if !(replayable && dropped(&e)) || attempt >= opts.retries {
                    break Err(e);
                }
                note(&e);
                attempt += 1;
                // A failed connect gets longer for the network to settle.
                let pause = if matches!(&e, Error::Io(io) if crate::error::connect_failed(io)) { 500 } else { 100 };
                if let Err(e) = control.wait(Duration::from_millis(pause * u64::from(attempt))) {
                    break Err(e);
                }
            }
        }
    };
    control.finish();
    result
}

fn attempt_once(
    source: &mut dyn PcmSource,
    paced: bool,
    replayed: u64,
    opts: &Options,
    control: &Control,
    emitter: &Emitter<'_>,
    first: bool,
) -> std::result::Result<Transcript, Failed> {
    let pair = hex(&uuid_v4().map_err(Failed::Local)?);
    // Each attempt records from scratch; only the count carries over.
    with_capture(&opts.capture, |c| {
        *c = Capture { attempts: c.attempts + 1, retried_after: std::mem::take(&mut c.retried_after), ..Capture::default() };
    });
    let t = Timeouts { connect: opts.connect_timeout, read: opts.read_timeout };
    // Cancel and deadline always win over whatever low-level error they caused.
    let remote = |e: Error| match control.aborted() {
        Some(a) => Failed::Local(a),
        None => Failed::Remote(e),
    };

    let down_state = std::sync::atomic::AtomicU8::new(DOWN_PENDING);
    let down_state = &down_state;
    let heard = Heard::new();
    let heard = &heard;

    std::thread::scope(|scope| {
        let (sent_tx, sent_rx) = mpsc::channel::<()>();
        let (result_tx, result_rx) = mpsc::channel::<Result<Decoded>>();
        {
            let pair = pair.as_str();
            scope.spawn(move || {
                let r = download(opts, control, emitter, pair, sent_tx, down_state, heard);
                if let Err(e) = &r {
                    // An HTTP error on /down still lets the result arrive on
                    // /up; a dropped connection does not.
                    let lost = dropped(e) && down_state.load(std::sync::atomic::Ordering::SeqCst) == DOWN_PENDING;
                    down_state.store(if lost { DOWN_DROPPED } else { DOWN_FAILED }, std::sync::atomic::Ordering::SeqCst);
                }
                let _ = result_tx.send(r.map_err(|e| e.on_route("down")));
            });
        }
        let session_lost = |first_audio: Option<Instant>| -> Option<Error> {
            if emitter.emitted() {
                return None;
            }
            match down_state.load(std::sync::atomic::Ordering::SeqCst) {
                DOWN_DROPPED => Some(Error::protocol(format!("{LOST}: /down was closed before answering"))),
                DOWN_PENDING if first_audio.is_some_and(|t| t.elapsed() > opts.down_ready_timeout) => {
                    Some(Error::protocol(format!("{LOST}: no answer on /down after audio started")))
                }
                _ => None,
            }
        };
        // Open /up at the same time: TCP and TLS setup for both connections
        // overlap instead of running one after the other.
        let (up_conn_tx, up_conn_rx) = mpsc::channel::<Result<Conn>>();
        {
            let t = &t;
            scope.spawn(move || {
                let _ = up_conn_tx.send(Conn::open(&opts.endpoint, &opts.proxy, control, t));
            });
        }
        let mut body = || -> std::result::Result<Transcript, Failed> {
            if first {
                control.start().map_err(Failed::Local)?;
            }
            let started = Instant::now();
            loop {
                match sent_rx.recv_timeout(POLL) {
                    Ok(()) => break,
                    Err(RecvTimeoutError::Timeout) => {
                        control.check().map_err(Failed::Local)?;
                        if started.elapsed() >= opts.startup_timeout {
                            return Err(remote(Error::Timeout("download request startup exceeded its limit".into())));
                        }
                    }
                    // The download thread failed before its request was sent.
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(remote(match result_rx.recv() {
                            Ok(Err(e)) => e,
                            _ => Error::protocol("download request could not be sent"),
                        }));
                    }
                }
            }
            // A download error after request transmission need not invalidate upload.
            control.check().map_err(Failed::Local)?;
            let up = |e: Error| remote(e.on_route("up"));
            // The /up connection was opened in parallel with /down; its first
            // bytes are only sent now that the /down request is on the wire.
            let mut conn = match up_conn_rx.recv() {
                Ok(c) => c.map_err(up)?,
                Err(_) => return Err(up(Error::protocol("upload connection thread ended"))),
            };
            with_capture(&opts.capture, |c| (c.up_tls_resumed, c.up_preconnected) = (conn.resumed, conn.preconnected));
            conn.send(request_head(&opts.profile.up_path, &pair, &opts.endpoint.host, "Transfer-Encoding: chunked").as_bytes()).map_err(up)?;
            let mut source_failed = false;
            let mut tracked = Tracked { inner: source, failed: &mut source_failed };
            let uploaded = upload(&mut conn, &mut tracked, paced, replayed, control, opts, &session_lost);
            // The answer on /up comes only once the service has worked through
            // all the audio. For a long recording sent faster than it was
            // spoken that takes longer than the read timeout, while results
            // keep arriving on /down: as long as they do, keep waiting.
            let still_working = |e: &io::Error| {
                matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
                    && heard.within(opts.read_timeout)
                    && control.check().is_ok()
            };
            let head = match uploaded {
                Ok(()) => {
                    loop {
                        match conn.wait_for_data() {
                            Err(e) if still_working(&e) => {}
                            r => break r.map_err(|e| up(e.into()))?,
                        }
                    }
                    conn.read_head().map_err(up)?
                }
                Err(e) if source_failed => return Err(Failed::Local(e)),
                // The server may have answered early (for example 4xx) and
                // closed; prefer reporting its status over the write error.
                Err(e @ Error::Io(_)) => match conn.read_head() {
                    Ok(h) if h.status != 200 => h,
                    _ => return Err(up(e)),
                },
                Err(e) => return Err(up(e)),
            };
            with_capture(&opts.capture, |c| c.up_status = Some(head.status));
            if head.status != 200 {
                return Err(remote(Error::Http { route: "up", status: head.status }));
            }
            let mut body = conn.body(&head);
            let mut first_byte = [0u8; 1];
            let n = loop {
                match body.read(&mut first_byte) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) if still_working(&e) => {}
                    r => break r.map_err(|e| up(e.into()))?,
                }
            };
            if n == 1 {
                with_capture(&opts.capture, |c| Capture::push(&mut c.up_response, &first_byte));
                let mut src = io::Cursor::new(first_byte).chain(Tee { inner: body, capture: &opts.capture, down: false, heard: None });
                let (text, segments) = decode(&mut src, opts, emitter).map_err(up)?;
                control.check().map_err(Failed::Local)?;
                return Ok(Transcript { text, channel: Channel::Up, profile: 0, segments });
            }
            let waiting = Instant::now();
            loop {
                match result_rx.recv_timeout(POLL) {
                    Ok(r) => {
                        let (text, segments) = r.map_err(remote)?;
                        control.check().map_err(Failed::Local)?;
                        return Ok(Transcript { text, channel: Channel::Down, profile: 0, segments });
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        control.check().map_err(Failed::Local)?;
                        if waiting.elapsed() >= opts.completion_timeout {
                            return Err(remote(Error::Timeout("download completion exceeded its limit".into())));
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(remote(Error::protocol("download thread ended without a result")));
                    }
                }
            }
        };
        let result = body();
        // Interrupt this attempt's network reads before the scope joins the worker.
        control.close_sockets();
        result
    })
}

/// Notes whether an upload error came from the audio source rather than the network.
struct Tracked<'a> {
    inner: &'a mut dyn PcmSource,
    failed: &'a mut bool,
}

impl PcmSource for Tracked<'_> {
    fn next_chunk(&mut self, control: &Control) -> Result<Option<Vec<u8>>> {
        let r = self.inner.next_chunk(control);
        *self.failed = r.is_err();
        r
    }
}

/// Open the two connections of the next session ahead of time (TCP, proxy
/// tunnel and TLS handshake), so that the session can send audio at once.
///
/// Call it when a recording is about to start, e.g. when the microphone
/// button is pressed. The next session to the same endpoint through the same
/// proxy takes these connections if they are still open and were opened less
/// than [`PRECONNECT_MAX_IDLE`] ago; otherwise it connects as usual, so
/// calling this is never required and never makes a session fail. Blocks
/// until both connections are open (bounded by `connect_timeout`).
pub fn preconnect(options: &Options) -> Result<()> {
    let t = Timeouts { connect: options.connect_timeout, read: options.read_timeout };
    crate::http::preconnect_with(&options.endpoint, &options.proxy, &t)
}

/// Recognize speech from a blocking PCM reader (file, pipe, socket).
///
/// `paced` sends a file at recording speed; leave it off for sources that
/// already produce audio in real time. `on_partial` receives each full
/// replacement hypothesis. EOF on `source` is the normal "stop": the end
/// marker is sent and the final result awaited.
///
/// Cancellation and the deadline interrupt network waits and paced sleeps,
/// but cannot interrupt a `source.read()` that never returns; for live audio
/// prefer [`StreamingSession`].
pub fn recognize<R: Read>(source: R, paced: bool, options: &Options, on_partial: impl FnMut(&str) + Send) -> Result<Transcript> {
    run(&mut ReaderSource(source), paced, options, Box::new(on_partial))
}

/// Push-style session for live audio: write PCM as it is captured, then
/// [`finish`](Self::finish) to get the transcript or [`cancel`](Self::cancel).
pub struct StreamingSession {
    tx: Option<SyncSender<Vec<u8>>>,
    cancel: CancelToken,
    /// Receives the session thread's result. Not joined: a cancelled or
    /// timed-out session returns even while that thread is stuck in a
    /// system call that closing its sockets does not interrupt.
    worker: Option<Receiver<Result<Transcript>>>,
    deadline: Option<Instant>,
    silence: Option<crate::vad::SilenceDetector>,
    speech_ended: bool,
}

/// How long a cancelled or timed-out [`StreamingSession`] waits for its
/// thread to stop before returning without it.
const ABORT_GRACE: Duration = Duration::from_millis(500);

/// Queue depth, as in the original implementation (64 chunks).
const QUEUE_CHUNKS: usize = 64;

impl StreamingSession {
    /// Open both connections and start streaming in a background thread.
    pub fn start(options: Options, on_partial: impl FnMut(&str) + Send + 'static) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(QUEUE_CHUNKS);
        let cancel = options.cancel.clone();
        let deadline = options.timeout.map(|t| Instant::now() + t);
        let (done_tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("gtscribe-session".into())
            .spawn(move || {
                let mut src = ChannelSource { rx, pending: Vec::new(), closed: false };
                let _ = done_tx.send(run(&mut src, false, &options, Box::new(on_partial)));
            })
            .map_err(Error::Io)?;
        Ok(StreamingSession { tx: Some(tx), cancel, worker: Some(done), deadline, silence: None, speech_ended: false })
    }

    /// The session thread's result. After a cancel or the deadline, waits at
    /// most [`ABORT_GRACE`] for the thread to stop, then reports the abort
    /// without it.
    fn result(&mut self) -> Result<Transcript> {
        let Some(done) = self.worker.take() else { return Err(Error::protocol("session already ended")) };
        let lost = || Error::protocol("session thread panicked");
        loop {
            let abort = if self.cancel.is_cancelled() {
                Some(Error::Cancelled)
            } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
                Some(Error::Timeout("recognition session deadline exceeded".into()))
            } else {
                None
            };
            if let Some(e) = abort {
                return match done.recv_timeout(ABORT_GRACE) {
                    Ok(r) => r,
                    Err(RecvTimeoutError::Timeout) => Err(e),
                    Err(RecvTimeoutError::Disconnected) => Err(lost()),
                };
            }
            match done.recv_timeout(POLL) {
                Ok(r) => return r,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(lost()),
            }
        }
    }

    fn ended(&mut self) -> Error {
        // The worker stopped early; surface its real error.
        self.tx = None;
        match self.result() {
            Err(e) => e,
            Ok(_) => Error::protocol("session already ended"),
        }
    }

    /// Watch the audio level and note when the speaker has stopped: after
    /// speech has been heard and `quiet` of silence follows,
    /// [`speech_ended`](Self::speech_ended) becomes true. The session keeps
    /// running; call [`finish`](Self::finish) when you see it.
    pub fn detect_end_of_speech(&mut self, quiet: Duration) {
        self.silence = Some(crate::vad::SilenceDetector::new(quiet));
        self.speech_ended = false;
    }

    /// True once end-of-speech detection has fired (always false unless
    /// [`detect_end_of_speech`](Self::detect_end_of_speech) was called).
    pub fn speech_ended(&self) -> bool {
        self.speech_ended
    }

    fn listen(&mut self, pcm: &[u8]) {
        if let Some(d) = &mut self.silence {
            self.speech_ended |= d.push(pcm);
        }
    }

    /// Queue PCM (any length; s16le 16 kHz mono). Blocks while the queue is
    /// full, so a stalled network applies back-pressure instead of losing audio.
    pub fn write(&mut self, pcm: &[u8]) -> Result<()> {
        if pcm.is_empty() {
            return Ok(());
        }
        self.listen(pcm);
        let mut item = pcm.to_vec();
        loop {
            let Some(tx) = &self.tx else { return Err(Error::protocol("session already ended")) };
            match tx.try_send(item) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Disconnected(_)) => return Err(self.ended()),
                Err(TrySendError::Full(back)) => {
                    if self.cancel.is_cancelled() || self.deadline.is_some_and(|d| Instant::now() >= d) {
                        return Err(self.ended());
                    }
                    item = back;
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    /// Queue PCM without blocking. Returns `Ok(false)` if the queue is full
    /// (the caller decides whether to drop, retry, or cancel).
    pub fn try_write(&mut self, pcm: &[u8]) -> Result<bool> {
        if pcm.is_empty() {
            return Ok(true);
        }
        let Some(tx) = &self.tx else { return Err(Error::protocol("session already ended")) };
        match tx.try_send(pcm.to_vec()) {
            Ok(()) => {
                self.listen(pcm);
                Ok(true)
            }
            Err(TrySendError::Full(_)) => Ok(false),
            Err(TrySendError::Disconnected(_)) => Err(self.ended()),
        }
    }

    /// A token that cancels this session from any thread.
    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// Abort: close both connections and discard late results.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Normal stop: send the end marker and wait for the final transcript.
    pub fn finish(mut self) -> Result<Transcript> {
        self.tx = None;
        self.result()
    }
}

impl Drop for StreamingSession {
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.cancel.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::dropped;
    use crate::error::{ConnectFailed, Error};
    use std::io;

    #[test]
    fn a_connection_that_cannot_be_made_is_retried_on_every_platform() {
        // Refused, unreachable, timed out or no such host: whatever the kind,
        // and after the route is added to the message.
        for kind in [io::ErrorKind::ConnectionRefused, io::ErrorKind::TimedOut, io::ErrorKind::NotFound, io::ErrorKind::Other] {
            let e = Error::Io(ConnectFailed::io("example.com", 443, &io::Error::new(kind, "x")));
            assert!(dropped(&e), "{e:?}");
            assert!(dropped(&e.on_route("up")), "{kind:?}");
        }
        // Other errors of the same kinds are not connect failures.
        assert!(!dropped(&Error::Io(io::Error::new(io::ErrorKind::TimedOut, "read"))));
        assert!(!dropped(&Error::Io(io::Error::new(io::ErrorKind::NotFound, "file"))));
    }
}
