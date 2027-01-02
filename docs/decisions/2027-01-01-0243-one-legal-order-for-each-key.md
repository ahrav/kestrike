# 2027-01-01. The retention check asks for one legal order of each key, a label lands once in a history, and a capture proves a landing

The history oracle is test code under `crates/kestrike/src/oracle/`. Its
retention check says which captured entries a recovery had to restore, which
it had to leave out, and whether it did. This file says by which reading of the
rows it does so, and why. `retention.rs` states the rules with the code.

**One question for each key.** The check asks for one legal order of a key's
operations and of the captures of its labels, in which every activation finds
what it owes and every restore, use and end finds what it names. A key that no
such order bears out fails. Before this, each label, each activation and each
effect of unknown outcome had a question of its own, and no one order had to
answer them together. The answers could contradict each other, in both
directions: the check passed histories that no order explains and failed some
that one does.

**A label lands once in a history,** in every tenure. An eviction, an expiry, a
visibility end or an invalidation ends the entry and does not free its label. A
second attempt at a label that a row shows landed can only be refused.

Reason: a label stands for one upload's bytes. Two landings of one label make
a history in which no row says which of the two a later row speaks of, and the
check then explains a restore of an entry that was live-only by an upload that
the capture cannot hold.

**What a capture proves.** A capture row shows that its label landed, and no
more. Two rules follow.

- An attempt of unknown outcome does not land behind a capture row of its label
  that records its event, whatever holds it there: its invocation, a clock
  sample or another row. The capture counts into whichever cut it is recorded.
  The rule on dropped cuts and the key search read no capture, and an
  acknowledged publication stays outside the rule.
- An end or an invalidation of the entry may stand ahead of its capture, whether
  it was acknowledged or not. The pass that writes a capture read the entry's
  table row earlier, so an invalidation can take hold between the two.

Reason: each landing stands inside its own interval, and each capture holds what
stood at its place. An order that refuses the first attempt and lands the second
one behind the capture leaves the capture with nothing to hold.

**Two readings were weighed and not taken.**

- On one landing for each label: a removal frees the label, so a second upload of
  the same content can land again, as the cache itself lets it. A legal run that
  is recorded with one label for both uploads then passes, and under the rule
  above it fails wrongly. The history could then no longer tell which upload a
  later hit or restore answers from, so a live-only entry that a recovery restored
  would pass. The recorder's rule keeps that run out.
- On what a capture proves: a capture proves a landing only against an attempt
  that was invoked behind it. An attempt that a clock sample or another row holds
  behind the capture can explain the capture no better than one invoked behind
  it. A run in which two uploads of one content land, with an eviction between
  them that no row records, fails wrongly where both have one label. The
  recorder's rule gives the second upload a label of its own.

**The recorder's rule.** In every tenure, an upload that can take hold behind a
removal or an invalidation of the same content carries a label and bytes of its
own, whether or not a row records the removal. A recorder cannot see each
eviction. A history that breaks this rule can fail wrongly, where the second
upload did land, and it can pass wrongly. Such a failure alone is no ground to
change product code.

**Where the rows fit a right run and a wrong one, the check says neither.** A key that
passes is read again in each of five ways that its rows allow as well, and where it fails in
one it has no verdict. A failure stands whatever another reading says.

- An attempt of unknown outcome landed though an entry of its own label had landed before it.
  A removal that no row records freed the label, and a capture behind the attempt holds that
  second landing. This is the run that breaks the recorder's rule. A hit or an end of the first
  landing is no ground against it: it shows that the first upload landed, and not that the same
  copy was there at the capture. Where an acknowledged publication of the label refuses the
  attempt, where the capture stands ahead of it, or where the clock of its fill's own tenure
  bars it, no such run has the rows, and the key passes.
- A visibility end behind an eviction and a restore of its label tells of the evicted copy. It
  took nothing out then, and the next load lost the restored one.
- An eviction, an expiry or a visibility end that was open across a takeover took hold behind
  it. The entry was owed there then.
- An end by expiry read no sample of the other key that was still open at its answer, and none
  that no row places. It came a moment too early then.
- A restore that can have read a damaged row unit or another one read the damaged one, whole.
  The damage was gone then, and it excuses no loss. So it is for a capture that bears one
  number twice: it can be that of a fill in the journal, whose record the restore read, or a
  checkpoint's, and the two numbers do not say which.

Reason: a pass of such a history vouches for a run that can have lost an entry, and a failure
blames one that can have been right. The account of preservation keeps to the same: it gives no
word on an entry that only effects of unknown outcome took out, also where another row proves
that one of them landed. It gives none either where its older question found such an effect alone
to take the entry out, though every order takes it out for certain now. Where each order leaves
some member that nothing served and no damage excuses, it fails all the same, whichever member
that is.

**A binding makes the entry a member, and a load that leaves it out fails.** So where a history
holds a binding of a captured entry, the cut counts as holding it whichever attempt of the label
gave it, one behind the capture among them, and a loss in that reading is a loss. Whether a
right run of the product can fail by this rule is open. The one kind that is named is a client's
INVALIDATE that was sent ahead of the binding and takes effect under the successor.

**What excuses an omission has to be able to lie ahead of the tenure's answer.** An INVALIDATE
that was sent behind an answer of the activated tenure on the key excuses nothing: the tenure had
answered without the entry, and it is lost. This is asked where the label has a second attempt.
With one alone the older rule stands: the recovery can have been at work still at the answer, and
then the INVALIDATE made the restore needless. So a loss can hide there.

**What this does not give.**

- A removal that no row records is not judged.
- A key has two labels at the most, so a key with more than one such upload
  leaves the oracle's domain.
- A search that stops at its bound gives that reason and no pass.
- `retention_definition.rs` states the same rules a second time, in code of its
  own. The two are compared over every history of four operations with one
  takeover and over every history one edit away from a named one. The comparison
  is no proof, and a wrong reading that both share does not show in it.
