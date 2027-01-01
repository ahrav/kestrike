# 2026-12-31. Three more walks refuse another mount directly below a shared sticky directory

Four more walks hold the mount rule of the scratch selection: a level
that a walk reaches by name in a directory it admitted with a group or
other write bit is refused where the two read different mount IDs, or
where an ID of one of them is unread. They stand in three files:

- `Scratch::beneath` of `crates/kept-threads/src/descriptor_tests.rs`, the
  scratch fixture of the descriptor cases;
- `private` of `crates/sim-host/src/file.rs`, behind `private_dir` and
  `existing_private_dir`, by which a simulation host judges and makes its
  private directories at start; and
- `ancestors` and `given_ancestors` of
  `crates/campaign-supervisor/src/store/view.rs`, the store of the
  `campaign` binary. `ancestors` holds the path itself to the rule as
  well, since its callers open the entry there later; where that path is
  absent, there is no level to judge. A view, and a store under its lock,
  have their directory open, and `ancestors_of` holds them to the same rule
  by that handle and the `..` of each handle above it, so the directory
  judged is the one used, whatever its name leads to by then.

A `..` step is no such name, and below a directory with no group or other
write bit nothing changes.

This narrows one sentence of the entry of 2026-12-24 in
[Decisions](../DECISIONS.md) that opens "The scratch selection's walk of
the temporary directory": "This change leaves each walk listed here as it
is." Of the six walks that the entry lists, five now hold the rule: those of
the three files above, with the store's two counted as one, and the two of
the tools crate by the [decision on its scratch
walks](2026-12-31-2346-tool-scratch-walks-refuse-a-mount.md). The sixth,
`owned` of `campaign-perf/bench/check/src/custody.rs` as `trusted` of that
file calls it, does not. The performance contract's calibration record
pins that file, and the contract's policy keeps its check package out of a
harness task, so its repair is a change of that contract.

Reason: as in that entry, a mount over an entry that another account made
shows the walk the mount's root in the entry's place. Two of the walks
guard more than a test: a host that takes such a directory as its state
directory writes its records there, and the store takes one as the home of
its evidence. Each of the four admits a sticky directory of root's and one
of the running user's, and other accounts can make entries in either.

What a caller sees: a simulation host whose state directory, or a
directory above it, is a mount of its own directly below a sticky
directory that others can write ends its start with a refusal of the kind
of its other ones, and a command of the `campaign` binary refuses such a
path with `Refusal::Ancestor`, whose text is then a sentence that names
the level and the sticky directory. On a kernel before Linux 5.8, which
reports no mount ID, both refuse every level directly below such a
directory. The hosts' walk and the store's walks by names read a mount ID at
such a level alone. The store's walk by handles holds one more rule, which is
no part of the mount rule: the handles must come to the root directory at the
depth that the path states and at no other. It tells the root by device, inode
and mount ID, so it reads the two IDs there as well, and an open fails where
one of them is unread. A path with no such directory costs the hosts' walk no
further call, and the store's walk by handles one open for each level and one
of `/`.

The cases plant the mount IDs, or script the error of a read, and mount
nothing.
