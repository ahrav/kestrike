use super::controls::Step;
use super::{Deltas, Input, accepted, at, at_schema, catalog, controls, evaluate, report, row};
use crate::failover::report::{
    ENTRY_12, ENTRY_LEN, Gauge, Holdings, Phase, Reader, SCHEMA, VolumeEntry, command_errors,
};
use crate::host::link::{Message, STATUS_LEN, Status, decode, encode_status};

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

/// `status` as this build's agent reads it from an owner that writes link version 13, whose entry states each count
/// of failed commands in one byte alone.
fn sent_at_version_13(status: &Status) -> Status {
    let mut sent = [0; STATUS_LEN];
    encode_status(status, &mut sent).unwrap();
    let entry = status.entry.unwrap().encode_as::<ENTRY_12>().unwrap();
    let (head, frames) = (STATUS_LEN - ENTRY_LEN - 8, STATUS_LEN - 8);
    let mut bytes = [&sent[..head], &entry, &sent[frames..]].concat();
    bytes[..2].copy_from_slice(&13_u16.to_be_bytes());
    match decode(&bytes) {
        Ok(Message::Status(read)) => *read,
        other => panic!("a status of link version 13 reads: {other:?}"),
    }
}

/// The host's agent and its owners are of two builds while a wave runs. One failed read and one failed write raise
/// one ticket each, whichever of the two forms the owner's build states its counts in.
#[test]
fn one_failed_read_and_one_failed_write_ticket_once_each_behind_an_owner_of_link_version_13() {
    use crate::failover::detect::tests::clock;
    use crate::host::agent::Inputs;
    use crate::host::agent::tests::{REPORT_US, agent, reader_key, status};
    let serving = status(1, Phase::Serving);
    let counting = |count: u32| Status {
        entry: Some(VolumeEntry {
            volume: serving.volume,
            shard: serving.shard,
            tenure: serving.tenure,
            read_errors: Some(command_errors(count.into())),
            write_errors: Some(command_errors(count.into())),
            read_failed: Some(count),
            write_failed: Some(count),
            ..controls::owner()
        }),
        ..serving
    };
    let sealed = |sent: fn(&Status) -> Status, wide: bool| -> Vec<Input> {
        let (mut agent, mut reader) = (agent(), Reader::default());
        ([253, 254].into_iter().zip(0..))
            .map(|(count, at)| {
                let now = at * REPORT_US;
                let inputs = Inputs {
                    statuses: &[sent(&counting(count))],
                    clock: clock(now),
                    wall_us: 1 + now,
                    ..Inputs::NONE
                };
                let bytes = agent.turn(now, inputs).report.expect("a report a period");
                let report = reader.accept(&bytes, reader_key).unwrap();
                let [entry] = report.entries[..] else {
                    panic!("one owner's entry: {:?}", report.entries);
                };
                let stated = wide.then_some(count);
                assert_eq!(report.schema, SCHEMA);
                assert_eq!((entry.read_failed, entry.write_failed), (stated, stated));
                let byte = Some(count as u8);
                assert_eq!((entry.read_errors, entry.write_errors), (byte, byte));
                Input::Record {
                    at_us: at,
                    source: "report",
                    view: crate::failover::report::tests::view(&report),
                }
            })
            .collect()
    };
    let (older, own) = (
        sealed(sent_at_version_13, false),
        sealed(|status| *status, true),
    );
    for (byte, wide) in [
        ("read-failed-byte", "read-failed"),
        ("write-failed-byte", "write-failed"),
    ] {
        assert_eq!(places(byte, "ticket", &older), [1], "{byte}");
        assert_eq!(places(wide, "ticket", &older), NEVER, "{wide}");
        assert_eq!(places(wide, "ticket", &own), [1], "{wide}");
        assert_eq!(places(byte, "ticket", &own), NEVER, "{byte}");
    }
}

/// A byte row looks at the wide count of its own command alone: an entry that states one wide count and not the
/// other raises the wide row for the one and the byte row for the other.
#[test]
fn a_byte_row_is_set_aside_by_its_own_wide_count_alone_at_each_schema_that_can_state_one() {
    for schema in [13, 14, 15, 16] {
        for (reads, writes) in [(false, false), (false, true), (true, false), (true, true)] {
            let steps = [253, 254].map(|count: u32| {
                let entry = VolumeEntry {
                    read_errors: Some(command_errors(count.into())),
                    write_errors: Some(command_errors(count.into())),
                    read_failed: reads.then_some(count),
                    write_failed: writes.then_some(count),
                    ..controls::owner()
                };
                at_schema(schema, entry)
            });
            let inputs = accepted("one form or both", &steps);
            for (stated, byte, wide) in [
                (reads, "read-failed-byte", "read-failed"),
                (writes, "write-failed-byte", "write-failed"),
            ] {
                let (fires, silent) = if stated { (wide, byte) } else { (byte, wide) };
                let who = format!("schema {schema}, wide reads {reads}, wide writes {writes}");
                assert_eq!(places(fires, "ticket", &inputs), [1], "{fires}: {who}");
                assert_eq!(places(silent, "ticket", &inputs), NEVER, "{silent}: {who}");
            }
        }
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
