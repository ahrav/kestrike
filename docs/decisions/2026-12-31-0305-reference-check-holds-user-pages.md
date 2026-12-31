# 2026-12-31. The reference check holds `README.md`, `SECURITY.md` and each page directly under `docs/` except `docs/DECISIONS.md`

The review-workflow cases hold the references in the prose of
`REVIEW.md`, `AGENTS.md`, the pages under `docs/agents/` and the pages
of `docs/runbooks/failover/` to resolve in a clean clone.
`crates/kestrike-tools/tests/review_workflow/references.rs` states
which references the check reads, and each case names the references
it expects unresolved. The same check now holds `README.md`,
`SECURITY.md` and each page directly under `docs/`, except
`docs/DECISIONS.md`.

Reason: one link of the sizing page named a heading that a later change
renamed, and no case failed.

`docs/DECISIONS.md` stays outside the check because its entries name
files that later changes removed. The case for these pages expects one
path unresolved: the script that `README.md` names in an SPDK tree.

This replaces no decision.
