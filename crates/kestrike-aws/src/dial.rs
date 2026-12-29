//! `Dial` and `Lookup` are the connector and resolver `Https` builds its
//! agent from. An `Unsent` marker identifies their I/O errors, which arise
//! before the first request byte, and names the `Step` each arose in.
//! `Lookup` keeps at most `LOOKUPS` helper
//! threads, and a helper is busy until its lookup returns. `Lookup` keeps
//! the most recent answer that holds an address, with the target it
//! answers. A send for that target takes the kept addresses while their
//! age is below `KEPT`, and from the age `RENEW` on it can start one
//! lookup that renews them, at least `RENEW` after the start of the
//! renewing lookup before it.

use std::error;
use std::fmt;
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kept_threads::Workers;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, NextTimeout, RustlsConnector, TcpConnector, Transport,
    time,
};

use crate::wire::Step;

pub(crate) const LOOKUPS: usize = 4;

/// `KEPT` is the age at which the kept answer stops serving sends.
pub(crate) const KEPT: Duration = Duration::from_secs(30);

/// `RENEW` is the least age at which a send that takes the kept answer can
/// start the lookup that renews it. `KEPT` less `RENEW` is the time that
/// lookup has to answer while the kept answer still serves. `RENEW` is
/// also the least time from the start of one renewing lookup to the start
/// of the next.
pub(crate) const RENEW: Duration = Duration::from_secs(5);

/// The most recent answer that holds an address, whether a lookup is
/// renewing it, and the time the last renewing lookup started.
#[derive(Debug, Default)]
struct Kept {
    answer: Option<Answer>,
    /// Counts the lookups begun. `begin` gives each lookup the count at its
    /// start as its number.
    lookups: u64,
    /// The number of the lookup that supplied the last kept answer. `found`
    /// clears an expired answer and leaves this number.
    began: u64,
    renewing: bool,
    started: Option<Instant>,
}

impl Kept {
    fn begin(&mut self) -> u64 {
        self.lookups += 1;
        self.lookups
    }
}

#[derive(Debug)]
struct Answer {
    target: String,
    at: Instant,
    found: Vec<SocketAddr>,
}

fn lock(kept: &Mutex<Kept>) -> MutexGuard<'_, Kept> {
    kept.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `keep` drops the answer from lookup `nth` if a higher-numbered lookup
/// supplied the last kept answer.
/// An answer's age starts at `at`. An empty
/// answer leaves the kept one in place.
fn keep(kept: &Mutex<Kept>, target: &str, found: &[SocketAddr], nth: u64, at: Instant) {
    if found.is_empty() {
        return;
    }
    let mut kept = lock(kept);
    if nth < kept.began {
        return;
    }
    kept.began = nth;
    kept.answer = Some(Answer {
        target: target.to_owned(),
        at,
        found: found.to_vec(),
    });
}

/// The renewing mark of a `Kept` is set while a `Renewing` of it lives: the
/// drop clears the mark at the renewing lookup's return, at its panic, and
/// where its helper did not start.
struct Renewing(Arc<Mutex<Kept>>);

impl Drop for Renewing {
    fn drop(&mut self) {
        lock(&self.0).renewing = false;
    }
}

/// `Unsent` marks an I/O error raised before the first request byte, in
/// the step it names.
#[derive(Debug)]
struct Unsent(Step);

impl fmt::Display for Unsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the request was not sent")
    }
}

impl error::Error for Unsent {}

fn unsent(step: Step, kind: io::ErrorKind) -> ureq::Error {
    ureq::Error::Io(io::Error::new(kind, Unsent(step)))
}

pub(crate) fn unsent_step(error: &io::Error) -> Option<Step> {
    let unsent = error.get_ref()?.downcast_ref::<Unsent>()?;
    Some(unsent.0)
}

/// `mark` uses the returned `Step` to preserve the TLS refusal cause in
/// `Unsent`.
fn refused(error: &io::Error) -> Option<Step> {
    use rustls::CertificateError as Fault;
    use rustls::Error::{AlertReceived, InvalidCertificate};
    let refusal = error.get_ref()?.downcast_ref::<rustls::Error>()?;
    Some(match refusal {
        InvalidCertificate(Fault::UnknownIssuer) => Step::UnknownIssuer,
        InvalidCertificate(Fault::Expired | Fault::ExpiredContext { .. }) => Step::Expired,
        InvalidCertificate(Fault::NotValidYet | Fault::NotValidYetContext { .. }) => {
            Step::NotValidYet
        }
        InvalidCertificate(Fault::NotValidForName | Fault::NotValidForNameContext { .. }) => {
            Step::NotValidForName
        }
        InvalidCertificate(_) => Step::BadCertificate,
        AlertReceived(alert) => Step::Alert(u8::from(*alert)),
        _ => return None,
    })
}

fn mark(step: Step, error: ureq::Error) -> ureq::Error {
    match error {
        ureq::Error::Timeout(_) => unsent(step, io::ErrorKind::TimedOut),
        ureq::Error::Io(error) => unsent(refused(&error).unwrap_or(step), error.kind()),
        error => error,
    }
}

const IDLE: u8 = 0;
const PROBING: u8 = 1;
const REACHED: u8 = 2;
const OWED: u8 = 3;

/// While a check runs, `Drained` ends each read with `WouldBlock` and each
/// write with `ConnectionAborted`. A write sets `OWED`, and a read sets
/// `REACHED` only before the check's first write.
#[derive(Debug)]
struct Drained<T> {
    transport: T,
    probe: Arc<AtomicU8>,
}

impl<T: Transport> Transport for Drained<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.transport.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        if self.probe.load(Ordering::Relaxed) != IDLE {
            self.probe.store(OWED, Ordering::Relaxed);
            return Err(ureq::Error::Io(io::ErrorKind::ConnectionAborted.into()));
        }
        self.transport.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let state = self.probe.load(Ordering::Relaxed);
        if state == IDLE {
            return self.transport.await_input(timeout);
        }
        if state == PROBING {
            self.probe.store(REACHED, Ordering::Relaxed);
        }
        Err(ureq::Error::Io(io::ErrorKind::WouldBlock.into()))
    }

    fn is_open(&mut self) -> bool {
        self.transport.buffers().input().is_empty() && self.transport.is_open()
    }

    fn is_tls(&self) -> bool {
        self.transport.is_tls()
    }
}

#[derive(Debug)]
struct Whole<T> {
    transport: T,
    probe: Arc<AtomicU8>,
}

impl<T: Transport> Transport for Whole<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.transport.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.transport.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.transport.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        if !self.transport.is_open() {
            return false;
        }
        let no_time = NextTimeout {
            after: time::Duration::Exact(Duration::ZERO),
            reason: ureq::Timeout::Global,
            ..NextTimeout::default()
        };
        self.probe.store(PROBING, Ordering::Relaxed);
        let _ = self.transport.await_input(no_time);
        self.probe.swap(IDLE, Ordering::Relaxed) == REACHED
    }

    fn is_tls(&self) -> bool {
        self.transport.is_tls()
    }
}

/// `Dial` opens a connection through ureq's TCP connector and wraps an
/// `https` connection in TLS through ureq's rustls connector. It
/// returns an `Unsent` `TimedOut` error when no connect time is left, and
/// marks each I/O or timeout error from either connector `Unsent`.
#[derive(Debug, Default)]
pub(crate) struct Dial {
    tcp: TcpConnector,
    tls: RustlsConnector,
}

impl Connector<()> for Dial {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        if details.timeout.after.is_zero() {
            return Err(unsent(Step::Connect, io::ErrorKind::TimedOut));
        }
        let probe = Arc::new(AtomicU8::new(IDLE));
        let tcp = self
            .tcp
            .connect(details, chained)
            .map_err(|error| mark(Step::Connect, error))?
            .map(|transport| Drained {
                transport,
                probe: Arc::clone(&probe),
            });
        let tls = self
            .tls
            .connect(details, tcp)
            .map_err(|error| mark(Step::Handshake, error))?;
        Ok(tls.map(|transport| {
            let whole = Whole { transport, probe };
            Box::new(whole) as Self::Out
        }))
    }
}

/// `Lookup` resolves the request host on one of its helper threads and
/// waits for it until the time ureq allows has passed since the call. An
/// IP-literal host resolves in place. A lookup refused because all
/// `LOOKUPS` helpers are busy or because no helper may start while the
/// process's orphans are at their bound (`kept_threads::LIVE_ORPHANS`), a
/// helper that cannot start, a lookup that fails and a wait that times out
/// each return an `Unsent` error.
///
/// KEPT-ANSWER: a helper records each answer that holds an address, also
/// where the call that started it has returned. A send for the recorded
/// target takes that answer while its age is below `KEPT`. Where a recorded
/// address no longer serves, the connect fails, which is `Unsent`, and the
/// send makes one attempt.
#[derive(Debug)]
pub(crate) struct Lookup {
    helpers: Workers,
    resolve: fn(&str) -> io::Result<Vec<SocketAddr>>,
    kept: Arc<Mutex<Kept>>,
    now: fn() -> Instant,
}

impl Lookup {
    pub(crate) fn new(resolve: fn(&str) -> io::Result<Vec<SocketAddr>>) -> Self {
        Self::timed(resolve, Instant::now)
    }

    pub(crate) fn timed(
        resolve: fn(&str) -> io::Result<Vec<SocketAddr>>,
        now: fn() -> Instant,
    ) -> Self {
        Self {
            helpers: Workers::new("name lookup", LOOKUPS),
            resolve,
            kept: Arc::default(),
            now,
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
        let found = self.addresses(uri, timeout)?;
        let mut addresses = self.empty();
        for address in config.ip_family().keep_wanted(found.into_iter()) {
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
}

#[derive(Debug)]
pub(crate) struct Shared(pub(crate) Arc<Lookup>);

impl Resolver for Shared {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        self.0.resolve(uri, config, timeout)
    }
}

impl Lookup {
    pub(crate) fn kept_for(&self, uri: &Uri, left: Duration) -> Result<(), ureq::Error> {
        let timeout = NextTimeout {
            after: time::Duration::Exact(left),
            reason: ureq::Timeout::Global,
            ..NextTimeout::default()
        };
        match self.addresses(uri, timeout)?.is_empty() {
            true => Err(ureq::Error::HostNotFound),
            false => Ok(()),
        }
    }

    fn addresses(&self, uri: &Uri, timeout: NextTimeout) -> Result<Vec<SocketAddr>, ureq::Error> {
        let target = uri
            .scheme()
            .zip(uri.authority())
            .and_then(|(scheme, authority)| DefaultResolver::host_and_port(scheme, authority))
            .ok_or_else(|| ureq::Error::BadUri(uri.to_string()))?;
        match target.parse::<SocketAddr>() {
            Ok(address) => Ok(vec![address]),
            Err(_) => self.found(target, timeout),
        }
    }

    fn found(&self, target: String, timeout: NextTimeout) -> Result<Vec<SocketAddr>, ureq::Error> {
        let taken = {
            let mut kept = lock(&self.kept);
            let now = (self.now)();
            let age = |answer: &Answer| now.saturating_duration_since(answer.at);
            if kept
                .answer
                .as_ref()
                .is_some_and(|answer| age(answer) >= KEPT)
            {
                kept.answer = None;
            }
            let fresh = kept
                .answer
                .as_ref()
                .filter(|answer| answer.target == target)
                .map(|answer| (age(answer) >= RENEW, answer.found.clone()));
            let spaced = kept
                .started
                .is_none_or(|started| now.saturating_duration_since(started) >= RENEW);
            let renews = matches!(fresh, Some((true, _))) && !kept.renewing && spaced;
            if renews {
                kept.renewing = true;
            }
            fresh.map(|(_, found)| (renews, found))
        };
        match taken {
            Some((renews, found)) => {
                if renews {
                    self.renew(target);
                }
                Ok(found)
            }
            None => self.wait(target, timeout),
        }
    }

    /// Hands one helper a lookup of `target` that records its answer. The
    /// caller set the renewing mark, and the drop of `Renewing` clears it.
    /// Where the helper cannot start, the kept answer stays as it is.
    fn renew(&self, target: String) {
        let renewing = Renewing(Arc::clone(&self.kept));
        let (resolve, now) = (self.resolve, self.now);
        let _ = self.helpers.run(move || {
            let renewing = renewing;
            let nth = {
                let mut kept = lock(&renewing.0);
                kept.started = Some(now());
                kept.begin()
            };
            if let Ok(found) = resolve(&target) {
                keep(&renewing.0, &target, &found, nth, now());
            }
        });
    }

    /// The lookup's time runs from this call, so what the helper's start
    /// takes of it is not waited for again. ureq's "no timeout" is a time
    /// the clock cannot add: the wait is then that time itself.
    fn wait(&self, target: String, timeout: NextTimeout) -> Result<Vec<SocketAddr>, ureq::Error> {
        let cutoff = Instant::now().checked_add(*timeout.after);
        let (resolve, now) = (self.resolve, self.now);
        let kept = Arc::clone(&self.kept);
        let (sender, receiver) = mpsc::sync_channel(1);
        let lost = |kind| unsent(Step::Lookup, kind);
        self.helpers
            .run(move || {
                let nth = lock(&kept).begin();
                let answer = resolve(&target);
                if let Ok(found) = &answer {
                    keep(&kept, &target, found, nth, now());
                }
                let _ = sender.send(answer);
            })
            .map_err(|error| lost(error.kind()))?;
        let left = cutoff.map_or(*timeout.after, |cutoff| {
            cutoff.saturating_duration_since(Instant::now())
        });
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
