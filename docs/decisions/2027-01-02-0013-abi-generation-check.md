# 2027-01-02. The tool `abi-generation` compares two commits for the rule on the C interface's version: an author's check, proposed as an entry of the landing gate

`bash scripts/tool.sh abi-generation [--base BASE]` compares `HEAD` with its
merge base with BASE, `origin/main` by default. Where a pin of the C interface
differs between the two, `KESTRIKE_ABI_VERSION` of the header is greater at
`HEAD`, or the tool exits 1 and names each pin that differs with the two
numbers. A number below the base's exits 1 whatever else holds, and so does a
pin that does not read at one of the two commits. A number that moves up with
no pin changed passes: a generation may move for a change of meaning that no
pin shows. The tool is an author's check, run by hand ahead of a push. It is
proposed as an entry of the landing gate, for each merge of a landing against
that merge's first parent:
`bash scripts/tool.sh abi-generation --base HEAD^1`. The gate does not run
that entry, and the gate's table says so.

Reason: the ruling of 19 December 2026 on the C record's two head words says
that the number "moves in every change that moves a committed ABI literal, a
row of that table or the list of exported names, also where the record's size
stays the same". The library's start refuses a caller whose record holds
another number than the library's, so a pin that moves under an unmoved number
reaches a program built against the earlier header with no refusal. Each case
of the crate's two ABI targets, `abi` and `c_abi`, reads one tree, and the
rule is about two commits, so a change that moved a row and left the number
passed every case.

**What is compared: everything the ruling's sentence names.** Three files,
each read from Git's object store at both commits, as the regular file the
commit's tree lists at the path and by that file's blob:

- `crates/kestrike-c/tests/abi/layout.aarch64`, the committed rows, byte for
  byte.
- `crates/kestrike-c/include/kestrike.h` as a compiler takes its text: a
  backslash at a line's end joins the next line, a comment is one blank, a run
  of blanks is one blank, a directive ends at its line's end and every other
  line end is a blank, and a string or a character constant keeps its bytes.
  The line that defines the number stays at its place without its digits, so
  a number that moves alone is no changed pin and a definition that moves to
  another place is one.
- `crates/kestrike-c/tests/abi.rs`, in four items: the table of values
  `VALUES`, the rows no Rust item reads `LITERAL`, the calls' types `CALLS`
  and the list of exported names `EXPORTS`. Each is compared as its tokens,
  from `const` to the `;` that ends it, through the tools crate's reader of a
  Rust text's tokens: a comment and a blank are no token.

The table is the committed ABI table of the ruling, and a row of it has three
parts: the name, the number and the Rust reading. A row that gains its reading
and leaves `LITERAL` is a moved row, though the header's definitions and the
committed rows stay as they are: the library then writes a value that it did
not write before, and a caller built against the earlier header passes the
start's check of the two head words. The C guide records that the number
moved to 3 with the change that gave the containment's outcome and its cause
their readings. The two one-tree targets hold each tree to itself and see no
such transition.

**Why the items and not the file.** The rest of
`crates/kestrike-c/tests/abi.rs` is the cases that read the tables: a change
of a case moves no pin, and a comparison of the file's bytes would be red for
each of them.

**What the tool does not read.** A change of meaning that moves no pin: what
the function that a row's reading names returns, what the macro that reads the
rows makes of a row, and what a comment of the header promises a caller. The
tool is green for such a change, and so it is no exemption: the reviewer reads
it, and the author moves the number with it. The tool also reads no file that
the header includes, no definition that a compiler's command line gives, and
not what a checkout's filters make of a file; a constant that takes its value
from `__LINE__` moves with a line added above it, which the normal form does
not show.

**A known false red.** Two headers of one normal form are one header to a
compiler. The reverse does not hold: a blank that joins or leaves between two
tokens, as in a declaration spaced anew, is a difference, and the tool is red
for it without the number. The number does not move for it; the cure is to put
the spacing back, and the red's line for the header says so. A comparison of
tokens would need a C lexer in the tool, and was not built: the header is
spaced by hand and by no formatter, so such a change is rare and its cure is
one edit.

**A pin the tool cannot read is no pass.** Where one of the three files is no
regular file of a commit's tree, as an absent path, a directory, a link and a
submodule, or is no text, the tool exits 1 and names the file and the commit,
also where the other commit holds the same and also where the number moves up:
two files that are both absent are not two equal pins. The header is held to
the forms in which the normal form is what a compiler reads. A carriage
return, a trigraph, a backslash with blanks behind it at a line's end, a quote
directly behind a name or a number, a directive opened with `%:` and a file
named otherwise than by `#include` with one plain name are each refused by
name: in each a compiler can read code where the tool's reader reads a comment
or a blank, so a change could pass unseen. The number has one definition, a
`#define` of the name as an object with one number from 1 to 4294967295 in
plain decimal digits, outside every condition but the header's guard, and no
`#undef`: the record's second head word holds no greater number, zero is the
number no generation holds, and a definition under a condition is not the
number every caller reads. An item of the table reads where the file holds
exactly one `const` of its name, at the file's top and under no attribute, and
where its rows stand in its value; a reader that took the first item of a
name, or the tokens of a path to another constant, would compare what the
build does not use. A reader that dropped what it could not read and compared
the rest would pass a definition hidden behind an open comment.

**A pin that moves on purpose goes through by a change of the tool.** Where a
file of the three moves to another path, or an item to another file, the older
commit holds nothing at the new place, and the tool ends at 1 whatever the
number does. A list of older places was weighed and not built: no pin moves
today, and a second place that no case can reach would stand untested. The
change that moves a pin brings the tool's change with it, so that the tool
reads each commit at the place that commit holds, and that change of the tool
is read for that by itself. The tools guide states this, and which change
ends the state of a landed file that the tool refuses.

**Every Git the tool starts reads what the repository stores.** The tool
starts each Git under the settings of `no-python`'s reads: a replace ref gives
no other object than the stored one, also under the repository's
`core.useReplaceRefs=true`, a graft file gives a commit no other parents, and
a partial clone fetches nothing. The verdict is on the two commits the report
names and on no file of the work tree.

**Two commits with no shared history get no verdict,** with exit 3, which is
neither the pass's status nor the red's and no status of the launcher. A
caller takes it as no pass: a run that cannot compare has checked nothing.
Exit 3 does not show that two histories are unrelated, since a shallow clone
can hold both commits and not their shared ancestor. Where two commits have
more than one merge base, the tool compares with the one Git names, and the
report states it.

**A report that is not delivered is no pass.** The report goes to standard
output by a write whose error is the run's own, and a standard output that is
full, closed or was closed at the start ends the run at 120.
**Where it runs: at an author's hand, and nowhere else today.** Three places
were weighed for a run that no author starts.

- No hosted job. A job of its own is a workflow file below `.github/`, and a
  change of a file there asks a review that an unattended landing does not
  get.
- No row of the pre-push hook. The hook's table of rows,
  `crates/kestrike-tools/src/hook/table.rs`, stands under `frozen_paths` of
  `chaos/project.yaml`, and a frozen path changes by the chaos contract's
  route alone. A row of the hook is a later change by that route.
- The landing gate, as a proposal. The rule is about what a landing changes,
  and [the gate](../agents/ci.md#a-landing-gate-outside-the-workflow) checks
  out each merge of a landing and reads it against its first parent, as its
  commands with `--base HEAD^1` do. The table of that section names the
  tool's entry in a row of its own, in the words the table has for an entry
  that the gate does not run: the gate's own list of commands stands outside
  the tree, and this change adds no command to it. The entry becomes a check
  when the owner of that list adds the command, reads its status at each
  reserved merge and holds the publication on a status other than 0.

Until then the rule has no check that runs without an author: the guides say
so, and name the tool as an author's check and the gate's entry as proposed.

**What the proposed entry compares.** At a merge of a landing `HEAD` is the
merge and BASE is its first parent. The merge base of a merge with its first
parent is that parent, so the tool compares what lands with the `main` it
lands on, and in a landing of several pull requests each merge with the merge
ahead of it. The comparison of a pull request's own head with its merge base,
which an author's run with no operand makes, is green for a head that moves a
pin and the number from 6 to 7 where `main` has moved another pin and the
number from 6 to 7 since that merge base: Git joins the two equal lines of the
number with no conflict, and two changes then share one generation. The merge
against its first parent reads that pair red. No check reads it red today.

**An interface change is undone forward.** A plain revert of a change that
moved a pin and the number brings the older number back, which the tool
refuses. The three files stand in the list of
[Publishing first](../agents/ci.md#publishing-first) of files that move only
forward: undoing an interface change takes a greater number and not the older
one.

**What this leaves.** A pull request shows no red for a forgotten number
unless its author ran the tool, and the author's run does not read a pin that
`main` has moved since the branch left it. No case ties the table's row to the
gate: `each_row_outside_the_suite_stands_in_the_table_of_the_landing_gate` of
`crates/kestrike-tools/src/hook_tests.rs`, the case that reads the table,
walks the rows of the pre-push hook, and the tool is no row of the hook. The
tool moves no pin and not the number, and no record of the obligation catalog
states the rule; this change adds none.

The cases: `crates/kestrike-tools/tests/abi_generation.rs` makes its commits
in a scratch repository for each row of the rule and starts the built tool on
them. One case plays the change of the containment's two rows as two small
trees, red with the number left and green with it raised, and one joins two
changes that share one number and reads their merge red against its first
parent. `header_tests.rs` and `table_tests.rs` under
`crates/kestrike-tools/src/tools/abi_generation/` hold the two readers to
pairs of texts, each row with the reader it rejects.
