------------------------------ MODULE NurseryMC ------------------------------
(* The inverted invariants and action properties whose violations witness   *)
(* the scenarios of the nursery model, and its mutation cases.              *)
(*                                                                           *)
(* A mutation case replaces one definition of Nursery.tla in a temporary    *)
(* copy and must violate the invariant named beside it:                     *)
(*   Looked(j) == TRUE                 the second lookup left out        I2 *)
(*   Behind(j) == ~cp[j].granted       the lookup ahead of BEGIN         I2 *)
(*   Names(j) == idx # 0               the lookup by key alone           I2 *)
(*   Tested(j) == TRUE                 the publication tests no attempt  I2 *)
(*   Unread(a) == TRUE                 the extent returns under a read   I1 *)
(*                                     and, of a copied resident,  I1BehindCopy *)
(*   Evict guarded by idle copies      the eviction waits for a copy     I5 *)
(*   Publish appends no record         a publication with no record      ReplayNow *)
EXTENDS Nursery

\* A record whose two identities carry one version, the old one in the
\* nursery and the new one in the rest: a copy's publication.
CopyRecord(i) ==
    /\ journal[i].old # 0 /\ journal[i].new # 0
    /\ al[journal[i].old].v = al[journal[i].new].v
    /\ al[journal[i].old].p \in NPlaces /\ al[journal[i].new].p \in RPlaces
InFlight(j) == cp[j].st \in {"staged", "reserved", "written"}

NoCopyPublished == \A i \in 1..Len(journal) : ~CopyRecord(i)
NoRevokedCopy == ~(\E j \in 1..Copies : att.o = j /\ att.rev)
NoRefusedBegin == ~(\E j \in 1..Copies : cp[j].st = "staged" /\ ~cp[j].granted /\ att.o # 0)
NoTwoCopies == Cardinality({j \in 1..Copies : InFlight(j)}) < 2
NoCopyBesideGoneResident == ~(\E j \in 1..Copies : InFlight(j) /\ cp[j].seen /\ idx = 0)
\* In a run with no fill of K, a record of K behind the first that inserts
\* and removes nothing is a copy's, published with the index entry gone.
NoCopyAsInsert ==
    \A i \in 2..Len(journal) :
        ~(journal[i].old = 0 /\ journal[i].new # 0 /\ al[journal[i].new].k = "K")
NoReadOfRetired == \A i \in 1..Reads : rd[i] = 0 \/ al[rd[i]].st = "visible"
NoOldExtentGivenOut ==
    ~(\E i \in 1..Len(journal) : CopyRecord(i) /\ \E b \in Allocs :
        b # journal[i].old /\ Holds(b) /\ al[b].p = al[journal[i].old].p)
NoCopyAcrossCrash ==
    ~(\E i \in 1..Len(journal) : CopyRecord(i) /\ journal[i].s < tenure /\ idx = journal[i].new)
NoCoverageOmission == ~(tenure > 1 /\ Installed(Len(journal)) # Covered(Installed(Len(journal))))
NoFillOverCopy ==
    ~(\E i \in 1..Len(journal) : CopyRecord(i) /\ \E h \in 1..Len(journal) :
        h > i /\ journal[h].old = journal[i].new /\ journal[h].new # 0)

\* I1 for the reads of an allocation that a copy's publication replaced.
ReadOfCopied(i) == rd[i] # 0 /\ \E h \in 1..Len(journal) : CopyRecord(h) /\ journal[h].old = rd[i]
I1BehindCopy ==
    \A i \in 1..Reads : ReadOfCopied(i) =>
        /\ \A b \in Allocs : b # rd[i] /\ Holds(b) => al[b].p # al[rd[i]].p
        /\ bytes[al[rd[i]].p] = rd[i]

\* An acknowledged INVALIDATE whose version test spares a copy's attempt and
\* the resident it copies.
SparesCopy ==
    /\ \E j \in 1..Copies : att.o = j /\ ~att.rev /\ cp[j].seen
    /\ dead' # dead /\ att' = att /\ idx' = idx /\ idx # 0
NeverSparesCopy == [][~SparesCopy]_vars
\* The nursery's hand evicts the resident while a copy of it holds the
\* attempt: the step that ends the index entry and leaves that attempt
\* current is the eviction's.
EvictsBesideCopy ==
    /\ \E j \in 1..Copies : InFlight(j) /\ cp[j].src = idx /\ att.o = j /\ ~att.rev
    /\ idx # 0 /\ idx' = 0 /\ att' = att /\ tenure' = tenure
NeverEvictsBesideCopy == [][~EvictsBesideCopy]_vars
=============================================================================
