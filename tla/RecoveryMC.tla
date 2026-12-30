----------------------------- MODULE RecoveryMC -----------------------------
(* The inverted invariants whose violations witness the recovery model's   *)
(* named states: each terminal, and the state each invariant constrains.   *)
EXTENDS Recovery

NoRecovered == done # "Recovered"
NoWithheld == done # "Withheld"
NoExhausted == done # "Exhausted"
NoVisibleSuccessor == ~\E l \in Labels : vol.index[l] # 0 /\
                        \E q \in excl : q.l = l /\ q.g # vol.index[l]
NoObservedExclusion == \A rec \in Rec : obs[rec] # "observed"
NoLostAcknowledgment == \A rec \in Rec : obs[rec] # "unobserved"
NoLiveBinding == \A l \in Labels : vol.index[l] = 0
NoRecoveryPastFloor == ~(done = "Recovered" /\ fresh.floor > 0)
NoWithheldBelowFloor == ~(done = "Withheld" /\ vol.replayed < fresh.floor /\ Admissible # {})
NoReuse == vol.reused = {}
NoFullIssue == \E g \in Gens : issued[g].n = 0
NoRecoveredFill == ~(done \in {"Recovered", "Withheld"} /\ vol.queue # {})
NoInvalidationWithheld == ~(done = "Withheld" /\ \E e \in fresh.feed : e.r \in Admissible /\ e.at <= vol.replayed)
NoLateLanding == ~old.landed
NoReuseBesideOldWork == ~(vol.reused # {} /\ old.q # {})
NoExclusionAcrossCrash == ~(done \in {"crashed", "Recovered", "Withheld"} /\ \E rec \in excl : Durable(rec))
NoLiveInvalidation == ~\E rec \in per.roots : /\ rec \notin excl /\ done = "running"
                                              /\ vol.index[rec.l] = 0
NoReleasedProtection == ~\E u \in Units : u \notin prot /\ \E rec \in excl : Holds(u, rec) /\ obs[rec] = "observed"
NoRecoveredExhaustion == ~(done = "Exhausted" /\ vol.reused # {} /\ vol.queue # {})
NoReplayAboveFloor == ~(done = "Recovered" /\ \E e \in fresh.feed : e.at > fresh.floor /\ e.at <= vol.replayed)

(* The inverted predicates below witness schedules of the healthy reopen   *)
(* model.                                                                  *)
NoThreeStops == ~(p.pc = "cold-live" /\ cuts = 0 /\ r.e = EpochCap /\ r.id = "b")
NoLateCommit == [][~(LandLate /\ owed.valid /\ p.pc = "bump" /\ owed.op = "bump")]_vars
NoLateRefusal == [][~(LandLate /\ ~owed.valid /\ p.pc = "inspect" /\ owed.op = "bump")]_vars
NoAckBehindDoubt == [][~(AckWrite /\ p.sent # {})]_vars
NoSecondCopy == [][~(LandLate /\ owed.valid /\ owed.n = 2)]_vars
NoFirstReadWins == [][~(CompleteRead(1) /\ io.reads = <<1, 1>>)]_vars
NoSecondReadWins == [][~(CompleteRead(2) /\ io.reads = <<1, 1>>)]_vars
NoFailedVerify == ~(p.pc = "clear-refused" /\ 3 \in {io.reads[i] : i \in Cells})
NoCleanVerify == p.pc # "clear-held"
NoInterruptedClear == [][~(Stop /\ journal' # journal /\ journal' \cap io.span # {})]_vars
NoReopenAfterCut == ~(p.pc = "opened" /\ cuts < Stops)
=============================================================================
