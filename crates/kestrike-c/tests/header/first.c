/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A caller's first program, valid as C11 and as C++17: one configuration
 * record written out whole, the start, one get and the stop, with the
 * decision the header's table "When the process may end" asks behind the
 * start and behind the stop.
 *
 * The record passes every check a start makes ahead of a native step and
 * names a mappings' file that does not stand. So the start is refused
 * KESTRIKE_START_CONFIG_MAPPINGS ahead of any native step: the answer of
 * a host whose network device `kestrike-bind` has not bound. A start
 * answers KESTRIKE_START_STAGE_THREAD ahead of it where the operating
 * system refuses its polling thread, or refuses that thread the block of
 * its three write signals, or that thread cannot be held to a CPU below
 * the native environment's limit on a core's number.
 *
 * The program prints one line for the start: `start`, the number the start
 * returned and the number the header states for that refusal. A record
 * that names the mappings' file of a bound device goes on to the start's
 * native stages, each of which can still refuse with its
 * KESTRIKE_START_STAGE_* number. Behind each of those numbers the program
 * ends, as behind every other refusal that the start returns: the header's
 * table reads "may end" behind each. The table reads "stays alive" behind
 * a start that returned KESTRIKE_START_CONTAINED, behind a stop whose
 * report names the start's stages, which returned on a containment's
 * notice, and behind a start or a stop that returned KESTRIKE_PANICKED,
 * for a caught panic, and there the program keeps itself
 * alive, with no line written, as it does behind a stop that the library
 * refused, which stopped nothing. Behind KESTRIKE_OK it goes on through
 * the calls below.
 *
 * This program is built against this library, where a refusal of the
 * environment's stage no longer comes back at this end: the start returns
 * contained, and the program's arm for a contained start keeps the process
 * alive. The end is the one that the decision of 2027-01-02 names, "A
 * hosted start whose native initialization was entered and failed ends
 * contained, whatever its network function reads", and the header's notice
 * at KESTRIKE_START_STAGE_ENVIRONMENT states it. NOT KEPT for this end: on
 * an affected or unidentified library, handle an environment-stage refusal
 * that cannot exclude this end like a contained start, before printing,
 * panicking, handing it up to an exiting caller, or returning from `main`.
 * Keep the process alive until containment is confirmed from outside.
 */

#include <kestrike.h>

#include <inttypes.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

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

/*
 * Keeps the process alive behind an answer for which the header's table
 * reads "stays alive": the device may still reach memory that an exit
 * would hand back, until the host or the device is contained from outside.
 * It does not return. A signal whose handler returns ends one pause, so
 * the pause stands in a loop. The hold stands against the four signals
 * whose action `main` set to ignore. It does not stand against any other
 * signal whose action ends the process: that one ends the hold and the
 * process with it.
 */
static void stay_alive(void)
{
	for (;;)
		pause();
}

/*
 * One get through `handle`: a deadline as an instant on the runtime's
 * clock, the get, its completion and the completion's release. It prints
 * the get's outcome, or the call that did not answer, and returns whether
 * each call answered. A record is read only behind KESTRIKE_OK. With no
 * owner in reach the get ends KESTRIKE_OUTCOME_OWNER_UNAVAILABLE, which is
 * an answer and no failure.
 */
static int got(kestrike_handle_token handle)
{
	kestrike_submit_result submitted;
	kestrike_taken taken;
	uint64_t now = 0;
	int32_t answer;

	answer = kestrike_now_us(handle, &now);
	if (answer != KESTRIKE_OK) {
		printf("now %" PRId32 "\n", answer);
		return 0;
	}
	answer = kestrike_get(handle, object, now, now + 1000000, &submitted);
	if (answer != KESTRIKE_OK) {
		printf("get %" PRId32 "\n", answer);
		return 0;
	}
	/* A get the hosted client refused: its cause stands in the record. */
	if (submitted.ticket_present != KESTRIKE_PRESENT) {
		printf("get-cause %u\n", (unsigned)submitted.cause);
		return 0;
	}
	answer = kestrike_wait(handle, submitted.ticket, &taken);
	if (answer != KESTRIKE_OK) {
		printf("wait %" PRId32 "\n", answer);
		return 0;
	}
	if (taken.state != KESTRIKE_TAKEN_DONE) {
		printf("wait-state %" PRIu32 "\n", taken.state);
		return 0;
	}
	printf("get-outcome %u\n", (unsigned)taken.completion.outcome);
	/* A completion is released once, by its ticket. */
	answer = kestrike_completion_release(handle, submitted.ticket);
	if (answer != KESTRIKE_OK) {
		printf("release %" PRId32 "\n", answer);
		return 0;
	}
	return 1;
}

int main(void)
{
	kestrike_config config = KESTRIKE_CONFIG_INIT;
	kestrike_client client;
	kestrike_start_result result;
	kestrike_handle_token handle;
	kestrike_stop_report report;
	int32_t answer;
	int failed = 0;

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
	/*
	 * At least `fetch_window` as the library holds it, to 1 through 4096,
	 * which leaves this 64 as written, and for the clients together at
	 * most the receive buffers less `reserve`: the checks at load hold
	 * both.
	 * A get in flight holds one window of boxes, 32 toward an owner that
	 * advertises 32, so these 64 carry two gets at once. A program that
	 * keeps `slots` gets in flight states 32 boxes for each slot, as the
	 * guide states under "The configuration record".
	 */
	client.fetch_boxes = 64;
	client.upload_retry_us = 10000;
	client.upload_attempts = 5;
	client.bootstrap_retry_us = 10000;
	/* Above the engine's repeats of a CONFIRM. */
	client.bootstrap_attempts = 5;
	/* 1 through 64, and at most `reserve`. */
	client.batch = 8;

	/*
	 * Four of the five members the initializer's record is refused
	 * KESTRIKE_REFUSED for, the credential and three of the enumerations:
	 * the fifth, `key_function`, is written beside the slots below. The
	 * parking supervisor needs no channel, so the four members
	 * `controller_*` stay as the initializer wrote them.
	 */
	config.key = credential;
	config.page = KESTRIKE_PAGE_2M;
	config.no_iommu = KESTRIKE_NO_IOMMU_REFUSED;
	config.supervisor = KESTRIKE_SUPERVISOR_PARKING;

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
	config.key_function = KESTRIKE_KEY_FUNCTION_KEY_NUMBER;
	config.hugepage_dir = (const uint8_t *)hugepage_dir;
	config.hugepage_dir_len = (uint32_t)(sizeof hugepage_dir - 1);
	config.mappings = (const uint8_t *)mappings;
	config.mappings_len = (uint32_t)(sizeof mappings - 1);
	config.batch = 8;
	config.recovery_us = 30000000;
	config.teardown_us = 60000000;
	/*
	 * At least the whole of what the start charges, which the checks at
	 * load hold against it: the entries' buffers and their fixed bytes,
	 * and every stage's charge behind them.
	 */
	config.engine_bytes = 64 * 1024 * 1024;
	config.idle_sleep_us = 0;
	/* At least (`bootstrap_attempts` + 1) times `bootstrap_retry_us`. */
	config.backoff_ceiling_us = 1000000;
	/* At least the larger of `fetch_retry_us` and `upload_retry_us`. */
	config.silence_floor_us = 1000000;
	/*
	 * Below the receive buffers' count and at least the client's `batch`,
	 * which the checks at load hold; and at least the started port's
	 * receive ring plus that batch, which the start judges at its driver's
	 * stage.
	 */
	config.reserve = 600;
	config.descriptors = 256;
	config.principal = 7;
	config.key_epoch = 1;
	/* At least the client's `slots`. */
	config.entries = 64;
	config.metadata_cap = 1024;
	config.body_cap = 65536;
	config.port = 9000;

	/*
	 * The two signals a write can raise whose default action ends the
	 * process, set to ignore ahead of the start, as the header asks of a
	 * host: no line of this program on standard output and no line of the
	 * library on the error stream then ends the process with the runtime
	 * up. The table's decisions below stand as they read all the same.
	 */
	if (signal(SIGPIPE, SIG_IGN) == SIG_ERR ||
	    signal(SIGXFSZ, SIG_IGN) == SIG_ERR)
		return 1;
	/*
	 * The two signals a manager and a terminal send, set to ignore as
	 * well. This program ends by itself behind one get, so it takes
	 * neither, and its hold then stands against both. A service that runs
	 * until its manager's signal takes that signal in a handler or a
	 * waiting thread of its own and calls kestrike_stop in ordinary code,
	 * as the guide states. Any other signal whose action ends the process
	 * still ends it with the runtime up.
	 */
	if (signal(SIGTERM, SIG_IGN) == SIG_ERR ||
	    signal(SIGINT, SIG_IGN) == SIG_ERR)
		return 1;

	answer = kestrike_start(&config, &result);
	/*
	 * When kestrike_start returns KESTRIKE_START_CONTAINED, for a start
	 * the hosted client returned as contained, or KESTRIKE_PANICKED, for
	 * a caught panic, the process stays alive until external
	 * confirmation of host or device containment.
	 */
	if (answer == KESTRIKE_START_CONTAINED || answer == KESTRIKE_PANICKED)
		stay_alive();
	printf("start %" PRId32 " %d\n", answer, KESTRIKE_START_CONFIG_MAPPINGS);
	/*
	 * Every refusal that a first start returns lets the process end: one
	 * ahead of any native step, and a stage's number, which the start
	 * returns only where its call did not enter the environment's native
	 * initialization or the network function's bus mastering read off
	 * with no request of its own pending.
	 */
	/*
	 * NOT KEPT for this end: on an affected or unidentified library,
	 * handle an environment-stage refusal that cannot exclude this end
	 * like a contained start, before printing, panicking, handing it up
	 * to an exiting caller, or returning from `main`. Keep the process
	 * alive until containment is confirmed from outside. The header's
	 * notice at KESTRIKE_START_STAGE_ENVIRONMENT states this end.
	 */
	if (answer != KESTRIKE_OK)
		return 0;

	/* The handle ahead of the stop, and one get through it. */
	answer = kestrike_handle(result.runtime, &handle);
	if (answer != KESTRIKE_OK) {
		printf("handle %" PRId32 "\n", answer);
		failed = 1;
	} else if (!got(handle)) {
		failed = 1;
	}

	/*
	 * A program ends through the stop, in ordinary code, and reads the
	 * stop's answer ahead of its exit. A stop that did not return
	 * KESTRIKE_OK wrote no report: KESTRIKE_PANICKED, for a caught panic,
	 * may have left the polling thread ended
	 * with no release run, and a refused stop stopped
	 * nothing. A stop whose report names the start's stages returned on
	 * a containment's notice and read no release. The process stays
	 * alive behind each, with no line written
	 * ahead of the hold. Every other stop that returned KESTRIKE_OK left
	 * the network function stopped, whatever else its report holds, and
	 * the process may end.
	 */
	answer = kestrike_stop(result.runtime, &report);
	if (answer != KESTRIKE_OK || report.stages_present == KESTRIKE_PRESENT)
		stay_alive();
	printf("stop-outcome-present %" PRIu32 "\n", report.outcome_present);
	return failed;
}
