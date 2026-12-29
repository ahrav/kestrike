use super::attempt_tests::invalidate;
use super::budget::WorkBudget;
use super::device::sim::{Captured, Fault, SimControl};
use super::device::{BufferArena, CommandToken, DeviceStatus, IO_UNIT, Operation};
use super::kept::kept_len;
use super::owner::Storage;
use super::owner_fixture::write_tokens;
use super::publish_tests::{TRIES, budget, candidates, key};
use super::record::{Crc32c, RecordIdentity};
use super::tail_page::{TAIL_ROWS, TailPlace, open_row};
use super::test_platform::TestPlatform;
use super::volume_fixture::{
    BUFFER, Device, ample_io, device_byte, pools_on, record_bytes, settle,
};
use super::writable_tests::{bytes, reserve, wide_config, wide_from};
use super::{FillPublishError, WritableFill};
use crate::index::Key;

type Fill<'s, 'a> = WritableFill<'s, 'a, TestPlatform>;

const BODY: usize = IO_UNIT;
const JOIN: u32 = 4 * IO_UNIT as u32;
const EVERY_HOLD: u8 = TAIL_ROWS + 1;

fn storage_of(join: u32, fills: usize, units: usize) -> Storage<TestPlatform> {
    let mut config = wide_config(8, units);
    config.volume.write_join = join;
    config.volume.shared_tails = true;
    let storage = wide_from(fills, &config);
    open_log(&storage);
    storage
}

fn buffers() -> BufferArena<TestPlatform> {
    pools_on(TestPlatform::heap(4096), (8, BUFFER), (12, BUFFER), 4096)
}

fn open_log(storage: &Storage<TestPlatform>) {
    use super::recovery::delta_tests::{SESSION, shard};
    use super::recovery::suffix::SuffixLimits;
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    let limits = SuffixLimits {
        flush_ns: u32::MAX,
        queue_blocks: 4,
        oldest_ns: 1 << 50,
        uncertified: 3,
        rest_ns: 50_000_000,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 6,
        slots: 0,
        slot_units: 0,
        entries: 64,
    };
    let own = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 1,
    };
    let identity = (Crc32c::detect(), shard());
    let opened = storage.with_suffix(|log| {
        log.require();
        log.open(identity, (limits, &layout), own, 0)
    });
    assert_eq!(opened, Ok(true), "premise: the log opens");
}

fn records_of(storage: &Storage<TestPlatform>) -> u64 {
    storage.with_suffix(|log| log.next_seq()).unwrap()
}

fn send<'s, 'a>(dev: &mut Device<'s, 'a>, fill: &mut Fill<'s, 'a>, payload: &[u8]) {
    let taken = fill.receive(&mut dev.volume, payload, &mut ample_io());
    assert_eq!(taken, Ok(payload.len()));
    assert!(!fill.submit_refused(), "the fill has nothing staged");
}

fn place_of(storage: &Storage<TestPlatform>, fill: &Fill<'_, '_>) -> TailPlace {
    let place = storage.pool().tail_places().get(fill.id().slot_index());
    place.expect("the fill's slot names its page")
}

fn holds(storage: &Storage<TestPlatform>, place: TailPlace) -> u8 {
    storage.pool().tail_units().read(place).0
}

fn unit_byte(storage: &Storage<TestPlatform>, unit: u64) -> usize {
    let extent = super::extent::ExtentLocator::new(unit, 1).unwrap();
    device_byte(storage, extent)
}

fn first_byte(storage: &Storage<TestPlatform>, fill: &Fill<'_, '_>) -> usize {
    let locator = storage.pool().records()[fill.id().slot_index()].locator();
    device_byte(storage, locator)
}

fn writes(control: &SimControl) -> Vec<(CommandToken, usize, usize)> {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    (capture.events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } => Some((device.start() as usize, device.byte_len() as usize)),
            _ => None,
        })
        .zip(write_tokens(control))
        .map(|((start, len), token)| (token, start, len))
        .collect()
}

fn end(dev: &mut Device<'_, '_>, token: CommandToken) {
    dev.control.execute(token);
    dev.control.post(token);
    let mut out = Vec::with_capacity(8);
    let _ = dev.volume.poll_storage(0, &mut out);
}

fn stored<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &Device<'_, '_>,
    fill: &Fill<'_, '_>,
    key: Key,
) -> Vec<u8> {
    let layout = *fill.layout().record();
    let len = kept_len(layout.record_len(), layout.record_units() as u32).unwrap();
    let place = place_of(storage, fill);
    let page = dev
        .control
        .device(unit_byte(storage, place.unit()), IO_UNIT);
    let session = dev.volume.session();
    let member = RecordIdentity {
        key,
        allocation: fill.id().record_tag(),
        session,
        version: 0,
    };
    let checks = (Crc32c::detect(), &storage.record);
    let tail = open_row(checks, &page, place, (&member, session, len));
    let first = dev
        .control
        .device(first_byte(storage, fill), fill.layout().units() * IO_UNIT);
    [&first[..], tail.expect("the page holds the fill's row")].concat()
}

fn built(
    storage: &Storage<TestPlatform>,
    dev: &Device<'_, '_>,
    fill: &Fill<'_, '_>,
    key: Key,
    payload: &[u8],
) -> Vec<u8> {
    let mut record = record_bytes(storage, key, fill.id(), dev.volume.session(), &[], payload);
    record.truncate(fill.layout().record().record_len() as usize);
    record
}

fn retired(storage: &Storage<TestPlatform>, keys: &[Key]) {
    for key in keys {
        let _ = invalidate(storage, key);
    }
    let certified = storage.with_suffix(|log| {
        log.seal_cut();
        let mut unit = Box::new([0; super::recovery::delta::UNIT_LEN]);
        while let Some(lsn) = log.take(&mut unit) {
            log.written(lsn);
        }
        log.certified(log.durable());
    });
    certified.unwrap();
    for _ in 0..4 {
        let _ = storage.certify(&mut WorkBudget::new(1 << 12));
        storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
    }
}

#[test]
fn a_member_publishes_behind_its_first_page_s_terminal_and_its_tail_page_s_in_either_order() {
    for page_first in [false, true] {
        let (storage, arena) = (storage_of(0, 2, 128), buffers());
        let mut dev = Device::new(&storage, &arena);
        let keys = [key(1), key(2)];
        let payloads = [bytes(BODY, 1), bytes(BODY, 2)];
        let mut fills = keys.map(|key| reserve(&storage, &key, 0, BODY).unwrap());
        let seq = records_of(&storage);
        dev.control.clear_capture();
        for (fill, payload) in fills.iter_mut().zip(&payloads) {
            send(&mut dev, fill, payload);
        }
        dev.volume.flush_writes();
        let place = place_of(&storage, &fills[0]);
        assert_eq!(place, place_of(&storage, &fills[1]), "one page has both");
        let sent = writes(&dev.control);
        let firsts = [0, 1].map(|at| first_byte(&storage, &fills[at]));
        let page = unit_byte(&storage, place.unit());
        let ranges: Vec<_> = sent.iter().map(|&(_, start, len)| (start, len)).collect();
        assert_eq!(
            ranges,
            [firsts[0], firsts[1], page].map(|start| (start, IO_UNIT)),
            "each member's first page is a command of its own and the page is one"
        );
        let mut order = [0, 1, 2];
        if page_first {
            order.rotate_right(1);
        }
        let [first, second, last] = order.map(|at| sent[at].0);
        end(&mut dev, first);
        end(&mut dev, second);
        let waits = fills.each_ref().map(|fill| {
            let progress = fill.progress(&dev.volume);
            (
                fill.is_ready(&dev.volume),
                progress.completed_units,
                progress.len_units,
            )
        });
        let expected = match page_first {
            true => [(true, 2, 2), (false, 1, 2)],
            false => [(false, 1, 2); 2],
        };
        assert_eq!(waits, expected, "page first: {page_first}");
        let [one, two] = fills;
        let refused = two.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
        assert_eq!(refused.err(), Some(FillPublishError::Incomplete));
        assert_eq!(records_of(&storage), seq, "the log holds no INSERT");
        assert!(candidates(&storage, &keys[1]).is_empty());
        end(&mut dev, last);
        assert_eq!(
            stored(&storage, &dev, &one, keys[0]),
            built(&storage, &dev, &one, keys[0], &payloads[0])
        );
        let lease = one.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
        drop(lease.expect("both writes of the first member ended with success"));
        assert_eq!(records_of(&storage), seq + 1, "one INSERT");
        assert_eq!(candidates(&storage, &keys[0]).len(), 1);
        retired(&storage, &keys);
        assert_eq!(holds(&storage, place), 0, "every hold came back");
    }
}

#[test]
fn a_failed_tail_page_fails_each_member_and_the_log_holds_no_insert() {
    for join in [0, JOIN] {
        let (storage, arena) = (storage_of(join, 2, 128), buffers());
        let mut dev = Device::new(&storage, &arena);
        let keys = [key(1), key(2)];
        let mut fills = keys.map(|key| reserve(&storage, &key, 0, BODY).unwrap());
        let seq = records_of(&storage);
        for (at, fill) in fills.iter_mut().enumerate() {
            send(&mut dev, fill, &bytes(BODY, at as u64));
        }
        assert_eq!(holds(&storage, place_of(&storage, &fills[0])), EVERY_HOLD);
        dev.volume.flush_writes();
        let page = *write_tokens(&dev.control).last().unwrap();
        (dev.control).fault(page, Fault::Status(DeviceStatus::Kernel(-5)));
        settle(&mut dev.volume, &dev.control);
        for fill in fills {
            assert!(fill.progress(&dev.volume).failed);
            let refused = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
            assert_eq!(
                refused.err(),
                Some(FillPublishError::Incomplete),
                "join {join}"
            );
        }
        assert_eq!(records_of(&storage), seq, "the log holds no INSERT");
        assert!(keys.iter().all(|key| candidates(&storage, key).is_empty()));
    }
}
