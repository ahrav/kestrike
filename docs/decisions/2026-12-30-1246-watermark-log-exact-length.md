# 2026-12-30. One function holds the watermark log's file to an exact length, at four looks: an in-place raise's ahead of its slot writes and behind its sync, the reload's at the file it keeps, and the sweep's at the log it wrote back (`exact` in `crates/kestrike/src/storage/store/watermark.rs`).

The ruling on the one function, on the order and on the kind was made in
place of the repository's owner. This entry adds to the entry of
2026-12-15 in [Decisions](../DECISIONS.md) that opens "A file the soak
store overwrites in place stands under one name" and to the entry of
2026-12-28 in [Decisions](../DECISIONS.md) that opens "An in-place raise
of the watermark log refuses an open file of another length than its
table's"; each refusal of both stands. The raise looks at the name in
`Table::stands`, which then calls `exact`, where the entry of 2026-12-15
and the entry of 2026-12-22 in [Decisions](../DECISIONS.md) that opens
"A file that the soak store or a watermark log opens by name stands on
the mount of the directory that holds it" name `unshared` for the raise;
`unshared` keeps the reload's look ahead of its exchange and the soak
store's ahead of a slot write. The function takes the open file and a
length, and reads the file's link count and its length from one sample
of its metadata. A raise and a reload give it a header and their table's
slots in the written format. The sweep gives it the count of bytes it
wrote back, since it holds no table and the log beside a stage can be of
the older format. At each look the name comes ahead of the length, so a
file that lost its name answers `NotFound` whatever its length, also
where the sample itself counts no link. At every look a metadata read of
an open descriptor, of the log or of its directory, that fails as
`NotFound` answers kind `Other` under words that name the read, and one
that fails with another kind keeps its kind: it passes unchanged, except
in the look at the name, in `link_placed`, where the error gains words
that name the read and carries no error number, and in the sweep, which
puts each such error under words of its own and drops the number as
well: the kind `NotFound` states a lost name and no failed read. A
second link refuses the look ahead of a raise's write alone, as before.
Another length answers `InvalidData` that carries `Resized`, whose
text opens with `invalid data` and says which look met it: ahead of
the write, where the raise wrote nothing, or behind the sync. The
raise's two refusals, bare until this entry, keep their kind and gain
that cause. The bound on what a load reads, `LOAD_LIMIT`, is no exact
length and stays apart.

Reason: where no sync reported a failed writeback, a reload that returns
marks has made them durable, and a staged watermark that holds marks
leaves the directory only beside a log that loads. The reload read no
length of the file it keeps and the sweep read none behind its
write-back, so where another writer lengthened the log inside the call
and left a file that does not load, the reload returned marks that no
later load reads, and the sweep removed the stage beside a log that does
not load.

The invariants: every admitted client's watermark is one the log holds,
and a stage that holds marks is kept while the log beside it does not
load.

Two behaviours change. A client's open, and so a start of the zone
reconciler, answers `InvalidData` where the kept file's length differs
behind the reload's syncs: the start exits 4 with `invalid data: the
watermark file has another length than its table behind the sync`, where
it ran on until an in-place raise refused the file, or the next start
did where the file did not load. The sweep keeps and reports a stage
where the log's length differs behind its write-back's sync, as it keeps
one where the log's name changed. Its line says that the log does not
show the length that the sweep wrote back, and nothing of a load, since
a whole watermark of another length loads. A last name that goes between
a look at the name behind a sync and the function's sample answers
`NotFound` there as well, where a raise passed. A file whose bytes or
length another writer changes between the reload's read and its exchange
refuses nothing: by the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "A reload of the watermark log
publishes the log's file again", the reload replaces that file: one of
format 3 with a copy of the bytes it read and one of format 2 with the
marks it read, in format 3, as the entry of 2026-12-28 under "Failover
rollout" that opens "The store client's watermark log is written in
format 3" has it. The soak's open and the reconciler's still read the
refusal as a known state of the log. The line of a raise refused on the
length keeps its opening, `the watermark did not record: invalid data`,
and gains the cause's words.

Limits: each look is one look at the length alone, so bytes that change
at the same length pass it, and the next look or the next load judges
the file as a change behind this one leaves it. A look holds the file to
the length of its own call and reads no header, so it also refuses a
whole watermark of another length that another writer put into the file,
which a later load reads. A file that is changed and restored to its
length between two looks passes. A whole record and a seed read no
length of the file they publish, so the next in-place raise or the next
load meets a change there;
`a_file_lengthened_inside_a_whole_record_refuses_a_load_and_the_next_raise_in_place`
in `crates/kestrike/src/storage/store/watermark_tests.rs` pins this
limit. The log's model, `quint/marklog.qnt`, holds no length, no stage
and no sweep: the discrepancy is recorded here and left.
