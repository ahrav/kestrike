# 2027-01-01. The unit of the measuring cell's owner ends its stop timeout in no kill

Every unit that a `start` of the measuring cell launches for an owner
carries `SendSIGKILL=no` beside its `TimeoutStopSec` and
`NotifyAccess=main` (`cased_words` in
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/units.rs`).
A stop of the unit, by `stop` or by a failed `start`, asks the service
manager to stop it. The cell signals no process of the unit. The crash
exercise's `kill`, which runs the same wait over units whose request is
a kill (`Units::kills`), keeps its own action in each sentence: "was
sent a kill".

A `stop` whose wait for the unit's end runs out exits 1, and so does
one whose request or listing fails. Its error says of each unit it met
what it read, and nothing else (`Met::said` and `told` in that file):
the unit's name; what its request came to, asked to stop, not sent with
the reason, or returned an error; the unit's state in the listing's own
word, read ahead of the limit or behind it; and the word of the unit's
`SendSIGKILL`. The form: "the unit U was asked to stop and reads
deactivating behind the limit; its SendSIGKILL reads no". The request
this decision answers asked for words that the owner did not end and
was sent no kill: the state and the setting are what `stop` can read of
that, and no sentence says that an owner ended or did not end, that a
process runs, or what signal anybody was sent.

`stop` keeps one record for each unit it has met and forms every
sentence from it. The record holds the request; the setting, which one
`show` reads together with the proof of the unit's launch
(`Units::launched_over`), so that no query stands between that proof
and the request; and the state at the last listing that showed the
unit. A unit that a good listing no longer shows leaves the records
with everything that was read of it. Where the clock reads at or past
the limit and a record stands, `stop` takes one listing more for all
records together, which has five seconds from that reading. Where the
clock does not read, the error says so and `stop` takes no such
listing. A listing that fails stands in the error with its own error.

A unit that the units' listing shows ended is read once more: one
`show` gives its state, its control group and its job, so that the
three are of one moment (`census` and `ended_as`). Ended, with a group
and no job, it reads given up (`Live::given_up`). With a job, or in
another state, it is listed with what was read. Ended, with no group
and no job, it is ended. Every reader of the listing takes a listed
unit for one that may run: `start` is turned away in its admission and
names the unit, and `stop` sends a unit that reads given up no request,
names it and exits 1.

`start` launches no unit under a service manager that does not keep
such a unit listed. systemd keeps a unit whose stop it gave up listed,
with its control group, from version 250 on. `start` reads the
manager's version ahead of its lifecycle lock (`Runner::version` and
`kept`), and an older one, or one that does not read, ends the start
with no launch and with both versions in its words. No other command
asks for it.

This replaces one sentence of the entry of 2026-12-11 in
[Decisions](../DECISIONS.md) that opens "From an unproven driver stop
until its stop mark stands": "Under the extension an owner that sends
no ask is ended at its stop timeout as before." The unit's setting now
stands against that kill. The entry's last sentence, on a reload of the
service manager during an extended stop, named the end of the asking
process at the unit's own stop timeout a killed owner; the unit's
setting stands against a kill at that timeout too. The rest of the
entry stands: the owner asks for more time as before, and while the
manager takes the asks the unit's stop timeout does not run out.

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
whole of the command's limit. Two readings answer it, and neither
proves more than it reads. The owner lock: a release is refused while
it is held, and a free owner lock is no proof that no process of the
unit lives. The manager's listing: `start` and `stop` take a unit that
it shows, in its stop or given up, for one that may run, and a listed
unit is no proof that a kill reaches a process. `fill` and `check` read
an ended owner from an end record alone, and reach an owner that
listens by its socket. The release of `stop` runs behind its error as
behind a unit's end, and is refused while the owner lock is held. The
usage text and "The stop at its limit" of
`hardware_tests/gated/guide.md` state what the cell reads and prints,
and what an operator does then.

Every launch takes the rule, the armed ones included. The fixture
owner's hold and the gated owner's holds park their thread until the
process ends, and a connect that kept its controller parks as well;
their texts said that a stop of the unit ends such an owner by the
unit's stop timeout, and say so no longer. Where the cycle's order
names a kill, the crash exercise's `kill` sends it by the unit's name.

Rejected: a stop timeout with no bound, which keeps the unit listed
for as long as its owner runs, since it leaves the owner's asks and
the parting's end, both counted against the stop timeout, with nothing
to count against; and a kill kept for the armed exercises by a word of
the launch, since a kill is then again the launch's and not an
order's.

Changed twice behind readings of the change, on 2027-01-01 and
2027-01-02. The first form read a unit that the manager gave up as
ended, and said "was sent no kill" of every unit whose stop was no
ordered kill. The second formed its sentences from lists of names that
outlived what they spoke of, read the unit's setting in a query of its
own between the proof of the launch and the request, read a unit's
state and its control group in two queries, and said of an owner that
it did not end. The form above stands in the place of both: one record
for each unit, one query for the launch and the setting, one query for
the state, the group and the job, and sentences that say what `stop`
read.

Limits: no run under a service manager stands behind this change. The
host it was made on gives an unprivileged user no manager to ask; there
`systemd-run` of systemd 252 took the setting's name and refused an
unknown one, and `systemd-analyze verify` read a unit file with the
launch's four settings with no complaint. The case
`the_service_manager_sends_an_owner_that_does_not_answer_the_stop_signal_no_kill_at_its_stop_timeout`
of `cell/units_tests.rs` starts a stand-in under the host's manager
where it runs as root beside one, holds the stop to the calls it made
of the manager, and prints the count of stop signals the stand-in got.
Not established until it has run: what the manager sends between its
first and its second stop timeout; that it keeps a unit it gave up
listed with its control group, which systemd's source states from
version 250 on; that the `show` of such a unit reads it as failed with
a group and no job; and that a kill by the unit's name reaches such a
unit, which the case does not try. `stop` reads the unit's
`SendSIGKILL` back and no other setting of its stop: on a host whose
drop-ins set `SendSIGKILL` or `TimeoutStopFailureMode`, a stop timeout
can still end in a kill or an abort signal. The wait of `stop` for a
unit's end has one limit and the release behind it another, so the
command is not bounded by one limit, and no case holds a bound of the
whole command.
