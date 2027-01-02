/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A stand-in for the library, for the cases that run a `serve` to its end:
 * the thirteen calls the service makes, with no runtime behind them, and
 * `poll`, which the service calls for room on standard output ahead of a
 * line's write, and `nanosleep`, its wait ahead of a request it submits
 * again, and `unlinkat`, its call for each removal, and `fstatat`, its call
 * for a look at an entry, and `flock`, its call for a lock. A case builds it under
 * the library's file name and links the
 * service against it. The ready line's case reads what a `serve` does behind
 * a `READY` line that went out inside its bound and behind one that went out
 * past it, the signals' case reads which signals a `serve` that is up
 * ignores, the two peers' case reads what a start was given, the lock's case
 * reads what an ask for the hosted program's lock meets at the look for an
 * earlier start's `end` record, at each removal of a
 * `serve` and at its start, the peers'
 * fact's case reads what `status` answers for the rows a script gives, and
 * the owner change's cases read what the request steps answer over a
 * scripted owner.
 *
 * The stand-in sets the actions of SIGPIPE, of SIGXFSZ and of SIGTTOU to the
 * default when it is loaded, ahead of the service's `main`, so a case reads
 * what the service set and nothing that the process was started with.
 *
 * The start, the handle and the stop answer as a runtime does that came up
 * and stopped with nothing held. With no owner's script the nine calls of a
 * request refuse: the cases then ask `status` and, in one run, a `miss`,
 * which fails by them. Under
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
 * Under the script `told`, the word of KESTRIKE_SCRIPT_LOCK, the stand-in
 * asks for the hosted program's lock itself, the lock of the entry
 * `bind.lock`, and says what the ask met. Its `unlinkat` asks in the
 * removal's directory ahead of the removal, through an open of its own and
 * without a wait, and writes one line on the error stream: `scripted:
 * removal <name> lock=<met>`, where `<met>` reads `held` for a lock that
 * another open holds, `free` for one the ask took, which it gives back,
 * `absent` for an entry that does not stand, and `failed` for an open or an
 * ask that failed otherwise. Its `fstatat` asks the same way ahead of a look
 * at the entry `end` and writes `scripted: look end lock=<met>`. The start
 * writes `scripted: start lock=<met>` for the directory of the last removal.
 * Each of the three lines ends with ` taken=<count>`, the service's takings
 * of that lock so far: the stand-in's own `flock` counts each call that took
 * a lock on a descriptor whose entry the kernel names `bind.lock`. A
 * service that holds the lock from ahead of its look at `end` reads `held`
 * there and at each removal, and one that gave it back ahead of its start
 * reads `free` there. A service that gave the lock back between two of
 * those lines and took it again reads a count above one.
 *
 * The rows' call answers by the header's rule for the count its script
 * gives, with the rows of ROWS: with no script, a count of zero, as a runtime
 * whose polling thread has finished no turn. The script, the word of
 * KESTRIKE_SCRIPT_PEERS, holds the answers of the process's calls in their
 * order, a comma apart, each a count or `refused`, and a call behind the
 * last answer takes the last one again.
 *
 * THE SCRIPTED OWNER. Where KESTRIKE_SCRIPT_OWNER names a file, the acts'
 * file, the calls of a request answer as a runtime does whose slot an owner
 * serves, and the rows' call gives that owner's rows, one for each peer of
 * the start's record. The owner keeps each object a put published, its key
 * and its bytes, and a get returns the bytes of its key or ends missing. Its
 * clock stands at a number of microseconds and moves at two places alone: by
 * OWNER_STEP_US at each put and each get that is submitted, between the
 * request's first attempt and its end, and by as much again at a put whose
 * ending is `slow`; and by the time asked at each `nanosleep` of the
 * service, and by the act `late`'s time more at the one wait that act
 * names, which so takes none of the host's time. So a
 * case works each time of a reply from the count of the requests and of the
 * waits. The owner holds one request at a time: a case runs the service's
 * threaded step with one thread. The first peer's client holds the first
 * session: one activation, boot 1 of the owner boot nonce, tenure 1.8.
 * A case writes the words of one act or more into the acts' file between two
 * request lines; the stand-in reads the file where the next step first reads
 * the clock, removes it and takes the acts, and a word that is none ends the
 * process:
 *
 * - `restart`: the owner at the serving endpoint was started again and kept
 *   its objects. Its row holds a new session, one activation more, the next
 *   boot of its nonce and the next epoch of its tenure, and the next request
 *   meets the owner that is gone: a put ends unknown and a get failed.
 * - `takeover`: the other endpoint of a start of two peers took the shard
 *   over and holds no object. Its row holds a session at the next generation
 *   of the tenure, epoch 1, the former owner's row holds none, and the next
 *   request meets the owner that is gone, as behind a restart.
 * - `reopened`: the serving endpoint's session is activated anew under its
 *   boot nonce at the next epoch of its tenure, and the owner serves on.
 * - `spent`: the serving endpoint's row holds no session from here on, as
 *   one whose send sequence was spent, and the owner serves on.
 * - `cold`: the owner at the serving endpoint keeps none of the objects it
 *   held, as one that was started again over an empty store, and keeps
 *   what is put from here on. Its row stands as it stood: the act `moved`
 *   beside it activates a session at the endpoint behind the next put that
 *   publishes.
 * - `moved`: a session is activated at the serving endpoint between the
 *   submit of the next put that publishes and its completion's read. The
 *   owner keeps the object and ends the put published ahead of that
 *   session, so the act shows a service two reads of the row that differ
 *   around a put and not which of the two sessions' owners published it.
 *   Named twice in one file, it holds for the next two such puts.
 * - `same`: each put that is submitted from here on, until the next acts'
 *   file is taken, holds what the first of them held: the key, the version,
 *   which is 1, the two lengths and the loan's bytes. A put that differs
 *   ends the process behind a word on the error stream.
 * - `late:<microseconds>`: the next wait the service asks ends that much
 *   later than it asked, as a sleep that ran late, and the owner lends
 *   nothing behind that wait until the next acts' file is taken: a lend
 *   there ends the process behind a word on the error stream.
 * - `puts:<endings>`: the endings of the puts from here on, a comma apart,
 *   one for each put that is submitted and the last one for every put behind
 *   the list: `failed`, `unstated`, for a put that ends failed and states no
 *   status, `unknown`, `unavailable`, `stopped`, `contained`,
 *   `refused`, for a submit that gives no ticket, `published`, which is
 *   the owner's own answer, or `slow`, for a put the owner publishes in
 *   two steps of its clock.
 * - `gets:<endings>`: the endings of the gets from here on, in the same
 *   form: `missing`, `unavailable`, or `read`, which is the owner's own
 *   answer.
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
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#define SCRIPTED_UNFILLED 79
/* The status of a process whose word of the hold the error stream refused. */
#define SCRIPTED_UNTOLD 78
/* The word the stand-in writes on the error stream where the service stays. */
#define SCRIPTED_HELD "scripted: held"
/* How long the script `inside` holds its answer back, in milliseconds. */
#define INSIDE_MS 100
/* How far a submitted request moves the scripted owner's clock on. */
#define OWNER_STEP_US 1000
/* The owner's status of the first put that the act `puts` ends failed; each later one states one more. */
#define OWNER_REFUSAL 25
/* The objects the scripted owner keeps, at the most. */
#define OWNER_OBJECTS 16
/* The most bytes of one object: the service's metadata and its body cap. */
#define OWNER_ROOM (48 + (1 << 18))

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

/*
 * THE SCRIPTED OWNER's state. It holds one request at a time, from its
 * submit to its release, and a request that is submitted while another
 * stands ends the process. `acts` is the acts' file, null with no script;
 * `row` holds the rows of the start's `peers` peers and `serving` the
 * endpoint that serves; `gone` marks an act the next request meets, `moving`
 * counts the acts `moved` that no put has met, and `puts` and `gets` hold
 * the lists of the acts of those names, of which `putting` and `getting` are
 * the next request's endings; `same` marks the act of that name, 1 until a
 * put is submitted behind it and 2 from there on, and `first` holds what
 * that put held; `late_us` is the time of the act `late` until a wait takes
 * it, and `woke_late` marks that wait's end;
 * `refusals` counts the puts that ended failed with a status; `lent` holds
 * the bytes of the loan under way; and `standing` marks the request that
 * stands, whose completion is `completion`.
 */
static struct {
	const char *acts, *putting, *getting;
	char puts[64], gets[64];
	uint32_t peers, serving, lent_len;
	int gone, moving, standing, same, woke_late;
	uint16_t refusals;
	uint64_t now_us, late_us;
	kestrike_peer_row row[2];
	struct {
		uint8_t key[KESTRIKE_OBJECT_KEY_LEN];
		uint32_t metadata, body;
		uint8_t bytes[OWNER_ROOM];
	} object[OWNER_OBJECTS];
	unsigned objects;
	uint8_t lent[OWNER_ROOM];
	struct {
		uint8_t key[KESTRIKE_OBJECT_KEY_LEN];
		uint64_t version;
		uint32_t metadata, body, lent_len;
		uint8_t lent[OWNER_ROOM];
	} first;
	kestrike_completion completion;
} owner;

/* Ends the process behind `word` on the error stream: a service did what the acts rule out. */
static void owner_ended(const char *word)
{
	dprintf(STDERR_FILENO, "scripted: %s\n", word);
	abort();
}

/*
 * Activates a session at endpoint `at`: one activation more, an owner boot
 * nonce whose last two bytes are the endpoint and `boot` behind a zero byte,
 * a byte below 16 and two above 127, and the tenure `generation`.`epoch`.
 */
static void owner_session(uint32_t at, uint8_t boot, uint64_t generation, uint32_t epoch)
{
	kestrike_peer_row *row = &owner.row[at];

	row->activations++;
	row->admitted = KESTRIKE_PEER_ADMITTED;
	row->state = KESTRIKE_SESSION_ACTIVE;
	row->active_present = KESTRIKE_PRESENT;
	row->shard = 1;
	row->tenure_generation = generation;
	row->tenure_epoch = epoch;
	memset(row->owner_nonce, 0, sizeof row->owner_nonce);
	row->owner_nonce[1] = 0x01;
	row->owner_nonce[2] = 0x80;
	row->owner_nonce[3] = 0xff;
	row->owner_nonce[14] = (uint8_t)at;
	row->owner_nonce[15] = boot;
	memset(row->tenure_host, 0, sizeof row->tenure_host);
	row->tenure_host[15] = (uint8_t)(at + 1);
}

/*
 * Leaves endpoint `at` with no active session, whose members read zero as
 * the header says of an absent one, under the session state `state`.
 */
static void owner_unsessioned(uint32_t at, uint32_t state)
{
	kestrike_peer_row *row = &owner.row[at];

	row->state = state;
	row->active_present = KESTRIKE_ABSENT;
	row->shard = 0;
	row->tenure_generation = 0;
	row->tenure_epoch = 0;
	memset(row->owner_nonce, 0, sizeof row->owner_nonce);
	memset(row->tenure_host, 0, sizeof row->tenure_host);
}

/* The owner as a start of `peers` peers finds it, under the acts' file `acts`. */
static void owner_started(const char *acts, uint32_t peers)
{
	uint32_t at;

	owner.acts = acts;
	owner.peers = peers < 2 ? peers : 2;
	owner.now_us = 1000000;
	for (at = 0; at < 2; at++) {
		owner.row[at].admitted = KESTRIKE_PEER_UNADMITTED;
		owner.row[at].fault_present = KESTRIKE_ABSENT;
		owner_unsessioned(at, KESTRIKE_SESSION_IDLE);
	}
	owner_session(0, 1, 1, 8);
}

/*
 * Takes each act the acts' file names, where the file stands, in the file's
 * order, and removes the file, as the head of this file states the acts. A
 * word that names no act ends the process.
 */
static void owner_acted(void)
{
	FILE *file = fopen(owner.acts, "r");
	char word[sizeof owner.puts];

	if (file == NULL)
		return;
	owner.same = 0;
	owner.woke_late = 0;
	while (fscanf(file, "%63s", word) == 1) {
		kestrike_peer_row *row = &owner.row[owner.serving];
		uint8_t boot = row->owner_nonce[15];

		if (strcmp(word, "restart") == 0) {
			owner_session(owner.serving, (uint8_t)(boot + 1), row->tenure_generation,
				      row->tenure_epoch + 1);
			owner.gone = 1;
		} else if (strcmp(word, "takeover") == 0) {
			uint64_t generation = row->tenure_generation + 1;

			owner_unsessioned(owner.serving, KESTRIKE_SESSION_FAILED);
			owner.serving = 1 - owner.serving;
			owner_session(owner.serving, 1, generation, 1);
			owner.objects = 0;
			owner.gone = 1;
		} else if (strcmp(word, "reopened") == 0) {
			owner_session(owner.serving, boot, row->tenure_generation,
				      row->tenure_epoch + 1);
		} else if (strcmp(word, "spent") == 0) {
			owner_unsessioned(owner.serving, KESTRIKE_SESSION_ACTIVE);
		} else if (strcmp(word, "cold") == 0) {
			owner.objects = 0;
		} else if (strcmp(word, "moved") == 0) {
			owner.moving++;
		} else if (strcmp(word, "same") == 0) {
			owner.same = 1;
		} else if (strncmp(word, "late:", 5) == 0) {
			owner.late_us = strtoull(word + 5, NULL, 10);
		} else if (strncmp(word, "puts:", 5) == 0) {
			owner.putting = strcpy(owner.puts, word + 5);
		} else if (strncmp(word, "gets:", 5) == 0) {
			owner.getting = strcpy(owner.gets, word + 5);
		} else {
			abort();
		}
	}
	fclose(file);
	unlink(owner.acts);
}

/*
 * Three endings of the act `puts` that are no outcome: a put whose submit is
 * refused, a put that ends failed with no status of the owner, and a put
 * the owner publishes in two steps of its clock.
 */
#define OWNER_SUBMIT_REFUSED 255
#define OWNER_FAILED_UNSTATED 254
#define OWNER_PUBLISHED_SLOW 253

/*
 * The ending an act's list gives the request under way, where `next` is the
 * list's next word: that word, and the last one again behind the list's end.
 * It is an outcome of the header, one of the three endings above, or 0 for the
 * owner's own answer, which is also the ending where no such act was taken.
 * A word that names no ending ends the process.
 */
static uint8_t owner_ending(const char **next)
{
	static const struct {
		const char *name;
		uint8_t ending;
	} ENDING[11] = {
		{ "published", 0 },
		{ "slow", OWNER_PUBLISHED_SLOW },
		{ "read", 0 },
		{ "failed", KESTRIKE_OUTCOME_FAILED },
		{ "unstated", OWNER_FAILED_UNSTATED },
		{ "unknown", KESTRIKE_OUTCOME_UNKNOWN },
		{ "unavailable", KESTRIKE_OUTCOME_OWNER_UNAVAILABLE },
		{ "stopped", KESTRIKE_OUTCOME_STOPPED },
		{ "contained", KESTRIKE_OUTCOME_CONTAINED },
		{ "missing", KESTRIKE_OUTCOME_MISSING },
		{ "refused", OWNER_SUBMIT_REFUSED },
	};
	const char *word = *next, *end;
	size_t length;
	unsigned at;

	if (word == NULL)
		return 0;
	end = strchr(word, ',');
	length = end == NULL ? strlen(word) : (size_t)(end - word);
	if (end != NULL)
		*next = end + 1;
	for (at = 0; at < 11; at++)
		if (strlen(ENDING[at].name) == length && strncmp(word, ENDING[at].name, length) == 0)
			return ENDING[at].ending;
	abort();
}

/*
 * Submits a request of the scripted owner, which ended as `outcome`: its
 * completion, with the serving endpoint as the one that decided it and the
 * clock's two instants around its step, is the one that stands, which
 * `result` names as the ticket. Returns the completion, for what the outcome
 * adds. A request that is submitted while another stands ends the process.
 */
static kestrike_completion *owner_submitted(uint8_t outcome, kestrike_submit_result *result)
{
	kestrike_completion *completion = &owner.completion;

	if (owner.standing)
		abort();
	owner.standing = 1;
	memset(completion, 0, sizeof *completion);
	completion->outcome = outcome;
	completion->attempted_us = owner.now_us;
	owner.now_us += OWNER_STEP_US;
	completion->end_us = owner.now_us;
	completion->endpoint = owner.serving;
	completion->endpoint_present = KESTRIKE_PRESENT;
	completion->status_present = KESTRIKE_ABSENT;
	result->ticket.entry = 0;
	result->ticket.generation = 1;
	result->ticket_present = KESTRIKE_PRESENT;
	result->cause = 0;
	return completion;
}

/* The directory of the service's last removal under the script of KESTRIKE_SCRIPT_LOCK, and -1 ahead of one. */
static int removals = -1;

/*
 * What an ask for the lock of the entry `bind.lock` of `directory` meets,
 * through an open of this call's own and without a wait: `free` where the
 * ask took the lock, which the close gives back, `held` where the ask
 * failed with EWOULDBLOCK alone, so where another open holds the lock,
 * `absent` where the open found no entry, and `failed` for every other
 * error of the open or of the ask.
 */
static const char *lock_met(int directory)
{
	int lock = openat(directory, "bind.lock", O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC);
	int took = lock >= 0 && syscall(SYS_flock, lock, LOCK_EX | LOCK_NB) == 0;
	const char *met = took ? "free" :
			  lock < 0 && errno == ENOENT ? "absent" :
			  lock >= 0 && errno == EWOULDBLOCK ? "held" : "failed";

	if (lock >= 0)
		close(lock);
	return met;
}

/* Whether the script of KESTRIKE_SCRIPT_LOCK stands, under which the stand-in tells what the lock meets. */
static int lock_told(void)
{
	const char *script = getenv("KESTRIKE_SCRIPT_LOCK");

	return script != NULL && strcmp(script, "told") == 0;
}

/* The service's takings of the hosted program's lock: the calls of `flock` that took a lock of an entry `bind.lock`. */
static int takings;

/*
 * The C library's `flock`, by the kernel's call, which the service calls
 * for each lock it takes. It counts each call that took a lock on a
 * descriptor whose entry the kernel names `bind.lock` under
 * `/proc/self/fd`: a service that took the hosted program's lock once and
 * holds it counts one, and one that gave it back and took it again counts
 * more. The stand-in's own ask goes to the kernel past this function and is
 * not counted.
 */
int flock(int file, int how)
{
	int took = (int)syscall(SYS_flock, file, how);
	char link[32], name[PATH_MAX];
	ssize_t length;

	if (took == 0 && (how & LOCK_UN) == 0) {
		snprintf(link, sizeof link, "/proc/self/fd/%d", file);
		length = readlink(link, name, sizeof name);
		if (length >= 10 && memcmp(name + length - 10, "/bind.lock", 10) == 0)
			takings++;
	}
	return took;
}

/*
 * The C library's `unlinkat`, by the kernel's call, which the service calls
 * for each removal. Under the script of KESTRIKE_SCRIPT_LOCK it first writes
 * what an ask for the hosted program's lock meets in the removal's
 * directory, as the head of this file states the line.
 */
int unlinkat(int directory, const char *name, int flags)
{
	if (lock_told()) {
		removals = directory;
		dprintf(STDERR_FILENO, "scripted: removal %s lock=%s taken=%d\n", name,
			lock_met(directory), takings);
	}
	return (int)syscall(SYS_unlinkat, directory, name, flags);
}

/*
 * The C library's `fstatat`, by the kernel's call, which fills the C
 * library's record on AArch64 and on x86-64, and which the service calls
 * for its look at an entry. Under the script of KESTRIKE_SCRIPT_LOCK it
 * first writes what an ask for the hosted program's lock meets in the
 * directory of a look at the entry `end`, as the head of this file states
 * the line.
 */
int fstatat(int directory, const char *restrict name, struct stat *restrict entry, int flags)
{
	if (lock_told() && strcmp(name, "end") == 0)
		dprintf(STDERR_FILENO, "scripted: look end lock=%s taken=%d\n", lock_met(directory),
			takings);
	return (int)syscall(SYS_newfstatat, directory, name, entry, flags);
}

int32_t kestrike_start(const kestrike_config *config,
		       kestrike_start_result *result)
{
	const char *script = getenv("KESTRIKE_SCRIPT_START");
	const char *acts = getenv("KESTRIKE_SCRIPT_OWNER");

	if (lock_told())
		dprintf(STDERR_FILENO, "scripted: start lock=%s taken=%d\n", lock_met(removals),
			takings);
	if (script != NULL && strcmp(script, "told") == 0)
		told(config);
	if (acts != NULL)
		owner_started(acts, config->peers_count);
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

/*
 * The clock of THE SCRIPTED OWNER, which every step of the service reads
 * first: the acts' file is read here, so an act a case wrote stands from the
 * start of the next step that asks the service something.
 */
int32_t kestrike_now_us(kestrike_handle_token handle, uint64_t *now_us)
{
	(void)handle;
	if (owner.acts == NULL)
		return KESTRIKE_REFUSED;
	owner_acted();
	*now_us = owner.now_us;
	return KESTRIKE_OK;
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
 * `capacity` holds that many. A count above ROWS has no row to write. Under
 * THE SCRIPTED OWNER the count is the start's peers and the rows are the
 * owner's.
 */
int32_t kestrike_counters_peers(kestrike_handle_token handle, uint32_t size,
				kestrike_peer_row *rows, uint32_t capacity,
				uint32_t *count)
{
	static unsigned calls;
	const char *answer = getenv("KESTRIKE_SCRIPT_PEERS"), *next;
	uint32_t held = 0, at;

	(void)handle;
	if (owner.acts != NULL && size == sizeof *rows) {
		*count = owner.peers;
		for (at = 0; capacity >= owner.peers && at < owner.peers; at++)
			rows[at] = owner.row[at];
		return KESTRIKE_OK;
	}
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

/*
 * The place among the owner's objects that holds `key`, or the count of the
 * objects where none does.
 */
static unsigned owner_found(const uint8_t *key)
{
	unsigned at = 0;

	while (at < owner.objects && memcmp(owner.object[at].key, key, sizeof owner.object[at].key) != 0)
		at++;
	return at;
}

/*
 * A get of THE SCRIPTED OWNER: failed where it meets an owner that is gone,
 * else ended as the act `gets` says, which is missing, unavailable or the
 * owner's own answer: complete with the bytes the owner keeps under `key`,
 * or missing.
 */
int32_t kestrike_get(kestrike_handle_token handle, const uint8_t *key,
		     uint64_t intended_us, uint64_t deadline_us,
		     kestrike_submit_result *result)
{
	kestrike_completion *completion;
	uint8_t ending;
	unsigned at;

	(void)handle;
	(void)intended_us;
	(void)deadline_us;
	if (owner.acts == NULL)
		return KESTRIKE_REFUSED;
	ending = owner.gone ? KESTRIKE_OUTCOME_FAILED : owner_ending(&owner.getting);
	owner.gone = 0;
	at = owner_found(key);
	if (ending == 0)
		ending = at == owner.objects ? KESTRIKE_OUTCOME_MISSING : KESTRIKE_OUTCOME_COMPLETE;
	completion = owner_submitted(ending, result);
	if (ending == KESTRIKE_OUTCOME_COMPLETE) {
		completion->bytes = owner.object[at].bytes;
		completion->metadata_len = owner.object[at].metadata;
		completion->body_len = owner.object[at].body;
	}
	return KESTRIKE_OK;
}

/*
 * A lend of THE SCRIPTED OWNER: the one loan, whose bytes a write fills.
 * Behind a wait that the act `late` ended late it ends the process.
 */
int32_t kestrike_lend(kestrike_handle_token handle,
		      kestrike_lend_result *result)
{
	(void)handle;
	if (owner.acts == NULL)
		return KESTRIKE_REFUSED;
	if (owner.woke_late)
		owner_ended("a lend behind a wait that ended late");
	owner.lent_len = 0;
	result->loan.slot = 0;
	result->loan.generation = 1;
	result->loan_present = KESTRIKE_PRESENT;
	result->cause = 0;
	return KESTRIKE_OK;
}

/* A write into the loan: the whole of `bytes`, or no byte where they pass its room. */
int32_t kestrike_lent_write(kestrike_handle_token handle,
			    kestrike_loan_token loan, const uint8_t *bytes,
			    uint32_t len, uint64_t *written)
{
	(void)handle;
	(void)loan;
	if (owner.acts == NULL)
		return KESTRIKE_REFUSED;
	*written = len <= OWNER_ROOM ? len : 0;
	memcpy(owner.lent, bytes, (size_t)*written);
	owner.lent_len = (uint32_t)*written;
	return KESTRIKE_OK;
}

/*
 * Holds `put` to the act `same`: the first put submitted behind the act is
 * kept, its key, version, lengths and the loan's bytes, and each later one
 * is held to it. A put of another version than 1, and a later put that
 * differs from the first in one of them, ends the process.
 */
static void owner_same(const kestrike_put *put)
{
	if (put->version != 1)
		owner_ended("a put of another version than 1 under the act same");
	if (owner.same == 1) {
		owner.same = 2;
		memcpy(owner.first.key, put->key, sizeof owner.first.key);
		owner.first.version = put->version;
		owner.first.metadata = put->metadata_len;
		owner.first.body = put->body_len;
		owner.first.lent_len = owner.lent_len;
		memcpy(owner.first.lent, owner.lent, owner.lent_len);
	} else if (memcmp(owner.first.key, put->key, sizeof owner.first.key) != 0 ||
		   owner.first.version != put->version || owner.first.metadata != put->metadata_len ||
		   owner.first.body != put->body_len || owner.first.lent_len != owner.lent_len ||
		   memcmp(owner.first.lent, owner.lent, owner.lent_len) != 0) {
		owner_ended("a put that differs from the first one under the act same");
	}
}

/*
 * A put of THE SCRIPTED OWNER: unknown where it meets an owner that is gone,
 * else ended as the act `puts` says. A submit that is refused gives no
 * ticket and the cause of an invalid put. A put that ends failed states the
 * owner's status, OWNER_REFUSAL and one more for each put that stated one
 * before it, and none under the ending `unstated`. A put that ends unknown
 * names no deciding endpoint, as one that no reply of an owner decided.
 * Behind a put that ends
 * unavailable a session is activated at the serving endpoint, as where an
 * owner's session comes up while a put waits. The owner's own answer is
 * published: it keeps the loan's bytes under the put's key, in the place of
 * any it kept there, in one step of its clock, or in two under the ending
 * `slow`, and under the act `moved` a session is activated at the
 * serving endpoint behind the publication. An object beyond OWNER_OBJECTS
 * ends the process, and so does a put that the act `same` rules out.
 */
int32_t kestrike_lent_put(kestrike_handle_token handle,
			  kestrike_loan_token loan, const kestrike_put *put,
			  kestrike_submit_result *result)
{
	kestrike_completion *completion;
	kestrike_peer_row *row;
	uint8_t ending, boot;
	unsigned at;
	int slow;

	(void)handle;
	(void)loan;
	if (owner.acts == NULL)
		return KESTRIKE_REFUSED;
	if (owner.same)
		owner_same(put);
	row = &owner.row[owner.serving];
	boot = (uint8_t)(row->owner_nonce[15] + 1);
	ending = owner.gone ? KESTRIKE_OUTCOME_UNKNOWN : owner_ending(&owner.putting);
	owner.gone = 0;
	slow = ending == OWNER_PUBLISHED_SLOW;
	if (slow)
		ending = 0;
	at = owner_found(put->key);
	if (ending == OWNER_SUBMIT_REFUSED) {
		result->ticket_present = KESTRIKE_ABSENT;
		result->cause = KESTRIKE_CAUSE_INVALID;
	} else if (ending == OWNER_FAILED_UNSTATED) {
		(void)owner_submitted(KESTRIKE_OUTCOME_FAILED, result);
	} else if (ending != 0) {
		completion = owner_submitted(ending, result);
		if (ending == KESTRIKE_OUTCOME_FAILED) {
			completion->status_present = KESTRIKE_PRESENT;
			completion->status = OWNER_REFUSAL + owner.refusals++;
		}
		if (ending == KESTRIKE_OUTCOME_UNKNOWN) {
			completion->endpoint_present = KESTRIKE_ABSENT;
			completion->endpoint = 0;
		}
		if (ending == KESTRIKE_OUTCOME_OWNER_UNAVAILABLE)
			owner_session(owner.serving, boot, row->tenure_generation,
				      row->tenure_epoch + 1);
	} else {
		if (at == OWNER_OBJECTS)
			abort();
		if (at == owner.objects)
			owner.objects++;
		memcpy(owner.object[at].key, put->key, sizeof owner.object[at].key);
		owner.object[at].metadata = put->metadata_len;
		owner.object[at].body = put->body_len;
		memcpy(owner.object[at].bytes, owner.lent, owner.lent_len);
		completion = owner_submitted(KESTRIKE_OUTCOME_PUBLISHED, result);
		if (slow) {
			owner.now_us += OWNER_STEP_US;
			completion->end_us = owner.now_us;
		}
		if (owner.moving) {
			owner.moving--;
			owner_session(owner.serving, boot, row->tenure_generation,
				      row->tenure_epoch + 1);
		}
	}
	return KESTRIKE_OK;
}

int32_t kestrike_lent_release(kestrike_handle_token handle,
			      kestrike_loan_token loan)
{
	(void)handle;
	(void)loan;
	return KESTRIKE_REFUSED;
}

/* A wait of THE SCRIPTED OWNER: the completion of the request that stands. */
int32_t kestrike_wait(kestrike_handle_token handle, kestrike_ticket ticket,
		      kestrike_taken *taken)
{
	(void)handle;
	if (owner.acts == NULL || ticket.entry != 0)
		return KESTRIKE_REFUSED;
	taken->state = KESTRIKE_TAKEN_DONE;
	taken->completion = owner.completion;
	return KESTRIKE_OK;
}

int32_t kestrike_cancel(kestrike_handle_token handle, kestrike_ticket ticket,
			uint32_t *ended)
{
	(void)handle;
	(void)ticket;
	(void)ended;
	return KESTRIKE_REFUSED;
}

/* The release of a request of THE SCRIPTED OWNER: no request stands, and the next may be submitted. */
int32_t kestrike_completion_release(kestrike_handle_token handle,
				    kestrike_ticket ticket)
{
	(void)handle;
	if (owner.acts == NULL || ticket.entry != 0)
		return KESTRIKE_REFUSED;
	owner.standing = 0;
	return KESTRIKE_OK;
}

/*
 * The C library's `nanosleep`, which the service calls for its wait ahead of
 * a request it submits again. Under THE SCRIPTED OWNER the wait takes none
 * of the host's time: it moves the owner's clock on by the time asked, and
 * by the act `late`'s time more at the one wait behind that act, so a
 * case reads from a reply's times and counts how long the service waited.
 */
int nanosleep(const struct timespec *wait, struct timespec *left)
{
	int failed;

	if (owner.acts == NULL) {
		failed = clock_nanosleep(CLOCK_MONOTONIC, 0, wait, left);
		errno = failed;
		return failed == 0 ? 0 : -1;
	}
	owner.now_us += (uint64_t)wait->tv_sec * 1000000 + (uint64_t)wait->tv_nsec / 1000;
	if (owner.late_us > 0) {
		owner.now_us += owner.late_us;
		owner.late_us = 0;
		owner.woke_late = 1;
	}
	return 0;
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
