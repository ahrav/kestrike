//! `Dial` and `Lookup` are the connector and resolver `Https` builds its
//! agent from. An `Unsent` marker identifies their I/O errors, which arise
//! before the first request byte. `Lookup` keeps at most `LOOKUPS` helper
//! threads, and a helper is busy until its lookup returns. `Lookup` keeps
//! the most recent answer that holds an address, with the target it
//! answers. A send for that target takes the kept addresses while their
//! age is below `KEPT`, and from the age `RENEW` on it can start one
//! lookup that renews them.

use std::error;
use std::fmt;
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kept_threads::Workers;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport,
};

pub(crate) const LOOKUPS: usize = 4;

/// `KEPT` bounds the age at which the kept answer still serves a send.
pub(crate) const KEPT: Duration = Duration::from_secs(30);

/// `RENEW` is the least age at which a send that takes the kept answer can
/// start the lookup that renews it. `KEPT` less `RENEW` is the time that
/// lookup has to answer while the kept answer still serves.
pub(crate) const RENEW: Duration = Duration::from_secs(5);

/// The most recent answer that holds an address, and whether a lookup is
/// renewing it.
#[derive(Debug, Default)]
struct Kept {
    answer: Option<Answer>,
    renewing: bool,
}

#[derive(Debug)]
struct Answer {
    target: String,
    at: Instant,
    found: Vec<SocketAddr>,
}

/// An answer's age starts when `keep` records the addresses. An empty
/// answer leaves the kept one in place.
fn keep(kept: &Mutex<Kept>, target: &str, found: &[SocketAddr]) {
    if found.is_empty() {
        return;
    }
    kept.lock().unwrap_or_else(PoisonError::into_inner).answer = Some(Answer {
        target: target.to_owned(),
        at: Instant::now(),
        found: found.to_vec(),
    });
}

/// The renewing mark of a `Kept` is set while a `Renewing` of it lives: the
/// drop clears the mark at the renewing lookup's return, at its panic, and
/// where its helper did not start.
struct Renewing(Arc<Mutex<Kept>>);

impl Drop for Renewing {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .renewing = false;
    }
}

/// `Unsent` marks an I/O error raised before the first request byte.
#[derive(Debug)]
struct Unsent;

impl fmt::Display for Unsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the request was not sent")
    }
}

impl error::Error for Unsent {}

fn unsent(kind: io::ErrorKind) -> ureq::Error {
    ureq::Error::Io(io::Error::new(kind, Unsent))
}

pub(crate) fn is_unsent(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Unsent>())
}

/// `Dial` opens a connection through ureq's default TCP and TLS chain. It
/// returns an `Unsent` `TimedOut` error when no connect time is left, and
/// marks each I/O or timeout error from the chain `Unsent`.
#[derive(Debug, Default)]
pub(crate) struct Dial(DefaultConnector);

impl Connector<()> for Dial {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        if details.timeout.after.is_zero() {
            return Err(unsent(io::ErrorKind::TimedOut));
        }
        self.0
            .connect(details, chained)
            .map_err(|error| match error {
                ureq::Error::Timeout(_) => unsent(io::ErrorKind::TimedOut),
                ureq::Error::Io(error) => unsent(error.kind()),
                error => error,
            })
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
/// target within `keep` of that record takes the recorded addresses and
/// waits for no lookup. From the age `renew` on, such a send also starts a
/// helper that looks the target up again, where no such lookup is running
/// and a helper can start. So a send waits for a lookup only where its
/// target has no recorded answer younger than `keep`, and an address
/// serves for at most `keep` behind the lookup that returned it. A kept
/// address that no longer serves fails the connect, which is `Unsent`, and
/// the send makes one attempt.
#[derive(Debug)]
pub(crate) struct Lookup {
    helpers: Workers,
    resolve: fn(&str) -> io::Result<Vec<SocketAddr>>,
    kept: Arc<Mutex<Kept>>,
    renew: Duration,
    keep: Duration,
}

impl Lookup {
    pub(crate) fn new(resolve: fn(&str) -> io::Result<Vec<SocketAddr>>) -> Self {
        Self::aged(resolve, RENEW, KEPT)
    }

    /// A `Lookup` whose sends can renew a kept answer from the age `renew`
    /// and take it while its age is below `keep`.
    pub(crate) fn aged(
        resolve: fn(&str) -> io::Result<Vec<SocketAddr>>,
        renew: Duration,
        keep: Duration,
    ) -> Self {
        Self {
            helpers: Workers::new("name lookup", LOOKUPS),
            resolve,
            kept: Arc::default(),
            renew,
            keep,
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
        let found = match target.parse::<SocketAddr>() {
            Ok(address) => vec![address],
            Err(_) => self.found(target, timeout)?,
        };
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

impl Lookup {
    /// The addresses of `target`: the kept answer where it answers
    /// `target` and its age is below `keep`, and the answer of a lookup
    /// this call waits for otherwise.
    fn found(&self, target: String, timeout: NextTimeout) -> Result<Vec<SocketAddr>, ureq::Error> {
        let taken = {
            let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            let fresh = kept
                .answer
                .as_ref()
                .filter(|answer| answer.target == target && answer.at.elapsed() < self.keep)
                .map(|answer| (answer.at.elapsed() >= self.renew, answer.found.clone()));
            let renews = matches!(fresh, Some((true, _))) && !kept.renewing;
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
        let resolve = self.resolve;
        let _the_kept_answer_serves_without_the_renewal = self.helpers.run(move || {
            let renewing = renewing;
            if let Ok(found) = resolve(&target) {
                keep(&renewing.0, &target, &found);
            }
        });
    }

    /// The lookup's time runs from this call, so what the helper's start
    /// takes of it is not waited for again. ureq's "no timeout" is a time
    /// the clock cannot add: the wait is then that time itself.
    fn wait(&self, target: String, timeout: NextTimeout) -> Result<Vec<SocketAddr>, ureq::Error> {
        let cutoff = Instant::now().checked_add(*timeout.after);
        let resolve = self.resolve;
        let kept = Arc::clone(&self.kept);
        let (sender, receiver) = mpsc::sync_channel(1);
        self.helpers
            .run(move || {
                let answer = resolve(&target);
                if let Ok(found) = &answer {
                    keep(&kept, &target, found);
                }
                let _ = sender.send(answer);
            })
            .map_err(|error| unsent(error.kind()))?;
        let left = cutoff.map_or(*timeout.after, |cutoff| {
            cutoff.saturating_duration_since(Instant::now())
        });
        match receiver.recv_timeout(left) {
            Ok(found) => found.map_err(|error| unsent(error.kind())),
            Err(RecvTimeoutError::Timeout) => Err(unsent(io::ErrorKind::TimedOut)),
            Err(RecvTimeoutError::Disconnected) => Err(unsent(io::ErrorKind::Other)),
        }
    }
}

#[cfg(test)]
#[path = "dial_tests.rs"]
mod tests;
