# 2027-01-01. A parked or closing row is exempt from silence for 3 s behind its receipt

`Agent::healthy` exempts a `Parked` or `Closing` row from silence for 3 s behind its receipt alone (`STALE_US`, HOST-HEALTH in `crates/kestrike/src/host/agent.rs`). This replaces the sentence on the host's health in the entry of 2026-12-26 in [Decisions](../DECISIONS.md) that opens "A restart that refuses `Check::Unheld` parks on a status". The tree holds no `Agent::unheld_park`.

Past 3 s the row is silent once more than the restart grace, 60 s, has passed since `Received::since`: the last renewal, or the first start that served nothing where `Agent::count` has turned.

Reason: a park that publishes keeps its host healthy and pages `hold-no-holder`, and a park that stopped must not hold back the named standby's takeover.
