/// One rewrite in place on a local drive. An object that is much read is written once more at its own place, from the
/// bytes that a hit just read and verified, and that place holds a published object while the write is open.
///
/// The instance is two keys, two places with one copy of each, a record of two blocks a place and tenures that follow
/// one another on one host. At the start object 1 of key 1 lies on place 1 and object 2 of key 2 on place 2. Its steps:
/// - a hit arrives (`ask`), reads the block with the header and then the second one (`read`), and decides a rewrite
///   where it read both and has a slot of the drive's queue in hand; from the decision on a new hit of the place waits,
///   until it goes on (`release`) or ends at its own deadline (`expire`);
/// - a decided rewrite is submitted behind the open reads of its place (`submit`), or given up ahead of the submit
///   (`giveUp`); each of its blocks lands by itself (`land`), and it ends with success (`endWell`), with an error or
///   short (`endBadly`) or passes its deadline (`deadline`);
/// - an eviction (`evict`), an INVALIDATE (`invalidate`), a fill (`fill`, `start`, `publish`), a journal block's
///   durable write (`flush`), the maintenance call that takes a failed record out (`maintain`) and the return of a
///   place (`giveBack`);
/// - a close, a loss of the authority or a loss of the grant (`lose`);
/// - a reset of the controller or a kill of the process (`stop`), and a warm or a cold open behind it (`open`).
///
/// COMPLETED-LANDS-NO-LATER, a premise: a write that ends with success has landed whole and lands no later. Every other
/// end leaves the blocks that did not land able to land, from a buffer that another hand can fill (`alter`).
/// OPEN-COMMAND-MEMORY, a premise: a kill gives the memory of an open write to others, and the drive goes on taking
/// bytes from it until the next open. A reset leaves that memory as it was.
/// STOPPED-ENDS-LANDING, a premise with the switch `DISABLE`: the next open ends every write of the ended tenure.
/// DURABLE, a premise: what landed is on the drive behind every cut.
module rewrite {
  /// The steps of a run. A bound of 0 counts none, and the search is of the whole state graph.
  const BOUND: int
  const TENURES: int
  const FILLS: int
  /// The keys that are much read. Hits ask for these alone.
  const READ: Set[int]
  /// The most hits and the most rewrites at one time.
  const HITS: int
  const LIMIT: int
  /// From where on a new hit of the place waits: "decision" or "submit".
  const CLOSES: str
  /// What a cut leaves of a block whose write was under way. "whole": the old bytes or the new ones. "torn": other
  /// bytes as well. "wide": other bytes as well, on the unit that the drive updates at once, and the last block of
  /// place 1 and the first of place 2 are one unit.
  const DRIVE: str
  const DISABLE: bool

  /// An object: `id` stands for its allocation, its version and its bytes.
  type Entry = {key: int, id: int, place: int}
  /// `stage` is "none", "reading" or "waiting". `got` counts the blocks read, `first` is the block with the header as
  /// it was read, and `waited` counts the rewrites that the hit waited for.
  type Hit = {stage: str, entry: Entry, got: int, first: int, waited: int}
  /// `stage` is "none", "decided" ahead of the submit, "open" and, behind its deadline with no terminal, "overdue".
  /// `slot` says that it holds a slot of the drive's queue, and `bytes` is the hit's buffer.
  type Rewrite = {stage: str, slot: bool, entry: Entry, bytes: int -> int}
  /// One block of a rewrite that can still land. `loose` says that its buffer has gone to another hand.
  type Attempt = {entry: Entry, block: int, byte: int, loose: bool}
  /// `stage` is "none", "waits" for a slot or "writing".
  type Fill = {stage: str, entry: Entry}
  /// A journal block: the objects it removes and the ones it inserts.
  type Block = {gone: Set[Entry], new: Set[Entry]}
  /// `phase` is "serving" or "down". `lost` is what the owner lost: "none", "close", "authority" or "grant". `index` is
  /// the owner's memory, `named` what a load finds in the checkpoint and the durable journal, `queue` the blocks behind
  /// it, and `barred` the acknowledged INVALIDATEs in the store. `due` are the records that the next maintenance call
  /// takes out. `leaving` are the objects that left the index and whose places are still to come back, `free` the
  /// places to give, and `failed` the ones held for the attach.
  ///
  /// Ghosts: `out` and `overdue` are the rewrites with no terminal ahead of their deadline and behind it, and `ended`
  /// the ones whose terminal was no success or came behind the deadline. `doubted` are the objects of which a rewrite's
  /// buffer went to another hand with a block still to land, and `broken` the rules that a step broke.
  type State = {
    phase: str, tenure: int, lost: str, index: Set[Entry], named: Set[Entry], queue: List[Block], barred: Set[int],
    leaving: Set[Entry], free: Set[int], failed: Set[int], due: Set[Entry], hits: int -> Hit,
    rewrites: int -> Rewrite, flying: Set[Attempt], filling: Fill, issued: int, medium: int -> int -> int,
    out: Set[Entry], overdue: Set[Entry], ended: Set[Entry], doubted: Set[int], broken: Set[str]
  }
  var st: State
  var turn: int

  pure val PLACES = Set(1, 2)
  pure val KEYS = Set(1, 2)
  /// The block with the header and the first piece, and the block with the second piece and the padding.
  pure val BLOCKS = Set(0, 1)
  /// Bytes that are no block of a record.
  pure val JUNK = 0
  pure def object(key: int, id: int, place: int): Entry = {key: key, id: id, place: place}
  pure val FIRST = object(1, 1, 1)
  pure val SECOND = object(2, 2, 2)
  pure val NOBODY = object(0, 0, 0)
  pure val NO_HIT: Hit = {stage: "none", entry: NOBODY, got: 0, first: JUNK, waited: 0}
  pure val NO_REWRITE: Rewrite = {stage: "none", slot: false, entry: NOBODY, bytes: BLOCKS.mapBy(_ => JUNK)}
  pure val NO_FILL: Fill = {stage: "none", entry: NOBODY}
  /// What another hand puts into a buffer: no record, or the record of an object of the other key.
  pure def foreign(id: int): Set[int] = Set(JUNK, if (id == 2) 1 else 2)
  /// The stages of a rewrite behind which a new hit of its place waits.
  def closed: Set[str] = if (CLOSES == "decision") Set("decided", "open", "overdue") else Set("open", "overdue")

  def seats: Set[int] = 1.to(HITS)
  def hit(h: int): Hit = st.hits.get(h)
  def rewrite(p: int): Rewrite = st.rewrites.get(p)
  def readsOf(p: int): Set[int] = seats.filter(h => hit(h).stage == "reading" and hit(h).entry.place == p)
  def waitsFor(p: int): Set[int] = seats.filter(h => hit(h).stage == "waiting" and hit(h).entry.place == p)
  pure def atDrive(r: Rewrite): bool = r.stage == "open" or r.stage == "overdue"
  def serving: bool = st.phase == "serving"
  /// An owner that takes new objects. A lost grant is of the hits and the rewrites alone.
  def owns: bool = serving and not(Set("close", "authority").contains(st.lost))
  pure def withHit(s: State, h: int, x: Hit): State = {...s, hits: s.hits.set(h, x)}
  pure def withRewrite(s: State, p: int, r: Rewrite): State = {...s, rewrites: s.rewrites.set(p, r)}
  /// Records that a step broke `rule` where `held` is false.
  pure def noted(s: State, rule: str, held: bool): State =
    if (held) s else {...s, broken: s.broken.union(Set(rule))}
  /// What the index, the journal, the checkpoint and the store name, and the identities that were issued.
  pure def names(s: State): (Set[Entry], Set[Entry], List[Block], Set[int], int) =
    (s.index, s.named, s.queue, s.barred, s.issued)
  /// A step of a rewrite that names nothing anew.
  def quiet(s: State): State = noted(s, "names", names(s) == names(st))

  action tick = all {BOUND == 0 or turn < BOUND, turn' = if (BOUND == 0) 0 else turn + 1}
  action init = all {
    st' = {phase: "serving", tenure: 1, lost: "none", index: Set(FIRST, SECOND), named: Set(FIRST, SECOND),
      queue: List(), barred: Set(), leaving: Set(), free: Set(), failed: Set(), due: Set(),
      hits: seats.mapBy(_ => NO_HIT),
      rewrites: PLACES.mapBy(_ => NO_REWRITE), flying: Set(), filling: NO_FILL, issued: 2,
      medium: PLACES.mapBy(p => BLOCKS.mapBy(_ => p)), out: Set(), overdue: Set(), ended: Set(), doubted: Set(),
      broken: Set()},
    turn' = 0
  }

  /// The exact record `e` leaves by the durable removal: the index and the journal at once, and its place later. One
  /// that has left already leaves nothing more.
  pure def left(s: State, e: Entry): State = {
    val exact = s.index.filter(x => x == e)
    if (exact == Set()) s
    else {...s, index: s.index.exclude(exact), leaving: s.leaving.union(exact),
      queue: s.queue.append({gone: exact, new: Set()})}
  }
  /// The mark behind a bad end, a deadline or a failed read. The record stays listed until the next maintenance call,
  /// and its place is held for the rest of the attach.
  pure def lost(s: State, e: Entry): State = {...s, due: s.due.union(Set(e)), failed: s.failed.union(Set(e.place))}
  /// The maintenance call takes the marked record `e` out, and no other object.
  action maintain(e: Entry): bool = {
    val gone = left(st, e)
    all {
      tick, serving, st.due.contains(e),
      st' = noted({...gone, due: gone.due.exclude(Set(e))}, "successor",
        st.index.exclude(Set(e)).forall(x => gone.index.contains(x)))
    }
  }

  /// A hit of `k` arrives. It waits where a rewrite closes its place, and reads at once elsewhere.
  action ask(h: int, k: int): bool = {
    nondet e = st.index.filter(x => x.key == k).oneOf()
    val stage = rewrite(e.place).stage
    val waits = closed.contains(stage)
    all {
      tick, serving, st.lost == "none", hit(h).stage == "none", seats.forall(g => g < h implies hit(g).stage != "none"),
      st' = noted(withHit(st, h, {...NO_HIT, stage: if (waits) "waiting" else "reading", entry: e,
        waited: if (waits) 1 else 0}), "start", waits or stage == "none")
    }
  }
  /// What a hit asks of a block ahead of its bytes: of the first one the record's identity, of each its checksum.
  pure def passes(e: Entry, block: int, byte: int): bool = {
    val named = byte == e.id
    val summed = byte == e.id
    if (block == 0) named else summed
  }
  /// The next block of a hit. `last` ends the hit behind it, and a hit can end behind its first block. A hit that read
  /// the whole record can leave its buffer to a rewrite (`asks`). The rewrite is decided with a slot of the drive's
  /// queue in hand (`room`), below the limit of the rewrites, while no fill waits for a slot and no hit waits for the
  /// place, and never on a place that a failed write or read marked. Without a slot nothing is decided. A block that
  /// fails its check ends the hit as a miss, and that record is marked.
  action read(h: int, last: bool, asks: bool, room: bool): bool = {
    val e = hit(h).entry
    val at = hit(h).got
    val byte = st.medium.get(e.place).get(at)
    val whole = at == 1
    val few = PLACES.filter(p => rewrite(p).stage != "none").size() < LIMIT
    val yields = st.filling.stage != "waits"
    val unawaited = waitsFor(e.place) == Set()
    val unmarked = not(st.failed.contains(e.place))
    val decides = asks and room
    val judged = noted(st, "own", byte == e.id)
    val over = withHit(judged, h, NO_HIT)
    val decided = {...withRewrite(over, e.place, {stage: "decided", slot: room, entry: e,
        bytes: BLOCKS.mapBy(b => if (b == at) byte else if (b < at) hit(h).first else JUNK)}),
      hits: seats.mapBy(g => if (waitsFor(e.place).contains(g)) {...hit(g), waited: hit(g).waited + 1}
        else over.hits.get(g))}
    all {
      tick, serving, hit(h).stage == "reading", at == 1 implies last, asks implies (last and whole),
      asks implies (rewrite(e.place).stage == "none" and few and yields and unawaited and unmarked),
      st' = if (not(passes(e, at, byte))) lost(withHit(st, h, NO_HIT), e)
        else if (not(last)) withHit(judged, h, {...hit(h), got: at + 1, first: byte})
        else if (decides) noted(decided, "fill", st.filling.stage != "waits")
        else over
    }
  }
  /// A hit that waited goes on once its place is open or its record has left. It reads the owner's state and the
  /// record's listing again.
  action release(h: int): bool = {
    val e = hit(h).entry
    val goesOn = st.lost == "none"
    val still = st.index.contains(e)
    all {
      tick, serving, hit(h).stage == "waiting",
      not(closed.contains(rewrite(e.place).stage)) or not(st.index.contains(e)),
      st' = if (goesOn and still)
          noted(withHit(st, h, {...NO_HIT, stage: "reading", entry: e}), "release",
            st.lost == "none" and st.index.contains(e))
        else withHit(st, h, NO_HIT)
    }
  }
  action expire(h: int): bool = all {
    tick, serving, hit(h).stage == "waiting", st' = withHit(st, h, NO_HIT)
  }

  /// The submit of a decided rewrite, behind the open reads of its place. It reads the owner's state and the record's
  /// listing again.
  action submit(p: int): bool = {
    val r = rewrite(p)
    val e = r.entry
    val ruled = st.lost == "none"
    val listed = st.index.contains(e)
    val alone = readsOf(p) == Set()
    val loose = false
    val sent = {...withRewrite(st, p, {...r, stage: "open"}), out: st.out.union(Set(e)),
      flying: st.flying.union(BLOCKS.map(b => {entry: e, block: b, byte: r.bytes.get(b), loose: loose}))}
    all {
      tick, serving, r.stage == "decided", r.slot, ruled, listed, alone,
      st' = quiet(noted(sent, "submit", st.lost == "none" and st.index.contains(e)))
    }
  }
  /// A decided rewrite is given up at any step ahead of its submit. The owner counts the ticks that it waits for open
  /// reads, and `giveUp` stands for the end of that count and for a record or an owner's state that went. The slot goes
  /// back, the held hits go on, and nothing was sent. The next decision asks what the first one asked.
  action giveUp(p: int): bool = {
    val unsent = rewrite(p).stage == "decided"
    val kept = false
    all {tick, serving, unsent, st' = withRewrite(st, p, {...NO_REWRITE, slot: kept})}
  }

  /// A block of a rewrite lands, in any order with the other one, behind a bad end and behind the owner's end as well.
  action land(p: int, b: int): bool = {
    nondet a = st.flying.filter(x => x.entry.place == p and x.block == b).oneOf()
    all {
      tick, st' = {...st, flying: st.flying.exclude(Set(a)),
        medium: st.medium.set(p, st.medium.get(p).set(b, a.byte))}
    }
  }
  /// Another hand fills a buffer that went back with a block still to land.
  action alter(p: int, b: int, byte: int): bool = {
    nondet a = st.flying.filter(x => x.entry.place == p and x.block == b and x.loose).oneOf()
    all {
      tick, a.byte == a.entry.id, foreign(a.entry.id).contains(byte),
      st' = {...st, flying: st.flying.exclude(Set(a)).union(Set({...a, byte: byte}))}
    }
  }
  def toLand(e: Entry): Set[Attempt] = st.flying.filter(a => a.entry == e)
  /// The buffer of the rewrite of `e` goes back.
  pure def loosened(s: State, e: Entry): State =
    {...s, flying: s.flying.map(a => if (a.entry == e) {...a, loose: true} else a),
      doubted: if (s.flying.exists(a => a.entry == e)) s.doubted.union(Set(e.id)) else s.doubted}
  /// The terminal of the rewrite of `e` in the ghosts: `bad` where it was no success or came behind the deadline.
  pure def closedOut(s: State, e: Entry, bad: bool): State =
    {...s, out: s.out.exclude(Set(e)), overdue: s.overdue.exclude(Set(e)),
      ended: if (bad) s.ended.union(Set(e)) else s.ended}
  /// A success: every block has landed.
  action endWell(p: int): bool = {
    val e = rewrite(p).entry
    all {
      tick, serving, atDrive(rewrite(p)), toLand(e) == Set(),
      st' = quiet(closedOut(withRewrite(st, p, NO_REWRITE), e, st.overdue.contains(e)))
    }
  }
  /// An error, whatever landed, or a short end with a block that did not land. The record is marked, and the buffer
  /// goes back.
  action endBadly(p: int, end: str): bool = {
    val e = rewrite(p).entry
    val bad = true
    val over = withRewrite(st, p, NO_REWRITE)
    all {
      tick, serving, atDrive(rewrite(p)), end == "short" implies toLand(e) != Set(),
      st' = quiet(closedOut(loosened(if (bad) lost(over, e) else over, e), e, true))
    }
  }
  /// The deadline of a rewrite with no terminal. The record is marked, as behind a bad end, and the rewrite keeps its
  /// place and its buffer until the terminal.
  action deadline(p: int): bool = {
    val e = rewrite(p).entry
    val over = withRewrite(st, p, {...rewrite(p), stage: "overdue"})
    all {
      tick, serving, rewrite(p).stage == "open",
      st' = quiet({...lost(over, e), out: st.out.exclude(Set(e)), overdue: st.overdue.union(Set(e))})
    }
  }

  action evict(e: Entry): bool = all {tick, owns, st.index.contains(e), st' = left(st, e)}
  /// The owner acknowledges an INVALIDATE once the store bars the version.
  action invalidate(e: Entry): bool = all {
    tick, owns, st.index.contains(e), st' = {...left(st, e), barred: st.barred.union(Set(e.id))}
  }
  action flush = all {
    tick, serving, st.queue.length() > 0,
    st' = {...st, named: st.named.exclude(st.queue[0].gone).union(st.queue[0].new), queue: st.queue.tail()}
  }
  /// The place of an object that left comes back behind its durable removal, the last read of it and the terminal of a
  /// rewrite there, and in this attach never behind a bad end or a deadline.
  action giveBack(e: Entry): bool = {
    val durable = st.queue.indices().forall(i => not(st.queue[i].gone.contains(e)))
    val unread = readsOf(e.place) == Set()
    val idle = not(atDrive(rewrite(e.place)))
    val sound = not(st.failed.contains(e.place))
    all {
      tick, serving, st.leaving.contains(e), durable, unread, idle, sound,
      st' = {...st, leaving: st.leaving.exclude(Set(e)), free: st.free.union(Set(e.place))}
    }
  }
  /// A fill of `k` takes a free place. It waits where the drive's queue has no slot for it (`room`).
  action fill(k: int, p: int, room: bool): bool = {
    val e = object(k, st.issued + 1, p)
    val taken = {...st, free: st.free.exclude(Set(p)), issued: st.issued + 1,
      filling: {stage: if (room) "writing" else "waits", entry: e}}
    all {
      tick, owns, st.filling.stage == "none", st.issued < 2 + FILLS, st.free.contains(p),
      st' = if (room) {...taken, medium: st.medium.set(p, st.medium.get(p).set(0, e.id))} else taken
    }
  }
  action start = {
    val e = st.filling.entry
    all {
      tick, owns, st.filling.stage == "waits",
      st' = {...st, filling: {...st.filling, stage: "writing"},
        medium: st.medium.set(e.place, st.medium.get(e.place).set(0, e.id))}
    }
  }
  /// The fill's last block has landed, and its entry takes the place of an older one of its key.
  action publish = {
    val e = st.filling.entry
    val old = st.index.filter(x => x.key == e.key)
    all {
      tick, owns, st.filling.stage == "writing",
      st' = {...st, filling: NO_FILL, index: st.index.exclude(old).union(Set(e)), leaving: st.leaving.union(old),
        queue: st.queue.append({gone: old, new: Set(e)}),
        medium: st.medium.set(e.place, st.medium.get(e.place).set(1, e.id))}
    }
  }
  action lose(what: str): bool = all {
    tick, serving, st.lost == "none", Set("close", "authority", "grant").contains(what), st' = {...st, lost: what}
  }

  /// The tenure ends with what it had under way. `n` blocks of its journal are durable that it did not see end.
  action stop(kind: str, n: int): bool = all {
    tick, serving, st.tenure < TENURES, n <= st.queue.length(),
    st' = {...st, phase: "down", lost: "none", index: Set(), queue: List(), leaving: Set(), free: Set(),
      failed: Set(), due: Set(), hits: seats.mapBy(_ => NO_HIT), rewrites: PLACES.mapBy(_ => NO_REWRITE),
      filling: NO_FILL,
      named: st.queue.slice(0, n).foldl(st.named, (x, b) => x.exclude(b.gone).union(b.new)),
      flying: st.flying.map(a => {...a, loose: a.loose or kind == "kill"}),
      doubted: if (kind == "kill") st.doubted.union(st.flying.map(a => a.entry.id)) else st.doubted,
      out: Set(), overdue: Set(), ended: Set()}
  }
  /// The next start on the same host. Its connect disables the controller, which ends each write that is still open and
  /// cuts the ones under way (`cut`). A warm open lists what the checkpoint and the journal name, less what the store
  /// bars. A cold open lists nothing.
  action open(kind: str, cut: Set[Attempt]): bool = all {
    tick, st.phase == "down", cut.forall(a => st.flying.contains(a)), DRIVE == "whole" implies cut == Set(),
    st' = {
      val listed = if (kind == "warm") st.named.filter(e => not(st.barred.contains(e.id))) else Set()
      val across = DRIVE == "wide" and cut.exists(a => a.entry.place + a.block == 2)
      {...st, phase: "serving", tenure: st.tenure + 1, index: listed, named: if (kind == "warm") st.named else Set(),
        free: PLACES.exclude(listed.map(e => e.place)), flying: if (DISABLE) Set() else st.flying,
        medium: PLACES.mapBy(p => BLOCKS.mapBy(b =>
          if (cut.exists(a => a.entry.place == p and a.block == b) or (across and p + b == 2)) JUNK
          else st.medium.get(p).get(b)))}
    }
  }

  action step = any {
    nondet h = seats.oneOf()
    nondet k = READ.oneOf()
    ask(h, k),
    nondet h = seats.oneOf()
    nondet last = Set(true, false).oneOf()
    nondet asks = Set(true, false).oneOf()
    nondet room = Set(true, false).oneOf()
    read(h, last, asks, room),
    nondet h = seats.oneOf()
    any { release(h), expire(h) },
    nondet p = PLACES.oneOf()
    any { submit(p), giveUp(p), endWell(p), endBadly(p, "error"), endBadly(p, "short"), deadline(p) },
    nondet p = PLACES.oneOf()
    nondet b = BLOCKS.oneOf()
    land(p, b),
    nondet p = PLACES.oneOf()
    nondet b = BLOCKS.oneOf()
    nondet byte = foreign(1).union(foreign(2)).oneOf()
    alter(p, b, byte),
    nondet e = st.index.oneOf()
    any { evict(e), invalidate(e) },
    flush, start, publish,
    nondet e = st.due.oneOf()
    maintain(e),
    nondet e = st.leaving.oneOf()
    giveBack(e),
    nondet k = KEYS.oneOf()
    nondet p = PLACES.oneOf()
    nondet room = Set(true, false).oneOf()
    fill(k, p, room),
    nondet what = Set("close", "authority", "grant").oneOf()
    lose(what),
    nondet kind = Set("reset", "kill").oneOf()
    nondet n = 0.to(2 + 2 * FILLS).oneOf()
    stop(kind, n),
    nondet kind = Set("warm", "cold").oneOf()
    nondet cut = (if (DRIVE == "whole") Set(Set()) else st.flying.powerset()).oneOf()
    open(kind, cut),
  }

  /// Where each open read goes on and each submit is made that can be, a decided rewrite leaves its stage with no help
  /// from the count of ticks: it goes out, or its record or its owner's state went and it is given up.
  temporal progress = and {
    seats.forall(h => weakFair(any { read(h, false, false, false), read(h, true, false, false) }, (st, turn))),
    PLACES.forall(p => strongFair(submit(p), (st, turn))),
    PLACES.forall(p => weakFair(all { st.lost != "none" or not(st.index.contains(rewrite(p).entry)), giveUp(p) },
      (st, turn))),
  } implies always(PLACES.forall(p => rewrite(p).stage == "decided" implies eventually(rewrite(p).stage != "decided")))
  /// Where the count of ticks ends, each open rewrite has its deadline, each marked record leaves and each held hit
  /// goes on once it can, no hit waits for ever, also beside an open read that never ends.
  temporal holdEnds = and {
    PLACES.forall(p => weakFair(giveUp(p), (st, turn))),
    PLACES.forall(p => weakFair(deadline(p), (st, turn))),
    Set(FIRST, SECOND).forall(e => weakFair(maintain(e), (st, turn))),
    seats.forall(h => weakFair(release(h), (st, turn))),
  } implies always(seats.forall(h => hit(h).stage == "waiting" implies eventually(hit(h).stage != "waiting")))

  /// Each byte that a hit hands out is of the object that it asked for, whatever part of a rewrite has landed.
  val HitReturnsItsOwnBytes = not(st.broken.contains("own"))
  /// While the owner waits for a rewrite's terminal, each block still to land holds the record's own bytes.
  val RewriteChangesNoByte = st.flying.forall(a => st.out.contains(a.entry) implies a.byte == a.entry.id)
  /// A rewrite's submit and each of its ends leave the index, the journal, the checkpoint and the store as they were,
  /// and issue no identity.
  val RewriteNamesNothingAnew = not(st.broken.contains("names"))
  /// The place of `e` is not free, and no fill and no other object has it.
  def untaken(e: Entry): bool = not(st.free.contains(e.place)) and st.filling.entry.place != e.place
    and st.index.forall(x => x.place == e.place implies x == e)
  val OpenPlaceGoesToNobody = st.out.forall(e => untaken(e))
  /// A record whose rewrite ended badly or passed its deadline is marked for the next maintenance call while it is
  /// listed. Once it is not, its removal is in the journal.
  val FailedRecordLeaves = st.ended.union(st.overdue).forall(e =>
    if (st.index.contains(e)) st.due.contains(e)
    else st.named.contains(e) implies st.queue.indices().exists(i => st.queue[i].gone.contains(e)))
  val FailedPlaceStaysHeld = st.ended.forall(e => untaken(e))
  /// From such a terminal on the record is no source of another rewrite, since a block of the first can still land.
  val FailedRecordIsNoSource = PLACES.forall(p =>
    Set("decided", "open").contains(rewrite(p).stage) implies not(st.ended.contains(rewrite(p).entry)))
  /// The removal of a failed record takes no other object out of the index.
  val SuccessorIsUntouched = not(st.broken.contains("successor"))
  /// Behind a deadline with no terminal the place and the buffer are held as ahead of it.
  val DeadlineIsNoEnd = st.overdue.forall(e => untaken(e) and toLand(e).forall(a => not(a.loose)))
  /// What a restart lists it serves whole or misses: a block that passes a hit's questions is the object's own, and no
  /// barred version is listed.
  val RestartServesWholeOrMisses = st.tenure > 1 implies st.index.forall(e => not(st.barred.contains(e.id))
    and BLOCKS.forall(b => {
      val byte = st.medium.get(e.place).get(b)
      passes(e, b, byte) implies byte == e.id
    }))
  /// Each listed object lies whole on its place, in each tenure, but for one whose own rewrite lost its buffer with a
  /// block still to land.
  val ListedObjectLiesWhole = st.index.forall(e => st.doubted.contains(e.id)
    or BLOCKS.forall(b => st.medium.get(e.place).get(b) == e.id))
  def waiting: Set[int] = seats.filter(h => hit(h).stage == "waiting")
  val NoHitWaitsForASlot = waiting.forall(h => rewrite(hit(h).entry.place).stage == "decided" implies
    rewrite(hit(h).entry.place).slot)
  /// Behind its terminal and behind a give-up a rewrite holds no slot.
  val SlotGoesBack = PLACES.forall(p => rewrite(p).stage == "none" implies not(rewrite(p).slot))
  /// A hit waits for one rewrite of its place, the one that was decided ahead of it.
  val HitWaitsForOneRewrite = waiting.forall(h => hit(h).waited == 1)
  /// No read starts on a place between the decision to write it again and the give-up or the terminal. So a hit that
  /// waits there waits for the reads that were open at the decision or for the give-up, whichever ends first, and for
  /// one terminal, or behind the deadline for the maintenance call.
  val NoReadStartsBehindTheDecision = not(st.broken.contains("start"))
  /// The owner's state and the record's listing stood at each submit and where each held hit went on.
  val AuthorityIsReadAgain = not(st.broken.contains("submit")) and not(st.broken.contains("release"))
  val RewriteIsAlone = st.out.union(st.overdue).forall(e => readsOf(e.place) == Set())
  val RewritesAreFew = PLACES.filter(p => rewrite(p).stage != "none").size() <= LIMIT
  val RewriteYieldsToFills = not(st.broken.contains("fill"))
  /// The rules that hold on each kind of `DRIVE`.
  val anyDrive = HitReturnsItsOwnBytes and RewriteChangesNoByte and RewriteNamesNothingAnew and OpenPlaceGoesToNobody
    and FailedRecordLeaves and FailedPlaceStaysHeld and FailedRecordIsNoSource and SuccessorIsUntouched
    and DeadlineIsNoEnd and RestartServesWholeOrMisses and NoHitWaitsForASlot and SlotGoesBack
    and HitWaitsForOneRewrite and NoReadStartsBehindTheDecision and AuthorityIsReadAgain and RewriteIsAlone
    and RewritesAreFew and RewriteYieldsToFills
  val safety = ListedObjectLiesWhole and anyDrive
}
