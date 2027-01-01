# 2027-01-01. A cited action of a model and a credited theorem each have a digest of their text and one of the words that cite them

Each action that `verification/models/links.json` cites has an entry in
`verification/models/definitions.json`, and each theorem that
`verification/verus/expected.json` credits has one in the member `theorems` of
`verification/verus/inventory.json`. An entry records `digest`, that of the text,
and `words`, that of the row or of the sentence which cites it. Behind a reading
it records who read, on which day and what he says, and where the text changed
the digest that was. One reader of entries serves both registries
(`crates/kestrike-tools/src/tla_check/reading.rs`).

This adds to the entry of 2026-12-29 in [Decisions](../DECISIONS.md) by which the
links check takes a model of the Quint runner: the digests that it speaks of are
those of the cited items, and they stay in the anchors of the rows.

Reason: both registries cited a text by its name alone. An action emptied under
its name passed `model-links check`, and a theorem that lost its `ensures`
passed `judge-verus reconcile`, since the verifier passes a function that
promises nothing. Required results rest on both citations. The digest of the
words closes the other side: a row that says more than it did would read as held
while its entry stays.

The text's digest covers each definition that it reaches by name, through any
number of steps, in the same model or in the Verus package. An emptied helper
moves it as an emptied action does. It leaves comments and blanks out and keeps
the nesting of a TLA+ list. A theorem's body is outside where an `ensures` or a
`returns` stands ahead of it: the verifier holds the one to the other, and a
proof that is repaired promises the same as before. A function with neither
promises what its body asserts, so its body is inside. The digest of a row's
words leaves out the digests of its anchors, which move with the code and which
the check holds to the cited items.

A text's digest that differs from the base's needs the reading of that change in
its entry, and `verify-receipts admit --base` refuses it without one. The reader
is of another maker than the author, and says whether the text promises the same
as before or less. Where the words alone changed, the admission refuses an entry
that keeps the reading of the base's words.

The entries of the actions stand in a file of their own and not in the rows of
`links.json`. The reader of that registry,
`crates/kestrike-tools/src/links/registry.rs`, refuses a row with a member that it
does not know, and it is a build input of the chaos judges, which the chaos
contract freezes. So the pre-push hook selects no links check for a change of the
entries alone, and the guide asks the author to run it.

Every entry began with the digests as the texts stood. For 74 of the 219 actions
the definition had changed since the row's last edit, so GPT 6.2 Astra read those
74 rows against the definitions and the cited code. 28 held, 38 left out one limit
of the action and 8 were false at one place; the 46 rows are corrected. The other
145 actions and the 73 theorems have no reader.

Limits: no digest covers an extended or an instanced module, a constant that a
configuration sets, or a definition of `vstd` or of the standard library. No
check can tell whether the reader that an entry names has read.
