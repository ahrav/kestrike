/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A stand-in for the library, for the cases that run a `serve` to its end:
 * the twelve calls the service makes, with no runtime behind them, and
 * `poll`, which the service calls for room on standard output ahead of a
 * line's write. A case builds it under the library's file name and links the
 * service against it. The ready line's case reads what a `serve` does behind
 * a `READY` line that went out inside its bound and behind one that went out
 * past it, and the signals' case reads which signals a `serve` that is up
 * ignores.
 *
 * The stand-in sets the actions of SIGPIPE, of SIGXFSZ and of SIGTTOU to the
 * default when it is loaded, ahead of the service's `main`, so a case reads
 * what the service set and nothing that the process was started with.
 *
 * The start, the handle and the stop answer as a runtime does that came up
 * and stopped with nothing held. The nine calls of a request refuse: the case
 * sends no request line. Under the script `contained`, the word of
 * KESTRIKE_SCRIPT_STOP, the stop answers as one that contained its runtime: a
 * release held at the header pool beside the contained outcome. The stand-in
 * tells a hold itself: its `pause`, the call a service stays in, writes one
 * word on the error stream and then stays.
 *
 * `poll` returns the C library's answer. Under a script, the word of
 * KESTRIKE_SCRIPT_READY, it first holds back its first answer that standard
 * output has room, which is the answer for the service's `READY` line:
 *
 * - `inside` holds the answer back INSIDE_MS and fills nothing, so the line
 *   goes out a tenth of a second behind its start: inside the service's
 *   bound, and past a bound read in a smaller unit.
 * - `late` holds the answer back half of the call's timeout, the service's
 *   bound, and then fills the pipe there as a second writer does, through an
 *   open of its own that does not block, with line feeds up to the pipe's
 *   capacity. The write of the line then waits for the pipe's reader, which
 *   the case holds back for the bound's other half and a little more. So the
 *   wait and the write pass the bound only together, and neither alone.
 *
 * Where the pipe could not be filled the stand-in ends the process with
 * SCRIPTED_UNFILLED, so the case reads no line as late that nothing held.
 */

#define _GNU_SOURCE
#include <kestrike.h>

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define SCRIPTED_UNFILLED 79
/* The status of a process whose word of the hold the error stream refused. */
#define SCRIPTED_UNTOLD 78
/* The word the stand-in writes on the error stream where the service stays. */
#define SCRIPTED_HELD "scripted: held"
/* How long the script `inside` holds its answer back, in milliseconds. */
#define INSIDE_MS 100

/*
 * The three actions at the default from the load of this library on. A
 * process begins with the actions it was started with, and an ignore among
 * them would answer a case's read for a service that set none.
 */
__attribute__((constructor)) static void defaulted(void)
{
	signal(SIGPIPE, SIG_DFL);
	signal(SIGXFSZ, SIG_DFL);
	signal(SIGTTOU, SIG_DFL);
}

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
	const char *script = getenv("KESTRIKE_SCRIPT_STOP");

	(void)runtime;
	memset(report, 0, sizeof *report);
	report->held_present = KESTRIKE_ABSENT;
	report->outcome_present = KESTRIKE_PRESENT;
	report->outcome = KESTRIKE_OUTCOME_STOPPED;
	if (script != NULL && strcmp(script, "contained") == 0) {
		report->held_present = KESTRIKE_PRESENT;
		report->held = KESTRIKE_RELEASE_HEADER_POOL;
		report->outcome = KESTRIKE_OUTCOME_CONTAINED;
	}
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
 * Returns once `ms` milliseconds have passed on the monotonic clock, whatever
 * signal arrives meanwhile: the wait is a lower bound.
 */
static void waited(long ms)
{
	struct timespec until;

	clock_gettime(CLOCK_MONOTONIC, &until);
	until.tv_sec += ms / 1000;
	until.tv_nsec += ms % 1000 * 1000000L;
	if (until.tv_nsec >= 1000000000L) {
		until.tv_sec += 1;
		until.tv_nsec -= 1000000000L;
	}
	while (clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &until, NULL) == EINTR)
		;
}

/*
 * The C library's `poll`, through its `ppoll`. Under a script, the first
 * answer that standard output, asked alone, has room is held back as the
 * script says: `inside` for INSIDE_MS, and `late` for half of the call's
 * timeout and then for the fill, so the line the service writes behind that
 * answer finds no room.
 */
int poll(struct pollfd *fds, nfds_t nfds, int timeout)
{
	static int held;
	struct timespec wait = { timeout / 1000, timeout % 1000 * 1000000L };
	const char *script = getenv("KESTRIKE_SCRIPT_READY");
	int ready = ppoll(fds, nfds, timeout < 0 ? NULL : &wait, NULL);

	if (ready > 0 && !held && script != NULL && nfds == 1 && fds[0].fd == STDOUT_FILENO &&
	    (fds[0].revents & POLLOUT) != 0) {
		held = 1;
		if (strcmp(script, "inside") == 0)
			waited(INSIDE_MS);
		if (strcmp(script, "late") == 0) {
			waited(timeout / 2);
			filled();
		}
	}
	return ready;
}

/*
 * The call in which a service that keeps itself alive stays, which tells the
 * hold itself: the first call writes SCRIPTED_HELD and a line feed on the
 * error stream, by one write that passes no buffer of the C library, and each
 * call then stays as the C library's `pause` does, until a signal's handler
 * returns. So a case reads the word from a process that stays, and from no
 * process that wrote a line of its own and ended. A word the stream refuses
 * ends the process with SCRIPTED_UNTOLD.
 */
int pause(void)
{
	static const char word[] = SCRIPTED_HELD "\n";
	static int told;
	sigset_t none;

	if (!told) {
		told = 1;
		if (write(STDERR_FILENO, word, sizeof word - 1) < 0)
			_exit(SCRIPTED_UNTOLD);
	}
	sigemptyset(&none);
	return sigsuspend(&none);
}
