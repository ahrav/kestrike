Check a step record of RB-activation against the runbook at a commit.

The marked step is the one step of `docs/runbooks/failover/RB-activation.md` whose Effect item
holds `TWO-PERSON-REQUIRED`: the runbook's two-person decision, which no agent runs and no agent
signs. A record that passes the strict check holds evidence for each step ahead of the marked step
and carries no signature but one of a person the marked step names. The tool reads a record's
form, its completeness and its signers. It resolves no run, no decision and no commit that the
record cites, and it credits no signature: a pass says that a signer's name is one the marked step
names as a person, and nothing of who wrote it.

The runbook is read from Git's object store at REV, in the repository that Git selects from the
working directory and the caller's Git environment: the stored objects, whatever the repository
says of replace refs, and the entry at the runbook's path a regular file of at most 4194304 bytes.
No Git child fetches: an object that a partial clone lacks leaves the runbook unread.
Every number comes from that text: the steps by their headings `### Step N: Title`, counted from 1
with no gap, the marked step by its Effect item, and the revision by the header row `Revision`.
A step ends at the next line that opens with `#`, whatever that line is, or at the text's end, and
an item of a step at the next line that opens with `- **`, or at the step's end. The header rows
are rows `| Name | Content |` of the text's first table. The Effect item marks its step where it
holds the word whole between its commas. The header row `Highest effect and overlays` repeats the
word for the whole runbook and marks no step; it must hold the word once, with ` (step N,` or
` (step N)` behind it for the marked step's number. The names of the marked step are the
backticked names of its Action item: a name in braces is a role slot and binds no person, and
every other name is a person. A name padded with one blank at each end is read without the two.
The tool cuts raw lines and reads no Markdown beside them, so it takes no runbook that holds
`<!--` or a line that opens a fenced block.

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
and U+001C to U+001F, in the record and in the runbook alike. A member the form does not name is
not read, but for a member `step` with a number behind it under another key than `step11`, which
leaves the record unread.

Exit 0 prints one line on standard output:
- `handed over`: the strict check passed and `signed_by` is empty.
- `two-person`: the strict check passed and `signed_by` holds two different persons of the marked
  step's Action item.
- `partial: closed A; in part B; open C`, with `--partial` alone: every member present passed. The
  lists hold the numbers of the steps ahead of the marked step, `none` for an empty list; a step
  with no member counts as open. With `--partial` a pass prints this line whatever the record
  holds, so no record prints `handed over` or `two-person` under it.

Exit 1 prints one line on standard error for each rule the record breaks, each naming its step or
its signer:
- a `path`, a `revision` or a `marked_step` of `runbook`, or a `step` of `step11`, that differs
  from the runbook at REV;
- a member of `steps` whose `step` is no step ahead of the marked step, a step that stands twice,
  which gets that one line and whose members are not held further, and a `title` that differs
  from the step's heading;
- a member `signed_by` on a step ahead of the marked step, whatever it holds;
- a `result` outside the five words; `holds` beside a precondition that reads false, and
  `precondition-false` beside one that reads true;
- an evidence entry of neither form, and a closed step with no evidence entry; a step that reads
  `part` or `open` may stand with none. An entry that is
  no object, or whose `shows` or `record`, or the `run` or `id` of its form, is absent, blank or
  of another type, has neither form. A step with several such entries gets one line that counts
  them;
- a `handed_to` that holds other than each role slot of the marked step's Action item once, with
  or without its braces, so a person's name among them;
- a signer that is no person the marked step's Action item names outside braces, so every agent
  and, at a runbook whose Action item names role slots alone, every signer; and signers other
  than two different persons, a single signer among them. Past eight such signers one line counts
  the rest;
- a `signed_by` that holds a name while a step ahead of the marked step is absent or reads `part`
  or `open`, in both modes: the two persons sign behind the steps ahead, so a record that passes
  with a step in part or open carries no signature;
- without `--partial`: a step ahead of the marked step that is absent or reads `part` or `open`,
  and a record with no member `step11`.

Exit 2 prints one line on standard error where the record or the runbook gives no reading:
- a FILE that is absent, is no regular file (a directory, a FIFO, a device), cannot be read, holds
  more than 16777216 bytes, is no UTF-8 text, is no JSON object
  as the crate's reader takes one (nesting up to 1000 levels, an integer of up to 4300 digits, and
  none of the constants `NaN`, `Infinity` and `-Infinity`), takes more memory than the reader may
  reserve, repeats a key, holds a member `step` with a number behind it under another key than
  `step11`, or holds a member outside an evidence entry that is absent, blank or of another JSON
  type than its form;
- a REV that names no single commit (one with a path behind a colon names a tree or a file), a
  commit without the runbook as a regular file of UTF-8 text (a symbolic link at its path is
  none), a runbook whose object the store lacks or of more than 4194304 bytes, Git that fails,
  and a start with SIGCHLD ignored;
- a runbook that holds `<!--` or a line that opens a fenced block, more than 256 steps or more
  than 256 backticked names in the marked step's Action item, whose header row `Revision` or
  `Highest effect and overlays` stands no single time in the first table or is no
  `| Name | Content |`, whose revision is no number, with a line that opens with `### Step ` and
  is no `### Step N: Title` with the next number, with a step that has no single Effect item or
  one that holds the word inside a longer word, with no marked step or more than one, whose header
  row names another step than the marked one or holds the word twice, or whose marked step has no
  single Action item, a backtick that opens no name, a name that is empty, has white space at an
  end or holds a brace beside a role slot's pair, no name at all, or two names that are one
  handle, case set aside.

A refused command line prints the usage and the refusal with the same status. A write to either
stream that fails ends with status 120 in place of any other status.

optional arguments:
  -h, --help     show this help message and exit
  --record FILE  the step record
  --commit REV   the commit whose runbook the record is held to; HEAD where none is given
  --partial      check the members the record holds so far, and print `partial` for a pass
