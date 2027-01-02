# 2027-01-02. Ten cases of the tools crate hold an older limit or an older line again, each in a case beside the newer one

Ten cases of `crates/kestrike-tools` had widened a limit of time or stopped
asking for a printed line, so that a loaded host turns none of them red. A
program that is wrong passed each of them. The older demand stands again, in
a case of its own beside the newer one. Each newer case keeps its name and
every assertion, and no line of a tool changes.

## A limit of time is asked where the host's load does not move it

- **The wait of the process supervisor to a passed cutoff** returns inside one
  second. The case hands `left_while` of `process.rs` a read that answers at
  once, in the place of the state file under `/proc`, and also holds that the
  thread's count of blocks stays unchanged over the call, which a pause of any
  length raises.
- **The wait of the host stop controller for a started child** costs its
  thread under 100 ms of processor time through the child's one second. The
  case calls `wait` of `host_stop/launch.rs` behind the child's start and the
  readers', so that setup stands outside the reading.
- **A refusal of `measure-raw`'s preflight** comes inside two seconds of the
  tool's start. The case runs each refusal once, as a process of its own,
  beside a twin that starts in the same moment and does none of the
  preflight's work. A refusal that is late fails where its twin ends inside
  250 ms. Where the twin is late too, the row reads as not run, and it
  fails where `KESTRIKE_REQUIRE_BODY` asks for the case's body.

## The limit line of `lane-supervise` is asked in two rows a place

The tool waits one second for the thread that writes a line and then goes on
to its stop, and the tool's exit ends that thread. A reader that is ready
therefore does not make the write succeed by itself: a write that the host
delays past the stop is lost at a regular file too.

- **Where the write can succeed, the line is asked whole**, in the file or
  stream where the operator of a failed lane reads it. The stopped command is
  the case's own and stays at its `TERM` until that file holds a line of the
  tool's, twenty seconds at the most, inside the tool's grace of thirty. The
  tool lives until its command has left, so the write's time is the case's.
  A tool that never writes the line runs the twenty seconds out and fails the
  row.
- **Where nobody reads, the stop is asked all the same.** The lane's launcher
  gives the tool a full pipe with an idle reader as its standard error. The
  command keeps the stream the lane gave it. The row holds the place's stop,
  as the newer case does, and that no line of the tool's stands.

The seven places: the steps' tail and the shell's clock (`rust_lane_deadline`),
the grace of a stopped command (the same file), the listing (`rust_lane_build`),
the Kani comparison arms and the Kani batches (`rust_lane_checkers`), and the
suite's watchdog (`rust_lane_suite`).

## What the cases leave open

- **A burst of processor time in `output` ahead of its `wait`**, under one
  second. The start of a child beside many other cases has cost its thread
  more than the older limit with no fault, so the limit is the wait's alone.
- **The two lines of `leader_left_by` around `left_while`.** Their read is the
  state file under `/proc`, which a loaded host delays, and `process.rs` takes
  no other read there.
- **The order of the limit line and the stopped command's own line** in the
  grace case. A write that the host delays past the tool's second lands
  behind the command's `TERM`.

Reason: a case that passes a wrong program holds nothing, and a case that a
loaded host turns red is switched off sooner or later. Each form above keeps
the older number or the older line and takes the host out of the reading.
