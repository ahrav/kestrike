/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * The load test's probe. It calls kestrike_version and prints two lines,
 * `version <answer>` and `mapped <count>`, where the count is the number of
 * places its own map, /proc/self/maps, holds `librte_` or `libspdk_`. It is
 * 0 where no path of the map holds either, and so where the process maps no
 * shared SPDK or DPDK library; a path that holds one in a directory's name
 * counts as well, and an object counts once for each line that names it.
 *
 * Compiled as it stands, the probe is linked against the library, which the
 * loader maps at program start. Compiled with PROBE_DLOPEN defined, it names
 * no library at link time and loads `libkestrike_c.so` through dlopen, which
 * finds it by the executable's run path. A failed load, lookup or read of
 * the map prints its reason on standard error and exits 1.
 */

#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifdef PROBE_DLOPEN
#include <dlfcn.h>
#else
uint32_t kestrike_version(void);
#endif

/*
 * Counts the places the process's map names either library prefix, or
 * returns -1 where the map cannot be read. `tail` holds the last eight bytes
 * read, the length of the longer prefix, as a string.
 */
static int mapped(void)
{
	FILE *maps = fopen("/proc/self/maps", "r");
	char tail[9] = {0};
	int byte, count = 0;

	if (maps == NULL) {
		return -1;
	}
	while ((byte = fgetc(maps)) != EOF) {
		memmove(tail, tail + 1, 7);
		tail[7] = (char)byte;
		if (strcmp(tail + 1, "librte_") == 0 || strcmp(tail, "libspdk_") == 0) {
			count++;
		}
	}
	if (ferror(maps)) {
		count = -1;
	}
	fclose(maps);
	return count;
}

int main(void)
{
	uint32_t version;
	int count;
#ifdef PROBE_DLOPEN
	void *library = dlopen("libkestrike_c.so", RTLD_NOW | RTLD_LOCAL);
	uint32_t (*call)(void);

	if (library == NULL) {
		fprintf(stderr, "probe: dlopen: %s\n", dlerror());
		return 1;
	}
	call = (uint32_t (*)(void))dlsym(library, "kestrike_version");
	if (call == NULL) {
		fprintf(stderr, "probe: dlsym: %s\n", dlerror());
		return 1;
	}
	version = call();
#else
	version = kestrike_version();
#endif
	count = mapped();
	if (count < 0) {
		fprintf(stderr, "probe: /proc/self/maps could not be read\n");
		return 1;
	}
	printf("version %" PRIu32 "\nmapped %d\n", version, count);
	return 0;
}
