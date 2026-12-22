//! A PUT receipt base counts only the leading fragments the owner received: it is the number of
//! leading fragments the owner holds, so it stays below a fragment the owner never received
//! whatever arrived after it. The owner advances the base in `PutCore::data` (`net/put.rs`) and the
//! client reads it from the owner's ACK (`Client::put_receipt`).
//!
//! Two tests, each one upload of three fragments on a scene whose links lose nothing:
//!
//! - `a_fragment_ahead_of_a_missing_one_leaves_the_base_below_it`: the client supplies fragment 1
//!   alone. The scene turns until the owner validated fragment 1 and a later poll of the client took
//!   the owner's PUT ACK of the upload; only then the client supplies fragments 0 and 2, and the
//!   upload runs to its end. The client's receipt base must be 0 while fragment 0 is missing.
//! - `fragments_in_order_raise_the_base_one_by_one`: the sibling. The same steps with fragment 0
//!   supplied first, then 1 and 2. Here the owner's reply to the first fragment must raise the client's
//!   base to 1, which also shows that the wait both tests make is long enough to see an ACK applied.
//!
//! The judgment is `overcount`, made after every turn and before the turn is recorded: the receipt base
//! the client holds against the leading run of fragments in the owner's own validation record. Both
//! tests then require the upload `Published` and `oracle::check` passing with Resources activated over
//! the rows `Attempt::observe` recorded, one observation after each turn.
//!
//! A turn here is the turn `adapters::drive` makes, one client poll and one controller round, with the
//! link toward the client read before and after the poll, so that a test can tell when the poll took a
//! PUT ACK of the upload and dropped no datagram.
//!
//! Each test decides what it saw into plain values inside the scene, lets the scene's fixtures go, and
//! asserts afterwards, premises apart from judgments, so a failure ends in the test's own result line.

use crate::oracle::{Label, Obligation, Recorder, check};
use crate::sim::round::Actor;
use crate::storage::Crc32c;

use super::adapters::{Attempt, FRAGMENT, LEN, owner_validated, tenures};
use super::frame::{Kind, parse};
use super::owner_tests::PRINCIPALS;
use super::put_tests::{Scene, scene};
use super::upload::UploadOutcome;

/// The key name and label of the upload.
const NAME: u8 = 6;
const LABEL: Label = Label(1);

/// Fragments of the upload's object.
const COUNT: u32 = LEN.div_ceil(FRAGMENT as u64) as u32;

/// Turns a step of a test may wait for the owner or the client: far more than one exchange takes on
/// a link that loses nothing.
const SETTLE_TURNS: u64 = 400;
/// Turns the whole upload gets once every fragment is supplied.
const RUN_TURNS: u64 = 600;

const READY: &str = "the client holds the owner's READY with a grant over every fragment";
const FIRST: &str = "the client took the first fragment of the test's order";
const ANSWERED: &str = "the owner validated that fragment and a later poll of the client took the \
     owner's PUT ACK of the upload and dropped nothing";
const REST: &str = "the client took the other two fragments";

/// What a test saw, decided while the scene held its fixtures and judged after it let them go.
#[derive(Debug, Default)]
struct Seen {
    /// The premises that formed, by name, in the order the test reached them.
    formed: Vec<&'static str>,
    /// The first receipt whose base passed the leading fragments the owner had validated: the base
    /// the client held, and that leading run.
    overcount: Option<(u32, u32)>,
    /// The client's receipt base once it had polled the owner's reply to the first fragment.
    answered_base: Option<u32>,
    /// The outcome the client decided.
    outcome: Option<UploadOutcome>,
    /// Whether the oracle passed the recorded rows with Resources activated, and its verdict in words.
    oracle: Option<(bool, String)>,
}

impl Seen {
    #[unit_fixture]
    /// Records the premise `name` when `formed`, and says whether the test goes on.
    fn premise(&mut self, formed: bool, name: &'static str) -> bool {
        if formed {
            self.formed.push(name);
        }
        formed
    }

    #[unit_fixture]
    /// Fails the test under the first of `wanted` that did not form.
    fn require(&self, wanted: &[&'static str]) {
        for name in wanted {
            assert!(
                self.formed.contains(name),
                "premise not formed: {name}; formed {:?}",
                self.formed
            );
        }
    }
}

/// One turn of the scene with client 0 polled first, as `adapters::drive` turns it. Returns whether
/// that poll took a PUT ACK of the upload off the link and dropped no datagram: its report counts no
/// drop, and fewer PUT ACKs that carry the upload's wire request `wire` are in flight toward the
/// client after the poll than before it. With no `wire`, no datagram is such an ACK.
fn turn(scene: &mut Scene<'_, '_>, wire: Option<u64>) -> bool {
    let crc = Crc32c::detect();
    let mut took = false;
    scene.turn_with(&mut [(Actor::Client(0), &mut |clients, nets, now| {
        let acks = || {
            let mut count = 0;
            nets[0].borrow_mut().retain(0, |bytes| {
                count += u32::from(parse(crc, bytes, false).is_ok_and(|frame| {
                    let header = frame.header();
                    header.kind == Kind::PutAck && Some(header.request) == wire
                }));
                true
            });
            count
        };
        let before = acks();
        let report = clients[0].poll(now);
        took = report.dropped == 0 && acks() < before;
    })]);
    took
}

/// The fragments of the attempt the owner validated so far, in the order it validated them.
fn validated(scene: &Scene<'_, '_>, attempt: &Attempt<'_>) -> Vec<u32> {
    attempt.serial.map_or_else(Vec::new, |serial| {
        owner_validated(scene, (NAME, serial), 0).0
    })
}

/// The length of the run of fragments from 0 that `indexes` holds.
fn leading(indexes: &[u32]) -> u32 {
    (0..).find(|index| !indexes.contains(index)).unwrap_or(0)
}

/// Turns the scene once, judges the receipt the client then holds, and records the turn. Returns
/// whether the client's poll took a PUT ACK of the upload and dropped nothing, or `None` once the
/// receipt's base passed the leading fragments the owner validated: the breach is in `seen` and the
/// turn is left unrecorded.
fn step(
    scene: &mut Scene<'_, '_>,
    attempt: &mut Attempt<'_>,
    rec: &mut Recorder,
    seen: &mut Seen,
) -> Option<bool> {
    let wire = scene.clients[0].put_wire(attempt.id);
    let took = turn(scene, wire);
    let held = leading(&validated(scene, attempt));
    if let Some((_, base, _)) = scene.clients[0].put_receipt(attempt.id)
        && base > held
    {
        seen.overcount = Some((base, held));
        return None;
    }
    attempt.observe(scene, rec);
    Some(took)
}

#[unit_fixture]
/// Uploads the object with its fragments supplied in `order`: the first alone, the other two once
/// the client polled the owner's reply to it.
fn upload_in(order: [u32; 3]) -> Seen {
    let mut seen = Seen::default();
    scene(&PRINCIPALS, |mut scene| {
        let mut rec = Recorder::new(1);
        let mut slots = tenures(&scene);
        let mut attempt = Attempt::begin(&mut scene, &mut rec, (NAME, LABEL), LEN, &mut slots);
        for _ in 0..SETTLE_TURNS {
            if attempt.ready {
                break;
            }
            if step(&mut scene, &mut attempt, &mut rec, &mut seen).is_none() {
                return;
            }
        }
        let granted = attempt.ready && attempt.receipt.1 >= COUNT;
        if !seen.premise(granted, READY) {
            return;
        }
        let first = order[0];
        let took = attempt.supply(&mut scene, &mut rec, first);
        if !seen.premise(took, FIRST) {
            return;
        }
        // The owner's ACK follows its validation, so only a PUT ACK of the upload that the client's
        // poll takes in a turn after the validation was seen counts as the reply to that fragment.
        let (mut reached, mut answered) = (false, false);
        for _ in 0..SETTLE_TURNS {
            let Some(took) = step(&mut scene, &mut attempt, &mut rec, &mut seen) else {
                return;
            };
            if reached && took {
                answered = true;
                break;
            }
            reached = reached || validated(&scene, &attempt).contains(&first);
        }
        if !seen.premise(answered, ANSWERED) {
            return;
        }
        seen.answered_base = scene.clients[0]
            .put_receipt(attempt.id)
            .map(|(_, base, _)| base);
        let took = order[1..]
            .iter()
            .all(|&index| attempt.supply(&mut scene, &mut rec, index));
        if !seen.premise(took, REST) {
            return;
        }
        for _ in 0..RUN_TURNS {
            if step(&mut scene, &mut attempt, &mut rec, &mut seen).is_none() {
                return;
            }
            if attempt.outcome.is_some() && attempt.slots.iter().all(Option::is_none) {
                break;
            }
        }
        seen.outcome = attempt.outcome;
        let verdict = check(&rec.finish());
        seen.oracle = Some((
            verdict.satisfies(&[Obligation::Resources]),
            format!("{verdict:?}"),
        ));
    });
    seen
}

#[unit_fixture]
/// The judgments both tests share, after `seen`'s premises: no receipt passed what the owner held,
/// the reply to the first fragment left the client's base at `answered_base`, the upload published,
/// and the oracle passed the recorded rows with Resources activated.
fn judge(seen: &Seen, answered_base: u32) {
    seen.require(&[READY, FIRST]);
    assert_eq!(
        seen.overcount, None,
        "a receipt base counted fragments never received: (the base the client held, the \
         leading fragments the owner had validated)"
    );
    seen.require(&[ANSWERED, REST]);
    assert_eq!(
        seen.answered_base,
        Some(answered_base),
        "the receipt base after the owner's reply to the first fragment supplied"
    );
    assert_eq!(
        seen.outcome,
        Some(UploadOutcome::Published),
        "the upload ends Published once every fragment is supplied"
    );
    let (passed, verdict) = seen.oracle.clone().unwrap_or_default();
    assert!(
        passed,
        "the oracle passes the recorded upload with Resources activated: {verdict}"
    );
}

/// Fragment 1 arrives while fragment 0 is missing: the owner holds it and counts nothing, so the
/// client's receipt base stays 0 until fragment 0 arrives.
#[test]
fn a_fragment_ahead_of_a_missing_one_leaves_the_base_below_it() {
    let seen = upload_in([1, 0, 2]);
    judge(&seen, 0);
}

/// The same upload with its fragments in order: the owner's reply to fragment 0 raises the client's
/// receipt base to 1.
#[test]
fn fragments_in_order_raise_the_base_one_by_one() {
    let seen = upload_in([0, 1, 2]);
    judge(&seen, 1);
}
