# Value rules for the `io2` rows of a tenure whose own duties run the capture pass

This file fixes what the row `io2.hit-latency-p99-duties-capture` measures, what its run holds and does not hold, and how its value is judged. The kind's own rule file, `value-rules-io2.md`, stays as it is sealed: it names four parts that its capture arm does not measure, and asks for the fuller composition when a change touches one of them. This file is that composition's. It is no input of `workload-io2.json`, it changes no sealed row, and the row enters `targets-io2.json` by an append of its own.

The run is the ignored case `measure` of the module `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_duties/`, on the kind's cell and under the kind's sealed workload. The case's usage text states its variables.

## What the composition holds

One tenure of a cache owner, built from the product's parts over the bound volume:

- **The duties' own pass.** The duties run the capture pass, one transition a turn. The cut is encoded on the recovery helpers and each checkpoint is named by a Publish. The case starts, steps and publishes no pass.
- **The store lane.** The Publish runs on the lane's own thread, beside the suffix steps and the record views.
- **The datagram path.** The tape's requests go through the product's wire client and the owner's endpoint, with up to 8 in flight.

The run zeroes the volume's metadata, opens cold, loads the workload's population in a closed loop through that path, and then plays the hit span. The span plays the tape's steady rows whose key lies below the population, each at its intended time. It plays no miss and sends no fill.

**The load runs under no capture pass.** The tenure gives its duties the capture policy in the serving turn behind the load's last fill, on both trees. The start commit's storage writes a checkpoint slot once in a tenure, and passes under a load of the whole population would spend more slots than the volume holds. So the log opens behind the load and not in it, and no fill of the load meets the log's opening: the refusals of a log that is required and not open fall between the load and the span, where no fill is sent. Two whole passes stand between the load and the span, which opens behind two captures of its own tenure, the one behind the other. `RECORD` states of the load the serving turn that first read the policy, the passes that started ahead of the load's end, and the load's refused fills. The last two are expected at 0. A run in which a pass started inside the load is void.

## What the composition does not hold

- **The store is no production store.** It is the soak's file store, in the run's locked state directory. The lane's time in a Publish is therefore not a shipped owner's. The store enforces no deadline on a call either, which "The share of the span" returns to.
- **The wire is the test build's link inside one process, and no network between hosts.** The client runs on the owner's thread.
- **The figures are a test build's.** The executor is a release test build, named by the commit whose files ran and by three constants that `RECORD` states: the install tick, which a counted run has at 1,048,576, the publication run of 4, and the 2 group bits.

A fill under a pass of the duties is not in this row. It is a span and a row of its own.

**What the row does not hold:**

- The load runs under no capture pass and with the log closed, so the row says nothing of a hit or a fill during a load.
- A hit ends at the client's first read of the get's end. On the start tree that is the frame `Complete`, which the owner sends once the client's receipt of the whole object has reached it, one serving turn or more behind the last data frame, with that turn's duties; on the candidate's tree it is the last data frame. So a candidate's hit figure is lower than the baseline's by that exchange whatever its duties do, and the row does not say how much of a difference between the trees is the wire's.

## The row

`io2.hit-latency-p99-duties-capture` is the 99th percentile of a hit over the hit span, in milliseconds, and lower is better. The kind's sealed judge computes it by the kind's percentile rule.

- **What a sample holds.** A request is timed from its intended time on the tape to the client's first read behind the owner's send of its reply. A duties' turn that a request waits out ahead of its service stays inside its time, as it does for a caller on another machine. The duties' turn that follows the send is not inside it. The owner sends inside one poll, though, and the rest of that poll runs ahead of the client's read, so a sample holds it. `RECORD` states the order of a serving turn as `watched`: the owner's poll, the watch, the duties' turn, and the watch again. A record that lacks the member was played on another order and is offered for no row.
- **The client's own cost.** The case's client is turned on the owner's thread in each of the two calls of the watch, and once more in a call whose step started a request, on both trees; its cost stands inside each sample and is the same module's on both. Inside a call the front turns the client first and starts what is due behind that, so a reply that stands in the link waits for none of the case's own starts, and a fill leaves in the call that read its miss. A turn takes one batch from the link, so an end that a step's second turn reads stands behind that step's starts. That stays inside the sample, is bounded by one step's starts, and is the same on both trees. No text claims a speed for the order of the two calls.
- **A row of its own path.** Each time holds the owner's datagram path both ways, which the sealed rows' direct calls into the storage do not. The row is judged against its own ceiling, baseline and noise floor. No text sets it beside a sealed row as a difference.
- **Successes alone.** A hit counts. A refused or a failed request, or a get that ended with other bytes, voids the span's latency result, and `RECORD` keeps the counts. A get that misses cuts the span, since the span sends no fill.

## The share of the span

A run prints the row only where a pass of the duties stood in flight for 95 percent or more of the span. That is the share of the sealed file's capture arm, `SHARE_PERCENT` of the module `io2`. The hit row's condition is read from the witness alone, in every span.

- **The witness.** The storage is asked once in each serving turn, behind the duties' turn, whether the next capture's pass is in flight. Over a run of answers that show one capture, the time seen runs from the first to the answer ahead of the last one. A question that finds the capture mutex held is no answer and ends the run, so the time across it is not counted. A span whose time seen falls under 95 percent prints no row. The storage is asked in a span of hits alone, never in the load and never in a span of fills, where a question can cost the lane a step that a fill needs.
- **What the time seen can hold beside the passes.** The owner ends a pass by one try of the capture mutex in each of its turns. A try that is lost, in a turn whose question finds the mutex free, adds up to one turn behind the pass. No read that both trees hold shows it, and nothing in the code bounds how often one pass's end loses its try. So the reader of `RECORD` reads the 95 percent against the time seen less a bound of that rest, `adopted` times `longest_turn_us`. A span that reads under 95 percent so is void for the hit row, as missing evidence. The bound takes one lost try a pass. Where a tree's pool counts the lost tries of the mutex and that count is the larger, it stands in the place of `adopted`.
- **The bound beside it.** Three reads that both trees hold bound the share from below: the duties' counts of refused and abandoned captures, the checkpoint in the owner's report, and the record view behind that report. The span opens at the naming of a capture and reads on to the first naming behind its close. With `n` namings inside, at most `n + 2` gaps between two passes reach into the span, and each is allowed 100 ms: the larger of the policy's time ceiling and of 95 ms, the sum of a record view of 50 ms, four store calls of 5 ms and five turns of 5 ms. The bound is the span's length less `(n + 2)` times 100 ms, and less what any serving turn took past 5 ms. It withholds no line of the hit row, since it and the time seen are lower bounds of one time.
- **Its premise.** The bound takes each store call to end inside its deadline, which the soak's store does not enforce. Where the bound's own reading shows a gap of more than 100 ms between two of its views (`gaps_kept` reads false), or the longest stretch not seen in flight is above 100 ms, the premise of the bound did not hold on the span, and the share that the bound computes is then too high by an amount that the span does not show. Such a span states that the premise broke and prints the bound's share as null, never as a figure. It stands where the share seen in flight reads 95 percent or more, by the witness alone. A span that has no witness and whose premise broke prints no row and is void, under a word of its own.
- **A capture that was missed.** A span in which a capture was refused or abandoned, or in which the report skipped one, is held back under the word `passes`, also where its witness reads 95 percent or more. It is no word of the bound: a refused or abandoned capture is an observed failure of the duties in the span, and a capture that the report skipped is missing evidence, since the span cannot then show that none was refused or abandoned. `RECORD` states in `why` which of the three it was, with its count. Of such a span, and of one that was cut, it states what the reads show, the adoptions, the duties' counts and the witness's figures, and no share.
- **What the pace gives.** `CapturePolicy::due` of the start commit (`storage/recovery/capture_policy.rs`, line 137 there) counts the ceiling from the start of the last pass. A pass of the span has outlasted it, so the next one is due in the turn behind its end, and no pass of the span waits for the ceiling. In the head's tree the next pass waits for the report to name the last one, at a view every 50 ms.
- **A lost question.** `asked_held` beside `asked` shows the questions that found the mutex held, and `longest_unseen_us` shows a pass that was out of flight. The pool's count of lost tries holds the measure's own questions, and those are no lost captures of the product.

## The lines of a run and its `RECORD`

A run that prints the row prints four lines and its `RECORD`, and exits with 0. Every other run behind the bind prints none of the four, exits with 1, and publishes a `RECORD` that says why.

- **The lines `LOAD` and `PASS`** stand first: the length of the load through the serving owner, from its begin to the end of its last fill, and the length of the longest pass that the span saw, from the first to the last answer that shows one capture in flight. Both are in microseconds, and `RECORD` states them as `load_us` and `pass_us` also where no row is printed. No row stands by either. They are what a rehearsal reads first.
- **The row's line** is the judge's own line under the row's id, with the build's install tick behind its figures.
- **The line `SPAN`** states what the row was measured under: the bound and the time seen in percent, whether the gaps were kept, the captures named inside the span, the duties' counts of refused and abandoned captures, and the span's counts of refused and failed requests.
- **The words of a withheld row**, in `RECORD`: `cut`, a span that did not run to its end; `load`, a pass that started inside the load; `lends`, an owner's report that reads `lends` false at an end of the span; `requests`, a refused or a failed one, or an owner's report that counts more fills refused at the span's end than ahead of its opening, for their class or ahead of the owner's start; `passes`, a capture that was refused, abandoned or skipped, or reads that bound no share, as those of duties with no capture policy; `witness`, a time seen under 95 percent; and `judge`, a judge that gave no line of the row or did not run, since the run was not whole behind the span. Two more are of a span of fills, which prints no row by this file: `fills`, and `premise` where a turn broke the bound's premise.

The judge runs once, over the workload file and a sealed copy of the samples file, and is handed no targets file in a run of any class. It prints lines for other measures of the kind as well. Those are relayed under no id. `io2.first-recovered-hit` among them reads the workload's restart span from an empty phase and measures nothing. `RECORD` states the digest of the judge's whole output, the measure whose line was relayed, and the relayed line. A candidate's run reads the targets file for the row's own entry alone, and is refused ahead of the bind where the file holds none: a row's id that a run printed ahead of its append is refused for good.

The samples file is one file for the span, `cell-samples` in the state directory. The span stands in it as the phase `steady`. The phases `load`, `saturation`, `restart` and `refill` stand there for the judge's form alone and hold no sample.

## Working values

`RECORD` states each. The two of the capture policy say what a pass in flight is for this row.

| Value | Figure | Reason |
|---|---|---|
| Time ceiling of the capture policy | 100 ms of the turn clock | It spaces the starts of the passes, and it is the longest gap between two that the bound allows for |
| Side list | the pool's slots | A full pool can start a pass, and no removal during a pass ends it at the list's bound |
| Pace of a pass | 100 microseconds between two unit writes | The tenure's own. The first run on the cell shows the count of namings and the bound at this pace |
| Passes planned | the most that the plan admits on the volume beside the population | At the start commit a tenure ends at a start that finds no free checkpoint slot. `RECORD` states the passes used beside them |
| `rest_ns` | 50,000,000 where the tree's log has it, else null | It keeps the start commit's pacing |

**The owner's own values.** The tenure's owner is the one that its tree deploys. On the candidate's tree each value comes from the host's plan for a volume of this kind, at the workload's volume, keys and sizes and at the two rates that the run states, and none is a figure of this file or of the module. On the start commit, which has no owner that starts, the values are the wire fixture's and those of the cell's rig. `RECORD` states them under `owner` and `attach`, each as null where the tree has none:

- the rates that the plan was made from, the requests that the client keeps in flight, the owner's places for large and for small puts, and the client's share of each;
- both windows, the packets of the receive pool and those kept from data, the join of a write, the datagrams of one poll and the bytes that one turn copies;
- the storage's poll and the depth of the command table as the rig had them, the slots that the table leaves to writes, the plan's bound on the writes that stand open, and that the attach set none.

**Two limits of the comparison follow.** The two trees' owners differ in these values as well as in their code, and the row does not say how much of a difference is either's. And on the candidate's tree a deployed owner holds its open writes to the plan's bound, where the tenure's attach sets none. The hit span sends no fill, so no write of an object stands open in it.

**The two arenas.** The tenure's attach holds the plan's arena, which the case makes once and keeps mapped to the process's end. The stand of the kind's sealed measure, inside which the case runs, maps an arena of its own as well. It is idle through the span: the rig's driver registers the plan's arena alone, and the command table refuses a buffer of any other. `RECORD` names the stand and states the maker and the bytes of both. A deployed owner maps no second arena, which is a limit of the measuring process. The run reads the host's free pages of 2 MiB ahead of the bind and states them on its line `HUGEPAGES` beside the pages that both arenas map. Where the host holds fewer, the run is refused by both figures, and no arena is made smaller to fit. Both hold on both trees.

**The checkpoint slots.** At the start commit a tenure writes each checkpoint slot once, and the plan's count of slots bounds the passes that write a checkpoint unit, and so the checkpoints that it publishes; a pass that ends ahead of its first unit write takes none. In the head's tree an owner takes a slot again once the store can name it no more, on a shared volume too, so the count bounds nothing there. The two trees differ in this by the product's design. A candidate whose tree is from before the change of that rule keeps each slot once, and its page says which rule its tree has.

**The owner's report.** Beside each span `RECORD` states `reported`, the figures of the owner's own report, read ahead of the span's opening and again behind its last sample, so that no read stands inside a sample. A baseline's record states each of them as null. At a tree whose report holds them they are `refused_class`, `room_waits`, `room_waiters`, `record_waits`, `record_waiters`, `journal_waits`, `lends`, `failed_publish`, `failed_receive`, `reserve_refused_bootstrapping`, and of the volume's own report `write_lists`, `write_lists_copied` and `writes_submitted`. A fill that waited for room, for a record or for the log voids nothing, since the wait is the candidate's own. A fill refused for its class inside the span voids it as any other, and so does one more fill that came ahead of the owner's start.

The owner sets `lends` once, at its start: whether its receive pool holds the data packets that its put configuration asks for lending. A span at one of whose ends it reads false is void. A true says nothing of what the device then does with a fill's packets. That is read from the three counts of the volume: `write_lists` are the write commands that left from a fill's packets, `writes_submitted` are those of either road, and `write_lists_copied` are the runs of packets that were meant for such a write and that the owner copied after all.

A checkpoint of the workload's 600,000 objects takes 14,636 units: 41 entries a unit, and one unit ahead of them. By the pace alone a pass lasts 1.46 seconds, a span of 300 seconds holds up to 206 namings, and the bound comes to 93.1 percent. The row stands by the time seen in flight, and that reads higher: over the simulated rig, at that length of a pass, 99.99 percent at the start commit and 97.8 in the head's tree. On the volume each unit is also written and read back, which makes a pass longer and both shares higher. The first is arithmetic from the source and the second a simulation on a test build. No run on a device stands behind either.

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
