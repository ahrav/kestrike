/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * The service half of the hosted client's exercise, through the C interface: a
 * program built from `kestrike.h`, linked against `libkestrike_c.so` and
 * started in the place of `kestrike-client serve`.
 *
 *   c_client serve <the words of `kestrike-client serve`>
 *   c_client stop --state <dir> -- <the service manager's stop of the unit>
 *
 * `serve` takes the words of `kestrike-client serve`, for one owner or for an
 * owner and its standby: `--peer` once or twice, the owner of the words' one
 * slot first, and an `--endpoint` for each `--peer`, the identifier of the
 * owner at the peer of the same place, the first the first peer's. A client
 * opens no session with an owner under another identifier than that
 * owner's. The record holds the peers in the words' order, a client for each
 * under its identifier, and the slot's endpoints as those clients' indexes.
 * A line that names another count of identifiers than of peers ends this
 * program at status 2 with the usage line and no start attempted, where the
 * hosted program's configuration refuses it at status 1 with a record. Each
 * client's record asks fetch boxes of its own, WINDOW for each slot, and the
 * library holds the clients' sum to the receive pool's count less the reserve
 * at its load, so the words of two peers size that pool for both.
 *
 * `serve` builds the record from its words, looks that no service of the
 * hosted program holds the state directory's lock, takes its own, on the
 * entry `c_client.lock`, at one try, removes the records `end` and `ready`
 * and the socket `requests` there, reads the free hugepages of the words'
 * page size, starts the runtime, reads them again, publishes `ready`, listens
 * on `requests`, prints its `READY` line and, where NOTIFY_SOCKET names the
 * service manager's socket, sends `READY=1` there; it reads no other
 * variable. It then answers the request words of `kestrike-client` (`fill`,
 * `put`, `replace`, `purge-replace`, `get`, `miss`, `concurrent-gets`,
 * `status`), one line each way for
 * each connection, until SIGTERM or SIGINT, stops the runtime, reads the free
 * hugepages a third time, publishes `end` and prints its `END` line. It ends
 * at 0 only where it reported ready, its listener did not fail, the stop held
 * no stage, the third count is not above the first, the first less the second
 * and the third less the second are each at or above the arena's backing
 * pages, which the program computes from its words' pools by the library's
 * layout rule, the hugepage directory's page size is the words', so that the
 * counts read the pool the start takes from, and its `end` record was
 * published. Each of the two lines has two seconds: standard output has that
 * long to show room for it, and a line whose write and flush returned later
 * than that reads as one that did not go out, so a `READY` line that went out
 * late is followed by no datagram and no service, and its start goes on to
 * its stop. A write that does not return is not bounded: the program waits
 * for it. The counts are of the words' page size alone:
 * a start with `--page 1G` gives no evidence of the 2 MiB
 * count. The verdict shows that at least the arena's backing pages came back
 * at the third count, and it does not attribute the rest of the shortfall,
 * the first count less the third, to the environment; behind the exit, `stop`
 * holds the host's count to the first. No step checks the pool's total: a
 * host whose pool was short ahead of the start passes, and the run's record
 * must hold the total.
 *
 * `stop` runs the words behind `--`, waits for the service's exit on the state
 * directory's lock, which a `serve` holds from ahead of its first removal to
 * its exit, and ends at 0 only where those words ended at 0, a whole `ready`
 * record named a run ahead of them and no `end` record stood, the `end`
 * record behind them is that run's as its writer writes one, each pair once
 * and `ok=true` by the start's rule computed again over the record's facts,
 * its first and second counts are that `ready` record's, and the host's free
 * hugepages equal that first count. It tries the
 * lock every turn and ends at 1 once the `ready` record is no longer the one
 * it noted; a service that keeps itself alive keeps the lock, and the wait.
 *
 * A record holds `key=value` pairs, one a line, and a line the same pairs a
 * space apart. `format` (`c1`, this program's own), `word` and `run` (the
 * start's identity) open both; `ready` adds `first`, `second` and `start_us`,
 * the microseconds the call of kestrike_start took; `end` adds `ready`, `failed`
 * (`none`, `Service` for a listener that failed, or `Pool` for a hugepage
 * directory of another page size than the counts read), `held` (`none`, or the
 * number of the release stage the stop's report holds), `first`, `second`,
 * `third`, `backing` (the arena's backing pages), `shortfall` (the first count
 * less the third, or `unread`) and, last, `ok`. A count reads
 * `<size>kB:<pages>`, or `unread`. Each count is the number the program read
 * at its instant: ahead of kestrike_start, behind its return, and behind the
 * return of kestrike_stop.
 * The records hold no count behind a stage of the start, which no call of the
 * header gives, so the hosted program's `stop` and `check` do not read them.
 *
 * The step `put` is a caller that puts again, as the hosted program's is:
 * behind an attempt that ended otherwise than published, stopped or contained
 * it rests REST_US and submits the same key, version and bytes as a new
 * write, by this program's decision and never by the library's, and so it
 * does behind an attempt that ended published under a session it did not
 * read, until one attempt ends published with one session at both of the
 * step's reads of it. The step's deadline bounds the submit of a further
 * attempt and not the step's return: the step reads the clock ahead of the
 * rest and again behind it, and submits only where the first read stands
 * more than the rest ahead of the deadline and the second still ahead of it.
 * It puts again behind a failed put of each status alike, those
 * that no new put clears among them, and with no reconciliation of an
 * attempt that ended unknown, which the header has a caller make first: this
 * program is the exercise's one writer of its keys and sends the same bytes
 * each time, so where an earlier attempt had published unread, the owner
 * publishes the later one as a second write of the same object, or refuses
 * it while the earlier one stands open. That is right for the exercise and
 * no pattern for a service. Its reply states the count of its attempts as
 * `attempts` and, where no attempt ended published, as `refused` the owner's
 * status of the latest attempt that ended failed with one, also where a later
 * attempt ended otherwise at the step's limit. The put's fact and its time
 * are of the last attempt that ended published and, where none did, of the
 * last attempt; where one did, the reply reads `ok` with no `refused`, also
 * where a later attempt ended stopped or contained, so an `ok` does not say
 * that the runtime still serves. Where no attempt ended published,
 * `refused` is the status of the last attempt or of an earlier one. Neither
 * an attempt that ended unknown nor a failed reply says that the object is
 * unpublished: an attempt that ended unknown may have published.
 * For a put it published the service reads the completion's deciding
 * endpoint and that endpoint's row, ahead of the submit of the request that
 * published and behind its completion, and states the session only where
 * both reads hold the same one. A put whose two reads do not hold the same
 * count of activations and the same active session is put again, so the
 * service states a put with no session only where the step ended ahead of
 * an attempt that published with one session at both reads: at an attempt
 * that ended stopped or contained or had no completion, or where the clock
 * gave no leave for a further attempt.
 *
 * The steps `replace` and `purge-replace` put a key a second time, as the
 * hosted program's do: each names an object that a `put` of this start
 * published and that it has not replaced, and puts the object's later bytes,
 * the generator's bytes behind those of its first write, under the same key
 * at the cache version LATER, through the loop of the step `put`.
 * `purge-replace` first invalidates the key's version VERSION and puts only
 * behind an acknowledged invalidate. For any other object the step submits
 * nothing and its reply's code is `check:object`, and so it is for a `put`
 * of an object that a step replaced: the start sends no first bytes behind
 * the later ones. A replacing step's code is `check:purge`
 * for a purge that was not acknowledged, `check:replace` for a put that did
 * not end published, and `check:owner` for a put that another owner
 * published than the start's last `put`: neither step feeds the facts an
 * owner change is read from, so each belongs ahead of a change. The step
 * `get` reads a replaced key once, at the place of its first put, holds it
 * to its later bytes and names what came back behind the key's fact:
 * `:later`, `:earlier` for the bytes of the first write, or `:missing`; its
 * reply and the status count the three as the pair `replaced`, three zeroes
 * where no key was replaced. The first bytes fail the step, with
 * `check:purged` behind a purge under every word, and with `check:earlier`
 * behind a replace unless the start saw an owner change behind that replace
 * and the step's word `--ended killed` says that the earlier owner was
 * killed; a miss passes where the start passes one for a put, and only
 * where the replace too stood ahead of the change.
 *
 * The step `concurrent-gets` shows that gets were under way at one time, as
 * the hosted program's does. It takes two threads or more. The threads that
 * started stand at one gate ahead of their first gets, so a thread the system
 * refused holds nobody, and the step's deadline ends the wait. The step keeps
 * the most gets that were under way at one time, a get from the return of
 * the call that submitted it to the return of the call that waited for it,
 * which is this caller's view, and its fact states that number behind its
 * readings as `atonce`. The step passes only where every get returned its
 * object's exact bytes and that number is 2 or more: threads that ran one
 * behind the other state 1 and fail.
 *
 * The answer of `status` holds the facts of the steps the start answered and,
 * beside them, by the facts' keys in their byte order, what the hosted
 * program's `check requests` reads of an owner change: `session`, the owners
 * of the last two puts the start published, the later one last, each as
 * `<object>:<endpoint>:<nonce>:<generation>.<epoch>`, the owner boot nonce as
 * 32 hexadecimal digits and `-` for a value that was not read; and
 * `first_hit_us`, the microseconds from the service's taking of a `put` that
 * met an owner change to the end of the first complete get of the `get`
 * step behind it, which the next `put` clears. A put meets an owner change
 * where it was published at another endpoint than the put before it,
 * whatever was read of the two sessions, or under another owner boot nonce
 * or another tenure, each session read. Once the start saw such a change,
 * its `get` passes a miss of an object put ahead of the change, the fill set
 * among them, and of no object that a `put` published from the change on.
 * Behind those facts stands the fact `peers`: the rows
 * kestrike_counters_peers gives, as the header gives them, a row for each
 * peer in the words' order once a turn of the polling thread has finished,
 * and none until then.
 *
 * Words the program refuses end it at status 2 with the usage line, ahead of
 * any effect. A `serve` that cannot start ends at 1 with its reason on the
 * error stream, or keeps itself alive where the header's table "When the
 * process may end" reads "stays alive", behind such an answer of the start.
 * Beyond that table it keeps itself alive behind a start refused at a stage
 * from the environment's through the port's attach, where the table reads
 * "may end": the stage's number alone shows the program no proven stop.
 * It keeps itself alive as well behind a stop whose report reads the
 * contained outcome, whose `end` record it attempts first, behind a stop
 * whose report names the start's stages, which returned on a containment's
 * notice and for which it writes no record, and behind a stop
 * that did not return KESTRIKE_OK, which shows no runtime down. A process that
 * called kestrike_start makes no copy of itself, for its life; a `stop` never
 * calls it.
 */

#define _GNU_SOURCE
#include "c_words.h"

#include <errno.h>
#include <inttypes.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stddef.h>
#include <stdlib.h>
#include <sys/file.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>

#define USAGE                                     \
	"usage: c_client serve " START_USAGE "\n" \
	"       c_client stop --state <dir> -- <words>\n"

/* The longest frame of the channel, in bytes with its line feed. */
#define FRAME 4096
/* How long a connection has for its line, and the ready datagram to leave. */
#define TOLD_MS 2000
/* How long the service waits between two looks for a connection. */
#define TURN_MS 50
/* The state directory's entry a served start listens at. */
#define SOCKET "requests"
/* The body lengths of the fill set, the objects numbered from 1. */
static const uint32_t FILL[4] = { 8192, 15743, 200000, 241011 };
/* The body length of a `put`'s object, and the numbers of such objects. */
#define PUT 30000
#define PUT_FIRST 100
#define PUT_LAST (ABSENT - 1)
/* The number of the object no step puts. */
#define ABSENT 255
/* The time to live every put asks, in milliseconds, and its cache version. */
#define TTL_MS 21600000
#define VERSION 1
/* How long a step waits ahead of a request it submits again. */
#define AGAIN_US 1000
/* How long a `put` rests between one attempt and the next. */
#define REST_US 5000
/* The cache version at which `replace` and `purge-replace` put an object's later bytes. */
#define LATER 2
/* The fewest gets under way at one time that pass the threaded step, and the fewest threads its words take. */
#define TOGETHER 2

/* SHA-256 (FIPS 180-4), for the digest a get's fact carries. */
struct sha256 {
	uint32_t state[8];
	uint64_t length;
	uint8_t block[64];
};

#define SHA256_INITIAL                                                               \
	{ { 0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, \
	    0x1f83d9ab, 0x5be0cd19 }, 0, { 0 } }

static const uint32_t SHA256_ROUND[64] = {
	0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
	0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
	0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
	0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
	0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
	0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
	0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
	0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
	0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
	0xc67178f2,
};

static uint32_t rotated(uint32_t word, unsigned by)
{
	return word >> by | word << (32 - by);
}

/* Takes the hash's one whole block into its state. */
static void sha256_block(struct sha256 *hash)
{
	const uint8_t *b = hash->block;
	uint32_t w[64], v[8], t1, t2;
	unsigned i;

	for (i = 0; i < 16; i++, b += 4)
		w[i] = (uint32_t)b[0] << 24 | (uint32_t)b[1] << 16 | (uint32_t)b[2] << 8 | b[3];
	for (; i < 64; i++)
		w[i] = w[i - 16] + w[i - 7] +
		       (rotated(w[i - 15], 7) ^ rotated(w[i - 15], 18) ^ w[i - 15] >> 3) +
		       (rotated(w[i - 2], 17) ^ rotated(w[i - 2], 19) ^ w[i - 2] >> 10);
	memcpy(v, hash->state, sizeof v);
	/* The eight working words turn one place a round, by their index. */
#define V(word) v[((word) - i) & 7]
	for (i = 0; i < 64; i++) {
		t1 = V(7) + SHA256_ROUND[i] + w[i] + ((V(4) & V(5)) ^ (~V(4) & V(6))) +
		     (rotated(V(4), 6) ^ rotated(V(4), 11) ^ rotated(V(4), 25));
		t2 = (rotated(V(0), 2) ^ rotated(V(0), 13) ^ rotated(V(0), 22)) +
		     ((V(0) & V(1)) ^ (V(0) & V(2)) ^ (V(1) & V(2)));
		V(3) += t1;
		V(7) = t1 + t2;
	}
#undef V
	for (i = 0; i < 8; i++)
		hash->state[i] += v[i];
}

static void sha256_update(struct sha256 *hash, const uint8_t *bytes, size_t count)
{
	while (count > 0) {
		size_t at = hash->length % 64;
		size_t taken = count < 64 - at ? count : 64 - at;

		memcpy(hash->block + at, bytes, taken);
		hash->length += taken;
		bytes += taken;
		count -= taken;
		if (at + taken == 64)
			sha256_block(hash);
	}
}

/* Writes the digest of what `hash` took as 64 lower-case hexadecimal digits. */
static void sha256_digits(struct sha256 *hash, char *digits)
{
	uint64_t bits = hash->length * 8;
	size_t pad = 64 - (hash->length + 8) % 64;
	uint8_t tail[72] = { 0x80 };
	int i;

	for (i = 0; i < 8; i++)
		tail[pad + i] = (uint8_t)(bits >> (56 - 8 * i));
	sha256_update(hash, tail, pad + 8);
	for (i = 0; i < 8; i++)
		sprintf(digits + 8 * i, "%08" PRIx32, hash->state[i]);
}

/*
 * One object of the exercise: the content generator's number and generation,
 * which give its key and its bytes, and its body's length.
 */
struct object {
	uint8_t number;
	uint32_t generation;
	uint32_t body;
};

/*
 * The content generator of the tree's soak, stated again: the next byte of its
 * stream, a function of `state` alone.
 */
static uint8_t generated(uint64_t *state)
{
	*state ^= *state << 13;
	*state ^= *state >> 7;
	*state ^= *state << 17;
	return (uint8_t)*state;
}

/*
 * THE SEED GIVES EVERY BYTE: writes the key of `object`, the first 32 bytes of
 * the generator's stream for its number and generation, and returns the stream
 * behind them, where the object's bytes follow: 48 of metadata, then the body.
 */
static uint64_t keyed(struct object object, uint8_t *key)
{
	uint64_t stream = ((uint64_t)object.number << 32 | object.generation) ^ UINT64_C(0x9E3779B97F4A7C15);
	int at;

	for (at = 0; at < KESTRIKE_OBJECT_KEY_LEN; at++)
		key[at] = generated(&stream);
	return stream;
}

/*
 * THE SEED GIVES EVERY BYTE: the stream `count` bytes behind `stream`. The
 * later bytes of an object, which a replace puts, stand behind its first
 * write's, so at the first write's length behind the key.
 */
static uint64_t behind(uint64_t stream, uint32_t count)
{
	while (count-- > 0)
		(void)generated(&stream);
	return stream;
}

/* Whether the `count` bytes at `bytes` are the generator's from `stream` on. */
static int generated_at(const uint8_t *bytes, uint32_t count, uint64_t stream)
{
	uint32_t at;

	for (at = 0; at < count; at++)
		if (bytes[at] != generated(&stream))
			return 0;
	return 1;
}

/* Object `place` of the fill set of `seed`, from 0. */
static struct object filled(uint32_t seed, unsigned place)
{
	return (struct object){ (uint8_t)(place + 1), seed, FILL[place] };
}

/*
 * How one request ended: its completion's outcome, or the cause that refused
 * its submit, or neither for a request with no completion to read, as one
 * whose call the library did not answer. `exact` marks a complete get that
 * returned the exact bytes of the write it was held to, an object's first or
 * a replaced key's later one, and `earlier` a complete get of a replaced key
 * that returned the bytes of the key's first write; `us` runs between the two
 * instants the
 * runtime stamped on the completion, its first attempt and its end, so it
 * leaves out the C call, the wait's return, the comparison and the release,
 * `end_us` is the second of those instants, and `digest` is `-` but for a
 * complete get. `endpoint`, the peer whose reply decided the request, and
 * `status`, the owner's, each say something only under their mark, as the
 * completion's two members do under their presence members.
 */
struct ended {
	uint8_t outcome;
	uint8_t cause;
	int exact, earlier, endpoint_read, status_read;
	uint32_t endpoint;
	uint16_t status;
	uint64_t us, end_us;
	char digest[65];
};

/* The header's outcomes and causes by the names a fact spells them with. */
static const char *const OUTCOME[] = {
	"Gone", "Complete", "Missing", "Published", "Acknowledged", "NotStarted", "Failed",
	"Pressure", "Unknown", "OwnerUnavailable", "Expired", "Cancelled", "Stopped", "Contained",
};
static const char *const CAUSE[] = {
	"Gone", "RefusedBusy", "RefusedInvalid", "RefusedStopped", "RefusedContained",
};

/* A bound on the fact of one request, with its end. */
#define READING 104

/*
 * How `ended` reads in a fact: the outcome's name, `Refused` with the cause's
 * name, or `Gone`.
 */
static const char *ending(const struct ended *ended)
{
	if (ended->outcome != 0 && ended->outcome < sizeof OUTCOME / sizeof *OUTCOME)
		return OUTCOME[ended->outcome];
	if (ended->outcome == 0 && ended->cause < sizeof CAUSE / sizeof *CAUSE)
		return CAUSE[ended->cause];
	return "Gone";
}

/*
 * Writes the fact of `object`'s request into `fact`: the object's name,
 * `<number>.<generation>`, then the ending's name, and behind that, where
 * `digest` is set, the get's digest.
 */
static void stated(struct object object, const struct ended *ended, int digest, char *fact)
{
	snprintf(fact, READING, "%u.%" PRIu32 ":%s%s%s", object.number, object.generation,
		 ending(ended), digest ? ":" : "", digest ? ended->digest : "");
}

/*
 * Reads `completion` into `ended`: its outcome, its time, its deciding
 * endpoint and its status where the completion holds them and, for a complete
 * get, the digest of what it returned, the SHA-256 over the metadata's length
 * as four big-endian bytes and then the bytes, and whether those are the exact
 * bytes of `object`, whose stream stands at `stream`, behind its metadata's
 * length: those of its first write or, under `later`, those of the write that
 * replaced it, and then also whether they are the first write's. The bytes
 * are read through the completion's pointer, ahead of the completion's
 * release.
 */
static void completed(const kestrike_completion *completion, struct object object,
		      uint64_t stream, int later, struct ended *ended)
{
	uint32_t metadata = completion->metadata_len;
	uint32_t count = metadata + completion->body_len;
	uint8_t length[4] = { (uint8_t)(metadata >> 24), (uint8_t)(metadata >> 16),
			      (uint8_t)(metadata >> 8), (uint8_t)metadata };
	struct sha256 hash = SHA256_INITIAL;

	ended->outcome = completion->outcome;
	ended->end_us = completion->end_us;
	ended->endpoint_read = completion->endpoint_present == KESTRIKE_PRESENT;
	ended->endpoint = completion->endpoint;
	ended->status_read = completion->status_present == KESTRIKE_PRESENT;
	ended->status = completion->status;
	if (completion->end_us > completion->attempted_us)
		ended->us = completion->end_us - completion->attempted_us;
	if (completion->outcome != KESTRIKE_OUTCOME_COMPLETE)
		return;
	sha256_update(&hash, length, sizeof length);
	sha256_update(&hash, completion->bytes, count);
	sha256_digits(&hash, ended->digest);
	if (metadata != METADATA || completion->body_len != object.body)
		return;
	if (!later) {
		ended->exact = generated_at(completion->bytes, count, stream);
		return;
	}
	ended->exact = generated_at(completion->bytes, count, behind(stream, count));
	ended->earlier = !ended->exact && generated_at(completion->bytes, count, stream);
}

/*
 * A put through `handle`: a lend, its write of the `METADATA + body` bytes at
 * `bytes` and its put under `key` at the cache version `version`. Returns
 * what the lend, the clock's read or
 * the put returned where one did not answer KESTRIKE_OK, the write's answer
 * unread, or KESTRIKE_OK with the put's answer in `submitted`, where a refused
 * lend reads as its cause.
 */
static int32_t lent_put(kestrike_handle_token handle, const uint8_t *key, const uint8_t *bytes,
			uint32_t body, uint64_t version, uint64_t deadline_us,
			kestrike_submit_result *submitted)
{
	kestrike_put put = { .key = key, .version = VERSION, .deadline_us = deadline_us,
			     .metadata_len = METADATA, .body_len = body, .ttl_ms = TTL_MS };
	kestrike_lend_result lent;
	uint64_t written;
	int32_t answer = kestrike_lend(handle, &lent);

	put.version = version;
	if (answer != KESTRIKE_OK)
		return answer;
	if (lent.loan_present != KESTRIKE_PRESENT) {
		submitted->ticket_present = KESTRIKE_ABSENT;
		submitted->cause = lent.cause;
		return KESTRIKE_OK;
	}
	/*
	 * An object that passes the entry's room is written in no part, and its
	 * put is then refused as invalid by its lengths' sum.
	 */
	(void)kestrike_lent_write(handle, lent.loan, bytes, METADATA + body, &written);
	answer = kestrike_now_us(handle, &put.intended_us);
	if (answer == KESTRIKE_OK)
		answer = kestrike_lent_put(handle, lent.loan, &put, submitted);
	/* A put the library did not answer left its loan, which goes back. */
	if (answer != KESTRIKE_OK)
		(void)kestrike_lent_release(handle, lent.loan);
	return answer;
}

/*
 * Waits `wait_us`, which is below a second, ahead of a request that is
 * submitted again, AGAIN_US for one that did not start and REST_US for a
 * put's new write, and returns whether that leaves time ahead of
 * `deadline_us`. It reads the clock twice: ahead of the wait, where it
 * returns at once with no leave unless the clock stands more than `wait_us`
 * ahead of the deadline, and behind the wait, since a wait that ran late
 * gives no leave to submit at or behind the deadline. So the deadline bounds
 * the submit that follows and not the time at which the caller returns.
 */
static int again(kestrike_handle_token handle, uint64_t deadline_us, uint64_t wait_us)
{
	struct timespec wait = { 0, (long)wait_us * 1000 };
	uint64_t now_us;

	if (kestrike_now_us(handle, &now_us) != KESTRIKE_OK || deadline_us < wait_us ||
	    now_us >= deadline_us - wait_us)
		return 0;
	while (nanosleep(&wait, &wait) != 0 && errno == EINTR)
		;
	return kestrike_now_us(handle, &now_us) == KESTRIKE_OK && now_us < deadline_us;
}

/*
 * The rows kestrike_counters_peers gave at one read, a row for each peer in
 * the words' order, and their count: -1 where a call did not answer
 * KESTRIKE_OK or counted more rows than PEERS, the most a start's words
 * configure, and 0 for a runtime whose polling thread has finished no turn.
 */
struct rows {
	kestrike_peer_row row[PEERS];
	int count;
};

/*
 * Reads the rows of `handle` into `rows` by the header's two calls, the count
 * alone and then the rows, into an array whose pages are written here, ahead
 * of the copy the library makes under the polling thread's lock.
 */
static void rowed(kestrike_handle_token handle, struct rows *rows)
{
	uint32_t count = 0;

	memset(rows, 0, sizeof *rows);
	rows->count = -1;
	if (kestrike_counters_peers(handle, sizeof *rows->row, rows->row, 0, &count) != KESTRIKE_OK ||
	    count > PEERS)
		return;
	if (count > 0 && (kestrike_counters_peers(handle, sizeof *rows->row, rows->row, PEERS,
						  &count) != KESTRIKE_OK ||
			  count > PEERS))
		return;
	rows->count = (int)count;
}

/* The requests a step submits: a get, a put, and the invalidate of a key's first version. */
enum { REQUEST_GET, REQUEST_PUT, REQUEST_PURGE };

/*
 * The gets of the step `concurrent-gets` that are under way, and the most
 * that were under way at one time, under their lock. A get is under way from
 * the return of the call that submitted it to the return of the call that
 * waited for it: that is this caller's view, and it says nothing of when the
 * owner held the request. `threaded` is set on each thread of that step,
 * whose gets alone are counted.
 */
static pthread_mutex_t counting = PTHREAD_MUTEX_INITIALIZER;
static uint32_t under_way, most_under_way;
static _Thread_local int threaded;

/*
 * Waits for the request of `ticket`, which the caller has just submitted, as
 * kestrike_wait does, and on a thread of the step `concurrent-gets` counts
 * the request among the gets under way around that wait.
 */
static int32_t waited(kestrike_handle_token handle, kestrike_ticket ticket, kestrike_taken *taken)
{
	int32_t answer;

	if (threaded) {
		pthread_mutex_lock(&counting);
		if (++under_way > most_under_way)
			most_under_way = under_way;
		pthread_mutex_unlock(&counting);
	}
	answer = kestrike_wait(handle, ticket, taken);
	if (threaded) {
		pthread_mutex_lock(&counting);
		under_way--;
		pthread_mutex_unlock(&counting);
	}
	return answer;
}

/*
 * Submits one request of `object` through `handle` and reads how it ended into
 * `ended`: as `what` names it, a lend, its write and its put, a get, or an
 * invalidate of the cache version VERSION alone; then
 * a wait, the read of the completion and one release. Under `later` the
 * request holds the write that replaces the object: a put writes the later
 * bytes at the version LATER, and a get is held to them. THE WORDS HOLD NO
 * REQUEST LOGIC: the request driver behind the handle decides each outcome. A
 * request that did not start, by a table with no free entry or an owner that
 * is unavailable, is submitted again while that leaves time ahead of
 * `deadline_us`. Where `ahead` is set, the rows are read into it ahead of each
 * submit, so it holds the reading ahead of the submit that was sent.
 */
static void settled(kestrike_handle_token handle, struct object object, int what, int later,
		    uint64_t deadline_us, struct ended *ended, struct rows *ahead)
{
	/* The bytes of a put, which the service's one thread alone makes. */
	static uint8_t bytes[METADATA + BODY_CAP];
	uint8_t key[KESTRIKE_OBJECT_KEY_LEN];
	uint64_t stream = keyed(object, key);
	uint64_t written = later ? behind(stream, METADATA + object.body) : stream;
	uint32_t at;

	for (at = 0; what == REQUEST_PUT && at < METADATA + object.body; at++)
		bytes[at] = generated(&written);
	do {
		kestrike_submit_result submitted;
		kestrike_taken taken;
		uint64_t now_us;
		int32_t answer;

		memset(ended, 0, sizeof *ended);
		strcpy(ended->digest, "-");
		answer = kestrike_now_us(handle, &now_us);
		if (ahead != NULL)
			rowed(handle, ahead);
		if (answer == KESTRIKE_OK && what == REQUEST_PUT)
			answer = lent_put(handle, key, bytes, object.body, later ? LATER : VERSION,
					  deadline_us, &submitted);
		else if (answer == KESTRIKE_OK && what == REQUEST_PURGE)
			answer = kestrike_invalidate(handle, key, VERSION, VERSION, now_us,
						     deadline_us, &submitted);
		else if (answer == KESTRIKE_OK)
			answer = kestrike_get(handle, key, now_us, deadline_us, &submitted);
		if (answer != KESTRIKE_OK)
			return;
		if (submitted.ticket_present != KESTRIKE_PRESENT) {
			ended->cause = submitted.cause;
		} else if (waited(handle, submitted.ticket, &taken) != KESTRIKE_OK) {
			/* A wait with no answer left its entry: cancelled, and released if kept. */
			(void)kestrike_cancel(handle, submitted.ticket, &at);
			(void)kestrike_completion_release(handle, submitted.ticket);
			return;
		} else if (taken.state != KESTRIKE_TAKEN_DONE) {
			return;
		} else {
			completed(&taken.completion, object, stream, later, ended);
			/* A completion the library did not release reads as none, as a request with no completion. */
			if (kestrike_completion_release(handle, submitted.ticket) != KESTRIKE_OK)
				*ended = (struct ended){ .digest = "-" };
		}
	} while ((ended->cause == KESTRIKE_CAUSE_BUSY ||
		  ended->outcome == KESTRIKE_OUTCOME_OWNER_UNAVAILABLE) &&
		 again(handle, deadline_us, AGAIN_US));
}

/*
 * A line of the channel, or a part of one, as it grows: `over` once it would
 * pass a frame with its line feed, which the text has room for.
 */
struct line {
	char text[FRAME + 1];
	size_t length;
	int over;
};

static void add(struct line *line, const char *format, ...)
{
	size_t room = FRAME - line->length;
	va_list words;
	int count;

	va_start(words, format);
	count = vsnprintf(line->text + line->length, room, format, words);
	va_end(words);
	if (count < 0 || (size_t)count >= room)
		line->over = 1;
	else
		line->length += (size_t)count;
}

/*
 * The closed table of a request line: the words a step takes beside its name,
 * each with the most its number reads, and the eight steps, each with its words
 * as bits. A line is its step and then each of that step's words once, in any
 * order, with its value, a space apart, as the asking word's command line gave
 * them. One word reads no number and can be left out: `--ended`, which takes
 * `killed` alone and tells the step `get` that the earlier owner was killed.
 */
enum { SEED, CYCLE, PLACE, THREADS, GETS, LIMIT_MS, ENDED, ASKS };
static const struct {
	const char *name;
	uint64_t most;
} ASK[ASKS] = {
	[SEED] = { "--seed", UINT32_MAX },
	[CYCLE] = { "--cycle", UINT32_MAX },
	[PLACE] = { "--place", PUT_LAST - PUT_FIRST },
	[THREADS] = { "--threads", ENTRIES },
	[GETS] = { "--gets", UINT32_MAX },
	[LIMIT_MS] = { "--limit-ms", UINT64_MAX },
	[ENDED] = { "--ended", 1 },
};
enum { FILL_SET, PUT_ONE, REPLACE, PURGE_REPLACE, GET_ALL, MISS, CONCURRENT_GETS, STATUS, STEPS };
static const struct {
	const char *name;
	unsigned words;
} STEP[STEPS] = {
	[FILL_SET] = { "fill", 1 << SEED | 1 << LIMIT_MS },
	[PUT_ONE] = { "put", 1 << SEED | 1 << CYCLE | 1 << PLACE | 1 << LIMIT_MS },
	[REPLACE] = { "replace", 1 << SEED | 1 << CYCLE | 1 << PLACE | 1 << LIMIT_MS },
	[PURGE_REPLACE] = { "purge-replace", 1 << SEED | 1 << CYCLE | 1 << PLACE | 1 << LIMIT_MS },
	[GET_ALL] = { "get", 1 << SEED | 1 << LIMIT_MS | 1 << ENDED },
	[MISS] = { "miss", 1 << SEED | 1 << LIMIT_MS },
	[CONCURRENT_GETS] = { "concurrent-gets",
			      1 << SEED | 1 << THREADS | 1 << GETS | 1 << LIMIT_MS },
	[STATUS] = { "status", 0 },
};

/*
 * Reads `line`, a request's line, which it cuts in place: the step's place in
 * the table with its words' numbers in `value`, or -1 for a line the table
 * refuses: a step or a word outside the table, a word of another step, a word
 * given twice, left out or with no value, or a number outside its range. The
 * threaded step takes two threads or more, since one thread's gets show
 * nothing of gets under way at one time, and no fewer gets than threads, and
 * a limit is above zero. The word `--ended` reads as 1 where it stands with
 * `killed` and as 0 where it was left out; any other value of it is refused.
 */
static int asked(char *line, uint64_t *value)
{
	char *name = line, *rest = strchr(line, ' ');
	const char *text[ASKS] = { 0 };
	int step = 0, word;

	if (rest != NULL)
		*rest++ = '\0';
	while (step < STEPS && strcmp(name, STEP[step].name) != 0)
		step++;
	if (step == STEPS)
		return -1;
	while (rest != NULL) {
		char *given = strchr(rest, ' ');

		name = rest;
		if (given == NULL)
			return -1;
		*given++ = '\0';
		rest = strchr(given, ' ');
		if (rest != NULL)
			*rest++ = '\0';
		for (word = 0; word < ASKS; word++)
			if (strcmp(name, ASK[word].name) == 0)
				break;
		if (word == ASKS || !(STEP[step].words >> word & 1) || text[word] != NULL)
			return -1;
		text[word] = given;
	}
	for (word = 0; word < ASKS; word++) {
		if (!(STEP[step].words >> word & 1))
			continue;
		if (word == ENDED && (text[word] == NULL || strcmp(text[word], "killed") == 0))
			value[word] = text[word] != NULL;
		else if (word == ENDED || text[word] == NULL ||
			 !number(text[word], ASK[word].most, &value[word]))
			return -1;
	}
	if (((STEP[step].words >> LIMIT_MS & 1) && value[LIMIT_MS] == 0) ||
	    (step == CONCURRENT_GETS && (value[THREADS] < TOGETHER || value[GETS] < value[THREADS])))
		return -1;
	return step;
}

/*
 * What a served start keeps of the steps it answered, by the facts' keys in
 * their byte order: each step's fact as its last run left it, a start's puts
 * in one fact, with each replace of a key behind the put it names, the count
 * `replaced` of what the last `get` returned of the replaced keys, and the
 * two facts an owner change is read from, `first_hit_us`
 * and `session`. A fact that would pass a frame is kept as `over`, and every
 * line that would hold it is answered by the frame's code.
 */
enum { CONCURRENT, FILLED, FIRST_HIT, GOT, MISSED, PUTS, REPLACED, SESSION, FACTS };
static const char *const FACT[FACTS] = {
	"concurrent", "fill", "first_hit_us", "get", "miss", "put", "replaced", "session",
};
static struct line facts[FACTS];
/*
 * The objects this start's puts published, in their order. The puts' fact
 * holds at most 256 of them below a frame's length, 15 bytes or more each and
 * a comma between two; the put that takes the fact `over` stands here alone,
 * and no put runs behind it. A replace's entry stands in that fact too and
 * adds no object here.
 */
static struct object published[FRAME / 16 + 1];
static unsigned publishes;
/*
 * The keys a `replace` or a `purge-replace` of this start put at the later
 * version, each at the place among `published` of its object's first put:
 * `word` is 0 for a key that was not replaced and else the step that
 * replaced it, REPLACE or PURGE_REPLACE, and `puts` is the count of the puts
 * the start had published by then, which says on which side of an owner
 * change the replace stands.
 */
static struct {
	int word;
	unsigned puts;
} replaced[sizeof published / sizeof *published];
/* The facts a step has left so far, as bits: an empty fact is one too. */
static unsigned kept;

/*
 * The owner that published a put, as a status states it: the put's deciding
 * endpoint and, of that endpoint's active session, the owner boot nonce and
 * the tenure, its generation and then its epoch, which is the order tenures
 * stand in. Each says something only under its mark, and a status writes a
 * value that was not read as `-`.
 */
struct publisher {
	int endpoint_read, session_read;
	uint32_t endpoint, epoch;
	uint64_t generation;
	uint8_t nonce[16];
};

/*
 * What an owner change is read from: the last two puts the start published,
 * the later one last, each with the owner that published it, which the fact
 * `session` states; the place among `published` of the first object put from
 * the latest change the start saw on, or -1 while it saw none; and, under
 * `met`, the instant at which the service took the `put` that met that
 * change, which the next `get` takes and the next `put` clears.
 */
static struct {
	struct object object;
	struct publisher by;
} last[2];
static unsigned lasts;
static int changed = -1, met;
static uint64_t met_us;

/*
 * Whether the two rows hold one session: the same count of activating READYs
 * and the same active session, or none in both. The members of an absent
 * session read zero, so they compare as the presence member does.
 */
static int same_session(const kestrike_peer_row *was, const kestrike_peer_row *is)
{
	return was->activations == is->activations && was->active_present == is->active_present &&
	       was->shard == is->shard && was->tenure_generation == is->tenure_generation &&
	       was->tenure_epoch == is->tenure_epoch &&
	       memcmp(was->owner_nonce, is->owner_nonce, sizeof is->owner_nonce) == 0 &&
	       memcmp(was->tenure_host, is->tenure_host, sizeof is->tenure_host) == 0;
}

/*
 * The owner behind `ended`, a put that ended published: the endpoint whose
 * reply decided it and that endpoint's session, read ahead of the submit of
 * the request that published, in `ahead`, and behind its completion, in
 * `behind`. A turn writes the rows ahead of the terminals it decided, so the
 * row behind is of the completion's turn or of a later one, and a later one
 * can hold the session of a successor that published nothing of this put. So
 * the session is stated only where both readings hold a row of the endpoint
 * and the two hold one session, which is active.
 */
static struct publisher published_by(const struct ended *ended, const struct rows *ahead,
				     const struct rows *behind)
{
	struct publisher by = { .endpoint_read = ended->endpoint_read, .endpoint = ended->endpoint };
	const kestrike_peer_row *was, *is;

	if (!by.endpoint_read || (int64_t)by.endpoint >= ahead->count ||
	    (int64_t)by.endpoint >= behind->count)
		return by;
	was = &ahead->row[by.endpoint];
	is = &behind->row[by.endpoint];
	if (!same_session(was, is) || is->active_present != KESTRIKE_PRESENT)
		return by;
	by.session_read = 1;
	by.generation = is->tenure_generation;
	by.epoch = is->tenure_epoch;
	memcpy(by.nonce, is->owner_nonce, sizeof by.nonce);
	return by;
}

/*
 * The step `put`: puts `object` through `settled`, and rests REST_US and
 * puts it again, the same key, version and bytes, behind each attempt that
 * ended otherwise than published, stopped or contained and behind each
 * attempt that ended published under a session that `published_by` did not
 * read, where `again` gives leave. The steps `replace` and `purge-replace`
 * put through this loop as well: under `later` each attempt holds the write
 * that replaces the object. THE WORDS HOLD NO REQUEST LOGIC: a runtime
 * that stopped or was contained takes no further request; behind every
 * other ending this program, the library's caller, decides on a new write,
 * and the library sends no put again.
 *
 * The step returns at once behind an attempt that ended published with its
 * session read, behind one that ended stopped or contained, and behind a
 * request with no completion, as a submit the table refused for another
 * cause than a full table. Behind every other attempt `again` reads the
 * clock ahead of the rest and behind it, and the step returns unless both
 * reads leave time ahead of `deadline_us`. The deadline so bounds the submit
 * of each further attempt; nothing here bounds the time at which the step
 * returns.
 *
 * A put that is kept with no session read shows its start no owner change
 * at its endpoint (`keep`), and the step `get` behind an owner that was
 * started again cold there then fails on that owner's misses. So the step
 * puts the object again until one attempt holds one session at both of its
 * reads, and states the endpoint that decided that attempt and the session
 * of its row. The start sees a change there only against a put before it
 * whose session was read and differs. The further attempt is a new write of
 * the same object by the exercise's one writer, and it need not publish.
 *
 * Returns the ending of the last attempt that ended published, where one
 * did, with that attempt's owner in `by`, and else the last attempt's
 * ending: an attempt that published stands ahead of each later one that did
 * not, one that ended stopped or contained among them. The owner in `by`
 * holds no session where the step ended ahead of an attempt that published
 * with one session at both reads. Counts the attempts, each one call of
 * `settled`, in `attempts`, which stands at UINT32_MAX from that count on,
 * and leaves in `refused` the owner's status of the latest attempt that
 * ended failed with one, or -1 where none did; the step states it beside no
 * put that published.
 */
static struct ended put_again(kestrike_handle_token handle, struct object object, int later,
			      uint64_t deadline_us, struct publisher *by, uint32_t *attempts,
			      int *refused)
{
	struct rows ahead, behind;
	/* The latest attempt that ended published, under a session that was not read. */
	struct ended ended, published = { 0 };

	*attempts = 0;
	*refused = -1;
	for (;;) {
		*attempts += *attempts < UINT32_MAX;
		settled(handle, object, REQUEST_PUT, later, deadline_us, &ended, &ahead);
		if (ended.outcome == KESTRIKE_OUTCOME_PUBLISHED) {
			rowed(handle, &behind);
			*by = published_by(&ended, &ahead, &behind);
			if (by->session_read)
				return ended;
			published = ended;
		}
		if (ended.outcome == KESTRIKE_OUTCOME_FAILED && ended.status_read)
			*refused = ended.status;
		if (ended.outcome == 0 || ended.outcome == KESTRIKE_OUTCOME_STOPPED ||
		    ended.outcome == KESTRIKE_OUTCOME_CONTAINED ||
		    !again(handle, deadline_us, REST_US))
			return published.outcome == KESTRIKE_OUTCOME_PUBLISHED ? published : ended;
	}
}

/*
 * Whether `by`, the owner that published a put, shows an owner change against
 * `was`, the owner that published the put ahead of it: two endpoints that
 * were both read and differ, whatever was read of their sessions, or two
 * sessions that were both read and differ in owner boot nonce or tenure. A
 * restart whose session was not read stays unseen: its endpoint does not
 * differ.
 */
static int moved(const struct publisher *was, const struct publisher *by)
{
	return (was->endpoint_read && by->endpoint_read && was->endpoint != by->endpoint) ||
	       (was->session_read && by->session_read &&
		(was->generation != by->generation || was->epoch != by->epoch ||
		 memcmp(was->nonce, by->nonce, sizeof by->nonce) != 0));
}

/*
 * Keeps `object`, which a put of this start published at `by`, the put's step
 * taken at `took_us`: the object joins the published ones and the last two
 * puts the fact `session` states. Where `by` shows an owner change against
 * the owner that published the put before it (`moved`), this object is the
 * first put from an owner change on, and the time to the first hit counts
 * from `took_us`.
 */
static void keep(struct object object, const struct publisher *by, uint64_t took_us)
{
	const struct publisher *was = lasts > 0 ? &last[lasts - 1].by : NULL;
	unsigned at, byte;

	if (was != NULL && moved(was, by)) {
		changed = (int)publishes;
		met_us = took_us;
		met = 1;
	}
	published[publishes++] = object;
	if (lasts == 2)
		last[0] = last[--lasts];
	last[lasts].object = object;
	last[lasts++].by = *by;

	facts[SESSION] = (struct line){ 0 };
	for (at = 0; at < lasts; at++) {
		const struct publisher *owner = &last[at].by;

		add(&facts[SESSION], "%s%u.%" PRIu32 ":", at > 0 ? "," : "", last[at].object.number,
		    last[at].object.generation);
		if (owner->endpoint_read)
			add(&facts[SESSION], "%" PRIu32, owner->endpoint);
		else
			add(&facts[SESSION], "-");
		if (!owner->session_read) {
			add(&facts[SESSION], ":-:-");
			continue;
		}
		add(&facts[SESSION], ":");
		for (byte = 0; byte < sizeof owner->nonce; byte++)
			add(&facts[SESSION], "%02x", (unsigned)owner->nonce[byte]);
		add(&facts[SESSION], ":%" PRIu64 ".%" PRIu32, owner->generation, owner->epoch);
	}
	kept |= 1u << SESSION;
}

/*
 * Whether a get at `place` of the step `get`'s walk, the fill set and then
 * the published objects, may end missing: the start saw an owner change, and
 * the place is the fill set's, or a published object's that was put at no
 * place from that change on. A cold owner misses what an earlier tenure held
 * alone: an object put from the change on, also one that was put ahead of it
 * as well, is one it holds, so its get returns the bytes at each place the
 * object stands.
 */
static int missable(unsigned place)
{
	const struct object *put;
	unsigned later;

	if (changed < 0 || place < 4)
		return changed >= 0;
	put = &published[place - 4];
	for (later = (unsigned)changed; later < publishes; later++)
		if (published[later].number == put->number &&
		    published[later].generation == put->generation)
			return 0;
	return 1;
}

/*
 * The place among `published` of the first put of `object`, or -1 for an
 * object that no put of this start published.
 */
static int placed(struct object object)
{
	unsigned at;

	for (at = 0; at < publishes; at++)
		if (published[at].number == object.number &&
		    published[at].generation == object.generation)
			return (int)at;
	return -1;
}

/*
 * Whether a get at `place` of the walk may read what a cold owner gives
 * behind the owner change the start saw: `missable` names the place, and a
 * replace of its key stood ahead of that change as well. A key that was put
 * at the later version from the change on is one the owner behind the change
 * published, so its get returns those bytes. The walk reads a replaced key at
 * the place of its first put alone, which is where `replaced` marks it.
 */
static int cold(unsigned place)
{
	return missable(place) && (place < 4 || replaced[place - 4].word == 0 ||
				   replaced[place - 4].puts <= (unsigned)changed);
}

/* The instant `limit_ms` from now on the runtime's clock: a step's deadline. */
static uint64_t deadline(kestrike_handle_token handle, uint64_t limit_ms)
{
	uint64_t limit_us = limit_ms > UINT64_MAX / 1000 ? UINT64_MAX : limit_ms * 1000;
	uint64_t now_us = 0;

	/* A clock that does not answer gives the instant 0, which has passed. */
	if (kestrike_now_us(handle, &now_us) != KESTRIKE_OK)
		return 0;
	return now_us > UINT64_MAX - limit_us ? UINT64_MAX : now_us + limit_us;
}

/*
 * Adds the fact of `object`'s request, which ended as `ended`, to `text` and
 * its time to `us`, each behind a comma where the line holds one already. A
 * get's fact holds its digest, under `digest`; a put's and a miss's hold
 * none.
 */
static void noted(struct object object, const struct ended *ended, int digest,
		  struct line *text, struct line *us)
{
	char fact[READING];

	stated(object, ended, digest, fact);
	add(text, "%s%s", text->length > 0 ? "," : "", fact);
	add(us, "%s%" PRIu64, us->length > 0 ? "," : "", ended->us);
}

/*
 * Runs one request of `object` for `step`, a put for the fill and else a get,
 * and notes its fact and its time in `text` and `us`. Under `later` a get of
 * the step `get` is held to the write that replaced the object, and its fact
 * then ends in the name of what it returned: `:later` for the later bytes,
 * `:earlier` for those of the key's first write and `:missing` for a get
 * that ended missing, and in no name for any other ending and for other
 * bytes.
 */
static struct ended ran(kestrike_handle_token handle, struct object object, int step, int later,
			uint64_t deadline_us, struct line *text, struct line *us)
{
	struct ended ended;

	settled(handle, object, step == FILL_SET ? REQUEST_PUT : REQUEST_GET, later, deadline_us,
		&ended, NULL);
	noted(object, &ended, step == GET_ALL, text, us);
	if (later)
		add(text, "%s",
		    ended.exact ? ":later" :
		    ended.earlier ? ":earlier" :
		    ended.outcome == KESTRIKE_OUTCOME_MISSING ? ":missing" : "");
	return ended;
}

/*
 * Keeps a step's fact and forms its reply: `ok` and its pairs where the step
 * passed, which a null `failed` says, else `failed`, the code `check:` with
 * the name `failed`, and the pairs: the fact and the times. A start's puts
 * join in one fact, a comma apart; every other fact is as its last run left
 * it.
 */
static void answered(struct line *reply, const char *failed, int fact, const struct line *text,
		     const struct line *us)
{
	if (fact == PUTS)
		add(&facts[PUTS], "%s%s", facts[PUTS].length > 0 ? "," : "", text->text);
	else
		facts[fact] = *text;
	kept |= 1u << fact;
	if (failed == NULL)
		add(reply, "ok");
	else
		add(reply, "failed code=check:%s", failed);
	add(reply, " %s=%s us=%s", FACT[fact], text->text, us->text);
	reply->over |= text->over | us->over;
}

/*
 * The tally of the step `concurrent-gets`, which its threads share under
 * `tallying`, a lock that stands for the process's life outside what a step
 * resets: the step's words, the count of the gets that returned their object's
 * exact bytes, and each distinct reading in byte order with the gets that gave
 * it. A reading with no digest is one of 17 for each object of the fill set,
 * and every other holds 64 digits, so a tally of more than READINGS readings
 * fits no frame and is kept as `over`.
 */
#define READINGS 128
static pthread_mutex_t tallying = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t gathering = PTHREAD_COND_INITIALIZER;
static struct tally {
	kestrike_handle_token handle;
	uint64_t deadline_us;
	uint32_t seed, threads, gets, exact, readings;
	/*
	 * The threads that stand at the step's gate, and how many started, -1
	 * until the last thread was made.
	 */
	uint32_t arrived;
	int started;
	int over;
	struct {
		char fact[READING];
		uint32_t count;
	} reading[READINGS];
} tally;

/* One thread of the step: its number among the step's threads. */
struct worker {
	pthread_t thread;
	uint32_t number;
	int started;
};

/*
 * The gate of the step: a thread stands here ahead of its first get until
 * each thread that started stands here too, so the threads' first gets are
 * submitted together. Only threads that started are waited for, which the
 * step counts behind the making of its last thread, so a thread the system
 * refused holds nobody; and the step's deadline ends the wait, which is
 * looked at each millisecond of the host's clock.
 */
static void gathered(void)
{
	uint64_t now_us;

	pthread_mutex_lock(&tallying);
	tally.arrived++;
	pthread_cond_broadcast(&gathering);
	while ((tally.started < 0 || tally.arrived < (uint32_t)tally.started) &&
	       kestrike_now_us(tally.handle, &now_us) == KESTRIKE_OK &&
	       now_us < tally.deadline_us) {
		struct timespec turn;

		clock_gettime(CLOCK_REALTIME, &turn);
		turn.tv_nsec += 1000000;
		turn.tv_sec += turn.tv_nsec / 1000000000;
		turn.tv_nsec %= 1000000000;
		(void)pthread_cond_timedwait(&gathering, &tallying, &turn);
	}
	pthread_mutex_unlock(&tallying);
}

/*
 * Thread `number` makes the gets `number`, `number + threads` and so on below
 * `gets`, and get `g` reads object `g` modulo the fill set, each with a copy
 * of the handle's token: its own get, wait, read and release. It stands at
 * the step's gate ahead of its first get. A thread makes
 * no get at or behind the step's deadline.
 */
static void *worked(void *given)
{
	struct worker *worker = given;
	uint64_t get, now_us;

	threaded = 1;
	gathered();
	for (get = worker->number; get < tally.gets; get += tally.threads) {
		struct object object = filled(tally.seed, (unsigned)(get % 4));
		struct ended ended;
		char fact[READING];
		uint32_t at = 0;

		if (kestrike_now_us(tally.handle, &now_us) != KESTRIKE_OK ||
		    now_us >= tally.deadline_us)
			break;
		settled(tally.handle, object, REQUEST_GET, 0, tally.deadline_us, &ended, NULL);
		stated(object, &ended, 1, fact);
		pthread_mutex_lock(&tallying);
		tally.exact += (uint32_t)ended.exact;
		while (at < tally.readings && strcmp(tally.reading[at].fact, fact) < 0)
			at++;
		if (at < tally.readings && strcmp(tally.reading[at].fact, fact) == 0) {
			tally.reading[at].count++;
		} else if (tally.readings == READINGS) {
			tally.over = 1;
		} else {
			memmove(&tally.reading[at + 1], &tally.reading[at],
				(tally.readings - at) * sizeof *tally.reading);
			strcpy(tally.reading[at].fact, fact);
			tally.reading[at].count = 1;
			tally.readings++;
		}
		pthread_mutex_unlock(&tallying);
	}
	return NULL;
}

/* The microseconds since `began` on the monotonic clock. */
static int64_t since(const struct timespec *began)
{
	struct timespec now;

	clock_gettime(CLOCK_MONOTONIC, &now);
	return (int64_t)(now.tv_sec - began->tv_sec) * 1000000 +
	       (now.tv_nsec - began->tv_nsec) / 1000;
}

/*
 * The step `concurrent-gets`: `gets` gets of the fill set of `seed` from
 * `threads` threads, which stand at one gate ahead of their first gets. The
 * fact holds the two counts, then each reading with its count, and then, as
 * `atonce`, the most gets that were under way at one time, as `waited`
 * counts them. The step passes where every get returned its object's
 * exact bytes and two gets or more were under way at one time. A thread the
 * system refuses makes no get, so the step then fails by
 * its count, and the threads that started are joined ahead of the reply, each
 * waited for through its own gets' completions. Its `us` runs from ahead of
 * the first thread's making to the last join, the tally's setup outside it.
 */
static void concurrent(kestrike_handle_token handle, const uint64_t *value, uint64_t deadline_us,
		       struct line *text, struct line *us, struct line *reply)
{
	struct worker worker[ENTRIES];
	struct timespec began;
	uint32_t at;
	int started = 0;

	memset(&tally, 0, sizeof tally);
	tally.handle = handle;
	tally.deadline_us = deadline_us;
	tally.seed = (uint32_t)value[SEED];
	tally.threads = (uint32_t)value[THREADS];
	tally.gets = (uint32_t)value[GETS];
	tally.started = -1;
	under_way = most_under_way = 0;
	clock_gettime(CLOCK_MONOTONIC, &began);
	for (at = 0; at < tally.threads; at++) {
		worker[at].number = at;
		worker[at].started =
			pthread_create(&worker[at].thread, NULL, worked, &worker[at]) == 0;
		started += worker[at].started;
	}
	/* The gate waits for the threads that started, and for no other. */
	pthread_mutex_lock(&tallying);
	tally.started = started;
	pthread_cond_broadcast(&gathering);
	pthread_mutex_unlock(&tallying);
	for (at = 0; at < tally.threads; at++)
		if (worker[at].started)
			pthread_join(worker[at].thread, NULL);
	add(us, "%" PRId64, since(&began));

	text->over = tally.over;
	add(text, "%" PRIu32 "/%" PRIu32 ";", tally.threads, tally.gets);
	for (at = 0; at < tally.readings; at++)
		add(text, "%s%s:%" PRIu32, at > 0 ? "," : "", tally.reading[at].fact,
		    tally.reading[at].count);
	add(text, ";atonce:%" PRIu32, most_under_way);
	answered(reply, tally.exact == tally.gets && most_under_way >= TOGETHER ? NULL : FACT[CONCURRENT],
		 CONCURRENT, text, us);
}

/*
 * Writes the fact `peers` into `text`, behind a space: the rows that
 * kestrike_counters_peers gives for `handle`, as `rowed` reads them. A row is
 * its members in the header's order, a colon apart, each a decimal number but
 * the two of 16 bytes, which are 32 hexadecimal digits, and the rows stand a
 * comma apart. A runtime whose polling thread has finished no turn holds no
 * row, and the fact is then empty. Returns 0, with `text` as it stood, where
 * the rows were not read.
 */
static int peered(kestrike_handle_token handle, struct line *text)
{
	struct rows rows;
	int at;

	rowed(handle, &rows);
	if (rows.count < 0)
		return 0;
	add(text, " peers=");
	for (at = 0; at < rows.count; at++) {
		const kestrike_peer_row *row = &rows.row[at];
		const uint8_t *wide[2] = { row->owner_nonce, row->tenure_host };
		unsigned member, byte;

		add(text,
		    "%s%" PRIu64 ":%" PRIu64 ":%" PRIu32 ":%" PRIu32 ":%" PRIu32 ":%" PRIu32 ":%" PRIu32
		    ":%" PRIu32 ":%" PRIu32 ":%" PRIu32,
		    at > 0 ? "," : "", row->activations, row->tenure_generation, row->slot,
		    row->admitted, row->fault_present, row->fault, row->state, row->active_present,
		    row->shard, row->tenure_epoch);
		for (member = 0; member < 2; member++) {
			add(text, ":");
			for (byte = 0; byte < 16; byte++)
				add(text, "%02x", (unsigned)wide[member][byte]);
		}
	}
	return 1;
}

/*
 * The steps `replace` and `purge-replace`, whichever `step` is, into `reply`:
 * puts the later bytes of `object` under its key at the version LATER, through
 * the loop of the step `put`; `purge-replace` first invalidates the key's
 * version VERSION, and puts only behind an acknowledged invalidate. The step
 * names an object that a `put` of this start published and that it has not
 * replaced: for any other it submits nothing and keeps nothing, and the
 * reply's code is `check:object`.
 *
 * The step passes where the purge, if one was asked, was acknowledged and the
 * put ended published at the owner of the put ahead of it. Its code names the
 * first of these that does not hold: `purge`, `replace`, or `owner` for a put
 * that another owner published than the start's last `put` (`moved`). The
 * step belongs ahead of an owner change: it feeds neither the fact `session`
 * nor the time to the first hit, so the reading of a change stays with the
 * step `put`, and a start that met one here would see none. Only a step that
 * passed replaces the key in the start's books.
 *
 * The reply's pair is the step's own: the object's name, the purge's ending
 * where one was asked, and the put's, `-` for a put that was not submitted
 * and `OwnerChanged` for one that ended published at another owner. The puts'
 * fact takes the same entry with the step's name behind the object's, so a
 * status states each write in its order. `us` holds the time of each request,
 * and `attempts` and `refused` are the put's, as the step `put` states them.
 */
static void replace(kestrike_handle_token handle, int step, struct object object,
		    uint64_t deadline_us, struct line *reply)
{
	struct line endings = { 0 }, us = { 0 };
	const char *failed = NULL;
	int first = placed(object), refused = -1, put_published = 0;
	uint32_t attempts = 0;
	struct publisher by;
	struct ended ended;

	if (first < 0 || replaced[first].word != 0) {
		add(reply, "failed code=check:object");
		return;
	}
	if (step == PURGE_REPLACE) {
		settled(handle, object, REQUEST_PURGE, 0, deadline_us, &ended, NULL);
		add(&endings, "%s:", ending(&ended));
		add(&us, "%" PRIu64, ended.us);
		if (ended.outcome != KESTRIKE_OUTCOME_ACKNOWLEDGED)
			failed = "purge";
	}
	if (failed == NULL) {
		ended = put_again(handle, object, 1, deadline_us, &by, &attempts, &refused);
		put_published = ended.outcome == KESTRIKE_OUTCOME_PUBLISHED;
		/* The object's put was kept, so a last put stands. */
		if (!put_published)
			failed = "replace";
		else if (moved(&last[lasts - 1].by, &by))
			failed = "owner";
		add(&endings, "%s", put_published && failed != NULL ? "OwnerChanged" : ending(&ended));
		add(&us, "%s%" PRIu64, us.length > 0 ? "," : "", ended.us);
	} else {
		add(&endings, "-");
	}
	if (failed == NULL) {
		replaced[first].word = step;
		replaced[first].puts = publishes;
	}
	/* The object's put stands in the puts' fact, so this entry stands behind a comma. */
	add(&facts[PUTS], ",%u.%" PRIu32 ":%s:%s", object.number, object.generation,
	    STEP[step].name, endings.text);
	if (failed == NULL)
		add(reply, "ok");
	else
		add(reply, "failed code=check:%s", failed);
	add(reply, " %s=%u.%" PRIu32 ":%s us=%s attempts=%" PRIu32, STEP[step].name, object.number,
	    object.generation, endings.text, us.text, attempts);
	if (failed != NULL && !put_published && refused >= 0)
		add(reply, " refused=%d", refused);
}

/*
 * Answers `line`, a request's line, through `handle` into `reply`. WHAT A STEP
 * PASSES ON: a put passes only as published, a get only as complete with its
 * object's exact bytes, and a miss only as missing, which the owner decided.
 * One miss passes a `get`: once the start saw an owner change, an object
 * that `cold` names may read missing, since a cache's owner that starts
 * cold holds nothing an earlier tenure held. A replaced key stands once in
 * the walk, at the place of its first put, and its get is held to its later
 * bytes; its fact names what came back, and the step counts the names in the
 * fact `replaced`, three zeroes where no key was replaced. The first bytes of
 * a replaced key fail the step: with the code `check:purged` behind a purge,
 * under every word, since an acknowledged invalidate ends the service of its
 * version for good, and with `check:earlier` behind a replace, unless the
 * place is cold and the step was told that the earlier owner was killed.
 * The code of a failed `get` is the first of `get`, `purged` and `earlier`
 * that one of its gets gives. A
 * walk of gets starts no read at or behind the step's deadline, and a walk the
 * deadline cut fails its step. `status` answers the facts kept and, behind
 * them, the peers' rows, or the code `check:peers` where their read failed. A
 * line the table refuses reads the code
 * `check:words`, a put or a replace behind a puts' fact of a frame's length
 * the code `check:frame`, with nothing submitted, and so does every reply
 * that would pass a frame.
 */
static void answer(kestrike_handle_token handle, char *line, struct line *reply)
{
	struct line text = { 0 }, us = { 0 };
	uint64_t value[ASKS] = { 0 }, deadline_us, now_us, took_us = 0;
	int step = asked(line, value), passed = 1, refused;
	int writes = step == PUT_ONE || step == REPLACE || step == PURGE_REPLACE;
	uint32_t seed = (uint32_t)value[SEED], attempts;
	struct object object = { ABSENT, seed, 0 };
	struct publisher by;
	struct ended ended;
	unsigned at;

	memset(reply, 0, sizeof *reply);
	deadline_us = step < 0 ? 0 : deadline(handle, value[LIMIT_MS]);
	if (writes) {
		object.number = (uint8_t)(PUT_FIRST + value[PLACE]);
		object.generation = (uint32_t)(value[SEED] + value[CYCLE]);
		object.body = PUT;
	}
	if (step < 0) {
		add(reply, "failed code=check:words");
	} else if (step == FILL_SET) {
		for (at = 0; at < 4; at++)
			passed &= ran(handle, filled(seed, at), step, 0, deadline_us, &text, &us)
					  .outcome == KESTRIKE_OUTCOME_PUBLISHED;
		answered(reply, passed ? NULL : FACT[FILLED], FILLED, &text, &us);
	} else if (writes &&
		   (facts[PUTS].over || publishes == sizeof published / sizeof *published)) {
		reply->over = 1;
	} else if (step == REPLACE || step == PURGE_REPLACE) {
		replace(handle, step, object, deadline_us, reply);
	} else if (step == PUT_ONE && placed(object) >= 0 && replaced[placed(object)].word != 0) {
		/*
		 * A key that a step replaced takes its first bytes no second time:
		 * the owner publishes a put whatever version the key's object
		 * carries, and a get behind it would read a right owner's answer
		 * as an earlier publication.
		 */
		add(reply, "failed code=check:object");
	} else if (step == PUT_ONE) {
		/*
		 * The step's own instant, ahead of its first submit: where its put
		 * meets an owner change, the time to the first hit counts from
		 * here. A first hit is of the `get` behind the put that met a
		 * change, and this put is a later one.
		 */
		(void)kestrike_now_us(handle, &took_us);
		kept &= ~(1u << FIRST_HIT);
		met = 0;
		ended = put_again(handle, object, 0, deadline_us, &by, &attempts, &refused);
		passed = ended.outcome == KESTRIKE_OUTCOME_PUBLISHED;
		if (passed)
			keep(object, &by, took_us);
		noted(object, &ended, 0, &text, &us);
		answered(reply, passed ? NULL : FACT[PUTS], PUTS, &text, &us);
		add(reply, " attempts=%" PRIu32, attempts);
		/* The owner's status of the latest attempt that ended failed with one, which the put fact does not hold. */
		if (!passed && refused >= 0)
			add(reply, " refused=%d", refused);
	} else if (step == GET_ALL) {
		unsigned later = 0, earlier = 0, missing = 0;
		int purged = 0, stale = 0;

		for (at = 0; at < 4 + publishes; at++) {
			/* A replaced key stands once in the walk, at the place of its first put. */
			int first = at < 4 ? -1 : placed(published[at - 4]);
			int twice = first >= 0 && replaced[first].word != 0;

			if (twice && (unsigned)first != at - 4)
				continue;
			if (kestrike_now_us(handle, &now_us) != KESTRIKE_OK || now_us >= deadline_us)
				break;
			object = at < 4 ? filled(seed, at) : published[at - 4];
			ended = ran(handle, object, step, twice, deadline_us, &text, &us);
			if (twice) {
				later += (unsigned)ended.exact;
				earlier += (unsigned)ended.earlier;
				missing += ended.outcome == KESTRIKE_OUTCOME_MISSING;
			}
			/* WHAT A STEP PASSES ON, for this place: the fact its get does not hold. */
			if (ended.earlier && replaced[first].word == PURGE_REPLACE)
				purged = 1;
			else if (ended.earlier && (!cold(at) || !value[ENDED]))
				stale = 1;
			else if (!ended.earlier && !ended.exact &&
				 !(ended.outcome == KESTRIKE_OUTCOME_MISSING && cold(at)))
				passed = 0;
			/*
			 * The time to the first hit behind an owner change: from the
			 * `put` that met the change to the end of this step's first
			 * complete get.
			 */
			if (met && ended.outcome == KESTRIKE_OUTCOME_COMPLETE) {
				facts[FIRST_HIT] = (struct line){ 0 };
				add(&facts[FIRST_HIT], "%" PRIu64,
				    ended.end_us > met_us ? ended.end_us - met_us : 0);
				kept |= 1u << FIRST_HIT;
				met = 0;
			}
		}
		/* The step takes the put's instant, with a complete get or none. */
		met = 0;
		passed &= at == 4 + publishes;
		facts[REPLACED] = (struct line){ 0 };
		add(&facts[REPLACED], "later:%u,earlier:%u,missing:%u", later, earlier, missing);
		kept |= 1u << REPLACED;
		answered(reply, !passed ? FACT[GOT] : purged ? "purged" : stale ? "earlier" : NULL,
			 GOT, &text, &us);
		add(reply, " replaced=%s", facts[REPLACED].text);
	} else if (step == MISS) {
		passed = ran(handle, object, step, 0, deadline_us, &text, &us).outcome ==
			 KESTRIKE_OUTCOME_MISSING;
		answered(reply, passed ? NULL : FACT[MISSED], MISSED, &text, &us);
	} else if (step == CONCURRENT_GETS) {
		concurrent(handle, value, deadline_us, &text, &us, reply);
	} else if (!peered(handle, &text)) {
		add(reply, "failed code=check:peers");
	} else {
		add(reply, "ok");
		for (at = 0; at < FACTS; at++) {
			if (!(kept >> at & 1))
				continue;
			add(reply, " %s=%s", FACT[at], facts[at].text);
			reply->over |= facts[at].over;
		}
		add(reply, "%s", text.text);
		reply->over |= text.over;
	}
	if (reply->over)
		strcpy(reply->text, "failed code=check:frame");
}

/* Set by the handler of SIGTERM and of SIGINT, on any thread: the stop was asked. */
static atomic_int stopping;

static void stop_asked(int signal)
{
	(void)signal;
	stopping = 1;
}

/*
 * Sends the `count` bytes at `bytes` to `asker`, the whole of them inside
 * TOLD_MS: it tracks the bytes sent and waits for room for what is left of
 * that time. A reply its asker did not take is the asker's to miss.
 */
static void told(int asker, const char *bytes, size_t count)
{
	struct pollfd room = { asker, POLLOUT, 0 };
	struct timespec began;
	int64_t left = TOLD_MS;

	clock_gettime(CLOCK_MONOTONIC, &began);
	while (count > 0 && left > 0) {
		ssize_t sent = send(asker, bytes, count, MSG_DONTWAIT | MSG_NOSIGNAL);

		if (sent < 0 && errno != EAGAIN && errno != EINTR)
			return;
		if (sent < 0)
			(void)poll(&room, 1, (int)left);
		bytes += sent < 0 ? 0 : sent;
		count -= sent < 0 ? 0 : (size_t)sent;
		left = TOLD_MS - since(&began) / 1000;
	}
}

/*
 * ONE LINE EACH WAY: answers the requests that reach `listener` through
 * `handle`, one connection at a time on the calling thread, until the stop is
 * asked; returns 0 then, and -1 where the listener failed: a wait on it or an
 * accept that fails otherwise than by a signal or by a connection lost ahead
 * of it. A connection has TOLD_MS from its accept for its whole line, at most
 * a frame with its line feed, and one that sends none gets no reply. A stop
 * that came while a line arrived is taken ahead of that line's step, a step
 * whose asker closed its end ahead of it is not run, and a step under way
 * runs to its end ahead of the next look at the stop. A reply has TOLD_MS of
 * its own.
 */
static int service(int listener, kestrike_handle_token handle)
{
	static struct line reply;
	char line[FRAME + 1];

	while (!stopping) {
		struct pollfd waiting = { listener, POLLIN, 0 };
		struct timespec began;
		size_t length = 0;
		char *end = NULL;
		int asker = poll(&waiting, 1, TURN_MS);

		if (asker < 0 && errno != EINTR)
			return -1;
		if (asker <= 0)
			continue;
		asker = accept4(listener, NULL, NULL, SOCK_CLOEXEC);
		if (asker < 0 && errno != EAGAIN && errno != EINTR && errno != ECONNABORTED)
			return -1;
		if (asker < 0)
			continue;
		clock_gettime(CLOCK_MONOTONIC, &began);
		waiting.fd = asker;
		while (end == NULL && length < FRAME && !stopping) {
			int64_t left = TOLD_MS - since(&began) / 1000;
			ssize_t count = -1;

			if (left > 0 && poll(&waiting, 1, (int)left) > 0)
				count = recv(asker, line + length, FRAME - length, MSG_DONTWAIT);
			if (count <= 0)
				break;
			length += (size_t)count;
			end = memchr(line, '\n', length);
		}
		/* The asker of a whole line still waits; a NUL byte's line names no step. */
		if (end != NULL && recv(asker, line + FRAME, 1, MSG_DONTWAIT | MSG_PEEK) != 0 &&
		    !stopping) {
			*end = '\0';
			if (strlen(line) != (size_t)(end - line))
				line[0] = '\0';
			answer(handle, line, &reply);
			strcat(reply.text, "\n");
			told(asker, reply.text, strlen(reply.text));
		}
		close(asker);
	}
	return 0;
}

/*
 * Writes into `text` the host's free hugepages of `kilobytes` each, as a
 * record spells a count, `<size>kB:<pages>`, or `unread`. Returns the pages,
 * or -1 for a count the host did not show.
 */
static int64_t counted(uint64_t kilobytes, char *text)
{
	char path[80];
	uint64_t pages = 0;
	FILE *file;
	int read;

	snprintf(path, sizeof path,
		 "/sys/kernel/mm/hugepages/hugepages-%" PRIu64 "kB/free_hugepages", kilobytes);
	file = fopen(path, "r");
	read = file != NULL && fscanf(file, "%" SCNu64, &pages) == 1 && pages <= INT64_MAX;
	if (file != NULL)
		fclose(file);
	if (read)
		sprintf(text, "%" PRIu64 "kB:%" PRIu64, kilobytes, pages);
	else
		strcpy(text, "unread");
	return read ? (int64_t)pages : -1;
}

/* The most bytes a record holds, and the most of one of its counts. */
#define RECORD 512
#define COUNT 48

/*
 * Turns `pairs`, a record's pairs a space apart, into the record's lines in
 * place, one pair a line, in a text of one byte more. Returns their length.
 */
static size_t lined(char *pairs)
{
	size_t length = strlen(pairs), at;

	for (at = 0; at < length; at++)
		if (pairs[at] == ' ')
			pairs[at] = '\n';
	strcpy(pairs + length, "\n");
	return length + 1;
}

/*
 * Publishes `pairs`, a record's pairs a space apart, as the entry `name` of
 * the state directory `state`, one pair a line: staged under one name of this
 * program's own, an entry removed and then made anew so that no entry another
 * left there is written through, synced and renamed, and the directory
 * synced. Returns whether the record stands: a staged entry is not left
 * behind a failure, nor a record whose directory did not sync.
 */
static int recorded(int state, const char *name, const char *pairs)
{
	static const char staged[] = "c_client.tmp";
	char text[RECORD + 1];
	size_t length;
	int file, written;

	strcpy(text, pairs);
	length = lined(text);
	if (unlinkat(state, staged, 0) != 0 && errno != ENOENT)
		return 0;
	file = openat(state, staged, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600);
	if (file < 0)
		return 0;
	written = write(file, text, length) == (ssize_t)length && fsync(file) == 0;
	written = close(file) == 0 && written && renameat(state, staged, state, name) == 0;
	if (written && fsync(state) == 0)
		return 1;
	(void)unlinkat(state, written ? name : staged, 0);
	return 0;
}

/*
 * Tells the service manager that the unit is ready, where NOTIFY_SOCKET names
 * its socket: an absolute path, or `@` and a name of the abstract namespace.
 * The datagram has TOLD_MS to leave, one deadline across every send: one that
 * a full queue or a signal turned back goes again a turn later, so a stop
 * that lands inside it leaves ready reported. Returns whether ready is
 * reported, which it is where the variable is unset.
 */
static int notified(void)
{
	struct sockaddr_un address = { AF_UNIX, { 0 } };
	const char *name = getenv("NOTIFY_SOCKET");
	size_t length = name == NULL ? 0 : strlen(name);
	struct timespec began;
	ssize_t sent = -1;
	int datagram;

	if (name == NULL)
		return 1;
	if ((name[0] != '/' && (name[0] != '@' || length < 2)) ||
	    length > sizeof address.sun_path - (name[0] == '/'))
		return 0;
	memcpy(address.sun_path, name, length);
	if (name[0] == '@')
		address.sun_path[0] = '\0';
	length += offsetof(struct sockaddr_un, sun_path);
	datagram = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	if (datagram < 0)
		return 0;
	clock_gettime(CLOCK_MONOTONIC, &began);
	do
		sent = sendto(datagram, "READY=1", 7, MSG_DONTWAIT | MSG_NOSIGNAL,
			      (const struct sockaddr *)&address, (socklen_t)length);
	while (sent < 0 && (errno == EINTR || errno == EAGAIN) &&
	       since(&began) < TOLD_MS * 1000 && poll(NULL, 0, TURN_MS) <= 0);
	close(datagram);
	return sent == 7;
}

/*
 * Writes the line `name` with `pairs` to standard output and returns whether
 * the line went out inside TOLD_MS. One deadline, from a read of the
 * monotonic clock where the call is entered, spans the wait for room, the
 * write and the flush, which run with the stream's flags as they stand. A
 * stream that shows no room in that time gets no line, and holds no start and
 * no stop back. A LATE LINE IS NO DELIVERED LINE: one whose flush returned
 * behind the deadline reads as one that did not go out, though the stream
 * holds it, as where the stream filled from another writer behind the wait
 * for room. A write or a flush that does not return is not bounded here: the
 * call lasts until the stream takes the line or refuses it.
 */
static int printed(const char *name, const char *pairs)
{
	struct pollfd room = { STDOUT_FILENO, POLLOUT, 0 };
	struct timespec began;

	clock_gettime(CLOCK_MONOTONIC, &began);
	return poll(&room, 1, TOLD_MS) > 0 && (room.revents & POLLOUT) != 0 &&
	       printf("%s %s\n", name, pairs) > 0 && fflush(stdout) == 0 &&
	       since(&began) <= TOLD_MS * 1000;
}

/* A step that could not run or ended otherwise than at 0: its reason. */
static int failed(const char *what, const char *reason)
{
	fprintf(stderr, "c_client: %s%s\n", what, reason);
	return 1;
}

/*
 * Takes the lock of the held state directory `state` as `how` asks, for the
 * process's life: a lock of its entry `c_client.lock`, a file of this user's
 * with one name that is closed to every other, made where none stands, with
 * its owner's two bits set anew, whatever mask made it. Only its owner and
 * root can open it, so only they can hold its lock. Returns whether the lock
 * is in hand.
 */
static int locked(int state, int how)
{
	static int lock = -1;
	struct stat entry;

	errno = 0;
	if (lock < 0)
		lock = openat(state, "c_client.lock", O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0600);
	return lock >= 0 && fstat(lock, &entry) == 0 && S_ISREG(entry.st_mode) &&
	       entry.st_nlink == 1 && entry.st_uid == geteuid() && (entry.st_mode & 077) == 0 &&
	       fchmod(lock, 0600) == 0 && flock(lock, how) == 0;
}

/*
 * Whether no service of the hosted program is up on the held state directory
 * `state`. That program holds a lock of the directory's entry `bind.lock`
 * from ahead of its first removal to its exit, so a lock taken here and given
 * back at once shows none; an entry that does not stand is no such start's.
 * The lock is given back because the library's start takes the same entry's
 * where the mappings stand in the state directory.
 */
static int unserved(int state)
{
	int lock = openat(state, "bind.lock", O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC);
	int free = lock < 0 ? errno == ENOENT : flock(lock, LOCK_EX | LOCK_NB) == 0;

	if (lock >= 0)
		close(lock);
	return free;
}

/*
 * The pages that `text`, a record's count, holds as `counted` spells one, with
 * its page size in `kilobytes`; -1 for `unread` and for any other text.
 */
static int64_t count_of(const char *text, uint64_t *kilobytes)
{
	char again[COUNT];
	uint64_t pages = 0;

	if (sscanf(text, "%" SCNu64 "kB:%" SCNu64, kilobytes, &pages) != 2 || pages > INT64_MAX)
		return -1;
	snprintf(again, sizeof again, "%" PRIu64 "kB:%" PRIu64, *kilobytes, pages);
	return strcmp(again, text) == 0 ? (int64_t)pages : -1;
}

/*
 * Writes a start's `end` record into `pairs`, of RECORD bytes, a space apart,
 * from its facts as the record spells them, and returns THE START'S OWN
 * VERDICT, the record's last pair: it reported ready, no reason of failure
 * stands, the stop held no stage, each count is read and of one page size, the
 * third is not above the first, and the arena's `backing` pages at the least
 * left the pool by the second count and came back by the third, the first
 * less the second and the third less the second each at or above them. The
 * record's shortfall is the first count less the third. `serve` writes its
 * record by this, and `stop` writes the record again from the facts it read
 * and takes it only where the two are one text.
 */
static int end_pairs(char *pairs, const char *run, const char *ready, const char *reason,
		     const char *held, char count[3][COUNT], int64_t backing)
{
	uint64_t size[3];
	int64_t first = count_of(count[0], &size[0]), second = count_of(count[1], &size[1]);
	int64_t third = count_of(count[2], &size[2]);
	int ok = strcmp(ready, "true") == 0 && strcmp(reason, "none") == 0 &&
		 strcmp(held, "none") == 0 && second >= 0 && third >= 0 && third <= first &&
		 size[0] == size[1] && size[1] == size[2] && backing > 0 &&
		 first - second >= backing && third - second >= backing;
	char shortfall[COUNT] = "unread";

	if (first >= 0 && third >= 0)
		snprintf(shortfall, sizeof shortfall, "%" PRId64, first - third);
	snprintf(pairs, RECORD,
		 "format=c1 word=serve run=%s ready=%s failed=%s held=%s first=%s second=%s third=%s "
		 "backing=%" PRId64 " shortfall=%s ok=%s",
		 run, ready, reason, held, count[0], count[1], count[2], backing, shortfall,
		 ok ? "true" : "false");
	return ok;
}

/* `serve`, as the head of this file states it. */
static int serve(struct start *start)
{
	uint64_t kilobytes = start->config.page == KESTRIKE_PAGE_2M ? 2048 : 1048576;
	struct sockaddr_un address = { AF_UNIX, { 0 } };
	struct sigaction asked = { 0 };
	char run[40] = "", counts[3][COUNT], held[12] = "none", pairs[RECORD];
	const char *why = credential_read(start), *reason;
	kestrike_start_result result;
	kestrike_handle_token handle;
	kestrike_stop_report report;
	int64_t took;
	struct timespec began;
	struct statfs mount;
	struct stat entry;
	int state, listener, ready, served = 0, pool, ok;
	int32_t answer;
	mode_t mask;
	FILE *id;

	if (why != NULL)
		return failed("--key-file: ", why);
	state = private_open(start->state, S_IFDIR, 022, &why);
	if (state < 0)
		return failed("--state: ", why);
	/* A service that is up keeps every entry: the look comes ahead of the lock's own. */
	if (!unserved(state))
		return failed("a hosted service holds the state directory's lock", "");
	if (!locked(state, LOCK_EX | LOCK_NB))
		return failed("the state directory's lock is held, or is no closed file", "");
	/* The start's identity, which both its records hold. */
	id = fopen("/proc/sys/kernel/random/uuid", "r");
	if (id == NULL || fscanf(id, "%36s", run) != 1)
		return failed("the kernel gave the start no identity", "");
	fclose(id);
	/* An entry `requests` that is no socket is no start's, and stays. */
	if (fstatat(state, SOCKET, &entry, AT_SYMLINK_NOFOLLOW) == 0 ? !S_ISSOCK(entry.st_mode) :
								       errno != ENOENT)
		return failed("the state directory's entry requests is no socket", "");
	/* The end record goes first: a removal cut short leaves no end alone. */
	if ((unlinkat(state, "end", 0) != 0 && errno != ENOENT) ||
	    (unlinkat(state, "ready", 0) != 0 && errno != ENOENT) ||
	    (unlinkat(state, SOCKET, 0) != 0 && errno != ENOENT))
		return failed("an earlier start's record could not be removed", "");
	/*
	 * The three signals a write can raise are ignored, and the stop's two set
	 * a flag: the stop itself is called in ordinary code, behind the step
	 * under way. The default action of SIGPIPE and of SIGXFSZ ends the
	 * process. That of SIGTTOU stops it, every thread with the port held and
	 * the service manager not told ready: it answers a line written from the
	 * background of a terminal that has `TOSTOP` set, as the `READY` line of
	 * a `serve` started with `&` is. The stop's two are opened on this
	 * thread, so a start launched with one blocked still takes its stop.
	 */
	asked.sa_handler = stop_asked;
	asked.sa_flags = SA_RESTART;
	sigemptyset(&asked.sa_mask);
	sigaddset(&asked.sa_mask, SIGTERM);
	sigaddset(&asked.sa_mask, SIGINT);
	if (signal(SIGPIPE, SIG_IGN) == SIG_ERR || signal(SIGXFSZ, SIG_IGN) == SIG_ERR ||
	    signal(SIGTTOU, SIG_IGN) == SIG_ERR ||
	    sigaction(SIGTERM, &asked, NULL) != 0 || sigaction(SIGINT, &asked, NULL) != 0 ||
	    pthread_sigmask(SIG_UNBLOCK, &asked.sa_mask, NULL) != 0)
		return failed("the signals' actions could not be set", "");
	/*
	 * The socket is bound here, through the held directory, while the
	 * process has one thread and its mask is its own to set: the entry is
	 * made closed to every other user. It listens only behind the start.
	 */
	snprintf(address.sun_path, sizeof address.sun_path, "/proc/self/fd/%d/" SOCKET, state);
	listener = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
	mask = umask(0177);
	if (listener < 0 || bind(listener, (const struct sockaddr *)&address, sizeof address) != 0)
		return failed("the requests' socket could not be bound", "");
	umask(mask);

	/*
	 * The counts read the pool of the words' page size alone. A hugepage
	 * directory of another page size backs the start from a pool they do not
	 * read, and its verdict is then no certificate of the host's pages.
	 */
	pool = statfs((const char *)start->config.hugepage_dir, &mount) == 0 &&
	       (uint64_t)mount.f_bsize == kilobytes * 1024;
	counted(kilobytes, counts[0]);
	clock_gettime(CLOCK_MONOTONIC, &began);
	answer = kestrike_start(&start->config, &result);
	took = since(&began);
	if (answer != KESTRIKE_OK) {
		unlinkat(state, SOCKET, 0);
		fprintf(stderr, "c_client: the start returned %" PRId32 "%s\n", answer,
			start_holds(answer) ? ", so the process stays alive" : "");
		if (start_holds(answer))
			stay_alive();
		return 1;
	}
	counted(kilobytes, counts[1]);
	snprintf(pairs, sizeof pairs,
		 "format=c1 word=serve run=%s first=%s second=%s start_us=%" PRId64, run, counts[0],
		 counts[1], took);
	/*
	 * Ready is reported in this order: the handle, the record, the listen,
	 * the line and the service manager's datagram. A start whose ready went
	 * unreported serves nothing and goes on to its stop.
	 */
	ready = kestrike_handle(result.runtime, &handle) == KESTRIKE_OK &&
		recorded(state, "ready", pairs) && listen(listener, SOMAXCONN) == 0 &&
		printed("READY", pairs) && notified();
	if (ready)
		served = service(listener, handle) == 0;
	/* The socket takes no line from here on: an asker is refused at once. */
	close(listener);

	answer = kestrike_stop(result.runtime, &report);
	if (answer != KESTRIKE_OK) {
		fprintf(stderr, "c_client: the stop returned %" PRId32 ", so the process stays alive\n",
			answer);
		stay_alive();
	}
	/*
	 * A stop that returned on a containment's notice read no release, so
	 * its report names the start's stages: no record is written for it,
	 * and the process stays.
	 */
	if (report.stages_present == KESTRIKE_PRESENT) {
		failed("the stop returned on a containment's notice, so the process stays alive", "");
		stay_alive();
	}
	counted(kilobytes, counts[2]);
	if (report.held_present == KESTRIKE_PRESENT)
		sprintf(held, "%" PRIu32, report.held);
	reason = ready && !served ? "Service" : pool ? "none" : "Pool";
	ok = end_pairs(pairs, run, ready ? "true" : "false", reason, held, counts,
		       (int64_t)backing_pages(start));
	ok = recorded(state, "end", pairs) && ok;
	/*
	 * A report that reads the contained outcome shows no stop of the port
	 * proven: the record's attempt comes first, and the process stays.
	 */
	if (report.outcome == KESTRIKE_OUTCOME_CONTAINED) {
		failed("the stop's report reads the contained outcome, so the process stays alive", "");
		stay_alive();
	}
	(void)printed("END", pairs);
	return ok ? 0 : 1;
}

/*
 * Reads the record `name` of the held state directory `state` into `text`,
 * of RECORD + 3 bytes, behind a line feed at its start, as the hosted
 * program's reader takes a record: the entry opened without blocking and
 * with no link followed, held on its descriptor to a regular file of root or
 * of this user that neither its group nor others can write, whole inside a
 * record's bound, with no NUL byte, and ended by a line feed. Returns the
 * record's length, or -1.
 */
static ssize_t record_read(int state, const char *name, char *text)
{
	int file = openat(state, name, O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC);
	struct stat entry;
	ssize_t length = -1;

	text[0] = '\n';
	if (file >= 0 && fstat(file, &entry) == 0 && S_ISREG(entry.st_mode) &&
	    (entry.st_uid == 0 || entry.st_uid == geteuid()) && (entry.st_mode & 022) == 0)
		length = read(file, text + 1, RECORD + 1);
	if (file >= 0)
		close(file);
	if (length < 1 || length > RECORD || text[length] != '\n')
		return -1;
	text[length + 1] = '\0';
	return strlen(text) == (size_t)length + 1 ? length : -1;
}

/*
 * `stop`, as the head of this file states it, for the state directory at
 * `path` and the service manager's stop `words`, by the hosted `stop`'s rule.
 * Ahead of the words it notes the run that a whole `ready` record names, a
 * `serve`'s with each pair once as its writer spells it, and whether an `end`
 * record stands; only a lookup that finds the entry absent counts as absent.
 * The words run whatever the state directory reads, as a child whose exit this
 * process reaps under the default action of SIGCHLD, and the step never calls
 * kestrike_start, so its child is no copy of a process that did. A stop that
 * found no run has no start to bind the `end` record to. Beside the run it
 * notes the `ready` record's first and second counts: a `serve` writes both
 * records from the same two counts, so the noted start's `end` record holds
 * each as the same text, `unread` among them, and one that names the run
 * with another first or second count disagrees with the `ready` record of
 * that run. A whole `end` record
 * is the writer's as well: the text `end_pairs` writes again from the facts
 * read, so each pair once, in its order and spelling, with the shortfall and
 * the verdict that the start's own rule gives again over those facts.
 */
static int stop(const char *path, char **words)
{
	char ready[RECORD + 3], end[RECORD + 3], again[RECORD + 3], run[RECORD], theirs[RECORD];
	char pair[4][COUNT], noted[2][COUNT], counts[3][COUNT], count[COUNT];
	uint64_t kilobytes = 0, backing = 0;
	int64_t first;
	struct stat entry;
	const char *why;
	pid_t child;
	int state = private_open(path, S_IFDIR, 022, &why);
	ssize_t length = state < 0 ? -1 : record_read(state, "ready", ready);
	int stood = state < 0 || fstatat(state, "end", &entry, AT_SYMLINK_NOFOLLOW) == 0 ? 1 :
		    errno == ENOENT ? 0 : -1;
	int ended = -1, ok = 0, whole;

	whole = length > 0 &&
		sscanf(ready, " format=c1 word=serve run=%[^\n] first=%47[^\n] second=%47[^\n]"
			      " start_us=%47[^\n]",
		       run, noted[0], noted[1], pair[2]) == 4 &&
		snprintf(again, sizeof again,
			 "\nformat=c1\nword=serve\nrun=%s\nfirst=%s\nsecond=%s\nstart_us=%s\n", run,
			 noted[0], noted[1], pair[2]) > 0 &&
		strcmp(again, ready) == 0;
	(void)signal(SIGCHLD, SIG_DFL);
	if (posix_spawnp(&child, words[0], NULL, NULL, words, environ) != 0)
		child = -1;
	while (child > 0 && waitpid(child, &ended, 0) < 0 && errno == EINTR)
		;
	if (child < 0 || !WIFEXITED(ended) || WEXITSTATUS(ended) != 0)
		return failed("the stop's words did not run to an exit at 0", "");
	if (state < 0)
		return failed("--state: ", why);
	if (stood > 0)
		return failed("an end record stood ahead of the stop's words: ", "no served start was up");
	if (stood < 0)
		return failed("the end record could not be looked up ahead of the stop's words", "");
	if (!whole)
		return failed("no whole ready record stood ahead of the stop's words: ",
			      "the end record behind them is bound to no start");
	/*
	 * A start holds this lock to its exit: in hand, the start has ended.
	 * The lock is tried every turn, and a `ready` record that is no longer
	 * the one noted ahead of the words is another start's, whose life this
	 * stop does not wait for.
	 */
	while (!locked(state, LOCK_EX | LOCK_NB)) {
		if (errno != EWOULDBLOCK)
			return failed("the state directory's lock was not taken", "");
		if (record_read(state, "ready", again) < 0 || strcmp(again, ready) != 0)
			return failed("another start than the noted one holds the state directory", "");
		(void)poll(NULL, 0, TURN_MS);
	}
	whole = record_read(state, "end", end) > 0 &&
		sscanf(end, " format=c1 word=serve run=%[^\n] ready=%47[^\n] failed=%47[^\n]"
			    " held=%47[^\n] first=%47[^\n] second=%47[^\n] third=%47[^\n] backing=%47[^\n]",
		       theirs, pair[0], pair[1], pair[2], counts[0], counts[1], counts[2], pair[3]) == 8 &&
		number(pair[3], INT64_MAX, &backing);
	if (whole) {
		again[0] = '\n';
		ok = end_pairs(again + 1, theirs, pair[0], pair[1], pair[2], counts, (int64_t)backing);
		lined(again + 1);
	}
	if (!whole || strcmp(again, end) != 0)
		return failed("the state directory holds no whole end record", "");
	if (strcmp(theirs, run) != 0)
		return failed("the end record is another start's than the one that was up", "");
	if (strcmp(counts[0], noted[0]) != 0 || strcmp(counts[1], noted[1]) != 0)
		return failed("the ready and end records of the run disagree on their counts", "");
	if (!ok)
		return failed("the end record reads no stop that freed", "");
	first = count_of(counts[0], &kilobytes);
	if (counted(kilobytes, count) != first)
		return failed("the host's free hugepages are not the count ahead of the start: ",
			      count);
	return 0;
}

int main(int argc, char **argv)
{
	static struct start start;

	if (argc >= 2 && strcmp(argv[1], "serve") == 0 && start_read(argc - 2, argv + 2, &start))
		return serve(&start);
	if (argc >= 6 && strcmp(argv[1], "stop") == 0 && strcmp(argv[2], "--state") == 0 &&
	    argv[3][0] == '/' && strcmp(argv[4], "--") == 0)
		return stop(argv[3], argv + 5);
	fputs(USAGE, stderr);
	return 2;
}
