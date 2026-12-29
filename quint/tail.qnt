/// One tail page with several owners. An object lies on a first page of its own, which names it in its header, and on a
/// row of a tail page that it shares with the other fills of that page. The row holds the end of its body and names it
/// as well. The tail page takes rows while it is open, over any number of turns, and leaves in one write. The rule on
/// units is the one of `payload.qnt`, asked for each owner by itself.
///
/// The owner keeps one byte for each unit. Its count holds the installed owners of a tail page and the writer's hold,
/// and its bit says that this start omitted an owner of the page. A page comes back at a count of 0 with no bit.
///
/// The instance is a drive of four units, or of five with a third owner. At the start the first two or three objects
/// share the tail page on unit 0 and have their first pages on the units from 2 on, and unit 1 is free. Its steps:
/// - a fill takes a unit for its first page, sends that page and joins an open tail page or opens one (`begin`); it can
///   lose its right to publish at any step (`end`), and its first page then comes back behind its own write's terminal
///   (`giveBack`);
/// - the tail page leaves, with the rows of ended fills or without them (`send`), or it goes back unsent (`drop`); with
///   `TURNS` it leaves by the rule on turns (`turnEnds`);
/// - the terminals (`endFirst`, `endTail`), a landing behind a bad end or behind the owner's end (`land`) and the
///   publication (`publish`), a REPLACE where an earlier version of the key is installed;
/// - an object leaves the index with a removal in the journal (`evict`), the journal's flush (`flush`), the return of
///   the units (`reuse`) and the pass that returns the pages of omitted owners (`sweep`);
/// - an INVALIDATE of the key with several versions is acknowledged (`cover`);
/// - a store write that raises the certified end (`askEnd`), opens the tenure's log (`openLog`) or is a Publish
///   (`askPublish`), and its answer (`answer`);
/// - the owner's end at any point (`crash`), the end of its writes (`cease`) and the next start (`recover`).
///
/// COMPLETED-LANDS-NO-LATER and DURABLE, premises: a write that ended with success has landed whole and lands no later,
/// and it is on the drive behind every cut, as a flushed journal block is.
///
/// WHOLE-OR-REFUSED, a premise: a page that landed in part fails its check, and no hit takes a byte of it.
module tail {
  /// The steps of a run. A bound of 0 counts none, and the search is of the whole state graph.
  const BOUND: int
  /// The tenures of a run. The last one serves reads alone.
  const TENURES: int
  /// The new objects of a run.
  const FILLS: int
  /// The objects that share the tail page at the start, two or three.
  const SHARED: int
  /// Whether the new objects are later versions of the key of object 1. Such a version can also have no row, and one
  /// unit then stands for all of its own pages.
  const AGAIN: bool
  /// Where the metadata names the first objects at the start: in the "row"s of the checkpoint, or in the last "block"s
  /// of the journal, which no certified end covers. With "omitted" they have rows, and this start omitted object 1.
  /// With "both" it omitted object 1 as well, whose row stands beside an INSERT of object 2 on the tail page of unit 1:
  /// an earlier start omitted object 1, and object 2 is a later version of its key.
  const NAMED: str
  /// Whether a unit takes either kind of page. Without it the units 0 and 1 take tail pages and the rest first pages.
  const MIXED: bool
  /// The most hits that read at one time.
  const HITS: int
  /// Whether a tail page leaves by the rule on turns. Without it a page leaves at any step or never, behind any number
  /// of turns.
  const TURNS: bool

  type Place = {first: int, tail: int}
  /// `stage` is "none", "open", "ended" for a fill that lost its right to publish and still holds its first page,
  /// "published" and "gone". `write` is the first page's write: "none", "sent" or "done".
  type Object = {stage: str, place: Place, write: str}
  /// A tail page in the owner's memory: its `step` is "none", "open", "sent", "done" behind its write's success, or
  /// "settled" once the writer's hold ended. `rows` are the objects that joined it, `sent` the rows that its write
  /// carried, `sends` counts its writes, and `waits` the ends of turns behind which it stayed open.
  type Tail = {step: str, rows: Set[int], sent: Set[int], sends: int, waits: int}
  /// What stands on a unit: the first page of the object `first`, or the rows of a tail page. A torn page has neither.
  type Page = {first: int, rows: Set[int]}
  /// A write that can land behind its bad end or behind its owner's end.
  type Late = {unit: int, page: Page}
  /// A journal block: the object it inserts and the one it removes.
  type Block = {insert: int, remove: int}
  /// The shard record: the tenure `by` whose checkpoint it names and that checkpoint's rows, the place in the journal
  /// from which a load replays, the tenures whose suffixes it names, and each suffix's certified end.
  type Record = {by: int, rows: Set[int], cut: int, suffixes: Set[int], ends: int -> int}
  /// `phase` is "serving", "down" while the ended owner's writes can land, and "ceased" behind them. `pool` are the
  /// free units, and `count` and `bits` the units' bytes. `holders` are the objects that hold their units, `omitted`
  /// the ones that this start omitted, `failed` the units held for the attach, and `hits` the objects under a read. An
  /// acknowledged INVALIDATE covers the versions of the key up to `mark`. `log` is the journal, `starts` the place
  /// where each tenure's suffix begins, and the blocks below `flushed` are on the drive.
  ///
  /// `record` is the shard record of the last answer, and `asked` a store write without its answer. `loads` is
  /// the end of this start's read of each earlier suffix, until the record names the tenure's own suffix. `holed` says
  /// that this start left out a row of the checkpoint that the record still names. `lost` are the objects that this
  /// start reports as lost with their tail pages.
  ///
  /// Ghosts: `marked` are the objects whose two writes both ended with success, `spoiled` the units of this attach's
  /// bad ends, `doomed` the owners of its failed pages, and `broken` the rules that a step broke.
  type State = {
    phase: str, tenure: int, objects: int -> Object, tails: int -> Tail, holders: Set[int], index: Set[int],
    pool: Set[int], count: int -> int, bits: Set[int], omitted: Set[int], mark: int,
    failed: Set[int], late: Set[Late], hits: Set[int], log: List[Block], starts: int -> int, flushed: int,
    record: Record, asked: Record, loads: int -> int, holed: bool, lost: Set[int], marked: Set[int],
    spoiled: Set[int], doomed: Set[int], broken: Set[str], pages: int -> Page
  }
  var st: State
  var turn: int

  pure val UNITS = 0.to(SHARED + 1)
  pure val LAID = 1.to(SHARED)
  pure val OBJECTS = 1.to(SHARED + FILLS)
  pure val OWNERS = Set(1, 2, 3)
  pure val NONE = -1
  pure val NOWHERE = OWNERS.mapBy(_ => 0)
  pure val NO_COUNT = UNITS.mapBy(_ => 0)
  pure val NO_PLACE: Place = {first: NONE, tail: NONE}
  pure val NO_TAIL: Tail = {step: "none", rows: Set(), sent: Set(), sends: 0, waits: 0}
  pure val TORN: Page = {first: NONE, rows: Set()}
  pure val NO_BLOCK: Block = {insert: NONE, remove: NONE}
  pure val NO_RECORD: Record = {by: NONE, rows: Set(), cut: 0, suffixes: Set(), ends: NOWHERE}
  pure def larger(a: int, b: int): int = if (a > b) a else b
  pure def firstPage(o: int): Page = {first: o, rows: Set()}
  pure def tailPage(rows: Set[int]): Page = {first: NONE, rows: rows}
  pure def unitsOf(p: Place): Set[int] = Set(p.first, p.tail).exclude(Set(NONE))

  pure val fresh = (SHARED + 1).to(SHARED + FILLS)
  pure val tailUnits = if (MIXED) UNITS else Set(0, 1)
  pure val firstUnits = if (MIXED) UNITS else UNITS.exclude(tailUnits)
  /// The objects that are versions of the one key, a larger number a later one.
  pure val VERSIONS = Set(1).union(if (AGAIN) fresh else Set()).union(if (NAMED == "both") Set(2) else Set())
  pure def supersedes(v: int, o: int): bool = VERSIONS.contains(v) and VERSIONS.contains(o) and v > o
  def object(o: int): Object = st.objects.get(o)
  def tailAt(t: int): Tail = st.tails.get(t)
  def units(o: int): Set[int] = unitsOf(object(o).place)
  /// An owner that takes steps. The last tenure's start is the last step of a run.
  def serving: bool = st.phase == "serving" and st.tenure < TENURES
  pure def withObject(s: State, o: int, x: Object): State = {...s, objects: s.objects.set(o, x)}
  pure def withTail(s: State, t: int, x: Tail): State = {...s, tails: s.tails.set(t, x)}
  /// Records that a step broke `rule` where `held` is false.
  pure def noted(s: State, rule: str, held: bool): State =
    if (held) s else {...s, broken: s.broken.union(Set(rule))}
  /// The fills of a tail page that can still publish.
  pure def fillsOf(s: State, t: int): Set[int] =
    OBJECTS.filter(o => s.objects.get(o).stage == "open" and s.objects.get(o).place.tail == t)
  /// Whether an acknowledged Publish of this tenure left out every entry that its start omitted: the checkpoint is its
  /// own, and a replay starts behind the suffixes of the earlier tenures.
  pure def republished(s: State): bool = s.record.by == s.tenure and s.record.cut >= s.starts.get(s.tenure)
  /// A unit comes back to the pool with its byte clear. One that failed stays out for the attach.
  pure def back(s: State, u: int): State =
    if (s.failed.contains(u)) s
    else noted({...withTail(s, u, NO_TAIL), pool: s.pool.union(Set(u)), bits: s.bits.exclude(Set(u))}, "twice",
      not(s.pool.contains(u)))
  /// The count of a tail page falls by one, for an owner or for the writer's hold. At 0 the page comes back, but where
  /// an omitted owner can still be named.
  pure def less(s: State, t: int): State = {
    val left = s.count.get(t) - 1
    val fallen = {...s, count: s.count.set(t, left)}
    val spared = s.bits.contains(t) and not(republished(s))
    if (left == 0 and not(spared)) back(fallen, t) else fallen
  }
  /// The writer's hold ends once the page is written and each fill of it is published or ended.
  pure def settled(s: State, t: int): State =
    if (t != NONE and fillsOf(s, t) == Set() and s.tails.get(t).step == "done")
      less(withTail(s, t, {...s.tails.get(t), step: "settled"}), t)
    else s
  /// An object gives up its first page and its part of the tail page's count. An omitted one is in no count.
  pure def leave(s: State, o: int): State = {
    val p = s.objects.get(o).place
    val left = back({...withObject(s, o, {...s.objects.get(o), stage: "gone"}), holders: s.holders.exclude(Set(o)),
      omitted: s.omitted.exclude(Set(o))}, p.first)
    if (p.tail == NONE or s.omitted.contains(o)) left else less(left, p.tail)
  }
  /// The bytes and the pool that a start builds from the entries that it found, of which it installed `index` and lost
  /// `lost`. Each owner that it installed or lost counts one, and each page of another one gets the bit.
  pure def tabled(s: State, found: Set[int], index: Set[int], lost: Set[int]): State = {
    val held = found
    val counted = index.union(lost)
    val omitted = held.exclude(counted)
    val firsts = held.map(o => s.objects.get(o).place.first)
    val count = UNITS.mapBy(u => counted.filter(o => s.objects.get(o).place.tail == u).size())
    val bits = omitted.map(o => s.objects.get(o).place.tail).exclude(Set(NONE))
    {...s, holders: held, index: index, lost: lost, omitted: omitted, count: count, bits: bits,
      pool: UNITS.filter(u => count.get(u) == 0 and not(firsts.contains(u)) and not(bits.contains(u))),
      tails: UNITS.mapBy(u => {
        val rows = held.filter(o => s.objects.get(o).place.tail == u)
        if (rows == Set()) NO_TAIL else {step: "settled", rows: rows, sent: rows, sends: 1, waits: 0}})}
  }

  action tick = all {BOUND == 0 or turn < BOUND, turn' = if (BOUND == 0) 0 else turn + 1}
  action init = all {
    st' = {
      val both = NAMED == "both"
      val blocks = if (both) Set(2) else if (NAMED == "block") LAID else Set()
      val log = range(1, SHARED + 1).foldl(List(), (l, o) =>
        if (blocks.contains(o)) l.append({insert: o, remove: NONE}) else l)
      val omits = both or NAMED == "omitted"
      val index = if (omits) LAID.exclude(Set(1)) else LAID
      tabled({phase: "serving", tenure: 1,
        objects: OBJECTS.mapBy(o => if (LAID.contains(o))
            {stage: "published", place: {first: o + 1, tail: if (both) o - 1 else 0}, write: "none"}
          else {stage: "none", place: NO_PLACE, write: "none"}),
        tails: UNITS.mapBy(_ => NO_TAIL), holders: Set(), index: Set(), pool: Set(), count: NO_COUNT, bits: Set(),
        omitted: Set(), mark: 0, failed: Set(), late: Set(), hits: Set(), log: log, starts: NOWHERE,
        flushed: log.length(),
        record: {by: if (omits) 0 else 1, rows: LAID.exclude(blocks), cut: 0, suffixes: Set(1),
          ends: NOWHERE.set(1, if (both) 1 else 0)},
        asked: NO_RECORD, loads: NOWHERE, holed: false, lost: Set(), marked: LAID, spoiled: Set(), doomed: Set(),
        broken: Set(),
        pages: UNITS.mapBy(u => if (u > 1) firstPage(u - 1) else if (both) tailPage(Set(u + 1))
          else if (u == 0) tailPage(LAID) else TORN)}, LAID, index, Set())
    },
    turn' = 0
  }

  /// The certified end of this tenure's suffix, by the last answer of the store.
  def certain: int = larger(st.record.ends.get(st.tenure), st.record.cut)
  /// Whether the shard record names this tenure's own suffix, which closes each earlier one at its certified end. The
  /// tenure's log takes blocks from then on.
  def opened: bool = st.record.suffixes.contains(st.tenure)
  /// Whether the tenure hands out units: behind its own suffix in the record, and behind a damaged row of the
  /// checkpoint only once its Publish has replaced that checkpoint.
  def handsOut: bool = opened and not(st.holed)

  /// A fill takes a free unit, sends its first page there and joins a tail page: one that is open, or a free unit that
  /// it opens, whose count then holds the writer's hold. No row joins a page behind its send.
  action begin(o: int, b: int, t: int): bool = {
    val page = if (t == NONE) NO_TAIL else tailAt(t)
    val joins = page.step == "open"
    val opens = if (joins or t == NONE) Set() else Set(t)
    val rows = if (joins) page.rows.union(Set(o)) else Set(o)
    val joined = if (joins) {...page, rows: rows} else {...NO_TAIL, step: "open", rows: rows}
    val placed = {...withObject(st, o, {stage: "open", place: {first: b, tail: t}, write: "sent"}),
      holders: st.holders.union(Set(o)), pool: st.pool.exclude(opens.union(Set(b))),
      count: if (opens == Set()) st.count else st.count.set(t, 1)}
    all {
      tick, serving, handsOut, object(o).stage == "none",
      fresh.forall(v => v < o implies object(v).stage != "none"),
      b != t, opens.union(Set(b)).subseteq(st.pool),
      st' = if (t == NONE) placed else withTail(placed, t, joined)
    }
  }
  /// A fill loses its right to publish: by a cancel, a deadline, an INVALIDATE of its key or a loss of the authority.
  action end(o: int): bool = all {
    tick, serving, object(o).stage == "open",
    st' = settled(withObject(st, o, {...object(o), stage: "ended"}), object(o).place.tail)
  }
  /// The owner forgets a fill that published nothing. A write of it with no terminal can still land.
  pure def gone(s: State, o: int): State = {
    val x = s.objects.get(o)
    {...withObject(s, o, {stage: "gone", place: NO_PLACE, write: "none"}), holders: s.holders.exclude(Set(o)),
      late: if (x.write == "sent") s.late.union(Set({unit: x.place.first, page: firstPage(o)})) else s.late}
  }
  /// The first page of an ended fill comes back behind its own write's terminal, whatever its tail page does.
  action giveBack(o: int): bool = {
    val quiet = object(o).write != "sent"
    all {tick, serving, object(o).stage == "ended", quiet, st' = back(gone(st, o), object(o).place.first)}
  }
  pure def sentWith(x: Tail, rows: Set[int]): Tail =
    {step: "sent", rows: rows, sent: rows, sends: x.sends + 1, waits: 0}
  /// The one write of a tail page. The rows of ended fills go out with it or stay out.
  action send(t: int, dead: bool): bool = {
    val live = fillsOf(st, t)
    val rows = if (dead) tailAt(t).rows else live
    all {
      tick, serving, not(TURNS), tailAt(t).step == "open", rows != Set(), dead implies live != tailAt(t).rows,
      st' = withTail(st, t, sentWith(tailAt(t), rows))
    }
  }
  /// The end of a turn of the owner. Each open page leaves with the rows of its owners, but for a page that waited for
  /// no turn yet while the device is busy, with the owner's writes or with other commands.
  action turnEnds(busy: bool): bool = {
    val ready = UNITS.filter(t => tailAt(t).step == "open" and fillsOf(st, t) != Set())
    val stay = ready.filter(t => busy and tailAt(t).waits == 0)
    all {
      tick, serving, TURNS, ready != Set(),
      st' = noted({...st, tails: UNITS.mapBy(t =>
          if (stay.contains(t)) {...tailAt(t), waits: 1}
          else if (ready.contains(t)) sentWith(tailAt(t), fillsOf(st, t))
          else tailAt(t))},
        "wait", stay.forall(t => busy and tailAt(t).waits == 0))
    }
  }
  /// An open page with no fill left goes back unsent.
  action drop(t: int): bool = all {
    tick, serving, tailAt(t).step == "open", fillsOf(st, t) == Set(), st' = less(st, t)
  }
  /// The terminal of a first page's write. Behind a bad end the unit is held for the attach, since the write can still
  /// land.
  action endFirst(o: int, well: bool): bool = {
    val b = object(o).place.first
    val done = {...withObject(st, o, {...object(o), write: "done"}), pages: st.pages.set(b, firstPage(o))}
    val bad = {...gone(st, o), failed: st.failed.union(Set(b)), spoiled: st.spoiled.union(Set(b))}
    all {tick, serving, object(o).write == "sent", st' = if (well) done else settled(bad, object(o).place.tail)}
  }
  /// The terminal of a tail page's write. A bad end ends each owner of the page, and the page and their first pages are
  /// held for the attach.
  action endTail(t: int, well: bool): bool = {
    val page = tailPage(tailAt(t).sent)
    val owners = fillsOf(st, t)
    val held = Set(t).union(owners.map(o => object(o).place.first))
    val done = {...withTail(st, t, {...tailAt(t), step: "done"}), pages: st.pages.set(t, page)}
    val bad = {...withTail(st, t, NO_TAIL), count: st.count.set(t, 0), failed: st.failed.union(held),
      spoiled: st.spoiled.union(Set(t)).union(owners.map(o => object(o).place.first)), doomed: st.doomed.union(owners),
      objects: OBJECTS.mapBy(o => if (owners.contains(o)) {...object(o), stage: "ended"} else object(o)),
      late: st.late.union(Set({unit: t, page: page}))}
    all {tick, serving, tailAt(t).step == "sent", st' = if (well) settled(done, t) else back(bad, t)}
  }
  /// A write lands behind its bad end or its owner's end, whole or in part.
  action land(w: Late, whole: bool): bool = all {
    tick, serving or st.phase == "down",
    st' = {...st, late: st.late.exclude(Set(w)), pages: st.pages.set(w.unit, if (whole) w.page else TORN)}
  }
  /// The entry and its INSERT, behind the success of both writes and while the fill has its right. Where an earlier
  /// version of the key is installed, one REPLACE takes it out in the same block. That version keeps its units and its
  /// part of its page's count, and the new one counts on the page of its own row.
  action publish(o: int): bool = {
    val t = object(o).place.tail
    val first = object(o).write == "done"
    val row = if (t == NONE) true else tailAt(t).step == "done"
    val stands = object(o).stage == "open"
    val both = object(o).write == "done"
      and (t == NONE or (tailAt(t).step == "done" and tailAt(t).sent.contains(o)))
    val old = st.index.filter(v => supersedes(o, v))
    val counted = if (t == NONE) st.count else st.count.setBy(t, n => n + 1)
    val listed = {...withObject(st, o, {...object(o), stage: "published", write: "none"}),
      index: st.index.exclude(old).union(Set(o)), count: counted,
      log: st.log.append({insert: o, remove: old.fold(NONE, (a, b) => larger(a, b))}),
      marked: if (both) st.marked.union(Set(o)) else st.marked}
    all {
      tick, serving, opened, stands, first, row, st.index.forall(v => not(supersedes(v, o))),
      st' = settled(noted(listed, "dead", object(o).stage == "open"), t)
    }
  }

  /// The place behind the block that inserts `o`, and the one behind the block by which this tenure removed it, or 0.
  def insertEnd(o: int): int =
    st.log.indices().filter(i => st.log[i].insert == o).fold(NONE, (a, b) => larger(a, b)) + 1
  def removalEnd(o: int): int = st.log.indices().filter(i =>
    i >= st.starts.get(st.tenure) and st.log[i].remove == o).fold(NONE, (a, b) => larger(a, b)) + 1
  /// An object leaves the index with a removal in the tenure's open log: an eviction, an INVALIDATE, an expiry or a
  /// read that failed twice. An object that this start lost with its tail page can get a removal as well.
  action evict(o: int): bool = {
    val gone = Set(o)
    val index = st.index.exclude(gone)
    all {
      tick, serving, opened, st.index.contains(o) or (st.lost.contains(o) and st.holders.contains(o)),
      removalEnd(o) == 0,
      st' = noted({...st, index: index, log: st.log.append({insert: NONE, remove: o})}, "others",
        st.index.exclude(Set(o)) == index)
    }
  }
  /// An INVALIDATE of the key is acknowledged: its mark covers each version up to the newest one. No version is
  /// installed and no fill of the key has its right by then.
  action cover: bool = {
    val versions = VERSIONS.filter(o => object(o).stage != "none")
    val newest = versions.fold(0, (a, b) => larger(a, b))
    all {
      tick, serving, AGAIN, newest > st.mark,
      versions.forall(o => not(st.index.contains(o)) and object(o).stage != "open"),
      st' = {...st, mark: newest}
    }
  }
  /// A hit reads the first page and the tail page of an entry at any step until its answer.
  action ask(o: int): bool = all {
    tick, serving, st.index.contains(o), not(st.hits.contains(o)), st.hits.size() < HITS,
    st' = {...st, hits: st.hits.union(Set(o))}
  }
  action answered(o: int): bool = all {
    tick, serving, st.hits.contains(o), st' = {...st, hits: st.hits.exclude(Set(o))}
  }
  action flush = all {tick, serving, st.flushed < st.log.length(), st' = {...st, flushed: st.flushed + 1}}
  /// An object that left the index gives up its first page and its part of the tail page once the certified end stands
  /// above its removal's block, or once the record's checkpoint has no row for it and a replay starts behind its
  /// INSERT, and once no hit reads it. The tail page goes back with the last of its counted owners, each of which
  /// waited for itself, or with the pass where one was omitted.
  action reuse(o: int): bool = {
    val end = removalEnd(o)
    val certified = end > 0 and end <= certain
    val dropped = not(st.record.rows.contains(o)) and insertEnd(o) <= st.record.cut
    val unread = not(st.hits.contains(o))
    all {
      tick, serving, st.holders.contains(o), not(st.index.contains(o)), object(o).stage == "published",
      certified or dropped, unread, st' = leave(st, o)
    }
  }
  /// The pass over the bytes behind that Publish, one unit a step: the bit falls, and a page at a count of 0 returns.
  action sweep(t: int): bool = {
    val behind = republished(st)
    val swept = {...st, bits: st.bits.exclude(Set(t))}
    all {tick, serving, st.bits.contains(t), behind, st' = if (st.count.get(t) == 0) back(swept, t) else swept}
  }
  /// One store write is under way at a time. Its answer can stay out, and `cease` then says whether the store took it.
  action storeWrite(r: Record): bool = all {
    tick, serving, st.asked == NO_RECORD, r != st.record, st' = {...st, asked: r}
  }
  /// The certified end rises to the flushed end of the journal, where that passes a removal.
  action askEnd = all {
    opened, st.log.indices().exists(i => i >= certain and i < st.flushed and st.log[i].remove != NONE),
    storeWrite({...st.record, ends: st.record.ends.set(st.tenure, st.flushed)})
  }
  /// The ends of the record's suffixes, each at least where this tenure's start ended its read of that suffix.
  def raised: int -> int = OWNERS.mapBy(s =>
    if (st.record.suffixes.contains(s)) larger(st.record.ends.get(s), st.loads.get(s)) else st.record.ends.get(s))
  /// The opening of the tenure's log, in two store writes at any later step or never: the raised ends, and then the
  /// tenure's own suffix.
  action openLog = {
    val named = {...st.record, suffixes: st.record.suffixes.union(Set(st.tenure)),
      ends: st.record.ends.set(st.tenure, st.starts.get(st.tenure))}
    val write = if (raised == st.record.ends) named else {...st.record, ends: raised}
    all {not(opened), storeWrite(write)}
  }
  /// A Publish names the index's objects as the rows of this tenure's checkpoint, and a load replays from the journal's
  /// end at the Publish. A Publish over a cut that lies below the end of another tenure's suffix keeps that suffix with
  /// its raised end.
  action askPublish(kept: Set[int]): bool = {
    val end = st.log.length()
    val cut = larger(st.record.cut, kept.map(s => st.starts.get(s)).fold(end, (a, b) => if (a < b) a else b))
    storeWrite({by: st.tenure, rows: st.index, cut: cut, suffixes: kept.union(Set(st.tenure)),
      ends: OWNERS.mapBy(s => if (kept.contains(s)) raised.get(s) else if (s != st.tenure) 0
        else if (kept == Set() or not(opened)) end else st.record.ends.get(s))})
  }
  /// No load reads a block below the record's cut, so such a block is blank once no object waits for it.
  pure def trimmed(s: State): State =
    {...s, log: range(0, s.log.length()).foldl(List(), (l, i) => {
      val b = s.log[i]
      l.append(if (i < s.record.cut and not(s.holders.exclude(s.index).contains(b.remove))) NO_BLOCK else b)})}
  action answer = all {
    tick, serving, st.asked != NO_RECORD,
    st' = {
      val r = st.asked
      trimmed({...st, record: r, asked: NO_RECORD, holed: st.holed and r.by != st.tenure,
        loads: if (r.suffixes.contains(st.tenure)) NOWHERE else st.loads})
    }
  }

  /// The writes that the owner sent and that have no terminal yet.
  def pending: Set[Late] =
    OBJECTS.filter(o => object(o).write == "sent").map(o => {unit: object(o).place.first, page: firstPage(o)})
      .union(UNITS.filter(t => tailAt(t).step == "sent").map(t => {unit: t, page: tailPage(tailAt(t).sent)}))
  /// The owner's memory is lost, an open tail page with it. A write it sent can land until `cease`, which stands for a
  /// power cut and for the fence of the ended owner's writes alike.
  action crash = all {
    tick, serving,
    st' = {...st, phase: "down", late: st.late.union(pending), tails: UNITS.mapBy(_ => NO_TAIL), holders: Set(),
      index: Set(), hits: Set(), failed: Set(), lost: Set(), spoiled: Set(), doomed: Set(), loads: NOWHERE,
      pool: Set(), count: NO_COUNT, bits: Set(), omitted: Set(), holed: false,
      objects: OBJECTS.mapBy(o => if (Set("open", "ended").contains(object(o).stage))
        {stage: "gone", place: NO_PLACE, write: "none"} else object(o))}
  }
  /// The tenure whose suffix holds block `i`, and whether a load of the record `r` reads that block. A suffix that a
  /// later tenure's follows in the record is closed: no load reads it at or above its certified end.
  def suffixOf(i: int): int =
    OWNERS.filter(s => s <= st.tenure and i >= st.starts.get(s)).fold(0, (a, b) => larger(a, b))
  pure def shut(r: Record, s: int): bool = r.suffixes.exists(v => v > s)
  def reads(r: Record, i: int): bool = {
    val s = suffixOf(i)
    i >= r.cut and r.suffixes.contains(s) and (shut(r, s) implies i < r.ends.get(s))
  }
  /// Every record that a later load can find: the one of the last answer, and the write whose answer is out.
  def records: Set[Record] = if (st.asked == NO_RECORD) Set(st.record) else Set(st.record, st.asked)
  /// Whether the record `r` gives `o` a row or an INSERT.
  def rowed(r: Record, o: int): bool =
    r.rows.contains(o) or st.log.indices().exists(i => st.log[i].insert == o and reads(r, i))
  /// Whether some later load can install `o`: a record that such a load can find gives it a row or an INSERT, and no
  /// removal of it lies below the certified end of its suffix. A removal at or above that end can be lost with a power
  /// cut or be read as damaged.
  def nameable(o: int): bool = records.exists(r => rowed(r, o) and not(st.log.indices().exists(i =>
    st.log[i].remove == o and reads(r, i) and i < r.ends.get(suffixOf(i)))))
  /// No write of the ended owner lands any more. The blocks below `landed` are on the drive, and `taken` says that the
  /// store took the write without an answer.
  action cease(landed: int, taken: bool): bool = {
    val record = if (taken) st.asked else st.record
    val end = larger(landed, record.cut)
    all {
      tick, st.phase == "down", taken implies st.asked != NO_RECORD,
      st' = trimmed({...st, phase: "ceased", late: Set(), flushed: end, record: record, asked: NO_RECORD,
        log: range(0, end).foldl(List(), (l, i) => l.append(if (i < landed) st.log[i] else NO_BLOCK))})
    }
  }
  def endOf(s: int): int = if (s >= st.tenure) st.log.length() else st.starts.get(s + 1)
  /// Where a load can end its read of the suffix of tenure `s`: at the certified end of a closed one. In another it
  /// takes a damaged block at or above the certified end for the tail, and it refuses damage below that end, which
  /// changes nothing.
  def tailsOf(s: int): Set[int] = {
    val floor = larger(st.record.ends.get(s), st.record.cut)
    if (s > st.tenure or not(st.record.suffixes.contains(s))) Set(0)
    else if (shut(st.record, s)) Set(floor)
    else floor.to(larger(floor, endOf(s)))
  }
  /// Whether an acknowledged INVALIDATE covers `o`.
  def covered(o: int): bool = VERSIONS.contains(o) and o <= st.mark
  /// Whether two entries claim one unit in a way that no two owners of a tail page do.
  pure def clash(a: Place, b: Place): bool = a.first == b.first or a.first == b.tail or a.tail == b.first
  /// What a load names: the rows it reads and the INSERTs ahead of each suffix's tail, without the objects that a
  /// block it reads removes, and without an object whose place a later tenure's INSERT holds.
  def loaded(damaged: Set[int], ends: int -> int): Set[int] = {
    val blocks = st.log.indices().filter(i => reads(st.record, i) and i < ends.get(suffixOf(i)))
    val removed = blocks.map(i => st.log[i].remove)
    val found = st.record.rows.exclude(damaged).union(blocks.map(i => st.log[i].insert)).exclude(Set(NONE))
    val live = found.exclude(removed)
    val level = OBJECTS.mapBy(o =>
      blocks.filter(i => st.log[i].insert == o).map(i => suffixOf(i)).fold(0, (a, b) => larger(a, b)))
    live.filter(o => live.forall(v =>
      v == o or level.get(v) <= level.get(o) or not(clash(object(v).place, object(o).place))))
  }
  /// A start loads what the shard record names. The checkpoint's units with the rows of `damaged` fail their read, and
  /// the start does not know whom they name, so no count of a page holds these owners. It ends the first two tenures'
  /// suffixes at `one` and `two`, and cannot read the tail pages of `unread` or reads them damaged. A
  /// later start can read all of it whole. A lost page takes its owners out of the index. The start omits each version
  /// of the key that a later entry supersedes or that an acknowledged INVALIDATE covers, and the entries of `omitted`
  /// for a reason of its own. Each of them keeps its units until the rule on units lets them go. The start serves ahead
  /// of every store write of its own.
  action recover(damaged: Set[int], one: int, two: int, unread: Set[int], omitted: Set[int]): bool = {
    val ends = Map(1 -> one, 2 -> two, 3 -> 0)
    val found = loaded(damaged, ends)
    val old = found.filter(o => found.exists(v => supersedes(v, o)))
    val barred = found.filter(o => covered(o))
    val listed = found.exclude(old.union(barred))
    val lost = listed.filter(o => unread.contains(object(o).place.tail))
    val index = listed.exclude(lost).exclude(omitted)
    val later = st.tenure + 1
    val more = later < TENURES
    all {
      tick, st.phase == "ceased", unread.forall(t => listed.exists(o => object(o).place.tail == t)),
      omitted.subseteq(listed.exclude(lost)),
      index.forall(o => index.forall(v => v == o or not(clash(object(v).place, object(o).place)))),
      st' = noted(tabled({...st, phase: "serving", tenure: later,
        objects: OBJECTS.mapBy(o => if (found.contains(o)) {...object(o), stage: "published"}
          else if (object(o).stage == "none") object(o) else {...object(o), stage: "gone"}),
        starts: st.starts.set(later, st.log.length()), loads: if (more) ends else NOWHERE,
        holed: more and damaged != Set()}, found, index, lost),
        "loss", listed.forall(o =>
          if (unread.contains(object(o).place.tail)) lost.contains(o) and not(index.contains(o))
          else index.contains(o) != omitted.contains(o) and not(lost.contains(o))))
    }
  }

  def unbroken(rule: str): bool = not(st.broken.contains(rule))
  def page(u: int): Page = st.pages.get(u)
  /// The live entries, and the objects of each row and INSERT that a later load can find.
  def listed: Set[int] = st.index.union(OBJECTS.filter(o => records.exists(r => rowed(r, o))))
  def nameables: Set[int] = OBJECTS.filter(o => nameable(o))
  /// The units that an unpublished fill has for its first page or that a write can still reach, and the units that are
  /// the tail page of such a fill or that are open or being written.
  def firstsInHand: Set[int] = OBJECTS.filter(o => Set("open", "ended").contains(object(o).stage))
    .map(o => object(o).place.first).union(st.late.map(w => w.unit))
  def tailsInHand: Set[int] = UNITS.filter(t => Set("open", "sent").contains(tailAt(t).step)
    or OBJECTS.exists(o => object(o).stage == "open" and object(o).place.tail == t))
  /// Whether neither unit of `o` is in another hand. A fill shares its tail page with the owners that have a row in it.
  def clear(o: int): bool = and {
    units(o).intersect(firstsInHand) == Set(),
    not(tailsInHand.contains(object(o).place.first)),
    tailsInHand.contains(object(o).place.tail) implies tailAt(object(o).place.tail).rows.contains(o),
  }
  /// The rows that stand on the tail page of `o`. An object with no row has none to compare.
  def rowsAt(o: int): Set[int] = if (object(o).place.tail == NONE) Set(o) else page(object(o).place.tail).rows
  /// Whether the units of `o` hold its first page and its row.
  def own(o: int): bool = page(object(o).place.first).first == o and rowsAt(o).contains(o)
  /// Whether a hit on `o` hands out what stands on its two units: the header of the first page and the row each name
  /// the object that the index asked for.
  def served(o: int): bool = {
    val first = page(object(o).place.first)
    val headed = first.first == o
    val worded = rowsAt(o).contains(o)
    headed and worded
  }
  /// The units that a holder still has. An ended fill has no part in its tail page, and an omitted owner has one until
  /// the bit falls.
  def heldBy(o: int): Set[int] =
    if (object(o).stage == "ended" or (st.omitted.contains(o) and not(st.bits.contains(object(o).place.tail))))
      Set(object(o).place.first)
    else units(o)
  /// The units that no pool can have: the ones of the holders, the tail pages in the writer's hold and the failed ones.
  def kept: Set[int] = st.holders.map(o => heldBy(o)).flatten()
    .union(UNITS.filter(t => Set("open", "sent", "done").contains(tailAt(t).step))).union(st.failed)

  /// No unit in a hand lies under an object that a later load can name, a tail page under none of its earlier owners.
  val HandedOutIsUnnamed = nameables.forall(o => clear(o))
  /// No unit comes back that is in the pool, and none in the pool is held.
  val PoolIsFree = unbroken("twice") and st.pool.intersect(kept) == Set()
  /// No start serves a version of the key that an acknowledged INVALIDATE covers.
  val CoveredIsNotServed = st.index.forall(o => not(covered(o)))
  /// Every hit, one under way on an object that left the index among them, hands out its own object's bytes alone.
  val HitServesItsOwnBytes = st.index.union(st.hits).forall(o => served(o) implies own(o))
  /// Every listed object is one whose first page and whose tail page were both written with success.
  val ListedIsWritten = listed.subseteq(st.marked)
  /// A fill that lost its right publishes nothing.
  val EndedFillIsUnlisted = unbroken("dead")
  /// A tail page whose write ended badly lists none of its owners, and nobody has it or their first pages in this
  /// attach.
  val FailedPageIsKept = and {
    st.doomed.intersect(listed) == Set(),
    OBJECTS.forall(o => (object(o).stage == "open" or st.index.contains(o)) implies
      units(o).intersect(st.spoiled) == Set()),
  }
  /// A unit with a write still to land is held by the objects of that write alone.
  val UnitWaitsForItsWrites = pending.union(st.late).forall(w =>
    st.holders.filter(o => heldBy(o).contains(w.unit)).forall(o => w.page.first == o or w.page.rows.contains(o)))
  /// A tail page has one write in its life, and its rows are the ones that this write carried.
  val TailIsWrittenOnce = UNITS.forall(t => {
    val x = tailAt(t)
    if (Set("none", "open").contains(x.step)) x.sends == 0 else x.sends == 1 and x.rows == x.sent
  })
  /// A start reports each owner of a tail page that it cannot read, takes it out of the index and takes out no other.
  val LostPageLosesItsOwnersAlone = unbroken("loss")
  /// While a later load can still name a lost owner, neither the lost page nor that owner's first page is in a hand.
  val LostPageIsHeld = st.lost.filter(o => nameable(o)).forall(o => clear(o))
  /// An object that leaves takes no other one out of the index, and every object that is listed, under a hit or within
  /// reach of a later load has its first page and its row on the drive.
  val OtherOwnersStand = unbroken("others") and st.index.union(st.hits).union(nameables).forall(o => own(o))
  /// A page stays open behind the end of one turn at most, and only while the device is busy.
  val PageWaitsOneTurnAtMost = unbroken("wait")
  val safety = HandedOutIsUnnamed and HitServesItsOwnBytes and ListedIsWritten and EndedFillIsUnlisted
    and FailedPageIsKept and UnitWaitsForItsWrites and TailIsWrittenOnce and LostPageLosesItsOwnersAlone
    and LostPageIsHeld and OtherOwnersStand and PageWaitsOneTurnAtMost and PoolIsFree and CoveredIsNotServed

  action step = any {
    nondet o = fresh.oneOf()
    nondet b = firstUnits.oneOf()
    nondet t = tailUnits.union(if (AGAIN) Set(NONE) else Set()).oneOf()
    begin(o, b, t),
    nondet o = fresh.oneOf()
    nondet well = Set(true, false).oneOf()
    any { end(o), giveBack(o), publish(o), endFirst(o, well) },
    nondet t = tailUnits.oneOf()
    nondet is = Set(true, false).oneOf()
    any { send(t, is), drop(t), endTail(t, is), sweep(t) },
    nondet busy = Set(true, false).oneOf()
    turnEnds(busy),
    nondet w = st.late.oneOf()
    nondet whole = Set(true, false).oneOf()
    land(w, whole),
    nondet o = OBJECTS.oneOf()
    any { evict(o), reuse(o), ask(o), answered(o) },
    nondet kept = st.record.suffixes.exclude(Set(st.tenure)).powerset().oneOf()
    askPublish(kept),
    nondet landed = st.flushed.to(st.log.length()).oneOf()
    nondet taken = Set(true, false).oneOf()
    cease(landed, taken),
    all {
      st.phase == "ceased",
      nondet damaged = st.record.rows.powerset().oneOf()
      nondet one = tailsOf(1).oneOf()
      nondet two = tailsOf(2).oneOf()
      nondet unread = nameables.map(o => object(o).place.tail).powerset().oneOf()
      nondet omitted = nameables.powerset().oneOf()
      recover(damaged, one, two, unread, omitted),
    },
    flush, askEnd, openLog, answer, crash, cover,
  }

  /// Where turns end and each write has its terminal, a fill is published or ends, also with no other fill behind it
  /// and on a device that stays busy.
  temporal progress = and {
    weakFair(any { turnEnds(true), turnEnds(false) }, (st, turn)),
    fresh.forall(o => weakFair(any { endFirst(o, true), endFirst(o, false) }, (st, turn))),
    tailUnits.forall(t => weakFair(any { endTail(t, true), endTail(t, false) }, (st, turn))),
    fresh.forall(o => weakFair(publish(o), (st, turn))),
  } implies always(fresh.forall(o => object(o).stage == "open" implies eventually(object(o).stage != "open")))
}
