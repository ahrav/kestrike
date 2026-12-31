# 2026-12-31. A change of the host report's schema moves the readers first, in two builds

A change that raises the schema of the host report (`SCHEMA` in
`crates/kestrike/src/failover/report.rs`) rolls out by the rule below. Step 10
of `docs/runbooks/failover/RB-activation.md`, which asks a change for the
rollout of a later schema, names this file. The file owns the words, and the
deploy gate stays as it is: this decision changes no production line.

## The rule

1. **The readers move first.** A change that raises the report schema lands
   in two builds, also where it adds a label and no byte. Each of the two
   reads the new schema beside every schema that the deployment's hosts
   write; the first still writes the old one, with no label and no value that
   the old one lacks; the second writes the new one. Ahead of the `Start` of
   the second build's wave, the release and deployment evidence shows that
   the zone's readers of reports, the zone's loop and each host build that
   runs or can start among them, read the new schema; without it the `Start`
   is not sent: step 11 of RB-activation withholds a send without current
   evidence. The gate then lets no restart onto the second build go while
   the loop, or a host in its view by its fresh report, runs a build that
   does not read the new schema, or while the build of a host in its view is
   not known; a host under an unreleased restart of its own is excepted until
   that restart is released or a report of another boot of the host names a
   build, which does not show that the planned restart ran.
2. **A reader** accepts a report of each schema of its range (`READS`) under
   that schema's own layout and label tables. For any other it stops at the
   schema field, ahead of the writer and the tag. The zone's loop counts that
   refusal (`zones.events.refused.schema`), once for a run of equal refused
   reports of a host, accepts none of those bytes and does not renew the
   report it holds of that host; once that report is older than the loop's
   fresh window, the gate reads the host without a fresh report.
3. **The deploy gate is the one enforcement on a wave.** It installs no
   release by a `Start` or a `Rollback` whose target writes a report version
   that its own build does not read, none between two builds of which one
   does not read the other's reports, by the sets the release lists and as
   fresh reports name the builds, and none whose named build the release does
   not list: it turns down the command that would install one. An identical
   copy of the command at the gate's highest decided order gets the answer
   saved for it, and a command for an earlier color of the installed release
   can be accepted with no install and no walk of the formats. While a wave
   is engaged, a fresh report that names a build which fails the comparison,
   or one that the release does not list, is a cause of a halt, and an
   earlier cause wins. To pass this comparison admits no wave by itself, and
   the gate judges no landing and no install outside a wave.
4. **A rollback runs the order backwards** under the same comparison: the
   writers go back first, the readers last and the zone's loop last of all.
   No step goes from the writer of the new schema straight to a build that
   does not read it. No deploy gate holds the loop's own step back:
   RB-activation can withhold the install of a reconciler executable, and
   RB-rollback puts the loop's return last. A loop that goes back to the
   first build still reads the new schema; one that goes back, ahead of its
   writers, to a build that does not read it refuses their reports, as
   sentence 2 states.

**A host with no fresh report.** The gate passes such a host over at the
command and may accept it. While a host in the gate's view has no fresh
report that names a build, and no unreleased restart of its own excepts it as
sentence 1 states, the gate admits no restart of the wave and no retry of
one, and the loop sends no new copy of a restart's request. A restart can
still go beside an excepted host, within the host cap. For each restart the
loop sends no new copy of its request unless the fresh report of the
restart's own host names a build, and a copy already in transit is untouched.
Once a fresh report names the silent host's build, it is compared as sentence
3 states. Silence is no proof that a host reads the new schema. Step 11 of
RB-activation reads two things of a host and compares each apart: the build
the host is judged by, which is the digest that its report carries or, where
no build that seals a report has run there, the build that its deployment
starts there to seal its first report; and the builds that its deployment
record names as able to start there. The digest of a report that is no longer
fresh is stale, not missing. The gate gets no new answer that turns a `Start`
or a `Rollback` down for silence.

## Reasons

A reader that meets a schema outside its range accepts no report of that
host. A refused report leaves the report that the loop holds for the host's
current boot usable while it is still fresh. Once that report is older than
the window, the loop holds no fresh report of the host: the gate refuses each
admission that needs one and can verify no restart of that host. With the
readers ahead, no host of a wave reads without a fresh report to its zone's
loop only for the schema it writes, which is the invariant step 10 asks for.
A label is no exception, since a reader selects each label from the tables of
the report's schema, and a reader whose range ends below the new schema
refuses a report of it whole. The gate already compares the report's row of
two builds, in both directions, so the order needs no second check, and a
second one could differ from the first. Silence stays unjudged at the command
because no restart of the wave is admitted, and no new copy of one sent,
while the build of a host in the gate's view that no restart of its own
excepts is unknown, and a fresh report that names the host's build is
compared as sentence 3 states; a refusal for silence would be an answer that
shows nothing of the silent host's build.

## What it gathers and narrows

The order stood in dated entries of `docs/DECISIONS.md` before this file.
The entry of 2026-12-23 that opens "The host report stands at schema 6"
states it for step 10 by name: readers first, then the senders. The entry of
2026-12-26 that opens "A step of a format of the deploy gate's table" names
the two staged builds. The entries of 2026-12-29 and 2026-12-30 that open
"Report schema 15" and "Report schema 16", with the two of 2026-12-30 that
open "This build writes report schema", state the rollout of the last two
steps, readers first. The entry of 2026-12-29 that opens "The host report
stands at schema 14" states none: that step brought its reader and its
writer in one build.

Three of those entries hold a clause on step 10's mark, each a part of a
sentence, and this file takes the place of those clauses alone. The entry of
2026-12-23 says that "step 10's mark stands until that migration lands". The
entry of 2026-12-29 on schema 14 says that step 10 "keeps its mark and holds
the open question of that rollout". The entry of 2026-12-29 on the recorded
format breaks says of the link's step from 14 to 15 and of the report's step
from 13 to 14 that their two rows "name the open question of step 10". No
such migration has landed. The mark waited for a stated rollout, and the rule
is written here, so the mark leaves step 10 with this file. The confirmation
of step 10 by a person stays, and the rest of each entry stands.

This file narrows the entries on the recorded format breaks for the report
alone. Those of 2026-12-28 and 2026-12-29 let a later step of the report
read `Owed` until a shipped build constructs a host gate, and ask from then
on that a step which `compatible` refuses take two staged builds or an
operator's crossing, as the entry of 2026-12-26 describes them. From this
file on, no later step of the report schema is excused by an owed row or by
an operator's crossing. The recorded breaks of the report up to the step from
13 to 14 closed with no migration, as those entries state: their rows keep
reading `Owed`, which opens no obligation. Every other family keeps its
entries, and those entries stay as written.

The link between an owner process and its host's agent is no part of this
rule. It is a family of its own (`Family::Link`) and keeps its own entries.

The operators' alarm evaluator reads host reports too, by the report
contract and the alarm catalog of a build
(`crates/kestrike/src/failover/report/alarms.json`). Ahead of the second
build the deployment needs a working pair: an evaluator whose reader reads
the new schema, with a catalog whose rows fit a report of it. The first
build's contract reads the new schema, and a guard of its catalog may name
each schema that the contract reads, while the catalog's pin stays at the
schema that build writes; that shows no pair at work in a deployment.
RB-activation still blocks the switch of the evaluator's build or of its
catalog, by the mark of its step 5. The gate does not compare the evaluator
or its catalog.

## From when it binds, and what ends it

The rule binds from the landing of this file on, with no exception while no
production build seals a report.

A later decision file that replaces it ends it, decided by the owner, by the
runbook's owner, by the persons of step 13 of RB-activation, or in the
owner's place. The rule is asked again where the gate stops comparing the
report of two builds, where a build that seals a report ships ahead of the
rule's cases, where a schema cannot be read by any build ahead of its first
writer, where the gate's own build is no longer the reader of the zone's
reports, or where a line that carries a sentence stops doing what it says.

## The lines that carry it

Under `crates/kestrike/src/failover/`: `own_build`, `formats`, `Gate::start`,
`Gate::host_halt`, `Gate::unknown_build` and `Observation::report` in
`rollout/gate.rs`; `compatible` in `rollout/formats.rs`; `authenticated`,
`decode` and `tables` in `report.rs`; `Events::refused` in
`report/status/events.rs` and `Memory::refused` in `report/status/build.rs`;
`ReportMemory::refused` in `zone_loop/evidence.rs`; and the fresh window in
`zone_loop/deploy.rs`.

Cases under `rollout_tests/`, `zone_loop_tests/` and `report/` hold those
lines. Those of `rollout_tests/report_step.rs` hold the gate's comparison of
a reported build with the report's row alone apart, at the command and at the
halt. The case
`each_side_of_a_report_step_from_14_to_15_on_reads_what_the_other_writes` of
`rollout_tests/landed.rs` holds the two recorded rows of each step of the
report from 14 on to read each other's writes, with every other row equal: it
compares the rows of the list of breaks and not the builds of their time.

No check holds a change to bring its evidence ahead of the `Start`, or the
evaluator's reader and catalog ahead of the second build. Review checks the
plan that the change states. The person of step 10 confirms it where that
step applies to the change or is taken again, and step 11 withholds a send
without current evidence.
