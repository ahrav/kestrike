# The saturation profile and the share of the working surface

Survey of the unit `ebs-hit-path` on c-ebs-6: one profiled run of the correctness
command's measure run, cut to its saturation phase and read for the share of attributed
cost of the working surface, `storage/volume/read.rs`, `storage/volume/tick.rs` and
`storage/record/crc32c.rs` under `crates/kestrike/src/`.

The share is 0.043: the stacks through `Volume::work` of `tick.rs` hold 4.32 percent of
the slice's cycles. It is read from the call-graph report of the slice, because the
stacks file holds no frame. The sections below give the commands, the sums and what the
figure leaves unestablished.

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
perf report -i profile.data --time 47481.224758,47541.225728 --stdio --children \
  --sort symbol --percent-limit 0.2 > saturation-children.txt
perf script -i profile.data --time 47481.224758,47541.225728 -F time,sym > saturation-stacks.txt
```

The sums:

- `perf record` took 27,188 samples over the whole run.
- The report's header for the slice: 18K samples of the event `cycles`, an event count of
  60,279,094,402, and 0 lost samples.
- The stacks file holds 18,002 lines, one for each sample of the slice.

## What the stacks file holds

Each of the 18,002 lines of the stacks file is a sample's time with nothing behind it.
The field list `time,sym` gave no symbol and no frame.

```sh
zcat saturation-stacks.txt.gz | wc -l                              # 18002
zcat saturation-stacks.txt.gz | grep -c '^ *[0-9]*\.[0-9]*: *$'    # 18002
```

So the file gives the denominator, 18,002 samples, and no numerator: the samples whose
stack passes through a function of the surface cannot be counted from it. The share is
read from `saturation-children.txt` instead. For each symbol that report gives
`Children`, the share of the slice's cycles in samples whose stack holds the symbol, and
`Self`, the share in the symbol's own code, down to 0.2 percent.

The times show how the samples stand in the slice: three in each interval of 10
milliseconds, about 1.3, 2.5 and 3.7 milliseconds into it, in 5,999 of the 6,000
intervals, and five in the other one. That is 300 samples a second where the command
asked for 499.

## The symbols of the slice and the files that define them

The report holds 37 entries. Sixteen name a function under
`crates/kestrike/src/storage/`. Each is mapped to its file by reading the source at the
profiled commit: a method prints under its type's path, so `Volume::work` prints as a
method of `storage::volume::attach::Volume`, and its `impl` block stands in
`volume/tick.rs`. Paths are under `crates/kestrike/src/storage/`, and `cell/` is
`device/spdk/hardware_tests/cell/`, the measure's own harness.

| `Children` | `Self` | Function | File and line |
|---|---|---|---|
| 99.93 | 0.00 | `Bound::over` (`Bench`) | `cell/device.rs` 526 |
| 95.88 | 0.85 | `Runner::timed` | `cell/phases.rs` 492 |
| 87.88 | 23.75 | `Local::settle` (`Ops`) | `cell/ops.rs` 696 |
| 6.12 | 0.37 | `Spdk::step` (`Rig`) | `cell/device.rs` 790 |
| 4.32 | 0.07 | `Volume::work` | `volume/tick.rs` 249 |
| 4.17 | 0.09 | `tick::verify` | `volume/tick.rs` 886 |
| 3.96 | 0.04 | `crc32c::crc_fold` | `record/crc32c.rs` 1479 |
| 3.92 | 3.92 | `crc32c::fold_steps` | `record/crc32c.rs` 1601 |
| 1.61 | 0.82 | `Storage::service_passes` | `release.rs` 611 |
| 1.17 | 0.09 | `CommandTable::poll` | `device/table.rs` 1277 |
| 1.08 | 0.13 | `SpdkDisk::pick_completions` (`Disk`) | `device/spdk/disk.rs` 2086 |
| 0.99 | 0.93 | `Storage::certify` | `release.rs` 759 |
| 0.79 | 0.75 | `release::try_gate` | `release.rs` 901 |
| 0.65 | 0.10 | `Local::start` (`Ops`) | `cell/ops.rs` 666 |
| 0.26 | 0.20 | `Registration::lookup` | `lookup.rs` 381 |
| 0.23 | 0.05 | `Volume::submit_command` | `volume/attach.rs` 1290 |

The other 21 entries stand outside `storage/`:

- the byte comparison under `Local::settle`, printed as `bcmp` (61.39 percent, 19.50 its
  own), `__sanitizer_weak_hook_memcmp` (29.22) and `memcmp` (12.68, with its inlined
  entry);
- the clock read `__kernel_clock_gettime` (4.05) with thirteen entries that are addresses
  with no symbol, which the report prints above and inside it;
- SPDK's `spdk_nvme_qpair_process_completions` (0.95),
  `nvme_pcie_qpair_process_completions` (0.85) and `nvme_request_check_timeout` (0.29),
  inside `SpdkDisk::pick_completions`.

## The share

- **Numerator.** The samples whose stack passes through a function defined in the three
  files of the surface. The report's entries of those files are `Volume::work` and
  `tick::verify` of `tick.rs`, and `crc_fold` and `fold_steps` of `crc32c.rs`. No
  function of `read.rs` has an entry. The call tree prints the four one inside the
  other, `Volume::work`, `tick::verify`, `crc_fold`, `fold_steps`: all 4.17 percent of
  `tick::verify` stand under `Volume::work`, and 3.95 of the 3.96 percent of `crc_fold`
  stand under `tick::verify`. So the stacks through the surface are the stacks through
  `Volume::work`: 4.32 percent of the slice's cycles, about 2.60 billion of
  60,279,094,402.
- **Denominator.** All samples of the saturation slice: 18,002 samples with
  60,279,094,402 cycles, from every thread of the profiled command, the measure
  harness's own work included.
- **Share.** 0.043. The report weighs each sample by its cycles, so the figure is a share
  of cycles and no count of samples.

## Where the slice's cycles stand

`Bound::over` holds 99.93 percent and `Runner::timed` inside it 95.88. Inside
`Runner::timed`:

- `Local::settle`, 87.88: the harness takes each ended get and compares its bytes with
  its key's pattern. The byte comparison holds 61.39, the function's own code 23.75,
  and `Storage::service_passes` and `Storage::certify` of `release.rs` 2.60 together.
- `Spdk::step`, 6.12: `Volume::work` 4.32, which is the surface, `CommandTable::poll`
  1.17 and the function's own code 0.37.
- `Local::start`, 0.65: `Registration::lookup` 0.26 and `Volume::submit_command` 0.23.
- The own code of `Runner::timed`, 0.85.

The clock read, 4.05, stands inside `Bound::over` and outside `Runner::timed`.

## The ten files under `storage/` with the most samples

A file's figure is the share of the slice's cycles in stacks through a function the file
defines: the `Children` of its outermost entry, or the sum over its entries that stand
apart in the call tree. These ten are every file of `crates/kestrike/src/storage/` with
an entry of 0.2 percent or more.

| File | Percent of the slice's cycles | Read from |
|---|---|---|
| `cell/device.rs` | 99.93 | `Bound::over`, with `Spdk::step` inside it |
| `cell/phases.rs` | 95.88 | `Runner::timed` |
| `cell/ops.rs` | 88.53 | `Local::settle` 87.88 and `Local::start` 0.65, apart |
| `volume/tick.rs` | 4.32 | `Volume::work`, with `tick::verify` inside it |
| `record/crc32c.rs` | 3.96 | `crc_fold`, with `fold_steps` inside it |
| `release.rs` | 2.60 | `service_passes` 1.61 and `certify` 0.99, apart; `try_gate` inside the first |
| `device/table.rs` | 1.17 | `CommandTable::poll` |
| `device/spdk/disk.rs` | 1.08 | `SpdkDisk::pick_completions`, inside `CommandTable::poll` |
| `lookup.rs` | 0.26 | `Registration::lookup` |
| `volume/attach.rs` | 0.23 | `Volume::submit_command` |

The first three are the measure's harness, which stands outside every surface. Of the
other seven, `crc32c.rs` stands inside the stacks of `tick.rs` but for 0.01, and
`device/spdk/disk.rs` inside those of `device/table.rs`. A surface of all seven would
hold 4.32 + 2.60 + 1.17 + 0.26 + 0.23 = 8.58 percent. `volume/read.rs` has no entry.

## What the share leaves unestablished

- **It is a share of a processor's cycles, where the metric is a rate.** The metric is
  the hit bytes over the saturation's span with sixteen gets in flight, and a get's time
  holds the volume's read beside the owner thread's work. The share says which part of
  the profiled command's cycles stand in the surface. It does not say which part of the
  metric a change to the surface can move.
- **What the figures give for one hit.** The run's process spent 72.8 seconds in user
  code in 75.2 seconds of wall time, about one thread busy throughout. With one busy
  thread the slice's 60.001 seconds over 930,860 hits are 64.5 microseconds of processor
  a hit: 2.8 in the surface and 56.6 in `Local::settle`. One of the sixteen slots of the
  closed loop turns once in 1,031 microseconds (16 over 15,514 hits a second).
- **The measure's own comparison holds most of the cycles.** 87.88 percent stand in
  `Local::settle`, the harness's comparison of each hit with its key's pattern, which no
  surface holds.
- **The limit of 0.2 percent.** A function under it has no entry. Inside `Volume::work`
  the entries leave 0.08 percent unnamed (4.32 less its own 0.07 and `tick::verify`'s
  4.17).
- **Inlined code.** The release profile writes no debug information, so a function the
  compiler inlined has no entry and its cycles count under the function that holds its
  code. `read.rs` has no entry. Whether code of `read.rs` holds cycles inside the own
  shares of `Local::settle` (23.75), `Spdk::step` (0.37) or `Local::start` (0.10) is not
  established.
- **Cycles, not samples.** The numerator is no count of samples, because the stacks file
  holds no frame. A `perf script` over the same slice with the field `ip` beside `sym`
  prints each sample's frames, and the count by samples can then stand beside this
  figure.
- **One run.** One profiled run of one seed, slowed 1.0 percent by the profiler, with
  its samples in the first four milliseconds of each interval of ten.
- **The commit.** The run is of the commit `noise.md` names. The three files of the
  surface, `release.rs`, `device/table.rs`, `lookup.rs` and `volume/attach.rs` are
  unchanged at the head; the line numbers of the other files are those of the profiled
  commit.

The run's output, its record and samples file, the two profile files and the reader that
made the tables stand in the campaign's records of this unit, outside this repository.
