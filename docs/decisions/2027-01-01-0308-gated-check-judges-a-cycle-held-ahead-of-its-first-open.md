# 2027-01-01. The gated check judges a cycle whose first entered tenure was held ahead of its open, with no pattern record

Paths are under `crates/kestrike/src/storage/device/spdk/hardware_tests/`. This file says what was decided and
why. The code of `cell/commands.rs`, `cell/pattern.rs`, `gated/check.rs` and `gated/covered.rs` holds each case,
`cell/exercise.rs` holds the usage text and `gated/guide.md` the operator's account.

**What was wrong.** Two of the eight states a gated cycle of the network-disk kind can name, `activation-write`
and `root-slot-write`, hold a write that the owner issues ahead of its open. The held start leaves a tenure
record and no open record, so no `fill` can run in it: `fill` connects only behind the open record of the last
start and writes the pattern record behind that connection. The cycle's second `start` reopens the disk, and
`check` follows it with no `fill` between the two. The cell's check refused a warm or cold open with no
pattern record as a usage error, with status 2, but for a check that was given the takeover boundary's
record, and the gated check passes each status other than 0 through.
Such a cycle ended at status 2 with no `RESULT` line, whether the cache had reopened rightly or wrongly.

**The gated check gives the result, and the cell's own check keeps its refusal.** `gated::commands::check`
hands the cell's check a witness, and the cell's check admits a missing pattern record behind a warm or cold
open only on that witness. The case `cell::commands::check` hands none and refuses as before: behind a gated
owner's open record it reads no instant's word and no record of a hold, so it has nothing to tell this cycle
from one whose `fill` was left out. A check that is given the takeover boundary's record is outside this
decision: it judges a successor by the former owner's ledger, with no pattern record, as before.

**The evidence.** The missing pattern record is admitted only where each of these holds, and every other
cycle that reached the refusal ends with status 2:

- the check runs under no event. The rules of the four events read a generation from the ledger's rows or a
  peer's ledger, and a cycle with no row gives them nothing to read;
- the instant the gated check judges by is `activation-write` or `root-slot-write`;
- the cell's check holds the state directory that the gated check holds, by its device and inode, and judges
  the start that stood last there ahead of it, by its ordinal and the digest of its record. The gated check
  reads each record below through the descriptor it holds;
- the cycle's `cell-writes` replays for the judged start as the gated check admits it for the reading: it is
  of this run and cycle and of that instant, each of its lines that states a range lies inside the bytes of
  the exercise, its header states the start that wrote it by the digest of that start's own record, that
  start is the cycle's first tenure, and no start between it and the judged one entered a tenure;
- `cell-trip` stands as the gated check takes it: its publish is confirmed, it is of the tenure the writes
  record's header states, and it states the hold that the writes record's last line states;
- the held start left no open record;
- no endings record of the judged start stands. An owner that records its endings makes that record at the
  first fill or invalidation its tenure ends, so an entry at its name states an act;
- the ledger holds no row, or no ledger stands;
- no pattern record stands once the check holds the ledger's lock.

Together these say that the judged open is the cycle's first, so no `fill` connected ahead of it, and that
none has left a row or a recorded ending behind it. They do not show that no `fill` was sent behind that
open. The cycle's steps send none, and the check consults what one sent against them can leave: the pattern
record it publishes, a row of the ledger, the judged start's endings record, where the owner records one,
and a hit. They tie the hold and the empty history to the cycle's first entered tenure by the digest of its
start record, which a start of another cycle that drew the same ordinal does not share.

**The judgment.** The cycle is judged by the cell's rules as they stand, over a ledger with no row, with one
difference: the cycle is judged by the pattern with no act, so rule 1 credits none. Where rule 1 credits a
hit of an act that the ledger lacks, it is the pattern's first such act, whose row a cut `fill` may have
lost, and this pattern has none: a hit of any key reads `check:1`. The judged open is rule 3's as it stands:
with no clean stop and no owner file, a cold open passes
only where the restart's record states that the store named no checkpoint, a warm open passes, and a warm
open that the clock emptied keeps its refill checks. One exit of every check stands ahead of that judgment:
behind a warm open whose load omitted entries under a trusted reading the check exits 1 with no result. The
check sends no fill and writes no pattern record. Behind the cell's status 0 the
gated check judges the reading and the held unit as it does in every cycle under an instant.

Reason: a `fill` between the second `start` and the `check` would supply the pattern record and would also
write new entries ahead of the judgment, so the check would no longer judge what the interruption left. A hit
in a cycle whose steps sent no fill reads `check:1`: no act of the pattern that the check judges by accounts
for it. A check that admitted a
missing pattern record without the hold's records would give a passing result to a cycle whose `fill` was
never run.

**One read of the ledger, under its lock.** Behind the witness the check reads the end record of the judged
start, as every check does ahead of the ledger: an owner that has ended exits 1 whatever the ledger holds.
It then reads the ledger once, under the ledger's lock, with the read that writes nothing, and judges over
the book of that read. A ledger that holds a row, that ends in an unterminated row, that does not read or
that another command holds is a refusal with status 2 that leaves the file as it stood. Where the read found
no ledger the check creates it with no row, and a name that another command took behind the read is a
refusal with status 2. Under the lock the check confirms that no pattern record stands, and one that stands
is a refusal with status 2. A repeat of the check finds the header that a check made and writes nothing to
the ledger. No line of this check appends: a check refills only a key whose last ledger row is a fill.

Reason: a check that read the ledger for a row with no lock and then opened its name again could judge
over another command's ledger, and that second open, made for writing, cut the unterminated row of a `fill`
that ended behind its first acknowledgment. A `fill` publishes the pattern record under the ledger's lock
ahead of its first act, so under that lock the record's absence is final.

**Where the rule stands.** The pattern of such a cycle yields no act, so the rule that credits an unwritten
act, and the reader that holds the ledger's rows to the pattern's acts, each see a cycle that sent nothing:
rule 1 stays the one judge of a hit. The witness reaches the cell's check through the seam that a caller with
rules of its own already hands it. The gated module, which owns the writes record, the trip record and the
endings record, reads the evidence through the one descriptor it holds of the state directory, and gives no
witness for a directory or a start that it does not hold: a path that names another directory behind its
hold gets no ledger and no report made in it on this witness.

**What this does not give.**

- No run on a device stands behind this decision. Over the simulated disk the second start opens cold behind
  each of the two states; whether a device's second start opens cold there is not shown.
- The gate file of the exercise stands outside this repository. Where it sets an event for its `check`, a
  cycle of the two states is refused as before.
- A cycle whose held start is followed by a start that entered a tenure and was refused, and then by one that
  opened, is refused as before: the writes record does not replay across an entered tenure.
- An owner that records no endings leaves the check the pattern record, the ledger and the answers to its
  reads. An act that left none of them is not told.
- The evidence is records of one state directory. It adds no defence against that directory's owner.

Outside the step of a `replace`, the reading's check `gated::commands::check` now reaches the cell's check
through `check_with`, with the seam that carries its witness and no publisher.

This replaces one clause of the 2026-12-20 entry of `docs/DECISIONS.md`, "through `check_as`", and no other.
