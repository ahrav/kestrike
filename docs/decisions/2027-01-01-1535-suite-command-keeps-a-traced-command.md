# 2027-01-01. The suite command keeps a command that stopped under a trace until it has ended, and never blocks for it

A command of the tool `suite-with-selection` that asked to be traced by its
parent gives the tool's wait a status that is no end. The tool sends that
command SIGKILL, keeps it, and returns the fault to its loop at once. In the
wait behind the fault it looks at the command as at every other, with no wait
that blocks, and it ends once the command's end is read.

This replaces, in the entry of 2026-12-17 in [Decisions](../DECISIONS.md) that
opens "The tool `suite-with-selection` runs the workspace suite as streams side
by side", the part of its item on what standard output holds that opens "A
command that stops under a trace, whose stop the kernel reports to the tool's
wait" and ends ahead of the sentence on the first stop signal the tool has
recorded.

Reason, for the wait: it blocked, and the kernel reports the end of a command's
first thread only once each other thread that the tool traces has been waited
for. With a second traced thread the wait had no end, and every other stream
got no signal. Each look now asks for those threads as well, by the ids that
`/proc` lists of the command.

Reason, for the refusal: where the kernel refused the SIGKILL, the tool gave
the command up, ended with a fault and wrote no line of the signal. It now
writes the line of a refused signal, names signal 9 and keeps the command.

- The tool sets no bound on a refusal that never lifts: it ends when the command
  does. A caller that needs a bound keeps a time limit of its own.
- The command that got SIGKILL gets no SIGTERM and no stop signal behind it.
- One function decodes a wait status, and it gives no number for a status that
  is no end.

What a caller sees: the fault's line ends `the tool killed it and read its
end`, as before, or `the tool could not kill it, and waited for its end`.
