/* SPDX-License-Identifier: BSD-3-Clause */
/* The post-initialization registry query. */

#include <string.h>

#include <rte_mempool.h>
#include <spdk/nvme.h>

#include "pci_bus.h"
#include "shim.h"

static bool mempool_ops_registered(const char *name)
{
	uint32_t i;

	for (i = 0; i < rte_mempool_ops_table.num_ops; i++) {
		if (strcmp(rte_mempool_ops_table.ops[i].name, name) == 0) {
			return true;
		}
	}
	return false;
}

void spdk_sys_registry_query(struct spdk_sys_registry *out)
{
	out->nvme_pcie_transport = spdk_nvme_transport_available_by_name(SPDK_NVME_TRANSPORT_NAME_PCIE);
	out->pci_bus = rte_bus_find_by_name("pci") != NULL;
	out->ena_pmd = spdk_sys_pci_driver("net_ena") != NULL;
	out->ring_mempool = mempool_ops_registered("ring_sp_sc") && mempool_ops_registered("ring_mp_mc");
}
