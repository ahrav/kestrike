# 2027-01-01. This build writes report schema 17, one release behind the build that first read it; the gauge `detector.declared` samples the two numbers that the declared brake compares, and the row `declared-brake` pages

`SCHEMA` is 17 and `READS` (9, 17) in `crates/kestrike/src/failover/report.rs`.
The build before this one reads the same range and writes schema 16
([Report schema 17 moves the readers first](2027-01-01-0033-report-schema-17-readers-first.md)),
so the deploy gate admits the two beside each other in both orders and
refuses `incompatible` this build beside one whose reader ends at schema 16.
The link between an owner process and its host's agent stays at version 17:
an entry is the same under both schemas.

The gauge. A host's agent states `detector.declared` in each report that it
seals. `used` is the count that DECLARED-BRAKE compares at that host's
detector: the peers whose declaration stands there, and one more where the
host itself reads unhealthy, cut at `limit`. `limit` is the detector's
`self_suspect`, 3 for a host agent (`SELF_SUSPECT` in
`crates/kestrike/src/host/agent.rs`). One function gives the two numbers to
the brake and to the gauge (`Watch::standing` in
`crates/kestrike/src/failover/detect/host.rs`), so `used` equal to `limit`
reads that the brake's comparison held when the agent sampled it: a judgment
of a declared suspicion at that count reads it gray. It does not read that
the detector judged a suspicion at the seal or that a nomination was
declined, it names no declaring host, and a count above the limit reads as
the limit. A report of schemas 9 to 16 holds no gauge, and a producer that
states none seals it unavailable; neither reads as a count of 0.

The row. `declared-brake` of the alarm catalog fires on a report whose
`detector.declared` reads full, once for a run of such reports of one boot of
a host, and stays quiet on an unavailable and on an absent gauge. Its
severity is `page`, its route `recovery` and its runbook `RB-blocker`, whose
step H1 states the read. The row holds no number of its own: the comparison
is the brake's.

Reason: with three declared peers a report read 0 suspected and no dwell, as
it does with none, so no field and no row showed that a standby's detector
reached the brake threshold for nominations on declared evidence. The row
pages because a declared suspicion at that threshold needs votes from two
observer classes, and the production probes supply one. A full count does
not bar an attempt at a takeover: `Takeover::nominated` in
`crates/kestrike/src/failover/takeover.rs` admits a witness of the shard that
was minted earlier while it is unexpired, and at a fence mark that stands
recovery builds a witness from the record that shows the owner deposed,
whose expiry `Takeover::at_mark` does not check. Neither reads the count. So
the page does not say when service comes back. The gauge is a figure for an
operator. No recovery, no nomination and no plan reads it, and no reading of
it allows an act.

Replaces, for the report's schema alone, the opening of the entry of
2026-12-30 in [Decisions](../DECISIONS.md) that reads "This build writes
report schema 16 and link version 17": this build writes schema 17. The
link's version stands. The rest of that entry stands as a record of its day
and not as a description of this build: its sentence that no producer states
`unanswered` holds no more, since the serving duties state that count
(`Duties::observed` in `crates/kestrike/src/host/duties_status.rs`).

Limits: the cases behind this decision are simulation results over a bounded
fleet, six hosts with three declarations at one observer, and detector
fixtures. A full count is a sample at the seal. The report holds no count of
the nominations that the brake withheld.
