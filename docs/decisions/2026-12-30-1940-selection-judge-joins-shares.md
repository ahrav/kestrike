# 2026-12-30. The selection judge takes a run in shares as one whole run

`select-tests run --cfg ordinary --shares TARGET=N` judges a run that
made N calls of one test target, each of one share of its tests, as
one whole run; a run without the word is judged as before. This adds
to the entry of 2026-12-27 in [Decisions](../DECISIONS.md) that opens
"The judge of a test run under `--outcomes` refuses two programs of one
target", which says that the judge refuses a target with two summary
lines: under the word, TARGET has one summary line for each share.

The rule of a share. A test's share is the last byte of the
SHA-256 of its name's UTF-8 bytes, modulo N (`share_of` of
`crates/kestrike-tools/src/selector/judges.rs`), as the Quint lane
places a case in one of its two shards. N is 2 to 256, the most shares
one byte can fill, and TARGET is a target with a `Running` line, so no
`doc:` target. The call at place S of the run's text, counted from 0,
names each listed test of the share S by its exact ID, the ignored
ones among them.

The join. `join_shares` of that file stands ahead of the run judge and
refuses the run as an execution mismatch, in this order: for another
count of summary lines than N, none among them; for two programs of
the target, by the paths in all its `Running` lines, where a line that
opens as one and names no target counts by its text; for a share whose
text does not open at one `Running` line of its own, and for such
a line behind the last share; for a runnable test with no outcome,
named with its share; for a test with two outcomes, named with the
share of each; for an outcome in a share that the test is not of,
and for an ignored test with no outcome, each named with the share;
for a summary line whose count of passed, failed or ignored tests
differs from its share's outcomes, or whose filtered count differs from
the listed tests outside the share; and for a share with no test. The
run judge then takes one summary of the target, with the sums of the
counts and no test filtered out, so the report is that of one whole
run and a failed test is refused by the run judge's own reason.

The word is an argument fault under `listing`, under another cfg, with
another count or target than those above, and beside `--outcomes`,
whose records name a program and no share. A target that the listing
lacks is exit 2 behind the report where the listing check ahead of the
join passed without it; that check refuses the lack of a target that
the inventory requires of the run, as a whole run requires `tools`,
exit 1. `judged` takes the word as it takes every option of `run`.

Reason: the integration test program `tools` of the tools crate bounds
each whole run of the workspace suite, and the judge took one summary
line a target, so the program's tests could not run as several calls
side by side. The run judge alone, given the sums, would refuse a
lost, a repeated and an unlisted test as well, by a count or by its
name. What the join alone holds is the count of the calls, their one
program, the text of each, each test's place, each summary line's own
counts and the empty share. A refusal that concerns one test names it,
and one that concerns one share names the share.

Limits. The judge compares paths and no build: two builds that stood
at one path one after the other, or that two checkouts print as one
relative path, read as one program, so the caller runs the N calls on
one build. `--exit` stays one status, which the caller gives as 0 only
where every call of the run ended 0; a second `--exit`, or a second
`--shares`, is an argument fault under the word. The names come from
the text's lines, as in every run without `--outcomes`, so a case
that writes to the program's streams can break or forge a line. The
`workspace` lane passes `--outcomes`, and `verify-receipts` judges
that lane's evidence again with the lane's words, so the lane cannot
take the word as it stands. No caller passes the word at this change.
