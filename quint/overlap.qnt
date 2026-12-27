/// The overlap of a former single-reach owner F and the next owner N: one shard record, F at `E = n` on a
/// record-basis serving machine, N's start, and one tick counter that both share. In `L`, `D` and `U`, N is the
/// same-host restart of the next execution, which connects to its device ahead of its bump. In `W`, N is the first
/// tenure of a new generation on another device: `nConnect` stands for the successor write, N's bump and its connect,
/// so F's reads name F until the bump. Each step is one act of F, of N, of the store or of the clock. The model
/// defines four targets H1 to H4 and four configurations; its cases search H1 in `L`, `D` and `U`, H2 in `D` and `U`,
/// and H3 and H4 in `D`, `U` and `W`. `noH1` in `L`, `D` and `U`, `noH2` in `D` and `U`, and `noH3` and `noH4` in `W`
/// are its property, checked for the model alone. The contract restated is the window rule of the record
/// `single-reach-window-renews-on-the-record-read`, and in `W` the wait of the record
/// `a-new-generation-waits-out-the-displaced-owner`; the Rust tests of the two check the implementation. H3 and H4 are
/// reached in `D` and `U` and stand as named witnesses. The cases pin a model at the revision the guide read
/// (`quint/README.md`, "Former-owner overlap model", which names the revision and the source files); a passing lane
/// says nothing of the code behind it; a maintainer reads the mapping again when a source the guide names changes.
/// Each ghost field below is the oracle's record of a send, a commit, an acknowledgment or a reached state; a guard
/// reads one only to skip a step that would change nothing but the step count.
///
/// - `L`: F's lock is free only after a successful detach of its driver or the end of its process, and F admits no
///   hit once its driver is detached.
/// - `D`: `L` with the second premise dropped: F's machine keeps the window it had after the detach.
/// - `U`: the lock left unchecked: N connects whatever F holds.
/// - `W`: `U` with the hold: N's crossing records its last close `HOLD` ticks past the clock.
///
/// A field that no later step reads takes one value: a withdrawn or ended machine holds no bound, a read leaves F's
/// outstanding set once its reply stepped F, landed after F's end or went with F's process, and N's machine holds
/// no bound once it acknowledged. `turn` counts the steps, and each state the search takes is the pair of `s` and
/// `turn`.
module overlap {
  const BOUND: int
  const CONFIG: str
  /// The one target or control a case searches: the oracle records that one alone, so a ghost field of another
  /// case adds no state. `every` records only the one hit and the one refusal a case takes at most, at any tick, and
  /// takes N's crossing, so each unmutated case's history is a history of `every` with as many steps; a mutant keeps
  /// every action's cap, so the same caps bound its histories. `endBounded` reads the naming sends that `H1` and
  /// `witnessPastNaming` record, so its cases watch `H1`.
  const WATCH: str
  /// The window's length, the clock's horizon, the read counts, F's seeded naming read of tick 0 among its reads,
  /// and F's stall limit over a history. In `W`, `DELTA` stands for the longest true time that F's window can stand
  /// and `HOLD` for the shortest true time that N's wait can take.
  pure val DELTA = 3
  pure val HOLD = DELTA
  pure val HORIZON = 7
  pure val F_READS = 3
  pure val N_READS = 2
  pure val F_STALLS = 1
  pure val NONE = -1
  pure val FE = 1
  pure val NE = 2
  /// An outstanding read of F: its send sample, whether the record still named F's tenure at its send, and
  /// `pending` or the reply it holds while F stalls.
  type Read = {sentAt: int, pre: bool, result: str}
  /// A serving machine: its state, the window `[start, end)` and the last close (`expired_at`).
  type Machine = {state: str, start: int, end: int, closed: int}
  /// The oracle's ghost record: F's last genuine naming send, N's commit, each target once reached, and each
  /// control once reached.
  type Ghost = {
    naming: int, commitAt: int, h1: bool, h2: bool, h3: bool, h4: bool, hit: bool, closedByFailed: bool,
    afterCommit: bool, renewedAfterCommit: bool, barred: bool, late: bool, landed: bool
  }
  type S = {
    clock: int, recE: int, out: Set[Read], sent: int, lastSend: int, m: Machine, lock: str, driver: str,
    ended: bool, stalled: bool, stalls: int, nPhase: str, nm: Machine, nReads: int, g: Ghost
  }
  var s: S
  var turn: int

  pure val GONE = {state: "Gone", start: NONE, end: NONE, closed: NONE}
  pure def rec(name: str): bool = WATCH == name
  pure def watched(names: Set[str]): bool = names.contains(WATCH)
  pure val EVERY = WATCH == "every"
  pure val LOCKED = CONFIG == "L" or CONFIG == "D"
  pure def inWindow(start: int, end: int, now: int): bool = start != NONE and end != NONE and start <= now and now < end
  pure def later(a: int, b: int): int = if (a > b) a else b
  pure def sooner(a: int, b: int): int = if (a < b) a else b
  /// A machine in `Recovering` or `Serving` steps on reads; every other state keeps its bounds.
  pure def stepping(m: Machine): bool = m.state == "Serving" or m.state == "Recovering"
  /// `Machine::renew_after_close`: a renewal sent at or before the last close renews nothing; otherwise the start
  /// moves to the later start and the end to the later end (`Machine::renew`).
  pure def refresh(m: Machine, at: int): Machine =
    if (not(stepping(m)) or (m.closed != NONE and at <= m.closed)) m
    else {...m, start: if (m.start == NONE) at else later(m.start, at),
      end: if (m.end == NONE) at + DELTA else later(m.end, at + DELTA)}
  /// `Machine::expire`: the last close moves to the later of itself and `now`, and the end to the sooner of the end
  /// and `now`.
  pure def expire(m: Machine, now: int): Machine =
    if (not(stepping(m))) m
    else {...m, closed: if (m.closed == NONE) now else later(m.closed, now),
      end: if (m.end == NONE) NONE else sooner(m.end, now)}
  /// `Machine::read_failed`: a failed read sent after the window's start, or with no start, closes it at its send.
  pure def readFailed(m: Machine, sentAt: int): Machine =
    if (not(stepping(m)) or (m.start != NONE and sentAt <= m.start)) m else expire(m, sentAt)
  /// `Machine::withdraw`: a record naming another tenure withdraws (`Cause::Flipped`, which
  /// `OwnerView::observe` in `net/owner_view.rs` chooses) and drops both bounds.
  pure def withdraw(m: Machine): Machine = if (not(stepping(m))) m else GONE

  pure def alive(st: S): bool = not(st.ended)
  pure def inFlight(st: S): bool = st.out != Set()
  /// F can admit a hit at `now`: its process runs, its machine serves inside its window, and in `L` its driver is
  /// attached. A stalled F counts, since it resumes.
  pure def canAdmit(st: S): bool =
    alive(st) and st.m.state == "Serving" and inWindow(st.m.start, st.m.end, st.clock) and
      not(CONFIG == "L" and st.driver == "detached")
  /// N connects only once F's lock is free, except in `U` and `W`.
  pure def lockBars(st: S): bool = LOCKED and st.lock == "held"
  /// A reply to a read sent while the record named F, at a step after N's commit: the store's answer, or the
  /// reply reaching F.
  pure def crossed(st: S, r: Read): bool = r.pre and st.recE == NE
  /// The reply reaches a live F, which steps its machine at the read's `sent_at` (RECORD-WINDOW); a naming reply
  /// records its send in the ghost field `naming`. The caller took `r` out of the outstanding set.
  pure def delivered(st: S, r: Read): S = {
    val m = st.m
    val stepped = if (r.result == "naming") refresh(m, r.sentAt)
      else if (r.result == "other") withdraw(m) else readFailed(m, r.sentAt)
    val closes = r.result == "failed" and m.state == "Serving" and inWindow(m.start, m.end, st.clock) and
      stepped.end == r.sentAt
    {...st, m: stepped, g: {...st.g,
      naming: if (r.result == "naming" and watched(Set("H1", "witnessPastNaming"))) later(st.g.naming, r.sentAt)
        else st.g.naming,
      closedByFailed: st.g.closedByFailed or (rec("witnessClosedByFailedRead") and closes),
      renewedAfterCommit: st.g.renewedAfterCommit or
        (rec("witnessNamingAfterCommit") and crossed(st, r) and r.result == "naming" and
          stepped.end > later(m.end, st.clock))}}
  }
  /// The fields no later step reads take one value: a start below every outstanding send and the clock reads as 0,
  /// an end at or below the clock as 0, a last close below every outstanding send and the clock as none, and a last
  /// send below the clock as none. The machine of a detached F in `L` reads as gone: `canAdmit` already keeps it
  /// from admitting, and the sends this prunes reach no target of `L`, whose controls are met by reads sent before
  /// the detach. `settled`'s `end <= now` and `inWindow`'s `now < end` both hold the window's half-open end.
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

  action init = all {
    s' = {clock: 0, recE: FE, out: Set(), sent: 1, lastSend: 0,
      m: {state: "Serving", start: 0, end: DELTA, closed: NONE}, lock: "held", driver: "attached", ended: false,
      stalled: false, stalls: 0, nPhase: "idle", nm: {...GONE, state: "PreBoundary"}, nReads: 0,
      g: {naming: 0, commitAt: NONE, h1: false, h2: false, h3: false, h4: false, hit: false, closedByFailed: false,
        afterCommit: false, renewedAfterCommit: false, barred: false, late: false, landed: false}},
    turn' = 0
  }
  action moved(st: S): bool = all {turn < BOUND, turn' = turn + 1, s' = norm(st)}

  /// The shared clock advances one tick, also while F stalls and while its reads fail.
  action advance = all {s.clock < HORIZON, moved({...s, clock: s.clock + 1})}
  /// The view of F's host duties samples `sent_at` and sends one read of the shard record, one a period.
  action fSend = all {alive(s), not(s.stalled), s.m.state == "Serving", s.sent < F_READS, s.lastSend < s.clock,
    moved({...s, sent: s.sent + 1, lastSend: s.clock,
      out: s.out.union(Set({sentAt: s.clock, pre: s.recE == FE, result: "pending"}))})}
  /// The store's reply to a read of F: the record as it stood at one point between the send and this step, or no
  /// value. A naming reply needs a send while the record named F, and another record a commit before this step. A
  /// running F takes the reply at once, a stalled F holds it until it resumes, and after F's end it lands and steps
  /// nothing. For a stalled or ended F the oracle records the answer's arrival here, apart from its delivery.
  action answer(r: Read, res: str): bool = {
    val replied = {...r, result: res}
    val rest = {...s, out: s.out.exclude(Set(r)), g: {...s.g,
      landed: s.g.landed or (rec("witnessLandedAfterEnd") and s.ended),
      afterCommit: s.g.afterCommit or (rec("witnessAnswerAfterCommit") and crossed(s, replied))}}
    all {s.out.contains(r), r.result == "pending", if (res == "naming") r.pre else true,
      if (res == "other") s.recE == NE else true,
      moved(if (s.ended) rest else if (s.stalled) {...rest, out: rest.out.union(Set(replied))}
        else delivered(rest, replied))}
  }
  /// A reply that came while F stalled reaches it once it resumes.
  action deliver(r: Read): bool = {
    val rest = {...s, out: s.out.exclude(Set(r))}
    val late = {...rest, g: {...rest.g,
      late: rest.g.late or (rec("witnessLateDelivery") and s.m.state == "Serving" and s.clock >= r.sentAt + DELTA)}}
    all {s.out.contains(r), r.result != "pending", alive(s), not(s.stalled), moved(delivered(late, r))}
  }
  /// `admit` at the machine's standing: the oracle judges the hit against F's last genuine naming send, N's commit
  /// and N's acknowledgment. A hit that records nothing new leaves the state as it was, so the search takes only
  /// hits that change the record; the hit control asks for a hit at or past `DELTA`, which only a renewal allows.
  action fHit = {
    val g = {...s.g, hit: s.g.hit or (rec("witnessHitInWindow") and s.clock >= DELTA) or EVERY,
      h1: s.g.h1 or (rec("H1") and s.clock >= s.g.naming + DELTA),
      h2: s.g.h2 or (rec("H2") and s.g.commitAt != NONE and s.clock >= s.g.commitAt + DELTA),
      h4: s.g.h4 or (rec("H4") and s.nPhase == "acked")}
    all {canAdmit(s), not(s.stalled), g != s.g, moved({...s, g: g})}
  }
  /// F stalls at most `F_STALLS` times in a history, each with a read in flight, and resumes later.
  action fStall = all {alive(s), not(s.stalled), s.stalls < F_STALLS, inFlight(s),
    moved({...s, stalled: true, stalls: s.stalls + 1})}
  action fResume = all {alive(s), s.stalled, moved({...s, stalled: false})}
  /// `SpdkDisk::detach` of F's stopped driver, then the release of the device lock that a successful detach makes.
  /// `L` and `D` take these two steps. In `U` and `W` only the stall control reads the lock, which stays held.
  action fDetach = all {LOCKED, alive(s), not(s.stalled), s.driver == "attached",
    moved({...s, driver: "detached"})}
  action fRelease = all {LOCKED, alive(s), not(s.stalled), s.driver == "detached", s.lock == "held",
    moved({...s, lock: "released"})}
  /// F's process ends, stalled or not, and the kernel frees a lock it still held; its machine and the replies it held
  /// end with it, and its pending reads stay at the store.
  action fEnd = all {alive(s), moved({...s, ended: true, lock: if (s.lock == "held") "ended" else s.lock, m: GONE,
    out: s.out.filter(r => r.result == "pending")})}

  /// In `L`, `D` and `U`, N's connect (`single_reach::connect`) and, behind it in the same step, the store's commit of
  /// N's bump, whose acknowledgment reaches N at a later step; in `W`, the successor write, the acknowledged bump and
  /// then the connect. A lock once free stays free, so a connect earlier than its bump
  /// changes nothing the step leaves. A held lock refuses the connect and leaves N where it was, so the search takes
  /// a refusal only where it records the lock control: a live, stalled F with a read in flight.
  action nConnect = all {s.nPhase == "idle",
    if (lockBars(s)) all {rec("witnessLockBarsN") or EVERY, s.stalled, inFlight(s), not(s.g.barred),
      moved({...s, g: {...s.g, barred: true}})}
    else moved({...s, recE: NE, nPhase: "committed", g: {...s.g,
      commitAt: if (watched(Set("H2", "witnessPastCommit"))) s.clock else NONE}})}
  /// N behind its acknowledged bump: the mint and the crossing into `Recovering` with no window
  /// (`Machine::cross_boundary`). In `W` the same step records the last close (GENERATION-WAIT in
  /// `storage/volume/fence.rs`).
  /// Its crossing, its reads, its readiness and its acknowledgment step nothing F reads, so a case that watches no
  /// acknowledgment leaves them out.
  action nCross = all {s.nPhase == "committed",
    EVERY or watched(Set("H3", "H4", "witnessAck", "witnessAckAfterRelease", "witnessAckBesideF")),
    moved({...s, nPhase: "crossed",
      nm: {...GONE, state: "Recovering", closed: if (CONFIG == "W") s.clock + HOLD else NONE}})}
  /// One read of N in its bring-up (`host::renewal`), sent and answered at its tick: it names N's tenure or fails.
  action nRead(ok: bool): bool = all {s.nPhase == "crossed", s.nReads < N_READS,
    moved({...s, nReads: s.nReads + 1, nm: if (ok) refresh(s.nm, s.clock) else readFailed(s.nm, s.clock)})}
  /// N's readiness moves its machine to `Serving` (`Event::Readiness`) once a naming read opened its window: the
  /// bring-up issues no medium command before that read (record `single-reach-window-renews-on-the-record-read`).
  action nReady = all {s.nPhase == "crossed", s.nm.state == "Recovering", inWindow(s.nm.start, s.nm.end, s.clock),
    moved({...s, nm: {...s.nm, state: "Serving"}})}
  /// N acknowledges an invalidation while its machine serves (`Owner::cover_open`, `cover_end`); the oracle records
  /// whether F could still admit.
  action nAck = all {s.nPhase == "crossed", s.nm.state == "Serving",
    moved({...s, nPhase: "acked", nm: GONE, g: {...s.g, h3: rec("H3") and canAdmit(s)}})}

  action step = any {
    advance, fSend, fHit, fStall, fResume, fDetach, fRelease, fEnd, nConnect, nCross, nReady, nAck,
    { nondet r = s.out.oneOf()
      nondet res = Set("naming", "other", "failed").oneOf()
      answer(r, res) },
    { nondet r = s.out.oneOf()
      deliver(r) },
    { nondet ok = Set(true, false).oneOf()
      nRead(ok) },
  }

  /// The four targets, each searched alone: H1 in `L`, `D` and `U`, H2 in `D` and `U`, H3 and H4 in `D`, `U` and `W`.
  /// H1: F admits a hit at or after its last genuine naming send plus `DELTA`.
  val noH1 = not(s.g.h1)
  /// H2: F admits a hit at or after N's commit plus `DELTA`.
  val noH2 = not(s.g.h2)
  /// H3: N acknowledges an invalidation while F is alive and can still admit.
  val noH3 = not(s.g.h3)
  /// H4: F admits a hit after N's acknowledgment in event order.
  val noH4 = not(s.g.h4)
  /// In `L` and `D` N commits only while F holds no lock.
  val lockExcludes = s.nPhase != "idle" implies s.lock != "held"
  /// A serving F's window that ends past the clock ends at or below its last genuine naming send plus `DELTA`; an
  /// end at or below the clock reads as 0 (`settled`).
  val endBounded = (s.m.state == "Serving" and s.m.end > s.clock) implies s.m.end <= s.g.naming + DELTA

  /// The controls, each a state the search must reach.
  val witnessHitInWindow = s.g.hit
  val witnessClosedByFailedRead = s.g.closedByFailed
  val witnessAckAfterRelease = s.nPhase == "acked" and s.lock == "released"
  val witnessAck = s.nPhase == "acked"
  val witnessAckBesideF = s.nPhase == "acked" and alive(s) and s.m.state == "Serving"
  val witnessAnswerAfterCommit = s.g.afterCommit
  val witnessNamingAfterCommit = s.g.renewedAfterCommit
  val witnessLockBarsN = s.g.barred
  val witnessLiveStall = alive(s) and s.stalled and inFlight(s) and s.lock == "held"
  val witnessLateDelivery = s.g.late
  val witnessLandedAfterEnd = s.g.landed
  /// The deadline controls: a live, serving F at or past its last naming send plus `DELTA`, that send after tick 0,
  /// and a live F at or past N's commit plus `DELTA`.
  val witnessPastNaming = alive(s) and s.m.state == "Serving" and s.g.naming > 0 and s.clock >= s.g.naming + DELTA
  val witnessPastCommit = alive(s) and s.g.commitAt != NONE and s.clock >= s.g.commitAt + DELTA
  /// The bound's premise: no history takes more steps than the bound.
  val withinBound = turn <= BOUND - 1
}
