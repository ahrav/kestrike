/* SPDX-License-Identifier: BSD-3-Clause */
/* During a hold, SPDK logging can proceed even when stderr stalls. */

#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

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

static void logged(int level, const char *file, const int line, const char *func,
		   const char *format, va_list args)
{
	char text[LINE_BYTES];
	bool cut = false;
	size_t len;

	if (level < SPDK_LOG_ERROR || level > SPDK_LOG_DEBUG || level > spdk_log_get_print_level()) {
		return;
	}
	len = prefixed(text, &cut, level, file, line, func);
	pthread_mutex_lock(&held_lock);
	if (!holding) {
		pthread_mutex_unlock(&held_lock);
		flockfile(stderr);
		fputs(text, stderr);
		vfprintf(stderr, format, args);
		funlockfile(stderr);
		return;
	}
	len = grown(len, vsnprintf(text + len, LINE_BYTES - len, format, args), &cut);
	if (cut) {
		text[len - 1] = '\n';
	}
	/* A refused line closes the buffer until a take empties it, so the held lines are the first to arrive. */
	if (held_refused == 0 && len <= HELD_BYTES - held_len) {
		memcpy(held + held_len, text, len);
		held_len += len;
	} else {
		held_refused++;
	}
	pthread_mutex_unlock(&held_lock);
}

static void install(void) { spdk_log_open(logged); }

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
