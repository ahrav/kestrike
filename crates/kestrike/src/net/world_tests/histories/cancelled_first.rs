//! Cancelled-first histories: a CANCEL that reaches the owner ahead of its GET settles the GET's wire
//! identity, so the owner drops the late GET and binds no request to it.
//!
//! Property: the obligation record `an-ended-or-answered-wire-identity-is-never-admitted` of
//! `verification/obligations.json`: a GET identity that its CANCEL reached first admits no later GET.
//! The histories judge it through the rule "a settled GET's row held an admitted request" of
//! `narrate/rules.rs`, which the refused-GET histories of `histories/refused.rs` judge for a refusal.
//!
//! Both histories run the single-owner world. Client 1 is the peer that reads, and key 1 holds the
//! resident object. The step `hold-reads` waits until the owner ended the GET of key 9 that the scene's
//! setup issued for each client, so client 1 sends the history's GET in a datagram of its own. From
//! that step on the device holds every read it accepts, so a GET the owner admits stays undecided at
//! its client until the step `release-reads`.
//!
//! - `ca1-get-behind-its-cancel`: the client issues a GET of key 1, and the link delays each GET frame
//!   of that identity toward the owner by `GET_TURNS` link turns. Once the link carried the first such
//!   frame, the premise `SENT`, the client cancels the GET, and the link delivers the CANCEL of that
//!   identity without delay. The step `order` runs once the link handed the owner both a CANCEL and a
//!   GET of the identity, or the bound `ARRIVAL_BOUND_US` passed. Its premise `BEHIND` forms when the
//!   link's delivery log holds the CANCEL ahead of the first GET. After `QUIET_US` more the step `row`
//!   reads the owner's wire slot of the identity while the device still holds every read, so a GET the
//!   owner admitted binds its request there whatever the owner does once that read ends. Its premise
//!   `NAMED` forms when the slot's watermark is the GET's generation, which the CANCEL's settlement
//!   leaves and so does an admission. The step fails with the rule when the slot binds a request, and
//!   marks `UNBOUND` otherwise. The history releases the reads behind that step.
//! - `ca1-get-ahead-of-its-cancel`: the link delays no frame, so the GET reaches the owner first, the
//!   owner admits it, and the CANCEL ends it while the device holds its read. In the place of `BEHIND`
//!   the premise `AHEAD` forms when the delivery log holds the first GET ahead of the CANCEL. This
//!   history releases the reads ahead of the step `row`, which requires the same of the slot: by then
//!   the released read ended and the ended request drained.
//!
//! During either history the script alone issues GETs: a scripted history declares no action kind, so
//! the world proposes none, and the plan budgets none. The link rules name the history's GET alone, and
//! no other rule of the run sets a frame's delay, so a capture with a set delay is a frame of that GET.
//!
//! A premise that does not form ends the run unsuccessful under its name.
//!
//! `ca1-get-behind-its-cancel-judged-as-admitted` is a control: the first history's steps, with the
//! slot handed to the judgment as an owner that admitted the late GET would leave it, bound to a
//! request. It fails with the rule.
//!
//! `ca1-get-ahead-of-its-cancel-judged-with-its-read-held` is a control of the place of the first
//! history's judgment: the sibling's GET and order premise, with the step `row` ahead of the release
//! as the first history runs it. The owner admitted that GET and the device holds its read, so the
//! slot binds the request and the step fails with the rule. Behind the release the same slot binds
//! none, as the sibling shows, so a judgment there would pass an owner that admits the late GET and
//! drains it once its read ends.
//!
//! `ca1-get-behind-its-cancel-judged-unnamed` is a control of the premise `NAMED`: the first history's
//! steps, with the slot handed to the judgment with its watermark one generation below the GET's, or
//! unset for generation zero. It ends unsuccessful under `NAMED`.
//!
//! Two controls of the order premises swap them: `ca1-get-ahead-of-its-cancel-judged-as-behind` runs the
//! sibling's steps with the premise `BEHIND` and ends unsuccessful under it, and
//! `ca1-get-behind-its-cancel-judged-as-ahead` runs the first history's steps with the premise `AHEAD`
//! and ends unsuccessful under it.

use super::super::super::rules::{Effect, Rule, Selector};
use super::super::{LINK_TURN_US, WAIT_US};
use super::incidents::i9_refresh_ended;
use super::pressured_gets::{READS_ARMED, arm_reads, set_rules};
use super::refused::{Slot, quiet};
use super::*;

/// The rule both histories judge.
const ADMITTED: &str = "a settled GET's row held an admitted request";

const DELAYED: &str = "a GET issued, its frames toward the owner delayed";
const PROMPT: &str = "a GET issued, its frames delivered promptly";
const SENT: &str = "the link carried the GET toward the owner";
const CANCELLED: &str = "the client cancelled the GET";
const BEHIND: &str = "the GET landed behind its CANCEL";
const AHEAD: &str = "the GET landed ahead of its CANCEL";
const NAMED: &str = "the slot's watermark names the GET";
const UNBOUND: &str = "the cancelled GET's slot binds no request";

/// The client that reads, and its link.
const READER: usize = 1;

/// The reading client as the owner names it.
const PEER: PeerId = PeerId(1);

/// The link end of the owner.
const OWNER_END: usize = 1;

/// Link turns the first history delays each GET frame of the identity toward the owner: past the
/// bound a CANCEL has to reach the owner.
const GET_TURNS: u64 = 400;
const _: () = assert!(GET_TURNS * LINK_TURN_US > CANCEL_BOUND_US);

/// Microseconds after the cancel by which the link handed the owner the CANCEL and the delayed GET.
const ARRIVAL_BOUND_US: u64 = GET_TURNS * LINK_TURN_US + CANCEL_BOUND_US;

/// Microseconds after both frames reached the owner before the identity's slot is judged: past the
/// owner's turn that takes them and, in the sibling, the drain of the request the CANCEL ended, and
/// inside the wait an admitted GET would hold its request for.
const QUIET_US: u64 = 20_000;
const _: () = assert!(ARRIVAL_BOUND_US + QUIET_US < WAIT_US);

/// The link rules of the history's GET, whose request ID is `wire`: each GET frame toward the owner
/// arrives `turns` link turns late, and each CANCEL toward the owner without delay.
fn identity_rules(wire: u64, turns: u64, cancel: Effect) -> Vec<Rule> {
    let toward_owner = |kind| {
        Selector::All(vec![
            Selector::Kind(kind),
            Selector::Request(wire),
            Selector::Toward(OWNER_END),
        ])
    };
    vec![
        Rule::new(toward_owner(Kind::Get), Effect::Delay(turns)),
        Rule::new(toward_owner(Kind::Cancel), cancel),
    ]
}

/// Issues the history's GET of key 1 and installs its link rules. The bounded wait for its first
/// frame starts here.
fn issue(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    (turns, cancel): (u64, Effect),
    witness: &'static str,
) -> u64 {
    let Ok(id) = world.scene.clients[READER].get(key(1), 0, 1 << 20, now, WAIT_US) else {
        return STAY;
    };
    let wire = world.scene.clients[READER]
        .get_wire(id)
        .expect("a live GET names its wire");
    world.history.attempts.push((READER, id, wire));
    world.history.peer = Some(id);
    world.history.since = now;
    world.history.wake = Some(now + CANCEL_BOUND_US + 1);
    set_rules(world, identity_rules(wire, turns, cancel));
    mark(world, witness)
}

fn issue_delayed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    issue(world, now, (GET_TURNS, Effect::Prompt), DELAYED)
}

fn issue_prompt(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    issue(world, now, (0, Effect::Prompt), PROMPT)
}

fn issue_ahead_of_a_late_cancel(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    issue(world, now, (0, Effect::Delay(GET_TURNS)), PROMPT)
}

/// The place in the link's delivery log of the first whole delivery to the owner of a frame of `kind`
/// that the history's rules named: a frame toward the owner whose committed decision sets a delay.
fn landed(world: &Mixed<'_, '_, '_>, kind: Kind) -> Option<usize> {
    let net = world.scene.nets[READER].borrow();
    let (deliveries, _) = net.deliveries();
    let captures = net.rules().captures();
    deliveries.iter().position(|delivery| {
        delivery.toward == OWNER_END
            && delivery.landed == Landed::Delivered
            && captures.iter().any(|capture| {
                capture.ordinal == delivery.ordinal
                    && capture.toward == OWNER_END
                    && capture.kind == Some(kind)
                    && capture.decision.delay.is_some()
            })
    })
}

/// Whether the link carried a GET frame of the history's identity toward the owner.
fn get_carried(world: &Mixed<'_, '_, '_>) -> bool {
    let net = world.scene.nets[READER].borrow();
    net.rules().captures().iter().any(|capture| {
        capture.toward == OWNER_END
            && capture.kind == Some(Kind::Get)
            && capture.decision.delay.is_some()
    })
}

fn carried_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    get_carried(world) || now > world.history.since + CANCEL_BOUND_US
}

/// The premise SENT, then the client's cancel of the GET. The bounded wait for the CANCEL and the GET
/// to reach the owner starts here.
fn cancel(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let carried = get_carried(world);
    if premised(world, carried, SENT) == 0 {
        return 0;
    }
    let Some(id) = world.history.peer else {
        return premised(world, false, CANCELLED);
    };
    world.scene.clients[READER].cancel(id);
    world.history.since = now;
    world.history.wake = Some(now + ARRIVAL_BOUND_US + 1);
    mark(world, CANCELLED)
}

fn both_landed_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    landed(world, Kind::Cancel).is_some() && landed(world, Kind::Get).is_some()
        || now > world.history.since + ARRIVAL_BOUND_US
}

fn get_landed_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    landed(world, Kind::Get).is_some() || now > world.history.since + ARRIVAL_BOUND_US
}

/// The order premise: the link handed the owner both frames, the CANCEL first when `behind` and the
/// GET first otherwise. The client retires the cancelled request, and the history waits `QUIET_US`.
fn order(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    premise: &'static str,
    formed: fn(Option<usize>, Option<usize>) -> bool,
) -> u64 {
    if let Some(id) = world.history.peer {
        world.collect_get(READER, id);
        let _ = world.scene.clients[READER].retire(id);
    }
    world.history.deadline = now + QUIET_US;
    world.history.wake = Some(world.history.deadline + 1);
    let formed = formed(landed(world, Kind::Cancel), landed(world, Kind::Get));
    premised(world, formed, premise)
}

fn order_behind(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    order(world, now, BEHIND, |cancel, get| {
        cancel.zip(get).is_some_and(|(cancel, get)| cancel < get)
    })
}

fn order_ahead(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    order(world, now, AHEAD, |cancel, get| {
        cancel.zip(get).is_some_and(|(cancel, get)| get < cancel)
    })
}

fn order_ahead_of_a_late_cancel(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    order(world, now, AHEAD, |cancel, get| {
        get.is_some() && cancel.is_none()
    })
}

/// The cancelled GET's wire identity and the owner's slot of it.
fn cancelled_slot(world: &mut Mixed<'_, '_, '_>) -> Option<(RequestId, Slot)> {
    let wire = world
        .history
        .peer
        .take()
        .and_then(|id| kept_wire(world, READER, id));
    let Some(wire) = wire.map(RequestId::from_wire) else {
        premised(world, false, CANCELLED);
        return None;
    };
    let slot = world
        .scene
        .owner
        .request_slot(PEER, wire.slot())
        .unwrap_or_default();
    Some((wire, slot))
}

/// The judgment: `slot`, the owner's wire slot of the cancelled identity `wire`, binds no request. Its
/// premise NAMED is that the slot's watermark is the identity's generation.
fn judge_row(world: &mut Mixed<'_, '_, '_>, wire: RequestId, slot: &Slot) -> u64 {
    let named = slot.watermark == Some(wire.generation());
    if premised(world, named, NAMED) == 0 {
        return 0;
    }
    if slot.active.is_some() {
        return fail(world, Obligation::Resources, rule!(ADMITTED));
    }
    mark(world, UNBOUND)
}

fn row(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((wire, slot)) = cancelled_slot(world) else {
        return 0;
    };
    judge_row(world, wire, &slot)
}

/// A control: the slot is judged bound to a request of the cancelled identity, as an owner that
/// admitted the GET behind its CANCEL would leave it.
fn row_admitted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((wire, slot)) = cancelled_slot(world) else {
        return 0;
    };
    let bound = Slot {
        active: Some(wire),
        ..slot
    };
    judge_row(world, wire, &bound)
}

/// A control of the premise NAMED: the slot is judged with its watermark one generation below the
/// cancelled one, or unset for generation zero.
fn row_unnamed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((wire, slot)) = cancelled_slot(world) else {
        return 0;
    };
    let unnamed = Slot {
        watermark: wire.generation().checked_sub(1),
        ..slot
    };
    judge_row(world, wire, &unnamed)
}

const BEHIND_STEPS: [Step; 7] = [
    step("hold-reads", i9_refresh_ended, arm_reads),
    step("get", always, issue_delayed),
    step("cancel", carried_or_late, cancel),
    step("order", both_landed_or_late, order_behind),
    step("row", quiet, row),
    step("release-reads", always, release_reads),
    JUDGE,
];

/// The sibling's steps. The release stands ahead of the step `row`, so the request the CANCEL ended
/// drained before its slot is read.
const AHEAD_STEPS: [Step; 7] = [
    step("hold-reads", i9_refresh_ended, arm_reads),
    step("get", always, issue_prompt),
    step("cancel", carried_or_late, cancel),
    step("order", both_landed_or_late, order_ahead),
    step("release-reads", always, release_reads),
    step("row", quiet, row),
    JUDGE,
];

/// A control of the place of the first history's judgment: the first history's steps, whose step `row`
/// stands ahead of the release, with the sibling's GET and order premise. The owner admitted that GET
/// and the device holds its read.
const JUDGED_WITH_ITS_READ_HELD: [Step; 7] = replaced(
    replaced(
        BEHIND_STEPS,
        "get",
        step("get", always, issue_ahead_of_a_late_cancel),
    ),
    "order",
    step("order", get_landed_or_late, order_ahead_of_a_late_cancel),
);

const JUDGED_AS_ADMITTED: [Step; 7] = replaced(
    BEHIND_STEPS,
    "row",
    step("row-admitted", quiet, row_admitted),
);

const JUDGED_UNNAMED: [Step; 7] =
    replaced(BEHIND_STEPS, "row", step("row-unnamed", quiet, row_unnamed));

/// A control of the premise BEHIND: the sibling's steps, whose GET reaches the owner first, with the
/// first history's order premise.
const JUDGED_AS_BEHIND: [Step; 7] = replaced(
    AHEAD_STEPS,
    "order",
    step("order-behind", both_landed_or_late, order_behind),
);

/// A control of the premise AHEAD: the first history's steps, whose CANCEL reaches the owner first,
/// with the sibling's order premise.
const JUDGED_AS_AHEAD: [Step; 7] = replaced(
    BEHIND_STEPS,
    "order",
    step("order-ahead", both_landed_or_late, order_ahead),
);

const BEHIND_WITNESSES: &[&str] = &[
    READS_ARMED,
    DELAYED,
    SENT,
    CANCELLED,
    BEHIND,
    NAMED,
    UNBOUND,
    "old read released",
];

const AHEAD_WITNESSES: &[&str] = &[
    READS_ARMED,
    PROMPT,
    SENT,
    CANCELLED,
    AHEAD,
    "old read released",
    NAMED,
    UNBOUND,
];

/// The marks of the sibling's steps up to the swapped premise.
const JUDGED_AS_BEHIND_WITNESSES: &[&str] = &[READS_ARMED, PROMPT, SENT, CANCELLED, BEHIND];

/// The marks of the first history's steps up to the swapped premise.
const JUDGED_AS_AHEAD_WITNESSES: &[&str] = &[READS_ARMED, DELAYED, SENT, CANCELLED, AHEAD];

/// The marks of the sibling's GET and order up to the judgment that fails.
const JUDGED_WITH_ITS_READ_HELD_WITNESSES: &[&str] =
    &[READS_ARMED, PROMPT, SENT, CANCELLED, AHEAD, NAMED];

const JUDGED: &[Obligation] = &[Obligation::Resources];

/// The obligation the last mark of the step `row` judges: the step records it only after the rule's
/// check of the slot passed.
pub(super) const CHECKS: [(&str, Obligation); 1] = [(UNBOUND, Obligation::Resources)];

pub(super) const CANCELLED_FIRST: [History; 7] = [
    getting(
        history(
            "ca1-get-behind-its-cancel",
            &BEHIND_STEPS,
            BEHIND_WITNESSES,
            JUDGED,
            Expect::Pass,
        ),
        [0, 0],
    ),
    getting(
        history(
            "ca1-get-ahead-of-its-cancel",
            &AHEAD_STEPS,
            AHEAD_WITNESSES,
            JUDGED,
            Expect::Pass,
        ),
        [0, 0],
    ),
    control(
        getting(
            history(
                "ca1-get-behind-its-cancel-judged-as-admitted",
                &JUDGED_AS_ADMITTED,
                BEHIND_WITNESSES,
                JUDGED,
                Expect::Violation(Obligation::Resources, ADMITTED),
            ),
            [0, 0],
        ),
        &[BEHIND, NAMED],
    ),
    control(
        getting(
            history(
                "ca1-get-behind-its-cancel-judged-unnamed",
                &JUDGED_UNNAMED,
                BEHIND_WITNESSES,
                JUDGED,
                Expect::Unsuccessful(NAMED),
            ),
            [0, 0],
        ),
        &[BEHIND],
    ),
    control(
        getting(
            history(
                "ca1-get-ahead-of-its-cancel-judged-as-behind",
                &JUDGED_AS_BEHIND,
                JUDGED_AS_BEHIND_WITNESSES,
                JUDGED,
                Expect::Unsuccessful(BEHIND),
            ),
            [0, 0],
        ),
        &[CANCELLED],
    ),
    control(
        getting(
            history(
                "ca1-get-behind-its-cancel-judged-as-ahead",
                &JUDGED_AS_AHEAD,
                JUDGED_AS_AHEAD_WITNESSES,
                JUDGED,
                Expect::Unsuccessful(AHEAD),
            ),
            [0, 0],
        ),
        &[CANCELLED],
    ),
    control(
        getting(
            history(
                "ca1-get-ahead-of-its-cancel-judged-with-its-read-held",
                &JUDGED_WITH_ITS_READ_HELD,
                JUDGED_WITH_ITS_READ_HELD_WITNESSES,
                JUDGED,
                Expect::Violation(Obligation::Resources, ADMITTED),
            ),
            [0, 0],
        ),
        &[AHEAD, NAMED],
    ),
];

#[cfg(test)]
mod tests {
    use super::super::tests::{ROOTS, ends_as_declared_at, first_failure};
    use super::CANCELLED_FIRST;

    /// Each history of the family records the first failure it declares under the sibling families'
    /// pinned roots, a control its named rule or premise, ends as it declares there, and its bundle
    /// replays equal.
    #[test]
    fn the_cancelled_first_family_ends_as_declared_under_pinned_roots() {
        for history in &CANCELLED_FIRST {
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
