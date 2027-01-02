use super::controls::Step;
use super::{Deltas, Input, accepted, at, catalog, controls, evaluate, report, row};
use crate::failover::report::{Gauge, Holdings, VolumeEntry};

const NEVER: [usize; 0] = [];

fn places(id: &str, severity: &str, inputs: &[Input]) -> Vec<usize> {
    let fired = evaluate(&row(&catalog(), id), inputs, Deltas::ResetAware);
    (fired.iter())
        .map(|fired| {
            assert_eq!(fired.severity, severity, "{id}");
            let raised = |input: &Input| at(input) == fired.at_us;
            inputs.iter().position(raised).unwrap()
        })
        .collect()
}

#[test]
fn one_rise_on_a_report_of_schema_12_fires_the_byte_row_and_no_wide_row() {
    let steps = [0, 1].map(|count| Step::Former {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: vec![VolumeEntry {
            read_errors: Some(count),
            write_errors: Some(count),
            ..controls::owner()
        }],
    });
    let inputs = accepted("one rise", &steps);
    for (byte, wide) in [
        ("read-failed-byte", "read-failed"),
        ("write-failed-byte", "write-failed"),
    ] {
        assert_eq!(places(byte, "ticket", &inputs), [1], "{byte}");
        assert_eq!(places(wide, "ticket", &inputs), NEVER, "{wide}");
    }
}

#[test]
fn a_wide_row_fires_on_the_first_of_consecutive_rises_and_on_each_report_at_its_count_s_largest_value()
 {
    const MOST: u32 = 4_294_967_294;
    let states = |counts: &[Option<u32>]| {
        let steps: Vec<Step> = (counts.iter())
            .map(|&count| {
                report(VolumeEntry {
                    read_failed: count,
                    write_failed: count,
                    ..controls::owner()
                })
            })
            .collect();
        accepted("wide counts", &steps)
    };
    for id in ["read-failed", "write-failed"] {
        let on = |counts: &[u32]| {
            let counts: Vec<Option<u32>> = counts.iter().copied().map(Some).collect();
            places(id, "ticket", &states(&counts))
        };
        assert_eq!(on(&[0, 1, 1]), [1], "{id}");
        assert_eq!(on(&[0, 1, 2, 2, 3]), [1, 4], "{id}");
        assert_eq!(on(&[253, 254, 254, 254]), [1], "{id}");
        assert_eq!(on(&[MOST - 1; 3]), NEVER, "{id}");
        assert_eq!(on(&[MOST - 1, MOST, MOST]), [1, 2], "{id}");
        assert_eq!(on(&[MOST]), [0], "{id}");
        let unknown = states(&[Some(0), None, None]);
        assert_eq!(places(id, "ticket", &unknown), NEVER, "{id}");
    }
}

#[test]
fn a_failed_write_whose_extent_the_hold_set_took_pages_nobody() {
    let steps = [0, 1].map(|count| {
        report(VolumeEntry {
            write_failed: Some(count),
            holds_refused: Some(0),
            ..controls::owner()
        })
    });
    let inputs = accepted("a held extent", &steps);
    assert_eq!(places("write-failed", "ticket", &inputs), [1]);
    assert_eq!(places("holds-refused", "page", &inputs), NEVER);
}

#[test]
fn the_slot_bound_row_fires_on_the_third_report_of_a_run_and_a_report_off_either_bound_ends_the_run()
 {
    let bound = Holdings {
        members: Some(131_008),
        free_slots: Some(64),
        free_units: Gauge::known(100_000, 1_000_000),
        slots_floor: Some(true),
    };
    let on = |held: &[Holdings]| {
        let steps: Vec<Step> = (held.iter())
            .map(|&holdings| {
                report(VolumeEntry {
                    holdings,
                    ..controls::owner()
                })
            })
            .collect();
        places("volume-slot-bound", "ticket", &accepted("holdings", &steps))
    };
    assert_eq!(on(&[bound; 2]), NEVER);
    assert_eq!(on(&[bound; 9]), [2]);
    let floor = |slots_floor| Holdings {
        slots_floor,
        ..bound
    };
    let units = |free_units| Holdings {
        free_units,
        ..bound
    };
    let roomy = Holdings {
        slots_floor: Some(false),
        ..units(Gauge::known(900_000, 1_000_000))
    };
    for off in [
        roomy,
        floor(Some(false)),
        floor(None),
        units(Gauge::known(99_999, 1_000_000)),
        units(Gauge::Unavailable),
    ] {
        assert_eq!(on(&[off; 9]), NEVER, "{off:?}");
        assert_eq!(on(&[bound, bound, off, bound, bound]), NEVER, "{off:?}");
        let again = [bound, bound, bound, off, bound, bound, bound];
        assert_eq!(on(&again), [2, 6], "{off:?}");
    }
}

/// An owner on link version 13 states each count of failed commands as its one byte, and this build's agent seals
/// that entry into a report of schema 16 with the byte and no wide count. The byte rows hold every report of
/// schema 13 to 16 and the wide rows read a count that such an entry leaves null, so a rise of the byte there
/// fires none of the four. The same two views under schema 12 fire each byte row at the rise, which shows that the
/// report's schema alone keeps the byte rows quiet.
#[test]
fn a_known_byte_count_under_a_report_of_schema_16_raises_no_ticket() {
    use crate::failover::detect::tests::clock;
    use crate::failover::report::tests::{bare, view};
    use crate::failover::report::{ENTRY_12, ENTRY_LEN, Phase, Reader, RecordedRole};
    use crate::host::agent::tests::{
        OWN, REPORT_US, agent, directory, placement, reader_key, record, status,
    };
    use crate::host::agent::{Inputs, Synced};
    use crate::host::link::{Message, STATUS_LEN, Status, decode, encode_status};

    let sent_at_version_13 = |[read, write]: [u8; 2]| {
        let serving = status(1, Phase::Serving);
        let entry = VolumeEntry {
            volume: serving.volume,
            shard: serving.shard,
            tenure: serving.tenure,
            read_errors: Some(read),
            write_errors: Some(write),
            ..bare("vol-0", RecordedRole::Owner)
        };
        let stated = Status {
            entry: Some(entry),
            ..serving
        };
        let mut sealed = [0; STATUS_LEN];
        assert_eq!(encode_status(&stated, &mut sealed), Ok(STATUS_LEN));
        let (head, frames) = (STATUS_LEN - ENTRY_LEN - 8, STATUS_LEN - 8);
        let entry = entry.encode_as::<ENTRY_12>().unwrap();
        let mut frame = [&sealed[..head], &entry[..], &sealed[frames..]].concat();
        frame[..2].copy_from_slice(&13u16.to_be_bytes());
        match decode(&frame) {
            Ok(Message::Status(read)) => *read,
            other => panic!("the link reads a status of version 13: {other:?}"),
        }
    };
    let records = [record(1, OWN, Some(11))];
    let placement = placement();
    let mut agent = agent();
    let mut reader = Reader::default();
    let (mut states, mut inputs) = (Vec::new(), Vec::new());
    for (at, counts) in [[1, 3], [2, 4]].into_iter().enumerate() {
        let now = at as u64 * REPORT_US;
        let out = agent.turn(
            now,
            Inputs {
                statuses: &[sent_at_version_13(counts)],
                sync: (at == 0).then_some(Synced {
                    records: &records,
                    directory: &directory(1, &placement),
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        let report = out.report.as_ref().expect("a report each period");
        let report = reader.accept(report, reader_key).unwrap();
        let [entry] = &report.entries[..] else {
            panic!("one entry: {:?}", report.entries);
        };
        let read = (entry.read_errors, entry.read_failed);
        states.push((report.schema, read, entry.write_errors, entry.write_failed));
        inputs.push(Input::Record {
            at_us: 1_000_000 * (at as u64 + 1),
            source: "report",
            view: view(&report),
        });
    }
    assert_eq!(
        states,
        [
            (16, (Some(1), None), Some(3), None),
            (16, (Some(2), None), Some(4), None),
        ]
    );
    for id in [
        "read-failed",
        "write-failed",
        "read-failed-byte",
        "write-failed-byte",
    ] {
        assert_eq!(places(id, "ticket", &inputs), NEVER, "{id}");
    }
    for input in &mut inputs {
        let Input::Record { view, .. } = input else {
            unreachable!("each input is a report")
        };
        view["schema"] = 12.into();
    }
    for (byte, wide) in [
        ("read-failed-byte", "read-failed"),
        ("write-failed-byte", "write-failed"),
    ] {
        let fired = places(byte, "ticket", &inputs);
        assert_eq!(
            fired,
            [1],
            "control: the same rise under schema 12 fires the byte row {byte}"
        );
        assert_eq!(places(wide, "ticket", &inputs), NEVER, "{wide}");
    }
}
