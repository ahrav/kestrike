# The noise of `busy_ns_per_hit`

Third survey of the unit `ebs-hit-path` on c-ebs-6: twenty runs of the correctness
command's measure run from the build that holds the count of busy turns, each read for
`busy_ns_per_hit` from the measure's own line `BUSY`, and twenty control runs from the
build of the parent commit, which holds no count. The figures state what the count costs
the hit rate, how `busy_ns_per_hit` moves with the hit count, what the owner's thread
and the process's other threads spend, and the block count a session needs at a given
`min_effect`.

What the survey reads:

- The count does not move the hit rate beyond the noise of the two sets: 15,302.0 hits
  a second with the count and 15,307.4 without it, 0.22 of one run's standard deviation
  apart.
- `busy_ns_per_hit` is 59,523.6 nanoseconds at the mean run, with a standard deviation
  of 0.000892 on the log scale. A null session takes 12 blocks at a `min_effect` of
  0.003, of 0.005 and of 0.01.
- `busy_ns_per_hit` moves with the hit count. The correlation of their logs is -0.805,
  beside -0.998 for `cpu_ns_per_hit` in the second survey. `busy_ns` rises with the
  hits, and so does the busy share.
- The owner's thread spends the whole interval on the processor, and the process's
  other threads spend 31 microseconds beside it in 60 seconds.

## What ran

- The command, twenty times one after another for each set: the check's `verify --bytes
  68719476736 --seed 1 --limit-s 5400`, the arguments of `commands.correctness` in
  `project.toml`, with the cell's environment and `KESTRIKE_ALLOW_NO_IOMMU=1`. No
  reader, profiler or other tool ran beside a run.
- The busy set: commit `4a457744a99ff8da4c87e1377733d386c2c0c19b` of this contract's
  branch, which adds the count to the timed loop of the cell's harness. `check build
  --survey` built it in 1,343 seconds, and the measure executable has SHA-256
  `b4ec83ed…2239f2` in every run's record.
- The control set: that commit's parent, `b197769b1dd7cc004e5ebcd00f29860525ed3418`,
  built the same way in 1,350 seconds, with the measure's SHA-256 `42062a72…9c34e2`.
  Between the two commits, the sources of the measure differ in six files of the cell's
  harness under `storage/device/spdk/hardware_tests/cell/`: `timed.rs`, which holds the
  count, and `ops.rs`, `phases.rs`, `record.rs`, `measure.rs` and `inputs.rs`, which
  carry it to the `BUSY` line.
- The workload: the short workload, seed 1 (SHA-256 `54e4ab8d…83bb78` in every record
  of both sets), under the shape record (SHA-256 `4d0d730f…8b6e99`).
- The host: c-ebs-6, 96 processors (CPU part `0xd4f`), kernel `6.12.115`, with the
  fingerprint digest `project.toml` pins, read ahead of each set's build. The forty
  runs ran in one boot. Before each run the one-minute load was read every 30 seconds
  until it stood at or under 0.25, and each run started behind a reading of 0.06 to
  0.25. The load a run's record reads at its end was 0.73 to 1.12.
- Each of the forty runs exited 0, and each run's saturation held hits alone: no
  `miss`, `refused` or `error` get row. One run took 74.25 to 74.48 seconds of wall
  time, with the median 74.34 in each set. The busy set spans 55.3 minutes from its
  first start to its last end and the control set 54.6 minutes. The control set started
  24.9 minutes behind the busy set's last end. No run was repeated.

## How each value is read

- The measure prints one line `BUSY` beside exit 0, behind its `MEASURE` lines and ahead
  of `RECORD`, and `policy.md` states its members. `busy_ns` is the summed length of
  the saturation loop's busy turns. `busy_turns` and `idle_turns` count the turns.
  `hits` counts the saturation's gets that read `hit`. `span_us` is the phase's
  `end_us` less its `begin_us`. `cpu_ns` and `owner_cpu_ns` are the processor time of
  the process and of the owner's thread, each read ahead of the timed loop's call and
  behind its return.
- `busy_ns_per_hit` is `busy_ns` divided by `hits`.
- The hit rate is `hits` over the span, in hits a second. The busy share is `busy_ns`
  over the span.
- The idle turn's mean length is the span less `busy_ns`, divided by `idle_turns`. The
  idle time a hit is the same difference divided by `hits`, so the span over the hits
  is `busy_ns_per_hit` plus the idle time a hit.
- `hit_throughput` and `fill_throughput` are the `value` of the run's `MEASURE` lines
  `ebs.hit-throughput` and `ebs.fill-throughput`, in bytes a second.
- A run of the busy set counts where six things hold. Its last line is `exit 0`. It
  holds exactly one `BUSY` line, behind the `MEASURE` lines and ahead of `RECORD`. On
  that line `phase` reads `saturation`, and `busy_ns`, `cpu_ns` and `owner_cpu_ns` are
  numbers. Its `hits` equal the hits on `verify`'s last line. Its `span_us` is from
  60,000,000 to 60,010,000. The real-time span and the monotonic span between the
  clock readings around the run differ by at most one second. All twenty runs count.
- A run of the control set prints no `BUSY` line. It counts where its last line is
  `exit 0`, `verify`'s last line names no error row, and its clocks show no jump. Its
  hits are those of `verify`'s last line, and its span is `span_us` of `generator` in
  its `RECORD`, the member that equals the `BUSY` line's `span_us` in every run of the
  busy set. All twenty runs count.
- The rules of a run that counts and the test of the hit rate below were written before
  the runs.

These records hold each samples file's digest and no samples file, so `hit_p99_us` is
not read here. `noise.md` holds its noise from the first survey.

## The twenty runs

`sd` is the standard deviation of the natural log of the twenty values, with the divisor
19. The first table holds the counts of each run's `BUSY` line with `busy_ns_per_hit`,
the hit rate and the busy share.

| Run | `busy_ns` | `busy_turns` | `idle_turns` | `hits` | Span, microseconds | `busy_ns_per_hit` | Hits a second | Busy share |
|---|---|---|---|---|---|---|---|---|
| 1 | 54,668,971,000 | 228,128 | 31,795,192 | 918,106 | 60,000,650 | 59,545.380 | 15,301.6 | 0.9111 |
| 2 | 54,647,243,000 | 227,430 | 31,903,717 | 917,619 | 60,000,941 | 59,553.304 | 15,293.4 | 0.9108 |
| 3 | 54,670,294,000 | 230,254 | 31,757,579 | 919,389 | 60,000,801 | 59,463.724 | 15,322.9 | 0.9112 |
| 4 | 54,619,794,000 | 228,187 | 32,062,580 | 918,151 | 60,000,576 | 59,488.901 | 15,302.4 | 0.9103 |
| 5 | 54,697,727,000 | 231,746 | 31,604,736 | 918,971 | 60,000,949 | 59,520.624 | 15,315.9 | 0.9116 |
| 6 | 54,638,633,000 | 228,362 | 31,919,740 | 918,954 | 60,000,771 | 59,457.419 | 15,315.7 | 0.9106 |
| 7 | 54,670,474,000 | 227,457 | 31,772,704 | 918,298 | 60,001,015 | 59,534.567 | 15,304.7 | 0.9112 |
| 8 | 54,621,316,000 | 227,656 | 32,046,355 | 917,768 | 60,000,997 | 59,515.385 | 15,295.9 | 0.9103 |
| 9 | 54,647,673,000 | 229,687 | 31,664,022 | 918,977 | 60,000,484 | 59,465.768 | 15,316.2 | 0.9108 |
| 10 | 54,653,308,000 | 226,850 | 31,901,929 | 916,894 | 60,000,578 | 59,607.008 | 15,281.4 | 0.9109 |
| 11 | 54,544,800,000 | 222,852 | 32,531,588 | 915,541 | 60,000,563 | 59,576.578 | 15,258.9 | 0.9091 |
| 12 | 54,629,431,000 | 227,314 | 32,016,773 | 917,634 | 60,000,807 | 59,532.919 | 15,293.7 | 0.9105 |
| 13 | 54,571,367,000 | 226,714 | 32,414,122 | 917,490 | 60,000,943 | 59,478.977 | 15,291.3 | 0.9095 |
| 14 | 54,577,470,000 | 224,378 | 32,245,191 | 916,694 | 60,000,899 | 59,537.283 | 15,278.0 | 0.9096 |
| 15 | 54,627,040,000 | 226,601 | 32,046,599 | 916,932 | 60,001,017 | 59,575.890 | 15,281.9 | 0.9104 |
| 16 | 54,617,163,000 | 225,237 | 32,111,458 | 917,170 | 60,000,043 | 59,549.661 | 15,286.2 | 0.9103 |
| 17 | 54,640,891,000 | 226,012 | 31,924,117 | 916,501 | 60,000,972 | 59,619.020 | 15,274.8 | 0.9107 |
| 18 | 54,825,654,000 | 241,799 | 30,753,315 | 922,788 | 60,000,869 | 59,413.055 | 15,379.6 | 0.9137 |
| 19 | 54,754,264,000 | 235,367 | 31,242,781 | 920,514 | 60,000,929 | 59,482.272 | 15,341.7 | 0.9126 |
| 20 | 54,684,794,000 | 231,583 | 31,662,955 | 918,231 | 60,001,062 | 59,554.506 | 15,303.6 | 0.9114 |
| mean | 54,650,415,350.0 | 228,680.7 | 31,868,872.6 | 918,131.1 | 60,000,793.3 | 59,523.612 | 15,302.0 | 0.9108 |
| median | 54,644,067,000.0 | 227,556.5 | 31,911,728.5 | 917,937.0 | 60,000,884.0 | 59,533.743 | 15,298.7 | 0.9107 |
| `sd` | 0.001133 | 0.017903 | 0.012306 | 0.001720 | 0.000004 | 0.000892 | 0.001719 | 0.001132 |
| least | 54,544,800,000 | 222,852 | 30,753,315 | 915,541 | 60,000,043 | 59,413.055 | 15,258.9 | 0.9091 |
| most | 54,825,654,000 | 241,799 | 32,531,588 | 922,788 | 60,001,062 | 59,619.020 | 15,379.6 | 0.9137 |

The second table holds the two processor times, their difference, the idle turn's mean
length, the busy turns a hit and the two throughputs.

| Run | `cpu_ns` | `owner_cpu_ns` | `cpu_ns` less `owner_cpu_ns` | Idle turn, nanoseconds | Busy turns a hit | `hit_throughput` | `fill_throughput` |
|---|---|---|---|---|---|---|---|
| 1 | 60,002,553,724 | 60,002,522,492 | 31,232 | 167.69 | 0.2485 | 1,052,000,849 | 880,321,041 |
| 2 | 60,003,278,977 | 60,003,250,216 | 28,761 | 167.81 | 0.2478 | 1,051,476,765 | 880,598,275 |
| 3 | 60,002,468,525 | 60,002,437,600 | 30,925 | 167.85 | 0.2504 | 1,053,413,797 | 880,670,832 |
| 4 | 60,002,445,823 | 60,002,415,776 | 30,047 | 167.82 | 0.2485 | 1,052,055,829 | 880,901,842 |
| 5 | 60,002,917,364 | 60,002,887,245 | 30,119 | 167.80 | 0.2522 | 1,052,975,760 | 880,858,435 |
| 6 | 60,002,713,271 | 60,002,684,090 | 29,181 | 167.99 | 0.2485 | 1,052,960,424 | 880,696,788 |
| 7 | 60,002,570,670 | 60,002,540,385 | 30,285 | 167.77 | 0.2477 | 1,052,247,154 | 880,685,799 |
| 8 | 60,003,123,107 | 60,003,089,313 | 33,794 | 167.87 | 0.2481 | 1,051,645,933 | 880,438,428 |
| 9 | 60,002,590,711 | 60,002,560,368 | 30,343 | 169.05 | 0.2499 | 1,052,984,862 | 880,499,974 |
| 10 | 60,002,319,206 | 60,002,286,513 | 32,693 | 167.62 | 0.2474 | 1,050,612,261 | 880,771,635 |
| 11 | 60,002,692,811 | 60,002,661,233 | 31,578 | 167.71 | 0.2434 | 1,049,106,953 | 880,450,926 |
| 12 | 60,002,714,132 | 60,002,681,702 | 32,430 | 167.77 | 0.2477 | 1,051,497,434 | 880,292,267 |
| 13 | 60,002,943,891 | 60,002,912,234 | 31,657 | 167.51 | 0.2471 | 1,051,295,282 | 880,198,008 |
| 14 | 60,003,028,686 | 60,002,998,107 | 30,579 | 168.19 | 0.2448 | 1,050,363,829 | 880,279,396 |
| 15 | 60,003,361,671 | 60,003,333,037 | 28,634 | 167.69 | 0.2471 | 1,050,653,820 | 880,172,838 |
| 16 | 60,002,504,163 | 60,002,473,635 | 30,528 | 167.63 | 0.2456 | 1,050,943,123 | 880,286,210 |
| 17 | 60,003,001,959 | 60,002,970,077 | 31,882 | 167.90 | 0.2466 | 1,050,170,161 | 880,090,336 |
| 18 | 60,002,489,118 | 60,002,459,693 | 29,425 | 168.28 | 0.2620 | 1,057,385,377 | 881,220,604 |
| 19 | 60,003,304,875 | 60,003,273,338 | 31,537 | 167.93 | 0.2557 | 1,054,675,786 | 880,666,474 |
| 20 | 60,002,814,312 | 60,002,776,953 | 37,359 | 167.90 | 0.2522 | 1,052,138,563 | 880,433,694 |
| mean | 60,002,791,849.8 | 60,002,760,700.3 | 31,149.5 | 167.89 | 0.2491 | 1,052,030,198.1 | 880,526,690.1 |
| median | 60,002,713,701.5 | 60,002,682,896.0 | 30,752.0 | 167.81 | 0.2480 | 1,051,823,391.0 | 880,475,450.0 |
| `sd` | 0.000005 | 0.000005 | 0.060870 | 0.001955 | 0.016270 | 0.001708 | 0.000325 |
| least | 60,002,319,206 | 60,002,286,513 | 28,634 | 167.51 | 0.2434 | 1,049,106,953 | 880,090,336 |
| most | 60,003,361,671 | 60,003,333,037 | 37,359 | 169.05 | 0.2620 | 1,057,385,377 | 881,220,604 |

The twenty values of `busy_ns_per_hit` lie within 0.35 percent of their mean from least
to most, those of `hits` within 0.79 percent, those of `busy_ns` within 0.51 percent,
those of `hit_throughput` within 0.79 percent and those of `fill_throughput` within 0.13
percent. The standard deviation of `busy_ns_per_hit` taken from the differences of
neighbouring runs is 0.000908, beside 0.000892 over all twenty, so the values show no
trend inside the 55 minutes.

## The count and the hit rate

The test as it was written before the runs: the count passes where the busy set's mean
hit rate lies within one run's standard deviation of the second survey's mean, from
15,305 to 15,341 hits a second. Outside that bound a control set runs from the parent's
build, because the second survey's build stands a merge of `main` below the count's
commit and ran with a reader beside each run. The count is then held to the same bound
around the control set's mean, with the noise of the two sets.

- The busy set reads 15,302.0 hits a second, 21.2 under the second survey's 15,323.2
  and 3.0 under the bound. So the control set ran.
- The control set reads 15,307.4 hits a second, 15.7 under the second survey's mean.
  Three quarters of the busy set's distance from the second survey stands in the build
  with no count.

The third table holds each run's hit rate in the two sets, with the control set's hits
and span.

| Run | Busy set, hits a second | Control set, `hits` | Control set, span, microseconds | Control set, hits a second |
|---|---|---|---|---|
| 1 | 15,301.6 | 920,118 | 60,000,548 | 15,335.2 |
| 2 | 15,293.4 | 920,112 | 60,000,908 | 15,335.0 |
| 3 | 15,322.9 | 918,818 | 60,000,824 | 15,313.4 |
| 4 | 15,302.4 | 919,706 | 60,000,534 | 15,328.3 |
| 5 | 15,315.9 | 920,163 | 60,001,146 | 15,335.8 |
| 6 | 15,315.7 | 918,412 | 60,000,928 | 15,306.6 |
| 7 | 15,304.7 | 919,060 | 60,000,699 | 15,317.5 |
| 8 | 15,295.9 | 918,850 | 60,001,551 | 15,313.8 |
| 9 | 15,316.2 | 919,534 | 60,001,601 | 15,325.2 |
| 10 | 15,281.4 | 918,136 | 60,001,352 | 15,301.9 |
| 11 | 15,258.9 | 920,602 | 60,000,857 | 15,343.1 |
| 12 | 15,293.7 | 917,801 | 60,000,390 | 15,296.6 |
| 13 | 15,291.3 | 917,708 | 60,000,609 | 15,295.0 |
| 14 | 15,278.0 | 917,314 | 60,001,025 | 15,288.3 |
| 15 | 15,281.9 | 917,820 | 60,001,012 | 15,296.7 |
| 16 | 15,286.2 | 917,496 | 60,000,640 | 15,291.4 |
| 17 | 15,274.8 | 915,145 | 60,000,863 | 15,252.2 |
| 18 | 15,379.6 | 917,314 | 60,000,750 | 15,288.4 |
| 19 | 15,341.7 | 917,318 | 60,000,895 | 15,288.4 |
| 20 | 15,303.6 | 917,745 | 60,000,278 | 15,295.7 |
| mean | 15,302.0 | 918,458.6 | 60,000,870.5 | 15,307.4 |
| median | 15,298.7 | 918,274.0 | 60,000,860.0 | 15,304.3 |
| `sd` | 0.001719 | 0.001461 | 0.000006 | 0.001460 |
| least | 15,258.9 | 915,145 | 60,000,278 | 15,252.2 |
| most | 15,379.6 | 920,602 | 60,001,601 | 15,343.1 |

The busy set against the control set:

- The difference of the two means is 5.4 hits a second, 0.036 percent of the control
  set's mean, with the busy set below.
- One run's standard deviation on the log scale is 0.001719 in the busy set and
  0.001460 in the control set, 0.001595 for the two pooled. One pooled standard
  deviation on either side of the control set's mean is 15,283.0 to 15,331.9 hits a
  second. The busy set's mean stands inside that bound: the difference is 0.22 of one
  run's standard deviation.
- The standard error of the difference of two means of twenty, with each set's own
  noise, is 0.000504 on the log scale. The difference is 0.71 of it. Welch's test gives
  a two-sided p of 0.485, and a permutation of the forty runs gives 0.488. The busy run
  reads above the control run in 158 of the 400 pairs of one run from each set.
- The 95 percent interval of the difference runs from 21.1 hits a second under the
  control set to 10.2 above it, from -0.138 to +0.067 percent.

So the count does not move the hit rate beyond the noise of the two sets. The forty
runs resolve no cost under 0.14 percent.

What the test leaves open:

- The sets ran one behind the other, not in turns. The control set's rate falls through
  its twenty runs, from 15,321.3 hits a second in its first ten to 15,293.6 in its last
  ten, and the correlation of ln rate with the run's number is -0.762. That fall of 27.7
  hits a second is five times the difference between the sets. The busy set shows no
  such trend: 15,305.0 and 15,299.0, with a correlation of +0.070.
- `hit_throughput` reads as the hit rate does: 0.034 percent lower with the count, 0.69
  standard errors.
- `fill_throughput` differs between the sets. It reads 880,526,690 bytes a second with
  the count and 880,974,240 with none, 0.051 percent lower, which is 4.9 standard
  errors and a twentieth of the 1 percent its guardrail allows. The fills run in the
  load phase, through the same timed loop and its count. The control set started 80
  minutes behind the busy set, and the second survey's 880,650,505 stands between the
  two, so these runs do not say whether the difference is the count's or the hour's.

## What the runs show

**The owner's thread polls with no sleep.** `owner_cpu_ns` over the span is 1.000025 to
1.000041 in the twenty runs. It stands 1.5 to 2.4 milliseconds above the span in every
run: its two readings stand ahead of the timed loop's call and behind its return, and
the span runs from the phase's `begin_us` to its `end_us`. `/usr/bin/time -v` reads 99
or 100 percent of one processor over each whole run.

**The owner's thread carries the process's processor time.** `cpu_ns` less
`owner_cpu_ns` is 28,634 to 37,359 nanoseconds a run, with the mean 31,150. That is 0.5
to 0.6 millionths of the span and 0.03 nanoseconds a hit. These runs show no work of the
other threads that `busy_ns` on the owner's thread leaves out.

**The turns.** A run holds 31.0 to 32.8 million turns, and 222,852 to 241,799 of them
are busy. That is 0.2434 to 0.2620 busy turns a hit, with the mean 0.2491: one busy
turn holds 3.82 to 4.11 hits and lasts 239 microseconds at the mean. The busy share is
0.9108, from 0.9091 to 0.9137.

**The idle turn.** Its mean length is 167.89 nanoseconds, from 167.51 to 169.05 across
the runs, with an `sd` of 0.001955. The control set's build counts no turns, so these
runs hold no idle turn's length with no count in the loop. What the count costs an idle
turn is read through the test of the hit rate alone.

**The rate against the volume's.** The busy set's 15,302.0 hits a second are 95.6
percent of the 16,000 operations a second the volume serves, from 95.4 to 96.1 percent
across the runs. The control set's 15,307.4 are 95.7 percent, and the second survey's
15,323.2 were 95.8.

**`busy_ns_per_hit` moves with the hit count.** The correlations over the twenty runs,
each with its 95 percent interval:

| Pair | Correlation | Interval |
|---|---|---|
| ln `busy_ns_per_hit` with ln `hits` | -0.805 | -0.920 to -0.563 |
| ln `cpu_ns_per_hit` with ln `verified_hits`, in the second survey | -0.998 | |
| ln `busy_ns` with ln `hits` | +0.884 | +0.726 to +0.954 |
| The busy share with `hits` | +0.885 | +0.727 to +0.954 |
| `busy_ns_per_hit` with the hit rate | -0.805 | -0.920 to -0.563 |
| ln idle time a hit with ln `hits` | -0.912 | -0.965 to -0.788 |
| ln `busy_ns_per_hit` with ln idle time a hit | +0.492 | +0.063 to +0.767 |
| ln busy turns a hit with ln `hits` | +0.944 | +0.861 to +0.978 |

- Of the variance of ln `busy_ns_per_hit`, 64.8 percent goes with ln `hits` and 35.2
  percent stands apart from it, where 0.4 percent stood apart for `cpu_ns_per_hit`. The
  correlation is -0.844 to -0.740 with any one run left out, -0.748 without runs 18 and
  19, the two of most hits, and -0.832 over the differences of neighbouring runs. The
  rank correlation is -0.785.
- `busy_ns` is not a fixed part of the interval. It rises 0.583 percent for each
  percent more hits, with the interval 0.430 to 0.735. A rise of 1 percent is a metric
  that stands apart from the hit count, and no rise is a time that is the same whatever
  the hits, as `cpu_ns` was in the second survey. So `busy_ns_per_hit` falls 0.417
  percent for each percent more hits. Over one standard deviation of the hits, 0.001720,
  that is 0.000718 on the log scale, 0.14 of a `min_effect` of 0.005.
- The cost of a hit on the owner's thread does not set the hit count alone. A thread
  whose cost alone held the hits down would not wait longer in the runs of fewer hits.
  Here it does, and the busy share rises with the hits: it is 0.9102 in the ten runs of
  least hits and 0.9115 in the ten of most. The run of least hits, run 11, leaves 5,959
  nanoseconds idle a hit, and the run of most, run 18, leaves 5,608. The hits fall 1.55
  percent for each percent of `busy_ns_per_hit`, with the interval 0.99 to 2.12, where
  the cost alone gives 0.91, the busy share.
- The span over the hits is `busy_ns_per_hit` plus the idle time a hit. To first order
  the variance of ln `hits` divides into 22.1 percent from the busy time a hit, 46.4
  percent from the idle time a hit and 31.5 percent from the two moving together.
- A run of more hits holds more busy turns a hit, so each of its busy turns holds fewer
  hits. The `BUSY` lines do not say why the busy time a hit and the idle time a hit rise
  together.

## The noise of one block and the block count

`s` is the noise of one block contrast. This file takes `s` as the `sd` of
`busy_ns_per_hit`: `s` = 0.000892, beside 0.001170 for `cpu_ns_per_hit` in the second
survey. That is the survey's approximation, as in `noise.md`. The calibration measures
`s` itself, as 1.4826 times the median absolute deviation of the block contrasts of its
eight null sessions, which span `measure.spread_hours`.

A null session takes `c = max(12, ceil(70 · (s / m)²))` blocks, with
`m = -ln(1 - min_effect)` for a metric where lower is better.

| `min_effect` | `m` | `70 · (s / m)²` | `c` | Nanoseconds a hit at the mean run |
|---|---|---|---|---|
| 0.003 | 0.003005 | 6.16 | 12 | 178.6 |
| 0.005 | 0.005013 | 2.21 | 12 | 297.6 |
| 0.01 | 0.010050 | 0.55 | 12 | 595.2 |

At each of the three, `c` is 12, the least count. The next table gives how far the
calibration's `s` may stand above the survey's before `c` leaves 12, before it passes
`measure.max_blocks` of 60, and before it passes 240, four times that, where the row
ends as `no-resolution`.

| `min_effect` | `s` where `c` leaves 12 | times 0.000892 | `s` where `c` passes 60 | times 0.000892 | `s` where `c` passes 240 | times 0.000892 |
|---|---|---|---|---|---|---|
| 0.003 | 0.001244 | 1.40 | 0.002782 | 3.12 | 0.005563 | 6.24 |
| 0.005 | 0.002075 | 2.33 | 0.004641 | 5.21 | 0.009281 | 10.41 |
| 0.01 | 0.004161 | 4.67 | 0.009305 | 10.44 | 0.018610 | 20.87 |

At the mean run a `design_effect` of 0.0075 is 446 nanoseconds a hit. A
`max_block_regression` of 0.05 is 0.0513 on the contrast scale, 57.5 times `s`. An
allowance of 1 percent is 5.9 times the `sd` of `hit_throughput`, 5.8 times that of
`verified_hits` and 30.9 times that of `fill_throughput`.

`policy.md` holds `min_effect`, `design_effect` and `max_block_regression` as
provisional until the enrollment's calibration reads its own noise. This file sets none
of them.

## Limits

- Twenty runs a set, one seed, one build a set, one boot and one volume, inside 55
  minutes a set. The figures hold no drift over hours, no second seed and no second
  build of either tree.
- The correlations rest on twenty runs of one build: the interval of -0.805 runs from
  -0.920 to -0.563. They show how `busy_ns_per_hit` moves with the hits between runs of
  one build. They do not show how it moves where a change of the surface moves the
  hits.
- The two sets ran one behind the other, and the control set's rate fell by more inside
  its 55 minutes than the sets differ. The test of the hit rate holds the count to the
  noise of the two sets, 0.14 percent at the interval's end, and to no smaller cost.
- These runs hold no idle turn's length with no count in the loop, and no reading that
  separates the count's cost from the hour's in `fill_throughput`.
- `s` is taken as `sd`. The calibration's `s` holds two builds and a spread of hours,
  and it decides the block count. At a `min_effect` of 0.003, `c` leaves 12 once that
  `s` stands 40 percent above the survey's.
- The runs of the busy set started 146 to 199 seconds apart, each behind a load of 0.25
  or under. A session's measured runs follow one another with no wait for the load
  between them.
- The loop's readings are whole microseconds. A busy turn's length is the difference of
  two readings and is 239 microseconds at the mean, so one turn is good to one
  microsecond.
- Which part of a busy turn is the surface's is not read here. `profile.md` holds the
  first survey's samples of the saturation, of an earlier build with no count, and a
  sample there names no turn.
- The volume's rate of 16,000 operations a second is the campaign's record of its raw
  ceiling sets, taken apart from these runs. This survey ran no raw set.

Each run's output and record, each samples file's digest, the clock, load and boot
readings around each run, and the program that made the figures with its output stand
in the campaign's records of this unit, outside this repository.
