/// A stale write attempt at a payload unit that one tenure freed and reused (P1, P5). The suffix model holds the
/// records, the index entries and the recovery; this module holds what that model does in one step at a fill: the
/// commands of a fill, the bytes on the medium, the write right, the units that wait for slot service, and a read.
/// - A fill submits the command of its bytes (`begin`), then the command of its header (`sendHeader`); each ends at its
///   `terminal`, and behind both the fill publishes its entry (`publish`, the suffix's INSERT append). The fill can end
///   without an entry at every point behind its first submission (`abort`), with none, one or both commands ended.
/// - A command's bytes land at its terminal or ahead of it (`land`). A device that breaks its contract lands them again
///   behind the terminal, until the successor's fence.
/// - A write right belongs to one allocation: the fill's first command counts it, and the last terminal of that fill's
///   commands takes it away. A fill publishes with its own right gone. A unit waits for slot service behind an abort or
///   a removal (`remove`, the suffix's REMOVE append), under the allocation that held it, and `giveBack` frees it once no
///   removal of its entry waits for a durable block and no right of that allocation is counted. An aborted fill wrote no
///   record, so its unit waits for the right alone.
/// - The right is read twice on the way to the free unit: slot service passes over a unit whose allocation counts one,
///   and the return itself checks again and fails closed, which poisons the pool's gate and leaves the unit out.
/// - A read takes the unit's header and bytes into a buffer (`take`), asks both questions of that buffer and hands off
///   that buffer's bytes or nothing (`answer`): whether the header names the entry, by key and allocation, and whether the
///   bytes have the checksum that the header stores. The read is one full buffer: it holds one well-formed header image,
///   of the entry's own fill or of another one, and the one chunk behind it.
/// - `recover` is the suffix's recovery behind a fence that ends every command. It installs entries from the records and
///   reads no payload, so it can install an entry whose unit holds another attempt's bytes; the read refuses those.
///
/// CHECKSUM, a premise: two fills' bytes have two checksums, so a stored checksum tells old bytes from new.
/// A unit holds one checksummed chunk, and one fill is open at a time. A read changes nothing that a later step could
/// depend on, so a run ends with its first read. After the recovery only reads run.
module suffixAttempt {
  const BOUND: int
  import suffix(BOUND = BOUND, UNCERTIFIED = 4) as S from "./suffix"

  /// A header as the medium stores it: the key and the allocation it names, and the checksum of the fill's bytes.
  type Header = { key: int, id: int, sum: int }
  /// One write command of the fill with allocation `id`: its `part` is "bytes" or "header".
  type Command = { id: int, key: int, unit: int, part: str }
  /// The open fill and the count of commands it submitted. Its allocation is the id its entry takes in the suffix.
  type Fill = { id: int, key: int, unit: int, sent: int }
  /// A `unit` that waits for slot service, and the allocation `id` that held it: an ended fill's or a removed entry's.
  type Waiting = { unit: int, id: int }
  /// A read of the entry `id` of `key` on `unit`: its `step` is "none", "taken" or "done", `header` and `bytes` are its
  /// buffer, and `out` is what it handed off.
  type Read = { step: str, id: int, key: int, unit: int, header: Header, bytes: int, out: int }

  /// The bytes that the fill with allocation `id` writes. Ids, bytes and checksums share no number.
  pure def bytesOf(id: int): int = 10 + id
  pure def checksum(bytes: int): int = 100 + bytes
  pure def headerOf(key: int, id: int): Header = { key: key, id: id, sum: checksum(bytesOf(id)) }
  pure val NOTHING = 0
  pure val BLANK = { key: 0, id: 0, sum: 0 }
  pure val NO_FILL = { id: 0, key: 0, unit: 0, sent: 0 }
  pure val NO_READ = { step: "none", id: 0, key: 0, unit: 0, header: BLANK, bytes: 0, out: NOTHING }

  /// The medium, by payload unit.
  var header: int -> Header
  var bytes: int -> int
  /// The outstanding commands, and those that ended, which the device can land again.
  var commands: Set[Command]
  var ended: Set[Command]
  /// Ghost: an ended command landed again.
  var broke: bool
  /// The tenure's memory: the open fill, the allocations that count a write right, the free units, and the units that
  /// wait for slot service.
  var fill: Fill
  var right: Set[int]
  var free: Set[int]
  var waiting: Set[Waiting]
  /// The return met a counted right and failed closed, which ends the run.
  var poisoned: bool
  var read: Read

  /// The steps of a run: the suffix model's count, which the actions of this module raise as well.
  val turn = S::turn

  /// A step of this module over the suffix's state, which leaves everything but the count of steps and the next id.
  action beside = all {
    S::turn < BOUND, S::turn' = S::turn + 1, S::ev' = S::ev, S::prior' = S::prior,
    S::session' = S::session, S::live' = S::live, S::ever' = S::ever, S::lsnHead' = S::lsnHead,
    S::open' = S::open, S::reserved' = S::reserved, S::capacity' = S::capacity, S::start' = S::start,
    S::region' = S::region, S::pending' = S::pending, S::replaced' = S::replaced, S::durable' = S::durable,
    S::certified' = S::certified, S::chain' = S::chain, S::owed' = S::owed, S::applied' = S::applied, S::departed' = S::departed,
    S::origin' = S::origin, S::ring' = S::ring, S::seenFloor' = S::seenFloor, S::stray' = S::stray, S::hidden' = S::hidden, S::askedCut' = S::askedCut,
    S::askedBase' = S::askedBase, S::askedRaises' = S::askedRaises, S::askedLanded' = S::askedLanded,
    S::damagedRead' = S::damagedRead, S::cut' = S::cut, S::base' = S::base, S::named' = S::named,
    S::passCut' = S::passCut, S::passBase' = S::passBase,
    S::held' = S::held, S::payload' = S::payload, S::liveAt' = S::liveAt, S::durableLive' = S::durableLive,
    S::before' = S::before, S::removedIds' = S::removedIds, S::tombAt' = S::tombAt, S::insAt' = S::insAt,
    S::damagedLsns' = S::damagedLsns, S::drainPublished' = S::drainPublished, S::dropFloor' = S::dropFloor,
    S::sealedRecord' = S::sealedRecord, S::drainLoss' = S::drainLoss,
    S::missed' = S::missed, S::gone' = S::gone,
    S::phase' = S::phase, S::recovered' = S::recovered, S::damage' = S::damage, S::conflict' = S::conflict,
    S::excludedIds' = S::excludedIds, S::supersededIds' = S::supersededIds, S::droppedIds' = S::droppedIds,
  }
  action still = all { beside, S::nextId' = S::nextId }
  action keepDevice = all { header' = header, bytes' = bytes, commands' = commands, ended' = ended, broke' = broke }
  action keepUnits = all { fill' = fill, right' = right, free' = free, waiting' = waiting, poisoned' = poisoned }

  def idle: bool = read.step == "none"
  /// The filling tenure, the suffix's first, serves.
  def filling: bool = idle and S::session == 2 and S::phase == "serving" and not(poisoned)

  action init = all {
    S::init, header' = S::UNITS.mapBy(u => BLANK), bytes' = S::UNITS.mapBy(u => 0), commands' = Set(), ended' = Set(),
    broke' = false, fill' = NO_FILL, right' = Set(), free' = S::UNITS, waiting' = Set(),
    poisoned' = false, read' = NO_READ,
  }

  /// The right is counted ahead of the device's call.
  action submit(f: Fill, part: str): bool = all {
    fill' = { ...f, sent: f.sent + 1 },
    commands' = commands.union(Set({ id: f.id, key: f.key, unit: f.unit, part: part })),
    right' = right.union(Set(f.id)), header' = header, bytes' = bytes, ended' = ended, broke' = broke,
    waiting' = waiting, poisoned' = poisoned, read' = read,
  }
  action begin(k: int, u: int): bool = all {
    filling, fill == NO_FILL, free.contains(u), S::live.forall(r => r.key != k), still,
    submit({ id: S::nextId, key: k, unit: u, sent: 0 }, "bytes"), free' = free.exclude(Set(u)),
  }
  action sendHeader = all { filling, fill.sent == 1, still, submit(fill, "header"), free' = free }
  def lies(c: Command): bool =
    if (c.part == "header") header.get(c.unit) == headerOf(c.key, c.id) else bytes.get(c.unit) == bytesOf(c.id)
  action write(c: Command): bool = all {
    header' = if (c.part == "header") header.set(c.unit, headerOf(c.key, c.id)) else header,
    bytes' = if (c.part == "bytes") bytes.set(c.unit, bytesOf(c.id)) else bytes,
  }
  action land(c: Command): bool = all {
    S::session == 2, read.step != "done", commands.union(ended).contains(c), not(lies(c)), still, write(c),
    commands' = commands, ended' = ended, broke' = (broke or ended.contains(c)), keepUnits, read' = read,
  }
  action terminal(c: Command): bool = {
    val last = commands.forall(o => o == c or o.id != c.id)
    all {
      filling, commands.contains(c), still, write(c), commands' = commands.exclude(Set(c)),
      ended' = ended.union(Set(c)), broke' = broke, right' = if (last) right.exclude(Set(c.id)) else right,
      fill' = fill, free' = free, waiting' = waiting, poisoned' = poisoned, read' = read,
    }
  }
  /// The ended fill takes its id with it, so no later fill has the same allocation.
  action abort = all {
    filling, fill != NO_FILL, beside, S::nextId' = S::nextId + 1, fill' = NO_FILL,
    waiting' = waiting.union(Set({ unit: fill.unit, id: fill.id })), right' = right, free' = free, poisoned' = poisoned,
    keepDevice, read' = read,
  }
  /// Both commands ended, and the fill's own right is gone; the right of an earlier allocation of the unit is not asked.
  action publish = all {
    filling, fill.sent == 2, commands.forall(c => c.id != fill.id), not(right.contains(fill.id)),
    S::fits({ kind: "ins", key: fill.key, unit: fill.unit, id: fill.id, old: 0, oldUnit: 0, split: false }),
    S::fill(fill.key, fill.unit, false), fill' = NO_FILL, right' = right, free' = free, waiting' = waiting,
    poisoned' = poisoned, keepDevice, read' = read,
  }
  action remove(k: int): bool = {
    nondet r = S::live.filter(x => x.key == k).oneOf()
    all {
      filling, S::evict(r),
      S::fits({ kind: "rem", key: r.key, unit: r.unit, id: 0, old: r.id, oldUnit: r.unit, split: false }),
      waiting' = waiting.union(Set({ unit: r.unit, id: r.id })), fill' = fill, right' = right, free' = free,
      poisoned' = poisoned, keepDevice, read' = read,
    }
  }
  /// Slot service visits a waiting unit (`counted`) and returns it, and the return checks the right again
  /// (`countedAtReturn`).
  action giveBack(u: int): bool = {
    nondet w = waiting.filter(w => w.unit == u).oneOf()
    val counted = right.contains(w.id)
    val countedAtReturn = right.contains(w.id)
    all {
      filling, not(S::held.contains(u)), not(counted), still, poisoned' = countedAtReturn,
      free' = if (countedAtReturn) free else free.union(Set(u)),
      waiting' = if (countedAtReturn) waiting else waiting.exclude(Set(w)), fill' = fill, right' = right, keepDevice,
      read' = read,
    }
  }

  /// The suffix alone, while the filling tenure runs; `blockLands` runs behind its loss too.
  action ofSuffix = all { keepUnits, keepDevice, read' = read }
  action seal = all { filling, S::seal, ofSuffix }
  action blockLands = { nondet b = S::pending.oneOf() all { idle, S::session == 2, S::land(b), ofSuffix } }
  action blockDone = { nondet b = S::pending.oneOf() all { filling, S::complete(b), ofSuffix } }
  action capture = all { filling, S::publish, ofSuffix }
  action extend = all { filling, S::extend, ofSuffix }

  /// The tenure's memory ends with its host, and its commands stay with the device until the fence.
  action forget = all { fill' = NO_FILL, right' = Set(), free' = Set(), waiting' = Set(), poisoned' = poisoned }
  action lose = all { filling, S::lose, forget, keepDevice, read' = read }
  action recover = all {
    S::session == 2, S::recover, forget, header' = header, bytes' = bytes, commands' = Set(), ended' = Set(),
    broke' = broke, read' = read,
  }

  /// The lookup of `k` finds its entry, and the device's one read fills the buffer.
  action take(k: int): bool = {
    nondet r = S::live.filter(x => x.key == k).oneOf()
    all {
      idle, S::phase == "serving", still, keepUnits, keepDevice,
      read' = { step: "taken", id: r.id, key: r.key, unit: r.unit, header: header.get(r.unit), bytes: bytes.get(r.unit),
        out: NOTHING },
    }
  }
  action answer = {
    val named = read.header.key == read.key and read.header.id == read.id
    val summed = read.header.sum == checksum(read.bytes)
    val handed = read.bytes
    all {
      read.step == "taken", still, keepUnits, keepDevice,
      read' = { ...read, step: "done", out: if (named and summed) handed else NOTHING },
    }
  }

  action step = any {
    nondet k = S::KEYS.oneOf()
    nondet u = S::UNITS.oneOf()
    begin(k, u),
    nondet k = S::KEYS.oneOf()
    any { remove(k), take(k) },
    nondet u = S::UNITS.oneOf()
    giveBack(u),
    nondet c = commands.oneOf()
    terminal(c),
    nondet c = commands.union(ended).oneOf()
    land(c),
    sendHeader, abort, publish, seal, blockLands, blockDone, capture, extend, lose, recover, answer,
  }

  /// No visit of slot service passes a unit to the return while its allocation counts a write right.
  val ReturnMeetsNoRight = not(poisoned)
  /// No unit is free while a command on it is outstanding.
  val FreeHoldsNoCommand = commands.forall(c => not(free.contains(c.unit)))
  /// A read hands off the bytes that the entry's own fill wrote, or nothing: no landing of an earlier attempt is served
  /// as the content of the unit's later entry, in the filling tenure or in the one that recovered the entry.
  val StaleAttemptServesNoHit = read.step == "done" implies Set(NOTHING, bytesOf(read.id)).contains(read.out)
  /// While the device keeps its contract, the unit of a live entry holds the entry's own header and bytes.
  val KeptContractKeepsEntry = not(broke) implies
    S::live.forall(r => header.get(r.unit) == headerOf(r.key, r.id) and bytes.get(r.unit) == bytesOf(r.id))
  pure def count(b: bool): int = if (b) 1 else 0
  /// While the filling tenure serves, each unit is free, the open fill's, a live entry's or waiting for slot service, and
  /// a unit held for a REMOVE whose block is not durable is waiting.
  val OneHolder = (S::session == 2 and S::phase == "serving") implies S::UNITS.forall(u =>
    count(free.contains(u)) + count(fill.unit == u) + count(S::live.exists(r => r.unit == u))
      + count(waiting.exists(w => w.unit == u)) == 1 and (S::held.contains(u) implies waiting.exists(w => w.unit == u)))
  val attemptSafety = S::safety and ReturnMeetsNoRight and FreeHoldsNoCommand and StaleAttemptServesNoHit
    and KeptContractKeepsEntry and OneHolder

  val served = read.step == "done" and read.out != NOTHING
  val refused = read.step == "done" and read.out == NOTHING
  /// The buffer holds the entry's own header over the bytes of another fill.
  val oldBytes = read.header == headerOf(read.key, read.id) and read.bytes != bytesOf(read.id)
  /// The buffer holds the header and the bytes of one other fill of the entry's key.
  val oldHeader = read.header.key == read.key and read.header.id != read.id and read.header.sum == checksum(read.bytes)
  /// The filling tenure serves an entry from a unit that an earlier attempt wrote.
  val neverFreshHit = not(served and ended.exists(c => c.unit == read.unit and c.id != read.id))
  val neverRecoveredHit = not(served and S::session > 2)
  val neverOldBytesRefused = not(refused and oldBytes and S::session == 2)
  val neverOldHeaderRefused = not(refused and oldHeader and S::session == 2)
  /// A recovery installs an entry whose unit holds another fill's bytes, and the read of it hands off nothing.
  val neverRecoveredOldBytesRefused = not(refused and oldBytes and S::session > 2)
}
