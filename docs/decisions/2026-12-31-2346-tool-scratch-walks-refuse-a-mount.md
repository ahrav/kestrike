# 2026-12-31. The tools crate's two scratch walks refuse another mount directly below a shared sticky directory

Two walks of `crates/kestrike-tools` judge the path of a temporary
directory: `finish_walk` of `src/tools/pre_push_checks/worktree.rs`, which
the pre-push checks take ahead of a worktree and which the tools
`native-install` and `start-form-overlays` and the command `row` of the
receipt verifier reach through `scratch_refusal`, and `exposed_by` of
`tests/paths/scratch.rs`, by which the test helper `Scratch` judges its
parent. Each admits a sticky directory of root's or of the running user's
that its group or others can write. Each now refuses a directory that it
reaches by name in such a directory where the two read different mount
IDs, or where the kernel reports no ID for one of them. A `..` step is no
such lookup, and below a directory with no group or other write bit
nothing changes.

Reason: other accounts can make entries in such a directory. A mount over
one of them shows the walk the mount's root in the entry's place, and the
covered entry, which another account can own, is read by nothing. This is
the rule that the scratch selection of the cache crate took by the entry
of 2026-12-24 in [Decisions](../DECISIONS.md) that opens "The scratch
selection's walk of the temporary directory". That selection admits such a
directory of root's alone. These walks also admit one of the running
user's, where other accounts make entries as well, so the rule holds for
either owner. The walks compare mount IDs and no device numbers, since a
bind mount reads one device on both sides.

An unread ID refuses. The first walk goes on without its two tests of the
mount where `statx` reports no ID, and still does everywhere else. It
follows that both walks refuse every directory directly below a shared
sticky one on a kernel before Linux 5.8, under a filter that answers
`statx` with `ENOSYS`, and off Linux, where neither walk reads an ID.

What a caller sees: a `TMPDIR` that is a mount of its own directly below
`/tmp`, or that lies below one, is refused at the exit status of the walk's
other refusals. Where the walk comes to this rule, its sentence names the
sticky directory and the entry. A refusal ahead of it keeps its own sentence:
that of the walk for an entry's owner or its mount's record, and that of a
check which a tool makes ahead of the walk, as `start-form-overlays` refuses
each scratch directory below one that others can write. A `TMPDIR` outside the
sticky directory passes as before.

The test premise `takes_a_worktree` of `tests/pre_push_checks/exits.rs`
follows the first walk. The two walks and the premise each keep a
comparison of their own: the walks read through a held descriptor and by a
path, and they stand in two builds.

This replaces no decision. The cases plant the mount IDs and mount
nothing.
