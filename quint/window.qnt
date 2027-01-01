/// The client's receive window for one GET and the wire slot behind its `Complete`: three fragments
/// through a window of two, the manifest the first fragment that fits binds, the fragments held, handed
/// out and released, the request's one outcome, the final ACK in the record the client keeps of the
/// ended request, the GET of the slot's next request and the owner's record with its retries. Each
/// step is one call on the fetch core, one frame of the owner or one of the owner's timers, with the
/// result the call shows. A caller that lends its memory takes the steps of `stepInto`: the client
/// writes a fragment's body into the caller's range of that fragment while it computes the frame's
/// tag, ahead of the verdict, and the caller reads a range only behind a lease that says copied.
/// `stepEmpty` adds the owner's answer to the GET of an object of no byte: one DATA frame of no fragment.
module window {
  const BOUND: int
  type Event = {act: str, res: str, idx: int, tag: str}
  type Request = {
    manifest: str, base: int, handed: int, granted: int, advertised: int, ackedBase: int, seenTo: int,
    burst: int, held: int -> str, leases: Set[int], released: int, outcome: str, getDue: bool,
    ackDue: bool, cancelDue: str, closed: bool, foreign: bool,
    dest: int -> str, copied: Set[int], aimed: Set[Aim],
    ev: Event
  }
  /// A DATA frame of fragment `idx` naming manifest `tag` whose body stands in the caller's range ahead of
  /// its verdict; `ok` says whether it passes its tag and its session's check.
  type Aim = {idx: int, tag: str, ok: bool}
  /// The wire slot behind `Complete`. `kept` is the record the client keeps of the ended request: its
  /// final ACK `waiting` out the gap wait, `due`, or `sent` with the record standing. `next` is the
  /// slot's next request: `none`, admitted with its GET `due`, its GET `handed` to the transport and lost,
  /// so that it is due again, or `bound` at the owner. `record` is the owner's record of the request:
  /// `serving`, then `awaits` the final ACK, then what ended it: `ack`, `get`, `ladder` or `session`.
  /// `age` counts the client's polls behind the outcome while the owner awaits the ACK, `lost` the frames
  /// refused, lost or held back among them, `rung` the owner's retries and `retryAt` the age at which the
  /// next one is due. `late` is a final ACK the link holds back. `ack` is the last ACK that reached the
  /// owner behind the outcome.
  type Slot = {
    kept: str, next: str, record: str, rung: int, retryAt: int, age: int, lost: int, late: bool, ack: Ack
  }
  /// `names` is the request whose generation the ACK carries and `reached` the request whose record took the
  /// frame, or nothing where the slot dropped it. A request is the slot's `former` one or its `next` one.
  type Ack = {names: str, reached: str}
  var r: Request
  var w: Slot
  var turn: int
  /// The fragments of either manifest and the window's width.
  pure val N = 3
  pure val W = 2
  pure val FRAGS = Set(0, 1, 2)
  /// The owner's retries behind a receipt it awaits, and the client's polls between two of them.
  pure val RUNGS = 2
  pure val RETRY = 2
  /// The polls within which the final ACK leaves by itself: the gap wait and the poll that sends it.
  pure val QUIET = 2
  /// What a range holds of a frame that fails its check; an empty text stands for zeros.
  pure val UNCHECKED = "?"
  /// The manifest of an object of no byte, and the fragments a manifest counts.
  pure val EMPTY = "Empty"
  pure def count(m: str): int = if (m == EMPTY) 0 else N
  pure def event(act: str, res: str, idx: int, tag: str): Event = {act: act, res: res, idx: idx, tag: tag}
  pure def undecided(s: Request): bool = s.outcome == "none"
  pure def live(s: Request): bool = not(s.closed)
  pure def bound(s: Request): bool = s.manifest != ""
  pure def owed(s: Request): bool = bound(s) and s.base < count(s.manifest)
  /// Every granted fragment arrived and awaits the application's release.
  pure def heldBack(s: Request): bool = owed(s) and s.base == s.granted
  /// The advertised grant admits at most one burst beyond the highest fragment received.
  pure def creditLow(s: Request): bool = {
    val room = if (s.advertised > s.seenTo) s.advertised - s.seenTo else 0
    room <= s.burst
  }
  pure def has(s: Request, i: int): bool = s.held.keys().contains(i)
  /// The receipt base after it moves over the contiguous fragments held below the grant.
  pure def reach(s: Request): int = {
    val end = if (N < s.granted) N else s.granted
    val one = if (s.base < end and has(s, s.base)) s.base + 1 else s.base
    val two = if (one > s.base and one < end and has(s, one)) one + 1 else one
    if (two > one and two < end and has(s, two)) two + 1 else two
  }
  pure def advanced(s: Request): Request =
    if (bound(s) and reach(s) > s.base) {...s, base: reach(s), ackDue: true} else s
  /// The outcome of a request whose base reached the fragment count: `Complete`, with the final ACK
  /// in the kept record.
  pure def settled(s: Request): Request =
    if (undecided(s) and bound(s) and s.base == N) {...s, outcome: "Complete", ackDue: false} else s
  /// The end of an undecided request: the status's outcome before any fragment was handed out and
  /// `Incomplete` after, with the fragments not handed out returned.
  pure def finished(s: Request, outcome: str, cancel: str): Request =
    if (not(live(s)) or not(undecided(s))) s
    else {...s, outcome: if (s.handed > 0) "Incomplete" else outcome, cancelDue: cancel, getDue: false,
      ackDue: false, held: Map()}
  /// The grant the next poll folds in: the initial window and one per released lease.
  pure def folded(s: Request): Request = {
    val grant = W + s.released
    val raised = if (live(s) and undecided(s) and grant > s.granted) {...s, granted: grant} else s
    if (live(s) and undecided(s))
      {...raised, ackDue: raised.ackDue or (owed(raised) and creditLow(raised) and raised.granted > raised.advertised)}
    else raised
  }
  /// The frame the next poll sends: a live request's CANCEL, its GET until a fragment binds the
  /// manifest or its ACK, then the kept record's final ACK once it is due, then the GET of the slot's
  /// next request.
  pure def frame(s: Request, k: Slot): str =
    if (live(s) and s.cancelDue != "") "cancel" else if (live(s) and s.getDue) "get"
    else if (live(s) and bound(s) and s.ackDue) "ack" else if (k.kept == "due") "final"
    else if (k.next == "due" or k.next == "handed") "next" else "none"
  pure def awaits(k: Slot): bool = k.record == "awaits"
  /// The kept record owes its final ACK.
  pure def owes(k: Slot): bool = k.kept == "waiting" or k.kept == "due"
  /// A frame the transport refused or the link lost or held back, counted while the owner awaits the ACK.
  pure def missed(k: Slot): Slot = if (awaits(k)) {...k, lost: k.lost + 1} else k
  /// An owner's frame names the kept record: its final ACK is due at once.
  pure def drawn(k: Slot): Slot = if (k.kept == "") k else {...k, kept: "due"}
  pure def drew(k: Slot): str = if (k.kept == "waiting") "drawn" else if (k.kept == "sent") "again" else "dropped"
  /// The request whose generation the owner's slot holds.
  pure def holder(k: Slot): str = if (k.next == "bound") "next" else "former"
  /// The request whose record the owner's slot gives an ACK that names request `names`: a slot that holds
  /// another generation drops the frame.
  pure def routed(k: Slot, names: str): str = if (holder(k) == names) holder(k) else ""
  /// The final ACK reaches the owner, whose record of the request takes it while it awaits it.
  pure def acked(k: Slot): Slot = {
    val reached = routed(k, "former")
    {...k, ack: {names: "former", reached: reached},
      record: if (reached == "former" and awaits(k)) "ack" else k.record}
  }
  pure def ackRead(k: Slot): str =
    if (routed(k, "former") != "former") "older" else if (awaits(k)) "ack" else "replay"
  /// The slot's next GET reaches the owner: it ends the record the slot binds and binds the next request.
  pure def superseded(k: Slot): Slot = {...k, next: "bound", record: if (awaits(k)) "get" else k.record}
  /// A poll hands the slot's next GET to the transport: the client drops the kept record, and the GET
  /// reaches the owner unless the link holds it back.
  pure def handedOver(k: Slot, lands: bool): Slot = {
    val s = {...k, next: "handed", kept: ""}
    if (lands) superseded(s) else missed(s)
  }
  /// The slot behind a poll that sent `kind` or was refused it: one more poll behind the outcome. The
  /// final ACK and the next GET reach the owner in the poll's turn unless the link holds the frame
  /// back, and a poll that hands over neither ends the gap wait.
  pure def polled(k: Slot, kind: str, taken: bool, lands: bool): Slot = {
    val t = if (awaits(k)) {...k, age: k.age + 1} else k
    val ripe = {...t, kept: if (t.kept == "waiting") "due" else t.kept}
    if (kind == "final" and not(taken)) missed(t)
    else if (kind == "final" and lands) acked({...t, kept: "sent"})
    else if (kind == "final") {...missed(t), kept: "sent", late: true}
    else if (kind == "next" and taken) handedOver(t, lands)
    else if (kind == "next") missed(ripe)
    else ripe
  }

  action init = all {
    r' = {manifest: "", base: 0, handed: 0, granted: W, advertised: W, ackedBase: 0, seenTo: 0, burst: 0,
      held: Map(), leases: Set(), released: 0, outcome: "none", getDue: true, ackDue: false, cancelDue: "",
      closed: false, foreign: false, dest: FRAGS.mapBy(_ => ""), copied: Set(), aimed: Set(),
      ev: event("init", "", 0, "")},
    w' = {kept: "", next: "none", record: "serving", rung: 0, retryAt: 0, age: 0, lost: 0, late: false,
      ack: {names: "", reached: ""}},
    turn' = 0
  }
  /// While a frame's body stands in the caller's memory ahead of its verdict, only frames take steps: the
  /// client writes a body and reads its verdict inside one poll.
  action tick = all {turn < BOUND, turn' = turn + 1, r.aimed == Set()}
  action tock = all {turn < BOUND, turn' = turn + 1}
  /// The request behind the verdict on a frame of fragment `i`. Where its body stood in the caller's range,
  /// a fragment that the window took keeps the range and is held as copied, and each other frame leaves
  /// zeros there; the event names the step `verdict`.
  pure def behind(s: Request, i: int, lent: bool, kept: bool): Request = {
    val read = {...s, aimed: s.aimed.filter(a => a.idx != i), ev: {...s.ev, act: "verdict"}}
    if (not(lent)) s
    else if (kept) {...read, copied: s.copied.union(Set(i))}
    else {...read, dest: s.dest.set(i, "")}
  }
  /// A poll with room for one frame: it folds the released grant in and sends the due frame, which the
  /// transport takes or refuses and the link delivers or holds back.
  action sends(taken: bool, lands: bool): bool = {
    val s = folded(r)
    val kind = frame(s, w)
    all {tick,
      r' = if (kind == "none") {...s, ev: event("poll", "none", 0, "")}
        else if (not(taken)) {...s, ev: event("poll", "refused", s.base, kind)}
        else if (kind == "cancel") {...s, cancelDue: "", ev: event("poll", "cancel", 0, s.cancelDue)}
        else if (kind == "get") {...s, getDue: false, advertised: W, ev: event("poll", "get", 0, "")}
        else if (kind == "ack")
          {...s, ackDue: false, advertised: s.granted, ackedBase: s.base, ev: event("poll", "ack", s.base, "")}
        else {...s, ev: event("poll", kind, 0, if (not(lands)) "held" else if (kind == "next") w.kept else "")},
      w' = polled(w, kind, taken, lands)
    }
  }
  action poll(taken: bool): bool = sends(taken, true)
  /// A poll whose frame the transport takes and the link holds back.
  action pollHeld = sends(true, false)
  /// A DATA frame of fragment `i` naming manifest `m`; `Big` names one above the GET's caps. The first
  /// fragment that fits binds the manifest it names, or ends the request when it names `Big`, and the
  /// fragment that brings the base to the fragment count decides `Complete`: the final ACK enters the
  /// kept record, to wait out one gap wait, and the owner awaits it. A fragment below the base is a
  /// resend, which makes the ACK due again. Behind `Complete` every fragment names the kept record.
  /// With `lent` the frame's body stands in the caller's range of fragment `i`.
  action arrives(i: int, m: str, lent: bool): bool = {
    val fits = undecided(r) and i >= r.base and i < r.granted and (not(bound(r)) or r.manifest == m)
    val seen = if (i + 1 > r.seenTo) i + 1 else r.seenTo
    val reach = if (seen - r.ackedBase > r.burst) seen - r.ackedBase else r.burst
    val placed = {...r, manifest: m, getDue: false, held: r.held.put(i, m), seenTo: seen, burst: reach}
    val credited = {...placed, ackDue: placed.ackDue or (placed.granted > placed.advertised and owed(placed) and creditLow(placed))}
    val s = settled(advanced(credited))
    val named = r.outcome == "Complete"
    val passed = event("data", if (named) drew(w) else "dropped", i, m)
    val kept = live(r) and fits and not(has(r, i)) and not(not(bound(r)) and m == "Big")
    all {tock,
      r' = behind(if (not(live(r))) {...r, ev: passed}
        else if (fits and not(has(r, i)) and not(bound(r)) and m == "Big")
          {...finished(r, "Failed", "Cancelled"), ev: event("data", "TooLarge", i, m)}
        else if (fits and not(has(r, i)))
          {...s, ev: event("data", if (not(undecided(s))) "Complete" else if (bound(r)) "held" else "bound", i, m)}
        else {...r, ackDue: r.ackDue or (i < r.base and undecided(r)), ev: passed}, i, lent, kept),
      w' = if (named) drawn(w)
        else if (fits and not(has(r, i)) and s.outcome == "Complete")
          {...w, kept: "waiting", record: "awaits", retryAt: RETRY}
        else w
    }
  }
  /// A DATA frame whose body stays in its datagram.
  action data(i: int, m: str): bool = arrives(i, m, false)
  /// A DATA frame of no fragment, the owner's answer to the GET of an object of no byte. Where no manifest
  /// is bound it binds its own and decides `Complete` at once, with nothing held: the final ACK enters the
  /// kept record, and the owner awaits it. Behind another manifest it is dropped, as a resend where the
  /// base has moved. Behind `Complete` it names the kept record.
  action empty = {
    val fits = live(r) and undecided(r) and not(bound(r))
    val named = r.outcome == "Complete"
    all {tock,
      r' = if (fits)
          {...r, manifest: EMPTY, getDue: false, outcome: "Complete", ackDue: false,
            ev: event("data", "Complete", 0, EMPTY)}
        else {...r, ackDue: r.ackDue or (0 < r.base and undecided(r)),
          ev: event("data", if (named) drew(w) else "dropped", 0, EMPTY)},
      w' = if (named) drawn(w)
        else if (fits) {...w, kept: "waiting", record: "awaits", retryAt: RETRY}
        else w
    }
  }
  /// The client writes the body of a DATA frame of fragment `i` naming manifest `m` into the caller's range
  /// of that fragment while it computes the frame's tag, ahead of the verdict. It lends the range only
  /// where the frame fits the window and the fragment's place is empty, to one frame a range, and it
  /// checks at most two frames together.
  action copy(i: int, m: str, ok: bool): bool = {
    val aims = live(r) and undecided(r) and r.base <= i and i < r.granted and (bound(r) implies r.manifest == m)
    all {tock, aims, not(has(r, i)), r.aimed.size() < 2, r.aimed.forall(a => a.idx != i), w' = w,
      r' = {...r, dest: r.dest.set(i, if (ok) m else UNCHECKED), aimed: r.aimed.union(Set({idx: i, tag: m, ok: ok})),
        ev: event("copy", if (ok) "good" else "bad", i, m)}
    }
  }
  /// The verdict on a frame whose body stands in the caller's range. A frame that passes is taken as
  /// `arrives` takes it. A frame that fails leaves zeros in the range.
  action verdict(i: int, m: str, ok: bool): bool = all {
    r.aimed.contains({idx: i, tag: m, ok: ok}),
    if (ok) arrives(i, m, true)
    else all {tock, w' = w, r' = behind({...r, ev: event("verdict", "refused", i, m)}, i, true, false)}
  }
  /// An ERROR whose status is a miss, a pressure refusal or a failure.
  action error(kind: str): bool = {
    val s = finished(r, kind, "")
    all {tick, r' = {...s, ev: event("error", if (s == r) "ignored" else s.outcome, 0, kind)}, w' = w}
  }
  action cancel = {
    val s = finished(r, "Failed", "Cancelled")
    all {tick, r' = {...s, ev: event("cancel", if (s == r) "ignored" else s.outcome, 0, "")}, w' = w}
  }
  /// The application takes the next fragment in order, if received.
  action take = all {tick, w' = w,
    r' = if (live(r) and r.handed < r.base and has(r, r.handed))
        {...r, handed: r.handed + 1, held: r.held.keys().exclude(Set(r.handed)).mapBy(i => r.held.get(i)),
          leases: r.leases.union(Set(r.handed)), foreign: r.foreign or r.held.get(r.handed) != r.manifest,
          ev: event("take", "taken", r.handed, r.held.get(r.handed))}
      else {...r, ev: event("take", "none", 0, "")}
  }
  /// The application drops its lease of fragment `i`; a live request gains one receive slot.
  action release(i: int): bool = all {tick, r.leases.contains(i), w' = w,
    r' = {...r, leases: r.leases.exclude(Set(i)), released: if (live(r)) r.released + 1 else r.released,
      ev: event("release", "", i, "")}
  }
  /// A decided request retires once its CANCEL went out. Behind `Complete` it retires at once: the
  /// final ACK stays with the kept record.
  action close = all {tick, w' = w,
    r' = if (live(r) and not(undecided(r)) and r.cancelDue == "")
        {...r, closed: true, held: Map(), ev: event("close", "true", 0, "")}
      else {...r, ev: event("close", "false", 0, "")}
  }
  /// The application begins the slot's next request once the request retired: the client admits it, and
  /// its GET is due. The kept record stands, and its final ACK goes out ahead of that GET where it comes
  /// due ahead of the hand-over.
  action open = all {tick, r.closed, w.next == "none",
    w' = {...w, next: "due"}, r' = {...r, ev: event("open", "", 0, "")}
  }
  /// A final ACK the link held back reaches the owner.
  action arrive = all {tick, w.late,
    w' = {...acked(w), late: false}, r' = {...r, ev: event("arrive", ackRead(w), 0, "")}
  }
  /// The owner's retry timer fires behind a receipt it awaits: it resends a fragment, which names the
  /// kept record unless the link loses it, and past its last retry it ends the record.
  action resend(lands: bool): bool = {
    val res = if (w.rung == RUNGS) "expired" else if (lands) drew(w) else "lost"
    all {tick, awaits(w), w.age >= w.retryAt,
      w' = if (w.rung == RUNGS) {...w, record: "ladder"}
        else if (lands) {...drawn(w), rung: w.rung + 1, retryAt: w.age + RETRY}
        else {...missed(w), rung: w.rung + 1, retryAt: w.age + RETRY},
      r' = {...r, ev: event("resend", res, w.rung + 1, "")}
    }
  }
  /// The retry timer fires: the GET is due again until a fragment binds the manifest and the ACK after it.
  action retry = all {tick, live(r), undecided(r), not(heldBack(r)), w' = w,
    r' = if (bound(r)) {...r, ackDue: true, ev: event("retry", "ack", 0, "")}
      else {...r, getDue: true, ev: event("retry", "get", 0, "")}
  }
  action deadline = {
    val s = finished(r, "Failed", "TimedOut")
    all {tick, live(r), undecided(r), w' = w, r' = {...s, ev: event("deadline", s.outcome, 0, "")}}
  }
  /// The session ends: an undecided request ends without a CANCEL, and the client forgets the kept
  /// record. The owner's record of an ended session is outside the model.
  action endSession = {
    val s = finished(r, "Failed", "")
    all {tick, live(r), r' = {...s, ev: event("endSession", if (s == r) "kept" else s.outcome, 0, "")},
      w' = {...w, kept: "", late: false, record: if (awaits(w)) "session" else w.record}}
  }

  /// A held fragment lies at or above the fragments handed out and below the grant.
  val InWindow = r.held.keys().forall(i => i >= r.handed and i < r.granted)
  /// Nothing is held, handed out or acknowledged before a fragment bound the manifest, and once one
  /// bound it every held fragment and every fragment handed out names it.
  val BoundManifest = (not(bound(r)) implies (r.held.keys() == Set() and r.handed == 0 and r.base == 0)) and
    (bound(r) implies r.held.keys().forall(i => r.held.get(i) == r.manifest)) and not(r.foreign)
  /// Fragments are handed out below the receipt base, in order.
  val InOrder = r.handed <= r.base and r.leases.forall(i => i < r.handed)
  /// Success is every fragment of one manifest: a bound manifest and a base at its fragment count.
  val CompleteNeedsAll = r.outcome == "Complete" implies (bound(r) and r.base == count(r.manifest))
  /// A request that ended otherwise after a fragment was handed out ended `Incomplete`.
  val ExposedIsIncomplete = (Set("Missing", "Pressure", "Failed").contains(r.outcome) implies r.handed == 0) and
    (r.outcome == "Incomplete" implies r.handed > 0)
  /// `close` leaves a request live only while it is undecided or its CANCEL is due: no final ACK holds
  /// the slot.
  val SlotFreeAtOutcome = (r.ev.act == "close" and r.ev.res == "false") implies
    (r.closed or undecided(r) or r.cancelDue != "")
  /// A retired request owes no CANCEL, no GET and no ACK of its own. What stays owed is the final ACK
  /// of the kept record, behind `Complete` alone and until the slot's next GET is handed to the transport.
  val ClosedOwesOneAck = (r.closed implies (r.cancelDue == "" and not(r.ackDue) and not(r.getDue))) and
    (w.kept != "" implies r.outcome == "Complete") and
    (Set("handed", "bound").contains(w.next) implies w.kept == "")
  /// While no frame was refused, lost or held back, the owner awaits the final ACK for fewer than
  /// `QUIET` polls behind the outcome.
  val RecordEndsInBound = (awaits(w) and w.lost == 0) implies w.age < QUIET
  /// The owner's retries number at most the frames refused, lost or held back and at most `RUNGS`, and
  /// a record that the ladder ended lost more than `RUNGS` frames.
  val RecordEndsInLadder = w.rung <= w.lost and w.rung <= RUNGS and (w.record == "ladder" implies w.lost > RUNGS)
  /// An ACK that reached a record reached the record of the request it names.
  val AckNamesItsGet = w.ack.reached != "" implies w.ack.reached == w.ack.names
  /// A fragment that the window took as copied has its bound manifest's body in the caller's range, and
  /// keeps it once handed out: the range that a lease says copied of holds the fragment.
  val CopiedHoldsItsManifest = r.copied.forall(i => r.dest.get(i) == r.manifest)
  /// No frame whose verdict is out stands in the range of a fragment taken as copied.
  val GoodRangeStays = r.aimed.forall(a => not(r.copied.contains(a.idx)))
  /// A range holds bytes only of a fragment taken as copied or of a frame whose verdict is out: a frame
  /// that fails its check or that the window drops leaves zeros.
  val DroppedLeavesZeros = FRAGS.forall(i =>
    r.dest.get(i) == "" or r.copied.contains(i) or r.aimed.exists(a => a.idx == i))
  val safety = InWindow and BoundManifest and InOrder and CompleteNeedsAll and ExposedIsIncomplete and
    SlotFreeAtOutcome and ClosedOwesOneAck and RecordEndsInBound and RecordEndsInLadder and AckNamesItsGet and
    CopiedHoldsItsManifest and GoodRangeStays and DroppedLeavesZeros

  val witnessGet = r.ev.act == "poll" and r.ev.res == "get"
  val witnessAck = r.ev.act == "poll" and r.ev.res == "ack"
  val witnessCancelFrame = r.ev.act == "poll" and r.ev.res == "cancel"
  val witnessRefused = r.ev.act == "poll" and r.ev.res == "refused"
  val witnessNothingDue = r.ev.act == "poll" and r.ev.res == "none" and undecided(r)
  val witnessGrantAck = r.ev.act == "poll" and r.ev.res == "ack" and r.granted > W
  val witnessFinalAck = r.ev.act == "poll" and r.ev.res == "final" and w.record == "ack"
  val witnessFinalAckRefused = r.ev.act == "poll" and r.ev.res == "refused" and r.ev.tag == "final"
  val witnessFinalAckHeld = r.ev.act == "poll" and r.ev.res == "final" and w.late
  /// The gap wait ends at a poll that sends nothing for the kept record.
  val witnessGapWait = r.ev.act == "poll" and r.ev.res == "none" and w.kept == "due" and w.age == 1
  /// A fragment names the kept record inside its gap wait, and the final ACK is due at once.
  val witnessFinalAckAtOnce = r.ev.act == "data" and r.ev.res == "drawn" and w.kept == "due" and w.age == 0
  /// A fragment names a kept record whose final ACK went out, and the ACK is due again.
  val witnessFinalAckAgain = r.ev.act == "data" and r.ev.res == "again" and w.kept == "due"
  val witnessUnnamed = r.ev.act == "data" and r.ev.res == "dropped" and r.outcome == "Complete" and w.kept == ""
  val witnessOpen = r.ev.act == "open" and w.next == "due"
  val witnessNextGet = r.ev.act == "poll" and r.ev.res == "next" and w.next == "bound"
  val witnessNextGetRefused = r.ev.act == "poll" and r.ev.res == "refused" and r.ev.tag == "next"
  val witnessNextGetHeld = r.ev.act == "poll" and r.ev.res == "next" and r.ev.tag == "held" and w.next == "handed"
  /// The slot's next GET is handed over inside the gap wait, and the final ACK is never sent.
  val witnessHandOverDropsAck = r.ev.act == "poll" and r.ev.res == "next" and r.ev.tag == "waiting" and w.kept == ""
  /// The slot's next GET is handed over behind the final ACK's sending and drops the record.
  val witnessHandOverDropsRecord = r.ev.act == "poll" and r.ev.res == "next" and r.ev.tag == "sent" and w.kept == ""
  val witnessSuperseded = r.ev.act == "poll" and w.record == "get"
  val witnessLateAck = r.ev.act == "arrive" and r.ev.res == "ack" and w.record == "ack"
  val witnessOlderAck = r.ev.act == "arrive" and r.ev.res == "older"
  val witnessReplayedAck = r.ev.act == "arrive" and r.ev.res == "replay"
  val witnessResend = r.ev.act == "resend" and r.ev.res == "again" and w.kept == "due"
  val witnessResendLost = r.ev.act == "resend" and r.ev.res == "lost"
  val witnessResendUnnamed = r.ev.act == "resend" and r.ev.res == "dropped" and w.kept == ""
  val witnessSecondRung = r.ev.act == "resend" and w.rung == 2
  /// The owner's retry timer fires past its last retry and ends the record.
  val witnessExpired = r.ev.act == "resend" and r.ev.res == "expired" and w.record == "ladder"
  val witnessBound = r.ev.act == "data" and r.ev.res == "bound"
  /// The first fragment to arrive lies above the base, so it binds the manifest and opens a gap.
  val witnessBoundAboveBase = r.ev.res == "bound" and r.base == 0
  val witnessTooLarge = r.ev.res == "TooLarge"
  val witnessHeld = r.ev.act == "data" and r.ev.res == "held"
  val witnessGap = r.ev.act == "data" and r.ev.res == "held" and r.seenTo > r.base + 1
  val witnessDuplicate = r.ev.act == "data" and r.ev.res == "dropped" and has(r, r.ev.idx)
  val witnessBelowBase = r.ev.act == "data" and r.ev.res == "dropped" and r.ev.idx < r.base and r.ackDue and undecided(r)
  val witnessAtGrant = r.ev.act == "data" and r.ev.res == "dropped" and r.ev.idx >= r.granted and undecided(r)
  val witnessOtherManifest = r.ev.act == "data" and r.ev.res == "dropped" and bound(r) and r.ev.tag != r.manifest and
    r.ev.idx >= r.base and r.ev.idx < r.granted and undecided(r)
  val witnessHeldBack = heldBack(r) and r.ev.act == "data"
  val witnessComplete = r.ev.act == "data" and r.ev.res == "Complete"
  val witnessMissing = r.ev.act == "error" and r.outcome == "Missing"
  val witnessPressure = r.ev.act == "error" and r.outcome == "Pressure"
  val witnessFailed = r.ev.act == "error" and r.outcome == "Failed"
  val witnessIncomplete = r.ev.act == "error" and r.outcome == "Incomplete"
  val witnessErrorIgnored = r.ev.act == "error" and r.ev.res == "ignored"
  val witnessCancelled = r.ev.act == "cancel" and r.ev.res == "Failed"
  val witnessCancelledExposed = r.ev.act == "cancel" and r.ev.res == "Incomplete"
  val witnessTaken = r.ev.res == "taken"
  val witnessTakeNone = r.ev.act == "take" and r.ev.res == "none" and r.held.keys() != Set()
  val witnessTakenAfterComplete = r.ev.res == "taken" and r.outcome == "Complete"
  val witnessRelease = r.ev.act == "release" and live(r)
  val witnessReleaseAfterClose = r.ev.act == "release" and r.closed
  val witnessClosed = r.ev.act == "close" and r.ev.res == "true"
  val witnessCloseWaitsForCancel = r.ev.act == "close" and r.ev.res == "false" and r.cancelDue != ""
  /// A request retires while its kept record owes the final ACK.
  val witnessClosedOwing = r.ev.act == "close" and r.ev.res == "true" and owes(w)
  val witnessRetryGet = r.ev.act == "retry" and r.ev.res == "get"
  val witnessRetryAck = r.ev.act == "retry" and r.ev.res == "ack"
  val witnessDeadline = r.ev.act == "deadline" and r.outcome == "Failed"
  val witnessDeadlineExposed = r.ev.act == "deadline" and r.outcome == "Incomplete"
  val witnessSessionEnd = r.ev.act == "endSession" and r.ev.res == "Failed"
  val witnessSessionEndKeeps = r.ev.act == "endSession" and r.ev.res == "kept" and r.outcome == "Complete" and
    w.record == "session"

  /// A fragment is held as copied.
  val witnessCopied = r.ev.act == "verdict" and r.copied.contains(r.ev.idx) and has(r, r.ev.idx)
  /// A frame that fails its check leaves zeros where its body stood.
  val witnessCleared = r.ev.act == "verdict" and r.ev.res == "refused" and r.dest.get(r.ev.idx) == ""
  /// A frame that passes its check and that the window drops leaves zeros where its body stood.
  val witnessDroppedCleared = r.ev.act == "verdict" and r.ev.res == "dropped" and r.dest.get(r.ev.idx) == ""
  /// Two frames checked together stand in two ranges.
  val witnessPairAimed = r.aimed.size() == 2
  /// The application takes a fragment whose lease says copied.
  val witnessCopiedTaken = r.ev.res == "taken" and r.copied.contains(r.ev.idx)
  /// A frame of no fragment completes the request with nothing held, and the kept record owes its ACK.
  val witnessEmpty = r.ev.res == "Complete" and r.ev.tag == EMPTY and r.base == 0 and w.kept == "waiting"
  /// A frame of no fragment is dropped behind another manifest.
  val witnessEmptyDropped = r.ev.tag == EMPTY and r.ev.res == "dropped" and bound(r) and undecided(r)
  /// A second frame of no fragment names the kept record, and the final ACK is due at once.
  val witnessEmptyAgain = r.ev.tag == EMPTY and r.ev.res == "drawn" and r.manifest == EMPTY and
    w.kept == "due"

  pure def manifestOf(b: int): str = if (b == 0) "A" else "B"
  pure def errorOf(a: int): str = if (a == 0) "Missing" else if (a == 1) "Pressure" else "Failed"
  /// Two picks parameterize every action, so a step has six picks for each of its fifteen choices.
  action step = {
    nondet a = FRAGS.oneOf()
    nondet b = Set(0, 1).oneOf()
    any {poll(b == 0), pollHeld, data(a, manifestOf(b)), data(a, "Big"), error(errorOf(a)), cancel,
      take, release(a), close, open, arrive, resend(b == 0), retry, deadline, endSession}
  }
  /// The steps of a caller that lends its memory: those of `step`, and the frames whose body the client
  /// writes into that memory ahead of their verdict.
  action stepInto = any {
    step,
    {
      nondet a = FRAGS.oneOf()
      nondet b = Set(0, 1).oneOf()
      nondet ok = Set(true, false).oneOf()
      any {copy(a, manifestOf(b), ok), verdict(a, manifestOf(b), ok)}
    },
    {
      nondet a = FRAGS.oneOf()
      any {copy(a, "Big", true), verdict(a, "Big", true)}
    },
  }
  /// The steps of `step` and the answer to the GET of an object of no byte.
  action stepEmpty = any {step, empty}
}
