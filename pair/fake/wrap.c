#include <stdint.h>
#include <spdk/env.h>

/* SPDK's spdk_vtophys answers no address in an environment without hugepages. The link wraps it
 * with this copy of its body over a map whose translation of each registered 2 MiB unit is the
 * unit's own address. */
#define UNIT_2MB (1ull << 21)

static struct spdk_mem_map *g_identity;

static int identity_notify(void *ctx, struct spdk_mem_map *map, enum spdk_mem_map_notify_action action, void *vaddr, size_t len)
{
	(void)ctx;
	uint64_t at = (uint64_t)(uintptr_t)vaddr;
	int rc = 0;
	for (; len > 0 && rc == 0; at += UNIT_2MB, len -= UNIT_2MB) {
		rc = action == SPDK_MEM_MAP_NOTIFY_REGISTER
			     ? spdk_mem_map_set_translation(map, at, UNIT_2MB, at)
			     : spdk_mem_map_clear_translation(map, at, UNIT_2MB);
	}
	return rc;
}

static int identity_contiguous(uint64_t a, uint64_t b)
{
	return b - a == UNIT_2MB;
}

int identity_map_init(void)
{
	static const struct spdk_mem_map_ops ops = {
		.notify_cb = identity_notify,
		.are_contiguous = identity_contiguous,
	};
	g_identity = spdk_mem_map_alloc(SPDK_VTOPHYS_ERROR, &ops, NULL);
	return g_identity == NULL ? -1 : 0;
}

uint64_t __wrap_spdk_vtophys(const void *buf, uint64_t *size)
{
	uint64_t vaddr = (uint64_t)(uintptr_t)buf;
	uint64_t paddr_2mb = spdk_mem_map_translate(g_identity, vaddr, size);
	if (paddr_2mb == SPDK_VTOPHYS_ERROR) {
		return SPDK_VTOPHYS_ERROR;
	}
	return paddr_2mb + (vaddr & (UNIT_2MB - 1));
}
