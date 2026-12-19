# The fence recorder of the fleet harness

This directory and `../outside_probe.rs` hold a recorder for the fleet harness of
`net::takeover_history_tests`, the programs that read its lines, and the tables they gave on three heads. It is
test code and text. Nothing here is product code, and nothing of it is meant to land.

The branch is one commit on 981b8c39b1, the head of the takeover fence's second unit.

## What the recorder does

With `OAO31_OUT` set to a file path, every fleet a test seeds appends JSON lines to that file. With the
variable unset the recorder writes nothing.

| Line (`k`) | When | What it holds |
|---|---|---|
| `start` | a fleet is seeded | the scenario, the root and the configuration's identity |
| `st` | a shard's state changed in a round | the record's generation, attempt, owner and standby; the owner's and the standby's attach entry on the active volume (number, kind, instance bound, pair recorded, mark behind it, live attach); the serving tenure's state and its authority's state; the two hosts' states |
| `period` | a takeover period ended with no owner change | the standby, whether the shard record changed, the zone's loops, the period's ending |
| `take` | a takeover's write committed | predecessor, successor, attempt, the predecessor's entry at the commit, the zone's loops |
| `pred` | a deposed predecessor's entry changed | the entry and the rounds behind the commit |
| `fstep` | a loop's plan holds a fence step | the loop and each step's kind and shard |
| `wit` | the witness flow to a shard's standby started or stopped | the last round an agent addressed it a witness for the record's target |
| `health` | a host's health reading changed | the host and the reading of its agent |
| `attempt`, `end` | the run's report | each logged takeover attempt; each shard's rounds with no live tenure and with no serving tenure |

A fleet's lines carry `fleet`, the thread and the count of fleets seeded on it. Lines of several fleets
interleave in the file; the programs group by `fleet` and by the configuration's identity.

With `OAO31_INTENT` set as well, a stand-in keeps the witness of a takeover period that ended with no tenure
and delivers it again each round once the predecessor's mark stands, while the shard record still names that
target and that standby. It measures one idea: a nomination that outlives its witness.

## How to run it

```sh
cargo test -p kestrike --test net_unit --no-run
OAO31_OUT=lines.jsonl <the net_unit executable> net::takeover_history_tests
jq -s -f ends.jq lines.jsonl > ends.json
jq -s -f takes.jq lines.jsonl > takes.json
jq -s -f held.jq lines.jsonl > held.json
jq -n --slurpfile b base.jsonl --slurpfile u lines.jsonl '[$b, $u]' | jq -f latency.jq > latency.json
jq -s -c --arg scenario SharedStall --argjson root 1 --argjson shard 3 --argjson from 316 --argjson to 400 -f flow.jq lines.jsonl
```

`hooks-981b8c39b1.patch` is this commit's change to the three harness files. `recorder-3636c8ed73.patch` and
`recorder-72cf588154.patch` lay the recorder over unit 1's head and over `main` where the drafts left it; each
holds the recorder as it ran there, an earlier form with no `wit`, `health` or `attempt` line.

## The runs

| Head | Result of the module | Runs |
|---|---|---|
| 72cf588154, `main` where the drafts left it | 1,007 passed, 0 failed, 14 ignored | 2 |
| 3636c8ed73, unit 1 | 1,006 passed, 1 failed | 2 |
| 981b8c39b1, unit 2 | 955 passed, 52 failed | 3, with equal tables |
| 981b8c39b1 with the stand-in | 955 passed, 52 failed; two cases change sides each way | 1 |

The recorded lines are 9 to 16 MB a run and are not in the commit. The tables under `tables/` hold one JSON
row a line, the rows of the
programs' output: `takes-*` one row a committed takeover, `ends-*` one row for each end of an owner's attach
that lands while the record names that owner, `held-*` the takeover periods no commit follows, `latency-*` the
commit rounds of the takeovers both heads commit, `takeover-keys-*` the distinct scenario, root, shard,
predecessor, successor and attempt of each commit, and `failed-*` the failing cases.

## The four histories

At 981b8c39b1 the loop ends, detaches and marks the owner, and no takeover follows to the run's end. At
72cf588154 the standby's first attempt commits and the shard is served.

| Scenario | Root | Shard | End | Mark | Last witness addressed | The owner's host reads healthy again | The standby's attempts | The run's end | 72cf588154 commits at |
|---|---|---|---|---|---|---|---|---|---|
| `SharedStall` | 1 | 3 | 338 | 386 | 385 | 387 | 324 to 386 | 1142 | 324 |
| `QuorumLoss` | 1 | 6 | 338 | 386 | 379 | 379, at its return | 325 to 380 | 981 | 325 |
| `Cycles` | 2 | 6 | 2340 | 2388 | 2387 | 2389 | 2331 to 2388 | 8064 and 8128 | 2331 |
| `Cycles` | 6 | 14 | 1940 | 1988 | 1987 | 1989 | 1931 to 1988 | 8302 | 1931 |

With the stand-in each of the four commits 49 rounds behind the end and a tenure serves 64 rounds behind it.
Ends with no takeover behind them fall from 14 to 5 of 362.

## Limits

The counts are of histories this harness holds, on its doubles, in rounds. The harness at 981b8c39b1 is in work.
A round is no time. The stand-in is harness code and no design of the product.
