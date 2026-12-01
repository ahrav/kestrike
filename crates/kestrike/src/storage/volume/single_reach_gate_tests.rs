use super::super::device::sim::{Origin, SimControl, SimDisk};
use super::super::readiness::State;
use super::super::recovery::MetadataOutcome;
use super::super::volume_fixture::{BUFFER, DEPTH, TICK, device_with, fixture_format};
use super::bootstrap_tests::{arena, attach_with, read_starts, run, writes};
use super::fence::{UNGATED, gated};
use super::gate_fixture::{medium, reserving, ticks};
use super::volume_tests::storage as plain;
use super::{Fenced, GateRefusal};
use crate::storage::ServingAuthority;

fn single_reach() -> (SimDisk, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(super::gate_fixture::own());
    (disk, control)
}

#[test]
fn a_single_reach_driver_passes_the_gate_with_the_ungated_pass_cleared() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture());
    ticks(&mut volume, &control, 32);
    assert!(volume.metadata.fenced.is_some(), "the gate passed");
    assert!(
        read_starts(&control).is_empty(),
        "no probe precedes the first naming read"
    );
    volume.authority_event(crate::failover::serving::Event::Refresh { at: 0 });
    assert_eq!(volume.serving_window().0, None);
    ticks(&mut volume, &control, 32);
    assert!(
        read_starts(&control).is_empty(),
        "a bare refresh starts no probe"
    );
    crate::host::renewal::read_naming(&mut volume);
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
    let mut authority = ServingAuthority::fixture_pre_boundary();
    authority.pending_fence = Some(Fenced::assumed_record_for(super::gate_fixture::own()));
    let mut volume = attach_with(&storage, &arena, disk, authority);
    ticks(&mut volume, &control, 32);
    assert!(volume.metadata.fenced.is_some(), "the gate passed");
    assert_eq!(volume.readiness(), State::Loading);
    assert_eq!(control.refused(Origin::Model), 0);
}

#[test]
fn a_pending_value_of_the_other_basis_ends_unfenced_unsupported_on_either_driver() {
    let own = super::gate_fixture::own();
    let single = || {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_for(own));
        let (disk, control) = single_reach();
        (authority, disk, control)
    };
    let reserving = || {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_record_for(own));
        let (disk, control) = device_with(7, BUFFER);
        (authority, disk, control)
    };
    for (authority, disk, control) in [single(), reserving()] {
        let _gated = gated();
        let (arena, storage) = (arena(), plain(2));
        let mut volume = attach_with(&storage, &arena, disk, authority);
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::Unsupported)
        );
        assert!(volume.metadata.fenced.is_none());
        assert_eq!(medium(&control), 0);
    }
}

#[test]
fn a_single_reach_gate_waits_while_the_authority_holds_neither_a_token_nor_a_pending_value() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture_standby());
    ticks(&mut volume, &control, 32);
    assert!(
        !volume.metadata_ready(),
        "a waiting single-reach gate reports no metadata work"
    );
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
    assert_eq!(volume.readiness(), State::Detached);
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_driver_that_states_reservation_limits_and_single_reach_ends_unfenced_unsupported() {
    both_statements_refuse_unsupported(ServingAuthority::fixture());
    both_statements_refuse_unsupported(ServingAuthority::fixture_pre_boundary());
    both_statements_refuse_unsupported(ServingAuthority::fixture_standby());
}

#[test]
fn a_single_reach_gate_ends_not_holder_for_a_pending_value_or_token_of_another_key() {
    let other = crate::failover::evidence::Pair {
        key: super::gate_fixture::foreign().key,
        ..super::gate_fixture::own()
    };
    let mut pending = ServingAuthority::fixture_pre_boundary();
    pending.pending_fence = Some(Fenced::assumed_for(other));
    let own = super::gate_fixture::own();
    for (authority, stated) in [(pending, own), (ServingAuthority::fixture(), other)] {
        let _gated = gated();
        let (arena, storage) = (arena(), plain(2));
        let (disk, control) = device_with(7, BUFFER);
        control.state_single_reach(stated);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        let stated = volume.table.single_reach().map(|reach| reach.own());
        let token = volume.serving_token().map(|token| (token.exhid, token.key));
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::NotHolder),
            "statement {stated:?}, token {token:?}"
        );
        assert!(volume.metadata.fenced.is_none());
        assert_eq!(medium(&control), 0);
    }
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

#[test]
#[should_panic(expected = "a driver that states neither statement refuses Unsupported")]
fn negative_control_the_ungated_pass_left_set_passes_a_driver_that_states_neither() {
    let _gated = gated();
    UNGATED.set(true);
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

/// `refuses_both` submits one read, checks its refusal, then one write over the same range and checks its refusal.
fn refuses_both(
    disk: &mut SimDisk,
    device: super::super::device::DeviceRange,
    memory: super::super::device::DmaRange,
) {
    use super::super::device::{CommandToken, Disk, RefusalReason};
    // SAFETY: a refused read leaves `memory` with the caller, and the assertion ends the test before a second
    // command reaches the range; the caller's page outlives the disk.
    let read = unsafe { disk.submit_read(CommandToken::from_raw(1), device, memory) };
    assert_eq!(
        read.map_err(|refusal| refusal.reason),
        Err(RefusalReason::NotVerified)
    );
    // SAFETY: as above.
    let write = unsafe { disk.submit_write(CommandToken::from_raw(2), device, memory) };
    assert_eq!(
        write.map_err(|refusal| refusal.reason),
        Err(RefusalReason::NotVerified)
    );
}

#[test]
fn the_simulated_disk_stating_single_reach_refuses_the_medium_until_its_admission() {
    use super::super::device::sim::QuiesceMode;
    use super::super::device::{CommandToken, DeviceRange, Disk, DmaRange, QuiesceStatus};
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(std::ptr::NonNull::from(&mut page).cast(), 0, 4096);
    let device = DeviceRange::new(0, 4096).unwrap();
    let (mut disk, control) = single_reach();
    refuses_both(&mut disk, device, memory);
    assert_eq!(control.refused(Origin::Model), 2);
    let own = super::gate_fixture::own();
    assert_eq!(disk.single_reach().map(|reach| reach.own()), Some(own));
    disk.admit_medium(&Fenced::assumed_for(own));
    // SAFETY: `page` outlives the accepted read: the reset quiesce below returns `Stopped` and clears it before the
    // test ends, and `page` is declared ahead of the disk.
    let read = unsafe { disk.submit_read(CommandToken::from_raw(3), device, memory) };
    assert_eq!(read.map_err(|refusal| refusal.reason), Ok(()));
    assert_eq!(disk.single_reach().map(|reach| reach.own()), Some(own));
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert!(
        disk.single_reach().is_none(),
        "a quiesce ends the statement"
    );
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
}

#[test]
fn the_simulated_disk_keeps_its_medium_closed_after_a_quiesce_or_a_foreign_admission() {
    use super::super::device::{DeviceRange, Disk, DmaRange};
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(std::ptr::NonNull::from(&mut page).cast(), 0, 4096);
    let device = DeviceRange::new(0, 4096).unwrap();
    let (mut disk, control) = single_reach();
    let _ = disk.quiesce();
    assert!(disk.single_reach().is_none());
    disk.admit_medium(&Fenced::assumed_for(super::gate_fixture::own()));
    refuses_both(&mut disk, device, memory);
    let (mut foreign, _) = single_reach();
    foreign.admit_medium(&Fenced::assumed_for(super::gate_fixture::foreign()));
    refuses_both(&mut foreign, device, memory);
    assert_eq!(control.refused(Origin::Model), 2);
}
