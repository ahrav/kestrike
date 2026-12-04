The lanes and tools that make a release build of a test target holding the
`kestrike` module tree build it at 16 codegen units, where the release
profile builds one: the `loom` lane and the tag comparison, which build the
library test target, and the `fuzz` and `fuzz-smoke` lanes, which build the
instrumented worker (`LIBRARY_TEST_UNITS` of `scripts/rust-lane.sh`),
`scripts/weaken-orderings.py`, and the `--release` forms of
`scripts/reproduce-test.py` and `scripts/red-green.py`. Each sets
`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` itself, over the count its
environment names, and records the count where its evidence stands: the
loom and fuzz lanes in `pins.txt`, the tag comparison in its build identity,
which its judgment refuses at another count, `weaken-orderings.py` in its
report's pins and commands, `reproduce-test.py` in `artifact.json`, and
`red-green.py` in each leg of its receipt. The loom commands that the
manifests and the models' texts give carry the same variable. Reason: the
library test target holds the crate's module tree and every unit test, and
at one unit its compiler passed 23 GiB on an aarch64 host and did not finish
inside 24 GiB, where at 16 units it peaks near 13 GiB, as it did before the
profile named a count. The worker's target holds the same module tree,
`fuzz-smoke` builds it on a runner whose step ends at 12288 MiB, and no
one-unit build of it was measured, so it keeps the count it had before the
profile named one; the instrumented worker ships nowhere, so the reason for
one unit does not reach it. The cost: the loom models, the tag comparison
and the worker's fuzz targets judge a 16-unit build of test code while a
one-unit build ships. The tag comparison's procedure names the count, and
its confirmation stays with the security and build owner. Tests of
`scripts/test-rust-lane.py` hold the lane script, the judge and the two
tools to one count, every function of the lane script that hands Cargo
`--release` to that count, and every documented loom command to it.
