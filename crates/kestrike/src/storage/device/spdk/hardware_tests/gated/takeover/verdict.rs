//! What a takeover's records add to the gated check of an armed cycle. The check publishes one report, and the
//! records stand in it under `takeover`.
//!
//! In the arm `event` a cycle is no result with no fence record whose own Preempt-and-Abort succeeded, and with no
//! pending record of a start ahead of the judged one. Behind both, a named extent that read other bytes fails a
//! verdict that holds, as `check:overwrite` or `check:readback`. The arm `control` runs no takeover: the check
//! states the records and adds no rule.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::{Exercise, ordinals, record_name};
use super::super::super::cell::rules::Arm;
use super::super::check::failed_as;
use super::super::crash::{Verdict, stood};
use super::super::instants::recorded;
use super::commands::exact;
use super::fence::Fence;
use super::form::Form;
use super::records::{Act, Overwrite, Pending, Readback};

type Read<T> = Result<Option<T>, String>;

/// The records of one cycle's takeover as the check of the start `ordinal` reads them. `pending` is the former's:
/// that of the latest start ahead of the judged one, and in the arm `control`, where one tenure runs the whole
/// cycle, of the judged one too.
pub(crate) struct Taken {
    form: Form,
    arm: Arm,
    ordinal: u64,
    pending: Read<Pending>,
    fence: Read<Fence>,
    overwrite: Read<Overwrite>,
    readback: Read<Readback>,
}

impl Taken {
    pub(crate) fn of(exercise: &Exercise, ordinal: u64, form: Form) -> Self {
        let (base, arm) = (&exercise.base, exercise.arm);
        let dir = base.state.as_path();
        fn read<T: DeserializeOwned + Serialize>(
            act: Act,
            ordinal: u64,
            exercise: &Exercise,
        ) -> Read<T> {
            let base = &exercise.base;
            recorded(&base.state, act.kind(), ordinal, base)
        }
        let former = |former: &u64| *former < ordinal || arm == Arm::Control && *former == ordinal;
        let pending = ordinals(dir, Act::Pending.kind())
            .map_err(|error| format!("the pending records: {:?}", error.kind()))
            .and_then(|all| match all.into_iter().filter(former).max() {
                Some(former) => read(Act::Pending, former, exercise),
                None => Ok(None),
            });
        Self {
            form,
            arm,
            ordinal,
            pending,
            fence: read(Act::Fence, ordinal, exercise),
            overwrite: read(Act::Overwrite, ordinal, exercise),
            readback: read(Act::Readback, ordinal, exercise),
        }
    }

    /// `stated` puts the records into `report` as its member `takeover`, null for each that does not stand or was
    /// refused.
    pub(crate) fn stated(&self, report: &mut Value) {
        fn member<T: Serialize>(read: &Read<T>) -> Value {
            let record = read.as_ref().ok().and_then(Option::as_ref);
            json!(record)
        }
        report["takeover"] = json!({
            "form": self.form,
            "pending": member(&self.pending),
            "fence": member(&self.fence),
            "overwrite": member(&self.overwrite),
            "readback": member(&self.readback),
        });
    }

    /// `ruled` is the verdict of the crash's rules behind the takeover's, with the report that states it. A
    /// standing failure of rule 1 or 2 stands ahead of a refusal here as it does ahead of the crash's: the report
    /// then states the refusal under `refused`.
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
            report["refused"] = why.into();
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
        let absent = || format!("no start ahead of start {ordinal} left a pending record");
        pending.as_ref().ok_or_else(absent)?;
        self.overwrite.as_ref().map_err(String::clone)?;
        self.readback.as_ref().map_err(String::clone)?;
        Ok(())
    }

    fn failing(&self) -> Option<&'static str> {
        let overwrite = self.overwrite.as_ref().ok()?.as_ref();
        let readback = self.readback.as_ref().ok()?.as_ref();
        let overwritten = overwrite.is_none_or(exact);
        let reread = readback.is_none_or(exact);
        match (overwritten, reread) {
            (false, _) => Some("check:overwrite"),
            (true, false) => Some("check:readback"),
            (true, true) => None,
        }
    }
}
