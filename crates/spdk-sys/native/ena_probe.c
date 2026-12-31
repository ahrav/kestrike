/* SPDX-License-Identifier: BSD-3-Clause */
/*
 * The ENA probe tests' program: a failed probe of the linked ENA driver over
 * a stand-in device.
 *
 * The program initializes the environment as the registry tests' probe does,
 * with no device and no huge pages, takes the driver `net_ena` from the PCI
 * bus's list and calls its probe on a device whose register page is this
 * program's memory. One thread plays the device's side of the three
 * protocols a probe's error paths use: the read-less register read, the
 * reset handshake and the admin queue. The first word of the command line
 * names how the stand-in answers and so which error path the probe takes;
 * the second is the number of resets the device takes, and a reset beyond
 * that number gets no answer. A third word, `mute`, makes the device answer
 * no register read once the admin queue's address is written: the driver's
 * reset reads the device's state first, so it writes no second reset. The
 * stand-in `deaf` answers no register read from the start, so the driver
 * writes no reset at all. The stand-in `old-version` answers every register
 * read and states a controller version below the one the driver asks, so the
 * probe fails at its check of the version, behind its first reset and ahead
 * of any queue.
 *
 * The device holds an address from the driver's write of it until a reset
 * the device takes, and lets go of it nowhere else. The program prints, one
 * `name: number` line each: the probe's result, the resets the driver wrote
 * and the device took, how many held addresses named no reserved memory zone
 * at a reset the device took, how many addresses the device holds, and how
 * many of those name no reserved zone, at the probe's return, and how many
 * of the zones the device held at the last reset it took are reserved at the
 * probe's return.
 *
 * Under a word that opens with `start-` the stand-in completes a probe, and
 * the program then configures one queue pair over a receive pool and starts
 * the port. The stand-in completes the two creates of the receive queue and
 * holds each buffer the driver then posts. `start-silent-cq` leaves the
 * create of the transmit completion queue without a completion and
 * `start-silent-sq` that of the transmit submission queue. `start-refused`
 * refuses the create of the transmit completion queue and completes the
 * deletes of the unwind, and `start-refused-deletes` refuses those deletes
 * too. The stand-in holds a ring's address from a create it took and did not
 * refuse, and a posted buffer's, until a delete it completed with success.
 * The program prints the start's result, the rings the stand-in holds at the
 * start's return and how many of them name no reserved zone, the buffers it
 * holds and the buffers out of the pool, and the zones reserved since the
 * start. It then joins the stand-in's thread, stops the port and prints the
 * stop's result with the last two counts again.
 *
 * The two words `start-stop-close` and `start-stop-reset-close` start the
 * port, stop it and close it beside the running stand-in, the second with a
 * reset through `spdk_sys_eth_register_write` ahead of the close. The
 * program prints the addresses that the device holds behind the close and
 * how many of them name no reserved zone. `start-stop-refused-deletes`
 * resets as the second does, and its stand-in refuses the stop's deletes.
 * `start-stop-silent-deletes` leaves the first of them without a completion,
 * and the driver sends no command behind it.
 *
 * The register offsets and the admin entries' layouts are the device's
 * interface. The exit status is 2 where the program could not start the
 * probe, with the reason on the error stream.
 */
#define _GNU_SOURCE
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <rte_interrupts.h>
#include <rte_devargs.h>
#include <rte_ethdev.h>
#include <rte_mbuf.h>
#include <rte_memory.h>
#include <rte_memzone.h>
#include <rte_timer.h>
#include <spdk/env.h>

#include "pci_bus.h"

/* Register offsets. An address register is a pair: the low word, then the high word four bytes on. */
enum {
	REG_VERSION = 0x0,
	REG_CONTROLLER_VERSION = 0x4,
	REG_CAPS = 0x8,
	REG_AQ_BASE = 0x10,
	REG_AQ_CAPS = 0x18,
	REG_ACQ_BASE = 0x20,
	REG_AQ_DB = 0x2c,
	REG_AENQ_BASE = 0x38,
	REG_DEV_CTL = 0x54,
	REG_DEV_STS = 0x58,
	REG_MMIO_REG_READ = 0x5c,
	REG_MMIO_RESP = 0x60,
	REG_IO_SQ_DB = 0x100,
	REG_IO_CQ_UNMASK = 0x110,
};

enum {
	DEV_CTL_RESET = 0x1,
	DEV_STS_READY = 0x1,
	DEV_STS_RESET_IN_PROGRESS = 0x8,
	/*
	 * The two timeouts the capabilities state, in units of 100 ms, one
	 * value of each for a run. Every run states the largest value the
	 * reset timeout's field holds, 3.1 s, and a run whose device
	 * completes an admin command the largest of the admin timeout's,
	 * 1.5 s: an answer that comes late, where the device's thread lost a
	 * turn on a loaded host, still comes inside it. Where a run leaves a
	 * reset, or a command behind one it completed, without an answer, the
	 * driver waits that long timeout out, once for each such wait. A run
	 * whose device completes no command states one unit for the admin
	 * timeout, which the driver waits out. The driver's wait for a
	 * register read's answer is its own 200 ms, which no capability
	 * states.
	 */
	TIMEOUT_WAITED_OUT = 1,
	RESET_TIMEOUT_ANSWERED = 31,
	ADMIN_TIMEOUT_ANSWERED = 15,
	/* The address bits the capabilities state. */
	ADDRESS_BITS = 48,
	/*
	 * The controller version the driver asks at the least, and the one
	 * below it, which the driver refuses.
	 */
	CONTROLLER_VERSION = 1,
	CONTROLLER_VERSION_REFUSED = 0,
	PAGE = 4096,
	/* The size of an admin command and of its completion. */
	ENTRY = 64,
	OPCODE_CREATE_SQ = 1,
	OPCODE_DESTROY_SQ = 2,
	OPCODE_CREATE_CQ = 3,
	OPCODE_DESTROY_CQ = 4,
	OPCODE_GET_FEATURE = 8,
	OPCODE_SET_FEATURE = 9,
	STATUS_RESOURCE_ALLOCATION_FAILURE = 1,
	STATUS_UNSUPPORTED_OPCODE = 3,
	STATUS_ILLEGAL_PARAMETER = 5,
	FEATURE_DEVICE_ATTRIBUTES = 1,
	FEATURE_MAX_QUEUES_NUM = 2,
	FEATURE_STATELESS_OFFLOAD_CONFIG = 11,
	FEATURE_RSS_INDIRECTION_TABLE_CONFIG = 12,
	FEATURE_AENQ_CONFIG = 26,
	FEATURE_HOST_ATTR_CONFIG = 28,
	DIRECTION_RECEIVE = 2,
	RECEIVE_DESCRIPTOR = 16,
	IO_QUEUES = 2,
	IO_DEPTH = 256,
	IO_BUFFERS = 512,
};

/* How the stand-in answers admin commands. */
enum admin {
	/* It takes each command and completes none. */
	ADMIN_SILENT,
	/* It completes each command and states no I/O queue. */
	ADMIN_NO_QUEUES,
	/* It completes each command and states one I/O queue and no RSS table. */
	ADMIN_NO_RSS,
	/*
	 * As ADMIN_NO_RSS until the command that hands over a debug area: it
	 * takes that command and completes neither it nor a later one.
	 */
	ADMIN_NO_DEBUG_AREA_ANSWER,
	ADMIN_STARTS,
};

/* The count of addresses the device can hold, which `held` lists. */
#define HELD 6

struct device {
	uint8_t *page;
	enum admin admin;
	/* The resets the device takes. */
	unsigned takes;
	unsigned resets_seen;
	unsigned resets_taken;
	/* A taken reset whose end the driver has not written. */
	bool resetting;
	/* A reset the device gave no answer to, until the driver takes the request back. */
	bool ignoring;
	/* The last read request the device took, answered or not. */
	uint32_t answered;
	/* The device answers no register read once the admin queue's address is written. */
	bool mute;
	/* The device answers no register read at all. */
	bool deaf;
	/*
	 * The response address of a read request the device took and did not
	 * answer, zero where it holds none.
	 */
	uint64_t unanswered;
	/* The admin commands the device has taken since its last reset. */
	uint32_t taken;
	/* The device completes no command it takes from here on. */
	bool quiet;
	/* The two addresses of the host attributes command, zero where the device holds none. */
	uint64_t host_info;
	uint64_t debug_area;
	/* Held addresses that named no reserved zone at a reset the device took. */
	unsigned freed_at_reset;
	/* The names of the zones the device held at the last reset it took. */
	char let_go[HELD][RTE_MEMZONE_NAMESIZE];
	unsigned io_taken;
	unsigned io_refused;
	unsigned io_quiet_from;
	bool refuses_deletes;
	uint64_t io_cq[IO_QUEUES];
	uint64_t io_sq[IO_QUEUES];
	bool io_receive[IO_QUEUES];
	uint16_t io_depth[IO_QUEUES];
	uint32_t io_read[IO_QUEUES];
	uint64_t posted[IO_DEPTH];
	unsigned posts;
	atomic_bool stop;
};

static uint32_t load(const struct device *d, unsigned reg)
{
	return __atomic_load_n((const uint32_t *)(d->page + reg), __ATOMIC_SEQ_CST);
}

static void store(const struct device *d, unsigned reg, uint32_t value)
{
	__atomic_store_n((uint32_t *)(d->page + reg), value, __ATOMIC_SEQ_CST);
}

/* The address the driver wrote to the register pair at `reg`. */
static uint64_t address(const struct device *d, unsigned reg)
{
	return (uint64_t)load(d, reg + 4) << 32 | load(d, reg);
}

struct lookup {
	uint64_t address;
	const struct rte_memzone *zone;
};

static void zone_holds(const struct rte_memzone *zone, void *arg)
{
	struct lookup *lookup = arg;

	if (lookup->address >= zone->iova && lookup->address - zone->iova < zone->len) {
		lookup->zone = zone;
	}
}

/* The memory zone, reserved now, that `address` lies in, or null where it lies in none. */
static const struct rte_memzone *zone_of(uint64_t address)
{
	struct lookup lookup = {.address = address};

	rte_memzone_walk(zone_holds, &lookup);
	return lookup.zone;
}

/* Whether `address` lies in a memory zone that is reserved now. */
static bool reserved(uint64_t address)
{
	return zone_of(address) != NULL;
}

/*
 * The addresses the device holds, zero where it holds none: the submission
 * queue's, the completion queue's, the event queue's, the read response's,
 * the host information's and the debug area's. The device holds the read
 * response's by its register and, where the driver cleared that, by a
 * request it took and did not answer.
 */
static void held(const struct device *d, uint64_t out[HELD])
{
	out[0] = address(d, REG_AQ_BASE);
	out[1] = address(d, REG_ACQ_BASE);
	out[2] = address(d, REG_AENQ_BASE);
	out[3] = address(d, REG_MMIO_RESP);
	if (out[3] == 0) {
		out[3] = d->unanswered;
	}
	out[4] = d->host_info;
	out[5] = d->debug_area;
}

/* How many addresses the device holds, and through `freed` how many of them name no reserved zone. */
static unsigned holds(const struct device *d, unsigned *freed)
{
	uint64_t addresses[HELD];
	unsigned i, count = 0;

	held(d, addresses);
	*freed = 0;
	for (i = 0; i < HELD; i++) {
		if (addresses[i] != 0) {
			count++;
			*freed += !reserved(addresses[i]);
		}
	}
	return count;
}

/*
 * Keeps, in the device's `let_go`, the name of the zone of each address the
 * device holds now, and no name for an address that names none. A zone's name
 * is its identity: the driver gives each zone of a port its own.
 */
static void names_held(struct device *d)
{
	uint64_t addresses[HELD];
	unsigned i;

	held(d, addresses);
	memset(d->let_go, 0, sizeof(d->let_go));
	for (i = 0; i < HELD; i++) {
		const struct rte_memzone *zone = addresses[i] != 0 ? zone_of(addresses[i]) : NULL;

		if (zone != NULL) {
			snprintf(d->let_go[i], sizeof(d->let_go[i]), "%s", zone->name);
		}
	}
}

/* How many of the zones named in the device's `let_go` are reserved now. */
static unsigned still_reserved(const struct device *d)
{
	unsigned i, count = 0;

	for (i = 0; i < HELD; i++) {
		count += d->let_go[i][0] != '\0' && rte_memzone_lookup(d->let_go[i]) != NULL;
	}
	return count;
}

/*
 * The reset handshake: the driver sets the reset bit, waits for the device
 * to show the reset in progress, clears the bit and waits for the device to
 * show it done. A reset the device takes reads the zones first and shows
 * itself in progress last, so the driver, which waits for that, frees
 * nothing between the two. The device then lets go of every address but the
 * read response's, which the driver writes again behind the reset's write.
 * It keeps the names of the zones it held at the reset, the read response's
 * among them: those are the zones a driver frees behind the reset.
 */
static void reset(struct device *d)
{
	bool asked = (load(d, REG_DEV_CTL) & DEV_CTL_RESET) != 0;
	unsigned freed;

	if (asked && !d->resetting && !d->ignoring) {
		d->resets_seen++;
		if (d->resets_taken == d->takes) {
			d->ignoring = true;
			return;
		}
		d->resets_taken++;
		holds(d, &freed);
		d->freed_at_reset += freed;
		names_held(d);
		store(d, REG_AQ_BASE, 0);
		store(d, REG_AQ_BASE + 4, 0);
		store(d, REG_ACQ_BASE, 0);
		store(d, REG_ACQ_BASE + 4, 0);
		store(d, REG_AENQ_BASE, 0);
		store(d, REG_AENQ_BASE + 4, 0);
		store(d, REG_AQ_DB, 0);
		d->host_info = 0;
		d->debug_area = 0;
		memset(d->io_cq, 0, sizeof(d->io_cq));
		memset(d->io_sq, 0, sizeof(d->io_sq));
		memset(d->io_read, 0, sizeof(d->io_read));
		d->posts = 0;
		d->taken = 0;
		d->quiet = false;
		d->unanswered = 0;
		d->resetting = true;
		store(d, REG_DEV_STS, DEV_STS_READY | DEV_STS_RESET_IN_PROGRESS);
	} else if (!asked && d->resetting) {
		d->resetting = false;
		store(d, REG_DEV_STS, DEV_STS_READY);
	} else if (!asked) {
		d->ignoring = false;
	}
}

/*
 * The read-less register read: the request names a register in its high half
 * and a request number in its low half, and the device writes the register,
 * its value and then the number to the response buffer, whose number the
 * driver polls.
 *
 * A mute device takes a request that comes behind the driver's write of the
 * admin queue's address, and a deaf device every request, and writes no
 * response. It holds the address the
 * response would go to until a reset it takes: the driver's timeout takes
 * no request back, and a later write of the address register does not reach
 * a request the device took before.
 */
static void read_less(struct device *d)
{
	uint32_t request = load(d, REG_MMIO_REG_READ);
	uint8_t *response = (uint8_t *)(uintptr_t)address(d, REG_MMIO_RESP);
	uint16_t reg = request >> 16;
	uint32_t value;

	if (request == d->answered || response == NULL) {
		return;
	}
	d->answered = request;
	if (d->deaf || (d->mute && address(d, REG_AQ_BASE) != 0)) {
		d->unanswered = (uint64_t)(uintptr_t)response;
		return;
	}
	value = reg <= PAGE - sizeof(value) ? load(d, reg) : 0;
	memcpy(response + 2, &reg, sizeof(reg));
	memcpy(response + 4, &value, sizeof(value));
	__atomic_store_n((uint16_t *)response, (uint16_t)request, __ATOMIC_SEQ_CST);
}

static void put16(uint8_t *entry, unsigned offset, uint16_t value)
{
	memcpy(entry + offset, &value, sizeof(value));
}

static void put32(uint8_t *entry, unsigned offset, uint32_t value)
{
	memcpy(entry + offset, &value, sizeof(value));
}

/* The memory address at `offset` of a command: 32 low bits, then 16 high ones. */
static uint64_t command_address(const uint8_t *command, unsigned offset)
{
	uint32_t low;
	uint16_t high;

	memcpy(&low, command + offset, sizeof(low));
	memcpy(&high, command + offset + 4, sizeof(high));
	return (uint64_t)high << 32 | low;
}

/*
 * The device's answer to a read of `feature`, whose fields start behind the
 * completion's eight common bytes. The attributes state the three features
 * a probe cannot go on without, 48 address bits, a hardware address and an
 * MTU. The queue limits are zero unless the stand-in states one I/O queue:
 * then one submission and one completion queue of 1024 entries, 96 header
 * bytes and 32 descriptors a packet each way.
 */
static void feature(const struct device *d, uint8_t feature, uint8_t *answer)
{
	if (feature == FEATURE_DEVICE_ATTRIBUTES) {
		put32(answer, 16,
		      1u << FEATURE_MAX_QUEUES_NUM | 1u << FEATURE_STATELESS_OFFLOAD_CONFIG |
			      1u << FEATURE_AENQ_CONFIG |
			      (d->admin == ADMIN_STARTS ? 1u << FEATURE_RSS_INDIRECTION_TABLE_CONFIG : 0));
		put32(answer, 24, 48);
		put32(answer, 28, 48);
		answer[32] = 2;
		answer[37] = 1;
		put32(answer, 40, 1500);
	} else if (feature == FEATURE_MAX_QUEUES_NUM &&
		   (d->admin == ADMIN_NO_RSS || d->admin == ADMIN_NO_DEBUG_AREA_ANSWER ||
		    d->admin == ADMIN_STARTS)) {
		put32(answer, 8, 1);
		put32(answer, 12, 1024);
		put32(answer, 16, 1);
		put32(answer, 20, 1024);
		put32(answer, 32, 96);
		put16(answer, 36, 32);
		put16(answer, 38, 32);
	} else if (feature == FEATURE_RSS_INDIRECTION_TABLE_CONFIG && d->admin == ADMIN_STARTS) {
		put16(answer, 8, 1);
		put16(answer, 10, 1);
	}
}

static void io_command(struct device *d, const uint8_t *command, uint8_t *answer)
{
	unsigned ordinal = ++d->io_taken;
	bool create = command[2] == OPCODE_CREATE_CQ || command[2] == OPCODE_CREATE_SQ;
	uint16_t queue;

	if (d->io_quiet_from != 0 && ordinal >= d->io_quiet_from) {
		d->quiet = true;
	}
	if (ordinal == d->io_refused) {
		answer[2] = STATUS_RESOURCE_ALLOCATION_FAILURE;
		return;
	}
	if (!create && (d->refuses_deletes || d->quiet)) {
		answer[2] = STATUS_ILLEGAL_PARAMETER;
		return;
	}
	if (command[2] == OPCODE_CREATE_CQ) {
		for (queue = 0; queue < IO_QUEUES - 1 && d->io_cq[queue] != 0; queue++) {
		}
		d->io_cq[queue] = command_address(command, 12);
		put16(answer, 8, queue);
		memcpy(answer + 10, command + 6, 2);
		put32(answer, 20, REG_IO_CQ_UNMASK + 4 * queue);
		return;
	}
	memcpy(&queue, command + (command[2] == OPCODE_CREATE_SQ ? 8 : 4), sizeof(queue));
	if (queue >= IO_QUEUES) {
		answer[2] = STATUS_ILLEGAL_PARAMETER;
	} else if (command[2] == OPCODE_CREATE_SQ) {
		d->io_sq[queue] = command_address(command, 12);
		d->io_receive[queue] = command[4] >> 5 == DIRECTION_RECEIVE;
		memcpy(&d->io_depth[queue], command + 10, 2);
		d->io_read[queue] = 0;
		store(d, REG_IO_SQ_DB + 4 * queue, 0);
		put16(answer, 8, queue);
		put32(answer, 12, REG_IO_SQ_DB + 4 * queue);
	} else if (command[2] == OPCODE_DESTROY_SQ) {
		d->io_sq[queue] = 0;
		d->posts = d->io_receive[queue] ? 0 : d->posts;
	} else {
		d->io_cq[queue] = 0;
	}
}

static void receive(struct device *d)
{
	unsigned queue;

	for (queue = 0; queue < IO_QUEUES; queue++) {
		const uint8_t *ring = (const uint8_t *)(uintptr_t)d->io_sq[queue];
		uint32_t posted = load(d, REG_IO_SQ_DB + 4 * queue);

		if (ring == NULL || !d->io_receive[queue] || d->io_depth[queue] == 0) {
			continue;
		}
		for (; d->io_read[queue] != posted && d->posts < IO_DEPTH; d->io_read[queue]++) {
			const uint8_t *descriptor =
				ring + RECEIVE_DESCRIPTOR * (d->io_read[queue] % d->io_depth[queue]);

			d->posted[d->posts++] = command_address(descriptor, 8);
		}
	}
}

/*
 * The admin queue: the doorbell holds the count of commands the driver has
 * submitted. The device takes each command in order, and with it what the
 * command hands over: the host attributes command hands the device the
 * addresses of the host information and of the debug area. Unless the device
 * is quiet, each command gets one completion, in the slot of its number. A
 * completion names its command and holds the phase in its fourth byte, which
 * starts at one and flips each time the queue wraps; the driver polls that
 * byte, so the device writes it last. A quiet device takes a command and
 * writes no completion, as a device does whose answer comes behind the
 * driver's timeout.
 *
 * The device reads the doorbell first and the queues' addresses only behind a
 * doorbell that shows a new command. The driver writes both words of each
 * address ahead of its first command, so behind such a doorbell each address
 * is whole. Read ahead of the doorbell, an address could be one word from
 * ahead of the driver's write and one from behind it.
 */
static void admin(struct device *d)
{
	uint32_t submitted = load(d, REG_AQ_DB);
	const uint8_t *submission;
	uint8_t *completion;
	uint32_t depth;

	if (d->taken == submitted) {
		return;
	}
	submission = (const uint8_t *)(uintptr_t)address(d, REG_AQ_BASE);
	completion = (uint8_t *)(uintptr_t)address(d, REG_ACQ_BASE);
	depth = load(d, REG_AQ_CAPS) & 0xffff;
	if (submission == NULL || completion == NULL || depth == 0) {
		return;
	}
	while (d->taken != submitted) {
		const uint8_t *command = submission + ENTRY * (d->taken % depth);
		uint8_t *entry = completion + ENTRY * (d->taken % depth);
		uint8_t answer[ENTRY] = {0};
		uint8_t phase = (d->taken / depth) % 2 == 0;
		uint16_t id;

		memcpy(&id, command, sizeof(id));
		put16(answer, 0, id & 0xfff);
		if (command[2] == OPCODE_GET_FEATURE) {
			feature(d, command[17], answer);
		} else if (command[2] == OPCODE_SET_FEATURE && command[17] == FEATURE_HOST_ATTR_CONFIG) {
			d->host_info = command_address(command, 20);
			d->debug_area = command_address(command, 28);
			d->quiet |= d->admin == ADMIN_NO_DEBUG_AREA_ANSWER && d->debug_area != 0;
		} else if (d->admin == ADMIN_STARTS && command[2] == OPCODE_SET_FEATURE &&
			   command[17] == FEATURE_AENQ_CONFIG) {
		} else if (d->admin == ADMIN_STARTS && command[2] >= OPCODE_CREATE_SQ &&
			   command[2] <= OPCODE_DESTROY_CQ) {
			io_command(d, command, answer);
		} else {
			answer[2] = STATUS_UNSUPPORTED_OPCODE;
		}
		d->taken++;
		if (d->admin == ADMIN_SILENT || d->quiet) {
			continue;
		}
		put16(answer, 6, (uint16_t)d->taken);
		memcpy(entry, answer, 3);
		memcpy(entry + 4, answer + 4, ENTRY - 4);
		__atomic_store_n(entry + 3, phase, __ATOMIC_SEQ_CST);
	}
}

static void *device_thread(void *arg)
{
	struct device *d = arg;

	while (!atomic_load(&d->stop)) {
		reset(d);
		read_less(d);
		admin(d);
		receive(d);
		sched_yield();
	}
	return NULL;
}

static int refused(const char *reason)
{
	fprintf(stderr, "ena-probe: %s\n", reason);
	return 2;
}

/*
 * The capabilities the stand-in states: its address bits, and a reset
 * timeout and an admin command timeout of `reset` and `admin` units of
 * 100 ms.
 */
static uint32_t capabilities(unsigned reset, unsigned admin)
{
	return reset << 1 | ADDRESS_BITS << 8 | admin << 16;
}

static const struct {
	const char *word;
	unsigned refused;
	unsigned quiet_from;
	bool refuses_deletes;
} STARTS[] = {
	{"start-silent-cq", 0, 3, false},
	{"start-silent-sq", 0, 4, false},
	{"start-refused", 3, 0, false},
	{"start-refused-deletes", 3, 0, true},
	{"start-stop-close", 0, 0, false},
	{"start-stop-reset-close", 0, 0, false},
	{"start-stop-rings", 0, 0, false},
	{"start-stop-refused-deletes", 0, 0, true},
	{"start-stop-silent-deletes", 0, 5, false},
};

struct started {
	uint16_t port;
	struct rte_mempool *pool;
	unsigned zones;
	int rc;
};

static void count_zone(const struct rte_memzone *zone, void *count)
{
	(void)zone;
	++*(unsigned *)count;
}

static unsigned zones(void)
{
	unsigned count = 0;

	rte_memzone_walk(count_zone, &count);
	return count;
}

static unsigned io_rings(const struct device *d, unsigned *freed)
{
	unsigned queue, count = 0;

	*freed = 0;
	for (queue = 0; queue < IO_QUEUES; queue++) {
		if (d->io_cq[queue] != 0) {
			count++;
			*freed += !reserved(d->io_cq[queue]);
		}
		if (d->io_sq[queue] != 0) {
			count++;
			*freed += !reserved(d->io_sq[queue]);
		}
	}
	return count;
}

static int start(const char *name, struct started *started)
{
	static struct rte_eth_conf conf;

	if (rte_eth_dev_get_port_by_name(name, &started->port) != 0) {
		return refused("the probe left no port");
	}
	/* The driver's stop stops its watchdog timer, which needs the timer library's state. */
	rte_timer_subsystem_init();
	started->pool = rte_pktmbuf_pool_create("ena-start-rx", IO_BUFFERS, 0, 0,
						RTE_MBUF_DEFAULT_BUF_SIZE, SOCKET_ID_ANY);
	if (started->pool == NULL || rte_eth_dev_configure(started->port, 1, 1, &conf) != 0 ||
	    rte_eth_tx_queue_setup(started->port, 0, IO_DEPTH, SOCKET_ID_ANY, NULL) != 0 ||
	    rte_eth_rx_queue_setup(started->port, 0, IO_DEPTH, SOCKET_ID_ANY, NULL,
				   started->pool) != 0) {
		return refused("the port did not configure");
	}
	started->zones = zones();
	started->rc = rte_eth_dev_start(started->port);
	return 0;
}

/* The caller joins the device thread before report() reads queue and buffer counts. */
static void report(const struct device *d, const struct started *started)
{
	unsigned freed, rings = io_rings(d, &freed);

	printf("start: %d\n", started->rc);
	printf("rings-held: %u\n", rings);
	printf("rings-freed: %u\n", freed);
	printf("buffers-held: %u\n", d->posts);
	printf("buffers-out: %u\n", rte_mempool_in_use_count(started->pool));
	printf("zones-kept: %d\n", (int)(zones() - started->zones));
	printf("stop: %d\n", rte_eth_dev_stop(started->port));
	printf("zones-kept-behind-the-stop: %d\n", (int)(zones() - started->zones));
	printf("buffers-out-behind-the-stop: %u\n", rte_mempool_in_use_count(started->pool));
	printf("close: %d\n", rte_eth_dev_close(started->port));
	rings = io_rings(d, &freed);
	printf("rings-kept-behind-the-close: %u\n", rings - freed);
}

int spdk_sys_eth_register_read(uint16_t port_id, uint64_t offset, uint32_t *value);
int spdk_sys_eth_register_write(uint16_t port_id, uint64_t offset, uint32_t value);
void *spdk_sys_eth_receive_completions(uint16_t port_id, size_t len);

static int awaited(uint16_t port, uint32_t in_progress)
{
	uint32_t status;
	unsigned i;

	for (i = 0; i < 1000; i++) {
		if (spdk_sys_eth_register_read(port, REG_DEV_STS, &status) != 0) {
			return refused("the status did not read");
		}
		if ((status & DEV_STS_RESET_IN_PROGRESS) == in_progress) {
			return 0;
		}
		usleep(1000);
	}
	return refused("the status did not change");
}

int spdk_sys_keep_pages(void);
void eal_memalloc_mem_event_notify(enum rte_mem_event event, const void *start, size_t len);

static int kept_pages(void)
{
	const struct rte_memzone *zone = rte_memzone_reserve_aligned("kept-pages", 4 * PAGE, SOCKET_ID_ANY, 0, PAGE);
	struct rte_memseg *pages[3];
	unsigned i;

	if (zone == NULL) {
		return refused("no zone of four pages");
	}
	for (i = 0; i < 3; i++) {
		pages[i] = rte_mem_virt2memseg((char *)zone->addr + i * PAGE, NULL);
		if (pages[i] == NULL || pages[i]->hugepage_sz != PAGE) {
			return refused("the zone does not lie in pages of 4 KiB");
		}
		pages[i]->flags = 0;
	}
	eal_memalloc_mem_event_notify(RTE_MEM_EVENT_ALLOC, pages[0]->addr, 2 * PAGE);
	for (i = 0; i < 3; i++) {
		printf("page-%u-kept: %d\n", i, (pages[i]->flags & RTE_MEMSEG_FLAG_DO_NOT_FREE) != 0);
	}
	return 0;
}

static int rings(const struct device *d, const struct started *started)
{
	unsigned receive = d->io_receive[0] ? 0 : 1;
	const void *ring = spdk_sys_eth_receive_completions(started->port, 16 * IO_DEPTH);
	const struct rte_memzone *given = zone_of(d->io_cq[receive]);

	printf("start: %d\n", started->rc);
	printf("receive-completions-found: %d\n", given != NULL && ring == given->addr);
	printf("of-another-length: %d\n", spdk_sys_eth_receive_completions(started->port, 16) != NULL);
	printf("of-another-port: %d\n",
	       spdk_sys_eth_receive_completions(started->port + 1, 16 * IO_DEPTH) != NULL);
	printf("stop: %d\n", rte_eth_dev_stop(started->port));
	printf("behind-the-stop: %d\n",
	       spdk_sys_eth_receive_completions(started->port, 16 * IO_DEPTH) != NULL);
	return 0;
}

static int neighbours(const struct device *d)
{
	static const size_t rings[] = {4096, 4096, 4096, 2048};
	char name[RTE_MEMZONE_NAMESIZE];
	const struct rte_memzone *zone;
	unsigned i, queue, given = 0;

	for (i = 0; i < RTE_DIM(rings); i++) {
		snprintf(name, sizeof(name), "neighbour_%u", i);
		if (rte_memzone_reserve_aligned(name, rings[i], SOCKET_ID_ANY,
						RTE_MEMZONE_IOVA_CONTIG, RTE_CACHE_LINE_SIZE) == NULL) {
			return -1;
		}
	}
	for (queue = 0; queue < IO_QUEUES; queue++) {
		zone = zone_of(d->io_cq[queue]);
		given += zone != NULL && strncmp(zone->name, "neighbour_", 10) == 0;
		zone = zone_of(d->io_sq[queue]);
		given += zone != NULL && strncmp(zone->name, "neighbour_", 10) == 0;
	}
	return (int)given;
}

static int stopped(const struct device *d, const struct started *started, bool resets)
{
	unsigned freed, holding;
	uint32_t low, high;

	printf("start: %d\n", started->rc);
	printf("stop: %d\n", rte_eth_dev_stop(started->port));
	printf("rings-behind-the-stop: %u\n", io_rings(d, &freed));
	printf("rings-freed-behind-the-stop: %u\n", freed);
	printf("rings-given-to-a-neighbour: %d\n", neighbours(d));
	if (resets) {
		if (spdk_sys_eth_register_write(started->port, REG_DEV_CTL, DEV_CTL_RESET) != 0 ||
		    awaited(started->port, DEV_STS_RESET_IN_PROGRESS) != 0 ||
		    spdk_sys_eth_register_write(started->port, REG_DEV_CTL, 0) != 0 ||
		    awaited(started->port, 0) != 0) {
			return refused("the reset did not complete");
		}
	}
	if (spdk_sys_eth_register_read(started->port, REG_AENQ_BASE, &low) != 0 ||
	    spdk_sys_eth_register_read(started->port, REG_AENQ_BASE + 4, &high) != 0) {
		return refused("the event queue's address did not read");
	}
	printf("event-queue-ahead-of-the-close: %d\n", low != 0 || high != 0);
	printf("close: %d\n", rte_eth_dev_close(started->port));
	holding = holds(d, &freed);
	printf("held-behind-the-close: %u\n", holding);
	printf("freed-behind-the-close: %u\n", freed);
	return 0;
}

int main(int argc, char **argv)
{
	struct spdk_env_opts opts = {.opts_size = sizeof(opts)};
	static struct rte_pci_device pci;
	static struct device device;
	static struct rte_devargs polled = {.args = "control_path_poll_interval=1000"};
	struct started started = {0};
	bool starts = false;
	struct rte_pci_driver *driver;
	unsigned freed, holding;
	unsigned i;
	unsigned admin_timeout;
	uint32_t controller = CONTROLLER_VERSION;
	sigset_t alarms;
	cpu_set_t cpus;
	pthread_t thread;
	int rc;

	if (argc != 3 && argc != 4) {
		return refused(
			"usage: silent|no-queues|no-rss|no-debug-area-answer|no-event-queue|deaf|old-version|start-silent-cq|start-silent-sq|start-refused|start-refused-deletes RESETS [mute]");
	}
	if (argc == 4 && strcmp(argv[3], "mute") != 0) {
		return refused("the third word is not mute");
	}
	device.mute = argc == 4;
	for (i = 0; i < sizeof(STARTS) / sizeof(STARTS[0]); i++) {
		if (strcmp(argv[1], STARTS[i].word) == 0) {
			starts = true;
			device.admin = ADMIN_STARTS;
			device.io_refused = STARTS[i].refused;
			device.io_quiet_from = STARTS[i].quiet_from;
			device.refuses_deletes = STARTS[i].refuses_deletes;
		}
	}
	if (starts) {
	} else if (strcmp(argv[1], "no-queues") == 0) {
		device.admin = ADMIN_NO_QUEUES;
	} else if (strcmp(argv[1], "no-rss") == 0) {
		device.admin = ADMIN_NO_RSS;
	} else if (strcmp(argv[1], "no-debug-area-answer") == 0) {
		device.admin = ADMIN_NO_DEBUG_AREA_ANSWER;
	} else if (strcmp(argv[1], "deaf") == 0) {
		device.deaf = true;
	} else if (strcmp(argv[1], "old-version") == 0) {
		controller = CONTROLLER_VERSION_REFUSED;
	} else if (strcmp(argv[1], "silent") != 0 && strcmp(argv[1], "no-event-queue") != 0 &&
		   strcmp(argv[1], "kept-pages") != 0) {
		return refused("the first word names no stand-in");
	}
	device.takes = (unsigned)strtoul(argv[2], NULL, 10);
	/*
	 * The alarm bounds the program's life: it ends the process, and its
	 * thread with it, whatever else holds. A wait the driver waits out on
	 * these paths is 200 ms, for a register read whose answer does not
	 * come, or the timeout the capabilities state for a reset or an admin
	 * command the device leaves without an answer: 3.1 s for a reset, and
	 * for a command 1.5 s in a run whose device completed an earlier one
	 * and 100 ms in a run whose device completes none. A probe meets a
	 * handful of those waits and ends within about five seconds, a
	 * twelfth of the alarm.
	 *
	 * A disposition that ignores the alarm's signal and a mask that
	 * blocks it both pass from the process that started this one, so the
	 * alarm is armed behind the signal's default action and with the
	 * signal unblocked.
	 */
	if (signal(SIGALRM, SIG_DFL) == SIG_ERR || sigemptyset(&alarms) != 0 ||
	    sigaddset(&alarms, SIGALRM) != 0 ||
	    pthread_sigmask(SIG_UNBLOCK, &alarms, NULL) != 0) {
		return refused("the alarm's signal cannot be set to end the process");
	}
	alarm(60);
	/*
	 * The environment pins this thread to one core. The device's thread
	 * runs where the process could before; where that cannot be set, the
	 * two threads share the core.
	 */
	if (sched_getaffinity(0, sizeof(cpus), &cpus) != 0) {
		return refused("the process's cores cannot be read");
	}
	spdk_env_opts_init(&opts);
	opts.name = "spdk-sys-ena-probe";
	opts.no_pci = true;
	opts.no_huge = true;
	opts.mem_size = 64;
	opts.shm_id = -1;
	if (spdk_sys_keep_pages() != 0) {
		return refused("the event of the library's memory did not register");
	}
	if (spdk_env_init(&opts) != 0) {
		return refused("the environment did not initialize");
	}
	if (strcmp(argv[1], "kept-pages") == 0) {
		return kept_pages();
	}
	driver = spdk_sys_pci_driver("net_ena");
	if (driver == NULL) {
		return refused("the PCI bus lists no driver net_ena");
	}
	if (posix_memalign((void **)&device.page, PAGE, PAGE) != 0) {
		return refused("no memory for the register page");
	}
	memset(device.page, 0, PAGE);
	store(&device, REG_VERSION, 2u << 8);
	store(&device, REG_CONTROLLER_VERSION, controller);
	/*
	 * A run states one value of each timeout. Every run states the long
	 * reset timeout, which the driver waits out where the device leaves a
	 * reset without an answer. A run whose device completes an admin
	 * command states the long admin timeout, which the driver waits out
	 * where the device leaves a later command without an answer. The
	 * short value is for a run whose device completes no command.
	 */
	admin_timeout = device.admin == ADMIN_SILENT ? TIMEOUT_WAITED_OUT : ADMIN_TIMEOUT_ANSWERED;
	store(&device, REG_CAPS, capabilities(RESET_TIMEOUT_ANSWERED, admin_timeout));
	store(&device, REG_DEV_STS, DEV_STS_READY);

	snprintf(pci.name, sizeof(pci.name), "0000:00:05.0");
	pci.device.name = pci.name;
	pci.device.numa_node = SOCKET_ID_ANY;
	pci.device.bus = &rte_pci_bus.bus;
	pci.addr.devid = 5;
	pci.id.vendor_id = 0x1d0f;
	pci.id.device_id = 0xec20;
	pci.id.class_id = 0x020000;
	pci.mem_resource[0].addr = device.page;
	pci.mem_resource[0].len = PAGE;
	pci.intr_handle = rte_intr_instance_alloc(RTE_INTR_INSTANCE_F_PRIVATE);
	pci.driver = driver;
	pci.kdrv = RTE_PCI_KDRV_UIO_GENERIC;
	pci.device.driver = &driver->driver;
	/* During start runs, the driver polls for admin command completions from the stand-in. */
	pci.device.devargs = starts ? &polled : NULL;
	if (pci.intr_handle == NULL) {
		return refused("no interrupt instance");
	}
	/*
	 * The driver names its zones by the port and a count, and the event
	 * queue's is the fifth of a probe, behind the metrics buffer, the read
	 * response, the submission queue and the completion queue. A zone of
	 * that name makes the event queue's reservation fail, behind the
	 * driver's write of the two queues' addresses. Under a driver that
	 * names or orders its zones otherwise the name fails another
	 * reservation or none, and the probe returns another error or writes
	 * no second reset.
	 */
	if (strcmp(argv[1], "no-event-queue") == 0 &&
	    rte_memzone_reserve("ena_p0_mz4", ENTRY, SOCKET_ID_ANY, 0) == NULL) {
		return refused("the event queue's zone name cannot be reserved");
	}
	if (pthread_create(&thread, NULL, device_thread, &device) != 0) {
		return refused("the device's thread did not start");
	}
	pthread_setaffinity_np(thread, sizeof(cpus), &cpus);
	rc = driver->probe(driver, &pci);
	if (starts && rc == 0 && start(pci.name, &started) != 0) {
		return 2;
	}
	if (rc == 0 && strncmp(argv[1], "start-stop-", 11) == 0) {
		rc = strcmp(argv[1], "start-stop-rings") == 0
			     ? rings(&device, &started)
			     : stopped(&device, &started, strcmp(argv[1], "start-stop-close") != 0);
		fflush(stdout);
		_exit(rc);
	}
	atomic_store(&device.stop, true);
	pthread_join(thread, NULL);

	holding = holds(&device, &freed);
	printf("probe: %d\n", rc);
	printf("resets-seen: %u\n", device.resets_seen);
	printf("resets-taken: %u\n", device.resets_taken);
	printf("freed-at-a-reset: %u\n", device.freed_at_reset);
	printf("held-at-the-return: %u\n", holding);
	printf("freed-at-the-return: %u\n", freed);
	printf("reserved-behind-the-reset: %u\n", still_reserved(&device));
	if (starts && rc == 0) {
		report(&device, &started);
	}
	return 0;
}
