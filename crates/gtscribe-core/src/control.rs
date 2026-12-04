//! Cancellation, deadlines and serialized partial callbacks.

use crate::error::{Error, Result};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const POLL: Duration = Duration::from_millis(25);

/// Cloneable handle that cancels a recognition session from any thread.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    /// Request cancellation. Network reads and paced waits are interrupted.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Copy)]
enum Abort {
    Cancelled,
    Deadline,
}

impl Abort {
    fn error(self) -> Error {
        match self {
            Abort::Cancelled => Error::Cancelled,
            Abort::Deadline => Error::Timeout("recognition session deadline exceeded".into()),
        }
    }
}

#[derive(Default)]
struct State {
    abort: Option<Abort>,
    finished: bool,
    sockets: Vec<TcpStream>,
}

struct Inner {
    cancel: CancelToken,
    deadline: Option<Instant>,
    state: Mutex<State>,
}

#[derive(Clone)]
pub(crate) struct Control(Arc<Inner>);

impl Control {
    pub fn new(cancel: CancelToken, timeout: Option<Duration>) -> Self {
        Control(Arc::new(Inner {
            cancel,
            deadline: timeout.map(|t| Instant::now() + t),
            state: Mutex::new(State::default()),
        }))
    }

    /// Start the watchdog that interrupts blocked sockets on cancel/deadline.
    pub fn start(&self) -> Result<()> {
        self.check()?;
        let me = self.clone();
        std::thread::Builder::new()
            .name("gtscribe-watchdog".into())
            .spawn(move || loop {
                std::thread::sleep(POLL);
                if me.0.state.lock().unwrap().finished || me.check().is_err() {
                    return;
                }
            })
            .map_err(Error::Io)?;
        Ok(())
    }

    fn abort(&self, kind: Abort) -> Error {
        let mut st = self.0.state.lock().unwrap();
        let kind = *st.abort.get_or_insert(kind);
        for s in &st.sockets {
            let _ = s.shutdown(Shutdown::Both);
        }
        kind.error()
    }

    pub fn check(&self) -> Result<()> {
        {
            let st = self.0.state.lock().unwrap();
            if let Some(a) = st.abort {
                return Err(a.error());
            }
            if st.finished {
                return Err(Error::Cancelled);
            }
        }
        if self.0.cancel.is_cancelled() {
            return Err(self.abort(Abort::Cancelled));
        }
        if self.0.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(self.abort(Abort::Deadline));
        }
        Ok(())
    }

    /// Replace a low-level error with the cancel/deadline error that caused it.
    pub fn fix(&self, e: Error) -> Error {
        let (abort, finished) = {
            let st = self.0.state.lock().unwrap();
            (st.abort, st.finished)
        };
        if let Some(a) = abort {
            return a.error();
        }
        if finished {
            return e;
        }
        match self.check() {
            Err(c) => c,
            Ok(()) => e,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.0.state.lock().unwrap().finished
    }

    pub fn io_timeout(&self, limit: Duration) -> Duration {
        match self.0.deadline {
            Some(d) => limit.min(d.saturating_duration_since(Instant::now())).max(Duration::from_millis(1)),
            None => limit,
        }
    }

    pub fn track(&self, sock: &TcpStream) -> Result<()> {
        let clone = sock.try_clone()?;
        {
            let mut st = self.0.state.lock().unwrap();
            if st.finished || st.abort.is_some() {
                let _ = clone.shutdown(Shutdown::Both);
            } else {
                st.sockets.push(clone);
            }
        }
        self.check()
    }

    /// Interruptible sleep.
    pub fn wait(&self, d: Duration) -> Result<()> {
        let end = Instant::now() + d;
        loop {
            self.check()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(POLL));
        }
    }

    /// Mark the session over and unblock any thread still reading a socket.
    pub fn finish(&self) {
        let mut st = self.0.state.lock().unwrap();
        st.finished = true;
        for s in st.sockets.drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

/// Serializes partial callbacks, drops consecutive duplicates, and stops
/// delivering once the session is finished.
pub(crate) struct Emitter<'a> {
    control: Control,
    cb: Mutex<(Box<dyn FnMut(&str) + Send + 'a>, Option<String>)>,
}

impl<'a> Emitter<'a> {
    pub fn new(control: Control, f: Box<dyn FnMut(&str) + Send + 'a>) -> Self {
        Emitter { control, cb: Mutex::new((f, None)) }
    }

    pub fn emit(&self, text: &str) -> Result<()> {
        let mut cb = self.cb.lock().unwrap_or_else(|p| p.into_inner());
        if self.control.is_finished() {
            return Ok(());
        }
        self.control.check()?;
        if cb.1.as_deref() == Some(text) {
            return Ok(());
        }
        // A panicking callback must not unwind through the session threads.
        let f = &mut cb.0;
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(text))).is_err() {
            return Err(Error::Callback);
        }
        cb.1 = Some(text.to_owned());
        Ok(())
    }
}
