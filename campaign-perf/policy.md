# Policy

The owner's answers. The harness task of a unit reads the objectives under the heading
that carries the unit's id and writes them into the unit's rows.

The head lead ruled the row's metric in the owner's place: the unit aims at the
processor time a verified hit costs, since the campaign saves every nanosecond it can
while correctness holds. The notes under `campaign-perf/survey/` record two surveys on
c-ebs-6. The first was taken while the row's metric was `hit_throughput`, which is now a
guardrail (`noise.md`, `profile.md`, `objectives.md`). The second read the noise of
`cpu_ns_per_hit` (`noise-cpu.md`).

Values marked **working** stand until the head lead rules them in the owner's place.
The ruling replaces each working value here in the head lead's words, and the row's
numbers equal it.

## ebs-hit-path

One run is one measure run of the cell's committed measure command on the bound ebs
volume of c-ebs-6: the workload `campaign-perf/bench/workload.json` with the seed the
driver takes for the run, under the shape record `campaign-perf/bench/shape.json`, class
`characterization`, in a fresh state directory under a fresh run name. The driver takes
the seed as `seeds[CAMPAIGN_SEED mod n]`, with `n` the count of that workload's seeds,
and the run file names the seed taken. The workload is the short workload the head lead
ruled: `verification/measurement/targets/workload-ebs.json` with its object
sizes, weights, keys, miss share and seeds kept, at `rates.concurrency` 16, the
closed-loop depth at which c-ebs-6's raw ceiling sets reach their plateau (which also
sets the load phase's depth), with `sizes.population_objects` 60,000 and the
saturation phase as the one timed phase of length: `durations.steady_s` and
`durations.restart_span_s` are 1, the least the measure's input check admits, and
`durations.refill_cap_s` is 300, a bound the refill of 60,000 objects ends well inside,
since a refill that reaches its cap cuts the run. The shape record is the
derived shape of the ebs ceiling section at depth 16 (**working**, until the head lead
rules which shape the ceiling runs read): 16 read operations, 16 read commands, no
read-ahead, buffers of 262,144 bytes, a command table of 24 and one metadata command.

The workload file is the sealed one, line for line, with those five values changed
(concurrency, population, the steady and restart spans, the refill cap). Its `inputs`
list equals the `inputs` list of `verification/measurement/targets/workload-ebs.json`
byte for byte: each merge of `main` into the contract's branch sets the list again from
the merged sealed file. A case of the check compares the two files whole and admits the
five values alone as their difference.

A harness task changes none of `campaign-perf/bench/check/`,
`campaign-perf/bench/workload.json` and `campaign-perf/bench/shape.json`. They are the
contract's correctness check and the unit's two inputs, and they stand under
`campaign-perf/bench/` because the campaign's judge keeps that directory alone of the
contract in its session, smoke and doctor copies. The driver's own files are
`campaign-perf/bench/Cargo.toml`, `campaign-perf/bench/Cargo.lock`, its sources under
`campaign-perf/bench/src/` and its run files.

The metric is `cpu_ns_per_hit`, and lower is better: the processor time the measured
process spends over the saturation interval, in nanoseconds, divided by the verified
hits counted in that interval. The driver prints it as
`METRIC cpu_ns_per_hit=<number>`, and it prints the measured process's processor time
over the saturation interval with it.

- The interval runs from the saturation phase's `begin_us` to its `end_us`, in
  `CLOCK_MONOTONIC` microseconds, as the run's samples file states them.
- The processor time is the process's whole, in user and in system mode, of every
  thread: fields `utime` and `stime` of `/proc/<pid>/stat`, in clock ticks of which
  `sysconf(_SC_CLK_TCK)` make a second. The samples file states the interval's bounds
  behind the run alone, so the driver reads the two fields through the run, each
  reading with a `CLOCK_MONOTONIC` time of its own, and takes the processor time at
  each bound by linear interpolation between the readings on its two sides. It reads
  every 10 milliseconds, the period of the second survey's reader, whose two readings
  around each bound stood 10.0 milliseconds apart in every run
  (`survey/noise-cpu.md`).
- The hits are the saturation phase's get rows that read `hit`, the count the guardrail
  `verified_hits` holds.
- The metric covers the execution of the surface. The surface runs in the measure
  process, the executable `target/campaign-perf/measure` that `check verify` and the
  driver start, so that process is the measured one. Where the surface runs in another
  process, that process counts in its place.
- The measure's harness compares each hit's bytes with its key's pattern in the
  measured process (`Local::settle` of `cell/ops.rs` under
  `crates/kestrike/src/storage/device/spdk/hardware_tests/`), and that function holds
  87.9 percent of the first survey's saturation samples (`survey/profile.md`). The
  comparison is held constant: its code stands outside the surface, so the two builds
  of a session run the same comparison on the same workload and seed, and the metric
  moves with the surface. The reading of the whole process above holds the
  comparison's time.

Throughput is bounded at this workload and shape. The first survey's runs read 15,669
hits a second, 97.9 percent of the 16,000 operations a second the volume serves, so
`hit_throughput` can rise by at most 2.1 percent (`survey/noise.md`).

What the metric reads is **working** until the head lead rules it in the owner's place.
In each of the second survey's twenty runs the measured process's processor time over
the saturation interval equals the interval, to one clock tick of 10 milliseconds. So
`cpu_ns_per_hit` is the interval divided by the hits there, and the row's metric and the
guardrails `verified_hits` and `hit_throughput` read one quantity
(`survey/noise-cpu.md`). Whether the row keeps that reading is the open question. The
numbers below stand for the metric as this section defines it.

- Smallest effect worth keeping (`min_effect`): 0.005. The second survey's twenty runs
  read `cpu_ns_per_hit` with a standard deviation of 0.001170 on the log scale, at which
  a null session takes 12 blocks (`survey/noise-cpu.md`).
- Design effect the judge must detect (`design_effect`): 0.0075. It stands at or below
  f/(1+f) for the slow factor f, and at or below twice `min_effect`.
- Guardrail `hit_throughput`, higher is better: the body bytes a second of the
  saturation phase's get rows that read `hit`, as the measure's judge computes its line
  `ebs.hit-throughput` (the sum of those rows' bytes over the phase's span from its
  `begin_us` to its `end_us`, in `CLOCK_MONOTONIC` microseconds). The driver reads it
  from the run's `MEASURE` line and prints it as `METRIC hit_throughput=<number>`. It
  may fall by at most 1 percent.
- Guardrail `fill_throughput`, higher is better: the body bytes a second of the load
  phase's acknowledged fills over that phase's span, as the judge computes
  `ebs.fill-throughput`. It may fall by at most 1 percent.
- Guardrail `verified_hits`, higher is better: the count of the saturation phase's get
  rows that read `hit`. It may fall by at most 1 percent.
- Guardrail `hit_p99_us`, lower is better: the 99th percentile of `end_us - start_us`
  over the saturation phase's get rows that read `hit` (closed loop: a row's intended
  time equals its start). It may grow by at most 1 percent.
- Worst block (`max_block_regression`): no block of a session may be more than
  5 percent worse than its baseline.
- Correctness command: `target/campaign-perf/check verify`, the check that `check build`
  publishes beside the measure, run as it stands so that every status the judge reads is
  the check's own. It makes one measure run that fails by an assertion (status
  101) where the measure exits non-zero, where a get row of the saturation phase reads
  `error`, or where that phase holds no hit; it exits 128, an unknown outcome that the
  campaign's judge reads as no assertion, where it starts no measure, where the run's
  samples file cannot be read whole in the writer's five phases, or where it cannot write
  one of its two lines to standard output, as where the reader of that output has gone:
  it writes each line through a locked standard output and ends at 128 on the first line
  before any measure starts, or on the last behind a verified run. Status 101 means a
  refused result alone, one of the three assertions above. The measure compares
  each hit chunk with its key's pattern and writes a mismatch as `error`; a device error
  writes `error` too, so a candidate can be refused for a device fault and is never kept
  on a wrong byte of a saturation get.
- The commit `check verify` hands the measure as `KESTRIKE_CELL_COMMIT`: the base commit
  that `CAMPAIGN_PERF_BASE_COMMIT` names, which `env_pass` carries to a judged command
  where the campaign's driver sets it, and otherwise the Git tree id of the checkout's
  files, the id `git write-tree` gives for its regular files and links outside `.git`,
  `target/` and every directory a `CACHEDIR.TAG` marks. In a session copy those files
  are the tree the judge laid from the freeze commit and the session's surface; on a
  clean checkout the id is its head's tree. The check never reads the head of a Git
  repository that encloses the copy. It names the commit and its source, `base-commit`
  or `tree`, in the file `check-commit` of the run directory and on the first line of its
  standard output.
- Oracle mutant, one, on a line of the surface: the byte shift on `ValidatedChunk::bytes`
  (`crates/kestrike/src/storage/volume/read.rs`), which hands its caller a chunk one byte
  late, with its length kept, where the chunk's range ends at byte 65,536 of its buffer
  or beyond. `check verify` refuses it through an assertion, as the correctness command
  must refuse each row's oracle mutant. The survey's record on c-ebs-6 with the mutant in
  place: `check build --survey` exits 0, and `check verify` exits 101, with 231,127 of the
  saturation's 916,796 get rows reading `error`. The trigger is one the short workload
  reaches: the cell's records use windows of 8,192 bytes, so a get of the largest class
  (a payload of 241,059 bytes) hands its chunk from byte 232 of a 262,144-byte buffer,
  and that chunk ends beyond byte 65,536, while a chunk of the three smaller classes
  ends under byte 16,000. A trigger on a chunk that starts 64 KiB or more into its
  buffer fires on no chunk of this workload.
- A second guard, which is no oracle mutant: the checksum-loop mutant of
  `crates/kestrike/src/storage/volume/tick.rs`, under which the loop skips a byte of the
  buffer it reads. The recipe's probe case refuses it at `check build`, so it reaches no
  run, and it is no oracle session of the calibration.
- Surface (**working**): `storage/volume/read.rs`, `storage/volume/tick.rs` and
  `storage/record/crc32c.rs` under `crates/kestrike/src/`, from reading the hit path.
  The saturation-phase profile on c-ebs-6 names the files its samples pass through
  under `crates/kestrike/src/storage/`; `storage/device/spdk/hardware_tests/` stays
  outside.
- Share of attributed cost (`share.value`): 0.043, the share of the measured processor
  time's samples on c-ebs-6 that pass through the surface's files, with the comparison's
  time counted: 779 of the 18,002 samples of the first survey's saturation profile,
  whose command and sums `survey/profile.md` holds.
- Artifact: `target/campaign-perf/measure`, the measure executable `check build`
  publishes. The bench command is `target/campaign-perf/driver` followed by a run file
  under `campaign-perf/bench/`.

### Confirmation

Each gain the search keeps is confirmed at the sealed shape before its pull request
leaves draft: `verification/measurement/targets/workload-ebs.json` at depth 16 (its
600,000 objects and all five phases), five runs a side of the kept change and its base,
judged against the noise of the floor rows. A kept change counts as a gain of the work
run once its confirmation holds.

### What must stay

- Every hit a run counts is a hit the measure compared byte for byte with its key's
  pattern. No code under `crates/` changes outside the surface, and the oracle mutant
  stands in the campaign's session copies alone.
- A saving is processor time that a hit no longer costs. Work that a change moves
  outside the measurement, which is the measured process over the saturation interval,
  is no saving, though `cpu_ns_per_hit` falls by it.
- The read path verifies the checksum of each chunk before it hands the chunk to its
  caller; a change that serves unverified bytes is a wrong result even where the bytes
  match on a healthy device.
- The ceiling bound the campaign ruled for ebs: hit latency at most 1.10 times the raw
  device's latency at the same depth and load. No `METRIC` line carries it; the ebs
  seal's append seals it, and no sealed target holds it at the start commit.
- The driver is a std-only Rust package under `campaign-perf/bench/` with its own
  `[workspace]` and lock, beside the check under `campaign-perf/bench/check/`, a package
  of its own `[workspace]` and lock: no shell file, no `[[bench]]` target, no benchmark
  harness crate, and no file that spells the measure tick's variable whole. The bench
  command is the built driver followed by a committed run file under
  `campaign-perf/bench/`. A `bench-driver` finding goes to the head lead.
- `check build` takes the measure tick's assignment from the measure build line of the
  cell's start recipe (its section "A later build of the kind") and builds the three
  executables through the one link `CAMPAIGN_PERF_BUILD_LINK` names, under its lock,
  so two copies of one tree give the same bytes. It holds `target/campaign-perf.lock` of
  its checkout from before it withdraws the published executables until it ends, so one
  build of a checkout runs at a time. It reads the probe case's standard output and
  standard error through one pipe, under the recipe's bound of 65,536 bytes.
- Each measure run runs as root in the host's PID namespace, as the cell's recipe
  starts it, and judged commands keep their cleared environment; the cell's device,
  volume serial, manifest, state root and build link pass by name through `env_pass`,
  and so does `KESTRIKE_ALLOW_NO_IOMMU`, which `check verify` hands the measure with the
  caller's value where the caller sets it, as every gate of the cell does under VFIO's
  no-IOMMU mode.
- A run overwrites the metadata units of the volume `CAMPAIGN_PERF_DEVICE` names and
  writes the workload's objects inside the run's bytes: the variable names a disposable
  volume of this cell alone, and `check verify` and the driver start no measure unless
  that device's serial, as `/sys/block/<name>/device/serial` states it without its
  trailing newline and trailing spaces and read while the run holds `device.lock`,
  equals `CAMPAIGN_PERF_VOLUME`, which is not empty.
- Every measure run on the cell's volume holds the lock `device.lock` under
  `CAMPAIGN_PERF_STATE_ROOT` from before its state directory is made until the measure
  exits; `check verify` takes it, the driver takes the same lock, and a run that cannot
  take it within 120 seconds, or within its limit where that is shorter, exits 128. Under
  the lock, and in this order, the run reads the stop marks and bind records of the state
  root's run directories, the volume's serial and the root's free bytes, and only then
  makes its state directory. The contract's `kill_seconds` stays at or above `--limit-s`
  plus 300 seconds, which hold the wait and the measure's teardown.
- `CAMPAIGN_PERF_STATE_ROOT` stands outside `/run`, `/var/run`, the cell's device
  directory `/var/lib/kestrike-cell` and its staging names
  `/var/lib/.kestrike-cell.staging.<pid>`, and holds none of them; it and each directory
  above it are owned by root or the run's user and writable by neither group nor others,
  with no exemption for a sticky directory. The link's directory follows the same rule,
  where a sticky ancestor is admitted.
- The state root holds run directories and `device.lock` alone: `check verify` and the
  driver start no measure while it holds a link or another entry, or a run directory
  that someone other than root or the run's user owns or that its group or others may
  write.
- A run whose stop stays unproven leaves `cell-unstopped` in its state directory, and
  the host reboots before the next bind: `check verify` and the driver start no measure
  while a run directory under `CAMPAIGN_PERF_STATE_ROOT` holds such a mark of the current
  boot, or of no boot. A run killed between its bind and the cell's mark, or between its
  release's restore and the removal of its bind record, leaves the record `mappings` in
  its state directory or in its handoff `cell-release/`: `check verify` and the driver
  start no measure while a run directory holds such a record of the current boot, or of
  no boot, until the cell's pass that empties that directory or a reboot ends it. Each
  reads a mark or a record through one descriptor opened without blocking and refuses one
  whose device and inode differ from the entry it typed.
- A run directory that holds no stop mark and no bind record may be archived and removed
  between sessions; one that holds either stays until the host has rebooted or the cell's
  pass has emptied it. `check verify` starts no measure while the state root's file
  system holds fewer than 9 GiB that an unprivileged writer may take, the judge's 8 GiB
  bound on a samples file and the measure's 1 GiB bound on a record; a run at the short
  workload writes about 66 MB.
- `check build` publishes the measure executable, `kestrike-tools` and the check itself
  once both pass, and then builds the driver; a refused driver step exits 1, names its
  cause and leaves those three published. `check build --survey` stops before the driver
  step and exits 0, for the survey's runs before the driver exists.
- A measured run on c-ebs-6 waits while a ceiling set, a series or exercise of the
  cell, or another session holds it; the host lock orders the contract's own.

## findings

A kept change is one the benchmark judge credits in two sessions and the three lenses
pass.
