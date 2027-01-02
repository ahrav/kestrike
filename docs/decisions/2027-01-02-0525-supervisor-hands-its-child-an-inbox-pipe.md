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
INBOX-END-TO-THE-CHILD, OWED-TO-THE-RUNNING-CHILD and READER-S-VERSION of
`child.rs`, MESSAGES-TO-THE-RUNNING-CHILD of `shell.rs` and ROAD-SAID of
`crates/kestrike/src/host/link.rs`.

Eight choices are made with it.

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
  no inbox pipe. An inbox pipe with no status pipe, a word that is no number,
  a number that names no read end of a pipe that does not wait and a number
  that names the status pipe itself are faults of the starter and end the run
  with the status of a refusal, by a line that names the inbox descriptor.
  The kernel keeps a pipe's packet mode on its write end alone, so the child
  holds the read end to its kind, its direction and the flag that does not
  wait, and the frames' bounds rest on the supervisor's end: a fresh pair of
  pipes and one writer of packets are the starter's duty, which no check of
  the child shows. An inlet is made by that checked take alone.
- **A message goes out in the link version that its reader reads.** The shell
  keeps, for each child, the version word of the last status it admitted from
  that child, read from the frame's head ahead of the decode, and writes each
  message in it. A new child has none, and until its first admitted status
  no message is written: it stays owed. A version in which the encoder
  writes no such message leaves the message unsent, with one line for a
  child and a kind. Reason: the entry of 2026-12-25 under `docs/DECISIONS.md`
  on the format check of the link says that an owner process takes its
  messages only under the version it reads, that the codec returns no
  version from `decode` and that the agent keeps none, so the transport owes
  that choice for each process. This pipe is such a transport. The codec,
  the agent and the gate's rule on versions are as they were.
- **Messages are written in their order while the pipe takes them, and only
  what the pipe did not take is kept.** Among the kept a nomination takes the
  owed one's place where it stands as long or longer and is dropped where it
  runs out sooner, a peer read time takes the owed one's place, and a request
  never takes the place of a nomination and never falls out for one. The
  shell judges a nomination by a reading of its boot clock that it takes
  behind its agent's seal and install, and drops it where the clock gives
  none: an install can outlast a witness.
- **What the child's relay turns down is told by the child itself, on its
  standard error.** The relay counts each frame it refuses and, in a process
  of several ranges, each message, for the process since its start, whatever
  the phase or the range of an owner. The run writes one line at the first,
  one each time the count has doubled, and one at the relay's end where the
  count is above 0. No field of a status or of a report carries the count,
  and no version rises: `other_version_frames` counts the frames of the wire
  between hosts that an owner dropped for their version and no status, as
  its contract, its alarm row and its runbook row say.
- **A process of several ranges is written no nomination.** It runs no
  standby's wait and its owners hold no inbox. Its relay still reads the pipe
  and counts each message it finds there as turned down, behind the drop of
  a nomination that ran out.
- **A take is told where it happens.** `Inbox::arrival` gives the witness and
  the road it came by as one value, under the queue's one hold, and the link
  keeps nothing of a take. The wait tells the view period that its run lent
  it (`Period::took` in `crates/kestrike/src/host/incarnation.rs`), at that
  take and ahead of what the wait does next; a caller that lends a plain
  closure is told nothing. The driver's period writes one line to the
  incarnation's sink, with the process and the incarnation of the run that
  took the nomination, its expiry and its road. Only the reader of the
  supervisor's pipe can mark a nomination `supervisor-pipe`; `Inbox::deliver`,
  the door of every other road, marks `other`.
- **The view period carries the telling, and `Waiting` keeps its fields.**
  A caller of `begin` and `standby` that builds a `Waiting` as it did
  compiles as it stands, so no such caller changes with this decision.

The invariants: a message reaches the run it was made for, since a pipe is
one incarnation's and what the shell still owes a child is dropped with it;
the inbox takes the messages in the order the supervisor wrote them, so an
older nomination never follows a newer one; a nomination whose `until_us` a
side's boot clock has reached is dropped on that side; a message is written
in the version its reader reads; and no turn of the owner's thread reads the
pipe.

What it does not change: who may nominate, what a takeover asks, and every
gate. The supervisor's agent hears no other host and keeps no nomination, so
its turns give back no message of its own, and LOCAL-ALONE of
`bind/supervise/agent.rs` holds for what it hears. The lab build runs no
standby's wait, so no run of `kestrike-owner` takes a nomination today.

This adds to the entry of 2026-12-28 under "Recovery" in
`docs/DECISIONS.md` that opens "A tenure whose journal met a failed write of
its metadata area rolls at its bound", whose way of a value into the child,
the environment, this decision follows.

Not shown: the cases run the shell over children that are the test
executable itself and over stub children, and the wait over the doubles of
the host test modules. No nomination was carried on a host between a
deployed supervisor and a deployed owner, and no case runs a supervisor of
one released build over a child of another: the child of the version below
is the test executable, which writes that version's status by hand. The
link's message names no incarnation, so an agent with a sync that addresses
a new message to a volume behind a restart reaches the successor; that term
is the agents' link's.

Rejected:

- A second word on the command line. A child of an older build reads the
  line as another form and ends with the status of a refusal.
- A thread of the child's own for the inbox pipe. The relay's thread wakes
  each period already, and a further thread would stand on the recovery CPUs
  beside it for a pipe that is empty in every turn but a takeover's.
- The relay's count added to `other_version_frames` of the status frames it
  writes. That field is the count of another wire version's frames, which
  one alarm row and a list of six sources hold to that meaning; a second
  meaning in the same bytes is a changed contract, and an owner of a range
  would state a count that is no range's.
- A new field of the status frame for the relay's count. It is a new link
  version and report schema for a count that the process's own lines tell.
- A slot in the link for the wait's last take, read by the driver at the next
  view period. Two takes with no period between them lost the first, an
  unwind behind a take lost its line, and a second run over the link said
  the first run's take as its own.
- A sixth field on `Waiting` for the telling. Each caller that builds a
  `Waiting` would change with it.
