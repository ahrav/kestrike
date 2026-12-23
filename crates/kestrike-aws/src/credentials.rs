//! `Role` obtains instance-role credentials through IMDSv2. `Role::keys`
//! attempts one refresh per call when credentials are absent, expired, or
//! valid for less than `REFRESH_MARGIN`, and keeps unexpired credentials in
//! use when the refresh fails. A call that holds unexpired credentials
//! skips the refresh when the last refresh attempted was under the same
//! deadline, so the pages of one paged read attempt at most one refresh
//! while their credentials stay unexpired. It also skips the refresh when
//! the last refresh began less than `REFRESH_SPACING` before the call's
//! first clock reading: with an advancing credential clock, calls inside
//! `REFRESH_MARGIN` attempt at most one refresh per `REFRESH_SPACING`
//! while their credentials stay unexpired. A call that holds none always
//! attempts one. The caller waits for the refresh for at
//! most `REFRESH_WAIT` clipped to the call's deadline; while it holds
//! unexpired credentials it waits for at most half the time left, so the
//! send keeps the other half. `keys` checks the credentials it returns
//! against one clock reading and returns that reading for signing.
//!
//! A refresh that fails names what its metadata request met by its error
//! kind (`kind`): the service's refusals read by their status, and every
//! other failure keeps the kind of its own error.
//!
//! The refresh runs on one of the role's helper threads, of which a role
//! keeps at most `REFRESHERS`. A refresh that finds each of them still
//! inside a request of an earlier refresh is refused with `WouldBlock`,
//! and so is one that needs a new helper while the process's orphans are
//! at their bound (`kept_threads::LIVE_ORPHANS`).
//!
//! Clones of a `Role` share one state: the credentials, the refresh
//! spacing and the helper threads. The clients of one process that sign
//! with clones of one role therefore attempt one refresh between them per
//! `REFRESH_SPACING` while their credentials stay unexpired, and a refresh
//! one of them fetched serves them all. A call holds the shared state for
//! its refresh, so a clone's call on another thread waits for that refresh.

use std::io;
use std::net::SocketAddr;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use kept_threads::Workers;
use kestrike::bind::{ENDPOINT, Imds, ImdsStatus, LIMITS, Limits, Metadata};

use crate::clock::{Clock, parse_utc};
use crate::sign::Keys;

/// A call refreshes when less than `REFRESH_MARGIN` of the held
/// credentials' lifetime remains, unless the last refresh attempted was
/// under the same deadline.
pub const REFRESH_MARGIN: Duration = Duration::from_secs(10 * 60);

/// The longest a call waits for a refresh.
pub const REFRESH_WAIT: Duration = Duration::from_millis(500);

/// A call that holds unexpired credentials skips the refresh when the
/// clock that dates them shows an elapsed time in `[0, REFRESH_SPACING)`
/// since the last refresh began. Such a call signs with the held
/// credentials.
pub const REFRESH_SPACING: Duration = Duration::from_secs(5);

/// Each refresh opens its own session with this lifetime in seconds.
const TOKEN_TTL: u32 = 60;

/// The helper threads a role keeps. A helper whose request outlives its
/// refresh's wait stays in that request for up to one wait more, so the
/// next refresh takes the second helper.
pub(crate) const REFRESHERS: usize = 2;

const LISTING: &str = "iam/security-credentials/";

/// `Role` holds the instance role's latest credentials and refreshes them
/// from the IMDSv2 service at its endpoint. A clone shares the state of
/// the role it was cloned from.
#[derive(Debug, Clone)]
pub struct Role(Arc<Mutex<Shared>>);

/// The state the clones of one `Role` share.
#[derive(Debug)]
struct Shared {
    endpoint: SocketAddr,
    held: Option<Held>,
    /// The deadline of the last refresh attempted.
    attempted: Option<Instant>,
    /// The clock reading at which the last refresh began.
    begun: Option<SystemTime>,
    /// The threads that read the metadata service for this role.
    helpers: Workers,
}

#[derive(Debug)]
struct Held {
    keys: Keys,
    expiry: SystemTime,
}

impl Held {
    /// `remaining` is zero from `expiry` on.
    fn remaining(&self, now: SystemTime) -> Duration {
        self.expiry.duration_since(now).unwrap_or_default()
    }
}

impl Role {
    /// `Role::instance` reads credentials from the instance metadata
    /// service at `bind::ENDPOINT`. The first `Client::send` fetches them.
    pub fn instance() -> Self {
        Self::at(SocketAddr::from(ENDPOINT))
    }

    /// `at` reads credentials through IMDSv2 from the service at
    /// `endpoint`.
    pub(crate) fn at(endpoint: SocketAddr) -> Self {
        Self(Arc::new(Mutex::new(Shared {
            endpoint,
            held: None,
            attempted: None,
            begun: None,
            helpers: Workers::new("credential refresh", REFRESHERS),
        })))
    }

    /// The state this role shares with its clones. Every field holds a whole value between two statements of
    /// `Shared::keys`, so the state a panicked call left is taken as it stands.
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `keys` is [`Shared::keys`] over the state this role shares with its
    /// clones, with the keys copied out of it.
    pub(crate) fn keys(
        &mut self,
        clock: &impl Clock,
        deadline: Instant,
    ) -> Result<(Keys, SystemTime), io::ErrorKind> {
        let mut shared = self.shared();
        let (keys, now) = shared.keys(clock, deadline)?;
        Ok((keys.clone(), now))
    }
}

impl Shared {
    /// `keys` returns the credentials to sign with and the clock reading
    /// at which they are unexpired. It drops held credentials that
    /// `clock`'s first reading finds expired, and refreshes once when no
    /// credentials are held or their remaining lifetime is less than
    /// `REFRESH_MARGIN` at that reading. With unexpired credentials held,
    /// it skips the refresh when the last refresh attempted was under the
    /// same `deadline`, or began less than `REFRESH_SPACING` before that
    /// reading; a reading earlier than the last refresh's start counts as
    /// past the spacing. After a refresh it reads `clock` again and checks
    /// the credentials against that reading.
    ///
    /// # Errors
    ///
    /// `keys` returns the refresh's error kind, `InvalidData` for a fetched
    /// document already expired, when the refresh fails and no unexpired
    /// credentials remain at the reading taken after it. It then drops the
    /// expired credentials.
    fn keys(
        &mut self,
        clock: &impl Clock,
        deadline: Instant,
    ) -> Result<(&Keys, SystemTime), io::ErrorKind> {
        let mut now = clock.now();
        if self
            .held
            .as_ref()
            .is_some_and(|held| held.remaining(now).is_zero())
        {
            self.held = None;
        }
        let left = self.held.as_ref().map(|held| held.remaining(now));
        let spaced = self.begun.is_some_and(|begun| {
            now.duration_since(begun)
                .is_ok_and(|since| since < REFRESH_SPACING)
        });
        let attempted = left.is_some() && (self.attempted == Some(deadline) || spaced);
        if left.is_none_or(|left| left < REFRESH_MARGIN) && !attempted {
            self.attempted = Some(deadline);
            self.begun = Some(now);
            let refreshed = fetch(self.endpoint, deadline, left.is_some(), &self.helpers);
            now = clock.now();
            match refreshed.and_then(|held| {
                if held.remaining(now).is_zero() {
                    Err(io::ErrorKind::InvalidData)
                } else {
                    Ok(held)
                }
            }) {
                Ok(held) => self.held = Some(held),
                Err(kind)
                    if self
                        .held
                        .as_ref()
                        .is_none_or(|held| held.remaining(now).is_zero()) =>
                {
                    self.held = None;
                    return Err(kind);
                }
                Err(_) => {}
            }
        }
        let held = self
            .held
            .as_ref()
            .expect("a successful refresh or an unexpired fallback leaves credentials held");
        Ok((&held.keys, now))
    }
}

/// `fetch` reads the role name and then its credential document through
/// one IMDSv2 session on a thread of `helpers`, and waits for the helper's
/// result until a cutoff `refresh_wait` after the call to `fetch`. Each of
/// the helper's three requests, the session token, the listing and the
/// document, may take the whole wait, and the helper checks the cutoff
/// before it starts each one. A request already started can run on for up
/// to one wait after `fetch` returns, and its helper is busy until then.
///
/// # Errors
///
/// `TimedOut` when no time is left or the cutoff passes first,
/// `WouldBlock` when every helper is busy or none may start, the operating
/// system's error kind for a helper that cannot start, `Other` for a
/// helper that ended without a result, and otherwise the kind of the
/// read's own error.
fn fetch(
    endpoint: SocketAddr,
    deadline: Instant,
    held: bool,
    helpers: &Workers,
) -> Result<Held, io::ErrorKind> {
    let start = Instant::now();
    let wait = refresh_wait(deadline.saturating_duration_since(start), held);
    if wait.is_zero() {
        return Err(io::ErrorKind::TimedOut);
    }
    let cutoff = start + wait;
    let limits = Limits {
        io: wait,
        total: wait,
        bytes: LIMITS.bytes,
    };
    let (sender, receiver) = mpsc::sync_channel(1);
    helpers
        .run(move || {
            let _ = sender.send(read(endpoint, limits, cutoff));
        })
        .map_err(|error| error.kind())?;
    collect(&receiver, cutoff)
}

/// `refresh_wait` is `REFRESH_WAIT` clipped to `left`, the time before the
/// call's deadline, or to half of `left` when `held` says unexpired
/// credentials remain, so the send keeps the other half.
fn refresh_wait(left: Duration, held: bool) -> Duration {
    if held { left / 2 } else { left }.min(REFRESH_WAIT)
}

/// `collect` waits for the helper's result until `cutoff`. It returns
/// `TimedOut` when the cutoff passes first and `Other` when the helper
/// ends without sending a result.
fn collect(
    receiver: &mpsc::Receiver<Result<Held, io::ErrorKind>>,
    cutoff: Instant,
) -> Result<Held, io::ErrorKind> {
    receiver
        .recv_timeout(cutoff.saturating_duration_since(Instant::now()))
        .map_err(|error| match error {
            RecvTimeoutError::Timeout => io::ErrorKind::TimedOut,
            RecvTimeoutError::Disconnected => io::ErrorKind::Other,
        })?
}

/// The kind a failed metadata request gives its refresh. A response of a
/// status reads by that status: 403, which the service answers while the
/// instance's metadata options turn it off or refuse the request, as
/// `PermissionDenied`; 401, its answer to a session token it does not
/// accept, as `InvalidInput`; and 429 and 503, its answers to a request to
/// send again, as `ResourceBusy`. Every other error keeps its own kind:
/// `NotFound` for 404, `InvalidData` for another status or a response
/// outside the HTTP framing, `TimedOut` for a request with no answer inside
/// its wait, and the connect's or the write's kind.
fn kind(error: io::Error) -> io::ErrorKind {
    match ImdsStatus::of(&error) {
        Some(403) => io::ErrorKind::PermissionDenied,
        Some(401) => io::ErrorKind::InvalidInput,
        Some(429 | 503) => io::ErrorKind::ResourceBusy,
        _ => error.kind(),
    }
}

/// `read` requires exactly one role in the listing and uses `is_role_name`
/// to validate its name as a single path segment before appending it to
/// `LISTING`. It starts each metadata request only before `cutoff`.
fn read(endpoint: SocketAddr, limits: Limits, cutoff: Instant) -> Result<Held, io::ErrorKind> {
    let before_cutoff = || {
        if Instant::now() < cutoff {
            Ok(())
        } else {
            Err(io::ErrorKind::TimedOut)
        }
    };
    before_cutoff()?;
    let imds = Imds::open(endpoint, limits, TOKEN_TTL).map_err(kind)?;
    before_cutoff()?;
    let listing = imds.get(LISTING).map_err(kind)?;
    let mut lines = listing.lines();
    let role = lines
        .next()
        .filter(|role| is_role_name(role))
        .ok_or(io::ErrorKind::InvalidData)?;
    if lines.any(|line| !line.is_empty()) {
        return Err(io::ErrorKind::InvalidData);
    }
    before_cutoff()?;
    let document = imds.get(&format!("{LISTING}{role}")).map_err(kind)?;
    parse(&document).ok_or(io::ErrorKind::InvalidData)
}

fn is_role_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+=,.@_-".contains(&byte))
}

fn parse(document: &str) -> Option<Held> {
    let value: serde_json::Value = serde_json::from_str(document).ok()?;
    let field = |name: &str| {
        value
            .get(name)
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic()))
    };
    if field("Code")? != "Success" {
        return None;
    }
    Some(Held {
        keys: Keys {
            access_key_id: field("AccessKeyId")?.to_owned(),
            secret_access_key: field("SecretAccessKey")?.to_owned(),
            session_token: Some(field("Token")?.to_owned()),
        },
        expiry: parse_utc(field("Expiration")?)?,
    })
}

#[cfg(test)]
impl Role {
    /// `holding` holds `keys` until `expiry` and refreshes from the service
    /// at `endpoint`. A call whose clock reads at least `REFRESH_MARGIN`
    /// before `expiry` signs with `keys` and sends no metadata request.
    pub(crate) fn holding(keys: Keys, expiry: SystemTime, endpoint: SocketAddr) -> Self {
        let role = Self::at(endpoint);
        role.shared().held = Some(Held { keys, expiry });
        role
    }
}

#[cfg(test)]
#[path = "credentials_tests.rs"]
mod tests;
