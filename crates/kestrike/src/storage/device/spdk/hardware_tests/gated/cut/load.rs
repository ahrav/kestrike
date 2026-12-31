use std::io::Write;
use std::net::{SocketAddr, UdpSocket};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::super::super::cell::ops::{Class, Op, Outcome, Request, content};
use super::super::super::cell::tools::sha256_of;
use super::super::ops::{Deadlines, Limits, Retire, Stage, Step, limits};
use super::ring::{Named, now_ns};
use super::wire::Udp;
use crate::net::owner_tests::{OWNER, PRINCIPALS, entries, packet_arena};
use crate::net::{
    Caps, Client, ClientConfig, ClientMemory, ClientRequest, EndpointConfig, EndpointMemory,
    FetchConfig, PeerId, Releases, SessionState, ShardRoutes, UploadConfig,
};
use crate::storage::EngineBudget;

const WAIT_US: u64 = 5_000_000;
const WINDOW: u32 = 4;
const BATCH: u32 = 16;
const SILENCE_US: u64 = 1_500_000;
pub(crate) const FORM: u64 = 2;

fn first_form() -> u64 {
    1
}

/// One line of a client's log. `at_ns` is the client host's monotonic time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "e", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Line {
    Profile(Profile),
    /// The wire client took the operation: a fill's PUT, a GET, or the first frame of an invalidation.
    Sent(Sent),
    Ended(Ended),
    Burst {
        at_ns: u64,
    },
    /// A log's last line, with the word of how the run ended.
    Boundary {
        word: String,
    },
}

/// A log's first line: the run it belongs to and the workload it states.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    #[serde(default = "first_form")]
    pub(crate) form: u64,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) seed: u64,
    pub(crate) keys: u64,
    pub(crate) class: (usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sent {
    pub(crate) seq: u64,
    pub(crate) op: String,
    pub(crate) key: u64,
    pub(crate) version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ended {
    pub(crate) seq: u64,
    pub(crate) op: String,
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) out: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) refused_as: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) took: Option<(u64, String)>,
    pub(crate) at_ns: u64,
}

pub(crate) struct Given {
    pub(crate) named: Named,
    pub(crate) bind: SocketAddr,
    pub(crate) owner: SocketAddr,
    pub(crate) log: PathBuf,
    pub(crate) seed: u64,
    pub(crate) keys: u64,
    pub(crate) class: Class,
    pub(crate) gets: u32,
    pub(crate) puts: u32,
    pub(crate) fills: u64,
    pub(crate) control: Option<SocketAddr>,
    pub(crate) steady_ms: u64,
    pub(crate) limit_s: u64,
    pub(crate) verify: Option<PathBuf>,
}

#[derive(Default, Clone, Copy)]
struct Key {
    sent: u64,
    acked: u64,
    busy: bool,
    invalidated: bool,
    fenced: u64,
}

struct Flight {
    seq: u64,
    logged: bool,
    request: Request,
    end_us: u64,
    doing: Stage,
}

struct Load<'g> {
    given: &'g Given,
    limits: Limits,
    log: std::io::BufWriter<std::fs::File>,
    keys: Vec<Key>,
    flights: Vec<Flight>,
    probes: Vec<(Op, u64, u64)>,
    retiring: Vec<Retire>,
    asked: u64,
    seq: u64,
    fills_left: u64,
    cursor: u64,
    refill: u64,
    seeded_us: Option<u64>,
    burst: bool,
    failed: Option<String>,
}

pub(super) fn read_as(
    (seed, staged, sent): (u64, usize, u64),
    key: u64,
    doing: &Stage,
    (outcome, step): (Outcome, &Step),
) -> (Outcome, u64, (u64, String)) {
    let (ordered, part) = doing.taken().unwrap_or((true, &[]));
    let whole = step.verified.as_ref();
    let seen = whole.map_or(part, |verified| &verified.bytes);
    let of = |version: &u64| content(seed, key, *version, staged).starts_with(seen);
    let found = (1..=sent).rev().find(of);
    let torn = !ordered || (found.is_none() && !seen.is_empty());
    let (outcome, version) = match (outcome, found) {
        (Outcome::Hit, Some(found)) if seen.len() == staged => (outcome, found),
        (Outcome::Hit, _) => (Outcome::Mismatched, 0),
        (Outcome::Error | Outcome::Miss, _) if torn || whole.is_some() => (Outcome::Mismatched, 0),
        _ => (outcome, found.filter(|_| !seen.is_empty()).unwrap_or(0)),
    };
    (outcome, version, (seen.len() as u64, sha256_of(seen)))
}

impl Load<'_> {
    fn line(&mut self, line: &Line) {
        let written = serde_json::to_string(line)
            .map_err(|error| error.to_string())
            .and_then(|line| writeln!(self.log, "{line}").map_err(|error| error.to_string()));
        if let Err(error) = written {
            self.failed.get_or_insert(format!("log: {error}"));
        }
    }

    fn in_flight(&self, op: Op) -> u32 {
        self.flights
            .iter()
            .filter(|flight| flight.request.op == op)
            .count() as u32
    }

    fn start(&mut self, op: Op, key: u64, version: u64, now_us: u64) {
        let request = Request {
            op,
            key,
            version,
            class: 0,
        };
        let shape = (std::slice::from_ref(&self.given.class), self.limits);
        let late = super::super::instants::given_late();
        let Some(doing) = Stage::of(request, shape, self.given.seed, now_us, late) else {
            (self.failed).get_or_insert(format!("the class admits no {}", op.word()));
            return;
        };
        self.seq += 1;
        let state = &mut self.keys[key as usize];
        match op {
            Op::Fill => {
                (state.busy, state.sent) = (true, state.sent.max(version));
                self.fills_left = self.fills_left.saturating_sub(1);
            }
            Op::Invalidate => (state.busy, state.invalidated) = (true, true),
            Op::Get => {}
        }
        self.flights.push(Flight {
            seq: self.seq,
            logged: false,
            request,
            end_us: now_us.saturating_add(WAIT_US),
            doing,
        });
    }

    fn end(&mut self, at: usize, outcome: Outcome, step: &Step) {
        let flight = self.flights.swap_remove(at);
        let Request {
            op, key, version, ..
        } = flight.request;
        let state = &mut self.keys[key as usize];
        let read = (self.given.seed, self.given.class.staged(), state.sent);
        let (outcome, version, took) = match op {
            Op::Get => {
                let (outcome, version, took) = read_as(read, key, &flight.doing, (outcome, step));
                (outcome, version, Some(took))
            }
            Op::Fill | Op::Invalidate => (outcome, version, None),
        };
        state.busy &= op == Op::Get;
        match (op, outcome, self.given.verify.is_some()) {
            (Op::Fill, Outcome::Acked, false) => state.acked = state.acked.max(version),
            (Op::Get, Outcome::Miss, true) if state.fenced > 0 && !state.invalidated => {
                state.invalidated = true;
                self.probes.push((Op::Fill, key, state.fenced));
            }
            (Op::Fill, _, true) => self.probes.push((Op::Get, key, 0)),
            _ => {}
        }
        if flight.logged {
            let out = if step.unsent() {
                "unsent"
            } else {
                outcome.word()
            }
            .to_owned();
            let (seq, op) = (flight.seq, op.word().to_owned());
            let (refused_as, at_ns) = (step.refused_as.clone(), now_ns());
            self.line(&Line::Ended(Ended {
                seq,
                op,
                key,
                version,
                out,
                refused_as,
                took,
                at_ns,
            }));
        }
    }

    fn turn<'m>(&mut self, client: &mut Client<'m, Udp>, now_us: u64) -> u32 {
        let report = client.poll(now_us);
        while let Some(invalidated) = client.take_invalidated() {
            let asked = |flight: &Flight| flight.doing.acknowledged(&invalidated);
            if let Some(at) = self.flights.iter().position(asked) {
                self.end(at, Outcome::Acked, &Step::default());
            }
        }
        self.retiring.retain(|retire| !retire.retired(client));
        let mut at = 0;
        while at < self.flights.len() {
            let flight = &mut self.flights[at];
            let deadlines = Deadlines {
                now_us,
                end_us: flight.end_us,
            };
            let step = flight.doing.step(client, flight.request, deadlines, (0, 0));
            if !flight.logged && flight.doing.offered() {
                flight.logged = true;
                let (seq, request) = (flight.seq, flight.request);
                self.line(&Line::Sent(Sent {
                    seq,
                    op: request.op.word().to_owned(),
                    key: request.key,
                    version: request.version,
                }));
            }
            self.retiring.extend(step.retire);
            match step.outcome {
                Some(outcome) => self.end(at, outcome, &step),
                None => at += 1,
            }
        }
        report.accepted
    }

    fn schedule(&mut self, now_us: u64) {
        let (keys, given) = (self.given.keys, self.given);
        let seeding = given.verify.is_none();
        let (op, most) = match seeding {
            true => (Op::Fill, given.puts),
            false => (Op::Get, given.gets),
        };
        while self.cursor < keys && self.in_flight(op) < most {
            self.start(op, self.cursor, u64::from(seeding), now_us);
            self.cursor += 1;
        }
        while self.flights.len() < given.gets as usize
            && let Some((op, key, version)) = self.probes.pop()
        {
            self.start(op, key, version, now_us);
        }
        if !seeding || self.cursor < keys {
            return;
        }
        if self.seeded_us.is_none() {
            if self.in_flight(Op::Fill) > 0 {
                return;
            }
            self.seeded_us = Some(now_us);
        }
        while self.in_flight(Op::Get) < given.gets && self.failed.is_none() {
            self.asked = (self.asked + 1) % keys;
            self.start(Op::Get, self.asked, 0, now_us);
        }
        let idle = |state: &Key| !state.busy && !state.invalidated && state.acked > 0;
        // A burst with no control address invalidates the keys it refills too: the takeover's successor opens a
        // copy of the store taken ahead of the burst, which holds the earlier invalidations alone.
        let mask = if self.burst && given.control.is_none() {
            4
        } else {
            8
        };
        let due = (0..keys).find(|key| key % mask == 3 && idle(&self.keys[*key as usize]));
        if let Some(key) = due.filter(|_| self.in_flight(Op::Invalidate) == 0) {
            self.start(Op::Invalidate, key, self.keys[key as usize].acked, now_us);
        }
        // Ahead of the burst one refill is in flight for the steady time behind the seeding.
        let steady = given.steady_ms.saturating_mul(1_000);
        let refilling = (self.seeded_us).is_some_and(|at| now_us < at.saturating_add(steady));
        let puts = match self.burst {
            true => given.puts,
            false => u32::from(refilling),
        };
        while self.fills_left > 0 && self.in_flight(Op::Fill) < puts && self.failed.is_none() {
            let ring = (0..keys).map(|step| (self.refill + step) % keys);
            let next = ring
                .filter(|key| key % 8 != 3)
                .find(|key| !self.keys[*key as usize].busy);
            let Some(key) = next else {
                break;
            };
            self.refill = key + 1;
            self.start(Op::Fill, key, self.keys[key as usize].sent + 1, now_us);
        }
    }
}

pub(crate) fn run(given: &Given) -> Result<(), String> {
    let slots = given.gets.saturating_add(given.puts).saturating_add(2);
    let mut budget = EngineBudget::new(1 << 26);
    let releases = Releases::new(slots, &mut budget).map_err(|error| format!("{error:?}"))?;
    let boxes = given.gets.saturating_mul(WINDOW).max(16);
    let packets = packet_arena(boxes.saturating_add(64), 16_384);
    let endpoint = EndpointConfig {
        peers: 1,
        request_slots: slots,
        peer_requests: slots,
        receive_reserve: BATCH,
        batch: BATCH,
    };
    let valid = (endpoint.validate::<ClientRequest>(packets.config(), 0))
        .map_err(|error| format!("endpoint: {error:?}"))?;
    let EndpointMemory {
        receive: pool,
        requests,
        ..
    } = (valid.initialize(&packets, &mut budget)).map_err(|error| format!("{error:?}"))?;
    let count = given.puts.saturating_mul(2).max(2);
    let sourcing = crate::storage::owner_fixture::arena(count);
    let sources = crate::net::sources(&sourcing, count, &mut budget)
        .map_err(|error| format!("sources: {error:?}"))?;
    let routes = ShardRoutes::new(NonZeroU32::MIN.saturating_add(7), &mut budget)
        .map_err(|error| format!("routes: {error:?}"))?;
    let config = ClientConfig {
        endpoint: OWNER.endpoint,
        principal: PRINCIPALS[1],
        caps: Caps {
            slots,
            window: WINDOW,
        },
        fetch: FetchConfig {
            retry_us: 3_000,
            attempts: 30,
            window: WINDOW,
            boxes,
        },
        upload: UploadConfig {
            retry_us: 3_000,
            attempts: 20,
        },
        bootstrap_retry_us: 20_000,
        bootstrap_attempts: 50,
        batch: BATCH,
    };
    let memory = ClientMemory {
        receive: &pool,
        releases: &releases,
        requests,
        sources,
        routes: Arc::new(routes),
    };
    let udp = Udp::bound(given.bind, given.owner, PeerId(0))?;
    let key = [entries()[1]];
    let mut client = Client::initialize(config, memory, udp, &key, 1, &mut budget)
        .map_err(|refusal| format!("client: {:?}", refusal.error))?;
    let control = match given.control {
        None => None,
        Some(bind) => {
            let refused = |error: std::io::Error| format!("control {bind}: {error}");
            let socket = UdpSocket::bind(bind).map_err(refused)?;
            socket.set_nonblocking(true).map_err(refused)?;
            Some(socket)
        }
    };
    let mut options = std::fs::OpenOptions::new();
    let log = (options.write(true).create_new(true).open(&given.log))
        .map_err(|error| format!("{}: {error}", given.log.display()))?;
    let mut load = Load {
        given,
        limits: limits(std::slice::from_ref(&given.class)),
        log: std::io::BufWriter::new(log),
        keys: vec![Key::default(); usize::try_from(given.keys).unwrap_or(0)],
        flights: Vec::new(),
        probes: Vec::new(),
        retiring: Vec::new(),
        asked: 0,
        seq: 0,
        fills_left: given.fills,
        cursor: 0,
        refill: 0,
        seeded_us: None,
        burst: false,
        failed: None,
    };
    if let Some(path) = &given.verify {
        let log = std::fs::read_to_string(path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let mut closed = false;
        for line in log.lines() {
            let line =
                serde_json::from_str(line).map_err(|error| format!("the load's log: {error}"))?;
            closed = matches!(line, Line::Boundary { .. });
            let (key, version, fence) = match line {
                Line::Profile(profile) if profile.form != FORM => {
                    let form = profile.form;
                    return Err(format!(
                        "the load's log is of form {form} and the readback reads form {FORM}"
                    ));
                }
                Line::Sent(sent) if sent.op == "fill" => (sent.key, sent.version, false),
                Line::Ended(end) if end.op == "invalidate" && end.out == "acked" => {
                    (end.key, end.version, true)
                }
                _ => continue,
            };
            let state = (load.keys.get_mut(key as usize))
                .ok_or_else(|| format!("the load's log names the key {key}"))?;
            let (sent, fenced) = (&mut state.sent, &mut state.fenced);
            let newest = if fence { fenced } else { sent };
            *newest = (*newest).max(version);
        }
        if !closed {
            return Err("the load's log ends with no boundary line".to_owned());
        }
    }
    let (run, cycle) = given.named.clone();
    let (seed, keys, class) = (
        given.seed,
        given.keys,
        (given.class.metadata, given.class.body),
    );
    load.line(&Line::Profile(Profile {
        form: FORM,
        run,
        cycle,
        seed,
        keys,
        class,
    }));
    let held = super::word("held", &given.named);
    let started = Instant::now();
    let (mut heard, limit_us) = (None, given.limit_s.saturating_mul(1_000_000));
    client.session(0);
    let word = loop {
        let now_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        if load.turn(&mut client, now_us) > 0 {
            heard = Some(now_us);
        }
        if let Some(why) = load.failed.take() {
            return Err(why);
        }
        match client.state() {
            SessionState::Failed => break "session-failed",
            SessionState::Active => {
                let told =
                    (control.as_ref()).is_some_and(|socket| super::heard(socket, &held, None));
                let steady = given.steady_ms.saturating_mul(1_000);
                let timed = control.is_none()
                    && (load.seeded_us).is_some_and(|at| now_us >= at.saturating_add(steady));
                if !load.burst && (told || timed) {
                    load.burst = true;
                    load.line(&Line::Burst { at_ns: now_ns() });
                }
                load.schedule(now_us);
            }
            _ => {}
        }
        let read = load.cursor >= given.keys && load.flights.is_empty() && load.probes.is_empty();
        if given.verify.is_some() && read {
            break "verified";
        }
        if heard.is_some_and(|heard| now_us.saturating_sub(heard) > SILENCE_US) {
            break "silent";
        }
        if now_us > limit_us {
            break "limit";
        }
    };
    while !load.flights.is_empty() {
        load.end(0, Outcome::Error, &Step::default());
    }
    let word = word.to_owned();
    load.line(&Line::Boundary { word: word.clone() });
    (load.log.flush()).map_err(|error| format!("log: {error}"))?;
    let unfinished = word == "session-failed" || (given.verify.is_some() && word != "verified");
    match load.failed.take() {
        Some(why) => Err(why),
        None if unfinished => Err(format!("the client ended by {word}")),
        None => Ok(()),
    }
}
