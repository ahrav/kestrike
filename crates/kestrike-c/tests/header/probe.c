/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * The header's probe, valid as C11 and as C++17. It includes kestrike.h
 * and calls the library it is linked against: the version call, the starts
 * the library refuses ahead of any native step (no record, a record at
 * another size, one at another version, one with no credential), and each
 * call of a token that names nothing.
 *
 * Each line it prints is a name, the number the call or the initializer
 * gave, and the number the header states for it. The test holds the two
 * numbers of every line equal, so the probe writes no number of the header
 * itself.
 */

#include "kestrike.h"

#include <inttypes.h>
#include <stddef.h>
#include <stdio.h>

static void line(const char *name, uint64_t got, uint64_t want)
{
	printf("%s %" PRIu64 " %" PRIu64 "\n", name, got, want);
}

int main(void)
{
	kestrike_config config = KESTRIKE_CONFIG_INIT;
	kestrike_config resized = KESTRIKE_CONFIG_INIT;
	kestrike_config reversioned = KESTRIKE_CONFIG_INIT;
	kestrike_start_result result = { { 7, 7 } };
	kestrike_runtime_token no_runtime = { 0, 0 };
	kestrike_handle_token no_handle = { 0, 0 };
	kestrike_stop_report report;
	kestrike_counters_record record;
	uint64_t now = 0;

	line("version", kestrike_version(), KESTRIKE_ABI_VERSION);
	line("initializer-size", config.size, sizeof(kestrike_config));
	line("initializer-version", config.version, KESTRIKE_ABI_VERSION);
	line("start-null", (uint64_t)kestrike_start(NULL, &result),
	     KESTRIKE_REFUSED);
	resized.size += 1;
	line("start-resized", (uint64_t)kestrike_start(&resized, &result),
	     KESTRIKE_START_CONFIG_RECORD);
	reversioned.version += 1;
	line("start-reversioned",
	     (uint64_t)kestrike_start(&reversioned, &result),
	     KESTRIKE_START_CONFIG_RECORD);
	line("start-no-credential", (uint64_t)kestrike_start(&config, &result),
	     KESTRIKE_REFUSED);
	line("result-slot", result.runtime.slot, 7);
	line("result-generation", result.runtime.generation, 7);
	line("stop-nothing", (uint64_t)kestrike_stop(no_runtime, &report),
	     KESTRIKE_REFUSED);
	line("handle-nothing",
	     (uint64_t)kestrike_handle(no_runtime, &no_handle),
	     KESTRIKE_REFUSED);
	line("now-nothing", (uint64_t)kestrike_now_us(no_handle, &now),
	     KESTRIKE_REFUSED);
	line("counters-nothing",
	     (uint64_t)kestrike_counters(no_handle, (uint32_t)sizeof(record),
					 &record),
	     KESTRIKE_REFUSED);
	return 0;
}
