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
  On a line that gave every word a value it took the word as the value,
  and the word's own reader then judged that text: `--hugepage-dir`,
  whose reader takes any text, took `--node` beside a `--node 0`, and
  the parse named nothing.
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
  step in a value's place there as well. Ahead of the missing words
  stands also the refusal of `--` in an option name's place of a
  start's line and of a `check requests`'s; in a value's place `--` is
  that word's value, as it was. A request word that gives `--state`
  names its missing words ahead of its refusal of `--` in an option
  name's place.
- **The arena's validator at the parse.** The parse calls
  `BufferConfig::validate` on the buffer configuration a start's words
  give, the one function the bring-up and the hosted configuration call,
  and tests no bound of its own. What the validator refuses is refused
  by the name of the word that gave the refused value and the sentence
  the hosted module words for that error
  (`crates/kestrike/src/native/hosted/worded.rs`). Before, such a line
  passed the parse, and the start went as far as it got: it took its
  locks, removed the earlier start's `end` and `ready` records and ended
  at status 1 with an `end` record whose `failed` read `Arena`, each
  where it got that far.

The checks stand in this order, and the first that refuses returns: the
reader; `--` in an option name's place of a start or of a `check
requests`; the missing words; the typed words, in the order in which the
step reads them, with a word given twice, a word outside its grammar, a
zero deadline, a third `--endpoint` and a request word's `--` in an
option name's place among them; and, for a start, the arena's validator.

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
record and removes none. Behind each of the case's four such runs, two
lines over two pairs of planted records, the two planted records alone
stand in the state directory, byte for byte, and the mappings' directory
holds no entry.

What this decision does not keep. Sentences of the texts before it are
not kept for five kinds of line, on which the program now answers
otherwise.

- A value spelled exactly as a word of its step, where the reader
  refuses nothing ahead of it in the line. The reader's text said that
  each word takes the argument behind it as its value. An operator now
  gets a status 2 with the name of the word that takes the value; for
  `--hugepage-dir`, whose value the parse took and the hosted
  configuration refused as no absolute path, that is a status 2 in the
  place of a status 1, with no `end` record of the refused start and the
  earlier start's records still in place.
- A line that the reader and the `--` of a start or of a `check
  requests` pass and that lacks more than one word. The parse's text
  said that a refusal names the first word that is missing, repeated,
  unknown or outside its grammar. An operator now gets the list of every
  missing word in the place of one word's sentence, at status 2 as
  before: `fill --state /s` read `--seed is required` and reads `--seed
  and --limit-ms are required`.
- Such a line that lacks one word and holds a fault that the parse read
  ahead of the missing word: a word given twice, a word outside its
  grammar, a zero deadline, a third `--endpoint` or, for a request word,
  a `--` in an option name's place. The same text of the parse is not
  kept there: an operator now gets the missing word's sentence in the
  place of that fault's, at status 2 as before. A line that lacks one
  word and has no other fault reads as it did.
- A line that lacks no word and holds, beside a zero deadline or a third
  `--endpoint`, a value spelled as a word of the step at a word that the
  parse read behind that check or whose reader takes any text, as
  `--hugepage-dir --node`. Two entries of `docs/DECISIONS.md` state the
  refusal that such a line no longer gets, and neither does a line of
  the kind before it whose fault is a zero deadline or a third
  `--endpoint`: the entry of 2026-12-26 that opens "The client program
  refuses a recovery or a teardown deadline of zero where it reads the
  word", by which a zero word ends at status 2 with the word's name, and
  the entry of 2026-12-30 that opens "A start of `kestrike-client`
  serves its one slot over the owners its `--peer` words name", by
  which a third `--endpoint` ends at 2 with its own sentence. Each entry
  keeps every word, and a notice behind it names the two checks that now
  stand ahead of its own: the reader's refusal of a value spelled as a
  word, and the missing words. A start's line without `--no-iommu` that
  gives `--recovery-ms 0`, or a third `--endpoint`, reads `--no-iommu is
  required`, and a line that lacks no word and gives `--hugepage-dir
  --node` beside either reads `--hugepage-dir takes a value, not the
  word --node`.
- A start's line that lacks no word, that no earlier check refuses and
  whose pools the arena's validator refuses. The program's text said
  that words which give the arena no valid configuration end the start
  at status 1 with an `end` record whose `failed` reads `Arena`, and the
  case `words_the_hosted_configuration_refuses_end_a_start_ahead_of_every_stage`
  said of its row of such an arena: "Words that give the arena no valid
  configuration read the arena's stage, as the bring-up names an invalid
  arena, with no stage called either." An operator who relied on that
  now gets a status 2 in the place of the status 1, no `end` record of
  the refused start, and the earlier start's records still in place, so
  a `check` behind the refused line judges that earlier start.

The guarantee that a refused `--pool` word has no effect is this
program's. The C program of the host exercise,
`crates/kestrike-c/native/c_client.c`, is started in the place of
`kestrike-client serve` with that program's words, by the entry of
2026-12-24 in `docs/DECISIONS.md` that opens "The C program of the host
exercise is the service half alone". It reads its words with a reader of
its own, `start_read` in `crates/kestrike-c/native/c_words.h`, and the
two programs differ on two kinds of line, each under a condition. On a
line whose pools the arena's validator refuses, as
`read-response:0x16384`, the C program's reader holds a pool to the
word's grammar and to no rule of the arena, so the line goes past it
where that reader takes the line's other words; of the pools it refuses
a seventh `--pool` pair alone, at status 2 with nothing touched. A line
that gives `--hugepage-dir --node` beside `--node 0`, which this program
now refuses at status 2, goes past the C program's reader the same way:
it reads its words in pairs and takes `--node` as the directory. A line
that its reader takes goes on to the C
program's admission, which is the key file's read, the state
directory's opening, the look for a service that is up, the lock and
the look at the `requests` entry. Where that succeeds, the C program
removes the records of the start before it and ends at status 1 with
the library's answer; where it fails, the C program ends at status 1
with nothing removed. The entry keeps its words, and no line of C
changes.

Not shown: the cases run the parse and, for four lines, each over two
pairs of planted records, the built program where no mappings file
stands. These cases run no start on a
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
