//! Cases of a tenure count's first reading under a `delta` row: where a monitor counts it from zero, and where it
//! stays the series' baseline.
//!
//! The rule of the tenure identity that these cases hold the reference evaluator to: a monitor takes zero as a
//! series' baseline only where four conditions hold together. (a) It holds no reading of the series from any
//! writer boot. (b) It holds the report of the same writer host and boot whose sequence is exactly one below the
//! report that carries the reading. (c) That report holds no entry of the series' shard and activated tenure,
//! whatever such an entry's counts read. (d) The tenure is activated and the reading is not null. In every other
//! case the first reading is the baseline and enters no delta. Each case observes one clause on the shipped row
//! `read-defect`, a `delta` row of one report over `entries.read_defects`; the last plants that row on a count of
//! the writer boot's identity.

use serde_json::Value;

use super::controls::{self, Step};
use super::{Deltas, Input, accepted, at, catalog, evaluate, retime, row};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase, Recovery, VolumeEntry};
use crate::failover::serving::State;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

/// The epoch of tenure T, whose first reading the cases place.
const T: u32 = 4;
/// The epoch of the tenure the shard held ahead of T.
const EARLIER: u32 = 2;
/// The firing times of a row that stays silent.
const SILENT: [u64; 0] = [];

/// The shipped row the cases read.
fn read_defect() -> Value {
    row(&catalog(), "read-defect")
}

/// The owner entry of shard 1 on its volume at tenure `(1, epoch)`, with the read-defect count `count`.
fn entry(epoch: u32, count: Option<u64>) -> VolumeEntry {
    let generation = ShardGeneration::new(1).unwrap();
    VolumeEntry {
        tenure: Some((generation, ActivatedEpoch::new(epoch).unwrap())),
        read_defects: count,
        ..controls::owner()
    }
}

/// One report of host 1 that holds `entries`. A writer boot's reports take the sequences 1, 2, 3 and so on.
fn holding(entries: &[VolumeEntry]) -> Step {
    Step::Report {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: entries.to_vec(),
    }
}

/// `entry` on the volume `vol-0b`, a second volume of host 1.
fn on_second_volume(entry: VolumeEntry) -> VolumeEntry {
    VolumeEntry {
        volume: VolumeId::new("vol-0b").unwrap(),
        ..entry
    }
}

/// The receive time of each firing of `row` over `inputs`.
fn firings(row: &Value, inputs: &[Input]) -> Vec<u64> {
    let fired = evaluate(row, inputs, Deltas::ResetAware);
    fired.iter().map(|fired| fired.at_us).collect()
}

/// The records of `sealed` at the places `order` names, delivered in that order at the receive times of `sealed`
/// in turn, so the monitor's clock rises while a report arrives late.
fn delivered<const N: usize>(sealed: &[Input], order: [usize; N]) -> [Input; N] {
    let mut inputs = order.map(|place| sealed[place].clone());
    for (input, time) in inputs.iter_mut().zip(sealed.iter().map(at)) {
        retime(input, time);
    }
    inputs
}

/// One report of host 2 that holds `entries`.
fn of_another_host(entries: &[VolumeEntry]) -> Step {
    Step::Report {
        host: 2,
        state: Box::new(controls::host_state()),
        entries: entries.to_vec(),
    }
}

/// Reports of the writer with no entry of tenure T, then T's first reading of 3 at the next sequence, then 3
/// again: the monitor holds the report ahead of the reading and saw no entry of T in it, so the 3 counts from zero
/// and `read-defect` fires once, on the report that carries it. The report ahead holds no entry, as the first
/// report of an agent's boot can; or the entry of the shard's earlier tenure at a count of 5, as a same-host
/// restart inside one boot leaves it; or the shard's entry at another generation and T's own epoch, which is
/// another tenure; or an entry of another shard at T's own `(g, a)`, which two shards of one
/// host can hold; or a parked entry that names no tenure, which is no entry of T; or no entry behind a report that
/// held T's entry with a null count, which is no reading and stands two sequences ahead. The reset-blind evaluator
/// stays silent on each history: it reads no first reading as a rise, and 3 behind 5 as a fall.
/// A reading that counts from zero starts no firing of its own while the row fires for its host, shard and
/// volume, which is the row's series: the earlier tenure at 0 and then 1 fires on the 1, and T's first reading of 3
/// at the next sequence and its 4 keep that firing, so the row fires once, on the 1.
#[test]
fn a_first_reading_above_zero_behind_a_report_with_no_entry_of_its_tenure_fires_read_defect_once() {
    let row = read_defect();
    let other_shard = on_second_volume(VolumeEntry {
        shard: Shard::new(2).unwrap(),
        ..entry(T, Some(5))
    });
    let untenured = VolumeEntry {
        tenure: None,
        serving: None,
        phase: Some(Phase::Parked),
        ended: Some(Ended::Retire),
        ..entry(T, None)
    };
    let ahead = [
        ("a report with no entry", vec![vec![]]),
        (
            "a report of the earlier tenure",
            vec![vec![entry(EARLIER, Some(5))]],
        ),
        (
            "a report of another generation at T's epoch",
            vec![vec![VolumeEntry {
                tenure: Some((
                    ShardGeneration::new(2).unwrap(),
                    ActivatedEpoch::new(T).unwrap(),
                )),
                ..entry(T, Some(5))
            }]],
        ),
        ("a report of another shard at T", vec![vec![other_shard]]),
        ("a parked entry that names no tenure", vec![vec![untenured]]),
        (
            "a null count of T two reports ahead",
            vec![vec![entry(T, None)], vec![]],
        ),
    ];
    for (what, before) in ahead {
        let three = holding(&[entry(T, Some(3))]);
        let mut steps: Vec<Step> = before.iter().map(|held| holding(held)).collect();
        steps.extend([three.clone(), three]);
        let inputs = accepted(what, &steps);
        let reading = before.len();
        assert_eq!(firings(&row, &inputs), [at(&inputs[reading])], "{what}");
        assert_eq!(evaluate(&row, &inputs, Deltas::ResetBlind), [], "{what}");
    }
    let standing = [(EARLIER, 0), (EARLIER, 1), (T, 3), (T, 4)]
        .map(|(epoch, count)| holding(&[entry(epoch, Some(count))]));
    let inputs = accepted("a firing that stands", &standing);
    let fired = firings(&row, &inputs);
    assert_eq!(fired, [at(&inputs[1])], "a firing that stands");
}

/// The residual: where the monitor does not hold the report one sequence below the reading, the reading stays the
/// baseline. The first report of a writer boot has none below it, so three reports of one tenure that each read 3
/// fire nothing. Of two reports with no entry and then two that read 3, a monitor that never received the second
/// meets a sequence gap, one that started with the third holds nothing ahead of it, and one that received the
/// third ahead of the second drops the second as late, each on a clock that rises: each stays silent.
/// Condition (b) names the writer's own report. Where the monitor missed it, a report of another boot of the
/// host, or of another host, that stands one sequence below the reading is no report ahead of it, and the row
/// stays silent; where the monitor holds the writer's own report with no entry, a report of another host that
/// names T and arrives between the two keeps no baseline, and the row fires on the reading.
/// A report dropped as late takes no held report's place. Of reports sealed as empty, T at 3, empty and T at 3 and
/// delivered in the order 1, 3, 2, 4 with rising receive times, the monitor drops the second and still holds the
/// third as the report one sequence below the fourth; the third holds no entry of T and the monitor holds no
/// reading of T, so the fourth's 3 counts from zero and the row fires once, on the fourth.
#[test]
fn a_first_reading_stays_the_baseline_where_the_monitor_does_not_hold_the_preceding_report() {
    let row = read_defect();
    let three = || holding(&[entry(T, Some(3))]);
    let first = accepted("the first report of a boot", &[three(), three(), three()]);
    assert_eq!(firings(&row, &first), SILENT, "the first report of a boot");
    let none = || holding(&[]);
    let inputs = accepted("the residual", &[none(), none(), three(), three()]);
    let gap = [&inputs[..1], &inputs[2..]].concat();
    assert_eq!(firings(&row, &gap), SILENT, "a sequence gap");
    let inside = &inputs[2..];
    assert_eq!(firings(&row, inside), SILENT, "a start inside the tenure");
    let late = delivered(&inputs, [0, 2, 1]);
    assert_eq!(firings(&row, &late), SILENT, "a report out of order");
    let boot = |boot| Step::Boot { host: 1, boot };
    let boots = accepted("two boots", &[boot(1), none(), boot(2), none(), three()]);
    let other_boot = [boots[0].clone(), boots[2].clone()];
    assert_eq!(firings(&row, &other_boot), SILENT, "another boot's report");
    let hosts = accepted("two hosts", &[of_another_host(&[]), none(), three()]);
    let other_host = [hosts[0].clone(), hosts[2].clone()];
    assert_eq!(firings(&row, &other_host), SILENT, "another host's report");
    let named = of_another_host(&[entry(T, None)]);
    let between = accepted("a report between", &[none(), named, three(), three()]);
    let fired = firings(&row, &between);
    assert_eq!(fired, [at(&between[2])], "another host's report between");
    let sealed = accepted("a late report", &[none(), three(), none(), three()]);
    let dropped = delivered(&sealed, [0, 2, 1, 3]);
    let fired = firings(&row, &dropped);
    assert_eq!(fired, [at(&dropped[3])], "a late report dropped");
}

/// Clause (c): an entry of the tenure in the report ahead keeps the baseline, whatever that entry reads. Behind a
/// report with no entry, tenure T's entry first carries a null count, on the series' volume or on another volume
/// of the shard, or is a parked entry, or is the diagnostic entry of a held restart, which names T and carries no
/// count; the next report reads 3 and the one behind it 4.
/// The 3 is the series' baseline, since the report ahead of it holds an entry of T, and the row fires once, on the
/// rise to 4.
/// The report ahead may hold more than one entry: T's entry with a null count keeps the baseline whether it stands
/// ahead of an entry of another shard or behind it.
/// A held restart's entry is an entry of the tenure it names alone. Behind it, an entry at the tenure of the next
/// attempt, which a rerun that serves acknowledges, first reads 3: the report ahead holds no entry of that tenure,
/// so the 3 counts from zero and the row fires on its report.
#[test]
fn an_entry_of_the_tenure_in_the_preceding_report_keeps_the_baseline_whatever_it_reads() {
    let row = read_defect();
    let read = crate::host::agent::tests::record(1, crate::host::agent::tests::OWN, None);
    let held = crate::host::agent::tests::held_final(&read, crate::host::link::tests::run(7))
        .entry
        .expect("the held restart's entry");
    assert_eq!(held.read_defects, None, "a held restart's entry");
    let of_held = |count| VolumeEntry {
        volume: held.volume,
        shard: held.shard,
        tenure: held.tenure,
        ..entry(T, Some(count))
    };
    let parked = VolumeEntry {
        serving: Some(State::Withdrawn),
        phase: Some(Phase::Parked),
        ended: Some(Ended::Retire),
        ..entry(T, None)
    };
    let of_t = |count| entry(T, Some(count));
    let (generation, epoch) = held.tenure.expect("the held restart's tenure");
    let next = ActivatedEpoch::new(epoch.get() + 2).expect("the next attempt's epoch");
    let rerun = VolumeEntry {
        tenure: Some((generation, next)),
        ..of_held(3)
    };
    let steps = [&[][..], &[held], &[rerun]].map(holding);
    let inputs = accepted("a held restart's rerun", &steps);
    let fired = firings(&row, &inputs);
    assert_eq!(fired, [at(&inputs[2])], "a held restart's rerun");
    let elsewhere = on_second_volume(entry(T, None));
    let cases = [
        ("a null count", entry(T, None), of_t(3), of_t(4)),
        (
            "a null count on another volume",
            elsewhere,
            of_t(3),
            of_t(4),
        ),
        ("a parked entry", parked, of_t(3), of_t(4)),
        ("a held restart's entry", held, of_held(3), of_held(4)),
    ];
    for (what, before, three, four) in cases {
        let steps = [&[][..], &[before], &[three], &[four]].map(holding);
        let inputs = accepted(what, &steps);
        assert_eq!(firings(&row, &inputs), [at(&inputs[3])], "{what}");
    }
    let beside = on_second_volume(VolumeEntry {
        shard: Shard::new(2).unwrap(),
        ..entry(EARLIER, None)
    });
    for ahead in [[entry(T, None), beside], [beside, entry(T, None)]] {
        let steps = [&[][..], &ahead, &[of_t(3)], &[of_t(4)]].map(holding);
        let inputs = accepted("an entry of T among two", &steps);
        let fired = firings(&row, &inputs);
        assert_eq!(fired, [at(&inputs[3])], "an entry of T among two");
    }
}

/// Clause (a): a reading the monitor holds from an earlier writer boot comes first. Boot 1 reports tenure T at 3;
/// the writer reboots inside T, its new boot's first report holds no entry, and its next reports read 3 and 4. The
/// 3 stands at the series' high-water and adds nothing, though the report ahead of it holds no entry of T, and the
/// row fires once, on the rise to 4: a count the monitor holds is not raised a second time.
#[test]
fn a_reading_held_from_an_earlier_boot_comes_first_behind_a_reboot_inside_the_tenure() {
    let row = read_defect();
    let boot = |boot| Step::Boot { host: 1, boot };
    let steps = [
        boot(1),
        holding(&[entry(T, Some(3))]),
        boot(2),
        holding(&[]),
        holding(&[entry(T, Some(3))]),
        holding(&[entry(T, Some(4))]),
    ];
    let (inputs, refused) = controls::sealed(&steps);
    assert_eq!((inputs.len(), refused), (4, vec![]));
    assert_eq!(firings(&row, &inputs), [at(&inputs[3])]);
}

/// Clause (d) and a reading of zero. Behind a report with no entry, a first reading of 0 adds nothing whether it
/// counts from zero or stands as the baseline, and the rise to 1 two reports later fires once, as a rise from a
/// held reading does. An entry at epoch 0, which no session activated, forms no series: its 3 behind a report with
/// no entry and its 4 behind that fire nothing.
#[test]
fn a_first_reading_of_zero_or_of_no_activated_tenure_adds_nothing() {
    let row = read_defect();
    let of_t = |count| holding(&[entry(T, Some(count))]);
    let zero = [holding(&[]), of_t(0), of_t(0), of_t(1)];
    let inputs = accepted("a first reading of zero", &zero);
    assert_eq!(firings(&row, &inputs), [at(&inputs[3])], "a reading of 0");
    let unactivated = [&[][..], &[entry(0, Some(3))], &[entry(0, Some(4))]].map(holding);
    let inputs = accepted("a tenure at epoch 0", &unactivated);
    assert_eq!(firings(&row, &inputs), SILENT, "a tenure at epoch 0");
}

/// The exception is the tenure identity's alone. `read-defect` planted on `entries.recovery.attempts`, a count the
/// contract resets at the writer boot, reads an entry at tenure T whose count is 3 behind a report with no entry:
/// the first reading of the boot is its baseline, as the rule of the writer boot's identity states, and the row
/// stays silent, where an evaluator that counted every report count's first reading from zero would fire on the 3.
/// The rise to 4 fires once.
/// The exception reaches each count the contract resets at the tenure, read from the table of resets and not by
/// name: the same row planted on `entries.served`, a tenure count that no shipped delta row reads, fires on a first
/// reading of 3 behind a report with no entry.
#[test]
fn a_count_the_contract_resets_at_the_writer_boot_counts_no_first_reading_from_zero() {
    let mut row = read_defect();
    row["signal"] = "entries.recovery.attempts".into();
    let attempts = |attempts| {
        holding(&[VolumeEntry {
            recovery: Recovery {
                attempts: Some(attempts),
                ..controls::completed()
            },
            ..entry(T, None)
        }])
    };
    let steps = [holding(&[]), attempts(3), attempts(3), attempts(4)];
    let inputs = accepted("a boot count", &steps);
    assert_eq!(firings(&row, &inputs), [at(&inputs[3])]);
    let mut served = read_defect();
    served["signal"] = "entries.served".into();
    let three = VolumeEntry {
        served: Some(3),
        ..entry(T, None)
    };
    let inputs = accepted(
        "a tenure count",
        &[&[][..], &[three], &[three]].map(holding),
    );
    assert_eq!(
        firings(&served, &inputs),
        [at(&inputs[1])],
        "a tenure count"
    );
}
