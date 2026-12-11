# Value rules for the device-kind targets

This file fixes how each target value in this directory is computed from measured runs. Each kind's workload file names this file under `inputs` with its SHA-256, so a kind's first seal fixes these rules together with its workload. A value follows from these rules and from runs recorded after that seal. The rules that the kinds `nvme` and `hdd` alone use stand in `value-rules-raw.md` of this directory, which the workload files of those two kinds name under `inputs` beside this file.

## Scope

- Kinds: `ebs` (an EBS volume), `nvme` (a local NVMe SSD), `hdd` (a rotating disk on the host, or the closest seek-dominated disk; each cell's records name its disk).
- Start commit: `a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3`. Its build opens an `ebs` device and refuses an `nvme` or `hdd` device at bind and at attach.
- Boundary: every measure is taken at the volume, on one host. A hit ends at the last verified byte the volume hands its caller. A fill ends at its acknowledged publication. Each span starts at the request's intended time on the open-loop tape. The network path between a client host and an owner is outside every span.
- Composition: the owner and the executor run as cases of the `kestrike` crate's test build, started on the cell as a transient unit. The repository ships no production owner binary.
- The hit-latency ceilings of `verification/measurement/policy.json` (`h`: p90 1.0 ms, p99 3.0 ms, large object p99 5.0 ms) are end-to-end figures measured at a client host. A value under a ceiling at the volume's boundary is necessary for the end-to-end figure and does not show it.

## The workload's figures

A workload file holds figures alone, so this section states where each comes from and what it leaves out.

- Object sizes, metadata sizes and weights: the four records and the weights of the `request-weighted` workload in `scripts/hardware-profiles.json` (`qualification.workloads`), and its `large-object` record as the large object. That file marks the fleet's object geometry, object count and extent count as undeclared, so these sizes stand for a fleet whose geometry no record states.
- Keys: uniform over the population. The cache holds no object in RAM, so a hit's device cost does not depend on a key's popularity except through a device's own cache; uniform keys take that cache out of the comparison and make the raw device's random reads the like-for-like figure.
- `volume_gib` and `population_objects`: the span of the device a run uses, from its start, and a population that fills about 60 percent of it, so the steady phase's fills evict nothing. Every kind's workload file holds the `ebs` file's sizes, weights, `volume_gib`, `population_objects`, `concurrency`, `miss_share`, durations and seeds, so a row measured in seconds or in requests compares across kinds; the files differ in `kind`, `inputs`, `requests_per_second` and `raw_flush` alone.
- `requests_per_second`: on `ebs`, half of the hit rate that pilot runs at the start commit read in the saturation phase, rounded down to a hundred. Half of what the path can do keeps queueing out of a latency.
- A cell whose disk is a network volume with a burst bucket (the `st1` type): a run of any class starts only where the volume's burst balance, as the cloud reports it, reads 90 percent or more. The program that orders a run reads the balance and writes it into the run's log. The volume's speed on a full bucket is its burst rate, and on a drained bucket it is another disk.
- The seeds: each seed gives a tape of its own. The generator mixes each draw's counter and combines it with the mixed seed ahead of a second mix, so the seed is a key and the tapes of two seeds share no run of rows. A tape of an earlier form of the generator, in which two seeds could give one sequence at an offset, is no input of a sealed run.
- `miss_share`, `concurrency`, the durations and the seeds are stated in the file. `raw_flush` is true where a device of the kind reports a volatile write cache.

## Rows

Every kind holds the same ten rows. Each row takes 5 runs and the rule `median`.

| Id suffix | Unit | Direction | Phase of the run |
|---|---|---|---|
| `hit-latency-p50` | ms | below | steady |
| `hit-latency-p90` | ms | below | steady |
| `hit-latency-p99` | ms | below | steady |
| `hit-latency-large-p99` | ms | below | steady, the large object alone |
| `fill-latency-p99` | ms | below | steady |
| `hit-throughput` | bytes/s | above | saturation |
| `fill-throughput` | bytes/s | above | load |
| `first-recovered-hit` | s | below | restart |
| `origin-load` | requests | below | restart |
| `refill-time` | s | below | refill |

What each row measures, in one run of five phases on one seed:

- Load: the population is filled in a closed loop at the workload's concurrency. `fill-throughput` is the acknowledged fill bytes a second over the phase.
- Steady: an open-loop tape at the workload's rate, with hits on uniform keys of the population and the workload's share of requests for keys outside it, each answered by a fill. The hit-latency rows are quantiles over the hits, the large row over the hits of the large object alone, and `fill-latency-p99` over the fills.
- Saturation: hits in a closed loop at the workload's concurrency. `hit-throughput` is the verified hit bytes a second.
- Restart: a clean stop and a start on the same device, then the steady tape for the workload's `restart_span_s`, counted from the instant the start begins. `first-recovered-hit` is the seconds to the first verified hit of an object the load phase wrote; a hit on a key that the restart phase itself filled again is no recovered hit. Where the span holds no recovered hit, the row's value for that run is the span's length, a value censored at its deadline, which ranks above every completed time. `origin-load` is the count of the fills on a miss that ended inside the span, whatever the cache answered to each: every such fill is one fetch the origin served. A cache that opened with its saved state keeps no fill in the composition these runs use, so a key that such an open did not bring back costs the origin one fetch at each get of it. The judge prints 0 where the span holds at least one row and no fill, and prints no `origin-load` where the span holds no row at all; a run with no `origin-load` gives the row no value. The span replays the steady phase's tape from its first row, so every key it asks for was written by the load phase or filled by the steady phase, and a restart that loses nothing reads 0. At the start commit a start brings back an object only where its body and metadata fit one extent's payload (253,952 bytes); a workload that holds a larger object opens cold behind a clean stop, and its `first-recovered-hit` is then a censored value. The `ebs` workload's largest object with its metadata is 241,059 bytes.
- Refill: the metadata units are zeroed and the device opens cold; the population is filled again in a closed loop. `refill-time` is the seconds from the instant the start begins until the last of those fills is acknowledged.

## Inputs of a value

All inputs are read from runs under the kind's first seal, in the order the run record holds them. A void run repeats and the run behind it takes its place. Runs of the class `baseline` are ordered on the `ebs` cell, all under that seal, until every row holds five lines; a run is complete for a row where it prints a line for that row. A `baseline` run that ends with no verdict, or that prints no line for a row, is ordered again with its seed, and the run ordered again stands beside the first, which keeps the lines it printed; and after ten ordered `baseline` runs a row that holds fewer than five lines is a row with no baseline. A run of the cache at the start commit that is ordered ahead of the seal, to size the workload, carries no seal and the class `noise`, and enters no input.

- **M**, the noise median of a row on a cell: the median of the row's values over the cell's first ten complete `noise` runs. The median of an even count of values is the mean of its two middle values. A `noise` run is complete for a row where it prints a line for that row, and after twenty ordered `noise` runs a row that holds fewer than ten lines takes no floor and is a row with no baseline.
- **F**, the noise floor of a row on a cell:
  - On a cell whose kind the start commit opens (`ebs`): the ten `noise` runs are runs of the sealed workload at the start commit, five of one build and five of a second build of the same source made in another directory. F is the largest distance of a value from M. Where F exceeds 0.10 × M, `noise` runs of the same two builds are ordered, one of each build in turn, until the row holds twenty lines, and M and F are computed over those twenty. A run ordered again for a missing line is of the build of the run that missed it, and after forty ordered `noise` runs a row that holds fewer than twenty lines takes no floor and is a row with no baseline. For a row whose M is 0 the test reads F against the row's least F of the section "Rounding" in place of 0.10 × M, and the runs above are ordered where F exceeds that least value.
- **B**, the baseline of a row on the `ebs` cell: the median of the row's values over the first five complete `baseline` runs.

## The value of a row

P is the row's base figure. For a `below` row the value is P + 2F. For an `above` row the value is P − 2F. The judge reads a row `met` where the judged median stands on the target's side of the value by F or more, so a judged median equal to P plus or minus F reads `met`.

### `ebs`: the start commit's measured behavior

P = B for every row.

## Whose change a row on `ebs` measures at the final head

The base branch has other writers than this work, so a row at the final head measures every merge since the start commit. Beside the judged runs on `ebs`, in the same hours on the same cell:

- **Start runs.** Five runs of the sealed workload at the start commit, recorded under the class `noise`. Their median less B is the cell's drift since the seal. B stays as sealed, and the record's baseline of a row stays the median of the five runs B is read from, since no later run takes the class `baseline`, so a report that prints a row's value at the start commit prints B. A floor is the figure its sealed row states, computed once from the noise runs named above; the judge reads the row's figure and no run of class `noise`. M and F stay on the noise runs that the section on a value's inputs names, a row's first ten lines under the seal or its first twenty, so these five enter no floor.
- **Control runs.** Five runs at the control commit: the final head with each merge of this work's changes to the cache reverted, newest first. The merges that carry the measuring commands and the files of this directory stay, so the control runs the same sealed workload with the same programs. A control run is of class `candidate` at a commit that is not the head, so it counts toward no row.
- **What the report states for each row:** the median at the head less the median of the control runs, as this work's share; and the median of the control runs less the median of the start runs, as the other writers' share.
- **When a control commit exists.** It exists only where the reverts apply cleanly and the result builds and passes the measuring commands' own tests on a worker. The exercise commands call the binder, so a revert can apply and leave a tree that does not build.
- **Where no control commit exists,** for each row whose median at the head differs from the start runs' median by more than F, runs of three (their median) bisect the base branch's first-parent merges between the start commit and the head, and the report names each merge at which the row moved by more than F and whose merge it is.

None of this changes a target value or a row's state. A row is judged at the final head against its sealed value.

## A row with no baseline

Where the start commit's build cannot produce a row's value on the `ebs` cell (a phase that the build cannot run, or a `first-recovered-hit` whose baseline median is the span's length, or a row that holds fewer than five lines after ten ordered `baseline` runs, fewer than ten lines after twenty ordered `noise` runs, or fewer than twenty lines after forty), the row is left out of every kind's targets file, except `first-recovered-hit`, whose value is then 15.0 s on every kind with F = 0. The report names each row left out and the phase that could not run.

## Which runs are ordered

For a row's judgment at a head, five runs are ordered on a kind's cell, one for each seed of the workload file, in the file's order. A run that reads `void` by the seal's gates is ordered again with its seed. A run that ends with no verdict, or that prints no line for a row, is not ordered again: the row then holds fewer counted runs than it needs and reads as unmeasured or with no verdict, and the report names the run and its reason.

## Which rows a candidate run prints

A run of a candidate prints a result only for a row that the kind's sealed targets file holds. The measuring command passes the judge that file as the seal's verification exports it for the run: `targets-<kind>.json` of this directory, at the bytes whose digest the seal holds. Under a seal whose targets file holds no row a candidate run prints no result. A run of any other class prints every measure.

## Rounding

The F of a row whose unit is a count of requests is 0.5 at the least, half of the smallest step of a count, so that a baseline of 0 gives a value of 1.0 and reads `met` for a judged median of 0 alone. F is rounded up to three significant digits. A value is computed from unrounded inputs and the rounded F, then rounded to four significant digits, half away from zero. A value at or below its F is written as it computes; the seal refuses such a row, and the report names it.

## What stays fixed

A sealed row stays as sealed. A result changes no value. A row whose inputs are on record later enters by an append for a candidate with no measured run on that kind, under these rules.
