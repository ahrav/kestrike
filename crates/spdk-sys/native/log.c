/* SPDX-License-Identifier: BSD-3-Clause */
/*
 * SPDK's log callback and DPDK's log stream share one hold. During a hold, both libraries' lines go to
 * a buffer in memory, so logging proceeds while standard error stalls.
 *
 * Outside a hold, SPDK's callback writes its line to the stream a caller gave DPDK's log, and to
 * standard error where DPDK logs to the shim's own stream or to none. DPDK calls wrote_dpdk with its
 * stream's lock held, so wrote_dpdk queues the line and returns, and the shim's writer thread writes
 * the queue to standard error. If a hold begins while the writer thread stalls, the hold buffers DPDK
 * lines that arrive during the hold.
 *
 * The queue holds at most QUEUE_LINES lines and QUEUE_BYTES bytes, beside the batch that the writer
 * thread has taken. The writer thread writes each line separately, so QUEUE_LINES limits the lines that
 * one batch writes. Until the writer thread takes the batch, enqueued drops and counts each line it
 * receives, starting with the first that exceeds either limit. The writer thread prints the count
 * after the batch's lines.
 *
 * Queued lines keep their order among themselves. Other output can reach standard error ahead of an
 * earlier queued line: SPDK's lines, and the held lines that a caller writes after a hold. A queued
 * line goes to the file that descriptor 2 names when the writer thread writes it, so a caller must see
 * its earlier lines arrive before it repoints descriptor 2. A failed write loses the rest of its line, and the
 * writer thread goes on with the next line.
 *
 * The destructor drained runs on exit and on a return from main, after the atexit handlers. It flushes
 * DPDK's stream, then waits until the queue is written or DRAIN_SECONDS pass. If no writer thread runs
 * and drained cannot start one, drained returns without waiting and the queued lines stay unwritten.
 * Lines logged after drained can stay unwritten, as can queued lines after _exit, abort or a fatal
 * signal.
 */

#define _GNU_SOURCE
#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <pthread.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#include <rte_log.h>
#include <spdk/log.h>

#include "shim.h"

#define HELD_BYTES 65536
#define LINE_BYTES 1280
#define QUEUE_BYTES 262144
#define QUEUE_LINES 4096
#define DRAIN_SECONDS 1

static pthread_once_t installed = PTHREAD_ONCE_INIT;
static pthread_mutex_t held_lock = PTHREAD_MUTEX_INITIALIZER;
static bool holding;
static char held[HELD_BYTES];
static size_t held_len;
static uint64_t held_refused;
/* DPDK's line-buffered stream can split a line across wrote_dpdk calls when dpdk_text fills. */
static FILE *dpdk_stream;
static char dpdk_text[8192];

struct queue {
	char text[QUEUE_BYTES];
	size_t len;
	unsigned lines;
	uint64_t dropped;
};

/* held_lock protects filling, its queue and running. The writer thread reads its batch after releasing held_lock. */
static struct queue queues[2];
static struct queue *filling = &queues[0];
static bool running;
static pthread_cond_t queued = PTHREAD_COND_INITIALIZER;
static pthread_cond_t written = PTHREAD_COND_INITIALIZER;
/* SPDK's callback and the writer thread hold print_lock across the parts of one line. */
static pthread_mutex_t print_lock = PTHREAD_MUTEX_INITIALIZER;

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

/*
 * The caller must hold print_lock. Writing to STDERR_FILENO keeps printed independent of the stderr
 * stream lock. printed returns true after writing all len bytes. It retries EINTR and returns false
 * if write returns zero or fails with another error.
 */
static bool printed(const char *text, size_t len)
{
	while (len > 0) {
		ssize_t wrote = write(STDERR_FILENO, text, len < PIPE_BUF ? len : PIPE_BUF);

		if (wrote > 0) {
			text += wrote;
			len -= (size_t)wrote;
		} else if (wrote == 0 || errno != EINTR) {
			return false;
		}
	}
	return true;
}

/* The caller must hold the lock of out, a stream that a caller gave DPDK's log. */
static void streamed(FILE *out, const char *text, size_t len)
{
	while (len > 0) {
		size_t part = len < PIPE_BUF ? len : PIPE_BUF;

		if (fwrite(text, 1, part, out) != part) {
			return;
		}
		text += part;
		len -= part;
	}
}

/* rendered clears errno before vasprintf so only a fresh ENOMEM triggers a second formatting pass. logged restores errno. */
static size_t rendered(char *text, size_t prefix, bool *cut, char **whole, size_t *size,
		       const char *format, va_list args)
{
	va_list again;
	size_t kept = prefix;
	int wrote;

	va_copy(again, args);
	errno = 0;
	wrote = vasprintf(whole, format, args);
	if (wrote >= 0) {
		kept = grown(prefix, wrote, cut);
		memcpy(text + prefix, *whole, kept - prefix);
		*size = (size_t)wrote;
		if (!*cut) {
			free(*whole);
			*whole = NULL;
		}
	} else {
		*whole = NULL;
		if (errno == ENOMEM) {
			kept = grown(prefix, vsnprintf(text + prefix, LINE_BYTES - prefix, format, again),
				     cut);
		}
	}
	va_end(again);
	return kept;
}

static void emitted(int level, const char *file, const int line, const char *func,
		    const char *format, va_list args)
{
	char text[LINE_BYTES];
	char *whole = NULL;
	size_t prefix, kept, size = 0;
	bool cut = false;
	bool hold;
	FILE *own;

	if (level < SPDK_LOG_ERROR || level > SPDK_LOG_DEBUG || level > spdk_log_get_print_level()) {
		return;
	}
	if (closed(&hold)) {
		return;
	}
	prefix = prefixed(text, &cut, level, file, line, func);
	if (hold) {
		kept = grown(prefix, vsnprintf(text + prefix, LINE_BYTES - prefix, format, args), &cut);
	} else {
		kept = rendered(text, prefix, &cut, &whole, &size, format, args);
	}
	pthread_mutex_lock(&held_lock);
	hold = holding;
	own = dpdk_stream;
	if (hold) {
		if (cut) {
			text[kept - 1] = '\n';
		}
		appended(text, kept);
	}
	pthread_mutex_unlock(&held_lock);
	if (!hold) {
		/*
		 * An unheld line goes to the stream a caller gave DPDK's log, under that
		 * stream's lock. Where DPDK logs to the shim's own stream or to none, it
		 * goes to standard error.
		 */
		FILE *out = rte_log_get_stream();

		if (cut && whole == NULL) {
			text[kept - 1] = '\n';
		}
		if (out == own || out == stderr) {
			pthread_mutex_lock(&print_lock);
			/* emitted writes the remainder only after printed finishes the part containing the line's stamp. */
			if (printed(text, kept) && whole != NULL) {
				printed(whole + (kept - prefix), size - (kept - prefix));
			}
			pthread_mutex_unlock(&print_lock);
		} else {
			flockfile(out);
			streamed(out, text, kept);
			if (whole != NULL) {
				streamed(out, whole + (kept - prefix), size - (kept - prefix));
			}
			fflush(out);
			funlockfile(out);
		}
	}
	free(whole);
}

/* logged is SPDK's log callback. It preserves the SPDK caller's errno across emitted's clock read, formatting, and writes. */
static void logged(int level, const char *file, const int line, const char *func,
		   const char *format, va_list args)
{
	int entered = errno;

	emitted(level, file, line, func, format, args);
	errno = entered;
}

static size_t line_len(const char *text, size_t len)
{
	const char *end = memchr(text, '\n', len);

	return end != NULL ? (size_t)(end - text) + 1 : len;
}

/* The caller must hold held_lock and call enqueued outside a hold. */
static void enqueued(const char *text, size_t len)
{
	if (filling->dropped != 0 || filling->lines == QUEUE_LINES ||
	    len > QUEUE_BYTES - filling->len) {
		filling->dropped++;
		return;
	}
	memcpy(filling->text + filling->len, text, len);
	filling->len += len;
	filling->lines++;
}

static void sent(const char *text, size_t len)
{
	pthread_mutex_lock(&print_lock);
	printed(text, len);
	pthread_mutex_unlock(&print_lock);
}

static bool forwarded(const struct queue *batch, bool ended)
{
	size_t at = 0;

	while (at < batch->len) {
		size_t len = line_len(batch->text + at, batch->len - at);

		sent(batch->text + at, len);
		at += len;
		ended = batch->text[at - 1] == '\n';
	}
	if (batch->dropped != 0) {
		char count[96];
		int len = snprintf(count, sizeof(count),
				   "%sspdk-sys: the queue of DPDK's log lines dropped %" PRIu64 " lines\n",
				   ended ? "" : "\n", batch->dropped);

		sent(count, (size_t)len);
		ended = true;
	}
	return ended;
}

static bool pending(const struct queue *queue)
{
	return queue->len != 0 || queue->dropped != 0;
}

static void *writer(void *unused)
{
	bool ended = true;

	(void)unused;
	pthread_mutex_lock(&held_lock);
	for (;;) {
		struct queue *batch = filling;

		if (!pending(batch)) {
			pthread_cond_broadcast(&written);
			pthread_cond_wait(&queued, &held_lock);
			continue;
		}
		filling = batch == &queues[0] ? &queues[1] : &queues[0];
		pthread_mutex_unlock(&held_lock);
		ended = forwarded(batch, ended);
		pthread_mutex_lock(&held_lock);
		batch->len = 0;
		batch->lines = 0;
		batch->dropped = 0;
	}
	return NULL;
}

/*
 * The caller must hold held_lock. If pthread_create fails, the next queued line or drained tries again.
 * The writer thread blocks signals because a handler that logs through SPDK could wait for the
 * print_lock that the interrupted thread holds.
 */
static void started(void)
{
	pthread_t thread;
	sigset_t all, entered;

	if (running) {
		return;
	}
	sigfillset(&all);
	pthread_sigmask(SIG_SETMASK, &all, &entered);
	running = pthread_create(&thread, NULL, writer, NULL) == 0;
	pthread_sigmask(SIG_SETMASK, &entered, NULL);
}

/* DPDK's log-stream write callback preserves the caller's errno. */
static ssize_t wrote_dpdk(void *cookie, const char *text, size_t size)
{
	size_t at = 0;
	int entered = errno;

	(void)cookie;
	pthread_mutex_lock(&held_lock);
	if (!holding) {
		started();
		pthread_cond_signal(&queued);
	}
	while (at < size) {
		size_t len = line_len(text + at, size - at);

		if (holding) {
			appended(text + at, len);
		} else {
			enqueued(text + at, len);
		}
		at += len;
	}
	pthread_mutex_unlock(&held_lock);
	errno = entered;
	return (ssize_t)size;
}

__attribute__((destructor(101))) static void drained(void)
{
	FILE *stream = spdk_sys_log_stream();
	struct timespec limit;

	if (stream == NULL) {
		return;
	}
	fflush(stream);
	clock_gettime(CLOCK_MONOTONIC, &limit);
	limit.tv_sec += DRAIN_SECONDS;
	pthread_mutex_lock(&held_lock);
	if (pending(filling)) {
		started();
	}
	while (running && (pending(&queues[0]) || pending(&queues[1])) &&
	       pthread_cond_clockwait(&written, &held_lock, CLOCK_MONOTONIC, &limit) == 0) {
	}
	pthread_mutex_unlock(&held_lock);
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
		started();
		dpdk_stream = stream;
		pthread_mutex_unlock(&held_lock);
		rte_openlog_stream(stream);
	}
}

/* The stream stays open until the process ends, so callers must leave it open. It is NULL before the first hold. */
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
