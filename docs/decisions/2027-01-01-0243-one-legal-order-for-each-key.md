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

**What this does not give.**

- A removal that no row records is not judged.
- A key has two labels at the most, so a key with more than one such upload
  leaves the oracle's domain.
- A search that stops at its bound gives that reason and no pass.
- `retention_definition.rs` states the same rules a second time, in code of its
  own. The two are compared over every history of four operations with one
  takeover and over every history one edit away from a named one. The comparison
  is no proof, and a wrong reading that both share does not show in it.
