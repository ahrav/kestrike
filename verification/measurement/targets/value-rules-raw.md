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
  - On a cell of another kind (`nvme`, `hdd`): the ten `noise` runs are raw-mode runs at the start commit. F is the largest distance from M of the row's raw counterpart, plus P × (F of the same row on the `ebs` cell ÷ M of that row on the `ebs` cell). For `refill-time`, whose raw counterpart is a rate, the first term is P × (the largest distance from M of `raw-write-rate` on this cell ÷ that M). For a row with no raw counterpart the first term is 0. For a row whose unit is a count of requests the second term is F of the same row on the `ebs` cell as it stands, with no quotient, so a row whose M on the `ebs` cell is 0 has an F on every kind. P is the row's base figure, defined per kind below.
    - Each term of `refill-time`'s F is in seconds. P is in seconds on both kinds, by its rule for each kind below. The largest distance and M of `raw-write-rate` are both in bytes a second, so their quotient has no unit and the first term takes the unit of P. In the second term, F and M of `refill-time` on the `ebs` cell are both in seconds, so their quotient has no unit and the term takes the unit of P. If the largest distance is 10 MB/s (1e7 bytes a second) and M of `raw-write-rate` is 400 MB/s, the first term is P × 0.025. For a P of 600 s that is 15 s.
- **R**, the raw figure of a row on a cell: the median of the row's raw counterpart over the first five complete `characterization` runs.
- **A**, what the cache adds to a latency row on `ebs`: B − R on the `ebs` cell for that row, and 0 where that difference is negative.
- **Q**, the share of the raw rate the cache reaches on `ebs` for a throughput row: B ÷ R on the `ebs` cell for that row, and 1 where that quotient exceeds 1.

## The value of a row

- On both kinds a `refill-time` row of a cell enters the kind's targets file only where M of `raw-write-rate` on the cell is above 0 and, on `hdd`, R of `raw-write-rate` on the cell is above 0, since F's first term divides by that M and the row's P on `hdd` by that R, and where the row's rounded value less its rounded F stands below `refill_cap_s` of the kind's workload file. A refill that passes the cap prints no `refill-time` line and gives its run no value, so a value less F at or above the cap would read every judged median `met`. A refill that reaches the cap prints no line either, and a printed time is a whole count of microseconds, so the longest time a run prints is the cap less a microsecond. A value less F at or above that time would read every judged median `met` as well, so the row enters only where its rounded value less its rounded F stands more than a microsecond below the cap. The report names each row this rule leaves out with its cause: an M of `raw-write-rate` of 0, an R of `raw-write-rate` of 0 on `hdd`, or its value less F beside the cap.
  - If P on `nvme` is 600 s and F is 21 s, 15 s of the first term and 6 s of the second, the value is 642 s and the value less F is 621 s, below a cap of 1,800 s, so a judged median above 621 s and within the cap reads other than `met`. With the same two shares and a P of 400 s, about what the `ebs` targets file holds for `refill-time`, F is 14 s, the value is 428 s and the value less F is 414 s, so that row enters as well. On `hdd`, if R of `raw-write-rate` on the cell is a fifth of R on the `ebs` cell and B of `refill-time` on the `ebs` cell is 400 s, P is 2,000 s, so the value less F stands past a cap of 1,800 s and the row is left out. If P on `hdd` is 1,750 s and F is 90 s, the value is 1,930 s and the value less F is 1,840 s, past the cap, so the row is left out though its P stands below the cap.

### `nvme`: the level `ebs` delivers today, capped by the ceilings

- P = B of the same row on the `ebs` cell, for every row.
- For `hit-latency-p90`, `hit-latency-p99` and `hit-latency-large-p99` the value is the smaller of P + 2F and the ceiling for that quantile (1.0 ms, 3.0 ms, 5.0 ms).
- For `first-recovered-hit` the value is the smaller of P + 2F and 15.0 s, the bound `scripts/hardware-profiles.json` states under `qualification.recovery.first_hit_s`.

### `hdd`: one positioning of the disk a hit, and what the cache adds today

Each cell of this kind takes R from its own disk.

- Hit-latency rows and `fill-latency-p99`: P = R + A.
- `hit-throughput` and `fill-throughput`: P = R × Q.
- `refill-time`: P = B of `refill-time` on the `ebs` cell × (R of `raw-write-rate` on the `ebs` cell ÷ R of `raw-write-rate` on this cell).
- `origin-load`: P = B of `origin-load` on the `ebs` cell.
- `first-recovered-hit`: the value is 15.0 s, and F is P × (F ÷ M of the row on the `ebs` cell) with P = 15.0 s.

The report on this kind states each measured hit latency beside the ceilings of `policy.json` as a fact. The rows above decide the kind's line.
