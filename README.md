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

Each program states what it takes in the comment at the head of its source
file. `crates/kestrike/src/bin/` holds the files of `kestrike-bind`,
`kestrike-client`, `kestrike-inspect`, `kestrike-record`, `kestrike-soak` and
`kestrike-measure`, and `crates/kestrike-aws/src/bin/kestrike-owner/main.rs`
is the file of `kestrike-owner`. `kestrike-record` answers `--help` with the
text of `crates/kestrike/help/kestrike-record.txt`. No other program answers
`--help`: run with that word alone, each prints one line or its usage and
exits 2. `kestrike-soak` reads its environment and no word. The C interface
states its calls in its header, `crates/kestrike-c/include/kestrike.h`, and
[docs/agents/c-interface.md](docs/agents/c-interface.md) states what else a
caller relies on.

## Build

A build needs 64-bit Linux and, on the host:

- `rustup` with the toolchain that `STABLE` of
  `.github/workflows/agent-checks.yml` names.
- The pinned SPDK install with its bundled DPDK, which
  `crates/spdk-sys/src/lib.rs` states under "Prerequisite install". The build
  reads it at `/usr/local`. For an install at another prefix, set
  `SPDK_PKG_CONFIG_PATH` to its `lib/pkgconfig`. A build without the install
  stops at `spdk-sys` and names the prerequisite.
- `cc`, `ar`, `nm` and `pkg-config`, which the build script of `spdk-sys`
  runs.

To make that install, run `crates/spdk-sys/native/install.sh build PREFIX` as
the user who owns `PREFIX`, an absolute path to a directory that starts absent
or empty;
[docs/agents/tools.md](docs/agents/tools.md#the-tool-native-install) states
the whole rule of `PREFIX`. The command clones SPDK and builds it, so the host
also needs the programs and libraries SPDK's own build needs, which
`scripts/pkgdep.sh` of the SPDK tree installs. One of them is the Python
module `elftools` (the package `pyelftools`): without it the native build ends
in a Python traceback that names the module.

```sh
cargo build --locked --release -p kestrike-c           # target/release/libkestrike_c.so
cargo build --locked --release -p kestrike --bins      # target/release/kestrike-bind, kestrike-client, kestrike-inspect, kestrike-record, kestrike-soak
cargo build --locked --release -p kestrike-aws --bins  # target/release/kestrike-owner
```

Build the C library with its own command, as `crates/kestrike-c/src/lib.rs`
says: a build of the whole workspace can give another artifact.
`kestrike-measure` is built only with the feature `measure`, so no command
above leaves it.

## A first result without a device

The C library answers the generation of its ABI. Save this program as
`first.c` in the repository's root. It includes the library's header:

```c
#include <stdio.h>

#include "kestrike.h"

int main(void) {
    printf("kestrike_version() = %u\n", (unsigned)kestrike_version());
    return 0;
}
```

Compile and run it there:

```sh
cc first.c -o first -I crates/kestrike-c/include -L target/release -Wl,-rpath,"$PWD/target/release" -lkestrike_c
./first    # kestrike_version() = 1
```

`kestrike-client check --state DIR` reads a client's state directory and prints
one `RESULT` line. `DIR` is an absolute path to a directory that exists. Root
or the calling user owns `DIR` and each directory above it, no other user can
write one of them, and each stands on a local file system type, which
`crates/kestrike/src/bind/local_fs.rs` lists. For a directory that no start
has used:

```sh
target/release/kestrike-client check --state DIR
# RESULT {"ok": false, "open": null, "reason_code": "check:record", "format_version": null, "first_hit_ms": null, "refill_s": null}
```

`check:record` says that the directory holds no whole `end` record: no start
has left one there.

## What needs a device

A start of the hosted client needs a device. `kestrike-client serve` runs as
root on a host with reserved hugepages and an ENI that `kestrike-bind` has
bound. The text of `kestrike-client` states each word of a start, and the text
of `kestrike-bind` states the bind of an ENI;
[the runbook of the bind](docs/runbooks/failover/RB-bind-volume.md) covers a
volume's. A client's requests also need an owner. A default build of
`kestrike-owner` refuses every invocation and serves no volume, and its text
states why.
[The runbook of activation](docs/runbooks/failover/RB-activation.md) is the
procedure for opening the production gate.
