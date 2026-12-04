//! The paired `/down` + `/up` recognition session.

use crate::control::{CancelToken, Control, Emitter, POLL};
use crate::error::{Error, Result};
use crate::http::{Conn, Endpoint, Proxy, Timeouts};
use crate::wire::{self, BYTES_PER_SECOND, CHUNK_BYTES, END_FRAME};
use std::io::{self, Read};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::thread::JoinHandle;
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transcript {
    /// Committed text. Can legitimately be empty (for example on silence).
    pub text: String,
    pub channel: Channel,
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

fn request_head(route: &str, pair: &str, host: &str, tail: &str) -> String {
    format!(
        "POST /m/voice-search/{route}?pair={pair} HTTP/1.1\r\nHost: {host}\r\nAccept-Encoding: identity\r\n\
         Content-Type: application/octet-stream\r\nCache-Control: no-cache, no-store\r\n{tail}\r\n\r\n"
    )
}

fn download(
    opts: &Options,
    control: &Control,
    emitter: &Emitter<'_>,
    pair: &str,
    sent: mpsc::Sender<()>,
) -> Result<String> {
    let t = Timeouts { connect: opts.connect_timeout, read: opts.read_timeout };
    let mut conn = Conn::open(&opts.endpoint, &opts.proxy, control, &t)?;
    conn.send(request_head("down", pair, &opts.endpoint.host, "Content-Length: 0").as_bytes())?;
    // Signal after sending the empty request, before waiting for a response.
    let _ = sent.send(());
    drop(sent);
    let head = conn.read_head()?;
    if head.status != 200 {
        return Err(Error::Http { route: "down", status: head.status });
    }
    wire::read_results(&mut conn.body(&head), &mut |t| emitter.emit(t))
}

fn upload(conn: &mut Conn, source: &mut dyn PcmSource, paced: bool, control: &Control) -> Result<()> {
    conn.send_chunk(&wire::upload_prefix(&new_request_id()?))?;
    let start = Instant::now();
    let mut sent: u64 = 0;
    let pace = |sent: u64| -> Result<()> {
        if paced {
            let due = start + Duration::from_micros(sent * 1_000_000 / BYTES_PER_SECOND);
            control.wait(due.saturating_duration_since(Instant::now()))?;
        }
        Ok(())
    };
    while let Some(pcm) = source.next_chunk(control)? {
        pace(sent)?;
        conn.send_chunk(&wire::audio_frame(&pcm)?)?;
        sent += pcm.len() as u64;
    }
    pace(sent)?;
    control.check()?;
    conn.send_chunk(&END_FRAME)?;
    conn.send(b"0\r\n\r\n")
}

fn run(source: &mut dyn PcmSource, paced: bool, opts: &Options, on_partial: Box<dyn FnMut(&str) + Send + '_>) -> Result<Transcript> {
    if opts.timeout.is_some_and(|t| t.is_zero()) {
        return Err(Error::protocol("timeout must be positive"));
    }
    let control = Control::new(opts.cancel.clone(), opts.timeout);
    control.check()?;
    let pair = hex(&uuid_v4()?);
    let emitter = Emitter::new(control.clone(), on_partial);
    let t = Timeouts { connect: opts.connect_timeout, read: opts.read_timeout };

    std::thread::scope(|scope| {
        let (sent_tx, sent_rx) = mpsc::channel::<()>();
        let (result_tx, result_rx) = mpsc::channel::<Result<String>>();
        {
            let (control, emitter, pair) = (&control, &emitter, pair.as_str());
            scope.spawn(move || {
                let r = download(opts, control, emitter, pair, sent_tx).map_err(|e| control.fix(e.on_route("down")));
                let _ = result_tx.send(r);
            });
        }
        let mut body = || -> Result<Transcript> {
            control.start()?;
            let started = Instant::now();
            loop {
                match sent_rx.recv_timeout(POLL) {
                    Ok(()) => break,
                    Err(RecvTimeoutError::Timeout) => {
                        control.check()?;
                        if started.elapsed() >= opts.startup_timeout {
                            return Err(Error::Timeout("download request startup exceeded its limit".into()));
                        }
                    }
                    // The download thread failed before its request was sent.
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(match result_rx.recv() {
                            Ok(Err(e)) => e,
                            _ => Error::protocol("download request could not be sent"),
                        });
                    }
                }
            }
            // A download error after request transmission need not invalidate upload.
            control.check()?;
            let up = |e: Error| e.on_route("up");
            let mut conn = Conn::open(&opts.endpoint, &opts.proxy, &control, &t).map_err(up)?;
            conn.send(request_head("up", &pair, &opts.endpoint.host, "Transfer-Encoding: chunked").as_bytes()).map_err(|e| up(e.into()))?;
            let uploaded = upload(&mut conn, source, paced, &control);
            let head = match uploaded {
                Ok(()) => conn.read_head().map_err(up)?,
                // The server may have answered early (for example 4xx) and
                // closed; prefer reporting its status over the write error.
                Err(e @ Error::Io(_)) => match conn.read_head() {
                    Ok(h) if h.status != 200 => h,
                    _ => return Err(up(e)),
                },
                Err(e) => return Err(e),
            };
            if head.status != 200 {
                return Err(Error::Http { route: "up", status: head.status });
            }
            let mut body = conn.body(&head);
            let mut first = [0u8; 1];
            let n = loop {
                match body.read(&mut first) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    r => break r?,
                }
            };
            if n == 1 {
                let mut src = io::Cursor::new(first).chain(body);
                let text = wire::read_results(&mut src, &mut |t| emitter.emit(t)).map_err(up)?;
                control.check()?;
                return Ok(Transcript { text, channel: Channel::Up });
            }
            let waiting = Instant::now();
            loop {
                match result_rx.recv_timeout(POLL) {
                    Ok(r) => {
                        let text = r?;
                        control.check()?;
                        return Ok(Transcript { text, channel: Channel::Down });
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        control.check()?;
                        if waiting.elapsed() >= opts.completion_timeout {
                            return Err(Error::Timeout("download completion exceeded its limit".into()));
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(Error::protocol("download thread ended without a result"));
                    }
                }
            }
        };
        let result = body().map_err(|e| control.fix(e));
        // Interrupt outstanding network reads before the scope joins the worker.
        control.finish();
        result
    })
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
    worker: Option<JoinHandle<Result<Transcript>>>,
}

/// Queue depth, as in the original implementation (64 chunks).
const QUEUE_CHUNKS: usize = 64;

impl StreamingSession {
    /// Open both connections and start streaming in a background thread.
    pub fn start(options: Options, on_partial: impl FnMut(&str) + Send + 'static) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(QUEUE_CHUNKS);
        let cancel = options.cancel.clone();
        let worker = std::thread::Builder::new()
            .name("gtscribe-session".into())
            .spawn(move || {
                let mut src = ChannelSource { rx, pending: Vec::new(), closed: false };
                run(&mut src, false, &options, Box::new(on_partial))
            })
            .map_err(Error::Io)?;
        Ok(StreamingSession { tx: Some(tx), cancel, worker: Some(worker) })
    }

    fn ended(&mut self) -> Error {
        // The worker stopped early; surface its real error.
        self.tx = None;
        match self.worker.take().map(JoinHandle::join) {
            Some(Ok(Err(e))) => e,
            _ => Error::protocol("session already ended"),
        }
    }

    /// Queue PCM (any length; s16le 16 kHz mono). Blocks while the queue is
    /// full, so a stalled network applies back-pressure instead of losing audio.
    pub fn write(&mut self, pcm: &[u8]) -> Result<()> {
        if pcm.is_empty() {
            return Ok(());
        }
        let mut item = pcm.to_vec();
        loop {
            let Some(tx) = &self.tx else { return Err(Error::protocol("session already ended")) };
            match tx.try_send(item) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Disconnected(_)) => return Err(self.ended()),
                Err(TrySendError::Full(back)) => {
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
            Ok(()) => Ok(true),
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
        match self.worker.take() {
            Some(w) => w.join().unwrap_or_else(|_| Err(Error::protocol("session thread panicked"))),
            None => Err(Error::protocol("session already ended")),
        }
    }
}

impl Drop for StreamingSession {
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.cancel.cancel();
        }
    }
}
