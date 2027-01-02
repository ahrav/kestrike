Record that a regression test fails on a base commit and passes on a head commit.

Usage:
  bash scripts/tool.sh red-green --package NAME --target lib|INTEGRATION --test ID
      --expect TEXT --carry PATH [PATH...] [--base REV] [--head REV]
      [--watchdog SECONDS] [--release] [--artifacts DIR] [--cargo PATH]

The base defaults to the merge base of the head with the remote-tracking ref
`refs/remotes/origin/main` and the head to `HEAD`. Without `--base`, a clone
in which Git reads no ref named exactly `refs/remotes/origin/main` is rejected
input: one that holds no such ref, or holds one that is unreadable, malformed,
a symbolic ref to an absent ref or a chain of symbolic refs longer than Git
follows. Git reads the ref by that name, so on a file system that folds case a
loose ref whose name differs in case alone answers. The command reads the
ref's object ID once and gives that ID and the head's to `git merge-base` with
`core.warnAmbiguousRefs` off. Git reads a full object ID as that object under
either setting; with the setting off, that call skips Git's search for a ref
spelled as either ID, so an entry of that spelling can neither block the call
nor add a warning to it. Each `--carry` path names a regular
file from the repository root that the head holds; together they are the test
files laid over the base.

The command reads the repository Git finds from the invoking directory. From an
invoking directory at or below the checkout's top, the top of the checkout
whose launcher started the command, Git's search ends at that top.

The command creates a detached worktree of the base under the resolved path of
the temporary directory, `TMPDIR` when it is set and not empty and `/tmp`
otherwise, and overlays the carried paths with
`git checkout HEAD_ID -- PATHS`, where HEAD_ID is the head's full commit ID, so
the base leg's tree is the base commit plus exactly those files at the head's
blobs. It runs the base leg, then, on a red base, the head leg in a detached
worktree of the head. A leg is one run of the tool `reproduce-test` in that
leg's worktree, started as `/proc/self/exe WORKTREE reproduce-test`, the image
of this command, with `--attempts 1`, an absolute `--artifacts` path and the
same package, target, test ID, profile, watchdog and cargo, each value joined
to its flag; a start that fails, as where `/proc` is not mounted, refuses the
leg with `a leg could not run: ERROR`. Both Cargo starts of a leg take
`--locked`, so a leg whose tree holds no `Cargo.lock`, or one that does not
satisfy its manifests, ends with the runner's exit 2 as rejected input; a head
that changes a manifest carries `Cargo.lock` among the carried paths. The
command judges the legs by its own
rules for the runner's exit codes, verdict and `artifact:` line: the
receipt's `tool` digests the executable that judges, which is the image the
legs run. A `--cargo` path that holds a
directory part is made absolute against the invoking directory. Git runs with
replace objects disabled and with inherited pathspec modes removed, and the
worktree and overlay steps run with Git hooks disabled. Before each leg runs,
the command compares the leg's worktree with the files its commit and the
carried paths name: every file, symlink and empty directory the worktree holds,
ignored and untracked ones included, and each one's kind, executable bit and
bytes. A leg whose tree differs is refused by the first differing path, so a
leg starts on the tree the receipt names. A checkout that a filter or a
line-ending conversion rewrites is refused this way. The runner's own Git
probes in a leg tree, such as `git status`, run after this comparison under
the invoking Git configuration.

Both legs build in one directory that only this command writes, set as both
`CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR`: `target/red-green/build` in
the invoking checkout, or `red-green` under `CARGO_TARGET_DIR` when that is
set, made absolute. The command creates the directory and each missing
ancestor with mode 0700. The builds and tests of both legs write there, so a
file a test leaves under it reaches the head leg and later runs, as a file it
leaves in the temporary directory or the home directory does; a receipt is
evidence for a test whose result depends only on the tree it runs in. The
command holds an exclusive lock on the regular file `red-green.lock` in that
directory from before the base worktree is created until the command exits,
and empties the file once it holds the lock. A lock file that another user owns
or that its group or all users can write is refused. While another run holds
the lock, the command prints `red-green: waiting for another run that builds in
DIR` once and tries again at pauses of at most 20 ms. Each runner gets the lock
file as its standard input, and the builds, listings and tests it starts
inherit that and read end-of-file from it, so two runs build into the
directory one at a time while the command, a runner or a leg process that kept
that standard input is alive. A leg process that unlocks that standard input
releases the lock for every holder. A leg's result is the runner's last stdout line,
its verdict, and its stderr line `artifact: PATH` names the `artifact.json` of
the leg's own directory under the receipt. Both of the runner's streams are
read to their end as UTF-8, each invalid sequence replaced by U+FFFD, with
`\r\n` and `\r` read as `\n`.

The base is red only when the runner's verdict is reported for exit 1 and that
leg's `attempt-1.stdout` or `attempt-1.stderr` holds the `--expect` text within
one run of adjacent LF-separated lines that framing and backtraces leave.
Framing covers the lines libtest and the panic hook print around a failure,
the test ID's own lines and should_panic's echo of its expected text among
them. A line that opens with `test ID ... ` or `test ID - should panic ... `
is framing where nothing follows the opening or where libtest's record of the
outcome does: `ok`, `FAILED` or `FAILED (time limit exceeded)`, each with or
without the time ` <SECONDS>` of `--report-time`, or `ignored`,
`ignored, REASON` or `bench: SAMPLES`. It is framing too where the text behind the
opening is itself a framing line or is `stack backtrace:` whole, and a header
behind the opening opens its block. Any other text behind the opening stays
searchable, as a test that runs uncaptured on one test thread prints its
first line there, and the opening bounds a match. Where that text ends in
`ok`, `FAILED` or `FAILED (time limit exceeded)`, with or without the time,
or in a benchmark's samples, the ending is left out of the search: libtest appends
its outcome to a print that ends in no line break, and the two read alike.
The ending is left out behind the opening alone: an outcome that libtest
appends to a later line of such a print stays searchable with that line.
An outcome reads the same with the color and reset sequences a terminal's
libtest writes around it. A color selection ahead of the outcome's word
counts only with a sequence behind that word, as libtest writes the two
together, and the reset alone stands between `bench` and its colon. A
sequence ahead of a word with none behind it stays searchable as the test's.
A failing outcome on a line of its own, `FAILED` or
`FAILED (time limit exceeded)` with or without the time and those sequences,
is framing in standard output up to the header `---- ID stdout ----` or
`---- ID stderr ----` of the test's captured output. Behind that header it
is framing only once a line `test ID ... ` held more or less than libtest's
record of the outcome, since libtest writes an outcome on a line of its own
behind such a line alone. In standard error the line stays searchable.
A line `quoted stdout of ID` or `quoted stderr of ID` opens a quoted
block: each next line that opens with `| ` and holds `| ` behind each CR, VT,
FF, U+001C to U+001E, U+0085, U+2028 and U+2029 inside it, one final CR aside.
An `ID` that holds one of those breaks names no block, and its line is text.
`rerun` and `reported` of the tools' library tests print each stream of a
test executable they start again as one block, under the ID of one test,
and end each block with one empty line, so a line that opens with `| `
directly behind a block they wrote is no line of it. A block with no such
empty line behind it takes each next line that opens with `| `. A
line of a block is read without those prefixes and is framing by the lines
of `ID`, the test the header names, so the result line and the output
header of another test the executable ran count as the block's text. A
block's lines are standard output or standard error as its header names
them, whichever stream holds the block. A
quoted line that is such a header opens a block inside the block, as the
report of a test that started a test again holds one: its lines hold `| `
once for each open block, and a line is read for the innermost open block
it is quoted for. The header and the end of a block each bound a match, so
an `--expect` text matches inside one block, outside the blocks that block
holds, or outside every block. A block whose `ID` is longer than 4,096
bytes holds no searchable line, and neither does a block whose header
stands inside eight open blocks; a header among the lines of such a block
opens no block. A line that opens with `| ` outside a
block is read whole.
libtest's note that a should_panic test did not panic stays searchable as
that failure's own diagnostic. Every other line counts, the test's own prints
and other threads' panic messages included, so the text identifies the failing
assertion only as narrowly as the author chooses it. The head is green only on
a reported exit 0. Every other leg outcome is a refusal whose reason names the
leg and the outcome:

- base: a reported exit 1 without the text, a reported exit 0, exit 3 (a build
  failure, an absent integration target among them), exit 2 whose verdict holds
  `matched 0 listed` (the test is absent), exit 4 (a crash) and a reported
  exit 6 (a hang) each have their own reason; any other exit or verdict is
  quoted in the reason. The reason of an absent test names `--target`, which
  was built and lists no such case, and says that the head was not listed on
  this path: an ID, or a target that exists, which is wrong on both commits
  gives the same refusal, and it shows nothing of the bug;
- head: a reported exit 1 has its own reason; any other exit or verdict is
  quoted in the reason;
- either leg: a failed build ends its reason with the two paths that the
  build's output was sent to, `build.stdout` and `build.stderr` of the leg's
  directory, where the leg's `artifact.json` was read; with no reading kept the
  reason names neither. Cargo writes the
  compiler's messages to the first as lines of JSON, and its own to the
  second; the command looks at neither file;
- either leg: a red base or a green head whose own `artifact.json` or attempt
  output is missing from the receipt or unreadable has its own reason. An
  `artifact.json` that is no regular file counts as unreadable; the command
  waits for no writer where a FIFO stands at its name. The command accepts
  at most 16 MiB of `artifact.json` and at most 64 MiB of each attempt
  output, and reads one byte more of a file to decide; a longer file counts
  as unreadable, and no part of it counts as evidence.

The receipt is the directory `target/red-green/RUN/` in the invoking checkout,
or `DIR/RUN/` under `--artifacts`, which this run creates; `RUN` is `local-`,
the wall clock's whole seconds, `-` and the process ID. It holds each leg's
runner artifact directory, unchanged, and `receipt.json`, which names both
commits, each carried path with its blob ID at the head, the SHA-256 of the
tool's executable under `tool`, or null where `/proc/self/exe` cannot be read,
each leg's `artifact.json` path and the SHA-256 of it and of each attempt
output file taken after the leg ends, the leg's exit, verdict and wall time on
the monotonic clock, read at the first pause of at most 20 ms that finds the
runner exited and both its streams ended, the codegen-unit count and the LTO
setting as the texts that the leg's `artifact.json` records for its build
(`codegen_units` and `lto`: `"16"` and `"false"` for a `--release` leg, which
the runner builds at the loom lane's values; each of the two is null by itself
where that file holds no readable text for it), the names of the variables
that the same file records of the leg's own environment (`environment`), the
base streams that held the
text, the result, and the command that repeats the run from the repository
root with both revisions as full commit IDs. Under `environment` a name has the
variable's value, as the runner recorded it behind its release overrides,
where it is one of `RUSTFLAGS`,
`CARGO_ENCODED_RUSTFLAGS`, `RUSTUP_TOOLCHAIN`, `RUST_MIN_STACK`,
`CARGO_BUILD_TARGET`, `CARGO_UNSTABLE_BUILD_STD`,
`CARGO_PROFILE_DEV_OPT_LEVEL`, `CARGO_PROFILE_DEV_DEBUG`,
`CARGO_PROFILE_RELEASE_CODEGEN_UNITS`, `CARGO_PROFILE_RELEASE_LTO`,
`LOOM_MAX_PREEMPTIONS` and `LOOM_MAX_BRANCHES`, and null where it is any other:
a pull request quotes the receipt, and such a value can be private. It stands
in the leg's own `artifact.json`, which no pull request quotes. A quoted flag
can hold private text, so look at it before you share a receipt. `environment`
is
null where that file holds no object of texts under the name. The command
repeats the run under that environment and names none of it: a case that is
proven under `RUSTFLAGS`
or another toolchain needs them set again ahead of the command. The base verdict reads the same attempt bytes that the
receipt hashes. A leg with a file that cannot be read holds none of the three
files: no path and no SHA-256 of its `artifact.json`, no SHA-256 of an attempt
output, and under `evidence_error` the one error, which names that file. So
one file past its bound costs the receipt the leg's two other files as well.
A refused run writes its receipt with the legs that ran; the
head leg runs only on a red base. The stderr line `receipt: PATH` names the
file. The run directory and the file are created exclusively, so an existing
entry at either path makes the creation fail and stays as it is. The command
trusts `--artifacts` and each of its parents as given: a user who can write
one of them can replace the run directory, send the runner's writes by name
into files the invoking user owns and supply the evidence the receipt
digests, so `--artifacts` names a directory only the invoking user controls.

Exit 0 is proven, printed as `red-green: ID failed on BASE with "TEXT" and
passed on HEAD` after `receipt.json` is written. Exit 1 is refused, printed as
`red-green refused: REASON`; a build directory, a receipt directory or the
run's directory under the temporary directory that cannot be created and a
receipt that cannot be written are refusals. A Git that cannot start before
the run directory exists, and any other failure outside these outcomes exit 1 with one
line `red-green: MESSAGE` on stderr. Result lines and the stderr lines that
name a path escape control characters, and each stream is written as UTF-8.
Exit 120 is a result or refusal line that cannot be written to stdout, with
`red-green: standard output: ERROR` on stderr; a receipt written before it
keeps its result. Help that cannot be written exits 1 with the same stderr
line.
Exit 2 is rejected input, printed on stderr as `red-green rejected: REASON`
and found before any worktree or build: an option with no value or an empty
one, or a `--carry` that names no path; a set `GIT_DIR`, `GIT_WORK_TREE`,
`GIT_INDEX_FILE`, `GIT_COMMON_DIR` or `GIT_OBJECT_DIRECTORY`, which would
point the leg worktrees at another repository or index; a `.cargo`,
`.cargo/config.toml`, `.cargo/config`, `rust-toolchain` or
`rust-toolchain.toml` in the temporary directory or its ancestors, which Cargo
or rustup in a leg worktree would read, that another user owns or can write,
judged by the owner of the entry, by the owner and the group and world write
bits of the file or directory it resolves to, and by the directories that
resolving it passes through, every link on the way followed, or one of those
directories that a user other than the invoking user and root owns or that its
group or all users can write, where such an entry could appear while the legs
run; a start with SIGCHLD ignored, under which no child's exit can be read; a
build directory, or an ancestor of it, that such a user owns or that its group
or all users can write, where the files the legs build and run could be
replaced; an invoking directory outside a Git checkout; an invoking directory
at or below the checkout's top where no directory from it up to that top
holds a `.git` entry and a repository stands above that top, as in a copy of
the tree inside another checkout, or where Git prints a top level outside that top; an
unknown revision; a
head or a named base for which Git prints anything but one full lowercase
object ID and one line feed, the base's of the head's length, as Git does for
a negated revision `^REV`;
without `--base`, a clone in which Git reads no ref named exactly
`refs/remotes/origin/main`, a read of that ref that Git ends with a failure, a
reply of that read that is anything but one such ID of the head's length and
one line feed, a head with no merge base with
the ref's commit, a merge base that Git ends with another failure, and a
merge base that Git prints as anything but one such ID and one line feed; a
base that is the
head or not its ancestor, since a receipt compares a commit with the history
that fixed it; a carried path the head does not hold as a regular file; a head
whose changes from the base all lie in carried paths or in base paths the
overlay of those replaces, since both legs would then run the same tree; an
empty or whitespace-only `--expect`, which every output holds, or one that is
part of the test ID, which framing lines print; a watchdog that is not a
positive number of seconds up to 9223372036; a receipt, build or temporary
directory whose symlinks loop, the temporary directory's rejection reading as
that of a receipt or build directory; and a receipt directory the runner's one-line UTF-8
`artifact:` announcement cannot name. Argument syntax errors exit 2 with the
usage message.

The checks on the temporary directory and the build directory cover the
directories in which this command places the code the legs run. The legs run
the toolchain the invoking environment provides, through `PATH`, `--cargo`,
the Cargo home and the rustup home, and the command examines those locations
only where they are entries of the temporary directory's ancestors.

The invoking checkout keeps its index and working tree. The legs run in
worktrees of two commits: where `git status --porcelain --untracked-files=no`
succeeds there and prints anything, the command says once on stderr that
tracked changes of this checkout are not copied into the two worktrees that
the legs run in, and goes on. Where stderr does not take that line whole, the
command exits 1 there with `red-green: standard error: ERROR` and runs no leg,
so no part of the line stands ahead of the line `receipt: PATH`. An open
change can still reach a leg by another
way: through a wrapper of the checkout that `--cargo` names, or through the
command itself, which the launcher builds from the checkout. The look comes
behind the checks on the input, so a run that those reject says nothing of it,
as one whose base is the head or whose carried file no commit holds. A
failure of the look that returns stops nothing. Like the other looks at Git,
this one has no time limit.
Git writes no refreshed index for the look; a filter that
the repository configures still runs. The worktrees are
removed on exit by their own paths, and the temporary directory by a walk by
directory descriptors that follows no link and leaves a directory more than 512
levels below it in place. SIGTERM, SIGHUP and SIGINT are recorded
whatever disposition the command inherited, the first of them counting, and
the command reads the record between its steps and at pauses of at most 20 ms
while it waits. On a signal before the legs end, the command sends a running
runner SIGTERM, which stops the runner's supervised process group, waits for
the runner to exit and both its streams to end, removes the worktrees and
exits 128 plus the signal number with no result line and no `receipt.json`.
Where the runner answers that SIGTERM with exit 2 and a verdict that opens
with `rejected input: supervise: the group of`, its supervised group could
not be stopped: the command removes the worktrees and exits 1 with the line
`red-green: the runner could not stop its process group: VERDICT`. A
Git step before the legs end, outside the steps named below, is killed on a
signal. A signal that
lands while the temporary directory, a worktree or the overlay is being
created, or while the runner is being started, takes effect once that step
returns, and one recorded by the end of any other step takes effect ahead of
that step's failure. A signal that lands once a runner has exited and both its streams
have ended waits until the command has judged that leg: it takes effect before
a head leg starts, and a run whose last leg has ended finishes. One that lands
after a runner's exit while a stream is still open ends the run at once and
signals no process. Each pause of a runner's wait reads the runner's exit and
the end of both its streams before the record: a pause that finds the runner
exited and both streams ended takes the leg to its judgment, whatever the
record gained since the pause before, and one that finds a signal otherwise
acts on it as above. The waits for the lock and for a runner have no
deadline: the lock's ends at the holder's release or a signal, and a runner's
at its exit and the end of both its streams. Once the legs end, the command
ignores SIGTERM, SIGHUP and SIGINT, and the Git children that remove the
worktrees start with them ignored. SIGXFSZ is caught from the start by a
handler that does nothing, so a write past the file size limit fails and
reaches the refusals, and every Git child and runner starts with SIGXFSZ at
its default action.
