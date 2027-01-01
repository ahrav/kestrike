# 2026-12-31. Four shipped calls stand in one statement that every build compiles

Each call below stands in one statement that a shipped build compiles. The
statement stands in the function's own block and bears no attribute, no `cfg` or
`cfg_attr` stands ahead of the function or of a block around it, and what a test
plants stands beside it in a block of test builds, which may make the call as
well:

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
where a call that a shipped build compiles stands in an inner block of the
function or in a statement that bears an attribute, where a `cfg` or a
`cfg_attr` stands ahead of the function or of a block around it, where a second
function of the file bears the name, and where the function or its call is not
found in what a shipped build compiles. Any attribute on the statement is
refused, `#[cfg(unix)]` among them: a `cfg_attr`, or several conditions
together, can leave the call out of every test build, and no row needs one. It
does not read an inner attribute or a `cfg` on a declaration that loads the file,
and of a statement other than the call it sees a direct `cfg` and no `cfg_attr`.
It judges no other function: it prints the count of such ranges in each file that
holds one. The
crate holds many of them, most of them items and bindings, and a rule for all
would ask a reason for each. A shipped call that no test build compiles is
brought to this form and gets a row when it is found.
