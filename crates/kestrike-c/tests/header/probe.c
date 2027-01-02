/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * The header's probe, valid as C11 and as C++17. It includes kestrike.h
 * from the directory its compiler is given, and calls the library it is
 * linked against: the version call, the starts the library refuses ahead of
 * any native step (no record, a record at another size, one at another
 * version, one whose only defect is its null credential, one the hosted
 * client refuses for its empty list of nodes), and each call of a token
 * that names nothing. Behind the refused calls it reads back the token of
 * the start's result, one member of the submit's record and one of the
 * lend's, and the three scalars a write, the rows' call and a cancel take:
 * each as it stood. It reads nothing of the take's record or of the
 * rekey's and no other member of those three; the boundary's own cases
 * hold every out-parameter of every refused call.
 * Last come two starts the library refuses at load: a record that passes
 * every check ahead of its client's fetch boxes, which are one below the
 * fetch window, and the same record with boxes that hold the window and
 * are one more than the receive buffers its reserve leaves. Behind each of
 * the two it reads the token of the start's result again: each member as
 * it stood.
 *
 * Each line it prints is a name, the number the call or the initializer
 * gave, and the number the header states for it. The test holds the two
 * numbers of every line equal, so the probe writes no number of the header
 * itself. Of the records it holds the size of kestrike_config alone,
 * through the start: no line here holds the size of another record or the
 * width of a scalar parameter.
 */

#include <kestrike.h>

#include <inttypes.h>
#include <stddef.h>
#include <stdio.h>

static void line(const char *name, uint64_t got, uint64_t want)
{
	printf("%s %" PRIu64 " %" PRIu64 "\n", name, got, want);
}

/*
 * Whether a record holds anything but zero behind its two head words: one
 * for a pointer that is not null or a number that is not zero, else zero.
 */
static uint64_t stated(const kestrike_config *config)
{
	uint64_t numbers = config->batch | config->recovery_us |
			   config->teardown_us | config->engine_bytes |
			   config->idle_sleep_us | config->backoff_ceiling_us |
			   config->silence_floor_us | config->pools_count |
			   config->nodes_count | config->peers_count |
			   config->hugepage_dir_len | config->mappings_len |
			   config->clients_count | config->slots_count |
			   config->page | config->reserve | config->descriptors |
			   config->no_iommu | config->principal |
			   config->key_epoch | config->entries |
			   config->metadata_cap | config->body_cap |
			   config->key_function | config->supervisor |
			   config->controller_endpoint_len |
			   (uint32_t)config->controller_requests |
			   (uint32_t)config->controller_acknowledgements |
			   config->port;
	int pointers = config->pools != NULL || config->nodes != NULL ||
		       config->peers != NULL || config->hugepage_dir != NULL ||
		       config->mappings != NULL || config->key != NULL ||
		       config->clients != NULL || config->slots != NULL ||
		       config->controller_endpoint != NULL;

	return (uint64_t)(numbers != 0 || pointers);
}

int main(void)
{
	static const uint8_t credential[32] = { 0 };
	static const uint32_t nodes[1] = { 0 };
	static const uint8_t hugepages[] = "/dev/hugepages";
	static const kestrike_pool whole[3] = {
		{ KESTRIKE_POOL_READ_RESPONSE, 8, 16384 },
		{ KESTRIKE_POOL_PACKET_RECEIVE, 8, 16384 },
		{ KESTRIKE_POOL_PACKET_HEADER, 8, 4096 },
	};
	static const kestrike_peer peers[1] = { { { 10, 0, 2, 7 }, 9000 } };
	static const uint32_t endpoints[1] = { 0 };
	static const kestrike_slot slots[1] = { { endpoints, 1, 1 } };
	/*
	 * In the record's order: the three retry times; the endpoint, the
	 * principal, the slots and the window; the fetch's resends, its
	 * window and its boxes, one box short of the window; the upload's
	 * resends, the bootstrap's resends and the batch.
	 */
	static const kestrike_client clients[1] = { {
		2000000, 2000000, 2000000,
		1, 0x0C11, 2, 4,
		8, 4, 3,
		8, 4, 2,
	} };
	/*
	 * The same client with 7 boxes: they hold its fetch window of 4, and
	 * the pool of 8 receive buffers less the reserve of 2 holds 6.
	 */
	static const kestrike_client crowded[1] = { {
		2000000, 2000000, 2000000,
		1, 0x0C11, 2, 4,
		8, 4, 7,
		8, 4, 2,
	} };
	static const uint8_t mappings[] = "/var/lib/kestrike/bind/mappings";
	kestrike_config config = KESTRIKE_CONFIG_INIT;
	kestrike_config resized = KESTRIKE_CONFIG_INIT;
	kestrike_config reversioned = KESTRIKE_CONFIG_INIT;
	kestrike_start_result result = { { 7, 7 }, 7, 7, { 7 } };
	kestrike_runtime_token no_runtime = { 0, 0 };
	kestrike_handle_token no_handle = { 0, 0 };
	kestrike_stop_report report;
	kestrike_counters_record record;
	kestrike_peer_row rows[1];
	uint32_t count = 7;
	kestrike_submit_result submit = { { 7, 7 }, 7, 7, 7 };
	kestrike_lend_result lending = { { 7, 7 }, 7, 7, 7 };
	kestrike_loan_token no_loan = { 0, 0 };
	kestrike_ticket no_ticket = { 0, 0 };
	kestrike_put put = { NULL, 1, 0, 1, 0, 1, 1 };
	kestrike_taken taken;
	kestrike_rekey_result rekeyed;
	uint8_t key[KESTRIKE_OBJECT_KEY_LEN] = { 0 };
	uint64_t written = 7;
	uint32_t ended = 7;
	uint64_t now = 0;

	line("version", kestrike_version(), KESTRIKE_ABI_VERSION);
	line("initializer-size", config.size, sizeof(kestrike_config));
	line("initializer-version", config.version, KESTRIKE_ABI_VERSION);
	line("initializer-rest", stated(&config), 0);
	line("start-null", (uint64_t)kestrike_start(NULL, &result),
	     KESTRIKE_REFUSED);
	resized.size += 1;
	line("start-resized", (uint64_t)kestrike_start(&resized, &result),
	     KESTRIKE_START_CONFIG_RECORD);
	reversioned.version += 1;
	line("start-reversioned",
	     (uint64_t)kestrike_start(&reversioned, &result),
	     KESTRIKE_START_CONFIG_RECORD);
	config.page = KESTRIKE_PAGE_2M;
	config.no_iommu = KESTRIKE_NO_IOMMU_REFUSED;
	config.key_function = KESTRIKE_KEY_FUNCTION_KEY_NUMBER;
	config.supervisor = KESTRIKE_SUPERVISOR_PARKING;
	line("start-no-credential", (uint64_t)kestrike_start(&config, &result),
	     KESTRIKE_REFUSED);
	config.key = credential;
	line("start-no-nodes", (uint64_t)kestrike_start(&config, &result),
	     KESTRIKE_START_CONFIG_DATAPLANE_NODES);
	line("result-slot", result.runtime.slot, 7);
	line("result-generation", result.runtime.generation, 7);
	line("stop-nothing", (uint64_t)kestrike_stop(no_runtime, &report),
	     KESTRIKE_REFUSED);
	line("handle-nothing",
	     (uint64_t)kestrike_handle(no_runtime, &no_handle),
	     KESTRIKE_REFUSED);
	line("now-nothing", (uint64_t)kestrike_now_us(no_handle, &now),
	     KESTRIKE_REFUSED);
	line("counters-nothing",
	     (uint64_t)kestrike_counters(no_handle, (uint32_t)sizeof(record),
					 &record),
	     KESTRIKE_REFUSED);
	line("peers-nothing",
	     (uint64_t)kestrike_counters_peers(no_handle,
					       (uint32_t)sizeof rows[0], rows,
					       1, &count),
	     KESTRIKE_REFUSED);
	put.key = key;
	line("get-nothing",
	     (uint64_t)kestrike_get(no_handle, key, 0, 1, &submit),
	     KESTRIKE_REFUSED);
	line("invalidate-nothing",
	     (uint64_t)kestrike_invalidate(no_handle, key, 1, 2, 0, 1, &submit),
	     KESTRIKE_REFUSED);
	line("lend-nothing", (uint64_t)kestrike_lend(no_handle, &lending),
	     KESTRIKE_REFUSED);
	line("lent-write-nothing",
	     (uint64_t)kestrike_lent_write(no_handle, no_loan, key, 1,
					   &written),
	     KESTRIKE_REFUSED);
	line("lent-put-nothing",
	     (uint64_t)kestrike_lent_put(no_handle, no_loan, &put, &submit),
	     KESTRIKE_REFUSED);
	line("lent-release-nothing",
	     (uint64_t)kestrike_lent_release(no_handle, no_loan),
	     KESTRIKE_REFUSED);
	line("take-nothing",
	     (uint64_t)kestrike_take(no_handle, no_ticket, &taken),
	     KESTRIKE_REFUSED);
	line("wait-nothing",
	     (uint64_t)kestrike_wait(no_handle, no_ticket, &taken),
	     KESTRIKE_REFUSED);
	line("cancel-nothing",
	     (uint64_t)kestrike_cancel(no_handle, no_ticket, &ended),
	     KESTRIKE_REFUSED);
	line("completion-release-nothing",
	     (uint64_t)kestrike_completion_release(no_handle, no_ticket),
	     KESTRIKE_REFUSED);
	line("rekey-nothing",
	     (uint64_t)kestrike_rekey(no_handle, 1, credential, 1, &rekeyed),
	     KESTRIKE_REFUSED);
	line("submit-entry", submit.ticket.entry, 7);
	line("lending-slot", lending.loan.slot, 7);
	line("written", written, 7);
	line("count", count, 7);
	line("ended", ended, 7);
	/*
	 * A record that passes every check ahead of its client's fetch boxes.
	 * Each of those checks reads the record alone, the mappings path by
	 * its form, so the start is refused at load with the boxes' number.
	 */
	config.nodes = nodes;
	config.nodes_count = 1;
	config.recovery_us = 1;
	config.teardown_us = 1;
	config.hugepage_dir = hugepages;
	config.hugepage_dir_len = (uint32_t)(sizeof(hugepages) - 1);
	config.descriptors = 1;
	config.batch = 1;
	config.pools = whole;
	config.pools_count = 3;
	config.peers = peers;
	config.peers_count = 1;
	config.clients = clients;
	config.clients_count = 1;
	config.slots = slots;
	config.slots_count = 1;
	config.mappings = mappings;
	config.mappings_len = (uint32_t)(sizeof(mappings) - 1);
	config.port = 7000;
	config.reserve = 2;
	config.principal = 0x0C11;
	line("start-few-fetch-boxes", (uint64_t)kestrike_start(&config, &result),
	     KESTRIKE_START_CONFIG_CLIENTS_FETCH_BOXES);
	line("few-result-slot", result.runtime.slot, 7);
	line("few-result-generation", result.runtime.generation, 7);
	/*
	 * The record that passes each check of its one client that the load
	 * makes ahead of the boxes together, its session policy's two values
	 * among them: a ceiling of the client's opening
	 * time, its 4 bootstrap resends and one more, each 2000000 microseconds
	 * apart, and a floor of its retry interval. Its client's boxes are one
	 * more than the receive buffers the reserve leaves, so the start is
	 * refused at load today with the boxes' number, ahead of the checks
	 * behind it. One of those is a client's own and would refuse this
	 * record: its `entries` of zero are fewer than the client's two request
	 * slots. Today the load answers the boxes' number all the same, since
	 * it holds the entries to a client's slots behind the boxes together.
	 * The record `b-configuration-refuses-invalid-sizes` puts the boxes
	 * behind each client's own checks, and the intake row
	 * `escape-the-fetch-boxes-together-are-judged-ahead-of-the-entries-against-a-client-s-request-slots`
	 * holds that difference open.
	 */
	config.clients = crowded;
	config.backoff_ceiling_us = 10000000;
	config.silence_floor_us = 2000000;
	line("start-many-fetch-boxes", (uint64_t)kestrike_start(&config, &result),
	     KESTRIKE_START_CONFIG_CLIENTS_FETCH_BOXES);
	line("many-result-slot", result.runtime.slot, 7);
	line("many-result-generation", result.runtime.generation, 7);
	return 0;
}
