use super::super::budget::WorkBudget;
use super::super::claim_exit_tests::judged;
use super::super::device::sim::{Captured, Fault, SimControl};
use super::super::device::{BufferArena, CommandToken, DeviceStatus, IO_UNIT, Operation};
use super::super::extent::ExtentLocator;
use super::super::kept::kept_len;
use super::super::owner_fixture::write_tokens;
use super::super::publication_tests::{DEADLINE, drain as serve};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::record::{Crc32c, RecordIdentity};
use super::super::tail_page::{TAIL_ROWS, TailPlace, open_row};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    Device, ample_io, arena_with, device_byte, record_bytes, settle as drive,
};
use super::super::writable_tests::{bytes, reserve};
use super::super::{FillPublishError, Storage, WritableFill};
use super::removed_slot_tests::{free, invalidate, settle};
use super::warm_sim::{storage_changed, tenure};
use crate::index::ShardIndex;

type Fill<'s, 'a> = WritableFill<'s, 'a, TestPlatform>;

const BODY: usize = IO_UNIT;
const UNIT: usize = IO_UNIT;
/// The write joins of a drive's volume and of a volume whose commands carry runs.
const JOINS: [u32; 2] = [0, 4 * IO_UNIT as u32];
const EVERY_HOLD: u8 = TAIL_ROWS + 1;

fn sharing(join: u32) -> Storage<TestPlatform> {
    storage_changed(|config| {
        config.body_cap = 5 * IO_UNIT;
        config.volume.shared_tails = true;
        config.volume.write_join = join;
    })
}

fn buffers() -> BufferArena<TestPlatform> {
    arena_with(4, 12)
}

fn records(storage: &Storage<TestPlatform>) -> u64 {
    storage.with_suffix(|log| log.next_seq()).unwrap()
}

fn body(n: u8) -> Vec<u8> {
    bytes(BODY, u64::from(n))
}

/// A fill of `key(n)` that sent its record whole and whose page is not flushed yet.
fn sent<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
) -> Fill<'s, 'a> {
    let mut fill = reserve(storage, &key(n), 0, BODY).expect("a fill of one unit and a row");
    let taken = fill.receive(&mut dev.volume, &body(n), &mut ample_io());
    assert_eq!((taken, fill.submit_refused()), (Ok(BODY), false), "key {n}");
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

/// The device's writes since the capture was cleared, in order: the command, its first byte and its units.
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

fn poll(dev: &mut Device<'_, '_>) {
    let mut out = Vec::with_capacity(8);
    let _ = dev.volume.poll_storage(0, &mut out);
}

fn end(dev: &mut Device<'_, '_>, token: CommandToken) {
    dev.control.execute(token);
    dev.control.post(token);
    poll(dev);
}

/// The record of `key(n)` as the device holds it: the fill's extent, then its row.
fn stored(
    storage: &Storage<TestPlatform>,
    dev: &Device<'_, '_>,
    fill: &Fill<'_, '_>,
    n: u8,
) -> Vec<u8> {
    let layout = fill.layout();
    let record = layout.record();
    let len = kept_len(record.record_len(), record.record_units() as u32).unwrap();
    let place = place(storage, fill);
    let page = dev.control.device(page_byte(storage, place), UNIT);
    let session = dev.volume.session();
    let member = RecordIdentity {
        key: key(n),
        allocation: fill.id().record_tag(),
        session,
        version: 0,
    };
    let checks = (Crc32c::detect(), &storage.record);
    let tail = open_row(checks, &page, place, (&member, session, len));
    let units = layout.units() * UNIT;
    let mut stored = dev.control.device(first_byte(storage, fill), units);
    stored.extend_from_slice(tail.expect("the page holds the fill's row"));
    stored
}

fn built(
    storage: &Storage<TestPlatform>,
    dev: &Device<'_, '_>,
    fill: &Fill<'_, '_>,
    (n, body): (u8, &[u8]),
) -> Vec<u8> {
    let session = dev.volume.session();
    let mut record = record_bytes(storage, key(n), fill.id(), session, &[], body);
    record.truncate(fill.layout().record().record_len() as usize);
    record
}

fn publish<'s, 'a>(dev: &mut Device<'s, 'a>, fill: Fill<'s, 'a>) -> Result<(), FillPublishError> {
    (fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())).map(drop)
}

/// Invalidates each of `keys`, waits for the removals' blocks and returns what no object holds.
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

/// The model's `ListedIsWritten`, with both orders of `endFirst` and `endTail`.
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
        assert_eq!(
            stored(&storage, &dev, &one, 1),
            built(&storage, &dev, &one, (1, &body(1)))
        );
        assert_eq!(publish(&mut dev, one), Ok(()));
        assert_eq!(records(&storage), before + 1, "one INSERT");
        assert_eq!(judged(&storage), Ok(()));
        emptied(&storage, &mut dev, &[1, 2]);
        assert_eq!((holds(&storage, page), free(&storage)), (0, whole));
    }
}
