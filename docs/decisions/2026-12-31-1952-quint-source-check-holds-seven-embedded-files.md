# 2026-12-31. The Quint lane's source check holds seven data files that `crates/kestrike` embeds

This replaces the count and the list of embedded data files in the entry of
2026-12-14 in [Decisions](../DECISIONS.md) that opens "`judge-quint sources`
compares each file under `BUILT`".

`BUILT` of `crates/kestrike-tools/src/judge_quint/sources.rs` names seven data
files that `crates/kestrike` embeds from outside its directory:
`scripts/hardware-profiles.json`, `scripts/recovery-package-lines.json`,
`scripts/test-inventory.json`, `tla/Recovery.tla`,
`verification/obligations.json`, `verification/pairs/model.pict` and
`verification/pairs/rows.tsv`. That entry lists six; the seventh is
`tla/Recovery.tla`.

Reason: `crates/kestrike/src/storage/recovery_replay_tests.rs` embeds the
model's bytes, so a model that differs from the commit would enter a build of
the lane. What a caller sees: `judge-quint sources` ends the `quint` lane where
`tla/Recovery.tla` differs from the commit's file; without the path in `BUILT`
it passed.

`BUILT` has gained other paths since that entry as well. The constant is the
list; this entry speaks of the embedded data files alone.
