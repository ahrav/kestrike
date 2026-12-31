/// One rewrite in place on a local drive. An object that is much read is written once more at its own place, from the
/// bytes that a hit just read and verified, and that place holds a published object while the write is open.
///
/// The instance is two keys, two places with one copy of each, a record of two blocks a place and tenures that follow
/// one another on one host. At the start object 1 of key 1 lies on place 1 and object 2 of key 2 on place 2. Its steps:
/// - a hit arrives (`ask`), reads the block with the header and then the second one (`read`), and decides a rewrite
///   where it read both and has a slot of the drive's queue in hand; from the decision on a new hit of the place waits,
///   until it goes on (`release`) or ends at its own deadline (`expire`);
/// - with `FOLLOWS` the hit that asked for a rewrite keeps its bytes under it, and hands them out behind its end
///   (`answer`) or leaves ahead of that (`leave`);
/// - a decided rewrite is submitted behind the open reads of its place (`submit`), or given up ahead of the submit
///   (`giveUp`); each of its blocks lands by itself (`land`), and each of its commands ends with success (`endWell`),
///   with an error or short (`endBadly`), or the rewrite passes its deadline (`deadline`);
/// - with `COMMANDS` at 2 the record is longer than one command of the drive: a hit reads it in two, and a rewrite of
///   it goes out in the same two, one step each. The rewrite is decided at the check of the first piece, and the hit
///   reads the second one under it. Where that read fails or its hit leaves (`desert`), the rewrite is dropped. The
///   second command leaves behind the first or not at all (`cut`);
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
/// Behind a kill the next open stands for the first disable of the controller, in both premises. A start's proof under a
/// mark of the running boot can make that disable ahead of the connect.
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
  /// The commands of the drive that one record takes: 1, or 2 with a block in each.
  const COMMANDS: int
  /// Whether the hit that asked for a rewrite is followed to its answer. Elsewhere it is over at the decision.
  const FOLLOWS: bool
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
  /// it was read, and `waited` counts the rewrites that the hit waited for. `source` says that a rewrite waits for the
  /// hit's second piece.
  type Hit = {stage: str, entry: Entry, got: int, first: int, waited: int, source: bool}
  /// `stage` is "none", "gathering" while it waits for its second piece, "decided" ahead of the submit, "open" and,
  /// behind its deadline with no terminal, "overdue".
  /// `slots` counts the slots of the drive's queue that it holds, and `bytes` are the hit's buffers, one for each
  /// command. `sent` counts the commands that left, `over` are the ones that ended or that will not leave, and `bad`
  /// says that one of them ended badly or that the deadline passed.
  type Rewrite = {stage: str, slots: int, entry: Entry, bytes: int -> int, sent: int, over: Set[int], bad: bool}
  /// The hit that asked for the rewrite of a place. `stage` is "none", "holding" under the rewrite and "verified"
  /// behind its end, until the hit hands its bytes out.
  type Asker = {stage: str, entry: Entry}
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
  /// the ones whose terminal was no success or came behind the deadline. `unwell` are the open ones of which a command
  /// ended in no success. `doubted` are the objects of which a rewrite's
  /// buffer went to another hand with a block still to land, and `broken` the rules that a step broke.
  type State = {
    phase: str, tenure: int, lost: str, index: Set[Entry], named: Set[Entry], queue: List[Block], barred: Set[int],
    leaving: Set[Entry], free: Set[int], failed: Set[int], due: Set[Entry], hits: int -> Hit,
    rewrites: int -> Rewrite, askers: int -> Asker, flying: Set[Attempt], filling: Fill, issued: int,
    medium: int -> int -> int,
    out: Set[Entry], overdue: Set[Entry], ended: Set[Entry], unwell: Set[Entry], doubted: Set[int], broken: Set[str]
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
  pure val NO_HIT: Hit = {stage: "none", entry: NOBODY, got: 0, first: JUNK, waited: 0, source: false}
  pure val NO_REWRITE: Rewrite = {stage: "none", slots: 0, entry: NOBODY, bytes: BLOCKS.mapBy(_ => JUNK), sent: 0,
    over: Set(), bad: false}
  pure val NO_ASKER: Asker = {stage: "none", entry: NOBODY}
  pure val NO_FILL: Fill = {stage: "none", entry: NOBODY}
  /// What another hand puts into a buffer: no record, or the record of an object of the other key.
  pure def foreign(id: int): Set[int] = Set(JUNK, if (id == 2) 1 else 2)
  /// The stages of a rewrite behind which a new hit of its place waits.
  def closed: Set[str] =
    if (CLOSES == "decision") Set("gathering", "decided", "open", "overdue") else Set("open", "overdue")

  def commands: Set[int] = 0.to(COMMANDS - 1)
  /// The blocks that command `c` writes.
  def blocksOf(c: int): Set[int] = if (COMMANDS == 1) BLOCKS else Set(c)

  def seats: Set[int] = 1.to(HITS)
  def hit(h: int): Hit = st.hits.get(h)
  def rewrite(p: int): Rewrite = st.rewrites.get(p)
  def asker(p: int): Asker = st.askers.get(p)
  def readsOf(p: int): Set[int] = seats.filter(h => hit(h).stage == "reading" and hit(h).entry.place == p)
  def waitsFor(p: int): Set[int] = seats.filter(h => hit(h).stage == "waiting" and hit(h).entry.place == p)
  pure def atDrive(r: Rewrite): bool = r.stage == "open" or r.stage == "overdue"
  def serving: bool = st.phase == "serving"
  /// An owner that takes new objects. A lost grant is of the hits and the rewrites alone.
  def owns: bool = serving and not(Set("close", "authority").contains(st.lost))
  pure def withHit(s: State, h: int, x: Hit): State = {...s, hits: s.hits.set(h, x)}
  pure def withRewrite(s: State, p: int, r: Rewrite): State = {...s, rewrites: s.rewrites.set(p, r)}
  pure def withAsker(s: State, p: int, a: Asker): State = {...s, askers: s.askers.set(p, a)}
  /// The rewrite of place `p` is over, by its last terminal or a give-up, and the hit under it can hand its bytes out.
  pure def freed(s: State, p: int): State =
    if (s.askers.get(p).stage == "holding") withAsker(s, p, {...s.askers.get(p), stage: "verified"}) else s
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
      rewrites: PLACES.mapBy(_ => NO_REWRITE), askers: PLACES.mapBy(_ => NO_ASKER), flying: Set(),
      filling: NO_FILL, issued: 2,
      medium: PLACES.mapBy(p => BLOCKS.mapBy(_ => p)), out: Set(), overdue: Set(), ended: Set(), unwell: Set(),
      doubted: Set(),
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
  /// The hit `h` is over, and a rewrite that waits for its second piece is dropped with it.
  pure def deserted(s: State, h: int): State = {
    val x = s.hits.get(h)
    val drops = x.source
    withHit(if (drops) withRewrite(s, x.entry.place, NO_REWRITE) else s, h, NO_HIT)
  }
  /// The next block of a hit. `last` ends the hit behind it, and a hit can end behind its first block. A hit that read
  /// the whole record can leave its buffer to a rewrite (`asks`). The rewrite is decided with a slot of the drive's
  /// queue in hand for each of its commands (`room` counts them), below the limit of the rewrites, while no fill waits
  /// for a slot and no hit waits for the place, and never on a place that a failed write or read marked. With a slot
  /// too few nothing is decided. A block that fails its check ends the hit as a miss, and that record is marked.
  /// The hit that asked stays under the rewrite. Where an earlier one of the place has its bytes still to hand out, the
  /// model follows that one alone. With two commands the decision falls at the first piece's check, and the hit goes
  /// on to the second one: where that piece fails its check the rewrite is dropped with the hit.
  action read(h: int, last: bool, asks: bool, room: int): bool = {
    val e = hit(h).entry
    val at = hit(h).got
    val byte = st.medium.get(e.place).get(at)
    val whole = at == 1
    val asked = if (COMMANDS == 1) whole and last else at == 0 and not(last)
    val source = hit(h).source
    val few = PLACES.filter(p => rewrite(p).stage != "none").size() < LIMIT
    val yields = st.filling.stage != "waits"
    val unawaited = waitsFor(e.place) == Set()
    val unmarked = not(st.failed.contains(e.place))
    val decides = asks and room == COMMANDS
    val judged = noted(st, "own", byte == e.id)
    val over = withHit(judged, h, NO_HIT)
    val follows = FOLLOWS and asker(e.place).stage == "none"
    val under = if (follows) withAsker(over, e.place, {stage: "holding", entry: e}) else over
    val gathering = {...NO_REWRITE, stage: "gathering", slots: room, entry: e, bytes: NO_REWRITE.bytes.set(0, byte)}
    val gathered = {...rewrite(e.place), stage: "decided", bytes: rewrite(e.place).bytes.set(1, byte)}
    val decided = {...withRewrite(under, e.place, {...NO_REWRITE, stage: "decided", slots: room, entry: e,
        bytes: BLOCKS.mapBy(b => if (b == at) byte else if (b < at) hit(h).first else JUNK)}),
      hits: seats.mapBy(g => if (waitsFor(e.place).contains(g)) {...hit(g), waited: hit(g).waited + 1}
        else over.hits.get(g))}
    all {
      tick, serving, hit(h).stage == "reading", at == 1 implies last, asks implies asked,
      asks implies (rewrite(e.place).stage == "none" and few and yields and unawaited and unmarked),
      st' = if (not(passes(e, at, byte))) lost(deserted(st, h), e)
        else if (source) withRewrite(under, e.place, gathered)
        else if (asks and decides and COMMANDS == 2)
          noted(withRewrite(withHit(judged, h, {...hit(h), got: at + 1, first: byte, source: true}), e.place,
            gathering), "fill", st.filling.stage != "waits")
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
  /// The hit that asked for a rewrite hands its bytes out behind the end of it, where the owner's state and the
  /// record's listing stand. It ends with no byte elsewhere.
  action answer(p: int): bool = {
    val e = asker(p).entry
    val stands = st.lost == "none" and st.index.contains(e)
    val over = withAsker(st, p, NO_ASKER)
    all {
      tick, serving, asker(p).stage == "verified",
      st' = if (stands) noted(over, "answer", st.lost == "none" and st.index.contains(e)) else over
    }
  }
  /// The hit whose second piece a rewrite waits for ends ahead of it, by its own deadline or a cancel.
  action desert(h: int): bool = all {
    tick, serving, hit(h).source, st' = deserted(st, h)
  }
  /// The hit that asked ends ahead of that, by its own deadline or a cancel. A rewrite that was not sent goes with it,
  /// and one that is at the drive stays there.
  action leave(p: int): bool = {
    val over = withAsker(st, p, NO_ASKER)
    all {
      tick, serving, asker(p).stage == "holding",
      st' = if (rewrite(p).stage == "decided") withRewrite(over, p, NO_REWRITE) else over
    }
  }

  /// The commands of a rewrite that are at the drive, and the ones that can still leave.
  def away(r: Rewrite): Set[int] = commands.filter(c => c < r.sent and not(r.over.contains(c)))
  def unsent(r: Rewrite): Set[int] = commands.filter(c => c >= r.sent and not(r.over.contains(c)))
  /// The first command has left and the second one has not.
  def half(p: int): bool = rewrite(p).stage == "open" and unsent(rewrite(p)) != Set()
  def seated(r: Rewrite): bool = r.slots > away(r).size()
  /// The submit of the next command of a rewrite, behind the open reads of its place and with a slot that it holds. It
  /// reads the owner's state and the record's listing again.
  action submit(p: int): bool = {
    val r = rewrite(p)
    val e = r.entry
    val c = r.sent
    val ruled = st.lost == "none"
    val listed = st.index.contains(e)
    val alone = readsOf(p) == Set()
    val loose = false
    val sent = {...withRewrite(st, p, {...r, stage: "open", sent: c + 1}), out: st.out.union(Set(e)),
      flying: st.flying.union(blocksOf(c).map(b => {entry: e, block: b, byte: r.bytes.get(b), loose: loose}))}
    all {
      tick, serving, r.stage == "decided" or half(p), not(r.bad), seated(r), ruled, listed, alone,
      st' = quiet(noted(sent, "submit", st.lost == "none" and st.index.contains(e)))
    }
  }
  /// A decided rewrite is given up at any step ahead of its submit, also while it waits for its second piece. The owner
  /// counts the ticks that it waits for open reads, and `giveUp` stands for the end of that count and for a record or
  /// an owner's state that went. The slots go back, the held hits go on, and nothing was sent. The next decision asks
  /// what the first one asked.
  action giveUp(p: int): bool = {
    val waits = Set("gathering", "decided").contains(rewrite(p).stage)
    val kept = 0
    val alone = {...st, hits: seats.mapBy(h => if (hit(h).entry.place == p) {...hit(h), source: false} else hit(h))}
    all {tick, serving, waits, st' = freed(withRewrite(alone, p, {...NO_REWRITE, slots: kept}), p)}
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
  /// The rewrite of place `p` stands as `r` behind the end of one of its commands. The place and both buffers are held
  /// until each of them has ended. There the record is marked where one was no success (`marks`), and the buffers go
  /// back. `failed` says for the ghosts that this end was no success.
  def behind(p: int, r: Rewrite, marks: bool, failed: bool): State = {
    val last = r.over == commands
    val each = r.over == commands
    val spoiled = failed or st.unwell.contains(r.entry) or st.overdue.contains(r.entry)
    val held = withRewrite(st, p, if (last) NO_REWRITE else r)
    val marked = if (last and marks) lost(held, r.entry) else held
    val back = if (last) freed(loosened(marked, r.entry), p) else marked
    val seen = {...back, unwell: if (failed and not(each)) st.unwell.union(Set(r.entry))
      else if (each) st.unwell.exclude(Set(r.entry)) else st.unwell}
    if (each) noted(closedOut(seen, r.entry, spoiled), "kept", spoiled or not(marks)) else seen
  }
  /// The end of command `c`, whose slot goes back.
  pure def ended(r: Rewrite, c: int, bad: bool): Rewrite =
    {...r, slots: r.slots - 1, over: r.over.union(Set(c)), bad: r.bad or bad}
  def landing(e: Entry, c: int): Set[Attempt] = toLand(e).filter(a => blocksOf(c).contains(a.block))
  /// A success of command `c`: every block of it has landed.
  action endWell(p: int, c: int): bool = {
    val r = rewrite(p)
    val marks = r.bad and r.stage == "open"
    all {
      tick, serving, atDrive(r), away(r).contains(c), landing(r.entry, c) == Set(),
      st' = quiet(behind(p, ended(r, c, false), marks, false))
    }
  }
  /// An error of command `c`, whatever landed, or a short end with a block that did not land.
  action endBadly(p: int, c: int, end: str): bool = {
    val r = rewrite(p)
    val bad = true
    all {
      tick, serving, atDrive(r), away(r).contains(c), end == "short" implies landing(r.entry, c) != Set(),
      st' = quiet(behind(p, ended(r, c, bad), bad, true))
    }
  }
  /// The second command does not leave behind the first one: the owner's state or the record's listing went, the first
  /// one ended badly, or the driver refused it though it held a slot. The rewrite then ends with the first one. A
  /// command that never left is no failure, so behind a good end of the first one the record stands as it stood. A
  /// queue with no slot for the second one is the cause that the decision takes away.
  action cut(p: int): bool = {
    val r = rewrite(p)
    val went = st.lost != "none" or not(st.index.contains(r.entry)) or r.bad
    val spoils = r.bad
    all {
      tick, serving, half(p),
      st' = quiet(noted(behind(p, {...r, slots: away(r).size(), over: r.over.union(unsent(r)), bad: spoils}, spoils,
        false), "half", went or seated(r)))
    }
  }
  /// The deadline of a rewrite with a command at the drive, which counts whether or not the hit that asked is still
  /// there, and which ends that hit. The record is marked, as behind a bad end, no further command leaves, and the
  /// rewrite keeps its place and its buffers until the last terminal.
  action deadline(p: int): bool = {
    val r = rewrite(p)
    val e = r.entry
    val counts = true
    val unasked = if (asker(p).stage == "holding") withAsker(st, p, NO_ASKER) else st
    val over = withRewrite(unasked, p, {...r, stage: "overdue", slots: away(r).size(),
      over: r.over.union(unsent(r)), bad: true})
    all {
      tick, serving, r.stage == "open", away(r) != Set(), counts,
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
      askers: PLACES.mapBy(_ => NO_ASKER), filling: NO_FILL,
      named: st.queue.slice(0, n).foldl(st.named, (x, b) => x.exclude(b.gone).union(b.new)),
      flying: st.flying.map(a => {...a, loose: a.loose or kind == "kill"}),
      doubted: if (kind == "kill") st.doubted.union(st.flying.map(a => a.entry.id)) else st.doubted,
      out: Set(), overdue: Set(), ended: Set(), unwell: Set()}
  }
  /// The next start on the same host. The step ends each write that is still open and cuts the ones under way (`cut`).
  /// A warm open lists what the checkpoint and the journal name, less what the store bars. A cold open lists nothing.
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
    nondet room = 0.to(COMMANDS).oneOf()
    read(h, last, asks, room),
    nondet h = seats.oneOf()
    any { release(h), expire(h), desert(h) },
    nondet p = PLACES.oneOf()
    any { submit(p), giveUp(p), cut(p), deadline(p), answer(p), leave(p) },
    nondet p = PLACES.oneOf()
    nondet c = commands.oneOf()
    any { endWell(p, c), endBadly(p, c, "error"), endBadly(p, c, "short") },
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
  /// from the count of ticks: it goes out, or its record or its owner's state went and it is given up. Behind its first
  /// command the second one leaves or is cut.
  temporal progress = and {
    seats.forall(h => weakFair(any { read(h, false, false, 0), read(h, true, false, 0) }, (st, turn))),
    PLACES.forall(p => strongFair(submit(p), (st, turn))),
    PLACES.forall(p => weakFair(all { st.lost != "none" or not(st.index.contains(rewrite(p).entry)), giveUp(p) },
      (st, turn))),
    PLACES.forall(p => weakFair(cut(p), (st, turn))),
  } implies always(PLACES.forall(p => and {
    rewrite(p).stage == "gathering" implies eventually(rewrite(p).stage != "gathering"),
    rewrite(p).stage == "decided" implies eventually(rewrite(p).stage != "decided"),
    half(p) implies eventually(not(half(p))),
  }))
  /// Where the count of ticks ends, each second command leaves or is cut, each open rewrite has its deadline, each
  /// marked record leaves and each held hit goes on once it can, no hit waits for ever, also beside an open read that
  /// never ends.
  temporal holdEnds = and {
    PLACES.forall(p => weakFair(giveUp(p), (st, turn))),
    PLACES.forall(p => weakFair(any { all { half(p), submit(p) }, cut(p) }, (st, turn))),
    PLACES.forall(p => weakFair(deadline(p), (st, turn))),
    Set(FIRST, SECOND).forall(e => weakFair(maintain(e), (st, turn))),
    seats.forall(h => weakFair(release(h), (st, turn))),
    PLACES.forall(p => weakFair(answer(p), (st, turn))),
  } implies always(and {
    seats.forall(h => hit(h).stage == "waiting" implies eventually(hit(h).stage != "waiting")),
    PLACES.forall(p => asker(p).stage != "none" implies eventually(asker(p).stage == "none")),
  })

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
  /// A rewrite that a hit waits for holds a slot for each command that is at the drive or can still leave.
  val NoHitWaitsForASlot = waiting.forall(h => {
    val r = rewrite(hit(h).entry.place)
    r.stage != "none" implies r.slots == commands.exclude(r.over).size()
  })
  /// No second command stays behind for want of a slot, while the first half of its record's place is written.
  val NoCommandIsLeftBehind = not(st.broken.contains("half"))
  /// Behind its terminal and behind a give-up a rewrite holds no slot.
  val SlotGoesBack = PLACES.forall(p => rewrite(p).stage == "none" implies rewrite(p).slots == 0)
  /// A hit waits for one rewrite of its place, the one that was decided ahead of it.
  val HitWaitsForOneRewrite = waiting.forall(h => hit(h).waited == 1)
  /// No read starts on a place between the decision to write it again and the give-up or the terminal, but for the
  /// second piece of the hit that asked. So a hit that waits there waits for that piece and the reads that were open at
  /// the decision or for the give-up, whichever ends first, and for one terminal, or behind the deadline for the
  /// maintenance call.
  val NoReadStartsBehindTheDecision = not(st.broken.contains("start"))
  /// The owner's state and the record's listing stood at each submit, where each held hit went on and where the hit
  /// that asked handed its bytes out.
  val AuthorityIsReadAgain = Set("submit", "release", "answer").forall(rule => not(st.broken.contains(rule)))
  val RewriteIsAlone = st.out.union(st.overdue).forall(e => readsOf(e.place) == Set())
  val RewritesAreFew = PLACES.filter(p => rewrite(p).stage != "none").size() <= LIMIT
  val RewriteYieldsToFills = not(st.broken.contains("fill"))
  /// A record is marked for its rewrite only where a command of it ended in no success or the deadline passed. One
  /// whose second command never left stays listed.
  val UnsentCostsNoRecord = not(st.broken.contains("kept"))
  /// The rules that hold on each kind of `DRIVE`.
  val anyDrive = HitReturnsItsOwnBytes and RewriteChangesNoByte and RewriteNamesNothingAnew and OpenPlaceGoesToNobody
    and FailedRecordLeaves and FailedPlaceStaysHeld and FailedRecordIsNoSource and SuccessorIsUntouched
    and DeadlineIsNoEnd and RestartServesWholeOrMisses and NoHitWaitsForASlot and SlotGoesBack
    and HitWaitsForOneRewrite and NoReadStartsBehindTheDecision and AuthorityIsReadAgain and RewriteIsAlone
    and RewritesAreFew and RewriteYieldsToFills and NoCommandIsLeftBehind and UnsentCostsNoRecord
  val safety = ListedObjectLiesWhole and anyDrive
}
