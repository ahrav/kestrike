# Kestrike

<img src="docs/assets/kestrike-logo.svg" alt="Kestrike mascot: a kestrel in flight carrying a cache" width="360">

Kestrike is a hardware-oriented cache that stores objects on a block device.

## Documents

| To | Read |
| --- | --- |
| change code or run the checks | [AGENTS.md](AGENTS.md), which names the guide under [docs/agents/](docs/agents/) for each kind of work |
| review a change | [REVIEW.md](REVIEW.md) |
| learn what a write keeps across a crash, a host loss and a handoff, and which storage assumptions that rests on | [docs/durability-guarantees.md](docs/durability-guarantees.md) and [docs/storage-assumptions.md](docs/storage-assumptions.md) |
| operate a host | [docs/runbooks/failover/README.md](docs/runbooks/failover/README.md) |
| learn why a rule or a design stands | [docs/DECISIONS.md](docs/DECISIONS.md) |
| report a vulnerability | [SECURITY.md](SECURITY.md) |
| link the hosted client into a service | [docs/agents/hosted-client.md](docs/agents/hosted-client.md), which states what a service may rely on |

The comment at the head of each program's source file states what the program
takes. `crates/kestrike/src/bin/` holds the files of `kestrike-bind`,
`kestrike-client`, `kestrike-inspect`, `kestrike-record`, `kestrike-soak` and
`kestrike-measure`, and `crates/kestrike-aws/src/bin/kestrike-owner/main.rs`
is the file of `kestrike-owner`. Of these programs, `kestrike-bind` and
`kestrike-record` answer `--help`, with the text of
`crates/kestrike/help/kestrike-bind.md` and of
`crates/kestrike/help/kestrike-record.txt`.
Run with `--help` as its only argument, each of the others prints one line or
its usage and exits 2; `kestrike-soak` does so while its variables are unset.
It reads environment variables and no argument, so `--help` does not stop a
run whose variables are set. The header
`crates/kestrike-c/include/kestrike.h` states the C interface's calls, and
[docs/agents/c-interface.md](docs/agents/c-interface.md) states what else a
caller relies on.

## Build

A build needs Linux on x86-64 or AArch64 and, on the host:

- `rustup` with the toolchain that `STABLE` of
  `.github/workflows/agent-checks.yml` names, as rustup's default or selected
  through `RUSTUP_TOOLCHAIN`. The commands below name no toolchain.
- The pinned SPDK install with its bundled DPDK, which
  `crates/spdk-sys/src/lib.rs` states under "Prerequisite install". The build
  reads it at `/usr/local`. For an install at another prefix, set
  `SPDK_PKG_CONFIG_PATH` to its `lib/pkgconfig`. A build without the install
  stops at `spdk-sys` and names the prerequisite.
- `cc`, `pkg-config`, and `ar` and `nm` of GNU binutils, which the build
  script of `spdk-sys` starts, along with Bash and the standard utilities of a
  base system.
- The system libraries that the install's pkg-config metadata names, `libnuma`
  and `libuuid` among them, with their development files: the link takes them
  from the host, and a host that built the install holds them.

`crates/spdk-sys/native/install.sh build PREFIX` makes that install: it clones
SPDK and builds it, and it starts through `scripts/tool.sh`, which needs Bash
4.4 or later. Before the command, the host needs the programs and libraries
SPDK's own build needs, which `scripts/pkgdep.sh` of an SPDK tree at the pinned
tag installs. One of them is the Python module `elftools` (the package
`pyelftools`): without it the command ends in a Python traceback that names the
module. Run the command as the user who owns the checkout. `PREFIX` is an
absolute path to an empty directory that this user owns, or to an absent name
in a directory that this user owns;
[docs/agents/tools.md](docs/agents/tools.md#the-tool-native-install) states
the whole rule of `PREFIX`. A build accepts an install only where a record
under `crates/spdk-sys/src/generated/installs/` holds the install's target and
compile flags, which name its core, and the digest of its headers. Where such
a record stands, the command ends by recording the install's lineage in it, a
tracked file; where none does, the command exits 1 at that last step with the
install already under `PREFIX`.

```sh
cargo build --locked --release -p kestrike-c           # target/release/libkestrike_c.so
cargo build --locked --release -p kestrike --bins      # target/release/kestrike-bind, kestrike-client, kestrike-inspect, kestrike-record, kestrike-soak
cargo build --locked --release -p kestrike-aws --bins  # target/release/kestrike-owner
```

Build the C library with its own command, the first above, as
`crates/kestrike-c/src/lib.rs` says: a build of the whole workspace can give
another artifact. `kestrike-measure` is built only with the feature `measure`,
so none of the commands above builds it; the command below does. Run with no
subcommand, it names its subcommands.

```sh
cargo build --locked --release -p kestrike --features measure --bin kestrike-measure  # target/release/kestrike-measure
```

This command leaves the five programs of the second command as that command
built them.

## A first result without a device

`kestrike_version`, a call of the C library, returns the generation of the
library's ABI. Save this program as `first.c` in the repository's root. It
includes the library's header:

```c
#include <stdio.h>

#include <kestrike.h>

int main(void) {
    printf("kestrike_version() = %u\n", (unsigned)kestrike_version());
    return 0;
}
```

Compile and run it there:

```sh
cc first.c -o first -I crates/kestrike-c/include -L target/release -Wl,-rpath,'$ORIGIN/target/release' -lkestrike_c
./first    # kestrike_version() = 1
```

`kestrike-client check --state DIR` reads the `end` record of a client's state
directory and prints one `RESULT` line. `DIR` is an absolute path to a
directory that exists. The calling user owns `DIR`, root or the calling user
owns each directory above it, none of them is writable by its group or by
others, and each stands on a local file system type, which
`crates/kestrike/src/bind/local_fs.rs` lists. For a new directory with mode
0700 that the calling user owns, on a host whose free hugepage counts can be
read, `check` prints the line below and leaves its lock file `bind.lock` in
the directory:

```sh
target/release/kestrike-client check --state DIR
# RESULT {"ok": false, "open": null, "reason_code": "check:record", "format_version": null, "first_hit_ms": null, "refill_s": null}
```

`check:record` says that `check` found no whole `end` record it accepts in the
directory, the record that `kestrike-client serve` publishes there as it ends.
The head comment of `kestrike-client` lists the other reason codes in the
order `check` tries them. The `RESULT` line is the standard output. `check`
also writes one line on the error stream that states what it read, here
`kestrike-client: check:record: no end record and no ready record stand`;
[docs/client-host.md](docs/client-host.md) lists those lines. `check` takes the directory's lock, as a start and a
bind do, and each taking removes whole or empty staging files of the
directory's records: ahead of a first `check` of a directory that an earlier
build wrote, read the entry conditions of
[the runbook of the bind](docs/runbooks/failover/RB-bind-volume.md).

`kestrike-inspect --image PATH` scans the image of a volume, a block device or
a file, for records and prints one line for each. The tree holds a record to
scan, the fixture of one object with a body of 3,000 bytes. Run from the
repository's root, the scan prints the four lines below and three more, which
open `unseen:`, `authority:` and `mapper:`, and exits 0:

```sh
target/release/kestrike-inspect --image crates/kestrike/src/storage/record/fixtures/body.rec
# image "crates/kestrike/src/storage/record/fixtures/body.rec" (3116 bytes)
# record at 0 metadata 0 body 3000 chunk-len 4096 len 3116 kind object key 090000000000000000000000000000000000000000000000000000000000003f slot 4 incarnation 1 session 4294991446 version 7 header-crc 6f69857a chunk-crcs [f1aaf908] valid
# scanned [0, 3116) read-only: 1 units, 1 records found, 1 valid, 0 failed
# roots: not read: the window leaves out bytes of [0, 32768)
```

The usage that the program prints for a command line it does not take states
what each exit status of a scan shows. Step G3 of
[the guide of the device route](docs/runbooks/failover/RB-route-device.md) is
the scan of a volume's image.

## What needs a device

A start of the hosted client needs a device. `kestrike-client serve` runs as
root on a host with reserved hugepages and a network interface (ENI) that
`kestrike-bind` has bound. The head comment of `kestrike-client` states each
argument of a start, and the help file of `kestrike-bind`,
`crates/kestrike/help/kestrike-bind.md`, describes the bind of an ENI.
[The runbook of the bind](docs/runbooks/failover/RB-bind-volume.md) covers the
bind of a volume. A client's requests also need an owner. A default build of
`kestrike-owner` refuses every invocation and serves no volume: it constructs
no host gate, and its head comment states why.
[The runbook of activation](docs/runbooks/failover/RB-activation.md) is the
procedure for opening the production gate.
