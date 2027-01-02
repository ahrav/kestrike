# RB-shard-unserved: a shard that nobody serves

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 60 |
| Status | DRAFT |
| Outcome | Each shard past the unserved bound has the runbook of its cause open, or is escalated with its records retained. This procedure changes nothing. |
| Applies to / excludes | A shard whose record stands and whose owner has served nothing for longer than the bound, whatever its class. Excludes a shard whose clock stands still, and a shard whose record stands in a store that no reconciler reads, as a lab owner's file store in its state directory is: no `status.json` holds a row of it, and the owner's word `status` is its read ([RB-activation](RB-activation.md)). Six inputs stop it: a warm-up (`warm-up-unended`), a directory that the loop did not admit (`sources-unread`), a zone with no fresh host report (`host-silent`), an unread record (`store-unread`), which is the zone's census for every shard of the zone and for one shard its own record, its active volume's, its spare's, its replacement receipt or that receipt's volume, a failed read of its owner's report, and a refused report of its owner (`report-forged` for its tag, `report-schema` for its schema). The last four, a failed read of the zone's census aside, do not stop it for a shard whose own record reads and names an owner whose host is gone, while the last survey that could tell read the store table as this zone's. Where that survey read the table as another fleet's, or none could tell yet, a zone with no fresh host report and an unread record beside the shard's own do not stop it either, on each survey whose read of that owner's report was answered and not refused; an answer that no report stands is such an answer. No other row names two of them: a failed read of the owner's report while the last report is still fresh, and a report refused for another reason than those two. |
| Entry conditions | Alarm `shard-unserved`, or a shard row of `status.json` whose `unserved_past` reads true. |
| Global abort | A step would act: every act is a step of the runbook that step 2 names. |
| Required access | `{state_dir}` on `{reconciler_host}`; for the journal lines of step 4, membership of a group that reads the system journal on that host (`systemd-journal`, or `adm` where the host grants it); `{store_read_role}`; `{report_viewer}`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` executes. |
| Verification | The shard row reads `unserved_us` null on two documents in a row that are of the same run as the document that showed the count and carry its `directory_version`, whatever its class; or, where the run or the version changed or no document showed the count, the record's owner passes [the serving check](README.md#the-serving-check) (step 4); or the runbook step 2 named holds the shard; or the escalation is acknowledged. In a service with no source of host reports a number that stands passes no row, also where that check passes: one of the last two ends it. |
| Escalation | `{escalation_owner}` |
| Entry points | `shard-unserved` (page). |
| Evidence | The shard rows, the records read and the runbook opened, in `{evidence_store}`. |

## What the code does

A client whose shard nobody serves reads the origin, so no byte is wrong while this page stands. The page says that
the shard is down for longer than the longest repair the zone loop completes alone.

The page needs a source of host reports for every shard but those whose owner's host is retired and down, and the
reconciler service of this tree installs none (`NoReports` in `crates/kestrike-reconciler/src/run.rs`). Its warm-up does
not end in a run whose every admitted directory listed a host in the zone: no clock runs there, and the page cannot
fire. In a run that admitted a directory with no host in the zone the warm-up can end, and the clocks that run then are
those of the shards whose owner's host the directory lists as retired and whose instance the listing shows shutting down
or terminated, stopping or stopped for at least `stopped_dwell_us`, or absent from `absent_ticks` complete listings in a
row. They run while the last survey that could tell read the store table as this zone's. In a service with a source of
host reports they run also on each survey whose read of that owner's report was answered and not refused, whatever the
table read as; the service of this tree has no such answer, since its source answers for no host. A survey can tell
whose the table is where it reads the census, where the store answers each of its reads of a listed shard's records and
of its page 0 and each read of a volume's record or a receipt by which it judges their volumes, an absence and bytes
that do not decode among the answers, and where, of the listed shards whose records it read whole, a live attach entry
of an active volume's record binds an instance. What its count of unnamed volumes, its pass over the directory's disks
or its restart read leaves unanswered changes nothing of that. The table is this zone's where the directory lists one of
those instances in the zone, another fleet's where it lists none. On every other survey the last such reading stands.
While no survey of the run has read the table as this zone's, a shard of this zone whose owner's host is gone does not
count at a loop time at which no read of the owner's report was answered, and a refused report is no answer. Its row
then reads `unserved_us` null, also beside `holds.warm_up` false, and no page comes for it: do not take that null for a
served shard. Where the table is another fleet's and the last such reading ahead of a shard's listing was as this
zone's, the page can be for a shard of that fleet.

The loop keeps one clock a shard (`failover/zone_loop/unserved.rs`). The shard is served while the last report of its
record's owner is fresh and holds a serving entry, with no refusal and nothing withheld, for the active volume at the
record's tenure. An owner that is lost, parked, starting, recovering or withdrawn, that withholds, that the directory
leaves out, or whose report holds no entry for the shard, does not serve. The clock starts at zero with the first
survey that reads the shard down. Each later survey that reads it down adds the time since the last survey that read
it, served or down, and at most the fresh window. The clock keeps its count when the record changes its owner, and
ends on the survey that takes the owner's 30th report in a row on which a survey read the shard served, with no survey
between them that read it down: 300 s of reports at the default report period, whatever the tick. A survey that reads
the shard served on a report that it held already counts nothing and breaks nothing. A shard whose owner seals fewer
such reports between two outages adds them up. A shard whose owner seals 30 of them inside each bound raises no page,
however long that lasts. At a tick below the report period (`tick_us` under `report_period_us`), one owner that comes
back and goes again can page at each return: those pages are of the same shard, whose `unserved_us` goes on from where
it stood. An owner that rolls with no standby named restarts 50 s or more apart, or twice in 50 s behind failed writes
of its metadata area ([How a tenure ends](../../sizing.md#how-a-tenure-ends)), so no 30 such reports stand between two
of its restarts at the default report period of 10 s: each survey that reads the shard down inside a restart adds its
tick to one count, and about 109 such surveys, 90 minutes of rolls at the soonest, raise this page for a shard that
served between them, on a shard of single reach as well. A tenure of every reach takes its journal's units and its
checkpoint slots again behind its own completions, so an owner rolls that often only where each of its tenures meets a
write of its metadata area that ends without a success the device posted, as on a volume that refuses writes (the row
`handoff-due` of [RB-route-deploy](RB-route-deploy.md)): an owner whose device answers, on a volume of kind `ebs` with
no standby named as well, restarts for no load of its own and adds nothing to this count. Its class row tickets an
outage that lasts the row's window, where the class has one: `shard-blocked`, `shard-recovering` and `shard-silent`.
No row counts the class `Withdrawn`, and none counts a row that reads `Served` while its owner withholds. No ticket
names such a shard by its class: its row's `unserved_us` shows each outage, as a number from the outage's first survey
until the survey of the owner's 30th serving report in a row.

The clock reads the owner's report and no client's. Behind a takeover, a planned handoff or a drain the shard's
new owner is another process on another host and answers at another address, and a client process reaches the
hosts that its one slot lists and no other
([the hosted client's guide](../../agents/hosted-client.md#one-owner-a-process-and-what-one-owner-holds)). So
once the new owner's entry reads serving, the zone reads the shard served and this page stays silent, while each
client process whose slot does not list the new owner reads nothing of the shard. No row of the alarm catalog reads a
client's state. One ticket fires in this state: `owner-stalled`, once the new owner's `entries.served` showed no
rise over six reports, and it fires on an idle owner too
([RB-blocker](RB-blocker.md#step-t1-confirm-the-stall)). The sign that tells the two apart stands at the client,
where the former owner's process is gone or has closed its endpoint: a get the client
sent ends `Failed` with status 19 and no endpoint when its retry ladder runs out, 693 ms behind its first send
under the shipped values, or `Expired` at its caller's deadline where that comes first; a client process started
behind the move holds no session, and each of its requests ends `OwnerUnavailable` unsent. The state lasts until
the client process is started toward
the new owner, a second client process stood ready toward it, or the shard returns
([RB-handoff](RB-handoff.md) step C1).

The shard can be served at the moment you read the page. The page then stands for outages that added up, or for one
that has just ended, and the shard can go down again. Its row reads `unserved_past` false, and `unserved_us` keeps the
counted time until the survey of the owner's 30th serving report in a row.

A store that no host can read can move a shard on its host's own word. For a shard whose record names a standby on
another host, the owner's host reports itself unhealthy in its heartbeat (HOST-HEALTH in `host/agent.rs`) while its
owner process holds, and from the third or a later start that comes more than 60 s (`RESTART_GRACE_US`) behind the
first where each start ends on a failed record read. Two holds leave the bit as it stands: one of a shard that this
host took over and has not served since ([RB-blocker](RB-blocker.md#a-held-owner-on-a-live-host)), and one whose
status carries the withdrawal label `suspend` in an entry of its own
([the health bit of a host](RB-blocker.md#the-health-bit-of-a-host) states which entry that is).
A standby whose agent is built with no sync period nominates on that declaration
while its own record reads fail as well: its detector reads heartbeats and probe votes, and its last accepted sync
names its targets. The standby's agent sends a fresh witness each detector window. Through the outage the
standby's role read fails and no takeover starts.
Once the store answers, a takeover ends `unfenced` while the owner's attach stands, the standby's
report states the nomination, and the zone loop ends that attach: the shard can move once the fence's mark stands
([RB-store-degraded](RB-store-degraded.md#what-the-code-does-during-an-outage)). The shard's clock counts from the
first survey that reads the record again until its new owner serves. While three
declarations stand at one standby's detector (`SELF_SUSPECT` of `host/agent.rs`), that standby's own among them, a
declaration nominates there only with votes of a second observer class, and the host agents are the one class of a
deployment (DECLARED-BRAKE in `failover/detect/host.rs`). Those hosts' shards count here in the same way until fewer
than three stand: a host whose heartbeat reads healthy again, or that sends none for the onset count of windows,
leaves the count ([RB-blocker](RB-blocker.md#a-held-owner-on-a-live-host)).

A standby's agent that is built with a sync period holds such a nomination while its own record syncs fail, and for
60 s (`RESTART_GRACE_US`) behind the first sync it accepts again.
An owner that serves inside those 60 s keeps its shard.
The agent takes its syncs from its caller, which hands it the records of one read that returned every record it asked
for and no sync for a read that failed, also for one record (`Inputs::sync`); a caller that hands a short or an old
slice ends the gap. The one agent that a program of this tree builds, the supervisor's, takes no sync, so the change
that hands an agent its syncs states their period (`WatchBounds::sync`) and keeps that rule.
The hold has six limits.
An owner whose recovery ends later than 60 s behind the standby's first accepted sync can still lose its shard.
Behind a store that fails again and again the hold ends 120 s behind the first sync that the standby accepted behind
its first gap, and the standby's nomination then stands.
While the standby's syncs fail the hold has no bound of its own: that standby takes over no host that declares itself
failed for as long as its own reads fail, and it still takes over a host that falls silent.
An agent whose own reads fail for 37 minutes or more beside a process that can write makes a second change that the
loop counts as a first: the loop's count of a shard's moves returns to zero 3,600 s behind the last one
(`MOVE_WINDOW_US`).
A nomination that the standby's report stated ahead of the gap can still move the shard: the loop acts on that
report's refusal while it is no older than the loop's silent window, and a takeover behind the loop's end of the
owner's attach asks for no further witness.
The restarting host reports itself unhealthy with the hold as without it, so the loop can name another standby for
each shard that host stands by for (the state `StandbyUnhealthy`).

The bound is `ZoneBounds::unserved_us` (`failover/zone_loop/config.rs`): one silent window, 63 s for a restart, three
detach settle times for a takeover's fence, and one more silent window. At the default configuration it is 1083 s, 18
minutes and 3 seconds.

A survey reads the shard where it reads the owner's report and each record that it asks for the shard: the shard record,
the records of the active volume and of a spare, the replacement receipt, and the record of the volume that a receipt of
a later generation created (`ZoneLoop::shard_records` in `failover/zone_loop/observe.rs`). On a shard of single reach it
asks for that last record under a receipt that states the volume as created: under one at `Open` or `Issued` no volume
is recorded yet, and the record that the create left on a listed disk is read with the listed disks, whose failed read
stops no clock. A failed read of one of them stops the clock of that shard, since a survey that lacks a record cannot
say which volume the owner has to serve. One case differs: the shard record itself reads, and the host of the owner that
it names is gone. The loop takes such a host to serve no volume, so while the last survey that could tell read the store
table as this zone's, the clock runs also where the loop refused that host's last report, and where that report or
another record of the shard did not read. A failed read of the zone's census stops the clock of every shard. Such a row
reads `state` `Unobserved` with `source` `Store`, and `store-unread` tickets it: find the key that its `error` stands
for as [a record that does not decode](RB-route-store.md#a-record-that-does-not-decode) states.

A host is gone where its verdict reads lost, no fresh report of it stands, and the instance listing shows one of these:
its instance shutting down or terminated; stopping or stopped for at least `stopped_dwell_us`; absent from
`absent_ticks` complete listings in a row; or its status checks impaired for at least `impaired_dwell_us` while both the
report's silence and the loop's answered time exceed the silent window. A failed read of the report starts the answered
time anew, and a refusal for the tag or the schema does not. A listing that failed or came too late starts the dwells
and the count of absences anew. A host that the directory lists as retired reads lost whatever its instance does, so it
is gone only where the listing shows that too. A failed read of an active
host's report keeps the verdict short of lost for one silent window behind it, so the clocks of its shards stand still
through such reads. A report refused for its tag or its schema does not. So a running host whose reports the loop
refuses is gone once its last accepted report is older than the silent window, no read of its report has failed inside
that window and its status checks have stayed impaired past their dwell. The clocks of its shards then run although its
owners can still serve. `unserved_us` rises on each tick that judges the shard down, so step 4 reads no null while the
reports stay refused. Take the row of the refusal, `report-forged` or `report-schema`. Behind a refusal for the schema
the serving check can be read with a decoder that takes the report's schema, where two fresh reports of the current
writer can be had. Where that check cannot be proved, the service stays unproven: escalate to `{escalation_owner}` with
the refusal. A pass of it does not end the count. Thirty surveys end it that read the shard served on a report that
advanced, with none between them that reads it down.

Behind the start's own wait, while no survey of the run could tell yet whose the store table is, or the last that could
read it as another fleet's, an unread and a refused report of the owner leave the clock of such a shard as it stands,
since the owner's number can belong to another fleet. A survey whose read of that report is answered counts as before,
also where the answer is that no report stands, so a page for such an owner does not show whose table it is. Where that
is in doubt, settle it first by [the reconciler guide](../../agents/reconciler.md#state-directory), and add no row to
the directory ahead of it. The journal line `no live attach entry in store table` reports a survey that read the table
as another fleet's while that hold stood, once a run at the most: an old line beside `holds.warm_up` true does not show
why the hold stands now.

A survey in the loop's warm-up, one with no admitted directory, one on which no host of the zone has a fresh report, and
one that does not read the shard change neither the count nor the run of served surveys. The third and the fourth have
one exception: a shard whose own record reads and whose owner's host is gone counts there too, where the last survey
that could tell read the store table as this zone's or the read of the owner's report was answered and not refused. So a
zone whose every host is gone can page as well, on the first tick past the bound. A zone whose hosts are all silent
beside running instances, none of them impaired past the dwell, pages for no shard: the loop cannot tell whether they
serve, and `host-silent` is its row. The next survey that reads the shard down adds one fresh window at most for such a
stretch, as for two surveys in a row that both read it down and stand further apart than that window, so the page can
come later than the bound by the time left uncounted. The clocks live in the loop's memory, and a loop that restarts
counts from zero. While no loop runs, no clock counts and this page cannot fire: `status-late` and `status-absent` are
then the zone's rows, and [RB-control-plane](RB-control-plane.md#what-the-code-does) says what a lost host's shards wait
for. For a shard that was down at the stop, the page comes no sooner than one bound behind the new run's first survey
that reads it down, whatever the ended run had counted, and a loop whose every run ends inside one bound pages for no
shard. [RB-control-plane](RB-control-plane.md#what-the-code-does) says which rows to read behind a start. A directory
that leaves the shard out drops its clock, and a shard that returns counts from zero.

The page names the zone and no shard. `zones.events.begun.unserved` rises by one for each shard that passes the bound,
also while another shard's alarm stands, and by one more for each hour a shard stays past it, on a survey that reads
the shard. While the shard's clock stands still the count does not rise again for it, however long that lasts: the
hour's rise comes on the first survey behind the stretch that reads the shard down. Shards that pass on one tick raise
one page together. A monitor that starts behind a page hears that shard again within the hour while surveys read the
shard, and hears nothing of it while its clock stands still.

### Step 1: Name the shards

- **Effect:** READ-ONLY
- **Precondition:** an entry condition holds.
- **Target proof:** the zone of the alarm's status part, `{zone_name}`, and a `status.json` whose `format` reads 7 or
  above.
- **Action:** read `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)) and list
  every row whose `unserved_past` reads true, with its `shard`, `state`, `blocker`, `class` and `unserved_us`:
  `jq '.shards[] | select(.unserved_past)'`. Record `tick`, `run.invocation`, `directory_version`,
  `part.events.alarms.unserved` and `part.events.begun.unserved` of the same document.
- **Expected invariant:** at least one row. Take every row through step 2, since one page can stand for more than one
  shard. A listed row that reads `state` `Unobserved` with `source` `Store` is unread now, and it keeps its count or,
  where its owner's host is gone, raises it: find the key as [a record that does not
  decode](RB-route-store.md#a-record-that-does-not-decode) states first, and take the row through step 2 once a document
  reads the shard again.
- **Timeout:** none.
- **Deviation:** no row reads true. A row whose `unserved_us` is a number is a shard that was down: record it and go to
  step 4. A row that reads `state` `Unobserved` with `source` `Store` has a clock that stands still, unless its owner's
  host is gone: find the key as [a record that does not decode](RB-route-store.md#a-record-that-does-not-decode) states,
  and read the row again once the record reads. Where every row reads `unserved_us` null, the document is of the same
  run as one that showed the count (step 4 states how a run is told) and it carries that one's `directory_version`, the
  owner of each shard has sealed 30 serving reports in a row since: go to step 4. Three cases need more reads. The
  document is of another run, as a `tick` below the page's status shows too: the loop restarted and its clocks count
  from zero. It carries another `directory_version`, or no document that showed the count is at hand: a directory that
  left the shard out can have dropped its clock, so a null proves nothing. Its `format` is below 7: it prints no
  `unserved_us`. In each of the three take every row whose class is not `Served` as a row of this step, and each other
  row to step 4, which reads its owner's report, since an owner that withholds keeps the class `Served`. Below format
  4 no row prints a class: read every shard row.
- **Retry or reconcile:** read the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** the rows and the document's fields that the Action records: step 4 compares them with later documents.

### Step 2: Open the runbook of the cause

- **Effect:** READ-ONLY
- **Precondition:** step 1's row.
- **Target proof:** the row's `shard`, `blocker` and `class`, from one document.
- **Action:** read the active volume's record first, whatever the row's blocker reads: take the volume id from the
  `active:` line of `kestrike-record 'shard#<shard>'` and decode `kestrike-record 'volume#<volume id>'`
  ([reading a store record](README.md#reading-a-store-record)). Where its `shard:` line names another shard, go to
  [step 3](#step-3-read-a-volume-record-that-names-another-shard) and take no line of the table: thirteen blockers stand
  ahead of `ForeignVolume` on such a row (`ShardPlan::name_foreign` in `failover/zone_loop/plan.rs`), and nine of them
  have a line of their own below. Where it names no shard, each start of the owner refuses the volume for the missing name. A row
  whose blocker or state fits a line of the table keeps that line, and in place of a line for the row's class open
  [the section on a fresh acquisition that refused](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request),
  which states the way out. A record that cannot be read or decoded shows no name: record it and go on.
  Then take the first line of the table below that fits the row: the blocker first, then the state, then the reach, then the alarms
  `owner-lost-unfenced` and `moved-unserved`, each where it names this shard as its line states, then the class. The attempts and the reach are the `attempts:` and `reach:` lines of the
  shard record. Where the table leaves out the row's blocker and its state, take the class for what holds the owner. For the
  standby, read the row's `state`, `exposure_us` and `overdue` first and enter the [decision table of
  RB-route-standby-capacity](RB-route-standby-capacity.md#decision-table) at `no-standby-past-target`, whose Procedure
  column goes by the state and then by the blocker. For a row of class `Served`, read the owner's entry of the shard
  first ([reading a host report](README.md#reading-a-host-report)): the table takes its line from `entries.withheld`.
  The owner's unit repeats `the host reports <bytes> bytes of memory, fewer than the <bytes> bytes the budgets of its owners admit`
  on its error stream, or the older `MemAvailable` line: the host's memory does not hold its owners. Move or stop one owner
  that the line names, or place this one on another host ([RB-activation](RB-activation.md), step 9); the `MemAvailable`
  line names no owner, so read the host's running owners with `kestrike-inspect owners`. Or the unit repeats
  `this start's permitted processors number <n> and the host's running owners leave <n> of them free`, a line that
  ends with each running owner and its processor: none of the processors this owner is permitted is free. The act is
  the same: move or stop one owner that the line names, or place this one on another host. Or the unit repeats
  `recovery CPUs: none apart from the owner's CPU <n>`: its thread is permitted one processor alone, so permit the
  unit a second processor. Where the line on the permitted processors goes on `none of the free ones lies below 128`,
  a processor stands free that no owner can run on: permit the unit a free processor below 128, or do the act of that line.
  Read also whether the loop acts at all: `part.surveys_late` of the document of step 1 counts the ticks in a
  row that made no step, by a survey of `tick_us` or longer or by an act that the loop refused as too late.
  Where it reads above 0 on that document and on the documents of the same run before it, the
  loop takes no shard over, replaces no standby and writes no end, whatever a row's state and blocker read.
  The journal's lines `tick <n> took <d> us, longer than tick_us (<t> us)` of those ticks say which source took
  the time, by their `<i>`, `<v>`, `<s>` and `<w>`. They are no clock of the survey: `<d>` holds the tick's whole
  time, the seal included, and a tick prints the line only where that time passed `<t>`.
  The row `surveys-late` names such a run: it fires on the status whose
  `part.surveys_late` reads above 2. The rows that fire behind it name no run: in the loop's double
  `no-standby-past-target` fires at tick 61 behind the loss, `enrolling-past-stuck-bound` at tick 96 and this
  page at tick 111. Open
  [a late status of RB-control-plane](RB-control-plane.md#a-late-status) for that cause beside the line taken from
  the table, which still names what the shard waits for once the loop acts again.
  Where owners on two hosts or more went out of service during a deploy wave or behind it, compare the `standby:` lines
  of their shard records with the builds that the hosts report. Where each line names a host that runs the wave's
  target, that build takes out the owners beside it, and no act on the owners' own hosts ends it: take those hosts off
  the build by [RB-rollback](RB-rollback.md), and one that no rollback restarts by
  [the section of RB-blocker on it](RB-blocker.md#an-owner-that-no-rollback-restarts). At three such owner hosts
  each takeover waits, as [what the code does](#what-the-code-does) says of three declarations.
- **Expected invariant:** one line fits.
- **Timeout:** none.
- **Deviation:** no line fits, or the runbook it names ends at its own escalation or at an act marked
  `TBD - BLOCKS EXECUTION`: escalate to `{escalation_owner}` with the row and the records read.
- **Retry or reconcile:** read the row again where its blocker or class changed, and take this step from its first read.
- **Rollback or roll-forward:** none.
- **Evidence:** the volume record's `shard:` line as read, the line taken and the runbook opened.

<!-- figures: bound -->
| The row reads | What holds the shard | Open |
| --- | --- | --- |
| Blocker `ForeignVolume` | The active volume's record names another shard. No replacement is issued while that name stands, also where the row reads `Replacing` | [Step 3](#step-3-read-a-volume-record-that-names-another-shard) |
| Blocker `RetirementRequested` | The owner asked for a retirement | [RB-retirement](RB-retirement.md#step-1-confirm-the-request) |
| Blocker `CorrelatedHold` | A replacement waits for an operator's release | [RB-correlated-hold](RB-correlated-hold.md#step-1-list-the-zones-impaired-and-lost-volumes) |
| Blocker `ReplacementExhausted` | No generation is left for a replacement | [RB-correlated-hold](RB-correlated-hold.md#an-exhausted-generation) |
| Blocker `VolumeImpaired` | The volume reads impaired and its owner does not serve | [RB-hold-device](RB-hold-device.md#an-impaired-volume) |
| Blocker `QuorumUnreachable` | The owner's host reads lost or silent, and its standby can gather no quorum | [RB-blocker](RB-blocker.md#a-lost-owner-whose-standby-cannot-gather-a-quorum) |
| Blocker `StandbyStalled` | A lost owner's standby, on a live host, does not take the shard over: its clock reads untrusted, its wait entry is missing, or it waits and has stated no nomination of the record for the loop's bound. Where its entry of the shard reads `entries.recovery.kind` `takeover`, `entries.recovery.outcome` `refused` and a check other than `unfenced`, a takeover stopped. Past the bound the loop names another host for the standby's place, and the row reads `Enrolling` with the need `Fresh` until the record names it. What stays with a person: the time inside the bound, and a row that still reads `Protected` with the blocker past it, where no eligible host or no free attach is left | [RB-blocker](RB-blocker.md#a-lost-owner-whose-standby-does-not-act), which sends that entry to [a stopped takeover](RB-blocker.md#a-stopped-takeover) and names [what the loop does past the bound](RB-blocker.md#the-loop-names-another-host-for-the-standbys-place) |
| State `StandbyUnknown` under blocker `LossUnconfirmed`, and the named standby's host sends no report while its instance lists `running` with both status checks `ok` | The owner is lost or reads other than live beside a standby that nothing waits in: no host takes the shard over, and the loop moves no role. While the owner read live the shard stood one fault from no owner, and the loop replaces such a standby only behind its bound, on surveys that read the owner live and the report source whole, at the reservation and at each step to the designation. The orders that stay with a person: an owner lost inside that bound, an owner lost behind the reservation and ahead of the designation, an owner lost first, an owner whose attach of the active volume a fence ended, and an owner that is not ready ahead of the reservation or behind it. In the second of them the shard has no serving owner although a successor stands reserved, attached or enrolled, and the volume can hold three of its three attaches: the record names the silent standby and the census slot names the successor. Escalate that order to `{escalation_owner}` at once, with the row, the shard record and the census slot as read. The unserved state ends with any owner that the loop reads serving, and with nothing else: the silent host reports again and its takeover commits, the owner's host returns and serves, or the silent host reads lost, behind which the shard has a fresh need and the loop designates a host for it, which takes the shard over: the reserved host where it still stands on its slot, and another eligible host where the reserved host reads lost too or has failed for the slot. Follow the fresh need and the host that the census slot names on each read, since that host can change. A verdict alone shows no service. The steps of [RB-host-replacement](RB-host-replacement.md) retire no host while a shard that names it standby has no serving owner | [RB-blocker](RB-blocker.md#a-standby-whose-host-is-silent-beside-a-healthy-instance) |
| Blocker `RestartHeld` | A restart holds behind a bump of unknown outcome | [RB-unknown-write](RB-unknown-write.md#step-1-identify-the-write) |
| Blocker `RecordedHolderHold` | A recorded holder holds the device | [RB-blocker](RB-blocker.md#a-recorded-holder-hold) |
| Blocker `DeviceFailureHold` | The device refused the owner's recovery, or the owner's bring-up held its first format of the active volume back and the zone loop keeps the shard with that owner | [RB-hold-device](RB-hold-device.md#a-device-hold), whose step D1 sends a first format held back to [RB-blocker](RB-blocker.md#a-volume-whose-first-format-is-held-back) |
| Blocker `SelfSuspect` | The standby suspects itself: it nominates nothing, and takes the shard over only at the mark of a fence that has already ended the owner's attach | [RB-blocker](RB-blocker.md#a-host-that-suspects-itself) |
| State `Replacing` with the blocker `NoEligibleHost` | The shard's disk is lost, and no disk that the directory lists holds its layout on a host that can take the role: each one is too small or in use, or its host fails a condition, the owner's host at its roles' cap among them | [Step L1 of RB-correlated-hold](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk), whose step L2 says which disk to bind and of what size |
| State `Replacing`, with any other blocker or none | A replacement is under way, or due in a loop whose gate is closed. At phase `Open` with no receipt, a rise of `zones.events.errors.layout` from one document to the next says that none starts, for one of three causes that no blocker names: the directory states for the shard another layout than the lost volume's record holds, the adapter refuses the record's layout, or the record's own layout can be created for no volume. The count names no shard, so read the shard's row and the directory beside it. Each cause has its own act, which the linked step states | [RB-correlated-hold](RB-correlated-hold.md#step-a1-watch-the-replacement), whose step A1 sends a shard of single reach on to its step L1 |
| State `Enrolling` in phase `Unreserved` with the need `Fresh` and no blocker, while `holds.zone_host` of the same document reads true | The shard's owner reads lost, or its attach of the active volume ended, and the record names no standby that can take the shard over: none, one that reads lost, one whose attach ended, or one whose live attach holds no enrolled pair. The shard needs a fresh start, and the zone host hold withholds each start that needs a new attach record while more hosts of the zone read lost or unknown than the hold admits; an attach that is already recorded still takes its request. The hold adds no blocker to the row of a fresh need that it stops, so the row names none, where the row of a standby need that it stops reads `NoEligibleHost` | The row `fresh-held-zone-host` of [RB-route-standby-capacity](RB-route-standby-capacity.md#decision-table), which reads `holds.zone_host`, `verdicts` and `complete.instances`, and [step 2 of RB-zone-hold](RB-zone-hold.md#step-2-watch-what-waits), which says what each hold stops |
| State `Enrolling` in phase `Unreserved` with the need `Standby` and no blocker on each document, while the shard record's `attempts:` line rises from one document to the next | One cause is an owner that ends at each start and starts again faster than the loop's tick. Each start raises the record's attempt, and the row reads `Unreserved` on each tick on which it rose, while the loop enrolls a standby one step a tick; the row reads `Protected` once the record names the standby. A row that then stays `Protected` beside an owner that keeps ending waits for the standby's nomination of the record's present attempt, which is no step of the loop. The same row stands with no fault of the owner where a hold or a limit of the zone withholds the start: under the operator's hold a start that needs a new attach takes no reservation and its row names no blocker | Read `holds`, `cap` and the row's `limit` in `status.json` first: where a hold or a limit stands, it explains the row, and its own row of [RB-route-standby-capacity](RB-route-standby-capacity.md#decision-table) applies. Then read the owner's exits in the journal of its unit on the owner's host. Only where no hold and no limit stands and that journal shows the owner ending at each start, escalate the repair of that start to `{escalation_owner}` with the journal's lines and the record's two reads. Stop no instance here: its local drives can hold the only copy of another shard's objects, and a stop erases them. Once the owner's process starts no more, the attempt stands still, and the standby's nomination of it moves the shard |
| State `LossUnconfirmed` with the blocker `LossUnconfirmed`, and the shard record's `reach:` line reads `instance` or `attached` | The owner's host does not answer, or the shard's volume reads lost with its loss unconfirmed while the owner may still report: the plan names a lost volume ahead of the owner. Read the owner's host among `verdicts` and the volume's line of the listing to tell the two. No other host reaches the device | [RB-blocker](RB-blocker.md#a-single-reach-shard-whose-host-does-not-answer) |
| Blocker `OwnerRetired` | The shard record's `reach:` line reads `instance` or `attached` and the directory lists the owner's host `retired`: no other host reaches the disk, so no takeover comes, and a later directory keeps the host retired. The row's state reads `Protected`, `Initial` or `LossUnconfirmed` as it reads beside an owner that is not retired. A row that an earlier rule names keeps its own blocker over a retired owner: a retirement request, a replacement, an impaired volume and a lost volume whose loss is unconfirmed | Escalate to `{escalation_owner}` with the row and the shard record: [RB-host-replacement](RB-host-replacement.md) says why such a host is not retired |
| State `StandbyUnknown` with the blocker `LossUnconfirmed`, and the shard record's `reach:` line reads `shared` | The loop's verdict on the named standby's host reads unknown or in conflict (`host_evidence` of the loop's evidence module): its reports are silent, or they arrive beside instance evidence that is unread or contrary, and no loss of it is confirmed. The loop names no other standby while that lasts (UNKNOWN-BLOCKS in `failover/zone_loop/plan.rs`), so the shard is one fault from having no serving owner. Two orders stay with a person: the owner is lost while the standby's host is silent, or the owner is lost first and that host goes silent ahead of its takeover. In both the loop brings no other host to take the shard over. The state ends when a later document's row no longer reads it: the host's verdict reads live, which takes its reports and its instance evidence together, or its loss is confirmed. Reports that return beside a row that still reads the state end nothing | [Step 1 of RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard), whose Deviation holds the case of this blocker under this state and ends in its escalation |
| State `OwnerUnknown` with the blocker `OwnerNotReady` | The shard's plan takes a standby need and the loop's verdict on its owner's host reads other than live: silent with no confirmed loss, or in conflict. The loop designates no standby for such an owner (UNKNOWN-BLOCKS, `Zone::assess` in `failover/zone_loop/plan.rs`), so the state is a wait on a designation. It does not show that no host can take the shard over: the record can still name a standby that is live, attached and enrolled, as where another host's census entry displaces it (the row `owner-attach-ended` of [RB-route-recovery](RB-route-recovery.md#decision-table) states that group), and such a standby takes the shard over on the record's own designation. Read the shard record's `standby:` line and, in the record of its active volume, that host's live attach and its enrolled pair ([reading a store record](README.md#reading-a-store-record)): with all three the shard keeps its taker, and with one of them missing it is one fault from having no serving owner. One order stays with a person: the owner's host goes silent ahead of its attach's end, and the standby is lost. A shard in a zone's first hour starts with no standby, so there a silent owner's host alone is that order, and the shard stays unserved until the host reports again, or until its loss is confirmed and a fresh host serves behind it. The state ends when a later document's row no longer reads it: the owner's verdict reads live, or its loss is confirmed | The rows `shard-silent` and `host-silent` of [RB-route-telemetry](RB-route-telemetry.md#decision-table), which name the host's reads. Read the row again three tick periods later (`tick_us`, default 10 s). Where it still reads the state then, or no document that differs from this one in its `tick` or its `observed_at_us` stands by then, whether or not the host's reports arrive, escalate to `{escalation_owner}` with the row, the record reads and the counts under `verdicts` |
| Any class, where the row `owner-lost-unfenced` stands for the zone too and [step U2 of RB-route-ownership](RB-route-ownership.md#step-u2-name-the-candidates) makes this shard a candidate of it, by the shard record's `attempts:` line and the fence of its coverage page 0. The row counts the zone's shards and names none, so it fits no other shard of the zone | A shard's owner reads lost ahead of its generation's fence of coverage page 0, and no host takes that shard. That row names the cause and fires earlier: this page fires for any shard that nobody has served for 1,083 s at the default configuration | [Step U1 of RB-route-ownership](RB-route-ownership.md#step-u1-record-the-reading-and-escalate) |
| Any class, where the row `moved-unserved` stands for the zone too and the shard's row holds `moved` | The shard changed its owner twice with no served tenure read between the two changes, or once by a takeover whose new owner then read short of service, and the loop names it no new standby for 3,600 s behind the last change. That row names the cause: this page fires for any shard that nobody has served for 1,083 s at the default configuration, a shard at that bound among them | The row `moved-unserved` of [RB-route-standby-capacity](RB-route-standby-capacity.md#decision-table) |
| Class `Blocked` | The owner parked, or holds; or it is one of several that share a drive and starts no more | [RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard); for one of several, [RB-hold-device](RB-hold-device.md#one-owner-of-several-that-share-a-drive) |
| Class `Recovering` | The owner starts or recovers and does not reach service | [RB-blocker](RB-blocker.md#a-shard-that-stays-recovering) |
| Class `Withdrawn` | The owner withdrew and nobody followed. The row prints neither `entries.withdrawal` nor `entries.flip`, which choose the procedure | [Step 1 of RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard), whose steps 2 and 3 read both from the owner's entry |
| Class `Fresh`, attempts above 0, and `fence-foreign` or `fence-overdue` fired | The owner is lost and the fence ahead of the takeover stopped | Step F1 of [RB-retirement](RB-retirement.md#step-f1-find-what-stops-the-fence) |
| Class `Fresh`, attempts above 0, neither fired, and the shard record's `standby:` line reads `none` | The owner is lost and no host can take the shard over | The row `need-fresh` of [RB-route-standby-capacity](RB-route-standby-capacity.md#decision-table) |
| Class `Fresh` or `Silent`, attempts above 0, neither fired, and the named standby's entry of the shard reads `entries.recovery.kind` `takeover`, `entries.recovery.outcome` `refused` and `entries.recovery.check` `unfenced` | The owner is lost or silent, and its standby's takeover waits for the zone loop's fence: it has not stopped. The refusal `unfenced` is the standby's nomination, on which the loop ends the owner's attach, detaches its instance and marks its entry (`nominates` in `failover/zone_loop/plan.rs`), and the standby takes the shard over once the marks stand. The mark is due two settle periods and two ticks behind the detach, 620 s at the default configuration; where the volume's listing already omits the instance the loop requests no detach, and the recorded mark and the listing show the fence; a run that started behind the owner's loss marks no sooner than 620 s behind its first survey ([RB-control-plane](RB-control-plane.md#what-the-code-does)). An owner whose host stopped reporting reads `Silent` until the loop reads that host lost, and `Fresh` from then on. Where the fence stops, `fence-overdue` pages 900 s (`fence_us`) into one run's wait for it | Record the row, the entry and the time, and read them again when the mark is due, by this step's Retry. Where `fence-foreign` or `fence-overdue` has fired, step F1 of [RB-retirement](RB-retirement.md#step-f1-find-what-stops-the-fence). Where a document of the same run reads the same 900 s behind the first reading and neither has fired, escalate to `{escalation_owner}` with both readings |
| Class `Fresh`, attempts above 0, neither fired, and the named standby's entry of the shard reads `entries.recovery.kind` `takeover`, `entries.recovery.outcome` `refused` and a check other than `unfenced` | The owner is lost and a takeover stopped. The row shows no attempt, so read that entry first | [RB-blocker](RB-blocker.md#a-stopped-takeover) |
| Class `Fresh`, attempts 0 | The first owner of this generation never served | On a shard record of single reach, [RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields); otherwise [RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request) |
| Class `Served` with `unserved_past` true, or with a number in `unserved_us` on the first document behind a start's warm-up, and the owner's entry reads `entries.withheld` true | The owner withholds and answers every read as a miss | [RB-store-degraded](RB-store-degraded.md#step-1-confirm-the-outage) |
| Class `Served` on either of those two readings, and the owner passes [the serving check](README.md#the-serving-check) | Nothing by these reports: the class is of a fresh report, and the flag or the count can be of an outage that ended ahead of it | [Step 4](#step-4-confirm-service) |
| Class `Silent` | The owner's report is stale or holds no entry of the shard at the record's tenure; where it holds a parked entry of the shard with a null tenure, go to [RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields). An owner whose runs end one behind the other ahead of a first status reads `Silent` as well, beside a host that reports: behind a killed owner on a host with no IOMMU a start ends with status 10 and gives the host agent no status: it lifts the mark of the boot and the next one goes on, or it is refused under that mark. The supervisor's cell keeps the dead owner's last status, since a death by a signal leaves none to hand over (HAND-OVER-BY-THE-KEEPER of the supervisor's shell, the module `bind::supervise`); the agent reads that process silent past the restart grace (`RESTART_GRACE_US`, 60 s), its heartbeat's health bit falls where the record names a standby on another host (HOST-HEALTH in `host/agent.rs`), and that standby takes the shard over, except where that host's agent itself starts again inside each grace ([the health bit of a host](RB-blocker.md#the-health-bit-of-a-host)) | First read the owner's unit on the owner's host, by the reads of [step M1 of RB-hold-device](RB-hold-device.md#step-m1-read-the-refused-start-and-ask-for-the-reboot). Where its runs end one behind the other, the last line of a run in its journal names the act: a run that ends with status 10 and a line that names `cell-unstopped` is that step's, whose table gives the act by the line: none behind a line that ends `the next start goes on`, and the reboot of the owner's host by a platform reset behind one that ends `reboot the host before the next start`. For every other reading, the rows `shard-silent` and `producer-missing` of [RB-route-telemetry](RB-route-telemetry.md#decision-table) |

### Step 3: Read a volume record that names another shard

- **Effect:** READ-ONLY
- **Precondition:** the row's blocker reads `ForeignVolume`, or step 2 read another shard's name in the volume's record.
- **Target proof:** the shard record's `active:` line names the volume, and the volume record's `shard:` line names
  another shard.
- **Action:** decode three records ([reading a store record](README.md#reading-a-store-record)): the shard record
  (`kestrike-record 'shard#<shard>'`), its active volume's record (`kestrike-record 'volume#<volume id>'`) and the
  record of the shard that the volume record names. Compare the third record's `active:` and `spare:` lines with the
  volume id. The owner parks on this pair with no entry in its report, or, on a shard of single reach whose sequence met the
  name, with an entry of check `volume`; the loop plans no enrollment, no fence and no
  takeover over the volume, and no flip takes it as a spare. Where the volume reads lost, the row reads `Replacing` and
  no replacement goes on: each tick's step ends in `Step(ForeignVolume)`, which `zones.events.errors.foreign-volume`
  counts, and it writes no receipt and creates no volume. A receipt that stood before stays as it is, and the row's
  `phase` prints it. On a shard of shared reach the row is read from an owner's request for the retirement of that volume first, and then from a receipt at a generation above the shard record's that does not resume (`resumes`). On a shard of single reach it is read from the succession first (`succession::row`), which a proved loss or a receipt that marks the next generation (`marks`) gives, and then from the request; a receipt that marks none gives no row there by itself. The request's row is `RetirementRequested`, and [RB-retirement](RB-retirement.md) serves it; behind a succession's row, `Replacing`, `ReplacementHeld` or `ReplacementExhausted`, the owner's entry alone shows the request. Where a receipt that reads `held: true` gives the row, it reads `ReplacementHeld` in place of `Replacing` and prints no phase, and the loop plans no such step, so the shard adds nothing to that count. At `Issued` its create may have made a volume that no record names yet. At `Created` one stands: the row's `volume` names it where the row
  reads `Replacing`, and the `phase:` line of the receipt (`kestrike-record 'replacement#<shard>'`) names it under either state. Record either volume with the evidence: the loop neither uses nor retires it until the name is
  corrected, and goes on from the receipt then.
- **Expected invariant:** the pair stands. No create, no flip and no generation change of this tree makes it: a create
  names the shard of its own receipt or, for a shard's first volume, the shard whose record the same flow then creates, a flip
  names its own shard on the volume it displaces, `Reconciler::supersede`
  moves a single-reach shard only to a created volume whose record names that shard, and a volume record keeps the name
  it was given (SHARD-FROM-RECORDS in `failover/reconcile.rs`). So the state is no move under way, and waiting ends
  nothing.
  - The named shard's record names the volume active or spare: two shards claim one volume.
  - It names the volume in neither place: a writer outside this tree's steps created the shard record over a
    volume that the named shard had left (`Reconciler::create_shard` creates a shard record only under the
    witness of `Reconciler::provision_first`, whose create stored that volume's record naming the same shard),
    or one of the two records is damaged.
- **Timeout:** none.
- **Deviation:** the `shard:` line names this shard or none: the pair is gone, and the row changes with the next
  survey. A record cannot be read or decoded: take nothing from it.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none. Keep all three records and the volume as they are, write none of them by hand,
  and escalate to `{escalation_owner}` with the three decodes. The act that corrects a name:
  `TBD - BLOCKS EXECUTION`, since no command of this tree writes one.
- **Evidence:** the three decodes and which of the two cases holds.

### Step 4: Confirm service

- **Effect:** READ-ONLY
- **Precondition:** the runbook that step 2 named reports its outcome, or step 1 found the shard served.
- **Target proof:** the shard's row.
- **Action:** read the row in two documents of `status.json` whose `tick` differs. The row counts the owner's service and says nothing of a client. Where the shard record names another owner than ahead of the outage, a client whose slot does not list that owner still reads nothing: take [RB-handoff step C1](RB-handoff.md#step-c1-start-the-shards-clients-toward-the-target) for each such client of the shard, or leave its outage open in the ticket.
- **Expected invariant:** both are of the run of the document that showed the count and carry its `directory_version`.
  A document names its run: compare its `run.invocation`, the ID of the unit's invocation, with the one recorded from
  that document. They are of one run where both print the same ID and `tick` is higher. Where the IDs differ, the
  unserved clock began again with the later run, so its null proves no service: take the Deviation. Take it as well
  where either document prints `null` there, as a document below format 8 does: it names no run.
  The difference `observed_at_us - observed_us` shows no run: the first is the wall clock and the second counts from the
  run's start, so a wall clock that was set can make a new run read as the old one.
  An equal `started_us` shows no run, since each run counts it from its own start.
  `unserved_us` reads null in both, and `part.events.alarms.unserved` stands still between them where no other shard is
  past the bound. While
  `unserved_us` is a number that stands still, one of two things holds, and the number does not say which: the owner has
  sealed fewer than 30 serving reports in a row, or no survey reads the shard and its clock stands still, under one of
  the inputs that the Applies-to row lists. Tell the two apart by the document. Its survey left the shard unread where
  the row's `state` reads `Unobserved` (an unread record, or by its `source` no admitted directory) or
  `part.hosts.silent` reads `used` equal to `limit` (no fresh host report), and the owner's host is not gone, or where
  `holds.warm_up` reads true. Where the owner's host is not gone, it left it unread too where the unit's journal holds a
  refusal line for that host with no closing line behind it
  ([refused reports](../../agents/reconciler.md#refused-reports)):
  `part.events.refused` rises once for a run of equal refused reports, names no host and counts no `Duplicate`. No
  printed field shows a failed read of the owner's report: `complete.reports` false says that the read of some host's
  report failed, and names none. Where the owner's host is not gone, a document with none of these signs and
  `complete.reports` true read the shard, and the count stands still because it read the shard served. Where that host
  is gone, a survey that judges the shard raises the count, so a count that stands still says that none judged it and
  nothing of its service; no field shows that either, and while no survey of the run has read the store table as this
  zone's it goes on so. Read on until it reads null, and pass no row on a number that stands. In a service with no
  source of host reports, as the reconciler service of this tree, no survey reads a shard served. Behind a takeover by
  another host `unserved_us` and `unserved_past` keep their last readings there, as long as the same run and directory
  keep the shard and its new owner is not gone, so no null can come. Read on there as well until this step's Timeout
  ends, and use that time: take a row that reads `OwnerUnknown` on either document through step 2, and for each other
  row read the shard record and take [the serving check](README.md#the-serving-check) of the owner that it names, by
  reports read apart from this service and whatever the row's class. Its outcome is evidence beside the two documents
  and passes no row: also where the check passes, this step does not. The shard stays with the runbook of step 2 where
  that runbook holds it, and takes the Deviation in every other case. Its row stays open until a document of another run
  or `directory_version` stands and the Deviation passes it. Pass no row whose `state` reads `OwnerUnknown` on either
  document: the loop reads that owner's host other than live, also on the surveys that still hold its last report fresh,
  so take the row through step 2 by the table's line of that state. A served shard can read another class than `Served`:
  an impaired or lost volume, a replacement and a retirement request each fix the class of the row. This step then
  passes, and the runbook of step 2 still holds the volume.
- **Timeout:** 32 periods from the first document that reads the shard served, a period being the longer of `tick_us`
  and `report_period_us`: 320 s at the defaults. In a service with no source of host reports no document reads the shard
  served, so there the time counts from the first of this step's two documents. At its end a row that has not read null
  on two documents fails this step: take the Deviation, and where no new document arrived,
  [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service).
- **Deviation:** `unserved_us` rises in the same run and directory: the loop counted more time down, and the outages add
  up. `unserved_past` reads true where the last judgment read the shard down and the count is past the bound, so beside
  a number that stands still it shows no new outage. Take
  step 2 again on a document that shows it down. The run or `directory_version` differs, or no document showed the
  count: the loop restarted, or a directory that left the shard out dropped its clock, and a null says nothing of the
  shard. Take a row whose class does not read `Served` through step 2. For each other row take
  [the serving check](README.md#the-serving-check) of the owner that the shard record names
  (`kestrike-record 'shard#<shard>'`): the shard is served where it passes. Where it does not, take the row
  through step 2. `unserved_us`
  reads the same number at the timeout: the owner sealed fewer than 30 serving reports in a row in that time, and its
  clock can stand still. Take the alarm row that fires among those the Applies-to row names for the inputs that stop a
  clock, and escalate to `{escalation_owner}` with both documents where none fires. Take this step again once
  `unserved_us` reads another value. In a service with no source of host reports the same number says nothing of the
  owner's reports, since no survey reads them: take the same alarm row or escalation, and hand over the outcome of the
  serving check with both documents.
- **Retry or reconcile:** read the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** both rows, or the shard record and the owner's entry.
