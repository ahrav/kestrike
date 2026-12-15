# Value rules for the device kind `io2`

This file fixes how each target value of the kind `io2` in this directory follows from measured runs. The kind's workload file, `workload-io2.json`, names this file under `inputs` with its SHA-256, so the kind's first seal fixes these rules together with its workload. The rules of the kinds `ebs`, `nvme` and `hdd` stand in `value-rules.md` and `value-rules-raw.md` of this directory and bind no row of `io2`.

Where a sentence of those two files, or of the entry of 2026-12-10 in `docs/DECISIONS.md` on this directory, speaks of every kind or of each kind, it binds the three kinds it was written for. The kind `io2` names this file as its rule file, holds the seven rows below and takes its sizes from the workloads of `scripts/hardware-profiles.json`.

## Scope

- Kind: `io2`, a Multi-Attach io2 volume on an owner host, served to a client on a second host over the dataplane ports of the host pair.
- Start commit: `430275f9df4520fac3c0244232bde336efae994f`. Its build holds no owner binary and no hosted client runtime. End to end on the host pair it runs the open-loop hit gate of its test build, `net::host_pair_tests::hit_gate::the_client_drives_the_open_loop_hit_gate`, against the fixture owner `net::host_pair_tests::the_owner_serves_the_volume`: GETs of four fixed records with two requests in flight.
- Boundary: every measure is taken at the client host, at the request interface a service calls. A hit runs from its intended send on the open-loop tape to the end of the client turn that decided the GET complete, behind the client's identity, length and integrity checks. A fill runs from the intended send of the tape row whose GET missed to the client turn that reads the PUT of that key as published. A request that waits for a request slot keeps its intended time, so the client's own queueing counts.
- The kind `ebs` of this directory measures at the volume on one host and leaves the network path out. A row of `io2` and the row of `ebs` with the same name therefore differ by the network path and the client, and neither stands for the other.
- The hit-latency ceilings of `verification/measurement/policy.json` (`h`: p90 1.0 ms, p99 3.0 ms, large object p99 5.0 ms) are stated at this same boundary. They are the service's stated need. A target of this file is set against the raw path and is not derived from them. No program of this kind prints a row beside its ceiling of `h`; a reader of a judged head sets the two side by side from that file.

## What runs under each class

| Class | Commit | What is started on the host pair | Rows it prints |
|---|---|---|---|
| `characterization` | the start commit, which the run's gate names, since the run starts no cache code | the raw path: the volume through the owner host's device layer, and the pair's dataplane ports from prepared buffers | every row |
| `noise` | the start commit, two builds of it | the hit gate as it stands, workload `request-weighted`, at the workload file's rate | the four hit-latency rows |
| `baseline` | the start commit, the first of the two builds | the same | the four hit-latency rows |
| `candidate` | a later commit that holds the seal's merge commit | the measuring driver of this kind, through an adapter, on a hosted client against an owner that its supervisor started | each row the sealed targets file holds |

Every start-commit run is a release build of the `kestrike` test executable at one codegen unit, started by the case's exact name, and the record of that build, kept with the run, names that profile. The hit gate's two cases are built from the start commit's own tree. The start commit's tree holds none of the raw path's three cases, so a `characterization` run builds them from the seal's merge commit, and each raw samples file names the commit its executable was built from. A test build counts every allocation and holds test-only checks on the GET path, so the start commit's figures carry that cost and a candidate's do not.

The measuring driver owns the schedule of intended sends, the stamps, the comparison of every returned byte with content it generates itself for the key, and the samples file. It reaches the cache through one small interface of its own. The adapter over the hosted client is outside this kind's sealed inputs and holds no stamp and no figure. The measuring command builds the schedule again from the workload file and the run's seed and refuses a samples file whose intended sends, keys, sizes or counts differ, or whose hits carry no byte comparison. A samples file of the hit gate holds no count of compared bytes: the gate compares every fragment of a complete GET with the record it generates and ends its run at a difference, so each line of the stratum `hit` in a file a run wrote stands behind that comparison.

## The workload's figures

`workload-io2.json` holds the keys of the directory's workload form and no other, so the repository's tape and its readers take it unchanged. Five of its figures are working values until the pilot on the cell has fixed them, ahead of the kind's first seal: `volume_gib`, `population_objects`, `requests_per_second`, `concurrency` and `raw_flush`. Each of their items below states the rule by which the pilot fixes the figure and where the working value comes from.

- Object sizes, metadata sizes and weights: the four records and the weights of the `request-weighted` workload in `scripts/hardware-profiles.json` (`qualification.workloads`), and its `large-object` record as the large object. They are the records the hit gate serves at the start commit, so a hit of a start-commit run and a hit of a candidate carry objects of the same lengths; that their payloads are the same bytes is shown by no read. That file marks the fleet's object geometry as undeclared, so these sizes stand for a fleet whose geometry no record states.
- Keys: uniform over the population, as for the kind `ebs`.
- `volume_gib` and `population_objects`: the span of the volume a run uses, from its start, and a population that fills about 60 percent of it, chosen so that the steady phase's fills fit beside the population. No run has shown that they evict nothing. The span ends at 95 GiB from the volume's start at the most: the measuring cell keeps blocks of its own behind that offset, a probe's write at 96 GiB and a marker in the volume's last whole block, and no workload of the kind reads or writes them. The file's 64 and 600,000 are working values, the figures of `workload-ebs.json`: 600,000 objects of the four records by equal weights hold, with their metadata, about 38.2 GiB of the 64. No run on the pair stands behind them. The pilot fixes the span from the pair's volume and the population at about 60 percent of that span.
- `requests_per_second`: half of the rate of complete GETs that pilot runs of the hit gate at the start commit reach when the tape offers more than the gate can serve, rounded down to a hundred, and 13,900 at the most. The ceiling is the start commit's own: its client plans 4,194,304 GETs in one run at the most (`MAX_REQUESTS` in `crates/kestrike/src/net/host_pair_tests/hit_gate.rs`, to which `Plan::checked` holds a run's count of requests), and a run offers the rate for the 300 seconds of `steady_s`, which gives 13,981 a second. Half of what the start commit's path can do leaves the gate no growing backlog, and one rate serves the start commit's runs and every candidate. It does not keep the gate's queueing small: with two request slots a GET that arrives while two large records are in service waits, and that wait counts in the start commit's figures and in no candidate's. The share of GETs that waited for a slot at the fixed rate is read from the pilot's samples and stated with the working values. The file's 600 is a working value: no run on the pair stands behind it, and no record of the tree states a reading for it.
- `concurrency`: the requests a candidate holds in flight in the closed-loop phases, and the depth of the raw path's rate parts. It is the smallest power of two at which the raw read rate stands within 5 percent of its rate at twice that depth. The hit gate's own two request slots are a constant of the start commit's test build and are no figure of this file. The file's 8 is a working value, the depth of `workload-ebs.json`, with no run on the pair behind it.
- `miss_share`: the share of the steady tape's GETs that name a key outside the population. The client answers each miss with a PUT of that key.
- `raw_flush`: true only where the cell's probe reads a volatile write cache on the volume. The raw write issues no flush, as the start commit's PUT path issues none and takes the device's acknowledgement of a write as its completion. The raw volume's case refuses to run with a `raw_flush` of true, so a volume that reads such a cache gets no ceiling run under these rules until `docs/DECISIONS.md` rules the raw write again. The file's false is a working value until the probe has read the pair's volume.
- `steady_s`, `saturation_s` and the seeds are stated in the file. The tape's writer reads `restart_span_s`, which stays at or under `steady_s`. The workload's reader requires `refill_cap_s` as a whole number in its range and refuses a workload file without it; no program of the kind schedules work by it.

## Rows

The kind holds seven rows. Each takes 5 runs, one for each seed of the workload file in the file's order, and the rule `median`. A run of any class takes one seed of the workload file. The five `baseline` runs take the seeds in the file's order. The `noise` runs of each build take the seeds in the file's order and begin again at the first seed behind the last, and so do the `characterization` runs, so the ceiling run takes the first seed and C rests on that seed's tape; the spread of the ten runs, which enters F, is read across all five. A run ordered again takes the seed of the run it stands beside.

| Id suffix | Unit | Direction | Phase of a candidate run | Start-commit floor |
|---|---|---|---|---|
| `hit-latency-p50` | ms | below | steady | yes |
| `hit-latency-p90` | ms | below | steady | yes |
| `hit-latency-p99` | ms | below | steady | yes |
| `hit-latency-large-p99` | ms | below | steady, the large object alone | yes |
| `fill-latency-p99` | ms | below | steady | no |
| `hit-throughput` | bytes/s | above | saturation | no |
| `fill-throughput` | bytes/s | above | load | no |

These are the latency and throughput rows of the kind `ebs`, taken at the client. The three recovery rows of `ebs` are no rows of `io2`.

What each row measures, in one candidate run of three phases on one seed:

- Load: the client fills the population in a closed loop at the workload's concurrency. `fill-throughput` is the body bytes of the acknowledged PUTs a second, over the phase's span.
- Steady: the open-loop tape at the workload's rate for `steady_s`, with hits on uniform keys of the population and the workload's share of GETs for keys outside it, each answered by a PUT. The hit-latency rows are quantiles over the hits, the large row over the hits of the large object alone, and `fill-latency-p99` over the fills.
- Saturation: hits in a closed loop at the workload's concurrency for `saturation_s`. `hit-throughput` is the body bytes of the verified GETs a second, over the phase's span.

A latency is the end of a request less its intended send, both on the client's one monotonic clock. A GET that ends as no hit and a fill that is not acknowledged count for no row; the measuring command counts them in a note, and its record states the count of each outcome. A quantile is the nearest rank, the index `ceil(q * n) - 1` of the sorted values, as the repository's judges compute it. `low` and `high` of a latency line are the values at the two ranks of the 95 percent interval the repository's rank bounds give; of a throughput line, the least and the greatest of ten equal parts of the phase. They describe one run and enter no input of a value.

Each candidate run also writes, into the measuring command's own record, the table by object size: p50, p90, p99 and p99.9 of the hits and of the fills of each record size, and the rows a second of each closed-loop phase. That table is no row and meets no target.

## The ceiling of a row

Each row is set against the raw path, with three bounds kept apart. A targets row's evidence and the decision that rules its fraction state all three:

1. The physical lower bound: what the path costs with no software, from the object's bytes, the wire's rate and the device's stated service time. It is arithmetic and is the only figure these rules call a theoretical limit.
2. The provisioned limit: the volume's provisioned IOPS and throughput, the owner instance's EBS limits, and both instances' network bandwidth and packet rates, as the provider's account states them at the cell's bring-up.
3. The measured raw path: the kind's ceiling run, the first complete `characterization` run under the kind's first seal. Its result for a row is the row's ceiling, C.

The ceiling run measures the raw parts on the cell and prints one line for each row, derived as follows. Every raw part runs on the workload's sizes and weights; a raw latency part runs on the tape's open section at the workload's rate, and a raw rate part in a closed loop at the workload's concurrency. A raw rate part holds its depth for its first `saturation_s`; its rate and its `low` and `high` are taken over that span, and a row that ends behind it counts for no rate.

- Raw read: one device read for each object, of the object's bytes with its metadata rounded up to the device's logical block as the driver reports it, at a uniform offset of the span, drawn from the key, that is a multiple of 4,096 bytes, through the device layer the cache uses and with no cache code. An object is one command where the device's largest transfer allows it; otherwise its commands are submitted together and its span ends at the last completion.
- Raw write: one write for each object at the next free offset of the span, with no flush. The device layer holds no flush command, and a volume that reports a volatile write cache stops the run.
- Raw transport: for a hit, one request datagram from the client's dataplane port and the object's DATA datagrams back from the owner's; for a fill, the miss's request and reply, the object's DATA datagrams from the client and one acknowledging datagram back; all from prepared buffers. The request, the reply and the acknowledgment are 192-byte datagrams, and an object is `ceil((body + metadata) / 8192)` DATA datagrams of a 192-byte header and at most 8,192 bytes.

| Row | The ceiling run's figure |
|---|---|
| `hit-latency-p50`, `-p90`, `-p99` | the quantile, over the mix, of the sums of each raw read's latency and the median raw transport of a hit of that request's class |
| `hit-latency-large-p99` | the raw read's p99 of the large object, plus the median of the raw transport of a hit of the large object |
| `fill-latency-p99` | the p99, over the mix, of the sums of each raw write's latency and the median raw transport of a fill of that request's class |
| `hit-throughput` | the smaller of the raw read's rate and the raw transport's rate of hits, in body bytes a second |
| `fill-throughput` | the smaller of the raw write's rate and the raw transport's rate of fills, in body bytes a second |

The derivation takes the transport's spread inside one class as small against the device's: under that premise the sum of a request's device latency and the median transport of its class is that request's raw-path latency to within the transport's spread in that class. The median is taken class by class because the transport follows the object's length: the large object is 30 DATA datagrams and the other three are 2, 2 and 1, so one median over the mix would add the transport of a short object to the device's latency of a long one. No run has shown how far the premise holds; the run's record holds each class's count and median of the transport beside every raw part, so a reader sees it.

## Inputs of a value

All inputs are read from runs under the kind's first seal, in the order the run record holds them. A void run repeats and the run behind it takes its place. A run of the start commit that is ordered ahead of the seal, to size the workload, carries no seal and enters no input. A `characterization` run is complete where it prints a line for each of the seven rows. A `noise` or `baseline` run is complete for a row where it prints a line for that row.

- **C**, the ceiling of a row: the ceiling run's result for the row.
- **M**, the noise median of a hit-latency row: the median of the row's values over the cell's first ten complete `noise` runs, five of one build of the start commit and five of a second build of the same source made in another directory. The median of an even count is the mean of its two middle values.
- **F**, the noise floor of a hit-latency row: the largest distance of a value from M over those ten runs. Where F exceeds 0.10 × M, `noise` runs of the same two builds are ordered, one of each build in turn, until the row holds twenty lines, and M and F are computed over those twenty.
- **F** of a row the start commit cannot produce (`fill-latency-p99`, `hit-throughput`, `fill-throughput`): ten complete `characterization` runs are ordered under the seal, the ceiling run the first of them. F is the largest distance of the row's figure from its median over the ten, plus C × (F ÷ M of `hit-latency-p99` for `fill-latency-p99`, of `hit-latency-p50` for the two throughput rows). The first term is the raw path's own run-to-run spread on the cell. The second carries the cache path's spread, read where the start commit can show it.
- **The start-commit floor** of a hit-latency row: the median of the row's values over the cell's first five complete `baseline` runs.

A `noise` or a `baseline` run that ends with no verdict, or that prints no line for a row, is ordered again with its seed and of its build, and stands beside the first, which keeps the lines it printed. A `characterization` run that is not complete is ordered again with its seed and enters no input. A run ordered again is read at the place of the run it stands beside, and gives a row a line only where that run printed none. A `characterization` run ordered again gives every row its line, since the run it stands beside enters no input. The ordering ends: after ten ordered `baseline` runs a hit-latency row that holds fewer than five lines has no start-commit floor; after twenty ordered `noise` runs a row that holds fewer than ten lines takes no F, and after forty a row that holds fewer than twenty where twenty are asked takes none; after twenty ordered `characterization` runs of which fewer than ten are complete, the three rows that take their F from them take none, and each takes none where the hit-latency row its quotient reads takes none; and where none is complete no row has a ceiling. A row that lacks its ceiling, its F or, for a hit-latency row, its start-commit floor is no row of the kind's seal; it enters by an append once its inputs stand.

## The value of a row

The value is the row's ruled fraction times C. The fraction is ruled once for each row, with the ceiling run, the ten raw runs, the noise runs and the three bounds in front of the ruling, and the row names that ruling. A fraction of a `below` row is 1 or more, and of an `above` row 1 or less. The judge reads a row met where the judged median stands on the target's side of the value by F or more, so a fraction is ruled with F inside it.

No value is taken from a candidate's run: a row is sealed before any run of a candidate it judges.

## The two names

The start-commit floor is the floor under the four hit-latency rows: a judged median worse than it by more than F reads missed, whatever the row's value. The hit gate's fixture owner serves four records from a store of eight keys with two requests in flight, from a test build, and reads a large record in commands of at most 16,384 bytes issued one behind another. A candidate serves a keyed population through a hosted client. The floor is therefore the same path with another population and another composition, and the report of a head that reads missed by it names what moved: the population and index, the client's composition, or the device. Two more are facts of the start commit. The gate's schedule holds GETs alone, so M, F and the floor are read with no fill on the volume, while a candidate's steady phase answers its misses with fills. And the gate draws a request's record from its seed and the request's number, so its five seeds give one sequence of records at five offsets. M, F and the floor therefore describe the start commit's GET path on a volume that takes no write, and the ruling of a fraction has that in front of it. `fill-latency-p99`, `hit-throughput` and `fill-throughput` have a ceiling and a ruled fraction and no start-commit floor.

The recorded baseline is the first figures of the measure over the hosted client, written once by a later change. It sets and moves no target.

## Which runs are ordered, and which rows a run prints

For a row's judgment at a head, five candidate runs are ordered on the kind's cell, one for each seed. A candidate run that reads void by the seal's gates is ordered again with its seed. A candidate run that ends with no verdict, or that prints no line for a row, is not ordered again: the row then reads as unmeasured or with no verdict, and the report names the run and its reason.

A candidate run prints a line only for a row that the kind's sealed targets file holds, read from the copy the seal's verification exports for the run. A run of any other class prints every row it can measure.

## Rounding, and what stays fixed

F is rounded up to three significant digits once, as its last step: the test of F against 0.10 × M and the quotient F ÷ M in the F of the three other rows read the unrounded F and the unrounded M. A value is the product of the fraction and C, written with enough digits that it equals the product to one part in a thousand million, and is not rounded toward or away from C.

A sealed row stays as sealed. A result changes no value. A row whose inputs are on record later enters by an append for a candidate with no measured run on the kind, under these rules. A row left out at a cap enters only behind a new ordering of its runs, with the same counts and caps, which the kind's record opens by naming why the first ordering fell short and what was cured; the append states that ordering.
