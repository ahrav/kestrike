/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A caller's first program, valid as C11 and as C++17: one configuration
 * record written out whole, the start, one get and the stop.
 *
 * The record passes every check a start makes ahead of a native step and
 * names a mappings' file that does not stand. So the start is refused
 * KESTRIKE_START_CONFIG_MAPPINGS on every host, ahead of any native step:
 * the answer of a host whose network device `kestrike-bind` has not bound.
 * A host whose polling thread is allowed no CPU below the native
 * environment's limit on a core's number answers
 * KESTRIKE_START_STAGE_THREAD ahead of that.
 *
 * The program prints one line for the start: `start`, the number the start
 * returned and the number the header states for that refusal. A caller
 * whose record names the mappings' file of a bound device reads KESTRIKE_OK
 * there, and the program then goes on through the calls below.
 */

#include "kestrike.h"

#include <inttypes.h>
#include <stdio.h>
#include <string.h>

/*
 * The arena: one buffer a put's fragments leave from, the receive buffers
 * and the header buffers. Nine pages of 2 MiB back the three pools.
 */
static const kestrike_pool pools[3] = {
	{ KESTRIKE_POOL_READ_RESPONSE, 1, 16384 },
	{ KESTRIKE_POOL_PACKET_RECEIVE, 1024, 16384 },
	{ KESTRIKE_POOL_PACKET_HEADER, 508, 4096 },
};
static const uint32_t nodes[1] = { 0 };
/* The one owner: 10.0.2.7, base port 9000. */
static const kestrike_peer peers[1] = { { { 10, 0, 2, 7 }, 9000 } };
/* The one slot: shard 1, served by the one client, the first of `clients`. */
static const uint32_t endpoints[1] = { 0 };
static const kestrike_slot slots[1] = { { endpoints, 1, 1 } };
/* A path is its bytes with no terminator: the length leaves the NUL out. */
static const char hugepage_dir[] = "/dev/hugepages";
static const char mappings[] = "/nonexistent/kestrike/mappings";
static const uint8_t credential[KESTRIKE_KEY_LEN] = { 0x5a };
static const uint8_t object[KESTRIKE_OBJECT_KEY_LEN] = { 0x11 };

int main(void)
{
	kestrike_config config = KESTRIKE_CONFIG_INIT;
	kestrike_client client;
	kestrike_start_result result;
	kestrike_handle_token handle;
	kestrike_submit_result submitted;
	kestrike_taken taken;
	kestrike_stop_report report;
	uint64_t now = 0;
	int32_t answer;

	/* One client for the one peer, under the runtime's principal. */
	memset(&client, 0, sizeof client);
	client.endpoint = 1;
	client.principal = 7;
	client.slots = 64;
	client.window = 64;
	/* The fetch ladder a product ships. */
	client.fetch_retry_us = KESTRIKE_FETCH_RETRY_US_DEFAULT;
	client.fetch_attempts = KESTRIKE_FETCH_ATTEMPTS_DEFAULT;
	client.fetch_window = 64;
	/* At least `fetch_window`, at most the receive buffers less `reserve`. */
	client.fetch_boxes = 256;
	client.upload_retry_us = 10000;
	client.upload_attempts = 5;
	client.bootstrap_retry_us = 10000;
	/* Above the engine's repeats of a CONFIRM. */
	client.bootstrap_attempts = 5;
	/* 1 through 64, and at most `reserve`. */
	client.batch = 8;

	/*
	 * The three members the initializer's record is refused
	 * KESTRIKE_REFUSED for: the credential and the two enumerations.
	 */
	config.key = credential;
	config.page = KESTRIKE_PAGE_2M;
	config.no_iommu = KESTRIKE_NO_IOMMU_REFUSED;

	config.pools = pools;
	config.pools_count = 3;
	config.nodes = nodes;
	config.nodes_count = 1;
	config.peers = peers;
	config.peers_count = 1;
	config.clients = &client;
	config.clients_count = 1;
	config.slots = slots;
	config.slots_count = 1;
	config.hugepage_dir = (const uint8_t *)hugepage_dir;
	config.hugepage_dir_len = (uint32_t)(sizeof hugepage_dir - 1);
	config.mappings = (const uint8_t *)mappings;
	config.mappings_len = (uint32_t)(sizeof mappings - 1);
	config.batch = 8;
	config.recovery_us = 30000000;
	config.teardown_us = 60000000;
	/* At least the entries' buffers and their fixed bytes. */
	config.engine_bytes = 64 * 1024 * 1024;
	config.idle_sleep_us = 0;
	/* At least (`bootstrap_attempts` + 1) times `bootstrap_retry_us`. */
	config.backoff_ceiling_us = 1000000;
	/* At least the larger of `fetch_retry_us` and `upload_retry_us`. */
	config.silence_floor_us = 1000000;
	/* Below the receive buffers' count, at least the client's `batch`. */
	config.reserve = 600;
	config.descriptors = 256;
	config.principal = 7;
	config.key_epoch = 1;
	/* At least the client's `slots`. */
	config.entries = 64;
	config.metadata_cap = 1024;
	config.body_cap = 65536;
	config.port = 9000;

	answer = kestrike_start(&config, &result);
	printf("start %" PRId32 " %d\n", answer, KESTRIKE_START_CONFIG_MAPPINGS);
	if (answer != KESTRIKE_OK)
		return 0;

	/*
	 * The handle ahead of the stop, a deadline as an instant on the
	 * runtime's clock, one get, its completion and the completion's
	 * release. With no owner in reach the get ends
	 * KESTRIKE_OUTCOME_OWNER_UNAVAILABLE.
	 */
	if (kestrike_handle(result.runtime, &handle) == KESTRIKE_OK &&
	    kestrike_now_us(handle, &now) == KESTRIKE_OK &&
	    kestrike_get(handle, object, now, now + 1000000, &submitted) ==
		    KESTRIKE_OK &&
	    submitted.ticket_present == KESTRIKE_PRESENT &&
	    kestrike_wait(handle, submitted.ticket, &taken) == KESTRIKE_OK &&
	    taken.state == KESTRIKE_TAKEN_DONE) {
		printf("get-outcome %u\n", (unsigned)taken.completion.outcome);
		kestrike_completion_release(handle, submitted.ticket);
	}

	/* A program ends through the stop, in ordinary code. */
	if (kestrike_stop(result.runtime, &report) == KESTRIKE_OK)
		printf("stop-outcome-present %" PRIu32 "\n",
		       report.outcome_present);
	return 0;
}
