/* SPDX-License-Identifier: BSD-3-Clause */
/* During a hold, SPDK logging can proceed even when stderr stalls. */

#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

#include <spdk/log.h>

#include "shim.h"

#define HELD_BYTES 65536
#define LINE_BYTES 1280

static atomic_bool holding;
static pthread_mutex_t held_lock = PTHREAD_MUTEX_INITIALIZER;
static char held[HELD_BYTES];
static size_t held_len;
static uint64_t held_refused;

static const char *const level_names[] = {"ERROR", "WARNING", "NOTICE", "INFO", "DEBUG"};

/* snprintf reports the length it would have written; grown tracks the bytes stored. */
static size_t grown(size_t len, int wrote)
{
	if (wrote < 0) {
		return len;
	}
	return (size_t)wrote < LINE_BYTES - len ? len + (size_t)wrote : LINE_BYTES - 1;
}

static size_t prefixed(char *text, int level, const char *file, int line, const char *func)
{
	struct timespec now = {0};
	struct tm local;
	char date[24] = "unknown date";
	size_t len;

	clock_gettime(CLOCK_REALTIME, &now);
	if (localtime_r(&now.tv_sec, &local) != NULL) {
		strftime(date, sizeof(date), "%Y-%m-%d %H:%M:%S", &local);
	}
	len = grown(0, snprintf(text, LINE_BYTES, "[%s.%06ld] ", date, now.tv_nsec / 1000));
	if (file != NULL) {
		len = grown(len, snprintf(text + len, LINE_BYTES - len, "%s:%4d:%s: *%s*: ", file,
					  line, func, level_names[level]));
	}
	return len;
}

static void logged(int level, const char *file, const int line, const char *func,
		   const char *format, va_list args)
{
	char text[LINE_BYTES];
	size_t len;

	if (level < SPDK_LOG_ERROR || level > SPDK_LOG_DEBUG || level > spdk_log_get_print_level()) {
		return;
	}
	len = prefixed(text, level, file, line, func);
	if (!atomic_load(&holding)) {
		flockfile(stderr);
		fputs(text, stderr);
		vfprintf(stderr, format, args);
		funlockfile(stderr);
		return;
	}
	len = grown(len, vsnprintf(text + len, LINE_BYTES - len, format, args));
	if (len == LINE_BYTES - 1 && text[len - 1] != '\n') {
		text[len - 1] = '\n';
	}
	pthread_mutex_lock(&held_lock);
	/* A refused line closes the buffer until a take empties it, so the held lines are the first to arrive. */
	if (held_refused == 0 && len <= HELD_BYTES - held_len) {
		memcpy(held + held_len, text, len);
		held_len += len;
	} else {
		held_refused++;
	}
	pthread_mutex_unlock(&held_lock);
}

void spdk_sys_log_hold(void)
{
	atomic_store(&holding, true);
	spdk_log_open(logged);
}

void spdk_sys_log_release(void) { atomic_store(&holding, false); }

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
