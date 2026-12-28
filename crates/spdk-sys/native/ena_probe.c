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
#include <rte_memzone.h>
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
};

enum {
	DEV_CTL_RESET = 0x1,
	DEV_STS_READY = 0x1,
	DEV_STS_RESET_IN_PROGRESS = 0x8,
	/*
	 * The two timeouts the capabilities state, in units of 100 ms, one
	 * value of each for a run. A run whose device answers a reset states
	 * the largest value the reset timeout's field holds, 3.1 s, and a run
	 * whose device completes an admin command the largest of the admin
	 * timeout's, 1.5 s: an answer that comes late, where the device's
	 * thread lost a turn on a loaded host, still comes inside it. Where
	 * such a run leaves a later reset or command without an answer, the
	 * driver waits that long timeout out, once for each such wait. A run
	 * whose device answers no reset, or completes no command, states one
	 * unit for that timeout, which the driver waits out. The driver's
	 * wait for a register read's answer is its own 200 ms, which no
	 * capability states.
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
	OPCODE_GET_FEATURE = 8,
	OPCODE_SET_FEATURE = 9,
	STATUS_UNSUPPORTED_OPCODE = 3,
	FEATURE_DEVICE_ATTRIBUTES = 1,
	FEATURE_MAX_QUEUES_NUM = 2,
	FEATURE_STATELESS_OFFLOAD_CONFIG = 11,
	FEATURE_AENQ_CONFIG = 26,
	FEATURE_HOST_ATTR_CONFIG = 28,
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
			      1u << FEATURE_AENQ_CONFIG);
		put32(answer, 24, 48);
		put32(answer, 28, 48);
		answer[32] = 2;
		answer[37] = 1;
		put32(answer, 40, 1500);
	} else if (feature == FEATURE_MAX_QUEUES_NUM &&
		   (d->admin == ADMIN_NO_RSS || d->admin == ADMIN_NO_DEBUG_AREA_ANSWER)) {
		put32(answer, 8, 1);
		put32(answer, 12, 1024);
		put32(answer, 16, 1);
		put32(answer, 20, 1024);
		put32(answer, 32, 96);
		put16(answer, 36, 32);
		put16(answer, 38, 32);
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

int main(int argc, char **argv)
{
	struct spdk_env_opts opts = {.opts_size = sizeof(opts)};
	static struct rte_pci_device pci;
	static struct device device;
	struct rte_pci_driver *driver;
	unsigned freed, holding;
	unsigned reset_timeout, admin_timeout;
	uint32_t controller = CONTROLLER_VERSION;
	sigset_t alarms;
	cpu_set_t cpus;
	pthread_t thread;
	int rc;

	if (argc != 3 && argc != 4) {
		return refused(
			"usage: silent|no-queues|no-rss|no-debug-area-answer|no-event-queue|deaf|old-version RESETS [mute]");
	}
	if (argc == 4 && strcmp(argv[3], "mute") != 0) {
		return refused("the third word is not mute");
	}
	device.mute = argc == 4;
	if (strcmp(argv[1], "no-queues") == 0) {
		device.admin = ADMIN_NO_QUEUES;
	} else if (strcmp(argv[1], "no-rss") == 0) {
		device.admin = ADMIN_NO_RSS;
	} else if (strcmp(argv[1], "no-debug-area-answer") == 0) {
		device.admin = ADMIN_NO_DEBUG_AREA_ANSWER;
	} else if (strcmp(argv[1], "deaf") == 0) {
		device.deaf = true;
	} else if (strcmp(argv[1], "old-version") == 0) {
		controller = CONTROLLER_VERSION_REFUSED;
	} else if (strcmp(argv[1], "silent") != 0 && strcmp(argv[1], "no-event-queue") != 0) {
		return refused("the first word names no stand-in");
	}
	device.takes = (unsigned)strtoul(argv[2], NULL, 10);
	/*
	 * The alarm bounds the program's life: it ends the process, and its
	 * thread with it, whatever else holds. A wait the driver waits out on
	 * these paths is 200 ms, for a register read whose answer does not
	 * come, or the timeout the capabilities state for a reset or an admin
	 * command the device leaves without an answer: 3.1 s or 1.5 s in a
	 * run whose device answered an earlier one, and 100 ms in a run whose
	 * device answers none of that kind. A probe meets a handful of those
	 * waits and ends within about five seconds, a twelfth of the alarm.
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
	if (spdk_env_init(&opts) != 0) {
		return refused("the environment did not initialize");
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
	 * A run states one value of each timeout. The device answers a reset
	 * where it takes one, and an admin command where it completes one,
	 * and such a run states the long timeout, which the driver waits out
	 * where the device leaves a later reset or command without an answer.
	 * The short value is for a run whose device is to take no reset, and
	 * for one whose device completes no command.
	 */
	reset_timeout = device.takes == 0 ? TIMEOUT_WAITED_OUT : RESET_TIMEOUT_ANSWERED;
	admin_timeout = device.admin == ADMIN_SILENT ? TIMEOUT_WAITED_OUT : ADMIN_TIMEOUT_ANSWERED;
	store(&device, REG_CAPS, capabilities(reset_timeout, admin_timeout));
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
	return 0;
}
