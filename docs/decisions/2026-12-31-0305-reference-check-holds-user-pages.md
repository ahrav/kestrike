# 2026-12-31. The reference check holds the pages a user is sent to

The review-workflow cases check that every link, every anchor and every
backticked path that opens with a repository directory resolves in a
clean clone. They held `REVIEW.md`, `AGENTS.md`, `docs/agents/` and the
pages of `docs/runbooks/failover/`. They now hold `README.md`,
`SECURITY.md` and each page directly under `docs/` to the same check,
except `docs/DECISIONS.md`.

Reason: one link of the sizing page named a heading that a later change
renamed, and no case failed.

`docs/DECISIONS.md` stays outside the check because its entries name
files that later changes removed. The case expects one path unresolved:
the script that `README.md` names in an SPDK tree.

This replaces no decision.
