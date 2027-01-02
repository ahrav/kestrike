`check` checks a step record of RB-activation against the runbook at a commit. `revisions` holds
the row `Revision` of each failover runbook that a commit changed above the row at a base commit.
The text up to the paragraphs on `revisions` is of `check`.

The marked step is the one step of `docs/runbooks/failover/RB-activation.md` whose Effect item
holds `TWO-PERSON-REQUIRED`: the runbook's two-person decision, which no agent runs and no agent
signs. A record that passes the strict check holds evidence for each step ahead of the marked step
and carries no signature but one of a person the operator file lists for a role slot of the marked
step. The tool reads a record's form, its completeness and its signers. It resolves no run, no
decision and no commit that the record cites, and it credits no signature: a pass shows that each
signer's name stands in that file's list for a role slot, and proves neither who wrote the name
nor that a reread took place.

The runbook is read from Git's object store at REV, in the repository that Git selects from the
working directory and the caller's Git environment: the stored objects, whatever the repository
says of replace refs, and the entry at the runbook's path a regular file of at most 4194304 bytes.
No Git child fetches: an object that a partial clone lacks leaves the runbook unread.
The tool trusts the object store for that file's object: it holds the bytes Git hands over to
neither the object id that the commit's tree lists nor the size that Git's listing of the entry
gives for that object.
A REV that holds a colon is refused ahead of any Git child, whatever it names: a path behind a
colon selects a tree, a file or a submodule's commit, and the tool holds a record to no commit
that a path selects. Name the commit by a revision without a colon.
From a working directory at or below the checkout's top, the top of the checkout whose launcher
started the tool, Git's search ends at that top: where Git then finds no repository the runbook
stays unread, as in a copy of the tree that holds no `.git` entry inside another checkout.

Every number comes from that text: the steps by their headings `### Step N: Title`, counted from 1
with no gap, the marked step by its Effect item, and the revision by the header row `Revision`.
The Effect item marks its step where it holds the word whole between its commas, and nowhere
inside a longer word. The header row `Highest effect and overlays` repeats the word for the whole
runbook and marks no step; it must hold the word once and whole, at its start or behind a comma,
with ` (step N,` or ` (step N)` behind it for the marked step's number.

The tool takes a runbook in one strict form alone, so that the page a renderer of CommonMark with
GitHub's tables makes of the runbook and its raw lines agree on the step headings, on each step's
items and on the header table's rows: the tool reads as a step's text what the page shows as that
step's text. One check holds the whole text to the form ahead of any reading. A runbook outside
the form is unread, by a line that reads `line N: ` and the construct, N counted from 1 with a
line feed, a carriage return ahead of one or a carriage return alone as a line's end. The form's
table closes this help.

The role slots of the marked step are the backticked names in braces of its Action item. A slot
repeated counts once, and a slot is of visible ASCII characters alone, so that no slot stands in
two spellings that the page shows alike. Every other backticked span of the item, a command word
or the blocking phrase `TBD - BLOCKS EXECUTION` among them, is text of the item: the tool reads no
word of the runbook as a person.

`--operator FILE` names the operator file, which stays outside the repository and binds each role
slot to persons. FILE names a regular file, behind any symbolic link, that holds one JSON object of
at most 16777216 bytes in which no object repeats a key. For each role slot of the marked step's
Action item the object holds a member under the slot's name: a list of one or more persons, by the
names they sign with, each a text of visible ASCII characters, with no blank and no brace, and
each once, a letter's case set aside. A pager's name, a group's name or any other value in the
list's place binds no signer. Two slots' lists may hold the same person, and the lists hold two persons or more
between them. Every other member of the object is not read. Without `--operator` every signer is
refused.

FILE names a regular file, behind any symbolic link, that holds the record: one JSON object of at
most 16777216 bytes in which no object repeats a key:
- `runbook`: `path`, the runbook's path from the tree's top; `revision` and `marked_step`,
  integers from 0 up and below 2^64, as each integer named here; and `commit`, the commit the
  record was written against.
- `steps`: a list with one member for each step ahead of the marked step: `step`, an integer;
  `title`; `taken_at`, the commit the step read; `precondition`, an object of `holds`, true or
  false, and `reading`; `result`; `evidence`, a list; and `prepared_by`. A `result` reads
  `holds`, `precondition-false` or `blocked` for a step that is closed, `part` for a step
  satisfied in part and `open` for a step that is not satisfied. An evidence entry is an object
  with `shows` and one of two forms: a counted exercise run, whose `record` reads
  `exercises.jsonl` beside `run`, a text or an integer from 0 up and below 2^64, and no `id`; or
  a ruled decision, whose `record` reads `decisions.jsonl` beside `id`, a text, and no `run`.
- `step11`: the marked step's member, under that key whatever the step's number, since the
  record's other reader, outside this repository, reads it there: `step`, an integer; `record`;
  `decides`, what the two persons decide; `handed_to`, a list of the role slots the record is
  handed to; and `signed_by`, a list of the signers' names.

Every other member named here is a text that holds more than white space. White space is Unicode's
and U+001C to U+001F. A member the form does not
name is not read, but for two: a member `step` with a number behind it under another key than
`step11`, which leaves the record unread, and a member `signed_by` on a step ahead, which is
refused.

Exit 0 prints one line on standard output:
- `handed over`: the strict check passed and `signed_by` is empty.
- `two-person`: the strict check passed, no step ahead of the marked step reads `blocked`, and
  `signed_by` holds two names that differ by more than a letter's case, each in the operator
  file's list for a role slot of the marked step's Action item, with one of the two in each
  slot's list.
- `partial: closed A; in part B; open C`, with `--partial` alone: every step's member present
  passed, and the member `step11` is present and passed. The lists hold the numbers of the steps
  ahead of the marked step, `none` for an empty list; a step with no member counts as open. With
  `--partial` a pass prints this line whatever the record holds, so no record prints
  `handed over` or `two-person` under it. A partial pass shows the member `step11` present, and
  unsigned while a step ahead is not closed; it shows nothing of a member under another key,
  which the form does not name and the tool does not read.

Exit 1 prints one line on standard error for each rule the record breaks, each naming its step or
its signer:
- a `path`, a `revision` or a `marked_step` of `runbook`, or a `step` of `step11`, that differs
  from the runbook at REV;
- a member of `steps` whose `step` is no step ahead of the marked step, which gets that one line
  and is not held further, a step that stands twice, which gets that one line and whose members
  are not held further, and a `title` that differs from the step's heading;
- a member `signed_by` on a step ahead of the marked step, whatever it holds;
- a `result` outside the five words; `holds` beside a precondition that reads false, and
  `precondition-false` beside one that reads true;
- an evidence entry of neither form, and a closed step with no evidence entry; a step that reads
  `part` or `open` may stand with none. An entry that is no object, or whose `shows` or `record`,
  or the `run` or `id` of its form, is absent, blank or of another type, has neither form. A step
  with several such entries gets one line that counts them;
- a `handed_to` that holds other than each role slot of the marked step's Action item once, with
  or without its braces, so a person's name among them;
- a signer that is no person the operator file lists for a role slot of the marked step's Action
  item, so every agent and, without `--operator`, every signer; signers other than two different
  persons, a single signer and two names that differ by a letter's case alone among them; two
  listed signers where a slot's list holds neither, which gets one line for that slot; and two
  listed signers at a runbook whose marked step's Action item names other than two role slots.
  The first eight signers that are no persons are named and one line counts the rest; past eight
  signers the line on their count gives the count in place of their names;
- a `signed_by` that holds a name while a step ahead of the marked step reads `blocked`, in both
  modes, with the steps named: the runbook keeps the gate shut at a blocked step;
- a `signed_by` that holds a name while a step ahead of the marked step is absent or reads `part`
  or `open`, in both modes: the two persons sign behind the steps ahead;
- a record with no member `step11`, in both modes;
- without `--partial`: a step ahead of the marked step that is absent or reads `part` or `open`.

Exit 2 prints one line on standard error where the record, the runbook or the operator file gives
no reading:
- an operator file that is absent, is no regular file, cannot be read, holds more than 16777216
  bytes, is no UTF-8 text or no JSON object, repeats a key, holds no member for a role slot of the
  marked step's Action item or one that is no list of the form above, or whose lists hold one
  person between them. The line names the file's path, the role and the form, and prints no value
  of the file;
- a FILE that is absent, is no regular file (a directory, a FIFO, a device), cannot be read, holds
  more than 16777216 bytes, is no UTF-8 text, is no JSON object as the crate's reader takes one
  (nesting up to 1000 levels, an integer of up to 4300 digits, none of the constants `NaN`,
  `Infinity` and `-Infinity`, and no number beyond a double's range, such as `1e999`), whose JSON
  tree takes more memory than the reader may reserve, repeats a key, holds a member `step` with
  a number behind it under another key than `step11`, or holds a member other than `step11`,
  outside an evidence entry, that is absent, or one that is blank, a text with a lone surrogate,
  an integer outside 0 to 2^64 - 1 or of another JSON type than its form. The tree's reservation
  is the one the tool answers with a status: behind it the tool copies the texts it keeps, of a
  record of at most 16777216 bytes, and a copy the allocator refuses ends the process;
- a REV that holds a colon; a REV that names no single commit, a commit without the runbook as a
  regular file of UTF-8 text (a symbolic link at its path is none, and neither is an entry whose
  object is no blob), a runbook whose object the store lacks or of more than 4194304 bytes, Git
  that fails, and a start with SIGCHLD ignored or set to leave no child to wait for, or one in
  which SIGXFSZ cannot be caught;
- a runbook outside the strict form, by its line and its construct; and a runbook in the form
  that holds more than 256 steps or more than 256 code spans in the marked step's Action item,
  role slots and other code alike, no header row `Revision` or `Highest effect and overlays`, a
  revision that is no number, a step with no Effect item or with one that holds the word inside
  a longer word, no marked step or more than one, a header row `Highest effect and overlays`
  that does not hold the word once and whole, at its start or behind a comma, with ` (step N,`
  or ` (step N)` behind it for the marked step's number, or a marked step with no Action item,
  with a code span of that item that holds a brace and is no name in one pair of braces, of
  visible ASCII characters alone, with no role slot at all, or with two role slots that are one
  handle, case set aside.

`revisions` judges the result of a join against the commit it lands on. It compares two trees, that
of the head, which `--commit` names, and that of `--base`: each `docs/runbooks/failover/RB-*.md`
that both hold with different bytes reads a header row `Revision` at the head above the one at the
base. Name as the base the commit that the join lands on, such as its first parent, and no fork
point: two branches that each raise a runbook from one number to the next join with no conflict,
and that join stands above the fork point and not above the branch it lands on. The row is read
from the header table as a page shows it, so a runbook outside the strict form is compared as well:
the table opens with the cells `Row` and `Content` behind a first line that opens with `# ` and one
or more blank lines, and it ends at a blank line, where another block starts, such as a heading or a
fence, or at the count of cells where a page ends a table. A row behind that end is no row of it. A
mark of a figure that stands directly above the table, as `<!-- figures: bound -->`, is no line of
the text, as for `readiness check`. A runbook that one of the two commits lacks, as behind a rename,
is not compared. Where the row at the base gives no number, every number at the head stands above
it. Both commits are read from Git's object store as `check` reads one.

The word has four limits: it reserves no number among open branches, so two of them can hold one
number until the second is joined; it recovers no undercount that the base holds; it judges
nothing of a runbook beyond that row of its header table; and it compares the head with the one
base it is given, so a join that stands above the commit it lands on passes whatever number the
branch that came in holds.

Its exit 0 prints one line on standard output: the count of the runbooks it compared, 0 among them,
and the base's commit. Its exit 1 prints one line on standard error for each runbook whose row at
the head is equal, lower or no number: the file's path and what the row reads at both commits. Its
exit 2 prints one line on standard error where the two commits give no comparison: a REV that holds
a colon or names no single commit, a head that does not reach the base and so is no result of a
join onto it, a changed runbook whose entry at one of the two commits is no blob, such as a
directory of its name, is absent from the store or holds more than 4194304 bytes, Git that fails,
and a start with SIGCHLD or SIGXFSZ as above. A name of the directory is its bytes, whatever they
are: one that is no UTF-8, or that holds a line feed, is compared as any other. A line writes each
quote, each backslash and each byte outside printable ASCII of a path as an escape, such as `\xff`
or `\n`, so the lines of two runbooks never read alike.

A refused command line prints the usage and the refusal with the same status. A line of standard
error holds at most 1024 characters of its sentence and the count of those left out, so a long
value of the record fills no stream. A write to either stream that returns an error ends with
status 120 in place of any other status; the tool starts with SIGPIPE ignored, so a write to a
pipe that no one reads is such an error.

optional arguments:
  -h, --help     show this help message and exit

optional arguments of `check`:
  --record FILE  the step record
  --commit REV   the commit whose runbook the record is held to; HEAD where none is given
  --operator FILE  the operator file that lists the persons of each role slot
  --partial      check the steps the record holds so far, and print `partial` for a pass

optional arguments of `revisions`:
  --base REV     the commit that the head was joined onto
  --commit REV   the head; HEAD where none is given
