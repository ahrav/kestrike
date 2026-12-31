# 2026-12-30. A lab build reads the host's verified assignment under no owner lock

A lab build reads a host's verified assignment under no owner lock, through
`lab_unlocked_assignment` of `crates/kestrike/src/bind/authority.rs`, which
runs the checks and the reads of the lock's own read: the bodies of
`OwnerLock::check_authority_directory` and `OwnerLock::assignment` stand in two
functions, `checked_directory` and `assignment_in`, that both callers share.

The read is sound with no lock because the assignment's tag verifies under the
host key read beside it, `init` alone writes the two files, under the owner
lock and each only where absent, and `reset` keeps both; a read that meets an
`init` between its two files is refused. It returns the verified assignment
alone, compiles under the lab cfg alone and has its row in the source rule.

Reason: its one caller is the lab command `nominate`, which runs beside an
owner that holds the lock for its whole run.

This replaces no decision: the lock's own read stands as it was.
