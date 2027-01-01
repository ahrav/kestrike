# 2026-12-31. Credit the 50 rows of the two verification ledgers at `a131ec793089`, and pin the formal contract to the same commit

The 50 rows of the two verification ledgers read `credited` at the freeze
commit `a131ec793089df6a134441aae75a8d140e292ae5`: the 42 of
`verification/invariants/ledger.json` and the 8 of
`verification/checkpoint-recovery/ledger.json`.

This file replaces the words "the ledger credits nothing" of two entries of
[Decisions](../DECISIONS.md), that of 2026-12-23 which opens
"`verification/ledgers.txt` lists" and that of 2026-12-28 which opens "The
scope of `verification/invariants/ledger.json`"; the rest of both stands.

Each credited row has three receipts in `receipts/` beside its ledger:
`<row id>.run1.json` and `<row id>.run2.json`, two live judgments over two runs
of its lane, and `<row id>.mutant.json`, the judgment that refused its mutant
by the row's own text. Each receipt names the freeze commit, and a credit
speaks for that commit alone.

The change was made at 21:05 UTC, and two validators, neither of them in this
tree, read it at exit 0: `verification 0.2.0`, sha256
`80cbb8759f0c4e2cebf2021e9a193bfa69430ea2719d78ebc3e63f1e7aea6093`, both
ledgers with their receipts and the freeze commit; and `formal 0.1.0`, sha256
`b19b286f6e32af94e3b05195b25d0a0662371273954be10f546526b2be2af6d4`, the ledger
under `formal/`, whose project file names the same commit and that build.

Whoever stores receipts compares, ahead of the validator, the commit that each
one names with the freeze commit, and the digest of the judge that it names
with that of the row judge there; that was done here for all 150. Reason:
`verification 0.2.0` alone passes a receipt that names another commit, and
three receipts of a row that another build of the row judge made.

A change that sets a row to `open` again leaves its three receipts beside the
ledger, as the record of the commit that they name; the next credit takes them
out.

Limit: at the freeze commit the admission read no receipt, so it noticed
neither a wrong one nor a deleted one.

**`formal/project.yaml` pins the same commit and another build of the judge.**
Its `commit` was `dbee3ba01443cd20daa2788bdaa2d5b55b6e7398`, which the owners
of both origins agreed on, and is the freeze commit now: a file that names an
older commit than the ledgers beside it would let a reader take a verdict on
that commit for one on this tree. Its `judge_builds` line named a build whose
sha256 begins `ea3cdb37` and names
`sha256:b19b286f6e32af94e3b05195b25d0a0662371273954be10f546526b2be2af6d4`, the
build that validated `formal/ledger.json` at exit 0 while that file held no
property. Reason: the judge's own rule is that a
check by a build which the file does not pin is no verdict, and no host at
hand had the former build. Both name themselves `formal 0.1.0` for
`aarch64-unknown-linux-gnu`. The new one is built by `rustc 1.99.0` and states
no release of the plugin whose crate it comes from. What else parts the two
builds was not established. What is known since stands in
[the entry on the two properties' verdicts](2027-01-01-0500-suffix-properties-judged-by-tlc.md).

This replaces the pinned commit and build in the entry of 2026-12-23 on that
page that says "The pinned commit is
`dbee3ba01443cd20daa2788bdaa2d5b55b6e7398`". It also ends one cause for no
verdict in the entry of 2026-12-28 there, that the pinned commit "holds neither
module": the freeze commit holds `quint/suffix.qnt` and `quint/attempt.qnt`.
The other causes of that entry were read on the former build. One check with
the new build gave no verdict either. It was adapted from an
earlier form of the target, of 12 steps: it ran on the module `attempt` of
`quint/attempt.qnt`, through a wrapper that sets the model's bound, and with
another witness than the one that the target names now. It ended after 17
seconds with `tool-failure`: that build starts `quint verify` and names no backend, so Quint 0.33.0 takes Apalache 0.62.1, which refused the
model ahead of any search, since a string that it is handed is longer than the
20,000,000 characters it reads. The other model was not run with the new build.
`formal/ledger.json` held no property when that build validated it. Its two
properties have returned to it since and both read `unchecked`: no verdict of
any build stands for either, and the contract stays open. That ended with
[the verdicts of 2027-01-01](2027-01-01-0500-suffix-properties-judged-by-tlc.md),
which stand at another pinned commit than the freeze commit.

**The agreed sentence of a property is wider than what some credited rows
read.** A credit covers the part that the row's bounds name and no more. The
agreed sentence stays, since it is what the row is for. The bounds stand in the
ledger; these rows are the ones whose sentence says most beyond them:

- `d-late-terminal-leaves-recovery-unchanged`: a success that comes behind the
  owner's withdrawal counts nothing as written and publishes nothing. No
  journal byte is read and no recovery runs.
- `d-ended-fill-keeps-its-accepted-writes`: the request is held until each of
  its writes has ended or is proven stopped. The check can not show a buffer or
  an extent that was reused while a write was in flight.
- `d-stale-attempt-on-reused-extent-serves-no-byte`: in two histories the
  extent is taken again behind the held write's end, that write lands once
  more, and the read ends in an identity refusal with no byte. A general rule
  for when an extent may be reused is not read.
- `d-buffer-held-until-its-terminal` and `d-cancelled-command-keeps-custody`:
  the buffer of a read that was cancelled or ran past its deadline. The first
  reads which buffer the next request gets; the second reads counts and not
  which buffer they count.
- `d-closed-release-recovers-intact`: the start behind the crash serves the
  entry and its neighbor with their exact bytes while the removal has not
  landed. No case runs a removal by invalidation, and the placement of a
  promised object of several extents was not checked.
- `i2-nvme-invalidation-across-generation` and
  `i2-hdd-invalidation-across-generation`: one test holds both, on one key.
  That a version which no invalidation covers is admitted, and that the old
  tenure admits nothing, are each read for one version.
- `i4-ebs-checkpoint-chunk-damage-is-local`: a unit whose check fails costs the
  entries that have a row on it, and no others. No unit fails its read.
- `i4-nvme-mixed-sectors-refuse-on-identity` and
  `i4-hdd-mixed-sectors-refuse-on-identity`: each of three blocks, mixed behind
  its first sector so that its checksum still holds, is refused by its
  identity. The other splits are not read.
- `i6-ebs-warm-after-simulated-process-death`: the warm start alone, of the
  treatments that the sentence compares.
- `i6-nvme-warm-behind-a-power-cut`: behind three landings of the eight sectors
  (none, the first four, all) the start is warm: two kept entries hit, an
  invalidated one misses, and the last insert hits only where its block landed
  whole.
- `s2-ebs-acceptance-atomic-unit`, `s2-nvme-acceptance-atomic-unit` and
  `s2-hdd-acceptance-atomic-unit`: the acceptance record is judged over a list
  of units. Every disk of the case has 64 GiB, so the clause on a smaller disk
  is not read.
- `s3-nvme-shared-namespace-refuses` and `s3-hdd-shared-namespace-refuses`: a
  namespace that reports sharing is refused by the record. The end of the
  attach is read as a flag of that record; no attach starts.
