------------------------------ MODULE LossFence ------------------------------
(***************************************************************************)
(* The loss flip of one shard from its displaced active volume to its      *)
(* verified spare, behind the loss fence of every zone reconciler. The     *)
(* shard record, the replacement receipt and the displaced volume's record *)
(* each take exact-version writes; a write conditioned on a read commits   *)
(* only where no write of that record landed since the read. The model     *)
(* holds no version numbers: each reader keeps whether its read is still   *)
(* current, and every committed write of a record makes every other read   *)
(* of it stale, which is the one comparison an exact write makes.          *)
(*                                                                         *)
(* Two loops fence the shard. Each survey stamps the return of the last    *)
(* survey's detach request and lists the displaced volume's attachments. A *)
(* survey that reaches the fence reads the witness (the shard, the receipt *)
(* and the displaced record's bound entries) and keeps it as the fence's;  *)
(* a wait ahead of the fence reads no witness and writes its barrier over  *)
(* the fence's stored one, over a witness read again where the stored one  *)
(* refuses, or over a witness read for that barrier alone where the loop   *)
(* holds no fence. A bound instance listed writes the shard record and the *)
(* receipt back unchanged at the witness's reads (the barrier) in a step   *)
(* behind the listing's, and that step ends the entries its batch names by *)
(* one write of the displaced record, which turns every other read of that *)
(* record stale and which a bound entry behind the witness refuses. One    *)
(* detach request for each bound instance follows                          *)
(* in a step of its own, each later one behind a reread of both records,   *)
(* in the barrier's tick or the next; the first survey after them stamps   *)
(* their return and writes the barrier again. A step that returns with no  *)
(* barrier leaves it to the post-pass. A hold writes the receipt, then the *)
(* shard record back, in two steps, and a survey that reads the receipt    *)
(* held leaves the hold's barrier to its tick's post-pass. A barrier       *)
(* refused at a moved version, or by a hold at the witness it would read,  *)
(* reads the shard record alone and writes it back at that read, in two    *)
(* steps, and the step ends there. A barrier attempt can commit nothing,   *)
(* and then leaves every parked commit as it stood. Two clean listings,    *)
(* the first one settle period behind the fence's origin and the second    *)
(* one settle period behind the first, admit the flip: it writes the       *)
(* displaced record (the mark) and sends the shard commit, which the store *)
(* applies at once or holds parked and applies later, conditioned on the   *)
(* witness's shard read alone. A binder records a standby entry on the     *)
(* displaced volume and writes the shard record back at its read, and its  *)
(* attach is admitted in a step of its own and takes effect at any step up *)
(* to a settle period behind that admission. The displaced owner can       *)
(* relist: the provider shows its instance again with no store write.      *)
(* Where a case allows it, a step can outlast its tick ahead of its        *)
(* witness's read or between that read and its barrier, and a fence made   *)
(* fresh, or made again over a moved version, holds its origin pending to  *)
(* its loop's next survey. A loop that reads the named spare's attaching   *)
(* host lost abandons the attempt: it retires the spare, writes the shard  *)
(* record and the receipt's next attempt, and every fence of the earlier   *)
(* attempt ends; the next attempt's spare stands on a live host behind a   *)
(* fence of its own.                                                       *)
(***************************************************************************)
EXTENDS Integers

CONSTANTS
    Loops,        \* the zone reconcilers that fence the shard
    Settle,       \* the settle period, in ticks
    MaxTime,      \* the last tick the clock reaches; it stays there
    MaxRelists,   \* relistings of the displaced owner's instance
    MaxRestarts,  \* restarts of a loop, over all loops
    Binders,      \* 1 where a binder records a standby entry, else 0
    Holds,        \* 1 where an operator's hold can latch the receipt, else 0
    Ends,         \* 1 where a peer ends an entry of the displaced record, else 0
    Turns,        \* 1 where the tick's evidence on the loss can turn, else 0
    Aheads,       \* 1 where a step can wait or return ahead of the fence for the spare, else 0
    Alarms,       \* 1 where a fence's bound can pass, else 0
    Floor,        \* the ticks a fence made fresh adds to its making survey's time
    Stalls,       \* 1 where a fence step can outlast its tick ahead of its barrier, else 0
    Lates,        \* 1 where a step can outlast its tick ahead of its witness's read, else 0
    Pends,        \* 1 where a fence made fresh or made again holds its origin pending, else 0
    Abandons      \* 1 where the named spare's host can be lost and its attempt abandoned, else 0

ASSUME /\ {Settle, MaxTime, MaxRelists, MaxRestarts, Ends, Floor} \subseteq Nat
       /\ {Binders, Holds, Turns, Aheads, Alarms, Stalls, Lates, Pends, Abandons} \subseteq {0, 1}

None == -1
Pending == -2
Times == None..MaxTime
Hosts == {"o", "b"}
Phases == {"idle", "read", "wrote", "back", "admitted", "landed", "done"}

Max(a, b) == IF a >= b THEN a ELSE b

VARIABLES
    now,       \* the survey clock, in ticks
    flipped,   \* the shard record names the spare active at the next generation
    rheld,     \* a hold has written the receipt held
    hback,     \* that hold owes its shard write-back
    att,       \* the hosts whose instance the displaced volume is attached to
    leaving,   \* the attached hosts whose requested detach has not taken effect
    relisted,  \* ghost: the attached hosts whose attachment is a relisting
    seen,      \* ghost: the attached hosts a listing showed before the flip, a committed shard write behind it
    open,      \* ghost: the attached hosts of a listing whose step ended with its barrier uncommitted
    relists,   \* relistings so far
    restarts,  \* restarts so far
    confirmed, \* the tick's evidence confirms the loss
    dent,      \* the hosts with a bound entry on the displaced record
    bph,       \* the binder's phase
    bcur,      \* the binder's shard read is current
    bdcur,     \* the binder's read of the displaced record is current
    bby,       \* the last tick in which the admitted attach can take effect, or None
    ends,      \* ends of an entry so far
    alarmed,   \* ghost: a loop raised the Fence alarm
    heldSend,  \* ghost: a barrier or a reread that read the receipt held let a detach out
    fwith,     \* ghost: the flip committed at the binder's shard read
    early,     \* ghost: the committed flip's first listing stands early
    pc,        \* each loop's place in its survey
    done,      \* each loop has surveyed in this tick
    held,      \* each loop holds a fence of the shard in memory
    cur,       \* each loop's stored witness read of the shard record is current
    rcur,      \* each loop's stored witness read of the receipt is current
    went,      \* each loop's stored witness's bound entries
    origin,    \* each fence's settle origin, or None
    kept,      \* each fence's first clean listing, or None, or Pending while its origin is
    sent,      \* each loop sent a detach in its last survey
    due,       \* each fence owes the barrier behind a stamped return
    past,      \* each fence's bound has passed since its start
    spast,     \* each loop's loss-stage bound has passed since the stage's start
    dmax,      \* ghost: the last detach any loop sent, or None
    pkOn,      \* each loop's shard commit is in flight
    pkCur,     \* that commit's condition, the witness's shard read, is current
    pkEarly,   \* ghost: that commit's first listing stood early
    own,       \* each loop holds in memory a detach it sent for the fence
    lst,       \* the hosts each loop's survey listing showed, until its barrier
    late,      \* the ticks since the survey each loop's step belongs to, 0 where it began in this tick,
               \* and behind the barrier of its detach requests the ticks since that barrier
    slost,     \* each loop's survey reads the named spare's attaching host lost
    abandoned, \* the attempts abandoned so far
    pkAt,      \* the attempt each loop's shard commit in flight was sent for
    pkLost,    \* ghost: that commit was sent while its loop read the spare's host lost
    flipAt,    \* ghost: the attempt the committed flip was sent for, or None
    flipLost,  \* ghost: the committed flip was sent while its loop read the spare's host lost
    behind     \* ghost: each fence's witness read follows a detach of a later tick than its survey

store == << flipped, rheld, hback, dent, ends >>
world == << now, att, leaving, relisted, seen, open, relists, restarts, confirmed >>
binder == << bph, bcur, bdcur, bby >>
ghosts == << alarmed, heldSend, fwith, early >>
loop == << pc, done, held, cur, rcur, went, origin, kept, sent, due, past, dmax, own, lst >>
commits == << pkOn, pkCur, pkEarly >>
next == << slost, abandoned, pkAt, pkLost, flipAt, flipLost, spast, late, behind >>
vars == << store, world, binder, ghosts, loop, commits, next >>

TypeOK ==
    /\ now \in 0..MaxTime
    /\ flipped \in BOOLEAN /\ rheld \in BOOLEAN /\ hback \in BOOLEAN
    /\ att \subseteq Hosts /\ leaving \subseteq att
    /\ relisted \subseteq att /\ seen \subseteq att /\ open \subseteq att
    /\ relists \in 0..MaxRelists /\ restarts \in 0..MaxRestarts
    /\ confirmed \in BOOLEAN
    /\ dent \subseteq Hosts /\ ends \in 0..Ends
    /\ bph \in Phases /\ bcur \in BOOLEAN /\ bdcur \in BOOLEAN
    /\ bby \in None..(MaxTime + Settle)
    /\ alarmed \in BOOLEAN /\ heldSend \in BOOLEAN
    /\ fwith \in BOOLEAN /\ early \in BOOLEAN
    /\ pc \in [Loops -> {"idle", "look", "held", "read", "bar", "rebar", "send", "again", "post"}]
    /\ done \in [Loops -> BOOLEAN] /\ held \in [Loops -> BOOLEAN]
    /\ cur \in [Loops -> BOOLEAN] /\ rcur \in [Loops -> BOOLEAN]
    /\ went \in [Loops -> SUBSET Hosts]
    /\ origin \in [Loops -> None..(MaxTime + Floor)] /\ kept \in [Loops -> Times \cup {Pending}]
    /\ sent \in [Loops -> BOOLEAN] /\ due \in [Loops -> BOOLEAN]
    /\ past \in [Loops -> BOOLEAN] /\ dmax \in Times /\ own \in [Loops -> BOOLEAN]
    /\ spast \in [Loops -> BOOLEAN]
    /\ lst \in [Loops -> SUBSET Hosts]
    /\ pkOn \in [Loops -> BOOLEAN] /\ pkCur \in [Loops -> BOOLEAN]
    /\ pkEarly \in [Loops -> BOOLEAN]
    /\ late \in [Loops -> 0..MaxTime]
    /\ slost \in [Loops -> BOOLEAN] /\ abandoned \in 0..Abandons
    /\ pkAt \in [Loops -> 0..Abandons] /\ pkLost \in [Loops -> BOOLEAN]
    /\ flipAt \in None..Abandons /\ flipLost \in BOOLEAN
    /\ behind \in [Loops -> BOOLEAN]

\* The displaced owner's entry is bound on the displaced record and its
\* instance is detached, the receipt records the spare as created and
\* unheld, and no loop has surveyed: the fence's stage stands in the store.
\* The owner's one relisting stands for an attachment the fence detaches.
Init ==
    /\ now = 0
    /\ flipped = FALSE /\ rheld = FALSE /\ hback = FALSE
    /\ att = {} /\ leaving = {} /\ relisted = {} /\ seen = {} /\ open = {}
    /\ relists = 0 /\ restarts = 0 /\ confirmed = TRUE
    /\ dent = {"o"} /\ ends = 0
    /\ bph = "idle" /\ bcur = FALSE /\ bdcur = FALSE /\ bby = None
    /\ alarmed = FALSE /\ heldSend = FALSE /\ fwith = FALSE /\ early = FALSE
    /\ pc = [l \in Loops |-> "idle"]
    /\ done = [l \in Loops |-> FALSE] /\ held = [l \in Loops |-> FALSE]
    /\ cur = [l \in Loops |-> FALSE] /\ rcur = [l \in Loops |-> FALSE]
    /\ went = [l \in Loops |-> {}]
    /\ origin = [l \in Loops |-> None] /\ kept = [l \in Loops |-> None]
    /\ sent = [l \in Loops |-> FALSE] /\ due = [l \in Loops |-> FALSE]
    /\ past = [l \in Loops |-> FALSE] /\ dmax = None /\ own = [l \in Loops |-> FALSE]
    /\ spast = [l \in Loops |-> FALSE]
    /\ lst = [l \in Loops |-> {}]
    /\ pkOn = [l \in Loops |-> FALSE] /\ pkCur = [l \in Loops |-> FALSE]
    /\ pkEarly = [l \in Loops |-> FALSE]
    /\ late = [l \in Loops |-> 0]
    /\ slost = [l \in Loops |-> FALSE] /\ abandoned = 0
    /\ pkAt = [l \in Loops |-> 0] /\ pkLost = [l \in Loops |-> FALSE]
    /\ flipAt = None /\ flipLost = FALSE
    /\ behind = [l \in Loops |-> FALSE]

\* A shard commit is in flight at a current read, so it can still land.
Parked == \E l \in Loops : pkOn[l] /\ pkCur[l]

\* A committed write of the shard record by loop `w`, or by no loop where
\* `w` is none of them: every other read of the record, each parked
\* commit's condition and the binder's read turn stale, and the writer's
\* witness takes the written version.
ShardWritten(w) ==
    /\ cur' = [l \in Loops |-> l = w]
    /\ pkCur' = [l \in Loops |-> FALSE]
    /\ bcur' = FALSE

\* A shard write ahead of the flip ends the window of every listing before
\* it, whichever writer commits it: each commit parked ahead of the write
\* refuses, and one parked behind it follows two clean listings that stand
\* behind the write.
Written(w) ==
    /\ ShardWritten(w)
    /\ seen' = IF flipped THEN seen ELSE seen \cup ((open \cup UNION {lst[l] : l \in Loops}) \cap att)
    /\ open' = {}

ReceiptWritten(w) == rcur' = [l \in Loops |-> l = w]

\* The barrier commits its receipt write-back, and so lets the detach go
\* out, only over a current witness and an unheld receipt.
BarReceipt(l) == cur[l] /\ rcur[l] /\ ~rheld

\* The barrier's two write-backs: the shard record at the witness's read,
\* then the receipt at the witness's read. The shard write-back commits only
\* where the witness's shard read is current, whatever the receipt holds.
Barred(l) ==
    /\ cur[l] /\ Written(l)
    /\ IF BarReceipt(l) THEN ReceiptWritten(l) ELSE UNCHANGED rcur

\* A barrier attempt that the store refuses, fails or leaves unknown commits
\* nothing: every parked commit stays as it stood.
Unbarred == UNCHANGED << cur, pkCur, bcur, rcur >>

\* The survey's end: the loop has surveyed in this tick.
Over(l) ==
    /\ pc' = [pc EXCEPT ![l] = "idle"]
    /\ done' = [done EXCEPT ![l] = TRUE]
    /\ lst' = [lst EXCEPT ![l] = {}]

\* The step raises Fence at the survey's end where `alarm` holds.
Closed(l, alarm) == Over(l) /\ alarmed' = (alarmed \/ alarm)

\* An overdue fence raises Fence where the step neither settles nor flips.
Ended(l, alarm) == Closed(l, alarm /\ past[l])

\* The end of a step that attempts no barrier. A step that owes none ends its
\* listing's window here. A step that owes one and omits it ends the window
\* here as well, so `FlipUnreachable` catches each control that omits one.
Shown(l) == seen' = (IF flipped THEN seen ELSE seen \cup (lst[l] \cap att)) /\ UNCHANGED open

\* A step whose barrier committed nothing leaves its listing's window open to
\* the next committed write of the shard record. The window can admit a commit
\* already parked; a flip sent later follows two clean listings behind it.
Missed(l) == open' = (IF Parked THEN open \cup (lst[l] \cap att) ELSE open) /\ UNCHANGED seen

\* The shard record's read behind a refused barrier (`Reconciler::hold_barrier`):
\* it reads that record alone, so it succeeds under a hold, and the write-back
\* follows in a step of its own (`Rewrite`). Until then `cur` holds whether
\* that read is current.
Rebarred(l) ==
    /\ pc' = [pc EXCEPT ![l] = "rebar"]
    /\ cur' = [cur EXCEPT ![l] = TRUE]
    /\ UNCHANGED << done, lst, seen, open, pkCur, bcur, rcur >>

\* The time of the survey loop `l`'s step belongs to.
At(l) == now - late[l]

Settled(l) == kept[l] \in Nat /\ At(l) >= kept[l] + Settle

\* The time of the last detach any loop sent is later than the time of the
\* survey loop `l`'s step belongs to.
Behind(l) == dmax > At(l)

\* The loss stage's bound has passed for loop `l` (FENCE-STAGE,
\* `ZoneLoop::stage_past`): a wait ahead of the fence and a return behind
\* the named spare raise Fence, whether or not the loop holds a fence.
StageAlarm(l) == spast[l]

Stamped(l) == IF sent[l] THEN Max(origin[l], now) ELSE origin[l]

\* The settle origin of the fence a step holds: a fence made fresh takes its
\* making survey's time plus a tick, as the loop's start floor does.
Made(l) == IF held[l] THEN origin[l] ELSE Max(origin[l], At(l) + Floor)

\* What a step that takes no first listing leaves in `kept`. A fence made
\* fresh holds its origin pending (`Fencing`'s `pending`): its witness can be
\* read later than its survey, behind a detach the survey's time precedes. It
\* keeps no first listing until the loop's next survey raises the origin
\* (`Look`).
Unkept(l) == IF kept[l] = Pending \/ (Pends = 1 /\ ~held[l]) THEN Pending ELSE None

\* The fences of the loops in `S` end at a step of loop `l`, each with all its
\* loop kept for it: the stored witness, the origin, the first listing, the
\* bound, the owed barrier and the memory of a detach. In the code they are
\* the fields of one `Fencing`, which `ZoneLoop::forget` removes whole at the
\* loop's first survey that reads another active volume or another attempt
\* (failover/zone_loop/actuate.rs, by `Fencing::stands` of
\* failover/zone_loop/reclaim.rs), and a restarted loop starts with
\* no fence (`ZoneLoop::new`, failover/zone_loop/mod.rs). Another loop in the middle
\* of its fence step keeps the entries it read for that step.
Dropped(l, S) ==
    LET ended(f, none) == [m \in Loops |-> IF m \in S THEN none ELSE f[m]]
    IN /\ held' = ended(held, FALSE)
       /\ went' = [m \in Loops |-> IF m \in S /\ (m = l \/ pc[m] \notin {"read", "bar", "rebar", "send", "again"})
                                  THEN {} ELSE went[m]]
       /\ origin' = ended(origin, None) /\ kept' = ended(kept, None)
       /\ sent' = ended(sent, FALSE) /\ due' = ended(due, FALSE)
       /\ past' = ended(past, FALSE) /\ own' = ended(own, FALSE)

\* A survey (`ZoneLoop::actuate` over the zone view): the stamp of the last
\* survey's detach request, whose return is this survey's time
\* (`Fencing::stamp`), and the survey's listing of the displaced volume, of
\* which any instance drops the first listing (SIGHTING-RESETS,
\* `ZoneLoop::forget_sighted`). The step behind it reads the listing and
\* writes the barrier it owes. A flipped shard reads Past and drops the
\* fence, and a receipt the survey reads held ends the step
\* (`ZoneLoop::replace`) and leaves the hold's barrier to the tick's post-pass
\* (`Post`), where a commit is parked for it to refuse. The model releases no
\* hold, so each later survey of the loop ends here and reads nothing of its
\* fence, which is dropped.
Look(l) ==
    /\ pc[l] = "idle" /\ ~done[l]
    /\ IF flipped \/ rheld
       THEN /\ Dropped(l, {l})
            /\ cur' = [cur EXCEPT ![l] = FALSE] /\ rcur' = [rcur EXCEPT ![l] = FALSE]
            /\ IF ~flipped /\ Parked
               THEN /\ pc' = [pc EXCEPT ![l] = "held"]
                    /\ lst' = [lst EXCEPT ![l] = att]
                    /\ UNCHANGED done
               ELSE /\ done' = [done EXCEPT ![l] = TRUE]
                    /\ UNCHANGED << pc, lst >>
       ELSE /\ pc' = [pc EXCEPT ![l] = "look"]
            /\ sent' = [sent EXCEPT ![l] = FALSE]
            /\ due' = [due EXCEPT ![l] = due[l] \/ sent[l]]
            /\ origin' = [origin EXCEPT ![l] = IF kept[l] = Pending THEN Max(Stamped(l), now + Floor) ELSE Stamped(l)]
            /\ lst' = [lst EXCEPT ![l] = att]
            /\ kept' = [kept EXCEPT ![l] = IF kept[l] = Pending \/ att # {} THEN None ELSE kept[l]]
            /\ UNCHANGED << done, held, cur, rcur, went, past, own >>
    /\ UNCHANGED << store, world, binder, ghosts, dmax, commits, next >>

\* The witness of a step that reaches the fence (`ZoneLoop::promote`, then
\* `Reconciler::witness` or `Reconciler::displacement`), read as the
\* fence's: one that differs from the fence's stored witness in a read
\* drops the first listing, and one whose shard read moved also raises the
\* origin to this survey's time plus a tick, the origin a fence made at
\* this survey takes (`ZoneLoop::fence_read` ahead of the owed barrier,
\* `ZoneLoop::fence`). A held receipt or a flipped shard refuses the read
\* and ends the step. The code reaches the fence on a confirmed loss alone;
\* the model goes on behind the loop's own detach too, a superset of the
\* code's flips.
Witness(l) ==
    /\ pc[l] = "look" /\ (confirmed \/ own[l])
    /\ IF flipped \/ rheld
       THEN /\ Ended(l, FALSE)
            /\ UNCHANGED << cur, rcur, went, origin, kept, behind >>
       ELSE LET renew == held[l] /\ (~cur[l] \/ ~rcur[l] \/ went[l] # dent)
                moved == held[l] /\ ~cur[l]
            IN /\ pc' = [pc EXCEPT ![l] = "read"]
               /\ cur' = [cur EXCEPT ![l] = TRUE]
               /\ rcur' = [rcur EXCEPT ![l] = TRUE]
               /\ went' = [went EXCEPT ![l] = dent]
               /\ origin' = [origin EXCEPT ![l] = IF moved THEN Max(origin[l], At(l) + Floor) ELSE origin[l]]
               /\ kept' = [kept EXCEPT ![l] = IF moved /\ Pends = 1 THEN Pending ELSE IF renew THEN None ELSE kept[l]]
               /\ behind' = [behind EXCEPT ![l] = IF held[l] /\ ~moved THEN behind[l] ELSE Behind(l)]
               /\ UNCHANGED << done, alarmed, lst >>
    /\ UNCHANGED << store, world, binder, heldSend, fwith, early >>
    /\ UNCHANGED << held, sent, due, past, dmax, own, commits >>
    /\ UNCHANGED << slost, abandoned, pkAt, pkLost, flipAt, flipLost, spast, late >>

\* The bound entries a wait's barrier tests a listing against: the fence's
\* stored witness while the loop holds a fence (`ZoneLoop::fence_sighted`),
\* and otherwise a witness read for that barrier alone (`ZoneLoop::sighting`).
Seen(l) == IF held[l] THEN went[l] ELSE dent

\* The survey listed an instance those entries hold, so the step owes the
\* barrier.
Owes(l) == lst[l] \cap Seen(l) # {}

\* The barrier over the fence's stored witness refuses, `Conflict`, where the
\* shard record moved since that witness or its receipt read did and reads
\* unheld, and the wait then writes it over a witness read again; a held
\* receipt refuses that read, and the barrier over the stored witness with
\* `Held` behind its shard write-back.
Again(l) == held[l] /\ ~(cur[l] /\ (rcur[l] \/ rheld))

\* A held receipt refuses a wait's barrier where no stored witness stands to
\* write over: the witness read for the barrier, or read again, refuses
\* `Held`, and nothing is written in the step.
Refused(l) == rheld /\ ~(held[l] /\ ~Again(l))

\* A wait's barrier (`ZoneLoop::sighting_bar`) that no hold refuses: the
\* shard record's write-back commits, at the stored witness's read or at
\* the read taken again, and the receipt's commits where the receipt reads
\* unheld and pays the barrier a stamped return owes. The fence the loop holds
\* or takes (`fenced`) stores the written versions, and the entries of a
\* witness read again. A witness read for the barrier alone is dropped:
\* `ZoneLoop::fence_barred` stores a barrier's versions in a standing fence
\* and starts none (failover/zone_loop/reclaim.rs).
Sight(l, fenced) ==
    LET w == IF fenced THEN l ELSE None
    IN /\ Written(w)
       /\ IF rheld THEN UNCHANGED rcur ELSE ReceiptWritten(w)
       /\ went' = [went EXCEPT ![l] = IF ~fenced THEN {} ELSE IF held[l] /\ ~Again(l) THEN went[l] ELSE dent]
       /\ due' = [due EXCEPT ![l] = due[l] /\ rheld]

\* A barrier written over a witness read again raises the fence's origin to
\* this survey's time plus a tick where its shard read moved.
Raised(l) == Again(l) /\ ~rheld

\* The barrier of a wait or of the post-pass over the survey's listing, which
\* the step writes where `owes` holds. An attempt that commits nothing leaves
\* the listing's window open (`Missed`). The unconfirmed wait takes a fence
\* where the loop holds none (`takes`), its witness read for it.
Sighted(l, owes, takes) ==
    LET made == IF takes THEN Made(l) ELSE origin[l]
    IN \/ /\ owes /\ ~Refused(l)
          /\ Sight(l, held[l] \/ takes)
          /\ kept' = [kept EXCEPT ![l] = IF Pends = 1 /\ (Raised(l) \/ (takes /\ ~held[l])) THEN Pending ELSE kept[l]]
          /\ origin' = [origin EXCEPT ![l] = IF Raised(l) THEN Max(origin[l], At(l) + Floor) ELSE made]
       \/ /\ IF owes THEN Missed(l) ELSE Shown(l)
          /\ kept' = [kept EXCEPT ![l] = IF takes /\ ~held[l] THEN Unkept(l) ELSE kept[l]]
          /\ origin' = [origin EXCEPT ![l] = made]
          /\ IF takes /\ ~held[l]
             THEN /\ cur' = [cur EXCEPT ![l] = TRUE]
                  /\ rcur' = [rcur EXCEPT ![l] = TRUE]
                  /\ went' = [went EXCEPT ![l] = dent]
                  /\ UNCHANGED << pkCur, bcur >>
             ELSE Unbarred /\ UNCHANGED went
          /\ UNCHANGED due

\* A wait's or the post-pass's barrier that a hold refuses at the witness it
\* would read: the step goes on to the shard record's own read and write-back.
Withheld(l, takes) ==
    /\ Owes(l) /\ Refused(l) /\ Rebarred(l)
    /\ went' = [went EXCEPT ![l] = IF takes THEN Seen(l) ELSE went[l]]
    /\ UNCHANGED << due, origin, kept >>

\* The unconfirmed wait (`ZoneLoop::fence_restaged`, then `fence_overdue`):
\* a loop that holds no fence of the shard takes one, its witness and its
\* bound from this survey, and an overdue fence raises Fence. An instance
\* the survey listed that the bound entries of `Seen` hold writes the
\* barrier (`ZoneLoop::barred`). A barrier written over a witness read
\* again raises the origin where its shard read moved
\* (`ZoneLoop::fence_read`). Behind the loop's own detach this wait is a
\* step of `Ahead`: the loop holds its fence, and the code raises Fence on
\* each such survey (`ZoneLoop::fence_detached`).
Wait(l) ==
    /\ pc[l] = "look" /\ ~confirmed /\ ~own[l] /\ ~slost[l]
    /\ held' = [m \in Loops |-> held[m] \/ m = l]
    /\ \/ Sighted(l, Owes(l), TRUE) /\ Ended(l, TRUE)
       \/ Withheld(l, TRUE) /\ alarmed' = (alarmed \/ past[l])
    /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << bph, bdcur, bby, heldSend, fwith, early >>
    /\ UNCHANGED << sent, past, dmax, own, pkOn, pkEarly, next >>

\* A wait of the step ahead of its fence for the spare's state or its host's
\* (`ZoneLoop::ahead_of_fence`) on a confirmed loss, or the unconfirmed wait
\* behind the loop's own detach, ahead of the barrier a stamped
\* return owes. An instance the survey listed that the bound entries of
\* `Seen` hold writes the barrier, over the fence the loop holds or over a
\* witness read for it alone where it holds none (`ZoneLoop::barred`,
\* SIGHTED-BARRIER), and the step takes no fence. Behind the loop's own
\* detach the wait raises Fence at once, an overdue fence over a listed
\* attachment raises it as well, and past the loss stage's bound the wait
\* raises it whether or not the loop holds a fence (`StageAlarm`).
Ahead(l) ==
    /\ Aheads = 1 /\ pc[l] = "look" /\ (confirmed \/ own[l]) /\ ~slost[l]
    /\ LET alarm == own[l] \/ (lst[l] # {} /\ past[l]) \/ StageAlarm(l)
       IN \/ Sighted(l, Owes(l), FALSE) /\ Closed(l, alarm)
          \/ Withheld(l, FALSE) /\ alarmed' = (alarmed \/ alarm)
    /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << bph, bdcur, bby, heldSend, fwith, early >>
    /\ UNCHANGED << held, sent, past, dmax, own, pkOn, pkEarly, next >>

\* A return of the step behind the named spare that writes no barrier in
\* the step (a layout refusal, a retired spare, the era's conflict, the
\* spare's own listing short of its host's instance, a planned host that
\* moved): the shard stays out of the tick's barriers, and the step takes no
\* fence. Behind the loop's own detach the return raises Fence at once, and
\* past the loss stage's bound it raises it whether or not the loop holds a
\* fence (`StageAlarm`).
Bare(l) ==
    /\ Aheads = 1 /\ pc[l] = "look" /\ (confirmed \/ own[l]) /\ ~slost[l]
    /\ pc' = [pc EXCEPT ![l] = "post"]
    /\ alarmed' = (alarmed \/ own[l] \/ StageAlarm(l))
    /\ UNCHANGED << store, world, binder, heldSend, fwith, early, commits, next >>
    /\ UNCHANGED << done, held, cur, rcur, went, origin, kept, sent, due, past, dmax, own, lst >>

\* The tick's post-pass behind its steps, on what the survey read: a shard no
\* step of the tick barred takes a wait's barrier over the survey's listing
\* (`ZoneLoop::unplanned_barriers`), and a shard whose receipt the survey read
\* held takes the hold's barrier, the shard record written back at a read of
\* its own (HOLD-BARRIER, `ZoneLoop::held_barriers`), in the two steps of a
\* refused barrier.
Post(l) ==
    /\ \/ /\ pc[l] = "post"
          /\ \/ Sighted(l, Owes(l), FALSE) /\ Ended(l, FALSE)
             \/ Withheld(l, FALSE) /\ UNCHANGED alarmed
       \/ /\ pc[l] = "held"
          /\ Rebarred(l) /\ UNCHANGED << alarmed, went, due, origin, kept >>
    /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << bph, bdcur, bby, heldSend, fwith, early >>
    /\ UNCHANGED << held, sent, past, dmax, own, pkOn, pkEarly, next >>

\* The barrier owed behind a stamped return (`ZoneLoop::fence_bar_due`,
\* then `Reconciler::bar`), ahead of the fence step of the same survey. A
\* barrier that commits renews the fence over its own writes, which raise
\* no origin and drop the first listing; one that commits no receipt
\* write-back, or nothing, ends the survey, and one refused at a moved version
\* goes on to `Rebar`.
Bar(l) ==
    /\ pc[l] = "read" /\ due[l] /\ ~slost[l] /\ cur[l]
    /\ held' = [held EXCEPT ![l] = TRUE]
    /\ \/ /\ Barred(l) /\ BarReceipt(l)
          /\ due' = [due EXCEPT ![l] = FALSE]
          /\ kept' = [kept EXCEPT ![l] = Unkept(l)]
          /\ UNCHANGED << pc, done, alarmed, lst >>
       \/ /\ \/ Barred(l) /\ ~BarReceipt(l)
             \/ Unbarred /\ Missed(l)
          /\ Ended(l, TRUE)
          /\ UNCHANGED << due, kept >>
    /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << bph, bdcur, bby, heldSend, fwith, early >>
    /\ UNCHANGED << went, origin, sent, past, dmax, own, pkOn, pkEarly, next >>

\* The fence step's listing (`ZoneLoop::fence`, behind its fresh listing of
\* the displaced volume and the survey's rows of it) that shows an instance
\* the witness binds, beside a readable instance it binds no entry for or
\* none: the fence drops its first listing, and the barrier behind the
\* listing follows.
Listed(l) ==
    /\ pc[l] = "read" /\ ~due[l] /\ ~slost[l]
    /\ (att \cup lst[l]) \cap went[l] # {}
    /\ pc' = [pc EXCEPT ![l] = "bar"]
    /\ lst' = [lst EXCEPT ![l] = att \cup lst[l]]
    /\ held' = [held EXCEPT ![l] = TRUE]
    /\ origin' = [origin EXCEPT ![l] = Made(l)]
    /\ kept' = [kept EXCEPT ![l] = Unkept(l)]
    /\ UNCHANGED << store, world, binder, ghosts, commits, next >>
    /\ UNCHANGED << done, cur, rcur, went, sent, due, past, dmax, own >>

\* The barrier behind the fence's listing (the `Listed` and `Mixed` paths of
\* `ZoneLoop::promote`): the shard record and then the receipt written back
\* at the witness's reads. Behind acknowledged write-backs over a listing of
\* bound instances alone, the detach request follows; a listing that also
\* shows an instance the witness binds no entry for alarms Foreign behind
\* the barrier and sends nothing. A receipt write-back a hold refuses follows
\* the committed shard write-back, which ends the listing's window. A shard
\* write-back refused at a moved version goes on to `Rebar`; one that fails or
\* stays unknown leaves the window open. The requests' ticks count from the
\* barrier (`late`). Behind the acknowledged write-backs and ahead of the
\* first request, the batch ends the entries it names by one exact-version
\* write of the displaced record at the witness's read
\* (`Reconciler::end_named`): the write keeps the entries bound and turns
\* every other read of that record stale, as `End` does. Where the record
\* holds a bound entry that the witness lacks, a binder's since the witness,
\* the write is refused and the step ends with its barrier written and no
\* request.
Detach(l) ==
    /\ pc[l] = "bar" /\ cur[l]
    /\ \/ /\ Barred(l)
          /\ IF BarReceipt(l) /\ lst[l] \subseteq went[l]
             THEN IF went[l] = dent
                  THEN /\ pc' = [pc EXCEPT ![l] = "send"]
                       /\ heldSend' = (heldSend \/ rheld)
                       /\ late' = [late EXCEPT ![l] = 0] /\ bdcur' = FALSE
                       /\ UNCHANGED << done, lst, alarmed >>
                  ELSE /\ Ended(l, TRUE)
                       /\ UNCHANGED << heldSend, late, bdcur >>
             ELSE /\ Ended(l, lst[l] \subseteq went[l])
                  /\ UNCHANGED << heldSend, late, bdcur >>
       \/ /\ Unbarred /\ Missed(l) /\ UNCHANGED << heldSend, late, bdcur >>
          /\ Ended(l, lst[l] \subseteq went[l])
    /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << bph, bby, fwith, early >>
    /\ UNCHANGED << held, went, origin, kept, sent, due, past, dmax, own, pkOn, pkEarly >>
    /\ UNCHANGED << slost, abandoned, pkAt, pkLost, flipAt, flipLost, spast, behind >>

\* A barrier of the fence step refused at a version that moved since the
\* step's witness. That witness's read can precede the listing, so a commit
\* parked at the newer version can stand, and the shard record is read again
\* behind the listing.
Rebar(l) ==
    /\ pc[l] = "bar" \/ (pc[l] = "read" /\ due[l] /\ ~slost[l])
    /\ ~cur[l]
    /\ Rebarred(l)
    /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << binder, ghosts, pkOn, pkEarly, next >>
    /\ UNCHANGED << held, went, origin, kept, sent, due, past, dmax, own >>

\* The shard record written back at that read. A write-back that is refused,
\* fails or stays unknown commits nothing and leaves the listing's window open.
\* The step ends at either outcome with its detach unsent, its first listing
\* dropped and its flip unsent, and the fence's stored witness reads stale at
\* the next survey.
Rewrite(l) ==
    /\ pc[l] = "rebar"
    /\ \/ cur[l] /\ Written(None)
       \/ cur' = [cur EXCEPT ![l] = FALSE] /\ UNCHANGED << pkCur, bcur >> /\ Missed(l)
    /\ Ended(l, TRUE)
    /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << bph, bdcur, bby, heldSend, fwith, early >>
    /\ UNCHANGED << held, rcur, went, origin, kept, sent, due, past, dmax, own, pkOn, pkEarly, next >>

\* One detach request of the batch (`ZoneLoop::promote`'s loop over the due
\* bound instances the listing showed), the first behind the barrier's
\* acknowledged write-backs and each later one behind a reread (`Reread`):
\* the loop keeps the request in memory where it still holds the fence, which
\* an abandon between the barrier and the request has ended. A hold can latch
\* between the barrier or the reread and this request.
Send(l) ==
    /\ pc[l] = "send"
    /\ \E h \in lst[l] :
          /\ leaving' = leaving \cup ({h} \cap att)
          /\ IF lst[l] = {h}
             THEN Ended(l, TRUE)
             ELSE /\ pc' = [pc EXCEPT ![l] = "again"]
                  /\ lst' = [lst EXCEPT ![l] = lst[l] \ {h}]
                  /\ UNCHANGED << done, alarmed >>
    /\ sent' = [sent EXCEPT ![l] = held[l]]
    /\ dmax' = now
    /\ own' = [own EXCEPT ![l] = held[l]]
    /\ UNCHANGED << store, now, att, relisted, seen, open, relists, restarts, confirmed >>
    /\ UNCHANGED << binder, heldSend, fwith, early >>
    /\ UNCHANGED << held, cur, rcur, went, origin, kept, due, past, commits, next >>

\* The reread ahead of each later request of the batch
\* (`Reconciler::barred_stands`): the receipt and then the shard record, each
\* still at the version the barrier wrote, let one more request out, and a
\* record that moved stops the batch.
Reread(l) ==
    /\ pc[l] = "again"
    /\ IF cur[l] /\ rcur[l]
       THEN /\ pc' = [pc EXCEPT ![l] = "send"]
            /\ heldSend' = (heldSend \/ rheld)
            /\ UNCHANGED << done, lst, alarmed >>
       ELSE /\ Ended(l, TRUE)
            /\ UNCHANGED heldSend
    /\ UNCHANGED << store, world, binder, fwith, early, commits, next >>
    /\ UNCHANGED << held, cur, rcur, went, origin, kept, sent, due, past, dmax, own >>

\* A listing that shows only instances the witness binds no entry for
\* alarms Foreign and drops the first listing; the step sends nothing.
Foreign(l) ==
    /\ pc[l] = "read" /\ ~due[l] /\ ~slost[l]
    /\ att \cup lst[l] # {} /\ (att \cup lst[l]) \cap went[l] = {}
    /\ held' = [held EXCEPT ![l] = TRUE]
    /\ origin' = [origin EXCEPT ![l] = Made(l)]
    /\ kept' = [kept EXCEPT ![l] = Unkept(l)]
    /\ Ended(l, FALSE)
    /\ UNCHANGED << store, world, binder, heldSend, fwith, early >>
    /\ UNCHANGED << cur, rcur, went, sent, due, past, dmax, own, commits, next >>

\* A clean listing short of the flip: the first listing where it stands a
\* settle period behind the fence's origin, and otherwise the fence settles.
Keep(l) ==
    /\ pc[l] = "read" /\ ~due[l] /\ ~slost[l]
    /\ att \cup lst[l] = {} /\ ~Settled(l)
    /\ held' = [held EXCEPT ![l] = TRUE]
    /\ origin' = [origin EXCEPT ![l] = Made(l)]
    /\ kept' = [kept EXCEPT ![l] =
                    IF Unkept(l) = Pending THEN Pending
                    ELSE IF kept[l] = None /\ At(l) >= Made(l) + Settle THEN At(l) ELSE kept[l]]
    /\ Ended(l, FALSE)
    /\ UNCHANGED << store, world, binder, heldSend, fwith, early >>
    /\ UNCHANGED << cur, rcur, went, sent, due, past, dmax, own, commits, next >>

\* The second clean listing, a settle period behind the first
\* (`Fenced::Settled`): `Reconciler::flip_to` refuses a shard or receipt
\* read that moved since the witness, a held receipt and bound entries
\* other than the witness's, and `flip_over` then writes the displaced
\* record (the mark) at its own read and sends the shard commit at the
\* witness's shard read. A refusal, and a commit of this loop's still in
\* flight at a current read, which stands for the repeated one, raise Fence
\* on an overdue fence.
Flip(l) ==
    /\ pc[l] = "read" /\ ~due[l]
    /\ att \cup lst[l] = {} /\ Settled(l) /\ ~slost[l]
    /\ held' = [held EXCEPT ![l] = TRUE]
    /\ IF cur[l] /\ rcur[l] /\ ~rheld /\ went[l] = dent /\ ~(pkOn[l] /\ pkCur[l])
       THEN /\ bdcur' = FALSE
            /\ pkOn' = [pkOn EXCEPT ![l] = TRUE]
            /\ pkCur' = [pkCur EXCEPT ![l] = TRUE]
            /\ pkEarly' = [pkEarly EXCEPT ![l] =
                               dmax # None /\ kept[l] < dmax + Settle]
            /\ pkAt' = [pkAt EXCEPT ![l] = abandoned]
            /\ pkLost' = [pkLost EXCEPT ![l] = slost[l]]
            /\ Ended(l, FALSE)
       ELSE /\ UNCHANGED << bdcur, commits, pkAt, pkLost >>
            /\ Ended(l, TRUE)
    /\ UNCHANGED << store, world, bph, bcur, bby, heldSend, fwith, early >>
    /\ UNCHANGED << slost, abandoned, flipAt, flipLost, spast, late, behind >>
    /\ UNCHANGED << cur, rcur, went, origin, kept, sent, due, past, dmax, own >>

\* The store applies a shard commit in flight (`Client::flip`): it commits
\* where its condition is current and refuses otherwise. The commit's ghosts
\* end with it, since no step reads them once it is out of flight.
Land(l) ==
    /\ pkOn[l]
    /\ pkOn' = [pkOn EXCEPT ![l] = FALSE]
    /\ pkEarly' = [pkEarly EXCEPT ![l] = FALSE]
    /\ pkAt' = [pkAt EXCEPT ![l] = 0] /\ pkLost' = [pkLost EXCEPT ![l] = FALSE]
    /\ IF pkCur[l]
       THEN /\ flipped' = TRUE
            /\ fwith' = bcur
            /\ early' = pkEarly[l]
            /\ flipAt' = pkAt[l]
            /\ flipLost' = pkLost[l]
            /\ ShardWritten(None)
       ELSE UNCHANGED << flipped, fwith, early, cur, pkCur, bcur, flipAt, flipLost >>
    /\ UNCHANGED << rheld, hback, dent, ends, world, bph, bdcur, bby, alarmed, heldSend >>
    /\ UNCHANGED << pc, done, held, rcur, went, origin, kept, sent, due, past, dmax, own, lst >>
    /\ UNCHANGED << slost, abandoned, spast, late, behind >>

\* `Reconciler::record_standby` of a peer: its reads of the displaced
\* record and of the shard record, which still names the displaced volume.
BRead ==
    /\ Binders = 1 /\ bph = "idle" /\ ~flipped
    /\ bph' = "read" /\ bcur' = TRUE /\ bdcur' = TRUE
    /\ UNCHANGED << bby, store, world, ghosts, loop, commits, next >>

\* Its exact-version write of the displaced record adds the standby's bound
\* entry; a refused one ends the step with no attach request. The write spends
\* the read it is conditioned on (`Reconciler::record_standby`,
\* failover/reconcile.rs), and the
\* step's end spends its read of the shard record.
BWrite ==
    /\ bph = "read"
    /\ bdcur' = FALSE
    /\ IF bdcur
       THEN bph' = "wrote" /\ dent' = dent \cup {"b"} /\ UNCHANGED bcur
       ELSE bph' = "done" /\ bcur' = FALSE /\ UNCHANGED dent
    /\ UNCHANGED << flipped, rheld, hback, ends, world, bby, ghosts, loop, commits, next >>

\* Its exact-version write-back of the shard record at its read; a refused
\* write-back returns Conflict and the binder sends no attach request.
BBack ==
    /\ bph = "wrote"
    /\ IF bcur
       THEN /\ bph' = "back"
            /\ Written(None)
       ELSE /\ bph' = "done"
            /\ UNCHANGED << cur, pkCur, bcur, seen, open >>
    /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << bdcur, bby, ghosts, pc, done, held, rcur, went >>
    /\ UNCHANGED << origin, kept, sent, due, past, dmax, own, lst, pkOn, pkEarly, next >>

\* The attach step's admission behind the recorded entry (`ZoneLoop::attach`):
\* its read of the shard record, which must still name the displaced volume
\* active, and of the spare, which the model admits beside a named spare and
\* the code refuses (SPARE-CLOSES-ATTACH). The admission follows the
\* write-back within that write-back's tick. The request behind it carries no
\* version condition.
BAdmit ==
    /\ bph = "back"
    /\ IF flipped
       THEN bph' = "done" /\ UNCHANGED bby
       ELSE bph' = "admitted" /\ bby' = now + Settle
    /\ UNCHANGED << store, world, bcur, bdcur, ghosts, loop, commits, next >>

\* The provider's attach of the standby takes effect at any step from its
\* admission to the end of the settle period behind it, whether or not a flip
\* has committed since (the settle premise: `detach_settle_us` covers the
\* landing delay of an earlier request).
BLand ==
    /\ bph = "admitted"
    /\ bph' = "landed" /\ bby' = None /\ att' = att \cup {"b"}
    /\ UNCHANGED << store, now, leaving, relisted, seen, open, relists, restarts, confirmed >>
    /\ UNCHANGED << bcur, bdcur, ghosts, loop, commits, next >>

\* A peer's `Reconciler::end` of a live entry: one exact-version write of
\* the displaced record, which keeps its entries bound, and a shard reread.
End ==
    /\ ends < Ends /\ ~flipped
    /\ ends' = ends + 1 /\ bdcur' = FALSE
    /\ UNCHANGED << flipped, rheld, hback, dent, world, bph, bcur, bby, ghosts, loop, commits, next >>

\* A hold's first write (`Reconciler::latch`): the receipt written held by an
\* exact-version write. The model releases no hold, so no flip is sent behind
\* this write: each later step ends at the held receipt
\* (the return of `ZoneLoop::replace` over a held receipt,
\* failover/zone_loop/replace.rs), and the fence's witness refuses
\* it (`Reconciler::witness`, failover/reconcile.rs). Only a flip's decision
\* reads the settle clock, a fence's origin and first listing (`ZoneLoop::fence`,
\* failover/zone_loop/reclaim.rs), so the clock and the
\* ghost of the last detach are dropped here, and with them all that a loop
\* between two surveys keeps for its fence, since its next survey reads the
\* receipt held.
Hold ==
    /\ Holds = 1 /\ ~rheld
    /\ rheld' = TRUE /\ hback' = TRUE /\ ReceiptWritten(None)
    /\ origin' = [l \in Loops |-> None] /\ kept' = [l \in Loops |-> None] /\ dmax' = None
    /\ LET idle(f, none) == [l \in Loops |-> IF pc[l] = "idle" THEN none ELSE f[l]]
       IN /\ held' = idle(held, FALSE) /\ cur' = idle(cur, FALSE) /\ went' = idle(went, {})
          /\ sent' = idle(sent, FALSE) /\ due' = idle(due, FALSE)
          /\ past' = idle(past, FALSE) /\ own' = idle(own, FALSE)
    /\ UNCHANGED << flipped, dent, ends, world, binder, ghosts >>
    /\ UNCHANGED << pc, done, lst, commits, next >>

\* The hold's second write (HOLD-BARRIER, `Reconciler::bar_hold`): the
\* shard record written back unchanged at a read taken behind the held
\* receipt. The hold latches here: every commit parked at an earlier shard
\* read refuses from this write on, and one that lands ahead of it commits.
HoldBack ==
    /\ hback
    /\ hback' = FALSE /\ Written(None)
    /\ UNCHANGED << flipped, rheld, dent, ends, now, att, leaving, relisted, relists, restarts, confirmed >>
    /\ UNCHANGED << bph, bdcur, bby, ghosts, pc, done, held, rcur, went >>
    /\ UNCHANGED << origin, kept, sent, due, past, dmax, own, lst, pkOn, pkEarly, next >>

\* The provider lists the displaced owner's instance on the volume again,
\* with no store write.
Relist ==
    /\ relists < MaxRelists /\ "o" \notin att
    /\ relists' = relists + 1
    /\ att' = att \cup {"o"} /\ relisted' = relisted \cup {"o"}
    /\ UNCHANGED << store, now, leaving, seen, open, restarts, confirmed, binder, ghosts, loop, commits, next >>

\* A requested detach takes effect.
Leave(h) ==
    /\ h \in leaving
    /\ att' = att \ {h} /\ leaving' = leaving \ {h}
    /\ relisted' = relisted \ {h} /\ seen' = seen \ {h}
    /\ open' = open \ {h}
    /\ UNCHANGED << store, now, relists, restarts, confirmed, binder, ghosts, loop, commits, next >>

\* The tick's evidence on the loss turns while the fence's stage stands, the
\* one stage whose steps read it.
Evidence ==
    /\ Turns = 1 /\ ~flipped /\ ~rheld
    /\ confirmed' = ~confirmed
    /\ UNCHANGED << store, now, att, leaving, relisted, seen, open, relists, restarts >>
    /\ UNCHANGED << binder, ghosts, loop, commits, next >>

\* A loop restarts between two surveys at which it owes no stamp and no
\* barrier, and keeps no fence, no detach and no count of the loss stage in
\* memory; a commit it sent stays in flight.
Restart(l) ==
    /\ restarts < MaxRestarts /\ pc[l] = "idle" /\ ~sent[l] /\ ~due[l]
    /\ restarts' = restarts + 1
    /\ Dropped(l, {l})
    /\ cur' = [cur EXCEPT ![l] = FALSE] /\ rcur' = [rcur EXCEPT ![l] = FALSE]
    /\ spast' = [spast EXCEPT ![l] = FALSE]
    /\ UNCHANGED << store, now, att, leaving, relisted, seen, open, relists, confirmed >>
    /\ UNCHANGED << binder, ghosts, pc, done, dmax, lst, commits >>
    /\ UNCHANGED << slost, abandoned, pkAt, pkLost, flipAt, flipLost, late, behind >>

\* The bound of `FENCE_PERIODS` settle periods passes for a held fence.
Elapse(l) ==
    /\ Alarms = 1 /\ held[l] /\ ~past[l]
    /\ past' = [past EXCEPT ![l] = TRUE]
    /\ UNCHANGED << store, world, binder, ghosts, commits, next >>
    /\ UNCHANGED << pc, done, held, cur, rcur, went, origin, kept, sent, due, dmax, own, lst >>

\* The loss stage's bound, `FENCE_PERIODS` settle periods from the loop's
\* first survey of the stage, passes for loop `l` while the stage stands,
\* whether or not the loop holds a fence (`ZoneLoop::keep_stages`,
\* `ZoneLoop::stage_past`).
Age(l) ==
    /\ Alarms = 1 /\ ~spast[l] /\ ~flipped /\ ~rheld
    /\ spast' = [spast EXCEPT ![l] = TRUE]
    /\ UNCHANGED << store, world, binder, ghosts, loop, commits >>
    /\ UNCHANGED << slost, abandoned, pkAt, pkLost, flipAt, flipLost, late, behind >>

\* The survey of a loop reads the named spare's attaching host lost
\* (`HostEvidence::Lost`), apart from what the other loops read; the next
\* attempt's spare stands on a live host.
SpareLost(l) ==
    /\ Abandons = 1 /\ abandoned < Abandons /\ pc[l] = "idle" /\ ~slost[l] /\ ~flipped /\ ~rheld
    /\ slost' = [slost EXCEPT ![l] = TRUE]
    /\ UNCHANGED << store, world, binder, ghosts, loop, commits >>
    /\ UNCHANGED << abandoned, pkAt, pkLost, flipAt, flipLost, spast, late, behind >>

\* The loops whose fence the abandon keeps across the attempt: none.
Carried(l) == {}

\* The writer the abandon's writes keep current: none, as no loop tells its
\* own writes of the abandon and the naming from a peer's barrier.
Writer(l) == IF l \in Carried(l) THEN l ELSE None

\* The abandon (`ZoneLoop::abandon` behind `spare_host_lost`): a loop whose
\* survey reads the named spare's host lost retires the spare, which writes
\* the shard record and the receipt back, and writes the receipt's next
\* attempt. Every read of either record turns stale, a commit in flight
\* among them, and every fence of the earlier attempt ends with its first
\* listing, its origin, its bound and its loop's memory of a detach, and
\* every loop's count of the loss stage starts again: the next attempt asks
\* the loss evidence again and takes a fence of its own.
\* Its spare is named on a live host. A held receipt or a committed flip
\* refuses the abandon, which writes nothing.
Abandon(l) ==
    /\ pc[l] \in {"look", "read"} /\ slost[l]
    /\ IF flipped \/ rheld
       THEN /\ Ended(l, FALSE)
            /\ UNCHANGED << store, world, binder, heldSend, fwith, early, held, cur, rcur, went >>
            /\ UNCHANGED << origin, kept, sent, due, past, dmax, own, commits, next >>
       ELSE /\ Written(Writer(l)) /\ ReceiptWritten(Writer(l))
            /\ Dropped(l, Loops \ Carried(l))
            /\ slost' = [m \in Loops |-> FALSE]
            /\ spast' = [m \in Loops |-> FALSE]
            /\ abandoned' = abandoned + 1
            /\ Ended(l, FALSE)
            /\ UNCHANGED << store, now, att, leaving, relisted, relists, restarts, confirmed >>
            /\ UNCHANGED << bph, bdcur, bby, heldSend, fwith, early, dmax >>
            /\ UNCHANGED << pkOn, pkEarly, pkAt, pkLost, flipAt, flipLost, late, behind >>

\* The next tick, once every loop has surveyed, the attach's admission has
\* followed the binder's write-back and an admitted attach has a tick left to
\* take effect in. One tick can pass between a barrier and the detach requests
\* behind it: `ZoneLoop::promote` starts each less than a tick past its
\* survey's time on the loop's clock (`Budget::in_tick`), and that time can cross
\* into the next tick. The clock stops at `MaxTime`, and surveys go on there.
Tick ==
    /\ \A l \in Loops : \/ done[l]
                        \/ Stalls = 1 /\ pc[l] \in {"read", "bar", "rebar"}
                        \/ Lates = 1 /\ pc[l] = "look"
                        \/ pc[l] \in {"send", "again"} /\ late[l] = 0
    /\ bph # "back" /\ ~(bph = "admitted" /\ now >= bby)
    /\ now' = IF now < MaxTime THEN now + 1 ELSE now
    /\ done' = [l \in Loops |-> FALSE]
    /\ UNCHANGED << store, att, leaving, relisted, seen, open, relists, restarts, confirmed >>
    /\ late' = [l \in Loops |-> IF done[l] THEN 0 ELSE late[l] + now' - now]
    /\ UNCHANGED << binder, ghosts, commits, slost, abandoned, pkAt, pkLost, flipAt, flipLost, spast, behind >>
    /\ UNCHANGED << pc, held, cur, rcur, went, origin, kept, sent, due, past, dmax, own, lst >>

Next ==
    \/ \E l \in Loops : Look(l) \/ Witness(l) \/ Wait(l) \/ Ahead(l) \/ Bare(l) \/ Post(l) \/ Bar(l)
                       \/ Listed(l) \/ Detach(l) \/ Rebar(l) \/ Rewrite(l) \/ Send(l) \/ Reread(l) \/ Foreign(l)
                       \/ Keep(l) \/ Flip(l)
                       \/ Land(l) \/ Restart(l) \/ Elapse(l) \/ Age(l) \/ SpareLost(l) \/ Abandon(l)
    \/ BRead \/ BWrite \/ BBack \/ BAdmit \/ BLand \/ End
    \/ Hold \/ HoldBack \/ Relist \/ Evidence \/ Tick
    \/ \E h \in Hosts : Leave(h)

Spec == Init /\ [][Next]_vars

\* The rest of a survey behind its start, whichever branch the evidence and
\* the listing select.
Survey(l) == Witness(l) \/ Wait(l) \/ Ahead(l) \/ Bare(l) \/ Post(l) \/ Bar(l) \/ Listed(l)
             \/ Detach(l) \/ Rebar(l) \/ Rewrite(l) \/ Send(l) \/ Reread(l) \/ Foreign(l) \/ Keep(l) \/ Flip(l) \/ Abandon(l)

\* Weak fairness for the start and the rest of every loop's survey, for the
\* fence's bound, the loss stage's bound and the clock, and for the
\* standby's attach admission and its effect; the loss evidence, the
\* provider, the store's commits, holds and restarts take no fairness.
FairSpec ==
    /\ Spec
    /\ \A l \in Loops : WF_vars(Look(l)) /\ WF_vars(Survey(l)) /\ WF_vars(Elapse(l)) /\ WF_vars(Age(l))
    /\ WF_vars(Tick) /\ WF_vars(BAdmit) /\ WF_vars(BLand)

-----------------------------------------------------------------------------
\* No flip commits while the displaced owner can reach its volume: once the
\* flip commits, every host attached to the displaced volume is a relisting
\* that no listing showed before the commit with a committed write of the
\* shard record behind it. A listing's window ends at the first such write; a
\* commit that lands ahead of it, whatever attempts committed nothing in
\* between, and a relisting the provider shows after every loop's last
\* listing, are the stated limits.
FlipUnreachable == flipped => att \subseteq (relisted \ seen)

\* A binder and a flip that read one shard version never both commit: the
\* flip commits at the binder's read only where the binder's write-back
\* refuses and it sends no attach.
BinderOrFlip == ~(flipped /\ fwith /\ bph \in {"back", "admitted", "landed"})

\* The committed flip's first listing stands at least a settle period behind
\* the start of every detach request any loop sent, and its second listing a
\* settle period behind the first. No bound holds from a request's start to its
\* effect at the provider.
FlipBehindDetaches == flipped => ~early

\* No detach goes out behind a barrier whose receipt write-back read the
\* receipt held, and no later request of a batch behind a reread that read it
\* held. A receipt written held behind that write-back or that reread and
\* ahead of the request is the stated limit.
DetachUnheld == ~heldSend

\* A batch's requests follow its write of the displaced record: the step that
\* lets the batch's first request out leaves no read of that record current,
\* so a standby's entry at a read ahead of the batch's end is refused.
BatchEndsEntries == [][\A l \in Loops : (pc[l] = "bar" /\ pc'[l] = "send") => ~bdcur']_vars

\* The receipt's attempt fences the abandoned spare: the committed flip is
\* one of the attempt the receipt stands at.
FlipOfAttempt == flipped => flipAt = abandoned

\* The flip names only a spare whose host its loop's survey read live.
FlipOnLive == ~flipLost

Safety == FlipUnreachable /\ BinderOrFlip /\ FlipBehindDetaches /\ DetachUnheld
          /\ FlipOfAttempt /\ FlipOnLive

\* While the fence's stage stands in the store, a loop raises Fence, or the
\* stage ends by the flip or a hold.
AlarmAtBound == (~flipped /\ ~rheld) ~> (flipped \/ rheld \/ alarmed)
=============================================================================
