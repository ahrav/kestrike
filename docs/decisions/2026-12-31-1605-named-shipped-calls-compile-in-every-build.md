# 2026-12-31. Four shipped calls stand in one statement that every build compiles

Each call below stands in one statement with no `cfg` attribute, and what a
test plants stands in a block of test builds beside it:

| Function | File under `crates/kestrike/src/` | Call |
| --- | --- | --- |
| `Restart::run` | `failover/restart.rs` | `device.start()` |
| `Duties::withdraw_for_transfer` | `host/duties_roll.rs` | `self.lane.submit(job)` |
| `wait` | `bind/tool.rs` | `exited(child, descriptor, block)` |
| `Soak::invalidate` | `soak/mod.rs` | `budget()` |

Reason: a statement under `#[cfg(not(test))]` beside a twin of test builds is
compiled by no test build, so a change of the shipped statement alone failed no
case of those builds.

The table `CALLS` of `crates/kestrike/src/sim/shipped_guard_tests.rs` holds the
four rows. Its case fails where a range under a `cfg` that is false in every
test build stands in a named function, a range that makes no call included,
where a block that bears an attribute holds the call inside its function, and
where the function or its call is not found in what a shipped build compiles. It
judges no other function: it prints the count of such ranges in each file. The
crate holds many of them, most of them items and bindings, and a rule for all
would ask a reason for each. A shipped call that no test build compiles is
brought to this form and gets a row when it is found.
