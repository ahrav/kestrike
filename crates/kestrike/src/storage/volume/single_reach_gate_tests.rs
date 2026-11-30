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

struct Ungated;

impl Drop for Ungated {
    fn drop(&mut self) {
        UNGATED.set(true);
    }
}

fn gated() -> Ungated {
    UNGATED.set(false);
    Ungated
}

fn single_reach() -> (SimDisk, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(super::gate_fixture::own());
    (disk, control)
}

#[test]
fn a_single_reach_driver_passes_the_gate_with_the_ungated_pass_cleared_and_no_reservation_command()
{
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
    let (arena, storage) = (super::gate_fixture::arena(), plain(2));
    let (disk, control) = single_reach();
    let (disk, registry) = reserving(disk);
    let volume = super::Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        ServingAuthority::fixture(),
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
    control.set_gone();
    let mut authority = ServingAuthority::fixture();
    authority.pending_fence = Some(Fenced::assumed());
    let mut volume = attach_with(&storage, &arena, disk, authority);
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
fn a_driver_that_states_neither_statement_refuses_unsupported() {
    neither_statement_refuses_unsupported(false);
}

#[test]
#[should_panic(expected = "a driver that states neither statement refuses Unsupported")]
fn negative_control_the_ungated_pass_left_set_passes_a_driver_that_states_neither() {
    neither_statement_refuses_unsupported(true);
}
