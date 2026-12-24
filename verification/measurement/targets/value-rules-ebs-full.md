# Value rules for the second `ebs` workload: a full volume

This file fixes how each target value of `targets-ebs-full.json` is computed from measured runs of `workload-ebs-full.json`, the second workload of the kind `ebs`. It states what differs from `value-rules.md` of this directory and takes the rest of that file as it stands. The workload file names this file and `value-rules.md` under `inputs`, each with its SHA-256, so the workload's seal fixes both together with the workload.

The first workload of the kind, `workload-ebs.json` with `targets-ebs.json`, fills about 60 percent of its volume, so its fills evict nothing. This workload holds a full volume: its plan sets the volume's watermarks, each turn of a timed loop makes one maintenance call, and its open tape invalidates and replaces loaded keys beside its hits and misses.

## How this file reads `value-rules.md`

- Stated here in this workload's own words: "Scope", "The workload's figures", "Rows", "Inputs of a value", "A row with no baseline" and, under "The pairing", "Which rows a candidate run prints". Where this file states a point, its statement holds for this workload; a point of those sections that it leaves unstated holds as `value-rules.md` states it.
- Taken as they stand: "The value of a row", "Whose change a row on `ebs` measures at the final head", "Which runs are ordered", "Rounding" and "What stays fixed". Where one of them names the sealed workload, the seal or the kind's targets file, it reads here as `workload-ebs-full.json`, this workload's own seal and `targets-ebs-full.json`.

## Scope

- Kind: `ebs`, an EBS volume. The workload file's `kind` is `ebs`, as the first workload's is.
- Start commit: `a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3`, the start commit of `value-rules.md`.
- Boundary: the boundary of `value-rules.md`. Every measure is taken at the volume, on one host. A hit ends at the last verified byte the volume hands its caller. A fill ends at its acknowledged publication. Each span starts at the request's intended time on the open-loop tape. The network path between a client host and an owner is outside every span.
- Executors: a `baseline` run and a `noise` run, the pilots among them, run the start commit's release test executable, the start form that the cell's `start-commit-recipe.md` builds. A `candidate` run runs the binary `kestrike-measure` of its head. The two products differ in build form beside their source: in the lines that only a test build compiles, and in two constants of the warm load, its publication run and its group bits, which the start form keeps at the test build's 4 pairs and 2 bits and the binary holds at the shipped build's values. The report of each verdict states, for each row, the bound of that difference.

## The workload's figures

- Sizes, weights and keys: the first file's `object_bytes`, `metadata_bytes`, `weights`, `large_object_bytes` and `keys`, from the sources `value-rules.md` states for them.
- `volume_gib`: 64, the first file's span.
- `population_objects`: 978,469, by the full-volume rule of the cell's input check: the largest count whose weighted mean charge fits a tenure's payload less its reserve. The four classes charge 3, 4, 59 and 2 units of 4,096 bytes, 17 at the mean under equal weights. At 64 GiB and this count the payload of the input check's plan is 16,633,976 units and the reserve 1 unit: 978,469 objects charge 16,633,973 units at the mean, and 978,470 objects charge 16,633,990. That plan's keys are the population; a run's tenures are planned with one more key for each new key of its tape, and their payload is smaller by the prefix those keys add. A seed draws each key's class, so one tape's load charges more or less than the mean, and evictions carry what passes the payload.
- `rates`, `durations` and `seeds`: the first file's figures, taken as that file holds them: `concurrency` 8, `requests_per_second` 1,200, `miss_share` 0.05 and `raw_flush` false; 300, 60, 60 and 1,800 s; seeds 1 to 5.
- The file differs from `workload-ebs.json` in `population_objects`, in `inputs` and in the member `composition`, which the first file does not hold.

## The composition

The workload file's member `composition` chooses the full-volume plan. Each of its four figures is a working value until the seal.

- `retired_units`, T: the retired allowance of the volume's watermarks, in units of 4,096 bytes. Fills are refused with pressure while the retired objects not yet returned hold T units or more, and maintenance takes a victim only where its whole charge fits within T. The figure is 531: (`concurrency` + 1) × Cmax, with Cmax the 59 units of the largest class. The plan keeps one free slot and sets the low mark to the reserve plus `concurrency` × Cmax plus T: 1 + 472 + 531 = 1,004 units.
- `invalidate_share` and `replace_share`: of the open tape's rows that are no miss, the share that invalidates a loaded key and the share that replaces one. A replace is a fill of the key at a version above every earlier version of that key on the tape. Both figures are 0.01. No record of the service states a rate of invalidations or of replaces, so both are working values that the seal's pilots fix.
- `attach_budget_bytes`: the budget each attach of a tenure is charged against, 536,870,912 bytes (2^29). The figure comes from the clean stop, which charges the warm envelope of the full checkpoint ahead of the restart: 396,732,238 bytes at this population, 978,469 rows in 23,867 checkpoint units, over the cell's dry driver. The 2^28 bytes of a workload file without the member refuse that charge, and they refuse the input check's dry charge of 281,267,299 bytes as well.

## Rows

`targets-ebs-full.json` holds nine of the ten rows of `value-rules.md`: every row but `origin-load`. Each row takes 5 runs and the rule `median`, in the unit, the direction and the phase that file's table states.

- `origin-load` is left out because its meaning changes on a full volume. On the first workload a restart that loses nothing reads 0. Here a key that was evicted ahead of the clean stop misses in the restart's replay whatever the restart kept, and the fill that answers the miss can be refused, so the count no longer reads what the restart lost.
- Load: a fill that ends refused is written as a row and started again behind the next maintenance call, until it ends otherwise or a cut ends the loop. `fill-throughput` is the acknowledged fill bytes a second over the phase, so it counts a load whose refused fills are retried.
- Steady: a get of a loaded key that was evicted or invalidated ahead of it misses and is answered by a fill, like a get of a key outside the population. The hit-latency rows are quantiles over the hits, and `fill-latency-p99` over the acknowledged fills. Invalidate and replace rows count for no row.
- Saturation: the closed loop mixes in the fills that answer gets of evicted and invalidated keys. `hit-throughput` is the verified hit bytes a second of that phase.
- Restart: `first-recovered-hit` as `value-rules.md` states it. The judge takes each acknowledged fill that ends inside the span as the restart's own write, so a hit that ends later than such a fill of its key is no recovered hit. A warm tenure refuses every replace, so a replace is acknowledged in the span only behind a cold open, and a cold open recovered no object. Where the restart holds an acknowledged replace that ends inside the span, the row therefore reads `restart_span_s`, the value of a span with no recovered hit, and the judge's note says why. Where the load of a samples file holds more than one acknowledged fill of a key of the population, the file holds the rows of more than one unit, and the judge prints no `first-recovered-hit` line for it.
- Refill: a fill that ends refused stays a sample and is not started again. The judge prints `refill-time` only where the phase holds one acknowledged fill of every key of the population and no refused fill, so a refill in which a fill stays refused prints no line, and that run gives the row no value.

Under its member `composition` the run record holds, for each phase: `refused`, the refusals by cause, which is the refusing call with its error or one of the words `revoked`, `staged` and `admission`; `history`, one count of the fills, replaces and invalidations that a warm tenure refuses for its history, which `refused` leaves out; `outcomes`, the rows ended by word and outcome; `evicted`, the evictions; and the maintenance calls with their summed time. A replace starts as a fill, so in steady and restart a cause under `refused` counts the fills and the replaces that met it together.

## Inputs of a value

All inputs of a value of `targets-ebs-full.json` are read from runs of `workload-ebs-full.json` under this workload's own seal, in the order the run record holds them. No run under the first workload's seal is an input, and no value, baseline or floor of `targets-ebs.json` is carried over. The orders and counts of `value-rules.md` hold on this workload's runs: a void run repeats, `baseline` runs are ordered until every row holds five lines or ten runs are ordered, and M, F and B are computed as that file states them, over this workload's `noise` and `baseline` runs. A pilot of the section "The seal" carries no seal and the class `noise`, and enters no input.

## A row with no baseline

Where the start commit's build cannot produce a row's value on this workload, by the conditions `value-rules.md` states, the row is left out of `targets-ebs-full.json` alone. `targets-ebs.json` and the targets file of every other kind keep every byte. The exception of `first-recovered-hit` holds here as well: where it is a row with no baseline, its value in `targets-ebs-full.json` is 15.0 s with F = 0. The report names each row left out and the phase that could not run.

## The pairing

A candidate run of `workload-ebs-full.json` is judged with `targets-ebs-full.json` of this directory, at the bytes whose digest this workload's seal holds, and with no other targets file. A run of another class is given no targets file and prints every measure, `origin-load` among them, which enters no row. The measuring commands hold a targets file to the workload's kind alone, and both workloads of the kind are `ebs`, so they take either targets file beside either workload: the pairing stands on this rule and on the seal's two digests, and whoever orders a candidate run holds the run to them. A run names its workload by digest: the tape's header, the run record and the samples each hold the SHA-256 of the workload file the run was given, and the judge refuses samples that name another digest than that of the workload file it is given. A candidate run of this workload prints a result only for a row that `targets-ebs-full.json` holds. The kind `ebs` then holds two workloads, so its verdict names, for each row, the workload whose runs the row was judged on.

## The limit

- `refill_cap_s` stays 1,800 s. A refill of this population takes about 650 s by arithmetic: 978,469 objects of a mean body of 68,256 bytes at the fill rate the row `ebs.fill-throughput` of `targets-ebs.json` holds, 103,100,000 bytes a second. That figure sizes the cap and the limit and enters no value.
- A run's `KESTRIKE_CELL_LIMIT_S` is at least 3,600 s. This is a working value for two loads of about 11 minutes each, the 420 s of the tapes and the opens.
- On a full volume a fill can be refused for want of a clean reserve: its units pass the free units less the reserve and the units already claimed. The cell makes one maintenance call a turn on every build. At the start commit the headroom stage of a maintenance call takes at most one victim, so there the free units can run down over several turns where the fills ask for more units than the victims give back. From commit `76f2789641a70cbf8a2f82864a066e5acfe88bbf` on, the stage repeats its eviction step inside one call: behind a victim whose retirement is recorded, while admission is open, the suffix queue admits a repeat and the call's budget holds the stage's minimum. So a pilot at the start commit and a run of a build that holds that commit do not evict by one rule, and how often the refusal stands differs between them. The run record counts these refusals by cause, apart from retired pressure, and this file states no count of them. Each run's record names the build that gave it, by `commit` and `executable_sha256`. A reading of the shares or of the maintenance time holds for the build its record names, and it is made again for a build on the other side of that commit.

## The seal

- Pilots: runs of `workload-ebs-full.json` at the start commit, of the class `noise`, which carry no seal. They read the wall share of each phase that its maintenance calls take: the maintenance microseconds over the phase's elapsed microseconds, `maintain_us` over `elapsed_us` of the run record's `composition`. Both are spans of one monotonic wall clock, the first summed around the maintenance calls and the second from the phase's begin to its end, so the ratio is no share of processor time: the time the owner thread waits off its processor, and the open of a restart or of a refill, count in the phase's span. They also count the runs whose refill holds a fill that ended refused, each a run that gives `refill-time` no value.
- The pilots fix T and the two shares once, ahead of the first `baseline` run. A wall share above a quarter in a phase reopens them: T and the shares are chosen again and the pilots run again, ahead of the seal.
- `refill-time` stays among the nine rows until the seal, which decides on the row from the pilots' count of such runs.
- One change lands the workload file's post-pilot bytes, which hold the fixed T and shares and, under `inputs`, the digest of this file as it then stands, together with `targets-ebs-full.json` holding no row: `{"kind": "ebs", "targets": []}`. Until that change lands, this directory holds no `targets-ebs-full.json`.
- The seal is made of the workload file at those bytes with that targets file of no row, as the first seal of the kind `nvme` was made.
- Under the seal, 5 `baseline` runs and 10 `noise` runs follow, as `value-rules.md` orders them.
- The rows enter the seal by one append behind those runs. Until the append `targets-ebs-full.json` holds no row.
- No candidate run of this workload starts ahead of the append, and none counts toward a row ahead of it.
