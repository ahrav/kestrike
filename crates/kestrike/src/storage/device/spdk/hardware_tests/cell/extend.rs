//! `Extending` asks the service manager, once each period, to extend the stop timeout of the unit this process
//! runs in. Each ask is one datagram to the unit's notify socket.

use std::ffi::OsStr;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

pub(crate) const SOCKET: &str = "NOTIFY_SOCKET";
const LONGEST: Duration = Duration::from_secs(1);
const PERIODS: u32 = 4;

pub(crate) fn period(timeout: Duration) -> Duration {
    (timeout / PERIODS).min(LONGEST)
}

pub(crate) fn ask(period: Duration) -> String {
    let extension = period.saturating_mul(PERIODS);
    format!("EXTEND_TIMEOUT_USEC={}", extension.as_micros())
}

fn address(named: &OsStr) -> io::Result<SocketAddr> {
    match named.as_bytes() {
        [b'@', name @ ..] if !name.is_empty() => SocketAddr::from_abstract_name(name),
        [b'/', ..] => SocketAddr::from_pathname(named),
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn asked(socket: &UnixDatagram, to: &SocketAddr, ask: &str) -> io::Result<()> {
    match socket.send_to_addr(ask.as_bytes(), to)? {
        sent if sent == ask.len() => Ok(()),
        _ => Err(io::ErrorKind::WriteZero.into()),
    }
}

/// A thread repeats the ask each period from `begin` until `ended` or the value's drop.
pub(crate) struct Extending {
    ending: Sender<()>,
    asks: JoinHandle<Option<(u64, io::ErrorKind)>>,
}

impl Extending {
    /// `begin` sends the first ask to the socket `named` on the calling thread, through a nonblocking socket, and
    /// starts the thread that repeats the ask each [`period`] of `timeout`. The thread keeps the count of its
    /// failed asks and the kind of the last failure for `ended`.
    ///
    /// # Errors
    ///
    /// `begin` returns `NotFound` where `named` is `None`, and `InvalidInput` where `named` has another form than
    /// an absolute path or `@` with a name, or the period of `timeout` is zero. `begin` propagates errors from
    /// socket creation, nonblocking configuration, the first ask, and thread creation. `begin` starts the repeat
    /// thread only on success.
    pub(crate) fn begin(named: Option<&OsStr>, timeout: Duration) -> io::Result<Self> {
        let to = address(named.ok_or(io::ErrorKind::NotFound)?)?;
        let period = period(timeout);
        if period.is_zero() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let ask = ask(period);
        let socket = UnixDatagram::unbound()?;
        socket.set_nonblocking(true)?;
        asked(&socket, &to, &ask)?;
        let (ending, ended) = mpsc::channel::<()>();
        let repeat = move || {
            let mut failed: Option<(u64, io::ErrorKind)> = None;
            while let Err(RecvTimeoutError::Timeout) = ended.recv_timeout(period) {
                if let Err(error) = asked(&socket, &to, &ask) {
                    let count = failed.map_or(0, |(count, _)| count);
                    failed = Some((count.saturating_add(1), error.kind()));
                }
            }
            failed
        };
        let asks = std::thread::Builder::new().spawn(repeat)?;
        Ok(Self { ending, asks })
    }

    /// `ended` stops the asks. Where a repeated ask failed, it returns the count of failed asks and the kind of
    /// the last failure.
    pub(crate) fn ended(self) -> Option<(u64, io::ErrorKind)> {
        drop(self.ending);
        self.asks.join().ok().flatten()
    }
}
