//! The owner charges each request to the share of the peer that sent it, and to no other peer's.
//!
//! Property: the owner charges each request to the share of the peer that sent it, and to no other
//! peer's. The rule this file judges is MISCHARGED below, a rule text of `narrate/rules.rs`.
//!
//! Both histories run the single-owner world. The first history and its control run under `FOUR_SLOTS`, a
//! share of four requests, because A holds a GET and an upload beside the scene's setup GET; the sibling
//! runs under the standard share of two. Client 0 is peer A,
//! which holds requests open; client 1 is peer B. Key 1 holds the resident object. Every judgment reads
//! `Owner::peer_census` of both peers and compares each peer's `active + draining` with the requests that
//! peer's own client holds undecided, which the history reads from the clients and the device, never from
//! the census.
//!
//! - `pc1-get-beside-a-get-and-an-upload`: A issues a GET of key 1 whose read the device holds, then
//!   begins and prepares an upload that it does not supply. Once the owner began the upload, the premise
//!   A_HOLDS_TWO forms when A's GET and A's upload are both undecided at A's client and the device still
//!   holds the read. The step `a-share` then judges the census: A is charged exactly its two requests and
//!   B, which has sent nothing, is charged none. B then issues its GET of key 1, whose read the device
//!   does not hold. The step `b-read` runs once B's client decided that GET. It first requires B's GET to
//!   have completed within one wait of its issue with the resident object's exact bytes, which is the rule
//!   STARVED. A's GET was issued at an earlier step with the same wait, so its deadline has passed when a
//!   GET of B that waits to its own deadline is decided. The premise A_LIVE (A's two requests are still
//!   undecided at A's client) may then not form, so the step judges B's GET ahead of it. With A_LIVE
//!   formed the step judges the census again: A is charged exactly its own two requests and B at most
//!   its one GET, which may still drain while its transmit references are held. A census that differs
//!   fails through MISCHARGED.
//! - `pc1-get-beside-one-get`: the same steps without A's upload. The premise
//!   A_HOLDS_ONE forms when the owner began no upload and A's one GET is undecided with its read held, and
//!   both census judgments expect A charged exactly that one request.
//!
//! A request charged to another peer's share shows at `b-read` in either direction: B's GET in A's count
//! makes A's charge exceed its own requests, and A's requests in B's count make B's charge exceed its one
//! GET and leave A's short.
//!
//! Both histories then release every hold. The first history supplies the upload, requires it published and
//! reads its bytes back exactly; the sibling requires A's held GET to complete with the resident object's
//! exact bytes.
//!
//! A premise that does not form ends the run unsuccessful under its name.
//!
//! Two controls hand a judgment what a defect would leave. `pc1-get-and-upload-judged-on-the-other-peer`
//! reads each peer's charge from the other peer's share at the step `a-share`, as an owner that charged
//! A's two requests to B would leave them, and fails through MISCHARGED.
//! `pc1-get-beside-one-judged-late` judges B's GET one wait and a microsecond after the step saw it
//! decided, and fails through STARVED.
//!
//! Two more controls fail through STARVED in runs where A_LIVE does not form.
//! `pc1-get-beside-one-judged-late-after-a` ends A's GET at A's client and then judges B's GET one wait
//! and a microsecond after the step saw it decided. In `pc1-get-beside-one-read-held` the device holds
//! the read of B's GET as well, so B's client ends that GET at its own deadline, past the deadline of
//! A's GET; under some roots A's client has decided its GET by then and under others it has not.
//!
//! A's first GET is the step `a_get` of the history `i5`, which `histories/incidents.rs` shares. The other
//! steps of `i5` are private items of that file, so this file writes its own from the items of
//! `histories.rs`.

use super::super::WAIT_US;
use super::incidents::a_get;
use super::*;

/// The rule both histories judge.
const MISCHARGED: &str = "a peer's share was charged with another peer's work";

/// The rule of B's GET.
const STARVED: &str = "an eligible peer's GET starved behind a saturated share";

const A_HOLDS_TWO: &str = "A holds a GET and a pending upload";
const A_HOLDS_ONE: &str = "A holds one GET and no upload";
const CHARGED_BEFORE: &str = "each peer charged its own before B";
const A_LIVE: &str = "A's requests were live at B's read";
const CHARGED_BESIDE: &str = "each peer charged its own at B's read";
const B_EXACT: &str = "B's GET completed exactly beside A";

/// Peer A's client, which uploads.
const A: usize = 0;

/// Peer B's client.
const B: usize = 1;

/// The live requests the owner charges to `client`'s share.
fn charged(world: &Mixed<'_, '_, '_>, client: usize) -> u32 {
    let peer = PeerId(u16::try_from(client).expect("a client index"));
    let census = world.scene.owner.peer_census(peer);
    census.active + census.draining
}

/// A's upload is undecided at A's client.
fn upload_pending(world: &Mixed<'_, '_, '_>) -> bool {
    world
        .history
        .put
        .is_some_and(|id| world.scene.clients[A].put_outcome(id).is_none())
}

/// A's first GET is undecided at A's client and the device still holds its read.
fn get_held(world: &Mixed<'_, '_, '_>) -> bool {
    let undecided = world
        .history
        .ids
        .first()
        .is_some_and(|&held| world.scene.clients[A].outcome(held).is_none());
    undecided && !world.history.held.is_empty() && commands_pending(world)
}

/// The uploads the owner began since A's first GET.
fn uploads_begun(world: &Mixed<'_, '_, '_>) -> u64 {
    world.scene.owner.put_report().begun - world.history.begun
}

/// The owner began A's upload, or A's client decided it.
fn upload_begun(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    uploads_begun(world) > 0 || !upload_pending(world)
}

/// The charges of A's share and of B's, in that order.
fn charges(world: &Mixed<'_, '_, '_>) -> (u32, u32) {
    (charged(world, A), charged(world, B))
}

/// Fails through MISCHARGED unless `charges` holds exactly `own` requests on A's share and at most
/// `other` on B's.
fn judge_census(
    world: &mut Mixed<'_, '_, '_>,
    charges: (u32, u32),
    own: u32,
    other: u32,
    witness: &'static str,
) -> u64 {
    if charges.0 != own || charges.1 > other {
        return fail(world, Obligation::Resources, rule!(MISCHARGED));
    }
    mark(world, witness)
}

/// The premise A_HOLDS_TWO: A's held GET and its pending upload, the one upload the owner began.
fn a_holds_two(world: &mut Mixed<'_, '_, '_>) -> u64 {
    let holds = get_held(world) && upload_pending(world) && uploads_begun(world) == 1;
    premised(world, holds, A_HOLDS_TWO)
}

/// The first history before B's GET: A holds its held GET and its pending upload, and is charged those two.
fn a_two_charged(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if a_holds_two(world) == 0 {
        return 0;
    }
    let charges = charges(world);
    judge_census(world, charges, 2, 0, CHARGED_BEFORE)
}

/// A control: each peer's charge is read from the other peer's share, as an owner that charged A's two
/// requests to B would leave them.
fn a_two_charged_to_b(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if a_holds_two(world) == 0 {
        return 0;
    }
    let (a, b) = charges(world);
    judge_census(world, (b, a), 2, 0, CHARGED_BEFORE)
}

/// The sibling before B's GET: A holds its held GET alone, and is charged that one.
fn a_one_charged(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let holds = get_held(world) && world.history.put.is_none() && uploads_begun(world) == 0;
    if premised(world, holds, A_HOLDS_ONE) == 0 {
        return 0;
    }
    let charges = charges(world);
    judge_census(world, charges, 1, 0, CHARGED_BEFORE)
}

/// B's GET of the resident object. The device holds no read from here on; the read of A's GET stays held.
fn b_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.hold_reads = false;
    world.history.b_issued = now;
    old_get(world, now)
}

/// The judgment at B's GET, seen decided at `decided_at`: B's GET completed exactly within one wait of
/// its issue; then, while A's `own` requests are live, A is charged exactly those and B at most its one
/// GET. B's GET is judged ahead of the premise A_LIVE: A's GET has the same wait and no later an issue,
/// so a GET of B that ends at its deadline can find A's GET decided.
fn judge_b(world: &mut Mixed<'_, '_, '_>, decided_at: u64, own: u32) -> u64 {
    world.read(B);
    let read = world.gets[B]
        .as_ref()
        .map(|get| (get.outcome, get.bytes.clone()));
    let Some((outcome, bytes)) = read else {
        return premised(world, false, B_EXACT);
    };
    if decided_at > world.history.b_issued + WAIT_US {
        return fail(world, Obligation::Progress, rule!(STARVED));
    }
    if judge_peer_read(world, outcome, &bytes) == 0 {
        return 0;
    }
    let live = get_held(world) && (own == 1 || upload_pending(world));
    if premised(world, live, A_LIVE) == 0 {
        return 0;
    }
    let charges = charges(world);
    if judge_census(world, charges, own, 1, CHARGED_BESIDE) == 0 {
        return 0;
    }
    mark(world, B_EXACT)
}

fn b_beside_two(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_b(world, now, 2)
}

fn b_beside_one(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_b(world, now, 1)
}

/// A control: B's GET is judged one wait and a microsecond after the step saw it decided, as a GET that
/// waited behind A's requests past its deadline would be seen.
fn b_beside_one_late(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_b(world, now + WAIT_US + 1, 1)
}

/// A control: A's client ends A's GET, and B's GET is then judged one wait and a microsecond after the
/// step saw it decided, as a GET of B that waited past its deadline would be seen once A's GET expired.
fn b_beside_one_late_after_a(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let held = *world.history.ids.first().expect("A's GET");
    world.scene.clients[A].cancel(held);
    judge_b(world, now + WAIT_US + 1, 1)
}

/// A control's GET of B: the device goes on holding reads, so it holds the read of B's GET beside A's and
/// B's client ends that GET at its own deadline.
fn b_get_read_held(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.b_issued = now;
    old_get(world, now)
}

/// A's session is active and the owner charges A nothing.
fn a_idle(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    active_put(world, now) && charged(world, A) == 0
}

/// The sibling's end: A's held GET completes with the resident object's exact bytes.
fn a_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &version_a())
}

const TWO_HELD: [Step; 14] = [
    step("arm", always, arm),
    step("a-get", active_put, a_get),
    step("a-read-held", read_held, mark_read_held),
    step("a-put-begin", active_put, put_begin),
    step("a-put-prepare", always, put_prepare),
    step("a-share", upload_begun, a_two_charged),
    step("b-get", active_get, b_get),
    step("b-read", old_decided, b_beside_two),
    step("release", always, release_everything),
    step("a-supply", always, put_supply),
    step("a-result", put_decided, put_published),
    step("qualified-get", a_idle, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const ONE_HELD: [Step; 9] = [
    step("arm", always, arm),
    step("a-get", active_put, a_get),
    step("a-read-held", read_held, mark_read_held),
    step("a-share", always, a_one_charged),
    step("b-get", active_get, b_get),
    step("b-read", old_decided, b_beside_one),
    step("release", always, release_everything),
    step("a-read", fresh_decided, a_exact),
    JUDGE,
];

const TWO_JUDGED_ON_B: [Step; 14] = replaced(
    TWO_HELD,
    "a-share",
    step("a-share-swapped", upload_begun, a_two_charged_to_b),
);

const ONE_JUDGED_LATE: [Step; 9] = replaced(
    ONE_HELD,
    "b-read",
    step("b-read-late", old_decided, b_beside_one_late),
);

const ONE_JUDGED_LATE_AFTER_A: [Step; 9] = replaced(
    ONE_HELD,
    "b-read",
    step(
        "b-read-late-after-a",
        old_decided,
        b_beside_one_late_after_a,
    ),
);

const ONE_READ_HELD: [Step; 9] = replaced(
    ONE_HELD,
    "b-get",
    step("b-get-read-held", active_get, b_get_read_held),
);

const TWO_HELD_WITNESSES: &[&str] = &[
    "holds armed",
    "old read held",
    A_HOLDS_TWO,
    CHARGED_BEFORE,
    A_LIVE,
    CHARGED_BESIDE,
    B_EXACT,
    "holds released",
    "upload published",
    "qualified exact read",
];

const ONE_HELD_WITNESSES: &[&str] = &[
    "holds armed",
    "old read held",
    A_HOLDS_ONE,
    CHARGED_BEFORE,
    A_LIVE,
    CHARGED_BESIDE,
    B_EXACT,
    "holds released",
    "qualified exact read",
];

const JUDGED: &[Obligation] = &[Obligation::Resources, Obligation::Progress];

pub(super) const CHECKS: [(&str, Obligation); 3] = [
    (CHARGED_BEFORE, Obligation::Resources),
    (CHARGED_BESIDE, Obligation::Resources),
    (B_EXACT, Obligation::Progress),
];

/// The premise and the judging mark of the sibling's step `a-share`, both of which stand when its step
/// `b-read` runs.
const BEFORE_B_READ: &[&str] = &[A_HOLDS_ONE, CHARGED_BEFORE];

pub(super) const PEER_CHARGES: [History; 6] = [
    uploading(
        four_slots(history(
            "pc1-get-beside-a-get-and-an-upload",
            &TWO_HELD,
            TWO_HELD_WITNESSES,
            JUDGED,
            Expect::Pass,
        )),
        1,
    ),
    history(
        "pc1-get-beside-one-get",
        &ONE_HELD,
        ONE_HELD_WITNESSES,
        JUDGED,
        Expect::Pass,
    ),
    control(
        uploading(
            four_slots(history(
                "pc1-get-and-upload-judged-on-the-other-peer",
                &TWO_JUDGED_ON_B,
                TWO_HELD_WITNESSES,
                JUDGED,
                Expect::Violation(Obligation::Resources, MISCHARGED),
            )),
            1,
        ),
        &[A_HOLDS_TWO],
    ),
    control(
        history(
            "pc1-get-beside-one-judged-late",
            &ONE_JUDGED_LATE,
            ONE_HELD_WITNESSES,
            JUDGED,
            Expect::Violation(Obligation::Progress, STARVED),
        ),
        BEFORE_B_READ,
    ),
    control(
        history(
            "pc1-get-beside-one-judged-late-after-a",
            &ONE_JUDGED_LATE_AFTER_A,
            ONE_HELD_WITNESSES,
            JUDGED,
            Expect::Violation(Obligation::Progress, STARVED),
        ),
        BEFORE_B_READ,
    ),
    control(
        history(
            "pc1-get-beside-one-read-held",
            &ONE_READ_HELD,
            ONE_HELD_WITNESSES,
            JUDGED,
            Expect::Violation(Obligation::Progress, STARVED),
        ),
        BEFORE_B_READ,
    ),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::tests::ends_as_declared_at;
    use super::{
        B_EXACT, CHARGED_BEFORE, CHARGED_BESIDE, Expect, Obligation, PEER_CHARGES, STARVED,
    };

    /// Both passing histories judge the census at the step `a-share`, and B's GET and then the census
    /// at the step `b-read`, so each declares the obligations those three marks activate.
    #[test]
    fn every_passing_peer_charge_history_declares_the_obligations_its_judging_marks_activate() {
        let marks = [CHARGED_BEFORE, CHARGED_BESIDE, B_EXACT];
        let judged: BTreeSet<_> = super::super::activated(&marks).into_iter().collect();
        let passing: Vec<_> = PEER_CHARGES
            .iter()
            .filter(|history| history.expect == Expect::Pass)
            .collect();
        assert_eq!(passing.len(), 2);
        for history in passing {
            for mark in marks {
                assert!(history.witnesses.contains(&mark), "{}", history.name);
            }
            let declared: BTreeSet<_> = history.obligations.iter().copied().collect();
            assert_eq!(declared, judged, "{}", history.name);
        }
    }

    /// The three controls that declare STARVED end in it, and replay equal, at roots 2, 250 and 500.
    /// In two of them A's GET is decided when the step `b-read` runs at these roots, so their violation
    /// shows that the step judges B's GET ahead of the premise A_LIVE.
    #[test]
    fn each_starved_control_ends_as_declared_at_pinned_roots() {
        let starved: Vec<_> = PEER_CHARGES
            .iter()
            .filter(|history| history.expect == Expect::Violation(Obligation::Progress, STARVED))
            .collect();
        assert_eq!(starved.len(), 3);
        for history in starved {
            for root in [2, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }
}
