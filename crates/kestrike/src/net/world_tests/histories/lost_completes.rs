//! A GET whose final ACK was lost on the link still ends with the object.
//!
//! Property: a GET whose final frame was lost on the link still ends with the object. The rule this
//! file judges is "a GET after a lost final frame ended without the object", which `long_exact` of
//! `histories/incidents.rs` raises; `narrate/rules.rs` holds its text.
//!
//! Both histories run the single-owner world. The owner publishes a three-fragment object under key 1, the
//! history arms the link between the owner and the reading client, and the client issues a GET of the key.
//!
//! - `lc1-get-complete-dropped`: the link drops the first final ACK toward the owner and passes
//!   every later frame. `LOST` requires exactly one captured drop of a final ACK toward the owner,
//!   regardless of the GET outcome. When `LOST` holds, the GET must end in `Complete`.
//!   A `Complete` GET must return the object's exact bytes.
//! - `lc1-get-complete-carried`: the same steps with a link that only observes. Its
//!   premise is that the link carried a final ACK toward the owner and dropped none; the GET is judged the
//!   same way.
//!
//! The steps that arm the drop and judge the read are those of `i3-get-complete` in
//! `histories/incidents.rs`. These histories add the link's capture of the final ACK as a premise.

use super::super::super::frame::Kind;
use super::incidents::{OWNER_SIDE, drop_final_ack, fragments, long_exact, set_rules};
use super::*;

const ARMED: &str = "the final ACK drop armed";
const OBSERVED: &str = "the link observed without a rule";
const LOST: &str = "the final ACK was lost";
const CARRIED: &str = "the final ACK was carried";
/// The mark `histories.rs` lists as a check of `Obligation::Bytes`.
const EXACT: &str = "the GET after the loss ended exactly";

fn final_acks(world: &Mixed<'_, '_, '_>, dropped: bool) -> usize {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| {
            capture.kind == Some(Kind::Ack)
                && capture.toward == OWNER_SIDE
                && capture.index == Some(fragments())
                && capture.decision.drop.is_some() == dropped
        })
        .count()
}

/// The sibling: the link captures every frame and changes none.
fn observe(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    set_rules(world, Vec::new());
    mark(world, OBSERVED)
}

/// If the link has captured zero final ACKs when `now > world.history.since + BOUND_US`, the history reports the active `LOST` or `CARRIED` premise as failed.
fn on_link_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    final_acks(world, true) + final_acks(world, false) > 0 || now > world.history.since + BOUND_US
}

/// The link's capture establishes `LOST` independently of subsequent owner behavior.
fn final_ack_lost(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let lost = final_acks(world, true) == 1;
    premised(world, lost, LOST)
}

fn final_ack_carried(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let carried = final_acks(world, true) == 0 && final_acks(world, false) > 0;
    premised(world, carried, CARRIED)
}

const LOSSY: [Step; 8] = [
    step("fill-long", always, fill_long),
    step("publish-long", fill_written, publish_fill),
    step("release-lease", always, release_reads),
    step("arm-link", always, drop_final_ack),
    step("get", active_put, fresh_get),
    step("complete-on-link", on_link_or_late, final_ack_lost),
    step("read", fresh_decided, long_exact),
    JUDGE,
];

const CLEAR: [Step; 8] = replaced(
    replaced(LOSSY, "arm-link", step("arm-link", always, observe)),
    "complete-on-link",
    step("complete-on-link", on_link_or_late, final_ack_carried),
);

const LOSSY_WITNESSES: &[&str] = &[ARMED, LOST, EXACT];

const CLEAR_WITNESSES: &[&str] = &[OBSERVED, CARRIED, EXACT];

const JUDGED: &[Obligation] = &[Obligation::Bytes];

pub(super) const LOST_COMPLETES: [History; 2] = [
    control(
        history(
            "lc1-get-complete-dropped",
            &LOSSY,
            LOSSY_WITNESSES,
            JUDGED,
            Expect::Pass,
        ),
        &[LOST],
    ),
    control(
        history(
            "lc1-get-complete-carried",
            &CLEAR,
            CLEAR_WITNESSES,
            JUDGED,
            Expect::Pass,
        ),
        &[CARRIED],
    ),
];
