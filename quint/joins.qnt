/// Composed projections of the accepted recovery models. Each module imports two or three source models as instances
/// and steps them under one joint scheduler: every joint step is one source action with every other model's variables
/// unchanged, or one action of each of two source models taken together, and adds a ghost map from one model's state to
/// another's. Each module's `safety` is every source model's `safety` and the joint invariants that state the interface
/// between them. `turn` counts joint steps up to `BOUND`; each source model counts its own actions against the same
/// `BOUND`, which therefore never binds before the joint count does.
/// `coverageReplacement` has steps beyond these: they write a disk's image by the module's own text, and the module's
/// comment names them. `passPublication` has two that change its ghosts alone. `olderCut` imports one model and writes
/// that model's pass by its own text, and its `turn` ends no history.

/// Capture cut and durable suffix (P3, P5). One tenure of `suffix` runs one multi-step capture pass of `capture`:
/// - `bind` is the capture's allocation of a slot and unit; `publish` is the capture's publication together with the
///   suffix's INSERT append of that entry, and the ghost `idOf` maps the capture entry's id to the INSERT's id;
/// - `remove` is the capture's removal, which saves an unvisited snapshot member, together with the suffix's REMOVE
///   append; `release` is the capture's return of the unit to its allocator, enabled once the suffix no longer holds
///   the unit, that is once the REMOVE's block is durable;
/// - `start` is the capture's `t0` snapshot together with the suffix's pass start, which seals the cut, and
///   `complete` is the capture's checkpoint together with the suffix's publication of the pass at that cut;
/// - `scan` is the capture alone; block seal, landing, completion, certification, extension, host loss and the
///   successor's recovery are the suffix alone, and an append the suffix refuses leaves the capture unchanged.
/// Capture slot `s` is suffix key `s + 1`; suffix units 1 and 2 are capture units 1 and 2. The capture model's own
/// crash and load are unused: the suffix's recovery is the successor's. After the host loss the capture's state is
/// the lost host's memory, and no action of the capturing tenure runs.
module captureSuffix {
  const BOUND: int
  import capture(BOUND = BOUND) as C from "./capture"
  import suffix(BOUND = BOUND, UNCERTIFIED = 4) as S from "./suffix"
  var turn: int
  var act: str
  /// The suffix INSERT id of each published capture entry, and the head LSN at the pass's start.
  var idOf: int -> int
  var startCut: int

  action keepC = all { C::st' = C::st, C::turn' = C::turn }
  action keepS = all {
    S::session' = S::session, S::live' = S::live, S::ever' = S::ever, S::nextId' = S::nextId, S::lsnHead' = S::lsnHead,
    S::open' = S::open, S::reserved' = S::reserved, S::capacity' = S::capacity, S::start' = S::start,
    S::region' = S::region, S::pending' = S::pending, S::replaced' = S::replaced, S::durable' = S::durable,
    S::certified' = S::certified, S::chain' = S::chain, S::owed' = S::owed, S::applied' = S::applied,
    S::departed' = S::departed, S::damagedRead' = S::damagedRead, S::cut' = S::cut, S::base' = S::base, S::passCut' = S::passCut,
    S::passBase' = S::passBase, S::held' = S::held, S::payload' = S::payload,
    S::liveAt' = S::liveAt, S::durableLive' = S::durableLive, S::before' = S::before, S::removedIds' = S::removedIds,
    S::tombAt' = S::tombAt, S::insAt' = S::insAt, S::damagedLsns' = S::damagedLsns, S::prior' = S::prior,
    S::missed' = S::missed, S::gone' = S::gone,
    S::phase' = S::phase, S::recovered' = S::recovered, S::damage' = S::damage, S::conflict' = S::conflict,
    S::excludedIds' = S::excludedIds, S::supersededIds' = S::supersededIds, S::droppedIds' = S::droppedIds,
    S::turn' = S::turn, S::ev' = S::ev, S::drainPublished' = S::drainPublished, S::dropFloor' = S::dropFloor,
    S::sealedRecord' = S::sealedRecord, S::drainLoss' = S::drainLoss,
    S::named' = S::named, S::origin' = S::origin, S::ring' = S::ring, S::seenFloor' = S::seenFloor, S::stray' = S::stray, S::hidden' = S::hidden,
    S::askedCut' = S::askedCut, S::askedBase' = S::askedBase, S::askedRaises' = S::askedRaises,
    S::askedLanded' = S::askedLanded,
  }
  action joint(a: str): bool = all { turn < BOUND, turn' = turn + 1, act' = a }
  action keepGhost = all { idOf' = idOf, startCut' = startCut }
  /// The capturing tenure, the suffix's first, serves.
  def first: bool = S::session == 2 and S::phase == "serving"

  action init = all { C::init, S::init, turn' = 0, act' = "init", idOf' = Map(), startCut' = -1 }
  action bind(s: int, u: int): bool = all { first, joint("bind"), C::bind(s, u), keepS, keepGhost }
  action publish(s: int): bool = {
    nondet e = C::st.bound.filter(e => e.slot == s).oneOf()
    val r = { kind: "ins", key: s + 1, unit: e.unit, id: S::nextId, old: 0, oldUnit: 0, split: false }
    all { first, any {
      all { S::fits(r), joint("publish"), C::publish(s), S::fill(s + 1, e.unit, false),
            idOf' = idOf.put(e.id, S::nextId), startCut' = startCut },
      all { not(S::fits(r)), joint("refusedPublish"), S::fill(s + 1, e.unit, false), keepC, keepGhost },
    } }
  }
  action remove(s: int): bool = {
    nondet r = S::live.filter(x => x.key == s + 1).oneOf()
    val t = { kind: "rem", key: r.key, unit: r.unit, id: 0, old: r.id, oldUnit: r.unit, split: false }
    all { first, any {
      all { S::fits(t), joint("remove"), C::remove(s), S::evict(r), keepGhost },
      all { not(S::fits(t)), joint("refusedRemove"), S::evict(r), keepC, keepGhost },
    } }
  }
  action release(s: int): bool = all {
    first, C::st.retiring.filter(e => e.slot == s).forall(e => not(S::held.contains(e.unit))),
    joint("release"), C::release(s), keepS, keepGhost,
  }
  action start = all { first, joint("start"), C::start, S::startPass, idOf' = idOf, startCut' = S::lsnHead }
  action scan = all { first, joint("scan"), C::scan, keepS, keepGhost }
  action complete = all { first, joint("complete"), C::complete, S::publishPass, keepGhost }
  action seal = all { first, joint("seal"), S::seal, keepC, keepGhost }
  /// A pending block lands, before or after the host loss and until the successor's fence ends the attempt.
  action land = { nondet b = S::pending.oneOf() all { S::session == 2, joint("land"), S::land(b), keepC, keepGhost } }
  action blockDone = { nondet b = S::pending.oneOf() all { first, joint("blockDone"), S::complete(b), keepC, keepGhost } }
  action certify = all { first, joint("certify"), S::certify, keepC, keepGhost }
  action extend = all { first, joint("extend"), S::extend, keepC, keepGhost }
  action lose = all { first, joint("lose"), S::lose, keepC, keepGhost }
  action recover = all { S::session == 2, joint("recover"), S::recover, keepC, keepGhost }
  action step = any {
    nondet s = Set(0, 1).oneOf()
    nondet u = Set(1, 2).oneOf()
    any { bind(s, u), publish(s), remove(s), release(s) },
    start, scan, complete, seal, land, blockDone, certify, extend, lose, recover,
  }

  def sid(e: C::Entry): int = idOf.get(e.id)
  /// The state map: while the capturing tenure serves, the capture's live entries are the suffix's, by id, key and
  /// unit.
  val LiveAgrees = first implies C::st.live.map(e => (sid(e), e.slot + 1, e.unit)) == S::live.map(r => (r.id, r.key, r.unit))
  /// P3: once the pass completed, the suffix's published cut is the head at the pass's start and its membership is
  /// the multi-step capture's checkpoint, every member removed after `t0` included.
  val CutIsCapture = C::st.phase == "done" implies
    (S::cut == startCut and S::base.map(r => r.id) == C::st.checkpoint.map(e => sid(e)))
  /// P7: while the capturing tenure serves, no unit the capture's allocator holds free is live in the suffix or held
  /// for a REMOVE whose block is not durable.
  val AllocatorHonorsHold = first implies C::st.free.intersect(S::owned) == Set()
  /// P5: a recovery after the pass completed loads every member of the capture's checkpoint unless a whole tombstone
  /// on the medium excludes it or a later incarnation of its key supersedes it.
  val CheckpointRecovered = (S::ev == "recover" and C::st.phase == "done") implies C::st.checkpoint.forall(e =>
    S::recovered.exists(r => r.id == sid(e)) or S::tombstoned(sid(e)) or S::supersededIds.contains(sid(e)))
  val safety = C::safety and S::safety and LiveAgrees and CutIsCapture and AllocatorHonorsHold and CheckpointRecovered

  /// A recovery after the pass loads a nonempty set beside every saved member, each excluded by its whole REMOVE.
  val witnessSavedExcluded = act == "recover" and C::st.phase == "done" and C::st.side != Set()
    and C::st.side.forall(e => S::excludedIds.contains(sid(e))) and S::recovered != Set()
  /// A recovery after the pass loads a saved member, whose REMOVE was recorded and not durable, with its own payload.
  val witnessSavedKept = act == "recover" and C::st.phase == "done"
    and C::st.side.exists(e => S::recovered.exists(r => r.id == sid(e) and S::payload.get(r.unit) == r.id))
  /// A recovery after the pass loads another entry on a saved member's unit: the unit was released after the
  /// member's REMOVE was durable and bound again.
  val witnessReuseAfterDurable = act == "recover" and C::st.phase == "done"
    and C::st.side.exists(e => S::recovered.exists(r => r.unit == e.unit and r.id != sid(e)))
  /// A recovery of a host lost during the pass loads a nonempty set.
  val witnessLostMidPass = act == "recover" and C::st.phase == "capture" and not(C::st.abandoned) and S::recovered != Set()
  /// A recovery after an abandoned pass loads a nonempty set.
  val witnessAbandonedRecovered = act == "recover" and C::st.abandoned and S::recovered != Set()
  /// The suffix refuses an append during the pass, and the capture is unchanged.
  val witnessRefusedInPass = S::ev == "refusedRange" and C::st.phase == "capture"
}

/// Coverage acknowledgment and recovered membership (P5). Tenure 1 of `coverage`, with both pages fenced, serves the
/// first tenure of `preserve`; tenure 2 is the successor:
/// - `invalidate` is the coverage INVALIDATE's page compare-and-swap submission for the key of a live preservation
///   entry; `timeout` is coverage alone;
/// - `apply` is coverage alone, except the commit of a coverage write over a live entry, which happens together with
///   preservation's `cover` under the label `commit`: the entry joins `covered`, so a recovery leaves it out whether or
///   not the reply arrives;
/// - `reply` is coverage alone, except the reply of a committed coverage write, the acknowledgment, which happens
///   together with the preservation drop by invalidation that adds the entry to `acked`;
/// - `pageFence` and `reread` are coverage alone while the tenure's host runs;
/// - `fill` is a coverage FILL together with the preservation fill when coverage admits it, and coverage alone when
///   coverage refuses it;
/// - capture, Publish application and acknowledgment, host loss, takeover, the lineage fence and recovery are
///   preservation alone, and recovery runs once the successor fenced every coverage page;
/// - `fallback` is preservation's drop of the named checkpoint alone, by a successor that fenced every coverage
///   page: it writes no coverage page, and the successor's tenure ends with it. It stands for the bring-up's verdict
///   of drop, taken before the held load's final status, which a drop hands over none of (DECIDE-BEFORE-HAND-OVER
///   in `host/serve.rs`).
/// Preservation key `k` is coverage key `k + 1` at version 1, on page `k`; a preservation tenure is the coverage tenure
/// of its number. Tenure 1's host runs while it issues commands, deposed between the successor's takeover and fence
/// included; the successor's runs from its takeover on. Only key 0 is invalidated; key 1 is the unaffected entry.
module coveragePreserve {
  const BOUND: int
  import coverage(BOUND = BOUND, TENURES = 2, FENCED_FIRST = true) as C from "./coverage"
  import preserve(BOUND = BOUND) as P from "./preserve"
  var turn: int
  var act: str

  action keepC = all {
    C::pages' = C::pages, C::inflight' = C::inflight, C::results' = C::results, C::pending' = C::pending,
    C::nextId' = C::nextId, C::fenced' = C::fenced, C::cov' = C::cov, C::known' = C::known, C::stale' = C::stale,
    C::oversized' = C::oversized, C::withdrawn' = C::withdrawn, C::resident' = C::resident, C::refused' = C::refused,
    C::acks' = C::acks, C::adoptions' = C::adoptions, C::succeeded' = C::succeeded, C::timedOut' = C::timedOut,
    C::prevCov' = C::prevCov, C::turn' = C::turn,
  }
  action keepP = all { P::st' = P::st, P::prior' = P::prior, P::ev' = P::ev, P::turn' = P::turn }
  action joint(a: str): bool = all { turn < BOUND, turn' = turn + 1, act' = a }
  /// Tenure `t`'s host runs: tenure 1 while it issues commands, the successor from its takeover on.
  def host(t: int): bool = if (t == 1) P::issuing and P::st.srv == 1 else P::st.ten == t and P::st.phase != "lost"

  action init = all { C::init, P::init, turn' = 0, act' = "init" }
  action fill(k: int): bool = {
    val t = P::st.srv
    all { host(t), P::st.live.get(k) == 0, C::fenced.get(t) == C::PAGES, any {
      all { C::covered(C::cov.get(t), k + 1, 1), joint("refusedFill"), C::fill(t, k + 1, 1), keepP },
      all { not(C::covered(C::cov.get(t), k + 1, 1)), P::st.free.intersect(P::PAYLOAD) != Set(), not(P::replacing(k)),
            joint("fill"), C::fill(t, k + 1, 1), P::fill(k) },
    } }
  }
  action invalidate(k: int): bool = all {
    host(P::st.srv), P::st.live.get(k) != 0, joint("invalidate"), C::invalidate(P::st.srv, k + 1, 1), keepP,
  }
  /// A fence request carries key 0, so the test that `r` commits a cover stands ahead of the read of its key.
  action apply(i: int): bool = {
    nondet r = C::inflight.filter(r => r.id == i).oneOf()
    if (r.kind == "cover" and C::pages.get(r.page).ver == r.at and P::st.live.get(r.k - 1) != 0)
      all { joint("commit"), C::applyId(i), P::cover(r.k - 1) }
    else all { joint("apply"), C::applyId(i), keepP }
  }
  action timeout(i: int): bool = all { joint("timeout"), C::timeoutId(i), keepP }
  action reply(i: int): bool = {
    nondet r = C::pending.filter(r => r.id == i).oneOf()
    val acked = C::results.keys().contains(i) and C::results.get(i).ok and r.kind == "cover"
    any {
      all { host(r.t), not(acked), joint("reply"), C::replyId(i), keepP },
      all { host(r.t), acked, P::st.live.get(r.k - 1) != 0, joint("ack"), C::replyId(i), P::drop(r.k - 1, "invalidate") },
    }
  }
  action pageFence(p: int): bool = all { host(2), joint("pageFence"), C::fence(2, p), keepP }
  action reread(p: int): bool = { nondet t = C::tenures.oneOf() all { host(t), joint("reread"), C::reread(t, p), keepP } }
  action capture = all { joint("capture"), P::capture, keepC }
  action publish = { nondet p = P::st.inflight.oneOf() all { joint("publish"), P::applyPub(p), keepC } }
  action settle = { nondet p = P::st.pend.oneOf() all { joint("settle"), P::ackPub(p), keepC } }
  action lose = all { joint("lose"), P::lose, keepC }
  action takeover = all { P::st.ten < 2, joint("takeover"), P::takeover, keepC }
  action fence = all { joint("fence"), P::fence, keepC }
  action recover = all { C::fenced.get(P::st.ten) == C::PAGES, joint("recover"), P::recover, keepC }
  action fallback = all { C::fenced.get(P::st.ten) == C::PAGES, joint("fallback"), P::fallback, keepC }
  action step = any {
    nondet k = P::KEYS.oneOf()
    fill(k),
    invalidate(0),
    nondet i = 1.to(C::REQUESTS).oneOf()
    any { apply(i), timeout(i), reply(i) },
    nondet p = C::PAGES.oneOf()
    any { pageFence(p), reread(p) },
    capture, publish, settle, lose, takeover, fence, recover, fallback,
  }

  /// The state map: preservation's acknowledged invalidations are coverage's acknowledged INVALIDATEs.
  val AcksAgree = P::st.acked.map(w => (P::m(w).key + 1, 1)) == C::acks.map(a => (a.k, a.v))
  /// P5: no key of an acknowledged INVALIDATE has a live preservation entry again, through recovery or a later FILL.
  val InvalidationNotReinstated = C::acks.forall(a => P::st.live.get(a.k - 1) == 0)
  /// P5: every entry that preservation's recovery excludes as invalidated, by `acked` or by `covered`, is covered by
  /// the recovering tenure's coverage, which it built by fencing every page.
  val ExclusionCovered = P::ev == "recover" implies
    P::st.acked.union(P::st.covered).forall(w => C::covered(C::cov.get(P::st.ten), P::m(w).key + 1, 1))
  /// I1: a recovery loads no entry that the recovering tenure's fenced coverage covers, acknowledged or not.
  val CoveredExcluded = act == "recover" implies
    P::st.recovered.forall(w => not(C::covered(C::cov.get(P::st.ten), P::m(w).key + 1, 1)))
  /// At the drop, the dropping tenure's coverage covers every invalidation preservation acknowledged: the coverage
  /// it built by fencing every page stands, and the drop writes no page.
  val DropCovered = P::ev == "fallback" implies
    P::st.acked.forall(w => C::covered(C::cov.get(P::st.ten), P::m(w).key + 1, 1))
  val safety = C::safety and P::safety and AcksAgree and InvalidationNotReinstated and ExclusionCovered
    and CoveredExcluded and DropCovered

  /// A recovery loads a nonempty set and excludes an entry of its cut whose INVALIDATE was acknowledged.
  val witnessAckedExcludedRetained = act == "recover" and P::st.recovered != Set()
    and P::st.acked.exists(w => P::refs(P::st.named).contains(w))
  /// The recovered successor refuses the FILL of a key tenure 1's acknowledged INVALIDATE covers.
  val witnessSuccessorRefusesAcked = act == "refusedFill" and P::st.phase == "serving" and P::st.srv == 2
    and C::acks.exists(a => a.t == 1 and C::refused.contains((2, a.k, a.v)))
  /// A recovery loads the entry of a page whose coverage write failed its condition.
  val witnessFailedCasRetained = act == "recover" and C::results.keys().exists(i => C::results.get(i).kind == "cover"
    and not(C::results.get(i).ok) and P::st.recovered.exists(w => P::m(w).key == C::results.get(i).p))
  /// A recovery loads key 1's entry, which no INVALIDATE targets, and leaves out the entry of its cut whose coverage
  /// write committed while its reply timed out: the INVALIDATE was never acknowledged, and the recovering tenure's
  /// fenced coverage covers the entry.
  val witnessLostReplyExcluded = act == "recover" and C::timedOut.exists(i => C::results.keys().contains(i)
    and C::results.get(i).ok and C::results.get(i).kind == "cover"
    and P::refs(P::st.named).exists(w => P::m(w).key == C::results.get(i).p
      and not(P::st.acked.contains(w)) and not(P::st.recovered.contains(w))
      and C::covered(C::cov.get(P::st.ten), P::m(w).key + 1, 1)))
    and P::st.recovered.exists(w => P::m(w).key == 1)
  /// The successor drops a cut that holds an entry whose INVALIDATE tenure 1 acknowledged, and the acknowledgment
  /// stands in the coverage it fenced.
  val witnessFallbackKeepsAcked = act == "fallback" and P::st.acked.exists(w => P::st.dropped.contains(w))
    and P::st.acked.forall(w => C::covered(C::cov.get(P::st.ten), P::m(w).key + 1, 1))
}

/// Possibly named slots, the settled floor and reuse (P6, P7). One tenure of `prefix` publishes captures through
/// exact-version Publishes and Confirms, and the log part of `saturation` holds the floor, the tenure's suffix and its
/// appends:
/// - `capture` is prefix's capture, and the ghost `cutOf` records the log head as its cut;
/// - `succeed` is prefix's learned success, together with the log's floor rise to the capture's cut exactly when the
///   success shrinks the possibly named set (`settles` is prefix's `newest` and `shrink`), which is the Rust rule
///   `settled_floor`;
/// - `apply`, `unresolved`, `read`, `confirm` and `stale` are prefix alone; the suffix record, extension, append and
///   durability are the log alone;
/// - `takeover` is the log's takeover together with prefix's recovery read of the named slot. The takeover ends every
///   Publish in flight, as the store record's version bump at a takeover does: prefix takes no step after it, and
///   `reachable` drops the writes in flight.
module prefixSaturation {
  const BOUND: int
  import prefix(BOUND = BOUND) as P from "./prefix"
  import saturation(BOUND = BOUND) as S from "./saturation"
  var turn: int
  var act: str
  /// The log head at each capture, the capture's cut; capture 0 is the record's initial capture.
  var cutOf: int -> int
  var took: bool

  action keepP = all {
    P::named' = P::named, P::namedId' = P::namedId, P::ver' = P::ver, P::known' = P::known,
    P::knownNamed' = P::knownNamed, P::knownId' = P::knownId, P::recovered' = P::recovered, P::possible' = P::possible,
    P::quar' = P::quar, P::pending' = P::pending, P::inflight' = P::inflight, P::committed' = P::committed,
    P::succeeded' = P::succeeded, P::nextId' = P::nextId, P::content' = P::content, P::written' = P::written,
    P::prior' = P::prior, P::submits' = P::submits, P::priorSubmits' = P::priorSubmits, P::turn' = P::turn, P::ev' = P::ev,
    P::reuses' = P::reuses, P::loose' = P::loose, P::stage' = P::stage,
  }
  action keepS = all { S::log' = S::log, S::slots' = S::slots, S::prior' = S::prior, S::turn' = S::turn, S::ev' = S::ev }
  action joint(a: str): bool = all { turn < BOUND, turn' = turn + 1, act' = a }
  action keepGhost = all { cutOf' = cutOf, took' = took }
  /// Prefix's `succeed` of `p` shrinks the possibly named set to `p`'s slot: its `newest` and `shrink`.
  def settles(p: P::Pub): bool =
    p.at + 1 >= P::known and P::submitted.forall(q => q == p.id or P::succeeded.contains(q) or q < p.id)

  action init = all { P::init, S::init, turn' = 0, act' = "init", cutOf' = Map(0 -> 0), took' = false }
  action capture = all { not(took), joint("capture"), P::capture(1), keepS, took' = took,
    cutOf' = if (P::free(P::possible.union(P::quar)) != Set()) cutOf.put(P::nextId, S::log.head) else cutOf }
  action apply = { nondet p = P::inflight.oneOf() all { not(took), joint("apply"), P::apply(p), keepS, keepGhost } }
  action succeed = {
    nondet p = P::pending.oneOf()
    val c = cutOf.get(p.capture)
    all { not(took), joint(if (not(settles(p))) "succeed" else if (p.capture == p.id) "settle" else "settleConfirm"),
          P::succeed(p), keepGhost, if (settles(p) and S::log.floor <= c) S::publish(c) else keepS }
  }
  action unresolved = { nondet p = P::pending.oneOf() all { not(took), joint("unresolved"), P::unresolved(p), keepS, keepGhost } }
  action read = all { not(took), joint("read"), P::read, keepS, keepGhost }
  action confirm = all { not(took), joint("confirm"), P::confirm, keepS, keepGhost }
  action stale = { nondet w = P::written.oneOf() all { not(took), joint("stale"), P::stale(w), keepS, keepGhost } }
  action recordSuffix = { nondet r = 1.to(S::J).oneOf() all { joint("recordSuffix"), S::recordSuffix(r), keepP, keepGhost } }
  action extend = { nondet e = 0.to(S::LMAX + S::J).oneOf() all { joint("extend"), S::extend(e), keepP, keepGhost } }
  action appendBlock = all { joint("append"), S::appendBlock, keepP, keepGhost }
  action written = all { joint("written"), S::written, keepP, keepGhost }
  action takeover = all { not(took), joint("takeover"), S::takeover, P::recover, cutOf' = cutOf, took' = true }
  action step = any { capture, apply, succeed, unresolved, read, confirm, stale, recordSuffix, extend, appendBlock, written,
    takeover }

  /// The captures whose cut the store names or may still name: the named capture and, before the takeover, every
  /// write in flight at the record's version.
  val reachable = Set(P::namedId).union(if (took) Set() else P::inflight.filter(p => p.at == P::ver).map(p => p.capture))
  /// The `settled_floor` premise: the floor lies at or below every reachable cut.
  val FloorBelowReachable = reachable.forall(c => S::log.floor <= cutOf.get(c))
  /// P7: no block at or above a reachable cut is reused; the head stays within `J` blocks of every reachable cut.
  val ReachableHistoryIntact = reachable.forall(c => S::log.head <= cutOf.get(c) + S::J)
  /// Both models' safety, prefix's `NoStaleLoad`, a warm recovery that loads the named capture's own units, and the
  /// joint invariants.
  val safety = P::safety and P::NoStaleLoad and S::safety and FloorBelowReachable and ReachableHistoryIntact

  /// After a warm recovery, an append writes the unit of a block below the settled floor.
  val witnessReuseAfterSettle = took and P::recovered == "warm" and S::ev == "append"
    and S::log.head - 1 - S::J >= 0 and S::log.head - 1 - S::J < S::log.floor
  /// A Confirm's success settles the set and raises the floor above 0.
  val witnessConfirmSettles = act == "settleConfirm" and S::ev == "publish" and S::log.floor > 0
  /// A success that settles nothing, beside a later write still pending or in flight.
  val witnessPendingKeepsFloor = act == "succeed" and P::inflight.union(P::pending).exists(p => p.capture > P::namedId)
  /// A warm recovery of a named capture whose success the host never learned, with the floor below its cut.
  val witnessUnknownNamedRecovered = took and P::recovered == "warm" and P::committed.contains(P::namedId)
    and not(P::succeeded.contains(P::namedId)) and S::log.floor < cutOf.get(P::namedId)
}

/// Acknowledged invalidation through a replacement and the return of the old disk (I1, I2, I5). One shard record, its
/// two coverage pages and two disks. Disk 1 serves generation 1, the generation write names disk 2, and the pages keep
/// what they hold. `P::st` is the image of the disk under the device name with the shard record's fields, and `away` is
/// the image of the other disk. A preservation tenure is the coverage tenure of its number in both generations:
/// - `invalidate` and `invalidateAway` submit the page write of an INVALIDATE of key 0, by the newest tenure and by the
///   tenure that runs on from the displaced disk. The same step takes the entry out of the tenure's live set and leaves
///   the disk's rows and payloads, so a later load can bring the entry back;
/// - `apply` is the store's commit or failed condition, `reply` the host's adoption of that result, which acknowledges
///   a committed coverage write, and `observe` the client's receipt of the acknowledgment. `repeat` and `repeatAway`
///   acknowledge from a page value that the tenure's own acknowledged write holds;
/// - the `reply` that fences a tenure's last page also gives the warm load its exclusions: the entries of the named cut
///   that the tenure's coverage covers enter `P::st.acked`, and `recover` leaves them out;
/// - `lose` and `restart` are a crash and the next tenure of the same generation, and `restart` alone follows a refused
///   open. A tenure crashes only while it serves, so no history has a crash ahead of the open;
/// - `supersede` is the generation write with the bump behind it: it names disk 2 one tenure and one version on, clears
///   the label and the checkpoint, and leaves both pages as they are. A tenure that serves at that step runs on from
///   disk 1, and a write of the record that it still has in flight fails its version. A generation write behind a crash
///   is the history in which that tenure takes no further step. A tenure that has not opened disk 1 by then takes none
///   either: where it would go on to open disk 1, the history with the generation write behind that open stands for it;
/// - `open` compares the record's label with the disk under the name, once the tenure fenced both pages, and enrolls
///   disk 2 where the record holds no label. `openOld` puts disk 1 under the name of a tenure of generation 2;
/// - `fill`, `capture` and `publish` are the newest tenure's on the disk it opened, and `fillAway` is the displaced
///   tenure's FILL. `settle` stands in a prefix alone.
/// The removals, the exclusions, `fillAway`, `supersede` and `openOld` write an image by this module's own text. A GET
/// changes nothing that a later step reads, so no step stands for one: the invariants read, in each state, what a GET
/// admitted there is handed. Preservation key `k` is coverage key `k + 1` at version 1 on page `k`. Key 0 alone is
/// invalidated, and key 1 is the uncovered witness.
module coverageReplacement {
  const BOUND: int
  import coverage(BOUND = BOUND, TENURES = 3, FENCED_FIRST = true) as C from "./coverage"
  import preserve(BOUND = BOUND) as P from "./preserve"
  var turn: int
  /// The number of generation 1's last tenure from the generation write on, and 0 ahead of it.
  var base: int
  /// The disk whose label the shard record holds, 0 for none, and the disk under the device name.
  var label: int
  var disk: int
  var away: P::State
  /// The tenure whose open refused disk 1, 0 for none.
  var held: int
  /// The acknowledgments a client observed, as `(tenure, k, v)`.
  var observed: Set[(int, int, int)]

  /// Every coverage variable but the pages.
  action keepRequests = all {
    C::inflight' = C::inflight, C::results' = C::results, C::pending' = C::pending, C::nextId' = C::nextId,
    C::fenced' = C::fenced, C::cov' = C::cov, C::known' = C::known, C::stale' = C::stale, C::oversized' = C::oversized,
    C::withdrawn' = C::withdrawn, C::resident' = C::resident, C::refused' = C::refused, C::acks' = C::acks,
    C::adoptions' = C::adoptions, C::succeeded' = C::succeeded, C::timedOut' = C::timedOut, C::prevCov' = C::prevCov,
    C::turn' = C::turn,
  }
  action keepC = all { C::pages' = C::pages, keepRequests }
  action keepP = all { P::st' = P::st, P::prior' = P::prior, P::ev' = P::ev, P::turn' = P::turn }
  action keepRecord = all { base' = base, label' = label, disk' = disk, held' = held }
  action joint = all { turn < BOUND, turn' = turn + 1 }
  action joined = all { joint, keepRecord, away' = away, observed' = observed }

  /// Tenure `t` serves from the disk under the name.
  def serves(t: int): bool = P::st.phase == "serving" and P::st.srv == t and C::live(t)
  /// Tenure `t` runs on from the displaced disk.
  def runsOn(t: int): bool = base > 0 and away.srv == t and C::live(t)
  /// Tenure `t` is the newest one and stands ahead of its open.
  def starts(t: int): bool = P::st.phase == "bumped" and P::st.ten == t and held != t and C::live(t)
  def runs(t: int): bool = serves(t) or runsOn(t) or starts(t)
  /// Page 0's value as tenure `t` knows it blocks key 0's version and is the value of an acknowledged write of `t`.
  def answers(t: int): bool = C::blocked(0, C::known.get(t).get(0)).contains((1, 1)) and C::succeeded.exists(i =>
    C::results.get(i).t == t and C::results.get(i).p == 0 and C::results.get(i).page == C::known.get(t).get(0))
  /// Tenure `t` writes page 0 for an INVALIDATE: no acknowledged write of its own answers it, and the re-read behind a
  /// write that failed or timed out is done.
  def covers(t: int): bool = not(answers(t)) and not(C::stale.contains((t, 0)))
  /// The entries of image `s`'s named cut that coverage `c` covers, which a warm load leaves out.
  def omitted(s: P::State, c: C::Cov): Set[int] = s.cuts.get(s.named).ws.map(r => s.meta.get(r).ref)
    .filter(w => w != 0 and C::covered(c, s.meta.get(w).key + 1, 1))

  action init = all { C::init, P::init, turn' = 0, base' = 0, label' = 1, disk' = 1, away' = P::INIT, held' = 0,
    observed' = Set() }
  action fill(k: int): bool = all {
    serves(P::st.ten), P::st.live.get(k) == 0, P::st.free.intersect(P::PAYLOAD) != Set(),
    not(C::covered(C::cov.get(P::st.ten), k + 1, 1)), joined, C::fill(P::st.ten, k + 1, 1), P::fill(k),
  }
  action invalidate = all {
    serves(P::st.ten), covers(P::st.ten), joined, C::invalidate(P::st.ten, 1, 1),
    P::tick("invalidate"), P::st' = { ...P::st, live: P::st.live.set(0, 0) },
  }
  action invalidateAway = all {
    runsOn(away.srv), covers(away.srv), joint, keepRecord, observed' = observed, C::invalidate(away.srv, 1, 1), keepP,
    away' = { ...away, live: away.live.set(0, 0) },
  }
  action repeat = all {
    serves(P::st.ten), not(C::acks.exists(a => a.t == P::st.ten)), joined, C::repeat(P::st.ten, 1, 1),
    P::tick("invalidate"), P::st' = { ...P::st, live: P::st.live.set(0, 0) },
  }
  action repeatAway = all {
    runsOn(away.srv), not(C::acks.exists(a => a.t == away.srv)), joint, keepRecord, observed' = observed,
    C::repeat(away.srv, 1, 1), keepP, away' = { ...away, live: away.live.set(0, 0) },
  }
  /// The displaced tenure admits a FILL by the coverage check of `fill`. A FILL writes disk 1, so none follows that
  /// disk's return.
  action fillAway(k: int): bool = {
    val open = away.free.intersect(P::PAYLOAD)
    val u = P::lowest(open)
    val w = away.nextW
    all {
      runsOn(away.srv), held == 0, away.live.get(k) == 0, open != Set(),
      not(C::covered(C::cov.get(away.srv), k + 1, 1)), joint, keepRecord, observed' = observed,
      C::fill(away.srv, k + 1, 1), keepP,
      away' = { ...away, img: away.img.set(u, w), own: away.own.set(u, w), free: away.free.exclude(Set(u)),
        att: away.att.union(Set({ id: w, unit: u, t: away.srv })), nextW: w + 1, live: away.live.set(k, w),
        meta: away.meta.put(w, { kind: "payload", key: k, unit: u, ref: w, lsn: away.lsn }) },
    }
  }
  /// A pass adopts its results in page order, behind its last submission.
  def due(r: C::Req): bool = runs(r.t) and (r.kind == "cover" or if (r.page == 0)
    C::awaiting(r.t, 1) or C::fenced.get(r.t).contains(1) else not(C::awaiting(r.t, 0)))
  action apply(i: int): bool = all { joined, C::applyId(i), keepP }
  /// At most one reply of a history is lost.
  action timeout(i: int): bool = all {
    C::timedOut == Set(), C::pending.exists(r => r.id == i and due(r)), joined, C::timeoutId(i), keepP,
  }
  action reply(i: int): bool = {
    nondet r = C::pending.filter(r => r.id == i).oneOf()
    val ok = C::results.keys().contains(i) and C::results.get(i).ok
    val fences = ok and r.kind != "cover" and C::fenced.get(r.t).union(Set(r.page)) == C::PAGES
    all { due(r), joined, C::replyId(i),
      if (fences) all { P::tick("source"), P::st' = { ...P::st,
        acked: P::st.acked.union(omitted(P::st, C::extend(C::cov.get(r.t), r.page, r.value))) } }
      else keepP }
  }
  def unobserved: Set[(int, int, int)] = C::acks.map(a => (a.t, a.k, a.v)).exclude(observed)
  action observe = {
    nondet a = unobserved.oneOf()
    all { joint, keepRecord, away' = away, observed' = observed.union(Set(a)), keepC, keepP }
  }
  /// A pass over the pages submits page 0's fence write and then page 1's, each where the page is unfenced.
  action pageFence(p: int): bool = all {
    starts(P::st.ten), not(C::awaiting(P::st.ten, 1)),
    p == 0 or C::awaiting(P::st.ten, 0) or C::fenced.get(P::st.ten).contains(0),
    joined, C::fence(P::st.ten, p), keepP,
  }
  action reread(p: int): bool = { nondet t = C::tenures.oneOf() all { runs(t), joined, C::reread(t, p), keepP } }
  /// A disk takes one capture, of one live entry or more.
  action capture = all {
    P::st.named < 0, P::st.pend == Set(), P::KEYS.exists(k => P::st.live.get(k) != 0), joined, keepC, P::capture,
  }
  action publish = { nondet p = P::st.inflight.oneOf() all { p.at == P::st.ver, joined, keepC, P::applyPub(p) } }
  action settle = { nondet p = P::st.pend.oneOf() all { joined, keepC, P::ackPub(p) } }
  /// Generation 1 crashes at most once, and the last tenure of the instance stays up.
  action lose = all {
    P::st.phase == "serving", P::st.ten < C::TENURES, base > 0 or P::st.ten == 1, joined, keepC, P::lose,
  }
  action restart = all {
    P::st.phase == "lost" or held == P::st.ten, P::st.ten < C::TENURES, joined, keepC, P::takeover,
  }
  action supersede = all {
    base == 0, Set("serving", "bumped").contains(P::st.phase), P::st.ten < C::TENURES, joint, observed' = observed,
    held' = held, keepC, base' = P::st.ten, label' = 0, disk' = 2,
    away' = { ...P::st, srv: if (P::st.phase == "serving") P::st.srv else 0 },
    P::tick("supersede"), P::st' = { ...P::INIT, ten: P::st.ten + 1, ver: P::st.ver + 1, srv: 0, phase: "bumped",
      issued: P::st.issued.union(Set(P::st.ten + 1)), snap: P::st.snap },
  }
  /// The label compare: disk 1 carries its label from the start, and disk 2 is blank until a tenure enrolls it.
  def admits(d: int): bool = label == d or (label == 0 and d == 2)
  def opens: bool = starts(P::st.ten) and C::fenced.get(P::st.ten) == C::PAGES
  action open = all {
    opens, admits(disk), joint, base' = base, label' = disk, disk' = disk, held' = held, away' = away,
    observed' = observed, keepC, P::fence,
  }
  /// The attach of disk 1 ends the device commands of the tenure that runs on from it. Behind a refused open that
  /// tenure still adopts a page reply and acknowledges, since a page write needs no disk. An admitted open takes the
  /// disk's image under the record's tenure, version and checkpoint. A history holds one return.
  action openOld = {
    val image = { ...away, named: P::st.named }
    all {
      disk == 2, held == 0, opens, joint, base' = base, label' = label, observed' = observed, keepC,
      if (admits(1)) all { disk' = 1, held' = held, away' = P::st, P::tick("fence"), P::st' = { ...image,
        ten: P::st.ten, ver: P::st.ver, srv: 0, phase: "fenced", att: Set(), issued: P::st.issued,
        acked: away.acked.union(omitted(image, C::cov.get(P::st.ten))) } }
      else all { disk' = disk, held' = P::st.ten, away' = away, keepP },
    }
  }
  action recover = all { joined, keepC, P::recover }
  /// A step of the store or of another tenure commutes with `restart` behind a crash and with `recover` behind an open,
  /// so nothing stands between the two steps of either pair. The client observes an acknowledgment at once: the
  /// invariant holds each state behind the receipt, so the earliest receipt asks the most.
  action step =
    if (P::st.phase == "lost") restart
    else if (P::st.phase == "fenced") recover
    else if (unobserved != Set()) observe
    else any {
      nondet k = P::KEYS.oneOf()
      any { fill(k), fillAway(k) },
      invalidate, invalidateAway, repeat, repeatAway,
      nondet i = 1.to(C::REQUESTS).oneOf()
      any { apply(i), timeout(i), reply(i) },
      nondet p = C::PAGES.oneOf()
      any { pageFence(p), reread(p) },
      capture, publish, lose, restart, supersede, open, openOld,
    }

  /// A GET of key `k` admitted in this state by tenure `t` or a later one is handed an entry.
  def handed(t: int, k: int): bool =
    (P::st.live.get(k) != 0 and P::st.srv >= t and serves(P::st.srv))
    or (away.live.get(k) != 0 and away.srv >= t and runsOn(away.srv))
  /// I1, I2: behind an acknowledgment that a client observed, neither the acknowledging tenure nor a later one, over a
  /// restart, the generation write or the return of disk 1, fills or hands out the covered version. I2 is open here for
  /// an earlier tenure that runs on from disk 1 and still answers a GET. Configuration `W` of `overlap.qnt` checks that
  /// tenure's last hit against its successor's first acknowledgment, under premises on the two hosts' clocks.
  val NoCoveredBytes = observed.forall(a => not(handed(a._1, a._2 - 1)))
  /// The same from the adopted reply on, ahead of the client's receipt.
  val NoCoveredBytesOnceAdopted = C::acks.forall(a => not(handed(a.t, a.k - 1)))
  /// A client observes adopted acknowledgments alone, since `observe` takes from no other set.
  val ObservedIsAdopted = observed.subseteq(C::acks.map(a => (a.t, a.k, a.v)))
  /// I5: no tenure of generation 2 serves from disk 1. `admits` alone keeps disk 1 closed, so this checks the label
  /// compare as the module states it.
  val OldDiskStaysClosed = not(base > 0 and disk == 1 and P::st.phase == "serving")
  /// The request limit ends no history.
  val RequestsSuffice = C::nextId <= C::REQUESTS
  val safety = C::safety and P::safety and NoCoveredBytes and NoCoveredBytesOnceAdopted and ObservedIsAdopted
    and OldDiskStaysClosed and RequestsSuffice

  /// The last step loaded the named cut, kept key 1's entry and left out the entry of a version whose acknowledgment a
  /// client observed.
  def omits: bool = P::ev == "recover" and P::st.recovered.map(w => P::m(w).key) == Set(1)
    and observed.exists(a => P::refs(P::st.named).exists(w => P::m(w).key == a._2 - 1))
  val witnessOldDiskReopened = base == 0 and omits
  val witnessNewDiskReopened = base > 0 and omits
  /// The return of disk 1 ahead of disk 2's enrollment, and then the completed replacement: an open refused disk 1, and
  /// a later tenure serves key 1 from disk 2 while its coverage holds the version that generation 1 acknowledged to a
  /// client.
  val witnessReturnThenServes = held > 0 and serves(P::st.ten) and P::st.live.get(1) != 0
    and observed.exists(a => a._1 <= base and C::covered(C::cov.get(P::st.ten), a._2, a._3))
  /// Disk 1 is refused under disk 2's label.
  val witnessReturnBehindLabel = held == P::st.ten and label == 2 and observed != Set()
  /// The last step was a displaced tenure's adoption of the reply to its own INVALIDATE's page write.
  def adoptsLate: bool = C::acks.exists(a => runsOn(a.t) and unobserved.contains((a.t, a.k, a.v))
    and C::results.get(a.id).kind == "cover")
  /// A displaced tenure acknowledges its INVALIDATE while a tenure of generation 2 serves.
  val witnessLateReply = serves(P::st.ten) and adoptsLate
  /// A displaced tenure acknowledges its INVALIDATE behind the return and the refusal of disk 1.
  val witnessLateReplyBehindReturn = held > 0 and adoptsLate
  /// A tenure of generation 2 serves under coverage of a version whose page write committed in generation 1 and whose
  /// reply was lost, with no acknowledgment.
  val witnessUnknownCommit = base > 0 and serves(P::st.ten) and C::acks == Set() and C::timedOut.exists(i =>
    C::results.keys().contains(i) and C::results.get(i).ok and C::results.get(i).kind == "cover"
    and C::results.get(i).t <= base)
}

/// One capture pass from its start to the settlement of its Publish (P3, P5, P6). One tenure of `suffix` runs one pass
/// of `capture` and publishes it through the exact-version writes of `prefix`, and its host can be lost in every state:
/// - `bind`, `publish`, `remove`, `release`, `start` and `scan` are those of `captureSuffix`;
/// - `place` is the capture's checkpoint, and `slot` takes the lowest slot that prefix holds free. `writeUnit` and
///   `readBack` are ghosts alone: the pass writes the units of the slot in their order, and it reads each one back, ahead
///   of the next one's write or behind it;
/// - `submit` is prefix's capture, once every unit is read back, and `pub` is the id of its Publish;
/// - `apply` is the store's commit or refusal of a write. The commit of the pass's Publish is the suffix's
///   `publishPass` while the tenure waits for the reply, and its `landAsked` once the tenure gave the reply up, behind
///   the host's loss as well. `publishPass` at the apply moves the writer's room ahead of the reply; no step here turns
///   the ring, so the room stays the tenure's first region and no history is added or left out;
/// - `unresolved` gives a reply up or adopts a refusal. For the pass's Publish in flight it is the suffix's `sendPass`,
///   enabled wherever that Publish is in flight. A reply that is lost behind the commit is the history that gives it up
///   ahead of the commit. A host can be lost while it waits, and a commit of that Publish behind the loss is reached as
///   the history that gives the reply up ahead of the loss;
/// - `succeed` is prefix's learned success. That of a Confirm shows the tenure the record, the suffix's `settle` of a
///   Publish that it gave up. `read` and `confirm` run from the submission until the pass's own success is learned;
/// - `recover` is the suffix's recovery together with prefix's read of the named slot. The suffix's attempts in flight
///   end there; prefix's `pending` and `inflight` stand as they were, and no write of them is applied behind it.
/// One pass runs in a trace, since the capture leaves `idle` once.
module passPublication {
  const BOUND: int
  import capture(BOUND = BOUND) as C from "./capture"
  import suffix(BOUND = BOUND, UNCERTIFIED = 4) as S from "./suffix"
  import prefix(BOUND = BOUND) as P from "./prefix"
  /// The units of a checkpoint slot.
  pure val STAGE = Set(0, 1)
  var turn: int
  var act: str
  /// The suffix INSERT id of each published capture entry, and the head LSN at the pass's start.
  var idOf: int -> int
  var startCut: int
  /// The placed slot, -1 for none, its units written and those read back, and the id of the pass's Publish, 0 for none.
  var slot: int
  var wrote: Set[int]
  var back: Set[int]
  var pub: int
  /// The store committed the pass's Publish behind the host's loss. At the recovery no variable of a source model tells
  /// that commit from one ahead of the loss. The witnesses alone read it.
  var late: bool

  action keepC = all { C::st' = C::st, C::turn' = C::turn }
  action keepS = all {
    S::session' = S::session, S::live' = S::live, S::ever' = S::ever, S::nextId' = S::nextId, S::lsnHead' = S::lsnHead,
    S::open' = S::open, S::reserved' = S::reserved, S::capacity' = S::capacity, S::start' = S::start,
    S::region' = S::region, S::pending' = S::pending, S::replaced' = S::replaced, S::durable' = S::durable,
    S::certified' = S::certified, S::chain' = S::chain, S::owed' = S::owed, S::applied' = S::applied,
    S::departed' = S::departed, S::damagedRead' = S::damagedRead, S::cut' = S::cut, S::base' = S::base, S::passCut' = S::passCut,
    S::passBase' = S::passBase, S::held' = S::held, S::payload' = S::payload,
    S::liveAt' = S::liveAt, S::durableLive' = S::durableLive, S::before' = S::before, S::removedIds' = S::removedIds,
    S::tombAt' = S::tombAt, S::insAt' = S::insAt, S::damagedLsns' = S::damagedLsns, S::prior' = S::prior,
    S::missed' = S::missed, S::gone' = S::gone,
    S::phase' = S::phase, S::recovered' = S::recovered, S::damage' = S::damage, S::conflict' = S::conflict,
    S::excludedIds' = S::excludedIds, S::supersededIds' = S::supersededIds, S::droppedIds' = S::droppedIds,
    S::turn' = S::turn, S::ev' = S::ev, S::drainPublished' = S::drainPublished, S::dropFloor' = S::dropFloor,
    S::sealedRecord' = S::sealedRecord, S::drainLoss' = S::drainLoss,
    S::named' = S::named, S::origin' = S::origin, S::ring' = S::ring, S::seenFloor' = S::seenFloor, S::stray' = S::stray, S::hidden' = S::hidden,
    S::askedCut' = S::askedCut, S::askedBase' = S::askedBase, S::askedRaises' = S::askedRaises,
    S::askedLanded' = S::askedLanded,
  }
  action keepP = all {
    P::named' = P::named, P::namedId' = P::namedId, P::ver' = P::ver, P::known' = P::known,
    P::knownNamed' = P::knownNamed, P::knownId' = P::knownId, P::recovered' = P::recovered, P::possible' = P::possible,
    P::quar' = P::quar, P::pending' = P::pending, P::inflight' = P::inflight, P::committed' = P::committed,
    P::succeeded' = P::succeeded, P::nextId' = P::nextId, P::content' = P::content, P::written' = P::written,
    P::prior' = P::prior, P::submits' = P::submits, P::priorSubmits' = P::priorSubmits, P::turn' = P::turn, P::ev' = P::ev,
    P::reuses' = P::reuses, P::loose' = P::loose, P::stage' = P::stage,
  }
  action joint(a: str): bool = all { turn < BOUND, turn' = turn + 1, act' = a }
  action keepIds = all { idOf' = idOf, startCut' = startCut }
  action stage(at: int, w: Set[int], b: Set[int], p: int): bool = all {
    slot' = at, wrote' = w, back' = b, pub' = p, late' = late,
  }
  action keepStage = stage(slot, wrote, back, pub)
  action keepGhost = all { keepIds, keepStage }
  /// The capturing tenure, the suffix's first, serves.
  def first: bool = S::session == 2 and S::phase == "serving"

  action init = all {
    C::init, S::init, P::init, turn' = 0, act' = "init", idOf' = Map(), startCut' = -1, slot' = -1, wrote' = Set(),
    back' = Set(), pub' = 0, late' = false,
  }
  action bind(s: int, u: int): bool = all { first, joint("bind"), C::bind(s, u), keepS, keepP, keepGhost }
  action publish(s: int): bool = {
    nondet e = C::st.bound.filter(e => e.slot == s).oneOf()
    val r = { kind: "ins", key: s + 1, unit: e.unit, id: S::nextId, old: 0, oldUnit: 0, split: false }
    all { first, keepP, keepStage, S::fill(s + 1, e.unit, false),
      if (S::fits(r)) all { joint("publish"), C::publish(s), idOf' = idOf.put(e.id, S::nextId), startCut' = startCut }
      else all { joint("refusedPublish"), keepC, keepIds },
    }
  }
  action remove(s: int): bool = {
    nondet r = S::live.filter(x => x.key == s + 1).oneOf()
    val t = { kind: "rem", key: r.key, unit: r.unit, id: 0, old: r.id, oldUnit: r.unit, split: false }
    all { first, keepP, keepGhost, S::evict(r),
      if (S::fits(t)) all { joint("remove"), C::remove(s) } else all { joint("refusedRemove"), keepC },
    }
  }
  action release(s: int): bool = all {
    first, C::st.retiring.filter(e => e.slot == s).forall(e => not(S::held.contains(e.unit))),
    joint("release"), C::release(s), keepS, keepP, keepGhost,
  }
  action start = all {
    first, joint("start"), C::start, S::startPass, keepP, idOf' = idOf, startCut' = S::lsnHead, keepStage,
  }
  action scan = all { first, joint("scan"), C::scan, keepS, keepP, keepGhost }
  action place = all {
    first, joint("place"), C::complete, keepS, keepP, keepIds,
    stage(P::lowest(P::free(P::possible.union(P::quar))), wrote, back, pub),
  }
  action writeUnit(u: int): bool = all {
    first, slot >= 0, wrote == STAGE.filter(v => v < u), joint("writeUnit"), keepC, keepS, keepP,
    keepIds, stage(slot, wrote.union(Set(u)), back, pub),
  }
  action readBack(u: int): bool = all {
    first, wrote.contains(u), not(back.contains(u)), joint("readBack"), keepC, keepS, keepP, keepIds,
    stage(slot, wrote, back.union(Set(u)), pub),
  }
  action submit = all {
    first, slot >= 0, pub == 0, back == STAGE, joint("submit"), keepC, keepS, P::capture(C::st.checkpoint.size()),
    keepIds, stage(slot, wrote, back, P::nextId),
  }
  /// The tenure waits for the reply to the pass's Publish.
  def waits: bool = P::pending.exists(p => p.id == pub)
  action apply(i: int): bool = {
    val commits = i == pub and P::inflight.exists(p => p.id == i and p.at == P::ver)
    all {
      S::session == 2, joint("apply"), P::applyId(i), keepC, keepIds, slot' = slot, wrote' = wrote, back' = back,
      pub' = pub, late' = (late or (commits and not(first))),
      if (not(commits)) keepS else if (waits) S::publishPass else S::landAsked,
    }
  }
  action succeed(i: int): bool = all {
    first, joint("succeed"), P::succeedId(i), keepC, keepGhost, if (S::askedCut >= 0) S::settle else keepS,
  }
  action unresolved(i: int): bool = all {
    first, i != pub or not(P::committed.contains(i)), joint("unresolved"), P::unresolvedId(i), keepC, keepGhost,
    if (i == pub and P::inflight.exists(p => p.id == i)) S::sendPass else keepS,
  }
  def unlearned: bool = pub > 0 and not(P::succeeded.contains(pub))
  action read = all { first, unlearned, joint("read"), P::read, keepC, keepS, keepGhost }
  action confirm = all { first, unlearned, joint("confirm"), P::confirm, keepC, keepS, keepGhost }
  action seal = all { first, joint("seal"), S::seal, keepC, keepP, keepGhost }
  /// A pending block lands, before or after the host loss and until the successor's fence ends the attempt.
  action land = {
    nondet b = S::pending.oneOf()
    all { S::session == 2, joint("land"), S::land(b), keepC, keepP, keepGhost }
  }
  action blockDone = {
    nondet b = S::pending.oneOf()
    all { first, joint("blockDone"), S::complete(b), keepC, keepP, keepGhost }
  }
  action certify = all { first, joint("certify"), S::certify, keepC, keepP, keepGhost }
  action extend = all { first, joint("extend"), S::extend, keepC, keepP, keepGhost }
  action lose = all { first, joint("lose"), S::lose, keepC, keepP, keepGhost }
  action recover = all { S::session == 2, joint("recover"), S::recover, P::recover, keepC, keepGhost }
  action step = any {
    nondet s = Set(0, 1).oneOf()
    nondet u = Set(1, 2).oneOf()
    any { bind(s, u), publish(s), remove(s), release(s) },
    nondet u = STAGE.oneOf()
    any { writeUnit(u), readBack(u) },
    nondet i = 1.to(P::CAPTURES).oneOf()
    any { apply(i), succeed(i), unresolved(i) },
    start, scan, place, submit, read, confirm, seal, land, blockDone, certify, extend, lose, recover,
  }

  def sid(e: C::Entry): int = idOf.get(e.id)
  /// The store names the pass's capture. Until then it names the record's first checkpoint, which has no entry and the
  /// cut 0.
  val passNamed = pub > 0 and P::namedId == pub
  /// The INSERT of `r` is whole on the medium at `from` or above, with no hole from the cut on ahead of it in its
  /// suffix.
  def journaled(r: S::Mutation, from: int): bool = S::insAt.keys().contains(r.id) and S::insAt.get(r.id) >= from
    and S::intact(S::insAt.get(r.id)) and not(S::behindHole(r))
  /// - The record's cut and entries are those of the capture that the store names.
  /// - Where the store names the pass's capture, the named slot is the placed one with every unit read back. Until then
  ///   the store does not name the slot that the pass writes.
  /// - A recovery is warm, and it loads exactly the members of the named capture and the entries journaled from its cut
  ///   on, less those that a whole tombstone on the medium excludes. A tombstone with a hole from the cut on ahead of
  ///   it in the record's last suffix excludes none, since the load takes that hole for the tail. No term reads what
  ///   the replay itself reports of an entry that it leaves out.
  val NamedCutGivesOneMembership = {
    val members = if (passNamed) C::st.checkpoint.map(e => sid(e)) else Set()
    val from = if (passNamed) startCut else 0
    and {
      S::cut == from and S::base.map(r => r.id) == members,
      if (passNamed) P::named == slot and back == STAGE else P::named != slot,
      act == "recover" implies {
        val due = S::ever.filter(r => members.contains(r.id) or journaled(r, from))
        P::recovered == "warm"
          and S::recovered == due.filter(r => not(S::tombstoned(r.id)) or S::cutBehind(r.id, false))
      },
    }
  }
  val safety = C::safety and S::safety and P::safety and NamedCutGivesOneMembership

  /// Each witness is a recovery that loads a nonempty set.
  def loads: bool = act == "recover" and S::recovered != Set()
  /// The host was lost with every unit read back and no Publish submitted.
  val witnessLostBeforeCommit = loads and back == STAGE and pub == 0
  /// The store committed the pass's Publish ahead of the host's loss, and the tenure had given its reply up.
  val witnessUnknownPublishRecovered = loads and passNamed and not(late) and not(waits) and unlearned
  /// The tenure learned the success of the pass's Publish, and the recovery leaves out a member that the walk saved, by
  /// its whole REMOVE above the cut.
  val witnessLostAfterCommit = loads and passNamed and not(unlearned)
    and C::st.side.exists(e => S::excludedIds.contains(sid(e)))
  /// The store committed the pass's Publish behind the host's loss.
  val witnessAppliedBehindLoss = loads and passNamed and late
}

/// Passes that name an older cut (P3, P5). One tenure of `suffix`, whose ring turns, runs passes one behind another. A
/// pass names the head, or a block from the record's cut on that the journal still holds and that opens a record. The
/// tenure keeps the count of insertions ahead of each block, and a pass writes the live members that the count of its
/// cut takes in:
/// - `fill`, `evict`, `seal`, `land`, `blockDone`, `certify`, `extend`, `lose` and `recover` are the suffix's. A record
///   is sealed at once in a block of its own, and one INSERT of a history in two blocks, of which the second opens with
///   the rest of it. A fill takes the lowest free unit, and the certified and the reserved end rise where the head
///   meets them;
/// - `startPass` takes the cut and its count. `visit` reads the keys in order and takes each member as it stands then.
///   A member that left ahead of its visit has its REMOVE in the journal from the cut on;
/// - `publish` is the suffix's `publishPass`, the store's commit with its answer;
/// - `leave` is a removal that no record holds, once a history. The unit stays out of the pool. From then on a pass
///   names the head of that moment or a later cut, and a pass under way publishes nothing.
/// The pass's cut and image stand in the suffix's `passCut` and `passBase`, which `startPass` and `visit` write by this
/// module's own text, as `leave` writes `live`, `held` and `removedIds`. The slot, its units and a Publish with no
/// answer stay with `passPublication`. `turn` counts the first `ROOT` steps and then stands still, and the suffix's
/// copy counts none, so a search holds every history of `BLOCKS` blocks and `PASSES` passes.
module olderCut {
  const BOUND: int
  import suffix(BOUND = BOUND, UNCERTIFIED = 4) as S from "./suffix"
  pure val BLOCKS = 6
  pure val PASSES = 2
  pure val ROOT = 7
  /// The start of a pass: the insertions ahead of it, and whether it could name the head alone.
  type Start = {now: int, sole: bool}
  /// A pass under way: the insertions ahead of its cut, its start, the keys that it visited, and whether a member left
  /// unrecorded since then.
  type Walk = {count: int, start: Start, visited: Set[int], released: bool}
  /// `counts` holds the insertions ahead of each block, by its LSN, `rest` the block that opens with the rest of a
  /// record, -1 for none, and `clean` the head at the last removal that no record holds. `passes` counts the passes
  /// that started. Behind `ends` the tenure takes no further step and its blocks land unseen. The witnesses alone read
  /// `last`, the start of the last pass that published.
  type Own = {counts: int -> int, rest: int, walk: Walk, passes: int, clean: int, ends: bool, last: Start}
  pure val NO_START: Start = {now: 0, sole: false}
  pure val NO_WALK: Walk = {count: 0, start: NO_START, visited: Set(), released: false}
  var turn: int
  var act: str
  var own: Own

  /// Every variable of the suffix but the ones that this module's own steps write.
  action keepLog = all {
    S::session' = S::session, S::ever' = S::ever, S::nextId' = S::nextId, S::lsnHead' = S::lsnHead,
    S::open' = S::open, S::reserved' = S::reserved, S::capacity' = S::capacity, S::start' = S::start,
    S::region' = S::region, S::pending' = S::pending, S::replaced' = S::replaced, S::durable' = S::durable,
    S::certified' = S::certified, S::chain' = S::chain, S::owed' = S::owed, S::applied' = S::applied,
    S::departed' = S::departed, S::damagedRead' = S::damagedRead, S::cut' = S::cut, S::base' = S::base,
    S::payload' = S::payload, S::liveAt' = S::liveAt, S::durableLive' = S::durableLive, S::before' = S::before,
    S::tombAt' = S::tombAt, S::insAt' = S::insAt, S::damagedLsns' = S::damagedLsns, S::prior' = S::prior,
    S::missed' = S::missed, S::gone' = S::gone,
    S::phase' = S::phase, S::recovered' = S::recovered, S::damage' = S::damage, S::conflict' = S::conflict,
    S::excludedIds' = S::excludedIds, S::supersededIds' = S::supersededIds, S::droppedIds' = S::droppedIds,
    S::turn' = S::turn, S::ev' = S::ev, S::drainPublished' = S::drainPublished, S::dropFloor' = S::dropFloor,
    S::sealedRecord' = S::sealedRecord, S::drainLoss' = S::drainLoss,
    S::named' = S::named, S::origin' = S::origin, S::ring' = S::ring, S::seenFloor' = S::seenFloor,
    S::stray' = S::stray, S::hidden' = S::hidden, S::askedCut' = S::askedCut, S::askedBase' = S::askedBase,
    S::askedRaises' = S::askedRaises, S::askedLanded' = S::askedLanded,
  }
  /// The pass stands at `cut` with `image`, and the suffix stays as it is.
  action imaged(cut: int, image: Set[S::Mutation]): bool = all {
    S::passCut' = cut, S::passBase' = image, S::live' = S::live, S::held' = S::held, S::removedIds' = S::removedIds,
    keepLog,
  }
  /// The properties read the label of two steps, and each other step takes one label, so equal successors merge.
  action joint(a: str): bool = all {
    turn' = if (turn < ROOT) turn + 1 else turn, act' = if (Set("publish", "recover").contains(a)) a else "step",
  }
  action keepOwn = own' = own
  /// The tenure serves with no record in its open block.
  def serves: bool = S::session == 2 and S::phase == "serving" and S::open.length() == 0
  def running: bool = S::passCut >= 0
  /// Whether the log takes a record of `n` blocks.
  def room(n: int): bool =
    S::lsnHead + n <= BLOCKS and S::lsnHead + n <= S::reserved and S::lsnHead + n <= S::certified + 4

  action init = all {
    S::init, turn' = 0, act' = "init",
    own' = {counts: Map(), rest: -1, walk: NO_WALK, passes: 0, clean: 0, ends: false, last: NO_START},
  }
  action turnOn = all { joint("turnOn"), S::turnOn, keepOwn }
  action fill(k: int, split: bool): bool = {
    val free = S::UNITS.exclude(S::owned)
    all {
      serves, room(if (split) 2 else 1), split implies own.rest < 0, free != Set(), joint("fill"),
      S::fill(k, if (free.contains(1)) 1 else 2, split), keepOwn,
    }
  }
  action evict(k: int): bool = {
    nondet r = S::live.filter(r => r.key == k).oneOf()
    all { serves, room(1), joint("evict"), S::evict(r), keepOwn }
  }
  action seal = {
    val now = S::nextId - 1
    val first = own.counts.put(S::lsnHead, if (S::open[0].kind == "ins") now - 1 else now)
    all {
      joint("seal"), S::seal,
      own' = if (S::open[0].split) {...own, counts: first.put(S::lsnHead + 1, now), rest: S::lsnHead + 1}
        else {...own, counts: first},
    }
  }
  action leave(k: int): bool = {
    nondet r = S::live.filter(r => r.key == k).oneOf()
    all {
      serves, own.clean == 0, joint("leave"), S::live' = S::live.exclude(Set(r)), S::held' = S::held.union(Set(r.unit)),
      S::removedIds' = S::removedIds.union(Set(r.id)), S::passCut' = S::passCut, S::passBase' = S::passBase, keepLog,
      own' = {...own, clean: S::lsnHead, walk: {...own.walk, released: running}},
    }
  }
  /// A landing that the tenure learns of is `blockDone`, and one that it never learns of shows at a start alone.
  action land = { nondet b = S::pending.oneOf() all { serves, joint("land"), S::land(b), own' = {...own, ends: true} } }
  action blockDone = { nondet b = S::pending.oneOf() all { serves, joint("blockDone"), S::complete(b), keepOwn } }
  /// Both ends rise as soon as a record of two blocks would not fit ahead of them.
  def certifies: bool = S::lsnHead >= S::certified + 3 and S::certified < S::durable
  def extends: bool = S::lsnHead >= S::reserved - 1 and S::reserved < S::capacity
  action certify = all { serves, joint("certify"), S::certify, keepOwn }
  action extend = all { serves, joint("extend"), S::extend, keepOwn }

  /// The journal keeps each block from the record's cut on.
  def held(l: int): bool = S::cut <= l
  /// The journal took every change from block `l` on.
  def recorded(l: int): bool = own.clean <= l
  /// Block `l` opens a record. A replay that begins at the rest of one is refused.
  def opens(l: int): bool = l != own.rest
  def named(l: int): bool = held(l) and recorded(l) and opens(l)
  action startPass(l: int): bool = {
    val now = S::nextId - 1
    val ahead = if (l == S::lsnHead) now else own.counts.get(l)
    val sole = 0.to(S::lsnHead - 1).forall(o => not(named(o)))
    all {
      serves, not(running), own.passes < PASSES, l <= S::lsnHead, named(l), joint("startPass"), imaged(l, Set()),
      own' = {...own, walk: {...NO_WALK, count: ahead, start: {now: now, sole: sole}}, passes: own.passes + 1},
    }
  }
  action visit = {
    val k = own.walk.visited.size() + 1
    val members = S::live.filter(r => r.key == k and r.id <= own.walk.count)
    all {
      serves, running, own.walk.visited != S::KEYS, joint("visit"), imaged(S::passCut, S::passBase.union(members)),
      own' = {...own, walk: {...own.walk, visited: own.walk.visited.union(Set(k))}},
    }
  }
  action publish = all {
    serves, running, own.walk.visited == S::KEYS, not(own.walk.released), joint("publish"), S::publishPass,
    own' = {...own, walk: NO_WALK, last: own.walk.start},
  }
  action lose = all { serves, joint("lose"), S::lose, keepOwn }
  action recover = all { S::session == 2, S::phase == "lost", joint("recover"), S::recover, keepOwn }
  action step =
    if (S::open.length() > 0) seal
    else if (S::phase == "lost") recover
    else if (own.ends) any { land, lose }
    else if (certifies) certify
    else if (extends) extend
    else any {
      nondet k = S::KEYS.oneOf()
      nondet split = Set(true, false).oneOf()
      any { fill(k, split), evict(k), leave(k) },
      nondet l = 0.to(BLOCKS).oneOf()
      startPass(l),
      visit, publish, land, blockDone, lose,
    }

  /// A load of the record reads block `l`: the block lies in the suffix that the record names, from the cut on, and it
  /// stands on its unit or its write is on its way.
  def read(l: int): bool = S::cut <= l and S::start <= l and l < S::lsnHead
    and (S::intact(l) or S::pending.exists(b => b.lsn == l))
  /// Every block of the INSERT of `r` satisfies `on`.
  def inserts(r: S::Mutation, on: int => bool): bool = S::insAt.keys().contains(r.id)
    and on(S::insAt.get(r.id)) and (not(r.split) or on(S::insAt.get(r.id) + 1))
  def inserted(r: S::Mutation): bool = inserts(r, l => read(l))
  def removed(r: S::Mutation): bool = S::tombAt.keys().contains(r.id) and read(S::tombAt.get(r.id)._1)
  /// The members of the named image and of each whole INSERT ahead of the first hole, less the ones that a whole REMOVE
  /// excludes. A member gives way to a later one of its key, and one of the image to each of the journal on its key or
  /// its unit.
  def due: Set[S::Mutation] = {
    def stands(r: S::Mutation): bool = not(S::tombstoned(r.id)) or S::cutBehind(r.id, false)
    val later = S::ever.filter(r =>
      inserts(r, l => S::cut <= l and S::intact(l)) and not(S::behindHole(r)) and stands(r))
    val newest = later.filter(r => later.forall(j => j.key != r.key or j.id <= r.id))
    newest.union(S::base.filter(r => stands(r) and later.forall(j => j.key != r.key and j.unit != r.unit)))
  }
  /// At each commit the named image and the replay of every block from the named cut on give the members that the
  /// tenure serves. A start behind it serves the members of that image and of the journal that stands.
  val NamedCutGivesOneMembership = and {
    act == "publish" implies
      S::ever.filter(r => (S::base.contains(r) or inserted(r)) and not(removed(r))) == S::live,
    act == "recover" implies S::live == due,
  }
  /// The image holds no member that the replay brings as well.
  val ImageIsOlderThanItsCut = act == "publish" implies S::base.forall(r => not(inserted(r)))
  val safety = S::safety and NamedCutGivesOneMembership and ImageIsOlderThanItsCut

  /// A start serves the members that the tenure served at its end, each of them inserted ahead of the start of the last
  /// pass that published, whose cut lies above 0.
  def loads: bool = act == "recover" and S::cut > 0 and S::live == S::prior._1 and S::live != Set()
    and S::live.forall(r => r.id <= own.last.now)
  /// The image was empty, and the journal held a member of each key.
  val witnessEmptyImageServesEveryKey = loads and S::base == Set() and S::live.size() == 2
  /// The image held the member that is older than the cut, and the journal one of the other key.
  val witnessSurvivorInTheImage = loads and S::base.size() == 1 and S::live.size() == 2
  /// No block below the head could be named, and the pass took the head.
  val witnessHeadWhereNoBlockServes = loads and own.last.sole
}
