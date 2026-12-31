------------------------------ MODULE LossFenceMC ------------------------------
(* The inverted properties whose violations witness the loss fence model's *)
(* named states and steps: a flip that commits, a commit that lands while  *)
(* the relisted owner's instance is attached, a binder and a flip that     *)
(* both commit at two shard versions, a parked commit the barrier refuses, *)
(* a barrier whose receipt write-back a hold refuses, a Wait behind a      *)
(* restart that raises Fence, a flip that commits on the attempt after an  *)
(* abandon, and the windows of the split steps: a commit behind a listing  *)
(* or a return whose barrier has yet to run, a commit between a hold's two *)
(* writes, and a detach request behind a receipt written held behind its   *)
(* barrier or its reread.                                                  *)
EXTENDS LossFence, TLC

\* The exchanges of the loops, for the SYMMETRY of LossFence.cfg.
LoopSymmetry == Permutations(Loops)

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
\* A listing of a bound instance behind a receipt written held after the
\* witness: the shard write-back commits, the receipt's refuses, and no
\* detach goes out.
LfNoHeldRefusal == [][\A l \in Loops : ~(Detach(l) /\ rheld /\ seen' # seen)]_vars
\* A Wait behind a loop's restart raises Fence; `wait-without-restage`
\* shows the restage it rests on.
LfNoRestartedAlarm ==
    [][\A l \in Loops : ~(Wait(l) /\ restarts > 0 /\ ~alarmed /\ alarmed')]_vars
\* The listing-to-barrier window: a commit lands while the relisted owner's
\* instance is attached and a loop's listing of it waits for its barrier.
LfNoLandBehindListing ==
    [][\A l, m \in Loops : ~(Land(m) /\ pkCur[m] /\ pc[l] # "post" /\ "o" \in lst[l] \cap att)]_vars
\* The return-to-post-pass window: a commit lands while a loop that listed
\* the relisted owner's instance returned and waits for the post-pass.
LfNoLandBehindReturn ==
    [][\A l, m \in Loops : ~(Land(m) /\ pkCur[m] /\ pc[l] = "post" /\ "o" \in lst[l] \cap att)]_vars
\* The barrier-to-request window: the batch's first detach request goes out
\* over a receipt written held behind the barrier.
LfNoHeldRequest == [][\A l \in Loops : ~(Send(l) /\ rheld /\ ~sent[l])]_vars
\* The reread-to-request window: a later request of the batch goes out over
\* a receipt written held behind its reread.
LfNoHeldLaterRequest == [][\A l \in Loops : ~(Send(l) /\ rheld /\ sent[l])]_vars
\* The hold's window: a commit parked ahead of a hold lands between the
\* hold's receipt write and its shard write-back.
LfNoLandInsideHold == [][\A l \in Loops : ~(Land(l) /\ pkCur[l] /\ rheld)]_vars
\* A flip commits on the attempt after an abandon.
LfNoNextFlip == ~(flipped /\ abandoned > 0)
\* A flip commits whose fence read its witness behind another loop's detach
\* of a later tick than the survey of that read.
LfNoFlipBehindLateWitness ==
    [][\A l \in Loops : ~(Land(l) /\ pkCur[l] /\ held[l] /\ behind[l])]_vars
=============================================================================
