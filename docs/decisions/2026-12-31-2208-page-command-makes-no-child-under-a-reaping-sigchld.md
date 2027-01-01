# 2026-12-31. With `page_command` set, `kestrike-end-to-end` makes no child where `SIGCHLD` lets the system reap one by itself

**The refusal.** With `page_command` set, the program reads the disposition of
`SIGCHLD` ahead of its first child (`started` of
`crates/kestrike/benches/end_to_end/program.rs`). Where `SIGCHLD` is ignored
or set with `SA_NOCLDWAIT`, it makes no child, does not call its client's
start and ends at status 2 with
`page_command did not start: SIGCHLD is ignored or set with SA_NOCLDWAIT, so a child's end cannot be read`.
Where the disposition is not read, it ends the same way with the system's
word as the reason. With no `page_command` the program makes no child and
starts as before, whatever the disposition. The read is the library's one
reader of that disposition, `children_stay_waitable` of
`crates/kestrike/src/bind/tool.rs`, which this entry makes public as
`kestrike::bind::children_stay_waitable`; the program holds no second reader.

**Reason.** Under such a disposition the system reaps each child by itself,
and a wait for the child answers that no child stands. `waited` of
`crates/kestrike/benches/end_to_end/page.rs` reads that answer as an end
with another status than 0, since nothing shows the status to be 0. So an
open whose command ended at status 0 stopped the run at status 1, behind its
load and its steady phase, with the reason
`page_command ended with another status than 0`, which was not true of the
command; and a close that answered was written as unanswered. A number that
the system took back can also name another process: the drop of a child that
was not asked kills where a wait finds the child running, and under such a
disposition the child can end, and its number go to another process, between
that wait and the kill. The disposition is the launcher's to set, and no ask
under it gives a reading, so the program says so ahead of every start and
spends no phase on it.

**What this changes in the entry of 2026-12-29.** The entry in
[Decisions](../DECISIONS.md) that opens "Where its settings file names
`page_command`" keeps its bytes. It says that a child that the system no
longer holds, "which is the wait's answer in a program started with `SIGCHLD`
ignored", ends its ask at once with the reason of another status than 0 and
is sent no signal. A program that is started so with the setting now makes no
child and reaches no ask. The rest of that sentence stands: the read is one
read ahead of the first child, so a disposition that is set behind it, and a
child that another wait of the process reaped, still end an ask that way,
and such a child is still sent no signal. Where the entry says that a child
that is not made ends the run at status 2 with no client started, that end
now holds a child that is not attempted as well, under the same words
`page_command did not start: `.

**The order with the guard of the stop signals.** The program takes that
guard first, in its body, and reads the disposition second, inside its
starts, directly ahead of the first child. The guard stands first so that it
covers each child from its start to its end: a stop signal between the first
child and the client's stop then ends the run in ordinary code, where the
children's drop runs, and by no default action, which runs no drop. The read
stands directly ahead of the children because it is a premise of them alone:
a run with no `page_command` does not make it. A refusal there returns
through the guard's drop and leaves the signals as the program found them.

**Limits.** The read shows the disposition at one instant, ahead of the first
child, and the process's later changes of it are not read. The case starts
the test executable again under `/usr/bin/env --ignore-signal=CHLD`, which
holds the ignored arm with the setting and without it; no case of the
program sets `SA_NOCLDWAIT`, whose arm rests on the library's reader, and
none makes the read fail. No run on a device stands behind this entry.
