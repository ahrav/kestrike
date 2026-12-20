//! Probe cases for objects whose header and payload fit one unit.

use super::*;
use crate::storage::device::sim::{Captured, SimControl};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Commands {
    count: u64,
    bytes: u64,
}

/// `taken` reports the count and total bytes of accepted `operation` commands whose device ranges start at or beyond byte `prefix`. It clears the capture for the next measurement.
fn taken(control: &SimControl, operation: Operation, prefix: u64) -> Commands {
    let capture = control.capture();
    assert!(!capture.overflow, "the capture's bound");
    control.clear_capture();
    let mut commands = Commands { count: 0, bytes: 0 };
    for event in capture.events {
        let Captured::Submitted {
            operation: seen,
            device,
            ..
        } = event
        else {
            continue;
        };
        if seen == operation && device.start() >= prefix {
            commands.count += 1;
            commands.bytes += device.end() - device.start();
        }
    }
    commands
}

/// `sized` loads `keys` objects with `body`-byte payloads into an empty pool, then reads each once. It reports command counts and total device bytes separately for payload writes during the load and payload reads during the gets.
fn sized(body: usize, keys: u64, record: Option<&str>) -> (Commands, Commands) {
    let classes = vec![Class { metadata: 0, body }];
    let shape = shaped(span(keys, &classes), keys, classes.clone(), record);
    let prefix = shape.layout().expect("a layout").units * IO_UNIT as u64;
    let rows = |op: Op| -> Vec<Row> {
        (0..keys)
            .map(|key| Row {
                offset_us: None,
                request: request(op, key, 1),
            })
            .collect()
    };
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    super::super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let control = rig.control().cloned().expect("an attached disk");
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    control.clear_capture();
    looped(&mut ops, &rows(Op::Fill), &classes, "load", Outcome::Acked);
    let writes = taken(&control, Operation::Write, prefix);
    looped(&mut ops, &rows(Op::Get), &classes, "gets", Outcome::Hit);
    (writes, taken(&control, Operation::Read, prefix))
}

const BODIES: [usize; 14] = [
    1, 8, 41, 87, 300, 396, 397, 640, 809, 2000, 3980, 3981, 6432, 8076,
];

#[test]
fn outside_probe_prints_the_device_bytes_of_objects_under_the_unit() {
    if !asked() {
        return;
    }
    let keys = number("OUTSIDE_UNDER_KEYS", 64);
    for (name, record) in [("cell", None), ("buf256k", Some(WIDE))] {
        for body in BODIES {
            let (writes, reads) = sized(body, keys, record);
            println!(
                "UNDER shape={name} body={body} keys={keys} charged={} write_commands={} write_bytes={} read_commands={} read_bytes={}",
                device_bytes(&Class { metadata: 0, body }),
                writes.count,
                writes.bytes,
                reads.count,
                reads.bytes,
            );
        }
    }
}

#[test]
fn outside_probe_prints_the_plan_of_a_disk_of_objects_under_the_unit() {
    if !asked() {
        return;
    }
    let bytes = number("OUTSIDE_UNDER_DISK", 998_579_896_320);
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    for body in [87, 3900] {
        let classes = vec![Class { metadata: 0, body }];
        for millions in [53, 106, 160, 212, 227, 244] {
            let what = format!("body={body} disk=flash930");
            charge_line(&what, bytes, millions * 1_000_000, &classes);
        }
    }
    BUDGET.with(|budget| budget.set(None));
    GUARD.with(|guard| guard.set(None));
}

#[test]
fn an_object_of_one_to_3980_bytes_is_written_as_one_unit_and_read_as_its_sectors() {
    let keys = 16;
    for (body, written, read) in [
        (1, 4096, 512),
        (396, 4096, 512),
        (397, 4096, 1024),
        (3980, 4096, 4096),
        (3981, 8192, 4608),
    ] {
        let (writes, reads) = sized(body, keys, None);
        let of = |bytes: u64| Commands {
            count: keys,
            bytes: keys * bytes,
        };
        assert_eq!((writes, reads), (of(written), of(read)), "body {body}");
    }
}
