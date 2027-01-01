//! `Client::send` runs one AWS call under one deadline, `Service::deadline`
//! after the call starts. Credential lookup and `Wire::send` share that
//! deadline. A coded reply, a redirect or an error status included,
//! returns as `Ok`; `Fault` reports a call that ended before receiving a
//! complete reply. The error code of a 4xx reply goes to the client's
//! `Role`, which reads its credentials anew behind a refusal of them; the
//! refused call is not sent again.

use std::error;
use std::fmt;
use std::io;
use std::time::{Duration, Instant};

use crate::clock::Clock;
use crate::config::Config;
use crate::credentials::Role;
use crate::dynamo;
use crate::ec2;
use crate::sign::{ADDED, Scope, sign};
use crate::wire::{BODY_HEADERS, Lost, LostAt, Reply, Request, Step, Wire};

/// One AWS operation: its header names stay distinct from each other and
/// from the names `Client::send` reserves.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    /// `Fault::action` identifies the failed operation by this name.
    pub action: &'static str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: &'a [u8],
}

/// `Stage` is how far a failed call got, as delivery evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The credential refresh failed, and the call ended before
    /// `Wire::send`.
    Credentials,
    /// The call ended before its first request-byte write.
    Connect,
    /// The call may have written request bytes, so the request may have
    /// reached the service, and the call ended before a complete reply
    /// arrived.
    Exchange,
}

/// `Fault` reports a call that ended without a complete reply.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    pub action: &'static str,
    pub stage: Stage,
    pub step: Option<Step>,
    /// `kind` preserves the `io::ErrorKind` returned by credential lookup
    /// or `Wire::send`.
    pub kind: io::ErrorKind,
    /// The time from the start of the call to the fault: from the start of
    /// `Client::send`, or, for a page of a paged read, from the start of
    /// that page's request. The calls of `Client::send_all` start with the
    /// group, and a fault of the wire reads the time at which the whole
    /// group had ended, also where that call was lost at once. A fault
    /// ahead of the wire, as at the credentials, reads its own.
    pub elapsed: Duration,
}

impl fmt::Debug for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut fault = f.debug_struct("Fault");
        fault
            .field("action", &self.action)
            .field("stage", &self.stage);
        if let Some(step) = self.step {
            fault.field("step", &format_args!("{step}"));
        }
        fault
            .field("kind", &self.kind)
            .field("elapsed", &self.elapsed)
            .finish()
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed at {:?}", self.action, self.stage)?;
        if let Some(step) = self.step {
            write!(f, " (step: {step})")?;
        }
        write!(f, " after {:?}: {}", self.elapsed, self.kind)
    }
}

impl error::Error for Fault {}

pub(crate) fn once_more<T, E>(
    mut call: impl FnMut() -> Result<T, E>,
    fault: impl Fn(&E) -> Option<Fault>,
) -> Result<T, E> {
    let first = call();
    let waited = first.as_ref().err().and_then(fault).is_some_and(|fault| {
        fault.stage == Stage::Credentials && fault.kind == io::ErrorKind::TimedOut
    });
    if waited { call() } else { first }
}

/// `Client` sends calls to one AWS service endpoint, signed with the
/// instance role's credentials and dated by its `Clock`.
pub struct Client<W, C> {
    config: Config,
    wire: W,
    role: Role,
    clock: C,
}

#[cfg(test)]
impl<W, C> Client<W, C> {
    pub(crate) fn role(&self) -> &Role {
        &self.role
    }
}

impl<W: Wire, C: Clock> Client<W, C> {
    pub fn new(config: Config, wire: W, role: Role, clock: C) -> Self {
        Self {
            config,
            wire,
            role,
            clock,
        }
    }

    /// Whether the client signs for the EC2 service, the service
    /// `config::EC2` names.
    pub(crate) fn is_ec2(&self) -> bool {
        self.config.service.name == crate::config::EC2.name
    }

    pub(crate) fn region(&self) -> &str {
        &self.config.region
    }

    /// `send` signs `call` and sends it through the wire with at most one
    /// HTTP request, under one deadline, `Service::deadline` after `send`
    /// starts, which the credential refresh and the wire share. The
    /// signature is dated by the clock reading at which the credentials
    /// were checked unexpired.
    ///
    /// # Errors
    ///
    /// `send` returns a `Stage::Connect` fault of kind `InvalidInput`,
    /// before any credential or network request, when two names in
    /// `call.headers` match after ASCII lowercasing or a lowercased name is
    /// one `sign` adds (`authorization`, `host`, `x-amz-date`,
    /// `x-amz-security-token`) or one in `BODY_HEADERS`. The wire controls
    /// request-body framing. `send` returns a `Stage::Credentials` fault,
    /// before `Wire::send`, when credential lookup returns an error, with
    /// that error's kind, and a `Stage::Connect` fault of kind `TimedOut`,
    /// before signing, when the deadline has passed once credentials are
    /// chosen. For a `Wire::send` error, `Fault::stage` carries the wire's
    /// delivery evidence and `Fault::kind` the wire's error kind.
    pub fn send(&mut self, call: &Call<'_>) -> Result<Reply, Fault> {
        let start = Instant::now();
        self.send_from(call, start, start + self.config.service.deadline)
    }

    pub(crate) fn deadline(&self) -> Duration {
        self.config.service.deadline
    }

    /// The instant `Service::deadline` from now. `Config::new` bounds the
    /// deadline by `MAX_DEADLINE`, so the sum stays representable.
    pub(crate) fn deadline_from_now(&self) -> Instant {
        Instant::now() + self.config.service.deadline
    }

    /// `send_until` is `send` under `deadline`, an instant
    /// `deadline_from_now` returned, so the pages of one paged read share
    /// the read's deadline. A `deadline` later than `Service::deadline`
    /// after the call starts is cut to that instant.
    pub(crate) fn send_until(
        &mut self,
        call: &Call<'_>,
        deadline: Instant,
    ) -> Result<Reply, Fault> {
        let start = Instant::now();
        let limit = start + self.config.service.deadline;
        self.send_from(call, start, deadline.min(limit))
    }

    /// `send_from` sends `call` under `deadline` and measures
    /// `Fault::elapsed` from `start`.
    fn send_from(
        &mut self,
        call: &Call<'_>,
        start: Instant,
        deadline: Instant,
    ) -> Result<Reply, Fault> {
        let headers = self.signed(call, start, deadline)?;
        let request = Request {
            host: &self.config.host,
            headers: &headers,
            body: call.body,
            body_cap: self.config.service.body_cap,
        };
        let sent = self.wire.send(&request, deadline);
        sent.inspect(|reply| self.heed(&headers, reply))
            .map_err(|lost| unreplied(call, start, lost))
    }

    /// Hands the role the error code of a 4xx `reply` to the request signed
    /// with `headers`. The body of any other reply is not parsed here.
    fn heed(&mut self, headers: &[(String, String)], reply: &Reply) {
        let code = match reply.status {
            400..=499 if self.is_ec2() => ec2::error_code(&reply.body),
            400..=499 => dynamo::error_code(reply),
            _ => None,
        };
        if let Some(code) = code {
            self.role.answered(headers, &code);
        }
    }

    /// `send_all` signs each call as `send` does and passes the signed requests to one `Wire::send_all` call,
    /// under one deadline, `Service::deadline` after `send_all` starts. It preserves each signing fault at the
    /// call's input position and maps wire losses to faults as `send` does.
    pub fn send_all(&mut self, calls: &[Call<'_>]) -> Vec<Result<Reply, Fault>> {
        self.send_group(calls, None)
    }

    /// `send_led` is `send_all` with the last call under `lead`, cut to the deadline of the other calls. The
    /// wire receives `lead` only when the last call signed.
    pub(crate) fn send_led(
        &mut self,
        calls: &[Call<'_>],
        lead: Instant,
    ) -> Vec<Result<Reply, Fault>> {
        self.send_group(calls, Some(lead))
    }

    fn send_group(
        &mut self,
        calls: &[Call<'_>],
        lead: Option<Instant>,
    ) -> Vec<Result<Reply, Fault>> {
        let start = Instant::now();
        let deadline = start + self.config.service.deadline;
        let lead = lead.map(|lead| lead.min(deadline));
        let last = calls.len().saturating_sub(1);
        let signed: Vec<_> = (calls.iter().enumerate())
            .map(|(at, call)| {
                let limit = lead.filter(|_| at == last).unwrap_or(deadline);
                self.signed(call, start, limit)
            })
            .collect();
        let requests: Vec<Request<'_>> = calls
            .iter()
            .zip(&signed)
            .filter_map(|(call, headers)| {
                Some(Request {
                    host: &self.config.host,
                    headers: headers.as_ref().ok()?,
                    body: call.body,
                    body_cap: self.config.service.body_cap,
                })
            })
            .collect();
        let led = lead.filter(|_| signed.last().is_some_and(Result::is_ok));
        let mut sent = match led {
            Some(lead) => self.wire.send_led(&requests, deadline, lead),
            None => self.wire.send_all(&requests, deadline),
        };
        if sent.len() != requests.len() {
            sent.clear();
        }
        for (headers, sent) in signed.iter().flatten().zip(&sent) {
            if let Ok(reply) = sent {
                self.heed(headers, reply);
            }
        }
        let mut sent = sent.into_iter();
        calls
            .iter()
            .zip(&signed)
            .map(|(call, headers)| {
                headers.as_ref().map_err(|fault| *fault)?;
                let lost = Lost {
                    at: LostAt::Exchange,
                    step: None,
                    kind: io::ErrorKind::Other,
                };
                sent.next()
                    .unwrap_or(Err(lost))
                    .map_err(|lost| unreplied(call, start, lost))
            })
            .collect()
    }

    fn signed(
        &mut self,
        call: &Call<'_>,
        start: Instant,
        deadline: Instant,
    ) -> Result<Vec<(String, String)>, Fault> {
        let fault = |stage, step, kind| Fault {
            action: call.action,
            stage,
            step,
            kind,
            elapsed: start.elapsed(),
        };
        let mut names: Vec<String> = call
            .headers
            .iter()
            .map(|(name, _)| name.to_ascii_lowercase())
            .chain(
                ADDED
                    .iter()
                    .chain(&BODY_HEADERS)
                    .map(|name| (*name).to_owned()),
            )
            .collect();
        names.sort_unstable();
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(fault(Stage::Connect, None, io::ErrorKind::InvalidInput));
        }
        let (keys, now) = self
            .role
            .keys(&self.clock, deadline)
            .map_err(|kind| fault(Stage::Credentials, None, kind))?;
        if Instant::now() >= deadline {
            return Err(fault(Stage::Connect, None, io::ErrorKind::TimedOut));
        }
        let scope = Scope {
            region: &self.config.region,
            service: self.config.service.name,
        };
        Ok(sign(
            keys,
            scope,
            now,
            &self.config.host,
            call.headers,
            call.body,
        ))
    }
}

fn unreplied(call: &Call<'_>, start: Instant, lost: Lost) -> Fault {
    Fault {
        action: call.action,
        stage: match lost.at {
            LostAt::Connect => Stage::Connect,
            LostAt::Exchange => Stage::Exchange,
        },
        step: lost.step,
        kind: lost.kind,
        elapsed: start.elapsed(),
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
