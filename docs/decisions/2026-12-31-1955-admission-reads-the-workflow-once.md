# 2026-12-31. `verify-receipts admit` judges the workflow's text of one read

`judged` of `crates/kestrike-tools/src/verify_receipts/admit.rs` reads
`.github/workflows/agent-checks.yml` once, ahead of the catalog's judgment,
and lends that text to its two judgments: the jobs' table that the records
are held to (`Checkout::admission`), and the path list of the
`evidence-quint` upload behind the report's member `saved-join-only`
(`saved_join_only`).

This adds to the entry of 2026-12-25 in [Decisions](../DECISIONS.md) that
opens "`verify-receipts admit` reads the intake register once", which says
that its rule covers the register alone. The rule now covers the workflow as
well. What else that entry says stands: the catalog, the sources and the
base are read at their own times.

Reason: the second read stood behind the Git children that read the base. A
workflow that changed between the two reads gave a report whose refusals
came from one version of the file and whose `saved-join-only` came from
another, which no checkout held.

No verdict on a checkout that stands still changes. A workflow that cannot
be read, or one with no upload step of the form that the check reads, ends
the command as before.

Limits: the rule holds in the admission's own process. The census runs in a
child, which reads the workflow for the jobs by itself, as each lane's
credit command does.

The case `the_admission_judges_the_upload_of_the_workflow_it_read_for_its_jobs`
of `crates/kestrike-tools/tests/verify_receipts_replay/declaration.rs` runs
the built tool. A stand-in for Git replaces the workflow at its first call,
in both directions.
