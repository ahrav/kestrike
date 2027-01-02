//! `KESTRIKE_CELL_TURN` selects the cell's owner turn or the host's planned owner turn for the workload's volume kind.
//!
//! [`Shipped`] applies the planned owner's turn rules:
//!
//! - REST: after a maintenance call reports no more work, the next call waits until a turn's reading reaches `rest_us` past that call's turn. [`Shipped::changed`] ends the rest.
//! - WAIT: a fill whose claim finds no free run keeps its attempt and claims again each turn, ahead of later claims. It ends refused in the first turn whose own reading, the one that started the turn, reaches `run_wait_us` past the reading of the turn its wait began in.
//! - PUTS: at most `puts` fills are in flight, counting waiting fills and fills that wait for a fill record.
//! - RECORD: When all fill records are held at start, the fill stays in flight and retries after the turn's maintenance call. The loop can offer an ended fill's place again before a maintenance call returns the fill's record.
//! - PASS: Maintenance, waiting claims and restarted fills follow the turn's offers. A turn that starts a fill or follows a settle that ended one can defer all three for at most [`MAINTAIN_PASS_TURNS`] consecutive turns within [`MAINTAIN_PASS_US`] microseconds of the last turn that reached maintenance. Deferral requires `owed` to be false, `room` to exceed the number of fills in flight, and every fill to be clear of run and record waits.
//! - ONE-EXTENT: the workload's largest object takes one extent. The owner places an object of several extents one extent at a time and the cell's claim waits for the whole object, so [`marked`] refuses such a workload.

use std::ffi::OsString;

use serde_json::{Value, json};

use super::cell::binding::{self, OwnerTurn};
use super::cell::inputs::Reader;
use super::cell::phases::Plan;
use super::plan::planned;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{DomainReport, MaintainError, Maintained, Storage, WorkBudget};

pub(super) const VARIABLE: &str = "TURN";
const RULE: &str = "cell or plan";
const UNPLANNED: &str = "the host plans no owner over a volume of the workload's kind";
const SEVERAL: &str = "cell for a workload whose largest object takes more than one extent: under plan a fill waits for one run of its whole object, and the owner places such an object extent by extent";
const SEALED: &str = "cell beside the classes candidate, baseline and noise, whose runs give a sealed row its values, and a sealed row is read under the cell's turn";
/// The record's `full.marks` of a run under the planned turn.
pub(super) const MARKS: &str = "the host plan's watermarks for the tenure's keys, its PUTs and its request slots, as the record states them under turn: one free slot and the spare slots of a phase of fills stay free";
/// A fill refused at the end of its wait for a free run counts under this cause.
pub(super) const RUN_WAIT: &str = "run wait";
/// A fill refused unstarted while `puts` fills are in flight counts under this cause.
pub(super) const PUTS: &str = "puts";
/// The phase line's member of the starts that found every fill record held (RECORD).
pub(super) const RECORD_WAITS: &str = "record_waits";
pub(super) const MAINTAIN_PASS_TURNS: u32 = 4;
pub(super) const MAINTAIN_PASS_US: u64 = 15;

/// `named` returns `None` for `cell` or an unset variable and the planned turn for `plan`.
///
/// # Errors
///
/// `named` refuses any other word, `plan` beside a `class` other than `characterization`, and `plan` when the host's plan has no row for `kind`.
#[allow(dead_code)]
pub(super) fn named(
    var: &dyn Fn(&str) -> Option<OsString>,
    of: (&str, &str),
) -> Result<Option<OwnerTurn>, String> {
    named_rated(var, of, None)
}

/// [`named`] over the plan of the volume's stated rates.
pub(super) fn named_rated(
    var: &dyn Fn(&str) -> Option<OsString>,
    (kind, class): (&str, &str),
    rated: Option<&binding::Rated>,
) -> Result<Option<OwnerTurn>, String> {
    match Reader(var).set(VARIABLE)?.as_deref() {
        None | Some("cell") => Ok(None),
        Some("plan") if class != "characterization" => {
            Err(Reader::refused(VARIABLE, "plan", SEALED))
        }
        Some("plan") => {
            let planned = binding::owner_turn_rated(kind, rated);
            let turn = planned.map_err(|refused| Reader::refused(VARIABLE, "plan", &refused))?;
            (turn.map(Some)).ok_or_else(|| Reader::refused(VARIABLE, "plan", UNPLANNED))
        }
        Some(other) => Err(Reader::refused(VARIABLE, other, RULE)),
    }
}

/// `marked` validates the planned owner's watermarks for `plan`'s shape and `spare_slots` and pairs `turn` with the record's `turn` member: the word, the turn's values and those watermarks. The watermarks hold for every count of keys, because a tenure's storage holds one object slot more than its keys.
///
/// # Errors
///
/// `marked` names `KESTRIKE_CELL_TURN` with the plan's refusal of the watermarks, and refuses a shape whose largest object takes more than one extent (ONE-EXTENT).
pub(super) fn marked(
    plan: &Plan,
    turn: OwnerTurn,
    spare_slots: usize,
) -> Result<(OwnerTurn, Value), String> {
    let (held, watermarks) = planned(&plan.shape, false, &turn, spare_slots)
        .map_err(|refused| Reader::refused(VARIABLE, "plan", &refused))?;
    if held.config.largest_geometry().extents() > 1 {
        return Err(Reader::refused(VARIABLE, "plan", SEVERAL));
    }
    let stated = json!({
        "word": "plan",
        "maintain": turn.maintain,
        "rest_us": turn.rest_us,
        "puts": turn.puts,
        "run_waiters": turn.run_waiters,
        "run_wait_us": turn.run_wait_us,
        "requests": turn.requests,
        "watermarks": watermarks,
    });
    Ok((turn, stated))
}

/// `stated` returns the record's `turn` member.
pub(super) fn stated(turn: Option<&(OwnerTurn, Value)>) -> Value {
    turn.map_or_else(|| json!({"word": "cell"}), |(_, stated)| stated.clone())
}

pub(super) struct Shipped {
    pub(super) plan: OwnerTurn,
    work: usize,
    /// `now_us` holds the current turn's reading.
    now_us: u64,
    rest_until_us: Option<u64>,
    /// `waiting` pairs each waiting fill's id with its deadline, in wait order.
    waiting: Vec<(u64, u64)>,
    busy: bool,
    passed: u32,
    reached_us: u64,
    owed: bool,
    room: u64,
    fresh: usize,
}

fn room(storage: &Storage<TestPlatform>, domain: &DomainReport) -> u64 {
    if binding::domain_short(domain) {
        return 0;
    }
    let terms = storage.floor_terms();
    let record = terms.map_or(u64::MAX, |terms| terms.record_units.max(1));
    let retired = domain.retired_limit.saturating_sub(domain.retired_units);
    let slots = domain.free_slots + binding::filling_slots(domain) + domain.in_flight;
    let above_mark = slots.saturating_sub(domain.min_free_slots);
    let free = domain.placeable_units.min(domain.free_units) + domain.in_flight_units;
    let above_low = free.saturating_sub(domain.escrow_units + domain.low_units);
    (domain.free_slots.min(above_mark) as u64)
        .min(above_low / record)
        .min(domain.claimable_units / record)
        .min(retired / record)
}

impl Shipped {
    pub(super) fn over(plan: OwnerTurn, storage: &Storage<TestPlatform>, now_us: u64) -> Self {
        Self {
            plan,
            work: binding::maintain_work(storage, plan.maintain),
            now_us,
            rest_until_us: None,
            waiting: Vec::new(),
            busy: false,
            passed: 0,
            reached_us: 0,
            owed: false,
            room: 0,
            fresh: 0,
        }
    }

    pub(super) fn offered(&mut self) {
        self.fresh += 1;
    }

    pub(super) fn waiting(&self) -> usize {
        self.waiting.len()
    }

    pub(super) fn turned(&mut self, now_us: u64) -> usize {
        self.now_us = now_us;
        let fresh = std::mem::take(&mut self.fresh).min(self.waiting.len());
        let older = self.waiting.len() - fresh;
        let until_us = now_us.saturating_add(self.plan.run_wait_us);
        for wait in &mut self.waiting[older..] {
            wait.1 = until_us;
        }
        older
    }

    pub(super) fn began(&mut self) {
        self.busy = true;
    }

    pub(super) fn reserved(&mut self) {
        self.room = self.room.saturating_sub(1);
    }

    pub(super) fn ended(&mut self) {
        self.busy = true;
        self.room = self.room.saturating_sub(1);
    }

    pub(super) fn reported(
        &mut self,
        storage: &Storage<TestPlatform>,
        result: &Result<Maintained, MaintainError>,
    ) {
        match result {
            Ok(Maintained::Open(report)) => {
                self.owed = report.more_work
                    || report
                        .domain
                        .is_some_and(|domain| binding::domain_short(&domain));
                if let Some(domain) = &report.domain {
                    self.room = room(storage, domain);
                }
            }
            Ok(Maintained::Closed(_)) => {}
            Err(_) => self.owed = true,
        }
    }

    pub(super) fn passes(&mut self, now_us: u64, live: u64, recordless: bool) -> bool {
        let passes = std::mem::take(&mut self.busy)
            && !self.owed
            && self.room > live
            && self.passed < MAINTAIN_PASS_TURNS
            && now_us.saturating_sub(self.reached_us) < MAINTAIN_PASS_US
            && self.waiting.is_empty()
            && !recordless;
        match passes {
            true => self.passed += 1,
            false => (self.passed, self.reached_us) = (0, now_us),
        }
        passes
    }

    /// `due` returns whether the current turn's maintenance stage makes a call (REST).
    pub(super) fn due(&mut self) -> bool {
        match self.rest_until_us {
            Some(until_us) if self.now_us < until_us => false,
            _ => {
                self.rest_until_us = None;
                true
            }
        }
    }

    /// The reading that started the current turn, which the end of a wait is judged against (WAIT).
    pub(super) fn now_us(&self) -> u64 {
        self.now_us
    }

    pub(super) fn work(&self) -> WorkBudget {
        WorkBudget::new(self.work)
    }

    /// `rested` starts the rest after the current turn's call reported no more work.
    pub(super) fn rested(&mut self) {
        self.rest_until_us = Some(self.now_us.saturating_add(self.plan.rest_us));
    }

    /// Callers invoke `changed` when a begun fill or replace ends, an invalidation is accepted, or a wait begins.
    pub(super) fn changed(&mut self) {
        self.rest_until_us = None;
    }

    /// `waits` starts fill `id`'s wait in the current turn (WAIT).
    pub(super) fn waits(&mut self, id: u64) {
        let until_us = self.now_us.saturating_add(self.plan.run_wait_us);
        self.waiting.push((id, until_us));
        self.changed();
    }

    /// `waited` drains the waiting fills in wait order. The caller returns each fill that still waits through [`Shipped::still`].
    pub(super) fn waited(&mut self) -> Vec<(u64, u64)> {
        std::mem::take(&mut self.waiting)
    }

    pub(super) fn still(&mut self, id: u64, until_us: u64) {
        self.waiting.push((id, until_us));
    }
}
