# 2026-12-31. The two gated checks take their hold and their sample by one function, and three commands keep to what their cycle can account for

This file replaces in part two entries of [Decisions](../DECISIONS.md): the
entry of 2026-12-20 that opens "The cell's `check` takes its caller's publisher
of the check report, and the crash exercise's `check` alone hands one", and the
entry of 2026-12-15 that opens "Four ignored cases of `gated::crash` run one
cycle of a crash with device writes outstanding on the gated owner". Where this
file and one of them differ, this file holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`, and `gated/guide.md`
there states each command.

**One function for the hold and the sample.** Two commands wrap the cell's
check: the reading exercise's check (`gated/check.rs`) and the crash exercise's
check (`checking` of `gated/crash.rs`). Both take the hold of the state
directory and sample it by `sampled` of `gated/check.rs`: the directory's
descriptor, the last start's number and the digest of that start's record, or
none where no record reads. Both make that sample ahead of the cell's check and
read through the held descriptor behind it. Both print by the cell's `tagged`,
which stays as it is.

**What stays two, and why.** The two commands differ on purpose in five places,
and a shared form of one of them would need an option that one command alone
sets.

- *The length of the hold.* The crash exercise's check holds its directory in
  every arm, to the end of its judgment. The reading exercise's check opens it
  in every arm, for the listing below, and keeps it to the end of its judgment
  only under an instant: with no instant and under the control arm it judges
  nothing behind the cell's check.
- *The rule of the digest.* The crash exercise's check takes two absent digests
  as equal: where no record read at the sample and none reads behind the cell's
  check, nothing is compared. The reading exercise's check asks a digest that
  stands and ties no reading without one.
- *What the seams note.* The crash exercise's `Tap` notes the requests and
  their replies, which its rules judge. The reading exercise's `Witness` notes
  which directory and which start the cell's check judged.
- *The report and the exit.* The crash exercise's check captures the cell's
  report, keeps the ledger's lock to its one publication, and still judges
  behind an exit of 1 where the interrupted start was armed with `late`. The
  reading exercise's check lets the cell's check publish and lets every exit
  other than 0 pass.
- *The lines.* The crash exercise's check passes the cell's lines through
  whole where its rules add nothing. The reading exercise's check holds them to
  one `RESULT` and prints the format version as text.

One order of two reads moved in the crash exercise's check: it reads the digest
of the last start's record ahead of its look for a takeover's form at that
start, where it read it behind. Both are reads, the digest's read ends no
check, and no exit, line, record or byte of a report changes.

**The reading exercise's check refuses a crash exercise's cycle.** Its rules
know no miss that a recovery owes, so its pass over such a cycle states nothing
of that recovery. Where the state directory holds `cell-armed.<ordinal>`,
`cell-instant.<ordinal>` or `cell-reuse.<ordinal>`, it exits 2 ahead of the
cell's check and names `gated::crash::check`; a listing that does not read ends
it with 2 as well. That no such record stands shows nothing of a cycle. The
entry of 2026-12-20 said that the reading's check stands outside the report
rule as it was; that holds for the cycles it judges, and it judges none of a
crash exercise.

**A stop uses the directory that its command admitted.** `stop` of the EBS kind
and the crash exercise's `kill` read their base once, at their start, and use
it throughout. `ebs_stop` takes that base from its caller and resolves no path,
and the release factory of `kill` holds no second read. A state path that
another entry takes behind the hold ends neither command ahead of its signal.
The other kinds' stops keep their policy.

**A fill is not retried.** The entry of 2026-12-15 states the refusal for the
crash exercise's `fill`. The cell's standing fill refuses the same cycle with
the same words and exit 2: ahead of its connection, and once more under the
ledger's lock for a record that another fill wrote meanwhile. The rule holds
for each kind of cell cycle and behind a generation change, whichever fill
wrote the record. The second pattern of a returned host alone is sent over a
standing record.

Reason: a crash cycle that the wrong command judged could print a pass over a
lost object, a stop could leave a killed cycle's device bound, and a retried
fill could make a count of owed acts false. The two wrappers kept the same
sample in step by hand.
