//! What a takeover's records add to the gated check of an armed cycle. The check publishes one report, and the
//! records stand in it under `takeover`.
//!
//! In the arm `event` a cycle is no result unless the judged start's fence record shows an own Preempt-and-Abort
//! that succeeded and a start ahead of it left a pending record. Behind both, a record of any start of the cycle
//! with a named extent that is not equal to its verified block, by a failed command or by another byte, fails a
//! verdict that holds, as `check:overwrite` or `check:readback`. The arm `control` runs no takeover: the check
//! states the records and adds no rule.

use serde::Serialize;
use serde_json::{Value, json};

use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::{Exercise, ordinals, record_name};
use super::super::super::cell::rules::Arm;
use super::super::check::failed_as;
use super::super::crash::{Verdict, stood};
use super::super::instants::recorded;
use super::fence::Fence;
use super::form::Form;
use super::records::{Act, Answer, Overwrite, Pending, Readback};

/// The records of one kind that the starts of the cycle left, up to the judged one and in their order.
type Listed<T> = Result<Vec<T>, String>;

/// The records of one cycle's takeover as the check of the start `ordinal` reads them. `fence` is that start's own.
pub(crate) struct Taken {
    form: Form,
    arm: Arm,
    ordinal: u64,
    fence: Result<Option<Fence>, String>,
    pending: Listed<Pending>,
    overwrite: Listed<Overwrite>,
    readback: Listed<Readback>,
}

fn listed<T: Answer>(exercise: &Exercise, judged: u64) -> Listed<T> {
    let (base, kind) = (&exercise.base, T::ACT.kind());
    let all = ordinals(&base.state, kind);
    let mut all = all.map_err(|error| format!("the {kind} records: {:?}", error.kind()))?;
    all.retain(|&ordinal| ordinal <= judged);
    all.sort_unstable();
    let read = |ordinal| recorded::<T>(&base.state, kind, ordinal, base).transpose();
    all.into_iter().filter_map(read).collect()
}

impl Taken {
    pub(crate) fn of(exercise: &Exercise, ordinal: u64, form: Form) -> Self {
        let base = &exercise.base;
        Self {
            form,
            arm: exercise.arm,
            ordinal,
            fence: recorded(&base.state, Act::Fence.kind(), ordinal, base),
            pending: listed(exercise, ordinal),
            overwrite: listed(exercise, ordinal),
            readback: listed(exercise, ordinal),
        }
    }

    /// `stated` puts the records into `report` as its member `takeover`: the fence record or null, and each other
    /// kind as a list, null where a record of it was refused.
    pub(crate) fn stated(&self, report: &mut Value) {
        fn member<T: Serialize>(read: &Result<T, String>) -> Value {
            json!(read.as_ref().ok())
        }
        report["takeover"] = json!({
            "form": self.form,
            "fence": member(&self.fence),
            "pending": member(&self.pending),
            "overwrite": member(&self.overwrite),
            "readback": member(&self.readback),
        });
    }

    /// `ruled` applies the takeover's rules behind the crash's, whose report and verdict it takes. A standing
    /// failure of rule 1 or 2 stands ahead of a refusal here as it does ahead of the crash's own, and the report
    /// then states the refusal under `refused` where the crash's rules stated none.
    pub(crate) fn ruled(&self, mut report: Value, verdict: Verdict) -> (Value, Verdict) {
        self.stated(&mut report);
        let (Arm::Event, Ok((mut result, clock))) = (self.arm, verdict.clone()) else {
            return (report, verdict);
        };
        if let Err(why) = self.placed() {
            if stood(&result).is_none() {
                (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
                return (report, Err(why));
            }
            told(format_args!("{why}"));
            if report["refused"].is_null() {
                report["refused"] = why.into();
            }
            return (report, Ok((result, clock)));
        }
        if let Some(rule) = self.failing().filter(|_| result["ok"] == true) {
            failed_as(&mut result, rule);
            report["result"] = result.clone();
        }
        (report, Ok((result, clock)))
    }

    /// Whether the records show the takeover that the exercise is about.
    ///
    /// # Errors
    ///
    /// The refusal of a record, [`Fence::preempted`]'s error, and the record that does not stand.
    fn placed(&self) -> Result<(), String> {
        let ordinal = self.ordinal;
        let fence = self.fence.as_ref().map_err(String::clone)?;
        let absent = || {
            let name = record_name(Act::Fence.kind(), ordinal);
            format!("{name} does not stand: the step successor asks for it")
        };
        fence.as_ref().ok_or_else(absent)?.preempted()?;
        let pending = self.pending.as_ref().map_err(String::clone)?;
        if !pending.iter().any(|record| record.of.ordinal < ordinal) {
            return Err(format!(
                "no start ahead of start {ordinal} left a pending record"
            ));
        }
        self.overwrite.as_ref().map_err(String::clone)?;
        self.readback.as_ref().map_err(String::clone)?;
        Ok(())
    }

    fn failing(&self) -> Option<&'static str> {
        fn exact<T: Answer>(records: &Listed<T>) -> bool {
            records.iter().flatten().all(Answer::exact)
        }
        match (exact(&self.overwrite), exact(&self.readback)) {
            (false, _) => Some("check:overwrite"),
            (true, false) => Some("check:readback"),
            (true, true) => None,
        }
    }
}
