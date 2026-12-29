/// Two incarnations of a single-reach owner share one controller. The lock
/// tracks process custody. A stop proof, a quiet proof or the disable in
/// the connect ends pending controller work.
module reopen {
  const BOUND: int
  pure val WINDOW = 3
  pure val HORIZON = 4
  pure val NONE = -1
  pure val FORMER = 1
  pure val NEXT = 2

  type S = {
    clock: int, lock: str, former: str, proof: str, oldWork: str,
    oldUntil: int, oldSent: int, oldReply: bool, lateReply: bool,
    recordE: int, next: str, ackE: int, nameE: int, newUntil: int,
    sentNewRead: bool, issued: bool, admitted: bool,
    badCustody: bool, badMedium: bool, badAuthority: bool
  }
  var s: S
  var turn: int

  action init = all {
    s' = {clock: 0, lock: "former", former: "running", proof: "none", oldWork: "unused",
      oldUntil: WINDOW, oldSent: NONE, oldReply: false, lateReply: false,
      recordE: FORMER, next: "idle", ackE: NONE, nameE: NONE, newUntil: NONE,
      sentNewRead: false, issued: false, admitted: false,
      badCustody: false, badMedium: false, badAuthority: false},
    turn' = 0
  }
  action moved(st: S): bool = all {turn < BOUND, turn' = turn + 1, s' = st}
  action tick = all {s.clock < HORIZON, moved({...s, clock: s.clock + 1})}
  val formerOpen = s.former == "running" and s.clock < s.oldUntil
  val newOpen = s.clock < s.newUntil

  action issueOld = all {formerOpen, s.oldWork == "unused", moved({...s, oldWork: "pending"})}
  action landOld = all {s.oldWork == "pending",
    moved({...s, oldWork: if (s.lock == "next") "landedAfterRelock" else "landed"})}
  action sendOld = all {s.former == "running", s.recordE == FORMER, s.oldSent == NONE,
    moved({...s, oldSent: s.clock})}
  action deliverOld = all {s.oldSent != NONE, not(s.oldReply), moved({...s,
    oldReply: true, lateReply: s.next == "recovering" and not(s.sentNewRead),
    oldUntil: if (s.former == "running") s.oldSent + WINDOW else s.oldUntil})}

  action beginStop = all {s.former == "running",
    moved({...s, former: "stopping", oldUntil: NONE})}
  pure def settled(work: str): str = if (work == "pending") "ended" else work
  action proveStop = all {s.former == "stopping",
    moved({...s, former: "stopped", proof: "stop", oldWork: settled(s.oldWork)})}
  action detach = all {s.former == "stopped",
    moved({...s, former: "detached", lock: "free"})}
  /// Process exit releases the lock and closes the window. The command can
  /// still land before a stop proof, a quiet proof or the disable
  /// in the connect ends it.
  action crash = all {s.lock == "former",
    moved({...s, former: "crashed", lock: "free", oldUntil: NONE})}
  action takeLock = all {s.lock == "free", s.next == "idle",
    moved({...s, lock: "next"})}
  action certifyQuiet = all {s.lock == "next", s.next == "idle", s.proof == "none",
    moved({...s, proof: "quiet", oldWork: settled(s.oldWork)})}
  action connect = all {s.lock == "next", s.next == "idle",
    moved({...s, next: "connected", oldWork: settled(s.oldWork)})}

  action sendBump = all {s.next == "connected", s.recordE == FORMER,
    moved({...s, next: "bumping"})}
  action commitBump = all {s.recordE == FORMER, Set("bumping", "unknown").contains(s.next),
    moved({...s, recordE: NEXT})}
  action loseBump = all {s.next == "bumping", moved({...s, next: "unknown"})}
  action acknowledgeBump = all {s.next == "bumping", s.recordE == NEXT,
    moved({...s, next: "acknowledged", ackE: NEXT})}
  action crossNew = all {s.next == "acknowledged", moved({...s, next: "recovering"})}
  action readNew(ok: bool): bool = all {s.next == "recovering", not(s.sentNewRead),
    moved({...s, sentNewRead: true, nameE: if (ok) s.recordE else NONE,
      newUntil: if (ok and s.recordE == NEXT) s.clock + WINDOW else NONE})}
  action serve = all {s.next == "recovering", newOpen, moved({...s, next: "serving"})}

  pure def unauthorised(st: S): bool =
    st.ackE != NEXT or st.nameE != NEXT or st.recordE != NEXT or st.clock >= st.newUntil
  action issueNew = all {Set("recovering", "serving").contains(s.next), newOpen, not(s.issued),
    moved({...s, issued: true, badMedium: s.oldWork == "pending",
      badAuthority: s.badAuthority or unauthorised(s)})}
  action admit = all {s.next == "serving", newOpen, not(s.admitted),
    moved({...s, admitted: true, badCustody: s.oldWork == "pending",
      badAuthority: s.badAuthority or unauthorised(s)})}

  action step = any {
    tick, issueOld, landOld, sendOld, deliverOld, beginStop, proveStop, detach, crash,
    takeLock, certifyQuiet, connect, sendBump, commitBump, loseBump, acknowledgeBump,
    crossNew, serve, issueNew, admit,
    { nondet ok = Set(true, false).oneOf(); readNew(ok) }
  }
  val afterCustody = not(s.badCustody)
  val mediumAfterCustody = not(s.badMedium)
  val ownWindow = not(s.badAuthority)
  val safety = afterCustody and mediumAfterCustody and ownWindow

  val witnessClean = s.former == "detached" and s.proof == "stop" and s.oldWork == "ended" and s.issued and s.admitted
  val witnessQuiet = s.former == "crashed" and s.proof == "quiet" and s.oldWork == "ended" and s.issued and s.admitted
  val witnessReset = s.former == "crashed" and s.proof == "none" and s.oldWork == "ended" and s.issued and s.admitted
  val witnessOldLanding = s.next == "idle" and s.proof == "none" and s.oldWork == "landedAfterRelock"
  val witnessLateReply = s.lateReply and not(s.sentNewRead) and not(newOpen)
  val witnessUnknownCommitted = s.next == "unknown" and s.recordE == NEXT
  val witnessUnknownUncommitted = s.next == "unknown" and s.recordE == FORMER
}
