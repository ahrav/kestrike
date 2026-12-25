/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A stand-in for the library, for the ready line's case alone: the twelve
 * calls the service makes, with no runtime behind them, and `poll`, which
 * the service calls for room on standard output ahead of a line's write. The
 * case builds it under the library's file name, links the service against it
 * and reads what a `serve` does behind a `READY` line that went out inside
 * its bound and behind one that went out past it.
 *
 * The start, the handle and the stop answer as a runtime does that came up
 * and stopped with nothing held. The nine calls of a request refuse: the case
 * sends no request line.
 *
 * `poll` returns the C library's answer. Under the script `late`, the word
 * of KESTRIKE_SCRIPT_READY, it holds the service's first line back first:
 * behind the first answer that standard output has room it fills the pipe
 * there as a second writer does, through an open of its own that does not
 * block, with line feeds up to the pipe's capacity, and only then returns.
 * The write of the line then waits for the pipe's reader, which the case
 * holds back past the line's bound. Where the pipe could not be filled the
 * stand-in ends the process with SCRIPTED_UNFILLED, so the case reads no
 * line as late that nothing held.
 */

#define _GNU_SOURCE
#include <kestrike.h>

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define SCRIPTED_UNFILLED 79

int32_t kestrike_start(const kestrike_config *config,
		       kestrike_start_result *result)
{
	(void)config;
	result->runtime.slot = 0;
	result->runtime.generation = 1;
	return KESTRIKE_OK;
}

int32_t kestrike_handle(kestrike_runtime_token runtime,
			kestrike_handle_token *handle)
{
	handle->slot = runtime.slot;
	handle->generation = runtime.generation;
	return KESTRIKE_OK;
}

int32_t kestrike_stop(kestrike_runtime_token runtime,
		      kestrike_stop_report *report)
{
	(void)runtime;
	memset(report, 0, sizeof *report);
	report->held_present = KESTRIKE_ABSENT;
	report->outcome_present = KESTRIKE_PRESENT;
	report->outcome = KESTRIKE_OUTCOME_STOPPED;
	return KESTRIKE_OK;
}

int32_t kestrike_now_us(kestrike_handle_token handle, uint64_t *now_us)
{
	(void)handle;
	(void)now_us;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_get(kestrike_handle_token handle, const uint8_t *key,
		     uint64_t intended_us, uint64_t deadline_us,
		     kestrike_submit_result *result)
{
	(void)handle;
	(void)key;
	(void)intended_us;
	(void)deadline_us;
	(void)result;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_lend(kestrike_handle_token handle,
		      kestrike_lend_result *result)
{
	(void)handle;
	(void)result;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_lent_write(kestrike_handle_token handle,
			    kestrike_loan_token loan, const uint8_t *bytes,
			    uint32_t len, uint64_t *written)
{
	(void)handle;
	(void)loan;
	(void)bytes;
	(void)len;
	(void)written;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_lent_put(kestrike_handle_token handle,
			  kestrike_loan_token loan, const kestrike_put *put,
			  kestrike_submit_result *result)
{
	(void)handle;
	(void)loan;
	(void)put;
	(void)result;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_lent_release(kestrike_handle_token handle,
			      kestrike_loan_token loan)
{
	(void)handle;
	(void)loan;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_wait(kestrike_handle_token handle, kestrike_ticket ticket,
		      kestrike_taken *taken)
{
	(void)handle;
	(void)ticket;
	(void)taken;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_cancel(kestrike_handle_token handle, kestrike_ticket ticket,
			uint32_t *ended)
{
	(void)handle;
	(void)ticket;
	(void)ended;
	return KESTRIKE_REFUSED;
}

int32_t kestrike_completion_release(kestrike_handle_token handle,
				    kestrike_ticket ticket)
{
	(void)handle;
	(void)ticket;
	return KESTRIKE_REFUSED;
}

/*
 * Fills the pipe at standard output through an open of this function's own,
 * which does not block and so leaves the service's stream as it stood: line
 * feeds up to the pipe's capacity. A full pipe turns back one byte more; one
 * that takes it has room for a line, and so has a stream that cannot be
 * opened so or is no pipe, and each ends the process.
 */
static void filled(void)
{
	char feeds[4096];
	int second = open("/proc/self/fd/1", O_WRONLY | O_NONBLOCK | O_CLOEXEC);
	long room = second < 0 ? -1 : (long)fcntl(second, F_GETPIPE_SZ);
	ssize_t took = 1;

	memset(feeds, '\n', sizeof feeds);
	while (room > 0 && took > 0) {
		took = write(second, feeds,
			     (size_t)room < sizeof feeds ? (size_t)room : sizeof feeds);
		room -= took > 0 ? took : 0;
	}
	if (room < 0 || write(second, feeds, 1) >= 0 || errno != EAGAIN)
		_exit(SCRIPTED_UNFILLED);
	close(second);
}

/*
 * The C library's `poll`, through its `ppoll`. Under the script `late`, the
 * first answer that standard output, asked alone, has room is followed by
 * the fill, so the line the service writes behind that answer finds none.
 */
int poll(struct pollfd *fds, nfds_t nfds, int timeout)
{
	static int held;
	struct timespec wait = { timeout / 1000, timeout % 1000 * 1000000L };
	const char *script = getenv("KESTRIKE_SCRIPT_READY");
	int ready = ppoll(fds, nfds, timeout < 0 ? NULL : &wait, NULL);

	if (ready > 0 && !held && nfds == 1 && fds[0].fd == STDOUT_FILENO &&
	    (fds[0].revents & POLLOUT) != 0 && script != NULL &&
	    strcmp(script, "late") == 0) {
		held = 1;
		filled();
	}
	return ready;
}
