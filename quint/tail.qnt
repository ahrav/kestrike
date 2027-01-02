/// One tail page with several owners. An object lies on a first page of its own, which names it in its header, and on a
/// row of a tail page that it shares with the other fills of that page. The row holds the end of its body and names it
/// as well. The tail page takes rows while it is open, over any number of turns, and leaves in one write. The rule on
/// units is the one of `payload.qnt`, asked for each owner by itself.
///
/// The owner keeps one byte for each unit. Its count holds the installed owners of a tail page and the writer's hold,
/// and its bit says that this start omitted an owner of the page. A page comes back at a count of 0 with no bit.
///
/// A drive on which a page waits for its fills publishes in two steps (`AHEAD`). A fill is answered behind the success
/// of its first page: its entry is visible and its row is in memory. Its INSERT joins the journal behind the success of
/// the tail page. On the other drives both are one step behind both writes.
///
/// The instance is a drive of four units, of five with a third owner, or of three more that are free. At the start the
/// first objects share the tail page on unit 0 and have their first pages on the units from 2 on, and unit 1 is free.
/// Its steps:
/// - a fill takes a unit for its first page, sends that page and joins an open tail page or opens one (`begin`); it can
///   lose its right to publish at any step (`end`), and its first page then comes back behind its own write's terminal
///   (`giveBack`);
/// - the tail page leaves, with the rows of ended fills or without them (`send`), or it goes back unsent (`drop`);
/// - the terminals (`endFirst`, `endTail`), a landing behind a bad end or behind the owner's end (`land`) and the
///   publication (`publish`), a REPLACE where an earlier version of the key is installed;
/// - the answer ahead of the tail page with the REMOVE of an earlier version (`acknowledge`), and the INSERT behind
///   that page (`insert`);
/// - the mover copies the row of a live owner to another tail page (`copy`); behind the end of that page it queues the
///   moving record (`queueMove`, `repeatMove`), and the old page counts the owner on until `release`;
/// - an object leaves the index with a removal in the journal (`evict`), the journal's flush (`flush`), the return of
///   the units (`reuse`) and the pass that returns the pages of omitted owners (`sweep`);
/// - an INVALIDATE of the key with several versions is acknowledged (`cover`);
/// - a store write that raises the certified end (`askEnd`), opens the tenure's log (`openLog`) or is a Publish
///   (`askPublish`), and its answer (`answer`);
/// - the owner's end at any point (`crash`), the end of its writes (`cease`), a planned stop (`close`) and the next
///   start (`recover`).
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
  /// The objects that share the tail page at the start, one to three.
  const SHARED: int
  /// The free units beside unit 1 at the start, none to three: two for first pages, and the third one for a tail page.
  const SPARE: int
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
  /// Whether a fill is answered behind its first page, ahead of its tail page.
  const AHEAD: bool
  /// The most moves of one object's row in a tenure.
  const MOVES: int
  /// Whether a moving record can stand twice in the journal.
  const TWICE: bool

  type Place = {first: int, tail: int}
  /// `stage` is "none", "open", "ended" for a fill that lost its right to publish and still holds its first page,
  /// "answered" for one whose INSERT waits for its tail page, "dropped" for one that left ahead of its INSERT and still
  /// holds its first page, "published" and "gone". `write` is the first page's write: "none", "sent" or "done". A tail
  /// page finds its fills by their `slot`. `to` is the tail page that gets a copy of the row, and `from` the one that
  /// the object left and that still counts it, or NONE. The moving record stands ahead of the place `since` of the
  /// journal, and `moves` counts the moves of this tenure.
  type Object = {stage: str, place: Place, write: str, slot: int, to: int, from: int, since: int, moves: int}
  /// A tail page in the owner's memory: its `step` is "none", "open", "sent", "done" behind its write's success, or
  /// "settled" once the writer's hold ended. `rows` are the objects that joined it, `sent` the rows that its write
  /// carried, and `sends` counts its writes.
  type Tail = {step: str, rows: Set[int], sent: Set[int], sends: int}
  /// What stands on a unit: the first page of the object `first`, or the rows of a tail page. A torn page has neither.
  type Page = {first: int, rows: Set[int]}
  /// A write that can land behind its bad end or behind its owner's end.
  type Late = {unit: int, page: Page}
  /// The moving record of an object: the tail page that it leaves and the new one. The object's number stands for the
  /// key and the allocation.
  type Move = {object: int, from: int, to: int}
  /// A read of an object, which took the tail page from the entry at its start.
  type Hit = {object: int, tail: int}
  /// A journal block: the object it inserts with its tail page `at`, the one it removes and the one it moves.
  type Block = {insert: int, at: int, remove: int, move: Move}
  /// The shard record: the tenure `by` whose checkpoint it names, that checkpoint's rows and the tail page of each, the
  /// place in the journal from which a load replays, the tenures whose suffixes it names, and each suffix's certified
  /// end.
  type Record = {by: int, rows: Set[int], tails: int -> int, cut: int, suffixes: Set[int], ends: int -> int}
  /// `phase` is "serving", "down" while the ended owner's writes can land, and "ceased" behind them. `pool` are the
  /// free units, and `count` and `bits` the units' bytes. `holders` are the objects that hold their units, `omitted`
  /// the ones that this start omitted, `failed` the units held for the attach, and `hits` the objects under a read. An
  /// acknowledged INVALIDATE covers the versions of the key up to `mark`. `due` are the fills whose tail page has
  /// landed and that have no INSERT yet. `log` is the journal, `starts` the place where each tenure's suffix begins,
  /// and the blocks below `flushed` are on the drive.
  ///
  /// `record` is the shard record of the last answer, and `asked` a store write without its answer. `loads` is
  /// the end of this start's read of each earlier suffix, until the record names the tenure's own suffix. `holed` says
  /// that this start left out a row of the checkpoint that the record still names. `lost` are the objects that this
  /// start reports as lost with their tail pages.
  ///
  /// Ghosts: `marked` are the objects whose two writes both ended with success, `spoiled` the units of this attach's
  /// bad ends, `doomed` the owners of its failed pages, `replaced` the recorded versions that a later one took out and
  /// whose queued removal no cut took, and `broken` the rules that a step broke.
  type State = {
    phase: str, tenure: int, objects: int -> Object, tails: int -> Tail, holders: Set[int], index: Set[int],
    pool: Set[int], count: int -> int, bits: Set[int], omitted: Set[int], mark: int,
    due: Set[int], replaced: Set[int], failed: Set[int], late: Set[Late], hits: Set[Hit],
    log: List[Block], starts: int -> int, flushed: int,
    record: Record, asked: Record, loads: int -> int, holed: bool, lost: Set[int], marked: Set[int],
    spoiled: Set[int], doomed: Set[int], broken: Set[str], pages: int -> Page
  }
  var st: State
  var turn: int

  pure val UNITS = 0.to(SHARED + 1 + SPARE)
  pure val LAID = 1.to(SHARED)
  pure val OBJECTS = 1.to(SHARED + FILLS)
  pure val OWNERS = Set(1, 2, 3)
  pure val NONE = -1
  pure val NOWHERE = OWNERS.mapBy(_ => 0)
  pure val NO_COUNT = UNITS.mapBy(_ => 0)
  pure val NO_PLACE: Place = {first: NONE, tail: NONE}
  pure val NO_TAIL: Tail = {step: "none", rows: Set(), sent: Set(), sends: 0}
  /// The stages of a fill that waits for its tail page.
  pure val WAITING = Set("open", "answered")
  pure val TORN: Page = {first: NONE, rows: Set()}
  pure val NO_MOVE: Move = {object: NONE, from: NONE, to: NONE}
  pure val NO_BLOCK: Block = {insert: NONE, at: NONE, remove: NONE, move: NO_MOVE}
  pure val NO_ROWS = OBJECTS.mapBy(_ => NONE)
  pure val NO_RECORD: Record = {by: NONE, rows: Set(), tails: NO_ROWS, cut: 0, suffixes: Set(), ends: NOWHERE}
  pure def larger(a: int, b: int): int = if (a > b) a else b
  pure def firstPage(o: int): Page = {first: o, rows: Set()}
  pure def tailPage(rows: Set[int]): Page = {first: NONE, rows: rows}
  pure def unitsOf(p: Place): Set[int] = Set(p.first, p.tail).exclude(Set(NONE))

  pure val fresh = (SHARED + 1).to(SHARED + FILLS)
  pure val tailUnits = if (MIXED) UNITS else Set(0, 1, SHARED + 4).intersect(UNITS)
  pure val firstUnits = if (MIXED) UNITS else UNITS.exclude(tailUnits)
  /// The objects that are versions of the one key, a larger number a later one.
  pure val VERSIONS = Set(1).union(if (AGAIN) fresh else Set()).union(if (NAMED == "both") Set(2) else Set())
  pure def supersedes(v: int, o: int): bool = VERSIONS.contains(v) and VERSIONS.contains(o) and v > o
  def object(o: int): Object = st.objects.get(o)
  def tailAt(t: int): Tail = st.tails.get(t)
  def installed: Set[int] = st.index
  def now: int = st.tenure
  def current: Record = st.record
  def logged: Set[int] = st.log.indices()
  def logEnd: int = st.log.length()
  def blockAt(i: int): Block = st.log[i]
  def appended(b: Block): List[Block] = st.log.append(b)
  def units(o: int): Set[int] = unitsOf(object(o).place)
  /// An owner that takes steps. The last tenure's start is the last step of a run.
  def serving: bool = st.phase == "serving" and now < TENURES
  pure def withObject(s: State, o: int, x: Object): State = {...s, objects: s.objects.set(o, x)}
  pure def withTail(s: State, t: int, x: Tail): State = {...s, tails: s.tails.set(t, x)}
  /// Records that a step broke `rule` where `held` is false.
  pure def noted(s: State, rule: str, held: bool): State =
    if (held) s else {...s, broken: s.broken.union(Set(rule))}
  /// The fills of a tail page that can still publish or that wait for their INSERT.
  pure def fillsOf(s: State, t: int): Set[int] =
    OBJECTS.filter(o => WAITING.contains(s.objects.get(o).stage) and s.objects.get(o).place.tail == t)
  /// Those fills and the live owners of other pages whose rows the mover copied to the page.
  pure def membersOf(s: State, t: int): Set[int] =
    fillsOf(s, t).union(OBJECTS.filter(o => s.objects.get(o).to == t))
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
  /// The writer's hold ends once the page is written and each member of it is recorded there or left.
  pure def settled(s: State, t: int): State =
    if (t != NONE and membersOf(s, t) == Set() and s.tails.get(t).step == "done")
      less(withTail(s, t, {...s.tails.get(t), step: "settled"}), t)
    else s
  /// An answered fill leaves ahead of its INSERT, which is dropped for good. Nothing on the drive names it, so it gets
  /// no removal.
  pure def dropped(s: State, o: int): State =
    settled({...withObject(s, o, {...s.objects.get(o), stage: "dropped"}), index: s.index.exclude(Set(o)),
      due: s.due.exclude(Set(o))}, s.objects.get(o).place.tail)
  /// A recorded object leaves the index. A page that gets a copy of its row loses this member.
  pure def out(s: State, o: int): State =
    settled({...withObject(s, o, {...s.objects.get(o), to: NONE}), index: s.index.exclude(Set(o))}, s.objects.get(o).to)
  /// The version of `old` that the metadata names, or NONE.
  pure def recorded(s: State, old: Set[int]): int =
    old.filter(v => s.objects.get(v).stage != "answered").fold(NONE, (a, b) => larger(a, b))
  /// A later version takes the installed earlier one `old` out of the index.
  pure def over(s: State, old: Set[int]): State = old.fold(s, (r, v) =>
    if (r.objects.get(v).stage == "answered") dropped(r, v)
    else {...out(r, v), replaced: r.replaced.union(Set(v))})
  /// An object gives up its first page and its part of the counts of its tail pages. An omitted one is in no count.
  pure def leave(s: State, o: int): State = {
    val x = s.objects.get(o)
    val p = x.place
    val left = back({...withObject(s, o, {...x, stage: "gone", from: NONE, since: 0, moves: 0}),
      holders: s.holders.exclude(Set(o)), omitted: s.omitted.exclude(Set(o))}, p.first)
    val rest = if (p.tail == NONE or s.omitted.contains(o)) left else less(left, p.tail)
    if (x.from == NONE) rest else less(rest, x.from)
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
        if (rows == Set()) NO_TAIL else {step: "settled", rows: rows, sent: rows, sends: 1}})}
  }

  action tick = all {BOUND == 0 or turn < BOUND, turn' = if (BOUND == 0) 0 else turn + 1}
  action init = all {
    st' = {
      val both = NAMED == "both"
      val blocks = if (both) Set(2) else if (NAMED == "block") LAID else Set()
      val log = range(1, SHARED + 1).foldl(List(), (l, o) =>
        if (blocks.contains(o)) l.append({...NO_BLOCK, insert: o, at: if (both) 1 else 0}) else l)
      val omits = both or NAMED == "omitted"
      val index = if (omits) LAID.exclude(Set(1)) else LAID
      tabled({phase: "serving", tenure: 1,
        objects: OBJECTS.mapBy(o => if (LAID.contains(o))
            {stage: "published", place: {first: o + 1, tail: if (both) o - 1 else 0}, write: "none", slot: o,
             to: NONE, from: NONE, since: 0, moves: 0}
          else {stage: "none", place: NO_PLACE, write: "none", slot: o, to: NONE, from: NONE, since: 0, moves: 0}),
        tails: UNITS.mapBy(_ => NO_TAIL), holders: Set(), index: Set(), pool: Set(), count: NO_COUNT, bits: Set(),
        omitted: Set(), mark: 0, due: Set(), replaced: Set(), failed: Set(), late: Set(), hits: Set(), log: log,
        starts: NOWHERE, flushed: log.length(),
        record: {by: if (omits) 0 else 1, rows: LAID.exclude(blocks),
          tails: OBJECTS.mapBy(o => if (LAID.exclude(blocks).contains(o)) 0 else NONE), cut: 0, suffixes: Set(1),
          ends: NOWHERE.set(1, if (both) 1 else 0)},
        asked: NO_RECORD, loads: NOWHERE, holed: false, lost: Set(), marked: LAID, spoiled: Set(), doomed: Set(),
        broken: Set(),
        pages: UNITS.mapBy(u => if (u > SHARED + 1) TORN else if (u > 1) firstPage(u - 1)
          else if (both) tailPage(Set(u + 1))
          else if (u == 0) tailPage(LAID) else TORN)}, LAID, index, Set())
    },
    turn' = 0
  }

  /// The certified end of this tenure's suffix, by the last answer of the store.
  def certain: int = larger(current.ends.get(now), current.cut)
  /// Whether the shard record names this tenure's own suffix, which closes each earlier one at its certified end. The
  /// tenure's log takes blocks from then on.
  def opened: bool = current.suffixes.contains(now)
  /// Whether the tenure hands out units: behind its own suffix in the record, and behind a damaged row of the
  /// checkpoint only once its Publish has replaced that checkpoint.
  def handsOut: bool = opened and not(st.holed)
  def reading(o: int): bool = st.hits.exists(h => h.object == o)
  def unread(o: int): bool = not(reading(o))
  /// Whether a tail page whose write has not ended names the fill.
  def named(o: int): bool =
    UNITS.exists(t => Set("open", "sent").contains(tailAt(t).step) and tailAt(t).rows.contains(o))
  /// Whether the slot `n` is out of a new fill's reach: a fill has it, or a tail page that has not ended names it.
  def taken(n: int): bool = fresh.exists(o => object(o).slot == n and (st.holders.contains(o) or named(o)))

  /// Whether nothing was written to the unit. Two such free units of one kind differ in their numbers alone.
  def blank(u: int): bool = st.pages.get(u) == TORN and OBJECTS.forall(o => not(units(o).contains(u)))
  /// A fill takes a free unit, sends its first page there and joins a tail page: one that is open, or a free unit that
  /// it opens, whose count then holds the writer's hold. No row joins a page behind its send. Of the blank free units
  /// of one kind it takes the ones with the lowest numbers.
  action begin(o: int, b: int, t: int): bool = {
    val page = if (t == NONE) NO_TAIL else tailAt(t)
    val joins = page.step == "open"
    val opens = if (joins or t == NONE) Set() else Set(t)
    val rows = if (joins) page.rows.union(Set(o)) else Set(o)
    val joined = if (joins) {...page, rows: rows} else {...NO_TAIL, step: "open", rows: rows}
    val slot = fresh.filter(n => not(taken(n))).fold(o, (a, b) => if (a < b) a else b)
    val placed = {...withObject(st, o, {stage: "open", place: {first: b, tail: t}, write: "sent", slot: slot, to: NONE,
        from: NONE, since: 0, moves: 0}),
      holders: st.holders.union(Set(o)), pool: st.pool.exclude(opens.union(Set(b))),
      count: if (opens == Set()) st.count else st.count.set(t, 1)}
    all {
      tick, serving, handsOut, object(o).stage == "none",
      fresh.forall(v => v < o implies object(v).stage != "none"),
      b != t, opens.union(Set(b)).subseteq(st.pool),
      st.pool.filter(u => blank(u)).forall(u => and {
        blank(b) and firstUnits.contains(u) implies u >= b or u == t,
        opens.exists(p => blank(p)) and tailUnits.contains(u) implies u >= t or u == b,
      }),
      st' = if (t == NONE) placed else withTail(placed, t, joined)
    }
  }
  /// A fill loses its right to publish: by a cancel, a deadline, an INVALIDATE of its key or a loss of the authority.
  action end(o: int): bool = all {
    tick, serving, object(o).stage == "open",
    st' = settled({...withObject(st, o, {...object(o), stage: "ended"}), due: st.due.exclude(Set(o))},
      object(o).place.tail)
  }
  /// The owner forgets a fill that published nothing. A write of it with no terminal can still land.
  pure def gone(s: State, o: int): State = {
    val x = s.objects.get(o)
    {...withObject(s, o, {...x, stage: "gone", place: NO_PLACE, write: "none"}), holders: s.holders.exclude(Set(o)),
      due: s.due.exclude(Set(o)),
      late: if (x.write == "sent") s.late.union(Set({unit: x.place.first, page: firstPage(o)})) else s.late}
  }
  /// The first page of a fill that no INSERT names comes back behind its own write's terminal, whatever its tail page
  /// does, and once no hit reads it.
  action giveBack(o: int): bool = {
    val quiet = object(o).write != "sent"
    all {
      tick, serving, Set("ended", "dropped").contains(object(o).stage), quiet, unread(o),
      st' = back(gone(st, o), object(o).place.first)
    }
  }
  /// The one write of a tail page, which leaves full or by its own time. The rows of fills that left go out with it or
  /// stay out.
  action send(t: int, dead: bool): bool = {
    val live = membersOf(st, t)
    val rows = if (dead) tailAt(t).rows else live
    val leaves = tailAt(t).step == "open"
    all {
      tick, serving, leaves, rows != Set(), dead implies live != tailAt(t).rows,
      st' = withTail(st, t, {step: "sent", rows: rows, sent: rows, sends: tailAt(t).sends + 1})
    }
  }
  /// An open page with no member left goes back unsent.
  action drop(t: int): bool = all {
    tick, serving, tailAt(t).step == "open", membersOf(st, t) == Set(), st' = less(st, t)
  }
  /// The terminal of a first page's write. Behind a bad end the unit is held for the attach, since the write can still
  /// land.
  action endFirst(o: int, well: bool): bool = {
    val b = object(o).place.first
    val done = {...withObject(st, o, {...object(o), write: "done"}), pages: st.pages.set(b, firstPage(o))}
    val bad = {...gone(st, o), failed: st.failed.union(Set(b)), spoiled: st.spoiled.union(Set(b))}
    all {tick, serving, object(o).write == "sent", st' = if (well) done else settled(bad, object(o).place.tail)}
  }
  /// The terminal of a tail page's write. Behind its success the INSERT of each fill is due whose slot the page names.
  /// A bad end takes each fill of the page out of the index and publishes none, and the page and their first pages are
  /// held for the attach. An owner whose row the mover copied there stays at its old place.
  action endTail(t: int, well: bool): bool = {
    val page = tailPage(tailAt(t).sent)
    val owners = fillsOf(st, t)
    val held = Set(t).union(owners.map(o => object(o).place.first))
    val owed = st.holders.filter(o => WAITING.contains(object(o).stage)
      and tailAt(t).sent.exists(v => object(v).slot == object(o).slot))
    val done = {...withTail(st, t, {...tailAt(t), step: "done"}), pages: st.pages.set(t, page), due: st.due.union(owed)}
    val bad = {...withTail(st, t, NO_TAIL), index: installed.exclude(owners),
      count: st.count.set(t, 0), failed: st.failed.union(held),
      spoiled: st.spoiled.union(Set(t)).union(owners.map(o => object(o).place.first)), doomed: st.doomed.union(owners),
      objects: OBJECTS.mapBy(o => if (owners.contains(o)) {...object(o), stage: "ended"}
        else if (object(o).to == t) {...object(o), to: NONE} else object(o)),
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
    val old = installed.filter(v => supersedes(o, v))
    val rest = over(st, old)
    val counted = if (t == NONE) rest.count else rest.count.setBy(t, n => n + 1)
    val listed = {...withObject(rest, o, {...object(o), stage: "published", write: "none"}),
      index: rest.index.union(Set(o)), count: counted, due: rest.due.exclude(Set(o)),
      log: appended({...NO_BLOCK, insert: o, at: t, remove: recorded(st, old)}),
      marked: if (both) st.marked.union(Set(o)) else st.marked}
    all {
      tick, serving, opened, stands, first, row, installed.forall(v => not(supersedes(v, o))),
      st' = settled(noted(listed, "dead", object(o).stage == "open"), t)
    }
  }
  /// The answer behind the first page alone: the entry is visible, and a hit takes its row from memory. The REMOVE of a
  /// recorded earlier version is queued in this step. An earlier version that waits for its own page is dropped.
  action acknowledge(o: int): bool = {
    val written = object(o).write == "done"
    val old = installed.filter(v => supersedes(o, v))
    val rest = over(st, old)
    val removal = {...NO_BLOCK, remove: recorded(st, old)}
    val queued = if (removal == NO_BLOCK) st.log else appended(removal)
    all {
      tick, serving, AHEAD, opened, object(o).stage == "open", written, object(o).place.tail != NONE,
      installed.forall(v => not(supersedes(v, o))),
      st' = {...withObject(rest, o, {...object(o), stage: "answered", write: "none"}),
        index: rest.index.union(Set(o)), log: queued}
    }
  }
  /// The INSERT of an answered fill, behind the success of its tail page. From here on the fill counts on that page.
  action insert(o: int): bool = {
    val t = object(o).place.tail
    val both = tailAt(t).step == "done" and tailAt(t).sent.contains(o)
    val landed = st.due.contains(o)
    val block = {...NO_BLOCK, insert: o, at: t}
    val inserted = {...withObject(st, o, {...object(o), stage: "published"}), count: st.count.setBy(t, n => n + 1),
      due: st.due.exclude(Set(o)), log: appended(block),
      marked: if (both) st.marked.union(Set(o)) else st.marked}
    all {
      tick, serving, opened, Set("answered", "dropped").contains(object(o).stage), landed,
      st' = settled(noted(inserted, "dead", object(o).stage == "answered"), t)
    }
  }

  /// The blocks that this tenure queued.
  def queuedHere: Set[int] = logged.filter(i => i >= st.starts.get(now))
  /// The place behind the block that inserts `o`, and the one behind the block by which this tenure removed it, or 0.
  def insertEnd(o: int): int =
    logged.filter(i => blockAt(i).insert == o).fold(NONE, (a, b) => larger(a, b)) + 1
  def removalEnd(o: int): int =
    queuedHere.filter(i => blockAt(i).remove == o).fold(NONE, (a, b) => larger(a, b)) + 1
  /// An object leaves the index with a removal in the tenure's open log: an eviction, an INVALIDATE, an expiry or a
  /// read that failed twice. An object that this start lost with its tail page can get a removal as well. An answered
  /// fill with no INSERT leaves with no removal.
  action evict(o: int): bool = {
    val gone = Set(o)
    val index = installed.exclude(gone)
    val removed = noted({...out(st, o), index: index, log: appended({...NO_BLOCK, remove: o})}, "others",
      installed.exclude(Set(o)) == index)
    all {
      tick, serving, opened, installed.contains(o) or (st.lost.contains(o) and st.holders.contains(o)),
      removalEnd(o) == 0, st' = if (object(o).stage == "answered") dropped(st, o) else removed
    }
  }
  /// The mover copies the row of an installed object to another tail page: one that is open, or a free unit that it
  /// opens.
  action copy(o: int, t: int): bool = {
    val x = object(o)
    val page = tailAt(t)
    val copied = withObject(st, o, {...x, to: t})
    all {
      tick, serving, x.moves < MOVES, handsOut, installed.contains(o), x.stage == "published",
      x.to == NONE, x.from == NONE, x.place.tail != NONE, x.place.tail != t, page.step == "open" or st.pool.contains(t),
      st' = if (page.step == "open") withTail(copied, t, {...page, rows: page.rows.union(Set(o))})
        else {...withTail(copied, t, {...NO_TAIL, step: "open", rows: Set(o)}), pool: st.pool.exclude(Set(t)),
          count: st.count.set(t, 1)}
    }
  }
  /// Whether a block can hold the removal of `v` beside another record, where `v` is an object and not NONE.
  def goes(v: int): bool = installed.contains(v) and object(v).stage == "published" and removalEnd(v) == 0
  /// The moving record of a copied row, behind the success of the new page. The entry changes its place in this step,
  /// and both pages count the object. The block can hold the removal of another object as well.
  action queueMove(o: int, v: int): bool = {
    val t = object(o).to
    val old = object(o).place.tail
    val copied = tailAt(t).step == "done"
    val rest = if (v == NONE) st else out(st, v)
    val moved = {...withObject(rest, o, {...object(o), place: {...object(o).place, tail: t}, to: NONE, from: old,
        since: logEnd + 1, moves: object(o).moves + 1}),
      count: rest.count.setBy(t, n => n + 1),
      log: appended({...NO_BLOCK, remove: v, move: {object: o, from: old, to: t}})}
    all {
      tick, serving, opened, t != NONE, installed.contains(o), copied, v != o, v == NONE or goes(v),
      st' = settled(moved, t)
    }
  }
  /// The moving record that the old page of `o` waits for. An equal one can stand ahead of it: from an earlier move, or
  /// in a block that this start took for the tail.
  def moveOf(o: int): Move = {object: o, from: object(o).from, to: object(o).place.tail}
  /// That record is queued a second time, also behind the removal of its object, until the first one lies below the
  /// certified end.
  action repeatMove(o: int): bool = all {
    tick, serving, TWICE, opened, object(o).from != NONE, object(o).since > certain,
    logged.forall(i => i < object(o).since or blockAt(i).move != moveOf(o)),
    st' = {...st, log: appended({...NO_BLOCK, move: moveOf(o)})}
  }
  /// The old page counts a moved object until its record lies below the certified end and until each hit that read the
  /// old page has its answer.
  action release(o: int): bool = {
    val old = object(o).from
    val behind = object(o).since <= certain
    val quiet = st.hits.forall(h => h.object != o or h.tail != old)
    all {
      tick, serving, old != NONE, behind, quiet,
      st' = less(withObject(st, o, {...object(o), from: NONE, since: 0}), old)
    }
  }
  /// An INVALIDATE of the key is acknowledged: its mark covers each version up to the newest one. No version is
  /// installed and no fill of the key has its right by then.
  action cover: bool = {
    val versions = VERSIONS.filter(o => object(o).stage != "none")
    val newest = versions.fold(0, (a, b) => larger(a, b))
    all {
      tick, serving, AGAIN, newest > st.mark,
      versions.forall(o => not(installed.contains(o)) and object(o).stage != "open"),
      st' = {...st, mark: newest}
    }
  }
  /// A hit reads the first page and the tail page of an entry at any step until its answer.
  action ask(o: int): bool = all {
    tick, serving, installed.contains(o), not(reading(o)), st.hits.size() < HITS,
    st' = {...st, hits: st.hits.union(Set({object: o, tail: object(o).place.tail}))}
  }
  action answered(o: int): bool = all {
    tick, serving, reading(o), st' = {...st, hits: st.hits.filter(h => h.object != o)}
  }
  action flush = all {tick, serving, st.flushed < logEnd, st' = {...st, flushed: st.flushed + 1}}
  /// An object that left the index gives up its first page and its part of the tail page once the certified end stands
  /// above its removal's block, or once the record's checkpoint has no row for it and a replay starts behind its
  /// INSERT, and once no hit reads it. The tail page goes back with the last of its counted owners, each of which
  /// waited for itself, or with the pass where one was omitted.
  action reuse(o: int): bool = {
    val end = removalEnd(o)
    val certified = end > 0 and end <= certain
    val unlisted = not(current.rows.contains(o)) and insertEnd(o) <= current.cut
    all {
      tick, serving, st.holders.contains(o), not(installed.contains(o)), object(o).stage == "published",
      certified or unlisted, unread(o), st' = leave(st, o)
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
    tick, serving, st.asked == NO_RECORD, r != current, st' = {...st, asked: r}
  }
  /// The certified end rises to the flushed end of the journal, where that passes a removal or a moving record.
  action askEnd = all {
    opened, logged.exists(i =>
      i >= certain and i < st.flushed and (blockAt(i).remove != NONE or blockAt(i).move != NO_MOVE)),
    storeWrite({...current, ends: current.ends.set(now, st.flushed)})
  }
  /// The ends of the record's suffixes, each at least where this tenure's start ended its read of that suffix.
  def raised: int -> int = OWNERS.mapBy(s =>
    if (current.suffixes.contains(s)) larger(current.ends.get(s), st.loads.get(s)) else current.ends.get(s))
  /// The opening of the tenure's log, in two store writes at any later step or never: the raised ends, and then the
  /// tenure's own suffix.
  action openLog = {
    val named = {...current, suffixes: current.suffixes.union(Set(now)),
      ends: current.ends.set(now, st.starts.get(now))}
    val write = if (raised == current.ends) named else {...current, ends: raised}
    all {not(opened), storeWrite(write)}
  }
  /// A Publish names the index's objects as the rows of this tenure's checkpoint, and a load replays from the journal's
  /// end at the Publish. A Publish over a cut that lies below the end of another tenure's suffix keeps that suffix with
  /// its raised end. The checkpoint leaves out each answered fill with no INSERT, which then stands at or above the
  /// cut.
  action askPublish(kept: Set[int]): bool = {
    val rows = installed.filter(o => object(o).stage != "answered")
    val end = logEnd
    val cut = larger(current.cut, kept.map(s => st.starts.get(s)).fold(end, (a, b) => if (a < b) a else b))
    storeWrite({by: now, rows: rows,
      tails: OBJECTS.mapBy(o => if (rows.contains(o)) object(o).place.tail else NONE), cut: cut,
      suffixes: kept.union(Set(now)),
      ends: OWNERS.mapBy(s => if (kept.contains(s)) raised.get(s) else if (s != now) 0
        else if (kept == Set() or not(opened)) end else current.ends.get(s))})
  }
  /// No load reads a block below the record's cut, so such a block is blank once no object waits for it.
  pure def trimmed(s: State): State = {
    val leaving = s.holders.exclude(s.index)
    {...s, log: range(0, s.log.length()).foldl(List(), (l, i) => {
      val b = s.log[i]
      l.append(if (i < s.record.cut and not(leaving.contains(b.remove))) NO_BLOCK else b)})}
  }
  action answer = all {
    tick, serving, st.asked != NO_RECORD,
    st' = {
      val r = st.asked
      trimmed({...st, record: r, asked: NO_RECORD, holed: st.holed and r.by != now,
        loads: if (r.suffixes.contains(now)) NOWHERE else st.loads})
    }
  }

  /// The writes that the owner sent and that have no terminal yet.
  def pending: Set[Late] =
    OBJECTS.filter(o => object(o).write == "sent").map(o => {unit: object(o).place.first, page: firstPage(o)})
      .union(UNITS.filter(t => tailAt(t).step == "sent").map(t => {unit: t, page: tailPage(tailAt(t).sent)}))
  /// What the owner's end leaves. Its memory is lost, an open tail page and the row of each answered fill with it.
  def bereft: State =
    {...st, late: st.late.union(pending), tails: UNITS.mapBy(_ => NO_TAIL), holders: Set(), due: Set(),
      index: Set(), hits: Set(), failed: Set(), lost: Set(), spoiled: Set(), doomed: Set(), loads: NOWHERE,
      pool: Set(), count: NO_COUNT, bits: Set(), omitted: Set(), holed: false,
      objects: OBJECTS.mapBy(o => if (Set("open", "ended", "answered", "dropped").contains(object(o).stage))
        {stage: "gone", place: NO_PLACE, write: "none", slot: o, to: NONE, from: NONE, since: 0, moves: 0}
        else {...object(o), slot: o, to: NONE, from: NONE, since: 0, moves: 0})}
  /// A write that the owner sent can land until `cease`, which stands for a power cut and for the fence of the ended
  /// owner's writes alike.
  action crash = all {tick, serving, st' = {...bereft, phase: "down"}}
  /// The tenure whose suffix holds block `i`, and whether a load of the record `r` reads that block. A suffix that a
  /// later tenure's follows in the record is closed: no load reads it at or above its certified end.
  def suffixOf(i: int): int =
    OWNERS.filter(s => s <= now and i >= st.starts.get(s)).fold(0, (a, b) => larger(a, b))
  pure def shut(r: Record, s: int): bool = r.suffixes.exists(v => v > s)
  def reads(r: Record, i: int): bool = {
    val s = suffixOf(i)
    i >= r.cut and r.suffixes.contains(s) and (shut(r, s) implies i < r.ends.get(s))
  }
  /// Every record that a later load can find: the one of the last answer, and the write whose answer is out.
  def records: Set[Record] = if (st.asked == NO_RECORD) Set(current) else Set(current, st.asked)
  /// Whether the record `r` gives `o` a row or an INSERT.
  def rowed(r: Record, o: int): bool =
    r.rows.contains(o) or logged.exists(i => blockAt(i).insert == o and reads(r, i))
  /// Whether some later load can install `o`: a record that such a load can find gives it a row or an INSERT, and no
  /// removal of it lies below the certified end of its suffix. A removal at or above that end can be lost with a power
  /// cut or be read as damaged.
  def nameable(o: int): bool = records.exists(r => rowed(r, o) and not(logged.exists(i =>
    blockAt(i).remove == o and reads(r, i) and i < r.ends.get(suffixOf(i)))))
  /// No write of the ended owner lands any more. The blocks below `landed` are on the drive, and `taken` says that the
  /// store took the write without an answer.
  action cease(landed: int, taken: bool): bool = {
    val record = if (taken) st.asked else current
    val end = larger(landed, record.cut)
    all {
      tick, st.phase == "down", taken implies st.asked != NO_RECORD,
      st' = trimmed({...st, phase: "ceased", late: Set(), flushed: end, record: record, asked: NO_RECORD,
        replaced: st.replaced.filter(v => logged.forall(i => i < landed or blockAt(i).remove != v)),
        log: range(0, end).foldl(List(), (l, i) => l.append(if (i < landed) blockAt(i) else NO_BLOCK))})
    }
  }
  /// A planned stop closes behind the end of each tail page and the flushed INSERT of each of its fills.
  action close = {
    val ended = UNITS.forall(t => not(Set("open", "sent").contains(tailAt(t).step)))
    val noneWaits = OBJECTS.forall(o => not(WAITING.contains(object(o).stage)))
    all {
      tick, serving, ended, noneWaits, st.flushed == logEnd, st.asked == NO_RECORD, st.late == Set(),
      OBJECTS.forall(o => object(o).write != "sent"),
      st' = noted(trimmed({...bereft, phase: "ceased"}), "stop", installed.forall(o => rowed(current, o)))
    }
  }
  def endOf(s: int): int = if (s >= now) logEnd else st.starts.get(s + 1)
  /// Where a load can end its read of the suffix of tenure `s`: at the certified end of a closed one. In another it
  /// takes a damaged block at or above the certified end for the tail, and it refuses damage below that end, which
  /// changes nothing.
  def tailsOf(s: int): Set[int] = {
    val floor = larger(current.ends.get(s), current.cut)
    if (s > now or not(current.suffixes.contains(s))) Set(0)
    else if (shut(current, s)) Set(floor)
    else floor.to(larger(floor, endOf(s)))
  }
  /// Whether an acknowledged INVALIDATE covers `o`.
  def covered(o: int): bool = VERSIONS.contains(o) and o <= st.mark
  /// Whether two entries claim one unit in a way that no two owners of a tail page do.
  pure def clash(a: Place, b: Place): bool = a.first == b.first or a.first == b.tail or a.tail == b.first
  /// Whether a moving record finds its object at the tail page `at`. One that finds it elsewhere or not at all changes
  /// nothing, and the rest of its block is read.
  pure def finds(m: Move, at: int): bool = at == m.from
  /// The tail page of `o` behind the block `b`, where it was `at` ahead of it.
  pure def shifted(b: Block, o: int, at: int): int =
    if (b.insert == o) b.at else if (b.move.object == o and finds(b.move, at)) b.move.to else at
  /// The tail page of `o` by the row of the record `r` and by each block that a load reads which ends its suffixes at
  /// `ends`, or NONE.
  def placed(r: Record, o: int, damaged: Set[int], ends: int -> int): int =
    range(0, logEnd).foldl(if (damaged.contains(o)) NONE else r.tails.get(o), (at, i) =>
      if (reads(r, i) and i < ends.get(suffixOf(i))) shifted(blockAt(i), o, at) else at)
  /// The tail pages at which a later load can find `o`: behind every block below a certified end, and behind each
  /// number of the blocks above it. Without moves an object has one tail page for life.
  def tailsFor(o: int): Set[int] =
    if (MOVES == 0) Set(object(o).place.tail)
    else records.map(r => range(0, logEnd).foldl({at: r.tails.get(o), can: Set(r.tails.get(o))}, (x, i) =>
      if (reads(r, i)) {
        val at = shifted(blockAt(i), o, x.at)
        {at: at, can: if (i < r.ends.get(suffixOf(i))) Set(at) else x.can.union(Set(at))}
      } else x).can).flatten()
  /// What a load names: the rows it reads and the INSERTs ahead of each suffix's tail, without the objects that a
  /// block it reads removes, and without an object whose place a later tenure's INSERT holds.
  def loaded(damaged: Set[int], ends: int -> int, places: int -> Place): Set[int] = {
    val blocks = logged.filter(i => reads(current, i) and i < ends.get(suffixOf(i)))
    val removed = blocks.map(i => blockAt(i).remove)
    val found = current.rows.exclude(damaged).union(blocks.map(i => blockAt(i).insert)).exclude(Set(NONE))
    val live = found.exclude(removed)
    val level = OBJECTS.mapBy(o =>
      blocks.filter(i => blockAt(i).insert == o).map(i => suffixOf(i)).fold(0, (a, b) => larger(a, b)))
    live.filter(o => live.forall(v =>
      v == o or level.get(v) <= level.get(o) or not(clash(places.get(v), places.get(o)))))
  }
  /// A start loads what the shard record names. The checkpoint's units with the rows of `damaged` fail their read, and
  /// the start does not know whom they name, so no count of a page holds these owners. It ends the first two tenures'
  /// suffixes at `one` and `two`, and cannot read the tail pages of `unread` or reads them damaged. A
  /// later start can read all of it whole. A lost page takes its owners out of the index. An object with no row has no
  /// tail page to read, and no failed read takes it out. The start omits each version
  /// of the key that a later entry supersedes or that an acknowledged INVALIDATE covers, and the entries of `omitted`
  /// for a reason of its own. Each of them keeps its units until the rule on units lets them go. The start serves ahead
  /// of every store write of its own.
  action recover(damaged: Set[int], one: int, two: int, unread: Set[int], omitted: Set[int]): bool = {
    val ends = Map(1 -> one, 2 -> two, 3 -> 0)
    val places = OBJECTS.mapBy(o =>
      {...object(o).place, tail: if (MOVES > 0) placed(current, o, damaged, ends) else object(o).place.tail})
    val found = loaded(damaged, ends, places)
    val old = found.filter(o => found.exists(v => supersedes(v, o)))
    val barred = found.filter(o => covered(o))
    val listed = found.exclude(old.union(barred))
    val lost = listed.filter(o => unread.contains(places.get(o).tail))
    val index = listed.exclude(lost).exclude(omitted)
    val later = now + 1
    val more = later < TENURES
    val unseen = logged.filter(i => i >= ends.get(suffixOf(i))).map(i => blockAt(i).remove)
    val onUnits = unread.subseteq(UNITS)
    all {
      tick, st.phase == "ceased", onUnits, unread.forall(t => listed.exists(o => places.get(o).tail == t)),
      omitted.subseteq(listed.exclude(lost)),
      index.forall(o => index.forall(v => v == o or not(clash(places.get(v), places.get(o))))),
      st' = noted(noted(tabled({...st, phase: "serving", tenure: later, replaced: st.replaced.exclude(index),
        objects: OBJECTS.mapBy(o => if (found.contains(o)) {...object(o), stage: "published", place: places.get(o)}
          else if (object(o).stage == "none") object(o) else {...object(o), stage: "gone"}),
        starts: st.starts.set(later, logEnd), loads: if (more) ends else NOWHERE,
        holed: more and damaged != Set()}, found, index, lost),
        "loss", listed.forall(o =>
          if (unread.intersect(UNITS).contains(places.get(o).tail)) lost.contains(o) and not(index.contains(o))
          else index.contains(o) != omitted.contains(o) and not(lost.contains(o)))),
        "older", index.intersect(st.replaced).subseteq(unseen))
    }
  }

  def unbroken(rule: str): bool = not(st.broken.contains(rule))
  def page(u: int): Page = st.pages.get(u)
  /// The objects of each row and INSERT that a later load can find, and those with the live entries.
  def journaled: Set[int] = OBJECTS.filter(o => records.exists(r => rowed(r, o)))
  def listed: Set[int] = installed.union(journaled)
  def nameables: Set[int] = OBJECTS.filter(o => nameable(o))
  /// The fills that hold a first page and that no INSERT names.
  def unnamed: Set[int] = OBJECTS.filter(o => Set("open", "ended", "answered", "dropped").contains(object(o).stage))
  /// The units that such a fill has for its first page or that a write can still reach, and the units that are the tail
  /// page of a fill that waits or that are open or being written.
  def firstsInHand: Set[int] = unnamed.map(o => object(o).place.first).union(st.late.map(w => w.unit))
  def tailsInHand: Set[int] =
    UNITS.filter(t => Set("open", "sent").contains(tailAt(t).step) or fillsOf(st, t) != Set())
  /// Whether neither the first page of `o` nor a tail page at which a later load can find it is in another hand. A fill
  /// shares its tail page with the owners that have a row in it.
  def clear(o: int): bool = and {
    Set(object(o).place.first).union(tailsFor(o)).intersect(firstsInHand) == Set(),
    not(tailsInHand.contains(object(o).place.first)),
    tailsFor(o).intersect(tailsInHand).forall(t => tailAt(t).rows.contains(o)),
  }
  /// Whether the owner's memory holds the row of `o` with its tail page, up to the end of the writer's hold.
  def inMemory(o: int): bool = tailAt(object(o).place.tail).rows.contains(o)
    and Set("open", "sent", "done").contains(tailAt(object(o).place.tail).step)
  /// The rows that a hit on `o` finds at the tail page `t`: its own in the memory that it keeps to its answer where no
  /// INSERT names `o`, and else the ones on the page. An object with no row has none to compare.
  def rowsAt(o: int, t: int): Set[int] = if (t == NONE or unnamed.contains(o)) Set(o) else page(t).rows
  /// Whether the first page of `o` and the tail page `t` hold its header and its row.
  def ownAt(o: int, t: int): bool = page(object(o).place.first).first == o and rowsAt(o, t).contains(o)
  def own(o: int): bool = ownAt(o, object(o).place.tail)
  /// Whether a hit on `o` at the tail page `t` hands out what stands on its two units: the header of the first page and
  /// the row each name the object that the index asked for.
  def servedAt(o: int, t: int): bool = {
    val first = page(object(o).place.first)
    val headed = first.first == o
    val worded = rowsAt(o, t).contains(o)
    headed and worded
  }
  def served(o: int): bool = servedAt(o, object(o).place.tail)
  /// The reads that a hit can ask for now, and the ones under way.
  def readings: Set[Hit] = installed.map(o => {object: o, tail: object(o).place.tail}).union(st.hits)
  /// The units that a holder still has. A fill that left has no part in its tail page, and an omitted owner has one
  /// until the bit falls.
  def heldBy(o: int): Set[int] =
    if (Set("ended", "dropped").contains(object(o).stage)
      or (st.omitted.contains(o) and not(st.bits.contains(object(o).place.tail))))
      Set(object(o).place.first)
    else units(o).union(Set(object(o).from)).exclude(Set(NONE))
  /// The units that no pool can have: the ones of the holders, the tail pages in the writer's hold and the failed ones.
  def kept: Set[int] = st.holders.map(o => heldBy(o)).flatten()
    .union(UNITS.filter(t => Set("open", "sent", "done").contains(tailAt(t).step))).union(st.failed)

  /// No unit in a hand lies under an object that a later load can name, a tail page under none of its earlier owners.
  val HandedOutIsUnnamed = nameables.forall(o => clear(o))
  /// No unit comes back that is in the pool, and none in the pool is held.
  val PoolIsFree = unbroken("twice") and st.pool.intersect(kept) == Set()
  /// No start serves a version of the key that an acknowledged INVALIDATE covers.
  val CoveredIsNotServed = installed.forall(o => not(covered(o)))
  /// Every hit, one under way on an object that left the index among them, hands out its own object's bytes alone.
  val HitServesItsOwnBytes = readings.forall(h => servedAt(h.object, h.tail) implies ownAt(h.object, h.tail))
  /// Every object that the journal or a checkpoint names is one whose first page and whose tail page were both written
  /// with success. Every other visible object has its first page on the drive and its row in memory.
  val ListedIsWritten = journaled.subseteq(st.marked) and installed.forall(o =>
    st.marked.contains(o) or (page(object(o).place.first).first == o and inMemory(o)))
  /// A fill that lost its right publishes nothing, and no INSERT comes for an answered one that left.
  val EndedFillIsUnlisted = unbroken("dead")
  /// A recorded version that a later one took out comes back only where a cut took the removal that was queued with the
  /// later one's answer, or where the start reads that block as damaged.
  val ReplacedVersionStaysOut = unbroken("older")
  /// A planned stop leaves each visible object in the journal or in the checkpoint.
  val PlannedStopRecordsEach = unbroken("stop")
  /// A tail page whose write ended badly lists none of its owners, and nobody has it or their first pages in this
  /// attach.
  val FailedPageIsKept = and {
    st.doomed.intersect(listed) == Set(),
    OBJECTS.forall(o => (object(o).stage == "open" or installed.contains(o)) implies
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
  /// A start reports each owner of a tail page that it cannot read, takes it out of the index and takes out no other,
  /// an object with no tail page among them.
  val LostPageLosesItsOwnersAlone = unbroken("loss")
  /// While a later load can still name a lost owner, neither the lost page nor that owner's first page is in a hand.
  val LostPageIsHeld = st.lost.filter(o => nameable(o)).forall(o => clear(o))
  /// An object that leaves takes no other one out of the index, and every object that is listed, under a hit or within
  /// reach of a later load has its first page and its row on the drive, at each tail page where that load can find it.
  val OtherOwnersStand = and {
    unbroken("others"), readings.forall(h => ownAt(h.object, h.tail)),
    nameables.forall(o => tailsFor(o).forall(t => ownAt(o, t))),
  }
  val safety = HandedOutIsUnnamed and HitServesItsOwnBytes and ListedIsWritten and EndedFillIsUnlisted
    and FailedPageIsKept and UnitWaitsForItsWrites and TailIsWrittenOnce and LostPageLosesItsOwnersAlone
    and LostPageIsHeld and OtherOwnersStand and PoolIsFree and CoveredIsNotServed and ReplacedVersionStaysOut
    and PlannedStopRecordsEach

  action step = any {
    nondet o = fresh.oneOf()
    nondet b = firstUnits.oneOf()
    nondet t = tailUnits.union(if (AGAIN) Set(NONE) else Set()).oneOf()
    begin(o, b, t),
    nondet o = fresh.oneOf()
    nondet well = Set(true, false).oneOf()
    any { end(o), giveBack(o), publish(o), acknowledge(o), insert(o), endFirst(o, well) },
    nondet t = tailUnits.oneOf()
    nondet is = Set(true, false).oneOf()
    any { send(t, is), drop(t), endTail(t, is), sweep(t) },
    nondet w = st.late.oneOf()
    nondet whole = Set(true, false).oneOf()
    land(w, whole),
    nondet o = OBJECTS.oneOf()
    any { evict(o), reuse(o), ask(o), answered(o), release(o), repeatMove(o) },
    nondet o = OBJECTS.oneOf()
    nondet v = OBJECTS.union(Set(NONE)).oneOf()
    queueMove(o, v),
    nondet o = OBJECTS.oneOf()
    nondet t = tailUnits.oneOf()
    copy(o, t),
    nondet kept = current.suffixes.exclude(Set(now)).powerset().oneOf()
    askPublish(kept),
    nondet landed = st.flushed.to(logEnd).oneOf()
    nondet taken = Set(true, false).oneOf()
    cease(landed, taken),
    all {
      st.phase == "ceased",
      nondet damaged = current.rows.powerset().oneOf()
      nondet one = tailsOf(1).oneOf()
      nondet two = tailsOf(2).oneOf()
      nondet unread = nameables.map(o => tailsFor(o)).flatten().powerset().oneOf()
      nondet omitted = nameables.powerset().oneOf()
      recover(damaged, one, two, unread, omitted),
    },
    flush, askEnd, openLog, answer, crash, cover, close,
  }

  /// Where the time of each open page comes and each write has its terminal, no page stays open and no fill waits for
  /// ever, also with no later fill.
  temporal progress = and {
    tailUnits.forall(t => weakFair(any { send(t, true), send(t, false), drop(t) }, (st, turn))),
    fresh.forall(o => weakFair(any { endFirst(o, true), endFirst(o, false) }, (st, turn))),
    tailUnits.forall(t => weakFair(any { endTail(t, true), endTail(t, false) }, (st, turn))),
    fresh.forall(o => weakFair(any { publish(o), insert(o) }, (st, turn))),
  } implies always(and {
    fresh.forall(o => WAITING.contains(object(o).stage) implies eventually(not(WAITING.contains(object(o).stage)))),
    tailUnits.forall(t => tailAt(t).step == "open" implies eventually(tailAt(t).step != "open")),
  })
}
