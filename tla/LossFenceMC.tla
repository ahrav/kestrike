------------------------------ MODULE LossFenceMC ------------------------------
(* The inverted properties whose violations witness the loss fence model's *)
(* named states and steps: a flip that commits, a commit that lands while  *)
(* the relisted owner's instance is attached, a binder and a flip that      *)
(* both commit at two shard versions, a parked commit the barrier refuses,  *)
(* a barrier whose receipt write-back a hold refuses, a loop restarted in  *)
(* the unconfirmed wait that raises Fence from its restaged fence, and a   *)
(* flip that commits on the attempt after an abandon.                       *)
EXTENDS LossFence

LfNoFlip == ~flipped
\* The stated limit: a commit applied between the relisting and any loop's
\* next listing commits with the relisted instance attached.
LfNoLandOverRelisting ==
    [][\A l \in Loops : ~(Land(l) /\ pkCur[l] /\ "o" \in att)]_vars
\* A binder that committed ahead of the witness, whose standby the fence
\* detached, and a flip that commits behind it.
LfNoBoundFlip == ~(flipped /\ bph = "landed")
\* A commit in flight whose condition a later shard write made stale.
LfNoStaleLanding == [][\A l \in Loops : ~(Land(l) /\ ~pkCur[l])]_vars
\* A listing of a bound instance behind a hold that latched after the
\* witness: the shard write-back commits, the receipt's refuses, and no
\* detach goes out.
LfNoHeldRefusal == [][\A l \in Loops : ~(Detach(l) /\ rheld /\ cur[l])]_vars
\* A loop restarted in the unconfirmed wait raises Fence from the fence it
\* restaged there.
LfNoRestartedAlarm ==
    [][\A l \in Loops : ~(Wait(l) /\ restarts > 0 /\ ~alarmed /\ alarmed')]_vars
\* A flip commits on the attempt after an abandon.
LfNoNextFlip == ~(flipped /\ abandoned > 0)
=============================================================================
