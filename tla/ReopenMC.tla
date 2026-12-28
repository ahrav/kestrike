------------------------------ MODULE ReopenMC ------------------------------
(* The inverted predicates witness schedules of the healthy model. *)
EXTENDS Reopen

NoThreeStops == ~(p.pc = "cold-live" /\ cuts = 0 /\ r.e = EpochCap /\ r.id = "b")
NoLateCommit == [][~(LandLate /\ owed.valid /\ p.pc = "bump" /\ owed.op = "bump")]_vars
NoLateRefusal == [][~(LandLate /\ ~owed.valid /\ p.pc = "inspect" /\ owed.op = "bump")]_vars
NoFirstReadWins == [][~(CompleteRead(1) /\ io.reads = <<1, 1>>)]_vars
NoSecondReadWins == [][~(CompleteRead(2) /\ io.reads = <<1, 1>>)]_vars
NoFailedVerify == ~(p.pc = "clear-refused" /\ 3 \in {io.reads[i] : i \in Cells})
NoCleanVerify == p.pc # "clear-held"
NoInterruptedClear == [][~(Stop /\ journal' # journal /\ journal' \cap io.span # {})]_vars
NoReopenAfterCut == ~(p.pc = "opened" /\ cuts < Stops)
=============================================================================
