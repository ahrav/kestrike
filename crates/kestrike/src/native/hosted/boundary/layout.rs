//! The committed rows of each record's layout, held at compile time by each build of this crate for AArch64 Linux: a build in which a record of `abi` has another size or alignment than its row of `crates/kestrike-c/tests/abi/layout.aarch64`, or a member another offset or width, does not compile.
//!
//! A C program reads each record by those rows, and the library it links is the C interface's release build, which compiles this crate with the settings of that build. A case measures a record in the build of its own test target, which has other settings, so a record whose members change places under a build setting passes each such case. The assertions here are constant items, evaluated by the build they stand in and adding no symbol to it, so they are a reading of the layout in the build that ships.
//!
//! Invariants owned by this module:
//!
//! - THE ROWS ARE WRITTEN OUT: `committed!` makes one constant item a record. Its first assertion holds the record's size and alignment and fails with the struct's row as its message; one assertion for each member holds the member's offset and its width, which `width` reads from a borrow of the member, and fails with the member's row up to its type. Each line of the block is a committed row up to its type, a struct's line with the record's name in `abi` behind it.
//! - ONE CONDITION: the rows are an AArch64 build's, so the whole file stands under that architecture and under no other condition, and the boundary's root names the module under none. A build for another architecture holds no row.
//! - THE FILE IS ITS RENDERING: the case `pins::the_boundary_s_layout_holds_each_committed_row_and_stands_under_one_condition` of the C crate's `abi` target renders this file behind its text from the committed rows and its own copy of the lines ahead of the block, and fails where the file differs from the rendering by a byte. A record, its row and its line here change in one change: a stale line stops this crate's build at that line, ahead of any case.
//! - WHAT THE ROWS DO NOT HOLD: a build passes these assertions with a member retyped at its width, with a further member where a record's padding stands, which moves no number of a row, and with another number for an enumerator than the header states, since the header's numbers are read by a C program's compiler and by the `abi` target's cases in that target's own build. On an architecture other than AArch64 a build holds no row. The cases of the C crate's `abi` target hold a member's type, the list of a record's members and the table's numbers in that target's own build alone.

#![cfg(target_arch = "aarch64")]

use std::mem::offset_of;

use super::abi;

const fn width<Record, Member>(_: fn(&Record) -> &Member) -> usize {
    size_of::<Member>()
}

macro_rules! committed {
    ($(
        struct $name:ident size $size:literal alignment $alignment:literal for $record:path;
        $(field $of:ident $member:ident offset $offset:literal width $width:literal;)*
    )*) => {$(
        const _: () = {
            assert!(
                size_of::<$record>() == $size && align_of::<$record>() == $alignment,
                concat!("struct ", stringify!($name), " size ", $size, " alignment ", $alignment)
            );
            $(assert!(
                offset_of!($record, $member) == $offset
                    && width(|record: &$record| &record.$member) == $width,
                concat!(
                    "field ", stringify!($of), " ", stringify!($member),
                    " offset ", $offset, " width ", $width
                )
            );)*
        };
    )*};
}

committed! {
    struct kestrike_pool size 12 alignment 4 for abi::Pool;
    field kestrike_pool kind offset 0 width 4;
    field kestrike_pool count offset 4 width 4;
    field kestrike_pool buffer_len offset 8 width 4;
    struct kestrike_peer size 6 alignment 2 for abi::Peer;
    field kestrike_peer address offset 0 width 4;
    field kestrike_peer port offset 4 width 2;
    struct kestrike_client size 64 alignment 8 for abi::Client;
    field kestrike_client fetch_retry_us offset 0 width 8;
    field kestrike_client upload_retry_us offset 8 width 8;
    field kestrike_client bootstrap_retry_us offset 16 width 8;
    field kestrike_client endpoint offset 24 width 4;
    field kestrike_client principal offset 28 width 4;
    field kestrike_client slots offset 32 width 4;
    field kestrike_client window offset 36 width 4;
    field kestrike_client fetch_attempts offset 40 width 4;
    field kestrike_client fetch_window offset 44 width 4;
    field kestrike_client fetch_boxes offset 48 width 4;
    field kestrike_client upload_attempts offset 52 width 4;
    field kestrike_client bootstrap_attempts offset 56 width 4;
    field kestrike_client batch offset 60 width 4;
    struct kestrike_slot size 16 alignment 8 for abi::Slot;
    field kestrike_slot endpoints offset 0 width 8;
    field kestrike_slot endpoints_count offset 8 width 4;
    field kestrike_slot shard offset 12 width 4;
    struct kestrike_config size 224 alignment 8 for abi::Config;
    field kestrike_config size offset 0 width 4;
    field kestrike_config version offset 4 width 4;
    field kestrike_config pools offset 8 width 8;
    field kestrike_config nodes offset 16 width 8;
    field kestrike_config peers offset 24 width 8;
    field kestrike_config hugepage_dir offset 32 width 8;
    field kestrike_config mappings offset 40 width 8;
    field kestrike_config key offset 48 width 8;
    field kestrike_config clients offset 56 width 8;
    field kestrike_config slots offset 64 width 8;
    field kestrike_config controller_endpoint offset 72 width 8;
    field kestrike_config batch offset 80 width 8;
    field kestrike_config recovery_us offset 88 width 8;
    field kestrike_config teardown_us offset 96 width 8;
    field kestrike_config engine_bytes offset 104 width 8;
    field kestrike_config idle_sleep_us offset 112 width 8;
    field kestrike_config backoff_ceiling_us offset 120 width 8;
    field kestrike_config silence_floor_us offset 128 width 8;
    field kestrike_config pools_count offset 136 width 4;
    field kestrike_config nodes_count offset 140 width 4;
    field kestrike_config peers_count offset 144 width 4;
    field kestrike_config hugepage_dir_len offset 148 width 4;
    field kestrike_config mappings_len offset 152 width 4;
    field kestrike_config clients_count offset 156 width 4;
    field kestrike_config slots_count offset 160 width 4;
    field kestrike_config page offset 164 width 4;
    field kestrike_config reserve offset 168 width 4;
    field kestrike_config descriptors offset 172 width 4;
    field kestrike_config no_iommu offset 176 width 4;
    field kestrike_config principal offset 180 width 4;
    field kestrike_config key_epoch offset 184 width 4;
    field kestrike_config entries offset 188 width 4;
    field kestrike_config metadata_cap offset 192 width 4;
    field kestrike_config body_cap offset 196 width 4;
    field kestrike_config key_function offset 200 width 4;
    field kestrike_config supervisor offset 204 width 4;
    field kestrike_config controller_endpoint_len offset 208 width 4;
    field kestrike_config controller_requests offset 212 width 4;
    field kestrike_config controller_acknowledgements offset 216 width 4;
    field kestrike_config port offset 220 width 2;
    struct kestrike_runtime_token size 16 alignment 8 for abi::RuntimeToken;
    field kestrike_runtime_token slot offset 0 width 4;
    field kestrike_runtime_token generation offset 8 width 8;
    struct kestrike_handle_token size 16 alignment 8 for abi::HandleToken;
    field kestrike_handle_token slot offset 0 width 4;
    field kestrike_handle_token generation offset 8 width 8;
    struct kestrike_start_result size 88 alignment 8 for abi::StartResult;
    field kestrike_start_result runtime offset 0 width 16;
    field kestrike_start_result held_present offset 16 width 4;
    field kestrike_start_result held_count offset 20 width 4;
    field kestrike_start_result held offset 24 width 64;
    struct kestrike_stop_report size 88 alignment 4 for abi::StopReport;
    field kestrike_stop_report outcome_present offset 0 width 4;
    field kestrike_stop_report held_present offset 4 width 4;
    field kestrike_stop_report held offset 8 width 4;
    field kestrike_stop_report stages_present offset 12 width 4;
    field kestrike_stop_report stages_count offset 16 width 4;
    field kestrike_stop_report stages offset 20 width 64;
    field kestrike_stop_report outcome offset 84 width 1;
    struct kestrike_counters_record size 472 alignment 8 for abi::CountersRecord;
    field kestrike_counters_record entries_in_use offset 0 width 8;
    field kestrike_counters_record busy offset 8 width 8;
    field kestrike_counters_record late_results offset 16 width 8;
    field kestrike_counters_record fetch_get_retries offset 24 width 8;
    field kestrike_counters_record fetch_ack_retries offset 32 width 8;
    field kestrike_counters_record fetch_gap_acks offset 40 width 8;
    field kestrike_counters_record fetch_parked_answers offset 48 width 8;
    field kestrike_counters_record fetch_reordered offset 56 width 8;
    field kestrike_counters_record fetch_dropped offset 64 width 8;
    field kestrike_counters_record fetch_data_pressure offset 72 width 8;
    field kestrike_counters_record fetch_complete offset 80 width 8;
    field kestrike_counters_record fetch_missing offset 88 width 8;
    field kestrike_counters_record fetch_pressure offset 96 width 8;
    field kestrike_counters_record fetch_failed offset 104 width 8;
    field kestrike_counters_record fetch_incomplete offset 112 width 8;
    field kestrike_counters_record fetch_timed_out offset 120 width 8;
    field kestrike_counters_record fetch_cancelled offset 128 width 8;
    field kestrike_counters_record fetch_session_ended offset 136 width 8;
    field kestrike_counters_record fetch_gets_per_datagram offset 144 width 64;
    field kestrike_counters_record fetch_first_send_us offset 208 width 8;
    field kestrike_counters_record fetch_first_sends offset 216 width 192;
    field kestrike_counters_record refusals_no_session offset 408 width 8;
    field kestrike_counters_record refusals_receive_pressure offset 416 width 8;
    field kestrike_counters_record refusals_request_pressure offset 424 width 8;
    field kestrike_counters_record refusals_unrouted offset 432 width 8;
    field kestrike_counters_record strangers offset 440 width 8;
    field kestrike_counters_record rekeys_decided offset 448 width 8;
    field kestrike_counters_record fetch_present offset 456 width 4;
    field kestrike_counters_record refusals_present offset 460 width 4;
    field kestrike_counters_record key_epoch offset 464 width 4;
    struct kestrike_peer_row size 80 alignment 8 for abi::PeerRow;
    field kestrike_peer_row activations offset 0 width 8;
    field kestrike_peer_row tenure_generation offset 8 width 8;
    field kestrike_peer_row slot offset 16 width 4;
    field kestrike_peer_row admitted offset 20 width 4;
    field kestrike_peer_row fault_present offset 24 width 4;
    field kestrike_peer_row fault offset 28 width 4;
    field kestrike_peer_row state offset 32 width 4;
    field kestrike_peer_row active_present offset 36 width 4;
    field kestrike_peer_row shard offset 40 width 4;
    field kestrike_peer_row tenure_epoch offset 44 width 4;
    field kestrike_peer_row owner_nonce offset 48 width 16;
    field kestrike_peer_row tenure_host offset 64 width 16;
    struct kestrike_ticket size 16 alignment 8 for abi::Ticket;
    field kestrike_ticket entry offset 0 width 4;
    field kestrike_ticket generation offset 8 width 8;
    struct kestrike_loan_token size 16 alignment 8 for abi::LoanToken;
    field kestrike_loan_token slot offset 0 width 4;
    field kestrike_loan_token generation offset 8 width 8;
    struct kestrike_submit_result size 32 alignment 8 for abi::SubmitResult;
    field kestrike_submit_result ticket offset 0 width 16;
    field kestrike_submit_result attempted_us offset 16 width 8;
    field kestrike_submit_result ticket_present offset 24 width 4;
    field kestrike_submit_result cause offset 28 width 1;
    struct kestrike_lend_result size 32 alignment 8 for abi::LendResult;
    field kestrike_lend_result loan offset 0 width 16;
    field kestrike_lend_result attempted_us offset 16 width 8;
    field kestrike_lend_result loan_present offset 24 width 4;
    field kestrike_lend_result cause offset 28 width 1;
    struct kestrike_put size 48 alignment 8 for abi::Put;
    field kestrike_put key offset 0 width 8;
    field kestrike_put version offset 8 width 8;
    field kestrike_put intended_us offset 16 width 8;
    field kestrike_put deadline_us offset 24 width 8;
    field kestrike_put metadata_len offset 32 width 4;
    field kestrike_put body_len offset 36 width 4;
    field kestrike_put ttl_ms offset 40 width 4;
    struct kestrike_completion size 88 alignment 8 for abi::Completion;
    field kestrike_completion bytes offset 0 width 8;
    field kestrike_completion allocation offset 8 width 8;
    field kestrike_completion intended_us offset 16 width 8;
    field kestrike_completion attempted_us offset 24 width 8;
    field kestrike_completion admitted_us offset 32 width 8;
    field kestrike_completion decided_us offset 40 width 8;
    field kestrike_completion end_us offset 48 width 8;
    field kestrike_completion metadata_len offset 56 width 4;
    field kestrike_completion body_len offset 60 width 4;
    field kestrike_completion endpoint offset 64 width 4;
    field kestrike_completion status_present offset 68 width 4;
    field kestrike_completion endpoint_present offset 72 width 4;
    field kestrike_completion allocation_present offset 76 width 4;
    field kestrike_completion admitted_present offset 80 width 4;
    field kestrike_completion status offset 84 width 2;
    field kestrike_completion outcome offset 86 width 1;
    struct kestrike_taken size 96 alignment 8 for abi::Taken;
    field kestrike_taken completion offset 0 width 88;
    field kestrike_taken state offset 88 width 4;
    struct kestrike_rekey_result size 24 alignment 8 for abi::RekeyResult;
    field kestrike_rekey_result decision offset 0 width 8;
    field kestrike_rekey_result result offset 8 width 4;
    field kestrike_rekey_result cause_present offset 12 width 4;
    field kestrike_rekey_result decision_present offset 16 width 4;
    field kestrike_rekey_result cause offset 20 width 1;
}
