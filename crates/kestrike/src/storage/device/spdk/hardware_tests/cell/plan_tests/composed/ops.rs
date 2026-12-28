use std::cell::RefCell;
use std::collections::BTreeMap;

use super::cell::binding::membership;
use super::cell::ops::{Class, Local, Op, Ops, Outcome, Request, TRIES, budget, key_bytes};
use super::cell::owner::variant;
use crate::index::ShardIndex;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::Rig;
use crate::storage::{
    CacheVersion, Decision, LookupError, MaintainError, Maintained, Registration, Storage,
};

/// A `replace` tape row reaches the wrapped operations as `Op::Fill` at version 2 or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Word {
    Get,
    Fill,
    Invalidate,
    Replace,
}

impl Word {
    pub(super) const ALL: [Self; 4] = [Self::Get, Self::Fill, Self::Invalidate, Self::Replace];

    pub(super) fn of(request: &Request) -> Self {
        match (request.op, request.version) {
            (Op::Get, _) => Self::Get,
            (Op::Invalidate, _) => Self::Invalidate,
            (Op::Fill, 2..) => Self::Replace,
            (Op::Fill, _) => Self::Fill,
        }
    }

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Fill => "fill",
            Self::Invalidate => "invalidate",
            Self::Replace => "replace",
        }
    }

    fn op(self) -> Op {
        match self {
            Self::Get => Op::Get,
            Self::Fill | Self::Replace => Op::Fill,
            Self::Invalidate => Op::Invalidate,
        }
    }
}

pub(super) const OUTCOMES: [Outcome; 6] = [
    Outcome::Hit,
    Outcome::Miss,
    Outcome::Acked,
    Outcome::Refused,
    Outcome::Error,
    Outcome::Mismatched,
];

fn outcome_at(outcome: Outcome) -> usize {
    (OUTCOMES.iter().position(|&listed| listed == outcome)).unwrap_or(0)
}

const HISTORY: &str = "history";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Tally {
    pub(super) issued: [u64; 4],
    pub(super) ended: [[u64; 6]; 4],
    pub(super) refused: BTreeMap<String, u64>,
    pub(super) history: u64,
    pub(super) held: u64,
    pub(super) absent: u64,
    pub(super) restarted: u64,
    pub(super) maintained: BTreeMap<&'static str, (u64, u64)>,
    pub(super) writes_failed: u64,
}

pub(super) trait Reporting: Ops {
    fn writes_failed(&self) -> u64;

    fn reads_submitted(&self) -> u64 {
        0
    }

    fn hit_versions(&mut self) -> Vec<(u64, u64)> {
        Vec::new()
    }
}

impl<'a, R: Rig<'a>> Reporting for Local<'_, '_, 'a, R> {
    fn writes_failed(&self) -> u64 {
        self.report().writes_failed
    }

    fn reads_submitted(&self) -> u64 {
        self.report().reads_submitted
    }

    fn hit_versions(&mut self) -> Vec<(u64, u64)> {
        std::mem::take(self.versions.get_or_insert_with(Vec::new))
    }
}

/// `Ended` holds the word and key of each ended operation in the order in which [`Counted`] hands the outcomes to the timed loop, from `start` or from `settle`.
pub(super) type Ended = RefCell<Vec<(Word, u64)>>;

/// `taken` removes and returns the word of the first entry of `key` whose word issues as `op`. A fill and a replace of one key both issue as `Op::Fill`, and the order of `ended` tells them apart.
pub(super) fn taken(ended: &Ended, op: Op, key: u64) -> Option<Word> {
    let mut ended = ended.borrow_mut();
    let asked = |&(word, held): &(Word, u64)| held == key && word.op() == op;
    let at = ended.iter().position(asked)?;
    Some(ended.remove(at).0)
}

struct Flight {
    id: u64,
    request: Request,
    word: Word,
    /// `invalidated` records whether the phase has accepted an invalidation of `request.key` since the current attempt began.
    invalidated: bool,
    /// `start` uses the prepared `held` result only when `probed == request`. On invalidation acknowledgment, `Some(true)` counts as held and `Some(false)` as absent. A lookup error yields `None` and contributes to neither count.
    held: Option<bool>,
    floor: u64,
    asked_us: Option<u64>,
}

pub(super) const ASK_AGAIN_US: u64 = 10_000;

enum Waiting {
    Over,
    Until { free: bool, longest: u64 },
}

pub(super) struct Counted<'c, 's, O> {
    pub(super) ops: O,
    storage: &'s Storage<TestPlatform>,
    probe: Registration<'s, TestPlatform>,
    classes: &'c [Class],
    clock: &'c mut dyn FnMut() -> Option<u64>,
    ended: &'c Ended,
    retry: bool,
    owed: bool,
    flights: Vec<Flight>,
    again: Vec<u64>,
    early: Vec<(u64, Outcome, Word, u64)>,
    probed: Option<(Request, Option<bool>)>,
    evicted: u64,
    unread: bool,
    cut_us: u64,
    stopped: bool,
    failed: u64,
    versions: Vec<(u64, u64)>,
    replaced: BTreeMap<u64, u64>,
    until_us: Option<u64>,
    free_units: u64,
    reads: u64,
    pub(super) fill_bytes: u64,
    pub(super) tally: Tally,
}

impl<'c, 's, O: Reporting> Counted<'c, 's, O> {
    pub(super) fn over(
        mut ops: O,
        (storage, classes, cut_us): (&'s Storage<TestPlatform>, &'c [Class], u64),
        clock: &'c mut dyn FnMut() -> Option<u64>,
        ended: &'c Ended,
        retry: bool,
    ) -> Option<Self> {
        Some(Self {
            failed: ops.writes_failed(),
            reads: ops.reads_submitted(),
            versions: ops.hit_versions(),
            replaced: BTreeMap::new(),
            until_us: None,
            free_units: 0,
            fill_bytes: 0,
            ops,
            storage,
            probe: storage.register().ok()?,
            classes,
            clock,
            ended,
            retry,
            owed: false,
            flights: Vec::new(),
            again: Vec::new(),
            early: Vec::new(),
            probed: None,
            evicted: storage.maintain_totals().evicted,
            unread: false,
            cut_us,
            stopped: false,
            tally: Tally::default(),
        })
    }

    pub(super) fn evicted(&self) -> u64 {
        let total = self.storage.maintain_totals().evicted;
        total.saturating_sub(self.evicted)
    }

    pub(super) fn reads(&self) -> u64 {
        self.ops.reads_submitted().saturating_sub(self.reads)
    }

    pub(super) fn waiting_until(mut self, until_us: u64) -> Self {
        let domain = self.storage.domain_report();
        self.free_units = domain.map_or(0, |domain| domain.free_units);
        self.until_us = Some(until_us);
        self
    }

    fn waiting(&mut self, at: u64) -> Option<Waiting> {
        let until_us = self.until_us?;
        if at >= until_us {
            return Some(Waiting::Over);
        }
        let domain = self.storage.domain_report()?;
        let freed = domain.free_units > self.free_units;
        self.free_units = domain.free_units;
        let longest = match freed {
            true => u64::MAX,
            false => domain.longest_run,
        };
        Some(Waiting::Until {
            free: domain.free_slots > 0,
            longest,
        })
    }

    fn ended_waiting(&mut self, id: u64, word: Word, key: u64) {
        let count = &mut self.tally.ended[word as usize][outcome_at(Outcome::Refused)];
        *count = count.saturating_add(1);
        self.early.push((id, Outcome::Refused, word, key));
    }

    fn units(&self, request: &Request) -> u64 {
        let class = self.classes.get(request.class);
        class.map_or(0, |class| class.staged().div_ceil(4096) as u64)
    }

    pub(super) fn unread(&self) -> bool {
        self.unread
    }

    fn late(&mut self, at: Option<u64>) -> bool {
        self.unread |= at.is_none();
        self.stopped |= at.is_none_or(|at| at >= self.cut_us);
        self.stopped
    }

    fn held(&mut self, key: u64) -> Result<bool, LookupError> {
        match self.probe.lookup(&key_bytes(key), TRIES, &mut budget()) {
            Ok(lease) => {
                drop(lease);
                Ok(true)
            }
            Err(LookupError::Missing | LookupError::Expired) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn unrecording(&self) -> bool {
        let capture = membership(self.storage);
        capture.is_ok_and(|capture| capture.suffix.required() && !capture.suffix.is_open())
    }

    fn unrecorded(&self, recorded: bool, otherwise: &str) -> String {
        match recorded && self.unrecording() {
            true => HISTORY.to_owned(),
            false => otherwise.to_owned(),
        }
    }

    fn serviced(&self) {
        let _ = (self.storage).service_fills(ShardIndex(0), TRIES, &mut budget());
    }

    fn unbegun(&mut self, request: &Request) -> String {
        let Some(class) = self.classes.get(request.class) else {
            return "class".to_owned();
        };
        self.serviced();
        let key = key_bytes(request.key);
        let version = CacheVersion(request.version);
        let (metadata, body) = (Some(class.metadata), Some(class.body));
        let cause = match (self.storage).begin_fill(&key, version, TRIES, &mut budget()) {
            Err(error) => format!("begin {}", variant(&error)),
            Ok(attempt) => match self.storage.decide_admission(metadata, body) {
                Decision::Admit(admitted) => {
                    match attempt.reserve_storage(admitted, metadata, body, TRIES, &mut budget()) {
                        Err(error) => format!("reserve {}", variant(&error)),
                        Ok(fill) => {
                            drop(fill);
                            "unrepeated".to_owned()
                        }
                    }
                }
                _ => "admission".to_owned(),
            },
        };
        self.serviced();
        cause
    }

    fn unstarted(&mut self, request: &Request, word: Word) -> String {
        match word {
            Word::Get => match self
                .probe
                .lookup(&key_bytes(request.key), TRIES, &mut budget())
            {
                Ok(lease) => {
                    drop(lease);
                    "read".to_owned()
                }
                Err(error) => format!("lookup {}", variant(&error)),
            },
            Word::Invalidate => match self.held(request.key) {
                Ok(present) => self.unrecorded(present, "invalidate"),
                Err(error) => format!("lookup {}", variant(&error)),
            },
            Word::Fill | Word::Replace => self.unbegun(request),
        }
    }

    fn older(&mut self, flight: &Flight) -> bool {
        self.versions.extend(self.ops.hit_versions());
        let at = (self.versions.iter()).position(|&(id, _)| id == flight.id);
        let reported = at.map(|at| self.versions.swap_remove(at).1);
        let last = self.replaced.get(&flight.request.key).copied().unwrap_or(0);
        reported.is_some_and(|version| version < flight.floor.min(last))
    }

    fn handed(&mut self, flight: Flight, outcome: Outcome, started: bool) -> Option<Outcome> {
        let Flight { request, word, .. } = flight;
        let fill = matches!(word, Word::Fill | Word::Replace);
        let revoked = fill && outcome == Outcome::Error && flight.invalidated;
        let outcome = match (word, outcome) {
            _ if revoked => Outcome::Refused,
            (Word::Get, Outcome::Hit) if self.older(&flight) => Outcome::Mismatched,
            _ => outcome,
        };
        match (word, outcome) {
            (Word::Replace, Outcome::Acked) => {
                self.replaced.insert(request.key, request.version);
            }
            (Word::Fill, Outcome::Acked) => {
                self.replaced.remove(&request.key);
                let body = self
                    .classes
                    .get(request.class)
                    .map_or(0, |class| class.body);
                self.fill_bytes = self.fill_bytes.saturating_add(body as u64);
            }
            _ => {}
        }
        if outcome == Outcome::Refused {
            let cause = match (revoked, started) {
                (true, _) => "revoked".to_owned(),
                (false, true) => self.unstarted(&request, word),
                (false, false) => self.unrecorded(true, "publication"),
            };
            match cause == HISTORY {
                true => self.tally.history = self.tally.history.saturating_add(1),
                false => {
                    let count = self.tally.refused.entry(cause).or_default();
                    *count = count.saturating_add(1);
                }
            }
            if self.retry && word == Word::Fill {
                self.again.push(flight.id);
                self.flights.push(flight);
                return None;
            }
        }
        if (word, outcome) == (Word::Invalidate, Outcome::Acked) {
            match flight.held {
                Some(true) => self.tally.held = self.tally.held.saturating_add(1),
                Some(false) => self.tally.absent = self.tally.absent.saturating_add(1),
                None => {}
            }
        }
        let count = &mut self.tally.ended[word as usize][outcome_at(outcome)];
        *count = count.saturating_add(1);
        Some(outcome)
    }

    fn called(&mut self) {
        if self.stopped || !std::mem::take(&mut self.owed) {
            return;
        }
        let from = (self.clock)();
        if self.late(from) {
            return;
        }
        let result = self.storage.maintain(&mut budget());
        let to = (self.clock)();
        let label = match result {
            Ok(Maintained::Open(_)) => "open",
            Ok(Maintained::Closed(_)) => "closed",
            Err(MaintainError::NotLive) => "NotLive",
            Err(MaintainError::NotConfigured) => "NotConfigured",
            Err(MaintainError::BudgetExhausted) => "BudgetExhausted",
            Err(MaintainError::Contended) => "Contended",
            Err(MaintainError::Poisoned) => "Poisoned",
            Err(MaintainError::Close(_)) => "Close",
        };
        let spent = from.zip(to).and_then(|(from, to)| to.checked_sub(from));
        let (calls, us) = self.tally.maintained.entry(label).or_default();
        *calls = calls.saturating_add(1);
        *us = us.saturating_add(spent.unwrap_or(0));
        if self.late(spent.and(to)) {
            return;
        }
        let again = std::mem::take(&mut self.again);
        let mut waiting = match again.is_empty() {
            true => None,
            false => self.waiting(to.unwrap_or(u64::MAX)),
        };
        for (at, &id) in again.iter().enumerate() {
            let Some(held) = self.flights.iter().position(|flight| flight.id == id) else {
                continue;
            };
            match waiting {
                Some(Waiting::Over) => {
                    let flight = self.flights.swap_remove(held);
                    self.ended_waiting(id, flight.word, flight.request.key);
                    continue;
                }
                Some(Waiting::Until { free, longest }) => {
                    let at = to.unwrap_or(u64::MAX);
                    let room = free && self.units(&self.flights[held].request) <= longest;
                    let flight = &mut self.flights[held];
                    let asked_us = *flight.asked_us.get_or_insert(at);
                    if !room && at.saturating_sub(asked_us) < ASK_AGAIN_US {
                        self.again.push(id);
                        continue;
                    }
                }
                None => {}
            }
            self.ops.prepare(self.flights[held].request);
            let prepared = (self.clock)();
            if self.late(prepared) {
                self.again.extend_from_slice(&again[at..]);
                return;
            }
            let mut flight = self.flights.swap_remove(held);
            let (word, key) = (flight.word, flight.request.key);
            if self
                .until_us
                .zip(prepared)
                .is_some_and(|(until_us, at)| at >= until_us)
            {
                self.ended_waiting(id, word, key);
                waiting = Some(Waiting::Over);
                continue;
            }
            flight.invalidated = false;
            flight.asked_us = prepared;
            self.tally.restarted = self.tally.restarted.saturating_add(1);
            match self.ops.start(id, flight.request) {
                None => self.flights.push(flight),
                Some(outcome) => {
                    let handed = self.handed(flight, outcome, true);
                    self.early
                        .extend(handed.map(|outcome| (id, outcome, word, key)));
                }
            }
        }
    }
}

impl<O: Reporting> Ops for Counted<'_, '_, O> {
    fn prepare(&mut self, request: Request) {
        self.called();
        if !self.stopped {
            let invalidation = Word::of(&request) == Word::Invalidate;
            self.probed = invalidation.then(|| (request, self.held(request.key).ok()));
            self.ops.prepare(request);
        }
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        if self.stopped {
            self.unread = true;
            return None;
        }
        let word = Word::of(&request);
        let issued = &mut self.tally.issued[word as usize];
        *issued = issued.saturating_add(1);
        let held = match self.probed.take() {
            Some((probed, held)) if probed == request => held,
            _ if word == Word::Invalidate => self.held(request.key).ok(),
            _ => None,
        };
        let flight = Flight {
            id,
            request,
            word,
            invalidated: false,
            held,
            floor: self.replaced.get(&request.key).copied().unwrap_or(0),
            asked_us: None,
        };
        let started = self.ops.start(id, request);
        if word == Word::Invalidate && matches!(started, None | Some(Outcome::Acked)) {
            let of_the_key = |held: &&mut Flight| held.request.key == request.key;
            for held in self.flights.iter_mut().filter(of_the_key) {
                held.invalidated = true;
            }
        }
        match started {
            None => {
                self.flights.push(flight);
                None
            }
            Some(outcome) => {
                let handed = self.handed(flight, outcome, true);
                if handed.is_some() {
                    self.ended.borrow_mut().push((word, request.key));
                }
                handed
            }
        }
    }

    fn poll(&mut self) {
        self.called();
        if !self.stopped {
            self.ops.poll();
            let failed = self.ops.writes_failed();
            self.tally.writes_failed = failed.saturating_sub(self.failed);
        }
    }

    fn found(&self) -> bool {
        self.ops.found()
    }

    fn failed(&self) -> Option<String> {
        match self.unread {
            true => Some("clock".to_owned()),
            false => self.ops.failed(),
        }
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        for (id, outcome, word, key) in self.early.drain(..) {
            self.ended.borrow_mut().push((word, key));
            ended.push((id, outcome));
        }
        let mut at = ended.len();
        self.ops.settle(ended);
        while at < ended.len() {
            let (id, outcome) = ended[at];
            let Some(held) = self.flights.iter().position(|flight| flight.id == id) else {
                at += 1;
                continue;
            };
            let flight = self.flights.swap_remove(held);
            let (word, key) = (flight.word, flight.request.key);
            match self.handed(flight, outcome, false) {
                Some(outcome) => {
                    self.ended.borrow_mut().push((word, key));
                    ended[at].1 = outcome;
                    at += 1;
                }
                None => {
                    ended.remove(at);
                }
            }
        }
        self.owed = true;
    }
}
