/* SPDX-License-Identifier: BSD-3-Clause */

#if defined(__aarch64__) && defined(__linux__)

#define _GNU_SOURCE
#include <errno.h>
#include <poll.h>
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
_Static_assert(BASE_ARCHITECTURE, "native/cpu.c compiles for the base architecture: the install's "
				  "flags with -mcpu=generic behind them select CRC32, LSE or SVE");

/* 126 is the shell's status for a command that is found and fails to execute. */
#define SPDK_SYS_CPU_REFUSED 126

/* The gate waits up to this many milliseconds for standard error to become writable. */
#define SPDK_SYS_CPU_PATIENCE_MS 2000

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
#define CORE_HAS_LRCPC2 (CORE_IS("neoverse-v1") || CORE_IS("neoverse-v2"))
_Static_assert(CORE_IS("neoverse-n1") || CORE_HAS_LRCPC2,
	       "RTE_MACHINE names a core with no rule here: CORE_ATOMICS holds the atomic features "
	       "the compiler emits for a core");

/*
 * CORE_ATOMICS is the AT_HWCAP mask of FEAT_LSE, and of FEAT_LRCPC2 for neoverse-v1 and
 * neoverse-v2.
 */
#define CORE_ATOMICS (HWCAP_ATOMICS | (CORE_HAS_LRCPC2 ? HWCAP_ILRCPC : 0UL))

static const enum feature_id LISTED[] = {RTE_COMPILE_TIME_CPUFLAGS};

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
 * cut line. When `hwcap` contains each bit of CORE_ATOMICS and each feature bit indexed by LISTED,
 * spdk_sys_cpu_refusal() returns 0 and leaves `line` untouched.
 */
size_t spdk_sys_cpu_refusal(unsigned long hwcap, const char *program, char *line, size_t capacity)
{
	unsigned long lacking = CORE_ATOMICS & ~hwcap;
	const char *separator = "";
	size_t used = 0;

	for (size_t at = 0; at < sizeof(LISTED) / sizeof(LISTED[0]); at++) {
		lacking |= FEATURES[LISTED[at]].bit & ~hwcap;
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
	       "); start it on a host whose CPU has them, or start a build made for this host's CPU\n");
	return used;
}

/*
 * spdk_sys_cpu_gate() returns when `hwcap` is zero, which getauxval() returns on failure, or
 * when spdk_sys_cpu_refusal() returns 0 for it. Otherwise the gate polls standard error for up to
 * SPDK_SYS_CPU_PATIENCE_MS, attempts one write of up to 512 refusal bytes if poll() reports an
 * event, and exits with SPDK_SYS_CPU_REFUSED regardless of the result.
 */
void spdk_sys_cpu_gate(unsigned long hwcap, const char *program)
{
	struct pollfd stream = {.fd = STDERR_FILENO, .events = POLLOUT};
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
	 * when the write starts at or beyond the file size limit. With SIGTTOU ignored, a write from
	 * a background process group to a terminal with TOSTOP set proceeds. poll() returns 0 after
	 * SPDK_SYS_CPU_PATIENCE_MS while a full pipe has an idle reader, and the gate then skips the
	 * write.
	 */
	signal(SIGPIPE, SIG_IGN);
	signal(SIGXFSZ, SIG_IGN);
	signal(SIGTTOU, SIG_IGN);
	if (poll(&stream, 1, SPDK_SYS_CPU_PATIENCE_MS) > 0) {
		written = write(STDERR_FILENO, line, length);
		(void)written;
	}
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
