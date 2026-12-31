/// The checkpoint slots of one tenure's metadata prefix against the store record that names one of them. A capture
/// places its units in a slot outside the tenure's possibly-named set and its quarantine, and is refused before any
/// unit is submitted when every slot is possibly named or quarantined or its entries exceed `NMAX`. A Publish is an exact-version compare-and-swap on
/// the version the host knows; submitting one adds its slot to the set. The store applies a Publish later, once, or
/// never, and the host learns success, failure or nothing. The set shrinks to the slot a Publish committed over only
/// on that Publish's acknowledged success when the version it committed is at least the newest the host knows and
/// every other own Publish that has not succeeded was submitted before it, and every slot the shrink drops that a
/// capture wrote enters the quarantine. A capture places into a quarantined slot only while `reuses` stands: the host
/// built the tenure's set to take such a slot again (`drain`), and no unit command of the tenure has ended in another
/// way than a success that the device posted. A Confirm is the other own exact-version
/// writer: the host reads the record, adopting its version, named slot and named capture, and compare-and-swaps the
/// value it read, which keeps the named slot and capture; its success shrinks the set as a Publish's does. Under `FIELD` the store applies a write whose version is stale, the field-scoped condition a host
/// write must not use. A stale unit attempt is one of a command that ended in another way than a posted success: it
/// may land on its slot whenever a later capture wrote that slot. A unit command whose success the device posted
/// lands no later, which is COMPLETED-LANDS-NO-LATER, an assumption about the device. In a tenure whose flag is down
/// a capture's unit is taken for one whose command may have ended so. Recovery reads the named slot and starts warm
/// only when the slot holds the named capture's units.
/// A capture is three steps: `place` reserves its slot, `writeUnits` puts its units there and `publish` submits its
/// Publish, which takes the next own write's number and enters the slot into the set. Every other step is free
/// between them, the success of an own write among them. One stage stands at a time. `capture` is the three with no
/// step between.
module prefix {
  const BOUND: int
  pure val SLOTS = 3
  pure val NMAX = 2
  pure val CAPTURES = 4
  /// Whether the store applies a write whatever the record's version.
  pure val FIELD = false
  /// An own write naming `slot` and `capture` at the version `at` the host knew: a Publish of a new capture, or a
  /// Confirm of the slot and capture the host read as named.
  type Pub = { id: int, slot: int, capture: int, at: int }
  /// The slot the store names, the capture the named Publish published, and the store record's version.
  var named: int
  var namedId: int
  var ver: int
  /// The version the host last adopted and the slot and capture that version names.
  var known: int
  var knownNamed: int
  var knownId: int
  /// What the last recovery read: "none" before any, then "warm" or "cold".
  var recovered: str
  /// The slots the store may name as the tenure knows them.
  var possible: Set[int]
  /// The slots a capture wrote that a shrink dropped from the set.
  var quar: Set[int]
  /// Whether a capture places into a quarantined slot: the host built the set to take one again, and no unit command
  /// of the tenure has ended in another way than a posted success.
  var reuses: bool
  /// The units whose command ended in another way than a posted success: an attempt of each may still land.
  var loose: Set[(int, int, int)]
  /// The stage of a capture between its placement and its Publish: its slot, its entries, its capture and whether
  /// its units are written. `slot` is -1 while no stage stands.
  var stage: { slot: int, entries: int, capture: int, wrote: bool }
  /// Publishes the host awaits a reply to, Publishes the store has yet to apply or refuse, the Publishes the store
  /// committed, and the Publishes the host learned succeeded.
  var pending: Set[Pub]
  var inflight: Set[Pub]
  var committed: Set[int]
  var succeeded: Set[int]
  var nextId: int
  /// The capture whose units each slot holds.
  var content: int -> int
  /// Every capture unit submitted: the slot, the capture's entries and the capture.
  var written: Set[(int, int, int)]
  /// The units submitted before the step.
  var prior: Set[(int, int, int)]
  /// Every unit submission counted, a repeat of an earlier tuple included, and the count before the step.
  var submits: int
  var priorSubmits: int
  var turn: int
  var ev: str

  /// The ids of every Publish submitted so far.
  val submitted = 1.to(nextId - 1)

  pure val NO_STAGE = { slot: -1, entries: 0, capture: 0, wrote: false }
  pure def free(possible: Set[int]): Set[int] = 0.to(SLOTS - 1).filter(s => not(possible.contains(s)))
  pure def lowest(slots: Set[int]): int = slots.fold(SLOTS, (low, s) => if (s < low) s else low)

  action init = all {
    named' = 0, namedId' = 0, ver' = 0, known' = 0, knownNamed' = 0, knownId' = 0, recovered' = "none", possible' = Set(0),
    quar' = Set(), reuses' = false, loose' = Set(), stage' = NO_STAGE,
    pending' = Set(), inflight' = Set(),
    committed' = Set(), succeeded' = Set(), nextId' = 1,
    content' = 0.to(SLOTS - 1).mapBy(s => 0), written' = Set(), prior' = Set(), submits' = 0, priorSubmits' = 0,
    turn' = 0, ev' = "init",
  }
  action tick(act: str): bool = all {
    turn < BOUND, turn' = turn + 1, ev' = act, prior' = written, priorSubmits' = submits, recovered' = recovered,
  }
  action unchangedStore = all { named' = named, namedId' = namedId, ver' = ver, committed' = committed }
  action unchangedHost = all {
    knownNamed' = knownNamed, knownId' = knownId, possible' = possible, quar' = quar, pending' = pending, inflight' = inflight,
    succeeded' = succeeded, nextId' = nextId, content' = content, written' = written, submits' = submits,
  }

  action sameUse = all { reuses' = reuses, loose' = loose, stage' = stage }
  /// The host builds the tenure's set to take a quarantined slot again, ahead of the tenure's first write.
  action drain: bool = all {
    nextId == 1, not(reuses), tick("drain"), unchangedStore, known' = known, unchangedHost,
    reuses' = true, loose' = loose, stage.slot < 0, stage' = stage,
  }
  /// Every unit of a capture of `entries` entries into `slot`, and the Publish of it.
  action staged(slot: int, entries: int): bool = {
    val p = { id: nextId, slot: slot, capture: nextId, at: known }
    all {
      tick("capture"), knownNamed' = knownNamed, knownId' = knownId,
      written' = written.union(Set((slot, entries, nextId))), submits' = submits + 1,
      content' = content.set(slot, nextId),
      possible' = possible.union(Set(slot)), quar' = quar,
      pending' = pending.union(Set(p)), inflight' = inflight.union(Set(p)),
      succeeded' = succeeded, nextId' = nextId + 1,
    }
  }
  /// A capture of `entries` entries: placement, then every unit into the slot and a Publish of it. While `reuses`
  /// stands the placement takes the lowest slot outside the set, a quarantined one included. Where `strays`, a unit
  /// command of the capture ended in another way than a posted success ahead of the one that gave the unit: an
  /// attempt of it may still land, and from here on the tenure places into no quarantined slot.
  action placed(entries: int, strays: bool): bool = {
    val open = free(possible.union(quar))
    val bounded = entries <= NMAX
    val again = if (reuses) free(possible) else Set()
    val slot = if (again.size() > 0) lowest(again) else lowest(open)
    val stages = bounded and slot < SLOTS
    all {
      nextId <= CAPTURES, unchangedStore, known' = known, stage.slot < 0, stage' = stage,
      reuses' = if (stages and strays) false else reuses,
      loose' = if (stages and strays) loose.union(Set((slot, entries, nextId))) else loose,
      if (not(bounded)) all { tick("refusedEntries"), unchangedHost }
      else if (again.size() > 0) staged(slot, entries)
      else if (open.size() == 0) all { tick("refusedSlot"), unchangedHost }
      else staged(slot, entries),
    }
  }
  /// The placement of a capture of `entries` entries reserves the slot that `placed` takes, and the stage takes its
  /// capture. The set and the next own write's number stand: the Publish enters its slot into the set and takes its
  /// number at its submission. A refused placement is the one of `placed`.
  action place(entries: int): bool = {
    val slot = lowest(if (reuses and free(possible).size() > 0) free(possible) else free(possible.union(quar)))
    all {
      stage.slot < 0, nextId <= CAPTURES, entries <= NMAX, slot < SLOTS, tick("place"), unchangedStore, known' = known,
      knownNamed' = knownNamed, knownId' = knownId, quar' = quar, pending' = pending, inflight' = inflight,
      succeeded' = succeeded, content' = content, written' = written, submits' = submits,
      nextId' = nextId, possible' = possible,
      reuses' = reuses, loose' = loose, stage' = { slot: slot, entries: entries, capture: nextId, wrote: false },
    }
  }
  /// Every unit of the stage goes into its slot. Where `strays`, a unit command of the stage ended in another way
  /// than a posted success ahead of the one that gave the unit, as in `placed`.
  action writeUnits(strays: bool): bool = {
    val unit = (stage.slot, stage.entries, stage.capture)
    all {
      stage.slot >= 0, not(stage.wrote), tick("writeUnits"), unchangedStore, known' = known,
      knownNamed' = knownNamed, knownId' = knownId, possible' = possible, quar' = quar, pending' = pending,
      inflight' = inflight, succeeded' = succeeded, nextId' = nextId,
      written' = written.union(Set(unit)), submits' = submits + 1, content' = content.set(stage.slot, stage.capture),
      reuses' = if (strays) false else reuses, loose' = if (strays) loose.union(Set(unit)) else loose,
      stage' = { ...stage, wrote: true },
    }
  }
  /// The stage's Publish is submitted at the version the host knows now, and the stage ends.
  action publish: bool = {
    val p = { id: nextId, slot: stage.slot, capture: stage.capture, at: known }
    all {
      stage.wrote, tick("publish"), unchangedStore, known' = known, knownNamed' = knownNamed, knownId' = knownId,
      possible' = possible.union(Set(stage.slot)), nextId' = nextId + 1,
      quar' = quar, pending' = pending.union(Set(p)), inflight' = inflight.union(Set(p)), succeeded' = succeeded,
      content' = content, written' = written, submits' = submits,
      reuses' = reuses, loose' = loose, stage' = NO_STAGE,
    }
  }
  /// A capture. While `reuses` stands, its unit commands each end in a posted success or one of them ends in another
  /// way, which clears the flag. With the flag down no placement reads how a unit command ended, and the capture's
  /// unit is taken for one whose attempt may still land.
  action capture(entries: int): bool = {
    nondet strays = (if (reuses) Set(true, false) else Set(true)).oneOf()
    placed(entries, strays)
  }
  /// The store applies an inflight write: it commits exactly when its version is the record's, or always under
  /// `FIELD`, and the record then names the write's slot and capture.
  action apply(p: Pub): bool = {
    val commits = p.at == ver or FIELD
    all {
    inflight.contains(p), tick("apply"),
    inflight' = inflight.exclude(Set(p)),
    named' = if (commits) p.slot else named,
    namedId' = if (commits) p.capture else namedId,
    ver' = if (commits) ver + 1 else ver,
    committed' = if (commits) committed.union(Set(p.id)) else committed,
    known' = known, knownNamed' = knownNamed, knownId' = knownId, possible' = possible, quar' = quar, pending' = pending,
    succeeded' = succeeded,
    nextId' = nextId, content' = content, written' = written, submits' = submits, sameUse,
    }
  }
  /// The host learns the acknowledged success of a committed write, and the set shrinks to its slot when the write's
  /// version is at least the newest the host knows and every other own write that has not succeeded was submitted
  /// before it; the slots the shrink drops that a capture wrote enter the quarantine, and the slot named at the start,
  /// which no capture of the tenure wrote, goes free.
  action succeed(p: Pub): bool = {
    val newest = p.at + 1 >= known
    val shrink = newest and submitted.forall(q => q == p.id or succeeded.contains(q) or q < p.id)
    all {
      pending.contains(p), committed.contains(p.id), tick("succeed"), unchangedStore,
      possible' = if (shrink) Set(p.slot) else possible,
      quar' = if (shrink) quar.union(possible.exclude(Set(p.slot)).filter(s => written.exists(w => w._1 == s))) else quar,
      known' = if (newest) p.at + 1 else known, knownNamed' = if (newest) p.slot else knownNamed,
      knownId' = if (newest) p.capture else knownId,
      pending' = pending.exclude(Set(p)), succeeded' = succeeded.union(Set(p.id)),
      inflight' = inflight, nextId' = nextId, content' = content, written' = written, submits' = submits, sameUse,
    }
  }
  /// The host learns a refusal, or the reply is lost or times out: the slot stays possibly named.
  action unresolved(p: Pub): bool = all {
    pending.contains(p), tick("unresolved"), unchangedStore,
    pending' = pending.exclude(Set(p)),
    known' = known, knownNamed' = knownNamed, knownId' = knownId, possible' = possible, quar' = quar, inflight' = inflight,
    succeeded' = succeeded,
    nextId' = nextId, content' = content, written' = written, submits' = submits, sameUse,
  }
  /// The host reads the record and adopts its version and named slot.
  action read: bool = all {
    tick("read"), unchangedStore, known' = ver, knownNamed' = named, knownId' = namedId, possible' = possible, quar' = quar,
    pending' = pending,
    inflight' = inflight, succeeded' = succeeded, nextId' = nextId, content' = content, written' = written,
    submits' = submits, sameUse,
  }
  /// The host submits a Confirm of the value it last read.
  action confirm: bool = {
    val p = { id: nextId, slot: knownNamed, capture: knownId, at: known }
    all {
      nextId <= CAPTURES, tick("confirm"), unchangedStore, known' = known, knownNamed' = knownNamed, knownId' = knownId,
      possible' = possible.union(Set(knownNamed)), quar' = quar, pending' = pending.union(Set(p)),
      inflight' = inflight.union(Set(p)),
      succeeded' = succeeded, nextId' = nextId + 1, content' = content, written' = written, submits' = submits,
      sameUse,
    }
  }
  /// A unit attempt of an earlier capture, whose command ended in another way than a posted success, lands on its
  /// slot after a later capture wrote the slot.
  action stale(w: (int, int, int)): bool = all {
    loose.contains(w), content.get(w._1) != w._3, tick("stale"), unchangedStore, known' = known,
    knownNamed' = knownNamed, knownId' = knownId, possible' = possible, quar' = quar, pending' = pending, inflight' = inflight,
    succeeded' = succeeded,
    nextId' = nextId, content' = content.set(w._1, w._3), written' = written, submits' = submits, sameUse,
  }
  /// Recovery reads the named slot: warm when it holds the named capture's units, cold otherwise.
  action recover: bool = all {
    turn < BOUND, turn' = turn + 1, ev' = "recover", prior' = written, priorSubmits' = submits,
    recovered' = if (content.get(named) == namedId) "warm" else "cold",
    unchangedStore, unchangedHost, known' = known, sameUse,
  }
  action applyId(i: int): bool = all {
    inflight.exists(p => p.id == i),
    nondet p = inflight.filter(p => p.id == i).oneOf()
    apply(p),
  }
  action succeedId(i: int): bool = all {
    pending.exists(p => p.id == i),
    nondet p = pending.filter(p => p.id == i).oneOf()
    succeed(p),
  }
  action unresolvedId(i: int): bool = all {
    pending.exists(p => p.id == i),
    nondet p = pending.filter(p => p.id == i).oneOf()
    unresolved(p),
  }
  action staleOf(slot: int, id: int): bool = all {
    loose.exists(w => w._1 == slot and w._3 == id),
    nondet w = loose.filter(w => w._1 == slot and w._3 == id).oneOf()
    stale(w),
  }
  action step = any {
    drain,
    nondet entries = 0.to(NMAX + 1).oneOf()
    capture(entries),
    nondet entries = 0.to(NMAX).oneOf()
    place(entries),
    nondet strays = (if (reuses) Set(true, false) else Set(true)).oneOf()
    writeUnits(strays),
    publish,
    nondet p = inflight.union(Set({ id: 0, slot: 0, capture: 0, at: 0 })).oneOf()
    apply(p),
    nondet q = pending.union(Set({ id: 0, slot: 0, capture: 0, at: 0 })).oneOf()
    any { succeed(q), unresolved(q) },
    read,
    confirm,
    nondet w = loose.union(Set((0, 0, 0))).oneOf()
    stale(w),
  }

  /// The slot the store names holds the units of the capture its Publish published.
  val NamedSlotHoldsItsCapture = content.get(named) == namedId
  /// No capture of more than `NMAX` entries submits a unit.
  val EntriesBounded = written.forall(w => w._2 <= NMAX)
  /// A refused capture submits no unit.
  val RefusalSubmitsNothing = (ev == "refusedSlot" or ev == "refusedEntries") implies (written == prior and submits == priorSubmits)
  /// The store names a slot in the tenure's possibly-named set.
  val NamedIsPossible = possible.contains(named)
  /// A warm recovery loads the named capture's own units.
  val NoStaleLoad = (ev == "recover" and recovered == "warm") implies content.get(named) == namedId
  val safety = NamedSlotHoldsItsCapture and EntriesBounded and RefusalSubmitsNothing and NamedIsPossible

  val witnessSlotRefused = ev == "refusedSlot"
  val witnessEntriesRefused = ev == "refusedEntries"
  val witnessShrunk = ev == "succeed" and possible.size() == 1 and named != 0
  val witnessCaptured = written.size() >= 1
  /// A capture places into a quarantined slot: each unit command that reached the slot ended in a posted success.
  val witnessReused = ev == "capture" and written.exclude(prior).exists(w => quar.contains(w._1))
  /// A capture stages its units though one of its unit commands ended in another way than a posted success.
  val witnessStrayed = ev == "capture" and written.exclude(prior).exists(w => loose.contains(w))
  /// The success of an own write settles the set while a stage's units stand in its slot, ahead of its Publish.
  val witnessSettledUnderAStage = ev == "succeed" and stage.wrote and possible.size() == 1
}
