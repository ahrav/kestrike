# Value rules for the `io2` rows of a tenure whose own duties run the capture pass

This file fixes what the row `io2.hit-latency-p99-duties-capture` measures, what its run holds and does not hold, and how its value is judged. The kind's own rule file, `value-rules-io2.md`, stays as it is sealed: it names four parts that its capture arm does not measure, and asks for the fuller composition when a change touches one of them. This file is that composition's. It is no input of `workload-io2.json`, it changes no sealed row, and the row enters `targets-io2.json` by an append of its own.

The run is the ignored case `measure` of the module `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_duties/`, on the kind's cell and under the kind's sealed workload. The case's usage text states its variables.

## What the composition holds

One tenure of a cache owner, built from the product's parts over the bound volume:

- **The duties' own pass.** The duties run the capture pass, one transition a turn. The cut is encoded on the recovery helpers and each checkpoint is named by a Publish. The case starts, steps and publishes no pass.
- **The store lane.** The Publish runs on the lane's own thread, beside the suffix steps and the record views.
- **The datagram path.** The tape's requests go through the product's wire client and the owner's endpoint, with up to 8 in flight.

The run zeroes the volume's metadata, opens cold, loads the workload's population in a closed loop through that path, and then plays the hit span. The span plays the tape's steady rows whose key lies below the population, each at its intended time. It plays no miss and sends no fill.

## What the composition does not hold

- **The store is no production store.** It is the soak's file store, in the run's locked state directory. The lane's time in a Publish is therefore not a shipped owner's. The store enforces no deadline on a call either, which "The share of the span" returns to.
- **The wire is the test build's link inside one process, and no network between hosts.** The client runs on the owner's thread.
- **The figures are a test build's.** The executor is a release test build, named by the commit whose files ran and by three constants that `RECORD` states: the install tick, which a counted run has at 1,048,576, the publication run of 4, and the 2 group bits.

A fill under a pass of the duties is not in this row. It is a span and a row of its own.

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

A run that prints the row prints two lines and its `RECORD`, and exits with 0. Every other run behind the bind prints no line of a measure, exits with 1, and publishes a `RECORD` that says why.

- **The row's line** is the judge's own line under the row's id, with the build's install tick behind its figures.
- **The line `SPAN`** states what the row was measured under: the bound and the time seen in percent, whether the gaps were kept, the captures named inside the span, the duties' counts of refused and abandoned captures, and the span's counts of refused and failed requests.
- **The words of a withheld row**, in `RECORD`: `cut`, a span that did not run to its end; `requests`, a refused or a failed one; `passes`, reads that bound no share, as those of duties with no capture policy; `share`, a bound under 95 percent; `witness`, a time seen under 95 percent; and `judge`, a judge that gave no line of the row or did not run, since the run was not whole behind the span.

The judge runs once, over the workload file and a sealed copy of the samples file, and is handed no targets file in a run of any class. It prints lines for other measures of the kind as well. Those are relayed under no id. `io2.first-recovered-hit` among them reads the workload's restart span from an empty phase and measures nothing. `RECORD` states the digest of the judge's whole output, the measure whose line was relayed, and the relayed line. A candidate's run reads the targets file for the row's own entry alone, and is refused ahead of the bind where the file holds none: a row's id that a run printed ahead of its append is refused for good.

The samples file is one file for the span, `cell-samples` in the state directory. The span stands in it as the phase `steady`. The phases `load`, `saturation`, `restart` and `refill` stand there for the judge's form alone and hold no sample.

## Working values

`RECORD` states each. The two of the capture policy say what a pass in flight is for this row.

| Value | Figure | Reason |
|---|---|---|
| Time ceiling of the capture policy | 100 ms of the turn clock | It spaces the starts of the passes, and it is the longest gap between two that the bound allows for |
| Side list | the pool's slots | A full pool can start a pass, and no removal during a pass ends it at the list's bound |
| Pace of a pass | 100 microseconds between two unit writes | The tenure's own. The first run on the cell shows the count of namings and the bound at this pace |
| Passes planned | the most that the plan admits on the volume beside the population | A tenure writes each checkpoint slot once and ends at a start that finds none. `RECORD` states the passes used beside them |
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
