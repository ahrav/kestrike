# Value rules for the targets of the device kind `io2`

This file fixes what the rows of the kind `io2` measure and how each target value is computed. The kind's workload file, `workload-io2.json`, names this file under `inputs` with its SHA-256, so the kind's first seal fixes these rules together with its workload. The figures in angle brackets are written once the cell's probe stands: each is read from the device's statement or from the cell's probe, and none from a test, from the files of the kind `ebs` or from an estimate. The rules of the kind `ebs` stand in `value-rules.md` of this directory; a rule of that file holds here only where this file states it.

## The kind and its device

The kind `io2` is one Multi-Attach io2 volume attached to its owner host. The binder binds it as its kind `ebs`; the word `io2` names the volume type that the product's zone adapter creates for every shard, and it is the kind word of this directory's files `workload-io2.json` and `targets-io2.json`.

The cell that measures the kind: a volume of <size> GiB provisioned at <IOPS> IOPS, whose throughput limit at that provision is <volume MiB/s> MiB/s, on a host of class <class> whose own limits to its volumes are <host IOPS> IOPS and <host MB/s> MB/s. A run uses the first 64 GiB of the volume. The hardware manifest of this repository (`scripts/hardware-profiles.json`) names the class `r8gb` in its two aarch64 platform rows; the region of the cell does not offer that class, so the cell stands on <class>, of the same processor generation, and the rows of this kind are sealed on the cell's own platform row.

## Scope

- Start commit: `430275f9df4520fac3c0244232bde336efae994f`. The baseline's executor is that commit's tree with this kind's module laid over it, built by the recipe `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe-io2.md`.
- Executor: the ignored case `measure` of `crates/kestrike/src/storage/device/spdk/hardware_tests/io2/`. The ignored case `characterize` of the same module prints the raw volume's figures, and the ignored case `judged` reads a measure run's record and prints one result line for the cell's controller; it judges no figure.
- Boundary: every measure is taken at the volume, on one host. A hit ends at the last verified byte the volume hands its caller. A fill ends at its acknowledged publication. Each span of a steady phase starts at the request's intended time on the open-loop tape. The network path between a client host and an owner is outside every span.
- Composition: the owner and the executor run as cases of the `kestrike` crate's test build, started on the cell. The measured owner is the fixture owner over a bare volume: it holds no duties, no store lane and no open journal. The executor is a release test build of that owner, so no figure of this kind is a timing of a shipped build.
- The hit-latency ceilings of `verification/measurement/policy.json` are end-to-end figures measured at a client host. A value at the volume's boundary is necessary for an end-to-end figure and does not show it.

## The workload's figures

- Sizes, weights, `volume_gib`, `population_objects`, `concurrency`, `miss_share`, the durations and the seeds are those of `workload-ebs.json`, which `value-rules.md` explains under "The workload's figures". The four classes hold bodies of 8,192, 15,743, 241,011 and 8,076 bytes at equal weights, 68,255.5 bytes on average, and 68,291.5 with their metadata.
- `requests_per_second` is half of the hit rate that pilot runs of the case `measure` read in the saturation phase of the arm with no pass, on the cell, rounded down to a hundred. The hit rate of a run is `hits` of its `RECORD`'s `saturation` over that span's `length_us`: `hits` counts the gets answered with a hit, and the span's `completed` also counts a get that missed and the fill it queued, so it is not the figure. Half of what the path can do keeps queueing out of a latency. The rate is a working value: until the pilot's rate is written, the file holds the figure of `workload-ebs.json`, and a run's `RECORD` states the rate it ran at among its working values.
- `raw_flush` is false, as for the kind `ebs`.
- The inputs of the workload file are this kind's own: the source files of the module, the recipe, this file and the thirteen tool files. It names no other file of the cell's directory: the baseline's executor takes the start commit's cell and a candidate's takes its own tree's, as the section "Whose change a row measures at the final head" states.

## The two arms and their eight rows

A run has two arms on one tape and one seed. The arm with a capture pass in flight runs first, in a tenure of its own, and the arm with none is the five phases that `value-rules.md` states under "Rows". Each row takes 5 runs, one for each seed of the workload file, and the rule `median`.

| Id suffix | Unit | Direction | Arm | Span of the run |
|---|---|---|---|---|
| `hit-latency-p50` | ms | below | no pass | steady |
| `hit-latency-p99` | ms | below | no pass | steady |
| `fill-latency-p99` | ms | below | no pass | steady |
| `hit-throughput` | bytes/s | above | no pass | saturation |
| `fill-throughput` | bytes/s | above | no pass | load |
| `hit-latency-p50-capture` | ms | below | capture | capture steady |
| `hit-latency-p99-capture` | ms | below | capture | capture steady |
| `hit-throughput-capture` | bytes/s | above | capture | capture saturation |

- **The arm with no pass.** The load fills the population in a closed loop at the workload's concurrency. The steady phase plays the open-loop tape at the workload's rate: hits on uniform keys of the population and the workload's share of requests for keys outside it, each answered by a fill. A fill is sent for a get that missed and carries that get's intended time, so a fill's time holds the get that missed and the fill's wait for a free slot of the concurrency. The saturation phase plays hits in a closed loop at the workload's concurrency. The judge's lines for this arm are relayed as the judge printed them.
- **The capture arm.** Its tenure zeroes the volume, opens cold and loads the same population in a closed loop. The capture steady plays the tape's steady rows whose key lies below the population, each at its intended time, and no miss row. The capture saturation plays the tape's saturation rows in a closed cycle for `saturation_s`. No fill is sent inside a capture span. The judge runs on this arm's own samples file, and of its lines the run relays `hit-latency-p50`, `hit-latency-p99` and `hit-throughput`, each with `-capture` behind its target's name.
- Every relayed line carries `"members": {"warm_install_run": N}`, the install tick of the executable that printed it. A run counts where that reads 1,048,576, the tick of the measure executable the recipe builds.
- A row counts successes alone: a latency row is a quantile over the hits, or over the acknowledged fills, and a rate row sums their bodies. A get or a fill that the cache refused or that ended in an error counts for no measure. A run's `RECORD` states the refused and the failed gets of each capture span and of the saturation span of the arm with no pass. Those of the steady span, and each refused or failed fill, stand as rows of the arm's samples file, which `RECORD` names by its digest, and in no count of `RECORD`.
- A text that states a row of this kind states beside it the refused and the failed requests of the span the row was read from, where `RECORD` states them: each capture span for a row with `-capture`, and the saturation span of the arm with no pass. For a row read from the steady span of that arm and for the fill rows `RECORD` states no such count; the text then says so and names the samples file by the digest `RECORD` gives, where they stand. A row counts successes alone, so a run that refuses or fails requests can read faster than one that serves them all, and a reader of the row alone cannot see it. `RECORD` owes those counts for the steady span and for fills to the next change of the measure case.
- A run of the arm with no pass also records the first recovered hit, the origin load, the refill time and the two further hit latencies that the judge prints, and no row of this kind judges them.

## What a sample's sixth column and a rate row count

Column six of a sample row is the body size of the request's workload class. It reads the same on a hit, on a miss and on a refused fill, so it is a size the workload names and no count of bytes that moved. `hit-throughput` and its twin with a capture pass in flight are the body bytes a second of the hits of the saturation span, and `fill-throughput` is the body bytes a second of the fills acknowledged in the load phase. They are rates of two phases: no text of this kind adds them or sets one against the other as one rate.

A run of the arm with no pass prints `refill-time` beside the kind's rows: the time from the cold-start command to the last acknowledged fill of the population, with every key of the population acknowledged, on one unit. It ends at an acknowledgment and reads no GET, so it is no time at which a client's share of hits returned and no time from an outage. The line is judged over the run's own samples of that one unit: no step of this kind merges the samples of several units or judges a samples file brought in from elsewhere. The capture arm opens and closes its `restart` phase and its `refill` phase at one reading and sends nothing in them: there the phase is not exercised, and no text of this kind states it as a duration, a zero among them.

## What the capture arm measures and what it does not

The capture arm measures a hit while one capture pass of the storage stands in flight on the serving thread's volume. The case steps the pass itself through the storage's own capture calls, in the order a tenure's duties take them, one transition for each poll of the timed loop: the pass starts at the capture steady's opening reading, walks the membership, takes the side list, encodes the cut, writes and reads back one checkpoint unit at a time, proves the cut intact and ends. It publishes nothing.

- **In flight** means started, not released and not finished. Once a poll the case reads the storage's word for its pass and sums, for each capture span, the microseconds in flight and the microseconds released.
- **The 95 percent rule.** A run prints the capture arm's lines only where the pass stood in flight for 95 percent or more of each capture span, released for none of either, ran to its end with its cut proven intact, and the arm's samples were published and judged. A run that fails one of these prints every line of the arm with no pass and no line of the capture arm, and its `RECORD` states what kept the lines back. The share is a working value, stated in `RECORD`.
- **The pace.** The unit writes are paced at one interval: the least whole number of microseconds at which the pass's units, one interval each, outlast `steady_s`, `saturation_s` and a margin of 30 s. The run holds no timed gap between the two capture spans: the 30 s are the margin by which the paced units outlast the spans, and behind the capture saturation's close the case runs the pass to its end with no pace, outside the span, and cuts a pass that has not ended 30 s behind that close. The pace and its margin are working values, stated in `RECORD`.
- **The encode.** The case encodes the whole cut inside one poll of the serving thread, where the product's pass encodes on helpers. The hits due during that poll carry its time, `RECORD` states it as the pass's `encode_us`, and the stall is a cost of this case's pass alone.
- **How the arms differ.** Each arm runs in a tenure of its own inside one run, so the capture arm pays a second zeroing and a second load. The two arms differ by the pass, by the misses (the capture steady holds no fill, and the steady of the other arm carries the misses of the tape), by the tenure and by the order.

What the capture arm does not measure:

- a fill under a pass: the capture spans carry hits alone, and on the measured owner a fill published under a pass releases the pass;
- the duties' pass: the pass a tenure's duties run, with its encode on helpers;
- the store lane and the Publish: nothing is published, and the measured owner holds no lane;
- the journal: the measured owner holds no open journal, so no fill of a run appends a journal record.

The trigger for the composition that measures them: the first change that touches one of those on a path a hit or a fill takes owes that composition and a row by an append, ahead of its landing.

## What the fill rows of this kind's first seal measure

The rows of the first seal are measured in a tenure that opens no suffix log. A fill there appends no journal record. `fill-latency-p99` is timed from the intended time of the get that missed to the fill's end, so it holds that get, the fill's wait for a free slot of the concurrency, its payload write and its publication, without the record that a fill appends once a tenure's suffix is open. `fill-throughput` is the bodies of the load's acknowledged fills over the load's span, a closed loop at the workload's concurrency in which each fill is a payload write and its publication without that record. The capture arm of this seal holds hit rows alone. The fill of a tenure with an open suffix log, with a capture pass in flight and with none, is measured by rows that a later append adds under their own rule file (`value-rules-io2-journal.md`); until they stand, the publication with a capture pass in flight is not measured.

## Three bounds, kept apart

Each row of the kind is read against three figures. They are different things, and no record of this directory names one as another.

1. **The physical lower bound** is derived. It states what no implementation on this volume can beat, from the fewest device round trips a request needs and from the rates the device states. A hit must read its object's bytes from the volume and a fill must write them, and a device command carries at most the volume's transfer limit of <transfer limit> bytes, so a request of `b` bytes needs `ceil(b / transfer limit)` commands, which can all be in flight at once. For the workload's four classes the fewest commands are <n1>, <n2>, <n3> and <n4>. In time, the device states no floor for the round trip of one command; the one bound its statement gives is the time the request's bytes take at the stated maximum throughput, which is the limit of a latency row (the section "The limit of a row"). The round trip that the raw volume shows at queue depth 1 is a measured figure: it stands under the third bound and is never named a limit.
2. **The provisioned limit** is derived from what the cloud sells, with no run. For a rate row it is the least of four figures: the volume's IOPS over the fewest commands a request needs, times the request's bytes; the volume's throughput limit; and the same two figures of the host. A throughput limit counts the bytes a request moves on the device and a rate row counts bodies, so each of the two throughput terms is scaled to bodies: the term times the body over the device bytes a hit moves at the volume's own block, as the section "The limit of a row" derives them. The volume's block is the sector size the binder reads from it, and the cell's volume states 512 bytes, so the scale is 68,255.5 over 68,736. At the workload's mean hit of 68,255.5 bytes and one command a hit the provisioned limit is `min(<IOPS> × 68,255.5, <volume bytes/s> × 68,255.5 / 68,736, <host IOPS> × 68,255.5, <host bytes/s> × 68,255.5 / 68,736)` bytes a second. For a latency row the host's settings state no tighter rate than the volume's, so its provisioned figure equals its limit; and the open-loop rate stands below the IOPS limit, so the provisioned rates queue none of the tape's commands: at `requests_per_second` times the commands a request costs, the tape asks for <tape IOPS> IOPS of <IOPS>.
3. **The best measured implementation** is measured, on the cell, in two figures: the raw volume under the workload's sizes and rates through fio (the class `characterization`), which is the row's ceiling, and the cache at the start commit (the class `baseline`), which is the row's floor.

The cache's own cost in device commands stands beside the bounds as a fourth, attributed figure. At the start commit a hit reads through buffers of 16,384 bytes with four read commands in flight, so the four classes cost 1, 1, 15 and 1 commands, 4.5 on average at equal weights, and the provisioned limit at that cost is `<IOPS> / 4.5` hits a second. The distance between that figure and the provisioned limit at one command a hit is the cache's code, and the distance between the baseline and that figure is what the report attributes with the raw runs.

## A ceiling for each resource

A request spends more than device commands. For each resource the derived ceiling of a rate row is the resource's rate over what one request costs in it, and the least of them binds:

| Resource | Its rate | What one hit costs in it |
|---|---|---|
| Device commands | the least of the volume's and the host's IOPS | the commands a hit needs: 1 at the transfer limit, 4.5 at the start commit's read size |
| Device bytes | the least of the volume's and the host's throughput limits | the bytes a hit's reads move on the device: its record up to the next whole block of the volume, 68,736 on average at a block of 512 bytes and 69,632 at a block of 4,096, for a body of 68,255.5 |
| Processor time | one second a second of the owner's one serving thread | the thread's seconds a hit, read from the run's own processor accounting at saturation |
| Memory traffic | the host's measured copy rate | the bytes a hit copies between the device's buffer and its caller |

The first two rows are derived from provisioned figures alone. The last two need one measured figure each of the start commit, and the report states them as measured. The network between a client and an owner is outside every span of this kind, so it has no row. A measured row joins that comparison only where its figure is a cost of the request alone. At this seal the processor's figure includes the thread's polling and memory traffic is not measured, so the comparison is among the device's two rows.

The third row stands on what a run's `RECORD` states of the saturation span of the arm with no pass, whose timed loop serves on one thread: the thread's processor microseconds `cpu_us`, the microseconds of the run's clock they were read over, `cpu_window_us`, the span's `length_us` and its `hits`. What one hit costs is the thread's share of its window times the span's time a hit: `(cpu_us / cpu_window_us) × (length_us / hits)`. The processor clock is read no closer than a grain of 10 ms, where the five phases read their own clock, so the window can lie short of the span by more than the grain; `cpu_us` is paired with `cpu_window_us` and never with `length_us`.

- The figure charges the span's other rows to its hits: `completed` also counts a get that missed and the fill it queued, and their processor time lies in `cpu_us`. So the row is an upper bound on what one hit costs, and the run's record line of the row states `hits` and `completed` beside the figure, so that a reader sees the share.
- The figure also charges the thread's polling to its hits. The timed loop polls the volume once a turn and waits for nothing, so the thread is busy for its whole window and its share of the window reads near one whatever a hit costs. The figure is therefore an upper bound on what a hit costs the processor, and the rate it gives, one second over it, is a lower bound on the processor's ceiling, near the run's own hit rate. It binds no row, and no text names the processor as the resource that binds a rate. A text that states the row prints the share `cpu_us / cpu_window_us` beside the figure.
- A run in which fewer than two readings lie inside the span states null for `cpu_us` and `cpu_window_us` and gives the row no sample. It counts as a run for every other row. The row's value is computed over the runs that gave a sample, and the text that states it names their count; a row with fewer samples than the runs the kind's seal asks is not sealed.

Two things are owed. Memory traffic is not yet measured: a run's record states neither the bytes a hit copies nor a copy rate of the host, no target row of the kind rests on memory traffic until a run's record states the bytes a hit copies and the cell's characterization states the host's copy rate, and no draft of a target names a ceiling for that resource before then. The processor's cost of a hit apart from the thread's polling is not yet measured either: it needs the measure case to count the thread's time on turns that completed a request apart from turns that found nothing.

## The ladder of baselines

The rows of the kind stand on a ladder that starts at the raw device, and each rung is measured on the one cell:

1. The raw volume through fio (the class `characterization`): the ceiling.
2. The cache at the start commit with no capture pass (the class `baseline`, the plain rows): the floor of those rows.
3. The cache at the start commit with a live capture pass (the class `baseline`, the rows with `-capture`): the floor of those rows.
4. The cache at a later commit (the class `candidate`), judged against its sealed value.

The raw rung reaches the volume through the kernel's block layer, and the cache reaches it through a user-space driver. Where a pilot shows a cache row at or past its raw counterpart for that reason, the ruling of the row's fraction says so, and a raw rung through the user-space driver is owed as a further rung by an append.

## The limit of a row

Each row holds a limit beside its ceiling. The limit is derived and not measured. For each resource a request spends, it takes the rate that the device or the host states, with the statement the rate comes from, and the arithmetic from that rate to a bound on the row's measure; the least of the terms is the row's limit. The ceiling run is the limit's measured check: a ceiling that beats its limit by more than the noise floor shows an error of the derivation or of the run, and the kind is not sealed on it. The judge states, for each judged value, its share of the limit and the share that the raw device reaches as measured, and a report states a row as met together with that share.

For the three rate rows of this kind (`hit-throughput`, its twin with a capture pass in flight, and `fill-throughput`), in bytes a second. In a targets row the limit holds its terms, how they combine, its value and the provisioned figure; a term holds its resource, its rate with the unit, the bound that this rate alone puts on the measure, the derivation in words and the evidence that states the rate.

| Term | Rate | From the rate to the bound |
|---|---|---|
| The volume's commands | <IOPS> IOPS, provisioned | one command a request at the workload's mean of 68,255.5 bytes: <IOPS> x 68,255.5 |
| The volume's bytes | <volume MiB/s> MiB/s, by the vendor's rule for the provisioned IOPS | <volume MiB/s> x 1,048,576 device bytes a second, of which the measure counts the bodies: x 68,255.5 over the bytes the storage moves for a request, 69,632 on average for a fill and 68,736 for a hit at the volume's block of 512 bytes |

The terms combine as the tightest, and the first is the least at the cell's figures, so the limit of a rate row is <IOPS> x 68,255.5 bytes a second. The provisioned figure is what the host's settings leave of it: the class's stated limits to its volumes, <host IOPS> IOPS and <host MB/s> MB/s, set no cap under the volume's rates, so the provisioned figure equals the limit. It holds where one command carries the workload's largest object, which the transfer limit of <transfer limit> bytes confirms. The cache's own cost in commands at the start commit gives a lower figure, <IOPS> / 4.5 requests a second, which is the cache's and no limit.

The throughput measure counts an object's body alone: a sample's byte count is its class's body, as the cell's timed loop records it (`run` of `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/timed.rs`), and the judge sums those counts over the span (`Tally::throughput` of `crates/kestrike-tools/src/measure/judge.rs`). So the mean of a request is 68,255.5 bytes in the first term, and the second term takes the bodies' share of the bytes the storage asks the device to move. Those are whole blocks and hold more than the body and the metadata. A record is a header, the metadata and the body; the header holds 108 bytes and 4 for each window of the payload and one more, at the harness's window of 8,192 bytes 120, 120, 232 and 116 bytes for the four classes (`header_bytes` of `crates/kestrike/src/storage/record/arithmetic.rs`). A fill writes its record in whole units of 4,096 bytes (`record_units` of `crates/kestrike/src/storage/record/layout.rs`, `Volume::write_at` of `crates/kestrike/src/storage/volume/write.rs`): 12,288, 16,384, 241,664 and 8,192 bytes, 69,632 on average. A hit reads its record up to the next whole block of the device, within the record's units (`read_end` of `crates/kestrike/src/storage/volume/attach.rs`): 8,704, 16,384, 241,664 and 8,192 bytes at a device block of 512 bytes, 68,736 on average, and the fill's lengths at a device block of 4,096 bytes. The device's block is the sector size the binder reads from the volume, and the cell's volume states 512 bytes, so a hit's divisor is 68,736. Either divisor leaves the second term above the first at the cell's figures.

For the five latency rows the limit is the one bound that the device's stated rates give: the time that the row's own object takes at the volume's stated maximum throughput. One term each, from that one rate.

| Row | The object at the row's percentile of the sizes | Its bytes, body and metadata | Bytes over <volume MiB/s> MiB/s |
|---|---|---|---|
| `hit-latency-p50` and `hit-latency-p50-capture` | the second of the four classes | 8,240 | <1.96> microseconds |
| `hit-latency-p99`, `hit-latency-p99-capture` and `fill-latency-p99` | the largest class | 241,059 | <57.5> microseconds |

The four classes stand at equal weights, so the sizes reach 25, 50, 75 and 100 percent of the requests, and a bound on a percentile of the times has to hold for the object at that percentile of the sizes. The second class is taken for the median: where the two smallest classes hold a little under half of a tape's hits, the median hit is of the third class, whose bound is larger, and the smaller bound still holds. The fills of the tape are its misses, drawn over the same classes.

Each term's derivation states its assumption in words: that the stated maximum throughput caps the rate at which the bytes of one command move. The vendor states no span for that cap and no floor for the round trip of one command. Each term's evidence is a saved copy of the vendor's statement of the rate. The provisioned figure equals the limit, since the host's stated throughput to its volumes stands above the volume's.

This limit is loose, and every text that states one of the five rows as met or missed says so in these words beside the figures: the limit is the transfer time of the row's bytes at the stated maximum throughput; no statement of the device puts a floor under the round trip of one command, so the limit lies far under what the raw device does, and the row's distance to the hardware is read from its share of the measured ceiling. Such a text prints three shares together: the row's share of its limit, the ceiling's share of the limit, and the row's share of its ceiling. The share of the limit alone is not cited for a latency row, and a row that equals the raw device is not called proof of a physical optimum.

What would bound a latency row if a bound were stated: the round trip of one command to the volume, and the count of commands that a request of the row needs one after another, which is one for a hit and one for a fill where a command carries the whole object.

The ceiling run is the check of every limit. A ceiling that reads better than its limit by more than the noise floor (a raw rate above a rate limit, a raw latency under a latency limit) is refused by the seal; no figure is adjusted to pass, and the ruling of the limits is opened again.

One arithmetic tie joins the two sorts of row, and it is no limit of a latency row. In a closed loop at a stated concurrency the mean time of a request is at least the concurrency over the rate limit in requests a second: at the workload's concurrency of 8 and a limit of <IOPS> requests a second, 8 / <IOPS> seconds. It bounds a mean in a closed loop. The latency rows of this kind are percentiles on an open-loop tape whose rate stands below the limit, so the tie gives them no number.

## The ceiling of a row

A row's ceiling is the result that the characterization command prints under the row's own id in one complete run of class `characterization` on the cell's host, ahead of the kind's first seal: the raw read figure for a hit row, the raw write figure for a fill row, and for a hit row's twin with a capture pass in flight the same raw read figure, since both arms meet one device. The capture arm holds hit rows alone.

| Row | Raw counterpart |
|---|---|
| `hit-latency-p50` and `hit-latency-p50-capture` | `raw-read-p50` |
| `hit-latency-p99` and `hit-latency-p99-capture` | `raw-read-p99` |
| `fill-latency-p99` | `raw-write-p99` |
| `hit-throughput` and `hit-throughput-capture` | `raw-read-rate` |
| `fill-throughput` | `raw-write-rate` |

The characterization command is the ignored case `characterize`. It runs `measure-judge fio-run` on the volume's kernel node and `measure-judge fio` with that run's receipt, from the same sealed tools a measured run uses, and prints each of the five raw lines again under each id it bounds, eight lines in all. A latency line carries the raw line's value, low and high as the judge printed them: one figure in all three, fio's own percentile, with no interval. A time is not converted. A rate line carries the least and the greatest rate of fio's windows as its low and its high, each window a tenth of the job's seconds, widened where needed to hold the value. A line of a measured run carries other bounds under the same id: for a latency row the samples at the order ranks of 95 percent around its quantile, and for a rate row the least and the greatest rate of the span's ten equal parts.

The raw jobs move whole blocks of 4,096 bytes and a rate row counts bodies. Under a rate row's id the command prints the raw rate in bodies: fio's bytes a second times the classes' bodies over their whole-block lengths at the kind's weights, 273,022 over 274,432 at this kind's classes, each figure rounded down. The tools hand fio each length's share of a job in whole percents, a half, a quarter and a quarter at this kind's weights, and the command refuses a workload whose weights give a length no whole percent, since its raw jobs would draw another mix than the cache's requests. The record states fio's own figure and both sums. The conversion is fixed here ahead of every run and is applied to every run alike; it adjusts no figure to pass a check. So a rate row's value, its limit and its ceiling stand in one unit, bodies a second. The command's `RECORD` also holds the seven lines the judge printed, the digests of fio's output and of the receipt, and the open-loop rate the jobs were paced from.

What the raw run is, as the tools derive it from the workload file: six fio jobs on the first `volume_gib` GiB of the volume, each alone and one behind the other, with direct I/O. The first job writes the whole span once, in blocks of 1 MiB at fio's own queue depth. The five behind it are timed and run at a queue depth of the workload's concurrency. The job behind `raw-read-p50` and `raw-read-p99` reads at random for `steady_s`. Its sizes are the classes' bodies, each rounded up to whole blocks of 4,096 bytes: 8,192 bytes for half of the reads, 16,384 and 241,664 for a quarter each, 68,608 bytes on average. It is paced in bytes at `requests_per_second` times that average. A second job of `steady_s` reads the large class's 241,664 bytes at random, paced at that class's share of the rate; the judge prints its line and no row of the kind takes it. The job behind `raw-write-p99` writes in sequence for `steady_s`, in the sizes and shares of the first timed job, paced at the workload's miss share of the rate. The jobs behind `raw-read-rate` and `raw-write-rate` read at random and write in sequence with no pace for `saturation_s`.

So a raw latency meets no other load on the volume, where a steady hit shares the volume and the serving thread with the fills of the tape's misses.

The raw figures are fio's own: timed from submission, with no wait for a queue slot and no count from an intended send. A cache row is timed from its intended send on the open-loop tape. A ceiling is therefore a figure the cache cannot reach by a margin that the tape's own queueing sets, and for `fill-latency-p99` against `raw-write-p99` the margin also holds the get that missed and the fill's wait for a free slot. The entry that rules a fraction states that margin.

## Inputs of a value

All inputs are runs under the kind's first seal, on the one cell, in the order the run record holds them. A void run repeats and the run behind it takes its place.

- **R**, the ceiling of a row, as the section above states it.
- **M** and **F**, the noise median and the noise floor of a row: the median of the row's values over the cell's first ten complete `noise` runs, five of one build and five of a second build of the start commit's source made in another directory, and the largest distance of a value from M. Where F exceeds 0.10 × M, runs of the same two builds are ordered, one of each in turn, until the row holds twenty lines, and M and F are computed over those twenty. F is rounded up to three significant digits.
- **B**, the baseline of a row: the median of the row's values over the first five complete `baseline` runs of the start commit, one for each seed of the workload file.

## The value of a row

A row's value is its ruled fraction times its ceiling: `value = fraction × R`. The fraction of each row is ruled once, with a panel, from R, B, F and the three bounds, and the row names the ruling. For a `below` row the fraction is 1 or more, and for an `above` row it is 1 or less.

The floor holds whatever the fraction: the judge reads a row `missed` where the judged median is worse than B by more than F. So a fraction that sets a value looser than `B + 2F` for a `below` row, or than `B − 2F` for an `above` row, changes nothing the floor does not already hold, and the figure `(B ± 2F) / R` is the loosest fraction with an effect. The ruling states, for each row, how far the value stands from the ceiling, from the provisioned limit and from the physical lower bound, and names the part of each distance that the cache's code controls.

The judge reads a row `met` where the judged median stands on the target's side of the value by F or more.

A row of the capture arm takes its own B, M and F from the same runs and the same R as its twin. The report states, for each pair, the twin's median less the row's, which is what a capture pass in flight costs a hit at that commit. Each arm runs in a tenure of its own inside one run, the capture tenure first, each behind its own zeroing and its own load of the same population, and the capture spans carry no fill while the plain steady span carries the misses of the tape. So that difference also holds the tenure, the order of the two arms and the absence of fills, and it is a figure of the report and no criterion: each row is judged against its own baseline, which is measured in the same way.

The kind's targets file can hold rows that this case does not measure, such as the rows of a tenure with an open suffix log, which enter the file by an append of their own. The case judges the rows it measures, five of the arm with no pass and three of the capture arm, and hands the judge no other row of the file. A row of another case is judged by that case's runs alone.

## Whose change a row measures at the final head

The base branch has other writers than this work, and the harness itself moves with it: the baseline's executor is the start commit's tree with this kind's module laid over it, so its harness beside the module is the start commit's cell, and a candidate's harness is its own tree's cell. The module is the same bytes in both, but for the one file that holds the module's calls of the cell's items whose form differs between the two cells: `cell_form.rs` in a candidate's tree, and `cell_form.start.rs` laid in its place in the baseline's. Beside the judged runs at the final head, in the same hours on the same cell: five start runs of the sealed workload at the start commit under the class `noise`, whose median less B is the cell's drift since the seal; and, where the reverts apply and build, five control runs at the final head with each merge of this work's changes to the cache reverted. The report states for each row the head's median less the control's as this work's share, and the control's less the start runs' as the other writers' share. None of this changes a value or a row's state.

## What stays fixed

A sealed row stays as sealed. A result changes no value. A row whose inputs are on record later enters by an append for a candidate with no measured run, under these rules.
