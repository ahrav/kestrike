# A refused restart in sequence, and the walk

Outside seat `outside-use-rollout`, bet 6, 23 December 2026, on `main` `af75bd955a63`. The key stands in
`refused-restart-key.md`. This file holds what the key's rows read where a restart is refused run after run,
and the walk of the texts against it. `refused-restart-sequence-rows.tsv` holds each run's summary line.

## The sequence

The case `host::incarnation::tests::refused_sequence` drives the tree's incarnation function over one warm
volume. A run publishes `Starting`, runs the restart, is refused, and ends. The next run starts behind
`Policy::backoff_us` of `host/supervise.rs` with the shipped terms: 1, 2, 4 and then 8 seconds. The tree ships
no unit file for an owner process. The host's agent turns every 250 ms, takes what the status cell holds and
seals a report a period. The crate's reference evaluator judges every report row of the alarm catalog over the
sealed reports. Eight runs a sequence. The sequence time is the span from the agent's take of a run's `Starting`
status to its take of that run's final status.

| Refusal, reached by a run | Sequence time | Report period | Reports | With an entry of the shard | Rows that fire |
| --- | --- | --- | --- | --- | --- |
| `Check::FirstReport`, `Check::Ready` behind a connect that refuses, `Check::Driver` behind a kernel binding, each held | 0 s, 1 s, 2 s, 5 s | 1 s, 5 s, 10 s | 5 to 88 | 0 in each of 36 | `producer-missing` 1; `hold-device` 0 |
| `Check::Bump`, reply lost, held | 0 s | 1 s, 5 s, 10 s | 48, 10, 5 | 47, 9, 4 | `unknown-recovery-write` 1, 1, 1 |
| the same | 1 s | 1 s, 5 s, 10 s | 56, 12, 6 | 47, 10, 4 | `unknown-recovery-write` 8, 2, 2 |
| the same | 2 s | 1 s, 5 s, 10 s | 64, 13, 7 | 47, 6, 6 | `unknown-recovery-write` 8, 6, 1 |
| the same | 5 s | 1 s, 5 s, 10 s | 88, 18, 9 | 47, 9, 5 | `unknown-recovery-write` 8, 6, 2 |
| `Check::NotHolding`, a flip request, parks | one run, 80 s | 1 s | 80 | 0 | `producer-missing` 1 |

`producer-missing` fires once in every sequence. Each row ran with a standby named on another host and with
none, with the same counts.

The store client gives a DynamoDB call one attempt under a deadline of 1 second (`DYNAMODB` in
`crates/kestrike-aws/src/config.rs`; the module text of `storage/store/dynamo.rs`). So a run whose bump loses
its reply to that deadline spends at least 1 second behind its `Starting` status, and the row of 1 s is the
shortest such run.

The host's health bit:

| Refusal | Standby named on another host | No standby named |
| --- | --- | --- |
| held at the first Report | false from the take of the second run's `Starting` status, which carries the label `held`: 46 of 48 reports at 0 s and 1 s | true in every report |
| held behind the lost bump | false from the take of the first held status: 47 of 48 | true in every report |
| parked with a flip request | false from 62 s, past the restart grace of 60 s | true in every report |

## The walk, by what a host seals

The first column is the fifth answer of the key. "Catalog" is the fourth: what would fire if an owner entry
carried the part.

| Rows of the key | A host seals | Catalog | What fires in sequence | Who ends it | The text, and its ending |
| --- | --- | --- | --- | --- | --- |
| `bump/unknown`, 1 | the diagnostic entry, while the latch stands | `unknown-recovery-write` | the page, once a restart | the standby's takeover; no step with none named | RB-unknown-write describes a hold with no rerun: finding 2 |
| `bump/refused.unsent`, 1 | the diagnostic entry | `hold-store` | not run; same builder and latch | the same | RB-blocker's store hold says which hold seals: (a) |
| device checks, 10 | nothing | `hold-device` | `producer-missing` | the same | RB-hold-device D1 is entered by the page and reads the entry; D2 says no entry stands: finding 1 |
| lineage arm's own hold, 5 | nothing | `hold-recorded-holder` | not run | the same | known work of four issues |
| other store holds, 45 | nothing | `hold-store` | not run | the rerun once the store answers; 2 of them park | RB-blocker's store hold says so: (a) |
| unknown class outside the bump, 4 | nothing | `unknown-recovery-write` | not run | the rerun | RB-unknown-write says a coverage hold latches none |
| `unheld`, 1, parks | nothing | `hold-no-holder` | not run | no step | known work of two issues |
| `suffix-only`, 1, parks | nothing | `suffix-only` | not run | no step | RB-blocker X1 reads the entry: finding 3 |
| flip requests, 21, park | nothing | no row | `producer-missing` | no step | an open pull request states it for RB-retirement |
| plain `recorded-holder`, 16 | nothing | no row | not run | the rerun, a takeover or a fresh attach | RB-blocker names a blocker that reads the entry: finding 3 |
| `coverage` with no class, 5 held | nothing | no row | not run | the rerun | RB-blocker's coverage section sends to the escalation |
| `named`, `local`, `coverage`, 10 parks | nothing | no row | not run | no step | "escalate with the entry": finding 3, one line |
| `records`, `fresh`, `reach`, 19, rerun | nothing | no row | not run | the rerun | RB-blocker sends a store outage to RB-store-degraded |
| `deposed`, 2 | nothing | no row | not run | another owner serves | none needed |

Endings by the bet's list: (a) at 46 rows, where the text says what a host seals; (b) and (c) at none; (d) at
the 10 device rows, where two steps of one section give the entry and take it away; (e) at the escalations;
(f), no entry that a host seals, at 139 of the 141 rows; the catalog reads a page at 66 of them.

## Words to the first act for a restart held at a device step

| From | To | Words |
| --- | --- | --- |
| the top of RB-hold-device | step D1's Action, "read the holding host's `entries.recovery.check`" | 1,377 |
| the same | the sentence of D2 "A device hold publishes no held entry" | 4,783 |
| the top of RB-route-telemetry, which `producer-missing` opens | the end of that row | 891 |
| the heading "A held owner on a live host" in RB-blocker | step H1's Action | 195 |
