/* SPDX-License-Identifier: BSD-3-Clause */
#include <errno.h>

#include <rte_errno.h>
#include <rte_memory.h>

static void keep(enum rte_mem_event event, const void *addr, size_t len, void *arg)
{
	const char *at = addr;
	const char *end = at + len;

	(void)arg;
	if (event != RTE_MEM_EVENT_ALLOC) {
		return;
	}
	while (at < end) {
		struct rte_memseg *page = rte_mem_virt2memseg(at, NULL);

		if (page == NULL) {
			return;
		}
		page->flags |= RTE_MEMSEG_FLAG_DO_NOT_FREE;
		at += page->hugepage_sz;
	}
}

int spdk_sys_keep_pages(void)
{
	if (rte_mem_event_callback_register("spdk-sys-keep", keep, NULL) == 0 || rte_errno == EEXIST) {
		return 0;
	}
	return -rte_errno;
}
