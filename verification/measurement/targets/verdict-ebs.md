# Verdicts on the `ebs` targets

Each row of the table under "Verdicts" states one target of `targets-ebs.json` at one judged head: the five counted runs, each run's value, their median, the line the median is held to, and the state. The runs' rows stand in `runs-ebs.jsonl`, and `cell-ebs.md` states the cell they ran on and the words of both files.

The case `targets_record::the_committed_record_recomputes_the_sealed_rows_and_the_verdict` of the tools crate, under `crates/kestrike-tools/tests/targets_record/`, recomputes every row from `runs-ebs.jsonl` and `targets-ebs.json`. It fails where a row's runs, values, median, met line or state differ from the recomputation.

## The rule that gives a state

`value-rules.md`, under "The value of a row": the judge reads a row `met` where the judged median stands on the target's side of the value by F or more. The value and F are the row's `value` and `noise_floor` in `targets-ebs.json`. A `below` row reads `met` where the median is at or under `value` less `noise_floor`, and an `above` row where it is at or over `value` plus `noise_floor`. Every other median reads `missed`. The column "Met line" holds that bound, and the median is the middle one of the five values.

## What a row shows

- A row's runs show the storage path through the `kestrike` crate's test build on the cell that `cell-ebs.md` states. No claim about write-combining, the network path or a production host's kernel rests on a row.
- Every value is measured at the volume, on one host, as `value-rules.md` states under "Scope". A row shows no end-to-end figure of a client.
- A row is no PASS receipt of the measurement frame, and it states no gain of any change.
- The file holds no start run and no control run of `value-rules.md`, "Whose change a row on `ebs` measures at the final head". A state says where the head's median stands against the sealed value, and it names no change as the cause.
- A verdict counts five runs on one cell. It shows nothing about another cell, another volume or another workload.

## Verdicts

A value, a median and a met line are in the unit of the target's row in `targets-ebs.json`. A row's values stand in the order of its runs. A later verdict appends one row for each target to the end of the table, and in the same change the rows of its counted runs to `runs-ebs.jsonl`, with the new row count and digest of that file in `cell-ebs.md`.

| Target | Head | Runs | Values | Median | Met line | State |
|---|---|---|---|---|---|---|
| `ebs.hit-latency-p50` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 0.345 0.345 0.346 0.347 0.346 | 0.346 | at or under 0.343 | missed |
| `ebs.hit-latency-p90` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 5.468 5.463 5.462 5.458 5.459 | 5.462 | at or under 5.515 | met |
| `ebs.hit-latency-p99` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 6.197 6.148 6.175 6.17 6.162 | 6.17 | at or under 6.149 | missed |
| `ebs.hit-latency-large-p99` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 6.938 6.868 6.897 6.903 6.876 | 6.897 | at or under 6.8615 | missed |
| `ebs.fill-latency-p99` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 2.537 2.53 2.538 2.537 2.525 | 2.537 | at or under 2.563 | met |
| `ebs.hit-throughput` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 170386345 170284391 170261300 170376386 170370048 | 170370048 | at or over 169794000 | met |
| `ebs.fill-throughput` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 103214304 103162563 103190101 103192989 103240790 | 103192989 | at or over 103148800 | met |
| `ebs.first-recovered-hit` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 1.551078 1.550067 1.571365 1.578841 1.558073 | 1.558073 | at or under 1.5965 | met |
| `ebs.origin-load` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 0 0 0 0 0 | 0 | at or under 0.5 | met |
| `ebs.refill-time` | `7f901c208b3e` | `candidate-ebs-H-1` `candidate-ebs-H-2` `candidate-ebs-H-3` `candidate-ebs-H-4` `candidate-ebs-H-5` | 398.192142 396.201971 396.22317 397.540155 397.946076 | 397.540155 | at or under 399.12 | met |
