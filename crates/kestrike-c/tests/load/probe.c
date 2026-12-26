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
 *
 * With one argument the probe prints neither line and does this behind the
 * load instead:
 *
 *   signals  prints `caught` and the number of each signal whose action is
 *            a handler, in rising order, or `caught -` where none is;
 *   fault    reads a page mapped behind the end of an empty file, which is a
 *            bus fault of the program's own;
 *   handled  sets a SIGBUS handler of its own ahead of the dlopen, prints
 *            the `caught` line behind the load and takes the same fault; the
 *            handler writes `own` and exits 0. In a probe linked against the
 *            library the load stands ahead of `main`, and the handler is set
 *            behind it.
 *
 * A read that returns from its fault prints `returned`. The probe arms an
 * alarm of five seconds ahead of the fault, so a fault that repeats without
 * end ends the probe by SIGALRM, and sets its limit on a core file to 0, so
 * an end by SIGBUS writes none. An argument of another form exits 1.
 */

#define _POSIX_C_SOURCE 200809L

#include <inttypes.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <unistd.h>

#ifdef PROBE_DLOPEN
#include <dlfcn.h>
#else
uint32_t kestrike_version(void);
#endif

/* Writes `own` and exits 0, by calls that are safe in a signal handler. */
static void own(int number)
{
	(void)number;
	if (write(STDOUT_FILENO, "own\n", 4) != 4) {
		_exit(1);
	}
	_exit(0);
}

/*
 * Prints the `caught` line: the number of each signal from 1 to SIGRTMAX
 * whose action is a handler, or `-` where none is. A number whose action
 * cannot be read, as the two the C library keeps for itself, has no
 * handler a program set.
 */
static void caught(void)
{
	struct sigaction action;
	int handlers = 0;

	printf("caught");
	for (int number = 1; number <= SIGRTMAX; number++) {
		if (sigaction(number, NULL, &action) == 0 && action.sa_handler != SIG_DFL &&
		    action.sa_handler != SIG_IGN) {
			printf(" %d", number);
			handlers++;
		}
	}
	fputs(handlers == 0 ? " -\n" : "\n", stdout);
}

/*
 * Reads the first byte of a page mapped behind the end of an empty file, a
 * bus fault at that page, with the alarm armed and no core file allowed.
 * Returns 1 where the read returned and 0 where a step ahead of it failed.
 */
static int fault(void)
{
	FILE *empty = tmpfile();
	struct rlimit core = {0, 0};
	volatile const unsigned char *mapped;
	unsigned char byte;

	if (empty == NULL || setrlimit(RLIMIT_CORE, &core) != 0) {
		return 0;
	}
	mapped = mmap(NULL, (size_t)sysconf(_SC_PAGESIZE), PROT_READ, MAP_SHARED, fileno(empty), 0);
	if (mapped == MAP_FAILED) {
		return 0;
	}
	fflush(stdout);
	alarm(5);
	byte = mapped[0];
	(void)byte;
	return 1;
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

int main(int argc, char **argv)
{
	const char *mode = argc > 1 ? argv[1] : "";
	struct sigaction action = {.sa_handler = own};
	uint32_t version;
	int count;

	if (strcmp(mode, "handled") == 0 && sigaction(SIGBUS, &action, NULL) != 0) {
		fprintf(stderr, "probe: the SIGBUS handler could not be set\n");
		return 1;
	}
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
	if (strcmp(mode, "signals") == 0 || strcmp(mode, "handled") == 0) {
		caught();
	}
	if (strcmp(mode, "fault") == 0 || strcmp(mode, "handled") == 0) {
		if (!fault()) {
			fprintf(stderr, "probe: the fault could not be set up\n");
			return 1;
		}
		printf("returned\n");
		return 0;
	}
	if (strcmp(mode, "signals") == 0) {
		return 0;
	}
	if (mode[0] != '\0') {
		fprintf(stderr, "probe: %s names nothing the probe does\n", mode);
		return 1;
	}
	count = mapped();
	if (count < 0) {
		fprintf(stderr, "probe: /proc/self/maps could not be read\n");
		return 1;
	}
	printf("version %" PRIu32 "\nmapped %d\n", version, count);
	return 0;
}
