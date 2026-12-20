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

Each program states its words, its records and its exit statuses in the comment
at the head of its source file: `crates/kestrike/src/bin/` holds
`kestrike-bind`, `kestrike-client`, `kestrike-inspect`, `kestrike-soak` and
`kestrike-measure`, and `crates/kestrike-aws/src/bin/kestrike-owner/main.rs`
holds `kestrike-owner`. No program answers `--help`: a program refuses the
words it does not take with one line or its usage, and exits 2. The C
interface states its calls in `crates/kestrike-c/src/lib.rs`.

## Build

A build needs 64-bit Linux and three things on the host:

- `rustup` with the toolchain that `STABLE` of
  `.github/workflows/agent-checks.yml` names.
- The pinned SPDK install with its bundled DPDK, which
  `crates/spdk-sys/src/lib.rs` states under "Prerequisite install". The build
  reads it at `/usr/local`. For an install at another prefix, set
  `SPDK_PKG_CONFIG_PATH` to its `lib/pkgconfig`. A build without the install
  stops at `spdk-sys` and names it.
- To make that install: `crates/spdk-sys/native/install.sh build PREFIX`, as
  the user who owns `PREFIX`, an absent or empty directory. It clones SPDK and
  builds it with the programs and libraries SPDK's own build needs, which
  `pkgdep.sh` under `scripts` of the SPDK tree installs. Among them is the
  Python module `elftools` (the package `pyelftools`): without it the native
  build ends in a Python traceback that names the module.

```sh
cargo build --locked --release -p kestrike-c           # target/release/libkestrike_c.so
cargo build --locked --release -p kestrike --bins      # target/release/kestrike-bind, kestrike-client, kestrike-inspect, kestrike-soak
cargo build --locked --release -p kestrike-aws --bins  # target/release/kestrike-owner
```

Build the C library with its own command, as its text says: a build of the
whole workspace can give another artifact.

## A first result without a device

The C library answers its version. No header ships, so the program declares the
call:

```c
#include <stdint.h>
#include <stdio.h>

uint32_t kestrike_version(void);

int main(void) {
    printf("kestrike_version() = %u\n", kestrike_version());
    return 0;
}
```

```sh
cc first.c -o first -L target/release -Wl,-rpath,"$PWD/target/release" -lkestrike_c
./first    # kestrike_version() = 1
```

`kestrike-client check --state DIR` reads a client's state directory and prints
one `RESULT` line. `DIR` is an absolute path. Root or the calling user owns
`DIR` and each directory above it, and no other user can write one of them;
the program's text states the whole rule:

```sh
target/release/kestrike-client check --state DIR
# RESULT {"ok": false, "open": null, "reason_code": "check:record", "format_version": null, "first_hit_ms": null, "refill_s": null}
```

`check:record` says that no start has left an end record there.

## What needs a device

A client that serves needs root, reserved hugepages, an ENI that
`kestrike-bind` has bound and an owner to talk to. The text of
`kestrike-client` states each word of a start, and the text of `kestrike-bind`
states the bind of an ENI;
[the runbook of the bind](docs/runbooks/failover/RB-bind-volume.md) covers a
volume's. A default build of `kestrike-owner` refuses every invocation and
serves no volume: its text says which builds construct a host gate, and
[the runbook of activation](docs/runbooks/failover/RB-activation.md) holds the
conditions of opening the production gate.
