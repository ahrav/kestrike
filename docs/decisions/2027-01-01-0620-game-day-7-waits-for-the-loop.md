# 2027-01-01. Game day GD-7 and its two failure classes wait for the zone loop

Game day GD-7 promises no takeover while the reconciler is stopped or its
control-plane calls are denied, since the host loss that it injects leaves the
fence of every shard of that host open. The failure classes
`control-plane-outage` and `reconciler-stop` hold the rule behind that: while
the owner stays lost and no eligible standby can pass the fence of the shard's
active volume and the takeover's other checks, nobody serves new requests of
that shard; where one can, it takes over with no further act of the loop. In
GD-7 the takeover comes behind the outage:

- While the deny stands or the reconciler is stopped, no shard of a stopped
  host is taken over. Its record keeps the owner, the attempt and the named
  standby, its volume is retained, and nobody serves it.
- Once the calls are allowed again or the reconciler returns, the zone loop
  fences that host, and the named standby takes each of its shards over on the
  same volume and generation.
- A takeover inside the window disproves the run, and so do an activation or a
  served request on one of those shards behind its host's stop, as the package's
  `oracle.expected` bounds both, and a shard not taken over by the end of an
  observation that the filled package fixes before the run, where what its
  length assumes was observed to hold. That observation is no shorter than the
  fence and the takeover behind it need.
- The marks have to show ahead of the takeover's ownership write. A write ahead
  of them disproves the run, and an order that is not shown leaves the clause
  unobserved. A read at the end cannot tell a late mark, and the store keeps the
  last version of a record alone, so the run reads the volume record and the
  shard record in the orders that `oracle.expected` names. The loop's mark of
  the stopped host has to show behind the deny's end or the reconciler's return
  as well: a denied loop can neither list nor detach and a stopped one writes
  nothing, so a mark that shows ahead of that end disproves the run, and an
  order that is not shown leaves the clause unobserved.
- Each stopped host stays stopped until the observation of its phase and the
  standby repair behind it have ended. Where one of the two ends without what
  it waits for, the verdict stands, the host stays stopped, and the escalation
  rules when it starts again. An owner that comes back with the reconciler can
  serve again on its own host while the shard's record names it and its attach
  has not ended, which is right and is no takeover.
- The run records two times for each of those shards: from its host's stop to the
  standby's first hit on it at the attempt of its takeover, and from the deny's
  end or the reconciler's return to its takeover. Neither has a target of its
  own, and the completed repair is still due within the re-enrollment drain,
  which bounds the takeover that stands ahead of it. The first is unobserved
  where the run recorded no such hit. An activation stands ahead of the device's
  readiness and of the warm load, so it does not show service.
- A takeover whose marks stood complete ahead of the deny or of the reconciler's
  stop, or whose last mark the loop had sent by its stop, or had every provider
  answer for by the deny, is no part of the claim. The mark's write follows its
  last listing directly and is a store call, which the deny lets through. The
  run's reach reads that no such mark stood.

Reason: the fence of a takeover is the loop's mark of the lost owner, and no
standby has another. Behind its earlier checks of the record and of its own
file, the standby refuses `Unfenced` ahead of its ownership write and of
any device command, until the volume's record holds the mark of that owner and
shows every other host it names but the standby fenced: its latest entry there
marked or gone, or nothing left of it there but detach and gone events
(TAKEOVER-FENCE in `crates/kestrike/src/failover/takeover.rs`). A search for
another way found none: outside tests the takeover's write, `take_over` of the
store client, has one caller, `Takeover`, behind that refusal, and the mark has
one writer, `Reconciler::mark_deposed`, which the loop alone calls, once it has
ended that attach entry, has asked for the detach where a listing still shows
the instance, and has read the instance gone in two settled listings and in one
more right ahead of the write. A planned transfer is the running owner's own
write and no takeover. A stopped loop writes nothing, and a denied one can
neither list nor detach. The former texts said that the standby takes over in
both cases, so a correct system failed the game day, and the readiness record
promised a takeover that the code refuses.

The cost: while no loop acts, a shard whose owner is lost and whose active
volume's fence is not complete is served by nobody, and its clients read the
origin. Nothing bounds that time. It ends where the owner serves again on its
own host, which it can while the shard's record names it and its attach has not
ended, or behind the deny's end or the reconciler's return once the fence has
taken its own time. A last mark of that fence that was sent can end the wait
inside the outage as well. The alarms of that time name the zone and no shard,
and each has a window of its own: a stopped loop can raise `status-late` and
`status-absent`, a denied one `instances-unread` and `volumes-unread`. GD-7
takes the unbounded wait out of its claim by name.

The fence asks more of the loop than its calls. It ends the attach of a
shard's owner only where the named standby's host reads live and that host's
report carries the standby's nomination (`Zone::fences` in
`crates/kestrike/src/failover/zone_loop/plan.rs`). The reconciler service of
this repository reads every host's report as unreachable (`NoReports` in
`crates/kestrike-reconciler/src/sources.rs`), so no host reads live, no
nomination arrives and the loop's warm-up hold, under which it plans no step,
never ends in a run whose every admitted directory listed a host of the zone.
The instance listing alone fences nobody. So the prerequisite on the staging
build, one sentence in the twelve packages that hold it, now asks beside
reconciler actuation for a source of host reports that answers for each host of
the zone, a stopped one included. An answer that the host has no report serves.
A host that the source leaves unanswered keeps the warm-up hold of a new run on,
and the loop never reads it lost by its silence. In each of those packages a
loop without that source acts for nobody.

GD-7's package fixes how long a run observes the shards behind the deny and
behind the reconciler's return, and a short observation would fail a sound
system. So its reach names what stands ahead of the takeover's end: the warm-up
of a new run, the standby's report, the settle time ahead of each of the two
settled listings with the surveys that date the detach request and the first
listing, the same for every other entry of the volume that the standby waits
for, and behind the last mark the standby's next read of its role and its
takeover. The verdict on the stopped owner's own host adds no time there, since
the fence ends the attach of an owner that reads live, unknown or lost alike.
All of that is a floor. A provider can carry a detach out late, a call can go
unanswered, the loop can wait for a processor or a disk page until its tick
is spent and then rightly defers (`Budget::in_tick`), and a listing can hold its
reader's write back by that reader's own rule: `Zone::fences`, `ZoneLoop::end`,
`ZoneLoop::release` and `Reconciler::mark_deposed` for the fence,
`Takeover::listing_refuses` for the takeover. So the package states what its
length assumes, as the catalog lists it. Which missing takeover disproves the
run, and which leaves the clause unobserved, stands in `oracle.expected`. What
the loop or the standby left undone although what it waits for stood and nothing
outside held it back is its own fault.
The silent window and the stopped dwell count elsewhere: the loop reads a
stopped host lost, and replaces it as a standby, only behind both. So the
re-enrollment drain has to hold both. It counts from the deny's end and from
the reconciler's return, for each shard that the stopped host owned or stood by
for. For a shard that the host owned, the fence and the takeover stand ahead of
the repair in that time. The drain's budget is null today, and whoever sets it
has to hold the fence, the takeover and the repair in it.

No code changes. Each item of the two classes keeps its id, kind, source, floor
and grade, each package keeps its count of prerequisites, and every package
stays blocked.

This replaces no decision. The entry of 2026-12-24 in
[Decisions](../DECISIONS.md) that opens "A takeover on the retained volume
makes no write" states the fence that these texts now follow.

## Superseded

These are the former texts, each with its place. Each is quoted whole, but where
its line calls it an extract. Each is superseded by
the text that stands at that place now.

- `verification/readiness/failover.json`, the `meaning` of
  `control-plane-outage`: "a control-plane outage, a denied call included, is
  never read as volume or host loss: the reconciler defers and provisions
  nothing, and a standby takeover proceeds without it"
- The same file, the `meaning` of `reconciler-stop`: "with the zone reconciler
  stopped, each named standby still takes its shard over on the surviving volume
  and no volume is created; a predecessor that observes its deposition
  withdraws, no acknowledged invalidation is lost, and standby repair resumes
  when the reconciler returns"
- The same file, the `criterion` of `control-plane-outage-staging`: "a staged
  control-plane deny provisions nothing and is never read as host or volume
  loss, a host stop under it ends in its standby's takeover, and standby repair
  resumes once the deny lifts"
- The same file, the `criterion` of `reconciler-stop-staging`: "with the
  reconciler stopped in staging, a host stop ends in its standbys' takeovers,
  and standby repair resumes when it returns"
- `verification/readiness/gamedays.json`, the `claim` of GD-7: "a control-plane
  deny and a stopped reconciler change no ownership, and with either in place
  one host stop still ends in its standby's takeover"
- The same package, a clause of its `hypothesis`: "with the control-plane calls
  denied, the stopped host's standby takes each of its shards over"
- The same package, a clause of its `hypothesis`: "with the reconciler stopped,
  the stopped host's standby takes each of its shards over"
- The same package, an extract of its `oracle.expected`, from one semicolon to
  the next: "in each phase every
  shard of a host not stopped keeps its owner, no volume is created, no
  generation changes, and each shard of the stopped host is served by its standby
  by the window's end, a shard its standby has not taken over by then being a
  disproof"

Two cases show them false. In the first, a host is lost inside a control-plane
outage, and no takeover of its shards returns a session ahead of the heal. In
the second, the standby's takeover refuses `Unfenced` while the lost owner's
attach stands live in the volume's record, and a stopped loop ends no attach:

- `net::takeover_history_tests::fleet::degraded_tests::a_control_plane_outage_over_a_host_loss_takes_over_by_enrolled_standbys_and_repairs_after_the_heal`
- `failover::takeover::tests::a_takeover_refuses_unfenced_while_the_predecessor_holds_a_live_attach`

The former texts are false of a shard whose active volume's fence is not
complete. The fence is a fact of one volume and not of a host: one lost host can
own two shards on two volumes, one fenced and one not. And on one volume one
other unfenced host can stand beside the lost owner, where the takeover
refuses `Unfenced` as well. A third case shows that:

- `failover::takeover::tests::step_1_refuses_unfenced_while_one_displaced_host_is_unmarked_and_passes_a_gone_entry`

Where a standby can pass both the fence of the shard's active volume, which
stands complete already or whose last mark still lands, and the takeover's other
checks, it takes that shard over with no further act of the loop, and the two
meanings ask for that takeover. A fourth case shows it behind a mark that stands,
with the other checks passed:

- `failover::takeover::tests::a_takeover_proceeds_once_the_mark_stands_and_keeps_the_predecessors_pair`

That takeover makes one call to the control plane, its listing of the volume's
attachments right ahead of its ownership write. Where the control plane is
denied, the takeover needs no successful call, and it makes that one all the
same. A denied call holds it back in no case: the marks then decide. A listing
that is answered refuses it where it shows another instance than the standby's
own, the lost owner's among them, or is wholly readable and leaves the standby's
own out
(`Takeover::listing_refuses` in `crates/kestrike/src/failover/takeover.rs`).

What is lost against the former texts: while the deny stands or the reconciler
is stopped, a user of a shard whose owner is lost and whose active volume's
fence is not complete gets no answer from the cache and reads the origin, and
nothing bounds that time.

GD-7's reach is narrower as well. The run asks for no served request behind a
takeover: it records the standby's first hit where it reads one, and a run with
no such hit leaves that time unobserved and disproves nothing. The former
`oracle.expected` asked that the standby serve each shard of the stopped host by
the window's end. What is lost: a pass of GD-7 shows the takeover and the
completed repair, and need not show that a user's request was served behind
them.

### The histories that a run of GD-7 grades

The former `oracle.reach` of the package named none of the histories below, so a
run in one of them was graded. The present one reads the first four as a failed
injection, and the last leaves the clause on the takeover unobserved. Neither is
a pass:

- a start of the stopped host's owner process had asked the store for a later
  attempt of one of its shards by that stop;
- a volume that the host owns held an ended, detached or marked entry of its
  attach by that stop, as on a host that was draining;
- the directory does not hold the stopped host as active through both phases, as
  where it is being retired;
- the host's instance runs again ahead of the end of that phase's observation or
  of the repair behind it;
- an assumption of the observation's length failed or was not observed, as where
  a call went unanswered or something outside held a process back.

The case: a host that is draining and still owns shards is stopped. What is
lost: a run of it graded the takeover under the former text, and a pass of GD-7
now says nothing of the fence and the takeover in such a history.

### When a stopped host starts again

- The same package, its `restoration`, an extract, the first sentence of the
  steps: "an operator removes the deny, starts the reconciler and the stopped
  hosts."

A stopped host that starts ahead of the observation's end can serve its shards
again on its own host, and the run then shows no takeover. The case: an
observation ends with a shard not taken over. Under the former words the operator
starts the host, and under the present ones it stays stopped until the escalation
rules. What is lost: the zone runs without that host for that time, and a shard
that nobody took over stays unserved as long.

### The other hosts of a volume record

- `docs/runbooks/failover/RB-host-replacement.md`, in step 4, on the takeover of
  the old host as the named standby: "Its takeover commits only behind the zone
  loop's fence mark of the owner: a detach event of the owner's host with no
  instance, behind the owner's ended entry on the shard's active volume record,
  and only while every other host of that record but the standby reads gone or
  marked as well."

It leaves out a third form of a fenced host, a history of detach and gone events
alone, which the fence passed under the former words too (`VolumeRecord::fenced`
of `crates/kestrike/src/failover/records.rs`). The rows "a mark alone" and "an
earlier mark, then a mark alone" of one case hold it:

- `failover::records::tests::fenced_beside_passes_a_gone_or_marked_latest_entry_of_every_other_host_and_names_the_first_that_fails`

What is lost: an operator who finds another host of the record with such a
history can no longer take the former words as the reason that the old host's
takeover cannot commit.
