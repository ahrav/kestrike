# 2027-01-02. The Quint lane ends at a mount below a tree it removes, and opens its console file anew

From 2027-01-02 the `quint` lane of `scripts/rust-lane.sh` checks for a
mount ahead of each tree it removes by name, and opens the runner's
console file `quint.txt` under the entry policy of `step`. The judge's
`derive` names, in a receipt's `ci`, the run the shards were held to.

This amends the entry of 2026-12-26 in [Decisions](../DECISIONS.md) that
opens "A review of the four entries of this date above on the lanes'
evidence changes the word `evidence` of `lane-read` and
`scripts/rust-lane.sh` in sixteen places". That entry stays as it is. Two
clauses of its limits no longer hold for the Quint lane: "every removal
crosses a bind mount of the same file system" and "a mount at `quint` or
under `tlc/` is not refused". The clause on `tlc/`, the tree of the `tlc`
lane's own output, stands.

## The removals

The lane removes three trees by name: `quint` under `EVIDENCE`, the
runner's earlier output, in `quint`; the Quint tool cache entry and its
staging directory in `quint_install`; and the TLC tool cache entry and
its staging directory in `tlc_install`, which the lane reaches through
`tlc_tools`. Each removal now stands behind `unmounted` of the same
trees, as the removals of the `tsan`, Kani and fuzz lanes stand, and the
removal in `quint` takes `--preserve-root=all`, which the two installs
had. A mount at or below such a tree ends the lane with
`<mount point> is a mount point, and the lane removes <tree>`, and the
lane removes nothing of the tree.

The two installs serve other starts as well, and each gains the check
ahead of that one removal: `quint_install` the lane `long-run` and the
word `quinttools`, and `tlc_install` the `tlc` lane and the word
`tlctools`.

Reason: `rm --one-file-system` stops at another file system and enters a
bind mount of the tree's own, so a mount that somebody made at `quint`,
or such a bind mount below one of the three trees, was emptied by a lane
on an evidence directory or a tool cache that is used again.

## The console file

The lane opened `quint.txt` by a truncating redirection over whatever
stood at the name. It now unlinks a regular file there, which keeps its
bytes at any other name, opens the name under noclobber where no entry
stands, and hands the runner that descriptor. A link or a special entry
at the name ends the lane ahead of the runner with
`the lane could not create quint.txt in the evidence, where an entry stands`.
The runner's exit goes into `quint.exit` as before.

Reason: `quint.txt` is none of the records the lane unlinks ahead of a
run, and the word `evidence` of `lane-read` is given no such name. In an
evidence directory that is used again, a second name of the file lost its
bytes, a symbolic link was written through, and a FIFO held the lane at
the open, ahead of the runner's deadline.

## The receipt's run

`derive` of `crates/kestrike-tools/src/judge_quint/derive.rs` holds a
join's shards to the run its caller gives. The receipt's `GITHUB_RUN_ID`
and `GITHUB_RUN_ATTEMPT` now come from that run where it is a GitHub run,
and from the run `shard_run` read from the environment where the caller
gave none. `GITHUB_JOB` stays the environment's, a host run keeps its
three nulls, and a judgment that held no run reads the environment as
before. The lane's own command gives no run, so the held run is made from
the same two variables and its receipt holds the bytes it held. No caller
of the tree gives a run today.

## What a caller sees

A run in a clean evidence directory with no mount below the three trees
runs what it ran, under the same deadline, in the same shards, and leaves
the same evidence. A lane over a mount, a link or a FIFO ends with one of
the two sentences above and status 1.

## Limits

- `unmounted` reads the mount list once, ahead of the removal. A mount
  made between that read and the removal is not seen.
- The lane removes its own tools build, a `mktemp` directory under
  `target`, with no mount check.
- The lane's other records are opened as before: `quint.argv`,
  `quint.exit` and `exit.txt` by a redirection behind the unlink at the
  lane's start, and `results.json` by `cp`. An entry that appears at one
  of those names behind the unlink is opened as it stands.
- Every other lane removes and opens as the entry of 2026-12-26 states.
- The case that binds a directory below each tree runs its body only on a
  host where `unshare` makes a user and mount namespace and the mount is
  granted, and it stands outside `MOUNT_CASE`, so no step of CI runs that
  body. The case with a stand-in `realpath` runs on every host.

## The cases

In `crates/kestrike-tools/tests/rust_lane_quint.rs`:
`a_quint_lane_ends_at_a_mount_its_check_finds_ahead_of_each_removal_of_a_tree`,
whose stand-in `realpath` answers each tree with `/proc` so that the
lane's own check finds a mount there;
`a_quint_lane_ends_ahead_of_the_removal_of_a_tree_that_holds_a_mount`,
which binds a directory below each tree in a namespace of its own; and
`the_runner_s_console_file_is_opened_anew_and_through_no_link_and_no_fifo`,
with a second hard link, a symbolic link and a FIFO, each standing at the
lane's start and each appearing while the tools build runs. The mount
rows of the two install cases,
`a_quint_install_that_cannot_clear_or_replace_its_cache_entry_ends_at_that_command`
there and
`a_tlc_install_that_cannot_clear_or_replace_its_cache_entry_ends_at_that_command`
in `crates/kestrike-tools/tests/rust_lane_checker_tools.rs`, expect the
mount's sentence. In
`crates/kestrike-tools/src/judge_quint/derive_tests.rs`:
`a_join_s_receipt_names_the_given_run_under_an_environment_of_another_run`.
