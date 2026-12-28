/// One peer's freed wire slots at both ends: a client of `SLOTS` wire slots, an owner that keeps at most
/// `SHARE` GET records for the peer, the frames between them in the order they were sent, and an
/// application that retires a request at its outcome or keeps it. A GET is one DATA frame long. Each step
/// is one call of the application, one poll of the client, one frame's arrival or one of the owner's timers.
///
/// The plan (`owner` of `host/plan.rs`) gives a session six wire slots, each open to a GET or an upload,
/// and gives the peer eight GET records where it is the one client and four where there are more:
///
/// | clients | wire slots a GET can take | GET records | |
/// |---|---|---|---|
/// | one | 6 | 8 | `SLOTS <= SHARE`: the share refuses no GET, whatever the wire does |
/// | two or more | 6 | 4 | `SLOTS > SHARE`: the choice of slot and the ACK ahead keep the share |
///
/// With `SLOTS > SHARE` an application of at most `SHARE` undecided requests meets no refusal while no frame
/// is lost or passed. A GET that passes the final ACK sent ahead of it is refused once, and the next GET is
/// admitted.
module freed {
  const BOUND: int
  const SLOTS: int
  const SHARE: int
  /// The receipt the client keeps of a completed GET: its generation, its final ACK `waiting` out the gap
  /// wait, `due` or `sent`, and the poll count at its outcome. Generation 0 is no receipt.
  type Kept = {gen: int, ack: str, at: int}
  /// A wire slot of the client: `free`, its GET `due`, `sent` and undecided, or decided and `held` by the
  /// application, with the generation of its request and the receipt of the GET that completed on it last.
  type Slot = {req: str, gen: int, kept: Kept}
  /// The owner's record of a GET whose DATA frame it sent: its generation, its number among the records,
  /// the polls it has stood, its retries and the age at which the next one is due. Generation 0 is none.
  type Record = {gen: int, rid: int, age: int, rung: int, retryAt: int}
  type Frame = {kind: str, slot: int, gen: int}
  type Event = {act: str, res: str}
  type State = {
    slots: int -> Slot, next: int, now: int,
    recs: int -> Record, mark: int -> int, shut: int -> bool, rids: int,
    up: List[Frame], down: List[Frame],
    lost: int, doubled: int, slow: bool, swapped: bool, over: bool, prompt: bool, steady: bool,
    acks: int, refused: int, runAt: int, stuck: bool, seen: Set[(int, int)], twice: bool, undone: bool,
    crossed: bool, ev: Event
  }
  var st: State
  var turn: int
  pure val WIRES = 1.to(SLOTS)
  pure val ORDER = range(1, SLOTS + 1)
  /// The polls within which a final ACK leaves by itself: one for each wire slot, so that a GET at each
  /// poll reaches every waiting receipt first.
  pure val QUIET = SLOTS
  /// The polls between two retries of the owner, the retries of one record, and the polls a record stands
  /// at most.
  pure val RETRY = QUIET + 1
  pure val RUNGS = 1
  pure val LADDER = (RUNGS + 1) * RETRY
  /// The frames the wire may lose and may double in one history.
  pure val LOSSES = 2
  pure val DOUBLES = 1
  pure val NOKEPT: Kept = {gen: 0, ack: "", at: 0}
  pure val NOREC: Record = {gen: 0, rid: 0, age: 0, rung: 0, retryAt: 0}
  pure def event(act: str, res: str): Event = {act: act, res: res}
  pure def frame(kind: str, slot: int, gen: int): Frame = {kind: kind, slot: slot, gen: gen}
  pure def lowest(among: Set[int]): int = among.fold(0, (least, s) => if (least == 0 or s < least) s else least)
  def free = WIRES.filter(s => st.slots.get(s).req == "free")
  def undecided = WIRES.filter(s => st.slots.get(s).req == "due" or st.slots.get(s).req == "sent")
  /// The free slots whose receipt still waits for its final ACK.
  def waiting = free.filter(s => st.slots.get(s).kept.ack == "waiting")
  /// Of the waiting slots, the one whose outcome is the earliest, the lowest among equals.
  def earliest: int = {
    val first = waiting.fold(BOUND + 1, (least, s) => if (st.slots.get(s).kept.at < least) st.slots.get(s).kept.at else least)
    lowest(waiting.filter(s => st.slots.get(s).kept.at == first))
  }
  /// The slot the next request takes: a receipt that waits draws it, else the lowest free slot.
  def chosen: int = if (waiting.size() > 0) earliest else lowest(free)
  action init = all {
    st' = {
      slots: WIRES.mapBy(_ => {req: "free", gen: 0, kept: NOKEPT}), next: 1, now: 0,
      recs: WIRES.mapBy(_ => NOREC), mark: WIRES.mapBy(_ => 0), shut: WIRES.mapBy(_ => false), rids: 0,
      up: List(), down: List(),
      lost: 0, doubled: 0, slow: false, swapped: false, over: false, prompt: true, steady: true,
      acks: 0, refused: 0, runAt: -1, stuck: false, seen: Set(), twice: false, undone: false,
      crossed: false, ev: event("init", "")
    },
    turn' = 0
  }
  action counted = all {turn < BOUND, turn' = turn + 1}
  /// The application asks for a GET. The request takes the chosen slot under the next generation and drops
  /// the slot's receipt, and the final ACK of each receipt that waits on a slot a request holds becomes due.
  action ask = all {
    counted, free.size() > 0,
    st' = {...st,
      slots: WIRES.mapBy(s => {
        val k = st.slots.get(s)
        if (s == chosen) {req: "due", gen: st.next, kept: NOKEPT}
        else if (k.req != "free" and k.kept.ack == "waiting") {...k, kept: {...k.kept, ack: "due"}}
        else k
      }),
      next: st.next + 1,
      over: st.over or undecided.size() >= SHARE,
      ev: event("ask", if (waiting.size() > 0) "receipt" else "lowest")}
  }
  /// The application retires a decided request it kept.
  action retire(s: int): bool = all {
    counted, st.slots.get(s).req == "held",
    st' = {...st, slots: st.slots.setBy(s, k => {...k, req: "free"}), ev: event("retire", "free")}
  }
  /// A poll of the client and one unit of time. A receipt whose gap wait is over has its final ACK due.
  /// The due ACKs leave in slot order, then the due GETs. The owner's records age by one, and no poll
  /// passes a retry of the owner that is due.
  action poll = {
    val now = st.now + 1
    val ripe = WIRES.mapBy(s => {
      val k = st.slots.get(s)
      if (k.kept.ack == "waiting" and k.kept.at + QUIET <= now) {...k, kept: {...k.kept, ack: "due"}} else k
    })
    val acks = ORDER.select(s => ripe.get(s).kept.ack == "due")
    val gets = ORDER.select(s => ripe.get(s).req == "due")
    val ahead = acks.foldl(st.up, (sent, s) => sent.append(frame("ACK", s, ripe.get(s).kept.gen)))
    all {
      counted, WIRES.forall(s => st.recs.get(s).gen == 0 or st.recs.get(s).age < st.recs.get(s).retryAt),
      st' = {...st,
        slots: WIRES.mapBy(s => {
          val k = ripe.get(s)
          {req: if (k.req == "due") "sent" else k.req, gen: k.gen,
            kept: if (k.kept.ack == "due") {...k.kept, ack: "sent"} else k.kept}
        }),
        now: now,
        recs: WIRES.mapBy(s => {
          val r = st.recs.get(s)
          if (r.gen == 0) r else {...r, age: r.age + 1}
        }),
        up: gets.foldl(ahead, (sent, s) => sent.append(frame("GET", s, ripe.get(s).gen))),
        slow: st.slow or st.up.length() > 0 or st.down.length() > 0,
        steady: st.steady and gets.length() > 0,
        acks: st.acks + acks.length(),
        ev: event("poll", if (acks.length() > 0 and gets.length() > 0) "ahead" else if (acks.length() > 0) "lone"
          else if (gets.length() > 0) "gets" else "nothing")}
    }
  }
  /// The owner takes frame `f`. An ACK ends the record it names. A GET above the slot's watermark is the
  /// slot's next: it ends the record the slot binds and is admitted while the other slots bind fewer than
  /// `SHARE` records, and refused otherwise. A GET at the watermark is answered from the record it names
  /// or draws its refusal again, and a GET below the watermark is dropped.
  pure def got(t: State, f: Frame): State = {
    val rec = t.recs.get(f.slot)
    val mark = t.mark.get(f.slot)
    val fresh = f.gen > mark
    val others = WIRES.filter(s => s != f.slot and t.recs.get(s).gen != 0).size()
    val settled = {...t,
      mark: t.mark.set(f.slot, f.gen), seen: t.seen.union(Set((f.slot, f.gen))),
      twice: t.twice or t.seen.contains((f.slot, f.gen)), undone: t.undone or (rec.gen != 0 and f.gen <= rec.gen)}
    if (f.kind == "ACK")
      if (rec.gen == f.gen) {...t, recs: t.recs.set(f.slot, NOREC), ev: event("ack", "ended")}
      else {...t, ev: event("ack", "stale")}
    else if (fresh and others < SHARE) {...settled,
      recs: t.recs.set(f.slot, {gen: f.gen, rid: t.rids + 1, age: 0, rung: 0, retryAt: RETRY}), rids: t.rids + 1,
      shut: t.shut.set(f.slot, false), down: t.down.append(frame("DATA", f.slot, f.gen)), runAt: -1,
      ev: event("get", if (rec.gen != 0) "stoodIn" else "admitted")}
    else if (fresh) {...settled,
      recs: t.recs.set(f.slot, NOREC), shut: t.shut.set(f.slot, true),
      down: t.down.append(frame("ERROR", f.slot, f.gen)), refused: t.refused + 1,
      runAt: if (t.runAt < 0) t.now else t.runAt,
      stuck: t.stuck or (t.runAt >= 0 and t.now - t.runAt > LADDER),
      ev: event("get", "refused")}
    else if (f.gen < mark) {...t, ev: event("get", "older")}
    else if (rec.gen == f.gen) {...t, down: t.down.append(frame("DATA", f.slot, f.gen)), ev: event("get", "duplicate")}
    else if (t.shut.get(f.slot)) {...t, down: t.down.append(frame("ERROR", f.slot, f.gen)), ev: event("get", "refusedAgain")}
    else {...t, ev: event("get", "ended")}
  }
  /// The frame at the head of the client's sends lands, is lost, lands with a copy left behind every
  /// frame in flight, or is passed by the frame behind it.
  action arrive(fate: str): bool = {
    val at = if (fate == "passed") 1 else 0
    val rest = if (fate == "passed") st.up.slice(0, 1).concat(st.up.slice(2, st.up.length())) else st.up.tail()
    all {
      counted, st.up.length() > at, fate == "lost" implies st.lost < LOSSES,
      fate == "doubled" implies st.doubled < DOUBLES,
      st' = if (fate == "lost") {...st, up: rest, lost: st.lost + 1, ev: event("arrive", "lost")}
        else got({...st,
          up: if (fate == "doubled") rest.append(st.up[at]) else rest,
          doubled: st.doubled + (if (fate == "doubled") 1 else 0),
          swapped: st.swapped or fate == "passed"}, st.up[at])
    }
  }
  /// The client takes frame `f` of the owner. A DATA frame that names the slot's undecided request
  /// completes it: the receipt stands with its final ACK waiting, and the application retires the request
  /// or keeps it. An ERROR that names it ends it refused. A DATA frame that names the slot's receipt makes
  /// its final ACK due at once, and any other frame is dropped.
  pure def took(t: State, f: Frame, keep: bool): State = {
    val k = t.slots.get(f.slot)
    val names = k.req == "sent" and k.gen == f.gen
    val req = if (keep) "held" else "free"
    if (names and f.kind == "DATA") {...t,
      slots: t.slots.set(f.slot, {req: req, gen: k.gen, kept: {gen: k.gen, ack: "waiting", at: t.now}}),
      prompt: t.prompt and not(keep), crossed: t.crossed or k.gen != f.gen, ev: event("take", "complete")}
    else if (names) {...t,
      slots: t.slots.set(f.slot, {...k, req: req}), prompt: t.prompt and not(keep), ev: event("take", "pressure")}
    else if (f.kind == "DATA" and k.kept.gen == f.gen)
      {...t, slots: t.slots.set(f.slot, {...k, kept: {...k.kept, ack: "due"}}), ev: event("take", "answered")}
    else {...t, ev: event("take", "dropped")}
  }
  /// The frame at the head of the owner's sends lands, is lost, or lands with a copy left behind every
  /// frame in flight.
  action take(fate: str, keep: bool): bool = all {
    counted, st.down.length() > 0, fate == "lost" implies st.lost < LOSSES,
    fate == "doubled" implies st.doubled < DOUBLES,
    st' = if (fate == "lost") {...st, down: st.down.tail(), lost: st.lost + 1, ev: event("take", "lost")}
      else took({...st,
        down: if (fate == "doubled") st.down.tail().append(st.down.head()) else st.down.tail(),
        doubled: st.doubled + (if (fate == "doubled") 1 else 0)}, st.down.head(), keep)
  }
  /// The owner's retry of the record on slot `s`: it sends the DATA frame again, and the retry behind the
  /// last one ends the record.
  action resend(s: int): bool = {
    val r = st.recs.get(s)
    val last = r.rung == RUNGS
    all {
      counted, r.gen != 0, r.age >= r.retryAt,
      st' = if (last) {...st, recs: st.recs.set(s, NOREC), ev: event("resend", "expired")}
        else {...st,
          recs: st.recs.set(s, {...r, rung: r.rung + 1, retryAt: r.age + RETRY}),
          down: st.down.append(frame("DATA", s, r.gen)), ev: event("resend", "resent")}
    }
  }
  /// The client's retry of an undecided request behind a lost frame: its GET leaves again.
  action again(s: int): bool = all {
    counted, st.slots.get(s).req == "sent", st.lost > 0,
    st' = {...st, up: st.up.append(frame("GET", s, st.slots.get(s).gen)), ev: event("again", "get")}
  }
  def standing = WIRES.filter(s => st.recs.get(s).gen != 0)
  /// The wire lost, doubled, passed and held back nothing.
  def calm = st.lost == 0 and st.doubled == 0 and not(st.slow) and not(st.swapped)
  /// No GET is refused by the share where it holds a record for each wire slot, and none where no frame was
  /// lost or passed and the application kept at most `SHARE` requests undecided.
  val NoRefusalAtShare = (SLOTS <= SHARE implies st.refused == 0) and
    ((st.lost == 0 and not(st.swapped) and not(st.over)) implies st.refused == 0)
  /// A record stands `LADDER` polls at most, and no GET is refused more than `LADDER` polls behind the
  /// first refusal since the last admission.
  val RefusalEndsInLadder = not(st.stuck) and standing.forall(s => st.recs.get(s).age <= LADDER)
  /// Each GET has one record, a record ends at a GET of a higher generation alone, and a request is
  /// completed by a DATA frame of its own generation.
  val AnsweredByItsOwnRecord = not(st.twice) and not(st.undone) and not(st.crossed)
  /// Over a calm wire, an application that retires each request at its outcome and sends a GET at each
  /// poll sends no ACK.
  val NoAckWhileGets = (calm and st.prompt and st.steady) implies st.acks == 0
  /// Over a calm wire, a record leaves its wire slot and its place in the share within the gap wait.
  val NoSlotStaysUnusable = calm implies standing.forall(s => st.recs.get(s).age <= QUIET)
  val safety = NoRefusalAtShare and RefusalEndsInLadder and AnsweredByItsOwnRecord and NoAckWhileGets and NoSlotStaysUnusable
  val witnessAdmitted = st.ev.res == "admitted"
  val witnessStoodIn = st.ev.res == "stoodIn"
  val witnessStoodInUnsent = st.ev.res == "stoodIn" and st.acks == 0
  val witnessAckEnded = st.ev.res == "ended" and st.ev.act == "ack"
  val witnessStaleAck = st.ev.res == "stale"
  val witnessAckAhead = st.ev.res == "ahead"
  val witnessLoneAck = st.ev.res == "lone"
  val witnessRefused = st.ev.res == "refused"
  val witnessRefusedCalm = st.ev.res == "refused" and calm
  val witnessRefusedAgain = st.ev.res == "refusedAgain"
  val witnessAdmittedBehindRefusal = st.ev.res == "admitted" and st.refused > 0
  val witnessOlder = st.ev.res == "older"
  val witnessDuplicate = st.ev.res == "duplicate"
  val witnessEndedGet = st.ev.res == "ended" and st.ev.act == "get"
  val witnessKept = WIRES.exists(s => st.slots.get(s).req == "held")
  val witnessPressure = st.ev.res == "pressure"
  val witnessAnswered = st.ev.res == "answered"
  val witnessDropped = st.ev.res == "dropped"
  val witnessResent = st.ev.res == "resent"
  val witnessExpired = st.ev.res == "expired"
  val witnessLost = st.ev.res == "lost"
  val witnessPassed = st.swapped
  val witnessRetried = st.ev.act == "again"
  val witnessReceiptDraws = st.ev.res == "receipt"
  val witnessOver = st.over
  action step = any {
    ask,
    {
      nondet s = WIRES.oneOf()
      retire(s)
    },
    poll,
    {
      nondet fate = Set("lands", "lost", "doubled", "passed").oneOf()
      arrive(fate)
    },
    {
      nondet fate = Set("lands", "lost", "doubled").oneOf()
      nondet keep = Set(true, false).oneOf()
      take(fate, keep)
    },
    {
      nondet s = WIRES.oneOf()
      resend(s)
    },
    {
      nondet s = WIRES.oneOf()
      again(s)
    },
  }
}
