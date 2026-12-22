#define _GNU_SOURCE
/* The harness registers an in-process NVMe controller with SPDK's PCI layer through
 * spdk_pci_hook_device. The register file is memory, and I/O addresses are virtual addresses. */
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <linux/perf_event.h>

#include <spdk/env.h>
#include <spdk/nvme.h>
#include <spdk/nvme_spec.h>

#define BAR_SIZE 0x4000u
#define MAX_Q 4
#define REG_CC 0x14
#define REG_CSTS 0x1c
#define REG_AQA 0x24
#define REG_ASQ 0x28
#define REG_ACQ 0x30
#define REG_DB 0x1000

struct fake_queue {
	uint64_t sq_base, cq_base;
	uint32_t sq_size, cq_size;
	uint32_t sq_head, cq_tail;
	uint16_t phase;
	bool sq_live, cq_live;
};

static uint8_t *g_bar;
static uint8_t g_cfg[4096];
static struct fake_queue g_q[MAX_Q];
static bool g_enabled;
static uint64_t g_sectors = 1ull << 27;
static bool g_fill;
static uint64_t g_io_done, g_admin_done;
static struct spdk_pci_device g_dev;

static inline uint32_t reg32(uint32_t off) { return *(volatile uint32_t *)(g_bar + off); }
static inline uint64_t reg64(uint32_t off) { return *(volatile uint64_t *)(g_bar + off); }
static inline void set32(uint32_t off, uint32_t v) { *(volatile uint32_t *)(g_bar + off) = v; }

static int fake_map_bar(struct spdk_pci_device *dev, uint32_t bar, void **addr, uint64_t *phys, uint64_t *size)
{
	(void)dev;
	if (bar != 0) {
		return -1;
	}
	*addr = g_bar;
	*phys = (uint64_t)(uintptr_t)g_bar;
	*size = BAR_SIZE;
	return 0;
}

static int fake_unmap_bar(struct spdk_pci_device *dev, uint32_t bar, void *addr)
{
	(void)dev; (void)bar; (void)addr;
	return 0;
}

static int fake_cfg_read(struct spdk_pci_device *dev, void *value, uint32_t len, uint32_t offset)
{
	(void)dev;
	if (offset + len > sizeof(g_cfg)) {
		return -1;
	}
	memcpy(value, g_cfg + offset, len);
	return 0;
}

static int fake_cfg_write(struct spdk_pci_device *dev, void *value, uint32_t len, uint32_t offset)
{
	(void)dev;
	if (offset + len > sizeof(g_cfg)) {
		return -1;
	}
	memcpy(g_cfg + offset, value, len);
	return 0;
}

/* Sets every byte the PRPs of `cmd` name over `len` bytes to `byte`. */
static void prp_fill(const struct spdk_nvme_cmd *cmd, uint64_t len, uint8_t byte)
{
	uint64_t prp1 = cmd->dptr.prp.prp1, prp2 = cmd->dptr.prp.prp2;
	uint64_t first = 4096 - (prp1 & 4095);
	if (first > len) {
		first = len;
	}
	memset((void *)(uintptr_t)prp1, byte, first);
	len -= first;
	if (len == 0) {
		return;
	}
	if (len <= 4096) {
		memset((void *)(uintptr_t)prp2, byte, len);
		return;
	}
	const uint64_t *list = (const uint64_t *)(uintptr_t)prp2;
	while (len > 0) {
		uint64_t n = len > 4096 ? 4096 : len;
		memset((void *)(uintptr_t)*list++, byte, n);
		len -= n;
	}
}

static void put_text(uint8_t *at, size_t len, const char *text)
{
	memset(at, ' ', len);
	memcpy(at, text, strlen(text));
}

static void post(uint16_t qid, uint16_t cid, uint32_t dw0, uint16_t sc)
{
	struct fake_queue *q = &g_q[qid];
	volatile uint32_t *e = (volatile uint32_t *)(uintptr_t)(q->cq_base + 16ull * q->cq_tail);
	e[0] = dw0;
	e[1] = 0;
	e[2] = (uint32_t)q->sq_head | ((uint32_t)qid << 16);
	e[3] = (uint32_t)cid | ((uint32_t)(uint16_t)((sc << 1) | q->phase) << 16);
	if (++q->cq_tail == q->cq_size) {
		q->cq_tail = 0;
		q->phase ^= 1;
	}
}

static void identify(const struct spdk_nvme_cmd *cmd)
{
	uint8_t *b = (uint8_t *)(uintptr_t)cmd->dptr.prp.prp1;
	uint8_t cns = cmd->cdw10 & 0xff;
	memset(b, 0, 4096);
	if (cns == 0x01) {
		b[0] = 0x0f; b[1] = 0x1d;
		b[2] = 0x0f; b[3] = 0x1d;
		put_text(b + 4, 20, "vol0123456789abcdef0");
		put_text(b + 24, 40, "Amazon Elastic Block Store");
		put_text(b + 64, 8, "1.0");
		b[77] = 6;
		b[80] = 0x00; b[81] = 0x04; b[82] = 0x01; b[83] = 0x00;
		b[258] = 3;
		b[259] = 3;
		b[512] = 0x66;
		b[513] = 0x44;
		b[516] = 1;
		b[520] = 0x5d; b[521] = 0x01;
		if (getenv("FAKE_SGL") != NULL) {
			b[536] = 1;
		}
	} else if (cns == 0x00) {
		memcpy(b + 0, &g_sectors, 8);
		memcpy(b + 8, &g_sectors, 8);
		memcpy(b + 16, &g_sectors, 8);
		b[24] = 0x12;
		b[130] = 9;
	} else if (cns == 0x02) {
		if (cmd->nsid < 1) {
			b[0] = 1;
		}
	}
}

static void admin(const struct spdk_nvme_cmd *cmd)
{
	uint32_t dw0 = 0;
	uint16_t qid = cmd->cdw10 & 0xffff;
	uint32_t size = (cmd->cdw10 >> 16) + 1;
	switch (cmd->opc) {
	case 0x06:
		identify(cmd);
		break;
	case 0x09:
	case 0x0a:
		if ((cmd->cdw10 & 0xff) == 0x07) {
			dw0 = cmd->opc == 0x09 ? cmd->cdw11 : 0x00030003;
		}
		break;
	case 0x0c:
		return;
	case 0x02: {
		uint64_t numd = ((uint64_t)(cmd->cdw11 & 0xffff) << 16) | (cmd->cdw10 >> 16);
		prp_fill(cmd, (numd + 1) * 4, 0);
		break;
	}
	case 0x05:
		if (qid < MAX_Q) {
			g_q[qid].cq_base = cmd->dptr.prp.prp1;
			g_q[qid].cq_size = size;
			g_q[qid].cq_tail = 0;
			g_q[qid].phase = 1;
			g_q[qid].cq_live = true;
			set32(REG_DB + 8 * qid + 4, 0);
		}
		break;
	case 0x01:
		if (qid < MAX_Q) {
			g_q[qid].sq_base = cmd->dptr.prp.prp1;
			g_q[qid].sq_size = size;
			g_q[qid].sq_head = 0;
			set32(REG_DB + 8 * qid, 0);
			g_q[qid].sq_live = true;
		}
		break;
	case 0x00:
		if (qid < MAX_Q) {
			g_q[qid].sq_live = false;
		}
		break;
	case 0x04:
		if (qid < MAX_Q) {
			g_q[qid].cq_live = false;
		}
		break;
	default:
		break;
	}
	post(0, cmd->cid, dw0, 0);
	g_admin_done++;
}

static _Atomic uint64_t g_io_seen;

static void io(uint16_t qid, const struct spdk_nvme_cmd *cmd)
{
	if (g_fill && cmd->opc == 0x02) {
		prp_fill(cmd, ((uint64_t)(cmd->cdw12 & 0xffff) + 1) * 512, 0x5a);
	}
	post(qid, cmd->cid, 0, 0);
	g_io_done++;
}

static void fake_step(void)
{
	uint32_t cc = reg32(REG_CC);
	if ((cc & 1) && !g_enabled) {
		uint32_t aqa = reg32(REG_AQA);
		memset(g_q, 0, sizeof(g_q));
		g_q[0].sq_base = reg64(REG_ASQ);
		g_q[0].cq_base = reg64(REG_ACQ);
		g_q[0].sq_size = (aqa & 0xfff) + 1;
		g_q[0].cq_size = ((aqa >> 16) & 0xfff) + 1;
		g_q[0].phase = 1;
		g_q[0].sq_live = g_q[0].cq_live = true;
		memset(g_bar + REG_DB, 0, BAR_SIZE - REG_DB);
		g_enabled = true;
		set32(REG_CSTS, 1);
	} else if (!(cc & 1) && g_enabled) {
		g_enabled = false;
		memset(g_q, 0, sizeof(g_q));
		set32(REG_CSTS, 0);
	}
	if ((cc >> 14) & 3) {
		set32(REG_CSTS, (reg32(REG_CSTS) & 1) | (2u << 2));
	}
	if (!g_enabled) {
		return;
	}
	for (uint16_t qid = 0; qid < MAX_Q; qid++) {
		struct fake_queue *q = &g_q[qid];
		if (!q->sq_live) {
			continue;
		}
		uint32_t tail = reg32(REG_DB + 8 * qid);
		while (q->sq_head != tail) {
			const struct spdk_nvme_cmd *cmd = (const struct spdk_nvme_cmd *)(uintptr_t)(q->sq_base + 64ull * q->sq_head);
			q->sq_head = q->sq_head + 1 == q->sq_size ? 0 : q->sq_head + 1;
			if (qid == 0) {
				admin(cmd);
			} else {
				io(qid, cmd);
			}
		}
	}
	atomic_store_explicit(&g_io_seen, g_io_done, memory_order_release);
}

static _Atomic int g_park;
static _Atomic int g_parked;

static void *device_thread(void *arg)
{
	long cpu = (long)(intptr_t)arg;
	if (cpu >= 0) {
		cpu_set_t set;
		CPU_ZERO(&set);
		CPU_SET(cpu, &set);
		pthread_setaffinity_np(pthread_self(), sizeof(set), &set);
	}
	while (!atomic_load_explicit(&g_park, memory_order_acquire)) {
		fake_step();
	}
	atomic_store_explicit(&g_parked, 1, memory_order_release);
	return NULL;
}

static inline uint64_t ticks(void)
{
	uint64_t v;
	__asm__ volatile("isb\n\tmrs %0, cntvct_el0" : "=r"(v));
	return v;
}

static inline uint64_t tick_hz(void)
{
	uint64_t v;
	__asm__ volatile("mrs %0, cntfrq_el0" : "=r"(v));
	return v;
}

int identity_map_init(void);

static long env_long(const char *name, long fallback)
{
	const char *v = getenv(name);
	return v ? strtol(v, NULL, 0) : fallback;
}

/* Registers the mapping that holds `p` with SPDK's memory map, widened to whole 2 MiB units. */
static int register_heap(void *p)
{
	FILE *maps = fopen("/proc/self/maps", "r");
	char line[512];
	uintptr_t at = (uintptr_t)p, lo = 0, hi = 0;
	while (maps && fgets(line, sizeof(line), maps)) {
		uintptr_t a, b;
		if (sscanf(line, "%" SCNxPTR "-%" SCNxPTR, &a, &b) == 2 && a <= at && at < b) {
			lo = a;
			hi = b;
		}
	}
	if (maps) {
		fclose(maps);
	}
	if (hi == 0) {
		return -ENOENT;
	}
	uintptr_t s = lo & ~(uintptr_t)0x1fffff, e = (hi + 0x1fffff) & ~(uintptr_t)0x1fffff;
	fprintf(stderr, "heap %#" PRIxPTR "-%#" PRIxPTR ", registered %#" PRIxPTR "-%#" PRIxPTR "\n", lo, hi, s, e);
	return e > s ? spdk_mem_register((void *)s, e - s) : -EINVAL;
}

struct seen {
	uint64_t done;
	uint16_t status;
};

static void done_cb(void *arg, const struct spdk_nvme_cpl *cpl)
{
	struct seen *s = arg;
	s->done++;
	s->status |= cpl->status_raw & 0xfffe;
}

static void timed_out(void *arg, struct spdk_nvme_ctrlr *ctrlr, struct spdk_nvme_qpair *qpair, uint16_t cid)
{
	(void)ctrlr; (void)qpair; (void)cid;
	(*(uint64_t *)arg)++;
}

static int perf_open(uint64_t config, int group)
{
	struct perf_event_attr a;
	memset(&a, 0, sizeof(a));
	a.type = PERF_TYPE_HARDWARE;
	a.size = sizeof(a);
	a.config = config;
	a.disabled = group < 0;
	a.exclude_kernel = 1;
	a.exclude_hv = 1;
	return (int)syscall(SYS_perf_event_open, &a, 0, -1, group, 0);
}

static uint64_t g_reports;

/* Brings the controller up as the tree's attach does and hands back its controller, namespace and I/O
 * queue pair. With `thread_cpu` below zero the controller's loop ends here and `fake34_step` runs it. */
int fake34_up(long cpu, long bus, long timeout, long delay, long thread_cpu, void **ctrlr_out, void **ns_out, void **qpair_out)
{
	struct spdk_env_opts eo = {.opts_size = sizeof(eo)};
	spdk_env_opts_init(&eo);
	static char mask[32];
	snprintf(mask, sizeof(mask), "0x%lx", 1ul << cpu);
	eo.core_mask = mask;
	eo.name = "fake34";
	eo.no_pci = true;
	eo.no_huge = true;
	eo.mem_size = 256;
	eo.shm_id = -1;
	eo.iova_mode = "va";
	if (spdk_env_init(&eo) != 0) {
		fprintf(stderr, "env init failed\n");
		return 2;
	}
	void *probe = spdk_zmalloc(4096, 4096, NULL, SPDK_ENV_NUMA_ID_ANY, SPDK_MALLOC_DMA);
	int rc = identity_map_init();
	rc = rc ? rc : register_heap(probe);
	fprintf(stderr, "register %d, vtophys %#" PRIx64 " for %p\n", rc, spdk_vtophys(probe, NULL), probe);
	if (rc != 0 || spdk_vtophys(probe, NULL) != (uint64_t)(uintptr_t)probe) {
		return 3;
	}

	g_bar = aligned_alloc(4096, BAR_SIZE);
	memset(g_bar, 0, BAR_SIZE);
	uint64_t cap = 1023ull | (1ull << 16) | (30ull << 24) | (1ull << 37) | (4ull << 52);
	memcpy(g_bar, &cap, 8);
	set32(0x08, 0x00010400);
	g_dev.addr.domain = 0;
	g_dev.addr.bus = (uint8_t)bus;
	g_dev.addr.dev = 0;
	g_dev.addr.func = 0;
	g_dev.id.class_id = SPDK_PCI_CLASS_NVME;
	g_dev.id.vendor_id = 0x1d0f;
	g_dev.id.device_id = 0x8061;
	g_dev.id.subvendor_id = 0x1d0f;
	g_dev.id.subdevice_id = 0;
	g_dev.numa_id = SPDK_ENV_NUMA_ID_ANY;
	g_dev.type = "fake";
	g_dev.map_bar = fake_map_bar;
	g_dev.unmap_bar = fake_unmap_bar;
	g_dev.cfg_read = fake_cfg_read;
	g_dev.cfg_write = fake_cfg_write;
	rc = spdk_pci_hook_device(spdk_pci_nvme_get_driver(), &g_dev);
	fprintf(stderr, "hook %d\n", rc);

	pthread_t device;
	pthread_create(&device, NULL, device_thread, (void *)(intptr_t)thread_cpu);

	struct spdk_nvme_transport_id trid;
	char text[64];
	memset(&trid, 0, sizeof(trid));
	snprintf(text, sizeof(text), "trtype=PCIe traddr=0000:%02lx:00.0", bus);
	if (spdk_nvme_transport_id_parse(&trid, text) != 0) {
		return 4;
	}
	struct spdk_nvme_ctrlr_opts co;
	spdk_nvme_ctrlr_get_default_ctrlr_opts(&co, sizeof(co));
	memset(co.host_id, 0, sizeof(co.host_id));
	memset(co.extended_host_id, 0, sizeof(co.extended_host_id));
	co.disable_read_changed_ns_list_log_page = 1;
	struct spdk_nvme_ctrlr *ctrlr = spdk_nvme_connect(&trid, &co, sizeof(co));
	if (ctrlr == NULL) {
		fprintf(stderr, "connect failed after %" PRIu64 " admin commands\n", g_admin_done);
		return 5;
	}
	struct spdk_nvme_ns *ns = spdk_nvme_ctrlr_get_ns(ctrlr, 1);
	struct spdk_nvme_io_qpair_opts qo;
	spdk_nvme_ctrlr_get_default_io_qpair_opts(ctrlr, &qo, sizeof(qo));
	fprintf(stderr, "connected: sector %u, sectors %" PRIu64 ", max transfer %u, boundary %u, queue size %u, requests %u, flags %#" PRIx64 "\n",
		spdk_nvme_ns_get_sector_size(ns), spdk_nvme_ns_get_num_sectors(ns), spdk_nvme_ns_get_max_io_xfer_size(ns),
		spdk_nvme_ns_get_optimal_io_boundary(ns), qo.io_queue_size, qo.io_queue_requests, spdk_nvme_ctrlr_get_flags(ctrlr));
	qo.delay_cmd_submit = delay != 0;
	struct spdk_nvme_qpair *qpair = spdk_nvme_ctrlr_alloc_io_qpair(ctrlr, &qo, sizeof(qo));
	if (qpair == NULL) {
		fprintf(stderr, "no qpair\n");
		return 6;
	}
	if (timeout) {
		spdk_nvme_ctrlr_register_timeout_callback(ctrlr, 30000000, 30000000, timed_out, &g_reports);
	}
	if (thread_cpu < 0) {
		atomic_store_explicit(&g_park, 1, memory_order_release);
		while (!atomic_load_explicit(&g_parked, memory_order_acquire)) {
			sched_yield();
		}
	}
	*ctrlr_out = ctrlr;
	*ns_out = ns;
	*qpair_out = qpair;
	return 0;
}

void fake34_step(void)
{
	fake_step();
}

uint64_t fake34_seen(void)
{
	return atomic_load_explicit(&g_io_seen, memory_order_acquire);
}

void *fake34_alloc(size_t bytes)
{
	return spdk_zmalloc(bytes, 0x200000, NULL, SPDK_ENV_NUMA_ID_ANY, SPDK_MALLOC_DMA);
}

static int g_lead = -1, g_cyc = -1;

int fake34_perf_open(void)
{
	g_lead = perf_open(PERF_COUNT_HW_INSTRUCTIONS, -1);
	g_cyc = perf_open(PERF_COUNT_HW_CPU_CYCLES, g_lead);
	return g_lead < 0 || g_cyc < 0 ? -1 : 0;
}

void fake34_perf_on(void)
{
	ioctl(g_lead, PERF_EVENT_IOC_ENABLE, PERF_IOC_FLAG_GROUP);
}

void fake34_perf_off(void)
{
	ioctl(g_lead, PERF_EVENT_IOC_DISABLE, PERF_IOC_FLAG_GROUP);
}

int fake34_perf_read(uint64_t *instructions, uint64_t *cycles)
{
	return read(g_lead, instructions, 8) == 8 && read(g_cyc, cycles, 8) == 8 ? 0 : -1;
}

#ifndef FAKE_LIB
enum { R_E, R_S, R_P1, R_PI, R_P2, R_N };
static const char *const R_NAME[R_N] = {"empty", "submit", "pick_ring", "pick_idle", "pick_reap"};

int main(void)
{
	long bus = env_long("FAKE_BUS", 0x40), depth = env_long("FAKE_DEPTH", 1), idle = env_long("FAKE_IDLE", 1);
	long bytes = env_long("FAKE_BYTES", 16384), limit = env_long("FAKE_LIMIT", 8), timeout = env_long("FAKE_TIMEOUT", 1);
	long delay = env_long("FAKE_DELAY", 1), iters = env_long("FAKE_ITERS", 200000), passes = env_long("FAKE_PASSES", 5);
	long thread_cpu = env_long("FAKE_THREAD", -1), failed_reads = env_long("FAKE_FAILED", 1);
	const char *count = getenv("FAKE_COUNT");
	g_fill = env_long("FAKE_FILL", 0) != 0;
	void *handles[3];
	int up = fake34_up(env_long("FAKE_CPU", 8), bus, timeout, delay, thread_cpu, &handles[0], &handles[1], &handles[2]);
	if (up != 0) {
		return up;
	}
	struct spdk_nvme_ctrlr *ctrlr = handles[0];
	struct spdk_nvme_ns *ns = handles[1];
	struct spdk_nvme_qpair *qpair = handles[2];
	uint32_t sector = spdk_nvme_ns_get_sector_size(ns);
	bool inline_device = thread_cpu < 0;
	if (!inline_device) {
		idle = 0;
	}
	uint8_t *bufs = spdk_zmalloc((size_t)bytes * (size_t)depth, 4096, NULL, SPDK_ENV_NUMA_ID_ANY, SPDK_MALLOC_DMA);
	uint32_t sectors = (uint32_t)bytes / sector;
	struct seen seen = {0, 0};
	int bad = 0, sel = -1, lead = -1, cyc = -1;
	bool counting = count != NULL;
	if (counting) {
		for (int r = 0; r < R_N; r++) {
			if (strcmp(count, R_NAME[r]) == 0) {
				sel = r;
			}
		}
		lead = perf_open(PERF_COUNT_HW_INSTRUCTIONS, -1);
		cyc = perf_open(PERF_COUNT_HW_CPU_CYCLES, lead);
		if (lead < 0 || cyc < 0) {
			fprintf(stderr, "perf_event_open: %s\n", strerror(errno));
			return 7;
		}
	}
#define BEGIN(r) do { if (!counting) { t = ticks(); } else if (sel == (r)) { ioctl(lead, PERF_EVENT_IOC_ENABLE, PERF_IOC_FLAG_GROUP); } } while (0)
#define END(r) do { if (!counting) { acc[r] += ticks() - t; } else if (sel == (r)) { ioctl(lead, PERF_EVENT_IOC_DISABLE, PERF_IOC_FLAG_GROUP); } } while (0)
	double ns_tick = 1e9 / (double)tick_hz();
	uint64_t submitted = 0;
	printf("C cpu %d ", sched_getcpu());
	printf("bytes %ld depth %ld idle %ld limit %ld timeout %ld delay %ld failed %ld device %s fill %d iters %ld\n",
	       bytes, depth, idle, limit, timeout, delay, failed_reads, inline_device ? "inline" : "thread", (int)g_fill, iters);
	for (long pass = 0; pass < passes; pass++) {
		uint64_t acc[R_N] = {0};
		for (long i = 0; i < iters; i++) {
			uint64_t t = 0;
			int n;
			BEGIN(R_E);
			END(R_E);
			BEGIN(R_S);
			for (long d = 0; d < depth; d++) {
				uint64_t lba = (uint64_t)((i * depth + d) & 1023) * sectors;
				bad |= spdk_nvme_ns_cmd_read(ns, qpair, bufs + d * bytes, lba, sectors, done_cb, &seen, 0);
				if (failed_reads) {
					bad |= spdk_nvme_ctrlr_is_failed(ctrlr);
				}
			}
			END(R_S);
			submitted += (uint64_t)depth;
			BEGIN(R_P1);
			n = spdk_nvme_qpair_process_completions(qpair, (uint32_t)limit);
			if (failed_reads) {
				bad |= spdk_nvme_ctrlr_is_failed(ctrlr);
			}
			END(R_P1);
			if (inline_device) {
				bad |= n;
			}
			BEGIN(R_PI);
			for (long k = 0; k < idle; k++) {
				bad |= spdk_nvme_qpair_process_completions(qpair, (uint32_t)limit);
				if (failed_reads) {
					bad |= spdk_nvme_ctrlr_is_failed(ctrlr);
				}
			}
			END(R_PI);
			if (inline_device) {
				fake_step();
			} else {
				while (atomic_load_explicit(&g_io_seen, memory_order_acquire) < submitted) {
					__asm__ volatile("yield");
				}
			}
			BEGIN(R_P2);
			n += spdk_nvme_qpair_process_completions(qpair, (uint32_t)limit);
			if (failed_reads) {
				bad |= spdk_nvme_ctrlr_is_failed(ctrlr);
			}
			END(R_P2);
			if (n != depth) {
				bad |= 0x100;
			}
		}
		if (!counting) {
			for (int r = 0; r < R_N; r++) {
				printf("T %ld %s %.2f\n", pass, R_NAME[r], (double)acc[r] * ns_tick / (double)iters);
			}
		}
	}
	if (counting) {
		uint64_t ins = 0, cycles = 0;
		if (read(lead, &ins, 8) != 8 || read(cyc, &cycles, 8) != 8) {
			return 8;
		}
		double per = (double)(passes * iters);
		printf("N %s instructions %.2f cycles %.2f\n", count, (double)ins / per, (double)cycles / per);
	}
	printf("E done %" PRIu64 " of %" PRIu64 " status %#x bad %#x reports %" PRIu64 "\n", seen.done, submitted, seen.status, bad, g_reports);
	fflush(stdout);
	_exit(bad || seen.done != submitted ? 9 : 0);
}
#endif
