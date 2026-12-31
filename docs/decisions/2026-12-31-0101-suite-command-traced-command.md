# 2026-12-31. The suite command keeps a command that stopped under a trace until it has read its end

The tool `suite-with-selection` looks for the end of a command that
stopped under a trace without blocking, and says in one line where the
kernel refuses to kill it (`look` and `collected` of
`crates/kestrike-tools/src/tools/suite_with_selection/mod.rs`).

This replaces one sentence of the entry of 2026-12-17 in
[Decisions](../DECISIONS.md) that opens "The tool `suite-with-selection`
runs the workspace suite as streams side by side behind one build step":
the sentence that opens "A command that stops under a trace, whose stop
the kernel reports to the tool's wait as a status that is no end".

The look that reads such a status sends the command SIGKILL and returns
the fault at once, so every other command gets its SIGTERM ahead of any
wait for this one. The wait behind the fault looks for the command's end
as for the others', and each look first takes what the kernel reports of
the command's threads, by the ids under `/proc/PID/task`. The command
gets no further signal. Where the kernel refuses the SIGKILL, the tool
writes `suite-with-selection: cannot send signal 9 to <the command>:
<error>` and waits until the command has ended by another hand.

Reason: the tool waited for the killed command with a wait that blocked,
inside the loop that looks at every stream. The kernel keeps an ended
thread until its tracer has read that end, and reports the process's end
behind that of its last thread, so beside a second traced thread that
wait had no end and no other stream got a signal. Behind a refused
SIGKILL the tool left the command stopped and named no signal.

What a caller sees: the fault's line ends `as of a command that stopped
under a trace` and no longer says that the tool killed the command, which
it does ahead of that line.

Limits: the tool sets no bound on its wait for a command that it could
not kill, so a job that runs the tool keeps a time limit of its own. It
reads the stops of a command's first thread alone, so a command whose
first thread never stops, and in which the tool traces another thread, is
waited for with no end once that thread has ended.
