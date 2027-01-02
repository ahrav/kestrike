# 2027-01-02. The tool `abi-generation` holds the C interface's version to its pins between two commits, as a hosted job of its own

`bash scripts/tool.sh abi-generation [--base BASE]` compares `HEAD` with its
merge base with BASE, `origin/main` by default. Where a pin of the C interface
differs between the two, `KESTRIKE_ABI_VERSION` of the header is greater at
`HEAD`, or the tool exits 1 and names each file that differs with the two
numbers. A number below the base's exits 1 whatever else holds. A number that
moves up with no pin changed passes: a generation may move for a change of
meaning that no pin shows. The workflow `.github/workflows/abi-generation.yml`
runs the tool in one job.

Reason: the ruling of 19 December 2026 on the C record's two head words says
that the number "moves in every change that moves a committed ABI literal, a
row of that table or the list of exported names". The library's start refuses
a caller whose record holds another number than the library's, so a pin that
moves under an unmoved number reaches a program built against the earlier
header with no refusal. Each case of the crate's `abi` target reads one tree,
and the rule is about two commits, so a change that moved a row and left the
number passed every case.

**What is compared.** Two files, read from Git's object store at both commits:

- `crates/kestrike-c/tests/abi/layout.aarch64`, the committed rows, byte for
  byte.
- `crates/kestrike-c/include/kestrike.h` as a compiler takes its text: a
  backslash at a line's end joins the next line, a comment is one blank, a run
  of blanks is one blank, a directive ends at its line's end and every other
  line end is a blank, and a string or a character constant keeps its bytes.
  The line that defines the number is left out, so a number that moves alone
  is no changed pin.

**What is not compared.** The tables of the `abi` target, `VALUES`, `CALLS`
and `EXPORTS` of `crates/kestrike-c/tests/abi.rs`. The target holds each row's
name and number, each call's types and each exported name to the header at
every commit, so none of them moves while the header stands. The third part of
a row of `VALUES`, its Rust reading, and the list `LITERAL` can move with both
files unchanged and the target green, and they are compared in no form: they
name which item of the library the target reads for a number, a C caller reads
nothing of them, and a number moved for them would make every caller rebuild
for nothing.

**A known false red.** Two headers of one normal form are one header to a
compiler. The reverse does not hold: a blank that joins or leaves between two
tokens, as in a declaration spaced anew, is a difference, and the tool is red
for it without the number. The number does not move for it; the cure is to put
the spacing back, and the red's line for the header says so. A comparison of
tokens would need a C lexer in the tool, and was not built: the header is
spaced by hand and by no formatter, so such a change is rare and its cure is
one edit.

**A header the tool cannot read is no pass.** A header that one of the two
commits lacks, a comment or a literal that is not closed, and a header in which
no line or more than one defines the number, or the one line gives it another
value than one decimal number, exit 1 with the file and the commit. So do rows
that one commit holds and the other lacks. A reader that dropped what it could
not read and compared the rest would pass a definition hidden behind an open
comment.

**Two commits with no shared history get no verdict,** with exit 3, which is
neither the pass's status nor the red's and no status of the launcher. The
hosted job fails on it: a job that cannot compare is no pass.

**Where it runs: a hosted job, and no row of the pre-push hook.** The hook's
table of rows, `crates/kestrike-tools/src/hook/table.rs`, and
`.github/workflows/agent-checks.yml` stand under `frozen_paths` of
`chaos/project.yaml`, and a frozen path changes by the chaos contract's route
alone. A workflow file of its own changes no frozen line, as the workflow
`tracker-references` shows. A row of the hook is a later change by that route;
until then a writer runs the tool by hand ahead of a push, as "Changing the
interface" of `docs/agents/c-interface.md` says.

The job stands on the pull-request and push path, which
[Lane admission](../agents/ci.md#lane-admission) closes to anything long
without a reason. The reason: the rule is about what a landing changes, so its
check has to read a change ahead of the landing; and the job is short. It
starts only for a change of the header, of the rows, of the tool's own files
or of the workflow file, builds the tools without optimization or debug
information as the job of `tracker-references` does, makes a few reads of Git,
and stands under that job's time limit. It restores no compilation data: it
runs for few changes, and each run builds the tools anew.

**What the job compares.** The job fetches the whole history, since the tool
takes a merge base. On a push to `main` BASE is the commit `main` held ahead
of the push. On a pull request the checkout is the merge of the pull request
into `main`, and BASE is that merge's first parent: the job compares what
would land with the `main` it would land on. The comparison of the pull
request's own head with its merge base was not taken. It is green for a head
that moves a pin and the number from 6 to 7 where `main` has moved another pin
and the number from 6 to 7 since that merge base: Git joins the two equal
lines of the number with no conflict, and two changes then share one
generation. The merge against its first parent reads that pair red ahead of
the landing. A step of the job ahead of the tool ends the job red where a pull
request's checkout is no merge of two commits, so a later change of the
checkout's ref cannot narrow the comparison to one commit in silence.

**What this leaves.** A check that ran ahead of a landing on `main` is not run
again by that landing. A pull request that read green over an earlier `main`
can land after `main` has moved a pin, and the run on the push to `main` then
reads the pair red behind the landing. The tool moves no pin and not the
number, and no record of the obligation catalog states the rule; this change
adds none.

The cases: `crates/kestrike-tools/tests/abi_generation.rs` makes two commits
in a scratch repository for each row of the rule and starts the built tool on
them, holds the workflow's text and runs the script of its guard step;
`crates/kestrike-tools/src/tools/abi_generation/header_tests.rs` holds the
normal form to what a compiler does with pairs of texts.
