# 2026-12-31. The hardware lane's reads of a run's files open through one opener

The lane's tools open a file of a run for reading through
`open_regular` of `crates/kestrike-tools/src/ownership.rs`, which waits
for no writer of a FIFO, keeps a terminal from becoming the controlling
terminal and gives a file only where the opened descriptor names a
regular file. Six opens keep flags and a look at the descriptor of
their own and stand with it in one row of
[Rules held twice](../agents/tools.md#rules-held-twice): the observer
log's, the custody marker's and the fault controller's read of the
mappings file, the two opens for writing of
[the decision on a run's opens](2026-12-31-0654-run-opens-and-bounded-reads.md),
and the host reservation's open of its lock file, of
[the decision on the reservation's lock](2026-12-31-1720-reservation-lock-opens-without-a-wait.md).
One helper of the cases states the rule once. A case holds the opener
and each of those opens to it, but for the controller's open of its
case log, which stands behind a whole run and is held by a case of its
own to a FIFO with no reader and to one with a reader.

Reason: ten functions of the lane's modules each stated the same rule
again, with flags, words and errors of their own, and nothing held one
copy to another. A change of the rule reached one copy and missed the
others: three of them lacked `O_NONBLOCK` until the change of
2026-12-30, and the controller's read of the mappings file opened
without `O_NOCTTY`, so a terminal at that path could become the
controlling terminal of a controller that leads a session and has
none. That read now opens with the flag.

The opener's file is frozen and gives one answer for every path that
holds no entry. So the three opens for reading that need the open's own
error, or their caller's options and `O_NOFOLLOW`, do not go through
it, and the judge, whose sentence for a path that holds no entry is the
kernel's own, looks such a path up once more for its words.

What a user of the lane reads differently:

- The judge refuses an entry that is no regular file by `the entry is
  no regular file` also where the open of that entry would fail, as for
  a socket; it gave the open's error there. Every path that holds no
  entry keeps its sentence.
- An entry that is no regular file is no longer opened where the lookup
  of its path finds it to be none. The fault controller, the lane and
  the launch give the answers they gave.
- The custody census reads a marker through the opener (`marker_bytes`
  of `crates/kestrike-tools/src/hardware_host/custody.rs`). A FIFO at
  a marker's name, which a case that runs as the lane's user can leave
  there, held the census under no deadline. A sweep takes that census
  at its reservation (`reserve` of
  `crates/kestrike-tools/src/hardware_run/sweep.rs`) and the fault
  controller at its admission (`checked` of
  `crates/kestrike-tools/src/fis_controller/entry.rs`); a role that
  the lane runs by itself takes none. The FIFO now reads as
  a marker that cannot be read, which holds the host by the words it
  had, `<path> (unreadable)`. The boot identity and the records of the
  process table keep their plain open: a host's callers name them under
  the kernel's `/proc`.
- The census reads a marker within 1 MiB (`MARKER_BYTES` of that
  file), through the host module's bounded reader, and the sweep reads
  a dead supervisor's sentinel within a bound of its own, 32 KiB
  (`SENTINEL_BYTES` of
  `crates/kestrike-tools/src/hardware_host/marker.rs`). A case that runs
  as the lane's user can write a file of any length at either name,
  and both were read to their end while a sweep or the fault controller
  held the host's reservation. A longer marker reads as one that cannot
  be read and holds the host; a longer sentinel names no case, as an
  unreadable one does. The sentinel's bound stands below the marker's
  because the sweep writes the sentinel's `case` into the dead
  supervisor's marker twice, inside `custody` and as `case`, and the
  marker's line writes a byte outside the printable ASCII as an escape
  of up to six bytes: under one bound for both, a sentinel within it
  gave a marker past it, which the next census read as one that cannot
  be read, with no profile, role or episode in its line. The two copies
  of a `case` that fills 32 KiB take at most 384 KiB. The bound limits
  the sentinel's share of a marker and no other part of it: the custody
  sentence, the episode and the label that the sweep's caller hands in
  have no bound, and the case of a filled sentinel shows the most that
  one byte of a sentinel adds to a marker, not the longest marker. The
  marker's number is the lane's own for a listing of a case and stands
  far above the markers of the lane's own cases, which hold some
  hundreds of bytes and some twenty for each member of a group. No
  writer holds a record to it: the marker of a group of tens of
  thousands of processes passes it, is written all the same, and holds
  the host as one that
  cannot be read. Each bound is the most bytes its reader accepts, and
  the reader takes one byte more to decide.

The two cases of these bounds hold how much a read took, and not only
what its caller sees. A read to the file's end that turned the file
down by its length afterwards gave the census and the sweep the same
answers, and it is the cure that the bounds keep out. So each case
also reads a file of twice its bound and holds the bytes that reads
returned to its thread, by the kernel's count for a thread (`rchar` of
`/proc/thread-self/io`, through `returned_during` of
`crates/kestrike-tools/src/hardware_host/within_tests.rs`), to the
bound and one byte, with a page for the reads beside them. Reason: the
count holds the census and the sweep themselves at the cost of two
reads of a short record around the call. The census's opener and the
sentinel's open give a regular file alone, and the files of the cases
are finite and do not change under the read: a read to the end reaches
their end and returns, so a case that waits for the call alone shows
nothing of the read; a counting reader handed in would hold a helper
and neither caller. A kernel built without task I/O accounting keeps no
such count, and the cases fail there by name, as the two other case
files of the crate that read the count do.

This replaces, in the entry of 2026-12-30 in [Decisions](../DECISIONS.md)
that opens "The hardware lane's tools make four reads of a run's
files", the words "each open with `O_NONBLOCK` and ask the descriptor
what it opened": the judge's read of a receipt, the relay's open of a
transcript and the controller's scan of its case log go through the
one opener, and the observer's opens of its log keep their own, held to
the opener's rule by a case.
