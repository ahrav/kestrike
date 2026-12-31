# 2026-12-30. Name the judged lane run in a row's receipt

The receipt of a row's run names the lane run that it judged: its `run` says
in `evidence` whether that run was `stored` or one from a `clean-tree`, and
holds in `lane_receipt_sha256` the SHA-256 of the lane's saved receipt.

This adds to the entry of 2026-12-15 in [Decisions](../DECISIONS.md) under
"What is committed" on the two statement ledgers, whose grader checks that two
live receipts have equal keys and come from distinct lane runs, one stored run
counting at most once: two receipts with one such digest count as one lane
run.

The digest is of the bytes that the judgment parsed (`imported` of
`crates/kestrike-tools/src/verify_receipts/command.rs`), for a stored run and
for a run from a clean tree alike, whose evidence goes with its scratch copy.
It is `null` where the judgment read no saved receipt, as behind a recipe that
a signal interrupted, and never left out. Reason: two judgments of one stored
run left two live receipts with equal keys, and nothing in them said that they
read one run.

The word and the digest stand under `run` and not in the `key`, which has no
member for the commit either and names it in the detail of a credited row and
of a surviving mutant alone: two runs of one row at one commit with one
outcome and detail hold equal keys, which the grader compares, and a digest of
the lane run there would part the two receipts that a credit needs.

What a caller sees: `run` has five members where it had three, and the form of
the `key` is unchanged.

Limits: lane receipts that are equal byte for byte give one digest and count
once; a saved receipt that is written again in another form, which the
judgment takes as the same receipt, has another digest, so two digests alone
are no proof of two lane runs; and no code of the tree compares a row's
receipts, so that count, and the refusal of a receipt of another commit, stay
the grader's.

The cases: `two_judgments_of_one_stored_lane_run_name_that_one_run` of
`crates/kestrike-tools/tests/verify_receipts_replay/row.rs` and
`a_receipt_holds_its_key_and_its_run_and_no_absolute_path` of
`row_receipt_tests.rs`.
