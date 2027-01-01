# 2027-01-01. The suite command and its entry refuse a caller whose user id is the kernel's overflow id

The tool `suite-with-selection` refuses a caller whose effective user id is the
kernel's overflow id, ahead of its judgment of the work directory's parent, with
one line and exit 1. It has then started no command and made no directory. The
runner's entry refuses such a caller ahead of its two owner checks, with the
line of a refused standard-error file and exit 1, and starts no program.

This replaces, in the entry of 2026-12-17 in [Decisions](../DECISIONS.md) that
opens "The tool `suite-with-selection` runs the workspace suite as streams side
by side", the last words of the sentence in its item on the runner that opens
"The entry takes an owner's id as the kernel reports it in its own user
namespace": an owner with no mapping no longer passes as such a caller.

Reason: a process reads every user that its user namespace does not map as the
one overflow id. A caller that runs as that id so reads each such user's files
as its own, and no comparison of two ids can tell them apart. Only a refusal of
the caller closes that.

- Where `/proc/sys/kernel/overflowuid` cannot be read, or holds another text
  than one id and a line feed, the tool cannot tell whether its caller is that
  user, and refuses it by name as well.
- The text is read by `overflow_id` of the pre-push tool, which reads the same
  file for its own checks.

What it costs: one read of a small kernel file at each start of the tool and of
its entry, and every run in a user namespace that maps no id for its user. No
workflow, script or guide of the repository starts the tool so.

Limit: a kernel whose overflow id is set to 0 shows an owner with no mapping as
root, and the tool takes root as the owner of its work directory's parent.
