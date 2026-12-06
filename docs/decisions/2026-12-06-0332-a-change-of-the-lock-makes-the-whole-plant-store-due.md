A change of the `Cargo.lock` at the checkout's top makes the whole plant
store due: `rust-lane.sh plants-due` prints the lane's whole-store run for
it, and the trigger sentence of `AGENTS.md` names the lock. This entry adds
the lock to the list of
`docs/decisions/2026-12-05-1721-the-plant-store-s-run-is-a-lane-run-by-hand-on-no-job.md`,
which names the changes an author runs that command for; the rest of that
entry stands. The lock stands in a list of its own beside the runner's files
(`PLANTS_STORE_FILES` of `scripts/rust-lane.sh`), and `PLANTS_RUNNER_FILES`
stays the runner, the scripts it loads or copies and their self-tests.
Reason: every tree the runner reruns a proof or builds an archive in is a
worktree of the head, which tracks the lock, and the runner gives no
verdict in a tree that holds another lock than the checkout's. So a change
of the lock alone changes the dependencies each plant's proof and archive
build with, no plant's record names the lock, and the command read
`not due` for it. A proof that no longer fails on its
plant under the new resolution shows in the lane's run and nowhere else.
The rule reads the file whole and no build graph, so the whole-store run,
52 minutes on 8 processors by the lane's figure, falls on every pull request
that changes a line of the lock. That is a change of a locked version,
which is a pull request of its own by `AGENTS.md`, and it is each ordinary
pull request whose change of a manifest commits the lock lines that follow
from it: a dependency of any crate of the workspace added or removed, and a
crate of the workspace added, removed, renamed or given another version. A
lock line of a package outside the builds of `kestrike` and
`campaign` changes no plant's build and makes the store due all the same.
The root `Cargo.toml`, `.cargo/config.toml` and the manifest and build
script of `kestrike` reach every plant's build in the same way, as files
of the head's tree that no plant's record names, and they stay outside the
list. That is a limit of the rule and rests on no difference between those
four and the lock: a change of one of them alone reads `not due`, and a proof it
keeps from failing on its plant shows in the next run of the store. The
limit is taken for the run's cost. Of the commits of `main` at
`16074fac14ad`, 11 change the lock and 60 change one of the four and not the
lock, so a list that held the four would make the store due, and ask for
the 52-minute run by hand, for 71 of those commits where this one does for
11. The lock is no file of the runner: a rule keyed to
the runner's files, as the guide's rule for the runner's self-test is, has
nothing to read in a change of dependencies, so the two lists stay apart.
