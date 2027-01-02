# 2027-01-01. Five cases of the tools crate's test target read a directory of their host ahead of their assertions

Five cases of the test target `tools` of `crates/kestrike-tools` took a
fact of their host for granted and failed on right code where it did not
hold: that the tools take the host's `/tmp`, and that root owns `/`. Each
now reads the directory first and expects a tool's refusal only where the
directory's own status makes that refusal certain by the tool's rule. On
every other host a case asks all that it asked before. No case prints a
line in the place of its assertions, and none passes without them. No tool
changes: the judgment of an owner, its words and its exits stay as they
are.

The case of the delegated cgroup,
`chaos_recorded::whole::the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup`,
is not among the five and stays as it was: it fails where no delegated
scope opens, under every map of user IDs. An earlier form of this change
let it pass with a printed line in a user namespace that maps one user ID.
That form is withdrawn. Reason: the `workspace` job credits this case by
the test harness's `ok`, which a printed line does not change, so a pass
would have meant the recorded whole runs in one place and nothing in
another. A pass of the case means that every recorded row was replayed
under a delegated cgroup. On a host that gives no delegated scope, a
worker in a user namespace of one user ID among them, the case fails and
nothing was replayed.

The two cases of `/tmp` read the resolved directory by the rule of the
tool each starts.
`chaos_receipt_replay::runs::an_unset_or_empty_tmpdir_puts_the_scratch_tree_under_tmp`
reads its owner and mode by the replay's rule for a scratch parent.
`pre_push_checks::row_place::a_push_that_selects_the_row_with_tmpdir_unset_runs_it_under_the_checkout`
reads its owner by the one test of the pre-push checks whose line the
directory's status settles under every map of user IDs. Where neither
root nor the test's user owns `/tmp`, each case holds its tool to the
refusal: the whole line, with the owner it found where the line names one,
nothing on standard output, and no work begun. The first case does the
same where the group or other users can write `/tmp` and it has no sticky
bit. The second does not: the pre-push checks refuse such a `/tmp` by its
mode or, under a map in which they do not take its owner for root's or
the user's, by its owner, and the status does not say which. The first
reads a mark that the starter and the judge's stand-in each write as
their first act, and looks into `/tmp` for a scratch tree of the test's
user that did not stand there ahead of the round; where `/tmp` does not
list, that one look is not made. The second reads the execution logs,
the checkout and the list of worktrees as they stood ahead of the push.
On every other `/tmp` the cases ask for
the scratch tree's and the row's placement, as before. Where a tool
refuses `/tmp` for a reason the case does not read, as a mount on the way,
the case fails, as before. The second case does not use
the helper of its neighbour in `pre_push_checks::exits`, which makes a
directory in `/tmp` to learn whether the tool takes it: a tool that
wrongly refused a sound `/tmp` would have answered for its own case.

The cases of `red-green` read each directory of the resolved temporary
directory's path, and the Cargo and rustup configuration entries in them,
by that tool's rule, which reports a directory its group or other users
can write also where it is sticky. Where the reading finds a path, the run
has to end at the rejection by the temporary directory; the line's list
has to open with the found directories and hold each found entry as a
whole member. `red_green::rejected::rejected_input_starts_no_worktree_and_no_build`
judges by another user ID with `/` as its temporary directory. Where
nothing is found, its row `build-directory-owned` expects the refusal of
the build directory, as before. Where a path is found, as on a host whose
root directory the test's user owns, no user ID reaches the refusal of the
test's own build directory: `/` stands in every lineage, only its owner
trusts it, and for that owner the build directory is its own. The row then
has the name `temporary-directory-reported-ahead-of-the-build`, which says
what it holds. Run as root, the case has neither row, as before: root's
directories pass whatever user ID judges them. The second case of that
file expects `/` among the reported paths exactly where the reading finds
it.
`red_green::children::an_unset_or_empty_temporary_directory_is_tmp` read
the mode of `/tmp` and not its owner, and now reads the path as the row
does.

A case that stands in an arm of a refusal fails where
`KESTRIKE_REQUIRE_BODY` is set, the case of
`red_green::children` among them: its body cannot run on that host, so a
rerun that asks for the body gets no verdict from it.

What it costs: on a host whose `/tmp` the tools refuse, the two cases of
`/tmp` show the refusal and not the placement of a scratch tree, and on a
host whose root directory the test's user owns no case shows the refusal
of a build directory of another user. [The CI guide](../agents/ci.md#fast-tier)
names the five cases.

Limits: the cases were run in a user namespace that maps one user ID
alone, on a host whose root directory the test's user owns and whose
`/tmp` reads as another account's. There the delegated case fails, as it
did before this change. The arm of a host where root owns `/` and the
tools take `/tmp` was not run for this entry on the host that wrote it.
