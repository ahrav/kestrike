//! No PUT ACK grants past the fragments the link carried plus the owner's window, whatever copies of
//! held fragments reach the owner.
//!
//! Property: a PUT ACK's cumulative grant lies at most the owner's window above its receipt base, capped
//! at the fragment count. `put_grant` of `frame.rs` states the wire form, the owner computes its grant
//! as the receipt base plus the window less the fragments it holds (`acknowledge` of `put.rs`), and the
//! boundary profile's six-fragment upload asserts the bound with no duplicate. The rule this file
//! judges is "a duplicate fragment created credit", through the bound `credit_exceeded` of
//! `histories/incidents.rs` holds.
//!
//! The upload has six fragments and the owner's window is four, so while the second fragment is lost
//! the grant's bound, the carried prefix plus the window, lies below the fragment count. The object of
//! the `i3-put-duplicate` histories has three fragments, so its grant bound is its fragment count and
//! those histories judge the receipt base alone.
//!
//! - `wg1-put-grant-resent`: the link drops the first three sends of the second fragment and
//!   duplicates every PUT DATA, and the client's retry sends held fragments again while the receipt
//!   has its hole.
//! - `wg1-put-grant-filled`: the same steps with that fragment lost once, so the mask's resend fills
//!   the hole.
//! - `wg1-put-grant-counted`: the control. Its grant step judges the grants of an owner that opens its
//!   window past every carried copy.
//!
//! The steps that arm the fault and mark the publication are those of `i3-put-duplicate-resent` in
//! `histories/incidents.rs`. The client's four source slots hold one window, so the script supplies
//! the first window, and the last two fragments once the receipt base passed the lost one.

use super::incidents::{
    Acked, I3_CREDIT, I3_FILLED_WITNESSES, I3_RESENT_WITNESSES, MANY_FRAGMENTS_LEN, RESENT,
    acks_of, begin_fragmented, credit_exceeded, duplicate_fragments, duplicate_past_retry,
    many_fragments, many_prepare, mark_published, mark_resent, receipt_base, supply_below,
};
use super::*;

/// The owner's PUT window in fragments.
const WINDOW: u32 = super::super::OWNER.caps.window;

/// The fragments of the upload, `many_fragments` of `histories/incidents.rs`:
/// six, two more than the owner's PUT window.
fn wide_fragments() -> u32 {
    (MANY_FRAGMENTS_LEN as u32).div_ceil(FRAGMENT_LEN)
}

fn wide_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    begin_fragmented(world, many_fragments(), now)
}

/// Supplies the fragments the owner's first grant covers, one window.
fn wide_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    supply_below(world, &many_fragments(), WINDOW)
}

/// The receipt base passed the lost fragment, so the client's source
/// slots take the fragments past the first window, or the client decided
/// the upload.
fn rest_due(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    receipt_base(world) >= 2 || put_decided(world, now)
}

/// Supplies the fragments past the first window. A decided upload takes
/// none, and the result step judges its outcome.
fn wide_supply_rest(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if put_decided(world, now) {
        return 1;
    }
    supply_below(world, &many_fragments(), wide_fragments())
}

fn wide_acks(world: &Mixed<'_, '_, '_>) -> Vec<Acked> {
    acks_of(world, wide_fragments())
}

/// An ACK that breaks the credit bound is on the link, or the client holds
/// the receipt of every fragment of the upload or decided it.
fn grant_due(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    credit_exceeded(&wide_acks(world), |ack| ack.base)
        || receipt_base(world) >= wide_fragments()
        || put_decided(world, now)
}

/// Judges `acks` by the credit bound. The witness needs an ACK whose grant
/// the window bounds below the fragment count, sent after the link carried
/// more copies than its prefix: at such an ACK an owner that opens its
/// window past every carried copy grants above the bound. A grant one
/// fragment above the owner's own stays within the bound while the owner
/// holds fragments past the hole, so one raised grant alone can pass.
fn judge_windowed(world: &mut Mixed<'_, '_, '_>, acks: &[Acked]) -> u64 {
    mark_resent(world, wide_fragments());
    if credit_exceeded(acks, |ack| ack.base) {
        return fail(
            world,
            Obligation::Resources,
            rule!("a duplicate fragment created credit"),
        );
    }
    let window = WINDOW;
    let bounded = acks
        .iter()
        .any(|ack| ack.prefix + window < ack.count && ack.copies > ack.prefix);
    if !bounded {
        return 1;
    }
    mark(world, "duplicates granted no extra credit")
}

fn grant_windowed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let acks = wide_acks(world);
    judge_windowed(world, &acks)
}

/// A control: the grants of an owner that opens its window past every
/// carried copy, as if each were a new fragment.
fn grant_counted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let window = WINDOW;
    let acks: Vec<Acked> = wide_acks(world)
        .into_iter()
        .map(|ack| Acked {
            grant: (ack.copies + window).min(ack.count),
            ..ack
        })
        .collect();
    judge_windowed(world, &acks)
}

/// Marks a published upload and judges no ACK. The grant step ran once the
/// client held the receipt of every fragment or decided the upload, and
/// an upload publishes only after the link carried every fragment, so the
/// bound of each later ACK is the fragment count, which the frame parser
/// holds every base and grant to.
fn wide_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark_published(world, many_fragments())
}

const GRANT_RESENT: [Step; 8] = [
    step("arm-duplicate", always, duplicate_past_retry),
    step("put-begin", active_put, wide_begin),
    step("put-prepare", always, many_prepare),
    step("put-supply", always, wide_supply),
    step("put-supply-rest", rest_due, wide_supply_rest),
    step("grant", grant_due, grant_windowed),
    step("put-result", put_decided, wide_published),
    JUDGE,
];

/// The same steps with the middle fragment lost once, so the mask's resend
/// fills the hole.
const GRANT_FILLED: [Step; 8] = replaced(
    GRANT_RESENT,
    "arm-duplicate",
    step("arm-duplicate", always, duplicate_fragments),
);

/// A control: `wg1-put-grant-resent` whose grant step judges grants opened
/// past every carried copy.
const GRANT_COUNTED: [Step; 8] = replaced(
    GRANT_RESENT,
    "grant",
    step("grant-counted", grant_due, grant_counted),
);

/// The marks a kill of the rule needs: the duplicates armed and a held fragment sent again before the
/// lost one.
const PREMISE: &[&str] = &["every fragment duplicated", RESENT];

pub(super) const WINDOW_GRANTS: [History; 3] = [
    sourcing(
        getting(
            uploading(
                history(
                    "wg1-put-grant-resent",
                    &GRANT_RESENT,
                    I3_RESENT_WITNESSES,
                    I3_CREDIT,
                    Expect::Pass,
                ),
                1,
            ),
            [0, 0],
        ),
        MANY_FRAGMENTS_LEN as u32,
    ),
    sourcing(
        getting(
            uploading(
                history(
                    "wg1-put-grant-filled",
                    &GRANT_FILLED,
                    I3_FILLED_WITNESSES,
                    I3_CREDIT,
                    Expect::Pass,
                ),
                1,
            ),
            [0, 0],
        ),
        MANY_FRAGMENTS_LEN as u32,
    ),
    control(
        sourcing(
            getting(
                uploading(
                    history(
                        "wg1-put-grant-counted",
                        &GRANT_COUNTED,
                        I3_RESENT_WITNESSES,
                        I3_CREDIT,
                        Expect::Violation(
                            Obligation::Resources,
                            "a duplicate fragment created credit",
                        ),
                    ),
                    1,
                ),
                [0, 0],
            ),
            MANY_FRAGMENTS_LEN as u32,
        ),
        PREMISE,
    ),
];

#[cfg(test)]
mod tests {
    use super::super::tests::ends_as_declared_at;
    use super::WINDOW_GRANTS;

    /// Each history of the family ends as it declares and replays to an
    /// equal digest under roots 1, 250 and 500, beside the pinned roots of
    /// the sibling families' test. Under root 250 the owner compares two
    /// resent copies of held fragments before the hole fills, so an owner
    /// that raises its grant by one for each such copy grants six over a
    /// prefix of one there and fails `wg1-put-grant-resent`. Under roots 1
    /// and 500 it compares one, and the grant of five stays within the
    /// bound.
    #[test]
    fn every_window_grant_history_ends_as_declared_under_roots_1_250_and_500() {
        for history in &WINDOW_GRANTS {
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }
}
