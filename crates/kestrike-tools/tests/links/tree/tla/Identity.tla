------------------------------ MODULE Identity ------------------------------
VARIABLES held

Init == held = {}

Admit(k) == held' = held \cup {k}
Tick == held' = {}
Done == UNCHANGED held

Next ==
    \/ \E k \in {"a", "b"} : Admit(k)
    \/ Tick
    \/ Done

Spec == Init /\ [][Next]_held
=============================================================================
