# 2026-12-31. The reference check holds the pages a user is sent to

The review-workflow cases check the references of a page's prose,
outside code fences: each link to a file of the repository, each anchor
of such a link, and each backticked path that opens with a directory
the check lists, such as `crates/`, `docs/` or `scripts/`, has to
resolve in a clean clone. The check does not read a link to another
host. The cases held `REVIEW.md`, `AGENTS.md`, the pages under
`docs/agents/` and the pages of `docs/runbooks/failover/`. They now
hold `README.md`, `SECURITY.md` and each page directly under `docs/` to
the same check, except `docs/DECISIONS.md`.

Reason: one link of the sizing page named a heading that a later change
renamed, and no case failed.

`docs/DECISIONS.md` stays outside the check because its entries name
files that later changes removed. The case expects one path unresolved:
the script that `README.md` names in an SPDK tree.

This replaces no decision.
