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

Limit: the admission of this tree reads no receipt, so it notices neither a
wrong one nor a deleted one.

**`formal/project.yaml` pins the same commit and another build of the judge.**
Its `commit` was `dbee3ba01443cd20daa2788bdaa2d5b55b6e7398`, which the owners
of both origins agreed on, and is the freeze commit now: a file that names an
older commit than the ledgers beside it would let a reader take a verdict on
that commit for one on this tree. Its `judge_builds` line named a build whose
sha256 begins `ea3cdb37` and names
`sha256:b19b286f6e32af94e3b05195b25d0a0662371273954be10f546526b2be2af6d4`, the
build that read this tree at exit 0. Reason: the judge's own rule is that a
check by a build which the file does not pin is no verdict, and no host that
reads the tree has the former build. Both name themselves `formal 0.1.0` for
`aarch64-unknown-linux-gnu`. The new one is built by `rustc 1.99.0` and states
no release of the plugin whose crate it comes from. What else parts the two
builds was not established.

This replaces the pinned commit and build in the entry of 2026-12-23 on that
page that says "The pinned commit is
`dbee3ba01443cd20daa2788bdaa2d5b55b6e7398`". It also ends one cause for no
verdict in the entry of 2026-12-28 there, that the pinned commit "holds neither
module": the freeze commit holds `quint/suffix.qnt` and `quint/attempt.qnt`.
The other causes of that entry were read on the former build. One check with
the new build gave no verdict either: on the module `attempt` of
`quint/attempt.qnt` it ended after 17 seconds with `tool-failure`. That build
starts `quint verify` and names no backend, so Quint 0.33.0 takes Apalache
0.62.1, which refused the model ahead of any search, since a string that it is
handed is longer than the 20,000,000 characters it reads. The other model was
not run with the new build. So `formal/ledger.json` still holds no property,
and its contract stays open.

**The sentence of a property is wider than what some credited rows read.** The
credit covers the part that a row's bounds name and no more. The owner's
sentence stays, since it is what the rows are for. What each of these rows
shows is narrower:

- `d-late-terminal-leaves-recovery-unchanged`: a success that comes behind the
  owner's withdrawal counts nothing as written and publishes nothing. No
  journal byte is read and no recovery runs.
- `d-ended-fill-keeps-its-accepted-writes`: the request is held until each of
  its writes has ended or is proven stopped. Whether a buffer or an extent was
  reused while a write was in flight is not read. In
  `d-held-write-extent-refuses-reservation` and
  `d-write-right-holds-its-extent`, none of the reservations that were tried
  overlapped a held extent.
- `d-stale-attempt-on-reused-extent-serves-no-byte`: a stale landing serves no
  wrong byte at a hit behind the reuse. When the extent may be reused is not
  read.
- `d-closed-release-recovers-intact`: no case runs a removal by invalidation,
  and the placement of a promised object of several extents was not checked.
- `i4-ebs-checkpoint-chunk-damage-is-local`: units fail their check; none fails
  its read.
- `i4-nvme-mixed-sectors-refuse-on-identity` and
  `i4-hdd-mixed-sectors-refuse-on-identity`: one split of each of three blocks,
  behind the first sector, with a mix that keeps the checksum.
- `i6-nvme-warm-behind-a-power-cut`: three landings of the eight sectors: none,
  the first four and all.
- `s2-ebs-acceptance-atomic-unit`, `s2-nvme-acceptance-atomic-unit` and
  `s2-hdd-acceptance-atomic-unit`: every disk of the case has 64 GiB, so the
  clause on a smaller disk is not read.
- `s3-nvme-shared-namespace-refuses` and `s3-hdd-shared-namespace-refuses`: the
  end of the attach is read as a flag of the record. No attach starts.
