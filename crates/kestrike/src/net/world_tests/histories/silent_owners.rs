//! Silent-owner histories: an upload the owner published, with and without its RESULT reaching the client.
//!
//! The oracle's rule "an attempt that did not publish published": a client may report `Failed(_)` or
//! `NotStarted` only for an attempt whose publication cannot have landed. An upload the owner published,
//! whose client never received a RESULT, may therefore end only `Unknown`.
//!
//! Both histories run the single-owner world. The client uploads the one-fragment replacement of key 1, the
//! script waits until the owner's PUT report counts one more published upload, and then until the client
//! decided the upload. The judging step writes the attempt as oracle rows: the upload the owner received
//! and wrote, its acknowledged publication, and the outcome the client reported. It passes the rows to
//! `oracle::check` and fails History with the rule the verdict names.
//!
//! The oracle passes `Published` and `Unknown` alike beside the owner's publication, so the judging step
//! then holds the outcome against two counts of the PUT RESULT: the client's count of those it accepted
//! and the link's count of those it carried toward the client. `Published` with either count at zero
//! fails UNBACKED, the rule of `histories/receipts.rs`, and `Unknown` with a RESULT accepted fails
//! UNPUBLISHED.
//!
//! - `so1-put-result-lost`: a link rule drops every PUT RESULT toward the
//!   client, so the client's resends of PREPARE run out, or its deadline passes, with no reply. The kill
//!   counts only with its premises marked: the drop armed, the owner's publication, and a RESULT the link
//!   dropped. No premise names the outcome.
//! - `so1-put-result-delivered`: the same upload over a link that taps its frames and drops none. The
//!   RESULT arrives, the upload ends `Published` and the same rows pass.
//! - `so1-put-result-lost-as-not-started` repeats `so1-put-result-lost` as a control: the rows carry
//!   `NotStarted` as the client's outcome.
//! - `so1-put-result-lost-as-published` repeats `so1-put-result-lost` as a control: the judgment is handed
//!   `Published`, which the rows pass and no RESULT backs.
//! - `so1-put-result-delivered-as-unknown` repeats `so1-put-result-delivered` as a control: the judgment
//!   is handed `Unknown` after the client accepted the RESULT.

use crate::oracle::{KeyId, Script, check};

use super::super::super::adapters::put_outcome;
use super::super::super::frame::Kind;
use super::incidents::captured;
use super::receipts::{TAPPED, tap_only, unbacked};
use super::*;

/// The rule of `histories/receipts.rs`, which a passing verdict leaves to this file's own check: the
/// oracle passes `Published` beside the owner's publication whether or not a RESULT reached the client.
const UNBACKED: &str = "an upload claimed publication without a delivered RESULT";

/// The rule of an upload that accepted a RESULT and ended other than `Published`, which `put_published`
/// raises for an upload on links that lose nothing.
const UNPUBLISHED: &str = "the upload's result was other than published";

const COUNTED: &str = "the owner's publications counted before the upload";
const ARMED: &str = "a RESULT drop armed";
pub(super) const OWNER_PUBLISHED: &str = "the owner published the upload";
pub(super) const LOST: &str = "the link dropped a RESULT toward the client";
const DELIVERED: &str = "no RESULT was dropped";
pub(super) const UNKNOWN: &str = "the upload ended unknown with no RESULT delivered";
const PUBLISHED: &str = "upload published";
/// Marked by a judge whose rows the oracle passed: this family's and the abandon histories' of
/// `incidents/unknowns.rs`. `CHECKS` credits the mark with History for both.
pub(super) const ROWS_PASSED: &str = "the oracle passed the attempt's rows";

/// The oracle's key of the uploaded object, key 1 of the scene.
pub(super) const KEY: KeyId = KeyId(1);

/// Records the uploads the owner had published before this history's upload.
fn count_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.published = world.scene.owner.put_report().published;
    mark(world, COUNTED)
}

/// Counts as `count_published` does, then drops every PUT RESULT frame toward the client.
fn drop_every_result(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    count_published(world, now);
    super::incidents::drop_every_result(world, now)
}

/// Starts the upload and keeps the run going past the client's deadline, the last of the ends that can
/// decide an upload no RESULT reaches.
pub(super) fn begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.wake = Some(now + super::super::WAIT_US + 1);
    put_begin(world, now)
}

/// The owner's PUT report counts an upload published since the history counted them.
pub(super) fn owner_published(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.owner.put_report().published > world.history.published
}

pub(super) fn mark_owner_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, OWNER_PUBLISHED)
}

pub(super) fn result_dropped(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    captured(world, Kind::PutResult, true) > 0
}

pub(super) fn mark_lost(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, LOST)
}

/// Counts as `count_published` does, then taps the link, which records each frame it carries and drops
/// none.
fn tap_every_result(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    count_published(world, now);
    tap_only(world, now)
}

/// The sibling's link carries the tap alone, so it dropped no RESULT.
fn mark_delivered(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, DELIVERED)
}

/// Writes the attempt as oracle rows and judges them. The owner received the upload in full and wrote it;
/// its publication is a row once the owner's PUT report counts it; the client's outcome is the result row.
/// A verdict that violates History fails with the verdict's own rule, whatever the outcome was.
///
/// A passing verdict leaves the outcome to two counts of the PUT RESULT: `received`, the client's count
/// of those it accepted, and the link's count of those it carried toward the client. The client code
/// that decides `Published` maintains the first, so the second is the independent one. `Published`
/// with either count at zero fails `UNBACKED`, as `unbacked` of `histories/receipts.rs` reads it, and
/// with both positive is the sibling's ending. `Unknown` with a RESULT accepted fails `UNPUBLISHED`,
/// and with none accepted and none carried is the scenario's ending. `Unknown` with a RESULT carried
/// and not yet accepted, and a `NotStarted` or `Failed` the oracle passed, advance unmarked.
fn judge_result(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    outcome: UploadOutcome,
    received: u64,
) -> u64 {
    let body = VERSION_B_LEN as u64;
    let mut rows = Script::new();
    let op = rows.upload(KEY, LABEL_B, body, true);
    if owner_published(world, now) {
        rows.owner_publish(op, KEY, LABEL_B);
    }
    rows.put_result(op, KEY, LABEL_B, put_outcome(outcome));
    let verdict = check(&rows.finish());
    if let Some((_, rule)) = verdict.violated() {
        return fail(world, Obligation::History, cataloged(rule));
    }
    if !verdict.satisfies(&[Obligation::History]) {
        world.first.record(Failure::Unsuccessful(
            "the attempt's rows reached no history verdict",
        ));
        return 0;
    }
    mark(world, ROWS_PASSED);
    let crossed = captured(world, Kind::PutResult, false);
    match outcome {
        UploadOutcome::Published if unbacked(Some(outcome), received, crossed) => {
            fail(world, Obligation::History, rule!(UNBACKED))
        }
        UploadOutcome::Published => mark(world, PUBLISHED),
        UploadOutcome::Unknown if received > 0 => {
            fail(world, Obligation::History, rule!(UNPUBLISHED))
        }
        UploadOutcome::Unknown if crossed == 0 => mark(world, UNKNOWN),
        _ => 1,
    }
}

/// The PUT RESULT frames the client's uploads have accepted.
fn accepted(world: &Mixed<'_, '_, '_>) -> u64 {
    world.scene.clients[0].put_results()
}

fn result_judged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let Some(outcome) = world.collect_put(id) else {
        world
            .first
            .record(Failure::Unsuccessful("the judged upload held no outcome"));
        return 0;
    };
    let received = accepted(world);
    judge_result(world, now, outcome, received)
}

/// Collects the decided upload and judges `outcome` in its place, with the client's own count of
/// accepted RESULTs.
fn judged_as(world: &mut Mixed<'_, '_, '_>, now: u64, outcome: UploadOutcome) -> u64 {
    let id = world.history.put.expect("a PUT");
    let _ = world.collect_put(id);
    let received = accepted(world);
    judge_result(world, now, outcome, received)
}

fn lost_as_not_started(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judged_as(world, now, UploadOutcome::NotStarted)
}

/// A control: the upload whose every RESULT the link dropped is judged as `Published`.
fn lost_as_published(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judged_as(world, now, UploadOutcome::Published)
}

/// A control: the upload whose RESULT the client accepted is judged as `Unknown`.
fn delivered_as_unknown(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judged_as(world, now, UploadOutcome::Unknown)
}

const EVERY_RESULT_LOST: [Step; 8] = [
    step("arm-drop", always, drop_every_result),
    step("put-begin", active_put, begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("owner-published", owner_published, mark_owner_published),
    step("result-fate", result_dropped, mark_lost),
    step("put-result", put_decided, result_judged),
    JUDGE,
];

const NO_RESULT_LOST: [Step; 8] = replaced(
    replaced(
        EVERY_RESULT_LOST,
        "arm-drop",
        step("arm-drop", always, tap_every_result),
    ),
    "result-fate",
    step("result-fate", always, mark_delivered),
);

const LOST_AS_NOT_STARTED: [Step; 8] = replaced(
    EVERY_RESULT_LOST,
    "put-result",
    step(
        "put-result-as-not-started",
        put_decided,
        lost_as_not_started,
    ),
);

const LOST_AS_PUBLISHED: [Step; 8] = replaced(
    EVERY_RESULT_LOST,
    "put-result",
    step("put-result-as-published", put_decided, lost_as_published),
);

const DELIVERED_AS_UNKNOWN: [Step; 8] = replaced(
    NO_RESULT_LOST,
    "put-result",
    step("put-result-as-unknown", put_decided, delivered_as_unknown),
);

const UNKNOWN_WITNESSES: &[&str] = &[COUNTED, ARMED, OWNER_PUBLISHED, LOST, ROWS_PASSED, UNKNOWN];

const PUBLISHED_WITNESSES: &[&str] = &[
    COUNTED,
    TAPPED,
    OWNER_PUBLISHED,
    DELIVERED,
    ROWS_PASSED,
    PUBLISHED,
];

/// The marks a kill of the rule needs: the fault armed, the owner's publication, a RESULT lost.
const PREMISE: &[&str] = &[ARMED, OWNER_PUBLISHED, LOST];

/// The sibling's premise: the tap set and the owner's publication.
const SIBLING_PREMISE: &[&str] = &[TAPPED, OWNER_PUBLISHED];

const JUDGED: &[Obligation] = &[Obligation::History];

pub(super) const CHECKS: [(&str, Obligation); 1] = [(ROWS_PASSED, Obligation::History)];

const fn silent_owner(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    expect: Expect,
    premise: &'static [&'static str],
) -> History {
    control(
        getting(
            uploading(history(name, script, witnesses, JUDGED, expect), 1),
            [0, 0],
        ),
        premise,
    )
}

pub(super) const SILENT_OWNERS: [History; 5] = [
    silent_owner(
        "so1-put-result-lost",
        &EVERY_RESULT_LOST,
        UNKNOWN_WITNESSES,
        Expect::Pass,
        PREMISE,
    ),
    silent_owner(
        "so1-put-result-delivered",
        &NO_RESULT_LOST,
        PUBLISHED_WITNESSES,
        Expect::Pass,
        SIBLING_PREMISE,
    ),
    silent_owner(
        "so1-put-result-lost-as-not-started",
        &LOST_AS_NOT_STARTED,
        UNKNOWN_WITNESSES,
        Expect::Violation(
            Obligation::History,
            "an attempt that did not publish published",
        ),
        PREMISE,
    ),
    silent_owner(
        "so1-put-result-lost-as-published",
        &LOST_AS_PUBLISHED,
        UNKNOWN_WITNESSES,
        Expect::Violation(Obligation::History, UNBACKED),
        PREMISE,
    ),
    silent_owner(
        "so1-put-result-delivered-as-unknown",
        &DELIVERED_AS_UNKNOWN,
        PUBLISHED_WITNESSES,
        Expect::Violation(Obligation::History, UNPUBLISHED),
        SIBLING_PREMISE,
    ),
];

#[cfg(test)]
mod tests {
    use super::super::super::{End, LIMITS, mixed_run, sites_for};
    use super::super::named;
    use super::*;

    /// What the judgment is handed in place of the decided upload: an outcome and a count of accepted
    /// RESULTs.
    const HANDED: [(UploadOutcome, u64); 3] = [
        (UploadOutcome::Published, 1),
        (UploadOutcome::Published, 0),
        (UploadOutcome::Unknown, 0),
    ];

    fn handed<const AT: usize>(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        let id = world.history.put.expect("a PUT");
        let _ = world.collect_put(id);
        let (outcome, received) = HANDED[AT];
        judge_result(world, now, outcome, received)
    }

    /// `script` with its judging step handing `judge_result` the pair `HANDED[AT]`.
    const fn judging<const AT: usize>(script: [Step; 8]) -> [Step; 8] {
        replaced(
            script,
            "put-result",
            step("put-result", put_decided, handed::<AT>),
        )
    }

    const COUNTED_OVER_A_DROP: [Step; 8] = judging::<0>(EVERY_RESULT_LOST);
    const UNCOUNTED_OVER_A_TAP: [Step; 8] = judging::<1>(NO_RESULT_LOST);
    const UNKNOWN_OVER_A_TAP: [Step; 8] = judging::<2>(NO_RESULT_LOST);

    /// The end of history `name` under `root` with `script` in place of its own and, when given,
    /// `witnesses` in place of its declared ones.
    fn ended_under(
        name: &str,
        root: u64,
        script: &'static [Step],
        witnesses: Option<&'static [&'static str]>,
    ) -> (End, Option<Failure>) {
        let (profile, mut plan, goal) = named(name, root).expect(name);
        plan.script = script;
        if let Some(witnesses) = witnesses {
            plan.witnesses = witnesses;
        }
        let chooser = profile.recorder(&sites_for(&plan));
        let (ran, first, _) = mixed_run(chooser, &profile, plan, goal, LIMITS, &mut ());
        (ran.report.end, first)
    }

    /// A publication needs both counts. Over the link that drops every RESULT, `Published` handed with
    /// one RESULT counted as accepted fails `UNBACKED` through the link's count alone. Over the link
    /// that carries the RESULT, `Published` handed with none counted fails it through the client's
    /// count alone.
    #[test]
    fn a_publication_one_count_alone_backs_fails_the_rule() {
        let unbacked = || Some(Failure::Violation(Obligation::History, rule!(UNBACKED)));
        for root in [1, 250, 500] {
            assert_eq!(
                ended_under("so1-put-result-lost", root, &COUNTED_OVER_A_DROP, None),
                (End::Done, unbacked()),
                "the link's count at {root}"
            );
            assert_eq!(
                ended_under(
                    "so1-put-result-delivered",
                    root,
                    &UNCOUNTED_OVER_A_TAP,
                    None
                ),
                (End::Done, unbacked()),
                "the client's count at {root}"
            );
        }
    }

    /// `UNKNOWN` states that no RESULT was delivered, which the link's count shows: over the link that
    /// carries the RESULT, `Unknown` handed with none counted as accepted leaves `UNKNOWN` unmarked,
    /// and a run that declares that witness alone ends unsuccessful under it.
    #[test]
    fn an_unknown_upload_whose_result_the_link_carried_leaves_its_witness_unmarked() {
        for root in [1, 250, 500] {
            assert_eq!(
                ended_under(
                    "so1-put-result-delivered",
                    root,
                    &UNKNOWN_OVER_A_TAP,
                    Some(&[UNKNOWN])
                ),
                (End::Done, Some(Failure::Unsuccessful(UNKNOWN))),
                "{root}"
            );
        }
    }
}
