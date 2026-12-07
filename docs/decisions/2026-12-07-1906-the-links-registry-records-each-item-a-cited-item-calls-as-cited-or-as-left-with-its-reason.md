The rule of
`docs/decisions/2026-12-07-1508-the-links-registry-enrolls-three-quint-models-with-one-row-a-step-choice.md`
for an item that a cited item calls now has a bound and a record of both
outcomes, and the rows of `quint/endbind.qnt`, `quint/creation.qnt` and
`quint/detect.qnt` in `verification/models/links.json` were read against it
whole. A called item is a function or method of the workspace that the body of
a cited item calls, a constant it compares against, or a trait impl it relies
on for a value. Each one is cited on the row whose action states the clause
its body holds, under a digest, or is named in that row's note with the reason
its body holds none. Where two rows of one model state the clause, one row
cites the item and the other's note names that row, as `request` of
`quint/endbind.qnt` does for the successor rule on `bind`'s row. The reading
goes one call deep from a cited item, and deeper only through an item that
only hands on: `Client::read` and `read_one` to `fetch`, and `Client::replace`
to `replace_one`. `VolumeRecord::succeeds`, which `bind` cites by a call
inside it, is read as a cited item. The reading adds these anchors. On `bind`:
`VolumeRecord::event`, which finds the prior entry that the `kept` clause
compares, beside `latest` and `live`, and `first_change`, which turns the
first broken rule into the refusal. On both `request` rows: `Client::submit`,
whose committed and refused arms are the reply of a request's write. On
`request` of `quint/endbind.qnt`: `Version::next`, the model's `ver + 1`. On
`request` of `quint/creation.qnt`: `Version::FIRST` and `Version::next`, the
model's `ver: 1` and `expect + 1`; `fetch`, which tells an absent record; and
the definition of `CoveragePage` from its derive line, whose derived `Default`
is the page a create writes. A constant has no body for a digest, so its
anchor is a quote of its definition with no digest, and a change of its value
removes the quote. A derived impl has no body either, so its anchor is the
type's definition from the derive line, and a hand-written impl in the
derive's place removes the quote. These are left,
each named in its row's note: the store client's admission, namespace,
watermark, count and codec steps, since no model holds a watermark, a count or
bytes; the items that read a recorded pair, a listing, a layout, a compacted
history or a record of the old format, which no model's record holds; `KINDS`
and `live_attaches` under `bind`, which adds and drops no entry; `exact_one`
under `bind`, which proposes its write at the version the record holds;
`VolumeRecord::event` under `request` of `quint/endbind.qnt`, where `end`
reads it in debug assertions alone; `QUORUM_MIN` and `tests::plant`, the
switch of a planted defect that a test build reads, under `quint/detect.qnt`;
`Ancestry::as_slice` and `Layout::check_floor`, which serve a refusal that a
creation step makes ahead of any request, as `begin`'s row of
`quint/creation.qnt` says; and the successor rule under `request` of
`quint/creation.qnt`, which is `replace_one`, `VolumeRecord::succeeds` and the
clauses of `events_follow` on a new entry. That model's attach write lands on
its version alone, so the rule is a refusal the model does not hold, as the
client's admission check is, and that the rule admits the event `push` builds
is the word of the replay. `Store::write` is left as well: it is a trait
method with no body, and what each store class does behind it is the models'
`lands` and `committed`, which the entry of 15:08 keeps as the store's choice.
A derived `PartialEq`, `Clone` or `PartialOrd` of a workspace type is left by
its kind, since the cited item's text states what is compared or copied, and
so is an item of the standard library. The bound leaves two places where a
body more than one call deep holds a clause: the `write` of each store class,
and the successor rule behind `record_attach`; both are left for the reasons
above.
Reason: the rule of 15:08 gave no depth for the reading and no place for an
item that was read and left, so a reader of the registry could not tell such
an item from one that nobody had read. With the bound and both outcomes in the
record, a change inside a called item that holds a clause is a reported change
of its row, and a called item with no anchor has its reason beside the row.
