# 2027-01-01. Two scratch walks of the tools crate refuse a directory on another mount directly below a sticky directory that others can write

Two walks now hold the rule that the scratch selection of
`crates/kestrike/src/scratch.rs` holds on such an edge:

- the pre-push checks' walk of a scratch parent (`Walker::stepped` of
  `crates/kestrike-tools/src/tools/pre_push_checks/worktree.rs`), which
  the tools `native-install` and `start-form-overlays` and the command
  `row` of the receipt verifier reach through `scratch_refusal`;
- the walk of the tools crate's scratch helper (`exposed_by` of
  `crates/kestrike-tools/tests/paths/scratch.rs`).

Where a walk looks a name up in a sticky directory that its group or
others can write, the directory it reaches must read the same mount id
as that directory. The walk refuses it where the two ids differ and
where the kernel reports none for one of them. A `..` is no such lookup.
Below a directory with no group or other write bit nothing changes.

Reason: other accounts can make entries in such a directory. A mount over
an entry shows the walk the mount's root in the entry's place, and the
covered entry, which another account can own, stays the name's holder
wherever the mount does not stand. What the two walks show: at such an
edge the two ids that they read are equal, beside the rules on owner and
mode that each walk had. The module texts name what those rules do not
see.

Choices:

- **The sticky directory is root's or the running user's.** The scratch
  selection admits such a directory of root's alone. These two walks admit
  one of the running user's too, and other accounts can make entries in
  either.
- **An id that is not reported refuses,** as in the scratch selection. The
  tool's walk went on there. Off Linux neither walk reads an id, so both
  refuse every directory in such a sticky directory.
- **Mount ids, not device numbers.** A bind mount reads one device on both
  sides.
- **The compare stands in both files.** The `tools` test executable
  compiles the helper's text and reaches public items of the library
  alone, and two lines do not earn one. The list "Rules held twice" of the
  [tools guide](../agents/tools.md#rules-held-twice) holds the pair.

A `TMPDIR` that is a mount of its own directly below `/tmp` passed both
walks and is refused now. The remedy is a directory outside `/tmp`. The
tool prints a sentence of its own for it, at the exit status of its other
refusals.

This narrows the sentence "This change leaves each walk listed here as it
is" of the entry of 2026-12-24 in [Decisions](../DECISIONS.md) that opens
"The scratch selection's walk of the temporary directory": it no longer
holds for these two walks.
