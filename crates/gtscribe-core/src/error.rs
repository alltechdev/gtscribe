use std::fmt;
use std::io;

/// Every way a recognition session can fail.
#[derive(Debug)]
pub enum Error {
    /// Malformed or rejected protocol data (bad framing, bad protobuf,
    /// invalid UTF-8, server status 2/3, odd PCM byte count, ...).
    Protocol(String),
    /// A non-200 HTTP status on `/up` or `/down`. Redirects are not followed.
    Http { route: &'static str, status: u16 },
    /// The HTTPS proxy refused or failed the CONNECT tunnel.
    Proxy(String),
    /// TLS configuration or handshake failure.
    Tls(String),
    /// Socket or PCM-source I/O failure.
    Io(io::Error),
    /// A network wait, startup wait, or the overall session deadline expired.
    Timeout(String),
    /// The session was cancelled through a [`crate::CancelToken`] or
    /// [`crate::StreamingSession::cancel`].
    Cancelled,
    /// The partial-result callback panicked; the session was aborted.
    Callback,
}

/// No connection could be made (name lookup, refused, unreachable, connect
/// timeout): nothing was sent, so trying again is safe.
#[derive(Debug)]
pub(crate) struct ConnectFailed(pub String);

impl fmt::Display for ConnectFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConnectFailed {}

impl ConnectFailed {
    pub(crate) fn io(host: &str, port: u16, e: &io::Error) -> io::Error {
        io::Error::new(
            e.kind(),
            ConnectFailed(format!("cannot connect to {host}:{port}: {e}")),
        )
    }
}

/// True for an error made by [`ConnectFailed::io`].
pub(crate) fn connect_failed(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|r| r.is::<ConnectFailed>())
}

impl Error {
    pub(crate) fn protocol(msg: impl Into<String>) -> Self {
        Error::Protocol(msg.into())
    }

    /// Add which request (`/up` or `/down`) failed to the message.
    pub(crate) fn on_route(self, route: &str) -> Self {
        match self {
            Error::Protocol(m) => Error::Protocol(format!("/{route}: {m}")),
            Error::Timeout(m) => Error::Timeout(format!("/{route}: {m}")),
            Error::Tls(m) => Error::Tls(format!("/{route}: {m}")),
            Error::Io(e) if connect_failed(&e) => Error::Io(io::Error::new(
                e.kind(),
                ConnectFailed(format!("/{route}: {e}")),
            )),
            Error::Io(e) => Error::Io(io::Error::new(e.kind(), format!("/{route}: {e}"))),
            other => other,
        }
    }

    /// A coarse class for monitoring whether the undocumented API changed:
    /// `http-status`, `framing`, `protobuf`, `rejected-status`,
    /// `no-completion` point at the service; `network`, `cancelled` and
    /// `local` do not.
    pub fn drift_class(&self) -> &'static str {
        match self {
            Error::Http { .. } => "http-status",
            Error::Protocol(m) => {
                let m = m.to_ascii_lowercase();
                if m.contains("rejected recognition") {
                    "rejected-status"
                } else if m.contains("frame size")
                    || m.contains("flood")
                    || m.contains("http") && !m.contains("before http")
                {
                    "framing"
                } else if m.contains("protobuf") || m.contains("utf-8") {
                    "protobuf"
                } else if m.contains("eof before completion")
                    || m.contains("connection closed")
                    || m.contains("without a result")
                {
                    "no-completion"
                } else {
                    "local"
                }
            }
            Error::Io(_) | Error::Tls(_) | Error::Proxy(_) | Error::Timeout(_) => "network",
            Error::Cancelled => "cancelled",
            Error::Callback => "local",
        }
    }

    /// True for cancellation (CLI exit status 130).
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Error::Cancelled)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Protocol(m) => write!(f, "protocol error: {m}"),
            Error::Http { route, status } => write!(f, "{route} HTTP {status}"),
            Error::Proxy(m) => write!(f, "proxy error: {m}"),
            Error::Tls(m) => write!(f, "TLS error: {m}"),
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::Timeout(m) => write!(f, "timeout: {m}"),
            Error::Cancelled => write!(f, "recognition cancelled"),
            Error::Callback => write!(f, "partial-result callback panicked"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                Error::Timeout(format!("network read/write: {e}"))
            }
            _ => Error::Io(e),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
