//! `supply` in every phase of an upload before READY.
//!
//! Input before READY copies nothing.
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

#[unit_fixture]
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

#[unit_fixture]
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
