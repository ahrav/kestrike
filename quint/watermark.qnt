/// The store client's watermark over one shard record: one client process at a time, restarted from its durable
/// log, one other writer, and a store whose replies follow its contract or one of the kill arms. A record value `e`
/// stands for the record's `(g, E)` in its order: the attempt counter at the first generation, and ten plus the
/// attempt counter after the one flip. Version `v` of the record is the `v`-th committed value, up to five
/// versions. Each step is one client call, one store event or one host event. A record also names a checkpoint or
/// none: `at` is the record value of the session that captured it and `n` its capture number, 0 for none. A tenure
/// activated a capturing session whose attempt counter is above zero. The
/// client adopts the checkpoint its own acknowledged write names as a floor, which its log holds, and keeps the
/// checkpoint the last admitted result named with that result's value, which its log holds beside the mark: a
/// process that starts from the log holds its predecessor's last observation. A log that holds the marks and no
/// observation, as a build that wrote none left it, starts a process with none. The drop is the client's
/// exact-version write that clears
/// the named checkpoint of an activated session and keeps the record's value.
module watermark {
  const BOUND: int
  type Mark = {ver: int, e: int}
  type Ck = {at: int, n: int}
  /// A call's result: the version, the value and the checkpoint the record names.
  type Got = {ver: int, e: int, ck: Ck}
  /// A floor is the checkpoint the client's own acknowledged write named and the value `e` of that write's record.
  /// The floor binds results of the generation of `e`.
  type Floor = {ck: Ck, e: int}
  /// An observation is the checkpoint the last admitted result named and the value `e` of that result's record.
  type Seen = {ck: Ck, e: int}
  type Event = {act: str, res: str}
  /// The committed values, oldest first: version `v` holds `hist[v - 1]`.
  var hist: List[int]
  /// The checkpoint each committed version names: version `v` names `cks[v - 1]`.
  var cks: List[Ck]
  /// The floor the client adopted from its own acknowledged writes, and the one the host's log holds.
  var floor: Floor
  var logFloor: Floor
  /// The observation of the last admitted result, which the client process keeps and its log holds, the one the
  /// host's log holds, and the process's value before the last judged call.
  var pres: Seen
  var logPres: Seen
  var was: Seen
  /// Whether this client process holds an observation, whether the host's log holds one, and whether the process
  /// held one before the last judged call. A process that holds the observation of a result naming no checkpoint
  /// holds that record's value in its mark as a floor for later names.
  var obs: bool
  var logObs: bool
  var had: bool
  /// Whether the last step was a client write that the store applied.
  var grew: bool
  /// The mark the client held before the last judged call; version 0 stands for none.
  var under: Mark
  /// The result the last call judged; version 0 stands for none.
  var seen: Got
  /// The watermark the client process checks results against; version 0 stands for no mark.
  var mark: Mark
  /// The watermark the host's log holds.
  var logMark: Mark
  var logFails: bool
  /// Whether a record that fails leaves its new slot in the log: the slot is written, and its sync answers an error.
  var unsynced: bool
  var withdrawn: bool
  /// The value the client's last acknowledged read or write returned; version 0 stands for none.
  var held: Got
  /// Every value a call returned, with the mark the client held before the call, the checkpoint the value names
  /// and whether the call was the client's own write.
  var adopted: Set[(Mark, Mark, Ck, bool)]
  /// The calls that reached the store while the client was withdrawn.
  var late: int
  var ev: Event
  var turn: int
  pure val VERSIONS = 5
  pure val NONE: Mark = {ver: 0, e: 0}
  pure val UNNAMED: Ck = {at: 0, n: 0}
  pure val NOFLOOR: Floor = {ck: UNNAMED, e: 0}
  pure val UNSEEN: Seen = {ck: UNNAMED, e: 0}
  pure val UNHELD: Got = {ver: 0, e: 0, ck: UNNAMED}
  /// The value of the record a flip writes.
  pure val FLIPPED = 10
  def current: Got = {ver: hist.length(), e: hist[hist.length() - 1], ck: cks[hist.length() - 1]}
  /// Whether checkpoint `a` is older than `b`: an earlier capturing session, or an earlier capture of the same one.
  pure def older(a: Ck, b: Ck): bool = a.at < b.at or (a.at == b.at and a.n < b.n)
  /// Whether record values `a` and `b` are of one generation.
  pure def sameGeneration(a: int, b: int): bool = (a >= FLIPPED) == (b >= FLIPPED)
  /// Whether a tenure activated the session of record value `a`: its attempt counter is above zero.
  pure def activated(a: int): bool = a != 0 and a != FLIPPED
  /// Whether a record of value `e` that names no checkpoint is a clear of checkpoint `c`: a tenure activated the
  /// capturing session, and `e` is of that session's generation and above its value.
  pure def clears(c: Ck, e: int): bool = activated(c.at) and sameGeneration(e, c.at) and e > c.at
  /// Whether a result falls beneath the floor `f`: at the generation of the record whose write adopted the floor it
  /// names an older checkpoint, or it names none and is no clear of the floor's checkpoint.
  def beneath(got: Got, f: Floor): bool = {
    val early = got.ck.n == 0 and not(clears(f.ck, got.e))
    f.ck.n > 0 and sameGeneration(got.e, f.e) and ((got.ck.n > 0 and older(got.ck, f.ck)) or early)
  }
  /// Whether a result's version rose above the mark `m` by more than its value did. Within one generation each
  /// commit raises the version by one and the value by at most one, and the commit that clears a checkpoint keeps
  /// the value, so a clear behind a named record at `m` stands at such a version.
  pure def stepped(got: Got, m: Mark): bool = got.ver - m.ver > got.e - m.e
  /// Whether a result that names no checkpoint contradicts the named observation `p` of the process, under the
  /// mark `m` of that observation: it stands at the marked version and value, or above the mark at the generation
  /// of the observed record as no stepped clear of the observed checkpoint.
  def erased(got: Got, p: Seen, m: Mark): bool = {
    val conflicts = got.ver == m.ver and got.e == m.e
    val cleared = stepped(got, m) and clears(p.ck, got.e)
    val unclear = got.ver > m.ver and got.e >= m.e and sameGeneration(got.e, p.e) and not(cleared)
    p.ck.n > 0 and got.ck.n == 0 and (conflicts or unclear)
  }
  /// Whether a result that names a checkpoint falls beneath the unnamed record the process last observed, under the
  /// mark `m` of that observation: it stands above the mark and its capturing value lies below the observed
  /// record's value `m.e`. `o` is whether the process has observed a record.
  def renamed(got: Got, p: Seen, m: Mark, o: bool): bool =
    o and p.ck.n == 0 and got.ck.n > 0 and got.ver > m.ver and got.e >= m.e and got.ck.at < m.e
  /// The floor after the client's own acknowledged write: the checkpoint it names with the write's value, or the
  /// floor kept.
  def adopting(got: Got, f: Floor): Floor = if (got.ck.n > 0) {ck: got.ck, e: got.e} else f
  /// Whether a result regresses below `m`: a lower version, a lower value, or the same version with another value.
  def below(r: Mark, m: Mark): bool = {
    val reused = r.ver == m.ver and r.e != m.e
    m.ver > 0 and (r.ver < m.ver or r.e < m.e or reused)
  }
  action init = all {
    hist' = [0], mark' = NONE, logMark' = NONE, logFails' = false, unsynced' = false, withdrawn' = false,
    held' = UNHELD, adopted' = Set(), late' = 0, ev' = {act: "init", res: ""}, turn' = 0,
    cks' = [UNNAMED], floor' = NOFLOOR, logFloor' = NOFLOOR, seen' = UNHELD, pres' = UNSEEN, was' = UNSEEN,
    under' = NONE, obs' = false, had' = false, grew' = false, logPres' = UNSEEN, logObs' = false
  }
  action tick = all {turn < BOUND, turn' = turn + 1}
  action unchangedStore = all { hist' = hist, cks' = cks }
  /// A step that judges no result keeps the floor, its record, the observation and its record.
  action unjudgedBehind(applied: bool): bool = all {
    floor' = floor, logFloor' = logFloor, seen' = UNHELD, pres' = pres, was' = UNSEEN, under' = NONE,
    obs' = obs, had' = false, grew' = applied, logPres' = logPres, logObs' = logObs
  }
  action unjudged = unjudgedBehind(false)
  action unchangedHost = all { logFails' = logFails, unsynced' = unsynced }
  /// `late` after a call that reaches the store: the call counts when the client is withdrawn.
  def reached: int = if (withdrawn) late + 1 else late
  /// A call of a withdrawn client returns at the client and reaches no store.
  action refuseWithdrawn(act: str): bool = all {
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = late,
    ev' = {act: act, res: "Withdrawn"}, unchangedStore, unchangedHost, unjudged
  }
  /// The client takes the result `got` of a read or, with `own`, of its own acknowledged write. The checkpoint
  /// checks run ahead of the mark's: a result beneath the floor or against the observed checkpoint, and a
  /// regression, each withdraw it. Its own write adopts the checkpoint it names. A raised mark or floor, and an
  /// observation that differs from the one the process holds or is its first, is recorded in the log before the
  /// value returns; a failed record withdraws it. Where the record fails at its sync, the log can hold the new slot
  /// for the next start all the same (`unsynced`), though no call returned the value.
  action take(act: str, got: Got, own: bool): bool = taken(act, got, own, false)
  action taken(act: str, got: Got, own: bool, applied: bool): bool = {
    val r = {ver: got.ver, e: got.e}
    val regresses = below(r, mark)
    val falls = beneath(got, floor) or erased(got, pres, mark) or renamed(got, pres, mark, obs)
    val adopts = if (own) adopting(got, floor) else floor
    val noted = {ck: got.ck, e: got.e}
    val observes = noted != pres or not(obs)
    val raised = not(regresses) and not(falls) and (r != mark or adopts != floor or observes)
    val synced = not(raised) or not(logFails)
    val logged = synced or unsynced
    val refused = regresses or falls or not(synced)
    val withdraws = refused
    all {
      mark' = if (regresses or falls) mark else r,
      floor' = if (regresses or falls) floor else adopts,
      logMark' = if (raised and logged) r else logMark,
      logFloor' = if (raised and logged) adopts else logFloor,
      logPres' = if (raised and logged) noted else logPres,
      logObs' = if (raised and logged) true else logObs,
      withdrawn' = withdraws,
      held' = if (refused) held else got,
      adopted' = if (refused) adopted else adopted.union(Set((r, mark, got.ck, own))),
      late' = reached, unchangedHost, seen' = got,
      pres' = if (refused) pres else noted, was' = pres,
      under' = mark, obs' = if (refused) obs else true, had' = obs, grew' = applied,
      ev' = {act: act,
        res: if (falls) "Checkpoint" else if (regresses) "Regression" else if (not(synced)) "Log" else "Ok"}
    }
  }
  /// A read that returns the record's current value.
  action readPass = all {
    tick,
    if (withdrawn) refuseWithdrawn("readPass") else all { take("readPass", current, false), unchangedStore }
  }
  /// A read that misses the last commit and returns the previous version.
  action readStale = all {
    tick, hist.length() >= 2,
    if (withdrawn) refuseWithdrawn("readStale")
    else all {
      take("readStale", {ver: hist.length() - 1, e: hist[hist.length() - 2], ck: cks[hist.length() - 2]}, false),
      unchangedStore
    }
  }
  /// A read that returns no value.
  action readUnavailable = all {
    tick,
    if (withdrawn) refuseWithdrawn("readUnavailable") else all {
      mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = reached,
      ev' = {act: "readUnavailable", res: "Unavailable"}, unchangedStore, unchangedHost, unjudged
    }
  }
  /// The client's exact-version write of the value `e` and the checkpoint `ck` over the value it holds, expecting
  /// that value's version. `applies` is whether the store commits it and `acks` whether the store acknowledges a
  /// commit at the version after its current one. An acknowledged version at or below the mark, or other than the
  /// one after the expected version, is a regression.
  action write(act: str, applies: bool, acks: bool, e: int, ck: Ck): bool = {
    val acked = hist.length() + 1
    val result = {ver: acked, e: e, ck: ck}
    val misreported = acked <= mark.ver or acked != held.ver + 1
    all {
      tick, held.ver > 0, hist.length() < VERSIONS,
      if (withdrawn) refuseWithdrawn(act) else all {
        hist' = if (applies) hist.append(e) else hist,
        cks' = if (applies) cks.append(ck) else cks,
        if (not(acks)) all {
          mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = reached,
          unchangedHost, unjudgedBehind(applies), ev' = {act: act, res: "Unknown"}
        } else if (misreported) all {
          mark' = mark, logMark' = logMark, withdrawn' = true, held' = held, adopted' = adopted, late' = reached,
          unchangedHost, unjudgedBehind(applies), ev' = {act: act, res: "Regression"}
        } else taken(act, result, true, applies)
      }
    }
  }
  /// The client's bump of the value it holds: the next attempt, with the checkpoint the held value names.
  action bump(act: str, applies: bool, acks: bool): bool = write(act, applies, acks, held.e + 1, held.ck)
  /// The drop: the client's exact-version write that clears the checkpoint the held value names and keeps the
  /// value. The held record's value is a clear of that checkpoint: a tenure activated the capturing session, and
  /// the refusing tenure holds a value of its generation above it.
  action drop(act: str, applies: bool, acks: bool): bool = {
    val kept = held.e
    all { held.ck.n > 0, clears(held.ck, held.e), write(act, applies, acks, kept, UNNAMED) }
  }
  /// The store follows its contract: the write commits when the record is at the expected version.
  action bumpPass = if (withdrawn or hist.length() == held.ver) bump("bumpPass", true, true) else all {
    tick, held.ver > 0, hist.length() < VERSIONS,
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = reached,
    ev' = {act: "bumpPass", res: "Refused"}, unchangedStore, unchangedHost, unjudged
  }
  /// The drop under the store's contract: it commits when the record is at the expected version.
  action dropPass = if (withdrawn or hist.length() == held.ver) drop("dropPass", true, true) else all {
    tick, held.ver > 0, hist.length() < VERSIONS, held.ck.n > 0, clears(held.ck, held.e),
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = reached,
    ev' = {act: "dropPass", res: "Refused"}, unchangedStore, unchangedHost, unjudged
  }
  /// The drop's reply is lost after the write commits under its condition.
  action dropTimeoutCommit = drop("dropTimeoutCommit", hist.length() == held.ver, false)
  /// Kill arm: the store acknowledges the write and never applies it.
  action bumpLost = bump("bumpLost", false, true)
  /// Kill arm: the store applies the write whether or not the record is at the expected version.
  action bumpDoubleWin = bump("bumpDoubleWin", true, true)
  /// The reply is lost after the write commits under its condition.
  action bumpTimeoutCommit = bump("bumpTimeoutCommit", hist.length() == held.ver, false)
  /// The reply is lost and the write does not commit.
  action bumpTimeoutNoCommit = bump("bumpTimeoutNoCommit", false, false)
  /// Another writer commits the next attempt.
  action other = all {
    tick, hist.length() < VERSIONS,
    hist' = hist.append(hist[hist.length() - 1] + 1), cks' = cks.append(cks[hist.length() - 1]),
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = late,
    ev' = {act: "other", res: ""}, unchangedHost, unjudged
  }
  /// Another writer replaces the record and keeps its attempt counter.
  action otherKeeps = all {
    tick, hist.length() < VERSIONS,
    hist' = hist.append(hist[hist.length() - 1]), cks' = cks.append(cks[hist.length() - 1]),
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = late,
    ev' = {act: "otherKeeps", res: ""}, unchangedHost, unjudged
  }
  /// Another writer's replace of the record with the checkpoint `ck` at the record's value.
  action otherNames(act: str, ck: Ck): bool = all {
    tick, hist.length() < VERSIONS,
    hist' = hist.append(hist[hist.length() - 1]), cks' = cks.append(ck),
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = late,
    ev' = {act: act, res: ""}, unchangedHost, unjudged
  }
  /// The owner publishes its next capture: the record names a checkpoint of the record's value, one capture above
  /// every checkpoint a version named.
  action otherPublishes = otherNames("otherPublishes",
    {at: hist[hist.length() - 1], n: cks.foldl(0, (most, c) => if (c.n > most) c.n else most) + 1})
  /// Another tenure's drop: its record is a clear of the checkpoint it names.
  action otherDrops = all {
    cks[hist.length() - 1].n > 0, clears(cks[hist.length() - 1], hist[hist.length() - 1]),
    otherNames("otherDrops", UNNAMED)
  }
  /// Kill arm: the record loses a checkpoint that its value is no clear of: one its own value's session
  /// captured, one of a session at attempt counter zero, or one of an earlier generation.
  action otherClearsEarly = all {
    cks[hist.length() - 1].n > 0, not(clears(cks[hist.length() - 1], hist[hist.length() - 1])),
    otherNames("otherClearsEarly", UNNAMED)
  }
  /// Kill arm: another writer commits the next attempt over a named record and names no checkpoint, as a bump of a
  /// stale unnamed read does when the store applies it against its condition.
  action otherBumpsUnnamed = all {
    tick, hist.length() < VERSIONS, cks[hist.length() - 1].n > 0,
    hist' = hist.append(hist[hist.length() - 1] + 1), cks' = cks.append(UNNAMED),
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = late,
    ev' = {act: "otherBumpsUnnamed", res: ""}, unchangedHost, unjudged
  }
  /// Kill arm: the record names again a checkpoint that an earlier version named.
  action otherRenames = {
    nondet v = 0.to(hist.length() - 1).oneOf()
    all { cks[v].n > 0, cks[v] != cks[hist.length() - 1], otherNames("otherRenames", cks[v]) }
  }
  /// Another writer flips the record to its next generation, whose attempt counter starts at zero.
  action otherFlips = all {
    tick, hist.length() < VERSIONS, hist[hist.length() - 1] < FLIPPED,
    hist' = hist.append(FLIPPED), cks' = cks.append(UNNAMED),
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = late,
    ev' = {act: "otherFlips", res: ""}, unchangedHost, unjudged
  }
  /// The client process ends and the host starts its next one from the log: the mark, the floor and the
  /// observation `p` the log gives it, with whether it gives one, `o`.
  action restarting(act: str, p: Seen, o: bool): bool = all {
    tick, not(logFails),
    mark' = logMark, withdrawn' = false, held' = UNHELD,
    floor' = logFloor, logFloor' = logFloor, seen' = UNHELD, was' = UNSEEN, under' = NONE,
    pres' = p, obs' = o, logPres' = p, logObs' = o,
    had' = false, grew' = false,
    logMark' = logMark, adopted' = adopted, late' = late, ev' = {act: act, res: ""}, unchangedStore,
    unchangedHost
  }
  /// The host starts the next client process from the log its predecessor wrote, with the observation it holds.
  action restart = restarting("restart", logPres, logObs)
  /// The host starts the next client process from a log that holds the marks and the floor and no observation: a
  /// log of the format that has no place for one, recorded whole at the open with each mark not observed, or a
  /// log that a build of that format opened in between.
  action restartUnobserved = restarting("restartUnobserved", UNSEEN, false)
  /// The host's log starts failing its records: at the write, which leaves the old slot, or at the sync behind it,
  /// which leaves the new one (`syncBreak`). A failed record withdraws the client, so one record at most fails ahead
  /// of the next start, and the two steps give that start either slot.
  action breaking(act: str, written: bool): bool = all {
    tick, not(logFails), logFails' = true, unsynced' = written,
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = late,
    ev' = {act: act, res: ""}, unchangedStore, unjudged
  }
  action logBreak = breaking("logBreak", false)
  action syncBreak = breaking("syncBreak", true)
  /// The host's log records again.
  action logMend = all {
    tick, logFails, logFails' = false, unsynced' = false,
    mark' = mark, logMark' = logMark, withdrawn' = withdrawn, held' = held, adopted' = adopted, late' = late,
    ev' = {act: "logMend", res: ""}, unchangedStore, unjudged
  }
  action step = any {
    readPass, readStale, readUnavailable,
    bumpPass, bumpLost, bumpDoubleWin, bumpTimeoutCommit, bumpTimeoutNoCommit,
    other, otherKeeps, otherFlips, restart, restartUnobserved, logBreak, syncBreak, logMend,
    dropPass, dropTimeoutCommit, otherPublishes, otherDrops, otherClearsEarly, otherRenames, otherBumpsUnnamed,
  }
  /// No call returns a value below the mark the client held: a lower version, a lower value, or the mark's version
  /// with another value.
  val NoAdoptionBelowMark = adopted.forall(a => a._2.ver == 0
    or (a._1.ver >= a._2.ver and a._1.e >= a._2.e and (a._1.ver > a._2.ver or a._1.e == a._2.e)))
  /// A regression, a result beneath the floor and a failed record of the raised mark each withdraw the client.
  val RefusalWithdraws = (ev.res == "Regression" or ev.res == "Checkpoint" or ev.res == "Log") implies withdrawn
  /// No call reaches the store while the client is withdrawn.
  val WithdrawnIsSilent = late == 0
  /// While the client is not withdrawn, the mark, the floor and the observation it checks results against are the
  /// ones its log holds.
  val MarkIsDurable = withdrawn or (mark == logMark and floor == logFloor and pres == logPres and obs == logObs)
  /// No call returns a value beneath a checkpoint that the client's own write of an earlier version named at that
  /// generation: an older checkpoint, or no checkpoint at a value at or below the capturing session's. It reads the
  /// history of adopted values, across restarts.
  val NoAdoptionBelowFloor = adopted.forall(a => adopted.forall(b =>
    (a._4 and a._3.n > 0 and a._1.ver < b._1.ver and sameGeneration(a._1.e, b._1.e))
      implies (if (b._3.n == 0) b._1.e > a._3.at else not(older(b._3, a._3)))))
  /// The clear is admitted: no result is refused for its checkpoint that names none, is a clear of the floor's
  /// checkpoint or of another generation than the floor's record, and stands above the mark as a stepped clear of
  /// the checkpoint of the observation the process holds, its own or the one its log gave it at its start. A clear
  /// is of a checkpoint whose capturing session a tenure
  /// activated. A refused call keeps the mark, so `mark` is the mark of that observation.
  val ClearIsAdmitted = ev.res == "Checkpoint" implies not(seen.ck.n == 0
    and (floor.ck.n == 0 or not(sameGeneration(seen.e, floor.e))
      or (sameGeneration(seen.e, floor.ck.at) and floor.ck.at != 0 and floor.ck.at != FLIPPED
        and seen.e > floor.ck.at))
    and (pres.ck.n == 0 or (seen.ver > mark.ver and seen.e >= mark.e
      and (not(sameGeneration(seen.e, pres.e))
        or (sameGeneration(seen.e, pres.ck.at) and pres.ck.at != 0 and pres.ck.at != FLIPPED
          and seen.e > pres.ck.at and seen.ver - mark.ver > seen.e - mark.e)))))
  /// An admitted record that names no checkpoint behind the observation the process holds, its own or the one its
  /// log gave it at its start, of a record of its generation
  /// that named one holds a value above the capturing session's, which is of that generation and which a tenure
  /// activated, at a version that rose above that observation's mark by more than its value did.
  val ClearFollowsPresence = (ev.res == "Ok" and seen.ck.n == 0 and was.ck.n > 0 and sameGeneration(seen.e, was.e))
    implies (was.ck.at != 0 and was.ck.at != FLIPPED and sameGeneration(seen.e, was.ck.at) and seen.e > was.ck.at
      and seen.ver - under.ver > seen.e - under.e)
  /// An admitted record that names a checkpoint above the observation the process holds, its own or the one its
  /// log gave it at its start, of a record that named none
  /// names a capture of that record's value or a later one.
  val NameFollowsUnnamed = (ev.res == "Ok" and seen.ck.n > 0 and had and was.ck.n == 0 and seen.ver > under.ver)
    implies seen.ck.at >= under.e
  /// The drop keeps the record's value: the record a drop's write appended names no checkpoint and holds the value
  /// the client held before the call, the value of the mark before an admitted result and the value the client
  /// still holds behind a refused or lost reply.
  val DropKeepsValue = ((ev.act == "dropPass" or ev.act == "dropTimeoutCommit") and grew) implies (
    cks[hist.length() - 1].n == 0
    and hist[hist.length() - 1] == (if (ev.res == "Ok") under.e else held.e))
  /// A drop commits a clear: the record a drop's write appended names no checkpoint and holds a value above the
  /// capturing session's value of the checkpoint the client held before the call, at that session's generation,
  /// and a tenure activated that session. The record of another tenure's drop names no checkpoint and holds such
  /// a value for the checkpoint the version before it named.
  val DropClearsActivated = {
    val own = (ev.act == "dropPass" or ev.act == "dropTimeoutCommit") and grew
    val e = hist[hist.length() - 1]
    (own or ev.act == "otherDrops") implies {
      val c = if (not(own)) cks[hist.length() - 2] else if (ev.res == "Ok") was.ck else held.ck
      cks[hist.length() - 1].n == 0 and c.at != 0 and c.at != FLIPPED and sameGeneration(e, c.at) and e > c.at
    }
  }
  val safety = NoAdoptionBelowMark and RefusalWithdraws and WithdrawnIsSilent and MarkIsDurable
    and NoAdoptionBelowFloor and ClearIsAdmitted and ClearFollowsPresence and DropKeepsValue
    and NameFollowsUnnamed and DropClearsActivated
  val witnessRead = ev.act == "readPass" and ev.res == "Ok"
  val witnessStaleAdmitted = ev.act == "readStale" and ev.res == "Ok"
  val witnessStaleRegression = ev.act == "readStale" and ev.res == "Regression"
  val witnessUnavailable = ev.res == "Unavailable"
  val witnessBumped = ev.act == "bumpPass" and ev.res == "Ok"
  val witnessRefused = ev.res == "Refused"
  val witnessLostAcknowledged = ev.act == "bumpLost" and ev.res == "Ok"
  val witnessLostRegression = ev.act == "bumpLost" and ev.res == "Regression"
  val witnessLostThenRead = ev.act == "readPass" and ev.res == "Regression"
  val witnessDoubleWinRegression = ev.act == "bumpDoubleWin" and ev.res == "Regression"
  val witnessDoubleWinCommitted = ev.act == "bumpDoubleWin" and ev.res == "Ok"
  /// The reply of a write that committed is lost. From `init` only `readPass` gives the client a value to bump, so a
  /// bump at the second step finds the record at the held version, and the second version is the bump's own append.
  val witnessUnknownCommitted = ev.act == "bumpTimeoutCommit" and ev.res == "Unknown" and turn == 2
    and hist.length() == 2
  val witnessUnknownUncommitted = ev.act == "bumpTimeoutNoCommit" and ev.res == "Unknown"
  val witnessOther = ev.act == "other"
  val witnessLog = ev.res == "Log"
  val witnessWithdrawn = ev.res == "Withdrawn"
  val witnessRestartKeepsMark = ev.act == "restart" and mark.ver > 0
  val witnessRestartAboveStore = ev.act == "restart" and hist.length() < mark.ver
  /// A process starts from the log with its predecessor's observation of a record that names a checkpoint.
  val witnessRestartKeepsNamed = ev.act == "restart" and obs and pres.ck.n > 0
  /// A process starts with a mark and no observation from a log that holds none.
  val witnessRestartUnobserved = ev.act == "restartUnobserved" and mark.ver > 0 and not(obs)
  /// A process that holds a mark and no observation admits a result at the marked version and value: its first
  /// observation, which its log records though the mark stands.
  val witnessFirstObservationAtTheMark = ev.res == "Ok" and not(had) and under.ver > 0 and mark == under
    and logObs and logPres == pres
  val witnessOtherKeeps = ev.act == "otherKeeps"
  val witnessOtherFlips = ev.act == "otherFlips"
  val witnessReusedVersion = ev.act == "readPass" and ev.res == "Regression" and hist.length() == mark.ver
    and hist[hist.length() - 1] > mark.e
  val witnessLowerVersion = ev.act == "readStale" and ev.res == "Regression"
    and hist[hist.length() - 2] == mark.e
  val witnessLowerValue = ev.act == "readPass" and ev.res == "Regression" and hist.length() > mark.ver
  val witnessLogBreak = ev.act == "logBreak"
  val witnessLogMend = ev.act == "logMend"
  /// The client's drop is acknowledged, and its floor stays the dropped checkpoint.
  val witnessDropped = ev.act == "dropPass" and ev.res == "Ok" and floor.ck.n > 0
  val witnessDropRefused = ev.act == "dropPass" and ev.res == "Refused"
  /// The drop's reply is lost after its commit: the drop's own write appended the record, which names no
  /// checkpoint at the held value.
  val witnessDropUnknownCommitted = ev.act == "dropTimeoutCommit" and ev.res == "Unknown" and grew
    and cks[hist.length() - 1].n == 0 and hist[hist.length() - 1] == held.e
  /// A client that adopted a checkpoint reads a record of the floor's generation that names none and keeps its
  /// floor.
  val witnessClearAdmitted = ev.act == "readPass" and ev.res == "Ok" and seen.ck.n == 0 and floor.ck.n > 0
    and sameGeneration(seen.e, floor.e)
  /// A record that names no checkpoint one version and one value above an observed named record is refused. A
  /// tenure activated the observed checkpoint's capturing session, the record is of that session's generation
  /// and the floor passes it, so the step alone refuses it.
  val witnessUnsteppedClearRefused = ev.res == "Checkpoint" and seen.ck.n == 0 and pres.ck.n > 0
    and seen.ver == mark.ver + 1 and seen.e == mark.e + 1 and seen.e > pres.ck.at
    and pres.ck.at != 0 and pres.ck.at != FLIPPED and sameGeneration(seen.e, pres.ck.at)
    and not(beneath(seen, floor))
  /// A record that names no checkpoint at the marked version and value is refused against the observed named
  /// checkpoint. A tenure activated that checkpoint's capturing session, and the floor passes the record.
  val witnessMarkedClearRefused = ev.res == "Checkpoint" and seen.ck.n == 0 and pres.ck.n > 0
    and seen.ver == mark.ver and seen.e == mark.e
    and pres.ck.at != 0 and pres.ck.at != FLIPPED and not(beneath(seen, floor))
  /// A record that names no checkpoint at or below the floor's capturing value, at the floor's generation, is
  /// refused for its checkpoint.
  val witnessUnnamedBeneathFloor = ev.res == "Checkpoint" and seen.ck.n == 0 and floor.ck.n > 0
    and sameGeneration(seen.e, floor.e) and seen.e <= floor.ck.at
  val witnessOtherBumpsUnnamed = ev.act == "otherBumpsUnnamed"
  /// A process that adopted no checkpoint refuses a record above its mark that names a capture of a value below
  /// the unnamed record it observed.
  val witnessRenamedBehindUnnamed = ev.res == "Checkpoint" and seen.ck.n > 0 and obs and pres.ck.n == 0
    and floor.ck.n == 0 and seen.ver > mark.ver and seen.e >= mark.e and seen.ck.at < mark.e
  /// A record that names no checkpoint is refused against the checkpoint the process last observed.
  val witnessEarlyClearRefused = ev.res == "Checkpoint" and seen.ck.n == 0 and floor.ck.n == 0
  val witnessOtherPublishes = ev.act == "otherPublishes"
  val witnessOtherDrops = ev.act == "otherDrops"
  val witnessOtherClearsEarly = ev.act == "otherClearsEarly"
  val witnessOtherRenames = ev.act == "otherRenames"
}
