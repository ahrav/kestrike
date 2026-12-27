/// LOG-FLOOR: the coverage of one shard stored as a head record, write-once segments and one base record a page,
/// with a version floor in the head. The head holds the fence, its version, a floor, the mark `folded`, the names
/// of the segments a reader must read, the batches whose segment write is not yet acknowledged (inline), and the
/// next segment number. A segment holds one committed batch under a key of its writer's tenure and its number. A
/// base holds the entries folded so far for one page. The model derives from the tree's `quint/coverage.qnt`:
/// tenures are integers, a later tenure is larger, and every store write is applied later, once, or never; the
/// host learns success, failure or nothing.
///
/// The six rules of the log: HEAD-FENCE, COMMIT-AT-HEAD, SPILL-ORDER, FOLD-ORDER, BASE-UNION, READ-BEHIND-FENCE.
/// The six rules of the floor: HEAD-FLOOR, the head's floor blocks every version at or below it, of every key, a
/// head write may raise it and a fence write keeps it. DROP-BELOW, the write that raises the floor drops the name
/// of each segment whose every entry ends at or below the new floor, and no other. FOLDED-MARK, the head write
/// that drops a folded name raises `folded` to the highest version it folded. SKIP-BASES, a tenure whose fence
/// write returns `folded` at or below the floor is ready behind its segment reads and reads a base only before
/// its first write of it. BASE-UNDER-HEAD, a base write leaves out an entry only at or below the floor of the
/// head the tenure holds from its own acknowledged write or its re-read. FLOOR-BEFORE-SUBMIT, a raise enters the
/// tenure's coverage before its write is submitted, and an INVALIDATE at or below the floor is answered from the
/// tenure's own acknowledged head with no write.
///
/// `START` 0 leaves every record empty; 1 starts with tenure 1 ready; 2 adds tenure 1's acknowledged entry
/// `(1, 1)` inline under the name `(1, 0)`, its segment not written; 3 has that entry folded into its base and
/// its name trimmed, so `folded` is 1; 4 has tenure 1's acknowledged raise of the floor to 1 and nothing else.
/// `FLOOR` false switches the raise, the repeat and the skip off; with `TOP` 1 that is the log with no floor.
/// `WRONG` 0 is the rule. 1 to 7 are the log's forms: 1 acknowledges at the segment's write; 2 drops a batch from
/// the inline part once its segment write is sent; 3 drops a name once its base write is sent; 4 keys a segment
/// by its number alone; 5 writes a base as the folded entries alone; 6 reads a base ahead of the fence; 7 numbers
/// a segment from the head under the tenure's own key. 11 to 18 are the floor's: 11 a raise drops every name; 12
/// a fence write resets the floor; 13 an admission reads the entries and not the floor; 14 a raise enters the
/// coverage at its reply; 15 a base write leaves out entries below a floor that is only sent; 16 a trim leaves
/// `folded` as it was; 17 a start skips the bases whatever the head says; 18 a repeat is answered from a floor
/// that is only sent.
module shardfloor {
  const BOUND: int
  const TENURES: int
  const START: int
  const NPAGES: int
  const TOP: int
  const FLOOR: bool
  const WRONG: int
  pure val KEYS = Set(1, 2)
  pure val VERSIONS = 1.to(TOP)
  pure val PAIRS = tuples(KEYS, VERSIONS)
  pure val REQUESTS = 12
  type Entry = (int, int)
  /// A batch entry under its segment: (tenure of the key, number, key, version).
  type Tuple = (int, int, int, int)
  type Head = { fence: int, ver: int, next: int, floor: int, folded: int, named: Set[(int, int)], inline: Set[Tuple] }
  type Base = { ver: int, entries: Set[Entry] }
  /// A request has kind "fence", "commit", "trim" or "raise" on the head, "seg" for a segment's create, "fold" on
  /// a base.
  type Req = { id: int, t: int, kind: str, at: int, hv: Head, tup: Tuple, page: int, base: Base, k: int, v: int }
  type Result = { ok: bool, t: int, kind: str, hv: Head, tup: Tuple, page: int, base: Base }
  type Ack = { t: int, k: int, v: int, id: int }
  var hd: Head
  var segs: Set[Tuple]
  var base: int -> Base
  var inflight: Set[Req]
  var results: int -> Result
  var pending: Set[Req]
  var nextId: int
  var fenced: Set[int]
  var kh: int -> Head
  var staleHead: Set[int]
  /// The tenures whose fence write returned a head with `folded` above the floor: they read every base.
  var must: Set[int]
  /// The segments whose create a tenure saw acknowledged, and those whose create it sent.
  var durable: int -> Set[(int, int)]
  var sentSeg: int -> Set[(int, int)]
  /// The named segments a tenure read or holds, and the tuples it knows for them.
  var loaded: int -> Set[(int, int)]
  var content: int -> Set[Tuple]
  var based: int -> Set[int]
  var kb: int -> int -> Base
  var staleBase: Set[(int, int)]
  var sentBase: int -> Set[Entry]
  /// A tenure's coverage in memory: its entries and the floor it holds.
  var cov: int -> Set[Entry]
  var cfl: int -> int
  /// A tenure's own count of the segments it numbered; a number is used once, whatever its commit's outcome.
  var mine: int -> int
  var withdrawn: Set[int]
  var resident: Set[(int, int, int)]
  var refused: Set[(int, int, int)]
  var acks: Set[Ack]
  var succeeded: Set[int]
  var prevCov: int -> Set[Entry]
  var prevCfl: int -> int
  var prevUnion: Set[Entry]
  var prevFence: int
  var prevFloor: int
  /// What a reader would read at the instant a tenure's fence committed.
  var atFence: int -> Set[Entry]
  var turn: int

  pure val NOHEAD = { fence: 0, ver: 0, next: 0, floor: 0, folded: 0, named: Set(), inline: Set() }
  pure val NOBASE = { ver: 0, entries: Set() }
  pure val NOTUP = (0, 0, 0, 0)
  pure val FIRST = { ...NOHEAD, fence: 1, ver: 1 }
  pure val HELD = { ...FIRST, ver: 2, next: 1, named: Set((1, 0)), inline: Set((1, 0, 1, 1)) }
  pure val TRIMMED = { ...FIRST, ver: 4, next: 1, folded: 1 }
  pure val RAISED = { ...FIRST, ver: 2, floor: 1 }
  pure val ONEBASE = { ver: 1, entries: Set((1, 1)) }
  pure def larger(a: int, b: int): int = if (a > b) a else b
  pure def under(f: int): Set[Entry] = PAIRS.filter(e => e._2 <= f)
  def tenures = 1.to(TENURES)
  def pagesAll = 0.to(NPAGES - 1)
  def pageOf(k: int): int = (k - 1) % NPAGES
  def segOf(u: Tuple): (int, int) = (u._1, u._2)
  def entryOf(u: Tuple): Entry = (u._3, u._4)
  def entriesOf(us: Set[Tuple]): Set[Entry] = us.map(u => entryOf(u))
  def inlineSegs(h: Head): Set[(int, int)] = h.inline.map(u => segOf(u))
  def allBases: Set[Entry] = pagesAll.fold(Set(), (acc, p) => acc.union(base.get(p).entries))
  /// What a start reads by the head's word: the floor, the inline batches, the named segments, and every base
  /// where `folded` stands above the floor.
  def readable: Set[Entry] = under(hd.floor).union(entriesOf(hd.inline))
    .union(entriesOf(segs.filter(u => hd.named.contains(segOf(u)))))
    .union(if (not(FLOOR) or hd.folded > hd.floor) allBases else Set())
  def live(t: int): bool = tenures.contains(t) and not(withdrawn.contains(t))
  def ready(t: int): bool = fenced.contains(t) and kh.get(t).named.subseteq(loaded.get(t))
    and (must.contains(t) implies based.get(t) == pagesAll)
  def covered(t: int, k: int, v: int): bool = cov.get(t).contains((k, v)) or v <= cfl.get(t)
  pure def onHeadKind(kind: str): bool = kind == "fence" or kind == "commit" or kind == "trim" or kind == "raise"
  def onHead(r: Req): bool = onHeadKind(r.kind)
  def awaitingHead(t: int): bool = pending.exists(r => r.t == t and onHead(r))
  def awaitingSeg(t: int, s: (int, int)): bool = pending.exists(r => r.t == t and r.kind == "seg" and segOf(r.tup) == s)
  def awaitingBase(t: int, p: int): bool = pending.exists(r => r.t == t and r.kind == "fold" and r.page == p)
  def knownBases(t: int): Set[Entry] = pagesAll.fold(Set(), (acc, p) => acc.union(kb.get(t).get(p).entries))
  def tuplesOf(t: int, s: (int, int)): Set[Tuple] = content.get(t).filter(u => segOf(u) == s)

  action init = {
    val h = if (START == 0) NOHEAD else if (START == 2) HELD else if (START == 3) TRIMMED
      else if (START == 4) RAISED else FIRST
    def one(t: int): bool = START > 0 and t == 1
    def two(t: int): bool = START == 2 and t == 1
    def three(t: int): bool = START == 3 and t == 1
    val first = if (START == 2 or START == 3) Map(1 -> { ok: true, t: 1, kind: "commit", hv: HELD, tup: (1, 0, 1, 1), page: 0, base: NOBASE })
      else if (START == 4) Map(1 -> { ok: true, t: 1, kind: "raise", hv: RAISED, tup: NOTUP, page: 0, base: NOBASE })
      else Map()
    val firstAcks = if (START == 2 or START == 3) Set({ t: 1, k: 1, v: 1, id: 1 })
      else if (START == 4) under(1).map(e => { t: 1, k: e._1, v: e._2, id: 1 })
      else Set()
    val held = if (START == 2 or START == 3) Set((1, 1)) else Set()
    all {
      hd' = h, segs' = if (START == 3) Set((1, 0, 1, 1)) else Set(),
      base' = pagesAll.mapBy(p => if (START == 3 and p == 0) ONEBASE else NOBASE),
      inflight' = Set(), pending' = Set(), results' = first,
      nextId' = if (START >= 2) 2 else 1,
      fenced' = if (START > 0) Set(1) else Set(),
      kh' = tenures.mapBy(t => if (one(t)) h else NOHEAD),
      staleHead' = Set(), staleBase' = Set(),
      must' = if (START > 0) Set(1) else Set(),
      durable' = tenures.mapBy(t => if (three(t)) Set((1, 0)) else Set()),
      sentSeg' = tenures.mapBy(t => if (two(t) or three(t)) Set((1, 0)) else Set()),
      loaded' = tenures.mapBy(t => if (two(t)) Set((1, 0)) else Set()),
      content' = tenures.mapBy(t => if (two(t)) Set((1, 0, 1, 1)) else Set()),
      based' = tenures.mapBy(t => if (one(t)) pagesAll else Set()),
      kb' = tenures.mapBy(t => pagesAll.mapBy(p => if (three(t) and p == 0) ONEBASE else NOBASE)),
      sentBase' = tenures.mapBy(t => Set()),
      cov' = tenures.mapBy(t => if (one(t)) held else Set()),
      cfl' = tenures.mapBy(t => if (one(t)) h.floor else 0),
      mine' = tenures.mapBy(t => if (two(t) or three(t)) 1 else 0),
      withdrawn' = Set(), resident' = Set(), refused' = Set(),
      acks' = firstAcks, succeeded' = if (START >= 2) Set(1) else Set(),
      prevCov' = tenures.mapBy(t => if (one(t)) held else Set()),
      prevCfl' = tenures.mapBy(t => if (one(t)) h.floor else 0),
      prevUnion' = held.union(under(h.floor)), prevFence' = h.fence, prevFloor' = h.floor,
      atFence' = tenures.mapBy(t => Set()),
      turn' = 0,
    }
  }
  action tick = all {
    turn < BOUND, turn' = turn + 1, prevCov' = cov, prevCfl' = cfl, prevUnion' = readable, prevFence' = hd.fence,
    prevFloor' = hd.floor,
  }
  action keepStore = all { hd' = hd, segs' = segs, base' = base, inflight' = inflight, results' = results }
  action keepFills = all { resident' = resident, refused' = refused }
  action keepGhosts = all { acks' = acks, succeeded' = succeeded, atFence' = atFence }
  action keepHeadSide = all { fenced' = fenced, kh' = kh, staleHead' = staleHead, mine' = mine, must' = must }
  action keepSegSide = all { durable' = durable, sentSeg' = sentSeg, loaded' = loaded, content' = content }
  action keepBaseSide = all { based' = based, kb' = kb, staleBase' = staleBase, sentBase' = sentBase }
  action keepCov = all { cov' = cov, cfl' = cfl }
  action submit(rs: Set[Req]): bool = all {
    inflight' = inflight.union(rs), pending' = pending.union(rs), nextId' = nextId + rs.size(),
    hd' = hd, segs' = segs, base' = base, results' = results,
  }
  action withdraw(t: int): bool = all {
    withdrawn' = withdrawn.union(Set(t)), keepStore, pending' = pending, nextId' = nextId,
    keepHeadSide, keepSegSide, keepBaseSide, keepCov, keepFills, keepGhosts,
  }
  def headReq(t: int, kind: str, at: int, h: Head, u: Tuple): Req =
    { id: nextId, t: t, kind: kind, at: at, hv: h, tup: u, page: 0, base: NOBASE, k: u._3, v: u._4 }

  /// HEAD-FENCE and HEAD-FLOOR: a tenure reads the head. A newer fence withdraws it; otherwise it submits a
  /// compare-and-swap on the read version that sets its fence and keeps the floor, `folded`, every name and every
  /// inline batch.
  action fence(t: int): bool = all {
    live(t), not(fenced.contains(t)), not(awaitingHead(t)), tick,
    if (hd.fence > t) withdraw(t)
    else all {
      nextId <= REQUESTS,
      submit(Set(headReq(t, "fence", hd.ver,
        { ...hd, fence: t, ver: hd.ver + 1, floor: if (WRONG == 12) 0 else hd.floor }, NOTUP))),
      keepHeadSide, keepSegSide, keepBaseSide, keepCov, keepFills, keepGhosts, withdrawn' = withdrawn,
    },
  }
  /// READ-BEHIND-FENCE: a fenced tenure reads a segment its head names and that it does not hold.
  action readSeg(t: int, s: (int, int)): bool = {
    val us = segs.filter(u => segOf(u) == s)
    all {
      live(t), fenced.contains(t), kh.get(t).named.contains(s), not(loaded.get(t).contains(s)), tick,
      loaded' = loaded.set(t, loaded.get(t).union(Set(s))), content' = content.set(t, content.get(t).union(us)),
      cov' = cov.set(t, cov.get(t).union(entriesOf(us))), cfl' = cfl, durable' = durable, sentSeg' = sentSeg,
      keepStore, pending' = pending, nextId' = nextId, keepHeadSide, keepBaseSide, keepFills, keepGhosts,
      withdrawn' = withdrawn,
    }
  }
  /// READ-BEHIND-FENCE: a fenced tenure reads a base once. Under `WRONG` 6 the read may stand ahead of the fence.
  action readBase(t: int, p: int): bool = {
    val rec = base.get(p)
    all {
      live(t), WRONG == 6 or fenced.contains(t), not(based.get(t).contains(p)), tick,
      based' = based.set(t, based.get(t).union(Set(p))), kb' = kb.set(t, kb.get(t).set(p, rec)),
      cov' = cov.set(t, cov.get(t).union(rec.entries)), cfl' = cfl, staleBase' = staleBase, sentBase' = sentBase,
      keepStore, pending' = pending, nextId' = nextId, keepHeadSide, keepSegSide, keepFills, keepGhosts,
      withdrawn' = withdrawn,
    }
  }
  /// COMMIT-AT-HEAD: INVALIDATE(k, v) above the head's floor by a ready tenure. The entry enters the tenure's
  /// coverage, and one call submits the compare-and-swap of the head, with the batch inline under a new name, and
  /// the segment's create.
  action invalidate(t: int, k: int, v: int): bool = {
    val h = kh.get(t)
    val u = (if (WRONG == 4) 0 else t, if (WRONG == 4 or WRONG == 7) h.next else mine.get(t), k, v)
    val value = { ...h, ver: h.ver + 1, next: h.next + 1, named: h.named.union(Set(segOf(u))), inline: h.inline.union(Set(u)) }
    val commit = headReq(t, "commit", h.ver, value, u)
    val create = { ...commit, id: nextId + 1, kind: "seg", at: 0, hv: NOHEAD }
    all {
      live(t), ready(t), not(awaitingHead(t)), not(staleHead.contains(t)), v > h.floor, nextId + 1 <= REQUESTS, tick,
      submit(Set(commit, create)),
      cov' = cov.set(t, cov.get(t).union(Set((k, v)))), cfl' = cfl,
      content' = content.set(t, content.get(t).union(Set(u))), loaded' = loaded.set(t, loaded.get(t).union(Set(segOf(u)))),
      sentSeg' = sentSeg.set(t, sentSeg.get(t).union(Set(segOf(u)))), durable' = durable,
      mine' = mine.set(t, mine.get(t) + 1), fenced' = fenced, kh' = kh, staleHead' = staleHead, must' = must,
      resident' = resident.exclude(Set((t, k, v))), refused' = refused,
      keepBaseSide, keepGhosts, withdrawn' = withdrawn,
    }
  }
  /// A fenced tenure sends the create of a segment whose batch its head holds inline and whose write it has not
  /// seen acknowledged: its own after a lost reply, or a predecessor's.
  action spill(t: int, u: Tuple): bool = all {
    live(t), fenced.contains(t), kh.get(t).inline.contains(u), not(durable.get(t).contains(segOf(u))),
    not(awaitingSeg(t, segOf(u))), nextId <= REQUESTS, tick,
    submit(Set({ ...headReq(t, "seg", 0, NOHEAD, u) })),
    sentSeg' = sentSeg.set(t, sentSeg.get(t).union(Set(segOf(u)))), durable' = durable, loaded' = loaded, content' = content,
    keepHeadSide, keepBaseSide, keepCov, keepFills, keepGhosts, withdrawn' = withdrawn,
  }
  /// BASE-UNION and BASE-UNDER-HEAD: the base of page `p`, which the tenure has read, is written on its known
  /// version as the union of the known base and the entries of the named segments on that page, less every entry
  /// at or below the floor of the head the tenure holds. Under `WRONG` 5 the write holds the folded entries
  /// alone; under 15 it leaves out what lies below the floor of the tenure's coverage.
  action foldBase(t: int, p: int): bool = {
    val prior = kb.get(t).get(p)
    val fl = if (WRONG == 15) cfl.get(t) else kh.get(t).floor
    val namedTuples = content.get(t).filter(u => kh.get(t).named.contains(segOf(u)))
    val more = entriesOf(namedTuples).filter(e => pageOf(e._1) == p and e._2 > fl).exclude(prior.entries)
    val kept = prior.entries.filter(e => e._2 > fl)
    val written = { ver: prior.ver + 1, entries: if (WRONG == 5) more else kept.union(more) }
    all {
      live(t), ready(t), based.get(t).contains(p), not(awaitingBase(t, p)), not(staleBase.contains((t, p))),
      more.size() > 0 or (FLOOR and kept != prior.entries), nextId <= REQUESTS, tick,
      submit(Set({ id: nextId, t: t, kind: "fold", at: prior.ver, hv: NOHEAD, tup: NOTUP, page: p, base: written, k: 0, v: 0 })),
      sentBase' = sentBase.set(t, sentBase.get(t).union(more)), based' = based, kb' = kb, staleBase' = staleBase,
      keepHeadSide, keepSegSide, keepCov, keepFills, keepGhosts, withdrawn' = withdrawn,
    }
  }
  /// SPILL-ORDER, FOLD-ORDER and FOLDED-MARK: one compare-and-swap of the head drops the inline batches whose
  /// segment the tenure saw written, and the names of the segments whose every entry the bases it knows hold or
  /// the head's floor blocks, with their inline batches; it raises `folded` to the highest version above the
  /// floor among the entries of the dropped names. Under `WRONG` 16 it leaves `folded`.
  action trim(t: int): bool = {
    val h = kh.get(t)
    val spilled = if (WRONG == 2) sentSeg.get(t) else durable.get(t)
    val held = if (WRONG == 3) knownBases(t).union(sentBase.get(t)) else knownBases(t)
    val gone = h.named.filter(s => loaded.get(t).contains(s)
      and tuplesOf(t, s).forall(u => held.contains(entryOf(u)) or u._4 <= h.floor))
    val mark = content.get(t).filter(u => gone.contains(segOf(u)) and u._4 > h.floor)
      .fold(h.folded, (m, u) => larger(m, u._4))
    val value = { ...h, ver: h.ver + 1, named: h.named.exclude(gone), folded: if (WRONG == 16) h.folded else mark,
                  inline: h.inline.filter(u => not(spilled.contains(segOf(u))) and not(gone.contains(segOf(u)))) }
    all {
      live(t), ready(t), not(awaitingHead(t)), not(staleHead.contains(t)), nextId <= REQUESTS, tick,
      value.named != h.named or value.inline != h.inline,
      submit(Set(headReq(t, "trim", h.ver, value, NOTUP))),
      keepHeadSide, keepSegSide, keepBaseSide, keepCov, keepFills, keepGhosts, withdrawn' = withdrawn,
    }
  }
  /// HEAD-FLOOR, DROP-BELOW and FLOOR-BEFORE-SUBMIT: a ready tenure raises the floor by one version. The write
  /// drops the name, and the inline batch, of each segment whose every entry ends at or below the new floor; the
  /// new floor enters the tenure's coverage and evicts its residents at or below it before the write is
  /// submitted. Its acknowledged success acknowledges every pair at or below the new floor. Under `WRONG` 11 the
  /// write drops every name; under 14 the floor enters the coverage at the reply.
  action raise(t: int): bool = {
    val h = kh.get(t)
    val f = h.floor + 1
    val below = if (WRONG == 11) h.named
      else h.named.filter(s => loaded.get(t).contains(s) and tuplesOf(t, s).forall(u => u._4 <= f))
    val value = { ...h, ver: h.ver + 1, floor: f, named: h.named.exclude(below),
                  inline: h.inline.filter(u => not(below.contains(segOf(u)))) }
    all {
      FLOOR, live(t), ready(t), not(awaitingHead(t)), not(staleHead.contains(t)), h.floor < TOP, nextId <= REQUESTS, tick,
      submit(Set(headReq(t, "raise", h.ver, value, NOTUP))),
      cov' = cov, cfl' = if (WRONG == 14) cfl else cfl.set(t, larger(cfl.get(t), f)),
      resident' = resident.filter(r => not(r._1 == t and r._3 <= f)), refused' = refused,
      keepHeadSide, keepSegSide, keepBaseSide, keepGhosts, withdrawn' = withdrawn,
    }
  }
  /// A repeat: INVALIDATE(k, v) at or below the floor of the head the tenure holds, where that head is the value
  /// of the tenure's own head write whose success it learned. It is acknowledged with no store request, and the
  /// acknowledgment names that write. Under `WRONG` 18 the floor of the tenure's coverage answers, and an answer
  /// with no such write names request 0, which no reply names.
  action repeat(t: int, k: int, v: int): bool = {
    val h = kh.get(t)
    val wrote = succeeded.filter(i => results.get(i).ok and results.get(i).t == t and onHeadKind(results.get(i).kind)
      and results.get(i).hv == h)
    all {
      FLOOR, live(t), ready(t), tick,
      if (WRONG == 18) v <= cfl.get(t) else (v <= h.floor and wrote != Set()),
      acks' = acks.union(if (wrote == Set()) Set({ t: t, k: k, v: v, id: 0 }) else wrote.map(i => { t: t, k: k, v: v, id: i })),
      succeeded' = succeeded, atFence' = atFence,
      resident' = resident.exclude(Set((t, k, v))), refused' = refused,
      keepStore, pending' = pending, nextId' = nextId, keepHeadSide, keepSegSide, keepBaseSide, keepCov,
      withdrawn' = withdrawn,
    }
  }
  /// A tenure re-reads the head after a commit, a trim or a raise failed its condition or timed out: a newer
  /// fence withdraws it; otherwise the read becomes its basis.
  action reread(t: int): bool = all {
    live(t), staleHead.contains(t), not(awaitingHead(t)), tick,
    if (hd.fence > t) withdraw(t)
    else all {
      kh' = kh.set(t, hd), staleHead' = staleHead.exclude(Set(t)), fenced' = fenced, mine' = mine, must' = must,
      cov' = cov.set(t, cov.get(t).union(entriesOf(hd.inline))), cfl' = cfl.set(t, larger(cfl.get(t), hd.floor)),
      keepStore, pending' = pending, nextId' = nextId, keepSegSide, keepBaseSide, keepFills, keepGhosts,
      withdrawn' = withdrawn,
    },
  }
  action rereadBase(t: int, p: int): bool = {
    val rec = base.get(p)
    all {
      live(t), staleBase.contains((t, p)), not(awaitingBase(t, p)), tick,
      kb' = kb.set(t, kb.get(t).set(p, rec)), staleBase' = staleBase.exclude(Set((t, p))),
      cov' = cov.set(t, cov.get(t).union(rec.entries)), cfl' = cfl, based' = based, sentBase' = sentBase,
      keepStore, pending' = pending, nextId' = nextId, keepHeadSide, keepSegSide, keepFills, keepGhosts,
      withdrawn' = withdrawn,
    }
  }
  /// FILL(k, v) by a ready tenure: admitted when its coverage leaves `(k, v)` uncovered. Under `WRONG` 13 the
  /// admission reads the entries and not the floor.
  action fill(t: int, k: int, v: int): bool = all {
    live(t), ready(t), not(resident.contains((t, k, v))), not(refused.contains((t, k, v))), tick,
    if (if (WRONG == 13) cov.get(t).contains((k, v)) else covered(t, k, v))
      all { refused' = refused.union(Set((t, k, v))), resident' = resident }
    else all { resident' = resident.union(Set((t, k, v))), refused' = refused },
    keepStore, pending' = pending, nextId' = nextId, keepHeadSide, keepSegSide, keepBaseSide, keepCov,
    keepGhosts, withdrawn' = withdrawn,
  }
  /// The store applies a request. A head write commits exactly when its version is the head's; a segment's
  /// create commits exactly when no segment stands under its key; a base write commits exactly when its version
  /// is the base's.
  action apply(r: Req): bool = {
    val ok = if (onHead(r)) hd.ver == r.at
      else if (r.kind == "seg") not(segs.exists(u => segOf(u) == segOf(r.tup)))
      else base.get(r.page).ver == r.at
    all {
      tick, inflight' = inflight.exclude(Set(r)),
      hd' = if (ok and onHead(r)) r.hv else hd,
      segs' = if (ok and r.kind == "seg") segs.union(Set(r.tup)) else segs,
      base' = if (ok and r.kind == "fold") base.set(r.page, r.base) else base,
      results' = results.put(r.id, { ok: ok, t: r.t, kind: r.kind, hv: r.hv, tup: r.tup, page: r.page, base: r.base }),
      pending' = pending, nextId' = nextId, keepHeadSide, keepSegSide, keepBaseSide, keepCov, keepFills,
      acks' = acks, succeeded' = succeeded, withdrawn' = withdrawn,
      atFence' = if (ok and r.kind == "fence") atFence.set(r.t, readable) else atFence,
    }
  }
  /// The host learns a decided request's result. A fence success adopts the head with its floor and its inline
  /// batches, and the tenure must read every base when `folded` stands above the floor; a commit success
  /// acknowledges the INVALIDATE; a raise success acknowledges every pair at or below its floor; a segment's
  /// success, or its refusal because the segment exists, marks the segment written; a fold success makes its
  /// value the known base. Under `WRONG` 1 the segment's success acknowledges; under 17 no start reads the bases.
  action reply(r: Req): bool = {
    val res = results.get(r.id)
    val t = r.t
    val ack = Set({ t: t, k: r.k, v: r.v, id: r.id })
    val swept = under(r.hv.floor).map(e => { t: t, k: e._1, v: e._2, id: r.id })
    val fencedNow = res.ok and r.kind == "fence"
    all {
      live(t), tick, keepStore, nextId' = nextId, keepFills, atFence' = atFence, mine' = mine,
      pending' = pending.exclude(Set(r)), withdrawn' = withdrawn, based' = based, sentBase' = sentBase, sentSeg' = sentSeg,
      succeeded' = if (res.ok) succeeded.union(Set(r.id)) else succeeded,
      fenced' = if (fencedNow) fenced.union(Set(t)) else fenced,
      must' = if (fencedNow and WRONG != 17 and (not(FLOOR) or r.hv.folded > r.hv.floor)) must.union(Set(t)) else must,
      kh' = if (res.ok and onHead(r)) kh.set(t, r.hv) else kh,
      staleHead' = if (not(res.ok) and onHead(r) and r.kind != "fence") staleHead.union(Set(t)) else staleHead,
      content' = if (fencedNow) content.set(t, content.get(t).union(r.hv.inline)) else content,
      loaded' = if (fencedNow) loaded.set(t, loaded.get(t).union(inlineSegs(r.hv))) else loaded,
      cov' = if (fencedNow) cov.set(t, cov.get(t).union(entriesOf(r.hv.inline))) else cov,
      cfl' = if (res.ok and onHead(r)) cfl.set(t, larger(cfl.get(t), r.hv.floor)) else cfl,
      durable' = if (r.kind == "seg") durable.set(t, durable.get(t).union(Set(segOf(r.tup)))) else durable,
      kb' = if (res.ok and r.kind == "fold") kb.set(t, kb.get(t).set(r.page, r.base)) else kb,
      staleBase' = if (not(res.ok) and r.kind == "fold") staleBase.union(Set((t, r.page))) else staleBase,
      acks' = if (res.ok and ((r.kind == "commit" and WRONG != 1) or (r.kind == "seg" and WRONG == 1))) acks.union(ack)
        else if (res.ok and r.kind == "raise") acks.union(swept) else acks,
    }
  }
  /// The reply is lost or times out, whether or not the store applied the request.
  action timeout(r: Req): bool = all {
    tick, pending' = pending.exclude(Set(r)),
    staleHead' = if (onHead(r) and r.kind != "fence") staleHead.union(Set(r.t)) else staleHead,
    staleBase' = if (r.kind == "fold") staleBase.union(Set((r.t, r.page))) else staleBase,
    fenced' = fenced, kh' = kh, mine' = mine, must' = must, keepSegSide, based' = based, kb' = kb, sentBase' = sentBase,
    keepCov, keepStore, nextId' = nextId, keepFills, keepGhosts, withdrawn' = withdrawn,
  }
  action applyId(i: int): bool = all { inflight.exists(r => r.id == i), nondet r = inflight.filter(r => r.id == i).oneOf() apply(r) }
  action replyId(i: int): bool = all {
    pending.exists(r => r.id == i), results.keys().contains(i), nondet r = pending.filter(r => r.id == i).oneOf() reply(r)
  }
  action timeoutId(i: int): bool = all { pending.exists(r => r.id == i), nondet r = pending.filter(r => r.id == i).oneOf() timeout(r) }
  action step = any {
    nondet t = tenures.oneOf()
    any { fence(t), trim(t), reread(t), raise(t) },
    nondet t = tenures.oneOf()
    nondet p = pagesAll.oneOf()
    any { readBase(t, p), foldBase(t, p), rereadBase(t, p) },
    nondet t = tenures.oneOf()
    nondet s = tenures.union(Set(0)).map(a => 0.to(2).map(n => (a, n))).flatten().oneOf()
    readSeg(t, s),
    nondet t = tenures.oneOf()
    nondet k = KEYS.oneOf()
    nondet v = VERSIONS.oneOf()
    any { invalidate(t, k, v), fill(t, k, v), repeat(t, k, v) },
    nondet t = tenures.oneOf()
    nondet u = tenures.map(a => kh.get(a).inline).flatten().oneOf()
    spill(t, u),
    nondet i = 1.to(REQUESTS).oneOf()
    any { applyId(i), replyId(i), timeoutId(i) },
  }

  /// Every acknowledged INVALIDATE rests on the tenure's own head write, whose success the host learned from its
  /// reply, that committed with the tenure's fence and either is a commit that carries the entry inline or holds
  /// a floor at or above the entry's version; and every commit, trim, raise, fold or segment write in flight or
  /// awaiting its reply belongs to a tenure that fenced.
  val NoAckBeforeAuthoritative = acks.forall(a => succeeded.contains(a.id) and results.keys().contains(a.id) and {
      val res = results.get(a.id)
      res.ok and res.t == a.t and res.hv.fence == a.t
        and ((res.kind == "commit" and entriesOf(res.hv.inline).contains((a.k, a.v)))
          or (onHeadKind(res.kind) and a.v <= res.hv.floor))
    })
    and inflight.union(pending).forall(r => r.kind == "fence" or fenced.contains(r.t))
  /// STORED-UNION, as a step property: what a start reads by the head's word never shrinks in a step, the fence
  /// and the floor never fall, and no tenure's coverage shrinks.
  val StoredNeverDecreases = prevUnion.subseteq(readable) and prevFence <= hd.fence and prevFloor <= hd.floor
    and tenures.forall(t => prevCov.get(t).subseteq(cov.get(t)) and prevCfl.get(t) <= cfl.get(t))
  /// STORED-UNION: the floor, the inline batches, the named segments and, where `folded` stands above the floor,
  /// the bases together hold every acknowledged entry.
  val StoredUnion = acks.forall(a => readable.contains((a.k, a.v)))
  /// A ready tenure covers every INVALIDATE that it or an earlier tenure acknowledged.
  val ReadyCoverageComplete = tenures.forall(t => ready(t) implies
    acks.forall(a => a.t <= t implies covered(t, a.k, a.v)))
  val NoCoveredResidency = resident.forall(r => acks.forall(a => not(a.t <= r._1 and a.k == r._2 and a.v == r._3)))
  /// What a tenure reads behind its fence: once it is ready, its coverage holds everything a start read by the
  /// head's word at the instant its fence committed, wherever its reads of segments and bases fell.
  val FenceRead = tenures.forall(t => ready(t) implies atFence.get(t).forall(e => covered(t, e._1, e._2)))
  val safety = NoAckBeforeAuthoritative and StoredNeverDecreases and StoredUnion and ReadyCoverageComplete
    and NoCoveredResidency and FenceRead

  def okOf(i: int, kind: str): bool = results.keys().contains(i) and results.get(i).ok and results.get(i).kind == kind
  def ids = 1.to(REQUESTS)
  def namedNow: Set[Entry] = entriesOf(hd.inline).union(entriesOf(segs.filter(u => hd.named.contains(segOf(u)))))
  def byCommit(a: Ack): bool = results.keys().contains(a.id) and results.get(a.id).kind == "commit"
  /// Witnesses: each is expected to be reachable, so its negation as an invariant is expected to be violated.
  val witnessFoldAndTrim = ids.exists(i => okOf(i, "trim") and results.get(i).hv.named.size() == 0)
    and pagesAll.exists(p => base.get(p).entries.size() > 0)
  val witnessCarryForward = tenures.exists(t => t > 1 and ready(t) and acks.exists(a => a.t < t))
  val witnessSuccessorAck = acks.exists(a => a.t > 1)
  val witnessLateFold = ids.exists(i => okOf(i, "fold") and hd.fence > results.get(i).t)
  /// A successor that is ready with no base read, and covers an entry an earlier tenure acknowledged by a commit.
  val witnessSkip = tenures.exists(t => t > 1 and ready(t) and not(must.contains(t)) and based.get(t) == Set()
    and acks.exists(a => a.t < t and byCommit(a)))
  /// An entry acknowledged by a commit that no inline batch, no named segment and no base holds: the floor alone
  /// blocks it, and its name left the head by a raise.
  val witnessFloorAlone = acks.exists(a => byCommit(a) and a.v <= hd.floor and not(namedNow.contains((a.k, a.v)))
    and not(allBases.contains((a.k, a.v))))
  /// A successor that had to read the bases, and an entry that a base alone holds above the floor.
  val witnessMust = tenures.exists(t => t > 1 and ready(t) and must.contains(t))
    and acks.exists(a => a.v > hd.floor and not(namedNow.contains((a.k, a.v))) and allBases.contains((a.k, a.v)))
  /// A repeat answered from a head write that is no raise: a fence's reply, a commit or a trim.
  val witnessRepeat = acks.exists(a => results.keys().contains(a.id) and results.get(a.id).kind != "raise"
    and a.v <= results.get(a.id).hv.floor)
  /// A fill admitted above a raised floor, and a fill refused by the floor where no entry names it.
  val witnessAbove = resident.exists(r => cfl.get(r._1) >= 1 and r._3 > cfl.get(r._1))
  val witnessUnder = refused.exists(r => not(cov.get(r._1).contains((r._2, r._3))) and r._3 <= cfl.get(r._1))
  /// A base written with an entry left out below the head's floor.
  val witnessBaseShrank = ids.exists(i => okOf(i, "fold") and ids.exists(j => j < i and okOf(j, "fold")
    and results.get(j).page == results.get(i).page and not(results.get(j).base.entries.subseteq(results.get(i).base.entries))))
  val notSkip = not(witnessSkip)
  val notFloorAlone = not(witnessFloorAlone)
  val notMust = not(witnessMust)
  val notRepeat = not(witnessRepeat)
  val notAbove = not(witnessAbove)
  val notUnder = not(witnessUnder)
  val notCarry = not(witnessCarryForward)
  val notFoldAndTrim = not(witnessFoldAndTrim)
  val notLateFold = not(witnessLateFold)
  val notBaseShrank = not(witnessBaseShrank)
}
