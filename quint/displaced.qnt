/// A takeover and a restart of one shard over a journal region that has turned, with a write of an earlier tenure still
/// open. The medium holds journal blocks, checkpoint slots of two units and payload units, and each owner uses a place
/// again within its own tenure.
/// - A write is one device command. The device posts a success (`succeeds`), or the write ends in an error or in an end
///   that the driver made up (`fails`). From its submission a write can land (`lands`), and behind a posted success it
///   lands no later (STAYS_LANDED). Every other end leaves it able to land for as long as nothing ends it.
/// - An owner uses a place again behind two gates. Nobody needs its content: a block lies below the cut of a
///   publication that the owner saw settle, a slot is one that the record names no more, and a payload unit's REMOVE is
///   durable or its INVALIDATE is acknowledged. And each command of each earlier write on the place ended in a posted
///   success. One other end stops every second use for the rest of the tenure (`turns`).
/// - A tenure ends with its open writes (`ends`): its host is lost, or a successor takes over. The next one starts by a
///   takeover on the other host or by a restart on the same one (`starts`). The start ends some of the writes that are
///   out (`endedBy`), reads the record's slot and journal blocks, and takes every place that its load does not hold.
/// - The start's journal is closed until its own suffix stands in the record (`opens`). A closed journal takes no
///   INSERT and no REMOVE, while a fill can write its payload and a pass can publish.
///
/// Each of four switches lets a start end earlier writes:
/// - END_SELF: at a restart, the preempt of the own key ends every write of the ended tenure. A measured shared volume
///   broke this one, so the searches run without it.
/// - END_FOREIGN: at a takeover, the preempt of the holder's key ends every write under that key.
/// - DETACH: at a takeover, the holder's detach with its two settled listings ends every write of that host.
/// - DISABLE: at any start, the controller's disable in the connect ends every write of the starting host.
/// The last three are assumptions about the device. NEW-EXCLUSION is one with no switch: the device refuses each write
/// that a displaced owner sends behind the successor's preempt, so the last writes of a tenure are those that it sent
/// ahead of `ends`.
///
/// A load compares each block's tenure and LSN, each slot unit's stage and each payload's entry with those that it
/// expects. The record's coverage pages hold each acknowledged INVALIDATE. A block holds one record. A load's read of
/// the medium is one step. A start whose load finds damage opens cold in that step, which stands for two starts: the
/// one that finds the damage, holds and drops the checkpoint, and the one behind it.
module displaced {
  const END_SELF: bool
  const END_FOREIGN: bool
  const DETACH: bool
  const DISABLE: bool
  const STAYS_LANDED: bool
  /// The most tenures, journal blocks, entries and checkpoint stages of a history.
  const TENURES: int
  const BLOCKS: int
  const ENTRIES: int
  const STAGES: int
  /// Whether `turn` counts the steps, which a recipe reads. A search leaves it at 0, so that it can end.
  const COUNTED: bool

  pure val J = 2
  pure val SLOTS = Set(1, 2)
  pure val PARTS = Set(1, 2)
  pure val UNITS = Set(1, 2)

  type Entry = { id: int, unit: int }
  type Place = { area: str, at: int, part: int }
  /// `n` is a block's LSN, a slot unit's stage or a payload's entry. `kind` is "ins" or "rem" for a block's record of
  /// `entry`.
  type Write = { place: Place, tenure: int, host: int, n: int, kind: str, entry: Entry }
  /// A checkpoint: its slot, its stage number, the tenure that wrote it, its cut and its entries.
  type Checkpoint = { slot: int, n: int, tenure: int, cut: int, base: Set[Entry] }
  type Suffix = { tenure: int, start: int, certified: int, end: int }
  /// The verdict on a load: `kept` where it gave an entry set that was owed, `refused` where it found damage and the
  /// tenure opened cold, `own` where each block and unit that it took is the one it expected, `shut` where it took no
  /// barred entry, and `returned` where it took an entry that the load ahead of it left out.
  type Load = { kept: bool, refused: bool, own: bool, shut: bool, returned: bool }

  var turn: int
  /// The running tenure, its host and its phase: "closed", "open" or "ended".
  var tenure: int
  var host: int
  var phase: str
  /// The medium, the writes with no terminal yet, those that ended otherwise than in a posted success or outlived their
  /// owner, and the last write that an owner sent to each place.
  var medium: Place -> Write
  var out: Set[Write]
  var stray: Set[Write]
  var last: Place -> Write
  /// The journal of the running tenure: its first LSN, the next one, the end of its durable blocks, the end of the LSNs
  /// that it can use, whether it uses places again, and the cut of the last publication that it saw settle.
  var start: int
  var top: int
  var durable: int
  var given: int
  var turns: bool
  var settled: int
  /// The shard record: the checkpoint, the earlier suffixes, whether the running tenure's own suffix stands behind them
  /// and its certified end. `covered` holds the entries under an acknowledged INVALIDATE.
  var named: Checkpoint
  var chain: List[Suffix]
  var recorded: bool
  var certified: int
  var covered: Set[int]
  /// The end that the running tenure's load gave the last earlier suffix, which its open certifies.
  var loadedEnd: int
  /// The pass and the fill under way, the slots that the record may name, and the slots and payload units that the
  /// tenure wrote.
  var pass: Checkpoint
  var filling: Entry
  var possible: Set[int]
  var used: Set[Place]
  var stages: int
  var entries: int
  /// The entries in memory, those behind the last durable block, and the units whose REMOVE is still to become durable.
  var live: Set[Entry]
  var liveDurable: Set[Entry]
  var held: Set[int]
  /// Ghost: the entry sets that the next load may give, the entries that the running tenure's load left out, those that
  /// the open of a journal behind such a load bars from every later one, and the verdict on the last load.
  var owed: Set[Set[Entry]]
  var omitted: Set[int]
  var barred: Set[int]
  var load: Load

  pure val NOTHING = { id: 0, unit: 0 }
  pure val NO_CHECKPOINT: Checkpoint = { slot: 0, n: 0, tenure: 0, cut: 0, base: Set() }
  pure def blockAt(lsn: int): Place = { area: "block", at: lsn % J, part: 1 }
  pure def slotAt(s: int, part: int): Place = { area: "slot", at: s, part: part }
  pure def payloadAt(u: int): Place = { area: "payload", at: u, part: 1 }
  pure val PLACES = 0.to(J - 1).map(l => blockAt(l)).union(tuples(SLOTS, PARTS).map(x => slotAt(x._1, x._2)))
    .union(UNITS.map(u => payloadAt(u)))
  pure def blank(p: Place): Write = { place: p, tenure: 0, host: 0, n: -1, kind: "", entry: NOTHING }
  pure def lesser(a: int, b: int): int = if (a < b) a else b
  pure def greater(a: int, b: int): int = if (a > b) a else b

  action init = all {
    turn' = 0, tenure' = 1, host' = 1, phase' = "open", medium' = PLACES.mapBy(p => blank(p)), out' = Set(),
    stray' = Set(), last' = PLACES.mapBy(p => blank(p)), start' = 0, top' = 0, durable' = 0, given' = J, turns' = true,
    settled' = 0, named' = NO_CHECKPOINT, chain' = [], recorded' = true, certified' = 0, covered' = Set(),
    loadedEnd' = 0, pass' = NO_CHECKPOINT, filling' = NOTHING, possible' = Set(), used' = Set(), stages' = 0,
    entries' = 0, live' = Set(), liveDurable' = Set(), held' = Set(), owed' = Set(), omitted' = Set(), barred' = Set(),
    load' = { kept: true, refused: false, own: true, shut: true, returned: false },
  }
  action tick = turn' = if (COUNTED) turn + 1 else 0
  action keepTenure = all {
    tenure' = tenure, host' = host, phase' = phase, start' = start, owed' = owed, omitted' = omitted, barred' = barred,
    load' = load,
  }
  action keepRecord = all {
    named' = named, chain' = chain, recorded' = recorded, certified' = certified, covered' = covered,
    loadedEnd' = loadedEnd,
  }
  action keepMedium = all { medium' = medium, out' = out, stray' = stray, last' = last }
  action keepJournal = all { top' = top, durable' = durable, given' = given, turns' = turns, settled' = settled }
  action keepWork = all {
    pass' = pass, filling' = filling, possible' = possible, used' = used, stages' = stages, entries' = entries,
  }
  action keepEntries = all { live' = live, liveDurable' = liveDurable, held' = held }

  def running: bool = phase != "ended"
  /// Whether the journal takes records.
  def takesRecords: bool = phase == "open"
  def outOn(area: str, at: int): bool = out.exists(w => w.place.area == area and w.place.at == at)
  /// LSN `L` takes the unit of `L - J`, so the journal uses the LSNs below its lower floor plus `J`: the settled cut,
  /// and the durable end while the tenure uses places again, else its first LSN. A range once given stays given.
  def room(cut: int, end: int, turning: bool): int = greater(given, lesser(cut, if (turning) end else start) + J)
  action sent(writes: Set[Write]): bool = all {
    medium' = medium, out' = out.union(writes), stray' = stray,
    last' = last.keys().mapBy(p => writes.fold(last.get(p), (l, w) => if (w.place == p) w else l)),
  }

  /// A fill takes a free payload unit and writes its entry there, whatever the journal's state.
  def freeUnit(u: int): bool = live.forall(e => e.unit != u) and not(held.contains(u)) and filling.unit != u
    and not(outOn("payload", u)) and (turns or not(used.contains(payloadAt(u))))
  action startFill(u: int): bool = {
    val w = { place: payloadAt(u), tenure: tenure, host: host, n: entries + 1, kind: "", entry: NOTHING }
    all {
      running, filling == NOTHING, entries < ENTRIES, freeUnit(u), tick, filling' = { id: entries + 1, unit: u },
      entries' = entries + 1, used' = used.union(Set(w.place)), sent(Set(w)), pass' = pass, possible' = possible,
      stages' = stages, keepTenure, keepRecord, keepJournal, keepEntries,
    }
  }
  /// The journal has one write out at a time.
  action write(kind: str, e: Entry): bool = all {
    running, takesRecords, top == durable, top < given, top < BLOCKS, tick,
    sent(Set({ place: blockAt(top), tenure: tenure, host: host, n: top, kind: kind, entry: e })), top' = top + 1,
    durable' = durable, given' = given, turns' = turns, settled' = settled, keepTenure, keepRecord,
  }
  /// The fill's payload is durable, and its INSERT goes into the journal.
  action insert = all {
    filling != NOTHING, not(outOn("payload", filling.unit)), write("ins", filling), live' = live.union(Set(filling)),
    liveDurable' = liveDurable, held' = held, filling' = NOTHING, pass' = pass, possible' = possible, used' = used,
    stages' = stages, entries' = entries,
  }
  action remove(e: Entry): bool = all {
    live.contains(e), write("rem", e), live' = live.exclude(Set(e)), liveDurable' = liveDurable,
    held' = held.union(Set(e.unit)), keepWork,
  }
  /// The owner acknowledges an INVALIDATE once the store holds its page. One of an entry that the tenure holds waits
  /// for an open journal; one of an entry that the load left out does not.
  action invalidate(i: int): bool = {
    val hit = live.filter(e => e.id == i)
    all {
      running, i <= entries, i != filling.id, not(covered.contains(i)), hit != Set() implies takesRecords, tick,
      covered' = covered.union(Set(i)), named' = named, chain' = chain, recorded' = recorded, certified' = certified,
      loadedEnd' = loadedEnd, live' = live.exclude(hit), liveDurable' = liveDurable.exclude(hit), held' = held,
      keepTenure, keepMedium, keepJournal, keepWork,
    }
  }
  action certify = all {
    takesRecords, certified < durable, tick, certified' = durable, named' = named, chain' = chain, recorded' = recorded,
    covered' = covered, loadedEnd' = loadedEnd, keepTenure, keepMedium, keepJournal, keepWork, keepEntries,
  }

  /// A slot is free where the record may not name it and each command of its last write has its terminal.
  def freeSlot(s: int): bool = not(possible.contains(s)) and not(outOn("slot", s))
    and (turns or not(used.contains(slotAt(s, 1))))
  /// A pass takes its cut at the journal's next LSN and writes the two units of its slot with one joined write.
  action startPass(s: int): bool = {
    val units = PARTS.map(p =>
      { place: slotAt(s, p), tenure: tenure, host: host, n: stages + 1, kind: "", entry: NOTHING })
    all {
      running, pass == NO_CHECKPOINT, stages < STAGES, freeSlot(s), tick, sent(units), stages' = stages + 1,
      pass' = { slot: s, n: stages + 1, tenure: tenure, cut: top, base: live }, used' = used.union(Set(slotAt(s, 1))),
      possible' = possible, filling' = filling, entries' = entries, keepTenure, keepRecord, keepJournal, keepEntries,
    }
  }
  /// The earlier suffixes that a record with the cut `cut` keeps.
  def behindCut(cut: int): List[Suffix] =
    chain.foldl([], (kept, x) => if (x.end <= cut) kept else kept.append(x))
  /// The store takes the publication, or it never does. An owner with no answer keeps its earlier settled cut, and both
  /// slots stay possible.
  action publish(end: str): bool = {
    val taken = end != "never taken"
    val cut = if (end == "answered") pass.cut else settled
    all {
      running, Set("answered", "taken", "never taken").contains(end), pass != NO_CHECKPOINT,
      not(outOn("slot", pass.slot)), tick, named' = if (taken) pass else named,
      chain' = if (taken) behindCut(pass.cut) else chain, recorded' = recorded,
      certified' = if (taken) greater(certified, pass.cut) else certified, covered' = covered, loadedEnd' = loadedEnd,
      possible' = if (end == "answered") Set(pass.slot) else possible.union(Set(pass.slot)), pass' = NO_CHECKPOINT,
      settled' = cut, given' = room(cut, durable, turns), top' = top, durable' = durable, turns' = turns,
      filling' = filling, used' = used, stages' = stages, entries' = entries, keepTenure, keepMedium, keepEntries,
    }
  }
  action abandonPass = all {
    running, pass != NO_CHECKPOINT, tick, pass' = NO_CHECKPOINT, filling' = filling, possible' = possible, used' = used,
    stages' = stages, entries' = entries, keepTenure, keepRecord, keepMedium, keepJournal, keepEntries,
  }

  /// The device posts a success, behind which the write is on the medium.
  action succeeds(area: str, part: int): bool = {
    nondet w = out.filter(x => x.place.area == area and x.place.part == part).oneOf()
    val block = area == "block"
    val end = if (block) w.n + 1 else durable
    all {
      running, tick, medium' = medium.set(w.place, w), out' = out.exclude(Set(w)), last' = last,
      stray' = if (STAYS_LANDED) stray else stray.union(Set(w)), durable' = end, given' = room(settled, end, turns),
      top' = top, turns' = turns, settled' = settled, live' = live, liveDurable' = if (block) live else liveDurable,
      held' = if (w.kind == "rem") held.exclude(Set(w.entry.unit)) else held, keepTenure, keepRecord, keepWork,
    }
  }
  /// Whether a write's end stops every second use of the tenure: each end but a posted success does.
  pure def stopsReuse(end: str): bool = true
  /// The write ends in an error status or in an end that the driver made up. The fill or the pass that waited for it is
  /// given up, and the journal sends its block again (`sendAgain`).
  action fails(area: str, part: int, end: str): bool = {
    nondet w = out.filter(x => x.place.area == area and x.place.part == part).oneOf()
    all {
      running, tick, out' = out.exclude(Set(w)), stray' = stray.union(Set(w)), medium' = medium, last' = last,
      turns' = (turns and not(stopsReuse(end))), top' = top, durable' = durable, given' = given, settled' = settled,
      pass' = if (area == "slot" and pass.slot == w.place.at) NO_CHECKPOINT else pass,
      filling' = if (area == "payload") NOTHING else filling, possible' = possible, used' = used, stages' = stages,
      entries' = entries, keepTenure, keepRecord, keepEntries,
    }
  }
  action sendAgain = {
    nondet w = stray.filter(x => x.place.area == "block" and x.tenure == tenure and x.n == durable).oneOf()
    all {
      running, durable < top, not(outOn("block", w.place.at)), tick, out' = out.union(Set(w)), medium' = medium,
      stray' = stray, last' = last, keepTenure, keepRecord, keepJournal, keepWork, keepEntries,
    }
  }
  action lands(area: str, n: int, part: int): bool = {
    nondet w = out.union(stray).filter(x => x.place.area == area and x.n == n and x.place.part == part).oneOf()
    all {
      medium.get(w.place) != w, tick, medium' = medium.set(w.place, w), out' = out, stray' = stray, last' = last,
      keepTenure, keepRecord, keepJournal, keepWork, keepEntries,
    }
  }

  /// The tenure ends: its host is lost, its process stops or a successor takes over. The next load may give the entries
  /// behind the last durable block, or those behind the block that is out. A tenure that wrote no record leaves the
  /// record's own choice as its load found it.
  action ends = all {
    running, tenure < TENURES, tick, phase' = "ended",
    owed' = if (top > start or recorded) Set(liveDurable, live) else owed.union(Set(live)), tenure' = tenure,
    host' = host, start' = start, omitted' = omitted, barred' = barred, load' = load, keepRecord, keepMedium,
    keepJournal, keepWork, keepEntries,
  }
  /// Whether the start `kind` ends the write `w` of an earlier tenure.
  def endedBy(kind: str, w: Write): bool =
    if (kind == "takeover") (w.host == host and (END_FOREIGN or DETACH)) or (w.host != host and DISABLE)
    else w.host == host and (END_SELF or DISABLE)

  /// What a load compares.
  pure val CHECKS_BLOCK = true
  pure val CHECKS_SLOT = true
  pure val CHECKS_PAYLOAD = true
  pure val READS_PAGES = true
  def rightBlock(t: int, lsn: int): bool = medium.get(blockAt(lsn)).tenure == t and medium.get(blockAt(lsn)).n == lsn
  def rightSlot: bool = named.slot == 0 or PARTS.forall(p => medium.get(slotAt(named.slot, p)).n == named.n)
  /// The start's load and the state it opens in. The load reads each earlier suffix that a later one follows below its
  /// certified end, and the record's last suffix over its whole range. The first block that fails its check ends what
  /// the load takes of a suffix. It is damage below the certified end or ahead of a block that passes; else it is the
  /// tail. Damage opens the tenure cold, over a record that names nothing.
  action starts(kind: str): bool = {
    val own = { tenure: tenure, start: start, certified: greater(certified, start), end: top }
    val suffixes = if (recorded and own.end > named.cut) chain.append(own) else chain
    val count = suffixes.length()
    def readEnd(x: Suffix, k: int): int = if (k < count) x.certified else x.end
    def read(x: Suffix, k: int): Set[int] = greater(x.start, named.cut).to(readEnd(x, k) - 1)
    def passes(x: Suffix, l: int): bool =
      if (CHECKS_BLOCK) rightBlock(x.tenure, l) else medium.get(blockAt(l)).n >= 0
    def firstHole(x: Suffix, k: int): int = read(x, k).fold(greater(greater(x.start, named.cut), readEnd(x, k)),
      (h, l) => if (l < h and not(passes(x, l))) l else h)
    val levels = 1.to(count).map(k => (k, suffixes[k - 1]))
    val slotPasses = not(CHECKS_SLOT) or rightSlot
    val damage = not(slotPasses) or levels.exists(kx => firstHole(kx._2, kx._1) < kx._2.certified
      or read(kx._2, kx._1).exists(l => l > firstHole(kx._2, kx._1) and passes(kx._2, l)))
    def recordsOf(kx: (int, Suffix), kind: str): Set[Entry] =
      read(kx._2, kx._1).filter(l => l < firstHole(kx._2, kx._1)).map(l => medium.get(blockAt(l)))
        .filter(w => w.kind == kind).map(w => w.entry)
    val inserted = levels.map(kx => recordsOf(kx, "ins")).flatten()
    val removed = levels.map(kx => recordsOf(kx, "rem")).flatten()
    val image = named.base.union(inserted).filter(e =>
      not(removed.contains(e)) and not(READS_PAGES and covered.contains(e.id)))
    val loaded = if (damage) Set() else image
    val cut = if (damage) top else named.cut
    val keeps = owed.map(es => es.filter(e => not(covered.contains(e.id)))).contains(loaded)
    all {
      phase == "ended", Set("takeover", "restart").contains(kind), tick, phase' = "closed", tenure' = tenure + 1,
      host' = if (kind == "takeover") 3 - host else host, start' = top, top' = top, durable' = top, turns' = true,
      settled' = cut, given' = lesser(cut, top) + J, medium' = medium, out' = Set(),
      stray' = out.union(stray).filter(w => not(endedBy(kind, w))), last' = last, recorded' = false, certified' = top,
      covered' = covered, named' = if (damage) { ...NO_CHECKPOINT, cut: top } else named,
      chain' = if (damage) [] else suffixes,
      loadedEnd' = if (damage or count == 0) 0 else firstHole(suffixes[count - 1], count), pass' = NO_CHECKPOINT,
      filling' = NOTHING, possible' = if (damage or named.slot == 0) Set() else Set(named.slot), used' = Set(),
      stages' = stages, entries' = entries, live' = loaded, liveDurable' = loaded, held' = Set(),
      owed' = if (damage) Set(Set()) else owed, omitted' = 1.to(entries).filter(i => loaded.forall(e => e.id != i)),
      barred' = barred, load' = {
        kept: damage or keeps, refused: damage,
        own: damage or (rightSlot and levels.forall(kx => read(kx._2, kx._1).forall(l =>
          passes(kx._2, l) implies rightBlock(kx._2.tenure, l)))),
        shut: loaded.forall(e => not(barred.contains(e.id))), returned: loaded.exists(e => omitted.contains(e.id)),
      },
    }
  }
  /// The open certifies the end that the load gave the last earlier suffix and records the tenure's own suffix behind
  /// it, once the region has room for a block of it. From here on no load reads an earlier suffix past its certified
  /// end.
  action opens = {
    val rest = chain.length() - 1
    all {
      phase == "closed", top < given, tick, phase' = "open", recorded' = true, certified' = certified,
      chain' = if (chain.length() == 0) chain
        else chain.slice(0, rest).append({ ...chain[rest], certified: greater(chain[rest].certified, loadedEnd) }),
      loadedEnd' = 0, named' = named, covered' = covered, barred' = barred.union(omitted), omitted' = Set(),
      tenure' = tenure, host' = host, start' = start, owed' = owed, load' = load, keepMedium, keepJournal, keepWork,
      keepEntries,
    }
  }

  action step = any {
    nondet u = UNITS.oneOf()
    startFill(u),
    insert,
    nondet e = live.oneOf()
    remove(e),
    nondet i = 1.to(ENTRIES).oneOf()
    invalidate(i),
    nondet s = SLOTS.oneOf()
    startPass(s),
    nondet end = Set("answered", "taken", "never taken").oneOf()
    publish(end),
    nondet area = Set("block", "slot", "payload").oneOf()
    nondet part = PARTS.oneOf()
    nondet end = Set("error", "made up").oneOf()
    any { all { end == "error", succeeds(area, part) }, fails(area, part, end) },
    nondet w = out.union(stray).oneOf()
    lands(w.place.area, w.n, w.place.part),
    certify, abandonPass, sendAgain, opens, ends,
    nondet kind = Set("takeover", "restart").oneOf()
    starts(kind),
  }

  /// Every write that can still land is the last one that an owner sent to its place.
  val PlaceHasNoEarlierWrite = out.union(stray).forall(w => last.get(w.place) == w)
  /// The medium holds each durable block of the running tenure from the cut on, and each block that an earlier suffix
  /// keeps from the cut to its certified end.
  val HistoryStands = (recorded implies greater(start, named.cut).to(durable - 1).forall(l => rightBlock(tenure, l)))
    and chain.foldl(true, (stands, x) =>
      stands and greater(x.start, named.cut).to(x.certified - 1).forall(l => rightBlock(x.tenure, l)))
  val NamedSlotStands = rightSlot
  val PayloadStands = live.forall(e => medium.get(payloadAt(e.unit)).n == e.id)
  /// A load gives the entries behind the lost tenure's last durable block, or behind the one that was out, or it finds
  /// damage and opens cold. LoadIsWhole rules out the second.
  val LoadKeepsRecords = load.kept
  val LoadIsWhole = not(load.refused)
  /// The rules that rest on an end of the earlier tenures' writes.
  val writesEnd = PlaceHasNoEarlierWrite and HistoryStands and NamedSlotStands and PayloadStands and LoadKeepsRecords
    and LoadIsWhole

  /// The entry whose bytes a GET of `e` answers with, 0 for a miss.
  def answer(e: Entry): int = {
    val bytes = medium.get(payloadAt(e.unit)).n
    if (CHECKS_PAYLOAD and bytes != e.id) 0 else bytes
  }
  val HitIsOwn = live.forall(e => Set(0, e.id).contains(answer(e)))
  val LoadTakesItsOwn = load.own
  val InvalidationHolds = live.forall(e => not(covered.contains(e.id)))
  /// An entry that a load left out stays out of every load behind the record of that tenure's own suffix.
  val BarredStaysOut = load.shut
  /// A publication that the store took leaves no earlier tenure's suffix in the record, so it ends such a return as
  /// well.
  val PublicationDropsEarlier = (running and named.tenure == tenure) implies chain.length() == 0
  /// The rules that hold whatever becomes of the earlier tenures' writes.
  val checksHold = HitIsOwn and LoadTakesItsOwn and InvalidationHolds and BarredStaysOut and PublicationDropsEarlier
  val safety = writesEnd and checksHold

  /// The second tenure loads an entry over a region whose unit 0 the first tenure used twice.
  val witnessTurned = tenure == 2 and load.kept and live != Set() and medium.get(blockAt(J)).n == J
  /// The third pass of a tenure over two slots, which takes one of them again.
  val witnessSlotTwice = tenure == 1 and pass.n == 3
  /// A load takes an entry that the load ahead of it left out.
  val witnessLateReturn = load.returned
  /// The same, over a unit that holds another entry's bytes.
  val witnessLateReturnMisses = load.returned and live.exists(e => answer(e) == 0)
}
