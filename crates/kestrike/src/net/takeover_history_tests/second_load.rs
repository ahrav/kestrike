//! A second warm load of one checkpoint, behind a first load that lost the entries of one data unit and a tenure
//! that wrote one lost entry's payload unit: what the second load installs and reports, and what a client is then
//! served for the lost entry's key.
//!
//! The case pins what the code does in this history. Two statements bound it. Under `LossIsFaultLocal` of
//! `storage::checkpoint` a checkpoint unit that fails its identity or crc check, or that the device could not read,
//! loses only the entries with a row on it: the statement's subject is the failing unit, and it bounds the loss
//! which that unit causes. In the two loads of this case the report's counts of what a load omits for another cause,
//! apart from the failed units, are zero, which the case requires. Row `unit-header` of the corruption table of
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
//! suffix, for which the store's record reserves [`RESERVED`] blocks, one more than any arm writes, and publishes a
//! fill of [`FILLED`], the key of no object of the cut, and the history requires from C's resident set that the
//! fill's record took the payload unit of a lost entry. C is lost while its simulated medium holds no command that
//! it accepted and has not yet posted. The reconciler designates a fresh host D, which takes the shard over and
//! loads warm with every read honest, and a client asks D for the lost entry's key.
//!
//! The arms ([`Arm`]) differ in what C's tenure leaves on the media, which the history reads back from the media
//! behind C's end:
//!
//! - `Unwritten`: C ends at the fill's publication. The fill's payload unit is written, and each unit that C's
//!   suffix reserves for a block holds, behind C's end, the bytes it held ahead of C's tenure.
//! - `Removed`: C runs a capture pass, whose start seals its suffix records, and serves 400 rounds, behind which its
//!   simulated medium holds no command of its own and no completion that it has not delivered; it takes an
//!   acknowledged INVALIDATE of the filled key and does the same again. The media then hold the insert whole and a
//!   whole removal of the same entry behind it, in the first two blocks of C's suffix, and no whole third block.
//! - `NoFill`, the control: C publishes no fill, so the unit of the entry D is asked for keeps that entry's record,
//!   and the units of C's reserved blocks keep their bytes as in `Unwritten`.
//!
//! In every arm the history claims the record on the lost entry's payload unit by its header's own checks, under
//! the record configuration of the harness's volume, and requires the key and the session which that header names:
//! the fill's under C's session, and in the control the entry's own under tenure A's. It then holds that header, by
//! the checks of a read in a read's order, to the one first extent of an object of this harness's one size, one unit
//! long, and requires behind the header the object's bytes under the verified header's checksum of them. In
//! `Removed` the insert that C's suffix holds on the media names the identity which that header names, whole: its
//! key, its allocation word, its session and its cache version.
//!
//! The two fill arms are the ends of C in which no entry of C's suffix claims the unit at D's replay: the insert
//! never reached the media, or a whole removal excludes it (FRONTIER of `storage::recovery::delta_replay`). Between
//! them lies the end in which the insert is whole on the media and no removal follows it; there the replay gives the
//! unit to the filled key and supersedes the lost entry (ONE-OWNER of the same module), which the replay's own
//! cases pin and no arm of this history runs.
//!
//! In both fill arms D's load reads the data unit whole, reports no failed and no unread unit and installs all 50
//! entries, and beside one unflushed tail of C's suffix its loss record holds no other count and no cause, so it
//! counts no entry omitted and none withheld. D then holds resident the 50 objects of the cut and no other slot,
//! each on the payload unit its checkpoint row names, so the lost entry is resident again on its unit, which holds
//! the fill's record. The GET of its key ends with no byte handed out, and the entry keeps its extent: ahead of the
//! GET and behind it the entry's slot names the unit with a length of one unit and D's allocator holds the unit,
//! absent from the allocator's free set. In every arm D's report counts one unflushed tail of C's suffix, since no
//! arm writes the suffix's last reserved block, and the arms differ in where that hole lies and in the certified
//! end. In `Unwritten`, as in the control, the hole is the suffix's first block, and the load raises no certified
//! end. In `Removed` the hole is the third block, behind the removal's; D's device delivers a read of the unit of
//! each of C's two whole blocks, and the load raises one certified end, C's suffix through the block of the
//! removal, one block below the suffix's recorded end. A load reads a predecessor's suffix from the checkpoint's cut
//! upward, and the blocks from there up to a certified end are those it read whole. A load whose replay does not
//! walk C's suffix finds no hole, so it counts no tail and certifies the suffix through its recorded end: the tail
//! and the end show that D's replay walked C's two blocks to the hole behind the removal. They do not show apart
//! that the replay applied both records: a replay that applies the insert and its removal and a replay that walks
//! the blocks and applies neither leave the same counts, the same end, the same entries, the same allocator and the
//! same GET.
//!
//! In both fill arms the client's outcome is `Missing`, and over the GET the owner's count of lookup false positives
//! rises by one. The owner answers a first header that names another key `Missing`, as a lookup's fingerprint false
//! positive, and any other failing header check `IntegrityError`, and the client reads the wire statuses `Missing`
//! and `Expired` of a GET that handed out no byte as the one outcome `Missing`. A lookup that finds no entry also
//! ends `Missing`, and the owner counts a false positive only for a first header that names another key, so the
//! count tells this end from a lookup's miss. The history fixes which check the fill's header fails at D's read: it
//! verifies the header on the media as a first extent of this harness's one object size, so the header passes the
//! checks ahead of its key, and the header names another key. In the control the same GET returns the entry's exact
//! bytes and the count stays. A GET that ends other than `Missing`, as the control's does, ends behind a read that
//! D's device accepted between the GET's start and its end.
//!
//! The case's assertions are each load's own report, the certified ends D's load raises, the unit that C and that D
//! holds each object of the cut on and the count of D's resident slots, C's allocator's free set over the payload
//! units of the cut's objects, the extent of the lost entry's slot at D and D's allocator's hold of its payload
//! unit, the record on that unit and the blocks of C's suffix on the media with the reads of them that D's device
//! delivered, and the client's outcome with the owner's count of lookup false positives around the GET and the reads
//! D's device accepted during it; the history oracle's verdict on the history lies outside them. The fault is the
//! history's own, armed by [`attached_under_a_corrupt_read`] outside the world's list of lies ([`World::lies`]),
//! which holds a lie for a history's last successor alone, and the history holds no damage row for it: here a
//! second successor follows the one whose read is faulted.

use super::*;
use crate::storage::checkpoint::{SuffixBounds, UnitDamage};
use crate::storage::device::sim::Captured;
use crate::storage::owner_fixture::units_free;
use crate::storage::record::{
    ExpectedHeader, ExtentPosition, HeaderMismatch, RecordIdentity, verify_header,
};
use crate::storage::warm_sim::{
    PREFIX, SuffixRecord, block_unit, invalidation_of, whole_block_records,
};

/// The object C fills: no object of tenure A's cut.
const FILLED: u8 = 51;

/// The blocks that the store's record reserves for C's suffix: one more than `Removed` writes, the insert's and the
/// removal's, so every arm leaves a hole below the suffix's recorded end.
const RESERVED: u64 = 3;

/// The byte that a read under `Fault::CorruptSuccess` XORs into each byte it returns.
const CHANGED: u8 = 0x5A;

/// What C's tenure does behind its load.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Arm {
    /// C publishes the fill and ends with no further step.
    Unwritten,
    /// C publishes the fill, seals and writes its insert, takes an acknowledged INVALIDATE of the filled key, and
    /// seals and writes the removal.
    Removed,
    /// The control: C publishes no fill, and D is asked for this object, one that C's load lost.
    NoFill(u8),
}

/// C's takeover and C's tenure once its bootstrap ended, as [`attached_from`] runs them, with
/// `Fault::CorruptSuccess` armed on the bootstrap's read of device unit `unit`: the device answers that read with
/// success and with every byte changed, and the media keep the unit's bytes.
///
/// # Panics
///
/// When C's takeover is refused, when a read of the bootstrap that covers `unit` starts elsewhere or is not one
/// unit long, when the device refuses the fault, when the bootstrap runs past its 2,000 rounds, when other than
/// one read was armed with the fault, and when the unit's bytes on the media differ behind the bootstrap from
/// those ahead of it.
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
    let per_unit = (IO_UNIT / 512) as u32;
    let mut armed = 0;
    for _ in 0..2_000 {
        if !serving.owner.readiness().initializing() {
            break;
        }
        let ready = serving.control.ready(Stage::Execute);
        let candidates = serving.control.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            // A disk candidate ends in its operation, 0 for a read, its length in 512-byte sectors and its first
            // unit.
            let [.., op, long, short, high, mid, low] = candidate.0;
            let first = u32::from_be_bytes([0, high, mid, low]);
            let sectors = u32::from(u16::from_be_bytes([long, short]));
            if op == 0 && (first..first + sectors.div_ceil(per_unit)).contains(&unit) {
                assert_eq!(
                    (first, sectors),
                    (unit, per_unit),
                    "premise: the faulted read starts at unit {unit} and is one unit long"
                );
                serving.control.fault(token, Fault::CorruptSuccess);
                armed += 1;
            }
        }
        serving.step();
    }
    let ended = !serving.owner.readiness().initializing();
    assert!(ended, "premise: C's bootstrap finished");
    assert_eq!(
        armed, 1,
        "premise: one read of C's bootstrap was armed with the fault"
    );
    let kept = world.unit(unit) == at_rest;
    assert!(kept, "premise: the media keep unit {unit}'s bytes");
    serving
}

/// For each object of `objects`, in their order, the first device unit of the slot that `serving`'s storage holds
/// resident for the object's key, and `None` where it holds none; beside them the count of the slots the storage
/// holds resident. One copy of the storage's slot facts gives both.
///
/// # Panics
///
/// When the storage routes no key.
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

/// The first device unit of the slot that `serving`'s storage holds resident for object `n`'s key, and `None` when
/// it holds none.
///
/// # Panics
///
/// When the storage routes no key.
fn unit_of(serving: &Serving<'_>, n: u8) -> Option<u64> {
    units_of(serving, &[n]).0[0].1
}

/// The first device unit and the length in units of the slot that `serving`'s storage holds resident for object
/// `n`'s key, both from one slot fact, and `None` when it holds none.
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

/// C's tenure in `arm`: its takeover, its warm load under the corrupt read of the named slot's first data unit,
/// and what the arm has it do behind the load. The tenure drops at the return, which is the loss of C's host.
/// Returns the lost object whose key D is asked for: in a fill arm the one whose payload unit the fill took, in
/// the control the arm's own.
///
/// # Panics
///
/// - when C's load ends other than open with that one unit failed by its header;
/// - when C holds an object of the cut otherwise than its checkpoint row gives: an object with its row on the unit
///   resident, or another object elsewhere than on the payload unit its row names;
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
/// C's suffix opens, the fill publishes and is resident, the INVALIDATE removes the filled entry and is
/// acknowledged, C's simulated medium holds no command and no undelivered completion behind the rounds that follow
/// each capture pass of `Removed`, and the control's object is one that the load lost.
fn first_successor(world: &mut World, arm: Arm) -> u8 {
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
    let (held, _) = units_of(&serving, &cut);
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
    // `cold_root` is the cold attach's decision on the volume's root pair, which states no loss, so it is the one
    // member carried over from the report.
    let mut accounted = crate::storage::RecoveryReport::default().warm;
    (accounted.failed_units, accounted.first_damage) = (1, Some(damage));
    accounted.installed = (cut.len() - lost.len()) as u64;
    accounted.cold_root = report.cold_root;
    assert_eq!(
        report, accounted,
        "{arm:?}: C's loss record holds the one failed unit, as its damage the header mismatch at the magic word \
         that the unit's bytes on the media give under the fault, one entry installed for each object the load \
         did not lose, and no other count and no cause"
    );
    // The allocator counts units from the pool's first, behind the volume's metadata prefix.
    let free: Vec<u8> = (world.objects.iter().map(|object| object.n))
        .filter(|&n| units_free(serving.storage, (u64::from(world.units(n).1) - PREFIX, 1)))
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
        serving.open_suffix_under(&world.records, bounds),
        "premise: C's suffix opens"
    );
    let asked = if let Arm::NoFill(asked) = arm {
        assert!(
            lost.contains(&asked),
            "premise: the control asks for an object that C's load lost"
        );
        asked
    } else {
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
    if arm == Arm::Removed {
        serving.capture_pass();
        serving.run_until_quiet();
        assert_eq!(
            hold(&mut serving, FILLED),
            Ok(true),
            "premise: the INVALIDATE removes the filled entry"
        );
        let mut client = store_client(&world.records);
        assert!(
            publish(world, &mut serving, FILLED, &mut client),
            "premise: the INVALIDATE is acknowledged"
        );
        serving.capture_pass();
        serving.run_until_quiet();
    }
    serving.idle_device();
    asked
}

/// One arm of the module's history. Returns the object D was asked for, the client's outcome and the bytes the
/// client surfaced.
///
/// # Panics
///
/// Beside the panics of [`first_successor`]:
///
/// - when the store's record names other suffixes than C's one, or reserves for it another count of blocks than
///   [`RESERVED`];
/// - when the asked object's payload unit holds another record than the arm leaves there, the fill's under C's
///   session or, in the control, the object's own under A's: when the unit's record header fails a check of its
///   own under the volume's record configuration or names another key or session, when the header fails a read's
///   check of it as the first extent, one unit long, of an object with this harness's metadata and body lengths,
///   and when the bytes behind the header are other than the object's or fail the verified header's checksum of
///   them;
/// - when, in `Unwritten` or in the control, a unit that C's suffix reserves for a block holds other bytes behind
///   C's end than ahead of C's tenure;
/// - when the media behind C's end hold other whole blocks of C's suffix than the arm's, none or, in `Removed`, the
///   fill's insert on that unit and the filled entry's removal for an invalidation, each in a block of its own;
/// - when, in `Removed`, that insert names another identity than the record header on the asked object's payload
///   unit names, in its key, its allocation word, its session or its cache version;
/// - when D's load ends other than open with no failed and no unread unit, no damage named and 50 entries
///   installed;
/// - when D's device capture is cut short, or holds for a whole block of C's suffix on the media, which only
///   `Removed` leaves, no read delivered with success whose byte range covers the block's unit;
/// - when D's report of C's suffix holds other counts than one unflushed tail and nothing else, or D's load raises
///   other certified ends than the arm's, in `Removed` C's suffix through the block of the removal, one block below
///   the suffix's recorded end, and in the other arms none;
/// - when D's loss record holds a count or a cause beside the one unflushed tail and the 50 entries installed,
///   such as an entry omitted or withheld. As at C, the expected record carries `cold_root` over from the report;
/// - when, ahead of the GET, D holds resident other slots than those of the 50 objects of the cut, or holds one of
///   them elsewhere than on the payload unit its checkpoint row names;
/// - when, ahead of the GET or behind it, the asked object's slot names another first unit than that payload unit
///   or another length than one unit, or D's allocator lists the unit free. Every object of this harness holds one
///   payload unit, so the unit is the entry's whole extent;
/// - when the GET ends other than `Missing` and D's device accepted no read between the GET's start and its end;
/// - when the GET's outcome and the rise of the owner's count of lookup false positives over it are other than the
///   arm's: `Missing` with a rise of one in a fill arm, `Complete` with none in the control.
fn second_load(arm: Arm) -> (u8, Fetched, Vec<u8>) {
    let mut world = World::new(50, false);
    let at_rest = world.a.media.borrow().to_vec();
    let asked = first_successor(&mut world, arm);
    let held = world.units(asked).1;
    let ancestry = restart_tests::shard_now(&world.records).ancestry;
    let [suffix] = ancestry.as_slice() else {
        panic!("premise: the record names C's suffix alone: {ancestry:?}");
    };
    assert_eq!(
        suffix.end - suffix.start,
        RESERVED,
        "premise: the record reserves {RESERVED} blocks for C's suffix: {suffix:?}"
    );
    let (written, session) = match arm {
        Arm::Unwritten | Arm::Removed => (FILLED, suffix.session),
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
    // Every record of this harness is the one first extent of an object of one size, one unit long. The header is
    // held to that extent by the checks a read makes, in a read's order. The identity it is held to is its own,
    // whose key and session the comparison above fixed, with its writer's session as the reader's.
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
            "{arm:?}: the record header on unit {held}, object {asked}'s payload unit, fails a read's check of it \
             as the first extent, one unit long, of an object of this harness's lengths: {mismatch:?}"
        )
    });
    let start = config.layout(lengths.0, lengths.1).header_bytes();
    let body = unit.get(start..start + payload.len());
    assert!(
        body.is_some_and(|body| body == payload && verified.verify_chunk(crc, 0, body).is_ok()),
        "{arm:?}: behind its header, unit {held}, object {asked}'s payload unit, holds object {written}'s bytes \
         under the verified header's checksum of them"
    );
    if arm != Arm::Removed {
        let rewritten: Vec<u64> = (suffix.start..suffix.end)
            .filter(|&lsn| {
                let unit = block_unit(lsn);
                let at = unit as usize * IO_UNIT;
                world.unit(unit)[..] != at_rest[at..at + IO_UNIT]
            })
            .collect();
        assert!(
            rewritten.is_empty(),
            "{arm:?}: each unit that C's suffix reserves for a block holds the bytes it held ahead of C's tenure; \
             the blocks whose unit holds others: {rewritten:?}"
        );
    }
    let whole: Vec<(u64, Vec<SuffixRecord>)> = (suffix.start..suffix.end)
        .filter_map(|lsn| {
            let block = world.unit(block_unit(lsn));
            Some((lsn, whole_block_records(&block, suffix.session, lsn)?))
        })
        .collect();
    let blocks = match (arm, &whole[..]) {
        (Arm::Unwritten | Arm::NoFill(_), []) => true,
        (Arm::Removed, [(_, insert), (_, removal)]) => matches!(
            &insert[..],
            [SuffixRecord::Insert(entry)] if entry.key == object_key(FILLED)
                && payload_unit(entry) == held
                && removal[..] == [invalidation_of(entry)]
        ),
        _ => false,
    };
    assert!(
        blocks,
        "{arm:?}: the whole blocks of C's suffix on the media are the arm's, none or in `Removed` the fill's \
         insert on unit {held} and its removal, each with its LSN: {whole:?}"
    );
    // Only `Removed` leaves a whole block, and its first block holds the one insert.
    if let [(_, insert), ..] = &whole[..]
        && let [SuffixRecord::Insert(entry)] = &insert[..]
    {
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
    }
    // In `Removed` the end the case expects is the LSN past the removal's block, one block below the suffix's
    // recorded end. A load reads a predecessor's suffix from the checkpoint's cut upward, and the blocks from there
    // up to a certified end are those it read whole. A load whose replay does not walk C's suffix finds no hole
    // and certifies the suffix through its recorded end. The end does not show apart that the replay applied both
    // records.
    let certified: Vec<(u64, u64)> = match (arm, whole.last()) {
        (Arm::Removed, Some(&(removal, _))) => vec![(suffix.session, removal + 1)],
        _ => Vec::new(),
    };
    // Each object of the cut beside the payload unit its checkpoint row names. C's fill is an object of no cut and
    // has no row.
    let rows: Vec<(u8, Option<u64>)> = (world.objects.iter())
        .filter_map(|object| Some((object.n, Some(u64::from(object.units?.1)))))
        .collect();
    let cut: Vec<u8> = rows.iter().map(|&(n, _)| n).collect();
    world.designate_fresh();
    let (outcome, bytes) = serve_taken(&mut world, d_host(), |_, serving, load| {
        let report = serving.owner.recovery_report().warm;
        let loss = (
            report.failed_units,
            report.unread_units,
            report.first_damage,
        );
        assert!(
            load == MetadataOutcome::Open && loss == (0, 0, None) && report.installed == 50,
            "{arm:?}: D's load opens, reports no failed and no unread unit, names no damage and installs the 50 \
             entries: {load:?}, {report:?}"
        );
        // The device's own record of D's reads stands ahead of what the load reports of C's suffix.
        let capture = serving.control.capture();
        assert!(
            !capture.overflow,
            "premise: D's device capture holds every command of its bootstrap"
        );
        // The device ranges, in bytes, of the reads that D's device delivered with success.
        let delivered = successes(&capture);
        let ranges: Vec<(u64, u64)> = (capture.events.iter())
            .filter_map(|event| match *event {
                Captured::Submitted {
                    operation: Operation::Read,
                    device,
                    ordinal,
                    ..
                } if delivered.contains(&ordinal) => Some((device.start(), device.end())),
                _ => None,
            })
            .collect();
        let unit_len = IO_UNIT as u64;
        let unread: Vec<u64> = (whole.iter().map(|&(lsn, _)| lsn))
            .filter(|&lsn| {
                let start = u64::from(block_unit(lsn)) * unit_len;
                let covers = |&(from, to): &(u64, u64)| from <= start && start + unit_len <= to;
                !ranges.iter().any(covers)
            })
            .collect();
        assert!(
            unread.is_empty(),
            "{arm:?}: D's device delivers with success a read that covers the unit of each whole block of C's \
             suffix; the blocks with no such read: {unread:?}, the byte ranges D read: {ranges:?}"
        );
        let replay = (
            (report.suffix_damage, report.suffix_tails),
            (report.suffix_dropped, report.suffix_unread),
            (report.suffix_missed, report.suffix_overlong),
            report.slot_superseded,
        );
        assert_eq!(
            replay,
            ((0, 1), (0, 0), (0, 0), 0),
            "{arm:?}: D's report of C's suffix counts one unflushed tail, the hole below the suffix's recorded end \
             that every arm leaves, and no damage, no dropped insert, no unread or missed block, no overlong suffix \
             and no superseded entry: {report:?}"
        );
        // `cold_root` is the cold attach's decision on the volume's root pair, which states no loss, so it is
        // carried over.
        let mut unlost = crate::storage::RecoveryReport::default().warm;
        (unlost.suffix_tails, unlost.installed) = (1, 50);
        unlost.cold_root = report.cold_root;
        assert_eq!(
            report, unlost,
            "{arm:?}: beside the one unflushed tail and the 50 entries installed D's loss record holds no count \
             and no cause: no entry omitted, none withheld and no refusal's cause"
        );
        assert_eq!(
            serving.owner.certified().unwrap_or_default(),
            certified,
            "{arm:?}: D's load raises the arm's certified ends, in `Removed` C's suffix through the block of the \
             removal and in the other arms none"
        );
        let (bound, slots) = units_of(serving, &cut);
        assert_eq!(
            (&bound, slots),
            (&rows, cut.len()),
            "{arm:?}: D holds resident the 50 objects of the cut and no other slot, each object on the payload \
             unit its checkpoint row names"
        );
        let slot = Some((u64::from(held), 1));
        // The allocator counts units from the pool's first, behind the volume's metadata prefix.
        let extent = (u64::from(held) - PREFIX, 1);
        assert_eq!(
            extent_of(serving, asked),
            slot,
            "{arm:?}: ahead of the GET D's slot of object {asked} names the payload unit its checkpoint row names \
             and a length of one unit"
        );
        assert!(
            !units_free(serving.storage, extent),
            "{arm:?}: D's allocator holds unit {held}, object {asked}'s payload unit, ahead of the GET"
        );
        let foreign = serving.owner.report().false_positives;
        let reads = serving.control.accepted(Operation::Read);
        let id = serving.send(object_key(asked));
        let (outcome, bytes, _) = serving.finish(id);
        let foreign = serving.owner.report().false_positives - foreign;
        let reads = serving.control.accepted(Operation::Read) - reads;
        assert!(
            outcome == Fetched::Missing || reads > 0,
            "{arm:?}: D's device accepts a read between the start and the end of a GET that ends other than \
             `Missing`: {outcome:?}, {reads} reads accepted"
        );
        assert_eq!(
            extent_of(serving, asked),
            slot,
            "{arm:?}: behind the GET the slot of object {asked} keeps its unit and its length of one unit"
        );
        assert!(
            !units_free(serving.storage, extent),
            "{arm:?}: D's allocator holds unit {held}, object {asked}'s payload unit, behind the GET"
        );
        let end = match arm {
            Arm::Unwritten | Arm::Removed => (Fetched::Missing, 1),
            Arm::NoFill(_) => (Fetched::Complete, 0),
        };
        assert_eq!(
            (outcome, foreign),
            end,
            "{arm:?}: the GET's outcome and the lookup false positives the owner counts over it are the arm's, \
             `Missing` with one in a fill arm and `Complete` with none in the control"
        );
        (outcome, bytes)
    });
    (asked, outcome, bytes)
}

/// A second load installs an entry that the first load of the same checkpoint lost, over a payload unit that the
/// tenure between the loads wrote, reports no failed and no unread unit, and a GET of the entry's key ends
/// `Missing` and hands out no byte: the two fill arms of [`second_load`]. Beside each, the control runs the same
/// history with no fill and none of C's steps behind it, and the GET of the same key returns the entry's exact
/// bytes, so the key is one that D serves where C leaves its unit as tenure A wrote it.
#[test]
fn a_second_load_installs_a_lost_entry_over_a_unit_another_tenure_wrote_and_its_get_hands_out_no_byte()
 {
    for arm in [Arm::Unwritten, Arm::Removed] {
        let (asked, outcome, bytes) = second_load(arm);
        assert!(
            outcome == Fetched::Missing && bytes.is_empty(),
            "{arm:?}: the GET of object {asked} ends `Missing` with no byte handed out: {outcome:?}, {} bytes, the \
             fill's: {}",
            bytes.len(),
            bytes == content(FILLED, first(FILLED))
        );
        let (_, outcome, bytes) = second_load(Arm::NoFill(asked));
        assert!(
            outcome == Fetched::Complete && bytes == content(asked, first(asked)),
            "control: with no fill on a lost unit D serves the lost entry its exact bytes: {outcome:?}, {} bytes",
            bytes.len()
        );
    }
}
