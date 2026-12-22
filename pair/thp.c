// A preloaded shim: each anonymous mapping and each allocation of 2 MiB or more that the program asks of the C library is advised
// MADV_HUGEPAGE before its first touch, so the test platform's heap backing takes transparent huge pages
// where the host's setting is "madvise". It stands for the huge pages the production platform maps.
// Build: gcc-14 -O2 -shared -fPIC -o thp.so thp.c
#define _GNU_SOURCE
#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/mman.h>
#include <sys/types.h>

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);
extern void *__libc_memalign(size_t, size_t);

static void *advised(void *at, size_t length) {
    if (at && length >= ((size_t)2 << 20)) {
        uintptr_t from = (uintptr_t)at & ~(uintptr_t)4095;
        madvise((void *)from, (uintptr_t)at + length - from, MADV_HUGEPAGE);
    }
    return at;
}

extern void *__mmap(void *, size_t, int, int, int, off_t);

// The test platform's heap backing maps its regions with mmap itself.
void *mmap(void *addr, size_t length, int prot, int flags, int fd, off_t offset) {
    void *at = __mmap(addr, length, prot, flags, fd, offset);
    if (at != MAP_FAILED && (flags & MAP_ANONYMOUS) && length >= ((size_t)2 << 20)) madvise(at, length, MADV_HUGEPAGE);
    return at;
}

void *malloc(size_t size) { return advised(__libc_malloc(size), size); }
void *calloc(size_t count, size_t size) { return advised(__libc_calloc(count, size), count * size); }
void *realloc(void *old, size_t size) { return advised(__libc_realloc(old, size), size); }
void *memalign(size_t alignment, size_t size) { return advised(__libc_memalign(alignment, size), size); }
void *aligned_alloc(size_t alignment, size_t size) { return advised(__libc_memalign(alignment, size), size); }
int posix_memalign(void **out, size_t alignment, size_t size) {
    void *at = __libc_memalign(alignment, size);
    if (!at) return ENOMEM;
    *out = advised(at, size);
    return 0;
}
