# 2027-01-01. `readiness decide` makes the two decision files of a deploy wave from a receipt that it judges again

The deploy gate reads a decision file, and no program wrote one. The word
`decide` of the tool `readiness` writes the start's and the rollback's in one
run, or refuses and writes neither. It admits no wave and writes no digest into
the zone's directory, and the record's gates, roles, budgets and ages stay as
they are. On the committed record it refuses.

- **It judges the inputs again** and compares the given receipt with its own
  byte for byte. Reason: a receipt is a file that anybody can edit, and a check
  of single members would pass an edit of another.
- **It asks `verdict` for the reasons that block,** and reads neither `ready`
  nor `recommended_verdict`. Reason: `ready` is false under an accepted
  exception, which refuses no wave, and empty `gates` and `contradicted` pass an
  item that no gate reads and that is past its age.
- **The build record ties the target to the revision.** Refused: a commit stated
  on the command line, which would repeat the receipt's own.
- **The run reads the wall clock once, behind the judgment,** for the day of the
  inputs, the time of issue and the ends. Reason: a judgment can outlast the day
  or the asked end. No option or variable sets it; the cases hand a clock in.
- **A release's text is taken where it equals the tool's own print of it,** over
  the families that the checkout's source lists. Refused: the cache crate's own
  types, which the tools crate does not link, and a list of families by hand.
- **Both files are made in one run,** each put at its name whole, the rollback's
  first. Reason: an incident ends the evidence of a start, so a rollback decided
  then would be refused when it is needed. A release with no way back says so by
  an option of its own.

The cost: the two example files under
`crates/kestrike/src/failover/wave_decision_examples/` now hold the digest of a
made receipt, so a change of the receipt's form changes them.

Limits: the change author is compared and not proved, and the build record
carries no signature.
