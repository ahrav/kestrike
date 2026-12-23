# The status part's branch: what is ready for its second join

This file stands on a side branch that no pull request reads. It records a rehearsal, so that the join can be
made in one sitting when the capture side list's branch reaches its next head.

The rehearsal merged the status part's branch at `f71cb41ed83b` with `986a20e741a2`, which holds the runbook
texts' change (it adds the alarm row `shard-recovering`) joined with the capture side list's branch at
`593031ddf4`, and then with `main` at `742abf15d6e2`. On that tree `cargo check --workspace --all-targets`, the
word, routing, access, runbook-command, review-workflow and activation-record cases (350), the reconciler's
cases, `failover_unit` (4,321 cases), `readiness check`, `select-tests check`, `verify-receipts admit --base
origin/main`, `model-links check` and `judge-verus reconcile` exit 0, each run once on one aarch64 host. The
real join merges the capture side list's branch at its next head and then `main`, and runs the checks again.

## Counts that move from 73 to 74

| Place | Before | Joined |
| --- | --- | --- |
| Rows of `alarms.json` | 73 (36 status, 37 report) | 74 (37 status with `shard-recovering`, 37 report) |
| The builders' array of `alarm_tests/controls.rs` | 73 | 74 |
| The row count in `the_shipped_catalog_validates` | 73 | 74 |
| `UNJUDGED` of the fleet's alarm cases | 42 | 43, `shard-recovering` behind `stale-serving` |
| The obligation record of the catalog's controls | "each of its 73 rows" | "each of its 74 rows" |
| The obligation record of the written list | forty-two of seventy-three | forty-three of seventy-four |
| The status part's intake row | `-fifth` | the next free ordinal, with 74 where 73 and forty-three of seventy-four |
| `runbooks_sha256` | `1e37b7eb…` | the SHA-256 of the joined `docs/runbooks/failover/index.json` |
| `readiness check` | 73 alarm rows | 74 alarm rows against 34 index entries |

## Revisions that rise

A runbook that both sides changed since the first join takes one above the higher side, with its pin.

| Runbook | This branch | The other side | Joined | Pin |
| --- | --- | --- | --- | --- |
| RB-activation | 56 | 55 in the rehearsal | 57 | `RB-activation.json` |
| RB-blocker | 82 | 82 in the rehearsal, 83 on the landing branch | 83 in the rehearsal, 84 against the landing branch | `RB-blocker.json` |
| RB-correlated-hold | 34 | 34 | 35 | `RB-correlated-hold.json` |
| RB-route-device | 19 | 19 | 20 | `route-guides.json` |
| RB-route-recovery | 45 | 44 | 46 | `route-guides.json` |
| RB-store-degraded | 17 | 17 | 18 | `runbooks.json` |
| RB-route-standby-capacity | 18 | 18 on `main` | 19 | no word row pins it |

RB-control-plane (18) and RB-attach-slots (25) stand: the other side holds `main`'s text of them, which the
first join took.

## Conflicts of the rehearsal and how each is settled

- `alarms.json`: this branch's row `shard-blocked`, which states `again`, and the new row `shard-recovering`
  behind it.
- RB-route-device, the row `volume-lost`, and RB-route-standby-capacity, the table row at line 28: each long
  line is split into clauses and merged from the three texts with `git merge-file`, which reports no conflict
  at that grain.
- RB-activation, the table of its own marks: the other side's 38 rows, each `Line` set to the line of the
  joined text that holds the content the row cited. The hand row's list `others` holds the marks the table
  leaves: 47 marks, 38 in the table and 9 in the list.
- `RB-activation.json`: the other side's rows behind the hand row, the list above and the revision's pin.
- `verification/obligations.json`: the two invariants merged clause by clause, with this branch's wording of
  the clause on the row shape, which names the member `again`.
- The intake row that both sides name `-fifth`: the other side keeps the name.
- `verification/readiness/failover.json`: the other side's digest of the game-day file, which this branch
  leaves as it is, and the digest of the joined runbook index.
- Against `main`: RB-route-standby-capacity as above, and `docs/DECISIONS.md` under "Judges and receipts" with
  both sets of entries, `main`'s two of 2026-12-21 ahead of the three of 2026-12-22.

## A sentence that one side makes false on the other

RB-blocker, "A shard that stays recovering", from the runbook texts' change: "The sealed status keeps its 32
oldest rows and counts the rest in `zones.omitted`, and its read is `TBD - BLOCKS EXECUTION`". The status
part's branch prints those rows in `status.json` as `part.rows` and `part.omitted` from format 5 on. The join
replaces the clause on the read with "and `status.json` prints the two as `part.rows` and `part.omitted` from
`format` 5 on", in the runbook and in the word row that quotes the sentence. The runbook then holds 42 marks
of blocked execution where it held 43.
