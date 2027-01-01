/// One PUT whose pieces go to the drive ahead of their bodies' check (I1, I4). A DATA frame carries two tags: H over
/// the header and the second tag, and T over the header and the body. The owner checks H, claims the piece's place
/// and sends the piece; it checks T beside the write, and only behind T does the piece count for an acknowledgment
/// and the entry. By default the record's first page leaves behind every T as well; with `BESIDE` it leaves in the
/// last piece's command.
///
/// UNNAMED-BEFORE-REUSE: a unit is handed out again only when nothing that a later start can read still names the
/// object that left it.
/// - An object leaves by an eviction, an INVALIDATE or an expiry, each with a removal in the journal (`evict`), as the
///   old half of a REPLACE (`publish`), or because a load omits it (`leave`), and the rule holds for each (`reuse`).
/// - An answer of the store frees where it takes the name out of a later start's reach: by a certified end above the
///   removal's block, or by a Publish that leaves the object out. A request frees nothing (`answer`).
/// - A block that a start took for a suffix's tail is out of reach once a later suffix stands in the shard record,
///   since every load ends its read of the earlier one at the certified end (`tailsOf`).
/// - A checkpoint row that a start left out as damaged names an object that the start does not know. So does such a
///   block. Until their danger ends, no unit is handed out at all (`begin`). The damage is chosen among the rows that
///   the record names.
/// The model states the rule's safety. That a fill that waits for room gets it in the end is no property here.
///
/// The instance is a drive of three to six pages that the object `OLD` holds or shares at the start, one or two
/// uploads that take pages one after the other, two pieces an upload and one first page a record. Its steps:
/// - the header's check with the claim of the place (`receive`), the submit (`submit`), a submit that the drive has no
///   room for (`refuse`), the landing (`land`), the terminal (`terminal`, `failed`), the body's check with the second
///   read of the session (`settle`), a second copy that takes the place of a waiting one (`resend`), the
///   acknowledgment (`acknowledge`), the first page (`firstPage`) and the publication (`publish`);
/// - an upload's end by a cancel or a deadline (`end`) and the return of its places (`giveBack`);
/// - the removal (`evict`) and an object that leaves with no block (`leave`), a journal block's write (`writeBlock`),
///   its flush (`flushLog`) and the return of the places (`reuse`);
/// - a store write that raises the certified end (`askEnd`), opens the tenure's log (`openLog`) or is a Publish
///   (`askPublish`), and its answer (`answer`);
/// - a new key (`rekey`), an INVALIDATE of the record under way (`revoke`), a loss of ownership or a close (`lose`);
/// - the owner's end at any point (`crash`), the end of its writes (`cease`) and the next start (`recover`).
///
/// The network keeps every frame it carried: a frame arrives any number of times and at any later step, with its body
/// altered under a true header, with an altered header, or with a checksum in its header that is of no body.
///
/// TAGS, a premise: a true T means the sender's bytes under the sender's header, and nobody makes H or T without the
/// key.
/// COMPLETED-LANDS-NO-LATER and DURABLE, premises: a write lands ahead of its terminal, and a completed write of a
/// page or of a flushed journal block is durable.
///
/// CHECK-VALUE: the rule on units rests on no check value of a body. So each body here passes whichever check a read
/// makes of it, as a piece and as a first page. With `KEYED` a body has its own check value alone.
module payload {
  /// The steps of a run. A bound of 0 counts none, and the search is of the whole state graph.
  const BOUND: int
  /// The tenures of a run. The last one serves reads alone.
  const TENURES: int
  /// The uploads of a run.
  const FILLS: int
  /// Whether the first page leaves in the last piece's command and not behind every body's check.
  const BESIDE: bool
  /// Where the records lie. "whole": `OLD` and each upload hold the same three pages. "partial": `OLD` has one piece,
  /// and an upload takes one of its two pages beside two that no object held. "replace": the first upload takes three
  /// pages that no object held and replaces `OLD`, and the second takes both pages of `OLD` and a fresh one. There `OLD`
  /// leaves by that REPLACE alone.
  const LAYOUT: str
  /// Where the metadata names `OLD` at the start: in a "row" of the checkpoint, or in a "block", the last one of the
  /// journal, which no certified end covers.
  const NAMED: str
  /// Whether a body has its own check value alone, as under a tag that takes a key.
  const KEYED: bool

  /// A DATA frame: the upload and the piece its header names, its body, the body whose checksum its header states, and
  /// whether the header is the sender's.
  type Frame = {id: int, frag: int, body: int, word: int, whole: bool}
  /// A piece's place in the owner's memory. `due` and `sent` count the writes to submit and submitted, and `tried` says
  /// that the drive had no room for the one to submit. `passed` says that T was found true, and `sum` is the body whose
  /// checksum that pass gave. `proved` is a ghost: the piece's own pass found T true over the sender's bytes for this
  /// place, under a true header whose word is their checksum.
  type Piece = {
    claimed: bool, due: int, tried: bool, sent: int, body: int, word: int, whole: bool, passed: bool, sum: int,
    proved: bool
  }
  /// `stage` is "none", "open", "ended", "published", "lost" behind a crash and "gone" once nothing is left of it.
  /// `moved` is what an open upload lost: "none", "key" or "record". The key stands for the session and its key
  /// together. `ahead` is the fill's answer whether its pieces go ahead of their checks.
  type Upload = {stage: str, moved: str, ahead: bool, shift: int, pieces: int -> Piece}
  /// A pass over a body, which holds the packet until its result is read: whether T is true, and the body it read.
  type Pass = {id: int, frag: int, ok: bool, sum: int}
  /// A page of the drive: a body, or a first page that names a record and the bodies its checksums are of.
  type Page = {body: int, id: int, sums: int -> int}
  /// A page of a write command: its `step` is "none", "sent", "landed" or "done", and `beside` names the piece whose
  /// command carries it. The pages of one command land one by one and end together.
  type Command = {step: str, beside: int, page: Page}
  /// A journal block: the object it inserts and the one it removes.
  type Block = {insert: int, remove: int}
  /// The shard record: the tenure `by` whose checkpoint it names and that checkpoint's rows, the place in the journal
  /// from which a load replays, the tenures whose suffixes it names, and each suffix's certified end.
  type Record = {by: int, rows: Set[int], cut: int, suffixes: Set[int], ends: int -> int}
  /// `phase` is "serving", "down" while the ended owner's writes can land, and "ceased" behind them. `owned` stands for
  /// the ownership and for an owner that is not closed. `holders` are the objects and uploads that hold their pages.
  /// `log` is the journal, `starts` the place where each tenure's suffix begins, and the blocks below `written` and
  /// `flushed` are on the drive and behind its flush. `record` is the shard record of the last answer, and `asked` a
  /// store write without its answer. `loads` is the end of this start's read of each earlier suffix, until the record
  /// names the tenure's own suffix. `holed` says that this start left out a row of the checkpoint that the record still
  /// names. `pages` is what a read returns, and `medium` what a power cut leaves of it.
  ///
  /// Ghosts: `pooled` are the packets that went back while the write or the check held them, `marked` the objects of
  /// which every body's check passed, every checksum agreed and every write ended with success, `refuted` the numbers
  /// of the uploads of which a check did not pass, which outlive the upload's slot and its owner, and `broken` the
  /// rules that a step broke. A check of a piece that no write was sent for and that the fill did not take stays out of
  /// `refuted`, since its bytes reached nothing.
  type State = {
    phase: str, tenure: int, owned: bool, uploads: int -> Upload, passes: Set[Pass], pooled: Set[(int, int)],
    commands: int -> int -> Command, holders: Set[int], index: Set[int], log: List[Block], starts: int -> int,
    written: int, flushed: int, record: Record, asked: Record, loads: int -> int, holed: bool, marked: Set[int],
    refuted: Set[int], broken: Set[str], pages: int -> Page, medium: int -> Page
  }
  var st: State
  var turn: int

  pure val FRAGS = Set(0, 1)
  /// The part of a record behind its pieces: its first page.
  pure val FIRST = 2
  pure val PARTS = Set(0, 1, 2)
  pure val OLD = 0
  pure val UPLOADS = Set(1, 2)
  pure val OBJECTS = Set(0, 1, 2)
  pure val OWNERS = Set(1, 2, 3)
  pure val NONE = -1
  /// What a body holds where a first page names its record and its checksums: it passes each comparison.
  pure val ANY = -2
  /// The body of a frame that the network altered.
  pure val ALTERED = 99
  pure val NOWHERE = OWNERS.mapBy(_ => 0)

  pure def bodyOf(id: int, frag: int): int = 10 * id + frag
  def drive: Set[int] = if (LAYOUT == "whole") 0.to(2) else if (LAYOUT == "partial") 0.to(3) else 0.to(5)
  def fragsOf(o: int): Set[int] = if (o == OLD and LAYOUT != "whole") Set(0) else FRAGS
  /// The first upload lies on its pages in one of two orders, so its second piece can land on a piece of `OLD` or on
  /// the first page of `OLD`.
  def shifts(u: int): Set[int] = if (u == 1 and LAYOUT != "replace") Set(0, 1) else Set(0)
  def placed(o: int, shift: int, part: int): int =
    if (LAYOUT == "whole") (part + 1 + shift) % 3
    else if (o == OLD) (if (part == FIRST) 1 else 2)
    else if (LAYOUT == "partial") (if (part == FIRST) 3 else if (part == 0) 0 else 2 - shift)
    else if (o == 1) (if (part == FIRST) 3 else 4 * part)
    else (if (part == FIRST) 5 else 1 + part)
  def bodyPage(body: int): Page = {
    val held = if (body == NONE) NONE else ANY
    {body: body, id: held, sums: FRAGS.mapBy(_ => if (KEYED) NONE else held)}
  }
  /// Whether `body` has the check value of the body `sum`.
  def matches(body: int, sum: int): bool = body != NONE and sum != NONE and (body == sum or not(KEYED))
  pure def firstPageOf(id: int, sums: int -> int): Page = {body: NONE, id: id, sums: sums}
  pure def frame(u: int, f: int, body: int, word: int, whole: bool): Frame =
    {id: u, frag: f, body: body, word: word, whole: whole}
  /// A frame as its sender made it, one whose body the network altered, one whose sender states a checksum of no body
  /// and one whose header the network altered to name the other piece.
  pure def sentFrame(u: int, f: int): Frame = frame(u, f, bodyOf(u, f), bodyOf(u, f), true)
  pure def alteredBody(u: int, f: int): Frame = frame(u, f, ALTERED, bodyOf(u, f), true)
  pure def wrongWord(u: int, f: int): Frame = frame(u, f, bodyOf(u, f), NONE, true)
  pure def alteredHeader(u: int, f: int): Frame = frame(u, 1 - f, bodyOf(u, f), bodyOf(u, f), false)
  pure val NO_PIECE: Piece = {claimed: false, due: 0, tried: false, sent: 0, body: NONE, word: NONE, whole: false,
    passed: false, sum: NONE, proved: false}
  pure val NO_COMMAND: Command = {step: "none", beside: NONE, page: firstPageOf(NONE, FRAGS.mapBy(_ => NONE))}
  pure val NO_COMMANDS = PARTS.mapBy(_ => NO_COMMAND)
  pure val NO_BLOCK: Block = {insert: NONE, remove: NONE}
  pure val NO_RECORD: Record = {by: NONE, rows: Set(), cut: 0, suffixes: Set(), ends: NOWHERE}
  pure def blank(stage: str, shift: int): Upload =
    {stage: stage, moved: "none", ahead: false, shift: shift, pieces: FRAGS.mapBy(_ => NO_PIECE)}
  pure def larger(a: int, b: int): int = if (a > b) a else b

  def upload(u: int): Upload = st.uploads.get(u)
  def piece(u: int, f: int): Piece = upload(u).pieces.get(f)
  def command(u: int, p: int): Command = st.commands.get(u).get(p)
  /// An owner that takes steps. The last tenure's start is the last step of a run.
  def serving: bool = st.phase == "serving" and st.tenure < TENURES
  def isOpen(u: int): bool = upload(u).stage == "open"
  def current: int = UPLOADS.filter(u => isOpen(u)).fold(NONE, (_, u) => u)
  def at(o: int, p: int): int = placed(o, if (o == OLD) 0 else upload(o).shift, p)
  def placesOf(o: int): Set[int] = fragsOf(o).union(Set(FIRST)).map(p => at(o, p))
  /// The authority of an upload: it is open under its own key, its record is not revoked, and the owner owns the shard.
  def stands(u: int): bool = isOpen(u) and upload(u).moved == "none" and st.owned
  pure def pending(c: Command): bool = c.step == "sent" or c.step == "landed"
  pure def withUpload(s: State, u: int, up: Upload): State = {...s, uploads: s.uploads.set(u, up)}
  pure def withPiece(s: State, u: int, f: int, g: Piece): State = {
    val up = s.uploads.get(u)
    withUpload(s, u, {...up, pieces: up.pieces.set(f, g)})
  }
  pure def withCommand(s: State, u: int, p: int, c: Command): State =
    {...s, commands: s.commands.set(u, s.commands.get(u).set(p, c))}
  /// Records that a step broke `rule` where `held` is false.
  pure def noted(s: State, rule: str, held: bool): State =
    if (held) s else {...s, broken: s.broken.union(Set(rule))}
  /// Keeps a check of the upload `u` that did not pass.
  pure def judged(s: State, u: int, passed: bool): State =
    if (passed) s else {...s, refuted: s.refuted.union(Set(u))}
  /// The two hands on a piece's packet: a write to submit or under way, and the pass over the body.
  pure def writing(s: State, k: (int, int)): bool =
    s.uploads.get(k._1).pieces.get(k._2).due > 0 or pending(s.commands.get(k._1).get(k._2))
  pure def checking(s: State, k: (int, int)): bool = s.passes.exists(p => p.id == k._1 and p.frag == k._2)
  /// A packet goes back to the receive pool once neither hand holds it, behind an upload's end as well. A write that is
  /// still to land from a packet that went back carries whatever the pool put there.
  def tidy(s: State): State = {
    val early = tuples(UPLOADS, FRAGS).filter(k => {
      val written = not(writing(s, k))
      val checked = not(checking(s, k))
      val back = written and checked
      back and (writing(s, k) or checking(s, k))
    })
    val open = UPLOADS.filter(u => s.uploads.get(u).stage == "open")
    {...s, pooled: s.pooled.union(early),
      commands: UPLOADS.mapBy(u => PARTS.mapBy(p => {
        val c = s.commands.get(u).get(p)
        if (early.contains((u, p)) and c.step == "sent") {...c, page: bodyPage(ALTERED)}
        else if (open.contains(u) or pending(c)) c
        else NO_COMMAND}))}
  }
  /// An ended upload holds no piece. Its passes and its writes go on.
  def ended(s: State, u: int): State =
    if (s.uploads.get(u).stage == "open") tidy(withUpload(s, u, blank("ended", s.uploads.get(u).shift))) else tidy(s)

  action tick = all {BOUND == 0 or turn < BOUND, turn' = if (BOUND == 0) 0 else turn + 1}
  action init = all {
    st' = {
      val pages = drive.mapBy(p =>
        if (p == placed(OLD, 0, FIRST)) firstPageOf(OLD, FRAGS.mapBy(f => bodyOf(OLD, f)))
        else fragsOf(OLD).filter(f => placed(OLD, 0, f) == p).fold(bodyPage(NONE), (_, f) => bodyPage(bodyOf(OLD, f))))
      val log = if (NAMED == "block") [{insert: OLD, remove: NONE}] else List()
      {phase: "serving", tenure: 1, owned: true, uploads: UPLOADS.mapBy(_ => blank("none", 0)), passes: Set(),
        pooled: Set(), commands: UPLOADS.mapBy(_ => NO_COMMANDS), holders: Set(OLD), index: Set(OLD), log: log,
        starts: NOWHERE, written: log.length(), flushed: log.length(),
        record: {by: 1, rows: if (NAMED == "block") Set() else Set(OLD), cut: 0, suffixes: Set(1), ends: NOWHERE},
        asked: NO_RECORD, loads: NOWHERE, holed: false, marked: Set(OLD), refuted: Set(), broken: Set(),
        pages: pages, medium: pages}
    },
    turn' = 0
  }

  /// The certified end of this tenure's suffix, by the last answer of the store. A write without its answer raises
  /// nothing.
  def certain: int = larger(st.record.ends.get(st.tenure), st.record.cut)
  /// Whether the shard record names this tenure's own suffix, which closes each earlier one at its certified end. The
  /// tenure's log takes blocks from then on.
  def opened: bool = st.record.suffixes.contains(st.tenure)
  /// Whether the tenure hands out units. A start knows every object it installed or removed, and every other unit can
  /// lie under an object that a damaged block or row names. So the tenure holds all of them until its own suffix stands
  /// in the shard record, and behind a damaged row until its Publish has replaced the checkpoint.
  def handsOut: bool = {
    val closed = opened
    val replaced = not(st.holed)
    closed and replaced
  }
  /// The upload takes free pages under the live session. `ahead` is the fill's own answer: with it a piece can leave
  /// ahead of its T or behind it. Without it every piece waits for its T, and with `BESIDE` the first page then leaves
  /// by itself.
  action begin(u: int, shift: int, ahead: bool): bool = all {
    tick, serving, st.owned, u <= FILLS, upload(u).stage == "none", current == NONE, handsOut,
    UPLOADS.forall(v => v < u implies upload(v).stage != "none"),
    st.holders.forall(o => placesOf(o).intersect(PARTS.map(p => placed(u, shift, p))) == Set()),
    st' = {...withUpload(st, u, {...blank("open", shift), ahead: ahead}), holders: st.holders.union(Set(u))}
  }
  /// The header's check, which reads no byte of the body, and the claim of the place, once. A new key makes H false for
  /// each frame of the upload. A frame of another upload and a repeat on a claimed place leave nothing.
  action receive(m: Frame): bool = {
    val t = current
    val tagged = m.whole and upload(m.id).moved != "key"
    all {
      tick, serving, t != NONE, tagged,
      {
        val g = piece(t, m.frag)
        val same = m.id == t
        val unclaimed = not(g.claimed)
        val taken = withPiece(st, t, m.frag,
          {...g, claimed: true, due: g.due + 1, body: m.body, word: m.word, whole: m.whole})
        all {
          same, unclaimed,
          st' = noted({...taken,
            passes: st.passes.union(Set({id: t, frag: m.frag, sum: m.body,
              ok: m.whole and UPLOADS.exists(o => m.body == bodyOf(o, m.frag))}))},
            "take", not(st.refuted.contains(t)))
        }
      }
    }
  }
  /// The order of the first page, asked at its submit. A fill that sends pieces ahead with `BESIDE` sends it in the
  /// last piece's command, behind every header's check and with every piece sent or in that command, and it holds the
  /// words of the headers. Each other fill sends it by itself, behind every piece's submit and every proof, with the
  /// checksums of the senders' bodies.
  def pageInOrder(u: int, beside: int, sums: int -> int): bool =
    if (BESIDE and upload(u).ahead)
      beside != NONE and FRAGS.forall(o => piece(u, o).claimed and piece(u, o).whole
        and (o == beside or piece(u, o).sent > 0) and sums.get(o) == piece(u, o).word)
    else
      beside == NONE and FRAGS.forall(o =>
        piece(u, o).sent > 0 and piece(u, o).proved and sums.get(o) == bodyOf(u, o))
  /// What a submit reads, and each repeat of it: the authority of the upload, and T or the answer of the fill.
  def admitted(u: int, f: int): bool = {
    val ruled = stands(u)
    val behind = piece(u, f).passed or upload(u).ahead
    piece(u, f).due > 0 and ruled and behind
  }
  action submit(u: int, f: int): bool = {
    val g = piece(u, f)
    val rides = BESIDE and upload(u).ahead
    val last = FRAGS.forall(o => o == f or piece(u, o).sent > 0)
    val carrier = f
    val sums = FRAGS.mapBy(o => piece(u, o).word)
    val sent = noted(noted(withCommand(withPiece(st, u, f, {...g, due: g.due - 1, tried: false, sent: g.sent + 1}),
      u, f, {step: "sent", beside: NONE, page: bodyPage(g.body)}),
      "submit", stands(u)), "claim", g.claimed)
    all {
      tick, serving, admitted(u, f),
      st' = if (rides and last)
          noted(withCommand(sent, u, FIRST, {step: "sent", beside: carrier, page: firstPageOf(u, sums)}),
            "page", pageInOrder(u, carrier, sums))
        else sent
    }
  }
  /// The drive has no room for a submit, and the piece waits for the next one.
  action refuse(u: int, f: int): bool = all {
    tick, serving, admitted(u, f), not(piece(u, f).tried), st' = withPiece(st, u, f, {...piece(u, f), tried: true})
  }
  /// A page lands at any moment ahead of its command's terminal, behind its owner's end as well. `cached` drops the
  /// premise on completed writes: the page stands in the drive's cache alone, and a power cut can take it.
  action land(u: int, p: int, cached: bool): bool = {
    val page = command(u, p).page
    all {
      tick, serving or st.phase == "down", command(u, p).step == "sent",
      st' = {...withCommand(st, u, p, {...command(u, p), step: "landed"}), pages: st.pages.set(at(u, p), page),
        medium: if (cached) st.medium else st.medium.set(at(u, p), page)}
    }
  }
  /// The pages of the command that part `p` leads.
  def carried(u: int, p: int): Set[int] = PARTS.filter(q => q == p or command(u, q).beside == p)
  action terminal(u: int, p: int): bool = all {
    tick, serving, command(u, p).beside == NONE, carried(u, p).forall(q => command(u, q).step == "landed"),
    st' = tidy({...st, commands: st.commands.set(u, PARTS.mapBy(q =>
      if (carried(u, p).contains(q)) {...command(u, q), step: "done"} else command(u, q)))})
  }
  /// A failed write ends its upload, whichever of its pages landed.
  action failed(u: int, p: int): bool = all {
    tick, serving, pending(command(u, p)), command(u, p).beside == NONE,
    st' = ended({...st, commands: st.commands.set(u, PARTS.mapBy(q =>
      if (carried(u, p).contains(q)) NO_COMMAND else command(u, q)))}, u)
  }
  /// A second copy on a claimed place. The owner checks a copy whole at once: H, T and the word. A copy that passes takes
  /// the place of one that the fill has not taken and whose pass is still to be read. The owner takes nothing from that
  /// pass once it ends, so the model ends it here. Any other copy leaves nothing, but for one that differs from the bytes
  /// that the owner checked, which ends the upload by `end`.
  action resend(m: Frame): bool = {
    val t = current
    val genuine = m.whole and upload(m.id).moved != "key"
    all {
      tick, serving, t != NONE, genuine, m.id == t,
      {
        val g = piece(t, m.frag)
        val unread = g.claimed and not(g.passed)
        val untaken = g.sent == 0 and not(g.tried)
        val sound = UPLOADS.exists(o => m.body == bodyOf(o, m.frag)) and matches(m.body, m.word)
        all {
          unread, untaken, sound,
          st' = {...withPiece(st, t, m.frag, {...g, body: m.body, word: m.word, whole: m.whole, passed: true,
              sum: m.body, proved: m.whole and m.body == bodyOf(t, m.frag) and m.word == m.body}),
            passes: st.passes.filter(p => p.id != t or p.frag != m.frag)}
        }
      }
    }
  }
  /// The result of the pass over a body, at any step behind the claim and on another thread as well. The pass reads
  /// bytes that stay as they are, so its own moment makes no difference; over a packet that went back it finds either.
  /// - The owner reads the upload's session and key again and compares the header's word with the checksum of the pass. It
  ///   reads neither the record's revocation nor its own ownership: a piece can pass, and be acknowledged, behind either.
  /// - A false T over a piece that the fill has not taken frees the place, and the upload goes on with a later copy.
  /// - A false T over a piece that the fill took, and a word that differs, end the upload.
  action settle(u: int, f: int, tag: bool): bool = {
    val t = current
    val back = st.pooled.contains((u, f))
    val own = st.passes.filter(p => p.id == u and p.frag == f)
    val rest = {...st, passes: st.passes.exclude(own)}
    val moot = isOpen(u) and piece(u, f).sent == 0 and not(piece(u, f).tried)
    val left = judged(rest, u, tag or moot)
    all {
      tick, serving, own.exists(p => p.ok == tag or back),
      st' = if (t == NONE) tidy(left) else {
        val g = piece(t, f)
        val sum = if (back) g.word else own.fold(NONE, (_, p) => p.sum)
        val same = u == t
        val untaken = g.sent == 0 and not(g.tried)
        val keyed = upload(t).moved != "key"
        val equal = matches(sum, g.word)
        val read = judged(left, t, u != t or matches(sum, g.word))
        val proved = u == t and not(back) and tag and g.whole and g.body == bodyOf(t, f) and g.word == g.body
        if (not(same and g.claimed)) tidy(left)
        else if (not(tag) and untaken) tidy(withPiece(left, t, f, NO_PIECE))
        else if (tag and equal and keyed)
          tidy(noted(withPiece(read, t, f, {...g, passed: true, sum: sum, proved: proved}), "settle",
            upload(t).moved != "key"))
        else ended(read, t)
      }
    }
  }
  action acknowledge(u: int, f: int): bool = {
    val checked = piece(u, f).passed
    all {tick, serving, checked, st' = noted(st, "ack", piece(u, f).proved)}
  }
  /// The first page in a command of its own, with the checksums that the passes gave.
  action firstPage(u: int): bool = {
    val whole = FRAGS.forall(f => piece(u, f).sent > 0)
    val proven = FRAGS.forall(f => piece(u, f).passed)
    val headed = stands(u)
    val sums = FRAGS.mapBy(f => piece(u, f).sum)
    all {
      tick, serving, isOpen(u), command(u, FIRST).step == "none", whole, proven, headed,
      st' = noted(noted(withCommand(st, u, FIRST,
        {step: "sent", beside: NONE, page: firstPageOf(u, sums)}), "submit", stands(u)),
        "page", pageInOrder(u, NONE, sums))
    }
  }
  /// The entry and its INSERT, behind every write's terminal and every body's check, once the tenure's log is open.
  /// With "replace" the first upload takes the place of `OLD` in the index, and one block holds both halves.
  action publish(u: int): bool = {
    val written = PARTS.forall(p => command(u, p).step == "done")
    val complete = FRAGS.forall(f => piece(u, f).passed)
    val listed = stands(u)
    val over = if (LAYOUT == "replace" and u == 1 and st.index.contains(OLD)) OLD else NONE
    val proof = FRAGS.forall(f => piece(u, f).proved) and PARTS.forall(p => command(u, p).step == "done")
    all {
      tick, serving, isOpen(u), written, complete, listed, opened,
      st' = noted({...withUpload(st, u, blank("published", upload(u).shift)),
        commands: st.commands.set(u, NO_COMMANDS), index: st.index.union(Set(u)).exclude(Set(over)),
        log: st.log.append({insert: u, remove: over}),
        marked: if (proof) st.marked.union(Set(u)) else st.marked}, "list", stands(u))
    }
  }
  action end(u: int): bool = all {tick, serving, isOpen(u), st' = ended(st, u)}
  /// An ended upload's places come back behind the terminal of every write sent to them.
  action giveBack(u: int): bool = {
    val quiet = PARTS.forall(p => not(pending(command(u, p))))
    all {
      tick, serving, upload(u).stage == "ended", quiet,
      st' = {...withUpload(st, u, blank("gone", 0)), holders: st.holders.exclude(Set(u))}
    }
  }

  /// An object leaves the index with a removal that the tenure's open log takes: an eviction, an INVALIDATE or an
  /// expiry.
  action evict(o: int): bool = all {
    tick, serving, st.owned, opened, st.index.contains(o), o != OLD or LAYOUT != "replace",
    st' = {...st, index: st.index.exclude(Set(o)), log: st.log.append({insert: NONE, remove: o})}
  }
  /// An object leaves the index with no block of its own. As the first step behind a start it is an entry that the load
  /// read whole and omitted. No production owner takes the step later in a tenure, and the model allows it.
  action leave(o: int): bool = all {
    tick, serving, st.index.contains(o), o != OLD or LAYOUT != "replace",
    st' = {...st, index: st.index.exclude(Set(o))}
  }
  action writeBlock = all {
    tick, serving, st.written < st.log.length(), st' = {...st, written: st.written + 1}
  }
  action flushLog = all {tick, serving, st.flushed < st.written, st' = {...st, flushed: st.written}}
  /// The place behind the block that inserts `o`, and the one behind the block by which this tenure removed it, or 0.
  def insertEnd(o: int): int =
    st.log.indices().filter(i => st.log[i].insert == o).fold(NONE, (a, b) => larger(a, b)) + 1
  def removalEnd(o: int): int = st.log.indices().filter(i =>
    i >= st.starts.get(st.tenure) and st.log[i].remove == o).fold(NONE, (a, b) => larger(a, b)) + 1
  /// The places of an object that left the index come back once the certified end stands above its removal's block, or
  /// once the record's checkpoint has no row for it and a replay starts behind its INSERT.
  action reuse(o: int): bool = {
    val end = removalEnd(o)
    val stored = if (o == OLD) true else upload(o).stage == "published"
    val certified = end > 0 and end <= certain
    val republished = not(st.record.rows.contains(o)) and insertEnd(o) <= st.record.cut
    all {
      tick, serving, st.holders.contains(o), not(st.index.contains(o)), stored, certified or republished,
      st' = {...st, holders: st.holders.exclude(Set(o))}
    }
  }
  /// One store write is under way at a time. Its answer can stay out, and `cease` then says whether the store took it.
  action ask(r: Record): bool = all {
    tick, serving, st.owned, st.asked == NO_RECORD, r != st.record, st' = {...st, asked: r}
  }
  /// The certified end rises to the flushed end of the journal, where that passes a removal.
  action askEnd = all {
    opened, st.log.indices().exists(i => i >= certain and i < st.flushed and st.log[i].remove != NONE),
    ask({...st.record, ends: st.record.ends.set(st.tenure, st.flushed)})
  }
  /// The ends of the record's suffixes, each at least where this tenure's start ended its read of that suffix.
  def raised: int -> int = OWNERS.mapBy(s =>
    if (st.record.suffixes.contains(s)) larger(st.record.ends.get(s), st.loads.get(s)) else st.record.ends.get(s))
  /// The opening of the tenure's log at any later step or never, in two store writes: the raised ends, and then the
  /// tenure's own suffix. Where no end rises, the second write is the only one.
  action openLog = {
    val named = {...st.record, suffixes: st.record.suffixes.union(Set(st.tenure)),
      ends: st.record.ends.set(st.tenure, st.starts.get(st.tenure))}
    val write = if (raised == st.record.ends) named else {...st.record, ends: raised}
    all {not(opened), ask(write)}
  }
  /// A Publish names the index's objects as the rows of this tenure's checkpoint, and a load replays from the journal's
  /// end at the Publish. A Publish over a cut that lies below the end of another tenure's suffix keeps that suffix with
  /// its raised end.
  action askPublish(kept: Set[int]): bool = {
    val end = st.log.length()
    val rows = st.index
    val cut = larger(st.record.cut, kept.map(s => st.starts.get(s)).fold(end, (a, b) => if (a < b) a else b))
    ask({by: st.tenure, rows: rows, cut: cut, suffixes: kept.union(Set(st.tenure)),
      ends: OWNERS.mapBy(s => if (kept.contains(s)) raised.get(s) else if (s != st.tenure) 0
        else if (kept == Set() or not(opened)) end else st.record.ends.get(s))})
  }
  /// No load reads a block below the record's cut, so such a block is blank once no object waits for it.
  pure def trimmed(s: State): State =
    {...s, log: range(0, s.log.length()).foldl(List(), (l, i) => {
      val b = s.log[i]
      l.append(if (i < s.record.cut and not(s.holders.exclude(s.index).contains(b.remove))) NO_BLOCK else b)})}
  action answer = all {
    tick, serving, st.asked != NO_RECORD,
    st' = {
      val r = st.asked
      trimmed({...st, record: r, asked: NO_RECORD, holed: st.holed and r.by != st.tenure,
        loads: if (r.suffixes.contains(st.tenure)) NOWHERE else st.loads})
    }
  }

  /// The three ways an open upload loses its authority. Each submit and the publication ask all three, and the check of a
  /// body asks for the session and its key alone. One of them goes at a time, which shows what a step that leaves one out
  /// lets through.
  action rekey = all {
    tick, serving, current != NONE, stands(current),
    st' = withUpload(st, current, {...upload(current), moved: "key"})
  }
  action revoke = all {
    tick, serving, current != NONE, stands(current),
    st' = withUpload(st, current, {...upload(current), moved: "record"})
  }
  action lose = all {tick, serving, current != NONE, stands(current), st' = {...st, owned: false}}
  /// The owner's memory is lost. A write it sent can land until `cease`, which stands for a power cut and for the fence
  /// of the ended owner's writes alike.
  action crash = all {
    tick, serving,
    st' = {...st, phase: "down", owned: false, passes: Set(), pooled: Set(), holders: Set(), index: Set(),
      loads: NOWHERE, holed: false,
      uploads: UPLOADS.mapBy(u => if (Set("open", "ended").contains(upload(u).stage))
        blank("lost", upload(u).shift) else upload(u)),
      commands: UPLOADS.mapBy(u => PARTS.mapBy(p => if (command(u, p).step == "sent") command(u, p) else NO_COMMAND))}
  }

  /// The tenure whose suffix holds block `i`, and whether a load of the record `r` reads that block. A suffix that a
  /// later tenure's follows in the record is closed: no load reads it at or above its certified end.
  def suffixOf(i: int): int =
    OWNERS.filter(s => s <= st.tenure and i >= st.starts.get(s)).fold(0, (a, b) => larger(a, b))
  pure def shut(r: Record, s: int): bool = r.suffixes.exists(v => v > s)
  def reads(r: Record, i: int): bool = {
    val s = suffixOf(i)
    i >= r.cut and r.suffixes.contains(s) and (shut(r, s) implies i < r.ends.get(s))
  }
  /// Whether the record `r` gives `o` a row or an INSERT.
  def rowed(r: Record, o: int): bool =
    r.rows.contains(o) or st.log.indices().exists(i => st.log[i].insert == o and reads(r, i))
  /// Every record that a later load can find: the one of the last answer, and the write whose answer is out.
  def records: Set[Record] = if (st.asked == NO_RECORD) Set(st.record) else Set(st.record, st.asked)
  /// Whether some later load can install `o`: a record that such a load can find gives it a row or an INSERT, and no
  /// removal of it lies below the certified end of its suffix. A removal at or above that end can be lost with a power
  /// cut or be read as damaged.
  def nameable(o: int): bool = records.exists(r => rowed(r, o) and not(st.log.indices().exists(i =>
    st.log[i].remove == o and reads(r, i) and i < r.ends.get(suffixOf(i)))))
  def cachedPages: Set[int] = drive.filter(p => st.pages.get(p) != st.medium.get(p))
  /// No write of the ended owner lands any more. The blocks below `landed` are on the drive, `taken` says that the
  /// store took the write without an answer, and `lost` are the pages whose cached write is gone.
  action cease(landed: int, taken: bool, lost: Set[int]): bool = {
    val pages = drive.mapBy(p => if (lost.contains(p)) st.medium.get(p) else st.pages.get(p))
    val record = if (taken) st.asked else st.record
    val end = larger(landed, record.cut)
    all {
      tick, st.phase == "down", taken implies st.asked != NO_RECORD,
      st' = trimmed({...st, phase: "ceased", commands: UPLOADS.mapBy(_ => NO_COMMANDS), pages: pages, medium: pages,
        log: range(0, end).foldl(List(), (l, i) => l.append(if (i < landed) st.log[i] else NO_BLOCK)), written: end,
        flushed: end, record: record, asked: NO_RECORD,
        uploads: UPLOADS.mapBy(u => if (upload(u).stage == "lost") blank("gone", 0) else upload(u))})
    }
  }
  def endOf(s: int): int = if (s >= st.tenure) st.log.length() else st.starts.get(s + 1)
  /// Where a load can end its read of the suffix of tenure `s`: at the certified end of a closed one. In another it
  /// takes a damaged block at or above the certified end for the tail, and it refuses damage below that end, which
  /// changes nothing.
  def tailsOf(s: int): Set[int] = {
    val floor = larger(st.record.ends.get(s), st.record.cut)
    if (s > st.tenure or not(st.record.suffixes.contains(s))) Set(0)
    else if (shut(st.record, s)) Set(floor)
    else floor.to(larger(floor, endOf(s)))
  }
  /// What a load installs: the rows it reads and the INSERTs ahead of each suffix's tail, without the objects that a
  /// block it reads removes, and without an object whose place a later tenure's INSERT holds.
  def loaded(damaged: Set[int], tails: int -> int): Set[int] = {
    val blocks = st.log.indices().filter(i => reads(st.record, i) and i < tails.get(suffixOf(i)))
    val removed = blocks.map(i => st.log[i].remove)
    val found = st.record.rows.exclude(damaged).union(blocks.map(i => st.log[i].insert)).exclude(Set(NONE))
    val live = found.exclude(removed)
    val level = OBJECTS.mapBy(o =>
      blocks.filter(i => st.log[i].insert == o).map(i => suffixOf(i)).fold(0, (a, b) => larger(a, b)))
    live.filter(o => live.forall(v => level.get(v) <= level.get(o) or placesOf(v).intersect(placesOf(o)) == Set()))
  }
  /// A start loads what the shard record names and reads no page of a record. It reads the rows of `damaged` as damaged
  /// and ends the first two tenures' suffixes at `one` and `two`; a later start can read all of it whole. It refuses
  /// a tail that `tailsOf` leaves out and two entries over one place. It serves ahead of every store write of its own,
  /// so the record names no suffix of its tenure yet.
  action recover(damaged: Set[int], one: int, two: int): bool = {
    val tails = Map(1 -> one, 2 -> two, 3 -> 0)
    val index = loaded(damaged, tails)
    val later = st.tenure + 1
    val more = later < TENURES
    all {
      tick, st.phase == "ceased", tailsOf(1).contains(one), tailsOf(2).contains(two),
      index.forall(o => index.forall(v => v == o or placesOf(v).intersect(placesOf(o)) == Set())),
      st' = {...st, phase: "serving", tenure: later, owned: true, index: index, holders: index,
        starts: st.starts.set(later, st.log.length()), loads: if (more) tails else NOWHERE,
        holed: more and damaged != Set()}
    }
  }

  /// A read of the entry `o` takes its first page and hands out a piece once the first page names the record and the
  /// piece matches what stands there for it. A later piece that is refused takes back no piece handed out before it.
  def pageOf(o: int, p: int): Page = st.pages.get(at(o, p))
  def identified(o: int): bool = Set(ANY, o).contains(pageOf(o, FIRST).id)
  def summed(o: int, f: int): bool = matches(pageOf(o, f).body, pageOf(o, FIRST).sums.get(f))
  def handed(o: int, f: int): bool = identified(o) and summed(o, f)
  def ownBytes(o: int, f: int): bool = pageOf(o, f).body == bodyOf(o, f)
  def hit(o: int): bool = fragsOf(o).forall(f => handed(o, f))
  def unbroken(rule: str): bool = not(st.broken.contains(rule))

  val AckBehindBodyTag = unbroken("ack")
  val FirstPageInOrder = unbroken("page")
  /// The upload's authority stood at each submit, a repeat of one included, and at the publication. Its session and key
  /// stood at the check of each body that passed.
  val AuthorityAtSubmit = unbroken("submit")
  val MovedSessionEndsUpload = unbroken("settle")
  val AuthorityAtListing = unbroken("list")
  /// The live entries, and the objects of each row and INSERT that a later load can find.
  def listings: Set[int] = st.index.union(OBJECTS.filter(o => records.exists(r => rowed(r, o))))
  /// Every listed object is one whose checks, words and writes all ended well.
  val ListedIsProven = listings.subseteq(st.marked)
  /// Every live entry has a row or an INSERT in the metadata.
  val EntryIsNamed = st.index.forall(o => records.exists(r => rowed(r, o)))
  /// Every entry, one that some start misread among them, holds its sender's bytes behind a first page that a read takes
  /// for the entry's.
  val EntryHoldsCheckedBytes = st.index.forall(o => fragsOf(o).forall(f => handed(o, f) and ownBytes(o, f)))
  /// Every piece that a read hands out is of the entry's own fill.
  val HitReturnsItsOwnBytes = st.index.forall(o => fragsOf(o).forall(f => handed(o, f) implies ownBytes(o, f)))
  val OneCommandAClaim = unbroken("claim") and UPLOADS.forall(u => FRAGS.forall(f =>
    piece(u, f).sent <= 1 and (piece(u, f).sent > 0 implies piece(u, f).whole)))
  val PlaceWaitsForTerminals = UPLOADS.forall(u =>
    (st.phase == "serving" and PARTS.exists(p => pending(command(u, p)))) implies st.holders.contains(u))
  val PacketWaitsForBothHands = st.pooled == Set()
  /// No unit that an upload holds, or that a write of it can still reach, lies under another object that a later load
  /// can name.
  val HandedOutIsUnnamed = UPLOADS.forall(u =>
    (st.holders.contains(u) or PARTS.exists(p => pending(command(u, p)))) implies
      OBJECTS.forall(o => o == u or not(nameable(o)) or placesOf(o).intersect(placesOf(u)) == Set()))
  /// No upload of which a taken piece's check did not pass is ever listed, and none takes a piece behind that check.
  val FailedCheckEndsUpload = unbroken("take") and st.refuted.intersect(listings) == Set()
  val safety = AckBehindBodyTag and FirstPageInOrder and AuthorityAtSubmit and MovedSessionEndsUpload
    and AuthorityAtListing and ListedIsProven and EntryIsNamed and EntryHoldsCheckedBytes and HitReturnsItsOwnBytes
    and OneCommandAClaim and PlaceWaitsForTerminals and PacketWaitsForBothHands and HandedOutIsUnnamed
    and FailedCheckEndsUpload

  /// A write of the first upload's first piece is under way with its T unread.
  def under: bool = pending(command(1, 0)) and not(piece(1, 0).passed)
  /// A fill that ends well, and the same entry behind a crash.
  val witnessPublished = st.index.contains(1) and hit(1)
  val witnessRecovered = st.tenure == 2 and st.index.contains(1) and hit(1)
  val witnessLandedUnchecked = isOpen(1) and not(piece(1, 0).passed) and command(1, 0).step == "done"
  /// The places come back with an altered body on them.
  val witnessAlteredGivenBack = serving and upload(1).stage == "gone" and st.pages.get(at(1, 0)).body == ALTERED
  val witnessRekeyedBetweenTags = under and isOpen(1) and upload(1).moved == "key"
  val witnessRevokedBetweenTags = under and isOpen(1) and upload(1).moved == "record"
  val witnessLostBetweenTags = under and isOpen(1) and not(st.owned)
  /// The upload is cancelled while both hands hold its packet.
  val witnessCancelledBetweenTags = under and upload(1).stage == "ended" and checking(st, (1, 0))
  /// The authority is gone while a submit waits for its repeat.
  val witnessMovedBeforeRepeat = piece(1, 0).tried and not(stands(1))
  /// The drive holds no object that this tenure knows, and every unit waits: for the tenure's own suffix, or for its
  /// Publish alone.
  val witnessHeldForItsSuffix = serving and st.holders == Set() and not(opened) and not(st.holed)
  val witnessHeldForItsPublish = serving and st.holders == Set() and opened and st.holed
  /// The removal of an object is behind its flush, and its units wait for the certified end.
  val witnessHeldForTheEnd = serving and st.holders.contains(OLD) and removalEnd(OLD) > certain
    and removalEnd(OLD) <= st.flushed
  /// The first page is in the last piece's command with a T unread.
  val witnessBesideUnchecked = command(1, FIRST).beside == 1 and FRAGS.exists(f => not(piece(1, f).passed))
  /// With `BESIDE`, a fill that checks first sends its first page in a command of its own.
  val witnessBesideFellBack = pending(command(1, FIRST)) and command(1, FIRST).beside == NONE
  /// The pass over a body of the first upload is still to be read when the second one holds the place.
  val witnessPassOutlivesUpload = piece(2, 0).claimed and st.passes.exists(p => p.id == 1)
  /// A tenure fills behind its own suffix while the record still names an earlier tenure's checkpoint.
  val witnessHeadedInherited = st.tenure == 2 and st.record.by == 1 and pending(command(1, FIRST))
  /// The answered Publish of this tenure keeps the suffix of an earlier one.
  val witnessPublishKeepsASuffix = serving and st.record.by == st.tenure
    and st.record.suffixes.exists(s => s != st.tenure)
  /// The own suffix stands behind an end that the opening raised: an owner's own write raises an end over a removal
  /// alone, and a Publish of the first tenure moves the cut to that end.
  val witnessOpenedBehindARaise = st.tenure == 2 and opened and st.record.by == 1 and st.record.cut == 0
    and st.record.ends.get(1) > 0 and st.log.indices().forall(i => st.log[i].remove == NONE)

  action step = any {
    nondet u = 1.to(FILLS).oneOf()
    nondet f = FRAGS.oneOf()
    any {
      receive(sentFrame(u, f)),
      receive(alteredHeader(u, f)),
      receive(alteredBody(u, f)),
      receive(wrongWord(u, f)),
      resend(sentFrame(u, f)),
      resend(alteredHeader(u, f)),
      resend(alteredBody(u, f)),
      resend(wrongWord(u, f)),
    },
    nondet u = 1.to(FILLS).oneOf()
    nondet shift = shifts(u).oneOf()
    nondet ahead = (if (BESIDE) Set(true, false) else Set(true)).oneOf()
    begin(u, shift, ahead),
    nondet u = 1.to(FILLS).oneOf()
    nondet f = FRAGS.oneOf()
    nondet tag = Set(true, false).oneOf()
    any {submit(u, f), refuse(u, f), settle(u, f, tag), acknowledge(u, f)},
    nondet u = 1.to(FILLS).oneOf()
    nondet p = PARTS.oneOf()
    any {land(u, p, false), terminal(u, p), failed(u, p)},
    nondet u = 1.to(FILLS).oneOf()
    any {firstPage(u), publish(u), end(u), giveBack(u)},
    nondet o = OBJECTS.oneOf()
    any {evict(o), leave(o), reuse(o)},
    nondet landed = st.flushed.to(st.log.length()).oneOf()
    nondet taken = Set(true, false).oneOf()
    nondet lost = cachedPages.powerset().oneOf()
    cease(landed, taken, lost),
    nondet damaged = st.record.rows.powerset().oneOf()
    nondet one = tailsOf(1).oneOf()
    nondet two = tailsOf(2).oneOf()
    recover(damaged, one, two),
    nondet kept = st.record.suffixes.exclude(Set(st.tenure)).powerset().oneOf()
    askPublish(kept),
    writeBlock, flushLog, askEnd, openLog, answer, rekey, revoke, lose, crash,
  }
}
