# 2026-12-31. The suite command and its runner's entry refuse a caller that is the kernel's overflow id

The tool `suite-with-selection` and its runner's entry refuse a caller
whose effective user is the kernel's overflow id, ahead of their owner
checks (`caller_refusal` of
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
no program started. A text that cannot be read, or that is not one user id
and a line feed, is a refusal too, since nothing then tells who the caller
is.

Reason: each of the three owner checks, of that parent, of the directory
of the entry's file and of the file, passes an owner equal to the caller's
user. In a user namespace that does not map the caller, the caller and
every other user with no mapping read as that one id, so the checks passed
a directory and a file of any such user, and no comparison of two ids can
tell them apart.

The cost is one read of a small kernel file at each start of the tool and
of its entry, and the tool runs for no such caller: a run in a user
namespace needs a mapping of its own user. No workflow, script or guide of
this repository starts the tool so.

Limit: under a kernel whose overflow id is set to 0 an owner with no
mapping reads as root, which the check of the parent passes for every
caller. Decided in the owner's place.
