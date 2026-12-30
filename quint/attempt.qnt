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
/// - A small fill is one command that carries its header and its bytes (`beginJoined`). It joins the open run, which
///   takes two members and goes to the device once, as one command (`send`). One terminal ends every member of a run
///   (`endRun`): a good one comes behind the landing of each member, a short one behind that of the members ahead of
///   its cut, a bad one behind any, and a short or a bad one fails every member's fill, which then publishes nothing.
///   A second fill is open beside the first, takes the id behind it and ends behind it.
///
/// CHECKSUM, a premise: two fills' bytes have two checksums, so a stored checksum tells old bytes from new.
/// PLACE, a premise: the unit of a run's member stays taken through the run's terminal. The searches of a joined
/// write take their steps from `joinedStep` of their case, which offers no `giveBack`, so they return no unit. They
/// run apart from the searches of `step`, which sends each command alone and opens one fill at a time.
/// A unit holds one checksummed chunk. A read changes nothing that a later step could depend on, so a run ends with its
/// first read. After the recovery only reads run.
module suffixAttempt {
  const BOUND: int
  import suffix(BOUND = BOUND, UNCERTIFIED = 4) as S from "./suffix"

  /// A header as the medium stores it: the key and the allocation it names, and the checksum of the fill's bytes.
  type Header = { key: int, id: int, sum: int }
  /// One write command of the fill with allocation `id`: its `part` is "bytes" or "header", or "whole" for both. A
  /// command of `inRun` 0 went to the device alone. The outstanding commands of one `inRun` above 0 are the members of
  /// one device command, and one of -1 is a member of the open run, which the device has not been given. An ended
  /// command below 0 was a member of the run of that number, and a short or a bad terminal ended it.
  type Command = { id: int, key: int, unit: int, part: str, inRun: int }
  /// An open fill, the count of the two parts it submitted, and whether a terminal failed it. Its allocation is the id
  /// its entry takes in the suffix.
  type Fill = { id: int, key: int, unit: int, sent: int, failed: bool }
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
  pure val NO_FILL = { id: 0, key: 0, unit: 0, sent: 0, failed: false }
  pure val NO_READ = { step: "none", id: 0, key: 0, unit: 0, header: BLANK, bytes: 0, out: NOTHING }

  /// The medium, by payload unit.
  var header: int -> Header
  var bytes: int -> int
  /// The outstanding commands, and those that ended, which the device can land again.
  var commands: Set[Command]
  var ended: Set[Command]
  /// Ghost: an ended command landed again.
  var broke: bool
  /// The tenure's memory: the open fill and a second one beside it, the allocations that count a write right, the free
  /// units, and the units that wait for slot service.
  var fill: Fill
  var second: Fill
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
    S::turn < BOUND, S::turn' = S::turn + 1, S::ev' = S::ev, S::prior' = S::prior, S::dropFloor' = S::dropFloor,
    S::sealedRecord' = S::sealedRecord, S::drainLoss' = S::drainLoss, S::damagedRead' = S::damagedRead, S::phase' = S::phase, S::sameLog,
    S::sameMedia, S::sameRecord, S::sameGhost, S::live' = S::live, S::ever' = S::ever, S::held' = S::held,
    S::payload' = S::payload,
  }
  action still = all { beside, S::nextId' = S::nextId }
  action keepDevice = all { header' = header, bytes' = bytes, commands' = commands, ended' = ended, broke' = broke }
  action keepUnits = all {
    fill' = fill, second' = second, right' = right, free' = free, waiting' = waiting, poisoned' = poisoned,
  }

  def idle: bool = read.step == "none"
  /// The filling tenure, the suffix's first, serves.
  def filling: bool = idle and S::session == 2 and S::phase == "serving" and not(poisoned)

  action init = all {
    S::init, header' = S::UNITS.mapBy(u => BLANK), bytes' = S::UNITS.mapBy(u => 0), commands' = Set(), ended' = Set(),
    broke' = false, fill' = NO_FILL, second' = NO_FILL, right' = Set(), free' = S::UNITS, waiting' = Set(),
    poisoned' = false, read' = NO_READ,
  }

  /// The right is counted ahead of the device's call, and for a command that joins the open run at the join.
  action submit(f: Fill, part: str, inRun: int): bool = all {
    commands' = commands.union(Set({ id: f.id, key: f.key, unit: f.unit, part: part, inRun: inRun })),
    right' = right.union(Set(f.id)), header' = header, bytes' = bytes, ended' = ended, broke' = broke,
    waiting' = waiting, poisoned' = poisoned, read' = read,
  }
  action begin(k: int, u: int): bool = all {
    filling, fill == NO_FILL, free.contains(u), S::live.forall(r => r.key != k), still,
    fill' = { id: S::nextId, key: k, unit: u, sent: 1, failed: false }, second' = second,
    submit({ id: S::nextId, key: k, unit: u, sent: 1, failed: false }, "bytes", 0), free' = free.exclude(Set(u)),
  }
  action sendHeader = all {
    filling, fill.sent == 1, still, fill' = { ...fill, sent: 2 }, second' = second, submit(fill, "header", 0),
    free' = free,
  }
  /// The members of the open run.
  def joined: Set[Command] = commands.filter(c => c.inRun == -1)
  /// A small fill begins: its one command carries both parts and joins the open run, which takes two members.
  /// Beside an open fill it takes the id behind the suffix's next.
  def small(k: int, u: int): Fill =
    { id: if (fill == NO_FILL) S::nextId else S::nextId + 1, key: k, unit: u, sent: 2, failed: false }
  action beginJoined(k: int, u: int): bool = all {
    filling, second == NO_FILL, free.contains(u), S::live.forall(r => r.key != k), fill.key != k,
    joined.size() < 2, still, fill' = if (fill == NO_FILL) small(k, u) else fill,
    second' = if (fill == NO_FILL) second else small(k, u), submit(small(k, u), "whole", -1),
    free' = free.exclude(Set(u)),
  }
  /// The open run goes to the device, once and as one command. Its number is the count of the tenure's commands.
  action send = all {
    filling, joined != Set(), still, header' = header, bytes' = bytes, ended' = ended, broke' = broke, keepUnits,
    commands' = commands.map(c => if (c.inRun == -1) { ...c, inRun: commands.union(ended).size() } else c),
    read' = read,
  }
  def lies(c: Command): bool =
    (c.part == "bytes" or header.get(c.unit) == headerOf(c.key, c.id))
      and (c.part == "header" or bytes.get(c.unit) == bytesOf(c.id))
  action write(c: Command): bool = all {
    header' = if (c.part == "bytes") header else header.set(c.unit, headerOf(c.key, c.id)),
    bytes' = if (c.part == "header") bytes else bytes.set(c.unit, bytesOf(c.id)),
  }
  action land(c: Command): bool = all {
    S::session == 2, read.step != "done", commands.union(ended).contains(c),
    commands.contains(c) implies c.inRun >= 0, not(lies(c)), still, write(c), commands' = commands, ended' = ended,
    broke' = (broke or ended.contains(c)), keepUnits, read' = read,
  }
  /// The terminal of a command that went alone.
  action terminal(c: Command): bool = {
    val last = commands.forall(o => o == c or o.id != c.id)
    all {
      filling, commands.contains(c), c.inRun == 0, still, write(c), commands' = commands.exclude(Set(c)),
      ended' = ended.union(Set(c)), broke' = broke, right' = if (last) right.exclude(Set(c.id)) else right,
      fill' = fill, second' = second, free' = free, waiting' = waiting, poisoned' = poisoned, read' = read,
    }
  }
  /// The members of the run of `c`, which one terminal ends.
  def members(c: Command): Set[Command] = commands.filter(o => o.inRun == c.inRun)
  /// A short or a bad terminal fails the fill of every member.
  def struck(f: Fill, c: Command, how: str): Fill =
    if (how != "good" and members(c).exists(o => o.id == f.id)) { ...f, failed: true } else f
  /// One terminal ends every member of a run (`end_run`): `how` is "good", "short" or "bad". A good terminal comes
  /// behind the landing of each member, a short one behind that of the members ahead of its cut, which lie below
  /// another member's unit, and a bad one behind any. A member is its fill's one command, so its right goes with the
  /// terminal.
  action endRun(c: Command, how: str): bool = all {
    filling, commands.contains(c), c.inRun > 0, still,
    members(c).forall(o => lies(o) or how == "bad" or (how == "short" and members(c).forall(m => m.unit <= o.unit))),
    commands' = commands.exclude(members(c)),
    ended' = ended.union(members(c).map(o => if (how == "good") o else { ...o, inRun: -o.inRun })),
    right' = right.exclude(members(c).map(o => o.id)), fill' = struck(fill, c, how),
    second' = struck(second, c, how), header' = header, bytes' = bytes, broke' = broke, free' = free,
    waiting' = waiting, poisoned' = poisoned, read' = read,
  }
  /// The ended fill takes its id with it, so no later fill has the same allocation. The second fill stands first
  /// behind the first one's end, and its id is the suffix's next.
  action abort = all {
    filling, fill != NO_FILL, beside, S::nextId' = S::nextId + 1, fill' = second, second' = NO_FILL,
    waiting' = waiting.union(Set({ unit: fill.unit, id: fill.id })), right' = right, free' = free, poisoned' = poisoned,
    keepDevice, read' = read,
  }
  /// Both parts are submitted and ended, no terminal failed the fill, and the fill's own right is gone; the right of
  /// an earlier allocation of the unit is not asked.
  action publish = all {
    filling, fill.sent == 2, commands.forall(c => c.id != fill.id), not(right.contains(fill.id)), not(fill.failed),
    S::fits({ kind: "ins", key: fill.key, unit: fill.unit, id: fill.id, old: 0, oldUnit: 0, split: false }),
    S::fill(fill.key, fill.unit, false), fill' = second, second' = NO_FILL, right' = right, free' = free,
    waiting' = waiting, poisoned' = poisoned, keepDevice, read' = read,
  }
  action remove(k: int): bool = {
    nondet r = S::live.filter(x => x.key == k).oneOf()
    all {
      filling, S::evict(r),
      S::fits({ kind: "rem", key: r.key, unit: r.unit, id: 0, old: r.id, oldUnit: r.unit, split: false }),
      waiting' = waiting.union(Set({ unit: r.unit, id: r.id })), fill' = fill, second' = second, right' = right,
      free' = free, poisoned' = poisoned, keepDevice, read' = read,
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
      waiting' = if (countedAtReturn) waiting else waiting.exclude(Set(w)), fill' = fill, second' = second,
      right' = right, keepDevice, read' = read,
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
  action forget = all {
    fill' = NO_FILL, second' = NO_FILL, right' = Set(), free' = Set(), waiting' = Set(), poisoned' = poisoned,
  }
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
  /// The two questions of a read, asked of its buffer, and what it hands off.
  val named = read.header.key == read.key and read.header.id == read.id
  val summed = read.header.sum == checksum(read.bytes)
  val handed = read.bytes
  action answer = all {
    read.step == "taken", still, keepUnits, keepDevice,
    read' = { ...read, step: "done", out: if (named and summed) handed else NOTHING },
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
  /// While the filling tenure serves, each unit is free, an open fill's, a live entry's or waiting for slot service,
  /// and a unit held for a REMOVE whose block is not durable is waiting.
  val OneHolder = (S::session == 2 and S::phase == "serving") implies S::UNITS.forall(u =>
    count(free.contains(u)) + count(fill.unit == u) + count(second.unit == u) + count(S::live.exists(r => r.unit == u))
      + count(waiting.exists(w => w.unit == u)) == 1 and (S::held.contains(u) implies waiting.exists(w => w.unit == u)))
  val attemptSafety = S::safety and ReturnMeetsNoRight and FreeHoldsNoCommand and StaleAttemptServesNoHit
    and KeptContractKeepsEntry and OneHolder
  /// One terminal ends every member of a run: no member is outstanding beside an ended one.
  val RunEndsWhole =
    commands.forall(c => c.inRun <= 0 or ended.forall(o => o.inRun != c.inRun and o.inRun != -c.inRun))
  /// A short or a bad terminal fails every member of its run: the member's open fill is failed, and no entry is its.
  val FailedRunFailsEveryMember = ended.forall(c => c.inRun >= 0 or
    (S::ever.forall(r => r.id != c.id) and Set(fill, second).forall(f => f.id != c.id or f.failed)))
  /// No fill publishes ahead of the terminal of the run that carries it: while the filling tenure serves, no command
  /// of an entry's allocation is with the device or in the open run.
  val PublishedBehindItsRun = (S::session == 2 and S::phase == "serving") implies
    S::live.forall(r => commands.forall(c => c.id != r.id))

  val served = read.step == "done" and read.out != NOTHING
  /// The allocation has a live entry.
  def published(id: int): bool = S::live.exists(r => r.id == id)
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
