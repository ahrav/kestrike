# The ends of an accepted request in sequence: the tenure, the agent's seal, and the readers of the owner's entry

Outside seat `outside-use-rollout`, bet 7. Base `main` at `714fd26f87df`. The case is
`each_end_of_an_accepted_request_is_sealed_by_the_phase_of_the_report` in
`crates/kestrike/src/host/duties_transfer_sealed_tests.rs`. Its 312 rows stand in
`handoff-ends-sequence-rows.tsv`, and one line a run in `handoff-ends-runs.tsv`.

## What runs, and what the case builds

- **Reached by a run:** each end is one linked tenure of the transfer harness (`requested_with` in
  `host/duties_transfer_tests.rs`): the product's duties and serving loop over the warm volume, a sealed request
  delivered once the open settles, and the store's answer to the transfer write. The tenure publishes a status
  each turn, and the case keeps every status the link's cell held.
- **Shipped parts in the replay:** the host agent (`Agent::turn`, its table, its freshness bound and its seal),
  the supervisor's backoff (`Policy::backoff_us` over `BACKOFF_US` and `BACKOFF_CAP_US`), the report's reader and
  the crate's reference evaluator over the catalog.
- **Built by the case:** the successor's `Starting` status, with the label of the tenure's exit. The agent's
  turn of 250 ms. The place of the seal against the end, which the case sweeps in steps of one turn over one
  period. The three readings of the gate, which the case mirrors from `handled`, `refused` and `resumed`
  (`rollout/gate.rs:4298-4345`) over the sealed entries: no gate runs.
- **Two forms of the take.** `Last`: the agent takes the tenure's last status alone, as where the whole end
  falls between two agent turns. `Changes`: the agent takes each change of phase or exit status on a turn of its
  own, as where the store's answer comes slower than an agent turn.
- **Three successors.** The first backoff, 1 second, which follows every tenure that served and so every
  planned exit. The cap, 8 seconds. No later status of the volume.

## The thirteen runs

Each tenure published the same changes ahead of its end: `serving` with no exit, `serving` `received`, and for
a request that drained `serving` `draining`. `E` reads the record ahead of the tenure and behind it.

| Run | Row | Exit | Drained | Last changes of phase and label | Owner | `E` |
| --- | --- | --- | --- | --- | --- | --- |
| `transfer/commit` | K22 | `Stopped` | yes | `withdrawn` `withdrawn`, `withdrawn` `exited` | 11 to 111 | 4 to 6 |
| `transfer/unknown-committed` | K26 | `Deposed` | yes | `withdrawn` `withdrawn`, `withdrawn` `exited` | 11 to 111 | 4 to 6 |
| `transfer/unknown-uncommitted` | K25 | `Rerun(Planned)` | yes | `withdrawn` `withdrawn`, `withdrawn` `restarting-transfer-unknown` | 11 | 4 to 5 |
| `transfer/moved` | K23 | `Rerun(Planned)` | yes | `withdrawn` `withdrawn`, `withdrawn` `restarting-transfer-refused` | 11 | 4 to 5 |
| `transfer/taken-over` | K24 | `Deposed` | yes | `withdrawn` `withdrawn`, `withdrawn` `exited` | 11 to 111 | 4 to 6 |
| `transfer/denied` | K23 | `Rerun(Planned)` | yes | `withdrawn` `withdrawn`, `withdrawn` `restarting-transfer-refused` | 11 | 4 to 5 |
| `transfer/skewed` | K28 | `Rerun(Withdrawn)` | yes | `withdrawn` `withdrawn` | 11 to 111 | 4 to 6 |
| `restart/commit` | K19 | `Rerun(Planned)` | yes | `withdrawn` `restarting-planned` | 11 | 4 to 5 |
| `transfer/deadline` | K1 | serves on | no | `serving` `resumed-deadline` | 11 | 4 to 5 |
| `restart/no-standby` | K4 | serves on | no | `serving` `resumed-standby` | 11 | 4 to 5 |
| `transfer/no-capture` | K5 | serves on | no | `serving` `resumed-cut` | 11 | 4 to 5 |
| `restart/no-capture` | K5 | serves on | no | `serving` `resumed-cut` | 11 | 4 to 5 |
| `transfer/self-target` | K4 | serves on | no | `serving` `resumed-standby` | 11 | 4 to 5 |

`E` moves from 4 to 5 by the tenure's own bump at its open, in every run. A transfer that commits moves it to 6.

## Seal phases in which a report carries what each reader asks for

One count for each period: the seal phases, of the period's phases in steps of 250 ms, in which one report or
more carries the label that the reader asks for. The take `Last`, with `Changes` in brackets where it differs.

| Reader | Ends | Successor | 1 s, of 4 | 3.25 s, of 13 | 5 s, of 20 | 10 s, of 40 |
| --- | --- | --- | --- | --- | --- | --- |
| The gate's `handled` | `transfer/commit`, `transfer/unknown-committed`, `transfer/taken-over` | first backoff, 1 s | 4 | 4 (5) | 4 (5) | 4 (5) |
| The same | the same | cap of 8 s, or no later status | 4 | 13 | 13 (14) | 13 (14) |
| The gate's `handled` | `transfer/skewed` | first backoff, 1 s | 4 | 4 | 4 | 4 |
| The same | the same | cap of 8 s, or no later status | 4 | 13 | 13 | 13 |
| The gate's `refused` and `exit-restarting` | `transfer/moved`, `transfer/denied` | first backoff, 1 s | 4 | 4 | 4 | 4 |
| The same | the same | cap of 8 s, or no later status | 4 | 13 | 13 | 13 |
| `exit-restarting` | `restart/commit`, `transfer/unknown-uncommitted` | first backoff, 1 s | 4 | 4 | 4 | 4 |
| The same | the same | cap of 8 s, or no later status | 4 | 13 | 13 | 13 |
| The gate's `resumed` | the five ends that serve on | none needed | 4 | 13 | 20 | 40 |

`exit-restarting` fires once in each phase that seals its label, and in no other. `exit-stuck` and `handoff-due`
fire in none of the 6,006 replays. Under `Changes` the gate's `handled` also holds in 1 phase of each period for
`transfer/moved`, `transfer/denied` and `transfer/unknown-uncommitted`, on the `withdrawn` status ahead of the
restart: the gate then keeps a `handled` reading for a transfer whose write did not move the record.

The case asserts the rule behind these counts for the take `Last`. The label stands at the agent for the
backoff, or for `STALE_US` and one turn where no later status of the volume comes, and a report carries it in as
many phases as that span holds turns, at most the period's. A tenure that resumed publishes its label for as
long as it serves, so every report carries it.

## The reader's side: which ticks see a sealed label

By reading. I ran no zone loop and no report source.

- The loop asks its source for the newest report of each host once a tick (`ReportSource::latest`,
  `zone_loop/sources.rs`), and `ZoneConfig::validate` refuses a tick above the report period
  (`ConfigRefusal::Tick`, `zone_loop/config.rs:525`). Where the source hands each report over with one delay,
  each sealed report is the newest at one tick or more, so a label that one report carries is read. Where two
  reports' delays differ by more than the period less the tick, a tick can pass over one: at a tick equal to
  the period, the default pair, any difference does it. `RB-handoff.md` says the same of another reading: "the
  loop reads a host's latest publication alone and can pass over the first of the two."
- The gate keeps `handled` and the target's lineage reading once a tick made them (`Latched`), and a gate
  rebuilt from the controller's log holds neither (`Gate::rebuild`; `RB-handoff.md:556-558`). A label that left
  the reports ahead of a rebuild is read by no later tick.
- The tree ships one report source, `NoReports`, which answers no report (`kestrike-reconciler/src/sources.rs`),
  and no caller of `Agent::new` outside tests. Under them no tick sees any label.

## Who ends each row, and the bound the code gives

| Rows | Who ends it | The bound from the code | The first act of the text |
| --- | --- | --- | --- |
| K1 to K18, a resume | the gate: it reads `resumed` and admits one retry by itself; a second resume halts `resumed-twice` | the retry backoff of the gate's bounds, from the tick that read the resume (`Gate::retry`) | wait and read the reason (`RB-handoff.md` step 3, `resumed-*`) |
| K19, a restart | the supervisor's next start; the gate grades the host's fresh report and the record at `E + 1`, and reads no exit label | the first backoff, 1 s, and the restart | none; a `restarting-planned` ticket is recorded with its operation id |
| K22, K24, K26, K28, the shard moved | the target's own restart at `E + 2`; the gate releases only beside `handled` | no bound: a missed `handled` is never read again | step 4: an approved `Abandon`, whose proof is blocked while the former owner's host is live |
| K21, K23, K25, the owner restarts on its own tenure | the supervisor's next start; the action never verifies | past the progress bound the gate halts `progress-unverified` | step 3: an approved `Abandon`, then an approved `Resume` |
| K27, withdrawn and waiting | a view sent after the outcome that reads the record: the store's return | none; `exit-stuck` tickets at 90 reports | the ticket's row: step 3, and escalate where the record still names the withdrawn tenure |
| K20, another cause withdrew first | the exit that cause names | that cause's | that cause's runbook (step 3, Expected invariant) |

## Limits

- Each count is of one tenure of the warm fixture, replayed. The harness's clock moves 100 microseconds a turn,
  so the drain, the withdrawal and the end fall inside one agent turn: the take `Changes` stands for a slower
  store and is no measured store.
- The successor's `Starting` status is built by the case and arrives exactly one backoff behind the last
  status. A real successor adds its launch, which lengthens the span.
- The report periods are a sweep. 10 seconds is the reconciler's example, 3.25 seconds the first value on the
  case's grid above `STALE_US`, and 1 second the status period.
- 17 rows of the key are reached by no run, K27 among them.
