The Kani lane runs its `scheduled` profile at four workers, where it ran at
three, or at `CARGO_BUILD_JOBS` where that is lower; `pr` stays at two. The
other options were to leave three and to raise the count past four with a
higher `CARGO_BUILD_JOBS` for the job. Reason: the scheduled run sits at its
total on the runner class, and a worker count is the one cure that shortens
the run and not only lengthens its limit. Four is what a runner service
gives: its quota is four CPUs and a worker is one single-threaded CBMC
process, so a fifth worker shares a CPU, and the workflow's bound for a job
is four. Memory allows it since the profile runs in batches: each proof the
declaration weighs runs in a batch of its own, where a second worker has no
harness to take, so the profile's peak, one of those proofs, is the same at
any count, and the batches of several harnesses hold the proofs of weight 1,
which under a runner service's limits on an aarch64 host, an m8g.2xlarge,
peaked at 3.25 GiB at the most at four workers, one reading a batch, with
no memory-high event; the threshold is 11 GiB. `docs/agents/ci.md` holds
the figures. No run on the x86-64 runner has measured the profile at four
workers. The scheduled total stays twice the measure of runs at three
workers until a scheduled run at four states its own.
