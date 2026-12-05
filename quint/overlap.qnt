/// The overlap of a former single-reach owner F and the next execution N on its host, as the code stands: one
/// shard record, F at `E = n` on a record-basis serving machine, N's same-host restart that connects to the device
/// ahead of its bump, and one tick counter that both share. Each step is one act of F, of N, of the store or of the
/// clock. The model claims no property: it searches four targets H1 to H4 in three configurations of the device
/// lock, and each ghost field below is the oracle's record of a send, a commit or an acknowledgment, which no guard
/// reads.
///
/// - `L`: F's lock is free only after a successful detach of its driver or the end of its process, and F admits no
///   hit once its driver is detached.
/// - `D`: `L` with the second premise dropped: F's machine keeps the window it had after the detach.
/// - `U`: the lock left unchecked: N connects whatever F holds.
///
/// A field that no later step reads takes one value: a withdrawn or ended machine holds no bound, an answered read
/// leaves F's outstanding set, and N's machine holds no bound once it acknowledged. Every step adds one to a count
/// the state keeps (the clock, the sends, the replies, the replies handed over after a stall, the stall and its end,
/// the detach, the release, the end, N's phase and reads, and the one ghost field a case watches), so two histories
/// that reach one state take the same number of steps.
module overlap {
  const BOUND: int
  const CONFIG: str
  /// The one target or control a case searches: the oracle records that one alone, so a ghost field of another
  /// case adds no state.
  const WATCH: str
  /// The window's length, the clock's horizon and the read counts.
  pure val DELTA = 3
  pure val HORIZON = 7
  pure val F_READS = 3
  pure val N_READS = 2
  pure val NONE = -1
  pure val FE = 1
  pure val NE = 2
  /// An outstanding read of F: its send sample, and `pending` or the reply it holds while F stalls.
  type Read = {sentAt: int, result: str}
  /// A serving machine: its state, the window `[start, end)` and the last close (`expired_at`).
  type Machine = {state: str, start: int, end: int, closed: int}
  /// The oracle's ghost record: F's last genuine naming send, N's commit and acknowledgment, each target once
  /// reached, and each control once reached.
  type Ghost = {
    naming: int, commitAt: int, h1: bool, h2: bool, h3: bool, h4: bool, hit: bool, closedByFailed: bool,
    ackFree: bool, afterCommit: bool, barred: bool, late: bool
  }
  type S = {
    clock: int, recE: int, out: Set[Read], sent: int, lastSend: int, m: Machine, lock: str, driver: str,
    ended: bool, stalled: bool, stalls: int, handed: int, nPhase: str, nm: Machine, nReads: int, g: Ghost
  }
  var s: S
  var turn: int

  pure val GONE = {state: "Gone", start: NONE, end: NONE, closed: NONE}
  pure def inWindow(start: int, end: int, now: int): bool = start != NONE and end != NONE and start <= now and now < end
  pure def later(a: int, b: int): int = if (a > b) a else b
  pure def sooner(a: int, b: int): int = if (a < b) a else b
  /// `Machine::renew_after_close`: a renewal sent at or before the last close renews nothing; otherwise the start
  /// moves to the later start and the end to the later end (`Machine::renew`).
  pure def refresh(m: Machine, at: int): Machine =
    if (m.state != "Serving" or (m.closed != NONE and at <= m.closed)) m
    else {...m, start: if (m.start == NONE) at else later(m.start, at),
      end: if (m.end == NONE) at + DELTA else later(m.end, at + DELTA)}
  /// `Machine::expire`: the last close moves to `now` and the end to the sooner of the end and `now`.
  pure def expire(m: Machine, now: int): Machine =
    if (m.state != "Serving") m
    else {...m, closed: if (m.closed == NONE) now else later(m.closed, now), end: if (m.end == NONE) NONE else sooner(m.end, now)}
  /// `Machine::read_failed`: a failed read sent after the window's start, or with no start, closes it at its send.
  pure def readFailed(m: Machine, sentAt: int): Machine =
    if (m.state != "Serving" or (m.start != NONE and sentAt <= m.start)) m else expire(m, sentAt)
  /// `Machine::withdraw`: a record naming another tenure withdraws (`Cause::Flipped`) and drops both bounds.
  pure def withdraw(m: Machine): Machine = if (m.state != "Serving") m else GONE
  /// The owner steps a due expiry before the evidence it delivers.
  pure def due(m: Machine, now: int): Machine = if (m.end != NONE and now >= m.end) expire(m, now) else m

  pure def alive(st: S): bool = not(st.ended)
  pure def watched(names: Set[str]): bool = names.contains(WATCH)
  pure def inFlight(st: S): bool = st.out != Set()
  /// F can admit a hit at `now`: its process runs, its machine serves inside its window, and in `L` its driver is
  /// attached. A stalled F counts, since it resumes.
  pure def canAdmit(st: S): bool =
    alive(st) and st.m.state == "Serving" and inWindow(st.m.start, st.m.end, st.clock) and
      not(CONFIG == "L" and st.driver == "detached")
  /// N connects only once F's lock is free, except in `U`.
  pure def lockBars(st: S): bool = CONFIG != "U" and st.lock == "held"
  /// The answer reaches a live F, which steps its machine at the read's `sent_at` (`host::renewal`) behind any
  /// expiry due; a naming result records its send in the ghost field `naming`.
  pure def delivered(st: S, r: Read): S = {
    val m = due(st.m, st.clock)
    val stepped = if (r.result == "naming") refresh(m, r.sentAt)
      else if (r.result == "other") withdraw(m) else readFailed(m, r.sentAt)
    val closes = r.result == "failed" and stepped.end == r.sentAt and stepped.closed == r.sentAt
    {...st, m: stepped, out: st.out.exclude(Set(r)), g: {...st.g,
      naming: if (r.result == "naming" and watched(Set("H1", "witnessPastNaming"))) later(st.g.naming, r.sentAt)
        else st.g.naming,
      closedByFailed: st.g.closedByFailed or (WATCH == "witnessClosedByFailedRead" and closes),
      late: st.g.late or (WATCH == "witnessLateDelivery" and st.clock >= r.sentAt + DELTA),
      afterCommit: st.g.afterCommit or (st.g.commitAt != NONE and r.sentAt <= st.g.commitAt)}}
  }
  /// An answer that comes after F's process ended lands and steps nothing.
  pure def landed(st: S, r: Read): S =
    {...st, out: st.out.exclude(Set(r)), g: {...st.g,
      afterCommit: st.g.afterCommit or (st.g.commitAt != NONE and r.sentAt <= st.g.commitAt)}}

  action init = all {
    s' = {clock: 0, recE: FE, out: Set(), sent: 0, lastSend: NONE,
      m: {state: "Serving", start: 0, end: DELTA, closed: NONE}, lock: "held", driver: "attached", ended: false,
      stalled: false, stalls: 0, handed: 0, nPhase: "idle", nm: {...GONE, state: "PreBoundary"}, nReads: 0,
      g: {naming: 0, commitAt: NONE, h1: false, h2: false, h3: false, h4: false, hit: false,
        closedByFailed: false, ackFree: false, afterCommit: false, barred: false, late: false}},
    turn' = 0
  }
  /// The fields no later step reads take one value: a start below every outstanding send and the clock reads as 0,
  /// an end at or below the clock as 0, a last close below every outstanding send and the clock as none, a last send
  /// below the clock as none, and the machine of a detached F in `L` as gone.
  pure def below(t: int, now: int, sends: Set[int]): bool = t < now and sends.forall(x => x > t)
  pure def settled(m: Machine, now: int, sends: Set[int]): Machine =
    {...m, start: if (m.start != NONE and below(m.start, now, sends)) 0 else m.start,
      end: if (m.end != NONE and m.end <= now) 0 else m.end,
      closed: if (m.closed != NONE and below(m.closed, now, sends)) NONE else m.closed}
  pure def norm(st: S): S = {
    val sends = st.out.map(r => r.sentAt)
    {...st, lastSend: if (st.lastSend < st.clock) NONE else st.lastSend,
      m: if (CONFIG == "L" and st.driver == "detached") GONE else settled(st.m, st.clock, sends),
      nm: settled(st.nm, st.clock, Set())}
  }
  action moved(st: S): bool = all {turn < BOUND, turn' = turn + 1, s' = norm(st)}

  /// The shared clock advances one tick, also while F stalls and while its reads fail.
  action advance = all {s.clock < HORIZON, moved({...s, clock: s.clock + 1})}
  /// `Renewal::read`: F samples `sent_at` and sends one read of the shard record, at most one a period.
  action fSend = all {alive(s), not(s.stalled), s.driver == "attached", s.m.state == "Serving", s.sent < F_READS,
    s.lastSend < s.clock,
    moved({...s, sent: s.sent + 1, lastSend: s.clock, out: s.out.union(Set({sentAt: s.clock, result: "pending"}))})}
  /// The store's reply to a read of F: the record as it stands at this step, between the send and the reply, or no
  /// value. A running F takes the reply at once, a stalled F holds it until it resumes, and after F's end it lands.
  action answer(r: Read, ok: bool): bool = {
    val replied = {...r, result: if (not(ok)) "failed" else if (s.recE == FE) "naming" else "other"}
    val held = {...s, out: s.out.exclude(Set(r)).union(Set(replied))}
    all {s.out.contains(r), r.result == "pending",
      moved(if (s.ended) landed(s, r) else if (s.stalled) held else delivered(s, replied))}
  }
  /// A reply that came while F stalled reaches it once it resumes, or lands once its process ended.
  action deliver(r: Read): bool = all {s.out.contains(r), r.result != "pending", s.ended or not(s.stalled),
    moved({...(if (s.ended) landed(s, r) else delivered(s, r)), handed: s.handed + 1})}
  /// `admit` at the machine's standing: the oracle judges the hit against F's last genuine naming send, N's commit
  /// and N's acknowledgment. A hit that records nothing new leaves the state as it was, so the search takes only
  /// hits that change the record.
  action fHit = {
    val g = {...s.g, hit: WATCH == "witnessHitInWindow",
      h1: s.g.h1 or (WATCH == "H1" and s.clock >= s.g.naming + DELTA),
      h2: s.g.h2 or (s.g.commitAt != NONE and s.clock >= s.g.commitAt + DELTA),
      h4: s.g.h4 or (WATCH == "H4" and s.nPhase == "acked")}
    all {canAdmit(s), not(s.stalled), g != s.g, moved({...s, g: g})}
  }
  /// F stalls once with a read in flight and resumes later.
  action fStall = all {alive(s), not(s.stalled), s.stalls < 1, inFlight(s), moved({...s, stalled: true, stalls: 1})}
  action fResume = all {alive(s), s.stalled, moved({...s, stalled: false})}
  /// `SpdkDisk::detach` of F's stopped driver, then the release of the device lock that a successful detach makes.
  /// In `U` the detach only stops F's sends, which F may stop by itself, and no step reads the lock but the stall
  /// control, which a held lock serves, so `U` takes neither.
  action fDetach = all {CONFIG != "U", alive(s), not(s.stalled), s.driver == "attached",
    moved({...s, driver: "detached"})}
  action fRelease = all {CONFIG != "U", alive(s), s.driver == "detached", s.lock == "held",
    moved({...s, lock: "released"})}
  /// F's process ends, stalled or not, and the kernel frees a lock it still held; its machine ends with it.
  action fEnd = all {alive(s),
    moved({...s, ended: true, lock: if (s.lock == "held") "ended" else s.lock, m: GONE})}

  /// N's connect (`single_reach::connect`) and, behind it in the same step, the store's commit of N's bump; its
  /// acknowledgment reaches N at a later step. A lock once free stays free, so a connect earlier than its bump
  /// changes nothing the step leaves. A held lock refuses the connect and leaves N where it was, so the search takes
  /// a refusal only where it records the lock control: a live, stalled F with a read in flight.
  action nConnect = all {s.nPhase == "idle",
    if (lockBars(s)) all {WATCH == "witnessLockBarsN", alive(s), s.stalled, inFlight(s), not(s.g.barred),
      moved({...s, g: {...s.g, barred: true}})}
    else moved({...s, recE: NE, nPhase: "committed", g: {...s.g,
      commitAt: if (watched(Set("H2", "witnessPastCommit", "witnessAnswerAfterCommit"))) s.clock else NONE}})}
  /// N's acknowledged bump: the mint and the crossing into a record-basis machine with no window. Its crossing, its
  /// reads and its acknowledgment step nothing F reads, so a case that watches no acknowledgment leaves them out.
  action nCross = all {s.nPhase == "committed", watched(Set("H3", "H4", "witnessAck", "witnessAckAfterRelease")),
    moved({...s, nPhase: "crossed", nm: {...GONE, state: "Serving"}})}
  /// One read of N, sent and answered at this tick: it names N's tenure or fails.
  action nRead(ok: bool): bool = all {s.nPhase == "crossed", s.nReads < N_READS,
    moved({...s, nReads: s.nReads + 1,
      nm: if (ok) refresh(due(s.nm, s.clock), s.clock) else readFailed(due(s.nm, s.clock), s.clock)})}
  /// N acknowledges an invalidation inside its own window; the oracle records whether F could still admit.
  action nAck = all {s.nPhase == "crossed", inWindow(s.nm.start, s.nm.end, s.clock),
    moved({...s, nPhase: "acked", nm: GONE,
      g: {...s.g, h3: WATCH == "H3" and canAdmit(s), ackFree: WATCH == "witnessAckAfterRelease" and s.lock != "held"}})}

  action step = {
    nondet r = s.out.union(Set({sentAt: NONE, result: "none"})).oneOf()
    nondet ok = Set(true, false).oneOf()
    any {advance, fSend, answer(r, ok), deliver(r), fHit, fStall, fResume, fDetach, fRelease, fEnd,
      nConnect, nCross, nRead(ok), nAck}
  }

  /// The four targets, each searched alone; a target is no property of the cache.
  /// H1: F admits a hit at or after its last genuine naming send plus `DELTA`.
  val noH1 = not(s.g.h1)
  /// H2: F admits a hit at or after N's commit plus `DELTA`.
  val noH2 = not(s.g.h2)
  /// H3: N acknowledges an invalidation while F is alive and can still admit.
  val noH3 = not(s.g.h3)
  /// H4: F admits a hit after N's acknowledgment in event order.
  val noH4 = not(s.g.h4)

  /// The controls, each a state the search must reach.
  val witnessHitInWindow = s.g.hit
  val witnessClosedByFailedRead = s.g.closedByFailed
  val witnessAckAfterRelease = s.g.ackFree
  val witnessAck = s.nPhase == "acked"
  val witnessAnswerAfterCommit = s.g.afterCommit
  val witnessLockBarsN = s.g.barred
  val witnessLiveStall = alive(s) and s.stalled and inFlight(s) and s.lock == "held"
  val witnessLateDelivery = s.g.late
  /// The deadline controls: a state at or past F's last naming send plus `DELTA`, and one at or past N's commit
  /// plus `DELTA`.
  val witnessPastNaming = s.clock >= s.g.naming + DELTA
  val witnessPastCommit = s.g.commitAt != NONE and s.clock >= s.g.commitAt + DELTA
  /// The bound's premise: no history takes more steps than the bound.
  val withinBound = turn <= BOUND - 1
}
