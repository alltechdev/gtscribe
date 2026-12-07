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
        let seconds = |d: Option<Duration>| {
            d.map_or("null".to_owned(), |d| format!("{:.2}", d.as_secs_f64()))
        };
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
            self.confidence()
                .map_or("null".to_owned(), |c| format!("{c:.3}")),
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
    /// For `/down`: the session's control and read timeout. While audio is
    /// still being sent, a read that times out is not an error: the service
    /// says nothing through a silence, or through speech it makes nothing
    /// of, for as long as that lasts (seen live: 26 s, and the results came
    /// on afterwards), and the read timeout counts from the end of the
    /// upload.
    patience: Option<(&'a Control, Duration)>,
}

/// When `/down` last delivered anything.
struct Heard {
    since: Instant,
    last_ms: std::sync::atomic::AtomicU64,
    /// When the upload ended (`u64::MAX` while audio is still being sent).
    uploaded_ms: std::sync::atomic::AtomicU64,
}

impl Heard {
    fn new() -> Self {
        Heard {
            since: Instant::now(),
            last_ms: std::sync::atomic::AtomicU64::new(u64::MAX),
            uploaded_ms: std::sync::atomic::AtomicU64::new(u64::MAX),
        }
    }

    /// The upload has ended: from now on results are due.
    fn uploaded(&self) {
        self.uploaded_ms.store(
            self.since.elapsed().as_millis() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// Is audio still being sent, or did that end within the last `window`?
    fn sending(&self, window: Duration) -> bool {
        let ended = self.uploaded_ms.load(std::sync::atomic::Ordering::Relaxed);
        ended == u64::MAX
            || (self.since.elapsed().as_millis() as u64).saturating_sub(ended)
                < window.as_millis() as u64
    }

    fn now(&self) {
        self.last_ms.store(
            self.since.elapsed().as_millis() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// Did anything arrive within the last `window`?
    fn within(&self, window: Duration) -> bool {
        let last = self.last_ms.load(std::sync::atomic::Ordering::Relaxed);
        last != u64::MAX
            && (self.since.elapsed().as_millis() as u64).saturating_sub(last)
                < window.as_millis() as u64
    }
}

impl<R: Read> Read for Tee<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = loop {
            match self.inner.read(buf) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) && self.heard.zip(self.patience).is_some_and(
                        |(heard, (control, window))| {
                            heard.sending(window) && control.check().is_ok()
                        },
                    ) => {}
                r => break r?,
            }
        };
        if let (Some(heard), true) = (self.heard, n > 0) {
            heard.now();
        }
        with_capture(self.capture, |c| {
            Capture::push(
                if self.down {
                    &mut c.down_response
                } else {
                    &mut c.up_response
                },
                &buf[..n],
            )
        });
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
    decoder.lead_micros = lead_samples(opts) as u64 * 1_000_000 / 16_000;
    let r = wire::read_results_into(src, &mut decoder, &mut |t| emitter.emit(t));
    with_capture(capture, |c| {
        c.unused_fields
            .extend(decoder.unused_fields.iter().copied())
    });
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
    /// Silence sent before the first audio. A session whose audio begins
    /// in the middle of a phrase has been seen to leave out its first words,
    /// and not to with silence in front; on other material it made no
    /// difference (docs/reliability.md has the measurements). It goes out
    /// at once and is not counted in any position or time. Zero disables.
    pub leading_silence: Duration,
    /// A live session's upstream session whose results have not come any
    /// further into the audio for this long, while speech was sent to it
    /// for at least half that time, has stalled (results normally follow
    /// the audio by a tenth of a second): a new one takes over from the
    /// audio not covered. `None` never does this; neither does a session
    /// with retries or continuation off.
    pub stalled_after: Option<Duration>,
    /// How long a live session whose connections were lost keeps trying to
    /// go on when a new upstream session cannot be had either (no network
    /// for a moment, as while a phone changes networks). The audio written
    /// meanwhile is kept, up to 30 s of it. After that the session ends
    /// with the error. Zero gives up at the first failure.
    pub reconnect_for: Duration,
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
    /// For [`StreamingSession`]: the service ends a session 300 seconds
    /// after it began, with no result. A live session older than this
    /// therefore continues in a fresh one, unnoticed by the caller: at the
    /// next pause in the speech, or 45 seconds later if the speaker never
    /// pauses. Partial results and the final text cover the whole session.
    /// `None` turns this off. Default: 240 seconds.
    pub continue_after: Option<Duration>,
    /// Keep the speech at one level before it is sent
    /// ([`crate::Leveler`]). The service follows the loudest speech of a
    /// session and leaves out most of what is said 12 dB or more below
    /// it, as when the speaker leans back from the microphone
    /// (docs/reliability.md has the measurements). It also raises what
    /// the service would rightly leave out: other people talking in the
    /// background while the speaker is silent. So it is off unless asked
    /// for, here or by the profile's `steady_level`.
    pub steady_level: bool,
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
            leading_silence: Duration::ZERO,
            stalled_after: Some(STALLED_AFTER),
            reconnect_for: Duration::from_secs(20),
            settled_words: None,
            audio_micros: None,
            continue_after: Some(Duration::from_secs(240)),
            steady_level: false,
            capture: None,
            profile: wire::Profile::default(),
            fallback_profiles: Vec::new(),
            endpoint: Endpoint::default(),
        }
    }
}

impl Options {
    /// The leveller for a session, if the profile or the option asks for
    /// one ([`Options::steady_level`]).
    fn leveler(&self) -> Option<crate::Leveler> {
        self.profile
            .steady_level
            .unwrap_or(self.steady_level)
            .then(crate::Leveler::new)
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
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

// ------------------------------------------------------------ PCM sources

trait PcmSource {
    /// Next nonempty, even-length chunk of at most `CHUNK_BYTES`; `None` at EOF.
    fn next_chunk(&mut self, control: &Control) -> Result<Option<Vec<u8>>>;
}

struct ReaderSource<R>(R, Option<crate::Leveler>);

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
        if let Some(leveler) = &mut self.1 {
            buf = leveler.process(&buf);
        }
        control.check()?;
        Ok(Some(buf))
    }
}

struct ChannelSource {
    rx: Receiver<Vec<u8>>,
    /// Audio to send before anything from the channel.
    ahead: std::collections::VecDeque<Vec<u8>>,
    pending: Vec<u8>,
    closed: bool,
}

impl PcmSource for ChannelSource {
    fn next_chunk(&mut self, control: &Control) -> Result<Option<Vec<u8>>> {
        loop {
            control.check()?;
            // Drain whatever is already queued without blocking.
            while !self.closed && self.pending.len() < CHUNK_BYTES {
                if let Some(v) = self.ahead.pop_front() {
                    self.pending.extend_from_slice(&v);
                    continue;
                }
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
    let mut src = ReaderSource(source, None);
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
    let t = Timeouts {
        connect: opts.connect_timeout,
        read: opts.read_timeout,
    };
    let mut conn = Conn::open(&opts.endpoint, &opts.proxy, control, &t)?;
    with_capture(&opts.capture, |c| {
        (c.down_tls_resumed, c.down_preconnected) = (conn.resumed, conn.preconnected)
    });
    conn.send(
        request_head(
            &opts.profile.down_path,
            pair,
            &opts.endpoint.host,
            "Content-Length: 0",
        )
        .as_bytes(),
    )?;
    // Signal after sending the empty request, before waiting for a response.
    let _ = sent.send(());
    drop(sent);
    let head = conn.read_head()?;
    with_capture(&opts.capture, |c| c.down_status = Some(head.status));
    if head.status != 200 {
        return Err(Error::Http {
            route: "down",
            status: head.status,
        });
    }
    state.store(DOWN_READY, std::sync::atomic::Ordering::SeqCst);
    decode(
        &mut Tee {
            inner: conn.body(&head),
            capture: &opts.capture,
            down: true,
            heard: Some(heard),
            patience: Some((control, opts.read_timeout)),
        },
        opts,
        emitter,
    )
}

/// Samples of silence sent before the first audio.
fn lead_samples(opts: &Options) -> usize {
    ((opts.leading_silence.as_secs_f64() * 16_000.0).round() as usize).min(16_000 * 5)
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
            let due =
                start + Duration::from_micros((sent - replayed) * 1_000_000 / BYTES_PER_SECOND);
            control.wait(due.saturating_duration_since(Instant::now()))?;
        }
        Ok(())
    };
    let mut first_audio: Option<Instant> = None;
    let mut frame = Vec::new();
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
            // Silence in front of the first audio, at once.
            let mut left = lead_samples(opts) * 2;
            let quiet = [0u8; CHUNK_BYTES];
            while left > 0 {
                let n = left.min(CHUNK_BYTES);
                left -= n;
                wire::audio_frame_into(&mut frame, &quiet[..n])?;
                with_capture(capture, |c| Capture::push(&mut c.up_request, &frame));
                conn.send_chunk(&frame)?;
            }
        }
        wire::audio_frame_into(&mut frame, &pcm)?;
        with_capture(capture, |c| Capture::push(&mut c.up_request, &frame));
        conn.send_chunk(&frame)?;
        sent += pcm.len() as u64;
    }
    pace(sent)?;
    control.check()?;
    // Silence after the last audio, so that a word right before the end is
    // not lost. It goes out at once, also in a paced session: it stands for
    // nothing the speaker has to wait for.
    if first_audio.is_some() {
        let silence = opts
            .profile
            .trailing_silence
            .unwrap_or(opts.trailing_silence);
        let mut left = ((silence.as_secs_f64() * 16_000.0).round() as usize).min(16_000 * 30) * 2;
        let quiet = [0u8; CHUNK_BYTES];
        while left > 0 {
            control.check()?;
            let n = left.min(CHUNK_BYTES);
            left -= n;
            wire::audio_frame_into(&mut frame, &quiet[..n])?;
            with_capture(capture, |c| Capture::push(&mut c.up_request, &frame));
            conn.send_chunk(&frame)?;
        }
    }
    with_capture(capture, |c| Capture::push(&mut c.up_request, &END_FRAME));
    conn.send_chunk(&END_FRAME)?;
    conn.send(b"0\r\n\r\n")
}

/// Marks the error raised when `/down` shows the session cannot succeed.
const LOST: &str = "session lost";

const ENDED_AFTER_RESULTS: &str = "/down ended after results had begun";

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
        Error::Http {
            route: "up",
            status,
        } => (500..600).contains(status),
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
            m.contains("connection closed before HTTP response")
                || m.contains("EOF before completion")
                || m.contains(LOST)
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

fn run(
    source: &mut dyn PcmSource,
    paced: bool,
    opts: &Options,
    on_partial: Box<dyn FnMut(&str) + Send + '_>,
) -> Result<Transcript> {
    if opts.timeout.is_some_and(|t| t.is_zero()) {
        return Err(Error::protocol("timeout must be positive"));
    }
    let control = Control::new(opts.cancel.clone(), opts.timeout);
    control.check()?;
    let emitter = Emitter::new(control.clone(), on_partial);
    let mut replay = Replay::default();
    let mut attempt = 0;
    let mut profile = 0;
    let mut fallback: Option<Options> = None;
    let mut first = true;
    let result = loop {
        let replayed = replay.bytes as u64;
        replay.next = 0;
        let mut src = ReplaySource {
            inner: source,
            replay: &mut replay,
            emitter: &emitter,
        };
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
                let replayable =
                    !emitter.emitted() && !replay.overflowed && control.check().is_ok();
                let note = |e: &Error| {
                    with_capture(&opts.capture, |c| {
                        c.retried_after.push(format!("{}: {e}", e.drift_class()))
                    })
                };
                if replayable && profile < opts.fallback_profiles.len() && profile_rejected(&e) {
                    note(&e);
                    fallback = Some(Options {
                        profile: opts.fallback_profiles[profile].clone(),
                        ..opts.clone()
                    });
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
                let pause = if matches!(&e, Error::Io(io) if crate::error::connect_failed(io)) {
                    500
                } else {
                    100
                };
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
        *c = Capture {
            attempts: c.attempts + 1,
            retried_after: std::mem::take(&mut c.retried_after),
            ..Capture::default()
        };
    });
    let t = Timeouts {
        connect: opts.connect_timeout,
        read: opts.read_timeout,
    };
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
                    let lost = dropped(e)
                        && down_state.load(std::sync::atomic::Ordering::SeqCst) == DOWN_PENDING;
                    down_state.store(
                        if lost { DOWN_DROPPED } else { DOWN_FAILED },
                        std::sync::atomic::Ordering::SeqCst,
                    );
                }
                let _ = result_tx.send(r.map_err(|e| e.on_route("down")));
            });
        }
        let session_lost = |first_audio: Option<Instant>| -> Option<Error> {
            if emitter.emitted() {
                // Results had begun and /down has ended with an error:
                // nothing more will come of this session, so stop sending
                // audio into it. (It is not started again here: the text
                // shown would come twice. A live session goes on in a new
                // one from the audio not yet covered.)
                let ended = matches!(
                    down_state.load(std::sync::atomic::Ordering::SeqCst),
                    DOWN_DROPPED | DOWN_FAILED
                );
                return ended.then(|| Error::protocol(format!("{LOST}: {ENDED_AFTER_RESULTS}")));
            }
            match down_state.load(std::sync::atomic::Ordering::SeqCst) {
                DOWN_DROPPED => Some(Error::protocol(format!(
                    "{LOST}: /down was closed before answering"
                ))),
                DOWN_PENDING
                    if first_audio.is_some_and(|t| t.elapsed() > opts.down_ready_timeout) =>
                {
                    Some(Error::protocol(format!(
                        "{LOST}: no answer on /down after audio started"
                    )))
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
                            return Err(remote(Error::Timeout(
                                "download request startup exceeded its limit".into(),
                            )));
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
            with_capture(&opts.capture, |c| {
                (c.up_tls_resumed, c.up_preconnected) = (conn.resumed, conn.preconnected)
            });
            conn.send(
                request_head(
                    &opts.profile.up_path,
                    &pair,
                    &opts.endpoint.host,
                    "Transfer-Encoding: chunked",
                )
                .as_bytes(),
            )
            .map_err(up)?;
            let mut source_failed = false;
            let mut tracked = Tracked {
                inner: source,
                failed: &mut source_failed,
            };
            let uploaded = upload(
                &mut conn,
                &mut tracked,
                paced,
                replayed,
                control,
                opts,
                &session_lost,
            );
            heard.uploaded();
            // The answer on /up comes only once the service has worked through
            // all the audio. For a long recording sent faster than it was
            // spoken that takes longer than the read timeout, while results
            // keep arriving on /down: as long as they do, keep waiting.
            let still_working = |e: &io::Error| {
                matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) && heard.within(opts.read_timeout)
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
                // Stopped because /down failed after results had begun:
                // that failure is the session's error.
                Err(Error::Protocol(m)) if m.contains(ENDED_AFTER_RESULTS) => {
                    return Err(remote(
                        match result_rx.recv_timeout(Duration::from_secs(1)) {
                            Ok(Err(e)) => e,
                            _ => Error::Protocol(m),
                        },
                    ));
                }
                Err(e) => return Err(up(e)),
            };
            with_capture(&opts.capture, |c| c.up_status = Some(head.status));
            if head.status != 200 {
                return Err(remote(Error::Http {
                    route: "up",
                    status: head.status,
                }));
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
                with_capture(&opts.capture, |c| {
                    Capture::push(&mut c.up_response, &first_byte)
                });
                let mut src = io::Cursor::new(first_byte).chain(Tee {
                    inner: body,
                    capture: &opts.capture,
                    down: false,
                    heard: None,
                    patience: None,
                });
                let (text, segments) = decode(&mut src, opts, emitter).map_err(up)?;
                control.check().map_err(Failed::Local)?;
                return Ok(Transcript {
                    text,
                    channel: Channel::Up,
                    profile: 0,
                    segments,
                });
            }
            let waiting = Instant::now();
            loop {
                match result_rx.recv_timeout(POLL) {
                    Ok(r) => {
                        let (text, segments) = r.map_err(remote)?;
                        control.check().map_err(Failed::Local)?;
                        return Ok(Transcript {
                            text,
                            channel: Channel::Down,
                            profile: 0,
                            segments,
                        });
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        control.check().map_err(Failed::Local)?;
                        if waiting.elapsed() >= opts.completion_timeout {
                            return Err(remote(Error::Timeout(
                                "download completion exceeded its limit".into(),
                            )));
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(remote(Error::protocol(
                            "download thread ended without a result",
                        )));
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
/// than [`PRECONNECT_MAX_IDLE`](crate::PRECONNECT_MAX_IDLE) ago; otherwise it connects as usual, so
/// calling this is never required and never makes a session fail. Blocks
/// until both connections are open (bounded by `connect_timeout`).
pub fn preconnect(options: &Options) -> Result<()> {
    let t = Timeouts {
        connect: options.connect_timeout,
        read: options.read_timeout,
    };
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
pub fn recognize<R: Read>(
    source: R,
    paced: bool,
    options: &Options,
    on_partial: impl FnMut(&str) + Send,
) -> Result<Transcript> {
    run(
        &mut ReaderSource(source, options.leveler()),
        paced,
        options,
        Box::new(on_partial),
    )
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
    /// [`Options::steady_level`]: what is written passes through it first.
    leveler: Option<crate::Leveler>,
    /// What a continuation ([`Options::continue_after`]) needs.
    options: Options,
    shared: std::sync::Arc<Whole>,
    /// When the part of the session now running began.
    part_started: Instant,
    /// Earlier parts whose final results are still awaited or collected.
    earlier: Vec<Earlier>,
    pauses: crate::vad::PauseDetector,
    /// Bytes of audio written in all.
    written: u64,
    preconnected: bool,
    /// How far into the current part's audio its results have come.
    part_reach: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// The audio of the current part that no result has covered yet, and
    /// where in the part it begins (bytes): what a new upstream session
    /// is given if this one is lost.
    unreached: std::collections::VecDeque<u8>,
    unreached_from: u64,
    /// When the current part's results last came further into the audio,
    /// how far that was, and how much speech has been written since.
    progress_at: Instant,
    progress_results: u64,
    /// The count when the part now running began.
    results_at_start: u64,
    speech_since_progress: u64,
    /// A part that showed no progress was replaced and the new one has
    /// shown none either: not again until one does.
    stalled_twice: bool,
    /// Since when no upstream session could be had after one was lost.
    outage_since: Option<Instant>,
}

/// An earlier part of a continued session.
struct Earlier {
    worker: Option<Receiver<Result<Transcript>>>,
    result: Option<Transcript>,
    /// Seconds of audio before this part.
    offset: f64,
}

type OnPartial = Box<dyn FnMut(&str) + Send>;

/// What the parts of a continued session share with the caller's side.
struct Whole {
    callback: std::sync::Mutex<OnPartial>,
    state: std::sync::Mutex<Parts>,
    settled: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    reach: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// Partial results delivered by the part now running, ever counted up:
    /// while it moves, that part is alive.
    results: std::sync::atomic::AtomicU64,
}

#[derive(Default)]
struct Parts {
    /// The text of each earlier part: its last partial result until its
    /// final result is in.
    texts: Vec<String>,
    /// The latest partial result of the part now running.
    current: String,
    /// Microseconds of audio before the part now running.
    micros_before: u64,
    /// Parts given up as stalled, their audio handed to the next: whatever
    /// they still deliver is not used, or it would be there twice.
    left: Vec<usize>,
}

impl Parts {
    fn before(&self) -> String {
        self.texts
            .iter()
            .filter(|t| !t.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// How long a cancelled or timed-out [`StreamingSession`] waits for its
/// thread to stop before returning without it.
const ABORT_GRACE: Duration = Duration::from_millis(500);

/// Queue depth, as in the original implementation (64 chunks).
const QUEUE_CHUNKS: usize = 64;

/// A session that found no pause this long after
/// [`Options::continue_after`] continues in a new one regardless.
const CONTINUE_WITHOUT_PAUSE: Duration = Duration::from_secs(45);

/// A pause at least this long is a place to continue in a new session.
const CONTINUE_AT_PAUSE: Duration = Duration::from_millis(250);

/// For the first while after a session is due, only a pause this long
/// will do: a short one is often in the middle of a phrase, and a session
/// that begins with the end of a phrase tends to leave those words out
/// (seen live: "... what you can do for | your country", cut at a pause of
/// a quarter of a second, lost "your country").
const CONTINUE_AT_LONG_PAUSE: Duration = Duration::from_millis(700);
const LONG_PAUSE_ONLY_FOR: Duration = Duration::from_secs(20);

/// While no upstream session can be had, the next attempt begins this long
/// after the one before it.
const BETWEEN_ATTEMPTS: Duration = Duration::from_millis(500);

/// Default of [`Options::stalled_after`].
const STALLED_AFTER: Duration = Duration::from_secs(10);

/// At most this much audio is kept for a lost upstream session's successor.
const UNREACHED_MAX: usize = 30 * 32_000;

/// Silence in front of the audio of every upstream session after the first.
const LEAD_INTO_NEXT_PART: Duration = Duration::from_millis(500);

type Part = (
    SyncSender<Vec<u8>>,
    Receiver<Result<Transcript>>,
    std::sync::Arc<std::sync::atomic::AtomicU64>,
);

impl StreamingSession {
    /// Open both connections and start streaming in a background thread.
    pub fn start(
        mut options: Options,
        on_partial: impl FnMut(&str) + Send + 'static,
    ) -> Result<Self> {
        let cancel = options.cancel.clone();
        let deadline = options.timeout.map(|t| Instant::now() + t);
        let shared = std::sync::Arc::new(Whole {
            callback: std::sync::Mutex::new(Box::new(on_partial)),
            state: std::sync::Mutex::new(Parts::default()),
            settled: options.settled_words.take(),
            reach: options.audio_micros.take(),
            results: std::sync::atomic::AtomicU64::new(0),
        });
        let (tx, done, part_reach) = Self::part(
            &options,
            &shared,
            deadline,
            0,
            Default::default(),
            Duration::ZERO,
        )?;
        Ok(StreamingSession {
            tx: Some(tx),
            cancel,
            worker: Some(done),
            deadline,
            silence: None,
            speech_ended: false,
            leveler: options.leveler(),
            options,
            shared,
            part_started: Instant::now(),
            earlier: Vec::new(),
            pauses: crate::vad::PauseDetector::new(),
            written: 0,
            preconnected: false,
            part_reach,
            unreached: std::collections::VecDeque::new(),
            unreached_from: 0,
            progress_at: Instant::now(),
            progress_results: 0,
            results_at_start: 0,
            speech_since_progress: 0,
            stalled_twice: false,
            outage_since: None,
        })
    }

    /// Start one upstream session. Its partial results reach the caller
    /// with the text of the earlier parts in front, and its counts of
    /// settled words and of audio covered are added to theirs.
    fn part(
        options: &Options,
        shared: &std::sync::Arc<Whole>,
        deadline: Option<Instant>,
        index: usize,
        ahead: std::collections::VecDeque<Vec<u8>>,
        wait: Duration,
    ) -> Result<Part> {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
        let (tx, rx) = mpsc::sync_channel(QUEUE_CHUNKS);
        let mut options = options.clone();
        // Whatever is left of the caller's deadline.
        options.timeout = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        // A part that takes over from another begins in the middle of
        // things: silence in front keeps its first words from being left out.
        if index > 0 {
            options.leading_silence = options.leading_silence.max(LEAD_INTO_NEXT_PART);
        }
        let settled = std::sync::Arc::new(AtomicUsize::new(0));
        let reach = std::sync::Arc::new(AtomicU64::new(0));
        options.settled_words = Some(settled.clone());
        options.audio_micros = Some(reach.clone());
        let part_reach = reach.clone();
        let shared = shared.clone();
        let on_partial = move |partial: &str| {
            let text = {
                let mut state = shared.state.lock().unwrap_or_else(|p| p.into_inner());
                // A result of a part that has been continued since (its
                // last words are still coming in): it takes its place among
                // the earlier parts, in front of the newer one's text.
                if state.left.contains(&index) {
                    return;
                }
                let superseded = state.texts.len() > index;
                if !superseded {
                    shared.results.fetch_add(1, Ordering::SeqCst);
                }
                if superseded {
                    state.texts[index] = partial.to_owned();
                } else {
                    state.current = partial.to_owned();
                }
                let before = state.before();
                let partial = if superseded {
                    state.current.clone()
                } else {
                    partial.to_owned()
                };
                let partial = partial.as_str();
                if superseded {
                    // Counts belong to the newest part; leave them.
                } else if let Some(out) = &shared.settled {
                    out.store(
                        before.split_whitespace().count() + settled.load(Ordering::SeqCst),
                        Ordering::SeqCst,
                    );
                }
                if let (false, Some(out)) = (superseded, &shared.reach) {
                    out.store(
                        state.micros_before + reach.load(Ordering::SeqCst),
                        Ordering::SeqCst,
                    );
                }
                match (before.is_empty(), partial.is_empty()) {
                    (true, _) => partial.to_owned(),
                    (false, true) => before,
                    (false, false) => format!("{before} {partial}"),
                }
            };
            (shared.callback.lock().unwrap_or_else(|p| p.into_inner()))(&text)
        };
        let (done_tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("gtscribe-session".into())
            .spawn(move || {
                // After a failed attempt the next one waits a moment.
                let begin = Instant::now() + wait;
                while Instant::now() < begin && !options.cancel.is_cancelled() {
                    std::thread::sleep(POLL.min(begin.saturating_duration_since(Instant::now())));
                }
                let mut src = ChannelSource {
                    rx,
                    ahead,
                    pending: Vec::new(),
                    closed: false,
                };
                let _ = done_tx.send(run(&mut src, false, &options, Box::new(on_partial)));
            })
            .map_err(Error::Io)?;
        Ok((tx, done, part_reach))
    }

    /// Before audio is queued: is it time to continue in a new upstream
    /// session, and is this a good place?
    fn continue_if_due(&mut self, pcm: &[u8]) {
        let Some(after) = self.options.continue_after else {
            return;
        };
        let age = self.part_started.elapsed();
        let needed = if age < after + LONG_PAUSE_ONLY_FOR {
            CONTINUE_AT_LONG_PAUSE
        } else {
            CONTINUE_AT_PAUSE
        };
        let paused = self.pauses.push(pcm).iter().any(|p| p.length >= needed);
        // Have the connections for the next part open in good time.
        if !self.preconnected && age + Duration::from_secs(8) >= after {
            self.preconnected = true;
            let options = self.options.clone();
            let _ = std::thread::Builder::new()
                .name("gtscribe-preconnect".into())
                .spawn(move || {
                    let _ = preconnect(&options);
                });
        }
        if age < after || !(paused || age >= after + CONTINUE_WITHOUT_PAUSE) || self.tx.is_none() {
            return;
        }
        // The books are kept under the lock that every result takes, from
        // before the new part exists (as in `take_over`).
        let shared = self.shared.clone();
        let mut state = shared.state.lock().unwrap_or_else(|p| p.into_inner());
        // If the new part cannot be started, the old one simply goes on.
        let Ok((tx, done, reach)) = Self::part(
            &self.options,
            &self.shared,
            self.deadline,
            self.earlier.len() + 1,
            Default::default(),
            Duration::ZERO,
        ) else {
            return;
        };
        let offset = {
            let offset = state.micros_before as f64 / 1e6;
            // Until the old part's final result is in, its last partial
            // stands for it.
            let last = std::mem::take(&mut state.current);
            state.texts.push(last);
            state.micros_before = self.written * 1_000_000 / 32_000;
            offset
        };
        drop(state);
        // Dropping the old sender ends that part's audio: it finishes by
        // itself and its result is collected later.
        self.tx = Some(tx);
        let old = self.worker.replace(done);
        self.earlier.push(Earlier {
            worker: old,
            result: None,
            offset,
        });
        self.part_started = Instant::now();
        self.preconnected = false;
        self.part_reach = reach;
        self.unreached.clear();
        self.unreached_from = 0;
        self.progress();
        self.results_at_start = self.progress_results;
    }

    fn progress(&mut self) {
        self.progress_at = Instant::now();
        self.progress_results = self
            .shared
            .results
            .load(std::sync::atomic::Ordering::SeqCst);
        self.speech_since_progress = 0;
    }

    /// After audio was queued: have the current part's results stopped
    /// following the audio? Then a new upstream session takes over from
    /// the audio not covered, as after a lost connection, and the stalled
    /// one is left to end by itself.
    fn replace_if_stalled(&mut self, pcm: &[u8]) {
        let Some(after) = self.options.stalled_after else {
            return;
        };
        if self.options.continue_after.is_none() || self.options.retries == 0 {
            return;
        }
        if self
            .shared
            .results
            .load(std::sync::atomic::Ordering::SeqCst)
            != self.progress_results
        {
            self.progress();
            self.stalled_twice = false;
            self.outage_since = None;
            return;
        }
        if self.pauses.speaking() {
            self.speech_since_progress += pcm.len() as u64;
        } else if self.speech_since_progress == 0 {
            // Silence with nothing said since the last result is not a
            // stall: the time spent in it does not count.
            self.progress_at = Instant::now();
        }
        if self.stalled_twice
            || self.speech_since_progress < (after.as_millis() as u64 / 2) * 32
            || self.progress_at.elapsed() < after
            || self.tx.is_none()
        {
            return;
        }
        // What the stalled one still delivers is not used, and the
        // replacement of one that never showed anything gets one try.
        let stalled = self.earlier.len();
        let twice = self.progress_results == self.results_at_start && !self.earlier.is_empty();
        let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        state.left.push(stalled);
        drop(state);
        let quiet = self.progress_at.elapsed();
        with_capture(&self.options.capture, |c| {
            c.retried_after
                .push(format!("stalled: no new result for {quiet:.1?}"))
        });
        if self.take_over(Duration::ZERO) {
            self.stalled_twice = twice;
        } else {
            self.shared
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .left
                .pop();
        }
    }

    /// Hand the session to a new part: what the current one has shown
    /// stays, and the new one begins with the audio no result has covered.
    /// False if a new part could not be started.
    fn take_over(&mut self, wait: Duration) -> bool {
        self.trim();
        let ahead = self
            .unreached
            .make_contiguous()
            .chunks(3200)
            .map(<[u8]>::to_vec)
            .collect();
        // The books are kept under the lock that every result takes, from
        // before the new part exists: a result of its own that came at
        // once would otherwise be taken for the old part's text (seen with
        // a test service that answers immediately, on a loaded machine:
        // the caller was shown the new words in place of the old ones
        // until the final result).
        let shared = self.shared.clone();
        let mut state = shared.state.lock().unwrap_or_else(|p| p.into_inner());
        let Ok((tx, done, reach)) = Self::part(
            &self.options,
            &self.shared,
            self.deadline,
            self.earlier.len() + 1,
            ahead,
            wait,
        ) else {
            return false;
        };
        let offset = {
            let offset = state.micros_before as f64 / 1e6;
            // Text of a part whose results gave no position cannot be
            // placed in the audio; all its audio goes to the next part, and
            // the text with it.
            let placed = self.part_reach.load(std::sync::atomic::Ordering::SeqCst) > 0;
            let last = std::mem::take(&mut state.current);
            state.texts.push(if placed { last } else { String::new() });
            state.micros_before = (self.written - self.unreached.len() as u64) * 1_000_000 / 32_000;
            offset
        };
        drop(state);
        self.earlier.push(Earlier {
            worker: None,
            result: None,
            offset,
        });
        // The old sender is dropped here, which ends that part's audio; its
        // result is not waited for.
        self.tx = Some(tx);
        self.worker = Some(done);
        self.part_started = Instant::now() + wait;
        self.preconnected = false;
        self.part_reach = reach;
        self.unreached_from = 0;
        self.progress();
        self.results_at_start = self.progress_results;
        true
    }

    /// Keep the audio that no result of the current part has covered yet.
    fn keep(&mut self, pcm: &[u8]) {
        if self.options.continue_after.is_none() || self.options.retries == 0 {
            return;
        }
        self.unreached.extend(pcm);
        self.trim();
    }

    fn trim(&mut self) {
        let covered = (self.part_reach.load(std::sync::atomic::Ordering::SeqCst) * 32 / 1000) & !1;
        let mut drop = covered
            .saturating_sub(self.unreached_from)
            .min(self.unreached.len() as u64) as usize;
        drop = drop.max(self.unreached.len().saturating_sub(UNREACHED_MAX)) & !1;
        if drop > 0 {
            self.unreached.drain(..drop);
            self.unreached_from += drop as u64;
        }
    }

    /// The current upstream session was lost. What it had shown stays; a
    /// new one takes over from the audio its results had not yet covered.
    /// One lost before any result of its own (the first included, once its
    /// own retries are spent) is replaced as well, for as long as
    /// [`Options::reconnect_for`] allows: the network may be away for a
    /// moment. Returns the error if the session cannot go on.
    fn recover(&mut self, error: Error) -> Result<()> {
        let shown = self.part_reach.load(std::sync::atomic::Ordering::SeqCst) > 0;
        if shown {
            self.outage_since = None;
        }
        let waiting = !shown
            && !matches!(error, Error::Http { .. } | Error::Timeout(_))
            && self.outage_since.get_or_insert_with(Instant::now).elapsed()
                < self.options.reconnect_for;
        if self.options.continue_after.is_none()
            || self.options.retries == 0
            || !(shown || waiting)
            || matches!(error, Error::Cancelled | Error::Callback)
            || self.cancel.is_cancelled()
            || self.deadline.is_some_and(|d| Instant::now() >= d)
        {
            return Err(error);
        }
        // While the network is away, not more often than twice a second.
        let wait = if shown {
            Duration::ZERO
        } else {
            BETWEEN_ATTEMPTS.saturating_sub(self.part_started.elapsed())
        };
        with_capture(&self.options.capture, |c| {
            c.retried_after
                .push(format!("{}: {error}", error.drift_class()))
        });
        if !self.take_over(wait) {
            return Err(error);
        }
        Ok(())
    }

    /// Take in the final results of earlier parts that have arrived (all of
    /// them when `wait`; then an error of one of them is the session's).
    fn collect(&mut self, wait: bool) -> Result<()> {
        for (i, part) in self.earlier.iter_mut().enumerate() {
            let Some(worker) = &part.worker else { continue };
            let result = if wait {
                loop {
                    if self.cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    if self.deadline.is_some_and(|d| Instant::now() >= d) {
                        return Err(Error::Timeout(
                            "recognition session deadline exceeded".into(),
                        ));
                    }
                    match worker.recv_timeout(POLL) {
                        Ok(r) => break Some(r),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break None,
                    }
                }
            } else {
                worker.try_recv().ok()
            };
            match result {
                Some(Ok(transcript)) => {
                    let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(text) = state.texts.get_mut(i) {
                        *text = transcript.text.clone();
                    }
                    part.result = Some(transcript);
                    part.worker = None;
                }
                // An earlier part that failed after its words were shown:
                // they stay as they were last shown, unconfirmed, rather
                // than taking the rest of the session down with them.
                Some(Err(_)) => part.worker = None,
                None if wait => part.worker = None,
                None => {}
            }
        }
        Ok(())
    }

    /// The whole session's transcript from its last part and the earlier ones.
    fn joined(&mut self, last: Transcript) -> Transcript {
        if self.earlier.is_empty() {
            return last;
        }
        let state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        let mut texts: Vec<&str> = state.texts.iter().map(String::as_str).collect();
        texts.push(&last.text);
        let text = texts
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let mut segments = Vec::new();
        // A part's times are moved to its place in the session and kept
        // within its own stretch of audio: the silence sent after its last
        // audio would otherwise carry its last segment into the next part.
        let shifted = |segments: &mut Vec<wire::Segment>,
                       part: &Transcript,
                       offset: f64,
                       until: Option<f64>| {
            let place = |t: Duration| {
                let t = t.as_secs_f64() + offset;
                Duration::from_secs_f64(until.map_or(t, |u| t.min(u)))
            };
            for s in &part.segments {
                let mut s = s.clone();
                s.start = s.start.map(place);
                s.end = s.end.map(place);
                segments.push(s);
            }
        };
        let now = state.micros_before as f64 / 1e6;
        for (i, part) in self.earlier.iter().enumerate() {
            if let Some(t) = &part.result {
                let until = self.earlier.get(i + 1).map_or(now, |next| next.offset);
                shifted(&mut segments, t, part.offset, Some(until));
            }
        }
        shifted(&mut segments, &last, now, None);
        Transcript {
            text,
            channel: last.channel,
            profile: last.profile,
            segments,
        }
    }

    /// The session thread's result. After a cancel or the deadline, waits at
    /// most [`ABORT_GRACE`] for the thread to stop, then reports the abort
    /// without it.
    fn result(&mut self) -> Result<Transcript> {
        let Some(done) = self.worker.take() else {
            return Err(Error::protocol("session already ended"));
        };
        let lost = || Error::protocol("session thread panicked");
        loop {
            let abort = if self.cancel.is_cancelled() {
                Some(Error::Cancelled)
            } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
                Some(Error::Timeout(
                    "recognition session deadline exceeded".into(),
                ))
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
        match &mut self.leveler {
            Some(leveler) => {
                let levelled = leveler.process(pcm);
                self.write_as_it_is(&levelled)
            }
            None => self.write_as_it_is(pcm),
        }
    }

    fn write_as_it_is(&mut self, pcm: &[u8]) -> Result<()> {
        if pcm.is_empty() {
            return Ok(());
        }
        self.listen(pcm);
        self.continue_if_due(pcm);
        let _ = self.collect(false);
        self.replace_if_stalled(pcm);
        self.written += pcm.len() as u64;
        self.keep(pcm);
        let mut item = pcm.to_vec();
        loop {
            let Some(tx) = &self.tx else {
                return Err(Error::protocol("session already ended"));
            };
            match tx.try_send(item) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Disconnected(_)) => {
                    // Lost: a new upstream session, if there can be one,
                    // has been given this audio with the rest not covered.
                    let lost = self.ended();
                    return self.recover(lost);
                }
                Err(TrySendError::Full(back)) => {
                    if self.cancel.is_cancelled()
                        || self.deadline.is_some_and(|d| Instant::now() >= d)
                    {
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
        if self.tx.is_none() {
            return Err(Error::protocol("session already ended"));
        }
        // A piece that is not taken is offered again: the leveller must
        // then be where it was before it.
        let before_piece = self.leveler.clone();
        let taken = self.try_write_levelled(pcm);
        if !matches!(taken, Ok(true)) {
            self.leveler = before_piece;
        }
        taken
    }

    fn try_write_levelled(&mut self, pcm: &[u8]) -> Result<bool> {
        let levelled;
        let pcm = match &mut self.leveler {
            Some(leveler) => {
                levelled = leveler.process(pcm);
                &levelled[..]
            }
            None => pcm,
        };
        if pcm.is_empty() {
            return Ok(true);
        }
        // Looked at only once per piece of audio, also when the queue is
        // full and the caller offers it again.
        let mut probe = self.pauses.clone();
        let before = (self.part_started, self.earlier.len());
        self.continue_if_due(pcm);
        self.replace_if_stalled(pcm);
        let continued = before.1 != self.earlier.len();
        let Some(tx) = &self.tx else {
            return Err(Error::protocol("session already ended"));
        };
        match tx.try_send(pcm.to_vec()) {
            Ok(()) => {
                self.listen(pcm);
                self.written += pcm.len() as u64;
                self.keep(pcm);
                let _ = self.collect(false);
                Ok(true)
            }
            Err(TrySendError::Full(_)) if !continued => {
                std::mem::swap(&mut self.pauses, &mut probe);
                Ok(false)
            }
            Err(TrySendError::Full(_)) => Ok(false),
            Err(TrySendError::Disconnected(_)) => {
                // Not taken: the caller offers it again, to the new
                // upstream session if there can be one.
                if !continued {
                    std::mem::swap(&mut self.pauses, &mut probe);
                }
                let lost = self.ended();
                self.recover(lost).map(|()| false)
            }
        }
    }

    /// How many upstream sessions this session has used so far: one, plus
    /// one for each time it continued near the service's time limit or
    /// took over from a lost or stalled one.
    pub fn upstream_sessions(&self) -> usize {
        self.earlier.len() + 1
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
        // Half a sample at the end goes on as it came: an error for the
        // session, as without the leveller.
        if let Some(half) = self.leveler.as_mut().and_then(crate::Leveler::rest) {
            self.write_as_it_is(&[half])?;
        }
        // Stalled already: do not wait for it.
        self.replace_if_stalled(&[]);
        let last = loop {
            self.tx = None;
            match self.result() {
                Ok(last) => break last,
                Err(lost) => self.recover(lost)?,
            }
        };
        self.collect(true)?;
        Ok(self.joined(last))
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
        for kind in [
            io::ErrorKind::ConnectionRefused,
            io::ErrorKind::TimedOut,
            io::ErrorKind::NotFound,
            io::ErrorKind::Other,
        ] {
            let e = Error::Io(ConnectFailed::io(
                "example.com",
                443,
                &io::Error::new(kind, "x"),
            ));
            assert!(dropped(&e), "{e:?}");
            assert!(dropped(&e.on_route("up")), "{kind:?}");
        }
        // Other errors of the same kinds are not connect failures.
        assert!(!dropped(&Error::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "read"
        ))));
        assert!(!dropped(&Error::Io(io::Error::new(
            io::ErrorKind::NotFound,
            "file"
        ))));
    }
}
