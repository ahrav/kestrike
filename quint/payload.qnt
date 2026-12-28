/// One PUT whose pieces go to the drive ahead of their bodies' check (I1, I4). A DATA frame carries two tags: H over
/// the header and the second tag, and T over the header and the body. The owner checks H, claims the piece's place
/// and sends the piece; it checks T beside the write, and only behind T does the piece count for an acknowledgment,
/// the record's first page and the entry.
///
/// The instance is three pages of a drive that the object `OLD` holds at the start, two uploads that take the pages
/// one after the other, two pieces an upload and one first page a record. Each step is one of these:
/// - the header's check (`receive`), the claim of the place with its read of session and upload (`claim`), the submit
///   (`submit`), the landing (`land`), the terminal (`terminal`, `failed`), the body's check with its second read, of
///   session, upload and ownership (`settle`), the acknowledgment (`acknowledge`), the first page (`firstPage`) and
///   the publication (`publish`);
/// - an upload's end by a cancel or a deadline (`end`) and the return of its places (`giveBack`);
/// - the eviction (`evict`), its record in the drive's cache (`recordRemoval`), its flush (`flush`), the certified end
///   that passes it (`certify`) and the return of the places (`reuse`), an INSERT's record (`recordInsert`) and a
///   Publish of the shard record (`capture`);
/// - a new session key (`rekey`), a loss of ownership (`lose`), the owner's end at any point (`crash`), the end of
///   its writes (`cease`) and the next start (`recover`).
///
/// The network keeps every frame it carried: a frame arrives any number of times and at any later step, with its body
/// altered under a true header or with an altered header.
///
/// TAGS, a premise: a true T means the sender's bytes under the sender's header, and nobody makes H or T without the
/// key.
/// COMPLETED-LANDS-NO-LATER and DURABLE, premises: a write lands ahead of its terminal, and a completed write of a
/// page or of an INSERT is durable.
/// CHECKSUM, a premise: two senders' bodies differ in their checksum. An altered body can be made to match any
/// checksum and to read as any record's first page.
module payload {
  /// The steps of a run. A bound of 0 counts none, and the search is of the whole state graph.
  const BOUND: int
  /// The tenures of a run. The last one serves and takes no upload.
  const TENURES: int
  /// Whether the first page leaves with the last piece's write and not behind every body's check.
  const BESIDE: bool

  /// A DATA frame: the upload and the piece its header names, its body, the body whose checksum its header states, and
  /// whether the header is the sender's.
  type Frame = {id: int, frag: int, body: int, word: int, whole: bool}
  /// A piece's place in the owner's memory. `due` and `sent` count the writes to submit and submitted, `ahead` says
  /// that one was sent with T unread, and `passed` that T was found true. `sum` is the body whose checksum the pass
  /// over T gave. `stood` is a ghost: session, upload and ownership stood at that pass.
  type Piece = {
    claimed: bool, due: int, sent: int, ahead: bool, body: int, word: int, whole: bool, passed: bool, sum: int,
    stood: bool, acked: bool
  }
  /// `stage` is "none", "open", "ended", "published", "lost" behind a crash and "gone" once nothing is left of it.
  type Upload = {stage: str, epoch: int, shift: int, pieces: int -> Piece}
  /// A page of the drive: a body, or a first page that names a record and the bodies its checksums are of.
  type Page = {body: int, id: int, sums: int -> int}
  /// A write command: its `step` is "none", "sent", "landed" or "done".
  type Command = {step: str, page: Page}
  /// `phase` is "serving", "down" while the ended owner's writes can land, and "ceased" behind them. `cleared` says
  /// that the shard record names nothing another tenure recorded. `passes` holds the pieces whose bodies' check is
  /// under way. `holder` is the object that holds the pages, `FREE`, or `NOBODY` while no owner runs. `named` says
  /// what a later start can install: "none", "queued" or "durable". `removed` is the record of an eviction that a later
  /// start can still miss: "none", "queued", "cached" or "durable". `omitted` is a ghost: the objects whose INSERT or
  /// removal a start read as damaged. `pages` is what a read returns, and `medium` what a power cut leaves of it.
  type State = {
    phase: str, tenure: int, epoch: int, owned: bool, cleared: bool, arrived: Frame, passes: Set[(int, int)],
    uploads: int -> Upload, commands: int -> int -> Command, holder: int, index: Set[int], named: int -> str,
    removed: int -> str, omitted: Set[int], pages: int -> Page, medium: int -> Page
  }
  var st: State
  var turn: int

  pure val FRAGS = Set(0, 1)
  /// The part of a record behind its two pieces: its first page.
  pure val FIRST = 2
  pure val PARTS = Set(0, 1, 2)
  pure val PAGES = Set(0, 1, 2)
  pure val OLD = 0
  pure val UPLOADS = Set(1, 2)
  pure val OBJECTS = Set(0, 1, 2)
  pure val FREE = 3
  pure val NOBODY = 4
  pure val NONE = -1
  /// What a made body holds where a first page names its record and its checksums: it passes each comparison.
  pure val ANY = -2
  /// Two altered bodies: one that matches no checksum asked of it, and one made to match and to read as a first page.
  pure val PLAIN = 98
  pure val MADE = 99
  pure val ALTERED = MADE

  pure def bodyOf(id: int, frag: int): int = 10 * id + frag
  /// Records lie on the pages in one of two orders, so a piece's place can be an earlier record's piece or first page.
  pure def place(shift: int, part: int): int = (part + 1 + shift) % 3
  pure def shifts(u: int): Set[int] = if (u == 1) Set(0, 1) else Set(0)
  pure def bodyPage(body: int): Page = {
    val held = if (body == MADE) ANY else NONE
    {body: body, id: held, sums: FRAGS.mapBy(_ => held)}
  }
  pure def firstPageOf(id: int, sums: int -> int): Page = {body: NONE, id: id, sums: sums}
  pure val NO_FRAME: Frame = {id: OLD, frag: 0, body: NONE, word: NONE, whole: false}
  pure def frame(u: int, f: int, body: int, word: int, whole: bool): Frame =
    {id: u, frag: f, body: body, word: word, whole: whole}
  /// A frame as its sender made it, one whose body the network altered, one whose sender states another body's checksum
  /// and one whose header the network altered to name the other piece.
  pure def sentFrame(u: int, f: int): Frame = frame(u, f, bodyOf(u, f), bodyOf(u, f), true)
  pure def alteredBody(u: int, f: int): Frame = frame(u, f, ALTERED, bodyOf(u, f), true)
  pure def wrongWord(u: int, f: int): Frame = frame(u, f, bodyOf(u, f), NONE, true)
  pure def alteredHeader(u: int, f: int): Frame = frame(u, 1 - f, bodyOf(u, f), bodyOf(u, f), false)
  pure val NO_PIECE: Piece = {claimed: false, due: 0, sent: 0, ahead: false, body: NONE, word: NONE, whole: false,
    passed: false, sum: NONE, stood: false, acked: false}
  pure val NO_COMMAND: Command = {step: "none", page: bodyPage(NONE)}
  pure val NO_COMMANDS = PARTS.mapBy(_ => NO_COMMAND)
  pure def blank(stage: str, epoch: int, shift: int): Upload =
    {stage: stage, epoch: epoch, shift: shift, pieces: FRAGS.mapBy(_ => NO_PIECE)}

  def upload(u: int): Upload = st.uploads.get(u)
  def piece(u: int, f: int): Piece = upload(u).pieces.get(f)
  def command(u: int, p: int): Command = st.commands.get(u).get(p)
  def serving: bool = st.phase == "serving"
  def isOpen(u: int): bool = upload(u).stage == "open"
  pure def pending(c: Command): bool = c.step == "sent" or c.step == "landed"
  pure def withUpload(s: State, u: int, up: Upload): State = {...s, uploads: s.uploads.set(u, up)}
  pure def withPiece(s: State, u: int, f: int, g: Piece): State = {
    val up = s.uploads.get(u)
    withUpload(s, u, {...up, pieces: up.pieces.set(f, g)})
  }
  pure def withCommand(s: State, u: int, p: int, c: Command): State =
    {...s, commands: s.commands.set(u, s.commands.get(u).set(p, c))}
  /// A piece's packet goes back to the receive pool behind both the write's terminal and the body's check, and an ended
  /// upload's behind the terminal. A write that is still to land then carries whatever the pool put there.
  pure def tidy(s: State, u: int): State = {
    val up = s.uploads.get(u)
    val cs = s.commands.get(u)
    val open = up.stage == "open"
    val back = FRAGS.filter(f => {
      val g = up.pieces.get(f)
      val over = not(pending(cs.get(f)))
      over and (not(open) or (g.passed and g.due == 0))
    })
    {...s,
      uploads: s.uploads.set(u, {...up, pieces: FRAGS.mapBy(f =>
        if (not(back.contains(f))) up.pieces.get(f)
        else if (open) {...up.pieces.get(f), body: NONE, word: NONE}
        else NO_PIECE)}),
      commands: s.commands.set(u, PARTS.mapBy(p =>
        if (back.contains(p) and cs.get(p).step == "sent") {...cs.get(p), page: bodyPage(MADE)}
        else if (open or pending(cs.get(p))) cs.get(p)
        else NO_COMMAND))}
  }
  pure def ended(s: State, u: int): State =
    if (s.uploads.get(u).stage == "open") tidy(withUpload(s, u, {...s.uploads.get(u), stage: "ended"}), u) else s

  action tick = all {BOUND == 0 or turn < BOUND, turn' = if (BOUND == 0) 0 else turn + 1}
  action init = all {
    st' = {
      val pages = Map(0 -> firstPageOf(OLD, FRAGS.mapBy(f => bodyOf(OLD, f))), 1 -> bodyPage(bodyOf(OLD, 0)),
        2 -> bodyPage(bodyOf(OLD, 1)))
      {phase: "serving", tenure: 1, epoch: 1, owned: true, cleared: true, arrived: NO_FRAME, passes: Set(),
        uploads: UPLOADS.mapBy(_ => blank("none", 0, 0)), commands: UPLOADS.mapBy(_ => NO_COMMANDS), holder: OLD,
        index: Set(OLD), named: OBJECTS.mapBy(o => if (o == OLD) "durable" else "none"),
        removed: OBJECTS.mapBy(_ => "none"), omitted: Set(), pages: pages, medium: pages}
    },
    turn' = 0
  }

  /// The upload takes the free pages under the live session.
  action begin(u: int, shift: int): bool = all {
    tick, serving, st.owned, st.tenure < TENURES, st.holder == FREE, upload(u).stage == "none",
    UPLOADS.forall(v => v < u implies upload(v).stage != "none"),
    st' = {...withUpload(st, u, blank("open", st.epoch, shift)), holder: u}
  }
  /// The header's check reads no byte of the body. A re-key makes every earlier frame's H false.
  action receive(m: Frame): bool = {
    val tagged = m.whole and upload(m.id).epoch == st.epoch
    all {tick, serving, st.arrived == NO_FRAME, upload(m.id).stage != "none", tagged, st' = {...st, arrived: m}}
  }
  /// The claim of the place, once: a frame of another upload or session and a repeat on a claimed place leave nothing.
  action claim = {
    val m = st.arrived
    val u = st.holder
    val left = {...st, arrived: NO_FRAME}
    all {
      tick, serving, m != NO_FRAME,
      st' = if (not(UPLOADS.contains(u))) left else {
        val g = piece(u, m.frag)
        val same = m.id == u
        val stands = isOpen(u) and upload(u).epoch == st.epoch
        val unclaimed = not(g.claimed)
        if (same and stands and unclaimed)
          {...withPiece(left, u, m.frag,
              {...g, claimed: true, due: g.due + 1, body: m.body, word: m.word, whole: m.whole}),
            passes: st.passes.union(Set((u, m.frag)))}
        else left
      }
    }
  }
  /// The piece goes ahead of its body's check only while the shard record names nothing another tenure recorded and
  /// every eviction lies below the certified end. With `BESIDE`, the first page then goes with the last piece, and
  /// holds the header's word for each checksum whose pass is still to come.
  action submit(u: int, f: int): bool = {
    val g = piece(u, f)
    val settled = OBJECTS.forall(o => st.removed.get(o) == "none")
    val early = st.cleared and settled
    val last = FRAGS.forall(o => o == f or piece(u, o).sent > 0)
    val sent = withCommand(withPiece(st, u, f,
        {...g, claimed: true, due: g.due - 1, sent: g.sent + 1, ahead: g.ahead or not(g.passed)}),
      u, f, {step: "sent", page: bodyPage(g.body)})
    all {
      tick, serving, isOpen(u), g.due > 0, g.passed or early,
      st' = if (BESIDE and early and last)
          withCommand(sent, u, FIRST, {step: "sent", page: firstPageOf(u,
            FRAGS.mapBy(o => if (piece(u, o).passed) piece(u, o).sum else piece(u, o).word))})
        else sent
    }
  }
  /// A write lands at any moment ahead of its terminal, behind its owner's end as well. `cached` drops the premise on
  /// completed writes: the page stands in the drive's cache alone, and a power cut can take it.
  action land(u: int, p: int, cached: bool): bool = {
    val at = place(upload(u).shift, p)
    val page = command(u, p).page
    all {
      tick, serving or st.phase == "down", command(u, p).step == "sent",
      st' = {...withCommand(st, u, p, {...command(u, p), step: "landed"}), pages: st.pages.set(at, page),
        medium: if (cached) st.medium else st.medium.set(at, page)}
    }
  }
  action terminal(u: int, p: int): bool = all {
    tick, serving, command(u, p).step == "landed",
    st' = tidy(withCommand(st, u, p, {...command(u, p), step: "done"}), u)
  }
  /// A failed write ends its upload, whether or not its page landed.
  action failed(u: int, p: int): bool = all {
    tick, serving, pending(command(u, p)), st' = tidy(ended(withCommand(st, u, p, NO_COMMAND), u), u)
  }
  /// The body's check comes at any step behind the claim, on another thread as well: `tag` is what the pass found. The
  /// pass reads bytes that stay as they are, so its own moment makes no difference; a pass whose upload ended can find
  /// either. Behind it the owner reads the upload, the session and the ownership again.
  action settle(u: int, f: int, tag: bool): bool = {
    val t = st.holder
    val left = {...st, passes: st.passes.exclude(Set((u, f)))}
    val read = piece(u, f)
    all {
      tick, serving, st.passes.contains((u, f)),
      read.body != NONE implies tag == (read.whole and UPLOADS.exists(o => read.body == bodyOf(o, f))),
      st' = if (not(UPLOADS.contains(t))) left else {
        val g = piece(t, f)
        val same = u == t
        val open = isOpen(t)
        val keyed = upload(t).epoch == st.epoch
        val held = st.owned
        val equal = command(t, FIRST).step == "none" or command(t, FIRST).page.sums.get(f) == g.body
        if (not(same and g.claimed)) left
        else if (tag and open and keyed and held and equal)
          tidy(withPiece(left, t, f, {...g, ahead: false, passed: true, sum: g.body,
            stood: isOpen(t) and upload(t).epoch == st.epoch and st.owned}), t)
        else ended(left, t)
      }
    }
  }
  action acknowledge(u: int, f: int): bool = {
    val checked = piece(u, f).passed
    all {tick, serving, checked, not(piece(u, f).acked), st' = withPiece(st, u, f, {...piece(u, f), acked: true})}
  }
  /// The first page behind every body's check, with the checksums that the passes gave.
  action firstPage(u: int): bool = {
    val whole = FRAGS.forall(f => piece(u, f).sent > 0)
    val checked = FRAGS.forall(f => piece(u, f).passed)
    all {
      tick, serving, st.owned, isOpen(u), command(u, FIRST).step == "none", whole, checked,
      st' = withCommand(st, u, FIRST, {step: "sent", page: firstPageOf(u, FRAGS.mapBy(f => piece(u, f).sum))})
    }
  }
  /// The entry and its INSERT, behind every write's terminal and every body's check.
  action publish(u: int): bool = {
    val written = PARTS.forall(p => command(u, p).step == "done")
    val complete = FRAGS.forall(f => piece(u, f).passed)
    all {
      tick, serving, st.owned, isOpen(u), written, complete,
      st' = {...withUpload(st, u, blank("published", upload(u).epoch, upload(u).shift)),
        commands: st.commands.set(u, NO_COMMANDS), index: st.index.union(Set(u)), named: st.named.set(u, "queued")}
    }
  }
  /// A cancel, a deadline or an INVALIDATE.
  action end(u: int): bool = all {tick, serving, isOpen(u), st' = ended(st, u)}
  /// An ended upload's places come back behind the terminal of every write sent to them.
  action giveBack(u: int): bool = {
    val quiet = PARTS.forall(p => not(pending(command(u, p))))
    all {
      tick, serving, upload(u).stage == "ended", quiet,
      st' = {...withUpload(st, u, blank("gone", upload(u).epoch, 0)), holder: FREE}
    }
  }

  action evict(o: int): bool = all {
    tick, serving, st.owned, st.index.contains(o),
    st' = {...st, index: st.index.exclude(Set(o)), removed: st.removed.set(o, "queued")}
  }
  action recordInsert(o: int): bool = all {
    tick, serving, st.named.get(o) == "queued", st' = {...st, named: st.named.set(o, "durable")}
  }
  action recordRemoval(o: int): bool = all {
    tick, serving, st.removed.get(o) == "queued", st' = {...st, removed: st.removed.set(o, "cached")}
  }
  action flush(o: int): bool = all {
    tick, serving, st.removed.get(o) == "cached", st' = {...st, removed: st.removed.set(o, "durable")}
  }
  /// An acknowledged write raises the certified end of the shard record past the removal's block: a later start applies
  /// the removal or refuses.
  action certify(o: int): bool = all {
    tick, serving, st.owned, st.removed.get(o) == "durable",
    st' = {...st, named: st.named.set(o, "none"), removed: st.removed.set(o, "none")}
  }
  /// The places of an evicted object come back behind its record's flush, or behind a Publish that does not name it.
  action reuse(o: int): bool = {
    val listed = if (o == OLD) true else upload(o).stage == "published"
    val excluded = st.removed.get(o) == "durable" or st.named.get(o) == "none"
    all {
      tick, serving, st.holder == o, listed, not(st.index.contains(o)), excluded,
      st' = {...st, holder: FREE}
    }
  }
  /// A durable Publish of the shard record names the index's objects. The objects of `kept` stay as they were, since
  /// the suffix that holds their records ends above the Publish's cut. The record names nothing of another tenure once
  /// a Publish keeps none of them.
  action capture(kept: Set[int]): bool = {
    val named = OBJECTS.mapBy(o =>
      if (st.index.contains(o)) "durable" else if (kept.contains(o)) st.named.get(o) else "none")
    val cleared = st.cleared or kept == Set()
    all {
      tick, serving, st.owned, not(st.cleared) or st.named != named,
      st' = {...st, cleared: cleared, named: named, omitted: st.omitted.filter(o => named.get(o) != "none"),
        removed: OBJECTS.mapBy(o => if (kept.contains(o)) st.removed.get(o) else "none")}
    }
  }
  def unindexed: Set[int] = OBJECTS.filter(o => not(st.index.contains(o)) and st.named.get(o) != "none")

  action rekey = all {tick, serving, st.epoch == 1, st' = {...st, epoch: 2}}
  action lose = all {tick, serving, st.owned, st' = {...st, owned: false}}
  /// The owner's memory is lost. A write it sent can land until `cease`, which stands for a power cut and for the fence
  /// of the ended owner's writes alike.
  action crash = all {
    tick, serving, st.tenure < TENURES,
    st' = {...st, phase: "down", owned: false, cleared: false, arrived: NO_FRAME, passes: Set(), holder: NOBODY,
      index: Set(),
      uploads: UPLOADS.mapBy(u => if (Set("open", "ended").contains(upload(u).stage))
        blank("lost", upload(u).epoch, upload(u).shift) else upload(u)),
      commands: UPLOADS.mapBy(u => PARTS.mapBy(p => if (command(u, p).step == "sent") command(u, p) else NO_COMMAND))}
  }
  def openInserts: Set[int] = OBJECTS.filter(o => st.named.get(o) == "queued")
  def openRemovals: Set[int] = OBJECTS.filter(o => Set("queued", "cached").contains(st.removed.get(o)))
  def cachedPages: Set[int] = PAGES.filter(p => st.pages.get(p) != st.medium.get(p))
  /// No write of the ended owner lands any more. `inserts` and `removals` are the open records that stood on the
  /// medium, and `lost` the pages whose cached write did not.
  action cease(inserts: Set[int], removals: Set[int], lost: Set[int]): bool = {
    val removed = OBJECTS.mapBy(o => if (removals.contains(o) or st.removed.get(o) == "durable") "durable" else "none")
    val named = OBJECTS.mapBy(o =>
      if (inserts.contains(o) or st.named.get(o) == "durable" or removed.get(o) == "durable") "durable" else "none")
    val pages = PAGES.mapBy(p => if (lost.contains(p)) st.medium.get(p) else st.pages.get(p))
    all {
      tick, st.phase == "down",
      st' = {...st, phase: "ceased", commands: UPLOADS.mapBy(_ => NO_COMMANDS), named: named,
        removed: removed, omitted: st.omitted.filter(o => named.get(o) != "none"), pages: pages, medium: pages,
        uploads: UPLOADS.mapBy(u => if (upload(u).stage != "none" and named.get(u) == "none")
          blank("gone", upload(u).epoch, 0) else upload(u))}
    }
  }
  /// What a start finds: the objects that the shard record's checkpoint and journal name, and those whose removal they
  /// hold as well. It reads no page of the payload.
  def found: Set[int] = OBJECTS.filter(o => st.named.get(o) == "durable" and st.removed.get(o) != "durable")
  def buried: Set[int] = OBJECTS.filter(o => st.removed.get(o) == "durable")
  /// A start reads the INSERTs of `damaged` and the removals of `missed` as damaged, and a later start may read them
  /// whole. It installs every other object it finds and the objects of `missed`. Two entries over one place refuse the
  /// start.
  action recover(damaged: Set[int], missed: Set[int]): bool = {
    val index = found.exclude(damaged).union(missed)
    all {
      tick, st.phase == "ceased", index.size() <= 1,
      st' = {...st, phase: "serving", tenure: st.tenure + 1, owned: true, index: index,
        cleared: OBJECTS.forall(o => st.named.get(o) == "none"), omitted: st.omitted.union(damaged).union(missed),
        removed: OBJECTS.mapBy(o => if (missed.contains(o)) "none" else st.removed.get(o)),
        holder: index.fold(FREE, (_, o) => o)}
    }
  }

  /// A read of the entry `o` takes its first page and its pieces and asks whether the first page names the record and
  /// whether each piece has the checksum that stands there.
  def pageOf(o: int, p: int): Page = st.pages.get(place(if (o == OLD) 0 else upload(o).shift, p))
  def identified(o: int): bool = Set(ANY, o).contains(pageOf(o, FIRST).id)
  def summed(o: int): bool = FRAGS.forall(f => {
    val body = pageOf(o, f).body
    body == MADE or Set(ANY, body).contains(pageOf(o, FIRST).sums.get(f))
  })
  def hit(o: int): bool = identified(o) and summed(o)
  def ownBytes(o: int): bool = FRAGS.forall(f => pageOf(o, f).body == bodyOf(o, f))
  def pieces(rule: (int, int) => bool): bool = UPLOADS.forall(u => FRAGS.forall(f => rule(u, f)))
  /// An open upload whose first page was sent.
  def headed(u: int): bool = isOpen(u) and command(u, FIRST).step != "none"

  val AckBehindBodyTag = pieces((u, f) =>
    piece(u, f).acked implies (piece(u, f).whole and piece(u, f).sum == bodyOf(u, f)))
  val FirstPageBehindBodyTag = pieces((u, f) => headed(u) implies
    (piece(u, f).passed and piece(u, f).whole and command(u, FIRST).page.sums.get(f) == bodyOf(u, f)))
  /// The entries whose records every start read whole hold their own first page and their senders' bytes.
  val EntryHoldsCheckedBytes = st.index.exclude(st.omitted).forall(o => hit(o) and ownBytes(o))
  val HitReturnsItsOwnBytes = st.index.forall(o => hit(o) implies ownBytes(o))
  val OneCommandAClaim = pieces((u, f) => piece(u, f).sent <= 1 and (piece(u, f).sent > 0 implies piece(u, f).whole))
  val PlaceWaitsForTerminals = UPLOADS.forall(u =>
    (serving and PARTS.exists(p => pending(command(u, p)))) implies st.holder == u)
  /// No unchecked byte goes over a place while a later start can install another object there.
  val UncheckedOverNoNamed = pieces((u, f) =>
    piece(u, f).ahead implies OBJECTS.forall(o => o == u or st.named.get(o) == "none"))
  /// A body's check that did not pass leaves no open upload.
  val FailedCheckEndsUpload = pieces((u, f) =>
    (isOpen(u) and piece(u, f).claimed) implies (piece(u, f).passed or st.passes.contains((u, f))))
  /// Session, upload and ownership stood at the check of each piece that was acknowledged or stands behind a first
  /// page.
  val MovedSessionEndsUpload = pieces((u, f) =>
    (piece(u, f).acked or (headed(u) and piece(u, f).passed)) implies piece(u, f).stood)
  val safety = AckBehindBodyTag and (BESIDE or FirstPageBehindBodyTag) and EntryHoldsCheckedBytes
    and HitReturnsItsOwnBytes and OneCommandAClaim and PlaceWaitsForTerminals and UncheckedOverNoNamed
    and FailedCheckEndsUpload and MovedSessionEndsUpload

  def under(u: int, f: int): bool = st.passes.contains((u, f)) and pending(command(u, f))
  /// A fill that ends well, and the same entry behind a crash.
  val witnessPublished = st.tenure == 1 and st.index.contains(1) and hit(1)
  val witnessRecovered = st.tenure == 2 and st.index.contains(1) and hit(1)
  val witnessLandedUnchecked = isOpen(1) and piece(1, 0).ahead and command(1, 0).step == "done"
  /// The places come back with an altered body on them.
  val witnessAlteredGivenBack = st.holder == FREE and st.pages.get(place(1, 0)).body == MADE
  /// A repeat of an acknowledged piece comes with an altered body.
  val witnessRepeatAltered = st.arrived.body == MADE and piece(st.arrived.id, st.arrived.frag).acked
  /// The pass over a body of the first upload is still to be read when the second one holds the place.
  val witnessPassOutlivesUpload = st.holder == 2 and piece(2, 0).claimed and st.passes.contains((1, 0))
  val witnessRekeyedBetweenTags = isOpen(1) and under(1, 0) and upload(1).epoch != st.epoch
  val witnessLostBetweenTags = isOpen(1) and under(1, 0) and not(st.owned)
  val witnessCancelledBetweenTags = upload(1).stage == "ended" and under(1, 0)
  /// A tenure whose record names another tenure's objects fills behind each body's check.
  val witnessHeadedUncleared = st.tenure == 2 and not(st.cleared) and headed(1)
  /// A start installs what an earlier one left out, over a later fill's bytes, and its read is refused.
  val witnessOmittedInstalled = st.index.contains(OLD) and st.omitted.contains(OLD) and not(hit(OLD))
  /// A fill ends well over the places of an eviction that a later start can still miss.
  val witnessHeadedUnsettled = st.tenure == 1 and st.removed.get(OLD) == "durable" and headed(1)

  /// The word of a header reaches a step with `BESIDE` alone, so the other order draws no wrong one.
  action step = any {
    nondet u = UPLOADS.oneOf()
    nondet f = FRAGS.oneOf()
    any {
      receive(sentFrame(u, f)),
      receive(alteredHeader(u, f)),
      all {isOpen(u), receive(alteredBody(u, f))},
      all {BESIDE, isOpen(u), not(piece(u, f).claimed), receive(wrongWord(u, f))},
    },
    nondet u = UPLOADS.oneOf()
    nondet shift = shifts(u).oneOf()
    begin(u, shift),
    nondet u = UPLOADS.oneOf()
    nondet f = FRAGS.oneOf()
    nondet tag = Set(true, false).oneOf()
    any {submit(u, f), settle(u, f, tag), acknowledge(u, f)},
    nondet u = UPLOADS.oneOf()
    nondet p = PARTS.oneOf()
    any {land(u, p, false), terminal(u, p), failed(u, p)},
    nondet u = UPLOADS.oneOf()
    any {firstPage(u), publish(u), end(u), giveBack(u)},
    nondet o = OBJECTS.oneOf()
    any {evict(o), recordInsert(o), recordRemoval(o), flush(o), certify(o), reuse(o)},
    nondet inserts = openInserts.powerset().oneOf()
    nondet removals = openRemovals.powerset().oneOf()
    nondet lost = cachedPages.powerset().oneOf()
    cease(inserts, removals, lost),
    nondet damaged = found.powerset().oneOf()
    nondet missed = buried.powerset().oneOf()
    recover(damaged, missed),
    nondet kept = unindexed.powerset().oneOf()
    capture(kept),
    claim, rekey, lose, crash,
  }
}
