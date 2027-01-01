Check that each action of an enrolled TLA+ or Quint model names its code site or a declared abstraction.

Usage:
  model-links check [--root DIR]

The registry is `verification/models/links.json` under the tree root. `DIR` names the root; without
it the root is the checkout top level the tool is given, which `scripts/tool.sh` sets to its own
checkout and the pre-push hook to the tip's worktree. The root is resolved with each
link followed and a missing part kept as written. The registry's `models` list enrolls each model by
repository path with the row kinds it enrolls; `action` is the one kind. Its `rows` list maps one item
of one enrolled model per row, keyed by `model`, `kind` and `name`. A row holds either `anchors`, a
non-empty list of `{path, quote, digest?}`, or `abstraction`, the stated reason the action has no code
site, and a `note` with the reviewer's reasoning.

The file `verification/models/definitions.json` beside the registry holds one entry for each action, under the
model's path and then the action's name. An entry holds `digest`, that of the action's definition in the model, and
`words`, that of the row: the SHA-256 of the row as one line of JSON with its members sorted and no `digest` in an
anchor. Where somebody held the row to the model it holds the reading as well: `reader`, the person or the model
that read, `read`, the day as `YYYY-MM-DD`, and `says`, the reader's one sentence. Behind a change of the definition
`was` is the digest that the change left, and `says` tells whether the action promises the same as before or less.

The digest of a definition covers it and each definition of the same model that it reaches by name, through any
number of steps. A name inside a string or bound in the definition counts as the definition of that name. The
digest is the SHA-256 of their tokens, one a line, with an empty line behind each definition and the definitions
in the order of their names. Comments and blanks are no tokens. TLA+ nests a list of conjuncts or disjuncts by
the columns of its bullets, so `list` or `item` stands ahead of such a bullet and the line `end list` where a
list ends ahead of a later token: a list laid out in other columns with the same nesting keeps the digest, and
a conjunct that moves to another list changes it. In a Quint model an item runs from its first word, as
`action` or `pure`, to the next item of the module.

`check` refuses, with exit 2 and one line per breach naming the row or the action:
- an enrolled model whose path is other than `tla/<file>`, the directory the TLC runner reads its
  models from, or `quint/<family>.qnt`, the model of a family of the Quint runner, or that resolves
  outside the tree root, and a TLA+ model that defines no `Next`;
- a TLA+ model's action set that differs from the union of `Case.coverage` over the unmodified TLC runner cases
  whose `target` is the model and that are expected to complete. The action set is every name the
  model defines at column 0 with `==`, read by the runner's `definitions`, that the body of `Next`
  names once comments, string literals and the bound part of each `\E` or `\A` quantifier are
  removed, `Next` itself excluded. A bound runs from the quantifier through the first `:` outside
  `()`, `[]`, `{}` and `<<>>`, and a bound that reaches the end of `Next` first is refused;
- a Quint model's action set that differs from the actions of the family's reached recipes. The action
  set is what the runner's `model_actions` reads in the block of `action step = any {`, `init`
  excluded. A reached recipe is the recipe of an unmodified case that declares the length of its
  trace: such a case passes only where TLC took each action of the recipe;
- a disjunct of that body of `Next`, a piece between two disjunction operators (`\/`, `\lor` or `∨`), that
  holds more than brackets and either names no definition or takes a step of its own with a prime
  or `UNCHANGED`. A `\/` inside a guard also splits, so such a guard belongs in a named definition.
  A disjunct that names a definition and takes no step of its own passes whatever its branches, so
  a definition named only as a guard enters the action set; the TLC lane's coverage rule
  then fails its completing cases, which report no step of that name;
- an action without a row, a row for a name that is no action, a model that is not enrolled or a
  kind the model does not enroll, two rows for one name, and a row with both or neither of an anchor
  list and an abstraction text;
- an action whose entry is missing or records another digest than its definition or its row has, with the current
  digest printed; an action that its Quint model defines nowhere; an entry for no action of an enrolled model; and
  an entry that holds a part of a reading, `was` with no reading or with its own digest, or another member;
- an anchor whose path is other than a tree-relative path spelled without `.`, `..` or empty parts,
  or is no file of the tree, or whose quote occurs other than once in it. A path ending in `.rs` is
  a Rust file, read as rustc reads it, with each CRLF as LF, and counted with its comments blanked by
  the tool's `code_text`, so a quote that occurs only in a comment is absent and a
  doc comment that repeats a header is not a second place. An occurrence in a Rust file whose span
  holds white space alone in the masked text is not counted either: the tool's `masked_literals`
  blanks each string and character literal behind its opening quote, and each raw
  literal behind its `r`; a `b` or `c` prefix stays. So a quote found only in a
  message string is absent and a string that repeats a header is not a second place. An occurrence
  that holds the opening quote of a literal that is not raw, as a quoted whole literal does, the
  `r` of a raw literal, or any code beside a literal is counted;
- a digest on an anchor whose path names no `.rs` file;
- a digest on a quote that is followed by no item body of its own. A digested quote ends before its
  item's body `{`: its own braces balance, as a match-arm pattern's do, and it closes no brace or
  bracket it did not open, and ends with no closed block. Bracket depth counts `(` and `[` from the
  quote's first character. The check refuses a breach of those rules; a `;` or `}` at bracket depth
  zero, a second match-arm `=>`, or a `)` or `]` the quote did not open between the quote and the
  first `{` after it; a first `{` inside brackets; no `{` at all; braces that never balance; and a
  span whose closing brace is followed by `=>`, as a braced pattern or guard is, or by `else`, `.` or
  `?`, which continue the expression;
- a digest other than the item digest, printed beside the row and the anchor. The item is the
  comment-blanked text from the quote's first character through the brace that closes the first `{`
  after the quote, with braces inside string and character literals skipped (the same
  `masked_literals`) and each run of white space collapsed to one space. Its digest is the SHA-256 of
  that text's UTF-8 bytes. A move of the item inside its file, an edit inside a comment and a change
  to the white space between tokens already apart keep the digest. White space or a comment between
  two tokens that touched, and a formatter re-wrap that adds or removes a token such as a trailing
  comma, change it. White space inside the quoted text is matched exactly, so a re-wrap there makes
  the quote absent, and runs of white space inside string literals collapse as well. Text before the
  quote, such as an attribute or an earlier match arm's guard, and the bodies of the functions the
  item calls lie outside the digest. The span rule reads text, not Rust syntax: angle brackets are
  not counted, so a brace in a const generic argument before the body opens the span early; an
  expression that continues after a block with an operator such as `as` or `+` ends the span at that
  block; and an enum variant quote followed by a struct variant spans into it.

These end the check with exit 2 and one line: a root that cannot be resolved or whose walk stops at
a looping link; a registry that cannot
be read or does not match this shape; a file of entries that is missing, is no object of objects or repeats a name,
as two entries for one action do; a registry that
does not enroll `tla/Lifecycle.tla` for action
rows; a model or an anchor's file that cannot be read, or not as UTF-8; a Rust file with a block
comment that never closes; and a model the runner refuses to parse or a case with an unknown outcome.
The Quint runner refuses a model with no such `step` block and one whose name is no family of its own.
A parse refusal names the model. An unknown outcome names the model and case.
A detected link cycle counts as outside the tree. A model lookup that exhausts its link budget
reports an unreadable model unless the check identifies a cycle. Model opens require `openat2`
(Linux 5.6 or later). When the initial confined lookup meets an absolute alias, the tool walks
one component at a time. The walk assumes a stable directory route. An absolute target stays
inside the tree only where its leading components are the resolved root's, compared whole and
in order with repeated slashes and `.` components passed over, and a parent step only where it
stays below the root or returns to it. A `..` component counts as a component, so a target that
names the root, steps above it and comes back counts as outside the tree, and so does a target
spelled through a link beside the root that names the root. All hops share a 40-link limit.
The walk rechecks directory identities from the root before the data open. A trailing `/` or a
final `/.` requires a directory. Coverage uses the enrolled filename.
The registry and models supply bytes from regular file descriptors opened in nonblocking mode.
The registry is a trusted input at its fixed path under the root, with links followed. The tool's compiled
runner parses the models and supplies the cases. The check reads outcomes only for cases whose
`target` names the model being checked. Its compiled readers of Rust source,
`code_text` and `masked_literals` of `crates/kestrike-tools/src/rust_text.rs`, give the two texts of
each cited Rust file. `--root` selects the registry, the models and the cited files. Coverage agrees
with the parser and completing cases compiled into the binary, and the rules a cited Rust file is
read by are those of the binary as well. The pre-push hook uses the pushing checkout's binary to
check the pushed tip's tree. The built check runs in its own process and reads the registry,
models and cited files from the selected tree. The registry open and each model open give
write-lease retries a one-second budget. An anchor open retries a write lease until the lease
breaks or the check stops.

A pass prints one line on standard output, and behind it one line for each model that extends, imports or
instances a module or declares a constant: it names them, since no digest covers them. A pass exits 0. Each refusal
and each line that ends the
check goes to standard error as one line behind `model-links: `, with a carriage return, a line
feed or a tab inside it written as `\r`, `\n` or `\t` and each other nonprintable character, an
escape character among them, as its `\x`, `\u` or `\U` escape. A backslash prints as it stands, so a
name that holds a line feed and a name that holds a backslash and `n` print alike. A write to
either stream that fails ends the
tool with exit 120, the usage, the help and a refusal of the arguments included. At SIGINT, SIGTERM
or SIGHUP the tool stops the check before its next model step, before its next read of a cited Rust
file or at its next look at a leased file, prints no further line and
exits 128 plus the signal's number.

A pass shows that at the checked tree every action of every enrolled model has one row, every quote
names one place, every digest equals the one recorded for it and each action set equals the
runner's coverage, or for a Quint model the actions of its reached recipes. That is a reviewed mapping only when the person who recorded each digest read
the item and the row. A digest can be pasted without reading the item, and no check enforces the
reading. An entry with no reader says that its digest was recorded and that nobody is named who read the row against
it. The check reads one tree: `verify-receipts admit --base REF` refuses a digest that differs from the base's where
its entry names no reading of that change, and an entry that keeps a reading of other words than the row's. Whether a pairing is right and whether a model matches or refines the code stay outside the
check, which validates no trace. No performance threshold applies beyond the time limit of the job
that runs the check.
