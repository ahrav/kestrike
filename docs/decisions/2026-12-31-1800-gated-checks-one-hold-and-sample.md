# 2026-12-31. The two gated checks take their hold and their sample by one function, and three commands keep to what their cycle can account for

This file replaces in part two entries of [Decisions](../DECISIONS.md): the
entry of 2026-12-20 that opens "The cell's `check` takes its caller's publisher
of the check report, and the crash exercise's `check` alone hands one", and the
entry of 2026-12-15 that opens "Four ignored cases of `gated::crash` run one
cycle of a crash with device writes outstanding on the gated owner". Where this
file and one of them differ, this file holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`. The file says what
was decided and why. The code holds each rule with its order and its
exceptions, and `gated/guide.md` states the commands.

**One function for the hold and the sample.** Two commands wrap the cell's
check: the reading exercise's check (`gated/check.rs`) and the crash exercise's
check (`checking` of `gated/crash.rs`). Both take the hold of the state
directory and sample it by `sampled` of `gated/check.rs`, ahead of the cell's
check: the directory's descriptor, the last start's number and the digest of
that start's record, or none where no record reads. Both print by the cell's
`tagged`, which stays as it is. Reason: each kept the same sample in step with
the other by hand.

**What stays two.** The two commands differ on purpose in five places, and each
keeps its own rule there. Reason: a shared form of one of them would need an
option that one command alone sets.

- *The length of the hold.* The crash exercise's check holds its directory in
  every arm, to the end of its judgment. The reading exercise's check opens it
  in every arm, for the listing below, and keeps it to the end of its judgment
  only under an instant: with no instant and under the control arm it judges
  nothing behind the cell's check.
- *The rule of the digest.* The crash exercise's check takes two absent digests
  as equal: where no record read at the sample and none reads behind the cell's
  check, nothing is compared. The reading exercise's check asks a digest that
  stands and ties no reading without one.
- *What the seams note.* The crash exercise's `Tap` notes what the cell's check
  asked and was answered, which its rules judge. The reading exercise's
  `Witness` notes which directory and which start the cell's check judged.
- *The report and the exit.* The crash exercise's check captures the cell's
  report, keeps the ledger's lock to its one publication, and still judges
  behind an exit of 1 where the interrupted start was armed with `late`. The
  reading exercise's check lets the cell's check publish and lets every exit
  other than 0 pass, with two exceptions. For a cycle of the event `replace`
  under the event arm it captures the cell's report under the ledger's lock as
  well and publishes it behind its own rule (`gated/covered.rs`). And where its
  seams refuse the cycle from inside the cell's check, it exits 2 whatever that
  check returned.
- *The lines.* The crash exercise's check passes the cell's lines through
  whole where its rules add nothing. The reading exercise's check holds them to
  one `RESULT` and prints the format version as text.

One order of two reads moved in the crash exercise's check: it reads the digest
of the last start's record ahead of its look for a takeover's form at that
start, where it read it behind. Both are reads, and the digest's read ends no
check.

**The reading exercise's check refuses a crash exercise's cycle.** Where the
state directory holds `cell-armed.<ordinal>`, `cell-instant.<ordinal>`,
`cell-reuse.<ordinal>`, `cell-ask.<ordinal>`, `cell-missed.<ordinal>` or
`cell-second-fill.<ordinal>`, it exits 2 and names
`gated::crash::check`; a listing of those records that does not read ends it
with 2 as well. It lists them twice. The first look runs ahead of the cell's
check, through the directory that the reading exercise's check opens itself,
so ahead of the ledger's open. The second runs from inside the cell's check,
in the directory that this check holds, behind the ledger's open and ahead of
its first request: it ends a check whose first look opened no directory. A
word that the check refuses ends it ahead of both looks with that word's own
refusal, which names no record. The two looks rest on one command of a cycle
running at a time, as the controller runs them: a record that a second command
writes behind the last look is not seen. The ask counts because a crash exercise's
command alone writes it, and a start that was cut ahead of its owner's answer
leaves the ask alone. The claim of a second fill counts because the crash
exercise's `fill` of a successor alone lodges it, ahead of its first act, and
a fill that was cut there leaves the claim alone. The record of the missed keys
is the crash exercise's `check`'s own. Reason: its rules know no miss that a recovery owes, so its
pass over such a cycle states nothing of that recovery, and it could print one
over a lost object. That no such record stands shows nothing of a cycle: an
exercise leaves these records only as far as it ran. The entry of 2026-12-20
said that the reading's check stands outside the report rule as it was; that
holds for the cycles it judges, and it judges none that holds such a record.

**A stop uses the directory that its command admitted.** `stop` of the EBS kind
and the crash exercise's `kill` read their base once, at their start, and use
it throughout. `ebs_stop` takes that base from its caller and resolves no path,
and the release factory of `kill` holds no second read. Reason: a second
resolution of the configured path behind the hold refused a path that another
entry had taken, and the command then exited 2 ahead of its signal, with the
unit left running and the device bound. The other kinds' stops keep their
policy.

**A fill is not retried.** The entry of 2026-12-15 states the refusal for the
crash exercise's `fill`. The cell's standing fill refuses the same cycle with
the same words and exit 2, and sends no act of the pattern: ahead of its
connection, and once more under the ledger's lock for a record that another
fill wrote meanwhile. Where the ledger already holds an act, the standing
fill's refusal of that ledger stands first and keeps its words; the crash
exercise's second `fill`, of a successor, refuses an empty ledger in its own
words, that the ledger holds no act of the first pattern, ahead of its look at
the pattern record. The rule holds
for each kind of cell cycle and behind a generation change, whichever fill
wrote the record. The second pattern of a returned host alone is sent over a
standing record. Reason: where the pattern record stands over a ledger with no
act, an earlier fill connected, and the ledger cannot say whether the owner
acknowledged an act of it; a second fill would leave the owner's count one
above the ledger's rows, and the count of owed acts false. What it costs: a
cycle whose first fill was cut ahead of its first row ends there and is made
again.
