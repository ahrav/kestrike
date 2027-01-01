/// Checkpoint passes that publish behind their units' write ends and behind the read of none, the last or all of those
/// units. An owner keeps its index in memory. A pass writes the rows of its cut into the two units of a free slot, each
/// write ends, and the store's record then names the slot. A start reads the slot that the record names and the journal
/// from the record's cut on.
///
/// The instance is two slots of two units and two keys. Unit `k` of a slot holds the row of key `k`, and the versions
/// of a key rise. Its steps:
/// - `fill` and `evict` change the index and append an INSERT or a REMOVE to the journal;
/// - `startPass` takes a cut and a slot that the record does not name and cannot come to name, `writeEnds` is one
///   unit's write with its successful end, `readBack` the read of a unit where `READS_BACK` asks for one, `submit`
///   sends the Publish, and `endPass` ends a pass that sends none;
/// - `commit` is the store's commit of the Publish, from which the tenure's hold on fills ends. `refuse` is a Publish
///   that can commit no more, by its answer or by a later own write of the record behind a lost answer;
/// - `start` is the end of a tenure and the load of the next one. A Publish with no commit ends there, and the journal
///   keeps a prefix with every record that an earlier start read;
/// - `drop` clears the record behind a load that found a failing unit and no row.
///
/// Three faults of the device, each switched by a constant and each at any step where it can come:
/// - `LOSES`: a write ends with success and its unit still holds what stood there before. Under "unit" each write is
///   lost or lands by itself. Under "pass" the device loses every write of a pass up to a read that differs, or none,
///   and the same of the writes that go out again behind such a read. "none" switches the fault off;
/// - `CHANGES`: the bytes of a unit change at rest;
/// - `MISREADS`: both reads of a unit return the same wrong bytes at one start, and a later start can read it whole.
///
/// A start admits a unit that carries the identity of the named capture and passes its sum. A failing unit loses its
/// own row alone. Behind it the tenure holds every fill until its own Publish, or its clear of the record, commits.
/// Behind a load with no failing unit it takes fills at once.
///
/// `READS_BACK` says which units a pass compares with what it wrote ahead of its Publish: "none", the "last" one or
/// "all".
///
/// Versions and captures are renumbered after each step (`ranked`). The rules compare versions of one key by order and
/// captures by equality, and a new one differs from each one in use, so the graph is finite and holds any number of
/// tenures, passes, fills and faults. `LOG` alone bounds it.
///
/// DURABLE-JOURNAL, a premise: a journal record that one start read is on the drive at each later start.
///
/// RECORD, a premise: a write of the record commits at its version or never, so the record's write at a start ends
/// each earlier Publish that has not committed.
///
/// ENDED-WRITE, a premise: a unit's write lands ahead of its end or never.
module unread {
  /// The steps of a run. A bound of 0 counts none, and the search is of the whole state graph.
  const BOUND: int
  /// The most records of the journal from the record's cut on.
  const LOG: int
  const LOSES: str
  const CHANGES: bool
  const MISREADS: bool
  const READS_BACK: str

  pure val KEYS = Set(0, 1)
  pure val UNITS = KEYS
  pure val SLOTS = Set(0, 1)
  /// Unit `u` of slot `s` stands at `2 * s + u`.
  pure val PLACES = 0.to(3)
  pure val NONE = -1
  /// The version of each key, or 0 for a key with none.
  type Rows = int -> int
  /// What stands on a unit: the number of the capture that wrote it and the version in its row.
  type Unit = {id: int, row: int}
  type Entry = {key: int, version: int, inserts: bool}
  /// A capture and its slot. `rows` are the ones of its cut, a ghost in the record, which names slot and number alone.
  type Capture = {slot: int, id: int, rows: Rows}
  /// A pass or a submitted Publish. `cut` counts the journal's records below its cut. `ended` are the units whose write
  /// ended, `back` the ones that read back equal, and `dead` says that the device loses each write up to the pass's next
  /// read.
  type Pass = {of: Capture, cut: int, ended: Set[int], back: Set[int], dead: bool}
  /// `index` is what the tenure serves. `held` refuses each fill. `cold` is a load that found no row beside a failing
  /// unit, whose clear of the record is out. `log` is the journal from the record's cut on, and its first `kept`
  /// records are on the drive for good. `units` are the drive's.
  ///
  /// `loaded` says that the last step was a start, and `failing` are the units that this start reports. `owed` is a
  /// ghost of that start: each version that the tenure ahead of it served at its end and that a journal record on the
  /// drive or a commit had taken.
  ///
  /// `high` is a ghost: the highest version of each key whose INSERT a start read or a commit put below its cut.
  type State = {
    index: Rows, held: bool, cold: bool, log: List[Entry], kept: int, record: Capture, pass: Pass, asked: Pass,
    units: int -> Unit, loaded: bool, failing: Set[int], owed: Rows, high: Rows
  }
  var st: State
  var turn: int

  pure val NO_ROWS = KEYS.mapBy(_ => 0)
  /// A unit that no write reached, and one that fails its sum. The bytes of the second can still name any capture, and
  /// its row is one that no capture wrote.
  pure val BLANK: Unit = {id: 0, row: 0}
  pure val WRONG: Unit = {id: NONE, row: NONE}
  pure val NOWHERE: Capture = {slot: NONE, id: 0, rows: NO_ROWS}
  pure val NO_PASS: Pass = {of: NOWHERE, cut: 0, ended: Set(), back: Set(), dead: false}
  pure def larger(a: int, b: int): int = if (a > b) a else b
  pure def raised(a: Rows, b: Rows): Rows = KEYS.mapBy(k => larger(a.get(k), b.get(k)))
  pure def unitOf(c: Capture, u: int): Unit = {id: c.id, row: c.rows.get(u)}

  pure def rank(used: Set[int], x: int): int = if (x <= 0) x else used.filter(y => y > 0 and y <= x).size()
  pure def versions(s: State, k: int): Set[int] =
    Set(s.index, s.high, s.owed, s.record.rows, s.pass.of.rows, s.asked.of.rows).map(rows => rows.get(k))
      .union(SLOTS.map(slot => s.units.get(2 * slot + k).row))
      .union(s.log.indices().filter(i => s.log[i].key == k).map(i => s.log[i].version)).filter(v => v > 0)
  /// The captures that a load can ask for. Each other one keeps the number 1, since no load asks for it again.
  pure def captures(s: State): Set[int] =
    Set(s.record, s.pass.of, s.asked.of).map(c => c.id).filter(id => id > 0)
  pure def ranked(s: State): State = {
    val used = KEYS.mapBy(k => versions(s, k))
    val live = captures(s)
    pure def rows(r: Rows): Rows = KEYS.mapBy(k => rank(used.get(k), r.get(k)))
    pure def number(id: int): int = if (live.contains(id)) 1 + rank(live, id) else if (id > 0) 1 else id
    pure def capture(c: Capture): Capture = {...c, id: number(c.id), rows: rows(c.rows)}
    {...s, index: rows(s.index), high: rows(s.high), owed: rows(s.owed), record: capture(s.record),
      pass: {...s.pass, of: capture(s.pass.of)}, asked: {...s.asked, of: capture(s.asked.of)},
      units: PLACES.mapBy(p => {
        val unit = s.units.get(p)
        {id: number(unit.id), row: rank(used.get(p % 2), unit.row)}}),
      log: s.log.foldl(List(), (l, e) => l.append({...e, version: rank(used.get(e.key), e.version)}))}
  }

  action tick = all {BOUND == 0 or turn < BOUND, turn' = if (BOUND == 0) 0 else turn + 1}
  action becomes(s: State): bool = all {tick, st' = ranked({...s, loaded: false, failing: Set(), owed: NO_ROWS})}
  action init = all {
    turn' = 0,
    st' = {index: NO_ROWS, held: false, cold: false, log: List(), kept: 0, record: NOWHERE, pass: NO_PASS,
      asked: NO_PASS, units: PLACES.mapBy(_ => BLANK), loaded: false, failing: Set(), owed: NO_ROWS,
      high: NO_ROWS},
  }

  def writing: bool = st.pass != NO_PASS
  /// A fill or a removal under a pass changes no unit, and its record lies above the pass's cut. So it comes to the
  /// same behind the pass's end, and the index waits for that end.
  def changes: bool = not(writing) and st.log.length() < LOG
  action fill(k: int): bool = {
    val v = versions(st, k).size() + 1
    val open = not(st.held)
    all {
      changes, open, st.index.get(k) == 0,
      becomes({...st, index: st.index.set(k, v), log: st.log.append({key: k, version: v, inserts: true})}),
    }
  }
  action evict(k: int): bool = {
    val v = st.index.get(k)
    all {
      changes, v > 0,
      becomes({...st, index: st.index.set(k, 0), log: st.log.append({key: k, version: v, inserts: false})}),
    }
  }

  /// The slots that the record does not name and that no Publish on its way can still make it name.
  def free: Set[int] = SLOTS.exclude(Set(st.record.slot, st.asked.of.slot))
  action startPass(dead: bool): bool = {
    val slot = if (free.contains(0)) 0 else 1
    val capture = {slot: slot, id: captures(st).size() + 2, rows: st.index}
    all {
      not(writing), not(st.cold), free != Set(), dead implies LOSES == "pass",
      becomes({...st, pass: {...NO_PASS, of: capture, cut: st.log.length(), dead: dead}}),
    }
  }
  /// The end of the write of unit `u`, which goes out behind the end of the units below it.
  action writeEnds(u: int, lands: bool): bool = {
    val units = if (lands) st.units.set(2 * st.pass.of.slot + u, unitOf(st.pass.of, u)) else st.units
    all {
      writing, not(st.pass.ended.contains(u)), UNITS.forall(v => v < u implies st.pass.ended.contains(v)),
      if (LOSES == "pass") lands != st.pass.dead else lands or LOSES == "unit",
      becomes({...st, units: units, pass: {...st.pass, ended: st.pass.ended.union(Set(u))}}),
    }
  }
  /// The units that a pass compares.
  def compared: Set[int] = if (READS_BACK == "all") UNITS else if (READS_BACK == "last") Set(1) else Set()
  /// A unit that differs from the one written is written again. Where the last unit alone is compared, each unit is
  /// written again behind it, since the read says nothing of the others. `dead` says that those writes are lost too.
  action readBack(u: int, dead: bool): bool = {
    val equal = st.units.get(2 * st.pass.of.slot + u) == unitOf(st.pass.of, u)
    val again = if (READS_BACK == "last") UNITS else Set(u)
    all {
      compared.contains(u), writing, st.pass.ended.contains(u), not(st.pass.back.contains(u)),
      dead implies LOSES == "pass" and not(equal),
      becomes({...st, pass: if (equal) {...st.pass, back: st.pass.back.union(Set(u))}
        else {...st.pass, ended: st.pass.ended.exclude(again), dead: dead}}),
    }
  }
  action endPass = all {writing, becomes({...st, pass: NO_PASS})}
  action submit = {
    val held = st.held
    all {
      writing, st.asked == NO_PASS, st.pass.ended == UNITS, st.pass.back == compared,
      becomes({...st, pass: NO_PASS, asked: {...NO_PASS, of: st.pass.of, cut: st.pass.cut}, held: held}),
    }
  }

  pure def inserts(log: List[Entry], k: int): Set[int] =
    log.indices().filter(i => log[i].key == k and log[i].inserts).map(i => log[i].version)
  pure def removes(log: List[Entry], k: int): Set[int] =
    log.indices().filter(i => log[i].key == k and not(log[i].inserts)).map(i => log[i].version)
  pure def newest(log: List[Entry]): Rows = KEYS.mapBy(k => inserts(log, k).fold(0, (a, b) => larger(a, b)))
  /// The record names `c` with its cut above the first `cut` records of the journal, and the hold ends.
  pure def recorded(s: State, c: Capture, cut: int): State = {...s, record: c, asked: NO_PASS, held: false, cold: false,
    log: s.log.slice(cut, s.log.length()), kept: larger(s.kept - cut, 0),
    pass: {...s.pass, cut: larger(s.pass.cut - cut, 0)}, high: raised(s.high, newest(s.log.slice(0, cut)))}
  action commit = all {st.asked != NO_PASS, becomes(recorded(st, st.asked.of, st.asked.cut))}
  action refuse = all {st.asked != NO_PASS, becomes({...st, asked: NO_PASS})}
  action drop = all {st.cold, becomes(recorded(st, NOWHERE, st.log.length()))}

  action change(p: int): bool = all {
    CHANGES, st.units.get(p).id > 0, becomes({...st, units: st.units.set(p, WRONG)}),
  }

  /// The INSERTs that no REMOVE names.
  pure def live(log: List[Entry], k: int): Set[int] = inserts(log, k).exclude(removes(log, k))
  /// The replay leaves out a row that a REMOVE names or whose key a live INSERT takes. An INSERT that a REMOVE names
  /// takes the place of no row.
  pure def replayed(log: List[Entry], k: int, row: int): int =
    live(log, k).fold(if (removes(log, k).contains(row)) 0 else row, (a, b) => larger(a, b))
  /// The next tenure's load over the first `landed` records. Both reads of each unit of `misread` fail alike.
  action start(misread: Set[int], landed: int): bool = {
    val named = st.record
    val log = st.log.slice(0, landed)
    val asked = if (named == NOWHERE) Set() else UNITS
    def seen(u: int): Unit = if (misread.contains(u)) WRONG else st.units.get(2 * named.slot + u)
    def whole(u: int): bool = seen(u).id == named.id
    val rows = KEYS.mapBy(u => if (asked.contains(u) and whole(u)) seen(u).row else 0)
    val failing: Set[int] = asked.filter(u => not(whole(u)))
    val cold = failing != Set() and rows == NO_ROWS
    val dropped = KEYS.filter(k => inserts(st.log, k).exclude(inserts(log, k)).contains(st.index.get(k)))
    all {
      tick, misread.subseteq(asked), MISREADS or misread == Set(),
      st' = ranked({...st, index: if (cold) NO_ROWS else KEYS.mapBy(k => replayed(log, k, rows.get(k))),
        held: failing != Set(), cold: cold, log: log, kept: landed, pass: NO_PASS, asked: NO_PASS, loaded: true,
        failing: failing, owed: KEYS.mapBy(k => if (dropped.contains(k)) 0 else st.index.get(k)),
        high: raised(st.high, newest(log))}),
    }
  }

  action step = any {
    nondet k = KEYS.oneOf()
    any { fill(k), evict(k) },
    nondet u = UNITS.oneOf()
    nondet lost = Set(true, false).oneOf()
    any { writeEnds(u, not(lost)), readBack(u, lost) },
    nondet p = PLACES.oneOf()
    change(p),
    nondet misread = UNITS.powerset().oneOf()
    nondet landed = st.kept.to(st.log.length()).oneOf()
    start(misread, landed),
    nondet dead = Set(true, false).oneOf()
    startPass(dead),
    endPass, submit, commit, refuse, drop,
  }

  /// A start installs no row that the named capture did not write, whatever stands on the unit: each version that it
  /// serves is one of the named cut or of an INSERT in the journal.
  val OnlyTheNamedCut = st.loaded implies KEYS.forall(k =>
    st.index.get(k) == 0 or st.index.get(k) == st.record.rows.get(k) or live(st.log, k).contains(st.index.get(k)))
  /// No start serves a version of a key below one that the journal held for an earlier start or a commit, whether that
  /// one stands or was removed since.
  val NoOlderVersion = st.loaded implies KEYS.forall(k =>
    st.index.get(k) == 0 or st.index.get(k) >= st.high.get(k))
  /// Each row of the named cut that a start does not install lay on a unit that the start reports as failing, or a
  /// record of the journal excludes it: its REMOVE, or a later INSERT of its key.
  val LossIsAccounted = st.loaded implies KEYS.forall(k => {
    val v = st.record.rows.get(k)
    v == 0 or st.index.get(k) == v or st.failing.contains(k) or removes(st.log, k).contains(v)
      or live(st.log, k).exists(w => w > v)
  })
  /// No pass writes the slot that the record names or that a Publish on its way can still make it name.
  val NamedSlotIsNotWritten = writing implies not(Set(st.record.slot, st.asked.of.slot).contains(st.pass.of.slot))
  /// A start serves each row that the tenure ahead of it served and that the journal or a commit had taken, or it tells
  /// of the loss: by the failing unit, or as a cold start, which gives up the journal's rows with the slot's.
  val DurableRowIsServedOrTold = st.loaded implies KEYS.forall(k =>
    Set(0, st.index.get(k)).contains(st.owed.get(k)) or st.failing.contains(k) or st.cold)
  val safety = OnlyTheNamedCut and NoOlderVersion and LossIsAccounted and DurableRowIsServedOrTold
    and NamedSlotIsNotWritten

  /// The record names no slot that none of its capture's writes reached.
  val LostPassIsNotNamed = st.record == NOWHERE or UNITS.exists(u => {
    val unit = st.units.get(2 * st.record.slot + u)
    unit == unitOf(st.record, u) or unit == WRONG
  })
  /// What holds with a read-back of the last unit, or of each.
  val comparedSafety = safety and LostPassIsNotNamed
  /// The first half of `DurableRowIsServedOrTold` alone. It holds where the record names no unit that differs from what
  /// its capture wrote there.
  val DurableRowIsServed = st.loaded implies KEYS.forall(k => Set(0, st.index.get(k)).contains(st.owed.get(k)))
}
