# 2026-12-30. `start` ends at status 0 on a newest child that waits

`kestrike-owner start` ends at status 0 on a newest child that waits: one with
no end whose last status line is of the phase `Standby` and whose process runs,
and it prints `start volume=V incarnation=N standby_us=T` (`waiting` in
`crates/kestrike-aws/src/bin/kestrike-owner/exercise.rs`). The line shows no
role: the supervisor's record keeps a phase and no role, and a host the records
name in no role waits at the same phase. The reader of an owner host's `start`
holds that host to `serving_us`.

Reason: a standby's host of a lab pair is started by the same word as an
owner's, and its child serves nothing until a takeover, so a `start` that
waited for a child that serves would not end there.

This replaces no decision.
