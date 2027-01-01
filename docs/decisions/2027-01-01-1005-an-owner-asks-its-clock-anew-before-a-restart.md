# 2027-01-01. Under `clock=segment` an owner judges its own next start by a reader that opens the segment for the ask

The function `clocks` of `crates/kestrike-aws/src/bin/kestrike-owner/run/clock.rs`
gives the restart's judgment a `StartClock` with the paths, the settings, the
contract and the bound of 5 s of the program's own start. `Hosted::of` of
`crates/kestrike/src/host/plan.rs` takes it, or the lab clock under `fixture`.

Reason: the program kept one reader from its start and read it once for each
ask. Behind a restart of the clock daemon that reader answered
`UnorderedWriter` at the first ask and `NoWriterUpdate` at the retry, though the
new daemon was admitted and had written ahead of both. A deploy wave sends one
retry and halts where that one resumes as well, so a sound owner could halt a
release. The type for such an ask stood in the tree, and no program built one.

What changes for an owner: a first ask whose reading is not yet trusted waits for
the daemon's next write, and the duties check again 100 ms later, where the kept
reader answered at once. A daemon that stays away ends the ask in a refusal, at
once where the segment does not open and about one second later where nobody
writes it. Under `fixture` nothing changes.

This replaces, in the entry of 2026-12-29 in [the decisions](../DECISIONS.md) on
the key `clock`, four statements on the restart's reader: that under `segment` it
is a second `SegmentV2` reader, that it holds its descriptors of the segment and
of the marker device while the attachment's reader waits, that it takes one
reading and never waits, and that the start takes one reading from it and lets it
go. The rest of that entry stands.

Limit: no run beside a real daemon and no deploy wave stands behind this entry.
The cases run over segment files and process stand-ins that they make.
