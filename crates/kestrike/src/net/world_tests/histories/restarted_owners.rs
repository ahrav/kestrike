//! Restarted-owner histories: a CANCEL queued under a session whose owner restarted is not sent under the
//! restarted owner's session.
//!
//! Property: obligation record `a-frame-of-an-ended-session-goes-unsent`: "a CANCEL queued under an ended
//! session and still queued at the poll whose READY activates a restarted owner's new session goes unsent,
//! and the activating poll, when its send budget reaches the CANCEL, counts it as one more dropped frame,
//! under a new session at the lost session's epoch as well as at another epoch". An owner issues epochs
//! from 1 in each boot, so a restarted owner numbers a client's first session as the dead owner did, and
//! only the session's identity tells the two apart. Rule text: "a lost session's CANCEL was sent under its
//! successor" (narrate/rules.rs).
//!
//! The histories run the single-owner world with one relaunch under a living client
//! (`Mixed::relaunch_under_client`). The owner closes. Client 0 then admits a GET of key 1 under the
//! session it holds and sends it; the closed owner takes nothing, so the GET stays undecided. The owner
//! restarts under the client, which is told nothing. One step then runs as one caller's loop: the client
//! opens a session, its polls and the owner's turns carry the handshake until the restarted owner's READY
//! waits at the client, and the client cancels the GET and polls. That poll activates the new session with
//! the CANCEL queued. A CANCEL toward the owner from that poll on breaks the rule. After it, a GET of key 1
//! under the new session is answered Missing, the cold relaunch's answer, so the kept client and the
//! restarted owner hold one working session.
//!
//! - `ro1-cancel-across-an-owner-restart`: the lost session and its successor carry one epoch number.
//! - `ro1-cancel-across-a-renumbered-restart`: the sibling. The client opens a second session with the
//!   first owner before it closes, so the lost session's epoch number is not the successor's, and the
//!   epoch alone already tells the CANCEL's session from the active one.
//! - `ro1-cancel-across-an-owner-restart-judged-as-sent`: a control. The first history's steps, whose
//!   judgment is handed a sent CANCEL, and fails it through the rule.
//! - `ro1-cancel-ahead-of-the-handshake`: a falsifier. The client cancels and polls with no session opened
//!   toward the restarted owner, so the CANCEL leaves under the session the client still holds, which is
//!   lawful. The poll activates nothing and the run ends unsuccessful under that premise, which keeps the
//!   judgment from reading that CANCEL as the rule's violation.
//! - `ro1-cancel-across-a-renumbered-restart-judged-as-same` and
//!   `ro1-cancel-across-an-owner-restart-judged-as-renumbered`: falsifiers. Each history's steps under the
//!   other's epoch premise end unsuccessful under it.
//! - `ro1-cancel-repeated-across-an-owner-restart`: a falsifier. The client cancels the GET and sends its
//!   CANCEL before the restart, so the activating poll has no CANCEL to hand out and the run ends
//!   unsuccessful under that premise.
//!
//! Premises of the judgment, each read from state that exists with and without a defect: the poll behind
//! the cancel activated one session (the client's activation count), that session's epoch number against
//! the lost one's (the client's session table), and the poll handed a frame out (its sent and dropped
//! counts). One that does not form ends the run unsuccessful under its name.

use super::super::super::frame::Kind;
use super::*;

/// The rule the family judges.
const SENT: &str = "a lost session's CANCEL was sent under its successor";

/// The judged mark: the activating poll sent no CANCEL.
const UNSENT: &str = "the lost session's CANCEL went unsent";

const ADMITTED: &str = "a GET under the first boot's session";
const RESTARTED: &str = "the owner restarted under the client";
const REOPENED: &str = "a second session with the first boot";
const LEFT_EARLY: &str = "the CANCEL left under the first boot";
const ACTIVATED: &str = "the cancel's poll activated a session";
const SAME_EPOCH: &str = "the session took the lost one's epoch";
const OTHER_EPOCH: &str = "the session took another epoch";
const HANDED_OUT: &str = "the activating poll handed a frame out";
const ANSWERED: &str = "the restarted owner answered the client";

/// The obligation the family's judged mark activates.
pub(super) const CHECKS: [(&str, Obligation); 1] = [(UNSENT, Obligation::Isolation)];

/// The kept client and the owner's end of its link.
const CLIENT: usize = 0;
const OWNER_END: usize = 1;

/// The sibling's client opens a second session beside its first one.
fn reopen(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.old_epoch = world.scene.clients[CLIENT].session_epoch();
    world.scene.clients[CLIENT].session(now);
    1
}

fn reopened(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.active(CLIENT) && world.scene.clients[CLIENT].session_epoch() != world.history.old_epoch
}

fn mark_reopened(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, REOPENED)
}

/// The client admits a GET of key 1 under the session it holds with the closed owner and sends it. The
/// history keeps the GET's handle and the session's epoch number across the relaunch.
fn get_under_first_boot(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let client = &mut world.scene.clients[CLIENT];
    let Some(epoch) = client.session_epoch() else {
        return STAY;
    };
    let Ok(id) = client.get(key(1), 0, 1 << 20, now, super::super::WAIT_US) else {
        return STAY;
    };
    world.history.outlived = Some((id, epoch));
    world.polled[CLIENT] = true;
    let _ = client.poll(now);
    mark(world, ADMITTED)
}

/// The GET the client holds under the lost session, and that session's epoch number.
fn outlived(world: &Mixed<'_, '_, '_>) -> (RequestId, u64) {
    world
        .history
        .outlived
        .expect("the GET under the lost session")
}

/// The falsifier's client cancels the GET and sends its CANCEL toward the closed owner.
fn cancel_under_first_boot(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let (id, _) = outlived(world);
    let client = &mut world.scene.clients[CLIENT];
    client.cancel(id);
    world.polled[CLIENT] = true;
    let _ = client.poll(now);
    mark(world, LEFT_EARLY)
}

/// The owner restarts under the client, and a tap on the client's link sees each frame from here on.
fn restart_under_client(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.relaunch_under_client(now);
    incidents::set_rules(world, Vec::new());
    mark(world, RESTARTED)
}

/// The epoch number the judgment requires of the session the cancel's poll activated.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Numbered {
    /// The lost session's.
    AsLost,
    /// Another one.
    Apart,
}

/// One caller's loop at the restart. When `opens`, the client opens a session, and two rounds of its poll
/// and the owner's turn carry HELLO and CHALLENGE, then CONFIRM and READY: on the fault-free link each
/// frame is receivable in the turn that sent it, so the READY waits at the client. The client then cancels
/// the GET it holds under the lost session and polls. Returns whether the link carried a CANCEL toward the
/// owner from that poll on, or `None`, with the run unsuccessful, once a premise did not form.
fn cancelled_at_activation(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    opens: bool,
    numbered: Numbered,
) -> Option<bool> {
    let (id, lost) = outlived(world);
    if opens {
        world.scene.clients[CLIENT].session(now);
        for _ in 0..2 {
            world.polled[CLIENT] = true;
            let _ = world.scene.clients[CLIENT].poll(now);
            world.owner_turn(now);
        }
    }
    let activations = world.scene.clients[CLIENT].session_report().activations;
    let carried = world.scene.nets[CLIENT].borrow().carried();
    world.scene.clients[CLIENT].cancel(id);
    world.polled[CLIENT] = true;
    let report = world.scene.clients[CLIENT].poll(now);
    let client = &world.scene.clients[CLIENT];
    let activated = client.session_report().activations == activations + 1;
    let as_lost = client.session_epoch() == Some(lost);
    let handed_out = report.sent + report.dropped > 0;
    let sent = world.scene.nets[CLIENT]
        .borrow()
        .rules()
        .captures()
        .iter()
        .any(|capture| {
            capture.kind == Some(Kind::Cancel)
                && capture.toward == OWNER_END
                && capture.ordinal >= carried
        });
    let epoch = match numbered {
        Numbered::AsLost => (as_lost, SAME_EPOCH),
        Numbered::Apart => (!as_lost, OTHER_EPOCH),
    };
    for (formed, witness) in [(activated, ACTIVATED), epoch, (handed_out, HANDED_OUT)] {
        if premised(world, formed, witness) == 0 {
            return None;
        }
    }
    Some(sent)
}

/// A CANCEL of the lost session's GET that left under the successor breaks the rule. The GET, which its
/// cancel decided, then retires.
fn judge_cancel(world: &mut Mixed<'_, '_, '_>, sent: bool) -> u64 {
    if let Some((id, _)) = world.history.outlived.take() {
        let _ = world.collect_get(CLIENT, id);
        let _ = world.scene.clients[CLIENT].retire(id);
    }
    if sent {
        return fail(world, Obligation::Isolation, rule!(SENT));
    }
    mark(world, UNSENT)
}

fn cancel_at_activation(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match cancelled_at_activation(world, now, true, Numbered::AsLost) {
        Some(sent) => judge_cancel(world, sent),
        None => 0,
    }
}

fn cancel_at_renumbered_activation(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match cancelled_at_activation(world, now, true, Numbered::Apart) {
        Some(sent) => judge_cancel(world, sent),
        None => 0,
    }
}

/// A control: the judgment is handed a sent CANCEL, as a client that matches a queued frame to its
/// session by the epoch number alone sends it, whatever the link carried.
fn cancel_judged_as_sent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match cancelled_at_activation(world, now, true, Numbered::AsLost) {
        Some(_) => judge_cancel(world, true),
        None => 0,
    }
}

/// A falsifier: the client cancels and polls with no session opened toward the restarted owner.
fn cancel_ahead_of_handshake(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match cancelled_at_activation(world, now, false, Numbered::AsLost) {
        Some(sent) => judge_cancel(world, sent),
        None => 0,
    }
}

/// The restarted owner's cold frontier holds no object, so it answers the kept client's GET Missing.
fn answered_missing(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    premised(
        world,
        outcome == Some(Outcome::Missing) && bytes.is_empty(),
        ANSWERED,
    )
}

/// The step every history of the family judges in, by name.
const CANCEL: &str = "cancel-at-the-activation";

/// A GET under the first boot's session, the owner's restart under the client, the cancel at the
/// activation, and a GET the restarted owner answers.
const ACROSS: [Step; 7] = [
    step("stop", always, restarts::pending_stop),
    step(
        "get-under-the-first-boot",
        restarts::relaunchable,
        get_under_first_boot,
    ),
    step("restart-under-the-client", always, restart_under_client),
    step(CANCEL, active_get, cancel_at_activation),
    step("get-under-the-restart", active_put, fresh_get),
    step("answer-under-the-restart", fresh_decided, answered_missing),
    JUDGE,
];

const JUDGED_RENUMBERED: [Step; 7] = replaced(
    ACROSS,
    CANCEL,
    step(CANCEL, active_get, cancel_at_renumbered_activation),
);

const JUDGED_SENT: [Step; 7] = replaced(
    ACROSS,
    CANCEL,
    step(CANCEL, active_get, cancel_judged_as_sent),
);

/// The second session with the first boot, which the sibling opens before the owner closes.
const REOPEN: [Step; 2] = [
    step("reopen", always, reopen),
    step("reopened", reopened, mark_reopened),
];

const RENUMBERED: [Step; 9] = joined(REOPEN, JUDGED_RENUMBERED);

const RENUMBERED_JUDGED_SAME: [Step; 9] = joined(REOPEN, ACROSS);

/// The cancel with no handshake behind the restart. The client holds no session with the restarted
/// owner, so the script ends at its judgment.
const AHEAD: [Step; 5] = [
    ACROSS[0],
    ACROSS[1],
    ACROSS[2],
    step(CANCEL, active_get, cancel_ahead_of_handshake),
    JUDGE,
];

/// The GET's CANCEL leaves under the first boot, ahead of the restart.
const REPEATED: [Step; 8] = joined(
    [
        ACROSS[0],
        ACROSS[1],
        step(
            "cancel-under-the-first-boot",
            always,
            cancel_under_first_boot,
        ),
    ],
    [ACROSS[2], ACROSS[3], ACROSS[4], ACROSS[5], ACROSS[6]],
);

const ACROSS_WITNESSES: &[&str] = &[
    ADMITTED, RESTARTED, ACTIVATED, SAME_EPOCH, HANDED_OUT, UNSENT, ANSWERED,
];

const RENUMBERED_WITNESSES: &[&str] = &[
    REOPENED,
    ADMITTED,
    RESTARTED,
    ACTIVATED,
    OTHER_EPOCH,
    HANDED_OUT,
    UNSENT,
    ANSWERED,
];

/// The marks the judging step holds before it judges what the activating poll sent.
const ACROSS_PREMISE: &[&str] = &[ACTIVATED, SAME_EPOCH, HANDED_OUT];
const RENUMBERED_PREMISE: &[&str] = &[ACTIVATED, OTHER_EPOCH, HANDED_OUT];

const JUDGED: &[Obligation] = &[Obligation::Isolation];

/// A history of the family: one relaunch, no GET of the world's own, and a judgment that counts only
/// with `premise` marked.
const fn restarted(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    expect: Expect,
    premise: &'static [&'static str],
) -> History {
    let history = history(name, script, witnesses, JUDGED, expect);
    relaunching(getting(control(history, premise), [0, 0]), 1)
}

pub(super) const RESTARTED_OWNERS: [History; 7] = [
    restarted(
        "ro1-cancel-across-an-owner-restart",
        &ACROSS,
        ACROSS_WITNESSES,
        Expect::Pass,
        ACROSS_PREMISE,
    ),
    restarted(
        "ro1-cancel-across-a-renumbered-restart",
        &RENUMBERED,
        RENUMBERED_WITNESSES,
        Expect::Pass,
        RENUMBERED_PREMISE,
    ),
    restarted(
        "ro1-cancel-across-an-owner-restart-judged-as-sent",
        &JUDGED_SENT,
        ACROSS_WITNESSES,
        Expect::Violation(Obligation::Isolation, SENT),
        ACROSS_PREMISE,
    ),
    restarted(
        "ro1-cancel-ahead-of-the-handshake",
        &AHEAD,
        ACROSS_WITNESSES,
        Expect::Unsuccessful(ACTIVATED),
        ACROSS_PREMISE,
    ),
    restarted(
        "ro1-cancel-across-a-renumbered-restart-judged-as-same",
        &RENUMBERED_JUDGED_SAME,
        ACROSS_WITNESSES,
        Expect::Unsuccessful(SAME_EPOCH),
        ACROSS_PREMISE,
    ),
    restarted(
        "ro1-cancel-across-an-owner-restart-judged-as-renumbered",
        &JUDGED_RENUMBERED,
        RENUMBERED_WITNESSES,
        Expect::Unsuccessful(OTHER_EPOCH),
        RENUMBERED_PREMISE,
    ),
    restarted(
        "ro1-cancel-repeated-across-an-owner-restart",
        &REPEATED,
        ACROSS_WITNESSES,
        Expect::Unsuccessful(HANDED_OUT),
        ACROSS_PREMISE,
    ),
];

#[cfg(test)]
mod tests {
    use super::super::tests::{ROOTS, ends_as_declared_at};
    use super::RESTARTED_OWNERS;

    /// Each history of the family is recorded under each pinned root: it ends as it declares, the pin and
    /// its sibling passing, the control in the rule and each falsifier unsuccessful under its premise, and
    /// its bundle replays to an equal digest.
    #[test]
    fn every_restarted_owner_history_ends_as_declared_and_replays_equal_under_pinned_roots() {
        for history in &RESTARTED_OWNERS {
            for root in ROOTS {
                ends_as_declared_at(history, root);
            }
        }
    }
}
