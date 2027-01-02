/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * What the two C programs of this directory share: the words of a start, the
 * configuration record they give, the credential the key file holds and the
 * decision the header's table asks behind a start.
 *
 * The words are those of `kestrike-client serve`, in one closed table. A word
 * outside the table, with no value, given twice or left out refuses the whole
 * line, ahead of any reading of a value; three words alone are given more than
 * once, each under a bound of its own: a pool; a peer, of which a line names
 * PEERS at the most, the owner first and its standby behind it; and an
 * endpoint identifier, PEERS at the most as well, the first the first peer's
 * owner's and a second the second's, whatever words stand between them.
 * A program whose line is refused ends at status 2 with its usage line, ahead
 * of any effect. A line that names another count of identifiers than of
 * peers is refused so as well: the hosted program's reader takes such a
 * line, and its configuration refuses it, at status 1 with a record.
 *
 * The record is the one the hosted client's program builds for the same
 * words: the members the words give and, for every other member, the value
 * that program states as a constant of its own, stated here again. The crate's
 * test target `c_client` holds each such line of this file to the Rust line
 * it follows.
 *
 * A source defines _GNU_SOURCE ahead of its first include and includes this
 * file first: the walk to the key file opens each directory as a path alone.
 */

#ifndef KESTRIKE_C_WORDS_H
#define KESTRIKE_C_WORDS_H

#include <kestrike.h>

#include <arpa/inet.h>
#include <fcntl.h>
#include <limits.h>
#include <linux/magic.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/vfs.h>
#include <unistd.h>

/* The fragments one request holds, in the session's caps and in its fetch. */
#define WINDOW 32
/* An upload's retry time and the resends of its frame. */
#define UPLOAD_RETRY_US KESTRIKE_FETCH_RETRY_US_DEFAULT
#define UPLOAD_ATTEMPTS 20
/* The handshake's retry time and its resends: the engine's and two more. */
#define BOOTSTRAP_RETRY_US 5000
#define CONFIRM_REPEATS 2
#define BOOTSTRAP_ATTEMPTS (CONFIRM_REPEATS + 2)
#define BACKOFF_CEILING_US (4 * (BOOTSTRAP_ATTEMPTS + 1) * BOOTSTRAP_RETRY_US)
#define SILENCE_FLOOR_US 150000
/* The request driver's bound on a client's batch. */
#define INVALIDATED_INBOX 64
/* The epoch a key file's key loads at, and the most bytes a key file holds. */
#define EPOCH 1
#define FILE_BYTES (64 << 10)
/* The requests the table holds at the least, and the caps of each entry. */
#define ENTRIES 8
#define METADATA 48
#define BODY_CAP (1 << 18)
/* The peers a line names at the most: the owner and one standby. */
#define PEERS 2

/* The words of a start as a usage line states them, behind the step's name. */
#define START_USAGE                                                            \
	"--state <dir> --mappings <bind dir>/mappings --peer <IPv4>:<port> "   \
	"[--peer <IPv4>:<port>] "                                              \
	"--shard <number> --principal <n> --endpoint <n> [--endpoint <n>] "    \
	"--key-file <file> "                                                  \
	"--slots <n> --idle-sleep-us <n> --pool <kind>:<count>x<bytes>... "    \
	"--page 2M|1G --node <n> --reserve <buffers> --descriptors <count> "   \
	"--batch <datagrams> --port <UDP port> --hugepage-dir <dir> "          \
	"--engine-bytes <bytes> --recovery-ms <n> --teardown-ms <n> "          \
	"--no-iommu allowed|refused"

enum word {
	STATE, MAPPINGS, PEER, SHARD, PRINCIPAL, ENDPOINT, KEY_FILE, SLOTS,
	IDLE_SLEEP_US, POOL, PAGE, NODE, RESERVE, DESCRIPTORS, BATCH, PORT,
	HUGEPAGE_DIR, ENGINE_BYTES, RECOVERY_MS, TEARDOWN_MS, NO_IOMMU, WORDS
};

static const struct {
	const char *name;
	uint64_t most;
	uint64_t least;
} WORD[WORDS] = {
	[STATE] = { "--state", 0 },
	[MAPPINGS] = { "--mappings", 0 },
	[PEER] = { "--peer", 0 },
	[SHARD] = { "--shard", UINT32_MAX },
	[PRINCIPAL] = { "--principal", UINT32_MAX },
	[ENDPOINT] = { "--endpoint", UINT32_MAX },
	[KEY_FILE] = { "--key-file", 0 },
	[SLOTS] = { "--slots", UINT32_MAX },
	[IDLE_SLEEP_US] = { "--idle-sleep-us", UINT64_MAX },
	[POOL] = { "--pool", 0 },
	[PAGE] = { "--page", 0 },
	[NODE] = { "--node", 1023 },
	[RESERVE] = { "--reserve", UINT32_MAX },
	[DESCRIPTORS] = { "--descriptors", UINT32_MAX },
	[BATCH] = { "--batch", UINT16_MAX },
	[PORT] = { "--port", UINT16_MAX },
	[HUGEPAGE_DIR] = { "--hugepage-dir", 0 },
	[ENGINE_BYTES] = { "--engine-bytes", UINT64_MAX },
	[RECOVERY_MS] = { "--recovery-ms", 86400000, 1000 },
	[TEARDOWN_MS] = { "--teardown-ms", 86400000, 1000 },
	[NO_IOMMU] = { "--no-iommu", 0 },
};

/* The pool kinds by the names `--pool` takes: one pool for each at the most. */
#define POOLS 6
static const struct {
	const char *name;
	uint32_t kind;
} KIND[POOLS] = {
	{ "read-response", KESTRIKE_POOL_READ_RESPONSE },
	{ "receive-write", KESTRIKE_POOL_RECEIVE_WRITE },
	{ "maintenance", KESTRIKE_POOL_MAINTENANCE },
	{ "packet-receive", KESTRIKE_POOL_PACKET_RECEIVE },
	{ "packet-header", KESTRIKE_POOL_PACKET_HEADER },
	{ "reservation", KESTRIKE_POOL_RESERVATION },
};

/*
 * What a start's words give: the state directory, the key file, and the record
 * with everything its pointers name. The record points into this value, which
 * so stays where its reader filled it.
 */
struct start {
	const char *state;
	const char *key_file;
	kestrike_config config;
	kestrike_client clients[PEERS];
	kestrike_pool pools[POOLS];
	kestrike_peer peers[PEERS];
	kestrike_slot slot;
	uint32_t node;
	uint32_t endpoints[PEERS];
	uint8_t key[KESTRIKE_KEY_LEN];
};

/*
 * `number` reads `text` as a decimal number of at most `most`: digits alone,
 * behind an optional `+`. `number` returns 1 on success and 0 on failure. It
 * writes `*read` only on success.
 */
static int number(const char *text, uint64_t most, uint64_t *read)
{
	uint64_t value = 0;

	if (*text == '+')
		text++;
	if (*text == '\0')
		return 0;
	for (; *text != '\0'; text++) {
		uint64_t digit = (uint64_t)(*text - '0');

		if (*text < '0' || *text > '9' || digit > most || value > (most - digit) / 10)
			return 0;
		value = value * 10 + digit;
	}
	*read = value;
	return 1;
}

/*
 * `worded` accepts `0` or a decimal digit string starting with `1` through
 * `9`, with value at most `most`.
 */
static int worded(const char *text, uint64_t most, uint64_t *read)
{
	if (*text == '+' || (*text == '0' && text[1] != '\0'))
		return 0;
	return number(text, most, read);
}

/* Reads a pool as `<kind>:<count>x<bytes>`, cutting `word` at its two marks. */
static int pool_read(char *word, kestrike_pool *pool)
{
	char *count = strchr(word, ':');
	char *bytes = count == NULL ? NULL : strchr(count, 'x');
	uint64_t counted, length;
	unsigned kind = 0;

	if (bytes == NULL)
		return 0;
	*count++ = '\0';
	*bytes++ = '\0';
	while (kind < POOLS && strcmp(word, KIND[kind].name) != 0)
		kind++;
	if (kind == POOLS || !worded(count, UINT32_MAX, &counted) ||
	    !worded(bytes, UINT32_MAX, &length))
		return 0;
	pool->kind = KIND[kind].kind;
	pool->count = (uint32_t)counted;
	pool->buffer_len = (uint32_t)length;
	return 1;
}

/*
 * Reads a peer as `<IPv4>:<port>`, the address as four decimal octets, into
 * the place behind the `*count` peers at `peers`, and counts it there. It
 * refuses a peer behind PEERS of them and one whose address and port a peer
 * of the list holds already: two ports of one address are two peers.
 */
static int peer_read(const char *word, kestrike_peer *peers, uint32_t *count)
{
	char address[INET_ADDRSTRLEN];
	const char *port = strchr(word, ':');
	size_t length = port == NULL ? sizeof address : (size_t)(port - word);
	kestrike_peer *peer = peers + *count;
	uint64_t numbered;
	uint32_t at;

	if (*count == PEERS || length >= sizeof address)
		return 0;
	memcpy(address, word, length);
	address[length] = '\0';
	if (inet_pton(AF_INET, address, peer->address) != 1 ||
	    !worded(port + 1, UINT16_MAX, &numbered))
		return 0;
	peer->port = (uint16_t)numbered;
	for (at = 0; at < *count; at++)
		if (memcmp(peers[at].address, peer->address, sizeof peer->address) == 0 &&
		    peers[at].port == peer->port)
			return 0;
	++*count;
	return 1;
}

/*
 * Reads the `count` words at `given`, the words behind a step's name, into
 * `start`, and builds the record but for its credential's bytes. Returns
 * whether they are a start's words: the table's check stands ahead of any
 * reading of a value, and a refused line leaves `start` of no use. The state
 * directory, the mappings and the key file are absolute paths, and the
 * mappings' last name is `mappings`.
 */
static int start_read(int count, char **given, struct start *start)
{
	const kestrike_config initial = KESTRIKE_CONFIG_INIT;
	kestrike_config *config = &start->config;
	kestrike_client *client = start->clients;
	const char *value[WORDS] = { 0 };
	uint64_t read[WORDS] = { 0 }, identifier[PEERS] = { 0 };
	size_t length;
	uint32_t peer, identifiers = 0;
	int at, word;

	for (at = 0; at < count; at += 2) {
		for (word = 0; word < WORDS; word++)
			if (strcmp(given[at], WORD[word].name) == 0)
				break;
		if (word == WORDS || at + 1 == count ||
		    (value[word] != NULL && word != POOL && word != PEER && word != ENDPOINT))
			return 0;
		value[word] = given[at + 1];
	}
	for (word = 0; word < WORDS; word++)
		if (value[word] == NULL)
			return 0;

	*config = initial;
	for (at = 0; at < count; at += 2) {
		if (strcmp(given[at], WORD[POOL].name) == 0 &&
		    (config->pools_count == POOLS ||
		     !pool_read(given[at + 1], &start->pools[config->pools_count++])))
			return 0;
		if (strcmp(given[at], WORD[PEER].name) == 0 &&
		    !peer_read(given[at + 1], start->peers, &config->peers_count))
			return 0;
		if (strcmp(given[at], WORD[ENDPOINT].name) == 0 &&
		    (identifiers == PEERS ||
		     !worded(given[at + 1], WORD[ENDPOINT].most, &identifier[identifiers++])))
			return 0;
	}
	if (identifiers != config->peers_count)
		return 0;
	for (word = 0; word < WORDS; word++)
		if (WORD[word].most != 0 &&
		    (!worded(value[word], WORD[word].most, &read[word]) ||
		     read[word] < WORD[word].least))
			return 0;
	if (strcmp(value[PAGE], "2M") == 0)
		config->page = KESTRIKE_PAGE_2M;
	else if (strcmp(value[PAGE], "1G") == 0)
		config->page = KESTRIKE_PAGE_1G;
	if (strcmp(value[NO_IOMMU], "allowed") == 0)
		config->no_iommu = KESTRIKE_NO_IOMMU_ALLOWED;
	else if (strcmp(value[NO_IOMMU], "refused") == 0)
		config->no_iommu = KESTRIKE_NO_IOMMU_REFUSED;
	length = strlen(value[MAPPINGS]);
	if (config->page == 0 || config->no_iommu == 0 || value[STATE][0] != '/' ||
	    value[KEY_FILE][0] != '/' || value[MAPPINGS][0] != '/' || length < 9 ||
	    strcmp(value[MAPPINGS] + length - 9, "/mappings") != 0)
		return 0;

	start->state = value[STATE];
	start->key_file = value[KEY_FILE];
	start->node = (uint32_t)read[NODE];
	/* The one slot: the words' shard, served by the client of each peer. */
	start->slot.endpoints = start->endpoints;
	start->slot.endpoints_count = config->peers_count;
	start->slot.shard = (uint32_t)read[SHARD];

	memset(client, 0, sizeof *client);
	client->principal = (uint32_t)read[PRINCIPAL];
	client->slots = (uint32_t)read[SLOTS];
	client->window = WINDOW;
	client->fetch_retry_us = KESTRIKE_FETCH_RETRY_US_DEFAULT;
	client->fetch_attempts = KESTRIKE_FETCH_ATTEMPTS_DEFAULT;
	client->fetch_window = WINDOW;
	/* client->fetch_boxes is WINDOW boxes for each slot and saturates at UINT32_MAX when read[SLOTS] exceeds UINT32_MAX / WINDOW. */
	client->fetch_boxes = UINT32_MAX;
	if (read[SLOTS] <= UINT32_MAX / WINDOW)
		client->fetch_boxes = (uint32_t)read[SLOTS] * WINDOW;
	client->upload_retry_us = UPLOAD_RETRY_US;
	client->upload_attempts = UPLOAD_ATTEMPTS;
	client->bootstrap_retry_us = BOOTSTRAP_RETRY_US;
	client->bootstrap_attempts = BOOTSTRAP_ATTEMPTS;
	/* The dataplane's batch, held under the reserve and the driver's bound. */
	client->batch = (uint32_t)read[BATCH];
	if (client->batch > read[RESERVE])
		client->batch = (uint32_t)read[RESERVE];
	if (client->batch > INVALIDATED_INBOX)
		client->batch = INVALIDATED_INBOX;
	/*
	 * A client for each peer, each as the first but for its identifier,
	 * and the slot's endpoints, the clients' indexes: both in the words'
	 * order, so the client of place `peer` speaks to the peer of that
	 * place under the identifier of that place.
	 */
	for (peer = 0; peer < config->peers_count; peer++) {
		start->clients[peer] = start->clients[0];
		start->clients[peer].endpoint = (uint32_t)identifier[peer];
		start->endpoints[peer] = peer;
	}

	config->pools = start->pools;
	config->nodes = &start->node;
	config->nodes_count = 1;
	config->peers = start->peers;
	config->hugepage_dir = (const uint8_t *)value[HUGEPAGE_DIR];
	config->hugepage_dir_len = (uint32_t)strlen(value[HUGEPAGE_DIR]);
	config->mappings = (const uint8_t *)value[MAPPINGS];
	config->mappings_len = (uint32_t)length;
	config->key = start->key;
	config->clients = start->clients;
	config->clients_count = config->peers_count;
	config->slots = &start->slot;
	config->slots_count = 1;
	config->key_function = KESTRIKE_KEY_FUNCTION_KEY_NUMBER;
	config->supervisor = KESTRIKE_SUPERVISOR_PARKING;
	config->batch = read[BATCH];
	config->recovery_us = read[RECOVERY_MS] * 1000;
	config->teardown_us = read[TEARDOWN_MS] * 1000;
	config->engine_bytes = read[ENGINE_BYTES];
	config->idle_sleep_us = read[IDLE_SLEEP_US];
	config->backoff_ceiling_us = BACKOFF_CEILING_US;
	config->silence_floor_us = SILENCE_FLOOR_US;
	config->reserve = (uint32_t)read[RESERVE];
	config->descriptors = (uint32_t)read[DESCRIPTORS];
	config->principal = (uint32_t)read[PRINCIPAL];
	config->key_epoch = EPOCH;
	config->entries = read[SLOTS] > ENTRIES ? (uint32_t)read[SLOTS] : ENTRIES;
	config->metadata_cap = METADATA;
	config->body_cap = BODY_CAP;
	config->port = (uint16_t)read[PORT];
	return 1;
}

/*
 * The pages of the words' page size that back the arena of the words' pools,
 * by the layout rule of the cache crate's validator of a buffer arena, stated
 * here again since no call of the header gives the figure: the pools in the
 * order of their kinds, each pool's start rounded up to a multiple of its
 * buffer length, and the last pool's end rounded up to the page size. The
 * figure is the start's own for words a start took; the test target holds it
 * to the validator's.
 */
static inline uint64_t backing_pages(const struct start *start)
{
	uint64_t page = start->config.page == KESTRIKE_PAGE_1G ? UINT64_C(1) << 30 : UINT64_C(2) << 20;
	uint64_t end = 0;
	uint32_t kind, at;

	for (kind = KESTRIKE_POOL_READ_RESPONSE; kind <= KESTRIKE_POOL_RESERVATION; kind++)
		for (at = 0; at < start->config.pools_count; at++) {
			uint64_t length = start->pools[at].buffer_len;

			if (start->pools[at].kind == kind && length != 0)
				end = (end + length - 1) / length * length +
				      start->pools[at].count * length;
		}
	return (end + page - 1) / page;
}

/*
 * The file systems THE RULE OF OWNER reads an owner and a mode on: tmpfs, the
 * ext family, XFS, Btrfs, F2FS, bcachefs and overlayfs, the hosted program's
 * list. A network or a user-space file system takes each entry's owner and
 * mode from its server or its daemon, so what is read there shows nothing.
 */
#ifndef BCACHEFS_SUPER_MAGIC
#define BCACHEFS_SUPER_MAGIC 0xca451a4e
#endif
static const long LOCAL[7] = {
	TMPFS_MAGIC,
	EXT4_SUPER_MAGIC,
	XFS_SUPER_MAGIC,
	BTRFS_SUPER_MAGIC,
	F2FS_SUPER_MAGIC,
	BCACHEFS_SUPER_MAGIC,
	OVERLAYFS_SUPER_MAGIC,
};

/*
 * Why THE RULE OF OWNER refuses the open `entry`, or NULL where it admits it:
 * an entry of `kind` that root or the calling user owns, with no mode bit of
 * `closed`, on no proc file system, whose entries name another file to another
 * process, and on a file system of LOCAL, judged ahead of the owner and the
 * mode. An owner that reads as `overflow`, the ID the kernel shows for
 * every user the caller's namespace leaves unmapped, is trusted for nothing,
 * root and the calling user among them.
 */
static const char *refused(int entry, uid_t overflow, mode_t kind, mode_t closed)
{
	struct stat held;
	struct statfs placed;
	int at = 0;

	if (fstat(entry, &held) != 0 || fstatfs(entry, &placed) != 0)
		return "an entry of its path cannot be read";
	if (placed.f_type == PROC_SUPER_MAGIC)
		return "its path reads a proc file system";
	while (at < 7 && (long)placed.f_type != LOCAL[at])
		at++;
	if (at == 7)
		return "its path reads a file system that shows no owner of the kernel's own";
	if ((held.st_mode & S_IFMT) != kind)
		return "an entry of its path is of another kind";
	if (held.st_uid == overflow || (held.st_uid != 0 && held.st_uid != geteuid()))
		return "another user than root and this one owns an entry of its path";
	if ((held.st_mode & closed) != 0)
		return "a mode of its path is open to another user";
	return NULL;
}

/*
 * Opens for reading the entry the absolute `path` names, a regular file or a
 * directory as `kind` says, by a walk from the root that follows no link, at
 * the last name either. THE RULE OF OWNER holds each directory of the walk
 * closed to the writes of its group and of others, and the entry to `closed`,
 * judged on the descriptor this returns. A caller that cannot read the
 * overflow user ID, which it takes only from a file that reads as a proc file
 * system, or that reads as it, is refused. The last name's kind is
 * read ahead of its open, so no special file is opened but one that root or
 * this user puts at the name between the two, and a separator behind a regular
 * file's name refuses it. Returns -1 with the refusal's reason in `why`.
 */
static int private_open(const char *path, mode_t kind, mode_t closed, const char **why)
{
	FILE *id = fopen("/proc/sys/kernel/overflowuid", "r");
	int above = open("/", O_PATH | O_DIRECTORY | O_CLOEXEC), entry = -1;
	unsigned long overflow = 0;
	char name[NAME_MAX + 1];
	struct statfs source;
	struct stat last;
	size_t length;

	*why = "the kernel's overflow user ID gives no rule of owner";
	if (id == NULL || fstatfs(fileno(id), &source) != 0 || source.f_type != PROC_SUPER_MAGIC ||
	    fscanf(id, "%lu", &overflow) != 1 || overflow == 0 || overflow == geteuid())
		path = "";
	if (id != NULL)
		fclose(id);
	while (above >= 0 && *path != '\0') {
		*why = refused(above, (uid_t)overflow, S_IFDIR, 022);
		if (*why != NULL)
			break;
		*why = "an entry of its path does not stand, or is a link or of another kind";
		path += strspn(path, "/");
		length = strcspn(path, "/");
		if (length == 0 || length > NAME_MAX)
			break;
		memcpy(name, path, length);
		name[length] = '\0';
		path += length;
		if (path[strspn(path, "/")] != '\0') {
			int below = openat(above, name, O_PATH | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);

			close(above);
			above = below;
			continue;
		}
		if (fstatat(above, name, &last, AT_SYMLINK_NOFOLLOW) == 0 &&
		    (last.st_mode & S_IFMT) == kind && (kind == S_IFDIR || *path == '\0'))
			entry = openat(above, name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
		if (entry >= 0)
			*why = refused(entry, (uid_t)overflow, kind, closed);
		if (entry >= 0 && *why != NULL) {
			close(entry);
			entry = -1;
		}
		break;
	}
	if (above >= 0)
		close(above);
	return entry;
}

/*
 * Reads the credential of the words' principal from the key file into the
 * record's key, by the rule the hosted client's program holds that file to,
 * but for a link, which this walk follows at no component: a regular file
 * under THE RULE OF OWNER, closed to its group and to others, of at most
 * FILE_BYTES bytes, that holds the one line `<principal>=<64 hexadecimal
 * digits>` of that principal and no other line. Returns NULL, or why the file
 * gives no credential: the rule that refused it, and never a digit of a key.
 */
static const char *credential_read(struct start *start)
{
	static char text[FILE_BYTES + 1];
	const char *why;
	uint64_t principal;
	size_t length = 0;
	ssize_t count = 0;
	char *digits;
	int at, file = private_open(start->key_file, S_IFREG, 077, &why);

	if (file < 0)
		return why;
	while (length < sizeof text &&
	       (count = read(file, text + length, sizeof text - length)) > 0)
		length += (size_t)count;
	close(file);
	if (count < 0 || length == sizeof text)
		return "it cannot be read or holds more than 65,536 bytes";
	/* A line feed ends the one line, with a carriage return ahead of it. */
	if (length > 0 && text[length - 1] == '\n')
		length -= length > 1 && text[length - 2] == '\r' ? 2 : 1;
	text[length] = '\0';
	why = "it does not hold the one line of the words' principal";
	digits = strchr(text, '=');
	if (digits == NULL)
		return why;
	*digits++ = '\0';
	/* The two lengths sum to the line's, so the line holds no NUL byte. */
	if (strlen(text) + 1 + strlen(digits) != length ||
	    !number(text, UINT32_MAX, &principal) || principal != start->config.principal ||
	    strlen(digits) != 2 * KESTRIKE_KEY_LEN ||
	    strspn(digits, "0123456789abcdefABCDEF") != 2 * KESTRIKE_KEY_LEN)
		return why;
	for (at = 0; at < KESTRIKE_KEY_LEN; at++)
		if (sscanf(digits + 2 * at, "%2hhx", &start->key[at]) != 1)
			return why;
	return NULL;
}

/*
 * Whether the two programs keep their process alive behind `answer`, an
 * answer of kestrike_start other than KESTRIKE_OK. A contained start, a
 * panic and a number that the header's table "When the process may end"
 * does not name are the answers for which that table reads "stays alive":
 * the table names the five numbers from KESTRIKE_OK through
 * KESTRIKE_START_CONTAINED, each refused configuration and each refused
 * stage.
 * The programs hold beyond that table as well, behind a stage from the
 * environment's to the port's attach, where the table reads "may end": the
 * stage's number alone shows them no proven stop of a device the
 * environment's probe may have reached.
 */
static int start_holds(int32_t answer)
{
	int named = (answer >= KESTRIKE_OK && answer <= KESTRIKE_START_CONTAINED) ||
		    (answer >= KESTRIKE_START_CONFIG_RECORD &&
		     answer <= KESTRIKE_START_CONFIG_CLIENTS_FETCH_BOXES) ||
		    (answer >= KESTRIKE_START_STAGE_THREAD &&
		     answer <= KESTRIKE_START_STAGE_DRIVER);

	return !named || answer == KESTRIKE_START_CONTAINED || answer == KESTRIKE_PANICKED ||
	       (answer >= KESTRIKE_START_STAGE_ENVIRONMENT &&
		answer <= KESTRIKE_START_STAGE_PORT_ATTACH);
}

/*
 * Keeps the process alive, as the header's table asks behind an answer that
 * reads "stays alive" and as each program's head states beyond the table. It
 * does not return: a signal whose handler returns ends one pause, so the
 * pause stands in a loop.
 */
static void stay_alive(void)
{
	for (;;)
		pause();
}

#endif /* KESTRIKE_C_WORDS_H */
