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

/// One agent beside two owners, shard 1's of link version 13 and shard 2's of this build, as while a wave runs. Each
/// report holds an entry of either form, and one failed read and one failed write of each owner raise one ticket
/// each, by the rows of the form that the owner's own entry states.
#[test]
fn one_failed_read_and_one_failed_write_ticket_once_each_behind_an_owner_of_link_version_13() {
    use crate::failover::detect::tests::clock;
    use crate::host::agent::Inputs;
    use crate::host::agent::tests::{REPORT_US, agent, reader_key, status};
    let counting = |shard: u32, count: u32| {
        let serving = status(shard, Phase::Serving);
        Status {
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
        }
    };
    let (mut agent, mut reader) = (agent(), Reader::default());
    let inputs: Vec<Input> = ([253, 254].into_iter().zip(0..))
        .map(|(count, at)| {
            let now = at * REPORT_US;
            let inputs = Inputs {
                statuses: &[sent_at_version_13(&counting(1, count)), counting(2, count)],
                clock: clock(now),
                wall_us: 1 + now,
                ..Inputs::NONE
            };
            let bytes = agent.turn(now, inputs).report.expect("a report a period");
            let report = reader.accept(&bytes, reader_key).unwrap();
            assert_eq!(report.schema, SCHEMA);
            let byte = Some(count as u8);
            let forms: Vec<_> = (report.entries.iter())
                .map(|e| {
                    let (reads, writes) = (
                        (e.read_errors, e.read_failed),
                        (e.write_errors, e.write_failed),
                    );
                    (e.shard.get(), reads, writes)
                })
                .collect();
            let (older, own) = ((byte, None), (byte, Some(count)));
            assert_eq!(forms, [(1, older, older), (2, own, own)]);
            Input::Record {
                at_us: at,
                source: "report",
                view: crate::failover::report::tests::view(&report),
            }
        })
        .collect();
    for (id, shard) in [
        ("read-failed-byte", "1"),
        ("write-failed-byte", "1"),
        ("read-failed", "2"),
        ("write-failed", "2"),
    ] {
        let fired = evaluate(&row(&catalog(), id), &inputs, Deltas::ResetAware);
        let on: Vec<_> = (fired.iter())
            .map(|fired| (fired.series.split('/').nth(1).unwrap(), fired.at_us))
            .collect();
        assert_eq!(on, [(shard, 1)], "{id}");
    }
}

/// A byte row looks at the wide count of its own command alone: an entry that states one wide count and not the
/// other raises the wide row for the one and the byte row for the other. The rise from 3 tells a row that hears a
/// rise from one that hears the largest byte value alone.
#[test]
fn a_byte_row_is_set_aside_by_its_own_wide_count_alone_at_each_schema_that_can_state_one() {
    for schema in [13, 14, 15, 16] {
        for from in [3, 253] {
            for (reads, writes) in [(false, false), (false, true), (true, false), (true, true)] {
                let steps = [from, from + 1].map(|count: u32| {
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
                    let who = format!(
                        "schema {schema} from {from}, wide reads {reads}, wide writes {writes}"
                    );
                    assert_eq!(places(fires, "ticket", &inputs), [1], "{fires}: {who}");
                    assert_eq!(places(silent, "ticket", &inputs), NEVER, "{silent}: {who}");
                }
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
