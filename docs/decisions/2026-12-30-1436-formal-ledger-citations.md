# 2026-12-30. Build no check of the formal ledger's citations while it holds none

No tool that checks the citations of the formal ledger is built while
`formal/ledger.json` holds none that names a path, a line and a quote.

`formal validate` resolves each such citation at the commit that
`formal/project.yaml` pins, and no check of the repository asks for its run
when the pin or a cited line moves. Six citations gave rise to that finding.
They stood under two hypotheses, which left the ledger on 2026-12-28, and
since then the ledger holds no citation of that form.
Record at 30 December 2026: It holds no hypothesis
and no property today, so nothing can go stale in that way.
Update at 31 December 2026: The two properties that it holds since
31 December 2026 name their source by `ref` alone, with no path, line and quote,
so nothing can go stale in that way there either.

From now on a change that brings such a citation into the ledger runs `formal
validate` with the pinned build on the tree that lands, records the result on
its pull request, and brings the check with it or says there why not.

Reason: a tool with no citation to read holds nothing, and its cases would be
its only input, while the change that adds the first citation is the one that
can show what a check has to refuse.

Limit: this rule is held by review, since no check refuses a citation that
comes with no recorded run. `bash scripts/tool.sh verify-receipts admit` does
not read these citations.

Decided in the owner's place.
