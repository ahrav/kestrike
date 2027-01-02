------------------------------ MODULE Lifecycle ------------------------------
EXTENDS Naturals

VARIABLES stop, c, o

vars == <<stop, c, o>>

Init == stop = FALSE /\ c = 0 /\ o = 0

Stopped == stop
Finished == Stopped
Held == c > 0
CBegin == c' = 1 /\ UNCHANGED <<stop, o>>
CSend(i) == o' = i /\ UNCHANGED <<stop, c>>
CNicReturn(i) == o' = 0 /\ UNCHANGED <<stop, c>>
CExpire == stop' = TRUE /\ UNCHANGED <<c, o>>
CAbandon == c' = 2 /\ UNCHANGED <<stop, o>>
CClose ==
    \* A client closes behind either count.
    /\ \/ c = 1
       \/ c = 2
    /\ c' = 0
    /\ UNCHANGED <<stop, o>>
DTerminal == o' = 3 /\ UNCHANGED <<stop, c>>
RChunk == o' = 4 /\ UNCHANGED <<stop, c>>
RDone == o' = 5 /\ UNCHANGED <<stop, c>>
Done == (Finished \/ Held) /\ UNCHANGED vars

Next ==
    \/ CBegin
    \/ CExpire \/ CAbandon \/ CClose
    \/ \E i \in {1, 2} : CSend(i) \/ CNicReturn(i)
    \/ DTerminal
    \/ RChunk \/ RDone
    \/ Done

Spec == Init /\ [][Next]_vars
=============================================================================
