# 2026-12-31. A bounded child of the tools crate's test executables starts with no hook, and the watcher holds it

`bounded` of `crates/kestrike-tools/tests/restart/bounded.rs` registers no
`pre_exec` hook on the command it starts. Each process of the two test
executables that include that file starts a watcher before `main`
(`crates/kestrike-tools/src/restart/watched.rs`): the library's executable
as before, through `arrange` of `crates/kestrike-tools/src/restart/watcher.rs`,
and the executable `tools` through `arranged` of
`crates/kestrike-tools/tests/tools.rs`. Behind each start, `bounded` hands
the watcher a process descriptor of the child in one record, for which the
watcher sends the child no signal. The fixture of the pre-push cases
(`Fixture::command` of `crates/kestrike-tools/tests/pre_push_checks/push.rs`)
names a program by the path its own `PATH` gives and registers its umask
hook only where its umask is another than the calling thread's.

This amends the entry of 2026-12-10 under "Process supervision" in
[Decisions](../DECISIONS.md) that opens "Each process of the tools crate's
library test executable arranges three things before `main`", whose
sentence on the children outside the arrangement leaves every child
started through `posix_spawn` there: a child that `bounded` starts that
way now stands inside it, handed to the watcher by its starter.

Reason: the standard library forks the whole test process for a command
that carries a hook, and for one that names its program with no slash
beside an environment of its own. The C library lets one thread of a
process fork at a time, and the cases of `tools` run as threads of one
process. A child's start therefore waited behind the forks of every other
test thread, and cases that bound a child's start by the wall clock failed
by chance inside the whole run, each on the bound itself. No bound of a
case changes: a start with no hook goes through `posix_spawn` where the
command and the C library allow it, which copies no page table of the test
process and takes no turn among its forks.

What `bounded` promises from this decision on. The hook gave the child
SIGKILL when the thread that started it ended. Now:

- While the test process stands, the calling thread stops the child and
  the group it leads: at the limit, at a failure, and where the thread
  unwinds.
- Once the test process has ended, by any exit, the watcher sends SIGKILL
  to the child and, on Linux 6.9 or later, to the group the child leads.
- A test process that ends between the start's return and the handoff
  leaves the child running, and nothing of the test support stops it. In
  that span the starting thread opens the child's process descriptor and
  sends one record.
- A process whose watcher did not answer at its start runs no bounded
  child: each start stops its child and fails its case. The watcher needs
  `close_range` (Linux 5.9) beside the calls `bounded` already needed.

Each process of `tools` now has a watcher, a test executable that a case
starts again included. A watcher ends behind its test process, and the
kernel hands an orphan to the nearest subreaper among its ancestors. The
test process of `tools` marks itself a subreaper for several fixtures, so
it adopts those watchers. It reaps the ones that have ended, which it
tells by the name `ks-watcher` that a watcher gives its process, at one
handoff in 64 (`swept` of `watched.rs`), and takes the status of no other
child. Without that turn each watcher of a whole run would stand as a
zombie until the run's end.

Forms not taken:

- A larger bound. The start still waits behind every other fork, and the
  wait grows with the host's load.
- Keeping the hook and moving other starts off the fork. The starts of
  `bounded` are themselves a large part of the forks of a whole run.
- A launcher: the test executable started again, which sets the
  parent-death signal ahead of `main` and then executes the program. It
  keeps the stop at the thread's end, at the price of a second start for
  each child, a program that cannot be run exiting 127 where its start
  failed before, and a second mechanism beside the watcher.
- A guard process of its own for `tools`. It does the watcher's job in a
  second implementation, and the library's executable would keep the hook.
- The hook as a fallback where no watcher answers. That is a switch
  between two forms of one mechanism.

The starts of other fixtures that still fork, by a hook of their case or
by a program named with no slash beside an environment of their own, stay
as they are. Performance: measured, record held by the campaign.
