------------------------------- MODULE Reopen --------------------------------
(* One single-reach device, its owner and the exact-version store.         *)
(* The cold branch surveys and clears three journal units with two cells. *)
EXTENDS Naturals, Sequences

CONSTANTS EpochCap, Stops, StoreFault, Late, RereadFault, HeldName, ColdOnly, ReadFaultAt, ClearFault

Slots == 1..2
Cells == 1..2
Journal == 1..3
Medium == 0..4
ReadSpan(i) == IF i = 1 THEN 1..2 ELSE {3}
Ids == {"a", "b"}
NoName == "unnamed"
Names == {NoName, "verifies", "droppable", "held"}
Writes == {"enroll", "bump", "confirm", "pending", "commit", "drop", "name"}
NoLate == [op |-> "none", id |-> "a", valid |-> FALSE]
ColdPCs == {"survey", "clear", "verify", "first", "second", "opened", "commit"}
LivePCs == {"warm-live", "cold-live", "name", "release-after"}
PCs == Writes \cup ColdPCs \cup LivePCs \cup
    {"down", "hold", "recheck", "release", "inspect", "warm", "fallback",
     "park-shard", "park-volume", "clear-held", "clear-refused"}

VARIABLES r, hold, roots, newest, p, owed, cuts, lossy, journal, io, readFault, clearFault
vars == <<r, hold, roots, newest, p, owed, cuts, lossy, journal, io, readFault, clearFault>>

Idle == [pc |-> "down", fresh |-> FALSE, current |-> TRUE, id |-> "a", first |-> 1]
EmptyIO == [reads |-> <<0, 0>>, marked |-> {}, span |-> {}, clean |-> FALSE, order |-> <<>>]
Blank == <<"blank", "blank">>

Init ==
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

TypeOK ==
    /\ r \in [e: 0..EpochCap, enrolled: BOOLEAN, label: {"none", "pending", "committed"}, id: Ids, named: Names]
    /\ hold \in BOOLEAN /\ roots \in [Slots -> Ids \cup {"blank", "torn"}] /\ newest \in 0..2
    /\ p \in [pc: PCs, fresh: BOOLEAN, current: BOOLEAN, id: Ids, first: Slots]
    /\ owed \in [op: Writes \cup {"none", "spent"}, id: Ids, valid: BOOLEAN]
    /\ cuts \in 0..Stops /\ lossy \in BOOLEAN
    /\ journal \subseteq Medium
    /\ io \in [reads: [Cells -> 0..3], marked: SUBSET Journal, span: SUBSET Medium,
               clean: BOOLEAN, order: {<<>>, <<1>>, <<2>>, <<1, 2>>, <<2, 1>>}]
    /\ readFault \in BOOLEAN /\ clearFault \in BOOLEAN

Live == p.pc \in LivePCs
At(pc) == p' = [p EXCEPT !.pc = pc]
DelayRelease == FALSE
TornIsForeign == FALSE
CanDrop == TRUE
ParkUnread == FALSE
SkipCommit == FALSE
FirstSlot == IF newest = 1 THEN 2 ELSE 1
Other(i) == 3 - i
NextId == IF r.id = "a" THEN "b" ELSE "a"
NeedRelease == IF DelayRelease THEN "inspect" ELSE "release"

Start ==
    /\ p.pc = "down"
    /\ LET first == IF r.e = 0 THEN "hold"
                    ELSE IF hold /\ r.named # NoName THEN "park-shard" ELSE "bump"
       IN p' = [Idle EXCEPT !.pc = first, !.fresh = (r.e = 0)]
    /\ io' = EmptyIO
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, readFault, clearFault>>

Hold ==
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
    /\ p.pc \in Writes /\ p.current
    /\ r' = Write(p.pc, p.id)
    /\ owed' = [owed EXCEPT !.valid = FALSE]
    /\ At(After(p.pc))
    /\ UNCHANGED <<hold, roots, newest, cuts, lossy, journal, io, readFault, clearFault>>

Unanswered == IF p.pc = "confirm" THEN "recheck" ELSE "down"

StaleWrite ==
    /\ p.pc \in Writes /\ ~p.current
    /\ At(Unanswered)
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

LoseReply ==
    /\ p.pc \in Writes /\ p.current /\ lossy
    /\ At(Unanswered)
    /\ \/ UNCHANGED <<r, owed>>
       \/ /\ r' = Write(p.pc, p.id)
          /\ owed' = [owed EXCEPT !.valid = FALSE]
       \/ /\ Late /\ owed.op = "none"
          /\ owed' = [op |-> p.pc, id |-> p.id, valid |-> TRUE]
          /\ UNCHANGED r
    /\ UNCHANGED <<hold, roots, newest, cuts, lossy, journal, io, readFault, clearFault>>

HealStore ==
    /\ lossy /\ lossy' = FALSE
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, journal, io, readFault, clearFault>>

LandLate ==
    /\ owed.op \in Writes
    /\ r' = IF owed.valid THEN Write(owed.op, owed.id) ELSE r
    /\ p' = IF owed.valid THEN [p EXCEPT !.current = FALSE] ELSE p
    /\ owed' = [NoLate EXCEPT !.op = "spent"]
    /\ UNCHANGED <<hold, roots, newest, cuts, lossy, journal, io, readFault, clearFault>>

ReadConfirm ==
    /\ p.pc = "recheck"
    /\ At("down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

ReadUnknown ==
    /\ p.pc = "recheck" /\ lossy
    /\ At(IF ParkUnread THEN "park-shard" ELSE "down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

RereadRefused ==
    /\ RereadFault /\ p.pc = "recheck"
    /\ At("park-shard")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Release ==
    /\ p.pc \in {"release", "release-after"}
    /\ hold' = FALSE
    /\ At(IF p.pc = "release" THEN "inspect" ELSE "cold-live")
    /\ UNCHANGED <<r, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Inspect ==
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
    /\ p.pc = "warm"
    /\ At("warm-live")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Fallback ==
    /\ p.pc = "fallback"
    /\ At(IF CanDrop /\ r.named # "held" THEN "drop" ELSE "down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

OfferName ==
    /\ ~ColdOnly /\ p.pc = "cold-live" /\ r.named = NoName
    /\ At("name")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Surveying == p.pc \in {"survey", "verify"}
IssueRead(i) ==
    /\ Surveying /\ io.reads[i] = 0
    /\ i = 1 \/ io.reads[1] # 0
    /\ io' = [io EXCEPT !.reads[i] = 1]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, readFault, clearFault>>

CompleteRead(i) ==
    /\ Surveying /\ io.reads[i] = 1
    /\ ~(ReadFaultAt = "verify" /\ readFault /\ p.pc = "verify")
    /\ io' = [io EXCEPT !.reads[i] = 2, !.marked = @ \cup (ReadSpan(i) \cap journal)]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, readFault, clearFault>>

FailRead(i) ==
    /\ Surveying /\ io.reads[i] = 1 /\ readFault
    /\ ReadFaultAt = "either" \/ p.pc = "verify"
    /\ readFault' = FALSE
    /\ io' = [io EXCEPT !.reads[i] = 3, !.marked = @ \cup ReadSpan(i)]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, clearFault>>

FinishSurvey ==
    /\ Surveying /\ \A i \in Cells : io.reads[i] \in {2, 3}
    /\ IF p.pc = "survey"
       THEN /\ At(IF io.marked = {} THEN "first" ELSE "clear")
            /\ io' = [io EXCEPT !.clean = (io.reads = <<2, 2>> /\ journal \cap Journal = {})]
       ELSE /\ At(IF io.marked = {} THEN "clear-held" ELSE "clear-refused")
            /\ UNCHANGED io
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, readFault, clearFault>>

ClearRun(lo) == IF lo + 1 \in io.marked THEN lo..(lo + 1) ELSE {lo}
IssueClear ==
    /\ p.pc = "clear" /\ io.span = {} /\ io.marked # {}
    /\ LET lo == CHOOSE u \in io.marked : \A v \in io.marked : u <= v
       IN io' = [io EXCEPT !.span = ClearRun(lo)]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, readFault, clearFault>>

SkipVerification == FALSE
CompleteClear ==
    /\ p.pc = "clear" /\ io.span # {}
    /\ journal' = journal \ io.span
    /\ LET remaining == io.marked \ io.span
       IN /\ io' = [io EXCEPT !.span = {}, !.marked = remaining, !.reads = <<0, 0>>]
          /\ At(IF remaining # {} THEN "clear" ELSE IF SkipVerification THEN "first" ELSE "verify")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, readFault, clearFault>>

FailClear ==
    /\ p.pc = "clear" /\ io.span # {} /\ clearFault
    /\ clearFault' = FALSE
    /\ io' = [io EXCEPT !.span = {}]
    /\ UNCHANGED <<r, hold, roots, newest, p, owed, cuts, lossy, journal, readFault>>

LoseClear ==
    /\ p.pc = "clear" /\ io.span # {} /\ clearFault
    /\ clearFault' = FALSE
    /\ \E landed \in SUBSET io.span : journal' = journal \ landed
    /\ At("down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, io, readFault>>

EndClear ==
    /\ p.pc \in {"clear-held", "clear-refused"}
    /\ At("down")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

RootSlot == IF p.pc = "first" THEN p.first ELSE Other(p.first)
AfterFirst == "second"
RootWritten ==
    /\ p.pc \in {"first", "second"}
    /\ roots' = [roots EXCEPT ![RootSlot] = p.id]
    /\ newest' = IF p.pc = "first" THEN RootSlot ELSE 0
    /\ io' = [io EXCEPT !.order = Append(@, RootSlot)]
    /\ At(IF p.pc = "first" THEN AfterFirst ELSE "opened")
    /\ UNCHANGED <<r, hold, owed, cuts, lossy, journal, readFault, clearFault>>

OpenCold ==
    /\ p.pc = "opened"
    /\ At(IF r.label = "pending" /\ ~SkipCommit THEN "commit" ELSE "cold-live")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>
Stop ==
    /\ p.pc # "down" /\ cuts > 0
    /\ cuts' = cuts - 1 /\ At("down")
    /\ \E landed \in SUBSET io.span : journal' = journal \ landed
    /\ UNCHANGED <<r, hold, roots, newest, owed, lossy, io, readFault, clearFault>>

CutWrite ==
    /\ p.pc \in Writes /\ p.current /\ cuts > 0
    /\ cuts' = cuts - 1 /\ At("down")
    /\ \/ /\ r' = Write(p.pc, p.id)
          /\ owed' = [owed EXCEPT !.valid = FALSE]
       \/ /\ Late /\ owed.op = "none"
          /\ owed' = [op |-> p.pc, id |-> p.id, valid |-> TRUE]
          /\ UNCHANGED r
    /\ UNCHANGED <<hold, roots, newest, lossy, journal, io, readFault, clearFault>>

CutRoot ==
    /\ p.pc \in {"first", "second"} /\ cuts > 0
    /\ cuts' = cuts - 1 /\ At("down")
    /\ \E landed \in {"torn", p.id} :
        /\ roots' = [roots EXCEPT ![RootSlot] = landed]
        /\ newest' = IF landed = p.id THEN (IF p.pc = "first" THEN RootSlot ELSE 0)
                     ELSE IF roots[Other(RootSlot)] \in Ids THEN Other(RootSlot) ELSE 0
    /\ UNCHANGED <<r, hold, owed, lossy, journal, io, readFault, clearFault>>

PollPark ==
    /\ p.pc \in {"park-shard", "park-volume"}
    /\ At(IF p.pc = "park-shard" THEN "park-volume" ELSE "park-shard")
    /\ UNCHANGED <<r, hold, roots, newest, owed, cuts, lossy, journal, io, readFault, clearFault>>

Rest == Live /\ UNCHANGED vars

Next ==
    \/ Start \/ PollPark \/ Rest \/ OfferName
    \/ Hold \/ AckWrite \/ StaleWrite \/ ReadConfirm \/ Release \/ Inspect
    \/ Warm \/ Fallback \/ OpenCold \/ FinishSurvey \/ EndClear
    \/ Stop \/ CutWrite \/ CutRoot \/ LoseReply \/ HealStore \/ LandLate
    \/ ReadUnknown \/ RereadRefused
    \/ IssueClear \/ CompleteClear \/ RootWritten \/ FailClear \/ LoseClear
    \/ \E i \in Cells : IssueRead(i) \/ CompleteRead(i) \/ FailRead(i)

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

Safety ==
    /\ NamedBehindRelease
    /\ ClearWithinJournal
    /\ ResetAfterSurvey
    /\ OrderedReset

AdmissionPath == [][(~Live /\ Live') =>
    (p'.pc = "warm-live" /\ r.named = "verifies") \/
    (p'.pc = "cold-live" /\ r.named = NoName)]_vars
NameKept == [][r.named \in {"verifies", "held"} => r'.named = r.named]_vars

Reopens == ~Live ~> Live
Spec == Init /\ [][Next]_vars
FairSpec ==
    /\ Spec
    /\ WF_vars(HealStore)
    /\ WF_vars(Start)
    /\ WF_vars(Advance)
    /\ WF_vars(PollPark)
=============================================================================
