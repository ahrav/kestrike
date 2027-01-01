# 2027-01-01. A kernel that keeps the provided `run_holding` is refused once, and the system kernel holds a file from descriptor 3 on

Two rules on `Kernel::run_holding` of `crates/kestrike/src/bind/host.rs`,
the method through which a release, or a failed bind's rollback, starts
each route batch holding the open file of the host's route-step lock.

**The provided body refuses, and its refusal ends the restore.** Since
2026-12-26 the body that the trait provides starts no program and answers
`Unsupported` in a line that names the method; before, it dropped the
file and ran the batch through `run`. This entry records that default and
adds to it: the refusal carries a type of its own, `HoldingUnstated`, and
`Binder::restore_net` of `crates/kestrike/src/bind/binder.rs` returns an
error of that type as it stands. It looks the device up no more and runs
no second round of link and address commands, as it already does for a
refused route-step lock.

Reason: a program that writes routes without the lock's file can write
behind its caller's end, beside another owner's route read, which
ROUTE-STEP rules out. An implementation may drop the file only where no
write of the run can outlive the call, on an error as on an answer and
where the caller ends during the call; that it starts no process is not
that ground, since a helper that already runs can write later. The trait
cannot tell which implementation that is, so one that says nothing is
refused. The refusal answers every call alike and ran nothing. A rerun
under a new device name would repeat the link and address commands and
meet it again, and a lookup that finds no device would put `Network` in
the refusal's place. The type tells the refusal from a program's error,
whose kind can be `Unsupported` as well and which keeps its reruns.

Effect on an existing implementor of `Kernel`: one that gave the method
no body still compiles. A release through it that has a route to replay
fails its `network` step with that refusal, behind the link and address
commands and the route read, and keeps its record; a record with no
route is released as before. The implementor gives the method a body
that says what its run does with the file: it starts the program holding
it, hands the call to the kernel it wraps, or, on the ground above, calls
its own `run`. The tool's own kernel, `SysfsKernel`, has such a body and
sees no change from this part.

**`SysfsKernel` holds a file at descriptor 3 or above.**
`SysfsKernel::spawn_holding` refuses a file at descriptor 0, 1 or 2 with
`InvalidInput`, in a line that names the descriptor and the least number
it takes, ahead of the program's lookup and of the fork.

Reason: the started program holds the file at the caller's number, whose
close-on-exec flag the forked child clears. The child puts the program's
three standard streams at descriptors 0, 1 and 2 ahead of that, so a
file at one of those numbers was replaced by a stream and the program
ran without it, with no error. No program of the tree reaches this: the
tool's process keeps its three standard streams open, so the lock it
opens stands above them. A host of the library that starts with a closed
standard stream would.

Limits: the refused file is not moved to a higher number; the caller
opens it there. A release refused this way under a device that was
renamed meanwhile still runs its link and address commands again before
it returns the refusal, as for any error of a run.
