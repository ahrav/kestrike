use std::io::Write;
use std::net::{SocketAddr, UdpSocket};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::super::super::cell::ops::{Class, Op, Outcome, Request, Verified, content};
use super::super::ops::{Deadlines, Retire, Stage};
use super::wire::Udp;
use crate::net::owner_tests::{OWNER, PRINCIPALS, entries, packet_arena};
use crate::net::{
    Caps, Client, ClientConfig, ClientMemory, ClientRequest, EndpointConfig, EndpointMemory,
    FetchConfig, Releases, SessionState, ShardRoutes, UploadConfig,
};
use crate::storage::EngineBudget;

const WAIT_US: u64 = 5_000_000;
const WINDOW: u32 = 4;
const BATCH: u32 = 16;
const SILENCE_US: u64 = 1_500_000;

pub(crate) struct Given {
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
    pub(crate) verify: Option<u64>,
}

#[derive(Default, Clone, Copy)]
struct Key {
    sent: u64,
    acked: u64,
    busy: bool,
    invalidated: bool,
}

struct Flight {
    seq: u64,
    request: Request,
    end_us: u64,
    doing: Stage,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) acked_fills: u64,
    pub(crate) hits: u64,
    pub(crate) acked_invalidations: u64,
    pub(crate) ended: u64,
}

pub(crate) fn unix_ns() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
    })
}

struct Load<'g> {
    given: &'g Given,
    log: std::io::BufWriter<std::fs::File>,
    keys: Vec<Key>,
    flights: Vec<Flight>,
    retiring: Vec<Retire>,
    asked: u64,
    seq: u64,
    fills_left: u64,
    cursor: u64,
    refill: u64,
    seeded_us: Option<u64>,
    burst: bool,
    tally: Tally,
    failed: Option<String>,
}

impl Load<'_> {
    fn line(&mut self, line: std::fmt::Arguments<'_>) {
        if let Err(error) = writeln!(self.log, "{line}") {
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
        let classes = std::slice::from_ref(&self.given.class);
        let Some(doing) = Stage::of(request, classes, self.given.seed, now_us) else {
            (self.failed).get_or_insert(format!("the class admits no {}", op.word()));
            return;
        };
        self.seq += 1;
        let (seq, word, at_ns) = (self.seq, op.word(), unix_ns());
        self.line(format_args!(
            r#"{{"e":"sent","seq":{seq},"op":"{word}","key":{key},"version":{version},"at_ns":{at_ns}}}"#
        ));
        let state = &mut self.keys[key as usize];
        match op {
            Op::Fill => {
                (state.busy, state.sent) = (true, version);
                self.fills_left = self.fills_left.saturating_sub(1);
            }
            Op::Invalidate => (state.busy, state.invalidated) = (true, true),
            Op::Get => {}
        }
        self.flights.push(Flight {
            seq,
            request,
            end_us: now_us.saturating_add(WAIT_US),
            doing,
        });
    }

    fn end(&mut self, at: usize, outcome: Outcome, verified: Option<Verified>) {
        let flight = self.flights.swap_remove(at);
        let Request {
            op, key, version, ..
        } = flight.request;
        let (seed, staged) = (self.given.seed, self.given.class.staged());
        let top = self.given.verify.unwrap_or(self.keys[key as usize].sent);
        let found = verified.and_then(|verified| {
            let equal = |version: &u64| content(seed, key, *version, staged) == verified.bytes;
            (1..=top).rev().find(equal)
        });
        let (word, version) = match (op, outcome, found) {
            (Op::Get, Outcome::Hit, Some(found)) => ("hit", found),
            (Op::Get, Outcome::Hit, None) => ("mismatched", 0),
            (_, Outcome::Hit, _) => ("hit", version),
            (_, Outcome::Miss, _) => ("miss", version),
            (_, Outcome::Acked, _) => ("acked", version),
            (_, Outcome::Refused, _) => ("refused", version),
            (_, Outcome::Error, _) => ("error", version),
            (_, Outcome::Mismatched, _) => ("mismatched", version),
        };
        let state = &mut self.keys[key as usize];
        state.busy &= op == Op::Get;
        match (op, outcome) {
            (Op::Fill, Outcome::Acked) => {
                state.acked = state.acked.max(version);
                self.tally.acked_fills += 1;
            }
            (Op::Invalidate, Outcome::Acked) => self.tally.acked_invalidations += 1,
            (Op::Get, Outcome::Hit) => self.tally.hits += 1,
            _ => {}
        }
        self.tally.ended += 1;
        let (seq, op, at_ns) = (flight.seq, op.word(), unix_ns());
        self.line(format_args!(
            r#"{{"e":"ended","seq":{seq},"op":"{op}","key":{key},"version":{version},"out":"{word}","at_ns":{at_ns}}}"#
        ));
    }

    fn turn<'m>(&mut self, client: &mut Client<'m, Udp>, now_us: u64) -> u32 {
        let report = client.poll(now_us);
        while let Some(invalidated) = client.take_invalidated() {
            let asked = |flight: &Flight| flight.doing.acknowledged(&invalidated);
            if let Some(at) = self.flights.iter().position(asked) {
                self.end(at, Outcome::Acked, None);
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
            self.retiring.extend(step.retire);
            match step.outcome {
                Some(outcome) => self.end(at, outcome, step.verified),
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
        if !seeding || self.cursor < keys {
            return;
        }
        if self.seeded_us.is_none() {
            if self.in_flight(Op::Fill) > 0 {
                return;
            }
            self.seeded_us = Some(now_us);
        }
        while self.in_flight(Op::Get) < given.gets {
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
        let puts = match self.burst {
            true => given.puts,
            false => u32::from(given.control.is_none()),
        };
        while self.fills_left > 0 && self.in_flight(Op::Fill) < puts {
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

pub(crate) fn run(given: &Given) -> Result<Tally, String> {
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
    let valid = (endpoint.validate::<ClientRequest>(packets.config()))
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
    let udp = Udp::bound(given.bind, &[given.owner], 0)?;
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
        log: std::io::BufWriter::new(log),
        keys: vec![Key::default(); usize::try_from(given.keys).unwrap_or(0)],
        flights: Vec::new(),
        retiring: Vec::new(),
        asked: 0,
        seq: 0,
        fills_left: given.fills,
        cursor: 0,
        refill: 0,
        seeded_us: None,
        burst: false,
        tally: Tally::default(),
        failed: None,
    };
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
                    (control.as_ref()).is_some_and(|socket| socket.recv_from(&mut [0; 16]).is_ok());
                let steady = given.steady_ms.saturating_mul(1_000);
                let timed = control.is_none()
                    && (load.seeded_us).is_some_and(|at| now_us >= at.saturating_add(steady));
                if !load.burst && (told || timed) {
                    load.burst = true;
                    load.line(format_args!(r#"{{"e":"burst","at_ns":{}}}"#, unix_ns()));
                }
                load.schedule(now_us);
            }
            _ => {}
        }
        if given.verify.is_some() && load.cursor >= given.keys && load.flights.is_empty() {
            break "verified";
        }
        if heard.is_some_and(|heard| now_us.saturating_sub(heard) > SILENCE_US) {
            break "silent";
        }
        if now_us > limit_us {
            break "limit";
        }
    };
    load.line(format_args!(
        r#"{{"e":"boundary","word":"{word}","at_ns":{}}}"#,
        unix_ns()
    ));
    (load.log.flush()).map_err(|error| format!("log: {error}"))?;
    match load.failed.take() {
        Some(why) => Err(why),
        None => Ok(load.tally),
    }
}
