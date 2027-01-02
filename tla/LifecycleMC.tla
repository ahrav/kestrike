----------------------------- MODULE LifecycleMC -----------------------------
(* Configurations of the lifecycle model and the inverted invariants whose  *)
(* violations witness its named scenarios.                                   *)
EXTENDS Lifecycle

\* Both fragments land in one payload range, or each in its own.
OneRange == [i \in Frags |-> 1]
EachRange == [i \in Frags |-> i]

NoPublication == store.s # 1
NoUnknownPublication == ~(c.outcome = "Unknown" /\ store.s = 1)
NoPublishedAfterCancel == ~(c.outcome = "Published" /\ c.cancelled)
NoFailure == c.outcome # "Failed"
NoFullReceiptWithHeldWrite == ~(N > 0 /\ c.base = N /\ Writing(1) # {} /\ ~Decided)
NoConflict == ~o.conflict
NoLateOldWrite == ~(o.succ # "none" /\ Writing(1) # {})
NoSuccessorPublication == o.succ # "published"
NoCancelWithTwoReads == ~(r.phase = "done" /\ Cardinality(r.cmds) = 2)
NoCompleteRead == ~(r.phase = "done" /\ r.chunks = Chunks)
NoFullRead == Cardinality(r.cmds) # 1 + Ahead
NoLossAfterSubmit == ~(o.lost /\ Writing(1) # {})
NoReadBesideUpload == ~(r.phase = "reading" /\ o.stage = "ready" /\ o.succ # "none")
NoHeldUnknown == ~(c.outcome = "Unknown" /\ ~c.abandoned /\ ~c.closed /\ o.stage = "ended")
NoHeldStop == ~Held
NoResultWithNoReady == ~(c.outcome = "Published" /\ c.phase = "prepared" /\ N > 0)
NoLateResultWithNoReady == ~(c.outcome = "Unknown" /\ c.phase = "prepared" /\ N > 0 /\ [t |-> "RESULT"] \in net)
NoCancelledResultWithNoReady == ~(c.outcome = "Published" /\ c.cancelled /\ c.phase = "prepared" /\ N > 0)
NoHeldAdmitted == ~(o.stage = "ready" /\ o.kept # {})
NoHeldRevoked == ~(o.stage = "claiming" /\ o.revoked /\ o.kept # {})
NoHeldTimeout == ~(o.stage = "ended" /\ c.supplied = Frags /\ c.phase = "prepared" /\ [t |-> "ERROR", st |-> "TimedOut"] \in net)
NoLateCancel == ~(c.outcome = "Published" /\ ~c.cancelled /\ [t |-> "CANCEL"] \in net)
=============================================================================
