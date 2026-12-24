//! `supply` in every phase of an upload before READY.
//!
//! Input before READY copies nothing, for an upload whose caller did not ask it to send ahead; the
//! cases behind [`sent`] hold one that asked.
//!
//! The scenario drives one upload core over a client namespace with no network. The upload is a
//! three-fragment object, and the core has three source slots, so every fragment has a free slot in
//! every phase. The upload passes through its phases in order, and in each one the scenario supplies
//! right-length fragments and records what that showed: the result of each `supply`, the fragments the
//! source slots hold right after, the kinds of the control frames the next tick and poll stage, and the
//! fragments the DATA round after them stages (`UploadCore::data`, which the client runs in every poll).
//!
//! - Before READY: BEGIN unsent, BEGIN unanswered, after AUTHORITY, after `prepare` fixed the shape with
//!   its PREPARE unsent, PREPARE unanswered, PREPARE due for its resend, and PREPARE resent and still
//!   unanswered. Before `prepare` the upload has no shape, so only fragment 0 at the full fragment length
//!   is supplied; from `prepare` on every fragment is supplied at its own length. Every `supply` returns
//!   `NotReady`, no slot holds a fragment, the polls stage BEGIN and PREPARE alone, and the DATA round
//!   stages nothing.
//! - After READY the same calls return each fragment's length, the slots hold the three fragments, and
//!   the DATA round stages the three.
//! - The counterpart plays the same phases and supplies nothing before READY. It shows the same frames in
//!   every phase and the same supplies, slots and DATA after READY, so the refused supplies left nothing
//!   behind.
//! - Sending ahead ([`UploadCore::send_ahead`]): the plays of [`sent`] prepare an upload of whole
//!   fragments under the session's window of four, with or without the call, supply every fragment and
//!   then take scripted replies at scripted times. They show that the fragments below the expected
//!   grant leave beside the PREPARE and beside its resend, that a READY no ACK follows resends them one
//!   answer time later and an ACK that passes some of them resends the rest so, that a READY with a
//!   narrower grant holds the fragments past it for the ACK that grants them, and that an ACK ahead of
//!   the READY stands for it, each beside the upload that did not ask or the reply that changes the
//!   reading.
//!
//! Each test gathers its observations into plain values inside `played`, which drops the core, the
//! namespace and the arena before it returns, and asserts afterwards, so a failed check ends in libtest's
//! `FAILED` line.

use crate::storage::owner_fixture::arena;
use crate::storage::{CacheVersion, EngineBudget};

use super::client_namespace::ClientRequests;
use super::datagram::PeerId;
use super::fetch::Releases;
use super::frame::{Header, Kind};
use super::memory::sources;
use super::owner_tests::{key, payload};
use super::requests::{RequestId, RequestTable};
use super::serve::{Manifest, header, manifest_header};
use super::session::{Admitted, Caps};
use super::upload::{SupplyRefused, UploadConfig, UploadCore};

/// The session the upload is admitted under.
const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 1,
    caps: Caps {
        slots: 4,
        window: 4,
    },
};

/// The interval after which an unanswered BEGIN or PREPARE is resent.
const RETRY_US: u64 = 1_000;
/// A whole fragment's bytes.
const FRAGMENT: usize = 8192;
/// The object: two whole fragments and a third that is 100 bytes short.
const OBJECT_LEN: usize = 3 * FRAGMENT - 100;
/// The lengths of the object's three fragments.
const LENGTHS: [usize; 3] = [FRAGMENT, FRAGMENT, FRAGMENT - 100];
/// The time-to-live the PREPARE names.
const TTL_MS: u32 = 60_000;

/// When each step of the scenario happens, in microseconds.
const BEGIN_SENT: u64 = 0;
const BEGIN_UNANSWERED: u64 = 5;
const AUTHORITY: u64 = 10;
const AFTER_AUTHORITY: u64 = 15;
const PREPARE_SENT: u64 = 20;
const PREPARE_UNANSWERED: u64 = 25;
const PREPARE_RESENT: u64 = PREPARE_SENT + RETRY_US;
const RESEND_UNANSWERED: u64 = PREPARE_RESENT + 5;
const READY: u64 = PREPARE_RESENT + 10;
const AFTER_READY: u64 = PREPARE_RESENT + 20;

/// What one phase showed.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    phase: &'static str,
    /// Whether the step that opened the phase succeeded, for the phases a step opens: the core took the
    /// reply, or `prepare` fixed the shape.
    opened: Option<bool>,
    /// The fragment index and the result of each `supply` made in the phase, in call order.
    supplied: Vec<(u32, Result<usize, SupplyRefused>)>,
    /// For each source slot that holds a fragment right after those calls: the index of the object's
    /// fragment whose bytes it holds, or `None` when its bytes are no fragment's; sorted.
    held: Vec<Option<usize>>,
    /// The kinds of the control frames the phase's tick and poll staged, after the calls.
    staged: Vec<Kind>,
    /// The fragment indices of the PUT DATA frames the phase's DATA round staged, after the poll.
    data: Vec<u32>,
}

/// A reply to upload `id` of `kind`, carrying the prepared manifest as the owner's READY does.
fn reply(
    id: RequestId,
    requests: &ClientRequests<'_>,
    kind: Kind,
    edit: impl FnOnce(&mut Header),
) -> Header {
    let upload = requests.upload(id).expect("the live upload");
    let (wire, key) = (upload.wire(), upload.key());
    let mut reply = match upload.prepared() {
        Some((metadata_len, body_len)) => {
            let manifest = Manifest {
                allocation: 5,
                metadata_len,
                body_len,
            };
            manifest_header(kind, wire, key, &manifest)
        }
        None => Header {
            allocation: 5,
            ..header(kind, wire, key)
        },
    };
    edit(&mut reply);
    reply
}

/// The byte range of fragment `index` of the object.
fn fragment(index: usize) -> std::ops::Range<usize> {
    let start = index * FRAGMENT;
    start..start + LENGTHS[index]
}

/// Plays the upload through its phases and returns what each showed. With `early`, every phase before
/// READY supplies its fragments; without it, only the phase after READY does.
fn played(early: bool) -> Vec<Seen> {
    let object = payload(OBJECT_LEN, 30);
    let shared = arena(3);
    let mut budget = EngineBudget::new(1 << 20);
    let slots = sources(&shared, 3, &mut budget).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let config = UploadConfig {
        retry_us: RETRY_US,
        attempts: 3,
    };
    let mut core = UploadCore::new(config, slots, &mut requests, &mut budget).unwrap();
    let id = core
        .put(
            &mut requests,
            SESSION,
            key(6),
            CacheVersion(0),
            BEGIN_SENT,
            1_000_000,
        )
        .unwrap();

    let mut seen = Vec::new();
    // One phase: the supplies of `indices` when `supplies` holds, the slots right after them, then one
    // tick, one poll and one DATA round at `now_us`.
    let mut observe = |core: &mut UploadCore<'_>,
                       requests: &mut ClientRequests<'_>,
                       phase: &'static str,
                       opened: Option<bool>,
                       (supplies, indices): (bool, &[usize]),
                       now_us: u64| {
        let supplied = indices
            .iter()
            .filter(|_| supplies)
            .map(|&index| {
                let result = core.supply(requests, id, index as u32, &object[fragment(index)]);
                (index as u32, result)
            })
            .collect();
        let mut held: Vec<Option<usize>> = core
            .slots()
            .iter()
            .filter_map(|slot| slot.piece())
            .map(|piece| {
                (0..LENGTHS.len()).find(|&index| piece.bytes() == &object[fragment(index)])
            })
            .collect();
        held.sort();
        core.tick(requests, now_us);
        let mut staged = Vec::new();
        core.poll(requests, now_us, 8, |_, header| {
            staged.push(header.kind);
            true
        });
        let mut data = Vec::new();
        core.data(requests, 8, |_, header, _, _| {
            data.push(header.index);
            true
        });
        seen.push(Seen {
            phase,
            opened,
            supplied,
            held,
            staged,
            data,
        });
    };

    // Before `prepare` the upload has no shape; fragment 0 at the full fragment length is the input.
    let unshaped = (early, &[0][..]);
    let shaped = (early, &[0, 1, 2][..]);
    observe(
        &mut core,
        &mut requests,
        "BEGIN unsent",
        None,
        unshaped,
        BEGIN_SENT,
    );
    observe(
        &mut core,
        &mut requests,
        "BEGIN unanswered",
        None,
        unshaped,
        BEGIN_UNANSWERED,
    );
    let authority = reply(id, &requests, Kind::PutAuthority, |_| {});
    let taken = core.receive(&mut requests, SESSION, &authority, AUTHORITY);
    observe(
        &mut core,
        &mut requests,
        "after AUTHORITY",
        Some(taken),
        unshaped,
        AFTER_AUTHORITY,
    );
    let prepared = core.prepare(&mut requests, id, 0, OBJECT_LEN as u32, TTL_MS);
    observe(
        &mut core,
        &mut requests,
        "PREPARE unsent",
        Some(prepared.is_ok()),
        shaped,
        PREPARE_SENT,
    );
    observe(
        &mut core,
        &mut requests,
        "PREPARE unanswered",
        None,
        shaped,
        PREPARE_UNANSWERED,
    );
    observe(
        &mut core,
        &mut requests,
        "PREPARE due again",
        None,
        shaped,
        PREPARE_RESENT,
    );
    observe(
        &mut core,
        &mut requests,
        "PREPARE resent",
        None,
        shaped,
        RESEND_UNANSWERED,
    );
    let ready = reply(id, &requests, Kind::PutReady, |reply| reply.grant = 64);
    let taken = core.receive(&mut requests, SESSION, &ready, READY);
    observe(
        &mut core,
        &mut requests,
        "after READY",
        Some(taken),
        (true, &[0, 1, 2]),
        AFTER_READY,
    );
    seen
}

/// One phase before READY as it must read: its name, the opening step's flag, the fragments it supplies
/// and the control frames its poll stages.
type Expected = (&'static str, Option<bool>, &'static [u32], &'static [Kind]);

/// The phases before READY as they must read: each with the opening step's flag and the staged control
/// frames listed here, every supply refused `NotReady` when `early`, no slot holding a fragment, and no
/// DATA staged.
fn before_ready(early: bool) -> Vec<Seen> {
    let phases: [Expected; 7] = [
        ("BEGIN unsent", None, &[0], &[Kind::PutBegin]),
        ("BEGIN unanswered", None, &[0], &[]),
        ("after AUTHORITY", Some(true), &[0], &[]),
        (
            "PREPARE unsent",
            Some(true),
            &[0, 1, 2],
            &[Kind::PutPrepare],
        ),
        ("PREPARE unanswered", None, &[0, 1, 2], &[]),
        ("PREPARE due again", None, &[0, 1, 2], &[Kind::PutPrepare]),
        ("PREPARE resent", None, &[0, 1, 2], &[]),
    ];
    phases
        .into_iter()
        .map(|(phase, opened, indices, staged)| Seen {
            phase,
            opened,
            supplied: indices
                .iter()
                .filter(|_| early)
                .map(|&index| (index, Err(SupplyRefused::NotReady)))
                .collect(),
            held: Vec::new(),
            staged: staged.to_vec(),
            data: Vec::new(),
        })
        .collect()
}

/// The phase after READY as it must read: each fragment supplied at its length, the three slots holding
/// the three fragments, no control frame due, and the three fragments' DATA staged in order.
fn after_ready() -> Seen {
    Seen {
        phase: "after READY",
        opened: Some(true),
        supplied: vec![
            (0, Ok(LENGTHS[0])),
            (1, Ok(LENGTHS[1])),
            (2, Ok(LENGTHS[2])),
        ],
        held: vec![Some(0), Some(1), Some(2)],
        staged: Vec::new(),
        data: vec![0, 1, 2],
    }
}

/// Fragments of the right length supplied in each phase before READY are refused `NotReady` and reach no
/// source slot, and no DATA leaves; after READY the same calls return the fragments' lengths, the slots
/// hold their bytes and their DATA leaves.
#[test]
fn a_fragment_supplied_in_any_phase_before_ready_is_refused_and_reaches_no_source_slot() {
    let seen = played(true);
    let (last, before) = seen.split_last().expect("the phases");
    assert_eq!(
        before,
        before_ready(true),
        "input before READY copies nothing"
    );
    assert_eq!(
        last,
        &after_ready(),
        "after READY the same supplies are taken"
    );
}

/// The counterpart: the same phases with nothing supplied before READY read the same in every phase, frame
/// for frame, and after READY the supplies, the slots and the DATA are those of the upload whose early
/// supplies were refused.
#[test]
fn an_upload_that_supplies_only_after_ready_reads_the_same_in_every_phase() {
    let seen = played(false);
    let (last, before) = seen.split_last().expect("the phases");
    assert_eq!(
        before,
        before_ready(false),
        "the phases before READY without input"
    );
    assert_eq!(
        last,
        &after_ready(),
        "the supplies after READY without earlier input"
    );
}

/// One input of a play behind `prepare`: its time, and the owner's reply taken there, by kind, receipt
/// base and grant, or none.
type Input = (u64, Option<(Kind, u32, u32)>);

/// What an upload showed behind one input: whether the core took the input's reply, the control frames
/// the tick and the poll behind it staged, the fragments the DATA round behind them staged, and the
/// receipt base and the grant the core then held for the upload.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    took: Option<bool>,
    staged: Vec<Kind>,
    data: Vec<u32>,
    base: u32,
    grant: u32,
}

/// [`Shown`] from its five members in order.
fn shown(took: Option<bool>, staged: &[Kind], data: &[u32], base: u32, grant: u32) -> Shown {
    Shown {
        took,
        staged: staged.to_vec(),
        data: data.to_vec(),
        base,
        grant,
    }
}

/// Plays an upload of `fragments` whole fragments, with a source slot for each, under [`SESSION`] and
/// its window of four: BEGIN sent at [`BEGIN_SENT`], AUTHORITY taken at [`AUTHORITY`], then `prepare`,
/// with `ahead` the call of `send_ahead`, and a supply of every fragment in order. With `resent` the
/// BEGIN goes out a second time at its retry and the AUTHORITY comes [`AUTHORITY`] behind that. Returns
/// each supply's result and what each of `inputs` showed.
fn sent(
    fragments: u32,
    ahead: bool,
    resent: bool,
    inputs: &[Input],
) -> (Vec<Result<usize, SupplyRefused>>, Vec<Shown>) {
    let object = payload(fragments as usize * FRAGMENT, 31);
    let shared = arena(fragments);
    let mut budget = EngineBudget::new(1 << 20);
    let slots = sources(&shared, fragments, &mut budget).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let config = UploadConfig {
        retry_us: RETRY_US,
        attempts: 3,
    };
    let mut core = UploadCore::new(config, slots, &mut requests, &mut budget).unwrap();
    let id = core
        .put(
            &mut requests,
            SESSION,
            key(7),
            CacheVersion(0),
            BEGIN_SENT,
            1_000_000,
        )
        .unwrap();
    core.poll(&mut requests, BEGIN_SENT, 8, |_, _| true);
    let authority_at = if resent {
        core.tick(&mut requests, BEGIN_SENT + RETRY_US);
        core.poll(&mut requests, BEGIN_SENT + RETRY_US, 8, |_, _| true);
        BEGIN_SENT + RETRY_US + AUTHORITY
    } else {
        AUTHORITY
    };
    let authority = reply(id, &requests, Kind::PutAuthority, |_| {});
    assert!(
        core.receive(&mut requests, SESSION, &authority, authority_at),
        "premise: the AUTHORITY is taken"
    );
    core.prepare(&mut requests, id, 0, object.len() as u32, TTL_MS)
        .expect("premise: the upload takes its lengths behind the AUTHORITY");
    if ahead {
        assert!(
            core.send_ahead(&mut requests, id),
            "premise: a prepared upload takes the call"
        );
    }
    let supplied = (0..fragments)
        .map(|index| {
            let at = index as usize * FRAGMENT;
            core.supply(&mut requests, id, index, &object[at..at + FRAGMENT])
        })
        .collect();
    let mut seen = Vec::new();
    for &(now_us, input) in inputs {
        let took = input.map(|(kind, base, grant)| {
            let frame = reply(id, &requests, kind, |reply| {
                reply.index = base;
                reply.grant = grant;
            });
            core.receive(&mut requests, SESSION, &frame, now_us)
        });
        core.tick(&mut requests, now_us);
        let mut staged = Vec::new();
        core.poll(&mut requests, now_us, 8, |_, header| {
            staged.push(header.kind);
            true
        });
        let mut data = Vec::new();
        core.data(&mut requests, 8, |_, header, _, _| {
            data.push(header.index);
            true
        });
        let (_, base, grant) = core.receipt(&requests, id).expect("the live upload");
        seen.push(Shown {
            took,
            staged,
            data,
            base,
            grant,
        });
    }
    (supplied, seen)
}

/// The lengths a taken supply of each of three whole fragments returns.
const TAKEN: [Result<usize, SupplyRefused>; 3] = [Ok(FRAGMENT), Ok(FRAGMENT), Ok(FRAGMENT)];

/// An upload that sends ahead takes its fragments behind `prepare`, and their DATA leaves in the round
/// that stages the PREPARE, behind it, with no READY read; the PREPARE's resend carries them again. The
/// same play without the call supplies nothing and stages the PREPARE alone, twice. A core that staged
/// no DATA ahead of READY for the upload that asked, or some for the one that did not, fails here.
#[test]
fn an_upload_that_sends_ahead_sends_its_data_beside_the_prepare_and_one_that_does_not_sends_none() {
    let inputs = [
        (PREPARE_SENT, None),
        (PREPARE_UNANSWERED, None),
        (PREPARE_RESENT, None),
        (RESEND_UNANSWERED, None),
    ];
    let prepare = [Kind::PutPrepare];
    let (supplied, seen) = sent(3, true, false, &inputs);
    assert_eq!(supplied, TAKEN, "the fragments below the expected grant");
    assert_eq!(
        seen,
        [
            shown(None, &prepare, &[0, 1, 2], 0, 3),
            shown(None, &[], &[], 0, 3),
            shown(None, &prepare, &[0, 1, 2], 0, 3),
            shown(None, &[], &[], 0, 3),
        ],
        "the DATA leaves beside the PREPARE and again beside its resend"
    );
    let (supplied, seen) = sent(3, false, false, &inputs);
    assert_eq!(supplied, [Err(SupplyRefused::NotReady); 3]);
    assert_eq!(
        seen,
        [
            shown(None, &prepare, &[], 0, 0),
            shown(None, &[], &[], 0, 0),
            shown(None, &prepare, &[], 0, 0),
            shown(None, &[], &[], 0, 0),
        ],
        "an upload that did not ask sends its PREPARE alone"
    );
}

/// A READY that finds fragments sent ahead and no receipt past them leaves nothing due for one answer
/// time, the ten microseconds from the BEGIN to its AUTHORITY, and at that time the PREPARE and the
/// fragments are due again: an owner whose attempt was not ready when they reached it dropped them, and
/// its READY says so by the ACK that does not follow. An ACK that passes one of three such fragments
/// keeps the answer time for the other two, which the owner dropped where they reached it ahead of the
/// PREPARE. An ACK that passes every fragment sent ahead restores the retry to `retry_us` behind it.
/// Behind a BEGIN sent twice, whose AUTHORITY names no one send, the answer time is the PREPARE's. A
/// core that waited `retry_us` behind the lone READY, behind the ACK of one fragment or behind a BEGIN
/// sent twice, or that sent again behind the ACK of all four, fails here.
#[test]
fn a_fragment_sent_ahead_that_no_receipt_passed_is_sent_again_one_answer_time_later() {
    let answer_us = AUTHORITY - BEGIN_SENT;
    let prepare = [Kind::PutPrepare];
    let (at, ready) = (PREPARE_UNANSWERED, Some((Kind::PutReady, 0, 3)));
    let lone = [
        (PREPARE_SENT, None),
        (at, ready),
        (at + answer_us - 1, None),
        (at + answer_us, None),
    ];
    let (_, seen) = sent(3, true, false, &lone);
    assert_eq!(
        seen[1..],
        [
            shown(Some(true), &[], &[], 0, 3),
            shown(None, &[], &[], 0, 3),
            shown(None, &prepare, &[0, 1, 2], 0, 3),
        ],
        "one answer time behind a READY with no ACK the fragments leave again"
    );
    let passed_one = [
        (PREPARE_SENT, None),
        (at, ready),
        (at + 1, Some((Kind::PutAck, 1, 3))),
        (at + answer_us, None),
        (at + 1 + answer_us, None),
    ];
    let (_, seen) = sent(3, true, false, &passed_one);
    assert_eq!(
        seen[1..],
        [
            shown(Some(true), &[], &[], 0, 3),
            shown(Some(true), &[], &[], 1, 3),
            shown(None, &[], &[], 1, 3),
            shown(None, &prepare, &[1, 2], 1, 3),
        ],
        "one answer time behind an ACK that passed one fragment of three, the other two leave again"
    );
    let passed_all = [
        (PREPARE_SENT, None),
        (at, Some((Kind::PutReady, 0, 4))),
        (at + 1, Some((Kind::PutAck, 4, 6))),
        (at + 1 + answer_us, None),
        (at + RETRY_US, None),
        (at + 1 + RETRY_US, None),
    ];
    let (_, seen) = sent(6, true, false, &passed_all);
    assert_eq!(
        seen[1..],
        [
            shown(Some(true), &[], &[], 0, 4),
            shown(Some(true), &[], &[], 4, 6),
            shown(None, &[], &[], 4, 6),
            shown(None, &[], &[], 4, 6),
            shown(None, &prepare, &[], 4, 6),
        ],
        "an ACK that passes every fragment sent ahead restores the retry to `retry_us` behind it"
    );
    // A BEGIN sent twice gives no answer time, and the PREPARE's own stands in: it leaves at `at` and
    // its READY comes seven microseconds later.
    let at = BEGIN_SENT + RETRY_US + AUTHORITY + 10;
    let late = [
        (at, None),
        (at + 7, ready),
        (at + 13, None),
        (at + 14, None),
    ];
    let (_, seen) = sent(3, true, true, &late);
    assert_eq!(
        seen,
        [
            shown(None, &prepare, &[0, 1, 2], 0, 3),
            shown(Some(true), &[], &[], 0, 3),
            shown(None, &[], &[], 0, 3),
            shown(None, &prepare, &[0, 1, 2], 0, 3),
        ],
        "behind a BEGIN sent twice the answer time is the PREPARE's, seven microseconds"
    );
}

/// Ahead of READY an upload takes the fragments below the session's window of four and no other, and
/// sends them beside the PREPARE. A READY that grants two leaves fragments 2 and 3 due, to leave once
/// an ACK grants them, and sends none of them again at once. A core that expected the whole fragment
/// count, or that left a fragment the owner dropped for its grant marked as sent, fails here.
#[test]
fn the_expected_grant_is_the_session_s_window_and_a_narrower_ready_holds_the_rest_for_its_ack() {
    let at = PREPARE_UNANSWERED;
    let inputs = [
        (PREPARE_SENT, None),
        (at, Some((Kind::PutReady, 0, 2))),
        (at + 1, Some((Kind::PutAck, 2, 4))),
    ];
    let (supplied, seen) = sent(6, true, false, &inputs);
    let refused = Err(SupplyRefused::NotReady);
    assert_eq!(
        supplied,
        [TAKEN[0], TAKEN[0], TAKEN[0], TAKEN[0], refused, refused],
        "the window's four fragments are taken ahead of READY and the two past it are not"
    );
    assert_eq!(
        seen,
        [
            shown(None, &[Kind::PutPrepare], &[0, 1, 2, 3], 0, 4),
            shown(Some(true), &[], &[], 0, 2),
            shown(Some(true), &[], &[2, 3], 2, 4),
        ],
        "the READY's grant of two holds fragments 2 and 3, and the ACK that grants them sends them"
    );
}

/// An ACK that reaches an upload that sent ahead and still stands in `Prepared` is taken as the READY
/// it follows, with its receipt and its grant, so an upload whose READY the network lost goes on at the
/// ACK of the fragments it sent beside the PREPARE. An upload that sent nothing ahead drops an ACK in
/// `Prepared`. A core that dropped the first ACK, or took the second, fails here.
#[test]
fn an_ack_ahead_of_the_ready_stands_for_it_where_the_upload_sent_ahead() {
    let inputs = [
        (PREPARE_SENT, None),
        (PREPARE_UNANSWERED, Some((Kind::PutAck, 4, 6))),
    ];
    let (_, seen) = sent(6, true, false, &inputs);
    assert_eq!(
        seen[1],
        shown(Some(true), &[], &[], 4, 6),
        "the ACK passes the four fragments sent ahead and grants the rest"
    );
    let (_, seen) = sent(6, false, false, &inputs);
    assert_eq!(
        seen[1],
        shown(Some(false), &[], &[], 0, 0),
        "an upload that sent nothing ahead takes no ACK ahead of its READY"
    );
}
