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
  (`crates/kestrike/src/host/range_tenure.rs`) is the stop of a
  composition of the library (`host/several_ranged.rs`); this file
  claims no running deployment of several owners for it. The stop asks
  its lender for the leased driver. Three things are told apart for it:
  - Returned errors go back to the owner's thread, and the range's
    tenure ends behind them: the stop holds the process on no error. A
    wedged operation need not return: ahead of the port's stop the stop
    takes its lender's serial guard, which has no deadline.
  - It hands a port back only where the custody carried the transport
    and the lender's stop of the port returned one; behind an owner's
    shutdown that unwound it has no transport and hands none back.
  - Its stop is proven only where it reports no place. Ahead of the take
    the lender still holds the driver, and the stop stops it ahead of the
    port and credits its proof, with no unwind reported; where that
    driver's stop fails, it reports the driver's place with the failure's
    own cause and credits no proof. Behind the take, and behind a release
    that unwound, the lender holds none, and the stop reports the unwind
    with no proof of the driver. A stop of the port that fails is
    reported at the port's place, also where a port is handed back.

  What a range that ended with a place reported means for its process
  and for the owners beside it depends on the drive's holder and on the
  range's drain:
  `docs/runbooks/failover/RB-hold-device.md`, section "One owner of
  several that share a drive", states those outcomes, and this file
  restates none of them.

  The owner program's stop
  (`crates/kestrike-aws/src/bin/kestrike-owner/run/tenure.rs`, which the
  program's lab build compiles) asks its stage for the handle of the
  withheld attach:
  - Ahead of the take, where the halt of the handle and the port's stop
    are proven, the incarnation's stop returns, as behind a connect that
    never ran, and the run goes on to its release. Where the release
    then lets the process end, the run ends with status 9, since an
    incarnation that ended `Rerun::Unwound` leaves its cycle's end
    unproven, and its line says that `the next start follows a reset`;
    `docs/runbooks/failover/RB-activation.md` holds the guidance for
    that status. Where the release is held with a device still in reach
    of memory, as where the registration's undo is refused, the
    release's containment decides apart from this stop: on a host whose
    IOMMU contains the devices it keeps the process, and no status
    follows. A failure behind the undo is another thing: where the
    undo succeeds and the controller's detach is refused, no device is
    in reach, the release is held with the lock kept, and the process
    ends with status 9.
  - Ahead of the take, where the halt returns its error, the
    incarnation's stop does not return, and its line names the halt's
    own cause.
  - Ahead of the take, where the halt is proven and the port's stop
    stays unproven, the incarnation's stop does not return. A stop of
    the ENA port that fails while the port holds
    its lease is contained inside the port: the port offers the line
    that opens `no stop is shown of the function at`, and its supervisor
    holds the process with the cause
    `a stop of the dataplane stayed unproven or passed its deadline`.
    The string `the port's stop stayed unproven` is the stop's
    fallback for a port call that returns its failure. It is no second
    cause that an operator is promised for the shipped road ahead of the
    take: a first refused clear of the run's leased port selects the
    supervisor's cause.
  - Behind the take, and behind a release that unwound, the stage holds
    no handle. The incarnation's stop does not return, and its line
    reads `a release or a connect that unwound left no proven stop`.

  A stop of the owner program that does not return follows the host's
  policy for a stop that is not proven, and neither the incarnation's
  result nor its store client returns to the run. The custody of an
  unwind stands behind an exit that unwound, which holds no proof that
  the store cycle named no end (CYCLE-ENDS-THE-RUN of `run/tenure.rs`),
  so each such hold is made as behind an end of the cycle: its line
  names its cause and then says
  `cycle: the cycle's end is not proven: the next start follows a reset`.
  On a host whose IOMMU contains the devices the process writes its
  line, which ends
  `the process keeps its custody: the host's IOMMU contains its devices, so end the process`,
  and parks for good. On a host that the configuration lists
  (`no_iommu=1`) and whose start read no such IOMMU, the process writes
  its line, which ends
  `this process ends and removes nothing more: this owner's next start proves the devices quiet or asks for a reboot of the host where it finds the mark of this boot, and goes on where it finds none`,
  and ends with status 9, the status of a cycle's end, with no ordinary
  release: the start's files and the mark of the boot stay, and the
  supervisor starts no child behind that status until an operator has
  made the reset. Two holds keep status 13. One is a hold of the same
  stop behind another custody, a volume or an owner that kept its
  driver. The other is the hold of the port's supervisor, with the cause
  `a stop of the dataplane stayed unproven or passed its deadline`: it
  stands where the ENA port's own stop fails or a stop passes its
  deadline, it reads no custody, and so it ends with status 13 behind
  the custody of an unwind as well, with no word of a reset. Each of
  these lines is written best effort: a stream that takes no line
  changes neither the hold nor the status.
  `docs/runbooks/failover/RB-hold-device.md` routes an operator by those
  two line ends, and its row of the ended process states the status 9
  of this hold beside the status 13. No alarm row changes.

What stays: an end whose connect never ran hands no custody of a disk and,
where it does not park, runs no stop; an end whose connect returned an
attach error hands `Held::Refused`; `Fencer::release` answers
`Release::Unconnected` behind a connect that unwound, since the fencer
holds no driver; and no refused-start verdict says that a connect did not
return.

Reason: the stop of a controller that an incarnation may have attached is
its caller's stop's to prove on every exit. The stop is handed the driver
where the incarnation still holds it, and the obligation alone where a
frame that unwound dropped it: the mark implies no attachment and no
disable. On these two roads a caller that settles or proves a kept
controller in its stop was not asked, and the result said that nothing
was to stop.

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
`verification/obligations.json` keeps its invariant word for word, and
the code does not keep two of its clauses for an end whose connect was
called and unwound: `on no path whose connect never ran, or unwound and
returned nothing` and `the transport returns in the result with no stop`.
The record says so at the end of its field `reference`, under the words
NOT KEPT, with what the code does at that end, the reason and the case
that shows it. The two clauses stay owed to a ruling and are not
withdrawn. The record's fields `transition` and `tests` name what the
cases of this change drive.
