# 2027-01-01. Four more walks refuse a level on another mount directly below a sticky directory that others can write, and one walk still passes it

These walks now hold the rule that `checked` of
`crates/kestrike/src/scratch.rs` holds on such an edge:

- the scratch fixture of the kept-threads descriptor cases (`fit_chain` of
  `crates/kept-threads/src/descriptor_tests.rs`, which `Scratch::beneath`
  calls);
- the walk by which the simulation hosts judge and make their private
  directories (`private_by` of `crates/sim-host/src/file.rs`, behind
  `private_dir` and `existing_private_dir`);
- the two ancestor walks of the campaign store (`ancestors` and
  `given_ancestors` of `crates/campaign-supervisor/src/store/view.rs`).

The two walks of the tools crate hold it by the decision of
[the same day](2027-01-01-1910-tools-scratch-walks-hold-the-sticky-mount.md).

Where the upper level of an edge is a sticky directory of root's or of the
running user's that its group or others can write, the lower level must
read the same mount ID. The walk refuses it where the two differ and where
either ID cannot be read. A `..` is no such edge. Below a level with no
group or other write bit nothing changes.

Reason: other accounts can make entries in such a directory, and a mount
over an entry shows the walk the mount's root in the entry's place. What
the walks show: at such an edge the two IDs that they read are equal,
beside the rules on owner and mode that each walk had.

Choices:

- **The hosts' walk reads the sticky directory's ID ahead of the child's
  making,** so where that ID is not read, as on a kernel that reports
  none, this child is not made. `existing_private_dir` refuses there ahead
  of the lookup of an absent child. The ID of the child is read on its
  handle, so a child that the call made stays where its own ID is then not
  read or is another.
- **`ancestors` holds `path` itself to the rule** where its parent is such a
  directory: its callers hand it a state directory or a file they open
  next. A `path` that is still absent is no entry, and in `given_ancestors`
  an absent component is none.
- **The store reads each ID on an `O_PATH` handle** that follows no link,
  which reads nothing of the entry. The open of that handle alone says that
  an entry is absent. Every error of the read behind it refuses, as an
  answer about the path and not as a fault of the host.
- **An ID is read at such an edge alone** in the hosts' and the store's
  walks.
- **Each crate keeps its compare.** The walks that run in the product's
  programs take no new dependency. `campaign-supervisor` has the tools crate
  as a dev-dependency, and a test's dependency shares no code with them. The
  list "Rules held twice" of the [tools guide](../agents/tools.md#rules-held-twice)
  holds each pair.

What is refused now and passed before: a state directory, a private
directory, an artifact or output path and a custody path that lead through
a mount directly below `/tmp` or another such directory. The remedy is a
path outside it, or a mount below a directory that only root or the user
can write. The simulation hosts' check of a build says so in place of its
advice on a mode.

**The walk that stays as it is:** `owned` of
`campaign-perf/bench/check/src/custody.rs`, as `trusted` of that file calls
it. It still passes such a level. The calibration record of the
performance contract pins that file, and the contract's policy lets no
harness task change the check package, so its cure is a change of that
contract.

This narrows the entry of 2026-12-24 in [Decisions](../DECISIONS.md) that
opens "The scratch selection's walk of the temporary directory". Its
sentence "This change leaves each walk listed here as it is" now holds for
`owned` alone of the walks it lists there.
