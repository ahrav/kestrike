/// A page of last bytes that several objects share, with an upload that is answered ahead of that page's write. A fill
/// lays its first page on a unit of its own and the last 1 to 128 bytes of its body on one row of the open page. It is
/// answered behind the good end of its own unit: the index names it and its row stands in the writer's list in
/// memory. Its INSERT, which names the page, joins the journal behind the page's good end. Until then the object
/// stands in memory alone. `tail.qnt` holds those two steps beside the return of the units. This model holds what a
/// read takes for the row, the end of the wait for the INSERT, a bad end of the page in two steps, the count of a
/// stop that ends inside its bound, and the journal against the index, key by key.
///
/// The instance is three fills over two keys, two or three slots and two pages. A fill's number is its version and
/// stands for its bytes. Its steps:
/// - a fill takes its own unit, a free slot and a row of the open page (`begin`); its own unit's write ends well or
///   badly (`endOwn`), and a fill with no answer ends (`abandon`);
/// - the answer (`answer`): ahead of the page's end it puts the object in the index and its row in the list, with the
///   REMOVE of a recorded version that it replaces in the journal first, or the drop of that version's waiting INSERT;
///   behind the page's good end it is one record with the INSERT;
/// - the page leaves once (`send`) and ends well, or badly with nothing, a part or all of it on the drive (`endPage`);
/// - behind the page's good end the INSERT joins the journal (`record`), or the wait for it ends (`expire`), and an
///   object whose wait ended or whose page ended badly leaves the index (`leave`);
/// - an INVALIDATE of a key is acknowledged (`invalidate`);
/// - a read takes an object from the index (`beginHit`) and then its row (`endHit`): from the list while the list
///   holds it, else from the page;
/// - the journal's next record becomes durable (`flush`);
/// - a requested stop sends the open page (`stop`), and at the end of its wait counts the answered objects that
///   have no INSERT (`endStop`);
/// - a power cut (`cut`), where a page under its write lands whole, in part or not, and the next start (`recover`),
///   which installs the journal's durable records in order and leaves out each version that an acknowledged
///   INVALIDATE covers. The tenure behind the start serves reads alone.
///
/// UNIT, a premise: a unit that a fill or a page took stays taken for the run. No step gives one back, and nothing
/// here says when one may come back.
///
/// SLOT, a premise: a slot goes to a new fill once its object left the index, or its fill ended with no answer, and
/// no read holds it. The row of the earlier object can still stand in the list then.
///
/// COMPLETED-LANDS and DURABLE, premises: a write that ended with success landed whole, and it is on the drive
/// behind every cut, as a flushed journal record is.
///
/// SEAL, a premise: a page that landed in part fails its seal, and a read takes no row of it.
///
/// COVERAGE, a premise: an INVALIDATE is acknowledged behind the committed write of its coverage, which every later
/// start reads.
module tails {
  /// The steps of a run. A bound of 0 counts none, and the search is of the whole state graph.
  const BOUND: int
  /// The most reads that are under way at one time.
  const HITS: int
  /// The slots: two, so that the third fill takes the slot of an earlier one, or three, one for each fill.
  const SLOTS: int

  /// `stage` is "none"; "sent" while the own unit's write is out; "written" behind its good end; "failed" for a
  /// fill that ended with no answer; "answered" for an object in the index whose page has not ended; "landed" for
  /// one whose page ended well and whose INSERT waits; "lost" for one whose page ended badly, and "given" for one
  /// whose wait for the INSERT ended, each still in the index; "dropped" for one that left the index while its page
  /// had not ended, whose row the list still holds; "recorded"; and "out". `page` is the page that holds its row.
  type Fill = {stage: str, key: int, slot: int, page: int}
  /// A page in the writer's memory: "none", "open", "sent", "landed" behind its good end or "failed" behind a bad
  /// one or a cut. `rows` are the fills that joined it.
  type Page = {step: str, rows: Set[int]}
  /// A journal record: the fill it inserts with its page `at`, and the fill it removes.
  type Record = {insert: int, at: int, remove: int}
  /// `phase` is "serving", "stopping", "stopped", "down" behind a cut and "reading" behind the start. `units` are
  /// the own units that hold their fill's first page, and `drive` says of each page whether "none", a "part" or the
  /// "whole" of it is on the drive. The records of `log` below `flushed` are durable. `index` gives each key its
  /// object, `rows` are the objects whose row the list holds, `covered` the versions that an acknowledged INVALIDATE
  /// covers, and `hits` the objects under a read. `lost` is the count of the stop.
  ///
  /// Ghosts: `acked` are the fills that were answered, and `broken` the rules that a read broke.
  type State = {
    phase: str, fills: int -> Fill, pages: int -> Page, units: Set[int], drive: int -> str,
    log: List[Record], flushed: int, index: int -> int, rows: Set[int], covered: Set[int],
    hits: Set[int], lost: int, acked: Set[int], broken: Set[str]
  }
  var st: State
  var turn: int

  pure val FILLS = 1.to(3)
  pure val KEYS = Set(1, 2)
  pure val PAGES = Set(1, 2)
  pure val NONE = -1
  pure val NO_FILL: Fill = {stage: "none", key: NONE, slot: NONE, page: NONE}
  pure val NO_PAGE: Page = {step: "none", rows: Set()}
  pure val NO_RECORD: Record = {insert: NONE, at: NONE, remove: NONE}
  pure val NO_KEYS = KEYS.mapBy(_ => NONE)
  /// The stages of an object in the index whose INSERT is not in the journal: the slot's mark stands.
  pure val PENDING = Set("answered", "landed", "lost", "given")
  /// The stages of a fill that holds no slot.
  pure val LEFT = Set("none", "failed", "dropped", "out")
  pure def lowest(s: Set[int]): int = s.fold(NONE, (a, b) => if (a == NONE or b < a) b else a)

  def fill(f: int): Fill = st.fills.get(f)
  def page(p: int): Page = st.pages.get(p)
  def pends(f: int): bool = PENDING.contains(fill(f).stage)
  def serving: bool = st.phase == "serving"
  /// The tenure that writes: its journal in memory is the one that `log` holds.
  def writing: bool = Set("serving", "stopping").contains(st.phase)
  pure def staged(s: State, f: int, stage: str): State = {...s, fills: s.fills.setBy(f, x => {...x, stage: stage})}
  /// Whether the row of the fill is on the drive: its page landed whole and holds it.
  pure def rowOnDrive(s: State, f: int): bool = {
    val p = s.fills.get(f).page
    p != NONE and s.drive.get(p) == "whole" and s.pages.get(p).rows.contains(f)
  }
  /// The object whose row the list hands to a read of the fill: the list is asked by the object's whole identity,
  /// whether or not the slot's mark stands.
  pure def listed(s: State, f: int): int = if (s.rows.contains(f)) f else NONE
  /// What the records of a journal name for each key, read in order: an INSERT names its fill, and a REMOVE takes
  /// the fill it names out where that fill stands.
  pure def named(fills: int -> Fill, log: List[Record]): int -> int = log.foldl(NO_KEYS, (m, r) => {
    val k = if (r.remove == NONE) NONE else fills.get(r.remove).key
    val out = if (k != NONE and m.get(k) == r.remove) m.set(k, NONE) else m
    if (r.insert == NONE) out else out.set(fills.get(r.insert).key, r.insert)
  })

  action tick = all {BOUND == 0 or turn < BOUND, turn' = if (BOUND == 0) 0 else turn + 1}
  action init = all {
    st' = {phase: "serving", fills: FILLS.mapBy(_ => NO_FILL), pages: PAGES.mapBy(_ => NO_PAGE), units: Set(),
      drive: PAGES.mapBy(_ => "none"), log: List(), flushed: 0, index: NO_KEYS, rows: Set(), covered: Set(),
      hits: Set(), lost: 0, acked: Set(), broken: Set()},
    turn' = 0
  }

  /// A fill of the key takes its own unit, whose write leaves, the lowest free slot (SLOT), and a row of the open
  /// page; where no page is open it opens the lowest blank one. The fills begin in the order of their numbers.
  action begin(f: int, k: int): bool = {
    val free = 1.to(SLOTS).filter(n =>
      FILLS.forall(g => fill(g).slot != n or (LEFT.contains(fill(g).stage) and not(st.hits.contains(g)))))
    val open = PAGES.filter(p => page(p).step == "open")
    val p = lowest(if (open == Set()) PAGES.filter(q => page(q).step == "none") else open)
    all {
      tick, serving, fill(f).stage == "none", FILLS.forall(g => g < f implies fill(g).stage != "none"),
      free != Set(), p != NONE,
      st' = {...st, fills: st.fills.set(f, {stage: "sent", key: k, slot: lowest(free), page: p}),
        pages: st.pages.set(p, {step: "open", rows: page(p).rows.union(Set(f))})},
    }
  }
  /// The terminal of the own unit's write. Behind a good one the first page is on the drive.
  action endOwn(f: int, well: bool): bool = all {
    tick, writing, fill(f).stage == "sent",
    st' = {...staged(st, f, if (well) "written" else "failed"),
      units: if (well) st.units.union(Set(f)) else st.units},
  }
  /// A fill ends with no answer: its client left, or the owner refused its publication.
  action abandon(f: int): bool = all {tick, writing, fill(f).stage == "written", st' = staged(st, f, "failed")}

  /// An object leaves the index with no record of its own. Where its page has not ended, its waiting INSERT is
  /// dropped for good and its row stays in the list until that page ends.
  pure def vacated(s: State, g: int): State = {
    val waits = s.fills.get(g).stage == "answered"
    {...staged(s, g, if (waits) "dropped" else "out"), rows: if (waits) s.rows else s.rows.exclude(Set(g))}
  }
  /// The answer, behind the good end of the own unit. A version that an INVALIDATE covers gets none. The answered
  /// object takes the place of the one that the index holds for its key. Ahead of the page's end it joins the index
  /// with its row in the list, and its INSERT waits; the REMOVE of a recorded version that it replaces stands in the
  /// journal ahead of that answer. Behind the page's good end the answer is one record with the INSERT.
  action answer(f: int): bool = {
    val x = fill(f)
    val old = st.index.get(x.key)
    val ahead = Set("open", "sent").contains(page(x.page).step)
    val recorded = old != NONE and fill(old).stage == "recorded"
    val removal = if (recorded) List({...NO_RECORD, remove: old}) else List()
    val left = if (old == NONE) st else vacated(st, old)
    val entry = {...NO_RECORD, insert: f, at: x.page}
    all {
      tick, serving, x.stage == "written", not(st.covered.contains(f)),
      st' = {...staged(left, f, if (ahead) "answered" else "recorded"),
        log: if (ahead) st.log.concat(removal) else st.log.append(if (recorded) {...entry, remove: old} else entry),
        index: st.index.set(x.key, f), rows: if (ahead) left.rows.union(Set(f)) else left.rows,
        acked: st.acked.union(Set(f))},
    }
  }

  /// The one write of the open page.
  action send(p: int): bool = all {
    tick, serving, page(p).step == "open",
    st' = {...st, pages: st.pages.set(p, {...page(p), step: "sent"})},
  }
  /// The terminal of the page's write: "good" with the whole page on the drive, or bad with "none", a "part" or the
  /// "whole" of it there. An answered object of the page waits for its INSERT behind a good end and is lost behind a
  /// bad one. A fill of the page with no answer yet ends behind a bad one. The entries of the objects that left
  /// the index ahead of the page's end leave the list (`gone`).
  action endPage(p: int, how: str): bool = {
    val well = how == "good"
    val on = page(p).rows
    val gone = on.filter(f => fill(f).stage == "dropped")
    all {
      tick, writing, page(p).step == "sent",
      st' = {...st, pages: st.pages.set(p, {...page(p), step: if (well) "landed" else "failed"}),
        drive: st.drive.set(p, if (well) "whole" else how), rows: st.rows.exclude(gone),
        fills: FILLS.mapBy(f => {
          val x = fill(f)
          if (not(on.contains(f))) x
          else if (x.stage == "answered") {...x, stage: if (well) "landed" else "lost"}
          else if (x.stage == "dropped") {...x, stage: "out"}
          else if (not(well) and Set("sent", "written").contains(x.stage)) {...x, stage: "failed"}
          else x
        })},
    }
  }
  /// The INSERT joins the journal and names a row of the page, so it waits for the page's good end (`due`). The
  /// row leaves the list: a read takes it from the page.
  action record(f: int): bool = {
    val due = fill(f).stage == "landed"
    all {
      tick, writing, due,
      st' = {...staged(st, f, "recorded"), log: st.log.append({...NO_RECORD, insert: f, at: fill(f).page}),
        rows: st.rows.exclude(Set(f))},
    }
  }
  /// The wait for the INSERT ends. From here the object gets no INSERT.
  action expire(f: int): bool = all {tick, writing, fill(f).stage == "landed", st' = staged(st, f, "given")}
  /// An object whose page ended badly, or whose wait for the INSERT ended, leaves the index and the list.
  action leave(f: int): bool = all {
    tick, writing, Set("lost", "given").contains(fill(f).stage),
    st' = {...staged(st, f, "out"), index: st.index.set(fill(f).key, NONE), rows: st.rows.exclude(Set(f))},
  }

  /// An INVALIDATE of the key, acknowledged (COVERAGE). It covers each version of the key that a fill has begun.
  /// The object of the key leaves the index: a recorded one with its REMOVE in the journal, and one whose INSERT
  /// waits with that INSERT dropped for good.
  action invalidate(k: int): bool = {
    val old = st.index.get(k)
    val covers = FILLS.filter(f => fill(f).key == k and fill(f).stage != "none")
    val recorded = old != NONE and fill(old).stage == "recorded"
    val cleared = if (old == NONE) st else vacated(st, old)
    all {
      tick, serving, not(covers.subseteq(st.covered)),
      st' = {...cleared, log: if (recorded) st.log.append({...NO_RECORD, remove: old}) else st.log,
        index: st.index.set(k, NONE), covered: st.covered.union(covers)},
    }
  }

  /// A read takes the object of the key from the index.
  action beginHit(k: int): bool = {
    val f = st.index.get(k)
    all {
      tick, Set("serving", "reading").contains(st.phase), st.hits.size() < HITS, f != NONE, not(st.hits.contains(f)),
      st' = {...st, hits: st.hits.union(Set(f))},
    }
  }
  /// The read takes the object's row: from the list while the list holds it, else from the page on the drive. A
  /// row of another object breaks "bytes". A read that finds no row fails its check, and it breaks "damage" where
  /// the object's page did not end badly.
  action endHit(f: int): bool = {
    val got = listed(st, f)
    val failed = got == NONE and not(rowOnDrive(st, f))
    val note = if (got != NONE and got != f) Set("bytes")
      else if (failed and page(fill(f).page).step != "failed") Set("damage") else Set()
    all {
      tick, st.hits.contains(f),
      st' = {...st, hits: st.hits.exclude(Set(f)), broken: st.broken.union(note)},
    }
  }

  /// The journal's next record becomes durable.
  action flush: bool = all {
    tick, writing, st.flushed < st.log.length(), st' = {...st, flushed: st.flushed + 1},
  }
  /// A requested stop: the owner takes no fill and answers none, and the open page leaves.
  action stop: bool = all {
    tick, serving,
    st' = {...st, phase: "stopping",
      pages: PAGES.mapBy(p => if (page(p).step == "open") {...page(p), step: "sent"} else page(p))},
  }
  /// The stop's wait ends. It counts the answered objects whose INSERT still waits.
  action endStop: bool = all {
    tick, st.phase == "stopping",
    st' = {...st, phase: "stopped", lost: FILLS.filter(f => pends(f)).size()},
  }
  /// A power cut, or the end of the stopped owner. A page under its write lands as `one` and `two` say, the memory
  /// is gone, and the journal keeps its durable records.
  action cut(one: str, two: str): bool = {
    val lands = Map(1 -> one, 2 -> two)
    all {
      tick, st.phase != "down", st.phase != "reading",
      st' = {...st, phase: "down", log: st.log.slice(0, st.flushed), index: NO_KEYS, rows: Set(), hits: Set(),
        fills: FILLS.mapBy(f => if (fill(f).stage == "none") fill(f) else {...fill(f), stage: "out"}),
        pages: PAGES.mapBy(p => if (Set("open", "sent").contains(page(p).step)) {...page(p), step: "failed"}
          else page(p)),
        drive: PAGES.mapBy(p => if (page(p).step == "sent") lands.get(p) else st.drive.get(p))},
    }
  }
  /// The next start: the journal's durable records in order, less each version that an acknowledged INVALIDATE
  /// covers.
  action recover: bool = {
    val found = named(st.fills, st.log)
    val index = KEYS.mapBy(k => if (st.covered.contains(found.get(k))) NONE else found.get(k))
    all {
      tick, st.phase == "down",
      st' = {...st, phase: "reading", index: index,
        fills: FILLS.mapBy(f => if (KEYS.exists(k => index.get(k) == f)) {...fill(f), stage: "recorded"} else fill(f))},
    }
  }

  /// The objects of the index.
  def entries: Set[int] = KEYS.map(k => st.index.get(k)).exclude(Set(NONE))
  def inserted(f: int): bool = st.log.indices().exists(i => st.log[i].insert == f)
  /// The index gives a key an object that was put under it, no read takes the row of another object, and each
  /// object under a read has its first page on the drive.
  val HitServesItsOwnBytes = and {
    KEYS.forall(k => st.index.get(k) == NONE or fill(st.index.get(k)).key == k),
    not(st.broken.contains("bytes")), st.hits.forall(f => st.units.contains(f)),
  }
  /// A read fails its check only over a page that ended badly.
  val SoundObjectIsServed = not(st.broken.contains("damage"))
  /// For each key the journal of the writing tenure names the object of the index or none. So a flush of that
  /// journal leaves a later start no version that the index did not hold: none that a later version replaced, none
  /// whose waiting INSERT an INVALIDATE or a later version dropped, and none whose wait for the INSERT ended.
  val JournalNamesTheIndex =
    writing implies KEYS.forall(k => Set(NONE, st.index.get(k)).contains(named(st.fills, st.log).get(k)))
  /// Each object of the index can be read, behind a start as well: its first page is on the drive, and its row is
  /// in the list or on the drive. An answered object whose page ended badly keeps its row in the list until it
  /// leaves the index, and is a miss from then on.
  val LostIsAMiss = entries.forall(f => st.units.contains(f) and (st.rows.contains(f) or rowOnDrive(st, f)))
  /// The stop's count is the number of objects in the index that no INSERT of the journal names.
  val StopCountsItsLosses =
    st.phase == "stopped" implies st.lost == entries.filter(f => not(inserted(f))).size()
  val safety = HitServesItsOwnBytes and SoundObjectIsServed and JournalNamesTheIndex and LostIsAMiss
    and StopCountsItsLosses

  action step = any {
    nondet f = FILLS.oneOf()
    nondet k = KEYS.oneOf()
    nondet well = Set(true, false).oneOf()
    any { begin(f, k), endOwn(f, well), abandon(f), answer(f), record(f), expire(f), leave(f), endHit(f) },
    nondet p = PAGES.oneOf()
    nondet how = Set("good", "none", "part", "whole").oneOf()
    any { send(p), endPage(p, how) },
    nondet k = KEYS.oneOf()
    any { invalidate(k), beginHit(k) },
    nondet one = Set("none", "part", "whole").oneOf()
    nondet two = Set("none", "part", "whole").oneOf()
    cut(one, two),
    flush, stop, endStop, recover,
  }
}
