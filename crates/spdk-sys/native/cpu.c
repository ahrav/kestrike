/* SPDX-License-Identifier: BSD-3-Clause */

#if defined(__aarch64__) && defined(__linux__)

#define _GNU_SOURCE
#include <errno.h>
#include <signal.h>
#include <stddef.h>
#include <sys/auxv.h>
#include <unistd.h>

#include <asm/hwcap.h>

#if defined(__ARM_FEATURE_CRC32) || defined(__ARM_FEATURE_ATOMICS) || defined(__ARM_FEATURE_SVE)
#define BASE_ARCHITECTURE 0
#else
#define BASE_ARCHITECTURE 1
#endif
_Static_assert(BASE_ARCHITECTURE, "native/cpu.c compiles for the base architecture: append "
				  "-mcpu=generic to the install's flags");

/* 126 is the shell's status for a command that is found and fails to execute. */
#define SPDK_SYS_CPU_REFUSED 126

/*
 * rte_build_config.h defines RTE_COMPILE_TIME_CPUFLAGS as a list of DPDK names from this enum.
 * A listed name outside the enum is a compile error. FEATURE_LRCPC2 is this file's own name.
 */
enum feature_id {
	RTE_CPUFLAG_NEON,
	RTE_CPUFLAG_AES,
	RTE_CPUFLAG_PMULL,
	RTE_CPUFLAG_SHA1,
	RTE_CPUFLAG_SHA2,
	RTE_CPUFLAG_CRC32,
	RTE_CPUFLAG_ATOMICS,
	RTE_CPUFLAG_SVE,
	FEATURE_LRCPC2,
};

static const struct {
	unsigned long bit;
	char name[8];
} FEATURES[] = {
	[RTE_CPUFLAG_NEON] = {HWCAP_ASIMD, "asimd"},
	[RTE_CPUFLAG_AES] = {HWCAP_AES, "aes"},
	[RTE_CPUFLAG_PMULL] = {HWCAP_PMULL, "pmull"},
	[RTE_CPUFLAG_SHA1] = {HWCAP_SHA1, "sha1"},
	[RTE_CPUFLAG_SHA2] = {HWCAP_SHA2, "sha2"},
	[RTE_CPUFLAG_CRC32] = {HWCAP_CRC32, "crc32"},
	[RTE_CPUFLAG_ATOMICS] = {HWCAP_ATOMICS, "atomics"},
	[RTE_CPUFLAG_SVE] = {HWCAP_SVE, "sve"},
	[FEATURE_LRCPC2] = {HWCAP_ILRCPC, "ilrcpc"},
};

#define CORE_IS(core) (__builtin_strcmp(RTE_MACHINE, core) == 0)
_Static_assert(CORE_IS("neoverse-v1") || CORE_IS("neoverse-v2"),
	       "RTE_MACHINE names a core with no rule here: REQUIRED adds FEAT_LSE and FEAT_LRCPC2 "
	       "for a core of Armv8.4-A or later");

static const enum feature_id REQUIRED[] = {RTE_COMPILE_TIME_CPUFLAGS, RTE_CPUFLAG_ATOMICS,
					   FEATURE_LRCPC2};

/* append() stores the bytes of `text` that fit below `capacity` and adds the full length of `text` to `*used`. */
static void append(char *line, size_t capacity, size_t *used, const char *text)
{
	for (; *text != '\0'; text++, (*used)++) {
		if (*used < capacity) {
			line[*used] = *text;
		}
	}
}

/*
 * spdk_sys_cpu_refusal() writes the refusal for a CPU whose AT_HWCAP word is `hwcap` into `line`,
 * up to `capacity` bytes, and returns the refusal's full length. A return above `capacity` marks a
 * cut line. When `hwcap` contains every feature bit indexed by REQUIRED, spdk_sys_cpu_refusal()
 * returns 0 and leaves `line` untouched.
 */
size_t spdk_sys_cpu_refusal(unsigned long hwcap, const char *program, char *line, size_t capacity)
{
	unsigned long lacking = 0;
	const char *separator = "";
	size_t used = 0;

	for (size_t at = 0; at < sizeof(REQUIRED) / sizeof(REQUIRED[0]); at++) {
		lacking |= FEATURES[REQUIRED[at]].bit & ~hwcap;
	}
	if (lacking == 0) {
		return 0;
	}
	append(line, capacity, &used, program);
	append(line, capacity, &used, ": refused: this host's CPU lacks ");
	for (size_t at = 0; at < sizeof(FEATURES) / sizeof(FEATURES[0]); at++) {
		if ((lacking & FEATURES[at].bit) != 0) {
			append(line, capacity, &used, separator);
			append(line, capacity, &used, FEATURES[at].name);
			separator = ", ";
		}
	}
	append(line, capacity, &used,
	       ", which the native install in this process is compiled for (" RTE_MACHINE
	       "); start a build made on a host of this host's CPU\n");
	return used;
}

/*
 * spdk_sys_cpu_gate() returns when `hwcap` is zero, which getauxval() returns on failure, or
 * contains every feature bit indexed by REQUIRED. If nonzero `hwcap` lacks a required bit, the gate
 * attempts one write of up to 512 refusal bytes to standard error and exits with
 * SPDK_SYS_CPU_REFUSED regardless of the result.
 */
void spdk_sys_cpu_gate(unsigned long hwcap, const char *program)
{
	char line[512];
	size_t length;
	ssize_t written;

	if (hwcap == 0) {
		return;
	}
	length = spdk_sys_cpu_refusal(hwcap, program, line, sizeof(line));
	if (length == 0) {
		return;
	}
	if (length > sizeof(line)) {
		length = sizeof(line);
	}
	/*
	 * With SIGPIPE and SIGXFSZ ignored, write fails with EPIPE on a pipe with no readers or EFBIG
	 * when the write starts at or beyond the file size limit.
	 */
	signal(SIGPIPE, SIG_IGN);
	signal(SIGXFSZ, SIG_IGN);
	written = write(STDERR_FILENO, line, length);
	(void)written;
	_exit(SPDK_SYS_CPU_REFUSED);
}

static void spdk_sys_cpu_entry(void)
{
	spdk_sys_cpu_gate(getauxval(AT_HWCAP), program_invocation_short_name);
}

/* Priority 100 runs before DPDK's first constructor priority, RTE_PRIORITY_LOG (101). */
__attribute__((section(".init_array.00100"), used))
static void (*entry_pointer)(void) = spdk_sys_cpu_entry;

#endif
