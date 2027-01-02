# 2027-01-01. The reconciler's unit refuses each start behind exit 3 until a person removes an entry

A run of `kestrike-reconciler` whose store client withdrew makes the
entry `withdrawn` in its state directory and exits 3, and the shipped
unit `crates/kestrike-reconciler/kestrike-reconciler.service` holds
`AssertPathExists=!/var/lib/kestrike-reconciler/withdrawn`. Reason: the
guide has a person read the cause ahead of the next start, and the
unit's `RestartPreventExitStatus=` stops the service manager's own
restart and no boot. A start behind a withdrawal opens the client
admitted, and under two alarms it can go on where the last run stopped.
The watermark log keeps no mark of a volume's record, so a store that
still answers a lower version of one is taken as it answers
(`Regression`). A shard record that lost its checkpoint is refused at the
version that the last client refused, and passes once another writer has
written above it (`Checkpoint`).

Two other forms were weighed. Words alone leave the time between the
exit and the person's `disable` open to a boot. A command of the unit, as
`ExecCondition=`, would make the census of a takeover read the unit as
one whose zone is not shown, since that census passes a service with one
`Exec` line alone. `AssertPathExists=` stands in the place of
`ConditionPathExists=`, since a failed condition skips the start and
`systemctl start` exits 0, and a failed assertion exits 1.

The entry is a help, and the hold is the disabled unit: the entry covers
the time until a person comes. Step 3 of RB-control-plane disables the
unit behind every exit 3, whether or not the entry stands, and removes the
entry together with the enable, ahead of a start that the branch for exit
3 permits. The program makes the entry and removes it nowhere, and no code
makes it stronger than that.

Limits: a run that a signal or a power loss ends between the withdrawal
and the entry leaves none, and one that a signal ends between the entry
and its exit leaves it. Behind `Log` the directory or its disk refused a
write, so the entry can fail as the log did, and the run names the error
on standard error and still exits 3. `docs/agents/reconciler.md` lists
under "Deployment" what the entry does not cover. What a failed assertion
does was read on a unit of a user's service manager of systemd 252: the
start exits 1 with `Assertion failed on job for <unit>.`, and the ended
run's exit status and `InvocationID` stay. No host was booted. The cases
run the program and hold the path in the unit file against the entry it
makes; they start no unit.
