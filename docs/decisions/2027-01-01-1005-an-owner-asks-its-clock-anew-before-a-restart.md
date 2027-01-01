# 2027-01-01. Under `clock=segment` an owner judges its own next start by a reader that opens the segment for the ask

The function `clocks` of `crates/kestrike-aws/src/bin/kestrike-owner/run/clock.rs`
gives the restart's judgment a `StartClock` with the paths, the settings, the
contract and the bound of 5 s of the program's own start. `Hosted::of` of
`crates/kestrike/src/host/plan.rs` takes it, or the lab clock under `fixture`.

Reason: the program kept one reader from its start and read it once for each
ask. Behind a restart of the clock daemon that reader answered
`UnorderedWriter` at the first ask and `NoWriterUpdate` at the retry, though the
new daemon had written ahead of both and could be admitted. Where the reader
holds a recorded writer, as on AArch64, the first ask found the old process gone
and dropped its handle, and at the retry the admission of the new process moved
the floor of trust past what it had written by then. The owner program makes this
ask for its planned roll at the tenure's bound. A refusal delays a sound owner's
roll: it asks again a view period later at the earliest, where an ask that waits
is taken up again 100 ms later. A deploy wave sends one retry and halts where
that one resumes as well; that road needs duties with a request key, and by
reading `Plan::serving` of `crates/kestrike/src/host/plan.rs` leaves the key
unset and neither start of the owner program sets it. The type for such an ask
stood in the tree, and no program built one.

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
The cases run over segment files and process stand-ins that they make. The check
has two limits of its own. It runs ahead of the drain and again on the turn of
the withdrawal, where a failure resumes the tenure. It shows that the clock
published a moment ago, and not that its daemon goes on: on x86-64 a snapshot
less than a second old still passes behind a stop of the daemon, and a stop
behind the last check is met by the next start alone, which takes its own reading
and refuses a load that needs the clock where it finds no trust. And the 5 s
count from each reader's opening, so where a check finds the segment's file or
the marker device replaced and opens a fresh reader, the bound begins anew. A
requested restart keeps its deadline from its receipt, and a roll that was
refused asks again by its view period.
