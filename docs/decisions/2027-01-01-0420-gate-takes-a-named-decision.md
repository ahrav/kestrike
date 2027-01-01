# 2027-01-01. The deploy gate takes a wave only under a decision file that the zone's directory names, and one start decision starts one wave

A `Start` or a `Rollback` carries an `Authorization`, and in a build that ships
only `Authorization::read` of
`crates/kestrike/src/failover/rollout/decision.rs` makes one, from the bytes of
a decision file. `Gate::undecided` of
`crates/kestrike/src/failover/rollout/gate.rs` compares it with the command, the
release and the two digests that the tick's fleet directory names. Its rule
stands at the head of `gate.rs` as DECIDED.

**Production stays closed, for the same reasons as before.** The shipped service
runs no controller, and `StandbyGate` has no constructor outside test and lab
builds. No program writes a decision file yet.

What the gate refuses, each with `authorization` and its cause in the decision's
`Detail::Undecided`:

- a decision of the other kind: a start decision starts a wave and a rollback
  decision rolls one back;
- a decision for another release. The file states the SHA-256 of the release's
  whole text, since no other rule reads the configuration digest or the policy
  at a first start;
- a decision that the directory does not name for that kind, and a start whose
  rollback decision it does not name. A start that states `rollback=none` needs
  none;
- a start decision that the gate used, one issued ahead of a later one that it
  used, or another one of that second.

Reason for the digest in the directory and for no key: the entry of this day on
the directory's format 4 gives it. The comparison stands inside the gate, on the
view that the loop builds, so no caller of `ZoneLoop::command` can leave it out.

**One number keeps a start decision from a second wave:** `Gate::spent_s`, the
time of issue of the newest start decision that the gate used. The alternative
was a store record of each used decision, with a record kind, a format family
and a write ahead of each install, in a phase that writes no store key. The
number travels where the gate's own state does:

- a reopen keeps it, and a successor that takes the record takes the larger of
  the two;
- a gate that takes no record, and one whose loop's first open names its
  predecessor unread, set it to the second of that first open. No start installs
  under a decision issued below it, used or not. At that second no other does
  than the decision of a wave that the record handed over, which renews that wave
  and starts no second one.

The cost: a loop that starts again in a new process with no stored record needs
a new start decision to go on with its wave. So does a wave behind an open that
names its predecessor unread, also where that open takes a record: the record can
be older than the lost gate's last install, and it does not show whether a later
wave followed. Where the record was read behind the last tick, the wave goes on
under its own decision.

**A rollback decision is made with the start's and is not spent.** It names one
former release for the whole zone, so a second use goes on with the same return.
It is usable while it is named, its end lies ahead and nothing else of the gate
refuses the rollback.
A start's evidence has to be fresh, and an incident ends that evidence: a
rollback that asked the same would be refused when it is needed.

**A dropped name stops a wave at the first tick that acts on it.** `Gate::begin`
marks an unsettled wave lapsed on each tick whose directory does not name its
decision. From that tick on the gate admits, retries and sends no restart of it
and grades those already sent. It reads `Held` with `authorization` where no
other cause comes first: a halt, a zone hold or the refusal at the bound of the
kept baselines keeps its own reading. The mark stays when the name comes back:
the command is given anew, so each return to a wave is an act of somebody. A tick
that read no directory marks nothing, and admits nothing either.

**A version on which no tick acted stops nothing.** A survey can admit a version
without the name and be discarded for its overrun, and the next version can name
the decision again. No restart leaves in that time, since a discarded tick sends
nothing, and the directory that stands names the decision when the wave goes on.
So the loop puts no mark on the wave at the admission. An operator who stops a
wave by its name reads the gate held, or no wave under way, ahead of naming a
decision again.

**The wall clock counts once,** when the file is read, beside the gate's own
clock. A later step of the wall clock moves no end.

Limits:

- Who can write the directory file can name a decision that nobody took. That
  party already holds the key of each host's restart requests.
- A request on its way when the name goes is not called back.
- Every edit of the directory during a wave carries both digests on. One that
  leaves `start_decision` out stops a start's wave. One that leaves
  `rollback_decision` out takes a start's way back and stops a rollback's wave.
- The start of each later phase has to lie above the issue of every decision that
  an earlier phase used. A wall clock set back between the two breaks that, and
  nothing in the loop compares them.
