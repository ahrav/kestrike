//! A second warm load of one checkpoint, behind a first load that lost the entries of one data unit and a tenure
//! that wrote one lost entry's payload unit: what the second load installs and reports, and what a client is then
//! served for the lost entry's key.
//!
//! The case pins what the code does in this history. Two statements bound it. Under `LossIsFaultLocal` of
//! `storage::checkpoint` a checkpoint unit that fails its identity or crc check, or that the device could not read,
//! loses only the entries with a row on it: the statement's subject is the failing unit, and it bounds the loss
//! which that unit causes. In the two loads of this case the report's counts of what a load omits for another cause,
//! apart from the failed units, are zero, which the case requires, but for the entries that C's insert supersedes in
//! `Kept`, which D's report counts and the case requires as well. Row `unit-header` of the corruption table of
//! `storage::recovery` states what a load does with a unit whose record header fails. In this fixture C's load
//! loses exactly the objects with a row on the faulted unit, which the history requires from C's resident set.
//! Under IDENTITY-BEFORE-BYTES of the `storage` module a read exposes payload bytes only behind a record header
//! whose key, incarnation, session and cache version pass the read predicate against the index entry, so an entry
//! installed over another record's bytes serves none of them. Whether a load owes a loss report for an entry that
//! it installs and that every read then refuses lies outside both statements and outside the case's assertions.
//!
//! The history. Tenure A leaves objects 1 to 50 in its checkpoint, whose rows span both data units of the named
//! slot, and is lost. C takes the shard over and loads warm, and the simulated device answers the load's read of
//! the slot's first data unit with success and with every byte changed (`Fault::CorruptSuccess`), while the media
//! keep the unit's bytes. The unit's record header fails on the bytes read, at its magic word, so the load opens,
//! counts that one unit failed, names that mismatch as the unit's damage and installs only the entries with their
//! row on the other data unit, each on the payload unit its row names, and its loss record holds no other count and
//! no cause. C's allocator then lists free the payload unit of each lost entry and of no other object of the cut,
//! which the history requires from the allocator's free set and which leaves those units to C's fills. C opens its
//! suffix, which the store's record names alone, under the session that C's takeover gave C's tenure, and for which
//! it reserves [`RESERVED`] blocks, one more than any arm writes. C publishes a fill of [`FILLED`], the key of no
//! object of the cut, and the history requires from C's resident set that the fill's record took the payload unit
//! of a lost entry. C is lost while its simulated medium holds no command that it accepted and has not yet posted.
//! The reconciler designates a fresh host D, which takes the shard over and loads warm with every read honest, and
//! a client asks D for the lost entry's key.
//!
//! The arms ([`Arm`]) differ in what C's tenure leaves on the media, which the history reads back from the media
//! behind C's end:
//!
//! - `Unwritten`: C ends at the fill's publication. The fill's payload unit is written, and each unit that C's
//!   suffix reserves for a block holds, behind C's end, the bytes it held ahead of C's tenure.
//! - `Removed`: C runs a capture pass, whose start seals its suffix records, and serves 400 rounds, behind which its
//!   simulated medium holds no command of its own and no completion that it has not delivered; it takes an
//!   acknowledged INVALIDATE of the filled key and does the same again. The media then hold the insert whole and a
//!   whole removal of the same entry behind it, in the first two blocks of C's suffix, the insert's at the suffix's
//!   first LSN and the removal's at the next, and the unit of the third block holds the bytes it held ahead of C's
//!   tenure.
//! - `Kept`: C takes the steps of `Removed` with the acknowledged INVALIDATE of another key, that of the first
//!   object of the cut that its load installed. The media then hold the insert whole and, in the block behind it, a
//!   whole removal of that object's entry, and the unit of the third block holds the bytes it held ahead of C's
//!   tenure. The two records do not cancel.
//! - `NoFill`, the control: C publishes no fill, so the unit of the entry D is asked for keeps that entry's record,
//!   and the units of C's reserved blocks keep their bytes as in `Unwritten`.
//!
//! The history holds the units that C's suffix reserves to the arm from two sides. C's device, whose capture the
//! history reads before C is lost, accepted no write that meets a reserved unit behind the blocks the arm writes,
//! the two of `Removed` and of `Kept` and none in the other arms. On the media behind C's end each of those units
//! holds the bytes it held ahead of C's tenure, and the whole blocks are those the arm writes, at the suffix's first
//! LSNs.
//!
//! In every arm the history claims the record on the lost entry's payload unit by its header's own checks, under
//! the record configuration of the harness's volume, and requires the key and the session which that header names:
//! the fill's under C's session, and in the control the entry's own under tenure A's. It then holds that header, by
//! the header checks the case makes through `verify_header`, at the lengths the case gives, to the one first extent
//! of an object of this harness's one size, one unit long, and requires behind the header the object's bytes under
//! the verified header's checksum of them. In `Removed` and in `Kept` the insert that C's suffix holds on the media
//! names the identity which that header names, whole: its key, its allocation word, its session and its cache
//! version.
//!
//! `Unwritten` and `Removed` are the fill arms in which no entry of C's suffix claims the unit at D's replay: the
//! insert never reached the media, or a whole removal excludes it (FRONTIER of `storage::recovery::delta_replay`).
//! Between them lies the end in which the insert is whole on the media and no removal of its entry follows it;
//! there the replay gives the unit to the filled key and supersedes the lost entry (ONE-OWNER of the same module).
//! `Kept` runs that end, with the removal of another entry of the cut behind the insert.
//!
//! In `Unwritten` and in `Removed` D's load reads the data unit whole, reports no failed and no unread unit
//! and installs all 50 entries, and beside those installs and one unflushed tail of C's suffix its
//! loss record holds no other count and no cause, so it counts no entry omitted and none withheld.
//! D then holds resident the 50 objects of the cut and no other slot, each on the payload unit its
//! checkpoint row names, so the lost entry is resident again on its unit, which holds
//! the fill's record. The GET of its key ends with no byte handed out, and the entry keeps its extent: ahead of the
//! GET and behind it the entry's slot names the unit with a length of one unit and D's allocator holds the unit,
//! absent from the allocator's free set. In every arm D's report counts one unflushed tail of C's suffix, since no
//! arm writes the suffix's last reserved block, and the arms differ in where that hole lies and in the certified
//! end. In `Unwritten`, as in the control, the hole is the suffix's first block, and the load raises no certified
//! end. In `Removed`, as in `Kept`, the hole is the third block, behind the removal's, and the load raises one, C's
//! suffix through the block of the removal, one block below the suffix's recorded end. A load reads a predecessor's
//! suffix from the checkpoint's cut upward, and the blocks from there up to a certified end are those it read whole.
//! A load's reader reads the unit of each LSN that the replay reads (`lsns` of `storage::recovery::delta_replay`),
//! the blocks behind a hole among them, which here are the three blocks that C's suffix reserves, and in every arm
//! D's device delivers a read of the unit of each, the block of the hole among them. What the case observes in
//! `Removed` is the reads that D's device delivered over the units of both whole blocks, one tail and the end past
//! the removal. A load that does not walk C's suffix counts no tail, and it raises the suffix's recorded end where
//! the ancestry it is handed holds C's suffix and no end where it does not, so the one tail and the end past the
//! removal exclude both; they do not show where the replay began. The reads are the device's: the case does not
//! hold the bytes that the replay took for an LSN to the read of that LSN's unit. The observations of `Removed` do
//! not show apart that the replay applied both records: a replay that applies the insert and its removal and a
//! replay that walks the blocks and applies neither leave the same counts, the same end, the same entries, the same
//! allocator and the same GET.
//!
//! In `Unwritten` and in `Removed` the client's outcome is `Missing` and over the GET the owner's count of lookup
//! false positives rises by one. The owner answers a first header that names another key `Missing`, as a lookup's
//! fingerprint false positive, and any other failing header check `IntegrityError`, and the client reads the wire
//! statuses `Missing` and `Expired` of a GET that handed out no byte as the one outcome `Missing`. A lookup that
//! finds no entry also ends `Missing`, and the owner counts a false positive only for a first header that names
//! another key, so the count tells this end from a lookup's miss. The history fixes which of the header checks that
//! the case makes through `verify_header`, at the lengths the case gives, the fill's header fails: it verifies the
//! header on the media as a first extent of this harness's one object size, so the header passes those of them
//! ahead of its key, and the header names another key. The volume's own read also holds the end of the record that
//! the header claims against the record end of the slot it reads, ahead of the key. In the control the same GET
//! returns the entry's exact bytes and the count stays. In every arm but `Kept` D's device delivers with success a
//! read whose range covers the first-extent header on the asked entry's payload unit, and the device accepted the
//! read between the client's admission of the GET and the end of the round in which the client has its outcome. The
//! owner's count is sampled at the same two points, so its rise over the GET is its rise between them. The case
//! compares that read's range and its delivery: it does not compare the bytes the device returned for the read, and
//! it does not tie the owner's count to that read.
//!
//! The two records of `Kept` do not cancel, so what D holds and reports shows each of them applied. D's load reads the
//! data unit whole and reports no failed and no unread unit. The insert gives the fill's payload unit to the filled
//! object. D holds that object resident on the unit, with a length of one unit and the unit held by D's allocator, and
//! holds no slot of an object of the cut whose entry the insert supersedes: the lost entry on that unit and another
//! entry, in the insert's slot, whose payload unit D's allocator lists free; D's report counts both as superseded. The
//! removal excludes its entry: D holds no slot of that object, D's allocator lists the object's payload unit free, and
//! D's report counts no entry omitted. That count tells the replay's exclusion from the load's own. The INVALIDATE
//! that C had acknowledged also stands in the coverage of the store's record, by which a load omits a covered entry
//! that its replay left in the cut and counts it omitted, so without the exclusion that object's slot is still absent
//! and its payload unit free, and the count reads one. D installs one entry for each other object of the cut and the
//! filled object's, and beside those installs, the one tail and the superseded entries its loss record holds no other
//! count and no cause. The GET of the lost entry's key ends `Missing` by a lookup that finds no entry: the owner's
//! count stays, and among the reads D's device accepts from the client's admission of the GET through the end of the
//! round in which the client has its outcome, none delivered with success by then covers the first-extent header on
//! the unit. The arm runs twice more, once under each of two planted defects of the replay (`Plant` of
//! `storage::recovery::delta_replay`), and the case requires that it fail each time at its assertion of what the
//! dropped record leaves, with the reading specified for that run: under `DropInserts`, which takes each insert out
//! ahead of its application, at what the insert leaves, and under `NoExclusion`, under which no record excludes, at
//! what the removal leaves. The two runs suppress one record's effect apiece after decode; neither suppresses both.
//!
//! The fill's header differs from the lost entry in its key, its allocation word and its session together, so
//! `Unwritten` and `Removed` show the counted key refusal, not the effect of any one difference in isolation. Each of
//! the three has a case in whose read the record differs from the identity the read expects in that field alone: the
//! key in
//! `net::missing_collision_tests::a_get_of_a_colliding_key_ends_missing_and_the_resident_key_still_reads_its_bytes`,
//! the allocation word in `storage::hit_tests::a_stale_earlier_incarnation_record_at_a_lease_s_extent_is_refused`, and
//! the session, with a found session that the reader's own checks of it admit, in
//! `storage::hit_tests::a_new_storage_and_session_over_old_device_bytes_trusts_nothing`.
//!
//! The case's assertions are each load's own report, the certified ends D's load raises, each cut object's resident
//! unit, if any, at C and at D and the count of the resident slots of each, C's allocator's free set over the payload
//! units of the cut's objects, the extent of the slot on the asked payload unit at D and D's allocator's hold of that
//! unit, the record on that unit, the session and the width of the one suffix that the store's record names, the
//! writes that C's device accepted, the units that C's suffix reserves on the media with the reads of them that D's
//! device delivered, and the client's outcome and bytes with, between the client's admission of the GET and the end of
//! the round in which the client has its outcome, the rise of the owner's count of lookup false positives, the rise by
//! one in its registration's count of protected intervals for the GET's lookup, and whether D's device accepted and
//! delivered with success a read covering the asked unit's header; the history oracle's
//! verdict on the history lies outside them. In `Kept` the slot on the lost entry's payload unit is the filled
//! object's, the case requires that no such read of the header is delivered, and the assertions are also what the
//! insert and the removal each leave at D, with the arm's failure at each under the plant that drops it; across the
//! three fill arms the case requires the same asked entry. The fault is the history's own, armed
//! by [`attached_under_a_corrupt_read`] outside the world's list of lies ([`World::lies`]), which holds a lie for a
//! history's last successor alone, and the history holds no damage row for it: here a second successor follows the
//! one whose read is faulted.

use super::*;
use crate::storage::checkpoint::{SuffixBounds, UnitDamage};
use crate::storage::device::sim::{Capture, Captured};
use crate::storage::owner_fixture::units_free;
use crate::storage::record::{
    ExpectedHeader, ExtentPosition, HeaderMismatch, RecordIdentity, verify_header,
};
use crate::storage::warm_sim::{
    SuffixRecord, block_unit, invalidation_of, prefix, whole_block_records,
};

/// The object C fills: no object of tenure A's cut.
const FILLED: u8 = 51;

/// The blocks that the store's record reserves for C's suffix: one more than `Removed` and `Kept` write, the
/// insert's and the removal's, so every arm leaves a hole below the suffix's recorded end.
const RESERVED: u64 = 3;

/// The byte that a read under `Fault::CorruptSuccess` XORs into each byte it returns.
const CHANGED: u8 = 0x5A;

/// What the insert of `Kept` leaves at D. The arm's assertion of it is the one that fails under the replay's plant
/// `DropInserts`.
const INSERT_LEAVES: &str = "the insert of C's suffix leaves the filled object on the asked object's payload unit \
                             and no slot of an object of the cut that it supersedes, and each such object's \
                             payload unit other than the asked object's is free";

/// What the removal of `Kept` leaves at D. The arm's assertion of it is the one that fails under the replay's plant
/// `NoExclusion`.
const REMOVAL_LEAVES: &str = "the removal of C's suffix leaves no slot of its object and the object's payload unit \
                              free, and D's report counts no entry omitted";

/// What C's tenure does behind its load.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Arm {
    /// C publishes the fill and ends with no further step.
    Unwritten,
    /// C publishes the fill, seals and writes its insert, takes an acknowledged INVALIDATE of the filled key, and
    /// seals and writes the removal.
    Removed,
    /// C publishes the fill, seals and writes its insert, takes an acknowledged INVALIDATE of the first object of the
    /// cut that its load installed, and seals and writes that removal. The insert stays whole on the media with no
    /// removal of its own entry behind it.
    Kept,
    /// The control: C publishes no fill, and D is asked for this object, one that C's load lost.
    NoFill(u8),
}

impl Arm {
    /// The count of the blocks of its suffix that C writes in the arm, from the suffix's first LSN upward: the
    /// insert's and the removal's in `Removed` and in `Kept`, and none in the other arms.
    fn blocks(self) -> u64 {
        match self {
            Self::Removed | Self::Kept => 2,
            Self::Unwritten | Self::NoFill(_) => 0,
        }
    }
}

/// The device range of unit `unit`, as its first byte and one past its last.
fn unit_bytes(unit: u32) -> (u64, u64) {
    let start = u64::from(unit) * IO_UNIT as u64;
    (start, start + IO_UNIT as u64)
}

/// The device ranges, each as its first byte and one past its last, of the reads that `capture` holds accepted at
/// or behind its event `from` and delivered with success.
fn delivered_reads(capture: &Capture, from: usize) -> Vec<(u64, u64)> {
    let delivered = successes(capture);
    (capture.events.iter().skip(from))
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ordinal,
                ..
            } if delivered.contains(&ordinal) => Some((device.start(), device.end())),
            _ => None,
        })
        .collect()
}

/// Whether one range of `ranges` covers the bytes from `start` to `end`.
fn covers(ranges: &[(u64, u64)], (start, end): (u64, u64)) -> bool {
    (ranges.iter()).any(|&(from, to)| from <= start && end <= to)
}

/// C's takeover and C's tenure once its bootstrap ended, as [`attached_from`] runs them, with
/// `Fault::CorruptSuccess` armed on the bootstrap's read of device unit `unit`: the device answers that read with
/// success and with every byte changed, and the media keep the unit's bytes.
fn attached_under_a_corrupt_read<'w>(
    world: &mut World,
    ground: (&'w Grounds, &'w Pools<'w>),
    unit: u32,
) -> Serving<'w> {
    let at_rest = world.unit(unit);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let mut serving = open(world, ground, taken, Source::Named, 0);
    let _inline = Inline::set();
    let mut armed = 0;
    for _ in 0..2_000 {
        if !serving.owner.readiness().initializing() {
            break;
        }
        let ready = serving.control.ready(Stage::Execute);
        let candidates = serving.control.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            if reads_unit(&candidate, unit) {
                serving.control.fault(token, Fault::CorruptSuccess);
                armed += 1;
            }
        }
        serving.step();
    }
    let ended = !serving.owner.readiness().initializing();
    assert!(ended, "premise: C's bootstrap finished");
    assert_eq!(
        armed, 2,
        "premise: the read of C's bootstrap and its second read of the failed unit were armed with the fault"
    );
    let kept = world.unit(unit) == at_rest;
    assert!(kept, "premise: the media keep unit {unit}'s bytes");
    serving
}

/// For each object of `objects`, in their order, the first device unit of the first slot, in slot order, that
/// `serving`'s storage holds resident with the fingerprint the object's key routes to, and `None` where it holds
/// none; beside them the count of the slots the storage holds resident. One copy of the storage's slot facts gives
/// both.
///
/// # Panics
///
/// When the storage routes no key or its pool is not live.
fn units_of(serving: &Serving<'_>, objects: &[u8]) -> (Vec<(u8, Option<u64>)>, usize) {
    let resident = serving.resident();
    let unit = |&n: &u8| {
        let route = serving.storage.fingerprint_of(&object_key(n));
        let fingerprint = route.expect("premise: the key routes").2;
        let held = (resident.iter()).find_map(|&(of, unit)| (of == fingerprint).then_some(unit));
        (n, held)
    };
    (objects.iter().map(unit).collect(), resident.len())
}

/// The first device unit of the first slot, in slot order, that `serving`'s storage holds resident with the
/// fingerprint object `n`'s key routes to, and `None` when it holds none.
///
/// # Panics
///
/// When the storage routes no key or its pool is not live.
fn unit_of(serving: &Serving<'_>, n: u8) -> Option<u64> {
    units_of(serving, &[n]).0[0].1
}

/// The first device unit and the length in units of the first slot, in slot order, that `serving`'s storage holds
/// resident with the fingerprint object `n`'s key routes to, both from one slot fact, and `None` when it holds none.
///
/// # Panics
///
/// When the storage routes no key or its pool is not live.
fn extent_of(serving: &Serving<'_>, n: u8) -> Option<(u64, u32)> {
    let route = serving.storage.fingerprint_of(&object_key(n));
    let fingerprint = route.expect("premise: the key routes").2;
    let mut facts = Vec::new();
    (serving.storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
    facts.iter().find_map(|fact| {
        let held = fact.resident && fact.fingerprint == fingerprint;
        held.then_some((fact.device_unit, fact.len_units))
    })
}

/// What the history keeps of C's tenure, read from C's side before the tenure drops.
struct Ended {
    /// The lost object whose key D is asked for: in a fill arm the one whose payload unit the fill took, in the
    /// control the arm's own.
    asked: u8,
    /// The object whose acknowledged INVALIDATE C took: the filled one in `Removed`, in `Kept` the first object of
    /// the cut that C's load installed, and none in the other arms.
    invalidated: Option<u8>,
    /// C's tenure, with the session that C's takeover gave it.
    tenure: Tenure,
    /// The device range, as its first byte and one past its last, of each write that C's device accepted over the
    /// tenure, from the device's capture.
    writes: Vec<(u64, u64)>,
}

/// C's tenure in `arm`: its takeover, its warm load under the corrupt read of the named slot's first data unit,
/// and what the arm has it do behind the load. The tenure drops at the return, which is the loss of C's host.
/// Returns what the history keeps of the tenure ([`Ended`]), read ahead of the return.
///
/// # Panics
///
/// - when C's load ends other than open with that one unit failed by its header;
/// - when C holds an object of the cut otherwise than its checkpoint row gives: an object with its row on the unit
///   resident, or another object elsewhere than on the payload unit its row names;
/// - when C holds resident another count of slots than one for each object of the cut that its load did not lose;
/// - when C's loss record is other than the expected one: the one failed unit; as its damage the unit's header
///   mismatch at the magic word, with the word that the unit's bytes on the media give once the fault has changed
///   each byte; one entry installed for each object the load did not lose; and no other count and no cause. The
///   expected record carries one member over from the report, `cold_root`, the cold attach's decision on the
///   volume's root pair;
/// - when C's allocator lists free the payload units of other objects of the cut than those the load lost;
/// - in a fill arm, when the fill's unit is the payload unit of no lost object;
/// - when, at the tenure's end, C's simulated medium holds a command that it accepted and has not yet posted.
///
/// Each premise of the arm panics where it fails to form: an object of the cut has its row off the faulted unit,
/// C's suffix opens, the fill publishes and is resident, the INVALIDATE removes the entry it names, the filled one
/// in `Removed` and in `Kept` the first object of the cut that C's load installed, and is acknowledged, C's
/// simulated medium holds no command and no undelivered completion behind the rounds that follow each capture pass
/// of `Removed` and of `Kept`, the control's object is one that the load lost, and C's device capture holds every
/// command of the tenure.
fn first_successor(world: &mut World, arm: Arm) -> Ended {
    let faulted = row_unit(world.a.named, 0);
    // A load checks a unit's record header first at its magic word, the unit's first eight bytes, so the header of
    // the bytes the faulted read returns fails there, with the changed word found.
    let at_rest = world.unit(faulted);
    let magic: [u8; 8] = std::array::from_fn(|at| at_rest[at] ^ CHANGED);
    let damage = UnitDamage::Header {
        unit: world.slot_unit(faulted),
        mismatch: HeaderMismatch::Magic {
            found: u64::from_le_bytes(magic),
        },
    };
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = attached_under_a_corrupt_read(world, (&grounds, &pools), faulted);
    let outcome = activate(world, &mut serving, Source::Named);
    let report = serving.owner.recovery_report().warm;
    let by_header = matches!(
        report.first_damage,
        Some(UnitDamage::Header { unit, .. }) if unit == world.slot_unit(faulted)
    );
    assert!(
        outcome == MetadataOutcome::Open
            && (report.failed_units, report.unread_units) == (1, 0)
            && by_header,
        "{arm:?}: C's load opens with the faulted unit alone failed, by its header: {outcome:?}, {report:?}"
    );
    let cut: Vec<u8> = world.objects.iter().map(|object| object.n).collect();
    let lost: Vec<u8> = world.rows_on(faulted).map(|object| object.n).collect();
    let (held, slots) = units_of(&serving, &cut);
    let rows: Vec<(u8, Option<u64>)> = (cut.iter())
        .map(|&n| {
            let payload = u64::from(world.units(n).1);
            (n, (!lost.contains(&n)).then_some(payload))
        })
        .collect();
    assert_eq!(
        held, rows,
        "{arm:?}: C holds each object of the cut with its row off the faulted unit on the payload unit that row \
         names, and no object with its row on the faulted unit"
    );
    assert!(
        lost.len() < cut.len(),
        "premise: an object of the cut has its row off the faulted unit"
    );
    assert_eq!(
        slots,
        cut.len() - lost.len(),
        "{arm:?}: C holds resident one slot for each object of the cut that its load did not lose, and no other \
         slot"
    );
    // `cold_root` is the cold attach's decision on the volume's root pair, which states no loss, so it is the one
    // member carried over from the report.
    let mut accounted = crate::storage::RecoveryReport::default().warm;
    (accounted.failed_units, accounted.first_damage) = (1, Some(damage));
    accounted.second_reads = 1;
    accounted.installed = (cut.len() - lost.len()) as u64;
    accounted.cold_root = report.cold_root;
    accounted.slot_version = Some(0);
    assert_eq!(
        report, accounted,
        "{arm:?}: C's loss record holds the one failed unit, as its damage the header mismatch at the magic word \
         that the unit's bytes on the media give under the fault, the one second read of that unit, one entry \
         installed for each object the load did not lose, and no other count and no cause"
    );
    // The allocator counts units from the pool's first, behind the volume's metadata prefix.
    let free: Vec<u8> = (world.objects.iter().map(|object| object.n))
        .filter(|&n| units_free(serving.storage, (u64::from(world.units(n).1) - prefix(), 1)))
        .collect();
    assert_eq!(
        free, lost,
        "{arm:?}: C's allocator lists free the payload unit of each object its load lost and of no other object \
         of the cut"
    );
    let bounds = SuffixBounds {
        step: RESERVED,
        ..suffix_bounds()
    };
    assert!(
        serving.open_suffix_under_refused_bounds(&world.records, bounds),
        "premise: C's suffix opens"
    );
    let asked = if let Arm::NoFill(asked) = arm {
        assert!(
            lost.contains(&asked),
            "premise: the control asks for an object that C's load lost"
        );
        asked
    } else {
        // `Volume::replaced` ends the hold before the fill to simulate a premature hand-out.
        serving.owner.replaced();
        assert!(serving.fill(world, FILLED), "premise: C publishes the fill");
        let unit = unit_of(&serving, FILLED).expect("premise: the fill is resident");
        let units: Vec<(u8, u32)> = lost.iter().map(|&n| (n, world.units(n).1)).collect();
        let taken = units
            .iter()
            .find(|&&(_, payload)| u64::from(payload) == unit);
        let Some(&(asked, _)) = taken else {
            panic!(
                "{arm:?}: C's fill took unit {unit}, the payload unit of no object its load lost, each with its \
                 unit: {units:?}"
            );
        };
        asked
    };
    let invalidated = match arm {
        Arm::Removed => Some(FILLED),
        Arm::Kept => cut.iter().copied().find(|n| !lost.contains(n)),
        Arm::Unwritten | Arm::NoFill(_) => None,
    };
    if let Some(invalidated) = invalidated {
        serving.capture_pass();
        serving.run_until_quiet();
        assert_eq!(
            hold(&mut serving, invalidated),
            Ok(true),
            "premise: the INVALIDATE removes the entry of object {invalidated}"
        );
        let mut client = store_client(&world.records);
        assert!(
            publish(world, &mut serving, invalidated, &mut client),
            "premise: the INVALIDATE is acknowledged"
        );
        serving.capture_pass();
        serving.run_until_quiet();
    }
    serving.idle_device();
    let capture = serving.control.capture();
    assert!(
        !capture.overflow,
        "premise: C's device capture holds every command of its tenure"
    );
    let writes = (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } => Some((device.start(), device.end())),
            _ => None,
        })
        .collect();
    Ended {
        asked,
        invalidated,
        tenure: serving.tenure,
        writes,
    }
}

/// One arm of the module's history. Returns the object D was asked for. `ends` is the arm's check of the GET's
/// end: it takes the asked object, the client's outcome and the bytes the client surfaced, and the arm calls it
/// right behind the GET's end, ahead of every other comparison behind the GET.
///
/// # Panics
///
/// Beside the panics of [`first_successor`]:
///
/// - when the store's record names other than one suffix, names it under another session than the one that C's
///   takeover gave C's tenure, or reserves for it another count of blocks than [`RESERVED`];
/// - when the asked object's payload unit holds another record than the arm leaves there, the fill's under C's
///   session or, in the control, the object's own under A's: when the unit's record header fails a check of its
///   own under the volume's record configuration or names another key or session, when the header fails a check
///   that `verify_header` makes of it as the first extent, one unit long, of an object with this harness's metadata
///   and body lengths, and when the bytes behind the header are other than the object's or fail the verified
///   header's checksum of them;
/// - when the media behind C's end hold other whole blocks of C's suffix than the arm's: none, or in `Removed` and
///   in `Kept` one at the suffix's first LSN and one at the next, which hold the fill's insert on that unit and a
///   removal for an invalidation, in `Removed` of the filled entry and in `Kept` of the cut's entry of the object
///   whose INVALIDATE C took;
/// - when, in `Removed` or in `Kept`, that insert names another identity than the record header on the asked
///   object's payload unit names, in its key, its allocation word, its session or its cache version;
/// - when C's device accepted a write that meets a unit that C's suffix reserves behind the blocks the arm writes,
///   the third reserved unit in `Removed` and in `Kept` and each of the three in the other arms, or when such a
///   unit holds other bytes behind C's end than ahead of C's tenure;
/// - when D's load ends other than open with no failed and no unread unit and no damage named;
/// - when D's device capture is cut short, or holds for a block that C's suffix reserves, whole on the media or
///   not, no read delivered with success whose byte range covers the block's unit;
/// - in `Kept`, when the insert supersedes no object of the cut beside the asked one, or supersedes one with its
///   row off the faulted unit, which C's load did not lose, when D holds no slot of the
///   filled object or holds it elsewhere than on the asked object's payload unit, or holds a slot or the payload
///   unit of an object of the cut whose entry names that unit or the insert's slot, the insert's own unit apart
///   ([`INSERT_LEAVES`]), and when D holds a slot of the object whose INVALIDATE C took, D's allocator holds that
///   object's payload unit or D's report counts an entry omitted ([`REMOVAL_LEAVES`]);
/// - when D's report of C's suffix holds other counts than one unflushed tail and, in `Kept`, one superseded entry
///   for each object of the cut that the insert supersedes, or D's load raises other certified ends than the
///   arm's, in `Removed` and in `Kept` C's suffix through the block of the removal, one block below the suffix's
///   recorded end, and in the other arms none;
/// - when D's loss record holds a count or a cause beside those counts and the entries installed, such as an entry
///   omitted or withheld: 50 entries in the arms other than `Kept`, and in `Kept` one for each object of the cut
///   that the insert does not supersede and the removal does not exclude and one for the filled object. As at C,
///   the expected record carries `cold_root` over from the report;
/// - when, ahead of the GET, D holds resident other slots than those of the entries its load installs, or holds an
///   object of the cut elsewhere than on the payload unit its checkpoint row names;
/// - when, ahead of the GET or behind it, the slot of the object that D holds on the asked object's payload unit,
///   the filled object in `Kept` and the asked one in the other arms, names another first unit than that unit or
///   another length than one unit, or D's allocator lists the unit free. Every object of this harness holds one
///   payload unit, so the unit is the entry's whole extent;
/// - when `ends` panics: the test's fill arms refuse an outcome other than `Missing` and any surfaced byte, and its
///   control an outcome other than `Complete` and bytes other than the asked object's;
/// - when the rise of the owner's count of lookup false positives is other than the arm's, one in `Unwritten` and
///   in `Removed` and none in `Kept` and in the control, between two samples: behind the client's admission of the
///   GET, and behind the round in which the client has its outcome;
/// - when, between the same two samples, the owner's registration enters other than one protected interval, of
///   which it enters one for each lookup that reaches its pin and none for a GET refused ahead of its lookup;
/// - when D's device capture holds, among the reads it accepted between the same two samples, in the arms other
///   than `Kept` none delivered with success whose byte range covers the first-extent header on the asked object's
///   payload unit, and in `Kept` one that covers it.
fn second_load(arm: Arm, ends: impl FnOnce(u8, Fetched, &[u8])) -> u8 {
    let mut world = World::new(50, false);
    let at_rest = world.a.media.borrow().to_vec();
    let Ended {
        asked,
        invalidated,
        tenure,
        writes,
    } = first_successor(&mut world, arm);
    let held = world.units(asked).1;
    let ancestry = restart_tests::shard_now(&world.records).ancestry;
    let [suffix] = ancestry.as_slice() else {
        panic!("premise: the record names C's suffix alone: {ancestry:?}");
    };
    assert_eq!(
        tenure_of(suffix.session),
        tenure,
        "{arm:?}: the one suffix that the store's record names is of the session that C's takeover gave C's \
         tenure: {suffix:?}"
    );
    assert_eq!(
        suffix.end - suffix.start,
        RESERVED,
        "premise: the record reserves {RESERVED} blocks for C's suffix: {suffix:?}"
    );
    let (written, session) = match arm {
        Arm::Unwritten | Arm::Removed | Arm::Kept => (FILLED, suffix.session),
        Arm::NoFill(_) => (asked, world.a.named.session),
    };
    let unit = world.unit(held);
    let payload = content(written, first(written));
    // The harness builds its storage over the test volume, whose record configuration its payload records take.
    let config = crate::storage::test_volume(IO_UNIT, 1).record.validate();
    let config = config.expect("premise: the test volume's record configuration is valid");
    let crc = Crc32c::detect();
    let claimed = claim_header(crc, &config, &unit).unwrap_or_else(|mismatch| {
        panic!(
            "{arm:?}: the record header on unit {held}, object {asked}'s payload unit, fails a check of its own: \
             {mismatch:?}"
        )
    });
    assert_eq!(
        (claimed.identity.key, claimed.identity.session),
        (object_key(written), session),
        "{arm:?}: the record header on unit {held}, object {asked}'s payload unit, names object {written}'s key \
         and its writer's session"
    );
    // Every record of this harness is the one first extent of an object of one size, one unit long. The case holds
    // the header to that extent by the header checks it makes through `verify_header`, at the lengths the case
    // gives. The volume's own read also holds the end of the record that the header claims against the record end of
    // the slot it reads, ahead of the key. The identity the header is held to is its own, whose key and session the
    // comparison above fixed, with its writer's session as the reader's.
    let lengths = (METADATA, BODY as u32);
    let first_extent = ExpectedHeader {
        identity: claimed.identity,
        reader: session,
        position: ExtentPosition::FIRST,
        len_units: 1,
        lengths: Some(lengths),
    };
    let verified = verify_header(crc, &config, &unit, &first_extent).unwrap_or_else(|mismatch| {
        panic!(
            "{arm:?}: the record header on unit {held}, object {asked}'s payload unit, fails a check that \
             `verify_header` makes of it as the first extent, one unit long, of an object of this harness's \
             lengths: {mismatch:?}"
        )
    });
    let start = config.layout(lengths.0, lengths.1).header_bytes();
    let body = unit.get(start..start + payload.len());
    assert!(
        body.is_some_and(|body| body == payload && verified.verify_chunk(crc, 0, body).is_ok()),
        "{arm:?}: behind its header, unit {held}, object {asked}'s payload unit, holds object {written}'s bytes \
         under the verified header's checksum of them"
    );
    let whole: Vec<(u64, Vec<SuffixRecord>)> = (suffix.start..suffix.end)
        .filter_map(|lsn| {
            let block = world.unit(block_unit(lsn));
            Some((lsn, whole_block_records(&block, suffix.session, lsn)?))
        })
        .collect();
    // The arm writes the first blocks of the reservation: the insert's at the suffix's first LSN and the removal's
    // at the next in `Removed` and in `Kept`, and none in the other arms.
    let written = suffix.start..suffix.start + arm.blocks();
    let lsns: Vec<u64> = whole.iter().map(|&(lsn, _)| lsn).collect();
    assert!(
        lsns.iter().copied().eq(written.clone()),
        "{arm:?}: the whole blocks of C's suffix on the media are those at the LSNs the arm writes, {written:?}, \
         in `Removed` and in `Kept` the suffix's first LSN and the next: {lsns:?}"
    );
    let records: Vec<&[SuffixRecord]> = whole.iter().map(|(_, records)| &records[..]).collect();
    let cut_entry = |n: u8| (world.a.entries.iter()).find(|entry| entry.key == object_key(n));
    // In `Kept`, the object of the cut whose INVALIDATE C took, beside the cut's entry of it. In `Removed` the
    // INVALIDATE is of the filled object, an object of no cut, and the removal is of the insert's own entry.
    let other = match (arm, invalidated) {
        (Arm::Kept, Some(n)) => Some((n, cut_entry(n).expect("premise: an object of the cut"))),
        _ => None,
    };
    let blocks = match (arm, &records[..]) {
        (Arm::Unwritten | Arm::NoFill(_), []) => true,
        (Arm::Removed | Arm::Kept, [insert, removal]) => matches!(
            insert,
            [SuffixRecord::Insert(entry)] if entry.key == object_key(FILLED)
                && payload_unit(entry) == held
                && removal[..] == [invalidation_of(other.map_or(entry, |(_, of)| of))]
        ),
        _ => false,
    };
    assert!(
        blocks,
        "{arm:?}: the whole blocks of C's suffix on the media hold the arm's records, none or the fill's insert on \
         unit {held} in the first and a removal for an invalidation in the second, in `Removed` of the insert's \
         own entry and in `Kept` of the cut's entry of object {invalidated:?}, each with its LSN: {whole:?}"
    );
    // Behind the blocks the arm writes, the third in `Removed` and in `Kept` and all three in the other arms, C's
    // device accepted no write that meets a unit the suffix reserves, and each such unit holds the bytes it held
    // ahead of C's tenure.
    let met: Vec<(u64, (u64, u64))> = (written.end..suffix.end)
        .flat_map(|lsn| {
            let (start, end) = unit_bytes(block_unit(lsn));
            let meets = move |&&(from, to): &&(u64, u64)| from < end && start < to;
            writes.iter().filter(meets).map(move |&write| (lsn, write))
        })
        .collect();
    assert!(
        met.is_empty(),
        "{arm:?}: C's device accepted no write that meets a unit that C's suffix reserves behind the blocks the \
         arm writes; each such block beside the byte range of a write that meets its unit: {met:?}"
    );
    let rewritten: Vec<u64> = (written.end..suffix.end)
        .filter(|&lsn| {
            let unit = block_unit(lsn);
            let at = unit as usize * IO_UNIT;
            world.unit(unit)[..] != at_rest[at..at + IO_UNIT]
        })
        .collect();
    assert!(
        rewritten.is_empty(),
        "{arm:?}: each unit that C's suffix reserves behind the blocks the arm writes holds the bytes it held \
         ahead of C's tenure; the blocks whose unit holds others: {rewritten:?}"
    );
    // The objects of the cut whose entry the insert of `Kept` supersedes at D's replay, each beside its payload
    // unit: the one on the insert's payload unit and the one in its slot (ONE-OWNER of
    // `storage::recovery::delta_replay`). In no other arm does an insert of C's suffix supersede an entry of the
    // cut: `Unwritten` and the control leave none on the media, and in `Removed` the insert's own removal excludes
    // it.
    let mut superseded: Vec<(u8, u32)> = Vec::new();
    // The arms other than `Removed` and `Kept` hold no whole block and check nothing here.
    if matches!(arm, Arm::Removed | Arm::Kept) {
        let [[SuffixRecord::Insert(entry)], ..] = &records[..] else {
            panic!(
                "{arm:?}: the first whole block of C's suffix on the media is other than the one insert whose \
                 identity the case compares; the first whole block found: {:?}",
                records.first()
            );
        };
        let inserted = RecordIdentity {
            key: entry.key,
            allocation: entry.allocation,
            session: entry.session,
            version: entry.version,
        };
        assert_eq!(
            inserted, claimed.identity,
            "{arm:?}: the insert of C's suffix names the identity that the record header on unit {held} names, \
             whole: its key, its allocation word, its session and its cache version"
        );
        if arm == Arm::Kept {
            superseded = (world.objects.iter())
                .filter_map(|object| {
                    let of = cut_entry(object.n)?;
                    let meets = payload_unit(of) == held || of.slot() == entry.slot();
                    meets.then(|| (object.n, payload_unit(of)))
                })
                .collect();
            assert!(
                superseded.iter().any(|&(n, _)| n != asked),
                "premise: the insert names the slot of another object of the cut than object {asked}, so that \
                 it supersedes one entry by its payload unit and one by its slot: {superseded:?}"
            );
            // C holds the slot of each entry that its load installed, so an entry of the cut in the slot that C's
            // fill took is one that C's load lost, as the asked one is: its row lies on the faulted unit.
            let faulted = row_unit(world.a.named, 0);
            assert!(
                (superseded.iter()).all(|&(n, _)| world.units(n).0 == faulted),
                "premise: each object of the cut that the insert supersedes is one that C's load lost, with its \
                 row on unit {faulted}: {superseded:?}"
            );
        }
    }
    // In `Kept`, the object whose removal follows the insert, beside its payload unit.
    let excluded = other.map(|(n, of)| (n, payload_unit(of)));
    // The objects of the cut that D's load does not install: in `Kept` those that the insert supersedes and the
    // one that the removal excludes, and none in the other arms.
    let gone: Vec<u8> = (superseded.iter().map(|&(n, _)| n))
        .chain(excluded.map(|(n, _)| n))
        .collect();
    // The object that D holds on the asked object's payload unit: the filled one in `Kept`, whose insert D's replay
    // applies, and the asked one in the other arms.
    let holder = if arm == Arm::Kept { FILLED } else { asked };
    // In `Removed` and in `Kept` the end the case expects is the LSN past the removal's block, one block below the
    // suffix's recorded end. The module comment says what that end, the one tail and D's reads show of D's load
    // and what they do not.
    let certified: Vec<(u64, u64)> = match arm {
        Arm::Removed | Arm::Kept => vec![(suffix.session, written.end)],
        Arm::Unwritten | Arm::NoFill(_) => Vec::new(),
    };
    // Every arm leaves a hole below the suffix's recorded end, which D's load counts as one unflushed tail.
    let tails = 1;
    // Each object of the cut beside the payload unit that D holds it on: the unit its checkpoint row names, and
    // none for an object that D's load does not install. C's fill is an object of no cut and has no row.
    let rows: Vec<(u8, Option<u64>)> = (world.objects.iter())
        .filter_map(|object| {
            let unit = u64::from(object.units?.1);
            Some((object.n, (!gone.contains(&object.n)).then_some(unit)))
        })
        .collect();
    let cut: Vec<u8> = rows.iter().map(|&(n, _)| n).collect();
    // The entries that D's load installs: one for each object of the cut that it does not leave out and, in `Kept`,
    // the filled object's.
    let installed = cut.len() - gone.len() + usize::from(arm == Arm::Kept);
    world.designate_fresh();
    serve_taken(&mut world, d_host(), |world, serving, load| {
        let report = serving.owner.recovery_report().warm;
        let loss = (
            report.failed_units,
            report.unread_units,
            report.first_damage,
        );
        assert!(
            load == MetadataOutcome::Open && loss == (0, 0, None),
            "{arm:?}: D's load opens, reports no failed and no unread unit and names no damage: {load:?}, \
             {report:?}"
        );
        // The device's own record of D's reads stands ahead of what the load reports of C's suffix.
        let capture = serving.control.capture();
        assert!(
            !capture.overflow,
            "premise: D's device capture holds every command of its bootstrap"
        );
        // The device ranges, in bytes, of the reads that D's device delivered with success. A load's reader reads
        // the unit of each LSN that the replay reads, the blocks behind a hole among them, so the case requires a
        // read that covers the unit of each block that C's suffix reserves: the whole blocks' and the hole's, whose
        // block the load counts as the tail.
        let ranges = delivered_reads(&capture, 0);
        let unread: Vec<u64> = (suffix.start..suffix.end)
            .filter(|&lsn| !covers(&ranges, unit_bytes(block_unit(lsn))))
            .collect();
        assert!(
            unread.is_empty(),
            "{arm:?}: D's device delivers with success a read that covers the unit of each block that C's suffix \
             reserves, the block of the hole among them; the blocks with no such read: {unread:?}, the byte \
             ranges D read: {ranges:?}"
        );
        // The two records of `Kept`, each by what it leaves at D, ahead of the counts and the entries that both
        // feed, so that under a replay that drops one of them the arm fails at the assertion that names the record.
        // The INVALIDATE that C had acknowledged also stands in the coverage of the store's record, by which a load
        // omits an entry that its replay left in the cut and counts it omitted. The replay's exclusion takes the
        // entry ahead of that, so the count of omitted entries tells the two apart where the object's absent slot
        // and its free payload unit do not.
        if let Some((object, freed)) = excluded {
            let free = |unit: u32| units_free(serving.storage, (u64::from(unit) - prefix(), 1));
            let filled = unit_of(serving, FILLED);
            // Each object that the insert supersedes, beside its payload unit, the unit D holds it on and whether
            // D's allocator lists that payload unit free. The insert's own unit is the filled object's to hold.
            let displaced: Vec<(u8, u32, Option<u64>, bool)> = (superseded.iter())
                .map(|&(n, unit)| (n, unit, unit_of(serving, n), free(unit)))
                .collect();
            let out = (displaced.iter())
                .all(|&(_, unit, on, clear)| on.is_none() && (clear || unit == held));
            let stay = (displaced.iter()).all(|&(_, unit, on, _)| on == Some(u64::from(unit)));
            // What the removal leaves: the unit D holds its object on, whether D's allocator lists the object's
            // payload unit free, and the count of the entries D's load omitted. The insert's assertion prints it
            // too, so that a run under the plant that drops the insert shows the removal applied.
            let left = (unit_of(serving, object), free(freed), report.omitted);
            assert!(
                filled == Some(u64::from(held)) && out,
                "{arm:?}: {INSERT_LEAVES}: D holds the filled object on {filled:?} and each object that the insert \
                 supersedes on its own unit: {stay}, beside the removal's reading {left:?}; unit {held} is object \
                 {asked}'s payload unit, and each such object stands beside its payload unit, the unit D holds it \
                 on and whether D's allocator lists its payload unit free: {displaced:?}"
            );
            assert!(
                left == (None, true, 0),
                "{arm:?}: {REMOVAL_LEAVES}: the unit D holds object {object} on, whether D's allocator lists unit \
                 {freed}, the object's payload unit, free, and the count of the entries D's load omitted read \
                 {left:?}"
            );
        }
        let replay = (
            (report.suffix_damage, report.suffix_tails),
            (report.suffix_dropped, report.suffix_unread),
            (report.suffix_missed, report.suffix_overlong),
            report.slot_superseded,
        );
        assert_eq!(
            replay,
            ((0, tails), (0, 0), (0, 0), superseded.len() as u64),
            "{arm:?}: D's report of C's suffix counts one unflushed tail, the hole below the suffix's recorded end \
             that every arm leaves, one superseded entry for each object of the cut that the insert of `Kept` \
             supersedes, each beside its payload unit, {superseded:?}, and none in the other arms, and no damage, \
             no dropped insert, no unread or missed block and no overlong suffix: {report:?}"
        );
        // `cold_root` is the cold attach's decision on the volume's root pair, which states no loss, so it is
        // carried over.
        let mut unlost = crate::storage::RecoveryReport::default().warm;
        (unlost.suffix_tails, unlost.installed) = (tails, installed as u64);
        unlost.slot_superseded = superseded.len() as u64;
        unlost.cold_root = report.cold_root;
        unlost.suffix_ends = report.suffix_ends;
        let slot_from = crate::failover::records::FIRST_SLOT_UNIT * IO_UNIT as u64;
        let loaded: Vec<&(u64, u64)> = (ranges.iter())
            .filter(|range| range.0 >= slot_from)
            .collect();
        let distinct: std::collections::BTreeSet<&(u64, u64)> = loaded.iter().copied().collect();
        for lsn in suffix.start..suffix.end {
            let block = unit_bytes(block_unit(lsn));
            let issues = ranges.iter().filter(|&&range| range == block).count();
            assert_eq!(
                issues,
                1 + usize::from(lsn >= written.end),
                "{arm:?}: D's device delivers the read of LSN {lsn} once below the first block that C left \
                 unwritten, {}, and twice from that block on: {ranges:?}",
                written.end
            );
        }
        unlost.second_reads = (suffix.end - written.end) as u32;
        unlost.slot_version = Some(0);
        assert_eq!(
            loaded.len() - distinct.len(),
            unlost.second_reads as usize,
            "{arm:?}: D's device delivers twice the reads of C's unwritten blocks and no other read of the slot \
             or of the suffix: {ranges:?}"
        );
        assert_eq!(
            report, unlost,
            "{arm:?}: beside the one unflushed tail, the entries that the insert of `Kept` supersedes, the \
             {installed} entries installed and the reads of the slot and of the suffix that D's device \
             delivered a second time, D's loss record holds no count and no cause: no entry omitted, none \
             withheld and no refusal's cause"
        );
        assert_eq!(
            serving.raised(),
            certified,
            "{arm:?}: D's load raises the arm's certified ends, in `Removed` and in `Kept` C's suffix through the \
             block of the removal and in the other arms none"
        );
        let (bound, slots) = units_of(serving, &cut);
        assert_eq!(
            (&bound, slots),
            (&rows, installed),
            "{arm:?}: D holds resident {installed} slots and no other: each object of the cut that its load \
             installs on the payload unit its checkpoint row names, all 50 in the arms other than `Kept`, no \
             object that its load leaves out, {gone:?}, and in `Kept` the filled object"
        );
        let slot = Some((u64::from(held), 1));
        // The allocator counts units from the pool's first, behind the volume's metadata prefix.
        let extent = (u64::from(held) - prefix(), 1);
        assert_eq!(
            extent_of(serving, holder),
            slot,
            "{arm:?}: ahead of the GET D's slot of object {holder}, the filled object in `Kept` and the asked one \
             in the other arms, names unit {held}, the payload unit that object {asked}'s checkpoint row names, \
             and a length of one unit"
        );
        assert!(
            !units_free(serving.storage, extent),
            "{arm:?}: D's allocator holds unit {held}, object {asked}'s payload unit, ahead of the GET"
        );
        let mut get = serving.ask(asked, &[first(asked)]);
        // The owner's counts and the device's capture are sampled behind the client's admission of the GET, so what
        // they hold from here through `finish` falls between that admission and the end of the round in which the
        // client has its outcome.
        let foreign = serving.owner.report().false_positives;
        let looked = serving.owner.lookups();
        let admitted = serving.control.capture().events.len();
        let ended = serving.finish(world, &mut get);
        ends(asked, ended.outcome, &get.bytes);
        let foreign = serving.owner.report().false_positives - foreign;
        let looked = serving.owner.lookups() - looked;
        // The owner's registration enters one protected interval for each lookup that reaches its pin, and none for
        // a GET that the owner refuses ahead of the lookup. `Missing` is also the status of a GET refused while the
        // serving authority withholds reads, so the one interval is what shows that the GET of `Kept` reached its
        // lookup.
        assert_eq!(
            looked, 1,
            "{arm:?}: between the client's admission of the GET and the end of the round in which the client has \
             its outcome the owner's registration enters one protected interval, that of the GET's lookup"
        );
        // What the GET of the asked key meets at D: the rise of the owner's count of lookup false positives and
        // whether the device delivers a read of the asked unit's header. In `Unwritten` and in `Removed` the lookup
        // finds the asked entry and the read of its unit finds the fill's header, which the owner counts. In `Kept`
        // the asked entry is superseded, so the lookup finds no entry: the owner counts nothing, and D's device
        // delivers no read of the asked unit's header. In the control the read finds the entry's own record.
        let (counted, read) = match arm {
            Arm::Unwritten | Arm::Removed => (1, true),
            Arm::Kept => (0, false),
            Arm::NoFill(_) => (0, true),
        };
        assert_eq!(
            foreign, counted,
            "{arm:?}: between the client's admission of the GET and the end of the round in which the client has \
             its outcome the owner's count of lookup false positives rises by the arm's count, one in `Unwritten` \
             and in `Removed` and none in `Kept` and in the control"
        );
        let capture = serving.control.capture();
        assert!(
            !capture.overflow,
            "premise: D's device capture holds every command through the GET"
        );
        // The first-extent header of the asked object's payload unit: the unit's first bytes, up to where the
        // object's bytes start.
        let header = (unit_bytes(held).0, unit_bytes(held).0 + start as u64);
        let reads = delivered_reads(&capture, admitted);
        assert_eq!(
            covers(&reads, header),
            read,
            "{arm:?}: among the reads that D's device accepted between the client's admission of the GET and the \
             end of the round in which the client has its outcome, one delivered with success covers the \
             first-extent header on unit {held}, object {asked}'s payload unit, the bytes {header:?}, in every \
             arm but `Kept`, and none covers it in `Kept`; the byte ranges of those it delivered with success: \
             {reads:?}"
        );
        assert_eq!(
            extent_of(serving, holder),
            slot,
            "{arm:?}: behind the GET the slot of object {holder} keeps its unit and its length of one unit"
        );
        assert!(
            !units_free(serving.storage, extent),
            "{arm:?}: D's allocator holds unit {held}, object {asked}'s payload unit, behind the GET"
        );
    });
    asked
}

/// A second load installs an entry that the first load of the same checkpoint lost, over a payload unit that the
/// tenure between the loads wrote, reports no failed and no unread unit, and a GET of the entry's key ends
/// `Missing` and hands out no byte: `Unwritten` and `Removed` of [`second_load`]. Where C's insert of the fill
/// stands whole on the media with no removal of its own entry behind it, the second load gives the unit to the
/// filled object in the lost entry's place and leaves out the entry whose removal follows the insert, and the GET
/// of the lost entry's key ends `Missing` by a lookup that finds no entry: `Kept`. The three fill arms ask D for
/// the same lost entry, which the case requires, and the control runs the same history once with no fill and none
/// of C's steps behind it: the GET of the same key returns the entry's exact bytes, so the key is one that D serves
/// where C leaves its unit as tenure A wrote it. `Kept` then runs once under each of two planted defects of the
/// replay and must fail under each at its assertion of what the dropped record leaves, with the reading the case
/// names for that run: under `DropInserts`, which drops each insert, at [`INSERT_LEAVES`] with no slot of the filled
/// object at D, each object that the insert would supersede on its own unit and the removal applied, and under
/// `NoExclusion`, under which no record excludes, at [`REMOVAL_LEAVES`] with the invalidated object's slot absent,
/// its payload unit free and one entry omitted. The closures are each arm's check of the GET's
/// outcome and of the bytes the client surfaced, which [`second_load`] runs right behind the GET's end, ahead of
/// its other comparisons behind the GET.
#[test]
fn a_second_load_installs_a_lost_entry_over_a_unit_a_planted_hand_out_gave_a_fill_and_its_get_hands_out_no_byte()
 {
    let missing = |arm: Arm| {
        move |asked: u8, outcome: Fetched, bytes: &[u8]| {
            assert!(
                outcome == Fetched::Missing && bytes.is_empty(),
                "{arm:?}: the GET of object {asked} ends `Missing` with no byte handed out: {outcome:?}, {} bytes, \
                 the fill's: {}",
                bytes.len(),
                bytes == content(FILLED, first(FILLED))
            );
        }
    };
    let asked = [Arm::Unwritten, Arm::Removed, Arm::Kept].map(|arm| second_load(arm, missing(arm)));
    assert_eq!(
        asked, [asked[0]; 3],
        "the three fill arms ask D for the same lost entry, the one whose payload unit C's fill took"
    );
    second_load(Arm::NoFill(asked[0]), |asked, outcome, bytes| {
        assert!(
            outcome == Fetched::Complete && bytes == content(asked, first(asked)),
            "control: with no fill on a lost unit D serves the lost entry its exact bytes: {outcome:?}, {} bytes",
            bytes.len()
        );
    });
    for (plant, leaves, reads, control) in [
        (
            DeltaReplayPlant::DropInserts,
            INSERT_LEAVES,
            "D holds the filled object on None and each object that the insert supersedes on its own unit: true, \
             beside the removal's reading (None, true, 0)",
            "control: under the replay's plant DropInserts `Kept` fails at what its insert leaves",
        ),
        (
            DeltaReplayPlant::NoExclusion,
            REMOVAL_LEAVES,
            "omitted read (None, false, 1)",
            "control: under the replay's plant NoExclusion `Kept` fails at what its removal leaves",
        ),
    ] {
        let failed = failure_under(plant, || {
            second_load(Arm::Kept, missing(Arm::Kept));
        });
        assert!(
            failed.contains(leaves) && failed.contains(reads),
            "{control}, that {leaves}, reading \"{reads}\": {failed}"
        );
    }
}
