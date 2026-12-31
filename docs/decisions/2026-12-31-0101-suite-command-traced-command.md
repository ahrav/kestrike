# 2026-12-31. The suite command keeps a command that stopped under a trace until it has read its end

The tool `suite-with-selection` looks for the end of a command that
stopped under a trace without blocking, and says in one line where the
kernel refuses to kill it (`look` and `drained` of
`crates/kestrike-tools/src/tools/suite_with_selection/mod.rs`).

This replaces two sentences of the entry of 2026-12-17 in
[Decisions](../DECISIONS.md) that opens "The tool `suite-with-selection`
runs the workspace suite as streams side by side behind one build step":
the sentence that opens "A command that stops under a trace, whose stop
the kernel reports to the tool's wait as a status that is no end", and
the one behind it, on the recorded SIGINT or SIGHUP, which goes to each
other command that the tool still waits for.

The look that reads such a status sends the command SIGKILL and returns
the fault at once, so every other command gets its SIGTERM ahead of any
wait for this one and ahead of the line of a refused send. The wait behind
the fault looks for the command's end as for the others'. The command
gets no further signal. Where the kernel refuses the SIGKILL, the tool
writes `suite-with-selection: cannot send signal 9 to <the command>:
<error>` and waits until the command has ended by another hand.

At the head of each pass, behind a fault and ahead of one, the tool takes
what the kernel reports to it of any task that is no command of its own: a
thread of a command that asked to be traced. The kernel names the task, so
the tool reads no `/proc` for it, needs no descriptor for the look, and
takes no other command's report.

Reason: the tool waited for the killed command with a wait that blocked,
inside the loop that looks at every stream. In an exit of a whole command
the kernel keeps an ended thread until its tracer has read that end, and
reports the process's end behind that of its last thread, so beside a
second traced thread that wait had no end and no other stream got a
signal. Behind a refused SIGKILL the tool left the command stopped and
named no signal.

What a caller sees: where the stop is the first fault, the fault's line
ends `as of a command that stopped under a trace`. It no longer says that
the tool killed the command, which the tool tries ahead of that line and
the kernel can refuse. A stop that is read behind another fault leaves that
fault's line.

Limits: the tool sets no bound on its wait for a command that it could
not kill, so a job that runs the tool keeps a time limit of its own. It
drops the report of a stop of any other thread than a command's first, so a
command whose first thread runs on while another stands stopped under a
trace is waited for with no bound as well.
