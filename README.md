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
| call the cache from a C service | the header [crates/kestrike-c/include/kestrike.h](crates/kestrike-c/include/kestrike.h), which states the calls, and [docs/agents/c-interface.md](docs/agents/c-interface.md), which states what else a caller relies on |
| write the contract of a deploy controller, or build one | [docs/agents/deploy-controller.md](docs/agents/deploy-controller.md), which states what a controller has to show and the rules that the rollout runbooks hold for it |
| say how many owners, volumes and hosts a workload needs | [docs/sizing.md](docs/sizing.md), which states what one owner holds, what each owner and standby takes and what a zone cannot do |

The comment at the head of each program's source file states what the program
takes. `crates/kestrike/src/bin/` holds the files of `kestrike-bind`,
`kestrike-client`, `kestrike-inspect`, `kestrike-record`, `kestrike-soak` and
`kestrike-measure`. `crates/kestrike-aws/src/bin/kestrike-owner/main.rs`
is the file of `kestrike-owner`, and
`crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs` is that of
`kestrike-end-to-end`, the end-to-end benchmark's program, which runs the
measuring driver over a hosted client. Of these programs, `kestrike-bind`,
`kestrike-record` and `kestrike-soak` answer `--help` and exit 0, with the text
of `crates/kestrike/help/kestrike-bind.md`, of
`crates/kestrike/help/kestrike-record.txt` and of
`crates/kestrike/help/kestrike-soak.txt`. `kestrike-soak` takes a run's inputs
from environment variables and reads its command line ahead of them, so with
`--help` or `-h` as its only argument it starts no run, whichever variables
are set; `format-set` as its one word prints the format set its build declares,
`clock-reading` as its one word prints one reading of the owner reader's
clock, and every other word ends 2, except `--version` and `-V`, which answer
the version at any place among the words.
Run the same way, `kestrike-client`, `kestrike-end-to-end`, `kestrike-inspect`,
`kestrike-measure` and
`kestrike-owner` each print one line or their usage and exit 2.

## Before you choose it

No default build starts an owner, the process that serves a cache.
[What production use still needs](docs/agents/hosted-client.md#what-production-use-still-needs)
lists the gates. The answers below hold for the three kinds of device, `ebs`,
`nvme` and `hdd`.

| Question | Answer |
| --- | --- |
| How fast is a hit or an upload, alone and while the other runs? | This repository states no speed. The first part of [docs/sizing.md](docs/sizing.md) names the command that measures your own drives and the cache on them; it writes over the drives that it is given. [Under a stated rate](docs/sizing.md#under-a-stated-rate) says how an owner on `ebs` is planned for the two rates that you state. |
| How long is it from a crash of the owner to the first hit? | No time is stated, since none is stated for the start that ends it. [When a host or a volume is lost](docs/sizing.md#when-a-host-or-a-volume-is-lost) names the spans ahead of that start, with a figure for each that the code fixes. |
| Which object leaves when the volume is full? | On `hdd` the oldest object leaves first, and a read does not keep it. On `ebs` and `nvme` an object that was read is passed over once before it leaves, unless it is far older than the objects that reads still reach. |
| What does a cache cost? | No price is stated. [A worked example](docs/sizing.md#a-worked-example) counts the owners, standbys, hosts and volumes of one workload, which are what a provider bills, beside the requests to the table that holds the records. |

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
- GCC as `cc`, whose form of a listing the header digest of `spdk-sys` reads,
  `pkg-config`, and `ar`, `nm` and `objdump` of GNU binutils, which the
  build script of `spdk-sys` starts, along with Bash and the standard utilities
  of a base system.
- The system libraries that the install's pkg-config metadata names, `libnuma`
  and `libuuid` among them, with their development files: the link takes them
  from the host, and a host that built the install holds them.

`crates/spdk-sys/native/install.sh build PREFIX` makes that install: it clones
SPDK and builds it, and it uses `scripts/tool.sh`, which needs Bash 4.4 or
later. Before the command, the host needs the programs and libraries
SPDK's own build needs, which `scripts/pkgdep.sh` of an SPDK tree at the pinned
tag installs. One of them is the Python module `elftools` (the package
`pyelftools`): ahead of its clone `build` looks for it in the usual places of a
Python and in the host's package database, without an import. Where one of
these answers and none holds the module, the command ends there with a line
that names it; where none answers, the build goes on. Run the
command as the user who owns the checkout. `PREFIX` is an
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
cargo build --locked --release -p kestrike --bins      # target/release/kestrike-bind, kestrike-client, kestrike-end-to-end, kestrike-inspect, kestrike-record, kestrike-soak
cargo build --locked --release -p kestrike-aws --bins  # target/release/kestrike-owner
```

Make a release build in an environment that carries neither the lab cfg
`kestrike_lab` nor the marker `KESTRIKE_LAB_SETTER`: an exported flags
variable, a compiler wrapper or a host's configuration can hand the compiler
the cfg. The third command, which builds `kestrike-owner`, holds no refusal
of the cfg. A build that inherits the cfg alone ends at the lab guard,
LAB-GUARD in `crates/kestrike/src/host/gate.rs`. The guard authenticates no
setter: a build whose environment carries the cfg and a marker that is not
empty compiles the lab owner, under the same name. So check the file that
the build wrote: run it with no argument. That file is
`target/release/kestrike-owner` where neither the environment nor Cargo's
configuration names a build target or another target directory, as
`CARGO_BUILD_TARGET` and `CARGO_TARGET_DIR` do; where one is named, Cargo
writes the file elsewhere, and a file at that path can be an older build's.
A default build writes one line on the error stream and exits 2:

```text
kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store
```

A lab build writes that line at no command line. The first line it writes on
the error stream opens
`kestrike-owner: lab build: this binary was compiled under the cfg kestrike_lab`,
and such a file stays on the lab host that built it and is no release
artifact. `crates/kestrike-aws/src/bin/kestrike-owner/main.rs` holds the
refusal's line as `REFUSAL` and the lab build's first line, up to the pair
of digests that ends it, as `LAB`, and its head comment states when the
program writes each.

A build whose command gives no `KESTRIKE_SOURCE_REVISION`, as each command
of this section, records no source revision, so each of the six programs of
the second command answers `--version` with the word `unrecorded` and a
receipt of `kestrike-soak` holds that word as its `revision`:
`crates/kestrike/help/kestrike-bind.md` gives the build command that records
the revision.

Build the C library with its own command, the first above, as
`crates/kestrike-c/src/lib.rs` says: a build of the whole workspace can give
another artifact. `kestrike-measure` is built only with the feature `measure`,
so none of the commands above builds it; the command below does. Its
subcommands are the device measurement harness: run none of them against a
volume you keep.

```sh
cargo build --locked --release -p kestrike --features measure --bin kestrike-measure  # target/release/kestrike-measure
```

This command leaves the six programs of the second command as that command
built them. Run with no subcommand, `kestrike-measure` names its subcommands
in one line on the error stream and exits 2.

The commands above set no `KESTRIKE_SOURCE_REVISION`, the variable a build
takes its source revision from. Run with `--version`, each of the six
programs of the second command then prints on standard output
`<program> unrecorded` and one line for each format it declares for `--version`, names
the variable on the error stream and exits 1. The text on `--version` in
`crates/kestrike/help/kestrike-bind.md` gives the command that sets the
variable to the checkout's commit and builds `kestrike-bind`. Set the same
way ahead of the second command above, the variable records that commit in
all six, and each then prints it in the place of `unrecorded` and exits 0.

A build runs on a CPU that has the features of the CPU it was made for: the
install's code is compiled for the build host's core, and the C library and
every program above but `kestrike-owner` hold it. On AArch64, one of them that
is loaded or started on a CPU without one of the features its CPU check
compares, as a Graviton4 build is on Graviton2, writes one line that names the
missing features on the error stream and ends its process with status 126,
ahead of any other act; `crates/spdk-sys/src/lib.rs` states the check, the
features it compares and the line under "CPU check". A pass shows those
features alone: SPDK's own sources can use another feature of the build host's
core, and a CPU without it stops the process at that instruction. An x86-64
build makes no such comparison at its start; the
portable install that the same file states under "Prerequisite install"
targets x86-64-v2.

## A first result without a device

`kestrike_version`, a call of the C library, returns the generation of the
library's ABI, and the header states its own as `KESTRIKE_ABI_VERSION`. Save
this program as `first.c` in the repository's root. It includes the library's
header and prints both:

```c
#include <stdio.h>

#include <kestrike.h>

int main(void) {
    printf("kestrike_version() = %u, KESTRIKE_ABI_VERSION = %u\n", (unsigned)kestrike_version(),
           (unsigned)KESTRIKE_ABI_VERSION);
    return 0;
}
```

Compile and run it there:

```sh
cc first.c -o first -I crates/kestrike-c/include -L target/release -Wl,-rpath,'$ORIGIN/target/release' -lkestrike_c
./first    # one number twice: the generation of the library it loaded and of the header it was compiled against
```

A C caller goes on from here to
[A first program](docs/agents/c-interface.md#a-first-program) in the C
interface's guide, where a program calls `kestrike_start` with a whole
configuration record. That program's file is named `first.c` as well,
`crates/kestrike-c/tests/header/first.c`, and its command writes `first` in
the repository's root, over the binary of the program above.

`kestrike-client check --state DIR` reads the `end` record of a client's state
directory and prints one `RESULT` line. `DIR` is an absolute path to a
directory that exists. The calling user owns `DIR`, root or the calling user
owns each directory above it, none of them is writable by its group or by
others, and each stands on a local file system type, which
`crates/kestrike/src/bind/local_fs.rs` lists. The commands below make a new
directory under the home directory, with the mode 0700 that `mktemp -d` gives
it, and pass it as `DIR`. Where the home directory and each directory above
it meet that rule, on a host whose free hugepage counts can be read, `check`
prints the line below and leaves its lock file `bind.lock` in the directory:

```sh
DIR="$(mktemp -d "$HOME/kestrike-state.XXXXXX")"
target/release/kestrike-client check --state "$DIR"
# RESULT {"ok": false, "open": null, "reason_code": "check:record", "format_version": null, "first_hit_ms": null, "refill_s": null}
```

`check:record` says that `check` found no whole `end` record it accepts in the
directory. A start publishes that record there as it ends, with its own
verdict; one that is refused early, or whose publication fails, publishes none,
and the record of an earlier start can still stand there.
Two steps are starts: `kestrike-client serve` and
`kestrike-client start-fail`. `check` prints `"ok": true` only where it
admitted the directory and found its lock free, the host's free hugepage
counts equal the first count the record holds, and the record reads a release
that ran to its end and a start that met its own rule with the host's counts
in its third count's place. The exit status is no part of that answer:
`check` exits 0 once the `RESULT` line went out whole on standard output,
whatever the line reads, 1 where standard output does not take the line, and
2, with its usage on the error stream and no `RESULT` line, for words it
refuses, as a relative `DIR` is.
The head comment of `kestrike-client` lists the other reason codes in the
order `check` tries them. The `RESULT` line is the standard output. `check`
also writes one line on the error stream that states what it read, here
`kestrike-client: check:record: no end record and no ready record stand`;
[docs/client-host.md](docs/client-host.md) lists those lines.

Where a directory above `DIR` breaks that rule, `check` prints `check:state`
in the place of `check:record`, exits 0 as well and leaves no lock file in
`DIR`. Its line on the error stream names the directory that breaks the rule
and what `check` read there: the owner, the mode or the file system type. A
directory that `mktemp -d` makes under `/tmp` is such a `DIR` where others
may write `/tmp`.

`check` takes the directory's lock, as a start and a
bind do, and each taking removes whole or empty staging files of the
directory's records: ahead of a first `check` of a directory that an earlier
build wrote, read the entry conditions of
[the runbook of the bind](docs/runbooks/failover/RB-bind-volume.md).

## What needs a device

A start of the hosted client needs a device. `kestrike-client serve` runs as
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
