/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A stand-in for the library, for the cases that run a `serve` to its end:
 * the thirteen calls the service makes, with no runtime behind them, and
 * `poll`, which the service calls for room on standard output ahead of a
 * line's write. A case builds it under the library's file name and links the
 * service against it. The ready line's case reads what a `serve` does behind
 * a `READY` line that went out inside its bound and behind one that went out
 * past it, the signals' case reads which signals a `serve` that is up
 * ignores, the two peers' case reads what a start was given, and the peers'
 * fact's case reads what `status` answers for the rows a script gives.
 *
 * The stand-in sets the actions of SIGPIPE, of SIGXFSZ and of SIGTTOU to the
 * default when it is loaded, ahead of the service's `main`, so a case reads
 * what the service set and nothing that the process was started with.
 *
 * The start, the handle and the stop answer as a runtime does that came up
 * and stopped with nothing held. The nine calls of a request refuse: the
 * cases ask `status` and, in one run, a `miss`, which fails by them. Under
 * the script `told`, the
 * word of KESTRIKE_SCRIPT_START, the start first writes what it was given on
 * the error stream, one line: `scripted: start`, then `peers=` with each peer
 * as `<address>:<port>`, `clients=` with each client record as its members
 * in the header's order, a colon apart, and `slots=` with each slot as its
 * shard and then its endpoints, a colon apart; the entries of a list stand a
 * comma apart. Under the script `contained`, the word of
 * KESTRIKE_SCRIPT_STOP, the stop answers as one that contained its runtime: a
 * release held at the header pool beside the contained outcome. Under the
 * script `noticed` it answers as one that returned on a containment's
 * notice: the contained outcome, no release stage, and one stage of the
 * start named. The stand-in
 * tells a hold itself: its `pause`, the call a service stays in, writes one
 * word on the error stream and then stays.
 *
 * The rows' call answers by the header's rule for the count its script
 * gives, with the rows of ROWS: with no script, a count of zero, as a runtime
 * whose polling thread has finished no turn. The script, the word of
 * KESTRIKE_SCRIPT_PEERS, holds the answers of the process's calls in their
 * order, a comma apart, each a count or `refused`, and a call behind the
 * last answer takes the last one again.
 *
 * `poll` returns the C library's answer. Under a script, the word of
 * KESTRIKE_SCRIPT_READY, it first holds back its first answer that standard
 * output has room, which is the answer for the service's `READY` line:
 *
 * - `inside` holds the answer back INSIDE_MS and fills nothing, so the line
 *   goes out a tenth of a second behind its start: inside the service's
 *   bound, and past a bound read in a smaller unit.
 * - `late` holds the answer back half of the call's timeout, the service's
 *   bound, and then fills the pipe there as a second writer does, through an
 *   open of its own that does not block, with line feeds up to the pipe's
 *   capacity. The write of the line then waits for the pipe's reader, which
 *   the case holds back for the bound's other half and a little more. So the
 *   wait and the write pass the bound only together, and neither alone.
 *
 * Where the pipe could not be filled the stand-in ends the process with
 * SCRIPTED_UNFILLED, so the case reads no line as late that nothing held.
 */

#define _GNU_SOURCE
#include <kestrike.h>

#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define SCRIPTED_UNFILLED 79
/* The status of a process whose word of the hold the error stream refused. */
#define SCRIPTED_UNTOLD 78
/* The word the stand-in writes on the error stream where the service stays. */
#define SCRIPTED_HELD "scripted: held"
/* How long the script `inside` holds its answer back, in milliseconds. */
#define INSIDE_MS 100

/*
 * The three actions at the default from the load of this library on. A
 * process begins with the actions it was started with, and an ignore among
 * them would answer a case's read for a service that set none.
 */
__attribute__((constructor)) static void defaulted(void)
{
	signal(SIGPIPE, SIG_DFL);
	signal(SIGXFSZ, SIG_DFL);
	signal(SIGTTOU, SIG_DFL);
}

/*
 * Writes what a start was given on the error stream, as the head of this file
 * states the line.
 */
static void told(const kestrike_config *config)
{
	uint32_t at, listed;

	dprintf(STDERR_FILENO, "scripted: start peers=");
	for (at = 0; at < config->peers_count; at++) {
		const kestrike_peer *peer = &config->peers[at];

		dprintf(STDERR_FILENO, "%s%u.%u.%u.%u:%u", at > 0 ? "," : "", peer->address[0],
			peer->address[1], peer->address[2], peer->address[3], peer->port);
	}
	dprintf(STDERR_FILENO, " clients=");
	for (at = 0; at < config->clients_count; at++) {
		const kestrike_client *client = &config->clients[at];

		dprintf(STDERR_FILENO,
			"%s%" PRIu64 ":%" PRIu64 ":%" PRIu64 ":%" PRIu32 ":%" PRIu32 ":%" PRIu32
			":%" PRIu32 ":%" PRIu32 ":%" PRIu32 ":%" PRIu32 ":%" PRIu32 ":%" PRIu32
			":%" PRIu32,
			at > 0 ? "," : "", client->fetch_retry_us, client->upload_retry_us,
			client->bootstrap_retry_us, client->endpoint, client->principal, client->slots,
			client->window, client->fetch_attempts, client->fetch_window,
			client->fetch_boxes, client->upload_attempts, client->bootstrap_attempts,
			client->batch);
	}
	dprintf(STDERR_FILENO, " slots=");
	for (at = 0; at < config->slots_count; at++) {
		const kestrike_slot *slot = &config->slots[at];

		dprintf(STDERR_FILENO, "%s%" PRIu32, at > 0 ? "," : "", slot->shard);
		for (listed = 0; listed < slot->endpoints_count; listed++)
			dprintf(STDERR_FILENO, ":%" PRIu32, slot->endpoints[listed]);
	}
	dprintf(STDERR_FILENO, "\n");
}

int32_t kestrike_start(const kestrike_config *config,
		       kestrike_start_result *result)
{
	const char *script = getenv("KESTRIKE_SCRIPT_START");

	if (script != NULL && strcmp(script, "told") == 0)
		told(config);
	memset(result, 0, sizeof *result);
	result->runtime.generation = 1;
	result->held_present = KESTRIKE_ABSENT;
	return KESTRIKE_OK;
}

int32_t kestrike_handle(kestrike_runtime_token runtime,
			kestrike_handle_token *handle)
{
	handle->slot = runtime.slot;
	handle->generation = runtime.generation;
	return KESTRIKE_OK;
}

int32_t kestrike_stop(kestrike_runtime_token runtime,
		      kestrike_stop_report *report)
{
	const char *script = getenv("KESTRIKE_SCRIPT_STOP");

	(void)runtime;
	memset(report, 0, sizeof *report);
	report->held_present = KESTRIKE_ABSENT;
	report->stages_present = KESTRIKE_ABSENT;
	report->outcome_present = KESTRIKE_PRESENT;
	report->outcome = KESTRIKE_OUTCOME_STOPPED;
	if (script != NULL && strcmp(script, "contained") == 0) {
		report->held_present = KESTRIKE_PRESENT;
		report->held = KESTRIKE_RELEASE_HEADER_POOL;
		report->outcome = KESTRIKE_OUTCOME_CONTAINED;
	}
	if (script != NULL && strcmp(script, "noticed") == 0) {
		report->stages_present = KESTRIKE_PRESENT;
		report->stages_count = 1;
		report->stages[0] = KESTRIKE_START_STAGE_ARENA;
		report->outcome = KESTRIKE_OUTCOME_CONTAINED;
	}
	return KESTRIKE_OK;
}

int32_t kestrike_now_us(kestrike_handle_token handle, uint64_t *now_us)
{
	(void)handle;
	(void)now_us;
	return KESTRIKE_REFUSED;
}

/*
 * The rows a script's count gives. Each member of a row holds another number
 * than every other, so an answer that exchanges two members or two rows
 * differs. The first row's members of 16 bytes open with a zero byte. The
 * second row's numbers are the largest of 64 bits, the first past 32 bits and
 * the eight largest of 32 bits, and its bytes stand above 127.
 */
static const kestrike_peer_row ROWS[2] = {
	{
		.activations = 11,
		.tenure_generation = 12,
		.slot = 13,
		.admitted = 14,
		.fault_present = 15,
		.fault = 16,
		.state = 17,
		.active_present = 18,
		.shard = 19,
		.tenure_epoch = 20,
		.owner_nonce = { 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a,
				 0x0b, 0x0c, 0x0d, 0x0e, 0x0f },
		.tenure_host = { 0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0,
				 0xb0, 0xc0, 0xd0, 0xe0, 0xf0 },
	},
	{
		.activations = UINT64_MAX,
		.tenure_generation = UINT64_C(4294967296),
		.slot = UINT32_MAX,
		.admitted = UINT32_MAX - 1,
		.fault_present = UINT32_MAX - 2,
		.fault = UINT32_MAX - 3,
		.state = UINT32_MAX - 4,
		.active_present = UINT32_MAX - 5,
		.shard = UINT32_MAX - 6,
		.tenure_epoch = UINT32_MAX - 7,
		.owner_nonce = { 0xff, 0xfe, 0xfd, 0xfc, 0xfb, 0xfa, 0xf9, 0xf8, 0xf7, 0xf6, 0xf5,
				 0xf4, 0xf3, 0xf2, 0xf1, 0xf0 },
		.tenure_host = { 0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a,
				 0x8b, 0x8c, 0x8d, 0x8e, 0x8f },
	},
};

/*
 * The rows' call, by the header's rule for the count that this call's answer
 * of the script gives: the count, and the count's rows of ROWS where
 * `capacity` holds that many. A count above ROWS has no row to write.
 */
int32_t kestrike_counters_peers(kestrike_handle_token handle, uint32_t size,
				kestrike_peer_row *rows, uint32_t capacity,
				uint32_t *count)
{
	static unsigned calls;
	const char *answer = getenv("KESTRIKE_SCRIPT_PEERS"), *next;
	uint32_t held = 0, at;

	(void)handle;
	for (at = 0; answer != NULL && at < calls && (next = strchr(answer, ',')) != NULL; at++)
		answer = next + 1;
	calls++;
	if (size != sizeof *rows || (answer != NULL && strncmp(answer, "refused", 7) == 0))
		return KESTRIKE_REFUSED;
	if (answer != NULL)
		held = (uint32_t)strtoul(answer, NULL, 10);
	*count = held;
	for (at = 0; held <= 2 && capacity >= held && at < held; at++)
		rows[at] = ROWS[at];
	return KESTRIKE_OK;
}

int32_t kestrike_get(kestrike_handle_token handle, const uint8_t *key,
		     uint64_t intended_us, uint64_t deadline_us,
		     kestrike_submit_result *result)
{
	(void)handle;
	(void)key;
	(void)intended_us;
	(void)deadline_us;
	(void)result;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_lend(kestrike_handle_token handle,
		      kestrike_lend_result *result)
{
	(void)handle;
	(void)result;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_lent_write(kestrike_handle_token handle,
			    kestrike_loan_token loan, const uint8_t *bytes,
			    uint32_t len, uint64_t *written)
{
	(void)handle;
	(void)loan;
	(void)bytes;
	(void)len;
	(void)written;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_lent_put(kestrike_handle_token handle,
			  kestrike_loan_token loan, const kestrike_put *put,
			  kestrike_submit_result *result)
{
	(void)handle;
	(void)loan;
	(void)put;
	(void)result;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_lent_release(kestrike_handle_token handle,
			      kestrike_loan_token loan)
{
	(void)handle;
	(void)loan;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_wait(kestrike_handle_token handle, kestrike_ticket ticket,
		      kestrike_taken *taken)
{
	(void)handle;
	(void)ticket;
	(void)taken;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_cancel(kestrike_handle_token handle, kestrike_ticket ticket,
			uint32_t *ended)
{
	(void)handle;
	(void)ticket;
	(void)ended;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_completion_release(kestrike_handle_token handle,
				    kestrike_ticket ticket)
{
	(void)handle;
	(void)ticket;
	return KESTRIKE_REFUSED;
}

/*
 * Fills the pipe at standard output through an open of this function's own,
 * which does not block and so leaves the service's stream as it stood: line
 * feeds up to the pipe's capacity. A full pipe turns back one byte more; one
 * that takes it has room for a line, and so has a stream that cannot be
 * opened so or is no pipe, and each ends the process.
 */
static void filled(void)
{
	char feeds[4096];
	int second = open("/proc/self/fd/1", O_WRONLY | O_NONBLOCK | O_CLOEXEC);
	long room = second < 0 ? -1 : (long)fcntl(second, F_GETPIPE_SZ);
	ssize_t took = 1;

	memset(feeds, '\n', sizeof feeds);
	while (room > 0 && took > 0) {
		took = write(second, feeds,
			     (size_t)room < sizeof feeds ? (size_t)room : sizeof feeds);
		room -= took > 0 ? took : 0;
	}
	if (room < 0 || write(second, feeds, 1) >= 0 || errno != EAGAIN)
		_exit(SCRIPTED_UNFILLED);
	close(second);
}

/*
 * Returns once `ms` milliseconds have passed on the monotonic clock, whatever
 * signal arrives meanwhile: the wait is a lower bound.
 */
static void waited(long ms)
{
	struct timespec until;

	clock_gettime(CLOCK_MONOTONIC, &until);
	until.tv_sec += ms / 1000;
	until.tv_nsec += ms % 1000 * 1000000L;
	if (until.tv_nsec >= 1000000000L) {
		until.tv_sec += 1;
		until.tv_nsec -= 1000000000L;
	}
	while (clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &until, NULL) == EINTR)
		;
}

/*
 * The C library's `poll`, through its `ppoll`. Under a script, the first
 * answer that standard output, asked alone, has room is held back as the
 * script says: `inside` for INSIDE_MS, and `late` for half of the call's
 * timeout and then for the fill, so the line the service writes behind that
 * answer finds no room.
 */
int poll(struct pollfd *fds, nfds_t nfds, int timeout)
{
	static int held;
	struct timespec wait = { timeout / 1000, timeout % 1000 * 1000000L };
	const char *script = getenv("KESTRIKE_SCRIPT_READY");
	int ready = ppoll(fds, nfds, timeout < 0 ? NULL : &wait, NULL);

	if (ready > 0 && !held && script != NULL && nfds == 1 && fds[0].fd == STDOUT_FILENO &&
	    (fds[0].revents & POLLOUT) != 0) {
		held = 1;
		if (strcmp(script, "inside") == 0)
			waited(INSIDE_MS);
		if (strcmp(script, "late") == 0) {
			waited(timeout / 2);
			filled();
		}
	}
	return ready;
}

/*
 * The call in which a service that keeps itself alive stays, which tells the
 * hold itself: the first call writes SCRIPTED_HELD and a line feed on the
 * error stream, by one write that passes no buffer of the C library, and each
 * call then stays as the C library's `pause` does, until a signal's handler
 * returns. So a case reads the word from a process that stays, and from no
 * process that wrote a line of its own and ended. A word the stream refuses
 * ends the process with SCRIPTED_UNTOLD.
 */
int pause(void)
{
	static const char word[] = SCRIPTED_HELD "\n";
	static int told;
	sigset_t none;

	if (!told) {
		told = 1;
		if (write(STDERR_FILENO, word, sizeof word - 1) < 0)
			_exit(SCRIPTED_UNTOLD);
	}
	sigemptyset(&none);
	return sigsuspend(&none);
}
