# The key of a refused restart

Outside seat `outside-use-rollout`, bet 6. Made at 01:57Z on 23 December 2026 from the code at `main`
`af75bd955a63`, ahead of the reading of `RB-hold-device.md`, `RB-orphan-cleanup.md` and `RB-route-device.md`.

## What a row is

One refusal of the same-host restart (`crates/kestrike/src/failover/restart.rs`): a `Check` with the flip request
and the recovery hint that `restart::disposition` gives it. The case
`host::refused_restart_key_tests::each_restart_refusal_reads_its_part_its_exit_and_the_status_it_hands_over`
builds 141 rows and records five answers of the code for each. `refused-restart-key-rows.tsv` holds them.

1. `kind`, `check`, `next`, `store`: the recovery part a report reads, from `RecoveryStatus` over
   `RecoveryRefusal::from`.
2. `exit`, `parks`: the exit `host::recover::restart_exit` gives the incarnation, and `Exit::parks`.
3. `ended`: the label of that exit in a report entry.
4. `catalog`: each report row of `alarms.json` that fires on the base owner entry carrying the part, held one
   report longer than the longest window, by the crate's reference evaluator.
5. `handed`, `handed-rows`: whether `host::recover::held_status` builds a final status for the end, and each
   report row that fires on the entry of the status it builds.

Answer 4 is what the catalog reads of a part that reached a report. Answer 5 is what the incarnation hands its
host's agent: `incarnation::begin` hands over `held_status` or, for a fresh acquisition, `fresh_rerun_status`,
and nothing else for an end ahead of a tenure.

## Every row is constructed

The case builds each `Check`. It runs no restart. All 23 top-level variants of `restart::Check`, the six steps of
the lineage arm and the eight values of `Local` are named in the restart's own case files (`restart_tests.rs`,
`restart_lineage_tests.rs`, `restart_local_fault_tests.rs`, `restart_request_tests.rs`,
`restart_warm_source_tests.rs`), by search. The inner values are the case's: 16 store errors over the 13 classes
under `Records`, `Bump`, `Lineage(Reread)` and `Coverage`, and 18 checks under `Lineage(Confirm)`. Whether a
restart returns each of them is not shown here. Two triggers of `Check::Volume` were not built
(`Attachment`, `Layout`).

## The counts

| Exit | Rows | The catalog reads a page | The catalog reads no row | `held_status` builds a status |
| --- | --- | --- | --- | --- |
| `held`, the process ends | 84 | 63: `hold-store` 44, `hold-device` 10, `hold-recorded-holder` 5, `unknown-recovery-write` 4 | 21 | 2 |
| `retire`, parks with a flip request | 21 | 0 | 21 | 0 |
| `refused`, parks | 14 | 4: `hold-store` 2, `hold-no-holder` 1, `suffix-only` 1 | 10 | 0 |
| `rerun.records`, the process ends | 20 | 1: `unknown-recovery-write` | 19 | 0 |
| `deposed`, the process ends | 2 | 0 | 2 | 0 |
| all | 141 | 68 | 73 | 2 |

The two rows with a status are `bump/unknown`, whose entry fires `unknown-recovery-write`, and
`bump/refused.unsent`, whose entry fires `hold-store`.

The 31 rows that hold or park and that no row of the catalog reads:

- 16 holds of kind `restart` and check `recorded-holder`: `Check::RecordedHolder`, `Lineage(Superseded)` and 14
  checks under `Lineage(Confirm)`. `hold-recorded-holder` filters on kind `lineage`.
- 5 holds of check `coverage` with no store class: `Fencing(Shard)`, `Fencing(Generation)`, `NoPage`, `Unpaired`,
  `Unresolved`.
- 10 parks: `Named`, six values of `Local`, and three coverage refusals that `recover::coverage` classes as
  `Parks` (`Fencing(PageCap)`, `Malformed`, a newer fence that is no activated session).

The 21 flip requests park and fire nothing in either column.

## The rows that carry risk, fixed here ahead of the walk

- The 35 rows whose exit parks: no step of the process ends them, and 21 of them publish `next` `flip`.
- The 84 rows whose exit is `held`: the shard has no serving owner from the refusal on, and the walk asks who
  ends each and by which bound.
- By the lead's ruling of 01:44Z, each row at which the host reads healthy while the shard has no serving owner.
