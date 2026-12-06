The address-sanitized lane (`scripts/rust-lane.sh asan`) holds no constant
for the deadline of its third build step, `build-failover`, which builds
`failover_unit`. It reads the step's minutes from
`verification/asan/measurement.json` ahead of its envelope, by
`python3 scripts/qualified-envelope.py minutes asan build-failover`: four
times the record's field `build_failover_seconds`, the factor every
measured build takes, rounded up to whole minutes. While the record lacks
the field the command refuses, and the lane fails there, before its
envelope and before any build, naming the field. The two build steps the
record holds keep `ASAN_BUILD_MINUTES`, and the envelope and the receipt
bind the build's and the run's deadlines as before. The lane's self-test
reads the third step's minutes by the same rule for the workflow step's
budget, and that case fails while the field is missing. Reason: the record
was taken while the unit tests of `failover` built in the library's target,
so no sanitized build of `failover_unit` stands behind any figure, and the
63 minutes of the measured steps derive from a compile of the whole
library target with those tests in it; the unsanitized `failover_unit`
built in 185 s where the library's target took 817 s. A deadline taken
from the other steps would hold a runner for 63 minutes on a hung build
and raise the step's and the job's limits by a figure with no measure
behind it. A constant in the lane would have needed a number before any
measure, and the one honest number was none. The lane therefore did not
run between the join and its measure, and the self-test's failing case
kept that state from passing for a finished one. The measure is in the
record: on 5 December 2026 the lane's three build commands, in the lane's
order from an empty target directory on an x86-64 host with the portable
sanitized install at two Cargo jobs, read 935 s, 818 s and 312 s, beside a
Quint run on the host's other cores (load 9.7 at the start), so
`build_failover_seconds` is 312 and the step has 21 minutes. The 312 s are
of a build behind the two steps that built the standard library,
`spdk-sys` and every dependency in the same directory; they are the
step's figure in this lane and no figure for a build of `failover_unit`
from an empty directory, which a job that built that target alone would
need measured. The record sets the workflow step's and the job's minutes
by the self-test's arithmetic: the six deadlines sum to 270 minutes, the
step holds 275 and the job 295. The third build stays in the `asan` job at
those minutes, 21 more of limit than the job held for two builds. The rule,
which `docs/agents/ci.md` states: a build step stays in the job while each
of the lane's deadlines is its factor times a measured figure and the job's
limit holds their sum with its margins, and a build moves to a job of its
own only with that job's own measure, a sanitized build of its target from
an empty directory and a run of its tests alone. A job that built
`failover_unit` alone would build the standard library, `spdk-sys` and
every dependency again on each scheduled run, would need a receipt path of
its own, and would stand on no figure the record holds; staying costs 21
minutes of an advisory job's limit and about five of its run.
