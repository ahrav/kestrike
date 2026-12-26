List and test the generated mutants of one commit range's kestrike lines.

Usage:
  bash scripts/tool.sh mutants-diff [--base REV] [--head REV]
      [--max-mutants N] [--shard K/N] [--tests=ARGS] [--artifacts DIR]
      [--cargo PATH]

The base defaults to the merge base of the head with the remote-tracking ref
`refs/remotes/origin/main`, the head to `HEAD`, `--max-mutants` to 40 and
`--artifacts` to `target/mutants` under the invoking checkout's top level.
Without `--base`, a clone in which Git reads no ref named exactly
`refs/remotes/origin/main` is rejected input: one that holds no such ref, or
holds one that is unreadable, malformed, a symbolic ref to an absent ref or a
chain of symbolic refs longer than Git follows. Git reads the ref by that
name, so on a file system that folds case a loose ref whose name differs in
case alone answers. The runner reads the ref's object ID once and gives the
head's ID and that ID to `git merge-base` with `core.warnAmbiguousRefs` off.
Git reads a full object ID as that object under either setting; with the
setting off, that call skips Git's search for a ref spelled as either ID, so
an entry of that spelling can neither block the call nor add a warning to it.
`--cargo PATH` replaces `cargo`;
a path with a `/` is resolved against the invoking directory. Write
`--tests=ARGS` with `=`, so a value that starts with `-` stays a value.
Options are matched by their full names only.

The runner reads the repository Git finds from the invoking directory. From an
invoking directory at or below the checkout's top, the top of the checkout
whose launcher started the runner, Git's search ends at that top.

The run judges the head commit and reads no source of the working tree. Where
the head is the commit of the checkout's `HEAD` and Git's status lists an
entry under `crates/kestrike/src`, a changed, staged or untracked file, the
runner says so on standard error ahead of step 2: `mutants: the working tree
differs from HEAD under crates/kestrike/src; the run judges the commit ID`,
with the first 12 characters of the commit id. The steps, in this order:

1. It requires `cargo mutants --version` to report the version of the line
   `# Tool pin: cargo-mutants VERSION` in the invoking checkout's
   `.cargo/mutants.toml`. It installs nothing.
2. It takes the lock `<artifacts>/build.lock`, so one run at a time uses an
   artifacts directory, and writes `git diff BASE HEAD --
   crates/kestrike/src` as `diff.patch` into a new run directory
   `<artifacts>/<run id>/`. The lock ends with the runner; after a runner
   stopped by SIGKILL, start the next run on that directory once the old
   tool has exited.
3. It adds a detached worktree of the head, with Git hooks disabled, in a new
   directory under the run directory. The invoking repository's checkout
   filters, line-ending conversion and sparse-checkout settings apply to it.
   When the invoking checkout has a `Cargo.lock` and the worktree holds no
   entry at that path, it copies that file into the worktree. For a nonempty
   diff it requires a root `Cargo.toml` in the worktree and lists the mutants
   with `-p kestrike --in-diff DIFF --list --json` into `list.json`, each
   mutant with its name, file and `diff`.
4. It runs `cargo mutants --in-place -p kestrike --in-diff DIFF` in the
   worktree, in its own process group, with `--lib --test net_unit --test
   failover_unit --test storage_unit --test cell_unit -- --skip bind:: --skip
   native:: --skip soak:: --skip soak_tests::` after the tool's first `--`,
   the five targets that hold the crate's unit tests, or the shell-split
   words of `--tests=ARGS` in their place. On a head whose `kestrike`
   package lacks the `net_unit`, the `failover_unit`, the `storage_unit` or
   the `cell_unit` test target the default fails the baseline;
   for such a head keep `--lib` and the `--test NAME` of each of those
   targets its manifest holds, with the four skips, as
   `--tests='--lib --test net_unit --test failover_unit --test storage_unit -- --skip bind:: --skip native:: --skip soak:: --skip soak_tests::'`
   for a head that lacks only `cell_unit`, and pass
   `--tests='--lib -- --skip bind:: --skip native:: --skip soak:: --skip soak_tests::'` for a head
   that holds none of them. It sets
   `CARGO_PROFILE_DEV_OPT_LEVEL=1`, `CARGO_PROFILE_DEV_DEBUG=line-tables-only`,
   `RUSTUP_TOOLCHAIN` to the `STABLE` pin of
   `.github/workflows/agent-checks.yml` (the one line that holds, after
   spaces or tabs alone, `STABLE: "` and one or more characters up to the
   next `"` of that line, which may be followed by any text; `\n`, `\r\n`
   and `\r` end a line), `CARGO_TARGET_DIR` and
   `CARGO_BUILD_BUILD_DIR` to `<artifacts>/build`, and `PATH`'s entries,
   `CARGO_HOME` and `RUSTUP_HOME` to their values resolved against the
   invoking directory. It refuses an inherited
   `CARGO_MUTANTS_*` variable, a `CARGO_PROFILE_*` variable other than the two
   it sets, and a `*RUSTFLAGS` value that sets debug assertions; the rest of
   the environment passes through. The tool writes into the run directory's
   `tool/`, runs one mutant at a time, and on SIGTERM stops the process groups
   of its cargo commands before it exits. Ahead of a mutant's tests the tool
   builds every test target of the package, whatever the test arguments
   name, so a mutant's rebuild compiles the library's test target,
   `net_unit`, `failover_unit`, `storage_unit`, `cell_unit` and `sim_worker`
   side by side wherever Cargo has the jobs, and each of the six compilers
   holds the
   crate's whole module tree: built one at a time on two jobs in a four-CPU
   cgroup of 12 GiB on 2026-12-19, the library's peaked at 10.0 GiB,
   `net_unit`'s at 10.4 GiB, `failover_unit`'s at 9.6 GiB, `storage_unit`'s
   at 9.1 GiB, `cell_unit`'s at 9.5 GiB and `sim_worker`'s at 6.9 GiB, 55.4
   GiB together; a compiler peaks higher on more jobs,
   so the host needs room for the six side by side. `CARGO_BUILD_JOBS` passes through and does
   not bound the compilers: the tool gives Cargo a jobserver with one slot
   for each CPU, and Cargo takes its slots from that jobserver whatever the
   variable holds. A compiler the kernel kills for memory fails its build,
   and the tool counts a mutant whose build fails as unviable.
5. It reads the tool's `outcomes.json`, writes `report.json` and prints the
   result line and one `missed:` line per missed mutant.

Cargo reads configuration from the worktree's ancestors, which are the
artifacts directory and its ancestors, so the runner refuses an artifacts
directory, the default included, that another user owns or can write, or one
with such an ancestor. It also refuses a `.cargo`, `.cargo/config.toml`,
`.cargo/config`, `rust-toolchain` or `rust-toolchain.toml` entry of one of
those directories that another user owns or can write: the entry or the file
or directory it resolves to has another owner, that target is writable by its
group or by all users, the target cannot be examined, or resolving the entry
passes through a directory, by any link on the way, that another user owns or
can write. Git runs with replace objects disabled and
without `GIT_DIFF_OPTS`. The diff is written as text with full object ids,
fixed prefixes, rename detection, the Myers algorithm, three lines of context
and no color, external diff, text conversion or path order, so those diff
settings of the user's configuration leave the patch unchanged; diff
attributes that select a hunk-header pattern still apply.

`--shard K/N` passes `K/N` unchanged to the listing and to the run; the tool
numbers shards 0 to N-1. The listed set is then the shard's slice, and
`--max-mutants` applies to that slice.

Every verdict comes from the per-mutant outcomes of `outcomes.json`. A
mutant is caught only when the run's baseline passed and the tool recorded it
caught; on a failed baseline, or a tool exit of 4, every listed mutant is
not-run. The counts are recomputed from those outcomes, and listed equals
caught plus missed plus timeout plus unviable plus not-run. A run with listed
mutants is complete only when the tool exited 0, 2 or 3, the baseline passed
and the set of judged mutants equals the listed set. A listing or outcome
file that repeats a mutant, an outcome file whose `outcomes` is no array or
that names a mutant by a value other than a string, an outcome file with a
phase time that is not a finite nonnegative number, a worktree configuration whose
`additional_cargo_args` the runner cannot read, and a worktree that remains
after the removal make the run incomplete. When `git worktree remove` fails,
the runner removes the worktree's directory itself, going past each entry it
cannot remove and down to 512 levels below the worktree; a directory deeper
than that stays with everything under it, and so does the worktree.

`report.json` holds `base` and `head` (full commit ids), `diff_sha256` (of
the bytes the runner wrote to `diff.patch`), `diff_files` (the count of files
that patch names, one for each of its lines that starts with `diff --git `, or
null when the run wrote no patch), `tool_version`, `config_sha256`
(the worktree's `.cargo/mutants.toml`, or null when it has none), `tests` (the
words the runner passes after the tool's first `--`, as the shell split gave
them: a byte of `--tests=ARGS` that is no UTF-8 is recorded as the escape
`\udcXX` and passed to Cargo as that byte; the worktree configuration's own
test settings, which `config_sha256` identifies, also apply), `machine` (the
architecture part of the `host:` triple that `cargo -vV` prints),
`debug_assertions` (the value of the last `profile.dev.debug-assertions=`
entry of the worktree configuration's `additional_cargo_args`, or null), `shard`
(`{"k": K, "n": N}` or null), `baseline` (`passed`, `failed` or null),
`tool_exit`, `mutants` (each listed mutant's `name`, `file`, `outcome` and
`phase_seconds`), `counts`, `flagged` (each file with one or more viable
mutants, judged and not unviable, all of them missed), `complete` and
`reason` (why the run is incomplete, or null).

`debug_assertions` records the configuration's entry. The setting the build
uses also depends on inputs outside that entry: rustflags in a Cargo
configuration file, a profile override in a manifest or a configuration file,
and a compiler wrapper can each turn debug assertions on for the build while
the field reads `false`.

The result line reads `mutants: HEAD against BASE on MACHINE: N listed, C
caught, M missed, T timeout, U unviable; complete`, where HEAD and BASE are
the first 12 characters of the commit ids, with `, shard K/N` after the
machine for a sharded run. An incomplete run ends it with `incomplete` and
prints the reason on the next line. An empty diff or an empty listing prints
`mutants: 0 listed`, writes a complete report with no mutant and starts no
build. Behind that line, standard error states which of the two it was:
`mutants: the range changes no file under crates/kestrike/src` for an empty
diff, and for an empty listing `mutants: the range changes N files under
crates/kestrike/src and the listing holds no mutant; .cargo/mutants.toml names
the files and the mutants a run leaves out`, with `1 file` for one.

Each printed line stays one line: a control character, a line break included,
is printed escaped, and a lone surrogate of a name or a path that is not UTF-8
is printed as `\udXXX`; the rest of each line is UTF-8. `report.json`
holds each mutant's name as the tool gave it.

The runner handles SIGINT, SIGTERM and SIGHUP from before it creates the run
directory until it has read the tool's outcomes; from then on it ignores
them, so the worktree removal and the report complete. A signal that is
ignored when the runner starts stays ignored, so a run under `nohup` outlives
its terminal. The runner records the first handled signal and acts on it
between steps and while it waits for a child; a signal that arrives while a
process is being started is acted on once that process has started, and a
later signal changes nothing. The runner then stops the supervised process
group (the worktree add, the listing or the tool), removes the worktree,
writes an incomplete report and exits 1. A stop sends SIGTERM to the group,
waits up to 10 s for the leader's exit, sends SIGKILL and waits up to 10 s
again while the leader runs, sends a closing SIGKILL to the group, and then
waits up to 10 s to reap the leader; each wait reads the leader's state at
pauses of at most 20 ms. A leader that still runs after the reap's 10 s stays
unreaped, and the run writes an incomplete report and exits 1, with the
interruption as its reason when a signal started the stop and otherwise
`the child outlived its stop`. A group whose leader exited by itself gets the
first SIGTERM and the closing SIGKILL.
The runner reads the leader's state from `/proc/<pid>/stat` and reaps the
leader only after the group's last signal, so each signal reaches the group
the leader still names. Each supervised process receives SIGTERM when the runner
dies, so a runner stopped by SIGKILL also stops the tool; its worktree then
stays in the run directory and registered until `git worktree remove --force
--force` runs on that `worktree-*` path. Every other exit removes the
worktree with `git worktree remove --force --force`. The runner writes only
under the artifacts directory and in that worktree's entry in the
repository's Git directory, which the removal deletes, so with the default
artifacts directory, or one outside the checkout or ignored by it, the
invoking checkout's working tree and index stay as they were.

Exit 0 is a written report that reads `complete`, whatever it lists. Exit 1
is an incomplete run with a written report: a failed baseline, a failed
`git diff`, `git worktree add` or listing, a head without a root
`Cargo.toml`, a tool that exits outside 0, 2 and 3 or without a readable
outcome file, a judged set that differs from the listed set, a worktree that
remains, an unexpected runner error such as a run directory that refuses an
output file, or an interruption. When the artifacts directory refuses the
report, the runner prints that error in its place and exits 1. Exit 2 is
rejected input and writes no report: malformed arguments; a start with
SIGCHLD ignored, under which no child's exit can be read; a set `GIT_DIR`,
`GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR` or
`GIT_OBJECT_DIRECTORY`; an inherited variable that step 4 refuses; a
directory outside a Git checkout; a directory at or below the checkout's top
where no directory from it up to that top holds a `.git` entry and a
repository stands above that top, as in a copy of the tree inside another
checkout, or where Git prints a top level outside that top; an unknown
revision; a head or a named base
for which Git prints anything but one full lowercase object ID and one line
feed, the base's of the head's length, as Git does for a negated revision
`^REV`; without `--base`, a
clone in which Git reads no ref named exactly `refs/remotes/origin/main`, a
read of that ref that Git ends with a failure, a reply of that read that is
anything but one such ID of the head's length and one
line feed, a head with no merge base with the ref's commit, a merge base
that Git ends with another failure, and a merge base that Git prints as
anything but one such ID and one line feed; a
configuration without one pin line or a workflow without one
`STABLE` pin, or one of them unreadable; an absent tool or a `cargo -vV`
without a host; a tool version other than the pin; an artifacts directory
that cannot be resolved, that another user owns or can write, that has such a
Cargo or rustup entry in it or in an ancestor, or whose `build.lock` is not a
regular file the invoking user owns or is held by another run; or more listed
mutants than `--max-mutants`. Only the last of these reaches the worktree, and
none starts a build. The limit refusal takes precedence over a worktree that
remains: it exits 2, writes no report and names that worktree on standard
error. Exit 120 replaces any other exit code when a write of a run's lines or
of a refusal to standard output or standard error returns an error, a full
device or a write past the file size limit for one; it does not say whether a
report was written. Such a write to a stream that is closed or open read-only
fails with `EBADF`, which the runner does not detect: the line is lost and
the exit code stays. `--help` exits 0 and writes no report; when its write to
standard output fails, one open read-only included, the runner tries to print
`mutants-diff: standard output: ERROR` on standard error and exits 120. A
closed standard output is not detected there either.
