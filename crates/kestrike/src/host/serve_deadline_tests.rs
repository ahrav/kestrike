//! The fixture expects `bring_up` to return `Err` when the clock reaches `PAST` while the device holds a root read.

use std::cell::Cell;

use super::tests::{
    SuffixEncoder, Wire, attachment, endpoint, inline, release, restarted, turns, unread,
    warm_volume, warm_volume_from,
};
use super::{Custody, bring_up};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::tests::shard_now;
use crate::host::fallback::tests::fall_back;
use crate::host::fallback::{Fallback, Held, Verdict};
use crate::host::recover_tests::own_holds;
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate};
use crate::storage::device::sim::{Captured, Media, SimControl};
use crate::storage::device::{BlockWrite, CommandToken, Operation};
use crate::storage::gate_fixture::{Ticking, arena_with};
use crate::storage::owner_fixture::set_clock;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::OneBlock;
use crate::storage::warm_sim::{storage_sampled, suffix_block};
use crate::storage::{EngineBudget, IO_UNIT, MetadataOutcome};

const T0: u64 = 9_000_000_000;
const PAST: u64 = T0 + 3_600_000_000_000;
const ROOT_BYTES: u64 = crate::failover::records::ROOT_UNITS * IO_UNIT as u64;

pub(super) fn beyond_root(control: &SimControl) -> usize {
    (control.capture().events.iter())
        .filter(|event| {
            matches!(event, Captured::Submitted { operation: Operation::Read, device, .. }
                if device.start() >= ROOT_BYTES)
        })
        .count()
}

fn root_reads(control: &SimControl) -> Vec<CommandToken> {
    (control.capture().events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } if device.start() < ROOT_BYTES => Some(token),
            _ => None,
        })
        .collect()
}

#[derive(Debug)]
struct Seen {
    exit: Exit,
    target: crate::failover::retire::Target,
    outcome: Option<MetadataOutcome>,
    verdict: Option<Verdict>,
    fallen: Fallback,
    held: bool,
    loaded_before: bool,
}

fn held_bring_up(store: &Shared, media: &Media, nth_root_read: usize) -> Seen {
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (tenure, control) = restarted((store, &registry, media), &arena, &clock);
    let target = tenure.authority.session().target();
    let given = tenure.warm().map(crate::storage::WarmSource::named);
    let volume_storage = storage_sampled(T0);
    let held = Cell::new(None);
    let loaded_before = Cell::new(false);
    let mut turn = turns(&control);
    let now_us = || {
        if held.get().is_none()
            && let Some(&token) = root_reads(&control).get(nth_root_read)
        {
            control.hold(token);
            held.set(Some(token));
            loaded_before.set(beyond_root(&control) > 0);
        } else if held.get().is_some() {
            set_clock(&volume_storage, &[Some(PAST)]);
        }
        turn()
    };
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            tenure,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            now_us,
            unread(&crate::host::link::Link::default()),
        )
    });
    let Err(mut unbrought) = brought else {
        panic!("the bring-up reached Live");
    };
    let verdict = unbrought.verdict.as_ref().map(|decided| decided.verdict());
    let outcome = match &unbrought.custody {
        Custody::Driver { .. } => None,
        Custody::Volume { volume, .. } => Some(volume.metadata_outcome()),
        Custody::Owner(owner) => Some(owner.volume_metadata_outcome()),
    };
    let exit = unbrought.exit.clone();
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    let fallen = fall_back(
        &HostGate::qualified(),
        &mut unbrought,
        &mut client(store),
        given,
        &mut recovery,
    );
    let seen = Seen {
        exit,
        target,
        outcome,
        verdict,
        fallen,
        held: held.get().is_some(),
        loaded_before: loaded_before.get(),
    };
    if let Some(token) = held.get() {
        control.release(token);
    }
    drop(release(unbrought.custody, &control));
    seen
}

fn ended_held(case: &str, store: &Shared, seen: &Seen) {
    assert!(seen.held, "{case}: premise: the device held the root read");
    assert_eq!(
        seen.outcome,
        Some(MetadataOutcome::Bootstrapping),
        "{case}: {seen:?}"
    );
    assert_eq!(
        seen.exit,
        Exit::Held {
            recovery: seen.target
        },
        "{case}: {seen:?}"
    );
    assert_eq!(
        seen.verdict,
        Some(Verdict::Hold(Held::Outcome)),
        "{case}: the bring-up stored a hold on the outcome: {seen:?}"
    );
    assert_eq!(
        seen.fallen,
        Fallback::Held(Held::Outcome),
        "{case}: the fallback holds on the stored verdict: {seen:?}"
    );
    assert!(
        shard_now(store).checkpoint.is_some(),
        "{case}: the record keeps its checkpoint named"
    );
}

#[test]
fn a_bring_up_whose_root_gate_probe_is_held_past_the_bound_returns_held_with_the_checkpoint_named()
{
    let (store, media) = warm_volume();
    let named = shard_now(&store).checkpoint;
    let seen = held_bring_up(&store, &media, 0);
    ended_held("the root gate's probe", &store, &seen);
    assert!(
        !seen.loaded_before,
        "premise: the probe precedes every load read"
    );
    assert_eq!(shard_now(&store).checkpoint, named);
}

#[test]
fn a_bring_up_whose_cold_root_read_is_held_behind_a_refused_load_returns_held_with_the_checkpoint_named()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, media, _) = warm_volume_from(0, &[suffix_block as SuffixEncoder]);
    let named = shard_now(&store).checkpoint;
    let seen = held_bring_up(&store, &media, 2);
    ended_held("a cold-root read behind a refused load", &store, &seen);
    assert!(
        seen.loaded_before,
        "premise: the held root read follows the load's reads"
    );
    assert_eq!(shard_now(&store).checkpoint, named);
}
