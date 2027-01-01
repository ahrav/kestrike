# 2027-01-01. The row judge serves the lane `search-nightly`

`verify-receipts row` judges a row whose judge names the job `search-nightly`
by a second value of the arm that serves `long-run`, and `admit` reads a row's
link to a record of it. Without it no row could rest on the 22 records that the
catalog holds for this lane, among them the fleet's scheduled roots past the
ones that the `workspace` job runs.

[The decision on the lane `long-run`](2026-12-31-1300-row-judge-long-run.md)
holds for this lane too, but for its refusals of two names: no test of this
lane starts a tool that the lane's script puts in place. The steps stand in
`crates/kestrike-tools/src/verify_receipts/row_search_nightly.rs`, and the case
that holds the recipe to the hosted job reads both jobs.

- **Fewer roots than the lane declares credit nothing.** The lane's row
  `fleet-scheduled-roots` lists each root as one of its `members`, and the judge
  of the lane's selection refuses a run that holds a member in no line or in
  two. The arm asks for no root itself: a plan states none, and a second list
  would be a second owner of them.
- **A mutant run judges no member line.** It reruns the record's test with each
  root the test names. Many records of the lane name one test, the one of the
  repair and host scenarios, and a rerun for any of them costs that whole test.

What a caller sees: a receipt of a `search-nightly` lane now binds the digest of
`commit.txt`, as that of `long-run` does, with the same three effects on a
receipt saved ahead of this change, on evidence with no such file and on
evidence of another commit.
