/* SPDX-License-Identifier: BSD-3-Clause */
/*
 * The PCI bus object DPDK exports as rte_pci_bus: the generic bus followed
 * by its device and driver lists. The bus driver keeps this definition
 * private, so the build script reads the exported symbol's size from the
 * installed archive and this assertion refuses a definition that differs.
 * A source that includes this header compiles with that size as
 * SPDK_SYS_PCI_BUS_SIZE.
 */
#ifndef SPDK_SYS_PCI_BUS_H
#define SPDK_SYS_PCI_BUS_H

#include <string.h>

#include <bus_driver.h>
#include <bus_pci_driver.h>
#include <rte_bus.h>

struct spdk_sys_pci_bus {
	struct rte_bus bus;
	RTE_TAILQ_HEAD(, rte_pci_device) device_list;
	RTE_TAILQ_HEAD(, rte_pci_driver) driver_list;
};
_Static_assert(sizeof(struct spdk_sys_pci_bus) == SPDK_SYS_PCI_BUS_SIZE,
	       "rte_pci_bus layout differs from the installed bus driver");
extern struct spdk_sys_pci_bus rte_pci_bus;

/*
 * The driver the PCI bus lists under `name`, or NULL. It reads the list only
 * where the generic prefix of the object is the bus DPDK finds by name.
 */
static inline struct rte_pci_driver *spdk_sys_pci_driver(const char *name)
{
	struct rte_pci_driver *driver;

	if (rte_bus_find_by_name("pci") != &rte_pci_bus.bus) {
		return NULL;
	}
	RTE_TAILQ_FOREACH(driver, &rte_pci_bus.driver_list, next) {
		if (driver->driver.name != NULL && strcmp(driver->driver.name, name) == 0) {
			return driver;
		}
	}
	return NULL;
}

#endif
