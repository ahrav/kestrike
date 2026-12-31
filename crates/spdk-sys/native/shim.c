/* SPDX-License-Identifier: BSD-3-Clause */

#include <errno.h>
#include <stdio.h>
#include <string.h>

#include <rte_bus.h>
#include <rte_errno.h>
#include <rte_ethdev.h>
#include <rte_ip4.h>
#include <rte_lcore.h>
#include <rte_mbuf.h>
#include <rte_mempool.h>
#include <rte_version.h>
#include <spdk/env.h>
#include <spdk/log.h>
#include <spdk/nvme.h>

#include "shim.h"

void spdk_sys_log_disable_syslog(void) { spdk_log_set_level(SPDK_LOG_DISABLED); }

int spdk_sys_rte_errno(void) { return rte_errno; }
void spdk_sys_rte_errno_clear(void) { rte_errno = 0; }
unsigned spdk_sys_rte_lcore_id(void) { return rte_lcore_id(); }
bool spdk_sys_rte_library_matches_headers(void)
{
	char header[32];

	/* The pinned headers declare an empty release suffix. */
	snprintf(header, sizeof(header), "%s %d.%02d.%d", RTE_VER_PREFIX, RTE_VER_YEAR, RTE_VER_MONTH,
		 RTE_VER_MINOR);
	return strncmp(rte_version(), header, sizeof(header)) == 0;
}

uint16_t spdk_sys_rte_eth_rx_burst(uint16_t port_id, uint16_t queue_id, struct rte_mbuf **rx_pkts,
				   uint16_t nb_pkts)
{
	return rte_eth_rx_burst(port_id, queue_id, rx_pkts, nb_pkts);
}

uint16_t spdk_sys_rte_eth_tx_burst(uint16_t port_id, uint16_t queue_id, struct rte_mbuf **tx_pkts,
				   uint16_t nb_pkts)
{
	return rte_eth_tx_burst(port_id, queue_id, tx_pkts, nb_pkts);
}

uint16_t spdk_sys_rte_eth_tx_prepare(uint16_t port_id, uint16_t queue_id,
				     struct rte_mbuf **tx_pkts, uint16_t nb_pkts)
{
	return rte_eth_tx_prepare(port_id, queue_id, tx_pkts, nb_pkts);
}

uint32_t spdk_sys_nvme_cc_en_mask(void)
{
	union spdk_nvme_cc_register cc = {.raw = 0};
	cc.bits.en = 1;
	return cc.raw;
}

uint32_t spdk_sys_nvme_csts_rdy_mask(void)
{
	union spdk_nvme_csts_register csts = {.raw = 0};
	csts.bits.rdy = 1;
	return csts.raw;
}

_Static_assert(__builtin_types_compatible_p(__typeof__(spdk_pci_device_is_removed),
					    bool(struct spdk_pci_device *)),
	       "src/lib.rs declares spdk_pci_device_is_removed as bool(struct spdk_pci_device *)");

_Static_assert(__builtin_types_compatible_p(__typeof__(spdk_nvme_ctrlr_get_flags),
					    uint64_t(struct spdk_nvme_ctrlr *)),
	       "src/lib.rs declares spdk_nvme_ctrlr_get_flags as uint64_t(struct spdk_nvme_ctrlr *)");

_Static_assert(__builtin_types_compatible_p(__typeof__(spdk_nvme_ctrlr_get_max_sges),
					    uint16_t(const struct spdk_nvme_ctrlr *)),
	       "src/lib.rs declares spdk_nvme_ctrlr_get_max_sges as uint16_t(const struct spdk_nvme_ctrlr *)");

_Static_assert(SPDK_NVME_CTRLR_SGL_SUPPORTED == 1,
	       "src/lib.rs states SPDK_NVME_CTRLR_SGL_SUPPORTED as 1");

_Static_assert(__builtin_types_compatible_p(__typeof__(rte_thread_register), int(void)),
	       "src/lib.rs declares rte_thread_register as int(void)");

_Static_assert(__builtin_types_compatible_p(__typeof__(rte_thread_unregister), void(void)),
	       "src/lib.rs declares rte_thread_unregister as void(void)");

_Static_assert(__builtin_types_compatible_p(__typeof__(spdk_nvme_ctrlr_get_numa_id),
					    int32_t(struct spdk_nvme_ctrlr *)),
	       "src/lib.rs declares spdk_nvme_ctrlr_get_numa_id as int32_t(struct spdk_nvme_ctrlr *)");

_Static_assert(__builtin_types_compatible_p(__typeof__(spdk_zmalloc),
					    void *(size_t, size_t, uint64_t *, int, uint32_t)),
	       "src/lib.rs declares spdk_zmalloc with these types");

_Static_assert(__builtin_types_compatible_p(__typeof__(spdk_free), void(void *)),
	       "src/lib.rs declares spdk_free as void(void *)");

_Static_assert(SPDK_MALLOC_DMA == 1, "src/lib.rs states SPDK_MALLOC_DMA as 1");

int spdk_sys_nvme_ns_writev_whole(struct spdk_nvme_ns *ns, struct spdk_nvme_qpair *qpair, uint64_t lba,
				  uint32_t lba_count, spdk_nvme_cmd_cb cb_fn, void *cb_arg,
				  spdk_nvme_req_reset_sgl_cb reset_sgl_fn,
				  spdk_nvme_req_next_sge_cb next_sge_fn)
{
	uint32_t sector = spdk_nvme_ns_get_extended_sector_size(ns);
	struct spdk_nvme_cmd cmd = {.opc = SPDK_NVME_OPC_WRITE, .nsid = spdk_nvme_ns_get_id(ns)};

	/* The shim returns EINVAL before calling spdk_nvme_ctrlr_cmd_iov_raw_with_md when a zero sector size indicates a removed namespace. */
	if (sector == 0) {
		return -EINVAL;
	}
	cmd.cdw10 = (uint32_t)lba;
	cmd.cdw11 = (uint32_t)(lba >> 32);
	cmd.cdw12 = lba_count - 1;
	return spdk_nvme_ctrlr_cmd_iov_raw_with_md(spdk_nvme_ns_get_ctrlr(ns), qpair, &cmd,
						   lba_count * sector, NULL, cb_fn, cb_arg,
						   reset_sgl_fn, next_sge_fn);
}

_Static_assert(__builtin_types_compatible_p(
		       __typeof__(spdk_sys_nvme_ns_writev_whole),
		       int(struct spdk_nvme_ns *, struct spdk_nvme_qpair *, uint64_t, uint32_t,
			   spdk_nvme_cmd_cb, void *, void (*)(void *, uint32_t),
			   int (*)(void *, void **, uint32_t *))),
	       "src/lib.rs declares spdk_sys_nvme_ns_writev_whole and its two list callbacks with these types");

/* An unresolved weak reference to eal_memalloc_set_page_hold evaluates to null. */
void eal_memalloc_set_page_hold(int (*hold)(void *addr, size_t len),
				void (*release)(void *addr, size_t len)) __attribute__((weak));

int spdk_sys_page_hold_set(int (*hold)(void *addr, size_t len),
			   void (*release)(void *addr, size_t len))
{
	if (!eal_memalloc_set_page_hold) {
		return -ENOSYS;
	}
	eal_memalloc_set_page_hold(hold, release);
	return 0;
}

#include "layout.inc"

const struct spdk_sys_layout *spdk_sys_layout_table(size_t *count)
{
	*count = sizeof(spdk_sys_layouts) / sizeof(spdk_sys_layouts[0]);
	return spdk_sys_layouts;
}
