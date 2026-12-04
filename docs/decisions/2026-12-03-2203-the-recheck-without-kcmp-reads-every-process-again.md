Over a process table whose IDs `kcmp` does not resolve, the recheck of a
closing pass reads the table under the process's ID once more for every
process with a second thread. Reason: no comparison names the tasks such a
table lists, so nothing shows that a leader has not moved onto a table of
its own by `unshare(CLONE_FILES)`; the ring pass reads that table twice a
pass for the same reason.
