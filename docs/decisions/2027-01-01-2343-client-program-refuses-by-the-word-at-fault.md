# 2027-01-01. The client program refuses a wrong or missing word by its name, and refuses at the parse what the arena's validator refuses

The parse of `kestrike-client` (`parse`, `Words::read` and
`Words::complete` in `crates/kestrike/src/native/hosted.rs`) changes in
three ways. Each refused line still ends at status 2 with its sentence
and the usage, ahead of every lock, record and count.

- **A value spelled as a word.** The reader refuses a value that is
  spelled exactly as a word of its step, by the name of the word that
  takes it: `--page takes a value, not the word --node`. Before, it took
  the argument behind a known word as that word's value, so a word whose
  value was left out took the next word, and the refusal named what
  stood behind that: `0 is no word of this step`. The test is the step's
  own list of words, for a start, a request word and `check requests`
  alike.
- **Every missing word in one refusal.** A line that lacks required
  words is refused once, for every such word, in the usage's order: one
  word `is required`, two as `--seed and --limit-ms are required` and
  more as `--mappings, --pool and --no-iommu are required`. The parse
  asks this of each step that takes more than one required word: a
  start, a request word and `check requests`, whose `--arm` may be left
  out. Before, each missing word took a run of its own. A line that
  lacks a word and also holds a word given twice or outside its grammar
  is refused for the missing word; before, the first of the two in the
  reader's order was named. The reader's own refusals still stand ahead
  of the missing words: it cuts the line into words and refuses a word
  that is no word of the step, that is no text, or that has no value or
  a word of the step in its value's place. So does the refusal of words
  behind `--` in a start's line and in a `check requests`'s. A request
  word that gives `--state` names its missing words ahead of its
  refusal of `--`.
- **The arena's validator at the parse.** The parse calls
  `BufferConfig::validate` on the buffer configuration a start's words
  give, the one function the bring-up and the hosted configuration call,
  and tests no bound of its own. What the validator refuses is refused
  by the name of the word that gave the refused value and the sentence
  the hosted module words for that error
  (`crates/kestrike/src/native/hosted/worded.rs`). Before, such a line
  passed the parse: the start took its locks, removed the earlier
  start's `end` and `ready` records and ended at status 1, with an `end`
  record whose `failed` read `Arena` where it got that far.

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

A length that does not divide the page size names `--pool` and not
`--page`: the error carries the pool's kind and length, and its sentence
names the page size's field, `dataplane.page`, and no size.

The invariant: the arena's bounds are stated once, in its validator.

Reason: a refusal that names a rightly given value sends an operator to
the wrong word; a line that lacks twenty words took twenty runs to
complete; and a start whose pools the validator refuses removed the
records of the start before it ahead of its own refusal.

What it costs. A value spelled exactly as a word of its step was taken
and is refused. No step needs that spelling: a value is an absolute
path, a number or a fixed token, and the values of `--peer` and `--pool`
are none of these and no word either. The texts offer no other spelling
for a directory of such a name, since each directory word takes an
absolute path and the hosted configuration refuses a relative hugepage
directory. A start whose pools the validator refuses writes no `end`
record and removes none: the `ready` and `end` records of the start
before it stand byte for byte.

Not shown: the cases run the parse and, for four lines, the built
program where no mappings file stands. No start was run on a device for
this decision. The rows of the two largest refusals hold on a host
whose `usize` is 64 bits wide.

Rejected:

- A test of a pool's length at the parse. It would state the bound a
  second time, and it would know one page size.
- `--page` as the word of a length that does not divide the page size.
  The validator's one error for a pool's length carries the pool's kind
  and its length, and its sentence is the same for a length that is no
  power of two, for one below 4,096 bytes and for one that does not
  divide the page size.
- `--` as a word of every step for the reader's test of a value. `stop
  --state -- <words>` still reads the word behind `--` as no word of the
  step, as before: `--` stands in no step's list of words.
- Taking out the start's own answer to an arena with no valid
  configuration (`failed_at`, `Start::backing`, the `backing` of `none`
  in an `end` record). No command line reaches it now, but the record's
  reader takes `none`, and its removal is a change of the record's
  format.
