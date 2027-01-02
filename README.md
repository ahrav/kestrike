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
| know what is known to fail today, before you run anything | [docs/known-failures.md](docs/known-failures.md), which says who must not run what |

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

The repository ships seven records. Three serve AArch64: an install built on
Neoverse V1 (Graviton3), one built on Neoverse V2 or V3 (Graviton4 and
Graviton5), and a sanitized one (`--enable-asan`) of the latter. Four serve
x86-64: the portable install, built with `--target-arch=x86-64-v2`, plain and
sanitized, whose records a portable install selects on a host where DPDK's
configuration adds no flag of its own: where its probe of the toolchain
fails it adds `-mno-avx512f`, and such an install names other flags than its
record holds. And the `-march=native` install, plain and sanitized, whose
records hold the headers of the one build they were taken from: another
build digests alike where its compiler and DPDK's configuration wrote the
same bytes, on whatever CPU it ran. A record's header digest also covers what
DPDK's configuration found on the build host, which it writes into the
installed `rte_build_config.h`. Each record's host held libnuma with
`numaif.h`, `execinfo.h`, `linux/userfaultfd.h` and the pkg-config metadata
of OpenSSL. The command probes the host for each ahead of its clone, and
where a probe fails it ends there with a line that names the probe and what
its program printed: a failed probe is not yet a file the host lacks, as
where the compiler could not write its output, so read that text. The
configuration also looks for
libfdt, libarchive, libbsd, jansson and libpcap, which the install does not
require; a patch of `crates/spdk-sys/native/patches/` gives it "not found" for
each on every host, so their development files change no line of that header
and no link word of DPDK. SPDK's own `configure` still looks up libbsd and
libarchive: where it finds one, one line of the install's `spdk/config.h`
reads `#define` where it read `#undef`, and `spdk_syslibs.pc` holds one link
word more. The command measures those defines into the install's own
`share/spdk-sys/build.txt` and holds the install to that measurement when it
records the lineage; no record's header digest covers that header.

The records turn an install down in three ways, and `cargo build` refuses the
same install with the same routes on. No record names the install's target
and core, as on Graviton2 or for another `--target-arch`: the command's last
step exits 1 and names the missing record. Or the record of the install's
core holds other flags, as where the configuration added `-mno-avx512f` to a
portable install's: the last step exits 1 with both target lines. Or the
record the install selects holds another header digest, as a `-march=native`
build can on another x86-64 CPU or with another toolchain than the record's:
the last step exits 1 with both digests. Two installs have no route on. The
shipped records are of the two supported targets,
`aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu`, and each of the
two scripts names its record by the machine it runs on with the GNU suffix,
so neither writes a record of another target, a musl one among them, and
`cargo build` says so in the place of a route. And the crate's CPU guard,
`crates/spdk-sys/native/cpu.c`, holds a rule for an AArch64 install whose
`rte_build_config.h` defines the machine `neoverse-n1`, `neoverse-v1` or
`neoverse-v2` alone, whatever record names the install and whatever `-mcpu`
word its flags hold: the command's last step reads that header and says so
for another machine, and `cargo build` names its routes under that condition.
The generic install that the pinned build makes on a host where `uname -p`
prints `unknown` defines another machine; the command's own platform flag
for Graviton5 stands behind that choice and replaces it there. For every
other install the
routes on differ by the refusal, and each is named with the condition under
which it applies. Where no record names the target and core,
or the record holds other flags, the install has the second route below,
and an x86-64
install that is no portable one has the portable install of the first as
well, which selects a shipped record where its flags are that record's.
Where the digests differ, both routes go on:

- Build again into a new, empty prefix, with what the record's host had: on
  x86-64 `crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2`,
  the portable install, with `--enable-asan` beside it for a sanitized
  install, and on any host the development files named above. A build that
  repeats the refused install's kind takes the options of that install's own
  build, `--enable-asan` and `--target-arch` among them: named bare it makes
  a native install of no sanitizer, whose flags select another record. The
  portable build takes `--target-arch=x86-64-v2` in the place of the
  install's own.
  The command takes no prefix that holds an entry, so the refused install
  stays where it is; set `SPDK_PKG_CONFIG_PATH` to the new prefix's
  `lib/pkgconfig`.
- Record the install as it stands, in a private checkout: a clone of your own
  on that host, from which you build, at a path that stays as it is while the
  commands run. There
  `SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig crates/spdk-sys/regenerate.sh`
  writes the install's record and its generated output, beside the shipped
  records or in the place of the one its flags name, and the crate's build
  accepts that record as it accepts a shipped one. Without the variable the
  script reads the install at `/usr/local`.
  `crates/spdk-sys/native/install.sh record PREFIX` then writes the lineage of
  an install whose build record names the commits that checkout pins and
  that measures as that record says, under the patch set and the build inputs
  that checkout holds. `record` compares files and measures: it refuses an
  install whose evidence is missing or differs, as one that holds no build
  record or one of another patch set, whoever made the install, and the
  build takes such an install's regenerated record with a warning that it
  holds no lineage. The crate's tests pass with a record under a name of its
  own beside the seven; a record that takes the place of a shipped one at
  another prefix fails, in that checkout, the test that holds each shipped
  record to its prefix. `regenerate.sh` needs three programs beside the
  build's own: `bindgen` 0.73.2, `rustfmt` 1.10.0 and clang 15.0.7 as Amazon
  Linux 2023 packages it. The script holds the opening of each program's
  version line to those words, clang's to that package's text, and ends at
  that check for a program that prints another. It writes a
  record of the GNU target of the machine it runs on and of no other. It
  takes the checkout by the path it was started from: the change stays in
  that checkout where that path names it for the whole run, and a checkout
  renamed or replaced under that path while the script runs is outside what
  the script holds. Every other checkout holds the shipped records and builds
  against the installs they serve.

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
