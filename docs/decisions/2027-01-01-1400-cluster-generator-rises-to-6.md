# 2027-01-01. `GENERATOR` of `crates/kestrike/src/net/world_tests/cluster.rs` rises to 6: two changed judgments of the cluster world move a root's draws and candidates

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
of minima under version 6.

**The two changed judgments.**

- The healthy drain holds each invalidate a driver accepted until its
  terminal is collected: `idle` of a partition reads the tracked
  invalidates beside the GETs, the upload and the owner's census. A phase
  that ends with an accepted invalidate outstanding starts its probes in a
  later turn than it did, so the turn in which the phase heals moves, and
  every draw behind that turn with it.
- A publication and an acknowledged invalidate move a key's floor and earn
  their count only under the endpoint that the key's routing contract
  names (`Checker::routed`). Another owner's decision, and a terminal that
  names no endpoint or a number no owner has, is the routing rule's
  violation where the decision is collected. A run under the wrong-owner
  key function ends there, ahead of the read that failed it under version
  5, so its draws end sooner.

The same change judges three more things at the draws a root already had,
and by the entry of 2026-12-30 they leave the version: the outcome an
engine gave a GET is judged as the engine gave it, a healed probe reads
the request census and the receive reservations of each engine at the
probed owner, and a GET that did not complete with the mark of a take and
no record of its bytes fails the rule on an incomplete GET that exposed
none.

**Reason.** The version tells a reader of a bundle which generator drew it.
A bundle of version 5 at a root that one of the two judgments moved does
not replay under them: the replay leaves the tape where the phase heals
later or where the run ends sooner. Two bundles of one root and one
version would then differ in their draws, which is the difference the
version is there to name.

**What changes with the version.** The pin of the minima names version 6.
The listing line of the catalog's case prints `generator=6`. The
`transition` of `b-driver-runs-under-cluster-profiles` in
`verification/obligations.json` names version 6 and the roots its cases
run. No root of a case was exchanged for the version: the scans select by
their stated premises, and the roots that are fixed in their cases pass
under version 6. No table of the campaign supervisor that names cluster
profiles, seeds or controls changes.

**What was compared, and the cost.** In process, under the counts of the
crate's sample manifest, 374 runs were compared between version 5 and
version 6, and 91 of them moved: 61 of the swarm family outside its
wrong-owner control by the drain, each of the 12 of `cluster-wrong-owner`
by the routing judgment, and 18 of the 24 of `cluster-swarm-wrong-owner`
by both. No compared run of `cluster-broad`, `cluster-pressure`,
`cluster-long`, `cluster-extent`, `cluster-stale-read`, the late controls,
`cluster-version-end` or the ordering controls moved. Every bundle's
digest changes, since the configuration record names the version. A swarm
run takes more turns where an invalidate is outstanding at a phase's end:
of swarm roots 1 to 80, four more end at the turn limit than did under
version 5.

**Limits.** The comparison is of one worker and of those roots, in process
and not through the supervisor. No sweep was run under version 6 for this
decision.
