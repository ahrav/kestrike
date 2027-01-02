# 2027-01-02. The formal ledger holds the binder's restore model as a target with one unchecked property, and says what stays uncovered

`formal/ledger.json` gains one target, one property and eight `uncovered`
entries. The ledger stood already, so the entries join it: no standing entry
changes, and `formal/project.yaml` stays as it is.

- The target `e-binder-restore-model`: the model `quint/binder.qnt`, with its
  instance and its cases in `crates/kestrike-tools/src/quint_check/binder.rs`,
  under the backend `quint`.
- The property `e-unlink-only-after-restores`, the model's `UnlinkOnlyAfterRestores`. It is `unchecked`, with
  `bounds`, `check` and `statement` null and no record file. Its `intent.ref` names the record
  `binder-unlink-only-after-restores-model` of `verification/obligations.json`, whose job is the `quint` lane. Its
  citation is a sentence of the release's documentation in `crates/kestrike/src/bind/binder.rs`, at the commit that
  `formal/project.yaml` pins.
- Eight `uncovered` entries, whose items begin with `e-`, on the bind, the release, the build and the host's
  requirements. Each says what no formal backend states and what decides it in the ledger's place: a record of a
  lane, a premise about the host or the deployment, or a check of words. None reads as a held proof.

**No status.** This change earns none, and the property stays `unchecked`. The `quint` lane judges
`UnlinkOnlyAfterRestores` under the record that the property links: the record's judgment, a check of the model
alone, which is no status of this ledger and no signature, approval or record of the two-person step. The rule on
who sets a result of this ledger stands as `docs/DECISIONS.md` has it under "What is committed", unchanged by this file.

**The reader.** The pointer rule of `bash scripts/tool.sh verify-receipts admit`
reads the property: through the list `verification/ledgers.txt`, which names
`formal/ledger.json`, where the command names no ledger, and by
`--ledger formal/ledger.json`. It refuses the property by its id where its
record is no record of the catalog, where its target's backend or artifact is
not the Quint lane's, and where a path of its target is no file of the tree.
`formal validate` resolves the citation at the pinned commit.

Reason: the ledger is the one list a reader scans for what formal methods state of the system. The `uncovered`
entries keep what the binder's model does not state from reading as covered by it.

Limit: the property's `line` is the pinned commit's, and the sentence stands
lower in the file today. `formal validate` alone holds the citation, and no
check of the repository asks for its run when the pin or the cited line moves,
as `docs/decisions/2026-12-30-1436-formal-ledger-citations.md` states.

Decided in the owner's place.
