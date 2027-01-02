# 2027-01-02. A warm load that ends held at every start parks its owner at five attempts past the manifest

A panel of three judges ruled this form in the owner's place, in two
sittings. This file records the bound as it stands in the tree with the
change that brings it.

The bound. `fall_back` (`crates/kestrike/src/host/fallback.rs`,
HELD-WARM-PARK) judges one count behind its verdict and its one drop.
Where it asked the store for no drop (a hold, a kept end, or a drop that
its own writer refused ahead of the request) and the shard record that
the tenure named counts `HELD_WARM_ENDS` (5) attempts or more past its
manifest, the end of a warm bring-up that held at its tenure, or whose
turn unwound, becomes `Exit::Refused(Refusal::WarmLoad)`. That exit
parks, with the record unchanged: the custody is released and the
caller's stop has returned ahead of the park, and the park writes
nothing to the store and sends the device no command. Under five the end
is what it was: its process ends, and whether a next start follows is
its supervisor's.

The figure. `ShardRecord::attempts_past_manifest`
(`crates/kestrike/src/failover/records.rs`) is `E` less the attempt of
the newest tenure whose session the named checkpoint or a suffix of the
ancestry carries, among the sessions the record bounds
(`ShardRecord::bounds_session`): an activated session of the record's
generation at or below `g*2^32 + 2E`. Every committed bump and takeover
write since that tenure adds one, so the figure is a ceiling on the held
warm ends in a row. A history in which every start served and left its
own session in the checkpoint or in a suffix reaches 2, a transfer's
write and the target's bump. A manifest that names no session the record
bounds counts from the generation's start.

A session ahead of `E` counts for no tenure. No writer of the record
leaves one, and a damaged record can hold one. The ticket of this work
named the edge "a difference below zero reads zero": under that reading
a checkpoint session ahead of `E` held the figure at zero at every
start, so the bound never came for such a record. The rule above
replaces it. No difference below zero is left to read, and a session
ahead of `E` can raise the figure and never lowers it.

How the park ends. No timer and no load ends it. It ends at a changed
role, at a role read that fails on a withdrawn store client or that
unwinds, or at a stop request, and the process that follows runs a whole
next start with its own Report, bump, Preempt-and-Abort, second Report
and page fences. Where the record names no standby, the stop is an
operator's act, step P1 of
`docs/runbooks/failover/RB-blocker.md`. The park behind a turn that
unwound reads no role and is left at a stop request alone; the decision
of the same day on that park
(`2027-01-02-0517-held-warm-park-says-one-line-and-reads-no-role-behind-an-unwinding.md`)
says why.

Reason: each rerun of such a load spends one epoch and one fence of
every coverage page and never serves. Five stands above every history
with no held end, and it leaves four reruns under the supervisor's
backoff (`supervise::BACKOFF_US` doubling to `supervise::BACKOFF_CAP_US`)
to a cause that passes: a read the device failed, a recovery clock its
provider has not yet synchronised, a helper thread the host could not
start. The count reads the shard record alone and no field of the load's
account, and it adds no field and no store write.

The price. A cause that would have passed at a later start is given no
later start by the bound. The owner then stands parked, a running
process that holds no device, until its role changes or it is stopped.
The judges took this cost with the form, and nothing measures how often
it falls: no file of the tree states how long a failed read, an
untrusted clock or a failed helper start lasts.

Rejected:

- A second count for an end the device left unread, or a bound by time.
  One count judges every held warm end, so that the decision reads
  nothing of the load's account.
- A new field of the shard record, or a store write at the park. The
  figure is read from what the record holds already.
- A status of the parked process. The standing rule has a parked process
  with no served tenure publish nothing, so what the host reports
  through the park is what the start handed over ahead of it.
- A drop that the fallback attempted parks nothing, whatever came of it.
  One that committed cleared the checkpoint, and behind one of unknown
  outcome, one the store refused and one that was never sent the next
  start reads the record again.

Limits. The bound covers none of these: a process that dies inside its
load, whose next start counts its bump; an owner that serves and then
dies at every start, which raises the same figure where those tenures
leave no session of their own in the manifest; a cold start, whose
record names no checkpoint; a hold or an unwinding of the start-up
ahead of an owner; an unwinding of the fallback or of the custody's
release, which ends the incarnation unwound; a stop of the custody that
is not proven, behind which no park runs; and a start that ends on a
fault, which is no hold. Behind tenures that served and left no session
of their own, the first warm end can park with fewer than five such
ends in a row. `docs/DECISIONS.md` keeps its entry of 2026-12-13 on a
refused load that holds with the record unchanged: the park holds the
record unchanged as well.
