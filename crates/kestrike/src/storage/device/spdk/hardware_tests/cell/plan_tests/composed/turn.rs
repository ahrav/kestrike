//! `KESTRIKE_CELL_TURN` selects the cell's owner turn or the host's planned owner turn for the workload's volume kind.
//!
//! [`Shipped`] applies the planned owner's turn rules:
//!
//! - REST: after a maintenance call reports no more work, the next call waits until a turn's reading reaches `rest_us` past that call's turn. [`Shipped::changed`] ends the rest.
//! - WAIT: a fill whose claim finds no free run keeps its attempt and claims again each turn, ahead of later claims. It ends refused in the first turn whose reading reaches `run_wait_us` past the turn its wait began in.
//! - PUTS: at most `puts` fills are in flight, counting waiting fills.

use std::ffi::OsString;

use serde_json::{Value, json};

use super::cell::binding::{self, OwnerTurn};
use super::cell::inputs::Reader;
use super::cell::phases::Plan;
use super::plan::planned;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{Storage, WorkBudget};

pub(super) const VARIABLE: &str = "TURN";
const RULE: &str = "cell or plan";
const UNPLANNED: &str = "the host plans no owner over a volume of the workload's kind";
const SEALED: &str = "cell beside the classes candidate, baseline and noise, whose runs give a sealed row its values, and a sealed row is read under the cell's turn";
/// The record's `full.marks` of a run under the planned turn.
pub(super) const MARKS: &str = "the host plan's watermarks for the tenure's keys, its PUTs and its request slots, as the record states them under turn: one free slot and the spare slots of a phase of fills stay free";
/// A fill refused at the end of its wait for a free run counts under this cause.
pub(super) const RUN_WAIT: &str = "run wait";
/// A fill refused unstarted while `puts` fills are in flight counts under this cause.
pub(super) const PUTS: &str = "puts";

/// `named` returns `None` for `cell` or an unset variable and the planned turn for `plan`.
///
/// # Errors
///
/// `named` refuses any other word, `plan` beside a `class` other than `characterization`, and `plan` when the host's plan has no row for `kind`.
pub(super) fn named(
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
            let planned = binding::owner_turn(kind, rated);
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
/// `marked` names `KESTRIKE_CELL_TURN` with the plan's refusal of the watermarks.
pub(super) fn marked(
    plan: &Plan,
    turn: OwnerTurn,
    spare_slots: usize,
) -> Result<(OwnerTurn, Value), String> {
    let (_, watermarks) = planned(&plan.shape, false, &turn, spare_slots)
        .map_err(|refused| Reader::refused(VARIABLE, "plan", &refused))?;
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

/// `stated` returns the record's `turn` member. Under the planned turn it holds `shape_selected`, whether every attach of the run held the product's shape for the run's rates: the turn is that plan's, so a run whose attach held another shape states `false` or `null` there.
pub(super) fn stated(turn: Option<&(OwnerTurn, Value)>, selected: Option<bool>) -> Value {
    let Some((_, stated)) = turn else {
        return json!({"word": "cell"});
    };
    let mut stated = stated.clone();
    stated["shape_selected"] = json!(selected);
    stated
}

pub(super) struct Shipped {
    pub(super) plan: OwnerTurn,
    work: usize,
    /// `now_us` holds the current turn's reading.
    now_us: u64,
    rest_until_us: Option<u64>,
    /// `waiting` pairs each waiting fill's id with its deadline, in wait order.
    waiting: Vec<(u64, u64)>,
}

impl Shipped {
    pub(super) fn over(plan: OwnerTurn, storage: &Storage<TestPlatform>, now_us: u64) -> Self {
        Self {
            plan,
            work: binding::maintain_work(storage, plan.maintain),
            now_us,
            rest_until_us: None,
            waiting: Vec::new(),
        }
    }

    /// `due` starts the turn at `now_us` and returns whether its maintenance stage makes a call (REST).
    pub(super) fn due(&mut self, now_us: u64) -> bool {
        self.now_us = now_us;
        match self.rest_until_us {
            Some(until_us) if now_us < until_us => false,
            _ => {
                self.rest_until_us = None;
                true
            }
        }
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
