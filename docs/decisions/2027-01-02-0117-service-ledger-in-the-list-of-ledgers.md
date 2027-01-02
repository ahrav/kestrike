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

**The `freeze` line of the project file reads `driver-commit`,** the form of
the three older ledgers, by the entry of 2026-12-28 under "Judges and receipts"
and the entry of 2027-01-01 under "What is committed" in
[Decisions](../DECISIONS.md). The freeze is one commit of `main` that the
driver, who wrote no row, names by its full id once every row of this ledger
reads `open` there and no change of a file under `frozen_paths` is still due,
ahead of the lane runs that a credit rests on. The grader judges each row at
that commit and states it in the change that stores the receipts. A change that
adds a row, changes a row's definition or changes a path of `frozen_paths`
needs a freeze named anew. A credit that changes a status alone cites the one
that stands. Reason: this is the fourth ledger with such a contract, and a rule
of its own for the freeze would let the one who wrote a row choose the commit
that it is judged at. Limit: `verify-receipts admit` compares the obligation
record of a row that comes to its credit with the merge base of that change and
not with the freeze, so the grader compares the two ahead of the credit.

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
