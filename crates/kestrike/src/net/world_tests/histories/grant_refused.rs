//! Grant-refused histories: a GET the owner refuses because its grant exceeds the session's window
//! settles its wire identity, so the same request ID with a grant inside the window is never admitted.
//!
//! Property: the obligation record `an-ended-or-answered-wire-identity-is-never-admitted` of
//! `verification/obligations.json`: a GET the owner refused for its grant admits no later GET under its
//! request ID. The histories judge it through the two rules the refused-GET histories of
//! `histories/refused.rs` judge for a pressure refusal, with that file's `judge_row`: "a settled GET's
//! row held an admitted request" and "a refused GET's wire identity stayed unsettled" of
//! `narrate/rules.rs`.
//!
//! Both histories run the single-owner world. Key 1 holds the resident object. The product's client
//! asks for at most its session's window, so a GET above the window comes only from a peer of another
//! build: the script sends that peer's frames. Each frame is the header of the GET the scene's setup
//! issued for client 1, renamed to the next generation of that GET's wire slot and to key 1, at a
//! sequence above every frame the client sent, sealed under client 1's key. No client holds a request
//! of that identity, and the client drops every answer that names it.
//!
//! - `gr1-get-refused-for-its-grant`: once the owner ended the setup's GETs, the script sends a GET
//!   whose grant is the session's window plus one. The premise `REFUSED` forms when the owner counted
//!   one more GET refused `InvalidRequest`. The script then sends the same request ID with a grant
//!   equal to the window, and the premise `TAKEN` forms when the owner's serve core took both frames.
//!   After `QUIET_US` more the step `row` reads the owner's wire slot of the identity. It fails with
//!   the first rule when the slot's watermark is the refused generation and the slot binds a request,
//!   and with the second when the watermark is unset or below that generation. Otherwise the slot
//!   binds no request, which the step marks.
//! - `gr1-get-inside-its-window`: the same steps, but the first GET's grant equals the window. In the
//!   place of `REFUSED` the premise `ADMITTED_FIRST` forms when the owner counted one more GET
//!   admitted. The second frame is then that GET's duplicate. No client acknowledges the admitted GET,
//!   so the owner ends it `TimedOut`, at the wait the frame asked for at the latest; the step `row`
//!   runs `QUIET_US` past that wait and requires the same of the slot.
//!
//! During either history the script alone sends GETs: a scripted history declares no action kind, so
//! the world proposes none, and the plan budgets none.
//!
//! A premise that does not form ends the run unsuccessful under its name.
//!
//! `gr1-get-refused-for-its-grant-judged-as-admitted` is a control: the first history's steps, with the
//! slot handed to the judgment as an owner that admitted the second GET would leave it, bound to a
//! request at the refused generation. It fails with the first rule.
//!
//! `gr1-get-refused-for-its-grant-judged-unsettled` is a control: the first history's steps, with the
//! slot handed to the judgment as a refusal that settled nothing would leave it, its watermark one
//! generation below the refused one and no request bound. It fails with the second rule.
//!
//! Two controls of the answer premises swap them: `gr1-get-inside-its-window-judged-as-refused` runs
//! the sibling's steps with the premise `REFUSED` and ends unsuccessful under it, and
//! `gr1-get-refused-for-its-grant-judged-as-inside` runs the first history's steps with the premise
//! `ADMITTED_FIRST` and ends unsuccessful under it.
//!
//! `gr1-get-refused-for-its-grant-sent-once` is a control of the premise `TAKEN`: the first history's
//! steps, whose script sends no second GET after the refusal. It ends unsuccessful under `TAKEN`, so a
//! run in which the second GET never reached the serve core is not read as a slot that held.

use super::super::super::frame::Header;
use super::super::{OWNER, WAIT_US};
use super::incidents::i9_refresh_ended;
use super::refused::{ADMITTED, Slot, UNBOUND, UNSETTLED, judge_row, quiet};
use super::*;

const ABOVE: &str = "a GET sent with a grant above the session's window";
const INSIDE: &str = "a GET sent with a grant equal to the session's window";
const REFUSED: &str = "the owner refused the first GET";
const ADMITTED_FIRST: &str = "the owner admitted the first GET";
const AGAIN: &str = "the same request ID sent with a grant inside the window";
const TAKEN: &str = "the owner's serve core took both GETs";

/// The client whose session the script's frames name, and its link.
const READER: usize = 1;

/// That client as the owner names it.
const PEER: PeerId = PeerId(1);

/// The owner as the client's session table names it.
const OWNER_PEER: PeerId = PeerId(0);

/// How far above the setup GET's sequence the first frame's lies: more than the frames the client sent
/// since, so the owner has admitted no frame of that sequence.
const SEQUENCE_JUMP: u64 = 1 << 20;

/// The wait each frame asks for, in milliseconds.
const ASK_MS: u32 = (WAIT_US / 1_000) as u32;

/// Microseconds after the owner took both GETs before the first history judges the identity's slot:
/// past the owner's turn that takes them. An owner that admitted the second GET still holds its
/// request then: it ends a GET that no client acknowledges at the wait the frame asked for or once the
/// GET's retries ran out, and both lie past the bound on that turn plus this wait.
const QUIET_US: u64 = 20_000;
const _: () = assert!(CANCEL_BOUND_US + QUIET_US < WAIT_US);
const _: () =
    assert!(CANCEL_BOUND_US + QUIET_US < OWNER.serve.retry_us * OWNER.serve.attempts as u64);

/// What the first step keeps for the later ones.
#[derive(Clone, Copy)]
pub(super) struct Asked {
    /// The first frame's header.
    get: Header,
    /// The session's window.
    window: u32,
    /// GET frames the owner's serve core had taken before the first frame.
    frames: u64,
    /// GETs the owner had refused `InvalidRequest` before it.
    refused: u64,
    /// GETs the owner had admitted before it.
    admitted: u64,
}

fn asked(world: &Mixed<'_, '_, '_>) -> Asked {
    world.history.asked.expect("the first step keeps its frame")
}

/// GETs the owner refused `InvalidRequest` so far.
fn refusals(world: &Mixed<'_, '_, '_>) -> u64 {
    let report = world.scene.owner.serve_report();
    report.refused_of(Status::InvalidRequest)
}

/// GETs the owner admitted so far.
fn admissions(world: &Mixed<'_, '_, '_>) -> u64 {
    world.scene.owner.serve_report().requests
}

/// Sends the first GET: key 1 on the next generation of the setup GET's wire slot, its grant `over`
/// above the session's window. The client's next sequence moves past both of the script's frames, so
/// no frame of the client repeats one. The bounded wait for the owner's answer starts here.
fn ask(world: &mut Mixed<'_, '_, '_>, now: u64, over: u32, witness: &'static str) -> u64 {
    let template = world.scene.template(READER);
    let sessions = world.scene.clients[READER].sessions_mut();
    let window = sessions
        .active(OWNER_PEER)
        .expect("the reader's session is active")
        .caps
        .window;
    let get = Header {
        request: template.request + 1,
        sequence: template.sequence + SEQUENCE_JUMP,
        key: key(1),
        grant: window + over,
        remaining_ms: ASK_MS,
        ..template
    };
    sessions.set_send(OWNER_PEER, get.sequence + 2);
    world.history.asked = Some(Asked {
        get,
        window,
        frames: world.scene.owner.report().get_frames,
        refused: refusals(world),
        admitted: admissions(world),
    });
    world.scene.inject(READER, &get);
    world.history.since = now;
    world.history.wake = Some(now + CANCEL_BOUND_US + 1);
    mark(world, witness)
}

fn ask_above(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    ask(world, now, 1, ABOVE)
}

fn ask_inside(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    ask(world, now, 0, INSIDE)
}

fn answered_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    let before = asked(world);
    refusals(world) > before.refused
        || admissions(world) > before.admitted
        || now > world.history.since + CANCEL_BOUND_US
}

/// The answer premise `witness`, then the second GET: the first frame's request ID at the next
/// sequence, its grant equal to the window. The bounded wait for the owner to take it starts here.
fn again(world: &mut Mixed<'_, '_, '_>, now: u64, formed: bool, witness: &'static str) -> u64 {
    if premised(world, formed, witness) == 0 {
        return 0;
    }
    let first = asked(world);
    let second = Header {
        sequence: first.get.sequence + 1,
        grant: first.window,
        ..first.get
    };
    world.scene.inject(READER, &second);
    world.history.since = now;
    world.history.wake = Some(now + CANCEL_BOUND_US + 1);
    mark(world, AGAIN)
}

fn refused_then_again(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let refused = refusals(world) > asked(world).refused;
    again(world, now, refused, REFUSED)
}

fn admitted_then_again(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let admitted = admissions(world) > asked(world).admitted;
    again(world, now, admitted, ADMITTED_FIRST)
}

/// A control of the premise TAKEN: the first history's answer premise, and no second GET. The bounded
/// wait of the next step starts here, as it does behind a second GET.
fn refused_then_silent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let refused = refusals(world) > asked(world).refused;
    world.history.since = now;
    world.history.wake = Some(now + CANCEL_BOUND_US + 1);
    premised(world, refused, REFUSED)
}

/// GET frames the owner's serve core took since the first step.
fn taken(world: &Mixed<'_, '_, '_>) -> u64 {
    world.scene.owner.report().get_frames - asked(world).frames
}

fn both_taken_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    taken(world) >= 2 || now > world.history.since + CANCEL_BOUND_US
}

/// The premise TAKEN: the owner's serve core took both of the script's GETs. The history then waits
/// `wait_us` before it judges the slot.
fn both_taken(world: &mut Mixed<'_, '_, '_>, now: u64, wait_us: u64) -> u64 {
    world.history.deadline = now + wait_us;
    world.history.wake = Some(world.history.deadline + 1);
    let both = taken(world) >= 2;
    premised(world, both, TAKEN)
}

fn taken_then_quiet(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    both_taken(world, now, QUIET_US)
}

/// The sibling's wait: past the wait its admitted GET asked for, at which the owner ends it.
fn taken_then_outwaited(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    both_taken(world, now, WAIT_US + QUIET_US)
}

/// The wire identity of the script's GETs and the owner's slot of it.
fn asked_slot(world: &Mixed<'_, '_, '_>) -> (RequestId, Slot) {
    let wire = RequestId::from_wire(asked(world).get.request);
    let slot = world
        .scene
        .owner
        .request_slot(PEER, wire.slot())
        .unwrap_or_default();
    (wire, slot)
}

fn row(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (wire, slot) = asked_slot(world);
    judge_row(world, wire, &slot, false)
}

/// A control: the slot is judged bound to a request at the refused generation, as an owner that
/// admitted the second GET would leave it.
fn row_admitted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (wire, slot) = asked_slot(world);
    let bound = Slot {
        watermark: Some(wire.generation()),
        active: Some(wire),
        ..slot
    };
    judge_row(world, wire, &bound, false)
}

/// A control: the slot is judged with its watermark one generation below the refused one and no
/// request bound, as a refusal that settled nothing would leave it.
fn row_unsettled(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (wire, slot) = asked_slot(world);
    let unsettled = Slot {
        watermark: wire.generation().checked_sub(1),
        active: None,
        ..slot
    };
    judge_row(world, wire, &unsettled, false)
}

const REFUSED_STEPS: [Step; 5] = [
    step("first-get", i9_refresh_ended, ask_above),
    step("first-answer", answered_or_late, refused_then_again),
    step("second-taken", both_taken_or_late, taken_then_quiet),
    step("row", quiet, row),
    JUDGE,
];

const INSIDE_STEPS: [Step; 5] = replaced(
    replaced(
        replaced(
            REFUSED_STEPS,
            "first-get",
            step("first-get", i9_refresh_ended, ask_inside),
        ),
        "first-answer",
        step("first-answer", answered_or_late, admitted_then_again),
    ),
    "second-taken",
    step("second-taken", both_taken_or_late, taken_then_outwaited),
);

const JUDGED_AS_ADMITTED: [Step; 5] = replaced(
    REFUSED_STEPS,
    "row",
    step("row-admitted", quiet, row_admitted),
);

const JUDGED_UNSETTLED: [Step; 5] = replaced(
    REFUSED_STEPS,
    "row",
    step("row-unsettled", quiet, row_unsettled),
);

/// A control of the premise REFUSED: the sibling's steps, whose first GET the owner admits, with the
/// first history's answer premise.
const JUDGED_AS_REFUSED: [Step; 5] = replaced(
    INSIDE_STEPS,
    "first-answer",
    step("first-answer-refused", answered_or_late, refused_then_again),
);

/// A control of the premise ADMITTED_FIRST: the first history's steps, whose first GET the owner
/// refuses, with the sibling's answer premise.
const JUDGED_AS_INSIDE: [Step; 5] = replaced(
    REFUSED_STEPS,
    "first-answer",
    step(
        "first-answer-admitted",
        answered_or_late,
        admitted_then_again,
    ),
);

/// A control of the premise TAKEN: the first history's steps without its second GET.
const SENT_ONCE: [Step; 5] = replaced(
    REFUSED_STEPS,
    "first-answer",
    step("first-answer-alone", answered_or_late, refused_then_silent),
);

const REFUSED_WITNESSES: &[&str] = &[ABOVE, REFUSED, AGAIN, TAKEN, UNBOUND];

const INSIDE_WITNESSES: &[&str] = &[INSIDE, ADMITTED_FIRST, AGAIN, TAKEN, UNBOUND];

/// The marks of the sibling's steps up to the swapped premise.
const JUDGED_AS_REFUSED_WITNESSES: &[&str] = &[INSIDE, REFUSED];

/// The marks of the first history's steps up to the swapped premise.
const JUDGED_AS_INSIDE_WITNESSES: &[&str] = &[ABOVE, ADMITTED_FIRST];

/// The marks of the first history's steps up to the premise its one GET leaves unformed.
const SENT_ONCE_WITNESSES: &[&str] = &[ABOVE, REFUSED, TAKEN];

const JUDGED: &[Obligation] = &[Obligation::Resources];

pub(super) const GRANT_REFUSED: [History; 7] = [
    getting(
        history(
            "gr1-get-refused-for-its-grant",
            &REFUSED_STEPS,
            REFUSED_WITNESSES,
            JUDGED,
            Expect::Pass,
        ),
        [0, 0],
    ),
    getting(
        history(
            "gr1-get-inside-its-window",
            &INSIDE_STEPS,
            INSIDE_WITNESSES,
            JUDGED,
            Expect::Pass,
        ),
        [0, 0],
    ),
    control(
        getting(
            history(
                "gr1-get-refused-for-its-grant-judged-as-admitted",
                &JUDGED_AS_ADMITTED,
                REFUSED_WITNESSES,
                JUDGED,
                Expect::Violation(Obligation::Resources, ADMITTED),
            ),
            [0, 0],
        ),
        &[REFUSED, TAKEN],
    ),
    control(
        getting(
            history(
                "gr1-get-refused-for-its-grant-judged-unsettled",
                &JUDGED_UNSETTLED,
                REFUSED_WITNESSES,
                JUDGED,
                Expect::Violation(Obligation::Resources, UNSETTLED),
            ),
            [0, 0],
        ),
        &[REFUSED, TAKEN],
    ),
    control(
        getting(
            history(
                "gr1-get-inside-its-window-judged-as-refused",
                &JUDGED_AS_REFUSED,
                JUDGED_AS_REFUSED_WITNESSES,
                JUDGED,
                Expect::Unsuccessful(REFUSED),
            ),
            [0, 0],
        ),
        &[INSIDE],
    ),
    control(
        getting(
            history(
                "gr1-get-refused-for-its-grant-judged-as-inside",
                &JUDGED_AS_INSIDE,
                JUDGED_AS_INSIDE_WITNESSES,
                JUDGED,
                Expect::Unsuccessful(ADMITTED_FIRST),
            ),
            [0, 0],
        ),
        &[ABOVE],
    ),
    control(
        getting(
            history(
                "gr1-get-refused-for-its-grant-sent-once",
                &SENT_ONCE,
                SENT_ONCE_WITNESSES,
                JUDGED,
                Expect::Unsuccessful(TAKEN),
            ),
            [0, 0],
        ),
        &[REFUSED],
    ),
];

#[cfg(test)]
mod tests {
    use super::super::tests::{ROOTS, ends_as_declared_at, first_failure};
    use super::GRANT_REFUSED;

    /// Each history of the family records the first failure it declares under the sibling families'
    /// pinned roots, a control its named rule or premise, ends as it declares there, and its bundle
    /// replays equal.
    #[test]
    fn the_grant_refused_family_ends_as_declared_under_pinned_roots() {
        for history in &GRANT_REFUSED {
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
