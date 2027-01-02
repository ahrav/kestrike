use super::super::super::device::RefusalReason;
use super::super::super::device::sim::media;
use super::super::super::device::{
    AtomicsRefusal, DeriveRefusal, DeviceStatus, PoolKind, PoolSpec, ProfileRefusal, SupplyRefusal,
};
use super::super::super::recovery::checkpoint::ReadEnd;
use super::super::super::recovery::{
    FormatId, LoadCause, LoadRefusal, MetadataOutcome, Root, Slot,
};
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::{BUFFER, DEPTH, MEDIA, TICK, device_with};
use super::super::bootstrap_tests::{FORMAT, LAYOUT, arena, attach, over, place, run, writes};
use super::super::gate_fixture::{attach_reserving, medium, ticks};
use super::super::volume_tests::storage as plain;
use super::super::{AttachError, GateRefusal, GateStep, ServingAuthority, Volume};
use super::OpenReason;
use crate::failover::evidence::NotSole;
use crate::failover::serving::Event;
use crate::storage::{BufferArena, EngineBudget, WorkBudget};

fn attach_refusal(
    storage: &crate::storage::Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
) -> Option<AttachError> {
    let (disk, _control) = device_with(7, BUFFER);
    Volume::attach(
        storage,
        arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .err()
    .map(|(error, _)| error)
}

#[test]
fn attach_error_torn_down() {
    let mut storage = plain(2);
    storage.close();
    let _ = storage.finalize(&mut WorkBudget::new(usize::MAX));
    assert!(
        storage.root_descriptor().is_none(),
        "premise: the storage is torn down"
    );
    let refused = attach_refusal(&storage, &arena());
    assert_eq!(refused, Some(AttachError::TornDown));
    assert_eq!(
        OpenReason::Attach(refused.unwrap()).to_string(),
        "AttachError::TornDown"
    );
}

/// A storage that closed and still holds its root refuses an attach as `Closed`, behind the torn-down check.
#[test]
fn attach_error_closed() {
    let storage = plain(2);
    storage.close();
    assert!(
        storage.is_closed() && storage.root_descriptor().is_some(),
        "premise: the storage is closed and not torn down"
    );
    let refused = attach_refusal(&storage, &arena());
    assert_eq!(refused, Some(AttachError::Closed));
    assert_eq!(
        OpenReason::Attach(refused.unwrap()).to_string(),
        "AttachError::Closed"
    );
}

#[test]
fn attach_error_missing_kind() {
    let pools = [
        PoolSpec {
            kind: PoolKind::ReadResponse,
            count: 4,
            buffer_len: BUFFER,
        },
        PoolSpec {
            kind: PoolKind::Maintenance,
            count: 1,
            buffer_len: 4096,
        },
    ];
    let validated = crate::storage::BufferConfig {
        hugepage: crate::storage::HugepageSize::TwoMiB,
        nodes: crate::storage::NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    let arena = BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap();
    let refused = attach_refusal(&plain(2), &arena);
    assert_eq!(
        refused,
        Some(AttachError::MissingKind(PoolKind::ReceiveWrite))
    );
    assert_eq!(
        OpenReason::Attach(refused.unwrap()).to_string(),
        "AttachError::MissingKind kind=ReceiveWrite"
    );
}

#[test]
fn gate_refusal_command_failed() {
    let (arena, storage) = (super::super::gate_fixture::arena(), plain(2));
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    registry.borrow_mut().refuse = Some(RefusalReason::InvalidRange);
    ticks(&mut volume, &control, 8);
    let refused = MetadataOutcome::Unfenced(GateRefusal::CommandFailed(GateStep::Register));
    assert_eq!(volume.metadata_outcome(), refused);
    assert_eq!(medium(&control), 0);
    let printed = OpenReason::Metadata(refused).to_string();
    assert_eq!(printed, "GateRefusal::CommandFailed step=Register");
}

#[test]
fn gate_refusal_authority_lost() {
    let (arena, storage) = (super::super::gate_fixture::arena(), plain(2));
    let (mut volume, control, _registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    ticks(&mut volume, &control, 1);
    let _ = volume.authority_event(Event::Close);
    ticks(&mut volume, &control, 8);
    let refused = MetadataOutcome::Unfenced(GateRefusal::AuthorityLost);
    assert_eq!(volume.metadata_outcome(), refused);
    let printed = OpenReason::Metadata(refused).to_string();
    assert_eq!(printed, "GateRefusal::AuthorityLost");
}

#[test]
fn gate_refusal_not_holder() {
    let _gated = super::super::gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(
        super::super::gate_fixture::foreign(),
        crate::failover::records::Reach::Instance,
    );
    let mut volume = attach(&storage, &arena, disk);
    ticks(&mut volume, &control, 8);
    let refused = MetadataOutcome::Unfenced(GateRefusal::NotHolder);
    assert_eq!(volume.metadata_outcome(), refused);
    assert_eq!(medium(&control), 0);
    let printed = OpenReason::Metadata(refused).to_string();
    assert_eq!(printed, "GateRefusal::NotHolder");
    assert_eq!(
        GateRefusal::from(NotSole::NotHolder),
        GateRefusal::NotHolder
    );
}

#[test]
fn metadata_outcome_format_mismatch() {
    let reset = |generation| {
        Root::reset(
            generation,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        )
    };
    let store = media(MEDIA);
    place(&store, LAYOUT, FORMAT, &reset(5), Slot::A);
    place(&store, LAYOUT, FormatId([0x43; 16]), &reset(4), Slot::B);
    let storage = plain(2);
    let (disk, control) = over(&store);
    let arena = arena();
    let mut volume = attach(&storage, &arena, disk);
    assert_eq!(run(&mut volume, &control), MetadataOutcome::FormatMismatch);
    assert!(writes(&control).is_empty());
    let printed = OpenReason::Metadata(MetadataOutcome::FormatMismatch).to_string();
    assert_eq!(printed, "MetadataOutcome::FormatMismatch");
}

#[test]
fn metadata_outcome_entropy_unavailable() {
    let storage = plain(2);
    let (disk, control) = over(&media(MEDIA));
    let arena = arena();
    let mut volume = attach(&storage, &arena, disk);
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
    let refused = volume.format_from(|_| Ok(())).err();
    assert_eq!(refused, Some(MetadataOutcome::EntropyUnavailable));
    assert!(writes(&control).is_empty());
    let printed = OpenReason::Metadata(refused.unwrap()).to_string();
    assert_eq!(printed, "MetadataOutcome::EntropyUnavailable");
}

#[test]
fn metadata_outcome_unloadable() {
    let ended = OpenReason::Metadata(MetadataOutcome::Unloadable(LoadRefusal::StaleWrite));
    assert_eq!(ended.to_string(), "LoadRefusal::StaleWrite");
    assert_eq!(
        ended.to_string(),
        OpenReason::Load(LoadRefusal::StaleWrite).to_string()
    );
}

#[test]
fn open_reason_unfit_is_the_code_of_memory_with_limit_and_of_no_other_refused_load() {
    use LoadRefusal::{
        Bounds, Entries, Key, Limits, Memory, OtherEncoding, Overlap, Slot, StaleWrite, Units,
        Unreadable, Unrestorable,
    };
    let refusals = [
        Limits,
        Memory,
        Bounds,
        Key,
        Slot,
        Overlap,
        Units,
        Entries,
        StaleWrite,
        Unreadable,
        Unrestorable,
        OtherEncoding,
    ];
    let causes = [
        None,
        Some(LoadCause::Saved),
        Some(LoadCause::Limit),
        Some(LoadCause::Clock),
    ];
    for (refusal, cause) in refusals
        .iter()
        .flat_map(|refusal| causes.map(|cause| (*refusal, cause)))
    {
        let unfit = OpenReason::unloadable(refusal, cause, None) == OpenReason::Unfit;
        let pair = (refusal, cause) == (Memory, Some(LoadCause::Limit));
        assert_eq!(unfit, pair, "{refusal:?} {cause:?}");
    }
    let words = "OpenReason::Unfit warm plan past the engine budget, cold plan attached";
    assert_eq!(OpenReason::Unfit.to_string(), words);
}

#[test]
fn open_reason_opened_warm() {
    assert_eq!(OpenReason::OpenedWarm.to_string(), "opened warm");
}

#[test]
fn open_reason_opened_cold() {
    assert_eq!(OpenReason::OpenedCold.to_string(), "opened cold");
}

#[test]
fn open_reason_opened_fresh() {
    assert_eq!(OpenReason::OpenedFresh.to_string(), "opened fresh");
}

#[test]
fn each_wrapper_variant_prints_the_code_of_the_listed_enum_it_wraps() {
    let ineligible = DeriveRefusal::Ineligible(ProfileRefusal::VolatileWriteCache);
    let atomics = DeriveRefusal::Atomics(AtomicsRefusal::NoQualifyingRange);
    let cases = [
        (
            OpenReason::Attach(AttachError::Profile(ineligible)),
            "ProfileRefusal::VolatileWriteCache",
        ),
        (
            OpenReason::Derive(ineligible),
            "ProfileRefusal::VolatileWriteCache",
        ),
        (
            OpenReason::Derive(atomics),
            "AtomicsRefusal::NoQualifyingRange",
        ),
        (
            OpenReason::Supply(SupplyRefusal::Derive(atomics)),
            "AtomicsRefusal::NoQualifyingRange",
        ),
        (
            OpenReason::Metadata(MetadataOutcome::Unfenced(GateRefusal::Unsupported)),
            "GateRefusal::Unsupported",
        ),
        (
            OpenReason::Metadata(MetadataOutcome::Unloadable(LoadRefusal::Memory)),
            "LoadRefusal::Memory",
        ),
        (
            OpenReason::Attach(AttachError::Metadata(
                crate::storage::AreaRefusal::RootArea { unit: 32_768 },
            )),
            "AreaRefusal::RootArea unit=32768",
        ),
        (
            OpenReason::Attach(AttachError::Metadata(crate::storage::AreaRefusal::Layout {
                refusal: crate::storage::TileRefusal::UnitBelowIoUnit,
                unit: 512,
            })),
            "TileRefusal::UnitBelowIoUnit unit=512",
        ),
    ];
    for (reason, code) in cases {
        assert_eq!(reason.to_string(), code, "{reason:?}");
    }
}

#[rustfmt::skip]
const ROWS: &[(&str, &str)] = &[
    ("IdentityError::VolumeId", "ambiguous_foreign_and_malformed_identities_refuse"),
    ("IdentityError::SerialGrammar", "serial_grammar_refuses_a_stated_serial_outside_its_grammar_after_the_volume_id"),
    ("IdentityError::NotFound", "a_serial_that_is_the_volume_id_only_after_a_tab_or_no_break_space_is_removed_is_not_found"),
    ("IdentityError::Duplicate", "ambiguous_foreign_and_malformed_identities_refuse"),
    ("IdentityError::KindModel", "kind_model_refuses_a_kind_the_controller_model_contradicts"),
    ("IdentityError::KindPci", "kind_pci_refuses_a_kind_the_controller_pci_pair_contradicts"),
    ("IdentityError::SerialStated", "serial_stated_refuses_a_serial_stated_for_a_volume_id_row"),
    ("IdentityError::SerialMissing", "serial_missing_refuses_a_stated_serial_row_found_by_the_volume_id"),
    ("IdentityError::Namespaces", "ambiguous_foreign_and_malformed_identities_refuse"),
    ("IdentityError::Attribute", "an_unreadable_serial_on_any_controller_refuses_resolution"),
    ("IdentityError::InUse", "a_registered_node_that_was_unlinked_is_in_use"),
    ("IdentityError::Unverifiable", "an_unidentified_character_node_is_unverifiable"),
    ("IdentityError::InotifyInstance", "a_refused_inotify_instance_refuses_the_check_with_the_kernel_s_error"),
    ("IdentityError::Substituted", "a_node_swapped_after_resolution_refuses_the_claim"),
    ("IdentityError::OpenFile", "an_open_file_no_table_shows_refuses_the_bind_before_any_driver_write"),
    ("SpdkAttachError::Config", "production_attach_refuses_keyless_and_invalid_config_without_publication"),
    ("SpdkAttachError::Authority", "production_attach_refuses_keyless_and_invalid_config_without_publication"),
    ("SpdkAttachError::ExtendedReportUnsupported", "a_controller_without_eds_detaches_before_qpair_or_reservation_commands"),
    ("SpdkAttachError::ReservationLimits", "attach_refuses_reservation_depth_and_report_transfer_limits_before_allocating_a_qpair"),
    ("SpdkAttachError::Mappings", "a_restart_attach_over_a_removed_mappings_file_refuses_mappings_before_any_native_call"),
    ("SpdkAttachError::Stale", "a_restart_attach_over_mappings_of_another_boot_behind_its_admission_refuses_stale"),
    ("SpdkAttachError::AlreadyAttached", "duplicate_production_attach_preserves_the_live_pair_before_authentication"),
    ("SpdkAttachError::OtherController", "a_one_controller_layer_refuses_a_second_address_before_any_native_call_while_the_first_is_attached"),
    ("SpdkAttachError::DeviceLock", "attach_refuses_a_held_device_lock_before_connecting"),
    ("SpdkAttachError::OverflowUser", "the_attach_s_error_tells_an_overflow_user_id_refusal_from_another_owner_s_directory"),
    ("SpdkAttachError::Connect", "spdk_attach_error_connect"),
    ("SpdkAttachError::Identity", "each_attach_refusal_detaches_the_controller_and_frees_its_address"),
    ("SpdkAttachError::Limits", "a_restart_attach_over_a_namespace_formatted_with_metadata_refuses_limits_and_frees_the_lock"),
    ("SpdkAttachError::Geometry", "each_attach_refusal_detaches_the_controller_and_frees_its_address"),
    ("SpdkAttachError::Capture", "a_refused_detach_after_a_capture_failure_keeps_the_address_reserved"),
    ("SpdkAttachError::Qpair", "each_attach_refusal_detaches_the_controller_and_frees_its_address"),
    ("SpdkAttachError::HostIdMismatch", "host_id_confirmed_before_reservation_command"),
    ("SpdkAttachError::HostIdUnconfirmed", "host_id_confirmed_before_reservation_command"),
    ("SpdkAttachError::KernelBinding", "attach_refuses_a_kernel_bound_controller_before_locking_or_connecting"),
    ("SpdkAttachError::Unsupplied", "an_authority_attaches_no_nvme_or_hdd_device_and_with_none_the_nvme_and_st1_records_accept_and_the_cd02_record_ends_unsupplied"),
    ("AttachError::AuthorityBounds", "driver_limits_that_disagree_with_the_serving_bounds_refuse_attach"),
    ("AttachError::AuthoritySession", "a_machine_from_another_session_refuses_attach"),
    ("AttachError::TornDown", "attach_error_torn_down"),
    ("AttachError::Closed", "attach_error_closed"),
    ("AttachError::MissingKind", "attach_error_missing_kind"),
    ("AttachError::ZeroTickField", "attach_refuses_each_invalid_input_distinctly_and_attaches_once"),
    ("AttachError::BurstAboveDepth", "attach_refuses_each_invalid_input_distinctly_and_attaches_once"),
    ("AttachError::ReadCommandsOutOfRange", "attach_refuses_each_invalid_input_distinctly_and_attaches_once"),
    ("AttachError::ReadAheadOutOfRange", "attach_refuses_read_ahead_above_the_maximum_naming_the_value"),
    ("AttachError::NoAttachFacts", "attach_refuses_each_metadata_input_before_its_claim_with_no_device_command"),
    ("AttachError::ZeroMetadataField", "attach_refuses_each_metadata_input_before_its_claim_with_no_device_command"),
    ("AttachError::MaintenanceShort", "attach_refuses_an_arena_whose_maintenance_buffer_a_dropped_volume_still_holds"),
    ("AttachError::MetadataCommandsOutOfRange", "attach_refuses_when_read_metadata_and_report_shares_reach_depth"),
    ("AttachError::ClockScale", "attach_refuses_a_provider_of_another_scale"),
    ("AttachError::ChunkLenNotDividingBuffer", "attach_refuses_each_invalid_input_distinctly_and_attaches_once"),
    ("AttachError::ReadCommandFit", "the_first_window_must_fit_one_read_command_at_attach"),
    ("AttachError::ReceiveBuffersBelowFills", "receive_buffers_cover_every_fill_s_first_segment_and_one_more"),
    ("AttachError::Table", "attach_refuses_each_invalid_input_distinctly_and_attaches_once"),
    ("AttachError::VolumeExceedsDevice", "attach_refuses_a_volume_larger_than_the_device"),
    ("AttachError::Envelope", "attach_refuses_each_invalid_input_distinctly_and_attaches_once"),
    ("AttachError::WriteJoin", "attach_refuses_a_write_join_off_the_unit_or_above_write_max_with_its_reason"),
    ("AttachError::AlreadyAttached", "attach_refuses_each_invalid_input_distinctly_and_attaches_once"),
    ("AttachError::RecoveryLimits", "a_zero_recovery_limit_refuses_at_attach"),
    ("AttachError::NamedSlot", "attach_refuses_a_warm_source_the_prefix_or_the_recovery_limits_cannot_hold"),
    ("AreaRefusal::Unqualified", "attach_refuses_each_metadata_input_before_its_claim_with_no_device_command"),
    ("AreaRefusal::RootArea", "an_attach_on_a_unit_above_16384_bytes_refuses_the_root_area_before_any_device_command"),
    ("AreaRefusal::Prefix", "attach_refuses_each_metadata_input_before_its_claim_with_no_device_command"),
    ("AreaRefusal::SealedUnit", "area_refusal_sealed_unit_refuses_the_sealed_verdict_on_a_unit_of_4096_bytes_or_more"),
    ("TileRefusal::UnitBelowIoUnit", "tile_refusal_unit_below_io_unit_refuses_the_area_of_the_nvme_cd01_profile"),
    ("TileRefusal::PrefixOverflow", "a_prefix_tiles_into_whole_blocks_of_at_least_the_two_root_slots"),
    ("TileRefusal::NotUnitMultiple", "a_prefix_tiles_into_whole_blocks_of_at_least_the_two_root_slots"),
    ("TileRefusal::TooFewBlocks", "a_prefix_tiles_into_whole_blocks_of_at_least_the_two_root_slots"),
    ("ProfileRefusal::Incomplete", "the_profile_admits_only_a_whole_matching_record_without_a_volatile_write_cache"),
    ("ProfileRefusal::Malformed", "the_scripted_driver_s_zeroed_identify_refuses_the_profile_as_malformed"),
    ("ProfileRefusal::Mismatch", "the_profile_admits_only_a_whole_matching_record_without_a_volatile_write_cache"),
    ("ProfileRefusal::VolatileWriteCache", "the_profile_admits_only_a_whole_matching_record_without_a_volatile_write_cache"),
    ("AtomicsRefusal::UnitsDisagree", "disagreeing_unit_sources_refuse_and_agreeing_ones_take_the_vendor_granularity"),
    ("AtomicsRefusal::BoundaryOffset", "a_boundary_offset_past_its_period_refuses"),
    ("AtomicsRefusal::SectorSize", "inconsistent_geometry_refuses_by_name"),
    ("AtomicsRefusal::UnitExceedsCommand", "a_unit_above_the_command_the_driver_forms_from_mdts_refuses_unit_exceeds_command"),
    ("AtomicsRefusal::UnitNotGranularityPower", "inconsistent_geometry_refuses_by_name"),
    ("AtomicsRefusal::StripeNotPowerOfTwo", "inconsistent_geometry_refuses_by_name"),
    ("AtomicsRefusal::NoQualifyingRange", "inconsistent_geometry_refuses_by_name"),
    ("SupplyRefusal::NoMechanism", "no_mechanism_is_s4_of_the_hdd_row_on_1d0f_cd02_outside_the_assumed_supplies"),
    ("SupplyRefusal::SharedNamespace", "a_set_sharing_bit_refuses_s3_of_every_single_reach_row_and_ends_the_attach_unsupplied"),
    ("SupplyRefusal::BelowRootSpan", "a_single_reach_disk_below_524288_bytes_refuses_s2_and_ends_the_attach_unsupplied"),
    ("GateRefusal::Unsupported", "a_driver_without_reservations_refuses_unsupported"),
    ("GateRefusal::CommandFailed", "gate_refusal_command_failed"),
    ("GateRefusal::AuthorityLost", "gate_refusal_authority_lost"),
    ("GateRefusal::ReportUnreadable", "a_withheld_inconclusive_or_truncated_report_ends_the_attach_report_unreadable"),
    ("GateRefusal::ReservationType", "judge_maps_a_withheld_report_s_refusal_to_the_gate_verdict"),
    ("GateRefusal::ForeignHolder", "foreign_holder_refuses_without_io"),
    ("GateRefusal::ForeignRegistrant", "a_withheld_duplicate_key_report_ends_the_attach_foreign_registrant"),
    ("GateRefusal::DuplicateOwnRecord", "judge_maps_a_withheld_report_s_refusal_to_the_gate_verdict"),
    ("GateRefusal::NotHolder", "gate_refusal_not_holder"),
    ("MetadataOutcome::Bootstrapping", "a_soak_formats_its_disposable_volume_and_retries_fills_through_the_bootstrap"),
    ("MetadataOutcome::Unformatted", "fresh_media_waits_unformatted_and_format_writes_the_tenure_session_to_a_then_b"),
    ("MetadataOutcome::Open", "the_same_loads_with_each_key_s_own_fingerprint_end_open_and_loaded"),
    ("MetadataOutcome::SlotUnreadable", "a_failed_read_at_each_probe_position_refuses_slot_unreadable_with_no_write"),
    ("MetadataOutcome::Unsupported", "a_previous_version_root_overwritten_past_its_first_unit_refuses_unsupported"),
    ("MetadataOutcome::FormatMismatch", "metadata_outcome_format_mismatch"),
    ("MetadataOutcome::TiedRoots", "foreign_format_ids_tied_roots_and_a_root_above_the_session_refuse_with_no_write"),
    ("MetadataOutcome::StaleSession", "stale_session_refuses_before_any_write"),
    ("MetadataOutcome::RecordBehind", "a_root_above_every_session_the_record_names_holds_each_warm_start_with_no_write"),
    ("MetadataOutcome::EntropyUnavailable", "metadata_outcome_entropy_unavailable"),
    ("MetadataOutcome::MetadataFailed", "a_poisoned_shard_gate_ends_publication_metadata_failed"),
    ("MetadataOutcome::Collided", "a_fingerprint_collision_in_a_later_publication_group_ends_collided"),
    ("MetadataOutcome::ForeignFormat", "a_root_pair_of_another_format_refuses_foreign_format_and_a_damaged_version_refuses_unsupported"),
    ("MetadataOutcome::OtherDevice", "a_device_with_other_valid_roots_ends_other_device_with_no_write"),
    ("MetadataOutcome::BlankDevice", "a_blank_device_under_a_committed_label_ends_blank_device_with_no_write"),
    ("LoadRefusal::Limits", "invalid_limits_refuse_the_slot_and_leave_the_suffix_uninstallable"),
    ("LoadRefusal::Memory", "a_budget_one_byte_short_of_the_warm_bytes_refuses_memory"),
    ("LoadRefusal::Bounds", "an_out_of_bounds_extent_or_slot_refuses_bounds_whatever_its_expiry"),
    ("LoadRefusal::Key", "equal_fingerprints_are_settled_by_full_key"),
    ("LoadRefusal::Slot", "a_duplicate_slot_ends_the_attempt_before_commit"),
    ("LoadRefusal::Overlap", "an_overlapping_restored_extent_refuses_before_any_table_write"),
    ("LoadRefusal::Units", "a_unit_total_above_the_capacity_loads_cold"),
    ("LoadRefusal::Entries", "a_final_set_past_the_entry_cap_reads_limit_and_one_past_the_capacity_loads"),
    ("LoadRefusal::StaleWrite", "a_torn_unit_loses_only_its_entries_and_raises_the_stale_write_alarm"),
    ("LoadRefusal::Unreadable", "a_failed_read_loses_its_entries_and_raises_the_unreadable_alarm"),
    ("LoadRefusal::Unrestorable", "an_unrestorable_entry_refuses_the_attempt_and_frees_no_unit"),
    (
        "LoadRefusal::OtherEncoding",
        "a_warm_load_over_a_suffix_block_of_the_other_encoding_refuses_and_holds_with_nothing_written",
    ),
    ("OpenReason::OwnerLock", "a_second_open_ends_at_the_owner_lock_or_the_device_lock_with_no_device_command"),
    ("SingleReachCheck::Records", "single_reach_check_records_reruns_on_an_unread_record"),
    ("SingleReachCheck::Deposed", "single_reach_check_deposed_on_another_owner"),
    ("SingleReachCheck::Reach", "single_reach_check_reach_on_a_record_of_another_reach"),
    (
        "SingleReachCheck::PastLimit",
        "a_single_reach_record_past_the_last_lsn_refuses_in_each_record_step_before_any_write_or_device_call",
    ),
    (
        "SingleReachCheck::Window",
        "a_window_above_the_ceiling_refuses_in_each_record_step_and_starts_once_corrected",
    ),
    ("SingleReachCheck::Fresh", "single_reach_check_fresh_at_e_zero"),
    ("SingleReachCheck::Restart", "single_reach_check_restart_above_e_zero"),
    ("SingleReachCheck::Volume", "single_reach_check_volume_on_a_retired_volume"),
    ("SingleReachCheck::AttachPending", "single_reach_check_attach_pending_reruns_until_the_first_attach_lands"),
    ("SingleReachCheck::Exhausted", "single_reach_check_exhausted_at_attempts_max"),
    ("SingleReachCheck::SuffixOnly", "single_reach_check_suffix_only_without_a_checkpoint"),
    ("SingleReachCheck::Origin", "single_reach_check_origin_ends_with_its_code"),
    ("SingleReachCheck::Local", "single_reach_check_local_on_an_absent_local_record"),
    ("SingleReachCheck::Persist", "single_reach_check_persist_on_a_failed_local_write"),
    ("SingleReachCheck::EnrollRefused", "single_reach_check_enroll_refused_for_an_altered_pair"),
    ("SingleReachCheck::EnrollWrite", "single_reach_check_enroll_write_on_an_unacknowledged_enrollment"),
    ("SingleReachCheck::Driver", "a_second_open_through_the_restart_ends_at_the_device_lock_before_any_bump"),
    ("SingleReachCheck::Ready", "single_reach_check_ready_on_a_failed_ready_wait"),
    ("SingleReachCheck::Statement", "each_pair_of_reach_and_statement_ends_with_the_sequences_code"),
    ("SingleReachCheck::Mapped", "a_restart_over_a_device_that_maps_another_single_reach_refuses_before_its_bump"),
    ("SingleReachCheck::Bump", "single_reach_check_bump_on_a_moved_record"),
    ("SingleReachCheck::Mint", "single_reach_check_mint_when_the_statement_ends_after_the_bump"),
    ("SingleReachCheck::Confirm", "single_reach_check_confirm_on_an_unavailable_store"),
    ("SingleReachCheck::Reread", "single_reach_check_reread_when_the_read_behind_a_refused_or_lost_confirming_write_fails"),
    ("SingleReachCheck::Superseded", "single_reach_check_superseded_when_another_tenure_moves_the_record"),
    ("SingleReachCheck::Named", "single_reach_check_named_when_a_checkpoint_appears"),
    ("SingleReachCheck::Coverage", "single_reach_check_coverage_on_a_newer_fence"),
    ("SingleReachCheck::Unsupplied", "single_reach_check_unsupplied_for_a_kind_the_build_attaches_no_device_of"),
    ("SingleReachCheck::Unconfirmed", "single_reach_check_unconfirmed_on_a_raced_name_under_the_hold"),
    ("SingleReachCheck::Hold", "single_reach_check_hold_on_a_failed_hold_write"),
    ("SingleReachCheck::Release", "single_reach_check_release_on_a_failed_release"),
    (
        "OpenReason::Unfit",
        "open_reason_unfit_is_the_code_of_memory_with_limit_and_of_no_other_refused_load",
    ),
    (
        "OpenReason::SharedPages",
        "a_start_with_no_room_for_the_tables_refuses_a_volume_with_members_and_the_start_behind_it_has_them",
    ),
    ("opened warm", "open_reason_opened_warm"),
    ("opened cold", "open_reason_opened_cold"),
    ("opened fresh", "open_reason_opened_fresh"),
];

fn listed<E: super::Coded + super::Listed>() -> Vec<String> {
    E::VARIANTS
        .iter()
        .map(|variant| format!("{}::{variant}", E::ENUM))
        .collect()
}

fn wraps<E: super::Coded + super::Listed>() -> Vec<String> {
    E::WRAPS
        .iter()
        .map(|variant| format!("{}::{variant}", E::ENUM))
        .collect()
}

/// The codes of `reason`'s variant; the exhaustive match fails the build on a variant of `OpenReason` it lacks.
fn domain(reason: &OpenReason) -> Vec<String> {
    match reason {
        OpenReason::Identity(_) => listed::<crate::bind::IdentityError>(),
        OpenReason::Driver(_) => listed::<crate::storage::SpdkAttachError>(),
        OpenReason::Attach(_) => listed::<AttachError>(),
        OpenReason::Area(_) => listed::<crate::storage::AreaRefusal>(),
        OpenReason::Tile(_) => listed::<crate::storage::TileRefusal>(),
        OpenReason::Profile(_) => listed::<ProfileRefusal>(),
        OpenReason::Atomics(_) => listed::<AtomicsRefusal>(),
        OpenReason::Derive(_) => listed::<DeriveRefusal>(),
        OpenReason::Supply(_) => listed::<SupplyRefusal>(),
        OpenReason::Gate(_) => listed::<GateRefusal>(),
        OpenReason::Metadata(_) => listed::<MetadataOutcome>(),
        OpenReason::Load(_) => listed::<LoadRefusal>(),
        OpenReason::OwnerLock(_) => vec!["OpenReason::OwnerLock".to_owned()],
        OpenReason::SingleReach(_) => listed::<crate::failover::single_reach::SingleReachCheck>(),
        OpenReason::Unfit => vec!["OpenReason::Unfit".to_owned()],
        OpenReason::SharedPages { .. } => vec!["OpenReason::SharedPages".to_owned()],
        OpenReason::Caused(..)
        | OpenReason::Clocked(..)
        | OpenReason::Unread(..)
        | OpenReason::Stopped(..) => Vec::new(),
        OpenReason::OpenedWarm => vec!["opened warm".to_owned()],
        OpenReason::OpenedCold => vec!["opened cold".to_owned()],
        OpenReason::OpenedFresh => vec!["opened fresh".to_owned()],
    }
}

fn samples() -> [OpenReason; 23] {
    [
        OpenReason::Identity(crate::bind::IdentityError::VolumeId),
        OpenReason::Driver(crate::storage::SpdkAttachError::Config),
        OpenReason::Attach(AttachError::TornDown),
        OpenReason::Area(crate::storage::AreaRefusal::Prefix { units: 1 }),
        OpenReason::Tile(crate::storage::TileRefusal::TooFewBlocks),
        OpenReason::Profile(ProfileRefusal::Mismatch),
        OpenReason::Atomics(AtomicsRefusal::NoQualifyingRange),
        OpenReason::Derive(DeriveRefusal::Ineligible(ProfileRefusal::Mismatch)),
        OpenReason::Supply(SupplyRefusal::NoMechanism),
        OpenReason::Gate(GateRefusal::Unsupported),
        OpenReason::Metadata(MetadataOutcome::Open),
        OpenReason::Load(LoadRefusal::Memory),
        OpenReason::OwnerLock(std::io::ErrorKind::WouldBlock),
        OpenReason::SingleReach(crate::failover::single_reach::SingleReachCheck::Mint),
        OpenReason::Caused(LoadRefusal::StaleWrite, LoadCause::Saved),
        OpenReason::Clocked(
            LoadRefusal::Unrestorable,
            crate::storage::portable::ClockReason::WriterOrder,
            None,
        ),
        OpenReason::Unfit,
        OpenReason::SharedPages { lacks_bytes: 1 },
        OpenReason::Unread(LoadRefusal::Unreadable, None, unread()),
        OpenReason::Stopped(
            MetadataOutcome::Bootstrapping,
            super::super::report::FailedReads::default(),
        ),
        OpenReason::OpenedWarm,
        OpenReason::OpenedCold,
        OpenReason::OpenedFresh,
    ]
}

fn codes() -> Vec<String> {
    samples().iter().flat_map(domain).collect()
}

#[test]
fn every_variant_of_open_reason_has_one_sample_and_each_sample_prints_a_listed_code() {
    let samples = samples();
    let variants = samples
        .iter()
        .map(std::mem::discriminant)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(variants.len(), samples.len());
    let codes = codes();
    for sample in &samples {
        let printed = sample.to_string();
        let code = printed.split(' ').next().unwrap_or_default();
        assert!(
            codes.iter().any(|name| printed == *name || name == code),
            "{printed} names no code"
        );
    }
}

#[test]
fn each_wrapper_is_absent_from_the_codes_and_prints_the_code_of_its_inner_value() {
    let wrappers = [
        wraps::<AttachError>(),
        wraps::<crate::storage::AreaRefusal>(),
        wraps::<DeriveRefusal>(),
        wraps::<SupplyRefusal>(),
        wraps::<MetadataOutcome>(),
        wraps::<crate::failover::single_reach::SingleReachCheck>(),
    ]
    .concat();
    assert_eq!(
        wrappers,
        [
            "AttachError::Profile",
            "AttachError::Metadata",
            "AreaRefusal::Layout",
            "DeriveRefusal::Ineligible",
            "DeriveRefusal::Atomics",
            "SupplyRefusal::Derive",
            "MetadataOutcome::Unfenced",
            "MetadataOutcome::Unloadable",
            "SingleReachCheck::Attach",
        ]
    );
    let codes = codes();
    assert!(wrappers.iter().all(|wrapper| !codes.contains(wrapper)));
}

fn duplicates(names: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    names
        .iter()
        .filter(|name| !seen.insert(name.as_str()))
        .cloned()
        .collect()
}

fn sources(dir: &std::path::Path, out: &mut String) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push_str(&std::fs::read_to_string(&path).unwrap());
        }
    }
}

fn row_faults(codes: &[String], rows: &[(&str, &str)], text: &str) -> Vec<String> {
    let unrowed = codes
        .iter()
        .filter(|code| !rows.iter().any(|(row, _)| row == code))
        .map(|code| format!("{code} has no row"));
    let untested = rows
        .iter()
        .filter(|(_, test)| !text.contains(&format!("#[test]\nfn {test}(")))
        .map(|(code, test)| format!("{code} names {test}, which no source defines"));
    let stray = rows
        .iter()
        .filter(|(row, _)| !codes.iter().any(|code| code == row))
        .map(|(code, _)| format!("{code} is no code"));
    unrowed.chain(untested).chain(stray).collect()
}

fn crate_sources() -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut text = String::new();
    sources(&root.join("src"), &mut text);
    sources(&root.join("tests"), &mut text);
    text
}

#[test]
fn every_code_has_a_row_and_every_row_names_a_test_that_exists() {
    let faults = row_faults(&codes(), ROWS, &crate_sources());
    assert_eq!(faults, Vec::<String>::new());
}

#[test]
fn the_row_guard_fails_on_a_code_with_no_row_and_on_a_row_whose_test_does_not_exist() {
    let mut planted = codes();
    planted.push("GateRefusal::Planted".to_owned());
    let mut rows = ROWS.to_vec();
    rows[0].1 = "a_test_that_no_source_defines";
    let faults = row_faults(&planted, &rows, &crate_sources());
    assert_eq!(
        faults,
        [
            "GateRefusal::Planted has no row".to_owned(),
            format!(
                "{} names a_test_that_no_source_defines, which no source defines",
                ROWS[0].0
            ),
        ]
    );
}

fn assert_unique(codes: &[String]) {
    assert_eq!(
        duplicates(codes),
        Vec::<String>::new(),
        "no two codes print one name"
    );
}

#[test]
fn no_two_codes_print_one_name() {
    let codes = codes();
    assert_unique(&codes);
    assert_eq!(codes.len(), ROWS.len());
}

/// The checks of the three ownership sequences print with their module, since the enums share the name `Check`:
/// no two of their codes print one name, among themselves or beside a code of an open reason.
#[test]
fn no_two_codes_print_one_name_beside_the_sequences_checks() {
    use crate::failover::{fresh, restart, takeover};
    let mut names = codes();
    let open = names.len();
    names.extend(listed::<restart::Check>());
    names.extend(listed::<fresh::Check>());
    names.extend(listed::<takeover::Check>());
    assert!(names.len() > open + 60, "the three tables list their codes");
    assert_unique(&names);
}

mod planted {
    use super::super::{Coded, Listed};
    use std::fmt;

    #[derive(Debug)]
    pub(super) enum GateRefusal {
        Unsupported,
    }

    coded!(GateRefusal: Unsupported);
}

#[test]
#[should_panic(expected = "no two codes print one name")]
fn negative_control_a_planted_second_code_of_one_name_fails_the_uniqueness_test() {
    let mut planted = codes();
    let planted_variant = planted::GateRefusal::Unsupported;
    planted.extend(listed::<planted::GateRefusal>());
    assert!(matches!(planted_variant, planted::GateRefusal::Unsupported));
    assert_unique(&planted);
}

fn carrying<E: super::Coded + super::Listed>() -> (usize, Vec<String>) {
    assert_eq!(E::VARIANTS.len(), E::CARRIES.len());
    let carrying = E::VARIANTS.iter().zip(E::CARRIES);
    let names = carrying
        .filter(|(_, carries)| **carries)
        .map(|(variant, _)| format!("{}::{variant}", E::ENUM))
        .collect();
    (E::VARIANTS.len(), names)
}

fn printed() -> Vec<(OpenReason, &'static str)> {
    use crate::bind::{DeviceKind, IdentityError};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::{Enrollment, Reach};
    use crate::failover::restart::{Driver, Failed, Local};
    use crate::failover::retire::Trigger;
    use crate::failover::single_reach::{SingleReachCheck as Check, Statement};
    use crate::storage::SessionRefusal;
    use crate::storage::page_coverage::FenceRefused;
    use crate::storage::portable::ClockScale;
    use crate::storage::store::StoreError;
    use crate::storage::{
        AreaRefusal, EngineBudgetExceeded, HostIdFailure, IdentifyMalformed, IdentityPart,
        LimitsError, SpdkAttachError, TableError,
    };
    use std::io::ErrorKind::WouldBlock;
    let (nvme, hdd) = (DeviceKind::Nvme, DeviceKind::Hdd);
    let model = Some("Amazon".to_owned());
    let serial = Some("AWS1".to_owned());
    let budget = EngineBudgetExceeded {
        limit: 1,
        used: 2,
        requested: 3,
    };
    let identity = |error, text| (OpenReason::Identity(error), text);
    let driver = |error, text| (OpenReason::Driver(error), text);
    let attach = |error, text| (OpenReason::Attach(error), text);
    let atomics = |refusal, text| (OpenReason::Atomics(refusal), text);
    let metadata = |outcome, text| (OpenReason::Metadata(outcome), text);
    let single = |check, text| (OpenReason::SingleReach(check), text);
    #[rustfmt::skip]
    let printed = vec![
        identity(IdentityError::KindModel { kind: nvme, read: model }, "IdentityError::KindModel kind=nvme read=Some(\"Amazon\")"),
        identity(IdentityError::KindPci { kind: hdd, read: Some((0x1d0f, 0xcd02)) }, "IdentityError::KindPci kind=hdd read=Some((7439, 52482))"),
        identity(IdentityError::SerialStated { kind: DeviceKind::Ebs }, "IdentityError::SerialStated kind=ebs"),
        identity(IdentityError::SerialMissing { kind: nvme }, "IdentityError::SerialMissing kind=nvme"),
        identity(IdentityError::Namespaces(2), "IdentityError::Namespaces count=2"),
        identity(IdentityError::Attribute("serial"), "IdentityError::Attribute attribute=\"serial\""),
        identity(IdentityError::InUse("nvme1n1".to_owned()), "IdentityError::InUse holder=\"nvme1n1\""),
        identity(IdentityError::Unverifiable("fstat"), "IdentityError::Unverifiable source=\"fstat\""),
        identity(IdentityError::InotifyInstance(Some(24)), "IdentityError::InotifyInstance errno=Some(24)"),
        identity(IdentityError::Substituted("nvme1n1".to_owned()), "IdentityError::Substituted namespace=\"nvme1n1\""),
        identity(IdentityError::OpenFile("nvme1n1".to_owned()), "IdentityError::OpenFile namespace=\"nvme1n1\""),
        driver(SpdkAttachError::Authority(AdmissionError::Binding), "SpdkAttachError::Authority error=Binding"),
        driver(SpdkAttachError::DeviceLock(WouldBlock), "SpdkAttachError::DeviceLock error=WouldBlock"),
        driver(SpdkAttachError::OverflowUser(crate::bind::OverflowUserRefusal::expected_owner(65534)), "SpdkAttachError::OverflowUser path=/proc/sys/kernel/overflowuid expected-owner=65534"),
        driver(SpdkAttachError::Identity(IdentityPart::Serial { read: serial }), "SpdkAttachError::Identity part=serial read=\"AWS1\""),
        driver(SpdkAttachError::Limits(LimitsError::SectorSize(520)), "SpdkAttachError::Limits error=SectorSize(520)"),
        driver(SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Status(2)), "SpdkAttachError::HostIdUnconfirmed failure=Status(2)"),
        attach(AttachError::MissingKind(PoolKind::ReceiveWrite), "AttachError::MissingKind kind=ReceiveWrite"),
        attach(AttachError::BurstAboveDepth { burst: 9, depth: 8 }, "AttachError::BurstAboveDepth burst=9 depth=8"),
        attach(AttachError::ReadCommandsOutOfRange { read_commands: 9, depth: 8 }, "AttachError::ReadCommandsOutOfRange read_commands=9 depth=8"),
        attach(AttachError::ReadAheadOutOfRange { read_ahead: 200 }, "AttachError::ReadAheadOutOfRange read_ahead=200"),
        attach(AttachError::MaintenanceShort { buffers: 1, buffer_len: 4096 }, "AttachError::MaintenanceShort buffers=1 buffer_len=4096"),
        attach(
            AttachError::MetadataCommandsOutOfRange { read_commands: 2, metadata_commands: 3, reservation_commands: 4, depth: 8 },
            "AttachError::MetadataCommandsOutOfRange read_commands=2 metadata_commands=3 reservation_commands=4 depth=8",
        ),
        attach(AttachError::ClockScale { provider: ClockScale::UtcStepped, contract: ClockScale::UtcSmeared }, "AttachError::ClockScale provider=UtcStepped contract=UtcSmeared"),
        attach(AttachError::ChunkLenNotDividingBuffer { chunk_len: 3000, buffer_len: 16384 }, "AttachError::ChunkLenNotDividingBuffer chunk_len=3000 buffer_len=16384"),
        attach(AttachError::ReadCommandFit { needed: 2, limit: 1 }, "AttachError::ReadCommandFit needed=2 limit=1"),
        attach(AttachError::ReceiveBuffersBelowFills { buffers: 1, needed: 3 }, "AttachError::ReceiveBuffersBelowFills buffers=1 needed=3"),
        attach(AttachError::Table(TableError::ZeroDepth), "AttachError::Table error=ZeroDepth"),
        attach(AttachError::VolumeExceedsDevice { raw_bytes: 8192, capacity: 4096 }, "AttachError::VolumeExceedsDevice raw_bytes=8192 capacity=4096"),
        attach(AttachError::Envelope(budget), "AttachError::Envelope error=EngineBudgetExceeded { limit: 1, used: 2, requested: 3 }"),
        attach(AttachError::WriteJoin { write_join: 6144, write_max: 16384 }, "AttachError::WriteJoin write_join=6144 write_max=16384"),
        attach(AttachError::RecoveryLimits { unit: 0 }, "AttachError::RecoveryLimits unit=0"),
        attach(AttachError::NamedSlot { units: 5, metadata_units: 16 }, "AttachError::NamedSlot units=5 metadata_units=16"),
        (OpenReason::Area(AreaRefusal::Unqualified { block: 3 }), "AreaRefusal::Unqualified block=3"),
        (OpenReason::Area(AreaRefusal::RootArea { unit: 32_768 }), "AreaRefusal::RootArea unit=32768"),
        (OpenReason::Area(AreaRefusal::Prefix { units: 2 }), "AreaRefusal::Prefix units=2"),
        (OpenReason::Area(AreaRefusal::SealedUnit { unit: 4096 }), "AreaRefusal::SealedUnit unit=4096"),
        (OpenReason::Profile(ProfileRefusal::Malformed(IdentifyMalformed::Text)), "ProfileRefusal::Malformed malformed=Text"),
        atomics(AtomicsRefusal::UnitsDisagree { standard: 8, vendor: 16 }, "AtomicsRefusal::UnitsDisagree standard=8 vendor=16"),
        atomics(AtomicsRefusal::BoundaryOffset { offset: 32, period: 32 }, "AtomicsRefusal::BoundaryOffset offset=32 period=32"),
        atomics(AtomicsRefusal::SectorSize { sector_size: 8192 }, "AtomicsRefusal::SectorSize sector_size=8192"),
        atomics(AtomicsRefusal::UnitExceedsCommand { unit_bytes: 1 << 20, command: 1 << 18 }, "AtomicsRefusal::UnitExceedsCommand unit_bytes=1048576 command=262144"),
        atomics(AtomicsRefusal::UnitNotGranularityPower { unit: 24, granularity: 8 }, "AtomicsRefusal::UnitNotGranularityPower unit=24 granularity=8"),
        atomics(AtomicsRefusal::StripeNotPowerOfTwo { stripe: 3 }, "AtomicsRefusal::StripeNotPowerOfTwo stripe=3"),
        (OpenReason::Supply(SupplyRefusal::BelowRootSpan { capacity: 523_776, least: 524_288 }), "SupplyRefusal::BelowRootSpan capacity=523776 least=524288"),
        (OpenReason::Gate(GateRefusal::CommandFailed(GateStep::Acquire)), "GateRefusal::CommandFailed step=Acquire"),
        metadata(MetadataOutcome::SlotUnreadable { slot: Slot::A }, "MetadataOutcome::SlotUnreadable slot=A"),
        metadata(MetadataOutcome::Unsupported { slot: Slot::B, version: 1 }, "MetadataOutcome::Unsupported slot=B version=1"),
        metadata(MetadataOutcome::ForeignFormat { slot: Slot::A, version: 2 }, "MetadataOutcome::ForeignFormat slot=A version=2"),
        single(Check::Records(StoreError::Unavailable), "SingleReachCheck::Records error=Unavailable"),
        single(Check::Reach(Reach::Shared), "SingleReachCheck::Reach reach=Shared"),
        single(
            Check::PastLimit(crate::failover::restart::tests::past_limit(3)),
            "SingleReachCheck::PastLimit shard=7 generation=3 session=12884901894 version=5 limit=4294967294",
        ),
        single(Check::Window(10_000_001), "SingleReachCheck::Window window_us=10000001"),
        single(Check::Volume(Trigger::VolumeState), "SingleReachCheck::Volume trigger=VolumeState"),
        single(Check::Exhausted(SessionRefusal::AttemptsExhausted), "SingleReachCheck::Exhausted refusal=AttemptsExhausted"),
        single(Check::Local(Local::Absent), "SingleReachCheck::Local local=Absent"),
        single(Check::Persist(AdmissionError::Retained), "SingleReachCheck::Persist error=Retained"),
        single(Check::EnrollRefused(Enrollment::Unattached), "SingleReachCheck::EnrollRefused refusal=Unattached"),
        single(Check::EnrollWrite(StoreError::Unknown), "SingleReachCheck::EnrollWrite error=Unknown"),
        single(Check::Driver(Driver::LiveQueues), "SingleReachCheck::Driver driver=LiveQueues"),
        single(Check::Ready(Failed(None)), "SingleReachCheck::Ready failed=Failed(None)"),
        single(Check::Statement(Statement::Limits), "SingleReachCheck::Statement statement=Limits"),
        single(Check::Mapped(Reach::Attached), "SingleReachCheck::Mapped reach=Attached"),
        single(Check::Bump(StoreError::Unknown), "SingleReachCheck::Bump error=Unknown"),
        single(Check::Confirm(StoreError::Unknown), "SingleReachCheck::Confirm error=Unknown"),
        single(Check::Reread(StoreError::Unavailable), "SingleReachCheck::Reread error=Unavailable"),
        single(Check::Coverage(FenceRefused::Unresolved { page: 1 }), "SingleReachCheck::Coverage refused=Unresolved { page: 1 }"),
        single(Check::Hold(AdmissionError::UNWRITTEN), "SingleReachCheck::Hold error=DurableWrite(authority: write: Input/output error (os error 5))"),
        single(Check::Release(AdmissionError::UNWRITTEN), "SingleReachCheck::Release error=DurableWrite(authority: write: Input/output error (os error 5))"),
        (OpenReason::OwnerLock(WouldBlock), "OpenReason::OwnerLock error=WouldBlock"),
        (
            OpenReason::SharedPages { lacks_bytes: 4_097 },
            "OpenReason::SharedPages lacks_bytes=4097 engine_bytes has no room for the tables of the shared tail pages that hold objects of this volume; the checkpoint is kept; start under the file of the start before",
        ),
    ];
    printed
}

/// The line of a start that the volume's roots held says what the start saw, the three causes that it cannot tell apart,
/// and the one act that is right for each: the shard stays as it is until the escalation owner has compared.
#[test]
fn a_start_held_behind_its_roots_prints_what_it_saw_and_leaves_the_shard_as_it_is() {
    let held = OpenReason::Metadata(MetadataOutcome::RecordBehind);
    assert_eq!(
        held.to_string(),
        "MetadataOutcome::RecordBehind the volume's highest root lies above every session that this shard's record names; this start cannot tell a store that went back from another volume under this name or from another shard's root; leave this shard as it is, with no start, no stop and no write for it, while the escalation owner compares the shard's record, the volume and the table's history"
    );
}

#[test]
fn every_code_that_carries_a_value_prints_each_field_as_field_value() {
    let printed = printed();
    for (reason, text) in &printed {
        assert_eq!(reason.to_string(), *text, "{reason:?}");
    }
    let listed = [
        carrying::<crate::bind::IdentityError>(),
        carrying::<crate::storage::SpdkAttachError>(),
        carrying::<AttachError>(),
        carrying::<crate::storage::AreaRefusal>(),
        carrying::<crate::storage::TileRefusal>(),
        carrying::<ProfileRefusal>(),
        carrying::<AtomicsRefusal>(),
        carrying::<DeriveRefusal>(),
        carrying::<SupplyRefusal>(),
        carrying::<GateRefusal>(),
        carrying::<MetadataOutcome>(),
        carrying::<LoadRefusal>(),
        carrying::<crate::failover::single_reach::SingleReachCheck>(),
    ];
    let variants = listed.iter().map(|(count, _)| count).sum::<usize>();
    assert_eq!(
        variants + 6,
        codes().len(),
        "the listed enums, the owner lock, the unfit plan, the shared pages and the three acceptances are every code"
    );
    let mut carrying = listed
        .into_iter()
        .flat_map(|(_, names)| names)
        .collect::<Vec<_>>();
    carrying.push("OpenReason::OwnerLock".to_owned());
    carrying.push("OpenReason::SharedPages".to_owned());
    let sampled = printed
        .iter()
        .map(|(_, text)| text.split(' ').next().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        sampled, carrying,
        "one sample for each code that carries a value, in the order of the coded lists"
    );
}

fn unread() -> Box<super::Unread> {
    Box::new(super::Unread {
        units: 2,
        first_unit: Some(5),
        blocks: 3,
        first_lsn: None,
        disputed_units: 1,
        disputed_blocks: 0,
        second_reads: 4,
        unit_read: Some(ReadEnd::Status(DeviceStatus::Nvme((2 << 9) | (0x81 << 1)))),
        lsn_read: None,
        failed_reads: super::super::report::FailedReads::default(),
    })
}

#[test]
fn an_unread_reason_prints_its_refusal_code_its_cause_and_the_unread_account() {
    let account = "unread_units=2 first_unread_unit=5 unread_blocks=3 first_unread_lsn=- disputed_units=1 \
                   disputed_blocks=0 second_reads=4 first_unit_read=Nvme(1282) first_lsn_read=-";
    for (cause, code) in [
        (None, "LoadRefusal::Unreadable"),
        (
            Some(LoadCause::Saved),
            "LoadRefusal::Unreadable cause=Saved",
        ),
    ] {
        let reason = OpenReason::Unread(LoadRefusal::Unreadable, cause, unread());
        assert_eq!(reason.to_string(), format!("{code} {account}"));
    }
    let located = super::Unread {
        first_lsn: Some(7),
        ..*unread()
    };
    let printed = OpenReason::Unread(
        LoadRefusal::Units,
        Some(LoadCause::Limit),
        Box::new(located),
    );
    assert!(
        (printed.to_string()).starts_with("LoadRefusal::Units cause=Limit unread_units=2 ")
            && printed.to_string().contains(" first_unread_lsn=7 "),
        "{printed}"
    );
    let failed = super::Unread {
        failed_reads: super::super::report::FailedReads {
            any: true,
            first_units: [Some(64), Some(0), None, None],
        },
        ..*unread()
    };
    assert_eq!(
        OpenReason::Unread(LoadRefusal::Unreadable, None, Box::new(failed)).to_string(),
        format!("LoadRefusal::Unreadable {account} failed_reads=2 failed_read_units=64,0")
    );
    // A kernel result, a transfer of 8,192 bytes, a stop and a refused submission, each in the block's field
    // behind the unit's status word 0x0502.
    for (end, word) in [
        (ReadEnd::Status(DeviceStatus::Kernel(-5)), "Kernel(-5)"),
        (ReadEnd::Short { transferred: 8192 }, "Short(8192)"),
        (ReadEnd::Stopped, "Stopped"),
        (
            ReadEnd::Refused(Some(RefusalReason::InvalidRange)),
            "Refused(InvalidRange)",
        ),
        (ReadEnd::Refused(None), "Refused(Table)"),
    ] {
        let ended = super::Unread {
            lsn_read: Some(end),
            ..located
        };
        let printed =
            OpenReason::Unread(LoadRefusal::Unreadable, None, Box::new(ended)).to_string();
        let tail = format!(" second_reads=4 first_unit_read=Nvme(1282) first_lsn_read={word}");
        assert!(printed.ends_with(&tail), "{printed}");
    }
    for (end, word) in [
        (ReadEnd::Late, "Late"),
        (ReadEnd::Unconfirmed, "Unconfirmed"),
    ] {
        let ended = super::Unread {
            unit_read: Some(end),
            ..located
        };
        let printed =
            OpenReason::Unread(LoadRefusal::Unreadable, None, Box::new(ended)).to_string();
        let tail = format!(" second_reads=4 first_unit_read={word} first_lsn_read=-");
        assert!(printed.ends_with(&tail), "{printed}");
    }
}

#[test]
fn a_caused_reason_prints_its_refusal_code_then_its_cause() {
    for (cause, word) in [
        (LoadCause::Saved, "Saved"),
        (LoadCause::Limit, "Limit"),
        (LoadCause::Clock, "Clock"),
    ] {
        assert_eq!(
            OpenReason::unloadable(LoadRefusal::Units, Some(cause), None).to_string(),
            format!("LoadRefusal::Units cause={word}")
        );
    }
    assert_eq!(
        OpenReason::unloadable(LoadRefusal::Limits, None, None).to_string(),
        "LoadRefusal::Limits"
    );
}

#[test]
fn a_clock_reason_prints_behind_the_cause_clock_and_beside_no_other_cause() {
    use crate::storage::portable::{ClockInput, ClockReason};
    let reason = Some(ClockReason::MissingInput(ClockInput::Segment));
    assert_eq!(
        OpenReason::unloadable(LoadRefusal::Unrestorable, Some(LoadCause::Clock), reason)
            .to_string(),
        "LoadRefusal::Unrestorable cause=Clock reason=MissingInput sub_reason=Missing"
    );
    for (cause, printed) in [
        (
            Some(LoadCause::Saved),
            "LoadRefusal::Unrestorable cause=Saved",
        ),
        (
            Some(LoadCause::Limit),
            "LoadRefusal::Unrestorable cause=Limit",
        ),
        (None, "LoadRefusal::Unrestorable"),
    ] {
        assert_eq!(
            OpenReason::unloadable(LoadRefusal::Unrestorable, cause, reason).to_string(),
            printed
        );
    }
}

#[test]
fn a_clock_reason_prints_ahead_of_the_unread_account_and_a_clock_cause_alone_keeps_it() {
    use crate::storage::portable::{ClockInput, ClockReason};
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    let (refusal, clock) = (LoadRefusal::Unrestorable, Some(LoadCause::Clock));
    let both = OpenReason::refused(refusal, clock, Some(reason), Some(*unread()));
    assert_eq!(
        both,
        OpenReason::Clocked(refusal, reason, Some(unread())),
        "the clock's reason stands ahead of an unread account"
    );
    assert_eq!(
        both.to_string(),
        "LoadRefusal::Unrestorable cause=Clock reason=MissingInput sub_reason=Missing unread_units=2 \
         first_unread_unit=5 unread_blocks=3 first_unread_lsn=- disputed_units=1 disputed_blocks=0 second_reads=4 \
         first_unit_read=Nvme(1282) first_lsn_read=-"
    );
    assert_eq!(
        OpenReason::refused(refusal, clock, Some(reason), None),
        OpenReason::Clocked(refusal, reason, None),
        "a clock reason of a load with no unread account prints alone"
    );
    assert_eq!(
        OpenReason::refused(refusal, clock, None, Some(*unread())),
        OpenReason::Unread(refusal, clock, unread()),
        "a clock cause with no reason keeps the unread account"
    );
    for cause in [None, Some(LoadCause::Saved), Some(LoadCause::Limit)] {
        assert_eq!(
            OpenReason::refused(refusal, cause, Some(reason), Some(*unread())),
            OpenReason::Unread(refusal, cause, unread()),
            "{cause:?}: a reason beside another cause is no clock reason"
        );
        assert_eq!(
            OpenReason::refused(refusal, cause, None, None),
            OpenReason::unloadable(refusal, cause, None),
            "{cause:?}: with no unread account the load's reason stands"
        );
    }
}
