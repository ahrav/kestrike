/* bet 35: an ENA function made of this process's memory, handed to DPDK's net_ena probe.
 * The device side answers the admin queue and loops each transmitted frame back on the receive ring.
 * Research harness of the outside seat; no production code. */
#define _GNU_SOURCE
#include <errno.h>
#include <inttypes.h>
#include <linux/perf_event.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/ioctl.h>
#include <sys/syscall.h>
#include <unistd.h>

#include <rte_cycles.h>
#include <rte_devargs.h>
#include <rte_eal.h>
#include <rte_ethdev.h>
#include <rte_interrupts.h>
#include <rte_malloc.h>
#include <rte_mbuf.h>
#include <rte_mempool.h>
#include <rte_timer.h>
#include <bus_driver.h>
#include <bus_pci_driver.h>
#include <dev_driver.h>

#ifndef BIT
#define BIT(x) (1u << (x))
#endif
#ifndef GENMASK
#define GENMASK(h, l) (((~0u) << (l)) & (~0u >> (31 - (h))))
#endif
#include "ena_common_defs.h"
#include "ena_regs_defs.h"
#include "ena_admin_defs.h"
#include "ena_eth_io_defs.h"

struct rte_pci_bus {
	struct rte_bus bus;
	RTE_TAILQ_HEAD(, rte_pci_device) device_list;
	RTE_TAILQ_HEAD(, rte_pci_driver) driver_list;
};
extern struct rte_pci_bus rte_pci_bus;

#define BAR0_SIZE 0x4000u
#define BAR2_SIZE (1u << 20)
#define TX_DB 0x1000u
#define RX_DB 0x1004u
#define FRAME_MAX 9216u

static uint8_t *g_bar0, *g_bar2;
static uint8_t g_mac[6] = {0x02, 0x35, 0x00, 0x00, 0x00, 0x01};

/* What the function reports, set from the environment before the probe. */
static uint32_t g_llq_recommended = ENA_ADMIN_LIST_ENTRY_SIZE_128B;
static uint32_t g_accel_flags;
static uint32_t g_tx_offload = ENA_ADMIN_FEATURE_OFFLOAD_DESC_TX_L3_CSUM_IPV4_MASK |
			       ENA_ADMIN_FEATURE_OFFLOAD_DESC_TX_L4_IPV4_CSUM_PART_MASK;

static inline uint32_t reg_rd(uint32_t off)
{
	return __atomic_load_n((uint32_t *)(void *)(g_bar0 + off), __ATOMIC_ACQUIRE);
}

static inline void reg_wr(uint32_t off, uint32_t v)
{
	__atomic_store_n((uint32_t *)(void *)(g_bar0 + off), v, __ATOMIC_RELEASE);
}

static long env_long(const char *name, long fallback)
{
	const char *v = getenv(name);
	return v ? strtol(v, NULL, 0) : fallback;
}

/* One I/O completion queue and one submission queue as the admin commands made them. */
struct dev_cq {
	uint8_t *base;
	uint16_t depth, entry, tail;
	uint8_t phase, live;
};
struct dev_sq {
	uint8_t *base; /* host ring of a receive queue; the memory BAR for a low-latency transmit queue */
	uint16_t depth, head, cq;
	uint8_t live, tx;
};
static struct dev_cq g_cq[4];
static struct dev_sq g_sq[4];
static int g_ncq, g_nsq, g_txq = -1, g_rxq = -1;
static uint16_t g_llq_entry = 128;
static uint64_t g_admin_seen, g_admin_unsupported;

static uint8_t *mem_of(const struct ena_common_mem_addr *a)
{
	return (uint8_t *)(uintptr_t)((uint64_t)a->mem_addr_low | ((uint64_t)a->mem_addr_high << 32));
}

static uint8_t get_feature(const struct ena_admin_get_feat_cmd *g, struct ena_admin_get_feat_resp *r)
{
	switch (g->feat_common.feature_id) {
	case ENA_ADMIN_DEVICE_ATTRIBUTES:
		r->u.dev_attr.supported_features = BIT(ENA_ADMIN_MAX_QUEUES_EXT) | BIT(ENA_ADMIN_LLQ) |
						   BIT(ENA_ADMIN_STATELESS_OFFLOAD_CONFIG) | BIT(ENA_ADMIN_MTU) |
						   BIT(ENA_ADMIN_AENQ_CONFIG) | BIT(ENA_ADMIN_RSS_INDIRECTION_TABLE_CONFIG);
		r->u.dev_attr.phys_addr_width = 48;
		r->u.dev_attr.virt_addr_width = 48;
		memcpy(r->u.dev_attr.mac_addr, g_mac, 6);
		r->u.dev_attr.max_mtu = 9216;
		return ENA_ADMIN_SUCCESS;
	case ENA_ADMIN_MAX_QUEUES_EXT:
		r->u.max_queue_ext.version = 1;
		r->u.max_queue_ext.max_queue_ext.max_tx_sq_num = 8;
		r->u.max_queue_ext.max_queue_ext.max_tx_cq_num = 8;
		r->u.max_queue_ext.max_queue_ext.max_rx_sq_num = 8;
		r->u.max_queue_ext.max_queue_ext.max_rx_cq_num = 8;
		r->u.max_queue_ext.max_queue_ext.max_tx_sq_depth = 1024;
		r->u.max_queue_ext.max_queue_ext.max_tx_cq_depth = 1024;
		r->u.max_queue_ext.max_queue_ext.max_rx_sq_depth = 1024;
		r->u.max_queue_ext.max_queue_ext.max_rx_cq_depth = 1024;
		r->u.max_queue_ext.max_queue_ext.max_tx_header_size = 96;
		r->u.max_queue_ext.max_queue_ext.max_per_packet_tx_descs = 32;
		r->u.max_queue_ext.max_queue_ext.max_per_packet_rx_descs = 32;
		return ENA_ADMIN_SUCCESS;
	case ENA_ADMIN_AENQ_CONFIG:
		return ENA_ADMIN_SUCCESS; /* no event group: no link change, no keep-alive */
	case ENA_ADMIN_RSS_INDIRECTION_TABLE_CONFIG:
		r->u.ind_table.min_size = 7;
		r->u.ind_table.max_size = 7;
		r->u.ind_table.size = 7;
		return ENA_ADMIN_SUCCESS;
	case ENA_ADMIN_STATELESS_OFFLOAD_CONFIG:
		r->u.offload.tx = g_tx_offload;
		r->u.offload.rx_supported = ENA_ADMIN_FEATURE_OFFLOAD_DESC_RX_L3_CSUM_IPV4_MASK |
					    ENA_ADMIN_FEATURE_OFFLOAD_DESC_RX_L4_IPV4_CSUM_MASK;
		r->u.offload.rx_enabled = r->u.offload.rx_supported;
		return ENA_ADMIN_SUCCESS;
	case ENA_ADMIN_LLQ:
		r->u.llq.max_llq_num = 8;
		r->u.llq.max_llq_depth = 1024;
		r->u.llq.header_location_ctrl_supported = ENA_ADMIN_INLINE_HEADER;
		r->u.llq.entry_size_ctrl_supported = ENA_ADMIN_LIST_ENTRY_SIZE_128B | ENA_ADMIN_LIST_ENTRY_SIZE_256B;
		r->u.llq.desc_num_before_header_supported = ENA_ADMIN_LLQ_NUM_DESCS_BEFORE_HEADER_2;
		r->u.llq.descriptors_stride_ctrl_supported = ENA_ADMIN_MULTIPLE_DESCS_PER_ENTRY;
		r->u.llq.feature_version = ENA_ADMIN_LLQ_FEATURE_VERSION_1;
		r->u.llq.entry_size_recommended = (uint8_t)g_llq_recommended;
		r->u.llq.max_wide_llq_depth = 1024;
		r->u.llq.accel_mode.u.get.supported_flags = (uint16_t)g_accel_flags;
		return ENA_ADMIN_SUCCESS;
	default:
		g_admin_unsupported++;
		return ENA_ADMIN_UNSUPPORTED_OPCODE;
	}
}

static uint8_t set_feature(const struct ena_admin_set_feat_cmd *s)
{
	switch (s->feat_common.feature_id) {
	case ENA_ADMIN_LLQ:
		g_llq_entry = s->u.llq.entry_size_ctrl_enabled == ENA_ADMIN_LIST_ENTRY_SIZE_256B ? 256 : 128;
		return ENA_ADMIN_SUCCESS;
	case ENA_ADMIN_MTU:
	case ENA_ADMIN_AENQ_CONFIG:
	case ENA_ADMIN_HOST_ATTR_CONFIG:
		return ENA_ADMIN_SUCCESS;
	default:
		g_admin_unsupported++;
		return ENA_ADMIN_UNSUPPORTED_OPCODE;
	}
}

static uint8_t create_cq(const struct ena_admin_aq_create_cq_cmd *c, struct ena_admin_acq_create_cq_resp_desc *r)
{
	if (g_ncq >= 4) {
		return ENA_ADMIN_RESOURCE_ALLOCATION_FAILURE;
	}
	struct dev_cq *q = &g_cq[g_ncq];
	q->base = mem_of(&c->cq_ba);
	q->depth = c->cq_depth;
	q->entry = (uint16_t)((c->cq_caps_2 & 0x1f) * 4);
	q->tail = 0;
	q->phase = 1;
	q->live = 1;
	r->cq_idx = (uint16_t)g_ncq;
	r->cq_actual_depth = c->cq_depth;
	r->cq_interrupt_unmask_register_offset = 0x2000u + 4u * (uint32_t)g_ncq;
	g_ncq++;
	return ENA_ADMIN_SUCCESS;
}

static uint8_t create_sq(const struct ena_admin_aq_create_sq_cmd *c, struct ena_admin_acq_create_sq_resp_desc *r)
{
	if (g_nsq >= 4 || c->cq_idx >= g_ncq) {
		return ENA_ADMIN_ILLEGAL_PARAMETER;
	}
	struct dev_sq *q = &g_sq[g_nsq];
	uint8_t direction = (uint8_t)((c->sq_identity >> ENA_ADMIN_AQ_CREATE_SQ_CMD_SQ_DIRECTION_SHIFT) & 7);
	uint8_t placement = c->sq_caps_2 & 0xf;
	q->tx = direction == ENA_ADMIN_SQ_DIRECTION_TX;
	q->depth = c->sq_depth;
	q->head = 0;
	q->cq = c->cq_idx;
	q->live = 1;
	if (q->tx) {
		if (placement != ENA_ADMIN_PLACEMENT_POLICY_DEV) {
			return ENA_ADMIN_ILLEGAL_PARAMETER; /* this function takes transmit queues in its memory BAR alone */
		}
		q->base = g_bar2;
		r->sq_doorbell_offset = TX_DB;
		r->llq_descriptors_offset = 0;
		reg_wr(TX_DB, 0);
		g_txq = g_nsq;
	} else {
		q->base = mem_of(&c->sq_ba);
		r->sq_doorbell_offset = RX_DB;
		reg_wr(RX_DB, 0);
		g_rxq = g_nsq;
	}
	r->sq_idx = (uint16_t)g_nsq;
	g_nsq++;
	return ENA_ADMIN_SUCCESS;
}

static uint16_t g_aq_head, g_acq_tail;
static uint8_t g_acq_phase = 1;

static void admin_one(const struct ena_admin_aq_entry *cmd)
{
	struct ena_admin_acq_entry resp;
	uint8_t status;
	memset(&resp, 0, sizeof(resp));
	g_admin_seen++;
	switch (cmd->aq_common_descriptor.opcode) {
	case ENA_ADMIN_GET_FEATURE:
		status = get_feature((const void *)cmd, (void *)&resp);
		break;
	case ENA_ADMIN_SET_FEATURE:
		status = set_feature((const void *)cmd);
		break;
	case ENA_ADMIN_CREATE_CQ:
		status = create_cq((const void *)cmd, (void *)&resp);
		break;
	case ENA_ADMIN_CREATE_SQ:
		status = create_sq((const void *)cmd, (void *)&resp);
		break;
	case ENA_ADMIN_DESTROY_SQ:
	case ENA_ADMIN_DESTROY_CQ:
	case ENA_ADMIN_GET_STATS:
		status = ENA_ADMIN_SUCCESS;
		break;
	default:
		g_admin_unsupported++;
		status = ENA_ADMIN_UNSUPPORTED_OPCODE;
	}
	uint16_t depth = (uint16_t)(reg_rd(ENA_REGS_ACQ_CAPS_OFF) & 0xffff);
	uint8_t *acq = (uint8_t *)(uintptr_t)((uint64_t)reg_rd(ENA_REGS_ACQ_BASE_LO_OFF) |
					       ((uint64_t)reg_rd(ENA_REGS_ACQ_BASE_HI_OFF) << 32));
	resp.acq_common_descriptor.command = cmd->aq_common_descriptor.command_id & 0xfff;
	resp.acq_common_descriptor.status = status;
	resp.acq_common_descriptor.flags = g_acq_phase;
	resp.acq_common_descriptor.sq_head_indx = g_aq_head;
	uint8_t *slot = acq + (size_t)(g_acq_tail & (depth - 1)) * sizeof(resp);
	uint64_t first;
	memcpy(&first, &resp, 8);
	memcpy(slot + 8, (uint8_t *)&resp + 8, sizeof(resp) - 8);
	__atomic_store_n((uint64_t *)(void *)slot, first, __ATOMIC_SEQ_CST);
	g_acq_tail++;
	if ((g_acq_tail & (depth - 1)) == 0) {
		g_acq_phase ^= 1;
	}
}

static atomic_int g_ctrl_stop;
static long g_ctrl_cpu = -1;

/* The function's control side: the reset handshake of the device control register and the admin queue. */
static void *ctrl_thread(void *arg)
{
	(void)arg;
	if (g_ctrl_cpu >= 0) {
		cpu_set_t set;
		CPU_ZERO(&set);
		CPU_SET((int)g_ctrl_cpu, &set);
		pthread_setaffinity_np(pthread_self(), sizeof(set), &set);
	}
	bool in_reset = false;
	while (!atomic_load(&g_ctrl_stop)) {
		uint32_t ctl = reg_rd(ENA_REGS_DEV_CTL_OFF);
		if ((ctl & ENA_REGS_DEV_CTL_DEV_RESET_MASK) && !in_reset) {
			in_reset = true;
			g_ncq = g_nsq = 0;
			g_txq = g_rxq = -1;
			g_aq_head = g_acq_tail = 0;
			g_acq_phase = 1;
			reg_wr(ENA_REGS_AQ_DB_OFF, 0);
			reg_wr(ENA_REGS_DEV_STS_OFF, ENA_REGS_DEV_STS_READY_MASK | ENA_REGS_DEV_STS_RESET_IN_PROGRESS_MASK);
		} else if (!(ctl & ENA_REGS_DEV_CTL_DEV_RESET_MASK) && in_reset) {
			in_reset = false;
			reg_wr(ENA_REGS_DEV_STS_OFF, ENA_REGS_DEV_STS_READY_MASK);
		}
		uint16_t tail = (uint16_t)reg_rd(ENA_REGS_AQ_DB_OFF);
		while (!in_reset && g_aq_head != tail) {
			uint16_t depth = (uint16_t)(reg_rd(ENA_REGS_AQ_CAPS_OFF) & 0xffff);
			const uint8_t *aq = (const uint8_t *)(uintptr_t)((uint64_t)reg_rd(ENA_REGS_AQ_BASE_LO_OFF) |
									   ((uint64_t)reg_rd(ENA_REGS_AQ_BASE_HI_OFF) << 32));
			struct ena_admin_aq_entry cmd;
			memcpy(&cmd, aq + (size_t)(g_aq_head & (depth - 1)) * sizeof(cmd), sizeof(cmd));
			g_aq_head++;
			admin_one(&cmd);
		}
		usleep(20);
	}
	return NULL;
}

static uint8_t g_frame[FRAME_MAX];
static size_t g_lean; /* nonzero: the device and the checks move this many bytes of a frame and no more */
static int g_loopback = 1; /* zero: the device takes transmitted frames and hands none back */
static unsigned g_take_limit; /* nonzero: one call of the I/O side takes this many packets at most */
static size_t g_last_len; /* the bytes of the last packet the I/O side took */
static uint64_t g_dev_frames, g_dev_dropped, g_dev_bad, g_dev_entries, g_dev_meta;
static atomic_ulong g_dev_done;

/* The function's I/O side: takes each packet off the low-latency transmit ring, hands its bytes back on
 * the receive ring and writes both completions. Returns the packets taken. */
static unsigned dev_io(void)
{
	if (g_txq < 0 || g_rxq < 0) {
		return 0;
	}
	struct dev_sq *tx = &g_sq[g_txq], *rx = &g_sq[g_rxq];
	struct dev_cq *tcq = &g_cq[tx->cq], *rcq = &g_cq[rx->cq];
	uint16_t tail = (uint16_t)reg_rd(TX_DB);
	unsigned n = 0;
	while (tx->head != tail) {
		uint16_t e = tx->head, req = 0;
		unsigned idx = 0, per = 2;
		const uint8_t *first = tx->base + (size_t)(e & (tx->depth - 1)) * g_llq_entry;
		size_t len = 0;
		bool seen = false, bad = false;
		for (;;) {
			const struct ena_eth_io_tx_desc *d =
				(const void *)(tx->base + (size_t)(e & (tx->depth - 1)) * g_llq_entry + idx * 16);
			uint32_t lc = d->len_ctrl;
			if (lc & ENA_ETH_IO_TX_META_DESC_META_DESC_MASK) {
				g_dev_meta++;
			} else {
				if (!seen) {
					uint32_t hl = d->buff_addr_hi_hdr_sz >> 24;
					seen = true;
					req = (uint16_t)((d->meta_ctrl >> 22) | (((lc >> 16) & 0x3f) << 10));
					memcpy(g_frame, first + 32, hl);
					len = hl;
				}
				uint32_t bl = lc & 0xffff;
				if (bl != 0) {
					const uint8_t *src = (const uint8_t *)(uintptr_t)(
						(uint64_t)d->buff_addr_lo | ((uint64_t)(d->buff_addr_hi_hdr_sz & 0xffff) << 32));
					if (len + bl > FRAME_MAX) {
						bad = true;
						break;
					}
					if (g_lean == 0 || len < g_lean) {
						memcpy(g_frame + len, src, g_lean == 0 || len + bl <= g_lean ? bl : g_lean - len);
					}
					len += bl;
				}
				if (lc & ENA_ETH_IO_TX_DESC_LAST_MASK) {
					break;
				}
			}
			if (++idx == per) {
				e++;
				idx = 0;
				per = g_llq_entry / 16u;
			}
			if ((uint16_t)(e - tx->head) > 4) {
				bad = true;
				break;
			}
		}
		g_dev_entries += (uint16_t)(e + 1 - tx->head);
		tx->head = (uint16_t)(e + 1);
		if (bad) {
			g_dev_bad++;
			tx->head = tail;
			break;
		}
		uint16_t rtail = (uint16_t)reg_rd(RX_DB);
		const struct ena_eth_io_rx_desc *rd =
			(const void *)(rx->base + (size_t)(rx->head & (rx->depth - 1)) * sizeof(*rd));
		if (!g_loopback) {
			/* a frame toward the wire: nothing comes back on this function */
		} else if (rx->head == rtail || len > rd->length) {
			g_dev_dropped++;
		} else {
			uint8_t *dst = (uint8_t *)(uintptr_t)((uint64_t)rd->buff_addr_lo | ((uint64_t)rd->buff_addr_hi << 32));
			memcpy(dst, g_frame, g_lean != 0 && len > g_lean ? g_lean : len);
			struct ena_eth_io_rx_cdesc_base c;
			memset(&c, 0, sizeof(c));
			c.status = ENA_ETH_IO_L3_PROTO_IPV4 | ((uint32_t)ENA_ETH_IO_L4_PROTO_UDP << 8) |
				   ENA_ETH_IO_RX_CDESC_BASE_L4_CSUM_CHECKED_MASK | ENA_ETH_IO_RX_CDESC_BASE_FIRST_MASK |
				   ENA_ETH_IO_RX_CDESC_BASE_LAST_MASK | ENA_ETH_IO_RX_CDESC_BASE_BUFFER_MASK |
				   ((uint32_t)rcq->phase << ENA_ETH_IO_RX_CDESC_BASE_PHASE_SHIFT);
			c.length = (uint16_t)len;
			c.req_id = rd->req_id;
			uint8_t *slot = rcq->base + (size_t)(rcq->tail & (rcq->depth - 1)) * rcq->entry;
			memcpy(slot + 4, (uint8_t *)&c + 4, sizeof(c) - 4);
			__atomic_store_n((uint32_t *)(void *)slot, c.status, __ATOMIC_RELEASE);
			if ((++rcq->tail & (rcq->depth - 1)) == 0) {
				rcq->phase ^= 1;
			}
			rx->head++;
		}
		struct ena_eth_io_tx_cdesc t = {.req_id = req, .flags = tcq->phase, .sq_head_idx = tx->head};
		uint64_t word;
		memcpy(&word, &t, 8);
		__atomic_store_n((uint64_t *)(void *)(tcq->base + (size_t)(tcq->tail & (tcq->depth - 1)) * tcq->entry), word,
				 __ATOMIC_RELEASE);
		if ((++tcq->tail & (tcq->depth - 1)) == 0) {
			tcq->phase ^= 1;
		}
		g_last_len = len;
		g_dev_frames++;
		n++;
		if (g_take_limit != 0 && n >= g_take_limit) {
			break;
		}
	}
	if (n != 0) {
		atomic_fetch_add_explicit(&g_dev_done, n, memory_order_release);
	}
	return n;
}

static atomic_int g_io_stop;
static long g_io_cpu = -1;

static void *io_thread(void *arg)
{
	(void)arg;
	cpu_set_t set;
	CPU_ZERO(&set);
	CPU_SET((int)g_io_cpu, &set);
	pthread_setaffinity_np(pthread_self(), sizeof(set), &set);
	while (!atomic_load_explicit(&g_io_stop, memory_order_relaxed)) {
		dev_io();
	}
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

static int perf_open(uint64_t config)
{
	struct perf_event_attr a;
	memset(&a, 0, sizeof(a));
	a.type = PERF_TYPE_HARDWARE;
	a.size = sizeof(a);
	a.config = config;
	a.exclude_kernel = 1;
	a.exclude_hv = 1;
	return (int)syscall(SYS_perf_event_open, &a, 0, -1, -1, 0);
}

extern int g_eal35;
long huge35_kb(void);
static struct rte_pci_device g_pdev;
static struct rte_devargs g_devargs;
static pthread_t g_ctrl, g_io;

#define MTU 9001
#define RX_OFFLOADS (RTE_ETH_RX_OFFLOAD_IPV4_CKSUM | RTE_ETH_RX_OFFLOAD_UDP_CKSUM)
#define TX_OFFLOADS (RTE_ETH_TX_OFFLOAD_IPV4_CKSUM | RTE_ETH_TX_OFFLOAD_UDP_CKSUM | RTE_ETH_TX_OFFLOAD_MULTI_SEGS)

/* Brings the EAL up with no PCI scan and no hugepages, hands the function to the net_ena probe and
 * configures and starts the port as the tree's EnaPort does. */
static int port_up(long cpu, uint16_t *port_out, struct rte_mempool **rx_pool)
{
	char core[16], mem[16];
	snprintf(core, sizeof(core), "%ld", cpu);
	snprintf(mem, sizeof(mem), "%ld", env_long("MEM_MB", 1024));
	char *argv[] = {"ena35", "-l", core, "--no-pci", "--no-huge", "-m", mem, "--iova-mode=va",
			"--no-telemetry", "--no-shconf", NULL};
	int argc = (int)(sizeof(argv) / sizeof(argv[0])) - 1;
	g_eal35 = 1;
	int eal = rte_eal_init(argc, argv);
	g_eal35 = 0;
	if (eal < 0) {
		fprintf(stderr, "step eal: %s\n", rte_strerror(rte_errno));
		return 2;
	}
	if (posix_memalign((void **)&g_bar0, 4096, BAR0_SIZE) || posix_memalign((void **)&g_bar2, 1u << 21, BAR2_SIZE)) {
		return 2;
	}
	memset(g_bar0, 0, BAR0_SIZE);
	memset(g_bar2, 0, BAR2_SIZE);
	reg_wr(ENA_REGS_VERSION_OFF, 0x0201);
	reg_wr(ENA_REGS_CONTROLLER_VERSION_OFF, 0x00000301);
	reg_wr(ENA_REGS_CAPS_OFF, (10u << ENA_REGS_CAPS_RESET_TIMEOUT_SHIFT) | (48u << ENA_REGS_CAPS_DMA_ADDR_WIDTH_SHIFT) |
					  (15u << ENA_REGS_CAPS_ADMIN_CMD_TO_SHIFT));
	reg_wr(ENA_REGS_DEV_STS_OFF, ENA_REGS_DEV_STS_READY_MASK);
	g_ctrl_cpu = env_long("CTRL_CPU", cpu + 1);
	if (pthread_create(&g_ctrl, NULL, ctrl_thread, NULL) != 0) {
		return 2;
	}

	struct rte_pci_driver *drv;
	RTE_TAILQ_FOREACH(drv, &rte_pci_bus.driver_list, next) {
		if (strcmp(drv->driver.name, "net_ena") == 0) {
			break;
		}
	}
	if (drv == NULL) {
		fprintf(stderr, "step driver: net_ena is not registered\n");
		return 3;
	}
	memset(&g_pdev, 0, sizeof(g_pdev));
	g_pdev.addr.bus = (uint8_t)env_long("BUS", 0x35);
	g_pdev.id.vendor_id = 0x1d0f;
	g_pdev.id.device_id = 0xec20;
	g_pdev.id.class_id = 0x020001; /* bit 0: register reads go to the register file, not the read-less buffer */
	g_pdev.mem_resource[0].addr = g_bar0;
	g_pdev.mem_resource[0].len = BAR0_SIZE;
	g_pdev.mem_resource[2].addr = g_bar2;
	g_pdev.mem_resource[2].len = BAR2_SIZE;
	rte_pci_device_name(&g_pdev.addr, g_pdev.name, sizeof(g_pdev.name));
	g_pdev.device.name = g_pdev.name;
	g_pdev.device.numa_node = (int)rte_socket_id();
	g_pdev.device.bus = &rte_pci_bus.bus;
	g_pdev.device.driver = &drv->driver;
	g_pdev.driver = drv;
	/* The admin queue is polled: no interrupt comes from this function. */
	memset(&g_devargs, 0, sizeof(g_devargs));
	g_devargs.args = "control_path_poll_interval=500";
	g_pdev.device.devargs = &g_devargs;
	g_pdev.intr_handle = rte_intr_instance_alloc(RTE_INTR_INSTANCE_F_PRIVATE);
	if (g_pdev.intr_handle == NULL) {
		fprintf(stderr, "step intr handle\n");
		return 3;
	}
	int rc = drv->probe(drv, &g_pdev);
	if (rc != 0) {
		fprintf(stderr, "step probe: %d (admin commands seen %" PRIu64 ")\n", rc, g_admin_seen);
		return 4;
	}
	uint16_t port;
	if (rte_eth_dev_get_port_by_name(g_pdev.name, &port) != 0) {
		fprintf(stderr, "step port by name\n");
		return 4;
	}
	struct rte_eth_dev_info info;
	struct rte_ether_addr mac;
	if ((rc = rte_eth_dev_info_get(port, &info)) != 0 || (rc = rte_eth_macaddr_get(port, &mac)) != 0) {
		fprintf(stderr, "step info: %d\n", rc);
		return 5;
	}
	fprintf(stderr,
		"probe: driver %s mac %02x:%02x:%02x:%02x:%02x:%02x rx_capa %#" PRIx64 " tx_capa %#" PRIx64
		" max_mtu %u seg_max %u llq entry %u\n",
		info.driver_name, mac.addr_bytes[0], mac.addr_bytes[1], mac.addr_bytes[2], mac.addr_bytes[3],
		mac.addr_bytes[4], mac.addr_bytes[5], info.rx_offload_capa, info.tx_offload_capa, info.max_mtu,
		info.tx_desc_lim.nb_seg_max, g_llq_entry);
	if ((info.rx_offload_capa & RX_OFFLOADS) != RX_OFFLOADS || (info.tx_offload_capa & TX_OFFLOADS) != TX_OFFLOADS ||
	    info.max_mtu < MTU || info.tx_desc_lim.nb_seg_max < 4) {
		fprintf(stderr, "step qualify\n");
		return 5;
	}
	struct rte_eth_conf conf;
	memset(&conf, 0, sizeof(conf));
	conf.rxmode.mq_mode = RTE_ETH_MQ_RX_NONE;
	conf.rxmode.offloads = RX_OFFLOADS;
	conf.txmode.mq_mode = RTE_ETH_MQ_TX_NONE;
	conf.txmode.offloads = TX_OFFLOADS;
	uint16_t rx_ring = (uint16_t)env_long("RX_RING", 1024), tx_ring = 1024, mtu = 0;
	if ((rc = rte_eth_dev_configure(port, 1, 1, &conf)) != 0) {
		fprintf(stderr, "step configure: %d\n", rc);
		return 6;
	}
	if ((rc = rte_eth_dev_set_mtu(port, MTU)) != 0 || (rc = rte_eth_dev_get_mtu(port, &mtu)) != 0 || mtu != MTU) {
		fprintf(stderr, "step mtu: %d (%u)\n", rc, mtu);
		return 6;
	}
	if ((rc = rte_eth_dev_adjust_nb_rx_tx_desc(port, &rx_ring, &tx_ring)) != 0) {
		fprintf(stderr, "step rings: %d\n", rc);
		return 6;
	}
	if (*rx_pool == NULL) {
		*rx_pool = rte_pktmbuf_pool_create("rx35", 8191, 256, 0, RTE_PKTMBUF_HEADROOM + 9216, (int)rte_socket_id());
	}
	if (*rx_pool == NULL) {
		fprintf(stderr, "step rx pool: %s\n", rte_strerror(rte_errno));
		return 7;
	}
	if ((rc = rte_eth_dev_info_get(port, &info)) != 0) {
		return 7;
	}
	struct rte_eth_txconf txc = info.default_txconf;
	txc.offloads = TX_OFFLOADS;
	struct rte_eth_rxconf rxc = info.default_rxconf;
	rxc.offloads = RX_OFFLOADS;
	if ((rc = rte_eth_tx_queue_setup(port, 0, tx_ring, rte_socket_id(), &txc)) != 0) {
		fprintf(stderr, "step tx queue: %d\n", rc);
		return 8;
	}
	if ((rc = rte_eth_rx_queue_setup(port, 0, rx_ring, rte_socket_id(), &rxc, *rx_pool)) != 0) {
		fprintf(stderr, "step rx queue: %d\n", rc);
		return 8;
	}
	if ((rc = rte_eth_dev_start(port)) != 0) {
		fprintf(stderr, "step start: %d\n", rc);
		return 9;
	}
	__atomic_thread_fence(__ATOMIC_SEQ_CST);
	fprintf(stderr, "start: rings rx %u tx %u, admin commands %" PRIu64 " (%" PRIu64 " unsupported), queues tx %d rx %d\n",
		rx_ring, tx_ring, g_admin_seen, g_admin_unsupported, g_txq, g_rxq);
	if (g_txq < 0 || g_rxq < 0) {
		return 9;
	}
	*port_out = port;
	return 0;
}

/* The 42 bytes of Ethernet, IPv4 and UDP ahead of a frame, as the tree's wire templates write them:
 * don't-fragment, TTL 64, UDP, both checksum fields left to the device. */
static void wire_head(uint8_t *h, uint16_t total, uint16_t port)
{
	static const uint8_t peer[6] = {0x02, 0x35, 0x00, 0x00, 0x00, 0x02};
	memcpy(h, peer, 6);
	memcpy(h + 6, g_mac, 6);
	h[12] = 0x08;
	h[13] = 0x00;
	uint16_t ip_len = (uint16_t)(total - 14), udp_len = (uint16_t)(total - 34);
	h[14] = 0x45;
	h[15] = 0;
	h[16] = (uint8_t)(ip_len >> 8);
	h[17] = (uint8_t)ip_len;
	h[18] = h[19] = 0;
	h[20] = 0x40;
	h[21] = 0;
	h[22] = 64;
	h[23] = 17;
	h[24] = h[25] = 0;
	h[26] = 10; h[27] = 0; h[28] = 0; h[29] = 1;
	h[30] = 10; h[31] = 0; h[32] = 0; h[33] = 2;
	h[34] = (uint8_t)(port >> 8);
	h[35] = (uint8_t)port;
	h[36] = 0x23; h[37] = 0x35;
	h[38] = (uint8_t)(udp_len >> 8);
	h[39] = (uint8_t)udp_len;
	h[40] = h[41] = 0;
}


/* The shadow port of bet 35's in-place measure: the owner end of the pair's simulated link hands each
 * datagram it sends, each reclaim and each receive to this port as the tree's EnaPort would. */
#define HEAD_ROOM 2048u
#define ARENA_BUFS 256u
#define ARENA_BUF 16384u
#define SHADOW_BURST 32

static uint16_t g_port;
static struct rte_mempool *g_rxp, *g_hd, *g_pd;
static uint8_t *g_arena;
static long g_mode, g_prepare = 1, g_clean_at = 1, g_time, g_beyond;
static struct rte_mbuf *g_spare;
static uint64_t t_acc[5], t_calls[5], t_empty; /* prepare, burst, cleanup, receive, service */
#define T0() (g_time ? ticks() : 0)
#define T1(slot, from) do { if (g_time) { t_acc[slot] += ticks() - (from); t_calls[slot]++; } } while (0)
static uint64_t l_sent, l_cleaned, l_received, l_injected, l_short, l_clamped, l_misaligned, l_arena_at, l_turns;
static uint64_t l_pool_owed;
static uint32_t g_outstanding;
static uint64_t g_cause_ids[6];

/* A frame the wire hands to the function: its first line of bytes in the next posted buffer and its
 * receive completion. */
static void dev_inject_bytes(const uint8_t *bytes, uint32_t copy, uint32_t len)
{
	struct dev_sq *rx = &g_sq[g_rxq];
	struct dev_cq *rcq = &g_cq[rx->cq];
	uint16_t rtail = (uint16_t)reg_rd(RX_DB);
	const struct ena_eth_io_rx_desc *rd = (const void *)(rx->base + (size_t)(rx->head & (rx->depth - 1)) * sizeof(*rd));
	if (rx->head == rtail || len > rd->length) {
		g_dev_dropped++;
		return;
	}
	uint8_t *dst = (uint8_t *)(uintptr_t)((uint64_t)rd->buff_addr_lo | ((uint64_t)rd->buff_addr_hi << 32));
	if (bytes != NULL) {
		memcpy(dst, bytes, copy);
	} else {
		memset(dst, 0x5a, 64);
	}
	struct ena_eth_io_rx_cdesc_base c;
	memset(&c, 0, sizeof(c));
	c.status = ENA_ETH_IO_L3_PROTO_IPV4 | ((uint32_t)ENA_ETH_IO_L4_PROTO_UDP << 8) |
		   ENA_ETH_IO_RX_CDESC_BASE_L4_CSUM_CHECKED_MASK | ENA_ETH_IO_RX_CDESC_BASE_FIRST_MASK |
		   ENA_ETH_IO_RX_CDESC_BASE_LAST_MASK | ENA_ETH_IO_RX_CDESC_BASE_BUFFER_MASK |
		   ((uint32_t)rcq->phase << ENA_ETH_IO_RX_CDESC_BASE_PHASE_SHIFT);
	c.length = (uint16_t)len;
	c.req_id = rd->req_id;
	uint8_t *slot = rcq->base + (size_t)(rcq->tail & (rcq->depth - 1)) * rcq->entry;
	memcpy(slot + 4, (uint8_t *)&c + 4, sizeof(c) - 4);
	__atomic_store_n((uint32_t *)(void *)slot, c.status, __ATOMIC_RELEASE);
	if ((++rcq->tail & (rcq->depth - 1)) == 0) {
		rcq->phase ^= 1;
	}
	rx->head++;
}

static void dev_inject(uint32_t len)
{
	dev_inject_bytes(NULL, 0, len);
}

/* Requests of the main thread to the device thread, where the device runs on a CPU of its own. */
static _Atomic uint32_t g_inject_len[64];
static atomic_ulong g_inject_asked, g_inject_done;

static void *io35_thread(void *arg)
{
	(void)arg;
	cpu_set_t set;
	CPU_ZERO(&set);
	CPU_SET((int)g_io_cpu, &set);
	pthread_setaffinity_np(pthread_self(), sizeof(set), &set);
	unsigned long done = 0;
	while (!atomic_load_explicit(&g_io_stop, memory_order_relaxed)) {
		dev_io();
		unsigned long asked = atomic_load_explicit(&g_inject_asked, memory_order_acquire);
		while (done != asked) {
			dev_inject(atomic_load_explicit(&g_inject_len[done & 63], memory_order_relaxed));
			done++;
			atomic_store_explicit(&g_inject_done, done, memory_order_release);
		}
	}
	return NULL;
}

static void head_init(struct rte_mempool *mp, void *opaque, void *obj, unsigned idx)
{
	(void)mp; (void)opaque; (void)idx;
	struct rte_mbuf *m = obj;
	wire_head((uint8_t *)m->buf_addr + RTE_PKTMBUF_HEADROOM, 234, 0x4000);
}

void ena35_times(void);

void ena35_report(void)
{
	uint64_t causes[6] = {0}, sum = 0;
	if (g_mode == 1 || g_mode == 3) {
		rte_eth_xstats_get_by_id(g_port, g_cause_ids, causes, 6);
	}
	for (int i = 0; i < 6; i++) {
		sum += causes[i];
	}
	fprintf(stderr,
		"SHADOW35 mode %ld sent %" PRIu64 " cleaned %" PRIu64 " received %" PRIu64 " injected %" PRIu64
		" device_frames %" PRIu64 " entries %" PRIu64 " meta %" PRIu64 " dropped %" PRIu64 " bad %" PRIu64
		" short %" PRIu64 " clamped %" PRIu64 " misaligned %" PRIu64 " causes %" PRIu64 " turns %" PRIu64
		" llq %u prepare %ld huge_kb %ld\n",
		g_mode, l_sent, l_cleaned, l_received, l_injected, g_dev_frames, g_dev_entries, g_dev_meta, g_dev_dropped,
		g_dev_bad, l_short, l_clamped, l_misaligned, sum, l_turns, g_llq_entry, g_prepare, huge35_kb());
}

/* Brings the port up. Mode 1: each call reaches the driver. Mode 2: the pools' traffic of a frame and no
 * driver call. Mode 3: the port up and no call. */
int ena35_up(long cpu)
{
	g_mode = env_long("SHADOW35", 0);
	g_prepare = env_long("PREP35", 1);
	g_clean_at = env_long("CLEAN35", 1);
	g_beyond = env_long("BEYOND35", 0);
	g_time = env_long("TIME35", 0);
	for (int i = 0; i < 1000; i++) {
		uint64_t a = ticks();
		t_empty += ticks() - a;
	}
	g_llq_recommended = env_long("LLQ", 128) == 256 ? ENA_ADMIN_LIST_ENTRY_SIZE_256B : ENA_ADMIN_LIST_ENTRY_SIZE_128B;
	g_accel_flags = (uint32_t)env_long("ACCEL", 0);
	if (env_long("CSUM_FULL", 0)) {
		g_tx_offload |= ENA_ADMIN_FEATURE_OFFLOAD_DESC_TX_L4_IPV4_CSUM_FULL_MASK;
	}
	g_io_cpu = env_long("IO_CPU", -1);
	g_lean = 64;
	g_loopback = 0;
	int rc = port_up(cpu, &g_port, &g_rxp);
	if (rc != 0) {
		fprintf(stderr, "SHADOW35 bring-up stopped at step %d\n", rc);
		return rc;
	}
	g_hd = rte_pktmbuf_pool_create("hd35", 8191, 256, 0, RTE_PKTMBUF_HEADROOM + HEAD_ROOM, (int)rte_socket_id());
	g_pd = rte_pktmbuf_pool_create("pd35", 8191, 256, 0, 0, (int)rte_socket_id());
	g_arena = rte_malloc(NULL, (size_t)ARENA_BUFS * ARENA_BUF, 4096);
	if (g_hd == NULL || g_pd == NULL || g_arena == NULL) {
		return 10;
	}
	memset(g_arena, 0x35, (size_t)ARENA_BUFS * ARENA_BUF);
	rte_mempool_obj_iter(g_hd, head_init, NULL);
	static const char *const names[6] = {"tx_q0_prepare_ctx_err", "tx_q0_bad_req_id", "rx_q0_bad_desc_num",
					     "rx_q0_bad_req_id", "rx_q0_bad_desc", "rx_q0_unknown_error"};
	for (int i = 0; i < 6; i++) {
		if (rte_eth_xstats_get_id_by_name(g_port, names[i], &g_cause_ids[i]) != 0) {
			return 11;
		}
	}
	if (g_io_cpu >= 0 && pthread_create(&g_io, NULL, io35_thread, NULL) != 0) {
		return 13;
	}
	atexit(ena35_report);
	atexit(ena35_times);
	return 0;
}

/* The owner's send of `n` datagrams: `shape` holds three words a datagram, the head's bytes and the
 * bytes of up to two retained pieces. */
void ena35_send(const uint32_t *shape, uint32_t n)
{
	struct rte_mbuf *pk[SHADOW_BURST];
	if (g_mode != 1 && g_mode != 2) {
		return;
	}
	if (n > SHADOW_BURST) {
		l_clamped += n - SHADOW_BURST;
		n = SHADOW_BURST;
	}
	for (uint32_t i = 0; i < n; i++) {
		uint32_t head = shape[3 * i], piece[2] = {shape[3 * i + 1], shape[3 * i + 2]};
		if (head > HEAD_ROOM) {
			l_clamped++;
			head = HEAD_ROOM;
		}
		struct rte_mbuf *h = rte_pktmbuf_alloc(g_hd);
		if (h == NULL) {
			l_short++;
			n = i;
			break;
		}
		h->data_len = (uint16_t)head;
		h->pkt_len = head + piece[0] + piece[1];
		h->ol_flags = RTE_MBUF_F_TX_IPV4 | RTE_MBUF_F_TX_IP_CKSUM | RTE_MBUF_F_TX_UDP_CKSUM;
		h->l2_len = 14;
		h->l3_len = 20;
		h->l4_len = 8;
		struct rte_mbuf *at = h;
		uint8_t *src = g_arena + (size_t)(l_arena_at++ % (ARENA_BUFS - 1)) * ARENA_BUF + 4096;
		uint16_t segs = 1;
		for (unsigned k = 0; k < 2 && piece[k] != 0; k++) {
			struct rte_mbuf *s = rte_pktmbuf_alloc(g_pd);
			if (s == NULL) {
				l_short++;
				break;
			}
			s->buf_addr = src;
			s->buf_iova = (rte_iova_t)(uintptr_t)src;
			s->buf_len = (uint16_t)piece[k];
			s->data_off = 0;
			s->data_len = (uint16_t)piece[k];
			s->ol_flags = 0;
			s->next = NULL;
			at->next = s;
			at = s;
			src += piece[k];
			segs++;
		}
		h->nb_segs = segs;
		pk[i] = h;
	}
	if (g_mode == 2) {
		for (uint32_t i = 0; i < n; i++) {
			rte_pktmbuf_free(pk[i]);
		}
		return;
	}
	/* The driver asks for the line of the packet four slots past each one it sends: with BEYOND35=1 those
	 * slots hold a packet of the header pool, with BEYOND35=2 null, as a chain array never filled does. */
	if (g_beyond != 0) {
		if (g_spare == NULL) {
			g_spare = rte_pktmbuf_alloc(g_hd);
		}
		for (uint32_t i = n; i < n + 4 && i < SHADOW_BURST; i++) {
			pk[i] = g_beyond == 1 ? g_spare : NULL;
		}
	}
	uint16_t np = (uint16_t)n;
	uint64_t p0 = T0();
	if (g_prepare) {
		np = rte_eth_tx_prepare(g_port, 0, pk, (uint16_t)n);
	}
	T1(0, p0);
	uint64_t b0 = T0();
	uint16_t ns = rte_eth_tx_burst(g_port, 0, pk, np);
	T1(1, b0);
	for (uint32_t i = ns; i < n; i++) {
		l_short++;
		rte_pktmbuf_free(pk[i]);
	}
	l_sent += ns;
	g_outstanding += ns;
}

/* The owner's reclaim: the service turn at the tree's cadence, then the cleanup while the device holds a
 * frame. */
void ena35_reclaim(void)
{
	if (g_mode != 1) {
		return;
	}
	if ((l_turns++ & 63) == 0) {
		uint64_t s0 = T0();
		uint64_t causes[6];
		rte_timer_manage();
		rte_eth_xstats_get_by_id(g_port, g_cause_ids, causes, 6);
		T1(4, s0);
	}
	if (g_outstanding >= (uint32_t)g_clean_at || (g_outstanding > 0 && (l_turns & 63) == 1)) {
		uint64_t c0 = T0();
		int done = rte_eth_tx_done_cleanup(g_port, 0, 64);
		T1(2, c0);
		if (done > 0) {
			g_outstanding -= (uint32_t)done;
			l_cleaned += (uint64_t)done;
		}
	}
}

/* The owner's receive, where the simulated link delivered `expected` datagrams. */
uint32_t ena35_recv(uint32_t expected)
{
	struct rte_mbuf *rx[SHADOW_BURST];
	if (g_mode == 2) {
		for (; l_pool_owed > 0; l_pool_owed--) {
			struct rte_mbuf *m = rte_pktmbuf_alloc(g_rxp);
			if (m != NULL) {
				rte_pktmbuf_free(m);
			}
		}
		return expected;
	}
	if (g_mode != 1) {
		return expected;
	}
	uint64_t r0 = T0();
	uint16_t n = rte_eth_rx_burst(g_port, 0, rx, SHADOW_BURST);
	T1(3, r0);
	for (uint16_t i = 0; i < n; i++) {
		rte_pktmbuf_free(rx[i]);
	}
	l_received += n;
	if (n != expected) {
		l_misaligned++;
	}
	return n;
}

/* The wire toward the owner: the client sent a datagram of `len` bytes. */
void ena35_wire_to_owner(uint32_t len)
{
	if (g_mode == 2) {
		l_pool_owed++;
		return;
	}
	if (g_mode != 1) {
		return;
	}
	l_injected++;
	if (g_io_cpu >= 0) {
		unsigned long asked = atomic_load_explicit(&g_inject_asked, memory_order_relaxed);
		atomic_store_explicit(&g_inject_len[asked & 63], len, memory_order_relaxed);
		atomic_store_explicit(&g_inject_asked, asked + 1, memory_order_release);
		while (atomic_load_explicit(&g_inject_done, memory_order_acquire) != asked + 1) {
		}
	} else {
		dev_inject(len);
	}
}

/* The wire from the owner: the device takes what the owner's port holds for it. */
void ena35_wire_from_owner(void)
{
	if (g_mode != 1) {
		return;
	}
	if (g_io_cpu >= 0) {
		while (atomic_load_explicit(&g_dev_done, memory_order_acquire) < l_sent) {
		}
	} else {
		dev_io();
	}
}

/* The timed regions of a process run with TIME35=1: ticks and calls of each, and the cost of an empty
 * region over 1,000 pairs of counter reads. */
void ena35_times(void)
{
	static const char *const names[5] = {"prepare", "burst", "cleanup", "receive", "service"};
	if (!g_time) {
		return;
	}
	double per_tick = 1e9 / (double)tick_hz(), empty = (double)t_empty / 1000.0;
	fprintf(stderr, "SHADOW35T empty %.2f", empty * per_tick);
	for (int i = 0; i < 5; i++) {
		double net = t_calls[i] ? ((double)t_acc[i] / (double)t_calls[i] - empty) * per_tick : 0.0;
		fprintf(stderr, " %s %" PRIu64 " calls %.2f ns", names[i], t_calls[i], net);
	}
	fprintf(stderr, "\n");
}

/* Part 5: the tree's own burst logic over the driver. The research port of the tree's `Port` trait forwards
 * its five datapath calls here; the receive pool is the tree's own, served by the tree's ops. */
static uint16_t g_bport;

void ena35b_report(void)
{
	uint64_t causes[6] = {0}, sum = 0;
	rte_eth_xstats_get_by_id(g_bport, g_cause_ids, causes, 6);
	for (int i = 0; i < 6; i++) {
		sum += causes[i];
	}
	fprintf(stderr, "ARM35B device_frames %" PRIu64 " entries %" PRIu64 " meta %" PRIu64 " dropped %" PRIu64
			" bad %" PRIu64 " causes %" PRIu64 " llq %u huge_kb %ld\n",
		g_dev_frames, g_dev_entries, g_dev_meta, g_dev_dropped, g_dev_bad, sum, g_llq_entry, huge35_kb());
}

int ena35b_up(long cpu, struct rte_mempool *rx)
{
	g_llq_recommended = env_long("LLQ", 128) == 256 ? ENA_ADMIN_LIST_ENTRY_SIZE_256B : ENA_ADMIN_LIST_ENTRY_SIZE_128B;
	g_accel_flags = (uint32_t)env_long("ACCEL", 0);
	if (env_long("CSUM_FULL", 0)) {
		g_tx_offload |= ENA_ADMIN_FEATURE_OFFLOAD_DESC_TX_L4_IPV4_CSUM_FULL_MASK;
	}
	g_lean = (size_t)env_long("LEAN", 256);
	g_loopback = 0;
	struct rte_mempool *pool = rx;
	int rc = port_up(cpu, &g_bport, &pool);
	if (rc != 0) {
		fprintf(stderr, "ARM35B bring-up stopped at step %d\n", rc);
		return rc;
	}
	static const char *const names[6] = {"tx_q0_prepare_ctx_err", "tx_q0_bad_req_id", "rx_q0_bad_desc_num",
					     "rx_q0_bad_req_id", "rx_q0_bad_desc", "rx_q0_unknown_error"};
	for (int i = 0; i < 6; i++) {
		if (rte_eth_xstats_get_id_by_name(g_bport, names[i], &g_cause_ids[i]) != 0) {
			return 11;
		}
	}
	atexit(ena35b_report);
	return 0;
}

uint16_t ena35b_rx(struct rte_mbuf **out, uint16_t n)
{
	return rte_eth_rx_burst(g_bport, 0, out, n);
}

uint16_t ena35b_prepare(struct rte_mbuf **pk, uint16_t n)
{
	return rte_eth_tx_prepare(g_bport, 0, pk, n);
}

uint16_t ena35b_burst(struct rte_mbuf **pk, uint16_t n)
{
	return rte_eth_tx_burst(g_bport, 0, pk, n);
}

int ena35b_cleanup(uint32_t budget)
{
	return rte_eth_tx_done_cleanup(g_bport, 0, budget);
}

void ena35b_service(void)
{
	uint64_t causes[6];
	rte_timer_manage();
	rte_eth_xstats_get_by_id(g_bport, g_cause_ids, causes, 6);
}

/* The device takes every frame the port holds for it and completes each; returns the frames taken. */
uint32_t ena35b_dev_sink(void)
{
	return dev_io();
}

/* The device takes one frame, with every byte, into `out`; returns its length, or 0 where the port holds none
 * or the frame is longer than `cap`. */
uint32_t ena35b_dev_take(uint8_t *out, uint32_t cap)
{
	size_t lean = g_lean;
	g_lean = 0;
	g_take_limit = 1;
	unsigned n = dev_io();
	g_take_limit = 0;
	g_lean = lean;
	if (n != 1 || g_last_len > cap) {
		return 0;
	}
	memcpy(out, g_frame, g_last_len);
	return (uint32_t)g_last_len;
}

/* The wire hands the device a frame of `len` bytes; returns the frames the device has dropped so far. */
uint64_t ena35b_dev_inject(const uint8_t *bytes, uint32_t copy, uint32_t len)
{
	dev_inject_bytes(bytes, copy, len);
	return g_dev_dropped;
}

uint64_t ena35b_ticks(void)
{
	return ticks();
}

uint64_t ena35b_hz(void)
{
	return tick_hz();
}
