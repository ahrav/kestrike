# 2026-12-31. Start the reconciler's unit as `Type=exec`

The shipped unit `crates/kestrike-reconciler/kestrike-reconciler.service`
changes from `Type=simple` to `Type=exec`, the type of the owner
supervisor's unit. Reason: the word `kestrike-reconciler running-file`
prints the digest of the file that the unit's main process executes
only for a unit that reads `active`. Under `simple` the service manager
reads a unit `active` from its fork on, ahead of the process's `execve`
of the program (`systemd.service(5)`), so in that instant the word
could end 0 with the digest of the service manager's own file. Under
`exec` the manager reads the unit `activating` until the `execve` has
succeeded, and the word refuses every state but `active`. The word's
sentence rests on that reading alone and on no start that counted: a
start that the manager did not count as made leaves the unit in
another state, which the word refuses. No code of the word changes.
The other choice, to state the instant in each text
and to read the word a second time in the runbook, would leave an
evidence word that can be wrong at exit 0.

What an operator sees differently at a start: `systemctl start`,
`systemctl restart` and `enable --now` return once the program was
executed, and exit above 0 with the manager's line of a failed job
where the manager did not count the start as made. That is a start
whose program cannot be invoked, as with a missing file or a user that
does not exist (`systemd.service(5)`); by the manager's source at the
tag `v252` (`src/core/service.c`) it is also a program that ended with
a failing status before the manager had read its `execve`. Under
`simple` each of these starts returned 0 and showed afterwards as a run
that ended. By `src/core/job.c` at that tag the journal holds a
`Starting` record for each start, and it holds a `Started` record only
for a start that counted. A start that did not count writes
`Failed to start`, which step 3 of RB-control-plane escalates; under
`simple` a file that could not be executed read there as a run that
ended by status 203. Between the fork and the `execve` the unit reads
`activating`. The restart settings do not change: the unit starts
again 75 s behind every exit but 2, 3, 4 and 126, a start that did not
count among them. A kept unit file of an earlier build holds
`Type=simple`, and a way back that installs it brings that type back.

Behind a put-back or a removal of the reconciler's file, step 11 of
RB-activation records a unit that reads `inactive` or `failed` and
escalates nothing only where the entry's record shows the same
`ActiveState` and the same `InvocationID` under the unit's lock ahead
of the rename, and escalates every other such unit, since a start
between the rename and the put-back can leave a unit stopped that
nobody restarts. The exemption is of the unit's state alone, which
then asks no escalation of its own: the failed entry escalates with
its record, as the step's Deviation states.

Limits: no case and no run started the unit under a service manager.
What was read is `systemd.service(5)` of systemd 252 and the manager's
source at the tag `v252`, `src/core/service.c` and `src/core/job.c`;
what a failed start shows, and the `Starting` and `Failed to start`
records, stand on that reading alone. The word table
`crates/kestrike-tools/tests/readiness_words/tables/reconciler-unit.json`
holds the unit's line beside the sentences that state it.
