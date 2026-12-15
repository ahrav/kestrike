# Policy

The owner's answers. The harness task of a unit reads the objectives under the heading
that carries the unit's id and writes them into the unit's rows.

Values marked **working** stand until two things come in: the survey on c-ebs-6 (its
profile and share, the twenty runs' noise with the block count at `min_effect`, the
wrong-result check, the two-build comparison and one run's wall time), and the head
lead's ruling of the objectives table in the owner's place. The ruling replaces each
working value here in the head lead's words, and the row's numbers equal it.

## ebs-hit-path

One run is one measure run of the cell's committed measure command on the bound ebs
volume of c-ebs-6: the workload `campaign-perf/workload.json` with the seed the run file
names, under the shape record `campaign-perf/shape.json`, class `characterization`, in
a fresh state directory under a fresh run name. The workload is the short workload the
head lead ruled: `verification/measurement/targets/workload-ebs.json` with its object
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

The metric is `hit_throughput`, and higher is better: the body bytes a second of the
saturation phase's get rows that read `hit`, as the measure's judge computes its line
`ebs.hit-throughput` (the sum of those rows' bytes over the phase's span from its
`begin_us` to its `end_us`, in `CLOCK_MONOTONIC` microseconds). The driver reads it from
the run's `MEASURE` line and prints it as `METRIC hit_throughput=<number>`.

- Smallest effect worth keeping (`min_effect`): 0.02 (**working**).
- Design effect the judge must detect (`design_effect`): 0.04 (**working**). It stands
  at or below f/(1+f) for the slow factor f, and at or below twice `min_effect`.
- Guardrail `hit_p99_us`, lower is better: the 99th percentile of `end_us - start_us`
  over the saturation phase's get rows that read `hit` (closed loop: a row's intended
  time equals its start). It may grow by at most 1 percent (**working**).
- Guardrail `fill_throughput`, higher is better: the body bytes a second of the load
  phase's acknowledged fills over that phase's span, as the judge computes
  `ebs.fill-throughput`. It may fall by at most 1 percent (**working**).
- Guardrail `verified_hits`, higher is better: the count of the saturation phase's get
  rows that read `hit`. It may fall by at most 1 percent (**working**).
- Worst block (`max_block_regression`): no block of a session may be more than
  5 percent worse than its baseline (**working**).
- Correctness command: `check verify`, one measure run that fails by an assertion (status
  101) where the measure exits non-zero, where a get row of the saturation phase reads
  `error`, or where that phase holds no hit; it exits 128, an unknown outcome that the
  campaign's judge reads as no assertion, where it starts no measure or where the run's
  samples file cannot be read whole in the writer's five phases. The measure compares
  each hit chunk with its key's pattern and writes a mismatch as `error`; a device error
  writes `error` too, so a candidate can be refused for a device fault and is never kept
  on a wrong byte of a saturation get.
- Oracle mutants, two, on two lines of the surface: one flips a byte of what
  `ValidatedChunk::bytes` (`crates/kestrike/src/storage/volume/read.rs`) hands its
  caller, and one flips a byte of the buffer the checksum loop of
  `crates/kestrike/src/storage/volume/tick.rs` reads. Each must fail `check verify`.
- Surface (**working**): `storage/volume/read.rs`, `storage/volume/tick.rs` and
  `storage/record/crc32c.rs` under `crates/kestrike/src/`, from reading the hit path.
  The saturation-phase profile on c-ebs-6 names the files its samples pass through
  under `crates/kestrike/src/storage/`; `storage/device/spdk/hardware_tests/` stays
  outside.
- Share of attributed cost (`share.value`): the share of the saturation phase's
  samples on c-ebs-6 that pass through the surface's files, with the profile's
  command and sum, from the survey (**pending**).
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
  pattern. No code under `crates/` changes outside the surface, and the oracle mutants
  stand in the campaign's session copies alone.
- The read path verifies the checksum of each chunk before it hands the chunk to its
  caller; a change that serves unverified bytes is a wrong result even where the bytes
  match on a healthy device.
- The ceiling bound the campaign ruled for ebs: hit latency at most 1.10 times the raw
  device's latency at the same depth and load. No `METRIC` line carries it; the ebs
  seal's append seals it, and no sealed target holds it at the start commit.
- The driver is a std-only Rust package under `campaign-perf/bench/` with its own
  `[workspace]` and lock: no shell file, no `[[bench]]` target, no benchmark harness
  crate, and no file that spells the measure tick's variable whole. The bench command
  is the built driver followed by a committed run file under `campaign-perf/bench/`.
  A `bench-driver` finding goes to the head lead.
- `check build` takes the measure tick's assignment from the measure build line of the
  cell's start recipe (its section "A later build of the kind") and builds the three
  executables through the one link `CAMPAIGN_PERF_BUILD_LINK` names, under its lock,
  so two copies of one tree give the same bytes.
- Each measure run runs as root in the host's PID namespace, as the cell's recipe
  starts it, and judged commands keep their cleared environment; the cell's device,
  volume serial, manifest, state root and build link pass by name through `env_pass`,
  and so does `KESTRIKE_ALLOW_NO_IOMMU`, which `check verify` hands the measure with the
  caller's value where the caller sets it, as every gate of the cell does under VFIO's
  no-IOMMU mode.
- A run overwrites the metadata units of the volume `CAMPAIGN_PERF_DEVICE` names and
  writes the workload's objects inside the run's bytes: the variable names a disposable
  volume of this cell alone, and `check verify` starts no measure unless that device's
  serial, as `/sys/block/<name>/device/serial` states it, equals `CAMPAIGN_PERF_VOLUME`.
- Every measure run on the cell's volume holds the lock `device.lock` under
  `CAMPAIGN_PERF_STATE_ROOT` from before its state directory is made until the measure
  exits; `check verify` takes it, the driver takes the same lock, and a run that cannot
  take it within its limit exits 128. `CAMPAIGN_PERF_STATE_ROOT` and the link's directory
  are directories that root alone may change.
- A run whose stop stays unproven leaves `cell-unstopped` in its state directory, and
  the host reboots before the next bind: `check verify` and the driver start no measure
  while a run directory under `CAMPAIGN_PERF_STATE_ROOT` holds such a mark of the current
  boot. The run directories stay under the state root until the host has rebooted after
  the last of them; the operator archives and removes older ones between sessions so the
  state root's file system keeps room for a run.
- `check build` publishes the measure executable and `kestrike-tools` once both pass, and
  then builds the driver; a refused driver step exits 1, names its cause and leaves those
  two published. `check build --survey` stops before the driver step and exits 0, for the
  survey's runs before the driver exists.
- A measured run on c-ebs-6 waits while a ceiling set, a series or exercise of the
  cell, or another session holds it; the host lock orders the contract's own.

## findings

A kept change is one the benchmark judge credits in two sessions and the three lenses
pass.
