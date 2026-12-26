use super::*;
use crate::host::link::StatusCell;

#[test]
fn the_latch_of_a_second_hold_carried_by_its_successor_stands_for_the_restart_grace() {
    let records = [record(1, OWN, Some(11))];
    let (period, grace) = (REPORT_US, RESTART_GRACE_US);
    let mut agent = synced(&records, &[held_final(&records[0], run(7))]);
    let second_start = starting_behind(&records[0], 8, Some(Ended::Held));
    assert_eq!(
        held_entries(&mut agent, period, &[second_start]),
        1,
        "the first hold's latch is carried by its successor's first status"
    );
    let ended = period + grace + period;
    assert_eq!(
        held_entries(&mut agent, ended, &[]),
        0,
        "the first latch ends past the restart grace"
    );
    let latched = ended + period;
    let second = held_final(&records[0], run(8));
    assert_eq!(
        held_entries(&mut agent, latched, &[second]),
        1,
        "the second hold's final status latches"
    );
    let carried = latched + period;
    let third_start = starting_behind(&records[0], 9, Some(Ended::Held));
    assert_eq!(
        held_entries(&mut agent, carried, &[third_start]),
        1,
        "the second latch is carried from this turn"
    );
    assert_eq!(
        held_entries(&mut agent, carried + grace / 2, &[third_start]),
        1,
        "half a grace behind its own carry the second latch stands"
    );
    assert_eq!(
        held_entries(&mut agent, carried + grace, &[]),
        1,
        "one grace behind its own carry the second latch stands"
    );
    assert_eq!(
        held_entries(&mut agent, carried + grace + period, &[]),
        0,
        "past the grace the second latch ends"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Starting,
    Refused,
    Unrefused,
    Successor,
    Take,
}

const STEPS: [Step; 5] = [
    Step::Starting,
    Step::Refused,
    Step::Unrefused,
    Step::Successor,
    Step::Take,
];

#[derive(Default)]
struct Slots {
    first: Option<Status>,
    second: Option<Status>,
}

impl Slots {
    fn publish(&mut self, status: Status, own_slot: bool) {
        if own_slot {
            self.second = Some(status);
            return;
        }
        if (self.second).is_some_and(|waiting| waiting.incarnation < status.incarnation) {
            self.second = None;
        }
        self.first = Some(status);
    }

    fn take(&mut self) -> Option<Status> {
        self.first.take().or_else(|| self.second.take())
    }

    fn waiting(&self) -> bool {
        self.first.is_some() || self.second.is_some()
    }
}

fn legal(steps: &[Step], next: Step) -> bool {
    let successors = steps
        .iter()
        .filter(|step| **step == Step::Successor)
        .count();
    next != Step::Successor || successors < 2
}

fn series(record: &ShardRecord, steps: &[Step]) -> Result<usize, String> {
    let cell = StatusCell::default();
    let mut model = Slots::default();
    let named = |status: Option<Status>| status.map(|status| (status.incarnation, status.phase));
    let (mut pid, mut takes) = (7u32, 0);
    for (at, step) in steps.iter().enumerate() {
        match step {
            Step::Successor => pid += 1,
            Step::Take => {
                let (got, want) = (cell.take(), model.take());
                takes += 1;
                if got != want {
                    let (got, want) = (named(got), named(want));
                    return Err(format!(
                        "{steps:?}: the take at {at} gave {got:?}, the sentences give {want:?}"
                    ));
                }
            }
            publication => {
                let status = match publication {
                    Step::Starting => starting_behind(record, pid, None),
                    Step::Refused => held_load_final(record, run(pid)),
                    _ => collided_load_final(record, run(pid)),
                };
                if !cell.publish(status) {
                    return Err(format!(
                        "{steps:?}: the cell refused the publication at {at}"
                    ));
                }
                model.publish(status, *publication == Step::Unrefused);
            }
        }
        if cell.waiting() != model.waiting() {
            let (cell, model) = (cell.waiting(), model.waiting());
            return Err(format!(
                "{steps:?}: behind step {at} the flag reads {cell}, the sentences give {model}"
            ));
        }
    }
    Ok(takes)
}

#[test]
fn the_status_cell_gives_every_series_of_publications_and_takes_as_its_three_sentences_say() {
    let record = record(1, OWN, Some(11));
    let (mut count, mut takes) = (0usize, 0usize);
    let mut open: Vec<Vec<Step>> = vec![Vec::new()];
    while let Some(steps) = open.pop() {
        if !steps.is_empty() {
            takes += series(&record, &steps).unwrap_or_else(|why| panic!("{why}"));
            count += 1;
        }
        if steps.len() == 7 {
            continue;
        }
        for step in STEPS {
            if legal(&steps, step) {
                let mut next = steps.clone();
                next.push(step);
                open.push(next);
            }
        }
    }
    println!("cell series={count} takes={takes}");
    assert!(count > 10_000, "{count} series");
}

fn fold(digest: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *digest ^= u64::from(*byte);
        *digest = digest.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

struct Draw(u64);

impl Draw {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }
}

fn history(seed: u64, turns: usize, digest: &mut u64) -> (usize, usize, usize) {
    let listed = [record(1, OWN, Some(11))];
    let mut bumped = [record(1, OWN, Some(11))];
    bumped[0].attempts += 1;
    let mut twice = [record(1, OWN, Some(11))];
    twice[0].attempts += 2;
    let mut older = [record(1, OWN, Some(11))];
    older[0].attempts -= 1;
    let moved = [record(1, 12, Some(OWN))];
    let unlisted: [ShardRecord; 0] = [];
    let (shard, volume) = (listed[0].shard, listed[0].active);
    let placement = placement();
    let mut agent = synced(&listed, &[]);
    let mut draw = Draw(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (mut now, mut pid) = (0u64, 7u32);
    let (mut reports, mut sealed, mut held) = (0, 0, 0);
    let serving = |of: u32, reports: bool| {
        let tenure = Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(4).unwrap(),
        ));
        let entry = reports.then(|| VolumeEntry {
            volume,
            shard,
            tenure,
            ..bare("vol-0", crate::failover::report::RecordedRole::Owner)
        });
        Status {
            tenure,
            entry,
            report_age_us: Some(7),
            read_age_us: Some(5),
            io: 100 * u64::from(of),
            completions: 10 * u64::from(of),
            pending: 1,
            ..Status::idle(shard, volume, run(of), Phase::Serving)
        }
    };
    for turn in 0..turns {
        let steps = [
            REPORT_US,
            RESTART_GRACE_US / 2,
            RESTART_GRACE_US + REPORT_US,
        ];
        now += steps[draw.below(3) as usize];
        let mut statuses = Vec::new();
        for _ in 0..draw.below(3) {
            if draw.below(3) == 0 {
                pid += 1;
            }
            let of = if pid > 7 && draw.below(6) == 0 {
                pid - 1
            } else {
                pid
            };
            statuses.push(match draw.below(9) {
                0 => starting_behind(&listed[0], of, None),
                1 => starting_behind(&listed[0], of, Some(Ended::Held)),
                2 => serving(of, true),
                3 => held_final(&listed[0], run(of)),
                4 => first_report(&listed[0], of),
                5 => held_load_final(&listed[0], run(of)),
                6 => collided_load_final(&listed[0], run(of)),
                7 => serving(of, false),
                _ => Status::idle(shard, volume, run(of), Phase::Parked),
            });
        }
        let records: Option<&[ShardRecord]> = match draw.below(10) {
            0 => Some(&listed),
            1 => Some(&unlisted),
            2 => Some(&bumped),
            3 => Some(&moved),
            4 => Some(&twice),
            5 => Some(&older),
            _ => None,
        };
        let out = agent.turn(
            now,
            Inputs {
                statuses: &statuses,
                sync: records.map(|records| Synced {
                    records,
                    placement: &placement,
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        assert!(
            out.seal_refused.is_none(),
            "seed {seed}, turn {turn}: the seal refused its report: {:?}",
            out.seal_refused
        );
        if let Some(report) = out.report {
            let read = Reader::default().accept(&report, reader_key);
            let entries = match read {
                Ok(read) => read.entries.clone(),
                Err(refused) => panic!("seed {seed}, turn {turn}: the reader refused: {refused:?}"),
            };
            for (at, entry) in entries.iter().enumerate() {
                let twice = entries[..at]
                    .iter()
                    .any(|other| other.volume == entry.volume);
                assert!(
                    !twice,
                    "seed {seed}, turn {turn}: two entries of one volume"
                );
                fold(digest, &entry.encode().expect("a sealed entry encodes"));
                held += usize::from(entry.held_shape().is_some());
            }
            fold(digest, &[entries.len() as u8]);
            reports += 1;
            sealed += entries.len();
        }
        let row = format!("{:?}", row_of(&agent, volume));
        fold(digest, row.as_bytes());
        fold(digest, &[u8::from(agent.healthy(now))]);
    }
    (reports, sealed, held)
}

#[test]
fn every_report_over_series_of_held_starts_seals_and_holds_one_entry_of_a_volume() {
    let mut digest = 0xcbf2_9ce4_8422_2325_u64;
    let (mut reports, mut sealed, mut held) = (0, 0, 0);
    for seed in 1..=4000_u64 {
        let counted = history(seed, 24, &mut digest);
        reports += counted.0;
        sealed += counted.1;
        held += counted.2;
    }
    println!(
        "histories=4000 turns=96000 reports={reports} entries={sealed} held={held} digest={digest:016x}"
    );
    assert_eq!(reports, 96_000, "each turn is due a report");
}
