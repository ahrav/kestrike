# Kestrike

<img src="docs/assets/kestrike-logo.svg" alt="Kestrike mascot: a kestrel in flight carrying a cache" width="360">

Kestrike is a hardware-oriented cache that stores objects on a block device.

## Documents

| To | Read |
| --- | --- |
| build it and reach a first result | [Build](#build) and [A first result without a device](#a-first-result-without-a-device), below |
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
is the file of `kestrike-owner`. Of these programs, `kestrike-bind`,
`kestrike-record` and `kestrike-soak` answer `--help` and exit 0, with the text
of `crates/kestrike/help/kestrike-bind.md`, of
`crates/kestrike/help/kestrike-record.txt` and of
`crates/kestrike/help/kestrike-soak.txt`. `kestrike-soak` takes a run's inputs
from environment variables and reads its command line ahead of them, so with
`--help` as its only argument it starts no run, whichever variables are set.
Run the same way, `kestrike-client`, `kestrike-inspect`, `kestrike-measure` and
`kestrike-owner` each print one line or their usage and exit 2. The header
`crates/kestrike-c/include/kestrike.h` states the C interface's calls, and
[docs/agents/c-interface.md](docs/agents/c-interface.md) states what else a
caller relies on.

## Build

A build needs Linux on x86-64 or AArch64 and, on the host:

- `rustup` with the toolchain that `STABLE` of
  `.github/workflows/agent-checks.yml` names, as rustup's default or selected
  through `RUSTUP_TOOLCHAIN`. The commands below name no toolchain.
  `grep -m 1 'STABLE:' .github/workflows/agent-checks.yml` prints the line
  that holds that name,
  a version number, and `rustup show active-toolchain` prints the toolchain a
  build here takes, whose name opens with that number where the two agree.
- The pinned SPDK install with its bundled DPDK, which
  `crates/spdk-sys/src/lib.rs` states under "Prerequisite install". The build
  reads it at `/usr/local`. For an install at another prefix, set
  `SPDK_PKG_CONFIG_PATH` to its `lib/pkgconfig`: where the variable is set,
  the build reads the install it names and nothing at `/usr/local`, and
  `printenv SPDK_PKG_CONFIG_PATH` prints it where a host's environment sets
  it. A build
  without the install stops at `spdk-sys` and names the prerequisite, so the
  first build command below shows whether a host holds it.
- `cc`, `pkg-config`, and `ar`, `nm` and `objdump` of GNU binutils, which the
  build script of `spdk-sys` starts, along with Bash and the standard utilities
  of a base system.
- The system libraries that the install's pkg-config metadata names, `libnuma`
  and `libuuid` among them, with their development files: the link takes them
  from the host, and a host that built the install holds them.

On a host without the install,
`crates/spdk-sys/native/install.sh build PREFIX` makes it: it clones
SPDK and builds it, and it starts through `scripts/tool.sh`, which needs Bash
4.4 or later. Before the command, the host needs the programs and libraries
SPDK's own build needs, which `scripts/pkgdep.sh` of an SPDK tree at the pinned
tag installs. One of them is the Python module `elftools` (the package
`pyelftools`): without it the command fails behind its clone, in DPDK's
build, and the line that names the module,
`Exception: elftools module not found`, stands hundreds of lines above the
command's last. The command starts that build with no `PYTHONPATH`, under the
variables that
[docs/agents/tools.md](docs/agents/tools.md#the-tool-native-install) lists
for the word `cleared`, `HOME` among them. So the module is found in the
system's site directory or in the user's, where
`pip3 install --user pyelftools` puts it, and not in a directory that
`PYTHONPATH` alone names. Run the command as the user who
owns the checkout. `PREFIX` is an
absolute path to an empty directory that this user owns, or to an absent name
in a directory that this user owns;
[docs/agents/tools.md](docs/agents/tools.md#the-tool-native-install) states
the whole rule of `PREFIX`. A build accepts an install only where a record
under `crates/spdk-sys/src/generated/installs/` holds the install's target and
compile flags, which name its core, and the digest of its headers. Where such
a record stands, the command ends by recording the install's lineage in it, a
tracked file; where none does, the command exits 1 at that last step with the
install already under `PREFIX`.

Run the build commands from the repository's root. The first results of the
next section need the first two alone:

```sh
cargo build --locked --release -p kestrike-c           # target/release/libkestrike_c.so
cargo build --locked --release -p kestrike --bins      # target/release/kestrike-bind, kestrike-client, kestrike-inspect, kestrike-record, kestrike-soak
cargo build --locked --release -p kestrike-aws --bins  # target/release/kestrike-owner
```

Build the C library with its own command, the first above, as
`crates/kestrike-c/src/lib.rs` says: a build of the whole workspace can give
another artifact. `kestrike-measure` is built only with the feature `measure`,
so none of the commands above builds it; the command below does. Its
subcommands are the device measurement harness: run none of them against a
volume you keep.

```sh
cargo build --locked --release -p kestrike --features measure --bin kestrike-measure  # target/release/kestrike-measure
```

This command leaves the five programs of the second command as that command
built them. Run with no subcommand, `kestrike-measure` names its subcommands
in one line on the error stream and exits 2.

The commands above set no `KESTRIKE_SOURCE_REVISION`, the variable a build
takes its source revision from. Run with `--version`, each of the five
programs of the second command then prints on standard output
`<program> unrecorded` and one line for each format it reads or writes, names
the variable on the error stream and exits 1. A receipt of `kestrike-soak`
from such a build holds the word `unrecorded` as its `revision`. The text on
`--version` in `crates/kestrike/help/kestrike-bind.md` gives the command that
sets the variable to the checkout's commit and builds `kestrike-bind`. Set the
same way ahead of the second command above, the variable records that commit
in all five, and each then prints it in the place of `unrecorded` and exits 0.

A build runs on a CPU that has the features of the CPU it was made for: the
install's code is compiled for the build host's core, and the C library and
every program above but `kestrike-owner` hold it. On AArch64, one of them that
is loaded or started on a CPU without one of the features its CPU check
compares, as a Graviton4 build is on Graviton2, writes one line that names the
missing features on the error stream and ends its process with status 126,
ahead of any other act; `crates/spdk-sys/src/lib.rs` states the check, the
features it compares and the line under "CPU check". It then runs on a host
whose CPU has those features, or from a build made for that host's CPU. An
x86-64 build makes no such comparison at its start; the
portable install that the same file states under "Prerequisite install"
targets x86-64-v2.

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
./first    # kestrike_version() = 2
```

`kestrike-client check --state DIR` reads the `end` record of a client's state
directory and prints one `RESULT` line. `DIR` is an absolute path to a
directory that exists. The calling user owns `DIR`, root or the calling user
owns each directory above it, none of them is writable by its group or by
others, and each stands on a local file system type, which
`crates/kestrike/src/bind/local_fs.rs` lists.

`check` takes the directory's lock, as a start and a
bind do, and each taking removes whole or empty staging files of the
directory's records: ahead of a first `check` of a directory that an earlier
build wrote, read the entry conditions of
[the runbook of the bind](docs/runbooks/failover/RB-bind-volume.md). A
directory made new, as below, holds no such file.

The commands below make a new
directory under the home directory, with the mode 0700 that `mktemp -d` gives
it, and pass it as `DIR`. Where the home directory and each directory above
it meet that rule, on a host whose free hugepage counts can be read, `check`
prints the line below and leaves its lock file `bind.lock` in the directory:

```sh
DIR="$(mktemp -d "$HOME/kestrike-state.XXXXXX")"
target/release/kestrike-client check --state "$DIR"
# RESULT {"ok": false, "open": null, "reason_code": "check:record", "format_version": null, "first_hit_ms": null, "refill_s": null}
```

Where the line reads `check:state` in the place of `check:record`, a
directory above `DIR` breaks that rule. `check` exits 0 as well and leaves no
lock file in `DIR`. Its line on the error stream names the directory that
breaks the rule and what `check` read there: the owner, the mode or the file
system type. A directory that `mktemp -d` makes under `/tmp` is such a `DIR`
where others may write `/tmp`, and so is each one below a directory whose
owner reads as neither root nor the calling user: under a user namespace that
maps the calling user alone, root's `/home` reads so. `namei -l "$DIR"`
prints the owner and the mode of each directory on the way. Remove the
refused directory with `rmdir "$DIR"`, make `DIR` with `mktemp -d` below
another directory, one whose path meets the rule, and run `check` again.
`findmnt -n -o TARGET,FSTYPE,OPTIONS -T <directory>` prints the mount a
directory stands on, with its file system type and with `rw` where it may be
written, and a run that still reads `check:state` names the directory that
breaks the rule there.
Where the root directory itself breaks the rule, no `DIR` of the host meets
it, and the `check:state` line is the result there. Where the host's free
hugepage counts cannot be read, the line reads `check:count`.

`check:record` says that `check` found no whole `end` record it accepts in the
directory. A start publishes that record there as it ends, with its own
verdict, and two steps are starts: `kestrike-client serve` and
`kestrike-client start-fail`. `check` prints `"ok": true` only where it
admitted the directory and found its lock free, the host's free hugepage
counts equal the first count the record holds, and the record reads a release
that ran to its end and a start that met its own rule with the host's counts
in its third count's place. The exit status is no part of that answer:
`check` exits 0 once the `RESULT` line went out whole on standard output,
whatever the line reads, 1 where standard output does not take the line, and
2, with its usage on the error stream and no `RESULT` line, for words it
refuses, as a relative `DIR` is.
The head comment of `kestrike-client`, in
`crates/kestrike/src/bin/kestrike-client.rs`, lists the other reason codes in the
order `check` tries them. The `RESULT` line is the standard output. `check`
also writes one line on the error stream that states what it read, here
`kestrike-client: check:record: no end record and no ready record stand`;
[docs/client-host.md](docs/client-host.md) lists those lines.

The steps of this section leave `first.c` and `first` in the repository's
root, which `git status` lists as untracked, and the directory `DIR`, which
holds `bind.lock` behind a `check:record`. These commands remove them:

```sh
rm first first.c
rm -f "$DIR/bind.lock" && rmdir "$DIR"
```

## What needs a device

A start of the hosted client needs a device, a network interface.
`kestrike-client serve` runs as
root on a host with reserved hugepages and a network interface (ENI) that
`kestrike-bind` has bound. The head comment of `kestrike-client` states each
argument of a start, and the help file of `kestrike-bind`,
`crates/kestrike/help/kestrike-bind.md`, describes the bind of an ENI.
[The runbook of the bind](docs/runbooks/failover/RB-bind-volume.md) covers the
bind of a volume. That bind is the owner's side: a client's mappings record
its ENI and no storage controller, so a start of the hosted client refuses
the mappings of a bind that named a volume, alone or with an ENI. A client's
requests also need an owner. `kestrike-client serve` reports ready once its
dataplane is up and waits for no owner; the request words of a served client,
`fill`, `get` and `miss` among them, are what send requests to the owner that
`--peer` names. A default build of
`kestrike-owner` refuses every invocation and serves no volume: it constructs
no host gate, and its head comment states why.
[The runbook of activation](docs/runbooks/failover/RB-activation.md) is the
procedure for opening the production gate.
