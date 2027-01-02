# 2027-01-02. The formal ledger holds the binder's restore model as a target with one unchecked property that its lane holds, and says what stays uncovered

`formal/ledger.json` gains one target, one property and eight `uncovered`
entries. The ledger stood already, so the entries join it: no standing entry
changes, and `formal/project.yaml` stays as it is.

- The target `e-binder-restore-model`: the model `quint/binder.qnt`, with its
  instance and its cases in `crates/kestrike-tools/src/quint_check/binder.rs`,
  under the backend `quint`.
- The property `e-unlink-only-after-restores`, the model's
  `UnlinkOnlyAfterRestores`. It is `unchecked`, with `bounds`, `check` and
  `statement` null and no record file. Its `intent.ref` names the record
  `binder-unlink-only-after-restores-model` of `verification/obligations.json`,
  whose job is the `quint` lane. Its citation is a sentence of the release's
  documentation in `crates/kestrike/src/bind/binder.rs`, at the commit that
  `formal/project.yaml` pins.
- Eight `uncovered` entries, whose items begin with `e-`. Each says what no
  formal backend states of the binder's release and what decides it in the
  ledger's place: a record of a lane, a premise about the host or the
  deployment, or a check of words. None reads as a held proof.

**The reader.** The pointer rule of `bash scripts/tool.sh verify-receipts admit`
reads the property: through the list `verification/ledgers.txt`, which names
`formal/ledger.json`, where the command names no ledger, and by
`--ledger formal/ledger.json`. It refuses the property by its id where its
record is no record of the catalog, where its target's backend or artifact is
not the Quint lane's, and where a path of its target is no file of the tree.
`formal validate` resolves the citation at the pinned commit.

**One place.** `formal/` is the one place for every body of work that enrolls
properties, in the form of the change that landed it first. This change
writes no second ledger and no second project file, and the verification
contract is work of its own.

**Who writes this property's status.** The formal ledger's rule that only its
binary sets a result is waived for the `status`, `bounds` and `check` of a
property whose check is a repository lane, and for its record file. It is
waived for nothing else.

- The writer is the grader's credit job, in a change that writes those three
  members and the record file and no other member of the ledger. Every other
  member, and each hypothesis's `state`, stays the binary's.
- It writes from a receipt that the lane's own judge credited at one full
  commit, for the case and for each witness and mutant that the property's
  record names. With no receipt, a partial one or one of mixed commits, no
  status is held.
- It writes `held-bounded` alone: `bounds` is the target's `bounds` text, and
  `check` is `quint:<record id>@<commit>`, the commit in 40 lower-case
  hexadecimal digits. The record file, `records/properties/<property id>.json`
  beside the ledger, holds exactly those three members.
- What holds it: the pointer rule at each landing, and the binary's validator
  on each change of the ledger. A change of the model, of the instance text,
  of the obligation record or of a named case's expected outcome sets the
  property `unchecked` in that change, or lands with a new credit at its own
  head. `formal promote` is never run on such a property.
- The waiver ends when the binary can take a lane's receipt as evidence, or
  on a status with no credited receipt of the lane at its commit.

Such a status is a repository lane's verdict with its label's limit. For a
Quint case that is the model's level: a check of the model within the bounds
that its target states, which says nothing of the binder's code. It is no
signature, no approval and no record of the two-person step.

**Why this property goes by the lane, and the two `d-` properties by the
binary.** The `quint` lane judges `UnlinkOnlyAfterRestores` already, with two
witnesses and three mutants under one record of the catalog, so the ledger
points at that record and copies none of it; the two `d-` properties had no
judge of the contract, as
`docs/decisions/2027-01-01-0500-suffix-properties-judged-by-tlc.md` states, so
the binary checked each on a TLA+ text, and they link no record.

This change earns no status. The property enters `unchecked`, and its first
credit is work of its own.

Reason: the ledger is the one list a reader scans for what formal methods
state of the system. A lane of the repository checks the binder's release
rule, and a second check by the binary would be a second judge of one model.
The `uncovered` entries keep the confirmed defects of the binder's release
from reading as covered by that model.

Limit: the property's `line` is the pinned commit's, and the sentence stands
lower in the file today. `formal validate` alone holds the citation, and no
check of the repository asks for its run when the pin or the cited line moves,
as `docs/decisions/2026-12-30-1436-formal-ledger-citations.md` states.

Decided in the owner's place.
