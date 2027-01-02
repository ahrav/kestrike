# 2027-01-02. One clause of line 53 of the rule file of `io2-served` says what the raw volume's case does; ten conditions stand beside it

One clause of line 53 of
`verification/measurement/targets/value-rules-io2-served.md` was untrue
of `main`. It is written anew, in the exact words that three judges
allowed, and the row of `workload-io2-served.json` that names the rule
file takes the file's new SHA-256. Every other byte of the rule file
stays as it was, lines 3 and 99 among them.

The clause said that the raw volume's case reads no counter of an
exceeded limit around a rate part. Since commit `b69dcc58a363` the case
reads the volume's statistics page at the open and at the close of each
rate part, at lines 1876 and 1887 of
`crates/kestrike/src/storage/device/spdk/hardware_tests/raw_volume.rs`
at this change, as line 99 of the rule file asks. Line 3 makes no seal
where a program and a sentence of the file differ. So this clause turned
down the program that line 99 asks for. It did not turn down a program
with no such reading, which line 99 turns down and still does.

The clause now reads:

> The record names each reading it used with its span and says which
> counter it could not read. At the tip the raw volume's case took none
> of those readings around a rate part. A raw-pair run of record is built
> at a head that holds the page writer and reader specified below, and
> each completed part of it has an opening and a closing result, a page
> or its explicit failure line. A missing or unusable pair gives no
> attribution.

One judgment changes: the seal's comparison of the program with this
clause.

The judges asked for one look ahead of the change: whether the kind has
a seal, and whether a ceiling run of it was ordered or made. By line 144
a seal of the kind holds the workload with no target row, so the empty
`"targets": []` of
`verification/measurement/targets/targets-io2-served.json` answers
neither. Both were looked for by themselves on 2 January 2027, at `main`
at `301db6375a4549f090132aa22262308ac050101a` and at the commit ahead of
the last one of this change. No file below `verification/` that names the
kind holds a seal. The records of the measurement hold no cell of the
kind, no record of a run or of a seal of it, and no ceiling run of it
that was sent, started or ended.

The judges' conditions bind with the clause. Each is a rule:

1. The veto that falls is the one on the volume's statistics page read
   around each part, as line 99 has it. A run of record whose case takes
   any further reading of an exceeded limit inside the case, of the host
   or of the volume, is held until a ruling of its own.
2. Both results of a part stand in the samples that the measuring
   program wrote, for every required volume part, `open` and the parts
   at depth one among them. A member that the reader made in a derived
   record is no result. Neither is the pair of a whole case, nor the
   pair of a neighbouring part.
3. A reading asked inside a timed span is no opening result and no
   closing result.
4. "At the tip" speaks of the one commit that line 3 names. It is no
   rule that a later case takes none of those readings.
5. "Missing or unusable" takes nothing from the words "missing, stale
   or unequal" of line 99. A return at exactly one second is late. A
   failure line shows a failure; it shows no zero and no limit.
6. The build and its receipts of line 39 and the identities of line 144
   show the writer and the reader. No exit status, header or form label
   shows them.
7. A completed part excuses no part that is missing or cut. Lines 100,
   102, 118, 144 and 155 hold as they stand.
8. The clause holds for runs that begin behind this change. No older
   record is read anew by it.
9. The change lifts no hold, orders no run and makes no seal. A seal of
   the kind, a change to line 3 or to line 99, or an attribution from a
   part with no usable pair opens this decision again.
10. The look above is made once more at the commit that is to land, by
    someone who did not write the change, and the change lands only
    where it reads no seal and no ceiling run. Where either is not
    known, the change does not land. A ceiling run over older bytes of
    the rule file is void by line 144.

The line numbers of the rule file are those of this change.

Reason: the rule file is read by its words, and by line 3 a sentence
that differs from the program stops the seal. The former clause stopped
it for the readings that line 99 requires.

Three judges, each of another maker than the author's, allowed the words
on 2 January 2027, three of three, each with conditions. The ten rules
above are those conditions.
