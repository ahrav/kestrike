# 2027-01-01. The client program refuses a wrong or missing word by its name, and refuses at the parse what the arena's validator refuses

The parse of `kestrike-client` (`parse`, `Words::read` and
`Words::complete` in `crates/kestrike/src/native/hosted.rs`) changes in
three ways. Each refused line still ends at status 2 with its sentence
and the usage, ahead of every lock, record and count.

- **A value spelled as a word.** The reader refuses a value that is
  spelled exactly as a word of its step, by the name of the word that
  takes it: `--page takes a value, not the word --node`. Before, it took
  the argument behind a known word as that word's value, so a word whose
  value was left out took the next word, and the refusal could name what
  stood behind that: `--page --node 0` read `0 is no word of this step`.
  On a line that gave every word a value, as `--hugepage-dir --node`
  beside a `--node 0`, it took the word as the value and named nothing.
  The test is the step's own list of words, for a start, a request word
  and `check requests` alike.
- **Every missing word in one refusal.** A line that lacks required
  words is refused once, for every such word, in the usage's order: one
  word `is required`, two as `--seed and --limit-ms are required` and
  more as `--mappings, --pool and --no-iommu are required`. The parse
  asks this of each step that takes more than one required word: a
  start, a request word and `check requests`, whose list of missing
  words holds no `--arm`. Before, a refusal named one missing word, so
  the missing words were learned one a run. A line that lacks a word and
  also holds a word given twice or outside its grammar is refused for
  the missing word; before, of two such faults the one that the parse's
  checks reached first was named, in the order of its checks and not of
  the line or the usage. The reader still cuts the line into words ahead
  of the missing words and refuses a word that is no word of the step,
  that is no text or that has no value; it now refuses a word of the
  step in a value's place there as well. So does the refusal of `--` in
  a start's line and in a `check requests`'s. A request word that gives
  `--state` names its missing words ahead of its refusal of `--`.
- **The arena's validator at the parse.** The parse calls
  `BufferConfig::validate` on the buffer configuration a start's words
  give, the one function the bring-up and the hosted configuration call,
  and tests no bound of its own. What the validator refuses is refused
  by the name of the word that gave the refused value and the sentence
  the hosted module words for that error
  (`crates/kestrike/src/native/hosted/worded.rs`). Before, such a line
  passed the parse, and a start that got past its credential and its
  locks removed the earlier start's `end` and `ready` records and ended
  at status 1 with an `end` record whose `failed` read `Arena`.

Which word each refusal of the validator names:

| Refusal | Word | Can a command line cause it |
| --- | --- | --- |
| `EmptyNodeMask` | `--node` | No: `--node` takes one node number, and a line without the word is refused as missing it. |
| `NoPools` | `--pool` | No: a line without `--pool` is refused as missing it. |
| `DuplicateKind` | `--pool` | Yes: two `--pool` words of one kind. |
| `ZeroCount` | `--pool` | Yes: `<kind>:0x<bytes>`. |
| `ZeroBufferLen` | `--pool` | Yes: `<kind>:<count>x0`. |
| `MisalignedBufferLen` | `--pool` | Yes: a length that is no power of two, is below 4,096 bytes or does not divide the `--page` size. |
| `BackingOverflow` | `--pool` | Yes, as five pools of 4,294,967,295 buffers of 1 GiB under pages of 1 GiB. |
| `BackingTooLarge` | `--pool` | Yes, as three such pools. |

A length that does not divide the page size, where that is the
validator's refusal, names `--pool` and not `--page`: the sentence of
the case's line names the pool's kind, its length of 4,194,304 bytes,
the least length of 4,096 bytes and the page size's field,
`dataplane.page`, and not the page size that the line chose.

The invariant: the arena's bounds are stated once, in its validator.

Reason: a refusal that names a rightly given value sends an operator to
the wrong word; a line that lacks twenty words named them one a run;
and a start whose pools the validator refuses could remove the records
of the start before it ahead of its own refusal.

What it costs. A value spelled exactly as a word of its step was taken
and is refused. No step needs that spelling: a value is an absolute
path, a number or a fixed token, and the values of `--peer` and `--pool`
are none of these and no word either. The texts offer no other spelling
for a directory of such a name, since each directory word takes an
absolute path and the hosted configuration refuses a relative hugepage
directory. A command line whose pools the validator refuses ends where
the program reads its words, ahead of the start, so it writes no `end`
record and removes none. Behind each of the case's two such runs the
two planted records alone stand in the state directory, byte for byte,
and the mappings' directory holds no entry.

What this decision does not keep. Three sentences of the program's text
before it are not kept, each for one input, and each holds for every
other input. The program's text said that words which give the arena no
valid configuration end the start at status 1 with an `end` record
whose `failed` reads `Arena`: for a command line whose `--pool` words
give the arena no valid configuration, an operator who relied on that
now gets a status 2 in the place of the status 1, no `end` record of
the refused start, and the earlier start's records still in place, so
a `check` behind the refused line judges that earlier start; the
sentence holds for a start that is built with such an arena by other
means. The parse's text said that a refusal names the first word that
is missing, repeated, unknown or outside its grammar: for a line that
lacks a required word and also holds a word given twice or outside its
grammar, or, for a request word, a `--`, an operator now gets the list
of every missing word in the place of that other word's sentence, at
status 2 as before. The reader's text said that each word takes one
value: for a value spelled exactly as a word of its step, an operator
now gets a status 2 with the name of the word that takes the value; for
`--hugepage-dir`, whose value the parse took and the hosted
configuration refused as no absolute path, that is a status 2 in the
place of a status 1, with no `end` record of the refused start and the
earlier start's records still in place.

Two entries of `docs/DECISIONS.md` state a refusal that the missing
words now stand ahead of: the entry of 2026-12-26 that opens "The client
program refuses a recovery or a teardown deadline of zero where it reads
the word", by which a zero word ends at status 2 with the word's name,
and the entry of 2026-12-30 that opens "A start of `kestrike-client`
serves its one slot over the owners its `--peer` words name", by which
a third `--endpoint` ends at 2 with its own sentence. Each entry keeps
every word and holds as it stands on a line that lacks no required
word. Where the line lacks a required word as well, the missing words
are named first: a start's line without `--no-iommu` that gives
`--recovery-ms 0`, or a third `--endpoint`, reads `--no-iommu is
required`. The parse did the same before this decision for the words
that it read earlier, as `--mappings`, whose read, `let mappings =
words.path("--mappings")?`, stood ahead of both: such a line without
`--mappings` read `--mappings is required`. Neither bound changes, nor
the status, nor what stands ahead of the locks.

The guarantee that a refused `--pool` word has no effect is this
program's. The C program of the host exercise,
`crates/kestrike-c/native/c_client.c`, is started in the place of
`kestrike-client serve` with that program's words, by the entry of
2026-12-24 in `docs/DECISIONS.md` that opens "The C program of the host
exercise is the service half alone". It reads its words with a reader of
its own and goes on taking a pool that the arena's validator refuses, as
`read-response:0x16384`: it takes its lock, removes the records of the
start before it and ends at status 1 with the library's answer. That is
one more place where the two programs differ on one line of words. The
entry keeps its words, and no line of C changes.

Not shown: the cases run the parse and, for four lines, the built
program where no mappings file stands. These cases run no start on a
device. The rows of the two largest refusals hold on a host
whose `usize` is 64 bits wide.

Rejected:

- A test of a pool's length at the parse. It would state the bound a
  second time, and it would know one page size.
- `--page` as the word of a length that does not divide the page size.
  For a length above zero that fails the rule, the validator's one
  error carries the pool's kind and its length, and its sentence is one
  template for a length that is no power of two, for one below 4,096
  bytes and for one that does not divide the page size.
- `--` as a word of every step for the reader's test of a value. `stop
  --state -- <words>` still reads the word behind `--` as no word of the
  step, as before: `--` stands in no step's list of words.
- Taking out the start's own answer to an arena with no valid
  configuration (`failed_at`, `Start::backing`, the `backing` of `none`
  in an `end` record). No command line reaches it now, but the record's
  reader takes `none`, and its removal is a change of the record's
  format.
