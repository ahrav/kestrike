----------------------------- MODULE suffixClosed -----------------------------

EXTENDS Integers, Sequences, FiniteSets, TLC, Apalache, Variants

(*
  @type: (() => Int);
*)
BOUND == 12

(*
  @type: (() => { kind: Str, unit: Int });
*)
NO_CLAIM == [kind |-> "none", unit |-> 0]

(*
  @type: (() => Int);
*)
NO_RECORD == -1

(*
  @type: (() => Int);
*)
FOREIGN == -1

VARIABLE
  (*
    @type: Bool;
  *)
  closed

VARIABLE
  (*
    @type: Str;
  *)
  proof

VARIABLE
  (*
    @type: { kind: Str, unit: Int };
  *)
  claim

VARIABLE
  (*
    @type: Set({ id: Int, position: Int, unit: Int });
  *)
  retired

VARIABLE
  (*
    @type: Set({ bytes: Int, id: Int, session: Int, unit: Int });
  *)
  returned

VARIABLE
  (*
    @type: Set({ id: Int, session: Int });
  *)
  drained

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_turn

VARIABLE
  (*
    @type: Str;
  *)
  suffixClosed_S_phase

VARIABLE
  (*
    @type: Str;
  *)
  suffixClosed_S_ev

VARIABLE
  (*
    @type: <<Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Set(Int), Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Int, Int>>;
  *)
  suffixClosed_S_prior

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_live

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_held

VARIABLE
  (*
    @type: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_open

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_lsnHead

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_reserved

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_session

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_ever

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_nextId

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_capacity

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_start

VARIABLE
  (*
    @type: (Int -> { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixClosed_S_region

VARIABLE
  (*
    @type: Set({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixClosed_S_pending

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_replaced

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_certified

VARIABLE
  (*
    @type: Seq({ certified: Int, end: Int, session: Int, start: Int });
  *)
  suffixClosed_S_chain

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_owed

VARIABLE
  (*
    @type: (Int -> { ins: Set(Int), rem: Set(Int) });
  *)
  suffixClosed_S_applied

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_departed

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_origin

VARIABLE
  (*
    @type: Str;
  *)
  suffixClosed_S_ring

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_seenFloor

VARIABLE
  (*
    @type: Set({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixClosed_S_stray

VARIABLE
  (*
    @type: Set({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixClosed_S_hidden

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_askedCut

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_askedBase

VARIABLE
  (*
    @type: Bool;
  *)
  suffixClosed_S_askedRaises

VARIABLE
  (*
    @type: Bool;
  *)
  suffixClosed_S_askedLanded

VARIABLE
  (*
    @type: <<Int, Seq({ certified: Int, end: Int, session: Int, start: Int })>>;
  *)
  suffixClosed_S_damagedRead

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_cut

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_base

VARIABLE
  (*
    @type: Bool;
  *)
  suffixClosed_S_named

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_passCut

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_passBase

VARIABLE
  (*
    @type: (Int -> Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
  *)
  suffixClosed_S_liveAt

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_before

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_removedIds

VARIABLE
  (*
    @type: (Int -> <<Int, Int>>);
  *)
  suffixClosed_S_tombAt

VARIABLE
  (*
    @type: (Int -> Int);
  *)
  suffixClosed_S_insAt

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_damagedLsns

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_missed

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_gone

VARIABLE
  (*
    @type: Bool;
  *)
  suffixClosed_S_drainPublished

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_dropFloor

VARIABLE
  (*
    @type: <<Int, Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Seq({ certified: Int, end: Int, session: Int, start: Int }), Bool>>;
  *)
  suffixClosed_S_sealedRecord

VARIABLE
  (*
    @type: { certified: Int, cut: Int, head: Int, phase: Str };
  *)
  suffixClosed_S_drainLoss

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_recovered

VARIABLE
  (*
    @type: Bool;
  *)
  suffixClosed_S_damage

VARIABLE
  (*
    @type: Bool;
  *)
  suffixClosed_S_conflict

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_excludedIds

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_supersededIds

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixClosed_S_droppedIds

(*
  @type: (() => Int);
*)
suffixClosed_S_RESERVE == 3

(*
  @type: (() => Int);
*)
suffixClosed_S_J == 4

(*
  @type: (() => { command: Int, damaged: Bool, lsn: Int, recs: Seq(a), session: Int });
*)
suffixClosed_S_none ==
  [lsn |-> -1, session |-> 0, recs |-> <<>>, damaged |-> FALSE, command |-> -1]

VARIABLE
  (*
    @type: Int;
  *)
  suffixClosed_S_durable

VARIABLE
  (*
    @type: (Int -> Int);
  *)
  suffixClosed_S_payload

(*
  @type: (() => Set(Int));
*)
suffixClosed_S_UNITS == { 1, 2 }

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_durableLive

(*
  @type: (() => { certified: Int, cut: Int, head: Int, phase: Str });
*)
suffixClosed_S_noLoss == [phase |-> "", cut |-> 0, head |-> 0, certified |-> 0]

(*
  @type: ((Seq({ certified: Int, end: Int, session: Int, start: Int })) => { certified: Int, end: Int, session: Int, start: Int });
*)
suffixClosed_S_last(suffixClosed_S_sfxs_861) ==
  suffixClosed_S_sfxs_861[(Len(suffixClosed_S_sfxs_861) - 1 + 1)]

(*
  @type: ((Int, Int) => Int);
*)
suffixClosed_S_lower(suffixClosed_S_a_2391, suffixClosed_S_b_2391) ==
  IF suffixClosed_S_a_2391 < suffixClosed_S_b_2391
  THEN suffixClosed_S_a_2391
  ELSE suffixClosed_S_b_2391

(*
  @type: (() => Int);
*)
suffixClosed_S_UNCERTIFIED == 4

(*
  @type: (() => { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
*)
suffixClosed_S_noRec ==
  [kind |-> "",
    key |-> 0,
    unit |-> 0,
    id |-> 0,
    old |-> 0,
    oldUnit |-> 0,
    split |-> FALSE]

(*
  @type: (() => Int);
*)
suffixClosed_S_RUN == 2

(*
  @type: (() => Set(Int));
*)
suffixClosed_S_KEYS == { 1, 2 }

(*
  @type: (() => Int);
*)
turn == suffixClosed_S_turn

(*
  @type: (() => Bool);
*)
keepPass == proof' := proof /\ drained' := drained

(*
  @type: (() => Bool);
*)
keepUnits == retired' := retired /\ returned' := returned

(*
  @type: ((Str) => Bool);
*)
stepped(act_6537) ==
  suffixClosed_S_phase = "serving"
    /\ suffixClosed_S_turn < BOUND
    /\ suffixClosed_S_turn' := (suffixClosed_S_turn + 1)
    /\ suffixClosed_S_ev' := act_6537
    /\ suffixClosed_S_prior'
      := <<
        suffixClosed_S_live, suffixClosed_S_held, suffixClosed_S_open, suffixClosed_S_lsnHead,
        suffixClosed_S_reserved
      >>
    /\ suffixClosed_S_session' := suffixClosed_S_session
    /\ suffixClosed_S_ever' := suffixClosed_S_ever
    /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
    /\ suffixClosed_S_lsnHead' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_open' := suffixClosed_S_open
    /\ suffixClosed_S_reserved' := suffixClosed_S_reserved
    /\ suffixClosed_S_capacity' := suffixClosed_S_capacity
    /\ suffixClosed_S_start' := suffixClosed_S_start
    /\ suffixClosed_S_region' := suffixClosed_S_region
    /\ suffixClosed_S_pending' := suffixClosed_S_pending
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_certified' := suffixClosed_S_certified
    /\ suffixClosed_S_chain' := suffixClosed_S_chain
    /\ suffixClosed_S_owed' := suffixClosed_S_owed
    /\ suffixClosed_S_applied' := suffixClosed_S_applied
    /\ suffixClosed_S_departed' := suffixClosed_S_departed
    /\ suffixClosed_S_origin' := suffixClosed_S_origin
    /\ suffixClosed_S_ring' := suffixClosed_S_ring
    /\ suffixClosed_S_seenFloor' := suffixClosed_S_seenFloor
    /\ suffixClosed_S_stray' := suffixClosed_S_stray
    /\ suffixClosed_S_hidden' := suffixClosed_S_hidden
    /\ suffixClosed_S_askedCut' := suffixClosed_S_askedCut
    /\ suffixClosed_S_askedBase' := suffixClosed_S_askedBase
    /\ suffixClosed_S_askedRaises' := suffixClosed_S_askedRaises
    /\ suffixClosed_S_askedLanded' := suffixClosed_S_askedLanded
    /\ suffixClosed_S_damagedRead' := suffixClosed_S_damagedRead
    /\ suffixClosed_S_cut' := suffixClosed_S_cut
    /\ suffixClosed_S_base' := suffixClosed_S_base
    /\ suffixClosed_S_named' := suffixClosed_S_named
    /\ suffixClosed_S_passCut' := suffixClosed_S_passCut
    /\ suffixClosed_S_passBase' := suffixClosed_S_passBase
    /\ suffixClosed_S_liveAt' := suffixClosed_S_liveAt
    /\ suffixClosed_S_before' := suffixClosed_S_before
    /\ suffixClosed_S_removedIds' := suffixClosed_S_removedIds
    /\ suffixClosed_S_tombAt' := suffixClosed_S_tombAt
    /\ suffixClosed_S_insAt' := suffixClosed_S_insAt
    /\ suffixClosed_S_damagedLsns' := suffixClosed_S_damagedLsns
    /\ suffixClosed_S_missed' := suffixClosed_S_missed
    /\ suffixClosed_S_gone' := suffixClosed_S_gone
    /\ suffixClosed_S_drainPublished' := suffixClosed_S_drainPublished
    /\ suffixClosed_S_dropFloor' := suffixClosed_S_dropFloor
    /\ suffixClosed_S_sealedRecord' := suffixClosed_S_sealedRecord
    /\ suffixClosed_S_drainLoss' := suffixClosed_S_drainLoss
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_recovered' := suffixClosed_S_recovered
    /\ suffixClosed_S_damage' := suffixClosed_S_damage
    /\ suffixClosed_S_conflict' := suffixClosed_S_conflict
    /\ suffixClosed_S_excludedIds' := suffixClosed_S_excludedIds
    /\ suffixClosed_S_supersededIds' := suffixClosed_S_supersededIds
    /\ suffixClosed_S_droppedIds' := suffixClosed_S_droppedIds

(*
  @type: (() => Bool);
*)
suffixClosed_S_init ==
  suffixClosed_S_session = 2
    /\ suffixClosed_S_live = {}
    /\ suffixClosed_S_ever = {}
    /\ suffixClosed_S_nextId = 1
    /\ suffixClosed_S_lsnHead = 0
    /\ suffixClosed_S_open = <<>>
    /\ suffixClosed_S_reserved = suffixClosed_S_RESERVE
    /\ suffixClosed_S_capacity = suffixClosed_S_J
    /\ suffixClosed_S_start = 0
    /\ suffixClosed_S_region
      = [
        suffixClosed_S_u_296 \in 0 .. suffixClosed_S_J - 1 |->
          suffixClosed_S_none
      ]
    /\ suffixClosed_S_pending = {}
    /\ suffixClosed_S_replaced = -1
    /\ suffixClosed_S_durable = 0
    /\ suffixClosed_S_certified = 0
    /\ suffixClosed_S_chain = <<>>
    /\ suffixClosed_S_owed = 0
    /\ suffixClosed_S_applied = SetAsFun({})
    /\ suffixClosed_S_departed = {}
    /\ suffixClosed_S_damagedRead = <<0, <<>>>>
    /\ suffixClosed_S_cut = 0
    /\ suffixClosed_S_base = {}
    /\ suffixClosed_S_named = TRUE
    /\ suffixClosed_S_passCut = -1
    /\ suffixClosed_S_passBase = {}
    /\ suffixClosed_S_held = {}
    /\ suffixClosed_S_payload
      = [ suffixClosed_S_u_352 \in suffixClosed_S_UNITS |-> 0 ]
    /\ suffixClosed_S_liveAt = SetAsFun({})
    /\ suffixClosed_S_durableLive = {}
    /\ suffixClosed_S_before = {}
    /\ suffixClosed_S_phase = "serving"
    /\ suffixClosed_S_recovered = {}
    /\ suffixClosed_S_damage = FALSE
    /\ suffixClosed_S_conflict = FALSE
    /\ suffixClosed_S_excludedIds = {}
    /\ suffixClosed_S_supersededIds = {}
    /\ suffixClosed_S_droppedIds = {}
    /\ suffixClosed_S_removedIds = {}
    /\ suffixClosed_S_tombAt = SetAsFun({})
    /\ suffixClosed_S_insAt = SetAsFun({})
    /\ suffixClosed_S_damagedLsns = {}
    /\ suffixClosed_S_drainPublished = FALSE
    /\ suffixClosed_S_missed = {}
    /\ suffixClosed_S_gone = {}
    /\ suffixClosed_S_dropFloor = 0
    /\ suffixClosed_S_sealedRecord = <<0, {}, <<>>, TRUE>>
    /\ suffixClosed_S_drainLoss = suffixClosed_S_noLoss
    /\ suffixClosed_S_prior = <<{}, {}, <<>>, 0, 0>>
    /\ suffixClosed_S_turn = 0
    /\ suffixClosed_S_origin = 0
    /\ suffixClosed_S_ring = "once"
    /\ suffixClosed_S_seenFloor = 0
    /\ suffixClosed_S_stray = {}
    /\ suffixClosed_S_hidden = {}
    /\ suffixClosed_S_askedCut = -1
    /\ suffixClosed_S_askedBase = {}
    /\ suffixClosed_S_askedRaises = FALSE
    /\ suffixClosed_S_askedLanded = FALSE
    /\ suffixClosed_S_ev = "init"

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }, Int) => Set({ id: Int, position: Int, unit: Int }));
*)
retiring(r_6604, position_6604) ==
  retired
    \union {[unit |-> r_6604["unit"],
      id |-> r_6604["id"],
      position |-> position_6604]}

(*
  @type: (() => Set(Int));
*)
suffixClosed_S_owned ==
  {
    suffixClosed_S_r_1126["unit"]:
      suffixClosed_S_r_1126 \in suffixClosed_S_live
  }
    \union suffixClosed_S_held

(*
  @type: (() => Bool);
*)
drainMarked == \E d_7130 \in drained: d_7130["session"] = suffixClosed_S_session

(*
  @type: (() => Bool);
*)
suffixClosed_S_tenureOpen ==
  suffixClosed_S_phase \in { "serving", "fillsStopped", "published", "sealed" }

(*
  @type: (() => Int);
*)
suffixClosed_S_BOUND == BOUND

(*
  @type: (() => Bool);
*)
suffixClosed_S_recorded == suffixClosed_S_start < suffixClosed_S_reserved

(*
  @type: (() => Int);
*)
suffixClosed_S_storedEnd ==
  IF suffixClosed_S_certified > suffixClosed_S_start
  THEN suffixClosed_S_certified
  ELSE suffixClosed_S_start

(*
  @type: ((Int) => { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
*)
suffixClosed_S_blockAt(suffixClosed_S_l_932) ==
  suffixClosed_S_region[(suffixClosed_S_l_932 % suffixClosed_S_J)]

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameLog ==
  suffixClosed_S_lsnHead' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_open' := suffixClosed_S_open
    /\ suffixClosed_S_reserved' := suffixClosed_S_reserved
    /\ suffixClosed_S_capacity' := suffixClosed_S_capacity
    /\ suffixClosed_S_start' := suffixClosed_S_start

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameBlocks ==
  suffixClosed_S_region' := suffixClosed_S_region
    /\ suffixClosed_S_pending' := suffixClosed_S_pending
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_durable' := suffixClosed_S_durable
    /\ suffixClosed_S_certified' := suffixClosed_S_certified
    /\ suffixClosed_S_liveAt' := suffixClosed_S_liveAt
    /\ suffixClosed_S_durableLive' := suffixClosed_S_durableLive
    /\ suffixClosed_S_before' := suffixClosed_S_before

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameAttempts ==
  suffixClosed_S_stray' := suffixClosed_S_stray
    /\ suffixClosed_S_hidden' := suffixClosed_S_hidden

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameAsked ==
  suffixClosed_S_askedCut' := suffixClosed_S_askedCut
    /\ suffixClosed_S_askedBase' := suffixClosed_S_askedBase
    /\ suffixClosed_S_askedRaises' := suffixClosed_S_askedRaises
    /\ suffixClosed_S_askedLanded' := suffixClosed_S_askedLanded

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameReach ==
  suffixClosed_S_origin' := suffixClosed_S_origin
    /\ suffixClosed_S_ring' := suffixClosed_S_ring
    /\ suffixClosed_S_seenFloor' := suffixClosed_S_seenFloor

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameStore ==
  suffixClosed_S_chain' := suffixClosed_S_chain
    /\ suffixClosed_S_owed' := suffixClosed_S_owed
    /\ suffixClosed_S_applied' := suffixClosed_S_applied
    /\ suffixClosed_S_departed' := suffixClosed_S_departed
    /\ suffixClosed_S_cut' := suffixClosed_S_cut
    /\ suffixClosed_S_base' := suffixClosed_S_base
    /\ suffixClosed_S_passCut' := suffixClosed_S_passCut
    /\ suffixClosed_S_passBase' := suffixClosed_S_passBase
    /\ suffixClosed_S_recovered' := suffixClosed_S_recovered
    /\ suffixClosed_S_damage' := suffixClosed_S_damage
    /\ suffixClosed_S_conflict' := suffixClosed_S_conflict
    /\ suffixClosed_S_excludedIds' := suffixClosed_S_excludedIds
    /\ suffixClosed_S_supersededIds' := suffixClosed_S_supersededIds
    /\ suffixClosed_S_droppedIds' := suffixClosed_S_droppedIds
    /\ suffixClosed_S_session' := suffixClosed_S_session
    /\ suffixClosed_S_named' := suffixClosed_S_named

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameLate ==
  suffixClosed_S_missed' := suffixClosed_S_missed
    /\ suffixClosed_S_gone' := suffixClosed_S_gone

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
*)
suffixClosed_S_sent(suffixClosed_S_b_1815) ==
  IF suffixClosed_S_b_1815["command"] >= 0
  THEN suffixClosed_S_b_1815
  ELSE [ suffixClosed_S_b_1815 EXCEPT !["command"] = suffixClosed_S_durable ]

(*
  @type: ((Seq({ certified: Int, end: Int, session: Int, start: Int }), Int) => Seq({ certified: Int, end: Int, session: Int, start: Int }));
*)
suffixClosed_S_raised(suffixClosed_S_sfxs_881, suffixClosed_S_end_881) ==
  [
    suffixClosed_S_sfxs_881 EXCEPT
      ![Len(suffixClosed_S_sfxs_881) - 1 + 1] =
        [
          (suffixClosed_S_last(suffixClosed_S_sfxs_881)) EXCEPT
            !["certified"] = suffixClosed_S_end_881
        ]
  ]

(*
  @type: ((Int) => Bool);
*)
suffixClosed_S_tombDamaged(suffixClosed_S_id_5019) ==
  suffixClosed_S_id_5019 \in DOMAIN suffixClosed_S_tombAt
    /\ (LET (*
      @type: (() => <<Int, Int>>);
    *)
    suffixClosed_S_t == suffixClosed_S_tombAt[suffixClosed_S_id_5019]
    IN
    (suffixClosed_S_t)[1] \in suffixClosed_S_damagedLsns
      \/ (suffixClosed_S_t)[2] \in suffixClosed_S_damagedLsns)

(*
  @type: (() => Set(Int));
*)
returnedHere ==
  {
    p_7395["unit"]:
      p_7395 \in
        { p_7389 \in returned: p_7389["session"] = suffixClosed_S_session }
  }

(*
  @type: (() => Bool);
*)
ClosedReleaseUnclaimed ==
  \A p_7441 \in returned:
    p_7441["session"] = suffixClosed_S_session
      => suffixClosed_S_payload[p_7441["unit"]] = p_7441["bytes"]

(*
  @type: (() => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
*)
given ==
  IF suffixClosed_S_phase = "refused"
  THEN suffixClosed_S_recovered
  ELSE suffixClosed_S_live

(*
  @type: ((Bool) => Bool);
*)
recoveredBehindReturn(logged_7538) ==
  suffixClosed_S_ev = "recover"
    /\ (\E p_7535 \in returned:
      ([session |-> p_7535["session"], id |-> p_7535["id"]] \in drained)
          /= logged_7538
        /\ (\E r_7532 \in suffixClosed_S_live:
          r_7532["unit"] = p_7535["unit"] /\ r_7532["id"] = p_7535["id"]))

(*
  @type: (() => Bool);
*)
neverDrainedEntryInCheckpoint ==
  ~(suffixClosed_S_ev = "recover"
    /\ (\E d_7572 \in drained:
      \E r_7570 \in suffixClosed_S_base:
        r_7570["id"] = d_7572["id"] /\ r_7570 \in suffixClosed_S_live))

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
*)
suffixClosed_S_fits(suffixClosed_S_r_1261) ==
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_last_1260 ==
    IF suffixClosed_S_r_1261["split"]
    THEN suffixClosed_S_lsnHead + 1
    ELSE suffixClosed_S_lsnHead
  IN
  suffixClosed_S_last_1260 < suffixClosed_S_reserved
    /\ suffixClosed_S_last_1260
      < suffixClosed_S_certified + suffixClosed_S_UNCERTIFIED

(*
  @type: ((Int, Bool) => Int);
*)
suffixClosed_S_raisedStart(suffixClosed_S_c_2378, suffixClosed_S_raises_2378) ==
  IF suffixClosed_S_raises_2378 /\ suffixClosed_S_c_2378 > suffixClosed_S_start
  THEN suffixClosed_S_c_2378
  ELSE suffixClosed_S_start

(*
  @type: ((Int, Int) => Int);
*)
suffixClosed_S_room(suffixClosed_S_f_2419, suffixClosed_S_done_2419) ==
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_bound ==
    IF suffixClosed_S_ring = "turns"
    THEN suffixClosed_S_done_2419
    ELSE suffixClosed_S_origin
  IN
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_end ==
    suffixClosed_S_lower(suffixClosed_S_f_2419, (suffixClosed_S_bound))
      + suffixClosed_S_J
  IN
  IF suffixClosed_S_end > suffixClosed_S_capacity
  THEN suffixClosed_S_end
  ELSE suffixClosed_S_capacity

(*
  @type: (() => Bool);
*)
suffixClosed_S_recovering ==
  suffixClosed_S_ev \in { "recover", "load", "handoffRecover", "coldOpen" }

(*
  @type: ((Int) => Bool);
*)
suffixClosed_S_intact(suffixClosed_S_l_4970) ==
  suffixClosed_S_region[(suffixClosed_S_l_4970 % suffixClosed_S_J)]["lsn"]
      = suffixClosed_S_l_4970
    /\ ~(suffixClosed_S_region[(suffixClosed_S_l_4970 % suffixClosed_S_J)][
      "damaged"
    ])

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Set(Int));
*)
suffixClosed_S_releases(suffixClosed_S_b_1220) ==
  LET (*
    @type: (() => { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixClosed_S_prior_1219 ==
    suffixClosed_S_region[
      (((suffixClosed_S_b_1220["lsn"] + suffixClosed_S_J) - 1)
        % suffixClosed_S_J)
    ]
  IN
  LET (*
    @type: (() => Set(Int));
  *)
  suffixClosed_S_own ==
    LET (*
      @type: ((Set(Int), { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Set(Int));
    *)
    __QUINT_LAMBDA12(suffixClosed_S_acc_1171, suffixClosed_S_r_1171) ==
      IF suffixClosed_S_r_1171["kind"] /= "ins"
        /\ ~(suffixClosed_S_r_1171["split"])
      THEN suffixClosed_S_acc_1171 \union {suffixClosed_S_r_1171["oldUnit"]}
      ELSE suffixClosed_S_acc_1171
    IN
    ApaFoldSeqLeft(__QUINT_LAMBDA12, {}, suffixClosed_S_b_1220["recs"])
  IN
  IF suffixClosed_S_b_1220["lsn"] > 0
    /\ (suffixClosed_S_prior_1219)["lsn"] = suffixClosed_S_b_1220["lsn"] - 1
  THEN suffixClosed_S_own
    \union LET (*
      @type: ((Set(Int), { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Set(Int));
    *)
    __QUINT_LAMBDA13(suffixClosed_S_acc_1213, suffixClosed_S_r_1213) ==
      IF suffixClosed_S_r_1213["kind"] /= "ins"
        /\ suffixClosed_S_r_1213["split"]
      THEN suffixClosed_S_acc_1213 \union {suffixClosed_S_r_1213["oldUnit"]}
      ELSE suffixClosed_S_acc_1213
    IN
    ApaFoldSeqLeft(__QUINT_LAMBDA13, {}, (suffixClosed_S_prior_1219)["recs"])
  ELSE suffixClosed_S_own

(*
  @type: (() => Bool);
*)
suffixClosed_S_appending ==
  suffixClosed_S_phase \in { "serving", "fillsStopped", "published" }

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Bool);
*)
suffixClosed_S_outstanding(suffixClosed_S_b_1799) ==
  suffixClosed_S_b_1799["lsn"] < suffixClosed_S_durable + suffixClosed_S_RUN

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Int);
*)
suffixClosed_S_displaced(suffixClosed_S_b_1787) ==
  IF suffixClosed_S_region[(suffixClosed_S_b_1787["lsn"] % suffixClosed_S_J)][
    "lsn"
  ]
    = suffixClosed_S_b_1787["lsn"]
  THEN suffixClosed_S_replaced
  ELSE suffixClosed_S_region[(suffixClosed_S_b_1787["lsn"] % suffixClosed_S_J)][
    "lsn"
  ]

(*
  @type: (() => Bool);
*)
suffixClosed_S_OneOwner ==
  \A suffixClosed_S_a_5159 \in suffixClosed_S_recovered:
    \A suffixClosed_S_b_5157 \in suffixClosed_S_recovered:
      suffixClosed_S_a_5159 = suffixClosed_S_b_5157
        \/ (suffixClosed_S_a_5159["unit"] /= suffixClosed_S_b_5157["unit"]
          /\ suffixClosed_S_a_5159["key"] /= suffixClosed_S_b_5157["key"])

(*
  @type: (() => Bool);
*)
suffixClosed_S_NoConflict == ~suffixClosed_S_conflict

(*
  @type: (() => Bool);
*)
suffixClosed_S_HistoryNotReused == suffixClosed_S_replaced < suffixClosed_S_cut

(*
  @type: (() => Bool);
*)
suffixClosed_S_InTenureCapacity ==
  (suffixClosed_S_lsnHead <= suffixClosed_S_capacity
      /\ suffixClosed_S_reserved <= suffixClosed_S_capacity)
    /\ suffixClosed_S_capacity <= suffixClosed_S_start + suffixClosed_S_J

(*
  @type: (() => Bool);
*)
suffixClosed_S_RefusalChangesNothing ==
  suffixClosed_S_ev = "refusedRange"
    => <<
      suffixClosed_S_live, suffixClosed_S_held, suffixClosed_S_open, suffixClosed_S_lsnHead,
      suffixClosed_S_reserved
    >>
      = suffixClosed_S_prior

(*
  @type: (() => Bool);
*)
suffixClosed_S_UncertifiedBounded ==
  suffixClosed_S_lsnHead
    <= suffixClosed_S_certified + suffixClosed_S_UNCERTIFIED

(*
  @type: (() => Bool);
*)
suffixClosed_S_HandoffCutIsExact ==
  suffixClosed_S_ev = "handoffRecover"
    => suffixClosed_S_recovered = suffixClosed_S_prior[1]
      \/ (suffixClosed_S_damage
        /\ (\E suffixClosed_S_l_5809 \in suffixClosed_S_damagedLsns:
          suffixClosed_S_l_5809 >= suffixClosed_S_cut
            /\ suffixClosed_S_l_5809 < suffixClosed_S_prior[4]))

(*
  @type: (() => Bool);
*)
suffixClosed_S_TransferAtCertifiedHead ==
  suffixClosed_S_ev = "transfer"
    => suffixClosed_S_certified = suffixClosed_S_lsnHead
      /\ Len(suffixClosed_S_open) = 0

(*
  @type: (() => Bool);
*)
suffixClosed_S_TransferFollowsPublish ==
  suffixClosed_S_ev = "transfer" /\ suffixClosed_S_drainPublished
    => (\A suffixClosed_S_u_5767 \in 0 .. suffixClosed_S_J - 1:
      suffixClosed_S_region[suffixClosed_S_u_5767]["lsn"] < suffixClosed_S_cut
        \/ LET (*
          @type: ((Bool, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
        *)
        __QUINT_LAMBDA15(suffixClosed_S_rems_5764, suffixClosed_S_r_5764) ==
          suffixClosed_S_rems_5764 /\ suffixClosed_S_r_5764["kind"] = "rem"
        IN
        ApaFoldSeqLeft(__QUINT_LAMBDA15, TRUE, suffixClosed_S_region[
          suffixClosed_S_u_5767
        ][
          "recs"
        ]))

(*
  @type: (() => Bool);
*)
suffixClosed_S_UnnamedHoldsNothing ==
  ~suffixClosed_S_named
    => Cardinality(suffixClosed_S_base) = 0 /\ Len(suffixClosed_S_chain) = 0

(*
  @type: (() => Bool);
*)
suffixClosed_S_ColdOpenIsEmpty ==
  suffixClosed_S_ev = "coldOpen"
    => suffixClosed_S_recovered = {} /\ suffixClosed_S_live = {}

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Set(Int));
*)
suffixClosed_S_below(suffixClosed_S_sfx_5049) ==
  (IF suffixClosed_S_sfx_5049["start"] > suffixClosed_S_cut
  THEN suffixClosed_S_sfx_5049["start"]
  ELSE suffixClosed_S_cut)
    .. suffixClosed_S_sfx_5049["certified"] - 1

(*
  @type: (() => Bool);
*)
suffixClosed_S_TransferNamesOwnCheckpoint ==
  suffixClosed_S_ev = "transfer"
    => ((suffixClosed_S_named /\ suffixClosed_S_cut >= suffixClosed_S_start)
        /\ suffixClosed_S_passCut < 0)
      /\ suffixClosed_S_askedCut < 0

(*
  @type: (() => Bool);
*)
suffixClosed_S_AttemptsApart ==
  \A suffixClosed_S_p_5709 \in suffixClosed_S_pending:
    \A suffixClosed_S_s_5707 \in suffixClosed_S_stray
      \union suffixClosed_S_hidden:
      suffixClosed_S_s_5707["lsn"] = suffixClosed_S_p_5709["lsn"]
        \/ suffixClosed_S_s_5707["lsn"] % suffixClosed_S_J
          /= suffixClosed_S_p_5709["lsn"] % suffixClosed_S_J

(*
  @type: (() => Bool);
*)
suffixClosed_S_LandingsWithinRun ==
  \A suffixClosed_S_u_5475 \in 0 .. suffixClosed_S_J - 1:
    suffixClosed_S_region[suffixClosed_S_u_5475]["session"]
        /= suffixClosed_S_session
      \/ (LET (*
        @type: (() => { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
      *)
      suffixClosed_S_b == suffixClosed_S_region[suffixClosed_S_u_5475]
      IN
      ((suffixClosed_S_b)["lsn"] < suffixClosed_S_durable + suffixClosed_S_RUN
          /\ (suffixClosed_S_b)["command"] <= (suffixClosed_S_b)["lsn"])
        /\ (suffixClosed_S_b)["lsn"]
          < (suffixClosed_S_b)["command"] + suffixClosed_S_RUN)

(*
  @type: (() => Bool);
*)
suffixClosed_S_TransferKeepsRecord ==
  suffixClosed_S_phase \in { "sealed", "transferred" }
    => <<
      suffixClosed_S_cut, suffixClosed_S_base, suffixClosed_S_chain, suffixClosed_S_named
    >>
      = suffixClosed_S_sealedRecord

(*
  @type: (() => Bool);
*)
suffixClosed_S_DrainLossAccountsDamage ==
  suffixClosed_S_drainLoss /= suffixClosed_S_noLoss
    => (LET (*
      @type: (() => Bool);
    *)
    suffixClosed_S_loads == suffixClosed_S_ev \in { "recover", "load" }
    IN
    LET (*
      @type: (() => Bool);
    *)
    suffixClosed_S_certifiedSeal ==
      suffixClosed_S_drainLoss["phase"] = "sealed"
        /\ suffixClosed_S_drainLoss["certified"]
          = suffixClosed_S_drainLoss["head"]
    IN
    ((suffixClosed_S_loads /\ suffixClosed_S_certifiedSeal)
        /\ suffixClosed_S_phase /= "refused"
        => suffixClosed_S_recovered = suffixClosed_S_prior[1])
      /\ (suffixClosed_S_loads
        => suffixClosed_S_damage <=> suffixClosed_S_phase = "refused")
      /\ (suffixClosed_S_ev = "fallBack"
        => (\E suffixClosed_S_l_5888 \in suffixClosed_S_damagedLsns:
          suffixClosed_S_l_5888 >= suffixClosed_S_drainLoss["cut"]
            /\ suffixClosed_S_l_5888 < suffixClosed_S_drainLoss["head"])))

(*
  @type: (() => Bool);
*)
init ==
  suffixClosed_S_init
    /\ closed = FALSE
    /\ claim = NO_CLAIM
    /\ retired = {}
    /\ proof = "open"
    /\ returned = {}
    /\ drained = {}

(*
  @type: ((Int) => Bool);
*)
free(u_6849) ==
  ~(u_6849 \in suffixClosed_S_owned)
    /\ (\A p_6846 \in retired: p_6846["unit"] /= u_6849)

(*
  @type: (() => Seq({ certified: Int, end: Int, session: Int, start: Int }));
*)
suffixClosed_S_suffixes ==
  IF ~suffixClosed_S_named
  THEN <<>>
  ELSE IF ~suffixClosed_S_recorded
  THEN suffixClosed_S_chain
  ELSE Append(suffixClosed_S_chain, [session |-> suffixClosed_S_session,
    start |-> suffixClosed_S_start,
    certified |-> suffixClosed_S_storedEnd,
    end |-> suffixClosed_S_reserved])

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }, Int) => Bool);
*)
suffixClosed_S_valid(suffixClosed_S_sfx_960, suffixClosed_S_l_960) ==
  ((suffixClosed_S_blockAt(suffixClosed_S_l_960))["lsn"] = suffixClosed_S_l_960
      /\ (suffixClosed_S_blockAt(suffixClosed_S_l_960))["session"]
        = suffixClosed_S_sfx_960["session"])
    /\ ~((suffixClosed_S_blockAt(suffixClosed_S_l_960))["damaged"])

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameRing ==
  suffixClosed_S_sameAttempts
    /\ suffixClosed_S_sameAsked
    /\ suffixClosed_S_sameReach

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameGhost ==
  suffixClosed_S_removedIds' := suffixClosed_S_removedIds
    /\ suffixClosed_S_tombAt' := suffixClosed_S_tombAt
    /\ suffixClosed_S_insAt' := suffixClosed_S_insAt
    /\ suffixClosed_S_damagedLsns' := suffixClosed_S_damagedLsns
    /\ suffixClosed_S_sameLate

(*
  @type: ((Int) => (Int -> <<Int, Int>>));
*)
suffixClosed_S_openTombs(suffixClosed_S_end_742) ==
  [
    suffixClosed_S_id_740 \in
      {
        suffixClosed_S_id_734 \in DOMAIN suffixClosed_S_tombAt:
          suffixClosed_S_tombAt[suffixClosed_S_id_734][2]
              < suffixClosed_S_end_742
            \/ suffixClosed_S_tombDamaged(suffixClosed_S_id_734)
      } |->
      suffixClosed_S_tombAt[suffixClosed_S_id_740]
  ]

(*
  @type: (() => Bool);
*)
keep == closed' := closed/\ claim' := claim/\ keepUnits/\ keepPass

(*
  @type: ((Str, Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Set(Int), (Int -> Int)) => Bool);
*)
own(act_6359, live_6359, held_6359, payload_6359) ==
  suffixClosed_S_live' := live_6359
    /\ suffixClosed_S_held' := held_6359
    /\ suffixClosed_S_payload' := payload_6359
    /\ suffixClosed_S_durable' := suffixClosed_S_durable
    /\ suffixClosed_S_durableLive' := suffixClosed_S_durableLive
    /\ stepped(act_6359)

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }, Bool) => Bool);
*)
retire(r_7041, split_7041) ==
  retired'
      := (IF suffixClosed_S_fits([
        (suffixClosed_S_noRec) EXCEPT
          !["split"] = split_7041
      ])
      THEN retiring(r_7041, (IF split_7041
      THEN suffixClosed_S_lsnHead + 1
      ELSE suffixClosed_S_lsnHead))
      ELSE retired)
    /\ closed' := closed
    /\ claim' := claim
    /\ returned' := returned
    /\ keepPass

(*
  @type: ((Int) => Bool);
*)
suffixClosed_S_floorSettles(suffixClosed_S_c_3129) ==
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_moved ==
    suffixClosed_S_raisedStart(suffixClosed_S_c_3129, (suffixClosed_S_ring
      = "turns"))
  IN
  suffixClosed_S_start' := (suffixClosed_S_moved)
    /\ suffixClosed_S_capacity'
      := (suffixClosed_S_room((suffixClosed_S_lower(suffixClosed_S_c_3129, (suffixClosed_S_moved))),
      suffixClosed_S_durable))
    /\ suffixClosed_S_origin' := suffixClosed_S_origin
    /\ suffixClosed_S_ring' := suffixClosed_S_ring
    /\ suffixClosed_S_seenFloor'
      := (suffixClosed_S_lower(suffixClosed_S_c_3129, (suffixClosed_S_moved)))

(*
  @type: (() => Bool);
*)
ClosedReturnUntaken ==
  claim["kind"] = "taken" => ~(claim["unit"] \in returnedHere)

(*
  @type: (() => Bool);
*)
ClosedReturnUngranted ==
  claim["kind"] = "granted" => ~(claim["unit"] \in returnedHere)

(*
  @type: ((Int) => Bool);
*)
suffixClosed_S_tombstoned(suffixClosed_S_id_4993) ==
  (suffixClosed_S_id_4993 \in DOMAIN suffixClosed_S_tombAt
      /\ suffixClosed_S_intact(suffixClosed_S_tombAt[suffixClosed_S_id_4993][1]))
    /\ suffixClosed_S_intact(suffixClosed_S_tombAt[suffixClosed_S_id_4993][2])

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
*)
suffixClosed_S_behindHole(suffixClosed_S_r_5548) ==
  suffixClosed_S_r_5548["id"] \in DOMAIN suffixClosed_S_insAt
    /\ (LET (*
      @type: (() => Int);
    *)
    suffixClosed_S_at == suffixClosed_S_insAt[suffixClosed_S_r_5548["id"]]
    IN
    LET (*
      @type: (() => Seq({ certified: Int, end: Int, session: Int, start: Int }));
    *)
    suffixClosed_S_suffixes_5545 ==
      Append(suffixClosed_S_chain, [session |-> 0,
        start |-> suffixClosed_S_start,
        certified |-> 0,
        end |-> suffixClosed_S_lsnHead])
    IN
    LET (*
      @type: ((Bool, { certified: Int, end: Int, session: Int, start: Int }) => Bool);
    *)
    __QUINT_LAMBDA11(suffixClosed_S_found_5543, suffixClosed_S_sfx_5543) ==
      suffixClosed_S_found_5543
        \/ ((suffixClosed_S_sfx_5543["start"] <= suffixClosed_S_at
            /\ suffixClosed_S_at < suffixClosed_S_sfx_5543["end"])
          /\ (\E suffixClosed_S_l_5539 \in (IF suffixClosed_S_sfx_5543["start"]
            > suffixClosed_S_cut
          THEN suffixClosed_S_sfx_5543["start"]
          ELSE suffixClosed_S_cut)
            .. suffixClosed_S_at - 1:
            ~(suffixClosed_S_intact(suffixClosed_S_l_5539))))
    IN
    ApaFoldSeqLeft(__QUINT_LAMBDA11, FALSE, (suffixClosed_S_suffixes_5545)))

(*
  @type: (() => Bool);
*)
witnessClosedReleaseRecovered == recoveredBehindReturn(TRUE)

(*
  @type: (() => Bool);
*)
witnessDrainedReleaseRecovered == recoveredBehindReturn(FALSE)

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameRecord ==
  suffixClosed_S_sameStore
    /\ suffixClosed_S_drainPublished' := suffixClosed_S_drainPublished

(*
  @type: (() => Bool);
*)
suffixClosed_S_ReplayReflectsCut ==
  suffixClosed_S_recovering
    => (\A suffixClosed_S_r_5168 \in suffixClosed_S_recovered:
        suffixClosed_S_r_5168 \in suffixClosed_S_ever)
      /\ (\A suffixClosed_S_r_5187 \in suffixClosed_S_base:
        (suffixClosed_S_r_5187 \in suffixClosed_S_recovered
            \/ suffixClosed_S_r_5187["id"] \in suffixClosed_S_excludedIds)
          \/ suffixClosed_S_r_5187["id"] \in suffixClosed_S_supersededIds)

(*
  @type: (() => Bool);
*)
suffixClosed_S_DroppedNeverReturns ==
  suffixClosed_S_recovering
    => (\A suffixClosed_S_r_5904 \in suffixClosed_S_recovered:
      suffixClosed_S_r_5904["id"] >= suffixClosed_S_dropFloor)

(*
  @type: (() => Bool);
*)
suffixClosed_S_NoLateReturn ==
  (suffixClosed_S_recovering
      => (\A suffixClosed_S_r_5317 \in suffixClosed_S_live:
        ~(suffixClosed_S_r_5317["id"] \in suffixClosed_S_gone)))
    /\ ((suffixClosed_S_phase = "refused"
        \/ suffixClosed_S_missed \subseteq suffixClosed_S_gone)
      \/ (suffixClosed_S_lsnHead = suffixClosed_S_origin
        /\ Len(suffixClosed_S_open) = 0))

(*
  @type: (() => Bool);
*)
suffixClosed_S_LoadServesItsReplay ==
  suffixClosed_S_recovering /\ suffixClosed_S_phase /= "refused"
    => suffixClosed_S_live = suffixClosed_S_recovered

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Int);
*)
suffixClosed_S_readEnd(suffixClosed_S_sfx_901) ==
  IF suffixClosed_S_sfx_901["session"]
    = (suffixClosed_S_last((suffixClosed_S_suffixes)))["session"]
  THEN suffixClosed_S_sfx_901["end"]
  ELSE suffixClosed_S_sfx_901["certified"]

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameMedia == suffixClosed_S_sameBlocks /\ suffixClosed_S_sameRing

(*
  @type: (() => Bool);
*)
suffixClosed_S_sameLive ==
  suffixClosed_S_live' := suffixClosed_S_live
    /\ suffixClosed_S_ever' := suffixClosed_S_ever
    /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
    /\ suffixClosed_S_held' := suffixClosed_S_held
    /\ suffixClosed_S_payload' := suffixClosed_S_payload
    /\ suffixClosed_S_sameGhost

(*
  @type: ((Bool) => Bool);
*)
suffixClosed_S_closing(suffixClosed_S_closes_798) ==
  suffixClosed_S_live' := suffixClosed_S_live
    /\ suffixClosed_S_ever' := suffixClosed_S_ever
    /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
    /\ suffixClosed_S_held' := suffixClosed_S_held
    /\ suffixClosed_S_payload' := suffixClosed_S_payload
    /\ suffixClosed_S_removedIds' := suffixClosed_S_removedIds
    /\ suffixClosed_S_insAt' := suffixClosed_S_insAt
    /\ suffixClosed_S_damagedLsns' := suffixClosed_S_damagedLsns
    /\ suffixClosed_S_missed' := suffixClosed_S_missed
    /\ suffixClosed_S_gone'
      := (IF suffixClosed_S_closes_798
      THEN suffixClosed_S_gone \union suffixClosed_S_missed
      ELSE suffixClosed_S_gone)
    /\ suffixClosed_S_tombAt'
      := (IF suffixClosed_S_closes_798 /\ Len(suffixClosed_S_chain) > 0
      THEN suffixClosed_S_openTombs((suffixClosed_S_last(suffixClosed_S_chain))[
        "certified"
      ])
      ELSE suffixClosed_S_tombAt)

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
*)
suffixClosed_S_lossAdmitted(suffixClosed_S_r_5609) ==
  ((suffixClosed_S_tombstoned(suffixClosed_S_r_5609["id"])
        \/ suffixClosed_S_behindHole(suffixClosed_S_r_5609))
      \/ (suffixClosed_S_r_5609["id"] \in suffixClosed_S_supersededIds
        /\ suffixClosed_S_r_5609["id"] \in suffixClosed_S_removedIds))
    \/ ((suffixClosed_S_r_5609["id"] \in DOMAIN suffixClosed_S_insAt
        /\ suffixClosed_S_insAt[suffixClosed_S_r_5609["id"]]
          >= suffixClosed_S_cut)
      /\ ~(suffixClosed_S_intact(suffixClosed_S_insAt[
          suffixClosed_S_r_5609["id"]
        ])
        /\ (~(suffixClosed_S_r_5609["split"])
          \/ suffixClosed_S_intact((suffixClosed_S_insAt[
            suffixClosed_S_r_5609["id"]
          ]
            + 1)))))

(*
  @type: ((Str) => Bool);
*)
hold(act_6547) ==
  own(act_6547, suffixClosed_S_live, suffixClosed_S_held, suffixClosed_S_payload)

(*
  @type: ((Int) => Bool);
*)
drain(k_6678) ==
  \E r \in { x_6616 \in suffixClosed_S_live: x_6616["key"] = k_6678 }:
    closed
      /\ own("drain", (suffixClosed_S_live \ {r}), (suffixClosed_S_held
        \union {r["unit"]}), suffixClosed_S_payload)
      /\ closed' := closed
      /\ claim' := claim
      /\ retired' := (retiring(r, (NO_RECORD)))
      /\ returned' := returned
      /\ proof'
        := (IF (proof = "open" /\ suffixClosed_S_passCut >= 0)
          /\ r \in suffixClosed_S_passBase
        THEN "barred"
        ELSE proof)
      /\ drained'
        := (drained
          \union {[session |-> suffixClosed_S_session, id |-> r["id"]]})

(*
  @type: (() => Bool);
*)
learn ==
  LET (*
    @type: (() => { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  b == suffixClosed_S_region[(suffixClosed_S_durable % suffixClosed_S_J)]
  IN
  (b)["lsn"] = suffixClosed_S_durable
    /\ stepped("learn")
    /\ keep
    /\ suffixClosed_S_durable' := (suffixClosed_S_durable + 1)
    /\ suffixClosed_S_live' := suffixClosed_S_live
    /\ suffixClosed_S_payload' := suffixClosed_S_payload
    /\ suffixClosed_S_held'
      := (suffixClosed_S_held \ suffixClosed_S_releases((b)))
    /\ suffixClosed_S_durableLive'
      := (IF (b)["lsn"] \in DOMAIN suffixClosed_S_liveAt
      THEN suffixClosed_S_liveAt[(b)["lsn"]]
      ELSE suffixClosed_S_durableLive)

(*
  @type: ((Int) => Bool);
*)
service(u_6803) ==
  \E p \in { p_6739 \in retired: p_6739["unit"] = u_6803 }:
    LET (*
      @type: (() => Bool);
    *)
    covered ==
      p["position"] /= NO_RECORD /\ p["position"] < suffixClosed_S_durable
    IN
    (closed \/ covered)
      /\ own("service", suffixClosed_S_live, (suffixClosed_S_held \ {u_6803}), suffixClosed_S_payload)
      /\ closed' := closed
      /\ claim' := claim
      /\ retired' := (retired \ {p})
      /\ keepPass
      /\ returned'
        := (IF covered
        THEN returned
        ELSE returned
          \union {[session |-> suffixClosed_S_session,
            unit |-> u_6803,
            id |-> p["id"],
            bytes |-> suffixClosed_S_payload[u_6803]]})

(*
  @type: (() => Bool);
*)
write ==
  LET (*@type: (() => Bool); *) closedAtReceive == closed IN
  claim["kind"] = "granted"
    /\ own((IF closedAtReceive THEN "refusedWrite" ELSE "write"), suffixClosed_S_live,
    suffixClosed_S_held, (IF closedAtReceive
    THEN suffixClosed_S_payload
    ELSE [ suffixClosed_S_payload EXCEPT ![claim["unit"]] = FOREIGN ]))
    /\ closed' := closed
    /\ claim' := (NO_CLAIM)
    /\ keepUnits
    /\ keepPass

(*
  @type: ((Int, Bool) => Bool);
*)
suffixClosed_S_cutBehind(suffixClosed_S_id_5261, suffixClosed_S_faulted_5261) ==
  ((~suffixClosed_S_damage /\ Len(suffixClosed_S_chain) > 0)
      /\ suffixClosed_S_id_5261 \in DOMAIN suffixClosed_S_tombAt)
    /\ (LET (*
      @type: (() => { certified: Int, end: Int, session: Int, start: Int });
    *)
    suffixClosed_S_sfx == suffixClosed_S_last(suffixClosed_S_chain)
    IN
    LET (*
      @type: (() => Int);
    *)
    suffixClosed_S_at == suffixClosed_S_tombAt[suffixClosed_S_id_5261][1]
    IN
    ((suffixClosed_S_sfx)["start"] <= suffixClosed_S_at
        /\ suffixClosed_S_at < (suffixClosed_S_sfx)["end"])
      /\ (\E suffixClosed_S_l_5255 \in (IF (suffixClosed_S_sfx)["start"]
        > suffixClosed_S_cut
      THEN (suffixClosed_S_sfx)["start"]
      ELSE suffixClosed_S_cut)
        .. suffixClosed_S_at - 1:
        ~(suffixClosed_S_valid((suffixClosed_S_sfx), suffixClosed_S_l_5255))
          /\ (~suffixClosed_S_faulted_5261
            \/ suffixClosed_S_l_5255 \in suffixClosed_S_damagedLsns)))

(*
  @type: (() => Bool);
*)
suffixClosed_S_StoredRangeOrdered ==
  LET (*
    @type: ((Bool, { certified: Int, end: Int, session: Int, start: Int }) => Bool);
  *)
  __QUINT_LAMBDA18(suffixClosed_S_ok_5679, suffixClosed_S_sfx_5679) ==
    (suffixClosed_S_ok_5679
        /\ suffixClosed_S_sfx_5679["start"]
          <= suffixClosed_S_sfx_5679["certified"])
      /\ suffixClosed_S_sfx_5679["certified"] <= suffixClosed_S_sfx_5679["end"]
  IN
  ApaFoldSeqLeft(__QUINT_LAMBDA18, TRUE, (suffixClosed_S_suffixes))

(*
  @type: (() => Bool);
*)
suffixClosed_S_LostBlockReported ==
  (suffixClosed_S_recovering /\ ~suffixClosed_S_damage)
    /\ Len(suffixClosed_S_chain) > 0
    => (LET (*
      @type: (() => { certified: Int, end: Int, session: Int, start: Int });
    *)
    suffixClosed_S_sfx == suffixClosed_S_last(suffixClosed_S_chain)
    IN
    \A suffixClosed_S_l_5426 \in (IF (suffixClosed_S_sfx)["start"]
      > suffixClosed_S_cut
    THEN (suffixClosed_S_sfx)["start"]
    ELSE suffixClosed_S_cut)
      .. (suffixClosed_S_sfx)["end"] - 1:
      (~(suffixClosed_S_l_5426 \in suffixClosed_S_damagedLsns)
          \/ suffixClosed_S_valid((suffixClosed_S_sfx), suffixClosed_S_l_5426))
        \/ ~(suffixClosed_S_l_5426 < (suffixClosed_S_sfx)["certified"]
          \/ (\E suffixClosed_S_a_5421 \in suffixClosed_S_l_5426 + 1
            .. (suffixClosed_S_sfx)["end"] - 1:
            suffixClosed_S_valid((suffixClosed_S_sfx), suffixClosed_S_a_5421)
              /\ (suffixClosed_S_blockAt(suffixClosed_S_a_5421))["command"]
                > suffixClosed_S_l_5426)))

(*
  @type: (() => Bool);
*)
neverClosedReleaseRecovered == ~witnessClosedReleaseRecovered

(*
  @type: (() => Bool);
*)
neverDrainedReleaseRecovered == ~witnessDrainedReleaseRecovered

(*
  @type: (() => Bool);
*)
q_init == init

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Set(Int));
*)
suffixClosed_S_lsns(suffixClosed_S_sfx_922) ==
  (IF suffixClosed_S_sfx_922["start"] > suffixClosed_S_cut
  THEN suffixClosed_S_sfx_922["start"]
  ELSE suffixClosed_S_cut)
    .. suffixClosed_S_readEnd(suffixClosed_S_sfx_922) - 1

(*
  @type: (() => Bool);
*)
DrainedEntryRetained ==
  suffixClosed_S_recovering
    => (\A r_7480 \in suffixClosed_S_ever:
      [session |-> suffixClosed_S_session - 2, id |-> r_7480["id"]] \in drained
        => (~(r_7480["id"] \in DOMAIN suffixClosed_S_insAt) \/ r_7480 \in given)
          \/ suffixClosed_S_lossAdmitted(r_7480))

(*
  @type: (() => Bool);
*)
suffixClosed_S_NoResurrection ==
  suffixClosed_S_recovering
    => (\A suffixClosed_S_r_5277 \in suffixClosed_S_recovered:
      ~(suffixClosed_S_tombstoned(suffixClosed_S_r_5277["id"]))
        \/ suffixClosed_S_cutBehind(suffixClosed_S_r_5277["id"], FALSE))

(*
  @type: (() => Bool);
*)
suffixClosed_S_RecoveredIntact ==
  suffixClosed_S_recovering
    => (\A suffixClosed_S_r_5304 \in suffixClosed_S_recovered:
      (suffixClosed_S_payload[suffixClosed_S_r_5304["unit"]]
            = suffixClosed_S_r_5304["id"]
          \/ suffixClosed_S_tombDamaged(suffixClosed_S_r_5304["id"]))
        \/ suffixClosed_S_cutBehind(suffixClosed_S_r_5304["id"], TRUE))

(*
  @type: (() => Bool);
*)
suffixClosed_S_Retained ==
  suffixClosed_S_recovering
    => (\A suffixClosed_S_r_5620 \in suffixClosed_S_before:
      suffixClosed_S_r_5620 \in suffixClosed_S_recovered
        \/ suffixClosed_S_lossAdmitted(suffixClosed_S_r_5620))

(*
  @type: (() => Bool);
*)
close ==
  ~closed
    /\ hold("close")
    /\ closed' := TRUE
    /\ claim' := claim
    /\ keepUnits
    /\ keepPass

(*
  @type: ((Str) => Bool);
*)
begin(kind_6830) ==
  claim["kind"] = "none"
    /\ ~closed
    /\ hold(kind_6830)
    /\ closed' := closed
    /\ claim' := [kind |-> kind_6830, unit |-> 0]
    /\ keepUnits
    /\ keepPass

(*
  @type: ((Int) => Bool);
*)
take(u_6887) ==
  LET (*@type: (() => Bool); *) closedUnderGate == closed IN
  claim["kind"] = "sampled"
    /\ (closedUnderGate \/ free(u_6887))
    /\ hold((IF closedUnderGate THEN "refusedTake" ELSE "take"))
    /\ closed' := closed
    /\ claim'
      := (IF closedUnderGate
      THEN NO_CLAIM
      ELSE [kind |-> "taken", unit |-> u_6887])
    /\ keepUnits
    /\ keepPass

(*
  @type: ((Int) => Bool);
*)
place(u_6914) ==
  claim["kind"] = "promised"
    /\ free(u_6914)
    /\ hold("place")
    /\ closed' := closed
    /\ claim' := [kind |-> "placed", unit |-> u_6914]
    /\ keepUnits
    /\ keepPass

(*
  @type: (() => Bool);
*)
grant ==
  LET (*@type: (() => Bool); *) closedAtGrant == closed IN
  claim["kind"] \in { "taken", "placed" }
    /\ hold((IF closedAtGrant THEN "refusedGrant" ELSE "grant"))
    /\ closed' := closed
    /\ claim'
      := (IF closedAtGrant
      THEN NO_CLAIM
      ELSE [kind |-> "granted", unit |-> claim["unit"]])
    /\ keepUnits
    /\ keepPass

(*
  @type: (() => Bool);
*)
prove ==
  suffixClosed_S_passCut >= 0
    /\ proof = "open"
    /\ hold("prove")
    /\ closed' := closed
    /\ claim' := claim
    /\ keepUnits
    /\ proof' := "taken"
    /\ drained' := drained

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Int);
*)
suffixClosed_S_firstInvalid(suffixClosed_S_sfx_1023) ==
  LET (*
    @type: ((Int, Int) => Int);
  *)
  __QUINT_LAMBDA0(suffixClosed_S_h_1021, suffixClosed_S_l_1021) ==
    IF suffixClosed_S_l_1021 < suffixClosed_S_h_1021
      /\ ~(suffixClosed_S_valid(suffixClosed_S_sfx_1023, suffixClosed_S_l_1021))
    THEN suffixClosed_S_l_1021
    ELSE suffixClosed_S_h_1021
  IN
  ApaFoldSet(__QUINT_LAMBDA0, (suffixClosed_S_readEnd(suffixClosed_S_sfx_1023)),
  (suffixClosed_S_lsns(suffixClosed_S_sfx_1023)))

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }, Int) => Bool);
*)
suffixClosed_S_whole(suffixClosed_S_sfx_999, suffixClosed_S_l_999) ==
  suffixClosed_S_valid(suffixClosed_S_sfx_999, suffixClosed_S_l_999)
    /\ LET (*
      @type: ((Bool, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
    *)
    __QUINT_LAMBDA2(suffixClosed_S_ok_996, suffixClosed_S_r_996) ==
      suffixClosed_S_ok_996
        /\ (~(suffixClosed_S_r_996["split"])
          \/ (suffixClosed_S_l_999 + 1
              \in suffixClosed_S_lsns(suffixClosed_S_sfx_999)
            /\ suffixClosed_S_valid(suffixClosed_S_sfx_999, (suffixClosed_S_l_999
              + 1))))
    IN
    ApaFoldSeqLeft(__QUINT_LAMBDA2, TRUE, (suffixClosed_S_blockAt(suffixClosed_S_l_999))[
      "recs"
    ])

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Bool);
*)
suffixClosed_S_damagedAt(suffixClosed_S_sfx_1093) ==
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_hole == suffixClosed_S_firstInvalid(suffixClosed_S_sfx_1093)
  IN
  suffixClosed_S_hole < suffixClosed_S_sfx_1093["certified"]
    \/ (\E suffixClosed_S_l_1089 \in suffixClosed_S_lsns(suffixClosed_S_sfx_1093):
      (suffixClosed_S_l_1089 > suffixClosed_S_hole
          /\ suffixClosed_S_valid(suffixClosed_S_sfx_1093, suffixClosed_S_l_1089))
        /\ (suffixClosed_S_blockAt(suffixClosed_S_l_1089))["command"]
          > suffixClosed_S_hole)

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }, Set(Int)) => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
*)
suffixClosed_S_recordsOf(suffixClosed_S_sfx_1059, suffixClosed_S_ls_1059) ==
  LET (*
    @type: ((Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Int) => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
  *)
  __QUINT_LAMBDA4(suffixClosed_S_acc_1057, suffixClosed_S_l_1057) ==
    suffixClosed_S_acc_1057
      \union LET (*
        @type: ((Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
      *)
      __QUINT_LAMBDA3(suffixClosed_S_t_1054, suffixClosed_S_r_1054) ==
        suffixClosed_S_t_1054 \union {suffixClosed_S_r_1054}
      IN
      ApaFoldSeqLeft(__QUINT_LAMBDA3, {}, (suffixClosed_S_blockAt(suffixClosed_S_l_1057))[
        "recs"
      ])
  IN
  ApaFoldSet(__QUINT_LAMBDA4, {}, {
    suffixClosed_S_l_1037 \in suffixClosed_S_ls_1059:
      suffixClosed_S_whole(suffixClosed_S_sfx_1059, suffixClosed_S_l_1037)
  })

(*
  @type: (() => Bool);
*)
suffixClosed_S_ClosedEndExact ==
  suffixClosed_S_recovering
    => (((suffixClosed_S_phase = "refused"
            => <<suffixClosed_S_cut, (suffixClosed_S_suffixes)>>
              = suffixClosed_S_damagedRead)
          /\ (suffixClosed_S_phase = "refused" => suffixClosed_S_live = {}))
        /\ (suffixClosed_S_phase = "refused" => suffixClosed_S_owed = 0))
      /\ (IF LET (*
        @type: ((Bool, { certified: Int, end: Int, session: Int, start: Int }) => Bool);
      *)
      __QUINT_LAMBDA16(suffixClosed_S_hit_5095, suffixClosed_S_sfx_5095) ==
        suffixClosed_S_hit_5095
          \/ (\E suffixClosed_S_l_5092 \in suffixClosed_S_below(suffixClosed_S_sfx_5095):
            suffixClosed_S_l_5092 \in suffixClosed_S_damagedLsns
              /\ ~(suffixClosed_S_intact(suffixClosed_S_l_5092)))
      IN
      ApaFoldSeqLeft(__QUINT_LAMBDA16, FALSE, suffixClosed_S_chain)
      THEN suffixClosed_S_phase = "refused"
      ELSE LET (*
        @type: ((Bool, { certified: Int, end: Int, session: Int, start: Int }) => Bool);
      *)
      __QUINT_LAMBDA17(suffixClosed_S_ok_5128, suffixClosed_S_sfx_5128) ==
        suffixClosed_S_ok_5128
          /\ (suffixClosed_S_sfx_5128["session"]
              = (suffixClosed_S_last((suffixClosed_S_suffixes)))["session"]
            \/ (~(suffixClosed_S_sfx_5128["session"] \in suffixClosed_S_departed)
              /\ suffixClosed_S_firstInvalid(suffixClosed_S_sfx_5128)
                = suffixClosed_S_sfx_5128["certified"]))
      IN
      ApaFoldSeqLeft(__QUINT_LAMBDA17, TRUE, (suffixClosed_S_suffixes)))

(*
  @type: (() => Bool);
*)
suffixClosed_S_damaged ==
  LET (*
    @type: ((Bool, { certified: Int, end: Int, session: Int, start: Int }) => Bool);
  *)
  __QUINT_LAMBDA1(suffixClosed_S_d_1103, suffixClosed_S_sfx_1103) ==
    suffixClosed_S_d_1103 \/ suffixClosed_S_damagedAt(suffixClosed_S_sfx_1103)
  IN
  ApaFoldSeqLeft(__QUINT_LAMBDA1, FALSE, (suffixClosed_S_suffixes))

(*
  @type: (() => Bool);
*)
suffixClosed_S_DamageFromFault ==
  suffixClosed_S_recovering /\ suffixClosed_S_damage
    => LET (*
      @type: ((Bool, { certified: Int, end: Int, session: Int, start: Int }) => Bool);
    *)
    __QUINT_LAMBDA19(suffixClosed_S_ok_5355, suffixClosed_S_sfx_5355) ==
      suffixClosed_S_ok_5355
        /\ (~(suffixClosed_S_damagedAt(suffixClosed_S_sfx_5355))
          \/ suffixClosed_S_firstInvalid(suffixClosed_S_sfx_5355)
            \in suffixClosed_S_damagedLsns)
    IN
    ApaFoldSeqLeft(__QUINT_LAMBDA19, TRUE, (suffixClosed_S_suffixes))

(*
  @type: ((Str) => Bool);
*)
suffixClosed_S_tick(suffixClosed_S_act_548) ==
  suffixClosed_S_turn < suffixClosed_S_BOUND
    /\ suffixClosed_S_phase /= "refused"
    /\ suffixClosed_S_turn' := (suffixClosed_S_turn + 1)
    /\ suffixClosed_S_ev' := suffixClosed_S_act_548
    /\ suffixClosed_S_prior'
      := <<
        suffixClosed_S_live, suffixClosed_S_held, suffixClosed_S_open, suffixClosed_S_lsnHead,
        suffixClosed_S_reserved
      >>
    /\ suffixClosed_S_dropFloor'
      := (IF suffixClosed_S_act_548 = "fallBack"
      THEN suffixClosed_S_nextId
      ELSE suffixClosed_S_dropFloor)
    /\ suffixClosed_S_sealedRecord'
      := (IF suffixClosed_S_act_548 = "stopMutations"
      THEN <<
        suffixClosed_S_cut, suffixClosed_S_base, suffixClosed_S_chain, suffixClosed_S_named
      >>
      ELSE suffixClosed_S_sealedRecord)
    /\ suffixClosed_S_drainLoss'
      := (IF suffixClosed_S_phase = "serving"
      THEN suffixClosed_S_noLoss
      ELSE IF suffixClosed_S_act_548 = "lose" /\ suffixClosed_S_tenureOpen
      THEN [phase |-> suffixClosed_S_phase,
        cut |-> suffixClosed_S_cut,
        head |-> suffixClosed_S_lsnHead,
        certified |-> suffixClosed_S_certified]
      ELSE suffixClosed_S_drainLoss)
    /\ suffixClosed_S_damagedRead'
      := (IF suffixClosed_S_act_548 \in { "recover", "load", "handoffRecover" }
        /\ suffixClosed_S_damaged
      THEN <<suffixClosed_S_cut, (suffixClosed_S_suffixes)>>
      ELSE suffixClosed_S_damagedRead)

(*
  @type: (() => Bool);
*)
suffixClosed_S_safety ==
  (((((((((((((((((((((((((suffixClosed_S_OneOwner
                                                      /\ suffixClosed_S_ReplayReflectsCut)
                                                    /\ suffixClosed_S_NoResurrection)
                                                  /\ suffixClosed_S_RecoveredIntact)
                                                /\ suffixClosed_S_Retained)
                                              /\ suffixClosed_S_NoConflict)
                                            /\ suffixClosed_S_HistoryNotReused)
                                          /\ suffixClosed_S_InTenureCapacity)
                                        /\ suffixClosed_S_RefusalChangesNothing)
                                      /\ suffixClosed_S_UncertifiedBounded)
                                    /\ suffixClosed_S_HandoffCutIsExact)
                                  /\ suffixClosed_S_TransferAtCertifiedHead)
                                /\ suffixClosed_S_TransferFollowsPublish)
                              /\ suffixClosed_S_DroppedNeverReturns)
                            /\ suffixClosed_S_UnnamedHoldsNothing)
                          /\ suffixClosed_S_ColdOpenIsEmpty)
                        /\ suffixClosed_S_ClosedEndExact)
                      /\ suffixClosed_S_TransferNamesOwnCheckpoint)
                    /\ suffixClosed_S_AttemptsApart)
                  /\ suffixClosed_S_NoLateReturn)
                /\ suffixClosed_S_StoredRangeOrdered)
              /\ suffixClosed_S_LoadServesItsReplay)
            /\ suffixClosed_S_DamageFromFault)
          /\ suffixClosed_S_LostBlockReported)
        /\ suffixClosed_S_LandingsWithinRun)
      /\ suffixClosed_S_TransferKeepsRecord)
    /\ suffixClosed_S_DrainLossAccountsDamage

(*
  @type: (() => Bool);
*)
suffixClosed_S_lose ==
  (suffixClosed_S_tenureOpen \/ suffixClosed_S_phase = "loaded")
    /\ suffixClosed_S_tick("lose")
    /\ suffixClosed_S_phase' := "lost"
    /\ suffixClosed_S_sameLog
    /\ suffixClosed_S_sameMedia
    /\ suffixClosed_S_sameStore
    /\ suffixClosed_S_drainPublished' := FALSE
    /\ suffixClosed_S_sameLive

(*
  @type: ((Set({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }), Bool, Str) => Bool);
*)
suffixClosed_S_replay(suffixClosed_S_late_4666, suffixClosed_S_writes_4666, suffixClosed_S_act_4666) ==
  LET (*@type: (() => Bool); *) suffixClosed_S_cold == ~suffixClosed_S_named IN
  LET (*
    @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Int);
  *)
  suffixClosed_S_firstHole(suffixClosed_S_sfx_3902) ==
    LET (*
      @type: ((Int, Int) => Int);
    *)
    __QUINT_LAMBDA5(suffixClosed_S_h_3900, suffixClosed_S_l_3900) ==
      IF suffixClosed_S_l_3900 < suffixClosed_S_h_3900
        /\ ~(suffixClosed_S_whole(suffixClosed_S_sfx_3902, suffixClosed_S_l_3900))
      THEN suffixClosed_S_l_3900
      ELSE suffixClosed_S_h_3900
    IN
    ApaFoldSet(__QUINT_LAMBDA5, suffixClosed_S_sfx_3902["end"], (suffixClosed_S_lsns(suffixClosed_S_sfx_3902)))
  IN
  LET (*
    @type: (() => Set(<<Int, { certified: Int, end: Int, session: Int, start: Int }>>));
  *)
  suffixClosed_S_levels ==
    {
      <<
        suffixClosed_S_k_3916, (suffixClosed_S_suffixes)[
          (suffixClosed_S_k_3916 - 1 + 1)
        ]
      >>:
        suffixClosed_S_k_3916 \in 1 .. Len((suffixClosed_S_suffixes))
    }
  IN
  LET (*
    @type: (() => Set(<<Int, Int>>));
  *)
  suffixClosed_S_frontier ==
    LET (*
      @type: ((Set(<<Int, Int>>), <<Int, { certified: Int, end: Int, session: Int, start: Int }>>) => Set(<<Int, Int>>));
    *)
    __QUINT_LAMBDA6(suffixClosed_S_acc_3955, suffixClosed_S_ks_3955) ==
      suffixClosed_S_acc_3955
        \union {
          <<suffixClosed_S_ks_3955[1], suffixClosed_S_r_3952["old"]>>:
            suffixClosed_S_r_3952 \in
              {
                suffixClosed_S_r_3942 \in
                  suffixClosed_S_recordsOf(suffixClosed_S_ks_3955[2], (suffixClosed_S_lsns(suffixClosed_S_ks_3955[
                    2
                  ]))):
                  suffixClosed_S_r_3942["kind"] /= "ins"
              }
        }
    IN
    ApaFoldSet(__QUINT_LAMBDA6, {}, (suffixClosed_S_levels))
  IN
  LET (*
    @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Set(Int));
  *)
  suffixClosed_S_counted(suffixClosed_S_sfx_3974) ==
    {
      suffixClosed_S_l_3972 \in suffixClosed_S_lsns(suffixClosed_S_sfx_3974):
        suffixClosed_S_l_3972
            < suffixClosed_S_firstInvalid(suffixClosed_S_sfx_3974)
          \/ suffixClosed_S_damagedAt(suffixClosed_S_sfx_3974)
    }
  IN
  LET (*
    @type: (() => Set(<<Int, Int>>));
  *)
  suffixClosed_S_excluded ==
    suffixClosed_S_frontier
      \intersect LET (*
        @type: ((Set(<<Int, Int>>), <<Int, { certified: Int, end: Int, session: Int, start: Int }>>) => Set(<<Int, Int>>));
      *)
      __QUINT_LAMBDA7(suffixClosed_S_acc_4001, suffixClosed_S_ks_4001) ==
        suffixClosed_S_acc_4001
          \union {
            <<suffixClosed_S_ks_4001[1], suffixClosed_S_r_3998["old"]>>:
              suffixClosed_S_r_3998 \in
                suffixClosed_S_recordsOf(suffixClosed_S_ks_4001[2], (suffixClosed_S_counted(suffixClosed_S_ks_4001[
                  2
                ])))
          }
      IN
      ApaFoldSet(__QUINT_LAMBDA7, {}, (suffixClosed_S_levels))
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixClosed_S_inserted ==
    LET (*
      @type: ((Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>), <<Int, { certified: Int, end: Int, session: Int, start: Int }>>) => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
    *)
    __QUINT_LAMBDA8(suffixClosed_S_acc_4044, suffixClosed_S_ks_4044) ==
      suffixClosed_S_acc_4044
        \union {
          <<suffixClosed_S_ks_4044[1], suffixClosed_S_r_4041>>:
            suffixClosed_S_r_4041 \in
              {
                suffixClosed_S_r_4033 \in
                  suffixClosed_S_recordsOf(suffixClosed_S_ks_4044[2], {
                    suffixClosed_S_l_4024 \in
                      suffixClosed_S_lsns(suffixClosed_S_ks_4044[2]):
                      suffixClosed_S_l_4024
                        < suffixClosed_S_firstHole(suffixClosed_S_ks_4044[2])
                  }):
                  suffixClosed_S_r_4033["kind"] /= "rem"
              }
        }
    IN
    ApaFoldSet(__QUINT_LAMBDA8, {}, (suffixClosed_S_levels))
  IN
  LET (*
    @type: (() => Set(Int));
  *)
  suffixClosed_S_dropped ==
    LET (*
      @type: ((Set(Int), <<Int, { certified: Int, end: Int, session: Int, start: Int }>>) => Set(Int));
    *)
    __QUINT_LAMBDA9(suffixClosed_S_acc_4089, suffixClosed_S_ks_4089) ==
      suffixClosed_S_acc_4089
        \union {
          suffixClosed_S_r_4086["id"]:
            suffixClosed_S_r_4086 \in
              {
                suffixClosed_S_r_4080 \in
                  suffixClosed_S_recordsOf(suffixClosed_S_ks_4089[2], {
                    suffixClosed_S_l_4071 \in
                      suffixClosed_S_lsns(suffixClosed_S_ks_4089[2]):
                      suffixClosed_S_l_4071
                          >= suffixClosed_S_firstHole(suffixClosed_S_ks_4089[2])
                        /\ suffixClosed_S_damagedAt(suffixClosed_S_ks_4089[2])
                  }):
                  suffixClosed_S_r_4080["kind"] /= "rem"
              }
        }
    IN
    ApaFoldSet(__QUINT_LAMBDA9, {}, (suffixClosed_S_levels))
  IN
  LET (*
    @type: ((Int) => { ins: Set(Int), rem: Set(Int) });
  *)
  suffixClosed_S_took(suffixClosed_S_k_4130) ==
    [ins |->
        {
          suffixClosed_S_p_4110[2]["id"]:
            suffixClosed_S_p_4110 \in
              {
                suffixClosed_S_p_4102 \in suffixClosed_S_inserted:
                  suffixClosed_S_p_4102[1] = suffixClosed_S_k_4130
              }
        },
      rem |->
        {
          suffixClosed_S_p_4126[2]:
            suffixClosed_S_p_4126 \in
              {
                suffixClosed_S_p_4120 \in suffixClosed_S_excluded:
                  suffixClosed_S_p_4120[1] = suffixClosed_S_k_4130
              }
        }]
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixClosed_S_eligible ==
    {
      suffixClosed_S_p_4156 \in
        {
          <<0, suffixClosed_S_r_4137>>:
            suffixClosed_S_r_4137 \in suffixClosed_S_base
        }
          \union suffixClosed_S_inserted:
        ~(\E suffixClosed_S_x_4153 \in suffixClosed_S_excluded:
          suffixClosed_S_x_4153[2] = suffixClosed_S_p_4156[2]["id"])
    }
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixClosed_S_candidates ==
    {
      suffixClosed_S_p_4188 \in suffixClosed_S_eligible:
        \A suffixClosed_S_q_4186 \in suffixClosed_S_eligible:
          suffixClosed_S_q_4186[2]["key"] /= suffixClosed_S_p_4188[2]["key"]
            \/ suffixClosed_S_q_4186[2]["id"] <= suffixClosed_S_p_4188[2]["id"]
    }
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixClosed_S_loaded ==
    {
      suffixClosed_S_p_4220 \in suffixClosed_S_candidates:
        \A suffixClosed_S_q_4218 \in suffixClosed_S_candidates:
          (suffixClosed_S_q_4218 = suffixClosed_S_p_4220
              \/ suffixClosed_S_q_4218[2]["unit"]
                /= suffixClosed_S_p_4220[2]["unit"])
            \/ suffixClosed_S_q_4218[1] < suffixClosed_S_p_4220[1]
    }
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixClosed_S_superseded ==
    {
      suffixClosed_S_p_4253 \in suffixClosed_S_eligible:
        ~(suffixClosed_S_p_4253 \in suffixClosed_S_candidates)
          \/ (\E suffixClosed_S_q_4250 \in suffixClosed_S_candidates:
            suffixClosed_S_q_4250[2]["unit"] = suffixClosed_S_p_4253[2]["unit"]
              /\ suffixClosed_S_q_4250[1] > suffixClosed_S_p_4253[1])
    }
  IN
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_floor ==
    IF suffixClosed_S_cold THEN suffixClosed_S_reserved ELSE suffixClosed_S_cut
  IN
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_capacityNext ==
    (IF suffixClosed_S_floor < suffixClosed_S_reserved
    THEN suffixClosed_S_floor
    ELSE suffixClosed_S_reserved)
      + suffixClosed_S_J
  IN
  LET (*
    @type: (() => Bool);
  *)
  suffixClosed_S_bare == Len((suffixClosed_S_suffixes)) = 0
  IN
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_end ==
    IF suffixClosed_S_bare
      \/ suffixClosed_S_firstInvalid((suffixClosed_S_last((suffixClosed_S_suffixes))))
        <= (suffixClosed_S_last((suffixClosed_S_suffixes)))["certified"]
    THEN 0
    ELSE suffixClosed_S_firstInvalid((suffixClosed_S_last((suffixClosed_S_suffixes))))
  IN
  LET (*
    @type: (() => Bool);
  *)
  suffixClosed_S_refused == suffixClosed_S_damaged
  IN
  LET (*
    @type: (() => Bool);
  *)
  suffixClosed_S_opens ==
    suffixClosed_S_cold
      \/ (suffixClosed_S_writes_4666 /\ ~suffixClosed_S_refused)
  IN
  LET (*
    @type: (() => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
  *)
  suffixClosed_S_installed ==
    IF suffixClosed_S_refused
    THEN {}
    ELSE {
      suffixClosed_S_p_4307[2]:
        suffixClosed_S_p_4307 \in suffixClosed_S_loaded
    }
  IN
  LET (*
    @type: (() => Set(Int));
  *)
  suffixClosed_S_unloaded ==
    {
      suffixClosed_S_id_4327 \in 1 .. suffixClosed_S_nextId - 1:
        ~(\E suffixClosed_S_r_4324 \in suffixClosed_S_installed:
          suffixClosed_S_r_4324["id"] = suffixClosed_S_id_4327)
    }
  IN
  suffixClosed_S_phase \in { "lost", "transferred", "dropped" }
    /\ suffixClosed_S_tick((IF suffixClosed_S_cold
    THEN "coldOpen"
    ELSE IF suffixClosed_S_phase = "transferred"
    THEN "handoffRecover"
    ELSE suffixClosed_S_act_4666))
    /\ suffixClosed_S_phase'
      := (IF suffixClosed_S_opens
      THEN "serving"
      ELSE IF suffixClosed_S_refused THEN "refused" ELSE "loaded")
    /\ suffixClosed_S_pending'
      := {
        suffixClosed_S_sent(suffixClosed_S_b_4359):
          suffixClosed_S_b_4359 \in suffixClosed_S_late_4666
      }
    /\ suffixClosed_S_region' := suffixClosed_S_region
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_durable' := suffixClosed_S_reserved
    /\ suffixClosed_S_certified' := suffixClosed_S_reserved
    /\ suffixClosed_S_liveAt' := (SetAsFun({}))
    /\ suffixClosed_S_durableLive' := (suffixClosed_S_installed)
    /\ suffixClosed_S_before'
      := (IF suffixClosed_S_cold THEN {} ELSE suffixClosed_S_durableLive)
    /\ suffixClosed_S_chain'
      := (IF suffixClosed_S_opens /\ suffixClosed_S_end > 0
      THEN suffixClosed_S_raised((suffixClosed_S_suffixes), (suffixClosed_S_end))
      ELSE suffixClosed_S_suffixes)
    /\ suffixClosed_S_owed'
      := (IF suffixClosed_S_opens \/ suffixClosed_S_refused
      THEN 0
      ELSE suffixClosed_S_end)
    /\ suffixClosed_S_applied'
      := (IF suffixClosed_S_bare
      THEN suffixClosed_S_applied
      ELSE LET (*
        @type: (() => (Int -> { ins: Set(Int), rem: Set(Int) }));
      *)
      __quint_var0 == suffixClosed_S_applied
      IN
      LET (*@type: (() => Set(Int)); *) __quint_var1 == DOMAIN __quint_var0 IN
      [
        __quint_var2 \in
          {(suffixClosed_S_last((suffixClosed_S_suffixes)))["session"]}
            \union __quint_var1 |->
          IF __quint_var2
            = (suffixClosed_S_last((suffixClosed_S_suffixes)))["session"]
          THEN suffixClosed_S_took((Len((suffixClosed_S_suffixes))))
          ELSE (__quint_var0)[__quint_var2]
      ])
    /\ suffixClosed_S_departed'
      := {
        suffixClosed_S_ks_4450[2]["session"]:
          suffixClosed_S_ks_4450 \in
            {
              suffixClosed_S_ks_4442 \in suffixClosed_S_levels:
                suffixClosed_S_ks_4442[1] < Len((suffixClosed_S_suffixes))
                  /\ suffixClosed_S_took(suffixClosed_S_ks_4442[1])
                    /= suffixClosed_S_applied[
                      suffixClosed_S_ks_4442[2]["session"]
                    ]
            }
      }
    /\ suffixClosed_S_cut' := (suffixClosed_S_floor)
    /\ suffixClosed_S_base' := suffixClosed_S_base
    /\ suffixClosed_S_named' := suffixClosed_S_named
    /\ suffixClosed_S_passCut' := (-1)
    /\ suffixClosed_S_passBase' := {}
    /\ suffixClosed_S_recovered'
      := {
        suffixClosed_S_p_4475[2]:
          suffixClosed_S_p_4475 \in suffixClosed_S_loaded
      }
    /\ suffixClosed_S_damage' := (suffixClosed_S_damaged)
    /\ suffixClosed_S_conflict'
      := (Cardinality((suffixClosed_S_loaded))
        + Cardinality((suffixClosed_S_superseded))
        /= Cardinality((suffixClosed_S_eligible)))
    /\ suffixClosed_S_excludedIds'
      := {
        suffixClosed_S_p_4497[2]:
          suffixClosed_S_p_4497 \in suffixClosed_S_excluded
      }
    /\ suffixClosed_S_supersededIds'
      := {
        suffixClosed_S_p_4508[2]["id"]:
          suffixClosed_S_p_4508 \in suffixClosed_S_superseded
      }
    /\ suffixClosed_S_droppedIds' := (suffixClosed_S_dropped)
    /\ suffixClosed_S_session' := (suffixClosed_S_session + 2)
    /\ suffixClosed_S_drainPublished' := FALSE
    /\ suffixClosed_S_live' := (suffixClosed_S_installed)
    /\ suffixClosed_S_ever' := suffixClosed_S_ever
    /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
    /\ suffixClosed_S_held' := {}
    /\ suffixClosed_S_payload' := suffixClosed_S_payload
    /\ suffixClosed_S_removedIds' := suffixClosed_S_removedIds
    /\ suffixClosed_S_insAt' := suffixClosed_S_insAt
    /\ suffixClosed_S_damagedLsns' := suffixClosed_S_damagedLsns
    /\ suffixClosed_S_missed' := (suffixClosed_S_unloaded)
    /\ suffixClosed_S_gone'
      := (IF suffixClosed_S_cold
        \/ (suffixClosed_S_opens
          /\ suffixClosed_S_reserved < suffixClosed_S_capacityNext)
      THEN suffixClosed_S_gone \union suffixClosed_S_unloaded
      ELSE suffixClosed_S_gone)
    /\ suffixClosed_S_tombAt'
      := (IF (suffixClosed_S_opens
          /\ suffixClosed_S_reserved < suffixClosed_S_capacityNext)
        /\ ~suffixClosed_S_bare
      THEN suffixClosed_S_openTombs((IF suffixClosed_S_end > 0
      THEN suffixClosed_S_end
      ELSE (suffixClosed_S_last((suffixClosed_S_suffixes)))["certified"]))
      ELSE suffixClosed_S_tombAt)
    /\ suffixClosed_S_lsnHead' := suffixClosed_S_reserved
    /\ suffixClosed_S_open' := <<>>
    /\ suffixClosed_S_capacity' := (suffixClosed_S_capacityNext)
    /\ suffixClosed_S_start' := suffixClosed_S_reserved
    /\ suffixClosed_S_origin' := suffixClosed_S_reserved
    /\ suffixClosed_S_ring' := "once"
    /\ suffixClosed_S_seenFloor'
      := (suffixClosed_S_lower((suffixClosed_S_floor), suffixClosed_S_reserved))
    /\ suffixClosed_S_stray' := {}
    /\ suffixClosed_S_hidden' := {}
    /\ suffixClosed_S_askedCut' := (-1)
    /\ suffixClosed_S_askedBase' := {}
    /\ suffixClosed_S_askedRaises' := FALSE
    /\ suffixClosed_S_askedLanded' := FALSE
    /\ suffixClosed_S_reserved'
      := (IF ~suffixClosed_S_opens
      THEN suffixClosed_S_reserved
      ELSE IF suffixClosed_S_reserved + suffixClosed_S_RESERVE
        < suffixClosed_S_capacityNext
      THEN suffixClosed_S_reserved + suffixClosed_S_RESERVE
      ELSE suffixClosed_S_capacityNext)

(*
  @type: (() => Bool);
*)
suffixClosed_S_publishPass ==
  suffixClosed_S_phase \in { "serving", "fillsStopped" }
    /\ suffixClosed_S_passCut >= 0
    /\ suffixClosed_S_tick("publishPass")
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_closing((~suffixClosed_S_recorded))
    /\ suffixClosed_S_askedCut < 0
    /\ suffixClosed_S_sameAttempts
    /\ suffixClosed_S_sameAsked
    /\ suffixClosed_S_floorSettles(suffixClosed_S_passCut)
    /\ suffixClosed_S_lsnHead' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_open' := suffixClosed_S_open
    /\ suffixClosed_S_reserved' := suffixClosed_S_reserved
    /\ suffixClosed_S_region' := suffixClosed_S_region
    /\ suffixClosed_S_pending' := suffixClosed_S_pending
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_durable' := suffixClosed_S_durable
    /\ suffixClosed_S_certified' := suffixClosed_S_certified
    /\ suffixClosed_S_liveAt'
      := [
        suffixClosed_S_l_3416 \in
          {
            suffixClosed_S_l_3410 \in DOMAIN suffixClosed_S_liveAt:
              suffixClosed_S_l_3410 >= suffixClosed_S_passCut
          } |->
          suffixClosed_S_liveAt[suffixClosed_S_l_3416]
      ]
    /\ suffixClosed_S_durableLive'
      := (IF suffixClosed_S_durable > suffixClosed_S_passCut
      THEN suffixClosed_S_durableLive
      ELSE suffixClosed_S_passBase)
    /\ suffixClosed_S_before' := suffixClosed_S_before
    /\ suffixClosed_S_cut' := suffixClosed_S_passCut
    /\ suffixClosed_S_base' := suffixClosed_S_passBase
    /\ suffixClosed_S_named' := suffixClosed_S_named
    /\ suffixClosed_S_passCut' := (-1)
    /\ suffixClosed_S_passBase' := {}
    /\ suffixClosed_S_recovered' := suffixClosed_S_recovered
    /\ suffixClosed_S_damage' := suffixClosed_S_damage
    /\ suffixClosed_S_conflict' := suffixClosed_S_conflict
    /\ suffixClosed_S_excludedIds' := suffixClosed_S_excludedIds
    /\ suffixClosed_S_supersededIds' := suffixClosed_S_supersededIds
    /\ suffixClosed_S_droppedIds' := suffixClosed_S_droppedIds
    /\ suffixClosed_S_session' := suffixClosed_S_session
    /\ suffixClosed_S_owed' := suffixClosed_S_owed
    /\ suffixClosed_S_applied' := suffixClosed_S_applied
    /\ suffixClosed_S_departed' := suffixClosed_S_departed
    /\ suffixClosed_S_chain'
      := (LET (*
        @type: ((Seq({ certified: Int, end: Int, session: Int, start: Int }), { certified: Int, end: Int, session: Int, start: Int }) => Seq({ certified: Int, end: Int, session: Int, start: Int }));
      *)
      __QUINT_LAMBDA10(suffixClosed_S_kept_3491, suffixClosed_S_sfx_3491) ==
        IF suffixClosed_S_sfx_3491["end"] <= suffixClosed_S_passCut
        THEN suffixClosed_S_kept_3491
        ELSE Append(suffixClosed_S_kept_3491, suffixClosed_S_sfx_3491)
      IN
      ApaFoldSeqLeft(__QUINT_LAMBDA10, <<>>, suffixClosed_S_chain))
    /\ suffixClosed_S_drainPublished' := suffixClosed_S_drainPublished

(*
  @type: ((Str) => Bool);
*)
suffixClosed_S_refuse(suffixClosed_S_act_1119) ==
  suffixClosed_S_tick(suffixClosed_S_act_1119)
    /\ suffixClosed_S_sameLog
    /\ suffixClosed_S_sameMedia
    /\ suffixClosed_S_sameRecord
    /\ suffixClosed_S_sameLive
    /\ suffixClosed_S_phase' := suffixClosed_S_phase

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }, Str) => Bool);
*)
suffixClosed_S_stage(suffixClosed_S_r_1297, suffixClosed_S_act_1297) ==
  suffixClosed_S_appending
    /\ Len(suffixClosed_S_open) = 0
    /\ suffixClosed_S_tick(suffixClosed_S_act_1297)
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_sameMedia
    /\ suffixClosed_S_sameRecord
    /\ suffixClosed_S_open' := <<suffixClosed_S_r_1297>>
    /\ suffixClosed_S_lsnHead' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_reserved' := suffixClosed_S_reserved
    /\ suffixClosed_S_capacity' := suffixClosed_S_capacity
    /\ suffixClosed_S_start' := suffixClosed_S_start

(*
  @type: (() => Bool);
*)
suffixClosed_S_seal ==
  LET (*
    @type: (() => Int);
  *)
  suffixClosed_S_blocks ==
    IF suffixClosed_S_open[(0 + 1)]["split"] THEN 2 ELSE 1
  IN
  suffixClosed_S_appending
    /\ Len(suffixClosed_S_open) = 1
    /\ suffixClosed_S_tick("seal")
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_sameRecord
    /\ suffixClosed_S_live' := suffixClosed_S_live
    /\ suffixClosed_S_ever' := suffixClosed_S_ever
    /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
    /\ suffixClosed_S_held' := suffixClosed_S_held
    /\ suffixClosed_S_payload' := suffixClosed_S_payload
    /\ suffixClosed_S_removedIds' := suffixClosed_S_removedIds
    /\ suffixClosed_S_damagedLsns' := suffixClosed_S_damagedLsns
    /\ suffixClosed_S_sameLate
    /\ suffixClosed_S_tombAt'
      := (IF suffixClosed_S_open[(0 + 1)]["kind"] = "ins"
      THEN suffixClosed_S_tombAt
      ELSE LET (*
        @type: (() => (Int -> <<Int, Int>>));
      *)
      __quint_var3 == suffixClosed_S_tombAt
      IN
      LET (*@type: (() => Set(Int)); *) __quint_var4 == DOMAIN __quint_var3 IN
      [
        __quint_var5 \in
          {suffixClosed_S_open[(0 + 1)]["old"]} \union __quint_var4 |->
          IF __quint_var5 = suffixClosed_S_open[(0 + 1)]["old"]
          THEN <<
            suffixClosed_S_lsnHead, ((suffixClosed_S_lsnHead
              + suffixClosed_S_blocks)
              - 1)
          >>
          ELSE (__quint_var3)[__quint_var5]
      ])
    /\ suffixClosed_S_insAt'
      := (IF suffixClosed_S_open[(0 + 1)]["kind"] /= "rem"
      THEN LET (*
        @type: (() => (Int -> Int));
      *)
      __quint_var6 == suffixClosed_S_insAt
      IN
      LET (*@type: (() => Set(Int)); *) __quint_var7 == DOMAIN __quint_var6 IN
      [
        __quint_var8 \in
          {suffixClosed_S_open[(0 + 1)]["id"]} \union __quint_var7 |->
          IF __quint_var8 = suffixClosed_S_open[(0 + 1)]["id"]
          THEN suffixClosed_S_lsnHead
          ELSE (__quint_var6)[__quint_var8]
      ]
      ELSE suffixClosed_S_insAt)
    /\ suffixClosed_S_sameRing
    /\ suffixClosed_S_lsnHead'
      := (suffixClosed_S_lsnHead + suffixClosed_S_blocks)
    /\ suffixClosed_S_open' := <<>>
    /\ suffixClosed_S_reserved' := suffixClosed_S_reserved
    /\ suffixClosed_S_capacity' := suffixClosed_S_capacity
    /\ suffixClosed_S_start' := suffixClosed_S_start
    /\ suffixClosed_S_region' := suffixClosed_S_region
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_durable' := suffixClosed_S_durable
    /\ suffixClosed_S_certified' := suffixClosed_S_certified
    /\ suffixClosed_S_durableLive' := suffixClosed_S_durableLive
    /\ suffixClosed_S_before' := suffixClosed_S_before
    /\ suffixClosed_S_liveAt'
      := (LET (*
        @type: (() => (Int -> Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int })));
      *)
      __quint_var9 == suffixClosed_S_liveAt
      IN
      LET (*@type: (() => Set(Int)); *) __quint_var10 == DOMAIN __quint_var9 IN
      [
        __quint_var11 \in
          {((suffixClosed_S_lsnHead + suffixClosed_S_blocks) - 1)}
            \union __quint_var10 |->
          IF __quint_var11
            = (suffixClosed_S_lsnHead + suffixClosed_S_blocks) - 1
          THEN suffixClosed_S_live
          ELSE (__quint_var9)[__quint_var11]
      ])
    /\ suffixClosed_S_pending'
      := ((suffixClosed_S_pending
        \union {[lsn |-> suffixClosed_S_lsnHead,
          session |-> suffixClosed_S_session,
          recs |-> suffixClosed_S_open,
          damaged |-> FALSE,
          command |-> -1]})
        \union (IF suffixClosed_S_blocks = 2
        THEN {[lsn |-> suffixClosed_S_lsnHead + 1,
          session |-> suffixClosed_S_session,
          recs |-> <<>>,
          damaged |-> FALSE,
          command |-> -1]}
        ELSE {}))

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Bool);
*)
suffixClosed_S_land(suffixClosed_S_b_1891) ==
  suffixClosed_S_b_1891 \in suffixClosed_S_pending
    /\ suffixClosed_S_outstanding(suffixClosed_S_b_1891)
    /\ suffixClosed_S_region[(suffixClosed_S_b_1891["lsn"] % suffixClosed_S_J)][
      "lsn"
    ]
      < suffixClosed_S_b_1891["lsn"]
    /\ suffixClosed_S_tick("land")
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_sameLog
    /\ suffixClosed_S_sameRecord
    /\ suffixClosed_S_sameLive
    /\ suffixClosed_S_sameRing
    /\ suffixClosed_S_region'
      := [
        suffixClosed_S_region EXCEPT
          ![suffixClosed_S_b_1891["lsn"] % suffixClosed_S_J] =
            suffixClosed_S_sent(suffixClosed_S_b_1891)
      ]
    /\ suffixClosed_S_replaced'
      := suffixClosed_S_region[
        (suffixClosed_S_b_1891["lsn"] % suffixClosed_S_J)
      ][
        "lsn"
      ]
    /\ suffixClosed_S_pending'
      := (suffixClosed_S_pending \ {suffixClosed_S_b_1891})
    /\ suffixClosed_S_durable' := suffixClosed_S_durable
    /\ suffixClosed_S_certified' := suffixClosed_S_certified
    /\ suffixClosed_S_liveAt' := suffixClosed_S_liveAt
    /\ suffixClosed_S_durableLive' := suffixClosed_S_durableLive
    /\ suffixClosed_S_before' := suffixClosed_S_before

(*
  @type: ((Int) => Bool);
*)
suffixClosed_S_corrupt(suffixClosed_S_u_3592) ==
  suffixClosed_S_region[suffixClosed_S_u_3592]["lsn"] >= 0
    /\ ~(suffixClosed_S_region[suffixClosed_S_u_3592]["damaged"])
    /\ suffixClosed_S_tick("corrupt")
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_sameLog
    /\ suffixClosed_S_sameRecord
    /\ suffixClosed_S_sameRing
    /\ suffixClosed_S_sameLate
    /\ suffixClosed_S_live' := suffixClosed_S_live
    /\ suffixClosed_S_ever' := suffixClosed_S_ever
    /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
    /\ suffixClosed_S_held' := suffixClosed_S_held
    /\ suffixClosed_S_payload' := suffixClosed_S_payload
    /\ suffixClosed_S_removedIds' := suffixClosed_S_removedIds
    /\ suffixClosed_S_tombAt' := suffixClosed_S_tombAt
    /\ suffixClosed_S_insAt' := suffixClosed_S_insAt
    /\ suffixClosed_S_damagedLsns'
      := (suffixClosed_S_damagedLsns
        \union {suffixClosed_S_region[suffixClosed_S_u_3592]["lsn"]})
    /\ suffixClosed_S_region'
      := [
        suffixClosed_S_region EXCEPT
          ![suffixClosed_S_u_3592] =
            [
              suffixClosed_S_region[suffixClosed_S_u_3592] EXCEPT
                !["damaged"] = TRUE
            ]
      ]
    /\ suffixClosed_S_pending' := suffixClosed_S_pending
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_durable' := suffixClosed_S_durable
    /\ suffixClosed_S_certified' := suffixClosed_S_certified
    /\ suffixClosed_S_liveAt' := suffixClosed_S_liveAt
    /\ suffixClosed_S_durableLive' := suffixClosed_S_durableLive
    /\ suffixClosed_S_before' := suffixClosed_S_before

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Bool);
*)
suffixClosed_S_complete(suffixClosed_S_b_2018) ==
  suffixClosed_S_tenureOpen
    /\ suffixClosed_S_b_2018 \in suffixClosed_S_pending
    /\ suffixClosed_S_b_2018["lsn"] = suffixClosed_S_durable
    /\ suffixClosed_S_tick("complete")
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_sameRecord
    /\ suffixClosed_S_lsnHead' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_open' := suffixClosed_S_open
    /\ suffixClosed_S_reserved' := suffixClosed_S_reserved
    /\ suffixClosed_S_start' := suffixClosed_S_start
    /\ suffixClosed_S_capacity'
      := (suffixClosed_S_room(suffixClosed_S_seenFloor, (suffixClosed_S_durable
        + 1)))
    /\ suffixClosed_S_sameAsked
    /\ suffixClosed_S_sameReach
    /\ suffixClosed_S_stray' := suffixClosed_S_stray
    /\ suffixClosed_S_hidden'
      := {
        suffixClosed_S_h_1944 \in suffixClosed_S_hidden:
          suffixClosed_S_h_1944["lsn"] /= suffixClosed_S_b_2018["lsn"]
      }
    /\ suffixClosed_S_region'
      := [
        suffixClosed_S_region EXCEPT
          ![suffixClosed_S_b_2018["lsn"] % suffixClosed_S_J] =
            suffixClosed_S_sent(suffixClosed_S_b_2018)
      ]
    /\ suffixClosed_S_replaced'
      := (suffixClosed_S_displaced(suffixClosed_S_b_2018))
    /\ suffixClosed_S_pending'
      := (suffixClosed_S_pending \ {suffixClosed_S_b_2018})
    /\ suffixClosed_S_durable' := (suffixClosed_S_durable + 1)
    /\ suffixClosed_S_certified' := suffixClosed_S_certified
    /\ suffixClosed_S_liveAt' := suffixClosed_S_liveAt
    /\ suffixClosed_S_before' := suffixClosed_S_before
    /\ suffixClosed_S_durableLive'
      := (IF suffixClosed_S_b_2018["lsn"] \in DOMAIN suffixClosed_S_liveAt
      THEN suffixClosed_S_liveAt[suffixClosed_S_b_2018["lsn"]]
      ELSE suffixClosed_S_durableLive)
    /\ suffixClosed_S_live' := suffixClosed_S_live
    /\ suffixClosed_S_ever' := suffixClosed_S_ever
    /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
    /\ suffixClosed_S_payload' := suffixClosed_S_payload
    /\ suffixClosed_S_sameGhost
    /\ suffixClosed_S_held'
      := (suffixClosed_S_held \ suffixClosed_S_releases(suffixClosed_S_b_2018))

(*
  @type: (() => Bool);
*)
suffixClosed_S_publish ==
  suffixClosed_S_phase \in { "serving", "fillsStopped" }
    /\ Len(suffixClosed_S_open) = 0
    /\ suffixClosed_S_passCut < 0
    /\ suffixClosed_S_tick("publish")
    /\ suffixClosed_S_askedCut < 0
    /\ suffixClosed_S_sameAttempts
    /\ suffixClosed_S_sameAsked
    /\ suffixClosed_S_floorSettles(suffixClosed_S_lsnHead)
    /\ suffixClosed_S_phase'
      := (IF suffixClosed_S_phase = "fillsStopped"
      THEN "published"
      ELSE suffixClosed_S_phase)
    /\ suffixClosed_S_closing((~suffixClosed_S_recorded))
    /\ suffixClosed_S_lsnHead' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_open' := suffixClosed_S_open
    /\ suffixClosed_S_reserved' := suffixClosed_S_reserved
    /\ suffixClosed_S_region' := suffixClosed_S_region
    /\ suffixClosed_S_pending' := suffixClosed_S_pending
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_durable' := suffixClosed_S_durable
    /\ suffixClosed_S_certified' := suffixClosed_S_certified
    /\ suffixClosed_S_liveAt'
      := [
        suffixClosed_S_l_3200 \in
          {
            suffixClosed_S_l_3194 \in DOMAIN suffixClosed_S_liveAt:
              suffixClosed_S_l_3194 >= suffixClosed_S_lsnHead
          } |->
          suffixClosed_S_liveAt[suffixClosed_S_l_3200]
      ]
    /\ suffixClosed_S_durableLive' := suffixClosed_S_live
    /\ suffixClosed_S_before' := suffixClosed_S_before
    /\ suffixClosed_S_cut' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_base' := suffixClosed_S_live
    /\ suffixClosed_S_named' := TRUE
    /\ suffixClosed_S_passCut' := suffixClosed_S_passCut
    /\ suffixClosed_S_passBase' := suffixClosed_S_passBase
    /\ suffixClosed_S_recovered' := suffixClosed_S_recovered
    /\ suffixClosed_S_damage' := suffixClosed_S_damage
    /\ suffixClosed_S_conflict' := suffixClosed_S_conflict
    /\ suffixClosed_S_excludedIds' := suffixClosed_S_excludedIds
    /\ suffixClosed_S_supersededIds' := suffixClosed_S_supersededIds
    /\ suffixClosed_S_droppedIds' := suffixClosed_S_droppedIds
    /\ suffixClosed_S_session' := suffixClosed_S_session
    /\ suffixClosed_S_owed' := suffixClosed_S_owed
    /\ suffixClosed_S_applied' := suffixClosed_S_applied
    /\ suffixClosed_S_departed' := suffixClosed_S_departed
    /\ suffixClosed_S_chain'
      := (LET (*
        @type: ((Seq({ certified: Int, end: Int, session: Int, start: Int }), { certified: Int, end: Int, session: Int, start: Int }) => Seq({ certified: Int, end: Int, session: Int, start: Int }));
      *)
      __QUINT_LAMBDA14(suffixClosed_S_kept_3269, suffixClosed_S_sfx_3269) ==
        IF suffixClosed_S_sfx_3269["end"] <= suffixClosed_S_lsnHead
        THEN suffixClosed_S_kept_3269
        ELSE Append(suffixClosed_S_kept_3269, suffixClosed_S_sfx_3269)
      IN
      ApaFoldSeqLeft(__QUINT_LAMBDA14, <<>>, suffixClosed_S_chain))
    /\ suffixClosed_S_drainPublished' := (suffixClosed_S_phase = "fillsStopped")

(*
  @type: (() => Bool);
*)
suffixClosed_S_startPass ==
  suffixClosed_S_phase = "serving"
    /\ suffixClosed_S_named
    /\ Len(suffixClosed_S_open) = 0
    /\ suffixClosed_S_passCut < 0
    /\ suffixClosed_S_tick("startPass")
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_sameLog
    /\ suffixClosed_S_sameMedia
    /\ suffixClosed_S_askedCut < 0
    /\ suffixClosed_S_sameLive
    /\ suffixClosed_S_chain' := suffixClosed_S_chain
    /\ suffixClosed_S_owed' := suffixClosed_S_owed
    /\ suffixClosed_S_applied' := suffixClosed_S_applied
    /\ suffixClosed_S_departed' := suffixClosed_S_departed
    /\ suffixClosed_S_cut' := suffixClosed_S_cut
    /\ suffixClosed_S_base' := suffixClosed_S_base
    /\ suffixClosed_S_named' := suffixClosed_S_named
    /\ suffixClosed_S_recovered' := suffixClosed_S_recovered
    /\ suffixClosed_S_damage' := suffixClosed_S_damage
    /\ suffixClosed_S_conflict' := suffixClosed_S_conflict
    /\ suffixClosed_S_excludedIds' := suffixClosed_S_excludedIds
    /\ suffixClosed_S_supersededIds' := suffixClosed_S_supersededIds
    /\ suffixClosed_S_droppedIds' := suffixClosed_S_droppedIds
    /\ suffixClosed_S_session' := suffixClosed_S_session
    /\ suffixClosed_S_passCut' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_passBase' := suffixClosed_S_live
    /\ suffixClosed_S_drainPublished' := suffixClosed_S_drainPublished

(*
  @type: (() => Bool);
*)
closedSafety ==
  (((suffixClosed_S_safety /\ ClosedReturnUntaken) /\ ClosedReturnUngranted)
      /\ ClosedReleaseUnclaimed)
    /\ DrainedEntryRetained

(*
  @type: (() => Bool);
*)
suffixClosed_S_certify ==
  suffixClosed_S_tenureOpen
    /\ suffixClosed_S_certified < suffixClosed_S_durable
    /\ suffixClosed_S_tick("certify")
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_sameLog
    /\ suffixClosed_S_sameRecord
    /\ suffixClosed_S_sameLive
    /\ suffixClosed_S_sameRing
    /\ suffixClosed_S_region' := suffixClosed_S_region
    /\ suffixClosed_S_pending' := suffixClosed_S_pending
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_durable' := suffixClosed_S_durable
    /\ suffixClosed_S_certified' := suffixClosed_S_durable
    /\ suffixClosed_S_liveAt' := suffixClosed_S_liveAt
    /\ suffixClosed_S_durableLive' := suffixClosed_S_durableLive
    /\ suffixClosed_S_before' := suffixClosed_S_before

(*
  @type: (() => Bool);
*)
suffixClosed_S_extend ==
  suffixClosed_S_appending
    /\ suffixClosed_S_reserved < suffixClosed_S_capacity
    /\ suffixClosed_S_tick("extend")
    /\ suffixClosed_S_phase' := suffixClosed_S_phase
    /\ suffixClosed_S_sameMedia
    /\ suffixClosed_S_sameRecord
    /\ suffixClosed_S_sameLive
    /\ suffixClosed_S_lsnHead' := suffixClosed_S_lsnHead
    /\ suffixClosed_S_open' := suffixClosed_S_open
    /\ suffixClosed_S_reserved' := (suffixClosed_S_reserved + 1)
    /\ suffixClosed_S_capacity' := suffixClosed_S_capacity
    /\ suffixClosed_S_start' := suffixClosed_S_start

(*
  @type: (() => Bool);
*)
suffixClosed_S_fallBack ==
  suffixClosed_S_phase \in { "lost", "transferred" }
    /\ suffixClosed_S_named
    /\ suffixClosed_S_damaged
    /\ suffixClosed_S_tick("fallBack")
    /\ suffixClosed_S_phase' := "dropped"
    /\ suffixClosed_S_base' := {}
    /\ suffixClosed_S_cut' := suffixClosed_S_reserved
    /\ suffixClosed_S_chain' := <<>>
    /\ suffixClosed_S_named' := FALSE
    /\ suffixClosed_S_owed' := 0
    /\ suffixClosed_S_applied' := suffixClosed_S_applied
    /\ suffixClosed_S_departed' := suffixClosed_S_departed
    /\ suffixClosed_S_session' := (suffixClosed_S_session + 2)
    /\ suffixClosed_S_start' := suffixClosed_S_reserved
    /\ suffixClosed_S_lsnHead' := suffixClosed_S_reserved
    /\ suffixClosed_S_open' := <<>>
    /\ suffixClosed_S_reserved' := suffixClosed_S_reserved
    /\ suffixClosed_S_capacity' := suffixClosed_S_capacity
    /\ suffixClosed_S_pending' := {}
    /\ suffixClosed_S_region' := suffixClosed_S_region
    /\ suffixClosed_S_replaced' := suffixClosed_S_replaced
    /\ suffixClosed_S_durable' := suffixClosed_S_reserved
    /\ suffixClosed_S_certified' := suffixClosed_S_reserved
    /\ suffixClosed_S_liveAt' := (SetAsFun({}))
    /\ suffixClosed_S_durableLive' := {}
    /\ suffixClosed_S_before' := suffixClosed_S_before
    /\ suffixClosed_S_passCut' := (-1)
    /\ suffixClosed_S_passBase' := {}
    /\ suffixClosed_S_recovered' := suffixClosed_S_recovered
    /\ suffixClosed_S_damage' := suffixClosed_S_damage
    /\ suffixClosed_S_conflict' := suffixClosed_S_conflict
    /\ suffixClosed_S_excludedIds' := suffixClosed_S_excludedIds
    /\ suffixClosed_S_supersededIds' := suffixClosed_S_supersededIds
    /\ suffixClosed_S_droppedIds' := suffixClosed_S_droppedIds
    /\ suffixClosed_S_drainPublished' := FALSE
    /\ suffixClosed_S_origin' := suffixClosed_S_reserved
    /\ suffixClosed_S_ring' := "once"
    /\ suffixClosed_S_seenFloor' := suffixClosed_S_reserved
    /\ suffixClosed_S_stray' := {}
    /\ suffixClosed_S_hidden' := {}
    /\ suffixClosed_S_askedCut' := (-1)
    /\ suffixClosed_S_askedBase' := {}
    /\ suffixClosed_S_askedRaises' := FALSE
    /\ suffixClosed_S_askedLanded' := FALSE
    /\ suffixClosed_S_live' := {}
    /\ suffixClosed_S_ever' := suffixClosed_S_ever
    /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
    /\ suffixClosed_S_held' := {}
    /\ suffixClosed_S_payload' := suffixClosed_S_payload
    /\ suffixClosed_S_sameGhost

(*
  @type: (() => Bool);
*)
lose ==
  suffixClosed_S_lose
    /\ closed' := FALSE
    /\ claim' := (NO_CLAIM)
    /\ retired' := {}
    /\ proof' := "open"
    /\ returned' := returned
    /\ drained' := drained

(*
  @type: (() => Bool);
*)
suffixClosed_S_recover == suffixClosed_S_replay({}, TRUE, "recover")

(*
  @type: (() => Bool);
*)
publishPass ==
  proof /= "barred"
    /\ suffixClosed_S_publishPass
    /\ closed' := closed
    /\ claim' := claim
    /\ keepUnits
    /\ proof' := "open"
    /\ drained' := drained

(*
  @type: ((Int, Int, Bool) => Bool);
*)
suffixClosed_S_fill(suffixClosed_S_k_1383, suffixClosed_S_u_1383, suffixClosed_S_split_1383) ==
  LET (*
    @type: (() => { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_r ==
    [kind |-> "ins",
      key |-> suffixClosed_S_k_1383,
      unit |-> suffixClosed_S_u_1383,
      id |-> suffixClosed_S_nextId,
      old |-> 0,
      oldUnit |-> 0,
      split |-> suffixClosed_S_split_1383]
  IN
  suffixClosed_S_phase = "serving"
    /\ Len(suffixClosed_S_open) = 0
    /\ ~(suffixClosed_S_u_1383 \in suffixClosed_S_owned)
    /\ (\A suffixClosed_S_x_1340 \in suffixClosed_S_live:
      suffixClosed_S_x_1340["key"] /= suffixClosed_S_k_1383)
    /\ (IF ~(suffixClosed_S_fits((suffixClosed_S_r)))
    THEN suffixClosed_S_refuse("refusedRange")
    ELSE suffixClosed_S_stage((suffixClosed_S_r), "fill")
      /\ suffixClosed_S_live'
        := (suffixClosed_S_live \union {(suffixClosed_S_r)})
      /\ suffixClosed_S_ever'
        := (suffixClosed_S_ever \union {(suffixClosed_S_r)})
      /\ suffixClosed_S_nextId' := (suffixClosed_S_nextId + 1)
      /\ suffixClosed_S_held' := suffixClosed_S_held
      /\ suffixClosed_S_sameGhost
      /\ suffixClosed_S_payload'
        := [
          suffixClosed_S_payload EXCEPT
            ![suffixClosed_S_u_1383] = (suffixClosed_S_r)["id"]
        ])

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }, Int, Bool) => Bool);
*)
suffixClosed_S_replace(suffixClosed_S_r_1584, suffixClosed_S_u_1584, suffixClosed_S_split_1584) ==
  LET (*
    @type: (() => { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_n ==
    [kind |-> "rep",
      key |-> suffixClosed_S_r_1584["key"],
      unit |-> suffixClosed_S_u_1584,
      id |-> suffixClosed_S_nextId,
      old |-> suffixClosed_S_r_1584["id"],
      oldUnit |-> suffixClosed_S_r_1584["unit"],
      split |-> suffixClosed_S_split_1584]
  IN
  suffixClosed_S_phase = "serving"
    /\ Len(suffixClosed_S_open) = 0
    /\ suffixClosed_S_r_1584 \in suffixClosed_S_live
    /\ ~(suffixClosed_S_u_1584 \in suffixClosed_S_owned)
    /\ (IF ~(suffixClosed_S_fits((suffixClosed_S_n)))
    THEN suffixClosed_S_refuse("refusedRange")
    ELSE suffixClosed_S_stage((suffixClosed_S_n), "replace")
      /\ suffixClosed_S_live'
        := ((suffixClosed_S_live \ {suffixClosed_S_r_1584})
          \union {(suffixClosed_S_n)})
      /\ suffixClosed_S_ever'
        := (suffixClosed_S_ever \union {(suffixClosed_S_n)})
      /\ suffixClosed_S_nextId' := (suffixClosed_S_nextId + 1)
      /\ suffixClosed_S_held'
        := (suffixClosed_S_held \union {suffixClosed_S_r_1584["unit"]})
      /\ suffixClosed_S_payload'
        := [
          suffixClosed_S_payload EXCEPT
            ![suffixClosed_S_u_1584] = (suffixClosed_S_n)["id"]
        ]
      /\ suffixClosed_S_removedIds'
        := (suffixClosed_S_removedIds \union {suffixClosed_S_r_1584["id"]})
      /\ suffixClosed_S_tombAt' := suffixClosed_S_tombAt
      /\ suffixClosed_S_insAt' := suffixClosed_S_insAt
      /\ suffixClosed_S_damagedLsns' := suffixClosed_S_damagedLsns
      /\ suffixClosed_S_sameLate)

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
*)
suffixClosed_S_evict(suffixClosed_S_r_1473) ==
  LET (*
    @type: (() => { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixClosed_S_t ==
    [kind |-> "rem",
      key |-> suffixClosed_S_r_1473["key"],
      unit |-> suffixClosed_S_r_1473["unit"],
      id |-> 0,
      old |-> suffixClosed_S_r_1473["id"],
      oldUnit |-> suffixClosed_S_r_1473["unit"],
      split |-> FALSE]
  IN
  suffixClosed_S_appending
    /\ Len(suffixClosed_S_open) = 0
    /\ suffixClosed_S_r_1473 \in suffixClosed_S_live
    /\ (IF ~(suffixClosed_S_fits((suffixClosed_S_t)))
    THEN suffixClosed_S_refuse("refusedRange")
    ELSE suffixClosed_S_stage((suffixClosed_S_t), "evict")
      /\ suffixClosed_S_live' := (suffixClosed_S_live \ {suffixClosed_S_r_1473})
      /\ suffixClosed_S_ever' := suffixClosed_S_ever
      /\ suffixClosed_S_nextId' := suffixClosed_S_nextId
      /\ suffixClosed_S_payload' := suffixClosed_S_payload
      /\ suffixClosed_S_held'
        := (suffixClosed_S_held \union {suffixClosed_S_r_1473["unit"]})
      /\ suffixClosed_S_removedIds'
        := (suffixClosed_S_removedIds \union {suffixClosed_S_r_1473["id"]})
      /\ suffixClosed_S_tombAt' := suffixClosed_S_tombAt
      /\ suffixClosed_S_insAt' := suffixClosed_S_insAt
      /\ suffixClosed_S_damagedLsns' := suffixClosed_S_damagedLsns
      /\ suffixClosed_S_sameLate)

(*
  @type: (() => Bool);
*)
seal == suffixClosed_S_seal /\ keep

(*
  @type: (() => Bool);
*)
land == \E b \in suffixClosed_S_pending: suffixClosed_S_land(b) /\ keep

(*
  @type: ((Int) => Bool);
*)
corrupt(u_7112) == suffixClosed_S_corrupt(u_7112) /\ keep

(*
  @type: (() => Bool);
*)
complete == \E b \in suffixClosed_S_pending: suffixClosed_S_complete(b) /\ keep

(*
  @type: (() => Bool);
*)
publish ==
  LET (*@type: (() => Bool); *) barred == drainMarked IN
  ~barred /\ suffixClosed_S_publish /\ keep

(*
  @type: (() => Bool);
*)
startPass ==
  LET (*@type: (() => Bool); *) barred == drainMarked IN
  ~barred /\ suffixClosed_S_startPass /\ keep

(*
  @type: (() => Bool);
*)
recover ==
  suffixClosed_S_recover
    /\ closed' := closed
    /\ claim' := claim
    /\ retired' := retired
    /\ proof' := proof
    /\ returned'
      := { p_7234 \in returned: p_7234["session"] = suffixClosed_S_session }
    /\ drained'
      := { d_7245 \in drained: d_7245["session"] = suffixClosed_S_session }

(*
  @type: ((Int, Int, Bool) => Bool);
*)
fill(k_7006, u_7006, split_7006) ==
  ~closed
    /\ free(u_7006)
    /\ u_7006 /= claim["unit"]
    /\ suffixClosed_S_fill(k_7006, u_7006, split_7006)
    /\ keep

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }, Int, Bool) => Bool);
*)
replace(r_7067, u_7067, split_7067) ==
  ~closed
    /\ free(u_7067)
    /\ u_7067 /= claim["unit"]
    /\ suffixClosed_S_replace(r_7067, u_7067, split_7067)
    /\ retire(r_7067, split_7067)

(*
  @type: ((Int) => Bool);
*)
evict(k_7090) ==
  \E r \in { x_7079 \in suffixClosed_S_live: x_7079["key"] = k_7090 }:
    suffixClosed_S_evict(r) /\ retire(r, FALSE)

(*
  @type: (() => Bool);
*)
step ==
  (\E k \in suffixClosed_S_KEYS:
      \E u \in suffixClosed_S_UNITS:
        \E split \in { TRUE, FALSE }:
          fill(k, u, split)
            \/ (\E r \in { x_7273 \in suffixClosed_S_live: x_7273["key"] = k }:
              replace(r, u, split)))
    \/ (\E k \in suffixClosed_S_KEYS: evict(k) \/ drain(k))
    \/ seal
    \/ land
    \/ complete
    \/ learn
    \/ (suffixClosed_S_certify /\ keep)
    \/ (suffixClosed_S_extend /\ keep)
    \/ publish
    \/ startPass
    \/ prove
    \/ publishPass
    \/ (\E u \in 0 .. suffixClosed_S_J - 1: corrupt(u))
    \/ lose
    \/ recover
    \/ (suffixClosed_S_fallBack /\ keep)
    \/ close
    \/ begin("sampled")
    \/ begin("promised")
    \/ grant
    \/ write
    \/ (\E u \in suffixClosed_S_UNITS: service(u) \/ take(u) \/ place(u))

(*
  @type: (() => Bool);
*)
firstOnUnitOne ==
  (\A r_7357 \in suffixClosed_S_ever: r_7357["id"] /= 1 \/ r_7357["unit"] = 1)
    /\ step

(*
  @type: (() => Bool);
*)
firstOnUnitTwo ==
  (\A r_7375 \in suffixClosed_S_ever: r_7375["id"] /= 1 \/ r_7375["unit"] = 2)
    /\ step

(*
  @type: (() => Bool);
*)
q_step == step

================================================================================
