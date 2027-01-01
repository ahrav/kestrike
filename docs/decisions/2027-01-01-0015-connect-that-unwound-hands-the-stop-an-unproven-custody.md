# 2027-01-01. An incarnation whose connect closure was called and unwound hands its caller's stop the custody that says the controller is unproven, and the fencer's state takes what a connect returned ahead of its reading of the step clock

A connect closure (`Connect` of `crates/kestrike/src/host/fencer.rs`) may
unwind behind an attach. What it built then drops in the frame that
unwound, and a driver's drop is no stop and proves no disable, so the
controller may still be attached and enabled. The shipped connectors of
`crates/kestrike/src/storage/device/spdk/connect.rs` hold their attach
inside `attach_or_hold` and run their ready step, `readied`, behind it
with the driver in hand, so an unwind of that step is such an end.

What a caller sees, each a change of behavior:

- `incarnate` (`crates/kestrike/src/host/incarnation.rs`) hands the
  caller's stop `Held::Unwound(Some(transport))`, once, behind the report
  of the refused open, where the sequence's connect closure was called and
  unwound: for a restart role, for a fresh role and for a standby's
  takeover. Where that stop returns, the result reads `Stopped::Custody`
  with the stop's answer. Before, no stop ran and the result read
  `Stopped::Nothing` with the transport. The incarnation ends
  `Rerun::Unwound` as before, and it adds no park of its role. What the
  process does behind the stop is the stop's own, and the two shipped
  stops differ, as the fourth item states.
- Where a connect returned its driver and the reading of the step clock
  that `Fencer::connect` takes behind it unwound, the stop is handed that
  driver (`Held::Driver`). Before, the driver dropped in the frame of the
  reading, no stop ran and the result read `Stopped::Nothing`.
- `Ended` of `crates/kestrike/src/host/recover.rs` and `Unbegun` of
  `incarnation.rs` each hold one more public field, `unreturned`, and
  `Fencer` holds one more public method of that name. A caller that builds
  either struct, or matches it with no rest pattern, names the field.
- The two shipped stops that take `Held::Unwound` now take it behind a
  connect that unwound as well. What reaches a stop there is the
  obligation to prove the stop, which need not be a controller's handle:
  the frame that unwound dropped what it held. A connect of either stop's
  program reads ahead of its take of the handle, so it can unwind with the
  handle untaken, and each stop first asks for that handle. Both name the
  connect beside the release in their cause,
  `the release of its volume or its owner, or its connect, unwound` and
  `a release or a connect that unwound left no proven stop`, and each
  says it only where the handle is gone.

  The stop of several owners
  (`crates/kestrike/src/host/range_tenure.rs`) asks its lender for the
  leased driver and returns on every road, with the port stopped and
  handed back; the range's tenure ends, the process goes on and its
  other owners serve:
  - Ahead of the take the lender still holds the driver. The stop stops
    it ahead of the port and credits its proof, and reports no unwind.
  - Ahead of the take, where that driver's stop fails, the stop reports
    the driver's place with the failure's own cause and credits no proof.
  - Behind the take, and behind a release that unwound, the lender holds
    none. The stop reports the unwind with no proof of the driver, and
    the range's body waits, up to its patience, for the proof that its
    drive's holder gives of the dropped driver, ahead of the undo of its
    registration.

  The owner program's stop
  (`crates/kestrike-aws/src/bin/kestrike-owner/run/tenure.rs`, which the
  program's lab build compiles) asks its stage for the handle of the
  withheld attach:
  - Ahead of the take, where the halt of the handle and the port's stop
    are proven, the stop returns, as behind a connect that never ran. The
    run ends behind its release with the controller and the port stopped.
    Its incarnation ended `Rerun::Unwound`, so its cycle's end is not
    proven: the run ends with status 9, as each run whose incarnation
    ended unwound does, and its line says that
    `the next start follows a reset`, for which
    `docs/runbooks/failover/RB-activation.md` holds the guidance.
  - Ahead of the take, where the halt stays unproven, the stop does not
    return, and its line names the halt's own cause.
  - Ahead of the take, where the halt is proven and the port's stop stays
    unproven, the stop does not return, and its line reads
    `the port's stop stayed unproven`.
  - Behind the take, and behind a release that unwound, the stage holds
    no handle. The stop does not return, and its line reads the cause
    above.

  A stop of the owner program that does not return follows the host's
  policy for a stop that is not proven, and neither the incarnation's
  result nor its store client returns to the run. On a host whose IOMMU
  contains the devices the process prints its line, which ends
  `the process keeps its custody: the host's IOMMU contains its devices, so end the process`,
  and parks for good. On a host that the configuration lists
  (`no_iommu=1`) and whose start read no such IOMMU, the process prints
  its line, which ends
  `this process ends and removes nothing more: this owner's next start proves the devices quiet or asks for a reboot of the host where it finds the mark of this boot, and goes on where it finds none`,
  and ends with status 13 with no ordinary release: the start's files
  and the mark of the boot stay.
  `docs/runbooks/failover/RB-hold-device.md` routes an operator by those
  two line ends as it stands. No alarm row and no runbook line changes.

What stays: an end whose connect never ran hands no custody of a disk and,
where it does not park, runs no stop; an end whose connect returned an
attach error hands `Held::Refused`; `Fencer::release` answers
`Release::Unconnected` behind a connect that unwound, since the fencer
holds no driver; and no refused-start verdict says that a connect did not
return.

Reason: a controller that an incarnation may have attached is handed to
the caller's stop on every exit. On these two roads a caller that settles
or proves a kept controller in its stop was not asked, and the result said
that nothing was to stop.

The form. The fencer marks the call in its state: the private
`State::Connecting` stands from directly ahead of the closure's call until
the arm that stores what the call returned, and the arm of a returned
driver stores it ahead of the clock's reading. `Fencer::unreturned`
answers for the mark, `finish` of `recover.rs` reads it ahead of the
release, and the field carries it to the end's match. The custody is the
variant that stood, `Held::Unwound`, with its transport present as behind
a volume's release that unwound.

A variant of `Release` would say the same with no field, as
`Release::Refused` does for a connect that returned an attach error, and
every match of a release would then name it. Two files under
`frozen_paths` of `verification/invariants/project.yaml` match `Release`
with no rest arm, `crates/kestrike/src/host/recover_reach_tests.rs` and
`crates/kestrike/src/storage/device/spdk/reach_tests.rs`, and a new
variant does not compile without a change to both. So the fact travels in
a field of the two public structs that already carry the release to the
end. The price: a caller of `recover`, of `stand_by` or of
`Fencer::release` that reads the release alone reads a connect that
unwound as it did before, as a connect that never ran. The docs of
`Release::Unconnected`, of `Ended::unreturned` and of
`Fencer::unreturned` name the field and the method.

The record `a-incarnation-ends-through-one-exit` of
`verification/obligations.json` states the new reading in two changed
clauses and one new clause of its invariant.
