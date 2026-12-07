The 60 s that `CLOSE_SECONDS` of `scripts/hardware-lane.py` states for a
close behind a case's grace now rest on bounded waits alone, and the
comment over the name states the conditions they hold under. This entry
adds to the entry of 2026-12-07 12:35
(`docs/decisions/2026-12-07-1235-the-bounds-on-the-close-of-a-hardware-lane-with-a-controller-charge-the-60-s-its-longest-path-can-take.md`),
which gave the sum and no condition: when it was written, `Lane.ask` waited
with no bound for the pipes and the reap of a controller it had killed
behind a window with no answer, so the 60 s held only where the killed
controller's group ended and its pipes closed. That wait now has a bound,
`REAP_SECONDS`, 10 s, and the sum takes it in: the stop proof (10 s), the
controller's window (30 s), and the longer of the kill of an acknowledged
containment (20 s) and, behind a window with no answer, that wait and the
stop proof `hold` repeats (10 s and 10 s). The figure stays 60 s, so
`role_seconds`, the pin of the hardware job's kill-after in
`scripts/test-rust-lane.py` and `close_seconds` of
`scripts/fis-controller.py` stand as they were, and no workflow line moves.
The sum counts the lane's waits, each of which may pass its end by one
poll, and holds under two conditions: the lane runs with the default
`--controller-seconds`, as a sweep's lane does, and a request on a case's
containment channel reached its relay within 20 s of the grace's end, since
the relay asks the controller once and the lane joins it behind the close.
`Lane.ask` has two callers, the `contain` of a close and the relay of a
case's containment channel, and the bound holds for both. Where it expires
the lane closes its ends of the pipes and records no acknowledgement, and
the record's `answer` says whether the controller had ended and with what
status, that its pipes were still open, and what it had written. What
outlived the bound, a controller that had not ended or the holder of its
pipes, is no member of the case's group, so the lane writes a marker with
no group for it, `controller-<episode>-<pid>.json`, which holds the host
until an operator removes it or a reboot clears it, and the role exits 4;
where that marker cannot be written the role fails. The marker records
its own release condition, that no process of that controller is left on
the host, and the line a sweep prints for it names that condition, since
containing the case does not end that process. The lane reads what
outlived the kill through the pipes and the reap alone: a process that
left the controller's session and released the pipes gets no marker,
behind a window with no answer as behind an answer, so a controller must
leave none behind. Behind the close the
lane also leaves the case's group stopped and held, with the group's
marker. Behind the relay the exchange is recorded unacknowledged and the
lane goes on with the case, whose group is left to the case's own exit or
to its close; the controller's marker stays whatever becomes of that
group. A
controller that wrote its acknowledgement and exited 0 while a helper
outside its group holds its pipes acknowledges nothing. Reason: a bound
that rests on another process ending is no bound for the case it is charged
for, and a controller in an uninterruptible wait or a helper that left the
controller's session with its pipes is such a case: the lane stood behind
it past `role_seconds` and past the job's kill-after, whose kill of the
supervisor leaves the case group's custody unknown. The bound is 10 s
because that is what `stop_group` gives a leader it killed, and because at
10 s the path of a window with no answer equals the path of an
acknowledged containment, so the cure needs no bound to move; a longer wait
would have each sweep count the difference against its budget for every
case. No acknowledgement is recorded at the bound because pipes that never
ended give the lane no whole answer, and what holds them may still be at
work on the devices the controller was asked to contain. The sentence
stands in the `answer`, and in a custody line and a marker of its own and
not in those of the case's process group, because the holder of the
controller's pipes is no member of that group: the group's marker goes
once the group has ended, and that process may live on. Its marker has no
group because a process that left the controller's session is in no group
the lane knows, so that only an operator can say it has ended. The role
exits 4 because a sweep stops its remaining roles on that status alone,
and before the bound the lane never went on beside such a process: it
stood in the wait until the job's kill and started nothing further.
