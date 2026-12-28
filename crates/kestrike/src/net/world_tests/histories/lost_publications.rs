//! Lost-publication histories: a fill that is ready when its volume is lost publishes nothing.
//!
//! Property: publication requires a volume that is not lost. `WritableFill::publish` refuses a lost volume
//! with `FillPublishError::Lost`, for a ready record as for an unready one, and leaves the index unchanged:
//! the module documentation of `storage/publication.rs` states it, and the check ahead of the authority
//! check enforces it. The `OPublish` action of `tla/Lifecycle.tla` is enabled only while the owner is not
//! lost. A write that ended in success leaves its fill ready whether the loss came before or after that
//! terminal, so readiness does not show that the device still holds the record. Rule text: "a ready fill
//! was published on a lost volume" (narrate/rules.rs).
//!
//! The four histories run the single-owner world. A local fill of key 1 takes its whole object, and the
//! next step waits for its write: the fill is ready. A second local fill, of key 2, then hands the owner
//! its object, and the owner is asked to publish the ready fill.
//!
//! - `lp1-ready-fill-on-a-lost-volume`: the driver unwinds the second fill's write submit, which loses the
//!   volume. A publication of the ready fill breaks the rule; the owner's refusal is the judged mark.
//! - `lp1-ready-fill-on-a-live-volume`: the sibling. The second fill's write submits, the volume lives, the
//!   ready fill publishes, and a GET of key 1 reads the published object exactly.
//! - `lp1-ready-fill-judged-as-published`: a control. The first history's steps, whose judgment is handed a
//!   publication in place of the owner's answer, and fails it through the rule.
//! - `lp1-ready-fill-on-a-live-volume-judged-as-lost`: a falsifier. The sibling's steps with the first
//!   history's judging step: the volume lives, so the loss premise does not form and the run ends
//!   unsuccessful under it, with the owner's publication unjudged.
//!
//! Premises of the first history and the control: the second fill's submit unwound with its one write
//! right counted (`incidents::i6_receive`), and the volume reads lost after the owner's answer. One that
//! does not form ends the run unsuccessful under its name. A history that reaches its end aborts the
//! second fill before it, through the step and the rule of the unwound-submit incident.

use super::*;

/// The rule the family judges.
const PUBLISHED_LOST: &str = "a ready fill was published on a lost volume";

/// The premise of the judgment: the owner's volume reads lost.
const LOST: &str = "the volume was lost under the ready fill";

/// The judged mark: the owner published nothing for the ready fill.
const REFUSED: &str = "the lost volume published no ready fill";

/// The marks the unwound-submit incident's receive and abort steps leave.
const UNWOUND: &str = "the first write's submit unwound";
const SUBMITTED: &str = "the first write submitted";
const ABORTED: &str = "the fill aborted and returned";

/// The obligation the family's judged mark activates.
pub(super) const CHECKS: [(&str, Obligation); 1] = [(REFUSED, Obligation::History)];

/// Hands the owner the second fill's object while the ready fill stays the history's kept fill; the second
/// fill is kept apart for its abort. `unwinds` arms the driver to unwind the write's submit.
fn second_receive(world: &mut Mixed<'_, '_, '_>, unwinds: bool) -> u64 {
    let ready = world.history.fill.take();
    let received = incidents::i6_receive(world, unwinds);
    let second = world.history.fill.take();
    world.history.reserved.extend(second);
    world.history.fill = ready;
    received
}

fn second_unwound(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    second_receive(world, true)
}

fn second_submitted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    second_receive(world, false)
}

/// Asks the owner to publish the ready fill with an expiry a minute ahead, and returns whether it
/// published. The loss is read once, after the owner's answer. On the lost volume the read's place changes
/// nothing the publication meets: the unwound submit withdrew the storage's readiness attempt as it
/// unwound, a withdrawal by `Volume::is_lost` leaves a withheld attempt as it is, and a publication does
/// not read the readiness word. A volume that does not read lost ends the run unsuccessful, and the result
/// is `None`.
fn answered_on_lost(world: &mut Mixed<'_, '_, '_>, now: u64) -> Option<bool> {
    let fill = world.history.fill.take().expect("the ready fill");
    let published = world.scene.owner.publish_fill(
        fill,
        ticks(now + 60 * super::super::SECOND_US),
        2,
        &mut budget(),
    );
    world.owner_due = now;
    let lost = world.scene.owner.lost();
    let answer = published.is_ok();
    world.history.lease = published.ok();
    (premised(world, lost, LOST) != 0).then_some(answer)
}

/// The owner's answer for the ready fill on its lost volume is judged.
fn publish_on_lost(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match answered_on_lost(world, now) {
        Some(published) => judge_lost(world, published),
        None => 0,
    }
}

/// A control: the judgment is handed a publication, as an owner that publishes on its lost volume
/// answers, whatever the owner answered.
fn publish_judged_published(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match answered_on_lost(world, now) {
        Some(_) => judge_lost(world, true),
        None => 0,
    }
}

/// A lost volume publishes no fill: a publication breaks the rule.
fn judge_lost(world: &mut Mixed<'_, '_, '_>, published: bool) -> u64 {
    if published {
        return fail(world, Obligation::History, rule!(PUBLISHED_LOST));
    }
    mark(world, REFUSED)
}

/// Aborts the second fill, which the receive step kept apart.
fn abort_second(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.fill = world.history.reserved.pop();
    incidents::i6_abort(world, now)
}

/// The ready fill of key 1, the second fill's unwound submit, and the owner's answer for the ready fill.
const ON_LOST: [Step; 5] = [
    step("fill-ready", always, fill_b),
    step("second-unwound", fill_written, second_unwound),
    step("publish-on-lost", fill_written, publish_on_lost),
    step("abort-second", always, abort_second),
    JUDGE,
];

const JUDGED_PUBLISHED: [Step; 5] = replaced(
    ON_LOST,
    "publish-on-lost",
    step(
        "publish-judged-published",
        fill_written,
        publish_judged_published,
    ),
);

/// The same fills with the second fill's write submitted: the ready fill publishes and reads back.
const ON_LIVE: [Step; 8] = [
    step("fill-ready", always, fill_b),
    step("second-submitted", fill_written, second_submitted),
    step("publish", fill_written, publish_fill),
    step("abort-second", always, abort_second),
    step("release-lease", always, release_reads),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

/// The sibling's fills under the lost-volume judgment: its premise reads a volume that lives.
const ON_LIVE_JUDGED_AS_LOST: [Step; 8] = replaced(
    ON_LIVE,
    "publish",
    step("publish-on-lost", fill_written, publish_on_lost),
);

const ON_LOST_WITNESSES: &[&str] = &["replacement filled", UNWOUND, LOST, REFUSED, ABORTED];

const ON_LIVE_WITNESSES: &[&str] = &[
    "replacement filled",
    SUBMITTED,
    "replacement published",
    ABORTED,
    "qualified exact read",
];

/// The marks the judging step holds before it judges the owner's answer.
const ON_LOST_PREMISE: &[&str] = &[UNWOUND, LOST];

const JUDGED: &[Obligation] = &[Obligation::History, Obligation::Contain];

pub(super) const LOST_PUBLICATIONS: [History; 4] = [
    getting(
        control(
            history(
                "lp1-ready-fill-on-a-lost-volume",
                &ON_LOST,
                ON_LOST_WITNESSES,
                JUDGED,
                Expect::Pass,
            ),
            ON_LOST_PREMISE,
        ),
        [0, 0],
    ),
    getting(
        history(
            "lp1-ready-fill-on-a-live-volume",
            &ON_LIVE,
            ON_LIVE_WITNESSES,
            JUDGED,
            Expect::Pass,
        ),
        [0, 0],
    ),
    getting(
        control(
            history(
                "lp1-ready-fill-judged-as-published",
                &JUDGED_PUBLISHED,
                ON_LOST_WITNESSES,
                JUDGED,
                Expect::Violation(Obligation::History, PUBLISHED_LOST),
            ),
            ON_LOST_PREMISE,
        ),
        [0, 0],
    ),
    getting(
        history(
            "lp1-ready-fill-on-a-live-volume-judged-as-lost",
            &ON_LIVE_JUDGED_AS_LOST,
            ON_LOST_WITNESSES,
            JUDGED,
            Expect::Unsuccessful(LOST),
        ),
        [0, 0],
    ),
];
