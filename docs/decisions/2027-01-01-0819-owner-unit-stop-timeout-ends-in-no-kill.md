# 2027-01-01. The unit of the measuring cell's owner ends its stop timeout in no kill

Every unit that a `start` of the measuring cell launches for an owner
carries `SendSIGKILL=no` beside its `TimeoutStopSec` and
`NotifyAccess=main` (`cased_words` in
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/units.rs`).
A stop of the unit, by `stop` or by a failed `start`, has the service
manager send the owner the stop signal. When the unit's stop timeout
runs out the manager sends no kill, and the owner stays. A `stop` whose
limit passes while the owner of a unit it asked still runs exits 1, and
its error names the unit and says that the owner did not end inside the
limit and was sent no kill (`outlasted` and `ended_by` in that file). A
`stop` sends no signal of its own and asks a unit that stays listed
once. The crash exercise's `kill`, which runs the same wait over units
whose request is a kill (`Units::kills`), keeps its own words.

This replaces one sentence of the entry of 2026-12-11 in
[Decisions](../DECISIONS.md) that opens "From an unproven driver stop
until its stop mark stands": "Under the extension an owner that sends
no ask is ended at its stop timeout as before." Such an owner now
stays. The entry's last sentence, on a reload of the service manager
during an extended stop, named the end of the asking process at the
unit's own stop timeout a killed owner; under the setting the manager
sends no kill at that timeout either. The rest of the entry stands: the
owner asks for more time as before, and while the manager takes the
asks the unit's stop timeout does not run out.

Reason: a kill of an owner is an event of its own. On a host with no
IOMMU the controller can still write the memory a killed owner held,
and the next bind waits for the proof of a quiet controller or for the
host's next boot. The unit's default made that kill out of an ordinary
stop of an owner that hung, parked or held, at half the command's
limit. No order chose it, no line of the cell named it, and the cycle
read as stopped.

The launch names no other bound or signal of the manager's, and a case
holds its settings whole. What the end of a stop timeout turns into is
then systemd's default failure mode, `terminate`, which sends the stop
signal and, with `SendSIGKILL=no`, no kill behind it; a run time limit,
a watchdog and a hang-up signal are off where no setting names them,
and systemd has no manager-wide default for any of these. The launch
does not state `TimeoutStopFailureMode=terminate`: systemd's manual
gives a drop-in precedence over a unit's own file, so the word would
hold against no host that sets another mode, and it states the default
on every other.

The cost is the one the entry of 2026-12-11 weighed: under
`SendSIGKILL=no` a stop waited two stop timeouts on systemd 252, the
whole of the command's limit, and the unit then read failed with its
owner running. The owner lock answers it. An owner holds the owner
lock of its state directory for as long as it holds the device. While
its unit is listed, `start` exits 2 at the unit and a further `stop`
exits 1 in the same words. Once the manager has given the unit up,
`start` exits 2 at the owner lock, `stop` finds no unit, is refused
its release at that lock and exits 1, and `fill` and `check` read an
ended owner from an end record alone, which only an owner that ended
writes. The usage text and "The stop at its limit" of
`hardware_tests/gated/guide.md` state this and what the cell then
does: it waits for the owner's end and runs `stop` again, or runs a
kill that its order names.

Every launch takes the rule, the armed ones included. The fixture
owner's hold and the gated owner's holds park their thread until the
process ends, and a connect that kept its controller parks as well;
their texts said that a stop of the unit ends such an owner by the
unit's stop timeout. A stop no longer does. The cycle's interruption,
the crash exercise's `kill`, or an end of the unit by its name
through the service manager ends a parked owner, and
each is a kill that an order names.

Rejected: a stop timeout with no bound, which keeps the unit listed
for as long as its owner runs, since it leaves the owner's asks and
the parting's end, both counted against the stop timeout, with nothing
to count against; and a kill kept for the armed exercises by a word of
the launch, since a kill is then again the launch's and not an
order's.

Limits: no run under a service manager stands behind this change. The
host it was made on gives an unprivileged user no manager to ask; there
`systemd-run` of systemd 252 took the setting's name and refused an
unknown one, and `systemd-analyze verify` read a unit file with the
launch's four settings with no complaint. The case
`the_service_manager_sends_an_owner_that_does_not_answer_the_stop_signal_no_kill_at_its_stop_timeout`
of `cell/units_tests.rs` starts a stand-in under the host's manager
where it runs as root beside one, and prints the count of stop signals
the stand-in got: whether the manager repeats the stop signal between
its first and its second stop timeout is not established. The setting
is the unit's own word, and the cell reads no unit's settings back: on
a host whose drop-ins for every service, or for units of the run's
name, set `SendSIGKILL` or `TimeoutStopFailureMode`, a stop timeout can
still end in a kill or an abort signal.
