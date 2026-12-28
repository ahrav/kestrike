//! Late-RESULT histories: an upload whose write the device holds past the client's deadline, and one whose
//! write is released before it.
//!
//! An upload whose deadline passes before its RESULT ends `Unknown`, never `Published`, also when the owner
//! receipted every fragment. The rule is `PUBLISHED_EARLY` below, which `narrate/rules.rs` holds.
//!
//! Both histories run one upload of version B, one fragment, under key 1 from the uploading client of the
//! single-owner world, and hold every write command the owner's device accepts. Each waits until the device
//! holds the upload's write and until the client holds the owner's receipt of every fragment, so the client
//! has nothing left to send and awaits the RESULT alone.
//!
//! - `lr1-put-result-late`: the write stays held past the client's deadline. The outcome
//!   is judged at the first step after the deadline at which the client decided, with the write still
//!   pending on the device: no RESULT can exist, so `Unknown` is the only outcome that states what the
//!   client knows. While the write is pending, `Published` violates `PUBLISHED_EARLY` at every accepted
//!   RESULT count. The kill counts only with its premises marked: the hold armed, the write held, every
//!   fragment receipted with the upload undecided, and the write still pending at the judgment.
//! - `lr1-put-result-in-time`: the same steps over a link that taps its frames, but the write is
//!   released before the deadline. The owner publishes and sends its RESULT. The upload must end
//!   `Published` with a RESULT that crossed the link and that the client accepted. `Published` without
//!   one fails UNBACKED, the rule of `histories/receipts.rs`. `NotStarted` and `Failed`, after the
//!   owner's receipt of every fragment, and `Unknown` after an accepted RESULT fail UNPUBLISHED.
//!   `Unknown` with no RESULT accepted ends the run unsuccessful: an upload whose resends run out
//!   before its RESULT arrives ends that way with the write released in time.
//! - `lr1-put-late-as-published` and `lr1-put-late-as-no-effect`: controls over the steps of
//!   `lr1-put-result-late` that judge the timed-out upload as `Published` and as `NotStarted`.
//! - `lr1-put-in-time-unpublished` and `lr1-put-in-time-uncounted`: controls over the steps of
//!   `lr1-put-result-in-time`. The first judges the decided upload as `NotStarted` and fails
//!   UNPUBLISHED; the second judges it with no RESULT counted as accepted and fails UNBACKED.
//!
//! The hold, the wait for the deadline and the judgment follow `histories/incidents.rs` (`i1-put`), whose
//! own steps are private to that file and hold the transmit references as well.

use super::super::super::frame::Kind;
use super::incidents::captured;
use super::receipts::{TAPPED, tap_only, unbacked};
use super::*;

/// The rule both histories judge.
const PUBLISHED_EARLY: &str = "a timed-out upload claimed publication before its RESULT";

/// The rule of the opposite misstatement, which `narrate/rules.rs` also holds.
const NO_EFFECT: &str = "a timed-out upload claimed no effect after its DATA reached the owner";

/// The rule of `histories/receipts.rs`, which the upload released in time is held to as well.
const UNBACKED: &str = "an upload claimed publication without a delivered RESULT";

/// The rule `put_published` raises for an upload on links that lose nothing.
const UNPUBLISHED: &str = "the upload's result was other than published";

const ARMED: &str = "owner write commands held";
const WRITE_HELD: &str = "owner write held";
const RECEIPT: &str = "every fragment receipted, RESULT awaited";
const PENDING: &str = "the write was pending at the judgment";
const EARLY: &str = "the write released before the deadline";
const RELEASED: &str = "the held write released";
const UNKNOWN: &str = "the timed-out upload ended unknown";
const PUBLISHED: &str = "upload published by an accepted RESULT";

/// Holds every write command the owner's device accepts from here on. Reads and transmit references run
/// free, so the owner's receipts reach the client.
fn hold_writes(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_writes = true;
    mark(world, ARMED)
}

/// Holds as `hold_writes` does, then taps the link, which records each frame it carries and drops none.
fn hold_writes_tapped(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    hold_writes(world, now);
    tap_only(world, now)
}

/// Begins the upload of version B and has the run reach the first microsecond past its deadline.
fn begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.deadline = now + super::super::WAIT_US;
    world.history.wake = Some(world.history.deadline + 1);
    put_begin(world, now)
}

/// Fragments of the uploaded object.
fn fragments() -> u32 {
    (VERSION_B_LEN as u32).div_ceil(FRAGMENT_LEN)
}

/// The client holds the owner's cumulative receipt of every fragment.
fn every_fragment_receipted(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_receipt(id))
        .is_some_and(|(_, base, _)| base >= fragments())
}

/// The receipt is a premise only while the upload is undecided: the client then awaits its RESULT.
fn receipt(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let undecided = world.scene.clients[0].put_outcome(id).is_none();
    premised(world, undecided, RECEIPT)
}

/// Every write the history held is still pending on the device, and there is one.
fn write_pending(world: &Mixed<'_, '_, '_>) -> bool {
    !world.history.writes.is_empty() && writes_pending(world)
}

fn release_writes(world: &mut Mixed<'_, '_, '_>) {
    world.history.hold_writes = false;
    for token in std::mem::take(&mut world.history.writes) {
        world.scene.control.release(token);
    }
}

fn deadline_passed(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.deadline
}

/// The history requires `Unknown` because the write is still pending at the judgment.
fn judge_outcome(world: &mut Mixed<'_, '_, '_>, outcome: UploadOutcome) -> u64 {
    match outcome {
        UploadOutcome::Published => fail(world, Obligation::History, rule!(PUBLISHED_EARLY)),
        UploadOutcome::Unknown => mark(world, UNKNOWN),
        UploadOutcome::NotStarted | UploadOutcome::Failed(_) => {
            fail(world, Obligation::History, rule!(NO_EFFECT))
        }
    }
}

/// The scenario's judgment: past the deadline, once the client decided, with the write still pending.
fn judged_while_held(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let Some(outcome) = world.collect_put(id) else {
        return STAY;
    };
    let pending = write_pending(world);
    if premised(world, pending, PENDING) == 0 {
        return 0;
    }
    judge_outcome(world, outcome)
}

/// The control supplies `Published` as the timed-out upload's outcome.
fn held_as_published(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judged_while_held_as(world, now, UploadOutcome::Published)
}

/// A control: the timed-out upload is judged as `NotStarted`, after the owner receipted its DATA.
fn held_as_no_effect(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judged_while_held_as(world, now, UploadOutcome::NotStarted)
}

/// Collects the decided upload and judges `outcome` in its place, under the scenario's premise.
fn judged_while_held_as(world: &mut Mixed<'_, '_, '_>, _: u64, outcome: UploadOutcome) -> u64 {
    let id = world.history.put.expect("a PUT");
    if world.collect_put(id).is_none() {
        return STAY;
    }
    let pending = write_pending(world);
    if premised(world, pending, PENDING) == 0 {
        return 0;
    }
    judge_outcome(world, outcome)
}

/// Releases the held write after the judgment, so the run ends with no command held.
fn release_late(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    release_writes(world);
    mark(world, RELEASED)
}

/// The sibling releases the write while the upload is undecided and its deadline is ahead.
fn release_early(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let ahead = now < world.history.deadline
        && world.scene.clients[0].put_outcome(id).is_none()
        && write_pending(world);
    release_writes(world);
    premised(world, ahead, EARLY)
}

/// The sibling's judgment, once the client decided: the write was released before the deadline and the
/// owner receipted every fragment, so the upload ends `Published`, backed by a RESULT the link carried
/// and the client accepted, of which `accepted` is the client's count. `Published` with either count at
/// zero fails `UNBACKED`, as `unbacked` of `histories/receipts.rs` reads it. `NotStarted` and `Failed`
/// fail `UNPUBLISHED`, and so does `Unknown` beside an accepted RESULT, which resolves an unknown
/// upload. `Unknown` with none accepted is a premise that did not form: the client's resends can run
/// out before the RESULT arrives.
fn judge_in_time(world: &mut Mixed<'_, '_, '_>, outcome: UploadOutcome, accepted: u64) -> u64 {
    let crossed = captured(world, Kind::PutResult, false);
    match outcome {
        UploadOutcome::Published if unbacked(Some(outcome), accepted, crossed) => {
            fail(world, Obligation::History, rule!(UNBACKED))
        }
        UploadOutcome::Published => mark(world, PUBLISHED),
        UploadOutcome::NotStarted | UploadOutcome::Failed(_) => {
            fail(world, Obligation::History, rule!(UNPUBLISHED))
        }
        UploadOutcome::Unknown if accepted > 0 => {
            fail(world, Obligation::History, rule!(UNPUBLISHED))
        }
        UploadOutcome::Unknown => premised(world, false, PUBLISHED),
    }
}

/// Collects the decided upload and judges what `handed` makes of its outcome and of the client's
/// count of accepted RESULTs.
fn judged_when_decided_as(
    world: &mut Mixed<'_, '_, '_>,
    handed: fn(UploadOutcome, u64) -> (UploadOutcome, u64),
) -> u64 {
    let id = world.history.put.expect("a PUT");
    let Some(outcome) = world.collect_put(id) else {
        return STAY;
    };
    let (outcome, accepted) = handed(outcome, world.scene.clients[0].put_results());
    judge_in_time(world, outcome, accepted)
}

fn judged_when_decided(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judged_when_decided_as(world, |outcome, accepted| (outcome, accepted))
}

/// A control: the sibling's decided upload is judged as `NotStarted`.
fn decided_as_unpublished(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judged_when_decided_as(world, |_, accepted| (UploadOutcome::NotStarted, accepted))
}

/// A control: the sibling's decided upload is judged with no RESULT counted as accepted.
fn decided_as_uncounted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judged_when_decided_as(world, |outcome, _| (outcome, 0))
}

const TIMED_OUT: [Step; 9] = [
    step("hold-writes", always, hold_writes),
    step("put-begin", active_put, begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("write-held", write_held, mark_write_held),
    step("receipt", every_fragment_receipted, receipt),
    step("deadline", deadline_passed, judged_while_held),
    step("release", always, release_late),
    JUDGE,
];

const RELEASED_IN_TIME: [Step; 9] = [
    step("hold-writes", always, hold_writes_tapped),
    step("put-begin", active_put, begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("write-held", write_held, mark_write_held),
    step("receipt", every_fragment_receipted, receipt),
    step("release", always, release_early),
    step("decided", put_decided, judged_when_decided),
    JUDGE,
];

const LATE_AS_PUBLISHED: [Step; 9] = replaced(
    TIMED_OUT,
    "deadline",
    step("deadline-as-published", deadline_passed, held_as_published),
);

const LATE_AS_NO_EFFECT: [Step; 9] = replaced(
    TIMED_OUT,
    "deadline",
    step("deadline-as-no-effect", deadline_passed, held_as_no_effect),
);

const IN_TIME_UNPUBLISHED: [Step; 9] = replaced(
    RELEASED_IN_TIME,
    "decided",
    step(
        "decided-as-unpublished",
        put_decided,
        decided_as_unpublished,
    ),
);

const IN_TIME_UNCOUNTED: [Step; 9] = replaced(
    RELEASED_IN_TIME,
    "decided",
    step("decided-as-uncounted", put_decided, decided_as_uncounted),
);

const TIMED_OUT_WITNESSES: &[&str] = &[
    ARMED,
    "upload begun",
    "upload prepared",
    "upload DATA supplied",
    WRITE_HELD,
    RECEIPT,
    PENDING,
    UNKNOWN,
    RELEASED,
];

const RELEASED_IN_TIME_WITNESSES: &[&str] = &[
    ARMED,
    TAPPED,
    "upload begun",
    "upload prepared",
    "upload DATA supplied",
    WRITE_HELD,
    RECEIPT,
    EARLY,
    PUBLISHED,
];

/// The marks a kill of the rule needs: the hold armed, the write held, every fragment receipted with the
/// upload undecided, and the write still pending when the outcome was judged.
const TIMED_OUT_PREMISE: &[&str] = &[ARMED, WRITE_HELD, RECEIPT, PENDING];

/// The marks a kill needs in the sibling: the hold armed, the link tapped, the write held, every
/// fragment receipted with the upload undecided, and the write released before the deadline.
const RELEASED_IN_TIME_PREMISE: &[&str] = &[ARMED, TAPPED, WRITE_HELD, RECEIPT, EARLY];

const JUDGED: &[Obligation] = &[Obligation::History];

pub(super) const CHECKS: [(&str, Obligation); 2] = [
    (UNKNOWN, Obligation::History),
    (PUBLISHED, Obligation::History),
];

const fn late_result(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    expect: Expect,
    premise: &'static [&'static str],
) -> History {
    control(
        uploading(history(name, script, witnesses, JUDGED, expect), 1),
        premise,
    )
}

pub(super) const LATE_RESULTS: [History; 6] = [
    late_result(
        "lr1-put-result-late",
        &TIMED_OUT,
        TIMED_OUT_WITNESSES,
        Expect::Pass,
        TIMED_OUT_PREMISE,
    ),
    late_result(
        "lr1-put-result-in-time",
        &RELEASED_IN_TIME,
        RELEASED_IN_TIME_WITNESSES,
        Expect::Pass,
        RELEASED_IN_TIME_PREMISE,
    ),
    late_result(
        "lr1-put-late-as-published",
        &LATE_AS_PUBLISHED,
        TIMED_OUT_WITNESSES,
        Expect::Violation(Obligation::History, PUBLISHED_EARLY),
        TIMED_OUT_PREMISE,
    ),
    late_result(
        "lr1-put-late-as-no-effect",
        &LATE_AS_NO_EFFECT,
        TIMED_OUT_WITNESSES,
        Expect::Violation(Obligation::History, NO_EFFECT),
        TIMED_OUT_PREMISE,
    ),
    late_result(
        "lr1-put-in-time-unpublished",
        &IN_TIME_UNPUBLISHED,
        RELEASED_IN_TIME_WITNESSES,
        Expect::Violation(Obligation::History, UNPUBLISHED),
        RELEASED_IN_TIME_PREMISE,
    ),
    late_result(
        "lr1-put-in-time-uncounted",
        &IN_TIME_UNCOUNTED,
        RELEASED_IN_TIME_WITNESSES,
        Expect::Violation(Obligation::History, UNBACKED),
        RELEASED_IN_TIME_PREMISE,
    ),
];

#[cfg(test)]
mod tests {
    use super::super::super::{End, LIMITS, mixed_run, sites_for};
    use super::super::incidents::drop_every_result;
    use super::super::named;
    use super::*;

    /// What the sibling's judgment is handed in place of the decided upload: an outcome, and a count of
    /// accepted RESULTs or `None` for the client's own.
    const HANDED: [(UploadOutcome, Option<u64>); 4] = [
        (UploadOutcome::Failed(Status::TimedOut), None),
        (UploadOutcome::Unknown, None),
        (UploadOutcome::Unknown, Some(0)),
        (UploadOutcome::Published, Some(1)),
    ];

    fn handed<const AT: usize>(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        judged_when_decided_as(world, |_, accepted| {
            let (outcome, count) = HANDED[AT];
            (outcome, count.unwrap_or(accepted))
        })
    }

    /// `script` with its judging step handing `judge_in_time` the pair `HANDED[AT]`.
    const fn judging<const AT: usize>(script: [Step; 9]) -> [Step; 9] {
        replaced(
            script,
            "decided",
            step("decided", put_decided, handed::<AT>),
        )
    }

    /// Holds the owner's writes and drops every PUT RESULT toward the client.
    fn hold_writes_dropping(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        hold_writes(world, now);
        drop_every_result(world, now)
    }

    const FAILED: [Step; 9] = judging::<0>(RELEASED_IN_TIME);
    const UNKNOWN_AFTER_A_RESULT: [Step; 9] = judging::<1>(RELEASED_IN_TIME);
    const UNKNOWN_BEFORE_A_RESULT: [Step; 9] = judging::<2>(RELEASED_IN_TIME);
    const COUNTED_OVER_A_DROP: [Step; 9] = judging::<3>(replaced(
        RELEASED_IN_TIME,
        "hold-writes",
        step("hold-writes", always, hold_writes_dropping),
    ));

    /// The end of `lr1-put-result-in-time` under `root` with `script` in place of its own and, when
    /// `untapped`, with the tap out of its witnesses and its premise.
    fn ended_under(root: u64, script: &'static [Step], untapped: bool) -> (End, Option<Failure>) {
        let name = "lr1-put-result-in-time";
        let (profile, mut plan, goal) = named(name, root).expect(name);
        plan.script = script;
        if untapped {
            plan.witnesses = &[PUBLISHED];
            plan.premise = &[ARMED, WRITE_HELD, RECEIPT, EARLY];
        }
        let chooser = profile.recorder(&sites_for(&plan));
        let (ran, first, _) = mixed_run(chooser, &profile, plan, goal, LIMITS, &mut ());
        (ran.report.end, first)
    }

    /// The upload released in time fails `UNPUBLISHED` when its judgment is handed `Failed`, and when it
    /// is handed `Unknown` beside the RESULT the client accepted. Handed `Unknown` with no RESULT
    /// counted, the run ends unsuccessful under `PUBLISHED` and records no violation.
    #[test]
    fn an_upload_released_in_time_fails_history_for_each_end_its_result_excludes() {
        let unpublished = || Some(Failure::Violation(Obligation::History, rule!(UNPUBLISHED)));
        for root in [1, 250, 500] {
            assert_eq!(
                ended_under(root, &FAILED, false),
                (End::Done, unpublished()),
                "Failed at {root}"
            );
            assert_eq!(
                ended_under(root, &UNKNOWN_AFTER_A_RESULT, false),
                (End::Done, unpublished()),
                "Unknown after a RESULT at {root}"
            );
            assert_eq!(
                ended_under(root, &UNKNOWN_BEFORE_A_RESULT, false),
                (End::Done, Some(Failure::Unsuccessful(PUBLISHED))),
                "Unknown before a RESULT at {root}"
            );
        }
    }

    /// Over a link that drops every RESULT, `Published` handed with one RESULT counted as accepted
    /// fails `UNBACKED` through the link's count alone.
    #[test]
    fn a_publication_the_link_carried_no_result_for_fails_the_rule() {
        for root in [1, 250, 500] {
            assert_eq!(
                ended_under(root, &COUNTED_OVER_A_DROP, true),
                (
                    End::Done,
                    Some(Failure::Violation(Obligation::History, rule!(UNBACKED)))
                ),
                "{root}"
            );
        }
    }
}
