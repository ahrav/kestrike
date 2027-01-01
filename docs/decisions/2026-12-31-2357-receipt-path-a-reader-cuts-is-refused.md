# 2026-12-31. A hardware role is refused where a reader of its receipt's line would not get the receipt's path back whole

`hardware-lane run` refuses a role ahead of its run, as rejected input
with status 2, where an input that can reach its receipt's path holds a
code point at which a reader of the line `receipt: <path>` ends a line,
or bytes that are no UTF-8 (`announceable` of
`crates/kestrike-tools/src/hardware_run/entry.rs`). The inputs are
those of which the run directory's path is made: the resolved artifacts
path, `--run-id`, `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT` of the
role's environment, and the names of the profile and the role, each
refused for such a code point alone.

Reason: a role ends by writing `receipt: ` and the bytes of
`<run directory>/receipt.json` to its standard error, and two readers
take the path back from that line. A sweep reads the receipt of a role
that declares a kill to decide whether the host is held (`sent_kill` of
`crates/kestrike-tools/src/hardware_run/sweep.rs`), and the fault
controller reads it to judge its case (`last_receipt` of
`crates/kestrike-tools/src/fis_controller/finish.rs`). The sweep
decodes a role's output as UTF-8, with U+FFFD in the place of each
ill-formed sequence and a carriage return read as a line feed, and ends
a line at U+000A to U+000D, U+001C to U+001E, U+0085, U+2028 and
U+2029, the rule of `is_line_break` of `crates/kestrike-tools/src/text.rs`,
which the check calls. The controller ends a line at a line feed and at
a carriage return, two of those ten, and decodes the path the same way.
So both readers opened a path with a line feed or a carriage return
under the part of the path ahead of it, and a path that is no UTF-8
under a name with U+FFFD in it. The eight code points behind the line
feed and the carriage return cut the sweep's reading alone: the
controller's scan gave such a path back whole. Where no file stood at
the name a reader opened, the sweep held the host, for a role that
declares a kill, and the controller gave no credit. Where a file stood
there, the receipt of another run among them, the reader took it for
the role's own: a sweep could read that no kill was sent for a role
that had sent one, and leave the host unheld.

The invariant kept, in an artifacts directory that no other writer
changes: a reader of a role's receipt line opens the receipt that role
saved, or no file. The sweep's rule stands as it was, for a role that
declares a kill: where that role's output names no receipt the sweep
can read, the host is held, and a role refused here is such a role.

Invocations that ran before and are refused now:

- `--artifacts` whose resolved path holds one of the ten code points,
  also where the argument is plain and a link on the way names a
  directory that holds one;
- `--run-id` that holds one, `GITHUB_RUN_ID` that holds one, and
  `GITHUB_RUN_ATTEMPT` that holds one;
- a profile or a role whose name in the manifest holds one;
- an artifacts path, a `--run-id`, a `GITHUB_RUN_ID` or a
  `GITHUB_RUN_ATTEMPT` that holds bytes that are no UTF-8. A name of
  the manifest that is no UTF-8 is not refused: the lane's name writes
  it as an escape of ASCII characters.

What such an invocation met before: under no reader, and in a sweep as
a role that declares no kill, it ran to the result a plain path gives;
a sweep's role that declares a kill held the host, or the sweep read
whatever stood at the shorter or the replaced name; a case of the fault
controller ended with no readable receipt, or the controller read what
stood at that name, and for a path with one of the eight code points
that cut the sweep's reading alone the controller read the role's own
receipt.

An operator reads one line on standard output,
`rejected input: <input> holds U+<code point>, at which a reader of the
receipt's line ends the line` or `rejected input: <input> holds bytes
that are no UTF-8, which a reader of the receipt's line replaces`, with
`<input>` one of `the resolved artifacts path`, `--run-id`,
`GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT`, `the profile's name` and
`the role's name`. The role tries to record its `end` event of status
2, and a failed append leaves the refusal and its status as they are.
The role makes no run directory and starts no case. A
sweep starts each role as before and reports the refusal as that role's
output, and the fault controller finds no receipt line in a refused
role's log.

The path is refused and not escaped. The line names a file, and both
readers open the bytes behind `receipt: ` as they stand, so an escaped
path names another file to them. A reader that undid the escape would
change both readers and the form of a line that an operator and a log
read as well, for a path that an operator can rename.

The check reads each input, whichever the run's open then takes, so
that the choice among them keeps one owner, `Run::open` of
`crates/kestrike-tools/src/test_run/run.rs`. Two invocations are
refused past need, since their path would not hold the refused text: a
`GITHUB_RUN_ID` that holds one where `--run-id` names the run, and an
artifacts path that holds one where the run id begins with `/` and
takes the artifacts path's place in the run directory's path.

What the check does not cover:

- The length of the path. The fault controller takes a path of at most
  4,096 bytes, and the kernel opens none of 4,096 bytes or more, so for
  such a path neither reader opens a file: the sweep holds the host for
  a role that declares a kill, the controller gives no credit, and no
  receipt of another run is read. The length is not known ahead of the
  run, whose open makes up the run id where none is given and a suffix
  where the directory's name is taken.
- What else stands in a role's output. The sweep takes the first line
  that begins `receipt: ` and the controller the last, whatever wrote
  it.
- A sweep's own start. Ahead of its first role the sweep refuses the
  ten code points and bytes that are no UTF-8 in `GITHUB_RUN_ID` and
  `GITHUB_RUN_ATTEMPT`, and only where it builds its episode's name
  from the two, which it does where `KESTRIKE_EPISODE` is unset or
  empty and `GITHUB_RUN_ID` is not: it holds that name to ASCII
  letters, digits, `.`, `_` and `-` (`admit` of
  `crates/kestrike-tools/src/hardware_run/sweep.rs`). It reads the
  artifacts path for none of them. Each role it starts refuses its own
  inputs.
- The line `artifact: <path>` of the test runs outside the hardware
  lane, and the fault controller's own `receipt: ` line.

This replaces, in the entry of 2026-12-27 in
[Decisions](../DECISIONS.md) that opens "`hardware-lane run` and
`hardware-lane sweep` write each one-line answer of their own", the
words "and a path that holds a line feed fails closed in both": such a
path was read short, and a file at the shorter path was taken for the
receipt. The role's line stays as that entry leaves it, the path's
bytes as they are, and no role that reaches the line holds such a path.
