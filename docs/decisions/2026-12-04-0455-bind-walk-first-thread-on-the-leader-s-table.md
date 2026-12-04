In a closing pass of the bind walk, the first listed thread that `kcmp`
placed on the leader's table shows which table the process's ID names when
it started before the walk, whether or not the `task` directory lists it
first. `Walker::threads` keeps that thread's ID in place of the flag of
`docs/decisions/2026-12-03-2203-the-recheck-makes-no-comparison-of-its-own.md`,
and the recheck reads its start tick where it is not the recheck's witness.
This replaces that entry's sentence on a later thread that shares the
leader's table. In
`docs/decisions/2026-12-04-0411-the-walk-keeps-its-comparisons-in-listing-order.md`
the one answer the recheck reads is then that thread's, where it was the
first listed thread's, and the span that entry leaves to the walk's premise
lies between that thread's comparison and a later thread's. Reason: the
proof is the one the flag rested on, that two tasks from before the walk on
one table have shared it since before the walk; one ID changes no
allocation, and the common process makes the reads it made. A process with
no thread on its leader's table still takes the read, as does every process
with a second thread over a table whose IDs `kcmp` does not resolve: nothing
a reader of procfs can ask tells the table the ID named at the walk's first
read from a copy the leader installed since.
