`admit --base` of `scripts/verify-receipts.py` lists the merge base with
`--full-tree`, and `GIT_WORK_TREE` stays outside `GIT_PLACES`, the variables
that `git_read` removes. Reason: under a work tree above the checkout Git
read the two pathspecs of the listing below the checkout's place in that
work tree, listed nothing and exited 0, so the command admitted a changed
`invariant` with no row. A work tree is named by the caller's
`GIT_WORK_TREE` and by the repository's `core.worktree` alike. Removing the
variable cures the first alone and `--full-tree` cures both, so it is the
one mechanism. `GIT_PLACES` holds the variables that name another
repository, and a work tree names none: each call of `git_read` names a
commit or a path from the root of a commit's tree and reads no work tree,
so the variable changes no answer. A value that names no directory stops
Git, and the command then crashes and admits nothing, as it does for such a
`core.worktree`, which no change of the environment reaches. The case
`test_the_base_is_read_from_the_checkouts_own_repository_whatever_repository_the_caller_names`
of `scripts/test-verify-receipts.py` holds the three names by its equality
on `GIT_PLACES`.
