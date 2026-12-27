/// The Starting order of one volume's owner incarnations (STARTING-ORDER of `crates/kestrike/src/host/mod.rs`):
/// one supervisor, the incarnations it starts one at a time, the volume's one status cell and the host agent
/// that takes from it. Each step is one tick of the supervisor's clock (`tick`), one publication of the
/// running incarnation (`announce`, `serve`), one take of the agent (`take`), one end of the running
/// incarnation (`kill`, `leave`), one publish try of an unpublished final status (`handOver`) or a stop
/// request (`stop`). The supervisor is the core of `crates/kestrike/src/host/supervise.rs` under a policy of
/// `TRIES` publish tries and a backoff of `BACKOFF` ticks at every end.
module starting {
  const BOUND: int
  /// A status as the cell and the agent hold it: its incarnation and phase. Incarnation 0 names none.
  type Status = {inc: int, phase: str}
  /// The last action with its outcome, the ticks a `tick` advanced the clock by and the choice a `leave` or
  /// a `handOver` took.
  type Event = {act: str, res: str, dt: int, ok: bool}
  /// `sup` is the supervisor's state, `child` the incarnation it holds running, `handing` the incarnation
  /// whose final status has a publish try with the caller, `triesLeft` the tries behind that one, `until`
  /// the backoff's end and `last` the last incarnation started. `behind` is the kind of the last end that
  /// started a backoff, `running` the count of incarnations that run, and `announced` whether the running
  /// one published `Starting`. `cell` holds the untaken status and `agent` the agent's row of the volume.
  /// `replaced`, `early` and `late` are history the invariants read. `handed` and `covered` are history the
  /// witnesses read, each 0 where it names none: `handed` is the incarnation whose final status the last
  /// accepted publish try stored, and `covered` the incarnation whose untaken status the last `announce`
  /// replaced in the cell.
  type State = {
    now: int, sup: str, child: int, served: bool, handing: int, triesLeft: int, until: int, last: int,
    behind: str, running: int, announced: bool, cell: Status, agent: Status,
    replaced: bool, early: bool, late: bool, handed: int, covered: int, ev: Event
  }
  var st: State
  var turn: int
  pure val TRIES = 2
  pure val BACKOFF = 1
  pure val NONE: Status = {inc: 0, phase: ""}
  pure def event(act: str, res: str): Event = {act: act, res: res, dt: 0, ok: false}
  /// The incarnation runs from its start to its end, under a forwarded stop request as well.
  def alive: bool = st.sup == "Running" or st.sup == "Stopping"
  action init = all {
    st' = {now: 0, sup: "Idle", child: 0, served: false, handing: 0, triesLeft: 0, until: 0, last: 0,
      behind: "none", running: 0, announced: false, cell: NONE, agent: NONE,
      replaced: false, early: false, late: false, handed: 0, covered: 0, ev: event("init", "")},
    turn' = 0
  }
  action counted = all {turn < BOUND, turn' = turn + 1}
  /// The clock advances by `dt` and the supervisor takes its reading. An idle supervisor and one whose
  /// backoff has ended start the next incarnation under the reading as its number, which is above the last
  /// one since a backoff precedes every start but the first; a reading of zero numbers nothing. A backoff
  /// short of its end answers with its wake, and every other state keeps.
  action tick(dt: int): bool = {
    val now = st.now + dt
    val due = st.sup == "Idle" or (st.sup == "Backoff" and now >= st.until)
    all {counted,
      st' = if (due and now > st.last)
          {...st, now: now, sup: "Running", child: now, served: false, announced: false, last: now,
            running: st.running + 1, ev: {...event("tick", "Start"), dt: dt}}
        else {...st, now: now, ev: {...event("tick", if (st.sup == "Backoff") "Wake" else "None"), dt: dt}}
    }
  }
  /// The running incarnation publishes its `Starting` status, which replaces an untaken status in the cell.
  action announce = all {counted, alive, not(st.announced),
    st' = {...st, announced: true, cell: {inc: st.child, phase: "Starting"}, covered: st.cell.inc,
      ev: event("announce", "Published")}
  }
  /// The running incarnation publishes a `Serving` status behind its `Starting` one.
  action serve = all {counted, alive, st.announced,
    st' = {...st, served: true, cell: {inc: st.child, phase: "Serving"}, early: st.early or not(st.announced),
      ev: event("serve", "Published")}
  }
  /// The agent takes the cell's status and keeps it as the volume's row unless it holds a later incarnation's.
  action take = all {counted, st.cell.inc != 0,
    st' = if (st.cell.inc >= st.agent.inc) {...st, cell: NONE, agent: st.cell, ev: event("take", "Kept")}
      else {...st, cell: NONE, late: true, ev: event("take", "Dropped")}
  }
  /// The running incarnation dies by a signal and the supervisor reads its end: it returns no final status,
  /// and the supervisor backs off, or exits behind a forwarded stop request.
  action kill = all {counted, alive,
    st' = if (st.sup == "Stopping")
        {...st, sup: "Stopped", child: 0, running: st.running - 1, ev: event("kill", "Exit")}
      else {...st, sup: "Backoff", child: 0, running: st.running - 1, until: st.now + BACKOFF, behind: "kill",
        ev: event("kill", "Wake")}
  }
  /// The running incarnation leaves by its own exit behind its `Starting` status, with its final status
  /// published by itself or returned unpublished, and the supervisor reads its end: an unpublished final
  /// status gets its first publish try, a published one starts the backoff, and behind a forwarded stop
  /// request the supervisor exits with no try. A final status of an incarnation that published no `Starting`
  /// status is history `startingFirst` reads, whichever way it leaves.
  action leave(published: bool): bool = {
    val left = {...st, child: 0, running: st.running - 1, early: st.early or not(st.announced),
      cell: if (published) {inc: st.child, phase: "Parked"} else st.cell}
    all {counted, alive, st.announced,
      st' = if (st.sup == "Stopping") {...left, sup: "Stopped", ev: {...event("leave", "Exit"), ok: published}}
        else if (published)
          {...left, sup: "Backoff", until: st.now + BACKOFF, behind: "leave",
            ev: {...event("leave", "Wake"), ok: published}}
        else {...left, sup: "HandingOver", handing: st.child, triesLeft: TRIES - 1, until: st.now + BACKOFF,
          behind: "leave", ev: {...event("leave", "Publish"), ok: published}}
    }
  }
  /// One publish try of the unpublished final status: the cell takes it or refuses it. A taken status and
  /// the last refused try close the hand-over into the backoff; any other refusal leaves the next try.
  action handOver(accepted: bool): bool = {
    val closed = accepted or st.triesLeft == 0
    val res = if (accepted) "Accepted" else if (closed) "Abandoned" else "Publish"
    all {counted, st.handing != 0,
      st' = {...st,
        cell: if (accepted) {inc: st.handing, phase: "Parked"} else st.cell,
        replaced: st.replaced or (accepted and st.cell.inc > st.handing),
        handed: if (accepted) st.handing else st.handed,
        sup: if (closed) "Backoff" else st.sup,
        handing: if (closed) 0 else st.handing,
        triesLeft: if (closed) 0 else st.triesLeft - 1,
        ev: {...event("handOver", res), ok: accepted}}
    }
  }
  /// A stop request: forwarded to a running incarnation, and an exit at once where none runs, which
  /// abandons a pending hand-over. A supervisor that forwarded one or exited keeps.
  action stop = all {counted,
    st' = if (st.sup == "Running") {...st, sup: "Stopping", ev: event("stop", "Forward")}
      else if (st.sup == "Stopping" or st.sup == "Stopped") {...st, ev: event("stop", "None")}
      else {...st, sup: "Stopped", handing: 0, triesLeft: 0, ev: event("stop", "Exit")}
  }
  /// No accepted hand-over stored a final status over an untaken status of a later incarnation.
  val finalNeverReplacesSuccessor = not(st.replaced)
  val oneAtATime = st.running <= 1
  /// No incarnation published a `Serving` status, or left with a final status, ahead of its `Starting` one.
  val startingFirst = not(st.early)
  /// The agent took no status of an incarnation below the one its row holds.
  val takenInOrder = not(st.late)
  val safety = finalNeverReplacesSuccessor and oneAtATime and startingFirst and takenInOrder
  val witnessFirstStart = st.ev.res == "Start" and st.behind == "none"
  val witnessZeroTick = st.ev.act == "tick" and st.ev.res == "None" and st.sup == "Idle"
  val witnessWake = st.ev.act == "tick" and st.ev.res == "Wake"
  val witnessTickKeeps = st.ev.act == "tick" and st.ev.res == "None" and st.sup == "HandingOver"
  val witnessAnnounced = st.ev.act == "announce"
  val witnessServed = st.ev.act == "serve"
  val witnessTaken = st.ev.res == "Kept"
  val witnessKilled = st.ev.act == "kill" and st.ev.res == "Wake"
  val witnessLeftPublished = st.ev.act == "leave" and st.ev.res == "Wake"
  val witnessLeftUnpublished = st.ev.act == "leave" and st.ev.res == "Publish"
  val witnessAccepted = st.ev.res == "Accepted"
  val witnessRetried = st.ev.act == "handOver" and st.ev.res == "Publish"
  val witnessAbandoned = st.ev.res == "Abandoned"
  val witnessRestartBehindKill =
    st.sup == "Running" and st.behind == "kill" and st.agent == {inc: st.child, phase: "Starting"}
  /// The direct successor of an incarnation whose final status an accepted publish try stored publishes
  /// `Starting` while the agent's row holds that final status.
  val witnessStartingBehindHandOver =
    st.ev.act == "announce" and st.handed == st.child - 1 and st.agent == {inc: st.handed, phase: "Parked"}
  /// A `Starting` publication replaces an untaken status of an earlier incarnation in the cell.
  val witnessUntakenReplaced =
    st.ev.act == "announce" and st.covered != 0 and st.covered < st.child
  val witnessForwarded = st.ev.res == "Forward"
  val witnessStopKeeps = st.ev.act == "stop" and st.ev.res == "None"
  val witnessStoppedAtOnce = st.ev.act == "stop" and st.ev.res == "Exit"
  val witnessStoppedBehindKill = st.ev.act == "kill" and st.ev.res == "Exit"
  val witnessStoppedBehindLeave = st.ev.act == "leave" and st.ev.res == "Exit"
  action step = {
    nondet dt = Set(0, 1).oneOf()
    nondet ok = Set(true, false).oneOf()
    any {tick(dt), announce, serve, take, kill, leave(ok), handOver(ok), stop}
  }
}
