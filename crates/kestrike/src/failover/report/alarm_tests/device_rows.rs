use super::controls::Step;
use super::{
    Deltas, Input, accepted, at, at_schema, catalog, controls, evaluate, report, row, with_value,
};
use crate::failover::report::{
    ENTRY_12, ENTRY_LEN, Gauge, Holdings, Phase, Reader, SCHEMA, VolumeEntry, command_errors,
};
use crate::host::link::{Message, STATUS_LEN, Status, decode, encode_status};
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};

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

/// One agent beside two owners, one of link version 13 and one of this build, as while a wave runs. Each report
/// holds an entry of either form, and one failed read and one failed write of each owner raise one ticket each, by
/// the rows of the form that the owner's own entry states. The older owner holds shard 1 and then shard 2, so that
/// an evaluator that ends its walk of a report's entries at the first guarded one loses the byte rows' ticket of
/// shard 2, and the counts rise below the largest byte value as well as onto it, where a row fires with no rise.
/// In the last two arms the owner of this build stands still and the older owner fails one write and no read, or
/// one read and no write: a reader of link version 13 that takes one command's byte for the other's loses that
/// ticket or raises the other row's. Each row's firings are held whole against what the case writes down: the
/// row, the series with its host, its shard and its volume, the report, the severity and no matched value, so
/// that a firing under another row's name, on another volume or at another severity fails the case.
///
/// The two statuses and their counts are the case's own: no owner runs a failed command here. The case shows that
/// the agent and the rows route those observations, each to one ticket, and nothing of how an owner produces them
/// or of a ticket's delivery.
#[test]
fn one_failed_read_and_one_failed_write_ticket_once_each_behind_an_owner_of_link_version_13() {
    use super::Fired;
    use crate::failover::detect::tests::clock;
    use crate::host::agent::Inputs;
    use crate::host::agent::tests::{REPORT_US, agent, reader_key, status};
    let counting = |shard: u32, (reads, writes): (u32, u32)| {
        let serving = status(shard, Phase::Serving);
        Status {
            entry: Some(VolumeEntry {
                volume: serving.volume,
                shard: serving.shard,
                tenure: serving.tenure,
                read_errors: Some(command_errors(reads.into())),
                write_errors: Some(command_errors(writes.into())),
                read_failed: Some(reads),
                write_failed: Some(writes),
                ..controls::owner()
            }),
            ..serving
        }
    };
    const SERIES: [&str; 2] = [r#"1/1/"vol-01""#, r#"1/2/"vol-02""#];
    const ROWS: [&str; 4] = [
        "read-failed-byte",
        "write-failed-byte",
        "read-failed",
        "write-failed",
    ];
    let both = |older: u32| {
        let own = 3 - older;
        [
            (ROWS[0], older),
            (ROWS[1], older),
            (ROWS[2], own),
            (ROWS[3], own),
        ]
    };
    /// The shard of the older owner, the failed reads and failed writes that shard 1 and shard 2 state on the first
    /// report and on the second, and each row that fires with the shard that it fires for, on the second report.
    type Arm<'a> = (u32, [[(u32, u32); 2]; 2], &'a [(&'a str, u32)]);
    let arms: [Arm<'_>; 6] = [
        (1, [[(3, 3); 2], [(4, 4); 2]], &both(1)),
        (1, [[(253, 253); 2], [(254, 254); 2]], &both(1)),
        (2, [[(3, 3); 2], [(4, 4); 2]], &both(2)),
        (2, [[(253, 253); 2], [(254, 254); 2]], &both(2)),
        (2, [[(3, 3); 2], [(3, 3), (3, 4)]], &[(ROWS[1], 2)]),
        (2, [[(3, 3); 2], [(3, 3), (4, 3)]], &[(ROWS[0], 2)]),
    ];
    for (older, counts, fires) in arms {
        let who = format!("link version 13 on shard {older}, counts {counts:?}");
        let (mut agent, mut reader) = (agent(), Reader::default());
        let inputs: Vec<Input> = (counts.into_iter().zip(0..))
            .map(|(counts, at)| {
                let now = at * REPORT_US;
                let statuses = [1, 2].map(|shard| match shard == older {
                    true => sent_at_version_13(&counting(shard, counts[shard as usize - 1])),
                    false => counting(shard, counts[shard as usize - 1]),
                });
                let inputs = Inputs {
                    statuses: &statuses,
                    clock: clock(now),
                    wall_us: 1 + now,
                    ..Inputs::NONE
                };
                let bytes = agent.turn(now, inputs).report.expect("a report a period");
                let report = reader.accept(&bytes, reader_key).unwrap();
                assert_eq!(report.schema, SCHEMA);
                let forms: Vec<_> = (report.entries.iter())
                    .map(|e| {
                        let (reads, writes) = (
                            (e.read_errors, e.read_failed),
                            (e.write_errors, e.write_failed),
                        );
                        (e.shard.get(), reads, writes)
                    })
                    .collect();
                let form = |shard: u32, count: u32| match shard == older {
                    true => (Some(count as u8), None),
                    false => (Some(count as u8), Some(count)),
                };
                let stated = [1, 2].map(|shard| {
                    let (reads, writes) = counts[shard as usize - 1];
                    (shard, form(shard, reads), form(shard, writes))
                });
                assert_eq!(forms, stated, "{who}");
                Input::Record {
                    at_us: at,
                    source: "report",
                    view: crate::failover::report::tests::view(&report),
                }
            })
            .collect();
        for id in ROWS {
            let fired = evaluate(&row(&catalog(), id), &inputs, Deltas::ResetAware);
            let due: Vec<Fired> = (fires.iter())
                .filter(|(row, _)| *row == id)
                .map(|&(row, shard)| Fired {
                    row: row.to_owned(),
                    series: SERIES[shard as usize - 1].to_owned(),
                    at_us: 1,
                    severity: "ticket",
                    matched: None,
                })
                .collect();
            assert_eq!(fired, due, "{id}: {who}");
        }
    }
}

/// The byte rise of one report, from 3 to 4 failed reads and failed writes, beside each thing that a view can hold
/// at the wide count's member. A byte row stands aside for a count that the wide row can read, a whole number, 0
/// among them, and for nothing else: where the member is absent, null, a flag, a text, a negative number, a
/// fraction, a list or an object, the wide row reads no count there, so the byte row tickets the failure. The
/// absent member is an arm of its own beside the null that a sealed report states: an evaluator that takes
/// whatever is not null for a known count passes the null and sets the byte row aside for a flag, and one that
/// compares with null alone would set it aside for a member that the entry does not hold. The last rise that a wide
/// count can show, onto 4,294,967,294, beside a byte count that stands at 254, is the wide row's alone: an
/// evaluator that takes the largest wide count for the value that states none fires the byte row there, which
/// reads 254, or loses the wide row's ticket.
#[test]
fn a_byte_row_stands_aside_for_a_wide_count_that_the_wide_row_can_read_and_for_nothing_else() {
    use serde_json::{Value, json};
    let steps = [3, 4].map(|count| {
        report(VolumeEntry {
            read_errors: Some(count),
            write_errors: Some(count),
            ..controls::owner()
        })
    });
    let sealed = accepted("a byte rise", &steps);
    let without = |member: &str| -> Vec<Input> {
        let mut inputs = sealed.clone();
        for input in &mut inputs {
            let Input::Record { view, .. } = input else {
                panic!("a tick among the reports");
            };
            let entry = view["entries"][0].as_object_mut().unwrap();
            assert_eq!(entry.remove(member), Some(Value::Null), "{member}");
        }
        inputs
    };
    for (byte, wide, member) in [
        ("read-failed-byte", "read-failed", "read_failed"),
        ("write-failed-byte", "write-failed", "write_failed"),
    ] {
        let field = format!("entries.{member}");
        let no_count = [
            json!(null),
            json!(false),
            json!(true),
            json!("4"),
            json!(-1),
            json!(1.5),
            json!([4]),
            json!({"count": 4}),
        ];
        let stated = no_count.iter().map(|value| {
            let inputs = with_value(&sealed, &field, value);
            (format!("{field} = {value}"), inputs)
        });
        let absent = (format!("no {field}"), without(member));
        for (who, inputs) in stated.chain([absent]) {
            assert_eq!(places(byte, "ticket", &inputs), [1], "{byte}: {who}");
            assert_eq!(places(wide, "ticket", &inputs), NEVER, "{wide}: {who}");
        }
        for count in [0, 7, 4_294_967_293_u64] {
            let inputs = with_value(&sealed, &field, &json!(count));
            assert_eq!(places(byte, "ticket", &inputs), NEVER, "{byte}: {count}");
            assert_eq!(places(wide, "ticket", &inputs), NEVER, "{wide}: {count}");
        }
    }
    let last = [4_294_967_293, 4_294_967_294].map(|wide| {
        report(VolumeEntry {
            read_errors: Some(254),
            write_errors: Some(254),
            read_failed: Some(wide),
            write_failed: Some(wide),
            ..controls::owner()
        })
    });
    let inputs = accepted("the last wide rise", &last);
    for (byte, wide) in [
        ("read-failed-byte", "read-failed"),
        ("write-failed-byte", "write-failed"),
    ] {
        let who = "the rise onto 4,294,967,294 beside a byte of 254";
        assert_eq!(places(byte, "ticket", &inputs), NEVER, "{byte}: {who}");
        assert_eq!(places(wide, "ticket", &inputs), [1], "{wide}: {who}");
    }
}

/// One step of a history of one shard of host 1, as its agent tells it.
#[derive(Clone, Copy)]
enum Told {
    /// Later reports come from this boot of the agent, which seals its first report at sequence 1 and goes on from
    /// its last sequence where it has sealed before.
    Boot(u8),
    /// A report sealed at the first number, a schema, whose entry of the tenure of the second number states the
    /// byte count of failed reads and of failed writes, and their wide count where the entry's form holds one.
    Entry(u16, u32, u8, Option<u32>),
    /// A report like `Entry` whose entry states the wide count of failed reads and of failed writes alone, and each
    /// byte count as null.
    Wide(u16, u32, u32),
    /// A report like `Entry` whose entry names the tenure and states neither count of either command.
    Silent(u16, u32),
    /// A report sealed at this schema that omits the shard's entry.
    Omitted(u16),
    /// A report of schema 12 that the agent seals and the monitor never receives: it takes a sequence of its boot
    /// and is no input.
    Lost,
}

/// The reports of `history` that the monitor accepts.
fn told(history: &[Told]) -> Vec<Input> {
    let sealed_at = |schema: u16, entries: Vec<VolumeEntry>| {
        let (host, state) = (1, Box::new(controls::host_state()));
        match schema {
            12 => Step::Former {
                host,
                state,
                entries,
            },
            SCHEMA => Step::Report {
                host,
                state,
                entries,
            },
            _ => Step::Wide {
                schema,
                host,
                state,
                entries,
            },
        }
    };
    let entry = |tenure: u32, byte: Option<u8>, wide: Option<u32>| VolumeEntry {
        tenure: Some((
            ShardGeneration::new(tenure.into()).unwrap(),
            ActivatedEpoch::new(tenure + 1).unwrap(),
        )),
        read_errors: byte,
        write_errors: byte,
        read_failed: wide,
        write_failed: wide,
        ..controls::owner()
    };
    let steps: Vec<Step> = (history.iter())
        .map(|told| match *told {
            Told::Boot(boot) => Step::Boot { host: 1, boot },
            Told::Omitted(schema) => sealed_at(schema, Vec::new()),
            Told::Lost => sealed_at(12, Vec::new()),
            Told::Silent(schema, tenure) => sealed_at(schema, vec![entry(tenure, None, None)]),
            Told::Entry(schema, tenure, byte, wide) => {
                sealed_at(schema, vec![entry(tenure, Some(byte), wide)])
            }
            Told::Wide(schema, tenure, wide) => {
                sealed_at(schema, vec![entry(tenure, None, Some(wide))])
            }
        })
        .collect();
    let reports = history.iter().filter(|told| !matches!(told, Told::Boot(_)));
    let mut sealed = accepted("a told history", &steps).into_iter();
    let received = reports.filter_map(|told| {
        let input = sealed.next().expect("each report is sealed");
        (!matches!(told, Told::Lost)).then_some(input)
    });
    received.collect()
}

/// The writer boot and the sequence of each report of `inputs`, the boot by the one byte that its nonce repeats.
fn sealed_by(inputs: &[Input]) -> Vec<(String, u64)> {
    (inputs.iter())
        .map(|input| {
            let Input::Record { view, .. } = input else {
                panic!("a tick among the reports");
            };
            let boot = view["writer"]["boot"].as_str().unwrap().to_owned();
            (boot, view["sequence"].as_u64().unwrap())
        })
        .collect()
}

/// `sealed`, a boot's byte and a sequence for each accepted report, as [`sealed_by`] prints them.
fn nonces(sealed: &[(u8, u64)]) -> Vec<(String, u64)> {
    (sealed.iter())
        .map(|&(boot, sequence)| (format!("{boot:02x}").repeat(16), sequence))
        .collect()
}

/// A history of one shard: its name, its steps, the writer boot and the sequence of each report that the monitor
/// accepts, in the order in which it receives them, and the reports, counted from 0, on which the byte rows and
/// the wide rows fire.
type History<'a> = (
    &'a str,
    &'a [Told],
    &'a [(u8, u64)],
    &'a [usize],
    &'a [usize],
);

/// Fifteen histories of one command's mark. A command of a tenure has one mark, which both rows of the command
/// read and advance: a report's reading of the command is the wide count where the entry states one and the byte
/// count otherwise, a reading above the mark raises one ticket, from the row of that reading, and moves the mark
/// there, and a byte count that is the report's reading and stands at 254 raises the byte row's ticket on each
/// such report. Each history names the writer boot and the sequence of each report that the monitor accepts, to
/// which the fixture's reports are held ahead of the firings, and the reports, counted from 0, on which the byte
/// rows and the wide rows fire, worked by hand from the failed commands that it tells. A fixture that sealed
/// every report under one boot would tell no tenure that goes on over three boots of the agent, and fails at its
/// boots before a firing is read. The case holds each row to the reports that its history lists, and says nothing
/// of a count of failed commands beyond them.
///
/// C1 and C2 are one tenure under three boots of the agent and three tenures under one boot. In C1 the wide row
/// tickets the second failure, a report then omits the entry, and the byte count that an agent of schema 12 reads
/// behind it shows no new failure: a byte row that kept its own high-water at 1 tickets that failure twice, on
/// report 5. In C2 a healthy tenure whose entries all state the wide count stands between two owners of link
/// version 13: a byte row that kept a latch over those entries gives the third owner's first failure no ticket.
///
/// R1 to R6 change the agent's build under one tenure. A failure between the last report of one agent and the
/// first of the next is ticketed by the row of the count that the next agent's entry states, over the mark that
/// the other count left (R2 and R4). A count that one row has raised is no rise for the other row on a later
/// report (R5): two rows that each kept a memory of their own lost R2's failure and ticketed R5's twice.
///
/// S1 to S7 mix reports that state the byte count alone, both counts and the wide count alone in one tenure.
///
/// - S1, one failure that a later agent's wide count shows first, and an earlier agent behind it: the wide row
///   fires on report 1. Two rows that each keep a memory of their own fire nothing, since the wide row takes the
///   1 as its first reading and the byte row reads it on an entry that is not its own to raise.
/// - S2, one failure that the byte count shows between two reports that state the wide count: the byte row fires
///   on report 1, and the wide count of 1 behind it shows nothing new. A wide row with a memory of its own still
///   holds the 0 and fires on report 2.
/// - S3, two failures, the second in an entry that states the wide count alone, then a report that omits the
///   entry and an agent of schema 12: the byte row fires on report 1 and the wide row on report 3. A byte row
///   with a memory of its own cannot read the second failure where no byte stands, and fires on report 5.
/// - S4, two failures on consecutive reports, the first in the wide count and the second in the byte count: the
///   wide row fires on report 2 and the byte row on report 3. A latch that the pair shares, or a byte row that
///   counts the first rise into its own window, loses the second.
/// - S5, a byte count that reaches 254 and stands, with the boot's third report lost, and then a wide count of
///   255: the byte row fires on the rise to 254 and on the report that reads 254 again, and the wide row on
///   report 3, whose 255 lies above the 254 that the byte could show. A lost report and a standing 254 are no
///   reading of 0.
/// - S6, one failure, and behind it a report of another boot that reads 0: the byte row fires on report 1 alone.
///   A mark that takes the last reading for the highest falls to 0 and raises the failure again on report 3.
/// - S7, one failure that the wide count shows as a rise to 254, and behind it an agent of schema 12 whose byte
///   count reads 254: the wide row fires on report 1, for the rise, and the byte row on report 2, where the byte
///   is the report's reading and stands at the value over which it can show no rise. It is the one history here
///   in which both rows fire for one command of one entry and one failure is told: the second ticket is the
///   standing count's, and the mark does not move for it.
#[test]
fn one_shown_rise_of_a_command_tickets_once_from_the_row_of_the_report_s_reading() {
    use Told::{Boot, Entry, Lost, Omitted, Wide};
    let histories: [History<'_>; 15] = [
        (
            "C1, an omitted entry behind the wide row's ticket",
            &[
                Entry(12, 1, 0, None),
                Entry(12, 1, 1, None),
                Boot(2),
                Entry(13, 1, 1, Some(1)),
                Entry(13, 1, 2, Some(2)),
                Omitted(13),
                Boot(3),
                Entry(12, 1, 2, None),
            ],
            &[(1, 1), (1, 2), (2, 1), (2, 2), (2, 3), (3, 1)],
            &[1],
            &[3],
        ),
        (
            "C2, a healthy tenure of this build between two of link version 13",
            &[
                Entry(SCHEMA, 1, 0, None),
                Entry(SCHEMA, 1, 1, None),
                Entry(SCHEMA, 3, 0, Some(0)),
                Entry(SCHEMA, 3, 0, Some(0)),
                Entry(SCHEMA, 3, 0, Some(0)),
                Entry(SCHEMA, 5, 1, None),
            ],
            &[(1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (1, 6)],
            &[1, 5],
            &[],
        ),
        (
            "R1, a later agent",
            &[
                Entry(12, 1, 0, None),
                Entry(12, 1, 1, None),
                Boot(2),
                Entry(15, 1, 1, Some(1)),
                Entry(15, 1, 2, Some(2)),
            ],
            &[(1, 1), (1, 2), (2, 1), (2, 2)],
            &[1],
            &[3],
        ),
        (
            "R2, a later agent, the failure between the two",
            &[
                Entry(12, 1, 0, None),
                Boot(2),
                Entry(15, 1, 1, Some(1)),
                Entry(15, 1, 1, Some(1)),
            ],
            &[(1, 1), (2, 1), (2, 2)],
            &[],
            &[1],
        ),
        (
            "R3, an earlier agent",
            &[
                Entry(15, 1, 0, Some(0)),
                Boot(2),
                Entry(12, 1, 0, None),
                Entry(12, 1, 1, None),
            ],
            &[(1, 1), (2, 1), (2, 2)],
            &[2],
            &[],
        ),
        (
            "R4, an earlier agent, the failure between the two",
            &[
                Entry(15, 1, 0, Some(0)),
                Boot(2),
                Entry(12, 1, 1, None),
                Entry(12, 1, 1, None),
            ],
            &[(1, 1), (2, 1), (2, 2)],
            &[1],
            &[],
        ),
        (
            "R5, an earlier agent and a later one again",
            &[
                Entry(15, 1, 0, Some(0)),
                Boot(2),
                Entry(12, 1, 0, None),
                Entry(12, 1, 1, None),
                Boot(3),
                Entry(15, 1, 1, Some(1)),
            ],
            &[(1, 1), (2, 1), (2, 2), (3, 1)],
            &[2],
            &[],
        ),
        (
            "R6, a later agent and an earlier one again",
            &[
                Entry(12, 1, 0, None),
                Entry(12, 1, 1, None),
                Boot(2),
                Entry(15, 1, 1, Some(1)),
                Boot(3),
                Entry(12, 1, 2, None),
            ],
            &[(1, 1), (1, 2), (2, 1), (3, 1)],
            &[1, 3],
            &[],
        ),
        (
            "S1, a later agent's wide count shows the failure first",
            &[
                Entry(12, 1, 0, None),
                Boot(2),
                Entry(13, 1, 1, Some(1)),
                Entry(13, 1, 1, Some(1)),
                Boot(3),
                Entry(12, 1, 1, None),
            ],
            &[(1, 1), (2, 1), (2, 2), (3, 1)],
            &[],
            &[1],
        ),
        (
            "S2, the byte count shows the failure between two wide counts",
            &[
                Entry(13, 1, 0, Some(0)),
                Boot(2),
                Entry(12, 1, 1, None),
                Boot(3),
                Entry(13, 1, 1, Some(1)),
            ],
            &[(1, 1), (2, 1), (3, 1)],
            &[1],
            &[],
        ),
        (
            "S3, the second failure stands in the wide count alone",
            &[
                Entry(12, 1, 0, None),
                Entry(12, 1, 1, None),
                Boot(2),
                Entry(13, 1, 1, Some(1)),
                Wide(13, 1, 2),
                Omitted(13),
                Boot(3),
                Entry(12, 1, 2, None),
            ],
            &[(1, 1), (1, 2), (2, 1), (2, 2), (2, 3), (3, 1)],
            &[1],
            &[3],
        ),
        (
            "S4, a failure in the wide count and the next in the byte count",
            &[
                Entry(13, 1, 0, Some(0)),
                Boot(2),
                Entry(12, 1, 0, None),
                Boot(3),
                Entry(13, 1, 1, Some(1)),
                Boot(4),
                Entry(12, 1, 2, None),
            ],
            &[(1, 1), (2, 1), (3, 1), (4, 1)],
            &[3],
            &[2],
        ),
        (
            "S5, a byte count that stands at 254 and a wide count above it",
            &[
                Entry(12, 1, 253, None),
                Entry(12, 1, 254, None),
                Lost,
                Entry(12, 1, 254, None),
                Boot(2),
                Entry(13, 1, 254, Some(255)),
                Entry(13, 1, 254, Some(255)),
            ],
            &[(1, 1), (1, 2), (1, 4), (2, 1), (2, 2)],
            &[1, 2],
            &[3],
        ),
        (
            "S6, a late report of another boot that reads 0",
            &[
                Entry(12, 1, 0, None),
                Entry(12, 1, 1, None),
                Boot(2),
                Entry(13, 1, 0, Some(0)),
                Boot(1),
                Entry(12, 1, 1, None),
            ],
            &[(1, 1), (1, 2), (2, 1), (1, 3)],
            &[1],
            &[],
        ),
        (
            "S7, a rise of the wide count to 254 and a byte count that stands there",
            &[
                Entry(13, 1, 253, Some(253)),
                Entry(13, 1, 254, Some(254)),
                Boot(2),
                Entry(12, 1, 254, None),
            ],
            &[(1, 1), (1, 2), (2, 1)],
            &[2],
            &[1],
        ),
    ];
    fire_as_listed(&histories);
}

/// Holds each history's accepted reports to the boots and sequences that it names, and then each of the four rows
/// to the reports on which the history lists it. Each row is asked by itself, the byte row ahead of the wide row
/// and then the wide row ahead of the byte row: the two rows' firings are views of one fold of the reports, so
/// the order in which the rows are asked changes neither, which an evaluator that kept a pair's mark from one
/// call to the next would not give.
fn fire_as_listed(histories: &[History<'_>]) {
    let mut wrong = Vec::new();
    for &(name, history, sealed, byte_on, wide_on) in histories {
        let inputs = told(history);
        assert_eq!(sealed_by(&inputs), nonces(sealed), "{name}");
        for (byte, wide) in [
            ("read-failed-byte", "read-failed"),
            ("write-failed-byte", "write-failed"),
        ] {
            for (id, on) in [(byte, byte_on), (wide, wide_on), (byte, byte_on)] {
                let fired = places(id, "ticket", &inputs);
                if fired != on {
                    wrong.push(format!("{name}: {id} fires on {fired:?}, not on {on:?}"));
                }
            }
        }
    }
    assert_eq!(
        wrong, [""; 0],
        "each history fires on the reports that it lists"
    );
}

/// Where the first reading of a command's mark counts from zero. It does behind a report of the same boot, one
/// sequence below, that holds no entry of the tenure: the tenure began behind that report, so the whole reading
/// is failures that the monitor has not raised, in the wide count as in the byte count. It does not behind a
/// report whose entry names the tenure and states neither count, which tells nothing of where the count stood,
/// nor behind a report that the monitor never received: the reading is then the baseline. A mark that stands is
/// the origin whatever the report ahead held. A fold that counted every first reading from zero fires on
/// report 1 of the third history and of the fourth, and one that counted from zero behind every report with no
/// entry fires on report 2 of the last.
#[test]
fn a_command_s_first_reading_counts_from_zero_only_behind_a_report_with_no_entry_of_its_tenure() {
    use Told::{Entry, Lost, Omitted, Silent};
    let histories: [History<'_>; 5] = [
        (
            "a byte count behind a report with no entry of the tenure",
            &[Omitted(12), Entry(12, 1, 1, None), Entry(12, 1, 1, None)],
            &[(1, 1), (1, 2), (1, 3)],
            &[1],
            &[],
        ),
        (
            "a wide count behind a report with no entry of the tenure",
            &[Omitted(13), Entry(13, 1, 1, Some(1))],
            &[(1, 1), (1, 2)],
            &[],
            &[1],
        ),
        (
            "a report ahead whose entry of the tenure states neither count",
            &[Silent(12, 1), Entry(12, 1, 1, None), Entry(12, 1, 2, None)],
            &[(1, 1), (1, 2), (1, 3)],
            &[2],
            &[],
        ),
        (
            "a report ahead that the monitor never received",
            &[
                Omitted(12),
                Lost,
                Entry(12, 1, 1, None),
                Entry(12, 1, 2, None),
            ],
            &[(1, 1), (1, 3), (1, 4)],
            &[2],
            &[],
        ),
        (
            "a mark that stands, behind a report with no entry of the tenure",
            &[
                Entry(12, 1, 1, None),
                Omitted(12),
                Entry(12, 1, 1, None),
                Entry(12, 1, 2, None),
            ],
            &[(1, 1), (1, 2), (1, 3), (1, 4)],
            &[3],
            &[],
        ),
    ];
    fire_as_listed(&histories);
}

/// An entry with no activated tenure, one that names no tenure or one at epoch 0, has no mark: its counts show no
/// rise, whatever they read on later reports, as a `delta` row forms no series from such an entry. The count is
/// still the report's reading, so its row fires on each report that reads the count's largest value, as on the
/// base branch. A fold that dropped such an entry loses those tickets, and one that kept a mark for it fires on
/// the rise from 3 to 4.
#[test]
fn an_entry_with_no_activated_tenure_has_no_mark_and_fires_at_its_count_s_largest_value_alone() {
    const MOST: u32 = 4_294_967_294;
    let zero = (
        ShardGeneration::new(1).unwrap(),
        ActivatedEpoch::new(0).unwrap(),
    );
    for tenure in [None, Some(zero)] {
        let bytes = [3, 4, 254, 254].map(|count| {
            report(VolumeEntry {
                tenure,
                read_errors: Some(count),
                write_errors: Some(count),
                ..controls::owner()
            })
        });
        let wides = [3, 4, MOST, MOST].map(|count| {
            report(VolumeEntry {
                tenure,
                read_failed: Some(count),
                write_failed: Some(count),
                ..controls::owner()
            })
        });
        let bytes = accepted("byte counts of no tenure", &bytes);
        let wides = accepted("wide counts of no tenure", &wides);
        for (byte, wide) in [
            ("read-failed-byte", "read-failed"),
            ("write-failed-byte", "write-failed"),
        ] {
            assert_eq!(places(byte, "ticket", &bytes), [2, 3], "{byte}: {tenure:?}");
            assert_eq!(places(wide, "ticket", &bytes), NEVER, "{wide}: {tenure:?}");
            assert_eq!(places(wide, "ticket", &wides), [2, 3], "{wide}: {tenure:?}");
            assert_eq!(places(byte, "ticket", &wides), NEVER, "{byte}: {tenure:?}");
        }
    }
}

/// The three states of one command's mark, by what each reading shows: nothing for a first reading, which is the
/// baseline, unless the report ahead held no entry of the tenure, where the whole reading is the rise; a rise for
/// a reading above the mark and for no other; and nothing over a floor, a first reading at the count's largest
/// value, until a reading below that value and no lower than the floor anchors the mark. Each list gives the
/// readings of one key as the count, whether it stands at its largest value and whether its report counts from
/// zero, and beside each whether it shows a rise, worked by hand. A mark that fell to a lower reading would show
/// the 1 of the fourth list twice, and a floor that took a lower reading for its origin would show a rise on
/// the last reading of the sixth.
#[test]
fn a_command_s_mark_shows_a_rise_above_its_highest_reading_and_none_over_a_floor() {
    use super::CommandLedger;
    type Readings<'a> = &'a [((u64, bool, bool), bool)];
    let lists: [(&str, Readings<'_>); 8] = [
        (
            "a baseline and a rise",
            &[((3, false, false), false), ((4, false, false), true)],
        ),
        (
            "a first reading that counts from zero",
            &[((3, false, true), true), ((3, false, false), false)],
        ),
        (
            "a first zero that counts from zero",
            &[((0, false, true), false)],
        ),
        (
            "a lower reading behind a rise",
            &[
                ((0, false, false), false),
                ((1, false, false), true),
                ((0, false, false), false),
                ((1, false, false), false),
                ((2, false, false), true),
            ],
        ),
        (
            "a floor, then an anchor, then a rise",
            &[
                ((254, true, false), false),
                ((254, true, false), false),
                ((300, false, false), false),
                ((300, false, false), false),
                ((301, false, false), true),
            ],
        ),
        (
            "a lower reading behind a floor",
            &[
                ((254, true, false), false),
                ((0, false, false), false),
                ((254, true, false), false),
                ((1, false, false), false),
            ],
        ),
        (
            "a largest value behind an anchor",
            &[
                ((253, false, false), false),
                ((254, true, false), true),
                ((254, true, false), false),
                ((255, false, false), true),
            ],
        ),
        (
            "a mark that stands counts from zero no more",
            &[((5, false, false), false), ((5, false, true), false)],
        ),
    ];
    for (name, readings) in lists {
        let mut ledger = CommandLedger::default();
        let shown: Vec<bool> = (readings.iter())
            .map(|&((count, capped, unseen), _)| {
                ledger.observe("a key".to_owned(), count, capped, unseen)
            })
            .collect();
        let due: Vec<bool> = readings.iter().map(|&(_, rose)| rose).collect();
        assert_eq!(shown, due, "{name}");
    }
    let mut ledger = CommandLedger::default();
    let apart = [("one tenure", 4), ("another tenure", 7), ("one tenure", 5)];
    let shown = apart.map(|(key, count)| ledger.observe(key.to_owned(), count, false, false));
    assert_eq!(shown, [false, false, true], "each key holds its own mark");
}

/// A byte row looks at the wide count of its own command alone: an entry that states one wide count and not the
/// other raises the wide row for the one and the byte row for the other. The rise from 3 tells a row that hears a
/// rise from one that hears the largest byte value alone. Each accepted report is held to the schema that the
/// step names and to what its entry holds at each wide count's member, the count or a null that stands there,
/// ahead of the firings: a matrix that sealed this build's schema four times would show nothing of the three
/// others, and a view that left a member out where the entry states no count would pass for one that states it
/// as null.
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
                let who = format!(
                    "schema {schema} from {from}, wide reads {reads}, wide writes {writes}"
                );
                for (input, count) in inputs.iter().zip([from, from + 1]) {
                    let Input::Record { view, .. } = input else {
                        panic!("a tick among the reports: {who}");
                    };
                    let wide = |stated: bool| match stated {
                        true => serde_json::json!(count),
                        false => serde_json::Value::Null,
                    };
                    let entry = &view["entries"][0];
                    let told = (
                        view["schema"].as_u64(),
                        entry.get("read_failed"),
                        entry.get("write_failed"),
                    );
                    let (read, write) = (wide(reads), wide(writes));
                    let sealed = (Some(u64::from(schema)), Some(&read), Some(&write));
                    assert_eq!(told, sealed, "{who}");
                }
                for (stated, byte, wide) in [
                    (reads, "read-failed-byte", "read-failed"),
                    (writes, "write-failed-byte", "write-failed"),
                ] {
                    let (fires, silent) = if stated { (wide, byte) } else { (byte, wide) };
                    assert_eq!(places(fires, "ticket", &inputs), [1], "{fires}: {who}");
                    assert_eq!(places(silent, "ticket", &inputs), NEVER, "{silent}: {who}");
                }
            }
        }
    }
}

/// A wide row of a command's pair holds no latch: it fires on each report whose count shows a rise, a rise on the
/// report behind a rise among them, and on each report that reads the count's largest value, a first reading
/// among them, where the count can show no rise. It stays silent on a count that stands below that value and on
/// a count that a report does not state. A row that fired on the first of consecutive rises alone would leave
/// out report 2 of the second history.
#[test]
fn a_wide_row_fires_on_each_rise_and_on_each_report_at_its_count_s_largest_value() {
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
        assert_eq!(on(&[0, 1, 2, 2, 3]), [1, 2, 4], "{id}");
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
