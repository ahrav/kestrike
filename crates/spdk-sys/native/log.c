/* SPDX-License-Identifier: BSD-3-Clause */
/* During a hold, SPDK logging can proceed even when stderr stalls. */

#define _GNU_SOURCE
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <time.h>

#include <rte_log.h>
#include <spdk/log.h>

#include "shim.h"

#define HELD_BYTES 65536
#define LINE_BYTES 1280

static pthread_once_t installed = PTHREAD_ONCE_INIT;
static pthread_mutex_t held_lock = PTHREAD_MUTEX_INITIALIZER;
static bool holding;
static char held[HELD_BYTES];
static size_t held_len;
static uint64_t held_refused;
/* DPDK's line-buffered stream can split a line across wrote_dpdk calls when dpdk_text fills. */
static FILE *dpdk_stream;
static char dpdk_text[8192];

_Static_assert(SPDK_LOG_ERROR == 0 && SPDK_LOG_WARN == 1 && SPDK_LOG_NOTICE == 2 &&
		       SPDK_LOG_INFO == 3 && SPDK_LOG_DEBUG == 4,
	       "level_names lists SPDK's levels in their order");
static const char *const level_names[] = {"ERROR", "WARNING", "NOTICE", "INFO", "DEBUG"};

/* snprintf reports the length it would have written; grown tracks the bytes stored. */
static size_t grown(size_t len, int wrote, bool *cut)
{
	if (wrote < 0) {
		return len;
	}
	if ((size_t)wrote < LINE_BYTES - len) {
		return len + (size_t)wrote;
	}
	*cut = true;
	return LINE_BYTES - 1;
}

static size_t prefixed(char *text, bool *cut, int level, const char *file, int line,
		       const char *func)
{
	struct timespec now = {0};
	struct tm local;
	char date[24] = "unknown date";
	size_t len;

	clock_gettime(CLOCK_REALTIME, &now);
	if (localtime_r(&now.tv_sec, &local) != NULL) {
		strftime(date, sizeof(date), "%Y-%m-%d %H:%M:%S", &local);
	}
	len = grown(0, snprintf(text, LINE_BYTES, "[%s.%06ld] ", date, now.tv_nsec / 1000), cut);
	if (file != NULL) {
		len = grown(len, snprintf(text + len, LINE_BYTES - len, "%s:%4d:%s: *%s*: ", file,
					  line, func, level_names[level]), cut);
	}
	return len;
}

/*
 * The caller must hold held_lock and call appended during a hold. appended
 * counts a line as refused where the buffer is closed or lacks room for it.
 * An accepted line keeps at most LINE_BYTES - 1 bytes, and a newline replaces
 * the last kept byte of a longer line.
 */
static void appended(const char *text, size_t len)
{
	bool cut = len > LINE_BYTES - 1;
	size_t kept = cut ? LINE_BYTES - 1 : len;

	if (held_refused != 0 || kept > HELD_BYTES - held_len) {
		held_refused++;
		return;
	}
	memcpy(held + held_len, text, kept);
	held_len += kept;
	if (cut) {
		held[held_len - 1] = '\n';
	}
}

/* closed snapshots holding in *hold. During a hold, a nonzero held_refused means the buffer is closed: closed counts the caller's line as refused and returns true. */
static bool closed(bool *hold)
{
	bool refused;

	pthread_mutex_lock(&held_lock);
	*hold = holding;
	refused = holding && held_refused != 0;
	if (refused) {
		held_refused++;
	}
	pthread_mutex_unlock(&held_lock);
	return refused;
}

static void logged(int level, const char *file, const int line, const char *func,
		   const char *format, va_list args)
{
	char text[LINE_BYTES];
	va_list again;
	char *whole = NULL;
	int size = -1;
	bool cut = false;
	bool hold;
	size_t prefix, len;

	if (level < SPDK_LOG_ERROR || level > SPDK_LOG_DEBUG || level > spdk_log_get_print_level()) {
		return;
	}
	if (closed(&hold)) {
		return;
	}
	prefix = prefixed(text, &cut, level, file, line, func);
	len = prefix;
	if (!hold) {
		/* For an unheld line, logged runs conversions outside the held_lock and stderr critical sections. It retries with vsnprintf only if vasprintf fails. */
		va_copy(again, args);
		size = vasprintf(&whole, format, args);
		if (size < 0) {
			whole = NULL;
			len = grown(prefix, vsnprintf(text + prefix, LINE_BYTES - prefix, format, again), &cut);
		} else if (!cut && (size_t)size < LINE_BYTES - prefix) {
			/* If the line fits in text and remains unheld, logged writes the prefix and message to stderr in one fwrite call. */
			memcpy(text + prefix, whole, (size_t)size);
			len = prefix + (size_t)size;
			free(whole);
			whole = NULL;
		}
		va_end(again);
	} else {
		len = grown(prefix, vsnprintf(text + prefix, LINE_BYTES - prefix, format, args), &cut);
	}
	pthread_mutex_lock(&held_lock);
	hold = holding;
	if (hold) {
		if (whole != NULL) {
			size_t room = LINE_BYTES - 1 - prefix;

			memcpy(text + prefix, whole, (size_t)size < room ? (size_t)size : room);
			len = grown(prefix, size, &cut);
		}
		if (cut) {
			text[len - 1] = '\n';
		}
		appended(text, len);
	}
	pthread_mutex_unlock(&held_lock);
	if (!hold) {
		flockfile(stderr);
		if (whole != NULL) {
			fwrite(text, 1, prefix, stderr);
			fwrite(whole, 1, (size_t)size, stderr);
		} else {
			if (cut) {
				text[len - 1] = '\n';
			}
			fwrite(text, 1, len, stderr);
		}
		funlockfile(stderr);
	}
	free(whole);
}

static ssize_t wrote_dpdk(void *cookie, const char *text, size_t size)
{
	size_t at = 0;
	bool hold;

	(void)cookie;
	pthread_mutex_lock(&held_lock);
	hold = holding;
	while (hold && at < size) {
		const char *end = memchr(text + at, '\n', size - at);
		size_t len = end != NULL ? (size_t)(end - (text + at)) + 1 : size - at;

		appended(text + at, len);
		at += len;
	}
	pthread_mutex_unlock(&held_lock);
	if (!hold) {
		fwrite(text, 1, size, stderr);
	}
	return (ssize_t)size;
}

static void install(void)
{
	cookie_io_functions_t writes = {.write = wrote_dpdk};
	FILE *stream;

	spdk_log_open(logged);
	stream = fopencookie(NULL, "w", writes);
	if (stream != NULL) {
		setvbuf(stream, dpdk_text, _IOLBF, sizeof(dpdk_text));
		pthread_mutex_lock(&held_lock);
		dpdk_stream = stream;
		pthread_mutex_unlock(&held_lock);
		rte_openlog_stream(stream);
	}
}

FILE *spdk_sys_log_stream(void)
{
	FILE *stream;

	pthread_mutex_lock(&held_lock);
	stream = dpdk_stream;
	pthread_mutex_unlock(&held_lock);
	return stream;
}

void spdk_sys_log_hold(void)
{
	pthread_mutex_lock(&held_lock);
	holding = true;
	pthread_mutex_unlock(&held_lock);
	pthread_once(&installed, install);
}

void spdk_sys_log_release(void)
{
	pthread_mutex_lock(&held_lock);
	holding = false;
	pthread_mutex_unlock(&held_lock);
}

size_t spdk_sys_log_take(char *out, size_t capacity, uint64_t *refused)
{
	size_t taken;

	pthread_mutex_lock(&held_lock);
	taken = held_len < capacity ? held_len : capacity;
	memcpy(out, held, taken);
	held_len -= taken;
	memmove(held, held + taken, held_len);
	*refused = 0;
	if (held_len == 0) {
		*refused = held_refused;
		held_refused = 0;
	}
	pthread_mutex_unlock(&held_lock);
	return taken;
}
