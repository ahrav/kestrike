The unit tests of `failover` build in a test target of their own,
`failover_unit`, by the form `net_unit` has: `failover/mod.rs` defines a
`unit_test!` ahead of its first `mod` line that hands its tests to
`failover_unit_test!`, the new root `crates/kestrike/src/failover_unit.rs`
keeps that group, and the library's root and `net_unit`'s drop it. Seven
test modules of `failover` define their own `unit_test!` and stay in the
library's target: the five Quint replay modules, whose checks run a test
there by exact name with `--lib`, and `report::sha256_tests` and
`planned::request::tests`, which the `isa-aarch64` lane runs in the one
target its entry names. The workspace lane builds the target in a step of
its own, `build-failover`, under the compiler bound; the lane and the credit
of its receipt hold the target's test process to the bound on a test
process by a row of its own; the ASan lane builds, lists and runs it; and
the mutation runner's default names it. Reason: the compiler of the
library's test target stood at 10,817 MiB of the 11,264 MiB a build step
may hold, on two Cargo jobs, and the bound is the runner service's
memory-high threshold, so the next tests would have stopped the lane. With
the tests of `failover` out, that compiler reads 9,394 MiB and the new
target's 6,078 MiB. `storage` holds more tests and would take 2,210 MiB off
where `failover` takes 1,525 MiB, but Miri and its sweep, Loom,
ThreadSanitizer, litmus, the barrier and tag comparison scans, the hardware
lane and the ISA lanes run its tests in the library's target by name, by
filter or by the executable's symbols, and each would need a second target
that compiles the whole module tree; of the lanes, the workspace lane, the
ASan lane and the mutation runner reach a moved test of `failover`. The
plant runner reaches one by name, the proof of plant r12 in
`failover::reconcile_tests`: a plant's record names the test target of its
proof where that is not the library's, and the runner reruns the proof
there. The
cost is a fourth compile of the module tree, 185 s on two jobs, and that a
record of the `workspace` job that cites a test of `failover_unit` adds the
test's name to the target's entry in `scripts/test-inventory.json`, which
`scripts/test-select-tests.py` holds.
