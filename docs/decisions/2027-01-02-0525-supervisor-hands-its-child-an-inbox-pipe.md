# 2027-01-02. A supervisor hands its child an inbox pipe, names it in the child's environment, and the child's relay reads it

The supervisor's shell makes a second pipe for each child it starts, by the
call that makes the status pipe (`frames::pipe` in
`crates/kestrike/src/bind/supervise/frames.rs`), with the ends' roles turned:
the shell keeps the write end and leaves the read end open across the exec.
Each message a turn of its host agent gives back for a volume of the
supervision goes to the child that runs, as one frame of the link codec a
write. The child's relay, the thread that writes its statuses, reads the pipe
in its own turn and puts each message into the link's inbox. The rules stand
as READ-END-BY-NUMBER, INBOX-IN-ORDER and REFUSALS-COUNTED of that file,
INBOX-END-TO-THE-CHILD and OWED-TO-THE-RUNNING-CHILD of `child.rs`,
MESSAGES-TO-THE-RUNNING-CHILD of `shell.rs` and ROAD-SAID of
`crates/kestrike/src/host/link.rs`.

Five choices are made with it.

- **The number of the read end stands in the child's environment, under
  `KESTRIKE_OWNER_INBOX_FD`, and in no word of the command line.** Reason: a
  child of a build that knows no inbox pipe must be given no word that it
  turns down. The supervisor starts the file at its own path at each start,
  so a host can run a supervisor of one build over a child of another for a
  time, and a refused command line ends the supervision with the status
  that the unit does not restart. A variable that the child does not read
  changes nothing for it. `KESTRIKE_OWNER_SPACED` reaches a child the same
  way (`host/supervise.rs`, read in `host/plan.rs`).
- **A run that is named a status pipe and no inbox pipe runs as it did and
  says so in one line.** It was started by a supervisor of a build that made
  no inbox pipe. An inbox pipe with no status pipe, a word that is no number
  and a number that names no read end of a pipe that does not wait are faults
  of the starter and end the run with the status of a refusal, by a line that
  names the inbox descriptor. The kernel keeps a pipe's packet mode on its
  write end alone, so the child holds the read end to its kind, its direction
  and the flag that does not wait, and the frames' bounds rest on the
  supervisor's end.
- **A frame of the inbox pipe that the child refuses is counted in
  `other_version_frames` of each status frame the child's relay writes.** The
  status frame holds that one count of refused frames, and a field of its own
  would be a new link version and report schema. The host report's count and
  the alarm row `frames-other-version` therefore read these frames beside the
  frames of another wire version; the row's runbook says so.
- **A process of several ranges is written no nomination.** It runs no
  standby's wait and its owners hold no inbox. Its relay still reads the pipe
  and counts each message it finds there as refused.
- **The driver says each nomination a wait took, in one line on the
  incarnation's sink, with its expiry and the road it came by.** Only the
  reader of the supervisor's pipe can mark a nomination `supervisor-pipe`;
  `Inbox::deliver`, the door of every other road, marks `other`. The line is
  written ahead of the wait's next view period or behind `begin`'s return.

The invariants: a message reaches the run it was made for, since a pipe is
one incarnation's and what the shell still owes a child is dropped with it;
the inbox takes the messages in the order the supervisor wrote them, so an
older nomination never follows a newer one; a nomination whose `until_us` a
side's boot clock has reached is dropped on that side; and no turn of the
owner's thread reads the pipe.

What it does not change: who may nominate, what a takeover asks, and every
gate. The supervisor's agent hears no other host and keeps no nomination, so
its turns give back no message of its own, and LOCAL-ALONE of
`bind/supervise/agent.rs` holds for what it hears. The lab build runs no
standby's wait, so no run of `kestrike-owner` takes a nomination today.

This adds to the entry of 2026-12-28 under "Recovery" in
`docs/DECISIONS.md` that opens "A tenure whose journal met a failed write of
its metadata area rolls at its bound", whose way of a value into the child,
the environment, this decision follows.

Not shown: the cases run the shell over a child of the test executable and
over stub children, and the wait over the doubles of the host test modules.
No nomination was carried on a host between a deployed supervisor and a
deployed owner, and no case runs a supervisor of one released build over a
child of another.

Rejected:

- A second word on the command line. A child of an older build reads the
  line as another form and ends with the status of a refusal.
- A thread of the child's own for the inbox pipe. The relay's thread wakes
  each period already, and a further thread would stand on the recovery CPUs
  beside it for a pipe that is empty in every turn but a takeover's.
- A new field of the status frame for the count of refused frames. It is a
  new link version and report schema for a count that one alarm row reads.
