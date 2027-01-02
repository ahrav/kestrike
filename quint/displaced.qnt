/// A takeover and a restart of one shard over a journal region that has turned, with a write of an earlier tenure still
/// open. The medium holds journal blocks, checkpoint slots of two units and payload units, and an owner uses each place
/// again within its own tenure.
/// - A write is a command, and a command has attempts of its own: the host's, and one that the device starts unseen
///   (`hides`). An attempt can land from the submission on, once (`lands`). The device posts a success (`succeeds`), or
///   the command ends in an error status or in an end that the driver made up (`fails`). A posted success ends every
///   attempt of its command (STAYS_LANDED). Every other end leaves the attempts able to land until a start ends them.
/// - A block or a slot is taken again behind two gates. Nobody needs its content: a block lies below the cut of a
///   publication that the owner saw settle, and a slot is one that the record names no more. And each command of each
///   earlier write on it ended in a posted success. The journal gets the room over a block once both hold (`granted`),
///   and the rule on second uses reads both there and once more where the later block goes out.
/// - One other end in this area stops every later grant of room over a block of the tenure and every second use of a
///   slot (`turns`). The room that was granted ahead of that end stays usable for journal blocks. Each slot is used
///   once, and a slot in its second use is not published.
/// - A publication can lack its answer. The store took it, or can still take it while the record has the version that
///   the publication was sent on (`commits`). The next own write of the record commits on an exact version as well
///   (`confirms`). Its answer tells which slot the record names, and no earlier publication commits behind it: the
///   other slot is free and the named cut is settled. A write with no answer settles nothing, and neither does a read
///   or a deadline.
/// - A block whose own write ended in a posted error goes out again with the same bytes (`resends`). Behind an end that
///   the driver made up the device can still take bytes from the command's buffer, so an attempt can land torn, and
///   nothing is sent again.
/// - A payload unit is taken again once its object's REMOVE is durable and no command on it is open. A unit whose write
///   ended badly stays out of the pool for the rest of the tenure. HOLDS_GRANTED is the model's switch on that rule:
///   where it is false, a full pool that refuses to hold such a unit back takes it again. In the code a refused hold
///   keeps the unit taken and stops the fills: FAILED-PLACE-KEPT, at `try_hold` of
///   `crates/kestrike/src/storage/reserve.rs`. Such an end leaves the second uses of every other place as they are.
/// - A tenure ends with its open writes (`ends`): its host is lost, or a successor takes over. The next one starts on
///   one of three roads (`starts`). It ends some of the attempts that can still land (`endedBy`) and reads the record's
///   slot and journal blocks. Damage that the load cannot leave out ends the start held. A held start sends one write
///   that clears the record, which the store may refuse (`clears`), and the next start reads the record as it then is.
/// - A warm start's journal is closed until the store holds two more writes: the raised end of the last earlier suffix
///   (`raises`) and the tenure's own suffix (`opens`). A closed journal takes no INSERT and no REMOVE, while a fill can
///   write its payload and a pass can publish.
///
/// A road to a start, and the switch that lets it end the earlier writes:
/// - "restart", on the same host: DISABLE, the controller's disable in the connect, ends every write of that host.
///   END_SELF, the preempt of the own key, stands beside it as a switch alone. A measured shared volume broke it.
///   The connect of a start on another road ends the older writes of its own host as well.
///   Where a start's proof under a mark of the running boot has made the first disable behind the kill, the connect
///   makes none, and the proof's disable is taken to have ended them by that connect. That either one ends those writes
///   is the assumption STOPPED-ENDS-LANDING of `docs/storage-assumptions.md`.
/// - "takeover", on the other host: DETACH, the holder's detach with its two settled listings, ends every write of the
///   displaced host. END_FOREIGN, the preempt of the holder's key, ends them as well.
/// - "attached", on the other host while the displaced one stays attached, as behind a planned transfer or where a
///   withdrawn tenure restarts under another host's holder: END_FOREIGN alone. A planned transfer's wait for the
///   posted end of every open write is the step that can take its place there. The model leaves that step out.
/// These switches, STAYS_LANDED among them, are assumptions about the device. NEW-EXCLUSION is one with no switch: the
/// device refuses each write that a displaced owner sends behind the successor's preempt, so the last writes of a
/// tenure are those that it sent ahead of `ends`.
///
/// The state has two halves. `disk`, `log`, `store` and `work` are what the device, the owner and the store hold, and
/// each load and each choice of a place reads those alone. `book` is the history that the rules compare with them: the
/// PUTs, the acknowledged INVALIDATEs, each record and each checkpoint as its owner wrote it, the entry sets that a
/// load may give, and for each place the commands that lack a posted success. A PUT takes its version from the book. A
/// history starts behind a first publication, since no start loads a suffix without a checkpoint. A block holds one
/// record. A load's read of the medium is one step.
module displaced {
  const END_SELF: bool
  const END_FOREIGN: bool
  const DETACH: bool
  const DISABLE: bool
  const STAYS_LANDED: bool
  const ROADS: Set[str]
  /// The most tenures, journal blocks, PUTs, checkpoint stages, INVALIDATEs, bad ends and unseen attempts of a history.
  const TENURES: int
  const BLOCKS: int
  const FILLS: int
  const STAGES: int
  const INVALIDATES: int
  const BAD_ENDS: int
  const HIDDEN: int
  /// The most blocks that the journal holds with no posted success, at most `J`.
  const QUEUE: int
  /// How often a block goes out again. At 0 none does.
  const RETRIES: int
  /// Whether a payload is a header and a chunk with a command each, or one command.
  const SPLIT: bool
  const HOLDS_GRANTED: bool
  /// Whether a pass ahead of the tenure's own suffix can offer the record's old cut.
  const EARLY_CUTS: bool
  /// Whether `turn` counts the steps, which a recipe reads. A search leaves it at 0, so that it can end.
  const COUNTED: bool

  pure val J = 2
  pure val SLOTS = Set(1, 2)
  pure val PARTS = Set(1, 2)
  pure val UNITS = Set(1, 2)
  pure val KEYS = Set(1, 2)

  /// `word` is the allocation's word, which counts from 1 in each tenure, and `bytes` stands for the PUT's own bytes.
  type Entry = { key: int, version: int, session: int, word: int, unit: int, bytes: int }
  type Place = { area: str, at: int, part: int }
  /// What a place stores. `n` is a block's LSN, a slot unit's publication or the number of a payload's PUT. A block has
  /// its session and one record, `kind` ("ins" or "rem") of `entry`; a slot unit has its index `part` and its rows.
  type Stored = { session: int, n: int, part: int, kind: str, entry: Entry, rows: Set[Entry] }
  type Write = { place: Place, host: int, send: int, data: Stored }
  /// Attempt 1 is the host's and attempt 2 the unseen one.
  type Attempt = { of: Write, n: int }
  type Record = { kind: str, entry: Entry }
  type Named = { slot: int, n: int, session: int, cut: int }
  type Suffix = { session: int, start: int, certified: int, end: int }

  /// The running tenure. `phase` is "closed", "open", "held" or "ended", and `start` its first LSN.
  type Owner = { session: int, host: int, phase: str, start: int }
  /// `out` holds the commands with no terminal yet, and `flying` the attempts that can still land.
  type Disk = { medium: Place -> Stored, out: Set[Write], flying: Set[Attempt], badEnds: int, hidden: int }
  /// The journal: the next LSN, the end of its durable blocks, the cut of the last publication that the owner saw
  /// settle, the end of the LSNs that it has room for, whether the tenure still gains room over its own blocks and
  /// writes slots again, the records of the blocks from `durable` on, how often the oldest of them went out, and
  /// whether it may go out again.
  type Log =
    { top: int, durable: int, cut: int, given: int, turns: bool, queue: List[Record], sent: int, again: bool }
  /// The shard record: the checkpoint, the earlier suffixes, whether the tenure's own suffix stands behind them, and
  /// its certified end. Beside it the publications with no answer that the store can still take (`late`) and the
  /// coverage pages.
  type Store = { named: Named, late: Set[Named], chain: List[Suffix], recorded: bool, certified: int,
    pages: Set[(int, int)] }
  /// What an owner holds in memory: its entries, the fill and the pass under way, the payload units held out of the
  /// pool, the slots that the record may name, the slots of the tenure's passes that are over, the count of stages, and
  /// the end that its load gave the last earlier suffix.
  type Work = { live: Set[Entry], filling: Entry, withheld: Set[int], pass: Named, possible: Set[int], wrote: Set[int],
    stages: int, loadedEnd: int }
  /// The verdict on a load, by the book. `kept`: it gave an entry set that was owed. `whole`: it reported no damage.
  /// `told`: it gave an entry set that was owed, less the losses that it may have, or it ended held. `own`: each record
  /// and row that it took is the one written for that place. `shut`: it took no barred entry.
  type Load = { kept: bool, whole: bool, told: bool, own: bool, shut: bool }
  /// - `line` holds the entry set ahead of each LSN of the last suffix in the record, from the record's cut on and with
  ///   its end, and `firm` the end of its blocks with a posted success. A load owes the set at `firm` or a later one.
  /// - `omitted` holds the PUTs whose entries the tenure's load left out, by their numbers. They are `barred` from
  ///   every later load once the tenure's own suffix or a publication of it stands in the record. Those that the load
  ///   lost with a damaged unit of the named checkpoint are `lostRows`, which a publication alone bars.
  /// - `last` names the last write that an owner sent to each metadata place, `doubt` counts the commands of the
  ///   running tenure on it that lack a posted success, `seenCut` is the cut of the last publication that the owner saw
  ///   settle, and `room` is the end of the LSNs that the book saw the journal get room for. `bad` says that a command
  ///   of the tenure on such a place ended in another way than a posted success, `used` holds the slots that the tenure
  ///   wrote, and `again` says that its last pass took one of them again.
  /// - `gated` and `same` judge the last grant, record, send or publication by them.
  type Book = { puts: Set[Entry], inserted: Set[(int, int)], acked: Set[(int, int)], written: Set[Stored],
    captured: Set[(int, Set[Entry])], line: int -> Set[Entry], firm: int, omitted: Set[int], lostRows: Set[Entry],
    barred: Set[int], last: Place -> (int, int), doubt: Place -> int, seenCut: int, room: int, bad: bool,
    used: Set[int], again: bool, gated: bool, same: bool, load: Load }

  var turn: int
  var owner: Owner
  var disk: Disk
  var log: Log
  var store: Store
  var work: Work
  var book: Book

  pure val NOTHING: Entry = { key: 0, version: 0, session: 0, word: 0, unit: 0, bytes: 0 }
  pure val NO_CHECKPOINT: Named = { slot: 0, n: 0, session: 0, cut: 0 }
  pure val BLANK: Stored = { session: 0, n: -1, part: 0, kind: "", entry: NOTHING, rows: Set() }
  pure def blockAt(lsn: int): Place = { area: "block", at: lsn % J, part: 1 }
  pure def slotAt(s: int, part: int): Place = { area: "slot", at: s, part: part }
  pure def payloadAt(u: int, part: int): Place = { area: "payload", at: u, part: part }
  pure val METADATA = 0.to(J - 1).map(l => blockAt(l)).union(tuples(SLOTS, PARTS).map(x => slotAt(x._1, x._2)))
  pure val PLACES = METADATA.union(tuples(UNITS, if (SPLIT) PARTS else Set(1)).map(x => payloadAt(x._1, x._2)))
  pure def lesser(a: int, b: int): int = if (a < b) a else b
  pure def greater(a: int, b: int): int = if (a > b) a else b
  pure def name(e: Entry): (int, int) = (e.key, e.version)
  /// The name of a write to a metadata place: a block's session and LSN, or 0 and a slot unit's publication.
  pure def write(data: Stored): (int, int) = (data.session, data.n)
  pure def numbers(es: Set[Entry]): Set[int] = es.map(e => e.bytes)
  /// The unit `part` of a checkpoint holds the rows of the entries on payload unit `part`.
  pure def rowsOf(base: Set[Entry], part: int): Set[Entry] = base.filter(e => e.unit == part)
  pure def slotUnit(n: int, part: int, base: Set[Entry]): Stored =
    { ...BLANK, n: n, part: part, rows: rowsOf(base, part) }
  pure def without(es: Set[Entry], names: Set[(int, int)]): Set[Entry] = es.filter(e => not(names.contains(name(e))))
  pure val PUBLISHED = PLACES.mapBy(p => if (p.area == "slot" and p.at == 1) slotUnit(1, p.part, Set()) else BLANK)

  action init = all {
    turn' = 0,
    owner' = { session: 1, host: 1, phase: "open", start: 0 },
    disk' = { medium: PUBLISHED, out: Set(), flying: Set(), badEnds: 0, hidden: 0 },
    log' = { top: 0, durable: 0, cut: 0, given: J, turns: true, queue: [], sent: 0, again: false },
    store' = { named: { slot: 1, n: 1, session: 1, cut: 0 }, late: Set(), chain: [], recorded: true, certified: 0,
      pages: Set() },
    work' = { live: Set(), filling: NOTHING, withheld: Set(), pass: NO_CHECKPOINT, possible: Set(1), wrote: Set(1),
      stages: 1, loadedEnd: 0 },
    book' = { puts: Set(), inserted: Set(), acked: Set(), written: Set(), captured: Set((1, Set())),
      line: Map(0 -> Set()), firm: 0, omitted: Set(), lostRows: Set(), barred: Set(),
      last: METADATA.mapBy(p => write(PUBLISHED.get(p))), doubt: METADATA.mapBy(p => 0), seenCut: 0, room: J,
      bad: false, used: Set(1), again: false, gated: true, same: true,
      load: { kept: true, whole: true, told: true, own: true, shut: true } },
  }
  action tick = turn' = if (COUNTED) turn + 1 else 0

  def running: bool = Set("closed", "open").contains(owner.phase)
  def takesRecords: bool = owner.phase == "open"
  /// The LSNs whose entry set a load of the last suffix can owe.
  def owed: Set[int] = book.line.keys().filter(l => l >= book.firm)
  def outOn(area: str, at: int): bool = disk.out.exists(w => w.place.area == area and w.place.at == at)
  def submitted(writes: Set[Write]): Disk =
    { ...disk, out: disk.out.union(writes), flying: disk.flying.union(writes.map(w => { of: w, n: 1 })) }
  def entered(b: Book, writes: Set[Write], gated: bool): Book = {
    ...b, gated: gated,
    last: b.last.keys().mapBy(p => writes.fold(b.last.get(p), (l, w) => if (w.place == p) write(w.data) else l)),
    doubt: b.doubt.keys().mapBy(p => b.doubt.get(p) + writes.filter(w => w.place == p).size()),
  }

  /// A payload unit is free once no live entry has it, no REMOVE of an entry on it waits for its block, no command on
  /// it is open and the pool does not hold it back.
  def freeUnit(u: int): bool = and {
    work.live.forall(e => e.unit != u),
    log.queue.indices().forall(i => log.queue[i].kind == "ins" or log.queue[i].entry.unit != u),
    not(outOn("payload", u)), not(work.withheld.contains(u)),
  }
  /// A fill writes its payload whatever the journal's state. The version is a new one of its key, or the last one again
  /// where no journal ever took a PUT of it.
  action startFill(u: int, k: int, v: int): bool = {
    val e = { key: k, version: v, session: owner.session, unit: u, bytes: book.puts.size() + 1,
      word: book.puts.filter(p => p.session == owner.session).size() + 1 }
    val writes = PARTS.filter(p => p == 1 or SPLIT).map(p =>
      { place: payloadAt(u, p), host: owner.host, send: 1, data: { ...BLANK, n: e.bytes, part: p, entry: e } })
    val versions = book.puts.filter(p => p.key == k).map(p => p.version).fold(0, (n, x) => greater(n, x))
    all {
      running, work.filling == NOTHING, book.puts.size() < FILLS, freeUnit(u), work.live.forall(l => l.key != k),
      v == versions + 1 or (v == versions and v > 0 and not(book.acked.contains((k, v)))
        and not(book.inserted.contains((k, v)))), tick,
      work' = { ...work, filling: e }, disk' = submitted(writes),
      book' = { ...book, puts: book.puts.union(Set(e)), gated: work.live.forall(l => l.unit != u)
        and (takesRecords implies owed.forall(i => book.line.get(i).forall(l => l.unit != u))) },
      owner' = owner, log' = log, store' = store,
    }
  }

  /// A new record needs an LSN below the end of the journal's room, ahead of a bad end and behind one.
  def roomFor(lsn: int): bool = lsn < log.given
  def blockGated(lsn: int): bool = book.doubt.get(blockAt(lsn)) == 0 and (lsn < J or lsn - J < book.seenCut)
  /// Whether the book admits a record at `lsn`: it lies in the room that the book saw granted.
  def recordGated(lsn: int): bool = lsn < book.room
  /// Whether `b` admits a grant up to `end`, for each LSN past the room that it saw granted before. The old block lies
  /// below a settled cut. Past the tenure's first region the old block is the tenure's own: each of its commands ended
  /// in a posted success, and no command of the tenure on a block or a slot has ended in another way by the grant.
  def grantGated(b: Book, end: int): bool = b.room.to(end - 1).forall(l => l - J < b.seenCut
    and (l < owner.start + J or (l - J < b.firm and b.doubt.get(blockAt(l)) == 0 and not(b.bad))))
  def block(lsn: int, r: Record, send: int): Write = {
    place: blockAt(lsn), host: owner.host, send: send,
    data: { ...BLANK, session: owner.session, n: lsn, kind: r.kind, entry: r.entry },
  }
  /// The journal takes `r` as its next block, which goes out at once where no block is ahead of it.
  action record(r: Record, w: Work, s: Store, acked: Set[(int, int)]): bool = {
    val b = block(log.top, r, 1)
    val recorded = {
      ...book, acked: acked, inserted: book.inserted.union(Set(name(r.entry))),
      written: book.written.union(Set(b.data)), line: book.line.put(log.top + 1, w.live), gated: recordGated(log.top),
    }
    all {
      takesRecords, log.top - log.durable < QUEUE, roomFor(log.top), log.top < BLOCKS, tick,
      log' = { ...log, top: log.top + 1, queue: log.queue.append(r),
        sent: if (log.top == log.durable) 1 else log.sent },
      work' = w, store' = s, owner' = owner,
      if (log.top == log.durable) all {
        disk' = submitted(Set(b)), book' = entered(recorded, Set(b), recorded.gated and blockGated(log.top)),
      } else all { disk' = disk, book' = recorded },
    }
  }
  action insert = all {
    work.filling != NOTHING, not(outOn("payload", work.filling.unit)),
    record({ kind: "ins", entry: work.filling },
      { ...work, live: work.live.union(Set(work.filling)), filling: NOTHING }, store, book.acked),
  }
  action remove(e: Entry): bool = all {
    work.live.contains(e),
    record({ kind: "rem", entry: e }, { ...work, live: work.live.exclude(Set(e)) }, store, book.acked),
  }
  /// The owner acknowledges an INVALIDATE of a key's version once the store holds its page. An entry of that name that
  /// the tenure holds leaves by a REMOVE as well, which waits for an open journal.
  action invalidate(e: Entry): bool = {
    val pages = { ...store, pages: store.pages.union(Set(name(e))) }
    val acked = book.acked.union(Set(name(e)))
    val named = work.live.filter(l => name(l) == name(e))
    all {
      running, book.acked.size() < INVALIDATES, name(e) != name(work.filling), not(book.acked.contains(name(e))),
      if (named != Set()) {
        nondet l = named.oneOf()
        record({ kind: "rem", entry: l }, { ...work, live: work.live.exclude(named) }, pages, acked)
      } else all {
        tick, store' = pages, book' = { ...book, acked: acked }, owner' = owner, disk' = disk, log' = log, work' = work,
      },
    }
  }
  /// The next block of the queue goes out behind the posted success of the one ahead of it.
  action sendNext = {
    val b = block(log.durable, log.queue[0], 1)
    all {
      running, log.durable < log.top, log.sent == 0, tick, disk' = submitted(Set(b)), log' = { ...log, sent: 1 },
      book' = entered(book, Set(b), blockGated(log.durable)), owner' = owner, store' = store, work' = work,
    }
  }
  pure def resent(r: Record): Record = r
  pure def opensResend(end: str): bool = end == "error"
  /// A block whose own write ended in a posted error goes out again. An attempt of the earlier command can still land.
  action resends = {
    val b = block(log.durable, resent(log.queue[0]), log.sent + 1)
    val before = disk.flying.filter(a => a.of.place == b.place and write(a.of.data) == write(b.data))
    all {
      running, log.again, log.sent <= RETRIES, tick, disk' = submitted(Set(b)),
      log' = { ...log, sent: log.sent + 1, again: false }, owner' = owner, store' = store, work' = work,
      book' = { ...entered(book, Set(b), book.gated), same: before.forall(a => a.of.data == b.data) },
    }
  }
  /// Certifies the own suffix up to its durable end. Behind a publication with no answer, one write of the code that
  /// raises an end or records the suffix is `confirms` and then this step, `raises` or `opens`.
  action certify = all {
    takesRecords, settled, store.certified < log.durable, tick, store' = { ...store, certified: log.durable },
    owner' = owner, disk' = disk, log' = log, work' = work, book' = book,
  }

  /// Whether the tenure can write or publish slot `s`: behind a bad end in its first use alone.
  def reuses(s: int): bool = log.turns or not(work.wrote.contains(s))
  def namedSlots: Set[int] = if (store.named == NO_CHECKPOINT) Set() else Set(store.named.slot)
  /// Whether the owner knows which slot the record names.
  def settled: bool = work.possible == namedSlots
  /// A slot is free where the record cannot name it and the tenure can write it.
  def freeSlot(s: int): bool = not(work.possible.contains(s)) and reuses(s)
  /// A pass takes its cut at the journal's next LSN and writes the two units of its slot with one joined write of two
  /// commands, each sent once.
  action startPass(s: int, cut: int): bool = {
    val n = work.stages + 1
    val writes = PARTS.map(p => { place: slotAt(s, p), host: owner.host, send: 1, data: slotUnit(n, p, work.live) })
    all {
      running, work.pass == NO_CHECKPOINT, work.stages < STAGES, freeSlot(s), tick, disk' = submitted(writes),
      work' = { ...work, pass: { slot: s, n: n, session: owner.session, cut: cut }, stages: n },
      book' = { ...entered(book, writes, s != store.named.slot and store.late.forall(p => p.slot != s)
        and writes.forall(w => book.doubt.get(w.place) == 0) and not(book.bad and book.used.contains(s))),
        captured: book.captured.union(Set((n, work.live))), used: book.used.union(Set(s)),
        again: book.used.contains(s) },
      owner' = owner, log' = log, store' = store,
    }
  }
  def written: bool = work.pass != NO_CHECKPOINT and not(outOn("slot", work.pass.slot))
  /// The least cut that a publication can take: the start of the tenure's own suffix, or ahead of that suffix the end
  /// of the last earlier one.
  def leastCut: int = greater(store.named.cut, if (store.recorded) owner.start else
    if (store.chain.length() == 0) 0 else store.chain[store.chain.length() - 1].end)
  def admits(cut: int): bool = cut >= leastCut
  /// The journal with the room that `l` gives it: one region past the settled cut and past no block that lacks its
  /// posted success, and behind a bad end the tenure's first region alone. The room never falls.
  def granted(l: Log): Log =
    { ...l, given: greater(l.given, lesser(l.cut, if (l.turns) l.durable else owner.start) + J) }
  /// The record that names the publication `p`. It drops each suffix that ends at or below the cut. The write takes the
  /// record's version, so no publication that was sent ahead of it commits any more.
  def took(p: Named): Store = {
    ...store, named: p, late: Set(), certified: greater(store.certified, p.cut),
    chain: store.chain.foldl([], (kept, x) => if (x.end <= p.cut) kept else kept.append(x)),
  }
  /// The entry sets of the checkpoints that the record of `s` names or can still name, and of `pass`.
  def capturedFor(s: Store, pass: Named): Set[(int, Set[Entry])] =
    book.captured.filter(c => Set(s.named.n, pass.n).union(s.late.map(p => p.n)).contains(c._1))
  def tookInBook(b: Book, p: Named): Book = {
    val rows = book.captured.filter(c => c._1 == p.n).map(c => c._2).flatten()
    { ...b, written: b.written.filter(r => r.n >= p.cut), omitted: Set(), lostRows: Set(),
      barred: b.barred.union(b.omitted).union(numbers(b.lostRows)),
      line: p.cut.to(log.top).mapBy(l => if (l == p.cut) rows else b.line.get(l)) }
  }
  /// The store takes the publication and answers ("answered"), or takes it and the answer is lost ("taken"), or can
  /// still take it ("open"). An owner with no answer gains no room, and each slot stays possible.
  action publish(end: str): bool = {
    val taken = end != "open"
    val answered = end == "answered"
    val cut = work.pass.cut
    val after = if (answered) granted({ ...log, cut: cut }) else log
    val behind = if (taken) took(work.pass) else { ...store, late: store.late.union(Set(work.pass)) }
    all {
      running, written, admits(cut), reuses(work.pass.slot), tick,
      store' = behind,
      work' = { ...work, pass: NO_CHECKPOINT, wrote: work.wrote.union(Set(work.pass.slot)),
        possible: if (answered) Set(work.pass.slot) else work.possible.union(Set(work.pass.slot)) },
      log' = after,
      book' = {
        val seen = { ...book, seenCut: if (answered) cut else book.seenCut,
          captured: capturedFor(behind, NO_CHECKPOINT) }
        val b = { ...seen, gated: not(book.bad and book.again) and grantGated(seen, after.given),
          room: greater(seen.room, after.given) }
        if (taken) tookInBook(b, work.pass) else b
      },
      owner' = owner, disk' = disk,
    }
  }
  /// The store takes a publication with no answer, on the version that the publication was sent on.
  action commits = {
    nondet p = store.late.oneOf()
    all {
      tick, store' = took(p), book' = { ...tookInBook(book, p), captured: capturedFor(took(p), work.pass) },
      owner' = owner, disk' = disk, log' = log, work' = work,
    }
  }
  pure def settles(end: str): bool = end == "answered"
  /// The owner's next own write of the record behind a publication with no answer. It keeps the checkpoint that it read
  /// and commits on the version of that read alone. With its answer ("answered") the set holds the slot that the record
  /// names alone, and the journal gets the room over the named cut. With no answer the set stays as it was. The store
  /// took such a write ("taken"), or can still take it ("open"), which changes the record at that later step alone.
  action confirms(end: str): bool = {
    val after = if (settles(end)) granted({ ...log, cut: store.named.cut }) else log
    val behind = if (end == "open") store else { ...store, late: Set() }
    all {
      running, not(settled), tick, store' = behind, log' = after,
      work' = { ...work, possible: if (settles(end)) namedSlots else work.possible },
      book' = {
        val seen = { ...book, seenCut: if (end == "answered") store.named.cut else book.seenCut,
          captured: capturedFor(behind, work.pass) }
        { ...seen, gated: grantGated(seen, after.given), room: greater(seen.room, after.given) }
      },
      owner' = owner, disk' = disk,
    }
  }
  /// The owner gives its pass up, as it does behind a refused cut. A command of it that is still open counts as a bad
  /// end.
  action abandonPass = all {
    running, work.pass != NO_CHECKPOINT, tick,
    work' = { ...work, pass: NO_CHECKPOINT, wrote: work.wrote.union(Set(work.pass.slot)) },
    log' = { ...log, turns: log.turns and not(outOn("slot", work.pass.slot)) },
    book' = { ...book, captured: capturedFor(store, NO_CHECKPOINT), bad: book.bad or outOn("slot", work.pass.slot) },
    owner' = owner, disk' = disk, store' = store,
  }

  def outAt(area: str, part: int): Set[Write] = disk.out.filter(w => w.place.area == area and w.place.part == part)
  /// The device posts a success for the host's attempt, which has landed by then. A block then counts as durable, and
  /// the journal gets the room over it where a settled cut has passed it.
  action succeeds(area: str, part: int): bool = {
    nondet w = outAt(area, part).oneOf()
    val host = { of: w, n: 1 }
    val after = granted({ ...log, durable: w.data.n + 1, queue: log.queue.tail(), sent: 0 })
    val judged = { ...book, doubt: book.doubt.setBy(w.place, x => x - 1),
      firm: if (area == "block") w.data.n + 1 else book.firm }
    all {
      running, tick,
      disk' = { ...disk, out: disk.out.exclude(Set(w)),
        medium: if (disk.flying.contains(host)) disk.medium.set(w.place, w.data) else disk.medium,
        flying: disk.flying.filter(a => if (STAYS_LANDED) a.of != w else a != host) },
      log' = if (area == "block") after else log,
      book' = if (area == "payload") book else
        { ...judged, gated: area == "slot" or grantGated(judged, after.given),
          room: if (area == "block") greater(judged.room, after.given) else judged.room },
      owner' = owner, store' = store, work' = work,
    }
  }
  pure def stopsReuse(end: str): bool = true
  /// The command ends in a posted error ("error") or in an end that the driver made up ("made up"). The fill or the
  /// pass that waited for it is given up. For a payload, `granted` says whether the pool holds the unit back.
  action fails(area: str, part: int, end: str, granted: bool): bool = {
    nondet w = outAt(area, part).oneOf()
    val torn = { of: { ...w, data: { ...w.data, kind: "torn" } }, n: 1 }
    all {
      running, disk.badEnds < BAD_ENDS, granted or (area == "payload" and not(HOLDS_GRANTED)), tick,
      disk' = { ...disk, out: disk.out.exclude(Set(w)), badEnds: disk.badEnds + 1,
        flying: if (area == "block" and end == "made up") disk.flying.union(Set(torn)) else disk.flying },
      log' = { ...log, turns: log.turns and (area == "payload" or not(stopsReuse(end))),
        again: if (area == "block") opensResend(end) else log.again },
      work' = { ...work, filling: if (area == "payload") NOTHING else work.filling,
        withheld: if (area == "payload" and granted) work.withheld.union(Set(w.place.at)) else work.withheld,
        wrote: if (area == "slot") work.wrote.union(Set(w.place.at)) else work.wrote,
        pass: if (area == "slot" and work.pass.slot == w.place.at) NO_CHECKPOINT else work.pass },
      owner' = owner, store' = store, book' = { ...book, bad: book.bad or area != "payload" },
    }
  }
  /// The device starts an attempt of an open command that no host sees.
  action hides(area: str, part: int): bool = {
    nondet w = outAt(area, part).oneOf()
    val unseen = { of: w, n: 2 }
    all {
      running, disk.hidden < HIDDEN, not(disk.flying.contains(unseen)), tick,
      disk' = { ...disk, flying: disk.flying.union(Set(unseen)), hidden: disk.hidden + 1 },
      owner' = owner, log' = log, store' = store, work' = work, book' = book,
    }
  }
  action lands(area: str, n: int, part: int): bool = {
    nondet a = disk.flying.filter(x => x.of.place.area == area and x.of.data.n == n and x.of.place.part == part).oneOf()
    all {
      disk.medium.get(a.of.place) != a.of.data, tick,
      disk' = { ...disk, medium: disk.medium.set(a.of.place, a.of.data), flying: disk.flying.exclude(Set(a)) },
      owner' = owner, log' = log, store' = store, work' = work, book' = book,
    }
  }

  /// The tenure ends: its host is lost, its process stops or a successor takes over.
  action ends = all {
    running, owner.session < TENURES, tick, owner' = { ...owner, phase: "ended" }, disk' = { ...disk, out: Set() },
    log' = log, store' = store, work' = work, book' = book,
  }
  /// Whether a start on the road `kind` on `host` ends the attempts of `w`.
  def endedBy(kind: str, host: int, w: Write): bool =
    if (w.host == host) DISABLE or (kind == "restart" and END_SELF)
    else (kind == "takeover" and DETACH) or (kind != "restart" and END_FOREIGN)

  /// What a load compares.
  pure val CHECKS_SESSION = true
  pure val CHECKS_LSN = true
  pure val CHECKS_PUBLICATION = true
  pure val READS_PAGES = true
  def passes(session: int, lsn: int): bool = {
    val found = disk.medium.get(blockAt(lsn))
    Set("ins", "rem").contains(found.kind) and (found.session == session or not(CHECKS_SESSION))
      and (found.n == lsn or not(CHECKS_LSN))
  }
  def unitAt(part: int): Stored = disk.medium.get(slotAt(store.named.slot, part))
  def unitPasses(part: int): bool =
    unitAt(part).part == part and (unitAt(part).n == store.named.n or not(CHECKS_PUBLICATION))
  /// What the book holds for a block and for the named checkpoint, and whether the medium holds the same.
  def entry(session: int, lsn: int): Set[Stored] = book.written.filter(r => r.session == session and r.n == lsn)
  def blockStands(session: int, lsn: int): bool = entry(session, lsn).contains(disk.medium.get(blockAt(lsn)))
  def base: Set[Entry] = book.captured.filter(c => c._1 == store.named.n).map(c => c._2).flatten()
  def unitStands(part: int): bool = unitAt(part) == slotUnit(store.named.n, part, base)
  /// The start's load and the state it opens in. The load reads each earlier suffix that a later one follows below its
  /// certified end, and the record's last suffix over its whole range. The first block that fails its check ends what
  /// the load takes of a suffix. It is damage below the certified end or ahead of a block that passes; else it is the
  /// tail. A slot unit that fails its check is damage as well. The load leaves its rows out where the other unit holds
  /// an entry, and reports it. Other damage ends the start held, over the record as it was. The start's own write of
  /// the record takes the version ahead of the load, so no publication of an earlier tenure commits behind it.
  action starts(kind: str): bool = {
    val host = if (kind == "restart") owner.host else 3 - owner.host
    val own =
      { session: owner.session, start: owner.start, certified: greater(store.certified, owner.start), end: log.top }
    val suffixes = if (store.recorded and own.end > store.named.cut) store.chain.append(own) else store.chain
    val count = suffixes.length()
    val levels = 1.to(count)
    def from(k: int): int = greater(suffixes[k - 1].start, store.named.cut)
    def until(k: int): int = greater(from(k), if (k < count) suffixes[k - 1].certified else suffixes[k - 1].end)
    def good(k: int, l: int): bool = passes(suffixes[k - 1].session, l)
    def firstHole(k: int): int =
      from(k).to(until(k) - 1).fold(until(k), (h, l) => if (l < h and not(good(k, l))) l else h)
    def taken(k: int): Set[int] = from(k).to(firstHole(k) - 1)
    val holed = levels.exists(k => firstHole(k) < suffixes[k - 1].certified
      or firstHole(k).to(until(k) - 1).exists(l => good(k, l)))
    val named = store.named != NO_CHECKPOINT
    val units = PARTS.filter(p => named and unitPasses(p))
    val rows = units.map(p => unitAt(p).rows).flatten()
    val slotDamage = named and units != PARTS
    val held = holed or (slotDamage and rows == Set())
    def changed(what: str): Set[Entry] = levels.map(k => taken(k).map(l => disk.medium.get(blockAt(l)))).flatten()
      .filter(b => b.kind == what).map(b => b.entry)
    val live = if (held) Set() else
      without(rows.union(changed("ins")).exclude(changed("rem")), if (READS_PAGES) store.pages else Set())
    val missed = tuples(levels, 0.to(BLOCKS)).filter(x =>
      from(x._1) <= x._2 and x._2 < until(x._1) and not(blockStands(suffixes[x._1 - 1].session, x._2)))
    val stop = missed.fold(log.top, (l, x) => lesser(l, x._2))
    val atTail = missed != Set() and missed.forall(x => x._1 == count and x._2 >= suffixes[count - 1].certified)
      and stop.to(until(count) - 1).forall(l => missed.contains((count, l)))
    val lost = PARTS.filter(p => named and not(units.contains(p)) and not(unitStands(p)))
      .map(p => rowsOf(base, p)).flatten()
    val lines = book.line.keys()
    val lostRows = if (held) book.lostRows else
      (if (lines.contains(stop)) book.line.get(stop) else Set()).union(book.lostRows).intersect(lost)
    def owes(l: int, less: Set[Entry]): Set[Entry] = without(book.line.get(l).exclude(less), book.acked)
    all {
      owner.phase == "ended", owner.session < TENURES, ROADS.contains(kind), tick,
      owner' = { session: owner.session + 1, host: host, phase: if (held) "held" else "closed", start: log.top },
      disk' = { ...disk, flying: disk.flying.filter(a => not(endedBy(kind, host, a.of))) },
      log' = { top: log.top, durable: log.top, cut: store.named.cut, given: store.named.cut + J, turns: true,
        queue: [], sent: 0, again: false },
      store' = { ...store, late: Set(), chain: suffixes, recorded: false, certified: log.top },
      work' = { live: live, filling: NOTHING, withheld: Set(), pass: NO_CHECKPOINT,
        possible: if (named) Set(store.named.slot) else Set(), wrote: Set(), stages: work.stages,
        loadedEnd: if (held or count == 0) 0 else firstHole(count) },
      book' = { ...book, doubt: METADATA.mapBy(p => 0), seenCut: store.named.cut, room: store.named.cut + J,
        bad: false, used: Set(), again: false, captured: book.captured.filter(c => c._1 == store.named.n),
        omitted: numbers(book.puts.exclude(live).exclude(lostRows)), lostRows: lostRows,
        load: {
          kept: owed.exists(l => live == owes(l, Set())), whole: not(held) and not(slotDamage),
          told: held or (if (atTail) owed.union(Set(stop)) else owed).exists(l => live ==
            owes(l, lost).union(without(book.lostRows.exclude(lost), book.acked))),
          own: held or (units.forall(p => unitAt(p).rows == rowsOf(base, p))
            and levels.forall(k => taken(k).forall(l => {
              val found = disk.medium.get(blockAt(l))
              entry(suffixes[k - 1].session, l).exists(r => r.kind == found.kind and r.entry == found.entry)
            }))),
          shut: numbers(live).intersect(book.barred) == Set(),
        } },
    }
  }
  /// The held start ends behind its one write of the record, on the version that it read. Where the store took the
  /// write, the record names no checkpoint, no suffix and the cut 0, and the next session starts at LSN 0.
  action clears(taken: bool): bool = all {
    owner.phase == "held", tick, owner' = { ...owner, phase: "ended" }, disk' = disk, work' = work,
    if (taken) all {
      store' = { ...store, named: NO_CHECKPOINT, chain: [], certified: 0 }, log' = { ...log, top: 0, durable: 0 },
      book' = { ...book, written: Set(), captured: Set(), line: Map(0 -> Set()), firm: 0, omitted: Set(),
        lostRows: Set(), barred: numbers(book.puts) },
    } else all { store' = store, log' = log, book' = book },
  }

  def last: int = store.chain.length() - 1
  def endStands: bool = if (store.chain.length() == 0) true else store.chain[last].certified >= work.loadedEnd
  /// The store certifies the end that the load gave the last earlier suffix.
  action raises = all {
    owner.phase == "closed", settled, not(endStands), tick,
    store' = { ...store,
      chain: store.chain.slice(0, last).append({ ...store.chain[last], certified: work.loadedEnd }) },
    owner' = owner, disk' = disk, log' = log, work' = work, book' = book,
  }
  /// The store records the tenure's own suffix behind that end, once the record names a checkpoint and the region has
  /// room for a block. From here on no load reads an earlier suffix past its certified end.
  action opens = all {
    owner.phase == "closed", settled, store.named != NO_CHECKPOINT, endStands, log.top < log.given, tick,
    owner' = { ...owner, phase: "open" }, store' = { ...store, recorded: true }, disk' = disk, log' = log, work' = work,
    book' = { ...book, barred: book.barred.union(book.omitted), omitted: Set(), line: Map(log.top -> work.live),
      firm: log.top },
  }

  action step = any {
    nondet u = UNITS.oneOf()
    nondet k = KEYS.oneOf()
    nondet v = 1.to(FILLS).oneOf()
    all { if (book.puts == Set()) u == 1 and k == 1 else true, startFill(u, k, v) },
    insert,
    nondet e = work.live.oneOf()
    remove(e),
    nondet e = book.puts.oneOf()
    invalidate(e),
    nondet s = SLOTS.oneOf()
    nondet cut = (if (EARLY_CUTS and owner.phase == "closed") Set(store.named.cut, log.top) else Set(log.top)).oneOf()
    startPass(s, cut),
    nondet end = Set("answered", "taken", "open").oneOf()
    any { publish(end), confirms(end) },
    commits,
    nondet area = Set("block", "slot", "payload").oneOf()
    nondet part = PARTS.oneOf()
    any { succeeds(area, part), all { disk.hidden < HIDDEN, hides(area, part) } },
    all { disk.badEnds < BAD_ENDS, {
      nondet area = Set("block", "slot", "payload").oneOf()
      nondet part = PARTS.oneOf()
      nondet end = Set("error", "made up").oneOf()
      nondet granted = Set(true, false).oneOf()
      fails(area, part, end, granted)
    } },
    nondet a = disk.flying.oneOf()
    lands(a.of.place.area, a.of.data.n, a.of.place.part),
    certify, abandonPass, sendNext, resends, raises, opens, ends,
    nondet kind = Set("takeover", "restart", "attached").oneOf()
    starts(kind),
    nondet taken = Set(true, false).oneOf()
    clears(taken),
  }

  /// Each attempt that can still land on a block or a slot belongs to the last write that an owner sent there.
  val PlaceHasNoEarlierWrite =
    disk.flying.forall(a => a.of.place.area == "payload" or book.last.get(a.of.place) == write(a.of.data))
  /// The medium holds each durable block of the running tenure from the cut on, and each block that an earlier suffix
  /// keeps from the cut to its certified end, as its owner wrote it.
  val HistoryStands = {
    val earlier = store.chain.indices().forall(i => greater(store.chain[i].start, store.named.cut)
      .to(store.chain[i].certified - 1).forall(l => blockStands(store.chain[i].session, l)))
    earlier and (store.recorded implies
      greater(owner.start, store.named.cut).to(log.durable - 1).forall(l => blockStands(owner.session, l)))
  }
  val NamedSlotStands = store.named != NO_CHECKPOINT implies PARTS.forall(p => unitStands(p))
  /// Where the pool holds back each unit whose write ended badly, a live entry's unit holds its own payload.
  val PayloadStands = HOLDS_GRANTED implies work.live.forall(e =>
    PARTS.forall(p => (p == 2 and not(SPLIT)) or disk.medium.get(payloadAt(e.unit, p)).entry == e))
  /// A load gives an entry set that the lost tenure owes. A start that ends held gives the empty one.
  val LoadKeepsRecords = book.load.kept
  val LoadIsWhole = book.load.whole
  /// The rules that rest on an end of the earlier tenures' writes.
  val writesEnd = PlaceHasNoEarlierWrite and HistoryStands and NamedSlotStands and PayloadStands
    and LoadKeepsRecords and LoadIsWhole

  /// Each block, slot and payload unit is taken again behind the gates that the book reads, and no place has two
  /// commands with no terminal. For a block and a slot, no command of the tenure on the place lacks its posted success.
  /// The old block lies below a cut that the owner saw settle, and the slot is not the named one. The journal gets room
  /// over a block of the tenure and writes or publishes a slot again only while each command of the tenure on such a
  /// place ended in a posted success or is still out, and each record lies in the room that was granted. A payload unit
  /// is taken where no entry set of the tenure from its last durable block on has an entry on it.
  val SecondUseIsGated = book.gated and disk.out.forall(w => disk.out.forall(x => x == w or x.place != w.place))
  /// No command is out on a slot that the record names or that the store can still make it name.
  val NamedSlotIsNotWritten = disk.out.forall(w => w.place.area == "slot" implies
    (w.place.at != store.named.slot and store.late.forall(p => p.slot != w.place.at)))
  /// A block that goes out again holds the bytes of each attempt of it that can still land.
  val ResendHoldsTheSameBytes = book.same
  /// The four fields of a payload's header that a GET compares with the entry ahead of any byte.
  pure def sameHeader(found: Entry, e: Entry): bool =
    found.key == e.key and found.version == e.version and found.word == e.word and found.session == e.session
  pure val CHECKS_CHUNK = true
  /// The bytes that a GET of `e` answers with, 0 for a miss. The header's `bytes` stand for its table of checksums.
  def answer(e: Entry): int = {
    val header = disk.medium.get(payloadAt(e.unit, 1)).entry
    val chunk = disk.medium.get(payloadAt(e.unit, if (SPLIT) 2 else 1)).entry.bytes
    if (sameHeader(header, e) and (chunk == header.bytes or not(CHECKS_CHUNK))) chunk else 0
  }
  val HitIsOwn = work.live.forall(e => answer(e) == 0 or book.puts.contains({ ...e, bytes: answer(e) }))
  val LoadTakesItsOwn = book.load.own
  /// A load that does not end held gives an entry set that it owes, less the rows of each slot unit that it reports and
  /// that the medium lost. Where the last suffix misses its blocks from one above the certified end on, it can give the
  /// set ahead of that block. Rows that an earlier load lost with a unit are back where the unit stands again.
  val LossIsTold = book.load.told
  val InvalidationHolds = work.live.forall(e => not(book.acked.contains(name(e))))
  /// An entry that a load left out stays out of every load behind the record of that tenure's own suffix or behind a
  /// publication that the store took from it, answered or not. One that a load lost with a damaged unit of the named
  /// checkpoint can come back while the record names that checkpoint.
  val BarredStaysOut = book.load.shut
  val PublicationDropsEarlier =
    (running and store.named.session == owner.session) implies store.chain.length() == 0
  /// The rules that hold whatever becomes of the earlier tenures' writes.
  val checksHold = SecondUseIsGated and NamedSlotIsNotWritten and ResendHoldsTheSameBytes and HitIsOwn
    and LoadTakesItsOwn and LossIsTold and InvalidationHolds and BarredStaysOut and PublicationDropsEarlier
  val safety = writesEnd and checksHold
}
