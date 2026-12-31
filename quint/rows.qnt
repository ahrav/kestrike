/// One block log of an owner whose rows state an insert and a removal in a short form, beside the records that the
/// tree writes today for the same history. A row takes a value from its block's bases or carries it itself. The model
/// describes a form that no code of the tree writes or reads.
///
/// - An upload over its own key is two rows, the removal of the old object and the insert of the new one, laid by one
///   call. Today it is one record, REPLACE. No seal and no start of a capture falls between the two rows.
/// - A block holds `ROOM` rows. A call that finds less room than it needs closes the block first.
/// - A block carries one check over its rows in their full form. The writer takes it from the values that it was given,
///   and the reader from the values that it worked out, ahead of the first row that it applies. Two lists of rows have
///   one check where they are equal: the model holds no collision of a CRC32C.
/// - An object's allocation, version and pair are all its number. `off` names the base that a start reads one too high.
/// - A record of today stands in the block of the rows that take its place, so the two forms lose the same acts with a
///   block. A record that spans two blocks is absent.
/// - A start is no step. `given` says what a start of the short form gives in a state and `today` what one of today's
///   records gives, and the properties judge the two in every state.
/// - The replay is the tree's (FRONTIER, NO-SKIP and ONE-OWNER of `storage/recovery/delta_replay.rs`): a block that did
///   not pass or is damaged is a hole. A hole below the certified end or ahead of a block that passed is damage, and so
///   is a block that passed and whose check differs. Damage refuses the start, and any other hole ends the log. A
///   removal excludes the object that it names, and a later object of a key supersedes the ones before it.
module rows {
  /// The steps of a recipe, which `turn` counts. At 0 a search holds every history.
  const BOUND: int
  const KEYS: Set[int]
  /// The objects and the blocks of a history, the open block among them.
  const OBJECTS: int
  const BLOCKS: int
  pure val ROOM = 3
  pure val BASES = Set("allocation", "version", "pair")

  type Object = { key: int, allocation: int, version: int, pair: int }
  /// `kind` is "insert" or "remove", `n` the object's number and `own` the values that the row carries itself.
  type Row = { kind: str, cause: str, key: int, n: int, own: Set[str] }
  /// A record of today: the object that it removes with the cause, and the one that it inserts. 0 is none.
  type Record = { old: int, cause: str, key: int, new: int }
  /// `at` is "open", "sealed", "passed" or "damaged". `off` is a base, or "none".
  type Block = { at: str, rows: List[Row], records: List[Record], off: str }
  /// The checkpoint's objects by key, 0 for none, and the first block behind it.
  type Cut = { held: int -> int, from: int }
  /// `index` is the number of each key's object, 0 for none. `capture` is a capture on its way, `stored` the store's
  /// record with its certified end.
  type State = { index: int -> int, last: int, blocks: List[Block], capture: List[Cut], stored: Cut, certified: int }
  /// What a start gives: refused, or its objects with the removals that it counts by cause.
  type Start = { refused: bool, objects: Set[Object], removed: Set[(int, str)] }
  var st: State
  var turn: int

  pure val COLD: Start = { refused: true, objects: Set(), removed: Set() }
  pure val FRESH: Block = { at: "open", rows: List(), records: List(), off: "none" }
  pure def object(key: int, n: int): Object = { key: key, allocation: n, version: n, pair: n }
  pure def at(s: State): int = s.blocks.length() - 1
  pure def open(s: State): Block = s.blocks[at(s)]

  /// The object that a start reads from the row in a block whose base `off` is one too high.
  pure def read(r: Row, off: str): Object = {
    pure def value(base: str): int = if (off == base and not(r.own.contains(base))) r.n + 1 else r.n
    { key: r.key, allocation: value("allocation"), version: value("version"), pair: value("pair") }
  }
  /// The reader's check equals the writer's: each value that a row states reads as it was given.
  pure def checks(b: Block): bool = b.rows.indices().forall(i => {
    pure val r = b.rows[i]
    pure val o = read(r, b.off)
    o.allocation == r.n and (r.kind == "insert" implies o == object(r.key, r.n))
  })
  /// The first block at or behind `from` that is a hole, or the number of blocks.
  pure def hole(blocks: List[Block], from: int, whole: Block => bool): int =
    from.to(blocks.length()).fold(blocks.length(), (h, i) =>
      if (i < h and i < blocks.length() and not(whole(blocks[i]))) i else h)
  /// The objects that stand behind the checkpoint and the inserts, less the removed ones. The latest of a key wins.
  pure def standing(held: int -> int, inserts: List[Object], removed: Set[(int, str)]): Set[Object] = {
    pure val kept = KEYS.map(k => object(k, held.get(k))).filter(o => o.allocation != 0)
    pure val gone = removed.map(r => r._1)
    pure val first = kept.filter(o => not(gone.contains(o.allocation)))
    inserts.foldl(first, (live, o) =>
      if (gone.contains(o.allocation)) live else live.filter(l => l.key != o.key).union(Set(o)))
  }
  pure def start(s: State, whole: Block => bool, sound: Block => bool, inserts: Block => List[Object],
      removes: Block => Set[(int, str)]): Start = {
    pure val h = hole(s.blocks, s.stored.from, whole)
    pure val behind = (h + 1).to(at(s)).exists(i => whole(s.blocks[i]))
    pure val log = s.stored.from.to(h - 1)
    if (h < s.certified or behind or log.exists(i => not(sound(s.blocks[i])))) COLD
    else {
      pure val told = range(s.stored.from, h).foldl(List(), (l, i) => l.concat(inserts(s.blocks[i])))
      pure val removed = log.map(i => removes(s.blocks[i])).flatten()
      { refused: false, objects: standing(s.stored.held, told, removed), removed: removed }
    }
  }
  pure def passed(b: Block): bool = b.at == "passed"
  /// What a start of the short form gives.
  pure def given(s: State): Start = start(s, passed, checks,
    b => b.rows.select(r => r.kind == "insert").foldl(List(), (l, r) => l.append(read(r, b.off))),
    b => b.rows.indices().filter(i => b.rows[i].kind == "remove")
      .map(i => (read(b.rows[i], b.off).allocation, b.rows[i].cause)))
  /// What a start of today's records gives for the same history, the same blocks passed and the same ones damaged.
  pure def today(s: State): Start = start(s, passed, _ => true,
    b => b.records.select(r => r.new != 0).foldl(List(), (l, r) => l.append(object(r.key, r.new))),
    b => b.records.indices().filter(i => b.records[i].old != 0).map(i => (b.records[i].old, b.records[i].cause)))

  /// The open block closes and the next one opens.
  pure def closed(s: State): State = {
    ...s, blocks: s.blocks.replaceAt(at(s), { ...open(s), at: "sealed" }).append(FRESH)
  }
  /// One call lays the rows into one block. `records` is what today's log takes for them.
  pure def laid(s: State, rows: List[Row], records: List[Record]): State = {
    pure val r = if (open(s).rows.length() + rows.length() > ROOM) closed(s) else s
    { ...r, blocks: r.blocks.replaceAt(at(r), {
      ...open(r), rows: open(r).rows.concat(rows), records: open(r).records.concat(records) }) }
  }

  action init = all {
    st' = {
      index: KEYS.mapBy(_ => 0), last: 0, blocks: List(FRESH), capture: List(),
      stored: { held: KEYS.mapBy(_ => 0), from: 0 }, certified: 0
    },
    turn' = 0
  }
  action moved(s: State): bool = all {
    if (BOUND == 0) turn' = turn else all { turn < BOUND, turn' = turn + 1 },
    s.blocks.length() <= BLOCKS, st' = s
  }

  /// An upload of a key with no object.
  action insert(k: int, own: Set[str]): bool = {
    val n = st.last + 1
    all { n <= OBJECTS, st.index.get(k) == 0,
      moved(laid({ ...st, index: st.index.set(k, n), last: n },
        List({ kind: "insert", cause: "", key: k, n: n, own: own }), List({ old: 0, cause: "", key: k, new: n }))) }
  }
  /// An upload over its own key.
  action replace(k: int, own: Set[str], far: bool): bool = {
    val n = st.last + 1
    val old = st.index.get(k)
    all { n <= OBJECTS, old != 0,
      moved(laid({ ...st, index: st.index.set(k, n), last: n },
        List({ kind: "remove", cause: "replaced", key: k, n: old, own: if (far) Set("allocation") else Set() },
          { kind: "insert", cause: "", key: k, n: n, own: own }),
        List({ old: old, cause: "replaced", key: k, new: n }))) }
  }
  /// An INVALIDATE or an eviction. `far` says that the row carries the allocation itself.
  action remove(k: int, far: bool): bool = {
    val old = st.index.get(k)
    all { old != 0,
      moved(laid({ ...st, index: st.index.set(k, 0) },
        List({ kind: "remove", cause: "removed", key: k, n: old, own: if (far) Set("allocation") else Set() }),
        List({ old: old, cause: "removed", key: k, new: 0 }))) }
  }
  action seal: bool = all { open(st).rows.length() > 0, moved(closed(st)) }
  /// The first sealed block passes. One block is at the device at a time.
  action pass: bool = {
    val n = st.blocks.indices().filter(i => st.blocks[i].at == "sealed")
    nondet i = n.oneOf()
    all { n.forall(o => i <= o), moved({ ...st, blocks: st.blocks.replaceAt(i, { ...st.blocks[i], at: "passed" }) }) }
  }
  /// The store records the end of the blocks that have passed.
  action certify: bool = {
    val end = st.blocks.indices().filter(i => Set("passed", "damaged").contains(st.blocks[i].at)).size()
    all { end > st.certified, moved({ ...st, certified: end }) }
  }
  /// A capture starts: the open block closes, and the capture takes the index as it stands.
  action capture: bool = {
    val s = if (open(st).rows.length() > 0) closed(st) else st
    all { st.capture == List(), at(s) > st.stored.from,
      moved({ ...s, capture: List({ held: s.index, from: at(s) }) }) }
  }
  /// The capture's checkpoint takes the place of the one before. No start reads a block ahead of it any more.
  action publish: bool = {
    val from = st.capture[0].from
    val blocks = range(0, st.blocks.length()).foldl(List(), (l, i) =>
      l.append(if (i < from) { ...FRESH, at: st.blocks[i].at } else st.blocks[i]))
    all { st.capture != List(), moved({ ...st, stored: st.capture[0], capture: List(), blocks: blocks }) }
  }
  /// A block that passed is damaged, one in a history.
  action damage(i: int): bool = all {
    st.blocks.indices().contains(i), i >= st.stored.from, st.blocks[i].at == "passed",
    st.blocks.indices().forall(o => st.blocks[o].at != "damaged"),
    moved({ ...st, blocks: st.blocks.replaceAt(i, { ...st.blocks[i], at: "damaged" }) })
  }
  /// A start reads one base of the block one too high, and no other base of the blocks that it reads.
  action skew(i: int, base: str): bool = all {
    st.blocks.indices().contains(i), i >= st.stored.from, st.blocks[i].at == "passed",
    st.blocks.indices().forall(o => st.blocks[o].off == "none"),
    moved({ ...st, blocks: st.blocks.replaceAt(i, { ...st.blocks[i], off: base }) })
  }

  /// A row of the block takes the value whose base is one too high.
  pure def misled(b: Block): bool = b.off != "none" and b.rows.indices().exists(i =>
    not(b.rows[i].own.contains(b.off)) and (b.rows[i].kind == "insert" or b.off == "allocation"))
  /// A start gives what today's records of the same history give, or it refuses.
  /// The two are equal in their objects, with each value, and in the removals that they count by cause.
  val startsAsToday = given(st).refused or given(st) == today(st)
  /// A start gives no object that today's records would not give.
  val givesNoMore = given(st).objects.subseteq(today(st).objects)
  /// A start refuses where today's records refuse, or behind a base that misleads a row of a block that it reads.
  val refusesForACause = given(st).refused implies (today(st).refused
    or st.stored.from.to(at(st)).exists(i => passed(st.blocks[i]) and misled(st.blocks[i])))
  val safety = startsAsToday and givesNoMore and refusesForACause

  /// The values that an insert's row carries itself: none, the version alone or each. The pair is read as the version
  /// is, so a row that carries the pair alone adds no other case.
  pure val OWN = Set(Set(), Set("version"), BASES)
  action step = any {
    {
      nondet k = KEYS.oneOf()
      nondet far = Set(true, false).oneOf()
      nondet own = OWN.oneOf()
      any { insert(k, own), replace(k, own, far), remove(k, far) }
    },
    any { seal, pass, certify, capture, publish },
    {
      nondet i = 0.to(BLOCKS - 1).oneOf()
      nondet base = BASES.oneOf()
      any { damage(i), skew(i, base) }
    },
  }
}
