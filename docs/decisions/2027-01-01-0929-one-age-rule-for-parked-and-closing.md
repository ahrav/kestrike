# 2027-01-01. The host agent holds every parked or closing status to one age rule, whatever its refusal

This replaces two parts of the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "A restart that refuses
`Check::Unheld` parks": the words "and the host agent reads it as silent once
its last receipt is older than the restart grace", and the sentence that opens
"`Agent::healthy` of `crates/kestrike/src/host/agent.rs` keeps every other".

`Agent::healthy` leaves a `Parked` or `Closing` row out of the silence rule
while the row's own receipt is at most `STALE_US`, 3 s, old, whatever its
refusal. Past that age the row's silence counts from the clock of every other
row, `Received::since`. A parked status that renewed the clock reads silent
once more than `RESTART_GRACE_US`, 60 s, have passed behind its receipt. One
that did not renew it reads silent as soon as the clock is older than that,
which can be right past the 3 s. The source has no `Agent::unheld_park`.

This file changes no other words of that entry. Its reason holds for the role
and not for the whole host: a parked status that never aged would keep its role
from turning the health bit false behind a stopped process, and another role of
the host can still turn it. No code changes.
