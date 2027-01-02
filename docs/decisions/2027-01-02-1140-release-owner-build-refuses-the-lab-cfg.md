# 2027-01-02. The README's release build of the owner program refuses the lab cfg by itself

The third command of the section "Build" of `README.md`, the release build of
the package `kestrike-aws` that writes `kestrike-owner`, carries three settings
of Cargo's command line:

```sh
cargo build --locked --release -p kestrike-aws --bins --config 'env.KESTRIKE_LAB_SETTER.value=""' --config env.KESTRIKE_LAB_SETTER.force=true --config env.KESTRIKE_LAB_SETTER.relative=false
```

The settings give the compiler the lab guard's marker as the empty string. The
guard, LAB-GUARD in `crates/kestrike/src/host/gate.rs`, fails a build under the
cfg `kestrike_lab` whose marker is absent or empty. So the command ends in an
error and writes no owner program where a flags variable, Cargo's
configuration or a compiler wrapper hands the compiler the cfg, whatever
marker the environment or a configuration file holds. It needs no second
mechanism: the guard that stands refuses the build. In an
environment that carries neither the cfg nor the marker the command builds the
program that it built without the settings.

**What the judges asked.** The entry of 2026-12-17 in `docs/DECISIONS.md` that
opens "A build of the kernel crate that received the lab cfg" records the
choice of three judges: the guard inside the crate, over a refusal in each
build command. The choice rested on the fact that no release, archive or
publish command then built the owner program's package, and the entry states
its condition: "the change that first makes one do so brings that command's own
refusal of the cfg before it lands".

**What stood from 29 December.** The README has given the command since
22 December 2026. From 29 December 2026 a check by hand stood beside it in the
refusal's place: run the file that the build wrote with no argument and read
its first line. That was less than the judges asked. A check that a person
makes behind the build refuses no build, and the README said of the command
that it "holds no refusal of the cfg": a build whose environment carried the
cfg and a marker that was not empty, as a shell does that a lab run prepared,
compiled the lab owner at the path of the release binary.

**What holds now.** Each of the three settings closes a road by which a marker
that is not empty reached the compiler.

- `value=""` is the marker. The guard refuses the empty string alone, so a word
  of blanks in its place would pass the guard.
- `force=true` puts the value ahead of a marker in the environment. Without it
  Cargo leaves a variable that the environment already holds as it is.
- `relative=false` keeps the value the string itself. Cargo merges a table of
  the command line with a table of a configuration file key by key, so an
  entry of a host's file that reads `relative = true` would otherwise stay,
  and Cargo would join the empty value to the working directory and hand the
  compiler that path as the marker.

A setting of the command line goes ahead of every configuration file, and
Cargo takes no inline table there, so each key stands in a `--config` of its
own. Where a host's configuration holds the marker under `[env]` as a plain
string, Cargo cannot merge the two and ends the command with an error of its
own ahead of the compiler, with the cfg and without it. Its line opens
`error: failed to merge key` and names the file, and the README tells its
reader to take the marker's line out of that file.

The roads were run with the Cargo of the toolchain that `STABLE` of
`.github/workflows/agent-checks.yml` names, on an AArch64 host, on the
repository and on a crate that holds the guard's two refusals alone. Refused
at the guard, with no owner program written, each with a marker in the
environment: the cfg from `RUSTFLAGS`, from `CARGO_ENCODED_RUSTFLAGS`, from a
`target` table's `rustflags` of a host's file or of its environment form, and
from a compiler wrapper that adds `--cfg`. Refused as well, with the cfg from
`RUSTFLAGS`: a marker of blanks, and a marker under `[env]` of a host's file
as a table, with `force`, with `relative` and with both. `build.rustflags` of
a host's file was refused on the crate alone: on an AArch64 host the
repository's own `target` table takes its place, so the cfg does not reach
the compiler of the repository by that key, and the command builds the
default program. A target directory that holds an older lab
build is refused as well: Cargo reads that the marker changed and compiles the
kernel crate again. The older file stays at its path, and the command writes
none.

The check by hand stays in the README behind the command, as a second check.

**What stays open.** The settings reach no further than Cargo, and the guard
authenticates no setter. Three builds still compile the lab owner under the
release name, and the check by hand is what reads them:

- the command typed without its three settings, in an environment that
  carries the cfg and a marker;
- the whole command behind a compiler wrapper that gives the compiler the
  marker itself;
- the whole command under flags that set the marker through the compiler's
  unstable option `--env-set`, which a stable compiler takes only where
  `RUSTC_BOOTSTRAP` is set. The entry of 2026-12-17 counts such flags as an
  environment that carries both.

**The case.** `the_readme_s_release_build_of_the_owner_program_empties_the_lab_guard_s_marker`
of `crates/kestrike-tools/tests/rust_lane_text.rs` holds the command to its
whole line, holds every other line of the README that starts Cargo to a package
that is not the owner's, and holds the guard to the variable that the settings
name. It reads text. What Cargo does with the settings is shown by the runs
above, with that one version of Cargo, and by no case.

**What this replaces.** One clause of the entry of 2026-12-17: "since a later
change the README's section "Build" gives a release build of that package to be
typed by hand, with no refusal of its own". The rest of that entry stands. The
guard, the marker, its one setter and the lab step of the `workspace` lane are
as they were, and no command typed by hand is a setter: this command names no
setter and makes no lab build.
