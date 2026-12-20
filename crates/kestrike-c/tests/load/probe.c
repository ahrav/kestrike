/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * The load test reads three lines from the probe: `version <answer>`, the
 * return value of `kestrike_version()`, `mapped <count>` and
 * `caught <signals>`. `mapped <count>` counts entries in `/proc/self/maps`
 * containing `librte_` or `libspdk_`, including matches in directory names.
 * The `caught` line names the signals whose action is a handler when the
 * probe ends, in order of their numbers: SIGBUS by its name and every other
 * signal by its number, or `-` where no signal has a handler. A process
 * starts with no handler, so the line names the handlers the load set and,
 * in a probe compiled with PROBE_HANDLER defined, the one the probe sets
 * itself for SIGUSR1.
 *
 * Compiled as it stands, the probe is linked against the library, which the
 * loader maps at program start. Compiled with PROBE_DLOPEN defined, it names
 * no library at link time and loads `libkestrike_c.so` through dlopen, which
 * finds it by the executable's run path. A failed load, lookup, read of the
 * map or reading of the signals' actions prints its reason on standard error
 * and exits 1.
 */

#define _POSIX_C_SOURCE 200809L

#include <inttypes.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifdef PROBE_DLOPEN
#include <dlfcn.h>
#else
uint32_t kestrike_version(void);
#endif

#ifdef PROBE_HANDLER
static void handled(int number)
{
	(void)number;
}
#endif

/*
 * `caught` formats a suffix for the `caught` label in `line`: the signals
 * from 1 to SIGRTMAX whose action is a handler, each with a leading space,
 * or ` -` where no signal has one. It returns -1 where the suffix does not
 * fit `size` bytes.
 */
static int caught(char *line, size_t size)
{
	struct sigaction action;
	size_t used = 0;
	int written;

	for (int number = 1; number <= SIGRTMAX; number++) {
		if (sigaction(number, NULL, &action) != 0 || action.sa_handler == SIG_DFL ||
		    action.sa_handler == SIG_IGN) {
			continue;
		}
		if (number == SIGBUS) {
			written = snprintf(line + used, size - used, " SIGBUS");
		} else {
			written = snprintf(line + used, size - used, " %d", number);
		}
		if (written < 0 || (size_t)written >= size - used) {
			return -1;
		}
		used += (size_t)written;
	}
	if (used == 0) {
		written = snprintf(line, size, " -");
		if (written < 0 || (size_t)written >= size) {
			return -1;
		}
	}
	return 0;
}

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
	char handlers[512];
#ifdef PROBE_HANDLER
	struct sigaction own;
#endif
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
#ifdef PROBE_HANDLER
	memset(&own, 0, sizeof own);
	own.sa_handler = handled;
	if (sigaction(SIGUSR1, &own, NULL) != 0) {
		fprintf(stderr, "probe: the handler for SIGUSR1 could not be set\n");
		return 1;
	}
#endif
	count = mapped();
	if (count < 0) {
		fprintf(stderr, "probe: /proc/self/maps could not be read\n");
		return 1;
	}
	if (caught(handlers, sizeof handlers) != 0) {
		fprintf(stderr, "probe: the signals with a handler do not fit one line\n");
		return 1;
	}
	printf("version %" PRIu32 "\nmapped %d\ncaught%s\n", version, count, handlers);
	return 0;
}
