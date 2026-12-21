# The noise of one run

Survey of the unit `ebs-hit-path` on c-ebs-6: twenty runs of the correctness command's
measure run with no profiler, read for the metric `hit_throughput` and the three
guardrails. The figures size the block count a session needs at a given `min_effect`.

## What ran

- The command, twenty times one after another: the check's `verify --bytes 68719476736
  --seed 1 --limit-s 5400`, the arguments of `commands.correctness` in `project.toml`,
  with the cell's environment and `KESTRIKE_ALLOW_NO_IOMMU=1`.
- The commit: `b04f72f6029488494a62c0a9da27c79ac19aed7e` of this contract's branch, built
  by `check build --survey`. The measure executable has SHA-256 `76653d20…5bd14c` in
  every run's record.
- The workload: the short workload, seed 1, as the file stood at that commit (SHA-256
  `8a1c76af…ed59c4` in every samples header). The file at the head holds the same sizes,
  rates, durations and seeds and another `inputs` list. The shape record is the one at
  the head (SHA-256 `4d0d730f…8b6e99`).
- The host: c-ebs-6, 96 processors (CPU part `0xd4f`), kernel `6.12.115`, with the
  fingerprint digest `project.toml` pins. Before each run the one-minute load was read
  every 30 seconds, and each run started behind a reading of 0.13 to 0.20. The load a
  run's record reads at its end was 0.74 to 0.78.
- Each run exited 0, and each run's saturation held hits alone: no `miss`, `refused` or
  `error` get row. One run took 74.2 to 74.4 seconds of wall time (median 74.3). The
  twenty runs span 54 minutes from the first start to the last end, in one boot.

## How each value is read

- `hit_throughput` is the `value` of the run's `MEASURE` line `ebs.hit-throughput`, in
  bytes a second.
- `fill_throughput` is the `value` of the `MEASURE` line `ebs.fill-throughput`, in bytes
  a second.
- `verified_hits` is the count of the saturation phase's get rows that read `hit` in the
  run's samples file. It equals the count on `verify`'s last line in every run.
- `hit_p99_us` is the 99th percentile of `end_us - start_us` over those rows, in
  microseconds, by the nearest rank `ceil(0.99 n)` counted from 1, the rank rule of the
  measure's judge. No `MEASURE` line carries it: the judge's `ebs.hit-latency-p99` is a
  quantile of the steady phase.
- A check of the reading: `hit_throughput` and `fill_throughput` computed again from each
  samples file, as the judge computes them (the rows' bytes times 1,000,000, divided by
  the phase's span and rounded down), equal the `MEASURE` values in all twenty runs.

The driver does not stand yet. These are the values `policy.md` defines for it, read
from the records the measure writes.

## The twenty runs

`sd` is the standard deviation of the natural log of the twenty values, with the divisor
19.

| Run | `hit_throughput` | `hit_p99_us` | `fill_throughput` | `verified_hits` |
|---|---|---|---|---|
| 1 | 1,077,300,601 | 1,702 | 880,670,642 | 940,116 |
| 2 | 1,078,538,811 | 1,706 | 880,494,103 | 941,155 |
| 3 | 1,078,724,095 | 1,702 | 881,015,402 | 941,295 |
| 4 | 1,075,977,942 | 1,702 | 880,824,320 | 938,877 |
| 5 | 1,076,073,333 | 1,708 | 880,537,473 | 938,976 |
| 6 | 1,078,318,801 | 1,704 | 880,776,562 | 940,956 |
| 7 | 1,077,824,607 | 1,706 | 880,732,221 | 940,556 |
| 8 | 1,077,489,988 | 1,703 | 880,600,927 | 940,265 |
| 9 | 1,076,266,059 | 1,706 | 880,801,767 | 939,129 |
| 10 | 1,075,107,534 | 1,707 | 880,548,080 | 938,132 |
| 11 | 1,075,531,752 | 1,711 | 881,004,405 | 938,504 |
| 12 | 1,079,725,052 | 1,697 | 880,903,927 | 942,231 |
| 13 | 1,078,572,729 | 1,705 | 880,537,284 | 941,172 |
| 14 | 1,079,891,863 | 1,698 | 881,010,093 | 942,383 |
| 15 | 1,075,241,341 | 1,709 | 880,664,769 | 938,252 |
| 16 | 1,077,849,095 | 1,708 | 880,777,320 | 940,578 |
| 17 | 1,077,891,290 | 1,705 | 880,555,467 | 940,615 |
| 18 | 1,077,400,679 | 1,707 | 880,617,218 | 940,199 |
| 19 | 1,075,491,099 | 1,706 | 880,502,625 | 938,457 |
| 20 | 1,078,038,320 | 1,698 | 880,485,012 | 940,717 |
| mean | 1,077,362,749.5 | 1,704.5 | 880,702,980.9 | 940,128.2 |
| `sd` | 0.001347 | 0.002217 | 0.000204 | 0.001370 |
| least | 1,075,107,534 | 1,697 | 880,485,012 | 938,132 |
| most | 1,079,891,863 | 1,711 | 881,015,402 | 942,383 |

The twenty values of `hit_throughput` lie within 0.44 percent of their mean from least
to most, those of `hit_p99_us` within 0.82 percent, those of `fill_throughput` within
0.06 percent and those of `verified_hits` within 0.45 percent. The standard deviation
of `hit_throughput` taken from the differences of neighbouring runs is 0.001321, so the
values show no trend inside the 54 minutes.

## The noise of one block and the block count

`s` is the noise of one block contrast. This file takes `s` as the `sd` of
`hit_throughput`: `s` = 0.001347. That is the survey's approximation. A block is four
runs, two of each build, and its contrast is the difference of the two builds' mean log
values, so for independent runs of standard deviation `sd` a contrast has the standard
deviation `sd`. The calibration measures `s` itself, as 1.4826 times the median absolute
deviation of the block contrasts of its eight null sessions, which span
`measure.spread_hours`.

A null session takes `c = max(12, ceil(70 · (s / m)²))` blocks, with
`m = ln(1 + min_effect)` for a metric where higher is better.

| `min_effect` | `m` | `70 · (s / m)²` | `c` |
|---|---|---|---|
| 0.01 | 0.009950 | 1.28 | 12 |
| 0.02 | 0.019803 | 0.32 | 12 |
| 0.05 | 0.048790 | 0.05 | 12 |

At each of the three, `c` is 12, the least count. The next table gives how far the
calibration's `s` may stand above the survey's before `c` leaves 12, and before `c`
passes 240, four times the working `measure.max_blocks` of 60, where the row ends as
`no-resolution`.

| `min_effect` | `s` where `c` leaves 12 | times 0.001347 | `s` where `c` passes 240 | times 0.001347 |
|---|---|---|---|---|
| 0.01 | 0.004120 | 3.1 | 0.018424 | 13.7 |
| 0.02 | 0.008199 | 6.1 | 0.036667 | 27.2 |
| 0.05 | 0.020201 | 15.0 | 0.090342 | 67.1 |

## The rate against the volume's rate

`verified_hits` over the saturation's span is 15,635 to 15,706 hits a second, with the
mean 15,669. The campaign's raw ceiling sets on c-ebs-6 read 16,001 operations a second
for random reads of 4 KiB from depth 16 upward, the volume's provisioned rate of 16,000.
A hit takes one device read or more, so the hit rate stays at or under that rate. The
mean run stands at 97.9 percent of 16,000. The largest gain of `hit_throughput` the
volume admits at this workload and shape is therefore 2.1 percent of the mean run
(16,000 / 15,669), and 1.9 percent of the fastest run.

The records hold no count of device commands. Under the shape record's buffers of
262,144 bytes each object of the workload fits one command, so one read a hit is read
from the sizes and the shape, not counted.

## Limits

- Twenty runs, one seed, one build, one boot and one volume, inside 54 minutes. The
  figures hold no drift over hours, no second seed and no second build of the tree.
- The runs started 154 to 211 seconds apart, 164 or 165 in sixteen of the nineteen gaps,
  each behind a load of 0.20 or under. A session's measured runs follow one another with
  no wait for the load between them.
- `s` is taken as `sd`. The calibration's `s` holds two builds and a spread of hours, and
  it decides the block count.
- The runs are of the commit named above. Merges of `main` since then changed sources of
  the cell's harness under `storage/device/spdk/hardware_tests/cell/`. The three files of
  the working surface are unchanged. No run of the head's build stands behind these
  figures.
- `hit_p99_us` and `verified_hits` are read from the samples files by the survey's own
  reader, by the definitions of `policy.md`. The driver that will print them does not
  stand yet.
- The raw rate of 16,001 operations a second is the campaign's record of its ceiling
  sets, taken apart from these runs. This survey ran no raw set.

Each run's output, record and samples file, the clock and load readings around it and
the reader that made the table stand in the campaign's records of this unit, outside
this repository.
