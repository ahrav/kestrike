/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * The ABI test's layout probe, valid as C11 and as C++17. It includes
 * kestrike.h from the directory its compiler is given and prints one row for
 * each struct of the header, `struct <name> size <bytes> alignment <bytes>`,
 * and one for each member behind its struct's row, `field <struct> <member>
 * offset <bytes> width <bytes>`, as its compiler lays the header out. It
 * links no library and calls nothing of it.
 *
 * Ahead of the rows it holds the four records of a place and its generation
 * to their natural layout at compile time: a build of this probe under a
 * packing of one byte does not compile. No caller's unit holds the
 * assertions.
 */

#include <kestrike.h>

#include <assert.h>
#include <stddef.h>
#include <stdio.h>

#ifndef __cplusplus
#include <stdalign.h>
#endif

#define NAME_OF_A_PLACE(type)                                                \
	static_assert(sizeof(type) == 2 * sizeof(uint64_t) &&                \
			      alignof(type) == alignof(uint64_t) &&          \
			      offsetof(type, generation) == sizeof(uint64_t), \
		      #type " is laid out under another packing")

NAME_OF_A_PLACE(kestrike_runtime_token);
NAME_OF_A_PLACE(kestrike_handle_token);
NAME_OF_A_PLACE(kestrike_ticket);
NAME_OF_A_PLACE(kestrike_loan_token);

#define RECORD(type)                                         \
	printf("struct " #type " size %zu alignment %zu\n", \
	       sizeof(type), alignof(type))

#define MEMBER(type, member)                                       \
	printf("field " #type " " #member " offset %zu width %zu\n", \
	       offsetof(type, member), sizeof(((type *)0)->member))

int main(void)
{
	RECORD(kestrike_pool);
	MEMBER(kestrike_pool, kind);
	MEMBER(kestrike_pool, count);
	MEMBER(kestrike_pool, buffer_len);
	RECORD(kestrike_peer);
	MEMBER(kestrike_peer, address);
	MEMBER(kestrike_peer, port);
	RECORD(kestrike_client);
	MEMBER(kestrike_client, fetch_retry_us);
	MEMBER(kestrike_client, upload_retry_us);
	MEMBER(kestrike_client, bootstrap_retry_us);
	MEMBER(kestrike_client, endpoint);
	MEMBER(kestrike_client, principal);
	MEMBER(kestrike_client, slots);
	MEMBER(kestrike_client, window);
	MEMBER(kestrike_client, fetch_attempts);
	MEMBER(kestrike_client, fetch_window);
	MEMBER(kestrike_client, fetch_boxes);
	MEMBER(kestrike_client, upload_attempts);
	MEMBER(kestrike_client, bootstrap_attempts);
	MEMBER(kestrike_client, batch);
	RECORD(kestrike_slot);
	MEMBER(kestrike_slot, endpoints);
	MEMBER(kestrike_slot, endpoints_count);
	MEMBER(kestrike_slot, shard);
	RECORD(kestrike_config);
	MEMBER(kestrike_config, size);
	MEMBER(kestrike_config, version);
	MEMBER(kestrike_config, pools);
	MEMBER(kestrike_config, nodes);
	MEMBER(kestrike_config, peers);
	MEMBER(kestrike_config, hugepage_dir);
	MEMBER(kestrike_config, mappings);
	MEMBER(kestrike_config, key);
	MEMBER(kestrike_config, clients);
	MEMBER(kestrike_config, slots);
	MEMBER(kestrike_config, controller_endpoint);
	MEMBER(kestrike_config, batch);
	MEMBER(kestrike_config, recovery_us);
	MEMBER(kestrike_config, teardown_us);
	MEMBER(kestrike_config, engine_bytes);
	MEMBER(kestrike_config, idle_sleep_us);
	MEMBER(kestrike_config, backoff_ceiling_us);
	MEMBER(kestrike_config, silence_floor_us);
	MEMBER(kestrike_config, pools_count);
	MEMBER(kestrike_config, nodes_count);
	MEMBER(kestrike_config, peers_count);
	MEMBER(kestrike_config, hugepage_dir_len);
	MEMBER(kestrike_config, mappings_len);
	MEMBER(kestrike_config, clients_count);
	MEMBER(kestrike_config, slots_count);
	MEMBER(kestrike_config, page);
	MEMBER(kestrike_config, reserve);
	MEMBER(kestrike_config, descriptors);
	MEMBER(kestrike_config, no_iommu);
	MEMBER(kestrike_config, principal);
	MEMBER(kestrike_config, key_epoch);
	MEMBER(kestrike_config, entries);
	MEMBER(kestrike_config, metadata_cap);
	MEMBER(kestrike_config, body_cap);
	MEMBER(kestrike_config, key_function);
	MEMBER(kestrike_config, supervisor);
	MEMBER(kestrike_config, controller_endpoint_len);
	MEMBER(kestrike_config, controller_requests);
	MEMBER(kestrike_config, controller_acknowledgements);
	MEMBER(kestrike_config, port);
	RECORD(kestrike_runtime_token);
	MEMBER(kestrike_runtime_token, slot);
	MEMBER(kestrike_runtime_token, generation);
	RECORD(kestrike_handle_token);
	MEMBER(kestrike_handle_token, slot);
	MEMBER(kestrike_handle_token, generation);
	RECORD(kestrike_start_result);
	MEMBER(kestrike_start_result, runtime);
	MEMBER(kestrike_start_result, held_present);
	MEMBER(kestrike_start_result, held_count);
	MEMBER(kestrike_start_result, held);
	RECORD(kestrike_stop_report);
	MEMBER(kestrike_stop_report, outcome_present);
	MEMBER(kestrike_stop_report, held_present);
	MEMBER(kestrike_stop_report, held);
	MEMBER(kestrike_stop_report, stages_present);
	MEMBER(kestrike_stop_report, stages_count);
	MEMBER(kestrike_stop_report, stages);
	MEMBER(kestrike_stop_report, outcome);
	RECORD(kestrike_counters_record);
	MEMBER(kestrike_counters_record, entries_in_use);
	MEMBER(kestrike_counters_record, busy);
	MEMBER(kestrike_counters_record, late_results);
	MEMBER(kestrike_counters_record, fetch_get_retries);
	MEMBER(kestrike_counters_record, fetch_ack_retries);
	MEMBER(kestrike_counters_record, fetch_gap_acks);
	MEMBER(kestrike_counters_record, fetch_parked_answers);
	MEMBER(kestrike_counters_record, fetch_reordered);
	MEMBER(kestrike_counters_record, fetch_dropped);
	MEMBER(kestrike_counters_record, fetch_data_pressure);
	MEMBER(kestrike_counters_record, fetch_complete);
	MEMBER(kestrike_counters_record, fetch_missing);
	MEMBER(kestrike_counters_record, fetch_pressure);
	MEMBER(kestrike_counters_record, fetch_failed);
	MEMBER(kestrike_counters_record, fetch_incomplete);
	MEMBER(kestrike_counters_record, fetch_timed_out);
	MEMBER(kestrike_counters_record, fetch_cancelled);
	MEMBER(kestrike_counters_record, fetch_session_ended);
	MEMBER(kestrike_counters_record, fetch_gets_per_datagram);
	MEMBER(kestrike_counters_record, fetch_first_send_us);
	MEMBER(kestrike_counters_record, fetch_first_sends);
	MEMBER(kestrike_counters_record, refusals_no_session);
	MEMBER(kestrike_counters_record, refusals_receive_pressure);
	MEMBER(kestrike_counters_record, refusals_request_pressure);
	MEMBER(kestrike_counters_record, refusals_unrouted);
	MEMBER(kestrike_counters_record, strangers);
	MEMBER(kestrike_counters_record, rekeys_decided);
	MEMBER(kestrike_counters_record, fetch_present);
	MEMBER(kestrike_counters_record, refusals_present);
	MEMBER(kestrike_counters_record, key_epoch);
	RECORD(kestrike_peer_row);
	MEMBER(kestrike_peer_row, activations);
	MEMBER(kestrike_peer_row, tenure_generation);
	MEMBER(kestrike_peer_row, slot);
	MEMBER(kestrike_peer_row, admitted);
	MEMBER(kestrike_peer_row, fault_present);
	MEMBER(kestrike_peer_row, fault);
	MEMBER(kestrike_peer_row, state);
	MEMBER(kestrike_peer_row, active_present);
	MEMBER(kestrike_peer_row, shard);
	MEMBER(kestrike_peer_row, tenure_epoch);
	MEMBER(kestrike_peer_row, owner_nonce);
	MEMBER(kestrike_peer_row, tenure_host);
	RECORD(kestrike_ticket);
	MEMBER(kestrike_ticket, entry);
	MEMBER(kestrike_ticket, generation);
	RECORD(kestrike_loan_token);
	MEMBER(kestrike_loan_token, slot);
	MEMBER(kestrike_loan_token, generation);
	RECORD(kestrike_submit_result);
	MEMBER(kestrike_submit_result, ticket);
	MEMBER(kestrike_submit_result, attempted_us);
	MEMBER(kestrike_submit_result, ticket_present);
	MEMBER(kestrike_submit_result, cause);
	RECORD(kestrike_lend_result);
	MEMBER(kestrike_lend_result, loan);
	MEMBER(kestrike_lend_result, attempted_us);
	MEMBER(kestrike_lend_result, loan_present);
	MEMBER(kestrike_lend_result, cause);
	RECORD(kestrike_put);
	MEMBER(kestrike_put, key);
	MEMBER(kestrike_put, version);
	MEMBER(kestrike_put, intended_us);
	MEMBER(kestrike_put, deadline_us);
	MEMBER(kestrike_put, metadata_len);
	MEMBER(kestrike_put, body_len);
	MEMBER(kestrike_put, ttl_ms);
	RECORD(kestrike_completion);
	MEMBER(kestrike_completion, bytes);
	MEMBER(kestrike_completion, allocation);
	MEMBER(kestrike_completion, intended_us);
	MEMBER(kestrike_completion, attempted_us);
	MEMBER(kestrike_completion, admitted_us);
	MEMBER(kestrike_completion, decided_us);
	MEMBER(kestrike_completion, end_us);
	MEMBER(kestrike_completion, metadata_len);
	MEMBER(kestrike_completion, body_len);
	MEMBER(kestrike_completion, endpoint);
	MEMBER(kestrike_completion, status_present);
	MEMBER(kestrike_completion, endpoint_present);
	MEMBER(kestrike_completion, allocation_present);
	MEMBER(kestrike_completion, admitted_present);
	MEMBER(kestrike_completion, status);
	MEMBER(kestrike_completion, outcome);
	RECORD(kestrike_taken);
	MEMBER(kestrike_taken, completion);
	MEMBER(kestrike_taken, state);
	RECORD(kestrike_rekey_result);
	MEMBER(kestrike_rekey_result, decision);
	MEMBER(kestrike_rekey_result, result);
	MEMBER(kestrike_rekey_result, cause_present);
	MEMBER(kestrike_rekey_result, decision_present);
	MEMBER(kestrike_rekey_result, cause);
	return 0;
}
