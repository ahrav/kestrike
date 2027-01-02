# 2027-01-01. The C program's `serve` reads an earlier start's `end` record ahead of its removals and refuses one that names a held stage or does not read as a whole record with one `held` pair; its `stop` takes no record cut at a record's bound and no run of another form than the kernel's

What reads as a whole record was ruled in place of the repository's owner:
the start decides by the pair `held` alone and errs to the refusal. The forms
below that go beyond that ruling are this entry's.

## The rule as it holds

`serve` of `crates/kestrike-c/native/c_client.c` starts in the state
directory in which the hosted client's `serve` and `start-fail` start, so it
can find there an `end` record of its own format, `c1`, or of the hosted
client's, `1`. Behind its lock and its look at the entry `requests`, and
ahead of its first removal, it reads the `end` entry where one stands; only a
lookup that finds the entry absent counts as absent.

- It goes on over a whole record with one `held` pair that reads `none`, and
  then removes `end`, then `ready`, then the socket, in the order it removed
  them before.
- It ends at 1 over a record whose one `held` pair reads anything else, with
  the line `c_client: the state directory's end record names a held stage:
  ...`.
- It ends at 1 over every other entry under that name, with the line
  `c_client: the state directory's end record does not read as a whole record
  with one held pair, ...`: a record with no `held` pair, one with a second
  `held` pair, one cut ahead of its last line feed, one of more than 65,536
  bytes, an entry that is no regular file, a record that another user than
  root or the caller owns or that its group or others can write, and a read
  that fails.

A refused start removes nothing. It leaves the lock's entry it made.

The start looks that no service of the hosted client holds the state
directory's lock, the lock of the entry `bind.lock`, by taking that lock at
one try. Where the entry stands, it keeps the lock from that look to the
point directly behind its third removal and gives it back there, ahead of
the library's start, which takes the same entry's lock where the mappings
stand in the state directory. Its own lock, on the entry `c_client.lock`, is
asked at one try as well, so no start of this program waits on another. A
start that refuses behind that look gives the hosted client's lock back
ahead of its line.

The record is read by `record_read`, the reader `stop` reads its records by,
which now takes the record's bound from its caller: 512 bytes for a record of
this program's, and for the start's read the hosted format's 65,536
(`RECORD_BYTES` of `crates/kestrike/src/native/hosted.rs`, stated again in C
as `HOSTED_RECORD`, with its row in the table of values stated twice). A
record counts as read only where it was read whole: the one read returned
the bytes the descriptor reported the entry to hold, inside the bound. Fewer
bytes, or more, are no record.

`end_pairs` returns -1 where the pairs it writes do not fit a record's 512
bytes, apart from the verdict. `stop` takes such an `end` record as none, with
the line `the state directory holds no whole end record`; a `serve` publishes
no record and prints no `END` line for such pairs and ends at 1. `serve` and
`stop` hold a run to the form the kernel gives one: 36 signs, lower
hexadecimal digits with a hyphen as the ninth, the fourteenth, the nineteenth
and the twenty-fourth. A `serve` whose read of the kernel's identity has
another form ends at 1 ahead of any removal, and `stop` takes a `ready` record
whose run has another form as no whole record. It takes a `ready` record
whose `start_us` no `serve` prints as none either: the time is a number with
no sign and no zero ahead of it.

## Reason

A held `end` record is the one durable word of a stop that is unresolved: the
hosted client refuses a state directory that holds one, and the owner of the
escalation removes it once the host is contained. The C program removed the
record with no read, so a directory that the hosted client refuses was
admitted, over a device that the earlier start may still hold, and the record
that said why was gone for every later start.

The start reads by `held` alone since it needs no other fact, and a reader of
the whole hosted record in C would be a second copy of that program's rule. It
therefore cannot tell a record it cannot take from a held one, and refuses
both: a refusal costs an operator one look, and an admission can cost a device
that still writes memory. That makes it stricter than the hosted client's
start, which goes on over a record that it read and does not take as whole.

One `held` pair exactly: both writers write each pair once, and a record that
names `none` and then a stage names a stage. The reader's rule of owner and
mode is kept for the start's read, since a record that another user can write
is no writer's word.

The start's read stands behind the look at `requests` and directly ahead of
the removals. Where both refuse, the entry `requests` is named first, as
before, and nothing is removed under either.

The bound of 65,536 bytes: an `end` record of the hosted client that holds
the time of each of its sixteen stages is longer than 512 bytes. Under the C
program's own bound some whole records of the hosted client would refuse the
start.

The hosted client's lock is kept across the read and the removals. The look
gave it back at once, and the read of the `end` record and the three removals
came behind it: a start of the hosted client that began in between held that
lock and could publish an `end` record that names a held stage, which a
removal then took unread. The lock is not kept longer, since the library's
start takes the lock of the same entry where the mappings stand in the state
directory. A refusal gives it back ahead of its line: a refused start removes
nothing more, so it needs the lock no longer, and a line written with the lock held
would keep every start of the hosted client out of the directory for as long
as a full error stream holds the write back.

The size the descriptor reported: `record_read` asked once for a byte more
than the bound and judged the last byte it was given, so a read that
returned fewer bytes than the entry holds, ended by a line feed, read as a
whole record.

`stop` compared the `ready` record with the text it wrote again from the
values it read, and read the time of the start as any text, so a record with
`start_us=05` passed as a writer's. `worded` of `c_words.h` holds the time to
the form `serve` prints it in.

`stop` wrote the `end` record again into a record's bytes and compared the two
texts. Pairs under a long run did not fit and were cut, and a stored record
cut at the same byte, with no whole last pair, compared equal: `stop` could
end at 0 over it. The count that the write returns is now read. The run's form
closes the same road at its source: under a run of 36 signs the pairs of a
record fit, and a record of another run's form is none that a `serve` wrote.
`stop` holds the form on the `ready` record's run, which it notes, and the
`end` record's run by its equality with that one.

## What stays, accepted

- A record cut behind the line feed of its `held=none` pair reads as whole to
  the start: it decides by that pair alone.
- Where the entry `bind.lock` stands, no start of either program publishes an
  `end` record between the start's lookup and its last removal: the start
  holds its own lock and the hosted client's, and each program publishes its
  records under its lock. This program asks each lock once. A start of the
  hosted client that begins meanwhile tries that lock again for up to its own
  bound, may take it behind this start's third removal and then goes on
  beside the `serve` of this program, as it did before this entry.
- Where the entry `bind.lock` does not stand, the look has no lock to hold,
  and the start goes on as before. This program makes no such entry: the rule
  for who makes it, and as what, stands in `crates/kestrike/src/bind/lock.rs`
  alone (the directory's owner, by an exclusive create, a regular file of
  mode `0o600` with one name), and an entry made otherwise would have the
  hosted client's start refuse the directory from then on. Where none
  stands, no start of the hosted client has taken that directory's lock
  before. One that begins inside this start's window makes the entry and
  takes its lock, and this start holds nothing against it. The worst pattern:
  this start stalls between its read of `end` and its third removal for as
  long as a whole run of the hosted client lasts; in that stall the hosted
  client starts for the first time in that directory, serves, stops and
  publishes an `end` record with a `held` pair; this start then removes that
  record unread. A start of the hosted client that does not begin while this
  program holds its own lock would close it, or another rule that keeps the
  two programs' records apart. That decision is another change's,
  `hosted-start-admission-reads-the-c-program-record-and-lock`, and not this
  entry's.
- An entry that another writer than the two programs leaves under `end`
  between the start's lookup and its removal is removed unread.
- A `serve` cannot reach pairs that do not fit: its run has 36 signs and each
  other value is its own. The refusal stands there so that no caller of
  `end_pairs` takes a cut text.
- No record's format and no writer changes, and no line of the hosted client.

## Limits

No case starts a runtime. The case of the start runs the built program to the
library's start, which answers for mappings that do not stand, over records
written by hand: the hosted client's held record is the pairs of the `END`
line that program's own cases hold its `stop` to. No case has a record of
another user's, and none has the `serve` of this program read a kernel's
identity of another form: the program reads one fixed file of the kernel. A
run of `stop` ends at 0 only on a host with a free hugepage of the record's
pool, so on a host with none the rows at the record's bound are held to
their lines alone. The lock's case reads the lock from the stand-in for the
library, whose own `fstatat` and `unlinkat` ask for it ahead of the look at
`end` and ahead of each removal, whose start asks again and whose own `flock`
counts the program's takings of it: it shows the lock held at the look and at
the three removals, free at the start and taken once by then, so given back
nowhere between the look and the last removal, and runs no start of the
hosted client beside the program. The
refusal's case asks for the lock from outside while a refused start's line
stands on an error stream with no room, for three refusals; the refusals
over the program's own lock, over the kernel's identity and over a removal
that fails have no row. No
fixture arranges a short read of a regular file, so no case rejects a reader
that judges the bytes of one read without the entry's size.
