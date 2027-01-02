/// The claim of the next generation of a shard whose device one host reaches, and the change to it. Such a shard has
/// one copy: when its tenure is lost, a zone's reconciler loop moves it to the next generation on an empty listed
/// disk. Three store records carry the change: the shard's record S (its generation, active volume, attempt `E` and
/// whether its label reads committed), the shard's replacement receipt R (the generation it is for, its create
/// attempt, its phase and the mark, the `E` and the label of the tenure that was judged lost), and one record V for
/// each volume. A write commits only where its record stands as the writer read it, or on an absent record for a
/// create.
///
/// A loop reads S, then R, then what the first row below that fits asks for, and every read and every write is an
/// action of its own, so each can wait while every other process runs. A tenure is marked where S, as the loop read
/// it, is at the generation ahead of R's and at the attempt and the label of R's mark.
///
/// - W0, ahead of W1 where R names S's active volume: S back unchanged.
/// - W1, with R absent or for a generation at or below S's, and evidence of the loss: R opened for the next
///   generation at attempt 1 with S's tenure as its mark. W1b, with S past the mark and evidence: the mark raised to
///   S's tenure.
/// - W2, marked and open: R issued. W3, behind the pick of a disk with no record: V provisioning for the shard. W4: R
///   records V as created. The pick takes an adoptable disk first, and W3 is not made for it.
/// - W5, V provisioning on a live host: V fresh, with its attach event. W6, V fresh on a live host: V back unchanged.
///   W7: S at the next generation on V with `E = 0`, at the version read ahead of W6.
/// - W8, behind W7 and by the sweep: A1 and A2 for the displaced volume.
/// - A1, V on a lost host, V read ahead of S: S back unchanged. A2: V retired, at the version read ahead of A1.
/// - A3, V reads retired: R open at the next attempt with the mark it holds.
///
/// The scheduler `omitting` adds one read to `step`: a loop whose disk list omits the disk of V gives the claim up
/// on a live host, by A1 and A2 (`omitted`).
module succession {
  /// Every action takes a turn below `BOUND`. Where `CLOSED`, the count stands still at the last such turn, so the
  /// search behind a case's prefix runs until it finds no new state.
  const BOUND: int
  const CLOSED: bool
  /// The instance: the shards that move, the last generation, the disks each loop lists, and how many writes of
  /// stopped loops can be in flight at once, whichever loop sent them.
  const SHARDS: Set[int]
  const LAST: int
  const LISTS: int -> Set[int]
  const LATE: int
  /// Whether `note` holds the last write and a loop keeps what only a witness reads. A search of `safety` leaves
  /// both out of its states.
  const NOTED: bool

  /// What the mark holds of S: the attempt `E` and whether the label reads committed.
  type Tenure = {e: int, label: bool}
  /// S: the generation, the active volume, and the attempt and the label of its tenure.
  type Shard = {g: int, vol: int, ten: Tenure}
  /// R: the generation it is for, 0 while absent; the create attempt; the phase, with the volume `created` records;
  /// and the mark.
  type Receipt = {g: int, attempt: int, phase: str, vol: int, mark: Tenure}
  /// V: its state, the shard it names, and whether it holds an attach event.
  type Volume = {state: str, shard: int, attached: bool}
  /// One loop: its next request (`idle` between ticks); the shard it serves; the generation, tenure and active
  /// volume its read of S showed; whether its tick has evidence; the disk it works on; `cur`, the records whose
  /// last read or write of its own still stands in the store; whether its reads are marked; its `task`,
  /// `displaced` or `sweep` where it retires a volume outside the finish of a claim; whether the swept disk read
  /// adoptable; and whether the receipt its sweep read records or could adopt the disk it takes. A field stands at
  /// its default behind the last step that reads it.
  type Loop = {pc: str, shard: int, g: int, ten: Tenure, vol: int, known: bool, disk: int, cur: Set[str], marked: bool,
    task: str, adoptable: bool, spoils: bool}
  /// A write: the row, the shard and the disk it is for, the generation and tenure W1 and W1b carry, and whether it
  /// takes a disk its sweep had to spare. A write in flight whose record has moved is `dead`.
  type Write = {row: str, shard: int, disk: int, g: int, ten: Tenure, spoils: bool, dead: bool}
  type Note = {row: str, ok: bool, late: bool, disk: int, known: bool, task: str}
  /// The store's records; the shards whose tenure is lost; the shards whose owner has a label write in flight; the
  /// disks whose host is lost; the loops; the writes that stopped loops left in flight; and history: the shards of
  /// which R has marked the tenure that S holds, how many times W7 named each disk, the shards of which a W7 replaced
  /// a tenure that was not lost, those of which it replaced another tenure than the mark holds, and the disks a sweep
  /// took that it had to spare.
  type World = {
    shards: int -> Shard, receipts: int -> Receipt, vols: int -> Volume, lost: Set[int],
    signing: Set[int], down: Set[int], loops: int -> Loop, late: Set[Write], marked: Set[int], served: int -> int,
    rash: Set[int], unmarked: Set[int], spoilt: Set[int]
  }
  var w: World
  var turn: int
  var note: Note

  pure val LOOPS = Set(0, 1)
  /// Disks 1 to 3 are the listed disks; disk `3 + s` is the unlisted disk shard `s` runs on at generation 1.
  pure val DISKS = Set(1, 2, 3, 4, 5)
  pure val HOMES = Set(1, 2)
  pure def home(sh: int): int = 3 + sh
  /// The create attempts of one receipt.
  pure val ATTEMPTS = 2
  /// The tenure a flip writes: `E = 0` and no label.
  pure val FIRST: Tenure = {e: 0, label: false}
  pure val IDLE: Loop = {pc: "idle", shard: 0, g: 0, ten: FIRST, vol: 0, known: false, disk: 0, cur: Set(),
    marked: false, task: "", adoptable: false, spoils: false}
  pure val QUIET: Note = {row: "", ok: false, late: false, disk: 0, known: false, task: ""}
  pure val ROWS = Set("W0", "W1", "W1b", "W2", "W3", "W4", "W5", "W6", "W7", "A1", "A2", "A3")
  /// The record a row writes.
  pure def record(row: str): str =
    if (Set("W0", "W7", "A1").contains(row)) "S"
    else if (Set("W3", "W5", "W6", "A2").contains(row)) "V"
    else "R"

  /// Whether the pick for shard `sh` may adopt `v`.
  pure def adoptable(v: Volume, sh: int): bool = v.state == "provisioning" and v.shard == sh and not(v.attached)
  /// Whether `r` is the receipt for the generation behind `g`, and whether it marks tenure `ten` of generation `g`.
  pure def ahead(r: Receipt, g: int): bool = r.g == g + 1
  pure def marks(r: Receipt, g: int, ten: Tenure): bool = ahead(r, g) and r.mark == ten
  /// Whether `ten` stands past `mark`: a later attempt, or the same attempt whose label has committed since.
  pure def past(ten: Tenure, mark: Tenure): bool =
    ten.e > mark.e or (ten.e == mark.e and ten.label and not(mark.label))
  pure def records(r: Receipt, disk: int): bool = r.phase == "created" and r.vol == disk

  pure def holding(l: Loop, kind: str): Set[str] = l.cur.union(Set(kind))
  pure def dropping(l: Loop, kind: str): Set[str] = l.cur.exclude(Set(kind))
  /// Whether the record the loop's next write names stands as the loop read it.
  pure def stands(l: Loop): bool = l.cur.contains(record(l.pc))
  /// The loop at W6 behind its read of a fresh V or its own W5.
  pure def fences(l: Loop): Loop = {...l, pc: "W6", cur: holding(l, "V")}

  /// The loop's next request on a marked receipt `r`.
  pure def finishes(l: Loop, r: Receipt): Loop =
    if (r.phase == "open") {...l, pc: "W2", marked: true}
    else if (r.phase == "issued") {...l, pc: "pick", marked: true}
    else {...l, pc: "volume", marked: true, disk: r.vol}
  /// The first row that fits behind the reads of S and R. Behind the marked rows, what is left is A3, which asks for
  /// no mark.
  pure def decided(l: Loop, r: Receipt): Loop = {
    val n = {...l, vol: 0, known: NOTED and l.known, cur: holding(l, "R")}
    if (l.known and r.g <= l.g and l.g < LAST) {...n, pc: if (records(r, l.vol)) "W0" else "W1"}
    else if (l.known and ahead(r, l.g) and past(l.ten, r.mark)) {...n, pc: "W1b"}
    else if (marks(r, l.g, l.ten)) finishes(n, r)
    else if (r.phase == "created") {...n, pc: "volume", disk: r.vol}
    else IDLE
  }

  /// Whether another attempt may follow R's. A loop whose read of R is stale has A3 refused either way.
  def attemptLeft(sh: int): bool = w.receipts.get(sh).attempt < ATTEMPTS
  /// The disks loop `p`'s pick for shard `sh` may take: an adoptable one first, else one with no record, whose host
  /// is live or not yet seen lost.
  def adoptables(p: int, sh: int): Set[int] = LISTS.get(p).filter(d => adoptable(w.vols.get(d), sh))
  def picks(p: int, sh: int): Set[int] =
    if (adoptables(p, sh) != Set()) adoptables(p, sh)
    else LISTS.get(p).filter(d => w.vols.get(d).state == "absent")
  /// The first row that fits behind the read of V; `live` is what the loop saw of V's host.
  def seen(l: Loop, live: bool): Loop = {
    val v = w.vols.get(l.disk)
    if (v.state == "retired")
      if (attemptLeft(l.shard) or not(l.cur.contains("R"))) {...l, pc: "A3", disk: 0} else IDLE
    else if (not(l.marked)) IDLE
    else if (not(live)) {...l, pc: "again", cur: dropping({...l, cur: holding(l, "V")}, "S")}
    else if (v.state == "provisioning") {...l, pc: "W5", cur: holding(l, "V")}
    else fences(l)
  }
  /// The loop behind its write, which the store acknowledged: it holds the version the write made. `displaced` is the
  /// volume that W7 displaces.
  def behind(l: Loop, displaced: int): Loop =
    if (l.pc == "W0") {...l, pc: "W1", cur: holding(l, "S")}
    else if (l.pc == "W1") {...l, pc: "W2", cur: holding(l, "R"), marked: true}
    else if (l.pc == "W1b") finishes({...l, cur: holding(l, "R")}, w.receipts.get(l.shard))
    else if (l.pc == "W2") {...l, pc: "pick", cur: holding(l, "R")}
    else if (l.pc == "W3") {...l, pc: "W4"}
    else if (l.pc == "W4") {...l, pc: "volume", cur: holding(l, "R")}
    else if (l.pc == "W5") fences(l)
    else if (l.pc == "W6") {...l, pc: "W7", cur: dropping(l, "R"), marked: false}
    else if (l.pc == "W7") {...IDLE, pc: "displaced", shard: l.shard, disk: displaced, task: "displaced"}
    else if (l.pc == "A1") {...l, pc: "A2", cur: if (l.task != "") l.cur else holding(l, "S")}
    else if (l.pc == "A2")
      if (l.task != "" or (l.cur.contains("R") and not(attemptLeft(l.shard)))) IDLE else {...l, pc: "A3", disk: 0}
    else {...l, pc: "W2", cur: holding(l, "R")}

  /// The write at the loop's next request. W0 and A1 both write S back unchanged.
  pure def writeOf(l: Loop): Write = {
    row: if (l.pc == "W0") "A1" else l.pc, shard: l.shard, disk: if (l.pc == "A1") 0 else l.disk,
    g: if (l.pc == "W1") l.g else 0, ten: if (l.pc == "W1" or l.pc == "W1b") l.ten else FIRST,
    spoils: l.pc == "A2" and l.spoils, dead: false
  }
  /// `s` behind a commit to the record of kind `kind` of the shard or the disk `at`: no read of it stands, and no
  /// write in flight that names its last version. The store refuses such a write when it lands, so a search of
  /// `safety` drops it here.
  pure def raised(s: World, kind: str, at: int): World = {...s,
    loops: LOOPS.mapBy(q => {
      val l = s.loops.get(q)
      if ((if (kind == "V") l.disk else l.shard) == at) {...l, cur: dropping(l, kind)} else l
    }),
    late: {
      val outrun = s.late.filter(x => record(x.row) == kind and (if (kind == "V") x.disk else x.shard) == at)
      if (outrun == Set()) s.late
      else s.late.exclude(outrun).union(if (NOTED) outrun.map(x => {...x, dead: true}) else Set())
    },
    signing: if (kind == "S") s.signing.exclude(Set(at)) else s.signing
  }
  pure def withReceipt(s: World, sh: int, r: Receipt): World = {...s, receipts: s.receipts.set(sh, r)}
  pure def withVolume(s: World, disk: int, v: Volume): World = {...s, vols: s.vols.set(disk, v)}
  /// `s` behind a write of the receipt `r` with a mark, which the history keeps where it is the mark of S's tenure.
  pure def withMark(s: World, sh: int, r: Receipt): World = {...withReceipt(s, sh, r),
    marked: if (marks(r, s.shards.get(sh).g, s.shards.get(sh).ten)) s.marked.union(Set(sh)) else s.marked}
  /// `s` behind W7 of shard `sh` onto `disk`: a new tenure, lost from its start where the disk's host is.
  pure def flipped(s: World, sh: int, disk: int): World = {
    val old = s.shards.get(sh)
    val r = s.receipts.get(sh)
    {...s,
      shards: s.shards.set(sh, {g: old.g + 1, vol: disk, ten: FIRST}),
      lost: if (s.down.contains(disk)) s.lost.union(Set(sh)) else s.lost.exclude(Set(sh)),
      marked: s.marked.exclude(Set(sh)),
      served: s.served.set(disk, s.served.get(disk) + 1),
      rash: if (s.lost.contains(sh)) s.rash else s.rash.union(Set(sh)),
      unmarked: if (ahead(r, old.g) and r.mark != old.ten) s.unmarked.union(Set(sh)) else s.unmarked
    }
  }
  /// `s` behind the commit of `x`. A write that commits meets the record its loop read, so each row's value is
  /// written over the record as it stands.
  pure def committed(s: World, x: Write): World = {
    val r = s.receipts.get(x.shard)
    val v = s.vols.get(x.disk)
    val after =
      if (x.row == "W1") withMark(s, x.shard, {g: x.g + 1, attempt: 1, phase: "open", vol: 0, mark: x.ten})
      else if (x.row == "W1b") withMark(s, x.shard, {...r, mark: x.ten})
      else if (x.row == "W2") withReceipt(s, x.shard, {...r, phase: "issued"})
      else if (x.row == "W4") withReceipt(s, x.shard, {...r, phase: "created", vol: x.disk})
      else if (x.row == "A3") withReceipt(s, x.shard, {...r, attempt: r.attempt + 1, phase: "open", vol: 0})
      else if (x.row == "W3")
        withVolume(s, x.disk, {state: "provisioning", shard: x.shard, attached: false})
      else if (x.row == "W5") withVolume(s, x.disk, {...v, state: "fresh", attached: true})
      else if (x.row == "A2")
        {...withVolume(s, x.disk, {...v, state: "retired"}),
          spoilt: if (x.spoils) s.spoilt.union(Set(x.disk)) else s.spoilt}
      else if (x.row == "W7") flipped(s, x.shard, x.disk)
      else s
    raised(after, record(x.row), if (record(x.row) == "V") x.disk else x.shard)
  }

  action tick = all { turn < BOUND, turn' = if (CLOSED and turn + 1 == BOUND) turn else turn + 1 }
  /// The next state, whose action writes nothing.
  action becomes(s: World): bool = all { tick, w' = s, note' = QUIET }
  def at(p: int, l: Loop): World = {...w, loops: w.loops.set(p, l)}
  /// The next state behind a write of the row `row` by loop `p`, which the store took or refused.
  action answered(s: World, row: str, p: int, ok: bool, disk: int): bool = all {
    tick, w' = s,
    note' = if (NOTED) {row: row, ok: ok, late: false, disk: disk, known: w.loops.get(p).known,
      task: w.loops.get(p).task} else QUIET
  }
  action init = all {
    turn' = 0, note' = QUIET,
    w' = {
      shards: HOMES.mapBy(sh => {g: 1, vol: home(sh), ten: FIRST}),
      receipts: HOMES.mapBy(_ => {g: 0, attempt: 0, phase: "", vol: 0, mark: FIRST}),
      vols: DISKS.mapBy(d => if (d > 3) {state: "fresh", shard: d - 3, attached: true}
        else {state: "absent", shard: 0, attached: false}),
      lost: Set(), signing: Set(), down: Set(), loops: LOOPS.mapBy(_ => IDLE), late: Set(),
      marked: Set(), served: DISKS.mapBy(_ => 0), rash: Set(), unmarked: Set(), spoilt: Set()
    }
  }

  /// A loop with empty memory behind its read of S for shard `sh`.
  def surveyed(sh: int, known: bool): Loop = {
    val s = w.shards.get(sh)
    {...IDLE, pc: "receipt", shard: sh, g: s.g, ten: s.ten, vol: s.vol, known: known, cur: Set("S")}
  }
  /// An idle loop starts a tick for shard `sh` with its read of S. `known` is the evidence of this tick, which is
  /// true for a lost tenure alone and can be out of reach.
  action begin(p: int, sh: int, known: bool): bool = all {
    SHARDS.contains(sh), w.loops.get(p).pc == "idle", known implies w.lost.contains(sh),
    becomes(at(p, surveyed(sh, known)))
  }
  /// The first survey of a loop behind its start reads V of a listed disk: the sweep reads V, then S, then R. An
  /// idle loop holds nothing, so it stands for one that has just started.
  action sweep(p: int, disk: int): bool = {
    val v = w.vols.get(disk)
    all {
      LISTS.get(p).contains(disk), w.loops.get(p).pc == "idle", Set("provisioning", "fresh").contains(v.state),
      becomes(at(p, {...IDLE, pc: "swept", shard: v.shard, disk: disk, cur: Set("V"), task: "sweep",
        adoptable: adoptable(v, v.shard)}))
    }
  }
  /// The loop's next read of S or R, or of the volume that its W7 displaced, returns.
  action read(p: int): bool = {
    val l = w.loops.get(p)
    val s = w.shards.get(l.shard)
    val r = w.receipts.get(l.shard)
    val held = ahead(r, l.g) and records(r, l.disk)
    val adopts = ahead(r, l.g) and r.phase != "created" and l.adoptable
    all {
      Set("receipt", "displaced", "again", "swept", "owed").contains(l.pc),
      becomes(at(p,
        if (l.pc == "receipt") decided(l, r)
        else if (l.pc == "displaced")
          if (w.vols.get(l.disk).state == "retired") IDLE else {...l, pc: "again", cur: Set("V")}
        else if (l.pc == "again")
          if (if (l.task != "") s.vol == l.disk else s.g != l.g or s.ten != l.ten) IDLE
          else {...l, pc: "A1", cur: holding(l, "S")}
        else if (l.pc == "swept") if (s.vol == l.disk) IDLE else {...l, pc: "owed", g: s.g, cur: holding(l, "S")}
        else if (held or adopts) IDLE
        else {...l, pc: "A1", g: 0, adoptable: false, spoils: held or adopts}))
    }
  }
  /// The loop's pick for a marked, issued receipt takes `disk`.
  action pick(p: int, disk: int): bool = {
    val l = w.loops.get(p)
    val adopts = adoptable(w.vols.get(disk), l.shard)
    all {
      l.pc == "pick", picks(p, l.shard).contains(disk),
      answered(at(p, if (adopts) {...l, pc: "W4", disk: disk} else {...l, pc: "W3", disk: disk, cur: holding(l, "V")}),
        if (adopts) "adopt" else "", p, true, disk)
    }
  }
  /// The loop's read of the V that R records returns, with what the loop sees of V's host: a lost host may not be
  /// seen lost yet.
  action look(p: int, live: bool): bool = {
    val l = w.loops.get(p)
    all {
      l.pc == "volume", live or w.down.contains(l.disk),
      becomes(at(p, seen(l, live)))
    }
  }
  /// The loop's read of the V that R records returns while the loop's disk list omits V's disk, as it did at an
  /// earlier tick: the loop gives the claim up as it does behind a lost host, whatever V's host is. A later
  /// read finds the disk listed.
  action omitted(p: int): bool = {
    val l = w.loops.get(p)
    all {
      l.pc == "volume",
      becomes(at(p, seen(l, false)))
    }
  }
  /// The loop's next write reaches the store and its reply returns. A refused write sends the loop back to its reads.
  action request(p: int): bool = {
    val l = w.loops.get(p)
    val s = if (stands(l)) committed(w, writeOf(l)) else w
    val after = if (stands(l)) behind(s.loops.get(p), w.shards.get(l.shard).vol) else IDLE
    all {
      ROWS.contains(l.pc),
      answered({...s, loops: s.loops.set(p, after)}, l.pc, p, stands(l), l.disk)
    }
  }
  /// The loop's next write leaves for the store with no reply, and the loop stops: the write lands late, behind any
  /// steps of any process, the loop's own behind its next start among them, or never.
  action send(p: int): bool = {
    val l = w.loops.get(p)
    all {
      ROWS.contains(l.pc), stands(l), w.late.size() < LATE,
      becomes({...at(p, IDLE), late: w.late.union(Set(writeOf(l)))})
    }
  }
  /// A write of the row `row` that a stopped loop left in flight lands.
  action land(row: str): bool = {
    nondet x = w.late.filter(x => x.row == row).oneOf()
    val s = {...w, late: w.late.exclude(Set(x))}
    all {
      tick, w' = if (x.dead) s else committed(s, x),
      note' = if (NOTED) {...QUIET, row: row, ok: not(x.dead), late: true, disk: x.disk} else QUIET
    }
  }
  /// The loop stops ahead of its next request, and holds nothing when it starts again.
  action stop(p: int): bool = all { w.loops.get(p).pc != "idle", becomes(at(p, IDLE)) }
  /// The loop reads S again ahead of W6 and compares it: W7 names the version of the last read of S ahead of W6,
  /// the tick's first or this one.
  action reread(p: int): bool = {
    val l = w.loops.get(p)
    val s = w.shards.get(l.shard)
    all {
      l.pc == "W6", not(l.cur.contains("S")), s.g == l.g, s.ten == l.ten,
      becomes(at(p, {...l, cur: holding(l, "S")}))
    }
  }
  /// The owner of S's generation parks: its tenure is lost from then on.
  action park(sh: int): bool = all {
    SHARDS.contains(sh), not(w.lost.contains(sh)), becomes({...w, lost: w.lost.union(Set(sh))})
  }
  /// The owner returns where its disk's host is not lost and raises `E` by a write of S, once for each generation. The
  /// write keeps the label.
  action bump(sh: int): bool = {
    val s = w.shards.get(sh)
    all {
      SHARDS.contains(sh), s.ten.e == 0, not(w.down.contains(s.vol)),
      becomes(raised({...w, shards: w.shards.set(sh, {...s, ten: {...s.ten, e: 1}}), lost: w.lost.exclude(Set(sh)),
        marked: w.marked.exclude(Set(sh))}, "S", sh))
    }
  }
  /// The owner of a tenure that is not lost sends a label write, which names S's version as it stands. S takes a
  /// label at `E > 0` alone.
  action sign(sh: int): bool = {
    val s = w.shards.get(sh)
    all {
      SHARDS.contains(sh), s.ten.e > 0, not(s.ten.label), not(w.lost.contains(sh)), not(w.signing.contains(sh)),
      becomes({...w, signing: w.signing.union(Set(sh))})
    }
  }
  /// The label write in flight lands and moves S's version, also behind the end of its tenure. A pending label leaves
  /// what the mark compares, and a committed one moves it.
  action label(sh: int, commits: bool): bool = {
    val s = w.shards.get(sh)
    all {
      w.signing.contains(sh),
      becomes(raised({...w, shards: w.shards.set(sh, {...s, ten: {...s.ten, label: s.ten.label or commits}}),
        marked: if (commits) w.marked.exclude(Set(sh)) else w.marked}, "S", sh))
    }
  }
  /// A disk's host is lost for good, and with it the tenure of the shard that runs on the disk. The host of a
  /// retired disk, or of a first disk whose shard moved on, is read by no step.
  action hostLoss(disk: int): bool = {
    val on = SHARDS.filter(sh => w.shards.get(sh).vol == disk)
    all {
      LOOPS.exists(p => LISTS.get(p).contains(disk)) or on != Set(),
      not(w.down.contains(disk)), w.vols.get(disk).state != "retired",
      becomes({...w, down: w.down.union(Set(disk)), lost: w.lost.union(on)})
    }
  }

  action loops = {
    nondet p = LOOPS.oneOf()
    any {
      read(p), look(p, true), look(p, false), reread(p), request(p), send(p), stop(p),
      { nondet sh = SHARDS.oneOf()
        any {begin(p, sh, false), begin(p, sh, true)} },
      { nondet disk = LISTS.get(p).oneOf()
        any {sweep(p, disk), pick(p, disk)} }
    }
  }
  action lands = {
    nondet row = ROWS.oneOf()
    land(row)
  }
  action owners = {
    nondet sh = SHARDS.oneOf()
    any {park(sh), bump(sh), sign(sh), label(sh, true), label(sh, false)}
  }
  action hosts = {
    nondet disk = DISKS.oneOf()
    hostLoss(disk)
  }
  action step = any {loops, lands, owners, hosts}
  action omits = {
    nondet p = LOOPS.oneOf()
    omitted(p)
  }
  /// `step` with a loop's read of a created disk that its disk list omits.
  action omitting = any {step, omits}

  /// No shard record names a retired volume.
  val activeNotRetired = HOMES.forall(sh => w.vols.get(w.shards.get(sh).vol).state != "retired")
  /// Each committed W7 replaced a tenure that was lost when the write landed.
  val moveNeedsLoss = w.rash == Set()
  /// Each committed W7 replaced S at the attempt and the label that the mark holds, where R is still for the generation
  /// that W7 writes.
  val moveReadsMark = w.unmarked == Set()
  /// A mark of the tenure that S holds stands as long as that tenure does.
  val markStays = w.marked.forall(sh => marks(w.receipts.get(sh), w.shards.get(sh).g, w.shards.get(sh).ten))
  /// The volume a shard names holds an attach event, and its record names that shard.
  val namesOwnUsed = HOMES.forall(sh => {
    val v = w.vols.get(w.shards.get(sh).vol)
    v.attached and v.shard == sh
  })
  /// No disk is active in two generations or for two shards. No W7 names a shard's first disk, which no loop lists.
  val diskServesOnce = DISKS.forall(d => w.served.get(d) <= 1)
  /// The sweep retires a volume only where the receipt it read neither records it nor could adopt it: a receipt for
  /// the next generation of S, open or issued, adopts an adoptable volume. A receipt that moves behind that read can
  /// still record the disk the sweep takes: `witnessSweepCostsDisk` reaches that cost.
  val sweepSparesAdoptable = w.spoilt == Set()

  /// Whether a loop with empty memory and no evidence has a write to make for shard `sh`.
  def writes(p: int, sh: int): bool = {
    val l = decided(surveyed(sh, false), w.receipts.get(sh))
    if (l.pc == "pick") picks(p, sh) != Set()
    else if (l.pc == "volume") seen(l, not(w.down.contains(l.disk))) != IDLE
    else l != IDLE
  }
  /// Where the tenure is lost, R marks it, an attempt is left, and a disk a loop lists is adoptable, free or recorded
  /// by R on a live host, that loop has a write to make with empty memory and no evidence.
  val finishOwed = SHARDS.forall(sh => {
    val s = w.shards.get(sh)
    val r = w.receipts.get(sh)
    val spent = r.phase == "created" and w.vols.get(r.vol).state == "retired" and not(attemptLeft(sh))
    (w.lost.contains(sh) and marks(r, s.g, s.ten) and not(spent)) implies LOOPS.forall(p =>
      LISTS.get(p).exists(d => not(w.down.contains(d)) and (w.vols.get(d).state == "absent"
        or adoptable(w.vols.get(d), sh) or records(r, d))) implies writes(p, sh))
  })
  val safety = activeNotRetired and moveNeedsLoss and moveReadsMark and markStays and namesOwnUsed and diskServesOnce
    and sweepSparesAdoptable and finishOwed

  def wrote(row: str): bool = note.row == row and note.ok
  def refused(row: str): bool = note.row == row and not(note.ok) and not(note.late)
  /// W0: S written back ahead of W1 over a receipt that names S's active volume.
  val witnessShardConfirmed = wrote("W0")
  /// W1, W1b and W2.
  val witnessReceiptOpened = wrote("W1")
  val witnessMarkRaised = wrote("W1b")
  val witnessReceiptIssued = wrote("W2")
  /// W3, and the pick of an adoptable disk ahead of W4.
  val witnessDiskClaimed = wrote("W3")
  val witnessDiskAdopted = wrote("adopt")
  /// W4, W5, W6 and W7.
  val witnessVolumeRecorded = wrote("W4")
  val witnessVolumeAttached = wrote("W5")
  val witnessVolumeFenced = wrote("W6")
  val witnessShardMoved = wrote("W7")
  /// W8 behind W7 and W8 by the sweep: the volume a shard ran on at its earlier generation is retired.
  val witnessDisplacedRetired = wrote("A2") and note.task == "displaced"
  val witnessDisplacedSwept = wrote("A2") and note.task == "sweep" and w.served.get(note.disk) > 0
  /// A1, A2 and A3 of a claim whose volume's host is lost.
  val witnessClaimFenced = wrote("A1") and note.task == ""
  val witnessClaimRetired = wrote("A2") and note.task == ""
  val witnessNextAttempt = wrote("A3")
  /// A loop retires the created disk of its claim while the disk's host is live.
  val witnessOmittedRetired = wrote("A2") and not(note.late) and note.task == ""
    and not(w.down.contains(note.disk))
  /// The store refuses W3, W5, W6, W7 and A2 behind another process's write of the record.
  val witnessClaimRefused = refused("W3")
  val witnessAttachRefused = refused("W5")
  val witnessFenceRefused = refused("W6")
  val witnessMoveRefused = refused("W7")
  val witnessRetireRefused = refused("A2")
  /// A W7 whose loop stopped lands and moves the shard, or is refused behind a later write of S.
  val witnessLateMoveLands = note.late and wrote("W7")
  val witnessLateMoveRefused = note.late and note.row == "W7" and not(note.ok)
  /// Two writes are in flight, and the store would take either.
  val witnessTwoInFlight = w.late.size() == 2 and w.late.forall(x => not(x.dead))
  /// A loop whose tick found no evidence finishes the claim: the mark stands for it.
  val witnessFinishWithoutEvidence = wrote("W7") and not(note.known) and not(note.late)
  /// The label write of a lost tenure lands committed behind the mark, and the claim waits for evidence. W1b then
  /// raises the mark to that label.
  val witnessLabelPastMark = SHARDS.exists(sh => {
    val s = w.shards.get(sh)
    val r = w.receipts.get(sh)
    w.lost.contains(sh) and ahead(r, s.g) and s.ten.e == r.mark.e and past(s.ten, r.mark)
  })
  val witnessLabelJudged = wrote("W1b") and SHARDS.exists(sh => w.receipts.get(sh).mark.label)
  /// A sweep retires a disk that the receipt for the next generation came to record behind the sweep's read of it: the
  /// claim loses the disk and goes on at its next attempt.
  val witnessSweepCostsDisk = wrote("A2") and note.task == "sweep" and SHARDS.exists(sh => {
    val r = w.receipts.get(sh)
    ahead(r, w.shards.get(sh).g) and records(r, note.disk)
  })
}
