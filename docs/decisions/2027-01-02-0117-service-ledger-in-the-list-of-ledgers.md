# 2027-01-02. The serving system's verification ledger stands in the list of ledgers

`verification/ledgers.txt` lists `verification/service/ledger.json`, the
verification ledger of the serving system, with
`verification/service/project.yaml` as its project file. Every run of
`verify-receipts admit` with no `--ledger` reads it beside the list's other
ledgers, the hosted admission step among them. Its two rows are on the release
of the bind tool's binder. Each enters `open`, and the ledger credits nothing.

Reason: a run of the admission that names no ledger reads the list's ledgers
alone, and the hosted step names none. On a pull request and on a push to
`main`, nothing holds a ledger outside the list to the admission's rules: a
row's link to its record of `verification/obligations.json` could stop
resolving, and a later credit could stand over a changed file of
`frozen_paths`, with no refusal.

**The freeze is the full commit id of a merge to `main`.** The `freeze` line of
the project file names the merge of a change that adds a row, changes a row's
definition or changes a path of `frozen_paths`. Every status reads `open` at
it. A credit that changes a status alone cites the freeze that stands and
starts none. Reason: a change lands as one merge commit, by the entry of
2026-11-28 under "Landing" in [Decisions](../DECISIONS.md), so that merge is
the first commit of `main` that holds the rows as they were agreed, and its id
names one tree. A credit starts no freeze since the admission lets the change
that raises a status write the row's `status` and no other member of the
ledger: the contract under a credit is the one that its freeze holds.

**The third line of `verification/service/CLAIM.md` stays as its renderer
writes it.** It names the ledger `verification/ledger.json`. That path is the
renderer's own wording and no file of this tree: the claim is rendered from
`verification/service/ledger.json`. The entry of 2026-12-27 under "What is
committed" in [Decisions](../DECISIONS.md), which opens "The third line of
`verification/invariants/CLAIM.md`", says the same of the same renderer. The
claim is rendered again and never edited by hand, so a hand's correction would
be gone at the next render.

Limit: no check of this tree compares the committed claim with the ledger. A
change of the ledger with no new render leaves the claim behind it.
