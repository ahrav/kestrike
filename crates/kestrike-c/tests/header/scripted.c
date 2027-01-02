/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A stand-in for the library, for the first program's case alone: the seven
 * calls that program makes, each answering what the case scripts through
 * the environment, with no runtime behind them. The case builds it under
 * the library's file name, links the first program against it and reads
 * what the program does behind each answer of the start, of the get and of
 * the stop.
 *
 * A script is a word in KESTRIKE_SCRIPT_START, KESTRIKE_SCRIPT_GET or
 * KESTRIKE_SCRIPT_STOP. A call whose variable is not set answers as a
 * runtime does that came up with no owner in reach and stops with nothing
 * held. A start's script can also be the word of a stage in `stages`, and
 * the start then returns that stage's number as a refused one. The
 * stand-in ends the process with a status of its own in two places, so the
 * case reads each with no bound in wall-clock time:
 * SCRIPTED_UNGUARDED where the start finds the action of SIGPIPE, of
 * SIGXFSZ, of SIGTERM or of SIGINT at anything but ignore, and
 * SCRIPTED_HELD from its own `pause`, which a program that holds itself
 * alive reaches, and no other. It sets the four actions to the default when
 * it is loaded, ahead of the program's `main`, so the start finds what the
 * program set and nothing that the process was started with. Its `pause`
 * sends the process a hangup and a quit ahead of that status, and it sets
 * the actions of SIGHUP and of SIGQUIT to the default at its load as well:
 * a program that left one of the two as it found it ends there by that
 * signal, with no status, whatever the process was started with.
 */

#include <kestrike.h>

#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define SCRIPTED_HELD 77
#define SCRIPTED_UNGUARDED 78

/* Whether the case scripted `word` for the call that reads `variable`. */
static int scripted(const char *variable, const char *word)
{
	const char *script = getenv(variable);

	return script != NULL && strcmp(script, word) == 0;
}

/* Whether the action of `number` is ignore; the read leaves it as it was. */
static int ignored(int number)
{
	void (*action)(int) = signal(number, SIG_IGN);

	if (action != SIG_IGN && action != SIG_ERR)
		signal(number, action);
	return action == SIG_IGN;
}

/*
 * The four actions at the default from the load of this library on. A
 * process begins with the actions it was started with, and an ignore among
 * them would answer the start's read for a program that set none. The two
 * the hold sends stand at the default from here as well, so an ignore the
 * process was started with keeps no program alive that set neither.
 */
__attribute__((constructor)) static void defaulted(void)
{
	signal(SIGPIPE, SIG_DFL);
	signal(SIGXFSZ, SIG_DFL);
	signal(SIGTERM, SIG_DFL);
	signal(SIGINT, SIG_DFL);
	signal(SIGHUP, SIG_DFL);
	signal(SIGQUIT, SIG_DFL);
}

/*
 * The stages a start's script can name, each with the header's number for
 * it: the first and the last number of each row of stages in the header's
 * table, and three between.
 */
static const struct {
	const char *word;
	int32_t number;
} stages[] = {
	{ "thread", KESTRIKE_START_STAGE_THREAD },
	{ "arena", KESTRIKE_START_STAGE_ARENA },
	{ "environment", KESTRIKE_START_STAGE_ENVIRONMENT },
	{ "registration", KESTRIKE_START_STAGE_REGISTRATION },
	{ "caller-attach", KESTRIKE_START_STAGE_CALLER_ATTACH },
	{ "port-attach", KESTRIKE_START_STAGE_PORT_ATTACH },
	{ "map", KESTRIKE_START_STAGE_MAP },
	{ "driver", KESTRIKE_START_STAGE_DRIVER },
};

int32_t kestrike_start(const kestrike_config *config,
		       kestrike_start_result *result)
{
	size_t stage;

	(void)config;
	if (!ignored(SIGPIPE) || !ignored(SIGXFSZ) || !ignored(SIGTERM) ||
	    !ignored(SIGINT))
		_exit(SCRIPTED_UNGUARDED);
	if (scripted("KESTRIKE_SCRIPT_START", "panicked"))
		return KESTRIKE_PANICKED;
	if (scripted("KESTRIKE_SCRIPT_START", "contained")) {
		/* A contained start: two stages held, and no token. */
		memset(result, 0, sizeof *result);
		result->held_present = KESTRIKE_PRESENT;
		result->held_count = 2;
		result->held[0] = KESTRIKE_START_STAGE_ARENA;
		result->held[1] = KESTRIKE_START_STAGE_ENVIRONMENT;
		return KESTRIKE_START_CONTAINED;
	}
	if (scripted("KESTRIKE_SCRIPT_START", "refused"))
		return KESTRIKE_START_CONFIG_MAPPINGS;
	for (stage = 0; stage < sizeof stages / sizeof stages[0]; stage++)
		if (scripted("KESTRIKE_SCRIPT_START", stages[stage].word))
			return stages[stage].number;
	memset(result, 0, sizeof *result);
	result->runtime.generation = 1;
	result->held_present = KESTRIKE_ABSENT;
	return KESTRIKE_OK;
}

int32_t kestrike_handle(kestrike_runtime_token runtime,
			kestrike_handle_token *handle)
{
	handle->slot = runtime.slot;
	handle->generation = runtime.generation;
	return KESTRIKE_OK;
}

int32_t kestrike_now_us(kestrike_handle_token handle, uint64_t *now_us)
{
	(void)handle;
	*now_us = 1000;
	return KESTRIKE_OK;
}

int32_t kestrike_get(kestrike_handle_token handle, const uint8_t *key,
		     uint64_t intended_us, uint64_t deadline_us,
		     kestrike_submit_result *result)
{
	(void)handle;
	(void)key;
	(void)intended_us;
	(void)deadline_us;
	memset(result, 0, sizeof *result);
	result->attempted_us = 1000;
	if (scripted("KESTRIKE_SCRIPT_GET", "refused")) {
		result->ticket_present = KESTRIKE_ABSENT;
		result->cause = KESTRIKE_CAUSE_BUSY;
		return KESTRIKE_OK;
	}
	result->ticket.generation = 1;
	result->ticket_present = KESTRIKE_PRESENT;
	return KESTRIKE_OK;
}

int32_t kestrike_wait(kestrike_handle_token handle, kestrike_ticket ticket,
		      kestrike_taken *taken)
{
	(void)handle;
	(void)ticket;
	memset(taken, 0, sizeof *taken);
	taken->state = KESTRIKE_TAKEN_DONE;
	taken->completion.outcome = KESTRIKE_OUTCOME_OWNER_UNAVAILABLE;
	taken->completion.status_present = KESTRIKE_ABSENT;
	taken->completion.endpoint_present = KESTRIKE_ABSENT;
	taken->completion.allocation_present = KESTRIKE_ABSENT;
	taken->completion.admitted_present = KESTRIKE_ABSENT;
	return KESTRIKE_OK;
}

int32_t kestrike_completion_release(kestrike_handle_token handle,
				    kestrike_ticket ticket)
{
	(void)handle;
	(void)ticket;
	return KESTRIKE_OK;
}

/*
 * A stop with nothing held and its outcome present, but under three
 * scripts, each a report that a stop which returns can give: `held`, the
 * header pool held beside the contained outcome, a release held ahead of
 * the registration's undo, where the stop contained the runtime;
 * `held-stopped`, the port's close held beside the stopped outcome, behind a
 * proven stop; and `noticed`, a stop that returned on a containment's
 * notice, with no release read and one stage of the start named.
 */
int32_t kestrike_stop(kestrike_runtime_token runtime,
		      kestrike_stop_report *report)
{
	int held = scripted("KESTRIKE_SCRIPT_STOP", "held");

	(void)runtime;
	if (scripted("KESTRIKE_SCRIPT_STOP", "panicked"))
		return KESTRIKE_PANICKED;
	if (scripted("KESTRIKE_SCRIPT_STOP", "refused"))
		return KESTRIKE_REFUSED;
	memset(report, 0, sizeof *report);
	report->held_present = KESTRIKE_ABSENT;
	report->stages_present = KESTRIKE_ABSENT;
	report->outcome_present = KESTRIKE_PRESENT;
	report->outcome = KESTRIKE_OUTCOME_STOPPED;
	if (scripted("KESTRIKE_SCRIPT_STOP", "noticed")) {
		report->stages_present = KESTRIKE_PRESENT;
		report->stages_count = 1;
		report->stages[0] = KESTRIKE_START_STAGE_ARENA;
		report->outcome = KESTRIKE_OUTCOME_CONTAINED;
	}
	if (held || scripted("KESTRIKE_SCRIPT_STOP", "held-stopped")) {
		report->held_present = KESTRIKE_PRESENT;
		report->held = KESTRIKE_RELEASE_PORT_CLOSE;
	}
	if (held) {
		report->held = KESTRIKE_RELEASE_HEADER_POOL;
		report->outcome = KESTRIKE_OUTCOME_CONTAINED;
	}
	return KESTRIKE_OK;
}

/*
 * The hold of a program that keeps itself alive, which the case reads by
 * this status. What the program printed ahead of it is flushed first:
 * `_exit` flushes no stream. The hold is sent a hangup and a quit ahead of
 * the status, as a terminal's end and its quit key send a process in its
 * hold: each ends a process whose program left that signal's action at the
 * default, and the case then reads a death by signal and no status.
 */
int pause(void)
{
	fflush(NULL);
	raise(SIGHUP);
	raise(SIGQUIT);
	_exit(SCRIPTED_HELD);
}
