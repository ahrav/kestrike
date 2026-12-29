//! `pins` on each evidence of [`super::scenarios`] that the judgment refuses.

use super::observed::{Observed, laid, observed};
use super::scenarios::{Scenario, cases, identities, joins, records, shards};

/// `refused` holds a refusing start of `pins` to its scenario: the judgment's code as the exit
/// status, an empty standard output, the reason on standard error and no entry changed.
pub(super) fn refused(seen: &Observed, scenario: &Scenario) {
    let of = scenario.name;
    let reason = seen.filled(&scenario.reason);
    assert_eq!(seen.ended.code, Some(i32::from(scenario.code)), "{of}");
    assert_eq!(seen.ended.out, "", "{of}");
    assert_eq!(seen.ended.err, format!("judge-quint: {reason}\n"), "{of}");
    assert_eq!(seen.changed(), Vec::<&str>::new(), "{of}");
}

fn refuses(scenarios: Vec<Scenario>) {
    for scenario in scenarios.iter().filter(|held| held.words.contains(&"pins")) {
        let scratch = laid(scenario);
        refused(&observed(&scratch, scenario, "pins"), scenario);
    }
}

#[test]
fn pins_refuses_each_identity_the_judgment_refuses() {
    refuses(identities());
}

#[test]
fn pins_refuses_each_lane_file_and_record_the_judgment_refuses() {
    refuses(records());
}

#[test]
fn pins_refuses_each_case_the_judgment_refuses() {
    refuses(cases());
}

#[test]
fn pins_refuses_each_join_the_judgment_refuses() {
    refuses(joins());
}

#[test]
fn pins_refuses_each_shard_the_judgment_refuses() {
    refuses(shards());
}
