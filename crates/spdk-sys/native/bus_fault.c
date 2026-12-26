/* SPDX-License-Identifier: BSD-3-Clause */
/*
 * The bus-fault cases' fixture: a program that links the environment
 * library's SIGBUS object, takes a bus fault of its own and writes what ran.
 * Its one argument names what it does ahead of its first fault:
 *
 *   bare       registers no error handler
 *   claiming   registers a handler that repairs each fault and claims it
 *   declining  registers a handler that claims no fault
 *   displaced  sets a SIGBUS handler of its own, then registers the
 *              declining handler
 *   once       registers a handler that repairs and claims its first fault
 *              and declines every later one
 *
 * A fault is a read of a page mapped behind the end of an empty file. A
 * repair maps an anonymous page over the faulting one, so the read that is
 * tried again returns 0. The registered handler writes `claimed` or
 * `declined`, the program's own SIGBUS handler writes `own` and exits 0,
 * and each read that returns writes `read <byte>`. `bare`, `declining` and
 * `displaced` take one fault; `claiming` and `once` take two. A mode that
 * returns from its last read exits 0, a setup step that fails exits 2, and
 * an argument of another form exits 2.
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

static size_t page;
static volatile sig_atomic_t faults;

/* Writes `line` whole or exits 2. Each call it makes is async-signal-safe. */
static void said(const char *line)
{
	size_t length = strlen(line);

	if (write(STDOUT_FILENO, line, length) != (ssize_t)length) {
		_exit(2);
	}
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
	void (*handler)(const void *, void *) = NULL;
	struct sigaction action = {.sa_handler = own};
	struct rlimit core = {0, 0};
	int twice = 0;

	if (strcmp(mode, "claiming") == 0) {
		handler = claiming;
		twice = 1;
	} else if (strcmp(mode, "once") == 0) {
		handler = once;
		twice = 1;
	} else if (strcmp(mode, "declining") == 0 || strcmp(mode, "displaced") == 0) {
		handler = declining;
	} else if (strcmp(mode, "bare") != 0) {
		return 2;
	}
	page = (size_t)sysconf(_SC_PAGESIZE);
	if (setrlimit(RLIMIT_CORE, &core) != 0) {
		return 2;
	}
	if (strcmp(mode, "displaced") == 0 && sigaction(SIGBUS, &action, NULL) != 0) {
		return 2;
	}
	if (handler != NULL && spdk_pci_register_error_handler(handler, NULL) != 0) {
		return 2;
	}
	alarm(5);
	fault();
	if (twice) {
		fault();
	}
	return 0;
}
