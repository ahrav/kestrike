/* SPDX-License-Identifier: BSD-3-Clause */
/*
 * DPDK compiles for the core its build names (RTE_MACHINE) and lists in
 * RTE_COMPILE_TIME_CPUFLAGS the CPU features that core's code relies on.
 * rte_eal_init() compares that list with the running CPU. The archives'
 * constructors run before main(), whether or not the executable calls
 * rte_eal_init(), so on a CPU that lacks a listed feature a constructor
 * can reach an instruction of that feature first, and the process then
 * ends with SIGILL ahead of its first line.
 *
 * This file makes the comparison from .preinit_array, which the C library
 * runs ahead of every constructor of the executable. It reads the kernel's
 * AT_HWCAP word with code compiled for the base architecture, so each of
 * its instructions runs on every AArch64 CPU. Where the CPU lacks a listed
 * feature it writes one line on standard error and ends the process with
 * SPDK_SYS_CPU_GATE_STATUS; the status carries the refusal where the write
 * fails. The comparison covers the listed features alone.
 */

#if defined(__aarch64__) && defined(__linux__)

#include <stddef.h>
#include <sys/auxv.h>
#include <unistd.h>

#include <asm/hwcap.h>

/* The shell's status for a command that is found and cannot execute. */
#define SPDK_SYS_CPU_GATE_STATUS 126

/* The install's flags name a later core; `arch=armv8-a` holds one function to the base architecture. */
#define BASE __attribute__((target("arch=armv8-a")))

/*
 * The names DPDK's Arm build configuration can put into
 * RTE_COMPILE_TIME_CPUFLAGS, which the install's rte_build_config.h defines
 * as a list of them. A list that holds another name fails this file's
 * compile at that name.
 */
enum listed {
	RTE_CPUFLAG_NEON,
	RTE_CPUFLAG_AES,
	RTE_CPUFLAG_PMULL,
	RTE_CPUFLAG_SHA1,
	RTE_CPUFLAG_SHA2,
	RTE_CPUFLAG_CRC32,
	RTE_CPUFLAG_ATOMICS,
	RTE_CPUFLAG_SVE,
};

/* Each bit is in AT_HWCAP, and each name is the kernel's in /proc/cpuinfo. */
struct feature {
	unsigned long bit;
	const char *name;
};

static const struct feature FEATURES[] = {
	[RTE_CPUFLAG_NEON] = {HWCAP_ASIMD, "asimd"},
	[RTE_CPUFLAG_AES] = {HWCAP_AES, "aes"},
	[RTE_CPUFLAG_PMULL] = {HWCAP_PMULL, "pmull"},
	[RTE_CPUFLAG_SHA1] = {HWCAP_SHA1, "sha1"},
	[RTE_CPUFLAG_SHA2] = {HWCAP_SHA2, "sha2"},
	[RTE_CPUFLAG_CRC32] = {HWCAP_CRC32, "crc32"},
	[RTE_CPUFLAG_ATOMICS] = {HWCAP_ATOMICS, "atomics"},
	[RTE_CPUFLAG_SVE] = {HWCAP_SVE, "sve"},
};

static const enum listed LISTED[] = {RTE_COMPILE_TIME_CPUFLAGS};

/* Stores the bytes of `text` that fit below `capacity` and advances `*used` by the whole length of `text`. */
BASE static void append(char *line, size_t capacity, size_t *used, const char *text)
{
	for (; *text != '\0'; text++, (*used)++) {
		if (*used < capacity) {
			line[*used] = *text;
		}
	}
}

/*
 * Writes the refusal of `program` on a CPU whose AT_HWCAP word is `hwcap`
 * into `line`, at most `capacity` bytes, and returns the length of the
 * whole refusal; a return above `capacity` marks a cut line. Returns 0 and
 * leaves `line` as it stands where `hwcap` holds every listed feature.
 */
BASE size_t spdk_sys_cpu_gate_line(unsigned long hwcap, const char *program, char *line,
				   size_t capacity)
{
	size_t used = 0;
	size_t missing = 0;

	for (size_t at = 0; at < sizeof(LISTED) / sizeof(LISTED[0]); at++) {
		const struct feature *feature = &FEATURES[LISTED[at]];

		if ((hwcap & feature->bit) != 0) {
			continue;
		}
		if (missing == 0) {
			append(line, capacity, &used, program);
			append(line, capacity, &used, ": refused: this host's CPU lacks ");
		} else {
			append(line, capacity, &used, ", ");
		}
		append(line, capacity, &used, feature->name);
		missing++;
	}
	if (missing == 0) {
		return 0;
	}
	append(line, capacity, &used,
	       ", which the native install this executable links is compiled for (" RTE_MACHINE
	       "); start a build made on a host of this host's CPU\n");
	return used;
}

/* Returns the bytes behind the last '/' of `path`. */
BASE static const char *short_name(const char *path)
{
	const char *name = path;

	for (; *path != '\0'; path++) {
		if (*path == '/') {
			name = path + 1;
		}
	}
	return name;
}

/*
 * The C library passes the process's arguments to each .preinit_array entry,
 * and runs the entries ahead of its own initialization of
 * program_invocation_short_name, so the line takes the program's name from
 * argv[0].
 */
BASE static void gate(int argc, char **argv, char **envp)
{
	char line[512];
	size_t length;
	ssize_t written;

	(void)envp;
	length = spdk_sys_cpu_gate_line(getauxval(AT_HWCAP),
					argc > 0 && argv[0] != NULL ? short_name(argv[0]) : "kestrike",
					line, sizeof(line));
	if (length == 0) {
		return;
	}
	if (length > sizeof(line)) {
		length = sizeof(line);
	}
	/* The status carries the refusal whatever the write returns. */
	written = write(STDERR_FILENO, line, length);
	(void)written;
	_exit(SPDK_SYS_CPU_GATE_STATUS);
}

__attribute__((section(".preinit_array"), used)) static void (*gate_entry)(int, char **, char **) = gate;

#endif
