# 2026-12-31. Say in a row's receipt that no lane run was judged

The receipt of a row's run says `none` in `evidence`, and so does its report,
where a signal ended the run in its plan, ahead of the judgment of a lane run.

This adds a third word to the entry [Name the judged lane run in a row's
receipt](2026-12-30-1503-row-receipt-lane-run.md), under which `evidence` is
`stored` or `clean-tree`.

Reason: a row of exact tests reads where its target stands ahead of that
judgment. A signal there left a receipt of an incomplete run that named the
source of a lane run which the command had not read.

What a caller sees: such a receipt is still an `incomplete` one, with `null`
in `lane_receipt_sha256`. A run whose own lane a signal stopped says
`clean-tree`, since that lane run was started and gave no receipt.

The case: the row "a signal while the copy that reads an exact test's target
is added" of `crates/kestrike-tools/tests/verify_receipts_replay/row.rs`.
