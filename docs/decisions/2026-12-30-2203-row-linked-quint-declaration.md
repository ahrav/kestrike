# 2026-12-30. End a row over a linked Quint declaration at exit 2

A row of every lane of `verify-receipts row`, over a catalog that names a
record of the Quint lane, ends at exit 2 where the judged commit holds that
lane's declaration as a link, by the words that the declaration is no regular
file of the judged commit.

This replaces what the entry of 2026-12-21 in [Decisions](../DECISIONS.md) on
the admission's one read of the Quint declaration says of a non-Quint `row`:
that it reaches that read and ends in the crash that names the link. The row
holds each file that its admission reads to a regular file of the judged
commit ahead of the admission (`row.rs`), whatever the row's lane, so the read
behind it meets no link; what that entry says of `credit`, which ends in the
crash, stands. Reason: the behavior is older than this entry and is the
stricter of the two, and the earlier sentence described a row that no run
reaches.

The case: the row of
`crates/kestrike-tools/tests/verify_receipts_replay/row.rs` over a commit that
holds the declaration as a link, with the same row over the regular file as
its control.
