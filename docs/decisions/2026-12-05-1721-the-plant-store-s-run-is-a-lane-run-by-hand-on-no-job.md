The whole-store run of `scripts/plant-runner.py` is the lane `plants` of
`scripts/rust-lane.sh`, run by hand: on the lead's word and for each
change that `rust-lane.sh plants-due` names. An author runs that command
for a change of a plant, of a file a plant's record names, of a file under
`crates/kestrike/src/`, of the runner, of a script it loads or copies,
or of one of its self-tests. No workflow job and no hook
runs the lane, and `docs/agents/simulation.md` says so. This entry corrects
`docs/decisions/2026-12-05-1601-a-stored-plant-that-does-not-apply-fails-the-red-green-self-test.md`
where that entry says of the plant runner that "no lane or job runs it": a
lane runs it, by hand, and no job does. The rest of that entry stands. The
lane judges
the score against Git and the store and credits no record of
`verification/obligations.json`; a plant missed with the cause its record
declares keeps it green. The selection rule is a command of the lane and
not a row of the test inventory or a check of the pre-push hook.
Reason: the self-test that keeps a stored patch applying reads no proof,
so only the runner's own run shows a proof still red on its plant, and
nothing gave that run. The run builds the library's tests twice and an
archive for each plant, a long test by the lane admission rule, so it
enters no pull-request or push path, and a nightly job is a workflow
change the owner merges in a pull request of its own. The test inventory
credits a run against declared tests and states no rule from changed
files to a lane, and the pre-push hook runs short checks in a worktree of
the pushed tip, so neither is the place for a rule that asks for a long
run; as a command with self-test cases the rule is still checked code,
which a sentence of the guide alone would not be. A miss stays green
because the store declares it with its cause: the lane exists to show
each plant applied and each proof live, and a sweep's miss is one sample
of one archive's seeds.
