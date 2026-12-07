`scripts/hardware-lane.py` states the seconds a close can take behind a
case's grace in a lane that runs with a controller once, as
`CLOSE_SECONDS`: the stop proof (10 s), the controller's window (30 s) and
the kill of an acknowledged containment (20 s), 60 s. `role_seconds`
charges that figure, and the pin of the hardware job's kill-after in
`scripts/test-rust-lane.py` reads it. `role_seconds` charged 50 s (the stop
proof twice and the controller's window), so a sweep now counts 10 s more a
case against its budget. `close_seconds` of `scripts/fis-controller.py`
keeps its charge, the stop proof and the controller's window, 40 s, and
with it every FIS bound and `FIS_LEAST_BUDGET_SECONDS` of
`scripts/rust-lane.sh` stand as they were. No workflow line moves. Reason:
a supervisor that a bound's holder kills inside its close leaves the case
group's custody unknown where the lane would have written it, so a bound is
at least what its lane's path can take. The cure of the sweep's bound is in
the bound and not in the path because no cut of the path reaches 50 s
without taking away the kill's two waits for the leader or the stop proof
that `hold` repeats, and each of those stands on a recorded reason. The FIS
bound stays because the FIS controller starts its lane with no
`--controller` and the lane's `run` takes a controller from no other place,
so `Lane.contain` answers `no controller` at once, the close of that lane
is the stop proof and the proof `hold` repeats, 20 s, and the 40 s cover
it. Charging that lane the 60 s would put the FIS cleanup bound under a
60 s effect timeout and 60 s AWS calls at the step's kill-after of 900 s to
the second and refuse a contract with an effect timeout of 61 to 64 s, for
a path no FIS lane can take. One name holds the sum so that a later wait in
the path moves the sweep's bound and the job's pin together. A case of the
lane's self-test holds each end of a close against the bound of the lane
that can take it, and a case of the FIS controller's self-test holds the
command the controller starts to no `--controller`, so a change that names
that lane a controller fails there and moves the charge.
