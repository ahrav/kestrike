use super::super::super::allocation::AllocationId;
use super::super::super::budget::WorkBudget;
use super::super::super::checkpoint::{Cut, PossiblyNamed, StagedCheckpoint};
use super::super::super::device::BufferArena;
use super::super::super::device::sim::{Media, SimControl, media};
use super::super::super::extent::{ExtentLocator, HeldPhase};
use super::super::super::ledger::EngineBudget;
use super::super::super::lookup_tests::lookup;
use super::super::super::publication_tests::{DEADLINE, drain as serve, payload};
use super::super::super::publish_tests::{TRIES, budget};
use super::super::super::record::Crc32c;
use super::super::super::recovery::capture_tests::finish;
use super::super::super::recovery::checkpoint::{Checkpoint, Members};
use super::super::super::recovery::checkpoint_tests::payload_of;
use super::super::super::recovery::delta::{Block, Cause, Record, UNIT_LEN};
use super::super::super::recovery::delta_tests::{
    move_body, placed_body, remove as removal, sealed_bodies,
};
use super::super::super::recovery::{CaptureEntry, LoadRefusal};
use super::super::super::store_tests::shard;
use super::super::super::tables::release_extent;
use super::super::super::tail_page::{TailPlace, settle_tail_unit};
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::{
    Device, MEDIA, TestVolume, block_write, fenced, maintenance_len, step,
};
use super::super::super::writable_tests::try_reserve_at;
use super::super::super::{IO_UNIT, MetadataOutcome, OpenReason, Storage};
use super::super::bootstrap_tests::arena_maintaining;
use super::super::checkpoint::UnitDone;
use super::WarmSource;
use super::read_tests::{
    WIDE_LAYOUT, inserting, load, manifest, plant_suffix, relaunch_sourced_on, wide_key, wide_with,
};
use super::tests::{live, read_or_miss};
use crate::failover::records::{NamedCheckpoint, Suffix};
use crate::index::ShardIndex;

const ROW: u8 = 124;

fn sharing() -> Storage<TestPlatform> {
    wide_with(|volume| volume.shared_tails = true)
}

fn attached<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    store: &Media,
) -> Device<'s, 'a> {
    let authority = crate::storage::ServingAuthority::fixture().laid_out(WIDE_LAYOUT);
    Device::attached(storage, buffers, std::rc::Rc::clone(store), authority)
}

fn open_page(storage: &Storage<TestPlatform>, rows: u8) -> TailPlace {
    let budget = &mut WorkBudget::new(1 << 16);
    storage.open_tail_unit(rows, &mut None, budget).unwrap()
}

fn end_page(storage: &Storage<TestPlatform>, place: TailPlace, unjoined: u8) {
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    settle_tail_unit(&mut access.tables(), pool, place, unjoined, false);
    access.release();
}

fn counted(storage: &Storage<TestPlatform>, place: TailPlace) -> (u8, bool) {
    storage.pool().tail_units().read(place)
}

fn claim_as_member(storage: &Storage<TestPlatform>, id: AllocationId) -> usize {
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    let mut tables = access.tables();
    let slot = id.slot_index();
    let held = pool.records()[slot].locator();
    let (charged, _) = pool.held_charge(&mut tables, slot);
    assert_eq!(tables.tail(slot), u16::from(ROW), "premise: a short record");
    pool.tail_places().begin(slot);
    let (whole, _) = pool.held_charge(&mut tables, slot);
    let (bound, steps) = (pool.image.extent_bound, &mut WorkBudget::new(1 << 16));
    let extents = &mut tables.extents();
    release_extent(extents, held, HeldPhase::Reserved, charged);
    let taken = extents.reserve(1, whole, bound, steps).unwrap();
    assert_eq!(taken.start_unit(), held.start_unit(), "premise: the unit");
    access.release();
    whole - charged
}

fn publish<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    (n, body): (u16, &[u8]),
    place: Option<TailPlace>,
) {
    let named = wide_key(n);
    let mut fill = try_reserve_at(storage, &named, 4, body.len()).expect("a fill of one unit");
    let rest = place.map(|place| {
        let rest = claim_as_member(storage, fill.id());
        storage.pool().tail_places().join(fill.id(), place);
        rest
    });
    dev.fill(&mut fill, &payload(&named, body));
    let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
    drop(published.expect("the fill publishes"));
    if let Some(rest) = rest {
        let mut access = storage.pool().lock().unwrap();
        access.tables().publish_payload(rest);
        access.release();
    }
    let steps = &mut WorkBudget::new(1 << 20);
    storage.service_fills(ShardIndex(0), 8, steps).unwrap();
}

const MEMBER: &[u8] = &[7; 4];
const PLAIN: &[u8] = &[9; 40];

fn invalidate(storage: &Storage<TestPlatform>, n: u16) {
    let steps = &mut WorkBudget::new(1 << 20);
    let done = storage.invalidate(&wide_key(n), 4, steps).unwrap();
    assert!(done.removed.is_some(), "premise: key {n} was resident");
}

fn walk(storage: &Storage<TestPlatform>, counter: u32) -> (Cut, Vec<CaptureEntry>) {
    let (mut cut, unlimited) = (Cut::new(), EngineBudget::unlimited());
    let mut walked = Vec::new();
    let mut turn = || {
        storage.capture_walk(counter, 7, |entry, captured| {
            cut.push_captured(entry, captured, &unlimited).unwrap();
            walked.push(entry.clone());
        })
    };
    while turn().unwrap() > 0 {}
    cut.save(storage.capture_saved(counter).unwrap());
    (cut, walked)
}

fn staged(dev: &Device<'_, '_>, cut: &Cut) -> (PossiblyNamed, StagedCheckpoint) {
    let session = dev.volume.authority.session().get();
    let mut possible = PossiblyNamed::new((shard(), session), WIDE_LAYOUT, None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let reservation = possible.reserve_stage(checkpoint, cut).unwrap();
    let seal = (Crc32c::detect(), dev.volume.metadata.area.block_write());
    let unlimited = &EngineBudget::unlimited();
    let stage = StagedCheckpoint::encode(seal, reservation, (cut, &mut Vec::new()), unlimited);
    (possible, stage.unwrap())
}

fn written(dev: &mut Device<'_, '_>, cut: &Cut) -> NamedCheckpoint {
    let (possible, mut stage) = staged(dev, cut);
    for unit in 0..stage.units().len() as u32 {
        for read in [false, true] {
            match read {
                false => dev.volume.stage_unit_write(&possible, &mut stage, unit),
                true => (dev.volume).stage_unit_read(&possible, (stage.slot(), unit)),
            }
            .unwrap();
            let mut out = Vec::with_capacity(16);
            let done = (0..1000).find_map(|_| {
                step(&mut dev.volume, &dev.control, &mut out);
                dev.volume.take_unit_for(&mut stage)
            });
            let done = done.expect("the unit command ends");
            assert_eq!(matches!(done, UnitDone::Read { .. }), read, "{done:?}");
        }
    }
    assert!(stage.verified(), "every unit read back as the decode reads");
    stage.named()
}

type Row = ([u8; 32], u16, u64);

fn rows(unit: &[u8; UNIT_LEN]) -> (u8, Vec<Row>) {
    let (payload, stride) = payload_of(block_write(), unit);
    let count = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
    let row = |at: usize| {
        let row = &payload[8 + at * stride..][..stride];
        let mut place = [0; 8];
        place[..5].copy_from_slice(&row[75..80]);
        let tail = u16::from_le_bytes(row[68..70].try_into().unwrap());
        (
            row[..32].try_into().unwrap(),
            tail,
            u64::from_le_bytes(place),
        )
    };
    (payload[4], (0..count).map(row).collect())
}

fn row_of(rows: &[Row], n: u16) -> (u16, u64) {
    let found = rows.iter().find(|row| row.0 == wide_key(n));
    let &(_, tail, place) = found.expect("the pass wrote a row of the key");
    (tail, place)
}

fn data_rows(stage: &StagedCheckpoint) -> Vec<Row> {
    let mut found = Vec::new();
    for unit in &stage.units()[1..] {
        let (form, rows) = rows(unit);
        assert_eq!(form, 2, "each data unit states form 2");
        found.extend(rows);
    }
    let (first, _) = payload_of(block_write(), &stage.units()[0]);
    assert_eq!(first[20..24], [2, 0, 0, 0], "unit 0 states form 2");
    found
}

type Bodies = Vec<(u8, Vec<u8>)>;

fn gone(entry: &CaptureEntry) -> (u8, Vec<u8>) {
    (2, removal(entry, Cause::Invalidate).body().unwrap().1)
}

fn loaded(
    checkpoint: (&Media, NamedCheckpoint, u64),
    journal: (Bodies, &[[u8; 32]]),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl),
) {
    loaded_on(
        sharing(),
        checkpoint,
        journal,
        |storage, volume, control| {
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            body(storage, volume, control);
        },
    );
}

fn loaded_on(
    successor: Storage<TestPlatform>,
    (store, named, session): (&Media, NamedCheckpoint, u64),
    (bodies, covered): (Bodies, &[[u8; 32]]),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl),
) {
    let mut ancestry = Vec::new();
    if !bodies.is_empty() {
        let (shard, lsn) = (shard(), 0);
        let block = Block {
            shard,
            session,
            lsn,
        };
        plant_suffix(store, &WIDE_LAYOUT, 0, &[sealed_bodies(block, &bodies)]);
        let (start, certified, end) = (0, 1, 2);
        ancestry.push(Suffix {
            session,
            start,
            certified,
            end,
        });
    }
    let source = |session: &crate::storage::Session| {
        let record = manifest(named, 0, &ancestry, session.generation().get());
        WarmSource::new(&record, WIDE_LAYOUT, session, &fenced(covered))
    };
    relaunch_sourced_on(successor, store, 1, source, |storage, volume, control| {
        load(volume, control);
        body(storage, volume, control);
    });
}

fn hit(storage: &Storage<TestPlatform>, n: u16) -> Option<(u16, Option<TailPlace>)> {
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &wide_key(n), 4).ok()?;
    let slot = lease.id().slot_index();
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    let tail = access.tables().tail(slot);
    access.release();
    Some((tail, pool.tail_places().get(slot)))
}

const TAIL: u16 = 4096 + ROW as u16;

#[test]
fn a_member_that_a_fill_installed_is_written_with_its_unit_and_hit_at_it_behind_a_warm_load() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    let mut dev = attached(&storage, &buffers, &store);
    let page = open_page(&storage, 2);
    for n in [1, 2] {
        publish(&storage, &mut dev, (n, MEMBER), Some(page));
    }
    publish(&storage, &mut dev, (3, PLAIN), None);
    end_page(&storage, page, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, _) = walk(&storage, counter);
    let found = data_rows(&staged(&dev, &cut).1);
    assert_eq!(found.len(), 3);
    for (n, expected) in [
        (1, (TAIL, page.unit())),
        (2, (TAIL, page.unit())),
        (3, (160, 0)),
    ] {
        assert_eq!(row_of(&found, n), expected, "key {n}");
    }
    let named = written(&mut dev, &cut);
    let session = dev.volume.authority.session().get();
    loaded(
        (&store, named, session),
        (Vec::new(), &[]),
        |storage, volume, control| {
            live(storage, volume);
            let warm = volume.recovery_report().warm;
            assert_eq!((warm.installed, warm.omitted_places), (3, 0));
            assert_eq!(counted(storage, page), (2, false));
            for n in [1, 2] {
                assert_eq!(hit(storage, n), Some((TAIL, Some(page))), "key {n}");
            }
            let mut reader = storage.register().unwrap();
            let read = read_or_miss(&mut reader, volume, control, &wide_key(3));
            assert_eq!(read.as_deref(), Some(&payload(&wide_key(3), PLAIN)[..]));
        },
    );
}

#[test]
fn a_shortage_of_the_tables_keeps_the_checkpoint_behind_a_payload_that_ends_below_another_object() {
    use crate::host::fallback::{Account, Held, Verdict, decide};
    const PAST: u16 = 12;
    for (member, leaves) in [(true, false), (true, true), (false, false)] {
        let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
        let storage = sharing();
        let mut dev = attached(&storage, &buffers, &store);
        let page = member.then(|| open_page(&storage, 1));
        publish(&storage, &mut dev, (1, MEMBER), page);
        for n in 2..=PAST {
            publish(&storage, &mut dev, (n, PLAIN), None);
        }
        if let Some(page) = page {
            end_page(&storage, page, 0);
        }
        let counter = storage.start_capture(1024, true, 1024).unwrap();
        let (cut, walked) = walk(&storage, counter);
        let entry = |n| (walked.iter().find(|entry| entry.key == wide_key(n))).unwrap();
        let unit = ExtentLocator::from_bits(entry(PAST).extents[0]).start_unit() as usize;
        assert!(
            page.is_none_or(|page| page.unit() < unit as u64),
            "premise: the page lies ahead of the object that the payload leaves out"
        );
        let journal = match leaves {
            true => vec![gone(entry(1))],
            false => Vec::new(),
        };
        let named = written(&mut dev, &cut);
        let session = dev.volume.authority.session().get();
        let successor = wide_with(|volume| {
            volume.raw_bytes = (WIDE_LAYOUT.units as usize + unit) * IO_UNIT;
            volume.tails_short = Some(4_097);
        });
        let checkpoint = (&store, named, session);
        loaded_on(successor, checkpoint, (journal, &[]), |_, volume, _| {
            let (outcome, warm) = (volume.metadata_outcome(), volume.recovery_record().warm);
            let verdict = decide(&Account {
                outcome,
                cause: warm.cause,
                unread_units: warm.unread_units,
                failed_read: warm.failed_reads.any,
                unread_blocks: warm.suffix_missed,
                authority: crate::failover::serving::State::Recovering,
                identity: true,
                covered: true,
                cold_root: true,
                spent: false,
            });
            let (refusal, expected) = match member && !leaves {
                true => (LoadRefusal::Memory, Verdict::Hold(Held::Cause)),
                false => (LoadRefusal::Bounds, Verdict::Drop),
            };
            let case = format!(
                "a member {member}, removed {leaves}: {:?}",
                volume.open_reason()
            );
            assert_eq!(outcome, MetadataOutcome::Unloadable(refusal), "{case}");
            assert_eq!(verdict, expected, "{case}");
            let short = OpenReason::SharedPages { lacks_bytes: 4_097 };
            assert_eq!(volume.open_reason() == short, member && !leaves, "{case}");
        });
    }
}

#[test]
fn a_warm_start_joins_fills_to_a_page_at_once_over_the_form_that_states_places_alone() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    for placed in [true, false] {
        let storage = wide_with(|volume| volume.shared_tails = placed);
        storage.pool().tail_units().permit();
        let mut dev = attached(&storage, &buffers, &store);
        publish(&storage, &mut dev, (1, PLAIN), None);
        let counter = storage.start_capture(1024, true, 1024).unwrap();
        let (cut, _) = walk(&storage, counter);
        let named = written(&mut dev, &cut);
        let session = dev.volume.authority.session().get();
        drop(dev);
        let journal = (Vec::new(), &[][..]);
        loaded((&store, named, session), journal, |storage, volume, _| {
            let joins = || storage.pool().tail_units().joins();
            assert!(!joins(), "with no leave to write");
            storage.pool().tail_units().permit();
            assert_eq!(joins(), placed, "ahead of a Publish of the tenure");
            live(storage, volume);
            assert!(joins(), "behind it");
        });
    }
}

#[test]
fn a_checkpoint_row_of_a_record_with_no_row_on_a_page_names_no_unit_in_a_member_s_former_slot() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    storage.pool().tail_units().permit();
    let mut dev = attached(&storage, &buffers, &store);
    let slot = |n: u16| {
        let mut reader = storage.register().unwrap();
        let lease = lookup(&mut reader, &wide_key(n), 4).expect("the key is published");
        lease.id().slot_index()
    };
    let page = open_page(&storage, 2);
    publish(&storage, &mut dev, (1, MEMBER), Some(page));
    publish(&storage, &mut dev, (2, MEMBER), Some(page));
    let former = slot(1);
    invalidate(&storage, 1);
    crate::storage::publication_tests::drain(&storage);
    let mut later = 3..=storage.pool().records().len() as u16 + 1;
    let later = later.find(|&n| {
        publish(&storage, &mut dev, (n, PLAIN), None);
        slot(n) == former
    });
    let later = later.expect("premise: a later record takes the slot");
    end_page(&storage, page, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, _) = walk(&storage, counter);
    let found = data_rows(&staged(&dev, &cut).1);
    assert_eq!(row_of(&found, later), (160, 0), "no row, no unit");
    assert_eq!(row_of(&found, 2), (TAIL, page.unit()), "a row and its unit");
}

#[test]
fn a_load_with_no_leave_to_write_serves_its_members_and_states_places_for_them_alone() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    storage.pool().tail_units().permit();
    let mut dev = attached(&storage, &buffers, &store);
    let page = open_page(&storage, 1);
    publish(&storage, &mut dev, (1, MEMBER), Some(page));
    publish(&storage, &mut dev, (2, PLAIN), None);
    end_page(&storage, page, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, _) = walk(&storage, counter);
    let named = written(&mut dev, &cut);
    let session = dev.volume.authority.session().get();
    drop(dev);
    let journal = (Vec::new(), &[][..]);
    loaded(
        (&store, named, session),
        journal,
        |storage, volume, control| {
            let warm = volume.recovery_report().warm;
            assert_eq!((warm.installed, warm.omitted_places), (2, 0));
            live(storage, volume);
            assert_eq!(counted(storage, page).0, 1, "its page holds the member");
            assert!(!storage.pool().tail_units().joins(), "no fill joins a page");
            let mut reader = storage.register().unwrap();
            let read = read_or_miss(&mut reader, volume, control, &wide_key(2));
            assert_eq!(read.map(|bytes| bytes[4..].to_vec()), Some(PLAIN.to_vec()));
            let states = || {
                let counter = storage.start_capture(1024, true, 1024).unwrap();
                let (cut, walked) = walk(storage, counter);
                finish(storage, counter).unwrap();
                (walked.len(), cut.places().is_some())
            };
            assert_eq!(states(), (2, true), "the member keeps its place");
            super::tail_tests::open_log(storage, volume);
            invalidate(storage, 1);
            assert_eq!(
                states(),
                (1, false),
                "no member: the form of an ordinary cut"
            );
            storage.pool().tail_units().permit();
            assert_eq!(states(), (1, true), "with the leave each cut states them");
        },
    );
}

#[test]
fn a_walked_member_s_row_names_its_unit_though_another_page_opened_it_ahead_of_the_encode() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    let mut dev = attached(&storage, &buffers, &store);
    let page = open_page(&storage, 2);
    for n in [1, 2] {
        publish(&storage, &mut dev, (n, MEMBER), Some(page));
    }
    publish(&storage, &mut dev, (3, PLAIN), None);
    end_page(&storage, page, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, mut removed) = walk(&storage, counter);
    removed.retain(|entry| entry.key != wide_key(3));
    for n in [1, 2] {
        invalidate(&storage, n);
    }
    serve(&storage);
    assert_eq!(
        counted(&storage, page),
        (0, false),
        "premise: the page returned"
    );
    let mut opened = vec![open_page(&storage, 1)];
    while opened.last() != Some(&page) {
        assert!(opened.len() < 64, "premise: another page takes the unit");
        opened.push(open_page(&storage, 1));
    }
    opened.push(open_page(&storage, 1));
    let other = *opened.iter().find(|&&unit| unit != page).unwrap();
    publish(&storage, &mut dev, (4, MEMBER), Some(other));
    publish(&storage, &mut dev, (5, MEMBER), Some(page));
    for entry in &removed {
        let now = storage.pool().tail_places().get(entry.slot());
        assert_eq!(now, None, "premise: the slot names no unit");
    }
    assert_eq!(
        counted(&storage, page),
        (2, false),
        "premise: a row and the writer"
    );
    let found = data_rows(&staged(&dev, &cut).1);
    assert_eq!(found.len(), 3);
    for n in [1, 2] {
        assert_eq!(row_of(&found, n), (TAIL, page.unit()), "key {n}");
    }
    let named = written(&mut dev, &cut);
    let session = dev.volume.authority.session().get();
    let removed = removed.iter().map(gone).collect();
    loaded(
        (&store, named, session),
        (removed, &[]),
        |storage, volume, _| {
            live(storage, volume);
            assert_eq!(volume.recovery_report().warm.installed, 1);
            assert_eq!(counted(storage, page), (0, false));
            assert_eq!([1, 2].map(|n| hit(storage, n)), [None, None]);
        },
    );
}

#[test]
fn a_side_list_entry_of_a_removed_and_of_a_replaced_member_keeps_its_unit() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    let mut dev = attached(&storage, &buffers, &store);
    let page = open_page(&storage, 2);
    for n in [1, 2] {
        publish(&storage, &mut dev, (n, MEMBER), Some(page));
    }
    publish(&storage, &mut dev, (3, PLAIN), None);
    end_page(&storage, page, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    invalidate(&storage, 1);
    publish(&storage, &mut dev, (2, PLAIN), None);
    let (cut, walked) = walk(&storage, counter);
    let keys: Vec<_> = walked.iter().map(|entry| entry.key).collect();
    assert_eq!(keys, [wide_key(3)], "premise: the side list has the rest");
    let found = data_rows(&staged(&dev, &cut).1);
    let place = page.unit();
    let expected = [(3, 160, 0), (1, TAIL, place), (2, TAIL, place)];
    assert_eq!(
        found,
        expected.map(|(n, tail, place)| (wide_key(n), tail, place))
    );
    written(&mut dev, &cut);
}

#[test]
fn a_unit_with_a_row_the_decode_refuses_reads_back_equal_and_stays_unverified() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    for placed in [true, false] {
        let storage = sharing();
        let mut dev = attached(&storage, &buffers, &store);
        let page = open_page(&storage, 1);
        let mut entries = Vec::new();
        publish(&storage, &mut dev, (1, MEMBER), Some(page));
        let counter = storage.start_capture(1024, true, 1024).unwrap();
        let mut cut = Cut::new();
        let copied = storage.capture_walk(counter, 1024, |entry, mut captured| {
            captured.place = captured.place.filter(|_| placed);
            let unlimited = &EngineBudget::unlimited();
            cut.push_captured(entry, captured, unlimited).unwrap();
            entries.push(entry.clone());
        });
        assert!(copied.is_ok() && entries.len() == 1);
        cut.state_places(storage.tail_payload().unwrap());
        let (_, mut stage) = staged(&dev, &cut);
        for unit in 0..2 {
            let bytes = stage.units()[unit as usize].clone();
            stage.read_back((stage.slot(), unit), &bytes);
        }
        let verified = [0, 1].map(|unit| stage.unit_verified(unit));
        assert_eq!(verified, [true, placed]);
    }
}

#[test]
fn a_load_counts_a_moved_member_at_the_unit_it_ends_with_and_skips_a_move_that_fits_no_member() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    let mut dev = attached(&storage, &buffers, &store);
    let page = open_page(&storage, 4);
    for n in 1..=4 {
        publish(&storage, &mut dev, (n, MEMBER), Some(page));
    }
    for n in [5, 6] {
        publish(&storage, &mut dev, (n, PLAIN), None);
    }
    end_page(&storage, page, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, walked) = walk(&storage, counter);
    let of = |n: u16| {
        let found = walked.iter().find(|entry| entry.key == wide_key(n));
        found.expect("the walk copied the key").clone()
    };
    let named = written(&mut dev, &cut);
    let session = dev.volume.authority.session().get();
    let first = page.unit();
    let shift = |entry: &CaptureEntry, from, to| (6, move_body(entry, from, to));
    let mut insert = inserting(&walked);
    let mut member = |n: u16| {
        let Record::Insert(entry) = insert(0) else {
            panic!("the maker returns inserts");
        };
        let (key, tail) = (wide_key(n), TAIL);
        CaptureEntry { key, tail, ..entry }
    };
    let (seventh, eighth) = (member(7), member(8));
    let mut other_version = of(4);
    other_version.version += 1;
    let bodies = vec![
        shift(&of(1), first, 700),
        shift(&of(2), first, 700),
        shift(&of(2), 700, 701),
        shift(&of(3), 700, 701),
        shift(&other_version, first, 700),
        shift(&of(1), first, 700),
        shift(&of(5), first, 700),
        shift(&eighth, 703, 704),
        gone(&of(6)),
        (4, placed_body(&seventh, 702)),
        shift(&seventh, 702, 703),
        (4, placed_body(&eighth, 703)),
    ];
    loaded(
        (&store, named, session),
        (bodies, &[]),
        |storage, volume, control| {
            live(storage, volume);
            let warm = volume.recovery_report().warm;
            assert_eq!((warm.installed, warm.omitted_places), (7, 0));
            let ends = [(1, 700), (2, 701), (3, 701), (4, first), (7, 703), (8, 703)];
            for (n, unit) in ends {
                let place = TailPlace::new(unit);
                assert_eq!(hit(storage, n), Some((TAIL, place)), "key {n}");
            }
            let counts = [first, 700, 701, 702, 703, 704];
            let counts = counts.map(|unit| counted(storage, TailPlace::new(unit).unwrap()).0);
            assert_eq!(counts, [1, 1, 2, 0, 2, 0]);
            assert_eq!(hit(storage, 6), None, "the removal behind skipped moves");
            let mut reader = storage.register().unwrap();
            let read = read_or_miss(&mut reader, volume, control, &wide_key(5));
            assert_eq!(read.as_deref(), Some(&payload(&wide_key(5), PLAIN)[..]));
        },
    );
}

#[test]
fn a_load_that_leaves_a_moved_member_out_keeps_the_unit_it_moved_to_until_the_first_publish() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    let mut dev = attached(&storage, &buffers, &store);
    let page = open_page(&storage, 1);
    publish(&storage, &mut dev, (1, MEMBER), Some(page));
    publish(&storage, &mut dev, (2, PLAIN), None);
    end_page(&storage, page, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, walked) = walk(&storage, counter);
    let named = written(&mut dev, &cut);
    let session = dev.volume.authority.session().get();
    let member = walked.iter().find(|entry| entry.key == wide_key(1));
    let body = move_body(member.unwrap(), page.unit(), 700);
    let to = TailPlace::new(700).unwrap();
    let covered = [wide_key(1)];
    let moves = (vec![(6, body)], &covered[..]);
    loaded((&store, named, session), moves, |storage, volume, _| {
        assert_eq!(volume.recovery_report().warm.installed, 1);
        serve(storage);
        assert_eq!(counted(storage, to), (0, true), "ahead of the Publish");
        live(storage, volume);
        serve(storage);
        assert_eq!(counted(storage, to), (0, false), "behind it");
        assert_eq!(hit(storage, 1), None);
    });
}

#[test]
fn a_removal_behind_a_move_takes_the_move_out_and_leaves_both_of_its_units_free() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    let mut dev = attached(&storage, &buffers, &store);
    let page = open_page(&storage, 1);
    publish(&storage, &mut dev, (1, MEMBER), Some(page));
    publish(&storage, &mut dev, (2, PLAIN), None);
    end_page(&storage, page, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, walked) = walk(&storage, counter);
    let named = written(&mut dev, &cut);
    let session = dev.volume.authority.session().get();
    let member = walked.iter().find(|entry| entry.key == wide_key(1));
    let member = member.unwrap();
    let units = [page, TailPlace::new(700).unwrap()];
    for moves in [0, 1] {
        let shift = (6, move_body(member, page.unit(), 700));
        let mut bodies = vec![shift; moves];
        bodies.push(gone(member));
        loaded(
            (&store, named, session),
            (bodies, &[]),
            |storage, volume, _| {
                assert_eq!(volume.recovery_report().warm.installed, 1);
                let read = units.map(|unit| counted(storage, unit));
                assert_eq!(read, [(0, false); 2], "{moves} moves ahead of the removal");
                live(storage, volume);
                assert_eq!(hit(storage, 1), None);
            },
        );
    }
}

#[test]
fn a_member_whose_later_move_was_lost_is_at_the_unit_of_the_move_that_landed_and_its_row_s_unit_stays_taken()
 {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    let mut dev = attached(&storage, &buffers, &store);
    let second = open_page(&storage, 1);
    publish(&storage, &mut dev, (1, MEMBER), Some(second));
    publish(&storage, &mut dev, (2, PLAIN), None);
    end_page(&storage, second, 0);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, walked) = walk(&storage, counter);
    let named = written(&mut dev, &cut);
    let session = dev.volume.authority.session().get();
    let member = walked.iter().find(|entry| entry.key == wide_key(1));
    let first = TailPlace::new(701).unwrap();
    let landed = (6, move_body(member.unwrap(), 700, first.unit()));
    let journal = (vec![landed], &[][..]);
    loaded((&store, named, session), journal, |storage, volume, _| {
        assert_eq!(volume.recovery_report().warm.installed, 2);
        assert_eq!(volume.recovery_report().warm.suffix_tails, 1, "premise");
        let read = || [first, second].map(|unit| counted(storage, unit));
        assert_eq!(read(), [(1, false), (0, true)], "ahead of the Publish");
        live(storage, volume);
        serve(storage);
        assert_eq!(read(), [(1, false), (0, false)], "behind it");
        assert_eq!(hit(storage, 1), Some((TAIL, Some(first))));
    });
}

fn sharing_with_room(units: u64) -> Storage<TestPlatform> {
    let payload = sharing().tail_payload().expect("a pool that shares tails");
    wide_with(|volume| {
        volume.shared_tails = true;
        volume.reserve_units = payload - units;
    })
}

#[test]
fn a_load_holds_to_its_room_the_pages_of_installed_members_and_counts_apart_each_page_it_leaves() {
    let (store, buffers) = (media(MEDIA), arena_maintaining(2, maintenance_len()));
    let storage = sharing();
    let mut dev = attached(&storage, &buffers, &store);
    let pages = [1, 2].map(|n| {
        let page = open_page(&storage, 1);
        publish(&storage, &mut dev, (n, MEMBER), Some(page));
        end_page(&storage, page, 0);
        page
    });
    publish(&storage, &mut dev, (3, PLAIN), None);
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let (cut, walked) = walk(&storage, counter);
    let named = written(&mut dev, &cut);
    let session = dev.volume.authority.session().get();
    let of = |n: u16| {
        let found = walked.iter().find(|entry| entry.key == wide_key(n));
        found.expect("the walk copied the key").clone()
    };
    let Record::Insert(entry) = inserting(&walked)(0) else {
        panic!("the maker returns inserts");
    };
    let (key, tail) = (wide_key(7), TAIL);
    let fresh = CaptureEntry { key, tail, ..entry };
    let shift = |n: u16, to| (6, move_body(&of(n), pages[n as usize - 1].unit(), to));
    let none: &[[u8; 32]] = &[];
    let covered = [wide_key(1)];
    let rows = [
        (
            "two members moved",
            (vec![shift(1, 700), shift(2, 701)], none),
            (5, 3),
            [(0, true); 2],
        ),
        (
            "one member removed and another inserted",
            (vec![gone(&of(1)), (4, placed_body(&fresh, 702))], none),
            (5, 3),
            [(0, false), (1, false)],
        ),
        (
            "one member left out by the coverage",
            (Vec::new(), &covered[..]),
            (3, 2),
            [(0, true), (1, false)],
        ),
    ];
    let mut outcomes = Vec::new();
    for (what, (bodies, covered), (room, installed), left) in &rows {
        for units in [*room, room - 1] {
            let journal = (bodies.clone(), *covered);
            let checkpoint = (&store, named, session);
            loaded_on(
                sharing_with_room(units),
                checkpoint,
                journal,
                |storage, volume, _| {
                    let outcome = volume.metadata_outcome();
                    outcomes.push((*what, units, outcome));
                    if outcome != MetadataOutcome::Open {
                        return;
                    }
                    let held = || pages.map(|page| counted(storage, page));
                    assert_eq!(volume.recovery_report().warm.installed, *installed);
                    assert_eq!(held(), *left, "{what}: ahead of the Publish");
                    live(storage, volume);
                    serve(storage);
                    let behind = left.map(|(members, _)| (members, false));
                    assert_eq!(held(), behind, "{what}: behind it");
                },
            );
        }
    }
    let refused = MetadataOutcome::Unloadable(LoadRefusal::Units);
    let expected = (rows.iter()).flat_map(|(what, _, (room, _), _)| {
        [
            (*what, *room, MetadataOutcome::Open),
            (*what, room - 1, refused),
        ]
    });
    assert_eq!(outcomes, expected.collect::<Vec<_>>());
}

mod sealed {
    crate::storage::volume_fixture::sealed_too! {
        a_checkpoint_row_of_a_record_with_no_row_on_a_page_names_no_unit_in_a_member_s_former_slot,
        a_load_with_no_leave_to_write_serves_its_members_and_states_places_for_them_alone,
        a_member_that_a_fill_installed_is_written_with_its_unit_and_hit_at_it_behind_a_warm_load,
        a_warm_start_joins_fills_to_a_page_at_once_over_the_form_that_states_places_alone,
        a_walked_member_s_row_names_its_unit_though_another_page_opened_it_ahead_of_the_encode,
        a_shortage_of_the_tables_keeps_the_checkpoint_behind_a_payload_that_ends_below_another_object,
        a_side_list_entry_of_a_removed_and_of_a_replaced_member_keeps_its_unit,
        a_unit_with_a_row_the_decode_refuses_reads_back_equal_and_stays_unverified,
        a_load_counts_a_moved_member_at_the_unit_it_ends_with_and_skips_a_move_that_fits_no_member,
        a_load_that_leaves_a_moved_member_out_keeps_the_unit_it_moved_to_until_the_first_publish,
        a_removal_behind_a_move_takes_the_move_out_and_leaves_both_of_its_units_free,
        a_member_whose_later_move_was_lost_is_at_the_unit_of_the_move_that_landed_and_its_row_s_unit_stays_taken,
        a_load_holds_to_its_room_the_pages_of_installed_members_and_counts_apart_each_page_it_leaves,
    }
}
