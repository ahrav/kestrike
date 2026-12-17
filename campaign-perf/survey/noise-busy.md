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
readings around each run, and the program that made the figures stand in the campaign's
records of this unit, outside this repository. The appendix holds that program's output.

## Appendix: the program's output

The program reads the forty run files with the clock, load and boot readings beside
them, and prints the lines below. `busy` names the set with the count and `control` the
set with none. `sd_ln` is the standard deviation of the natural log with the divisor
19, `neighbour_sd_ln` is that figure taken from the differences of neighbouring runs,
and `se` is a standard error.

```text
== 0. the records
entries 252; run-busy files 20; run-control files 20; files of a repeated try 0
busy runs that count by the six rules written before the runs: 20 of 20
control runs that count by their three rules: 20 of 20
boot ids ahead of the forty runs: 1 distinct
control's first start less the busy set's last end: 24.9 minutes

== 1. the twenty BUSY lines
run busy_ns busy_turns idle_turns hits span_us cpu_ns owner_cpu_ns
1 54668971000 228128 31795192 918106 60000650 60002553724 60002522492
2 54647243000 227430 31903717 917619 60000941 60003278977 60003250216
3 54670294000 230254 31757579 919389 60000801 60002468525 60002437600
4 54619794000 228187 32062580 918151 60000576 60002445823 60002415776
5 54697727000 231746 31604736 918971 60000949 60002917364 60002887245
6 54638633000 228362 31919740 918954 60000771 60002713271 60002684090
7 54670474000 227457 31772704 918298 60001015 60002570670 60002540385
8 54621316000 227656 32046355 917768 60000997 60003123107 60003089313
9 54647673000 229687 31664022 918977 60000484 60002590711 60002560368
10 54653308000 226850 31901929 916894 60000578 60002319206 60002286513
11 54544800000 222852 32531588 915541 60000563 60002692811 60002661233
12 54629431000 227314 32016773 917634 60000807 60002714132 60002681702
13 54571367000 226714 32414122 917490 60000943 60002943891 60002912234
14 54577470000 224378 32245191 916694 60000899 60003028686 60002998107
15 54627040000 226601 32046599 916932 60001017 60003361671 60003333037
16 54617163000 225237 32111458 917170 60000043 60002504163 60002473635
17 54640891000 226012 31924117 916501 60000972 60003001959 60002970077
18 54825654000 241799 30753315 922788 60000869 60002489118 60002459693
19 54754264000 235367 31242781 920514 60000929 60003304875 60003273338
20 54684794000 231583 31662955 918231 60001062 60002814312 60002776953

run busy_ns_per_hit hits_a_second busy_share busy_turns_a_hit busy_turn_ns idle_turn_ns idle_ns_per_hit
1 59545.380 15301.601 0.911140 0.2485 239641.7 167.69 5807.259
2 59553.304 15293.410 0.910773 0.2478 240281.6 167.81 5834.336
3 59463.724 15322.945 0.911159 0.2504 237434.7 167.85 5797.880
4 59488.901 15302.370 0.910321 0.2485 239364.2 167.82 5860.454
5 59520.624 15315.941 0.911614 0.2522 236024.5 167.80 5770.826
6 59457.419 15315.703 0.910632 0.2485 239263.2 167.99 5835.045
7 59534.567 15304.708 0.911159 0.2477 240355.2 167.77 5804.805
8 59515.385 15295.879 0.910340 0.2481 239929.2 167.87 5861.700
9 59465.768 15316.160 0.910787 0.2499 237922.4 169.05 5824.750
10 59607.008 15281.419 0.910880 0.2474 240922.7 167.62 5831.939
11 59576.578 15258.873 0.909071 0.2434 244758.0 167.71 5959.059
12 59532.919 15293.694 0.910478 0.2477 240325.9 167.77 5853.506
13 59478.977 15291.260 0.909508 0.2471 240705.8 167.51 5917.859
14 59537.283 15278.004 0.909611 0.2448 243239.0 168.19 5916.292
15 59575.890 15281.941 0.910435 0.2471 241071.5 167.69 5860.824
16 59549.661 15286.156 0.910285 0.2456 242487.5 167.63 5869.010
17 59619.020 15274.769 0.910667 0.2466 241761.0 167.90 5848.418
18 59413.055 15379.577 0.913748 0.2620 226740.6 168.28 5608.238
19 59482.272 15341.662 0.912557 0.2557 232633.6 167.93 5699.712
20 59554.506 15303.579 0.911397 0.2522 236134.8 167.90 5789.685

run owner_cpu_ns_over_span cpu_ns_less_owner_cpu_ns hit_throughput fill_throughput
1 1.000031 31232 1052000849 880321041
2 1.000038 28761 1051476765 880598275
3 1.000027 30925 1053413797 880670832
4 1.000031 30047 1052055829 880901842
5 1.000032 30119 1052975760 880858435
6 1.000032 29181 1052960424 880696788
7 1.000025 30285 1052247154 880685799
8 1.000035 33794 1051645933 880438428
9 1.000035 30343 1052984862 880499974
10 1.000028 32693 1050612261 880771635
11 1.000035 31578 1049106953 880450926
12 1.000031 32430 1051497434 880292267
13 1.000033 31657 1051295282 880198008
14 1.000035 30579 1050363829 880279396
15 1.000039 28634 1050653820 880172838
16 1.000041 30528 1050943123 880286210
17 1.000033 31882 1050170161 880090336
18 1.000027 29425 1057385377 881220604
19 1.000039 31537 1054675786 880666474
20 1.000029 37359 1052138563 880433694

busy_ns_per_hit
    mean 59523.612  median 59533.743  least 59413.055  most 59619.020
    sd_ln 0.000892  neighbour_sd_ln 0.000908  least to most over mean 0.346 percent
busy_ns
    mean 54650415350.0  median 54644067000.0  least 54544800000.0  most 54825654000.0
    sd_ln 0.001133  neighbour_sd_ln 0.000874  least to most over mean 0.514 percent
hits
    mean 918131.10  median 917937.00  least 915541.00  most 922788.00
    sd_ln 0.001720  neighbour_sd_ln 0.001470  least to most over mean 0.789 percent
span_us
    mean 60000793.3  median 60000884.0  least 60000043.0  most 60001062.0
    sd_ln 0.000004  neighbour_sd_ln 0.000004  least to most over mean 0.002 percent
hits a second
    mean 15301.983  median 15298.740  least 15258.873  most 15379.577
    sd_ln 0.001719  neighbour_sd_ln 0.001471  least to most over mean 0.789 percent
busy share, busy_ns over the span
    mean 0.910828  median 0.910720  least 0.909071  most 0.913748
    sd_ln 0.001132  neighbour_sd_ln 0.000874  least to most over mean 0.513 percent
busy_turns
    mean 228680.7  median 227556.5  least 222852.0  most 241799.0
    sd_ln 0.017903  neighbour_sd_ln 0.014017  least to most over mean 8.285 percent
idle_turns
    mean 31868872.6  median 31911728.5  least 30753315.0  most 32531588.0
    sd_ln 0.012306  neighbour_sd_ln 0.009515  least to most over mean 5.580 percent
busy turns a hit
    mean 0.2491  median 0.2480  least 0.2434  most 0.2620
    sd_ln 0.016270  neighbour_sd_ln 0.012633  least to most over mean 7.476 percent
mean length of a busy turn, ns
    mean 239049.8  median 240105.4  least 226740.6  most 244758.0
    sd_ln 0.016845  neighbour_sd_ln 0.013243  least to most over mean 7.537 percent
mean length of an idle turn, ns: the span less busy_ns, over idle_turns
    mean 167.89  median 167.81  least 167.51  most 169.05
    sd_ln 0.001955  neighbour_sd_ln 0.002091  least to most over mean 0.920 percent
idle ns a hit: the span less busy_ns, over hits
    mean 5827.580  median 5834.691  least 5608.238  most 5959.059
    sd_ln 0.013185  neighbour_sd_ln 0.010224  least to most over mean 6.020 percent
cpu_ns
    mean 60002791849.8  median 60002713701.5  least 60002319206.0  most 60003361671.0
    sd_ln 0.000005  neighbour_sd_ln 0.000006  least to most over mean 0.002 percent
owner_cpu_ns
    mean 60002760700.3  median 60002682896.0  least 60002286513.0  most 60003333037.0
    sd_ln 0.000005  neighbour_sd_ln 0.000006  least to most over mean 0.002 percent
owner_cpu_ns over the span
    mean 1.000033  median 1.000033  least 1.000025  most 1.000041
    sd_ln 0.000004  neighbour_sd_ln 0.000005  least to most over mean 0.002 percent
hit_throughput
    mean 1052030198.1  median 1051823391.0  least 1049106953.0  most 1057385377.0
    sd_ln 0.001708  neighbour_sd_ln 0.001465  least to most over mean 0.787 percent
fill_throughput
    mean 880526690.1  median 880475450.0  least 880090336.0  most 881220604.0
    sd_ln 0.000325  neighbour_sd_ln 0.000270  least to most over mean 0.128 percent
cpu_ns less owner_cpu_ns, ns a run
    mean 31149.5  median 30752.0  least 28634  most 37359
    over the span, in millionths: 0.477 to 0.623; ns a hit 0.034
owner_cpu_ns less the span, ns a run: least 1525385  most 2430635  mean 1967400.4
turns a run: 30995114 to 32754440; hits a busy turn: mean 4.016  least 3.816  most 4.108

== 2. the rate test
busy: commit 4a457744a99ff8da4c87e1377733d386c2c0c19b
busy: measure sha256 b4ec83ed158bf94dbddcf9db9ff2e0971715ec651af5e311db8db94d622239f2
busy: workload sha256 54e4ab8d39971853507b18a4e13c26fe575d6e460a43766f0114ca88b783bb78
busy: shape sha256 4d0d730f60cb0a12dcafc27f1eb9b4cfcc1de8c3af2c26f0de402564da8b6e99
busy: wall seconds least 74.25 median 74.34 most 74.48
busy: user seconds 72.47 to 73.41; system 0.89 to 1.91; percent of one processor 99 100
busy: first start to last end 55.3 minutes; starts 146 to 199 s apart
busy: load ahead of a run 0.16 to 0.25; waits of 30 s 42; load at a run's end 0.74 to 1.06
busy: clocks, real span less monotonic span, at most 0.006 s
busy: the owner's processor, distinct numbers 17
busy: rate mean 15301.983  median 15298.740  least 15258.873  most 15379.577
busy: rate sd_ln 0.001719  neighbour_sd_ln 0.001471
busy: rate, first ten runs 15305.014, last ten 15298.952; pearson of ln rate with run number +0.070
busy: hits mean 918131.10  sd_ln 0.001720
busy: hit_throughput mean 1052030198.1  sd_ln 0.001708
busy: fill_throughput mean 880526690.1  sd_ln 0.000325
second survey: mean 15323.170, one run's sd_ln 0.001162
the bound written before the runs, 15305 to 15341, holds the busy set's mean 15301.983: False
busy less the second survey: -21.187 hits a second, -0.1383 in a hundred,
    -1.191 of one run's sd there, -3.765 se of a difference of two means of twenty at 0.000367
busy set's mean over the volume's 16000 operations a second: 0.9564; least run 0.9537, most 0.9612
control: commit b197769b1dd7cc004e5ebcd00f29860525ed3418
control: measure sha256 42062a72b28dae7816b2c6c04e7742aa3474faacc3e9db0ebec9bda9779c34e2
control: workload sha256 54e4ab8d39971853507b18a4e13c26fe575d6e460a43766f0114ca88b783bb78
control: shape sha256 4d0d730f60cb0a12dcafc27f1eb9b4cfcc1de8c3af2c26f0de402564da8b6e99
control: wall seconds least 74.31 median 74.34 most 74.43
control: user seconds 72.43 to 73.84; system 0.54 to 1.91; percent of one processor 99 100
control: first start to last end 54.6 minutes; starts 139 to 219 s apart
control: load ahead of a run 0.06 to 0.25; waits of 30 s 31; load at a run's end 0.73 to 1.12
control: clocks, real span less monotonic span, at most 0.008 s
control: the owner's processor, distinct numbers 19
control: rate mean 15307.421  median 15304.276  least 15252.197  most 15343.148
control: rate sd_ln 0.001460  neighbour_sd_ln 0.001023
control: rate, first ten runs 15321.257, last ten 15293.585; pearson of ln rate with run number -0.762
control: hits mean 918458.60  sd_ln 0.001461
control: hit_throughput mean 1052392621.3  sd_ln 0.001429
control: fill_throughput mean 880974239.8  sd_ln 0.000336
control less the second survey: -15.748 hits a second, -0.1028 in a hundred; inside 15305 to 15341: True
control's mean over the volume's 16000: 0.9567
control: run hits span_us hits_a_second hit_throughput fill_throughput
    1 920118 60000548 15335.160 1054271952 881640409
    2 920112 60000908 15334.968 1054260679 881059582
    3 918818 60000824 15313.423 1052789485 881093147
    4 919706 60000534 15328.297 1053771961 881260442
    5 920163 60001146 15335.757 1054307496 881368211
    6 918412 60000928 15306.630 1052360699 880801388
    7 919060 60000699 15317.488 1053053219 880914922
    8 918850 60001551 15313.771 1052825035 881055790
    9 919534 60001601 15325.158 1053564191 881212826
    10 918136 60001352 15301.922 1052032178 880834175
    11 920602 60000857 15343.148 1054761372 881170337
    12 917801 60000390 15296.584 1051689986 880877769
    13 917708 60000609 15294.978 1051572580 880838534
    14 917314 60001025 15288.305 1051101883 880770309
    15 917820 60001012 15296.742 1051701321 881102060
    16 917496 60000640 15291.437 1051313049 880808590
    17 915145 60000863 15252.197 1048644213 880574976
    18 917314 60000750 15288.376 1051106700 880322556
    19 917318 60000895 15288.405 1051104700 880670074
    20 917745 60000278 15295.679 1051619727 881108698
the hit rate: busy less control
    means 15301.983 and 15307.421 hits a second
    difference -5.439 hits a second, -0.0355 in a hundred, -0.000356 on the log scale
    one run's sd_ln: busy 0.001719, control 0.001460, both pooled 0.001595
    bound, one run's pooled sd on either side of control's mean: 15283.029 to 15331.853
    the difference is 0.223 of one run's pooled sd; inside the bound: True
    se of the difference of two means of 20 and 20: 0.000504; the difference is -0.705 se
    two se on either side of control's mean: 15291.990 to 15322.868
    Welch: 37.0 degrees of freedom, two-sided p 0.48497
    95 percent interval of the difference: -21.07 to +10.20 hits a second,
        -0.1377 to +0.0666 in a hundred
    permutation of the forty runs, 200000 shuffles, seed 1: two-sided p 0.48780
    pairs of one busy run and one control run where busy reads above: 158 of 400
hit_throughput: busy less control
    means 1052030198.100 and 1052392621.300 bytes a second
    difference -362423.200 bytes a second, -0.0344 in a hundred, -0.000345 on the log scale
    one run's sd_ln: busy 0.001708, control 0.001429, both pooled 0.001574
    bound, one run's pooled sd on either side of control's mean: 1050736962.576 to 1054050888.865
    the difference is 0.219 of one run's pooled sd; inside the bound: True
    se of the difference of two means of 20 and 20: 0.000498; the difference is -0.693 se
    two se on either side of control's mean: 1051345187.821 to 1053441098.315
    Welch: 36.8 degrees of freedom, two-sided p 0.49288
    95 percent interval of the difference: -1423787.20 to +699133.61 bytes a second,
        -0.1353 to +0.0664 in a hundred
    permutation of the forty runs, 200000 shuffles, seed 1: two-sided p 0.49621
    pairs of one busy run and one control run where busy reads above: 158 of 400
fill_throughput: busy less control
    means 880526690.100 and 880974239.750 bytes a second
    difference -447549.650 bytes a second, -0.0508 in a hundred, -0.000508 on the log scale
    one run's sd_ln: busy 0.000325, control 0.000336, both pooled 0.000330
    bound, one run's pooled sd on either side of control's mean: 880683136.712 to 881265439.010
    the difference is 1.538 of one run's pooled sd; inside the bound: False
    se of the difference of two means of 20 and 20: 0.000105; the difference is -4.862 se
    two se on either side of control's mean: 880790118.841 to 881158399.147
    Welch: 38.0 degrees of freedom, two-sided p 0.00002
    95 percent interval of the difference: -633825.30 to -261228.40 bytes a second,
        -0.0719 to -0.0297 in a hundred
    permutation of the forty runs, 200000 shuffles, seed 1: two-sided p 0.00002
    pairs of one busy run and one control run where busy reads above: 55 of 400

== 3. how busy_ns_per_hit moves with the hits
sd_ln: busy_ns_per_hit 0.000892  hits 0.001720  busy_ns 0.001133
sd_ln: busy share 0.001132  idle ns a hit 0.013185  span over hits 0.001719
ns a hit, mean and sd: busy 59523.61 and 53.06; idle 5827.58 and 76.28; span over hits 65351.19 and 112.22
ln busy_ns_per_hit with ln hits
    pearson -0.8051  95 percent -0.920 to -0.563  r2 0.648  spearman -0.7850
    the second survey's ln cpu_ns_per_hit with ln hits: -0.998, r2 0.996
    variance of the metric's ln apart from ln hits, in a hundred: 35.2 here, 0.4 there
    with one run left out, each in turn: -0.8445 to -0.7402
the same without runs 18 and 19, the two of most hits
    pearson -0.7481  95 percent -0.900 to -0.432  r2 0.560  spearman -0.7441
the same over the differences of neighbouring runs
    pearson -0.8324  95 percent -0.934 to -0.608  r2 0.693  spearman -0.7193
ln busy_ns with ln hits
    pearson +0.8844  95 percent +0.726 to +0.954  r2 0.782  spearman +0.7323
busy share with hits
    pearson +0.8848  95 percent +0.727 to +0.954  r2 0.783  spearman +0.7383
busy_ns_per_hit with hits a second
    pearson -0.8051  95 percent -0.920 to -0.563  r2 0.648  spearman -0.7850
ln idle ns a hit with ln hits
    pearson -0.9124  95 percent -0.965 to -0.788  r2 0.833  spearman -0.7910
ln busy_ns_per_hit with ln idle ns a hit
    pearson +0.4919  95 percent +0.063 to +0.767  r2 0.242  spearman +0.3098
ln busy turns a hit with ln hits
    pearson +0.9440  95 percent +0.861 to +0.978  r2 0.891  spearman +0.9158
ln busy_ns_per_hit with ln busy turns a hit
    pearson -0.6286  95 percent -0.838 to -0.258  r2 0.395  spearman -0.6045
ln busy_ns_per_hit with run number
    pearson +0.1080  95 percent -0.351 to +0.525  r2 0.012  spearman +0.1820
ln hits with run number
    pearson +0.0701  95 percent -0.384 to +0.497  r2 0.005  spearman -0.1459
ln busy_ns on ln hits (1 where the metric stands apart from the hits, 0 where busy_ns is fixed)
    slope +0.5826  se 0.0725  95 percent +0.4303 to +0.7349
ln busy_ns_per_hit on ln hits (the slope above less 1)
    slope -0.4174  se 0.0725  95 percent -0.5697 to -0.2651
    one sd_ln of the hits, 0.001720, times that slope: -0.000718, 0.143 of the m of a min_effect of 0.005
ln hits on ln busy_ns_per_hit
    slope -1.5530  se 0.2697  95 percent -2.1195 to -0.9864
hits a second on busy_ns_per_hit, per ns
    slope -0.3995  se 0.0694  95 percent -0.5452 to -0.2538
busy share on hits, per 1000 hits
    slope +0.0006  se 0.0001  95 percent +0.0004 to +0.0007
span over hits is busy ns a hit plus idle ns a hit; u is the mean busy share 0.910828
    were the owner thread's cost alone to move the hits: slope of ln hits on ln busy_ns_per_hit -0.9108,
        of hits a second on busy_ns_per_hit -0.2342 per ns, and the busy share falling as the hits rise
    variance of ln hits to first order: busy term 6.594e-07, idle term 1.382e-06, cross term 9.392e-07
        their sum 2.981e-06 beside the measured 2.957e-06
        in a hundred of the sum: busy 22.1, idle 46.4, cross 31.5
busy share: the ten runs of least hits 0.910205, the ten of most hits 0.911451
the run of least hits: run 11, hits 915541, busy_ns_per_hit 59576.578, idle ns a hit 5959.059,
    busy share 0.909071, busy turns a hit 0.2434
the run of most hits: run 18, hits 922788, busy_ns_per_hit 59413.055, idle ns a hit 5608.238,
    busy share 0.913748, busy turns a hit 0.2620

== 4. the noise of one block and the block count
s, the sd_ln of busy_ns_per_hit: 0.000892; from the differences of neighbouring runs 0.000908; the second survey's s 0.001170
s above 0.002: False
min_effect 0.003: m 0.003005  70(s/m)^2 6.16  c 12  178.6 ns a hit at the mean run
    s where c leaves 12: 0.001244, 1.40 times s; passes 60: 0.002782, 3.12 times; passes 240: 0.005563, 6.24 times
min_effect 0.005: m 0.005013  70(s/m)^2 2.21  c 12  297.6 ns a hit at the mean run
    s where c leaves 12: 0.002075, 2.33 times s; passes 60: 0.004641, 5.21 times; passes 240: 0.009281, 10.41 times
min_effect 0.01: m 0.010050  70(s/m)^2 0.55  c 12  595.2 ns a hit at the mean run
    s where c leaves 12: 0.004161, 4.67 times s; passes 60: 0.009305, 10.44 times; passes 240: 0.018610, 20.87 times
design_effect 0.0075: 446.4 ns a hit at the mean run
max_block_regression 0.05: 0.0513 on the contrast scale, 57.5 times s
an allowance of 1 in a hundred, 0.010050, over the sd_ln of hit_throughput 0.001708: 5.9
an allowance of 1 in a hundred, 0.010050, over the sd_ln of verified_hits 0.001720: 5.8
an allowance of 1 in a hundred, 0.010050, over the sd_ln of fill_throughput 0.000325: 30.9
```
