/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/* The layout a C11 caller gets from the public header, in declaration order. */
#include <stddef.h>
#include <stdio.h>
#include <kestrike.h>

/* Select on the address: an array must retain both its element type and its bound. */
#define TYPE(t) t *: #t
#define ARRAY(t, n) t (*)[n]: #t "[" #n "]"
#define TYPE_NAME(p) _Generic((p), \
	TYPE(uint8_t), TYPE(uint16_t), TYPE(uint32_t), TYPE(int32_t), TYPE(uint64_t), \
	TYPE(const uint8_t *), TYPE(const uint32_t *), TYPE(const kestrike_pool *), \
	TYPE(const kestrike_peer *), TYPE(const kestrike_client *), TYPE(const kestrike_slot *), \
	TYPE(kestrike_runtime_token), TYPE(kestrike_ticket), TYPE(kestrike_loan_token), \
	TYPE(kestrike_completion), ARRAY(uint8_t, 4), ARRAY(uint8_t, 16), \
	ARRAY(uint32_t, 16), ARRAY(uint64_t, 8), ARRAY(uint64_t, 24))

#define RECORD(s) printf("struct kestrike_" #s " size %zu alignment %zu\n", \
	sizeof(kestrike_##s), _Alignof(kestrike_##s))
#define FIELD(s, m) printf("field kestrike_" #s " " #m " offset %zu width %zu type %s\n", \
	offsetof(kestrike_##s, m), sizeof(((kestrike_##s *)0)->m), \
	TYPE_NAME(&((kestrike_##s *)0)->m))

int main(void)
{
	RECORD(pool);
	FIELD(pool, kind);
	FIELD(pool, count);
	FIELD(pool, buffer_len);

	RECORD(peer);
	FIELD(peer, address);
	FIELD(peer, port);

	RECORD(client);
	FIELD(client, fetch_retry_us);
	FIELD(client, upload_retry_us);
	FIELD(client, bootstrap_retry_us);
	FIELD(client, endpoint);
	FIELD(client, principal);
	FIELD(client, slots);
	FIELD(client, window);
	FIELD(client, fetch_attempts);
	FIELD(client, fetch_window);
	FIELD(client, fetch_boxes);
	FIELD(client, upload_attempts);
	FIELD(client, bootstrap_attempts);
	FIELD(client, batch);

	RECORD(slot);
	FIELD(slot, endpoints);
	FIELD(slot, endpoints_count);
	FIELD(slot, shard);

	RECORD(config);
	FIELD(config, size);
	FIELD(config, version);
	FIELD(config, pools);
	FIELD(config, nodes);
	FIELD(config, peers);
	FIELD(config, hugepage_dir);
	FIELD(config, mappings);
	FIELD(config, key);
	FIELD(config, clients);
	FIELD(config, slots);
	FIELD(config, controller_endpoint);
	FIELD(config, batch);
	FIELD(config, recovery_us);
	FIELD(config, teardown_us);
	FIELD(config, engine_bytes);
	FIELD(config, idle_sleep_us);
	FIELD(config, backoff_ceiling_us);
	FIELD(config, silence_floor_us);
	FIELD(config, pools_count);
	FIELD(config, nodes_count);
	FIELD(config, peers_count);
	FIELD(config, hugepage_dir_len);
	FIELD(config, mappings_len);
	FIELD(config, clients_count);
	FIELD(config, slots_count);
	FIELD(config, page);
	FIELD(config, reserve);
	FIELD(config, descriptors);
	FIELD(config, no_iommu);
	FIELD(config, principal);
	FIELD(config, key_epoch);
	FIELD(config, entries);
	FIELD(config, metadata_cap);
	FIELD(config, body_cap);
	FIELD(config, key_function);
	FIELD(config, supervisor);
	FIELD(config, controller_endpoint_len);
	FIELD(config, controller_requests);
	FIELD(config, controller_acknowledgements);
	FIELD(config, port);

	RECORD(runtime_token);
	FIELD(runtime_token, slot);
	FIELD(runtime_token, generation);

	RECORD(handle_token);
	FIELD(handle_token, slot);
	FIELD(handle_token, generation);

	RECORD(start_result);
	FIELD(start_result, runtime);
	FIELD(start_result, held_present);
	FIELD(start_result, held_count);
	FIELD(start_result, held);

	RECORD(stop_report);
	FIELD(stop_report, outcome_present);
	FIELD(stop_report, held_present);
	FIELD(stop_report, held);
	FIELD(stop_report, stages_present);
	FIELD(stop_report, stages_count);
	FIELD(stop_report, stages);
	FIELD(stop_report, outcome);

	RECORD(counters_record);
	FIELD(counters_record, entries_in_use);
	FIELD(counters_record, busy);
	FIELD(counters_record, late_results);
	FIELD(counters_record, fetch_get_retries);
	FIELD(counters_record, fetch_ack_retries);
	FIELD(counters_record, fetch_gap_acks);
	FIELD(counters_record, fetch_parked_answers);
	FIELD(counters_record, fetch_reordered);
	FIELD(counters_record, fetch_dropped);
	FIELD(counters_record, fetch_data_pressure);
	FIELD(counters_record, fetch_complete);
	FIELD(counters_record, fetch_missing);
	FIELD(counters_record, fetch_pressure);
	FIELD(counters_record, fetch_failed);
	FIELD(counters_record, fetch_incomplete);
	FIELD(counters_record, fetch_timed_out);
	FIELD(counters_record, fetch_cancelled);
	FIELD(counters_record, fetch_session_ended);
	FIELD(counters_record, fetch_gets_per_datagram);
	FIELD(counters_record, fetch_first_send_us);
	FIELD(counters_record, fetch_first_sends);
	FIELD(counters_record, refusals_no_session);
	FIELD(counters_record, refusals_receive_pressure);
	FIELD(counters_record, refusals_request_pressure);
	FIELD(counters_record, refusals_unrouted);
	FIELD(counters_record, strangers);
	FIELD(counters_record, rekeys_decided);
	FIELD(counters_record, fetch_present);
	FIELD(counters_record, refusals_present);
	FIELD(counters_record, key_epoch);

	RECORD(peer_row);
	FIELD(peer_row, activations);
	FIELD(peer_row, tenure_generation);
	FIELD(peer_row, slot);
	FIELD(peer_row, admitted);
	FIELD(peer_row, fault_present);
	FIELD(peer_row, fault);
	FIELD(peer_row, state);
	FIELD(peer_row, active_present);
	FIELD(peer_row, shard);
	FIELD(peer_row, tenure_epoch);
	FIELD(peer_row, owner_nonce);
	FIELD(peer_row, tenure_host);

	RECORD(ticket);
	FIELD(ticket, entry);
	FIELD(ticket, generation);

	RECORD(loan_token);
	FIELD(loan_token, slot);
	FIELD(loan_token, generation);

	RECORD(submit_result);
	FIELD(submit_result, ticket);
	FIELD(submit_result, attempted_us);
	FIELD(submit_result, ticket_present);
	FIELD(submit_result, cause);

	RECORD(lend_result);
	FIELD(lend_result, loan);
	FIELD(lend_result, attempted_us);
	FIELD(lend_result, loan_present);
	FIELD(lend_result, cause);

	RECORD(put);
	FIELD(put, key);
	FIELD(put, version);
	FIELD(put, intended_us);
	FIELD(put, deadline_us);
	FIELD(put, metadata_len);
	FIELD(put, body_len);
	FIELD(put, ttl_ms);

	RECORD(completion);
	FIELD(completion, bytes);
	FIELD(completion, allocation);
	FIELD(completion, intended_us);
	FIELD(completion, attempted_us);
	FIELD(completion, admitted_us);
	FIELD(completion, decided_us);
	FIELD(completion, end_us);
	FIELD(completion, metadata_len);
	FIELD(completion, body_len);
	FIELD(completion, endpoint);
	FIELD(completion, status_present);
	FIELD(completion, endpoint_present);
	FIELD(completion, allocation_present);
	FIELD(completion, admitted_present);
	FIELD(completion, status);
	FIELD(completion, outcome);

	RECORD(taken);
	FIELD(taken, completion);
	FIELD(taken, state);

	RECORD(rekey_result);
	FIELD(rekey_result, decision);
	FIELD(rekey_result, result);
	FIELD(rekey_result, cause_present);
	FIELD(rekey_result, decision_present);
	FIELD(rekey_result, cause);
	return ferror(stdout) || fflush(stdout) == EOF;
}
