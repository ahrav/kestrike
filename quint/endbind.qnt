/// The end of a live attach, the detach judge and the gone mark over one volume record whose entries bind
/// instances, one store request per step: two processes run `Reconciler::end_attach_bound`, with the instance the
/// caller's directory lists for the host or none, and `Reconciler::detachable` followed by
/// `Reconciler::release_attach`, with the request order of `failover/reconcile.rs`. An exact-version write commits
/// only at the version its operation read; a write's reply may be lost with or without its commit, and one write
/// may be held and delivered later. Any other writer proposes an instance for an entry (`bind`), and that write
/// commits only where the volume record's successor rule admits it (`VolumeRecord::succeeds`): the rule gives no
/// entry an instance that another attach or ended entry binds. The shard record keeps its value, host 1 as the owner
/// at `E = 1` and no standby, and its version moves at an end's write-back and at another writer's commit (`touch`).
module endbind {
  const BOUND: int
  /// The record the model starts on: 1 `stuck`, 2 `free`, 3 `stored`, 4 `ended` (`start`).
  const ROOT: int
  /// An entry of the volume record: its host, its kind (`attach`, `detach`, `ended` or `gone`) and the instance it
  /// binds, 0 for none. An entry's number is its place in the record.
  type Entry = {host: int, kind: str, inst: int}
  /// A process: its operation, the host and the directory's instance for it (0 for no row), its next request, the
  /// volume version and the shard version it read, the entry its write names with the kind and instance the write
  /// gives it, the instance its detach witness names, and its last result.
  type Proc = {op: str, h: int, lookup: int, pc: int, ver: int, sver: int, seq: int, kind: str, inst: int, wit: int,
    res: str}
  /// A held write: its operation, its record, the version it conditions on, and the entry, kind and instance it
  /// writes.
  type Held = {on: bool, op: str, key: str, expect: int, seq: int, kind: str, inst: int}
  type Event = {act: str, proc: int, op: str, h: int, lookup: int, key: str, res: str, seq: int, kind: str, inst: int}
  /// The store's volume record and its version, the shard record's version, the entries and the shard version before
  /// the last step, the processes, the held write and the last step's event.
  type State = {entries: List[Entry], ver: int, shard: int, was: List[Entry], swas: int, procs: int -> Proc, held: Held,
    ev: Event}
  var st: State
  var turn: int
  pure val PROCS = Set(0, 1)
  pure val OPS = Set("end", "gone")
  pure val HOSTS = Set(1, 2, 3)
  pure val LOOKUPS = Set(0, 1, 2, 3)
  pure val KINDS = Set("attach", "ended", "gone")
  pure val FAULTS = Set("commit", "lost", "hold")
  pure val OWNER = 1
  pure val IDLE: Proc =
    {op: "idle", h: 0, lookup: 0, pc: 0, ver: 0, sver: 0, seq: 0, kind: "", inst: 0, wit: 0, res: ""}
  pure val NOTHING: Held = {on: false, op: "", key: "", expect: 0, seq: 0, kind: "", inst: 0}
  pure def entry(host: int, kind: str, inst: int): Entry = {host: host, kind: kind, inst: inst}
  /// The record of each root. `stuck`: the owner's attach and host 2's bind their instances and host 3's binds
  /// none. `free`: host 2's gone entry binds instance 2 behind its later attach, which binds none, as host 3's
  /// does. `stored`, a record no end leaves: host 2's ended entry binds none, and host 3 holds an attach that
  /// binds none behind its own detach and a later attach that binds none. `ended`: `stuck` once host 2's entry
  /// ended as it stood.
  pure def start(root: int): List[Entry] =
    if (root == 1) List(entry(1, "attach", 1), entry(2, "attach", 2), entry(3, "attach", 0))
    else if (root == 2) List(entry(1, "attach", 1), entry(2, "gone", 2), entry(2, "attach", 0), entry(3, "attach", 0))
    else if (root == 3) List(entry(1, "attach", 1), entry(2, "ended", 0), entry(3, "attach", 0), entry(3, "detach", 0),
      entry(3, "attach", 0))
    else List(entry(1, "attach", 1), entry(2, "ended", 2), entry(3, "attach", 0))
  pure def ended(p: Proc, res: str): Proc = {...p, op: "idle", res: res}
  /// The number of the host's latest entry, -1 for a host with none.
  pure def latest(es: List[Entry], h: int): int =
    es.indices().filter(e => es[e].host == h).fold(-1, (last, e) => if (e > last) e else last)
  /// The number of the host's live attach: its latest entry where that entry is an attach, else -1.
  pure def live(es: List[Entry], h: int): int = {
    val last = latest(es, h)
    if (last >= 0 and es[last].kind == "attach") last else -1
  }
  /// Whether an attach or ended entry binds the instance. A gone entry's instance is free.
  pure def taken(es: List[Entry], inst: int): bool =
    es.indices().exists(e => es[e].inst == inst and (es[e].kind == "attach" or es[e].kind == "ended"))
  /// The number of the host's latest entry where a detach may take it, else -1: an ended entry that names an
  /// instance no other attach binds. No entry of the model holds a recorded pair.
  pure def detachable(es: List[Entry], h: int): int = {
    val last = latest(es, h)
    if (last < 0) -1
    else if (es[last].kind != "ended" or es[last].inst == 0) -1
    else if (es.indices().exists(e => e != last and es[e].inst == es[last].inst and es[e].kind == "attach")) -1
    else last
  }
  /// Whether the host's live attach binds no instance.
  pure def unbound(es: List[Entry], h: int): bool = if (live(es, h) < 0) false else es[live(es, h)].inst == 0
  /// The successor rule's one move: an entry takes its first instance while it is its host's live attach.
  pure def first(es: List[Entry], e: int): bool = es[e].inst == 0 and live(es, es[e].host) == e
  /// Whether an entry of kind `was` may hold `kind` in the next record: its kind stays, or moves from attach to
  /// ended or from ended to gone.
  pure def forward(was: str, kind: str): bool =
    was == kind or (was == "attach" and kind == "ended") or (was == "ended" and kind == "gone")
  /// The successor rule's instance clause over one entry's change: its instance stays, or is the first instance of
  /// its host's live attach and one that no attach or ended entry binds. A `bind` changes one entry, which binds
  /// none before it, so the record before the write holds every other binding of the successor.
  pure def follows(es: List[Entry], e: int, inst: int): bool =
    es[e].inst == inst or (first(es, e) and not(taken(es, inst)))
  /// Whether two attach or ended entries of the record bind one instance.
  pure def shared(es: List[Entry]): bool = es.indices().exists(e => and {
    es[e].inst != 0, es[e].kind == "attach" or es[e].kind == "ended",
    es.indices().exists(o => and {
      o != e, es[o].inst == es[e].inst, es[o].kind == "attach" or es[o].kind == "ended"
    })
  })
  /// The record the process's next request names. An end reads the volume record (0), reads the shard record (1),
  /// writes the volume record (2) and writes the shard record back (3). A gone mark reads the volume record for the
  /// detach witness (0), reads it again (1) and writes it (2).
  pure def key(p: Proc): str = if (p.op == "end" and (p.pc == 1 or p.pc == 3)) "shard" else "volume"
  /// Whether the process's next request is a write.
  pure def writes(p: Proc): bool = p.pc == 2 or p.pc == 3
  /// The write the process issues at its program counter.
  pure def write(p: Proc): Held =
    {on: true, op: p.op, key: key(p), expect: if (p.pc == 3) p.sver else p.ver, seq: p.seq, kind: p.kind, inst: p.inst}
  /// Whether the store admits the write: an exact write at its record's version.
  pure def lands(s: State, w: Held): bool = w.expect == (if (w.key == "shard") s.shard else s.ver)
  /// The store after the write commits. The shard write-back raises the shard record's version alone.
  pure def committed(s: State, w: Held): State =
    if (w.key == "shard") {...s, shard: s.shard + 1}
    else {...s, entries: s.entries.replaceAt(w.seq, {...s.entries[w.seq], kind: w.kind, inst: w.inst}), ver: s.ver + 1}
  /// The end after its volume read. `res` holds the refusal this read decides: a host whose latest entry is neither an
  /// attach nor ended (`nolive`), and a live attach that binds none where the directory lists no row for its host
  /// (`norow`) or where an attach or ended entry binds the instance it lists (`taken`). `kind` is `ended` for a live
  /// attach the end can write, with the instance the entry binds or, where it binds none, the directory's instance.
  pure def endReads(s: State, p: Proc): Proc = {
    val es = s.entries
    val last = latest(es, p.h)
    val seen = {...p, pc: 1, ver: s.ver}
    if (last < 0 or (es[last].kind != "attach" and es[last].kind != "ended")) {...seen, res: "nolive"}
    else if (es[last].kind == "ended") seen
    else if (es[last].inst != 0) {...seen, seq: last, kind: "ended", inst: es[last].inst}
    else if (p.lookup == 0) {...seen, res: "norow"}
    else if (taken(es, p.lookup)) {...seen, res: "taken"}
    else {...seen, seq: last, kind: "ended", inst: p.lookup}
  }
  /// The end after its shard read, which gives the host's role and the version the write-back expects. The owner's live
  /// attach refuses `named` ahead of any refusal the volume read decided. An ended entry goes to the write-back.
  pure def endJudges(s: State, p: Proc): Proc = {
    val read = {...p, sver: s.shard}
    if (p.h == OWNER and (p.kind != "" or p.res == "norow" or p.res == "taken")) ended(read, "named")
    else if (p.res != "") ended(read, p.res)
    else if (p.kind == "") {...read, pc: 3}
    else {...read, pc: 2}
  }
  /// The gone mark after a volume read. The first read gives the detach witness or refuses (`nowitness`). The
  /// second returns over the witnessed entry gone (`found`), refuses where the entry no longer takes a detach or
  /// names another instance than the witness (`moved`), and goes to the write otherwise.
  pure def goneReads(s: State, p: Proc): Proc = {
    val es = s.entries
    val ready = detachable(es, p.h)
    if (p.pc == 0) (if (ready < 0) ended(p, "nowitness") else {...p, pc: 1, seq: ready, wit: es[ready].inst})
    else if (es[p.seq].kind == "gone" and es[p.seq].inst == p.wit) ended(p, "found")
    else if (ready != p.seq) ended(p, "moved")
    else if (es[ready].inst != p.wit) ended(p, "moved")
    else {...p, pc: 2, ver: s.ver, kind: "gone", inst: es[ready].inst}
  }
  /// The process after its next read returns the record the store holds.
  pure def reads(s: State, p: Proc): Proc =
    if (p.op == "gone") goneReads(s, p)
    else if (p.pc == 0) endReads(s, p)
    else endJudges(s, p)
  /// The process after its acknowledged write. An end's write-back returns `ended` behind its volume write and
  /// `found` over an entry it found ended.
  pure def acknowledged(p: Proc): Proc =
    if (p.op == "gone") ended(p, "gone")
    else if (p.pc == 2) {...p, pc: 3}
    else ended(p, if (p.kind == "ended") "ended" else "found")
  /// The process after the store refuses its write at a moved version.
  pure def refused(p: Proc): Proc = ended(p, if (p.pc == 3) "conflict" else "condition")
  pure def event(act: str, proc: int, p: Proc, name: str, res: str): Event =
    {act: act, proc: proc, op: p.op, h: p.h, lookup: p.lookup, key: name, res: res, seq: 0, kind: "", inst: 0}
  action init = all {
    st' = {entries: start(ROOT), ver: 1, shard: 1, was: start(ROOT), swas: 1, procs: PROCS.mapBy(_ => IDLE),
      held: NOTHING, ev: event("init", 0, IDLE, "", "")},
    turn' = 0
  }
  action count = all {turn < BOUND, turn' = turn + 1}
  /// A caller starts an operation on an idle process: the end of host `h`'s latest entry with the instance
  /// `lookup` its directory lists for the host, 0 for no row, or the gone mark of host `h`'s latest entry.
  action begin(p: int, op: str, h: int, lookup: int): bool = {
    val started = {...IDLE, op: op, h: h, lookup: if (op == "end") lookup else 0}
    all {count, st.procs.get(p).op == "idle",
      st' = {...st, was: st.entries, swas: st.shard, procs: st.procs.set(p, started),
        ev: event("begin", p, started, "", "")}
    }
  }
  /// The process's next request reaches the store and its reply returns.
  action request(p: int): bool = {
    val proc = st.procs.get(p)
    val w = write(proc)
    val after = if (not(writes(proc))) reads(st, proc)
      else if (lands(st, w)) acknowledged(proc)
      else refused(proc)
    val stored = if (writes(proc) and lands(st, w)) committed(st, w) else st
    all {count, proc.op != "idle",
      st' = {...stored, was: st.entries, swas: st.shard, procs: st.procs.set(p, after),
        ev: event(if (writes(proc)) "write" else "read", p, proc, key(proc), if (after.op == "idle") after.res else "")}
    }
  }
  /// The process's next write gets no reply: it commits, is lost, or is held; the operation ends unknown.
  action unknown(p: int, fault: str): bool = {
    val proc = st.procs.get(p)
    val w = write(proc)
    val stored = if (fault == "commit" and lands(st, w)) committed(st, w)
      else if (fault == "hold") {...st, held: w}
      else st
    all {count, proc.op != "idle", writes(proc), fault == "hold" implies not(st.held.on),
      st' = {...stored, was: st.entries, swas: st.shard, procs: st.procs.set(p, ended(proc, "unknown")),
        ev: event(fault, p, proc, key(proc), "unknown")}
    }
  }
  /// The held write reaches the store.
  action deliver = all {count, st.held.on,
    st' = {...(if (lands(st, st.held)) committed(st, st.held) else st), was: st.entries, swas: st.shard, held: NOTHING,
      ev: {...event("deliver", 0, IDLE, st.held.key, if (lands(st, st.held)) "committed" else "refused"), op: st.held.op}}
  }
  /// Another writer of the shard record commits a write that keeps the owner, the attempt and the standby.
  action touch = all {count,
    st' = {...st, shard: st.shard + 1, was: st.entries, swas: st.shard,
      ev: {...event("touch", 0, IDLE, "shard", ""), op: "touch"}}
  }
  /// A writer other than the end and the gone mark proposes the instance `inst` for entry `e`, in a write that
  /// keeps the entry's kind or moves it forward to `kind`. The write commits where the successor rule admits it.
  action bind(e: int, kind: str, inst: int): bool = {
    val admitted = follows(st.entries, e, inst)
    val w = {on: true, op: "bind", key: "volume", expect: st.ver, seq: e, kind: kind, inst: inst}
    val stored = if (admitted) committed(st, w) else st
    all {count, st.entries.indices().contains(e), st.entries[e].inst != inst, forward(st.entries[e].kind, kind),
      st' = {...stored, was: st.entries, swas: st.shard,
        ev: {act: "bind", proc: 0, op: "bind", h: st.entries[e].host, lookup: 0, key: "volume",
          res: if (admitted) "admitted" else "refused", seq: e, kind: kind, inst: inst}}
    }
  }
  /// END-BINDS: every entry an end leaves ended names an instance. The entries the root holds ended are a stored
  /// record's, which no end left.
  val EndBinds = st.entries.indices().forall(e =>
    (st.entries[e].kind == "ended" and start(ROOT)[e].kind != "ended") implies st.entries[e].inst != 0)
  /// An end gives an entry an instance only in the write that ends it.
  val BindsInTheEndingWrite = st.ev.op == "end" implies st.entries.indices().forall(e =>
    st.entries[e].inst != st.was[e].inst implies (st.was[e].kind == "attach" and st.entries[e].kind == "ended"))
  /// The instance an end binds is bound by no other attach or ended entry of the record its write lands on.
  val EndBindsAFreeInstance = st.ev.op == "end" implies st.entries.indices().forall(e =>
    st.entries[e].inst != st.was[e].inst implies not(st.entries.indices().exists(o => and {
      o != e, st.entries[o].inst == st.entries[e].inst, st.entries[o].kind == "attach" or st.entries[o].kind == "ended"
    })))
  /// The volume read of an end of a host other than the owner whose live attach binds no instance.
  val unboundRead = and {
    st.ev.act == "read", st.ev.op == "end", st.ev.key == "volume", st.ev.h != OWNER, unbound(st.was, st.ev.h)
  }
  /// The end of the last step holds a refusal, and the record stands as it was.
  val refusedThere = st.procs.get(st.ev.proc).res != "" and st.entries == st.was
  /// An end that holds a refusal reaches no write: its shard read ends it. An end writes the volume record for an
  /// attach it ends with a named instance, and the shard record behind an entry that reads ended or gone.
  val RefusedWritesNothing = PROCS.forall(p => {
    val proc = st.procs.get(p)
    val last = latest(st.entries, proc.h)
    proc.op == "end" implies and {
      proc.res != "" implies proc.pc == 1,
      proc.pc == 2 implies (proc.kind == "ended" and proc.inst != 0),
      proc.pc == 3 implies (last >= 0 and Set("ended", "gone").contains(st.entries[last].kind))
    }
  })
  /// With no row for the host, the end of an entry that binds none refuses and writes nothing.
  val NoRowRefuses = (unboundRead and st.ev.lookup == 0) implies refusedThere
  /// Where an attach or ended entry binds the instance the directory lists, the end of an entry that binds none
  /// refuses and writes nothing.
  val TakenRefuses = (unboundRead and st.ev.lookup != 0 and taken(st.was, st.ev.lookup)) implies refusedThere
  /// An entry the record holds ended or gone keeps the instance it holds, none included.
  val EndedTakesNone = st.entries.indices().forall(e =>
    (st.was[e].kind == "ended" or st.was[e].kind == "gone") implies st.entries[e].inst == st.was[e].inst)
  /// An attach that is not its host's live attach takes no instance.
  val NoLiveAttachTakesNone = st.entries.indices().forall(e =>
    (st.was[e].kind == "attach" and live(st.was, st.was[e].host) != e) implies st.entries[e].inst == st.was[e].inst)
  /// An entry that binds an instance keeps it.
  val BoundTakesNoSecond = st.entries.indices().forall(e =>
    st.was[e].inst != 0 implies st.entries[e].inst == st.was[e].inst)
  /// Every gone mark is written on an entry that names an instance. The entries the root holds gone are a stored
  /// record's.
  val GoneNamesItsInstance = st.entries.indices().forall(e =>
    (st.entries[e].kind == "gone" and start(ROOT)[e].kind != "gone") implies st.entries[e].inst != 0)
  /// No two attach or ended entries bind one instance, in every state reached from a root whose record held no
  /// such two.
  val OneEntryBindsAnInstance = not(shared(start(ROOT))) implies not(shared(st.entries))
  /// The entry a detach witness names stays as the witness left it until it is gone: no write gives an attach the
  /// witnessed instance or the entry another, and no step gives the host a later entry, so the gone mark's second
  /// read refuses over no moved entry.
  val WitnessHolds = not(st.ev.act == "read" and st.ev.op == "gone" and st.ev.res == "moved")
  /// An entry's kind stays, or moves from attach to ended or from ended to gone.
  val KindMovesForward = st.entries.indices().forall(e => or {
    st.entries[e].kind == st.was[e].kind,
    st.was[e].kind == "attach" and st.entries[e].kind == "ended",
    st.was[e].kind == "ended" and st.entries[e].kind == "gone"
  })
  /// An end returns `ended` or `found` in the step that commits its shard write-back at the version it read.
  val EndReturnsBehindItsWriteBack =
    (st.ev.op == "end" and Set("ended", "found").contains(st.ev.res)) implies and {
      st.ev.act == "write", st.ev.key == "shard", st.swas == st.procs.get(st.ev.proc).sver, st.shard == st.swas + 1
    }
  val safety = and {
    EndBinds, BindsInTheEndingWrite, EndBindsAFreeInstance, NoRowRefuses, TakenRefuses, EndedTakesNone,
    NoLiveAttachTakesNone, BoundTakesNoSecond, GoneNamesItsInstance, OneEntryBindsAnInstance, WitnessHolds,
    KindMovesForward, EndReturnsBehindItsWriteBack, RefusedWritesNothing
  }
  action step = any {
    nondet p = PROCS.oneOf()
    nondet op = OPS.oneOf()
    nondet h = HOSTS.oneOf()
    nondet lookup = LOOKUPS.oneOf()
    begin(p, op, h, lookup),
    nondet p = PROCS.oneOf()
    request(p),
    nondet p = PROCS.oneOf()
    nondet fault = FAULTS.oneOf()
    unknown(p, fault),
    deliver,
    touch,
    nondet e = st.entries.indices().oneOf()
    nondet kind = KINDS.oneOf()
    nondet inst = LOOKUPS.oneOf()
    bind(e, kind, inst),
  }
}
