# 2027-01-01. The unit of the measuring cell's owner ends its stop timeout in no kill

Every unit that a `start` of the measuring cell launches for an owner
carries `SendSIGKILL=no` beside its `TimeoutStopSec` and
`NotifyAccess=main` (`cased_words` in
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/units.rs`).
A stop of the unit, by `stop` or by a failed `start`, asks the service
manager to stop it, and the manager sends the unit's processes its stop
signal. When the unit's stop timeout runs out the manager sends no
kill, and an owner that did not end stays. The cell signals no process
of the unit. The crash exercise's `kill`, which runs the same wait over
units whose request is a kill (`Units::kills`), keeps its own words.

A `stop` whose wait for the unit's end runs out exits 1. Its error says
that the owner of a unit did not end inside the limit and was sent no
kill (`outlasted` and `ended_by` in that file) where three readings
stand together: the unit's own `SendSIGKILL` reads `no` in a `show`
ahead of the request (`Units::unkilled`), the clock reads at or past
the end of the wait, and a listing that `stop` takes behind that
reading, within five seconds of it, names the unit as running behind
its accepted request, or as a unit whose stop is under way behind a
request that returned its error. Short of one of them the error says
what `stop` saw and claims nothing of signals. Where a listing fails
behind a stop request that the manager took, the error names that unit
as asked with its end not observed.

A unit that the manager gave up with a process left is not read as
ended. The manager keeps such a unit listed as failed, and holds its
control group, for as long as a process of the group runs. The cell's
listing asks the manager for the control group of each unit it shows
ended and lists a unit that still has one as a unit that may run
(`census_with` and `Live::given_up`). Every reader of the listing then
fails closed: `start` is turned away in its admission and names the
unit, and `stop` asks the unit nothing, names it and exits 1.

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
owner running. Two records answer it. The owner lock: an owner holds
the owner lock of its state directory for as long as it holds the
device, and a release is refused at that lock. The manager's listing:
while a process of the unit runs, the unit is listed, in its stop or
given up, and neither `start` nor `stop` reads the host as clear.
`fill` and `check` read an ended owner from an end record alone. An
end record says that an owner's tenure ended; the owner writes it
ahead of its process's exit. The release of `stop` stays with the
owner lock: behind a process that stalled ahead of its claim and took
no lock, `stop` hands the device back and still exits 1. The usage
text and "The stop at its limit" of `hardware_tests/gated/guide.md`
state this and what the cell then does.

Every launch takes the rule, the armed ones included. The fixture
owner's hold and the gated owner's holds park their thread until the
process ends, and a connect that kept its controller parks as well;
their texts said that a stop of the unit ends such an owner by the
unit's stop timeout. A stop no longer does. Such an owner may never end
by itself. A kill that the cycle's order names reaches its unit for as
long as the listing shows the unit, a unit given up included, and no
command of the cell reaches a process that no unit shows.

Rejected: a stop timeout with no bound, which keeps the unit listed
for as long as its owner runs, since it leaves the owner's asks and
the parting's end, both counted against the stop timeout, with nothing
to count against; and a kill kept for the armed exercises by a word of
the launch, since a kill is then again the launch's and not an
order's.

Changed behind a second reading of the change, the same day. The first
form read a unit that the manager gave up as ended, so a `stop` behind
a process that held no owner lock exited 0 and a `start` was admitted;
it said "was sent no kill" of every unit whose stop was no ordered
kill, whatever the unit's own setting read; it said "did not end"
behind a stop request that was never sent, behind a client that was
reaped late, at an unread clock, over a queued job's row and on a
listing taken ahead of the clock reading that showed the limit passed;
and it left a unit unnamed whose accepted request a failed listing
followed. Each is put right as the paragraphs above state. The texts
no longer promise one delivery of the stop signal, a return of `stop`
inside one limit, or a release behind every end of an owner.

Limits: no run under a service manager stands behind this change. The
host it was made on gives an unprivileged user no manager to ask; there
`systemd-run` of systemd 252 took the setting's name and refused an
unknown one, and `systemd-analyze verify` read a unit file with the
launch's four settings with no complaint. The case
`the_service_manager_sends_an_owner_that_does_not_answer_the_stop_signal_no_kill_at_its_stop_timeout`
of `cell/units_tests.rs` starts a stand-in under the host's manager
where it runs as root beside one, reads the unit as given up behind its
stop, and prints the count of stop signals the stand-in got. Not
established until it has run: that the manager repeats the stop signal
between its first and its second stop timeout; that it keeps a unit it
gave up listed with its control group while a process runs, which
systemd's source states from version 250 on and which an older manager
does not do; and that a kill by the unit's name reaches such a unit. A
manager that lets go of the unit with its process left leaves the cell
nothing to read that process by: the owner lock alone then stands for
an owner, and a process that took none reads as gone. `stop` reads the
unit's `SendSIGKILL` back and no other setting: on a host whose
drop-ins set `SendSIGKILL` or `TimeoutStopFailureMode`, a stop timeout
can still end in a kill or an abort signal. The wait of `stop` for a
unit's end has one limit and the release behind it another, so the
command is not bounded by one limit, and no case holds a bound of the
whole command.
