//! A checkpoint the tenure never submitted. The target is a record, under the live tenure's own
//! `(g, owner, E)`, that names a checkpoint other than the one the tenure started from and that no Publish of
//! the tenure sent to the store. The case runs every schedule of [`explore`] over a warm restart, a cold restart
//! behind the fallback's clear and a first acquisition, and holds each read against that target; the control
//! writes the target raw and shows that the same comparison reads it.

use super::{Plan, Scenario, Seen, explore, ran_the_writers, run};
use crate::failover::records::{NamedCheckpoint, ShardRecord};

/// The record names `named`, which the tenure did not start from and no Publish of it sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NeverSubmitted {
    named: NamedCheckpoint,
}

/// Holds one read against the target: the name it shows against the record the tenure started from and each
/// Publish of the tenure's lane of which a byte left.
fn never_submitted(seen: &Seen<'_>) -> Option<NeverSubmitted> {
    let named = seen.record.checkpoint?;
    let known = seen.known;
    let sent = (known.published.iter()).any(|published| published.left && published.named == named);
    (known.start.checkpoint != Some(named) && !sent).then_some(NeverSubmitted { named })
}

/// The control's record: the read, once the tenure published, under a later capture of the tenure's own session
/// in another slot, which the record's successor rule would admit and no Publish of the tenure carried.
fn of_a_capture_never_run(seen: &Seen<'_>) -> Option<ShardRecord> {
    let published = seen.known.published.last()?;
    let named = seen.record.checkpoint?;
    let other = NamedCheckpoint {
        slot: (named.slot + 1) % 2,
        capture: named.capture + 1_000,
        ..named
    };
    (published.named == named).then_some(ShardRecord {
        checkpoint: Some(other),
        ..seen.record
    })
}

#[test]
fn no_writer_and_no_order_names_a_checkpoint_the_tenure_never_submitted() {
    for scenario in [Scenario::Warm, Scenario::Cold, Scenario::Fresh] {
        let mut reads = 0_usize;
        let mut judge = |seen: &Seen<'_>| {
            reads += 1;
            let (fields, version) = (seen.fields(), seen.version);
            let (start, published) = (seen.known.start.checkpoint, &seen.known.published);
            assert_eq!(
                never_submitted(seen),
                None,
                "{scenario:?}, {}: version {version:?} reads {fields:?}; the tenure started from {start:?} and \
                 published {published:?}",
                seen.call
            );
            false
        };
        let (first, explored) = explore(scenario, Plan::default(), &mut judge);
        ran_the_writers(scenario, &first, &explored);
        assert!(
            reads > explored.runs,
            "premise, {scenario:?}: each run read the record"
        );
    }
}

#[test]
fn control_a_raw_write_of_a_checkpoint_of_a_capture_the_tenure_never_ran_reads_as_the_target() {
    let (mut behind, mut ahead) = (None, 0);
    let mut judge = |seen: &Seen<'_>| {
        let read = never_submitted(seen);
        match seen.call.starts_with("the control's raw write") {
            true => behind = Some(read),
            false if behind.is_none() => ahead += usize::from(read.is_some()),
            false => {}
        }
        behind.is_some()
    };
    let plan = Plan {
        plants: [Some(of_a_capture_never_run), None],
        ..Plan::default()
    };
    let ran = run(Scenario::Warm, plan, &mut judge);
    assert_eq!(ran.planted, 1, "premise: the tenure published");
    assert_eq!(ahead, 0, "no read ahead of the raw write is a target");
    assert!(
        matches!(behind, Some(Some(NeverSubmitted { .. }))),
        "{behind:?}"
    );
}
