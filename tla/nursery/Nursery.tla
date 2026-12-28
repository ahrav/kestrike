------------------------------- MODULE Nursery -------------------------------
(* The copy of a nursery resident into the rest of the pool, as a fill of   *)
(* the same key and version that replaces it, at small finite bounds.       *)
(*                                                                           *)
(* The model keeps the owner's side of Lifecycle.tla: BEGIN grants the      *)
(* key's one attempt, an INVALIDATE revokes it, a publication stores only   *)
(* under a current attempt, and a read holds its record until it ends. The  *)
(* client's transport and the device's commands are one step each here: a   *)
(* reservation, a write and a publication.                                   *)
(*                                                                           *)
(* One key K has an index entry that names an allocation. An allocation is  *)
(* one slot incarnation with one extent, in the nursery or in the rest. A   *)
(* hit leases the resident; a hit on a nursery resident may stage a copy.   *)
(* The copy takes BEGIN, then looks the resident up a second time by the    *)
(* allocation the hit leased, reserves an extent of the rest, writes it and *)
(* publishes over the incumbent. The publication appends one journal record *)
(* that removes the incumbent's identity and inserts the new one. The old   *)
(* extent returns once no read of it stands.                                 *)
(*                                                                           *)
(* Beside the copy run an INVALIDATE, an INVALIDATE with a version test, a  *)
(* fill of the origin's version, the nursery's eviction, a second hit, a    *)
(* fill of another key that takes a free extent, and a process death whose  *)
(* replay installs what a prefix of the journal holds.                       *)
EXTENDS Naturals, FiniteSets, Sequences

CONSTANTS
    NPlaces,      \* the extents of the part written by place, the nursery
    RPlaces,      \* the extents of the rest
    MaxAlloc,     \* allocations a run issues, one slot incarnation each
    MaxVersion,   \* versions the origin goes through, from 1
    Reads,        \* reads that stand at once
    Copies,       \* copies a tenure stages
    Puts,         \* fills of K a run begins
    Crashes,      \* process deaths, each with its replay
    Neighbor      \* a fill of another key may take a free extent

Places == NPlaces \cup RPlaces
Allocs == 1..MaxAlloc
Versions == 1..MaxVersion
Low(S) == CHOOSE p \in S : \A q \in S : p <= q
PutOwner == Copies + 1

\* origin: the origin's version. dead: the versions an acknowledged
\* INVALIDATE covers, which the coverage pages keep across a process death.
\* idx, nb: the allocation the index names for K and for the other key, or 0.
\* al: each allocation's state, version, extent and key. bytes: the
\* allocation whose record an extent holds. att: the key's one attempt.
\* cp: the copies. put: the fill of the origin's version. rd: the allocation
\* each standing read leased. journal: the membership records. tenure: the
\* session that appends them.
VARIABLES origin, dead, idx, nb, al, next, bytes, att, cp, put, rd, journal, tenure
vars == <<origin, dead, idx, nb, al, next, bytes, att, cp, put, rd, journal, tenure>>

Unused == [st |-> "unused", v |-> 0, p |-> 0, k |-> "K"]
NoAttempt == [o |-> 0, v |-> 0, rev |-> FALSE]
IdleCopy == [st |-> "idle", src |-> 0, v |-> 0, a |-> 0, granted |-> FALSE, seen |-> FALSE]
EndedCopy == [IdleCopy EXCEPT !.st = "done"]
IdlePut(n) == [st |-> "idle", v |-> 0, a |-> 0, n |-> n]

\* An extent is free while no allocation that holds it is reserved, written,
\* visible or retired. A reservation takes the lowest free extent of a part.
Holds(a) == al[a].st \in {"reserved", "written", "visible", "retired"}
Free(p) == \A a \in Allocs : Holds(a) => al[a].p # p
FreeIn(part) == {p \in part : Free(p)}

Init ==
    /\ origin = 1 /\ dead = {} /\ idx = 1 /\ nb = 0
    /\ al = [a \in Allocs |-> IF a = 1 THEN [st |-> "visible", v |-> 1, p |-> Low(NPlaces), k |-> "K"]
                               ELSE Unused]
    /\ next = 2 /\ bytes = [p \in Places |-> IF p = Low(NPlaces) THEN 1 ELSE 0]
    /\ att = NoAttempt /\ cp = [j \in 1..Copies |-> IdleCopy]
    /\ put = IdlePut(0) /\ rd = [i \in 1..Reads |-> 0]
    /\ journal = <<[old |-> 0, new |-> 1, s |-> 1]>> /\ tenure = 1

-----------------------------------------------------------------------------
\* The journal and its replay. A record removes the identity `old`, inserts
\* the entry `new`, or does both as one record; `s` is the writing tenure.
\* Replay over the first n records follows delta_replay: every removal of the
\* prefix excludes its identity (FRONTIER); a later entry of a key supersedes
\* an earlier one, and so does an entry of a later tenure on the same extent;
\* two entries of one tenure on one extent, the earlier not superseded, are
\* both withheld (ONE-OWNER).
Gone(n) == {journal[i].old : i \in 1..n} \ {0}
Cand(n) == {i \in 1..n : journal[i].new # 0 /\ journal[i].new \notin Gone(n)}
Entry(i) == al[journal[i].new]
Superseded(n) ==
    {i \in Cand(n) : \E j \in Cand(n) :
        /\ j > i
        /\ \/ Entry(j).k = Entry(i).k
           \/ Entry(j).p = Entry(i).p /\ journal[j].s > journal[i].s}
Withheld(n) ==
    {i \in Cand(n) \ Superseded(n) : \E j \in Cand(n) :
        /\ j # i /\ Entry(j).p = Entry(i).p /\ journal[j].s = journal[i].s
        /\ (IF i < j THEN i ELSE j) \notin Superseded(n)}
Installed(n) == {journal[i].new : i \in Cand(n) \ (Superseded(n) \cup Withheld(n))}

\* The warm load omits an entry of K whose version the coverage excludes.
Covered(S) == {a \in S : al[a].k # "K" \/ al[a].v \notin dead}
Named(S, k) == IF \E a \in S : al[a].k = k THEN CHOOSE a \in S : al[a].k = k ELSE 0
Record(old, new) == [old |-> old, new |-> new, s |-> tenure]

-----------------------------------------------------------------------------
\* Reads. A hit verifies that the extent holds the record of the allocation
\* the index names, and leases it. A hit on a nursery resident may stage a
\* copy of the bytes it verified; the staging holds no right on the extent.
Hit(i) ==
    /\ rd[i] = 0 /\ (\A h \in 1..Reads : h < i => rd[h] # 0)
    /\ idx # 0 /\ bytes[al[idx].p] = idx
    /\ rd' = [rd EXCEPT ![i] = idx]
    /\ \/ UNCHANGED cp
       \/ \E j \in 1..Copies :
            /\ al[idx].p \in NPlaces /\ cp[j].st = "idle"
            /\ \A h \in 1..Copies : h < j => cp[h].st # "idle"
            /\ cp' = [cp EXCEPT ![j] = [IdleCopy EXCEPT !.st = "staged", !.src = idx, !.v = al[idx].v]]
    /\ UNCHANGED <<origin, dead, idx, nb, al, next, bytes, att, put, journal, tenure>>

ReadEnd(i) ==
    /\ rd[i] # 0 /\ rd' = [rd EXCEPT ![i] = 0]
    /\ UNCHANGED <<origin, dead, idx, nb, al, next, bytes, att, cp, put, journal, tenure>>

-----------------------------------------------------------------------------
\* The copy. Its premises are the definitions below; a mutation case
\* replaces one of them.
\* The second lookup stands behind the grant.
Behind(j) == cp[j].granted
\* The second lookup names the allocation the hit leased.
Names(j) == idx = cp[j].src
\* The reservation follows a second lookup.
Looked(j) == cp[j].seen
\* The reservation and the publication test the copy's attempt.
Granted(j) == att.o = j /\ ~att.rev
Tested(j) == att.o = j /\ ~att.rev
\* The old extent returns once no read of it stands.
Unread(a) == \A i \in 1..Reads : rd[i] # a

CopyStep == UNCHANGED <<origin, dead, idx, nb, al, next, bytes, put, rd, journal, tenure>>

\* BEGIN: the key's one attempt, under the version the hit read. A key with
\* an attempt refuses InProgress, and the copy waits or is dropped.
CBegin(j) ==
    /\ cp[j].st = "staged" /\ ~cp[j].granted /\ att.o = 0
    /\ att' = [o |-> j, v |-> cp[j].v, rev |-> FALSE]
    /\ cp' = [cp EXCEPT ![j].granted = TRUE] /\ CopyStep

CLookup(j) ==
    /\ cp[j].st = "staged" /\ ~cp[j].seen /\ Behind(j) /\ Names(j)
    /\ cp' = [cp EXCEPT ![j].seen = TRUE] /\ UNCHANGED att /\ CopyStep

CReserve(j) ==
    /\ cp[j].st = "staged" /\ Granted(j) /\ Looked(j)
    /\ next <= MaxAlloc /\ FreeIn(RPlaces) # {}
    /\ al' = [al EXCEPT ![next] = [st |-> "reserved", v |-> cp[j].v, p |-> Low(FreeIn(RPlaces)), k |-> "K"]]
    /\ cp' = [cp EXCEPT ![j].st = "reserved", ![j].a = next] /\ next' = next + 1
    /\ UNCHANGED <<origin, dead, idx, nb, bytes, att, put, rd, journal, tenure>>

CWrite(j) ==
    /\ cp[j].st = "reserved"
    /\ bytes' = [bytes EXCEPT ![al[cp[j].a].p] = cp[j].a]
    /\ al' = [al EXCEPT ![cp[j].a].st = "written"] /\ cp' = [cp EXCEPT ![j].st = "written"]
    /\ UNCHANGED <<origin, dead, idx, nb, next, att, put, rd, journal, tenure>>

\* A publication stores over the incumbent, whichever allocation that is,
\* and appends one record with both halves. The incumbent's extent is
\* retired: it returns once no read of it stands.
Publish(a) ==
    /\ al' = [x \in Allocs |-> IF x = a THEN [al[x] EXCEPT !.st = "visible"]
                               ELSE IF x = idx THEN [al[x] EXCEPT !.st = "retired"] ELSE al[x]]
    /\ journal' = Append(journal, Record(idx, a)) /\ idx' = a

CPublish(j) ==
    /\ cp[j].st = "written" /\ Tested(j) /\ Publish(cp[j].a)
    /\ cp' = [cp EXCEPT ![j] = EndedCopy] /\ att' = NoAttempt
    /\ UNCHANGED <<origin, dead, nb, next, bytes, put, rd, tenure>>

\* A copy is dropped at any refusal and for any budget: its attempt departs
\* and its extent returns.
CDrop(j) ==
    /\ cp[j].st \in {"staged", "reserved", "written"}
    /\ cp' = [cp EXCEPT ![j] = EndedCopy]
    /\ att' = IF att.o = j THEN NoAttempt ELSE att
    /\ al' = IF cp[j].a # 0 THEN [al EXCEPT ![cp[j].a].st = "free"] ELSE al
    /\ UNCHANGED <<origin, dead, idx, nb, next, bytes, put, rd, journal, tenure>>

-----------------------------------------------------------------------------
\* A fill of the origin's version: BEGIN, whose source read reflects the
\* origin at the grant, a reservation in either part, a write and a
\* publication under the attempt.
PutStep == UNCHANGED <<origin, dead, idx, nb, cp, rd, journal, tenure>>

PBegin ==
    /\ put.st = "idle" /\ att.o = 0 /\ put.n < Puts
    /\ put' = [put EXCEPT !.st = "begun", !.v = origin, !.n = @ + 1]
    /\ att' = [o |-> PutOwner, v |-> origin, rev |-> FALSE]
    /\ UNCHANGED <<al, next, bytes>> /\ PutStep

PReserve ==
    /\ put.st = "begun" /\ att.o = PutOwner /\ ~att.rev /\ next <= MaxAlloc
    /\ \E part \in {NPlaces, RPlaces} :
        /\ FreeIn(part) # {}
        /\ al' = [al EXCEPT ![next] = [st |-> "reserved", v |-> put.v, p |-> Low(FreeIn(part)), k |-> "K"]]
    /\ put' = [put EXCEPT !.st = "reserved", !.a = next] /\ next' = next + 1
    /\ UNCHANGED <<bytes, att>> /\ PutStep

PWrite ==
    /\ put.st = "reserved"
    /\ bytes' = [bytes EXCEPT ![al[put.a].p] = put.a]
    /\ al' = [al EXCEPT ![put.a].st = "written"] /\ put' = [put EXCEPT !.st = "written"]
    /\ UNCHANGED <<next, att>> /\ PutStep

PPublish ==
    /\ put.st = "written" /\ att.o = PutOwner /\ ~att.rev /\ Publish(put.a)
    /\ put' = IdlePut(put.n) /\ att' = NoAttempt
    /\ UNCHANGED <<origin, dead, nb, next, bytes, cp, rd, tenure>>

PDrop ==
    /\ put.st \in {"begun", "reserved", "written"}
    /\ put' = IdlePut(put.n) /\ att' = IF att.o = PutOwner THEN NoAttempt ELSE att
    /\ al' = IF put.a # 0 THEN [al EXCEPT ![put.a].st = "free"] ELSE al
    /\ UNCHANGED <<next, bytes>> /\ PutStep

-----------------------------------------------------------------------------
\* INVALIDATE. It reports an origin change, so its acknowledgment covers the
\* versions below the origin's. Under the shard gate it removes the resident
\* and revokes the attempt, each unless the version test spares it, and then
\* acknowledges. The plain INVALIDATE spares nothing.
Kill(w, all) ==
    /\ dead' = dead \cup 1..w
    /\ LET gone == idx # 0 /\ (all \/ al[idx].v <= w) IN
        /\ idx' = IF gone THEN 0 ELSE idx
        /\ al' = IF gone THEN [al EXCEPT ![idx].st = "retired"] ELSE al
        /\ journal' = IF gone THEN Append(journal, Record(idx, 0)) ELSE journal
    /\ att' = IF att.o # 0 /\ (all \/ att.v <= w) THEN [att EXCEPT !.rev = TRUE] ELSE att
    /\ UNCHANGED <<origin, nb, next, bytes, cp, put, rd, tenure>>

Invalidate == Kill(origin - 1, TRUE)
InvalidateTested == \E w \in 1..(origin - 1) : Kill(w, FALSE)

OriginChange ==
    /\ origin < MaxVersion /\ origin' = origin + 1
    /\ UNCHANGED <<dead, idx, nb, al, next, bytes, att, cp, put, rd, journal, tenure>>

\* The nursery's hand evicts the resident. It reads no state of a copy.
Evict ==
    /\ idx # 0 /\ al[idx].p \in NPlaces
    /\ idx' = 0 /\ al' = [al EXCEPT ![idx].st = "retired"]
    /\ journal' = Append(journal, Record(idx, 0))
    /\ UNCHANGED <<origin, dead, nb, next, bytes, att, cp, put, rd, tenure>>

\* The return of a retired extent to the free units.
Return(a) ==
    /\ al[a].st = "retired" /\ Unread(a)
    /\ al' = [al EXCEPT ![a].st = "free"]
    /\ UNCHANGED <<origin, dead, idx, nb, next, bytes, att, cp, put, rd, journal, tenure>>

\* A fill of another key takes the lowest free extent of a part, and its
\* eviction returns it: the units a copy or an eviction freed are given out
\* again.
NFill ==
    /\ Neighbor /\ nb = 0 /\ next <= MaxAlloc
    /\ \E part \in {NPlaces, RPlaces} :
        /\ FreeIn(part) # {}
        /\ al' = [al EXCEPT ![next] = [st |-> "visible", v |-> 1, p |-> Low(FreeIn(part)), k |-> "N"]]
        /\ bytes' = [bytes EXCEPT ![Low(FreeIn(part))] = next]
    /\ nb' = next /\ next' = next + 1 /\ journal' = Append(journal, Record(0, next))
    /\ UNCHANGED <<origin, dead, idx, att, cp, put, rd, tenure>>

NEvict ==
    /\ nb # 0 /\ nb' = 0 /\ al' = [al EXCEPT ![nb].st = "free"]
    /\ journal' = Append(journal, Record(nb, 0))
    /\ UNCHANGED <<origin, dead, idx, next, bytes, att, cp, put, rd, tenure>>

\* A process death. The device holds a prefix of the journal, whatever its
\* length; the next tenure installs what the replay of that prefix holds,
\* less the entries the coverage excludes. Attempts, copies, reads and
\* reservations end with the process. Extents keep their bytes.
Crash ==
    /\ tenure <= Crashes
    /\ \E n \in 0..Len(journal) :
        LET kept == Covered(Installed(n)) IN
        /\ journal' = SubSeq(journal, 1, n)
        /\ idx' = Named(kept, "K") /\ nb' = Named(kept, "N")
        /\ al' = [a \in Allocs |-> IF a \in kept THEN [al[a] EXCEPT !.st = "visible"]
                                   ELSE IF al[a].st = "unused" THEN al[a]
                                   ELSE [al[a] EXCEPT !.st = "free"]]
    /\ tenure' = tenure + 1 /\ att' = NoAttempt /\ cp' = [j \in 1..Copies |-> IdleCopy]
    /\ put' = IdlePut(put.n) /\ rd' = [i \in 1..Reads |-> 0]
    /\ UNCHANGED <<origin, dead, next, bytes>>

Next ==
    \/ \E i \in 1..Reads : Hit(i) \/ ReadEnd(i)
    \/ \E j \in 1..Copies : CBegin(j) \/ CLookup(j) \/ CReserve(j) \/ CWrite(j) \/ CPublish(j) \/ CDrop(j)
    \/ PBegin \/ PReserve \/ PWrite \/ PPublish \/ PDrop
    \/ Invalidate \/ InvalidateTested \/ OriginChange \/ Evict
    \/ (\E a \in Allocs : Return(a))
    \/ NFill \/ NEvict \/ Crash

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* Safety.
TypeOK ==
    /\ origin \in Versions /\ dead \subseteq Versions
    /\ idx \in 0..MaxAlloc /\ nb \in 0..MaxAlloc /\ next \in 1..(MaxAlloc + 1)
    /\ al \in [Allocs -> [st : {"unused", "reserved", "written", "visible", "retired", "free"},
                          v : 0..MaxVersion, p : Places \cup {0}, k : {"K", "N"}]]
    /\ bytes \in [Places -> 0..MaxAlloc]
    /\ att \in [o : 0..PutOwner, v : 0..MaxVersion, rev : BOOLEAN]
    /\ cp \in [1..Copies -> [st : {"idle", "staged", "reserved", "written", "done"}, src : 0..MaxAlloc,
                             v : 0..MaxVersion, a : 0..MaxAlloc, granted : BOOLEAN, seen : BOOLEAN]]
    /\ put \in [st : {"idle", "begun", "reserved", "written"}, v : 0..MaxVersion, a : 0..MaxAlloc, n : 0..Puts]
    /\ rd \in [1..Reads -> 0..MaxAlloc] /\ tenure \in 1..(Crashes + 1)
    /\ journal \in Seq([old : 0..MaxAlloc, new : 0..MaxAlloc, s : 1..(Crashes + 1)])

\* I2: once an INVALIDATE is acknowledged, no read admitted behind it serves
\* a version it covers. A hit serves the version the index names, so the
\* index names no covered version, whichever publication stored it.
I2 == idx # 0 => al[idx].v \notin dead

\* I1: while a read stands, no other allocation holds the extent it leased,
\* and that extent holds the record of the allocation it leased.
I1 == \A i \in 1..Reads : rd[i] # 0 =>
        /\ \A b \in Allocs : b # rd[i] /\ Holds(b) => al[b].p # al[rd[i]].p
        /\ bytes[al[rd[i]].p] = rd[i]

\* I5's part: the nursery's eviction is enabled at every nursery resident,
\* and a retired extent returns whenever no read of it stands, whatever the
\* copies hold.
I5 == /\ (idx # 0 /\ al[idx].p \in NPlaces) => ENABLED Evict
      /\ \A a \in Allocs : (al[a].st = "retired" /\ \A i \in 1..Reads : rd[i] # a) => ENABLED Return(a)

\* Replay: at each cut of the journal at most one identity of a key is
\* installed and none is withheld, so a resident and its copy never stand
\* together; and the whole journal installs what the index names, less what
\* the coverage excludes. Every prefix of a journal was the whole journal of
\* an earlier state, so the second statement holds at each cut as well.
ReplayOne ==
    \A n \in 0..Len(journal) :
        /\ Withheld(n) = {}
        /\ \A k \in {"K", "N"} : Cardinality({a \in Installed(n) : al[a].k = k}) <= 1
ReplayNow == Covered(Installed(Len(journal))) = {idx, nb} \ {0}
=============================================================================
