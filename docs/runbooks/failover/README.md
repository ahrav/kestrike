# Failover runbooks

This directory holds the operator procedures and investigation guides of the
EBS kestrike failover system. `index.json` lists one entry per runbook
slug, and `bash scripts/tool.sh readiness check` checks the entries against the
alarm catalog `crates/kestrike/src/failover/report/alarms.json`, as
[the readiness section of the CI guide](../../agents/ci.md) states. An alarm
row's `runbook` is the `id` of an index entry. A paging alarm is a row with
`severity: "page"`.

Read [the header and step contract](#header-and-step-contract) before you write
or change a runbook. Read [the rules every runbook follows](#rules-every-runbook-follows)
before you execute one. With a host and no page or planned action in hand, start at
[reading a host you were just given](#reading-a-host-you-were-just-given).

## Kinds of runbook

- A **procedure** (`kind: procedure`) holds the operator's acts for one
  condition or one planned action. Its steps may mutate.
- An **investigation guide** (`kind: investigation`, files `RB-route-<route>.md`;
  `check` refuses an entry whose kind is not the one its file's name states)
  covers one route class of the alarm catalog. It is READ-ONLY: it says what
  each alarm of the class means, what to read first and which procedure to
  open. A guide holds no mutating step.

A paging row whose slug is a route guide resolves to its procedure through
the guide's decision table, which names that procedure's index id.

## Rules every runbook follows

- **An alarm confers no authority.** A page names a condition for a person to
  read. It never licenses a takeover, a replacement, a retirement or a hold
  release. Every mutating act is a step of a procedure, under that step's
  approvals.
- **Observe before you act.** Read-only steps come first and each mutating
  step names the observation that licenses it (its target proof).
- **An unknown fact blocks.** A command, threshold, output or approver that
  the merged code and the owner have not fixed reads `TBD - BLOCKS EXECUTION`.
  Stop at such a step and escalate to the contact the runbook's Escalation row
  names, with the evidence read so far: the procedure cannot run past it, and a
  game-day package that exercises it cannot run.
- **A blocked shared read blocks the step.** A step whose target proof or
  action needs a read that a section of [the shared observations](#shared-observations)
  marks `TBD - BLOCKS EXECUTION` stops at that read, as a step that carries the
  mark itself does, and escalates the same way. On this tree one shared read
  carries the mark: the file that holds a host's report
  ([reading a host report](#reading-a-host-report)).
- **An unknown ownership write is read, never retried.** After a shard-record
  write whose outcome is unknown, read the shard record before any other act,
  and act on what it names ([RB-unknown-write](RB-unknown-write.md)).
- **Honor a format refusal.** A rollback or deploy refused for an incompatible
  format set ends the procedure before any host restarts.
- **Never restart the fleet cold.** No procedure creates a volume to replace a
  retained one on host evidence, and none restarts every host of a zone at once.
- **Two-person control.** A step marked TWO-PERSON-REQUIRED needs a requester
  and a different approver, each named in the evidence. Destructive cleanup and
  an irreversible hold release are always two-person steps.
- **Parameters, not names.** Accounts, roles, endpoints, contacts, hosts and
  table names appear as named parameters in braces, such as `{store_table}`.
  Resolve them from the operator file, which stays outside this repository.
  No runbook holds a value for one.

## Header and step contract

Each runbook starts with its title, then a header table with these rows:

| Row | Content |
| --- | --- |
| Owner | The owning role, a parameter. |
| Revision | The runbook's revision, raised on every change. From the first rehearsal of a runbook on, a change of a step that it delegates to in another runbook raises its revision as well. |
| Status | `DRAFT` until someone other than its author rehearses it; the index entry holds the same status. Write the cell as the plain word: `readiness check` refuses a cell that is, whole, `DRAFT`, `VERIFIED` or `VERIFIED WITH LIMITATIONS` and is not the entry's status, and compares no other cell. |
| Outcome | The state the procedure ends in. |
| Applies to / excludes | The conditions it covers, and the nearby ones it hands to another runbook. |
| Entry conditions | What must hold before step 1. |
| Global abort | Conditions that stop the procedure at any step. |
| Required access | The access each step needs, as parameters. |
| Decision authority | Who decides each mutating step. |
| Highest effect and overlays | The strongest effect class of any step, and its control overlays. |
| Execution ownership | Who runs the steps and who observes. |
| Verification | How the operator confirms the outcome. |
| Escalation | Where to go when a step deviates, as parameters. |
| Entry points | The alarm ids, status fields or planned actions that open the runbook. |
| Evidence | What the operator keeps, and where. |

Each step is a heading `### Step N: <name>` followed by these fields:

- **Effect**: READ-ONLY, REVERSIBLE or IRREVERSIBLE, with any overlay
  (TWO-PERSON-REQUIRED, HIGH-BLAST-RADIUS, EMERGENCY-BYPASS).
- **Precondition**: what holds before the step. A reader whom a step of
  another page sends enters with that step's reading in the place of an
  entry point that has not fired: he records the page, the step and the
  reading, and goes on where the rest of the Precondition holds. Where it
  does not hold, he escalates to the owner that the sending step names, or
  to `{escalation_owner}`, with that reading.
- **Target proof**: the observation that shows the step acts on the right
  shard, volume, host or zone.
- **Action**: the command or the observation. A command no production binary
  provides reads `TBD - BLOCKS EXECUTION` and names the function it would drive.
- **Expected invariant**: what stays true and what the operator should see.
- **Timeout**: how long to wait, as a parameter or a code constant. A step that derives its wait states the
  number at the defaults beside the rule: a reader takes a number from a page more surely than he works one out.
  Where the step states no start, it counts from the return of the Action's last command. Where no line of an
  acting step says what follows its end: change nothing, take each read of the Expected invariant once more one
  tick period later, leave every edit as it stands, release each lock that the step took, also one that it holds
  until an event that has not come, and escalate with both readings. A step that keeps a lock past its Timeout
  says so in its Timeout or its Deviation.
- **Deviation**: what to do when the expected result does not appear.
- **Retry or reconcile**: whether the step may repeat, and what to read first.
- **Rollback or roll-forward**: how the step is undone, or why it cannot be.
- **Evidence**: what to record.

Effect classes: READ-ONLY reads state and changes no state of the system; where such a step
saves what it read, its Evidence row names the new private file. REVERSIBLE changes
state that a later step or a second run can return. IRREVERSIBLE changes state
that nothing returns, such as a released replacement or a deleted volume.

A REVERSIBLE or IRREVERSIBLE step is an acting step, and its one Effect holds for
all its lines. **In the Action and the Deviation of an acting step, a line marked
"Read:" changes nothing, also when it is run alone.** The mark stands directly
ahead of the command it covers and covers that one command, so a sentence can hold
a marked read beside an act. A line there with no mark
counts as an act, and a command that makes a private copy, takes a lock or creates a
file carries no mark. The fields Target proof, Expected invariant and Evidence hold
observations by their definition, so their lines take no mark, and a command of
any other field counts under the step's Effect. RB-bind-volume
carries the marks. No other runbook carries one, so each command of an Action or a
Deviation of an acting step counts as an act there.

## Rehearsal

A runbook stays `DRAFT` until someone other than its author executes it. The
author may observe and answer factual questions; each answer that fills a gap
is a finding and changes the runbook. The rehearsal record stays outside the
repository and enters the index by its digest, executor, author, date, rungs,
paths and result. `check` refuses an entry whose executor is its author, and
reads an entry `STALE` when its file, a section of this README it links, or an
action anchor's source changes after its digest was recorded. For a runbook
that links no section of this README the digest is the SHA-256 of its bytes.
For one that links sections it is the SHA-256 of the 32-byte SHA-256 digests of
its bytes and of each section it links, in this README's order, so each part is
bound by itself. Where a linked section cites a production source file, the
digest is the SHA-256 of that 32-byte digest followed, for each such file in
path order, by its path and each pair of a section anchor and the symbol of a
declaration `index.json` anchors in it under `sections` for a cited line the
runbook links, the pairs in ascending order of anchor and then symbol and one
NUL byte after the path, each anchor and each symbol, and then by the 32-byte
SHA-256 of the file. The entry so records those files and the declaration each linked section
names in them as the tree held them when the entry was recorded, and reads `STALE` when one of
them changes afterwards or moves to another section. `bash scripts/tool.sh readiness digest docs/runbooks/failover/<file>`
prints the digest of a runbook as it stands. An entry takes its
`verified_sha256` from that command when the rehearsal is recorded, behind
the comparison with the rehearsed commit and the header rows that
[Recording a rehearsal](#recording-a-rehearsal) orders, so the digest is of
the tree the entry is recorded in. A pass of `check` does not show that a procedure
works; only a non-author rehearsal does, for the paths it lists.

A runbook with an IRREVERSIBLE or HIGH-BLAST-RADIUS step, and every runbook a
paging alarm links, reaches `VERIFIED` at the isolated live rung or the game-day
rung in staging before the first writable wave. Every other runbook gets at
least a non-author tabletop. `check` holds an entry to this rule when a paging
row names it, when the guide a paging row names reaches it for that alarm, when
its file names IRREVERSIBLE or HIGH-BLAST-RADIUS anywhere (in the header's
row, in a step's Effect field or in any other line, whole or split by emphasis
marks, brackets or a plain link, so a runbook with a mild effect names
neither class in its text), when its header states no mild effect, or when
its header states a mild effect over text `check` does not read in full.
Such an entry that reads `VERIFIED` or `VERIFIED WITH LIMITATIONS` without the
`isolated-live` or `game-day` rung keeps the `runbooks` gate open.

`check` reads the files' text, not the page, so it gives the tabletop minimum
only on the form it can read in full, and every other form is held:

- A header states a mild effect when the file opens with its title, an empty
  line and the header table as written above: `| Row | Content |`,
  `| --- | --- |`, then the fifteen rows in the order above, one a line as
  `| Name | ... |` with no `<`, up to the next empty line. Its row
  `Highest effect and overlays` holds one cell that begins with READ-ONLY or
  REVERSIBLE and holds letters, digits, spaces and `,;()-` alone. A header in
  another place, order or spelling, or an effect cell with markup, reads as
  stating no effect.
- A runbook with a mild header keeps to plain text, so that the page shows
  no class its text spells another way. The text is ASCII, with no character
  reference to a character outside ASCII. Outside fenced blocks and code
  spans, a line holds an HTML tag only as one closed anchor
  `<a id="..."></a>` that leads it, and a link only as `[text](destination)`
  with a destination free of spaces, quotes, parentheses, angle brackets,
  backslashes, `%` and `&`: no other tag, no image, no reference link and no
  link title. A runbook that a word table of the tools crate's cases names
  holds no anchor either: the tables' reader refuses every tag outside a
  code span and a fenced block, as the section on the readiness word tables
  of `docs/agents/tools.md` states. A code span is one `check` pairs on one line: a run of
  backticks, not behind a backslash, up to the next run of that length on
  the line. The page pairs a run with one on a later line of the paragraph
  too, and can show as text what stands between two spans of a line. It
  also pairs no backtick inside a tag, inside the destination, title or
  label of a link, inside a web address, which runs from `://` or `www.`
  to the next blank, or inside the label of a footnote's definition
  (`[^label]:`). So a code span opens behind plain text: between it and
  the span before it, on its line and on the lines before it back to a
  blank line or fenced block, stand no `<` but in an anchor that leads its
  line, no link but a whole `[text](destination)` as above, and neither a
  web address nor a `[^` without its `]` that runs up to the backtick. A
  line that keeps a backtick outside those spans (a span that runs on to
  the next line, a backtick behind a backslash) or opens a span elsewhere
  holds no `<` and no link of
  another form, inside a span either, and neither does a line after it, up
  to the next blank line or fenced block. On every line, inside a fenced
  block or a code span too, the
  text holds no comment opener, and a run of three backticks or tildes
  stands only at the first column. A
  mild header over other text is held as a header that states no effect is.
- A guide reaches a procedure for an alarm when a line of the guide that holds
  the alarm's id also holds the procedure's file name, in a plain link or
  bare, in a table row of any shape or outside one, each name whole or split
  by emphasis marks or a plain link. A guide keeps to plain text as a runbook
  with a mild header does; a guide outside it reaches every procedure of the
  index, for every paging alarm it answers. When a line that holds the id
  holds a bracket outside a plain inline link (`[text](RB-name.md#anchor)`,
  with no title and no brackets, backslash, backtick, `<`, `>` or `&` in its
  text), the guide reaches every procedure it names anywhere. The scan reads
  one line at a time, so write an alarm's id and its procedures on one line,
  as a decision row does, and write the procedures as plain inline links.

### Recording a rehearsal

A rehearsal enters `index.json` as an edit of its runbook's entry. Before
that edit is committed the recorder compares the commit that will hold the
entry with the commit the rehearsal ran against, the entry's
`verified_revision`: the runbook, the parts of this README its digest covers
with each source they cite, each action's source, and each file a rehearsed
step runs, loads or hands to outside those, such as a script, a unit file, a
data file that a rehearsed unit or script loads (an `EnvironmentFile`, for
one) or another runbook the step delegates to, read as they read at that
commit. The recorder stages the whole change and runs
`git diff --cached <verified_revision>` over those files, or commits it and
runs `git diff <verified_revision> <commit>` over them.
`git diff <verified_revision>` with neither reads the worktree, and misses
content that is staged and stands in no file of the worktree. `git diff`
reads no file that stands in no tree: a deployed file that a rehearsed step
loads, such as the reconciler's `config.json`, is compared by a version or a
digest that the rehearsal's evidence holds, or the entry records it as a
limitation. The recorder's
own edit of the runbook's `Status` and `Revision` rows is the one difference
that stands outside the comparison, and a `Revision` raised since the
rehearsed commit is a change like any other. Every other difference has one
of two outcomes: what changed goes back to rehearsal, or the entry records it
as a limitation. That holds for a step, a part of this README, a source and
such a file, and for any other change of the runbook, such as one of its
`Global abort` row. This comparison is the recorder's and the reviewer's:
`check` and `judge` hold the recorded digests to the tree they run in, and
neither shows that those bytes are the ones the executor met. The recorded
digests cover the runbook, the parts of this README it links with the sources
they cite, and each action's source. The other files of the comparison stand
outside them: a later change of a script, a unit file, a data file or a
delegated runbook moves no digest of the entry that delegates to it, and that
entry reads no `STALE` for the change, so a new rehearsal of it follows such a
change by the recorder's word alone. The meaning of a `{parameter}` stands in
the section "Parameters", which a digest covers only where the runbook links
that section. A delegated runbook is the file of its own entry, and a
change of it reads that entry `STALE` where the entry holds a recorded digest.
The entry of a recorded rehearsal then takes these members:

- `status` reads `VERIFIED`, or `VERIFIED WITH LIMITATIONS` with each limit as
  a text of `limitations`. `VERIFIED` keeps `limitations` empty. A rehearsal
  whose `result` is not `MET` leaves the entry `DRAFT`, with the `sha256` of
  each action null.
- `verified_sha256` is the line `readiness digest` prints for the runbook.
  Set the runbook's header rows `Status` and `Revision` first: the digest
  covers those bytes, and a row set afterwards reads the entry `STALE`.
- `verified_revision` is the 40-hex commit the rehearsal ran against. The
  runbook's `Revision` row keeps its own number.
- `rungs` lists `tabletop`, and beside it `isolated-live` or `game-day` where
  the rehearsal reached that rung.
- `paths` lists the anchors of the headings the rehearsal exercised, as the
  page links them: the heading in lower case, each space as a hyphen and
  every mark other than a letter, a digit, `-` and `_` left out, as
  `step-g2-open-the-procedure`.
- `rehearsal` holds `record_sha256`, the SHA-256 of the rehearsal record's
  file; the handles `executor` and `author`; `date`, as YYYY-MM-DD; and
  `result`. `MET`: the executor carried each path of `paths` to the runbook's
  stated outcome from the runbook's text alone. `PARTIAL`: a path of `paths`
  reached its outcome and another did not, or an answer of the author filled
  a gap. `NOT_MET`: the rehearsal did not reach the outcome. `INVALID`: the
  rehearsal does not count, as where its environment was not the one its rung
  names. A run by the runbook's author is no rehearsal and enters no entry:
  `check` refuses an entry whose executor is its author. It compares the two
  handles as texts, with letter case, blanks around them and one leading `@`
  set aside, and knows no person: a full name beside a handle goes in.
- The `sha256` of each action is the SHA-256 of the file its `path` names.

A page can be the file of more than one entry: `RB-blocker.md` is the file of
six. The page states one `Status` and has one digest, so one change sets
`status` and `verified_sha256` on every entry of that file and gives each of
them the other members its status needs: `check` refuses an entry whose page
states another status than the entry stores.

A `MET` rehearsal that leaves a step, a branch of a step or the rollback of a
mutating step unexercised records `VERIFIED WITH LIMITATIONS` and names each
in `limitations`. `check` refuses an entry that reads `VERIFIED` while its
`paths` leave out the anchor of a `### Step` heading of its file. The rule
counts a step heading in one form: a line that opens, behind three spaces at
most, with `### Step` and a label of ASCII letters, digits and hyphens that
holds a digit, as `### Step G2: <name>` and `### Step P-2: <name>` do, and that
stands outside the fenced blocks and comments `check`'s scan of the page
reads. `check` also reads every line of the page as raw text, inside a fence,
a comment, a quote and a list as well. A line that holds a run of `#` and then
the word `step` in any case, with no letter and no digit between them, looks
like a step heading. A run of one or two `#` needs, directly behind it, a character that is no `#`,
no letter and no digit, so a link to a `#step-` anchor is no such line. A
heading whose anchor is `step` or opens with `step-`, its `_` left out, looks like a step heading too, so
markup inside the word does not hide it. `check` reads such a heading behind quote and list
markers and on a line that its scan places in a fence or a comment, and it reads so the first line
of a paragraph directly above a line of `=` or `-`, with each line of that paragraph that opens a
list item or a deeper quote. It reads each line with its character references decoded as well. Each such line is a step heading the
rule counts, or `check` refuses the plain `VERIFIED` entry and names the first
such line by its number and its text. So a step written behind a quote or list
marker, under emphasis marks, in lower case, with a label of no digit, under
another count of `#` than three, or in a fence or a comment as the scan reads
the page, holds the
entry, and so do an example of a step heading inside a fence and a
heading such as `### Step-down of a host`: write each step in the form above
and reword any other line. A line whose word runs on, as `### Steps to take`
does, is no such line. An entry that reads `VERIFIED WITH LIMITATIONS` lists
the paths its rehearsal exercised and is taken over such a page, so a runbook
whose branches one rehearsal cannot all reach stays recordable. The rule runs
on an entry whose recorded digests still cover its files: a step added after
the digest was recorded reads the entry `STALE`. The rule reads the recorder's
list of paths and shows no execution.

The rungs differ in what the executor touches. At `tabletop` the executor
walks each step against the runbook's text and the reports it names, says what
each command would do and what it would read, and runs no command that reaches
a host, a volume or the store. At `isolated-live` the executor runs each step
as written, against hosts, volumes and a store that serve no production
traffic and that the rehearsal alone uses. At `game-day` the executor runs
each step as written in staging, inside a run of a package of the game-day
catalog and against the fault that package injects. An entry lists the rungs
its rehearsal reached; `check` takes the list as the recorder's word and reads
no rehearsal record. It holds the word to two facts of the tree, and each keeps
the `runbooks` gate open. A `game-day` rung stands only where a package of the
game-day catalog lists the runbook, injects a fault (its `mode` is no
`tabletop`) and is not blocked. A plain `VERIFIED` at a live rung stands only
where no Action of the page carries the mark of a step without a command in its
first line.
The rest is the recorder's word. No member names the package a rehearsal ran
in, so a `game-day` rung that a free package allows may still come from
another one. Nobody checks an `isolated-live` rung of a page whose Actions
name their commands. Of `verified_revision`, `date` and `record_sha256`
`check` holds the form alone: it looks up no commit, compares no day with a
clock and reads no rehearsal record.

`bash scripts/tool.sh readiness pin` then writes `runbooks_sha256` from the
changed index. `check` refuses the first member it cannot take and names it.
Behind the refusal of a `verified_revision` that is no commit, such as the
runbook's `Revision` number, and of a `rehearsal` of other keys, such as one
without `record_sha256`, a second line, `readiness: the runbook index: `,
names the member at fault as a path from the index's top.

Close the recording with one read: `.runbooks[<id>]` in the document that
`readiness check` prints is the `status` you wrote. Where it reads `STALE`,
the recorded digests cover other bytes than the tree holds. `check` ends at
exit 0 for that too, with an empty standard error, and the runbook's header
keeps its word. So a header that reads `VERIFIED` says what the last recorder
wrote; whether it still holds is this one read, and a reader who relies on the
word takes it first.

## Changing a runbook or the rows it answers

- A change of an alarm row's `runbook`, `severity` or `route`, of an operator
  entry point an index entry anchors, or of a label a row reads, revises the
  runbook in the same change and raises its revision.
- A commit that adds, removes or re-routes a row edits the `alarms` of the
  entries it touches; `check` refuses an entry whose `alarms` are not exactly
  the rows that name it.
- A commit that adds or removes a row whose `source` is `status` adds or
  removes the row's notes in
  `crates/kestrike/src/failover/report/status_rows.json`, and a commit that
  changes such a row or its notes writes the row's line of the table in
  [the reconciler guide](../../agents/reconciler.md#from-a-printed-field-to-the-alarm-row)
  again, in the same commit: the cases beside the catalog's validator render
  each line from the catalog and the notes, and refuse a status row without
  notes and a table that differs from the rendering.
- Each pin in `verification/readiness/failover.json` is the SHA-256 of the
  bytes of the file it names, and `check` refuses a set pin that differs from
  that file. So a commit that changes any byte of `index.json` (an entry's
  `alarms`, an anchor, a status, a rehearsal, a limitation) recomputes
  `runbooks_sha256` in the same commit, and a commit that changes
  `verification/readiness/gamedays.json` recomputes `gamedays_sha256`.
  `alarms_sha256` reads null on this tree; once it is set, a commit that
  changes `crates/kestrike/src/failover/report/alarms.json` recomputes it
  the same way. A change to a runbook's text alone moves no pin:
  `runbooks_sha256` covers `index.json`, not the runbooks' bytes.
- A change that moves a line of RB-activation sets the line numbers of the table of blocked reads ahead of its
  step 1 in the same change; the case
  `a_committed_activation_lists_each_blocked_read_ahead_of_step_1_and_numbers_step_12_s_checks` of
  `cargo test -p kestrike-tools --test tools -- readiness_words` holds them.
- A step of RB-wave, RB-rollback or RB-emergency-stop holds what a person reads, waits for, decides, records,
  sends and escalates, with the condition of each act. A sentence whose actor is the deploy controller, its
  record, its log or its queue stands in [the deploy controller's document](../../agents/deploy-controller.md) under the
  step's name, except where a person of the step reads, waits, decides, records or escalates by it: such a
  sentence stays in the step, and that document names the passages of step 3 that stay with the reason of each.
  A sentence that states what the code does and gives nobody an act stands in the runbook's
  section "What the code does" under the heading "The code at step" with the step's number. The step links
  both. A sentence moves between the three places word for word, with the rows of the word tables that hold
  it. A change to a step's part of that document revises the runbook in the same change and raises its
  revision, as a change to the step does: the document stands outside the digest that a rehearsal records.
  The case `a_committed_rollout_runbook_holds_its_steps_to_a_bound_of_words` of the same command holds
  the words of each runbook's steps to the number in its hand row of
  `crates/kestrike-tools/tests/readiness_words/tables/RB-wave.json`.
- A change to a rehearsed runbook's bytes, or to an action anchor's source,
  reads the entry `STALE` until a new rehearsal records its digest.
- An index entry anchors one declaration of every Rust or Python production
  source file its runbook cites by path; a test file needs no anchor. The
  anchor's digest covers the whole file, so after the entry is recorded a change
  anywhere in a cited source reads the entry `STALE`. `check` anchors no other
  file type: a change of the reconciler's unit file
  `crates/kestrike-reconciler/kestrike-reconciler.service` revises
  RB-control-plane and RB-store-degraded in the same change, as the first rule
  of this list states for an entry point, a change of the owner supervisor's
  unit file `crates/kestrike-aws/kestrike-owner@.service` revises
  RB-activation, whose step 1 states that unit's settings, raises its
  revision and changes the rows of the word table
  `crates/kestrike-tools/tests/readiness_words/tables/owner-unit.json`, which
  pairs the unit's lines with the sentences that quote them, in the same
  change, and a change of
  `scripts/bind-holders.sh`, which step 2 of RB-bind-volume runs, revises
  RB-bind-volume and raises its revision in the same change. So does a
  change of the bind unit `crates/kestrike/kestrike-bind.service`, whose
  install, read-back and ends RB-bind-volume states under The bind at boot;
  the word table
  `crates/kestrike-tools/tests/readiness_words/tables/bind-unit.json` holds
  the unit's lines beside the sentences that quote them.
- `check` holds the rule above: it refuses an entry whose runbook cites a
  `.rs` or `.py` file outside test code, by its path from the repository's
  root or by the tail of it (as `failover/restart.rs`), where no action of the
  entry anchors that file. A longer path that ends in a path from the root, as
  an install path or a URL does, cites the file at that path, and a `...`
  in a path stands for the part left out, so `crates/.../restart.rs` cites
  each source that begins and ends so. At the head of a path `...` may leave
  nothing out, so `.../failover/restart.rs` cites the file at that path and
  each one that ends in it. A file name with no directory and a path that
  names no file ask for nothing. A link is read apart from the text: a link
  or a link definition outside a code span whose destination is a local path
  to a `.rs` or `.py` file, before any query or fragment and with its
  character references, its backslashes ahead of punctuation and its
  percent escapes decoded, cites the file at that path from the runbook's
  directory, and `check` refuses the entry where
  git tracks no file there. `check` reads a link definition in one form: its
  label opens the line, behind quote and list markers and at most one
  ordinal, and holds no closing bracket. A line that names a `.rs` or `.py`
  file and holds `]:` in any other place is refused, and
  so is one that names such a file behind a line that ends in `](` or `]:`.
  A `]:` inside a code span counts where the span holds no unescaped
  opening bracket ahead of it.
  Where such a span opens inside the label of a definition in that form,
  the page reads the definition first and shows no code there: the line
  keeps to plain text as written, so a destination in angle brackets is
  refused.
  A tail that more than one production source ends
  in is refused: cite a path that names one file. A Rust file that `check`
  cannot place in a build (no `mod` line it reads declares the file) is
  refused too: name such a file without its directory. A line that names a
  `.rs` or `.py` file keeps to plain text, as a runbook with a mild header
  does, or `check` refuses the entry: it keeps no backtick outside the code
  spans of its line, opens each code span behind plain text as stated there,
  and follows no line that does otherwise, back to the last blank
  line or fenced block. A line of a fenced block is read as
  written and with its escapes decoded, in a runbook that holds no comment
  opener, no run of three backticks or tildes off the first column of a
  line, no other tag than such an
  anchor, and no `<` on a line that keeps or follows such a backtick. In
  any other runbook no line counts as fenced. A line that a run of three
  backticks or tildes leads there ends the stretch of lines that follow a
  backtick outside its spans and nothing else: the plain text a code span
  opens behind is counted back through it to the last blank line, since the
  page opens no fence inside a raw HTML block or a comment. Outside a
  fenced block, a tag or a comment that runs over a line end and names such
  a file in its own text, the line end left out, is refused on the line it
  opens on, unless its `<` stands in a code span of that line and `check`
  can tell that line's code spans: the line keeps no backtick outside
  them, opens each behind plain text, and follows no line that does
  otherwise, as stated above. A pair of backticks can be no code on the
  page, in a link definition, across two cells of a table or inside a
  block of raw HTML. So `check` also reads each line as it did before it
  took such a pair for code, with the text on the two sides of the pair
  joined and each `<` between the two backticks read with the text ahead
  of it and behind it, and refuses the line where either reading does.
  `check` reads a tag from a `<` to the next
  `>`, whatever stands between. Cite a
  source by path only where the procedure rests on it.
- A change that cites a `.rs` or `.py` file outside test code in this README
  anchors one declaration of that file in the member `sections` of
  `index.json`, under the anchor of a section that holds the citing line (the
  section's own heading, one above it, or `""` for the whole README), and a
  change that removes the last such citation from a section removes the
  anchor. `check` refuses a README citation the list does not anchor and a
  listed source its section does not cite, and the rules above for a path that
  names one file, a file `check` can place, a local link to a file git
  tracks and a line in plain text hold for
  this README too. An entry rests on the sources that the sections it links
  cite; a link to the whole README rests on every source the README cites, so
  link the section a step reads.
- A change to a section of this README that a runbook links (the shared reads,
  the directory-file edit rules) changes what every such runbook does, and
  `check` reads each rehearsed entry that links the section `STALE` until a new
  rehearsal records its digest. A section is the heading's line through the line
  before the next heading of its level or above. An explicit anchor directly
  above a heading names that heading's section, from the anchor's own line. A
  link whose destination is
  `README.md#anchor`, alone or after `./`, cites that section; a link to this
  README in any other spelling cites the whole README, and so does any other
  place a runbook holds the name `README.md`, such as a reference definition
  whose destination stands on the line after its label, or a name or an
  anchor written with a character reference, a percent escape or a backslash,
  or a name with a line feed inside it, which the address in a tag's `href`
  resolves without.
  A link to an anchor this README does not hold reads the entry `STALE`,
  in whatever spelling the anchor is written, and so does a link to an
  anchor of other characters than letters, digits, `-` and `_`.
  This README keeps to the form `check` reads as the page shows it; outside
  that form `check` cannot tell which heading a linked anchor names or where
  its section ends, so no link to an anchor of this README resolves, and each
  rehearsed entry with such a link reads `STALE`. A comment and a
  fenced block open at the first column of their line, and a fenced block
  closes there, never behind a list marker, a quote marker or spaces.
  Every comment opener and every run of three backticks or tildes in this
  README stands at the first column of its line, in a code span and inside
  a fenced block too.
  Outside fenced blocks, comments and code spans, a line holds an HTML tag
  only as one closed anchor `<a id="..."></a>` that leads the line and
  carries no other attribute. A code span is one `check` pairs on one line,
  as stated above for a runbook with a mild header: a line that keeps a
  backtick outside such spans or opens one elsewhere than behind plain
  text, and each line after it up to the next blank
  line, fenced block or comment, holds no `<` at all. The line that ends a
  comment block holds no
  `<` behind the comment's end: the page shows what stands there as raw
  HTML. A heading is
  a line that starts with its `#` run behind at most three spaces, holds
  ASCII letters, digits, single spaces and the marks `.,;()/'"?#-`, a colon only
  before a space, and stands behind no list or quote marker; no heading is
  written as a line of text over a line of `=` or `-`.

## Shared observations

Procedures name these reads instead of repeating them.

### Reading a host you were just given

These reads change nothing on the host. Take them in this order.

1. **The control plane.** The unit's state and its journal come ahead of any read
   of `status.json`, as
   [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service)
   reads them. Where the match that
   [reading the reconciler status](#reading-the-reconciler-status) states prints
   no line for the run that is read, or where the journal gives no answer, make no read of `status.json` or of any
   other name in `{state_dir}`, and go by that runbook. Elsewhere take that
   section's first read of the document twice, over one
   `tick_us` apart, 10 s by default: a second document that differs from the first
   shows a service that publishes, and an equal one shows nothing.
2. **The volume's driver.** As root, the first block of
   [RB-bind-volume step 1](RB-bind-volume.md#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace)
   with `{volume_id}`. A driver link that ends in `/nvme`: the volume is on the
   kernel's driver. `stop: no controller carries the serial`: it is not
   attached, or it is bound already. Behind either, that step's Deviation holds
   the two reads of a standing bind: the addresses on `vfio-pci`, and the state
   directory's record through `kestrike-inspect bind-record`. A record of another
   state directory stays unseen.
3. **The store.** The commands of [reading a store record](#reading-a-store-record)
   with the key `volume#{volume_id}`: its `shard:` line names the
   shard. Then with `shard#<shard>`: `owner:` names the owner by its fleet number.
4. **The clock.** [The clock probe](#reading-the-clock-probe) is the read. Check 12.12
   of [RB-activation step 12](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock)
   states what a reader trusts on each architecture.
5. **The programs that run.**
   `ps -ww -C kestrike-bind,kestrike-client,kestrike-soak -o pid,user,lstart,args`
   prints one line for each, and its heading alone where none runs. Save or send a
   `kestrike-client` line up to its `--` alone, as RB-bind-volume's entry
   conditions state.
6. **The soak's receipt and the device's acceptance record.** No runbook names
   where a site keeps them: its operator file names the place, `{soak_receipts}`
   for its soak receipts and `{acceptance_records}` for its acceptance outputs,
   and where it names none, ask `{escalation_owner}`.
   [RB-bind-volume](RB-bind-volume.md#the-soaks-inputs-refusals-and-verdict)
   states how a receipt is read, and
   [RB-hold-device](RB-hold-device.md#a-recorded-acceptance-output) how an
   acceptance output is, which routes no hold.

### Reading the reconciler status

The zone reconciler service replaces `status.json` in its state directory on
every tick, replaces `status.sealed` or removes it when the tick's seal failed,
and prints one status line, as
[the reconciler guide](../../agents/reconciler.md#status-output) states. The
document holds the zone's fields, among them `tick`, `observed_us`,
`observed_at_us`, `run`, `directory_version`, `directory_read`, `directory_held`, `client`,
`store_alarm`, `census`, `cap`, `cap_below`, `inflight`, `unit_holders`, `owed`, `holds`, `verdicts`,
`complete`, `unnamed_volumes`, `gate` and `part`, and one row per shard under `shards`
(`shard`, `state` and its fields, `blocker`, `limit`, `closed`, `target`,
`exposure_us`, `overdue`, `unserved_us`, `unserved_past`, `moved`, `class`). The state and blocker names are those of
`ShardState` and `Blocker` in
`crates/kestrike/src/failover/zone_loop/status.rs`. A row's `class` is the
serving class its tick counted for the shard: `Served`, `Recovering`,
`Withdrawn`, `Blocked`, `Silent`, `Cold` or `Fresh`. The rows of one class
number what the same tick's sealed status holds for that class under
`zones.classes`, the count the alarm `shard-blocked` reads for `blocked`. A
document carries `class` from `"format": 4` on; a document of a lower format
prints none. `owed` is the number of abandons the zone loop owes when the
tick's survey runs, the loop's own count and no read of the store; the
reconciler service of this tree actuates no step and prints 0 on every tick
([the reconciler guide](../../agents/reconciler.md#status-output) states the
count). A document carries `owed` from `"format": 6` on. It carries
`unserved_us` and `unserved_past` from `"format": 7` on. `run` names the process that wrote the document
and what it loaded: `invocation`, the ID of the unit's invocation from the process's environment, or `null`;
`directory`, the path of the directory file that each tick rereads; and `debt_max_us` and `detach_settle_us`,
the two bounds as the loop uses them. `directory_read` states what became of the tick's read of that file:
`admitted` with the `version`, `refused` with the `check` or the `succession` rule that refused it, or `unread`
with the `kind` of the failed open or read
([the reconciler guide](../../agents/reconciler.md#status-output) states both). A document carries `run` and
`directory_read` from `"format": 8` on; a document below it prints `null` for both, and `null` counts for
nothing. `directory_held` states the directory that the run's loop holds behind the tick's read: the `version`
that it last admitted and the `sha256` of the bytes of that file, or `null` where the run has admitted none. A
`refused` `directory_read` holds `sha256` as well, the SHA-256 of the bytes that the tick refused, or `null`
where a check of the file itself refused it ahead of the read. A document carries `directory_held` and that
`sha256` from `"format": 14` on. A row's `limit` names
the limit of the configuration that its shard's start or attach step waits
behind, `AttachStartsPerWindow` or `EnrollInflightMax`, and reads `null` for
every other row. A shard whose named standby the loop reads silent and whose
start waits behind the half of the start window that such shards share reads
`null` as well, while the window holds fewer than `attach_starts_per_window`
starts. `unit_holders` lists the shard and host of each unit the
tick's admission counted against `enroll_inflight_max`
([the reconciler guide](../../agents/reconciler.md#status-output) states both
members). A document carries `limit` and
`unit_holders` from `"format": 9` on. A row's `moved` is `null`, or, while the loop holds the
shard as moved and unserved, the `count` of owner changes the loop counts for it and the loop time `last_us` of
the last one (the `moved-unserved` row of [RB-route-standby-capacity](RB-route-standby-capacity.md)); a document
carries `moved` from `"format": 10` on. A `Protected` row is at `E > 0`: at `Shared` reach the record names a standby
on a host that reads live, with its pair enrolled for its live attach of the active volume; at `Instance` or
`Attached` reach no standby is required, and in neither case does the state tell you whether a standby process is
running or ready to take a nomination; the sealed count `zones.standby.named` gives no standby process status either
and, like the state, reports neither the condition of the standby's device nor how its last incarnation ended.
`status.json` prints variant names (`StoreUnavailable`, `Halted`, `ProgressUnverified`, `Blocked`); the sealed status
and the alarm rows read the same values as kebab-case labels (`store-unavailable`, `halted`, `progress-unverified`,
`blocked`). A runbook names a value in the form of the field it reads.

A document counts, and is read, only where the run that is read has
published. Read the unit's state and its journal ahead of the reads below, as
[RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service)
does, and take the proof of a publish from the journal of the invocation
that is read, the `InvocationID` that `systemctl show` prints for the unit:

```sh
journalctl -o cat _SYSTEMD_INVOCATION_ID="$(systemctl show -p InvocationID --value kestrike-reconciler)" | grep -m 1 '^tick=[0-9][0-9]* zone='
```

The match takes a status line by its opening words: `tick=`, the tick's
number, a space and `zone=`. A run prints a status line behind each publish
and nowhere else
([the reconciler guide](../../agents/reconciler.md#status-output)), it
drops a status line that its standard output refuses, and a
publish replaces the name `status.json` by the rename of a file the run
created. A build ahead of this one prints an unknown member's name of a
refused configuration file as the file spells it, line feeds included, so
its run that exits 2 can leave a line with those opening words: where the
invocation that is read ended by exit 2, the match is no proof and no
document is read. Where the match prints no line, the journal holds no proof that the run has published, and
the name can hold what stood there before the run: an earlier run's document,
or a file that no run published. Make no read of `status.json` or of any
other name in `{state_dir}` then, whatever the program's line in the journal
reads. The one condition covers a run that ended ahead of its first publish
by exit 1, 2, 4 or 126 or by a signal, a unit whose reply prints no
`InvocationID`, a running unit ahead of its first status line, whose
first document the reading step waits for inside its own timeout, and a
running unit whose stream took no status line, which reads the same in the
journal. A run whose stream ended behind its first status line passes the
match, and
[RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service)'s
branch for a running unit that prints no line reads its rising `tick`
beside the journal's silence. For a run
that ended, go by
[RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service),
whose reads of `{state_dir}` for the exit print no content of a file.

The reads below open the name `status.json` without following a symbolic
link. At a link there, `dd` prints
`failed to open '<path>': Too many levels of symbolic links` on standard
error and exits 1, `jq` prints nothing, and no document was read: escalate
to `{escalation_owner}` with that line. A directory file that such a link
names holds the keys of every listed host, and `init` and `run` refuse an
input that stands in the state directory by a line of their own only where
the load passed every earlier check and the state directory opened: a start
that exits 2 on an earlier check, 4 on the state directory, or 126 on the
CPU check, finished no comparison and prints no line on it. The comparison
resolves a link at each name the service writes, so a start that made it
refuses a link at `status.json` that leads to an input. A link placed
while the unit stands stopped is compared by no start until the next one.
The `jq` filters
below choose what a read prints and bound no access: the sudo rule allows
the file whole.

```sh
sudo -u {reconciler_user} /usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none | jq .
sudo -u {reconciler_user} /usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none | jq '.shards[] | select(.shard == <shard>)'
sudo -u {reconciler_user} /usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none | jq '{format, zone, tick, observed_at_us, blocked: [.shards[] | select(.class == "Blocked")]}'
sudo -u {reconciler_user} /usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none | jq '{format, status_schema, invocation: .run.invocation, zone, tick, observed_at_us, part}'
journalctl -u kestrike-reconciler --since '{since}'
```

The third line selects rows of class `Blocked` with their document's `format`, `zone`, `tick` and
`observed_at_us`; below format 4 its list is empty. The fourth line prints the zone part with the same four
members, `status_schema` and, as `invocation`, the document's `run.invocation`: the run that wrote the document, which is no reading of the unit's present `InvocationID`. Below format 5 its `part` reads `null`, below format 8 its `invocation` and below format 13 its `status_schema`. For [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard),
use the first line once per document for the list, the rows' states, any named row outside the list and the
document's identity. Below format 4 take `RetirementRequested`, `VolumeImpaired` and `LossUnconfirmed` by state.
A second read can meet the next tick's document. Where `directory_version` is compared with a `version`, both
are unsigned 64-bit integers: compare their digits, taking `directory_version` at a read by these lines from the
output of the first line's `dd` without `jq`, in the same read as the document's other fields, and `version`
from the file read under the lock; where either cannot be read, do not rely on the comparison. The fifth line
reads the unit's journal from `{since}`, the time that the step's operator sets ([Parameters](#parameters)).

A step holds a time of a document or of the unit as a count of whole seconds since the Unix epoch, which reads
the same in every time zone, and records it beside its time in UTC. In a `jq` filter
`(.observed_at_us / 1000000 | floor, todate)` prints both for a document, a line each, and
`date -u -d @<seconds>` prints the time in UTC of a count from another reading, as one of `date -u +%s`, of
`stat -c %Z` or of `systemctl show --timestamp=unix`. This paragraph is the home of that recipe: a step names
it and gives the reading it applies to.

The read role's one sudo rule allows exactly `/usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none`
as `{reconciler_user}`; the directory file, the status key file and `watermark`
stay unreadable to it. Judge liveness by whether new documents keep arriving:
`status.json` stays after the service stops, and after a tick whose publish
failed it still holds the previous tick. The alarm evaluator reads the sealed status under the
labels of `crates/kestrike/src/failover/report/status_contract.json`
(`zones.blockers.<label>`, `zones.flags.<flag>`). `status.json` holds the zone part
the same tick seals as its member `part`, under those field names and
labels: a field the contract names `zones.<path>` stands at `part.<path>`,
so `zones.stale_serving` reads `jq .part.stale_serving`, `zones.budgets.lsn`
reads `jq .part.budgets.lsn` and `zones.events.refused.tag` reads
`jq .part.events.refused.tag`. A label that holds a hyphen takes the
bracket form, as `jq '.part.blockers["store-unavailable"]'` does. Each count table holds one member per label,
a gauge reads `used` and `limit` or `null` while it is unavailable, and
`part.rows` names at most 32 shards outside the served class or served with
no standby past their target, each with its `class`, `standby` and
`age_us`, with `part.omitted` for the shards the rows leave out. A document
carries `part` from `"format": 5` on: between an upgrade and the new run's
first publish the document of a lower format stands, so read `format` first
and take the next tick's document for a field of `part`. From
`"format": 13` on the document names the schema of its `part` as
`status_schema`, and a count of `part.receipts` is read by that schema:
under schema 11 or a later one a held receipt counts under `held` alone, and under an
earlier schema under its phase as well. A document of a lower format names
no schema: record `status_schema` as unread and read the schema as
[the reconciler guide](../../agents/reconciler.md#the-sealed-statuss-schema)
states. `part` carries no
tag, and a verifier accepts `status.sealed` alone. A tick whose seal failed
still writes `status.json` with its `part`. An absent or `null` member of
`part` does not mean its condition ended. Three rules bound what a member
shows. A document that prints no `part`, on a zone that runs an earlier
executable or whose unit stopped before its first publish of format 5 or
above as well as in the upgrade gap, leaves the member unread: where no
document of format 5 or above arrives inside the step's timeout, record the
member as unread,
and never as zero or unchanged. A member that reads zero, lower or `null`
beside `complete.store` false in the same document is no end of a condition
whose alarm row guards on `zones.flags.store`: such a record is held, so
read a document whose `complete.store` reads true, and go on with the
step's other reads meanwhile. A count under `part.events` rises from zero
in each run of the service, so compare it only across two documents of one
run, by the unit's `InvocationID` as
[RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service)
reads it; a count that fell is a new run's count and shows nothing of the
events between.

The word `sealed` of the reconciler's program prints the zone part from
`status.sealed` itself, behind a check that `part` cannot give: it hands
the file's bytes to the status reader under the `writer` and the status
key of `{config}`, and prints the part only of a status whose tag
verifies, under the same field names and labels
([the reconciler guide](../../agents/reconciler.md#commands)). Its input
is `{config}`, whose `state` names `{state_dir}`, and, behind `--field`,
one field as the contract names it:

```sh
sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler sealed --config {config} 2> <capture>
sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler sealed --config {config} --field zones.<path> 2> <capture>
```

`<capture>` stands for a fresh file that only the operator can read, made
ahead of each run in the operator's own shell (`mktemp` gives its owner
alone access): standard error goes there and never to the terminal. The
redirection is that shell's and changes no `sudo` rule.
[RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
states how a capture is read by its label and what of it is passed on.
The first line prints the part whole, the object that `part` holds in the
document of the same tick, and the second prints the one field on one
line, a label inside quotation marks: `zones.gate.state` prints `"held"`
for a held gate, and a member below a gauge that reads `null` prints
`null`. No name stands below `zones.rows`, which prints whole. The word
runs as `{reconciler_user}` on `{reconciler_host}`, since it loads the
status key file and the directory file, which stay unreadable to the read
role: each command line that a step runs needs a sudo rule of its own
there, which allows exactly that line as `{reconciler_user}` and which
the read role's one rule does not give. The word takes no file lock and
no lock of the state directory and writes nothing, so it runs beside the
running unit. Make the read behind this
section's proof of a publish, as for a document: where the journal of the
invocation that is read holds no status line, the name `status.sealed`
can hold what stood there before the run. A run of the word ends 0, 1 or
2, and a start can fail ahead of the word. Exit 0: the reader accepted
the status, and the part or the field is printed. Exit 1 is one of two
ends, which the one line in the capture tells apart. Where the line
opens `kestrike-reconciler: the state directory`, the word refused its
input and wrote nothing to standard output:
the directory holds no `status.sealed`, as behind a tick whose seal
failed; the file could not be read; the reader refused it, with its
refusal in parentheses; or the accepted status holds no part of the
zone. That line describes the file that was refused and is no answer of
the word: a schema number or a writer that a refusal names is read from
the file ahead of its tag's check and says nothing of what the running
service sealed. Where the line opens
`kestrike-reconciler: standard output:`, standard output refused the
answer and can hold its first bytes. Exit 2: a refused command line, with
the usage, or a refused
`{config}`, on the line that `verdict` prints for it. A failure ahead of
the word is `sudo`'s own end, with a first line that is not the
program's, the CPU check's exit 126, or a start that could not set the
core limit or the file size signal's action, which exits 1 with that
step's line. Discard what standard output holds unless the word ended 0.
An exit 0 shows
that the reader of the build that ran takes the seal under the key file
as it stands at that run, and shows nothing of the alarm evaluator's
reader
([RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service)).

`gate` holds one tick's reading of the deploy gate, or `null` while the loop
holds no open deploy phase. From `"format": 11` on it carries, beside `state`
and `reason`: `hold_alarm`, `unreleased`, `transfers`, `moves`, `rebuilt`, `halt`,
`abandoned` with `abandoned_omitted`, and `release` with its `id`, `target`,
`until_us`, `on_target`, `canary_released`, `color` and `done`, and from
`"format": 12` on `abandoned_rows` and `rows_max`, each as
[the reconciler guide](../../agents/reconciler.md#status-output) defines it.
Every member is of the tick that gave `state`, and that tick is the last
deploy phase, or unread survey, before the document's own tick: a command
that the document's tick decides shows from the next document on. A phase
that has run neither prints `Held` with `Rebuilding` beside the gate's
members as they stand. Five rules bound what a
member shows. Beside `rebuilt` false, a zero in `unreleased`, `transfers`
or `moves`, an empty `abandoned` and a `null` `release` show nothing of the
controller's log, which that gate has not taken: record them as unread. A
document below format 11 holds `state` and `reason` alone:
read `format` first, and record each other member as unread, never as
zero, false or empty. A document of format 11 holds neither
`abandoned_rows` nor `rows_max`: record the two as unread. `release.on_target` and an operation's `exiting` read
`null` where the tick read no zone or holds no fresh report of the host,
which is unknown and neither zero nor false. `abandoned` lists at most 32
operations: where `abandoned_omitted` is above zero the list is cut, and
the operations it leaves out are read from the controller's action log.
`abandoned` holds the abandons of the gate that published it and of each
gate whose record it took: a gate that took the record of the gate before it
lists that gate's abandons too, and an abandon of a gate whose record was not
handed on stands in the controller's action log alone.

```sh
sudo -u {reconciler_user} /usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none | jq '{format, zone, tick, observed_us, gate}'
```

### Reading a host report

A host report entry carries the fields of
`crates/kestrike/src/failover/report/contract.json` (`entries.recovery.*`,
`entries.flip`, `entries.withdrawal`, `entries.registrants`, `entries.exit.status`
and the rest), one entry for each volume. On a drive that several owners share,
each owner has an entry of its own, under its range's name and its own shard,
and each alarm row reads it
([RB-hold-device](RB-hold-device.md#one-owner-of-several-that-share-a-drive)).
The contract also holds `second_owners`, for a volume that two owners serve
under one name: no alarm row reads it, and no program of this tree writes one,
so the word `report` prints it empty. An alarm
names the series (writer host, shard, volume) whose entry fired. The tool that shows an
operator a host report (`{report_viewer}`) is the word `report` of the
reconciler's program
([the reconciler guide](../../agents/reconciler.md#commands)):

```sh
sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler report --config {config} <report file> 2> <capture>
```

Its input is `{config}` and the absolute path of one file that holds a
host's sealed report, and `<capture>` is the operator's own fresh file for
standard error, as for the word `sealed`
([reading the reconciler status](#reading-the-reconciler-status)). The word reads `{directory_file}`, hands the file's
bytes to the report reader under the report key that the directory file
holds for the host in the report's header, and prints the report as JSON
under the contract's field names and labels: the header, the host part
and each entry under `entries`, so `entries.exit.status` reads
`jq '.entries[] | .exit.status'`. It prints the members that its own build
names. A program whose reader ends at schema 15 refuses a report of schema 16:
exit 1, with `Schema { found: 16 }` in the parentheses. A program that reads
schema 16 and was built before the word printed its new members prints such a
report with exit 0 and leaves out `get_refusals`, `unanswered` and
`second_owners`. So read a report with a program at least as new as the build
that sealed it.
It prints no key, takes no file lock and
writes nothing. It runs as `{reconciler_user}` on `{reconciler_host}`,
since the directory file holds the keys: the command line needs a sudo
rule of its own there, which allows exactly that line as
`{reconciler_user}` and which the read role's one rule does not give. A
run of the word ends 0, 1 or 2, and a start can fail ahead of the word.
Exit 0: the reader accepted the report,
and it is printed. Exit 1 is one of two ends, which the one line in the
capture tells apart. Where the line opens
`kestrike-reconciler: report file`, with the file's path and the cause
behind it, the word refused the report file and wrote nothing to standard
output: the file is
absent or is no input file, or the reader refused its bytes, with its
refusal in parentheses, `Writer` for a host that the directory file holds
no report key for and `Tag` for bytes that do not verify under that key.
That line describes the file that was refused, and says nothing of the
host that wrote it. Where the line opens
`kestrike-reconciler: standard output:`, standard output refused the
answer and can hold its first bytes.
Exit 2: a refused command line, with the usage, a refused `{config}` or a
refused directory file, one of another zone than `{config}` names among
them. A failure ahead of the word is `sudo`'s own end, the CPU check's
exit 126, or a start that could not set the core limit or the file size
signal's action. Discard what standard output holds unless the word
ended 0. The file that holds a host's report:
`TBD - BLOCKS EXECUTION`. On this tree no production binary runs an owner
process or a host agent and none seals a host report, so no host
report exists outside a lab build, whose supervisor, where it built its host
agent, seals one each second into the file `report` of its state directory,
and the reconciler's report source answers `Unreachable` for every host
(`crates/kestrike-reconciler/src/sources.rs`). That file is the report of one
state directory's lab store, under that directory's host number and key, with
its volume's entry under the lab store's shard or, on a drive of several
owners, each range's under a shard of its own: a reader merges no two
directories' files and reads none as a whole host's. It holds the last report installed, which stays behind a stop, a
`reset`, a start that built no agent and a failed install, so a reader judges
whether it is current by the writer boot, the sequence and the stamp its bytes
carry. One sign that another host report gives of a child on another link
version is not this file's: its `producer.missing` reads unavailable, since
the supervisor gives its agent no sync, so no `producer-missing` ticket
follows from it. In this file, as in any host report, a status that is refused
for its link version adds no entry and takes none away at its receipt, so an
entry of the volume can stand beside a count `other_version_statuses` that
rises. Such an
entry is the last status of a child that has ended: an ordinary one for the
3 s behind its receipt in which it is fresh, or a final held one. The agent
keeps a final held status until it takes a later status of the volume, with
one exception: a `Starting` status of a later child that carries the label
`held` and no entry leaves it for up to the restart grace of 60 s from that
status. An agent that is given a sync keeps it only while the records of its
last sync support it. The supervisor's agent drops it, with each other status
it holds of the volume, where the supervisor's record file reads shorter than
its own appends left it, as a `reset` leaves it
([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error)). The supervisor also tells its agent of each child's
first status that it refuses for its link version, and that status starts the
same grace; neither a later `Starting` status nor a later refused one starts
it again. So behind a child whose statuses are all refused the entry of a
child before it stands in a report for 60 s at most, counted from the first of
them, and for as long as no later child publishes or writes a status and the
supervisor reads no cut of its record file, it stands in each. The volume has no entry where no held status stands for it, its last
status is stale or carries no entry, as a child's first `Starting` status
does, and the agent keeps no status of the volume for one more report. It
keeps two for that: the last status of a tenure, where a later status replaced
its row while a count of refused capture starts, failed reads, failed writes or
unanswered commands stood above what a report had carried, and the final status
of a start that ended held short of service. So
neither an entry, nor its absence, nor a quiet alarm shows that the running
child's statuses are accepted. The supervisor says one line on its error
stream for each child's first status that it refuses for its link version,
and a stream that refuses the line drops it.

**Why an owner refused gets.** `get_refusals` of an entry counts the refusals
of gets with status 7 (`RequestPressure`) since the owner's tenure began,
under six causes. A report of schema 16 carries the counts. Under a lower
schema each reads null, which is an unknown count and never 0. A restart and a
handover each start a new tenure, whose counts begin at 0, so take a
difference only between two entries that read the same `tenure`. A count that
reads 4,294,967,294 stands for that many or more, so a difference with it is
unknown. The owner writes the last counts of a tenure, whole, into the journal
of its unit, in the line `get-refusals`
([the hosted client's guide](../../agents/hosted-client.md)).
A client may ask a refused get again, and an owner at its limit refuses by
design, so no alarm reads these counts. The counts `reads` and `table` are the
exception by their meaning and have no alarm either: where a client reports
status 7, read both in the entry and take the row below.

| Count | What was at its limit | What to do |
| --- | --- | --- |
| `deadline` | The host's network allowance: the owner sends at a rate held to it, and the get's bytes could not leave in time. | Give the host more allowance or fewer owners, or let the service wait longer. |
| `peer` | The gets that the owner gives one client. A get that waited for a place counts here once its first repeat found none. A drive that stops or answers slowly counts here as well: it holds the owner's gets, and each further get finds no place. | Where `entries.served` rose more slowly between two reports of one tenure while this count rose, look at the drive first. Else lower the gets that this client keeps in flight, or give the owner more: on `ebs`, provision more operations and bytes a second on the volume and state them as the owner's `volume_iops` and `volume_bytes_per_sec`, which set its gets. |
| `reads`, `table` | The owner's reads and read buffers, or its request table. A planned owner reaches `peer` first and should read 0 here. | Send the entry to `{escalation_owner}`. |
| `busy` | The get's wire slot, which another request of its client still held. A get sent again while the slot is held counts again. | Nothing at the owner. |
| `followers` | The gets that may wait for one put of a missing key. | Nothing at the owner. |

**Why an owner refused puts.** `put_refusals` of an entry counts the refused
puts of the tenure under seven causes, by the rules of `get_refusals` above, in
a report of schema 15 or later. No alarm reads them. The status is what the client read.

| Count | Status | What was at its limit |
| --- | --- | --- |
| `journal` | 5, or 3 where the check of the room finds the tenure's log not yet open | The journal's room, or the bound of the tenure's log. Where the log stands at its bound, `entries.roll_due` reads true and `handoff-due` fires. The flag reads true behind a failed write of the metadata area as well ([RB-route-deploy](RB-route-deploy.md)). |
| `slots` | 9 | The object slots. `volume-slot-bound` fires where units stand free beside it; read `entries.holdings`. |
| `runs` | 9 | The runs of free units of the put's size. A sound owner at its planned load reads above 0. |
| `retired` | 9 | The units of removed objects that no journal record has given back. No owner of the tests came there: send the entry to `{escalation_owner}`. |
| `class`, `client` | 7 | The puts of one size class, or of one client. A sound owner at its planned load reads above 0. |
| `other` | 3, 5, 7, 9 or 25, and the status of any other end ahead of the put's reservation | A cause with no count of its own. A full key chain reads 5 here and not in `journal`; the contract's note of the field lists the rest. |

The seven count refusals ahead of the owner's grant. A put that the owner
granted and that fails at its publication counts in none of them, and no other
field of the report counts it: one that waited for the journal's room behind its
written body ends with status 5 at the end of that wait, or 3 under a log that never
opened, while `journal` stands still.

**Three more counts that no alarm of their own reads.** `entries.fills_waiting`
is a level: the puts that the owner has taken and that wait for room. By its plan
and its store a sound owner reads above 0 in none or in nearly all of its
reports. The level shows no refusal: `put_refusals.runs` counts the puts that
waited for units and got none in time. `entries.store_silent` counts asks that
stand in `entries.store.unknown` as well, which `store-unknown-rate` reads: go by
[RB-store-degraded](RB-store-degraded.md). `entries.exceeded` holds the four
times that the provider held I/O back over a limit, since the volume was
attached. Take the difference of two reports of one tenure that stand two
seconds or more apart. A rise of a `volume_` time asks for more provisioned
operations or bytes a second on the volume, a rise of an `instance_` time for a
larger instance or fewer volumes on it.

### An entry that a report leaves out

A report can lack the entry of a hold that stands or of a process that runs. For a running process the
host's agent seals no entry once the last status that it took is more than 3 s old, as where it refuses
each later one, nor for a first status that carries none. One case is excepted: for a role that the agent's
last sync gives this host as owner, a `Starting` or `Recovering` status with no tenure and no entry seals a
short entry with no tenure, also once it is stale, where the status is labelled `held` or the role has
started twice or more with no service between. So a `starting` entry does not show that its process still
publishes. Two more causes can displace an entry that would seal. A report holds 128 entries at most and
leaves the rest out. And a last or final status that the agent kept of a process that ended takes its
volume's one entry for one report, also in a report below 128 entries; where the agent kept both, they take
two reports. A later report can lack the entry again.

So a missing entry, or one of another tenure or volume, is unknown: it shows no end of a hold, no stopped
process and no outage. Look the entry up once where the step says no other count, record it as not read, and
go on as the step's Deviation says for such an entry; where the step has none, escalate to
`{escalation_owner}` with the report and the shard record.

The alarm rows `hold-store`, `hold-device` and `unknown-recovery-write` read one accepted report. The series
of such a row is the writer host, the shard and the volume. Such a row
fires once for each unbroken run of accepted reports that hold a match for its series. A report with no
match ends the run though the hold stands, and the next match fires the row again; one matching entry in
the place of another does not. A hold that no accepted report carries fires nothing. So a second page by
itself shows neither a rerun nor a new refusal, and no page shows no recovery. Another row over a held entry can
have a rule of its own: `retention-damage` fires once for a tenure, whatever reports leave the entry out.

### The serving check

A step that asks whether the owner of a shard serves asks it by this check:

1. Read the shard record, strongly consistent ([reading a store record](#reading-a-store-record)): its
   owner, its active volume, its `generation:` `g` and its `attempts:` `E`.
2. Behind that read, read the report of that owner's host ([reading a host report](#reading-a-host-report))
   twice, two sealing periods of its writer or more apart. Both reads show one `writer.boot`, which the report's
   source establishes as the host's current writer. The `sequence` of the later read is higher by so many seals
   that their periods together pass 3 s: by four or more where the writer seals each second. The agent seals one
   status for up to 3 s behind its receipt (`STALE_US`) and leaves a period or more between two seals, so the
   later report then holds a status that it took behind the earlier seal.
   `report_period_us` of the reconciler's configuration is the writer's period only where the deployment's
   evidence says so; a lab build's supervisor seals each second. Where the period or the current writer is
   not established, the check is unproven.
3. In each of the two reports take the owner entry of the shard and its active volume at the tenure
   `(g, 2E)`: `entries.tenure.a` is twice the attempt counter. It passes where `entries.serving` reads
   `serving`, `entries.phase` neither `held` nor `parked`, `entries.withheld` false and `entries.refusal`
   null. An entry of phase `held` or `parked` can keep the serving state of the tenure that ended, so read
   the phase first.
4. Read the shard record again. It names the same owner, active volume, `g` and `E`. Where it names others,
   begin again at 2 with the new record, inside the step's own time: a pair read ahead of the record that
   selects a tenure says nothing of that tenure.
5. Both reports are fresh: a bound on the time from each seal to its read, the delivery in it, lies inside
   the age that the deployment admits. A recent read and the rise of `sequence` give no such bound. The
   stamp `sealed_at_us` is a best-effort reading of the writer's wall clock, and gives one only with a stated
   bound on the error between that clock and the reader's. This tree specifies neither the age nor a read that
   bounds the time, so a reader leaves the check unproven. On a lab build's own host the two clocks are one,
   and the stamp is still no less than the writer's stamp before it: behind a clock that stepped back, an old
   report can carry a recent stamp. There the reader records the age that he took where evidence bounds the
   steps of that clock, and leaves the check unproven where none does.

The `sequence` orders the seals and dates none of them. Where a step needs a status from behind an event, as from
behind a recovery, no order of seals shows it: the owner takes its status ahead of publishing it, and that status
can reach the agent behind a seal that followed the event. For such a step the check is unproven, and what the step
holds stays held, unless the evidence puts the owner's reading behind the event. Where that evidence is a bound on
the delay from the owner's reading to the seal, the earliest possible time of the seal less that bound has to lie
behind the latest possible time of the event.

One fresh report is not enough. Where a process ended and a later one of the volume published ahead of
the next seal, the agent can keep the ended tenure's last status for one more report, with its serving
state, and the record names that tenure until the later process commits its own.

A pass shows that the process of that one tenure published service, in the status that each report sealed.
It does not show the state at the seal, at the read or at the act: a status can be 3 s old when it is
sealed, and where the owner ended between the two seals, the later report can carry such a kept status. A
missing or mismatched entry, a second report that does not come and a pair that does not advance show
neither service nor an outage. The check is then unproven: leave each hold and each block as it is, and
take the step's Deviation.

One entry that reads serving names a candidate, and the step's decision takes the check. A step that only
holds an act back because an entry reads serving needs that one entry: the claim costs a wait, and it does
not prove that the owner lives. Any other step that can have one report alone says so. Its reader then knows what the entry
held when that report was sealed, and does not know whether the process that gave it still runs.

### Reading a store record

The store is one DynamoDB table. An item's key `pk` is the text of its store key
(`crates/kestrike/src/storage/store/dynamo.rs`, `fn text`): `shard#<shard>`
for a shard record, `volume#<volume id>` for a volume record,
`replacement#<shard>` for a replacement receipt, `standbys#<zone number>` for
the standby census and `page#<shard>#<page>` for a coverage page. The item holds
the record's bytes in `val` and its version in `ver`. Read it strongly
consistent, and take the item's `ver` and its `val` from the same reply
(`--query '[ConsumedCapacity.TableName, Item.pk.S, Item.ver.N, Item.val.B, Item.wid.B]'`),
so the version printed is the version of the bytes decoded. The request asks
for the consumed capacity, and the query takes the table's name from it as
the reply's first field, so a reply that holds no item still opens with that
name, and an output that opens with another field is no reply. The query
takes the item's `pk` behind that name, and the commands hold it to the key
entered: an item that stands under the key holds its `pk` whatever else it
holds, so a reply with none of the four is an absent item, and a reply with
the `pk` and none of the three is an item that cannot be read. The request
names the table by `{store_table}`, the table's name, and the reply carries
the name as the request gave it. `kestrike-record "$pk"`, a binary of the `kestrike` crate,
decodes the `val` that `base64 -d` gives it on standard input, in bash. A read
has three parts, in this order: the decoder's build, one decode of a record
this tree tracks, and the commands, the bash block that reads the store.

The block under this paragraph is the build: enter it whole at the checkout's
root, and enter the command it holds in no other form. Build the
decoder in a clean checkout of `main`'s head: remove the file
`target/release/kestrike-record` where the checkout holds one, then run
`cargo build --release -p kestrike --bin kestrike-record --target-dir target`,
on a host that holds the native SPDK install the crate links (the build stops and
names it where it is missing). Give the build the checkout's commit in
`KESTRIKE_SOURCE_REVISION`, the variable from which the decoder answers
`--version`: the lines below read the commit as
`crates/kestrike/help/kestrike-bind.md` reads it for the binder's build, remove
the file and run that command; the command without the variable builds a
decoder that records no commit.
`--target-dir` puts the build under the
checkout's `target` directory whatever target directory the shell or Cargo's
configuration names, so behind a build that ends with status 0 a file at
`target/release/kestrike-record` is the one that build made. Where the build
fails, or no file stands there behind it, as under a configuration that names a
build target, stop: correct the configuration and build again.

```sh
(
  revision="$(GIT_DIR=.git git rev-parse --verify HEAD 2>/dev/null)" || revision=
  if [ -n "$revision" ]; then
    changed="$(GIT_DIR=.git git --no-replace-objects -c core.useReplaceRefs=false --no-optional-locks status --porcelain --untracked-files=no)" || exit
    [ -z "$changed" ] || revision="$revision-dirty"
  fi
  rm -f -- target/release/kestrike-record &&
    KESTRIKE_SOURCE_REVISION="$revision" cargo build --release -p kestrike --bin kestrike-record --target-dir target
)
```

Record that
checkout's commit (`git rev-parse HEAD`) when it builds, and put the checkout's
`target/release` directory on `PATH`, since the
commands call the decoder by its name: at the checkout's root,
`PATH="$PWD/target/release:$PATH"` puts it ahead of the other entries, in
each new shell.
The recorded commit names the decoder that ran only where that name resolved
to the built file: the commands run what the shell finds under the bare name,
a function or an alias of that name or an earlier entry of `PATH` among them.
So ahead of each decode, in the shell that runs the commands, enter
`hash -r; type -a kestrike-record`, and go on only where its first line names
the file `kestrike-record` in that checkout's `target/release` directory;
record that line with the decode. The line shows what the name resolved to
when it was entered, and a file replaced behind it is not shown. Where it
names a function, an alias or another file, the decode is of an unknown
build: correct the shell or `PATH`, and decode again. Behind that line enter
`kestrike-record --version`, and go on only where it ends with status 0 and
its first line reads `kestrike-record`, one space and the recorded commit, with
nothing behind it on that line; record that first line with each decode. The
lines under it name the record formats the build reads. A first line that
holds the word `unrecorded` in the commit's place, at status 1, is a build whose
command gave
no `KESTRIKE_SOURCE_REVISION`, and a commit with `-dirty` behind it is a build
of a checkout in which a tracked file differed from that commit: build again
as above.

A decoder built so runs on a host of the same architecture that holds no such
install, where that host holds the shared libraries the file names and its
CPU has the features that the build's native install is compiled for. The file
names no library of the install: a build on aarch64 names seven,
`libc.so.6`, `libm.so.6`, `libgcc_s.so.1`, `libcrypto.so.3`, `libssl.so.3`,
`libuuid.so.1` and `libnuma.so.1`, and the loader takes each from the host
that runs the file, with what those name in turn, as `libz.so.1` where the
host's `libcrypto.so.3` names it. On the host that takes the copy, `ldd` on the
file lists them: go on
only where it names a file for each. No command of this tree brings the file
to such a host: copy `target/release/kestrike-record` there, hold `sha256sum`
of the copy to that of the built file, put the copy's directory on `PATH`, and
make the reads of `type -a` and of `--version` above on that host, where the
first line of `type -a` names the copy. A host that lacks one of the libraries
starts no decoder: the loader names the library on standard error, the
commands below print that line ahead of `no decoder`, and a step that reads a
store record there stops at the read and escalates to its runbook's
escalation owner. A build on aarch64 holds the native layer's CPU check
([the reconciler guide](../../agents/reconciler.md#exit-codes) names its
source), which runs ahead of the decoder's own first instruction. A host
whose CPU lacks a feature that the check compares for the build's native
install starts no decoder either: the copy ends at status 126 with the
check's line,
`kestrike-record: refused: this host's CPU lacks <features>, which the native install in this process is compiled for (<core>); start it on a host whose CPU has them, or start a build made for this host's CPU`,
which `--version` prints there and which the commands below print ahead of
`no decoder`. `ldd` shows nothing of it. The record is then read on a host
whose CPU has the features the line names, or by a decoder built against a
native install made for that host's CPU
([RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service)
states the cores the tree holds an install record for and the host on which
no build helps); where neither is at hand, a step that reads a store record
there stops at the read and escalates to its runbook's escalation owner.

Then, behind the reads of `type -a` and of `--version`, decode once the volume
record this tree tracks, ahead of any record of the store. At the checkout's
root the command below
reads no store, prints the lines under it and ends with status 0; a host that
holds a copy of the decoder takes a copy of that record's file. Other lines or
another status show a decoder that is not this build or a file that is not the
tracked one: stop, and build again.

```sh
kestrike-record 'volume#vol-0b' < crates/kestrike/src/failover/fixtures/volume-v2.rec
```

```text
key: volume#vol-0b
format: 2
volume: vol-0b
state: active
source: provisioned
lineage: none
modification: none
layout: units 2455207 slots 3 slot_units 818402 entries 33554432
next: 4
forced: true
fence: 12884901898 generation 3 epoch 10
shard: none
pairs: 1
pair: host 12 exhid e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1 key epoch 3 incarnation 7 attach 3
events: 2
event: seq 2 force host 9 era 2 instance none
event: seq 3 attach host 12 era 8 instance none
```

The commands below read the store. Enter
the commands whole, then type or paste the key on one line where they wait.
The commands name themselves `store_read` in the shell they are entered in
and read one key: for each further key enter `store_read` there, then the
key. It reads under the values that the commands were entered with: its
`table:` and `region:` lines print two of them, and its `instance:` line the
table that the three led to. For another value, and in another shell,
enter the commands whole again.
The commands hold each value of the operator file once: ahead of entering
them, replace `{region}`, `{store_table}` and `{store_read_profile}` on the
line of their own, between the quotes. Both requests and the check of each
reply's first field read the three values from that line.
The commands read the key in their own subshell, into a name they unset there
first, as a name reference and then as a variable, so no value, no attribute
and no reference to another name that the shell holds under one of their
names reaches the read: the key enters as data, and the decoder's key check
reads it as written. That holds for a key line with no NUL byte: bash drops a
NUL byte from the line it reads, so a listed key that holds one cannot be read
by these commands and is recorded as listed and escalated, as a key that spans
lines is. Behind the key check the commands print `pk:` and the
key they read, and a decoded record opens with the decoder's `key:` line.
Compare both lines with the key entered: a reading whose `pk:` line or
`key:` line names another key is a reading of that other key, and the record
of the key entered stays unread. Behind the `pk:` line the commands print
`table:` and `region:`, the table's name and the Region that the requests
name: record both lines with the decode. They state what the requests
asked and name no account, which the profile selects. A value of the three
that names nothing ends the commands there with `read failed` and no
request: an AWS CLI that is given an empty Region can ask its profile's
own. Behind those two lines the commands ask the store for the table's
description, under the same three values, and print `instance:` and the
`TableId` of the table that answered, in lowercase, ahead of the item's
request: record that line with the decode as well. Hold it to the `TableId`
in the line `store table ... opened` of the zone's running reconciler
([the reconciler guide](../../agents/reconciler.md#configuration-file)
states the line, and step 3 of [RB-control-plane](RB-control-plane.md) reads
it from the unit's journal). Equal, the table described is the zone's store;
the reply behind the line names no table instance, as the rule for `no item:`
below states. Another `TableId` is another table under that name, as one of
another account or Region, or a restored copy: take every reply behind it,
`no item:` among them, as a record that cannot be read. Where one of the three
values is wrong, set it right and read again. Where all three are right, the
name was given to another table, and the reply stays one that cannot be read.
A key
that the store client writes holds no newline (`fn text` above), so a listed
key that spans lines, like any key the decoder refuses, is no record the
reconciler reads: record it as listed and escalate it to the runbook's
escalation owner.

```bash
store_read() (
  shopt -u nocasematch
  unset -n LC_ALL pk probe refusal expected reply row ver val fields s region table profile place &&
  unset -v LC_ALL pk probe refusal expected reply row ver val fields s region table profile place &&
    export LC_ALL=C && IFS= read -r pk || { echo 'key refused'; exit 2; }
  probe=0; refusal=$(printf x | kestrike-record "$pk" 2>&1) || probe=$?
  expected="kestrike-record: the 1 bytes do not decode as the record of $pk"
  case $probe in
    1) [ "$refusal" = "$expected: Length" ] || probe='no decoder';;
    0|2) probe='key refused';; *) probe='no decoder';;
  esac
  [ "$probe" = 1 ] || { refusal=${refusal%%$'\n'*}
    printf '%s\n' "$refusal" >&2; echo "$probe"; exit 2; }
  echo "pk: $pk"
  region='{region}' table='{store_table}' profile='{store_read_profile}'
  echo "table: $table"; echo "region: $region"
  [ -n "$region" ] && [ -n "$table" ] && [ -n "$profile" ] ||
    { echo 'read failed'; exit 2; }
  place=$(AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb \
      describe-table --profile "$profile" --region "$region" --table-name "$table" \
      --query 'Table.[TableName, TableId]' --output text && echo .) ||
    { echo 'place unreadable'; exit 2; }
  [ "${place%%$'\t'*}" = "$table" ] || { echo 'place unreadable'; exit 2; }
  place=${place#*$'\t'}
  row=$'^[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}\n\\.$'
  [[ $place =~ $row ]] || { echo 'place unreadable'; exit 2; }
  place=${place%$'\n'.}; echo "instance: ${place,,}"
  reply=$(AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb \
      get-item --profile "$profile" --region "$region" --table-name "$table" \
      --consistent-read --return-consumed-capacity TOTAL --key "{\"pk\":{\"S\":\"$pk\"}}" \
      --query '[ConsumedCapacity.TableName, Item.pk.S, Item.ver.N, Item.val.B, Item.wid.B]' \
      --output text && echo .) ||
    { echo 'read failed'; exit 2; }
  [ "${reply%%$'\t'*}" = "$table" ] || { echo 'item unreadable'; exit 2; }
  reply=${reply#*$'\t'}
  [ "$reply" != $'None\tNone\tNone\tNone\n.' ] || { echo "no item: $pk"; exit 2; }
  [ "${reply%%$'\t'*}" = "$pk" ] || { echo 'item unreadable'; exit 2; }
  reply=${reply#*$'\t'}
  row=$'^([1-9][0-9]{0,19})\t([A-Za-z0-9+/]+={0,2})'
  row+=$'\t[A-Za-z0-9+/]{21}[AQgw]==\n\\.$'
  [[ $reply =~ $row && ${BASH_REMATCH[2]} != None ]] ||
    { echo 'item unreadable'; exit 2; }
  ver=${BASH_REMATCH[1]} val=${BASH_REMATCH[2]}
  [ ${#ver} -lt 20 ] || [ "$ver" \< 18446744073709551616 ] ||
    { echo 'item unreadable'; exit 2; }
  printf '%s' "$val" | base64 -d > /dev/null ||
    { echo 'item unreadable'; exit 2; }
  echo "ver: $ver"; set -o pipefail
  fields=$(printf '%s' "$val" | base64 -d | kestrike-record "$pk") ||
    { s=$?; echo "val: $val"; exit "$s"; }
  printf '%s\n' "$fields"
)
store_read
```

The commands print `pk:` and the key they read, then `table:` and `region:`,
the table's name and the Region that the requests name, then `instance:`,
the `TableId` of the table that answered, then `ver:`, then the
decoder's `key:` line, its `format:` line,
the format version the value carries, and labeled lines for the record's fields, each
under its name: volumes and instances by their IDs, hosts by their fleet
numbers. `kestrike-record --help` lists each kind's lines. A shard record
prints `shard:`, `generation:` (`g`), `active:`, `owner:`, `attempts:` (`E`),
`spare:`, `checkpoint:`, `cut:`, `pages:`, `page_cap:`, `namespace:`,
`ancestry:` with one `suffix:` line for each suffix, `standby:`, `reach:`,
`label:` (its state and format ID, or `none`) and `binding:` (its instance and
execution, or `none`); formats 2 and 3 print `reach: shared`, `label: none` and
`binding: none`. A volume record prints `volume:`, `state:`, `shard:`, one `pair:`
line for each recorded pair and one `event:` line for each attachment event
(its number, kind, host, era and instance) among its fields. A census prints
`zone:`, `slots:` and one `slot:` line for each reserved slot, with the shard,
the generation, owner and attempt counter it was reserved for and its host. A
replacement receipt prints `attempt:`, `phase:` (`open`, `issued` or `created`
with its volume), `held:` and `released:` among its fields. A session's
number above 0, on a `checkpoint:` or a `suffix:` line, and a `fence:` above 0 of a
volume record or a coverage page print the words `generation` and `epoch`
behind the number with its two parts, the quotient and the remainder by
4,294,967,296, as `12884901898 generation 3 epoch 10`: a step that splits
such a number reads the two parts there, and the split judges nothing. A
shard record's own session is its `generation:` with an epoch of twice its
`attempts:`. The decoder,
`crates/kestrike/src/bin/kestrike-record.rs`, prints a value only where the
record's own decoder accepts it: `Record::decode` of
`crates/kestrike/src/failover/records.rs` (shard records, volume records and
coverage pages), `failover/standbys.rs` (the census) and `failover/loss.rs`
(the receipt). It reads standard input alone, and no store, file or credential.

Seven outcomes leave the record unread or undecoded, and a step takes each as
unknown and never as evidence of what the record holds: a key line that the
commands do not read whole, a name of theirs, `LC_ALL` among them, that the
shell holds read-only
and a key check that ends with status 0 or 2 each print `key refused`: 2 is
the decoder's status for a key it refuses, and its setup ends with 2 as well
where it fails, so behind that status the word can name a fault of the host
and none of the key. Where the key check ran, the commands print on standard
error, ahead of the word and ahead of `no decoder`, the first line the check
wrote: a line that quotes the key, as
`kestrike-record: "shard#7 " is no key of a store record` does for a key with
a space behind it, is the decoder's refusal of the key as the commands read
it, and an empty line is a check that wrote nothing, as a failed setup does.
The first decode above, made again, tells the two apart: where it prints its
lines at status 0,
the decoder runs on this host now, and the key's line is at fault or the
shell is: enter the key again on one whole line in a new shell. Where it
ends otherwise, the fault is the
host's or the build's. A decoder that does not run, or whose key
check ends with a status other than 0, 1 and 2, or with status 1 and another
message than its refusal of the one byte it is given, prints `no decoder`, each ahead of
the read; a request for the table's description that fails, or whose reply
does not open with the table's name or holds no `TableId` of 32 hexadecimal
digits in groups of 8, 4, 4, 4 and 12, prints `place unreadable`, and the
commands ask for no item; a read that
fails prints `read failed`; a reply that does not open with the table's name,
or that is not, behind that name, the one line of the key entered, a
version, a value and a 16-byte write ID the store writes prints
`item unreadable`, an item that holds its key and none of the three among
them; a value that names another shard, volume or zone than the key
exits 1 and names both keys; a value that does not decode as the key's kind
exits 1 and names the decoder's refusal. None of them prints a field, and
where the decoder refuses a value the commands print the item's `val` in a
`val:` line for the record. Behind the `ver:` line the commands print the
decoder's fields only where the second conversion and the decoder both exit
0, and their status is then the decoder's where the decoder fails, and the
conversion's where the conversion alone fails:
a decode that ends with another status, or that a signal ends, prints the
`val:` line and no field, and leaves the record undecoded. Each outcome word
above ends the commands with 2. `key refused` and `no decoder` are faults of the key or of
the operator's host: correct the key or the decoder's build, and read again.
The commands read no whole key line where the line ends without its newline;
where the shell holds one of their names, `LC_ALL` among them, read-only, the
shell's message on
standard error names it, and the read is made again in a new shell.
`place unreadable` and `read failed` also cover a fault of the operator's side, a profile that does
not resolve, credentials that have expired or a role that may not read the
table or its description among them, which the AWS CLI's message on standard error names: correct it and read again, and take a step's
path for a failed read where the message names the store or the read's
deadline and refuses no right. A step that names no path for a record it cannot read or decode
stops there, takes nothing from the record, and escalates to its runbook's
escalation owner with the printed lines. A reply that holds its consumed
capacity under the table's name and no item prints
`no item:` and the key the read asked for: the strongly consistent read shows
that no item stands under that key as
written, in the table that stood under the name at the item's request. The
reply names no table instance: the `instance:` line is of another request. A
second read can show that the name has more than one, and neither two equal
nor two different lines tell which table answered an item's request. But for
the `instance:` line, the lines of a miss are the same where the three values
lead to an empty table of the same name, in another account for example, so
hold the `instance:` line to the running reconciler's line
`store table ... opened`. Where it holds the same `TableId`, the description
that the tool asked for ahead of the item was of the zone's table: that is what
a step means by a proved place, and a step that states a rule for that absence
follows it. This check does not see a table that was deleted and made or
restored anew under that name around the read, and a description can lag behind
such a turn. Where somebody is at such work, or was since the reconciler wrote
its line, take the reply as a record that cannot be read. A decoded record
proves no place: a restored copy of the table
keeps its bytes, `namespace:` among them. Under another `TableId`, and in every
other step, take the reply as a record that cannot be read. The scan of
[RB-orphan-cleanup](RB-orphan-cleanup.md) step 2 and the capture of
[RB-unknown-write](RB-unknown-write.md) take the three values for themselves
and print no such line: prove their place by `Table.TableId` of the
`describe-table` command of [RB-control-plane](RB-control-plane.md) step 3,
entered with that form's own three values, equal to the same line of the
reconciler. That check has the same limit: where somebody is at such work, or
was since the reconciler wrote its line, the place of the scan is not proved
and the check of the capture cannot be made. On an
HTTP 200 whose body is cut short, is empty or is a page of a party on the
path, the AWS CLI ends with status 0 and prints `None` for each field of the
query: the commands print `item unreadable` for that output, and it shows
nothing of the key. The read
ignores the endpoint URLs that the shell's environment and the profile's
configuration set, so it goes to the own endpoint of `{region}`; that selects
the endpoint and authenticates no table. The commands check the item's `pk`,
`ver`, `val` and `wid` as the store client reads them: a `pk` that is not the
key entered and a `wid` that does not decode to
16 bytes print `item unreadable`. They convert the value twice, once into
`/dev/null`, which shows that the whole value converts, and once into the
decoder under `pipefail`, so a conversion that fails there ends the commands
with a status other than 0. They call `command aws`, so the read runs the AWS
CLI on `PATH` whatever alias or function the shell defines under that name.
They unset `LC_ALL` with their own names and then export `LC_ALL=C`, with
`nocasematch` off, so the checks of the reply match ASCII characters alone and
in their case, and each program the commands start runs under the C locale,
whatever value, attribute or reference the shell holds under `LC_ALL`.
A decoder older than a record's writer refuses a later format with `Length` or
`Version`: on either refusal from a build of a commit behind `main`'s head,
build again from `main`'s head and decode again before the step takes its
branch for a refused value; a refusal from a build of `main`'s head takes that
branch. The branch holds whatever range a build declares for the record's
family: a refusal behind which the decoder's line `kestrike-record: cause:`
names a format field inside the range that its `--version` prints for that
family shows a value of a format the decoder reads that it still refuses, as
a cut value and a volume record in format 4 with no shard are, so a read
range that holds a record's format shows no decode of the record; keep the
`val:` line and the refusal's lines with the decode's record. A coverage page
holds no shard or page number of its own, so a page
value read under another page's key decodes and prints as that key's page:
only the key says which page the value is.

A step takes each outcome of the read by its own text first. Where the step names no other act, it takes these.
A decoded record: the step's branches. `no item:` and the key: the step's rule for that absence, and where it
states none, the act for a record that cannot be read. `key refused`: read the key again from
its source and read once more. `no decoder`: correct the decoder's build or its place on `PATH`, or remove an
alias or a function that the shell holds under `kestrike-record`, and read once
more. Where either outcome stands, escalate with the printed lines. `read failed` and
`item unreadable`: escalate with the output, behind the one further read that a corrected fault of the
operator's side allows. `place unreadable`: the same act, and no item was asked for. A `ver:` line with a `val:` line and no field: escalate with the output; the decoder
refused the value or ended on another status or a signal, and its message, where it printed one, says why.
Each escalation goes to the runbook's escalation owner, and the step takes nothing from the record.

### Reading the clock probe

The probe of check 12.2 of [RB-activation step 12](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock) is the word `clock-probe` of the image inspector, `kestrike-inspect clock-probe`,
which makes the three reads of that check in one run on one host and prints its own reader's reading with its bounds. Its
words are `--segment` and `--marker`, the two paths, which default to `DEFAULT_SEGMENT` and `DEFAULT_MARKER`
(`DEFAULT_SEGMENT` is `/run/kestrike-clock/shm0` on AArch64, the path the daemon's audited build writes, and
`/var/run/clockbound/shm0` on x86-64);
`--scale` (`utc-smeared` or `utc-stepped`), `--read-attempts` and `--bracket-limit-ns`, the scale, the read
attempts and the suspend-bracket limit the owner passes to `SegmentV2::open`; `--max-uncertainty-ns`, the maximum
uncertainty of the owner's clock contract; and `--wait-ms`, the bound that step's Timeout names, or, for a change that
names no bound, the word `--no-wait-bound` in its place, which takes no value and which the probe refuses
beside `--wait-ms`; the scale, the two counts and the width have no default, and a run is given one of the
last two words. The word runs as the user the owner's process runs under: it opens the segment and the marker device
for reading, each without waiting for another process, reads beside them the `ns` directory of its own process
alone, constructs its own reader over the two opened files by `SegmentV2::from_files`, takes its `read` and writes
no file; its reader keeps those two files for the run, where an owner's reader on AArch64 opens its two paths
again ahead of each admission of a writer, so a run started behind a segment file made anew reads the file an
owner takes; the access under which an operator starts it as that user is the Required access row's of that runbook. It runs in
the time namespace of the clock daemon and of the owner's process, since the reader compares the daemon's
monotonic stamps with its own clock. The probe reads the link `ns/time` of its own process, the one that
reads the clocks, once ahead of its first reading, and prints it as the word `time-ns` of its first line: the
link's text in quotes, `time-ns=absent` where its process's `ns` directory holds no entry `time`, or
`time-ns=unreadable` where the link cannot be read for another cause. The operator compares the link the
probe printed, and no link of a shell, with the link `ns/time` that `readlink` gives under the process
directory of the clock daemon, and with the
link `ns/time_for_children` of the process that starts the owner, whose child the owner is, read as RB-activation step 1 reads a starter's link; a link
that cannot be read, the probe's `time-ns=unreadable` among them, reads the run blocked. An absent `ns/time`
entry counts as one time namespace only on evidence: where the `ns` directory of the process lists another
namespace entry and no `time`, which the probe prints for its own process as `time-ns=absent` and the
operator shows for a compared process by that directory's listing. The same evidence reads an absent
`ns/time_for_children` entry of the process that starts the owner: its `ns` directory lists another namespace
entry and neither `time` nor `time_for_children`. An `ns` directory that is missing, that
cannot be listed or that lists no namespace entry reads the run blocked, since a masked or partial `/proc`
gives the same absence, and the probe prints `time-ns=unreadable` for such a directory of its own. A run
whose printed link is not shown equal to theirs reads
each of its three reads blocked and not passed. It prints a
first line with the words it took, its target architecture and the words `time-ns` and `inputs`, which records
the paths, the settings, the run's mode (`wait-ms` with its bound, or the word `no-wait-bound`), the time
namespace of the run and which of the two inputs opened (`inputs=both-opened`, `segment-unopened`,
`marker-unopened` or `both-unopened`, so two inputs that opened and gave nothing are told from two that did
not open), and then `read=1` with `readable` or `unreadable`; `read=2` with `equal`, `mismatch`, `unreadable` for a
device that gives no marker, or `unjudged` for a marker with no snapshot to compare it with; and `read=3` with
the reading's `trust`, its `cause`, its `earliest` and `latest` bounds, its `width` (`inside`, `wider`, or
`unjudged` for an untrusted reading, whose bounds print as 0), the count of its readings and the time it waited;
on an AArch64 host read 3 ends in the member `writer`, the reader's word of the segment's writer (`admitted`,
`no-record`, `record-refused:<cause>`, `unseen`, `unaudited` or `gone`), which
`crates/kestrike/clock-daemon/README.md` lists with what each stands for.
Read 1 passes at `readable`, read 2 at `equal`, and the probe's part of read 3 at `trust=trusted` with
`width=inside` and a waited time no greater than the bound, in a run that was given a bound by `--wait-ms`.
It exits 0 where the three pass. The run for a change that names no bound is given `--no-wait-bound`: the
probe takes one reading and prints reads 1 and 2 as that reading observed them; on a host where the wait
applies, an x86-64 or AArch64 host on which both inputs opened, it prints read 3 as `read=3 blocked` ahead of the
reading's members and exits 1, whatever the reading shows, and the members behind the word `blocked` are
what the one sample showed and pass nothing; with an input that did not open it
prints read 3 as failed with its cause, as a run with a bound does. A wait ends at once, and a run with no bound
prints read 3 as failed with its cause, where no wait changes the reading: on an AArch64 host whose record
names a living process with a digest outside the table of audited executables (`writer=unaudited`), under a
probe build whose table holds no entry, and on either target at a segment of another layout version or with disruption support off. On an x86-64 host whose segment's file stands on another file system than a tmpfs, a wait ends at the first reading whose cause is `UnorderedWriter`, and a run with no bound whose reading has that cause prints read 3 as failed with it. A bound of zero, `--wait-ms 0`, is the
probe's numeric one-shot, one reading that can exit 0 behind a writer's update, and step 12 gives it to no
run. It exits 1 for every other reading, and 2 for a command line it refuses, an input that
opens as a pipe
or a reader that refuses its construction, with no line on standard output, and for a report it cannot write.
A path of the segment or of the marker device that opens as a pipe is refused at once, by the kind of the
opened descriptor and ahead of the first line, with one sentence on standard error that names the input, since
an owner's reader takes no pipe: its open admits a regular file at the segment's path and a regular file or a
character device at the marker's, and leaves the input absent at an entry of another kind: the operator records the read of that input as blocked
with the refusal's line, read 1 for the segment and read 2 for the marker device, and the run's other reads
as blocked with it, since the run reports none.
The text of the module `clock_probe` in `crates/kestrike/src/bin/kestrike-inspect.rs` states these lines and statuses.

### Joining the zone's two volume listings

A step that judges the zone's volumes reads two listings: `describe-volumes` gives each volume's state, and
`describe-volume-status` its status checks. The form below makes both listings under the zone filter, in bash,
and prints one line a volume: the volume's id, its state and its status, with a tab between them, in the byte
order of the ids.

```bash
(
  umask 077; set -C
  unset -n dir rows && unset -v dir rows && dir=$(mktemp -d) && cd "$dir" ||
    { echo 'listing failed'; exit 2; }
  echo "listings: $dir" >&2
  rows='NF != 2 || $1 !~ /^vol-[0-9a-f]+$/ || $2 !~ words || $1 == last {
    print "refused row: " $0 > "/dev/stderr"; bad = 1 } { last = $1 } END { exit bad }'
  AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws ec2 describe-volumes \
      --profile {ec2_read_profile} --region {region} \
      --filters Name=availability-zone,Values={zone_name} \
      --query 'Volumes[].[VolumeId, State]' --output text > volumes &&
    AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws ec2 describe-volume-status \
      --profile {ec2_read_profile} --region {region} \
      --filters Name=availability-zone,Values={zone_name} \
      --query 'VolumeStatuses[].[VolumeId, VolumeStatus.Status]' --output text > statuses &&
    LC_ALL=C sort -u volumes > volumes.sorted && LC_ALL=C sort -u statuses > statuses.sorted &&
    LC_ALL=C awk -F '\t' -v words='^(creating|available|in-use|deleting|deleted|error)$' \
      "$rows" volumes.sorted &&
    LC_ALL=C awk -F '\t' -v words='^(ok|warning|impaired|insufficient-data)$' \
      "$rows" statuses.sorted &&
    LC_ALL=C join -t $'\t' -a 1 -e none -o 0,1.2,2.2 volumes.sorted statuses.sorted > joined ||
    { echo 'listing failed'; exit 2; }
  cat joined || { echo 'listing failed'; exit 2; }
)
```

Enter the form whole and add no option to it: an option that limits a listing leaves the joined lines
incomplete, and the lines do not show it. The form unsets its two names, `dir` and `rows`, as a name
reference and then as a variable ahead of their first use, so no attribute and no reference to another name
that the shell holds under one of them reaches the directory or the row check; a name of the two that the
shell holds read-only ends the form with `listing failed` ahead of both calls. The form works in a new
directory that `mktemp -d` makes and
names it on standard error; with `set -C` each of its files is written new, and the two listings, their
sorted copies and the joined lines stay there for the step's evidence. Both calls ignore the endpoint URLs
that the shell's environment and the profile's configuration set and run the AWS CLI on `PATH`, whatever
alias or function the shell defines under `aws`, as the store read does; that selects the endpoint of
`{region}` and authenticates no account. Each listing is sorted with equal rows read once, and a row passes
only as one volume id with one state (`creating`, `available`, `in-use`, `deleting`, `deleted`, `error`) or
one status (`ok`, `warning`, `impaired`, `insufficient-data`), the words the reconciler's listing takes: a
row of another shape, and an id that stands twice with two words, is printed on standard error as
`refused row:` and fails the form. The check reads the id, the state and the status alone. A
volume that the status listing leaves out prints `none` in the place of its status, and a step reads `none`
as it reads `insufficient-data`: the volume has no health value in every state but `error`. A status row for a volume that the first
listing lacks prints no line. `listing failed`, with exit status 2, means that the unset of the form's names,
the directory, a listing, a
sort, a row's check, the join or the print of the joined lines failed, which the message on standard error
names. A step takes the lines only where the form exits 0. Behind `listing failed` the step holds no joined
listing and no volume's health from it: it takes its own path for a listing that fails, and where it names
none it corrects a fault of the operator's side where standard error names one, lists once more, and behind a
second failure, or a named fault that it cannot correct, stops and escalates to its runbook's escalation owner
with the messages. The two sorts, the two checks and the join run under `LC_ALL=C`, written ahead of each
command, so they agree on one byte order whatever locale the shell holds.

The form ran 5 times against a stand-in endpoint, a local server that answers the two EC2 actions with fixed
replies, under AWS CLI 2.38.0, bash 5.2, GNU Awk 5.1.0 and GNU coreutils 8.32 on an aarch64 host. A stand-in `aws` first on
`PATH` gave the AWS CLI that endpoint on its command line, since the form ignores a configured one. The
replies held four volumes on two pages, in another order than their ids', with a status row for three of
them and a status row for a fifth volume. Each run printed the same four lines in id order, with `none` for
the volume that had no status row, and exited 0. One further run for each listing, answered with an error,
printed `listing failed` and exited 2. A case of the record decoder's command-line tests runs the block as
it stands here against a stand-in `aws` that prints fixed rows: it holds both calls' arguments, the alias,
the function and the endpoint variable the form passes by, equal rows read once, each refused row, a
join that fails, and a case attribute, a name reference and a read-only attribute that the shell holds
under one of the form's two names. Neither is a run against EC2: the form has not run there.

## Parameters

Every name in braces is a parameter, resolved from the operator file outside
this repository: people and roles (`{oncall}`, `{approver}`, a person other than
the requester, `{runbook_owner}`, the `{escalation_*}` contacts), places
(`{reconciler_host}`, `{state_dir}`, `{config}`, `{directory_file}`,
`{region}`, `{zone_name}`, `{store_table}`, `{evidence_store}`,
`{host_change_record}`), access
(`{store_read_role}` and `{ec2_read_role}`, used through the AWS CLI profiles
`{store_read_profile}` and `{ec2_read_profile}`, `{directory_lock}`, a
lock file the operator file names for one zone's directory file, which an
edit takes with `flock --nonblock`, and `{hold_file}`, a file the operator
file names on each reconciler host for the unit `kestrike-reconciler` of
that host, which is the lock and the record of the unit's holds as
[RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore)
states them), tools (`{report_viewer}` and `{aws_cli}`) and
the waits, wave values and controller commands each runbook names, among the
waits `{evidence_store_wait}`, a time the operator file gives, which bounds in
sum the operations in `{evidence_store}` that one step makes under
`{directory_lock}`; the look behind a clear of a zone hold stands outside that sum
and has the same time anew, counted from its own first operation
([RB-zone-hold step 1](RB-zone-hold.md#step-1-set-or-clear-the-flag)).
[RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore)
and
[RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service)
list the processes that have a lock's file open with `lsof`, a program that
no command of this tree installs: the operator brings it to each reconciler
host. A read step
runs under a read-only role. A runbook that needs a value the operator file
does not hold stops at that step. A runbook that asks the operator file to state
a property of `{evidence_store}` says what follows where the file does not state
it. For each role slot of RB-activation's step 13, the operator file that
`bash scripts/tool.sh activation-records check --operator FILE` reads holds a
member under the slot's name: the persons who may sign for the slot, by the
names they sign with. The tool's help (`-h`) states that member's form.

Three rules hold for every runbook:

- `{since}` is the time from which a step reads the unit's journal. The operator sets it at the step, and the
  operator file holds none: a time ahead of the first firing of the entry point that opened the procedure,
  written in UTC in a form that `journalctl --since` takes, as `2026-12-22 14:00:00 UTC`. A step that needs
  an earlier line, as the unit's last `Started` line, reads again from an earlier time.
- A path parameter (`{state_dir}`, `{config}`, `{directory_file}`, `{directory_lock}`, `{directory_edit}`) is
  an absolute path of letters, digits, `/`, `.`, `_` and `-` alone. The operator file holds no other path, so
  each stands in a command as one shell word, inside quotation marks or outside them.
- `{config}` and `{directory_file}` stand outside `/tmp`, `/var/tmp`, `/home`, `/root` and `/run/user`. The
  unit has a temporary directory of its own at the first two and sees the other three empty
  ([the reconciler guide](../../agents/reconciler.md#deployment)), so a path below one of the five names
  another file to the unit than to the operator's shell. The rule holds for the path as it resolves, through
  a link in any component, and the deployed unit adds no mount of its own over either path.
  `run.directory` of `status.json` is text: it names
  to the operator the file that the unit rereads only under this rule.

Three files go by the words operator file. The operator file of this section
is the one the runbooks' names resolve from: `activation-records check` reads
the two role slots' members in it and no other member. The host stop
controller's `--operator` file and the FIS controller's operator contract are
two other files, each written for its tool with keys of its own
([the CI guide](../../agents/ci.md#the-host-stop-controller)); all three tools
take their file under `--operator`. The game-day catalog
`verification/readiness/gamedays.json` uses the words in the prerequisite line
`a staging environment with its accounts, hosts and principals named in the operator file outside the repository`
and names no file further; for GD-2 the host stop controller's file names the
caller and the declared instances.

The table lists every parameter the runbooks name. `Kept` says where a value
comes from. `site`: the site fixes it, and the operator file holds it. `run`:
one page or one planned action gives it, so the operator file holds no value
for it and it resolves from that page or action. `record`: it is a reading the
operator takes and keeps current, on record outside the operator file. A
length of time, a window, an interval and a deadline are written with their
unit; a name that ends in `_us` counts microseconds. In a command, a name in
braces behind `$` or `%` is the shell's or curl's own and no parameter.
`{directory_edit}` stands in this README alone, which states it where
[Editing the directory file](#editing-the-directory-file) uses it. So do
`{soak_receipts}` and `{acceptance_records}`, which
[reading a host you were just given](#reading-a-host-you-were-just-given)
states.

Some `site` values are one zone's or one host's, and the operator file holds a
value for each zone or host. A zone's: `{config}` and the five names of its
fields, `{zone_name}` among them, `{directory_lock}`, `{reconciler_host}` with
its `{reconciler_user}` and its `{hold_file}`, `{stall_window}` and, for a zone's return,
`{instance_control}`, which is one host's for a stop of that host's instance.
A host's: the names of the two rows on a host that binds a volume. The page or
the planned action names the zone or the host, and each of these names
resolves for that one.

A row lifts no block. `{handoff_deadline}`, `{restart_wait}`, `{return_batch}`
and the three controller names read `TBD - BLOCKS EXECUTION` in their runbooks
until the owner sets the deadline, the supervisor's rerun period and the batch
size and fixes the controller's contract: none has a value before that, and a
step that needs one stops.

| Parameter | What it is | Kept |
| --- | --- | --- |
| `{oncall}` | The person on call, who requests and executes. | site |
| `{approver}` | The second person of a two-person step, a person other than the requester. A role slot of RB-activation's step 13: the help of `activation-records check` states its member of the operator file. | site |
| `{runbook_owner}` | The owner of the runbooks, each runbook's row Owner, who executes [RB-activation](RB-activation.md). | site |
| `{escalation_owner}` | The escalation contact for the service. A role slot of RB-activation's step 13 as well, with its member stated by the same help. | site |
| `{escalation_provider}`, `{escalation_store}`, `{escalation_security}`, `{escalation_network}` | The escalation contacts for the provider, the store, security and the network. | site |
| `{key_custodian}` | The custodian of the keys, who supplies a host's report and request keys and confirms a key replaced. | site |
| `{reconciler_host}`, `{reconciler_user}` | The host that runs the zone's reconciler service, and the user that service runs as. | site |
| `{config}` | The reconciler's configuration file ([the reconciler guide](../../agents/reconciler.md#configuration-file)). | site |
| `{state_dir}`, `{directory_file}`, `{region}`, `{zone_name}`, `{store_table}` | The reconciler's state directory, the fleet directory file, the AWS region, the availability zone's name and the name of the store's table: the fields `state`, `directory`, `region`, `name` and `table` of `{config}`. | site |
| `{directory_lock}` | The zone's directory lock: the lock file an edit of `{directory_file}` takes. | site |
| `{hold_file}` | The lock and the record of the holds of the unit `kestrike-reconciler` on `{reconciler_host}`, which the text below the table provisions. | site |
| `{host_change_record}` | The site's record of the changes made on `{reconciler_host}`: each mount and each unmount there, and each first start of the unit `kestrike-reconciler` for a zone, with its time. A step that reads it names a span of time and what that span must not hold. The reading meets the step's condition only where the record covers the whole span and no entry of the span names what the step rules out. A record that does not cover the span, and a site that keeps no such record, leave the condition open, and the step takes its stop. | site |
| `{store_read_role}`, `{ec2_read_role}` | The read-only roles for the store and for EC2. The store's role holds `dynamodb:GetItem` and `dynamodb:DescribeTable` on `{store_table}`: the commands of [reading a store record](#reading-a-store-record) ask for the table's description ahead of each item. A runbook whose step scans the table names that right in its Required access row. | site |
| `{store_read_profile}`, `{ec2_read_profile}` | The AWS CLI profiles that reach those roles, the value of `--profile`. | site |
| `{aws_cli}` | The absolute path of the AWS CLI that the site installed. A step that names it compares it with the file that `PATH` resolves for `aws`. | site |
| `{evidence_store}` | Where evidence is recorded. Step C1 of [RB-route-recovery](RB-route-recovery.md) keeps a record there only where the operator file states the store's search by key, its three writes, its record version and its refusals, as that runbook's row Required access names them. | site |
| `{report_viewer}` | The tool that shows an operator a host report. | site |
| `{instance_control}` | The instance control of a host or of a zone, which a stop of a host's instance, the start of a stopped owner's instance and a zone's return use. | site |
| `{origin_rate_source}` | The reader of the origin's request rate. | site |
| `{deploy_controller}`, `{controller_stop}`, `{controller_abandon}` | The deploy controller, its command that stops a zone's deploy dispatch and its command that abandons an action. | site |
| `{bind_state_dir}`, `{other_state_dir}`, `{client_state_dir}`, `{stray_state_dir}` | On a host that binds a volume: the bind's state directory (`--state-dir`), each other owner's state directory (`--other-state-dir`), where the operator file names one, a client's state directory, and the state directory that the bind of a stray volume was made with, which the evidence of that bind gives as well (step 7 of [RB-retirement](RB-retirement.md)). | site |
| `{wc_manifest}`, `{bind_checkout}`, `{client_unit}`, `{lock_units}`, `{namespace_units}` | On the same host: the write-combining manifest (`--wc-manifest`), the checkout that holds the commit `kestrike-bind` was built from, a client's unit where the operator file names one, the units that start a process that takes the owner lock of `{bind_state_dir}`, and the units that start the owner of that directory, a hosted client or another process that opens the namespace of `{volume_id}`. | site |
| `{no_iommu_allowlist}` | The no-IOMMU allowlist: the hosts that bind with no guest IOMMU, for which the bind takes `--allow-no-iommu`. | site |
| `{bind_host}`, `{volume_id}`, `{since}` | The host and the volume of one bind, and the time a journal read starts from. | run |
| `{disk_name}`, `{disk_serial}`, `{disk_controller}` | For the bind of an instance's NVMe disk: the name that the operator gives the disk (`--volume`), the serial that the disk's controller reports (`--serial`), and the controller's name under `/sys/class/nvme`. | run |
| `{soak_executable}` | The absolute path of the `kestrike-soak` executable of the build whose declared format set step 11 of [RB-activation](RB-activation.md) reads. | run |
| `{bind_wait}`, `{control_plane_wait}`, `{detach_wait}`, `{diagnosis_wait}`, `{recovery_wait}`, `{replacement_wait}`, `{restart_wait}`, `{stale_wait}`, `{store_wait}`, `{warm_up_wait}` | A wait: how long a step that names it waits, and for `{bind_wait}` the bound on each read that RB-bind-volume makes by it as well. A site sets `{bind_wait}` by the rule that the Deviation of [RB-bind-volume](RB-bind-volume.md)'s step 3 states for the largest process table of its hosts. It sets `{restart_wait}` to the time of one batch's starts and reads in [RB-zone-return](RB-zone-return.md), above the 60 s of one restart (`RESTART_GRACE_US`), and `{recovery_wait}` above the reads of its largest owner's start. These two and `{replacement_wait}` also hold [the serving check](#the-serving-check) behind the start, with its two reports and its last read of the shard record, since steps that they bound end on that check. The alarm `recovery-stuck` fires at 900 s. | site |
| `{evidence_store_wait}` | A time the operator file gives, which bounds in sum the operations in `{evidence_store}` that one step makes under `{directory_lock}`; the look behind a clear of a zone hold stands outside that sum and has the same time anew, counted from its own first operation. | site |
| `{answer_wait}` | The bound on one answer in step C1 of [RB-route-recovery](RB-route-recovery.md): how long each read, question, search, write and send waits for its answer, and the interval at which a joining handler reads the record. | site |
| `{completion_wait}` | How long one handler's naming stands in step C1 of RB-route-recovery, and the most a joining handler waits on other handlers' namings. It is set at or above the bound of the host reads and of the read of the deployment's records and five times `{answer_wait}` together. | site |
| `{bypass_review_wait}` | The time within which `{approver}` reviews what `{oncall}` executed in [RB-emergency-stop](RB-emergency-stop.md), whose steps 1 and 2 one person may run under EMERGENCY-BYPASS. | site |
| `{takeover_wait}` | The wait for a standby's takeover: the whole Timeout of steps H1, R1, W1 and Q1 of [RB-blocker](RB-blocker.md), and the time added to `RESTART_GRACE_US` behind a stop in its steps T2 and V2, in step K2 of [RB-attach-slots](RB-attach-slots.md) and in step 5 of [RB-retirement](RB-retirement.md). The site sets it above the sum of the times that [the sizing page](../../sizing.md#when-a-host-or-a-volume-is-lost) names from the detector's span to the successor's start, and of [the serving check](#the-serving-check) behind that start, with its two reports and its last read of the shard record, at its own configuration. The fence alone takes 620 s of it at the default one, and no document bounds the last time. | site |
| `{store_poll}`, `{zone_hold_review}`, `{held_owner_review}` | Three intervals: between the reads of RB-store-degraded's step 2, between the reviews of a zone hold, and between the reads of a shard whose owner holds, in step H1 of [RB-blocker](RB-blocker.md) and in the row `load-refused` of [RB-route-recovery](RB-route-recovery.md). | site |
| `{handoff_deadline}`, `{stall_window}` | The deadline of a handoff request, and the stall row's window for a zone: six times the zone's configured `report_period_us`, and with another span step 5 of [RB-activation](RB-activation.md) keeps the gate closed. | site |
| `{wave_hosts}`, `{wave_handoffs}`, `{wave_window_us}`, `{wave_progress_us}`, `{wave_hold_alarm_us}`, `{wave_retry_us}`, `{wave_spacing_us}`, `{wave_authorization_us}` | The wave values of [RB-wave](RB-wave.md): the two caps, the observation window, the progress bound, the bounds of the hold alarm, the retry and the spacing, and the longest life of an authorization. `rollout::Bounds::new` refuses a zero for each but `{wave_spacing_us}`, a `{wave_progress_us}` at or below `{wave_window_us}` and a `{wave_hold_alarm_us}` below it. `ZoneLoop::open_deploy` refuses an open whose `{wave_authorization_us}` is at most one tick of the loop (`OpenRefusal::Life`). The site sets `{wave_window_us}` above the longest time that an owner of its own is out at a restart ([RB-wave](RB-wave.md#what-the-code-does)). It sets `{wave_retry_us}` so that the retry reaches the owner inside 60 s of the resume (`AGAIN_US`), where a restart sent again takes a checkpoint of the wider reach ([RB-handoff](RB-handoff.md#step-2-request-the-handoff)). A later retry waits four fifths of its deadline for a pass that runs, and the gate halts `resumed-twice` where the pass outlasts that. Such a pass takes up to 2.98 s for each million entries on an EBS volume and a rotating disk, and up to 1.0 s on an NVMe device. | site |
| `{stall_stop_max}`, `{return_batch}` | Counts: the most other shards of a host that a stop of its owner process may list, and the hosts a zone return starts at a time. A host holds at most the directory's `host_roles_max` roles, so a `{stall_stop_max}` at or above that count less one bounds nothing. | site |
| `{origin_load_budget}` | The origin request rate a returning zone may add above `{origin_baseline}`. | site |
| `{security_owner}` | The person who decides that a principal's key is revoked in [RB-client-key](RB-client-key.md), and who holds the principal's new key. | site |
| `{owner_inventory}`, `{owner_config}` | The operator file's list of the owner configurations, each with its host, its path, its shard and the principals it names, and the path of one of them on its host. | site |
| `{client_host}`, `{client_state}` | The host of a principal's service, and the state directory of its `kestrike-client` there (`--state`). `{client_unit}` of RB-client-key is the unit on that host. | site |
| `{standby_wait}`, `{owner_wait}` | Two waits of RB-client-key: for a restarted standby to wait again, and for the shard of a restarted owner to serve again. | site |
| `{limit_ms}` | The deadline of a `kestrike-client` request word's request, in milliseconds (`--limit-ms`). The word itself waits up to one minute longer. | site |
| `{principal}`, `{seed}` | The number of the principal whose key is revoked, and the number that gives a `kestrike-client` request word its keys (`--seed`). | run |
| `{origin_baseline}`, `{zone_baseline}` | Two readings from before an outage: the zone's origin request rate with its window, its coverage, its resolved selector and its scope, and the zone's shard records, with the instance id and the launch time of the owner's host for each record of `Instance` reach and the time of the provider listing that gave them. | record |

`{hold_file}` stands on a local file system that survives a boot, outside
every directory that a cleaner empties, in a directory that root alone can
write, and root alone writes the file. The operator provisions it once on
each reconciler host, as root, ahead of the unit's first start on that host,
and on a host that takes a zone over ahead of the takeover's first act on
the former host:
`( set -o noclobber && printf '%s\n' 'holds kestrike-reconciler v1' > {hold_file}.new ) && sync {hold_file}.new && ln -T -- {hold_file}.new {hold_file} && sync "$(dirname {hold_file})" && rm -- {hold_file}.new`.
It writes the lines to a new name beside the file and syncs them there,
since the shell writes each line by a call of its own, and only then
links that name to `{hold_file}`: a try that is cut ahead of the link
leaves `{hold_file}` absent, which stands as a hold, and never a file
that holds its first lines alone. The `ln -T` fails over a `{hold_file}`
that exists and leaves it as it stands, and the `noclobber` option makes
the write fail over a new name that an earlier try left. Behind either,
remove the new name (`rm -- {hold_file}.new`), which no reader reads, and
make the command again only where `{hold_file}` is absent. Where
`{hold_file}` stands behind a cut try, write its entry out,
`sync {hold_file} && sync "$(dirname {hold_file})"`, whose exit 0 stands
in the command's place. The
two `sync` commands write out the lines and the directory entry, which holds
across a power cut on a file system that honors them. A new unit starts
behind that command's exit 0. On a host whose unit ran before the file
existed, the provisioning carries each hold, of step R1 and of a takeover,
that the evidence of earlier runs shows standing: the one `printf` of the provisioning command
takes, behind the first line, one `hold` line for each as a further
argument, the first with the unit's recorded state ahead of the holds and a
takeover's under a `<run>` word that opens with `to:<host>:` and names the
host the zone went to, so
that the file never stands with its first line alone on such a host.
Where that evidence does not show which holds stand, and where a provisioned
file is lost, the file stays absent, which stands as a hold, and the
escalation contact of the runbook that reads it decides the lines of a new
file and records them. No runbook step writes the first line.

## Evidence

Evidence goes to `{evidence_store}`. Record versions, digests, times and the
names of the persons who acted. Whoever records that a run that set or relied on a zone's hold worked on behind
its recorded end sets that hold at once by [RB-zone-hold step 1](RB-zone-hold.md#step-1-set-or-clear-the-flag),
as the last rule of its Action states. Beside the time of an act, which the next
paragraph rules, three kinds of time stay apart. Beside each time, record the
event it dates and the clock that wrote it. A client window is the span of
client requests a criterion is judged on, on the client's clock, recorded with
its two edges. A receipt is the time a collector or a relay took a record in,
on that writer's clock. A notice is the time a named person read a result, on
the operator's wall clock, with what was known then. The client window that
first meets the criterion dates a recovery; a receipt and a notice date when
the evidence arrived and when it was read. Where no record holds a notice, the
record says that the notice is unknown. Times of two clocks are compared only
with the bound on their difference stated beside the result. Never copy key
material: for a key in the directory file, record its host and the SHA-256 of
the key's 32 bytes, the value that `check` prints for it.

Open an acting step's entry ahead of its act, with the object, its ids and the time,
and write what followed behind it: each wait that a step counts from its act counts
from that time. A person who takes a step over reads the last entry first. Where no
entry stands, the state reads show the act neither made nor open, and nobody can say
which it is, he treats the act as made and counts from his own first read, a time that
is never too early. A step with a rule of its own for a missing time, as
[step 2 of RB-handoff](RB-handoff.md#step-2-request-the-handoff) and
[step F2 of RB-retirement](RB-retirement.md#step-f2-force-the-detach-of-a-fenced-instance), goes by that rule.

A step that takes a
proof of [editing the directory file](#editing-the-directory-file) records
its readings as read: each reply of the unit, for each document its `tick`, its `run` and `directory_read`
members and its whole seconds with their time in UTC, which of them was a baseline, and the count of seconds that
part 5 prints with its time in UTC
([the recipe](#reading-the-reconciler-status)).

## Editing the directory file

Several procedures change the fleet directory file `{directory_file}` (a host's `state`, `zone_hold`, a key). Tell
two cases apart ahead of part 1:

- **An edit under a running unit** goes by the six parts below, one proof ahead of the change and one end behind it.
- **The zone's first file** goes by [its own rule](#the-zones-first-file), and only where both of its conditions are
  shown: the unit has never started on this host for this zone, by a `{host_change_record}` that covers the host's
  whole time since its provisioning and names no start of the unit, and `{state_dir}` holds no `status.json`. A
  record that is missing or covers less leaves the first condition open: change nothing and escalate. A file that is missing under a running unit reads `unread` with `kind` `NotFound` and is never a
  first file: change nothing and escalate.

A unit that stopped on exit 2 over this file takes neither: [its repair](#a-unit-stopped-over-this-file) changes the
parts. Run the parts in this order on `{reconciler_host}`, in one bash shell that keeps descriptor 9 open until its
last line. Run each part by itself, go on only as its comment says, and write each path parameter as one
shell-quoted word:

```sh
# 1. The names and the lock. Go on only where this prints "reset" and then "locked".
unset -n kept new && unset -v kept new && [ -z "${kept+set}${new+set}" ] && echo reset
exec 9>>{directory_lock} && flock --nonblock 9 && echo locked
# 2. The file's zone and version, then the reading: the reply, the match on a status line, the document, the reply. Go on only where the target proof holds.
{
sudo -u {reconciler_user} jq '(.zone, .version) | if type == "number" and . < 9007199254740992 then . else "no number this edit takes" end' -- {directory_file}
systemctl show -p ActiveState -p InvocationID kestrike-reconciler &&
  journalctl -o cat _SYSTEMD_INVOCATION_ID="$(systemctl show -p InvocationID --value kestrike-reconciler)" | grep -m 1 '^tick=[0-9][0-9]* zone=' &&
  sudo -u {reconciler_user} /usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none | jq -r '.format, .zone, .tick, (.run | tojson), .directory_version, (.directory_read | tojson), .holds.operator, (.observed_at_us / 1000000 | floor, todate)' &&
  systemctl show -p ActiveState -p InvocationID kestrike-reconciler
} 9>&-
# 3. The executable's usage, then the candidate, a new name of mode 0600. Go on only where this prints 1 and then "prepared".
{
/usr/local/bin/kestrike-reconciler --help | grep -c '^ *kestrike-reconciler install ' &&
  new=$(sudo -u {reconciler_user} mktemp -- {directory_file}.new.XXXXXXXX) &&
  sudo -u {reconciler_user} sh -c 'jq -f "$2" -- "$1" > "$3" 2> /dev/null' sh {directory_file} {directory_edit} "$new" &&
  echo "prepared $new"
} 9>&-
# 4. The check. Go on only behind exit 0 and a first line that opens with this step's zone, names {directory_file} as the file last admitted and holds this step's edit alone.
{
refusal=$(mktemp) &&
  checked=$(sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler check --config {config} --candidate "$new" 2> "$refusal")
echo "exit $? candidate lines $(grep -c '^kestrike-reconciler: candidate ' -- "$refusal")"
echo "unknown command lines $(grep -c '^kestrike-reconciler: unknown command ' -- "$refusal") expected lines $(grep -c '^kestrike-reconciler: expected ' -- "$refusal")"
printf '%s\n' "$checked"
} 9>&-
# 5. The install, the clock and the reading. Behind the "installed" line and exit 0, take the reading again until the edit ends.
refusal=$(mktemp 9>&-) &&
  sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler install --config {config} --candidate "$new" --sha256 "${checked##* }" --lock {directory_lock} --directory {directory_file} <&9 9>&- 2> "$refusal"
{
echo "exit $? candidate lines $(grep -c '^kestrike-reconciler: candidate ' -- "$refusal")"
echo "unknown command lines $(grep -c '^kestrike-reconciler: unknown command ' -- "$refusal") expected lines $(grep -c '^kestrike-reconciler: expected ' -- "$refusal")"
date -u +%s
systemctl show -p ActiveState -p InvocationID kestrike-reconciler &&
  journalctl -o cat _SYSTEMD_INVOCATION_ID="$(systemctl show -p InvocationID --value kestrike-reconciler)" | grep -m 1 '^tick=[0-9][0-9]* zone=' &&
  sudo -u {reconciler_user} /usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none | jq -r '.format, .zone, .tick, (.run | tojson), .directory_version, (.directory_read | tojson), .holds.operator, (.observed_at_us / 1000000 | floor, todate)' &&
  systemctl show -p ActiveState -p InvocationID kestrike-reconciler
} 9>&-
# 6. The release, behind the edit's end or a stop.
exec 9>&-
```

`{directory_edit}` is a file, private to `{reconciler_user}`, that holds the jq program of the step's one edit with
`.version += 1`, as `.version += 1 | .zone_hold = true`. Where the edit writes a key, that file is the one place the
key stands beside the directory file: no argument carries it, and the step removes the file behind the rename.

To **escalate**, here, is to change nothing more, release the lock by part 6 and go to the contact that the runbook's
Escalation row names, with every reading taken. To **stop** ahead of the rename is to remove the name that part 3 of
this edit made, no other file, and release the lock, unless the calling procedure still needs it.

### The lock and the names

Hold the zone's directory lock `{directory_lock}` for the whole edit, so two operators never edit one zone's file at
once. It excludes only while its name leads to one regular file that nobody removes or replaces. So it stands ahead
of the edit in a directory in which only root and the operators can make or replace an entry, and which the path of
`{config}` does not pass. `flock --nonblock` prints nothing and exits 1 while another holds the lock: stop.

`reset` shows that `kept` and `new` name no file of an earlier edit in this shell, whose repair can have kept its
`$kept`. Without it, as over a read-only `kept`, remove no file, release the lock where it was taken, and stop. A
caller that already holds the lock on descriptor 9 of this shell runs the reset line alone and goes on at part 2.
Parts 2 to 5 close descriptor 9 for each command that they start (`9>&-`), and `install` holds the lock as its standard
input alone: a process that such a command leaves running would otherwise keep the lock past part 6. The shell itself
keeps the lock through those braces. A command of the operator's own between two parts takes `9>&-` as well.
Part 5 hands descriptor 9 to `install`, which takes the lock through it: exit 6 says that another holds the lock, or
that a `sudo` policy put a pipe of its own in the place of standard input. Stop there, and release no lock to let a
second run pass: the stop's own release ends this edit, and a new one begins at part 1 once the other holder is gone or
the policy hands descriptor 9 through.

### The reading, its baseline and its deadline

The last command of parts 2 and 5 is one reading: the unit's reply, the match on the invocation's status line, the
document and the reply again. The match is the one that
[reading the reconciler status](#reading-the-reconciler-status) gives. It lets `dd` read the document only behind the
proof that the invocation of the reply has published: where it prints no line, the command ends ahead of `dd`. Take
every value from one reading, since a second can meet a later tick's document. Behind `run` it prints
`directory_version`, the version that the loop works by, or `null` where it holds none, then `directory_read`, and then
`holds.operator`, the `zone_hold` of that version, so a restore of the hold is counted by the first and the last. A
document **counts** where its `format` reads 8 or above, both replies read `ActiveState=active` and print one
`InvocationID`, its `run.invocation` equals that ID ([RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service)), and its
`run.directory` reads `{directory_file}`, character for character. Each tick rereads the path that
`run.directory` prints
([Parameters](#parameters) states where the file stands so that the unit sees it). Where the running unit's own
document prints another path or `null` there, escalate at once: the unit rereads another file.

The **baseline** is the first document read under the lock, and in part 5 behind the rename, whose `run.invocation`
equals the `InvocationID` of the `active` reply. An earlier run's document is none, and neither is one below format 8,
which an upgrade leaves until the new run's first publish. Where the match prints no line or the document is none,
try again, for at most three tick periods, and then escalate. A unit whose build writes a format below 8 gives no
baseline, so no edit has a proof under it: escalate for the upgrade.

The **deadline** is three tick periods of elapsed time behind the read of the baseline. No later document, reply or
restart starts it again, and it holds in the place of the calling step's timeout. In a zone whose ticks run over, count
each of these three periods, and those of the baseline, as the `<d>` of the last line
`tick <n> took <d> us, longer than tick_us (<t> us)` in the journal behind the unit's last `Started` line, since the
next tick starts at once behind such a tick; read that line with the baseline and record it. A document's `tick` is the loop's
count of its ticks in one run, so it orders two documents of one run on no clock. The tick one above the baseline can
have read the file ahead of the lock or of the rename; a tick two or more above it, in the same run, read the file as
it stands. Record the count that `date` prints in part 5 and each document's whole seconds with their time in UTC, as
evidence: they are readings of a wall clock that can step, and they order nothing.

### The target proof

Go on from part 2 only behind a document that counts, two or more ticks above the baseline and under its
`InvocationID`, whose `directory_read` reads `admitted` with the `version` that part 2 printed from the file, and whose
`zone` equals the file's. Take the reading again for it until the deadline. At the deadline, and where a reply fails or
names another state or another ID, the proof is unmet: escalate. The proof covers no writer that ignores
`{directory_lock}`, no process of `{reconciler_user}` outside the unit that writes `{state_dir}`, and not the first
directory that a restarted run admits.

The file's `zone`, the first number that part 2 prints, is `{zone_name}`'s number, the zone
that the step is for, and so is the number behind `zone` that opens the first line of part 4 and of part 5: the
reconciler host of another zone holds a configuration, a directory file, a lock and a state directory at the same
paths, and there each part of an edit meant for this zone ends as it does here. On another number stop, at any part,
and escalate with the line.

Part 2 prints the file's `zone` and `version` only as numbers up to 2^53 - 1, up to which `jq` keeps every whole
number, and `"no number this edit takes"` in the place of any other value: the file holds every host's keys, and a
value in the wrong place can be one. Behind those words, or an error of `jq`, escalate ahead of part 3.

### The candidate, the check and the install

Part 3 makes the candidate only behind a usage that names `install`. Behind a count of 0 the executable holds no such
command: escalate. `mktemp` makes the name new and at mode 0600 before a byte is written, and `jq`'s own messages,
which can quote a key, go nowhere. The `sh -c` takes `{directory_file}` as `"$1"`, `{directory_edit}` as `"$2"` and
`$new` as `"$3"`. Where the part prints no `prepared`, the name that this edit made is the one that `echo "$new"`
prints: stop.

An edit of `disks` keeps two rules that no check of the file holds. A disk's `units`, of 4,096 bytes each, come to no
less than the `volume_bytes` that the owner of a shard on it is configured with. Each volume of reach `instance` or
`attached` in the zone, in service or free, stays in the list until its volume record reads `Retired`, since a disk
that a create left for a shard is found among the listed disks alone. Step 3 of RB-control-plane still takes entries
out to repair a refused file, and a later edit lists them again.

Go on from part 4 only behind exit 0 and a first line that holds all three of these:

- It opens, behind `candidate <path>: `, with `zone <number>; ` for `{zone_name}`'s number, as
  [the target proof](#the-target-proof) asks. `check` and `install` print there the zone of the candidate, which they
  hold to the zone of `{config}` and of the file they compare with.
- It names `{directory_file}` as the file last admitted, behind the words `a loop that last admitted directory file`.
  `check` takes that path from `{config}` as it stands at the read, and the lock covers no change of `{config}`.
  Phrases over another file say nothing of the one that `install` replaces, and a line that reads, behind
  `candidate <path>: ` and the zone, `no directory file stands at` is no line of this case: stop, and escalate. `--prior` is a word
  of the repair alone.
- Its phrases are the `version` raised by one and this step's edit alone, ahead of the count of listed hosts. Hold each
  value to the approved one: a layout by its values, and a key by the SHA-256 of its 32 bytes, which the holder of the
  approved key reads with `xxd -r -p -- <a private file of its 64 digits> | sha256sum` and hands over alone, so the
  key stands in no command. The exit status does not show this, since the loop admits more than the rule allows, as a
  removed shard or a host set from `draining` back to `active`.

Part 4 prints its two lines, and between them one line more for each host that the edit adds or sets `active` with
another `zone` than the file's, as `host 13 is added with zone 2, another zone than the directory file's zone 1`. The
exit status does not show it: `check` admits such an edit, since a file may list hosts of other zones. Behind that line
stop, unless the step is to list a host of another zone.

The count, as `131 of at most 4096 hosts listed`, takes in retired hosts and hosts of other zones. A step that retires
a host gives parts 4 and 5 `--retire <host>`. Both parts admit that word alone for a host that `{directory_file}` lists
`draining`, and refuse the retirement of every other host by name, as
``it sets host 12 to `retired`, which the compared directory does not list `draining`, and no `--lost 12` names that host``:
a host that serves, whose number stands in the edit and behind `--retire` in the place of the drained host's, reads
`active` there. Behind that refusal stop, and read the host's number again from the step's Target proof. `--lost <host>`
beside `--retire <host>` is the word of a step that retires a host lost with no drain, and of no other step: the step
asks for it behind the read that the host's instance is terminated, and the first line then reads
``host <host> is retired with no drain under `--lost <host>`, the word for a host whose instance <instance> reads terminated``.
Hold that instance to the one the step read as terminated, and stop where it is another. Both parts refuse a `--lost`
for a host that the file lists `draining`. A start applies one check more than a tick or `check`: with no
`population_cap` in `{config}` it refuses a file that lists no shard.

An edit that adds a shard raises no census cap. Under a `{config}` with no `population_cap` the running unit keeps
as its cap the shard count of the directory that it loaded at its start. From the tick that admits the edit,
`cap_below` reads that cap and the higher shard count and `census-cap-below-shards` fires once, with
`census-near-cap` where the census holds nine tenths of that cap. Neither `check` nor `install` names the cap. The
run names it behind its `admitted` line, as
``tick 8: the directory lists 5 shards and the census cap stays 4, the shard count of the directory this run loaded at its start: the configuration holds no `population_cap`, and the next start takes the directory's count``.
The unit's next start takes the directory's count ([RB-census step 3](RB-census.md#step-3-raise-the-cap)). Under a
`{config}` that holds `population_cap` the cap is that value at each start, and the line reads
``the directory lists 5 shards, above the configuration's `population_cap` of 4: the census adds no shard once it lists 4``.

`install` of part 5 keeps a copy of the former file, puts the judged bytes in place by a rename and syncs both. Its
`installed` line names the copy with its SHA-256: record that path as `$kept`, and the digest. Exit 2, 6, 7 or 9 of
part 4 or 5 is a stop: `{directory_file}` holds what it held, and the copy that the line of an exit 9 names goes with
`$new`. Behind exit 10 the new file stands and its rename is not shown durable: record as `$kept` the copy that its
line names, with the digest, take the edit to its end, keep both files, and escalate the open durability. Where part 5
ends with no line, as behind a lost session, or with exit 1, take the lock again where it was lost and hold
`sha256sum` of `{directory_file}`, read as `{reconciler_user}`, against the digest of part 4, recorded outside the
shell, ahead of any removal or second run. An exit 1 of part 5 can stand behind an install that was done, as
[the lines of a refusal](#the-lines-of-a-refusal) state.

### The end of an edit

Behind the `installed` line and exit 0, or behind exit 10, take the reading of part 5 again, on each next tick's
document, until one of four ends:

1. **Admitted.** A document that counts reads `admitted` with the `version` that this edit wrote. One is enough, at any
   `tick` and under a new `InvocationID` as well, since that version stands in the new file alone. Then `sha256sum` of
   `{directory_file}`, read as `{reconciler_user}`, prints the digest of part 4: where it prints another, keep `$kept`
   and escalate. Remove `$kept` and `$new`, and run part 6.
2. **Refused.** A document that counts, under the baseline's `InvocationID` and two or more ticks above the baseline,
   reads `refused` and holds one of `check`, the check that this file failed, and `succession`, the rule that refused
   it. Record it and make [the repair](#the-repair-of-a-refused-edit).
3. **Unread.** Such a document reads `unread`: the loop read no content of the file, whatever its `kind`, `NotFound`
   among them. Keep the file and `$kept` as they are, and escalate.
4. **The deadline** passes: keep `$kept`, and escalate.

Every other document decides nothing, one that prints `null` for `directory_read` among them. Where a reply names
another state than `active`,
[RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service) classifies the unit ahead
of any repair.

The journal is evidence of the cause and decides nothing. A line on a file that is refused or not read stands in
`journalctl _SYSTEMD_INVOCATION_ID=<the recorded ID>` as `tick <n>: directory file <path>: ...`, with the document's
`tick` for `<n>`. Make that read under `timeout 10` and give it up where the bound ends it, at status 124: the end of
the edit stands on the documents alone.
The `admitted` line holds no number and stands behind its tick's status line. In the run that held
the former file, on the build that part 4 ran, it holds part 4's phrases, and for a change of the version alone the
version and the count alone; a run's first admission names the version alone.

### The repair of a refused edit

Leave the unit running: a restart stops on a file that fails a check, and compares a repair with no earlier directory.
The repair restores the previous content at a higher version, under the same lock. Take one more reply first, and go
on only where it reads `active` under the baseline's `InvocationID`. Under another value the loop has started again,
and `$kept` is a content that it states only where its document reads `refused` with a `succession` for the bytes at
`{directory_file}`: such a run refuses what the run before it refused, and the repair goes on under the new
`InvocationID`. Else make no repair by this rule. A run that admitted the file on disk gives the edit
its first end, and a unit that stopped on the file goes by exit 2 of
[RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service). With no kept copy, or with a refused
version that cannot be read, escalate.

Run parts 3 to 5 again with two changes. `jq` of part 3 takes `$kept` in the place of `{directory_file}`, with a
`{directory_edit}` that sets `.version` above both the admitted version and the refused version. Parts 4 and 5 take
`--prior "$kept" --prior-sha256 <the digest recorded with it>`, since without them each compares with the refused
file. Go on from part 4 only behind exit 0 and a first line that names the path of `$kept` as the file last admitted,
and whose phrases are the version from the kept one to the new one, as `version 4 -> 6`, and what the calling step's
restore names. Then take the repair to its own end, by the baseline of its own part 5.

Parts 4 and 5 hold `$kept` to the running loop. Each reads `{state_dir}/status.json` once and takes `$kept` only where
that document is of format 14, was written at most three tick periods before the part's read, reads `refused`
for the very bytes that stand at `{directory_file}`, and states as `directory_held` the SHA-256 of `$kept`. Each also
refuses a `.version` at or below the refused file's. Every other state ends the part at exit 2 with a `candidate` count
of 1, and the line in `$refusal` says which, behind
``refused: `--prior` takes the copy of the directory that the running loop holds while it refuses its directory file, and``:

- ``reads `refused` and its loop holds version <n>, SHA-256 <digest>; the bytes of <path> have SHA-256 <digest>``: `$kept`
  is another content than the loop holds, as an older kept copy and the copy of a refused file are. The copy to name is
  the kept copy whose recorded digest is the first of the two, at the version that the line names. With no such copy,
  escalate, and name no other.
- ``reads `admitted` and its loop holds ...``: the loop admits the file on disk, and no repair by this rule is due. Take
  the reading again: a document that counts and reads `admitted` with the version on disk is the edit's first end.
- `is absent`, or `is late` with both times: no run published there inside three tick periods. Take the reply again,
  as at the head of this section, and run the part once more only behind `active` under the baseline's `InvocationID`.
- `refused bytes of SHA-256 <digest>, and {directory_file} holds bytes of SHA-256 <digest>`: the document's tick read an
  earlier file than the one that stands. Run the part once more behind the next tick's document.
- `is of format <n>, and this build reads format 14 to 14`: the unit's build writes another format than the installed
  executable reads, as between an upgrade and the unit's next start. No repair has a base under it: escalate.

The parts read no unit: the reply under the baseline's `InvocationID` stays the operator's own reading.

While the refused file stands at `{directory_file}`, `$kept` is the only file that holds the content the loop last
admitted. So a stop of a repair, whatever rule calls for it, removes the candidate of the repair's own part 3 alone,
and `$kept` goes only behind an admission of the repaired version. The repair's `installed` line names a copy of the
refused file, and so does its line of an exit 10: record that copy apart, and leave `$kept` and its digest as they are.
Behind exit 10 no stop and no end of the repair removes `$new` or `$kept`: a crash can still leave the refused file at
the name, and `$new` holds the approved restore.

### The lines of a refusal

Parts 4 and 5 send standard error to `$refusal`, a new file of the operator's own, and print the exit status and three
counts, each of the lines with one fixed opening. Where `mktemp` gives no such file, leave the part out and stop.

- `candidate` 1: the line names the failed check or the refusal, with a line and a column, a field's name or a number
  of the file, and copies no text of a key. Read `$refusal`, record the line and remove the file.
- `unknown command` 1: the executable holds no command of that name, so it read no file and put nothing in place.
  Record the exit status and the counts, remove `$refusal` unread, and escalate.
- `expected` 1: the executable refused the words of the command line ahead of every read, for a word that is missing,
  misspelled or out of its order, or a digest that is not 64 lowercase hexadecimal digits. Record and remove as above.
  Correct a slip in a new run of the parts. A word that the usage of `--help` does not name is one that this build
  does not take: escalate.
- `standard output` 1, by a fourth count that an exit 1 of part 5 asks for,
  `grep -c '^kestrike-reconciler: standard output: ' -- "$refusal"`: `install` put the file in place, and standard
  output refused its report. The line copies no text of a key: read it. It names the installed file, the kept copy
  and both digests, and stands for the `installed` line and exit 0. Record that copy as `$kept` with its digest,
  remove `$refusal` and take the edit to its end. In a repair, record it apart and leave `$kept`, as behind the
  `installed` line.
- All three 0 behind another exit than 0, apart from an exit 1 of part 5 whose fourth count reads 1: leave
  `$refusal` unread and stop. The line can carry the loader's reading of the file that `{config}`
  names, and a line of an earlier build quotes a value of it, behind `invalid type`, `invalid value` or
  `unknown variant`. Where the word written for `{config}` names another file, that text can be key material. Record
  the exit status and the fixed label `diagnostic withheld`, and send the file whole to `{escalation_security}` alone,
  by a protected channel, or withhold it where none is at hand, as
  [RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage) rules
  for a run of `verdict`.

The journal prints a line of the first kind behind `directory file`, for a tick and for a start alike. These rules
read no journal line that names `configuration file:`, and a record of an edit copies no word of one.

### A unit stopped over this file

For a unit that stopped on exit 2 over a directory file that fails a check,
[RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) approves one repair. Behind that exit
no tick gives a proof and no name of `{state_dir}` is read
([reading the reconciler status](#reading-the-reconciler-status)), so the approver's check of the change against the
journal's error and the file as found stands in the place of the target proof, for this repair and for no other edit.
The parts change so:

- Parts 2 and 5 leave the reading out.
- Part 4 first ends at exit 2 with a `candidate` count of 1 and a line that reads, behind `candidate <path>: `,
  `uncompared: it passes the directory file's checks, and directory file ... fails one: ...`. Only where that line
  names `{directory_file}` and the error that the journal names, run part 4 again and then part 5, each with
  `--uncompared` and with `--retire <host>` for each host that the candidate lists `retired`, and with no `--lost`:
  the candidate is compared with no earlier directory, so the retirement rule reads no host's earlier state. Go on from part 4 behind
  exit 0, a first line that opens with `zone <number>; ` for `{zone_name}`'s number, and a listing that is the
  approved file's, value by value.
- Where the failing file's values read, as under an error that opens `refused: ` and names a host or a shard, both
  parts hold the candidate to that file's hosts and shards. Every host and every shard that it lists stays listed, one
  that it lists twice once. Every host but the one that the error names keeps its row and both its keys, every shard
  but the one that the error names keeps its layout, and the candidate lists no further host or shard. `zone_hold` and
  `host_roles_max` stay, but for a `host_roles_max` that the error names. Its `version` lies above the failing file's.
  A candidate that differs ends at exit 2 with a `candidate` count of 1 and a line that names what differs, as
  `it changes the instance of host 11` or `it leaves out shard 2`, and one whose version is not above reads
  `a repair takes a version above <n>`. Behind either stop, and make the candidate again from the file as found, with the one
  change that the error names. Where that change belongs to another host than the error names, as where the
  lower-numbered host of two that share an instance holds the wrong one, this rule gives no repair: keep the unit
  stopped and escalate.
- The repair ends at the `installed` line, exit 0 and the digest on disk, as a first file does.

### The zone's first file

Take this rule only where both of its conditions are shown: `{host_change_record}` covers the host's whole time since
its provisioning and names no start of the unit for this zone, and `{state_dir}` holds no `status.json`. Where the
record is missing or covers less, or a `status.json` stands, change nothing and escalate.

Run part 1, and leave out part 2 and the reading of part 5. Part 3 writes the approved file whole into `$new`, in the
place of what `jq` prints. Go on from part 4 only where its first line reads, behind `candidate <path>: ` and
`zone <number>; ` for `{zone_name}`'s number,
`no directory file stands at`, names `{directory_file}` and lists the candidate whole. Hold every value to the approved
file, since no later version sets right a host's instance or a host listed `retired`. Hold the SHA-256 of the second
line to the one that `sha256sum` prints for the file that `{approver}` approved: the two are the same bytes, so a row
lost on the way, a shard's among them, shows there, where the first line lacks its phrase and says nothing. A shard
that no row lists gets no standby, no takeover, no status row and no alarm. Parts 4 and 5 take `--retire <host>` for
each host that the file lists `retired`, and no `--lost`.

A first file is compared with nothing, so a host's row with a wrong instance goes in at exit 0. The loop binds and
attaches nothing for that row, and each shard that the host owns stays without a standby. So read the instances at
the provider ahead of part 4:
`aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name} --query "Reservations[].Instances[].[InstanceId,Tags[?Key=='Name']|[0].Value,Placement.PartitionNumber,State.Name]" --output text`
prints one line for each instance of the zone. Hold each host that the candidate lists in another state than `retired`
to its line: the line of its `instance` reads `running`, carries the name of that host's machine, and shows one
partition for all hosts that share a `partition` and another for every other. On a read that fails, on an `instance`
with no line and on a value that differs, put no file in place and return the approved file to `{approver}`.
A wrong value found behind the unit's start has
[a road of its own](#a-first-file-with-a-wrong-value-that-no-edit-changes).

The edit ends at the `installed` line, exit 0, and a `sha256sum` of `{directory_file}`, read as `{reconciler_user}`,
that prints the digest of that line. Then remove `$new` and run part 6. The first admission is a reading of its own,
behind the unit's start, by the step that starts the unit.

### A first file with a wrong value that no edit changes

A running loop refuses an edit that changes a listed host's `instance` or `zone`, that takes a listed host out, or that
sets a `retired` host to another state: part 4 ends at exit 2 with a line that holds `refused by succession`. Where the
wrong value went in with the zone's first file, the right file goes in as a first file again, behind a stop of the
unit. `{oncall}` runs this and `{approver}` approves it. Take it only where `{host_change_record}` names one install
for this zone, the first file's, and `directory_held` of the unit's own document reads the version and the SHA-256 of
that install. In every other case escalate.

1. Stop the unit (`sudo systemctl stop kestrike-reconciler`) and read `ActiveState=inactive`. The zone has no loop until
   step 4, so a shard whose owner fails meanwhile waits for it.
2. Run part 1. Then put the wrong file aside, under a name that is free:
   `sudo -u {reconciler_user} mv -n -T -- {directory_file} {directory_file}.first`. Go on only where `{directory_file}`
   is gone, and write the new name and its SHA-256 into `{host_change_record}`.
3. Go by [the first file's rule](#the-zones-first-file) with the right file, whose `version` is one above the wrong
   file's. Its condition on `status.json` is unmet here, since the first run wrote one, and this section stands in its
   place. Run no `init`: the state directory keeps its watermark.
4. Start the unit (`sudo systemctl start kestrike-reconciler`). The road ends at the journal's line
   ``directory file <path>: admitted version <n> as this run's first directory`` under the start's `InvocationID` and
   at a document whose `run.invocation` is that ID. Until the new run publishes, `status.json` is the first run's.

A loop that acts on its plan can have attached a volume to the machine that the wrong row named, where that host's
reports state no instance. The new run detaches it and ends its attach entry: in simulated zones inside 320 and 910
seconds. Where such an attachment or a live entry stands half an hour behind the start, escalate.

### Where the file stands

An edit makes and removes names in the directory of `{directory_file}`.
[RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage) and
[RB-census step 3](RB-census.md#step-3-raise-the-cap) compare the change of each directory above the one that holds
`{config}` with the unit's start, and on a file system other than xfs and ext4 the change of that directory as well. So
`{directory_file}` stands in a directory of its own, which is no parent directory of `{config}`
([the reconciler guide](../../agents/reconciler.md#directory-file) gives the layout), and `{directory_edit}` and the
`TMPDIR` of the operator's shell stand in no parent directory of it either. Where the file stands in a directory that
the comparison reads, an edit leaves the comparison unmet until the unit starts again, and each step that takes it
stops there. Where it stands beside `{config}` on xfs or ext4, an edit leaves the comparison as it was. The move of the
file is a change of the deployment and no part of an edit.

## Production reach on this tree

The zone reconciler service (`crates/kestrike-reconciler`) observes and
plans. It writes no store record and makes no mutating provider call, as
[the reconciler guide](../../agents/reconciler.md) states. The reconciler's
gated steps take a gate (`StandbyGate`, `OperatorRelease`) that test builds
construct; a lab build under the lab cfg `kestrike_lab`, which no shipped
binary is, constructs a `StandbyGate` as well. Nine of its write steps take no
gate (`Reconciler::create_first`, `provision_first`, `create_shard`,
`provision`, `record_attach`, `record_attach_bound`, `add_spare`, `retire`
and `retire_spare`), and the service calls none of them. So every step here that drives a reconciler
write reads `TBD - BLOCKS EXECUTION` until a change adds its command. For a
gated step that is the change that opens the production gate. A lab build of
the owner's program has a word for two of these writes, runs only on the lab
host that built it ([RB-activation](RB-activation.md)), and a default build
refuses both words with status 2:
`kestrike-owner retire --config FILE --shard ID --volume ID` runs
`Reconciler::retire`, and
`kestrike-owner abandon --config FILE --shard ID --volume ID --others N` runs
that retirement for the volume the shard's receipt records, where ID names
it, and then `Reconciler::abandon`. Each works on the file store of the state
directory that FILE names, as the user that owns the directory, and opens no
store table. Neither is a production command, so the marks stand. Seven of the nine
writes that take no gate take a volume and a shard from their caller as
separate inputs. `create_first`, the act that creates a shard's first records,
takes both in the shard record it is given: it creates the volume's record
through `provision_first`, then the coverage pages and the shard record, last,
through `create_shard`, and where its volume create meets a record it returns
`VolumeRecorded` with the volume's name and writes nothing. `provision_first`
names the shard on a volume record it
creates, on an absent record alone. `provision` names the shard on a record
it creates and, on shared reach, on a stored record that names no shard and
equals the record it creates in every other field. Five act on a volume that
the store already holds: `record_attach_bound`, `retire`, `retire_spare`, `add_spare` and `create_shard`.
`record_attach_bound`, `retire`, `retire_spare` for a volume short of retired
and for a volume its shard record names in no role, and
`add_spare` write only where the volume's own record names that shard;
`create_shard` creates a shard record only under the witness of
`provision_first` for that shard and volume. For a step that
drives one of the seven it is any change that gives that write a caller outside
the zone loop's actuation, an operator's retire command among them, whether
or not it opens a gate. A caller of `create_first` is such a caller of
`provision_first` and of `create_shard`.
[RB-activation](RB-activation.md) lists the conditions each of those changes
must meet, and its
[step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards)
holds each such caller. No step here drives `add_spare` or `create_shard`.
