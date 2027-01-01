//! The name of a Publish that was refused before it was sent. The target is a record, under a warm tenure's
//! own `(g, owner, E)`, that names the checkpoint of a Publish of that tenure of which no byte left for the
//! store, while no other Publish of the tenure sent that name. The case gives the tenure's first Publish the
//! store double's unsent arm, which ends the request ahead of its first byte as a credential refresh or a
//! connection setup does, and runs every schedule of [`explore`] behind it, each later write of the tenure
//! under that arm among them; the control writes the target raw and shows that the same comparison reads it.
//! The store client's own refusals ahead of a request (a withdrawn client, the successor rule, the namespace,
//! the codec) send no write either; no schedule here brings a Publish to one of them.

use super::{Plan, Scenario, Seen, explore, ran_the_writers, run};
use crate::failover::records::{NamedCheckpoint, ShardRecord};
use crate::storage::store::sim::Arm;

/// The record names `named`, the checkpoint of a Publish of which no byte left, and no Publish of the tenure
/// sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UnsentNamed {
    named: NamedCheckpoint,
}

/// Holds one read against the target: the name it shows against the Publishes of the tenure's lane, by whether
/// a byte of each left.
fn unsent_named(seen: &Seen<'_>) -> Option<UnsentNamed> {
    let named = seen.record.checkpoint?;
    let of = |left: bool| {
        let mut published = seen.known.published.iter();
        published.any(|published| published.left == left && published.named == named)
    };
    (of(false) && !of(true)).then_some(UnsentNamed { named })
}

/// The schedule whose one arm ends the tenure's first Publish ahead of its first byte: the unsent arm on the
/// first shard write of a plain run that carries another name than the tenure started from.
fn first_publish_unsent() -> Plan {
    let plain = run(Scenario::Warm, Plan::default(), &mut |_| false);
    let start = plain.known.start.checkpoint;
    let publish = (plain.sent.iter()).position(|(_, send)| send.record.checkpoint != start);
    let publish = publish.expect("premise: the plain run's tenure published");
    Plan {
        arms: [Some((publish, Arm::Unsent)), None],
        ..Plan::default()
    }
}

/// The control's record: the read, once a Publish of the tenure ended unsent, under that Publish's name.
fn of_the_unsent_publish(seen: &Seen<'_>) -> Option<ShardRecord> {
    let unsent = (seen.known.published.iter()).find(|published| !published.left)?;
    (seen.record.checkpoint != Some(unsent.named)).then_some(ShardRecord {
        checkpoint: Some(unsent.named),
        ..seen.record
    })
}

#[test]
fn no_writer_and_no_order_names_the_checkpoint_of_a_publish_that_never_left() {
    let mut reads = 0_usize;
    let mut judge = |seen: &Seen<'_>| {
        reads += 1;
        let (fields, version) = (seen.fields(), seen.version);
        let published = &seen.known.published;
        assert_eq!(
            unsent_named(seen),
            None,
            "{}: version {version:?} reads {fields:?} beside the tenure's publications {published:?}",
            seen.call
        );
        false
    };
    let (first, explored) = explore(Scenario::Warm, first_publish_unsent(), &mut judge);
    ran_the_writers(Scenario::Warm, &first, &explored);
    assert!(reads > explored.runs, "premise: each run read the record");
    let left: Vec<bool> = (first.known.published.iter())
        .map(|published| published.left)
        .collect();
    assert!(
        matches!(left[..], [false, true, ..]),
        "premise: the first Publish left no byte and the tenure published behind it, {left:?}"
    );
}

#[test]
fn control_a_raw_write_of_the_unsent_publishes_name_reads_as_the_target() {
    let (mut behind, mut ahead) = (None, 0);
    let mut judge = |seen: &Seen<'_>| {
        let read = unsent_named(seen);
        match seen.call.starts_with("the control's raw write") {
            true => behind = Some(read),
            false if behind.is_none() => ahead += usize::from(read.is_some()),
            false => {}
        }
        behind.is_some()
    };
    let plan = Plan {
        plants: [Some(of_the_unsent_publish), None],
        ..first_publish_unsent()
    };
    let ran = run(Scenario::Warm, plan, &mut judge);
    assert_eq!(
        ran.planted, 1,
        "premise: a Publish of the tenure ended unsent"
    );
    assert_eq!(ahead, 0, "no read ahead of the raw write is a target");
    assert!(
        matches!(behind, Some(Some(UnsentNamed { .. }))),
        "{behind:?}"
    );
}
