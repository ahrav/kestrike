# 2027-01-02. The Quint lane ends at a mount its look finds below a tree it removes, and opens its console file as `step` opens a log

From 2027-01-02 the `quint` lane of `scripts/rust-lane.sh` looks for a
mount ahead of each tree it removes by name, and opens the runner's
console file `quint.txt` under the entry policy of `step`. The judge's
`derive` names, in a receipt's `ci`, the run a join held its shards to.

This amends the entry of 2026-12-26 in [Decisions](../DECISIONS.md) that
opens "A review of the four entries of this date above on the lanes'
evidence changes the word `evidence` of `lane-read` and
`scripts/rust-lane.sh` in sixteen places". That entry keeps its bytes. Two
clauses of its limits are NOT KEPT, each for one input:

- "every removal crosses a bind mount of the same file system": NOT KEPT
  for a bind mount of a directory of the same file system that stands
  below the Quint tool cache entry when the lane looks: the lane ends at
  the look and removes nothing of the entry. Case: the row of the Quint
  tool cache entry of
  `a_quint_lane_ends_ahead_of_the_removal_of_a_tree_that_holds_a_mount` of
  `crates/kestrike-tools/tests/rust_lane_quint.rs`.
- "a mount at `quint` or under `tlc/` is not refused": NOT KEPT for a
  mount that stands at `quint` of the evidence when the lane looks: the
  lane ends at the look and removes nothing of the tree. Case: the row of
  the runner's earlier output of
  `a_quint_lane_ends_at_a_mount_its_check_finds_ahead_of_each_removal_of_a_tree`
  of the same file.

## The removals

The lane removes trees by name in three places, with five operands:
`quint` under `EVIDENCE`, the runner's earlier output, in `quint`; the
Quint tool cache entry and its staging directory, the entry's name with
`.partial` behind it, in `quint_install`; and the TLC tool cache entry and
its staging directory in `tlc_install`, which the lane reaches through
`tlc_tools`. Each of the three removals now stands behind `unmounted` of
its operands, the look, and an install looks at both of its operands
ahead of the removal of either. The removal in `quint` takes
`--preserve-root=all`, which the two installs had. The two installs keep
`--one-file-system` and `--preserve-root=all` behind the look, as the
entry of 2026-12-26 on the installers states. Where the look finds a mount
at or below an operand, the lane ends with
`<mount point> is a mount point, and the lane removes <tree>`, and removes
neither operand of that place.

The look does not see a mount that is made behind it, nor a mount whose
path the mount list spells otherwise than `realpath` spells the tree, as
on a directory that folds case. The removal then crosses that mount, as it
did ahead of this entry.

An install's look stands ahead of a removal, and so ahead of a
reinstallation alone: a tool cache entry that passes its comparison is
taken with no removal and no look, so a mount below such an entry ends no
lane. Where the entry differs, the failure's line holds the comparison's
reason behind the mount's sentence.

The two installs serve other starts as well, and each gains the look
ahead of that one removal: `quint_install` the lane `long-run` and the
word `quinttools`, and `tlc_install` the `tlc` lane and the word
`tlctools`. No other call site of the script changes.

Reason: `rm --one-file-system` stops at another file system and enters a
bind mount of the tree's own, so a mount that somebody made at `quint`,
or such a bind mount below one of the five trees, was emptied by a lane
on an evidence directory or a tool cache that is used again.

## The console file

The lane opened `quint.txt` by a truncating redirection over whatever
stood at the name. It now opens the file as `step` opens a log. A lane
that did not start under `noclobber` unlinks a regular file there, which
keeps its bytes at any other name, opens the name under `noclobber` where
no entry stands, sets the option back and hands the runner that
descriptor. A lane that started under `noclobber` unlinks nothing there
and keeps the option. An entry that stands at the name at the lane's look,
a link, a special entry or, under an inherited `noclobber`, a regular
file, ends the lane ahead of the runner with
`the lane could not create quint.txt in the evidence, where an entry stands`.
A create that fails where no entry stands ends it with
`the lane could not create quint.txt in the evidence, where no entry stands`.
The open has the gap that the entry of 2026-12-26 states for a log of
`step`: Bash opens a FIFO or a device that appears at the name between
the lane's look and its open. The runner's exit goes into `quint.exit` as
before.

Reason: `quint.txt` is none of the records the lane unlinks ahead of a
run, and the word `evidence` of `lane-read` is given no such name. In an
evidence directory that is used again, a second name of the file lost its
bytes, a symbolic link was written through, and a FIFO held the lane at
the open, ahead of the runner's deadline.

## The receipt's run

`derive` of `crates/kestrike-tools/src/judge_quint/derive.rs` holds a
join's shards to the run its caller gives, or to the run `shard_run` reads
from the environment where the caller gives none. The receipt's
`GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT` now come from that held run where
it is a GitHub run. A judgment that held no shards to a run reads both
from the environment as before, under a given GitHub run as well: a single
run, whose judge takes no run, and a join that ends ahead of its shards,
as at a registry it cannot read. `GITHUB_JOB` stays the environment's, and
a host run, held or given, keeps its three nulls. The lane's own command
gives no run, so the held run is made from the same two variables and the
`ci` of its receipt holds the values it held. No caller of the tree gives
a run today.

## What a caller sees

A run in a clean evidence directory with no mount below the five trees
runs what it ran, under the same deadline, in the same shards, and leaves
the same evidence. A lane over a mount that its look finds, or over a
link or a FIFO at `quint.txt`, ends with one of the sentences above and
status 1. Where the look finds a mount at `quint` of the evidence or below
it, the lane has removed the records of an earlier run that it unlinks
ahead of the look, and it keeps that directory as it stands.

## Limits

- The two sentences above on a mount made behind the look and on a mount
  that the mount list spells otherwise: `unmounted` reads the list once
  for each tree, ahead of the removal, and compares paths.
- A tool cache entry or a staging directory that is itself a symbolic
  link to a place with a mount ends the lane, since `realpath` follows the
  link that `rm` would unlink, and an operator takes the link away.
- The lane removes its own tools build, a `mktemp` directory under
  `target`, with no look for a mount, at its end and from its exit trap.
- The lane's other records are opened as before: `quint.argv`,
  `quint.exit` and `exit.txt` by a redirection behind the unlink at the
  lane's start, and `results.json` by `cp`. An entry that appears at one
  of those names behind the unlink is opened as it stands.
- The console file is made under the lane's umask, as each log of `step`
  is, so a file that takes the place of an earlier one has this run's
  mode.
- A lane that starts under `noclobber` ends at its read of `HEAD`, whose
  redirection onto a file that `mktemp` made Bash refuses, ahead of the
  console file. The case on that option reaches the open with a stand-in
  `mktemp`.
- The case that binds a directory below each tree runs its body only on a
  host where `unshare` makes a user and mount namespace and the mount is
  granted, and it stands outside `MOUNT_CASE`, so no step of CI runs that
  body. The tmpfs rows of the two install cases need such a host as well:
  elsewhere each says `not run`, and fails where `KESTRIKE_REQUIRE_BODY`
  is set. The case with a stand-in `realpath` runs on every host.

## The cases

In `crates/kestrike-tools/tests/rust_lane_quint.rs`:
`a_quint_lane_ends_at_a_mount_its_check_finds_ahead_of_each_removal_of_a_tree`,
whose stand-in `realpath` answers each of the five trees with `/proc` so
that the lane's own look finds a mount there, with a kept file under the
cache entry where the tree is a staging directory;
`a_quint_lane_ends_ahead_of_the_removal_of_a_tree_that_holds_a_mount`,
which binds a directory below each of the five trees in a namespace of
its own;
`the_runner_s_console_file_is_opened_anew_and_through_no_link_and_no_fifo`,
with a second hard link, a symbolic link and a FIFO, each standing at the
lane's start and each appearing while the tools build runs; and
`the_console_file_s_open_keeps_the_noclobber_of_the_lane_s_start_and_names_a_failed_create`.
The two install cases,
`a_quint_install_that_cannot_clear_or_replace_its_cache_entry_ends_at_that_command`
there and
`a_tlc_install_that_cannot_clear_or_replace_its_cache_entry_ends_at_that_command`
in `crates/kestrike-tools/tests/rust_lane_checker_tools.rs`, hold three
tmpfs rows each, a mount at the entry, below it and below its staging
directory alone, which expect the mount's sentence with the mount and the
tree it names, and one row each that reads the words of the removal with
`--one-file-system` and `--preserve-root=all`. In
`crates/kestrike-tools/src/judge_quint/derive_tests.rs`:
`a_join_s_receipt_names_the_given_run_under_an_environment_of_another_run`
and
`a_judgment_that_held_no_shards_to_a_run_names_the_environment_s_run_under_a_given_one`.
