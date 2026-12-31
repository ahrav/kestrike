# 2026-12-31. Run the joined form of the takeover behind a kill and the provider's own detach

`KESTRIKE_CELL_TAKEOVER=joined` is the fourth form of the gated takeover: the
first host's owner is killed at a held instant with a device write
outstanding, the provider detaches that host, and the second host takes the
volume over. Files are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`; the guide
`gated/guide.md` states a cycle act by act, its judge files, what it shows and
its limit.

The mark is the provider's detach behind the `kill`, by a ruling of 31
December 2026. The start on the second host gets the provider's own readings,
so its record states the played mark and no member `detach`, and
`Form::made` is false for the word. The guards, the record sentences and the
rule on an armed start behind a detach keep for `foreign` and `refused`.
Reason: a killed owner serves nothing at a later fence, so a made mark would
state a former that served up to it. The price is that the detach stands ahead
of the preempt: a cycle shows no write that the preempt aborted.

The caller lays the killed start's records into the second host's state
directory under their own names, beside the copied store. Reason: that
directory then reads as one cell whose start was interrupted, so `reuse` and
`check` of the outstanding-writes cases judge the two hosts by the rules that
stand. A second place for the former's records would need a second reader of
each.

`gated/crash.rs` changes in two places for the form. The record of a `reuse`
whose pass ended on an error states `cut`, in every form, and a pass of
`joined` asks for one that ended whole: an empty tally would else stand as a
reading of the second host. And in this form alone a missed fill is told ahead
of a recorded range that no refill covered, as behind `late`: where every key
missed, no key is refilled, and the loss of all fills would read as no result.
The check of the form also takes no event, and refuses a directory with no
ledger, in whose place the standing check would make an empty one.

`witnessed` of `gated/takeover/joined.rs` is the one reader of the former's
hold. The second host's start asks it ahead of its launch and holds the word
for the former's session to it, and `successor` and
`check` ask it again. Reason: a takeover with no record of the hold is one of
no form, and it would spend the cycle's one preempt.

The form takes the two instants that hold a device write. The crash exercise's
`check` gives no result behind an instant of the capture pass, and a point
leaves no record of the owner's hold. It asks no `pending`, `overwrite` or
`readback`: a former that is parked at its hold runs no stream, so the named
extents hold nothing of it.

This narrows, in the entry of 2026-12-30 in [Decisions](../DECISIONS.md) on a
start of the second host armed `foreign` or `refused`, two clauses: that no
command runs a takeover from a former that ended at a held instant, and that an
armed start never stands behind a detach of the former. Both keep for those two
words.
