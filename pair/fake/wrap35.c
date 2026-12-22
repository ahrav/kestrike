/* bet 35: with HUGE35=1 the EAL's memory of a run with no hugetlbfs is an anonymous mapping advised as
 * transparent huge pages, where the EAL as installed maps a memfd on 4,096-byte pages. The two wraps act only
 * while `g_eal35` is set, which the harness does around `rte_eal_init`. Research code of the outside seat. */
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/types.h>

int g_eal35;
static int g_huge35 = -1;

int __real_memfd_create(const char *name, unsigned int flags);
void *__real_mmap64(void *addr, size_t len, int prot, int flags, int fd, off_t off);

static int huge(void)
{
	if (g_huge35 < 0) {
		const char *v = getenv("HUGE35");
		g_huge35 = v != NULL && v[0] == '1';
	}
	return g_huge35;
}

int __wrap_memfd_create(const char *name, unsigned int flags)
{
	if (g_eal35 && huge()) {
		errno = ENOSYS;
		return -1;
	}
	return __real_memfd_create(name, flags);
}

void *__wrap_mmap64(void *addr, size_t len, int prot, int flags, int fd, off_t off)
{
	void *p = __real_mmap64(addr, len, prot, flags, fd, off);
	if (g_eal35 && huge() && p != MAP_FAILED && (flags & MAP_ANONYMOUS) && (prot & PROT_WRITE) && len >= ((size_t)8 << 20)) {
		madvise(p, len, MADV_HUGEPAGE);
	}
	return p;
}

/* The process's anonymous huge pages in kB, by the kernel's rollup. */
long huge35_kb(void)
{
	FILE *f = fopen("/proc/self/smaps_rollup", "r");
	char line[256];
	long kb = -1;
	while (f != NULL && fgets(line, sizeof(line), f) != NULL) {
		if (strncmp(line, "AnonHugePages:", 14) == 0) {
			kb = strtol(line + 14, NULL, 10);
		}
	}
	if (f != NULL) {
		fclose(f);
	}
	return kb;
}
