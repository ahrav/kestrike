//! `Role` obtains instance-role credentials through IMDSv2. `Role::keys`
//! attempts one refresh per call when credentials are absent, expired,
//! valid for less than `REFRESH_MARGIN`, or refused by the service they
//! signed for, and keeps unexpired credentials in use when the refresh
//! fails. A call that holds unexpired credentials skips the refresh when
//! the last refresh attempted was under the same deadline, so the pages of
//! one paged read attempt at most one refresh while their credentials stay
//! unexpired. It also skips the refresh when the last refresh began less
//! than `REFRESH_SPACING` before the call's first clock reading: with an
//! advancing credential clock, calls inside `REFRESH_MARGIN` or behind a
//! refusal attempt at most one refresh per `REFRESH_SPACING` while their
//! credentials stay unexpired. A call that holds none always
//! attempts one. The caller waits for the refresh for at
//! most `REFRESH_WAIT` clipped to the call's deadline; while it holds
//! unexpired credentials it waits for at most half the time left, so the
//! send keeps the other half. `keys` checks the credentials it returns
//! against one clock reading and returns that reading for signing.
//!
//! A refresh that fails names what its metadata request met by its error
//! kind (`kind`): the service's refusals read by their status, and every
//! other failure keeps the kind of its own error.

use std::io;
use std::net::SocketAddr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use kept_threads::Workers;
use kestrike::bind::{Answered, ENDPOINT, Imds, LIMITS, Limits, Metadata};

use crate::clock::{Clock, parse_utc};
use crate::sign::Keys;

/// A call refreshes when less than `REFRESH_MARGIN` of the held
/// credentials' lifetime remains, or when they are marked as refused,
/// unless the last refresh attempted was under the same deadline or began
/// inside `REFRESH_SPACING`. Both exceptions hold only while the held
/// credentials are unexpired.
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

pub(crate) const REFRESHERS: usize = 2;

const REFRESH_BOUND: Duration = Duration::from_millis(1500);

/// `Role::at` gives each role `BOUNDS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bounds {
    /// The longest a call waits for a refresh.
    wait: Duration,
    limits: Limits,
    /// A refresh starts each metadata request within this time of its own start.
    starts: Duration,
}

const BOUNDS: Bounds = Bounds {
    wait: REFRESH_WAIT,
    limits: Limits {
        io: REFRESH_WAIT,
        total: REFRESH_WAIT,
        bytes: LIMITS.bytes,
    },
    starts: REFRESH_BOUND.saturating_sub(REFRESH_WAIT),
};

const LISTING: &str = "iam/security-credentials/";

/// The names of the error codes by which DynamoDB, in the first three, and
/// EC2 refuse a request's credentials or the action they ask for. Each can
/// come while the credentials are unexpired, as behind a revocation of the
/// role's sessions. `InvalidSignatureException` is left out: a role's
/// document gives a key and its secret together, so a signature that does
/// not match is taken as a fault of the request and as no sign that new
/// credentials would help.
const REFUSALS: [&str; 6] = [
    "AccessDeniedException",
    "ExpiredTokenException",
    "UnrecognizedClientException",
    "AuthFailure",
    "RequestExpired",
    "UnauthorizedOperation",
];

/// `Role` holds the instance role's latest credentials and refreshes them
/// from the IMDSv2 service at its endpoint.
#[derive(Debug)]
pub struct Role {
    endpoint: SocketAddr,
    bounds: Bounds,
    held: Option<Held>,
    /// The deadline of the last refresh attempted.
    attempted: Option<Instant>,
    /// The clock reading at which the last refresh began.
    begun: Option<SystemTime>,
    running: Option<Receiver<Refreshed>>,
    /// The threads that read the metadata service for this role.
    helpers: Workers,
}

#[derive(Debug)]
struct Held {
    keys: Keys,
    expiry: SystemTime,
    /// A reply refused a request signed with `keys`. The credentials of a
    /// later refresh start without the mark, the same keys included.
    refused: bool,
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
        Self {
            endpoint,
            bounds: BOUNDS,
            held: None,
            attempted: None,
            begun: None,
            running: None,
            helpers: Workers::new("credential refresh", REFRESHERS),
        }
    }

    /// `answered` marks the held credentials as refused where they signed
    /// `headers`, those of the request that the reply answers, and the name
    /// of `code`, the reply's error code, is one of `REFUSALS`. The name is
    /// the part behind the last `#`. A refresh can replace the credentials
    /// between the signature and the reply.
    pub(crate) fn answered(&mut self, headers: &[(String, String)], code: &str) {
        let name = code.rsplit_once('#').map_or(code, |(_, name)| name);
        if let Some(held) = &mut self.held {
            let signer = format!("Credential={}/", held.keys.access_key_id);
            let signed = headers.iter().any(|(_, value)| value.contains(&signer));
            held.refused |= signed && REFUSALS.contains(&name);
        }
    }

    /// `keys` returns the credentials to sign with and the clock reading
    /// at which they are unexpired. It drops held credentials that
    /// `clock`'s first reading finds expired, and refreshes once when no
    /// credentials are held, when they are marked as refused, or when
    /// their remaining lifetime is less than `REFRESH_MARGIN` at that
    /// reading. With unexpired credentials held, it skips the refresh when
    /// the last refresh attempted was under the
    /// same `deadline`, or began less than `REFRESH_SPACING` before that
    /// reading; a reading earlier than the last refresh's start counts as
    /// past the spacing. After a refresh it reads `clock` again and checks
    /// the credentials against that reading.
    ///
    /// A refresh whose wait is zero under `deadline` fails as `TimedOut`
    /// and leaves the last refresh's deadline and start in place: the
    /// deadline check compares against that deadline and the spacing
    /// check measures from that start.
    ///
    /// # Errors
    ///
    /// `keys` returns the refresh's error kind, `InvalidData` for a fetched
    /// document already expired, when the refresh fails and no unexpired
    /// credentials remain at the reading taken after it. It then drops the
    /// expired credentials.
    pub(crate) fn keys(
        &mut self,
        clock: &impl Clock,
        deadline: Instant,
    ) -> Result<(&Keys, SystemTime), io::ErrorKind> {
        let mut now = clock.now();
        self.take_late(now);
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
        let refused = self.held.as_ref().is_some_and(|held| held.refused);
        if (refused || left.is_none_or(|left| left < REFRESH_MARGIN)) && !attempted {
            let start = Instant::now();
            let time_left = deadline.saturating_duration_since(start);
            let wait = refresh_wait(time_left, left.is_some(), self.bounds.wait);
            let refreshed = if wait.is_zero() {
                Err(io::ErrorKind::TimedOut)
            } else {
                self.attempted = Some(deadline);
                self.begun = Some(now);
                self.refresh(start + wait)
            };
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

    fn take_late(&mut self, now: SystemTime) {
        let Some(running) = &self.running else {
            return;
        };
        let late = match running.try_recv() {
            Err(TryRecvError::Empty) => return,
            late => late,
        };
        self.running = None;
        if let Ok(Ok(held)) = late
            && !held.remaining(now).is_zero()
        {
            self.held = Some(held);
        }
    }

    fn refresh(&mut self, cutoff: Instant) -> Refreshed {
        if let Some(running) = self.running.take() {
            match collect(&running, cutoff) {
                None => {
                    self.running = Some(running);
                    return Err(io::ErrorKind::TimedOut);
                }
                Some(Ok(fresh)) => return Ok(fresh),
                Some(Err(_)) => {}
            }
        }
        let running = begin(self.endpoint, &self.helpers, self.bounds)?;
        collect(&running, cutoff).unwrap_or_else(|| {
            self.running = Some(running);
            Err(io::ErrorKind::TimedOut)
        })
    }
}

type Refreshed = Result<Held, io::ErrorKind>;

fn begin(
    endpoint: SocketAddr,
    helpers: &Workers,
    bounds: Bounds,
) -> Result<Receiver<Refreshed>, io::ErrorKind> {
    let cutoff = Instant::now() + bounds.starts;
    let (sender, receiver) = mpsc::sync_channel(1);
    helpers
        .run(move || {
            let _ = sender.send(read(endpoint, bounds.limits, cutoff));
        })
        .map_err(|error| error.kind())?;
    Ok(receiver)
}

/// `refresh_wait` is `most` clipped to `left`, the time before the
/// call's deadline, or to half of `left` when `held` says unexpired
/// credentials remain, so the send keeps the other half.
fn refresh_wait(left: Duration, held: bool, most: Duration) -> Duration {
    if held { left / 2 } else { left }.min(most)
}

fn collect(receiver: &Receiver<Refreshed>, cutoff: Instant) -> Option<Refreshed> {
    match receiver.recv_timeout(cutoff.saturating_duration_since(Instant::now())) {
        Ok(refreshed) => Some(refreshed),
        Err(RecvTimeoutError::Timeout) => None,
        Err(RecvTimeoutError::Disconnected) => Some(Err(io::ErrorKind::Other)),
    }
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
    match Answered::of(&error) {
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
        refused: false,
    })
}

#[cfg(test)]
impl Role {
    fn under(self, bounds: Bounds) -> Self {
        Self { bounds, ..self }
    }

    /// `holding` holds `keys` until `expiry` and refreshes from the service
    /// at `endpoint`. A call whose clock reads at least `REFRESH_MARGIN`
    /// before `expiry` signs with `keys` and sends no metadata request.
    pub(crate) fn holding(keys: Keys, expiry: SystemTime, endpoint: SocketAddr) -> Self {
        Self {
            held: Some(Held {
                keys,
                expiry,
                refused: false,
            }),
            ..Self::at(endpoint)
        }
    }
}

#[cfg(test)]
#[path = "credentials_tests.rs"]
mod tests;
