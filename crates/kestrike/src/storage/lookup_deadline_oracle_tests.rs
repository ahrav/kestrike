//! The oracle's rule "Expired without a published label past its deadline": a lookup answers `Expired` only for a
//! published version whose deadline its clock sample has reached.
//!
//! The scenario publishes one object with a deadline of `D` whole seconds through the storage fixture and looks it
//! up at four clock samples: before `D`, in the last nanosecond of the last whole second before `D`, at `D` and
//! after `D`. It records the publication with its deadline and each answer with the storage's last clock sample
//! as oracle rows, ends every fixture, and then asserts that `oracle::check` passes the rows.

use super::oracle_custody_tests::{META, Watch, generated};
use super::owner_fixture::{Device, arena, publish_until, storage};
use super::publish_tests::key;
use crate::oracle::{
    ActionKind, ClockSample, KeyId, Label, Obligation, Outcome, Recorder, Row, Verdict, check,
};

const SECOND: u64 = 1_000_000_000;
const K: KeyId = KeyId(0);
const A: Label = Label(1);
/// The publication's deadline in whole seconds.
const D: u64 = 10;
/// The clock sample the publication is made at, in nanoseconds.
const PUBLISHED_AT: u64 = SECOND;
/// The lookups' clock samples in nanoseconds: before the deadline, in the last whole second before it, at it and
/// after it.
const SAMPLES: [u64; 4] = [2 * SECOND, D * SECOND - 1, D * SECOND, (D + 5) * SECOND];
/// The lookup in the last whole second before the deadline.
const LAST_SECOND: usize = 1;

/// The rule the history is judged through, as the oracle words it.
const RULE: &str = "Expired without a published label past its deadline";

/// What the scenario's own model expects of a lookup sampled at `sample` nanoseconds: a hit while the sample's
/// whole seconds lie before the deadline, and `Expired` from the deadline on.
fn expected(sample: u64) -> Outcome {
    if sample / SECOND < D {
        Outcome::Hit
    } else {
        Outcome::Expired
    }
}

/// Runs the scenario against the storage fixture and returns its oracle rows, the Publish row carrying the
/// deadline. Every fixture has ended when it returns, and it asserts nothing about the lookups' answers.
fn recorded() -> Vec<Row> {
    let storage = storage(8);
    let arena = arena(4);
    let mut device = Device::new(&storage, &arena);
    let mut watch = Watch::in_episode(&storage, 1);
    let object = key(1);
    let payload = generated(K, A, 3000);
    storage.platform.ticks(&[Some(PUBLISHED_AT)]);
    publish_until(&storage, &mut device, &object, META, &payload, D * SECOND);
    watch.published((&storage, &device), &object, (K, A), &payload);
    let mut reader = storage.register().expect("a registration");
    for sample in SAMPLES {
        storage.platform.ticks(&[Some(sample)]);
        if let Some((lease, _)) = watch.lookup(&storage, &mut reader, &object, (K, A)) {
            watch.returned(lease);
        }
    }
    let mut rows = watch.rec.rows().to_vec();
    drop(reader);
    drop(watch);
    drop(device);
    drop(arena);
    drop(storage);
    // `Watch::published` records no deadline; the publication was made with `D`.
    for row in &mut rows {
        if row.kind == ActionKind::Publish && row.label == Some(A) {
            row.deadline = Some(D);
        }
    }
    rows
}

#[unit_fixture]
/// The lookup rows of `rows`, in order, as `(outcome, label, clock)`.
fn lookups(rows: &[Row]) -> Vec<(Option<Outcome>, Option<Label>, Option<ClockSample>)> {
    rows.iter()
        .filter(|row| row.kind == ActionKind::Lookup)
        .map(|row| (row.outcome, row.label, row.clock))
        .collect()
}

fn judged(rows: Vec<Row>) -> Verdict {
    check(&Recorder::rebuilt(rows))
}

/// The lookups before the deadline hit, the one in the last whole second before it included; the lookups at and
/// after the deadline answer `Expired`; and the oracle passes the recorded history.
#[test]
fn a_lookup_answers_expired_only_once_its_sample_reached_the_published_deadline() {
    let rows = recorded();
    let answers = lookups(&rows);
    let publications = rows
        .iter()
        .filter(|row| row.kind == ActionKind::Publish && row.deadline == Some(D))
        .count();
    let verdict = judged(rows);
    // Premises: the history holds the publication with its deadline and one lookup row per sample, each with the
    // storage's last clock sample in whole seconds.
    assert_eq!(
        publications, 1,
        "premise: one Publish row carries the deadline"
    );
    let clocks: Vec<_> = answers.iter().map(|answer| answer.2).collect();
    let sampled: Vec<_> = SAMPLES
        .iter()
        .map(|sample| Some(ClockSample::Seconds(sample / SECOND)))
        .collect();
    assert_eq!(
        clocks, sampled,
        "premise: each lookup row carries its sample's whole seconds"
    );
    // The oracle finds no `Expired` answer without a published label past its deadline, and no other
    // violation, in what production answered.
    assert_eq!(
        verdict.violated(),
        None,
        "the oracle refuses the recorded lookups: {answers:?}"
    );
    assert!(
        verdict.satisfies(&[Obligation::History]),
        "the oracle judged the history: {verdict:?}"
    );
    // The scenario's own model of each answer, so a pass does not rest on the oracle's leniency toward a miss.
    let model: Vec<_> = SAMPLES
        .iter()
        .map(|&sample| {
            (
                Some(expected(sample)),
                Some(A),
                Some(ClockSample::Seconds(sample / SECOND)),
            )
        })
        .collect();
    assert_eq!(
        answers, model,
        "each lookup answers as its sample stands to the deadline"
    );
}

/// The same history with the last-second lookup's answer changed to `Expired`, the answer the property forbids,
/// is refused through the rule; and the unchanged history without the Publish row's deadline is refused at the
/// first `Expired`, so the pass above rests on the deadline the publication recorded.
#[test]
fn the_oracle_refuses_an_expired_answer_before_the_deadline_through_the_rule() {
    let rows = recorded();
    let mut early = rows.clone();
    let lookup = early
        .iter_mut()
        .filter(|row| row.kind == ActionKind::Lookup)
        .nth(LAST_SECOND);
    let changed = lookup.map(|row| row.outcome.replace(Outcome::Expired));
    let mut undated = rows;
    for row in &mut undated {
        row.deadline = None;
    }
    let (early, undated) = (judged(early), judged(undated));
    assert!(
        changed.is_some(),
        "premise: the history holds the last-second lookup"
    );
    assert_eq!(
        early.violated().map(|(_, rule)| rule),
        Some(RULE),
        "an Expired answer in the last second before the deadline: {early:?}"
    );
    assert_eq!(
        undated.violated().map(|(_, rule)| rule),
        Some(RULE),
        "an Expired answer with no recorded deadline: {undated:?}"
    );
}
