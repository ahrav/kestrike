# The noise of `cpu_ns_per_hit`

Second survey of the unit `ebs-hit-path` on c-ebs-6: twenty runs of the correctness
command's measure run with no profiler, each read for `cpu_ns_per_hit`, the row's metric
when the survey ran, by a reader outside the measure process. The figures size the block
count a session needs at a given `min_effect`, and they show that the metric, as these
runs read it, is the saturation interval divided by the hits. The row's metric is now
`busy_ns_per_hit`, as `policy.md` states it.

## What ran

- The command, twenty times one after another: the check's `verify --bytes 68719476736
  --seed 1 --limit-s 5400`, the arguments of `commands.correctness` in `project.toml`,
  with the cell's environment and `KESTRIKE_ALLOW_NO_IOMMU=1`, started by the reader.
- The commit: `3cc7efe592588207be318983040ffee721d180fd` of this contract's branch, built
  by `check build --survey` in 1,315 seconds. The measure executable has SHA-256
  `021ec5c4…141e20` in every run's record.
- The workload: the short workload, seed 1 (SHA-256 `54e4ab8d…83bb78` in every record),
  under the shape record of that commit (SHA-256 `4d0d730f…8b6e99`).
- The host: c-ebs-6, 96 processors (CPU part `0xd4f`), kernel `6.12.115`, with the
  fingerprint digest `project.toml` pins. Before each run the one-minute load was read
  every 30 seconds until it stood at or under 0.25, and each run started behind a
  reading of 0.00 to 0.24. The load a run's record reads at its end was 0.72 to 0.95 in
  nineteen runs and 1.59 in the last.
- Each run exited 0, and each run's saturation held hits alone: no `miss`, `refused` or
  `error` get row. One run took 74.4 to 74.6 seconds of wall time (median 74.5). The
  twenty runs span 54 minutes from the first start to the last end, in one boot, and no
  run was repeated.

## How each value is read

- The reader starts the check's `verify`, finds the measure process among its
  descendants by the device and inode of `target/campaign-perf/measure`, and reads
  `utime` and `stime` of that process's `/proc/<pid>/stat` every 10 milliseconds through
  one descriptor, each reading between two `CLOCK_MONOTONIC` reads whose middle is its
  time. The fields count clock ticks, 100 a second on the cell.
- `cpu_ns` is `utime + stime` at the saturation's `end_us` less the same at its
  `begin_us`, in nanoseconds, each taken by linear interpolation between the two
  readings around the bound. The bounds are those of the run's samples file.
- `verified_hits` is the count of the saturation phase's get rows that read `hit` in the
  run's samples file. It equals the count on `verify`'s last line in every run.
- `cpu_ns_per_hit` is `cpu_ns` divided by `verified_hits`.
- The span is `end_us - begin_us` of the saturation, in microseconds.
- `hit_throughput` and `fill_throughput` are the `value` of the run's `MEASURE` lines
  `ebs.hit-throughput` and `ebs.fill-throughput`, in bytes a second.
- Each run holds 6,000 or 6,001 readings inside the interval. No reading was refused
  for its form, and none came late. The two readings around each bound stand 10.0
  milliseconds apart, and the two clock reads around one reading stand at most 94
  microseconds apart. The reader spent 41.8 to 46.6 milliseconds of processor time a
  run, in a process of its own.

These records hold each samples file's digest and no samples file, so `hit_p99_us` is
not read here. `noise.md` holds its noise from the first survey.

The driver does not stand yet. These are the values `policy.md` defined for it when the
survey ran, read from the records the measure writes and from the reader's two lines.

## The twenty runs

`sd` is the standard deviation of the natural log of the twenty values, with the divisor
19.

| Run | `cpu_ns` | Span, microseconds | `verified_hits` | `cpu_ns_per_hit` | `hit_throughput` | `fill_throughput` |
|---|---|---|---|---|---|---|
| 1 | 60,000,826,103 | 60,000,826 | 919,925 | 65,223.606 | 1,054,021,591 | 881,014,454 |
| 2 | 60,001,628,043 | 60,001,628 | 918,905 | 65,296.878 | 1,052,898,272 | 880,327,289 |
| 3 | 60,000,849,950 | 60,000,850 | 918,568 | 65,319.987 | 1,052,525,272 | 880,493,345 |
| 4 | 60,001,152,930 | 60,001,153 | 919,000 | 65,289.611 | 1,052,992,777 | 880,677,842 |
| 5 | 60,000,763,235 | 60,000,763 | 918,084 | 65,354.328 | 1,051,975,969 | 880,646,771 |
| 6 | 60,001,555,054 | 60,001,555 | 918,302 | 65,339.676 | 1,052,242,232 | 880,522,890 |
| 7 | 60,000,890,024 | 60,000,890 | 921,359 | 65,122.162 | 1,055,658,373 | 880,800,630 |
| 8 | 60,001,138,635 | 60,001,139 | 919,875 | 65,227.491 | 1,053,964,844 | 880,641,846 |
| 9 | 60,001,106,942 | 60,001,107 | 920,030 | 65,216.468 | 1,054,165,135 | 880,895,966 |
| 10 | 60,000,727,109 | 60,000,727 | 920,105 | 65,210.739 | 1,054,254,892 | 880,568,726 |
| 11 | 59,990,772,669 | 60,000,773 | 920,953 | 65,139.885 | 1,055,174,424 | 880,588,993 |
| 12 | 60,000,758,007 | 60,000,758 | 919,900 | 65,225.305 | 1,053,991,461 | 880,672,537 |
| 13 | 60,010,443,115 | 60,000,443 | 920,470 | 65,195.436 | 1,054,638,413 | 880,732,410 |
| 14 | 60,011,137,022 | 60,001,137 | 918,623 | 65,327.275 | 1,052,591,190 | 880,740,179 |
| 15 | 60,001,085,104 | 60,001,085 | 919,091 | 65,283.073 | 1,053,086,337 | 880,448,464 |
| 16 | 60,000,616,032 | 60,000,616 | 919,292 | 65,268.289 | 1,053,303,695 | 880,446,192 |
| 17 | 60,001,446,989 | 60,001,447 | 917,479 | 65,398.169 | 1,051,273,189 | 880,472,324 |
| 18 | 60,000,292,975 | 60,000,293 | 917,743 | 65,378.099 | 1,051,619,065 | 880,597,707 |
| 19 | 60,010,838,094 | 60,000,838 | 919,928 | 65,234.277 | 1,054,029,548 | 880,645,256 |
| 20 | 60,001,252,043 | 60,001,252 | 920,467 | 65,185.663 | 1,054,623,532 | 881,076,270 |
| mean | 60,001,964,003.8 | 60,000,964.0 | 919,404.95 | 65,261.821 | 1,053,451,510.55 | 880,650,504.55 |
| median | 60,001,096,023.0 | 60,000,870.0 | 919,583.5 | 65,251.283 | 1,053,634,269.5 | 880,643,551.0 |
| `sd` | 0.000074 | 0.000006 | 0.001161 | 0.001170 | 0.001132 | 0.000216 |
| least | 59,990,772,669 | 60,000,293 | 917,479 | 65,122.162 | 1,051,273,189 | 880,327,289 |
| most | 60,011,137,022 | 60,001,628 | 921,359 | 65,398.169 | 1,055,658,373 | 881,076,270 |

The twenty values of `cpu_ns_per_hit` lie within 0.42 percent of their mean from least
to most, those of `verified_hits` within 0.42 percent, those of `hit_throughput` within
0.42 percent, those of `fill_throughput` within 0.09 percent and those of `cpu_ns`
within 0.03 percent. The standard deviation of `cpu_ns_per_hit` taken from the
differences of neighbouring runs is 0.000940, so the values show no trend inside the 54
minutes.

## What the runs show

The measure process spends one processor's whole time over the saturation interval.
`cpu_ns` equals the span in every run to one clock tick: it stands within 365
nanoseconds of the span in sixteen runs, and one tick of 10 milliseconds above or below
it in the other four (runs 11, 13, 14 and 19). The process holds 34 threads, and their
time together is one processor's. `/usr/bin/time -v`
reads 100 percent of one processor over each whole run, 72.6 to 73.5 seconds in user
mode and 1.0 to 1.9 in system mode.

So `cpu_ns_per_hit` is the span divided by the hits, the inverse of the hit rate:

- Its `sd` of 0.001170 stands beside 0.001161 for `verified_hits` and 0.000074 for
  `cpu_ns`. The correlation of ln `cpu_ns_per_hit` with ln `verified_hits` over
  the twenty runs is -0.998.
- A change lowers `cpu_ns_per_hit` by as much as it raises the hits of the interval.
  The guardrails `verified_hits` and `hit_throughput` rise with every gain of the row's
  metric.
- Processor time a change saves in the surface shows as a higher hit rate where the
  process's processor time limits the rate. The runs read 15,291 to 15,356 hits a
  second, with the mean 15,323, which is 95.8 percent of the 16,000 operations a second
  the volume serves. At the volume's rate `cpu_ns_per_hit` stands 4.2 percent under the
  mean run.
- The first survey's runs, of an earlier build of the measure, read 15,669 hits a
  second, 97.9 percent of the volume's rate (`noise.md`).

## The noise of one block and the block count

`s` is the noise of one block contrast. This file takes `s` as the `sd` of
`cpu_ns_per_hit`: `s` = 0.001170. That is the survey's approximation, as in `noise.md`.
The calibration measures `s` itself, as 1.4826 times the median absolute deviation of
the block contrasts of its eight null sessions, which span `measure.spread_hours`.

A null session takes `c = max(12, ceil(70 · (s / m)²))` blocks, with
`m = -ln(1 - min_effect)` for a metric where lower is better.

| `min_effect` | `m` | `70 · (s / m)²` | `c` |
|---|---|---|---|
| 0.003 | 0.003005 | 10.62 | 12 |
| 0.005 | 0.005013 | 3.82 | 12 |
| 0.01 | 0.010050 | 0.95 | 12 |

At each of the three, `c` is 12, the least count. The next table gives how far the
calibration's `s` may stand above the survey's before `c` leaves 12, and before `c`
passes 240, four times `measure.max_blocks` of 60, where the row ends as
`no-resolution`.

| `min_effect` | `s` where `c` leaves 12 | times 0.001170 | `s` where `c` passes 240 | times 0.001170 |
|---|---|---|---|---|
| 0.003 | 0.001244 | 1.06 | 0.005563 | 4.75 |
| 0.005 | 0.002075 | 1.77 | 0.009281 | 7.93 |
| 0.01 | 0.004161 | 3.56 | 0.018610 | 15.90 |

At the mean run a `min_effect` of 0.005 is 326 nanoseconds a hit and a `design_effect`
of 0.0075 is 489. A `max_block_regression` of 0.05 is 0.0513 on the contrast scale,
43.8 times `s`. An allowance of 1 percent is 8.9 times the `sd` of `hit_throughput`,
8.7 times that of `verified_hits` and 46.5 times that of `fill_throughput`.

## Limits

- `cpu_ns_per_hit` is the interval over the hits in every one of these runs: `cpu_ns`
  stands within one tick of the span, with an `sd` of 0.000074 against 0.001161 for
  `verified_hits`. The noise above is therefore the noise of the hit count, and the
  block counts are those of a metric that moves with the hit rate alone. The runs hold
  no reading that separates the surface's processor time from the rest of the interval.
- Twenty runs, one seed, one build, one boot and one volume, inside 54 minutes. The
  figures hold no drift over hours, no second seed and no second build of the tree.
- The runs started 143 to 207 seconds apart, each behind a load of 0.24 or under. A
  session's measured runs follow one another with no wait for the load between them.
- `s` is taken as `sd`. The calibration's `s` holds two builds and a spread of hours, and
  it decides the block count. At a `min_effect` of 0.003, `c` leaves 12 once that `s`
  stands 6 percent above the survey's.
- The runs are of the commit named above. Merges of `main` since then changed sources of
  the cell's harness under `storage/device/spdk/hardware_tests/cell/` and comments of
  `storage/volume/tick.rs`. No run of the head's build stands behind these figures, and
  the hit rate differed by 2.2 percent between the two surveys' builds.
- `utime` and `stime` count whole ticks of 10 milliseconds, so one run's `cpu_ns` is
  good to one tick or two, 0.02 to 0.03 percent of the interval.
- Which threads hold the processor, and how their time divides between the harness's
  comparison, the surface and polling, is not read here. `profile.md` holds the
  first survey's samples of the saturation, of the earlier build.
- The volume's rate of 16,000 operations a second is the campaign's record of its raw
  ceiling sets, taken apart from these runs. This survey ran no raw set.
- The reader's cost on the cell is read from its own line alone, 41.8 to 46.6
  milliseconds of processor time a run. No run of the measure without the reader stands
  beside these twenty at this build.

Each run's output and record, each samples file's digest, the clock and load readings
around each run, the reader with its sources and the program that made the tables stand
in the campaign's records of this unit, outside this repository.
