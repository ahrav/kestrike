# 2026-12-31. The `host` target's runner states how many cases run side by side

The runner of the `host` test target of `sim-host`
(`crates/sim-host/tests/host/runner.rs`) holds eight cases side by side
for each thread that `RUST_TEST_THREADS` names: thirty-two where the
variable is absent or no number, and eight where it is zero. A positive
`--test-threads` word stands as given, and the runner refuses a zero.
The lane script and the tool `peak-rss` stay as they are, and the lane's
command is unchanged.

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
build of each case. Where a case intends it to be started, it is now a
launcher unless the case names another program: four lines of shell
that replace their shell by the fake `campaign` and hand on the path
they were started under. With the
executable's bytes behind each build, more cases side by side would
bring more of those writes to one volume at once. Two programs stay
longer than the launcher, each in one place: one case publishes the
test executable itself, so that a native program of several digest
chunks is published, fetched and started in one case, and one helper's
second `campaign` of a build is the launcher with a mark ahead of its
`exec` and a comment of more than two megabytes behind it.

The launcher is test data: bytes that a case writes into its own
directory, inside the test target (`launcher` of
`crates/sim-host/tests/host/fake.rs`). It is a generated file of the
fixture, no tracked script of the tree, no helper and no tool: a test
of the crate holds its text and writes it. It is a shell line and no
built program for
two reasons. The fake's code stands in the test executable, so a
launcher of either kind ends by starting that executable. And Cargo
gives a test target the path of a binary of its own package only, so a
built launcher would be a second binary of `sim-host`, which every build
of the package builds, and its bytes would go to the volume for each
build of a case as the executable's did. The cases already need the
system `tar`; the launcher needs `/bin/sh` beside it.

The case's link to the fake `campaign` stands outside the directory that
a case puts on `PATH`, so a case adds no `campaign` to `PATH`, as before
the launcher. The host's `PATH` is that directory ahead of the caller's
own, which the harness reads and hands on; the shell that writes the
launcher finds `sh`, `cat` and `chmod` through the caller's. No case
checks whether the caller's own `PATH` holds a `campaign`. A host that
starts another build's `campaign` reaches the same fake, so two cases
compare the program the fake logs with the whole path of a build's own
`campaign`: `a_changed_build_opens_a_new_root` for each sweep of its
two roots, and
`an_old_root_is_confirmed_after_its_build_changes_and_then_deleted` for
the confirm of its old root. The other cases in which two builds run
do not.
