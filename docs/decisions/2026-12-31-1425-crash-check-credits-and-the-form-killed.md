# 2026-12-31. Hold the crash check's credits to the ledger, and let the first `reuse` state the form `killed`

This file replaces in part two entries of [Decisions](../DECISIONS.md): the
entry of 2026-12-15 that opens "Four ignored cases of `gated::crash` run one
cycle of a crash with device writes outstanding on the gated owner", and the
entry of 2026-12-16 that opens "Two ignored cases of `gated::late_completion`,
`settle` and `quiet`, run with the gated `start`'s instant `late`". Where this
file and one of them differ, this file holds. The code is
`gated/crash.rs` under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`, and `gated/guide.md`
there states each command.

**The crash check.** A reuse record's coverage counts only behind the refill
of a key that the record credits: a ledger fill of the key at the version of
its fill ahead of it, under the session of the record's own start. Where one
credited key holds two such rows, no key of the record counts, also one with a
single row. The rows of the judging check's own refills are left out. With
no such row the coverage counts as 0. A record that states every range covered
needs the row of each credited key, and a part of the ranges stands behind one
row. The credited keys are the exact hits whose refill the record counts as
acknowledged, or each exact hit where it counts none. The cycle is then no
result (`covers 0 of the N ranges`) where no failure stands ahead, and the
report's `covered` is that count.

The rule rests on one `reuse` and one `check` behind one start. A second
`reuse` whose refilled keys differ from the first one's is not told, and
neither is a second `check` behind one that refilled a key: that check's row
then reads as the pass's.

A reuse record is held to the filled keys of the ledger's rows up to the
session of its own start. A record that the whole ledger admits and those rows
refuse lists a key that a later start filled first. Where it names a hit with
other bytes, or a miss that a later check carries, its judgment would read it:
the cycle is no result, with no pass and no `check:1`. A record that names
neither is passed over as before.

A session one row below its record's acknowledged acts, where the act that the
ledger lacks is an invalidation, is no result where no miss fails. A miss of an
owed fill still fails the cycle, with the invalidation's key excused. This
holds for a hold's record that names no act in flight and for an answer to an
ask, also one that names that invalidation in flight. A session one row short
of a fill is admitted as before.

A miss that an earlier recovery's reuse recorded is read only where that
recovery's ready record reads back confirmed and names the digest of the judged
cycle's workload. A pending record does not serve. Else the cycle is no
result.

Reason: `reuse` asks for the coverage only behind an acknowledged refill, whose
row it has appended by then, so a credit with no row is one that no pass
obtained. A pass reads only keys that were filled when it ran. An acknowledged
invalidation binds a recovery and left no row for the rule on a hit to read, so
a recovery that served the covered version passed.

**The form `killed`.** That cycle runs no `settle`. The first tenure's `reuse`
states the form where `KESTRIKE_CELL_SETTLE` reads `killed`, its start was
armed with `late` and stands behind no interrupted start. It publishes an ask
ahead of each refill and reads the answer behind the refill's reply. The
record that it takes is the first answer to an ask of the pass's own, under
its session and inside the limit, that names a payload write or a metadata
command outstanding. That record holds the counts of `late` and names no
range: one that lacks the counts or names a range ends the pass with no record
taken. It prints `ASKED` and `INSTANT late`, asks no more and goes on
refilling. It writes `cell-settle.<ordinal>` behind its reuse record, where
that record was published, and only where a call of that pass ended with an
error of the channel: a channel that ended or broke, and a passed limit is
none. The kill leaves such an error, which does not show that the kill was its
cause. It then exits 0. The settle record states the form, the ask's number
and the SHA-256 of the taken record, and `check` holds the record that it
reads to both. A pass that ends at a hit with other bytes ahead of its
take writes no settle record and exits 0, and `check` prints `check:1`. Any
other pass that ended whole, at a call's limit or with no record taken writes
no settle record and exits 1, and `check` reads no result. A reuse record that
cannot be published leaves no settle record. A text of `KESTRIKE_CELL_SETTLE`
that is neither of the two words ends `reuse` with exit 2 ahead of its
connection.

Two steps of that cycle stand outside the command: the cell holds that `reuse`
at the line `INSTANT late` while `kill` runs, and the host reboots between that
`kill` and the second `start`. No rule of `check` shows either. The command
`settle` given the word `killed` can write the same form with no failed call
behind it.

Reason: `reuse` returns behind its last reply, so a later command's ask names
no write outstanding. The first cycle of the form on a device read no result
for that.

**The late judge.** A key that the last start's reuse record credits and that
the standing check's first read missed fails the cycle with
`check:missed-fill`, and the report names it under `missed_refilled`, only
where the ledger holds the row of its refill. With no such row the miss charges
nobody. Such a key fails the cycle whether or not the interrupted session owes
it. The rule
rests on the tenure's size, as the rule on an owed fill does. The cycle is no
result where the last `reuse` counts more refills acknowledged than the ledger
holds fills of its credited keys under the judged start's session: the count
is of distinct credited keys with such a fill, not of rows. A record
that names a key as unanswered or unacknowledged outside its one read of that
key is refused. Behind a refused open of the last start, `check` holds the hits
of a finished scan to the two rules on a hit's bytes: `check:1` for other
bytes, `check:2` for a hit at an invalidated version, with the keys in `other`
and `invalidated`. A lone exercise reads a hit at a version that a later fill
replaced as `check:1`, the same as other bytes; beside a peer that rule on a
replaced version does not run. With no failing hit the result keeps the
standing check's own reason, `check:open`. Where the record that says whether
the cycle is one behind
`late` is refused, it holds them to neither rule and says so once.

**Three places for a planned handoff.** The gated owner asks `gated/handoff/`
at three places of a tenure whether a planned handoff runs on it: where its
duties are built, in each serving turn and where its serving closes. Each
answer is the one for an owner without a handoff, and no command arms one.

Reason: `gated/owner.rs` is one of the files that judge a device run, and a
recorded run counts only while those files keep their bytes. With the places in
the tree, the change that brings the handoff leaves `gated/owner.rs` as it is,
and the runs made before that change keep counting. If that change does not
land, `gated/handoff/` and its four calls are removed.

What a reader sees: a cycle that passed on a coverage or a refill count with no
row, or with an acknowledged invalidation that left no row, now prints no
`RESULT`. Both counts are lower bounds and name no extent. In the form
`killed` the owner's record is the one taken at the ask that the settle record
names, and a later call of the pass that took the record ended with an error of
the channel; no record shows that the counted write was still outstanding at
the signal. The cases of the
first tenure's `reuse` run over a scripted connection, so that pass meets an
owner first on a device.
