/// The replacement of a generation that no session fenced, behind a lost owner: the loss model of `loss.qnt` with
/// one more step of a reconciler, the first owner's acquisition beside it, and coverage page 0 of shard 1. A flip
/// names one host the owner of the new generation at `E = 0`. Where that host is lost ahead of its fence of page 0,
/// the step reads the shard record and page 0, writes page 0 by its exact version with a fence of the next
/// generation and no epoch (the seal), asks for the detach of the generation's volume, takes two clean listings and
/// flips the shard record by its exact version to a volume the provider made. Page 0 is another record than the
/// shard record, so the flip's write reads no fence that lands on page 0 behind the step's read of it; the seal is
/// the write that orders that read against every session of the generation.
///
/// An owner is the host a generation's flip names, one for each generation. Its acquisition makes the requests of
/// `Fresh::run` in their order: the record read, the bump of `E`, the device commands up to the fresh Report, the
/// activation write, the Confirm, and the fence of page 0, a read and an exact-version write. Each is one action, so
/// each can wait while every other process runs, and a write can commit with its reply lost. An owner whose fence
/// write is acknowledged holds the page's entries as its coverage and serves; it acknowledges an INVALIDATE by an
/// exact-version write of the page, and names a checkpoint by an exact-version write of the shard record. An owner
/// whose attempt ended starts again while its attempts last, at the `E` the record holds (its return).
module unfenced {
  /// The loss model's own turn bound, above every turn a case of this module takes: a case bounds its search in
  /// its own frame.
  pure val TURNS = 4096
  import loss(BOUND = TURNS) as L from "./loss"

  /// Coverage page 0: its fence, the INVALIDATEs its entries hold and its version.
  type Page = {fence: int, entries: Set[int], ver: int}
  /// The tenure fields of shard 1's record at generation `g`: the attempt counter `E` and whether the record names
  /// a checkpoint. The record's generation, active volume and version stand in the loss model's shard record.
  type Tenure = {g: int, e: int, ck: bool}
  /// One owner: its next request (`idle` between attempts, `out` once it withdrew); the attempt its session
  /// carries, or the `E` it last read; the shard and page versions its next writes condition on; the entries of
  /// its last page read or write; the volume its attempt runs on; the fence rounds it used; whether it holds the
  /// page's entries as its coverage; that coverage; and whether it serves from its volume.
  type Owner = {pc: str, e: int, sver: int, pver: int, pent: Set[int], vol: int, rounds: int, held: bool,
    cov: Set[int], serving: bool}
  /// One reconciler's step: its next request, whether it started beside a lost owner, the generation its shard
  /// read showed, and the shard and page versions and the page entries its writes carry.
  type Loop = {pc: str, lost: bool, gen: int, sver: int, pver: int, pent: Set[int]}
  /// A committed flip of the step: the generation its shard read showed and the one its write replaced.
  type Exit = {read: int, over: int}
  type Note = {act: str, who: int, pc: str, res: str}
  /// This module's state: page 0, the record's tenure fields, the owners and the reconcilers; `gone`, the
  /// generations whose volume the provider detached from its owner's host; `leaving`, the generations whose
  /// volume's detach a step asked for and the provider has not made; and history: the INVALIDATEs an owner
  /// acknowledged, the generations a session of which fenced page 0, the generations whose volume holds an
  /// activation record, the committed flips of the step, and the last action. `marks` holds the state of the
  /// spare of the step's flip and the history of the step's order: `bare`, the record names no spare; `drawing`,
  /// a withdrawal of the spare wrote its page barrier and has not retired the spare; `drawn`, a withdrawal
  /// ended; `redrawn`, a withdrawal began behind a seal, and `respared`, the next attempt named a spare behind
  /// such a withdrawal; `barred`, a move holds the spare's host, `moved`, that move ended, and `waited`, a step
  /// that read the move ended ahead of its seal; `sealed`, a seal committed; `late`, a seal committed whose page
  /// read preceded a withdrawal's barrier; `blind`, a step went on to its seal from a page read under a move;
  /// `spareless`, a step went on to its seal from a page read over a record with no spare;
  /// `holding`, a hold of the step's receipt wrote its page barrier and has not written the receipt; `outrun`, a
  /// seal wrote the receipt back behind that hold's read of it; and `held`, the hold committed. `ended`, a step
  /// wrote the receipt with the cause of a volume loss and no seal. `bar` is the page version a withdrawal's
  /// barrier wrote.
  type World = {
    page: Page, ten: Tenure, owners: int -> Owner, loops: int -> Loop, gone: Set[int], leaving: Set[int],
    acked: Set[int], fenced: Set[int], activated: Set[int], exits: Set[Exit], note: Note,
    marks: Set[str], bar: int
  }
  var ex: World

  pure val GENS = Set(1, 2, 3)
  pure val LOOPS = Set(1, 2)
  /// The shard the step serves, and the host a loss of which the step reads as its owner's: generation 2's.
  pure val SHARD = 1
  pure val HOST = 1
  /// The attempts one owner makes at its generation.
  pure val ATTEMPTS = 2
  /// The fence rounds of one attempt.
  pure val ROUNDS = 2
  /// The session `g * 8 + 2E` of generation `g` behind its `E`th bump: sessions order by generation first.
  pure def session(g: int, e: int): int = g * 8 + 2 * e
  /// The seal a step writes over generation `g`: the next generation with no epoch, above every session of `g`
  /// and below every session of `g + 1`.
  pure def sealOver(g: int): int = (g + 1) * 8
  /// Whether `fence` is the session of an attempt of generation `g`.
  pure def fencedAt(fence: int, g: int): bool = fence / 8 == g and fence % 8 >= 2
  pure val IDLE: Owner = {pc: "idle", e: 0, sver: 0, pver: 0, pent: Set(), vol: 0, rounds: 0, held: false,
    cov: Set(), serving: false}
  pure val REST: Loop = {pc: "idle", lost: false, gen: 0, sver: 0, pver: 0, pent: Set()}
  pure def noted(act: str, who: int, pc: str, res: str): Note = {act: act, who: who, pc: pc, res: res}

  /// The parts of the two states the definitions below read.
  val record = L::shardRecs.get(SHARD)
  val turn = L::turn
  /// Whether the control plane reads the host of generation 2's owner lost.
  val ownerLost = L::lostHosts.contains(HOST)
  /// Whether the record's active volume reads lost.
  val activeLost = L::volumes.get(record.active).health == L::LOST
  def marked(m: str): bool = ex.marks.contains(m)
  /// The tenure fields of the record at the generation it holds: a flip writes `E = 0` and no checkpoint.
  val tenure = if (ex.ten.g == record.g) ex.ten else {g: record.g, e: 0, ck: false}
  /// Whether generation `g`'s owner reaches volume `vol`: the provider keeps the attachment and the volume is
  /// not lost.
  def reaches(g: int, vol: int): bool = not(ex.gone.contains(g)) and L::volumes.get(vol).health != L::LOST
  /// Whether the record stands behind a completed replacement: its active volume is the one the shard's receipt
  /// records as created, under a record that names the shard.
  val replaced = record.g > 1 and L::receipts.get(SHARD).phase == "created"
    and L::receipts.get(SHARD).vol == record.active and L::volRecs.get(record.active).shard == SHARD

  def own(g: int): Owner = ex.owners.get(g)
  /// `w` with owner `g` at `o` and the action's note.
  def placed(w: World, g: int, o: Owner, res: str): World =
    {...w, owners: w.owners.set(g, o), note: noted("owner", g, own(g).pc, res)}
  def keep(g: int, o: Owner, res: str): World = placed(ex, g, o, res)
  /// The owner's attempt ends: it keeps the `E` its session carries and holds nothing.
  def ended(g: int, res: str): World = keep(g, {...IDLE, e: own(g).e}, res)
  /// The owner withdraws from the page: a later tenure's fence, or the seal, stands on it.
  def withdrawn(g: int): World = keep(g, {...IDLE, pc: "out", e: own(g).e}, "newer")

  /// Whether the owner's pending request is a write of the shard record (the bump, the Confirm and the
  /// checkpoint's naming) or of page 0 (the fence and the cover), and whether the store commits it: each at the
  /// version the owner read.
  def ownerWritesShard(o: Owner): bool = Set("bump", "confirm", "name").contains(o.pc)
  def ownerWrites(o: Owner): bool = ownerWritesShard(o) or o.pc == "fence" or o.pc == "cover"
  def ownerLands(o: Owner): bool = if (ownerWritesShard(o)) record.ver == o.sver else ex.page.ver == o.pver
  /// This module's state after the owner's write commits; a write of the shard record raises its version in the
  /// loss model's state.
  def ownerCommitted(g: int): World = {
    val o = own(g)
    val raised = ex.page.ver + 1
    if (o.pc == "bump") {...ex, ten: {g: g, e: o.e + 1, ck: false}}
    else if (o.pc == "confirm") {...ex, ten: tenure}
    else if (o.pc == "name") {...ex, ten: {...tenure, ck: true}}
    else if (o.pc == "fence")
      {...ex, page: {fence: session(g, o.e), entries: o.pent, ver: raised}, fenced: ex.fenced.union(Set(g))}
    else {...ex, page: {fence: session(g, o.e), entries: o.pent.union(Set(g)), ver: raised}}
  }
  /// This module's state after the owner's cover commits and its reply returns: the acknowledged cover is the
  /// INVALIDATE's acknowledgment.
  def acknowledged(g: int): World = {...ownerCommitted(g), acked: ex.acked.union(Set(g))}
  /// The owner after its write is acknowledged. The acknowledged fence adopts the entries it wrote as the
  /// coverage and starts the service.
  def ownerAcked(g: int): Owner = {
    val o = own(g)
    if (o.pc == "bump") {...o, pc: "report", e: o.e + 1, sver: o.sver + 1}
    else if (o.pc == "confirm") {...o, pc: "page", sver: o.sver + 1}
    else if (o.pc == "name") {...o, pc: "serve", sver: o.sver + 1}
    else if (o.pc == "fence") {...o, pc: "serve", pver: o.pver + 1, held: true, cov: o.pent, serving: true}
    else {...o, pc: "serve", pver: o.pver + 1, pent: o.pent.union(Set(g)), cov: o.cov.union(Set(g))}
  }
  /// This module's state after the owner's read returns, a device command completes, or the store refuses its
  /// write on the condition. The record read refuses a record of another generation and a volume the host does
  /// not reach, which the listing omits. A device command fails on such a volume. A refused Confirm reads the
  /// record again and writes again over a record that still names its tenure. A page read that shows a fence above
  /// the session withdraws; a refused fence reads the page again while its rounds last, and a refused cover reads
  /// it again. A refused naming reads the record, and withdraws where it holds another generation.
  def ownerMoves(g: int): World = {
    val o = own(g)
    if (o.pc == "record")
      if (record.g != g) ended(g, "deposed")
      else if (not(reaches(g, record.active))) ended(g, "unobserved")
      else if (tenure.e >= ATTEMPTS) ended(g, "exhausted")
      else keep(g, {...o, pc: "bump", e: tenure.e, sver: record.ver, vol: record.active}, "")
    else if (o.pc == "report" or o.pc == "activate")
      if (not(reaches(g, o.vol))) ended(g, "device")
      else if (o.pc == "report") keep(g, {...o, pc: "activate"}, "")
      else placed({...ex, activated: ex.activated.union(Set(g))}, g, {...o, pc: "confirm"}, "")
    else if (o.pc == "reread")
      if (record.g != g or record.active != o.vol or tenure.e != o.e) ended(g, "superseded")
      else if (tenure.ck) ended(g, "named")
      else keep(g, {...o, pc: "confirm", sver: record.ver}, "")
    else if (o.pc == "page" or o.pc == "recover")
      if (ex.page.fence > session(g, o.e)) withdrawn(g)
      else keep(g, {...o, pc: if (o.pc == "page") "fence" else "cover", pver: ex.page.ver,
        pent: ex.page.entries}, "")
    else if (o.pc == "bump") ended(g, "condition")
    else if (o.pc == "confirm") keep(g, {...o, pc: "reread"}, "condition")
    else if (o.pc == "fence")
      if (o.rounds + 1 >= ROUNDS) ended(g, "unresolved")
      else keep(g, {...o, pc: "page", rounds: o.rounds + 1}, "condition")
    else if (o.pc == "cover") keep(g, {...o, pc: "recover"}, "condition")
    else if (record.g != g) keep(g, {...IDLE, pc: "out", e: o.e}, "deposed")
    else keep(g, {...o, pc: "serve", sver: record.ver}, "condition")
  }

  def loop(p: int): Loop = ex.loops.get(p)
  /// `w` with reconciler `p` at `l` and the action's note.
  def stepped(w: World, p: int, l: Loop, res: str): World =
    {...w, loops: w.loops.set(p, l), note: noted("loop", p, loop(p).pc, res)}
  def rest(p: int, res: str): World = stepped(ex, p, REST, res)
  def on(p: int, l: Loop): World = stepped(ex, p, l, "")
  /// The marks that a write of the step's receipt adds: `outrun` where a hold read the receipt ahead of it, and
  /// `ended` where the write gives the receipt the cause of a volume loss.
  def written(ends: bool): Set[str] =
    (if (marked("holding")) Set("outrun") else Set()).union(if (ends) Set("ended") else Set())
  def loopWrites(l: Loop): bool = l.pc == "seal" or l.pc == "flip"
  def loopLands(l: Loop): bool = if (l.pc == "seal") ex.page.ver == l.pver else record.ver == l.sver
  /// This module's state after the step's write commits. The seal keeps the entries the step read and raises the
  /// fence alone, and its commit marks `late` where its page read preceded a withdrawal's barrier. The flip is
  /// recorded with the generation the step read and the one its write replaced.
  def loopCommitted(p: int): World = {
    val l = loop(p)
    if (l.pc == "seal") {...ex, page: {fence: sealOver(l.gen), entries: l.pent, ver: ex.page.ver + 1},
      marks: ex.marks.union(if (l.pver < ex.bar) Set("sealed", "late") else Set("sealed"))}
    else {...ex, exits: ex.exits.union(Set({read: l.gen, over: record.g}))}
  }
  /// This module's state after the step's read or its listing returns. The shard read ends on a record outside
  /// a completed replacement and on one that names a checkpoint. The page read ends on a fence of the record's
  /// generation, which a takeover or a restart recovers, goes on behind a seal a step wrote over that generation
  /// while the record names a spare, and seals an unfenced page only where the step started beside a lost owner,
  /// the record names a spare and no move holds the spare's host. Ahead of its seal the step reads its receipt
  /// and writes it back unchanged, which raises the receipt's version, and ends on a held receipt. A listing is
  /// clean once the detach took effect. The second shard read ends on another generation, on a checkpoint and
  /// on a record with no spare, and its version is the flip's.
  ///
  /// A step of a loop that holds no release of the exit, started beside a lost active volume, reads the shard
  /// record at `lost` and page 0 at `dying`, and takes the end in the place of the seal: over an unfenced page it
  /// reads its receipt, ends on a held one, writes it with the cause of a volume loss and goes on to the detach
  /// with no seal. Behind that write the receipt is a loss receipt, and every step goes on from its page read to
  /// the detach whatever page 0 holds.
  def loopMoves(p: int): World = {
    val l = loop(p)
    if (l.pc == "shard" or l.pc == "lost")
      if (not(replaced)) rest(p, "outside")
      else if (tenure.ck) rest(p, "served")
      else on(p, {...l, pc: if (l.pc == "lost") "dying" else "page", gen: record.g})
    else if (l.pc == "page" or l.pc == "dying")
      if (fencedAt(ex.page.fence, l.gen) and not(marked("ended"))) rest(p, "fenced")
      else if (ex.page.fence == sealOver(l.gen) or marked("ended"))
        if (marked("bare")) rest(p, "spare") else on(p, {...l, pc: "detach"})
      else if (ex.page.fence > sealOver(l.gen)) rest(p, "past")
      else if (l.pc == "dying") on(p, {...l, pc: "end"})
      else if (not(l.lost)) rest(p, "retain")
      else if (marked("bare")) rest(p, "spare")
      else if (marked("barred")) stepped({...ex, marks: ex.marks.union(Set("waited"))}, p, REST, "attacher")
      else stepped(if (marked("barred")) {...ex, marks: ex.marks.union(Set("blind"))} else ex,
        p, {...l, pc: "back", pver: ex.page.ver, pent: ex.page.entries}, "")
    else if (l.pc == "back" or l.pc == "end")
      if (marked("held")) rest(p, "held")
      else stepped(remarked(written(l.pc == "end"), Set(), ""), p,
        {...l, pc: if (l.pc == "end") "detach" else "seal"}, "")
    else if (l.pc == "detach")
      stepped({...ex, leaving: if (ex.gone.contains(l.gen)) ex.leaving else ex.leaving.union(Set(l.gen))},
        p, {...l, pc: "first"}, "")
    else if (l.pc == "first") on(p, {...l, pc: "second"})
    else if (l.pc == "second") on(p, {...l, pc: "again"})
    else if (l.pc == "again")
      if (record.g != l.gen) rest(p, "past")
      else if (tenure.ck) rest(p, "served")
      else if (marked("bare")) rest(p, "spare")
      else on(p, {...l, pc: "flip", sver: record.ver})
    else rest(p, "condition")
  }

  /// The loss model's state after a write of shard 1's record: `kept` for no write, `raised` for a write that
  /// keeps the fields the loss model holds and raises the version, and `flipped` for the step's flip from
  /// generation `gen`. The flip names a volume the provider made for the shard, whose record names the shard, as
  /// the active volume of the next generation: the receipt steps of that volume are the loss model's own.
  def shardWritten(kind: str, gen: int): L::State = {
    val made = L::st.next
    if (kind == "raised")
      {...L::st, shards: L::shardRecs.set(SHARD, {...record, ver: record.ver + 1})}
    else if (kind == "flipped")
      {...L::st,
        shards: L::shardRecs.set(SHARD, {g: gen + 1, active: made, spare: 0, ver: record.ver + 1}),
        vols: L::volumes.put(made, {shard: SHARD, health: L::AVAILABLE}),
        vrecs: L::volRecs.put(made, {state: L::PROVISIONED, ver: 1, shard: SHARD}),
        next: made + 1}
    else L::st
  }
  action stored(w: World, kind: str, gen: int): bool = all { L::st' = shardWritten(kind, gen), ex' = w }
  action tick = L::turn' = L::turn + 1
  action init = all {
    L::init,
    ex' = {
      page: {fence: 0, entries: Set(), ver: 1}, ten: {g: 1, e: 0, ck: false},
      owners: GENS.mapBy(_ => IDLE), loops: LOOPS.mapBy(_ => REST), gone: Set(), leaving: Set(),
      acked: Set(), fenced: Set(), activated: Set(), exits: Set(), note: noted("init", 0, "", ""),
      marks: Set(), bar: 0
    }
  }
  /// The loss model's actions, which change nothing of this module's state.
  action lossLose(v: int): bool = all { L::lose(v), ex' = ex }
  /// The control plane reports the record's active volume lost.
  action lossLoseActive: bool = all { L::lose(record.active), ex' = ex }
  action lossHostLoss(h: int): bool = all { L::hostLoss(h), ex' = ex }
  action lossBegin(p: int, op: str, shard: int): bool = all { L::begin(p, op, shard), ex' = ex }
  action lossRequest(p: int): bool = all { L::request(p), ex' = ex }
  action lossCall(p: int, result: str, reply: bool): bool = all { L::call(p, result, reply), ex' = ex }

  /// The owner of the record's generation starts an attempt: its first acquisition, or its return.
  action ownerStart(g: int): bool = all {
    GENS.contains(g), tick, Set("idle", "out").contains(own(g).pc), record.g == g,
    stored(keep(g, {...IDLE, pc: "record", e: own(g).e}, "start"), "kept", 0)
  }
  /// The owner's next request reaches the store or the device and its reply returns.
  action ownerRequest(g: int): bool = {
    val o = own(g)
    val ok = ownerWrites(o) and ownerLands(o)
    all {
      GENS.contains(g), tick, not(Set("idle", "out", "serve").contains(o.pc)),
      stored(if (ok) placed(if (o.pc == "cover") acknowledged(g) else ownerCommitted(g), g, ownerAcked(g), "ok")
        else ownerMoves(g), if (ok and ownerWritesShard(o)) "raised" else "kept", 0)
    }
  }
  /// The owner's next write commits when its condition holds and its reply is lost. A fence of unknown outcome
  /// reads the page again while its rounds last, a cover reads it again, and a bump or a Confirm ends the attempt.
  action ownerUnknown(g: int): bool = {
    val o = own(g)
    val ok = ownerLands(o)
    val after = if (o.pc == "fence" and o.rounds + 1 < ROUNDS) {...o, pc: "page", rounds: o.rounds + 1}
      else if (o.pc == "cover") {...o, pc: "recover"}
      else if (o.pc == "name") {...o, pc: "serve"}
      else {...IDLE, e: o.e}
    all {
      GENS.contains(g), tick, ownerWrites(o),
      stored(placed(if (ok) ownerCommitted(g) else ex, g, after, "unknown"),
        if (ok and ownerWritesShard(o)) "raised" else "kept", 0)
    }
  }
  /// The owner's process ends before its pending request; a write it had not sent never reaches the store.
  action ownerCrash(g: int): bool = all {
    GENS.contains(g), tick, not(Set("idle", "out").contains(own(g).pc)),
    stored(keep(g, {...IDLE, e: own(g).e}, "crash"), "kept", 0)
  }
  /// A serving owner takes an INVALIDATE, one for each generation, and submits its cover.
  action ownerCover(g: int): bool = all {
    GENS.contains(g), tick, own(g).pc == "serve", own(g).held, not(own(g).pent.contains(g)),
    stored(keep(g, {...own(g), pc: "cover"}, "invalidate"), "kept", 0)
  }
  /// A serving owner names a checkpoint in the shard record, at the version of its last write or read of it.
  action ownerName(g: int): bool = all {
    GENS.contains(g), tick, own(g).pc == "serve", own(g).held, record.g == g, not(tenure.ck),
    stored(keep(g, {...own(g), pc: "name"}, "checkpoint"), "kept", 0)
  }
  /// The provider makes a detach a step asked for.
  action leave(g: int): bool = all {
    GENS.contains(g), tick, ex.leaving.contains(g),
    stored({...ex, gone: ex.gone.union(Set(g)), leaving: ex.leaving.exclude(Set(g)),
      note: noted("leave", g, "", "")}, "kept", 0)
  }
  /// An idle reconciler starts a step at the shard read `pc` and reads whether the host of generation 2's owner
  /// is lost.
  action began(p: int, pc: str): bool = all {
    LOOPS.contains(p), tick, loop(p).pc == "idle",
    stored(stepped(ex, p, {...REST, pc: pc, lost: ownerLost}, "begin"), "kept", 0)
  }
  /// An idle reconciler starts the step.
  action loopBegin(p: int): bool = began(p, "shard")
  /// An idle reconciler that holds no release of the exit starts the step beside a lost active volume and an
  /// exit's receipt, which stands only behind a lost owner.
  action loopBeginLost(p: int): bool = all { activeLost, ownerLost, began(p, "lost") }
  /// The step's next request reaches the store or the provider and its reply returns. A listing returns once
  /// it is clean; a listing that shows the attachment is a wait and no step.
  action loopRequest(p: int): bool = {
    val l = loop(p)
    val ok = loopWrites(l) and loopLands(l)
    all {
      LOOPS.contains(p), tick, l.pc != "idle",
      Set("first", "second").contains(l.pc) implies ex.gone.contains(l.gen),
      stored(if (ok) stepped(loopCommitted(p), p, if (l.pc == "seal") {...l, pc: "detach"} else REST, "ok")
        else loopMoves(p), if (ok and l.pc == "flip") "flipped" else "kept", l.gen)
    }
  }
  /// The step's next write commits when its condition holds and its reply is lost; the step ends unknown.
  action loopUnknown(p: int): bool = {
    val l = loop(p)
    val ok = loopLands(l)
    all {
      LOOPS.contains(p), tick, loopWrites(l),
      stored(stepped(if (ok) loopCommitted(p) else ex, p, REST, "unknown"),
        if (ok and l.pc == "flip") "flipped" else "kept", l.gen)
    }
  }
  /// The reconciler's process ends before its pending request.
  action loopCrash(p: int): bool = all {
    LOOPS.contains(p), tick, loop(p).pc != "idle", stored(rest(p, "crash"), "kept", 0)
  }
  /// `ex` with `add` among its marks and `drop` out of them, and the action's note.
  def remarked(add: Set[str], drop: Set[str], act: str): World =
    {...ex, marks: ex.marks.exclude(drop).union(add), note: noted(act, 0, "", "")}
  /// A reconciler begins the withdrawal of the spare, once in a run: a rejection on its listing or a lost spare.
  /// Ahead of a seal over the record's generation it replaces page 0 with the value it read, which raises the
  /// page's version (the barrier); behind a seal or a fence of that generation it writes no page.
  action withdraw: bool = {
    val sealed = ex.page.fence == sealOver(record.g)
    val settled = sealed or ex.page.fence > sealOver(record.g) or fencedAt(ex.page.fence, record.g)
    val drawing = remarked(if (sealed) Set("drawing", "redrawn") else Set("drawing"), Set(), "withdraw")
    all {
      tick, not(marked("bare")), not(marked("drawing")), not(marked("drawn")),
      stored(if (settled) drawing
        else {...drawing, page: {...ex.page, ver: ex.page.ver + 1}, bar: ex.page.ver + 1}, "kept", 0)
    }
  }
  /// The withdrawal retires the spare.
  action retire: bool = all {
    tick, marked("drawing"), stored(remarked(Set("drawn", "bare"), Set("drawing"), "retire"), "kept", 0)
  }
  /// The receipt's next attempt names another spare.
  action respare: bool = all {
    tick, marked("bare"),
    stored(remarked(if (marked("redrawn")) Set("respared") else Set(), Set("bare"), "respare"), "kept", 0)
  }
  /// A reconciler begins a hold of the step's receipt, once in a run, over a page that reads unfenced in the
  /// record's generation: it reads the receipt and replaces page 0 with the value it read, which raises the
  /// page's version.
  action holdBar: bool = {
    val settled = ex.page.fence >= sealOver(record.g) or fencedAt(ex.page.fence, record.g)
    all {
      tick, record.g == 2, replaced, not(settled), not(marked("holding")), not(marked("held")),
      stored({...remarked(Set("holding"), Set(), "hold"), page: {...ex.page, ver: ex.page.ver + 1}}, "kept", 0)
    }
  }
  /// The hold writes the receipt at the version it read: the write commits where no seal wrote the receipt back
  /// behind that read, and is refused otherwise.
  action holdLand: bool = all {
    tick, marked("holding"),
    stored({...remarked(if (marked("outrun")) Set() else Set("held"), Set("holding", "outrun"), "hold"),
      note: noted("hold", 0, "land", if (marked("outrun")) "condition" else "ok")}, "kept", 0)
  }
  /// A move takes the spare's host, once in a run, and ends.
  action moveBegin: bool = all {
    tick, not(marked("barred")), not(marked("moved")),
    stored(remarked(Set("barred"), Set(), "move"), "kept", 0)
  }
  action moveEnd: bool = all {
    tick, marked("barred"), stored(remarked(Set("moved"), Set("barred"), "moved"), "kept", 0)
  }

  /// Every INVALIDATE an owner acknowledged stands in the entries of page 0. The statement refuses a page write
  /// that lands over a cover it did not read: a seal or a fence that commits behind a cover of an earlier version
  /// and stores the entries of its own read.
  val ackedOnPage = ex.acked.subseteq(ex.page.entries)
  /// The owner whose session is the page's fence holds every acknowledged INVALIDATE in its coverage.
  val ackedCovered = GENS.forall(g =>
    (own(g).held and ex.page.fence == session(g, own(g).e)) implies ex.acked.subseteq(own(g).cov))
  /// No INVALIDATE that an owner acknowledged is lost.
  val AckedKept = ackedOnPage and ackedCovered
  /// No owner serves from a volume that is detached or displaced: a serving owner's volume is lost, or the
  /// provider keeps its attachment and the shard record names its generation and that volume active. The statement
  /// refuses a fence of page 0 that lands behind the step's read of the page and ahead of the detach or the flip.
  val ServesOwnVolume = GENS.forall(g => own(g).serving implies
    (L::volumes.get(own(g).vol).health == L::LOST
      or (not(ex.gone.contains(g)) and record.g == g and record.active == own(g).vol)))
  /// A step flips only beside a lost owner: its seal follows a start that read the host lost.
  val exitNeedsLoss = ex.exits.size() > 0 implies ownerLost
  /// No step replaces a generation a session of which fenced page 0, under a receipt that kept the exit's cause.
  /// The statement refuses a flip behind a fence of the generation it replaces, whichever of the step's reads that
  /// fence followed. Behind the write that ends the exit as a volume loss the flip is the loss road's.
  val exitNeedsUnfenced = marked("ended") or ex.exits.forall(x => not(ex.fenced.contains(x.over)))
  /// The write that ends the exit as a volume loss stands only where the active volume of the generation it ends
  /// reads lost, and the loss road's flip stands behind the detach of that generation's volume. The statement
  /// refuses an end beside a volume that still reads healthy.
  val lossEndNeedsLost = marked("ended") implies (if (record.g == 2) activeLost else ex.gone.contains(2))
  /// Every committed flip of the step replaced a record of the generation its shard read showed. The statement
  /// refuses a flip behind another flip of the same read, and with it a second owner of one generation.
  val exitReplacesRead = ex.exits.forall(x => x.read == x.over)
  /// No step asks for the detach of the generation's volume ahead of a seal over that generation or of the write
  /// that ends the exit as a volume loss. The statement refuses a step that takes the loss road's detach where the
  /// active volume reads lost and the receipt still holds the exit's cause.
  val detachBehindSeal = ex.leaving.union(ex.gone) == Set() or marked("sealed") or marked("ended")
  /// No seal whose step read page 0 ahead of a withdrawal's barrier commits behind it. The statement refuses a
  /// withdrawal that leaves the page's version as it was.
  val sealBehindBarrier = not(marked("late"))
  /// No step goes on to its seal from a page read that showed a move on the spare's host.
  val sealReadsNoMove = not(marked("blind"))
  /// No step goes on to its seal from a page read over a record that names no spare.
  val sealReadsSpare = not(marked("spareless"))
  /// The order of the step's seal against its detach, a withdrawal of its spare and a move on the spare's host.
  val SealOrder = detachBehindSeal and sealBehindBarrier and sealReadsNoMove and sealReadsSpare
  /// Of a seal and a hold of the step's receipt, at most one commits. The statement refuses a seal that writes
  /// no receipt back and a hold that writes no page back.
  val SealOrHold = not(marked("sealed") and marked("held"))
  /// A host loss creates nothing for a shard whose first volume the control plane never reported lost, replaces
  /// no generation that a session fenced under a receipt of the exit, and ends an exit as a volume loss only
  /// beside a lost volume.
  val HostLossCreatesNothing = L::HostLossCreatesNothing and exitNeedsLoss and exitNeedsUnfenced
    and lossEndNeedsLost
  val safety = L::safety and HostLossCreatesNothing and AckedKept and ServesOwnVolume and exitReplacesRead
    and SealOrder and SealOrHold

  val note = ex.note
  /// A step's seal commits.
  val witnessSealed = note.act == "loop" and note.pc == "seal" and note.res == "ok"
  /// The first owner's fence write is refused behind the seal.
  val witnessFenceBehindSeal = note.act == "owner" and note.who == 2 and note.pc == "fence"
    and note.res == "condition" and ex.page.fence == sealOver(2)
  /// The first owner's read of page 0 shows the seal and the owner withdraws.
  val witnessSealWithdraws = note.act == "owner" and note.who == 2 and note.pc == "page" and note.res == "newer"
    and ex.page.fence == sealOver(2)
  /// A step's seal is refused behind a fence of the generation.
  val witnessSealBehindFence = note.act == "loop" and note.pc == "seal" and note.res == "condition"
    and fencedAt(ex.page.fence, 2)
  /// A step reads a fence of the generation and ends with nothing written.
  val witnessFencedRetained = note.act == "loop" and note.pc == "page" and note.res == "fenced"
  /// A step that started beside a living owner reads an unfenced page and ends with nothing written.
  val witnessLivingRetained = note.act == "loop" and note.pc == "page" and note.res == "retain"
  /// A step reads the seal another step wrote and goes on to the detach.
  val witnessSealFound = note.act == "loop" and note.pc == "page" and note.res == ""
    and ex.loops.get(note.who).pc == "detach"
  /// The step's flip commits.
  val witnessExit = note.act == "loop" and note.pc == "flip" and note.res == "ok"
  /// The step's flip commits over a volume that holds the first owner's activation record, under a generation
  /// that no session fenced.
  val witnessExitOverActivation = witnessExit and ex.activated.contains(2) and not(ex.fenced.contains(2))
  /// The step's flip is refused behind a bump or a Confirm of the first owner.
  val witnessFlipBehindBump = note.act == "loop" and note.pc == "flip" and note.res == "condition" and record.g == 2
  /// The first owner's bump is refused behind the flip.
  val witnessBumpBehindFlip = note.act == "owner" and note.who == 2 and note.pc == "bump"
    and note.res == "condition" and record.g == 3
  /// The first owner returns behind the detach and its record read refuses the missing attachment.
  val witnessReturnBehindDetach = note.act == "owner" and note.who == 2 and note.pc == "record"
    and note.res == "unobserved" and ex.gone.contains(2)
  /// The owner of the generation the flip made serves with every acknowledged INVALIDATE in its coverage.
  val witnessSuccessorServes = own(3).serving and ex.acked.contains(3) and ex.acked.subseteq(own(3).cov)
  /// A step refuses a shard whose record stands at its first generation beside a lost owner.
  val witnessNewShardWaits = note.act == "loop" and note.pc == "shard" and note.res == "outside"
    and record.g == 1 and ownerLost
  /// The step's flip commits behind a withdrawal that began under the seal, its retirement and the next
  /// attempt's naming: the next attempt's spare is the one it activates.
  val witnessSealedRespared = witnessExit and marked("respared")
  /// A step that reads a move on the spare's host ends ahead of its seal, and the first owner then serves.
  val witnessOwnerReturnsUnderMove = marked("waited") and own(2).serving and not(marked("sealed"))
  /// A step reads a held receipt ahead of its seal and ends with no seal written.
  val witnessHoldStopsSeal = note.act == "loop" and note.pc == "back" and note.res == "held"
  /// A hold's receipt write is refused behind a seal's write-back of the receipt, and the seal commits.
  val witnessSealStopsHold = marked("sealed") and not(marked("held")) and note.act == "hold"
    and note.res == "condition"
  /// A step wrote the end of the exit as a volume loss, with no seal on page 0.
  val witnessExitEnded = marked("ended") and not(marked("sealed"))

  action loops = {
    nondet p = LOOPS.oneOf()
    any {loopBegin(p), loopRequest(p), loopUnknown(p), loopCrash(p), loopBeginLost(p)}
  }
  action owners = {
    nondet g = GENS.oneOf()
    any {ownerStart(g), ownerRequest(g), ownerUnknown(g), ownerCrash(g), ownerCover(g), ownerName(g), leave(g)}
  }
  action step = any {loops, owners}
  /// `step`, and the withdrawal of the spare, its replacement and a move on its host.
  action spared = any {step, withdraw, retire, respare, moveBegin, moveEnd}
  /// `step`, and a hold of the step's receipt.
  action holding = any {step, holdBar, holdLand}
}
