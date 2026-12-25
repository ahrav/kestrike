# The clock daemon's ordered build

A Kestrike reader on AArch64 trusts a clock reading only behind one audited executable of the bounded-clock
daemon. This directory holds what makes that executable and what records it on a host:

- `patches/0001-order-the-odd-generation-ahead-of-the-body.patch`, one patch of one line of code against
  `aws/clock-bound` at `75b754b234c7001021300a3ee10876e98cdfbc71` (release 2.0.3);
- `build.sh`, the recipe that builds the patched daemon and prints the executable's SHA-256;
- `clock-writer-record.conf`, a drop-in of the daemon's unit that records the running writer behind each start.

The patch leaves the repository when a release of the daemon carries its own fence and that build has been audited.

## Why the patch

The daemon rewrites its segment in place: a store of an odd generation, the 64-byte body, a store of an even
generation. The reader reads the header, the body and the header again, and accepts the body between two
equal even generations. The daemon stores both generations with release ordering, which orders a store behind
the accesses ahead of it. Nothing orders the odd store ahead of the body's stores, so on AArch64 a body store
can reach another processor first, and a reader that sees one even generation twice can hold parts of two
updates. x86-64 keeps a processor's stores in order.

The patch puts a release fence, `dmb ish` on AArch64, behind the odd store. The fence orders the odd store
ahead of every store of the body. A reader that loads any store of a new body, and then loads the generation
behind its own load barrier, sees the odd value or a later one. An even generation at the opening read brings
its whole body with it, by the store-release and the reader's load barrier behind the opening header. So one
even, nonzero generation read twice brackets one whole publication. The reader's side of the argument stands
in the module documentation of `crates/kestrike/src/storage/portable/segment_v2.rs`.

## The build

```sh
bash crates/kestrike/clock-daemon/build.sh \
  crates/kestrike/clock-daemon/patches/0001-order-the-odd-generation-ahead-of-the-body.patch <dir>
```

`<dir>` is a name that is free. The recipe fetches the daemon's source at the commit above, checks its tree
(`7184b75d617b3eedf9a40d804fe2a73bbaf0b25d`), applies the patch and runs
`cargo +1.99.0 build --locked --release --target aarch64-unknown-linux-gnu -p clock-bound-d --bin clockbound`
with the source and the registry directories mapped to fixed names, so the executable does not depend on
`<dir>`.

The executable it gives: SHA-256 `3833149cd3c218ab343adfa8c2c942a22690153d7fa0d399d06ffe15ee948dbd`,
1,975,456 bytes. Six builds gave this one digest: four in four directories on two hosts, and two on a third
host, the second of them by `build.sh` as it stands here. All three hosts have one and the same compiler and
linker packages: Rust 1.99.0, GCC 11.5.0-5 and GNU ld 2.41-50 on Amazon Linux 2023. The digest under another
linker is unknown, so another digest on another toolchain is no fault of the recipe and names no audited
executable either.

The table `AUDITED_WRITERS` in `crates/kestrike/src/storage/portable/clock_writer.rs` names the executables a
reader admits. It holds no entry at this revision, so no executable is admitted and every AArch64 reading is
untrusted. An entry is added in a change of its own, behind the audit of the executable it names.

## What an audit reads

An audit reads the whole writer of one executable, in machine order, and confirms each item:

1. the store of the odd generation;
2. a barrier that orders that store ahead of every store of the body;
3. the body's stores;
4. the store of the even generation as a store-release;
5. no call and no non-temporal store between the odd store and the even one;
6. one thread that writes, in a program that imports no call that starts a thread or a process or replaces
   its executable: a process that replaces its executable keeps its process id and its start time, which are
   what a record binds;
7. the first write of a fresh segment;
8. a restart over an earlier segment;
9. the generation's step past its last value;
10. the segment's layout;
11. what a reader sees that stalls for as long as the generation takes to come round.

## The audit of this build

The writer is `ShmWriter::write`, 16 instructions, with two callers. It holds the only two `stlrh` of the
executable. This listing is the disassembly of the executable with the digest above:

```text
ldr   x9, [x0, #0x18]        pointer: generation
mov   w8, #0x2
ldarh w10, [x9]              the generation now
orr   w10, w10, #0x1         odd; an odd one stays as it is
stlrh w10, [x9]              1. the odd generation
add   w12, w10, #0x1
dmb   ish                    2. the fence of the patch
tst   w12, #0x10000
ldp   q0, q1, [x1]
ldr   x11, [x0, #0x20]       pointer: body
csinc w8, w8, w10, ne        past the end: 2, and never 0
stp   q0, q1, [x11]          3. body bytes 0 to 31
ldp   q2, q0, [x1, #0x20]
stp   q2, q0, [x11, #0x20]   3. body bytes 32 to 63
stlrh w8, [x9]               4. the even generation, a store-release
ret
```

| Item | Found |
|---|---|
| 1 to 5 | The odd store, `dmb ish`, two stores of the body, the even store as `stlrh`. `dmb ish` orders every earlier access of the processor ahead of every later one. No call and no non-temporal store stands between the two generation stores. |
| 6 | The executable imports no `pthread_create`, `fork`, `vfork`, `clone`, `posix_spawn`, `system` or `exec` function. It imports `syscall`, whose 33 call sites, 26 calls and 7 tail calls, pass the numbers of `futex`, `getrandom`, `statx` and `gettid`. The handler of `SIGUSR1` and `SIGUSR2` runs on the writing thread, writes a log line and sets a flag. |
| 7 | `wipe` truncates the file and writes the magic, the size, version 0, generation 0 and 64 zero bytes by `write` calls; `new` maps the file and stores version 2. A reader refuses a short read, generation 0 and version 0. |
| 8 | A usable segment is kept, and the new process goes on from the generation it finds. A process that ended in the middle of an update leaves an odd generation, which stays odd while the next update writes. A stop and a kill end the writer between two instructions, so what it leaves is a prefix of its stores. |
| 9 | From 65,535 the generation steps to 2, and never to 0. |
| 10 | `repr(C)`, little-endian: magic 8 bytes, size 4, version 2, generation 2 at offset 14, then the 64-byte body. The generation is one aligned half-word, which one store writes whole. |
| 11 | 32,767 even values at ten updates a second come round in about 55 minutes. A reader that stalls for a multiple of that time between its two header reads would accept a mixed body. On AArch64 the reader therefore fails a sample that took longer than one second; on x86-64 it assumes that no stall between the two header reads lasts that long, as its module documentation states. |

Outside the audit: the values the daemon writes, a file that another program writes, and every other build.

## Laying the build on a host

The daemon's own guide installs the vendor's executable at `/usr/local/bin/clockbound` and starts it from the
unit `clockbound.service` as the user `chrony`. An AArch64 host of a deployment enabled for warm recovery
takes this build in the vendor's place:

1. Build the executable with `build.sh` and compare the digest it prints with the entry of
   `AUDITED_WRITERS`. Another digest is another executable: do not install it.
2. Install it at the path the unit's `ExecStart=` names, `/usr/local/bin/clockbound` in the daemon's guide.
3. Install `kestrike-inspect` at `/usr/local/bin/kestrike-inspect`, the path the drop-in names, or change
   the drop-in to the host's path.
4. Lay `clock-writer-record.conf` at `/etc/systemd/system/clockbound.service.d/clock-writer-record.conf`,
   run `systemctl daemon-reload` and restart the daemon. Ahead of each start the drop-in removes the record
   of the process before; behind it the inspector writes the new one, under a limit of 30 s. The unit
   reads `activating` while its
   `ExecStartPost` runs, so `systemctl start clockbound` returns once the record stands or the inspector's
   10 s have passed, and an owner's unit ordered `After=clockbound.service` starts behind the record.
   The daemon's unit keeps the segment file across its restarts with `RuntimeDirectoryPreserve=yes`, as
   the daemon's guide has it: a reader holds the file it opened for its life.
   Where the record is given to a container, mount its directory: a bind mount of the file keeps the
   file of an earlier start behind each rename.
5. Read `/run/kestrike-clock-writer`: one line that names this boot, the daemon's process, its user, its
   start time, the segment file and the digest of step 1. Root owns the file, and root alone can write it.
6. Run `kestrike-inspect clock-probe` as the owner's user, as `RB-activation` step 12 states it. Read 3
   ends in `writer=admitted` behind a record that the reader took.

The record binds a process by its start time, which the kernel prints in the time namespace of the process
that reads it. The inspector that writes the record and each reader that takes it run in the daemon's time
namespace, which `RB-activation` check 12.2 compares. The digest covers the executable alone: the C library,
the loader and a library that `LD_PRELOAD` names are outside it, and the unit of the daemon's guide sets no such variable.

## What the reader says of the writer

On AArch64 the probe's read 3 ends in the member `writer`, which says what the probe's own reader found
behind its last sample. An owner's reader reads the same record and the same process.

| Word | What stands | What to do |
|---|---|---|
| `admitted` | A record names a living process whose digest is an entry of the table. | Nothing. |
| `no-record` | No file stands at `/run/kestrike-clock-writer`. | Lay the drop-in and restart the daemon. Without the record each start of an owner through `SegmentV2::open_waiting` waits its whole bound, 30 s in the soak's start. |
| `record-refused:owner` | The record is no regular file, root does not own it, or its group or others can write it. | Remove the file and restart the daemon under the drop-in. |
| `record-refused:malformed` | The file is not the one line the inspector prints. | The same. |
| `record-refused:boot` | The record is of another boot. | Restart the daemon under the drop-in. |
| `record-refused:segment` | The record names another file than the segment the reader opened, or the reader opened none: the reader was given another path, or the segment file was made anew behind the reader's open. | Give the reader the daemon's segment path. Where the file was made anew, restart the owner: a reader holds the file it opened for its life. |
| `record-refused:segment-owner` | The segment file does not belong to the daemon's user, or its group or others can write it. | Restore the file's owner and mode `0644` and restart the daemon. |
| `record-refused:process` | Another process holds the recorded process id, or the reader runs in another time namespace than the inspector that wrote the record. | Restart the daemon under the drop-in; run the reader in the daemon's time namespace. |
| `unseen` | The record stands and no living process answers under its process id: the daemon ended before this reader looked, the daemon runs and its last start left no new record, or the reader cannot see it (`hidepid`, `ProtectProc=`, another PID namespace). | Start the daemon; where it runs, read the unit's journal for the inspector's sentence; or run the reader where it sees the daemon's process. |
| `unaudited` | The recorded process lives and its digest is no entry of the table. | Put the audited build in place and restart the daemon. |
| `gone` | The process this reader had admitted ended. | Start the daemon. A reader reads the record again 100 ms later. |

The reader assumes that the recorded process is the segment's only writer. Four facts support that, and one
reader of each: the inspector prints no record where another process maps the file shared and writable or
holds a descriptor of it open for writing (the inspector, at each start); the daemon's unit starts one
process (the operator, in the unit); the drop-in removes the record ahead of each start, so no process
that the unit starts writes while a reader still trusts the process before it, also where systemd gave up
on a process that would not end (the reader, at each sample, by the record's file); and the segment file's
owner and mode admit the daemon's user alone (the reader, at each sample).

What is left is a second daemon that a person starts by hand. The daemon's own guide prints that act:
`sudo -u chrony /usr/local/bin/clockbound --max-drift-rate 50`. Do not run it, or any second copy of the
daemon, on a host that runs an owner: two writers of one segment can leave a mixed body between two equal
generations, with the ordered build as with any other, and no reader sees it.

## A daemon replaced in service

A daemon that ends, or that is replaced by a build outside the table, turns each owner's readings untrusted
while the owner still serves: within 100 ms the owner's reader finds the recorded process ended, drops the
snapshot it holds and reads `UnorderedWriter` until a record of an admitted build stands and that process
writes its first update. Publications in that time carry no expiry pair. Nothing is deleted.

Put the audited build back ahead of the owner's next start. An owner that starts while the daemon's build is
outside the table reads the clock untrusted, and a warm load that needs the clock is refused with the clock
named as its cause, as `RB-route-recovery` states under "A warm load refused `unrestorable`", until the
audited build stands again.
