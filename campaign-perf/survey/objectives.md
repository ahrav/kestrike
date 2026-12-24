# The objectives table of `ebs-hit-path`

The row's metric is `busy_ns_per_hit`, where lower is better, and `hit_throughput`
stands as a fourth guardrail, as `policy.md` states. The first table below gives each
item that reads a figure of the row's metric or of a survey's runs, with the value that
stands and the third survey's figure for it (`noise-busy.md`). The second table is the
first survey's proposal, made for the head lead's ruling while the row's metric was
`hit_throughput`, and it stays as the record of that proposal. `noise-cpu.md` holds the
second survey, which read `cpu_ns_per_hit` and showed it to be the saturation interval
divided by the hits.

## The row under `busy_ns_per_hit`

Session times in this table are by the third survey's times: two cold builds of 1,350
seconds, the longer of its two, one correctness run and `4 · blocks + 2` runs of 74.34
seconds, without the waits for a quiet host. The values `policy.md` marks provisional
stand until the enrollment's calibration reads the paired-block noise and the
sensitivity to `min_effect` at its own commit.

| Item | Stands at | The third survey's figure |
|---|---|---|
| Metric and direction | `busy_ns_per_hit`, lower is better | Twenty runs read it at 59,523.6 nanoseconds at the mean run, with an `sd` of 0.000892. Its log moves with the log of the hits at a correlation of -0.805, and `busy_ns` rises 0.583 percent for each percent more hits, the limit `policy.md` states. |
| What one run measures | The run the second table states | A run takes 74.34 seconds of wall time at the median, and its saturation holds 915,541 to 922,788 verified hits and no other get row. |
| `min_effect` | 0.005, provisional | It is 297.6 nanoseconds a hit at the mean run. `m` is 0.005013 and `70 · (s / m)²` is 2.21, so `c` is 12. It stays 12 until `s` is 2.33 times the survey's, and passes 240 at 10.41 times. |
| `design_effect` | 0.0075, provisional | It is 446.4 nanoseconds a hit at the mean run, 1.5 times `min_effect` and under twice it, as the unit stage requires. |
| Guardrail `hit_throughput`, higher is better | may fall by at most 1 percent | Its `sd` is 0.001708, so the allowance is 5.9 times the noise of one run. |
| Guardrail `fill_throughput`, higher is better | may fall by at most 1 percent, read in interleaved runs | Its `sd` is 0.000325, so the allowance is 30.9 times the noise of one run. The survey's two sets of runs, started 80 minutes apart, differ by 0.051 percent in it. |
| Guardrail `verified_hits`, higher is better | may fall by at most 1 percent | Its `sd` is 0.001720, so the allowance is 5.8 times the noise of one run. |
| Guardrail `hit_p99_us`, lower is better | may grow by at most 1 percent | The third survey's records hold no samples file, so it reads no figure. The first survey's `sd` of 0.002217 stands, at which the allowance is 4.5 times the noise of one run. |
| `max_block_regression` | 0.05, provisional | It is 0.0513 on the contrast scale, 57.5 times the survey's `s`; the widest of the twenty runs stands 0.19 percent from their mean. |
| `max_blocks` | 60 | `c` is 12 at a `min_effect` of 0.003, 0.005 and 0.01, and four times 60 is passed at 10.41 times the survey's `s` for 0.005. |
| `spread_hours` | 8.0 | The survey's 55 minutes a set hold no drift of hours. Eight null sessions of 12 blocks take about 14.4 hours, so a spread of 8 hours adds no wait. |
| `load_wait_seconds` | 21,600 | The longest session of the row, 60 blocks, takes 20,765 seconds, which is under it. |
| `grade_seconds` | 172,800 | The longest null session a calibration may run, 240 blocks, takes 74,289 seconds. |
| `build_seconds` | 3,600 | Two cold builds on c-ebs-6 took 1,343 and 1,350 seconds. |
| `kill_seconds` | 5,700 | One run takes 74.25 to 74.48 seconds, and no run of the survey reached a limit. |

The third survey reads no figure for the correctness command, the surface,
`share.value` or the mechanism families. Those rows stand as the second table gives
them, and `policy.md` states how the enrollment reads the share again.

## The first survey's proposal

The values the first survey proposed for the unit's row and the contract's keys, each
from the figures of `noise.md` and `profile.md`. The column "Working" gives the value
`policy.md` and `project.toml` held when the table was made.

Session times in the table are by the survey's times, two cold builds of 1,267 seconds,
one correctness run and `4 · blocks + 2` runs of 74.3 seconds, without the waits for a
quiet host.

| Item | Proposed | Working | Why |
|---|---|---|---|
| Metric and direction | `hit_throughput`, higher is better | the same | It is the saturation's verified hit bytes a second, the `value` of `ebs.hit-throughput`; twenty runs read it with an `sd` of 0.001347. |
| What one run measures | One measure run of the short workload under the shape record, class `characterization`, seed from the run file: 60,000 objects loaded, then the saturation of 60 seconds at depth 16 as the timed phase | the same | A run takes 74.3 seconds of wall time, and its saturation holds about 940,000 verified hits and no other get row. |
| `min_effect` | 0.01 | 0.02 | The volume's rate bounds the gain at 2.1 percent (15,669 hits a second against 16,000), so 0.02 leaves 0.1 percent between the smallest effect kept and the largest the volume admits. At 0.01 `c` is 12, and it stays 12 until `s` is 3.1 times the survey's. |
| `design_effect` | 0.015 | 0.04 | It is 1.5 times `min_effect` and under twice it, as the unit stage requires. 0.04 stands above the 2.1 percent the volume admits. |
| Guardrail `hit_p99_us`, lower is better | may grow by at most 1 percent | the same | Its `sd` is 0.002217, so the allowance is 4.5 times the noise of one run; a run holds about 9,400 rows above the quantile. |
| Guardrail `fill_throughput`, higher is better | may fall by at most 1 percent | the same | Its `sd` is 0.000204, so the allowance is 49 times the noise of one run. |
| Guardrail `verified_hits`, higher is better | may fall by at most 1 percent | the same | Its `sd` is 0.001370, so the allowance is 7.3 times the noise of one run. |
| `max_block_regression` | 0.05 | the same | It is 38 times the survey's noise of one block (0.0513 on the contrast scale against 0.001347); the widest of the twenty runs stands 0.23 percent from their mean. |
| Correctness command | `target/campaign-perf/check verify --bytes 68719476736 --seed 1 --limit-s 5400` | the same | With the byte-shift mutant in place it exits 101, with 231,127 of the saturation's 916,796 get rows reading `error`; on the unchanged tree each of the twenty runs exits 0 with every saturation get a hit. |
| Surface | `storage/volume/read.rs`, `storage/volume/tick.rs`, `storage/record/crc32c.rs` | the same | The 779 samples through the surface all pass through `Volume::work` of `tick.rs`, 720 of them through `crc32c.rs`. The other files outside the harness add 821 samples (4.56 percent), 468 of them in passes the harness starts each turn of its loop. |
| `share.value` | 0.043, with `campaign-perf/survey/profile.md` as its evidence | pending | 779 of the saturation slice's 18,002 samples have a stack through a function of the surface. The value stands above `min_effect`. |
| Mechanism families | `verification`, `read-issue`, `completion` | those three with `copy` and `allocation` | The surface's samples stand in the checksum fold (720) and in the tick's work on reads and completions around it. A copy routine stands in 10 of the 18,002 stacks and no allocator function in any. |
| `max_blocks` | 60 | the same | The value already ruled for this key. `c` is 12 at each `min_effect` of `noise.md`, and four times 60 is passed only at 13.7 times the survey's `s` for 0.01. |
| `spread_hours` | 8.0 | the same | The survey's 54 minutes hold no drift of hours. Eight null sessions of 12 blocks take about 14 hours, so a spread of 8 hours adds no wait. |
| `load_wait_seconds` | 21,600 | 345,600 | The value already ruled for this key. The longest session of the row, 60 blocks, takes 20,589 seconds, which is under it. |
| `grade_seconds` | 172,800 | the same | The value already ruled for this key. The longest null session a calibration may run, 240 blocks, takes 74,085 seconds. |
| `build_seconds` | 3,600 | the same | Two cold builds on c-ebs-6 took 1,267 and 1,265 seconds. |
| `kill_seconds` | 5,700 | the same | It is the correctness command's `--limit-s` plus 300. One run takes 74.3 seconds, and no run of the survey reached a limit. |
| `attempts`, `dry_attempts`, `retries`, `task_seconds`, `tasks`, `hours` | 12, 4, 2, 7,200, 200, 2,000 | the same | No figure of the survey bears on them. A session of 6 blocks takes 1.3 hours and one of 12 blocks 1.8 hours. |

## Values that differ from the working ones

- `min_effect`: 0.01, where the working value is 0.02.
- `design_effect`: 0.015, where the working value is 0.04.
- `share.value`: 0.043, where the working text says pending.
- Mechanism families: `copy` and `allocation` leave the list.
- `load_wait_seconds`: 21,600, where `project.toml` holds 345,600.

## What the proposal rests on and leaves open

- **The bound of 2.1 percent decides `min_effect`.** The twenty runs read 15,669 hits a
  second, and the volume serves 16,000 operations a second. A kept change gains between
  1 and 2.1 percent of hit throughput at this workload and shape. Whether a change to
  the surface moves the rate toward the bound is not measured.
- **A smaller `min_effect`.** At 0.005, `m` is 0.004988 and `70 · (s / m)²` is 5.1, so
  `c` is 12 at the survey's `s`; `c` leaves 12 at 1.5 times that `s` and passes 240 at
  6.9 times.
- **`s` is the survey's approximation.** The calibration measures it over two builds and
  a spread of hours, and each block count above follows that figure.
- **The share is a share of a processor's samples.** The surface holds 4.33 percent of
  the profiled command's samples in the saturation, 2.8 microseconds of processor a hit,
  and the measure's own comparison holds 87.88 percent. `profile.md` states what that
  leaves unestablished, the inlined code of `read.rs` among it.
- **Widening the surface.** The files outside the harness hold 1,604 samples together,
  8.91 percent. The table proposes no wider surface: the bound of 2.1 percent stays
  where it is, and 468 of the 821 samples the further files add stand in the owner's
  passes that the harness starts, apart from a hit's reads.
