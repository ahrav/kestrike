//! A predecessor's chain that differs from the load. The target is a record, under the live tenure's own
//! `(g, owner, E)`, in which a suffix of another session differs from what the tenure's start and its load
//! gave it: its certified end stands above the end the tenure's warm load raised, its range moved, it entered a
//! chain that did not hold it, or, behind a cold attach, it stands ahead of a suffix of the tenure's own
//! session. The case runs every schedule of [`explore`] over a warm restart, whose load reads a predecessor's
//! suffix, and over a cold restart behind the fallback's clear, at an `E` that earlier sessions stand below;
//! the controls write the two named forms raw and show that the same comparison reads them. A first
//! acquisition is left out: at `E = 1` the record's codec admits no session but the tenure's own.

use super::{Plan, Scenario, Seen, explore, ran_the_writers, run};
use crate::failover::records::{Ancestry, ShardRecord, Suffix};
use crate::net::ownership::session_of;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Differs {
    /// Behind a cold attach, a predecessor's suffix stands ahead of a suffix of the tenure's own session.
    Ahead { suffix: Suffix },
    /// A suffix of another session stands in the chain, and the record the tenure started from held none of
    /// that session.
    Entered { suffix: Suffix },
    /// A predecessor's certified end stands above `loaded`, the higher of the end the tenure's load raised and
    /// the one the tenure started from.
    Raised { suffix: Suffix, loaded: u64 },
    /// A predecessor's suffix holds another range than the tenure started from, or a lower certified end.
    Moved { suffix: Suffix },
}

/// Holds one read against the target: each suffix of another session than the tenure's against the record the
/// tenure started from and the ends its load raised.
fn differs(seen: &Seen<'_>) -> Option<Differs> {
    let known = seen.known;
    let (chain, started) = (seen.record.ancestry, known.start.ancestry);
    let chain = chain.as_slice();
    for (at, suffix) in chain.iter().enumerate() {
        if suffix.session == known.session {
            continue;
        }
        let suffix = *suffix;
        let own_behind = (chain[at + 1..].iter()).any(|later| later.session == known.session);
        if !known.warm && own_behind {
            return Some(Differs::Ahead { suffix });
        }
        let mut start = started.as_slice().iter();
        let Some(start) = start.find(|start| start.session == suffix.session) else {
            return Some(Differs::Entered { suffix });
        };
        let raised = (known.loaded.iter()).find(|(session, _)| *session == suffix.session);
        let loaded = raised.map_or(start.certified, |(_, end)| (*end).max(start.certified));
        if suffix.certified > loaded {
            return Some(Differs::Raised { suffix, loaded });
        }
        let range = (suffix.start, suffix.end) == (start.start, start.end);
        if !range || suffix.certified < start.certified {
            return Some(Differs::Moved { suffix });
        }
    }
    None
}

/// The control's record behind a warm load: the read, while its chain is one predecessor's suffix, with that
/// suffix's reserved and certified ends one block past its end, which the load read whole.
fn raised_behind_the_load(seen: &Seen<'_>) -> Option<ShardRecord> {
    let [suffix] = seen.record.ancestry.as_slice() else {
        return None;
    };
    let end = suffix.end + 1;
    let raised = Suffix {
        certified: end,
        end,
        ..*suffix
    };
    (suffix.session != seen.known.session).then_some(ShardRecord {
        ancestry: Ancestry::new(&[raised]).expect("one suffix"),
        ..seen.record
    })
}

/// The control's record behind a cold attach: the read, once its chain is the tenure's own suffix alone, with
/// one block of the generation's first session ahead of that suffix, from the cut.
fn ahead_on_a_cold_attach(seen: &Seen<'_>) -> Option<ShardRecord> {
    let [own] = seen.record.ancestry.as_slice() else {
        return None;
    };
    let cut = seen.record.cut;
    let first = Suffix {
        session: session_of(seen.known.own.generation.get() as u32, 2),
        start: cut,
        certified: cut,
        end: cut + 1,
    };
    let start = own.start.max(first.end);
    let behind = Suffix {
        start,
        certified: own.certified.max(start),
        end: own.end.max(start + 1),
        ..*own
    };
    (own.session == seen.known.session && first.session < own.session).then_some(ShardRecord {
        ancestry: Ancestry::new(&[first, behind]).expect("two suffixes"),
        ..seen.record
    })
}

/// What `differs` read behind the raw write of a control's run over `scenario`, and the count of the reads
/// ahead of it at which it read a target.
fn planted(scenario: Scenario, plant: super::Plant) -> (Option<Differs>, usize) {
    let (mut behind, mut ahead) = (None, 0);
    let mut judge = |seen: &Seen<'_>| {
        let read = differs(seen);
        match seen.call.starts_with("the control's raw write") {
            true => behind = Some(read),
            false if behind.is_none() => ahead += usize::from(read.is_some()),
            false => {}
        }
        behind.is_some()
    };
    let plan = Plan {
        plants: [Some(plant), None],
        ..Plan::default()
    };
    let ran = run(scenario, plan, &mut judge);
    assert_eq!(
        ran.planted, 1,
        "premise: the run reached the control's state"
    );
    (behind.expect("the raw write was read"), ahead)
}

/// The premise of a scenario's first run. Behind the warm load, the load raised the predecessor's end above the
/// one the tenure started from, and the tenure's opening sent that end. Behind the cold attach, the tenure
/// stands at an `E` that an earlier session stands below, and sent a suffix of its own.
fn opened(scenario: Scenario, first: &super::Ran) {
    let known = &first.known;
    let sent = |of: &dyn Fn(&Suffix) -> bool| {
        let mut chains = first.sent.iter().map(|(_, send)| send.record.ancestry);
        chains.any(|chain| chain.as_slice().iter().any(of))
    };
    match scenario {
        Scenario::Warm => {
            let [(session, end)] = known.loaded[..] else {
                panic!("premise: the load raised one end, {:?}", known.loaded);
            };
            let started = known.start.ancestry;
            let started = started
                .as_slice()
                .iter()
                .find(|suffix| suffix.session == session);
            let started = started.expect("premise: the start holds the predecessor's suffix");
            assert!(
                known.warm && started.certified < end,
                "premise: {started:?}"
            );
            assert!(
                sent(&|suffix| (suffix.session, suffix.certified) == (session, end)),
                "premise: the opening certified the predecessor's end"
            );
        }
        Scenario::Cold | Scenario::Fresh => {
            assert!(
                !known.warm && known.own.attempts > 1,
                "premise: {:?}",
                known.own
            );
            assert!(
                sent(&|suffix| suffix.session == known.session),
                "premise: the tenure recorded a suffix of its own"
            );
        }
    }
}

#[test]
fn no_writer_and_no_order_changes_a_predecessors_suffix_beside_the_tenures_load() {
    for scenario in [Scenario::Warm, Scenario::Cold] {
        let mut reads = 0_usize;
        let mut judge = |seen: &Seen<'_>| {
            reads += 1;
            let (chain, version) = (seen.record.ancestry, seen.version);
            let (start, loaded) = (seen.known.start.ancestry, &seen.known.loaded);
            assert_eq!(
                differs(seen),
                None,
                "{scenario:?}, {}: version {version:?} reads the chain {chain:?}; the tenure started from \
                 {start:?} and its load raised {loaded:?}",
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
        opened(scenario, &first);
    }
}

#[test]
fn control_a_raw_write_of_a_predecessors_end_above_the_load_reads_as_the_target() {
    let (behind, ahead) = planted(Scenario::Warm, raised_behind_the_load);
    assert_eq!(ahead, 0, "no read ahead of the raw write is a target");
    assert!(matches!(behind, Some(Differs::Raised { .. })), "{behind:?}");
}

#[test]
fn control_a_raw_write_of_a_predecessors_suffix_ahead_of_a_cold_tenures_own_reads_as_the_target() {
    let (behind, ahead) = planted(Scenario::Cold, ahead_on_a_cold_attach);
    assert_eq!(ahead, 0, "no read ahead of the raw write is a target");
    assert!(matches!(behind, Some(Differs::Ahead { .. })), "{behind:?}");
}
