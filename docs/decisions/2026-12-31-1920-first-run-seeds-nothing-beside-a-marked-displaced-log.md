# 2026-12-31. A first run of the soak store seeds no watermark beside a log at the displaced name that holds marks

`first_run` of `crates/kestrike/src/soak/store.rs` seeds an empty
watermark where every shard record of the open is absent and the
watermark's name links nothing. Ahead of that seed it now looks the
watermark's displaced name, `watermark.displaced`, up in the held store
directory (`seedable`). It seeds where the name links nothing, and where
`FileLog::clears` passes the entry against an empty watermark: the entry is
a file of the log's user alone with mode 0600 and one link that decodes as
a log with no mark, which the reload over the seeded watermark removes.
Over any other entry the open refuses with nothing written, and its line
reads

`soak store: the watermark is absent while its displaced name "watermark.displaced" holds an entry that is not shown to be a log with no mark, so nothing was seeded: keep that file as it stands and start no owner over the store; restore the soak store that last attached this volume, or bind a replacement volume into a new state directory`.

Reason: a log that holds marks is written by a client that observed
records, so a store with such a log at the displaced name and no watermark
is a store that ran and lost its watermark's name. The first run seeded an
empty watermark beside the log. The reload of the same open then refused
over the entry with the record writer's line, which tells the operator to
move the entry aside once the record is shown to hold what its owner last
wrote, and the record it named was the watermark that open had just
seeded. An operator who followed the line moved the store's only marks
out, and the next open ran as a first run over a volume that had been
attached.

What a caller sees: over such a store the session's open, and each open
of the shared store of the test, measure and lab builds, the gated
client's among them, return the line above, where they returned the
record writer's refusal with the store's step behind it, and the store
directory holds no `watermark` behind them. The refusal is one of the store's own records
(`Unopened::Records`), as a shard record without its watermark is. A look
at the displaced name that fails otherwise than by finding nothing, and a
failed lookup of the log's user, end the open with
`soak watermark: the displaced name "watermark.displaced" cannot be judged ahead of a first run's seed, and nothing was seeded: <error>`.
An open beside a log with no mark at the displaced name is a first run as
before: the seed writes the watermark and the reload removes the entry.

Limits: the look and the seed are separate calls, so an entry that takes
the displaced name between them is met by the reload, which refuses over
it by name as before. The case
`a_first_run_seeds_no_watermark_beside_a_log_at_the_displaced_name_that_holds_marks`
of `crates/kestrike/src/soak/store_tests.rs` holds the refusal over the
committed format 3 file and the first run beside a log with no mark; no
case covers an open of the shared store or a look that fails.
