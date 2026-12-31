//! A GET that ends `Complete` after the link lost its middle DATA fragment once holds the object's
//! exact bytes.
//!
//! Property: a GET that ends `Complete` returns the bytes of the object its key's label names. The rule is
//! COMPLETE_MISREAD of `narrate/rules.rs`, which the world's read check (`misread` of `net/world_tests.rs`)
//! raises under `Obligation::Bytes` and the SS2 controls of `histories/saturated_shares.rs` declare. The
//! histories here raise it through that check alone: the step `read` hands the decided GET's outcome and
//! bytes to `handout_misread` of `histories.rs` before any check of its own.
//!
//! The read check passes a complete read of any content registered for the key, and key 1 holds two: the
//! resident object and the replacement these histories publish. A complete read of the resident's bytes
//! after the publication therefore fails the step's own check, "a qualified GET missed the visible
//! version's exact bytes" under `Obligation::History`, the check `judge_exact` of `histories.rs` makes
//! behind the same read check.
//!
//! The histories run the single-owner world. The owner publishes a three-fragment object under key 1, the
//! history arms the link between the owner and the reading client, and the client issues one GET of the
//! key and reads it to its decision.
//!
//! - `mf1-get-middle-data-dropped`: the link drops the first copy of DATA fragment 1 toward the client and
//!   passes every later frame, so fragment 2 can reach the client while fragment 1 is missing. The capture
//!   of the dropped copy is the premise: a run in which the link dropped none ends unsuccessful under LOST,
//!   whatever the GET did.
//! - `mf1-get-middle-data-carried`: the same steps with a link that only observes. Its premise, read after
//!   the decision, is that the link carried fragment 1 toward the client and dropped no copy of it.
//!
//! A GET that ends another way than `Complete` is no judgment of either rule: once the read check passed
//! it, the run ends unsuccessful under COMPLETED.
//!
//! - In the `mf1-get-middle-data-dropped-read-altered` control, the first history's step `read` changes
//!   the first byte of the bytes the GET returned before the world's read check, and the run fails through
//!   COMPLETE_MISREAD under `Obligation::Bytes`.
//! - In the `mf1-get-middle-data-dropped-read-as-resident` control, the first history's step `read` hands
//!   its checks the resident's bytes in place of the bytes the GET returned. The world's read check passes
//!   them, and the run fails through the step's own check under `Obligation::History`.

use super::super::super::frame::Kind;
use super::super::super::rules::{Effect, Rule, Selector};
use super::super::narrate::rules::COMPLETE_MISREAD;
use super::incidents::{CLIENT, set_rules};
use super::*;

/// The rule of the step's own check, behind the world's read check.
const INEXACT: &str = "a qualified GET missed the visible version's exact bytes";

const ARMED: &str = "the middle DATA drop armed";
const OBSERVED: &str = "the middle DATA observed without a rule";
const LOST: &str = "the middle DATA was lost once";
const CARRIED: &str = "the middle DATA was carried";
const COMPLETED: &str = "the GET ended Complete";
const EXACT: &str = "the complete read held the object's exact bytes";

/// The fragment of the object's three whose first copy the link drops.
const MIDDLE: u32 = 1;

/// The copies of the middle DATA fragment the link saw on their way to the client and dropped, or carried
/// when `dropped` is unset.
fn middles(world: &Mixed<'_, '_, '_>, dropped: bool) -> usize {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| {
            capture.kind == Some(Kind::Data)
                && capture.toward == CLIENT
                && capture.index == Some(MIDDLE)
                && capture.decision.drop.is_some() == dropped
        })
        .count()
}

/// The fault: the link drops the first copy of the middle DATA fragment toward the client and carries
/// every later copy.
fn drop_middle_once(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let selector = Selector::All(vec![
        Selector::Kind(Kind::Data),
        Selector::Toward(CLIENT),
        Selector::Fragments {
            first: MIDDLE,
            last: MIDDLE,
        },
    ]);
    set_rules(world, vec![Rule::new(selector, Effect::Drop).window(0, 1)]);
    mark(world, ARMED)
}

/// The sibling: the link captures every frame and changes none.
fn observe(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    set_rules(world, Vec::new());
    mark(world, OBSERVED)
}

/// Ready once the link dropped a copy of the middle fragment, or once the GET ended with none dropped.
fn lost_or_decided(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    middles(world, true) > 0 || fresh_decided(world, now)
}

/// The premise of the fault: the link dropped exactly the one copy its rule names. It reads the link's
/// captures alone, which hold the drop whatever the owner does afterwards.
fn middle_lost(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let lost = middles(world, true) == 1;
    premised(world, lost, LOST)
}

/// The sibling's premise, read after the decision: the link carried the middle fragment toward the client
/// and dropped no copy of it.
fn middle_carried(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let carried = middles(world, true) == 0 && middles(world, false) > 0;
    premised(world, carried, CARRIED)
}

/// Judges the decided GET on its outcome and on its bytes as `read` leaves them: the world's read check
/// first, whose failure is the run's; then the premise that the GET ended `Complete`; then the step's own
/// check that the bytes are the published object's.
fn judge_read(world: &mut Mixed<'_, '_, '_>, read: impl Fn(&mut Vec<u8>)) -> u64 {
    let (outcome, mut bytes) = fresh_result(world);
    let Some(outcome) = outcome else {
        return premised(world, false, COMPLETED);
    };
    read(&mut bytes);
    if handout_misread(world, outcome, &bytes) {
        return 0;
    }
    if premised(world, outcome == Outcome::Complete, COMPLETED) == 0 {
        return 0;
    }
    if bytes != long_b() {
        return fail(world, Obligation::History, rule!(INEXACT));
    }
    mark(world, EXACT)
}

fn read_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_read(world, |_| {})
}

/// A control: the first byte the GET returned is changed before the world's read check, so the bytes are
/// no registered content of the key.
fn read_altered(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_read(world, |bytes| {
        if let Some(first) = bytes.first_mut() {
            *first ^= 1;
        }
    })
}

/// A control: the checks are handed the resident's bytes, a registered content of the key that the
/// publication replaced, in place of the bytes the GET returned.
fn read_as_resident(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_read(world, |bytes| *bytes = version_a())
}

const DROPPED: [Step; 8] = [
    step("fill-long", always, fill_long),
    step("publish-long", fill_written, publish_fill),
    step("release-lease", always, release_reads),
    step("arm-link", always, drop_middle_once),
    step("get", active_put, fresh_get),
    step("middle-on-link", lost_or_decided, middle_lost),
    step("read", fresh_decided, read_exact),
    JUDGE,
];

/// The sibling reads the link after the decision, when the owner has sent every fragment.
const CLEAR: [Step; 8] = [
    step("fill-long", always, fill_long),
    step("publish-long", fill_written, publish_fill),
    step("release-lease", always, release_reads),
    step("arm-link", always, observe),
    step("get", active_put, fresh_get),
    step("read", fresh_decided, read_exact),
    step("middle-on-link", always, middle_carried),
    JUDGE,
];

const DROPPED_READ_ALTERED: [Step; 8] = replaced(
    DROPPED,
    "read",
    step("read-altered", fresh_decided, read_altered),
);

const DROPPED_READ_AS_RESIDENT: [Step; 8] = replaced(
    DROPPED,
    "read",
    step("read-as-resident", fresh_decided, read_as_resident),
);

const DROPPED_WITNESSES: &[&str] = &["replacement published", ARMED, LOST, COMPLETED, EXACT];

const CLEAR_WITNESSES: &[&str] = &["replacement published", OBSERVED, COMPLETED, EXACT, CARRIED];

/// The read check's obligation and the obligation of the step's own check.
const JUDGED: &[Obligation] = &[Obligation::Bytes, Obligation::History];

/// The obligations the last mark of the step `read` judges: the step records it only after the world's
/// read check and its own check passed a complete read.
pub(super) const CHECKS: [(&str, Obligation); 2] =
    [(EXACT, Obligation::Bytes), (EXACT, Obligation::History)];

pub(super) const MIDDLE_FRAGMENTS: [History; 4] = [
    history(
        "mf1-get-middle-data-dropped",
        &DROPPED,
        DROPPED_WITNESSES,
        JUDGED,
        Expect::Pass,
    ),
    history(
        "mf1-get-middle-data-carried",
        &CLEAR,
        CLEAR_WITNESSES,
        JUDGED,
        Expect::Pass,
    ),
    control(
        history(
            "mf1-get-middle-data-dropped-read-altered",
            &DROPPED_READ_ALTERED,
            DROPPED_WITNESSES,
            JUDGED,
            Expect::Violation(Obligation::Bytes, COMPLETE_MISREAD),
        ),
        &[LOST],
    ),
    control(
        history(
            "mf1-get-middle-data-dropped-read-as-resident",
            &DROPPED_READ_AS_RESIDENT,
            DROPPED_WITNESSES,
            JUDGED,
            Expect::Violation(Obligation::History, INEXACT),
        ),
        &[LOST],
    ),
];

#[cfg(test)]
mod tests {
    use super::super::tests::{ROOTS, ends_as_declared_at, first_failure};
    use super::MIDDLE_FRAGMENTS;

    /// Each history of the family ends as it declares under the sibling families' pinned roots, a control
    /// in its named rule, and its bundle replays equal.
    #[test]
    fn the_middle_fragment_family_ends_as_declared_under_pinned_roots() {
        for history in &MIDDLE_FRAGMENTS {
            for root in ROOTS {
                assert_eq!(
                    first_failure(history.name, root),
                    history.expect.failure(),
                    "{} at {root}",
                    history.name
                );
                ends_as_declared_at(history, root);
            }
        }
    }
}
