//! A cancelled GET keeps its table slot until the device ends the read it holds.
//!
//! Property, judged by the rule "a cancel released custody before the read's terminal": a GET that
//! its client cancels while the device still holds its read keeps its request, and so its table slot and its
//! peer's share, until the device ends that read. The CANCEL frees its wire slot.
//!
//! Each history runs the single-owner world, whose scene publishes version A under key 1 before the run.
//! Client 1 issues a GET of key 1 and the history holds the GET's device read, so the read's command stays
//! outstanding on the device until the history releases it.
//!
//! - `cr1-get-cancelled-on-a-held-read`: the client cancels the GET. The history records
//!   the peer's active requests and the owner's live requests (active and draining) as the cancel begins,
//!   and waits until the owner ended the cancelled request: the peer holds fewer active requests. While
//!   the device still holds the read's command, `cancel_kept` fails with the rule unless the owner's live
//!   requests number at least those it held when the cancel began. The history then releases the read
//!   and requires the owner's requests to drain.
//! - `cr1-get-uncancelled-on-a-held-read`: the same steps with no cancel. The history
//!   records the same counts at the same point, waits the cancel's bound, and judges the same rule on the
//!   same reading while the device still holds the read's command. It then releases the read, requires the
//!   GET to return version A's exact bytes, and requires the owner's requests to drain.
//!
//! - `cr1-get-uncancelled-released` and `cr1-get-uncancelled-failed-read`: controls over the steps of
//!   `cr1-get-uncancelled-on-a-held-read`. `cr1-get-uncancelled-released` judges the owner's live
//!   requests as none; `cr1-get-uncancelled-failed-read` judges the GET as failed with no byte.
//!
//! Premises, each ending the run unsuccessful under its name when it does not form: the device read is
//! held before the cancel; the owner ended the cancelled request within the cancel's bound (in the sibling,
//! the owner kept the uncancelled request active); the device holds a command at the check.
//!
//! The first history's steps are those of the history `h2-get` of `histories.rs` up to its drain, with the
//! transmit references released before the drain as `h1-get` releases them.

use super::old_rights::{ENDED_SHORT, judge_complete};
use super::pressured_gets::{READS_ARMED, arm_reads};
use super::refused::Slot;
use super::*;

/// The rule each history judges (`narrate/rules.rs`).
const RELEASED_EARLY: &str = "a cancel released custody before the read's terminal";

const UNCANCELLED: &str = "the held read's GET stayed uncancelled";
const STILL_ACTIVE: &str = "the owner kept the uncancelled request active";
const HELD_AT_CHECK: &str = "the device held the uncancelled request's commands at its check";
const KEPT: &str = "the uncancelled request kept custody";
const DRAINED: &str = "the uncancelled request drained after its terminal";

/// The sibling's point of no cancel: records what `cancel_old` records, and sends nothing.
fn no_cancel(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    cancel_began(world, PeerId(1), now);
    mark(world, UNCANCELLED)
}

/// Ready once the bound a cancel has to reach the owner has passed since the point of no cancel.
fn cancel_bound_passed(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.since + CANCEL_BOUND_US
}

/// The sibling's judgment, on the reading `cancel_kept` judges: while the device holds the read's command,
/// the owner's live requests number at least those it held at the point of no cancel, and every transmit
/// reference withheld then is still withheld.
fn uncancelled_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let live = u64::from(world.scene.owner.census().live());
    judge_uncancelled(world, live)
}

/// A control: the owner's live requests are judged as none, the count of an owner that released the
/// request while the device held its read.
fn uncancelled_released(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_uncancelled(world, 0)
}

fn judge_uncancelled(world: &mut Mixed<'_, '_, '_>, live: u64) -> u64 {
    let (peer, active) = world
        .history
        .cancelled
        .expect("the counts recorded at the point of no cancel");
    for (formed, premise) in [
        (
            world.scene.owner.peer_census(peer).active >= active,
            STILL_ACTIVE,
        ),
        (world.scene.control.outstanding() > 0, HELD_AT_CHECK),
    ] {
        if !formed {
            world.first.record(Failure::Unsuccessful(premise));
            return 0;
        }
        mark(world, premise);
    }
    if live < world.history.kept || withheld(world) < world.history.refs {
        return fail(world, Obligation::Custody, rule!(RELEASED_EARLY));
    }
    mark(world, KEPT)
}

fn uncancelled_read(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.read(1);
    let get = world.gets[1].as_ref().expect("the old GET");
    let (outcome, bytes) = (get.outcome, get.bytes.clone());
    judge_complete(world, outcome, &bytes)
}

/// A control: the uncancelled GET is judged as failed with no byte delivered.
fn uncancelled_read_failed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.read(1);
    judge_complete(world, Some(Outcome::Failed(Status::DeviceError)), &[])
}

fn mark_uncancelled_drained(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, DRAINED)
}

const REUSED: &str = "successor reused the slot at a higher generation";
const SUCCESSOR_ADMITTED: &str = "the freed slot admitted the successor beside the held read";
const OLD_END_SILENT: &str = "the old read's end sent nothing and left the successor";
const OLD_END_REACHED: &str = "a cancelled GET's read end sent a frame or changed its successor";

fn successor_on_the_slot(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let issued = successor_get(world, now);
    if issued != 1 || world.history.marks.contains(&REUSED) {
        return issued;
    }
    world.first.record(Failure::Unsuccessful(REUSED));
    0
}

fn successor_slot(world: &Mixed<'_, '_, '_>) -> (RequestId, RequestId, Slot) {
    let id = *world.history.ids.last().expect("the successor");
    let wire = kept_wire(world, 1, id).expect("the successor's first use kept its wire ID");
    let wire = RequestId::from_wire(wire);
    let slot = world
        .scene
        .owner
        .request_slot(PeerId(1), wire.slot())
        .unwrap_or_default();
    (id, wire, slot)
}

fn successor_admitted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let (_, wire, slot) = successor_slot(world);
    let census = world.scene.owner.peer_census(PeerId(1));
    let admitted = slot.active.is_some()
        && slot.watermark == Some(wire.generation())
        && (census.active, census.draining) == (1, 1);
    world.history.peer = slot.active;
    world.history.sent = world.scene.owner.report().sent;
    world.history.since = now;
    premised(world, admitted, SUCCESSOR_ADMITTED)
}

fn release_old_read(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let token = world.history.held.remove(0);
    world.scene.control.release(token);
    mark(world, "old read released")
}

fn old_request_gone(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.owner.peer_census(PeerId(1)).draining == 0
}

/// Through `CANCEL_BOUND_US` after the successor's admission, the old read's end must preserve the owner's sent count and the successor's slot binding and generation. The peer must hold one active request and zero draining requests, and the successor's outcome must remain undecided. A later end leaves the history unsuccessful.
fn old_end_silent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let (id, wire, slot) = successor_slot(world);
    let census = world.scene.owner.peer_census(PeerId(1));
    let silent = slot.active.is_some()
        && slot.active == world.history.peer
        && slot.watermark == Some(wire.generation())
        && (census.active, census.draining) == (1, 0)
        && world.scene.clients[1].outcome(id).is_none()
        && world.scene.owner.report().sent == world.history.sent;
    if now > world.history.since + CANCEL_BOUND_US {
        return premised(world, false, OLD_END_SILENT);
    }
    if !silent {
        return fail(world, Obligation::History, rule!(OLD_END_REACHED));
    }
    mark(world, OLD_END_SILENT)
}

/// When the sent count kept at the successor's admission is positive, this control lowers it by one, so `old_end_silent` reads the owner's unchanged sent count as one frame sent since that admission.
fn old_end_sent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.sent = world.history.sent.saturating_sub(1);
    old_end_silent(world, now)
}

const SUCCESSOR_ON_THE_SLOT: [Step; 13] = [
    step("arm", always, arm_reads),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("cancel", always, cancel_old),
    step("cancel-kept", cancel_received, cancel_kept),
    step("successor-get", active_get, successor_on_the_slot),
    step("successor-admitted", reads_held, successor_admitted),
    step("release-old-read", always, release_old_read),
    step("old-ended", old_request_gone, old_end_silent),
    step("release-successor-read", always, release_reads),
    step("successor-read", successor_decided, successor_get_exact),
    step("drained", drained, mark_drained),
    JUDGE,
];

const SUCCESSOR_JUDGED_AFTER_A_SEND: [Step; 13] = replaced(
    SUCCESSOR_ON_THE_SLOT,
    "old-ended",
    step("old-ended-after-a-send", old_request_gone, old_end_sent),
);

const SUCCESSOR_WITNESSES: &[&str] = &[
    READS_ARMED,
    "old read held",
    "held read cancelled",
    "the owner ended the cancelled request",
    "the device held the cancelled request's commands at its check",
    "cancel kept custody",
    REUSED,
    SUCCESSOR_ADMITTED,
    "old read released",
    OLD_END_SILENT,
    "qualified exact read",
    "the cancelled request drained after its terminal",
];

const SUCCESSOR_JUDGED: &[Obligation] = &[Obligation::Custody, Obligation::History];

const SUCCESSOR_PREMISE: &[&str] = &[
    READS_ARMED,
    "old read held",
    "held read cancelled",
    "the owner ended the cancelled request",
    "the device held the cancelled request's commands at its check",
    "cancel kept custody",
    REUSED,
    SUCCESSOR_ADMITTED,
    "old read released",
];

const CANCELLED: [Step; 9] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("cancel", always, cancel_old),
    step("cancel-kept", cancel_received, cancel_kept),
    step("release-old-read", always, release_reads),
    step("release-nic", always, release_nic),
    step("drained", drained, mark_drained),
    JUDGE,
];

const UNCANCELLED_STEPS: [Step; 10] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("no-cancel", always, no_cancel),
    step("uncancelled-kept", cancel_bound_passed, uncancelled_kept),
    step("release-old-read", always, release_reads),
    step("old-right", old_decided, uncancelled_read),
    step("release-nic", always, release_nic),
    step("drained", drained, mark_uncancelled_drained),
    JUDGE,
];

const UNCANCELLED_RELEASED: [Step; 10] = replaced(
    UNCANCELLED_STEPS,
    "uncancelled-kept",
    step(
        "uncancelled-released",
        cancel_bound_passed,
        uncancelled_released,
    ),
);

const UNCANCELLED_FAILED_READ: [Step; 10] = replaced(
    UNCANCELLED_STEPS,
    "old-right",
    step("old-right-failed", old_decided, uncancelled_read_failed),
);

const CANCELLED_WITNESSES: &[&str] = &[
    "old read held",
    "held read cancelled",
    "the owner ended the cancelled request",
    "the device held the cancelled request's commands at its check",
    "cancel kept custody",
    "the cancelled request drained after its terminal",
];

const UNCANCELLED_WITNESSES: &[&str] = &[
    "old read held",
    UNCANCELLED,
    STILL_ACTIVE,
    HELD_AT_CHECK,
    KEPT,
    "old right returned its version",
    DRAINED,
];

const CANCELLED_JUDGED: &[Obligation] = &[Obligation::Custody, Obligation::Resources];

const UNCANCELLED_JUDGED: &[Obligation] = &[Obligation::Custody, Obligation::Bytes];

pub(super) const CHECKS: [(&str, Obligation); 1] = [(KEPT, Obligation::Custody)];

const KEPT_PREMISE: &[&str] = &["old read held", UNCANCELLED, STILL_ACTIVE, HELD_AT_CHECK];

const READ_PREMISE: &[&str] = &["old read held", UNCANCELLED, KEPT, "old read released"];

pub(super) const CANCELLED_READS: [History; 6] = [
    history(
        "cr1-get-cancelled-on-a-held-read",
        &CANCELLED,
        CANCELLED_WITNESSES,
        CANCELLED_JUDGED,
        Expect::Pass,
    ),
    history(
        "cr1-get-on-the-slot-of-a-cancelled-get",
        &SUCCESSOR_ON_THE_SLOT,
        SUCCESSOR_WITNESSES,
        SUCCESSOR_JUDGED,
        Expect::Pass,
    ),
    control(
        history(
            "cr1-get-on-the-slot-of-a-cancelled-get-judged-after-a-send",
            &SUCCESSOR_JUDGED_AFTER_A_SEND,
            SUCCESSOR_WITNESSES,
            SUCCESSOR_JUDGED,
            Expect::Violation(Obligation::History, OLD_END_REACHED),
        ),
        SUCCESSOR_PREMISE,
    ),
    history(
        "cr1-get-uncancelled-on-a-held-read",
        &UNCANCELLED_STEPS,
        UNCANCELLED_WITNESSES,
        UNCANCELLED_JUDGED,
        Expect::Pass,
    ),
    control(
        history(
            "cr1-get-uncancelled-released",
            &UNCANCELLED_RELEASED,
            UNCANCELLED_WITNESSES,
            UNCANCELLED_JUDGED,
            Expect::Violation(Obligation::Custody, RELEASED_EARLY),
        ),
        KEPT_PREMISE,
    ),
    control(
        history(
            "cr1-get-uncancelled-failed-read",
            &UNCANCELLED_FAILED_READ,
            UNCANCELLED_WITNESSES,
            UNCANCELLED_JUDGED,
            Expect::Violation(Obligation::Bytes, ENDED_SHORT),
        ),
        READ_PREMISE,
    ),
];
