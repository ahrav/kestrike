# 2027-01-01. `activation-records revisions` holds a changed runbook's `Revision` above the commit that a join lands on

The tool `activation-records` has a second word, `revisions --base REV
[--commit REV]` (`raised` of
`crates/kestrike-tools/src/tools/activation_records/revisions.rs`). It
compares the trees of two commits. Each `docs/runbooks/failover/RB-*.md`
that both hold with different bytes reads a header row `Revision` at the
head above the one at the base, or the word exits 1 with one line for the
runbook. Where it cannot compare the two, as for a head that does not reach the base or a runbook of more than 4,194,304 bytes, it exits 2. The word `check`
decides as before. The runbooks' `README.md` states the rule on a merge
that the word serves, under "Changing a runbook or the rows it answers".

Reason: nothing compared the row with the branch that a change lands on.
Two branches that each raise a runbook from one number to the next can join with no conflict and with every check passed, and one number then stands for two texts. The join `d00a3e352a8f` on `main`, of 30 December 2026, reads 127
for `RB-handoff.md` over a first parent that reads 127 for another text.

The base is a commit that the caller names: the commit that the join lands
on, as its first parent. No fork point serves. The join of the two branches
above stands above their fork point and not above the branch it lands on,
so a comparison with the fork point passes it.

The row is read from the header table as the page shows it
(`header_revision` of `runbook.rs` in that directory, through `header_cells`
of `crates/kestrike-tools/src/readiness/effect.rs`), and its content by the
judgment that the word `check` holds it to (`numbered` of `runbook.rs`).
The strict form that `check` holds a whole runbook to is not asked of
either side, so a runbook outside that form is compared as well. The
decision of the same day on the row `Status` states what the shared reader
changes for `readiness check`.

Limits, which the tool's help states. The word reserves no number among
open branches. It recovers no undercount that the base holds, and where the
base's row gives no number, every number at the head stands above it. It
judges nothing of a runbook beyond that row. It compares the head with the
one base it is given: a join that stands above the commit it lands on
passes whatever number the branch that came in holds, so the word does not
hold the README's rule for both sides of a merge. A runbook that one of the
two commits lacks, as behind a rename, is not compared.

It runs where an author, a reviewer or the lander starts it. No workflow
and no hook starts it.

The cases stand in `crates/kestrike-tools/tests/activation_records/mod.rs`.
`a_join_is_refused_until_a_changed_runbook_reads_a_revision_above_the_commit_it_lands_on`
holds the two branches' join: refused at 43 against the first branch's tip,
passed at 44, and passed at 43 against the fork point, which is why no fork
point is the base.
