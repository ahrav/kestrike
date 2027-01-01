/* SPDX-License-Identifier: BSD-3-Clause */
#define ALLOW_EXPERIMENTAL_API

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <bus_pci_driver.h>
#include <rte_bus.h>
#include <rte_bus_pci.h>
#include <rte_ethdev.h>
#include <rte_memzone.h>

static const struct rte_pci_device *function(uint16_t port_id, int *error)
{
	struct rte_eth_dev_info info;

	*error = rte_eth_dev_info_get(port_id, &info);
	if (*error != 0) {
		return NULL;
	}
	if (info.device == NULL || rte_dev_bus(info.device) == NULL ||
	    strcmp(rte_bus_name(rte_dev_bus(info.device)), "pci") != 0) {
		*error = -ENODEV;
		return NULL;
	}
	return RTE_DEV_TO_PCI_CONST(info.device);
}

int spdk_sys_eth_register_read(uint16_t port_id, uint64_t offset, uint32_t *value)
{
	int error;
	const struct rte_pci_device *pci = function(port_id, &error);

	if (pci == NULL) {
		return error;
	}
	return rte_pci_mmio_read(pci, 0, value, sizeof(*value), offset) == sizeof(*value) ? 0 : -EIO;
}

int spdk_sys_eth_register_write(uint16_t port_id, uint64_t offset, uint32_t value)
{
	int error;
	const struct rte_pci_device *pci = function(port_id, &error);

	if (pci == NULL) {
		return error;
	}
	return rte_pci_mmio_write(pci, 0, &value, sizeof(value), offset) == sizeof(value) ? 0 : -EIO;
}

struct ring_zones {
	char prefix[RTE_MEMZONE_NAMESIZE];
	size_t len;
	unsigned count;
	struct {
		unsigned long number;
		void *at;
	} zones[8];
};

static void ring_zone(const struct rte_memzone *zone, void *arg)
{
	struct ring_zones *rings = arg;
	size_t prefix = strlen(rings->prefix);

	if (zone->len != rings->len || strncmp(zone->name, rings->prefix, prefix) != 0 ||
	    rings->count == sizeof(rings->zones) / sizeof(rings->zones[0])) {
		return;
	}
	rings->zones[rings->count].number = strtoul(zone->name + prefix, NULL, 10);
	rings->zones[rings->count++].at = zone->addr;
}

void *spdk_sys_eth_receive_completions(uint16_t port_id, size_t len)
{
	struct ring_zones rings = {.len = len};
	unsigned long lowest = 0;
	void *found = NULL;
	unsigned i, j;

	snprintf(rings.prefix, sizeof(rings.prefix), "ena_p%u_mz", (unsigned)port_id);
	rte_memzone_walk(ring_zone, &rings);
	for (i = 0; i < rings.count; i++) {
		for (j = 0; j < rings.count; j++) {
			if (rings.zones[j].number == rings.zones[i].number + 1 &&
			    (found == NULL || rings.zones[j].number < lowest)) {
				lowest = rings.zones[j].number;
				found = rings.zones[j].at;
			}
		}
	}
	return found;
}
