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
  takeover. The result reads `Stopped::Custody` with the stop's answer.
  Before, no stop ran and the result read `Stopped::Nothing` with the
  transport. The incarnation ends `Rerun::Unwound` as before, and no park
  is added.
- Where a connect returned its driver and the fencer's reading of the step
  clock behind it unwound (`Fencer::dated`), the stop is handed that driver
  (`Held::Driver`). Before, the driver dropped in the frame of the
  reading, no stop ran and the result read `Stopped::Nothing`.
- `Ended` of `crates/kestrike/src/host/recover.rs` and `Unbegun` of
  `incarnation.rs` each hold one more public field, `unreturned`, and
  `Fencer` holds one more public method of that name. A caller that builds
  either struct, or matches it with no rest pattern, names the field.
- The two shipped stops that take `Held::Unwound` name the connect beside
  the release in their cause. The line of the owner program's run
  (`crates/kestrike-aws/src/bin/kestrike-owner/run/tenure.rs`, which the
  program's lab build compiles) reads
  `a release or a connect that unwound left no proven stop`, and the stop
  of several owners (`crates/kestrike/src/host/range_tenure.rs`) reads
  `the release of its volume or its owner, or its connect, unwound`. Each
  of the two first asks for the handle that no connect took: the stop of
  several owners asks its lender for the leased driver, stops it ahead of
  the port and credits its proof, and the owner program's stop halts the
  handle that its stage still holds. Where the handle is there, the connect
  unwound ahead of its take and attached no other controller, so the stop
  goes on as behind a connect that never ran. Where it is gone, a release
  or a connect took it and dropped its driver: the stop of several owners
  reports the unwind, and the owner program keeps its custody, where it
  returned its transport to its release before.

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
