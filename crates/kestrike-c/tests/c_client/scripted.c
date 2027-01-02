/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A stand-in for the library, for the cases that run a `serve` to its end:
 * the fourteen calls the service makes, with no runtime behind them, and
 * `poll`, which the service calls for room on standard output ahead of a
 * line's write, `nanosleep`, its wait ahead of a request it submits
 * again, and `pthread_create`, by which it makes the threads of its threaded
 * step. A case builds it under the library's file name and links the
 * service against it. The ready line's case reads what a `serve` does behind
 * a `READY` line that went out inside its bound and behind one that went out
 * past it, the signals' case reads which signals a `serve` that is up
 * ignores, the two peers' case reads what a start was given, the peers'
 * fact's case reads what `status` answers for the rows a script gives, and
 * the owner change's cases read what the request steps answer over a
 * scripted owner.
 *
 * The stand-in sets the actions of SIGPIPE, of SIGXFSZ and of SIGTTOU to the
 * default when it is loaded, ahead of the service's `main`, so a case reads
 * what the service set and nothing that the process was started with.
 *
 * The start, the handle and the stop answer as a runtime does that came up
 * and stopped with nothing held. With no owner's script the ten calls of a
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
 * the start's record. The owner keeps each object a put published, its key,
 * its version and its bytes, and a get returns the bytes of its key or ends
 * missing. A put the owner publishes takes the place of the key's object
 * whatever version that object carries, and an invalidate the owner
 * acknowledges removes the key's object where its version stands at or below
 * the invalidate's high end; the owner keeps no fence, and no case puts a
 * version it invalidated. Where a put replaces an object by other bytes, or
 * an invalidate removes one, the owner keeps the bytes that went as the
 * key's earlier publication, for the act `earlier`. Its
 * clock stands at a number of microseconds and moves at two places alone: by
 * OWNER_STEP_US at each put, each get and each invalidate that is submitted,
 * between the
 * request's first attempt and its end, and by as much again at a put whose
 * ending is `slow`; and by the time asked at each `nanosleep` of the
 * service, and by the act `late`'s time more at the one wait that act
 * names, which so takes none of the host's time. So a
 * case works each time of a reply from the count of the requests and of the
 * waits. The owner holds one request at a time, and a request that is
 * submitted while another stands ends the process: a case runs the service's
 * threaded step with two threads under the act `together` or `apart`, which
 * say how the two threads' gets stand to each other. The first peer's client
 * holds the first
 * session: one activation, boot 1 of the owner boot nonce, tenure 1.8.
 * Each tenure the owner's rows hold is one that a READY can name, since the
 * hosted program's `check requests` reads no other: an activated epoch is
 * even, so an act that moves the epoch raises it by two, and the first epoch
 * of a generation is 2.
 * A case writes the words of one act or more into the acts' file between two
 * request lines; the stand-in reads the file where the next step first reads
 * the clock, removes it and takes the acts, and a word that is none ends the
 * process:
 *
 * - `restart`: the owner at the serving endpoint was started again and kept
 *   its objects. Its row holds a new session, one activation more, the next
 *   boot of its nonce and the next even epoch of its tenure, and the next
 *   request meets the owner that is gone: a put ends unknown, and a get and
 *   an invalidate failed.
 * - `takeover`: the other endpoint of a start of two peers took the shard
 *   over and holds no object. Its row holds a session at the next generation
 *   of the tenure, epoch 2, the former owner's row holds none, and the next
 *   request meets the owner that is gone, as behind a restart.
 * - `reopened`: the serving endpoint's session is activated anew under its
 *   boot nonce at the next even epoch of its tenure, and the owner serves on.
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
 * - `purges:<endings>`: the endings of the invalidates from here on, in the
 *   same form: `failed`, `expired`, `unavailable`, `refused`, or
 *   `acknowledged`, which is the owner's own answer.
 * - `earlier:<n>`: the owner at the serving endpoint holds, under its key,
 *   the `n`th earlier publication it kept, counted from 1 in the order in
 *   which it first kept one for a key: the bytes a later put replaced or an
 *   invalidate removed, as an owner whose recovery retained them. Named
 *   behind `takeover` or `cold` in one file, it leaves the owner with that
 *   object alone. A number of no kept publication ends the process.
 * - `none`: no request may be submitted until the next acts' file is taken:
 *   a lend, a get or an invalidate there ends the process behind a word on
 *   the error stream.
 * - `unlent`: no put may be submitted until the next acts' file is taken: a
 *   lend there ends the process behind a word on the error stream.
 * - `together:<n>`: the next `n` gets are held in pairs, in the order of
 *   their submits: two gets of a pair may stand at one time, and the wait of
 *   each returns once the waits of both were entered. So each get of a pair
 *   was submitted and waited for while the other was, whatever the threads'
 *   order, and a case reads two gets under way at one time from no clock.
 * - `apart:<n>`: the next `n` gets run one behind the other: the submit of
 *   each waits until no request stands.
 * - `threads:<n>`: of the threads the service makes until the next acts'
 *   file is taken, the first `n` start, and the making of each later one
 *   fails as the system's does where it has no room for a thread.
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

#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <poll.h>
#include <pthread.h>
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
/* How far a submitted request moves the scripted owner's clock on. */
#define OWNER_STEP_US 1000
/* The owner's status of the first put that the act `puts` ends failed; each later one states one more. */
#define OWNER_REFUSAL 25
/* The objects the scripted owner keeps, at the most. */
#define OWNER_OBJECTS 16
/* The earlier publications the scripted owner keeps, at the most. */
#define OWNER_EARLIER 4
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
 * counts the acts `moved` that no put has met, and `puts`, `gets` and
 * `purges` hold
 * the lists of the acts of those names, of which `putting`, `getting` and
 * `purging` are
 * the next request's endings; `same` marks the act of that name, 1 until a
 * put is submitted behind it and 2 from there on, and `first` holds what
 * that put held; `none` and `unlent` mark the acts of those names; `earlier`
 * holds the
 * `earliers` earlier publications; `late_us` is the time of the act `late`
 * until a wait takes
 * it, and `woke_late` marks that wait's end;
 * `refusals` counts the puts that ended failed with a status; `lent` holds
 * the bytes of the loan under way; and `standing` marks the request that
 * stands, whose completion is `completion`.
 */
static struct {
	const char *acts, *putting, *getting, *purging;
	char puts[64], gets[64], purges[64];
	uint32_t peers, serving, lent_len;
	int gone, moving, same, woke_late, none, unlent;
	/*
	 * The gets the act `together` still holds in pairs and the count of those
	 * it has taken, the waits entered for each pair, the gets the act `apart`
	 * still holds one behind the other, and the threads the act `threads`
	 * lets start, -1 for every one, with the count of those made under it.
	 */
	int together, paired, apart, threads, made;
	unsigned entered[8];
	uint16_t refusals;
	uint64_t now_us, late_us;
	kestrike_peer_row row[2];
	struct {
		uint8_t key[KESTRIKE_OBJECT_KEY_LEN];
		uint64_t version;
		uint32_t metadata, body;
		uint8_t bytes[OWNER_ROOM];
	} object[OWNER_OBJECTS], earlier[OWNER_EARLIER];
	unsigned objects, earliers;
	uint8_t lent[OWNER_ROOM];
	struct {
		uint8_t key[KESTRIKE_OBJECT_KEY_LEN];
		uint64_t version;
		uint32_t metadata, body, lent_len;
		uint8_t lent[OWNER_ROOM];
	} first;
	/* The two requests that can stand at one time, by their ticket's entry: a get's pair under the act `together`, or -1. */
	struct {
		int standing, pair;
		kestrike_completion completion;
	} request[2];
} owner;

/*
 * The lock of THE SCRIPTED OWNER's state, which each call of the stand-in
 * holds, and the condition a call waits on for another thread's call: the
 * service's threaded step calls from two threads.
 */
static pthread_mutex_t owner_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t owner_moved = PTHREAD_COND_INITIALIZER;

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
	owner.threads = -1;
	for (at = 0; at < 2; at++) {
		owner.row[at].admitted = KESTRIKE_PEER_UNADMITTED;
		owner.row[at].fault_present = KESTRIKE_ABSENT;
		owner_unsessioned(at, KESTRIKE_SESSION_IDLE);
	}
	owner_session(0, 1, 1, 8);
}

static unsigned owner_found(const uint8_t *key);

/*
 * Keeps object `at` of the owner as its key's earlier publication, in the
 * place of one kept for that key before: the bytes that a put is about to
 * replace or an invalidate to remove. A key beyond OWNER_EARLIER ends the
 * process.
 */
static void owner_keeps_earlier(unsigned at)
{
	unsigned kept = 0;

	while (kept < owner.earliers &&
	       memcmp(owner.earlier[kept].key, owner.object[at].key, sizeof owner.object[at].key) != 0)
		kept++;
	if (kept == OWNER_EARLIER)
		abort();
	if (kept == owner.earliers)
		owner.earliers++;
	owner.earlier[kept] = owner.object[at];
}

/*
 * The act `earlier`: the owner holds the earlier publication `kept`, counted
 * from 1, under its key, in the place of any object it holds there. A number
 * of no kept publication ends the process.
 */
static void owner_earlier(unsigned long kept)
{
	unsigned at;

	if (kept == 0 || kept > owner.earliers)
		abort();
	at = owner_found(owner.earlier[kept - 1].key);
	if (at == OWNER_OBJECTS)
		abort();
	if (at == owner.objects)
		owner.objects++;
	owner.object[at] = owner.earlier[kept - 1];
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
	owner.none = 0;
	owner.unlent = 0;
	owner.threads = -1;
	owner.made = 0;
	while (fscanf(file, "%63s", word) == 1) {
		kestrike_peer_row *row = &owner.row[owner.serving];
		uint8_t boot = row->owner_nonce[15];

		if (strcmp(word, "restart") == 0) {
			owner_session(owner.serving, (uint8_t)(boot + 1), row->tenure_generation,
				      row->tenure_epoch + 2);
			owner.gone = 1;
		} else if (strcmp(word, "takeover") == 0) {
			uint64_t generation = row->tenure_generation + 1;

			owner_unsessioned(owner.serving, KESTRIKE_SESSION_FAILED);
			owner.serving = 1 - owner.serving;
			owner_session(owner.serving, 1, generation, 2);
			owner.objects = 0;
			owner.gone = 1;
		} else if (strcmp(word, "reopened") == 0) {
			owner_session(owner.serving, boot, row->tenure_generation,
				      row->tenure_epoch + 2);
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
		} else if (strncmp(word, "purges:", 7) == 0) {
			owner.purging = strcpy(owner.purges, word + 7);
		} else if (strncmp(word, "earlier:", 8) == 0) {
			owner_earlier(strtoul(word + 8, NULL, 10));
		} else if (strcmp(word, "none") == 0) {
			owner.none = 1;
		} else if (strcmp(word, "unlent") == 0) {
			owner.unlent = 1;
		} else if (strncmp(word, "together:", 9) == 0) {
			owner.together = (int)strtoul(word + 9, NULL, 10);
			owner.paired = 0;
			memset(owner.entered, 0, sizeof owner.entered);
			if (owner.together < 0 || owner.together > 16)
				abort();
		} else if (strncmp(word, "apart:", 6) == 0) {
			owner.apart = (int)strtoul(word + 6, NULL, 10);
		} else if (strncmp(word, "threads:", 8) == 0) {
			owner.threads = (int)strtoul(word + 8, NULL, 10);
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
	} ENDING[13] = {
		{ "published", 0 },
		{ "slow", OWNER_PUBLISHED_SLOW },
		{ "read", 0 },
		{ "acknowledged", 0 },
		{ "failed", KESTRIKE_OUTCOME_FAILED },
		{ "expired", KESTRIKE_OUTCOME_EXPIRED },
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
	for (at = 0; at < 13; at++)
		if (strlen(ENDING[at].name) == length && strncmp(word, ENDING[at].name, length) == 0)
			return ENDING[at].ending;
	abort();
}

/*
 * Submits a request of the scripted owner, which ended as `outcome`: its
 * completion, with the serving endpoint as the one that decided it and the
 * clock's two instants around its step, stands at the first free entry, which
 * `result` names as the ticket. `pair` is a get's place among the gets the
 * act `together` holds in pairs, and -1 for every other request. Returns the
 * completion, for what the outcome adds. A request that is submitted while
 * another stands ends the process, but a get of a pair beside one other
 * request.
 */
static kestrike_completion *owner_submitted(uint8_t outcome, int pair,
					    kestrike_submit_result *result)
{
	unsigned entry = owner.request[0].standing ? 1 : 0;
	kestrike_completion *completion = &owner.request[entry].completion;

	if (owner.request[entry].standing || (entry == 1 && pair < 0))
		abort();
	owner.request[entry].standing = 1;
	owner.request[entry].pair = pair;
	memset(completion, 0, sizeof *completion);
	completion->outcome = outcome;
	completion->attempted_us = owner.now_us;
	owner.now_us += OWNER_STEP_US;
	completion->end_us = owner.now_us;
	completion->endpoint = owner.serving;
	completion->endpoint_present = KESTRIKE_PRESENT;
	completion->status_present = KESTRIKE_ABSENT;
	result->ticket.entry = entry;
	result->ticket.generation = 1;
	result->ticket_present = KESTRIKE_PRESENT;
	result->cause = 0;
	return completion;
}

int32_t kestrike_start(const kestrike_config *config,
		       kestrike_start_result *result)
{
	const char *script = getenv("KESTRIKE_SCRIPT_START");
	const char *acts = getenv("KESTRIKE_SCRIPT_OWNER");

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
	pthread_mutex_lock(&owner_lock);
	owner_acted();
	*now_us = owner.now_us;
	pthread_mutex_unlock(&owner_lock);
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
 * or missing. Under the act `apart` the submit waits until no request
 * stands, and under the act `together` the get is one of a pair, which may
 * stand beside one other request.
 */
int32_t kestrike_get(kestrike_handle_token handle, const uint8_t *key,
		     uint64_t intended_us, uint64_t deadline_us,
		     kestrike_submit_result *result)
{
	kestrike_completion *completion;
	uint8_t ending;
	unsigned at;
	int pair = -1;

	(void)handle;
	(void)intended_us;
	(void)deadline_us;
	if (owner.acts == NULL)
		return KESTRIKE_REFUSED;
	pthread_mutex_lock(&owner_lock);
	if (owner.none)
		owner_ended("a get under the act none");
	if (owner.apart > 0) {
		owner.apart--;
		while (owner.request[0].standing || owner.request[1].standing)
			pthread_cond_wait(&owner_moved, &owner_lock);
	} else if (owner.together > 0) {
		owner.together--;
		pair = owner.paired++;
	}
	ending = owner.gone ? KESTRIKE_OUTCOME_FAILED : owner_ending(&owner.getting);
	owner.gone = 0;
	at = owner_found(key);
	if (ending == 0)
		ending = at == owner.objects ? KESTRIKE_OUTCOME_MISSING : KESTRIKE_OUTCOME_COMPLETE;
	completion = owner_submitted(ending, pair, result);
	if (ending == KESTRIKE_OUTCOME_COMPLETE) {
		completion->bytes = owner.object[at].bytes;
		completion->metadata_len = owner.object[at].metadata;
		completion->body_len = owner.object[at].body;
	}
	pthread_mutex_unlock(&owner_lock);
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
	if (owner.none || owner.unlent)
		owner_ended("a lend under the act none or unlent");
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
 * published: it keeps the loan's bytes under the put's key at the put's
 * version, in the place of
 * any it kept there, which it keeps as the key's earlier publication where
 * the bytes differ, in one step of its clock, or in two under the ending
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
		(void)owner_submitted(KESTRIKE_OUTCOME_FAILED, -1, result);
	} else if (ending != 0) {
		completion = owner_submitted(ending, -1, result);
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
				      row->tenure_epoch + 2);
	} else {
		if (at == OWNER_OBJECTS)
			abort();
		if (at == owner.objects)
			owner.objects++;
		else if (owner.object[at].metadata != put->metadata_len ||
			 owner.object[at].body != put->body_len ||
			 memcmp(owner.object[at].bytes, owner.lent, owner.lent_len) != 0)
			owner_keeps_earlier(at);
		memcpy(owner.object[at].key, put->key, sizeof owner.object[at].key);
		owner.object[at].version = put->version;
		owner.object[at].metadata = put->metadata_len;
		owner.object[at].body = put->body_len;
		memcpy(owner.object[at].bytes, owner.lent, owner.lent_len);
		completion = owner_submitted(KESTRIKE_OUTCOME_PUBLISHED, -1, result);
		if (slow) {
			owner.now_us += OWNER_STEP_US;
			completion->end_us = owner.now_us;
		}
		if (owner.moving) {
			owner.moving--;
			owner_session(owner.serving, boot, row->tenure_generation,
				      row->tenure_epoch + 2);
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

/*
 * An invalidate of THE SCRIPTED OWNER: failed where it meets an owner that is
 * gone, else ended as the act `purges` says. A submit that is refused gives
 * no ticket and the cause of an invalid request. The owner's own answer is
 * acknowledged: it removes the object it keeps under `key` where that
 * object's version stands at or below `high`, and keeps the object's bytes
 * as the key's earlier publication.
 */
int32_t kestrike_invalidate(kestrike_handle_token handle, const uint8_t *key,
			    uint64_t low, uint64_t high, uint64_t intended_us,
			    uint64_t deadline_us, kestrike_submit_result *result)
{
	uint8_t ending;
	unsigned at;

	(void)handle;
	(void)low;
	(void)intended_us;
	(void)deadline_us;
	if (owner.acts == NULL)
		return KESTRIKE_REFUSED;
	if (owner.none)
		owner_ended("an invalidate under the act none");
	ending = owner.gone ? KESTRIKE_OUTCOME_FAILED : owner_ending(&owner.purging);
	owner.gone = 0;
	if (ending == OWNER_SUBMIT_REFUSED) {
		result->ticket_present = KESTRIKE_ABSENT;
		result->cause = KESTRIKE_CAUSE_INVALID;
		return KESTRIKE_OK;
	}
	at = owner_found(key);
	if (ending == 0 && at < owner.objects && owner.object[at].version <= high) {
		owner_keeps_earlier(at);
		owner.object[at] = owner.object[--owner.objects];
	}
	(void)owner_submitted(ending == 0 ? KESTRIKE_OUTCOME_ACKNOWLEDGED : ending, -1, result);
	return KESTRIKE_OK;
}

/*
 * A wait of THE SCRIPTED OWNER: the completion of the request that stands at
 * the ticket's entry. The wait of a get of a pair returns once the waits of
 * both gets of the pair were entered, so each of the two was submitted and
 * waited for while the other was.
 */
int32_t kestrike_wait(kestrike_handle_token handle, kestrike_ticket ticket,
		      kestrike_taken *taken)
{
	int pair;

	(void)handle;
	if (owner.acts == NULL || ticket.entry > 1)
		return KESTRIKE_REFUSED;
	pthread_mutex_lock(&owner_lock);
	pair = owner.request[ticket.entry].pair;
	if (pair >= 0) {
		owner.entered[pair / 2]++;
		pthread_cond_broadcast(&owner_moved);
		while (owner.entered[pair / 2] < 2)
			pthread_cond_wait(&owner_moved, &owner_lock);
	}
	taken->state = KESTRIKE_TAKEN_DONE;
	taken->completion = owner.request[ticket.entry].completion;
	pthread_mutex_unlock(&owner_lock);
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

/* The release of a request of THE SCRIPTED OWNER: it stands no longer, and the next may be submitted. */
int32_t kestrike_completion_release(kestrike_handle_token handle,
				    kestrike_ticket ticket)
{
	(void)handle;
	if (owner.acts == NULL || ticket.entry > 1)
		return KESTRIKE_REFUSED;
	pthread_mutex_lock(&owner_lock);
	owner.request[ticket.entry].standing = 0;
	pthread_cond_broadcast(&owner_moved);
	pthread_mutex_unlock(&owner_lock);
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
	pthread_mutex_lock(&owner_lock);
	owner.now_us += (uint64_t)wait->tv_sec * 1000000 + (uint64_t)wait->tv_nsec / 1000;
	if (owner.late_us > 0) {
		owner.now_us += owner.late_us;
		owner.late_us = 0;
		owner.woke_late = 1;
	}
	pthread_mutex_unlock(&owner_lock);
	return 0;
}

/*
 * The C library's `pthread_create`, which the service calls for the threads
 * of its threaded step. Under the act `threads` only the first threads of its
 * number start, and the making of each later one fails as the system's does
 * where it has no room for a thread.
 */
int pthread_create(pthread_t *thread, const pthread_attr_t *attributes, void *(*body)(void *),
		   void *given)
{
	union {
		void *symbol;
		int (*make)(pthread_t *, const pthread_attr_t *, void *(*)(void *), void *);
	} real;
	int refused;

	pthread_mutex_lock(&owner_lock);
	refused = owner.acts != NULL && owner.threads >= 0 && owner.made >= owner.threads;
	owner.made += !refused;
	pthread_mutex_unlock(&owner_lock);
	if (refused)
		return EAGAIN;
	real.symbol = dlsym(RTLD_NEXT, "pthread_create");
	return real.make(thread, attributes, body, given);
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
