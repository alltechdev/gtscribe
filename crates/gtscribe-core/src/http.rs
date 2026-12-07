//! Minimal HTTP/1.1 client over rustls: exactly what the two requests need.
//! No redirects, no connection reuse, no automatic retries.

use crate::control::Control;
use crate::error::{Error, Result};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// How to reach the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proxy {
    /// Use `HTTPS_PROXY` / `https_proxy` from the environment if set.
    FromEnv,
    /// Always connect directly.
    Direct,
    /// `http://[user:pass@]host:port` of an HTTP CONNECT proxy.
    Url(String),
}

/// Server address. The default is the real Google endpoint; overriding it is
/// meant for tests against a local server.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// Additional trusted root certificates (DER), on top of the built-in
    /// Mozilla roots and, on desktop, the OS store.
    pub extra_roots: Vec<Vec<u8>>,
}

impl Default for Endpoint {
    fn default() -> Self {
        Endpoint {
            host: "www.google.com".into(),
            port: 443,
            tls: true,
            extra_roots: Vec::new(),
        }
    }
}

pub(crate) enum Stream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => match s.read(buf) {
                // Peer closed without close_notify: report as EOF; the framing
                // layer decides whether the body was complete.
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
                r => r,
            },
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            Stream::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

fn build_tls_config(extra_roots: &[Vec<u8>]) -> std::result::Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Desktop: also trust the OS store (and SSL_CERT_FILE), so
    // corporate/inspection proxies with a locally installed CA work.
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        let native = rustls_native_certs::load_native_certs();
        roots.add_parsable_certificates(native.certs);
    }
    for der in extra_roots {
        roots
            .add(rustls::pki_types::CertificateDer::from(der.clone()))
            .map_err(|e| format!("invalid extra root certificate: {e}"))?;
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// One shared config per set of trusted roots. Sharing it also shares its
/// TLS session cache, so later connections resume earlier sessions instead
/// of verifying the certificate chain again.
fn tls_config(extra_roots: &[Vec<u8>]) -> Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<std::result::Result<Arc<ClientConfig>, String>> = OnceLock::new();
    type ForRoots = (Vec<Vec<u8>>, Arc<ClientConfig>);
    static WITH_ROOTS: std::sync::Mutex<Vec<ForRoots>> = std::sync::Mutex::new(Vec::new());
    if extra_roots.is_empty() {
        return CONFIG
            .get_or_init(|| build_tls_config(&[]))
            .clone()
            .map_err(Error::Tls);
    }
    let mut cached = WITH_ROOTS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, c)) = cached.iter().find(|(r, _)| r == extra_roots) {
        return Ok(c.clone());
    }
    let config = build_tls_config(extra_roots).map_err(Error::Tls)?;
    // A handful of endpoints at most (tests); bound it all the same.
    if cached.len() >= 16 {
        cached.remove(0);
    }
    cached.push((extra_roots.to_vec(), config.clone()));
    Ok(config)
}

fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in input.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

struct ProxyAddr {
    host: String,
    port: u16,
    auth: Option<String>,
}

fn parse_proxy(url: &str) -> Result<ProxyAddr> {
    let bad = || {
        Error::Proxy(format!(
            "unsupported proxy URL (need http://host:port): {url}"
        ))
    };
    let rest = url.trim().strip_prefix("http://").ok_or_else(bad)?;
    let rest = rest.split('/').next().unwrap_or("");
    let (auth, hostport) = match rest.rsplit_once('@') {
        Some((a, h)) => (Some(base64(a.as_bytes())), h),
        None => (None, rest),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() => (h, p.parse().map_err(|_| bad())?),
        _ if !hostport.is_empty() => (hostport, 80),
        _ => return Err(bad()),
    };
    Ok(ProxyAddr {
        host: host.trim_matches(|c| c == '[' || c == ']').to_owned(),
        port,
        auth,
    })
}

fn resolve_proxy(proxy: &Proxy) -> Result<Option<ProxyAddr>> {
    match proxy {
        Proxy::Direct => Ok(None),
        Proxy::Url(u) => parse_proxy(u).map(Some),
        Proxy::FromEnv => {
            for key in ["HTTPS_PROXY", "https_proxy"] {
                if let Ok(v) = std::env::var(key) {
                    if !v.trim().is_empty() {
                        return parse_proxy(&v).map(Some);
                    }
                }
            }
            Ok(None)
        }
    }
}

fn tcp_connect(host: &str, port: u16, control: &Control, limit: Duration) -> Result<TcpStream> {
    let failed = |e: &io::Error| Error::Io(crate::error::ConnectFailed::io(host, port, e));
    let addrs = (host, port).to_socket_addrs().map_err(|e| failed(&e))?;
    let mut last = None;
    for addr in addrs {
        control.check()?;
        match TcpStream::connect_timeout(&addr, control.io_timeout(limit)) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(failed(&last.unwrap_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "no address")
    })))
}

pub(crate) struct Timeouts {
    pub connect: Duration,
    pub read: Duration,
}

pub(crate) struct Conn {
    stream: Stream,
    buf: Vec<u8>,
    pos: usize,
    /// Reused for each outgoing chunk.
    out: Vec<u8>,
    /// For TLS: whether the handshake resumed an earlier session.
    pub resumed: Option<bool>,
    /// Opened ahead of time by [`preconnect`].
    pub preconnected: bool,
    /// The session's control and the read timeout: reads wait in short
    /// slices and stop as soon as the session is cancelled, since shutting
    /// a socket does not wake a blocked read everywhere (Windows).
    watch: Option<(Control, Duration)>,
}

/// The longest a single read blocks before checking for a cancel.
const READ_SLICE: Duration = Duration::from_millis(100);

/// How long a connection opened by [`preconnect`](crate::preconnect) stays usable. Servers
/// close idle connections; one found closed is never used anyway.
pub const PRECONNECT_MAX_IDLE: Duration = Duration::from_secs(20);

type PoolEntry = (String, std::time::Instant, Conn);

fn pool() -> &'static std::sync::Mutex<Vec<PoolEntry>> {
    static POOL: std::sync::Mutex<Vec<PoolEntry>> = std::sync::Mutex::new(Vec::new());
    &POOL
}

fn pool_key(endpoint: &Endpoint, proxy: &Proxy) -> String {
    format!("{endpoint:?}|{proxy:?}")
}

/// Fill the pool with up to two open connections for this server and proxy
/// (see `client::preconnect`). Connections that opened are kept even if the
/// other one failed; the first error is returned.
pub(crate) fn preconnect_with(endpoint: &Endpoint, proxy: &Proxy, t: &Timeouts) -> Result<()> {
    let key = pool_key(endpoint, proxy);
    let have = {
        let mut p = pool().lock().unwrap_or_else(|e| e.into_inner());
        p.retain(|(_, at, _)| at.elapsed() < PRECONNECT_MAX_IDLE);
        p.retain_mut(|(k, _, c)| *k != key || c.alive());
        p.iter().filter(|(k, _, _)| *k == key).count()
    };
    let control = Control::new(crate::CancelToken::new(), None);
    let opened: Vec<Result<Conn>> = std::thread::scope(|s| {
        let handles: Vec<_> = (have..2)
            .map(|_| s.spawn(|| Conn::connect(endpoint, proxy, &control, t)))
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(Error::protocol("preconnect thread failed")))
            })
            .collect()
    });
    // The pool keeps the sockets; this control never shuts them.
    control.forget_sockets();
    let mut p = pool().lock().unwrap_or_else(|e| e.into_inner());
    let mut first_error = None;
    for c in opened {
        match c {
            Ok(mut c) => {
                c.preconnected = true;
                p.push((key.clone(), std::time::Instant::now(), c));
            }
            Err(e) => first_error = first_error.or(Some(e)),
        }
    }
    first_error.map_or(Ok(()), Err)
}

pub(crate) struct Head {
    pub status: u16,
    chunked: bool,
    length: Option<u64>,
}

impl Conn {
    /// A connection opened by [`preconnect`], if one is still fresh and open;
    /// otherwise a new one.
    pub fn open(
        endpoint: &Endpoint,
        proxy: &Proxy,
        control: &Control,
        t: &Timeouts,
    ) -> Result<Conn> {
        control.check()?;
        let key = pool_key(endpoint, proxy);
        loop {
            let taken = {
                let mut p = pool().lock().unwrap_or_else(|e| e.into_inner());
                p.iter()
                    .position(|(k, _, _)| *k == key)
                    .map(|i| p.remove(i))
            };
            let Some((_, at, mut conn)) = taken else {
                break;
            };
            if at.elapsed() >= PRECONNECT_MAX_IDLE || !conn.alive() {
                continue;
            }
            let tcp = conn.tcp();
            control.track(tcp)?;
            tcp.set_write_timeout(Some(control.io_timeout(t.read)))?;
            conn.watch(control, t)?;
            return Ok(conn);
        }
        Self::connect(endpoint, proxy, control, t)
    }

    fn tcp(&self) -> &TcpStream {
        match &self.stream {
            Stream::Plain(s) => s,
            Stream::Tls(s) => &s.sock,
        }
    }

    /// Still open, with nothing unexpected waiting to be read: a server that
    /// closed it, or sent any data, makes it unusable. Over TLS the records
    /// waiting are processed first, since a TLS 1.3 server sends session
    /// tickets after the handshake; those are not data.
    fn alive(&mut self) -> bool {
        if self.pos < self.buf.len() || self.tcp().set_nonblocking(true).is_err() {
            return false;
        }
        let mut b = [0u8; 1];
        let open =
            matches!(self.stream.read(&mut b), Err(e) if e.kind() == io::ErrorKind::WouldBlock);
        self.tcp().set_nonblocking(false).is_ok() && open
    }

    fn connect(
        endpoint: &Endpoint,
        proxy: &Proxy,
        control: &Control,
        t: &Timeouts,
    ) -> Result<Conn> {
        let proxy = if endpoint.tls {
            resolve_proxy(proxy)?
        } else {
            None
        };
        let tcp = match &proxy {
            Some(p) => tcp_connect(&p.host, p.port, control, t.connect)?,
            None => tcp_connect(&endpoint.host, endpoint.port, control, t.connect)?,
        };
        control.track(&tcp)?;
        tcp.set_read_timeout(Some(control.io_timeout(t.read)))?;
        tcp.set_write_timeout(Some(control.io_timeout(t.read)))?;
        if let Some(p) = &proxy {
            connect_tunnel(&tcp, endpoint, p)?;
        }
        let mut resumed = None;
        let stream = if endpoint.tls {
            let name = ServerName::try_from(endpoint.host.clone())
                .map_err(|e| Error::Tls(e.to_string()))?;
            let tls = ClientConnection::new(tls_config(&endpoint.extra_roots)?, name)
                .map_err(|e| Error::Tls(e.to_string()))?;
            let mut s = StreamOwned::new(tls, tcp);
            // Complete the handshake now so certificate errors surface here.
            while s.conn.is_handshaking() {
                s.conn
                    .complete_io(&mut s.sock)
                    .map_err(|e| match e.kind() {
                        io::ErrorKind::InvalidData => Error::Tls(e.to_string()),
                        _ => Error::from(e),
                    })?;
            }
            resumed = Some(s.conn.handshake_kind() == Some(rustls::HandshakeKind::Resumed));
            Stream::Tls(Box::new(s))
        } else {
            Stream::Plain(tcp)
        };
        let mut conn = Conn {
            stream,
            buf: Vec::new(),
            pos: 0,
            out: Vec::new(),
            resumed,
            preconnected: false,
            watch: None,
        };
        conn.watch(control, t)?;
        Ok(conn)
    }

    fn watch(&mut self, control: &Control, t: &Timeouts) -> Result<()> {
        self.tcp()
            .set_read_timeout(Some(control.io_timeout(t.read).min(READ_SLICE)))?;
        self.watch = Some((control.clone(), t.read));
        Ok(())
    }

    pub fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.stream.write_all(bytes)?;
        self.stream.flush()?;
        Ok(())
    }

    /// Send one HTTP chunk containing `data`.
    pub fn send_chunk(&mut self, data: &[u8]) -> Result<()> {
        use std::io::Write as _;
        let mut out = std::mem::take(&mut self.out);
        out.clear();
        let _ = write!(out, "{:x}\r\n", data.len());
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
        let sent = self.send(&out);
        self.out = out;
        sent
    }

    fn fill(&mut self) -> io::Result<usize> {
        if self.pos > 0 && self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        }
        let old = self.buf.len();
        self.buf.resize(old + 8192, 0);
        let start = std::time::Instant::now();
        let n = loop {
            match self.stream.read(&mut self.buf[old..]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    let Some((control, limit)) = &self.watch else {
                        break Err(e);
                    };
                    if let Err(stop) = control.check() {
                        break Err(io::Error::new(
                            io::ErrorKind::ConnectionAborted,
                            stop.to_string(),
                        ));
                    }
                    if start.elapsed() >= control.io_timeout(*limit) {
                        break Err(e);
                    }
                }
                r => break r,
            }
        };
        self.buf.truncate(old + *n.as_ref().unwrap_or(&0));
        n
    }

    /// Wait until there is something to read (or the peer closed). After a
    /// timeout nothing is lost and the call can be made again.
    pub fn wait_for_data(&mut self) -> io::Result<()> {
        if self.pos < self.buf.len() {
            return Ok(());
        }
        self.fill().map(|_| ())
    }

    fn read_line(&mut self) -> io::Result<Option<String>> {
        loop {
            if let Some(i) = self.buf[self.pos..].iter().position(|&b| b == b'\n') {
                let line = &self.buf[self.pos..self.pos + i];
                let line = String::from_utf8_lossy(line)
                    .trim_end_matches('\r')
                    .to_owned();
                self.pos += i + 1;
                return Ok(Some(line));
            }
            if self.buf.len() - self.pos > 65_536 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "HTTP line too long",
                ));
            }
            if self.fill()? == 0 {
                return Ok(None);
            }
        }
    }

    /// Read the status line and headers, skipping 1xx interim responses.
    pub fn read_head(&mut self) -> Result<Head> {
        loop {
            let status_line = self
                .read_line()?
                .ok_or_else(|| Error::protocol("connection closed before HTTP response"))?;
            let mut parts = status_line.split_whitespace();
            let status = match (
                parts.next(),
                parts.next().and_then(|s| s.parse::<u16>().ok()),
            ) {
                (Some(v), Some(s)) if v.starts_with("HTTP/1.") => s,
                _ => {
                    return Err(Error::protocol(format!(
                        "malformed HTTP status line: {status_line:?}"
                    )))
                }
            };
            let mut head = Head {
                status,
                chunked: false,
                length: None,
            };
            loop {
                let line = self
                    .read_line()?
                    .ok_or_else(|| Error::protocol("connection closed inside HTTP headers"))?;
                if line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    let v = v.trim();
                    if k.eq_ignore_ascii_case("transfer-encoding") {
                        head.chunked = v.to_ascii_lowercase().contains("chunked");
                    } else if k.eq_ignore_ascii_case("content-length") {
                        head.length = v.parse().ok();
                    }
                }
            }
            if !(100..200).contains(&status) {
                return Ok(head);
            }
        }
    }

    pub fn body(&mut self, head: &Head) -> Body<'_> {
        let mode = if head.chunked {
            Mode::Chunked {
                left: 0,
                first: true,
            }
        } else if let Some(n) = head.length {
            Mode::Length(n)
        } else {
            Mode::Close
        };
        Body { conn: self, mode }
    }

    fn read_raw(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.buf.len() && self.fill()? == 0 {
            return Ok(0);
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

enum Mode {
    Chunked { left: u64, first: bool },
    Length(u64),
    Close,
    Done,
}

/// Response body with the HTTP transfer encoding removed.
pub(crate) struct Body<'a> {
    conn: &'a mut Conn,
    mode: Mode,
}

impl Read for Body<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            match &mut self.mode {
                Mode::Done => return Ok(0),
                Mode::Close => return self.conn.read_raw(out),
                Mode::Length(0) => {
                    self.mode = Mode::Done;
                }
                Mode::Length(left) => {
                    let want = out.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
                    let n = self.conn.read_raw(&mut out[..want])?;
                    *left -= n as u64;
                    return Ok(n);
                }
                Mode::Chunked { left, first } => {
                    if *left == 0 {
                        if !*first {
                            // CRLF that terminates the previous chunk's data.
                            if self.conn.read_line()?.is_none() {
                                self.mode = Mode::Done;
                                return Ok(0);
                            }
                            // Taken: a read of the size line that times
                            // out and is tried again must not take it for
                            // this line.
                            *first = true;
                        }
                        let Some(line) = self.conn.read_line()? else {
                            self.mode = Mode::Done;
                            return Ok(0);
                        };
                        let hex = line.split(';').next().unwrap_or("").trim();
                        let size = u64::from_str_radix(hex, 16).map_err(|_| {
                            io::Error::new(io::ErrorKind::InvalidData, "bad HTTP chunk size")
                        })?;
                        if size == 0 {
                            self.mode = Mode::Done;
                            return Ok(0);
                        }
                        *left = size;
                        *first = false;
                    }
                    let want = out.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
                    let n = self.conn.read_raw(&mut out[..want])?;
                    *left -= n as u64;
                    return Ok(n);
                }
            }
        }
    }
}

fn connect_tunnel(mut tcp: &TcpStream, endpoint: &Endpoint, proxy: &ProxyAddr) -> Result<()> {
    let target = format!("{}:{}", endpoint.host, endpoint.port);
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(a) = &proxy.auth {
        req.push_str(&format!("Proxy-Authorization: Basic {a}\r\n"));
    }
    req.push_str("\r\n");
    tcp.write_all(req.as_bytes())?;
    // Read byte-by-byte so no TLS bytes are consumed past the header.
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if tcp.read(&mut b)? == 0 || head.len() > 16_384 {
            return Err(Error::Proxy(
                "proxy closed the connection during CONNECT".into(),
            ));
        }
        head.push(b[0]);
    }
    let line = String::from_utf8_lossy(&head);
    let line = line.lines().next().unwrap_or("");
    match line.split_whitespace().nth(1) {
        Some("200") => Ok(()),
        _ => Err(Error::Proxy(format!("CONNECT refused: {line}"))),
    }
}
