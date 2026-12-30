# Measuring the shipped owner in the cell

Read this before you measure a row with the product's owner on a cell, or change a file that such a run reads:
`counted.rs`, `sealed.rs`, `shipped.rs`, `loads.rs`, `loads_tape.rs`, `memory.rs`, `peer.rs` and `ahead.rs` in this directory.

The run starts the owner that the owner program starts: `host::incarnate` over the bound device, with the product's
plan, storage, checking threads, duties and store lane. Four things stand in for what a served host has outside the
owner's process: rings in memory for the network card, a peer on processors of its own for the clients, a record store in
memory that answers behind a stated time, and a listing of the volume's attachment that answers at once or behind one.

## 1. Build

```sh
RUSTFLAGS="--cfg kestrike_lab -C target-feature=+lse" KESTRIKE_LAB_SETTER=<your name> \
  cargo build --release -p kestrike --features measure --bin kestrike-measure
```

Leave the target feature out on x86-64. On aarch64 the variable takes the place of the flags in `.cargo/config.toml`, so
it carries them itself.

The serving gate accepts the kinds `nvme` and `hdd` in a build that carries the feature and the cfg together, for the
thread that selected the kind. A volume of kind `ebs` serves behind the product's own gate. No script, package, unit or lane of the tree builds this pair. A build without the cfg
refuses `KESTRIKE_CELL_OWNER=product` by name, and its `kinds-prepare` signs no assignment.

## 2. Prepare

Each run takes a device whose content may be lost and a new state directory. The record store ends with the process,
so a second run over the same directory meets a host-local record that no store knows.

Run the step once in the new directory, as root:

```sh
KESTRIKE_CELL_KIND=nvme KESTRIKE_CELL_SERIAL=<serial> KESTRIKE_CELL_VOLUME=<cache name> \
KESTRIKE_CELL_STATE=<dir> KESTRIKE_CELL_INSTANCE=<instance> KESTRIKE_CELL_ATTACHMENT=<attachment> \
KESTRIKE_CELL_ZONE=<zone> kestrike-measure kinds-prepare
```

It lays the host key, the assignment and the host-local record, which the owner's start reads and compares with the
instance metadata. [The gated guide](../gated/guide.md#the-cases-on-a-disk-that-one-host-reaches) states each variable.
An `st1` volume is kind `hdd` with its volume ID and no serial, and so is a volume of kind `ebs` under its own word. The step refuses a directly attached rotating disk, so
no run of this owner takes one. Where the words of the run stand in the environment already, the step holds them to the
rules of the measure and refuses a wrong one ahead of its first write.

Pools of 2 MiB pages back two arenas, the command's own and the owner's. `arena_bytes` in the record states the
second. `HUGEPAGES=<n>` is the run's share of the host's pages: the input check refuses a share or a node that holds
fewer than both arenas take, ahead of the bind. The native library takes pages beside them, which no check counts. The
load holds the bodies twice in ordinary memory, some 4 GiB.

## 3. Measure

```sh
KESTRIKE_CELL_OWNER=product KESTRIKE_CELL_SINCE_TRIM_BYTES=<bytes> KESTRIKE_CELL_LOADS=<phases> \
<the measure's variables> kestrike-measure kinds-measure
```

A volume of kind `ebs` runs under the subcommand `measure`, and its call states `KESTRIKE_CELL_ADMITTED_SERIAL`,
`KESTRIKE_CELL_CAPACITY_BYTES` and `KESTRIKE_CELL_ATTACHED_HOSTS` as well. The run compares the first two with the bound
volume ahead of its first command and repeats the third in the record.

`KESTRIKE_CELL_SINCE_TRIM_BYTES` is required: a drive's rate depends on what was written since its last trim. The
usage text, which each exit of 2 prints, states every variable. The words of this run stand under
`KESTRIKE_CELL_OWNER`.

The command reads the words ahead of every file. It makes the product's plan of `STORE_MS`, `ENGINE_BYTES` and
`KEYS_ABOVE` ahead of the state directory. A word that either step refuses ends the command with exit 2, the word's
name and its rule, and the device stays with its driver.

| You want | Words |
| --- | --- |
| hits and fills flat out | none beside the two above, or `SENDS=<n>` |
| a rate held | `LOADS=hits:half:<rate>:<sends>` or `hits:nine-tenths:<rate>:<sends>`; `fills:` takes the whole passes over the laid keys that go ahead of the counted sends as a last number |
| 95 gets to 5 fills | `LOADS=mix:<pace>:<sends>:<lead>` |
| the workload's tape | `PLAYS=tape:<raw hits a second>`, one life. `gets_left_out` counts the gets of a tape of new keys alone, which plays its fills |
| the tape of a full volume | the same word over a workload file with the member `composition`. The lay goes on with new keys until the owner evicts, and each phase of fills has to evict |
| a restart held to what was answered | `PLAYS=restart:<fills>`: two lives with a planned stop between them. The second fails where a key that the first answered is gone and no eviction accounts for it |
| the sealed order with the measures of a targets file | `PLAYS=sealed:<gets>`: three lives, as [section 6](#6-play-the-sealed-order) states |
| sends at their instants on a host whose processors stand still at a tick | `WATCH=second` or `WATCH=<processor>`: one thread hands each datagram over at its instant |
| the plan of a volume with stated rates | `VOLUME_IOPS` and `VOLUME_BYTES_PER_SEC`, both or neither |
| every byte of every hit compared | `COMPARE=whole`. Unset, the peer compares the first and the last 64 bytes of each hit and one hit in 64 whole, and `CLASS` has to be `characterization` |
| each answer on its own | `ANSWERS=<dir>`, 56 bytes a send. The last 8 hold the reading of the clock ahead of the send's first write |
| an attachment listing that takes its time | `LISTING_MS=<ms>`, 0 to 1000 |
| the owner's check of a body that lay in its buffers | `CHANGED_BYTE=1`: one fill of each paced phase carries one changed byte. `changed_byte` states how the owner dropped it, and no phase of the run is a row |
| 2 to 8 owners of one local drive in one process | `OWNERS=<n>` with `OWNERS_STATE`, `OWNERS_SEATS` and `OWNERS_RECORD`. Each owner's life ends in its `cell-shipped`, and the line `cell-owners` states the process |
| several owners in step, a process each, as on several volumes of one host | `KESTRIKE_CELL_STEP`, one pair of pipes an owner, and `KESTRIKE_CELL_TURN_CPU`, the processor of each owner's turn. Start them one behind the other, each up to its first word: a bind refuses while the table of the host's processes moves |

A run with no tape has two lives. The first opens fresh and lays the keys, runs the phases and stops. The second opens
warm and sends hits, so its record shows that the stop and the warm start stand.

## 4. Read the end

The command prints one line `cell-shipped {...}` a life behind the release of the device, and keeps the same records
in `cell-record` of the state directory, one a line. It exits 0 where each record's `exit` is 0. No `RECORD` line is
printed.

Read these first:

- `exit`, `cut` and each phase's `failed`;
- `selected`: true where the counts of the started owner equal the plan's;
- `store_ms` and `store`: the store's time as the owner's lane met it;
- `journal`: the log's state at each phase's begin and end, from the owner;
- `phases[i].thread`: the owner's thread. `busy_ns` holds each turn that moved a datagram, a drive command, a verdict, an
  upkeep call or the journal's pass, and `own_ns` the cell's own readings. `left_out` states the other turns, and
  `left_out.over_shortest_ns` bounds the work that they may hold: a row adds it to the busy time;
- `phases[i].late_by_peer` and `waited_for_a_place`: sends that began late by the peer's fault, and sends that fell due
  while the owner's places for them were taken. The wait of the second kind stands in their latency;
- `phases[i].begins`: the late begins by both readings of the clock, `wrote` ahead of a send's first write and `sent` behind
  its hand-over. The phase is judged by `sent`;
- `phases[i].laid_ahead`: what stood in the owner's buffers ahead of the fills' instants;
- `phases[i].evicted` and `standing_missed`: the owner's evictions in the phase, and gets of laid keys that missed;
- `phases[i].commands`, `passes`, `drain` and `turned_away`: the device's commands with their times, the journal's
  passes, the time from the last answer of the phase before, and the refusals as the client and the owner count them;
- `volume_full` and `phases[i].set_read`: whether the owner evicted at all, and whether the set was read as it was laid;
- `held_back` on `ebs` and `hdd`: how long the volume held commands back and how many it ended, for each second between
  two pages of the owner's own asks. The rest of a phase ahead of its first page and behind its last one is not stated;
- `build`: the executable, its commit and both switches. A row counts from `release` alone.

### What a phase that fails says

A late phase and the last six rows leave the phases and the life behind them running. Every other failure ends the life
at once.

| `failed` | What it means |
| --- | --- |
| `<n> of <m> sends began more than <t> ns behind their planned instants` | The peer did not hold the rate: 10 us on `nvme`, 5 us on `ebs`, 1 ms on `hdd`, for more than one send in 1,000. Sends that waited for a place in the owner are not among them, so look at the peer's processors. |
| `a send began <t> ns behind its planned instant: its sender stood still ...` | One send began more than 1 ms late on `nvme` or `ebs`. |
| `... of a flood began late behind its head, fewer than 99 in 100 of either` | The rows came too slowly to keep the owner full, so the phase is no flood. |
| `send <n>, a counted <get or fill>, was refused <status>` | The owner refused it. `owner_refused` of the same phase counts the cause. |
| `send <n> had no answer` | The peer's wait passed, or the owner closed the rings. |
| `send <n> came back with other bytes` | A hit held other bytes than the load laid. |
| `<n> fills stayed refused through 8 rounds` | A lay did not finish. |
| `the owner hashed <a> bytes and summed <b> of the <c> that the phase's hits ask` | Hits left the owner unchecked. |
| `the owner's journal was closed at the phase's begin or end` | Fills of the phase were acknowledged with no journal. |
| `a fresh life keeps each laid key: the owner evicted <n> objects and <m> gets of laid keys missed` | The volume did not hold what the tape laid. This row fails the one life of `PLAYS=tape` and `PLAYS=flood` on a volume that is not full. |
| `<n> of the <m> keys that the owner answered ahead of its stop are gone, ...` | More of them are gone than the two owners evicted. |
| `the client was turned away <n> times and the owner counts <m>, ...` | The refusals of the two sides part, so the counts of the phase hold nothing. |
| `a phase of fills on a full volume evicted nothing` | The volume was not full, so the row is none of a full volume. |

### What a cut says

`the owner reached no serving turn within the wait` and `the peer reached no READY ...` name a start that did not
come up; `ended_by`, `stopped` and `lines` hold the owner's own words. `the owner did not close clean` names a stop.
`teardown:`, `release:` and `limit` name what ended behind the last life: read `unstopped` before you touch the host.
A run that ends ahead of its first life prints the `RECORD` of a run that was cut, with exit 1.

## 5. What the record leaves out

`card` and `network` read `left out`. The run holds no driver of a network card, no interrupt, no loss and no wire
time, and the peer's copy into the owner's buffers stands where a card writes them. On `nvme` that copy lies ahead of the
fill's planned instant, outside its time. On `hdd` it follows the owner's grant and is part of the fill's time. A row that is to hold for a served
host adds those parts by name. The host's interrupts and the other owners of a full host are left out as well, unless
the run started them.

The store is in memory. It takes the stated time and keeps the product's order of requests, and it shows nothing of a
store's failure. The case that ends a life with a fault drains at its teardown, so no run shows a process kill.

## 6. Play the sealed order

The sealed workload files `workload-ebs.json`, `workload-nvme.json` and `workload-hdd.json` hold five phases. This road plays
them on the product's owner in one boot, over one volume:

| Life | The owner starts | Phases |
| --- | --- | --- |
| 1 | fresh | `load`, `steady`, `saturation` |
| 2 | warm, behind the first one's clean stop | `restart` |
| 3 | cold | `refill` |

```sh
KESTRIKE_CELL_OWNER=product KESTRIKE_CELL_SINCE_TRIM_BYTES=<bytes> KESTRIKE_CELL_PLAYS=sealed:<gets> \
KESTRIKE_CELL_WORKLOAD=<the sealed workload file> KESTRIKE_CELL_TARGETS=<the sealed targets file> \
<the measure's variables> kestrike-measure kinds-measure
```

A volume of kind `ebs` runs under `measure`, as in section 3. `KESTRIKE_CELL_SEED` names one of the file's seeds.

`<gets>` is the count of gets a second that the saturation plans. State more than the workload's `rates.concurrency` can end:
a saturation that sends its whole plan ahead of its 60 s fails. A planned get takes 414 bytes of ordinary memory while the
phase runs and 136 behind it, so 40,000 a second take 1 GB.

Beside this word the run refuses `YOUNG_KEYS`, `ANSWERS`, `CHANGED_BYTE`, `OWNERS`, `PEER`, `WATCH`, `STEP`, `SENDS` and
`LOADS`. It compares every byte of every hit.

### What it prints

1. `cell-sealed {...}` ahead of the first life: the build, the digests of the workload, the tools, the targets and the value
   rules, the seeds, and the rule on void runs.
2. `cell-shipped {...}` for each life, as in section 4.
3. A last `cell-shipped {...}` whose `life` reads `the sealed order`. `measures` holds one entry for each id of the targets
   file: the judge's `value`, `low` and `high` with the instants it was taken from, or `absent` with its reason.

`cell-samples` in the state directory has the form of the measure's own samples file. `measure-judge samples` computes every
measure from it.

Read `failed` of the last record first. It opens with the name of the phase that fell short, and every measure is then absent.
The run also fails where an owner starts otherwise than the table says, where the cold owner holds or loads an object, where a
stop is unclean, and where the restart ends an hour or more behind the first fill, since a key lives one hour.

### How its load stands

| | The sealed order | The other roads |
| --- | --- | --- |
| Peer threads | one, which carries both sessions | one a session where two processors are free, else one |
| Sends | send `i` on session `i % 2`, or on the other one where that session has no place. Its first frame leaves ahead of the next send | each thread takes the sends of its own session |
| In flight | at most `rates.concurrency`, in every phase | every place that the owner's plan gives |
| A begin | in the tape's order, which the judge asks of a samples file | at the send's instant or at a free place |

The last record states these differences in `differs`.

### Instants

- `steady` counts from each request's instant on the tape. A miss is answered by a fill under the miss's own instant.
- `restart` and `refill` count from `command_us`. The cell reads it once the owner's memory stands, ahead of the owner's first
  act on the volume and on its records. `begin_us` is read ahead of that memory.
- `restart` sends its first get at the peer's READY, also while the owner's journal is still closed.
- `refill` starts cold because the cell clears the checkpoint's name from the shard record, by the product's own writer. The
  metadata units stay as they are: a blank root area makes an owner on `nvme` or `hdd` refuse its start.
