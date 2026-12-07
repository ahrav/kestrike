The lane `plants` of `scripts/rust-lane.sh` runs in CI in the job `plants`
of `.github/workflows/agent-checks.yml`: over the whole store, on the
schedule and on dispatch, behind `preflight` and `workspace` and outside
`rust-gate`. The job's `Plant store` step names two Cargo jobs, and a
failed run uploads the runner's logs from its work directory. The job
`plant-runner` runs `scripts/test-plant-runner.py` on the same events,
behind `workspace` and outside `rust-gate`, and no job runs that self-test
on a pull request or on a push. This entry corrects
`docs/decisions/2026-12-05-1721-the-plant-store-s-run-is-a-lane-run-by-hand-on-no-job.md`
where that entry says that no workflow job runs the lane: a job runs it at
night and on dispatch, and none on a pull request or on a push, where an
author still runs the lane command that `rust-lane.sh plants-due` prints.
The rest of that entry stands.
Reason: that entry left the nightly job to a workflow change the owner
merges, and this is that change. The run is a long test by the lane
admission rule, 52 minutes for nine plants on a worker of 8 processors, so
it stays off the pull-request and push paths and outside the gate, where a
red run holds back no other lane. Two Cargo jobs are
the count at which the workspace job builds the `kestrike` library test
target on the same runner class, the target a proof's rerun builds, and no
run of the lane on that class has measured four. The runner's work
directory lies in the runner's temporary directory, which goes with the
job, and the runner's reasons name logs there, so a red run keeps them. The
self-test took 1 minute 51 seconds on an aarch64 host of 8 processors and
has no measured time on a runner; the three newest green runs of
`comment-policy` took 25 minutes 51 seconds to 26 minutes 23 seconds of
that job's 30, and the lane admission rule puts nothing long on a
pull-request or push path without the owner's approval, which no record
holds for this self-test. So it runs at night in a job of its own, as the
FIS controller suite does, and an author runs it before a push as
`docs/agents/simulation.md` says.
