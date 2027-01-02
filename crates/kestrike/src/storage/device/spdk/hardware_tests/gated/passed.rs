//! The judgment of a cycle whose interrupted start was armed at an instant of the capture pass: what its owner's last
//! record shows of the pass, which checkpoint the recovery behind the kill loaded, and what that recovery answers for
//! an invalidation that stood taken.
//!
//! Invariants:
//!
//! - SHOWN-OR-NONE: a cycle has a result only where the records place the kill. The owner's last record states the pass
//!   at the armed instant, beside a count of acknowledged acts that holds every row of the session. Else a release
//!   replaced it: [`Passed`] then states that hold, and the last record a committed Publish. An absent record places
//!   nothing.
//! - NAMED-LOADS: the recovery opens warm over the checkpoint that the store named at the kill: the ordered pass's where
//!   the last record states it committed, and the one ahead of that pass where it does not.
//! - REMOVAL-BINDS: a recovery serves no object whose removal's journal record lay inside the persisted prefix. No
//!   record shows such a record above the prefix at the kill: the owner writes its journal on behind its last answer,
//!   and [`Removal::persisted`] reads false also where the removal was not placed. So a hit beside a removal that the
//!   record does not place is no result.
//! - STANDING-FIRST: a verdict of `check:1` or `check:2` stands ahead of each of these, as [`stood`] reads it.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::super::cell::exercise::record_name;
use super::super::cell::ledger::{Ledger, Line};
use super::super::cell::ops::Op;
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::{Opening, unwritten};
use super::crash::{At, Interrupted, stood};
use super::instants::{Flight, recorded};
use super::ordered::Passed;
use super::pass::{Loaded, Named, Removal, Stage, unshown};

/// The invalidation that the record of `latest` states taken, where it is the first act of the pattern that the ledger
/// lacks: the count of the pattern's rows ahead of it, and its key. It binds a recovery behind those rows, as the one
/// act without a row that does.
pub(super) fn taken(
    pattern: &Pattern,
    ledger: &Ledger,
    latest: &Interrupted,
) -> Option<(usize, u64)> {
    let removal = latest.record.as_ref()?.pass?.removal?;
    let act = unwritten(pattern, ledger).filter(|act| *act == removed(&removal))?;
    Some((pattern.steps().position(|step| step == act)?, act.key))
}

fn removed(removal: &Removal) -> Act {
    Act {
        op: Op::Invalidate,
        key: removal.key,
        version: removal.version,
    }
}

/// The cycle as `check` read it. `ledger` ends ahead of the rows of that check's own refills, and `hit` and `missed`
/// are the keys by the first read of its scan.
pub(super) struct Cycle<'c> {
    pub(super) at: At<'c>,
    pub(super) opening: &'c Opening,
    pub(super) pattern: &'c Pattern,
    pub(super) ledger: &'c Ledger,
    pub(super) hit: &'c BTreeSet<u64>,
    pub(super) missed: &'c BTreeSet<u64>,
}

/// What the records show of the kill: the checkpoint that the store named there, whether a release ended the hold, and
/// the invalidation that stood taken with no acknowledgment.
struct Shown {
    named: Named,
    released: bool,
    removal: Option<Removal>,
}

impl Cycle<'_> {
    /// # Errors
    ///
    /// The first reason for which the records of `latest` do not show the pass at `stage` up to the kill, or behind it
    /// a release whose Publish committed (SHOWN-OR-NONE). A row of the session beyond the record's count is an act
    /// behind that record, and an act in flight there that is not the removal ended behind it too.
    fn shown(&self, latest: &Interrupted, stage: Stage) -> Result<Shown, String> {
        let (dir, base, _) = self.at;
        let start = latest.ordinal;
        let own = |line: &&Line| Some(line.session) == latest.session;
        let rows = self.ledger.lines.iter().filter(own).count() as u64;
        let written = |removal: &Removal| {
            let act = removed(removal);
            let same =
                |line: &Line| (line.op, line.key, line.version) == (act.op, act.key, act.version);
            self.ledger.lines.iter().filter(own).any(same)
        };
        let record = latest.record.as_ref();
        let (record, pass) = record
            .and_then(|record| Some((record, record.pass?)))
            .ok_or_else(|| unshown(start, stage, None))?;
        let uncounted = |acked: u64| {
            format!(
                "the ledger holds {rows} rows of the session of start {start}, and the record of the pass counts \
                 {acked} acknowledged acts: an act landed behind it"
            )
        };
        if rows > record.acked {
            return Err(uncounted(record.acked));
        }
        let lands = |flight: &Flight| {
            let named = (flight.op.as_str(), flight.key, flight.version);
            let taken = pass.removal.as_ref().map(removed);
            taken.is_some_and(|act| (act.op.word(), act.key, act.version) == named)
        };
        if let Some(flight) = (record.in_flight.as_ref()).filter(|flight| !lands(flight)) {
            return Err(format!(
                "the record of start {start} names the {} of key {} in flight, and no record states how it ended",
                flight.op, flight.key
            ));
        }
        let released = !pass.stands_at(stage);
        if released {
            let passed: Option<Passed> = recorded(dir, Passed::KIND, start, base)?;
            let passed = passed.ok_or_else(|| unshown(start, stage, Some(&pass)))?;
            let held = passed.pass;
            let same = passed.session == record.session && held.ahead == pass.ahead;
            if !(same && held.stated_by(passed.session) && held.stands_at(stage)) {
                return Err(format!(
                    "{} states another hold than one of start {start} at {}",
                    record_name(Passed::KIND, start),
                    stage.word()
                ));
            }
            if rows > passed.acked + u64::from(held.removal.as_ref().is_some_and(written)) {
                return Err(uncounted(passed.acked));
            }
            if pass.published.is_none()
                || held
                    .published
                    .is_some_and(|_| held.published != pass.published)
            {
                return Err(format!(
                    "the record of start {start} states no Publish that the released pass committed"
                ));
            }
        }
        let removal = pass.removal.filter(|removal| !written(removal));
        if let Some(removal) = removal
            && unwritten(self.pattern, self.ledger) != Some(removed(&removal))
        {
            return Err(format!(
                "the record of start {start} states the invalidation of key {} taken, and the ledger lacks another \
                 act ahead of it",
                removal.key
            ));
        }
        let named = pass.published.or(pass.ahead);
        let named = named.ok_or_else(|| unshown(start, stage, Some(&pass)))?;
        Ok(Shown {
            named,
            released,
            removal,
        })
    }

    /// How the recovery answered `key` ahead of a refill of it: a refill under the judged session stands behind a hit
    /// that `reuse` read, and the scan's first read is the other witness.
    fn answer(&self, key: u64) -> Option<&'static str> {
        let refilled = |line: &Line| line.key == key && Some(line.session) == self.opening.session;
        match self.hit.contains(&key) || self.ledger.lines.iter().any(refilled) {
            true => Some("hit"),
            false => self.missed.contains(&key).then_some("miss"),
        }
    }

    /// `ruled` holds the verdict of the crash's rules to the three judgments and returns the report with the member
    /// `pass`: the instant's word, the form (`held`, or `published` behind a release), the checkpoint that the records
    /// name for the kill, the one that loaded, and the removal with the recovery's answer for its key.
    ///
    /// Behind the standing failures [`stood`] names, and behind a verdict that is withheld already, the first of these
    /// decides: what [`Cycle::shown`] withholds; `check:checkpoint` for an open that is not warm or a load of another
    /// checkpoint; a result withheld where no loaded record stands, where the scan read no answer for the removal's
    /// key, and for a hit that the record places nowhere; `check:persisted-removal-served` for a hit of a removal
    /// inside the persisted prefix. Else the verdict stands as it came.
    pub(super) fn ruled(
        &self,
        (latest, stage): (&Interrupted, Stage),
        (mut report, verdict): (Value, Result<Value, String>),
    ) -> (Value, Result<Value, String>) {
        let (dir, base, judged) = self.at;
        let shown = self.shown(latest, stage);
        let loaded: Result<Option<Loaded>, String> = recorded(dir, Loaded::KIND, judged, base);
        let checkpoint = loaded.as_ref().ok().and_then(Option::as_ref);
        let checkpoint = checkpoint.and_then(|loaded| loaded.checkpoint);
        let removal = shown.as_ref().ok().and_then(|shown| shown.removal);
        let answer = removal.and_then(|removal| self.answer(removal.key));
        report["pass"] = json!({
            "word": stage.word(),
            "form": shown.as_ref().ok().map(|shown| if shown.released { "published" } else { "held" }),
            "named": shown.as_ref().ok().map(|shown| shown.named),
            "loaded": checkpoint,
            "removal": removal.map(|removal| json!({
                "key": removal.key,
                "version": removal.version,
                "persisted": removal.persisted,
                "answer": answer,
            })),
        });
        let mut result = match verdict {
            Ok(result) if stood(&result).is_none() => result,
            verdict => return (report, verdict),
        };
        let rule = shown.and_then(|shown| {
            if self.opening.open != Opened::Warm {
                return Ok(Some("check:checkpoint"));
            }
            let absent = || format!("no {} stands", record_name(Loaded::KIND, judged));
            if loaded?.ok_or_else(absent)?.checkpoint != Some(shown.named) {
                return Ok(Some("check:checkpoint"));
            }
            match (removal, answer) {
                (None, _) | (_, Some("miss")) => Ok(None),
                (Some(removal), Some(_)) if removal.persisted => {
                    Ok(Some("check:persisted-removal-served"))
                }
                (Some(removal), Some(_)) => Err(format!(
                    "the recovery serves key {}, whose invalidation stood taken, and the owner's last record states \
                     it with `persisted` false: that record gives no place of the removal in the journal, and no \
                     record gives the persisted prefix at the kill",
                    removal.key
                )),
                (Some(removal), None) => Err(format!(
                    "no read answers key {}, whose invalidation stood taken",
                    removal.key
                )),
            }
        });
        match rule {
            Ok(rule) => {
                if let Some(rule) = rule {
                    super::check::failed_as(&mut result, rule);
                }
                report["result"] = result.clone();
                (report, Ok(result))
            }
            Err(why) => {
                (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
                (report, Err(why))
            }
        }
    }
}
