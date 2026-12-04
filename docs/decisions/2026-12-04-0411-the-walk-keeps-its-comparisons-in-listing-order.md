`Walker::threads` keeps comparing a process's threads in listing order, and
the recheck of a closing pass reads the answer of the first listed thread
alone. A copy that a leader installs between that comparison and a later
thread's, in the last closing pass, is read by no pass, and the walk's
documentation states that as part of its premise on an installed copy.
Reason: comparing the first listed thread last would close that span at no
further read, but it changes code that every process of every walk runs, and
the walk's measured figures are those of the code as it stands. The span
lies between two `kcmp` calls on one process, where the premise that stays
either way, an install behind the last comparison, spans the rest of the
pass and the wait of `ENTRY` behind it.
