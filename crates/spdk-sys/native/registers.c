/* SPDX-License-Identifier: BSD-3-Clause */
#define ALLOW_EXPERIMENTAL_API

#include <errno.h>
#include <string.h>

#include <bus_pci_driver.h>
#include <rte_bus.h>
#include <rte_bus_pci.h>
#include <rte_ethdev.h>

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
