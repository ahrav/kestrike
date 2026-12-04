A bind's early in-use check ends each reading of the
process table with its rounds, and the check before the controller's
move keeps the closing passes. Reason: a bind made six closing guards
where the three before the move decide what the move may do, and each
guard is a pass over every table and a wait. The early check gives up
one refusal: a namespace held only in the copy of a table whose task the
host has yet to enter passes it, and the bind is refused at the second
capture, with its record removed, in place of ahead of its locks. The
entry
`docs/decisions/2026-12-03-2203-the-recheck-makes-no-comparison-of-its-own.md`
says that a closing pass follows every round; that holds of the check
before the move, and the early check leaves the read it names to that
check. Other forms were weighed by measure and a panel: one check a bind,
held by its claim, gives up a plain open made between the two captures,
which the claim does not refuse; a shorter wait gives up a task the host
counts later than the wait.
