# The saturation profile and the share of the working surface

Survey of the unit `ebs-hit-path` on c-ebs-6: one profiled run of the correctness
command's measure run, cut to its saturation phase and read for the share of attributed
cost of the working surface, `storage/volume/read.rs`, `storage/volume/tick.rs` and
`storage/record/crc32c.rs` under `crates/kestrike/src/`.

The share is 0.043: 779 of the slice's 18,002 samples have a stack that passes through a
function defined in `tick.rs` or `crc32c.rs`. No function of `read.rs` stands in a
stack. The sections below give the commands, the sums, the files with the most samples
and what the figure leaves unestablished.

## What ran

- The run: the command, commit, build, workload, seed, shape and host of the twenty runs
  of `noise.md`, under `perf record` (perf 6.1.190). It exited 0, and its saturation held
  930,860 get rows, all hits.
- Its `hit_throughput` is 1,066,882,638 bytes a second, 1.0 percent under the mean of the
  twenty runs with no profiler and under the least of them.
- The slice: the saturation phase by its `begin_us` 47,481,224,758 and `end_us`
  47,541,225,728 in the run's samples file, 60.001 seconds.

The commands, with the check's `verify` and the arguments `noise.md` names in place of
`<verify>`:

```sh
perf record -k CLOCK_MONOTONIC --call-graph dwarf,16384 -F 499 -o profile.data -- <verify>
perf script -i profile.data --time 47481.224758,47541.225728 -F time,period,ip,sym \
  > saturation-frames.txt
perf report -i profile.data --time 47481.224758,47541.225728 --stdio --children \
  --sort symbol --percent-limit 0.2 > saturation-children.txt
```

The sums:

- `perf record` took 27,188 samples over the whole run.
- The frames file holds 18,002 samples of the slice with 79,043 frames. Every sample
  holds a frame, and the stacks name 132 distinct symbols.
- The samples' periods sum to 60,279,094,402 cycles, the event count in the report's
  header for the slice. The header counts 0 lost samples.

A first `perf script` over the slice, with the field list `time,sym`, printed a time for
each of the 18,002 samples and no frame. The frames file is a second read of the same
profile and slice with `ip` in the list.

The times show how the samples stand in the slice: three in each interval of 10
milliseconds, about 1.3, 2.5 and 3.7 milliseconds into it, in 5,999 of the 6,000
intervals, and five in the other one. That is 300 samples a second where the command
asked for 499.

## How a sample is counted

A sample counts for a file where its stack holds a function the file defines. Each of
the 49 symbols of the `kestrike` crate in the stacks is mapped to its file by reading
the source at the profiled commit: a free function by its module path, a method by the
`impl` block that holds it. Forty-eight stand under `storage/`. `Volume::work` prints as
a method of `storage::volume::attach::Volume`, and its `impl` block stands in
`volume/tick.rs`. The reader that makes the counts refuses a symbol of the crate that no
rule names. Paths below are under `crates/kestrike/src/storage/`, and `cell/` is
`device/spdk/hardware_tests/cell/`, the measure's own harness.

## The share

The functions of the surface that stand in a stack:

| Function | File and line | Samples with it in the stack | Samples in its own code |
|---|---|---|---|
| `Volume::work` | `volume/tick.rs` 249 | 779 | 12 |
| `tick::verify`, with one closure of it | `volume/tick.rs` 886 | 751 | 16 |
| `Volume::apply` | `volume/tick.rs` 638 | 5 | 5 |
| `crc32c::crc_fold` | `record/crc32c.rs` 1479 | 713 | 7 |
| `crc32c::fold_steps` | `record/crc32c.rs` 1601 | 706 | 706 |
| `crc32c::join_chunks_aarch64` | `record/crc32c.rs` 560 | 5 | 2 |
| `crc32c::group_sum` | `record/crc32c.rs` 600 | 3 | 3 |
| `crc32c::fold_lanes` | `record/crc32c.rs` 1237 | 1 | 1 |
| `crc32c::crc_words` | `record/crc32c.rs` 1320 | 1 | 1 |

- **Numerator.** 779 samples. Every sample whose stack holds a function of `crc32c.rs`,
  `tick::verify` or `Volume::apply` also holds `Volume::work`, so the samples through
  the surface are the samples through `Volume::work`.
- **Denominator.** All samples of the saturation slice, 18,002, from every thread of the
  profiled command, the measure harness's own work included.
- **Share.** 779 / 18,002 = 0.0433, stated as 0.043. By cycles the same stacks hold
  4.322 percent of the slice's 60,279,094,402.
- **Apart from it.** Seven samples stand in drop code the compiler makes for four types
  that `read.rs` defines (a slice of `ReadEvent`, `Aheads`, `ReadRecord` and `Stage`).
  Four are called from the harness's `Local::settle`, and three from
  `Volume::free_read` and `Volume::submit_command` of `volume/attach.rs`. Five of the
  seven lie outside the 779. With them the count is 784 and the share 0.044.

## Where the slice's samples stand

`Bound::over` of `cell/device.rs` stands in 17,988 of the 18,002 stacks and
`Runner::timed` of `cell/phases.rs` in 17,261. Inside `Runner::timed`:

- `Local::settle` of `cell/ops.rs`, 15,821 samples (87.88 percent): the harness takes
  each ended get and compares its bytes with its key's pattern. The byte comparison
  holds 11,054 (61.40 percent; perf names its code `bcmp`, `memcmp` and
  `__sanitizer_weak_hook_memcmp`), the function's own code 4,272 (23.73 percent), and
  `Storage::service_passes` and `Storage::certify` of `release.rs`, which the harness
  starts each turn of its loop, 468 together.
- `Spdk::step` of `cell/device.rs`, 1,102 samples (6.12 percent): `Volume::work` 779,
  which is the surface, `CommandTable::poll` 210, the volume's authority and checkpoint
  reads 47, and the function's own code 66.
- `Local::start` of `cell/ops.rs`, 116 samples (0.64 percent): `Registration::lookup`
  47, `Volume::submit_command` 42 with the device's `submit_read` inside it, and a copy
  routine 9.
- The own code of `Runner::timed`, 154 samples, and `timed::run` of `cell/timed.rs`, 53.

The clock read stands in 752 stacks (4.18 percent), 737 of them outside
`Runner::timed`. A copy routine stands in 10 stacks, 9 of them under `Local::start`.
No allocator function stands in a stack. Kernel page-fault handling stands in 23.

## The files under `storage/` with the most samples

Every file of `crates/kestrike/src/storage/` that defines a function in a stack, by its
count of samples. The first ten rows are the ten files with the most samples. The fourth
column counts the file's samples whose stack holds no function of `tick.rs` or
`crc32c.rs`.

| File | Samples | Percent of 18,002 | Outside the surface's stacks | Functions in the stacks |
|---|---|---|---|---|
| `cell/device.rs` | 17,988 | 99.92 | 17,209 | harness: `Bound::over`, `Spdk::step` |
| `cell/phases.rs` | 17,261 | 95.88 | 16,482 | harness: `Runner::timed` |
| `cell/ops.rs` | 15,939 | 88.54 | 15,939 | harness: `Local::settle`, `Local::start` and two more |
| `volume/tick.rs` | 779 | 4.33 | 0 | surface: `Volume::work`, `tick::verify`, `Volume::apply` |
| `record/crc32c.rs` | 720 | 4.00 | 0 | surface: `crc_fold`, `fold_steps` and four more |
| `release.rs` | 468 | 2.60 | 468 | `Storage::service_passes` 291, `Storage::certify` 177, `release::try_gate` |
| `device/spdk/disk.rs` | 225 | 1.25 | 225 | `SpdkDisk::pick_completions` 193, `SpdkDisk::submit_read` 32 |
| `device/table.rs` | 210 | 1.17 | 210 | `CommandTable::poll` |
| `volume/attach.rs` | 60 | 0.33 | 49 | `Volume::submit_command` 42, `Volume::free_read` 11, `Volume::grant_read` 7 |
| `cell/timed.rs` | 53 | 0.29 | 53 | harness: `timed::run` |
| `lookup.rs` | 47 | 0.26 | 47 | `Registration::lookup`, `lookup::interpose` |
| `volume/authority.rs` | 36 | 0.20 | 36 | `Volume::authority_ready` and two more |
| `cell/samples.rs` | 29 | 0.16 | 29 | harness: `Samples::take`, `samples::row_bytes` |
| `record/header.rs` | 21 | 0.12 | 0 | `check_header`, `context_crc`, `claimed_layout`, under `tick::verify` |
| `volume/checkpoint.rs` | 11 | 0.06 | 11 | `Volume::delta_woken` |
| `volume/read.rs` | 7 | 0.04 | 5 | drop code of four of its types alone |
| `test_platform.rs` | 4 | 0.02 | 4 | a fixture's clock read |
| `lease.rs` | 4 | 0.02 | 4 | `lease::reserve_credit`, `lease::refill` |
| `volume/gate_fixture.rs` | 2 | 0.01 | 2 | a fixture's clock read |
| `prefetch.rs` | 2 | 0.01 | 2 | `prefetch::log_hint` |

The five files of the cell's harness stand outside every surface. The files outside the
harness and the surface hold 821 samples (4.56 percent) whose stack passes through no
function of the surface, so a surface of every file of the table outside the harness
would hold 1,604 samples, 8.91 percent. One function of the crate outside `storage/`
stands in a stack: `sim::chaos::fire`, 18 samples, called from `Storage::certify` and
`release::try_gate`.

## What the share leaves unestablished

- **It is a share of a processor's samples, where the metric is a rate.** The metric is
  the hit bytes over the saturation's span with sixteen gets in flight, and a get's time
  holds the volume's read beside the owner thread's work. The share says which part of
  the profiled command's samples stand in the surface. It does not say which part of
  the metric a change to the surface can move.
- **What the figures give for one hit.** The run's process spent 72.8 seconds in user
  code in 75.2 seconds of wall time, about one thread busy throughout. With one busy
  thread the slice's 60.001 seconds over 930,860 hits are 64.5 microseconds of processor
  a hit: 2.8 in the surface and 56.6 in `Local::settle`. One of the sixteen slots of the
  closed loop turns once in 1,031 microseconds (16 over 15,514 hits a second).
- **The measure's own comparison holds most of the samples.** 87.88 percent stand in
  `Local::settle`, the harness's comparison of each hit with its key's pattern, which no
  surface holds.
- **Inlined code.** The release profile writes no debug information, so a function the
  compiler inlined has no frame and its samples count under the function that holds its
  code. No function of `read.rs` has a frame. Whether code of `read.rs` holds samples
  inside the own code of `Local::settle` (4,272 samples), `Spdk::step` (66) or
  `Local::start` (18) is not established.
- **Names of shared code.** A frame's name is the one perf gave its address. `timed::run`
  stands in the stacks under two names, each of an instance for a test's types and
  neither of the measure's own instance. So a name does not always name the instance
  that ran, and a small function may stand under another's name.
- **One run.** One profiled run of one seed, slowed 1.0 percent by the profiler, with
  its samples in the first four milliseconds of each interval of ten.
- **The commit.** The run is of the commit `noise.md` names, and the line numbers above
  are that commit's. The three files of the surface, `release.rs`, `device/table.rs`,
  `lookup.rs` and `volume/attach.rs` are unchanged at the head.

The run's output, its record and samples file, the profile's files and the reader that
made the counts stand in the campaign's records of this unit, outside this repository.
