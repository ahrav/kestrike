# 2027-01-02. A stand-in writer that waits for a step of its installer waits at a pipe of the installer and ends once no process holds the pipe's writing end

`install_beside` of `crates/kestrike-tools/tests/restart/beside.rs` runs
a step of its caller while the stand-in writer holds the staged file
open for writing and has not begun its copy. The writer's shell now
waits for the end of that step in a read of one line from a pipe of the
installer, the gate (`Gate` of that file). The installer makes the gate
before it starts the writer, holds both ends with their close-on-exec
flags, and gives the writer a copy of the reading end as its standard
output at its start. The shell moves that end to descriptor 3, opens
the staged file as its standard output and reads from descriptor 3.

The writer's start stays the start of `install_with` of
`crates/kestrike-tools/tests/stand_in/mod.rs`, with no hook and no
`fork` where the standard library has `posix_spawn`. That file gains
`install_with_output`, which is `install_with` with the writer's
standard output at its start as a parameter; `install_with` passes the
null device, so the ordinary copy starts as it did.

The installer's look (`Gate::holds`) waits until procfs shows the gate
as the writer's standard input, which the shell has only across the
read it redirects from descriptor 3, and then requires, as before, that
the writer's standard output is the staged file open for writing only.
The step runs behind that look. One byte on the gate then ends the
read, and the writer copies.

The writer's read ends without a byte once every copy of the gate's
writing end is closed, and the writer then exits with status 1 and
copies nothing. The installer's copy closes at the installer's end,
whatever ends it, a `SIGKILL` included. A child that is forked from the
installer's process while the gate lives holds a copy until it starts a
program, which closes it, or ends. A `Holder` of
`crates/kestrike-tools/tests/restart/holder.rs`, which each caller of
`install_beside` forks in that step, ends at the installer's end by its
own release pipe, so the writer ends behind it. The writer holds its
end of the gate from its start: it names no process and opens nothing
to reach the gate.

The invariant: `install_beside` runs its step only while the writer
holds the staged file open for writing as its standard output and has
not begun its copy, and only the writer process holds a writable
descriptor for the staged executable. What the change adds is an end: a
writer that waits for its installer ends once the installer, and each
child forked from it while the gate lives that started no program, has
ended.

Reason: the writer stopped itself and waited for `SIGCONT`. A stopped
process hears nothing of its starter's end, and the three things that
ended the wait, the installer's signal, the installer's limit and the
drop of the installer's handle, all ran in the installer. An installer
that was killed alone in that step left a stopped shell with no end,
and the tools guide named the installer's limit as the writer's bound.
The read gives the writer an end that rests on no step of the
installer, with no hook at the start, no signal and no clock.

What it costs: the look reads procfs while the writer runs, where it
read a stopped writer, and polls for the gate where the kernel reported
a stop. A writer that stops itself ahead of the gate is refused at the
look's limit as a writer that runs on, where its stop was reported at
once. The writer's end waits for a child that was forked in the step
and starts no program; the step of each caller forks none but a
`Holder`. A writer that ends behind its installer's end leaves its
staging directory and the files in it: the install removes them at its
end, a killed installer reaches no such end, and the writer removes
nothing.

This narrows two entries of `docs/DECISIONS.md`. The entry of
2026-12-24 that opens "The stand-in's install (`install_with` of
`crates/kestrike-tools/tests/stand_in/mod.rs`) starts its writer one
way on Linux" says that a writer that stopped itself for
`install_beside` stays a stopped shell behind an end of the test
process that runs no destructor: that writer now ends at its gate. The
rest of the entry stands, the start without a hook and the loss of the
watcher's cover among it; a writer whose own script waits for something
else can still outlive its installer. The entry of 2026-12-15 that
opens "A case that forks a holder during the stand-in writer's write
installs through `install_beside`" names the stop, the kernel's report
of it and `SIGCONT`: the read, the look at the writer's standard input
and the byte stand in their places. Its four cases and its reason
stand.

The cases, in `crates/kestrike-tools/tests/restart/writer.rs`, each
with its installer in a process of its own that the case kills alone
by `SIGKILL` once the step runs:
`a_writer_waiting_at_its_open_ends_once_its_installer_alone_is_killed`,
`a_writer_waiting_at_its_open_ends_while_a_program_its_killed_installer_started_runs_on`
and
`a_writer_waiting_at_its_open_ends_behind_a_holder_its_killed_installer_forked`.
The installer stays in the case's process group, since the kernel hangs
up a group that its leader's end orphans with a stopped member, and a
case with such a group would pass over a writer that stops itself.

Not shown: the cases run on Linux alone, as `beside.rs` is compiled for
Linux alone. No case ends the installer between the writer's start and
the writer's read. No case runs under a shell other than the host's
`/bin/sh`.

Rejected:

- The loss stays and the guide says it. The guide promises the writer a
  bound, and a small form that keeps the promise exists.
- The gate opened by the writer through the installer's entry under
  `/proc`. The path names the installer by its process id. Behind the
  installer's end that id can name another process, and a writer that
  opens a pipe or a terminal of that process waits for good.
- A named FIFO in the staging directory. A writer that opens it behind
  its installer's end waits in the open for a writing end that never
  comes.
- The gate under a descriptor above 2. Without a hook at the start the
  standard library passes the three standard streams alone, so the
  flag would have to be cleared in the test process, where every
  program another thread starts in that interval would inherit the
  end.
- A parent-death signal or a watcher for the writer. Both need a hook
  at the start, which makes the standard library `fork`.
- A writer that removes its staging directory at its end. It would take
  the directory's name from the writer's working directory, which need
  not stand at that name by then, and would race the installer's own
  removal where the installer lives.
