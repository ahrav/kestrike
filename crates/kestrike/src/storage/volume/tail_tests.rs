use std::sync::atomic::Ordering;

use super::super::allocation::AllocationId;
use super::super::attempt_tests::gate;
use super::super::budget::WorkBudget;
use super::super::capture_tests::{from_a_destructor, panicked};
use super::super::claim_exit_tests::judged;
use super::super::device::sim::{Captured, Fault, SimControl};
use super::super::device::{
    BlockWrite, BufferArena, CommandToken, DeviceStatus, IO_UNIT, Operation, RefusalReason,
    SMALL_EXTENT, SubmitRefusal,
};
use super::super::evict::{Commit, Victim};
use super::super::extent::{ExtentLocator, work_bound};
use super::super::lookup::LookupError;
use super::super::lookup_tests::lookup;
use super::super::os::Platform;
use super::super::owner_fixture::{ask_sweep, write_holds, write_tokens};
use super::super::publication::{CUT, Cut, Kept};
use super::super::publication_tests::{DEADLINE, drain as serve};
use super::super::publish_tests::{TRIES, budget, key, refs};
use super::super::record::{Crc32c, ExtentPosition, RecordIdentity, encode_header};
use super::super::recovery::delta::{
    self, Assembler, Block, Cause, Change, Record, Removed, identity_of,
};
use super::super::recovery::delta_tests::fed;
use super::super::recovery::suffix::{SuffixLimits, SuffixLog, SuffixShort, widest_span};
use super::super::recovery::{CaptureEntry, LSN_LIMIT, session_at};
use super::super::remove::RemoveError;
use super::super::tail_page::{TAIL_ROWS, TailPlace, open_row};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    BUFFER, Device, OfKind, OneBlock, ample_io, arena_classed, arena_with, attach_shaped,
    block_write, device_byte, extent, place as lay, pools_on, read_back, receive_all, record_bytes,
    settle as drive,
};
use super::super::writable_tests::{
    bytes, frames, reserve, try_reserve_version, wide_config, wide_from,
};
use super::super::{
    CacheVersion, CaptureError, ExtentLease, FillPublishError, FillReserveError, InvalidateError,
    ReadStatus, ReceiveError, Storage, WritableFill,
};
use super::removed_slot_tests::{free, head, invalidate, open, settle};
use super::warm_sim::{
    SUFFIX_LIMITS, TenureA, block_unit, cold, config_changed, formed, index_over, layout, regioned,
    storage_changed, storage_over, storage_with_fills, tenure, tenure_a_with, warm_device,
};
use crate::bind::DeviceKind;
use crate::failover::records::{Ancestry, Layout, ShardRecord, Suffix};
use crate::index::ShardIndex;
use crate::storage::MetadataOutcome;
use crate::storage::store_tests::{record, shard};

type Fill<'s, 'a> = WritableFill<'s, 'a, TestPlatform>;

const BODY: usize = IO_UNIT;
const UNIT: usize = IO_UNIT;
const JOINS: [u32; 2] = [0, 4 * IO_UNIT as u32];
const HEADER: usize = 84 + 4;
const TAIL: usize = HEADER + BODY - UNIT;
const CHUNK: u64 = 8192;
const EVERY_HOLD: u8 = TAIL_ROWS + 1;

fn sharing(join: u32) -> Storage<TestPlatform> {
    formed(storage_changed(|config| {
        config.body_cap = 5 * IO_UNIT;
        config.volume.shared_tails = true;
        config.volume.write_join = join;
    }))
}

fn buffers() -> BufferArena<TestPlatform> {
    arena_with(4, 12)
}

fn records(storage: &Storage<TestPlatform>) -> u64 {
    storage.with_suffix(|log| log.next_seq()).unwrap()
}

/// `BODY` bytes of `n`. [`bytes`] repeats most of its first line in each later one, so the last `TAIL` bytes come from
/// a seed of their own: a copy taken a line ahead of them differs.
fn body(n: u8) -> Vec<u8> {
    let mut body = bytes(BODY, u64::from(n));
    body[UNIT - HEADER..].copy_from_slice(&bytes(TAIL, u64::from(n) | 1 << 32));
    body
}

fn sent<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
) -> Fill<'s, 'a> {
    sent_as(storage, dev, &key(n), &body(n))
}

fn sent_as<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    named: &[u8; 32],
    body: &[u8],
) -> Fill<'s, 'a> {
    sent_at(storage, dev, (named, 0), body)
}

fn sent_at<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    (named, version): (&[u8; 32], u64),
    body: &[u8],
) -> Fill<'s, 'a> {
    let fill = try_reserve_version(storage, named, CacheVersion(version), 0, BODY);
    let mut fill = fill.expect("a fill of one unit and a row");
    let taken = fill.receive(&mut dev.volume, body, &mut ample_io());
    assert_eq!(
        (taken, fill.submit_refused()),
        (Ok(BODY), false),
        "{named:?}"
    );
    fill
}

fn place(storage: &Storage<TestPlatform>, fill: &Fill<'_, '_>) -> TailPlace {
    let place = storage.pool().tail_places().get(fill.id().slot_index());
    place.expect("the fill's slot names its page")
}

fn holds(storage: &Storage<TestPlatform>, place: TailPlace) -> u8 {
    storage.pool().tail_units().read(place).0
}

fn page_byte(storage: &Storage<TestPlatform>, place: TailPlace) -> usize {
    device_byte(storage, ExtentLocator::new(place.unit(), 1).unwrap())
}

fn first_byte(storage: &Storage<TestPlatform>, fill: &Fill<'_, '_>) -> usize {
    device_byte(
        storage,
        storage.pool().records()[fill.id().slot_index()].locator(),
    )
}

fn writes(control: &SimControl) -> Vec<(CommandToken, usize, usize)> {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    let ranges = (capture.events.iter()).filter_map(|event| match event {
        Captured::Submitted {
            operation: Operation::Write,
            device,
            ..
        } => Some((device.start() as usize, device.byte_len() as usize / UNIT)),
        _ => None,
    });
    let ranges: Vec<_> = ranges.collect();
    let tokens = write_tokens(control);
    let from = tokens.len() - ranges.len();
    (tokens[from..].iter().zip(ranges))
        .map(|(&token, (start, units))| (token, start, units))
        .collect()
}

fn reads(control: &SimControl) -> Vec<usize> {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    let starts = (capture.events.iter()).filter_map(|event| match event {
        Captured::Submitted {
            operation: Operation::Read,
            device,
            ..
        } => Some(device.start() as usize),
        _ => None,
    });
    starts.collect()
}

fn poll(dev: &mut Device<'_, '_>) {
    let mut out = Vec::with_capacity(8);
    let _ = dev.volume.poll_storage(0, &mut out);
}

fn end(dev: &mut Device<'_, '_>, token: CommandToken) {
    dev.control.execute(token);
    dev.control.post(token);
    poll(dev);
}

fn stored(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    named: (u8, AllocationId, u64),
) -> Vec<u8> {
    stored_of(storage, control, named, TAIL as u8)
}

fn stored_of(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    (_, id, session): (u8, AllocationId, u64),
    len: u8,
) -> Vec<u8> {
    let slot = id.slot_index();
    let place = storage.pool().tail_places().get(slot);
    let place = place.expect("the member's slot names its page");
    let page = control.device(page_byte(storage, place), UNIT);
    let tail = open_row(
        Crc32c::detect(),
        &page,
        place,
        id.record_tag(),
        session,
        len,
    );
    let locator = storage.pool().records()[slot].locator();
    let units = locator.len_units() as usize * UNIT;
    let mut stored = control.device(device_byte(storage, locator), units);
    stored.extend_from_slice(tail.expect("the page holds the member's row"));
    stored
}

fn built(
    storage: &Storage<TestPlatform>,
    (n, id, session): (u8, AllocationId, u64),
    body: &[u8],
) -> Vec<u8> {
    let layout = storage.record.compact_layout(0, body.len() as u32).unwrap();
    let identity = RecordIdentity {
        key: key(n),
        allocation: id.record_tag(),
        session,
        version: 0,
    };
    let mut record = vec![0; layout.header_bytes()];
    record.extend_from_slice(body);
    let crc = Crc32c::detect();
    encode_header(crc, &layout, &identity, ExtentPosition::FIRST, &mut record).unwrap();
    record
}

fn publish<'s, 'a>(dev: &mut Device<'s, 'a>, fill: Fill<'s, 'a>) -> Result<(), FillPublishError> {
    (fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())).map(drop)
}

fn emptied(storage: &Storage<TestPlatform>, dev: &mut Device<'_, '_>, keys: &[u8]) {
    for &n in keys {
        let _ = invalidate(storage, n);
    }
    assert!(settle(storage, dev), "premise: the removals are durable");
    for shard in [0, 1] {
        let budget = &mut WorkBudget::new(1 << 20);
        storage.service_fills(ShardIndex(shard), 8, budget).unwrap();
    }
    serve(storage);
}

#[test]
fn a_member_publishes_behind_the_terminals_of_its_first_page_and_of_its_tail_page() {
    for page_first in [false, true] {
        let (storage, arena) = (sharing(0), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let whole = free(&storage);
        dev.control.clear_capture();
        let fills = [1, 2].map(|n| sent(&storage, &mut dev, n));
        dev.volume.flush_writes();
        let page = place(&storage, &fills[0]);
        assert_eq!(page, place(&storage, &fills[1]), "one page has both rows");
        let commands = writes(&dev.control);
        let ranges: Vec<_> = (commands.iter())
            .map(|command| (command.1, command.2))
            .collect();
        let firsts = fills.each_ref().map(|fill| (first_byte(&storage, fill), 1));
        assert_eq!(
            ranges,
            [firsts[0], firsts[1], (page_byte(&storage, page), 1)]
        );

        let mut order = [0, 1, 2].map(|at: usize| commands[at].0);
        order.rotate_right(usize::from(page_first));
        end(&mut dev, order[0]);
        end(&mut dev, order[1]);
        let seen = fills.each_ref().map(|fill| {
            let progress = fill.progress(&dev.volume);
            let units = (progress.completed_units, progress.len_units);
            (fill.is_ready(&dev.volume), units)
        });
        let first = (page_first, (1 + u32::from(page_first), 2));
        assert_eq!(seen, [first, (false, (1, 2))], "page first: {page_first}");
        let [one, two] = fills;
        let before = records(&storage);
        assert_eq!(publish(&mut dev, two), Err(FillPublishError::Incomplete));
        assert_eq!(records(&storage), before, "the log holds no INSERT");

        end(&mut dev, order[2]);
        let named = (1, one.id(), dev.volume.session());
        assert_eq!(
            stored(&storage, &dev.control, named),
            built(&storage, named, &body(1))
        );
        assert_eq!(publish(&mut dev, one), Ok(()));
        assert_eq!(records(&storage), before + 1, "one INSERT");
        assert_eq!(judged(&storage), Ok(()));
        emptied(&storage, &mut dev, &[1, 2]);
        assert_eq!((holds(&storage, page), free(&storage)), (0, whole));
    }
}

fn fault(dev: &Device<'_, '_>, page: usize, fault: Fault) {
    let commands = writes(&dev.control);
    let holds_page = |&&(_, start, units): &&(CommandToken, usize, usize)| {
        (start..start + units * UNIT).contains(&page)
    };
    let command = commands.iter().find(holds_page).expect("the page was sent");
    dev.control.fault(command.0, fault);
}

#[test]
fn a_page_that_ends_badly_fails_each_member_and_keeps_its_unit_and_their_first_pages() {
    let bad = [
        Fault::Status(DeviceStatus::Kernel(-5)),
        Fault::Short { units: 0 },
        Fault::TornWrite { sectors: 3 },
        Fault::LandedStatus(DeviceStatus::Kernel(-5)),
    ];
    for (join, ending) in JOINS
        .into_iter()
        .flat_map(|join| bad.map(|bad| (join, bad)))
    {
        let case = format!("join {join}, {ending:?}");
        let torn = matches!(ending, Fault::TornWrite { .. } | Fault::Short { .. });
        let _sectors = torn.then(|| OneBlock::hold(BlockWrite::Sealed));
        let (storage, arena) = (sharing(join), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let whole = free(&storage);
        let before = records(&storage);
        dev.control.clear_capture();
        let fills = [1, 2].map(|n| sent(&storage, &mut dev, n));
        dev.volume.flush_writes();
        let page = place(&storage, &fills[0]);
        let mut kept: Vec<u64> = (fills.iter())
            .map(|fill| {
                storage.pool().records()[fill.id().slot_index()]
                    .locator()
                    .start_unit()
            })
            .chain([page.unit()])
            .collect();
        kept.sort_unstable();
        fault(&dev, page_byte(&storage, page), ending);
        drive(&mut dev.volume, &dev.control);
        for fill in fills {
            assert!(fill.progress(&dev.volume).failed, "{case}");
            assert_eq!(
                publish(&mut dev, fill),
                Err(FillPublishError::Incomplete),
                "{case}"
            );
        }
        assert_eq!(records(&storage), before, "{case}: the log holds no INSERT");
        emptied(&storage, &mut dev, &[]);
        let (held, units) = write_holds(&storage);
        let runs = held.into_iter();
        let mut held: Vec<u64> = runs.flat_map(|(start, len)| start..start + len).collect();
        held.sort_unstable();
        assert_eq!((held, units), (kept, 3), "{case}");
        assert_eq!(
            (holds(&storage, page), free(&storage)),
            (0, whole - 3),
            "{case}"
        );
        assert_eq!(judged(&storage), Ok(()), "{case}");
    }
}

#[test]
fn a_fill_takes_a_page_only_once_the_named_checkpoint_is_of_the_form_that_states_places() {
    let (storage, arena) = (
        storage_changed(|config| {
            config.body_cap = 5 * IO_UNIT;
            config.volume.shared_tails = true;
        }),
        buffers(),
    );
    let mut dev = tenure(&storage, &arena, 8);
    let whole = free(&storage);
    let units = |storage: &Storage<TestPlatform>, fill: &Fill<'_, '_>| {
        let slot = fill.id().slot_index();
        let units = storage.pool().records()[slot].locator().len_units();
        (units, storage.pool().tail_places().get(slot).is_some())
    };
    let ahead = sent(&storage, &mut dev, 1);
    assert_eq!(units(&storage, &ahead), (2, false), "over an earlier form");
    drive(&mut dev.volume, &dev.control);
    assert_eq!(publish(&mut dev, ahead), Ok(()));
    assert_eq!(free(&storage), whole - 2);
    dev.volume.replaced();
    let alone = sent(&storage, &mut dev, 3);
    assert_eq!(units(&storage, &alone), (2, false), "no leave to write");
    storage.pool().tail_units().permit();
    let behind = sent(&storage, &mut dev, 2);
    assert_eq!(units(&storage, &behind), (1, true), "behind the Publish");
    dev.volume.flush_writes();
    drive(&mut dev.volume, &dev.control);
    assert_eq!(publish(&mut dev, behind), Ok(()));
    assert_eq!(publish(&mut dev, alone), Ok(()));
    for n in [1, 2, 3] {
        assert!(found(&storage, n).is_some(), "key {n}");
    }
}

#[test]
fn a_page_leaves_a_local_drive_250_us_behind_its_first_row_with_no_later_fill() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (sharing(0), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let turn = |dev: &mut Device<'_, '_>, now: u64| {
        let mut out = Vec::with_capacity(8);
        dev.volume.begin_write_turn(8, now);
        dev.volume.poll_terminals(now, &out);
        let _ = dev.volume.poll_storage_prepared(now, &mut out);
        writes(&dev.control).len()
    };
    dev.control.clear_capture();
    turn(&mut dev, 1_000);
    let one = sent(&storage, &mut dev, 1);
    dev.volume.flush_writes();
    assert_eq!(turn(&mut dev, 1_100), 1, "the first page alone");
    let two = sent(&storage, &mut dev, 2);
    assert_eq!(place(&storage, &one), place(&storage, &two));
    dev.volume.flush_writes();
    assert_eq!(
        turn(&mut dev, 1_249),
        2,
        "a later row starts no wait of its own"
    );
    assert_eq!(turn(&mut dev, 1_250), 3, "the page");

    let three = sent(&storage, &mut dev, 3);
    dev.volume.flush_writes();
    assert_eq!(turn(&mut dev, 1_260), 4, "the next page waits");
    dev.volume.page_waits(false);
    assert_eq!(turn(&mut dev, 1_261), 5, "a stop ends the wait");
    drive(&mut dev.volume, &dev.control);
    for fill in [one, two, three] {
        assert_eq!(publish(&mut dev, fill), Ok(()));
    }
}

#[test]
fn a_page_that_waits_takes_a_later_row_behind_a_turn_with_no_write_left() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (sharing(0), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    dev.control.clear_capture();
    dev.volume.begin_write_turn(1, 0);
    let one = sent(&storage, &mut dev, 1);
    assert_eq!(dev.volume.turn_write_room(), 0, "premise");
    dev.volume.flush_writes();
    dev.volume.begin_write_turn(8, 10);
    let two = sent(&storage, &mut dev, 2);
    assert_eq!(place(&storage, &one), place(&storage, &two));
    assert_eq!(writes(&dev.control).len(), 2, "the page waits");
}

#[test]
fn a_member_that_ends_ahead_of_its_page_gives_its_hold_back_once_behind_the_page_s_terminal() {
    for join in JOINS {
        for way in ["cancel", "stop", "expiry", "revoked"] {
            let case = format!("join {join}, {way}");
            let (storage, arena) = (sharing(join), buffers());
            let mut dev = tenure(&storage, &arena, 8);
            let whole = free(&storage);
            let [one, two] = [1, 2].map(|n| sent(&storage, &mut dev, n));
            let page = place(&storage, &one);
            assert_eq!(holds(&storage, page), EVERY_HOLD, "{case}");
            match way {
                "cancel" => one.abort(),
                "revoked" => {
                    let _ = invalidate(&storage, 1);
                    drop(one);
                }
                "expiry" => {
                    dev.volume.flush_writes();
                    drive(&mut dev.volume, &dev.control);
                    let late = one.publish(&mut dev.volume, 1, TRIES, &mut budget());
                    assert_eq!(late.err(), Some(FillPublishError::Expired), "{case}");
                }
                _ => {
                    let _ = dev.volume.close();
                    one.abort();
                }
            }
            serve(&storage);
            let waits = way != "expiry" && way != "stop";
            if waits {
                assert_eq!(
                    holds(&storage, page),
                    EVERY_HOLD,
                    "{case}: ahead of the write"
                );
            }
            dev.volume.flush_writes();
            drive(&mut dev.volume, &dev.control);
            let published = publish(&mut dev, two);
            assert_eq!(published.is_ok(), way != "stop", "{case}: {published:?}");
            if way == "stop" {
                serve(&storage);
            } else {
                emptied(&storage, &mut dev, &[2]);
            }
            assert_eq!(
                (holds(&storage, page), free(&storage)),
                (0, whole),
                "{case}"
            );
            assert_eq!(judged(&storage), Ok(()), "{case}");
        }
    }
}

fn second<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    a: &TenureA,
) -> Device<'s, 'a> {
    let named = ShardRecord {
        checkpoint: Some(a.named),
        ..record()
    };
    let source = (&named, layout(), session_at(3, 4));
    let mut dev = warm_device(storage, arena, &a.media, source, None, None).expect("warm");
    assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
    let limits = (SUFFIX_LIMITS, &layout());
    let own = Suffix {
        session: session_at(3, 4).get(),
        start: 0,
        certified: 0,
        end: 8,
    };
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), limits, own, 0));
    assert_eq!(opened, Ok(true), "premise: B's log opens");
    storage.readiness.opened();
    dev.volume.certify_to(u64::MAX);
    dev
}

fn third(a: &TenureA, suffix: Suffix, (first, keys): (bool, &[u8]), case: &str) -> Vec<bool> {
    let (storage, arena) = (sharing(0), buffers());
    let named = ShardRecord {
        checkpoint: Some(a.named),
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        ..record()
    };
    let source = (&named, layout(), session_at(3, 6));
    let dev = warm_device(&storage, &arena, &a.media, source, None, None).expect("warm");
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::Open,
        "{case}"
    );
    let mut reader = storage.register().unwrap();
    let mut pages = Vec::new();
    let found: Vec<bool> = (keys.iter())
        .map(|&n| match lookup(&mut reader, &key(n), 4) {
            Ok(lease) => {
                let named = (n, lease.id(), suffix.session);
                let whole = built(&storage, named, &body(n));
                assert_eq!(
                    stored(&storage, &dev.control, named),
                    whole,
                    "{case}: key {n}"
                );
                pages.extend(storage.pool().tail_places().get(lease.id().slot_index()));
                true
            }
            Err(LookupError::Missing) => false,
            Err(refused) => panic!("{case}: key {n}: {refused:?}"),
        })
        .collect();
    if let Some(&page) = pages.first() {
        assert!(pages.iter().all(|other| *other == page), "{case}");
        assert_eq!(usize::from(holds(&storage, page)), pages.len(), "{case}");
    }
    let kept = lookup(&mut reader, &key(1), 4).is_ok();
    assert_eq!(kept, first, "{case}: A's object");
    assert_eq!(judged(&storage), Ok(()), "{case}");
    found
}

fn first_tenure() -> TenureA {
    tenure_a_with(1, |_| [&key(1)[..4], &[1; 40][..]].concat())
}

fn recorded(storage: &Storage<TestPlatform>) -> Suffix {
    storage.with_suffix(|log| log.recorded()).unwrap()
}

#[test]
fn a_member_invalidated_ahead_of_its_page_leaves_one_entry_and_one_hold_behind_a_restart() {
    let a = first_tenure();
    let suffix = {
        let (storage, arena) = (sharing(0), buffers());
        let mut dev = second(&storage, &arena, &a);
        let [one, two] = [2, 3].map(|n| sent(&storage, &mut dev, n));
        assert_eq!(place(&storage, &one), place(&storage, &two));
        dev.volume.flush_writes();
        assert!(!invalidate(&storage, 2), "the key has no entry yet");
        drive(&mut dev.volume, &dev.control);
        assert!(
            publish(&mut dev, one).is_err(),
            "a revoked fill publishes nothing"
        );
        assert_eq!(publish(&mut dev, two), Ok(()));
        assert!(settle(&storage, &mut dev), "premise: the INSERT is durable");
        recorded(&storage)
    };
    assert_eq!(third(&a, suffix, (true, &[2, 3]), "restart"), [false, true]);
}

#[test]
fn a_restart_with_no_leave_to_write_reads_each_member_whole_and_gives_a_later_fill_its_own_units() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let a = first_tenure();
        let suffix = {
            let (storage, arena) = (sharing(0), buffers());
            let mut dev = second(&storage, &arena, &a);
            let fills = [2, 3].map(|n| sent(&storage, &mut dev, n));
            dev.volume.flush_writes();
            drive(&mut dev.volume, &dev.control);
            for fill in fills {
                assert_eq!(publish(&mut dev, fill), Ok(()));
            }
            assert!(
                settle(&storage, &mut dev),
                "premise: each INSERT is durable"
            );
            recorded(&storage)
        };
        let _kind = OfKind::hold(match kind {
            DeviceKind::Hdd => |facts| facts.kind = DeviceKind::Hdd,
            _ => |facts| facts.kind = DeviceKind::Nvme,
        });
        let storage = storage_changed(|config| {
            config.body_cap = 5 * IO_UNIT;
            config.volume.shared_tails = true;
        });
        let arena = buffers();
        let named = ShardRecord {
            checkpoint: Some(a.named),
            ancestry: Ancestry::new(&[suffix]).unwrap(),
            ..record()
        };
        let source = (&named, layout(), session_at(3, 6));
        let mut dev = warm_device(&storage, &arena, &a.media, source, None, None).expect("warm");
        let mut reader = storage.register().unwrap();
        for n in [2, 3] {
            let lease = lookup(&mut reader, &key(n), 4).expect("the member is loaded");
            let slot = lease.id().slot_index();
            assert!(storage.pool().tail_places().get(slot).is_some(), "key {n}");
            let read = read_back(&mut dev.volume, &dev.control, &lease);
            assert_eq!(read.status, ReadStatus::Complete, "key {n}");
            assert!(read.bytes == body(n), "key {n}");
        }
        let limits = (SUFFIX_LIMITS, &layout());
        let own = Suffix {
            session: session_at(3, 6).get(),
            start: 8,
            certified: 8,
            end: 16,
        };
        let opened =
            storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), limits, own, 0));
        assert_eq!(opened, Ok(true), "premise: this tenure's log opens");
        storage.readiness.opened();
        dev.volume.certify_to(u64::MAX);
        storage.pool().tail_units().formed();
        let before = records(&storage);
        let later = sent(&storage, &mut dev, 4);
        let slot = later.id().slot_index();
        let units = storage.pool().records()[slot].locator().len_units();
        let place = storage.pool().tail_places().get(slot);
        assert_eq!((units, place), (2, None), "a record with no shared page");
        dev.volume.flush_writes();
        drive(&mut dev.volume, &dev.control);
        assert_eq!(publish(&mut dev, later), Ok(()));
        assert_eq!(records(&storage), before + 1, "its INSERT");
        assert_eq!(judged(&storage), Ok(()));
    }
}

fn put<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
    len: usize,
) -> usize {
    let mut fill = reserve(storage, &key(n), 0, len).unwrap();
    let taken = fill.receive(&mut dev.volume, &bytes(len, u64::from(n)), &mut ample_io());
    assert_eq!(taken, Ok(len));
    dev.volume.flush_writes();
    drive(&mut dev.volume, &dev.control);
    let slot = fill.id().slot_index();
    assert_eq!(publish(dev, fill), Ok(()));
    slot
}

#[test]
fn a_record_with_no_row_in_a_member_s_former_slot_is_captured_and_recorded_with_no_place() {
    const ALONE: usize = 3_000;
    let a = first_tenure();
    let (suffix, later) = {
        let (storage, arena) = (sharing(0), buffers());
        let mut dev = second(&storage, &arena, &a);
        let captured = |slot: usize| {
            let pool = storage.pool();
            let mut access = pool.lock().unwrap();
            let captured = pool.capture_entry(&mut access.tables(), slot);
            access.release();
            captured.unwrap().1.place
        };
        let former = put(&storage, &mut dev, 2, BODY);
        assert!(captured(former).is_some(), "an entry with a row");
        emptied(&storage, &mut dev, &[2]);
        let mut later = 4..60;
        let later = later.find(|&n| put(&storage, &mut dev, n, ALONE) == former);
        let later = later.expect("premise: a later record takes the slot");
        assert_eq!(captured(former), None, "an entry with no row");
        let member = put(&storage, &mut dev, 3, BODY);
        assert!(captured(member).is_some(), "a later entry with a row");
        assert!(
            settle(&storage, &mut dev),
            "premise: each record is durable"
        );
        (recorded(&storage), later)
    };
    let (storage, arena) = (sharing(0), buffers());
    let named = ShardRecord {
        checkpoint: Some(a.named),
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        ..record()
    };
    let source = (&named, layout(), session_at(3, 6));
    let mut dev = warm_device(&storage, &arena, &a.media, source, None, None).expect("warm");
    let mut reader = storage.register().unwrap();
    for (n, len, has_row) in [(later, ALONE, false), (3, BODY, true)] {
        let lease = lookup(&mut reader, &key(n), 4).expect("the record is replayed");
        let place = storage.pool().tail_places().get(lease.id().slot_index());
        assert_eq!(place.is_some(), has_row, "key {n}");
        let read = read_back(&mut dev.volume, &dev.control, &lease);
        assert_eq!(read.status, ReadStatus::Complete, "key {n}");
        assert!(read.bytes == bytes(len, u64::from(n)), "key {n}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    End(usize),
    Publish(u8),
    Land,
}

#[test]
fn a_kill_behind_each_step_of_two_members_leaves_whole_objects_or_misses() {
    use Step::{End, Land, Publish};
    let ends = [[0, 1, 2], [2, 0, 1], [0, 2, 1]];
    let mut listed = [0usize; 3];
    for order in ends {
        let mut steps: Vec<Step> = order.map(End).to_vec();
        steps.extend([Publish(2), Land, Publish(3), Land]);
        for (kill, seed) in (0..=steps.len()).flat_map(|kill| [0, 1, 2].map(|seed| (kill, seed))) {
            let case = format!("order {order:?}, killed behind {kill} steps, seed {seed}");
            let a = first_tenure();
            let (mut published, mut landed) = ([false; 2], [false; 2]);
            let suffix = {
                let (storage, arena) = (sharing(0), buffers());
                let mut dev = second(&storage, &arena, &a);
                dev.control.clear_capture();
                let mut fills = [2, 3].map(|n| Some(sent(&storage, &mut dev, n)));
                dev.volume.flush_writes();
                let commands = writes(&dev.control);
                assert_eq!(commands.len(), 3, "{case}");
                for &step in &steps[..kill] {
                    match step {
                        End(at) => end(&mut dev, commands[at].0),
                        Publish(n) => {
                            let at = usize::from(n - 2);
                            let fill = fills[at].take().unwrap();
                            assert_eq!(publish(&mut dev, fill), Ok(()), "{case}");
                            published[at] = true;
                        }
                        Land => {
                            assert!(settle(&storage, &mut dev), "{case}");
                            landed = published;
                        }
                    }
                }
                let suffix = recorded(&storage);
                dev.control.cut(seed);
                suffix
            };
            let found = third(&a, suffix, (true, &[2, 3]), &case);
            for at in 0..2 {
                assert!(
                    found[at] || !landed[at],
                    "{case}: a durable INSERT is loaded"
                );
                assert!(published[at] || !found[at], "{case}: no INSERT, no entry");
            }
            listed[found.iter().filter(|found| **found).count()] += 1;
        }
    }
    assert!(
        listed.iter().all(|&count| count >= 9),
        "premise: {listed:?}"
    );
}

#[test]
fn a_page_opens_beside_a_free_unit_0_and_a_restart_names_it() {
    let a = first_tenure();
    let suffix = {
        let (storage, arena) = (sharing(0), buffers());
        let mut dev = second(&storage, &arena, &a);
        let mut fill = reserve(&storage, &key(2), 0, BODY).unwrap();
        emptied(&storage, &mut dev, &[1]);
        let lowest = {
            let pool = storage.live_pool().unwrap();
            let mut access = pool.lock().unwrap();
            let runs = access.tables().extents().free_set();
            access.release();
            runs[0].0
        };
        assert_eq!(lowest, 0, "premise: A's object lay on unit 0");
        let taken = fill.receive(&mut dev.volume, &body(2), &mut ample_io());
        assert_eq!((taken, fill.submit_refused()), (Ok(BODY), false));
        assert_ne!(place(&storage, &fill).unit(), 0);
        dev.volume.flush_writes();
        drive(&mut dev.volume, &dev.control);
        assert_eq!(publish(&mut dev, fill), Ok(()));
        assert!(settle(&storage, &mut dev), "premise: the INSERT is durable");
        recorded(&storage)
    };
    assert_eq!(third(&a, suffix, (false, &[2]), "restart"), [true]);
}

fn escrow(storage: &Storage<TestPlatform>) -> u64 {
    storage.pool().telemetry().escrow()
}

#[test]
fn a_fill_refused_at_its_page_s_promise_holds_nothing() {
    let (storage, arena) = (sharing(0), buffers());
    let _dev = tenure(&storage, &arena, 8);
    let mut held = Vec::new();
    while free(&storage) > 2 {
        held.push(storage.reserve(Some(0), Some(40), &mut budget()).unwrap());
    }
    let attempt = |n: u8| reserve(&storage, &key(n), 0, BODY);
    assert_eq!(attempt(1).err(), Some(FillReserveError::CleanReserve));
    assert_eq!((free(&storage), escrow(&storage)), (2, 0));
    assert_eq!(judged(&storage), Ok(()));
    assert_eq!(held.pop().unwrap().cancel(), Ok(()));
    let fill = attempt(2).expect("a unit, the page's and the clean reserve");
    assert_eq!((free(&storage), escrow(&storage)), (2, 1));
    fill.abort();
    assert_eq!((free(&storage), escrow(&storage)), (3, 0));
}

#[test]
fn a_member_whose_page_finds_no_unit_until_its_end_gives_back_its_units_and_its_promise() {
    let mut config = wide_config(8, 600);
    config.volume.shared_tails = true;
    let (storage, arena) = (formed(wide_from(2, &config)), buffers());
    let mut dev = Device::new(&storage, &arena);
    let whole = free(&storage);
    let mut fill = reserve(&storage, &key(1), 0, BODY).unwrap();
    let taken = {
        let pool = storage.live_pool().unwrap();
        let mut access = pool.lock().unwrap();
        let mut tables = access.tables();
        let limit = pool.image.extent_bound;
        let taken = (0..)
            .take_while(|_| {
                let budget = &mut WorkBudget::new(limit);
                (tables.extents().reserve_unit_below(512, limit, budget)).is_ok()
            })
            .count() as u64;
        access.release();
        taken
    };
    let sent = fill.receive(&mut dev.volume, &body(1), &mut ample_io());
    assert_eq!((sent, fill.submit_refused()), (Ok(BODY), true));
    for _ in 0..4 {
        drive(&mut dev.volume, &dev.control);
        let again = fill.receive(&mut dev.volume, &[], &mut ample_io());
        assert_eq!(again, Err(ReceiveError::TableFull));
        let progress = fill.progress(&dev.volume);
        assert_eq!((progress.submitted_units, progress.len_units), (1, 2));
    }
    assert_eq!((free(&storage), escrow(&storage)), (whole - 1 - taken, 1));
    fill.abort();
    serve(&storage);
    assert_eq!((free(&storage), escrow(&storage)), (whole - taken, 0));
}

#[test]
fn a_page_that_a_busy_pool_gate_refuses_opens_at_the_fill_s_next_step() {
    let (storage, arena) = (sharing(0), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    dev.volume.count_clients(super::ClientWrites::new(1, 1));
    dev.volume.tag_client(0, 0);
    let counts = |dev: &Device<'_, '_>| (dev.volume.writes_of(0), dev.volume.uploads_writing());
    let mut fill = reserve(&storage, &key(1), 0, BODY).unwrap();
    let gate = storage.live_pool().unwrap().lock().unwrap();
    let taken = fill.receive(&mut dev.volume, &body(1), &mut ample_io());
    assert_eq!((taken, fill.submit_refused()), (Ok(BODY), true));
    assert!(fill.tag_writes(&mut dev.volume, 0), "the upload's tag");
    assert_eq!(counts(&dev), (1, 1), "its unit");
    gate.release();
    let again = fill.receive(&mut dev.volume, &[], &mut ample_io());
    assert_eq!(
        again,
        Err(ReceiveError::TableFull),
        "one try of the gate a turn"
    );
    poll(&mut dev);
    let again = fill.receive(&mut dev.volume, &[], &mut ample_io());
    assert_eq!(again, Ok(0));
    assert_eq!(
        counts(&dev),
        (2, 1),
        "its unit and the page, which it joins behind its tag"
    );
    dev.volume.flush_writes();
    drive(&mut dev.volume, &dev.control);
    assert_eq!(counts(&dev), (0, 0));
    assert_eq!(publish(&mut dev, fill), Ok(()));
}

fn member_len(body: u64) -> u64 {
    (1..)
        .map(|chunks| (chunks, 84 + 4 * chunks + body))
        .find(|(chunks, len)| *len <= chunks * CHUNK)
        .unwrap()
        .1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Road {
    Pieces(usize),
    Lent,
}

#[test]
fn a_member_of_any_length_lands_as_its_whole_record() {
    const WIDE: u32 = 8 * IO_UNIT as u32;
    let mut lengths = Vec::new();
    for units in [1, 2, 4, 5] {
        lengths.extend([1, TAIL, 128].map(|tail| {
            let least = (units * UNIT + tail) as u64;
            (1..).find(|&body| member_len(body) >= least).unwrap()
        }));
    }
    for (join, granted) in [(0, BUFFER), (0, WIDE), (WIDE, WIDE)] {
        for road in [Road::Pieces(1 << 20), Road::Pieces(997), Road::Lent] {
            let mut config = wide_config(8, 128);
            config.volume.shared_tails = true;
            config.volume.write_join = join;
            let storage = formed(wide_from(2, &config));
            let arena = arena_classed((8, WIDE), (4, SMALL_EXTENT));
            let mut dev = Device::granting(&storage, &arena, (granted, 8));
            for &len in &lengths {
                let case = format!("{len} bytes, join {join}, transfer {granted}, {road:?}");
                let body = bytes(len as usize, len);
                let mut fill = reserve(&storage, &key(1), 0, body.len()).unwrap();
                let record = member_len(len);
                assert_eq!(fill.layout().units() as u64, record / UNIT as u64, "{case}");
                let mut packets = Vec::new();
                let copied = dev.volume.report().write_lists_copied;
                match (road, fill.lends(&dev.volume)) {
                    (Road::Lent, Some(first)) => {
                        let (held, pieces) = frames(&arena, &body, first, 0xEE);
                        packets = held;
                        for (piece, checksum) in pieces {
                            let at = fill.received();
                            let budget = &mut ample_io();
                            let lent = fill.lend(&mut dev.volume, piece, checksum, budget);
                            assert!(lent.is_ok(), "{case}: the piece at {at}");
                            assert!(fill.verified(at, checksum), "{case}");
                        }
                        let ended = fill.receive(&mut dev.volume, &[], &mut ample_io());
                        assert_eq!(ended, Ok(0), "{case}");
                    }
                    (road, _) => {
                        let piece = match road {
                            Road::Pieces(piece) => piece,
                            Road::Lent => 1 << 20,
                        };
                        let (volume, control) = (&mut dev.volume, &dev.control);
                        receive_all(&mut fill, volume, control, &body, piece);
                    }
                }
                dev.volume.flush_writes();
                drive(&mut dev.volume, &dev.control);
                assert!(fill.is_ready(&dev.volume), "{case}");
                assert_eq!(dev.volume.report().write_lists_copied, copied, "{case}");
                let named = (1, fill.id(), dev.volume.session());
                let tail = (record % UNIT as u64) as u8;
                let whole = built(&storage, named, &body);
                assert!(
                    stored_of(&storage, &dev.control, named, tail) == whole,
                    "{case}"
                );
                assert_eq!(publish(&mut dev, fill), Ok(()), "{case}");
                drop(packets);
                assert!(invalidate(&storage, 1), "{case}");
                dev.volume.certify_to(u64::MAX);
                serve(&storage);
                assert_eq!((free(&storage), escrow(&storage)), (128, 0), "{case}");
            }
        }
    }
}

#[test]
fn a_run_carries_its_members_and_their_page_in_one_command() {
    let (storage, arena) = (sharing(JOINS[1]), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let whole = free(&storage);
    dev.control.clear_capture();
    let one = sent(&storage, &mut dev, 1);
    let two = sent(&storage, &mut dev, 2);
    let first = first_byte(&storage, &one);
    let page = page_byte(&storage, place(&storage, &one));
    assert_eq!(
        (page, first_byte(&storage, &two)),
        (first + UNIT, first + 2 * UNIT)
    );
    assert_eq!(place(&storage, &one), place(&storage, &two));
    dev.volume.flush_writes();
    let sent = writes(&dev.control);
    let ranges: Vec<_> = sent.iter().map(|write| (write.1, write.2)).collect();
    assert_eq!(ranges, [(first, 3)]);
    drive(&mut dev.volume, &dev.control);
    for (n, fill) in [(1, one), (2, two)] {
        let named = (n, fill.id(), dev.volume.session());
        assert_eq!(
            stored(&storage, &dev.control, named),
            built(&storage, named, &body(n))
        );
        assert_eq!(publish(&mut dev, fill), Ok(()));
    }
    emptied(&storage, &mut dev, &[1, 2]);
    assert_eq!(free(&storage), whole);
}

#[test]
fn a_full_page_leaves_and_the_next_member_opens_another() {
    for waits in [false, true] {
        full_page(waits);
    }
}

fn full_page(waits: bool) {
    let _kind = waits.then(|| OfKind::hold(|facts| facts.kind = DeviceKind::Nvme));
    const FILLS: usize = 42;
    const ROWS: usize = (UNIT - 116 - 2) / (10 + TAIL);
    assert_eq!(ROWS, 40);
    let storage = storage_with_fills(FILLS, |config| {
        config.body_cap = 5 * IO_UNIT;
        config.lease_limit = 2 * FILLS + 8;
        config.volume.shared_tails = true;
    });
    let storage = formed(storage);
    let arena = arena_with(4, 90);
    let (volume, control) = attach_shaped(&storage, &arena, 64, BUFFER).unwrap();
    let mut dev = Device { volume, control };
    let whole = free(&storage);
    dev.control.clear_capture();
    let keys = 1..=FILLS as u8;
    let fills: Vec<_> = (keys.clone())
        .map(|n| sent(&storage, &mut dev, n))
        .collect();
    let pages: Vec<_> = fills.iter().map(|fill| place(&storage, fill)).collect();
    assert!(pages[..ROWS].iter().all(|page| *page == pages[0]));
    assert!(pages[ROWS] != pages[0] && pages[ROWS] == pages[ROWS + 1]);
    assert_eq!(writes(&dev.control).len(), FILLS, "each first page is sent");
    dev.volume.flush_writes();
    let left = if waits { 1 } else { 2 };
    assert_eq!(writes(&dev.control).len(), FILLS + left, "waits: {waits}");
    dev.volume.page_waits(false);
    drive(&mut dev.volume, &dev.control);
    let session = dev.volume.session();
    for (n, fill) in keys.clone().zip(fills) {
        let named = (n, fill.id(), session);
        assert_eq!(
            stored(&storage, &dev.control, named),
            built(&storage, named, &body(n))
        );
        assert_eq!(publish(&mut dev, fill), Ok(()), "key {n}");
    }
    assert_eq!(free(&storage), whole - FILLS as u64 - 2);
    dev.volume.certify_to(u64::MAX);
    for n in keys {
        assert!(invalidate(&storage, n));
    }
    for _ in 0..8 {
        serve(&storage);
    }
    assert_eq!((free(&storage), escrow(&storage)), (whole, 0));
}

#[test]
fn a_header_of_version_4_stands_on_members_alone() {
    let bodies = [
        (4_010, 1),
        (4_008, 0),
        (5_000, 0),
        (3_000, 0),
        (61_440, 1),
        (65_426, 0),
    ];
    let mut config = wide_config(8, 128);
    config.body_cap = 80_000;
    config.volume.shared_tails = true;
    let storage = formed(wide_from(bodies.len(), &config));
    let arena = pools_on(TestPlatform::heap(4096), (4, BUFFER), (16, 65_536), 4096);
    let mut dev = Device::granting(&storage, &arena, (65_536, 16));
    let mut fills = Vec::new();
    for (n, (len, member)) in (1..).zip(bodies) {
        let body = bytes(len, n);
        let mut fill = reserve(&storage, &key(n as u8), 0, len).unwrap();
        assert_eq!(
            usize::from(fill.layout().is_member()),
            member,
            "{len} bytes"
        );
        if n > 2 {
            receive_all(&mut fill, &mut dev.volume, &dev.control, &body, len);
        } else {
            let taken = fill.receive(&mut dev.volume, &body, &mut ample_io());
            assert_eq!((taken, fill.submit_refused()), (Ok(len), false));
        }
        fills.push((fill, body, member));
    }
    dev.volume.flush_writes();
    drive(&mut dev.volume, &dev.control);
    for (n, (fill, body, member)) in (1..).zip(fills) {
        let len = body.len();
        let start = first_byte(&storage, &fill);
        let word = dev.control.device(start + 8, 4);
        let expected: u32 = if member == 1 { 4 | 2 << 16 } else { 3 };
        assert_eq!(word, expected.to_le_bytes(), "{len} bytes");
        let place = storage.pool().tail_places().get(fill.id().slot_index());
        assert_eq!(usize::from(place.is_some()), member, "{len} bytes");
        if member == 0 {
            let whole = record_bytes(
                &storage,
                key(n),
                fill.id(),
                dev.volume.session(),
                &[],
                &body,
            );
            assert!(
                dev.control.device(start, whole.len()) == whole,
                "{len} bytes"
            );
        }
        assert_eq!(publish(&mut dev, fill), Ok(()), "{len} bytes");
    }
}

fn answering(kept: usize) -> Storage<TestPlatform> {
    answering_in(kept, false)
}

/// [`answering`] whose journal names a removed object in the short form where `short`.
fn answering_in(kept: usize, short: bool) -> Storage<TestPlatform> {
    formed(storage_changed(|config| {
        config.body_cap = 5 * IO_UNIT;
        config.volume.shared_tails = true;
        config.volume.kept_tails = kept;
        config.volume.short_removals = short;
    }))
}

fn answered<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
) -> Result<AllocationId, FillPublishError> {
    answered_as(storage, dev, n, &body(n), DEADLINE)
}

fn answered_as<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    body: &[u8],
    deadline: u64,
) -> Result<AllocationId, FillPublishError> {
    dev.control.clear_capture();
    let fill = sent_as(storage, dev, &key(n), body);
    let id = fill.id();
    let first = writes(&dev.control)[0].0;
    end(dev, first);
    let published = fill.publish(&mut dev.volume, deadline, TRIES, &mut budget());
    published?;
    Ok(id)
}

fn end_pages(dev: &mut Device<'_, '_>) {
    dev.volume.page_waits(false);
    poll(dev);
    drive(&mut dev.volume, &dev.control);
    poll(dev);
}

fn is_member(storage: &Storage<TestPlatform>, id: AllocationId) -> bool {
    let pool = storage.pool();
    let capture = pool.capture_membership_guard().unwrap();
    pool.capture_step(&capture, id.slot_index()) != 0
}

fn found(storage: &Storage<TestPlatform>, n: u8) -> Option<AllocationId> {
    let mut reader = storage.register().unwrap();
    lookup(&mut reader, &key(n), 4).ok().map(|lease| lease.id())
}

/// [`found`] with the refusal of a lookup that gives no lease, so an absent key reads apart from a busy one.
fn looked(storage: &Storage<TestPlatform>, n: u8) -> Result<AllocationId, LookupError> {
    let mut reader = storage.register().unwrap();
    lookup(&mut reader, &key(n), 4).map(|lease| lease.id())
}

#[test]
fn a_fill_is_answered_ahead_of_its_page_and_recorded_behind_it() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let (whole, before) = (free(&storage), records(&storage));
    let id = answered(&storage, &mut dev, 1).unwrap();
    assert_eq!(found(&storage, 1), Some(id), "a hit finds it");
    assert_eq!(
        (records(&storage), is_member(&storage, id)),
        (before, false)
    );
    end_pages(&mut dev);
    assert_eq!(
        (records(&storage), is_member(&storage, id)),
        (before + 1, true)
    );
    assert!(!dev.volume.pages_stand());
    let named = (1, id, dev.volume.session());
    assert_eq!(
        stored(&storage, &dev.control, named),
        built(&storage, named, &body(1))
    );
    assert_eq!(judged(&storage), Ok(()));
    let kept = || storage.pool().kept().len(id);
    assert_eq!(kept(), Some(TAIL as u8));
    emptied(&storage, &mut dev, &[1]);
    assert_eq!(free(&storage), whole);
    assert_eq!(kept(), None, "the return empties the place");
    let word = storage.pool().tail_places().get(id.slot_index());
    assert_eq!(word, None, "the return empties the slot's word");
}

fn hit<'s>(dev: &mut Device<'s, '_>, lease: &ExtentLease<'s, TestPlatform>) -> Vec<usize> {
    dev.control.clear_capture();
    let read = read_back(&mut dev.volume, &dev.control, lease);
    assert_eq!(read.status, ReadStatus::Complete);
    assert!(read.bytes == body(1), "another object's bytes");
    reads(&dev.control)
}

#[test]
fn a_hit_on_a_member_with_no_kept_place_takes_its_row_from_the_volume_until_the_page_lands() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for leaves in [false, true] {
        let (storage, arena) = (answering(0), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let (whole, before) = (free(&storage), records(&storage));
        let id = answered(&storage, &mut dev, 1).expect("answered ahead of its page");
        let mut reader = storage.register().unwrap();
        let lease = lookup(&mut reader, &key(1), 4).expect("a hit finds it");
        let place = storage.pool().tail_places().get(id.slot_index()).unwrap();
        let (unit, page) = (
            device_byte(
                &storage,
                storage.pool().records()[id.slot_index()].locator(),
            ),
            page_byte(&storage, place),
        );
        let out = leaves.then(|| {
            dev.control.clear_capture();
            dev.volume.page_waits(false);
            poll(&mut dev);
            let out = writes(&dev.control)[0];
            assert_eq!(out.1, page, "premise: the page's write is out");
            dev.control.hold(out.0);
            out.0
        });
        assert_eq!(
            hit(&mut dev, &lease),
            [unit],
            "one command, for its own unit"
        );
        assert_eq!(hit(&mut dev, &lease), [unit], "the next hit as the first");
        assert_eq!(records(&storage), before, "no INSERT ahead of the page");
        if let Some(out) = out {
            dev.control.release(out);
        }
        end_pages(&mut dev);
        assert_eq!(records(&storage), before + 1, "one INSERT behind it");
        assert_eq!(
            hit(&mut dev, &lease),
            [unit, page],
            "the row lies on the page alone"
        );
        drop(lease);
        emptied(&storage, &mut dev, &[1]);
        assert_eq!(free(&storage), whole);
    }
}

#[test]
fn a_lease_reads_its_object_whole_behind_its_removal_ahead_of_its_page() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let ways = ["evicted", "invalidated", "replaced"];
    let rows = [(64, false), (64, true), (0, false), (0, true)];
    for (way, (kept, page_first)) in (ways.into_iter()).flat_map(|way| rows.map(|row| (way, row))) {
        let case = format!("{way}, {kept} places, the page ends ahead of the lease: {page_first}");
        let (storage, arena) = (answering(kept), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let whole = free(&storage);
        let id = answered(&storage, &mut dev, 1).unwrap();
        let own = storage.pool().records()[id.slot_index()].locator();
        let own = device_byte(&storage, own);
        let mut reader = storage.register().unwrap();
        let lease = lookup(&mut reader, &key(1), 4).expect("a hit finds it");
        match way {
            "invalidated" => assert!(invalidate(&storage, 1)),
            "replaced" => assert!(answered_as(&storage, &mut dev, 1, &body(99), DEADLINE).is_ok()),
            _ => {
                let budget = &mut WorkBudget::new(1 << 20);
                let left = storage.remove_exact(
                    storage.fingerprint_of(&key(1)).unwrap().2,
                    id,
                    (false, None, None, 0),
                    1,
                    budget,
                );
                left.expect("premise: it leaves the index").record();
            }
        }
        assert_eq!(hit(&mut dev, &lease), [own], "{case}: its own unit alone");
        assert_eq!(storage.pool().failed_writes.taken_count(), 0, "{case}");
        let page = storage.pool().tail_places().get(id.slot_index());
        let page = page.expect("premise: the slot names its page");
        let in_the_slot = || {
            let (pool, slot) = (storage.pool(), id.slot_index());
            let gate = pool.lock().unwrap();
            let (kept, places) = (pool.kept(), pool.tail_places());
            let words = [kept.0.get(slot * kept.1.words()), places.0.get(slot)];
            let set = words.map(|word| word.is_some_and(|word| word.load(Ordering::Relaxed) != 0));
            let mut bytes = [0; TAIL];
            let row = (kept.copy(id, TAIL as u8, &mut bytes)).then_some(bytes);
            let named = (row, places.get(slot));
            gate.release();
            (named, set)
        };
        let row = (kept > 0).then(|| body(1)[UNIT - HEADER..].try_into().unwrap());
        let held = ((row, Some(page)), [kept > 0, true]);
        if page_first {
            end_pages(&mut dev);
            emptied(&storage, &mut dev, &[]);
            assert_eq!(in_the_slot(), held, "{case}: the lease holds");
            let landed = (kept == 0).then(|| page_byte(&storage, page));
            let reads: Vec<_> = [own].into_iter().chain(landed).collect();
            assert_eq!(hit(&mut dev, &lease), reads, "{case}: behind its page");
        }
        drop(lease);
        if !page_first {
            emptied(&storage, &mut dev, &[]);
            assert_eq!(in_the_slot(), held, "{case}: the page's write holds");
            end_pages(&mut dev);
        }
        let left: &[u8] = if way == "replaced" { &[1] } else { &[] };
        emptied(&storage, &mut dev, left);
        assert_eq!(
            in_the_slot(),
            ((None, None), [false; 2]),
            "{case}: no kept tag and no page"
        );
        assert_eq!(write_holds(&storage), (Vec::new(), 0), "{case}");
        assert_eq!(storage.pool().failed_writes.taken_count(), 0, "{case}");
        assert_eq!(free(&storage), whole, "{case}: each unit is back");
        assert_eq!(judged(&storage), Ok(()), "{case}");
    }
}

#[test]
fn a_hit_checks_the_bytes_it_read_by_the_row_that_the_volume_holds() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for changed in [0, UNIT / 2, UNIT - 1] {
        let (storage, arena) = (answering(0), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let id = answered(&storage, &mut dev, 1).unwrap();
        let mut reader = storage.register().unwrap();
        let lease = lookup(&mut reader, &key(1), 4).unwrap();
        let place = storage.pool().tail_places().get(id.slot_index()).unwrap();
        let own = storage.pool().records()[id.slot_index()].locator();
        let mut unit = extent(&storage, &dev.control, own);
        unit[changed] ^= 1;
        lay(&storage, &dev.control, own, &unit);
        dev.volume.page_waits(false);
        dev.control.clear_capture();
        let read = read_back(&mut dev.volume, &dev.control, &lease);
        let events = dev.control.capture().events;
        let page = page_byte(&storage, place) as u64;
        let (mut page_write, mut landed, mut asked) = (None, false, false);
        for event in events {
            match event {
                Captured::Submitted {
                    token,
                    operation,
                    device,
                    ..
                } if device.start() == page => match operation {
                    Operation::Read => {
                        assert!(landed, "byte {changed}: ahead of the page's write");
                        asked = true;
                    }
                    _ => page_write = Some(token),
                },
                Captured::Delivered { token, .. } => landed |= page_write == Some(token),
                _ => {}
            }
        }
        assert_eq!(
            asked,
            changed > 0,
            "byte {changed}: a header with no magic asks for no page"
        );
        assert_ne!(read.status, ReadStatus::Complete, "byte {changed}");
        assert!(read.bytes.is_empty(), "byte {changed}");
    }
}

#[test]
fn an_object_that_leaves_ahead_of_its_page_lends_its_row_to_no_later_object_of_its_slot() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    const LATER: std::ops::Range<u8> = 2..40;
    const SOON: u64 = 100 * 1_000_000_000;
    for (way, kept) in
        (["invalidated", "replaced", "expired"].into_iter()).flat_map(|way| [(way, 64), (way, 0)])
    {
        let case = format!("{way}, {kept} places");
        let (storage, arena) = (answering(kept), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let ends = if way == "expired" { SOON } else { DEADLINE };
        let first = answered_as(&storage, &mut dev, 1, &body(1), ends).unwrap();
        match way {
            "invalidated" => assert!(invalidate(&storage, 1)),
            "replaced" => assert!(answered_as(&storage, &mut dev, 1, &body(99), DEADLINE).is_ok()),
            _ => {
                storage.platform.ticks(&[Some(2 * SOON)]);
                ask_sweep(&storage);
                let swept = storage.expire_step(&mut WorkBudget::new(1 << 20)).unwrap();
                let held = (swept.commit.is_none(), swept.held);
                assert_eq!(held, (true, 1), "{case}: the page's right holds it");
            }
        }
        let stands = (way == "replaced").then_some(());
        assert_eq!(found(&storage, 1).map(drop), stands, "{case}");
        serve(&storage);
        assert!(storage.identity_is_current(first), "{case}: the slot waits");
        end_pages(&mut dev);
        if way == "expired" {
            ask_sweep(&storage);
            let swept = storage.expire_step(&mut WorkBudget::new(1 << 20)).unwrap();
            assert!(
                matches!(swept.commit, Some(Commit::Evicted { .. })),
                "{case}"
            );
            assert!(
                settle(&storage, &mut dev),
                "{case}: premise: the REMOVE is durable"
            );
        }
        serve(&storage);
        assert!(
            !storage.identity_is_current(first),
            "{case}: the slot is free"
        );
        dev.volume.page_waits(true);
        let there = LATER.into_iter().find(|&n| {
            for shard in [0, 1] {
                let budget = &mut WorkBudget::new(1 << 20);
                storage.service_fills(ShardIndex(shard), 8, budget).unwrap();
            }
            let id = answered(&storage, &mut dev, n).unwrap();
            let there = id.slot_index() == first.slot_index();
            if !there {
                end_pages(&mut dev);
                dev.volume.page_waits(true);
            }
            there
        });
        let n = there.unwrap_or_else(|| panic!("{case}: premise: a later object there"));
        assert!(
            dev.volume.pages_stand(),
            "{case}: premise: its row is not down"
        );
        let mut reader = storage.register().unwrap();
        let lease = lookup(&mut reader, &key(n), 4).unwrap();
        let read = read_back(&mut dev.volume, &dev.control, &lease);
        assert_eq!(read.status, ReadStatus::Complete, "{case}");
        assert!(read.bytes == body(n), "{case}");
    }
}

#[test]
fn an_answered_object_that_leaves_ahead_of_its_page_gets_no_insert_and_keeps_its_slot() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let (whole, before) = (free(&storage), records(&storage));
    let id = answered(&storage, &mut dev, 1).unwrap();
    assert!(invalidate(&storage, 1));
    serve(&storage);
    assert_eq!(
        (records(&storage), found(&storage, 1)),
        (before + 1, None),
        "its REMOVE"
    );
    assert!(
        storage.identity_is_current(id),
        "the slot waits for the page"
    );
    end_pages(&mut dev);
    assert_eq!(
        records(&storage),
        before + 1,
        "the dropped INSERT stays out"
    );
    assert!(settle(&storage, &mut dev), "premise: the REMOVE is durable");
    serve(&storage);
    assert_eq!(
        (storage.identity_is_current(id), free(&storage)),
        (false, whole)
    );
}

/// The ways by which an object leaves the index under a record of its own, each with that record's cause. A fill
/// that takes the key names `Evict`, whether its own row waits for a page or it has none.
const LEAVES: [(&str, Cause); 5] = [
    ("invalidated", Cause::Invalidate),
    ("evicted", Cause::Evict),
    ("expired", Cause::Expire),
    ("replaced", Cause::Evict),
    ("replaced by a fill with no row", Cause::Evict),
];

/// The cache version of an object whose removal a case compares whole, so a record that leaves the version out differs.
const VERSION: u64 = 7;

/// The length that a fill of [`no_row`] asks for and has to receive.
const WHOLE_LEN: usize = 3_000;

/// The body of a fill of `key(n)` whose record fits its own unit and takes no row of a page. Its bytes are not those of
/// [`body`].
fn no_row(n: u8) -> Vec<u8> {
    bytes(3_000, u64::from(n))
}

/// A fill of `key(n)` with nothing left but its publication: for "replaced" one whose row waits for its page, else the
/// fill of [`no_row`].
fn filled<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    way: &str,
) -> Fill<'s, 'a> {
    if way == "replaced" {
        dev.control.clear_capture();
        let fill = sent(storage, dev, n);
        let first = writes(&dev.control)[0].0;
        end(dev, first);
        return fill;
    }
    let body = no_row(n);
    let mut fill = reserve(storage, &key(n), 0, WHOLE_LEN).unwrap();
    let taken = fill.receive(&mut dev.volume, &body, &mut ample_io());
    assert_eq!(taken, Ok(WHOLE_LEN));
    dev.volume.flush_writes();
    drive(&mut dev.volume, &dev.control);
    fill
}

/// The fill that took the key, where one did. An error says whether the log refused the record, and how the log was
/// short where a fill reads it.
type Left = Result<Option<AllocationId>, (bool, Option<SuffixShort>)>;

/// Publishes `fill`, which takes the key of an object in the index.
fn replaces<'s, 'a>(dev: &mut Device<'s, 'a>, fill: Fill<'s, 'a>) -> Left {
    let id = fill.id();
    match publish(dev, fill) {
        Ok(()) => Ok(Some(id)),
        Err(FillPublishError::History(short)) => Err((true, Some(short))),
        Err(_) => Err((false, None)),
    }
}

/// Takes the object `id` of `key(n)` out of the index in `way`.
fn leaves<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    (n, id): (u8, AllocationId),
    way: &str,
) -> Left {
    let budget = &mut WorkBudget::new(1 << 20);
    match way {
        "invalidated" => (storage.invalidate(&key(n), 4, budget))
            .map(|done| {
                assert_eq!(done.removed.map(|gone| gone.0), Some(id));
                None
            })
            .map_err(|refused| (refused == InvalidateError::History, None)),
        "evicted" | "expired" => {
            let print = storage.fingerprint_of(&key(n)).unwrap().2;
            let step = (way == "evicted", None, None, 0);
            (storage.remove_exact(print, id, step, 1, budget))
                .map(|left| {
                    left.record();
                    None
                })
                .map_err(|refused| (refused == RemoveError::History, None))
        }
        _ => {
            let fill = filled(storage, dev, n, way);
            replaces(dev, fill)
        }
    }
}

/// The records of the durable blocks of the tenure's journal, in their order. Each block is a copy that the product's
/// decoder opens in the form of the calling thread's device.
fn durable_records(dev: &Device<'_, '_>) -> Vec<Record> {
    let session = dev.volume.session();
    let durable = dev.volume.journal_words.prefix.load(Ordering::Acquire);
    assert!(
        durable <= LSN_LIMIT + 1,
        "the durable prefix {durable} runs past the last LSN"
    );
    let media = dev.control.shared_media();
    let (crc, write) = (Crc32c::detect(), block_write());
    let (mut assembler, mut records, mut whole) = (Assembler::default(), Vec::new(), true);
    for lsn in 0..durable {
        let at = block_unit(lsn) as usize * UNIT;
        let mut unit = media.borrow()[at..at + UNIT].to_vec();
        let block = Block {
            shard: shard(),
            session,
            lsn,
        };
        let parts = delta::open(crc, write, block, session, &mut unit, Vec::new());
        let parts = parts.unwrap_or_else(|hole| panic!("block {lsn}: {hole:?}"));
        whole = (parts.last()).is_some_and(|(head, _)| head.index + 1 == head.count);
        assembler.admit(&parts).expect("the block goes on");
        for part in parts {
            records.extend(fed(&mut assembler, part).expect("the part decodes"));
        }
    }
    assert!(whole, "the durable blocks end inside a record");
    records
}

/// What the durable blocks of the tenure's journal hold of `id`, in their order: `None` for its INSERT and the cause
/// for its removal.
fn journaled(dev: &Device<'_, '_>, id: AllocationId) -> Vec<Option<Cause>> {
    let session = dev.volume.session();
    let is = |name: (u64, u64)| name == (id.record_tag(), session);
    let gone = |name, cause| is(name).then_some(Some(cause));
    let came = |new: &CaptureEntry| is((new.allocation, new.session)).then_some(None);
    let records = durable_records(dev);
    let halves = records.iter().flat_map(|record| match record {
        Record::Insert(new) => [None, came(new)],
        Record::Remove { identity, cause } => {
            [gone((identity.allocation, identity.session), *cause), None]
        }
        Record::Replace { old, cause, new } => {
            [gone((old.allocation, old.session), *cause), came(new)]
        }
        Record::Short { old, cause, new } => {
            let name = (old.allocation, old.session.unwrap_or(session));
            [gone(name, *cause), new.as_ref().and_then(came)]
        }
        Record::Move(_) => [None, None],
    });
    halves.flatten().collect()
}

/// Each removal that the durable blocks of the tenure's journal hold, in their order: the name that it removes, with the
/// key and the version where the record states them, its cause, and the identity that the same record installs.
fn removals(dev: &Device<'_, '_>) -> Vec<(Removed, Cause, Option<RecordIdentity>)> {
    let session = dev.volume.session();
    let removal = |record| match record {
        Record::Insert(_) | Record::Move(_) => None,
        Record::Remove { identity, cause } => Some((identity.into(), cause, None)),
        Record::Replace { old, cause, new } => Some((old.into(), cause, Some(identity_of(&new)))),
        Record::Short { old, cause, new } => {
            Some((old.removed(session), cause, new.as_ref().map(identity_of)))
        }
    };
    durable_records(dev)
        .into_iter()
        .filter_map(removal)
        .collect()
}

/// The name by which a record of the tenure removes the object `id` of `key(1)` at [`VERSION`]: the allocation and the
/// session, and in the long form the key and the version beside them.
fn gone_by(dev: &Device<'_, '_>, id: AllocationId, short: bool) -> Removed {
    Removed {
        name: (id.record_tag(), dev.volume.session()),
        rest: (!short).then_some((key(1), VERSION)),
    }
}

/// [`answered`] for `key(1)` at [`VERSION`].
fn answered_versioned<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
) -> AllocationId {
    dev.control.clear_capture();
    let fill = sent_at(storage, dev, (&key(1), VERSION), &body(1));
    let id = fill.id();
    let first = writes(&dev.control)[0].0;
    end(dev, first);
    assert_eq!(publish(dev, fill), Ok(()), "answered ahead of its page");
    id
}

#[test]
fn a_removal_of_an_object_whose_insert_waits_is_recorded_and_its_insert_never_is() {
    a_waiting_object_s_removal_is_recorded(false);
}

#[test]
fn a_short_removal_in_a_sealed_block_of_an_object_whose_insert_waits_is_recorded_and_its_insert_never_is()
 {
    let _form = OneBlock::hold(BlockWrite::Sealed);
    a_waiting_object_s_removal_is_recorded(true);
}

fn a_waiting_object_s_removal_is_recorded(short: bool) {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let seen = LEAVES.map(|(way, cause)| {
        let (storage, arena) = (answering_in(64, short), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let before = records(&storage);
        let id = answered_versioned(&storage, &mut dev);
        assert_eq!(
            (
                records(&storage),
                storage.pool().tail_places().pends(id.slot_index())
            ),
            (before, true),
            "{way}: premise: its INSERT waits"
        );
        let left = leaves(&storage, &mut dev, (1, id), way);
        assert_eq!(left.map(drop), Ok(()), "{way}");
        let appended = records(&storage) - before;
        assert!(settle(&storage, &mut dev), "{way}: premise: it is durable");
        let ahead = journaled(&dev, id);
        // A fill with no row joins the index in the record that removes the object.
        let whole = way == "replaced by a fill with no row";
        let joins = left.unwrap().filter(|_| whole).map(|next| RecordIdentity {
            key: key(1),
            allocation: next.record_tag(),
            session: dev.volume.session(),
            version: 0,
        });
        assert_eq!(
            joins.is_some(),
            whole,
            "{way}: premise: the fill's identity"
        );
        assert_eq!(
            removals(&dev),
            [(gone_by(&dev, id, short), cause, joins)],
            "{way}: one record, by its whole name"
        );
        end_pages(&mut dev);
        assert!(settle(&storage, &mut dev), "{way}: premise: all is durable");
        assert_eq!(judged(&storage), Ok(()), "{way}");
        (way, appended, ahead, journaled(&dev, id))
    });
    let expected = LEAVES.map(|(way, cause)| (way, 1, vec![Some(cause)], vec![Some(cause)]));
    assert_eq!(
        seen, expected,
        "(way, records of the step, the journal on the object ahead of its page's end, and behind it)"
    );
}

#[test]
fn a_removal_that_the_log_refuses_leaves_the_waiting_object_a_hit_and_its_insert_to_come() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for (way, _) in LEAVES {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, 1);
        answered(&storage, &mut dev, 2).unwrap();
        end_pages(&mut dev);
        assert!(settle(&storage, &mut dev), "{way}: premise: the one block");
        dev.volume.page_waits(true);
        let id = answered(&storage, &mut dev, 1).unwrap();
        let pends = || storage.pool().tail_places().pends(id.slot_index());
        let state = || (records(&storage), found(&storage, 1), pends());
        let before = state();
        assert_eq!(before, (1, Some(id), true), "{way}: premise: it waits");
        let left = leaves(&storage, &mut dev, (1, id), way);
        let history = left.map(drop).map_err(|refused| refused.0);
        assert_eq!(history, Err(true), "{way}: the log's refusal");
        let short = way.starts_with("replaced").then_some(SuffixShort::Room);
        assert_eq!(left.err().unwrap().1, short, "{way}: an open, full log");
        assert_eq!(state(), before, "{way}: nothing moved");
        storage.with_suffix(|log| log.extend(8)).unwrap();
        end_pages(&mut dev);
        assert!(settle(&storage, &mut dev), "{way}: premise: all is durable");
        assert_eq!(journaled(&dev, id), [None], "{way}: its INSERT alone");
        assert_eq!(found(&storage, 1), Some(id), "{way}");
        assert!(is_member(&storage, id), "{way}");
        assert_eq!(judged(&storage), Ok(()), "{way}");
    }
}

/// The log opens ahead of the page's end, so its journal shows what each removal left of the INSERT that waited: behind
/// a refusal it comes, and behind a removal with no record it never does.
#[test]
fn a_log_that_never_opened_refuses_a_waiting_object_s_removal_where_it_is_required_and_takes_no_record_elsewhere()
 {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for ((way, _), required) in LEAVES
        .into_iter()
        .flat_map(|way| [(way, false), (way, true)])
    {
        let case = format!("{way}, required: {required}");
        let (storage, arena) = (answering(64), buffers());
        let mut dev = cold(&storage, &arena);
        let id = answered(&storage, &mut dev, 1).unwrap();
        if required {
            storage.require_suffix().unwrap();
        }
        let pends = || storage.pool().tail_places().pends(id.slot_index());
        assert!(pends(), "{case}: premise: its INSERT waits");
        let left = leaves(&storage, &mut dev, (1, id), way);
        let history = left.map(drop).map_err(|refused| refused.0);
        assert_eq!(history, if required { Err(true) } else { Ok(()) }, "{case}");
        let names = required && way.starts_with("replaced");
        let short = left.err().and_then(|refused| refused.1);
        assert_eq!(short, names.then_some(SuffixShort::Unopened), "{case}");
        assert_eq!(pends(), required, "{case}: its INSERT waits on");
        assert_eq!(found(&storage, 1) == Some(id), required, "{case}: a hit");
        // A fill names the object that took the key. Its row's page is still to come, or it has no row and is a member
        // at once, under a log that takes no record of it.
        let next = left.ok().flatten();
        let holds = if required {
            Ok(id)
        } else {
            next.ok_or(LookupError::Missing)
        };
        assert_eq!(looked(&storage, 1), holds, "{case}: the key's object");
        let waits = way == "replaced";
        if let Some(next) = next {
            let pends = storage.pool().tail_places().pends(next.slot_index());
            let joined = (pends, is_member(&storage, next));
            assert_eq!(joined, (waits, !waits), "{case}: (waits, a member)");
        }
        assert_eq!(records(&storage), 0, "{case}");
        assert!(open(&storage), "{case}: premise: the log opens");
        end_pages(&mut dev);
        assert!(
            settle(&storage, &mut dev),
            "{case}: premise: all is durable"
        );
        let insert = if required { vec![None] } else { vec![] };
        assert_eq!(journaled(&dev, id), insert, "{case}: the log that opened");
        if let Some(next) = next {
            let insert = if waits { vec![None] } else { vec![] };
            assert_eq!(journaled(&dev, next), insert, "{case}: the new object");
            assert!(is_member(&storage, next), "{case}: the new object");
            assert_eq!(looked(&storage, 1), Ok(next), "{case}: behind its page");
        }
    }
}

/// Runs the removal step of an eviction, or of an expiry where `evicts` is false, over the object `id`, which no walk
/// selects while its page is still to come. Returns the number of fills in flight that the step read beside its victim,
/// and what its commit did.
fn stepped(
    storage: &Storage<TestPlatform>,
    id: AllocationId,
    evicts: bool,
) -> (usize, Option<Commit>) {
    let live = storage.live_pool().unwrap();
    let sample = storage.platform.now_ticks();
    let step = (evicts, sample.filter(|_| !evicts));
    let (mut granted, budget) = (0, &mut WorkBudget::new(1 << 20));
    let framed = storage.framed_step(live, step, budget, |tables, _| {
        granted = tables.state.ledger.filling;
        Some(Victim::read(live, id.slot_index(), id.incarnation()))
    });
    (granted, framed.unwrap().commit)
}

/// The step that removes a victim hands the commit the identity that it read and the number of the fills in flight. No
/// walk selects an object whose page is still to come, so the case names the victim.
#[test]
fn a_removal_step_over_an_object_whose_insert_waits_records_the_identity_that_the_step_read() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for (way, refuse_replacing, cause) in [
        ("evicted", true, Cause::Evict),
        ("expired", false, Cause::Expire),
    ] {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let before = records(&storage);
        let id = answered_versioned(&storage, &mut dev);
        let filling = reserve(&storage, &key(3), 0, BODY).expect("a fill in flight");
        let (granted, left) = stepped(&storage, id, refuse_replacing);
        assert_eq!(granted, 1, "{way}: premise: the grant is real");
        assert!(
            matches!(left, Some(Commit::Evicted { victim, .. }) if victim == id),
            "{way}: {left:?}"
        );
        assert_eq!(records(&storage), before + 1, "{way}: its REMOVE");
        drop(filling);
        end_pages(&mut dev);
        assert!(settle(&storage, &mut dev), "{way}: premise: all is durable");
        assert_eq!(
            removals(&dev),
            [(gone_by(&dev, id, false), cause, None)],
            "{way}: its whole identity"
        );
        assert_eq!(journaled(&dev, id), [Some(cause)], "{way}: no INSERT");
        assert_eq!(judged(&storage), Ok(()), "{way}");
    }
}

/// A fill in flight may still ask the log for its widest record. A removal that fits the log alone and not beside that
/// record is refused, also where the object's own INSERT waits. The log here ends one block behind what the fill may ask.
#[test]
fn a_removal_step_over_an_object_whose_insert_waits_leaves_the_room_that_a_fill_in_flight_may_ask()
{
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for (way, evicts, cause) in [
        ("evicted", true, Cause::Evict),
        ("expired", false, Cause::Expire),
    ] {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, widest_span() + 1);
        let id = answered_versioned(&storage, &mut dev);
        let pends = || storage.pool().tail_places().pends(id.slot_index());
        let state = || (records(&storage), looked(&storage, 1), pends());
        let before = state();
        assert_eq!(before, (0, Ok(id), true), "{way}: premise: it waits");
        let filling = reserve(&storage, &key(3), 0, BODY).expect("a fill in flight");
        let refused = (1, Some(Commit::History));
        assert_eq!(stepped(&storage, id, evicts), refused, "{way}: one grant");
        assert_eq!(state(), before, "{way}: nothing moved");
        drop(filling);
        serve(&storage);
        let (granted, left) = stepped(&storage, id, evicts);
        assert_eq!(granted, 0, "{way}: premise: the grant is gone");
        assert!(
            matches!(left, Some(Commit::Evicted { victim, .. }) if victim == id),
            "{way}: {left:?}"
        );
        let gone = (1, Err(LookupError::Missing), false);
        assert_eq!(state(), gone, "{way}: the log has the room");
        end_pages(&mut dev);
        assert!(settle(&storage, &mut dev), "{way}: premise: all is durable");
        assert_eq!(
            removals(&dev),
            [(gone_by(&dev, id, false), cause, None)],
            "{way}: its whole identity"
        );
        assert_eq!(judged(&storage), Ok(()), "{way}");
    }
}

/// Fills the log's open block with removals of an object that the tenure never held, so the next record lies across two
/// blocks: each takes 57 bytes behind a part's header of 16, and 54 of them leave 28 of a block's 3,970.
fn crowd(storage: &Storage<TestPlatform>) {
    let old = RecordIdentity {
        key: key(9),
        allocation: 1,
        session: 1,
        version: 0,
    };
    let change = Change {
        removed: Some((&old, Cause::Evict)),
        inserted: None,
        place: None,
    };
    let now = storage.platform.now_ticks().unwrap();
    for _ in 0..54 {
        let recorded = storage.with_suffix(|log| {
            let frame = log.frame(change)?;
            log.record(now, change, frame)
        });
        assert!(recorded.unwrap().is_ok(), "premise: the log has room");
    }
}

/// A block that is durable and not certified past can still fall to a start, so the slot waits for both behind the last
/// right that names it. The removal's record lies across two blocks, behind a block that is durable and certified past
/// from the start, and the slot waits for the later of the two.
#[test]
fn the_slot_of_a_waiting_object_that_left_waits_for_its_page_its_reader_and_the_certified_block_of_its_removal()
 {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for (way, _) in LEAVES {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = cold(&storage, &arena);
        assert!(open(&storage), "{way}: premise: the log opens");
        answered(&storage, &mut dev, 2).unwrap();
        end_pages(&mut dev);
        assert!(settle(&storage, &mut dev), "{way}: premise: a block ahead");
        let first = head(&storage);
        assert!(first > 0, "{way}: premise: a block ahead");
        dev.volume.certify_to(first);
        dev.volume.page_waits(true);
        let id = answered(&storage, &mut dev, 1).unwrap();
        let mut reader = storage.register().unwrap();
        let lease = lookup(&mut reader, &key(1), 4).expect("a hit finds it");
        let fill = (way.starts_with("replaced")).then(|| filled(&storage, &mut dev, 1, way));
        crowd(&storage);
        assert_eq!(head(&storage), first, "{way}: premise: one open block");
        let left = match fill {
            Some(fill) => replaces(&mut dev, fill),
            None => leaves(&storage, &mut dev, (1, id), way),
        };
        assert_eq!(left.map(drop), Ok(()), "{way}");
        let lsn = head(&storage);
        assert_eq!(
            lsn,
            first + 1,
            "{way}: premise: its record crosses a border"
        );
        dev.control.clear_capture();
        poll(&mut dev);
        let command = |dev: &Device<'_, '_>, lsn: u64| {
            let (block, sent) = (block_unit(lsn) as usize * UNIT, writes(&dev.control));
            let journal = sent.iter().find(|write| write.1 == block);
            let journal = journal.expect("premise: the record's block is at the device");
            assert_eq!(journal.2, 1, "{way}: premise: a command for each block");
            journal.0
        };
        let ahead = command(&dev, first);
        dev.control.hold(ahead);
        assert_eq!(refs(&storage, id), 3, "{way}: its page and its reader");
        dev.volume.page_waits(false);
        for _ in 0..4 {
            dev.control.tick(64);
            poll(&mut dev);
        }
        assert_eq!(refs(&storage, id), 2, "{way}: its page ended");
        drop(lease);
        assert_eq!(refs(&storage, id), 1, "{way}: the anchor alone");
        let served = |dev: &Device<'_, '_>| {
            serve(&storage);
            let durable = dev.volume.journal_words.prefix.load(Ordering::Acquire) > lsn;
            let past = dev.volume.certified_to() > lsn;
            (durable, past, storage.identity_is_current(id))
        };
        let withheld = served(&dev);
        dev.control.release(ahead);
        end(&mut dev, ahead);
        poll(&mut dev);
        let journal = command(&dev, lsn);
        dev.control.hold(journal);
        let prefix = dev.volume.journal_words.prefix.load(Ordering::Acquire);
        assert_eq!(prefix, lsn, "{way}: premise: its first block is durable");
        dev.volume.certify_to(lsn);
        let halfway = served(&dev);
        dev.control.release(journal);
        assert!(settle(&storage, &mut dev), "{way}: premise: it is durable");
        let uncertified = served(&dev);
        dev.volume.certify_to(lsn + 1);
        assert_eq!(
            [withheld, halfway, uncertified, served(&dev)],
            [
                (false, false, true),
                (false, false, true),
                (true, false, true),
                (true, true, false)
            ],
            "{way}: (durable, certified past, the slot is held) at each service"
        );
    }
}

/// Key 2 waits and leaves, key 3 was recorded ahead of it on a page of its own and key 4 waits beside key 2 on one
/// page. A cut takes key 4 with its row in both histories. The writer's durable prefix holds the INSERT of key 3, and
/// behind the durable REMOVE that record as well. What the start installs from it, the start's own hits show.
#[test]
fn a_start_ahead_of_or_behind_the_durable_removal_of_a_waiting_object_misses_it_and_reads_its_neighbors()
 {
    a_start_beside_a_waiting_object_s_removal(false);
}

#[test]
fn a_start_ahead_of_or_behind_the_durable_short_removal_of_a_waiting_object_in_sealed_blocks_misses_it_and_reads_its_neighbors()
 {
    let _form = OneBlock::hold(BlockWrite::Sealed);
    a_start_beside_a_waiting_object_s_removal(true);
}

fn a_start_beside_a_waiting_object_s_removal(short: bool) {
    for ((way, cause), durable) in LEAVES
        .into_iter()
        .flat_map(|way| [(way, false), (way, true)])
    {
        let case = format!("{way}, the REMOVE durable: {durable}");
        let a = first_tenure();
        let (suffix, read, next) = {
            let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
            let (storage, arena) = (answering_in(64, short), buffers());
            let mut dev = second(&storage, &arena, &a);
            let beside = answered(&storage, &mut dev, 3).unwrap();
            end_pages(&mut dev);
            assert!(settle(&storage, &mut dev), "{case}: premise");
            dev.volume.page_waits(true);
            let id = answered(&storage, &mut dev, 2).unwrap();
            answered(&storage, &mut dev, 4).unwrap();
            let left = leaves(&storage, &mut dev, (2, id), way);
            assert_eq!(left.map(drop), Ok(()), "{case}");
            if durable {
                assert!(settle(&storage, &mut dev), "{case}: premise");
            }
            let suffix = recorded(&storage);
            dev.control.cut(0);
            let read = [beside, id].map(|id| journaled(&dev, id));
            (suffix, read, left.unwrap())
        };
        let removal = if durable { vec![Some(cause)] } else { vec![] };
        assert_eq!(
            read,
            [vec![None], removal],
            "{case}: decoded from the writer's durable prefix"
        );
        // The fill with no row is recorded in the removal's own record, so a start behind it finds key 2 again.
        let again = durable && way == "replaced by a fill with no row";
        let keys: &[u8] = if again { &[3, 4] } else { &[3, 4, 2] };
        let found = third(&a, suffix, (true, keys), &case);
        assert_eq!(
            found,
            [true, false, false][..keys.len()],
            "{case}: {keys:?}"
        );
        if again {
            let next = next.expect("premise: the fill that took the key");
            reads_its_own(&a, suffix, (2, next, None), &no_row(2), &case);
        }
    }
}

/// The page of the later fill ends ahead of its publication, while the page of the object that waits is still at the
/// device. So one record installs the new object with its place and names the old one. The start takes the place from
/// that record alone.
#[test]
fn a_fill_whose_page_ended_replaces_a_waiting_object_in_one_record_and_a_start_reads_the_fill() {
    let a = first_tenure();
    let (suffix, next, page) = {
        let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
        let (storage, arena) = (answering(64), buffers());
        let mut dev = second(&storage, &arena, &a);
        let before = records(&storage);
        let sends_page = |dev: &mut Device<'_, '_>| {
            dev.control.clear_capture();
            dev.volume.page_waits(false);
            dev.volume.flush_writes();
            dev.volume.page_waits(true);
            writes(&dev.control)[0].0
        };
        let id = answered(&storage, &mut dev, 2).unwrap();
        let held = sends_page(&mut dev);
        dev.control.hold(held);
        dev.control.clear_capture();
        let fill = sent_as(&storage, &mut dev, &key(2), &body(99));
        let first = writes(&dev.control)[0].0;
        end(&mut dev, first);
        let (next, page) = (fill.id(), place(&storage, &fill));
        let own = sends_page(&mut dev);
        end(&mut dev, own);
        let places = storage.pool().tail_places();
        let (old, new) = (id.slot_index(), next.slot_index());
        assert_ne!(places.get(old), Some(page), "premise: two pages");
        assert_eq!(
            (places.pends(old), places.is_answering(new)),
            (true, false),
            "premise: the first waits, and the page of the second ended"
        );
        assert_eq!(replaces(&mut dev, fill), Ok(Some(next)));
        assert_eq!(records(&storage), before + 1, "one record");
        assert!(is_member(&storage, next), "it waits for nothing");
        dev.control.release(held);
        end(&mut dev, held);
        poll(&mut dev);
        assert!(settle(&storage, &mut dev), "premise: all is durable");
        let session = dev.volume.session();
        let named = |id: AllocationId| RecordIdentity {
            key: key(2),
            allocation: id.record_tag(),
            session,
            version: 0,
        };
        assert_eq!(
            removals(&dev),
            [(named(id).into(), Cause::Evict, Some(named(next)))],
            "one REPLACE, with the old identity in it"
        );
        assert_eq!(journaled(&dev, id), [Some(Cause::Evict)], "no INSERT");
        assert_eq!(judged(&storage), Ok(()));
        let suffix = recorded(&storage);
        dev.control.cut(0);
        (suffix, next, page)
    };
    let case = "a start behind the record";
    reads_its_own(&a, suffix, (2, next, Some(page)), &body(99), case);
}

/// A start over `a`'s media and `suffix` finds `key(n)` as the object `id` with its row at `row`, or with none, and
/// reads `body` from it.
fn reads_its_own(
    a: &TenureA,
    suffix: Suffix,
    (n, id, row): (u8, AllocationId, Option<TailPlace>),
    body: &[u8],
    case: &str,
) {
    let (storage, arena) = (sharing(0), buffers());
    let named = ShardRecord {
        checkpoint: Some(a.named),
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        ..record()
    };
    let source = (&named, layout(), session_at(3, 6));
    let mut dev = warm_device(&storage, &arena, &a.media, source, None, None).expect("warm");
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(n), 4).expect("the record installs the fill");
    let place = storage.pool().tail_places().get(lease.id().slot_index());
    assert_eq!((lease.id(), place), (id, row), "{case}: the fill itself");
    let read = read_back(&mut dev.volume, &dev.control, &lease);
    assert_eq!(read.status, ReadStatus::Complete, "{case}");
    assert!(read.bytes == body, "{case}: its own bytes");
}

#[test]
fn a_capture_pass_during_which_an_answered_object_s_page_lands_ends_publishable() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let id = answered(&storage, &mut dev, 1).unwrap();
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    end_pages(&mut dev);
    assert!(is_member(&storage, id), "premise: it joins during the pass");
    let mut walked = 0;
    while storage
        .capture_walk(counter, 7, |_, _| walked += 1)
        .unwrap()
        > 0
    {}
    assert_eq!(walked, 0, "the cut leaves it to its journal record");
    drop(storage.capture_saved(counter).unwrap());
    let tenure = (shard(), dev.volume.session());
    let cut = storage.cut_intact(tenure, counter);
    assert_eq!(
        cut.map(|cut| cut.counter()),
        Ok(counter),
        "a Publish takes it"
    );
}

#[test]
fn a_page_lands_for_its_answered_object_where_each_other_upload_of_it_was_refused() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (sharing(4 * UNIT as u32), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    dev.control.clear_capture();
    let first = sent(&storage, &mut dev, 1);
    let (id, page) = (first.id(), place(&storage, &first));
    dev.volume.flush_writes();
    let own = writes(&dev.control)[0].0;
    end(&mut dev, own);
    assert_eq!(publish(&mut dev, first), Ok(()), "ahead of its page");
    let other = sent(&storage, &mut dev, 2);
    assert_eq!(place(&storage, &other), page, "premise: one page");
    dev.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    dev.volume.flush_writes();
    assert_eq!(writes(&dev.control).len(), 1, "premise: a refused write");
    assert!(publish(&mut dev, other).is_err());
    end_pages(&mut dev);
    assert_eq!(found(&storage, 1), Some(id));
    assert!(is_member(&storage, id), "its INSERT follows the page");
    let named = (1, id, dev.volume.session());
    assert_eq!(
        stored(&storage, &dev.control, named),
        built(&storage, named, &body(1))
    );
}

#[test]
fn a_replaced_version_is_removed_in_the_step_of_the_answer_where_it_is_recorded() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let whole = free(&storage);
    let first = answered(&storage, &mut dev, 1).unwrap();
    for _ in 0..3 {
        dev.volume.tails_at(1_000);
        dev.volume.flush_writes();
        drive(&mut dev.volume, &dev.control);
    }
    dev.volume.tails_at(1_000);
    dev.volume.flush_writes();
    drive(&mut dev.volume, &dev.control);
    assert!(is_member(&storage, first), "premise: the first is recorded");
    let before = records(&storage);
    let second = answered(&storage, &mut dev, 1).unwrap();
    assert_eq!(records(&storage), before + 1, "the REMOVE of the first");
    let third = answered(&storage, &mut dev, 1).unwrap();
    assert_eq!(
        records(&storage),
        before + 2,
        "the REMOVE of the pending second"
    );
    end_pages(&mut dev);
    assert_eq!(
        records(&storage),
        before + 3,
        "the INSERT of the third alone"
    );
    let members = [first, second, third].map(|id| is_member(&storage, id));
    assert_eq!(
        (members, found(&storage, 1)),
        ([false, false, true], Some(third))
    );
    emptied(&storage, &mut dev, &[1]);
    assert_eq!(free(&storage), whole);
}

/// A paged fill that replaces a recorded version appends the REMOVE, takes the incumbent out of the membership and leaves its own row pending, where a whole fill joins the membership. A panic between its index store and its commit leaves that change part way as well, so no capture starts behind it and the log is closed, in a plain call and in a fill published by a destructor of an unwinding thread.
#[test]
fn a_panic_in_a_paged_fill_s_recorded_replacement_poisons_captures_even_during_unwinding() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for unwinding in [false, true] {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let first = answered(&storage, &mut dev, 1).unwrap();
        end_pages(&mut dev);
        assert!(is_member(&storage, first), "premise: the first is recorded");
        dev.volume.page_waits(true);
        dev.control.clear_capture();
        let fill = sent(&storage, &mut dev, 1);
        let (slot, own) = (fill.id().slot_index(), writes(&dev.control)[0].0);
        end(&mut dev, own);
        let (pool, before) = (storage.pool(), records(&storage));
        assert!(pool.capture_lock().is_ok(), "premise: a usable capture");
        CUT.set(Some(Cut::MidStores));
        let volume = &mut dev.volume;
        let publication = move || drop(fill.publish(volume, DEADLINE, TRIES, &mut budget()));
        let ended = from_a_destructor(unwinding, Box::new(publication));
        assert_eq!(
            (
                panicked("the fill", ended).as_str(),
                pool.tail_places().pends(slot),
                pool.steps()[first.slot_index()].load(Ordering::Relaxed) != 0
            ),
            ("publication cut at MidStores", true, false),
            "premise: the panic stands behind a paged fill's change"
        );
        let started = storage.start_capture(1024, true, 1024);
        let left = pool.capture_membership_lock().unwrap();
        assert_eq!(
            (started, left.suffix.is_open(), left.suffix.next_seq()),
            (Err(CaptureError::Poisoned), false, before + 1),
            "(start, open log, next record's number), unwinding={unwinding}"
        );
    }
}

/// A paged fill of a vacant key records nothing at its publication and takes no member out: it leaves its own row pending for its page. A panic between its index store and its commit leaves that change part way all the same, so no capture starts behind it and the open log is closed with its next record's number as it stood, in a plain call and in a fill published by a destructor of an unwinding thread. Behind the panic the case takes no guard of the capture ahead of its read of the log, so the log reads closed only where the panic's unwind closed it.
#[test]
fn a_panic_in_a_paged_fill_of_a_vacant_key_poisons_captures_even_during_unwinding() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let mut ends = Vec::new();
    for unwinding in [false, true] {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        dev.control.clear_capture();
        let fill = sent(&storage, &mut dev, 1);
        let (slot, own) = (fill.id().slot_index(), writes(&dev.control)[0].0);
        end(&mut dev, own);
        let (pool, before) = (storage.pool(), records(&storage));
        let open = storage.with_suffix(|log| log.is_open());
        assert_eq!(open, Ok(true), "premise: an open log of a usable capture");
        CUT.set(Some(Cut::MidStores));
        let volume = &mut dev.volume;
        let publication = move || drop(fill.publish(volume, DEADLINE, TRIES, &mut budget()));
        let ended = from_a_destructor(unwinding, Box::new(publication));
        assert_eq!(
            (
                panicked("the fill", ended).as_str(),
                pool.tail_places().pends(slot)
            ),
            ("publication cut at MidStores", true),
            "premise: the panic stands behind a paged fill's change"
        );
        let started = storage.start_capture(1024, true, 1024);
        let left = pool.capture_membership_lock().unwrap();
        let appended = left.suffix.next_seq() - before;
        ends.push((unwinding, started, left.suffix.is_open(), appended));
    }
    let poisoned = |unwinding: bool| (unwinding, Err(CaptureError::Poisoned), false, 0);
    assert_eq!(
        ends,
        [poisoned(false), poisoned(true)],
        "(unwinding, start, open log, records appended) behind each panic"
    );
}

#[test]
fn a_failed_page_takes_its_answered_objects_out_of_the_index() {
    failed_page(64);
    failed_page(0);
}

fn failed_page(kept: usize) {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(kept), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let before = records(&storage);
    let ids = [1, 2].map(|n| answered(&storage, &mut dev, n).unwrap());
    let page = storage
        .pool()
        .tail_places()
        .get(ids[0].slot_index())
        .unwrap();
    dev.control.clear_capture();
    let ended = |dev: &Device<'_, '_>| {
        let report = dev.volume.report();
        (report.writes_done, report.writes_failed)
    };
    let (done, failed) = ended(&dev);
    dev.volume.page_waits(false);
    dev.volume.flush_writes();
    fault(
        &dev,
        page_byte(&storage, page),
        Fault::Status(DeviceStatus::Kernel(-5)),
    );
    drive(&mut dev.volume, &dev.control);
    for _ in 0..3 {
        poll(&mut dev);
    }
    assert_eq!(
        ended(&dev),
        (done, failed + 1),
        "one write command, which failed"
    );
    assert_eq!([1, 2].map(|n| found(&storage, n)), [None, None]);
    assert_eq!(records(&storage), before, "neither object is recorded");
    assert!(!dev.volume.pages_stand());
}

fn wide_key(n: u16) -> [u8; 32] {
    let mut named = [0; 32];
    named[..2].copy_from_slice(&n.to_le_bytes());
    named
}

fn alone_ended<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u16,
) -> Fill<'s, 'a> {
    for shard in [0, 1] {
        let budget = &mut WorkBudget::new(1 << 20);
        storage.service_fills(ShardIndex(shard), 8, budget).unwrap();
    }
    dev.control.clear_capture();
    let fill = sent_as(storage, dev, &wide_key(n), &bytes(BODY, u64::from(n)));
    let own = first_byte(storage, &fill);
    let commands = writes(&dev.control);
    let own = commands.iter().find(|command| command.1 == own).unwrap();
    dev.control.execute(own.0);
    dev.control.post(own.0);
    fill
}

/// A page that one live object is left on costs that object the unit it takes with no shared page, and its removal
/// gives the unit back. So a volume full of such pages holds half as many objects as units, and never fewer.
#[test]
fn a_volume_of_pages_with_one_live_row_each_holds_an_object_for_every_two_units_and_its_removals_free_all()
 {
    const ROWS: u64 = 4;
    let _region = regioned(512);
    let (storage, arena) = (sharing(0), arena_with(4, 24));
    let mut dev = cold(&storage, &arena);
    dev.volume.certify_to(u64::MAX);
    let own = Suffix {
        session: dev.volume.session(),
        start: 0,
        certified: 0,
        end: 512,
    };
    let limits = SuffixLimits {
        uncertified: 512,
        ..SUFFIX_LIMITS
    };
    let open = (limits, &layout());
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true), "premise: the suffix log opens");
    let (whole, kept) = (free(&storage), 1);
    assert_eq!(storage.pool().image.reserve_units, kept, "premise");
    let (mut thin, mut keys) = (Vec::new(), 1..=u8::MAX);
    while free(&storage) >= kept + 2 {
        // A claim asks for its page's unit too, also where a page is open.
        let rows = (free(&storage) - kept).saturating_sub(2).clamp(1, ROWS) as usize;
        let named: Vec<u8> = keys.by_ref().take(rows).collect();
        let sent = |&n: &u8| sent(&storage, &mut dev, n);
        let fills: Vec<_> = named.iter().map(sent).collect();
        let page = place(&storage, &fills[0]);
        assert!(fills.iter().all(|fill| place(&storage, fill) == page));
        dev.volume.flush_writes();
        drive(&mut dev.volume, &dev.control);
        for fill in fills {
            assert_eq!(publish(&mut dev, fill), Ok(()));
        }
        emptied(&storage, &mut dev, &named[1..]);
        assert_eq!(holds(&storage, page), 1, "one object is left on the page");
        thin.push((named[0], page));
        assert_eq!(whole - free(&storage), 2 * thin.len() as u64);
    }
    assert_eq!((whole, thin.len()), (65, 32), "the volume is full");
    for (left, (n, page)) in (0..thin.len() as u64).rev().zip(thin) {
        emptied(&storage, &mut dev, &[n]);
        assert_eq!(
            (holds(&storage, page), free(&storage)),
            (0, whole - 2 * left)
        );
    }
    assert_eq!(judged(&storage), Ok(()));
}

#[test]
fn a_257th_answered_object_waits_for_its_page_and_a_lone_fill_behind_it_waits_no_longer_than_its_own()
 {
    const LISTED: u16 = 256;
    const UNITS: usize = 768;
    const SLOTS: usize = 512;
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let config = config_changed(|config| {
        config.body_cap = 5 * IO_UNIT;
        let volume = &mut config.volume;
        volume.raw_bytes = (UNITS + volume.metadata_units as usize) * IO_UNIT;
        volume.slot_count = SLOTS;
        volume.kept_tails = SLOTS;
        volume.shared_tails = true;
        volume.alloc_search_words = work_bound(UNITS as u64, SLOTS, 1);
    });
    let storage = formed(storage_over(&config, &index_over(&[324; 2], &[4; 2])));
    let arena = arena_with(4, 24);
    let (volume, control) = attach_shaped(&storage, &arena, 64, BUFFER).unwrap();
    let mut dev = Device { volume, control };
    let own = Suffix {
        session: dev.volume.session(),
        start: 0,
        certified: 0,
        end: 8,
    };
    let bound = Layout {
        entries: SLOTS as u32,
        ..layout()
    };
    let limits = SuffixLimits {
        flush_ns: u32::MAX,
        ..SUFFIX_LIMITS
    };
    let open = (limits, &bound);
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true), "premise: the suffix log opens");
    let before = records(&storage);
    let (mut pages, mut ids) = (Vec::new(), Vec::new());
    let page_of = |dev: &Device<'_, '_>, fill: &Fill<'_, '_>| {
        let at = page_byte(&storage, place(&storage, fill));
        let sent = writes(&dev.control);
        (sent.iter().find(|command| command.1 == at)).map(|command| command.0)
    };
    for n in 1..=LISTED {
        let fill = alone_ended(&storage, &mut dev, n);
        poll(&mut dev);
        pages.extend(page_of(&dev, &fill));
        assert!(fill.is_ready(&dev.volume), "fill {n} is answered");
        ids.push(fill.id());
        assert_eq!(publish(&mut dev, fill), Ok(()), "fill {n}");
    }
    assert_eq!(
        (pages.len(), records(&storage)),
        (6, before),
        "6 full pages"
    );
    assert_eq!(dev.volume.answered(), usize::from(LISTED));

    let next = alone_ended(&storage, &mut dev, LISTED + 1);
    land_with(&mut dev, 249);
    let waits = |dev: &Device<'_, '_>, fill: &Fill<'_, '_>| {
        let progress = fill.progress(&dev.volume);
        let units = (progress.completed_units, progress.len_units);
        (fill.is_ready(&dev.volume), progress.failed, units)
    };
    assert_eq!(waits(&dev, &next), (false, false, (1, 2)));
    assert_eq!(dev.volume.report().rows_waited, 1);
    assert_eq!(page_of(&dev, &next), None);
    land_with(&mut dev, 250);
    let seventh = page_of(&dev, &next).expect("250 us behind the page's first row");

    land_with(&mut dev, 1_000);
    let lone = alone_ended(&storage, &mut dev, LISTED + 2);
    assert_ne!(place(&storage, &lone), place(&storage, &next));
    land_with(&mut dev, 1_249);
    assert_eq!(waits(&dev, &lone), (false, false, (1, 2)));
    assert_eq!(page_of(&dev, &lone), None);
    land_with(&mut dev, 1_250);
    let page = page_of(&dev, &lone).expect("250 us behind the lone fill's own row");
    dev.control.execute(page);
    dev.control.post(page);
    land_with(&mut dev, 1_251);
    assert_eq!(waits(&dev, &lone), (true, false, (2, 2)));
    ids.extend([next.id(), lone.id()]);
    assert_eq!(publish(&mut dev, lone), Ok(()));
    assert_eq!(dev.volume.answered(), usize::from(LISTED));
    assert_eq!(records(&storage), before + 1, "the lone fill's INSERT");
    assert_eq!(dev.volume.report().rows_waited, 2);

    dev.control.execute(seventh);
    dev.control.post(seventh);
    land_with(&mut dev, 1_252);
    assert_eq!(waits(&dev, &next), (true, false, (2, 2)));
    assert_eq!(publish(&mut dev, next), Ok(()));
    for page in pages {
        dev.control.execute(page);
        dev.control.post(page);
    }
    land_with(&mut dev, 1_253);
    land_with(&mut dev, 1_254);
    let all = u64::from(LISTED + 2);
    assert_eq!(records(&storage), before + all, "one INSERT for each fill");
    assert!(!dev.volume.pages_stand());
    for (n, id) in (1..).zip(ids) {
        assert!(is_member(&storage, id), "fill {n}");
        assert_eq!(refs(&storage, id), 1, "fill {n}: the anchor alone");
    }
    assert_eq!(judged(&storage), Ok(()));
}

fn land_with(dev: &mut Device<'_, '_>, now: u64) {
    let mut out = Vec::with_capacity(8);
    let _ = dev.volume.poll_storage(now, &mut out);
}

/// Sends each page and polls at `now` until no page, no command and no journal block is left, and returns whether that
/// came. A host's clock goes forward alone, so a case that polled at a later time than [`poll`]'s ends by this.
fn settle_at(storage: &Storage<TestPlatform>, dev: &mut Device<'_, '_>, now: u64) -> bool {
    dev.volume.page_waits(false);
    for _ in 0..256 {
        let idle = storage.pool().capture_lock().unwrap().suffix.idle();
        let written = idle && dev.volume.metadata.delta.is_none();
        if written && !dev.volume.pages_stand() && dev.control.outstanding() == 0 {
            return true;
        }
        dev.control.tick(64);
        land_with(dev, now);
    }
    false
}

#[test]
fn each_end_of_a_page_and_of_its_tenure_gives_the_answered_object_s_slot_back() {
    let ways = [
        "failed",
        "failed behind its bytes",
        "closed",
        "closed at the device",
        "lost",
        "released",
    ];
    for (way, kept) in (ways.into_iter()).flat_map(|way| [(way, 64), (way, 0)]) {
        let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
        let (storage, arena) = (answering(kept), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let before = records(&storage);
        let id = answered(&storage, &mut dev, 1).unwrap();
        assert_eq!(refs(&storage, id), 2, "{way}: the anchor and the page");
        assert_eq!(storage.lease_report().unwrap().reserved, 0, "{way}");
        dev.control.clear_capture();
        if way != "closed" {
            dev.volume.page_waits(false);
            dev.volume.flush_writes();
            assert_eq!(writes(&dev.control).len(), 1, "{way}: the page is sent");
        }
        match way {
            "failed" | "failed behind its bytes" => {
                let page = writes(&dev.control)[0].0;
                let fault = match way {
                    "failed behind its bytes" => Fault::LandedStatus(DeviceStatus::Kernel(-5)),
                    _ => Fault::Status(DeviceStatus::Kernel(-5)),
                };
                dev.control.fault(page, fault);
                drive(&mut dev.volume, &dev.control);
                poll(&mut dev);
            }
            "lost" => dev.lose(),
            "released" => {}
            _ => {
                let _ = dev.volume.close();
                drive(&mut dev.volume, &dev.control);
                poll(&mut dev);
            }
        }
        let unrecorded = u64::from(!way.starts_with("failed"));
        assert_eq!(dev.volume.unrecorded_fills(), unrecorded, "{way}");
        if way != "lost" && way != "released" {
            assert!(!dev.volume.pages_stand(), "{way}");
            assert_eq!(refs(&storage, id), 1, "{way}: the anchor");
        }
        let (mut volume, mut released) = (Some(dev.volume), false);
        for _ in 0..8 {
            let Some(held) = volume.take() else { break };
            match held.release() {
                Ok(_) => released = true,
                Err(left) => {
                    let mut left = left.0;
                    dev.control.tick(8);
                    let _ = left.poll_storage(0, &mut Vec::with_capacity(8));
                    volume = Some(left);
                }
            }
        }
        assert!(released, "{way}: premise: the volume is released");
        assert_eq!(refs(&storage, id), 1, "{way}: behind the release");
        assert_eq!(found(&storage, 1), None, "{way}");
        assert_eq!(records(&storage), before, "{way}");
        assert_eq!(judged(&storage), Ok(()), "{way}");
    }
}

#[test]
fn an_insert_that_meets_a_busy_mutex_is_tried_again() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let before = records(&storage);
    let id = answered(&storage, &mut dev, 1).unwrap();
    let busy = storage.pool().capture_lock().unwrap();
    end_pages(&mut dev);
    assert!(dev.volume.pages_stand());
    drop(busy);
    assert_eq!((records(&storage), refs(&storage, id)), (before, 2));
    poll(&mut dev);
    assert_eq!((records(&storage), refs(&storage, id)), (before + 1, 1));
    assert!(!dev.volume.pages_stand());
}

#[test]
fn an_answered_object_whose_insert_stays_refused_leaves_the_index_at_its_bound() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for closes in [true, false] {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, if closes { 8 } else { 1 });
        if !closes {
            answered(&storage, &mut dev, 2).unwrap();
            end_pages(&mut dev);
            assert!(settle(&storage, &mut dev), "premise: the one block");
            dev.volume.page_waits(true);
        }
        let before = records(&storage);
        let id = answered(&storage, &mut dev, 1).unwrap();
        if closes {
            storage.with_suffix(|log| log.close()).unwrap();
        }
        end_pages(&mut dev);
        land_with(&mut dev, 49_999);
        assert_eq!((found(&storage, 1), refs(&storage, id)), (Some(id), 2));
        land_with(&mut dev, 50_000);
        assert_eq!((found(&storage, 1), refs(&storage, id)), (None, 1));
        assert_eq!(records(&storage), before);
        assert!(!dev.volume.pages_stand());
        if !closes {
            // A drain would refuse each later pass of the tenure.
            let pass = storage.start_capture(1024, true, 1024);
            assert!(pass.is_ok(), "a pass behind the give-up: {pass:?}");
        }
        storage.with_suffix(|log| log.extend(8)).unwrap();
        land_with(&mut dev, 50_000);
        assert_eq!(records(&storage), before, "no INSERT and no REMOVE");
    }
}

/// A busy shard gate takes the give-up's one try of a turn, so another removal can come first. It finds the object in
/// the index and owes its record as ever, and the give-up's next try finds the object gone. That the object is a hit
/// behind the turn with the busy gate is a premise of the case and no promise: code that takes the object out in that
/// turn turns the premise red, and the case then has to hold the give-up back in another way.
#[test]
fn a_removal_between_two_tries_of_a_give_up_writes_its_record_and_the_give_up_takes_no_successor() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for (way, cause) in LEAVES {
        let (storage, arena) = (answering(64), buffers());
        let of_the_gate = |&n: &u8| storage.fingerprint_of(&key(n)).unwrap().0 == 0;
        let n = (3..40)
            .find(of_the_gate)
            .expect("a key of the shard of `gate`");
        let mut dev = tenure(&storage, &arena, 1);
        answered(&storage, &mut dev, 2).unwrap();
        end_pages(&mut dev);
        assert!(settle(&storage, &mut dev), "{way}: premise: the one block");
        dev.volume.page_waits(true);
        let id = answered(&storage, &mut dev, n).unwrap();
        end_pages(&mut dev);
        dev.volume.page_waits(true);
        let next = (way.starts_with("replaced")).then(|| filled(&storage, &mut dev, n, way));
        let state = || (records(&storage), found(&storage, n), refs(&storage, id));
        let before = state();
        assert_eq!(before, (1, Some(id), 2), "{way}: premise: it landed");
        let busy = gate(&storage).try_lock().unwrap();
        land_with(&mut dev, 50_000);
        busy.release();
        assert_eq!(state(), before, "{way}: premise: the give-up waits");
        storage.with_suffix(|log| log.extend(8)).unwrap();
        let left = match next {
            Some(fill) => replaces(&mut dev, fill),
            None => leaves(&storage, &mut dev, (n, id), way),
        };
        let next = left.expect("the log has room");
        assert_eq!(records(&storage), 2, "{way}: its record");
        land_with(&mut dev, 50_000);
        assert_eq!(found(&storage, n), next, "{way}: behind the next try");
        assert_eq!(refs(&storage, id), 1, "{way}: the give-up's right ended");
        assert!(
            settle_at(&storage, &mut dev, 50_000),
            "{way}: premise: all is durable"
        );
        assert_eq!(journaled(&dev, id), [Some(cause)], "{way}: no INSERT");
        assert_eq!(found(&storage, n), next, "{way}: behind each page's end");
        if let Some(next) = next {
            assert!(is_member(&storage, next), "{way}");
            assert_eq!(journaled(&dev, next), [None], "{way}: one INSERT");
        }
        assert!(!dev.volume.pages_stand(), "{way}");
        assert_eq!(judged(&storage), Ok(()), "{way}");
    }
}

/// An eviction stands back for a fill of its key that is at work, and a give-up does not. Where the fill publishes ahead
/// of the give-up's next try, its record names the old object, and the try leaves the new one. Where the try comes
/// first, the old object is gone with no record, and the fill can still publish. The capture's mutex is busy through the
/// turn of the deadline, so each try of that turn is lost.
#[test]
fn a_give_up_beside_a_fill_of_its_key_takes_the_old_object_alone_whichever_comes_first() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for (way, fill_first) in ["replaced", "replaced by a fill with no row"]
        .into_iter()
        .flat_map(|way| [(way, true), (way, false)])
    {
        let case = format!("{way}, the fill first: {fill_first}");
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, 1);
        answered(&storage, &mut dev, 2).unwrap();
        end_pages(&mut dev);
        assert!(settle(&storage, &mut dev), "{case}: premise: the one block");
        dev.volume.page_waits(true);
        let id = answered(&storage, &mut dev, 1).unwrap();
        end_pages(&mut dev);
        dev.volume.page_waits(true);
        let fill = filled(&storage, &mut dev, 1, way);
        let state = || (records(&storage), looked(&storage, 1), refs(&storage, id));
        let before = state();
        assert_eq!(before, (1, Ok(id), 2), "{case}: premise: it landed");
        let busy = storage.pool().capture_lock().unwrap();
        land_with(&mut dev, 50_000);
        drop(busy);
        assert_eq!(state(), before, "{case}: the give-up waits on");
        storage.with_suffix(|log| log.extend(8)).unwrap();
        let next = if fill_first {
            let next = replaces(&mut dev, fill).expect("the log has room");
            assert_eq!(records(&storage), 2, "{case}: its record");
            land_with(&mut dev, 50_001);
            next
        } else {
            land_with(&mut dev, 50_001);
            let gone = (1, Err(LookupError::Missing), 1);
            assert_eq!(state(), gone, "{case}: gone, and no record");
            replaces(&mut dev, fill).expect("the fill can still publish")
        };
        let next = next.expect("premise: the fill that took the key");
        assert_eq!(looked(&storage, 1), Ok(next), "{case}: behind both");
        assert_eq!(refs(&storage, id), 1, "{case}: the give-up's right ended");
        assert!(
            settle_at(&storage, &mut dev, 50_001),
            "{case}: premise: all is durable"
        );
        let old = if fill_first {
            vec![Some(Cause::Evict)]
        } else {
            vec![]
        };
        assert_eq!(journaled(&dev, id), old, "{case}: the old object");
        assert_eq!(journaled(&dev, next), [None], "{case}: one INSERT");
        assert_eq!(looked(&storage, 1), Ok(next), "{case}: behind its page");
        assert!(is_member(&storage, next), "{case}");
        assert_eq!(judged(&storage), Ok(()), "{case}");
    }
}

#[test]
fn an_answered_object_past_its_bound_gets_no_insert_once_the_busy_mutex_is_free() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let before = records(&storage);
    let id = answered(&storage, &mut dev, 1).unwrap();
    let busy = storage.pool().capture_lock().unwrap();
    end_pages(&mut dev);
    land_with(&mut dev, 50_000);
    assert!(dev.volume.pages_stand(), "the removal waits for the mutex");
    drop(busy);
    land_with(&mut dev, 50_001);
    assert_eq!(records(&storage), before, "no INSERT behind the bound");
    assert_eq!((found(&storage, 1), refs(&storage, id)), (None, 1));
    assert!(!dev.volume.pages_stand());
}

#[test]
fn an_insert_whose_first_turn_comes_past_its_bound_is_tried_once() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for late in [49_999, 50_000, 60_000] {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let before = records(&storage);
        let id = answered(&storage, &mut dev, 1).unwrap();
        dev.volume.page_waits(false);
        let mut out = Vec::with_capacity(8);
        let _ = dev.volume.poll_storage(1_000, &mut out);
        dev.volume.poll_terminals(1_000, &out);
        dev.control.tick(64);
        let _ = dev.volume.poll_storage_prepared(1_000, &mut out);
        assert_eq!(records(&storage), before, "premise: no try in that turn");
        land_with(&mut dev, 1_000 + late);
        assert_eq!(records(&storage), before + 1, "{late} us later");
        assert_eq!(found(&storage, 1), Some(id), "{late} us later");
        assert!(!dev.volume.pages_stand(), "{late} us later");
    }
}

#[test]
fn a_hit_with_no_row_reads_a_landed_page_while_its_insert_waits() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(0), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let id = answered(&storage, &mut dev, 1).unwrap();
    let own = storage.pool().records()[id.slot_index()].locator();
    let own = device_byte(&storage, own);
    let page = storage.pool().tail_places().get(id.slot_index()).unwrap();
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(1), 4).unwrap();
    let busy = storage.pool().capture_lock().unwrap();
    end_pages(&mut dev);
    assert!(dev.volume.pages_stand(), "premise: the INSERT waits");
    dev.volume.tails.refuse_row(id);
    assert_eq!(hit(&mut dev, &lease), [own, page_byte(&storage, page)]);
    drop(busy);
}

#[test]
fn a_release_beside_a_busy_mutex_takes_the_answered_object_out_of_the_index() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let id = answered(&storage, &mut dev, 1).unwrap();
    let _ = dev.volume.close();
    let busy = storage.pool().capture_lock().unwrap();
    drive(&mut dev.volume, &dev.control);
    poll(&mut dev);
    drop(busy);
    assert_eq!(found(&storage, 1), Some(id), "premise: the removal waits");
    let lost = || storage.pool().capture_lost.load(Ordering::Relaxed);
    let (held, holds) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _busy = storage.pool().capture_lock().unwrap();
            let before = lost();
            held.send(()).unwrap();
            while lost() == before {
                std::thread::yield_now();
            }
        });
        holds.recv().unwrap();
        assert!(dev.volume.release().is_ok(), "premise: the volume quiesced");
    });
    assert_eq!((found(&storage, 1), refs(&storage, id)), (None, 1));
}

#[test]
fn a_stop_that_counts_in_the_turn_of_a_page_s_terminal_counts_the_objects_in_the_index_alone() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for (way, expected) in [("invalidated", 0), ("replaced", 1), ("standing", 1)] {
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        answered(&storage, &mut dev, 1).unwrap();
        match way {
            "invalidated" => assert!(invalidate(&storage, 1)),
            "replaced" => assert!(answered_as(&storage, &mut dev, 1, &body(99), DEADLINE).is_ok()),
            _ => {}
        }
        serve(&storage);
        assert_eq!(u64::from(found(&storage, 1).is_some()), expected, "{way}");
        assert!(settle(&storage, &mut dev), "{way}: premise: the journal");
        dev.control.clear_capture();
        dev.volume.page_waits(false);
        poll(&mut dev);
        let sent = writes(&dev.control);
        assert_eq!(sent.len(), 1, "{way}: premise: the page is at the device");
        let _ = dev.volume.close();
        end(&mut dev, sent[0].0);
        assert_eq!(dev.volume.unrecorded_fills(), expected, "{way}");
        let released = dev.volume.release();
        assert!(released.is_ok(), "{way}: premise: quiesced in that turn");
    }
}

#[test]
fn a_release_through_which_the_mutex_stays_held_ends_and_its_object_is_counted() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let id = answered(&storage, &mut dev, 1).unwrap();
    let _ = dev.volume.close();
    let _busy = storage.pool().capture_lock().unwrap();
    drive(&mut dev.volume, &dev.control);
    poll(&mut dev);
    assert_eq!(dev.volume.unrecorded_fills(), 1, "the entry that stands");
    assert!(dev.volume.release().is_ok(), "premise: the volume quiesced");
    assert_eq!((found(&storage, 1), refs(&storage, id)), (Some(id), 1));
}

#[test]
fn a_due_page_leaves_a_local_drive_while_each_later_run_waits_for_a_write_s_end() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (sharing(4 * UNIT as u32), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let turn = |dev: &mut Device<'_, '_>, now: u64| {
        let mut out = Vec::with_capacity(8);
        dev.volume.begin_write_turn(8, now);
        dev.volume.poll_terminals(now, &out);
        let _ = dev.volume.poll_storage_prepared(now, &mut out);
    };
    dev.control.clear_capture();
    turn(&mut dev, 1_000);
    let mut fills = Vec::new();
    for n in 1..=5 {
        fills.push(sent(&storage, &mut dev, n));
        dev.volume.flush_writes();
        turn(&mut dev, 1_000 + u64::from(n));
    }
    let page = page_byte(&storage, place(&storage, &fills[0]));
    let left = |dev: &Device<'_, '_>| (writes(&dev.control).iter()).any(|write| write.1 == page);
    let early = writes(&dev.control).len();
    assert!(early < 5, "premise: a run waits for a write's end: {early}");
    assert!(!left(&dev), "premise: the page gathers");
    turn(&mut dev, 1_252);
    assert!(left(&dev), "250 us behind its first row");
    dev.volume.page_waits(false);
    dev.volume.flush_writes();
    drive(&mut dev.volume, &dev.control);
    for fill in fills {
        assert_eq!(publish(&mut dev, fill), Ok(()));
    }
}

/// The turn behind which the device answers sets how many runs are out as the first page fills.
#[test]
fn a_full_page_leaves_in_its_turn_beside_a_run_that_waits_and_a_page_that_gathers() {
    const FULL: u8 = 40;
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    for answers_behind in 5..38 {
        let storage = formed(storage_with_fills(48, |config| {
            config.body_cap = 5 * IO_UNIT;
            config.lease_limit = 128;
            config.volume.write_join = 4 * UNIT as u32;
            config.volume.shared_tails = true;
        }));
        let arena = arena_with(4, 100);
        let (volume, control) = attach_shaped(&storage, &arena, 64, BUFFER).unwrap();
        let mut dev = Device { volume, control };
        let turn = |dev: &mut Device<'_, '_>, now: u64| {
            let mut out = Vec::with_capacity(8);
            dev.volume.begin_write_turn(8, now);
            dev.volume.poll_terminals(now, &out);
            let _ = dev.volume.poll_storage_prepared(now, &mut out);
        };
        dev.control.clear_capture();
        turn(&mut dev, 1_000);
        let mut fills = vec![sent(&storage, &mut dev, 1)];
        let first = place(&storage, &fills[0]);
        for n in 2..=FULL {
            dev.volume.flush_writes();
            if n == answers_behind {
                dev.control.tick(64);
                turn(&mut dev, 1_001);
            }
            fills.push(sent(&storage, &mut dev, n));
            assert_eq!(place(&storage, fills.last().unwrap()), first, "fill {n}");
        }
        fills.push(sent(&storage, &mut dev, FULL + 1));
        assert_ne!(place(&storage, fills.last().unwrap()), first, "premise");
        let page = page_byte(&storage, first);
        dev.volume.flush_writes();
        turn(&mut dev, 1_001);
        let sent = writes(&dev.control);
        let left = |write: &(CommandToken, usize, usize)| {
            (write.1..write.1 + write.2 * UNIT).contains(&page)
        };
        assert!(
            sent.iter().any(left),
            "answers behind fill {answers_behind}"
        );
        dev.volume.page_waits(false);
        dev.volume.flush_writes();
        drive(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_fill_that_expires_ahead_of_its_open_page_returns_its_slot_and_leaves_the_page_its_unit() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let whole = free(&storage);
    dev.control.clear_capture();
    let fill = sent(&storage, &mut dev, 1);
    let (id, page) = (fill.id(), place(&storage, &fill));
    let first = writes(&dev.control)[0].0;
    end(&mut dev, first);
    let late = fill.publish(&mut dev.volume, 1, TRIES, &mut budget());
    assert_eq!(late.err(), Some(FillPublishError::Expired));
    serve(&storage);
    assert!(!storage.identity_is_current(id));
    assert_eq!(
        (holds(&storage, page), free(&storage)),
        (EVERY_HOLD - 1, whole - 1)
    );
    end_pages(&mut dev);
    assert_eq!((holds(&storage, page), free(&storage)), (0, whole));
    assert!(!dev.volume.pages_stand());
}

#[test]
fn a_fill_whose_page_ends_ahead_of_its_publication_follows_the_page() {
    for (bound, landed) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("bound {bound}, landed {landed}");
        let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
        let (storage, arena) = (answering(64), buffers());
        let mut dev = tenure(&storage, &arena, 8);
        let (whole, before) = (free(&storage), records(&storage));
        dev.control.clear_capture();
        let mut fill = sent(&storage, &mut dev, 1);
        let first = writes(&dev.control)[0].0;
        end(&mut dev, first);
        let mut kept = Kept::Nothing;
        let busy = {
            let capture = bound.then(|| storage.pool().capture_lock().unwrap());
            let gate = (!bound).then(|| storage.live_pool().unwrap().lock().unwrap());
            let by = (DEADLINE, None);
            let busy = fill.publish_keeping(&mut dev.volume, by, 1, &mut budget(), &mut kept);
            drop(capture);
            if let Some(gate) = gate {
                gate.release();
            }
            busy
        };
        assert_eq!(busy.err(), Some(FillPublishError::Contended), "{case}");
        assert!(kept == Kept::Fill, "{case}: premise: the fill is kept");
        dev.control.clear_capture();
        dev.volume.page_waits(false);
        dev.volume.flush_writes();
        if !landed {
            let page = writes(&dev.control)[0].0;
            dev.control
                .fault(page, Fault::Status(DeviceStatus::Kernel(-5)));
        }
        drive(&mut dev.volume, &dev.control);
        poll(&mut dev);
        assert!(!dev.volume.pages_stand(), "{case}");
        let published = publish(&mut dev, fill);
        let (expected, recorded) = match landed {
            true => (Ok(()), 1),
            false => (Err(FillPublishError::Incomplete), 0),
        };
        assert_eq!(
            (published, records(&storage)),
            (expected, before + recorded),
            "{case}"
        );
        assert_eq!(found(&storage, 1).is_some(), landed, "{case}");
        emptied(&storage, &mut dev, &[1]);
        let kept_units = if landed { 0 } else { 1 };
        assert_eq!(free(&storage), whole - kept_units, "{case}");
        assert_eq!(judged(&storage), Ok(()), "{case}");
    }
}

#[test]
fn a_kill_behind_each_step_of_two_pending_versions_brings_no_older_version_back() {
    for kill in 0..=4 {
        let case = format!("killed behind step {kill}");
        let a = first_tenure();
        let suffix = {
            let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
            let (storage, arena) = (answering(64), buffers());
            let mut dev = second(&storage, &arena, &a);
            let mut pages = Vec::new();
            for step in 1..=kill {
                if step <= 2 {
                    answered(&storage, &mut dev, 1).unwrap();
                    dev.control.clear_capture();
                    dev.volume.page_waits(false);
                    dev.volume.flush_writes();
                    dev.volume.page_waits(true);
                    let page = writes(&dev.control)[0].0;
                    dev.control.hold(page);
                    pages.push(page);
                } else {
                    let page = pages[step - 3];
                    dev.control.release(page);
                    end(&mut dev, page);
                    poll(&mut dev);
                }
                assert!(settle(&storage, &mut dev), "{case}");
            }
            let suffix = recorded(&storage);
            dev.control.cut(0);
            suffix
        };
        let stands = kill == 0 || kill == 4;
        let none: [u8; 0] = [];
        third(&a, suffix, (stands, &none), &case);
    }
}

#[test]
fn an_invalidate_between_an_answer_and_its_page_s_end_holds_across_a_cut() {
    for lands in [false, true] {
        let a = first_tenure();
        let suffix = {
            let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
            let (storage, arena) = (answering(64), buffers());
            let mut dev = second(&storage, &arena, &a);
            answered(&storage, &mut dev, 2).unwrap();
            assert!(invalidate(&storage, 2));
            if lands {
                end_pages(&mut dev);
            }
            assert!(settle(&storage, &mut dev));
            let suffix = recorded(&storage);
            dev.control.cut(0);
            suffix
        };
        let found = third(&a, suffix, (true, &[2]), "cut");
        assert_eq!(found, [false], "page lands: {lands}");
    }
}

#[test]
fn the_entry_cap_counts_the_answered_objects_that_wait_for_their_insert() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let (storage, arena) = (answering(64), buffers());
    let mut dev = tenure(&storage, &arena, 8);
    let small = Layout {
        entries: 2,
        ..layout()
    };
    let own = recorded(&storage);
    let opened = storage.with_suffix(|log| {
        *log = SuffixLog::default();
        log.open((Crc32c::detect(), shard()), (SUFFIX_LIMITS, &small), own, 0)
    });
    assert_eq!(opened, Ok(true), "premise: a log over two entries");
    for n in [1, 2] {
        assert!(answered(&storage, &mut dev, n).is_ok(), "key {n}");
    }
    let third = answered(&storage, &mut dev, 3);
    assert_eq!(third, Err(FillPublishError::History(SuffixShort::Room)));
    let again = answered(&storage, &mut dev, 2);
    assert!(again.is_ok(), "it takes the place of a waiting version");
}

mod sealed {
    crate::storage::volume_fixture::sealed_too! {
        a_member_publishes_behind_the_terminals_of_its_first_page_and_of_its_tail_page,
        a_fill_takes_a_page_only_once_the_named_checkpoint_is_of_the_form_that_states_places,
        a_page_leaves_a_local_drive_250_us_behind_its_first_row_with_no_later_fill,
        a_page_that_waits_takes_a_later_row_behind_a_turn_with_no_write_left,
        a_member_that_ends_ahead_of_its_page_gives_its_hold_back_once_behind_the_page_s_terminal,
        a_member_invalidated_ahead_of_its_page_leaves_one_entry_and_one_hold_behind_a_restart,
        a_restart_with_no_leave_to_write_reads_each_member_whole_and_gives_a_later_fill_its_own_units,
        a_record_with_no_row_in_a_member_s_former_slot_is_captured_and_recorded_with_no_place,
        a_kill_behind_each_step_of_two_members_leaves_whole_objects_or_misses,
        a_page_opens_beside_a_free_unit_0_and_a_restart_names_it,
        a_fill_refused_at_its_page_s_promise_holds_nothing,
        a_member_whose_page_finds_no_unit_until_its_end_gives_back_its_units_and_its_promise,
        a_page_that_a_busy_pool_gate_refuses_opens_at_the_fill_s_next_step,
        a_member_of_any_length_lands_as_its_whole_record,
        a_run_carries_its_members_and_their_page_in_one_command,
        a_full_page_leaves_and_the_next_member_opens_another,
        a_header_of_version_4_stands_on_members_alone,
        a_fill_is_answered_ahead_of_its_page_and_recorded_behind_it,
        a_hit_on_a_member_with_no_kept_place_takes_its_row_from_the_volume_until_the_page_lands,
        a_lease_reads_its_object_whole_behind_its_removal_ahead_of_its_page,
        a_hit_checks_the_bytes_it_read_by_the_row_that_the_volume_holds,
        an_object_that_leaves_ahead_of_its_page_lends_its_row_to_no_later_object_of_its_slot,
        an_answered_object_that_leaves_ahead_of_its_page_gets_no_insert_and_keeps_its_slot,
        a_capture_pass_during_which_an_answered_object_s_page_lands_ends_publishable,
        a_page_lands_for_its_answered_object_where_each_other_upload_of_it_was_refused,
        a_replaced_version_is_removed_in_the_step_of_the_answer_where_it_is_recorded,
        a_failed_page_takes_its_answered_objects_out_of_the_index,
        a_volume_of_pages_with_one_live_row_each_holds_an_object_for_every_two_units_and_its_removals_free_all,
        a_257th_answered_object_waits_for_its_page_and_a_lone_fill_behind_it_waits_no_longer_than_its_own,
        each_end_of_a_page_and_of_its_tenure_gives_the_answered_object_s_slot_back,
        an_insert_that_meets_a_busy_mutex_is_tried_again,
        an_answered_object_whose_insert_stays_refused_leaves_the_index_at_its_bound,
        an_answered_object_past_its_bound_gets_no_insert_once_the_busy_mutex_is_free,
        an_insert_whose_first_turn_comes_past_its_bound_is_tried_once,
        a_hit_with_no_row_reads_a_landed_page_while_its_insert_waits,
        a_release_beside_a_busy_mutex_takes_the_answered_object_out_of_the_index,
        a_full_page_leaves_in_its_turn_beside_a_run_that_waits_and_a_page_that_gathers,
        a_stop_that_counts_in_the_turn_of_a_page_s_terminal_counts_the_objects_in_the_index_alone,
        a_release_through_which_the_mutex_stays_held_ends_and_its_object_is_counted,
        a_due_page_leaves_a_local_drive_while_each_later_run_waits_for_a_write_s_end,
        a_fill_that_expires_ahead_of_its_open_page_returns_its_slot_and_leaves_the_page_its_unit,
        a_fill_whose_page_ends_ahead_of_its_publication_follows_the_page,
        a_kill_behind_each_step_of_two_pending_versions_brings_no_older_version_back,
        an_invalidate_between_an_answer_and_its_page_s_end_holds_across_a_cut,
        the_entry_cap_counts_the_answered_objects_that_wait_for_their_insert,
    }
}
