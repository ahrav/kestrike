# 2027-01-02. The tool `abi-generation` holds the C interface's version to its pins between two commits, at an author's own run and as an entry of the landing gate

`bash scripts/tool.sh abi-generation [--base BASE]` compares `HEAD` with its
merge base with BASE, `origin/main` by default. Where a pin of the C interface
differs between the two, `KESTRIKE_ABI_VERSION` of the header is greater at
`HEAD`, or the tool exits 1 and names each file that differs with the two
numbers. A number below the base's exits 1 whatever else holds. A number that
moves up with no pin changed passes: a generation may move for a change of
meaning that no pin shows. The check has two places. An author runs the tool
with no operand ahead of a push that changes the header or the committed
rows. The landing gate takes it as an entry for each merge of a landing,
against that merge's first parent:
`bash scripts/tool.sh abi-generation --base HEAD^1`. The gate's table says
whether the gate runs that entry.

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
neither the pass's status nor the red's and no status of the launcher. A
caller takes it as no pass: a run that cannot compare has held nothing.

**Where it runs: an author's own run and the landing gate.** Three places
were weighed.

- No hosted job. A job of its own is a workflow file below `.github/`, and a
  change of a file there asks a review that an unattended landing does not
  get.
- No row of the pre-push hook. The hook's table of rows,
  `crates/kestrike-tools/src/hook/table.rs`, stands under `frozen_paths` of
  `chaos/project.yaml`, and a frozen path changes by the chaos contract's
  route alone. A row of the hook is a later change by that route.
- The landing gate. The rule is about what a landing changes, and
  [the gate](../agents/ci.md#a-landing-gate-outside-the-workflow) checks out
  each merge of a landing and reads it against its first parent, as its
  commands with `--base HEAD^1` do. The table of that section names the
  tool's entry in a row of its own, in the words the table has for an entry
  that the gate does not run yet: the gate's own list of commands stands
  outside the tree, and this change adds no command to it.

**What the gate compares.** At a merge of a landing `HEAD` is the merge and
BASE is its first parent. The merge base of a merge with its first parent is
that parent, so the tool compares what lands with the `main` it lands on, and
in a landing of several pull requests each merge with the merge ahead of it.
The comparison of a pull request's own head with its merge base, which an
author's run with no operand makes, was not taken for the gate. It is green
for a head that moves a pin and the number from 6 to 7 where `main` has moved
another pin and the number from 6 to 7 since that merge base: Git joins the
two equal lines of the number with no conflict, and two changes then share
one generation. The merge against its first parent reads that pair red.

**What this leaves.** The road gives no red ahead of the gate. A pull request
shows none for a forgotten number unless its author ran the tool, and the
author's run does not read a pin that `main` has moved since the branch left
it. The gate's entry reads both, at the landing and not ahead of it, and only
once the gate's own list holds its command. No case holds the table's row to
the gate: `each_row_outside_the_suite_stands_in_the_table_of_the_landing_gate`
of `crates/kestrike-tools/src/hook_tests.rs`, the case that reads the table,
walks the rows of the pre-push hook, and the tool is no row of the hook. The
tool moves no pin and not the number, and no record of the obligation catalog
states the rule; this change adds none.

The cases: `crates/kestrike-tools/tests/abi_generation.rs` makes its commits
in a scratch repository for each row of the rule and starts the built tool on
them, and one case joins two changes that share one number and reads their
merge red against its first parent;
`crates/kestrike-tools/src/tools/abi_generation/header_tests.rs` holds the
normal form to what a compiler does with pairs of texts.
