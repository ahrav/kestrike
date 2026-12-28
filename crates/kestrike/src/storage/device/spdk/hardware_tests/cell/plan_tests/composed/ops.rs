use std::cell::RefCell;
use std::collections::BTreeMap;

use super::cell::binding::{OwnerTurn, membership};
use super::cell::ops::{
    Claimed, Class, Local, Op, Ops, Outcome, Request, TRIES, Unbegun, budget, key_bytes, unreserved,
};
use super::cell::owner::variant;
use super::turn::{self, Shipped};
use crate::index::ShardIndex;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::Rig;
use crate::storage::{
    CacheVersion, Decision, FillReserveError, LookupError, MaintainError, Maintained, Registration,
    Storage,
};

/// `Word::of` classifies an `Op::Fill` at version 2 or more as `Replace` and one at version 0 or 1 as `Fill`.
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
    /// Under the planned turn, `waits` counts the claims that found no free run: one when a wait begins and one for each later turn's claim that leaves the fill waiting, a contended claim excepted. It is `None` under the cell's turn.
    pub(super) waits: Option<u64>,
}

pub(super) trait Reporting: Ops {
    fn writes_failed(&self) -> u64;

    fn reads_submitted(&self) -> u64 {
        0
    }

    fn hit_versions(&mut self) -> Vec<(u64, u64)> {
        Vec::new()
    }

    /// `declined` takes the cause for which the journal declined the fill `id`, or the invalidation that started last where `id` is `None`. The first call turns the notes on.
    fn declined(&mut self, _id: Option<u64>) -> Option<&'static str> {
        None
    }

    /// `planned` puts the operations under the planned turn: the loop's maintenance call makes their services, and a claim that finds no free run keeps its attempt.
    fn planned(&mut self) {}

    /// `unbegun` takes what the last fill that `start` did not begin met.
    fn unbegun(&mut self) -> Option<Unbegun> {
        None
    }

    fn claim(&mut self, _id: u64) -> Option<Claimed> {
        None
    }

    fn unclaim(&mut self, _id: u64) {}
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

    fn declined(&mut self, id: Option<u64>) -> Option<&'static str> {
        let declines = self.declines.get_or_insert_with(Vec::new);
        let at = declines.iter().position(|&(declined, _)| declined == id)?;
        Some(declines.swap_remove(at).1.word())
    }

    fn planned(&mut self) {
        self.planned = true;
    }

    fn unbegun(&mut self) -> Option<Unbegun> {
        self.unbegun.take()
    }

    fn claim(&mut self, id: u64) -> Option<Claimed> {
        Local::claim(self, id)
    }

    fn unclaim(&mut self, id: u64) {
        Local::unclaim(self, id);
    }
}

/// `Ended` holds the word and key of each ended operation in the order in which [`Counted`] hands the outcomes to the timed loop, from `start` or from `settle`.
pub(super) type Ended = RefCell<Vec<(Word, u64)>>;

pub(super) type Current = BTreeMap<u64, Option<u64>>;

/// Each `Issued` entry starts at 0 and retains the highest version that [`Issued::take`] has returned for its key.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Issued(Vec<u32>);

impl Issued {
    pub(super) fn over(keys: u64) -> Self {
        Self(vec![0; usize::try_from(keys).unwrap_or(0)])
    }

    pub(super) fn highest(&self, key: u64) -> u64 {
        let held = usize::try_from(key).ok().and_then(|at| self.0.get(at));
        held.map_or(0, |&version| u64::from(version))
    }

    /// `take` stores and returns the greater of `asked` and the key's previous version plus 1. It returns `None` if `key` is at least `usize::MAX`, `asked` exceeds `u32::MAX`, or the previous version equals `u32::MAX`.
    pub(super) fn take(&mut self, key: u64, asked: u64) -> Option<u64> {
        let at = usize::try_from(key).ok()?;
        if at >= self.0.len() {
            self.0.resize(at.checked_add(1)?, 0);
        }
        let above = self.0[at].checked_add(1)?;
        let version = above.max(u32::try_from(asked).ok()?);
        self.0[at] = version;
        Some(u64::from(version))
    }
}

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
    /// `right` records the key's version at the start of the get.
    right: Option<u64>,
    /// `acked` records each version acknowledged for the key while the get is in flight.
    acked: Vec<u64>,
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
    current: &'c mut Current,
    issued: &'c mut Issued,
    /// `versioned` holds the request that `prepare` took last beside the request that `issue` returned for it.
    versioned: Option<(Request, Request)>,
    spent: bool,
    turn: Option<Shipped>,
    /// `met` holds the cause of a refusal that the planned turn found at the fill's own start. `unstarted` takes it in place of a second ask.
    met: Option<String>,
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
        (ended, current, issued): (&'c Ended, &'c mut Current, &'c mut Issued),
        retry: bool,
    ) -> Option<Self> {
        ops.declined(None);
        Some(Self {
            failed: ops.writes_failed(),
            reads: ops.reads_submitted(),
            versions: ops.hit_versions(),
            current,
            issued,
            versioned: None,
            spent: false,
            turn: None,
            met: None,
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

    /// `under` puts the loop under the planned turn of `plan` and reads the run's clock once for its first turn.
    pub(super) fn under(mut self, plan: Option<OwnerTurn>) -> Self {
        let Some(plan) = plan else {
            return self;
        };
        let from = (self.clock)();
        if let (false, Some(now_us)) = (self.late(from), from) {
            self.ops.planned();
            self.turn = Some(Shipped::over(plan, self.storage, now_us));
            self.tally.waits = Some(0);
        }
        self
    }

    fn changed(&mut self) {
        if let Some(turn) = &mut self.turn {
            turn.changed();
        }
    }

    fn issue(&mut self, request: Request) -> Request {
        if request.op != Op::Fill {
            return request;
        }
        let version = self.issued.take(request.key, request.version);
        self.spent |= version.is_none();
        Request {
            version: version.unwrap_or(request.version),
            ..request
        }
    }

    fn reissued(&mut self, request: Request) -> Request {
        match self.issued.highest(request.key) == request.version {
            true => request,
            false => self.issue(request),
        }
    }

    fn waited(&mut self) {
        self.tally.waits = self.tally.waits.map(|waits| waits.saturating_add(1));
    }

    /// Under the planned turn, `capped` returns whether `word` is a fill or a replace and the plan's PUTs are in flight (PUTS). A fill counts from its start to its end, and while it waits for its next start.
    fn capped(&self, word: Word) -> bool {
        let fill = |word| matches!(word, Word::Fill | Word::Replace);
        let held = |flight: &&Flight| fill(flight.word) && !self.again.contains(&flight.id);
        let puts = self.turn.as_ref().map(|turn| turn.plan.puts as usize);
        fill(word) && puts.is_some_and(|puts| self.flights.iter().filter(held).count() >= puts)
    }

    /// `begun` starts `request` on the wrapped operations. Under the planned turn a capped fill ends refused unstarted, a claim that kept its attempt stays in flight and waits, and every other refused fill records the cause its start met.
    fn begun(&mut self, id: u64, request: Request, word: Word) -> Option<Outcome> {
        if self.capped(word) {
            self.met = Some(turn::PUTS.to_owned());
            return Some(Outcome::Refused);
        }
        let started = self.ops.start(id, request);
        let fill = matches!(word, Word::Fill | Word::Replace);
        let (Some(turn), true, Some(outcome)) = (self.turn.as_mut(), fill, started) else {
            return started;
        };
        match self.ops.unbegun() {
            Some(Unbegun::Kept(_)) => {
                turn.waits(id);
                self.waited();
                return None;
            }
            Some(cause) => {
                if matches!(cause, Unbegun::Admission | Unbegun::Reserve(_)) {
                    turn.changed();
                }
                self.met = (outcome == Outcome::Refused).then(|| cause.cause());
            }
            None => {}
        }
        started
    }

    /// `maintained` runs the turn's maintenance stage and returns the reading behind it: one storage call between two readings of the run's clock, counted under its result. Under the planned turn the call takes the plan's work, a resting stage makes no call and returns `from`, and a call that reports no more work starts the rest (REST).
    fn maintained(&mut self, from: Option<u64>) -> Option<u64> {
        let mut work = match (&mut self.turn, from) {
            (Some(turn), Some(now_us)) => match turn.due(now_us) {
                true => turn.work(),
                false => return from,
            },
            _ => budget(),
        };
        let result = self.storage.maintain(&mut work);
        let to = (self.clock)();
        if let (Some(turn), Ok(Maintained::Open(report))) = (&mut self.turn, &result)
            && !report.more_work
        {
            turn.rested();
        }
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
        spent.and(to)
    }

    /// `claimed` gives each waiting fill its turn at `now_us`, in wait order (WAIT): a fill whose deadline has come ends refused under `run wait`, and every other fill claims again.
    fn claimed(&mut self, now_us: Option<u64>) {
        let (Some(now_us), Some(turn)) = (now_us, self.turn.as_mut()) else {
            return;
        };
        for (id, until_us) in turn.waited() {
            let (outcome, cause) = match (now_us >= until_us).then(|| self.ops.unclaim(id)) {
                Some(()) => (Outcome::Refused, Some(turn::RUN_WAIT.to_owned())),
                None => match self.ops.claim(id) {
                    Some(Claimed::Begun) => continue,
                    Some(Claimed::Waits(error)) => {
                        if error != FillReserveError::Contended {
                            self.waited();
                        }
                        if let Some(turn) = &mut self.turn {
                            turn.still(id, until_us);
                        }
                        continue;
                    }
                    Some(Claimed::Ended(error)) => {
                        let outcome = unreserved(error);
                        let refused = outcome == Outcome::Refused;
                        (outcome, refused.then(|| Unbegun::Reserve(error).cause()))
                    }
                    None => (Outcome::Error, None),
                },
            };
            self.changed();
            let Some(held) = self.flights.iter().position(|flight| flight.id == id) else {
                continue;
            };
            let flight = self.flights.swap_remove(held);
            let (word, key) = (flight.word, flight.request.key);
            self.met = cause;
            let handed = self.handed(flight, outcome, true);
            self.early
                .extend(handed.map(|outcome| (id, outcome, word, key)));
        }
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
            Err(error) => Unbegun::Begin(error).cause(),
            Ok(attempt) => match self.storage.decide_admission(metadata, body) {
                Decision::Admit(admitted) => {
                    match attempt.reserve_storage(admitted, metadata, body, TRIES, &mut budget()) {
                        Err(error) => Unbegun::Reserve(error).cause(),
                        Ok(fill) => {
                            drop(fill);
                            "unrepeated".to_owned()
                        }
                    }
                }
                _ => Unbegun::Admission.cause(),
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
            Word::Fill | Word::Replace => match self.met.take() {
                Some(cause) => cause,
                None => self.unbegun(request),
            },
        }
    }

    fn wrong(&mut self, flight: &Flight) -> bool {
        self.versions.extend(self.ops.hit_versions());
        let at = (self.versions.iter()).position(|&(id, _)| id == flight.id);
        let Some(reported) = at.map(|at| self.versions.swap_remove(at).1) else {
            return false;
        };
        let key = flight.request.key;
        let begun = |held: &&Flight| {
            let write = matches!(held.word, Word::Fill | Word::Replace);
            write && held.request.key == key && !self.again.contains(&held.id)
        };
        let mut writes = self.flights.iter().filter(begun);
        let in_flight = writes.any(|held| held.request.version == reported);
        flight.right != Some(reported) && !flight.acked.contains(&reported) && !in_flight
    }

    fn handed(&mut self, flight: Flight, outcome: Outcome, started: bool) -> Option<Outcome> {
        let Flight { request, word, .. } = flight;
        let fill = matches!(word, Word::Fill | Word::Replace);
        if fill && !started {
            self.changed();
        }
        let revoked = fill && outcome == Outcome::Error && flight.invalidated;
        let outcome = match (word, outcome) {
            _ if revoked => Outcome::Refused,
            (Word::Get, Outcome::Hit) if self.wrong(&flight) => Outcome::Mismatched,
            _ => outcome,
        };
        match (word, outcome) {
            (Word::Fill | Word::Replace, Outcome::Acked) => {
                match request.version {
                    1 => self.current.remove(&request.key),
                    version => self.current.insert(request.key, Some(version)),
                };
                let reading =
                    |held: &&mut Flight| held.word == Word::Get && held.request.key == request.key;
                for held in self.flights.iter_mut().filter(reading) {
                    held.acked.push(request.version);
                }
            }
            (Word::Invalidate, Outcome::Acked) => {
                self.current.insert(request.key, None);
            }
            _ => {}
        }
        if (word, outcome) == (Word::Fill, Outcome::Acked) {
            let body = self
                .classes
                .get(request.class)
                .map_or(0, |class| class.body);
            self.fill_bytes = self.fill_bytes.saturating_add(body as u64);
        }
        if outcome == Outcome::Refused {
            let declined = (self.ops).declined((word != Word::Invalidate).then_some(flight.id));
            let cause = match (revoked, declined, started) {
                (true, ..) => "revoked".to_owned(),
                (false, Some(cause), _) => cause.to_owned(),
                (false, None, true) => self.unstarted(&request, word),
                (false, None, false) => self.unrecorded(true, "publication"),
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
        let to = self.maintained(from);
        if self.late(to) {
            return;
        }
        self.claimed(to);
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
            let restarted = self.reissued(self.flights[held].request);
            self.flights[held].request = restarted;
            self.ops.prepare(restarted);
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
            match self.begun(id, flight.request, word) {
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
            let issued = self.issue(request);
            self.versioned = Some((request, issued));
            self.ops.prepare(issued);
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
        let issued = match self.versioned.take() {
            Some((asked, issued)) if asked == request => issued,
            _ => self.issue(request),
        };
        let flight = Flight {
            id,
            request: issued,
            word,
            invalidated: false,
            held,
            right: match self.current.get(&request.key) {
                None => Some(1),
                Some(version) => *version,
            },
            acked: Vec::new(),
            asked_us: None,
        };
        let started = self.begun(id, issued, word);
        if word == Word::Invalidate && matches!(started, None | Some(Outcome::Acked)) {
            self.changed();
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
        match (self.unread, self.spent) {
            (true, _) => Some("clock".to_owned()),
            (false, true) => Some("versions: a key's versions are spent".to_owned()),
            (false, false) => self.ops.failed(),
        }
    }

    fn ended(&self) -> Option<String> {
        self.ops.ended()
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
