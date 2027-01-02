# 2027-01-01. The order of builds for a held load's final status gets no mechanism of its own

The entry of 2026-12-20 in [Decisions](../DECISIONS.md) that opens "A
bring-up held on a warm load that ended `Collided`" asks for one order of
builds: every host agent and every zone loop runs the readers of a held
load's final status before an owner runs its writer, and on a rollback the
owners go back first. It says: "Nothing enforces that order: the link's
version and the report's schema are unchanged". That sentence was true of
its day. It ended with later steps of the two numbers, which other changes
made and none of them for this order.

Decision: the order gets neither a capability that a build advertises nor a
step of either number. Reason: the checks that stand already refuse each
pairing of this build with a build of `main`'s history that lacks the
readers, so neither would refuse one such pairing more.

What holds the order. No tree of that history without the readers
(`VolumeEntry::held_unrefused_load`) reads a link version above 8 or a
report schema above 8. This build's owner writes link version 17 and its
agent seals report schema 16.

- An agent of such a tree refuses every status of this build's owner at the
  version check of the link's decoder, and a zone loop of such a tree refuses
  every report of this build's agent at the schema check of the report's.
- At this build's deploy gate no new installation passes on a comparison that
  failed. A `Start` or a `Rollback` that would install a release has its
  target compared with each build that a fresh host report names, and the
  format rule, `compatible`, fails this build beside a build of such a tree by
  the link and asks the report both ways. A check that the gate asks earlier
  can refuse the command first. The copy of an accepted command can be
  answered `Accepted` with no comparison, and that answer installs nothing.
- For the zone loop, `own_build` compares the target with the build that runs
  the gate, and no new installation passes whose target seals reports that
  build does not read. A rollback takes the same rule.

What that rests on:

- The two figures 8, read from every commit that
  `6c363066957a348039ba304ecfe12853ba6bd0d0` reaches.
- The relation of this build's numbers to them. At that commit it reads link
  versions from 10 and report schemas from 9, both above 8, and writes one
  version of each. A later step of what it writes leaves the relation as it
  is. A floor lowered to 8 ends it for that floor alone: a build that reads 8
  at most still refuses what this build writes.
- The format sets that a release lists, each build's own. The format
  comparison record that step 1 of `docs/runbooks/failover/RB-wave.md` reads
  ties each set to its artifact. The gate compares the sets as they are
  listed, and no code checks one against its build.
- Two cases, `a_build_at_link_version_8_is_refused_beside_this_build` and
  `a_build_at_report_schema_8_is_refused_beside_this_build`, over format sets
  built by hand. No run of two builds stands behind this entry.

What is not held:

- Two builds that both lie under this build's floors. For an agent that is a
  matter of the link version and for a zone loop of the report schema, so the
  span is no one pair of numbers. Trees with the readers and trees without
  them wrote the same numbers there, and the numbers do not tell them apart.
  Where an agent without the readers runs there beside an owner that hands
  such a status over, the one reading that errs toward an admission, which
  the entry of 2026-12-20 states, is still open.
- The restart order inside a host, and an owner started outside a wave. The
  gate reads the build that a fresh report of a host's agent names, and no
  build of an owner process or of a host without such a report, so step 1 of
  `docs/runbooks/failover/RB-wave.md` and of
  `docs/runbooks/failover/RB-rollback.md` ask for the order, and no code
  holds it. To hold that restart order and an owner started outside a wave is
  left to a later change.
- The reconciler service's running build ahead of a release's first `Start`.
  The wave's runbook asks for it, and no code holds it.
