# Play the sealed order on the owner that ships

The sealed workload files `workload-ebs.json`, `workload-nvme.json` and `workload-hdd.json` hold five phases. This road plays
them on the product's owner in one boot, over one volume:

| Life | The owner starts | Phases |
| --- | --- | --- |
| 1 | fresh | `load`, `steady`, `saturation` |
| 2 | warm, behind the first one's clean stop | `restart` |
| 3 | cold | `refill` |

```sh
KESTRIKE_CELL_OWNER=product KESTRIKE_CELL_SINCE_TRIM_BYTES=<bytes> \
KESTRIKE_CELL_PLAYS=sealed:<gets> KESTRIKE_CELL_KEYS_ABOVE=20000 \
KESTRIKE_CELL_WORKLOAD=<the sealed workload file> \
KESTRIKE_CELL_CLASS=candidate KESTRIKE_CELL_TARGETS=<the sealed targets file> \
<the measure's variables> kestrike-measure kinds-measure
```

A volume of kind `ebs` runs under `measure`, as section 3 of [the guide of the owner that ships](shipped-guide.md) states.
`KESTRIKE_CELL_SEED` names one of the file's seeds. `KESTRIKE_CELL_TOP` names a checkout of the commit that
the program was built from, with `value-rules.md` and `value-rules-paired.md` in its `verification/measurement/targets`. The run
reads both ahead of the first life for their digests, and a file that does not read ends it there with the file's path. It does
not compare the checkout's commit with the program's: under another commit's checkout the digests are that commit's.

`<gets>` is the count of gets a second that the saturation plans. State more than the workload's `rates.concurrency` can end:
a saturation that sends its whole plan ahead of its 60 s fails. A planned get takes 414 bytes of ordinary memory while the
phase runs and 136 behind it, so 40,000 a second take 1 GB.

`KEYS_ABOVE` sizes the owner for more keys than the tape lays. The product's evictor keeps slots free, so an owner of exactly
the tape's keys evicts some of them, and `steady` then fails. The sealed rows' own cell has no evictor and needs no key above.
With 20,000 keys above it the owner's plan keeps every key of the sealed files. The table holds seed 1:

| Kind | Keys of the tape | Keys kept at 0 above | Keys kept at 20,000 above |
| --- | --- | --- | --- |
| `nvme` | 617,860 | 607,443 | 627,365 |
| `ebs` | 617,860 | 605,761 | 625,742 |
| `hdd` | 411,007 | 409,466 | 429,388 |

The tapes of the five seeds hold 617,616 to 618,311 keys on `nvme` and `ebs`, and 410,998 to 411,085 on `hdd`.

The row of `ebs` holds for a volume of 80,000 operations and 2,000,000,000 bytes a second, and for one of 256,000 operations
and 4,194,304,000 bytes a second.

Beside this word the run refuses `YOUNG_KEYS`, `ANSWERS`, `CHANGED_BYTE`, `OWNERS`, `PEER`, `WATCH`, `STEP`, `SENDS` and
`LOADS`. It compares every byte of every hit.

## What it prints

1. `cell-sealed {...}` ahead of the first life: the build, the digests of the workload, the tools, the targets and the two
   files of value rules, the seeds, the counts of keys, the rule on void runs and how several runs make one reading.
2. `cell-shipped {...}` for each life, as section 4 of that guide states.
3. A last `cell-shipped {...}` whose `life` reads `the sealed order`. `measures` holds one entry for each id of the targets
   file: the judge's `value`, `low` and `high` with the instants it was taken from, or `absent` with its reason.

`cell-samples` in the state directory has the form of the measure's own samples file. `measure-judge samples` computes every
measure from it.

Read `exit` and `cut` of the last record first, then `failed`. Take no measure from a record whose `exit` is 1. What ends behind
the last life sets `exit` and leaves `measures` and `failed` as they stood: the teardown, the release of the device, the time
limit and a samples file that was not published, each named in `cut`, and a `cell-record` that did not sync, named in
`unsynced`.

`failed` opens with the name of the phase that fell short. An unclean stop has the name of the phase behind it: `restart` for
the stop of life 1, `refill` for the stops of lives 2 and 3. Where each life stood, `failed` opens with `the judge:`, with
`a line of the judge`, or with the cause that `samples_unwritten` repeats. Wherever `failed` holds a text, every measure is
absent.

The run also fails where an owner starts otherwise than the table says, where the cold owner holds or loads an object, where a
stop is unclean, and where the restart outlives the first key laid. A key lives one hour, or the seconds of `KESTRIKE_CELL_TTL_S`.

Exit 0 does not mean ten values. A measure for which the judge prints no line is `absent`, and the run passes. With the sealed
files that is the run whose refill begins its last fill inside `durations.refill_cap_s` and ends it at that cap or behind it: it
states no `refill-time`.

## How its load stands

| | The sealed order on the owner that ships | The sealed rows' own cell | The other roads of the owner that ships |
| --- | --- | --- | --- |
| Load threads | one peer thread beside the owner's, for both sessions | none of its own: the thread that turns the storage starts each request | one peer thread a session where two processors are free, else one |
| Sends | send `i` on session `i % 2`, or on the other one where that session has no place. Its first frame leaves ahead of the next send | each request is a call, with no session and no datagram | each thread takes the sends of its own session |
| In flight | at most `rates.concurrency`, gets and fills together, in every phase. A free place goes to a waiting get first | the same count. A waiting fill starts ahead of the next row | every place that the owner's plan gives |
| A begin | in the tape's order, which the judge asks of a samples file | in the tape's order | at the send's instant or at a free place |

The last record states these differences in `differs`.

## Instants

- `steady` counts from each request's instant on the tape. In `steady` and in `restart` a fill follows a miss, under the
  miss's own instant. Two kinds of misses send none: the second of two misses of one key that overlap, and in `restart` a miss
  whose fill had not begun at the span's end. A `span.left_out` of 0 in the phase `restart` says that it met neither.
- `origin-load` counts the fills of `restart`. The sealed rows' own cell fills both of two misses that overlap, so
  `origin-load` can read lower here by each such second miss. The first of the two sends its fill, so the overlap alone never
  makes a loss read 0.
- `restart` and `refill` count from `command_us`. The cell reads it once the owner's memory stands, ahead of the registration of
  that memory and of the owner's first act on the volume. The host-local record is read ahead of it. `begin_us` is read ahead
  of that memory.
- `restart` sends its first get at the peer's READY, also while the owner's journal is still closed. A get that falls due up to
  50 ms behind that offer counts among the sends that waited for a place, and so does a fill that waits while gets take each
  free place of the one bound. `late_by_peer` counts neither.
- `refill` starts cold because the cell clears the checkpoint's name from the shard record, by the product's own writer. The
  metadata units stay as they are: a blank root area makes an owner on `nvme` or `hdd` refuse its start.
