------------------------------ MODULE DeviceMC ------------------------------
(* The inverted properties whose violations witness the device model's     *)
(* named states and steps: an OtherDevice refusal under no label, under a  *)
(* pending and under a committed label, a BlankDevice refusal, a           *)
(* replacement that served, a superseded device refused with its old state *)
(* on it, a redrawn label, the last generation, the loser of two deciders   *)
(* on one read version and an open that takes the label's root beside a    *)
(* root that landed late.                                                  *)
EXTENDS Device

\* A refusal step that starts under no label. A successor write clears the
\* label of an open that is already held, so the step reads the label and a
\* held state does not.
DevNoOtherUnderNoLabel == [][~(RefuseOther /\ rec.label = "none")]_vars
\* A pending or committed label stays while an open is held under it, apart
\* from a successor write, which clears it: a held open under a pending or
\* committed label was refused under that label.
DevNoOtherUnderPending == ~(own.stage = "other" /\ rec.label = "pending")
DevNoOtherUnderCommitted == ~(own.stage = "other" /\ rec.label = "committed")
DevNoBlankDevice == own.stage # "blank"
DevNoReplacementServed == \A s, t \in served : s.dev = t.dev
DevNoSupersededRefusal == ~(own.stage = "other" /\ \E x \in disk[own.dev].saved : x.gen < rec.gen)
DevNoRedrawnLabel == ~(Len(born) > 1 /\ born[1] = born[2])
DevNoLastGeneration == rec.gen # Last
\* A decider loses with the record one generation and one version past its
\* read: the one record write since that read is another decider's
\* successor write at the version both read. A draw and a commit raise the
\* version and keep the generation.
DevNoRaceLoss ==
    [][\A k \in Deciders : ~(Lose(k) /\ dec[k].gen + 1 = rec.gen /\ dec[k].ver + 1 = rec.ver)]_vars
\* An open under a committed label that takes a device with a root of
\* another ID: the root of an ID drawn earlier, which landed late.
DevNoLateRootAdmitted == [][~(Admit /\ Valid(own.dev) # {rec.id})]_vars
=============================================================================
