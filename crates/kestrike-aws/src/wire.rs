//! `Wire::send` makes at most one request per call. `Https` implements it
//! over a ureq agent that connects directly to the request host, returns
//! redirect statuses as replies, and keeps at most `IDLE_CONNECTIONS` idle
//! connections, each reused by a later send while it is younger than `IDLE_AGE`. A send
//! on a reused connection reads the reply to its own request: ureq 3.5.2
//! pools or reuses a connection only while its `is_open` holds, which the
//! transports of `dial` deny while unread bytes stand in the socket or the
//! TLS layer. `Https`
//! accepts a reply body only when the reply frames it with `Content-Length`
//! or chunked transfer coding, and only up to the request's `body_cap`.
//! `Https::new` restricts requests to `https`; the test-only `Https::plain`
//! uses `http`.

use std::error;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ureq::Agent;
use ureq::http::uri::Authority;
use ureq::http::{Response, StatusCode, Version, header};
use ureq::tls::{RootCerts, TlsConfig};

use crate::config::MAX_DEADLINE;
use crate::dial::{Dial, Lookup, Shared, unsent_step};

/// `IDLE_AGE` bounds the age at which a send still reuses an idle
/// connection.
pub const IDLE_AGE: Duration = Duration::from_secs(5);

/// `Https` retains at most `IDLE_CONNECTIONS` idle connections across all hosts; one host can use the entire
/// pool.
pub const IDLE_CONNECTIONS: usize = 4 * kestrike::storage::store::AT_ONCE;

/// The header names that control how the body is sent, which `Https::send`
/// derives from the body itself.
pub(crate) const BODY_HEADERS: [&str; 3] = ["content-length", "expect", "transfer-encoding"];

/// One POST to `/` on `host`. `Client::send` fills `headers` with the
/// signed header set, and a `Wire` sends `headers` and `body` unchanged.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    /// The endpoint authority, `host` or `host:port`. It carries no path,
    /// query or user information.
    pub host: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
    /// The largest reply body the send accepts.
    pub body_cap: usize,
}

/// `Debug` shows the host, the header names, the body length and the body
/// cap, and omits the header values.
impl fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("Request")
            .field("host", &self.host)
            .field("headers", &names)
            .field("body", &self.body.len())
            .field("body_cap", &self.body_cap)
            .finish()
    }
}

/// A reply of any status, a redirect or an error code included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// `LostAt` is the delivery evidence a lost send carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostAt {
    /// A refused request or a failed name lookup, connect or TLS handshake.
    /// `Connect` marks a send that ended before its first request byte.
    /// The store classifies such a write as `Refusal::Unsent`.
    Connect,
    /// The send may have written request bytes, so the request may have
    /// reached the service.
    Exchange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Lookup,
    Connect,
    Handshake,
    UnknownIssuer,
    Expired,
    NotValidYet,
    NotValidForName,
    /// `BadCertificate` is the fallback category for certificate faults.
    BadCertificate,
    Alert(u8),
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Lookup => "lookup",
            Self::Connect => "connect",
            Self::Handshake => "handshake",
            Self::UnknownIssuer => "unknown-issuer",
            Self::Expired => "expired",
            Self::NotValidYet => "not-valid-yet",
            Self::NotValidForName => "not-valid-for-name",
            Self::BadCertificate => "bad-certificate",
            Self::Alert(code) => return write!(f, "alert-{code}"),
        })
    }
}

/// `kind` names a category: `TimedOut` for a send that reached its
/// deadline, `FileTooLarge` for a reply head or body past its limit,
/// `InvalidData` for a malformed or unframed reply, `InvalidInput` for a
/// request the transport refuses, `NotFound` for a host with no usable
/// address, `WouldBlock` for a lookup refused while the resolver is busy,
/// the I/O error's own kind for other I/O failures, and `Other` for the
/// remaining transport errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lost {
    pub at: LostAt,
    pub step: Option<Step>,
    pub kind: io::ErrorKind,
}

impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "send lost at {:?}: {}", self.at, self.kind)
    }
}

impl error::Error for Lost {}

pub trait Wire {
    /// `send` makes at most one HTTP request: a POST of `request` to `/` on
    /// its host, returning at `deadline` plus the slack of the
    /// implementation's blocking waits.
    ///
    /// # Errors
    ///
    /// `send` returns `Lost` if it ends before receiving a complete reply.
    /// An implementation reports `LostAt::Connect` only for a send that wrote no request byte.
    fn send(&self, request: &Request<'_>, deadline: Instant) -> Result<Reply, Lost>;

    /// `send_all` sends each request once under `deadline` and returns the results in input order. This default
    /// sends them in order.
    fn send_all(&self, requests: &[Request<'_>], deadline: Instant) -> Vec<Result<Reply, Lost>> {
        requests
            .iter()
            .map(|request| self.send(request, deadline))
            .collect()
    }

    /// `send_led` is `send_all` with the last request under `lead` and every other request under `deadline`.
    /// This default sends them in order.
    fn send_led(
        &self,
        requests: &[Request<'_>],
        deadline: Instant,
        lead: Instant,
    ) -> Vec<Result<Reply, Lost>> {
        let last = requests.len().saturating_sub(1);
        let limit = |at| if at == last { lead } else { deadline };
        (requests.iter().enumerate())
            .map(|(at, request)| self.send(request, limit(at)))
            .collect()
    }
}

/// `Https` is the production `Wire`. Each send refuses a deadline more than
/// `MAX_DEADLINE` away and sets ureq's global timeout to the time left,
/// sampled after the request is built. A send returns at the deadline plus
/// the slack of its blocking waits: the kernel can end a socket timeout
/// late by up to its timer granularity, ureq gives each connect attempt at
/// least 10 ms and splits the connect time among a host's addresses, and
/// ureq gives each socket write of a body larger than the socket buffer
/// the time left when the body write began.
///
/// The agent asks `Lookup` for the host's addresses at every send, a send
/// that reuses the idle connection included. `Lookup` answers from its kept
/// answer where it holds one for the host (KEPT-ANSWER in `dial`), and
/// from a lookup on one of its at most `LOOKUPS` helper threads otherwise.
/// Each new connection builds its own TLS client configuration and runs a
/// full handshake.
///
/// ureq-proto logs the bytes of each request head, the `authorization`
/// and `x-amz-security-token` values included, and of each reply head and
/// body at `log` level `trace`. A binary that sends through `Https` keeps
/// `trace` off for the `ureq` and `ureq_proto` targets.
pub struct Https {
    agent: Agent,
    scheme: &'static str,
    lookup: Arc<Lookup>,
}

impl Https {
    pub fn new() -> Self {
        Self::build(true, Lookup::default(), RootCerts::WebPki)
    }

    #[cfg(test)]
    pub(crate) fn plain() -> Self {
        Self::build(false, Lookup::default(), RootCerts::WebPki)
    }

    #[cfg(test)]
    pub(crate) fn resolving(resolve: fn(&str) -> io::Result<Vec<std::net::SocketAddr>>) -> Self {
        Self::build(false, Lookup::new(resolve), RootCerts::WebPki)
    }

    fn build(https: bool, lookup: Lookup, roots: RootCerts) -> Self {
        let config = Agent::config_builder()
            .https_only(https)
            .proxy(None)
            .tls_config(TlsConfig::builder().root_certs(roots).build())
            .max_redirects(0)
            .http_status_as_error(false)
            .max_idle_connections(IDLE_CONNECTIONS)
            .max_idle_connections_per_host(IDLE_CONNECTIONS)
            .max_idle_age(IDLE_AGE)
            .build();
        let lookup = Arc::new(lookup);
        Self {
            agent: Agent::with_parts(config, Dial::default(), Shared(Arc::clone(&lookup))),
            scheme: if https { "https" } else { "http" },
            lookup,
        }
    }
}

impl Default for Https {
    fn default() -> Self {
        Self::new()
    }
}

impl Wire for Https {
    fn send(&self, request: &Request<'_>, deadline: Instant) -> Result<Reply, Lost> {
        let refused = |kind| Lost {
            at: LostAt::Connect,
            step: None,
            kind,
        };
        let controls_body = request.headers.iter().any(|(name, _)| {
            BODY_HEADERS
                .iter()
                .any(|reserved| name.eq_ignore_ascii_case(reserved))
        });
        let authority = request
            .host
            .parse::<Authority>()
            .ok()
            .filter(|authority| !authority.as_str().contains('@'));
        let Some(authority) = authority.filter(|_| !controls_body) else {
            return Err(refused(io::ErrorKind::InvalidInput));
        };
        let mut builder = self.agent.post(format!("{}://{authority}/", self.scheme));
        for (name, value) in request.headers {
            builder = builder.header(name, value);
        }
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or(refused(io::ErrorKind::TimedOut))?;
        if left > MAX_DEADLINE {
            return Err(refused(io::ErrorKind::InvalidInput));
        }
        let mut response = builder
            .config()
            .timeout_global(Some(left))
            .build()
            .send(request.body)
            .map_err(lost)?;
        let cap = u64::try_from(request.body_cap).unwrap_or(u64::MAX);
        let exchange = |kind| Lost {
            at: LostAt::Exchange,
            step: None,
            kind,
        };
        match framing(&response) {
            Framing::Unframed => return Err(exchange(io::ErrorKind::InvalidData)),
            Framing::Length(length) if length > cap => {
                return Err(exchange(io::ErrorKind::FileTooLarge));
            }
            Framing::Length(_) | Framing::Chunked | Framing::Empty => {}
        }
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(cap)
            .read_to_vec()
            .map_err(|error| exchange(lost(error).kind))?;
        Ok(Reply { status, body })
    }

    /// `Https::send_all` allows requests to overlap under the shared `deadline`. A request whose thread fails to
    /// start reports `LostAt::Connect`.
    fn send_all(&self, requests: &[Request<'_>], deadline: Instant) -> Vec<Result<Reply, Lost>> {
        self.send_led(requests, deadline, deadline)
    }

    /// `Https::send_led` allows requests to overlap.
    fn send_led(
        &self,
        requests: &[Request<'_>],
        deadline: Instant,
        lead: Instant,
    ) -> Vec<Result<Reply, Lost>> {
        let Some((first, rest)) = requests.split_first() else {
            return Vec::new();
        };
        if let Err(unresolved) = self.resolved(requests, deadline) {
            return requests.iter().map(|_| Err(unresolved)).collect();
        }
        let limit = |at: usize| {
            if at + 1 == requests.len() {
                lead
            } else {
                deadline
            }
        };
        thread::scope(|scope| {
            let started: Vec<_> = (rest.iter().enumerate())
                .map(|(at, request)| {
                    let limit = limit(at + 1);
                    thread::Builder::new().spawn_scoped(scope, move || self.send(request, limit))
                })
                .collect();
            let mut results = vec![self.send(first, limit(0))];
            results.extend(started.into_iter().map(joined));
            results
        })
    }
}

impl Https {
    fn resolved(&self, requests: &[Request<'_>], deadline: Instant) -> Result<(), Lost> {
        let left = deadline.saturating_duration_since(Instant::now());
        let Some((first, rest)) = requests.split_first() else {
            return Ok(());
        };
        let one_host = rest.iter().all(|request| request.host == first.host);
        if rest.is_empty() || !one_host || left.is_zero() || left > MAX_DEADLINE {
            return Ok(());
        }
        match format!("{}://{}/", self.scheme, first.host).parse() {
            Ok(uri) => self.lookup.kept_for(&uri, left).map_err(lost),
            Err(_) => Ok(()),
        }
    }
}

fn joined(
    started: io::Result<thread::ScopedJoinHandle<'_, Result<Reply, Lost>>>,
) -> Result<Reply, Lost> {
    let lost = |at, kind| Lost {
        at,
        step: None,
        kind,
    };
    match started {
        Ok(sender) => sender
            .join()
            .unwrap_or(Err(lost(LostAt::Exchange, io::ErrorKind::Other))),
        Err(error) => Err(lost(LostAt::Connect, error.kind())),
    }
}

enum Framing {
    /// The status carries no body.
    Empty,
    Length(u64),
    Chunked,
    /// The body ends only where the connection closes, so a reset or an
    /// unclean TLS close reads the same as its end.
    Unframed,
}

/// `framing` reads how the reply head delimits the body, by the rules
/// ureq-proto 0.7.1 applies: `chunked` counts as one comma-separated,
/// trimmed, case-insensitive element of a `Transfer-Encoding` value, except
/// on an HTTP/1.0 reply. ureq has already refused `Content-Length` values
/// that disagree, so the first element of the first value stands for all.
fn framing<B>(response: &Response<B>) -> Framing {
    let status = response.status();
    if status.is_informational()
        || status == StatusCode::NO_CONTENT
        || status == StatusCode::NOT_MODIFIED
    {
        return Framing::Empty;
    }
    let headers = response.headers();
    let codings = headers.get_all(header::TRANSFER_ENCODING);
    let chunked = codings
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|coding| coding.trim().eq_ignore_ascii_case("chunked"));
    if chunked && response.version() != Version::HTTP_10 {
        return Framing::Chunked;
    }
    // `Transfer-Encoding` takes precedence over `Content-Length` (RFC 9112,
    // section 6.3).
    if codings.iter().next().is_some() {
        return Framing::Unframed;
    }
    headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .and_then(|value| value.trim().parse().ok())
        .map_or(Framing::Unframed, Framing::Length)
}

/// `lost` classifies a ureq 3.5.2 error raised while the request is sent
/// and its reply head read. `Connect` covers an error `Dial` or `Lookup`
/// marked `Unsent`, an empty address list, and a URI, header or TLS
/// configuration refusal, all raised before the first request byte. Every
/// other error reports `Exchange`.
fn lost(error: ureq::Error) -> Lost {
    use io::ErrorKind;
    use ureq::Error;
    let (at, step, kind) = match &error {
        Error::Io(io) => match unsent_step(io) {
            Some(step) => (LostAt::Connect, Some(step), io.kind()),
            None => (LostAt::Exchange, None, io.kind()),
        },
        Error::HostNotFound => (LostAt::Connect, Some(Step::Lookup), ErrorKind::NotFound),
        Error::BadUri(_) | Error::Http(_) => (LostAt::Connect, None, ErrorKind::InvalidInput),
        Error::ConnectionFailed
        | Error::RequireHttpsOnly(_)
        | Error::TlsRequired
        | Error::Tls(_)
        | Error::Rustls(_) => (LostAt::Connect, None, ErrorKind::Other),
        Error::Timeout(_) => (LostAt::Exchange, None, ErrorKind::TimedOut),
        Error::BodyExceedsLimit(_) | Error::LargeResponseHeader(..) => {
            (LostAt::Exchange, None, ErrorKind::FileTooLarge)
        }
        Error::Protocol(_) => (LostAt::Exchange, None, ErrorKind::InvalidData),
        _ => (LostAt::Exchange, None, ErrorKind::Other),
    };
    Lost { at, step, kind }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
