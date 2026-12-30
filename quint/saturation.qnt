/// Finite-resource accounting of one shard's recovery history (P7): the delta region's LSNs and the checkpoint
/// slots. The log part tracks the settled floor, the tenure's first LSN, the head, the durable prefix, the reserved
/// end, the capacity and the recorded suffix chain; the slot part tracks each slot's place in the possibly named
/// set, the slot the store names, the slots a unit write of the tenure reached, and the sent Publishes the store
/// may still apply. Every action is a log step that
/// reads and writes the log part alone, a slot step that reads and writes the slot part alone, or the takeover or
/// a write's bad end, whose log half and slot half each read their own part. `logInv` and `slotInv` are checked as
/// inductive: from every typed state that satisfies one, every step keeps it, and each implies its P7 properties.
/// A tenure uses a journal unit and a checkpoint slot a second time while each of its metadata writes ended in a
/// success that the device posted. One flag in each part says so, and `stray` clears both. The second use rests on
/// COMPLETED-LANDS-NO-LATER, an assumption about the device: a write whose success was posted lands no later.
module saturation {
  const BOUND: int
  /// The delta region's blocks, the suffix chain's cap, the write queue's blocks and the highest LSN of the typed
  /// domain.
  pure val J = 2
  pure val CHAIN = 2
  pure val QUEUE = 1
  pure val LMAX = 5
  pure val LSNS = 0.to(LMAX)
  pure val SLOTS = Set(0, 1, 2)
  pure val STATUS = Set("free", "named", "submitted", "pending", "reserved", "quarantined")

  /// `own`: the store records the tenure's suffix. `chain`: the recorded suffixes, the tenure's included. `origin`:
  /// the tenure's first LSN. `start`: the start of the tenure's suffix in the stored record, which follows the cut of
  /// a publication while the ring turns. `turns`: each metadata write of the tenure so far ended in a posted success,
  /// so a block takes the unit of the tenure's own block `J` below it once that block lies below the settled floor
  /// and below the durable end. `stop`: the durable end at the tenure's first write that ended in another way, -1
  /// while `turns`; an attempt of a block from there on can still land.
  type Log = { floor: int, start: int, head: int, durable: int, reserved: int, capacity: int, chain: int, own: bool,
               origin: int, turns: bool, stop: int }
  /// `status`: `submitted` is a Publish recorded in the set and not yet sent, `pending` a sent Publish whose outcome
  /// no success settled. `named`: the slot the store names, -1 for none. `exposed`: the slots a unit write of this
  /// tenure reached. `wrote`: the slot of the last unit write, -1 for none. `inflight`: the store's side, the slots of
  /// sent Publishes that expect the store's current version, so the store may still apply them whatever the set
  /// holds. `step`: -2 with no suffix step on the store lane. A step takes the set with it and leaves a copy of its
  /// reservation, the slot `step` or -1 for none, and a unit write reads that copy until the step ends. `reuses`:
  /// each metadata write of the tenure so far ended in a posted success, so a slot in quarantine is reserved again.
  /// `again`: the reserved slot is one that a unit write of the tenure reached ahead of this reservation. `late`: the
  /// slots on which an attempt of a unit write that ended in another way than a posted success can still land.
  type Slots = { status: int -> str, named: int, exposed: Set[int], wrote: int, inflight: Set[int], step: int,
                 reuses: bool, again: bool, late: Set[int] }

  var log: Log
  var slots: Slots
  var prior: (Log, Slots)
  var turn: int
  var ev: str

  pure def minOf(a: int, b: int): int = if (a < b) a else b
  pure def maxOf(a: int, b: int): int = if (a < b) b else a
  pure def count(s: Slots, status: str): int = SLOTS.filter(k => s.status.get(k) == status).size()

  /// The reserved slot, -1 for none.
  pure def reservedOf(s: Slots): int =
    SLOTS.fold(-1, (found, k) => if (s.status.get(k) == "reserved") k else found)

  /// The end of the tenure's own blocks whose write ended in a posted success with no bad end before it: the
  /// durable end while the ring turns, and behind a bad end the durable end as that end found it.
  pure def posted(l: Log): int = if (l.turns) l.durable else l.stop
  /// The log part's inductive invariant: the tenure's LSNs run origin, durable, head, reserved end, capacity in
  /// order, and the record's start lies from the origin to the head. The capacity lies within `J` of the lower of
  /// the floor and the record's start, the store's bound on a reserved end, and within `J` of the lower of the floor
  /// and the posted end: the room is taken over a posted success and never over a sent block. The ring turns exactly
  /// while no write ended badly, and then the floor lies at or below the record's start. The blocks awaiting
  /// durability are at most the queue, the chain is within its cap, and a tenure with no recorded suffix has
  /// appended nothing.
  pure def logInv(l: Log): bool = and {
    0 <= l.floor, 0 <= l.origin, l.origin <= l.start, l.floor <= l.head,
    l.origin <= l.durable, l.durable <= l.head, l.start <= l.head, l.head <= l.reserved, l.reserved <= l.capacity,
    l.capacity <= minOf(l.floor, l.start) + J,
    l.capacity <= minOf(l.floor, posted(l)) + J,
    l.turns == (l.stop == -1), not(l.turns) implies (l.origin <= l.stop and l.stop <= l.durable),
    l.turns implies l.floor <= l.start,
    l.head - l.durable <= QUEUE,
    0 <= l.chain, l.chain <= CHAIN, l.own implies l.chain >= 1,
    not(l.own) implies (l.head == l.start and l.reserved == l.start and l.start == l.origin),
  }
  /// The typed domain of the log part, the set the inductive case starts from: the floor, the origin and the start
  /// within the LSNs, the head, durable prefix, reserved end and capacity within `J` past them, the stop within the
  /// same range or -1, and the chain within its cap.
  pure def typedLog(l: Log): bool = and {
    LSNS.contains(l.floor), LSNS.contains(l.start), LSNS.contains(l.origin),
    0.to(LMAX + J).contains(l.head), 0.to(LMAX + J).contains(l.durable),
    0.to(LMAX + J).contains(l.reserved), 0.to(LMAX + J).contains(l.capacity), 0.to(CHAIN).contains(l.chain),
    (-1).to(LMAX + J).contains(l.stop),
  }
  /// P7 for the region: LSN `L` lies on unit `L % J`. The required history holds at most `J` blocks, so no two of
  /// its blocks share a unit. A block of the tenure takes the unit of an own block only where that block lies below
  /// the posted end, so no attempt of the earlier write can land over it.
  pure def historyOwnsUnits(l: Log): bool = l.head - l.floor <= J and l.head - posted(l) <= J

  /// The slot part's inductive invariant: at most one named and one reserved slot, the store's slot named or
  /// pending in the set, no slot a unit write reached free, every Publish the store may still apply pending in the
  /// set, and beside a step no Publish recorded and unsent and the step's copy equal to the set's reservation. A
  /// slot in quarantine, and a slot on which an attempt can still land, is one that a unit write reached, and
  /// `reuses` is cleared while an attempt can land. `again` stands only for a reserved slot that a unit write
  /// reached.
  pure def slotInv(s: Slots): bool = and {
    s.status.keys() == SLOTS,
    count(s, "named") <= 1, count(s, "reserved") <= 1,
    if (s.named == -1) true else s.status.get(s.named) == "named" or s.status.get(s.named) == "pending",
    s.exposed.subseteq(SLOTS), s.exposed.forall(k => s.status.get(k) != "free"),
    s.inflight.subseteq(SLOTS), s.inflight.forall(k => s.status.get(k) == "pending"),
    s.step == -2 or (count(s, "submitted") == 0 and s.step == reservedOf(s)),
    SLOTS.forall(k => s.status.get(k) == "quarantined" implies s.exposed.contains(k)),
    s.late.subseteq(s.exposed), s.reuses implies s.late == Set(),
    s.again implies (reservedOf(s) != -1 and s.exposed.contains(reservedOf(s))),
  }
  /// P7 for the slots: the slot the store names is never the reserved slot, the only slot a unit write targets.
  pure def namedNotReserved(s: Slots): bool = if (s.named == -1) true else s.status.get(s.named) != "reserved"

  /// Where a slot leaving the set goes: quarantine once a unit write of the tenure reached it, free otherwise. A
  /// slot in quarantine keeps that status and is reserved again while `reuses` stands. The Rust set also quarantines
  /// an unexposed slot that leaves, except the slot named at the tenure's start, and takes it again under the same
  /// flag.
  pure def left(s: Slots, k: int): str = if (s.exposed.contains(k)) "quarantined" else "free"

  pure val L0: Log = { floor: 0, start: 0, head: 0, durable: 0, reserved: 0, capacity: J, chain: 0, own: false,
                       origin: 0, turns: true, stop: -1 }
  pure val S0: Slots = { status: SLOTS.mapBy(k => "free"), named: -1, exposed: Set(), wrote: -1, inflight: Set(), step: -2,
                         reuses: true, again: false, late: Set() }
  /// The slot half of an own write's success that names no new checkpoint, at the version that ends every Publish in
  /// flight: the set becomes the store's slot alone, and every other slot of the set leaves through `left`.
  pure def settled(s: Slots): Slots = { ...s, inflight: Set(), status: SLOTS.mapBy(k =>
    if (k == s.named) "named"
    else if (Set("named", "pending").contains(s.status.get(k))) left(s, k)
    else s.status.get(k)) }

  action advance(name: str): bool = all { turn < BOUND, turn' = turn + 1, ev' = name, prior' = (log, slots) }
  action logStep(name: str, after: Log): bool = all { log' = after, slots' = slots, advance(name) }
  action slotStep(name: str, after: Slots): bool = all { slots' = after, log' = log, advance(name) }
  action refused(name: str): bool = all { log' = log, slots' = slots, advance(name) }

  action init = all { log' = L0, slots' = S0, prior' = (L0, S0), turn' = 0, ev' = "init" }
  /// Every typed log state that satisfies `logInv`, beside the initial slots. Each draw takes its set from the
  /// draws ahead of it by a conjunct of `logInv` or of the typed domain, so the draws leave out no state that both
  /// admit: the origin lies at or below the start, the durable end from the origin on, the head from the durable end
  /// on within the queue, the reserved end from the head on, the capacity from the reserved end on, and the stop is
  /// -1 exactly while the ring turns.
  action initLog = {
    nondet f = LSNS.oneOf()
    nondet s = LSNS.oneOf()
    nondet g = 0.to(s).oneOf()
    nondet d = g.to(LMAX + J).oneOf()
    nondet h = d.to(minOf(d + QUEUE, LMAX + J)).oneOf()
    nondet r = h.to(LMAX + J).oneOf()
    nondet c = r.to(LMAX + J).oneOf()
    nondet n = 0.to(CHAIN).oneOf()
    nondet o = Set(true, false).oneOf()
    nondet t = Set(true, false).oneOf()
    nondet p = (if (t) Set(-1) else g.to(d)).oneOf()
    val l = { floor: f, start: s, head: h, durable: d, reserved: r, capacity: c, chain: n, own: o,
              origin: g, turns: t, stop: p }
    all { logInv(l), log' = l, slots' = S0, prior' = (l, S0), turn' = 0, ev' = "init" }
  }
  /// Every typed slot state that satisfies `slotInv`, beside the initial log. Each draw takes its set from the draws
  /// ahead of it by a conjunct of `slotInv`, so the draws leave out no state that it admits: the store's slot is
  /// named or pending in the set, a unit write reached no free slot and every slot in quarantine, a Publish in
  /// flight is pending, a step's copy is the reservation, an attempt can land only where a unit write reached,
  /// `reuses` is down while one can, and `again` needs a reserved slot that a unit write reached.
  action initSlots = {
    nondet m = SLOTS.setOfMaps(STATUS).oneOf()
    val kept = SLOTS.fold(-1, (found, k) => if (m.get(k) == "reserved") k else found)
    nondet n = SLOTS.filter(k => m.get(k) == "named" or m.get(k) == "pending").union(Set(-1)).oneOf()
    nondet e = SLOTS.filter(k => m.get(k) != "free").powerset()
      .filter(x => SLOTS.forall(k => m.get(k) != "quarantined" or x.contains(k))).oneOf()
    nondet w = Set(-1, 0, 1, 2).oneOf()
    nondet f = SLOTS.filter(k => m.get(k) == "pending").powerset().oneOf()
    nondet a = Set(-2, kept).oneOf()
    nondet l = e.powerset().oneOf()
    nondet r = (if (l == Set()) Set(true, false) else Set(false)).oneOf()
    nondet g = (if (e.contains(kept)) Set(true, false) else Set(false)).oneOf()
    val s = { status: m, named: n, exposed: e, wrote: w, inflight: f, step: a, reuses: r, again: g, late: l }
    all { slotInv(s), slots' = s, log' = L0, prior' = (L0, s), turn' = 0, ev' = "init" }
  }

  /// The tenure records its suffix with a reserved end `r` blocks past its start, within the capacity; a chain at
  /// its cap refuses before any write.
  action recordSuffix(r: int): bool = any {
    all { not(log.own), log.chain < CHAIN,
          logStep("recordSuffix", { ...log, own: true, chain: log.chain + 1,
                                    reserved: minOf(log.start + r, log.capacity) }) },
    all { not(log.own), log.chain >= CHAIN, refused("refusedChain") },
  }
  /// The store records a higher reserved end; an extension whose outcome is unknown changes nothing.
  action extend(end: int): bool = all {
    log.own, log.reserved < end, end <= log.capacity, logStep("extend", { ...log, reserved: end }),
  }
  /// An append seals one block at the head, or refuses before any change: no recorded suffix, the head at the
  /// reserved end, or the queue at its bound.
  action appendBlock = any {
    all { log.own, log.head < log.reserved, log.head - log.durable < QUEUE,
          logStep("append", { ...log, head: log.head + 1 }) },
    all { not(log.own), refused("refusedClosed") },
    all { log.own, log.head >= log.reserved, refused("refusedReserved") },
    all { log.own, log.head < log.reserved, log.head - log.durable >= QUEUE, refused("refusedQueue") },
  }
  /// A posted success moves the durable end over its block. While the ring turns it gives the room over that block,
  /// up to one region past the settled floor.
  action written = all {
    log.durable < log.head,
    logStep("written", { ...log, durable: log.durable + 1,
                         capacity: if (log.turns) maxOf(log.capacity, minOf(log.floor, log.durable + 1) + J)
                                   else log.capacity }),
  }
  /// A settled Publish of cut `c` raises the floor, and a cut at or past the record's start drops every predecessor
  /// suffix. While the ring turns, a cut above the start of the tenure's recorded suffix moves that start to the cut
  /// in the same write, and the room is one region past the lower of the cut and the durable end. A ring that a bad
  /// end stopped gets one region past the lower of the cut and the tenure's first LSN. The typed domain bounds the
  /// capacity. The log part takes the settlement as given: the coupling of a floor rise to the slot part's settling
  /// success is the Rust rule `settled_floor`, which this model does not check.
  action publish(c: int): bool = {
    val base = if (log.turns) log.durable else log.origin
    all {
      log.floor <= c, c <= log.head, minOf(c, base) + J <= LMAX + J,
      logStep("publish", { ...log, floor: c, capacity: maxOf(log.capacity, minOf(c, base) + J),
                           start: if (log.turns and log.own and c > log.start) c else log.start,
                           chain: if (c >= log.start) (if (log.own) 1 else 0) else log.chain }),
    }
  }

  /// A reservation takes a free slot, and while `reuses` stands a slot in quarantine as well: each unit write that
  /// reached it ended in a posted success, so no attempt can land on it.
  action reserve(k: int): bool = any {
    all { slots.step == -2, count(slots, "reserved") == 0, slots.status.get(k) == "free",
          slotStep("reserve", { ...slots, status: slots.status.set(k, "reserved") }) },
    all { slots.step == -2, count(slots, "reserved") == 0, slots.status.get(k) == "quarantined", slots.reuses,
          slotStep("reserve", { ...slots, status: slots.status.set(k, "reserved"), again: true }) },
    all { slots.step == -2, count(slots, "reserved") == 0, count(slots, "free") == 0,
          not(slots.reuses) or count(slots, "quarantined") == 0, refused("refusedSlot") },
  }
  /// A unit write asks the set for the reservation, and beside a step the copy that the step left. Into a slot that
  /// the tenure wrote before it also asks `reuses` as it stands at the write. Beside a step the copy holds the flag
  /// of the step's start, and the writer reads the tenure's mark again at each command.
  action writeUnit(k: int): bool = all {
    if (slots.step == -2) slots.status.get(k) == "reserved" else slots.step == k,
    slots.reuses or not(slots.again),
    slotStep("writeUnit", { ...slots, exposed: slots.exposed.union(Set(k)), wrote: k }),
  }
  /// A stage ends over the set, so not beside a step.
  action abandonStage(k: int): bool = all {
    slots.step == -2, slots.status.get(k) == "reserved",
    slotStep("abandon", { ...slots, status: slots.status.set(k, left(slots, k)), again: false }),
  }
  /// The stage's Publish is recorded in the set before it is sent, ending its reservation.
  action submit(k: int): bool = all {
    slots.step == -2, slots.status.get(k) == "reserved",
    slotStep("submit", { ...slots, status: slots.status.set(k, "submitted"), again: false }),
  }
  /// The recorded Publish is sent; the store may apply it, and its outcome is unknown until a success settles the
  /// set.
  action send(k: int): bool = all {
    slots.status.get(k) == "submitted",
    slotStep("send", { ...slots, status: slots.status.set(k, "pending"), inflight: slots.inflight.union(Set(k)) }),
  }
  /// A recorded Publish the client refused before sending leaves the set: its slot goes where `left` sends it. A
  /// sent Publish stays pending, since the store may still apply it.
  action abandonPending(k: int): bool = all {
    slots.status.get(k) == "submitted",
    slotStep("abandonPending", { ...slots, status: slots.status.set(k, left(slots, k)) }),
  }
  /// The store applies a sent Publish. Under the exact-version CAS every other sent Publish expected the version it
  /// replaced, so none of them can apply afterwards.
  action commit(k: int): bool = all {
    slots.inflight.contains(k), slotStep("commit", { ...slots, named: k, inflight: Set() }),
  }
  /// The acknowledged success of the write the store's slot came from, with no Publish sent after it still in
  /// flight: the set becomes that slot alone.
  action settle = all {
    slots.step == -2,
    if (slots.named == -1) false else slots.status.get(slots.named) == "pending",
    slots.inflight == Set(),
    slotStep("settle", { ...slots, status: SLOTS.mapBy(k =>
      if (k == slots.named) "named"
      else if (Set("named", "submitted", "pending").contains(slots.status.get(k))) left(slots, k)
      else slots.status.get(k)) }),
  }
  /// The acknowledged success of a later own write that names no new checkpoint, a suffix record, extension or
  /// certification, whose log half is `recordSuffix` or `extend`: with no Publish recorded and unsent, the write
  /// followed every Publish still in the set.
  action settleByWrite = all {
    slots.step == -2, count(slots, "submitted") == 0,
    slotStep("settleByWrite", settled(slots)),
  }
  /// A suffix step takes the set to the store lane and leaves a copy of its reservation. Its write names no new
  /// checkpoint.
  action stepOut = all {
    slots.step == -2, count(slots, "submitted") == 0,
    slotStep("stepOut", { ...slots, step: reservedOf(slots) }),
  }
  /// The step ends and the set is back: acknowledged, refused with nothing applied, or with an unknown outcome,
  /// applied or not, which leaves the set as it stood.
  action stepEnd = all {
    slots.step != -2,
    any {
      slotStep("stepAcknowledged", { ...settled(slots), step: -2 }),
      slotStep("stepRefused", { ...slots, step: -2 }),
      slotStep("stepUnknown", { ...slots, step: -2, inflight: Set() }),
    },
  }
  /// Timing-only release of a quarantined slot: outside `step`, the control the grace mutant adds.
  action graceRelease(k: int): bool = all {
    slots.status.get(k) == "quarantined", slotStep("grace", { ...slots, status: slots.status.set(k, "free") }),
  }
  /// A metadata write of the tenure ends in another way than a posted success: a journal block or another command
  /// of the tenure (`k` is -1), or a unit command of the stage on the reserved slot `k`, whose attempt can still land.
  /// The ring stops and keeps its room, and from here on no slot is reserved or written a second time. The mark is
  /// one word of the tenure, which the writer of a unit reads at each command, so the step is offered beside a
  /// suffix step as well. A stage that ends with a unit command out is this step and then `abandonStage`.
  action stray(k: int): bool = all {
    if (k == -1) true else slots.status.get(k) == "reserved" and slots.exposed.contains(k),
    log' = { ...log, turns: false, stop: if (log.turns) log.durable else log.stop },
    slots' = { ...slots, reuses: false, late: if (k == -1) slots.late else slots.late.union(Set(k)) },
    advance("stray"),
  }
  /// Host loss and the successor's takeover: its suffix starts at the predecessor's reserved end with nothing
  /// recorded, the chain is kept, and its fence, under END, ends every earlier attempt, so the set is the store's
  /// slot alone, no slot is exposed, and the successor's ring and slots start with their flags up.
  action takeover = all {
    log.reserved <= LMAX,
    log' = { ...log, start: log.reserved, head: log.reserved, durable: log.reserved, own: false,
             origin: log.reserved, turns: true, stop: -1,
             capacity: minOf(log.floor, log.reserved) + J },
    slots' = { status: SLOTS.mapBy(k => if (k == slots.named) "named" else "free"), named: slots.named,
               exposed: Set(), wrote: -1, inflight: Set(), step: -2, reuses: true, again: false, late: Set() },
    advance("takeover"),
  }

  action step = any {
    nondet r = 1.to(J).oneOf() recordSuffix(r),
    nondet end = 0.to(LMAX + J).oneOf() extend(end),
    appendBlock,
    written,
    nondet c = LSNS.oneOf() publish(c),
    nondet k = SLOTS.oneOf() reserve(k),
    nondet k = SLOTS.oneOf() writeUnit(k),
    nondet k = SLOTS.oneOf() abandonStage(k),
    nondet k = SLOTS.oneOf() submit(k),
    nondet k = SLOTS.oneOf() send(k),
    nondet k = SLOTS.oneOf() commit(k),
    settle,
    settleByWrite,
    stepOut,
    stepEnd,
    nondet k = SLOTS.oneOf() abandonPending(k),
    nondet k = SLOTS.union(Set(-1)).oneOf() stray(k),
    takeover,
  }

  val LogInductive = logInv(log) and historyOwnsUnits(log) and typedLog(log)
  /// RESERVED-APART: the set that a step returns holds the reservation that the step's copy named, whatever the step's
  /// end, so the stage that wrote under the copy goes on under the set.
  val StepKeepsReservation =
    Set("stepAcknowledged", "stepRefused", "stepUnknown").contains(ev) implies reservedOf(slots) == prior._2.step
  /// A slot is reserved a second time, and written a second time, only where no attempt of an earlier unit write
  /// can still land on it.
  val SecondUseIsSettled = and {
    (ev == "reserve" and slots.again) implies not(prior._2.late.contains(reservedOf(slots))),
    (ev == "writeUnit" and prior._2.again) implies not(prior._2.late.contains(slots.wrote)),
  }
  val SlotInductive = slotInv(slots) and namedNotReserved(slots) and StepKeepsReservation and SecondUseIsSettled
  /// A unit write lands on a slot other than the one the store names.
  val WriteMissesNamed = ev == "writeUnit" implies slots.wrote != slots.named
  val RefusalChangesNothing =
    Set("refusedChain", "refusedClosed", "refusedReserved", "refusedQueue", "refusedSlot").contains(ev)
      implies (log, slots) == prior
  val safety = LogInductive and SlotInductive and WriteMissesNamed and RefusalChangesNothing

  val witnessRefusedChain = ev == "refusedChain"
  val witnessRefusedQueue = ev == "refusedQueue"
  val witnessRefusedReserved = ev == "refusedReserved"
  val witnessRefusedSlot = ev == "refusedSlot"
  val witnessChainCleared = ev == "publish" and prior._1.chain == CHAIN and log.chain < CHAIN
  val witnessWrapped = ev == "append" and log.head > J
  val witnessQuarantined = SLOTS.exists(k => slots.status.get(k) == "quarantined")
  val witnessSettled = ev == "settle"
  val witnessTakeoverNamed = ev == "takeover" and slots.named != -1
  val witnessWriteBesideNamed = ev == "writeUnit" and slots.named != -1
  val witnessAbandonedPending = ev == "abandonPending"
  val witnessSettledByWrite = ev == "settleByWrite" and prior._2.inflight != Set()
  /// A step ends unknown, applied at the store, behind a unit write that its copy admitted.
  val witnessWriteBesideStep = ev == "stepUnknown" and prior._2.step != -2 and slots.wrote == prior._2.step
  /// A block of a turning tenure is appended past the tenure's first region.
  val witnessSecondLap = ev == "append" and log.head > log.origin + J
  /// A reservation takes a slot that the tenure wrote before.
  val witnessReservedAgain = ev == "reserve" and slots.again
  /// A write ends badly beside a suffix step whose copy names a slot in its second use.
  val witnessStrayBesideStep = ev == "stray" and prior._2.step != -2 and slots.again
}
