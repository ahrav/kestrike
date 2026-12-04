The bind walk's recheck makes no comparison of its own.
`Walker::threads` notes whether `kcmp` placed the first listed thread on
the leader's table, and the recheck of a closing pass reads the table
under the process's ID once more where it did not and that thread remains
as its witness. Reason: a comparison in the recheck added a `kcmp` call to
every recheck of every process with a second thread, and a form that kept
every thread's answer changed what the walk allocates and read slower
than the base on the common walk. One flag adds no read and no allocation
there. A process whose first listed thread holds a table of its own takes
the read though a later thread shares the leader's table. A round makes
no such read: a closing pass follows every round and compares the threads
again.
