# 2027-01-02. A user namespace that the host refuses fails the case, and a refused mount alone is said as not run

A case of the kernel crate that runs its body in a forked copy inside a
user namespace of its own fails where the host refuses that namespace,
the write of its ID maps, or a `chroot` in it. The helpers that run the
copy, `in_a_copy` and `in_a_copy_by` of
`crates/kestrike/src/bind/configfs_pin_tests.rs`, end in `exit_code`,
which panics for the copy's exit codes 3, 4 and 5 with the words of what
was refused:

- `unshare(CLONE_NEWUSER) refused on this host`;
- `the writes of setgroups, uid_map and gid_map were refused`;
- `chroot refused in the user namespace`.

`own_user_namespace` of that file answers the first two codes, and a
copy hands them on as its exit code. No case keeps a code of its own for
one of the three. A case says `not run`, through `not_run` of
`crates/kestrike/src/bind/fixture.rs`, for a mount that the namespace
refuses and for a `/dev/fuse` it cannot open, exactly where it said so
before this decision.

Reason: every other case that takes the helpers handed the refusal on
and failed by the helper's words, and those cases run in every lane and
pass there. So each host of the checks makes the namespace, writes the
maps and grants the `chroot`. Eleven cases turned the refusal into a code
of their own and said `not run`. On a host that stopped granting one of
the three, those eleven would pass without their bodies while their
neighbours failed, and the lane's run outside the hold, which sets
`KESTRIKE_REQUIRE_BODY`, would fail only the ones its list names. A case
that fails wherever the host refuses what every host of the checks
grants hides nothing from a run that sets no variable.

## What each case does now

The eleven cases:

- four of `bind/authority_mounts_tests.rs`, whose copies enter the
  namespace in `entered` and in `dropped_over_a_bind`;
- `a_path_write_unlinks_an_empty_stage_only_where_the_listing_shows_its_exact_name`
  of `bind/equated_names_tests.rs`;
- five of `bind/fuse_base_tests.rs`, whose copies enter it in `rooted`:
  the four that mount a FUSE file system and
  `a_level_bound_onto_itself_directly_below_a_sticky_directory_is_refused_by_the_kernel_s_mount_ids`;
- `a_cover_detached_between_the_pin_and_the_table_s_read_is_refused` of
  `bind/shown_ids_tests.rs`.

For a refused user namespace or a refused write of the ID maps each of
them fails with the helper's words, with `KESTRIKE_REQUIRE_BODY` set and
without it. The five of `fuse_base_tests.rs` also said `not run` for a
refused `chroot`, by a code of their own; they hand on the helper's code
and fail by its third sentence. For a refused mount each of the eleven
says `not run` and fails under the variable with the premise it names.

`a_start_takes_one_inode_on_two_mounts_for_two_directories` of
`native/hosted_tests/two_mounts.rs` kept an arm that read four codes as
`not run`. The helper answered three of them ahead of it, so the case
failed for those three and fails for them now. The arm reads the refused
mount alone, and its sentence names the bind mount alone.

The comments of the two cases of
`storage/device/spdk/hardware_tests/batch/given_tests.rs` said that a
refused user namespace fails the case at its last arm. They state the
helper's panic, which comes ahead of that arm.

Three cases forked their copy by themselves and panicked for the refused
namespace with the helper's words.
`a_planted_host_at_the_root_directory_runs_the_mount_ties` of
`bind/held_sysfs_tests.rs` read the helper's three codes with the
helper's three sentences and takes `in_a_copy`. Two stay apart, each
with its reason beside its fork: in `bind/eni_thread_view_tests.rs` and
in `bind/identity_thread_view_tests.rs` the copy's exit code 5 names a
refusal on a thread, which the helper would say as a refused `chroot`.

One case still reads a refused namespace as not run.
`a_walk_from_a_thread_that_cannot_trace_every_process_has_no_answer` of
`bind/walk_thread_capability_tests.rs` forks its copy by itself, takes
neither helper, and says `not run` where the host refuses the user, PID
and mount namespaces of that copy. This decision leaves it as it is.

`a_copy_that_ends_at_a_refusal_of_the_host_fails_its_caller_with_the_words_of_the_refusal`
of `configfs_pin_tests.rs` holds the road on every host: a copy that
exits 3, 4 or 5 fails its caller through either helper with the sentence
of that code.

## Two standing texts say less

This decision asks more than two texts, which it quotes.

[The CI guide](../agents/ci.md), on the four FUSE cases of
`bind::fuse_base_tests` and the case of `bind::equated_names_tests`:

> On a host that lacks one of
> these, each case that needs it takes
> its `not run` path, which fails the case under
> `KESTRIKE_REQUIRE_BODY` with the premise it names, and the lane fails.

"One of these" is a user and mount namespace that the lane's user can
make, a `/dev/fuse` it opens, a kernel that mounts FUSE there, a tmpfs
mount, a recursive bind of `/proc` and `chroot`. For the namespace and
for `chroot` the five cases fail in every run by the helper's words. For
the others the sentence holds. The guide's paragraph gets a sentence
behind that one in the same change.

The entry of 2026-12-22 in [Decisions](../DECISIONS.md) that opens "The
state directory's two authority checks refuse a directory on tmpfs or
ramfs", on the cases of `bind/authority_mounts_tests.rs`:

> Where the host refuses the user namespace, the mount namespace or a mount in them, or the scratch root stands on a `tmpfs`, a case reports that it did not run and passes, except in the lane's run outside the hold, which sets `KESTRIKE_REQUIRE_BODY` and fails such a case.

From this decision on, a case of that file fails in every run where the
host refuses the user namespace or the mount namespace, which one call
of `unshare` makes. It reports that it did not run for a refused mount
in them and for a scratch root on a `tmpfs`, as the entry says. The
entry keeps its words.

## The case of an entry of another user

`an_entry_of_another_user_moves_with_its_user_read_where_the_host_can_make_one`
of `bind/aside_tests.rs` gives a staging entry to the user one ID above
its own with `chown`, and then holds that a move-aside run moves the
entry with its user read and names that user in its line. Its premise is
two user IDs that the host maps and a user that may give a file to the
second, which takes `CAP_CHOWN`. The checks run the library's cases as a
user without that capability. There the case says `not run` through the
fixture and passes, and the lane's list of cases does not name it, so no
run sets `KESTRIKE_REQUIRE_BODY` for it. No check runs its body.

The case stays as it is, and [the CI guide](../agents/ci.md) names it
beside the other cases whose body no check runs, with its premise, so
that a green lane is not read as a run of it.

Two other roads were read and not taken.

- A second user made without root. A user namespace that an unprivileged
  process makes maps its own user alone, and `chown` to a user that the
  namespace does not map fails. A second mapped user takes the host's
  `newuidmap` and a range in its table of subordinate IDs. The host on
  which this change ran its cases was read by its files: the table gives
  the test's user a range and the helper carries its file capability,
  but the process runs with the no-new-privileges flag in a user
  namespace that maps one ID, so the helper gains nothing there and the
  range is not mapped. The reading shows no road that every host of the
  checks has.
- A check that runs the case with the capability. It takes a change to a
  workflow or to the lane script, which the rule for frozen paths
  governs. This decision makes none.
