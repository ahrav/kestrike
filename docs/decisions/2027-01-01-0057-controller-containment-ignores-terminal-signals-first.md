# 2027-01-01. A controller's containment asks for SIGINT, SIGHUP and SIGQUIT to be ignored ahead of its exchange, and nothing sets them back

The controller supervisor, `ControllerSupervisor::contain` of
`crates/kestrike/src/native/containment.rs`, asks as its first
statement, on every asking thread, ahead of the channel's lock and of
the exchange with the controller, for the action of SIGINT, SIGHUP and
SIGQUIT to be set to ignore for the whole process. It reads no answer
to the three changes: one that the host turns down leaves that signal's
action as it stood, the signals' latch reads true all the same, and the
containment goes on. The library sets none of the three back: each
change that the host made stands until the program changes that
signal's action, behind the controller's acknowledgement, where the
release goes on, and behind a lost channel, where the thread parks.
SIGTERM keeps the action the program gave it.

The invariant, NO TERMINAL SIGNAL ENDS A CONTAINMENT: from a change
that the supervisor asked for and the host made, on the road that holds
a thread in `contain`, that signal does not end the process, until the
program changes its action. The rule starts at a change and not at the
containment's notice, which the runtime tells its callers ahead of the
supervisor's call, and the three changes are not one step. A
containment of a turn alone asks no supervisor and changes no action.

What a caller sees: under the controller supervisor, a handler the
program gave one of the three no longer runs from that signal's change
on. Until this decision it ran while the exchange waited and behind an
acknowledgement, and the default action ended the process there. A
program that wants a handler for one of the three behind a contained
return installs it again itself.

Reason: the header of the C interface, `crates/kestrike-c/include/kestrike.h`,
said of a containment under either supervisor that the held thread sets
the three to ignore, and the code under a controller did so only
behind a lost channel. The wait for the controller is custody of a
device that is not shown stopped. It has no bound, and a terminal's
interrupt, hangup or quit could end the process there. Every other
thread that holds for a containment asks for the three first: the park
(`parked` of `crates/kestrike/src/storage/device/spdk/connect.rs`)
ahead of its notice, and the client program's supervisor ahead of
asking for the log's write and of a wait of at most two seconds for it.
So the code comes to the contract. The call allocates nothing, which
the module's rule NOTHING IS ALLOCATED IN A CONTAINMENT asks of every
statement of `contain`.

Weighed and not taken:

- **The words alone.** The header and the guides would state that a
  controller's exchange leaves the three as the program set them, and
  tell a service to set them itself ahead of the start. That cuts the
  contract down to the code and leaves the process open to the three
  signals through a wait with no bound.
- **A restore behind an acknowledgement.** The library would keep the
  three actions it replaced and put them back where the controller
  acknowledged. Behind an acknowledgement a start still returns
  contained and a stop its contained report, and the process is to stay
  alive until the host or the device is confirmed contained from
  outside; the polling thread can still park behind it for a function
  in reach. A restore would also write over an action the program set
  in between.
- **One site for both supervisors.** The runtime's own supervisor,
  `Containing::contain` of `crates/kestrike/src/native/hosted/contained.rs`,
  would ask for the three ahead of the supervisor it was given. The
  parking supervisor's park asks already, so the request would stand
  twice, and a caller could still not read the three off a report: a
  turn's unwind asks no supervisor, parks no thread and reads the same.

The latch that the crate's signal guard reads, `PARKED` of
`crates/kestrike/src/storage/device/spdk/connect.rs`, stays `true`
also where no thread is parked, as behind an acknowledged exchange. No
program of this repository that installs the guard starts a controller
supervisor.

The case
`native::containment_lost_channel_tests::the_terminal_s_signals_read_ignored_with_the_request_out_for_a_second_caller_ahead_of_the_channel_s_lock_behind_the_acknowledgement_and_behind_a_lost_channel`
reads the three by `sigaction` in a process of its own, on a host that
turns no change down: with the request out and no acknowledgement sent;
from their default actions again, once a second caller stands ahead of
the channel's lock; behind the acknowledgement; and behind a lost
channel.

No number, layout, export or version of the C interface moves.

This decision replaces none.
