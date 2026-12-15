# Value rules for the device-kind targets: the rules of `nvme` and `hdd` alone

## The workload's figures

- `volume_gib` and `population_objects`: On a rotating disk this span is a part of the platter, so a positioning there is shorter than across the whole disk. R is read on the same span.
- `requests_per_second`: `nvme` takes the `ebs` figure; on `hdd`, half of the raw disk's random-read rate at queue depth 1 over the size mix, rounded down to a ten, on the slower of the kind's cells.

## Rows

| Id suffix | Raw counterpart |
|---|---|
| `hit-latency-p50` | `raw-read-p50` |
| `hit-latency-p90` | `raw-read-p90` |
| `hit-latency-p99` | `raw-read-p99` |
| `hit-latency-large-p99` | `raw-read-large-p99` |
| `fill-latency-p99` | `raw-write-p99` |
| `hit-throughput` | `raw-read-rate` |
| `fill-throughput` | `raw-write-rate` |
| `first-recovered-hit` | none |
| `origin-load` | none |
| `refill-time` | `raw-write-rate` |

The raw figures come from the raw mode of the measured run: the workload's object sizes, by its weights, read at uniform random offsets of the cell's span and written in sequence, straight to the device with no cache, after the span was written once. Where the workload file sets `rates.raw_flush`, each raw write of an object is followed by a flush, since a fill is acknowledged once its bytes are durable. A kind's workload file sets it where a device of the kind reports a volatile write cache. The latency figures use the workload's rate. The rate figures use a closed loop at the workload's concurrency. Where `rates.raw_flush` is set, the raw write job behind `raw-write-p99` and the one behind `raw-write-rate` run at a queue depth of 1 in place of the workload's concurrency: `raw-write-p99` then holds the write alone, and `raw-write-rate` holds each write with its flush. The raw read jobs, the one behind `raw-read-rate` among them, keep the workload's concurrency under either setting. A raw latency figure is in ms and a raw rate figure in bytes/s, so each row with a raw counterpart shares its counterpart's unit, except `refill-time`, a row in s whose counterpart is a rate.

## Inputs of a value

- **F**, the noise floor of a row on a cell:
  - On a cell of another kind (`nvme`, `hdd`): the ten `noise` runs are raw-mode runs at the start commit. F is P × (the largest distance from M of the row's raw counterpart on this cell ÷ that M), plus P × (F of the same row on the `ebs` cell ÷ M of that row on the `ebs` cell). For a row with no raw counterpart the first term is 0. For a row whose unit is a count of requests the second term is F of the same row on the `ebs` cell as it stands, with no quotient, so a row whose M on the `ebs` cell is 0 has an F on every kind. P is the row's base figure, defined per kind below. On `nvme` a latency row whose ceiling stands below P takes the ceiling in P's place in both terms, as that kind's rule states.
    - Each term of F is in the row's unit. The largest distance and M of a raw counterpart are in one unit, ms for a raw latency and bytes a second for a raw rate, so their quotient has no unit and the first term takes the unit of P. P is in the row's unit on both kinds, by its rule for each kind below. In the second term, F and M of the row on the `ebs` cell are both in the row's unit, so their quotient has no unit and the term takes the unit of P. `refill-time` is one case of the rule: its counterpart `raw-write-rate` is in bytes a second, its P is in seconds, and each term of its F is in seconds.
    - For a row with a raw counterpart P is a figure of the cache, by its rule for each kind below: on `nvme` B of the row on the `ebs` cell; on `hdd` R + A for a latency row, R × Q for a throughput row and, for `refill-time`, B of the `ebs` cell times a quotient of two raw write rates. The raw counterpart is a figure of the device with no cache, at the device's own level. The first term takes the counterpart's spread as a share of its M and applies that share to P, so the term states the device's noise at the row's level. The rule takes a row to move by the share its counterpart moves by. For `refill-time` that holds to first order, since a refill writes a fixed count of bytes. For a latency or throughput row it is the rule's assumption, and no input of a value is a run of the cache on a cell of these kinds. The term is the counterpart's largest distance times P ÷ M, so on `hdd`, where a latency row's P is R + A, it stands above that distance by about A ÷ R of it where M stands near R.
    - Each M that a term of F divides by is finite and above 0: M of the raw counterpart on this cell in the first term, and M of the row on the `ebs` cell in the second. A row with no baseline takes the outcome that `value-rules.md` gives it ahead of this rule, and no term of its F is formed: it is left out of every kind's targets file, or, for `first-recovered-hit`, takes the value 15.0 s with F = 0. M and the largest distance of a raw counterpart are read over the cell's first ten complete `noise` runs. Where that M is missing (the counterpart holds fewer than ten lines after twenty ordered `noise` runs), is not finite, or is 0 or below, or where the largest distance exceeds 0.10 × M, raw `noise` runs are ordered on the cell until the counterpart holds twenty complete lines, and M and the largest distance are read over those twenty. This is the order that `value-rules.md` gives F on the `ebs` cell. Until the twenty lines stand, the append of each row that needs the counterpart waits, and the other rows' append goes on. A counterpart that holds fewer than twenty lines after forty ordered `noise` runs, or whose M over the twenty is not finite or is 0 or below, gives no quotient: each row that needs it takes no floor on the cell and is left out of the kind's targets file, as a row with no baseline, and the report names the cell, the row, the counterpart and the cause. Where M of a row on the `ebs` cell that a second term divides by is not finite or is 0 or below, the row takes no floor on these kinds in the same way, and the report names the `ebs` cell, the row and the M.
    - A case of the order: if M of `raw-write-rate` over a cell's first ten lines is 0, raw `noise` runs are ordered until `raw-write-rate` holds twenty lines, and the first terms of `fill-throughput` and `refill-time` are formed with M and the largest distance over the twenty. If `raw-write-rate` holds fewer than twenty lines after forty ordered runs, both rows are left out, the report names the cell, each row, `raw-write-rate` and the cause, and the kind's other rows enter by their own rules.
    - A latency row, `hit-latency-p99` with `raw-read-p99`: if the largest distance is 0.01 ms and M of `raw-read-p99` is 0.2 ms, the first term is P × 0.05. For a P of 6 ms that is 0.3 ms.
    - A rate row, `hit-throughput` with `raw-read-rate`: if the largest distance is 40 MB/s (4e7 bytes a second) and M of `raw-read-rate` is 2,000 MB/s, the first term is P × 0.02. For a P of 170 MB/s, about what the `ebs` targets file holds for `hit-throughput`, that is 3.4 MB/s (3.4e6 bytes a second).
    - `refill-time` with `raw-write-rate`: if the largest distance is 10 MB/s (1e7 bytes a second) and M of `raw-write-rate` is 400 MB/s, the first term is P × 0.025. For a P of 600 s that is 15 s.
- **R**, the raw figure of a row on a cell: the median of the row's raw counterpart over the first five complete `characterization` runs.
  - Each R that a P or a Q divides by is finite and above 0: R of `raw-write-rate` on an `hdd` cell in the P of `refill-time`, and R of a throughput row's counterpart on the `ebs` cell in Q. Where one is not finite or is 0 or below, the row that needs it is held as a row with an unusable M is: `characterization` runs are ordered on that cell until the counterpart holds twenty complete lines, and R is read over those twenty. A counterpart that holds fewer than twenty lines after forty ordered runs, or whose R over the twenty is not finite or is 0 or below, leaves the row out of the kind's targets file, and the report names the cell, the row, the counterpart and the cause. The other rows' append goes on.
- **A**, what the cache adds to a latency row on `ebs`: B − R on the `ebs` cell for that row, and 0 where that difference is negative.
- **Q**, the share of the raw rate the cache reaches on `ebs` for a throughput row: B ÷ R on the `ebs` cell for that row, and 1 where that quotient exceeds 1.

## The value of a row

- On both kinds a `refill-time` row of a cell enters the kind's targets file only where, on `hdd`, R of `raw-write-rate` on the cell is above 0, since the row's P on `hdd` divides by that R, and where the row's rounded value less its rounded F stands below `refill_cap_s` of the kind's workload file. The rules on F's divisors and on R above are read first. M of `raw-write-rate` on the cell divides the first term of this row and of `fill-throughput`, and a row that takes no floor, or whose R of `raw-write-rate` on `hdd` is still 0 behind the order on R, is left out with neither P nor F computed for it. A refill that passes the cap prints no `refill-time` line and gives its run no value, so a value less F at or above the cap would read every judged median `met`. A refill that reaches the cap prints no line either, and a printed time is a whole count of microseconds, so the longest time a run prints is the cap less a microsecond. A value less F at or above that time would read every judged median `met` as well, so the row enters only where its rounded value less its rounded F stands more than a microsecond below the cap. The report names each row this rule leaves out with its cause: an R of `raw-write-rate` of 0 on `hdd`, or its value less F beside the cap.
  - If P on `nvme` is 600 s and F is 21 s, 15 s of the first term and 6 s of the second, the value is 642 s and the value less F is 621 s, below a cap of 1,800 s, so a judged median above 621 s and within the cap reads other than `met`. With the same two shares and a P of 400 s, about what the `ebs` targets file holds for `refill-time`, F is 14 s, the value is 428 s and the value less F is 414 s, so that row enters as well. On `hdd`, if R of `raw-write-rate` on the cell is a fifth of R on the `ebs` cell and B of `refill-time` on the `ebs` cell is 400 s, P is 2,000 s, so the value less F stands past a cap of 1,800 s and the row is left out. If P on `hdd` is 1,750 s and F is 90 s, the value is 1,930 s and the value less F is 1,840 s, past the cap, so the row is left out though its P stands below the cap.

### `nvme`: the level `ebs` delivers today, capped by the ceilings

- P = B of the same row on the `ebs` cell, for every row.
- For `hit-latency-p90`, `hit-latency-p99` and `hit-latency-large-p99` the value is the smaller of P + 2F and the ceiling for that quantile (1.0 ms, 3.0 ms, 5.0 ms).
  - Where a row's ceiling stands below P, both terms of its F take the ceiling in P's place. With made figures: if P of `hit-latency-p90` is 5.5 ms, about what the `ebs` targets file holds for the row, the 1.0 ms ceiling stands below it. With two shares that sum to 0.05, F is 1.0 × 0.05 = 0.05 ms, the value is the 1.0 ms ceiling, since P + 2F stands above it, and a judged median reads `met` at or below 0.95 ms.
- For `first-recovered-hit` the value is the smaller of P + 2F and 15.0 s, the bound `scripts/hardware-profiles.json` states under `qualification.recovery.first_hit_s`.

### `hdd`: one positioning of the disk a hit, and what the cache adds today

Each cell of this kind takes R from its own disk.

- Hit-latency rows and `fill-latency-p99`: P = R + A.
- `hit-throughput` and `fill-throughput`: P = R × Q.
- `refill-time`: P = B of `refill-time` on the `ebs` cell × (R of `raw-write-rate` on the `ebs` cell ÷ R of `raw-write-rate` on this cell).
- `origin-load`: P = B of `origin-load` on the `ebs` cell.
- `first-recovered-hit`: the value is 15.0 s, and F is P × (F ÷ M of the row on the `ebs` cell) with P = 15.0 s.
- Where the kind's workload file sets `rates.raw_flush`, R of `raw-write-rate` on a cell is a rate at a queue depth of 1 with each write flushed, and R of `raw-write-p99` times the write alone, as the section "Rows" states. A of `fill-latency-p99`, Q of `fill-throughput` and R of `raw-write-rate` on the `ebs` cell stand on raw writes at the workload's concurrency with no flush, since the `ebs` workload file leaves `rates.raw_flush` false. The P of `fill-latency-p99`, `fill-throughput` and `refill-time` takes each figure as it stands.

The report on this kind states each measured hit latency beside the ceilings of `policy.json` as a fact. The rows above decide the kind's line.
