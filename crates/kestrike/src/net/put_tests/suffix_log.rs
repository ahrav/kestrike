//! What a PUT reads of the tenure's suffix log at its reservation, as the wire and the volume show it. Where the
//! PREPARE's read turns the PUT back, the PREPARE draws the PUT ERROR ahead of any READY, the uploading client ends
//! `Failed` with that status, and the volume submits no payload write for it. The read refuses for one state of the
//! log, a widest record of the PUT's count of extents that would end at or past the tenure's bound; behind it the
//! read gives the journal's room, for which a PUT of one extent waits and a PUT of several extents ends. A required
//! log that never opened, the capacity the log holds and a reserved or certified end below it refuse nothing at the
//! PREPARE by themselves: each leaves the journal short of room. What else the log refuses, it refuses at the shard
//! hold of several extents or at the publication.
//!
//! Each case runs one scene on one thread over the simulated link, device and clock. The scene's volume attaches
//! under its storage's prefix layout, whose delta region holds [`REGION`] blocks, and a case opens the tenure's
//! suffix log under the volume's own pair and that layout, so the volume's delta writer writes each block the case
//! seals. A case builds the log's state through the storage's suffix entry: it opens the log at a start, a reserved
//! end and a floor, seals blocks as a flush does, and raises an end as a store step does. The table of the shard
//! hold at the ends of an open log runs each row on a storage that admits an object of three extents and whose
//! region holds [`WIDE`] blocks.
//!
//! A sealed block leaves the open block empty, so the record of a FILL ends in the block the head names, and the
//! head's place against the log's ends decides what the log answers. At or past the tenure's bound the PREPARE ends
//! `ObjectPressure`. The capacity the log holds, a reserved end and a certified end plus the uncertified allowance
//! refuse nothing there by themselves: the journal's room is read against the lower of the last two, one record of
//! the widest body for each PUT that holds a grant and for the PUT that asks, and that record's last block lies up
//! to [`SPAN`] blocks past the head. So a PUT is granted only while the lower of the two ends lies more than
//! [`SPAN`] blocks past the head, and the reserved end lies at or below the capacity.

use super::super::adapters::{FRAGMENT, drive};
use super::super::fetch::Outcome;
use super::super::frame::{Header, Kind, Status};
use super::super::geometry::FragmentGeometry;
use super::super::owner::OwnerConfig;
use super::super::owner_tests::{OWNER, PRINCIPALS, key, payload};
use super::super::put::{PutConfig, PutReport};
use super::super::upload::UploadOutcome;
use super::{
    Scene, error, escrow, prepare, publish_upload, refusal_parts, request, scene_over,
    three_extent_storage, three_extents,
};
use crate::failover::records::{Suffix, delta_blocks};
use crate::index::ShardIndex;
use crate::storage::checkpoint::SuffixLimits;
use crate::storage::owner_fixture::{
    BODY_CAP, CHUNK_LEN, FIXTURE, INTERPOSE_BEFORE_REVALIDATION, PREFIX_UNITS, PUTS, Shape,
    TestPlatform, grow_prefix, sequence_storage_changed, storage_marked, storage_prefixed_as,
};
use crate::storage::record::Crc32c;
use crate::storage::volume_fixture::prefix_layout;
use crate::storage::{
    CacheVersion, Decision, FillReserveError, Readiness, Storage, SuffixShort, WorkBudget,
};

/// The delta blocks of the scenes' layout: the tenure's bound lies this many blocks past the log's start, as no
/// scene's log turns but the one that ends its ring.
pub(in crate::net) const REGION: u64 = 9;

/// The blocks past the head that the last block of a record of the widest body can lie, worked from the record
/// format: a REPLACE of 2,115 extents holds 57 + 72 + 8 × 2,115 = 17,049 body bytes, and a block holds 3,980
/// payload bytes behind a lead of 10 with a header of 16 for each part, so the body takes four blocks and a part of
/// a fifth from an empty block and reaches into a sixth from a block that is nearly full.
const SPAN: u64 = 5;

/// Limits no case reaches by itself: the open block is sealed by the case alone, the queue and the uncertified
/// allowance hold more blocks than the region, and no block stalls.
pub(in crate::net) const LIMITS: SuffixLimits = SuffixLimits {
    flush_ns: u32::MAX,
    queue_blocks: 64,
    oldest_ns: 1 << 50,
    uncertified: 64,
    rest_ns: 50_000_000,
};

/// Microseconds client 0's upload may wait for the owner, far past the turns a case drives.
const WAIT_US: u64 = 30_000_000;

/// Turns client 0's upload is driven for before the case reads it as undecided.
const TURNS: u64 = 600;

/// Turns in which the owner's service returns what an ended placement held.
const SERVICE_TURNS: u64 = 40;

/// One reply of the owner to peer 1: its kind, and the status of a PUT ERROR.
type Reply = (Kind, Option<Status>);

/// A scene over a storage whose metadata prefix holds a delta region of [`REGION`] blocks, with PUT granted to both
/// peers.
fn log_scene(body: impl FnOnce(Scene<'_, '_>)) {
    scene_over(
        storage_prefixed_as(FIXTURE, CHUNK_LEN),
        OWNER,
        &PRINCIPALS,
        body,
    );
}

/// Opens the tenure's suffix log under `limits` at `start`, with the reserved end `end`, over required history from
/// `floor`, under the pair and the layout of the scene's volume.
pub(in crate::net) fn open(
    scene: &Scene<'_, '_>,
    limits: SuffixLimits,
    ends: (u64, u64),
    floor: u64,
) {
    open_over(scene, REGION, limits, ends, floor);
}

/// [`open`] on a scene whose layout holds a delta region of `region` blocks.
fn open_over(
    scene: &Scene<'_, '_>,
    region: u64,
    limits: SuffixLimits,
    (start, end): (u64, u64),
    floor: u64,
) {
    let layout = prefix_layout(scene.storage);
    assert_eq!(
        delta_blocks(&layout),
        region,
        "premise: the region's blocks"
    );
    let (shard, session) = (scene.storage.attached_pair()).expect("premise: an attached volume");
    let suffix = Suffix {
        session,
        start,
        certified: start,
        end,
    };
    let identity = (Crc32c::detect(), shard);
    let opened = scene
        .storage
        .with_suffix(|log| log.open(identity, (limits, &layout), suffix, floor));
    assert_eq!(opened, Ok(true), "premise: the log opens");
}

/// Seals the open block, as a flush does, and turns the scene until the volume's delta writer wrote every sealed
/// block. Returns the head: the block the next record ends in.
pub(in crate::net) fn seal(scene: &mut Scene<'_, '_>) -> u64 {
    let head =
        (scene.storage.with_suffix(|log| log.seal_cut())).expect("premise: a free capture mutex");
    written(scene, head);
    head
}

/// Turns the scene until the volume's delta writer wrote every block below `head`.
fn written(scene: &mut Scene<'_, '_>, head: u64) {
    for _ in 0..TURNS {
        if scene.storage.with_suffix(|log| log.durable()) == Ok(head) {
            return;
        }
        scene.turns(1);
    }
    panic!("premise: the delta writer writes each sealed block: head {head}");
}

/// Spends `blocks` blocks of the log: each takes one record of another key's removal and is sealed. Returns the
/// head.
fn spend(scene: &mut Scene<'_, '_>, blocks: u64) -> u64 {
    let mut head =
        (scene.storage.with_suffix(|log| log.head())).expect("premise: a free capture mutex");
    for _ in 0..blocks {
        let appended = scene.storage.probe_append(1_000);
        assert!(
            matches!(appended, Some(Ok(_))),
            "premise: the log takes the record: {appended:?}"
        );
        head = seal(scene);
    }
    head
}

/// [`spend`] in no turn of the scene: the owner takes no poll meanwhile and no sealed block is written. Returns the
/// head.
fn spend_unwritten(scene: &Scene<'_, '_>, blocks: u64) -> u64 {
    let mut head =
        (scene.storage.with_suffix(|log| log.head())).expect("premise: a free capture mutex");
    for _ in 0..blocks {
        let appended = scene.storage.probe_append(1_000);
        assert!(
            matches!(appended, Some(Ok(_))),
            "premise: the log takes the record: {appended:?}"
        );
        head = (scene.storage.with_suffix(|log| log.seal_cut()))
            .expect("premise: a free capture mutex");
    }
    head
}

/// What one upload from peer 1 drew: the owner's replies to its PREPARE, its replies to the fragments, which the
/// case sends whatever the PREPARE drew, and the payload write commands the volume submitted meanwhile; with the
/// PREPARE's request, key name, fill serial and body length, from which a case sends that PREPARE again.
#[derive(Debug)]
struct Upload {
    prepared: Vec<Reply>,
    sent: Vec<Reply>,
    writes: u64,
    prepare: (u64, u8, u64, u32),
}

/// The owner's PUT replies to peer 1 since the last read.
fn replies(scene: &mut Scene<'_, '_>) -> Vec<Reply> {
    let replies = scene.replies(1);
    (replies.iter())
        .map(|reply| (reply.kind, error(reply)))
        .collect()
}

/// Uploads `object` under key `name` from peer 1 as request `generation` of its slot.
fn upload(scene: &mut Scene<'_, '_>, generation: u64, name: u8, object: &[u8]) -> Upload {
    upload_taken(scene, generation, name, object, |scene| scene.turns(4))
}

/// [`upload`] whose PREPARE the owner takes in the turns `take` runs.
fn upload_taken(
    scene: &mut Scene<'_, '_>,
    generation: u64,
    name: u8,
    object: &[u8],
    take: impl FnOnce(&mut Scene<'_, '_>),
) -> Upload {
    let before = scene.owner.volume_report().writes_submitted;
    let prepare = send_prepare(scene, generation, name, object);
    take(scene);
    let prepared = replies(scene);
    Upload {
        prepared,
        sent: supply(scene, prepare, object),
        writes: scene.owner.volume_report().writes_submitted - before,
        prepare,
    }
}

/// Begins request `generation` of peer 1's slot for `object` under key `name` and injects its PREPARE. Returns the
/// PREPARE's request, key name, fill serial and body length.
fn send_prepare(
    scene: &mut Scene<'_, '_>,
    generation: u64,
    name: u8,
    object: &[u8],
) -> (u64, u8, u64, u32) {
    let at = request(1, generation);
    let serial = scene.begin(1, at, name);
    let body_len = object.len() as u32;
    let header = scene.frame(
        1,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, body_len, 60_000),
    );
    scene.inject(1, &header);
    (at, name, serial, body_len)
}

/// Sends the fragments of `object` behind the PREPARE `prepare` and returns the owner's PUT replies behind twenty
/// turns.
fn supply(scene: &mut Scene<'_, '_>, prepare: (u64, u8, u64, u32), object: &[u8]) -> Vec<Reply> {
    let (at, name, serial, _) = prepare;
    for index in 0..FragmentGeometry::fragments(object.len() as u64) as u32 {
        let (header, body) = scene.fragment_from(1, at, serial, name, object, index);
        scene.inject_edited(1, &header, &body, |_| {});
    }
    scene.turns(20);
    replies(scene)
}

/// The journal's side of the owner's PUT report: the reservations refused, those of them refused for want of the
/// journal's room, those refused under each cause of the log, the PREPAREs that began a wait for the room, and
/// the publications refused and made.
fn journal_counts(report: &PutReport) -> (u64, u64, (u64, u64), u64, (u64, u64)) {
    (
        report.reserve_refused,
        report.refused_journal,
        (
            report.reserve_refused_history_unready,
            report.reserve_refused_history_full,
        ),
        report.journal_waits,
        (report.failed_publish, report.published),
    )
}

/// An upload the owner refuses at its PREPARE for the tenure's bound: the PREPARE draws one PUT ERROR under
/// `ObjectPressure` and no READY, and the volume submits no payload write. The refusal ended the PUT, so a fragment
/// sent behind it finds no active PUT and draws no PUT reply. The owner counts one refused reservation under the
/// log's full cause and no publication, failed or made. The same PREPARE sent again draws the kept PUT ERROR and
/// counts nothing.
fn refused(scene: &mut Scene<'_, '_>, generation: u64, name: u8, object: &[u8]) {
    let before = scene.owner.put_report();
    let upload = upload(scene, generation, name, object);
    refusal(scene, &before, generation, &upload);
}

/// The check of [`refused`] over `upload`, request `generation`, and the owner's PUT report from `before` it.
fn refusal(scene: &mut Scene<'_, '_>, before: &PutReport, generation: u64, upload: &Upload) {
    let status = Status::ObjectPressure;
    let refused = (Kind::PutError, Some(status));
    assert_eq!(
        (upload.prepared.as_slice(), upload.writes),
        (&[refused][..], 0),
        "the PREPARE of request {generation} draws the PUT ERROR alone and no payload is written: {upload:?}"
    );
    assert_eq!(
        upload.sent,
        [],
        "a fragment behind the refusal finds no active PUT and draws no PUT reply: {upload:?}"
    );
    let after = scene.owner.put_report();
    // The refusals counted as the log's unopened state or an end a step raises, and as its bound or its capacity.
    assert_eq!(
        (
            after.reserve_refused - before.reserve_refused,
            (
                after.reserve_refused_history_unready - before.reserve_refused_history_unready,
                after.reserve_refused_history_full - before.reserve_refused_history_full
            ),
            after.failed_publish - before.failed_publish,
            after.published - before.published
        ),
        (1, (0, 1), 0, 0),
        "request {generation} is refused at its reservation under the log's full cause: {after:?}"
    );
    let (at, name, serial, body_len) = upload.prepare;
    let resent = scene.frame(
        1,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, body_len, 60_000),
    );
    assert_eq!(
        error(&scene.one(1, &resent)),
        Some(status),
        "the PREPARE of request {generation} sent again draws the kept PUT ERROR"
    );
    let replayed = scene.owner.put_report();
    assert_eq!(
        (replayed.reserve_refused, replayed.failed_publish),
        (after.reserve_refused, after.failed_publish),
        "the PREPARE sent again counts nothing: {replayed:?}"
    );
}

/// An upload the owner grants and publishes: READY to the PREPARE, a PUT RESULT behind the fragments, a payload
/// write, and the object's bytes under the key.
fn published(scene: &mut Scene<'_, '_>, generation: u64, name: u8, object: &[u8]) {
    let upload = upload(scene, generation, name, object);
    assert_eq!(
        (upload.prepared.as_slice(), upload.sent.last()),
        (
            &[(Kind::PutReady, None)][..],
            Some(&(Kind::PutResult, None))
        ),
        "request {generation} is granted and publishes: {upload:?}"
    );
    assert!(upload.writes > 0, "{upload:?}");
    assert_eq!(
        scene.fetch(name),
        object,
        "request {generation}'s bytes are the key's"
    );
}

/// Client 0's upload of `object` under key `name`, driven until the client decides it: its outcome, or `None`
/// while it stands undecided after [`TURNS`] turns.
fn ending(scene: &mut Scene<'_, '_>, name: u8, object: &[u8]) -> Option<UploadOutcome> {
    ending_within(scene, name, object, WAIT_US)
}

fn ending_within(
    scene: &mut Scene<'_, '_>,
    name: u8,
    object: &[u8],
    wait_us: u64,
) -> Option<UploadOutcome> {
    let now = scene.turn * 100;
    let id = (scene.clients[0].put(key(name), CacheVersion(0), now, wait_us))
        .expect("premise: the client starts its upload");
    let (mut prepared, mut supplied) = (false, 0);
    for _ in 0..TURNS {
        drive(scene, 1);
        let client = &mut scene.clients[0];
        prepared = prepared || client.prepare(id, 0, object.len() as u32, 60_000).is_ok();
        for piece in object.chunks(FRAGMENT).skip(supplied) {
            if !prepared || client.supply(id, supplied as u32, piece).is_err() {
                break;
            }
            supplied += 1;
        }
        if let Some(outcome) = client.put_outcome(id) {
            assert!(client.retire(id), "a decided upload gives its slot back");
            return Some(outcome);
        }
    }
    None
}

/// Ends the log holds behind the store's, as a step whose applies were lost leaves them: two blocks spent, the
/// reserved end at 2 and the certified end at 0 under an allowance of seven blocks. Neither end refuses the PUT:
/// its PREPARE draws no reply and waits for the journal's room, with no claim and no payload written. With the
/// reserved end at the store's the certified end still leaves no room, seven blocks past it and five past the
/// head; once both stand at the store's, the claim follows the room on a progress pass, the PREPARE draws its
/// READY, and the PUT publishes with no refusal counted.
#[test]
fn a_put_past_an_end_the_log_holds_behind_the_store_s_waits_for_the_end_and_publishes() {
    log_scene(|mut scene| {
        let object = payload(1_000, 33);
        let limits = SuffixLimits {
            uncertified: SPAN + 2,
            ..LIMITS
        };
        open(&scene, limits, (0, 2), 0);
        assert_eq!(spend(&mut scene, 2), 2);
        let before = scene.owner.put_report();
        let writes = scene.owner.volume_report().writes_submitted;
        let prepare = send_prepare(&mut scene, 1, 21, &object);
        scene.turns(4);
        let waiting = scene.owner.put_report();
        assert_eq!(
            (
                replies(&mut scene),
                waiting.journal_waits - before.journal_waits,
                waiting.run_waiters
            ),
            (Vec::new(), 1, 1),
            "the PREPARE waits for the journal's room and draws no reply: {waiting:?}"
        );
        (scene.storage.with_suffix(|log| log.extend(REGION)))
            .expect("premise: a free capture mutex");
        scene.turns(4);
        assert_eq!(
            (replies(&mut scene), scene.owner.put_report().run_waiters),
            (Vec::new(), 1),
            "the certified end still leaves the journal short"
        );
        (scene.storage.with_suffix(|log| log.certified(2))).expect("premise: a free capture mutex");
        scene.turns(4);
        assert_eq!(
            replies(&mut scene),
            [(Kind::PutReady, None)],
            "the claim follows the room"
        );
        let sent = supply(&mut scene, prepare, &object);
        let after = scene.owner.put_report();
        assert_eq!(
            (sent.last(), journal_counts(&after), scene.fetch(21)),
            (
                Some(&(Kind::PutResult, None)),
                (
                    before.reserve_refused,
                    before.refused_journal,
                    (
                        before.reserve_refused_history_unready,
                        before.reserve_refused_history_full
                    ),
                    before.journal_waits + 1,
                    (before.failed_publish, before.published + 1)
                ),
                object
            ),
            "the PUT that waited publishes and no refusal counts: {after:?}"
        );
        assert!(scene.owner.volume_report().writes_submitted > writes);
    });
}

/// A reserved end spent by rate that no step raises. Seven blocks stand reserved of the region's nine, and two
/// PUTs publish, each record sealed into its block by a flush, which leaves the end five blocks past the head: no
/// record of the widest body for certain. The third PUT's PREPARE draws no reply and waits. At the end of its run
/// wait, twenty turns, it ends `ObjectPressure` with no payload written, counted as one reservation refused for
/// want of the journal's room and under neither cause of the log, and the client's upload ends the same way. Once
/// a step raised the end, a fresh PUT of its key publishes.
#[test]
fn a_put_behind_a_reserved_end_that_no_step_raises_ends_object_pressure_at_the_end_of_its_wait() {
    /// Microseconds a claim waits before its PUT ends, twenty of the scene's turns.
    const SPAN_US: u64 = 2_000;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let object = payload(1_000, 34);
        open(&scene, LIMITS, (0, SPAN + 2), 0);
        for (generation, name) in [(1, 21), (2, 22)] {
            published(&mut scene, generation, name, &object);
            assert_eq!(seal(&mut scene), generation);
        }
        let before = scene.owner.put_report();
        let writes = scene.owner.volume_report().writes_submitted;
        send_prepare(&mut scene, 3, 23, &object);
        scene.turns(4);
        assert_eq!(
            (replies(&mut scene), scene.owner.put_report().run_waiters),
            (Vec::new(), 1),
            "the PREPARE waits for the journal's room and draws no reply"
        );
        scene.turns(SPAN_US / 100);
        let after = scene.owner.put_report();
        assert_eq!(
            (
                replies(&mut scene),
                journal_counts(&after),
                scene.owner.volume_report().writes_submitted - writes
            ),
            (
                vec![(Kind::PutError, Some(Status::ObjectPressure))],
                (
                    before.reserve_refused + 1,
                    before.refused_journal + 1,
                    (
                        before.reserve_refused_history_unready,
                        before.reserve_refused_history_full
                    ),
                    before.journal_waits + 1,
                    (before.failed_publish, before.published)
                ),
                0
            ),
            "the wait ends at its span with the journal's status and no payload written: {after:?}"
        );
        assert_eq!(
            ending_within(&mut scene, 24, &object, 12_000),
            Some(UploadOutcome::Failed(Status::ObjectPressure))
        );
        (scene.storage.with_suffix(|log| log.extend(REGION)))
            .expect("premise: a free capture mutex");
        published(&mut scene, 4, 23, &object);
    });
}

/// A log at its tenure's bound, [`REGION`] blocks past its start. The PREPARE's read refuses nothing for the bound
/// while the PUT's record would end in the last block below it: there the read answers the journal's room alone,
/// which is short. A PUT whose record would end in the block at the bound ends `ObjectPressure` at its PREPARE with
/// no payload written, counted under the log's full cause, and so does the client's upload. A higher floor and
/// end, all a store step applies, leave the bound where the tenure's start put it.
#[test]
fn a_put_at_the_tenure_s_bound_ends_object_pressure_at_its_prepare() {
    log_scene(|mut scene| {
        let object = payload(1_000, 35);
        open(&scene, LIMITS, (0, REGION), 0);
        published(&mut scene, 1, 21, &object);
        assert_eq!(seal(&mut scene), 1);
        assert_eq!(spend(&mut scene, REGION - 2), REGION - 1);
        assert_eq!(
            scene.storage.admits_prepare(1, 1),
            Ok(Err(SuffixShort::Room)),
            "the block below the bound is refused for no cause of the log, and the journal is short of room"
        );
        assert_eq!(spend(&mut scene, 1), REGION);
        refused(&mut scene, 2, 22, &object);
        assert_eq!(
            ending(&mut scene, 23, &object),
            Some(UploadOutcome::Failed(Status::ObjectPressure))
        );
        let applied = scene.storage.with_suffix(|log| {
            log.covered(REGION);
            log.extend(2 * REGION);
        });
        applied.expect("premise: a free capture mutex");
        refused(&mut scene, 3, 22, &object);
    });
}

/// A log at the capacity it holds. The log starts at block 6 over a settled floor of 0, so its capacity is block 9,
/// six blocks below its bound, and its reserved end stands at the capacity. The PREPARE's read refuses nothing for
/// the capacity, which a store step raises once a settled checkpoint publication raised the floor: a PUT whose
/// record would end in block 9 draws no reply and waits for the journal's room, with no payload written and no
/// cause of the log counted, where the shard hold of several extents refuses such a record under the log's full
/// cause. Once a sample applies a floor settled at the log's start and a step extends the end, the capacity lies
/// six blocks past the head: the claim follows the room on a progress pass, the PREPARE draws its READY, and the
/// PUT publishes with no refusal counted.
#[test]
fn a_put_at_the_log_s_capacity_waits_for_its_room_and_publishes_once_a_sample_raises_the_floor() {
    log_scene(|mut scene| {
        let object = payload(1_000, 36);
        let start = REGION - 3;
        open(&scene, LIMITS, (start, 2 * REGION), 0);
        assert_eq!(spend(&mut scene, 3), REGION);
        assert_eq!(
            (
                scene.storage.admits_fill_record(1),
                scene.storage.admits_prepare(1, 1)
            ),
            (
                Err(FillReserveError::HistoryFull),
                Ok(Err(SuffixShort::Room))
            ),
            "premise: the record would end at the capacity, which the PREPARE's read refuses for no cause of the \
             log and reads as a journal short of room"
        );
        let before = scene.owner.put_report();
        let writes = scene.owner.volume_report().writes_submitted;
        let prepare = send_prepare(&mut scene, 1, 22, &object);
        scene.turns(4);
        let waiting = scene.owner.put_report();
        assert_eq!(
            (
                replies(&mut scene),
                waiting.journal_waits - before.journal_waits,
                waiting.run_waiters,
                scene.owner.volume_report().writes_submitted - writes
            ),
            (Vec::new(), 1, 1, 0),
            "the PREPARE at the capacity waits for the journal's room and draws no reply: {waiting:?}"
        );
        let applied = scene.storage.with_suffix(|log| {
            log.covered(start);
            log.extend(start + REGION);
        });
        applied.expect("premise: a free capture mutex");
        scene.turns(4);
        assert_eq!(
            replies(&mut scene),
            [(Kind::PutReady, None)],
            "the claim follows the raised capacity"
        );
        let sent = supply(&mut scene, prepare, &object);
        let after = scene.owner.put_report();
        assert_eq!(
            (sent.last(), journal_counts(&after), scene.fetch(22)),
            (
                Some(&(Kind::PutResult, None)),
                (
                    before.reserve_refused,
                    before.refused_journal,
                    (
                        before.reserve_refused_history_unready,
                        before.reserve_refused_history_full
                    ),
                    before.journal_waits + 1,
                    (before.failed_publish, before.published + 1)
                ),
                object
            ),
            "the PUT that waited at the capacity publishes and no refusal counts: {after:?}"
        );
    });
}

/// A PUT of several extents holds no claim back, so it does not wait for the journal's room. Under a reserved end
/// [`SPAN`] blocks past the head, which holds no record of the widest body for certain, its PREPARE ends
/// `ObjectPressure` in its own turns, with nothing placed and no payload written, counted as one reservation
/// refused for want of the journal's room and under neither cause of the log: the plan of its own record, three
/// extents in the head's block, refuses nothing. Once a step raised the end, a fresh PREPARE of the object reaches
/// READY. The owner runs with joins off, as the placement refused ahead of its shard hold does.
#[test]
fn a_put_of_several_extents_short_of_the_journal_s_room_ends_object_pressure_at_its_prepare() {
    let (storage, steps, _) = three_extent_storage();
    let config = OwnerConfig {
        lookup_work: steps,
        follow: super::super::parked::FollowConfig::OFF,
        ..OWNER
    };
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        /// The owner's replies in the two polls that take a PREPARE of the object as request `generation`.
        fn prepared(scene: &mut Scene<'_, '_>, generation: u64) -> Vec<Reply> {
            let at = request(1, generation);
            let serial = scene.begin(1, at, 10);
            let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
            scene.inject(1, &header);
            scene.polls(2);
            replies(scene)
        }
        // The log opens under the owner's own tenure over the simulation's layout, whose region lies far past
        // these blocks; no block is sealed, so the head stays at the start.
        let tenure = scene.owner.tenure();
        let suffix = Suffix {
            session: tenure.get(),
            start: 0,
            certified: 0,
            end: SPAN,
        };
        let identity = (Crc32c::detect(), tenure.shard());
        let layout = crate::failover::sim::layout();
        let opened = scene
            .storage
            .with_suffix(|log| log.open(identity, (LIMITS, &layout), suffix, 0));
        assert_eq!(opened, Ok(true), "premise: the log opens");
        assert_eq!(
            (
                scene.storage.admits_fill_record(3),
                scene.storage.suffix_admits(1)
            ),
            (Ok(()), Some(Err(SuffixShort::Room))),
            "premise: the log takes the PUT's own record and holds no room for a widest one"
        );
        let before = scene.owner.put_report();
        let writes = scene.owner.volume_report().writes_submitted;
        let ledger = scene.ledger();
        assert_eq!(
            prepared(&mut scene, 1),
            [(Kind::PutError, Some(Status::ObjectPressure))],
            "the PREPARE of several extents ends for want of the journal's room"
        );
        let after = scene.owner.put_report();
        assert_eq!(
            (
                journal_counts(&after),
                scene.live(),
                scene.owner.volume_report().writes_submitted - writes
            ),
            (
                (
                    before.reserve_refused + 1,
                    before.refused_journal + 1,
                    (
                        before.reserve_refused_history_unready,
                        before.reserve_refused_history_full
                    ),
                    before.journal_waits,
                    (before.failed_publish, before.published)
                ),
                0,
                0
            ),
            "{after:?}"
        );
        scene.turns(SERVICE_TURNS);
        assert_eq!(scene.ledger(), ledger, "the refused PREPARE placed nothing");
        (scene.storage.with_suffix(|log| log.extend(3 * SPAN + 1)))
            .expect("premise: a free capture mutex");
        let mut ready = prepared(&mut scene, 2);
        scene.polls(40);
        ready.extend(replies(&mut scene));
        assert_eq!(ready, [(Kind::PutReady, None)]);
    });
}

/// Stages a log whose ring ended, with its head at its bound. The log turns, a sample of a floor at block 6 and a
/// step carry its capacity and its reserved end to block 15, and its head reaches block 9; then its ring ends, as a
/// failed block write ends it. The ended ring keeps the room it had: its bound is block 15, its capacity. The log is
/// spent up to there.
fn end_ring_at_its_bound(scene: &mut Scene<'_, '_>) {
    // A log turns only where its queue fits the region.
    let limits = SuffixLimits {
        queue_blocks: REGION as usize - 1,
        ..LIMITS
    };
    open(scene, limits, (0, REGION), 0);
    assert_eq!(spend(scene, REGION - 3), REGION - 3);
    let turned = scene.storage.with_suffix(|log| {
        log.turns();
        log.covered(REGION - 3);
        log.extend(2 * REGION - 3);
        (log.turning(), log.recorded().end)
    });
    assert_eq!(
        turned,
        Ok((Some(REGION - 3), 2 * REGION - 3)),
        "premise: the log turns, and its capacity and its reserved end lie a region past the floor"
    );
    assert_eq!(spend(scene, 3), REGION);
    let ended = scene.storage.with_suffix(|log| {
        log.strayed();
        (log.turning(), log.bound(), log.recorded().end)
    });
    assert_eq!(
        ended,
        Ok((None, 2 * REGION - 3, 2 * REGION - 3)),
        "premise: the ended ring keeps its capacity as its bound"
    );
    assert_eq!(spend(scene, REGION - 4), 2 * REGION - 4);
    assert_eq!(
        scene.storage.admits_prepare(1, 1),
        Ok(Err(SuffixShort::Room)),
        "the block below the bound is refused for no cause of the log, and the journal is short of room"
    );
    assert_eq!(spend(scene, 1), 2 * REGION - 3);
}

/// A log whose ring ended, at its bound ([`end_ring_at_its_bound`]). A turning log that is spent to its capacity
/// makes a PUT wait for the step that raises it, and an ended ring's capacity rises no more: the PUT ends
/// `ObjectPressure` at its PREPARE with no payload written, counted under the log's full cause.
#[test]
fn a_put_at_the_bound_of_an_ended_ring_is_refused_at_its_prepare() {
    log_scene(|mut scene| {
        let object = payload(1_000, 42);
        end_ring_at_its_bound(&mut scene);
        refused(&mut scene, 1, 21, &object);
        assert_eq!(
            ending(&mut scene, 22, &object),
            Some(UploadOutcome::Failed(Status::ObjectPressure))
        );
    });
}

/// An object of several extents is asked again ahead of its shard hold. Its PREPARE is admitted while the log is
/// not required, and its placement waits for a later turn's work. A capture pass's hold then requires the log,
/// which never opened: the placement ends `Contended` in the turn of its shard hold, with no READY, nothing
/// promised and no payload written, and service returns the extents it placed, so the pool's ledger reads as it
/// did before the PREPARE. Once the hold ends, a fresh PREPARE of the object reaches READY. The owner runs with joins
/// off, under which start admits a reservation work of one placement's steps.
#[test]
fn a_placement_of_several_extents_is_refused_ahead_of_its_shard_hold() {
    let (storage, steps, _) = three_extent_storage();
    let config = OwnerConfig {
        lookup_work: steps,
        follow: super::super::parked::FollowConfig::OFF,
        ..OWNER
    };
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        /// The owner's replies in the poll that takes a PREPARE of the object as request `generation`.
        fn prepared(scene: &mut Scene<'_, '_>, generation: u64) -> Vec<Reply> {
            let at = request(1, generation);
            let serial = scene.begin(1, at, 10);
            let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
            scene.inject(1, &header);
            scene.polls(1);
            replies(scene)
        }
        let writes = scene.owner.volume_report().writes_submitted;
        let ledger = scene.ledger();
        assert_eq!(
            (prepared(&mut scene, 1), scene.live()),
            (Vec::new(), 1),
            "premise: the PREPARE is admitted and its placement waits for a turn"
        );
        (scene.storage.with_suffix(|log| log.hold(true))).expect("premise: a free capture mutex");
        scene.polls(8);
        assert_eq!(
            replies(&mut scene),
            [(Kind::PutError, Some(Status::Contended))],
            "the shard hold's turn refuses the placement"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                (
                    report.reserve_refused,
                    report.reserve_refused_history_unready
                ),
                scene.live(),
                scene.storage.pool_report().unwrap().escrow_units,
                scene.owner.volume_report().writes_submitted - writes
            ),
            ((1, 1), 0, 0, 0),
            "{report:?}"
        );
        scene.turns(SERVICE_TURNS);
        assert_eq!(
            scene.ledger(),
            ledger,
            "service returned the refused placement's extents"
        );
        (scene.storage.with_suffix(|log| log.hold(false))).expect("premise: a free capture mutex");
        let mut ready = prepared(&mut scene, 2);
        scene.polls(40);
        ready.extend(replies(&mut scene));
        assert_eq!(ready, [(Kind::PutReady, None)]);
    });
}

/// The delta blocks of the layout under the shard hold's table: room past the head for two records of the widest
/// body, the one a PREPARE is admitted for and the one a fresh PREPARE is admitted for behind the step that ends a
/// state.
const WIDE: u64 = 2 * (SPAN + 1);

/// The body of the object under the shard hold's table, which spans three extents of 253,952 bytes.
const THREE_EXTENT_BODY: u32 = 2 * 253_952 + 1;

/// A sequence storage of 768 units and eight slots whose caps admit a body of three extents, over a metadata
/// prefix whose delta region holds [`WIDE`] blocks; with one placement's steps, the gate try plus the extent work
/// bound.
fn three_extent_storage_over_a_wide_region() -> (Storage<TestPlatform>, usize) {
    let shape = Shape {
        units: 768,
        slots: 8,
    };
    let body = THREE_EXTENT_BODY as usize;
    let limits = (4, PUTS, PUTS as usize);
    let storage = sequence_storage_changed(body, shape, limits, (2, 1), |volume| {
        grow_prefix(volume, PREFIX_UNITS - REGION + WIDE);
    });
    let Decision::Admit(admitted) = storage.decide_admission(Some(0), Some(body)) else {
        panic!("premise: the caps admit the object");
    };
    assert_eq!(
        admitted.extents(),
        3,
        "premise: the body spans three extents"
    );
    let steps = 1 + storage.pool_report().unwrap().extent_bound;
    (storage, steps)
}

/// What a store step applies behind a refused shard hold.
enum Step {
    /// The sealed blocks are written, and the certified end stands at the head.
    Certify,
    /// A sample applies this floor, and the step extends the reserved end to this block.
    Raise(u64, u64),
}

/// One state of an open log at the shard hold of an object of three extents.
struct Hold {
    state: &'static str,
    /// The uncertified allowance the log opens under.
    uncertified: u64,
    /// The log's start and the reserved end it is opened with, over a settled floor of 0.
    opened: (u64, u64),
    /// The blocks spent behind the PREPARE, which carry the head to the end the state names.
    spent: u64,
    /// The storage's answer at the state.
    cause: FillReserveError,
    status: Status,
    step: Step,
    /// What a fresh PREPARE of the object draws behind the step.
    fresh: Reply,
}

/// The refused reservations of the owner's PUT report: all of them, those under each pressure cause, those under a
/// failed write, a bootstrap and each cause of the log, and those for want of the journal's room and of a class's.
fn refused_counts(report: &PutReport) -> (u64, [u64; 4], [u64; 4], [u64; 2]) {
    (
        report.reserve_refused,
        refusal_parts(report),
        [
            report.reserve_refused_writes_failed,
            report.reserve_refused_bootstrapping,
            report.reserve_refused_history_unready,
            report.reserve_refused_history_full,
        ],
        [report.refused_journal, report.refused_class],
    )
}

/// One frame the owner sent under the shard hold's table, whole: the peer it went to, its kind, the status of a PUT
/// ERROR, and the address it names, a request, a key and a fill serial.
type Answer = (usize, Kind, Option<Status>, (u64, [u8; 32], u64));

/// Every frame the owner sent toward either peer since the last read, of any kind, peer 0's first. A frame that
/// names another request, key or fill serial than the case expects stands in the list as every other does.
fn answers(scene: &mut Scene<'_, '_>) -> Vec<Answer> {
    let mut answers = Vec::new();
    for peer in 0..2 {
        for frame in scene.sent(peer) {
            let address = (frame.request, frame.key, frame.allocation);
            answers.push((peer, frame.kind, error(&frame), address));
        }
    }
    answers
}

/// The owner's one answer to the PREPARE `sent` of peer 1: a frame of `kind` toward that peer under the request,
/// the key and the fill serial of the PREPARE as it was sent.
fn answer(sent: &Header, (kind, status): Reply) -> Answer {
    (1, kind, status, (sent.request, sent.key, sent.allocation))
}

/// Sets the probe that a reservation takes ahead of its storage revalidation, where it takes its shard hold.
fn watch_revalidation() {
    INTERPOSE_BEFORE_REVALIDATION.with(|hook| hook.set(Some(|_| {})));
}

/// Clears the probe of [`watch_revalidation`] and returns whether it still stood: no reservation of this thread
/// reached its storage revalidation since the probe was set.
fn revalidation_unreached() -> bool {
    INTERPOSE_BEFORE_REVALIDATION
        .with(|hook| hook.take())
        .is_some()
}

/// The shard hold of an object of several extents reads the log's whole plan, and the owner ends the PUT with the
/// status of the storage's answer. Each row opens the log over a region of [`WIDE`] blocks with room for the PUT's
/// PREPARE and sends that PREPARE. The poll that takes it shows the placement: no answer, the PUT live, the
/// owner's count of placement waits risen by two, one for the PREPARE's own reservation and one for the visit of
/// the same poll, which placed the first extent, and the charge of the extents not yet placed in escrow. The case
/// then spends the log to one of its ends in no turn of the scene: a reserved end below the capacity, a certified
/// end whose uncertified allowance is spent, the tenure's bound, and a capacity below the bound. The placement has
/// sent no PUT READY by then and counts among the PUTs that hold a grant, so the journal's room of a PREPARE
/// behind it holds a record for it; the read at its own PREPARE reserved no block, and the case spends the blocks
/// directly, by records of another key's removal through the log's own append, which asks for no room. Each of
/// the next two polls places one extent under the spent log, with one more wait counted, no answer and no
/// refusal: a placement that is not complete asks the log nothing. The escrow then stands empty, so every extent
/// is placed, and the poll behind it is the visit of the complete placement, which asks the log ahead of its
/// shard hold. That one poll ends the placement,
/// `Contended` at the first two ends and `ObjectPressure` at the last two: one PUT ERROR toward the peer of the
/// PREPARE under the PREPARE's request, key and fill serial, and no other frame toward either peer; the probe
/// that a reservation takes ahead of its storage revalidation still stands, so the refusal was decided ahead of
/// the hold; one refused reservation under the cause of the log that the status names and under no other, no
/// further placement wait, no payload write, no live PUT and nothing in escrow; the five polls behind it send
/// nothing and refuse nothing; and service returns the extents it placed, so the pool's ledger reads as it did
/// before the PREPARE. Behind the store step that ends a state, a higher reserved end, the written blocks
/// certified, or a floor at the log's start and the end past it, a fresh PREPARE of the object reaches READY, the
/// grant of its shard hold, within forty-one polls: one PUT READY under the fresh PREPARE's request and fill
/// serial, which differ from the first's, and that grant took the probe. No step ends the bound inside a tenure,
/// and a later tenure does: a sample of a floor at the bound and a step that asks for an end a region past it
/// leave the reserved end at the bound, and the poll that takes the fresh PREPARE ends it `ObjectPressure`,
/// counted as one more refusal under the log's full cause and none for want of the journal's room, with no
/// placement wait, no live PUT and nothing in escrow, and the forty polls behind it send no frame and count no
/// refusal. Each read takes every frame the owner sent toward either peer, of any kind. The object spans its
/// three extents by its body, where the object of the placement refused under a log that never opened spans them
/// by its metadata: the fixture that takes a wider metadata prefix, and with it a delta region of [`WIDE`]
/// blocks, holds objects of 64 metadata bytes, and the storage asserts the three extents as its premise. The
/// owner runs with joins off, as that placement does.
#[test]
fn a_placement_of_several_extents_is_refused_at_each_end_of_an_open_log_ahead_of_its_shard_hold() {
    /// The blocks a log must hold past its head for a PREPARE to be admitted: one record of the widest body.
    const ROOM: u64 = SPAN + 1;
    /// The refused reservations of an owner that refused none.
    const NONE: (u64, [u64; 4], [u64; 4], [u64; 2]) = (0, [0; 4], [0; 4], [0; 2]);
    let refused = |status| (Kind::PutError, Some(status));
    let rows = [
        Hold {
            state: "a spent reserved end",
            uncertified: LIMITS.uncertified,
            opened: (0, ROOM),
            spent: ROOM,
            cause: FillReserveError::HistoryUnready,
            status: Status::Contended,
            step: Step::Raise(0, WIDE),
            fresh: (Kind::PutReady, None),
        },
        Hold {
            state: "a certified end whose allowance is spent",
            uncertified: ROOM,
            opened: (0, WIDE),
            spent: ROOM,
            cause: FillReserveError::HistoryUnready,
            status: Status::Contended,
            step: Step::Certify,
            fresh: (Kind::PutReady, None),
        },
        Hold {
            state: "the tenure's bound",
            uncertified: LIMITS.uncertified,
            opened: (0, WIDE),
            spent: WIDE,
            cause: FillReserveError::HistoryFull,
            status: Status::ObjectPressure,
            step: Step::Raise(WIDE, 2 * WIDE),
            fresh: refused(Status::ObjectPressure),
        },
        Hold {
            state: "the capacity",
            uncertified: LIMITS.uncertified,
            opened: (ROOM, WIDE),
            spent: ROOM,
            cause: FillReserveError::HistoryFull,
            status: Status::ObjectPressure,
            step: Step::Raise(ROOM, ROOM + WIDE),
            fresh: (Kind::PutReady, None),
        },
    ];
    for row in rows {
        let state = row.state;
        let (storage, steps) = three_extent_storage_over_a_wide_region();
        let config = OwnerConfig {
            lookup_work: steps,
            follow: super::super::parked::FollowConfig::OFF,
            ..OWNER
        };
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            /// Begins request `generation` of peer 1's slot for the object, sends its PREPARE and polls the owner
            /// once, the poll that takes the PREPARE. Returns the PREPARE as it was sent.
            fn prepared(scene: &mut Scene<'_, '_>, generation: u64) -> Header {
                let at = request(1, generation);
                let serial = scene.begin(1, at, 10);
                let shape = prepare(serial, THREE_EXTENT_BODY, 60_000);
                let header = scene.frame(1, Kind::PutPrepare, at, 10, shape);
                scene.inject(1, &header);
                scene.polls(1);
                header
            }
            let limits = SuffixLimits {
                uncertified: row.uncertified,
                ..LIMITS
            };
            open_over(&scene, WIDE, limits, row.opened, 0);
            let before = scene.owner.put_report();
            let writes = scene.owner.volume_report().writes_submitted;
            let ledger = scene.ledger();
            assert_eq!(
                (
                    scene.storage.admits_prepare(3, 1),
                    refused_counts(&before),
                    escrow(&scene)
                ),
                (Ok(Ok(())), NONE, 0),
                "premise, {state}: the log holds the room of the PREPARE, and nothing is refused or promised"
            );
            let first = prepared(&mut scene, 1);
            let taken = scene.owner.put_report();
            let promised = escrow(&scene);
            assert_eq!(
                (
                    answers(&mut scene),
                    taken.place_waits - before.place_waits,
                    promised > 0,
                    refused_counts(&taken),
                    scene.live()
                ),
                (Vec::new(), 2, true, NONE, 1),
                "premise, {state}: the owner took the PREPARE, and its placement waits for a turn with the charge \
                 of its unplaced extents promised: {taken:?}"
            );
            let head = spend_unwritten(&scene, row.spent);
            assert_eq!(
                (
                    scene.storage.with_suffix(|log| log.is_open()),
                    scene.storage.admits_fill_record(3)
                ),
                (Ok(true), Err(row.cause)),
                "premise, {state}: the open log refuses the PUT's record at block {head}"
            );
            // A poll funds one extent, and the visit of a placement that is not complete asks the log nothing.
            let mut unplaced = promised;
            for waits in [3, 4] {
                scene.polls(1);
                let placing = scene.owner.put_report();
                let left = escrow(&scene);
                assert_eq!(
                    (
                        answers(&mut scene),
                        placing.place_waits - before.place_waits,
                        left < unplaced,
                        refused_counts(&placing),
                        scene.live()
                    ),
                    (Vec::new(), waits, true, NONE, 1),
                    "premise, {state}: a poll under the spent log places one extent and refuses nothing: \
                     {placing:?}"
                );
                unplaced = left;
            }
            assert_eq!(
                unplaced, 0,
                "premise, {state}: every extent is placed, so the next visit takes the shard hold"
            );
            watch_revalidation();
            scene.polls(1);
            assert_eq!(
                (answers(&mut scene), revalidation_unreached()),
                (vec![answer(&first, refused(row.status))], true),
                "{state}: the visit of the complete placement refuses it ahead of the storage's revalidation, with \
                 one PUT ERROR under the PREPARE's request, key and fill serial, and grants nothing"
            );
            let after = scene.owner.put_report();
            let unready = u64::from(row.cause == FillReserveError::HistoryUnready);
            let full = u64::from(row.cause == FillReserveError::HistoryFull);
            assert_eq!(
                (
                    refused_counts(&after),
                    after.place_waits - before.place_waits,
                    (after.failed_publish, after.published),
                    scene.live(),
                    escrow(&scene),
                    scene.owner.volume_report().writes_submitted - writes
                ),
                (
                    (1, [0; 4], [0, 0, unready, full], [0; 2]),
                    4,
                    (before.failed_publish, before.published),
                    0,
                    0,
                    0
                ),
                "{state}: one refused reservation under the log's cause alone, and nothing of the PUT left: {after:?}"
            );
            scene.polls(5);
            assert_eq!(
                (
                    answers(&mut scene),
                    refused_counts(&scene.owner.put_report())
                ),
                (Vec::new(), refused_counts(&after)),
                "{state}: the polls behind the refusal send nothing and refuse nothing more"
            );
            scene.turns(SERVICE_TURNS);
            assert_eq!(
                scene.ledger(),
                ledger,
                "{state}: service returned the refused placement's extents"
            );
            if matches!(row.step, Step::Certify) {
                written(&mut scene, head);
            }
            let stepped = scene.storage.with_suffix(|log| match row.step {
                Step::Certify => log.certified(head),
                Step::Raise(floor, end) => {
                    log.covered(floor);
                    log.extend(end);
                }
            });
            stepped.expect("premise: a free capture mutex");
            watch_revalidation();
            let fresh = prepared(&mut scene, 2);
            assert!(
                fresh.request != first.request && fresh.allocation != first.allocation,
                "premise, {state}: the fresh PREPARE names a request and a fill serial of its own"
            );
            let refused_afresh = matches!(row.fresh, (Kind::PutError, _));
            let mut drawn = answers(&mut scene);
            let asked = scene.owner.put_report();
            if refused_afresh {
                assert_eq!(
                    (
                        drawn.as_slice(),
                        refused_counts(&asked),
                        asked.place_waits - after.place_waits,
                        scene.live(),
                        escrow(&scene)
                    ),
                    (
                        &[answer(&fresh, row.fresh)][..],
                        (2, [0; 4], [0, 0, 0, 2], [0; 2]),
                        0,
                        0,
                        0
                    ),
                    "{state}: the poll that takes the fresh PREPARE refuses it under the log's full cause, not for \
                     want of the journal's room, and begins no placement: {asked:?}"
                );
            }
            scene.polls(40);
            drawn.extend(answers(&mut scene));
            let settled = scene.owner.put_report();
            assert_eq!(
                (drawn, revalidation_unreached(), refused_counts(&settled)),
                (
                    vec![answer(&fresh, row.fresh)],
                    refused_afresh,
                    refused_counts(&asked)
                ),
                "{state}: a fresh PREPARE of the object behind the step draws one answer, under its own request and \
                 fill serial; a grant took its shard hold, and the polls behind the answer refuse nothing"
            );
        });
    }
}

/// The control of the guard at publication. A PUT is granted while the journal holds room for its record: six
/// blocks stand reserved past the head. Behind the reservation other records spend those six blocks, so the log
/// can no longer take the PUT's record when its payload is written: the fill waits for room with its body written, and
/// at the PUT's deadline the upload ends `ObjectPressure` with nothing published.
#[test]
fn a_log_that_fills_behind_the_reservation_still_refuses_the_publication_with_object_pressure() {
    log_scene(|mut scene| {
        let object = payload(1_000, 38);
        open(&scene, LIMITS, (0, SPAN + 1), 0);
        let at = request(1, 1);
        let begin = scene.frame(1, Kind::PutBegin, at, 21, |header| {
            header.remaining_ms = 20;
        });
        let serial = scene.one(1, &begin).allocation;
        let header = scene.frame(1, Kind::PutPrepare, at, 21, prepare(serial, 1_000, 60_000));
        assert_eq!(scene.one(1, &header).kind, Kind::PutReady);
        assert_eq!(spend(&mut scene, SPAN + 1), SPAN + 1);
        let before = (
            scene.owner.put_report(),
            scene.owner.volume_report().writes_submitted,
        );
        let (header, body) = scene.fragment_from(1, at, serial, 21, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(20);
        assert_eq!(
            (
                (replies(&mut scene).iter())
                    .filter(|(_, status)| status.is_some())
                    .count(),
                scene.owner.put_report().record_waiters
            ),
            (0, 1),
            "the fill waits for its record's room"
        );
        scene.turns(200);
        let errors: Vec<_> = (replies(&mut scene).into_iter())
            .filter_map(|(_, status)| status)
            .collect();
        assert_eq!(errors, [Status::ObjectPressure]);
        let after = scene.owner.put_report();
        assert_eq!(
            (
                after.failed_publish - before.0.failed_publish,
                after.reserve_refused - before.0.reserve_refused,
                after.published - before.0.published,
                scene.visible(21)
            ),
            (1, 0, 0, false),
            "the publication's guard refuses the fill: {after:?}"
        );
        assert!(
            scene.owner.volume_report().writes_submitted > before.1,
            "the payload was written ahead of the refusal"
        );
    });
}

/// The PREPARE of an upload taken while the case holds the capture mutex, so the reservation's one try of it is
/// lost and the reservation reads no log. Returns the upload.
fn upload_under_a_held_mutex(scene: &mut Scene<'_, '_>, object: &[u8]) -> Upload {
    let storage = scene.storage;
    upload_taken(scene, 1, 21, object, |scene| {
        (storage.with_suffix(|_| scene.turns(4))).expect("premise: a free capture mutex");
    })
}

/// The status of the PUT ERROR that ends an upload whose PREPARE lost its one try of the capture mutex. That
/// reservation reads no log and proves no end: the PUT is granted, the pool counts the one lost try of the owner's
/// thread, and the fill stays with the publication's guard, which refuses it behind its payload write, counted as
/// one refused publication and no refused reservation.
fn refused_at_its_publication(scene: &mut Scene<'_, '_>, object: &[u8]) -> Option<Status> {
    let lost = scene.storage.capture_lost();
    let before = scene.owner.put_report();
    let upload = upload_under_a_held_mutex(scene, object);
    let after = scene.owner.put_report();
    assert_eq!(
        (
            upload.prepared.as_slice(),
            scene.storage.capture_lost() - lost
        ),
        (&[(Kind::PutReady, None)][..], 1),
        "premise: the PUT is granted behind one lost try: {upload:?}"
    );
    assert_eq!(
        (
            after.reserve_refused - before.reserve_refused,
            after.failed_publish - before.failed_publish,
            after.published - before.published,
            upload.writes > 0
        ),
        (0, 1, 0, true),
        "the publication refuses the fill behind its payload write: {after:?}"
    );
    match upload.sent.last() {
        Some((Kind::PutError, status)) => *status,
        last => panic!("the refused publication ends the upload with a PUT ERROR: {last:?}"),
    }
}

fn ends(replies: &[Reply]) -> Vec<Reply> {
    (replies.iter().copied())
        .filter(|(kind, _)| matches!(kind, Kind::PutResult | Kind::PutError))
        .collect()
}

const PAST_DEADLINE: u64 = 10_100;

#[test]
fn a_publication_under_a_required_log_that_never_opened_ends_contended_as_the_reservation_does() {
    for opens in [true, false] {
        log_scene(|mut scene| {
            (scene.storage.with_suffix(|log| log.require()))
                .expect("premise: a free capture mutex");
            let lost = scene.storage.capture_lost();
            let before = scene.owner.put_report();
            let upload = upload_under_a_held_mutex(&mut scene, &payload(1_000, 39));
            assert_eq!(
                (
                    upload.prepared.as_slice(),
                    ends(&upload.sent),
                    scene.storage.capture_lost() - lost,
                    scene.owner.put_report().record_waiters,
                    upload.writes > 0
                ),
                (&[(Kind::PutReady, None)][..], vec![], 1, 1, true),
                "the PUT is granted behind one lost try and waits at its publication: {upload:?}"
            );
            let end = if opens {
                open(&scene, LIMITS, (0, SPAN + 1), 0);
                scene.turns(4);
                (Kind::PutResult, None)
            } else {
                scene.turns(PAST_DEADLINE);
                (Kind::PutError, Some(Status::Contended))
            };
            assert_eq!(ends(&replies(&mut scene)), [end], "the log opens: {opens}");
            let after = scene.owner.put_report();
            assert_eq!(
                (
                    after.reserve_refused - before.reserve_refused,
                    after.failed_publish - before.failed_publish,
                    after.published - before.published,
                    after.record_waiters
                ),
                (0, u64::from(!opens), u64::from(opens), 0),
                "the log opens: {opens}: {after:?}"
            );
        });
    }
}

/// The other side of the publication's status: a log that is full keeps `ObjectPressure`. The log stands at its
/// tenure's bound, the full cause of the reservation, and the PUT reaches its publication behind the same lost try
/// of the capture mutex, so the two cases differ in the log's state alone and the status follows that state and
/// not the road the PUT took.
#[test]
fn a_publication_under_a_log_at_its_bound_ends_object_pressure_behind_a_lost_try() {
    log_scene(|mut scene| {
        open(&scene, LIMITS, (0, REGION), 0);
        assert_eq!(spend(&mut scene, REGION), REGION);
        assert_eq!(
            refused_at_its_publication(&mut scene, &payload(1_000, 42)),
            Some(Status::ObjectPressure),
            "the log is full, and no open clears its bound"
        );
    });
}

/// The statuses a PUT and a GET that joined its fill read where the publication refuses the fill, the PUT's first.
/// The PUT is granted behind a lost try of the capture mutex, a GET of its key from the other peer parks on the
/// upload, and the publication's refusal answers both. Each link of that road is read: the READY behind the one
/// lost try, the GET parked with no ERROR ahead of the fragments, the payload written, one refused publication and
/// no refused reservation, and the GET answered.
fn refused_with_a_joined_get(
    scene: &mut Scene<'_, '_>,
    object: &[u8],
) -> (Vec<Status>, Vec<Option<Status>>) {
    let storage = scene.storage;
    let lost = storage.capture_lost();
    let before = (
        scene.owner.put_report(),
        scene.owner.volume_report().writes_submitted,
    );
    let prepare = send_prepare(scene, 1, 21, object);
    (storage.with_suffix(|_| scene.turns(4))).expect("premise: a free capture mutex");
    assert_eq!(
        (replies(scene).as_slice(), storage.capture_lost() - lost),
        (&[(Kind::PutReady, None)][..], 1),
        "premise: the PUT is granted behind its one lost try"
    );
    let get = scene.get(0, request(1, 1), 21);
    scene.inject(0, &get);
    scene.turns(4);
    let early = scene.sent(0);
    assert!(
        scene.owner.parked_count() == 1 && early.iter().all(|reply| reply.kind != Kind::Error),
        "premise: the GET joins the granted fill and waits for it: {early:?}"
    );
    let put: Vec<_> = (supply(scene, prepare, object).into_iter())
        .filter_map(|(_, status)| status)
        .collect();
    let got: Vec<_> = (scene.sent(0).iter())
        .filter(|reply| reply.kind == Kind::Error)
        .map(|reply| Status::from_wire(reply.status))
        .collect();
    let after = scene.owner.put_report();
    assert_eq!(
        (
            after.reserve_refused - before.0.reserve_refused,
            after.failed_publish - before.0.failed_publish,
            after.published - before.0.published,
            scene.owner.volume_report().writes_submitted > before.1,
            scene.owner.parked_count()
        ),
        (0, 1, 0, true, 0),
        "the publication refuses the fill behind its payload write and the GET is answered: {after:?}"
    );
    (put, got)
}

#[test]
fn a_get_joined_to_a_put_refused_under_a_log_that_never_opened_reads_contended_as_the_put_does() {
    for opens in [true, false] {
        log_scene(|mut scene| {
            let storage = scene.storage;
            (storage.with_suffix(|log| log.require())).expect("premise: a free capture mutex");
            let object = payload(1_000, 43);
            let prepare = send_prepare(&mut scene, 1, 21, &object);
            (storage.with_suffix(|_| scene.turns(4))).expect("premise: a free capture mutex");
            assert_eq!(replies(&mut scene), [(Kind::PutReady, None)]);
            let get = scene.get(0, request(1, 1), 21);
            scene.inject(0, &get);
            scene.turns(4);
            assert_eq!(ends(&supply(&mut scene, prepare, &object)), []);
            let answers = |scene: &mut Scene<'_, '_>| {
                (scene.sent(0).iter())
                    .filter(|reply| matches!(reply.kind, Kind::Data | Kind::Error))
                    .map(|reply| (reply.kind, Status::from_wire(reply.status)))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                (
                    answers(&mut scene),
                    scene.owner.parked_count(),
                    scene.owner.put_report().record_waiters
                ),
                (vec![], 1, 1),
                "the GET waits for the fill, and the fill for the log"
            );
            let (put, got) = if opens {
                open(&scene, LIMITS, (0, SPAN + 1), 0);
                scene.turns(20);
                ((Kind::PutResult, None), (Kind::Data, None))
            } else {
                scene.turns(PAST_DEADLINE);
                let refused = Some(Status::Contended);
                ((Kind::PutError, refused), (Kind::Error, refused))
            };
            assert_eq!(
                (ends(&replies(&mut scene)), answers(&mut scene)),
                (vec![put], vec![got]),
                "the log opens: {opens}: the PUT and the GET that joined its fill read one outcome"
            );
        });
    }
}

/// The other side of the follower's status: under a log that is full the GET that joined the fill reads
/// `ObjectPressure` as its PUT does. The log stands at its tenure's bound, nine spent blocks from its start, and
/// the road is the one of the case above, so the two differ in the log's state alone. A follower's terminal that
/// read `Contended` for every refusal of the log would pass that case and fail this one on the GET's ERROR.
#[test]
fn a_get_joined_to_a_put_refused_under_a_log_at_its_bound_reads_object_pressure_as_the_put_does() {
    log_scene(|mut scene| {
        open(&scene, LIMITS, (0, REGION), 0);
        assert_eq!(spend(&mut scene, REGION), REGION);
        assert_eq!(
            refused_with_a_joined_get(&mut scene, &payload(1_000, 44)),
            (
                vec![Status::ObjectPressure],
                vec![Some(Status::ObjectPressure)]
            ),
            "the log is full, and the PUT and the GET that joined its fill read one status"
        );
    });
}

/// The journal's room is read ahead of the claim. The scene is the one of a PREPARE short of the clean reserve: two
/// published uploads of the largest charge leave less than a third's charge claimable, so the claim keeps a third
/// PREPARE of the largest body waiting, and the end of its wait refuses it with `StoragePressure`. Under a required
/// and unopened log the same PREPARE waits for the open and makes no claim: the end of its wait refuses it with
/// `Contended`, the status of a wait under a required log that never opened, counted for want of the journal's
/// room and under no cause of the claim. Either refusal leaves the pool's ledger and its escrow as they stood.
#[test]
fn a_prepare_the_claim_would_refuse_ends_under_the_journal_s_cause_at_a_required_and_unopened_log()
{
    const UNITS: u64 = 130;
    /// Microseconds a claim waits before its PUT ends, twenty of the scene's turns.
    const SPAN_US: u64 = 2_000;
    let storage = storage_marked(UNITS as usize, |largest| {
        UNITS - (u64::from(PUTS) + 1) * largest
    });
    let idle = OwnerConfig {
        maintain_work: 0,
        caller_maintains: true,
        put: PutConfig {
            run_wait_us: SPAN_US,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_over(storage, idle, &PRINCIPALS, |mut scene| {
        /// Frees the fill record of the upload that ended, for the next BEGIN.
        fn serviced(scene: &Scene<'_, '_>) {
            (scene.storage)
                .service_fills(ShardIndex(0), 3, &mut WorkBudget::new(1 << 10))
                .unwrap();
        }
        /// The status of the PUT ERROR that answers a PREPARE of the largest body under key `name`: the one reply
        /// of the turns to the end of a run wait, behind turns of the PREPARE's own that drew none.
        fn prepared(scene: &mut Scene<'_, '_>, generation: u64, name: u8) -> Option<Status> {
            let at = request(1, generation);
            let serial = scene.begin(1, at, name);
            let held = (scene.ledger(), escrow(scene));
            let header = scene.frame(
                1,
                Kind::PutPrepare,
                at,
                name,
                prepare(serial, BODY_CAP, 1_000),
            );
            scene.inject(1, &header);
            scene.turns(4);
            let early = scene.replies(1);
            assert!(early.is_empty(), "premise: the PREPARE waits: {early:?}");
            scene.turns(SPAN_US / 100 + 4);
            let replies = scene.replies(1);
            assert_eq!(replies.len(), 1, "{replies:?}");
            let status = error(&replies[0]);
            assert_eq!(
                (scene.ledger(), escrow(scene), scene.live()),
                (held.0, held.1, 0),
                "request {generation} claims nothing and ends its attempt"
            );
            status
        }
        for (generation, name) in [(1, 6), (2, 7)] {
            let object = payload(BODY_CAP as usize, u64::from(name));
            publish_upload(&mut scene, request(1, generation), name, &object);
            serviced(&scene);
        }
        assert_eq!(
            prepared(&mut scene, 3, 10),
            Some(Status::StoragePressure),
            "premise: the claim waits and the end of its wait refuses this PREPARE"
        );
        serviced(&scene);
        (scene.storage.with_suffix(|log| log.hold(true))).expect("premise: a free capture mutex");
        assert_eq!(
            prepared(&mut scene, 4, 11),
            Some(Status::Contended),
            "the PREPARE waits for the open, and the end of its wait is the journal's"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.reserve_refused,
                report.reserve_refused_clean_reserve,
                report.refused_journal
            ),
            (2, 1, 1),
            "the clean reserve counted the first refusal alone, and the journal the second: {report:?}"
        );
    });
}

/// Volume withdrawal takes precedence over log refusal and journal room shortage at the ring bound.
#[test]
fn a_put_on_a_withdrawn_volume_ends_closed_at_the_bound_of_an_ended_ring() {
    log_scene(|mut scene| {
        end_ring_at_its_bound(&mut scene);
        assert_eq!(scene.storage.withdraw(), Readiness::Withheld);
        let writes = scene.owner.volume_report().writes_submitted;
        send_prepare(&mut scene, 1, 20, &payload(1_000, 41));
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                replies(&mut scene),
                journal_counts(&report),
                report.run_waiters,
                scene.owner.volume_report().writes_submitted - writes
            ),
            (
                vec![(Kind::PutError, Some(Status::Closed))],
                (1, 0, (0, 0), 0, (0, 0)),
                0,
                0
            ),
            "the volume's own cause ends the PUT in the poll that takes its PREPARE: {report:?}"
        );
    });
}

/// Volume withdrawal takes precedence over an existing wait for journal room.
#[test]
fn a_put_that_waits_for_the_journal_s_room_ends_closed_in_the_poll_behind_a_withdrawal() {
    log_scene(|mut scene| {
        open(&scene, LIMITS, (0, SPAN), 0);
        assert_eq!(
            scene.storage.admits_prepare(1, 1),
            Ok(Err(SuffixShort::Room)),
            "premise: the journal is short of room and the log refuses nothing"
        );
        let writes = scene.owner.volume_report().writes_submitted;
        send_prepare(&mut scene, 1, 20, &payload(1_000, 43));
        scene.turns(8);
        let waiting = scene.owner.put_report();
        assert_eq!(
            (
                replies(&mut scene),
                journal_counts(&waiting),
                waiting.run_waiters
            ),
            (Vec::new(), (0, 0, (0, 0), 1, (0, 0)), 1),
            "a volume that takes fills keeps the PUT waiting for the journal's room: {waiting:?}"
        );
        assert_eq!(scene.storage.withdraw(), Readiness::Withheld);
        scene.polls(1);
        let report = scene.owner.put_report();
        assert_eq!(
            (
                replies(&mut scene),
                journal_counts(&report),
                report.run_waiters,
                scene.owner.volume_report().writes_submitted - writes
            ),
            (
                vec![(Kind::PutError, Some(Status::Closed))],
                (1, 0, (0, 0), 1, (0, 0)),
                0,
                0
            ),
            "the claim of the poll behind the withdrawal ends the PUT under the volume's own cause: {report:?}"
        );
    });
}

/// A storage that closed admission behind a PREPARE of several extents is not asked for its log either. The
/// placement's shard hold comes under a required and unopened log and ends `Closed`, the storage's own cause, and
/// neither cause of the log counts. The owner runs with joins off, as the placement refused ahead of its shard hold
/// does.
#[test]
fn a_placement_on_a_closed_storage_ends_closed_under_a_required_and_unopened_log() {
    let (storage, steps, _) = three_extent_storage();
    let config = OwnerConfig {
        lookup_work: steps,
        follow: super::super::parked::FollowConfig::OFF,
        ..OWNER
    };
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serial = scene.begin(1, at, 10);
        let header = scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial));
        scene.inject(1, &header);
        scene.polls(1);
        assert_eq!(
            (replies(&mut scene), scene.live()),
            (Vec::new(), 1),
            "premise: the PREPARE is admitted and its placement waits for a turn"
        );
        (scene.storage.with_suffix(|log| log.hold(true))).expect("premise: a free capture mutex");
        scene.storage.close();
        scene.polls(8);
        assert_eq!(
            replies(&mut scene),
            [(Kind::PutError, Some(Status::Closed))],
            "the storage's own cause ends the placement"
        );
        let report = scene.owner.put_report();
        assert_eq!(
            (
                report.reserve_refused,
                report.reserve_refused_history_unready,
                report.reserve_refused_history_full
            ),
            (1, 0, 0),
            "{report:?}"
        );
    });
}

/// The planted fault of the cases above: a reservation that reads no log, as one that does not ask reads none. The
/// case holds the capture mutex through the PREPARE's turns under a log at its tenure's bound, so the PUT is
/// granted and its payload written, and the check of a refused reservation fails on the READY.
#[test]
#[should_panic(
    expected = "the PREPARE of request 1 draws the PUT ERROR alone and no payload is written"
)]
fn negative_control_a_reservation_that_reads_no_log_fails_the_check_of_a_refused_put() {
    log_scene(|mut scene| {
        open(&scene, LIMITS, (0, REGION), 0);
        assert_eq!(spend(&mut scene, REGION), REGION);
        let before = scene.owner.put_report();
        let upload = upload_under_a_held_mutex(&mut scene, &payload(1_000, 40));
        refusal(&mut scene, &before, 1, &upload);
    });
}
