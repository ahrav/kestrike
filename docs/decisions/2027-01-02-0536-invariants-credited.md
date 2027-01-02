# 2027-01-02. Credit the 42 rows of the ledger invariants at `cc1c7165c6f6`

The 42 rows of `verification/invariants/ledger.json` read `credited`. The credit
names the commit `cc1c7165c6f6944fc6cf99cf99b54af53f6f2e6f` and speaks for that
commit alone.

Each row has three receipts in `verification/invariants/receipts/`:
`<row id>.run1.json` and `<row id>.run2.json`, two live judgments over two runs
of its lane, and `<row id>.mutant.json`, the judgment that refused its mutant by
the row's own text. All 126 receipts name that commit. Each one's commit and the
digest of the row judge that it names were compared with that commit ahead of
the validator, which passes a receipt that names another.

**The former credit stays true for its own commit.** The rows were credited
before at `a131ec793089df6a134441aae75a8d140e292ae5`, by [the decision of that
credit](2026-12-31-2105-ledgers-credited.md), which spoke for that commit alone.
Its 126 receipts of this ledger leave the directory with this change, and the
history holds them: they stand at `e23b43032e888059044d282fb15b78d11231ccfb`,
the parent of this change.

This replaces, for this ledger alone, the first paragraph of [the decision that
opened the rows](2026-12-31-2240-ledgers-open-again.md), and its sentence that
names the landing of 4 January 2027. Together with [the credit of the other
ledger](2027-01-02-0159-checkpoint-recovery-credited.md) it replaces the sentence
of [Decisions](../DECISIONS.md) under "What is committed" which says that the
receipts of both ledgers speak of `a131ec793089` alone and that the 50 rows are
open again. The change that opens the rows once more writes that sentence anew.

For this credit alone it also sets aside one
condition of the entry of 2026-12-28 on the `freeze` line in
[Decisions](../DECISIONS.md): that no change of a file under the `frozen_paths`
is still due. The rest of that entry stands, for this ledger's later rounds too.
The rows of every other ledger keep their status.

**Why now, ahead of that landing.** The decision that opened the rows had the
next round wait until the changes that were then waiting had landed. This credit
drops that condition and does not meet it: part of those changes still waits,
and as they stand on 2 January they change eleven of this ledger's 61 frozen
paths, `net/put_tests.rs` in `crates/kestrike/src/` and the model
`quint/suffix.qnt` among them. The round was played all the same, because open
rows say nothing of the product that `main` holds until that landing, and these
receipts do. The price is one more opening: the change that brings those paths
sets the 42 rows back to `open`, and a credit at that commit needs a round of its
own.

No file under the 61 entries of `frozen_paths` in
`verification/invariants/project.yaml` differs between the judged commit and the
parent of this change.

**A reading ahead of the credit, by hand, which is no receipt.** The mutant of
each of the 29 rows of the lane `workspace` was planted alone in a clean tree of
the judged commit's product files, and the test of its row ran: each was refused
by its row's own text. Each of these rows has one test. Without a mutant all of
them passed.

**Sentences that are not what they were on 2 December.** Each row's own sentence
was played and held. A program looked for each sentence, word for word, in every
change on `main` from 2 December to the judged commit. Every sentence but those
of the rows below stands as it stood on that day, or as it was first laid on it
or behind it. Each row below names the day on which its change reached `main`;
what the change says stands in its file under `verification/intake/`:

- `i3-ebs-no-predecessor-effect-behind-the-boundary`, 30 December: **narrower.**
  "No write of an ended incarnation lands" became "of an ended incarnation that
  held a tenure". A start that ended between its boundary and its tenure can
  still land its activation record, which carries no authority.
- `s2-ebs-acceptance-atomic-unit`, `s2-nvme-acceptance-atomic-unit` and
  `s2-hdd-acceptance-atomic-unit`, 28 December: **narrower in words, and the
  product refuses more.** "For every derived unit" became "on a disk of at least
  524,288 bytes"; a smaller disk is refused ahead of any read of its roots.
- `i5-nvme-superseded-device-refused` and `i5-hdd-superseded-device-refused`, 27
  December: **another outcome.** The device that carries roots of the older
  generation ends refused short of Live, where it was held.
- `i4-ebs-replayed-unit-matches-payload`, 28 December: **not said.** The older
  and the newer words were not held against each other.
- `i3-nvme-released-volume-refuses-reads`, 14 December, when its record was
  written anew: **narrower.** The promise is stated in the steps of the one case
  that plays it. A change of 24 December narrowed the record again, in its clause
  on the release path and in what its run observes.
- `s3-nvme-shared-namespace-refuses` and `s3-hdd-shared-namespace-refuses`, 6
  December, two hours behind the record's first form: **not said.** Their record,
  `single-reach-label-decides-every-open`, went on to change until 29 December,
  **both ways.** More starts open than under the record's first form. Four of
  them, the first three on a kind of these rows:
  - since 14 December, one that meets at another root position a block whose
    header, checksum and index verify and whose payload is no root;
  - since 26 December, under a committed label, a cold and a warm one that take
    the label's root above a strictly lower root of another name on the same
    device;
  - since 26 and 27 December, one of `kestrike-soak` on an `nvme` and on an `st1`
    volume in every build, where outside the tests only a build with the feature
    `measure` attached them;
  - since 27 December, a cold one on a shared volume over two valid roots with two
    names. A root's generation carries the shard record's in its upper half. Where
    both roots carry the record's own there, both lie below the session and one is
    strictly higher as a whole, the start takes that root and resets the other, and
    serves an entry of neither. Two roots of one equal whole generation stay
    refused whatever their root sequences, and so does this pair under
    `kestrike-soak`.

  For the whole of each change, read the files under `verification/intake/` that
  name the record, whatever their own names begin with.

Of 13 further rows the own sentence stands, and the record that it comes from or
that the row names changed in other sentences. Three of them are **narrower by
one exception** since 14 December:
`i2-ebs-acknowledged-invalidation-misses-after-takeover`,
`i6-ebs-standby-opens-the-same-volume-warm` and
`i6-ebs-model-warm-after-successor-crash`. A warm load that the successor
refuses with the cause Saved or Limit is outside the retention, and the next
start opens cold. `i6-ebs-cold-behind-a-damaged-suffix` changed both ways: since
25 December a run whose drop did not commit passes its history, where it failed
before.

The other nine, each with the way that the files of its changes give, or "not
said". Where a row names several records that changed, each is told:

- `i5-nvme-served-where-written` and `i5-hdd-served-where-written`, 26 December:
  **one open is allowed that was refused before.** Under a committed label, a
  root of another name on the same device that is strictly lower is taken as
  stale, and the label's root opens. What is served is still of the label's
  device and generation.
- `i4-nvme-mixed-sectors-refuse-on-identity` and
  `i4-hdd-mixed-sectors-refuse-on-identity`, 22 to 28 December: **narrower by one
  exception and two limits.** The seal is stated on a disk of at least 524,288
  bytes, and a smaller disk is refused. A verdict on the count of entries of the
  final set yields to Unreadable beside a block that did not read. A garbage
  landing that verifies as a whole root of another version can not be told from a
  real one, and is refused. **One load more opens** since 26 December: units are
  counted over the entries that a load restores, where a load was refused for the
  units of entries that it then left out.
- `i2-ebs-model-invalidation-not-reinstated`, 13, 16 and 30 December:
  **stricter.** A recovery loads no entry that its fenced coverage covers,
  acknowledged or not.
- `i4-ebs-checkpoint-chunk-damage-is-local`, 22, 25 and 26 December: **narrower
  by exceptions.** That a damaged slot loses only the entries on the unit that
  failed has one more stated exception: a unit that fails its content check and
  names another form than another unit of its slot loads the whole slot cold.
  Three contradictions of a slot load it cold where it loaded warm before.
- `i3-hdd-non-naming-read-withdraws` names three records that changed. **Both
  ways.** `single-reach-window-renews-on-the-record-read`, 2 and 6 December, is
  stricter: one clause came, and a holder of another volume ends the incarnation
  with a cause of its own. `single-reach-superseded-state-never-served`, 26 and 27
  December, states a wider exposure: a displaced owner can admit GETs until its
  own record window ends, also where its next view of the record failed. The two
  rows `i5-nvme-superseded-device-refused` and `i5-hdd-superseded-device-refused`
  come from that record too. `single-reach-successor-write-exact-version`, 24 to
  28 December: the one clause that the row names came over word for word, and
  elsewhere the record changed **both ways.** Among the cases that went on before
  and are refused since: a receipt that records another volume than its caller
  names; a stored volume record that names no shard; a displaced volume that names
  another shard; an attach over a held receipt; a `latch` over an unheld receipt
  that names its evidence; a shard write that read the shard record ahead of a
  claim's hold; and a new volume of one to five journal blocks, while a stored
  record of such a volume is still read. Three refusals left the record on 26
  December, when a caller stopped naming the successor's volume, generation and
  host. A volume name that another record holds is still refused, at the create
  and at the shard's write, and so is a late generation. Another host is refused
  no more: a shard may go on with a disk of another host, empty and with its
  invalidations kept. Since 28 December a claim, for a held receipt that records
  its created volume, and a `latch`, for a held one, write the shard record back.
  For the whole of each change, read the files under `verification/intake/` that
  name the record, whatever their own names begin with.
- `i5-ebs-state-of-an-earlier-generation-is-refused`, 22 December: **not said.**
  The reads of a second form of the checkpoint's unit came.
- `i3-ebs-deposed-page-write-withdraws`, 29 December: **the promise stands.**
  The frame that the route refuses is a DATA frame, where the record named a
  COMPLETE, since a hit is its DATA frames alone.

One row more, `i3-hdd-ended-incarnation-mints-nothing`, names in its `bounds` a
record that changed, `overlap-former-owner-window-bounds-admission-model`, and
names it to say that it rests on nothing of it. On 27 December that record gained
a fourth arrangement of its model, and the rates of two hosts' clocks as a premise
of that arrangement.

`verification 0.2.0`, sha256
`80cbb8759f0c4e2cebf2021e9a193bfa69430ea2719d78ebc3e63f1e7aea6093`, read the
ledger with these receipts and the judged commit as its freeze at exit 0, and
`formal 0.1.0`, sha256
`b19b286f6e32af94e3b05195b25d0a0662371273954be10f546526b2be2af6d4`, read the
contract under `formal/` at exit 0. Neither stands in this tree.
`formal/project.yaml` keeps the commit that it names: no check asks that it be
the one of this credit.

A credit covers the part of a row's sentence that its `bounds` name, and no
more.
