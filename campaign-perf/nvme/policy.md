# Policy

The two units of this contract read the time one owner thread is busy on a local NVMe
disk: `nvme-hit-path` for a verified hit, and `nvme-fill-path` for an acknowledged fill.
One run gives both numbers. A unit's harness task reads the objectives under the heading
that carries the unit's id.

Neither unit is enrolled. No ledger, control, calibration or audit of either stands, and
every number marked **working** waits for the enrollment's measured runs on the units'
host. The tables `[budgets]` and `[measure]` of `project.toml` are working too: they hold
the values of `campaign-perf/project.toml`, which were sized for a run of about 74
seconds, and a run of this contract took 117 to 119 seconds in the plants' series.

The plants' series is a trial ahead of the enrollment: fifteen runs at one seed of the
measure built at commit `6b5c427ff2ae`, in the order plain tree, the hit's plant, the
fill's plant, five times over, on a host that is not the units' own. It ran the two
plants beside one set of five plain runs, where the rule under "Controls" gives each
plant a series of ten. Every figure that this file cites from the series is of those
three builds, and files of the cell's harness have changed since that commit. Three
things the series does not show. Its order was fixed, so a slow drift over the series
would look like a plant. No null build was among its builds, so a difference that two
builds of other bytes bring would look like a plant too. No rule says which of two
series decides. The tree records neither the builds nor the host nor the count of the
earlier runs under `whole` that this file cites in two places, so those two figures
are background and decide nothing.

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

A harness task changes none of `campaign-perf/bench/check/`, the four sources that the
check includes from the driver (`campaign-perf/bench/src/inputs.rs`,
`campaign-perf/bench/src/json.rs`, `campaign-perf/bench/src/record.rs` and
`campaign-perf/bench/src/sha256.rs`),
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
  spends on its clock provider and on its storage's tick. A change of the provider itself
  is no change that these units can judge.
- **The evidence of a run.** The check and the driver each hold the run's `cell-record` to
  the form they read and an exit of 0, to the run, the kind, the seed, the workload, the
  shape, the compare and the clock that they launched, the samples file to the SHA-256 that the
  record states, and the samples' first line to the run, the kind, the seed and the
  workload that they launched. Each ends at 128 where one of these does not hold, the
  check behind a measure's exit 0 and the driver behind a check's exit 0; the correctness
  bullet of `campaign-perf/policy.md` states what the check reads from another end of
  the measure. Each
  also holds the record's `executable_sha256` to the SHA-256 of the program that stands
  published at `target/campaign-perf/measure`: the record states the digest of the
  published program, so a record that a program of another build wrote with its own digest
  ends at 128. The writer of a record states that digest itself, so the compare does not
  show which program wrote the record.
  That compare shows nothing of the tree that the program was built from, so a driver that
  is started with no new build behind a change of the surface prints a figure of the
  earlier build. The driver alone reads
  the lines `BUSY` and `FILL-BUSY`: it takes exactly one valid line of each word, holds
  their spans, hits and fills to the samples file, and ends at 128 where one of those does
  not hold. Behind a check that exited 0 it also ends at 128, with no figure, where the
  saturation of the samples file holds a get row that is no hit; the check of this tree
  fails such a run by its assertion first, and the driver forwards that status. One
  exception stands: where the driver cannot start the thread that reads the check's
  output, it ends at 128 and names the check's status in its reason.
- **The generator's bound (working).** The record states `generator.share_ppm`, the time of
  the harness's own compare over the saturation's span, in parts per million. The driver
  computes it from the generator's members, and at 250,000 or more, with no such
  record, with a `pattern_us` of 0, with another `pattern_bytes` than 67,108,864, with
  another `hit_bytes` than the bytes of the saturation's hits in the samples file, or with
  fewer `compared_bytes` than the compare of the run reads at the least, 128 for each hit
  of the saturation under `edges` and the bytes of those hits under `whole`,
  it prints no figure and names the generator. The share is of the span and not of
  `busy_ns`, so the compare's part of a hit's number is larger by the thread's idle part.
  No bound qualifies the load: the harness's preparation is taken out of its number. The
  fifteen runs of the plants' series read 15,645 to 16,380 under `edges`, and earlier runs
  under `whole` read 237,000 to 240,000.
- **Correctness.** The correctness command names `--compare whole`, so it holds every byte
  of every hit to its key's pattern at the version the read reports. It also holds that
  version to the get's own, which is 1 in this workload. The check fails a run by an
  assertion where the measure exits 1 and no record of this launch states exit 0, as
  `campaign-perf/policy.md` states under its correctness command beside the four ends
  that read unknown, where a get
  reads `mismatched`, where a get of the
  saturation reads `error`, `refused` or `miss`, or where the saturation holds no hit. A candidate that hands off
  other bytes between a record's first and last 64 is refused there; a bench run would
  show it on one hit in 64 alone. Under `whole` the harness hands a fill's bytes over in
  one piece, and under `edges` 64 bytes and then the rest. So a fault of the second
  hand-over alone, which a bench run times, is held to every byte on one hit in 64 of the
  bench run and by no hit of the correctness run.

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
  of both units' numbers between two builds that behave alike and differ in their bytes.
  Two builds of one tree can be the same bytes and do not show it. In an earlier series
  of the plants under `whole`, `made_ns`, which is time of source that no patch touched, read 2 to 2.5
  percent lower in each planted build than in the plain one.
- A saving is time of the owner's thread that a hit no longer costs, by the rule of
  `campaign-perf/policy.md` under "What must stay": work that a change moves out of the
  busy turns is no saving. An audit reads `busy_turns`, `idle_turns` and `span_us` on the
  line `BUSY` of the run's output.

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
  `made_ns` read 56 to 60 ns a fill in the plants' series. The load's first fills are prepared
  ahead of its first turn, so their preparation is in neither `busy_ns` nor `made_ns`.
- Under `edges` a fill's bytes come from a pool that the measure draws once, ahead of the
  first zeroing: 8,192 blocks of 64 bytes and a run of 2,147,483,648 bytes, which the
  run's record states as `pool_bytes`. Each of the fifteen records of the plants' series
  states that count. A fill's body
  is one block and then a slice of the run. The load fills its keys in their order, and
  each key's slice starts 253,952 bytes behind the last one's, which is the largest record
  of this workload or more. The slices of keys in a row share no byte, and the load takes
  each of the run's 262,144 starts once before it takes one again. What the number holds
  of a read from memory therefore depends on the host's caches. It compares two builds on
  one host and is no price of a fill from memory.
- The measured owner acknowledges a fill with its journal closed, so the number holds none
  of the journal's writes that a shipped owner makes.
- What else the harness does in a busy turn stays inside the number: the loop's own clock
  readings, the staging of each sample row, the release of each pattern buffer under the
  compare `whole`, under `edges` a second entry into the fill's receive path, since
  the pool hands each fill over in two pieces, and the readings of the volume's
  counters in each turn of the load: one ahead of the poll, and a second behind the
  settle in a turn in which no operation ended.
- A saving is time of the owner's thread that a fill no longer costs. Work that a change
  moves to another thread, into an idle turn or outside the load is no saving, though the
  number falls by it. An audit reads `busy_turns`, `idle_turns` and `span_us` on
  the line `FILL-BUSY` of the run's output.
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
  (`crates/kestrike/src/storage/writable.rs`). No patch is committed. A series is ten runs
  at one seed, plain and planted by turns with the plain one first. A plant's move of a
  number is the median of its five planted runs over the median of its five plain runs,
  less 1. The expected move is the spin's own length, timed alone on the host, over the
  plain median. Each plant has to move its own number by 0.5 to 1.5 times that (working)
  and the other number by 1 percent at most, up or down. A series with a run missing gives
  no verdict.
- Each side of a series is one build, so the comparison also holds whatever else differs
  between the two. Report for each side the generator's `pattern_us`, which times the
  harness's compare under `edges`, and `made_ns` over `fills`, which times no making
  there.
- **The stop rule.** Where the hit's plant moves its own number by under 2.5 percent, a
  plant stands outside its band, or a plant moves the other unit's number by more than 1
  percent, neither unit is enrolled. The report of the enrollment holds every run of every
  series, a stopped or an incomplete one among them. A second series of a plant runs only
  behind a change of the plant, of the harness or of the host that the report names.

## findings

A kept change is one the benchmark judge credits in two sessions and the three lenses
pass.
