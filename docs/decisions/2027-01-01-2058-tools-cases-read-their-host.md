# 2027-01-01. Five cases of the tools crate's test target read a fact of their host ahead of their assertions

Five cases of the test target `tools` of `crates/kestrike-tools` took a
fact of their host for granted and failed on right code where it did not
hold: that the tools take the host's `/tmp`, that root owns `/`, and that
the host gives a delegated cgroup. Each now reads its premise first. Where
the premise holds, a case makes every assertion it made before. No tool
changes: the judgment of an owner, its words and its exits stay as they
are.

The case of the delegated cgroup,
`chaos_recorded::whole::the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup`,
is told as not run where, and only where, the map of its test process's
user IDs holds one line that maps one user ID and one of two things
fails: the case's own reading of the scratch root's lineage, which it
makes ahead of the scope and of the scratch root's preparation, or the
opening of the scope. It reads `/proc/self/uid_map` ahead of the scope
and prints one line that opens with `skipped:`, gives the map's line and
the reason, and replays no row. Every other failure of its set-up fails
the case. A scope that opens is replayed whole under every map. Under every
other map a host that gives no delegated cgroup fails the case, as
before, and
`the_delegated_case_fails_on_a_search_path_that_holds_no_systemd_run`
holds both arms. This choice was ruled in the owner's place. Reason: a
map of one user ID is the state in which the case failed on right code.
There an account that the map leaves out reads as another account's, and
the user's service manager was not reached. The map proves neither, so
the line is printed only where one of those two failed as well; the map is a
fact the kernel states, and the rule needs no setting that a lane could
set or forget. A host under another map that lacks a user service manager
still fails, so the recorded whole runs are not lost in silence where
they can run. The lane in which the case has to run to its end is the
`workspace` job's suite.

The two cases of `/tmp` read it by the rule of the tool each starts.
`chaos_receipt_replay::runs::an_unset_or_empty_tmpdir_puts_the_scratch_tree_under_tmp`
reads the resolved directory's owner and mode by the replay's rule for a
scratch parent, and not by the wider rule of the pre-push checks' helper,
which also refuses an id map other than the initial one and walks each
directory on the way: that helper would pass the case over on hosts where
the replay takes `/tmp`. The replay's rule is a function of that owner
and mode alone, so the case holds the replay to it both ways: on a `/tmp`
it has to refuse, to the refusal with its reason, and the case then
prints `skipped: the host's /tmp is not used:` with that reason.
`pre_push_checks::row_place::a_push_that_selects_the_row_with_tmpdir_unset_runs_it_under_the_checkout`
uses the helper of its neighbour in `pre_push_checks::exits`, which says
where the tool is sure to take `/tmp`. The tool judges more than the
helper reads, so the case holds it three ways: it has to take a `/tmp`
the helper passes; it has to refuse a `/tmp` whose owner reads as neither
root nor the test's user, which it refuses under every id map; and
between the two the case follows the tool, and prints the tool's own line
behind the same words where the tool refuses its scratch directory.

The row `build-directory-owned` of
`red_green::rejected::rejected_input_starts_no_worktree_and_no_build`
judges by another user ID with `/` as its temporary directory. Where the
root directory's own status passes `/` for that user ID, the row expects
the refusal of its build directory, as before. Where it does not, as on a
host whose root directory the test's user owns, the row expects the
refusal of `/` by name. The other way, a judging user ID that trusts `/`,
does not exist there: `/` stands in every lineage, only its owner trusts
it, and for that owner the row's build directory is its own. The second
case of that file expects `/` among the reported entries exactly where
that status reports it. Both read the status by the tool's rule for a
directory of a lineage, which has no exemption for the sticky bit.

A search of the target's cases for a further owner or mode of `/`, `/tmp`
or `/home` that a case does not read found one:
`red_green::children::an_unset_or_empty_temporary_directory_is_tmp` read
the mode of `/tmp` and not its owner, and now reads both.

What it costs: a run of the target in which the delegated case prints
its line shows nothing about the recorded whole runs under a
delegated cgroup, and on a host whose `/tmp` the tools refuse the two
cases of `/tmp` show the refusal and not the placement of a scratch tree.
[The CI guide](../agents/ci.md#fast-tier) lists what each case reads and
what it prints.

Limits: the cases were run in a user namespace that maps one user ID
alone, on a host whose root directory the test's user owns. The arm of a
host where root owns `/`, the tools take `/tmp` and a delegated scope
opens was not run for this entry on the host that wrote it.
