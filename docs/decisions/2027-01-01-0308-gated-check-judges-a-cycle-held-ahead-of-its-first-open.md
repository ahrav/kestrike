# 2027-01-01. The gated check judges a cycle whose first start was held ahead of its open, with no pattern record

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
from one whose `fill` was left out. The refusal of a check that is given the takeover boundary's record stays
as it is.

**The evidence.** The missing pattern record is admitted only where each of these holds, and every other
cycle is refused by the words and the status that stood:

- the check runs under no event. The rules of the four events read a generation from the ledger's rows or a
  peer's ledger, and a cycle with no row gives them nothing to read;
- the instant the gated check judges by is `activation-write` or `root-slot-write`;
- the cycle's `cell-writes` replays for the judged start as the gated check admits it for the reading: it is
  of this run and cycle and of that instant, each of its lines that states a range lies inside the bytes of
  the exercise, its header states the start that wrote it by the digest of that start's own record, that
  start is the cycle's first tenure, and no start between it and the judged one entered a tenure;
- `cell-trip` stands as the gated check takes it: its publish is confirmed, it is of the tenure the writes
  record's header states, and it states the hold that the writes record's last line states;
- the held start left no open record;
- the ledger holds no row, or no ledger stands.

Together these say that the judged start's open is the cycle's first, so no `fill` connected ahead of it, and
that none has left a row behind it. They do not show that no `fill` was sent behind that open: the cycle's
steps send none, and one sent against them is told only by the pattern record it publishes, by a row of the
ledger or by a hit. They tie the hold and the empty history to this cycle's first start by
the start record's digest, which a start of another cycle that drew the same ordinal does not share.

**The judgment.** The cycle is judged by the cell's rules as they stand, over a ledger with no row, with one
difference: the cycle is judged by the pattern with no act, so rule 1 credits none. In every other cycle rule 1 credits a hit
of the pattern's first unwritten act, whose ledger row a cut `fill` may have lost. Here a hit of any key reads
`check:1`. The second open is rule 3's as it stands: with no clean stop and no owner file, a cold open passes
only where the restart's record states that the store named no checkpoint, a warm open passes, and a warm
open that the clock emptied keeps its refill checks. One exit of every check stands ahead of that judgment:
behind a warm open whose load omitted entries under a trusted reading the check exits 1 with no result. The
check reads the ledger for a row with no write, so a ledger that ends in an unterminated row, or that does not
read, is a refusal that leaves the file as it stood. The check sends no fill and writes no pattern record. It
creates the ledger with no row, as a check that finds none does in any cycle, and a repeat of the check finds
that ledger. Behind the cell's status 0 the
gated check judges the reading and the held unit as it does in every cycle under an instant.

Reason: a `fill` between the second `start` and the `check` would supply the pattern record and would also
write new entries ahead of the judgment, so the check would no longer judge what the interruption left. A hit
in a cycle whose steps sent no fill is an entry the cache took from somewhere else, as from a root or an index that an
earlier cycle left, and a check that passed it would pass a cache that opened wrongly. A check that admitted a
missing pattern record without the hold's records would give a passing result to a cycle whose `fill` was
never run.

**Where the rule stands.** The pattern of such a cycle yields no act, so the rule that credits an unwritten
act, and the reader that holds the ledger's rows to the pattern's acts, each see a cycle that sent nothing:
rule 1 stays the one judge of a hit. The witness reaches the cell's check through the seam that a caller with
rules of its own already hands it, and the gated module, which owns the writes record and the trip record,
reads the evidence in the directory the cell's check holds.

**What this does not give.**

- No run on a device stands behind this decision. Over the simulated disk the second start opens cold behind
  each of the two states; whether a device's second start opens cold there is not shown.
- The gate file of the exercise stands outside this repository. Where it sets an event for its `check`, a
  cycle of the two states is refused as before.
- A cycle whose held start is followed by a start that entered a tenure and was refused, and then by one that
  opened, is refused as before: the writes record does not replay across an entered tenure.
- The evidence is records of one state directory. It adds no defence against that directory's owner.

This replaces no decision.
