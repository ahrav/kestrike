use super::super::device::sim::{Origin, SimControl, SimDisk};
use super::super::readiness::State;
use super::super::recovery::MetadataOutcome;
use super::super::volume_fixture::{BUFFER, DEPTH, TICK, device_with, fixture_format};
use super::bootstrap_tests::{arena, attach_with, read_starts, run, writes};
use super::fence::UNGATED;
use super::gate_fixture::{medium, reserving, ticks};
use super::volume_tests::storage as plain;
use super::{Fenced, GateRefusal};
use crate::storage::ServingAuthority;

pub(super) struct Ungated;

impl Drop for Ungated {
    fn drop(&mut self) {
        UNGATED.set(true);
    }
}

pub(super) fn gated() -> Ungated {
    UNGATED.set(false);
    Ungated
}

fn single_reach() -> (SimDisk, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(
        super::gate_fixture::own(),
        crate::failover::records::Reach::Instance,
    );
    (disk, control)
}

#[test]
fn a_single_reach_driver_passes_the_gate_with_the_ungated_pass_cleared() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture());
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
    assert_eq!(volume.readiness(), State::Loading);
    assert_eq!(
        control.refused(Origin::Model),
        0,
        "no medium command reached the device before the gate's admission"
    );
    assert_eq!(
        read_starts(&control),
        [0, 4096],
        "the probes follow the gate"
    );
    volume.format_from(fixture_format).expect("formats");
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
    assert_eq!(writes(&control), [0, 4096]);
}

#[test]
fn a_single_reach_gate_passes_the_pending_value_the_authority_holds() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let authority = ServingAuthority::fixture_pre_boundary();
    assert!(authority.pending_fence.is_some());
    let mut volume = attach_with(&storage, &arena, disk, authority);
    ticks(&mut volume, &control, 32);
    assert!(volume.metadata.fenced.is_some(), "the gate passed");
    assert_eq!(volume.readiness(), State::Loading);
    assert_eq!(control.refused(Origin::Model), 0);
}

#[test]
fn a_single_reach_gate_waits_while_the_authority_holds_neither_a_token_nor_a_pending_value() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture_standby());
    ticks(&mut volume, &control, 32);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
    assert_eq!(volume.readiness(), State::Detached);
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_driver_that_states_reservation_limits_and_single_reach_ends_unfenced_unsupported() {
    both_statements_refuse_unsupported(ServingAuthority::fixture());
    both_statements_refuse_unsupported(ServingAuthority::fixture_pre_boundary());
}

fn both_statements_refuse_unsupported(authority: ServingAuthority) {
    let (arena, storage) = (super::gate_fixture::arena(), plain(2));
    let (disk, control) = single_reach();
    let (disk, registry) = reserving(disk);
    let volume = super::Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut super::super::ledger::EngineBudget::new(1 << 25),
    );
    let mut volume = volume.map_err(|(error, _)| error).expect("attach");
    ticks(&mut volume, &control, 32);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported)
    );
    assert!(registry.borrow().log.is_empty(), "no Register is issued");
    assert_eq!(medium(&control), 0);
    assert_eq!(volume.readiness(), State::Withheld);
}

#[test]
fn a_statement_that_ends_before_the_gate_step_refuses_unsupported_with_no_medium_command() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut authority = ServingAuthority::fixture();
    authority.pending_fence = Some(Fenced::assumed());
    let mut volume = attach_with(&storage, &arena, disk, authority);
    control.set_gone();
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported)
    );
    assert_eq!(medium(&control), 0);
}

fn neither_statement_refuses_unsupported(ungated: bool) {
    let _gated = gated();
    UNGATED.set(ungated);
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture());
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported),
        "a driver that states neither statement refuses Unsupported"
    );
    assert_eq!(medium(&control), 0);
}

#[test]
#[should_panic(expected = "a driver that states neither statement refuses Unsupported")]
fn negative_control_the_ungated_pass_left_set_passes_a_driver_that_states_neither() {
    neither_statement_refuses_unsupported(true);
}

#[test]
fn the_simulated_disk_stating_single_reach_refuses_the_medium_until_its_admission() {
    use super::super::device::{CommandToken, DeviceRange, Disk, DmaRange, RefusalReason};
    let (mut disk, control) = single_reach();
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(std::ptr::NonNull::from(&mut page).cast(), 0, 4096);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the refused submits leave `page` with the caller, and `page` outlives the accepted read, which the
    // device holds until its completion; the disk is dropped before `page`.
    let (read, write) = unsafe {
        (
            disk.submit_read(CommandToken::from_raw(1), device, memory),
            disk.submit_write(CommandToken::from_raw(2), device, memory),
        )
    };
    let refused = [read, write].map(|answer| answer.map_err(|refusal| refusal.reason));
    assert_eq!(refused, [Err(RefusalReason::NotVerified); 2]);
    assert_eq!(control.refused(Origin::Model), 2);
    let own = super::gate_fixture::own();
    assert_eq!(disk.single_reach().map(|reach| reach.own()), Some(own));
    disk.admit_medium(&Fenced::assumed_for(own));
    // SAFETY: as above.
    let read = unsafe { disk.submit_read(CommandToken::from_raw(3), device, memory) };
    assert_eq!(read.map_err(|refusal| refusal.reason), Ok(()));
    assert_eq!(disk.single_reach().map(|reach| reach.own()), Some(own));
    let _ = disk.quiesce();
    assert!(
        disk.single_reach().is_none(),
        "a quiesce ends the statement"
    );
    drop(disk);
}

#[test]
fn a_later_attach_passes_its_gate_on_its_own_sequence_s_fence_with_an_earlier_fence_held_beside_it()
{
    use crate::failover::restart::tests as restart_fixture;
    use crate::failover::single_reach::tests::{
        Script, instance, restart_for, restart_store, single,
    };
    use crate::storage::gate_fixture::{ZeroClock, bounds_of, limits};
    let _gated = gated();
    let store = restart_store(single(restart_fixture::shard_record(3), instance()));
    let own = restart_fixture::own();
    let restarted = |store: &crate::storage::store::sim::Shared| {
        let (restarted, _) = restart_for(restart_fixture::restart().holder, instance())
            .run(
                &mut crate::storage::store_tests::client(store),
                &restart_fixture::sample(),
                &mut Script::new(own),
            )
            .expect("the restart reaches FB");
        let (authority, _) =
            ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), restarted);
        authority
    };
    let mut first = restarted(&store);
    let kept = first
        .take_pending_fence()
        .expect("the first attach's fence");
    let earlier = first.session().get();
    drop(first);
    let later = restarted(&store);
    assert!(
        later.session().get() > earlier,
        "the later attach's own bump"
    );
    assert!(later.pending_fence.is_some(), "its own sequence's fence");
    let session = later.session().get();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(own, instance());
    let mut volume = attach_with(&storage, &arena, disk, later);
    ticks(&mut volume, &control, 32);
    assert!(volume.metadata.fenced.is_some(), "the gate passed");
    assert!(
        volume.authority.pending_fence.is_none(),
        "the gate took the later attach's own fence"
    );
    assert_eq!(
        volume.authority.session().get(),
        session,
        "it serves the later session"
    );
    assert_eq!(kept.own(), own, "the held fence names the same pair");
}
