------------------------------ MODULE Recovery ------------------------------
(* One key's records across a process death and its recovery, at small     *)
(* finite bounds.                                                          *)
(*                                                                         *)
(* Seven components stay separate. The volatile state is the incarnation's *)
(* bindings, its queued writes, its replay position and the extents it     *)
(* reused after recovery; the persistent state is the media, the published *)
(* roots and the issuer's last generation; the old process holds the dead  *)
(* incarnation's outstanding writes; observation holds each recovery-safe  *)
(* exclusion's acknowledgment; exclusion holds the protected exclusions;   *)
(* freshness is the invalidation feed and its floor, the highest observed  *)
(* acknowledged cursor; and protected extents are the units an exclusion   *)
(* keeps from reuse. A ghost map records each generation's label, issue    *)
(* count and invalidation cursor and decides nothing.                      *)
(*                                                                         *)
(* Crash resets the volatile state, moves its queued writes to the old     *)
(* process and keeps every other component and the ghost map unchanged;  *)
(* each old write then lands as one whole unit or not at all. Recovery     *)
(* binds a label only to a durable published root that no exclusion names  *)
(* and no replayed invalidation names, once replay reached the floor, and  *)
(* ends Recovered or Withheld; the recovered incarnation fills on, and     *)
(* issuing past the last generation ends Exhausted and halts the owner.    *)
(* `Replacement` is the hypothesis under which a label's successor root    *)
(* may publish once its predecessors are excluded; `Fence` enables a       *)
(* persistence fence that makes every queued write durable at once.        *)
(* `ReopenMode` selects a second model, the repeated starts of one         *)
(* single-reach owner. Each mode holds the other model's variables fixed.  *)
EXTENDS Naturals, FiniteSets, Sequences

CONSTANTS
    Labels,       \* the labels one key's records carry, positive numbers
    Units,        \* media extents; each record occupies one
    Gens,         \* record generations the owner may issue, positive numbers
    Cursors,      \* invalidation feed positions, from 0; each invalidation takes the next
    Replacement,  \* hypothesis: a successor root may replace its label's excluded ones
    Fence         \* a persistence fence may make every queued write durable

Rec == [l : Labels, g : Gens]
QueuedWrite == [r : Rec, u : Units]
Empty == [l |-> 0, g |-> 0]
Terminal == {"Recovered", "Withheld", "Exhausted"}
Acked == {"emitted", "observed", "unobserved"}

\* vol: volatile; per: persistent; old: old process; obs: observation;
\* excl: exclusion; fresh: invalidation feed and floor; prot: protected extents;
\* issued: ghost map of each generation's label, issue count and invalidation
\* cursor; done: the run's phase or terminal.
VARIABLES vol, per, old, obs, excl, fresh, prot, issued, done
recoveryVars == <<vol, per, old, obs, excl, fresh, prot, issued, done>>

VolInit == [index |-> [l \in Labels |-> 0], queue |-> {}, replayed |-> 0, reused |-> {}]
Running == done = "running"
\* The running incarnation, or the recovered one once recovery ended.
Filling == done \in {"running", "Recovered", "Withheld"}
Entry == [r : Rec, at : Cursors \ {0}]
Holds(u, r) == per.media[u] = r
Durable(r) == \E u \in Units : Holds(u, r)
Admissible == per.roots \ excl
Outstanding == vol.queue \cup old.q
Bound(l) == [l |-> l, g |-> vol.index[l]]
\* Fill and reuse need the admissible-root proof. The binding conjunct reads
\* the in-memory index, whose every binding names an admissible root, so the
\* root conjunct covers it within the model's bounds. A protected extent and a
\* unit an outstanding write targets stay ineligible; the recovered incarnation
\* reuses only once the old process's writes are proven stopped, and the
\* old-queue conjunct abstracts that proof.
Free(u) == /\ \A r \in Admissible : ~Holds(u, r)
           /\ \A l \in Labels : vol.index[l] # 0 => ~Holds(u, Bound(l))
           /\ u \notin prot
           /\ \A w \in Outstanding : w.u # u
Last == CHOOSE g \in Gens : \A h \in Gens : h <= g
\* Each place a record stands or will land: a unit holding it, or the unit
\* an outstanding write of it targets.
Places(r) == {u \in Units : Holds(u, r)} \cup {w.u : w \in {x \in Outstanding : x.r = r}}

RecoveryTypeOK ==
    /\ vol \in [index : [Labels -> Gens \cup {0}], queue : SUBSET QueuedWrite,
                replayed : Cursors, reused : SUBSET Units]
    /\ per \in [media : [Units -> Rec \cup {Empty}], roots : SUBSET Rec, next : Gens \cup {0}]
    /\ old \in [q : SUBSET QueuedWrite, landed : BOOLEAN]
    /\ obs \in [Rec -> {"none", "requested"} \cup Acked]
    /\ excl \subseteq Rec
    /\ fresh \in [feed : SUBSET Entry, top : Cursors, floor : Cursors]
    /\ prot \subseteq Units
    /\ issued \in [Gens -> [l : Labels \cup {0}, n : 0..2, at : Cursors]]
    /\ done \in {"running", "crashed"} \cup Terminal

RecoveryInit ==
    /\ vol = VolInit
    /\ per = [media |-> [u \in Units |-> Empty], roots |-> {}, next |-> 0]
    /\ old = [q |-> {}, landed |-> FALSE]
    /\ obs = [r \in Rec |-> "none"]
    /\ excl = {}
    /\ fresh = [feed |-> {}, top |-> 0, floor |-> 0]
    /\ prot = {}
    /\ issued = [g \in Gens |-> [l |-> 0, n |-> 0, at |-> 0]]
    /\ done = "running"

\* The reopen model's variable is named `r`, so each binder from here on names
\* a record of Rec `rec`.
CONSTANTS ReopenMode
CONSTANTS EpochCap, Stops, StoreFault, Late, RereadFault, HeldName, ColdOnly, ReadFaultAt, ClearFault
VARIABLES r, hold, roots, newest, p, owed, cuts, lossy, journal, io, readFault, clearFault
reopenVars == <<r, hold, roots, newest, p, owed, cuts, lossy, journal, io, readFault, clearFault>>
vars == <<recoveryVars, reopenVars>>

RecoveryRun == ~ReopenMode /\ UNCHANGED reopenVars
ReopenRun == ReopenMode /\ UNCHANGED recoveryVars

\* The issuer persists its last generation and issues the next to `l`,
\* whose record's write is queued to a free unit.
Fill(l, u) ==
    /\ RecoveryRun
    /\ Filling
    /\ per.next + 1 \in Gens
    /\ Free(u)
    /\ LET g == per.next + 1
       IN /\ per' = [per EXCEPT !.next = g]
          /\ issued' = [issued EXCEPT ![g] = [l |-> l, n |-> IF @.n = 0 THEN 1 ELSE 2, at |-> 0]]
          /\ vol' = [vol EXCEPT !.queue = @ \cup {[r |-> [l |-> l, g |-> g], u |-> u]}]
    /\ UNCHANGED <<old, obs, excl, fresh, prot, done>>

\* Every generation is issued: the owner ends with the typed outcome.
Exhaust ==
    /\ RecoveryRun
    /\ Filling
    /\ per.next = Last
    /\ done' = "Exhausted"
    /\ UNCHANGED <<vol, per, old, obs, excl, fresh, prot, issued>>

\* A queued write lands durably as one whole unit.
Land(w) ==
    /\ RecoveryRun
    /\ Filling
    /\ w \in vol.queue
    /\ per' = [per EXCEPT !.media[w.u] = w.r]
    /\ vol' = [vol EXCEPT !.queue = @ \ {w}]
    /\ UNCHANGED <<old, obs, excl, fresh, prot, issued, done>>

\* The persistence fence makes every queued write of the running
\* incarnation durable at once.
PersistFence ==
    /\ RecoveryRun
    /\ Fence
    /\ Running
    /\ vol.queue # {}
    /\ per' = [per EXCEPT !.media = [u \in Units |->
                 IF \E w \in vol.queue : w.u = u
                 THEN (CHOOSE w \in vol.queue : w.u = u).r ELSE @[u]]]
    /\ vol' = [vol EXCEPT !.queue = {}]
    /\ UNCHANGED <<old, obs, excl, fresh, prot, issued, done>>

\* A durable record whose extent no outstanding write targets publishes its
\* root and becomes visible. A label's first root publishes alone; under
\* the replacement hypothesis a successor publishes once every other root
\* of its label is excluded.
Publish(rec) ==
    /\ RecoveryRun
    /\ Running
    /\ rec \notin per.roots
    /\ Durable(rec)
    /\ \A u \in Units : Holds(u, rec) => \A w \in Outstanding : w.u # u
    /\ \A q \in per.roots : q.l = rec.l => Replacement /\ q \in excl
    /\ per' = [per EXCEPT !.roots = @ \cup {rec}]
    /\ vol' = [vol EXCEPT !.index[rec.l] = rec.g]
    /\ UNCHANGED <<old, obs, excl, fresh, prot, issued, done>>

\* A client asks for a recovery-safe exclusion of a published root.
RequestExclude(rec) ==
    /\ RecoveryRun
    /\ Running
    /\ rec \in per.roots
    /\ obs[rec] = "none"
    /\ obs' = [obs EXCEPT ![rec] = "requested"]
    /\ UNCHANGED <<vol, per, old, excl, fresh, prot, issued, done>>

\* The protected exclusion: the root leaves the admissible set, its extent
\* stays protected and its binding ends.
Exclude(rec) ==
    /\ RecoveryRun
    /\ Running
    /\ obs[rec] = "requested"
    /\ rec \notin excl
    /\ excl' = excl \cup {rec}
    /\ prot' = prot \cup {u \in Units : Holds(u, rec)}
    /\ vol' = [vol EXCEPT !.index[rec.l] = IF @ = rec.g THEN 0 ELSE @]
    /\ UNCHANGED <<per, old, obs, fresh, issued, done>>

\* The owner emits the exclusion's acknowledgment once the exclusion holds.
Ack(rec) ==
    /\ RecoveryRun
    /\ Running
    /\ obs[rec] = "requested"
    /\ rec \in excl
    /\ obs' = [obs EXCEPT ![rec] = "emitted"]
    /\ UNCHANGED <<vol, per, old, excl, fresh, prot, issued, done>>

\* The living client consumes the acknowledgment.
Observe(rec) ==
    /\ RecoveryRun
    /\ Running
    /\ obs[rec] = "emitted"
    /\ obs' = [obs EXCEPT ![rec] = "observed"]
    /\ UNCHANGED <<vol, per, old, excl, fresh, prot, issued, done>>

\* The acknowledgment is lost or its consumer died before consuming it.
Lose(rec) ==
    /\ RecoveryRun
    /\ obs[rec] = "emitted"
    /\ obs' = [obs EXCEPT ![rec] = "unobserved"]
    /\ UNCHANGED <<vol, per, old, excl, fresh, prot, issued, done>>

\* An observed exclusion releases its extent's protection.
Unprotect(u) ==
    /\ RecoveryRun
    /\ Running
    /\ u \in prot
    /\ \A rec \in excl : Holds(u, rec) => obs[rec] = "observed"
    /\ prot' = prot \ {u}
    /\ UNCHANGED <<vol, per, old, obs, excl, fresh, issued, done>>

\* A live invalidation ends the binding in memory and appends it to the
\* invalidation feed at the next cursor, which the ghost map records against
\* the record's generation; it records no exclusion.
LiveInvalidate(l) ==
    /\ RecoveryRun
    /\ Running
    /\ vol.index[l] # 0
    /\ fresh.top + 1 \in Cursors
    /\ vol' = [vol EXCEPT !.index[l] = 0]
    /\ fresh' = [fresh EXCEPT !.feed = @ \cup {[r |-> Bound(l), at |-> fresh.top + 1]},
                              !.top = @ + 1]
    /\ issued' = [issued EXCEPT ![vol.index[l]].at = fresh.top + 1]
    /\ UNCHANGED <<per, old, obs, excl, prot, done>>

\* The living client observes the acknowledgment of the invalidation at
\* cursor `c`, which raises the floor. A client observes only while the
\* incarnation that sent the acknowledgment lives: a response still in a
\* dead incarnation's link is emission only, so the floor stands fixed at
\* the crash.
FreshAck(c) ==
    /\ RecoveryRun
    /\ Running
    /\ fresh.floor < c /\ c <= fresh.top
    /\ fresh' = [fresh EXCEPT !.floor = c]
    /\ UNCHANGED <<vol, per, old, obs, excl, prot, issued, done>>

\* Process death: the volatile state resets and its queued writes move to
\* the old process.
Crash ==
    /\ RecoveryRun
    /\ Running
    /\ vol' = VolInit
    /\ old' = [old EXCEPT !.q = vol.queue]
    /\ done' = "crashed"
    /\ UNCHANGED <<per, obs, excl, fresh, prot, issued>>

\* An old-process write lands late as one whole unit of its own record.
OldLand(w) ==
    /\ RecoveryRun
    /\ w \in old.q
    /\ per' = [per EXCEPT !.media[w.u] = w.r]
    /\ old' = [q |-> old.q \ {w}, landed |-> TRUE]
    /\ UNCHANGED <<vol, obs, excl, fresh, prot, issued, done>>

\* An old-process write never lands.
OldDrop(w) ==
    /\ RecoveryRun
    /\ w \in old.q
    /\ old' = [old EXCEPT !.q = @ \ {w}]
    /\ UNCHANGED <<vol, per, obs, excl, fresh, prot, issued, done>>

\* Recovery replays the invalidation feed one cursor further.
Replay ==
    /\ RecoveryRun
    /\ done = "crashed"
    /\ vol.replayed + 1 \in Cursors
    /\ vol' = [vol EXCEPT !.replayed = @ + 1]
    /\ UNCHANGED <<per, old, obs, excl, fresh, prot, issued, done>>

\* Recovery binds each label to its one eligible root once replay reached
\* the floor, a root being eligible when it is published, unexcluded and
\* durable and no invalidation the replay covered names it, and ends
\* Recovered when it bound one, else Withheld.
Recover ==
    /\ RecoveryRun
    /\ done = "crashed"
    /\ LET Eligible(l) == {rec \in Admissible : /\ rec.l = l /\ Durable(rec)
                                                /\ \A e \in fresh.feed : e.r = rec => e.at > vol.replayed}
           Covered == vol.replayed >= fresh.floor
           index == [l \in Labels |-> IF Covered /\ Cardinality(Eligible(l)) = 1
                                      THEN (CHOOSE rec \in Eligible(l) : TRUE).g ELSE 0]
       IN /\ vol' = [vol EXCEPT !.index = index]
          /\ done' = IF \E l \in Labels : index[l] # 0 THEN "Recovered" ELSE "Withheld"
    /\ UNCHANGED <<per, old, obs, excl, fresh, prot, issued>>

\* The recovered incarnation claims a free extent.
Reuse(u) ==
    /\ RecoveryRun
    /\ done \in {"Recovered", "Withheld"}
    /\ u \notin vol.reused
    /\ Free(u)
    /\ vol' = [vol EXCEPT !.reused = @ \cup {u}]
    /\ UNCHANGED <<per, old, obs, excl, fresh, prot, issued, done>>

\* A terminal run with no old work outstanding stutters.
Finished ==
    /\ done \in Terminal
    /\ old.q = {}
    /\ UNCHANGED vars

-----------------------------------------------------------------------------
\* A successor is visible only after every other root of its label is
\* excluded.
XBeforeV == \A l \in Labels : vol.index[l] # 0 =>
                \A q \in per.roots : (q.l = l /\ q.g # vol.index[l]) => q \in excl

\* An exclusion's acknowledgment is emitted only after the exclusion holds.
AckAfterX == \A rec \in Rec : obs[rec] \in Acked => rec \in excl

\* A binding names a record durable on the media.
AdmissionNeedsEvidence == \A l \in Labels : vol.index[l] # 0 => Durable(Bound(l))

\* A recovered binding needs replay at or past the floor.
RecoveredNeedsReplay ==
    (done \in {"Recovered", "Withheld"} /\ \E l \in Labels : vol.index[l] # 0)
        => vol.replayed >= fresh.floor

\* A recovered binding names no record whose invalidation the replay
\* covered, acknowledged or not: the ghost cursor of every bound record is
\* above the replay position.
ReplayHonored == done \in {"Recovered", "Withheld"} =>
                     \A l \in Labels : vol.index[l] # 0 => issued[vol.index[l]].at \notin 1..vol.replayed

\* A binding names a published root.
AdmitAuthorized == \A l \in Labels : vol.index[l] # 0 => Bound(l) \in per.roots

\* After a crash no binding names a record whose invalidation's
\* acknowledgment was observed: the ghost cursor of every bound record is
\* above the floor, whatever the feed recovery replayed still holds.
ServeFresh == done \in {"crashed", "Recovered", "Withheld"} =>
                  \A l \in Labels : vol.index[l] # 0 => issued[vol.index[l]].at \notin 1..fresh.floor

\* An admissible root keeps its record, and a reused extent holds none.
ReuseTwoProofs ==
    /\ \A rec \in Admissible : Durable(rec)
    /\ \A u \in vol.reused : \A rec \in Admissible : ~Holds(u, rec)

\* Every queued, outstanding or published record carries a generation
\* issued to its own label and stands or lands in one place, and no
\* generation is issued twice.
GenerationNeverReissued ==
    /\ \A g \in Gens : issued[g].n <= 1
    /\ \A rec \in {w.r : w \in vol.queue \cup old.q} \cup per.roots : issued[rec.g].l = rec.l
    /\ \A rec \in Rec : Cardinality(Places(rec)) <= 1

\* Every record on the media, late old-process work included, carries a
\* generation issued to its own label.
LateWorkKeepsIdentity ==
    \A u \in Units : per.media[u] # Empty => issued[per.media[u].g].l = per.media[u].l

\* A reused extent, or one the recovered incarnation's queued write targets,
\* is one no outstanding old write may still land on.
UnknownIneligible == \A u \in vol.reused \cup {w.u : w \in vol.queue} :
                         \A w \in old.q : w.u # u

\* A binding names no excluded record and no record whose exclusion was
\* acknowledged.
ExcludedStayOut == \A l \in Labels : vol.index[l] # 0 =>
                       Bound(l) \notin excl /\ obs[Bound(l)] \notin Acked

\* Every exclusion rests on a recovery-safe request; a live invalidation
\* adds none.
LiveAckIsNotExclusion == \A rec \in excl : obs[rec] # "none"

\* While the incarnation runs, no binding names an invalidated record: the
\* live invalidation ended the binding it addressed.
LiveBindingFresh == Running => \A l \in Labels : vol.index[l] # 0 => issued[vol.index[l]].at = 0

\* The run ends Exhausted only once every generation is issued.
ExhaustionIsTyped == done = "Exhausted" => \A g \in Gens : issued[g].n # 0

\* An excluded root keeps its record until its acknowledgment is observed:
\* protection holds the extent, and only the observation releases it.
ProtectedUntilObserved == \A rec \in excl : obs[rec] # "observed" => Durable(rec)

-----------------------------------------------------------------------------
(* One single-reach device, its owner and the exact-version store.         *)
(* The cold branch surveys and clears three journal units with two cells. *)
Slots == 1..2
Cells == 1..2
Journal == 1..3
Medium == 0..4
ReadSpan(i) == IF i = 1 THEN 1..2 ELSE {3}
Ids == {"a", "b"}
NoName == "unnamed"
Names == {NoName, "verifies", "droppable", "held"}
Writes == {"enroll", "bump", "confirm", "pending", "commit", "drop", "name"}
Asks == {"first", "again", "last", "third"}
Copies == 2
NoLate == [op |-> "none", id |-> "a", valid |-> FALSE, n |-> 0]
ColdPCs == {"survey", "resurvey", "clear", "verify", "first", "second", "opened", "commit"}
LivePCs == {"warm-live", "cold-live", "name", "release-after"}
PCs == Writes \cup ColdPCs \cup LivePCs \cup
    {"down", "hold", "recheck", "release", "inspect", "warm", "fallback",
     "park-shard", "park-volume", "clear-held", "clear-refused"}

\* sent: the bytes, an id for each, that this attempt's uncertain asks of its
\* basis carried; ask: the ask the caller waits on, "last" behind a silent
\* one; own: one of those asks committed; late: one of them can settle later;
\* moved: the caller was told that the record moved.
Idle == [pc |-> "down", fresh |-> FALSE, current |-> TRUE, id |-> "a", first |-> 1,
         sent |-> {}, ask |-> "first", own |-> FALSE, late |-> FALSE, moved |-> FALSE]
EmptyIO == [reads |-> <<0, 0>>, marked |-> {}, span |-> {}, clean |-> FALSE, order |-> <<>>]
Blank == <<"blank", "blank">>

ReopenInit ==
    /\ cuts = Stops /\ lossy = StoreFault /\ owed = NoLate
    /\ newest = 0 /\ hold = FALSE /\ io = EmptyIO
    /\ readFault = (ReadFaultAt # "none") /\ clearFault = ClearFault
    /\ \/ /\ ~ColdOnly
          /\ r = [e |-> 0, enrolled |-> FALSE, label |-> "none", id |-> "a", named |-> NoName]
          /\ roots = Blank /\ p = Idle /\ journal = {}
       \/ /\ ~ColdOnly
          /\ r \in {[e |-> 1, enrolled |-> TRUE, label |-> "committed", id |-> "a", named |-> n] :
                      n \in {"verifies", "droppable"} \cup (IF HeldName THEN {"held"} ELSE {})}
          /\ roots = <<"a", "a">> /\ p = Idle /\ journal \in SUBSET Journal
       \/ /\ ColdOnly
          /\ r \in {[e |-> 1, enrolled |-> TRUE, label |-> l, id |-> "a", named |-> NoName] :
                      l \in {"pending", "committed"}}
          /\ roots = IF r.label = "pending" THEN Blank ELSE <<"a", "a">>
          /\ p = [Idle EXCEPT !.pc = "inspect"] /\ journal \in SUBSET Journal

ReopenTypeOK ==
    /\ r \in [e: 0..EpochCap, enrolled: BOOLEAN, label: {"none", "pending", "committed"}, id: Ids, named: Names]
    /\ hold \in BOOLEAN /\ roots \in [Slots -> Ids \cup {"blank", "torn"}] /\ newest \in 0..2
    /\ p \in [pc: PCs, fresh: BOOLEAN, current: BOOLEAN, id: Ids, first: Slots, sent: SUBSET Ids,
            ask: Asks, own: BOOLEAN, late: BOOLEAN, moved: BOOLEAN]
    /\ owed \in [op: Writes \cup {"none", "spent"}, id: Ids, valid: BOOLEAN, n: 0..Copies]
    /\ cuts \in 0..Stops /\ lossy \in BOOLEAN
    /\ journal \subseteq Medium
    /\ io \in [reads: [Cells -> 0..3], marked: SUBSET Journal, span: SUBSET Medium,
               clean: BOOLEAN, order: {<<>>, <<1>>, <<2>>, <<1, 2>>, <<2, 1>>}]
    /\ readFault \in BOOLEAN /\ clearFault \in BOOLEAN

Live == p.pc \in LivePCs
\* p behind its write: the asks of the basis are forgotten.
Left(pc) == [p EXCEPT !.pc = pc, !.sent = {}, !.ask = "first", !.own = FALSE, !.late = FALSE]
At(pc) == p' = Left(pc)
DelayRelease == FALSE
TornIsForeign == FALSE
CanDrop == TRUE
ParkUnread == FALSE
SkipCommit == FALSE
GoesOnByRead == FALSE
RefusalIsFinal == p.sent = {}
AsksOn == p.ask # "last"
Further(id) == id
FirstSlot == IF newest = 1 THEN 2 ELSE 1
Other(i) == 3 - i
NextId == IF r.id = "a" THEN "b" ELSE "a"
NeedRelease == IF DelayRelease THEN "inspect" ELSE "release"

Start ==
    /\ ReopenRun
    /\ p.pc = "down"
    /\ LET first == IF r.e = 0 THEN "hold"
                    ELSE IF hold /\ r.named # NoName THEN "park-shard" ELSE "bump"
       IN p' = [Idle EXCEPT !.pc = first, !.fresh = (r.e = 0)]
    /\ io' = EmptyIO
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, readFault, clearFault>>

Hold ==
    /\ ReopenRun
    /\ p.pc = "hold"
    /\ hold' = TRUE
    /\ At(IF r.enrolled THEN "bump" ELSE "enroll")
    /\ UNCHANGED <<r, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Write(op, id) ==
    CASE op = "enroll" -> [r EXCEPT !.enrolled = TRUE]
      [] op = "bump" -> [r EXCEPT !.e = IF @ < EpochCap THEN @ + 1 ELSE @]
      [] op = "pending" -> [r EXCEPT !.label = "pending", !.id = id]
      [] op = "commit" -> [r EXCEPT !.label = "committed"]
      [] op = "drop" -> [r EXCEPT !.named = NoName]
      [] op = "name" -> [r EXCEPT !.named = "verifies"]
      [] OTHER -> r
After(op) ==
    CASE op = "enroll" -> "bump"
      [] op = "bump" -> IF p.fresh THEN "confirm" ELSE IF hold THEN NeedRelease ELSE "inspect"
      [] op = "confirm" -> NeedRelease
      [] op = "pending" -> "survey"
      [] op = "commit" -> "cold-live"
      [] op = "name" -> IF hold THEN "release-after" ELSE "cold-live"
      [] OTHER -> "down"

AckWrite ==
    /\ ReopenRun
    /\ p.pc \in Writes /\ p.current
    /\ r' = Write(p.pc, p.id)
    /\ owed' = [owed EXCEPT !.valid = FALSE]
    /\ At(After(p.pc))
    /\ UNCHANGED <<hold, roots, newest, cuts, lossy, journal, io, readFault, clearFault>>

Unanswered == IF p.pc = "confirm" THEN "recheck" ELSE "down"

\* The store refuses the condition. The caller of a first ask is told that the
\* record moved; behind an uncertain ask the outcome is unknown.
StaleWrite ==
    /\ ReopenRun
    /\ p.pc \in Writes /\ ~p.current
    /\ p' = IF GoesOnByRead /\ p.sent # {} THEN Left(After(p.pc))
            ELSE [Left(Unanswered) EXCEPT !.moved = RefusalIsFinal]
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

\* Every copy that can settle later is of one basis.
CanOwe == Late /\ (owed.op = "none" \/ (p.late /\ owed.n < Copies))
Owe == owed' = [op |-> p.pc, id |-> p.id, valid |-> TRUE, n |-> owed.n + 1]

LoseReply ==
    /\ ReopenRun
    /\ p.pc \in Writes /\ p.current /\ lossy
    /\ At(Unanswered)
    /\ \/ UNCHANGED <<r, owed>>
       \/ /\ r' = Write(p.pc, p.id)
          /\ owed' = [owed EXCEPT !.valid = FALSE]
       \/ CanOwe /\ Owe /\ UNCHANGED r
    /\ UNCHANGED <<hold, roots, newest, cuts, lossy, journal, io, readFault, clearFault>>

\* An ask ends in doubt and the attempt sends the write again on its basis.
\* The ask left the old value, committed, or can settle later.
AskAgain(ask) ==
    /\ ReopenRun
    /\ p.pc \in Writes /\ lossy
    /\ LET next == [p EXCEPT !.sent = @ \cup {p.id}, !.id = Further(p.id), !.ask = ask]
       IN \/ p' = next /\ UNCHANGED <<r, owed>>
          \/ /\ p.current
             /\ p' = [next EXCEPT !.current = FALSE, !.own = TRUE]
             /\ r' = Write(p.pc, p.id)
             /\ owed' = [owed EXCEPT !.valid = FALSE]
          \/ /\ p.current /\ CanOwe
             /\ p' = [next EXCEPT !.late = TRUE]
             /\ Owe /\ UNCHANGED r
    /\ UNCHANGED <<hold, roots, newest, cuts, lossy, journal, io, readFault, clearFault>>

ThrottleWrite == AsksOn /\ AskAgain(IF p.ask = "last" THEN "third" ELSE "again")
SilentWrite == p.ask = "first" /\ AskAgain("last")

HealStore ==
    /\ ReopenRun
    /\ lossy /\ lossy' = FALSE
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, journal, io, readFault, clearFault>>

LandLate ==
    /\ ReopenRun
    /\ owed.op \in Writes
    /\ r' = IF owed.valid THEN Write(owed.op, owed.id) ELSE r
    /\ p' = IF owed.valid THEN [p EXCEPT !.current = FALSE, !.own = p.late] ELSE p
    /\ owed' = IF owed.n > 1 THEN [owed EXCEPT !.valid = FALSE, !.n = @ - 1]
               ELSE [NoLate EXCEPT !.op = "spent"]
    /\ UNCHANGED <<hold, roots, newest, cuts, lossy, journal, io, readFault, clearFault>>

ReadConfirm ==
    /\ ReopenRun
    /\ p.pc = "recheck"
    /\ At("down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

ReadUnknown ==
    /\ ReopenRun
    /\ p.pc = "recheck" /\ lossy
    /\ At(IF ParkUnread THEN "park-shard" ELSE "down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

RereadRefused ==
    /\ ReopenRun
    /\ RereadFault /\ p.pc = "recheck"
    /\ At("park-shard")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Release ==
    /\ ReopenRun
    /\ p.pc \in {"release", "release-after"}
    /\ hold' = FALSE
    /\ At(IF p.pc = "release" THEN "inspect" ELSE "cold-live")
    /\ UNCHANGED <<r, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Inspect ==
    /\ ReopenRun
    /\ p.pc = "inspect"
    /\ LET seen == {roots[i] : i \in Slots} \cap Ids
           refused == ~(seen \subseteq {r.id}) \/
                      (r.named # NoName /\ r.label # "committed") \/
                      (seen = {} /\ (r.label = "committed" \/
                          (TornIsForeign /\ r.label = "pending" /\ roots[1] = "torn")))
           next == CASE refused -> "park-shard"
                     [] r.named = "verifies" -> "warm"
                     [] r.named \in {"droppable", "held"} -> "fallback"
                     [] seen = {} /\ ~ColdOnly -> "pending"
                     [] OTHER -> "survey"
       IN p' = [p EXCEPT !.pc = next, !.id = IF next = "pending" THEN NextId ELSE r.id,
                         !.first = FirstSlot]
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Warm ==
    /\ ReopenRun
    /\ p.pc = "warm"
    /\ At("warm-live")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Fallback ==
    /\ ReopenRun
    /\ p.pc = "fallback"
    /\ At(IF CanDrop /\ r.named # "held" THEN "drop" ELSE "down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

OfferName ==
    /\ ReopenRun
    /\ ~ColdOnly /\ p.pc = "cold-live" /\ r.named = NoName
    /\ At("name")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Surveying == p.pc \in {"survey", "resurvey", "verify"}
IssueRead(i) ==
    /\ ReopenRun
    /\ Surveying /\ io.reads[i] = 0
    /\ i = 1 \/ io.reads[1] # 0
    /\ io' = [io EXCEPT !.reads[i] = 1]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, readFault, clearFault>>

\* A read ends with success over the bytes that it returned. They hold the
\* medium's claims of the span, or others, as a read of another range does.
CompleteRead(i) ==
    /\ ReopenRun
    /\ Surveying /\ io.reads[i] = 1
    /\ ~(ReadFaultAt = "verify" /\ readFault /\ p.pc = "verify")
    /\ \E returned \in SUBSET ReadSpan(i) :
        /\ io' = [io EXCEPT !.reads[i] = 2, !.marked = @ \cup returned]
        /\ IF returned = ReadSpan(i) \cap journal THEN UNCHANGED readFault
           ELSE ReadFaultAt = "either" /\ readFault /\ readFault' = FALSE
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, clearFault>>

FailRead(i) ==
    /\ ReopenRun
    /\ Surveying /\ io.reads[i] = 1 /\ readFault
    /\ ReadFaultAt = "either" \/ p.pc = "verify"
    /\ readFault' = FALSE
    /\ io' = [io EXCEPT !.reads[i] = 3, !.marked = @ \cup ReadSpan(i)]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, clearFault>>

\* A survey that marks nothing is followed by a second one of the whole range,
\* and the roots wait for both.
SkipSecondSurvey == FALSE
FinishSurvey ==
    /\ ReopenRun
    /\ Surveying /\ \A i \in Cells : io.reads[i] \in {2, 3}
    /\ CASE p.pc = "verify" ->
               /\ At(IF io.marked = {} THEN "clear-held" ELSE "clear-refused")
               /\ UNCHANGED io
         [] p.pc = "survey" /\ io.marked = {} /\ ~SkipSecondSurvey ->
               /\ At("resurvey")
               /\ io' = [io EXCEPT !.reads = <<0, 0>>]
         [] OTHER ->
               /\ At(IF io.marked = {} THEN "first" ELSE "clear")
               /\ io' = [io EXCEPT !.clean = (io.reads = <<2, 2>> /\ journal \cap Journal = {})]
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, readFault, clearFault>>

ClearRun(lo) == IF lo + 1 \in io.marked THEN lo..(lo + 1) ELSE {lo}
IssueClear ==
    /\ ReopenRun
    /\ p.pc = "clear" /\ io.span = {} /\ io.marked # {}
    /\ LET lo == CHOOSE u \in io.marked : \A v \in io.marked : u <= v
       IN io' = [io EXCEPT !.span = ClearRun(lo)]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, readFault, clearFault>>

SkipVerification == FALSE
CompleteClear ==
    /\ ReopenRun
    /\ p.pc = "clear" /\ io.span # {}
    /\ journal' = journal \ io.span
    /\ LET remaining == io.marked \ io.span
       IN /\ io' = [io EXCEPT !.span = {}, !.marked = remaining, !.reads = <<0, 0>>]
          /\ At(IF remaining # {} THEN "clear" ELSE IF SkipVerification THEN "first" ELSE "verify")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, readFault, clearFault>>

FailClear ==
    /\ ReopenRun
    /\ p.pc = "clear" /\ io.span # {} /\ clearFault
    /\ clearFault' = FALSE
    /\ io' = [io EXCEPT !.span = {}]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, readFault>>

LoseClear ==
    /\ ReopenRun
    /\ p.pc = "clear" /\ io.span # {} /\ clearFault
    /\ clearFault' = FALSE
    /\ \E landed \in SUBSET io.span : journal' = journal \ landed
    /\ At("down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, io, readFault>>

EndClear ==
    /\ ReopenRun
    /\ p.pc \in {"clear-held", "clear-refused"}
    /\ At("down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

RootSlot == IF p.pc = "first" THEN p.first ELSE Other(p.first)
AfterFirst == "second"
RootWritten ==
    /\ ReopenRun
    /\ p.pc \in {"first", "second"}
    /\ roots' = [roots EXCEPT ![RootSlot] = p.id]
    /\ newest' = IF p.pc = "first" THEN RootSlot ELSE 0
    /\ io' = [io EXCEPT !.order = Append(@, RootSlot)]
    /\ At(IF p.pc = "first" THEN AfterFirst ELSE "opened")
    /\ UNCHANGED <<r, hold, owed, cuts, lossy, journal, readFault, clearFault>>

OpenCold ==
    /\ ReopenRun
    /\ p.pc = "opened"
    /\ At(IF r.label = "pending" /\ ~SkipCommit THEN "commit" ELSE "cold-live")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>
Stop ==
    /\ ReopenRun
    /\ p.pc # "down" /\ cuts > 0
    /\ cuts' = cuts - 1 /\ At("down")
    /\ \E landed \in SUBSET io.span : journal' = journal \ landed
    /\ UNCHANGED <<r, hold, roots, newest, owed, lossy, io, readFault, clearFault>>

CutWrite ==
    /\ ReopenRun
    /\ p.pc \in Writes /\ p.current /\ cuts > 0
    /\ cuts' = cuts - 1 /\ At("down")
    /\ \/ /\ r' = Write(p.pc, p.id)
          /\ owed' = [owed EXCEPT !.valid = FALSE]
       \/ CanOwe /\ Owe /\ UNCHANGED r
    /\ UNCHANGED <<hold, roots, newest, lossy, journal, io, readFault, clearFault>>

CutRoot ==
    /\ ReopenRun
    /\ p.pc \in {"first", "second"} /\ cuts > 0
    /\ cuts' = cuts - 1 /\ At("down")
    /\ \E landed \in {"torn", p.id} :
        /\ roots' = [roots EXCEPT ![RootSlot] = landed]
        /\ newest' = IF landed = p.id THEN (IF p.pc = "first" THEN RootSlot ELSE 0)
                     ELSE IF roots[Other(RootSlot)] \in Ids THEN Other(RootSlot) ELSE 0
    /\ UNCHANGED <<r, hold, owed, lossy, journal, io, readFault, clearFault>>

PollPark ==
    /\ ReopenRun
    /\ p.pc \in {"park-shard", "park-volume"}
    /\ At(IF p.pc = "park-shard" THEN "park-volume" ELSE "park-shard")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Rest == Live /\ UNCHANGED vars

ReopenRests ==
    /\ r = [e |-> 0, enrolled |-> FALSE, label |-> "none", id |-> "a", named |-> NoName]
    /\ hold = FALSE /\ roots = Blank /\ newest = 0 /\ p = Idle /\ owed = NoLate
    /\ cuts = 0 /\ lossy = FALSE /\ journal = {} /\ io = EmptyIO
    /\ readFault = FALSE /\ clearFault = FALSE

-----------------------------------------------------------------------------
Init == RecoveryInit /\ (IF ReopenMode THEN ReopenInit ELSE ReopenRests)
TypeOK == IF ReopenMode THEN ReopenTypeOK ELSE RecoveryTypeOK

Next ==
    \/ \E l \in Labels, u \in Units : Fill(l, u)
    \/ Exhaust
    \/ \E w \in QueuedWrite : Land(w) \/ OldLand(w) \/ OldDrop(w)
    \/ PersistFence
    \/ \E rec \in Rec : Publish(rec) \/ RequestExclude(rec) \/ Exclude(rec) \/ Ack(rec)
                      \/ Observe(rec) \/ Lose(rec)
    \/ \E u \in Units : Unprotect(u) \/ Reuse(u)
    \/ \E l \in Labels : LiveInvalidate(l)
    \/ \E c \in Cursors : FreshAck(c)
    \/ Crash \/ Replay \/ Recover \/ Finished
    \/ Start \/ PollPark \/ Rest \/ OfferName
    \/ Hold \/ AckWrite \/ StaleWrite \/ ReadConfirm \/ Release \/ Inspect
    \/ Warm \/ Fallback \/ OpenCold \/ FinishSurvey \/ EndClear
    \/ Stop \/ CutWrite \/ CutRoot \/ LoseReply \/ HealStore \/ LandLate
    \/ ThrottleWrite \/ SilentWrite
    \/ ReadUnknown \/ RereadRefused
    \/ IssueClear \/ CompleteClear \/ RootWritten \/ FailClear \/ LoseClear
    \/ \E i \in Cells : IssueRead(i) \/ CompleteRead(i) \/ FailRead(i)

Spec == Init /\ [][Next]_vars

Advance ==
    /\ ~lossy /\ ~Live /\ p.pc \notin {"down", "park-shard", "park-volume"}
    /\ Next
    /\ UNCHANGED <<cuts, lossy, clearFault>>
    /\ owed'.op = owed.op
    /\ readFault' = readFault \/ ReadFaultAt = "verify"

NamedBehindRelease == hold => r.named = NoName
ClearWithinJournal == io.span \subseteq Journal
ResetAfterSurvey == p.pc \in {"first", "second", "opened", "commit"} => io.clean
OrderedReset ==
    /\ (p.pc = "second" => io.order = <<p.first>>)
    /\ (p.pc \in {"opened", "commit"} => io.order = <<p.first, Other(p.first)>>)

\* Every ask of one basis carries the first ask's bytes.
AsksHoldOneWrite == p.sent \subseteq {p.id}
\* One ask at most follows a silent one.
OneAskBehindSilence == p.ask # "third"
\* A caller told that the record moved has no commit of its own on that basis.
MovedByAnother == [][(p.pc \in Writes /\ p'.moved) => ~p.own]_vars
\* An attempt goes past a write by the step that commits it on its basis. A
\* commit moves the record's version, which voids each late copy, so a read of
\* an unchanged record is none. The reread behind an unanswered confirm stands
\* at that confirm.
StandsAt == IF p.pc = "recheck" THEN "confirm" ELSE p.pc
GoesOnByOwnWrite == [][(StandsAt \in Writes \ {"drop"} /\ p'.pc = After(StandsAt)) =>
    p.pc \in Writes /\ p.current /\ r' = Write(p.pc, p.id) /\ ~owed'.valid]_vars

AdmissionPath == [][(~Live /\ Live') =>
    (p'.pc = "warm-live" /\ r.named = "verifies") \/
    (p'.pc = "cold-live" /\ r.named = NoName)]_vars
NameKept == [][r.named \in {"verifies", "held"} => r'.named = r.named]_vars

Reopens == ~Live ~> Live
FairSpec ==
    /\ Spec
    /\ WF_vars(HealStore)
    /\ WF_vars(Start)
    /\ WF_vars(Advance)
    /\ WF_vars(PollPark)

Safety ==
    /\ XBeforeV /\ AckAfterX /\ AdmissionNeedsEvidence /\ RecoveredNeedsReplay
    /\ AdmitAuthorized /\ ServeFresh /\ ReuseTwoProofs /\ GenerationNeverReissued
    /\ LateWorkKeepsIdentity /\ UnknownIneligible /\ ExcludedStayOut
    /\ LiveAckIsNotExclusion /\ LiveBindingFresh /\ ExhaustionIsTyped /\ ProtectedUntilObserved
    /\ ReplayHonored
    /\ NamedBehindRelease /\ ClearWithinJournal /\ ResetAfterSurvey /\ OrderedReset
    /\ AsksHoldOneWrite /\ OneAskBehindSilence
=============================================================================
