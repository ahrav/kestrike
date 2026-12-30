/// One volume that several owner threads share: a leading shard, 0, whose record carries the volume's registration
/// and reservation, and follower shards with a record, a key and a coverage page each. A host runs one process, and
/// in it one thread a shard. The process takes the leading record (`takeover`, `restart`) and preempts (`preempt`).
/// Behind that, and ahead of the threads, it fences the leading shard's page and takes what that record names
/// (`load`). Each thread sends a Report on its own queue pair (`report`), which opens its serving window. A follower's
/// thread reads its shard's record (`read`) and follows (`follow`): one exact-version write that names the leader's
/// `E` in `under` and raises the shard's own `E`. Behind the acknowledged write it fences its coverage page, takes
/// what the record names and serves (`load`). The model describes a design that no code of the tree runs.
///
/// - A record's version is no number here. A commit refuses every follow that stands on the older record: a thread
///   that read it reads again, and a follow with no answer (`late`) lands no more.
/// - `mark` stands for the takeover fence: the owner's entry ended, its instance detached, and two listings a settle
///   time apart that omit it. The settle outlasts every serving window, so each one is closed behind it, and
///   FENCE-EXCLUSION ends the host's open writes. The host's process can still write to the store.
/// - A preempt moves the reservation. It ends the open writes of the displaced host on the ranges of `ENDS`, the
///   premise END-foreign for each range's queue pair. NEW-EXCLUSION: a host that does not hold submits nothing.
/// - A hit is no step. `canHit` says where a thread can answer one, and the properties judge it in every state. A
///   thread answers inside its window, also with bytes that it read ahead of a preempt.
/// - An INVALIDATE is acknowledged by its page's write while the thread serves, inside its window or not.
/// - A key's objects are numbered in the order of their PUTs, and an INVALIDATE names every object up to the newest.
/// - `leave` is the end of a serving process for a transfer to the other host, or for a flip that the host asks for.
///   The write that it sends lands later (`transfer`, `flip`) or never.
///
/// Where `BOUND` is 0 every `E` and every object is relabelled by its rank among those in use after each step
/// (`ranked`), so a search holds any number of tenures, follows and PUTs, and ends.
///
/// A step of one shard's thread reads that shard and the hosts' part of the state alone, and a step of a host asks of
/// every shard the same (`withdrawn`, `drained`). So a history of several shards, with the steps of all but one left
/// out, is a history of the one. Each rule below speaks of one shard, so one that holds for one follower holds for
/// each of several.
module following {
  /// The steps of a recipe, which `turn` counts and in which the numbers run on. At 0 a search holds every history.
  const BOUND: int
  /// The shards whose threads the instance holds: 0 is the leading one.
  const SHARDS: Set[int]
  /// The ranges whose open writes a preempt ends.
  const ENDS: Set[int]
  /// Whether a late attach request can bring a marked host back ahead of the preempt, outside FENCE-EXCLUSION.
  const RELISTS: bool
  /// The most follows of one record with no answer that can still land.
  pure val LATE = 2
  pure val HOSTS = Set("a", "b")
  pure val SEATS = tuples(HOSTS, SHARDS)
  pure val RECORDS = SHARDS.union(Set(0))
  pure val FOLLOWERS = SHARDS.exclude(Set(0))

  /// A shard's record: the generation, the owner, the leader's `E` it was written under, its own `E`, and the object
  /// that a warm load takes, 0 for none. The leading shard's record is under its own `E`.
  type Record = { g: int, owner: str, under: int, e: int, named: int }
  /// A follow that can still land on the record as it stands.
  type Follow = { owner: str, g: int, under: int }
  /// The session that fenced the page, and the newest object that an acknowledged INVALIDATE removed.
  type Page = { g: int, e: int, removed: int }
  /// A host's process: "down", "led" behind its own write of the leading record, "fenced" behind its preempt, where it
  /// lends its ranges, or "left" behind its exit. `g` and `e` are its leading tenure.
  type Process = { ph: str, g: int, e: int }
  /// A shard's thread: "idle", "reported", "read", "followed" or "serving". `e` is its own tenure, `open` whether its
  /// window is, and `entry` the object that it holds.
  type Thread = { ph: str, e: int, open: bool, entry: int }
  /// `sent` is the write of the leading record that an ended process left on its way: "transfer", "flip" or "".
  /// `media` holds the object on each volume's place of a shard. `writes` holds each open write's object, 0 for none
  /// and `ORPHAN` where no thread takes its completion. `fell` is history that one property reads.
  type State = {
    records: int -> Record, sent: str, late: int -> Set[Follow], pages: int -> Page, holder: int -> str,
    media: (int, int) -> int, writes: (str, int) -> int, marked: Set[str], processes: str -> Process,
    threads: (str, int) -> Thread, fell: bool
  }
  var st: State
  var turn: int
  /// The environment has stopped: no fault, no exit and no work starts any more.
  var calm: bool

  pure val DOWN: Process = { ph: "down", g: 0, e: 0 }
  pure val IDLE: Thread = { ph: "idle", e: 0, open: false, entry: 0 }
  pure val ORPHAN = -1
  pure def other(h: str): str = if (h == "a") "b" else "a"
  pure def most(xs: Set[int]): int = xs.fold(0, (m, x) => if (x > m) x else m)

  /// Whether the record stands above the leading tenure `p`: a later generation, or a later leader of the same one.
  pure def above(r: Record, p: Process): bool = r.g > p.g or (r.g == p.g and r.under > p.e)
  /// Whether `new` has a lower (generation, `under`) than `old`, the oracle's own comparison.
  pure def falls(new: Record, old: Record): bool = new.g < old.g or (new.g == old.g and new.under < old.under)
  /// The volume that a host's process works on: the spare of a flip is volume 2 and belongs to its new owner.
  pure def volumeOf(s: State, h: str): int = {
    val lead = s.records.get(0)
    if (lead.g == 2 and lead.owner == h) 2 else 1
  }
  /// The leading record names the tenure of the host's process.
  pure def leads(s: State, h: str): bool = {
    val lead = s.records.get(0)
    val p = s.processes.get(h)
    p.ph != "down" and lead.g == p.g and lead.owner == h and lead.e == p.e
  }
  /// The shard's record names the thread's own tenure.
  pure def names(s: State, h: str, k: int): bool = {
    val r = s.records.get(k)
    val p = s.processes.get(h)
    r.g == p.g and r.owner == h and r.under == p.e and r.e == s.threads.get((h, k)).e
  }
  /// The host holds the reservation of its volume and its commands reach it, which its own Report shows.
  pure def holds(s: State, h: str): bool =
    s.holder.get(volumeOf(s, h)) == h and (volumeOf(s, h) == 2 or not(s.marked.contains(h)))
  /// The host runs no process that leads or lends.
  pure def over(s: State, h: str): bool = s.processes.get(h).ph == "down" or s.processes.get(h).ph == "left"
  pure def withdrawn(s: State, h: str): bool = FOLLOWERS.forall(k => s.threads.get((h, k)).ph == "idle")
  pure def drained(s: State, h: str): bool = SHARDS.forall(k => s.writes.get((h, k)) == 0)
  /// The objects of shard `k` that a thread, a record or an open write holds.
  pure def objects(s: State, k: int): Set[int] =
    HOSTS.map(h => s.threads.get((h, k)).entry).union(HOSTS.map(h => s.writes.get((h, k))))
      .union(Set(s.records.get(k).named)).filter(o => o > 0)
  pure def newest(s: State, k: int): int =
    most(objects(s, k).union(Set(s.pages.get(k).removed, s.media.get((1, k)), s.media.get((2, k)))))

  /// The thread of `at` is `t`. An idle thread takes no completion any more.
  pure def seated(s: State, at: (str, int), t: Thread): State = {
    ...s, threads: s.threads.set(at, t),
    writes: if (t.ph == "idle" and s.writes.get(at) != 0) s.writes.set(at, ORPHAN) else s.writes
  }
  /// The host's process is `p` and none of its threads runs.
  pure def emptied(s: State, h: str, p: Process): State = {
    ...s, processes: s.processes.set(h, p),
    threads: SEATS.mapBy(at => if (at._1 == h) IDLE else s.threads.get(at)),
    writes: SEATS.mapBy(at => if (at._1 == h and s.writes.get(at) != 0) ORPHAN else s.writes.get(at))
  }
  /// No open write of the host on a range of `ranges` lands any more.
  pure def ended(s: State, h: str, ranges: Set[int]): State = {
    ...s, writes: SEATS.mapBy(at => if (at._1 == h and ranges.contains(at._2)) 0 else s.writes.get(at))
  }
  /// Shard `k`'s record takes `r`, and every follow that stands on the older record is refused.
  pure def committed(s: State, k: int, r: Record): State = {
    ...s, records: s.records.set(k, r), late: s.late.set(k, Set()), sent: if (k == 0) "" else s.sent,
    fell: s.fell or falls(r, s.records.get(k)),
    threads: SEATS.mapBy(at => if (at._2 == k and s.threads.get(at).ph == "read")
      { ...s.threads.get(at), ph: "reported" } else s.threads.get(at))
  }
  /// The record that the follow `w` of `r` writes. Another generation has another volume, so `E` starts again at 1
  /// and the record names nothing.
  pure def followed(r: Record, w: Follow): Record =
    if (w.g == r.g) { ...r, owner: w.owner, under: w.under, e: r.e + 1 }
    else { g: w.g, owner: w.owner, under: w.under, e: 1, named: 0 }

  pure def rank(x: int, used: Set[int]): int = 1 + used.filter(y => y < x).size()
  /// The state with nothing that no later step reads: a name that an INVALIDATE removed, a removal below every object
  /// in use, and a place whose bytes no record and no thread names.
  pure def trimmed(s: State): State = {
    val named = { ...s, records: RECORDS.mapBy(k => {
      val r = s.records.get(k)
      if (SHARDS.contains(k) and r.named <= s.pages.get(k).removed) { ...r, named: 0 } else r
    }) }
    { ...named,
      pages: SHARDS.mapBy(k => {
        val page = s.pages.get(k)
        { ...page, removed: most(objects(named, k).filter(o => o <= page.removed)) }
      }),
      media: s.media.keys().mapBy(at =>
        if (named.records.get(at._2).named == s.media.get(at)
          or HOSTS.exists(h => named.threads.get((h, at._2)).entry == s.media.get(at))) s.media.get(at) else 0) }
  }
  /// Each `E` of a generation becomes its rank among those in use, the leading ones with every `under` and each
  /// follower's own apart. Each object becomes its rank among those of its shard. No step compares an `E` of one
  /// generation with an `E` of another.
  pure def ranked(full: State): State = {
    val s = trimmed(full)
    pure def leading(g: int, x: int): int = rank(x,
      RECORDS.map(k => s.records.get(k)).filter(r => r.g == g).map(r => r.under)
        .union(HOSTS.map(h => s.processes.get(h)).filter(p => p.g == g).map(p => p.e))
        .union(FOLLOWERS.map(k => s.late.get(k)).flatten().filter(w => w.g == g).map(w => w.under))
        .union(SHARDS.filter(k => k == 0).map(k => s.pages.get(k)).filter(p => p.g == g).map(p => p.e)))
    pure def session(k: int, g: int, x: int): int =
      if (k == 0) leading(g, x)
      else rank(x, Set(s.records.get(k)).filter(r => r.g == g).map(r => r.e)
        .union(Set(s.pages.get(k)).filter(p => p.g == g).map(p => p.e))
        .union(HOSTS.filter(h => s.processes.get(h).g == g and s.threads.get((h, k)).e > 0)
          .map(h => s.threads.get((h, k)).e)))
    pure def object(k: int, x: int): int = if (x <= 0) x else rank(x, objects(s, k))
    { ...s,
      records: RECORDS.mapBy(k => {
        val r = s.records.get(k)
        { ...r, under: leading(r.g, r.under), e: session(k, r.g, r.e),
          named: if (SHARDS.contains(k)) object(k, r.named) else 0 }
      }),
      late: FOLLOWERS.mapBy(k => s.late.get(k).map(w => { ...w, under: leading(w.g, w.under) })),
      pages: SHARDS.mapBy(k => {
        val p = s.pages.get(k)
        { ...p, e: session(k, p.g, p.e), removed: object(k, p.removed) }
      }),
      processes: HOSTS.mapBy(h => {
        val p = s.processes.get(h)
        if (p.ph == "down") DOWN else { ...p, e: leading(p.g, p.e) }
      }),
      threads: SEATS.mapBy(at => {
        val t = s.threads.get(at)
        { ...t, e: if (t.e == 0) 0 else session(at._2, s.processes.get(at._1).g, t.e), entry: object(at._2, t.entry) }
      }),
      media: s.media.keys().mapBy(at => object(at._2, s.media.get(at))),
      writes: SEATS.mapBy(at => object(at._2, s.writes.get(at))) }
  }

  action init = all {
    st' = {
      records: RECORDS.mapBy(k => { g: 1, owner: "a", under: if (k == 0) 1 else 0, e: if (k == 0) 1 else 0, named: 0 }),
      sent: "", late: FOLLOWERS.mapBy(_ => Set()), pages: SHARDS.mapBy(_ => { g: 1, e: 0, removed: 0 }),
      holder: Map(1 -> "a", 2 -> ""), media: tuples(Set(1, 2), SHARDS).mapBy(_ => 0), writes: SEATS.mapBy(_ => 0),
      marked: Set(), processes: Map("a" -> { ph: "fenced", g: 1, e: 1 }, "b" -> DOWN),
      threads: SEATS.mapBy(_ => IDLE), fell: false
    },
    turn' = 0, calm' = false
  }
  action moved(s: State): bool = all {
    if (BOUND == 0) all { turn' = turn, st' = ranked(s) } else all { turn < BOUND, turn' = turn + 1, st' = s },
    calm' = calm,
  }

  /// The takeover fence stands on the owner's host while the other host can take the volume.
  action mark(h: str): bool = {
    val lead = st.records.get(0)
    val shut = { ...st, marked: Set(h),
      threads: SEATS.mapBy(at => if (at._1 == h) { ...st.threads.get(at), open: false } else st.threads.get(at)) }
    all { not(calm), lead.g == 1, lead.owner == h, st.marked == Set(), moved(ended(shut, h, SHARDS)) }
  }
  /// The marked host is attached anew, under another key, once it neither owns nor holds and its process ended.
  action attach(h: str): bool = all {
    not(calm), st.marked.contains(h), st.records.get(0).owner != h, st.records.get(0).g == 1, st.holder.get(1) != h,
    over(st, h), moved({ ...st, marked: Set() })
  }
  /// A late attach request brings the marked host back while it still holds its volume's reservation.
  action relist(h: str): bool = all {
    RELISTS, not(calm), st.marked.contains(h), st.records.get(0).owner != h, st.holder.get(1) == h,
    moved({ ...st, marked: Set() })
  }
  /// The host's process takes the leading record at the next `E`. A write whose answer is lost is this and `kill`.
  pure def led(s: State, h: str): State = {
    val lead = s.records.get(0)
    val e = lead.e + 1
    emptied(committed(s, 0, { ...lead, owner: h, under: e, e: e }), h, { ph: "led", g: lead.g, e: e })
  }
  /// The owner's restart. Its connect ends the open writes of its own host.
  action restart(h: str): bool = all {
    over(st, h), st.records.get(0).owner == h,
    st.records.get(0).g == 2 or not(st.marked.contains(h)), moved(ended(led(st, h), h, SHARDS))
  }
  /// The takeover by the other host behind the owner's mark.
  action takeover(h: str): bool = all {
    over(st, h), st.records.get(0).owner == other(h), st.records.get(0).g == 1,
    st.marked == Set(other(h)), moved(led(st, h))
  }
  /// The preempt behind a read of the leading record that still names the process's tenure, with the Report behind it.
  /// It takes the reservation from another holder, ends that host's open writes on the ranges of `ENDS`, and lets the
  /// process lend its ranges.
  action preempt(h: str): bool = {
    val volume = volumeOf(st, h)
    val taken = { ...st, holder: st.holder.set(volume, h),
      processes: st.processes.setBy(h, p => { ...p, ph: "fenced" }) }
    all { st.processes.get(h).ph == "led", leads(st, h), volume == 2 or not(st.marked.contains(h)),
      moved(if (st.holder.get(volume) == other(h)) ended(taken, other(h), ENDS) else taken) }
  }
  /// The host stops at any point. Its open writes can still land.
  action kill(h: str): bool = all {
    not(calm), st.processes.get(h).ph != "down", moved(emptied(st, h, DOWN))
  }

  /// A passing Report of the thread's own queue pair opens its window. A follower's idle thread starts with it, on a
  /// range with no open write, while its process lends.
  action report(h: str, k: int): bool = {
    val t = st.threads.get((h, k))
    val starts = t.ph == "idle"
    all { if (starts) st.processes.get(h).ph == "fenced" and k != 0 and st.writes.get((h, k)) == 0 else not(t.open),
      holds(st, h),
      moved({ ...st, threads: st.threads.set((h, k),
        { ...t, ph: if (starts) "reported" else t.ph, open: true }) }) }
  }
  /// A follower's thread reads its shard's record and gives up where that stands above its leader's tenure.
  action read(h: str, k: int): bool = {
    val t = st.threads.get((h, k))
    val r = st.records.get(k)
    all { k != 0, t.ph == "reported",
      moved(seated(st, (h, k), if (above(r, st.processes.get(h))) IDLE else { ...t, ph: "read" })) }
  }
  /// The follow over the record that the thread read. The acknowledged one gives the thread its tenure. Where no answer
  /// comes the write can still land, and the thread reads again and follows again behind the same Report.
  action follow(h: str, k: int, answered: bool): bool = {
    val p = st.processes.get(h)
    val t = st.threads.get((h, k))
    val w: Follow = { owner: h, g: p.g, under: p.e }
    val r = followed(st.records.get(k), w)
    all { k != 0, t.ph == "read", answered or (not(calm) and st.late.get(k).size() < LATE),
      moved(
        if (answered) seated(committed(st, k, r), (h, k), { ...t, ph: "followed", e: r.e, entry: r.named })
        else seated({ ...st, late: st.late.setBy(k, ws => ws.union(Set(w))) }, (h, k), { ...t, ph: "reported" })) }
  }
  /// A follow with no answer lands on the record that it was sent over.
  action landFollow(k: int, w: Follow): bool = all {
    st.late.get(k).contains(w), moved(committed(st, k, followed(st.records.get(k), w)))
  }
  /// A follower's thread fences its page and reads its range behind its acknowledged follow. For shard 0 the process
  /// does so once in its tenure, ahead of that thread's Report. The thread holds what the record names unless the page
  /// removed it, and serves. A thread whose host does not hold, or whose page a later tenure fenced, ends.
  action load(h: str, k: int): bool = {
    val p = st.processes.get(h)
    val t = st.threads.get((h, k))
    val page = st.pages.get(k)
    val mine = if (k == 0) { ...t, e: p.e, entry: st.records.get(0).named } else t
    val entry = if (mine.entry > page.removed) mine.entry else 0
    val fences = holds(st, h) and (page.g < p.g or (page.g == p.g and page.e <= mine.e))
    all { t.ph == (if (k == 0) "idle" else "followed"),
      k == 0 implies (p.ph == "fenced" and leads(st, h) and page != { ...page, g: p.g, e: p.e }),
      moved(
        if (fences) { ...st, threads: st.threads.set((h, k), { ...mine, ph: "serving", entry: entry }),
          pages: st.pages.set(k, { ...page, g: p.g, e: mine.e }) }
        else seated(st, (h, k), IDLE)) }
  }
  /// The thread's window ends.
  action lapse(h: str, k: int): bool = all {
    not(calm), st.threads.get((h, k)).open,
    moved({ ...st, threads: st.threads.setBy((h, k), t => { ...t, open: false }) })
  }
  /// A thread ends at any point: by what a record or its Report shows, by a fault or on request. The leading shard's
  /// starts no second time in its process, whose other threads can serve on until they are stopped.
  action stop(h: str, k: int): bool = all {
    not(calm), st.threads.get((h, k)).ph != "idle", moved(seated(st, (h, k), IDLE))
  }
  /// The process of the leading owner exits for a transfer or for a flip that the host asks for, and sends that write.
  /// Each follower's thread has withdrawn, for a transfer each write has its completion, and the leading thread
  /// withdraws here. The process lends no range again.
  action leave(h: str, what: str): bool = {
    val alone = if (SHARDS.contains(0)) seated(st, (h, 0), IDLE) else st
    all { not(calm), st.processes.get(h).ph == "fenced", leads(st, h), st.records.get(0).g == 1, withdrawn(st, h),
      what == "flip" or (drained(st, h) and st.marked == Set()),
      moved({ ...alone, sent: what, processes: st.processes.setBy(h, p => { ...p, ph: "left" }) }) }
  }
  /// The transfer lands: the leading record names the other host at the next `E`.
  action transfer: bool = {
    val lead = st.records.get(0)
    all { st.sent == "transfer", not(st.marked.contains(other(lead.owner))),
      moved(committed(st, 0, { ...lead, owner: other(lead.owner), under: lead.e + 1, e: lead.e + 1 })) }
  }
  /// The other host becomes the owner of a new generation on its own volume, behind the displaced owner's mark or on
  /// that owner's request.
  action flip: bool = {
    val lead = st.records.get(0)
    val heir = other(lead.owner)
    all { lead.g == 1, st.sent == "flip" or (st.marked.contains(lead.owner) and not(calm)),
      over(st, heir), not(st.marked.contains(heir)),
      moved(committed(st, 0, { g: 2, owner: heir, under: 0, e: 0, named: 0 })) }
  }

  /// The thread sends one write of a new object to its range's place, once no name needs what lies there.
  action publish(h: str, k: int): bool = {
    val t = st.threads.get((h, k))
    all { not(calm), t.ph == "serving", t.open, holds(st, h), t.entry == 0, st.writes.get((h, k)) == 0,
      names(st, h, k) implies st.records.get(k).named <= st.pages.get(k).removed,
      moved({ ...st, writes: st.writes.set((h, k), newest(st, k) + 1) }) }
  }
  /// An open write lands. A thread that still holds the reservation takes its completion and holds the object. The
  /// object of any other write is one that no thread and no record names, 0 on the place.
  action land(h: str, k: int): bool = {
    val w = st.writes.get((h, k))
    val taken = w > 0 and holds(st, h)
    val landed = { ...st, writes: st.writes.set((h, k), 0),
      media: st.media.set((volumeOf(st, h), k), if (taken) w else 0) }
    all { w != 0,
      moved(if (taken) { ...landed, threads: st.threads.setBy((h, k), t => { ...t, entry: w }) } else landed) }
  }
  /// The thread writes into its record, by the record's exact version, that a warm load takes the object it holds.
  action certify(h: str, k: int): bool = {
    val t = st.threads.get((h, k))
    val r = st.records.get(k)
    all { not(calm), t.ph == "serving", names(st, h, k), t.entry != 0, r.named != t.entry,
      moved(committed(st, k, { ...r, named: t.entry })) }
  }
  /// An INVALIDATE of every object up to the newest is acknowledged: the page that the thread fenced took it. The
  /// thread drops its object, and an open write brings none.
  action invalidate(h: str, k: int): bool = {
    val t = st.threads.get((h, k))
    val page = st.pages.get(k)
    all { not(calm), t.ph == "serving", page.g == st.processes.get(h).g, page.e == t.e, page.removed < newest(st, k),
      moved({ ...st, pages: st.pages.set(k, { ...page, removed: newest(st, k) }),
        threads: st.threads.set((h, k), { ...t, entry: 0 }),
        writes: if (st.writes.get((h, k)) == 0) st.writes else st.writes.set((h, k), ORPHAN) }) }
  }

  def serves(h: str, k: int): bool = st.threads.get((h, k)).ph == "serving" and st.threads.get((h, k)).open
  /// The thread can answer a hit.
  def canHit(h: str, k: int): bool = serves(h, k) and st.threads.get((h, k)).entry != 0
  /// No thread of either host can answer a hit with an object that an acknowledged INVALIDATE removed.
  val removedStaysRemoved = SEATS.forall(at => canHit(at._1, at._2) implies
    st.threads.get(at).entry > st.pages.get(at._2).removed)
  /// A hit that a thread can read from its range now reads the object that it holds, and no other write's bytes. In
  /// the code the check of a record's header turns such a read into a miss.
  val hitReadsItsOwnWrite = SEATS.forall(at => (canHit(at._1, at._2) and holds(st, at._1)) implies
    st.media.get((volumeOf(st, at._1), at._2)) == st.threads.get(at).entry)
  /// At most one host answers hits of a shard.
  val oneHostServes = SHARDS.forall(k => not(HOSTS.forall(h => serves(h, k))))
  /// No write of a shard's record lowers its (generation, `under`).
  val followsNeverFall = not(st.fell)
  /// A thread takes a tenure under which no thread fenced the page before it.
  val tenureTakenOnce = SEATS.forall(at => st.threads.get(at).ph == "followed" implies
    not(st.pages.get(at._2).g == st.processes.get(at._1).g and st.pages.get(at._2).e == st.threads.get(at).e))
  /// No follower's record keeps the present leader from following.
  val leaderMayFollow = HOSTS.forall(h => leads(st, h) implies
    FOLLOWERS.forall(k => not(above(st.records.get(k), st.processes.get(h)))))
  /// Two leaders never share a pair (generation, `E`): a record under the pair of a running process is that host's own.
  val equalPairIsOwn = HOSTS.forall(h => st.processes.get(h).ph != "down" implies FOLLOWERS.forall(k => {
    val r = st.records.get(k)
    (r.g == st.processes.get(h).g and r.under == st.processes.get(h).e) implies r.owner == h
  }))
  val safety = removedStaysRemoved and hitReadsItsOwnWrite and oneHostServes and followsNeverFall and tenureTakenOnce
    and leaderMayFollow and equalPairIsOwn

  /// One step of a host as a whole, or of the write of the leading record that an ended process sent.
  action hostStep = {
    nondet h = HOSTS.oneOf()
    any { mark(h), attach(h), relist(h), restart(h), takeover(h), preempt(h), kill(h), leave(h, "transfer"),
      leave(h, "flip"), transfer, flip }
  }
  /// One step of a shard's thread, or the landing of one of its writes.
  action threadStep = {
    nondet at = SEATS.oneOf()
    any { report(at._1, at._2), read(at._1, at._2), follow(at._1, at._2, true), follow(at._1, at._2, false),
      load(at._1, at._2), lapse(at._1, at._2), stop(at._1, at._2), publish(at._1, at._2), land(at._1, at._2),
      certify(at._1, at._2), invalidate(at._1, at._2) }
  }
  action lateStep = {
    nondet k = FOLLOWERS.oneOf()
    nondet w = st.late.get(k).oneOf()
    landFollow(k, w)
  }
  action step = any { hostStep, threadStep, lateStep }
  /// The step with the point behind which the environment stops.
  action calmStep = any { step, all { not(calm), calm' = true, st' = st, turn' = turn } }
  def served(k: int): bool = HOSTS.exists(h => leads(st, h) and serves(h, k))
  /// Behind that point each follower's shard comes to be served by the leader that its volume's record names, from
  /// every state, where each host, each thread and each open write goes on.
  temporal progress = and {
    HOSTS.forall(h => weakFair(any { restart(h), takeover(h) }, (st, turn, calm))),
    HOSTS.forall(h => weakFair(preempt(h), (st, turn, calm))),
    SEATS.forall(at => weakFair(land(at._1, at._2), (st, turn, calm))),
    SEATS.forall(at => weakFair(any { report(at._1, at._2), read(at._1, at._2), follow(at._1, at._2, true),
      load(at._1, at._2) }, (st, turn, calm))),
  } implies always(calm implies eventually(FOLLOWERS.forall(k => served(k))))
}
