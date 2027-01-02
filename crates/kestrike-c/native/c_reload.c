/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * A second start behind a reload of the library, for one run on the lab's
 * client host:
 *
 *   c_reload serve <the words of `c_client serve`>
 *
 * The program names no library at link time. It loads the `libkestrike_c.so`
 * of its own directory through dlopen, by a name with a separator, which the
 * loader takes with no search of any path, starts the runtime, closes the
 * loader's handle, loads the library again and asks a second start of that
 * load. The library is linked so that the loader keeps it mapped behind its
 * last handle, so the second load is the first one's image and its start
 * answers KESTRIKE_START_STARTED, the number of a process whose one start is
 * taken. The program then stops the runtime and prints one line:
 *
 *   RELOAD first=<n> reload=ok|failed second=<n>|none stop=<n>|none held=<n>|none
 *
 * `first`, `second` and `stop` are what the first start, the second start and
 * the stop returned, and `held` the release stage the stop's report holds. The
 * second start is asked where the reload stood and the first start returned a
 * number below the stages': it came up, or it was refused ahead of any native
 * step and the second reads that refusal again. The stop is asked of the one
 * runtime that is up: the first start's where the second gave no cause to
 * stay alive, or the second's where the first was refused and the second came
 * up, which the line then shows as a failed probe. The program ends at 0 only
 * where the line reads `first=0 reload=ok second=3 stop=0 held=none` and
 * standard output took it whole, at 2 with its usage line for words it
 * refuses, ahead of any effect, and at 1 otherwise. A stop that returned on
 * a containment's notice prints that line as well and the program then
 * holds: the stop returned KESTRIKE_OK and its report names the start's
 * stages, which the line does not show.
 *
 * Behind an answer for which the header's table "When the process may end"
 * reads "stays alive" the program keeps itself alive: a first or a second
 * start so answered. Beyond that table it keeps itself alive behind a start
 * refused at a stage from the environment's through the port's attach, where
 * the table reads "may end": the stage's number alone shows the program no
 * proven stop. It keeps itself alive as well behind a stop whose report
 * reads the contained outcome, behind a second start that came up beside the
 * first, which leaves two runtimes, and behind a stop that did not return
 * KESTRIKE_OK. It prints its line ahead of the hold, but for a first start so
 * answered, which holds with no line. The program reads the state
 * directory's word and uses none of that directory.
 *
 * NOT KEPT at one end, the end that the decision of 2027-01-02 names, "A
 * hosted start whose native initialization was entered and failed ends
 * contained, whatever its network function reads": the table's "may end"
 * behind an environment-stage number, which from an affected earlier
 * library is not confirmation on this end. The header's notice at
 * KESTRIKE_START_STAGE_ENVIRONMENT states the end; this program's hold
 * behind that number stands.
 */

#define _GNU_SOURCE
#include "c_words.h"

#include <dlfcn.h>
#include <inttypes.h>
#include <signal.h>

/* The two calls of the library one load gave. */
struct calls {
	int32_t (*start)(const kestrike_config *, kestrike_start_result *);
	int32_t (*stop)(kestrike_runtime_token, kestrike_stop_report *);
};

/*
 * Loads the library and looks its start and its stop up. Returns the loader's
 * handle, or NULL with the loader's reason on the error stream. A looked-up
 * address is copied into its pointer byte for byte: the loader gives an object
 * pointer, which no cast makes a function's.
 */
static void *loaded(struct calls *calls)
{
	void *library = dlopen("$ORIGIN/libkestrike_c.so", RTLD_NOW | RTLD_LOCAL);
	void *start = library == NULL ? NULL : dlsym(library, "kestrike_start");
	void *stop = start == NULL ? NULL : dlsym(library, "kestrike_stop");

	if (start == NULL || stop == NULL) {
		fprintf(stderr, "c_reload: %s\n", dlerror());
		return NULL;
	}
	memcpy(&calls->start, &start, sizeof start);
	memcpy(&calls->stop, &stop, sizeof stop);
	return library;
}

/* Writes `answer` into `text` as its number, or `none` for an answer of -1. */
static const char *shown(char *text, int32_t answer)
{
	if (answer < 0)
		return "none";
	sprintf(text, "%" PRId32, answer);
	return text;
}

int main(int argc, char **argv)
{
	static struct start start;
	kestrike_stop_report report = { .outcome_present = KESTRIKE_ABSENT,
					.held_present = KESTRIKE_ABSENT };
	int32_t first, second = -1, stopped = -1, held = -1;
	kestrike_start_result result, again;
	struct calls before, behind;
	const char *why;
	char texts[3][12];
	void *library;
	int reloaded, holds, printed;

	if (argc < 2 || strcmp(argv[1], "serve") != 0 || !start_read(argc - 2, argv + 2, &start)) {
		fputs("usage: c_reload serve " START_USAGE "\n", stderr);
		return 2;
	}
	why = credential_read(&start);
	if (why != NULL) {
		fprintf(stderr, "c_reload: --key-file: %s\n", why);
		return 1;
	}
	/*
	 * The three signals a write can raise, and the two a manager and a
	 * terminal send, are ignored ahead of the start: the program ends by
	 * itself, behind its stop. The default action of SIGPIPE and of SIGXFSZ
	 * ends the process. That of SIGTTOU stops it: it answers a line written
	 * from the background of a terminal that has `TOSTOP` set, as the
	 * `RELOAD` line of a run started with `&` is, which the program writes
	 * ahead of its hold.
	 */
	if (signal(SIGPIPE, SIG_IGN) == SIG_ERR || signal(SIGXFSZ, SIG_IGN) == SIG_ERR ||
	    signal(SIGTTOU, SIG_IGN) == SIG_ERR ||
	    signal(SIGTERM, SIG_IGN) == SIG_ERR || signal(SIGINT, SIG_IGN) == SIG_ERR)
		return 1;
	library = loaded(&before);
	if (library == NULL)
		return 1;
	first = before.start(&start.config, &result);
	if (start_holds(first))
		stay_alive();

	reloaded = dlclose(library) == 0 && loaded(&behind) != NULL;
	if (reloaded && first < KESTRIKE_START_STAGE_THREAD)
		second = behind.start(&start.config, &again);
	/* Two runtimes, or a second start the table holds: no stop is asked. */
	holds = (first == KESTRIKE_OK && second == KESTRIKE_OK) ||
		(second >= 0 && start_holds(second));
	if (!holds && (first == KESTRIKE_OK || second == KESTRIKE_OK)) {
		/*
		 * One runtime is up: the first start's, or the second's behind a
		 * first that was refused. Where the reload failed, the first
		 * load's stop is the mapped image's.
		 */
		kestrike_runtime_token up = first == KESTRIKE_OK ? result.runtime : again.runtime;

		stopped = (reloaded ? behind : before).stop(up, &report);
		holds = stopped != KESTRIKE_OK || report.outcome == KESTRIKE_OUTCOME_CONTAINED;
		if (report.held_present == KESTRIKE_PRESENT)
			held = (int32_t)report.held;
	}
	printed = printf("RELOAD first=%" PRId32 " reload=%s second=%s stop=%s held=%s\n", first,
			 reloaded ? "ok" : "failed", shown(texts[0], second), shown(texts[1], stopped),
			 shown(texts[2], held)) > 0 && fflush(stdout) == 0;
	if (holds)
		stay_alive();
	return printed && first == KESTRIKE_OK && second == KESTRIKE_START_STARTED &&
			       stopped == KESTRIKE_OK && held < 0 ? 0 : 1;
}
