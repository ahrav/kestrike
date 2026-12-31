/// One owner of a volume with several fill threads and one writer thread. A fill thread takes an upload from its
/// first frame to its answer. The writer alone holds the volume and submits every command: the uploads' writes, the
/// journal's blocks and the Reports. A thread hands an order over through a ring of its own and takes its end from a
/// ring of its own. The model describes a design that no code of the tree runs.
///
/// - The word is the owner's phase, its window and whether it failed (`admits`). Each thread reads it for itself, and
///   the writer reads it for each order that it takes from a ring (`pick`), one step ahead of the submit (`submit`).
/// - An order and its end name the thread, the write set and its generation. A thread has one write set, and a set one
///   place on the volume. `own` holds the generation: the set's present upload, or an earlier one.
/// - A record is appended with the publication and takes the next block's number. Numbers count from the last block
///   that passed.
/// - `mark` stands for the takeover fence, as in the model of a followed volume: the host's instance is detached and
///   the settle time outlasts every window. A preempt ends no open write. NEW-EXCLUSION: a host that does not hold
///   submits nothing.
/// - The other host's owner is its steps alone: it starts cold, writes objects of its own and acknowledges INVALIDATEs.
/// - A hit is no step. `canHit` says where a thread can answer one, and the properties judge it in every state.
/// - A fill thread reads the word for a publication one step ahead of it as well (`look`, `publish`).
/// - Behind `fault`, a failed queue pair or the end of a thread, the word admits nothing. The writer sees a pair fail
///   in its own poll, with nothing in its hand. What a thread or the writer read the word for ahead of a thread's end
///   can still go one step.
module writer {
  /// The steps of a recipe, which `turn` counts. At 0 a search holds every history.
  const BOUND: int
  const THREADS: Set[int]
  /// The write orders of one upload, numbered from 1.
  const ORDERS: Set[int]
  pure val WRITES = tuples(THREADS, ORDERS)

  /// `ph` is "none", "entered" once the thread counts it, "taking", "cleared" by the word, "waits" behind a
  /// publication whose answer rests on its record, or "due" behind its block's passed end. `body` is "open", "good"
  /// behind its last check, "void" where a check or an order failed, or "removed" by an INVALIDATE on its way.
  /// `handed` counts its orders and `passed` holds those whose passed end the thread took.
  type Upload = { ph: str, body: str, handed: int, passed: Set[int] }
  /// `at` is "none", "ring", "hand" or "device".
  type Write = { at: str, own: bool }
  /// An end in the thread's ring.
  type End = { order: int, own: bool, passed: bool }
  /// `at` is "none", "appended", "ring", "hand", "device", or its end in the thread's ring: "passed" or "not".
  type Block = { at: str, n: int }
  /// `ph` is "serving", "closing" with the intake ended, "withdrawn" or "ended", `failed` "no", "pair" or "thread", and
  /// `report` "none", "passed" or "refused". `still` holds the threads that have answered the drain, and `owes` is
  /// each thread's own count. `heir` is "none", "marked", "named", "holding" or "serving", `elsewhere` whether it has
  /// another volume, and `heirs` the places that hold an object of it. `entries` is "none", "held" or "removed" by an
  /// INVALIDATE that an owner acknowledged. The last six are history that one property each reads.
  type State = {
    ph: str, window: bool, failed: str, report: str, still: Set[int], uploads: int -> Upload,
    writes: (int, int) -> Write, ends: int -> Set[End], blocks: int -> Block, owes: int -> int,
    entries: int -> str, media: (int, int) -> str, holds: bool, heir: str, elsewhere: bool, heirs: Set[int],
    unread: bool, foreign: bool, blind: bool, holed: bool, early: bool, wentOn: bool
  }
  var st: State
  var turn: int

  pure val IDLE: Upload = { ph: "none", body: "open", handed: 0, passed: Set() }
  pure val CLEAR: Write = { at: "none", own: true }
  pure val EMPTY: Block = { at: "none", n: 0 }

  pure def well(s: State): bool = s.failed == "no"
  pure def live(s: State): bool = Set("serving", "closing").contains(s.ph)
  /// The owner's word admits an upload, a write, a publication, an answer and a hit.
  pure def admits(s: State): bool = live(s) and s.window and well(s)
  pure def draining(s: State): bool = Set("closing", "withdrawn").contains(s.ph)
  pure def orders(s: State, t: int): Set[int] = ORDERS.filter(i => s.writes.get((t, i)).at != "none")
  pure def handEmpty(s: State): bool =
    WRITES.forall(w => s.writes.get(w).at != "hand") and THREADS.forall(t => s.blocks.get(t).at != "hand")
  /// The orders of the thread and the ends in its ring.
  pure def standing(s: State, t: int): int =
    orders(s, t).size() + s.ends.get(t).size() + (if (Set("none", "appended").contains(s.blocks.get(t).at)) 0 else 1)
  /// The number of the next block.
  pure def numbered(s: State): int = 1 + THREADS.fold(0, (m, t) => if (s.blocks.get(t).n > m) s.blocks.get(t).n else m)
  /// The end of the write `w` lies in its thread's ring.
  pure def ended(s: State, w: (int, int), passed: bool): State = {
    ...s, writes: s.writes.set(w, CLEAR),
    ends: s.ends.setBy(w._1, es => es.union(Set({ order: w._2, own: s.writes.get(w).own, passed: passed })))
  }
  /// The upload of the thread is over: its orders and ends are those of an earlier generation.
  pure def left(s: State, t: int): State = {
    ...s, uploads: s.uploads.set(t, IDLE),
    writes: s.writes.keys().mapBy(w =>
      if (w._1 == t and s.writes.get(w).at != "none") { ...s.writes.get(w), own: false } else s.writes.get(w)),
    ends: s.ends.setBy(t, es => es.map(e => { ...e, own: false })),
    media: s.media.keys().mapBy(w =>
      if (w._1 == t and s.media.get(w) == "own" and s.entries.get(t) == "none") "none" else s.media.get(w))
  }

  action init = all {
    st' = {
      ph: "serving", window: false, failed: "no", report: "none", still: Set(), uploads: THREADS.mapBy(_ => IDLE),
      writes: WRITES.mapBy(_ => CLEAR), ends: THREADS.mapBy(_ => Set()), blocks: THREADS.mapBy(_ => EMPTY),
      owes: THREADS.mapBy(_ => 0), entries: THREADS.mapBy(_ => "none"), media: WRITES.mapBy(_ => "none"),
      holds: true, heir: "none", elsewhere: false, heirs: Set(),
      unread: false, foreign: false, blind: false, holed: false, early: false, wentOn: false
    },
    turn' = 0
  }
  action moved(s: State): bool = all {
    if (BOUND == 0) turn' = turn else all { turn < BOUND, turn' = turn + 1 }, st' = s
  }

  /// The thread counts an upload that arrives, ahead of its look at the intake. No order of its set stands in a ring,
  /// in the hand or at the device. Ends of an earlier upload can stand in the thread's ring.
  action enter(t: int): bool = all {
    admits(st), st.uploads.get(t) == IDLE, st.entries.get(t) == "none", orders(st, t) == Set(),
    not(st.still.contains(t)), moved({ ...st, uploads: st.uploads.set(t, { ...IDLE, ph: "entered" }) })
  }
  /// The thread finds the intake open and hands the upload's first order over.
  action begin(t: int): bool = all {
    st.ph == "serving", admits(st), st.uploads.get(t).ph == "entered",
    moved({ ...st, uploads: st.uploads.set(t, { ...IDLE, ph: "taking", handed: 1 }),
      writes: st.writes.set((t, 1), { at: "ring", own: true }), owes: st.owes.setBy(t, n => n + 1) })
  }
  /// The thread hands the upload's next order over.
  action hand(t: int): bool = {
    val i = st.uploads.get(t).handed + 1
    all { well(st), st.uploads.get(t).ph == "taking", ORDERS.contains(i),
      moved({ ...st, uploads: st.uploads.setBy(t, u => { ...u, handed: i }),
        writes: st.writes.set((t, i), { at: "ring", own: true }), owes: st.owes.setBy(t, n => n + 1) }) }
  }
  /// The last check of the upload's body.
  action check(t: int, good: bool): bool = {
    val u = st.uploads.get(t)
    all { well(st), u.ph == "taking", u.body == "open", u.handed == ORDERS.size(),
      moved({ ...st, uploads: st.uploads.set(t, { ...u, body: if (good) "good" else "void" }) }) }
  }
  /// The thread takes an end from its ring, the ends of an earlier upload first. Such an end changes its count alone.
  action take(t: int): bool = {
    nondet e = st.ends.get(t).oneOf()
    val u = st.uploads.get(t)
    val mine = e.own
    val counts = Set("taking", "cleared").contains(u.ph) and mine
    val told = if (e.passed) { ...u, passed: u.passed.union(Set(e.order)) } else { ...u, body: "void" }
    all { well(st), e.own implies st.ends.get(t).forall(o => o.own),
      moved({ ...st, ends: st.ends.setBy(t, es => es.exclude(Set(e))), owes: st.owes.setBy(t, n => n - 1),
        uploads: if (counts) st.uploads.set(t, told) else st.uploads,
        foreign: st.foreign or (counts and not(e.own)) }) }
  }
  /// The thread gives its upload up, or ends one whose answer its word no longer admits.
  action giveUp(t: int): bool = all {
    well(st), st.uploads.get(t) != IDLE, st.ends.get(t).forall(e => e.own), moved(left(st, t))
  }
  /// The thread reads the word for a publication, behind a passed end of each of the upload's orders and the last check
  /// of its body.
  action look(t: int): bool = {
    val u = st.uploads.get(t)
    val whole = u.passed == ORDERS
    val word = admits(st)
    all { u.ph == "taking", whole, u.body == "good", word, st.blocks.get(t) == EMPTY,
      moved({ ...st, uploads: st.uploads.set(t, { ...u, ph: "cleared" }),
        blind: st.blind or u.passed != ORDERS or u.body != "good" or not(admits(st)),
        wentOn: st.wentOn or not(well(st)) }) }
  }
  /// The thread publishes the upload unless an INVALIDATE removed it on its way. The record takes the next block's
  /// number. The answer rests on the record or is given here.
  action publish(t: int, rests: bool): bool = {
    val u = st.uploads.get(t)
    all { u.ph == "cleared", u.body != "removed",
      moved({ ...st, entries: st.entries.set(t, if (u.body == "removed") "removed" else "held"),
        blocks: st.blocks.set(t, { at: "appended", n: numbered(st) }),
        uploads: st.uploads.set(t, if (rests) { ...IDLE, ph: "waits" } else IDLE) }) }
  }
  /// The thread hands its record's block over.
  action handBlock(t: int): bool = all {
    well(st), st.blocks.get(t).at == "appended",
    moved({ ...st, blocks: st.blocks.setBy(t, b => { ...b, at: "ring" }), owes: st.owes.setBy(t, n => n + 1) })
  }
  /// The thread takes the end of its block.
  action takeBlock(t: int): bool = {
    val b = st.blocks.get(t)
    val u = st.uploads.get(t)
    all { well(st), Set("passed", "not").contains(b.at),
      moved({ ...st, blocks: st.blocks.set(t, EMPTY), owes: st.owes.setBy(t, n => n - 1),
        uploads: if (u.ph != "waits") st.uploads
          else st.uploads.set(t, if (b.at == "passed") { ...u, ph: "due" } else IDLE) }) }
  }
  /// The thread gives an answer that rests on its record.
  action answer(t: int): bool = {
    val u = st.uploads.get(t)
    all { u.ph == "due", admits(st),
      moved({ ...st, uploads: st.uploads.set(t, IDLE), early: st.early or u.ph != "due",
        blind: st.blind or not(admits(st)), wentOn: st.wentOn or not(well(st)) }) }
  }

  /// The writer takes a write from a ring into its hand and reads the word. An order that it does not admit ends
  /// unsent.
  action pick(t: int, i: int): bool = {
    val goes = admits(st)
    all { well(st), handEmpty(st), st.writes.get((t, i)).at == "ring",
      moved(if (goes) { ...st, writes: st.writes.setBy((t, i), w => { ...w, at: "hand" }),
          unread: st.unread or not(admits(st)), wentOn: st.wentOn or not(well(st)) }
        else ended(st, (t, i), false)) }
  }
  /// The writer takes the block of the next number, once no other one is at the device, or a block of a tenure that is
  /// over, which ends unsent. A block whose window has ended stays in its ring.
  action pickBlock(t: int): bool = {
    val b = st.blocks.get(t)
    val goes = admits(st)
    val inTurn = b.n == 1 and THREADS.forall(o => st.blocks.get(o).at != "device")
    all { well(st), handEmpty(st), b.at == "ring", if (goes) inTurn else not(live(st)),
      moved({ ...st, blocks: st.blocks.set(t, { ...b, at: if (goes) "hand" else "not" }),
        unread: st.unread or (goes and not(admits(st))) }) }
  }
  /// The writer submits what its hand holds. The device refuses it where the host does not hold.
  action submit: bool = {
    val sent = { ...st, wentOn: st.wentOn or st.failed == "pair" }
    any {
      { nondet w = WRITES.filter(w => st.writes.get(w).at == "hand").oneOf()
        moved(if (st.holds) { ...sent, writes: st.writes.setBy(w, x => { ...x, at: "device" }) }
          else ended(sent, w, false)) },
      { nondet t = THREADS.filter(t => st.blocks.get(t).at == "hand").oneOf()
        moved({ ...sent, blocks: st.blocks.setBy(t, b => { ...b, at: if (st.holds) "device" else "not" }) }) },
    }
  }
  /// A write at the device ends, and where it passed its bytes stand on its place.
  action land(t: int, i: int, passed: bool): bool = {
    val w = st.writes.get((t, i))
    all { w.at == "device",
      moved({ ...ended(st, (t, i), passed), media: st.media.set((t, i), if (passed and w.own) "own" else "none") }) }
  }
  /// A block at the device ends. One that did not pass is written again under its number.
  action landBlock(t: int, passed: bool): bool = {
    val b = st.blocks.get(t)
    all { b.at == "device",
      moved(if (passed) { ...st, holed: st.holed or b.n != 1,
          blocks: THREADS.mapBy(o => if (o == t) { at: "passed", n: 0 } else {
            val other = st.blocks.get(o)
            if (other.n > b.n) { ...other, n: other.n - 1 } else other }) }
        else { ...st, blocks: st.blocks.set(t, { ...b, at: "ring" }) }) }
  }
  /// The writer submits a Report. It passes where the host holds.
  action report: bool = all {
    well(st), handEmpty(st), st.report == "none", live(st),
    moved({ ...st, report: if (st.holds) "passed" else "refused" })
  }
  /// The writer takes the Report's answer. The window counts from the writer's clock ahead of the submit.
  action renew: bool = all {
    well(st), st.report != "none",
    moved({ ...st, report: "none",
      window: st.window or (st.report == "passed" and live(st)) })
  }

  action lapse: bool = all { well(st), st.window, moved({ ...st, window: false }) }
  /// The owner ends its intake.
  action close: bool = all { well(st), st.ph == "serving", moved({ ...st, ph: "closing" }) }
  /// The owner withdraws at any point: its word admits nothing more.
  action withdraw: bool = all {
    well(st), live(st), moved({ ...st, ph: "withdrawn", window: false })
  }
  /// The thread answers the drain once it has no upload, no record to hand over and no order without its end.
  action still(t: int): bool = {
    val quiet = st.uploads.get(t) == IDLE and st.blocks.get(t).at != "appended" and st.owes.get(t) == 0
    all { well(st), draining(st), not(st.still.contains(t)), quiet,
      moved({ ...st, still: st.still.union(Set(t)) }) }
  }
  /// The tenure ends behind the drain.
  action finish: bool = all {
    well(st), draining(st), THREADS.subseteq(st.still), st.report == "none",
    moved({ ...st, ph: "ended", window: false, still: Set() })
  }
  /// The owner opens its next tenure over an empty index.
  action reopen: bool = all {
    well(st), st.ph == "ended", st.heir == "none", st.holds,
    moved({ ...st, ph: "serving", entries: THREADS.mapBy(_ => "none"), media: WRITES.mapBy(_ => "none") })
  }
  /// An INVALIDATE of every object is acknowledged by the owner's page, and an upload on its way is not published.
  action invalidate: bool = all {
    well(st), st.ph == "serving", st.heir != "serving",
    moved({ ...st, entries: THREADS.mapBy(_ => "none"),
      uploads: THREADS.mapBy(t => if (Set("taking", "cleared").contains(st.uploads.get(t).ph))
        { ...st.uploads.get(t), body: "removed" } else st.uploads.get(t)),
      media: WRITES.mapBy(w => if (st.entries.get(w._1) != "none" and st.media.get(w) == "own") "none"
        else st.media.get(w)) })
  }
  /// A queue pair fails, which the writer sees in its own poll, or a thread ends.
  action fault(what: str): bool = all {
    well(st), what == "pair" implies handEmpty(st), moved({ ...st, failed: what })
  }

  /// The owner hands the volume over behind its drain, by a transfer or, with `elsewhere`, by a flip to another volume.
  action handOver(elsewhere: bool): bool = all {
    well(st), st.ph == "ended", st.heir == "none", st.holds,
    moved({ ...st, heir: "named", elsewhere: elsewhere })
  }
  /// The takeover fence stands on the host: its window and its Report are out of time, and its open writes end.
  action mark: bool = {
    val open = WRITES.filter(w => st.writes.get(w).at == "device")
    val cut = open.fold(st, (s, w) => ended(s, w, false))
    all { well(st), st.heir == "none", st.holds,
      moved({ ...cut, heir: "marked", holds: false, window: false,
        report: if (st.report == "none") "none" else "refused",
        media: WRITES.mapBy(w => if (open.contains(w)) "none" else st.media.get(w)),
        blocks: THREADS.mapBy(t => if (st.blocks.get(t).at == "device") { ...st.blocks.get(t), at: "not" }
          else st.blocks.get(t)) }) }
  }
  /// The heir preempts. An open write of this host can still land.
  action preempt: bool = all {
    well(st), Set("marked", "named").contains(st.heir),
    moved({ ...st, heir: "holding", holds: st.holds and st.elsewhere })
  }
  /// The heir fences the page and serves.
  action succeed: bool = all { well(st), st.heir == "holding", moved({ ...st, heir: "serving" }) }
  action heirWrites(t: int): bool = all {
    well(st), st.heir == "serving", not(st.elsewhere), not(st.heirs.contains(t)),
    moved({ ...st, heirs: st.heirs.union(Set(t)),
      media: WRITES.mapBy(w => if (w._1 == t) "heir" else st.media.get(w)) })
  }
  /// The heir acknowledges an INVALIDATE of every object so far.
  action heirRemoves: bool = all {
    well(st), st.heir == "serving", st.heirs != Set() or THREADS.exists(t => st.entries.get(t) == "held"),
    moved({ ...st, heirs: Set(),
      entries: THREADS.mapBy(t => if (st.entries.get(t) == "held") "removed" else st.entries.get(t)),
      media: WRITES.mapBy(w => if (st.media.get(w) == "heir") "none" else st.media.get(w)) })
  }

  /// A thread of the owner can answer a hit of the object on the place of `t`.
  def canHit(t: int): bool = admits(st) and st.entries.get(t) != "none"
  /// Rule 1. The writer read a word that admits it for each order that it took to submit.
  val sentUnderItsWord = not(st.unread)
  /// Rule 2. Where the tenure has ended no order, end, upload or Report stands anywhere.
  val drainedHoldsNothing = st.ph == "ended" implies (st.report == "none" and THREADS.forall(t =>
    standing(st, t) == 0 and st.blocks.get(t) == EMPTY and st.uploads.get(t) == IDLE))
  val countIsTrue = THREADS.forall(t => st.owes.get(t) == standing(st, t))
  /// Rule 3. No upload took an effect from an end of an earlier one.
  val endsGoHome = not(st.foreign)
  /// Rule 4. The bytes of a published object stand on its place as long as the host holds. The word was read for its
  /// publication behind each of its passed ends and its body's check, and it admitted.
  val publishedIsWhole = not(st.blind) and WRITES.forall(w =>
    (st.entries.get(w._1) == "held" and st.holds) implies st.media.get(w) == "own")
  /// Rule 5. The blocks passed in the order of their numbers, one is open at a time, and no answer that rests on a
  /// record went ahead of its block.
  val journalInItsOrder = not(st.holed) and not(st.early)
    and THREADS.filter(t => Set("hand", "device").contains(st.blocks.get(t).at)).size() <= 1
  /// Rule 6. Behind a failed pair nothing was submitted, and behind any failure no word was read that admits an order,
  /// a publication, an answer or a hit.
  val fateIsShared = not(st.wentOn) and THREADS.forall(t => canHit(t) implies well(st))
  /// No thread can answer a hit with an object that an acknowledged INVALIDATE removed.
  val removedStaysRemoved = THREADS.forall(t => canHit(t) implies st.entries.get(t) != "removed")
  /// A hit reads the object that its owner holds, at this host and at the heir.
  val hitReadsItsOwnWrite = WRITES.forall(w => and {
    (canHit(w._1) and st.holds) implies st.media.get(w) == "own",
    st.heirs.contains(w._1) implies st.media.get(w) == "heir",
  })
  /// At most one host answers hits.
  val oneHostServes = not(st.heir == "serving" and admits(st))
  val safety = sentUnderItsWord and drainedHoldsNothing and countIsTrue and endsGoHome and publishedIsWhole
    and journalInItsOrder and fateIsShared and removedStaysRemoved and hitReadsItsOwnWrite and oneHostServes

  action threadStep = {
    nondet t = THREADS.oneOf()
    any { enter(t), begin(t), hand(t), check(t, true), check(t, false), take(t), giveUp(t), look(t), publish(t, true),
      publish(t, false), handBlock(t), takeBlock(t), answer(t), still(t) }
  }
  action writerStep = {
    nondet w = WRITES.oneOf()
    any { pick(w._1, w._2), pickBlock(w._1), submit, report, renew, land(w._1, w._2, true), land(w._1, w._2, false),
      landBlock(w._1, true), landBlock(w._1, false) }
  }
  action ownerStep = any { lapse, close, withdraw, finish, reopen, invalidate, fault("pair"), fault("thread"),
    handOver(true), handOver(false) }
  action heirStep = {
    nondet t = THREADS.oneOf()
    any { mark, preempt, succeed, heirWrites(t), heirRemoves }
  }
  action step = any { threadStep, writerStep, ownerStep, heirStep }
  /// A withdrawal comes to its end, or the owner fails, where each thread, the writer and each order at the device go
  /// on.
  temporal withdrawalEnds = and {
    THREADS.forall(t => weakFair(any { giveUp(t), take(t), handBlock(t), takeBlock(t), still(t) }, (st, turn))),
    WRITES.forall(w => weakFair(any { pick(w._1, w._2), pickBlock(w._1) }, (st, turn))),
    WRITES.forall(w => weakFair(land(w._1, w._2, true), (st, turn))),
    THREADS.forall(t => weakFair(landBlock(t, true), (st, turn))),
    weakFair(any { submit, renew, finish }, (st, turn)),
  } implies always(st.ph == "withdrawn" implies eventually(st.ph == "ended" or not(well(st))))
}
