# Policy

The owner's answers. The harness task of a unit reads the objectives under the heading
that carries the unit's id and writes them into the unit's rows.

The head lead ruled the row's metric in the owner's place: the unit aims at the time
the owner's thread is busy for a verified hit, since the campaign saves every nanosecond
it can while correctness holds. The notes under `campaign-perf/survey/` record three
surveys on c-ebs-6. The first was taken while the row's metric was `hit_throughput`,
which is now a guardrail (`noise.md`, `profile.md`, `objectives.md`). The second read
`cpu_ns_per_hit`, the process's processor time a verified hit, and showed that it is the
saturation interval divided by the hits, because the owner's thread polls with no sleep
(`noise-cpu.md`). The head lead then re-aimed the row at that thread's busy time. The
third read `busy_ns_per_hit` in twenty runs of the build that counts the busy turns,
beside twenty runs of the build with no count (`noise-busy.md`).

Values marked **working** stand until the head lead rules them in the owner's place.
The ruling replaces each working value here in the head lead's words, and the row's
numbers equal it.

Values marked **provisional** are the head lead's ruling. They stand until the
enrollment's calibration reads the paired-block noise and the sensitivity to
`min_effect` at its own commit on c-ebs-6, as the unit's section states under "The
provisional numbers".

## ebs-hit-path

**What the next enrollment reads.** The committed calibration record
`campaign-perf/controls/ebs-hit-path.calibration.json` and the committed audit
`campaign-perf/audit/ebs-hit-path.json` are of older sources than this tree's, and the
freeze stage refuses the unit until it is enrolled anew. At its own base commit, on the
declared host class, the next enrollment reads three things of the measuring binary
`kestrike-measure` that `check build` publishes:

- The mean run of `busy_ns_per_hit` and its noise, from the runs of the calibration's
  null sessions.
- The ratio for `share.value`, from a profile of one measure run: the part of the owner
  thread's samples that pass through the surface, those of idle turns with them, divided by
  the busy fraction of the run. "Share of attributed cost" below states the rule.
- The generator's share of the saturation, `generator.share_ppm` of each run's
  `cell-record`, against the bound of 250,000 below.

**What the audit answers to.** The next enrollment's audit states these three matters as
they stand here:

- What `WORK` covers. For the load, the saturation and the refill the digest holds each
  distinct row of op, key, bytes and outcome. For the steady and the restart phase it
  holds the set of pairs of op and outcome alone. There a wrong result changes `WORK`
  where it adds the first or removes the last occurrence of a pair in that phase. A stored
  key that reads `miss` adds no pair where an absent key of the tape read `miss` in that
  phase too. `check verify` fails a run with a `mismatched` get in any phase, so such a run
  prints no `WORK` line.
- The idle turns' work reaches the busy time. An owner thread whose idle turns carry
  vector work can hold the processor's fast vector state, and then its busy figure falls
  with no line of the hit changed. A kept change that alters the work of the idle turns is
  read for that: its audit flags that the gain can come from that state. The counts and
  the span of the `BUSY` line do not tell such a gain from less work in a turn, so the
  audit answers "not determined" on this point where no controlled comparison and no
  reading of the state tells the two apart.
- The two citations of the harness's verdict on a hit, both in `cell/ops.rs` under
  `crates/kestrike/src/storage/device/spdk/hardware_tests/`. In a run that compares whole
  and asks for the version, as each run of this unit does, `Local::deliver` compares each
  chunk with its key's pattern, and `judge` answers `Hit` only where every chunk compared
  equal and the read's key, version, split and length are the ones asked. The calibration
  record and the audit hold no pin of that file, and its digest among the `inputs` of
  `bench/workload.json` is of an earlier text. So the audit cites the commit, the function
  and the line there as the enrollment finds them.

**The driver and the check are shared.** The contract `campaign-perf/nvme/` of the units
`nvme-hit-path` and `nvme-fill-path` runs them on its own inputs. A unit's run file names
its directory of inputs as `inputs`, a path of plain names from the root of the checkout,
and the correctness command names it as `--inputs`; both read the device kind from the
workload there. For the kind `ebs` the check starts the measure's word `measure`. The
driver prints both metrics of a run, `busy_ns_per_hit` and `busy_ns_per_fill`, on each
kind, and this unit's row reads the first. A change of the shared driver or check makes
this unit's records stale, since they bind those files.

**A session that a provider's stop ended.** The agent command that a run is started with
has to answer such a stop, by the owner's order of 1 January 2027 and his amendment of
2 January 2027, which the entry of 2027-01-02 under "What is committed" in
`docs/DECISIONS.md` quotes:

- A content filter or a cyber policy stopped the task, by a typed field of the client. The
  command has to send the same task, with no byte changed, to the next provider of the
  owner's list, and never again to a provider that stopped it.
- A provider rejected the request and named no reason. The command has to send the task
  once, unchanged, to a different provider. Where that one ends without a reason too, it
  has to exit non-zero.
- A provider stopped the task for any other named harm. That closes the task: the
  command has to send it nowhere again and exit non-zero, also where a result file stands.
- Every provider stopped the task. The command has to exit non-zero and leave a record of
  what stopped it.

`retries = 0` under `[budgets]` stays. A retry of the judge starts the same command on the
same task again, and the judge cannot tell a provider's stop from another failure, so a
retry could send a task back to a provider that stopped it, or send a closed one. The
move to the next provider therefore belongs to the command. Behind a non-zero exit the
task's row stays stalled. Nobody grants a closed task again. Where every provider stopped
a task, or two rejected it and named no reason, its result is reached in another way. A
case of the check holds `retries` at 0 in this contract's file and in that of
`campaign-perf/nvme/`.

**The surveys ran another executable.** The three surveys under `campaign-perf/survey/`
and the record of the oracle mutant ran the release test executable that `check build`
built at their commits. `check build` now publishes the binary `kestrike-measure`, which
is built outside tests, and no survey of it stands. Every figure below that a survey gave
is of that test executable: the mean run, its noise, the slope and the block count, the
bound on throughput, the threshold and the coefficient of the check on a block's hits,
the sizes of the provisional numbers in nanoseconds and in standard deviations, and the
share. The ruled numbers stand. The enrollment's calibration has to read the mean run and
the noise on the binary, and the confirmation's noise of one run waits for the head
lead's ruling on which reading it takes.

One run is one measure run of the cell's committed measure command on the bound ebs
volume of c-ebs-6: the workload `campaign-perf/bench/workload.json` with the seed the
driver takes for the run, under the shape record `campaign-perf/bench/shape.json`, class
`characterization`, in a fresh state directory under a fresh run name. The driver takes
the seed as `seeds[CAMPAIGN_SEED mod n]`, with `n` the count of that workload's seeds,
and names the seed taken on the first line of its standard output. The workload is the
short workload the head lead ruled:
`verification/measurement/targets/workload-ebs.json` with its object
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

A harness task changes none of `campaign-perf/bench/check/`, the four sources that the
check includes from the driver (`campaign-perf/bench/src/inputs.rs`,
`campaign-perf/bench/src/json.rs`, `campaign-perf/bench/src/record.rs` and
`campaign-perf/bench/src/sha256.rs`),
`campaign-perf/bench/workload.json` and `campaign-perf/bench/shape.json`. They are the
contract's correctness check and the unit's two inputs, and they stand under
`campaign-perf/bench/` because the campaign's judge keeps that directory alone of the
contract in its session, smoke and doctor copies. The driver's own files are
`campaign-perf/bench/Cargo.toml`, `campaign-perf/bench/Cargo.lock`, its other sources
under `campaign-perf/bench/src/` and its run files.

The metric is `busy_ns_per_hit`, and lower is better: the time the owner's thread spends
in the busy turns of the saturation phase's timed loop, in nanoseconds, divided by the
verified hits of that phase. The driver prints it as `METRIC busy_ns_per_hit=<number>`,
and it prints `busy_ns`, `cpu_ns` and the hits of the saturation with it.

- The measure counts the turns and prints the count. Beside exit 0 it prints one line
  of its standard output, `BUSY` followed by a JSON object, behind its `MEASURE` lines
  and ahead of `RECORD`, and behind it one line `FILL-BUSY` with the load's count. The
  `BUSY` object holds `phase`, which reads `saturation`, and `busy_ns`, `busy_turns`,
  `idle_turns`, `hits`, `span_us`, `cpu_ns` and `owner_cpu_ns` of that phase. The driver
  reads `busy_ns` and `hits` from that line and divides. This unit's row reads nothing of
  `FILL-BUSY`. The driver ends at 128 where a run does not print exactly one valid line of
  each word, or where one of them disagrees with the samples file.
- A turn of the timed loop (`timed.rs` under
  `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/`) runs from the loop's
  clock reading ahead of one poll of the volume to its reading ahead of the next poll,
  or to the loop's last reading. A turn of the saturation is busy where its poll hands the
  loop a read event, which is a verified chunk or a read's end, and idle otherwise.
  `busy_ns` is the summed length of the busy turns. The load has a wider rule, which
  `campaign-perf/nvme/policy.md` states under "nvme-fill-path".
- The check hands the measure `KESTRIKE_CELL_CLOCK` as `scripted`, the clock that the
  surveys ran under, so the number leaves out what a shipped owner spends on its clock
  provider and on its storage's tick.
- The driver prints no figure and names the generator where the run's `cell-record` gives a
  `generator.share_ppm` of 250,000 or more, or none: the harness's own compare then takes
  too much of the saturation. It prints none either for a generator whose `pattern_us` is
  0, whose `pattern_bytes` are another count than 67,108,864, whose `hit_bytes` are another
  count than the bytes of the saturation's hits in the samples file, or whose
  `compared_bytes` are fewer than the compare of the run reads at the least: the bytes of
  the saturation's hits under `whole`, which this unit runs, and 128 for each hit under
  `edges`. No run of this unit on its cell has stated that share for the present compare.
  The enrollment reads it, and a share at the bound is a finding for the head lead and no
  reason to lift the bound.
- The check and the driver each hold the record's `executable_sha256` to the SHA-256 of
  the program that stands published at `target/campaign-perf/measure`, and end at 128 for
  another. The compare shows that the record states the digest of the published program,
  so it ends a record that a program of another build wrote with its own digest. The
  writer of a record states that digest itself, so the compare does not show which program
  wrote the record. It shows nothing of the tree that the program was built from: a driver
  that is started with no new build behind a change of the surface prints a figure of the
  earlier build.
- A busy turn holds the poll that found the work. That poll is the volume's tick, which
  applies the device's terminals, verifies the arrived bytes by their checksums and
  submits the next commands, so the turn holds the execution of the surface on the
  owner's thread. It also holds the harness's settle behind the poll, with the byte
  comparison of each chunk, and the starts of the gets that follow.
- The count reads no clock of its own. The loop reads `CLOCK_MONOTONIC` ahead of each
  poll and behind it on every turn, for its cuts and its sample times. The count takes
  the reading ahead of each poll and the loop's last reading. They are whole
  microseconds, so `busy_ns` is a multiple of 1,000, and one stretch of busy turns is
  good to one microsecond. An idle turn adds one to `idle_turns` and nothing to
  `busy_ns`.
- The phase's first turn begins at the reading ahead of its first poll, behind the
  starts that fill the slots. Its last busy turn ends at the loop's last reading, which
  can stand ahead of that turn's settle, so at most one settle of a phase stays outside
  `busy_ns`.
- The hits are the saturation phase's get rows that read `hit`, the count the guardrail
  `verified_hits` holds. `hits` of the `BUSY` line is that count as the loop takes it.
  `span_us` is the phase's `end_us` less its `begin_us`, in `CLOCK_MONOTONIC`
  microseconds, as the run's samples file states them.
- `cpu_ns` is the measured process's processor time from the saturation loop's entry to
  its return, of every thread, in user and in system mode, and `owner_cpu_ns` is the
  owner thread's own. The measure reads `CLOCK_PROCESS_CPUTIME_ID` and
  `CLOCK_THREAD_CPUTIME_ID` at those two points. The row reads neither: the owner's
  thread polls with no sleep, so its processor time is the interval
  (`survey/noise-cpu.md`).
- The metric holds the work of the owner's thread alone. `cpu_ns` less `owner_cpu_ns`
  is the processor time of the process's other threads over the loop. Where those
  threads run the surface, `busy_ns` reads below the surface's cost.
- The surface runs in the measure process, the executable
  `target/campaign-perf/measure` that `check verify` and the driver start, on the
  thread that runs the timed loop.
- The measure's harness compares each hit's bytes with its key's pattern in the
  measured process (`Local::settle` of `cell/ops.rs` under
  `crates/kestrike/src/storage/device/spdk/hardware_tests/`), and that function holds
  87.9 percent of the first survey's saturation samples (`survey/profile.md`). The
  comparison is held constant: its code stands outside the surface, so the two builds
  of a session run the same comparison on the same workload and seed, and the metric
  moves with the surface. `busy_ns` holds the comparison's time, since the settle of a
  busy turn runs it.

Throughput is bounded at this workload and shape. The first survey's runs read 15,669
hits a second, 97.9 percent of the 16,000 operations a second the volume serves, so
`hit_throughput` can rise by at most 2.1 percent (`survey/noise.md`).

The second survey's twenty runs read the measured process's processor time over the
saturation interval at the interval itself, to one clock tick of 10 milliseconds. So
the processor time a hit costs was the interval divided by the hits there, one quantity
with the guardrails `verified_hits` and `hit_throughput` (`survey/noise-cpu.md`), and
the head lead re-aimed the row at the busy time.

The third survey's twenty runs read `busy_ns_per_hit` at 59,523.6 nanoseconds at the
mean run, with a standard deviation of 0.000892 on the log scale
(`survey/noise-busy.md`). The count of busy turns does not move the hit rate beyond
the noise of that survey's two sets of runs: 15,302.0 hits a second with the count and
15,307.4 with none. The owner's thread spends the whole interval on the processor, and
the process's other threads spend 31 microseconds beside it in 60 seconds.

**The limit of what the metric reads.** `busy_ns_per_hit` stays the row's metric by the
head lead's ruling, with this limit, which the freeze report states with the row. In
the third survey's twenty runs of one build:

- The correlation of ln `busy_ns_per_hit` with ln `hits` is -0.805, with a 95 percent
  interval of -0.920 to -0.563. It means that the metric moves with the hit count
  between runs of one build: a run that holds more hits reads a lower busy time a hit,
  and 64.8 percent of the variance of ln `busy_ns_per_hit` goes with ln `hits`. For
  `cpu_ns_per_hit` the correlation was -0.998, a near identity.
- The slope of ln `busy_ns` on ln `hits` is 0.583, with the interval 0.430 to 0.735. It
  means that the busy time rises 0.583 percent for each percent more hits. A slope of 1
  is a metric that stands apart from the hit count, and a slope of 0 is a time that is
  the same whatever the hits. So `busy_ns_per_hit` falls 0.417 percent for each percent
  more hits: a difference of one standard deviation of ln `hits`, 0.001720, moves it by
  0.000718 on the log scale, 0.14 of `min_effect`.
- Both figures are of runs of one build. They do not say how the metric moves where a
  change of the surface moves the hits.

The metric takes no automatic adjustment for the hits, since a real saving may raise
them.

**The check on a block's hits.** The hits of a block differ between its arms by the
difference of the two arms' mean ln `hits` in that block, which is the block's contrast
of the guardrail `verified_hits`. Where that difference is more than one standard
deviation of ln `hits` on either side, 0.001720 by the third survey, the report on the
session gives the block's covariate-adjusted contrast beside its plain one: the
calibration's report for a null session, and the audit of a kept change for a session
that credits it. The adjusted contrast is the plain contrast of `busy_ns_per_hit` less
0.417 times the contrast of `verified_hits`, each positive toward better as the judge
records it. That is the contrast of one quantity, ln `busy_ns` less 0.583 times
ln `hits`. The keep rule reads the plain contrast alone. The adjusted contrast is a
check for the reader and decides no session.

**The provisional numbers.** `min_effect`, `design_effect` and `max_block_regression`
below are the head lead's ruling of the effect sizes, which the ruling on the busy time
keeps, and each is **provisional**. The third survey's figures are their source until
the enrollment's calibration reads two things at its own commit on c-ebs-6:

- The paired-block noise: `s`, 1.4826 times the median absolute deviation of the block
  contrasts of the calibration's null sessions, where a block holds two runs of each
  build in turn.
- The sensitivity to `min_effect`: the block count that `s` gives at a `min_effect` of
  0.003, of 0.005 and of 0.01, the block count and the power the calibration records
  for the row, and the effect two sessions keep with probability 0.8. Where 12 blocks
  resolve 0.003 there, a later enrollment may take it.

The freeze report states both readings beside the three numbers. The survey's figures
are of twenty runs of one build inside 55 minutes, with no block and no second build.

- Smallest effect worth keeping (`min_effect`): 0.005 (**provisional**). It is 297.6
  nanoseconds a hit at the third survey's mean run. That survey's standard deviation of
  0.000892 gives a null session the least count of 12 blocks, with `70 · (s / m)²` at
  2.21, and the count stays 12 while the calibration's `s` stands at or under 0.002075
  (`survey/noise-busy.md`).
- Design effect the judge must detect (`design_effect`): 0.0075 (**provisional**). It
  is 1.5 times `min_effect`, 446.4 nanoseconds a hit at that mean run. It stands at or
  below f/(1+f) for the slow factor f, and at or below twice `min_effect`.
- Slow control: under `CAMPAIGN_SLOW=f`, the driver spends `f` times the run's
  `busy_ns` of processor time on one thread of its own process, after the measure
  returns. It measures that spend by `CLOCK_PROCESS_CPUTIME_ID` and adds it to
  `busy_ns` before it divides. It stretches the time behind `busy_ns_per_fill` the same
  way with a spend of its own, so it does not show which of the two numbers the row
  reads: the audit compares the metric's name in the row with the unit's. An ordinary run
  prints the measured figures unchanged.
- Guardrail `hit_throughput`, higher is better: the body bytes a second of the
  saturation phase's get rows that read `hit`, as the measure's judge computes its line
  `ebs.hit-throughput` (the sum of those rows' bytes over the phase's span from its
  `begin_us` to its `end_us`, in `CLOCK_MONOTONIC` microseconds). The driver reads it
  from the run's `MEASURE` line and prints it as `METRIC hit_throughput=<number>`. It
  may fall by at most 1 percent.
- Guardrail `fill_throughput`, higher is better: the body bytes a second of the load
  phase's acknowledged fills over that phase's span, as the judge computes
  `ebs.fill-throughput`. It may fall by at most 1 percent. It is read in interleaved
  runs: each block of a session holds both builds' runs in turn, and the guardrail's
  contrast is read inside a block. Two sets of runs taken one behind the other do not
  read it: the third survey's two sets, started 80 minutes apart, differ by 0.051
  percent in it, 4.9 standard errors, and do not say whether that difference is the
  count's or the hour's (`survey/noise-busy.md`).
- Guardrail `verified_hits`, higher is better: the count of the saturation phase's get
  rows that read `hit`. It may fall by at most 1 percent.
- Guardrail `hit_p99_us`, lower is better: the 99th percentile of `end_us - start_us`
  over the saturation phase's get rows that read `hit` (closed loop: a row's intended
  time equals its start). It may grow by at most 1 percent.
- Worst block (`max_block_regression`): 0.05 (**provisional**). No block of a session
  may be more than 5 percent worse than its baseline. That is 0.0513 on the contrast
  scale, 57.5 times the third survey's standard deviation (`survey/noise-busy.md`).
- Correctness command: `target/campaign-perf/check verify`, the check that `check build`
  publishes beside the measure, run as it stands so that every status the judge reads is
  the check's own. It makes one measure run that fails by an assertion (status
  101) where the measure exits 1 and no record of this launch states exit 0, where it
  exits with a status above 2 beside a record of this launch that states exit 1, where a get
  row of any phase reads
  `mismatched`, where a get row of the saturation phase reads `error`, `refused` or
  `miss`, or where that
  phase holds no hit; it exits 128, an unknown outcome that the
  campaign's judge reads as no assertion, where it starts no measure; where, behind a
  measure's exit 0, the run's
  `cell-record` is of another form, exit, run, kind, seed, workload, shape, compare, clock or
  measure executable, or its samples file states another run, kind, seed or workload
  on its first line, cannot be read whole in the writer's five phases or holds other
  bytes than the record states; or where it cannot write
  one of its two lines to standard output, as where the reader of that output has gone:
  it writes each line through a locked standard output and ends at 128 on the first line
  before any measure starts, or on the last behind a verified run. It exits 128 as well
  for four ends of the measure that state no result: a signal; exit 2, the measure's
  refusal ahead of a run; a status above 2, which the measure names for no end, as the
  101 of the Rust runtime for a panic outside the abort guard and the 127 of a loader,
  but for one beside a record of this launch that states exit 1, by which the measure
  refused the run;
  and exit 1 over a record
  of this launch that states exit 0. A measure whose line the standard output refused, as
  where its reader had gone, ends in that last pair; the pair shows neither that cause
  nor a passed run. Where a record of this launch states exit 0 beside an exit of 1 or
  above 2, and the samples that its digest holds fail one of the assertions on their
  rows, the run fails by it. A run that a signal ended, a panic of the measured code among
  them, reads 128: it shows nothing for or against the candidate, and a candidate whose
  every run ends so is never kept. Status 101 comes from the assertions above alone. An
  exit 1 fails by the first of them whatever its record shows, but for a record of this
  launch that states exit 0: a record that is absent, unreadable or of another launch,
  or one that shows a failure ahead of the run, does not take the measure's word back,
  and this errs against the candidate. The saturation asks only for
  keys that the load filled, so a get there that ends `refused` or `miss` is one whose
  time `hit_p99_us` leaves out. The steady and restart phases give this unit no figure,
  and their tape asks for keys outside the population at the workload's miss share, so a
  get row there is held to `mismatched` alone. The driver ends at 128 and prints no
  figure where the saturation of the samples file holds a get row that is no hit, so a
  published check of an earlier build lets no such run reach a figure. The measure compares
  each hit chunk with its key's pattern and writes a mismatch as `mismatched` and a
  device error as `error`, so a candidate can be refused for a device fault and is never
  kept on a wrong byte of a get.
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
  place, of a measure that wrote a mismatch as `error`: `check build --survey` exits 0,
  and `check verify` exits 101, with 231,127 of the
  saturation's 916,796 get rows reading `error`. The trigger is one the short workload
  reaches: the cell's records use windows of 8,192 bytes, so a get of the largest class
  (a payload of 241,059 bytes) hands its chunk from byte 232 of a 262,144-byte buffer,
  and that chunk ends beyond byte 65,536, while a chunk of the three smaller classes
  ends under byte 16,000. A trigger on a chunk that starts 64 KiB or more into its
  buffer fires on no chunk of this workload.
- `check build` runs no code of the measure. It does not refuse the checksum-loop mutant
  of `crates/kestrike/src/storage/volume/tick.rs`, under which the loop skips a byte of
  the buffer it reads: the mutant can pass `measure-symbols`, and no record holds what
  `check verify` says of it. It does not refuse a `debug-assertions` line under
  `[profile.release]` of the root manifest either; it refuses one of a Cargo
  configuration file and of the environment.
- Surface (**working**): `storage/volume/read.rs`, `storage/volume/tick.rs` and
  `storage/record/crc32c.rs` under `crates/kestrike/src/`, from reading the hit path.
  The saturation-phase profile on c-ebs-6 names the files its samples pass through
  under `crates/kestrike/src/storage/`; `storage/device/spdk/hardware_tests/` stays
  outside.
- Share of attributed cost (`share.value`): 0.043, the share of the measured processor
  time's samples on c-ebs-6 that pass through the surface's files, with the comparison's
  time counted: 779 of the 18,002 samples of the first survey's saturation profile,
  whose command and sums `survey/profile.md` holds. That profile is of the first
  survey's build, which holds no count, and a sample there names no turn, so no figure
  of the surface's time inside a busy turn stands. The enrollment reads `share.value`
  again as a ratio from a profile of its own commit: the samples through the surface's
  files, those of idle turns with them, over the owner thread's samples, divided by the
  busy fraction of that run. That ratio is not the measured part of the busy time spent in
  the surface, since its numerator holds idle turns.
- Artifact: `target/campaign-perf/measure`, the measure executable `check build`
  publishes. The bench command is `target/campaign-perf/driver` followed by a run file
  under `campaign-perf/bench/`.

### Confirmation

Each gain the search keeps is confirmed at the sealed shape before its pull request
leaves draft: `verification/measurement/targets/workload-ebs.json` at depth 16 (its
600,000 objects and all five phases), five runs a side, interleaved, of the kept change
and its base, each read as a run of the unit is read. A gain counts where the median
difference of `busy_ns_per_hit` stands above both `min_effect` and twice the noise of
one run, scaled to five runs. The third survey's noise is of the test executable, so no
gain is confirmed until the head lead has ruled which reading of the binary that noise
is. Every floor row stands inside its sealed floor. A kept change counts as a gain of the work run once its confirmation
holds.

### What must stay

- Every hit a run counts is a hit the measure compared byte for byte with its key's
  pattern. No code under `crates/` changes outside the surface, and the oracle mutant
  stands in the campaign's session copies alone.
- A saving is time of the owner's thread that a hit no longer costs. The measurement is
  the busy turns of the owner's thread over the saturation phase. Work that a change
  moves outside it is no saving, though `busy_ns_per_hit` falls by it: work moved to
  another thread or process, into a turn whose poll hands the loop no read event, or
  outside the phase. The audit's lens on a kept change reads whether the change moves a
  verification out of a busy turn, and the audit refuses a change that does.
- The owner's thread polls the volume with no sleep between polls, the volume keeps
  its limit of 16,000 operations a second, and the count of busy turns is read in the
  cell's harness, outside the product's code. A change of one of the three reopens what
  the metric reads.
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
- `check build` reads the one measure build line of the cell's start recipe (its section
  "A later build of the kind"), refuses a line of other words than the `cargo build` it
  knows, and builds the binary `kestrike-measure` with that line's arguments. It compares
  the text of that line: it does not show that a shell runs it. It counts a second line
  as a measure build by its text too: a line that names `kestrike-measure` behind `cargo`
  counts whatever its features are, and so does one that names the feature `measure`
  behind `--features` or `-F`. A second build written as `-rFmeasure`, with
  `--all-features` or as `-Fmeasure;`, or behind an alias or a shell variable, is not
  counted. Ahead of that build it
  runs `cargo-config check` of the `kestrike-tools` it has built, and refuses a checkout
  whose Cargo configuration changes the compiler, its flags, the profile or the lock
  file. It holds the staged binary to `measure-symbols`, whose one line must state the
  SHA-256 of the staged bytes and `passed`, and compares the published file with them
  again. It builds both in `target/campaign-perf-native`, which an ordinary Cargo build
  of the checkout leaves alone. It builds the measure, `kestrike-tools` and the driver
  through the one link `CAMPAIGN_PERF_BUILD_LINK` names, under its lock, so each checkout
  builds under one manifest path. The bytes also depend on the toolchain and on the SPDK
  install that `SPDK_PKG_CONFIG_PATH` names. It holds `target/campaign-perf.lock` of
  its checkout from before it withdraws the published executables until it ends, so one
  build of a checkout runs at a time. It reads the tool's standard output and
  standard error through one pipe, under a bound of 65,536 bytes.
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
  its state directory or in its handoff `cell-release/`, or leaves it in its state
  directory as `cell-discard`, the name the cell's discard moves the record to ahead of
  its removal: `check verify` and the driver
  start no measure while a run directory holds such a record of the current boot, or of
  no boot, until the cell's pass that empties that directory or a reboot ends it. A
  reboot ends the hold of a mark or a record that states one well-formed boot ID, and of
  no other entry: a mark or a record that states none, a record that states two or runs
  past the cell's record bound, and an entry at one of those names that is no regular
  file hold through a reboot, until the run directory is archived and removed behind
  that reboot. The cell's pass refuses, and leaves in place, an entry at `cell-discard`
  that it cannot read as a record or that stands beside a `mappings` file: with no
  command of the cell running, the operator moves that entry to a free name outside the
  state directory, leaves `mappings` where it stands and runs the pass again. Each
  reads a mark or a record through one descriptor opened without blocking and refuses one
  whose device and inode differ from the entry it typed. The scan of a run directory and
  the cell's renames share no lock: the scan reads `mappings`, `cell-discard` and
  `mappings` again, which holds a record that one rename moves between the two names.
- A run directory that holds no stop mark and no bind record may be archived and removed
  between sessions; one that holds either stays until the host has rebooted or the cell's
  pass has emptied it. `check verify` starts no measure while the state root's file
  system holds fewer than 9 GiB that an unprivileged writer may take, the judge's 8 GiB
  bound on a samples file and the measure's 1 GiB bound on a record; a run at the short
  workload writes about 66 MB.
- `check build` publishes the measure executable, `kestrike-tools` and the check itself
  once the first two are built and `measure-symbols` has passed the measure, and none of
  the three otherwise, also with `--survey`. The check that it publishes is the program
  that runs the build. The contract's build command builds that program from the tree; a
  build started from `target/campaign-perf/check` publishes that file's bytes again, of
  whatever tree they were built from, where that check stages itself from
  `/proc/self/exe`. A published check of a build ahead of that staging withdraws the four
  names and then fails at its own executable, so it leaves none published. It then builds the driver; a refused driver
  step exits 1, names its cause and leaves those three published. `check build --survey`
  stops before the driver step and exits 0, for the survey's runs before the driver
  exists.
- A measured run on c-ebs-6 waits while a ceiling set, a series or exercise of the
  cell, or another session holds it; the host lock orders the contract's own.

## findings

A kept change is one the benchmark judge credits in two sessions and the three lenses
pass.
