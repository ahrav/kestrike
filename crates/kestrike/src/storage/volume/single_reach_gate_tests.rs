use super::super::device::sim::{Origin, SimControl, SimDisk};
use super::super::readiness::State;
use super::super::recovery::MetadataOutcome;
use super::super::volume_fixture::{BUFFER, DEPTH, MEDIA, TICK, device_with, fixture_format};
use super::bootstrap_tests::{arena, attach_with, over, read_starts, run, writes};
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

fn passes_then_formats(disk: SimDisk, control: &SimControl) {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture());
    assert_eq!(run(&mut volume, control), MetadataOutcome::Unformatted);
    assert_eq!(volume.readiness(), State::Loading);
    assert_eq!(
        control.refused(Origin::Model),
        0,
        "no medium command reached the device before the gate's admission"
    );
    assert_eq!(
        read_starts(control),
        [0, 4096],
        "the probes follow the gate"
    );
    assert_eq!(control.admissions(), 1, "the gate pass admits the medium");
    volume.format_from(fixture_format).expect("formats");
    assert_eq!(run(&mut volume, control), MetadataOutcome::Open);
    assert_eq!(writes(control), [0, 4096]);
    assert_eq!(
        control.admissions(),
        1,
        "the format and the open admit nothing further"
    );
}

#[test]
fn a_single_reach_driver_passes_the_gate_with_the_ungated_pass_cleared() {
    let (disk, control) = single_reach();
    passes_then_formats(disk, &control);
}

const ROOT_SEED: u64 = 0x0705_5eed_0000_0001;

fn arbitrary_roots(seed: u64) -> super::super::device::sim::Media {
    let store = super::super::device::sim::media(MEDIA);
    let mut stream = crate::storage::seeded::SplitMix64::new(seed);
    for word in store.borrow_mut()[..2 * 4096].as_chunks_mut::<8>().0 {
        *word = stream.next_u64().to_le_bytes();
    }
    store
}

#[test]
fn a_single_reach_driver_over_root_slots_of_arbitrary_bytes_formats_as_over_zeroed_media() {
    let store = arbitrary_roots(ROOT_SEED);
    assert!(store.borrow()[..2 * 4096].iter().any(|&byte| byte != 0));
    let (disk, control) = over(&store);
    control.state_single_reach(super::gate_fixture::own());
    passes_then_formats(disk, &control);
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
    assert!(volume.table.single_reach().is_some());
    assert_eq!(
        volume.gate_step(),
        0,
        "a gate step under neither a token nor a pending value waits"
    );
    assert!(
        volume.metadata.fenced.is_none(),
        "a waiting gate mints nothing"
    );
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
fn a_single_reach_gate_ends_not_holder_for_a_pending_value_or_token_of_another_pair() {
    let own = super::gate_fixture::own();
    let foreign = super::gate_fixture::foreign();
    let other_key = crate::failover::evidence::Pair {
        key: foreign.key,
        ..own
    };
    let other_host = crate::failover::evidence::Pair {
        exhid: foreign.exhid,
        ..own
    };
    let pending = |pair| {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_for(pair));
        authority
    };
    let cases = [
        (pending(other_key), own),
        (pending(other_host), own),
        (ServingAuthority::fixture(), other_key),
        (ServingAuthority::fixture(), other_host),
        (pending_under_a_token_of(other_key, own), own),
        (pending_under_a_token_of(other_host, own), own),
        (pending_under_a_token_of(other_key, other_key), own),
        (pending_under_a_token_of(other_host, other_host), own),
    ];
    for (authority, stated) in cases {
        let _gated = gated();
        let (arena, storage) = (arena(), plain(2));
        let (disk, control) = device_with(7, BUFFER);
        control.state_single_reach(stated);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        let stated = volume.table.single_reach().map(|reach| reach.own());
        let token = volume.serving_token().map(|token| (token.exhid, token.key));
        let pending = volume.authority.pending_fence.as_ref().map(Fenced::own);
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::NotHolder),
            "statement {stated:?}, token {token:?}, pending {pending:?}"
        );
        assert!(volume.metadata.fenced.is_none());
        assert_eq!(
            volume.authority_state(),
            crate::failover::serving::State::PreBoundary,
            "statement {stated:?}, token {token:?}, pending {pending:?}: the machine crossed no boundary"
        );
        assert_eq!(
            control.admissions(),
            0,
            "statement {stated:?}, token {token:?}, pending {pending:?}"
        );
        assert_eq!(medium(&control), 0);
    }
}

fn pending_under_a_token_of(
    held: crate::failover::evidence::Pair,
    pending: crate::failover::evidence::Pair,
) -> ServingAuthority {
    let mut authority = ServingAuthority::fixture_pair_under(
        super::gate_fixture::limits(),
        crate::storage::next_session(),
        held,
    );
    authority.pending_fence = Some(Fenced::assumed_for(pending));
    authority
}

#[test]
fn a_pending_value_under_a_held_token_of_another_pair_ends_not_holder_on_the_reservation_arm() {
    let own = super::gate_fixture::own();
    let foreign = super::gate_fixture::foreign();
    let others = [
        crate::failover::evidence::Pair {
            key: foreign.key,
            ..own
        },
        crate::failover::evidence::Pair {
            exhid: foreign.exhid,
            ..own
        },
    ];
    for held in others {
        let (arena, storage) = (super::gate_fixture::arena(), plain(2));
        let (mut volume, control, registry) = super::gate_fixture::attach_reserving(
            &storage,
            &arena,
            pending_under_a_token_of(held, own),
        );
        assert!(volume.table.reservation_limits().is_some());
        assert!(volume.table.single_reach().is_none());
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::NotHolder),
            "token {held:?}"
        );
        assert!(volume.metadata.fenced.is_none(), "token {held:?}");
        assert_eq!(
            volume.authority_state(),
            crate::failover::serving::State::PreBoundary,
            "token {held:?}: the machine crossed no boundary"
        );
        assert!(
            registry.borrow().admissions.is_empty(),
            "token {held:?}: the refused gate admits nothing"
        );
        assert!(registry.borrow().log.is_empty(), "token {held:?}");
        assert_eq!(medium(&control), 0, "token {held:?}");
    }
}

#[test]
fn a_pending_value_under_a_held_token_of_another_pair_ends_not_holder_on_the_ungated_branch() {
    let own = super::gate_fixture::own();
    let foreign = super::gate_fixture::foreign();
    let others = [
        crate::failover::evidence::Pair {
            key: foreign.key,
            ..own
        },
        crate::failover::evidence::Pair {
            exhid: foreign.exhid,
            ..own
        },
    ];
    for held in others {
        assert!(UNGATED.get(), "the test-only ungated pass is set");
        let (arena, storage) = (arena(), plain(2));
        let (disk, control) = device_with(7, BUFFER);
        let mut volume = attach_with(&storage, &arena, disk, pending_under_a_token_of(held, own));
        assert!(volume.table.reservation_limits().is_none());
        assert!(volume.table.single_reach().is_none());
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::NotHolder),
            "token {held:?}"
        );
        assert!(volume.metadata.fenced.is_none(), "token {held:?}");
        assert_eq!(
            volume.authority_state(),
            crate::failover::serving::State::PreBoundary,
            "token {held:?}: the machine crossed no boundary"
        );
        assert_eq!(control.admissions(), 0, "token {held:?}");
        assert_eq!(medium(&control), 0, "token {held:?}");
    }
}

#[test]
fn the_ungated_pass_under_a_held_token_of_another_pair_passes_for_that_pair_and_admits_once() {
    let held = super::gate_fixture::foreign();
    assert_ne!(held, super::gate_fixture::own());
    assert!(UNGATED.get(), "the test-only ungated pass is set");
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    let authority = ServingAuthority::fixture_pair_under(
        super::gate_fixture::limits(),
        crate::storage::next_session(),
        held,
    );
    assert!(authority.pending_fence.is_none());
    let mut volume = attach_with(&storage, &arena, disk, authority);
    assert!(volume.table.reservation_limits().is_none());
    assert!(volume.table.single_reach().is_none());
    ticks(&mut volume, &control, 32);
    assert!(
        !matches!(volume.metadata_outcome(), MetadataOutcome::Unfenced(_)),
        "{:?}",
        volume.metadata_outcome()
    );
    assert_eq!(
        volume.metadata.fenced.as_ref().map(Fenced::own),
        Some(held),
        "the gate passed for the held token's pair"
    );
    assert_eq!(control.admissions(), 1);
}

#[test]
fn the_driver_s_admission_follows_the_machine_s_boundary_crossing() {
    use crate::failover::serving::State as Serving;
    let (arena, storage) = (super::gate_fixture::arena(), plain(2));
    let (mut volume, control, registry) =
        super::gate_fixture::attach_reserving(&storage, &arena, ServingAuthority::fixture());
    registry.borrow_mut().admission_panics = true;
    assert_eq!(volume.authority_state(), Serving::PreBoundary);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ticks(&mut volume, &control, 32);
    }));
    assert!(unwound.is_err(), "the gate reached the driver's admission");
    assert_eq!(registry.borrow().admissions.len(), 1);
    assert_eq!(
        volume.authority_state(),
        Serving::Recovering,
        "the machine crossed its boundary ahead of the driver's admission"
    );
}

#[test]
fn a_statement_that_begins_while_the_gate_s_report_is_outstanding_ends_unfenced_unsupported() {
    use super::metadata::Phase;
    for owner_turn in [false, true] {
        let (arena, storage) = (super::gate_fixture::arena(), plain(2));
        let (mut volume, control, registry) =
            super::gate_fixture::attach_reserving(&storage, &arena, ServingAuthority::fixture());
        registry.borrow_mut().budget = Some(2);
        ticks(&mut volume, &control, 32);
        assert!(
            matches!(
                volume.metadata.phase,
                Phase::Gate {
                    step: super::GateStep::Report,
                    pending: Some(_),
                }
            ),
            "the Register and the Acquire completed and the Report is outstanding: {:?}",
            registry.borrow().log
        );
        assert!(volume.table.single_reach().is_none());
        {
            let mut registry = registry.borrow_mut();
            registry.reach_at_report = Some((control.clone(), super::gate_fixture::own()));
            registry.budget = None;
        }
        let mut out = Vec::with_capacity(16);
        control.tick(64);
        if owner_turn {
            volume.poll_terminals(0, &out);
        } else {
            let _ = volume.poll_storage(0, &mut out);
        }
        assert!(
            registry.borrow().reach_at_report.is_none(),
            "owner turn {owner_turn}: the statement began inside the poll that delivered the Report"
        );
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::Unsupported),
            "owner turn {owner_turn}: the verdict reads the statement as it stands at the verdict"
        );
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::Unsupported)
        );
        assert!(volume.metadata.fenced.is_none());
        assert!(
            registry.borrow().admissions.is_empty(),
            "the refused gate admits nothing"
        );
        assert_eq!(
            registry.borrow().log,
            super::gate_fixture::gate_log(),
            "the gate issued its three commands and no other"
        );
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
    assert!(
        registry.borrow().admissions.is_empty(),
        "the refused gate admits nothing"
    );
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
fn a_single_reach_gate_admits_the_medium_once_on_a_pass_and_never_on_a_wait_or_a_refusal() {
    let (own, foreign) = (super::gate_fixture::own(), super::gate_fixture::foreign());
    let (disk, control) = single_reach();
    passes_then_formats(disk, &control);
    let pending = |pair| {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_for(pair));
        authority
    };
    let (not_holder, unsupported) = (GateRefusal::NotHolder, GateRefusal::Unsupported);
    let cases = [
        ("a pending value", pending(own), own, false, Ok(1)),
        (
            "neither",
            ServingAuthority::fixture_standby(),
            own,
            false,
            Ok(0),
        ),
        (
            "another pair's pending value",
            pending(foreign),
            own,
            false,
            Err(not_holder),
        ),
        (
            "another pair's token",
            ServingAuthority::fixture(),
            foreign,
            false,
            Err(not_holder),
        ),
        (
            "an ended statement under a token",
            ServingAuthority::fixture(),
            own,
            true,
            Err(unsupported),
        ),
        (
            "an ended statement under a pending value",
            pending(own),
            own,
            true,
            Err(unsupported),
        ),
    ];
    for (case, authority, stated, ends, expected) in cases {
        let _gated = gated();
        let (arena, storage) = (arena(), plain(2));
        let (disk, control) = device_with(7, BUFFER);
        control.state_single_reach(stated);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        if ends {
            control.set_gone();
        }
        ticks(&mut volume, &control, 32);
        let _ = volume.gate_step();
        let refusal = match volume.metadata_outcome() {
            MetadataOutcome::Unfenced(refusal) => Some(refusal),
            _ => None,
        };
        assert_eq!(refusal, expected.err(), "{case}");
        let admissions = expected.unwrap_or(0);
        assert_eq!(control.admissions(), admissions, "{case}");
        assert_eq!(volume.metadata.fenced.is_some(), admissions == 1, "{case}");
        assert_eq!(medium(&control), 0, "{case}");
    }
}

#[test]
fn a_single_reach_gate_passes_a_pending_value_under_a_held_token_of_the_same_pair() {
    let _gated = gated();
    let own = super::gate_fixture::own();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut volume = attach_with(&storage, &arena, disk, pending_under_a_token_of(own, own));
    let token = volume.serving_token().map(|token| (token.exhid, token.key));
    assert_eq!(token, Some((own.exhid, own.key)));
    let reads = control.statement_reads();
    let _ = volume.gate_step();
    assert!(volume.metadata.fenced.is_some(), "the gate step passed");
    assert!(
        volume.authority.pending_fence.is_none(),
        "the gate step took the pending value"
    );
    assert_eq!(
        control.statement_reads() - reads,
        1,
        "the pending arm reads the statement once to compare the pairs, and a mint would read it again"
    );
    ticks(&mut volume, &control, 32);
    assert_eq!(control.admissions(), 1);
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
}

#[test]
fn a_standby_over_a_driver_that_states_neither_ends_unfenced_unsupported() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture_standby());
    assert!(volume.serving_token().is_none() && volume.authority.pending_fence.is_none());
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported)
    );
    assert!(volume.metadata.fenced.is_none());
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_single_reach_statement_is_judged_ahead_of_the_ungated_pass() {
    assert!(UNGATED.get(), "premise: the ungated pass holds");
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(super::gate_fixture::foreign());
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture());
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::NotHolder)
    );
    assert!(volume.metadata.fenced.is_none());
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
    let _ = disk.quiesce();
    assert!(disk.single_reach().is_none());
    disk.admit_medium(&Fenced::assumed_for(super::gate_fixture::own()));
    refuses_both(&mut disk, device, memory);
    let (mut foreign, _) = single_reach();
    foreign.admit_medium(&Fenced::assumed_for(super::gate_fixture::foreign()));
    refuses_both(&mut foreign, device, memory);
    assert_eq!(control.refused(Origin::Model), 2);
    let (own, other) = (super::gate_fixture::own(), super::gate_fixture::foreign());
    let near = [
        crate::failover::evidence::Pair {
            key: other.key,
            ..own
        },
        crate::failover::evidence::Pair {
            exhid: other.exhid,
            ..own
        },
    ];
    let (mut held, control) = single_reach();
    for (admissions, pair) in near.into_iter().enumerate() {
        held.admit_medium(&Fenced::assumed_for(pair));
        refuses_both(&mut held, device, memory);
        assert_eq!(
            control.refused(Origin::Model),
            2 * (admissions + 1),
            "{pair:?}"
        );
        assert_eq!(held.single_reach().map(|reach| reach.own()), Some(own));
    }
}

#[test]
fn the_volume_s_sources_only_set_the_fence_value_and_test_its_presence() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/storage/volume");
    let allowed = [".is_some()", ".is_none()", " = Some("];
    let (mut sites, mut wrong) = (0, Vec::new());
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (number, line) in text.lines().enumerate() {
            for (at, field) in line.match_indices("metadata.fenced") {
                sites += 1;
                let rest = &line[at + field.len()..];
                if !allowed.iter().any(|use_| rest.starts_with(use_)) {
                    wrong.push(format!("{name}:{}: {}", number + 1, line.trim()));
                }
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert!(
        sites >= 8,
        "the scan read the sites that hold the value: {sites}"
    );
}
