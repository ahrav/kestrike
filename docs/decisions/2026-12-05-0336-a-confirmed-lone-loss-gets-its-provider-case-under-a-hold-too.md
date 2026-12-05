Step A1 of `docs/runbooks/failover/RB-correlated-hold.md` escalates a
`Replacing` row at `Open` or `Issued` whose loss is confirmed to
`{escalation_provider}` with the zone's volumes under a hold as under
none. Under a hold `{escalation_owner}` also gets the hold, and the
record holds both readings: the stall as hold-driven, and the confirmed
loss whose replacement has not completed. The step's hold check sends a
row under a hold to that one case and keeps the other `Replacing` cases
for three holds that read false, and the `LossUnconfirmed` case
escalates its own reading alone. Reason: `assess` in
`crates/kestrike/src/failover/zone_loop/plan.rs` gives a confirmed
lone loss the row `Replacing` at `Open` with no read of a hold, and
under each of the three holds the plan gives that row no create, so an
operator meets the row under a hold. Step 5's hold check escalates a
stall to the owner alone, which fits there because step 3 opened the
provider case ahead of the release; a volume lost alone passes no step
3, so under a hold the procedure opened no provider case for it, and
the hold stops the create and not the loss. On this tree the service runs the survey
alone, so the end of a hold issues no create, and the warm-up hold
stays on for a run whose every admitted directory listed a host in the
zone: a rule that waited for the hold's end would leave a lost volume
with no provider case for the whole run. The choice left aside is a provider case with
all three holds false alone. It keeps the escalation short under a hold
an operator set for a zone event, and it leaves the lost volume
unreported in the usual run of this tree; the two sentences that open
"With a hold true" are the ones a ruling for it would change. The
runbook's index entry and the readiness record's pin stay as they read:
the new sentences cite `failover/zone_loop/plan.rs`, which the entry
anchors, and a change of a runbook's text moves no pin. The campaign's
lead ruled this choice on 5 December: a confirmed lone loss gets its
provider case under a hold too.
