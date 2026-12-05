/// The single-reach tenure of one shard and one generation: one record of `E`, version and binding, and three
/// incarnation slots that may overlap. Each step is one read, one ready, one issue, one store decision, one
/// delivery, one mint, one crossing, one stop or the one outside write. An incarnation that reads `E = 0` runs the
/// fresh order (bump, then ready, then mint) and one that reads a higher `E` the restart order (ready, then bump,
/// then mint). The store decides each issued bump once, by an exact-version compare-and-swap, also after its
/// sender stopped; a request the store never decides is a lost request. A decided bump's reply is delivered at
/// most twice, to any slot; its sender accepts the first delivery alone, and a reply never delivered is a lost
/// reply. The device's `ready` flag stands for the driver's single-reach statement, which the model trusts. The
/// ghost sets `commits`, `acks`, `mints` and `crossings` record what the store committed, which acknowledgment its
/// own sender accepted, which fencing value each slot minted and which session each slot crossed the fencing
/// boundary under, and `quit` the slots whose run ended ahead of its mint; no guard reads them. An entry of
/// `commits` or `acks` is a slot with the pre-bump value `n` of its bump, and one of `mints` or `crossings` a slot
/// with the session's epoch `2n + 2`. `start` keeps the initial record's `E`.
module mint {
  const BOUND: int
  const STARTS: Set[int]
  type Inc = {phase: str, e: int, ver: int, ready: bool, end: str, bump: str, sent: int}
  type Record = {e: int, ver: int, bind: int}
  type State = {
    rec: Record, incs: int -> Inc, wrote: bool, start: int, quit: Set[int],
    commits: Set[(int, int)], acks: Set[(int, int)], mints: Set[(int, int)], crossings: Set[(int, int)]
  }
  var st: State
  var turn: int
  pure val SLOTS = Set(1, 2, 3)
  pure val NOBODY = 0
  pure val EARLIER = -1
  /// The activated epoch `2n + 2` of the session that the bump of pre-bump value `n` opens.
  pure def epoch(n: int): int = 2 * n + 2
  pure def fresh(i: Inc): bool = i.e == 0
  pure def canRead(i: Inc): bool = i.phase == "idle"
  pure def canReady(i: Inc): bool =
    not(i.ready) and (if (fresh(i)) i.phase == "acknowledged" else i.phase == "read")
  pure def canIssue(i: Inc): bool = i.phase == "read" and (fresh(i) or i.ready)
  pure def canDecide(i: Inc): bool = i.bump == "pending"
  pure def canDeliver(i: Inc): bool = (i.bump == "committed" or i.bump == "refused") and i.sent < 2
  pure def canMint(i: Inc): bool = i.phase == "acknowledged" and i.ready
  pure def canCross(i: Inc): bool = i.phase == "minted"
  pure def canStop(i: Inc): bool = i.phase != "idle" and i.phase != "ended"
  pure def canWrite(s: State): bool = not(s.wrote)
  /// The incarnation a stop leaves: one stopped behind its issue and ahead of an accepted reply ends with the
  /// bump's outcome unknown.
  pure def stopped(i: Inc): Inc = {...i, phase: "ended", end: if (i.phase == "issued") "Unknown" else "Stopped"}
  pure def minted(s: State, slot: int): bool = s.mints.exists(m => m._1 == slot)
  pure def held(s: State, slot: int, i: Inc): State = {...s, incs: s.incs.set(slot, i)}
  action init = {
    nondet start = STARTS.oneOf()
    all {
      st' = {rec: {e: start, ver: 0, bind: if (start == 0) NOBODY else EARLIER},
        incs: SLOTS.mapBy(_ => {phase: "idle", e: 0, ver: 0, ready: false, end: "", bump: "none", sent: 0}),
        wrote: false, start: start, quit: Set(), commits: Set(), acks: Set(), mints: Set(), crossings: Set()},
      turn' = 0
    }
  }
  action tick = all {turn < BOUND, turn' = turn + 1}
  /// The run's one shard read: the incarnation keeps the record's `E` and version.
  action read(slot: int): bool = {
    val i = st.incs.get(slot)
    all {tick, canRead(i), st' = held(st, slot, {...i, phase: "read", e: st.rec.e, ver: st.rec.ver})}
  }
  action ready(slot: int): bool = {
    val i = st.incs.get(slot)
    all {tick, canReady(i), st' = held(st, slot, {...i, ready: true})}
  }
  /// The run's one bound bump leaves its sender: `E + 1` and the sender's binding at the version it read.
  action issue(slot: int): bool = {
    val i = st.incs.get(slot)
    all {tick, canIssue(i), st' = held(st, slot, {...i, phase: "issued", bump: "pending"})}
  }
  /// The store decides the bump of `slot` once: it commits where the record still holds the version the sender
  /// read, and refuses the condition otherwise.
  action decide(slot: int): bool = {
    val i = st.incs.get(slot)
    val commits = st.rec.ver == i.ver
    all {tick, canDecide(i),
      st' = if (commits)
          {...held(st, slot, {...i, bump: "committed"}), rec: {e: i.e + 1, ver: st.rec.ver + 1, bind: slot},
            commits: st.commits.union(Set((slot, i.e)))}
        else held(st, slot, {...i, bump: "refused"})}
  }
  /// One delivery of the reply to the bump of `slot`, to the slot `target`. The sender accepts the reply's first
  /// delivery alone, where that delivery reaches the sender while its bump is in flight: a commit acknowledges the
  /// bump and a refusal ends the run. Every other delivery changes the delivery count alone. An accepted commit adds
  /// to `acks` the slot that the delivery reached, where it is the reply's first delivery and its sender's bump is in
  /// flight; the ghost tests both itself, apart from `accepted`.
  action deliver(slot: int, target: int): bool = {
    val i = st.incs.get(slot)
    val counted = {...i, sent: i.sent + 1}
    val accepted = target == slot and i.phase == "issued" and i.sent == 0
    all {tick, canDeliver(i),
      st' = if (accepted and i.bump == "committed")
          {...held(st, slot, {...counted, phase: "acknowledged"}),
            acks: if (i.sent == 0 and i.phase == "issued") st.acks.union(Set((target, i.e))) else st.acks}
        else if (accepted)
          {...held(st, slot, {...counted, phase: "ended", end: "Refused"}), quit: st.quit.union(Set(slot))}
        else held(st, slot, counted)}
  }
  action mint(slot: int): bool = {
    val i = st.incs.get(slot)
    all {tick, canMint(i),
      st' = {...held(st, slot, {...i, phase: "minted"}), mints: st.mints.union(Set((slot, epoch(i.e))))}}
  }
  action crossing(slot: int): bool = {
    val i = st.incs.get(slot)
    all {tick, canCross(i),
      st' = {...held(st, slot, {...i, phase: "crossed"}), crossings: st.crossings.union(Set((slot, epoch(i.e))))}}
  }
  action stop(slot: int): bool = {
    val i = st.incs.get(slot)
    val early = i.phase == "read" or i.phase == "issued" or i.phase == "acknowledged"
    all {tick, canStop(i),
      st' = {...held(st, slot, stopped(i)), quit: if (early) st.quit.union(Set(slot)) else st.quit}}
  }
  /// The one outside write: another writer moves the record's version and keeps its value.
  action write = all {tick, canWrite(st), st' = {...st, wrote: true, rec: {...st.rec, ver: st.rec.ver + 1}}}
  action step = any {
    write,
    {
      nondet slot = SLOTS.oneOf()
      any {read(slot), ready(slot), issue(slot), decide(slot), mint(slot), crossing(slot), stop(slot)}
    },
    {
      nondet slot = SLOTS.oneOf()
      nondet target = SLOTS.oneOf()
      deliver(slot, target)
    }
  }
  /// No two incarnations cross the fencing boundary under one session. The property reads session equality alone:
  /// the model orders no two crossings, so a slot that minted an older session may cross behind a newer one.
  val NoEpochReuse = st.crossings.forall(a => st.crossings.forall(b => a._1 == b._1 or a._2 != b._2))
  /// Each fencing value is minted behind the same incarnation's acknowledged bound bump: the store committed the
  /// bump of that pre-bump value `n` for that slot, and that slot accepted its acknowledgment. The epoch `2n + 2`
  /// stands here apart from `epoch`, so an error in that helper fails this property.
  val MintAfterBump = st.mints.forall(m =>
    st.commits.exists(c => c._1 == m._1 and 2 * c._2 + 2 == m._2) and
    st.acks.exists(a => a._1 == m._1 and 2 * a._2 + 2 == m._2))
  /// A slot whose run ended ahead of its mint mints nothing: one stopped before its mint, one whose bump has an
  /// unknown outcome and one whose bump the store refused, also where a reply lands behind the end.
  val EndedMintsNothing = st.quit.forall(slot => not(minted(st, slot)))
  /// The initial record is one of the two, `E` is the initial value raised by one for each commit, the version is
  /// the number of commits and outside writes, 0 to 4, the binding is the initial one while `E` is the initial value
  /// and otherwise the slot whose bump committed the record's `E`, and every minted or crossed session is one of the
  /// three that follow the initial record's `E`.
  val InDomain = and {
    st.start == 0 or st.start == 1,
    st.rec.e == st.start + st.commits.size(),
    st.rec.ver == st.commits.size() + (if (st.wrote) 1 else 0),
    if (st.rec.e == st.start) st.rec.bind == (if (st.start == 0) NOBODY else EARLIER)
    else st.commits.contains((st.rec.bind, st.rec.e - 1)),
    st.mints.union(st.crossings).forall(m => (if (st.start == 0) Set(2, 4, 6) else Set(4, 6, 8)).contains(m._2))
  }
  /// Each slot crosses the fencing boundary under the session it minted.
  val CrossBehindMint = st.crossings.forall(c => st.mints.contains(c))
  val safety = NoEpochReuse and MintAfterBump and EndedMintsNothing and CrossBehindMint and InDomain
  /// From `E = 0` the fresh run crossed under epoch 2 and a restart under epoch 4.
  val witnessFreshThenRestart =
    st.start == 0 and st.crossings.exists(a => a._2 == 2) and st.crossings.exists(b => b._2 == 4)
  /// From `E = 0` all three incarnations crossed: the crossings hold the record's three sessions, in any order.
  val witnessThreeCrossingsFresh = st.start == 0 and st.crossings.map(c => c._2) == Set(2, 4, 6)
  /// From `E = 1` all three incarnations crossed: the crossings hold the record's three sessions, in any order.
  val witnessThreeCrossingsRestarts = st.start == 1 and st.crossings.map(c => c._2) == Set(4, 6, 8)
  /// The outside write alone refuses a bump that its sender read at a version below the record's, with no commit:
  /// a fresh run's from `E = 0`, a restart's from `E = 1`.
  val writeRefuses = st.wrote and st.commits == Set() and
    SLOTS.exists(a => st.incs.get(a).bump == "refused" and st.incs.get(a).ver < st.rec.ver)
  val witnessWriteRefuses = st.start == 0 and writeRefuses
  val witnessWriteRefusesRestart = st.start == 1 and writeRefuses
  /// Both deliveries of a committed reply are spent and its sender's bump is still in flight: the first reached
  /// another slot, and the second changed the delivery count alone.
  val witnessDeliveriesSpent = SLOTS.exists(a => {
    val i = st.incs.get(a)
    i.sent == 2 and i.phase == "issued" and i.bump == "committed"
  })
  /// Slots stopped ahead of their mint and outside a bump's flight, each in `quit`: one ahead of its issue, and one
  /// behind its accepted reply, both of whose deliveries are spent.
  val witnessStopOutsideIssue = SLOTS.exists(a => st.quit.contains(a) and st.incs.get(a).bump == "none") and
    SLOTS.exists(b => st.quit.contains(b) and st.incs.get(b).end == "Stopped" and st.incs.get(b).sent == 2)
  /// The losing race: two incarnations read one version, one committed, and the other's bump was refused and
  /// minted nothing.
  val witnessStaleRefused = SLOTS.exists(a => SLOTS.exists(b => {
    val (lost, won) = (st.incs.get(a), st.incs.get(b))
    a != b and lost.end == "Refused" and lost.bump == "refused" and won.bump == "committed" and
      lost.ver == won.ver and not(minted(st, a))
  }))
  /// A lost bump commits behind a restart's read and mints nothing: the sender stopped with its reply undelivered,
  /// a restart read the version the bump was issued at, and the store then committed the bump.
  val witnessLostCommit = SLOTS.exists(a => SLOTS.exists(b => {
    val (lost, later) = (st.incs.get(a), st.incs.get(b))
    a != b and lost.end == "Unknown" and lost.bump == "committed" and lost.sent == 0 and
      st.commits.contains((a, lost.e)) and later.phase != "idle" and not(fresh(later)) and later.ver == lost.ver and
      not(minted(st, a))
  }))
}
