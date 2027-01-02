# 2026-12-31. `kestrike-end-to-end` takes its stop signals, and a taken signal ends the run at a turn, behind its client's stop

**The rule.** From ahead of its page children to the return of its client's
stop, `kestrike-end-to-end` holds the library's guard of the stop signals.
Under the guard `SIGTERM`, and each of `SIGINT` and `SIGHUP` that the program
was not started with ignored, sets a record and ends nothing. The program
reads the record at three places, and each read that finds a signal ends the
run at status 1, under `load` as well, with the signal's name behind its
sentence:

- once ahead of its children, `the run was asked to stop ahead of the client's
  start: `, with no child and no client started;
- at each pass of its wait for a session, `the run was asked to stop ahead of
  its first request: `, with no samples file created;
- ahead of each turn of the measuring driver, `the run was asked to stop: `.
  The driver takes no further turn and flushes the samples file, which ends
  with neither last line, and the program prints no digest.

Behind the second and the third the program stops the client it started, in
ordinary code, which begins the ordered release. Where the stop's report
holds a release, the program ends at status 1, and the stop lifts the mark of
the boot only behind a release that ran to its end with the network function
out of reach. Where the report holds no release, the stop returned on a
containment's notice, and the program stays and gives no exit status. The
stop stands ahead of the run's report: the program writes the run's lines and
its sentence only behind the stop's return, so a stream that takes no byte
holds a program whose client is stopped, and never one with its device and
its port. A guard that is refused ends the run at status 2 with `the stop
signals: ` and the system's word, and starts nothing. The last read of the
record is the driver's last ask, ahead of its last turn. A signal behind that
ask is not read and changes no status: a run that closes then ends at status
0 with its file closed and its digest printed, also where the signal came
inside the close's ask of `page_command`. A signal that is sent to the
program's process group reaches that ask's command as well and can end it,
and the samples file then states the close as unanswered.

**Three parts.**

- The library gains one public guard, `kestrike::native::StopRequest`
  (`crates/kestrike/src/net/serving.rs`), over the crate's own serving guard
  and outside the lab cfg: `install` takes the signals, and `asked` reads
  the name of the first signal the handler recorded. The lab's guard stays as
  it is, under its cfg.
- The measuring driver's client interface gains a ninth operation,
  `asked_to_stop` of `crates/kestrike-tools/src/tools/measure_drive/client.rs`,
  with a provided answer of none. The driver asks it ahead of each turn
  (`Run::turn` of `driver.rs`) and stops at a name with a stop of its own
  kind, `Stop::Asked`, which it flushes behind as behind a stop on the
  client's interface. A request in flight at that stop gets no row, and the
  caller ends that client. The stand-in keeps the provided answer.
- The program (`crates/kestrike/benches/end_to_end/program.rs`) takes the
  guard in `run`, behind its entry and ahead of its starts, reads the record
  there and at each pass of the wait in `ran`, and its adapter answers the
  driver's ask with the record (`adapter.rs`). `ran` forms the run's lines
  and writes none. `run` stops the client and then writes the run's report,
  in the stop's frame where the stop unwinds, ahead of the unwind's way on.
  Between the start of its children and its client's start the program sets
  the three signals of a refused write ignored, through the library's
  `native::ignore_write_signals`, which `main` hands in as it hands in the
  guard's install. The call newly changes `SIGXFSZ` and `SIGTTOU` and finds
  `SIGPIPE` ignored already: the program has an ordinary Rust `main`, and
  the Rust runtime sets `SIGPIPE` ignored ahead of `main`, whatever action
  the program was started with. The children are made ahead of the call,
  so each starts with `SIGXFSZ` and `SIGTTOU` as the program was started
  with. `std::process::Command`, which makes them, gives each `SIGPIPE` at
  its default action. A stop signal that the guard took reaches a child at
  its default action, since an `exec` keeps no handler, `SIGTERM` also
  where the program was started with it ignored; a `SIGINT` or a `SIGHUP`
  that the guard left ignored stays ignored in a child. A refusal of the
  call ends the run at status 2 with `the
  write signals: ` and the system's word, with both children ended and no
  client started. From its client's start on no write of the program ends
  the process, the report behind a stop that reported no release or that
  unwound among them: a samples file at the limit of a file's size stops the
  run with the driver's sentence of a file that is not written whole, and
  the client's stop follows. Behind a stop whose
  report holds no release, and in the frame of a stop that unwinds, it
  attempts the run's lines once and the run's
  sentence once, of bytes that were formed ahead of the stop's call, and drops
  the result of each: the process gives no exit status there, so a write
  that is refused forms no text and changes neither the sentence nor the
  stay, nor the unwind's way on.

**Reason.** By the hosted client's contract
(`docs/agents/hosted-client.md`) nothing stops the runtime for a service: a
signal whose action ends the process ends it with no stop, the release does
not run, and the mark of the boot stays, which refuses the next start over
that mappings' directory until the host is rebooted. The program installed no
handler, so a manager's stop of a measuring run cost its host a reboot. The
contract's own answer is a handler, a loop that is left and a stop from the
frame that owns the runtime, which is what the program now does. Two smaller
forms do not hold. Failing the requests in flight at the signal ends no run:
the steady phase runs on through its schedule, and under `load` a read-back
that ends as an error is the exercise's own end, at status 0. Setting the
signals ignored, as a program that ends by itself behind one request may,
leaves a run that a plan can state at 86,400 seconds a phase with no stop but
a kill.

**What a signal does behind a park.** The guard is given back as the
program's body returns to end the process. Behind a start that was
contained, and behind a stop whose report holds no release, the body returns
to stay and does not give the guard back: the program keeps it for the life
of the process, so a parked program takes `SIGTERM` at the guard's handler,
which sets the record that nothing reads, and ends at no `SIGTERM`. A guard
given back there would end a contained process that a start with `SIGTERM`
blocked kept before this entry: the client's polling thread is started
behind the guard's install, with `SIGTERM` open, and the guard's drop blocks
the signal again on the installing thread alone. `SIGINT`, `SIGHUP` and
`SIGQUIT` stay ignored as the runtime's park set them. A third park keeps
the guard as well. Where the program's own
thread unwinds between its client's start and its stop, the runtime's drop
takes the stop's path under the guard, so a `SIGTERM` during that stop ends
nothing; and where that drop parks the thread on a containment's notice, the
guard stands for the life of the process. `SIGTERM` then sets the record,
which nothing reads, and `SIGKILL` ends the process. A fourth park does not
keep the guard: no other unwind of the program's thread through `run` keeps
it, so behind a stop that hands a panic on, and behind a drop of the runtime
that returns, the unwind gives the guard back, and the process that then
parks in `main` meets `SIGTERM` at the action the program was started with.
A signal that the
handler takes while the client's stop runs changes nothing: the stop goes on
and the status stays the run's. The park's own line already names what ends
such a custody: `SIGKILL`, another fatal signal or a unit's stop timeout.

**Operator texts.** No runbook names the program. The client case of the
hardware profile `end-to-end`
(`crates/kestrike/src/net/host_pair_tests/end_to_end.rs`) still sends the
program no signal and leaves one past its share standing; its text now says
that a signal that ends the program runs no stop of its port, where it said
that the program is ended by a signal with no stop. The profile's
restoration text in `scripts/hardware-profiles.json` says that a program
that outlived its share stays until its host or its device is confirmed
contained from outside, which stands.

**Limits.** The hosted client's start is not interrupted: a signal inside it
is read at the wait's first pass, behind a start that ran whole. No read
stands inside an ask of `page_command`, which can hold the driver for its
wait of 20 seconds, or inside a phase's bound, which can hold it for
`port_wait_us`. The driver writes a line of the load's progress on standard
error behind each 65,536 fills that ended, with a plain write: a standard
error that takes no byte holds the load at that line, ahead of the driver's
next ask, so a signal in that state reaches no stop until the stream takes
the line. The run's report is written behind the client's stop and
under the guard: a stream that takes no byte holds the program in that write,
with its client stopped, and `SIGTERM` sets the record there and ends
nothing. Behind a stop whose report holds no release the report stands ahead
of the containment's sentence, so an output that takes no byte holds the
program ahead of that sentence, with the process kept. A signal ahead of the
guard, or behind the return of a body that ends the process and ahead of
that end, meets the action the program was started with. The cases start the
test
executable again as a child that
sends itself the signal, over the cases' double: `SIGTERM`, `SIGINT` and
`SIGHUP` in the wait, `SIGTERM` in a turn of the load under `measure` and of
the read-back under `load`, ahead of the starts and inside the client's
stop, a `SIGINT` in a child that was started with it ignored, and `SIGTERM`
in a turn of the load of a child that was started with `SIGXFSZ` at its
default action and whose samples file stands at the limit of a file's size.
One case
holds the stop ahead of the report over the double, whose streams read at
their first write whether the client is stopped: behind a stop that reported
a release and, each in a child that was started with `SIGXFSZ` at its default
action, behind one that unwound and behind one that reported none, where the
streams read as well that the process ignores that signal. A second case
holds, in such children, that an output that refuses the run's lines leaves
the run's own sentence on the error stream behind a stop that reported no
release, with the stay, and behind one that unwound, with the unwind. A third
holds the guard of a program that stays: a
child under the library's guard, behind a contained start and behind a stop
that reported no release, sends itself `SIGTERM` behind the body's return
and stands. No run on a device stands behind this entry, and no run
under a service manager.

**Amended 2027-01-01.** Of the limits above, the sentence that opens "The
driver writes a line of the load's progress on standard error behind each
65,536 fills that ended, with a plain write" does not hold, and this stands
in its place. The thread that runs the load writes no line of the load's
progress. Behind each `LOAD_PROGRESS_FILLS` fills that ended the driver
forms one line there and hands it to a thread of the run's own, the writer
`load-progress` (`Progress` in
`crates/kestrike-tools/src/tools/measure_drive/driver.rs`), which writes it
to a duplicate of standard error. A run with no writer, which a tape of
fewer fills or a refused duplicate or thread leaves, forms each due line
and writes none. So a standard error that takes no byte holds that writer
and never the load: the driver's next ask reads a signal in that state, and
the run stops there. `NOT KEPT` where standard error answers a write at
once with an error, as a descriptor with no room that waits for none, a
pipe whose reader has gone or a full device does: the writer drops the
write's result, tries the next line and ends its loop, and the load is not
held there either. No case drives it.
It flushes its samples file, makes one wait for the
writer under the driver's timeout `PROGRESS_END` and returns then, so one
bounded wait stands ahead of the program's stop of its client. `NOT KEPT`
where a write of the stopped phase's opening line or of one of its rows
fails: the run ends with that write's error and attempts no flush, and it
makes the one wait. No case drives it. Reason: the
sentence was written for a driver whose loading thread wrote the line, and
the driver handed the line to its writer before this entry landed. One
case holds the driver to this,
`behind_one_wait_for_its_held_progress_writer_a_run_returns_its_stop_or_its_refused_flush`
of `crates/kestrike-tools/src/tools/measure_drive/flush_tests.rs`, over a
standard error that takes no byte: a stop that is asked ends the run as
that stop behind its flush and the wait, and a flush that is refused ends
it with the flush's error behind the same wait. The case asks for the stop
through the driver's client interface and sends the program no signal, and
no run on a device stands behind this sentence.

This adds to the entry of 2026-12-29 in [Decisions](../DECISIONS.md) that
opens "The measuring driver asks its client for the volume's statistics page":
the interface it left at eight operations has nine. It replaces in part the
entry of 2026-12-30 there that opens "The client case of the hardware profile
`end-to-end` holds its three input files to the SHA-256 of its first read".
Of that entry's clause "a later write of the program then meets a closed
pipe, which can end it by SIGPIPE, behind a share's end as behind a cut", the
end by SIGPIPE did not hold of this program, before this entry as behind it.
`kestrike-end-to-end` has an ordinary Rust `main`, and the Rust runtime sets
`SIGPIPE` ignored ahead of `main`, whatever action the program was started
with. So a write of the program into a closed pipe fails with the system's
word and ends no process, at every place of its run. What the program's call
of `ignore_write_signals` newly changes is `SIGXFSZ` and `SIGTTOU`, as the
third part above states.
