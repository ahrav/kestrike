//! The slot reader holds later windows until unit 0 passes its check or fails both reads.

use super::tests::{
    FAILED_READ, SESSION, UNRECOVERED_READ, entries, layout, load_limits, prefix, slot_reader,
};
use super::*;
use crate::failover::records::{Layout, NamedCheckpoint};
use crate::storage::recovery::CaptureEntry;
use crate::storage::recovery::checkpoint::{Checkpoint, rows, run, units};
use crate::storage::recovery::checkpoint_tests::{canonical, routing};
use crate::storage::recovery::key_pair_tests::{hasher_of, keyed, routed_by, writer};
use crate::storage::store_tests::shard;

fn two_windows() -> (Vec<CaptureEntry>, Layout, NamedCheckpoint, Vec<u8>) {
    let entries = entries(41 * 70);
    let slot_units = units(rows(&entries)) as u32;
    let layout = layout(slot_units);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 6,
    };
    let encoded = keyed(BlockWrite::Atomic, checkpoint, &entries, writer());
    let ck = NamedCheckpoint {
        slot: 0,
        session: SESSION,
        capture: 6,
        units: slot_units,
    };
    (entries, layout, ck, prefix(&layout, 0, &encoded))
}

fn read(bytes: &[u8], range: DeviceRange) -> Vec<u8> {
    bytes[range.start() as usize..range.end() as usize].to_vec()
}

fn drain(reader: &mut SlotReader) {
    while let Some(job) = reader.resume().or_else(|| reader.decode().work()) {
        reader.decode().landed(run(job));
    }
}

fn issued(reader: &mut SlotReader) -> (DeviceRange, DeviceRange) {
    let reads = (reader.next_read().unwrap(), reader.next_read().unwrap());
    assert_eq!(reader.next_read(), None, "the slot spans two windows");
    reads
}

#[test]
fn a_window_read_ahead_of_unit_0_waits_and_routes_under_the_pair_unit_0_states() {
    let (entries, layout, ck, bytes) = two_windows();
    let mut reader = slot_reader(&layout, ck, load_limits(entries.len()), 4);
    let (first, second) = issued(&mut reader);
    let held = reader.completed(second, read(&bytes, second)).job();
    assert!(held.is_none(), "the later window's decode waits");
    assert!(!reader.waits() && reader.resume().is_none());
    let job = reader.completed(first, read(&bytes, first)).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    assert!(reader.waits(), "unit 0 landed");
    drain(&mut reader);
    assert!(reader.done());
    let load = reader.finish().expect("no helper failed");
    assert_eq!((load.pair, load.verdict), (Some(writer()), Ok(())));
    assert_eq!(load.damage, None);
    assert_eq!(routed_by(&load, &hasher_of(writer())), canonical(entries));
}

#[test]
fn a_unit_0_that_fails_both_of_its_reads_leaves_the_routing_to_the_reader_s_hasher() {
    let (entries, layout, ck, mut bytes) = two_windows();
    let mut reader = slot_reader(&layout, ck, load_limits(entries.len()), 4);
    let (first, second) = issued(&mut reader);
    bytes[first.start() as usize + IO_UNIT - 1] ^= 1;
    assert!(
        reader
            .completed(second, read(&bytes, second))
            .job()
            .is_none()
    );
    let job = reader.completed(first, read(&bytes, first)).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    assert!(!reader.waits(), "unit 0's first read failed its check");
    assert_eq!(reader.next_read(), Some(first), "unit 0's read again");
    let job = reader.completed(first, read(&bytes, first)).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    assert!(reader.waits(), "unit 0's second read decided");
    drain(&mut reader);
    assert!(reader.done());
    let load = reader.finish().expect("no helper failed");
    let damage = load.damage.as_ref().expect("unit 0 failed");
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[0][..], &[][..])
    );
    assert_eq!((load.pair, load.verdict), (None, Ok(())));
    assert_eq!(routed_by(&load, &routing(4).0), canonical(entries));
}

#[test]
fn a_unit_0_that_fails_its_first_read_alone_routes_under_its_pair_and_stays_unread() {
    let (entries, layout, ck, bytes) = two_windows();
    let mut reader = slot_reader(&layout, ck, load_limits(entries.len()), 4);
    let (first, second) = issued(&mut reader);
    let mut torn = bytes.clone();
    torn[first.start() as usize + IO_UNIT - 1] ^= 1;
    assert!(
        reader
            .completed(second, read(&bytes, second))
            .job()
            .is_none()
    );
    let job = reader.completed(first, read(&torn, first)).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    assert_eq!(reader.next_read(), Some(first), "unit 0's read again");
    let job = reader.completed(first, read(&bytes, first)).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    drain(&mut reader);
    assert!(reader.done());
    let load = reader.finish().expect("no helper failed");
    let damage = load
        .damage
        .as_ref()
        .expect("the two reads of unit 0 differ");
    assert_eq!(
        (&damage.failed[..], &damage.unread[..]),
        (&[][..], &[0][..])
    );
    assert!(!load.installable(), "an unread unit holds the install");
    assert_eq!(load.pair, Some(writer()));
    assert_eq!(routed_by(&load, &hasher_of(writer())), canonical(entries));
}

#[test]
fn a_unit_0_whose_read_the_device_failed_leaves_the_routing_to_the_reader_s_hasher_and_the_slot_unread()
 {
    let (entries, layout, ck, bytes) = two_windows();
    let mut reader = slot_reader(&layout, ck, load_limits(entries.len()), 4);
    let (first, second) = issued(&mut reader);
    assert!(
        reader
            .completed(second, read(&bytes, second))
            .job()
            .is_none()
    );
    let job = reader.failed(first, FAILED_READ).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    assert!(reader.waits(), "the failed read decided");
    drain(&mut reader);
    assert!(reader.done());
    let load = reader.finish().expect("no helper failed");
    let damage = load.damage.as_ref().expect("the first window is unread");
    assert!(damage.failed.is_empty() && damage.unread.contains(&0));
    assert!(!load.installable(), "an unread unit holds the install");
    assert_eq!(load.pair, None);
}

fn split(reader: &mut SlotReader, window: DeviceRange, bytes: &[u8], unread: Option<u64>) -> Taken {
    let mut taken = reader.unreadable(window, UNRECOVERED_READ);
    assert!(matches!(taken, Taken::Split), "{taken:?}");
    while let Some(unit) = reader.next_read() {
        assert!(matches!(taken, Taken::Split), "{taken:?}");
        assert_eq!(unit.byte_len() as usize, IO_UNIT);
        taken = match unread == Some(unit.start()) {
            true => reader.unreadable(unit, UNRECOVERED_READ),
            false => reader.completed(unit, read(bytes, unit)),
        };
    }
    taken
}

#[test]
fn a_window_whose_units_were_read_alone_ahead_of_unit_0_waits_and_keeps_its_unread_units() {
    let (entries, layout, ck, bytes) = two_windows();
    let load = |split_first: bool| {
        let limits = load_limits(entries.len());
        let mut reader = slot_reader(&layout, ck, limits, 4).reading_units(u64::MAX);
        let (first, second) = issued(&mut reader);
        let unread = second.start() + 2 * IO_UNIT as u64;
        if split_first {
            let taken = split(&mut reader, second, &bytes, Some(unread));
            assert!(matches!(taken, Taken::Parked), "{taken:?}");
            assert!(!reader.waits() && reader.resume().is_none());
        }
        let job = reader.completed(first, read(&bytes, first)).job();
        reader.decode().landed(run(job.expect("unit 0's window")));
        assert_eq!(reader.waits(), split_first);
        if !split_first {
            let job = split(&mut reader, second, &bytes, Some(unread)).job();
            reader.decode().landed(run(job.expect("the split window")));
        }
        drain(&mut reader);
        assert!(reader.done());
        let unit = |at: u64| ((at - first.start()) / IO_UNIT as u64) as u32;
        let units: Vec<u32> = (unit(unread)..unit(second.end())).collect();
        (reader.finish().expect("no helper failed"), units)
    };
    let (waited, units) = load(true);
    let damage = waited.damage.as_ref().expect("the unread units");
    assert_eq!(
        (waited.pair, &damage.unread, waited.installable()),
        (Some(writer()), &units, false),
        "the unit that its own read did not return and each unit behind it that was not read"
    );
    let routed = routed_by(&waited, &hasher_of(writer()));
    assert!(!routed.is_empty() && routed.len() < entries.len());
    assert_eq!(waited, load(false).0);
}

#[test]
fn a_unit_0_read_alone_settles_the_pair_for_the_window_that_waits() {
    let (entries, layout, ck, bytes) = two_windows();
    let limits = load_limits(entries.len());
    let mut reader = slot_reader(&layout, ck, limits, 4).reading_units(u64::MAX);
    let (first, second) = issued(&mut reader);
    let parked = reader.completed(second, read(&bytes, second));
    assert!(matches!(parked, Taken::Parked), "{parked:?}");
    let job = split(&mut reader, first, &bytes, None).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    assert!(reader.waits(), "unit 0's own read decided");
    drain(&mut reader);
    assert!(reader.done());
    let load = reader.finish().expect("no helper failed");
    assert_eq!((load.pair, load.damage.is_none()), (Some(writer()), true));
    assert_eq!(routed_by(&load, &hasher_of(writer())), canonical(entries));
}

#[test]
fn a_unit_0_whose_confirming_read_fails_leaves_the_routing_to_the_reader_s_hasher_and_holds() {
    let (entries, layout, ck, mut bytes) = two_windows();
    let limits = load_limits(entries.len());
    let mut reader = slot_reader(&layout, ck, limits, 4).reading_units(u64::MAX);
    let (first, second) = issued(&mut reader);
    bytes[first.start() as usize + IO_UNIT - 1] ^= 1;
    let parked = reader.completed(second, read(&bytes, second));
    assert!(matches!(parked, Taken::Parked), "{parked:?}");
    let job = reader.completed(first, read(&bytes, first)).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    assert!(!reader.waits(), "unit 0's first read failed its check");
    assert_eq!(reader.next_read(), Some(first), "unit 0's read again");
    let job = reader.unreadable(first, UNRECOVERED_READ).job();
    reader.decode().landed(run(job.expect("unit 0's window")));
    assert!(reader.waits(), "the failed confirming read decided");
    drain(&mut reader);
    assert!(reader.done());
    let load = reader.finish().expect("no helper failed");
    let damage = load.damage.as_ref().expect("unit 0 is unread");
    assert!(damage.failed.is_empty() && damage.unread.contains(&0));
    assert!(!load.installable(), "an unread unit holds the install");
    assert_eq!(load.pair, None);
}
