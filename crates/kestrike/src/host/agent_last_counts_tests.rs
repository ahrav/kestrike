//! The next sealed report carries the ended tenure's entry once when its final status raises `read_defects`,
//! `absent_pairs` or `holds_refused` above the last reported count.

use super::*;
use crate::failover::report::alarm_tests::controls::Step;
use crate::failover::report::alarm_tests::{catalog, firing_times, row};
use crate::failover::report::command_errors;

const S: u64 = 1_000_000;
const PERIOD: u64 = 10 * S;
const NONE: [u64; 4] = [0; 4];

type Named = Option<(ShardGeneration, ActivatedEpoch)>;
type Sealed = (Vec<Option<(Named, [u64; 4])>>, Vec<u64>, Vec<u64>);

fn counting(pid: u32, epoch: u32, [writes, holds, defects, pairs]: [u64; 4]) -> Status {
    let serving = reporting_status(1);
    let tenure = Some((
        ShardGeneration::new(3).unwrap(),
        ActivatedEpoch::new(epoch).unwrap(),
    ));
    let (pid, incarnation) = run(pid);
    Status {
        pid,
        incarnation,
        tenure,
        entry: serving.entry.map(|entry| VolumeEntry {
            tenure,
            write_failed: u32::try_from(writes).ok(),
            write_errors: Some(command_errors(writes)),
            holds_refused: u32::try_from(holds).ok(),
            read_defects: Some(defects),
            absent_pairs: Some(pairs),
            ..entry
        }),
        ..serving
    }
}

fn sealed(early: [u64; 4], last: [u64; 4], id: &str) -> Sealed {
    let records = [record(1, OWN, None)];
    let placement = placement();
    let listed = directory(1, &placement);
    let mut agent = agent_reporting_each(PERIOD);
    let mut reader = Reader::default();
    let (mut entries, mut steps) = (Vec::new(), Vec::new());
    let volume = counting(1, 4, NONE).volume;
    for second in 0..55 {
        let statuses = match second {
            0..=14 => vec![counting(1, 4, NONE)],
            15..=20 => vec![counting(1, 4, early)],
            21 => vec![counting(1, 4, last)],
            22 => vec![Status::idle(
                Shard::new(1).unwrap(),
                volume,
                run(2),
                Phase::Starting,
            )],
            34.. => vec![counting(2, 6, NONE)],
            _ => vec![],
        };
        let now = second * S;
        let inputs = Inputs {
            statuses: &statuses,
            sync: (second == 0).then_some(Synced {
                records: &records,
                directory: &listed,
            }),
            clock: clock(now),
            ..Inputs::NONE
        };
        let Some(bytes) = agent.turn(now, inputs).report else {
            continue;
        };
        let report = reader.accept(&bytes, reader_key).expect("a sealed report");
        let entry = report.entries.iter().find(|entry| entry.volume == volume);
        let counts = |entry: &VolumeEntry| {
            let wide = |count: Option<u32>| count.map_or(0, u64::from);
            let (writes, holds) = (wide(entry.write_failed), wide(entry.holds_refused));
            let (defects, pairs) = (entry.read_defects, entry.absent_pairs);
            let counts = [writes, holds, defects.unwrap_or(0), pairs.unwrap_or(0)];
            (entry.tenure, counts)
        };
        entries.push(entry.map(counts));
        steps.push(Step::Report {
            host: OWN,
            state: Box::new(report.host),
            entries: report.entries,
        });
    }
    let (fired, received) = firing_times(&row(&catalog(), id), &steps);
    (entries, fired, received)
}

#[test]
fn a_final_status_that_raises_a_kept_count_reaches_the_next_report() {
    let ended = counting(1, 4, NONE).tenure;
    let next = counting(2, 6, NONE).tenure;
    let failed = [1, 0, 0, 0];
    let cases = [
        ("read-defect", NONE, [0, 0, 1, 0]),
        ("absent-pair", NONE, [0, 0, 0, 1]),
        ("holds-refused", failed, [1, 1, 0, 0]),
    ];
    for (id, early, last) in cases {
        let (entries, fired, received) = sealed(early, last, id);
        let still = Some((ended, NONE));
        let after = Some((next, NONE));
        let expected = [
            still,
            still,
            Some((ended, early)),
            Some((ended, last)),
            after,
            after,
        ];
        assert_eq!(entries, expected, "{id}");
        assert_eq!(fired, [received[3]], "{id}");
    }
    let (entries, fired, _) = sealed(failed, failed, "holds-refused");
    assert_eq!(
        entries[2],
        Some((ended, failed)),
        "a failed write sealed at 20 s"
    );
    assert_eq!(entries[3], None, "a final status with no new count");
    assert_eq!(fired, [0u64; 0], "a final status with no new count");
}
