//! `holds-refused` tests whether `entries.holds_refused` exceeds zero.

use serde_json::{Value, json};

use super::controls::{self, Step};
use super::{Deltas, Input, Refusal, accepted, at, catalog, evaluate, row, row_at, validate};
use crate::failover::report::tests::bare;
use crate::failover::report::{
    Phase, RecordedRole, Recovery, RecoveryKind, RecoveryOutcome, VolumeEntry,
};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

const EARLIER: u32 = 2;
const T: u32 = 4;
const LATER: u32 = 6;
const SILENT: [u64; 0] = [];

fn shipped() -> Value {
    row(&catalog(), "holds-refused")
}

fn as_delta() -> Value {
    let mut row = shipped();
    row["condition"] = json!({"op": "delta", "at_least": 1, "saturated": 4_294_967_294_u64});
    row["basis"] = json!({
        "condition.at_least": "derived",
        "condition.saturated": "derived",
        "window.reports": "derived",
    });
    row
}

fn tenure(epoch: u32) -> Option<(ShardGeneration, ActivatedEpoch)> {
    let generation = ShardGeneration::new(1).unwrap();
    Some((generation, ActivatedEpoch::new(epoch).unwrap()))
}

fn entry(epoch: u32, count: u32) -> VolumeEntry {
    VolumeEntry {
        tenure: tenure(epoch),
        holds_refused: Some(count),
        ..controls::owner()
    }
}

fn waiting() -> VolumeEntry {
    VolumeEntry {
        shard: Shard::new(1).unwrap(),
        tenure: tenure(EARLIER),
        phase: Some(Phase::Standby),
        recovery: Recovery {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Running),
            attempts: Some(1),
            age_us: Some(1_000),
            ..Recovery::UNAVAILABLE
        },
        ..bare("vol-0a", RecordedRole::Standby)
    }
}

fn report(host: u64, entries: &[VolumeEntry]) -> Step {
    Step::Report {
        host,
        state: Box::new(controls::host_state()),
        entries: entries.to_vec(),
    }
}

fn firings(row: &Value, inputs: &[Input]) -> Vec<u64> {
    let fired = evaluate(row, inputs, Deltas::ResetAware);
    fired.iter().map(|fired| fired.at_us).collect()
}

fn without(inputs: &[Input], place: usize) -> Vec<Input> {
    [&inputs[..place], &inputs[place + 1..]].concat()
}

/// The level row fires on a tenure's first held report when its count is 1. The monitor lacks the report one
/// sequence below in each history: a restart whose intervening report is lost, a takeover whose last standby
/// report is lost, and a writer boot whose first report carries the tenure. The `delta` form is silent on each.
#[test]
fn a_tenure_s_first_report_above_zero_fires_without_the_report_one_sequence_below() {
    let (level, delta) = (shipped(), as_delta());
    let restart = [
        report(1, &[entry(EARLIER, 0)]),
        report(1, &[entry(EARLIER, 0)]),
        report(1, &[]),
        report(1, &[entry(T, 1)]),
        report(1, &[entry(T, 1)]),
    ];
    let takeover = [
        report(1, &[entry(EARLIER, 0)]),
        report(2, &[waiting()]),
        report(2, &[waiting()]),
        report(2, &[entry(T, 1)]),
        report(2, &[entry(T, 1)]),
    ];
    for (what, steps) in [("a restart", restart), ("a takeover", takeover)] {
        let inputs = accepted(what, &steps);
        let first = [at(&inputs[3])];
        let lost = without(&inputs, 2);
        assert_eq!(firings(&level, &lost), first, "{what}");
        assert_eq!(firings(&delta, &lost), SILENT, "{what}");
        assert_eq!(firings(&level, &inputs), first, "{what}");
        assert_eq!(firings(&delta, &inputs), first, "{what}");
    }
    let inside = [T, T, T].map(|epoch| report(1, &[entry(epoch, 1)]));
    let inputs = accepted("a boot's first report", &inside);
    assert_eq!(firings(&level, &inputs), [at(&inputs[0])]);
    assert_eq!(firings(&delta, &inputs), SILENT);
}

#[test]
fn the_row_fires_once_for_each_tenure_that_reads_above_zero() {
    let (level, delta) = (shipped(), as_delta());
    let counts = [None, Some(1), Some(1), Some(2), Some(2)];
    let rising = counts.map(|count| {
        report(
            1,
            &count
                .map(|count| entry(T, count))
                .into_iter()
                .collect::<Vec<_>>(),
        )
    });
    let inputs = accepted("1 to 2", &rising);
    assert_eq!(firings(&level, &inputs), [at(&inputs[1])]);
    assert_eq!(firings(&delta, &inputs), [at(&inputs[1]), at(&inputs[3])]);
    let full =
        [u32::MAX - 2, u32::MAX - 1, u32::MAX - 1].map(|count| report(1, &[entry(T, count)]));
    let inputs = accepted("at the count's largest value", &full);
    assert_eq!(firings(&level, &inputs), [at(&inputs[0])]);
    let unknown = VolumeEntry {
        holds_refused: None,
        ..entry(T, 0)
    };
    let inputs = accepted(
        "an unknown count",
        &[report(1, &[entry(T, 0)]), report(1, &[unknown])],
    );
    assert_eq!(firings(&level, &inputs), SILENT);
    let clear = [EARLIER, EARLIER, T, T, T].map(|epoch| report(1, &[entry(epoch, 0)]));
    let inputs = accepted("0 on every report", &clear);
    assert_eq!(firings(&level, &inputs), SILENT);
    assert_eq!(firings(&delta, &inputs), SILENT);
    let tenures = [(EARLIER, 1), (T, 0), (LATER, 1), (LATER, 1)];
    let inputs = accepted(
        "three tenures",
        &tenures.map(|(epoch, count)| report(1, &[entry(epoch, count)])),
    );
    assert_eq!(firings(&level, &inputs), [at(&inputs[0]), at(&inputs[2])]);
}

#[test]
fn the_validator_admits_above_over_zero_on_a_count_of_the_tenure_alone() {
    const COUNTER: &str = "is a counter, which only";
    const DERIVED: &str = "condition.value is derived and is no window of one report, count of one or fraction above zero";
    let names = controls::names();
    assert_eq!(validate(&catalog(), &names), []);
    type Plant<'a> = (&'a str, &'a str, String, &'a dyn Fn(&mut Value));
    let over_one = |row: &mut Value| row["condition"]["value"] = 1.into();
    let of_the_boot = |row: &mut Value| row["signal"] = "entries.recovery.attempts".into();
    let of_an_age = |row: &mut Value| {
        row["condition"]["value"] = 0.into();
        row["basis"]["condition.value"] = "derived".into();
    };
    let tenure_readers =
        format!("entries.holds_refused {COUNTER} delta, flat and above over 0 read");
    let boot_readers = format!("entries.recovery.attempts {COUNTER} delta and flat read");
    let cases: [Plant<'_>; 4] = [
        (
            "above over 1 on a count of the tenure",
            "holds-refused",
            tenure_readers,
            &over_one,
        ),
        (
            "a threshold of 1 labelled derived",
            "holds-refused",
            DERIVED.to_owned(),
            &over_one,
        ),
        (
            "above over 0 on a count of the writer boot",
            "holds-refused",
            boot_readers,
            &of_the_boot,
        ),
        (
            "a zero over an age labelled derived",
            "first-hit-slow",
            DERIVED.to_owned(),
            &of_an_age,
        ),
    ];
    for (what, id, reason, edit) in cases {
        let mut planted = catalog();
        let place = row_at(&planted, id);
        edit(&mut planted["rows"][place]);
        let expected = Refusal {
            row: id.to_owned(),
            reason,
        };
        let refusals = validate(&planted, &names);
        assert!(refusals.contains(&expected), "{what}: {refusals:?}");
    }
}
