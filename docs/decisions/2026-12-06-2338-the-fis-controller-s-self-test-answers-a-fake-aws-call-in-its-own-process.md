An episode of `scripts/test-fis-controller.py` that states the controller's
logic runs the controller in the test's own process: `run_episode` loads
`scripts/fis-controller.py` from its file, calls its `main` on the episode's
arguments and gives the module a `subprocess` that answers a call of the fake
AWS in that process, from the fake's own program text, with the reply, the
exit status, the call's environment and the call's limit as a process gives
them. The script is not changed, and the fake case stays the controller's
real child, which it spawns, waits for, terminates and kills. A case whose
subject is a process keeps it and says so in one line: the eight that send
the controller a signal, the two that read a fake AWS call killed at its
limit, and the two that plant an `--aws` command of their own. Every episode
asserts that no call of the fake AWS was answered by another process. A
plan's count that stands for every listing of an episode is `EVERY`, a count
no window holds, where it was 1000: with an answer that takes no time the
62 s of a deleted template's listing hold 1,240 polls. The three episodes
that wait that listing out, since no answer ends it, name a 2 s call
allowance and wait 4 s; an answer in the test's own process takes no part
of an allowance, so a short one cuts no call. An episode's end leaves the
test runner what a controller's exit leaves its parent: the runner's signal
handlers, its signal mask and the host reservation are given back, a timer
the runner armed is armed again with the seconds it has left, and a
`SIGTERM` or `SIGINT` the controller took as its episode's interruption is
raised again for the runner once the episode has ended with its receipt.
This entry corrects two sentences of the entry
`docs/decisions/2026-12-06-1800-the-fis-controller-s-self-test-ends-a-window-that-is-meant-to-pass-at-a-request-its-episode-names.md`.
That entry says an episode whose plan names `clock_skips` runs under the
launcher `CLOCKED`: six of its seven cases run their episodes through
`run_episode`, so in the test's own process, where the module's `time` is a
`SkippedClock`, the host's clock plus the seconds the fake AWS wrote into
the file `clock-skips`, and `CLOCKED` stays for the one case that sends a
signal to a controller process under a skip. That entry says an episode with
no `clock_skips` runs the script itself: no episode through `run_episode`
runs the script as a process, with a skip or with none, and a case that
keeps the controller's process runs the script itself where its plan names
no skip. Reason: a fake AWS
call was one Python process, an episode's 2 s effect window holds one to
five of them, and on a loaded host a call took long enough that another
handful of such episodes read red by the window in each run while the
controller did what each case states; an answer in the test's own process
leaves no process start inside a window, and the file takes fewer seconds.
The limit: an episode still reads its fake case's observations, which a
real child writes, inside the window it keeps, and a case that keeps its
processes can still read red by a window on a loaded host.
