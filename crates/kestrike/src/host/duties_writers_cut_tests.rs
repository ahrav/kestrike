//! The tenure's checkpoint with another cut. The target is a record, under the live tenure's own
//! `(g, owner, E)`, that names a checkpoint the tenure published with a cut that no Publish of that checkpoint
//! carried, or that names such a checkpoint at a version behind one at which a read showed another name. The
//! case runs every schedule of [`explore`] over a warm restart, a cold restart behind the fallback's clear and a
//! first acquisition, and holds each read of the record against that target; the controls write each form of
//! the target raw and show that the same comparison reads it.

use super::{Fields, Plan, Scenario, Seen, explore, ran_the_writers, run};
use crate::failover::records::{NamedCheckpoint, ShardRecord};
use crate::storage::store::Version;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OtherCut {
    /// The record names a checkpoint the tenure published, under a cut that none of its Publishes carried.
    Cut { named: NamedCheckpoint, cut: u64 },
    /// The record names a checkpoint the tenure published, and an earlier read, at `version`, showed another
    /// name behind a read that showed this one.
    Again {
        named: NamedCheckpoint,
        version: Version,
    },
}

/// Holds one read against the target: the name and the cut it shows against each Publish the tenure's lane
/// ran, and the name against the names the earlier reads showed.
fn other_cut(seen: &Seen<'_>) -> Option<OtherCut> {
    let Fields { name, cut, .. } = seen.fields();
    let named = name?;
    let known = seen.known;
    let mut carried = (known.published.iter())
        .filter(|published| published.named == named)
        .map(|published| published.cut)
        .peekable();
    carried.peek()?;
    if !carried.any(|carried| carried == cut) {
        return Some(OtherCut::Cut { named, cut });
    }
    let names = &known.names;
    let first = names.iter().position(|(_, read)| *read == Some(named))?;
    let other = names[first..]
        .iter()
        .find(|(_, read)| *read != Some(named))?;
    Some(OtherCut::Again {
        named,
        version: other.0,
    })
}

/// The control's record for the first form: the read, once it names a checkpoint the tenure published, with a
/// cut one block off.
fn off_by_a_block(seen: &Seen<'_>) -> Option<ShardRecord> {
    let named = seen.record.checkpoint?;
    let own = (seen.known.published.iter()).any(|published| published.named == named);
    let cut = match seen.record.cut {
        0 => 1,
        cut => cut - 1,
    };
    own.then_some(ShardRecord { cut, ..seen.record })
}

/// The control's first record for the second form: the read, once it names a checkpoint the tenure published,
/// under a name of a capture the tenure never ran.
fn renamed(seen: &Seen<'_>) -> Option<ShardRecord> {
    let named = seen.record.checkpoint?;
    let own = (seen.known.published.iter()).any(|published| published.named == named);
    let other = NamedCheckpoint {
        capture: named.capture + 1_000,
        ..named
    };
    own.then_some(ShardRecord {
        checkpoint: Some(other),
        ..seen.record
    })
}

/// The control's second record for the second form: the read behind [`renamed`], under the name the tenure
/// published last and the cut that Publish carried.
fn named_again(seen: &Seen<'_>) -> Option<ShardRecord> {
    let published = seen.known.published.last()?;
    Some(ShardRecord {
        checkpoint: Some(published.named),
        cut: published.cut,
        ..seen.record
    })
}

/// What `other_cut` read behind each raw write of a control's run, and the count of the reads ahead of the
/// first of them at which it read a target.
fn planted(plants: [Option<super::Plant>; 2]) -> (Vec<Option<OtherCut>>, usize) {
    let (mut behind, mut ahead) = (Vec::new(), 0);
    let mut judge = |seen: &Seen<'_>| {
        let read = other_cut(seen);
        match seen.call.starts_with("the control's raw write") {
            true => behind.push(read),
            false if behind.is_empty() => ahead += usize::from(read.is_some()),
            false => {}
        }
        behind.len() == plants.iter().flatten().count()
    };
    let plan = Plan {
        plants,
        ..Plan::default()
    };
    let ran = run(Scenario::Warm, plan, &mut judge);
    assert_eq!(
        ran.planted,
        behind.len(),
        "premise: each raw write was read"
    );
    (behind, ahead)
}

#[test]
fn no_writer_and_no_order_names_the_tenures_checkpoint_under_another_cut_or_behind_another_name() {
    for scenario in [Scenario::Warm, Scenario::Cold, Scenario::Fresh] {
        let mut reads = 0_usize;
        let mut judge = |seen: &Seen<'_>| {
            reads += 1;
            let (fields, version) = (seen.fields(), seen.version);
            let published = &seen.known.published;
            assert_eq!(
                other_cut(seen),
                None,
                "{scenario:?}, {}: version {version:?} reads {fields:?} beside the tenure's publications \
                 {published:?}",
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
        let published = &first.known.published;
        let own = |name: &Option<NamedCheckpoint>| {
            name.is_some_and(|name| published.iter().any(|published| published.named == name))
        };
        let names = first.known.names.iter().map(|(_, name)| *name);
        let mut read: Vec<Option<NamedCheckpoint>> = names.filter(own).collect();
        read.dedup();
        assert!(
            read.len() >= 2,
            "premise, {scenario:?}: the first run read one checkpoint of the tenure behind another, {read:?}"
        );
    }
}

#[test]
fn control_a_raw_write_of_the_tenures_checkpoint_under_another_cut_reads_as_the_target() {
    let (behind, ahead) = planted([Some(off_by_a_block), None]);
    assert_eq!(ahead, 0, "no read ahead of the raw write is a target");
    assert!(
        matches!(behind[..], [Some(OtherCut::Cut { .. })]),
        "{behind:?}"
    );
}

#[test]
fn control_a_raw_write_of_the_tenures_checkpoint_behind_another_name_reads_as_the_target() {
    let (behind, ahead) = planted([Some(renamed), Some(named_again)]);
    assert_eq!(ahead, 0, "no read ahead of the raw writes is a target");
    assert!(
        matches!(behind[..], [None, Some(OtherCut::Again { .. })]),
        "{behind:?}"
    );
}
