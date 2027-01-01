/// One generation of a shard that two hosts own in turn, beside the step that seals coverage page 0 for the next
/// generation. Host 0 is the owner the generation's flip named, and host 1 its standby. A takeover makes host 1 the
/// owner within the generation. The seal stands above every session of the generation, so an owner behind it fences
/// no page.
///
/// A write commits only where its record stands as the writer read it. Every read and every write is one action, so
/// each can wait while every other process runs, and a write can commit with its reply lost.
module overtaken {
  /// Whether the step ends at a shard read that shows a standby, ahead of its write of page 0.
  const GUARD: bool
  /// Whether a designation requires a fence of page 0 by a session of the record's generation.
  const RULE: bool
  /// Whether the record names host 1 its standby at the start.
  const NAMED: bool

  /// The shard record: its owner, its attempt `E` and whether it names host 1 the standby.
  type Record = {owner: int, e: int, standby: bool}
  /// One process: its next request, the attempt it carries, and whether the shard record and page 0 stand as it
  /// read them.
  type Proc = {pc: str, e: int, rec: bool, page: bool}
  /// `fence` is page 0's: 0 where no session of the generation fenced it, a session, or `SEAL`. `note` is the last
  /// action's outcome, which the witnesses read.
  type World = {rec: Record, fence: int, hosts: int -> Proc, loops: int -> Proc, naming: Proc, note: str}
  var w: World

  pure val HOSTS = Set(0, 1)
  pure val LOOPS = Set(0, 1)
  pure val ATTEMPTS = 3
  pure def session(e: int): int = 2 * e
  pure val SEAL = session(ATTEMPTS) + 2
  pure val IDLE: Proc = {pc: "idle", e: 0, rec: false, page: false}

  action init = w' = {
    rec: {owner: 0, e: 1, standby: NAMED}, fence: 0, hosts: HOSTS.mapBy(_ => IDLE),
    loops: LOOPS.mapBy(_ => IDLE), naming: IDLE, note: ""
  }

  /// `s` behind a committed write of the shard record or of page 0: every read of that record is out of date.
  pure def written(s: World, onPage: bool): World = {
    pure def stale(p: Proc): Proc = if (onPage) {...p, page: false} else {...p, rec: false}
    {...s, hosts: HOSTS.mapBy(h => stale(s.hosts.get(h))), loops: LOOPS.mapBy(l => stale(s.loops.get(l))),
      naming: stale(s.naming)}
  }
  def host(h: int, p: Proc, s: World): World = {...s, hosts: s.hosts.set(h, p)}
  def loop(l: int, p: Proc, s: World): World = {...s, loops: s.loops.set(l, p)}

  /// The host starts: an owner at the bump of its attempt, a named standby at its takeover.
  action start(h: int): bool = all {
    w.hosts.get(h).pc == "idle", w.rec.e < ATTEMPTS, w.rec.owner == h or (h == 1 and w.rec.standby),
    w' = host(h, {...IDLE, pc: if (w.rec.owner == h) "bump" else "take", e: w.rec.e, rec: true}, {...w, note: ""})
  }
  /// The bump or the takeover. Behind a refusal or a lost reply the host starts again.
  action own(h: int, reply: bool): bool = {
    val p = w.hosts.get(h)
    val taken = {owner: h, e: p.e + 1, standby: p.pc == "bump" and w.rec.standby}
    all {
      Set("bump", "take").contains(p.pc),
      w' = if (p.rec) host(h, if (reply) {...IDLE, pc: "page", e: p.e + 1} else IDLE,
          written({...w, rec: taken, note: ""}, false))
        else host(h, IDLE, {...w, note: ""})
    }
  }
  /// The owner reads page 0 and withdraws from a fence above its session.
  action look(h: int): bool = {
    val p = w.hosts.get(h)
    val newer = w.fence > session(p.e)
    all {
      p.pc == "page",
      w' = host(h, if (newer) IDLE else {...p, pc: "fence", page: true}, {...w, note: if (newer) "newer" else ""})
    }
  }
  action fence(h: int, reply: bool): bool = {
    val p = w.hosts.get(h)
    all {
      p.pc == "fence",
      w' = if (p.page) host(h, if (reply) {...IDLE, pc: "serve", e: p.e} else {...p, pc: "page", page: false},
          written({...w, fence: session(p.e), note: ""}, true))
        else host(h, {...p, pc: "page"}, {...w, note: ""})
    }
  }
  action crash(h: int): bool = all {
    w.hosts.get(h).pc != "idle", w' = host(h, IDLE, {...w, note: ""})
  }

  /// A designation of host 1 reads the record, then page 0, then writes the record.
  action designate: bool = {
    val n = w.naming
    val fenced = w.fence > 0 and w.fence <= session(w.rec.e)
    any {
      all {
        n.pc == "idle", w.rec.owner == 0, not(w.rec.standby),
        w' = {...w, naming: {...IDLE, pc: "page", rec: true}, note: ""}
      },
      all {
        n.pc == "page",
        w' = {...w, naming: if (not(RULE) or fenced) {...n, pc: "write"} else IDLE,
          note: if (RULE and w.fence == SEAL) "unnamed" else ""}
      },
      all {
        n.pc == "write",
        w' = if (n.rec) {...written({...w, rec: {...w.rec, standby: true}, note: ""}, false), naming: IDLE}
          else {...w, naming: IDLE, note: ""}
      }
    }
  }

  /// The survey starts the step for host 0's tenure. The step reads page 0, then the record, then writes page 0.
  action seal(l: int): bool = {
    val p = w.loops.get(l)
    val stands = w.rec.owner == 0 and w.rec.e == p.e
    val stopped = GUARD and w.rec.standby
    any {
      all {p.pc == "idle", w.rec.owner == 0, w' = loop(l, {...IDLE, pc: "page", e: w.rec.e}, {...w, note: ""})},
      all {
        p.pc == "page",
        w' = loop(l, if (w.fence == 0) {...p, pc: "record", page: true} else IDLE, {...w, note: ""})
      },
      all {
        p.pc == "record",
        w' = loop(l, if (stands and not(stopped)) {...p, pc: "write"} else IDLE,
          {...w, note: if (stands and stopped) "standby" else ""})
      },
      all {
        p.pc == "write",
        w' = if (p.page) loop(l, IDLE, written({...w, fence: SEAL, note: "sealed"}, true))
          else loop(l, IDLE, {...w, note: "late"})
      }
    }
  }

  action step = {
    nondet h = HOSTS.oneOf()
    nondet reply = Set(false, true).oneOf()
    any {start(h), own(h, reply), look(h), fence(h, reply), crash(h), designate, seal(h)}
  }

  /// No seal stands over the generation of an owner that took the shard over.
  val OwnerAboveSeal = not(w.rec.owner == 1 and w.fence == SEAL)

  val witnessSealed = w.note == "sealed"
  val witnessStandbyStopsSeal = w.note == "standby"
  val witnessFenceRefusesSeal = w.note == "late" and w.rec.standby
  val witnessSealRefusesNaming = w.note == "unnamed"
  val witnessSuccessorServes = w.rec.owner == 1 and w.hosts.get(1).pc == "serve"
}
