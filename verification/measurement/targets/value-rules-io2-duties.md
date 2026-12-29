# Value rules for the `io2` rows of a tenure whose own duties run the capture pass

This file fixes what the rows `io2.hit-latency-p99-duties-capture` and `io2.fill-latency-p99-duties-capture` measure, what their run holds and does not hold, and how their values are judged. The kind's own rule file, `value-rules-io2.md`, stays as it is sealed: it names four parts that its capture arm does not measure, and asks for the fuller composition when a change touches one of them. This file is that composition's. It is no input of `workload-io2.json`, it changes no sealed row, and the row enters `targets-io2.json` by an append of its own.

The run is the ignored case `measure` of the module `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_duties/`, on the kind's cell and under the kind's sealed workload. The case's usage text states its variables.

## What the composition holds

One tenure of a cache owner, built from the product's parts over the bound volume:

- **The duties' own pass.** The duties run the capture pass, one transition a turn. The cut is encoded on the recovery helpers and each checkpoint is named by a Publish. The case starts, steps and publishes no pass.
- **The store lane.** The Publish runs on the lane's own thread, beside the suffix steps and the record views.
- **The datagram path.** The tape's requests go through the product's wire client and the owner's endpoint, with up to 8 in flight.

The run zeroes the volume's metadata, opens cold, loads the workload's population in a closed loop through that path, and then plays the hit span. The span plays the tape's steady rows whose key lies below the population, each at its intended time. It plays no miss and sends no fill. Behind it plays the fill span, which "The fill row" states.

## What the composition does not hold

- **The store is no production store.** It is the soak's file store, in the run's locked state directory. The lane's time in a Publish is therefore not a shipped owner's. The store enforces no deadline on a call either, which "The share of the span" returns to.
- **The wire is the test build's link inside one process, and no network between hosts.** The client runs on the owner's thread.
- **The figures are a test build's.** The executor is a release test build, named by the commit whose files ran and by three constants that `RECORD` states: the install tick, which a counted run has at 1,048,576, the publication run of 4, and the 2 group bits.

A fill under a pass of the duties is not in this row. It is a span and a row of its own, which "The fill row" states.

## The row

`io2.hit-latency-p99-duties-capture` is the 99th percentile of a hit over the hit span, in milliseconds, and lower is better. The kind's sealed judge computes it by the kind's percentile rule.

- **What a sample holds.** A request is timed from its intended time on the tape to the client's first read behind the owner's send of its reply. A duties' turn that a request waits out ahead of its service stays inside its time, as it does for a caller on another machine. The duties' turn that follows the send is not inside it. The owner sends inside one poll, though, and the rest of that poll runs ahead of the client's read, so a sample holds it. `RECORD` states the order of a serving turn as `watched`: the owner's poll, the watch, the duties' turn, and the watch again. A record that lacks the member was played on another order and is offered for no row.
- **A row of its own path.** Each time holds the owner's datagram path both ways, which the sealed rows' direct calls into the storage do not. The row is judged against its own ceiling, baseline and noise floor. No text sets it beside a sealed row as a difference.
- **Successes alone.** A hit counts. A refused or a failed request, or a get that ended with other bytes, voids the span's latency result, and `RECORD` keeps the counts. A get that misses cuts the span, since the span sends no fill.

## The share of the span

A run prints the row only where a pass of the duties stood in flight for 95 percent or more of the span. That is the share of the sealed file's capture arm, `SHARE_PERCENT` of the module `io2`. The share is bounded from below by three reads that both trees hold: the duties' counts of refused and abandoned captures, the checkpoint in the owner's report, and the record view behind that report.

- **The bound.** The span opens at the naming of a capture and reads on to the first naming behind its close. With `n` namings inside, at most `n + 2` gaps between two passes reach into the span, and each is at most 100 ms: the larger of the policy's time ceiling, which starts a pass at the start commit, and of 95 ms in the head's tree, the sum of a record view of 50 ms, four store calls of 5 ms and five turns of 5 ms. The bound is the span's length less `(n + 2)` times 100 ms, and less what any serving turn took past 5 ms.
- **Its premise.** The bound takes each store call to end inside its deadline, which the soak's store does not enforce. A call that stalls inside a gap leaves the bound too high.
- **The witness.** So the storage is asked once in each serving turn, behind the duties' turn, whether the next capture's pass is in flight. The time seen runs from the first answer that shows a pass to the question ahead of the last one. A span whose time seen falls under 95 percent prints no row. The witness only ever keeps a row back. It is asked in a span of hits alone, never in the load and never in a span of fills, where a question can cost the lane a step that a fill needs. Every run of the row reads it alike.
- **A gap that was not kept.** Where the longest stretch with no pass seen is over 100 ms and both shares stand at 95 percent or more, the span stands and its line says that the premise did not hold (`gaps_kept` false).
- **A lost question.** A question that finds the capture mutex held is no answer. `asked_held` beside `asked` shows such contention, and `longest_unseen_us` shows a pass that was out of flight. The pool's count of lost tries holds the measure's own questions, and those are no lost captures of the product.

## The lines of a run and its `RECORD`

The hit row prints two lines and the fill row three. A run that prints a row, either one, exits with 0 and prints its `RECORD` behind the lines. Every other run behind the bind prints no line of a measure, exits with 1, and publishes a `RECORD` that says why. `RECORD` holds an entry for each span, which says whether its row was printed and why not.

- **The row's line** is the judge's own line under the row's id, with the build's install tick behind its figures.
- **The line `SPAN`** states what the row was measured under: the bound and the time seen in percent, whether the gaps were kept, the captures named inside the span, the duties' counts of refused and abandoned captures, and the span's counts of refused and failed requests.
- **The words of a withheld row**, in `RECORD`: `cut`, a span that did not run to its end; `requests`, a refused or a failed one; `passes`, reads that bound no share, as those of duties with no capture policy; `share`, a bound under 95 percent; `witness`, a time seen under 95 percent; and `judge`, a judge that gave no line of the row or did not run, since the run was not whole behind the span.

The judge runs once for each span, over the workload file and a sealed copy of that span's samples file, and is handed no targets file in a run of any class. It prints lines for other measures of the kind as well. Those are relayed under no id. `io2.first-recovered-hit` among them reads the workload's restart span from an empty phase and measures nothing. `RECORD` states the digest of the judge's whole output, the measure whose line was relayed, and the relayed line. A candidate's run reads the targets file for the entries of this file's two rows alone, and is refused ahead of the bind where the file lacks one: a row's id that a run printed ahead of its append is refused for good.

Each span has a samples file of its own in the state directory, `cell-samples` for the hit span and `cell-samples-capture` for the fill span. The span stands in it as the phase `steady`. The phases `load`, `saturation`, `restart` and `refill` stand there for the judge's form alone and hold no sample.

## The fill row

`io2.fill-latency-p99-duties-capture` is the 99th percentile of an acknowledged fill over the fill span, in milliseconds, and lower is better. The kind's sealed judge computes it by the kind's percentile rule, from the fill span's own samples file.

- **The span.** The fill span runs in the hit span's tenure and opens behind it. It plays every steady row of the tape at its intended time: gets of the population, and gets of keys outside it, each of which misses and is answered by a fill. Its hits count for no row.
- **What a sample holds.** A fill is timed from the intended time of the get that missed to the client's first read behind the owner's send of its `PutResult`. So it holds that get, the fill's wait for one of the 8 flights, the payload write, the publication with the append of its record to the open log, and the owner's datagram path both ways. The owner sends the `PutResult` once the record stands in the log's memory. No block has to be durable for it.
- **The spans stand apart.** The hit span closes ahead of the first fill of this one. Each span has its own bound, its own counts, its own samples file and its own run of the judge. A void, a cut or a withheld line of the fill span withholds no hit line.
- **A row of the tape's rate.** The tape asks for 50 fills a second. Whether the owner serves another rate is not in this row.

### The conditions of the fill line

A run prints the line only where all six hold, each read of the fill span alone:

1. A pass of the duties stood in flight for 95 percent or more of the span, bounded from below as "The gaps of the fill span" states.
2. Two or more Publishes of this tenure's lane were adopted inside the span.
3. The span opened behind the second of two captures of this tenure that the owner's report named in a line, and behind a sample that read the log open. A pass starts only once the duties read their open as done, so the second capture shows that they did.
4. Every fill that the span counts was recorded in a log that stood open. The opening sample reads the tenure's own session, which the log takes at its open. From then on the owner acknowledges no fill that the log did not record.
5. The span holds the acknowledged fills that the judge asks of a 99th percentile, 368 or more. Under that the judge prints no line.
6. No request of the span was refused, and none failed.

### The gaps of the fill span

Fills move the log, so the hit span's ceiling of 100 ms on a gap is not proven here. The fill span measures each gap in its place. The watch reads the age of the last record view once in each serving turn, and it sees by it the turn that adopted each view. A gap counts from the view ahead of a naming to the view behind it, and to the next one where that view came back in the very turn behind the naming. By the order of the duties' turn the Publish was adopted behind the first of these views, and the next pass started ahead of the last. At the start commit a gap also goes on until the policy's time ceiling has passed. By the periods and the store's deadlines alone, such a gap comes to about 100 ms at the start commit and 110 ms in the head's tree. The file store enforces no deadline, so the count measures each gap and assumes neither figure: a store call that stalls inside a gap makes the gap longer and the share smaller, and a view that failed ends no gap. `RECORD` states the share that the count leaves (`in_flight_percent`), the time counted (`idle_us`), the gaps (`gaps`) and the longest one (`longest_gap_us`). The count rests on the order of the duties' turn as read at both trees; a candidate whose tree changes that order is read anew before its run.

### The suffix log under load

The case samples the log twice for each fill span, on the owner's thread between turns. One closure under one try of the capture mutex returns the log's session, its first block, its certified end, its reserved end, its head and its durable end, and changes nothing. The opening sample stands ahead of the span's first request and the closing one behind its last. A try that finds the mutex held is made again at a later turn, up to 1,024 later turns. No run changes that bound.

The gate passes only where both samples were read, both are of the log of this tenure, with one session that is not 0 and one first block, none of the four differences is below 0, and the closing certified end stands two blocks or more above the opening head.

- The line `LOG` states the four differences and both samples. The differences are of the certified end, the reserved end, the head and the durable end. They count blocks of the log (LSNs) and no steps.
- A certified difference above 0 shows one or more certifying steps of the log inside the span, each behind a committed store write. It gives no count of the steps that ran.
- The reserved difference is printed and withholds no line, since the log's opening extends that end itself.

### Voids of the fill row

A void run stays on record with its counts and its word, and it voids nothing of the hit row. `RECORD` states the word under `withheld` in the fill span's entry.

| Word | What voids the row |
|---|---|
| `cut` | The span did not run to its end, or its tenure ended inside it |
| `load` | A pass that started ahead of the load's end |
| `requests` | A refused or a failed request, a get or a fill. A percentile over the successes alone is no result |
| `log` | The gate. `why` gives its reason: `unread`, a sample that no turn read; `another`, samples that are not of the tenure's one log; `back`, an end that read lower at the close; `idle`, a measured certified end that did not move past the opening head |
| `passes`, `share` | Reads that bound no share, or a share under 95 percent |
| `loaded` | A get of a key below `population_objects` that missed inside the span. This is stricter than the sealed fill row's rule |
| `adopted` | Fewer than two Publishes adopted inside the span |
| `judge` | A judge that gave no line of the row, as under condition 5 |

The report voids the row behind a run as well, by three rules that no run applies to itself:

- The span's samples file was not saved, or does not match the digest that `RECORD` states. The counts that it alone holds cannot be read then.
- Two sources of a count differ.
- The report counts the misses on loaded keys again from the saved file, by key against the `population_objects` of the run's own workload. It states that count beside the row, apart from the refused and the failed.

A fill of the population's load that the owner refused is sent again until it is acknowledged. `RECORD` counts such fills under `load`, and they void nothing. The load runs with the log closed, so the count is expected at 0.

### What can refuse a fill here

| Refusal | Status at the client | In this composition |
|---|---|---|
| The log is required and not open | `ObjectPressure` | Between the tenure's first Publish and the log's opening alone. Both fall behind the load and ahead of the hit span, where no fill is sent |
| The log's reserved end | `ObjectPressure` | A step of the log extends it once the head stands within 32 blocks of it. At the tape's rate a step has to come more than half a second late |
| The certified end and `uncertified` | `ObjectPressure` | A step certifies what is durable. At the tape's rate no step for more than a second |
| The log's capacity and the tenure's bound | `ObjectPressure` | Ruled out by the plan, whose journal holds a block for each fill of the load and of the span |
| The log's queue of 8 blocks | `ObjectPressure` | Ruled out: the writer seals the open block only while no block is being written, so records gather in one open block |
| The age of the oldest block | `ObjectPressure` | Ruled out by a limit of 18 minutes |
| The entry cap of a checkpoint | `ObjectPressure` | Ruled out: the cap is the pool's slots |
| The capture mutex, lost at each of 4 tries | `Contended` | A step of the log holds it for a read or a change of the log. A fill's publication waits for none of it and is refused. Rare, and it voids the span |
| The pool's slots, its free units and its retired units | `StoragePressure` | Ruled out by the plan, which counts the span's new keys with the population |
| The owner's PUTs | `RequestPressure` | Ruled out: 8 PUTs for 8 flights |

In the head's tree the owner can hold a fill until the log or the pool has room, up to the client's deadline. Such a wait stays inside the fill's sample and voids nothing. A fill that gets no room in time ends refused or failed, and voids the span. `RECORD` states the waits of the tenure under `reported`, as `journal_waits`, `room_waits` and `record_waits`, and null for each that the tree's report lacks. At the start commit each row of the table is a refusal and no delay. So a fill's time can hold a wait for the log's room on the one tree and not on the other, which is a named limit of comparing the two.

How rare `Contended` is on the cell is not known. Over a simulated rig on a test build, which is no figure of this measure, none of 120,315 acknowledged fills had one beside it. Fourteen further spans of 60 seconds there, seven on each tree, made the same four tries once in every turn. At the share of turns that lost all four, a span of 15,000 fills expects 0.01 to 0.07 of them. A span that one voids is not played again inside its run.

The duties run no certify job of their own: the tenure builds them with a capture policy and with neither a roll nor a restart request (`Duties::rolling`, `Duties::requesting`), and the roll alone submits `Job::Certify`.

### Working values of the log

They read the same in the `RECORD` of every run of the fill row. A run whose `RECORD` reads another value is void for the fill row, and no value changes between two runs.

| Value | Figure |
|---|---|
| `flush_ns` | 1 |
| `queue_blocks` | 8 |
| `oldest_ns` | 1,099,511,627,776 |
| `uncertified` | 64 blocks |
| `step` | 64 blocks |
| `margin` | 32 blocks |
| Period of a suffix step | 50,000 microseconds, the record view's period, since the tenure sets no other. It is a period and no count of steps |
| Later turns of a sample | 1,024 |
| Fills planned | the population and the steady rows whose key lies outside it |

`step` and `uncertified` each stand far below the 15,000 blocks or so that the span writes, so no one reservation covers the tenure. All six come from the gated owner's bounds, which the fixture writes out, and the tenure hands them to its duties unchanged. The plan of a shipped owner has 256, 256 and 128 blocks for `uncertified`, `step` and `margin`.

### What the fill row does not hold

- The tenure opened cold, so no warm load found an entry superseded, and the charge for superseded units that a tenure's first recorded fill takes is 0 there. The fills of its own load add nothing to it, whether the log recorded them or not. A met fill row is no evidence on that charge.
- The row holds nothing that the owner does behind its acknowledgment of a fill. A step of the log runs on the lane's thread and holds the capture mutex for up to three closures, none with a store call. A fill that meets it is refused and does not wait, and a refused fill enters no percentile. The journal tenure's rows measure a fill's publication with a pass in flight on an owner with no duties and no lane. This row measures it on an owner whose duties and lane run. A change that touches the lane or the duties on a fill's path still supplies the fuller composition, as the kind's sealed file asks.
- The log's `uncertified`, `step` and `margin` are the fixture's, a quarter of the plan's. They refuse a fill sooner than an owner under the plan would.

### The limit of the fill row

The limit is the hit row's one term: the transfer time of the largest object by body plus metadata, 241,059 bytes, at the volume's stated 4,000 MiB a second, 57.47 microseconds. No figure in it is measured.

- Its assumption: the stated maximum throughput caps the rate at which the bytes of one command move.
- Its evidence is the saved copy of the vendor's statement that the kind's targets file names.
- The host's stated throughput to its volumes, 18,750 MB/s, stands above the volume's.
- A run whose largest class holds one in a hundred or fewer of the span's acknowledged fills, or whose samples cannot be read, is void for the row.
- A text that states the row as met or missed prints three shares together: the row's share of its limit, the ceiling's share of the limit, and the row's share of its ceiling. It says beside them that the limit is loose: no statement of the device puts a floor under the round trip of one command.

No ceiling is measured with this file, and no fraction of it is ruled here.

## Working values

`RECORD` states each. The two of the capture policy say what a pass in flight is for this row.

| Value | Figure | Reason |
|---|---|---|
| Time ceiling of the capture policy | 100 ms of the turn clock | It spaces the starts of the passes, and it is the longest gap between two that the bound allows for |
| Side list | the pool's slots | A full pool can start a pass, and no removal during a pass ends it at the list's bound |
| Pace of a pass | 100 microseconds between two unit writes | The tenure's own. The first run on the cell shows the count of namings and the bound at this pace |
| Passes planned | the most that the plan admits on the volume beside the population and the new keys of the fill span | A tenure writes each checkpoint slot once and ends at a start that finds none. `RECORD` states the passes used beside them |
| `small_puts`, `peer_small_puts` | 0 and 0 where the tree's owner has them, else null | They keep the start commit's admission. `refused_class` counts what they refuse, and a fill refused for its class voids its span as any other |
| `rest_ns` | 50,000,000 where the tree's log has it, else null | It keeps the start commit's pacing |

A checkpoint of the workload's 600,000 objects takes 14,636 units: 41 entries a unit, and one unit ahead of them. By the pace alone a pass lasts 1.46 seconds, a span of 300 seconds holds up to 206 namings, and the bound comes to 93.1 percent. On the volume each unit is also written and read back, which makes a pass longer and the bound higher. That is arithmetic from the source, and no run stands behind it.

**A pass starts by two routes.** At the start commit the policy's time ceiling starts a pass whether or not anything changed. In the head's tree a pass needs a change since the last named checkpoint, and a span of hits changes nothing, so the case owes the duties a publication behind each naming. The passes run back to back on both trees, and what starts them differs. That is a named limit of the row.

**The poll of the helpers.** The owner polls its helpers' pools as a shipped build does. A test build's poll waits for a running job, so the tenure turns that wait off on the owner's thread. A tenure whose pools wait times no span, and a run whose `RECORD` does not state the poll (`helpers_wait`) is void.

The client's values that decide the outcome of a request, with the one of the owner's beside them:

| Value | What it decides | Reason |
|---|---|---|
| Deadline of a request: 30 s from its flight's start | A request that is undecided then ends as failed | It is the endpoint's own longest wait |
| A get's resends: 30, the first behind 3 ms, doubling to 24 ms | A get that the owner answers with nothing for 693 ms ends as failed | The values that the product ships |
| A fill's resends: 20, 3 ms apart | A fill that the owner answers with nothing for about 60 ms ends as failed | The gated owner's client's values |
| The owner's tries of a fill's publication: 4 | A fill whose publication loses each of them is refused | The wire fixture's constant, which the host's plan holds as well |
| A fill's time to live: the wire's largest, about 49.7 days | Whether a loaded key can miss by expiry | No object expires while the tape plays |
| Receive boxes for each of the ten slots, and source buffers for each of the eight fills | Whether the client refuses a request itself | A request waits for a slot inside its time, and for no buffer |
| The session's opening: 50 resends, 20 ms apart | A session that does not open cuts the span | The gated owner's client's values |

## Limit and ceiling

**The limit** is one term, and it holds no measured figure: the transfer time of the largest object by body plus metadata, 241,059 bytes, at the volume's stated 4,000 MiB a second. That is 241,059 × 1,000,000 / (4,000 × 1,048,576) microseconds, 57.47 microseconds, the term of the sealed row `io2.hit-latency-p99`.

- Its assumption, in words: the stated maximum throughput caps the rate at which the bytes of one command move. The vendor states no span for that cap and no floor for the round trip of one command.
- Its evidence is the saved copy of the vendor's statement of the rate, which the kind's targets file names. The host's stated throughput to its volumes, 18,750 MB/s, stands above the volume's.
- The largest class stands for the 99th percentile while it holds more than one in a hundred of the counted requests. A run whose largest class holds one in a hundred or fewer, or whose samples cannot be read, is void for the row.
- A text that states the row as met or missed prints three shares together: the row's share of its limit, the ceiling's share of the limit, and the row's share of its ceiling. It says beside them that the limit is loose: no statement of the device puts a floor under the round trip of one command, so the limit lies far under what the raw device does, and the row's distance to the hardware is read from its share of the measured ceiling.

**The ceiling** is the raw read figure, `raw-read-p99`, that one complete run of class `characterization` prints under the row's own id on the cell's host. The kind's sealed file places a row's ceiling ahead of the kind's first seal, in its section on the ceiling of a row and again where it lists the runs that give R. This row departs from both, by a ruling that admits one further run of that class behind the seal, for the ids of this measure and for no other. No ceiling is measured with this file, and no fraction of it is ruled here.

The row takes its own baseline B, median M and noise floor F, each over its own counted runs and by the rules of the kind's sealed file.

## The baseline's executor

The baseline runs on the start commit `430275f9df4520fac3c0244232bde336efae994f` with this module laid over it. The sealed tool `baseline-executor` lays one module and refuses a start tree that holds a second, so the lay is made by hand: the three things of the recipe `start-commit-recipe-io2.md`, and beside them this module's directory, its `mod` line, its start form and the names of one test switch. The commands run in a worktree of the start commit with a target directory of its own. `HEAD_TREE` is a clean checkout of the measured head.

```sh
HW=crates/kestrike/src/storage/device/spdk/hardware_tests
VOLUME=crates/kestrike/src/storage/volume
# 1. The recipe's three things.
cp -R "$HEAD_TREE/$HW/io2" "$HW/io2"
sed -i 's/^mod gated;$/mod gated;\nmod io2;/' "$HW.rs"
cp "$HW/io2/cell_form.start.rs" "$HW/io2/cell_form.rs"
# 2. This module's directory.
cp -R "$HEAD_TREE/$HW/io2_duties" "$HW/io2_duties"
# 3. Its mod line.
sed -i 's/^mod io2;$/mod io2;\nmod io2_duties;/' "$HW.rs"
# 4. Its start form.
cp "$HW/io2_duties/host_form.start.rs" "$HW/io2_duties/host_form.rs"
# 5. Three lines of one test switch, under the test configuration.
sed -i 's/^    pub(super) static WAIT:/    pub(crate) static WAIT:/' "$VOLUME/helpers.rs"
sed -i 's/PARK as PARK_RECOVERY};$/PARK as PARK_RECOVERY, WAIT as WAIT_RECOVERY};/' "$VOLUME/mod.rs"
sed -i 's/PARK_RECOVERY};$/PARK_RECOVERY, WAIT_RECOVERY};/' crates/kestrike/src/storage/mod.rs
# 6. The recipe's one build, with the install tick's variable at `shipped`.
cargo test --locked --release -p kestrike --lib --no-run -v
# 7. A copy of the executable that the build names, under the two commits.
cp "$EXECUTABLE" "$INTO/measure-io2-duties-430275f9df45-$(git -C "$HEAD_TREE" rev-parse --short=12 HEAD)"
```

`EXECUTABLE` is the one path that the build prints behind the word `Executable`, and the copy's name holds the start commit and the commit whose module was laid. The executable holds this case and the kind's own.

Step 5 changes these three lines of the start commit's tree. They let the tenure poll its helpers' pools as a shipped build does.

| File, at its line | At the start commit | As the lay replaces it |
|---|---|---|
| `storage/volume/helpers.rs`, 148 | `pub(super) static WAIT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };` | `pub(crate) static WAIT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };` |
| `storage/volume/mod.rs`, 271 | `pub(crate) use helpers::{INLINE as INLINE_RECOVERY, PARK as PARK_RECOVERY};` | `pub(crate) use helpers::{INLINE as INLINE_RECOVERY, PARK as PARK_RECOVERY, WAIT as WAIT_RECOVERY};` |
| `storage/mod.rs`, 1328 | `pub(crate) use volume::{Bomb, Bound, Dropped, INLINE_RECOVERY, PARK_RECOVERY};` | `pub(crate) use volume::{Bomb, Bound, Dropped, INLINE_RECOVERY, PARK_RECOVERY, WAIT_RECOVERY};` |

The baseline's executor differs from the start commit's product code by nothing: the three lines are under the test configuration, and everything else that the lay adds is a test module.

## The state of the volume behind a run

- **The reservation stays.** The product takes the volume's reservation, of the type Exclusive Access, under the key `0x100000001`, and gives none up. Behind a run the volume is reserved to the pair that every run of the kind's cell issues as, until the cell clears that key, and the cell's next run is admitted under it. The kernel's own read of the node can be refused meanwhile. `RECORD` states that read as `kernel_read`.
- **The metadata stays.** The next run of any case zeroes it ahead of its open.
- **A bring-up that ends short of live** hands the volume back where the owner drains inside ten seconds: the tenure closes the owner, stops its driver, and the release runs. An owner that does not drain, and a volume that a refused registration or start of the owner left, stay with the rig. Such a run leaves the volume bound with the boot's mark, as a run whose driver's stop is unproven does, and the host is rebooted ahead of the next bind.
