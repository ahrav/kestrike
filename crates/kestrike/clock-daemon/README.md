# The clock daemon's own build

A Kestrike reader on AArch64 trusts a clock reading only behind one audited executable of the bounded-clock
daemon. This directory holds what makes that executable and what runs and records it on a host:

- `patches/0001-one-ordered-writer-keeps-the-segment.patch`, one patch of five hunks in two files against
  `aws/clock-bound` at `75b754b234c7001021300a3ee10876e98cdfbc71` (release 2.0.3);
- the recipe under "The build" below, the commands that build the patched daemon as a static executable and
  print its SHA-256, and the tool `clock-daemon-build`, which runs them and refuses another executable;
- `kestrike-clock.service`, the unit that runs the daemon;
- `kestrike-clock-record.service`, the unit that records the running writer and asks until the record stands.

The patch leaves the repository when a release of the daemon carries its own fence and lock and that build
has been audited.

## Why the patch

The daemon rewrites its segment in place: a store of an odd generation, the 64-byte body, a store of an even
generation. The reader reads the header, the body and the header again, and accepts the body between two
equal even generations. The patch changes three things.

**The fence.** The daemon stores both generations with release ordering, which orders a store behind the
accesses ahead of it. Nothing orders the odd store ahead of the body's stores, so on AArch64 a body store
can reach another processor first, and a reader that sees one even generation twice can hold parts of two
updates. x86-64 keeps a processor's stores in order. The patch puts a release fence, `dmb ish` on AArch64,
behind the odd store. The fence orders the odd store ahead of every store of the body. A reader that loads
any store of a new body, and then loads the generation behind its own load barrier, sees the odd value or a
later one. An even generation at the opening read brings its whole body with it, by the store-release and
the reader's load barrier behind the opening header. So one even, nonzero generation read twice brackets
one whole publication. The reader's side of the argument stands in the module documentation of
`crates/kestrike/src/storage/portable/segment_v2.rs`.

**The lock.** The argument holds for one writer. Two processes of the ordered build break it: both load
generation 4, both store 5, one finishes and stores 6 while the other still stores its body, and a reader
sees 6, a mixed body and 6. The patch opens the segment's file without truncation and takes an exclusive
`flock` lock on it without waiting, ahead of the first read or write of the segment, and keeps the open
file in the writer's own structure until the process ends. A second instance of this build ends at its
start. The lock belongs to the open file, so it falls when the process ends, behind its last store.

**The path.** The segment stands at `/run/kestrike-clock/shm0`, a path of its own. The vendor's daemon
writes `/var/run/clockbound/shm0` and takes no lock, so no build of the vendor's opens this segment.

## The build

Build with the tool, from a checkout of this repository on an AArch64 Linux host with rustup, Rust 1.99.0
and its target `aarch64-unknown-linux-musl`: `bash scripts/tool.sh clock-daemon-build <dir>`, where `<dir>`
is a name that is free and whose whole path holds no white space. The tool makes the directory, runs the
commands of the recipe below in it and ends at the first that fails. It starts `git` without the variables
that name another repository (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR` and
`GIT_OBJECT_DIRECTORY`). It ends ahead of every fetch where the patch of this directory has another SHA-256
than the one the tool holds, and ahead of the patch and the build where the fetched commit has another tree.
It prints two lines on standard output: `built`, with the executable's SHA-256 and its path, and `table`,
with the SHA-256 of the entry of `AUDITED_WRITERS`. It exits 0 where the two are equal. Where they differ it
prints the `built` line alone on standard output, writes the `table` line to standard error and exits 1:
that executable is not the audited one, and it is not installed. The tool gives each `git` step
ten minutes and the build one hour. A SIGINT, SIGTERM or SIGHUP ends the step that runs, and the tool exits 1.
Behind every end but exit 0, see that no `cargo` of `<dir>` and no compiler it started still runs, and
remove `<dir>`: the tool ends the program it started and leaves the programs which that one started, and an
executable that was refused or not judged can stand at the path that a passing run names.

The recipe is the reference for what the tool runs, and a case holds the two to one another. It is the
commands below, typed in this order in one `bash` shell on an AArch64 Linux host with
rustup, Rust 1.99.0 and its target `aarch64-unknown-linux-musl`. `<patch>` is the path of the patch in this
directory and `<dir>` is a name that is free. Stop at the first command that fails.

```sh
patch=$(readlink -f <patch>); mkdir -- <dir>; cd <dir>; here=$PWD
commit=75b754b234c7001021300a3ee10876e98cdfbc71 tree=7184b75d617b3eedf9a40d804fe2a73bbaf0b25d
git init -q src && cd src && git fetch -q --depth 1 https://github.com/aws/clock-bound "$commit" && git checkout -q FETCH_HEAD
[ "$(git rev-parse HEAD^{tree})" = "$tree" ] || echo "another source tree" >&2
git apply "$patch"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" PATH="$HOME/.cargo/bin:$PATH" target=aarch64-unknown-linux-musl
export CARGO_HOME="$here/cargo" CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$here/target" CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export RUSTFLAGS="--remap-path-prefix=$here/src=/clock-bound --remap-path-prefix=$here/cargo=/cargo -C target-feature=+crt-static -C relocation-model=static"
cargo +1.99.0 build --locked --release --target $target -p clock-bound-d --bin clockbound
sha256sum "$here/target/$target/release/clockbound"
```

The commands fetch the daemon's source at the commit above and compare its tree with
`7184b75d617b3eedf9a40d804fe2a73bbaf0b25d`: where the fourth command prints `another source tree`, stop.
They apply the patch and run the `cargo` build
with the source and the registry directories mapped to fixed names, so the executable does not depend on
`<dir>`. The build needs network access to github.com and to the crates registry.

The executable is linked static: Rust's own linker `rust-lld`, the C library of the target
`aarch64-unknown-linux-musl`, `-C target-feature=+crt-static` and `-C relocation-model=static`. Its type is
`EXEC`, with no interpreter and no dynamic section. There is no loader, no `libc.so` and nothing that
`LD_PRELOAD` reaches, so the digest covers all code of the process. The executable takes nothing of the
host. The build needs the host's `cc` for build scripts and procedural macros, which run while it builds
and are no part of the executable.

The executable it gives: SHA-256 `1bfd26ab3d8e509336e78ceca26ac4d777a1183c36f4a05573a983e81795af4b`,
2,111,048 bytes. Five builds gave this one digest: three in three directories on two hosts, and two in two
directories on a third host. Each ran these commands from one shell file, which held them in this order with
these values and ended at the first failure. Every host ran Amazon Linux 2023 on AArch64
with Rust 1.99.0 from rustup; the third host's `cc` is GCC 11.5.0. Another digest names no audited
executable.

The table `AUDITED_WRITERS` in `crates/kestrike/src/storage/portable/clock_writer.rs` names the executables a
reader admits. It holds one entry, the executable above: its SHA-256, the release `2.0.3` and the commit
`75b754b234c7001021300a3ee10876e98cdfbc71` of the daemon's source. A reader on AArch64 trusts a reading
behind a record that names a living process of that executable, and behind no other. An entry is added in a
change of its own, behind the audit of the executable it names.

## What an audit reads

An audit reads the whole writer of one executable, in machine order, and confirms each item:

1. the store of the odd generation;
2. a barrier that orders that store ahead of every store of the body;
3. the body's stores;
4. the store of the even generation as a store-release;
5. no call and no non-temporal store between the odd store and the even one;
6. one thread that writes, in a program in which no call site starts a thread or a process or replaces its
   executable: a process that replaces its executable keeps its process id and its start time, which are
   what a record binds;
7. the first write of a fresh segment;
8. a restart over an earlier segment;
9. the generation's step past its last value;
10. the segment's layout;
11. what a reader sees that stalls for as long as the generation takes to come round;
12. an exclusive lock on the segment's file, taken without waiting ahead of the first read or write of the
    segment and held until the process ends;
13. an executable with no interpreter and no dynamic section, so that its digest covers all code of the
    process.

## The audit of this build

Two readers read the executable with the digest above, each from a disassembly of their own. A third
disassembly, on the third build host, shows the same instructions at the same addresses for the writer and
for the open, the lock, the first read, the wipe, the mapping and the version's store. The writer is
`ShmWriter::write` at `29afac`, 16 instructions, with two callers (`2969a0`, `297154`). It holds the only
two `stlrh` of the executable:

```text
29afac  ldr   x9, [x0, #0x18]        pointer: generation
29afb0  mov   w8, #0x2
29afb4  ldarh w10, [x9]              the generation now
29afb8  orr   w10, w10, #0x1         odd; an odd one stays as it is
29afbc  stlrh w10, [x9]              1. the odd generation
29afc0  add   w12, w10, #0x1
29afc4  dmb   ish                    2. the fence of the patch
29afc8  tst   w12, #0x10000
29afcc  ldp   q0, q1, [x1]
29afd0  ldr   x11, [x0, #0x20]       pointer: body
29afd4  csinc w8, w8, w10, ne        past the end: 2, and never 0
29afd8  stp   q0, q1, [x11]          3. body bytes 0 to 31
29afdc  ldp   q2, q0, [x1, #0x20]
29afe0  stp   q2, q0, [x11, #0x20]   3. body bytes 32 to 63
29afe4  stlrh w8, [x9]               4. the even generation, a store-release
29afe8  ret
```

| Item | Found |
|---|---|
| 1 to 5 | The odd store, `dmb ish`, two stores of 32 bytes each, the even store as `stlrh`. `dmb ish` orders every earlier access of the processor ahead of every later one. No call and no non-temporal store stands between the two generation stores. |
| 6 | The executable holds 101 `svc` instructions. No call site passes the number of `clone`, `clone3`, `execve` or `execveat`, and there is no `pthread_create`. |
| 7 | `ShmWriter::new` opens the file a second time with truncation (`29a7f0`) only where the segment is absent or unusable, and writes the magic, the size, version 0, generation 0 and 64 zero bytes by `write` calls; it then maps the file (`29a904`) and stores version 2 (`29a978`). A reader refuses a short read, generation 0 and version 0. |
| 8 | A usable segment is kept, and the new process goes on from the generation it finds. A process that ended in the middle of an update leaves an odd generation, which stays odd while the next update writes. A stop and a kill end the writer between two instructions, so what it leaves is a prefix of its stores. |
| 9 | From 65,535 the generation steps to 2, and never to 0. |
| 10 | `repr(C)`, little-endian: magic 8 bytes, size 4, version 2, generation 2 at offset 14, then the 64-byte body. The generation is one aligned half-word, which one store writes whole. |
| 11 | 32,767 even values at ten updates a second come round in about 55 minutes. A reader that stalls for a multiple of that time between its two header reads would accept a mixed body. The reader therefore accepts no body from a sample that took longer than one second, on AArch64 and on x86-64. |
| 12 | `ShmWriter::new` opens the file without truncation (`29a648`) and takes the lock without waiting (`29a674`), ahead of its first read (`29a6d0`), the wipe (`29a7f0` on), the mapping (`29a904`) and the version's store (`29a978`). Where the lock is refused, the code closes the file and returns, and the process ends. The descriptor stands in the writer's own structure. The lock belongs to the open file and falls when the process ends, behind its last store. |
| 13 | The type is `EXEC`, with no interpreter and no dynamic section. The process maps three files: the executable, the segment and `/dev/vmclock0`. |

Outside the audit: the values the daemon writes, a file that another program writes, and every other build.

A newer kernel may copy a header byte by byte, so a header read may take the generation's two bytes from
two stores. The generation steps from 65,535 to 2 and skips 0, so its low byte can repeat behind 127
updates. A sample whose body the reader accepts takes at most one second, in which the daemon updates about ten times, so the low byte
does not repeat inside a sample, and equal low
bytes in the two header reads come from one store. A reader that looks at the low byte alone accepts every
sample that the real reader accepts. For that reader herd7's `aarch64.cat` reads `Never` for a mixed body
with the fence, and `Sometimes` where the fence or either of the reader's two barriers is taken out. The
model holds one update between the two header reads; two updates or more inside one sample rest on the
argument above.

The tree holds the litmus tests of the reader that loads the generation in one access,
`verification/aarch64/litmus/K0-clock-writer-fenced.litmus` to `K7-clock-second-update-load-fence.litmus`.
`verification/aarch64/expected.json` states herd7's version, the digest of each file of the model and the
outcome of each test, and the `rc11` lane runs them. The tests of the reader that loads one byte are those of
K0 to K3 with each header load as `LDRB`, run with herd7's `-variant mixed`. They are not in the tree.

## The units

`kestrike-clock.service` runs the daemon as the user `chrony`. Ahead of each start it makes
`/dev/vmclock0` readable and withdraws the record of the process before, so a reader that still trusts
that process reads no record at its next sample; it removes whatever stands at the record's path, a
directory with its files included. It then removes a segment file whose size is not the segment's 80 bytes. The daemon
keeps a short file whose header is whole, as another program that cut the file leaves it, and maps the
file as it finds it: the unit would read active, the record would stand and every reading would read
`Missing`. A daemon that ended between its write of the header and its write of the body leaves a header
that the next daemon refuses. A whole file is kept, with its inode. Last, it asks chronyd for its own
reading of its configuration (`chronyd -p`) and starts the daemon only where the last `maxclockerror` line
that chronyd takes reads `maxclockerror 50` and chronyd takes no `refclock PHC` line. The last `maxslewrate` line must
read `maxslewrate 100`. Where that check fails, its sentence stands in the unit's journal, the unit fails and tries again each
second, no record stands and a reader trusts nothing. Not kept today: on AArch64 a reader can go on with a trusted
snapshot for less than 100 ms, with its checks. `chronyd -p` prints what chronyd's default files say, so the
check does not see a chronyd that was started with `-f` and another file, with `-x` or with directives on its command
line. Do not start chronyd so beside this daemon; step 5 below reads that command line.

The unit's runtime directory `/run/kestrike-clock` has the mode
0750 and the group `kestrike`, and is kept across restarts. Set `Group=` to the group that holds the users
of the owners' processes and nobody else: `flock` needs no right to write, so a directory that everyone may
enter would let any user hold the lock while the daemon is down and keep the daemon from starting.

The daemon's bound starts from chronyd's root dispersion, which grows at chronyd's `maxclockerror`: 1 ppm by
default, where the unit gives the daemon 50 ppm (`--max-drift-rate 50`). With chronyd at its default the
published bound is too narrow between two updates of chronyd, and a reader trusts an interval that may not
hold the time. The unit reads what chronyd takes from its files at a start. A running chronyd keeps the value it started with, so step 5
below restarts chronyd behind the line, and `RB-activation` step 12 reads that chronyd started behind the
file's last change. At 50 ppm half of a contract of 10 ms is filled in less than 100 s, so a host whose
chronyd polls more seldom reads trusted and too wide for a part of each interval: its fills store no
deadline, and a start waits. Each source that chronyd can select therefore has `maxpoll` 6 or less; the
network's own source at 169.254.169.123 polls at 4.

The limit on corrections, `maxslewrate 100`, serves the owners. An owner counts an object's life on the host's
steady clock, `CLOCK_MONOTONIC`. It relies on a bound that the clock contract states: that clock runs at most
200 ppm too slow or too fast, with every correction by the time service included (`rate_error_ppb` of `CLOCK` in
`crates/kestrike/src/host/plan.rs`). chronyd mostly corrects a wrong clock by letting it run slower or faster until
it is right, and the steady clock goes with it. chronyd's default limit for that is one twelfth, about 83,333 ppm.
Under that default, an object that lives while chronyd corrects a clock that ran ahead is served past its end, by up
to the amount that was corrected. With the line, the correction of an offset adds at most 100 ppm; step 10 below
names the other parts of the clock's error. With both lines in place an object can still be served past its end. An
owner that serves counts the end on the steady clock, rounds it down to a whole second and takes nothing off for that
clock's error; it takes the contract's bound off only in the deadline that it stores for a later start. Inside the
contract's bound `r`, an object with a life of `T` ends late by at most `T * r / (1 - r)`: about 17.3 s for a life of
a day, from the clock's rate alone. `chronyd -p` prints no default: where it prints no `maxslewrate` line, chronyd
runs at one twelfth, and the unit refuses its start.

The limit has a cost: a large error takes longer to correct. At 100 ppm an error of 1 ms takes at least 10 s and
an error of 1 s at least 10,000 s, close to three hours. The bound that the daemon publishes holds what is still
to be corrected. While that is more than 5 ms, a reading is wider than the 10 ms that the contract takes, so
fills store no deadline, and a start waits; where entries of its volume may carry a deadline, it is then held and is
started again until the error is small enough.

chronyd can also jump to the right time, at its first updates behind each start of its own (`makestep`). A jump
moves the system clock and leaves `CLOCK_MONOTONIC` alone, so no object that an owner is serving lives longer for it.
The `makestep` line of the distribution stands. Amazon Linux 2023 states `makestep 1.0 3` in `/etc/chrony.conf`:
chronyd jumps where one of its first three updates finds an error above 1 s. It corrects a smaller error, and every
error that it finds later, at the limit. So a host that starts with its clock wrong by just under 1 s can need close
to three hours before an owner's start gets past its wait. A jump back can lengthen the life of an entry whose
deadline is stored already, since an owner's next start counts the rest of it from the clock as it then reads.

These lines are a request to chronyd, and three things stay outside them. Root, or a second time service, can
turn the clock by hand. No code of the owner measures the rate of its clock. And chronyd's own estimate of that
rate can be wrong: while chronyd has no good one, as in the first updates of a chronyd with no drift file, the
steady clock can run further off than the contract allows, with both lines in place. The unit checks settings and no
estimate; the reads of steps 5 and 10 below are an operator's.

This unit serves hosts whose chronyd follows the network. chronyd takes the hardware clock of the network
card as free of error, and the daemon adds that clock's own error only where it is started with
`--phc-ref-id` and `--phc-interface`. A host whose chronyd follows the card's clock needs those two
arguments and a unit of its own, which this directory does not hold.

`kestrike-clock-record.service` makes the record. It is bound to the daemon's unit, starts behind it and
ends with it. It asks the inspector once a second until the record stands, writes the record under a new
name and renames it to `/run/kestrike-clock-writer`; where a directory stands at that path the rename fails
and the unit goes on asking. A record that cannot be made leaves the daemon
running: each start of the daemon resets chronyd's sources, for every user of the host's clock, so the
record's failure must not restart it.

An owner's unit waits for the record's file by a line of its own, and names neither unit of this directory
in its `After=`, `Wants=` or `Requires=`:

```
ExecStartPre=/bin/sh -c 'n=0; until [ -s /run/kestrike-clock-writer ] || [ "$$n" -ge 30 ]; do sleep 1; n=$$((n + 1)); done'
```

It starts once the record stands, or 30 s later without it; the record's unit goes on asking, and the owner's
reader admits the writer once the record stands. An order behind the record's unit gives no such bound: where
the daemon's own start is refused, its next start queues the record's unit again each second, and an owner's
start that was ordered behind it was still waiting after 45 s.

Measured on one AArch64 host with the daemon, both units and an owner's unit: the record stood about 1 s
behind a start of the daemon, and the status read synchronized 7.2 s behind it. Behind a SIGKILL of the daemon the record
stood in 1.3 s and the status read synchronized in 8.5 to 9 s. With the inspector taken away for 40 s the
daemon and chronyd went on, and the record stood 0.3 s behind the inspector's return. A unit with the line
above started in 0.01 s beside a record that stood, in 1.1 s where the daemon started in the same second, and
in 30.1 s both beside a daemon whose start is refused and beside one that ends each second. At a stop of the
daemon the record's unit ended with it. These are single runs on one host and bound no other host.

Do not run the vendor's daemon beside this one on a host. The two share no file, and they share chronyd:
each start of either resets chronyd's sources, and one restart behind such a start took 37 s to read
synchronized, past the 30 s of a start's wait. A host of an owner runs this daemon and no other.

## Laying the build on a host

On a host that runs the vendor's daemon, stop it first and keep it stopped:
`systemctl disable --now clockbound.service` and `systemctl mask clockbound.service`. The two daemons share
chronyd, and a Kestrike reader on AArch64 reads `/run/kestrike-clock/shm0` alone. Another program of the
host that reads the vendor's segment loses it with this stop. `systemctl is-enabled clockbound.service` then
prints `masked` and `systemctl is-active clockbound.service` prints `inactive`, the two reads of
"What second writer is left". Where the host holds no such unit file, both commands say so and there is
nothing to stop.

1. Build the executable with `bash scripts/tool.sh clock-daemon-build <dir>`, as "The build" states. The
   tool exits 0 where the executable's SHA-256 is the entry of `AUDITED_WRITERS`. Where it exits 1, the
   executable is another one or a step failed: do not install it.
2. Install it at `/usr/local/bin/kestrike-clockbound`, the path the unit's `ExecStart=` names.
3. Install `kestrike-inspect` at `/usr/local/bin/kestrike-inspect`, the path the record's unit names.
4. Make the group `kestrike`, or the group the deployment names in the unit's `Group=`, and put the users
   of the owners' processes in it and nobody else.
5. First add the line `maxslewrate 100` to `/etc/chrony.d/90-kestrike-clock.conf` and keep it there beside the next
   one: it is the limit on corrections that "The units" explains.
   Write the line `maxclockerror 50` to `/etc/chrony.d/90-kestrike-clock.conf` and run
   `systemctl restart chronyd`, ahead of the unit's first start: a running chronyd keeps the value it
   started with. The value equals the unit's `--max-drift-rate`. The directory `/etc/chrony.d` counts only
   where `/etc/chrony.conf` takes it: `chronyd -p` prints the configuration that chronyd takes, its last
   `maxclockerror` line reads `maxclockerror 50`, and its last `maxslewrate` line reads `maxslewrate 100`.
   The unit makes that read at its own start alone, and a daemon that runs stays up behind a chronyd that
   starts again with another configuration. So each later change of chronyd's configuration on a host whose
   daemon runs takes the read by hand, behind the change and ahead of chronyd's restart: the last
   `maxclockerror` line that `chronyd -p` prints reads `maxclockerror 50`, the last `maxslewrate` line reads
   `maxslewrate 100`, and it prints no line that opens with `refclock PHC`. Where it prints otherwise, correct
   the configuration ahead of the restart, or stop
   `kestrike-clock.service` ahead of it and start the unit behind a configuration that passes: a daemon left
   running beside such a chronyd publishes a bound that is too narrow, and a stopped one leaves each reader
   trusting nothing. For `maxslewrate` a stop of the daemon is not enough: an owner that serves counts its
   objects' lives on the same steady clock without the daemon, so correct that line ahead of chronyd's restart.
   The unit is bound to no stop and no restart of chronyd (`PartOf=`). Each start of the
   daemon withdraws the writer's record and resets chronyd's sources, so behind every restart of chronyd each
   owner of the host would read untrusted until the record stands again, its publications of that time would
   carry no expiry pair, and a start of a volume in that time is held; and a stop of chronyd would stop the
   daemon, which no start of chronyd brings back. Not kept today for the start of a volume: it is held for the clock
   only where entries of the volume may carry a deadline.
   Behind the restart, and behind each one that follows a change of chronyd's unit or of its options, read as root
   what chronyd was started with: first its process id, `systemctl show -p MainPID --value chronyd.service`, then
   `ps -ww -o args= -p <id>`. A `0`, an empty line or an error stops this step. The read passes only where the line is,
   whole and with nothing behind it, the one that the site expects: `/usr/sbin/chronyd -F 2` with the options that
   Amazon Linux 2023 sets. The expected line holds no `-f`, no directive and no `-x`, which leaves the clock
   uncorrected. On another line correct the unit or its options, run `systemctl daemon-reload` behind an edit of the
   unit's file, restart chronyd and read again. `systemctl show -p ExecStart chronyd.service` prints the word
   `$OPTIONS` and not its value.
6. Lay `kestrike-clock.service` and `kestrike-clock-record.service` in `/etc/systemd/system`, run
   `systemctl daemon-reload` and `systemctl enable --now kestrike-clock.service`. The daemon's unit pulls
   the record's unit in.
7. Put the `ExecStartPre=` line of "The units" in each owner's unit, which waits at most 30 s for the record,
   and name neither unit of this directory in its `After=`, `Wants=` or `Requires=`.
8. Read `/run/kestrike-clock-writer`: one line that names this boot, the daemon's process, its user, its
   start time, the segment file and the digest of step 1. Root owns the file, and root alone can write it.
   Where the clock is given to a container, bind the record's file read-only and the segment's directory
   `/run/kestrike-clock` read-only, and start the container behind the record's unit, and again behind each
   start of the daemon. A bind mount of a file keeps the file of an earlier start behind each rename and
   each removal: the record that a container holds is the one of its own start, and a segment file that
   the daemon's unit made anew is reached through the directory alone. A withdrawal of the record while the
   daemon lives therefore does not reach a container that holds the file: stop the container ahead of the
   withdrawal and start it behind the new record. The daemon's unit starts the daemon again by itself behind
   each end of it (`Restart=always`), with nobody's act. The container then still holds the record of the
   process before, its reader reads `unseen` and trusts nothing, and no unit of this directory starts the
   container again. A deployment that gives the clock to a container therefore starts the container again
   behind each start of `kestrike-clock.service`, by a rule of its own supervisor.
   `systemctl show -p ExecMainStartTimestamp kestrike-clock.service` prints the daemon's last start, and
   `cat /run/kestrike-clock-writer` on the host and in the container shows whether the two hold one record.
   A container whose user namespace maps the host's root or
   the daemon's user to another number reads a sound record as `record-refused:owner` or
   `record-refused:segment-owner`: its reader needs both numbers as the host holds them. The record's directory is `/run`, which holds the runtime
   files of every service of the host, so it is not mounted for the record.
9. Run `kestrike-inspect clock-probe` as the owner's user, as `RB-activation` step 12 states it. Read 3
   ends in `writer=admitted` behind a record that the reader took.

10. Ahead of the first start of an owner on this host, read `chronyc -n tracking` and `chronyc -n sources` twice, and
    see an update of chronyd come between the two reads. Make the first read behind the last of these events: a start
    of the daemon, which resets chronyd's sources, a restart of chronyd, a loss or change of the source, a loss of
    chronyd's drift file and a step of the clock. Ahead of the first read take the daemon's run by two commands:
    `systemctl show -p InvocationID --value kestrike-clock.service` has to print a word and no empty line, and
    `systemctl is-active kestrike-clock.service` has to print `active`. Write the word down, and beside it the start's
    time, which `systemctl show --timestamp=utc -p ExecMainStartTimestamp kestrike-clock.service` prints. The word is
    the sign and the time is not: each start of the daemon has a word of its own, and behind a clock that was turned
    back a later start can print the same second. The first read need not pass; write down its `Ref time (UTC)`. Then
    repeat both `chronyc` commands every few seconds until they show an update that came behind the first read:
    `Ref time (UTC)` is another one than in the first read, and `LastRx` of the source that `chronyc -n sources` marks
    with `*`, the time since that source's last good sample, has begun again and reads lower than at the reading
    before. This is the second read. It passes only where its `Skew` is below 30 ppm, its `Leap status` is `Normal`,
    its `Reference ID` and the `*` of `chronyc -n sources` name one and the same source, that source is an approved
    source of the network, one that the site's policy on leap seconds allows (`RB-activation` check 12.6), and behind
    it the two commands of the daemon's run print `active` and the same word as ahead of the first read. A local
    reference clock, which `chronyc -n sources` shows with `#`, can carry the `*` too and does not pass. Where the read
    does not pass, wait for the next update in the same way.
    Begin again with the first read behind each new one of these events, also where it comes between the two reads or
    between the second read and the start of the owner. Directly ahead of the owner's start run the two commands of the
    daemon's run once more: another word, an empty line or a unit that is not `active` begins the reads again, here and
    behind the second read. Where you cannot show that order, keep the owner's starts off.
    What counts is the order of your own acts. Compare no `Ref time (UTC)` with the time of an event: the host's clock
    can be wrong and can be stepped, so the later of two times does not show the later update. Behind a loss of the
    source chronyd goes on with its last update, and its fields can still read well.
    Each start of an owner waits until the read has passed. A supervisor starts an owner by itself at the host's boot,
    behind an end of the owner's process and, for a container, behind each start of the daemon (step 8): keep it off
    until then.
    `Skew` is chronyd's own estimate of its error in the clock's rate and no bound against true time; a chronyd that is
    not synchronised can print it as 0. A source that smears a leap second does not announce it as `Insert second` or
    `Delete second`. The `Reference ID` `7F7F0101` with no name is the host's own clock.
    Against the contract's 200 ppm stands a budget of four parts, by chronyd's own estimate: at most 100 for the
    correction of an offset, less than 30 for `Skew`, 50 for the clock's own drift between two updates, which
    `maxclockerror` assumes and does not enforce, and about 12 for a leap second smeared over 24 hours. The budget
    leaves out a source whose own rate is wrong. The evidence of the rate for `RB-activation` check 12.7 stays owed
    where neither it nor that check's alternative is there, the recorded decision to accept late service under a stated
    clock-fault budget; these reads replace neither.

The record binds a process by its start time, which the kernel prints in the time namespace of the process
that reads it. The inspector that writes the record and each reader that takes it run in the daemon's time
namespace, which `RB-activation` check 12.2 compares.

## What the reader says of the writer

On AArch64 the probe's read 3 ends in the member `writer`, which says what the probe's own reader found
behind its last sample. An owner's reader reads the same record and the same process.

Read before you act. The reads change nothing: `systemctl status` of the two units, the journal of the
record's unit, `ls -l` and `cat` of the record, `ls -l` of the segment, and the probe's first line, whose
word `time-ns` names its time namespace. Where the table of the reader's build holds no entry, every word
but `admitted` can stand and no restart admits a writer: the build with the entry is the remedy. Each act
of the third column changes the host. It is made under the deployment's change procedure, as the laying of
the build is, and no read-only step of a runbook makes one. A container that took the record through a bind
mount of the file holds the record of its own start. Behind each act of the third column that makes a record
anew, a restart of the record's unit or a start of the daemon's, start the container again, and read the word
inside the container: a probe on the host reads the host's record.

| Word | What stands | What to do |
|---|---|---|
| `admitted` | A record names a living process whose digest is an entry of the table. | Nothing. |
| `no-record` | No file stands at `/run/kestrike-clock-writer`. | Read `systemctl status kestrike-clock.service`. Where it reads `inactive`, the daemon is stopped and the record's unit ended with it: start the daemon's unit when the daemon is meant to run, which starts the record's unit too, and run no restart of the record's unit, which is bound to the daemon's (`BindsTo=`) and would start it. Where a check ahead of its start failed, its journal names it, and the device is read first, `ls -l /dev/vmclock0`. Where no file stands there, no act of this row ends the unit's tries, and the case goes to the escalation of the runbook that opened this page. Where the file stands, correct chronyd's configuration and restart chronyd; the unit tries again each second. Where no check failed, read `systemctl status kestrike-clock-record.service` and its journal for the inspector's sentence, which "A record that cannot be made" reads. While the record's unit is starting it asks again once a second. Where the record was removed behind a start that made it, the unit reads `active (exited)` and asks no more: run `systemctl restart kestrike-clock-record.service`. |
| `record-refused:owner` | The record is no regular file, root does not own it, or its group or others can write it. | Remove the file and restart the record's unit, which leaves the daemon and chronyd as they are. |
| `record-refused:malformed` | The file is not the one line the inspector prints. | The same. |
| `record-refused:boot` | The record is of another boot, or the reader reads no boot id. | Restart the record's unit. An owner whose unit hides `/proc/sys` (`ProcSubset=pid` among the settings that do) reads no boot id and reads this word behind every record: the act is that unit's, which lets the owner read `/proc/sys/kernel/random/boot_id`, and a new record changes nothing. |
| `record-refused:segment` | The record names another file than the one at the reader's segment path, or the reader holds no segment: the path names no file, the reader's user may not open it, or the reader was given another path or an opened file. | Give the reader the daemon's segment path. The directory `/run/kestrike-clock` admits the daemon's user and the group of the unit's `Group=` alone: put the owner's user in that group (step 4), which the owner's process takes at its next start. An owner opens its path again at its next admission, at most once in 100 ms, so a segment file made anew needs no restart of the owner. The probe reads the files it opened once: run it again. Where the path names another file than the one the running daemon holds, as behind a removal of the file under a living daemon, restart the daemon's unit: the daemon writes the file it mapped and opens the path at its start alone. |
| `record-refused:segment-owner` | The segment file does not belong to the daemon's user, or its group or others can write it. | Stop the daemon's unit, remove the segment file and start the unit, which makes the file anew. An owner and a mode set back leave in place each descriptor and each mapping that another process took while the file admitted it. |
| `record-refused:process` | Another process holds the recorded process id, or the reader runs in another time namespace than the inspector that wrote the record, or in another PID namespace, where the recorded number names another process. | Restart the record's unit; run the reader in the daemon's time namespace and where the recorded number names the daemon's process. |
| `unseen` | The record stands and no living process answers under its process id: the daemon ended before this reader looked, the reader cannot see it (`hidepid`, `ProtectProc=`, another PID namespace), or the reader holds the record of an earlier start, as a container does that took the record's file through a bind mount and was not started again behind the daemon's start. | Start the daemon's unit; or run the reader where it sees the daemon's process; or start the container again. |
| `unaudited` | The recorded process lives and its digest is no entry of the table. | Put the audited build in place and restart the daemon's unit. |
| `gone` | The process this reader had admitted ended. | Start the daemon's unit. A reader reads the record again 100 ms later. |

The inspector prints a record only for a process that maps the segment file shared and writable and holds
the exclusive `flock` lock on that same file. It reads the lock in the process's own `fdinfo` files, where
the kernel prints each lock that a descriptor's open file holds, and it reads the files of no other
process. The lock counts on a whole line of the kernel's form for an exclusive `flock` over the whole file,
in the `fdinfo` of a descriptor whose `fd` entry names the segment's file, and the inspector reads it once
more behind the executable's digest, beside the process's start time and its mapping. It opens the segment's
path without following a link, so a link there gives no record. So no other process and no mount of the host slows or refuses a record. A reader reads no lock: a
living process of the audited build holds it for its whole life.

An owner's reader opens its segment path again at each admission and takes the file the path names when
it is another than the one it holds, and it opens the marker device then when it holds none. The new file
is judged by its own status behind the open, against the record read in the same admission. The exchange
happens only while no process is admitted, so a sample that spans it stays untrusted. A marker device that
no owner's user can read while a process is admitted stays absent for that admission: restart the daemon's
unit, whose start makes the device readable and ends the admission.

## A record that cannot be made

The record's unit asks the inspector once a second and starts again every 30 s, so a record that can be made
stands with nobody's act. Where none stands a minute behind the daemon's start, read in this order. The reads
change nothing.

1. `systemctl status kestrike-clock.service`. Where the unit is not `active (running)`, the record's unit
   has no process to ask about: the daemon's journal names the check that refused its start, or the daemon's
   own failure.
2. `journalctl -u kestrike-clock-record.service -n 20`. The inspector's sentence stands there once for each
   time it was asked, behind the words `kestrike-inspect: clock-writer:`. The table below reads it.
3. Where the journal holds no sentence of the inspector and the unit fails at its start,
   `/usr/local/bin/kestrike-inspect` is missing or does not run: step 3 of "Laying the build on a host".

| The sentence holds | What stands | What to do |
|---|---|---|
| `holds no exclusive lock on the segment file it maps` | The process maps the segment and holds no exclusive `flock` on it through a descriptor of that file. A process of the audited build holds one for its whole life, so this is another executable. | Put the audited build in place, steps 1 and 2 of "Laying the build on a host", and restart the daemon's unit. |
| `maps no shared writable mapping of the segment` | The file at `/run/kestrike-clock/shm0` is another than the one the daemon mapped, as behind a removal of the file under a living daemon, or the daemon writes another path. | Restart the daemon's unit, which opens the path at its start. Where the sentence stands again, the executable is not the audited build. |
| `the segment` and `is not read` | No regular file stands at the segment's path: the daemon made none, or a link or an entry of another kind stands there. The inspector follows no link at that path. | Read `ls -l /run/kestrike-clock`. Remove a link or another entry at `shm0` and restart the daemon's unit, which makes the file. |
| `--pid needs a process id above zero`, `is not opened`, `stat is not read` or `has ended` | No living process answers as the main process of the daemon's unit. | The first read of this list. |
| `changed while the executable was read` | The daemon started again, or the file at the segment's path changed, while the inspector read the executable. | Nothing: the unit asks again. Where it stands at every asking, the daemon does not stay up: the first read of this list. |
| another sentence that holds `is not read`, `are not read`, `states no effective user`, `the boot id has another form` or `does not read back as written` | The inspector could not read a file of the process or the kernel's boot id. It reads them as root, through `/proc`. | Run the record's unit as it is shipped, with no drop-in that changes its user or its view of `/proc`. |

Until the record stands, a reader on AArch64 trusts no reading: a start of a volume whose entries carry a
deadline is held, and its state is kept.

## What second writer is left

The reader assumes that the recorded process is the segment's only writer. The lock keeps every second
process of this build out, whoever starts it. The segment file's owner and mode admit the daemon's user
alone, which the reader checks at each sample, and the directory admits that user and the owners' group.

What is left is a program that is no daemon of this build and that root or the user `chrony` lets write
into the directory. The inspector looks at the recorded process alone, so such a writer that already
stands when the record is made is not refused. The likely act is a link from the vendor's path to this
one, `/var/run/clockbound/shm0` to `/run/kestrike-clock/shm0`, so that one daemon feeds both readers. Do
not make it: the vendor's build takes no lock and does not order the odd store ahead of the body, and two writers of one segment can leave
a mixed body between two equal generations, which no reader sees.

So the reader rests on two premises that no check of the repository holds, and a deployment keeps both:

- no program that is no daemon of this build writes to the segment's file;
- the daemon of this build is started by its unit alone. The daemon opens the segment's path a second time
  behind its lock, so a start outside the unit, or a path that changes between the two opens, can map
  another file than the one it locked. The inspector refuses a process whose mapped file is not the one it
  locked.

Each premise, and the rule that the vendor's daemon does not run beside this one, has a read on the host.
`RB-activation` check 12.12 records what each prints:

- `lsof /run/kestrike-clock/shm0`, run as root, lists each process that holds the segment's file open or
  mapped. The daemon's process, the main one of `kestrike-clock.service`, is the only one whose descriptor
  admits writing (`u` or `w` behind its number) or that maps the file (`mem`); a reader's descriptor reads
  `r`.
- `systemctl show -p ExecStart,DropInPaths kestrike-clock.service` prints the `ExecStart` of the shipped
  unit and an empty `DropInPaths`.
- `systemctl is-enabled clockbound.service` prints `disabled` or `masked`, or reports that it finds no such
  unit file where the vendor's package is not laid on the host, and
  `systemctl is-active clockbound.service` prints `inactive`.

## A daemon replaced in service

A daemon that ends, or that is replaced by a build outside the table, turns each owner's readings untrusted
while the owner still serves. The owner's reader looks at the recorded process at each sample, and it takes
a new sample at the first reading that falls 100 ms or more behind the look that opened the sample it holds.
That sample finds the process ended, drops the snapshot and reads untrusted, with `UnorderedWriter` where
every other check passes. The readings stay untrusted until a record of an admitted build stands and that
process has written an update behind its admission. Publications in that time carry no expiry pair. Nothing
is deleted.

A start through `SegmentV2::open_waiting` waits for its first trusted reading inside its clock contract's width, for at most the bound its caller hands it and
only while the daemon shows that it lives. The soak's start hands `START_WAIT`, so it waits for at most 30 s. The wait ends once a second has passed in which the segment was
not written or in which, on AArch64, no admitted process stood. A daemon that is
stopped and whose file still stands therefore costs a start about one second, and where no record could be
made, the 30 s that an owner's unit waits for the record's unit have no second 30 s behind them. Where the
segment did not open,
where its layout is another, where disruption support is off, where the table is empty or a living daemon
stands outside it, the start goes on at once; on x86-64, where the reader opens no path again, it also goes
on at once where the marker device did not open, and, where the segment's file stands on another file system than a tmpfs, at the first reading whose cause is `UnorderedWriter`. The soak's start ends its wait at a SIGTERM as well.

In this tree the soak's start is the one start that opens its reader this way (`soak/bound.rs`). The check
that an owner runs before a planned restart, where its duties hold the composition of its next start
(`Composes`, module `host::duties`), takes that start to open its reader this way as well, with the segment
path, marker path, attempt count, bracket limit and
bound that the composer gave its `StartClock`, and with the scale and the maximum uncertainty of the next
clock contract, which that `StartClock` takes as its scale and its width: the check
waits through this wait and judges by it. Whether a start does so is its composer's to hold. A start that opens its reader through `SegmentV2::open`
makes no wait, so that check's answer does not hold for it.

A start that held for the clock is started again. An owner whose warm load is refused for the clock ends
`Held` and ends its process, and the supervisor's rule of `RB-activation` step 1 starts it again behind its
backoff. A clock that synchronizes late is met this way with nobody's act: each start waits at most its bound,
30 s in the soak's start,
holds and ends, and the start that reads a trusted clock opens warm. A unit that starts an owner therefore
restarts it on that end.

Where the record cannot be made, or an owner's build with an empty table is rolled back to, each AArch64
volume whose entries carry a deadline is held at its next start, with the clock named as the cause and its
state kept. Nothing is deleted. The way back from such a rollback is the build whose table holds the entry.
The way back from a record that cannot be made is its cause, which "A record that cannot be made" reads: a
restart of the record's unit asks the inspector the same question and changes nothing while the cause stands.

Put the audited build back ahead of the owner's next start. An owner that starts while the daemon's build is
outside the table reads the clock untrusted, and a warm load that needs the clock is refused with the clock
named as its cause, as `RB-route-recovery` states under "A warm load refused `unrestorable`", until the
audited build stands again.
