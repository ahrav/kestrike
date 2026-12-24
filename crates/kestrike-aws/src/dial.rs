//! `Dial` and `Lookup` are the connector and resolver `Https` builds its
//! agent from. An `Unsent` marker identifies their I/O errors, which arise
//! before the first request byte. `Lookup` keeps at most `LOOKUPS` helper
//! threads, and a helper is busy until its lookup returns.

use std::error;
use std::fmt;
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use kept_threads::Workers;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    ConnectionDetails, Connector, NextTimeout, RustlsConnector, TcpConnector, Transport,
};

use crate::handshake::{self, Handshake};
use crate::wire::{IDLE_AGE, LostAt};

pub(crate) const LOOKUPS: usize = 4;

/// `Unsent` marks an I/O error raised before the first request byte.
#[derive(Debug)]
struct Unsent(LostAt);

impl fmt::Display for Unsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the request was not sent")
    }
}

impl error::Error for Unsent {}

fn unsent(at: LostAt, kind: io::ErrorKind) -> ureq::Error {
    ureq::Error::Io(io::Error::new(kind, Unsent(at)))
}

pub(crate) fn unsent_at(error: &io::Error) -> Option<LostAt> {
    let marker = error.get_ref()?.downcast_ref::<Unsent>()?;
    Some(marker.0)
}

#[derive(Debug)]
struct Answer {
    target: String,
    asked: Instant,
    found: Vec<SocketAddr>,
}

/// `Lookup` and its `Dial` share a `Kept` so a failed connection clears
/// the cached answer.
#[derive(Debug, Default)]
struct Kept(Mutex<Option<Answer>>);

impl Kept {
    fn fresh(&self, target: &str, now: Instant) -> Option<Vec<SocketAddr>> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.as_ref()
            .filter(|answer| answer.target == target)
            .filter(|answer| now.saturating_duration_since(answer.asked) < IDLE_AGE)
            .map(|answer| answer.found.clone())
    }

    fn keep(&self, answer: Answer) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
    }

    fn end(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// `Dial` opens a connection through ureq's default TCP and TLS chain. It
/// returns an `Unsent` `TimedOut` error when no connect time is left, and
/// marks each I/O or timeout error from the chain `Unsent`.
#[derive(Debug)]
pub(crate) struct Dial {
    tcp: TcpConnector,
    tls: RustlsConnector,
    kept: Arc<Kept>,
}

impl Dial {
    fn failed(&self, error: ureq::Error, at: fn(&io::Error) -> LostAt) -> ureq::Error {
        self.kept.end();
        let error = match error {
            ureq::Error::Timeout(_) => io::Error::from(io::ErrorKind::TimedOut),
            ureq::Error::Io(error) => error,
            error => return error,
        };
        unsent(at(&error), error.kind())
    }
}

fn handshake_at(error: &io::Error) -> LostAt {
    let cause = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .map_or(Handshake::Io, handshake::of);
    LostAt::Handshake(cause)
}

impl Connector<()> for Dial {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        if details.timeout.after.is_zero() {
            return Err(unsent(LostAt::Connect, io::ErrorKind::TimedOut));
        }
        let opened = self
            .tcp
            .connect(details, chained)
            .map_err(|error| self.failed(error, |_| LostAt::Connect))?;
        let secured = self
            .tls
            .connect(details, opened)
            .map_err(|error| self.failed(error, handshake_at))?;
        Ok(secured.map(|transport| Box::new(transport) as Box<dyn Transport>))
    }
}

/// `Lookup` resolves the request host on one of its helper threads and
/// waits for it until the time ureq allows has passed since the call. An
/// IP-literal host resolves in place. A lookup refused because all
/// `LOOKUPS` helpers are busy or because no helper may start while the
/// process's orphans are at their bound (`kept_threads::LIVE_ORPHANS`), a
/// helper that cannot start, a lookup that fails and a wait that times out
/// each return an `Unsent` error.
#[derive(Debug)]
pub(crate) struct Lookup {
    helpers: Workers,
    resolve: fn(&str) -> io::Result<Vec<SocketAddr>>,
    kept: Arc<Kept>,
}

impl Lookup {
    pub(crate) fn new(resolve: fn(&str) -> io::Result<Vec<SocketAddr>>) -> Self {
        Self {
            helpers: Workers::new("name lookup", LOOKUPS),
            resolve,
            kept: Arc::default(),
        }
    }

    /// A `Dial` whose failed connect ends this lookup's kept answer.
    pub(crate) fn dial(&self) -> Dial {
        Dial {
            tcp: TcpConnector::default(),
            tls: RustlsConnector::default(),
            kept: Arc::clone(&self.kept),
        }
    }
}

impl Default for Lookup {
    fn default() -> Self {
        Self::new(|target| target.to_socket_addrs().map(Iterator::collect))
    }
}

impl Resolver for Lookup {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let target = uri
            .scheme()
            .zip(uri.authority())
            .and_then(|(scheme, authority)| DefaultResolver::host_and_port(scheme, authority))
            .ok_or_else(|| ureq::Error::BadUri(uri.to_string()))?;
        if let Ok(address) = target.parse::<SocketAddr>() {
            return self.usable(config, &[address]);
        }
        let asked = Instant::now();
        if let Some(found) = self.kept.fresh(&target, asked) {
            return self.usable(config, &found);
        }
        let found = self.wait(target.clone(), timeout)?;
        let addresses = self.usable(config, &found)?;
        self.kept.keep(Answer {
            target,
            asked,
            found,
        });
        Ok(addresses)
    }
}

impl Lookup {
    /// `HostNotFound` when `found` holds no address of the configured IP
    /// family.
    fn usable(
        &self,
        config: &Config,
        found: &[SocketAddr],
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut addresses = self.empty();
        for address in config.ip_family().keep_wanted(found.iter().copied()) {
            if addresses.try_push(address).is_err() {
                break;
            }
        }
        if addresses.is_empty() {
            Err(ureq::Error::HostNotFound)
        } else {
            Ok(addresses)
        }
    }

    /// The lookup's time runs from this call, so what the helper's start
    /// takes of it is not waited for again. ureq's "no timeout" is a time
    /// the clock cannot add: the wait is then that time itself.
    fn wait(&self, target: String, timeout: NextTimeout) -> Result<Vec<SocketAddr>, ureq::Error> {
        let cutoff = Instant::now().checked_add(*timeout.after);
        let resolve = self.resolve;
        let (sender, receiver) = mpsc::sync_channel(1);
        self.helpers
            .run(move || {
                let _ = sender.send(resolve(&target));
            })
            .map_err(|error| unsent(LostAt::Resolve, error.kind()))?;
        let left = cutoff.map_or(*timeout.after, |cutoff| {
            cutoff.saturating_duration_since(Instant::now())
        });
        let lost = |kind| unsent(LostAt::Resolve, kind);
        match receiver.recv_timeout(left) {
            Ok(found) => found.map_err(|error| lost(error.kind())),
            Err(RecvTimeoutError::Timeout) => Err(lost(io::ErrorKind::TimedOut)),
            Err(RecvTimeoutError::Disconnected) => Err(lost(io::ErrorKind::Other)),
        }
    }
}

#[cfg(test)]
#[path = "dial_tests.rs"]
mod tests;
