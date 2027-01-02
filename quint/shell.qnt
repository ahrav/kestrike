/// The protocol of the hosted client's shell around its completion table: ONE TERMINAL, `Table::stop` and
/// `Table::contain` of `crates/kestrike/src/net/driver/table.rs`, THE DEADLINE IS THE CALLER'S of
/// `crates/kestrike/src/native/hosted/lock.rs`, WAKE FIRST, THEN HOLD of
/// `crates/kestrike/src/native/hosted/contained.rs` and `Runtime::stop` of
/// `crates/kestrike/src/native/hosted/runtime.rs`. Two callers of two requests each share a table of one entry
/// with one polling side, and the environment takes one stop, which a containment may end, or one
/// containment. Each step is one call of a caller (`submit`, `take`), one caller's deadline (`expire`), one
/// act of the polling side (`start`, `publish`, `stall`, `leave`), one half of a stop (`close`, `settle`), a
/// containment's section (`contain`) or the supervisor's hold behind it (`hold`).
module shell {
  const BOUND: int
  /// A request: its terminal, `NONE` while it has none, the count of terminals written for it, and whether
  /// its caller's wait returned for it.
  type Request = {term: str, writes: int, answered: bool}
  /// The last action with its outcome.
  type Event = {act: str, res: str}
  /// `done` is each caller's count of requests refused or answered, so caller `c` submits request
  /// `c * EACH + done(c)` next. `holds` is the request the entry holds, from its submit to its caller's take,
  /// and `drives` the request the polling side started and owes a result for, each `NO` where there is none.
  /// `poll` is the polling side: `Running`, `Parked` where it takes no step for good, or `Ended`. `closed`
  /// is whether admission is closed, `contained` whether the shell is contained, and `ended` whether the
  /// stop's section or a containment's has run.
  type State = {
    done: int -> int, reqs: int -> Request, holds: int, drives: int, poll: str,
    closed: bool, contained: bool, ended: bool, ev: Event
  }
  var st: State
  var turn: int
  pure val CALLERS = Set(0, 1)
  pure val EACH = 2
  pure val REQUESTS = Set(0, 1, 2, 3)
  pure val POLLS = Set("Running", "Parked", "Ended")
  pure val NO = -1
  pure val NONE = ""
  pure def event(act: str, res: str): Event = {act: act, res: res}
  /// Whether caller `c` waits on its ticket in `s`: a caller waits from its taken submit to its take.
  pure def waits(s: State, c: int): bool = s.holds != NO and s.holds / EACH == c
  /// Whether caller `c` waits in `s` on a request that has no terminal.
  pure def pending(s: State, c: int): bool = waits(s, c) and s.reqs.get(s.holds).term == NONE
  /// THE DEADLINE IS THE CALLER'S: the guard of caller `c`'s deadline step in `s`. It reads the caller's wait
  /// and its request's terminal, and nothing of the polling side.
  pure def due(s: State, c: int): bool = pending(s, c)
  /// ONE TERMINAL: `outcome` is request `r`'s terminal where it has none, which wakes the caller that waits
  /// on it, and is dropped behind a terminal.
  pure def ended(s: State, r: int, outcome: str): State =
    if (s.reqs.get(r).term != NONE) s
    else {...s, reqs: s.reqs.setBy(r, q => {...q, term: outcome, writes: q.writes + 1})}
  /// The stop's section and a containment's: admission is closed, and the request that has no terminal ends
  /// `outcome`. A request that has none is the one the entry holds, which its caller waits on.
  pure def section(s: State, outcome: str): State = {
    val closed = {...s, closed: true, ended: true}
    if (s.holds != NO) ended(closed, s.holds, outcome) else closed
  }
  action init = all {
    st' = {done: CALLERS.mapBy(c => 0), reqs: REQUESTS.mapBy(r => {term: NONE, writes: 0, answered: false}),
      holds: NO, drives: NO, poll: "Running", closed: false, contained: false, ended: false,
      ev: event("init", "")},
    turn' = 0
  }
  action tick = all {turn < BOUND, turn' = turn + 1}
  /// Caller `c` submits its next request. A contained shell refuses it `Contained` and a closed admission
  /// `Stopped`, each ahead of `Busy`, the answer of an entry that holds a request or is owed a result. A
  /// refusal starts no request, and a taken submit leaves the caller waiting on its ticket.
  action submit(c: int): bool = {
    val cause = if (st.contained) "Contained" else if (st.closed) "Stopped"
      else if (st.holds != NO or st.drives != NO) "Busy" else "Taken"
    all {tick, not(waits(st, c)), st.done.get(c) < EACH,
      st' = if (cause == "Taken") {...st, holds: c * EACH + st.done.get(c), ev: event("submit", cause)}
        else {...st, done: st.done.setBy(c, n => n + 1), ev: event("submit", cause)}
    }
  }
  /// Caller `c`'s wait returns with its request's terminal, and the entry holds the request no more.
  action take(c: int): bool = all {tick, waits(st, c), st.reqs.get(st.holds).term != NONE,
    st' = {...st, reqs: st.reqs.setBy(st.holds, q => {...q, answered: true}),
      done: st.done.setBy(c, n => n + 1), holds: NO, ev: event("take", st.reqs.get(st.holds).term)}
  }
  /// Caller `c`'s wait reaches its deadline on the caller's own clock and writes `Expired`.
  action expire(c: int): bool = all {tick, due(st, c),
    st' = {...ended(st, st.holds, "Expired"), ev: event("expire", "Expired")}
  }
  /// The polling side starts the queued request. Once admission is closed it starts nothing.
  action start = all {tick, st.poll == "Running", not(st.closed), st.holds != NO, st.drives == NO,
    st.reqs.get(st.holds).term == NONE,
    st' = {...st, drives: st.holds, ev: event("start", "Driven")}
  }
  /// The polling side publishes the result of the request it drives and owes nothing more for it in the
  /// model. The code's polling side still owes the entry's retirement behind the terminal.
  action publish = all {tick, st.poll == "Running", st.drives != NO,
    st' = {...ended(st, st.drives, "Complete"), drives: NO,
      ev: event("publish", if (st.reqs.get(st.drives).term == NONE) "Complete" else "Dropped")}
  }
  /// The polling side stalls in a call that does not return, as a recovery of the port in place or a step
  /// of the release can, and takes no further step. A watchdog bounds a recovery and the release's watched
  /// steps, from the registration's undo to the environment's finish, and its expiry is a `contain`. The
  /// release's stop of the port and its pools' release stand ahead of that watchdog: a stall there has
  /// none, and each waiting caller returns at its own deadline. NOT KEPT in that last sentence: the
  /// worker of the teardown watchdog is reserved ahead of the start's first stage, and its deadline runs
  /// over the release's stages from its first, the port's stop and the pools' release among them, through
  /// the checkpoint of the environment's finish, and from the hosted body's hand-back of its port, or from
  /// the body's unwind, where the body begins it. A stall in a turn of the request driver, in an
  /// acquisition stage or behind the finish's checkpoint has none.
  action stall = all {tick, st.poll == "Running", not(st.contained),
    st' = {...st, poll: "Parked", ev: event("stall", "Parked")}
  }
  /// The polling side's thread ends behind the close of admission, whatever its release returned.
  action leave = all {tick, st.poll == "Running", st.closed,
    st' = {...st, poll: "Ended", ev: event("leave", "Ended")}
  }
  /// A stop begins: admission closes, and the stop waits for the polling side's end or for a containment.
  action close = all {tick, not(st.closed), st' = {...st, closed: true, ev: event("close", "Closed")}}
  /// The stop's second half, behind the polling side's end. A proven stop of the port ends the request that
  /// has no terminal `Stopped`. An unproven one contains the shell, which ends it `Contained`.
  action settle(proven: bool): bool = all {tick, st.closed, not(st.ended), st.poll == "Ended",
    st' = if (proven) {...section(st, "Stopped"), ev: event("settle", "Stopped")}
      else {...section({...st, contained: true}, "Contained"), ev: event("settle", "Contained")}
  }
  /// A containment, from whichever thread contains: a watchdog's over a stalled polling side, or the polling
  /// side's own. The polling side contains behind a turn's unwind. It contains once where a stop loses its
  /// leased port, and a later stop of the lost port asks nothing again: in its release, in the drop of a
  /// port that its unwinding thread still held started, in a recovery of the port while it serves, whose
  /// watchdog is read around each stop and not during it, and in the hand-back of a burst that is still
  /// quarantined, which stops the port only where the recovery's watch has not expired. And behind the end
  /// of its bring-up's call, by a return with no stop of a port proven or by a caught unwind outside a
  /// turn, it contains where its network function is still in reach and its rig holds no starter's hold; a
  /// rig that holds one arms it there and tells no containment. One section sets the flag, closes admission
  /// and ends the request that has no terminal `Contained`.
  action contain = all {tick, not(st.ended), st.poll != "Ended",
    st' = {...section({...st, contained: true}, "Contained"), ev: event("contain", "Contained")}
  }
  /// WAKE FIRST, THEN HOLD: the supervisor holds the polling side for good behind a containment's section
  /// alone.
  action hold = all {tick, st.contained, st.poll == "Running",
    st' = {...st, poll: "Parked", ev: event("hold", "Parked")}
  }
  /// No request got a second terminal, so a written terminal stands as written, and each request whose
  /// caller's wait returned has its terminal.
  val oneTerminal = REQUESTS.forall(r =>
    st.reqs.get(r).writes <= 1 and (st.reqs.get(r).answered implies st.reqs.get(r).term != NONE))
  /// Once the stop's section or a containment's has run, no caller waits on a request that has no terminal.
  val noWaiterAfterStop = st.ended implies CALLERS.forall(c => not(pending(st, c)))
  /// The deadline step of a caller that waits on a request with no terminal is enabled, and stays enabled
  /// under each state of the polling side. `due` is `pending`, which reads nothing of the polling side, so
  /// this holds by the definition of `due` in every state. The evidence that the deadline is the caller's
  /// is `witnessExpiredParked` and `witnessExpiredEnded`.
  val deadlineEnabled = CALLERS.forall(c => pending(st, c) implies POLLS.forall(p => due({...st, poll: p}, c)))
  val safety = oneTerminal and noWaiterAfterStop and deadlineEnabled
  /// Whether the last action was `act` and left the request a caller waits on with the terminal `outcome`.
  def left(act: str, outcome: str): bool =
    st.ev.act == act and st.holds != NO and st.reqs.get(st.holds).term == outcome
  val witnessTaken = st.ev.res == "Taken"
  val witnessBusy = st.ev.res == "Busy"
  val witnessRefusedStopped = st.ev.act == "submit" and st.ev.res == "Stopped"
  val witnessRefusedContained = st.ev.act == "submit" and st.ev.res == "Contained"
  val witnessComplete = st.ev.act == "take" and st.ev.res == "Complete"
  /// A result the polling side publishes behind a terminal is dropped.
  val witnessDropped = st.ev.res == "Dropped"
  val witnessExpiredParked = st.ev.act == "expire" and st.poll == "Parked"
  val witnessExpiredEnded = st.ev.act == "expire" and st.poll == "Ended"
  /// A proven stop ends a request `Stopped` while its caller waits on it.
  val witnessStopped = left("settle", "Stopped")
  /// An unproven stop ends a request `Contained` while its caller waits on it.
  val witnessUnproven = left("settle", "Contained")
  /// A containment ends a request `Contained` while its caller waits on it.
  val witnessContained = left("contain", "Contained")
  /// A containment ends the request of a caller that waits while the polling side takes no step.
  val witnessContainedStalled = witnessContained and st.poll == "Parked"
  val witnessHeld = st.ev.act == "hold"
  /// A caller's wait returns `Contained` while the polling side takes no step.
  val witnessAnsweredContained = st.ev.act == "take" and st.ev.res == "Contained" and st.poll == "Parked"
  /// A caller reads a published terminal behind a containment.
  val witnessReadBehindContainment = witnessComplete and st.contained
  /// Every request of both callers is answered with a published terminal.
  val witnessAllComplete = REQUESTS.forall(r => st.reqs.get(r).answered and st.reqs.get(r).term == "Complete")
  action step = {
    nondet c = CALLERS.oneOf()
    nondet proven = Set(true, false).oneOf()
    any {submit(c), take(c), expire(c), start, publish, stall, leave, close, settle(proven), contain, hold}
  }
}
