/// One tenure chain's mutation suffix over a delta region of `J` blocks against the preservation model's frontier: a
/// tenure appends INSERT, REMOVE and REPLACE records to the open block, seals blocks that take the next LSN and
/// reach the medium as attempts that land or stay pending, publishes a cut that the replay starts from, raises the
/// certified end to the durable prefix, runs a capture pass whose cut is sealed at its start and published after
/// recorded removals, keeps the head at most `UNCERTIFIED` blocks past the certified end, and loses the host. The
/// successor's fence ends every pending attempt, or leaves blocks of the lost owner's outstanding command, which land
/// behind it. Its load replays the
/// checkpoint, then the blocks from the cut: those below the certified end of a suffix that a later one follows, and
/// all of the last suffix. Two store writes come behind the load: `raiseEnd` raises the last suffix's certified end to
/// the end that the load established, and `openSuffix` records the tenure's own suffix. The host may be lost ahead of
/// each of them; `recover` is the load with both writes and no stop between. Replay checks each block before any record
/// applies: a block of another LSN on the unit, a damaged block or a missing one is a hole. One journal command is
/// outstanding at a time and carries at most `RUN` blocks from the durable end, so a block lands only below the durable
/// end plus `RUN`, and a host loss leaves any subset of a command's blocks on the medium. Each block names its
/// command by the command's first LSN. One terminal ends a command: `complete` that of a command of one block, and
/// `completeRun` that of a command of several, which the scheduler of the ring offers. A suffix's first hole is
/// damage where it lies below the certified end or a
/// valid block of a later command stands behind it, a command that started once the hole's block was durable; every
/// other first hole is the tail, a valid block of the hole's own command behind it included. A tenure whose ring
/// turns leaves the block of the lap before, of its own
/// session and `J` LSNs below, on the unit of a block that did not land: it is a block of another LSN, so the unit
/// is a hole and that block classes nothing. Tombstones of whole records exclude ahead of their suffix's first hole
/// and, where that hole is damage, behind it; behind a tail the load cuts them with the inserts. Inserts apply only
/// up to their suffix's first hole; a record split across two
/// blocks is whole only when the load reads both and both are valid; two live owners of a unit are both withheld. A
/// load is refused where the first hole of a suffix is damage. A unit
/// holds one block at a time, so a tenure uses only LSNs below the floor of required history plus `J`, and refuses an append at the
/// reserved end. An evicted entry's payload unit stays held until its tombstone's block is durable, and a fill writes
/// its payload at issue. A planned exit (`drainStep`) stops fills, publishes the drain's checkpoint at the head,
/// or takes the publish of a pass under way or a checkpoint that its tenure published before, keeps appending
/// REMOVEs, stops all mutations with the open block sealed, and transfers once the certified end reaches the head;
/// the recovery after the transfer replays that checkpoint and suffix, and before the transfer the exit may resume
/// in place. A successor whose warm load refuses a damaged suffix history falls back (`fallBack`):
/// one write of its record drops the checkpoint with its cut and its chain, its tenure ends, and the next
/// incarnation's recovery reads that record, which names no checkpoint and no earlier suffix, and opens cold.
/// The record keeps its checkpoint's presence (`named`) apart from the checkpoint's entries: the initial record
/// names the empty checkpoint, a cold tenure's first `publish` names its checkpoint at the tenure's head, and a cold
/// tenure lost before that publish leaves the record unnamed, so the next incarnation opens cold again.
/// `fallBack` stands for the bring-up's verdict of drop and the drop together: the bring-up takes that verdict
/// before the held load's final status and hands over none behind it (DECIDE-BEFORE-HAND-OVER in `host/serve.rs`),
/// so the model holds no status step beside the drop.
module suffix {
  const BOUND: int
  /// The most blocks the head runs past the certified end: an append whose last block reaches the certified end plus
  /// this is refused before its acknowledgment.
  const UNCERTIFIED: int
  pure val KEYS = Set(1, 2)
  pure val UNITS = Set(1, 2)
  pure val J = 4
  pure val RESERVE = 3
  /// The most blocks one journal command carries. One command is outstanding at a time and starts at the durable end.
  pure val RUN = 2

  /// An INSERT of `key` on `unit` with incarnation `id`, a REMOVE of incarnation `old` on `oldUnit`, or a REPLACE
  /// whose REMOVE half is `old` on `oldUnit` and INSERT half is `(key, unit, id)`. `split` marks a record whose last
  /// part lies in the next block.
  type Mutation = { kind: str, key: int, unit: int, id: int, old: int, oldUnit: int, split: bool }
  /// `command` is the first LSN of the journal command that carries the block, -1 until a command does.
  type Block = { lsn: int, session: int, recs: List[Mutation], damaged: bool, command: int }
  /// One tenure's suffix as the store records it: its session, first LSN, certified end and reserved end.
  type Suffix = { session: int, start: int, certified: int, end: int }
  /// What a load takes from one suffix: the ids it puts into its inserted set and those it puts into its excluded set.
  type Took = { ins: Set[int], rem: Set[int] }

  var session: int
  var live: Set[Mutation]
  var ever: Set[Mutation]
  var nextId: int
  /// The open block's LSN and record, the reserved end, the capacity and the tenure's first LSN.
  var lsnHead: int
  var open: List[Mutation]
  var reserved: int
  var capacity: int
  var start: int
  /// The tenure's first LSN. `start` is the start of the tenure's suffix in the stored record, and it follows the
  /// cut of a publication that landed while the tenure's ring turned.
  var origin: int
  /// "once": the tenure writes each unit of the region once. "turns": each of its writes ended in a completion
  /// that the device posted, so a block takes the unit of the
  /// block `J` below it once a landed publication's cut lies above that block. "ended": a write of the tenure
  /// ended without a posted completion, and the tenure gets no more room. The rule reads no reach of the shard: a
  /// second host that takes the shard over is `lose` and `load`, with a block of the displaced owner's outstanding
  /// command late.
  var ring: str
  /// The floor of the stored record as the tenure last saw it: the lower of the record's cut and the start of the
  /// tenure's suffix. A Publish that the store left unanswered moves it at `settle`.
  var seenFloor: int
  /// Attempts whose write ended without a posted completion; each may still land.
  var stray: Set[Block]
  /// Second attempts of a pending block's write that the tenure never sees.
  var hidden: Set[Block]
  /// A Publish the store has not answered: its cut, -1 for none, its snapshot, whether it raises the start of the
  /// tenure's suffix, and whether the store committed it.
  var askedCut: int
  var askedBase: Set[Mutation]
  var askedRaises: bool
  var askedLanded: bool
  /// The region by unit `lsn % J`, the sealed blocks whose attempts are pending, and the LSN of the block the last
  /// landing replaced.
  var region: int -> Block
  var pending: Set[Block]
  var replaced: int
  var durable: int
  var certified: int
  /// Earlier tenures' suffixes, oldest first, ending at or above the cut. A publication drops chain entries ending at
  /// or below its cut. Warm replay appends the predecessor's suffix if `start < reserved`, even when `reserved` still
  /// equals the published cut.
  var chain: List[Suffix]
  /// The end the tenure's warm load established for the chain's last suffix, until the store records it; 0 for none.
  var owed: int
  /// Ghost: for the session of each suffix, what the newest load over it as the last suffix took from it. A later
  /// tenure's suffix closes its end behind that load.
  var applied: int -> Took
  /// Ghost: the sessions of the followed suffixes from which the last load took anything else than `applied` holds.
  var departed: Set[int]
  /// Ghost: the record's cut and ancestry as a load that reports damage read them, (0, []) while none did.
  var damagedRead: (int, List[Suffix])
  var cut: int
  var base: Set[Mutation]
  /// Whether the store's record names a checkpoint. The initial record names the empty checkpoint `base`; a
  /// fallback clears the name, and a publish sets it. A record that names none holds no entry and no suffix.
  var named: bool
  /// An in-flight capture pass: the cut sealed at its start, -1 for none, and its snapshot, the live set then.
  var passCut: int
  var passBase: Set[Mutation]
  /// Payload units whose tombstone's block is not yet durable, and the incarnation whose payload each unit holds.
  var held: Set[int]
  var payload: int -> int
  /// The live set after each sealed block's record, by the LSN of the record's last block, and the live set at the
  /// last completed block.
  var liveAt: int -> Set[Mutation]
  var durableLive: Set[Mutation]
  /// The lost tenure's `durableLive` as the last recovery read it.
  var before: Set[Mutation]
  /// Ghost: the ids an acknowledged tombstone removed, the first and last block LSNs of each id's newest tombstone that
  /// no closed end hides from a load, each insert's block, and the LSN of every block a fault damaged, which a later
  /// landing on that block's unit keeps.
  var removedIds: Set[int]
  var tombAt: int -> (int, int)
  var insAt: int -> int
  var damagedLsns: Set[int]
  /// Ghost: the ids issued ahead of the tenure's load that the load did not install, and those of them that no later
  /// load may install: the ids of `missed` at each store write that closed the record's last suffix at its certified
  /// end or left it out of the record, and every id issued ahead of a cold open.
  var missed: Set[int]
  var gone: Set[int]
  /// Ghost: the planned exit published its checkpoint at the head after fills stopped. A resume, a host loss and a
  /// recovery end the exit and clear it.
  var drainPublished: bool
  /// Ghost: the next entry id at the last fallback, 0 before any. Every entry acknowledged before that fallback has
  /// a lower id.
  var dropFloor: int
  /// Ghost: the record's cut, checkpoint and chain, and whether it names a checkpoint, at the last stop of all
  /// mutations; the initial record's before any.
  var sealedRecord: (int, Set[Mutation], List[Suffix], bool)
  /// Ghost: the phase, the cut, the head and the certified end at the host loss that ended a drain phase, `noLoss`
  /// where none did. Each action that starts in `serving` clears it, so a later loss of the tenure that opened behind
  /// that loss is not judged as the drain's.
  var drainLoss: { phase: str, cut: int, head: int, certified: int }
  /// The state an action starts from, for `RefusalChangesNothing`.
  var prior: (Set[Mutation], Set[int], List[Mutation], int, int)
  var phase: str
  var recovered: Set[Mutation]
  var damage: bool
  var conflict: bool
  var excludedIds: Set[int]
  var supersededIds: Set[int]
  var droppedIds: Set[int]
  var turn: int
  var ev: str

  pure val none = { lsn: -1, session: 0, recs: [], damaged: false, command: -1 }
  pure val noRec = { kind: "", key: 0, unit: 0, id: 0, old: 0, oldUnit: 0, split: false }
  pure val noLoss = { phase: "", cut: 0, head: 0, certified: 0 }

  action init = all {
    session' = 2, live' = Set(), ever' = Set(), nextId' = 1, lsnHead' = 0, open' = [], reserved' = RESERVE, capacity' = J,
    start' = 0, region' = 0.to(J - 1).mapBy(u => none), pending' = Set(), replaced' = -1, durable' = 0, certified' = 0,
    chain' = [], owed' = 0, applied' = Map(), departed' = Set(), damagedRead' = (0, []), cut' = 0, base' = Set(), named' = true, passCut' = -1, passBase' = Set(), held' = Set(), payload' = UNITS.mapBy(u => 0), liveAt' = Map(), durableLive' = Set(), before' = Set(),
    phase' = "serving", recovered' = Set(),
    damage' = false, conflict' = false, excludedIds' = Set(), supersededIds' = Set(), droppedIds' = Set(),
    removedIds' = Set(), tombAt' = Map(), insAt' = Map(), damagedLsns' = Set(), drainPublished' = false,
    missed' = Set(), gone' = Set(),
    dropFloor' = 0, sealedRecord' = (0, Set(), [], true), drainLoss' = noLoss, prior' = (Set(), Set(), [], 0, 0), turn' = 0,
    origin' = 0, ring' = "once", seenFloor' = 0, stray' = Set(), hidden' = Set(),
    askedCut' = -1, askedBase' = Set(), askedRaises' = false, askedLanded' = false,
    ev' = "init",
  }
  action tick(act: str): bool = all {
    turn < BOUND, phase != "refused", turn' = turn + 1, ev' = act, prior' = (live, held, open, lsnHead, reserved),
    dropFloor' = if (act == "fallBack") nextId else dropFloor,
    sealedRecord' = if (act == "stopMutations") (cut, base, chain, named) else sealedRecord,
    drainLoss' = if (phase == "serving") noLoss
      else if (act == "lose" and tenureOpen) { phase: phase, cut: cut, head: lsnHead, certified: certified } else drainLoss,
    damagedRead' = if (Set("recover", "load", "handoffRecover").contains(act) and damaged) (cut, suffixes) else damagedRead,
  }
  action sameLog = all { lsnHead' = lsnHead, open' = open, reserved' = reserved, capacity' = capacity, start' = start }
  action sameAttempts = all { stray' = stray, hidden' = hidden }
  action sameAsked = all {
    askedCut' = askedCut, askedBase' = askedBase, askedRaises' = askedRaises, askedLanded' = askedLanded,
  }
  action sameReach = all { origin' = origin, ring' = ring, seenFloor' = seenFloor }
  action sameRing = all { sameAttempts, sameAsked, sameReach }
  action sameBlocks = all {
    region' = region, pending' = pending, replaced' = replaced, durable' = durable, certified' = certified,
    liveAt' = liveAt, durableLive' = durableLive, before' = before,
  }
  action sameMedia = all { sameBlocks, sameRing }
  action sameStore = all {
    chain' = chain, owed' = owed, applied' = applied, departed' = departed, cut' = cut, base' = base, passCut' = passCut,
    passBase' = passBase, recovered' = recovered, damage' = damage, conflict' = conflict, excludedIds' = excludedIds,
    supersededIds' = supersededIds, droppedIds' = droppedIds, session' = session, named' = named,
  }
  /// The store's record and the planned exit's ghost, which a publish, a resume, a host loss and a recovery write.
  action sameRecord = all { sameStore, drainPublished' = drainPublished }
  action sameLate = all { missed' = missed, gone' = gone }
  action sameGhost = all {
    removedIds' = removedIds, tombAt' = tombAt, insAt' = insAt, damagedLsns' = damagedLsns, sameLate,
  }
  /// The tombstones that the ghost keeps once the record hides the chain's last suffix from `end` on: those a load can
  /// still read, and those a fault damaged, whose entries a load may have brought back.
  def openTombs(end: int): int -> (int, int) =
    tombAt.keys().filter(id => tombAt.get(id)._2 < end or tombDamaged(id)).mapBy(id => tombAt.get(id))
  /// Leaves the live set as it is. Where `closes`, a store write hides the blocks of the chain's last suffix at or
  /// above its certified end from every later load: the ghost forgets the undamaged tombstones there, and no entry
  /// that the tenure's load did not install returns behind it.
  action closing(closes: bool): bool = all {
    live' = live, ever' = ever, nextId' = nextId, held' = held, payload' = payload, removedIds' = removedIds,
    insAt' = insAt, damagedLsns' = damagedLsns, missed' = missed,
    gone' = if (closes) gone.union(missed) else gone,
    tombAt' = if (closes and chain.length() > 0) openTombs(last(chain).certified) else tombAt,
  }
  action sameLive = all { live' = live, ever' = ever, nextId' = nextId, held' = held, payload' = payload, sameGhost }
  /// The store's record holds a suffix of the running tenure.
  val recorded = start < reserved
  /// The certified end of the tenure's suffix in the stored record. A Publish that raises the start of the suffix
  /// raises this end to it. The end that the tenure counts from, `certified`, stays at or below its durable end.
  val storedEnd = if (certified > start) certified else start
  /// The suffixes that a load of the record reads, oldest first; none where the record names no checkpoint.
  val suffixes: List[Suffix] = if (not(named)) [] else if (not(recorded)) chain
    else chain.append({ session: session, start: start, certified: storedEnd, end: reserved })
  def last(sfxs: List[Suffix]): Suffix = sfxs[sfxs.length() - 1]
  def raised(sfxs: List[Suffix], end: int): List[Suffix] =
    sfxs.replaceAt(sfxs.length() - 1, { ...last(sfxs), certified: end })
  /// CLOSED-TAIL: the end of what a load reads of a suffix, its certified end where a suffix of another session
  /// follows it and its reserved end where none does.
  def readEnd(sfx: Suffix): int = if (sfx.session == last(suffixes).session) sfx.end else sfx.certified
  def lsns(sfx: Suffix): Set[int] = (if (sfx.start > cut) sfx.start else cut).to(readEnd(sfx) - 1)
  def blockAt(l: int): Block = region.get(l % J)
  def valid(sfx: Suffix, l: int): bool =
    blockAt(l).lsn == l and blockAt(l).session == sfx.session and not(blockAt(l).damaged)
  def whole(sfx: Suffix, l: int): bool = valid(sfx, l)
    and blockAt(l).recs.foldl(true, (ok, r) => ok and (not(r.split) or (lsns(sfx).contains(l + 1) and valid(sfx, l + 1))))
  /// The first block of the suffix that is not valid: the hole's physical place, which a split record's missing second
  /// block puts one past the record's first.
  def firstInvalid(sfx: Suffix): int = lsns(sfx).fold(readEnd(sfx), (h, l) => if (l < h and not(valid(sfx, l))) l else h)
  def recordsOf(sfx: Suffix, ls: Set[int]): Set[Mutation] =
    ls.filter(l => whole(sfx, l)).fold(Set(), (acc, l) => acc.union(blockAt(l).recs.foldl(Set(), (t, r) => t.union(Set(r)))))
  /// The first hole of `sfx` is damage: it lies below the certified end, or a valid block of a later command stands
  /// behind it. A command starts at the durable end, so such a block shows that the hole's block was durable. Every
  /// other first hole is the tail: a valid block of the hole's own command behind it does not tell a torn command
  /// from a lost block, and the load takes the hole for the tail.
  def damagedAt(sfx: Suffix): bool = {
    val hole = firstInvalid(sfx)
    hole < sfx.certified or lsns(sfx).exists(l => l > hole and valid(sfx, l) and blockAt(l).command > hole)
  }
  /// A load reports damage: the first hole of a suffix is damage.
  val damaged = suffixes.foldl(false, (d, sfx) => d or damagedAt(sfx))
  action refuse(act: str): bool = all { tick(act), sameLog, sameMedia, sameRecord, sameLive, phase' = phase }

  val owned = live.map(r => r.unit).union(held)
  /// The units the completion of `b` releases: those of the tombstones whose record's last part lies in `b`, which
  /// for a split record is the record of the block before.
  def releases(b: Block): Set[int] = {
    val prior = region.get((b.lsn + J - 1) % J)
    val own = b.recs.foldl(Set(), (acc, r) => if (r.kind != "ins" and not(r.split)) acc.union(Set(r.oldUnit)) else acc)
    if (b.lsn > 0 and prior.lsn == b.lsn - 1)
      own.union(prior.recs.foldl(Set(), (acc, r) => if (r.kind != "ins" and r.split) acc.union(Set(r.oldUnit)) else acc))
    else own
  }
  /// The tenure appends while it serves and, during a planned exit, REMOVEs until all mutations stop; its blocks
  /// land, complete and certify, and its host may be lost, until the transfer.
  def appending: bool = Set("serving", "fillsStopped", "published").contains(phase)
  def tenureOpen: bool = Set("serving", "fillsStopped", "published", "sealed").contains(phase)
  def fits(r: Mutation): bool = {
    val last = if (r.split) lsnHead + 1 else lsnHead
    last < reserved and last < certified + UNCERTIFIED
  }

  /// Stages `r` as the open block's one record; the caller refuses a record that does not fit before calling.
  action stage(r: Mutation, act: str): bool = all {
    appending, open.length() == 0, tick(act), phase' = phase, sameMedia, sameRecord,
    open' = [r], lsnHead' = lsnHead, reserved' = reserved, capacity' = capacity, start' = start,
  }
  action fill(k: int, u: int, split: bool): bool = {
    val r = { kind: "ins", key: k, unit: u, id: nextId, old: 0, oldUnit: 0, split: split }
    all {
      phase == "serving", open.length() == 0, not(owned.contains(u)), live.forall(x => x.key != k),
      if (not(fits(r))) refuse("refusedRange")
      else all {
        stage(r, "fill"), live' = live.union(Set(r)), ever' = ever.union(Set(r)), nextId' = nextId + 1, held' = held,
        sameGhost,
        payload' = payload.set(u, r.id),
      },
    }
  }
  action evict(r: Mutation): bool = {
    val t = { kind: "rem", key: r.key, unit: r.unit, id: 0, old: r.id, oldUnit: r.unit, split: false }
    all {
      appending, open.length() == 0, live.contains(r),
      if (not(fits(t))) refuse("refusedRange")
      else all {
        stage(t, "evict"), live' = live.exclude(Set(r)), ever' = ever, nextId' = nextId, payload' = payload,
        held' = held.union(Set(r.unit)), removedIds' = removedIds.union(Set(r.id)), tombAt' = tombAt, insAt' = insAt,
        damagedLsns' = damagedLsns, sameLate,
      },
    }
  }
  action replace(r: Mutation, u: int, split: bool): bool = {
    val n = { kind: "rep", key: r.key, unit: u, id: nextId, old: r.id, oldUnit: r.unit, split: split }
    all {
      phase == "serving", open.length() == 0, live.contains(r), not(owned.contains(u)),
      if (not(fits(n))) refuse("refusedRange")
      else all {
        stage(n, "replace"), live' = live.exclude(Set(r)).union(Set(n)), ever' = ever.union(Set(n)),
        nextId' = nextId + 1, held' = held.union(Set(r.unit)), payload' = payload.set(u, n.id),
        removedIds' = removedIds.union(Set(r.id)), tombAt' = tombAt, insAt' = insAt, damagedLsns' = damagedLsns,
        sameLate,
      },
    }
  }
  /// The open block takes the head LSN and its attempt is pending; a split record's second block follows it.
  action seal: bool = {
    val blocks = if (open[0].split) 2 else 1
    all {
      appending, open.length() == 1, tick("seal"), phase' = phase, sameRecord,
      live' = live, ever' = ever, nextId' = nextId, held' = held, payload' = payload, removedIds' = removedIds,
      damagedLsns' = damagedLsns, sameLate,
      tombAt' = if (open[0].kind == "ins") tombAt else tombAt.put(open[0].old, (lsnHead, lsnHead + blocks - 1)),
      insAt' = if (open[0].kind != "rem") insAt.put(open[0].id, lsnHead) else insAt, sameRing,
      lsnHead' = lsnHead + blocks, open' = [], reserved' = reserved, capacity' = capacity, start' = start,
      region' = region, replaced' = replaced, durable' = durable, certified' = certified, durableLive' = durableLive,
      before' = before, liveAt' = liveAt.put(lsnHead + blocks - 1, live),
      pending' = pending.union(Set({ lsn: lsnHead, session: session, recs: open, damaged: false, command: -1 }))
        .union(if (blocks == 2) Set({ lsn: lsnHead + 1, session: session, recs: [], damaged: false, command: -1 })
          else Set()),
    }
  }
  /// The LSN of the block that a landing of `b` replaces: the unit's block, or `replaced` as it stands where the unit
  /// holds `b` already, from an earlier attempt of the same write.
  def displaced(b: Block): int =
    if (region.get(b.lsn % J).lsn == b.lsn) replaced else region.get(b.lsn % J).lsn
  /// `b` is a block of the one outstanding command, which starts at the durable end and carries at most `RUN` blocks.
  def outstanding(b: Block): bool = b.lsn < durable + RUN
  /// `b` as the outstanding command writes it: the command starts at the durable end, and an attempt that a command
  /// carried keeps that command's name.
  def sent(b: Block): Block = if (b.command >= 0) b else { ...b, command: durable }
  /// A pending attempt of the outstanding command lands on its unit, one of an earlier tenure only where no later
  /// block took the unit; `complete`
  /// is the landing of the lowest pending block that the tenure learns of, so the durable prefix passes it and its
  /// tombstones release their units.
  action land(b: Block): bool = all {
    pending.contains(b), outstanding(b), region.get(b.lsn % J).lsn < b.lsn, tick("land"), phase' = phase, sameLog, sameRecord,
    sameLive, sameRing,
    region' = region.set(b.lsn % J, sent(b)), replaced' = region.get(b.lsn % J).lsn, pending' = pending.exclude(Set(b)),
    durable' = durable, certified' = certified, liveAt' = liveAt, durableLive' = durableLive, before' = before,
  }
  action complete(b: Block): bool = all {
    tenureOpen, pending.contains(b), b.lsn == durable, tick("complete"), phase' = phase, sameRecord,
    lsnHead' = lsnHead, open' = open, reserved' = reserved, start' = start, capacity' = room(seenFloor, durable + 1),
    sameAsked, sameReach, stray' = stray,
    hidden' = hidden.filter(h => h.lsn != b.lsn),
    region' = region.set(b.lsn % J, sent(b)), replaced' = displaced(b), pending' = pending.exclude(Set(b)),
    durable' = durable + 1, certified' = certified, liveAt' = liveAt, before' = before,
    durableLive' = if (liveAt.keys().contains(b.lsn)) liveAt.get(b.lsn) else durableLive,
    live' = live, ever' = ever, nextId' = nextId, payload' = payload, sameGhost,
    held' = held.exclude(releases(b)),
  }
  /// One terminal ends a command of `n` blocks: the first `n` pending blocks from the durable end land and complete
  /// together, each under the command's first LSN, and the durable prefix passes them all. A command ends ahead of
  /// the region's first unit, so no block behind its first lies there. The completion ends each hidden attempt of
  /// the command, and a tombstone whose record's last part lies in the command releases its unit.
  action completeRun(n: int): bool = {
    val carried = pending.filter(b => durable <= b.lsn and b.lsn < durable + n)
    val marks = durable.to(durable + n - 1).filter(l => liveAt.keys().contains(l))
    def firstParts(b: Block): Set[int] = carried.filter(p => p.lsn == b.lsn - 1).fold(Set(), (acc, p) =>
      acc.union(p.recs.foldl(Set(), (t, r) => if (r.kind != "ins" and r.split) t.union(Set(r.oldUnit)) else t)))
    all {
      tenureOpen, 2 <= n, n <= RUN, carried.size() == n, (durable + 1).to(durable + n - 1).forall(l => l % J != 0),
      tick("completeRun"), phase' = phase, sameRecord,
      lsnHead' = lsnHead, open' = open, reserved' = reserved, start' = start, capacity' = room(seenFloor, durable + n),
      sameAsked, sameReach, stray' = stray,
      hidden' = hidden.filter(h => carried.forall(b => b.lsn != h.lsn)),
      region' = carried.fold(region, (kept, b) => kept.set(b.lsn % J, sent(b))),
      replaced' = carried.fold(-1, (high, b) => if (displaced(b) > high) displaced(b) else high),
      pending' = pending.exclude(carried), durable' = durable + n, certified' = certified, liveAt' = liveAt, before' = before,
      durableLive' = if (marks.size() == 0) durableLive
        else liveAt.get(marks.fold(durable, (high, l) => if (l > high) l else high)),
      live' = live, ever' = ever, nextId' = nextId, payload' = payload, sameGhost,
      held' = held.exclude(carried.fold(Set(), (freed, b) => freed.union(releases(b)).union(firstParts(b)))),
    }
  }
  action certify: bool = all {
    tenureOpen, certified < durable, tick("certify"), phase' = phase, sameLog, sameRecord, sameLive, sameRing,
    region' = region, pending' = pending, replaced' = replaced, durable' = durable, certified' = durable,
    liveAt' = liveAt, durableLive' = durableLive, before' = before,
  }
  action extend: bool = all {
    appending, reserved < capacity, tick("extend"), phase' = phase, sameMedia, sameRecord, sameLive,
    lsnHead' = lsnHead, open' = open, reserved' = reserved + 1, capacity' = capacity, start' = start,
  }
  /// The start of the tenure's suffix in the record behind a publication at `c`: the cut, where the Publish raises
  /// the start and the cut lies above it.
  def raisedStart(c: int, raises: bool): int = if (raises and c > start) c else start
  def lower(a: int, b: int): int = if (a < b) a else b
  /// The capacity behind the floor `f`, with every block below `done` durable: one region past the floor and, while the
  /// ring turns, past no block that lacks its posted completion. Any other tenure gets no room past its first region.
  /// The room that a tenure got stays with it.
  def room(f: int, done: int): int = {
    val bound = if (ring == "turns") done else origin
    val end = lower(f, bound) + J
    if (end > capacity) end else capacity
  }
  /// The tenure's ring turns: its second use of a unit rests on the posted completion of each of its own writes.
  action turnOn: bool = all {
    tenureOpen, ring == "once", tick("turnOn"), phase' = phase, sameLog, sameBlocks, sameRecord, sameLive,
    sameAttempts, sameAsked, origin' = origin, ring' = "turns", seenFloor' = seenFloor,
  }
  /// The write of the lowest pending block ends with a completion that the driver made up: the attempt may still
  /// land and the block stays pending for its retry. The tenure keeps the room that it got ahead of this end, whose
  /// units held blocks with a posted completion, and gets no more.
  action abandon(b: Block): bool = all {
    tenureOpen, pending.contains(b), b.lsn == durable, tick("abandon"), phase' = phase, sameLog, sameBlocks, sameRecord,
    sameLive, sameAsked,
    stray' = stray.union(Set(sent(b))), hidden' = hidden.filter(h => h.lsn != b.lsn),
    origin' = origin, ring' = "ended", seenFloor' = seenFloor,
  }
  /// The one terminal of a command of `n` blocks is another end than a posted completion: an attempt of each of its
  /// blocks may still land, so the device can have taken any part of the command, and each block stays pending for
  /// the retry of the whole command. The tenure keeps the room that it got and gets no more.
  action abandonRun(n: int): bool = {
    val carried = pending.filter(b => durable <= b.lsn and b.lsn < durable + n)
    all {
      tenureOpen, 2 <= n, n <= RUN, (durable + 1).to(durable + n - 1).forall(l => l % J != 0), carried.size() == n,
      tick("abandonRun"), phase' = phase, sameLog, sameBlocks, sameRecord, sameLive, sameAsked,
      stray' = stray.union(carried.map(b => sent(b))),
      hidden' = hidden.filter(h => carried.forall(b => b.lsn != h.lsn)),
      ring' = "ended", origin' = origin, seenFloor' = seenFloor,
    }
  }
  /// An attempt that ended without a posted completion lands on its unit.
  action landStray(b: Block): bool = all {
    stray.contains(b), tick("landStray"), phase' = phase, sameLog, sameRecord, sameLive, sameAsked, sameReach,
    region' = region.set(b.lsn % J, b), replaced' = displaced(b), pending' = pending,
    durable' = durable, certified' = certified, liveAt' = liveAt, durableLive' = durableLive, before' = before,
    stray' = stray.exclude(Set(b)), hidden' = hidden,
  }
  /// The device holds a second attempt of the write of a block of the outstanding command, which the tenure never
  /// sees. The posted completion of that write ends it (COMPLETED-LANDS-NO-LATER).
  action hide(b: Block): bool = all {
    tenureOpen, pending.contains(b), outstanding(b), hidden.forall(h => h.lsn != b.lsn), tick("hide"), phase' = phase, sameLog,
    sameBlocks,
    sameRecord, sameLive, sameAsked, sameReach,
    stray' = stray, hidden' = hidden.union(Set(sent(b))),
  }
  action landHidden(b: Block): bool = all {
    hidden.contains(b), tick("landHidden"), phase' = phase, sameLog, sameRecord, sameLive, sameAsked, sameReach,
    region' = region.set(b.lsn % J, b), replaced' = displaced(b), pending' = pending,
    durable' = durable, certified' = certified, liveAt' = liveAt, durableLive' = durableLive, before' = before,
    stray' = stray, hidden' = hidden.exclude(Set(b)),
  }
  /// The pass's Publish is sent and the store's answer does not arrive. The writer's view stands: no capacity rises
  /// and no start moves. A pass under way when a planned exit stops fills can meet it as well.
  action sendPass: bool = all {
    Set("serving", "fillsStopped").contains(phase), passCut >= 0, askedCut < 0, tick("sendPass"), phase' = phase,
    sameBlocks, sameLive, sameAttempts, sameReach,
    lsnHead' = lsnHead, open' = open, reserved' = reserved,
    start' = start, capacity' = capacity, askedCut' = passCut,
    askedBase' = passBase, askedRaises' = ring == "turns", askedLanded' = false,
    chain' = chain, owed' = owed, applied' = applied, departed' = departed, cut' = cut, base' = base, named' = named,
    recovered' = recovered, damage' = damage,
    conflict' = conflict, excludedIds' = excludedIds, supersededIds' = supersededIds, droppedIds' = droppedIds,
    session' = session, drainPublished' = drainPublished, passCut' = -1, passBase' = Set(),
  }
  /// The store commits the unanswered Publish: the record names the pass's cut and snapshot, and the start of the
  /// tenure's suffix follows the cut where the Publish raises it. The writer has not seen it.
  action landAsked: bool = all {
    Set("serving", "fillsStopped", "published", "sealed", "lost").contains(phase), askedCut >= 0, not(askedLanded),
    tick("landAsked"), phase' = phase, closing(not(recorded)), sameAttempts, sameReach,
    lsnHead' = lsnHead, open' = open, reserved' = reserved, capacity' = capacity,
    start' = raisedStart(askedCut, askedRaises),
    region' = region, pending' = pending, replaced' = replaced, durable' = durable, certified' = certified,
    liveAt' = liveAt.keys().filter(l => l >= askedCut).mapBy(l => liveAt.get(l)),
    durableLive' = if (durable > askedCut) durableLive else askedBase, before' = before,
    cut' = askedCut, base' = askedBase, named' = named, passCut' = passCut, passBase' = passBase,
    recovered' = recovered, damage' = damage, conflict' = conflict, excludedIds' = excludedIds,
    supersededIds' = supersededIds, droppedIds' = droppedIds, session' = session,
    owed' = owed, applied' = applied, departed' = departed,
    chain' = chain.foldl([], (kept, sfx) => if (sfx.end <= askedCut) kept else kept.append(sfx)),
    drainPublished' = drainPublished,
    askedCut' = askedCut, askedBase' = askedBase, askedRaises' = askedRaises, askedLanded' = true,
  }
  /// A later acknowledged write of the tenure shows it the record: a Publish that landed raises the capacity to
  /// what the record's floor allows, and one that did not can land no more.
  action settle: bool = all {
    tenureOpen, askedCut >= 0, tick("settle"), phase' = phase, sameLive, sameRecord, sameBlocks, sameAttempts,
    origin' = origin, ring' = ring, seenFloor' = if (askedLanded) lower(cut, start) else seenFloor,
    lsnHead' = lsnHead, open' = open, reserved' = reserved, start' = start,
    capacity' = if (askedLanded) room(lower(cut, start), durable) else capacity,
    askedCut' = -1, askedBase' = Set(), askedRaises' = false, askedLanded' = false,
  }
  /// An answered publication at `c` moves the start of the tenure's suffix, and the tenure gets the room of that floor.
  action floorSettles(c: int): bool = {
    val moved = raisedStart(c, ring == "turns")
    all {
      start' = moved, capacity' = room(lower(c, moved), durable), origin' = origin, ring' = ring,
      seenFloor' = lower(c, moved),
    }
  }
  /// A capture publishes: the cut is the head with the open block sealed, and the checkpoint is the live set, which
  /// is then durable evidence of the membership at the cut. It runs only with no pass in flight, so no pass
  /// publishes a cut below one already published. A publish after a planned exit stopped fills is that drain's
  /// acknowledged checkpoint (`published`).
  action publish: bool = all {
    Set("serving", "fillsStopped").contains(phase), open.length() == 0, passCut < 0, tick("publish"),
    askedCut < 0, sameAttempts, sameAsked, floorSettles(lsnHead),
    phase' = if (phase == "fillsStopped") "published" else phase, closing(not(recorded)),
    lsnHead' = lsnHead, open' = open, reserved' = reserved,
    region' = region, pending' = pending, replaced' = replaced, durable' = durable, certified' = certified,
    liveAt' = liveAt.keys().filter(l => l >= lsnHead).mapBy(l => liveAt.get(l)), durableLive' = live, before' = before,
    cut' = lsnHead, base' = live, named' = true, passCut' = passCut, passBase' = passBase, recovered' = recovered, damage' = damage,
    conflict' = conflict, excludedIds' = excludedIds, supersededIds' = supersededIds, droppedIds' = droppedIds,
    session' = session, owed' = owed, applied' = applied, departed' = departed,
    chain' = chain.foldl([], (kept, sfx) => if (sfx.end <= lsnHead) kept else kept.append(sfx)),
    drainPublished' = phase == "fillsStopped",
  }
  /// A capture pass starts: the cut is the head with the open block sealed, and its snapshot is the live set. Every
  /// record after the start, the REMOVEs of snapshot members among them, lies at or above the cut. A tenure whose
  /// record names no checkpoint takes its first checkpoint by `publish` at its head.
  action startPass: bool = all {
    phase == "serving", named, open.length() == 0, passCut < 0, tick("startPass"), phase' = phase, sameLog, sameMedia,
    askedCut < 0,
    sameLive, chain' = chain, owed' = owed, applied' = applied, departed' = departed, cut' = cut, base' = base,
    named' = named, recovered' = recovered, damage' = damage, conflict' = conflict,
    excludedIds' = excludedIds, supersededIds' = supersededIds, droppedIds' = droppedIds, session' = session,
    passCut' = lsnHead, passBase' = live, drainPublished' = drainPublished,
  }
  /// The pass publishes its snapshot at its cut, after removals of snapshot members that the suffix recorded above
  /// it; the durable evidence is the snapshot until a block at or above the cut is durable. A pass under way when a
  /// planned exit stops fills publishes that exit's checkpoint, whose cut lies ahead of the stop.
  action publishPass: bool = all {
    Set("serving", "fillsStopped").contains(phase), passCut >= 0, tick("publishPass"), phase' = phase,
    closing(not(recorded)), askedCut < 0, sameAttempts, sameAsked, floorSettles(passCut),
    lsnHead' = lsnHead, open' = open, reserved' = reserved,
    region' = region, pending' = pending, replaced' = replaced, durable' = durable, certified' = certified,
    liveAt' = liveAt.keys().filter(l => l >= passCut).mapBy(l => liveAt.get(l)),
    durableLive' = if (durable > passCut) durableLive else passBase, before' = before,
    cut' = passCut, base' = passBase, named' = named, passCut' = -1, passBase' = Set(), recovered' = recovered, damage' = damage,
    conflict' = conflict, excludedIds' = excludedIds, supersededIds' = supersededIds, droppedIds' = droppedIds,
    session' = session, owed' = owed, applied' = applied, departed' = departed,
    chain' = chain.foldl([], (kept, sfx) => if (sfx.end <= passCut) kept else kept.append(sfx)),
    drainPublished' = drainPublished,
  }
  /// A block on the medium is damaged, and the ghost records its LSN. The block may lie above the certified end of a
  /// suffix that a load still reads: the load takes it for the unflushed tail, or refuses where a valid block of a
  /// later command stands behind it.
  action corrupt(u: int): bool = all {
    region.get(u).lsn >= 0, not(region.get(u).damaged), tick("corrupt"),
    phase' = phase, sameLog, sameRecord, sameRing, sameLate,
    live' = live, ever' = ever, nextId' = nextId, held' = held, payload' = payload, removedIds' = removedIds,
    tombAt' = tombAt, insAt' = insAt, damagedLsns' = damagedLsns.union(Set(region.get(u).lsn)),
    region' = region.set(u, { ...region.get(u), damaged: true }), pending' = pending, replaced' = replaced,
    durable' = durable, certified' = certified, liveAt' = liveAt, durableLive' = durableLive, before' = before,
  }
  action lose: bool = all {
    tenureOpen or phase == "loaded", tick("lose"), phase' = "lost", sameLog, sameMedia, sameStore,
    drainPublished' = false, sameLive,
  }
  /// A planned exit stops fills: fills and REPLACEs are refused, REMOVEs continue until all mutations stop, and a
  /// pass under way goes on.
  action stopFills: bool = all {
    phase == "serving", tick("stopFills"), phase' = "fillsStopped", sameLog, sameMedia, sameRecord, sameLive,
  }
  /// A planned exit that fails before the withdrawal resumes in place and serves its tenure again.
  action resumeDrain: bool = all {
    Set("fillsStopped", "published", "sealed").contains(phase), tick("resumeDrain"), phase' = "serving", sameLog,
    sameMedia, sameStore, drainPublished' = false, sameLive,
  }
  /// All mutations stop with the open block sealed, behind the exit's publish at the head or over a standing
  /// checkpoint: one cut at the tenure's start or above, with no pass under way and no Publish unanswered, whose
  /// commit would put another checkpoint in the record. Each checkpoint that a tenure
  /// publishes has such a cut. A predecessor's checkpoint has one where it was cut at the predecessor's reserved
  /// end. The code runs a pass of its own over that one, so the model holds more exits than the code.
  action stopMutations: bool = {
    val sealed = open.length() == 0
    val standing = phase == "fillsStopped" and named and cut >= start and passCut < 0
    val answered = askedCut < 0
    all {
      phase == "published" or standing, answered, sealed, tick("stopMutations"), phase' = "sealed", sameLog,
      sameMedia, sameRecord, sameLive,
    }
  }
  /// The withdrawal and the transfer write, once the certified end reached the head, the durable end of the sealed
  /// suffix: the target's recovery, or the outgoing owner's same-host restart after a refused or unknown transfer,
  /// replays the exit's checkpoint and that suffix.
  action transfer: bool = {
    val certifiedThroughHead = certified == lsnHead
    all {
      phase == "sealed", certifiedThroughHead, tick("transfer"), phase' = "transferred", sameLog, sameMedia,
      sameRecord, sameLive,
    }
  }
  /// The successor's fence ends every pending attempt, its warm load refuses the damaged history, and one write of
  /// its record drops the checkpoint, the cut and the chain together: the record names no checkpoint, no entry and
  /// no earlier suffix, and the floor of required history is the reserved end. A warm load reads a named checkpoint,
  /// so the fallback is of a record that names one. The tenure, which installed nothing and wrote no block, ends;
  /// the next incarnation's recovery opens cold from that record.
  action fallBack: bool = all {
    Set("lost", "transferred").contains(phase), named, damaged, tick("fallBack"), phase' = "dropped",
    base' = Set(), cut' = reserved, chain' = [],
    named' = false,
    owed' = 0, applied' = applied, departed' = departed,
    session' = session + 2, start' = reserved, lsnHead' = reserved, open' = [], reserved' = reserved,
    capacity' = capacity, pending' = Set(), region' = region, replaced' = replaced, durable' = reserved,
    certified' = reserved, liveAt' = Map(), durableLive' = Set(), before' = before, passCut' = -1,
    passBase' = Set(), recovered' = recovered, damage' = damage, conflict' = conflict, excludedIds' = excludedIds,
    supersededIds' = supersededIds, droppedIds' = droppedIds, drainPublished' = false,
    origin' = reserved, ring' = "once", seenFloor' = reserved, stray' = Set(), hidden' = Set(),
    askedCut' = -1, askedBase' = Set(), askedRaises' = false, askedLanded' = false,
    live' = Set(), ever' = ever, nextId' = nextId, held' = Set(), payload' = payload, sameGhost,
  }
  /// The successor's fence ends every pending attempt but those of `late`; its load replays the checkpoint, then what
  /// it reads of every suffix from the cut: inserts apply up to each suffix's first hole, and tombstones of whole blocks
  /// exclude ahead of that hole and, where the hole is damage, behind it. Behind a tail the load cuts them.
  /// A load that reports damage is refused: `recovered` holds what its replay computes, it installs nothing, hands
  /// on no end and writes nothing, and the run ends there, since a later load of the same record finds the same damage.
  /// Where `writes`, the step holds the two store writes as well: the last suffix's
  /// certified end rises to the blocks the load read whole, and the tenure's own suffix starts at the
  /// predecessor's reserved end with the floor's capacity. A record that names no checkpoint opens cold: the
  /// recovery loads nothing, keeps no suffix and owes no entry, the floor of required history is the reserved end,
  /// and the record stays unnamed until the tenure's first publish.
  action replay(late: Set[Block], writes: bool, act: str): bool = {
    val cold = not(named)
    def firstHole(sfx: Suffix): int = lsns(sfx).fold(sfx.end, (h, l) => if (l < h and not(whole(sfx, l))) l else h)
    val levels = 1.to(suffixes.length()).map(k => (k, suffixes[k - 1]))
    // FRONTIER names the tombstone of every whole record. The load keeps those of the blocks ahead of their suffix's
    // first hole and, where that hole is damage, of every block: it cuts the tombstones behind a tail.
    val frontier: Set[(int, int)] = levels.fold(Set(), (acc, ks) =>
      acc.union(recordsOf(ks._2, lsns(ks._2)).filter(r => r.kind != "ins").map(r => (ks._1, r.old))))
    def counted(sfx: Suffix): Set[int] = lsns(sfx).filter(l => l < firstInvalid(sfx) or damagedAt(sfx))
    val excluded = frontier.intersect(levels.fold(Set(), (acc, ks) =>
      acc.union(recordsOf(ks._2, counted(ks._2)).map(r => (ks._1, r.old)))))
    val inserted = levels.fold(Set(), (acc, ks) => acc.union(
      recordsOf(ks._2, lsns(ks._2).filter(l => l < firstHole(ks._2))).filter(r => r.kind != "rem").map(r => (ks._1, r))))
    // The inserts behind a damage hole are named as dropped; behind a tail the load names none.
    val dropped = levels.fold(Set(), (acc, ks) => acc.union(recordsOf(ks._2,
      lsns(ks._2).filter(l => l >= firstHole(ks._2) and damagedAt(ks._2))).filter(r => r.kind != "rem").map(r => r.id)))
    def took(k: int): Took = { ins: inserted.filter(p => p._1 == k).map(p => p._2.id),
      rem: excluded.filter(p => p._1 == k).map(p => p._2) }
    val eligible = base.map(r => (0, r)).union(inserted).filter(p => not(excluded.exists(x => x._2 == p._2.id)))
    // Of one key, the latest incarnation alone stays a candidate.
    val candidates = eligible.filter(p => eligible.forall(q => q._2.key != p._2.key or q._2.id <= p._2.id))
    val loaded = candidates.filter(p => candidates.forall(q => q == p or q._2.unit != p._2.unit or q._1 < p._1))
    val superseded = eligible.filter(p => not(candidates.contains(p))
      or candidates.exists(q => q._2.unit == p._2.unit and q._1 > p._1))
    val floor = if (cold) reserved else cut
    val capacityNext = (if (floor < reserved) floor else reserved) + J
    val bare = suffixes.length() == 0
    val end = if (bare or firstInvalid(last(suffixes)) <= last(suffixes).certified) 0 else firstInvalid(last(suffixes))
    val refused = damaged
    val opens = cold or (writes and not(refused))
    val installed = if (refused) Set() else loaded.map(p => p._2)
    val unloaded = 1.to(nextId - 1).filter(id => not(installed.exists(r => r.id == id)))
    all {
      Set("lost", "transferred", "dropped").contains(phase),
      tick(if (cold) "coldOpen" else if (phase == "transferred") "handoffRecover" else act),
      phase' = if (opens) "serving" else if (refused) "refused" else "loaded",
      pending' = late.map(b => sent(b)), region' = region, replaced' = replaced, durable' = reserved, certified' = reserved,
      liveAt' = Map(), durableLive' = installed, before' = if (cold) Set() else durableLive,
      chain' = if (opens and end > 0) raised(suffixes, end) else suffixes,
      owed' = if (opens or refused) 0 else end,
      applied' = if (bare) applied else applied.put(last(suffixes).session, took(suffixes.length())),
      departed' = levels.filter(ks => ks._1 < suffixes.length() and took(ks._1) != applied.get(ks._2.session))
        .map(ks => ks._2.session),
      cut' = floor, base' = base, named' = named, passCut' = -1, passBase' = Set(),
      recovered' = loaded.map(p => p._2), damage' = damaged,
      conflict' = loaded.size() + superseded.size() != eligible.size(), excludedIds' = excluded.map(p => p._2),
      supersededIds' = superseded.map(p => p._2.id), droppedIds' = dropped, session' = session + 2,
      drainPublished' = false,
      live' = installed, ever' = ever, nextId' = nextId, held' = Set(), payload' = payload,
      removedIds' = removedIds, insAt' = insAt, damagedLsns' = damagedLsns,
      missed' = unloaded,
      gone' = if (cold or (opens and reserved < capacityNext)) gone.union(unloaded) else gone,
      tombAt' = if (opens and reserved < capacityNext and not(bare))
        openTombs(if (end > 0) end else last(suffixes).certified) else tombAt,
      lsnHead' = reserved, open' = [], capacity' = capacityNext, start' = reserved,
      origin' = reserved, ring' = "once", seenFloor' = lower(floor, reserved), stray' = Set(), hidden' = Set(),
      askedCut' = -1, askedBase' = Set(), askedRaises' = false, askedLanded' = false,
      reserved' = if (not(opens)) reserved else if (reserved + RESERVE < capacityNext) reserved + RESERVE else capacityNext,
    }
  }
  /// The load and both writes, with no stop between them and every pending attempt ended.
  action recover: bool = replay(Set(), true, "recover")
  /// The load alone, behind a fence that leaves the attempts of `late` pending: blocks of the command that was
  /// outstanding when the host was lost.
  action load(late: Set[Block]): bool = all { late.forall(b => outstanding(b)), replay(late, false, "load") }
  /// The first store write raises the certified end of the chain's last suffix to the end that the load established.
  action raiseEnd: bool = all {
    phase == "loaded", owed > 0, tick("raiseEnd"), phase' = phase, sameLog, sameMedia, sameLive,
    chain' = raised(chain, owed), owed' = 0, applied' = applied, departed' = departed, cut' = cut, base' = base, named' = named,
    passCut' = passCut, passBase' = passBase, recovered' = recovered, damage' = damage, conflict' = conflict,
    excludedIds' = excludedIds, supersededIds' = supersededIds, droppedIds' = droppedIds, session' = session,
    drainPublished' = drainPublished,
  }
  /// The second write records the tenure's suffix, which closes the end of the one before it, and the tenure serves.
  /// A tenure whose required history fills the region records none until a publish raises its capacity.
  action openSuffix: bool = {
    val paid = owed == 0
    all {
      phase == "loaded", paid, tick("openSuffix"), phase' = "serving", sameMedia, sameRecord,
      closing(start < capacity),
      lsnHead' = lsnHead, open' = open, capacity' = capacity, start' = start,
      reserved' = if (start + RESERVE < capacity) start + RESERVE else capacity,
    }
  }
  action step = any {
    nondet k = KEYS.oneOf()
    nondet u = UNITS.oneOf()
    nondet split = Set(true, false).oneOf()
    fill(k, u, split),
    nondet r = live.union(Set(noRec)).oneOf()
    nondet u = UNITS.oneOf()
    nondet split = Set(true, false).oneOf()
    any { evict(r), replace(r, u, split) },
    seal,
    nondet b = pending.union(Set(none)).oneOf()
    any { land(b), complete(b) },
    certify,
    extend,
    publish,
    startPass,
    publishPass,
    nondet u = 0.to(J - 1).oneOf()
    corrupt(u),
    lose,
    recover,
    nondet late = pending.powerset().oneOf()
    load(late),
    raiseEnd,
    openSuffix,
    fallBack,
  }

  /// The free scheduler of a tenure whose ring may turn: the step that turns it, the one terminal of a command of
  /// several blocks, posted or not, a write that ends without a posted completion and its attempt's late landing, a
  /// hidden attempt,
  /// and a Publish that the store leaves unanswered, lands or not, and the tenure's later sight of the record.
  action ringStep = any {
    step,
    turnOn,
    nondet n = 2.to(RUN).oneOf()
    any { completeRun(n), abandonRun(n) },
    nondet b = pending.union(Set(none)).oneOf()
    any { abandon(b), hide(b) },
    nondet b = stray.union(hidden).union(Set(none)).oneOf()
    any { landStray(b), landHidden(b) },
    sendPass,
    landAsked,
    settle,
  }

  /// The free scheduler with a planned exit: fills stop, all mutations stop, the transfer, and a resume before it.
  action drainStep = any { step, stopFills, resumeDrain, stopMutations, transfer }

  /// The scheduler of a planned exit that can meet a Publish with no answer, which the store commits or not ahead of
  /// the tenure's next sight of the record.
  action askedDrainStep = any { drainStep, sendPass, landAsked, settle }

  /// The block holding LSN `l` is on the medium and undamaged.
  def intact(l: int): bool = region.get(l % J).lsn == l and not(region.get(l % J).damaged)
  /// The newest tombstone of `id` that no closed end hides is whole on the medium: its first and last blocks are intact.
  def tombstoned(id: int): bool = tombAt.keys().contains(id) and intact(tombAt.get(id)._1) and intact(tombAt.get(id)._2)
  /// A block of that tombstone, its first or its last, was damaged at some time, whether or not a later landing has
  /// since replaced it. This is a record of damage to those blocks: it holds from the first such damage on, for a
  /// split tombstone that never became whole too, and does not show that the damage resurrected the entry.
  def tombDamaged(id: int): bool = tombAt.keys().contains(id) and {
    val t = tombAt.get(id)
    damagedLsns.contains(t._1) or damagedLsns.contains(t._2)
  }
  /// A recovery took the step: the successor's after a host loss, the one after a planned transfer, or the cold
  /// open behind a fallback.
  val recovering = Set("recover", "load", "handoffRecover", "coldOpen").contains(ev)
  /// The LSNs of an earlier suffix's required history below its certified end.
  def below(sfx: Suffix): Set[int] = (if (sfx.start > cut) sfx.start else cut).to(sfx.certified - 1)
  /// CLOSED-TAIL: a load takes from each suffix that a later one follows exactly what the load which established its
  /// end took, and finds no hole below that end; where a block below a certified end stands damaged by a fault, the
  /// load is refused. A damaged copy that a late landing of the same block replaced is no damaged block. A refused
  /// load leaves the record's cut and its ancestry, each end in it, as it read them; apart from the record, it
  /// installs nothing, and it hands on no end.
  val ClosedEndExact = recovering implies ((phase == "refused" implies (cut, suffixes) == damagedRead)
    and (phase == "refused" implies live == Set())
    and (phase == "refused" implies owed == 0)
    and (if (chain.foldl(false, (hit, sfx) => hit or below(sfx).exists(l => damagedLsns.contains(l) and not(intact(l)))))
        phase == "refused"
      else suffixes.foldl(true, (ok, sfx) => ok and (sfx.session == last(suffixes).session
        or (not(departed.contains(sfx.session)) and firstInvalid(sfx) == sfx.certified)))))
  /// P6: no two recovered entries own one unit or one key.
  val OneOwner = recovered.forall(a => recovered.forall(b => a == b or (a.unit != b.unit and a.key != b.key)))
  /// P5: a recovery loads only acknowledged entries, and every checkpoint entry it does not load is excluded by a
  /// whole tombstone or superseded by a later level's owner of its unit.
  val ReplayReflectsCut = recovering implies (recovered.forall(r => ever.contains(r))
    and base.forall(r => recovered.contains(r) or excludedIds.contains(r.id) or supersededIds.contains(r.id)))
  /// The last load reported no damage, and the tracked tombstone of `id` starts in `last(chain)` after an invalid LSN
  /// at or above both the cut and that suffix's start. If `faulted`, an invalid LSN in that range must be in
  /// `damagedLsns`; it need not be the first hole the load found.
  def cutBehind(id: int, faulted: bool): bool = not(damage) and chain.length() > 0 and tombAt.keys().contains(id) and {
    val sfx = last(chain)
    val at = tombAt.get(id)._1
    sfx.start <= at and at < sfx.end and (if (sfx.start > cut) sfx.start else cut).to(at - 1).exists(l =>
      not(valid(sfx, l)) and (not(faulted) or damagedLsns.contains(l)))
  }
  /// FRONTIER: no recovered entry has a whole tombstone on the medium that no closed end hides, unless the tombstone
  /// stands behind the first hole of the record's last suffix and the load took that hole for the tail.
  val NoResurrection = recovering implies recovered.forall(r => not(tombstoned(r.id)) or cutBehind(r.id, false))
  /// At recovery, each recovered entry's unit holds its own payload unless a fault damaged the first or last block of
  /// its tracked tombstone, or this load reported no damage and that tombstone starts in the last suffix read, after
  /// an LSN in that suffix's replay range that is invalid and in `damagedLsns`.
  val RecoveredIntact = recovering implies recovered.forall(r => payload.get(r.unit) == r.id or tombDamaged(r.id)
    or cutBehind(r.id, true))
  /// An entry that a load did not install returns at no later load once a store write has closed the suffix it stood
  /// in: the record of a later tenure's suffix behind it, or a publication that leaves it out of the record
  /// (CLOSED-TAIL). Until that write the entry may return, as it would had its block landed ahead of the load, and
  /// the tenure appends no record: it acknowledges no fill and no removal, and gives out no place.
  val NoLateReturn = (recovering implies live.forall(r => not(gone.contains(r.id))))
    and (phase == "refused" or missed.subseteq(gone) or (lsnHead == origin and open.length() == 0))
  /// A load reports damage only at a block that a fault damaged: a host loss that tears the outstanding command
  /// leaves a tail, on a unit of a region that has turned too.
  val DamageFromFault = (recovering and damage) implies suffixes.foldl(true, (ok, sfx) => ok
    and (not(damagedAt(sfx)) or damagedLsns.contains(firstInvalid(sfx))))
  /// A load reports a lost block of the record's last suffix where the block lies below the certified end or a valid
  /// block of a later command stands behind it.
  val LostBlockReported = (recovering and not(damage) and chain.length() > 0) implies {
    val sfx = last(chain)
    (if (sfx.start > cut) sfx.start else cut).to(sfx.end - 1).forall(l => not(damagedLsns.contains(l)) or valid(sfx, l)
      or not(l < sfx.certified or (l + 1).to(sfx.end - 1).exists(a => valid(sfx, a) and blockAt(a).command > l)))
  }
  /// Every block of the running tenure on the medium lies below its durable end plus `RUN`, and fewer than `RUN`
  /// blocks from the first LSN of its command.
  val LandingsWithinRun = 0.to(J - 1).forall(u => region.get(u).session != session or {
    val b = region.get(u)
    b.lsn < durable + RUN and b.command <= b.lsn and b.lsn < b.command + RUN
  })
  /// A block of `r`'s suffix, from the replay's start through the one before its insert, is not intact on the
  /// medium: the ghost's account of the hole that drops `r`.
  def behindHole(r: Mutation): bool = insAt.keys().contains(r.id) and {
    val at = insAt.get(r.id)
    val suffixes = chain.append({ session: 0, start: start, certified: 0, end: lsnHead })
    suffixes.foldl(false, (found, sfx) => found or (sfx.start <= at and at < sfx.end
      and (if (sfx.start > cut) sfx.start else cut).to(at - 1).exists(l => not(intact(l)))))
  }
  /// The losses that R2 admits for `r`: a whole tombstone that no closed end hides excludes it, a later level superseded
  /// it after its removal, a block of its suffix before its insert is not intact, or a block of its own insert is not
  /// intact. Damage below the cut admits no loss: no replay reads a block there, and the named checkpoint owes the entry.
  def lossAdmitted(r: Mutation): bool = tombstoned(r.id)
    or behindHole(r) or (supersededIds.contains(r.id) and removedIds.contains(r.id))
    or (insAt.keys().contains(r.id) and insAt.get(r.id) >= cut
      and not(intact(insAt.get(r.id)) and (not(r.split) or intact(insAt.get(r.id) + 1))))
  /// R2 with fault-local loss: every entry live at the last durable block recovers, apart from the admitted losses.
  val Retained = recovering implies before.forall(r => recovered.contains(r) or lossAdmitted(r))
  /// P6 within one level: no two entries of one level claim a unit.
  val NoConflict = not(conflict)
  /// P7: a landing replaces only a block below the cut, which no replay needs.
  val HistoryNotReused = replaced < cut
  /// The head and the reserved end stay at or below the capacity, which stays at or below `start + J`: `start` is
  /// the start of the tenure's suffix in the stored record, which follows the cut of a publication that landed
  /// while the tenure's ring turned, so the bound is the floor's. `HistoryNotReused` covers the floor.
  val InTenureCapacity = lsnHead <= capacity and reserved <= capacity and capacity <= start + J
  val RefusalChangesNothing = ev == "refusedRange" implies (live, held, open, lsnHead, reserved) == prior
  /// Each suffix of the stored record starts at or below its certified end and has that end at or below its reserved
  /// end, as the check of a record asks. A Publish of a turning tenure can cut above the blocks that are durable.
  val StoredRangeOrdered =
    suffixes.foldl(true, (ok, sfx) => ok and sfx.start <= sfx.certified and sfx.certified <= sfx.end)
  /// No pending block shares its unit with an attempt of another block that may still land.
  val AttemptsApart = pending.forall(p => stray.union(hidden).forall(s => s.lsn == p.lsn or s.lsn % J != p.lsn % J))
  /// P7/R9: the head runs at most `UNCERTIFIED` blocks past the certified end, so the acknowledged records a replay
  /// could count as an unflushed tail stay bounded.
  val UncertifiedBounded = lsnHead <= certified + UNCERTIFIED
  /// The planned transfer follows a certify through the head, the durable end of the sealed suffix, with no record in
  /// the open block.
  val TransferAtCertifiedHead = ev == "transfer" implies (certified == lsnHead and open.length() == 0)
  /// Where the exit published its checkpoint at the head after fills stopped, every block on the medium from the cut
  /// on holds REMOVE records alone at the planned transfer, so that checkpoint holds every entry the recovery loads
  /// and the suffix past it only removes.
  val TransferFollowsPublish = (ev == "transfer" and drainPublished) implies 0.to(J - 1).forall(u =>
    region.get(u).lsn < cut or region.get(u).recs.foldl(true, (rems, r) => rems and r.kind == "rem"))
  /// At every planned transfer the record names a checkpoint cut at the tenure's start or above, so the recovery
  /// replays the tenure's own suffix alone, and no pass is under way and no Publish unanswered that would name another
  /// cut.
  val TransferNamesOwnCheckpoint = ev == "transfer" implies (named and cut >= start and passCut < 0 and askedCut < 0)
  /// HANDOFF-CUT-IS-EXACT (END): the recovery after a planned transfer loads exactly the membership at the
  /// withdrawal, the exit's checkpoint and the sealed suffix certified through the head, unless a fault damaged a
  /// block from the cut to the head and the replay reports damage. `prior` holds the state the recovery started
  /// from, whose live set and head the transfer fixed.
  val HandoffCutIsExact = ev == "handoffRecover" implies (recovered == prior._1
    or (damage and damagedLsns.exists(l => l >= cut and l < prior._4)))
  /// The transfer's write keeps the record: in the phases `sealed` and `transferred` the record's cut, checkpoint and
  /// chain, and whether it names a checkpoint, are as the stop of all mutations left them. The recovery reads all four.
  /// `landAsked` writes the record in `sealed` where a Publish stands asked and not landed at that stop.
  val TransferKeepsRecord = Set("sealed", "transferred").contains(phase) implies (cut, base, chain, named) == sealedRecord
  /// What a host loss inside the drain costs, judged until the tenure that opens behind it acts in `serving`. Behind a
  /// loss in `sealed` with the certified end at the head, a warm load that is not refused recovers exactly the live
  /// set at the loss, which `prior` holds as in `HandoffCutIsExact`. Behind a loss in any drain phase, a warm load
  /// ends in `refused` exactly when it reports damage, and a fallback, which drops the whole record, has a fault on a
  /// block from the cut at the loss up to, and not including, the head that the loss left.
  val DrainLossAccountsDamage = drainLoss != noLoss implies {
    val loads = Set("recover", "load").contains(ev)
    val certifiedSeal = drainLoss.phase == "sealed" and drainLoss.certified == drainLoss.head
    and {
      (loads and certifiedSeal and phase != "refused") implies recovered == prior._1,
      loads implies (damage iff phase == "refused"),
      ev == "fallBack" implies damagedLsns.exists(l => l >= drainLoss.cut and l < drainLoss.head),
    }
  }
  /// The dropped set never returns: a recovery behind a fallback, the cold open first, loads no entry acknowledged
  /// before the fallback, and the cold open loads none at all.
  val DroppedNeverReturns = recovering implies recovered.forall(r => r.id >= dropFloor)
  /// A record that names no checkpoint holds no entry and no suffix: a record with a suffix and no checkpoint is one
  /// no warm load replays.
  val UnnamedHoldsNothing = not(named) implies (base.size() == 0 and chain.length() == 0)
  /// A cold open loads no entry and leaves none live.
  val ColdOpenIsEmpty = ev == "coldOpen" implies (recovered == Set() and live == Set())
  /// A load that is not refused serves exactly the entries that its replay gives, so each property on those speaks of the
  /// successor's own entries.
  val LoadServesItsReplay = (recovering and phase != "refused") implies live == recovered
  val safety = OneOwner and ReplayReflectsCut and NoResurrection and RecoveredIntact and Retained and NoConflict
    and HistoryNotReused and InTenureCapacity and RefusalChangesNothing and UncertifiedBounded and HandoffCutIsExact
    and TransferAtCertifiedHead and TransferFollowsPublish and DroppedNeverReturns and UnnamedHoldsNothing
    and ColdOpenIsEmpty and ClosedEndExact and TransferNamesOwnCheckpoint and AttemptsApart and NoLateReturn
    and StoredRangeOrdered and LoadServesItsReplay
    and DamageFromFault and LostBlockReported and LandingsWithinRun and TransferKeepsRecord and DrainLossAccountsDamage

  val witnessRecovered = ev == "recover" and recovered.size() >= 1
  val witnessDamage = ev == "recover" and damage
  /// A load meets a valid block of a suffix at or above its closed end.
  val witnessClosedBlock = recovering and suffixes.foldl(false, (found, sfx) => found
    or readEnd(sfx).to(sfx.end - 1).exists(l => valid(sfx, l)))
  /// A load reads the suffixes of four tenures and reports no damage.
  val witnessFourSuffixes = recovering and not(damage) and session == 10 and chain.length() == 4
  val witnessRefused = ev == "refusedRange"
  /// A load leaves two blocks of the lost owner's outstanding command late.
  val witnessTwoLate = ev == "load" and pending.size() == 2
  val witnessWrapped = ev == "land" and replaced >= 0
  /// A block of a tenure whose ring turns completes on a unit that the same tenure wrote.
  val witnessTurned = ev == "complete" and ring == "turns" and replaced >= origin
  /// One terminal ends a command of two blocks of a tenure whose ring turns, on units that the same tenure wrote.
  val witnessRunTurned = ev == "completeRun" and ring == "turns" and replaced >= origin + 1
  /// The tenure's sight of a Publish that landed unanswered raises its capacity past its first `J` blocks.
  val witnessSettledRaise = ev == "settle" and capacity > origin + J
  /// A successor falls back behind a lost tenure whose live set was nonempty, and the next incarnation opens cold.
  val witnessFallBack = ev == "fallBack" and prior._1 != Set()
  val witnessColdOpen = ev == "coldOpen" and recovered == Set() and dropFloor > 1
  /// A recovery behind a fallback loads a nonempty set, entries of the cold tenure alone: the cold tenure published
  /// a checkpoint, so its record names one.
  val witnessWarmBehindDrop = ev == "recover" and dropFloor > 0 and recovered.size() >= 1 and named
  /// A cold tenure that acknowledged an entry and published no checkpoint is lost, and the next incarnation opens
  /// cold again.
  val witnessColdAgain = ev == "coldOpen" and dropFloor > 0 and nextId > dropFloor and prior._1 != Set()
    and recovered == Set() and live == Set()
  /// A recovery after a planned transfer loads a nonempty membership, and one reports damage.
  val witnessHandoffRecovered = ev == "handoffRecover" and recovered.size() >= 1
  val witnessHandoffDamage = ev == "handoffRecover" and damage
  /// A recovery after a planned transfer reports no damage and excludes an entry by a REMOVE of the sealed suffix.
  val witnessHandoffSuffixReplayed = ev == "handoffRecover" and not(damage) and excludedIds.size() >= 1
    and live == prior._1
  /// A recovery after a planned transfer reports no damage and loads an entry by an INSERT above the cut, and one
  /// that does so leaves out an entry of the checkpoint by a REMOVE above it.
  val witnessHandoffInsertLoaded = ev == "handoffRecover" and not(damage) and live == prior._1
    and live.exists(r => not(base.contains(r)))
  val witnessHandoffInsertAndRemoval = witnessHandoffInsertLoaded and base.exists(r => excludedIds.contains(r.id))
  /// A successor falls back behind a host loss that ended a drain phase.
  val witnessDrainLostDamaged = ev == "fallBack" and drainLoss != noLoss
}

/// The suffix model's free scheduler with a close of the tenure's admission, which is one-way: no action of the tenure
/// opens it again. Under a closed admission slot service returns a removed entry's unit although the durable prefix
/// does not cover the block that records the removal, and the close's drain removes an entry with no record at all. A
/// crash can bring either entry back, and its bytes stand only if no later fill writes the unit.
///
/// A fill that runs in steps is a claim, and each step that reads the close owes one rule by itself:
/// - a claim of one extent reads the close ahead of the pool's gate (`begin`) and again under it (`take`), so it takes
///   no unit that was returned behind the close;
/// - a placement holds a promise made while admission was open (`begin`) and takes a unit with no reading of the close
///   (`place`), a returned one included; the shard hold reads the close (`grant`), so no returned unit is granted;
/// - the receive reads the close ahead of the first write (`write`), so no returned unit is written.
///
/// An entry that leaves the membership is retired under its own id with the position of the block that records its
/// removal, and its unit waits for slot service. A block lands (`land`) ahead of the terminal that moves the durable
/// prefix over it (`learn`), and `complete` is both in one step; neither returns a unit. `service` samples the prefix
/// and the close and returns one unit whose position the prefix covers, or any one under a closed admission. The two
/// samples and the return are one step: neither sample can turn back, so a return judged on an older one is a return
/// that a later step still allows.
///
/// A drained entry stays in the set that a crash recovers, so a checkpoint without it would lose it. The first drain of
/// a tenure therefore bars every later capture, and it bars a pass in flight whose snapshot holds the drained entry,
/// unless the pass had proved its cut (`prove`). `publishPass` publishes a cut that `prove` proved, or proves the cut
/// itself with no stop before the store write.
///
/// The suffix's `fill` and `replace` stand for the fills that end while admission is open. One claim runs at a time. It
/// ends at its write or at a refusal, gives its unit back in that step and publishes no entry. With no unit free, `take`
/// is a refusal or no step, and `place` is no step. A second close changes nothing and is no action here.
module suffixClosed {
  pure val BOUND = 12
  import suffix(BOUND = BOUND, UNCERTIFIED = 4) as S

  /// `kind` is "none"; "sampled" or "promised" for a claim or a placement that read admission open and holds no unit;
  /// "taken" or "placed" for one that holds `unit`; and "granted" for either once it may write `unit`.
  type Claim = { kind: str, unit: int }
  /// The entry `id` left the membership and its `unit` waits for slot service. `position` is the LSN of the last block
  /// of its removal's record, or `NO_RECORD` behind the drain.
  type Retired = { unit: int, id: int, position: int }
  /// A unit that slot service of tenure `session` returned under a closed admission, ahead of a durable record of the
  /// removal of `id`, the entry retired from it. `bytes` is what the unit held then.
  type Return = { session: int, unit: int, id: int, bytes: int }
  /// The entry `id` that the drain of tenure `session` took out of the membership.
  type Drain = { session: int, id: int }
  pure val NO_CLAIM = { kind: "none", unit: 0 }
  pure val NO_RECORD = -1
  /// The bytes of a claim's write, which no entry's id names.
  pure val FOREIGN = -1

  /// The close, the claim, the retired entries and the state of the pass in flight are the host's memory: a host loss
  /// ends them. `proof` is "open" for a pass with no proof, or for no pass, "taken" behind `prove`, and "barred" for a
  /// pass that lost a member of its snapshot to the drain ahead of a proof.
  var closed: bool
  var claim: Claim
  var retired: Set[Retired]
  var proof: str
  /// Ghost: the returns and the drained entries of the running tenure and, behind a recovery, of the tenure it
  /// recovered.
  var returned: Set[Return]
  var drained: Set[Drain]

  /// The steps of a run: the suffix model's count, which the actions of this module raise as well.
  val turn = S::turn

  action keepPass = all { proof' = proof, drained' = drained }
  action keepUnits = all { retired' = retired, returned' = returned }
  action keep = all { closed' = closed, claim' = claim, keepUnits, keepPass }
  /// A step of the serving tenure that leaves the durable prefix as it is.
  action own(act: str, live: Set[S::Mutation], held: Set[int], payload: int -> int): bool = all {
    S::live' = live, S::held' = held, S::payload' = payload, S::durable' = S::durable, S::durableLive' = S::durableLive,
    stepped(act),
  }
  /// A step of the serving tenure over everything but the live set, the held units, the bytes and the durable prefix.
  action stepped(act: str): bool = all {
    S::phase == "serving", S::turn < BOUND, S::turn' = S::turn + 1, S::ev' = act,
    S::prior' = (S::live, S::held, S::open, S::lsnHead, S::reserved),
    S::session' = S::session, S::ever' = S::ever, S::nextId' = S::nextId, S::lsnHead' = S::lsnHead,
    S::open' = S::open, S::reserved' = S::reserved, S::capacity' = S::capacity, S::start' = S::start,
    S::region' = S::region, S::pending' = S::pending, S::replaced' = S::replaced,
    S::certified' = S::certified, S::chain' = S::chain, S::owed' = S::owed, S::applied' = S::applied, S::departed' = S::departed,
    S::origin' = S::origin, S::ring' = S::ring, S::seenFloor' = S::seenFloor, S::stray' = S::stray, S::hidden' = S::hidden, S::askedCut' = S::askedCut,
    S::askedBase' = S::askedBase, S::askedRaises' = S::askedRaises, S::askedLanded' = S::askedLanded,
    S::damagedRead' = S::damagedRead, S::cut' = S::cut, S::base' = S::base, S::named' = S::named,
    S::passCut' = S::passCut, S::passBase' = S::passBase, S::liveAt' = S::liveAt,
    S::before' = S::before, S::removedIds' = S::removedIds, S::tombAt' = S::tombAt, S::insAt' = S::insAt,
    S::damagedLsns' = S::damagedLsns, S::missed' = S::missed, S::gone' = S::gone,
    S::drainPublished' = S::drainPublished, S::dropFloor' = S::dropFloor, S::sealedRecord' = S::sealedRecord,
    S::drainLoss' = S::drainLoss,
    S::phase' = S::phase, S::recovered' = S::recovered, S::damage' = S::damage, S::conflict' = S::conflict,
    S::excludedIds' = S::excludedIds, S::supersededIds' = S::supersededIds, S::droppedIds' = S::droppedIds,
  }
  action hold(act: str): bool = own(act, S::live, S::held, S::payload)

  action init = all {
    S::init, closed' = false, claim' = NO_CLAIM, retired' = Set(), proof' = "open", returned' = Set(), drained' = Set(),
  }
  action close = all { not(closed), hold("close"), closed' = true, claim' = claim, keepUnits, keepPass }
  def retiring(r: S::Mutation, position: int): Set[Retired] =
    retired.union(Set({ unit: r.unit, id: r.id, position: position }))
  /// The close's drain ends the mapping of `k`'s entry and records nothing.
  action drain(k: int): bool = {
    nondet r = S::live.filter(x => x.key == k).oneOf()
    all {
      closed, own("drain", S::live.exclude(Set(r)), S::held.union(Set(r.unit)), S::payload), closed' = closed,
      claim' = claim, retired' = retiring(r, NO_RECORD), returned' = returned,
      proof' = if (proof == "open" and S::passCut >= 0 and S::passBase.contains(r)) "barred" else proof,
      drained' = drained.union(Set({ session: S::session, id: r.id })),
    }
  }
  /// The terminal of a block that landed earlier: the durable prefix passes it.
  action learn = {
    val b = S::region.get(S::durable % S::J)
    all {
      b.lsn == S::durable, stepped("learn"), keep,
      S::durable' = S::durable + 1, S::live' = S::live, S::payload' = S::payload,
      S::held' = S::held.exclude(S::releases(b)),
      S::durableLive' = if (S::liveAt.keys().contains(b.lsn)) S::liveAt.get(b.lsn) else S::durableLive,
    }
  }
  /// Slot service returns the unit of a retired entry: with admission open once the sampled prefix covers the block of
  /// its removal's record, and under a closed admission at any position.
  action service(u: int): bool = {
    nondet p = retired.filter(p => p.unit == u).oneOf()
    val covered = p.position != NO_RECORD and p.position < S::durable
    all {
      closed or covered, own("service", S::live, S::held.exclude(Set(u)), S::payload), closed' = closed, claim' = claim,
      retired' = retired.exclude(Set(p)), keepPass,
      returned' = if (covered) returned
        else returned.union(Set({ session: S::session, unit: u, id: p.id, bytes: S::payload.get(u) })),
    }
  }
  /// The reading of an open admission that a claim ("sampled") or a promise ("promised") starts from.
  action begin(kind: str): bool = all {
    claim.kind == "none", not(closed), hold(kind), closed' = closed, claim' = { kind: kind, unit: 0 }, keepUnits,
    keepPass,
  }
  def free(u: int): bool = not(S::owned.contains(u)) and retired.forall(p => p.unit != u)
  /// The refusal comes ahead of the choice of a unit, so it needs no free one.
  action take(u: int): bool = {
    val closedUnderGate = closed
    all {
      claim.kind == "sampled", closedUnderGate or free(u), hold(if (closedUnderGate) "refusedTake" else "take"),
      closed' = closed, claim' = if (closedUnderGate) NO_CLAIM else { kind: "taken", unit: u }, keepUnits, keepPass,
    }
  }
  action place(u: int): bool = all {
    claim.kind == "promised", free(u), hold("place"), closed' = closed, claim' = { kind: "placed", unit: u },
    keepUnits, keepPass,
  }
  action grant = {
    val closedAtGrant = closed
    all {
      Set("taken", "placed").contains(claim.kind), hold(if (closedAtGrant) "refusedGrant" else "grant"),
      closed' = closed, claim' = if (closedAtGrant) NO_CLAIM else { kind: "granted", unit: claim.unit }, keepUnits,
      keepPass,
    }
  }
  action write = {
    val closedAtReceive = closed
    all {
      claim.kind == "granted",
      own(if (closedAtReceive) "refusedWrite" else "write", S::live, S::held,
        if (closedAtReceive) S::payload else S::payload.set(claim.unit, FOREIGN)),
      closed' = closed, claim' = NO_CLAIM, keepUnits, keepPass,
    }
  }

  /// The suffix's fills end while admission is open and leave a claim's unit alone; every other action of the suffix
  /// runs under a closed admission too.
  action fill(k: int, u: int, split: bool): bool = all {
    not(closed), free(u), u != claim.unit, S::fill(k, u, split), keep,
  }
  /// The suffix refuses the append of a record that does not fit, and the entry stays.
  action retire(r: S::Mutation, split: bool): bool = all {
    retired' = if (S::fits({ ...S::noRec, split: split })) retiring(r, if (split) S::lsnHead + 1 else S::lsnHead) else retired,
    closed' = closed, claim' = claim, returned' = returned, keepPass,
  }
  action replace(r: S::Mutation, u: int, split: bool): bool = all {
    not(closed), free(u), u != claim.unit, S::replace(r, u, split), retire(r, split),
  }
  action evict(k: int): bool = {
    nondet r = S::live.filter(x => x.key == k).oneOf()
    all { S::evict(r), retire(r, false) }
  }
  action seal = all { S::seal, keep }
  action land = { nondet b = S::pending.oneOf() all { S::land(b), keep } }
  action corrupt(u: int): bool = all { S::corrupt(u), keep }
  action complete = { nondet b = S::pending.oneOf() all { S::complete(b), keep } }

  /// The running tenure's drain ended a mapping, so no capture starts.
  val drainMarked = drained.exists(d => d.session == S::session)
  /// A capture with no stop between its start and its store write.
  action publish = { val barred = drainMarked all { not(barred), S::publish, keep } }
  action startPass = { val barred = drainMarked all { not(barred), S::startPass, keep } }
  /// The pass in flight proves its cut, and its store write is under way.
  action prove = all {
    S::passCut >= 0, proof == "open", hold("prove"), closed' = closed, claim' = claim, keepUnits, proof' = "taken",
    drained' = drained,
  }
  action publishPass = all {
    proof != "barred", S::publishPass, closed' = closed, claim' = claim, keepUnits, proof' = "open", drained' = drained,
  }

  action lose = all {
    S::lose, closed' = false, claim' = NO_CLAIM, retired' = Set(), proof' = "open", returned' = returned,
    drained' = drained,
  }
  action recover = all {
    S::recover, closed' = closed, claim' = claim, retired' = retired, proof' = proof,
    returned' = returned.filter(p => p.session == S::session), drained' = drained.filter(d => d.session == S::session),
  }
  action step = any {
    nondet k = S::KEYS.oneOf()
    nondet u = S::UNITS.oneOf()
    nondet split = Set(true, false).oneOf()
    any {
      fill(k, u, split),
      nondet r = S::live.filter(x => x.key == k).oneOf()
      replace(r, u, split),
    },
    nondet k = S::KEYS.oneOf()
    any { evict(k), drain(k) },
    seal, land, complete, learn,
    all { S::certify, keep },
    all { S::extend, keep },
    publish, startPass, prove, publishPass,
    nondet u = 0.to(S::J - 1).oneOf()
    corrupt(u),
    lose, recover,
    all { S::fallBack, keep },
    close, begin("sampled"), begin("promised"), grant, write,
    nondet u = S::UNITS.oneOf()
    any { service(u), take(u), place(u) },
  }
  /// `step` in two halves, by the unit of the run's first entry, which every later state names. A schedule with no entry
  /// stands in both.
  action firstOnUnitOne = all { S::ever.forall(r => r.id != 1 or r.unit == 1), step }
  action firstOnUnitTwo = all { S::ever.forall(r => r.id != 1 or r.unit == 2), step }

  /// The units that the running tenure returned behind its close.
  val returnedHere: Set[int] = returned.filter(p => p.session == S::session).map(p => p.unit)
  /// No claim of one extent takes such a unit.
  val ClosedReturnUntaken = claim.kind == "taken" implies not(returnedHere.contains(claim.unit))
  /// No claim and no placement gets the writable grant of such a unit.
  val ClosedReturnUngranted = claim.kind == "granted" implies not(returnedHere.contains(claim.unit))
  /// Such a unit holds the bytes it was returned with until the tenure ends: no later fill of the tenure writes it.
  val ClosedReleaseUnclaimed = returned.forall(p => p.session == S::session implies S::payload.get(p.unit) == p.bytes)
  /// What a load gives: the entries that the successor serves, and for a refused load, which installs none, what its
  /// replay computes.
  val given = if (S::phase == "refused") S::recovered else S::live
  /// A recovery gives each entry that the lost tenure's drain took out and whose INSERT was sealed, apart from the losses
  /// that `Retained` admits: no checkpoint of the tenure left it out, and no installation does.
  val DrainedEntryRetained = S::recovering implies S::ever.forall(r =>
    drained.contains({ session: S::session - 2, id: r.id }) implies (not(S::insAt.keys().contains(r.id))
      or given.contains(r) or S::lossAdmitted(r)))
  val closedSafety = S::safety and ClosedReturnUntaken and ClosedReturnUngranted and ClosedReleaseUnclaimed
    and DrainedEntryRetained

  /// A recovery loads an entry whose unit the lost tenure returned under its closed admission: `logged` where a REMOVE
  /// was recorded, and otherwise behind the drain.
  def recoveredBehindReturn(logged: bool): bool = S::ev == "recover" and returned.exists(p =>
    drained.contains({ session: p.session, id: p.id }) != logged
      and S::live.exists(r => r.unit == p.unit and r.id == p.id))
  val witnessClosedReleaseRecovered = recoveredBehindReturn(true)
  val neverClosedReleaseRecovered = not(witnessClosedReleaseRecovered)
  val witnessDrainedReleaseRecovered = recoveredBehindReturn(false)
  val neverDrainedReleaseRecovered = not(witnessDrainedReleaseRecovered)
  /// A recovery loads a drained entry from the checkpoint.
  val neverDrainedEntryInCheckpoint = not(S::ev == "recover"
    and drained.exists(d => S::base.exists(r => r.id == d.id and S::live.contains(r))))
}
