# 2027-01-02. A hosted containment sets SIGINT, SIGHUP and SIGQUIT to ignore ahead of telling any caller, and the C header's sentences on the three stand again as they stood

The hosted runtime's own supervisor, `Containing::contain` of
`crates/kestrike/src/native/hosted/contained.rs`, sets the action of
SIGINT, SIGHUP and SIGQUIT to ignore for the whole process as its first
statement, ahead of the shell's publication of the containment and ahead
of the supervisor the start was given. The polling thread's own hold for
a network function in reach, the arm of
`crates/kestrike/src/native/hosted/runtime.rs` that parks a start nobody
watches, sets the three ahead of its telling as well, the order
`Owed::arm` of that file already kept. So no start and no stop returns
on a containment's telling while one of the three can still end the
process. The two supervisors set the three for themselves as before, for
the programs that ask one with no hosted runtime over it. A turn's
unwind, which asks no supervisor and parks no thread, changes no action,
as before.

This replaces three passages of the decision of 2027-01-01 that opens
"A controller's containment asks for SIGINT, SIGHUP and SIGQUIT to be
ignored ahead of its exchange": its item "One site for both
supervisors" under "Weighed and not taken", which is taken here; its
sentence that the rule starts at a change and not at the containment's
notice, "which the runtime tells its callers ahead of the supervisor's
call"; and its sentences that a change which the host turns down leaves
that signal's action as it stood, which the paragraph on such a change
below answers. That entry keeps its words.

The invariant: WAKE FIRST, THEN HOLD of `contained.rs` keeps every word
and gains the order ahead of it. The setting waits for nobody, so no
caller's answer stands behind a wait: `ignore_terminal_signals` of
`crates/kestrike/src/storage/device/spdk/connect.rs` takes the lock of
the signals' latch, makes three `signal` calls and allocates nothing.
That lock has three holders, that function and the install and the drop
of the serving guard (`crates/kestrike/src/net/serving.rs`), and each
makes calls that set or read a signal's action or the calling thread's
mask and nothing else. The module text of `contained.rs` states that as
its rule, NO HOLDER WAITS UNDER THE LATCH'S LOCK: the latch's own file
stands under a path that the ledger of recovery and handoff freezes
(`frozen_paths` of `verification/recovery-and-handoff/project.yaml`) and
keeps the text it has, which says that a park sets the three and does
not name the controller's exchange or the runtime's telling.

What a caller sees: behind a `kestrike_start` that returned
`KESTRIKE_START_CONTAINED`, and behind a `kestrike_stop` that returned
on a containment's notice in the header's first two cases, the three
read ignored at the return. Until this decision the call could return
while the supervisor that was asked, or the polling thread's park, had
not set them yet, and a hangup in between ended a process whose report
said that it has to stay alive.

Reason: the header of the C interface,
`crates/kestrike-c/include/kestrike.h`, says at its head that from the
parking thread's setting on none of the three ends the process and no
handler of the program runs for them, and over `kestrike_stop` that the
three are set in the first two cases of a stop on the notice. A change
that had not landed brought those sentences down to the code: that the
thread asks for the three, that a change the host turns down leaves the
signal as it stood, and that a stop can return ahead of the held
thread's act. A promise of the public header is not loosened where the
code can keep it, and here it can: the setting is three calls that wait
for nobody. So the code comes to the header. The header's sentences
stand as they stood, with the controller supervisor's case beside them,
and the header still tells a service to set the actions it needs ahead
of `kestrike_start`, since a turn's unwind reads the same in a report
and sets none.

On a change that the host turns down: `signal` has no failure for
SIGINT, SIGHUP or SIGQUIT with `SIG_IGN`. The manual pages `signal(2)`
and `sigaction(2)` of the Linux man-pages project give one error for an
invalid signal number and for SIGKILL and SIGSTOP, and one for a pointer
outside the process, which the C library's call does not pass. A
system-call filter of a host that answers the call with an error is no
failure of that call, and no promise of the header stands on such a
host, so the header says nothing of one.

Weighed and not taken:

- **The header's words alone.** The header would say that a stop can
  return ahead of the three's setting. That cuts the contract down to
  the code where the code can keep the contract.
- **A telling behind the given supervisor's own setting.** The runtime
  would tell its callers only once the supervisor it asks has set the
  three. That puts each caller's answer behind a call that may never
  return, which WAKE FIRST, THEN HOLD rules out.
- **A restore behind the controller's acknowledgement.** Not taken, for
  the reasons the decision of 2027-01-01 gives.

Cases, each in a process of its own, of
`native::hosted::runtime_tests::contained`:
`a_stop_returns_on_the_notice_of_a_silent_controller_s_containment_with_the_terminal_signals_ignored`,
under the product's controller supervisor over a controller that stays
silent;
`a_stop_returns_on_the_notice_of_a_parking_supervisor_s_containment_with_the_terminal_signals_ignored`;
and
`a_start_whose_function_stays_in_reach_returns_contained_with_the_terminal_signals_ignored`,
on the public start's path. Each holds the lock of the signals' latch on
a thread of its own while the containment is asked, so that nobody sets
the three while it is held, and reads the three by `sigaction` directly
behind the call's return. Each fails on the earlier order: the call
returns under the held lock with the three at their defaults.

No number, layout, export or version of the C interface moves.
