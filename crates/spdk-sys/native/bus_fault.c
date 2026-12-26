/* SPDX-License-Identifier: BSD-3-Clause */
/*
 * The bus-fault cases' fixture: a program that links the environment
 * library's SIGBUS object, registers an error handler, takes a bus fault of
 * its own and writes what ran. Its one argument names what it registers:
 *
 *   declining  a handler that claims no fault
 *   displaced  the declining handler and a second one that does nothing,
 *              behind a SIGBUS handler of the program's own
 *   once       a handler that repairs and claims its first fault and
 *              declines every later one
 *
 * A fault is a read of a page mapped behind the end of an empty file. A
 * repair maps an anonymous page over the faulting one, so the read that is
 * tried again returns 0. The registered handler writes `claimed` or
 * `declined`, the program's own SIGBUS handler writes `own` and exits 0,
 * and each read that returns writes `read <byte>`. `declining` and
 * `displaced` take one fault and `once` takes two. A mode that returns
 * from its last read exits 0, a setup step that fails exits 2, and an
 * argument of another form exits 2. The declining handler exits 3 where it
 * is called a second time: the fault it declined came back to it.
 *
 * The environment library sets its SIGBUS action under DPDK's memory lock
 * for read. The fixture starts no environment and links no DPDK, so it
 * stands in for the two lock calls: the unlock writes `locked` where the
 * SIGBUS action changed between the lock and it, and `unlocked` where it
 * did not.
 *
 * The program arms an alarm of five seconds ahead of its first fault, so a
 * fault that repeats without end ends the program by SIGALRM. It sets its
 * limit on a core file to 0 first, so an end by SIGBUS writes none.
 */

#define _DEFAULT_SOURCE

#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <unistd.h>

/*
 * The environment library's two calls. Its header `spdk/env.h` declares the
 * first with these types; the header of the second is not installed.
 */
int spdk_pci_register_error_handler(void (*handler)(const void *failure_addr, void *ctx),
				    void *ctx);
void spdk_pci_claim_error(void);

/* DPDK's two lock calls, which the fixture defines. */
void rte_mcfg_mem_read_lock(void);
void rte_mcfg_mem_read_unlock(void);

static size_t page;
static volatile sig_atomic_t faults;
static volatile sig_atomic_t declined;
static struct sigaction locked;

/* Writes `line` whole or exits 2. Each call it makes is async-signal-safe. */
static void said(const char *line)
{
	size_t length = strlen(line);

	if (write(STDOUT_FILENO, line, length) != (ssize_t)length) {
		_exit(2);
	}
}

void rte_mcfg_mem_read_lock(void)
{
	if (sigaction(SIGBUS, NULL, &locked) != 0) {
		_exit(2);
	}
}

void rte_mcfg_mem_read_unlock(void)
{
	struct sigaction unlocked;

	if (sigaction(SIGBUS, NULL, &unlocked) != 0) {
		_exit(2);
	}
	said(unlocked.sa_handler != locked.sa_handler ? "locked\n" : "unlocked\n");
}

static void claiming(const void *failure_addr, void *ctx)
{
	void *start = (void *)((uintptr_t)failure_addr & ~((uintptr_t)page - 1));

	(void)ctx;
	if (mmap(start, page, PROT_READ, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) ==
	    MAP_FAILED) {
		_exit(2);
	}
	said("claimed\n");
	spdk_pci_claim_error();
}

static void declining(const void *failure_addr, void *ctx)
{
	(void)failure_addr;
	(void)ctx;
	if (declined++ != 0) {
		_exit(3);
	}
	said("declined\n");
}

static void once(const void *failure_addr, void *ctx)
{
	if (faults++ == 0) {
		claiming(failure_addr, ctx);
	} else {
		declining(failure_addr, ctx);
	}
}

static void silent(const void *failure_addr, void *ctx)
{
	(void)failure_addr;
	(void)ctx;
}

static void own(int number)
{
	(void)number;
	said("own\n");
	_exit(0);
}

/*
 * Reads the first byte of a page mapped behind the end of an empty file,
 * which is a bus fault at that page, and writes the byte the read returns.
 */
static void fault(void)
{
	FILE *empty = tmpfile();
	volatile const unsigned char *mapped;
	char line[16];

	if (empty == NULL) {
		_exit(2);
	}
	mapped = mmap(NULL, page, PROT_READ, MAP_SHARED, fileno(empty), 0);
	if (mapped == MAP_FAILED) {
		_exit(2);
	}
	snprintf(line, sizeof line, "read %d\n", mapped[0]);
	said(line);
}

int main(int argc, char **argv)
{
	const char *mode = argc == 2 ? argv[1] : "";
	int displaced = strcmp(mode, "displaced") == 0;
	int twice = strcmp(mode, "once") == 0;
	struct sigaction action = {.sa_handler = own};
	struct rlimit core = {0, 0};

	if (!displaced && !twice && strcmp(mode, "declining") != 0) {
		return 2;
	}
	page = (size_t)sysconf(_SC_PAGESIZE);
	if (setrlimit(RLIMIT_CORE, &core) != 0) {
		return 2;
	}
	if (displaced && sigaction(SIGBUS, &action, NULL) != 0) {
		return 2;
	}
	if (spdk_pci_register_error_handler(twice ? once : declining, NULL) != 0) {
		return 2;
	}
	if (displaced && spdk_pci_register_error_handler(silent, NULL) != 0) {
		return 2;
	}
	alarm(5);
	fault();
	if (twice) {
		fault();
	}
	return 0;
}
