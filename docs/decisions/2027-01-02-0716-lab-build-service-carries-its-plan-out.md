# 2027-01-02. In a lab build the zone reconciler service carries its plan out, behind a setting of its file, four premises of its start and one record of the zone's acting loop; while its build writes no loss fence's mark it plans and does not act

A build under the lab cfg `kestrike_lab` compiles an acting start of the
service (`crates/kestrike-reconciler/src/act/`). For a configuration
that holds the optional member `lab_acts`, and a start whose premises
hold, each round calls the zone loop's `actuate` once, behind its survey
and with that survey. A build without the lab cfg compiles no call of
the actuation, no gate constructor and no sender of a provider's
writing call, and refuses a file that holds the member at each word
that loads it. [The reconciler guide](../agents/reconciler.md#the-acting-start-of-a-lab-build)
states the setting, the lines and the procedure.

This narrows the entry of 2026-12-28 on the first shipped service that
opens a deploy phase, under "Failover rollout" in
[the decisions page](../DECISIONS.md). That entry's case,
`the_service_opens_no_deploy_phase_and_calls_no_actuation`
(`crates/kestrike-reconciler/src/status_tests.rs`), now admits one call
of the actuation, in `act/lab.rs`, which `act/mod.rs` declares behind
the lab cfg, and fails for every other source that names it and for
every source that opens or rebuilds a deploy phase or queues a command
of the deploy gate. The three parts that entry asks of a shipped
service are not built here: the acting start is no shipped service, it
opens no deploy phase, and an actuation of a loop with no open phase
sends no action of the gate (`ZoneLoop::deploy` in
`crates/kestrike/src/failover/zone_loop/deploy.rs` returns where the
loop holds none).

The choices, each with its reason.

1. The setting is a member of the configuration file and no variable or
   argument. Reason: every other input of the service stands in that
   file, and a build that cannot act refuses the member by name, so a
   file written for a lab build does not start a shipped build as a
   planner that its operator takes for an acting one.
2. A start acts only where four premises hold: the build writes the
   loss fence's mark, the service has a source of host reports, it has
   a judgment over the words of the zone's hosts, and the assignment of
   its own host names its zone. The program reads the first from the
   kernel crate's reading and the second and third from what it
   installs. Reason: each is a premise of the fence that the loop
   cannot check for itself, and a value that a file could set would be
   a way to act without it. No build outside the kernel crate's tests
   writes the mark, so the service plans and does not act: the start
   names every premise it lacks, and its first round ends with the line
   of a round that is not carried out, which names the missing mark. On
   this tree the program lacks the first
   three in every build, so it plans in every build.
3. The standby gate comes from the qualification of the service's own
   host's assignment, and `LabQualification` keeps its form. The
   service reads the host key once, for the verification. Reason: the
   qualification's type and constructor are held to their text by the
   closed-gates rule, and the assignment already names the zone.
4. A round is carried out whole or not at all. It is held where a
   host's word does not hold for the round's directory, where the
   directory lists a disk or a listed shard has no record of shared
   reach, where its plan holds a step of a shard that the service's own
   host owns, and where its plan holds a volume that no word names.
   Reason: a partial round would act on a zone whose premises it has
   just read as broken.
5. The start creates no volume and hands no request to an owner host.
   Its provider refuses every layout, so a step that would create
   stays at the loop's alarm, and its sink answers each request as not
   acknowledged. Reason: this start is the takeover's road alone, and
   each of those answers is one that the loop already handles.
6. One record of the store, `acting#<zone>`, names the host whose loop
   acts for the zone, and a round's first act stands behind the round's
   own acknowledged exact-version write of it
   (`crates/kestrike/src/failover/acting_loop.rs`,
   `crates/kestrike-reconciler/src/act/holder.rs`). A loop that reads
   another host's number plans; it takes the zone over only in the
   first round of a start whose `takes_over` names the very holder.
   Reason: without it nothing built parts two hosts' acting loops. No
   reading of time takes a zone over, since no clock of this tree
   bounds a stopped loop's last call.
7. Two rules of an acting start stand beside the first premise, and
   neither replaces it. A round in which a listed shard holds a receipt
   of a later generation than its record is not carried out, whole,
   under a hold or not. And the start's own adapter turns down, ahead
   of the provider, the detach that the witness of a displaced instance
   asks for, the request of a replacement's own fence, and answers that
   the outcome is unknown (`Witness::loss_fence` in
   `crates/kestrike/src/failover/zone_loop/sources.rs`, `Effects` in
   `crates/kestrike-reconciler/src/act/lab.rs`). Reason: a loop that
   detached for such a fence in a build that writes no mark would wait
   under the fence's alarm with the owner's volume taken from it. What
   the two rules do not reach: a leftover's detach of an instance that
   a retired volume still lists behind a replacement whose receipt has
   ended, and the detach behind an end that a loss fence wrote. Both go
   on from an earlier writer's loss fence, both go through the adapter
   as a takeover's detach does, and the first premise alone keeps a
   round from them.

Forms not taken. A claim word in the zone's census would change a
format that stands. A key of the record in the store client would
reach every match on the client's keys and would ship in a build that
never reads it, so the service reads and writes the record through a
second handle of the exchange its table opened, and the kernel crate
holds the codec alone. A family of the declared format set would change
the set's own stored form; a lab build declares the record in its
`--version` answer, as it declares its configuration and its status.

Limits. The record does not stop a request that has left: a round of
the former holder that began ahead of a takeover can still act for as
long as one tick and one call last, so the person's check that one
reconciler runs for each zone stays, and the guide has the former loop
stopped first. No lane builds the acting start's cases
(`crates/kestrike-reconciler/tests/acts.rs` and the unit case of
`act/lab_tests.rs`): they run by hand under
the lab cfg. Only the kernel crate's test build makes the witness of a
displaced instance, so the unit case gives the adapter's rule that
witness's answer, and the kernel crate's cells hold the answer to each
kind of witness a loop hands out. Those cases give the report source, the words' judgment
and the fence mark's premise as values; no run on this tree shows a
build that writes the mark into a receipt, a report source of the tree,
or the program going on with every premise read from its own build. No
case stops the service's process in the middle of a road and starts it
again: that rests on the zone loop's cases of a loop with an empty
memory.
