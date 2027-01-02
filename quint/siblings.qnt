/// Two owners that share one NVMe controller in one process. Each owner has a range of the drive's units for
/// itself and serves it in tenures, and the holder of the controller disables it and ends the process. Each step
/// is one start of a tenure (`start`), one accepted write (`submit`), one landing of a write on its unit
/// (`land`), one completion of a write (`complete`), one admitted hit (`hit`), one stop of an owner (`stop`),
/// one turn of an owner behind a loss or a disable (`poll`), one owner's end of its native calls (`giveUp`), the
/// end of the holder's bound for a range (`overdue`), one store by the driver of an earlier tenure (`outlived`),
/// a loss of the controller (`lose`), the holder's disable (`disable`), the holder's finding that an owner does
/// not give up (`keep`), the process's own end (`end`), a kill (`kill`) or the connect of the next process
/// (`connect`). An owner that takes no further step stands for a stuck thread.
module siblings {
  const BOUND: int
  /// A write that can still land: the command slot `id` of its range, the tenure that submitted it, the unit
  /// it lands on, whether it has landed, and whether it has a completion: one that the drive posted with an
  /// error, or one that the driver made up. A completion that the drive posted with success takes the write
  /// out of its range's table: by the premise COMPLETED-LANDS-NO-LATER such a write has landed and lands no
  /// more.
  type Write = {id: int, tenure: int, unit: int, landed: bool, done: bool}
  /// One range. `owner` is "down", "serving", "stopping" (it admits nothing new and may still call the
  /// driver) or "quiet" (it has given up its native calls). `word` is the phase that the holder reads for the
  /// range: the state that the owner last stored, or "overdue", which the holder stores once its bound for the
  /// range passed. `tenure` numbers the range's latest tenure, 0 ahead of the first, and the word names it
  /// beside the phase. `owed` counts the writes that this process accepted for the range and that have no
  /// completion posted with success. `writes` holds the range's writes that can still land. `heard` and
  /// `ended` are history the invariants read: whether the owner took a turn behind a loss while it served,
  /// and the tenure that the last disable or reset found.
  type Range = {owner: str, word: str, tenure: int, owed: int, writes: Set[Write], heard: bool, ended: int}
  /// `ctrl` is the controller: "up", "lost" (its failure flag is set) or "disabled", which clears that flag.
  /// `proc` is the process: "running", "kept" or "ended". `restarts` counts the connects. `last` is how the
  /// last process ended: "none", "own", "kill" or "cut", a kill that found a write able to land. `late`,
  /// `strayed`, `deaf`, `called` and `open` are history the invariants read.
  type State = {
    ranges: int -> Range, ctrl: str, proc: str, restarts: int, last: str,
    late: bool, strayed: bool, deaf: bool, called: bool, open: bool
  }
  var st: State
  var turn: int
  pure val RANGES = Set(0, 1)
  pure val SLOTS = Set(0, 1)
  pure val TENURES = 3
  pure val RESTARTS = 1
  pure val DOWN: Range = {owner: "down", word: "down", tenure: 0, owed: 0, writes: Set(), heard: false, ended: 0}
  def rng(r: int): Range = st.ranges.get(r)
  def alive: bool = st.proc != "ended"
  /// The owner's thread, or the holder in the place of a thread that ended, may call the driver on the
  /// range's queue pairs.
  def calls(r: int): bool = rng(r).owner == "serving" or rng(r).owner == "stopping"
  /// The holder reads that the range's owner submits no more, and each write the process accepted for the range
  /// has a completion that the drive posted with success.
  def drained(r: int): bool = rng(r).word != "serving" and rng(r).owed == 0
  /// The holder's two readings of the words. The owner of an overdue range has not given up.
  def noneServes: bool = RANGES.forall(r => rng(r).word != "serving")
  def allGaveUp: bool = RANGES.forall(r => rng(r).word != "stopping" and rng(r).word != "overdue")
  def anyOpen: bool = RANGES.exists(r => rng(r).writes.size() > 0)
  action init = all {
    st' = {ranges: RANGES.mapBy(_ => DOWN), ctrl: "up", proc: "running", restarts: 0, last: "none",
      late: false, strayed: false, deaf: false, called: false, open: false},
    turn' = 0
  }
  action counted = all {turn < BOUND, turn' = turn + 1}
  /// The range's next tenure opens on a controller that is up, for a range whose word reads "down" or "quiet",
  /// once the range is drained. The disable in a connect ends each write and the next process
  /// counts from zero, so a range is drained behind it.
  action start(r: int): bool = all {counted, st.proc == "running", st.ctrl == "up",
    rng(r).word == "down" or rng(r).word == "quiet",
    drained(r), rng(r).tenure < TENURES,
    st' = {...st, ranges: st.ranges.setBy(r, old =>
      {...old, owner: "serving", word: "serving", tenure: old.tenure + 1, heard: false})}
  }
  /// The serving owner submits one write of its tenure on its range's unit, in the lowest free slot, and the
  /// controller accepts it.
  action submit(r: int): bool = {
    val free = SLOTS.filter(i => not(rng(r).writes.exists(w => w.id == i)))
    val slot = if (free.contains(0)) 0 else 1
    all {counted, alive, st.ctrl == "up", rng(r).owner == "serving", free.size() > 0,
      st' = {...st, ranges: st.ranges.setBy(r, old => {...old, owed: old.owed + 1,
        writes: old.writes.union(Set({id: slot, tenure: old.tenure, unit: r, landed: false, done: false}))})}
    }
  }
  /// The write in slot `i` of range `r` lands on its unit, as it can at any step while the table holds it,
  /// behind a kill as well. A landing behind the start of a later tenure of the range, and a landing on a
  /// unit of the other range, are history `tenuresLandInOrder` and `writesStayInRange` read.
  action land(r: int, i: int): bool = {
    val own = rng(r).writes.filter(w => w.id == i)
    all {counted, own.size() > 0,
      st' = {...st,
        late: st.late or own.exists(w => w.tenure < rng(r).tenure),
        strayed: st.strayed or own.exists(w => w.unit != r),
        ranges: st.ranges.setBy(r, old =>
          {...old, writes: old.writes.map(w => if (w.id == i) {...w, landed: true} else w)})}
    }
  }
  /// The write in slot `i` of range `r` takes its one completion. With "success" the drive posted it for a
  /// write that has landed, and a poll on the range's pairs read it: the write leaves the table and the
  /// range owes one fewer. With "error" the drive posted an error status, which such a poll read. With
  /// "madeup" the driver made the completion up, at a removal of the controller or at the free of the pair
  /// of an owner that stopped. A write with an error or a made-up completion stays in the table and stays
  /// owed, since it can still land.
  action complete(r: int, i: int, kind: str): bool = {
    val own = rng(r).writes.filter(w => w.id == i and not(w.done))
    val posted = kind != "madeup" and st.ctrl == "up" and calls(r)
    val made = kind == "madeup" and (st.ctrl == "lost" or rng(r).owner != "serving")
    val counts = kind == "success"
    all {counted, alive, own.size() > 0, posted or made, kind == "success" implies own.forall(w => w.landed),
      st' = {...st, ranges: st.ranges.setBy(r, old => {...old,
        owed: if (counts) old.owed - 1 else old.owed,
        writes: if (kind == "success") old.writes.exclude(own)
          else old.writes.map(w => if (w.id == i) {...w, done: true} else w)})}
    }
  }
  /// The serving owner admits one hit. A hit behind the owner's turn behind a loss is history
  /// `lossReachesEvery` reads.
  action hit(r: int): bool = all {counted, alive, rng(r).owner == "serving",
    st' = {...st, deaf: st.deaf or rng(r).heard}
  }
  /// The serving owner stops: by a planned stop, or by the end of its thread at any cut, with writes open,
  /// behind which the holder polls the range's pairs in the owner's place. An overdue word stays overdue.
  action stop(r: int): bool = all {counted, alive, rng(r).owner == "serving",
    st' = {...st, ranges: st.ranges.setBy(r, old =>
      {...old, owner: "stopping", word: if (old.word == "serving") "stopping" else old.word})}
  }
  /// One turn of an owner that may call the driver, on a controller that is lost or disabled; a turn on a
  /// controller that is up changes nothing the model holds. The turn's poll is a call to the driver and reads
  /// the controller's flag: behind a loss a serving owner stops. A submit and a posted completion need a
  /// controller that is up, so the poll is the one call the model holds behind a disable, and such a call is
  /// history `disableWaitsForEvery` reads. The turn stores no phase.
  action poll(r: int): bool = {
    val lost = st.ctrl == "lost" and rng(r).owner == "serving"
    all {counted, alive, calls(r), st.ctrl != "up",
      st' = {...st, called: st.called or st.ctrl == "disabled",
        ranges: st.ranges.setBy(r, old =>
          {...old, heard: old.heard or lost, owner: if (lost) "stopping" else old.owner})}
    }
  }
  /// A stopping owner gives up its native calls, drained or not. The owner that a kept process holds never
  /// does.
  action giveUp(r: int): bool = all {counted, st.proc == "running", rng(r).owner == "stopping",
    st' = {...st, ranges: st.ranges.setBy(r, old => {...old, owner: "quiet", word: "quiet"})}
  }
  /// The holder's bound for a range passes while its word reads "serving" or "stopping". The model holds no
  /// time, so the bound passes at any step. The owner's own state stays: it may still serve, and it may still
  /// call the driver until it gives up its native calls.
  action overdue(r: int): bool = all {counted, st.proc == "running",
    rng(r).word == "serving" or rng(r).word == "stopping",
    st' = {...st, ranges: st.ranges.setBy(r, old => {...old, word: "overdue"})}
  }
  /// The driver of the tenure before the range's latest one, which this process still holds, stores that it has
  /// given up its native calls. A store holds only where the word names the driver's own tenure, so this one
  /// moves nothing.
  action outlived(r: int): bool = {
    val own = rng(r).tenure - 1
    all {counted, alive, own > rng(r).ended,
      st' = {...st, ranges: st.ranges.setBy(r, old =>
        {...old, word: if (own == old.tenure) "quiet" else old.word})}
    }
  }
  /// The controller fails or is removed, which sets the flag that each owner's poll reads.
  action lose = all {counted, alive, st.ctrl == "up", st' = {...st, ctrl: "lost"}}
  /// The holder disables the controller once it reads that no owner serves and that every owner has given up its
  /// native calls.
  /// The disable clears the failure flag and ends every tenure. By the premise STOPPED-ENDS-LANDING of
  /// `docs/storage-assumptions.md` it ends each write that can still land, as the disable in a connect does.
  /// The completions the driver makes up for those writes lower no range's `owed`.
  action disable = all {counted, st.proc == "running", st.ctrl != "disabled", noneServes, allGaveUp,
    st' = {...st, ctrl: "disabled",
      ranges: RANGES.mapBy(r => {...rng(r), writes: Set(), ended: rng(r).tenure})}
  }
  /// An owner has not given up its native calls once the holder's bound for its range passed: the process is kept,
  /// beside a sibling that still serves as well, and a kill alone ends it.
  action keep = all {counted, st.proc == "running", RANGES.exists(r => rng(r).word == "overdue"),
    st' = {...st, proc: "kept"}
  }
  /// The process ends by itself, behind the disable alone. A write that can still land at that end is
  /// history `noEndWithOpenCommand` reads.
  action end = all {counted, st.proc == "running", st.ctrl == "disabled",
    st' = {...st, proc: "ended", last: "own", open: st.open or anyOpen}
  }
  /// A kill ends the process at any step, with its writes still able to land.
  action kill = all {counted, alive,
    st' = {...st, proc: "ended", last: if (anyOpen) "cut" else "kill"}
  }
  /// The next process connects. The disable in the connect ends each write that can still land and every
  /// tenure: both ranges are down, and the process has accepted nothing.
  /// Where a start's proof under a mark of the running boot has made the first disable behind the kill, the connect
  /// makes none. The step stays the connect, and the writes are taken to be over by it from the proof's disable. That
  /// either one ends those writes is the premise STOPPED-ENDS-LANDING, an assumption.
  action connect = all {counted, st.proc == "ended", st.restarts < RESTARTS,
    st' = {...st, proc: "running", ctrl: "up", restarts: st.restarts + 1,
      ranges: RANGES.mapBy(r =>
        {...rng(r), owner: "down", word: "down", owed: 0, writes: Set(), heard: false, ended: rng(r).tenure})}
  }
  /// No write of a tenure landed in a range behind the start of a later tenure of the range, and so behind
  /// none of that tenure's submits.
  val tenuresLandInOrder = not(st.late)
  /// Each write landed in the range of the owner that submitted it.
  val writesStayInRange = not(st.strayed)
  /// No owner serves in a tenure that a disable or a reset has ended.
  val resetEndsEveryTenure =
    RANGES.forall(r => rng(r).owner == "serving" implies rng(r).tenure > rng(r).ended)
  /// No owner admitted a hit behind its first turn behind a loss.
  val lossReachesEvery = not(st.deaf)
  /// No owner called the driver behind the disable, which clears the flag that its polls read.
  val disableWaitsForEvery = not(st.called)
  /// The process's own end found no write that can still land.
  val noEndWithOpenCommand = not(st.open)
  val safety = tenuresLandInOrder and writesStayInRange and resetEndsEveryTenure and lossReachesEvery
    and disableWaitsForEvery and noEndWithOpenCommand
  /// Range 0 serves its second tenure beside a sibling that serves its first tenure in the first process.
  val witnessRestartBesideSibling = st.restarts == 0 and rng(0).owner == "serving" and rng(0).tenure == 2
    and rng(1).owner == "serving" and rng(1).tenure == 1
  /// The process ended by itself, behind the disable, beside a range that had not drained.
  val witnessEndBehindUndrained =
    st.proc == "ended" and st.last == "own" and RANGES.exists(r => rng(r).owed > 0)
  /// Both ranges serve behind the connect that followed a kill with a write able to land.
  val witnessTenuresBehindCut =
    st.proc == "running" and st.last == "cut" and RANGES.forall(r => rng(r).owner == "serving")
  val witnessLossFindsBoth = st.ctrl == "lost" and RANGES.forall(r => rng(r).owner == "serving")
  /// The process is kept beside an owner that has not given up and one that has.
  val witnessKept = st.proc == "kept" and RANGES.exists(r => rng(r).owner == "stopping")
    and RANGES.exists(r => rng(r).owner == "quiet")
  /// Both ranges serve behind the connect that followed the process's own end.
  val witnessServesBehindOwnEnd =
    st.proc == "running" and st.last == "own" and RANGES.forall(r => rng(r).owner == "serving")
  action step = any {
    nondet r = RANGES.oneOf()
    nondet i = SLOTS.oneOf()
    nondet kind = Set("success", "error", "madeup").oneOf()
    any {start(r), submit(r), land(r, i), complete(r, i, kind), hit(r), stop(r), poll(r), giveUp(r), overdue(r),
      outlived(r), lose, disable, keep, end, kill, connect}
  }
}
