# 2026-12-31. The `host` target's runner states how many cases run side by side

The runner of the `host` test target of `sim-host`
(`crates/sim-host/tests/host/runner.rs`) holds eight cases side by side
for each thread that `RUST_TEST_THREADS` names: thirty-two where the
variable is absent or no number, and eight where it is zero. A positive
`--test-threads` word stands as given, and the runner refuses a zero.
The lane script, the tool `peak-rss` and their texts stay as they are.

Reason: a case starts the real `sim-host` and then sleeps through the
stints and gaps it plays, in whole seconds. The lane's variable states
its processors, and only the target knows that its cases wait. The
target has no libtest harness, so `peak-rss run` passes it no word, and
a count named in the lane would need that runner to give a word to such
a target. A caller that wants one case at a time passes the word, as the
cases that start the target on one case do.

This stands beside the entry of 2026-12-29 in
[the decisions page](../DECISIONS.md) on the `tools` program's eight
test threads and replaces nothing of it. The lane gives the `host`
program the workflow's four, as it gives every program but `tools`, and
the program takes the four as its caller's count: it holds eight cases
side by side for each, a thread a case. It is none of the five test
processes whose peak memory the lane bounds for four threads.

The count lands behind a change to what a case stores as `campaign`. A
build's `campaign` was the test executable's own bytes, which the host
fetches, digests and installs and the publisher stores, once for each
build of each case. It is now a launcher: four lines of shell that
replace their shell by the fake `campaign` and hand on the path they
were started under. With the executable's bytes behind each build, more
cases side by side would bring more of those writes to one volume at
once.

The launcher is bytes that a case writes, inside the test target
(`launcher` of `crates/sim-host/tests/host/fake.rs`). It is no tracked
script of the tree and no tool: a test of the crate holds its text and
writes it. It is a shell line and no built program for
two reasons. The fake's code stands in the test executable, so a
launcher of either kind ends by starting that executable. And Cargo
gives a test target the path of a binary of its own package only, so a
built launcher would be a second binary of `sim-host`, which every build
of the package builds, and its bytes would go to the volume for each
build of a case as the executable's did. The cases already need the
system `tar`; the launcher needs `/bin/sh` beside it.

The case's link to the fake `campaign` stands outside the directory that
a case puts on `PATH`, so a case adds no `campaign` to `PATH`, as before
the launcher. The caller's own `PATH` follows that directory in the
host's, and the cases do not read it.
