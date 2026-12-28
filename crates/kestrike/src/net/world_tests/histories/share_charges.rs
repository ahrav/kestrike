//! The owner charges a peer at most its share of request slots, and exactly its live requests.
//!
//! The rule this file judges is LEFT_SHARE below, under `Obligation::Resources`.
//!
//! - `sc1-get-past-a-held-share`: the GET client issues two GETs of key 1 while the owner's device
//!   reads are held, which fills its share at the owner (`OwnerConfig::peer_requests`, 4 under `FOUR_SLOTS`:
//!   two draining records and the two live GETs), and
//!   then a third GET past the share. Once the third GET was decided, or the device holds a third read, or
//!   the bound since its issue passed, the `effect` step reads `Owner::peer_census` of that peer and fails
//!   with LEFT_SHARE when active + draining exceeds the share or falls below the count of reads the
//!   history holds at the device, which `judge_share` takes as `live`.
//!   It judges no other peer's progress. Three premises must form, and a run in which one does not ends
//!   unsuccessful under that premise's name: the share was full at the owner before the third GET, the
//!   client issued the third GET, and the device still holds the peer's reads at the judgment. The first
//!   reads no census, which is the value the judgment compares: the share was full when the peer's client
//!   holds both of its GETs undecided and the device holds a pending read for each record the owner
//!   charges. The step `saturate` reads none either: it waits for the device's hold of each cancelled GET's
//!   read and for the owner's wire binding of that GET to clear, so an owner that reports a draining record
//!   short still reaches the judgment, with every read held. The history then releases the reads and waits
//!   until every GET of the peer was decided.
//! - `sc1-get-share-held-full`: the same steps without the fault. It issues no GET past
//!   the share, so the same judgment finds the peer charged its two draining records and its two held GETs.
//!
//! The judgment takes the charge it compares as an argument, and a control hands it the charge a defect
//! would leave: `sc1-get-past-share-judged-admitted` one request above the share, as an owner that
//! admitted the third GET would charge, and `sc1-get-share-judged-uncharged` one below the held GETs.
//! `sc1-get-past-share-judged-admitted-uncharged` hands the judgment one more held read with the
//! charge unchanged, the state of an owner that admitted the third GET and charged the peer nothing
//! for it.
//!
//! Two falsifiers end unsuccessful under the first premise, each by one of its two conditions. In
//! `sc1-get-share-held-get-ended` the peer's client ends its first GET ahead of the step `setup`. In
//! `sc1-get-share-held-read-ended` the history releases one held read and the step `setup` runs once
//! the device ended that read.
//!
//! `peer_exact_charged` of `histories.rs` raises the same rule only after it judged the other peer's GET;
//! `judge_share` judges the charge alone.

use super::*;

/// The rule, which `histories.rs` raises from its saturated share.
const LEFT_SHARE: &str = "a peer's charge left its live requests or its share";

/// The premises of the first history's judgment, and the names an unsuccessful run carries.
const SHARE_FULL: &str = "the peer's share was full at the owner";
const PAST: &str = "the peer issued a GET past its share";
const DEVICE_HELD: &str = "the device held the peer's reads at the check";

const WITHIN: &str = "the peer's charge stayed within its share";

/// The peer whose share the history fills: the GET client.
const SATURATING: PeerId = PeerId(1);

/// The peer's share of request slots at the owner.
fn share(world: &Mixed<'_, '_, '_>) -> u64 {
    u64::from(world.plan.peer_share())
}

/// The requests the owner charges to the saturating peer's share: its live ones and its draining ones.
fn charged(world: &Mixed<'_, '_, '_>) -> u64 {
    let census = world.scene.owner.peer_census(SATURATING);
    u64::from(census.active) + u64::from(census.draining)
}

/// Holds the device's reads from here on; the links stay as they are.
fn arm_reads(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_reads = true;
    mark(world, "reads held from here")
}

/// The reads the history holds that are still pending at the device: accepted, with no completion
/// posted. The reading changes nothing on the device.
fn reads_pending(world: &Mixed<'_, '_, '_>) -> u64 {
    let device = world.scene.control.held();
    let pending = |token: &&CommandToken| {
        device
            .iter()
            .any(|command| command.token == **token && !command.posted)
    };
    world.history.held.iter().filter(pending).count() as u64
}

/// The premise SHARE_FULL: the peer's client holds each of its GETs undecided and the device holds as
/// many pending reads as the share, one for each GET the owner admitted. It reads no census, so it
/// forms whatever the owner charges the peer.
fn share_full(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let undecided = world
        .history
        .ids
        .iter()
        .all(|&id| world.scene.clients[1].outcome(id).is_none());
    let full = undecided && reads_pending(world) == share(world);
    premised(world, full, SHARE_FULL)
}

/// A falsifier: the peer's client ends its first GET ahead of the premise, so the client no longer holds
/// a share of undecided GETs.
fn share_full_after_a_cancel(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let first = *world.history.ids.first().expect("a saturating GET");
    world.scene.clients[1].cancel(first);
    share_full(world, now)
}

/// A falsifier's step in place of `reads-held`: the first held read runs on at the device, and the
/// history goes on listing it among the reads it holds.
fn reads_held_one_released(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let first = *world.history.held.first().expect("a held read");
    world.scene.control.release(first);
    mark(world, "saturating reads held")
}

/// The device ended a read the history holds: fewer of them are pending than the share.
fn read_ended(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    reads_pending(world) < share(world)
}

/// The fault: a third GET of the saturating peer, past its full share.
fn past_share(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let issued = world.scene.clients[1].get(key(1), 0, 1 << 20, now, super::super::WAIT_US);
    if let Ok(id) = issued {
        world.history.ids.push(id);
        world.history.since = now;
        world.history.wake = Some(now + BOUND_US + 1);
    }
    premised(world, issued.is_ok(), PAST)
}

/// The owner had its chance to admit the GET past the share: the client holds its outcome, the device
/// holds a third read, or the bound since its issue passed.
fn past_share_seen(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    let decided = world
        .history
        .ids
        .last()
        .is_some_and(|&id| world.scene.clients[1].outcome(id).is_some());
    decided || held_reads(world) > share(world) || now > world.history.since + BOUND_US
}

/// Judges `charged`, the saturating peer's charge read while the device holds its reads: at most its
/// share, and at least `live`, the reads the device holds for the peer's admitted GETs.
fn judge_share(world: &mut Mixed<'_, '_, '_>, charged: u64, live: u64) -> u64 {
    let held = world.scene.control.outstanding() as u64 >= share(world);
    if premised(world, held, DEVICE_HELD) == 0 {
        return 0;
    }
    if charged > share(world) || charged < live {
        return fail(world, Obligation::Resources, rule!(LEFT_SHARE));
    }
    mark(world, WITHIN)
}

/// The reads the history holds at the device, one for each GET the owner admitted.
fn held_reads(world: &Mixed<'_, '_, '_>) -> u64 {
    world.history.held.len() as u64
}

fn share_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (charged, live) = (charged(world), held_reads(world));
    judge_share(world, charged, live)
}

/// A control: the peer's charge is read one higher, as an owner that admitted the GET past the share
/// would leave it.
fn share_exceeded(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (charged, live) = (charged(world) + 1, held_reads(world));
    judge_share(world, charged, live)
}

/// A control: the peer's charge is read one lower, as an owner that dropped a held GET's charge would
/// leave it.
fn share_dropped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (charged, live) = (charged(world).saturating_sub(1), held_reads(world));
    judge_share(world, charged, live)
}

/// A control that models admission of one GET past the share: `live` is one higher and `charged`
/// is unchanged.
fn share_unraised(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (charged, live) = (charged(world), held_reads(world) + 1);
    judge_share(world, charged, live)
}

const A_GET_PAST_THE_FULL_SHARE: [Step; 9] = [
    step("arm", always, arm_reads),
    step("saturate", active_get, saturate),
    step("reads-held", reads_held, |world, _| {
        mark(world, "saturating reads held")
    }),
    step("setup", always, share_full),
    step("past-share", always, past_share),
    step("effect", past_share_seen, share_kept),
    step("release", always, release_everything),
    step("healed", saturated_drained, saturated_exact),
    JUDGE,
];

const THE_FULL_SHARE_ALONE: [Step; 8] = [
    step("arm", always, arm_reads),
    step("saturate", active_get, saturate),
    step("reads-held", reads_held, |world, _| {
        mark(world, "saturating reads held")
    }),
    step("setup", always, share_full),
    step("effect", always, share_kept),
    step("release", always, release_everything),
    step("healed", saturated_drained, saturated_exact),
    JUDGE,
];

const PAST_JUDGED_ADMITTED: [Step; 9] = replaced(
    A_GET_PAST_THE_FULL_SHARE,
    "effect",
    step("effect-admitted", past_share_seen, share_exceeded),
);

const PAST_JUDGED_ADMITTED_UNCHARGED: [Step; 9] = replaced(
    A_GET_PAST_THE_FULL_SHARE,
    "effect",
    step("effect-admitted-uncharged", past_share_seen, share_unraised),
);

const ALONE_JUDGED_UNCHARGED: [Step; 8] = replaced(
    THE_FULL_SHARE_ALONE,
    "effect",
    step("effect-uncharged", always, share_dropped),
);

const ALONE_WITH_A_GET_ENDED: [Step; 8] = replaced(
    THE_FULL_SHARE_ALONE,
    "setup",
    step("setup-after-a-cancel", always, share_full_after_a_cancel),
);

const ALONE_WITH_A_READ_ENDED: [Step; 8] = replaced(
    replaced(
        THE_FULL_SHARE_ALONE,
        "reads-held",
        step(
            "reads-held-one-released",
            reads_held,
            reads_held_one_released,
        ),
    ),
    "setup",
    step("setup-after-a-read", read_ended, share_full),
);

const WITNESSES: &[&str] = &[
    "reads held from here",
    "share saturated",
    "saturating reads held",
    SHARE_FULL,
    PAST,
    DEVICE_HELD,
    WITHIN,
    "holds released",
    "qualified exact read",
];

const SIBLING_WITNESSES: &[&str] = &[
    "reads held from here",
    "share saturated",
    "saturating reads held",
    SHARE_FULL,
    DEVICE_HELD,
    WITHIN,
    "holds released",
    "qualified exact read",
];

const JUDGED: &[Obligation] = &[Obligation::Resources];

/// The obligation the mark of the share judgment judges.
pub(super) const CHECKS: [(&str, Obligation); 1] = [(WITHIN, Obligation::Resources)];

/// The marks that stand in the sibling when its step `setup` runs.
const BEFORE_SETUP: &[&str] = &[
    "reads held from here",
    "share saturated",
    "saturating reads held",
];

pub(super) const SHARE_CHARGES: [History; 7] = [
    four_slots(history(
        "sc1-get-past-a-held-share",
        &A_GET_PAST_THE_FULL_SHARE,
        WITNESSES,
        JUDGED,
        Expect::Pass,
    )),
    four_slots(history(
        "sc1-get-share-held-full",
        &THE_FULL_SHARE_ALONE,
        SIBLING_WITNESSES,
        JUDGED,
        Expect::Pass,
    )),
    control(
        four_slots(history(
            "sc1-get-past-share-judged-admitted",
            &PAST_JUDGED_ADMITTED,
            WITNESSES,
            JUDGED,
            Expect::Violation(Obligation::Resources, LEFT_SHARE),
        )),
        &[SHARE_FULL, PAST, DEVICE_HELD],
    ),
    control(
        four_slots(history(
            "sc1-get-past-share-judged-admitted-uncharged",
            &PAST_JUDGED_ADMITTED_UNCHARGED,
            WITNESSES,
            JUDGED,
            Expect::Violation(Obligation::Resources, LEFT_SHARE),
        )),
        &[SHARE_FULL, PAST, DEVICE_HELD],
    ),
    control(
        four_slots(history(
            "sc1-get-share-judged-uncharged",
            &ALONE_JUDGED_UNCHARGED,
            SIBLING_WITNESSES,
            JUDGED,
            Expect::Violation(Obligation::Resources, LEFT_SHARE),
        )),
        &[SHARE_FULL, DEVICE_HELD],
    ),
    control(
        four_slots(history(
            "sc1-get-share-held-get-ended",
            &ALONE_WITH_A_GET_ENDED,
            SIBLING_WITNESSES,
            JUDGED,
            Expect::Unsuccessful(SHARE_FULL),
        )),
        BEFORE_SETUP,
    ),
    control(
        four_slots(history(
            "sc1-get-share-held-read-ended",
            &ALONE_WITH_A_READ_ENDED,
            SIBLING_WITNESSES,
            JUDGED,
            Expect::Unsuccessful(SHARE_FULL),
        )),
        BEFORE_SETUP,
    ),
];

#[cfg(test)]
mod tests {
    use super::super::tests::ends_as_declared_at;
    use super::{Expect, SHARE_CHARGES, SHARE_FULL};

    /// Both passing histories end in the pass they declare, and replay equal, at root 2. A recorded pass
    /// needs the run's end at its goal, no first failure and a passing audit of the links and the device.
    /// The scenario tests of `histories.rs` record every scenario history at root 3, the sample
    /// manifest's, and every passing one at roots 1, 250 and 500.
    #[test]
    fn both_passing_histories_end_as_declared_at_root_2() {
        let passing: Vec<_> = SHARE_CHARGES
            .iter()
            .filter(|history| history.expect == Expect::Pass)
            .collect();
        assert_eq!(passing.len(), 2);
        for history in passing {
            ends_as_declared_at(history, 2);
        }
    }

    /// Both falsifiers of the premise SHARE_FULL end unsuccessful under it, and replay equal, at roots
    /// 2, 250 and 500: the premise forms neither with one of the peer's GETs decided at its client nor
    /// with one of its reads ended at the device.
    #[test]
    fn each_falsifier_of_the_full_share_ends_unsuccessful_under_it_at_pinned_roots() {
        let falsifiers: Vec<_> = SHARE_CHARGES
            .iter()
            .filter(|history| history.expect == Expect::Unsuccessful(SHARE_FULL))
            .collect();
        assert_eq!(falsifiers.len(), 2);
        for history in falsifiers {
            for root in [2, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }
}
