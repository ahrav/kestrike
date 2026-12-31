# 2026-12-31. The suite command and its runner's entry refuse a caller that is the kernel's overflow id

The tool `suite-with-selection` and its runner's entry refuse a caller
whose effective user is the kernel's overflow id, and every caller where
that id is 0, ahead of their owner checks (`caller_refusal` of
`crates/kestrike-tools/src/tools/suite_with_selection/runner.rs`).

This replaces one clause of the entry of 2026-12-17 in
[Decisions](../DECISIONS.md) that opens "The tool `suite-with-selection`
runs the workspace suite as streams side by side behind one build step":
the clause "as an owner with no mapping there does where that user is the
kernel's overflow id".

The tool reads `/proc/sys/kernel/overflowuid` ahead of its look at the
parent of its work directory and ends 1 behind one line, with no command
started and no directory made. The entry reads it ahead of its look at the
directory of its file and ends 1 behind the line of a refused file, with
no program started. A file that cannot be read or that stands on no process
file system, and a text that is not one user id in decimal digits with no
leading zero and a line feed, are refusals too, since nothing then tells who
the caller is.

Reason: each of the three owner checks, of that parent, of the directory
of the entry's file and of the file, passes an owner equal to the caller's
user. In a user namespace that does not map the caller, the caller and
every other user with no mapping read as that one id, so the checks passed
a directory and a file of any such user, and no comparison of two ids can
tell them apart. The check of the parent passes root as well, so where the
id is 0 it passed the directory of every user with no mapping, for every
caller: such a user can rename the work directory, and the judge reads its
three files by their names.

The cost is one read of a small kernel file at each start of the tool and
of its entry, and three kinds of run that the tool refuses:

- A run whose user has the overflow id's number. The check compares
  numbers, so a mapping of that user, or the initial user namespace, does
  not lift the refusal, as for the account `nobody` with the id 65534. The
  remedy is an account with another id.
- A run on a host whose overflow id is set to 0.
- A run on a host that hides `/proc/sys`, as a process file system mounted
  with `subset=pid` does.

No workflow, script or guide of this repository starts the tool so. Decided
in the owner's place.
