//! `Extending` asks the service manager, once each period, for more time for the stop of the unit this process
//! runs in. Each ask is one datagram to the unit's notify socket. The cell's own launch states no stop timeout,
//! so the asks hold off only a manager that keeps one all the same.

use std::ffi::OsStr;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

pub(crate) const NOTIFY_SOCKET: &str = "NOTIFY_SOCKET";
const LONGEST: Duration = Duration::from_secs(1);
const PERIODS: u32 = 4;

pub(crate) fn period(timeout: Duration) -> Duration {
    (timeout / PERIODS).min(LONGEST)
}

pub(crate) fn ask(timeout: Duration) -> String {
    format!("EXTEND_TIMEOUT_USEC={}", timeout.as_micros())
}

fn address(named: &OsStr) -> io::Result<SocketAddr> {
    match named.as_bytes() {
        [b'@', name @ ..] if !name.is_empty() => SocketAddr::from_abstract_name(name),
        [b'/', ..] => SocketAddr::from_pathname(named),
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn asked(socket: &UnixDatagram, to: &SocketAddr, ask: &str) -> io::Result<()> {
    socket.send_to_addr(ask.as_bytes(), to).map(drop)
}

/// A thread repeats the ask each period from `begin` until `ended` or the value's drop.
pub(crate) struct Extending {
    ending: Sender<()>,
    asks: JoinHandle<Option<(u64, io::ErrorKind)>>,
}

impl Extending {
    pub(crate) fn begin(named: Option<&OsStr>, timeout: Duration) -> io::Result<Self> {
        let to = address(named.ok_or(io::ErrorKind::NotFound)?)?;
        if timeout.as_micros() == 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (period, ask) = (period(timeout), ask(timeout));
        let socket = UnixDatagram::unbound()?;
        socket.set_nonblocking(true)?;
        let first = asked(&socket, &to, &ask).err();
        let (ending, ended) = mpsc::channel::<()>();
        let repeat = move || {
            let mut failed: Option<(u64, io::ErrorKind)> = first.map(|error| (1, error.kind()));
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

    pub(crate) fn ended(self) -> Option<(u64, io::ErrorKind)> {
        drop(self.ending);
        self.asks.join().ok().flatten()
    }
}
