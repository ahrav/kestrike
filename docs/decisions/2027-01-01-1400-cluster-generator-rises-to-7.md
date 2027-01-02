# 2027-01-01. `GENERATOR` of `crates/kestrike/src/net/world_tests/cluster.rs` rises to 7: three changed judgments of the cluster world move a root's draws and candidates

The ruling was made in place of the repository's owner. It follows two
entries under "Tests" in [Decisions](../DECISIONS.md): the entry of
2026-12-28 that opens "Each logical client of the cluster simulation is one
request driver", which raised the version to 5, and the entry of 2026-12-30
that opens "`GENERATOR` of `crates/kestrike/src/net/world_tests/cluster.rs`
names a root's draws and candidates", which states when the version rises.
Both entries stay as written.

**The item of the rule that moved.** Of the three things the version names,
a root's draws and candidates moved. The layout of a root's record and
every profile's minima stand as they were:
`every_profiles_minima_stay_pinned_to_its_generator` of
`crates/kestrike/src/net/world_tests/cluster/tests.rs` pins the same table
of minima under version 7.

**The three changed judgments.**

- The healthy drain holds each invalidate a driver accepted until its
  terminal is collected: `idle` of a partition reads the tracked
  invalidates beside the GETs, the upload and the owner's census. A phase
  that ends with an accepted invalidate outstanding can start its probes
  later than it did, which can change the candidates of later turns.
- A publication and an acknowledged invalidate move a key's floor and earn
  their count only under the endpoint that the key's routing contract
  names (`Checker::routed`). Another owner's decision, and a terminal that
  names no endpoint or a number no owner has, is the routing rule's
  violation, checked where the decision is collected and recorded where
  it is the run's first failure, which can change
  the candidates of later turns.
- Behind a probe upload that its owner refused under storage pressure,
  the probe is credited by a complete read that passed every check at
  that owner or by that owner's own miss. A complete read that the judge
  refused credited it before, and now the probe starts over at the same
  owner behind a wait, which changes which probe step can be a candidate
  of later turns.

The same change judges three more things at the draws a root already had,
and by the entry of 2026-12-30 they leave the version: the outcome an
engine gave a GET whose terminal that outcome supplied is judged as the
engine gave it, a healed probe passes only where each engine at the
probed owner holds no live request and no receive reservation, and a GET that did not complete with the mark of a take and
no record of its bytes fails the rule on an incomplete GET that exposed
none. So do the judgments that hold a terminal to what the run's own
records show of it: an ending of a GET that its driver alone gives counts
only with its cause, under no endpoint and by the time its terminal was
taken; bytes that the record holds under no mark of a take fail; a
complete read is held to the endpoint that the mark of its takes names;
a publication and an acknowledgment count only under a terminal that
holds its admission, and a publication's carries no status; and while
the kept-lease plant's own GET stands, everything else that its owner
keeps is judged. A right driver's run meets none of them with another
result, so no draw and no candidate of a root moves, and the version
stays 7.

**Reason.** The version tells a reader of a bundle which generator drew it.
The worker refuses a bundle of the other version by the executable its
manifest pins, ahead of any replay. Without the rise, two bundles of one
root and one version can differ in their draws, which is the difference
the version is there to name.

**What changes with the version.** The pin of the minima names version 7.
The listing line of the catalog's case prints `generator=7`. The
`transition` of `b-driver-runs-under-cluster-profiles` in
`verification/obligations.json` names version 7 and the roots its cases
run. No root of a case was exchanged for the version: the scans select by
their stated premises, and the live profiles' roots that are fixed in
their cases pass
under version 7. No table of the campaign supervisor that names cluster
profiles, seeds or controls changes.

**Why 7 and not 6.** Builds of this change ahead of its landing called
themselves version 6; `main` never held one, and no bundle of theirs is
evidence. The third changed judgment came behind the first of those
builds, so they were two generators under one number. The landing takes
the next number, and that one rise from 5 to 7 covers every change of
draws and candidates that this change makes. No exception to the rule of
the entry of 2026-12-30 is made, and none is claimed.

**What was compared, and the cost.** The comparison was made by a build
that called itself version 6 and held the first two of the three changed
judgments. In process, under the counts of the crate's sample manifest,
its runs were compared with version 5, and some of them moved: runs of
the swarm family outside its wrong-owner control, each run of
`cluster-wrong-owner`, and most of `cluster-swarm-wrong-owner`. No
compared run of `cluster-broad`, `cluster-pressure`,
`cluster-long`, `cluster-extent`, `cluster-stale-read`, the late controls,
`cluster-version-end` or the ordering controls moved. Every bundle's
digest changes, since the configuration record names the version. The
drain can delay a swarm run's probes: of `cluster-swarm` roots 1 to 80, more
of that build's runs end at the turn limit than did under version 5.

**Limits.** The comparison is of one worker and of those roots, in process
and not through the supervisor, and of a build that called itself version
6. No sweep was run under version 6 or under version 7 for this decision.
