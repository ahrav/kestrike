------------------------------ MODULE DeviceMC ------------------------------
(* The inverted invariants whose violations witness the device model's     *)
(* named states: each refusal, a replacement that served, a superseded     *)
(* device refused with its old state on it, a redrawn label and the last   *)
(* generation.                                                             *)
EXTENDS Device

DevNoOtherDevice == own.stage # "other"
DevNoBlankDevice == own.stage # "blank"
DevNoReplacementServed == \A s, t \in served : s.dev = t.dev
DevNoSupersededRefusal == ~(own.stage = "other" /\ \E x \in disk[own.dev].saved : x.gen < rec.gen)
DevNoRedrawnLabel == ~(Len(born) > 1 /\ born[1] = born[2])
DevNoLastGeneration == rec.gen # Last
=============================================================================
