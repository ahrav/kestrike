# Policy

The two units of this contract read the time one owner thread is busy on a local NVMe
disk: `nvme-hit-path` for a verified hit, and `nvme-fill-path` for an acknowledged fill.
One run gives both numbers. A unit's harness task reads the objectives under the heading
that carries the unit's id.

Neither unit is enrolled. No ledger, control, calibration or audit of either stands, and
every number marked **working** waits for the enrollment's measured runs on the units'
host. The tables `[budgets]` and `[measure]` of `project.toml` are working too: they hold
the values of `campaign-perf/project.toml`, which were sized for a run of about 74
seconds, and a run of this contract took 114 to 117 seconds in the plants' trial.

The contract stands in a directory of its own because a contract pins one host, and the
host of `campaign-perf/project.toml` attaches an EBS volume. The units pin an
i9g.24xlarge. `[host] sha256` of `project.toml` is the digest that the contract's
fingerprint command gave on 27 December 2026 on an i9g.24xlarge with 96 processors of
implementer `0x41` and part `0xd84`, no frequency governor and the kernel
`6.12.115-140.213.amzn2023.aarch64`. That host was not the cell the units will be
enrolled on. The command reads those five facts, so the digest holds for each host of the same type and kernel, and a host of
another kernel or size has another one.

## The run both units read

One run is one measure run of `check verify` on the inputs of `campaign-perf/nvme/bench/`,
in the class `characterization` on the disk `CAMPAIGN_PERF_DEVICE` names, in a fresh state
directory. The correctness command of `project.toml` starts one. The bench command of each
unit, `target/campaign-perf/driver` followed by `campaign-perf/nvme/bench/run.json`,
starts one too and prints the figures.

A harness task changes none of `campaign-perf/bench/check/`, the three sources that the
check includes from the driver (`campaign-perf/bench/src/inputs.rs`,
`campaign-perf/bench/src/json.rs` and `campaign-perf/bench/src/sha256.rs`),
`campaign-perf/nvme/bench/workload.json` and `campaign-perf/nvme/bench/shape.json`.

- **The driver and the check are those of `campaign-perf/bench/`.** They read the device
  kind from the workload of the directory they are given. For the kind `nvme` the check
  starts the measure's word `kinds-measure` with `KESTRIKE_CELL_KIND` as `nvme`, the
  disk's serial as `KESTRIKE_CELL_SERIAL` and the constant cache name `vol-0` as
  `KESTRIKE_CELL_VOLUME`. A change of the shared driver or check makes no record of these
  units stale by itself, since their records list the files of this contract's own
  directory. A reader of a record therefore compares the driver's and the check's blobs at
  the record's commit with the ones the reader runs.
- **The disk.** `CAMPAIGN_PERF_VOLUME` holds the disk's serial. The check reads the serial
  under its gate lock and starts no measure on a disk of another serial. A run overwrites
  the disk's metadata units and the workload's objects inside 64 GiB, so the variable
  names a disposable disk of this cell alone. The admission rules of
  `campaign-perf/policy.md` under "What must stay" hold for each run here.
- **The workload** `campaign-perf/nvme/bench/workload.json` is
  `verification/measurement/targets/workload-nvme.json` with three values changed:
  `durations.steady_s` 1, `durations.restart_span_s` 1 and `durations.refill_cap_s` 300.
  The population stays 600,000 objects, since the load is the fill's timed phase. A case
  of the check compares the two files line by line and admits the three values alone as
  their difference, so its `inputs` rows are the sealed ones. A row can be stale in this
  tree, a run does not compare it with the tree, and the next seal restates both files
  together.
- **The shape** `campaign-perf/nvme/bench/shape.json` is the record of the `nvme` cells in
  `verification/measurement/targets/shape-records.md`, of SHA-256
  `2e86f841a82550787dda8dd11ea89e06e4556971efe843ffdcd5338451b6f209`: 8 read operations,
  16 read commands, a read-ahead of 1, buffers of 131,072 bytes, a command table of 24
  and one metadata command.
- **The clock.** The measure's timed loop reads `CLOCK_MONOTONIC` in whole microseconds.
  A turn runs from the reading ahead of one poll to the reading ahead of the next, or to
  the loop's last reading. Every sum is a multiple of 1,000 nanoseconds.
- **The compare.** The bench command's runs take the measure's compare `edges`: no byte of
  a fill is made in a phase, and a hit is held to its key, its version, its length and the
  first and last 64 bytes of its record, and one hit in 64 to every byte. Under the
  compare `whole` a large part of the owner thread's work on a fast disk is the harness's
  own. The driver names no compare: for the kind `nvme` the check hands the measure
  `KESTRIKE_CELL_COMPARE` as `edges` unless its option `--compare whole` stands.
- **The clock provider.** The check hands the measure `KESTRIKE_CELL_CLOCK` as `scripted`,
  so a run needs no clock daemon on the host. Both numbers leave out what a shipped owner
  spends on its clock provider and on its storage's tick. A hit reads no provider. A
  fill's publication reads it at most once a millisecond, which is about 0.05 percent of
  the thread. On one drive the shipped provider moved the hits' rate by 0.01 percent, in a
  range of -0.21 to 0.23. A change of the provider itself is no change that these units
  can judge.
- **The generator's bound.** The run's `cell-record` states `generator.share_ppm`, the
  part of the saturation that the harness's own compare takes, in parts per million. The
  driver prints no figure and names the generator where that share is 250,000 or more or
  is null. The plain trial run under `edges` read 10,202, and the runs under `whole` read
  237,000 to 240,000.
- **Correctness.** The correctness command names `--compare whole`, so it holds every byte
  of every hit to its key's pattern at the version the read reports. It also holds that
  version to the get's own, which is 1 in this workload. The check fails a run by an
  assertion where the measure exits nonzero, a get reads `mismatched`, a get of the
  saturation reads `error`, or the saturation holds no hit. A candidate that hands off
  other bytes between a record's first and last 64 is refused there; a bench run would
  show it on one hit in 64 alone.

## nvme-hit-path

The metric is `busy_ns_per_hit`, and lower is better: `busy_ns` over `hits` of the
measure's line `BUSY`, the saturation phase's count.

- A turn of the saturation is busy where its poll hands the loop a read event, a verified
  chunk or a read's end. A turn that serves a miss's fill and finds no read event is idle.
  This is the rule of `ebs-hit-path`.
- The harness compares the ends of each hit's record, and every byte of one hit in 64, in
  the settle of a busy turn, and reads `CLOCK_MONOTONIC` ahead of and behind the compare
  of each chunk. Both the compare and those readings are the harness's own work and stay
  inside the number. Their code stands outside the surface, so both builds of a session
  run them on one workload and seed. The run's record states the compare's part of the
  saturation as `generator.share_ppm`.
- Surface (**working**): `storage/volume/read.rs`, `storage/volume/tick.rs` and
  `storage/record/crc32c.rs` under `crates/kestrike/src/`.
- The phase's last busy turn ends at the loop's last reading, which can stand ahead of
  that turn's settle, so at most one settle of a phase stays outside the number while its
  hits count.
- Guardrails, each at most 1 percent worse (**working**): `hit_throughput`,
  `fill_throughput`, `verified_hits` and `hit_p99_us`, as `campaign-perf/policy.md`
  defines them. The two throughputs are the run's `MEASURE` lines `nvme.hit-throughput`
  and `nvme.fill-throughput`. The other two come from the saturation's rows of the run's
  samples file.
- `min_effect`, `design_effect`, `max_block_regression` and the share of attributed cost
  are set at the enrollment, from the noise of runs on the units' host and from the shift
  between two builds of one commit. In the plants' trial `made_ns`, which is time of
  source that no patch touched, read 2 to 2.5 percent lower in each planted build than in
  the plain one.

## nvme-fill-path

The metric is `busy_ns_per_fill`, and lower is better: `busy_ns` less `made_ns`, over
`fills`, of the measure's line `FILL-BUSY`, the load phase's count. The driver prints the
difference as `fill_ns`.

- A turn of the load is busy where its poll hands the loop a read event, or where one of
  these happened between its poll and the end of its settle: a payload write or a metadata
  command was submitted or ended, by the volume's own six counters; a fill took bytes of
  its body; an operation ended. The copy and the checksum of a body run in the settle, and
  the poll ahead of it can find nothing, so a rule that reads ends alone would leave them
  out. A turn that only retries a submit the volume refused is idle.
- `made_ns` is the harness's own work inside those turns: the time between the loop's two
  readings around the preparation of each fill, in which the harness makes the fill's
  pattern bytes under the compare `whole`. Under `edges` no byte is made there, and
  `made_ns` read 54 ns a fill in the plain trial run. A fill's source bytes then come
  from a pool of 64 MiB, so `busy_ns_per_fill` holds the read of a body from memory
  outside the core's cache. In the trial runs that pool held 1.2 MiB and stood in the
  core's own cache of 2 MiB, so their figure holds no such read. Whether 64 MiB stands
  outside the cache that the cores share depends on the host, and the trials' host
  states 36 MiB of it. So the number compares two builds on one host and is no price of
  a fill from memory. The load's first fills are prepared ahead of its first turn, so
  their preparation is in neither `busy_ns` nor `made_ns`.
- What else the harness does in a busy turn stays inside the number: the loop's own clock
  readings, the staging of each sample row, and the release of each pattern buffer under
  the compare `whole`.
- A saving is time of the owner's thread that a fill no longer costs. Work that a change
  moves to another thread, into an idle turn or outside the load is no saving, though the
  number falls by it. An audit reads `busy_turns`, `idle_turns` and `span_us` of the line
  beside the number.
- `fills` counts the fills of the load that ended acknowledged. The driver holds it to the
  load's acknowledged rows in the run's samples file.
- Surface (**working**): `storage/writable.rs`, `storage/volume/write.rs` and
  `storage/record/crc32c.rs` under `crates/kestrike/src/`.
- Guardrails (**working**): `fill_throughput`, `hit_throughput`, `verified_hits` and
  `hit_p99_us`, each at most 1 percent worse.
- `min_effect`, `design_effect`, `max_block_regression` and the share of attributed cost
  are set at the enrollment, as for the hit.

## Controls

- **The slow control does not reach the owner's turn.** Under `CAMPAIGN_SLOW=f` the driver
  spends `f` times each unit's time behind the run and adds each spend to its time. It
  stretches both metrics and shows that the judge sees a slower number. It says nothing of
  whether the count holds the owner's work. Since both numbers move by one factor, it does
  not show which of them a row reads: the audit of a unit's harness compares the metric's
  name in the row with the unit's.
- **The plant does.** For each unit, a patch in a scratch copy spins on the monotonic clock
  for a twentieth of that unit's own figure: for the hit, once where the volume's tick
  hands over a read's end (`crates/kestrike/src/storage/volume/tick.rs`), and for the
  fill, once where a fill first takes its staging buffer
  (`crates/kestrike/src/storage/writable.rs`). No patch is committed. A series is five
  runs a side at one seed, plain and planted by turns, and compares the medians of the two
  sides. The planted unit's number must rise by about 5 percent and the other's stay. A
  series with a run missing gives no verdict. Each side is one build, so the comparison
  also holds whatever else differs between the two builds: report `made_ns` over `fills`
  of each side beside it.
- **The stop rule.** Where the hit's plant moves the median of its number by under 2.5
  percent, or a plant moves the other unit's median by more than 1 percent, neither unit
  is enrolled.

## findings

A kept change is one the benchmark judge credits in two sessions and the three lenses
pass.
