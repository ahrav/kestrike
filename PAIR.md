# The timed pair for the bucket peek

This branch is a tool for one measurement and is never merged. It holds the draft of the peek from the
bucket's pair (commits 18fa32757cad and 415e94ec2362 on `main` 78d549914caf) and, on top of it, one commit with the timed
pair: a research test target of the cache crate and its scripts under `pair/`. The pair runs one owner
and one client on one thread over the simulated link and disk, 600,000 added keys of 8,192 + 48 bytes,
and prints the owner's and the client's time in their polls for each GET.

## The two builds

- Head, the draft with the pair: this branch as it stands.
- Parent, `main` with the pair: in a second checkout of this branch, `git revert --no-commit 415e94ec2362 18fa32757cad`.
  The pair's commit touches no line of the draft's hunks, so the revert applies with no conflict.

Build each into the same output directory under its own name. `PAIR_OUT` is any directory with a few
gigabytes of room; a second build reuses the first build's dependencies.

    PAIR_OUT=<directory> bash pair/build.sh head
    PAIR_OUT=<directory> bash pair/build.sh parent      # in the reverted checkout

The build line inside `pair/build.sh`:

    cargo rustc --locked -p kestrike --test lean_pair --release -- \
      -C link-arg=pair/fake/fakelib.o -C link-arg=pair/fake/wrap.o -C link-arg=-Wl,--wrap=spdk_vtophys \
      -C link-arg=pair/fake/ena35lib.o -C link-arg=pair/fake/wrap35.o \
      -C link-arg=-Wl,--wrap=memfd_create -C link-arg=-Wl,--wrap=mmap64

with `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1`, `RUSTFLAGS="-C target-feature=+lse"` and
`KESTRIKE_MEASURE_INSTALL_RUN=shipped`. The four objects under `pair/fake/` are aarch64 builds of the
sources beside them (`gcc -O2 -fPIC -c`, `fake.c` with `-DFAKE_LIB`, `ena35lib.c` with
`-mcpu=neoverse-v2` and the `ena_defs` headers of DPDK 25.03's ena driver); they stand in for a
controller and a network function that older arms of the target reference and that no cell here uses.
The script also builds `chase` (`rustc -O pair/chase.rs`) and the preload `thp.so`
(`gcc -O2 -shared -fPIC -o thp.so pair/thp.c`).

## Huge pages

The test platform's heap answers the storage's huge-page advice with no call, so the huge-page rows run
under the preload: `LD_PRELOAD=$PAIR_OUT/bin/thp.so` advises `MADV_HUGEPAGE` on every mapping and
allocation of 2 MiB or more ahead of its first touch. The host's transparent huge pages stand at
`madvise` or `always`. Without the preload the rows are 4 KiB rows.

## The arm that turns the pool over

`AGE72=100` writes every key again once in place, in a fixed stride, ahead of the hits
(`crates/kestrike/src/net/owner_tests.rs`, `replace72`, called from `start_over`): 600,004 publications
through the fixture's `publish`, each with a fill service and four calls of `Storage::maintain`. On the
full pool, 600,004 keys on 600,008 slots, 16 keys then stand inside their placement window where
431,599 stood; each aged process prints the count as `COUNT72 state=put-replaced100 ... inside=`.
`SLOTS72=125` gives slots of 125 in a hundred of the keys (285,347 inside after the turnover).

## A cell, and the one command for series H

A cell is `SIZE.DRAW.ARRIVAL[.STATE]` (`pair/cell.sh`): `n600k` (full pool) or `n600kq` (slots of 125 in a
hundred); `twicehot` (each drawn key asked twice, the body from one object's media); `g1` (a lone GET)
or `g4` (a window of four GET frames in one datagram); no state (the pool filled once) or `aged`. The
states `tree`, `carried`, `agedtree` and `agedcarried` serve the hits from a pool that a warm load laid.

Series H, both builds side by side, one process at a time on one CPU, two passes of 20,000 GETs a
process, eight rounds, sixteen processes a round:

    PAIR_OUT=<directory> EXTRA="MAINTWORK64=0 LD_PRELOAD=<directory>/bin/thp.so" \
      bash pair/series.sh H 8 "parent head" 20000 "$(cat pair/cells-H.txt)"

The 4 KiB rows: the same line with `EXTRA="MAINTWORK64=0"` and another tag. `MAINTWORK64=0` leaves the
owner's maintenance call out, since a window of four takes five polls and the call would stand on one
ask; leave it away for the rows with the call. `CPU=<n>` picks the CPU (8 by default); `CPU + 1` must
exist. Run nothing else on the host: a build beside a series moves the rows.

## How a quiet round is told

`pair/series.sh` runs `chase` (a pointer chase over 4 MiB for 0.4 s on the series' CPU) before and behind
every round and writes `runs/<TAG>.r<round>.state`: `quiet` where both readings stand at 15,000,000 loads
or more, else `busy`. On the worker these rows were made on, a quiet reading stood at 21,000,000 to
23,000,000 and a busy one at 5,000,000 to 13,000,000. Busy rounds are left out of the tables.

## How the medians are read

    PAIR_OUT=<directory> bash pair/loss.sh H

prints for each executable and cell, over the passes of quiet rounds: the owner's polls in ns a GET at
a key's first ask (least, median, most), at its second ask, and their difference by pass, then the
client's medians. The first ask is a key whose lines are not near; the second ask of the same key
stands for lines that are near. A row marked `BADSTATUS` had a process that did not end with status 0
or a pass that did not serve every GET as a hit. Each process's own lines stand in `runs/<TAG>.<exe>.<cell>.<round>.log`:
`PAIRPROF70 ... owner0_ns_per_get= owner1_ns_per_get=` are the two asks, `PAIRPROF13 ... requests= hits=`
the pass.

## What the rows were on the switches

Made with research switches in place of the draft's code, on an aarch64 virtual machine (Neoverse V2),
huge pages, no maintenance call, first ask, median of 16 passes:

| pool | lone GET, without and with | window of four, without and with |
|---|---|---|
| full, aged | 5,246 and 4,949 | 4,104 and 3,965 |
| full, filled once | 5,041 and 4,936 | 3,993 and 3,980 |
| slots of 125 in a hundred, aged | 5,079 and 4,937 | 3,974 and 3,953 |
| slots of 125 in a hundred, filled once | 5,046 and 4,931 | 3,972 and 3,971 |

The draft differs from the lone switch in two things: it asks for the record's line for reading, and
only at a slot outside the key's window.

## The executable's own level: read this before a parent is held against a head

Two builds of one source can stand further apart than the gain. A first series of the draft's own
code on this pair (four quiet rounds, eight passes a cell, huge pages, no maintenance call) held the
parent and two builds of the head, the same commit built into two output directories:

| executable | lone GET, aged full pool: first, second ask | first less second | client, second ask |
|---|---|---|---|
| parent | 5,226 and 4,947 | 277 | 3,568 |
| head, first build | 5,165 and 5,174 | -10 | 3,700 |
| head, second build | 4,898 and 4,889 | 10 | 3,556 |

The two builds of the head stand 270 to 285 ns apart at the owner and 140 at the client, in both asks,
and the client's code is the same in every build. So:

- Read the gain inside one executable, as first ask less second ask by pass. The parent loses 277 ns
  on a key of the aged full pool whose lines are not near; the head loses 10. In a window of four the
  parent loses 172 and the head 37 to 56; on the pool filled once a lone GET loses 105 and 7.
- Hold a parent's row against a head's row only where their client rows agree, here within 20 ns: the
  second build's do (3,556 for 3,568), and its first asks then read 4,898 for 5,226 (lone, aged), 4,956
  for 5,132 (lone, filled once) and 4,000 for 4,147 (window, aged), with second asks 18 to 82 ns under
  the parent's. A build whose client rows stand off is built again into another output directory,
  and both builds are named in the result.
- The rows on research switches at the end of this file were made inside one executable for this
  reason.
