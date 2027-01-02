------------------------------ MODULE suffixCase ------------------------------

EXTENDS Integers, Sequences, FiniteSets, TLC, Apalache, Variants

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_session

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_live

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_ever

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_nextId

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_lsnHead

VARIABLE
  (*
    @type: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_open

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_reserved

(*
  @type: (() => Int);
*)
suffixCase_attempt_attempt_S_RESERVE == 3

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_capacity

(*
  @type: (() => Int);
*)
suffixCase_attempt_attempt_S_J == 4

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_start

VARIABLE
  (*
    @type: (Int -> { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixCase_attempt_attempt_S_region

(*
  @type: (() => { command: Int, damaged: Bool, lsn: Int, recs: Seq(a), session: Int });
*)
suffixCase_attempt_attempt_S_none ==
  [lsn |-> -1, session |-> 0, recs |-> <<>>, damaged |-> FALSE, command |-> -1]

VARIABLE
  (*
    @type: Set({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixCase_attempt_attempt_S_pending

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_replaced

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_durable

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_certified

VARIABLE
  (*
    @type: Seq({ certified: Int, end: Int, session: Int, start: Int });
  *)
  suffixCase_attempt_attempt_S_chain

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_owed

VARIABLE
  (*
    @type: (Int -> { ins: Set(Int), rem: Set(Int) });
  *)
  suffixCase_attempt_attempt_S_applied

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_departed

VARIABLE
  (*
    @type: <<Int, Seq({ certified: Int, end: Int, session: Int, start: Int })>>;
  *)
  suffixCase_attempt_attempt_S_damagedRead

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_cut

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_base

VARIABLE
  (*
    @type: Bool;
  *)
  suffixCase_attempt_attempt_S_named

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_passCut

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_passBase

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_held

VARIABLE
  (*
    @type: (Int -> Int);
  *)
  suffixCase_attempt_attempt_S_payload

(*
  @type: (() => Set(Int));
*)
suffixCase_attempt_attempt_S_UNITS == { 1, 2 }

VARIABLE
  (*
    @type: (Int -> Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
  *)
  suffixCase_attempt_attempt_S_liveAt

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_durableLive

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_before

VARIABLE
  (*
    @type: Str;
  *)
  suffixCase_attempt_attempt_S_phase

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_recovered

VARIABLE
  (*
    @type: Bool;
  *)
  suffixCase_attempt_attempt_S_damage

VARIABLE
  (*
    @type: Bool;
  *)
  suffixCase_attempt_attempt_S_conflict

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_excludedIds

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_supersededIds

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_droppedIds

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_removedIds

VARIABLE
  (*
    @type: (Int -> <<Int, Int>>);
  *)
  suffixCase_attempt_attempt_S_tombAt

VARIABLE
  (*
    @type: (Int -> Int);
  *)
  suffixCase_attempt_attempt_S_insAt

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_damagedLsns

VARIABLE
  (*
    @type: Bool;
  *)
  suffixCase_attempt_attempt_S_drainPublished

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_missed

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_attempt_S_gone

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_dropFloor

VARIABLE
  (*
    @type: <<Int, Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Seq({ certified: Int, end: Int, session: Int, start: Int }), Bool>>;
  *)
  suffixCase_attempt_attempt_S_sealedRecord

VARIABLE
  (*
    @type: { certified: Int, cut: Int, head: Int, phase: Str };
  *)
  suffixCase_attempt_attempt_S_drainLoss

(*
  @type: (() => { certified: Int, cut: Int, head: Int, phase: Str });
*)
suffixCase_attempt_attempt_S_noLoss ==
  [phase |-> "", cut |-> 0, head |-> 0, certified |-> 0]

VARIABLE
  (*
    @type: <<Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Set(Int), Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Int, Int>>;
  *)
  suffixCase_attempt_attempt_S_prior

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_turn

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_origin

VARIABLE
  (*
    @type: Str;
  *)
  suffixCase_attempt_attempt_S_ring

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_seenFloor

VARIABLE
  (*
    @type: Set({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixCase_attempt_attempt_S_stray

VARIABLE
  (*
    @type: Set({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixCase_attempt_attempt_S_hidden

VARIABLE
  (*
    @type: Int;
  *)
  suffixCase_attempt_attempt_S_askedCut

VARIABLE
  (*
    @type: Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_askedBase

VARIABLE
  (*
    @type: Bool;
  *)
  suffixCase_attempt_attempt_S_askedRaises

VARIABLE
  (*
    @type: Bool;
  *)
  suffixCase_attempt_attempt_S_askedLanded

VARIABLE
  (*
    @type: Str;
  *)
  suffixCase_attempt_attempt_S_ev

VARIABLE
  (*
    @type: (Int -> { id: Int, key: Int, sum: Int });
  *)
  suffixCase_attempt_header

(*
  @type: (() => { id: Int, key: Int, sum: Int });
*)
suffixCase_attempt_BLANK == [key |-> 0, id |-> 0, sum |-> 0]

VARIABLE
  (*
    @type: (Int -> Int);
  *)
  suffixCase_attempt_bytes

VARIABLE
  (*
    @type: Set({ id: Int, inRun: Int, key: Int, part: Str, unit: Int });
  *)
  suffixCase_attempt_commands

VARIABLE
  (*
    @type: Set({ id: Int, inRun: Int, key: Int, part: Str, unit: Int });
  *)
  suffixCase_attempt_ended

VARIABLE
  (*
    @type: Bool;
  *)
  suffixCase_attempt_broke

VARIABLE
  (*
    @type: { failed: Bool, id: Int, key: Int, sent: Int, unit: Int };
  *)
  suffixCase_attempt_fill

(*
  @type: (() => { failed: Bool, id: Int, key: Int, sent: Int, unit: Int });
*)
suffixCase_attempt_NO_FILL ==
  [id |-> 0, key |-> 0, unit |-> 0, sent |-> 0, failed |-> FALSE]

VARIABLE
  (*
    @type: { failed: Bool, id: Int, key: Int, sent: Int, unit: Int };
  *)
  suffixCase_attempt_second

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_right

VARIABLE
  (*
    @type: Set(Int);
  *)
  suffixCase_attempt_free

VARIABLE
  (*
    @type: Set({ id: Int, unit: Int });
  *)
  suffixCase_attempt_waiting

VARIABLE
  (*
    @type: Bool;
  *)
  suffixCase_attempt_poisoned

VARIABLE
  (*
    @type: { bytes: Int, header: { id: Int, key: Int, sum: Int }, id: Int, key: Int, out: Int, step: Str, unit: Int };
  *)
  suffixCase_attempt_read

(*
  @type: (() => Int);
*)
suffixCase_attempt_NOTHING == 0

(*
  @type: (() => Set(Int));
*)
suffixCase_attempt_attempt_S_KEYS == { 1, 2 }

(*
  @type: (() => Int);
*)
suffixCase_attempt_BOUND == 18

(*
  @type: (() => Int);
*)
suffixCase_attempt_attempt_S_UNCERTIFIED == 4

(*
  @type: ((Seq({ certified: Int, end: Int, session: Int, start: Int })) => { certified: Int, end: Int, session: Int, start: Int });
*)
suffixCase_attempt_attempt_S_last(suffixCase_attempt_attempt_S_sfxs_2786) ==
  suffixCase_attempt_attempt_S_sfxs_2786[
    (Len(suffixCase_attempt_attempt_S_sfxs_2786) - 1 + 1)
  ]

(*
  @type: ((Int) => Int);
*)
suffixCase_attempt_checksum(suffixCase_attempt_bytes_58) ==
  100 + suffixCase_attempt_bytes_58

(*
  @type: ((Int) => Int);
*)
suffixCase_attempt_bytesOf(suffixCase_attempt_id_50) ==
  10 + suffixCase_attempt_id_50

(*
  @type: (() => Int);
*)
suffixCase_attempt_attempt_S_RUN == 2

(*
  @type: ((Int, Int) => Int);
*)
suffixCase_attempt_attempt_S_lower(suffixCase_attempt_attempt_S_a_4316, suffixCase_attempt_attempt_S_b_4316) ==
  IF suffixCase_attempt_attempt_S_a_4316 < suffixCase_attempt_attempt_S_b_4316
  THEN suffixCase_attempt_attempt_S_a_4316
  ELSE suffixCase_attempt_attempt_S_b_4316

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_init ==
  suffixCase_attempt_attempt_S_session = 2
    /\ suffixCase_attempt_attempt_S_live = {}
    /\ suffixCase_attempt_attempt_S_ever = {}
    /\ suffixCase_attempt_attempt_S_nextId = 1
    /\ suffixCase_attempt_attempt_S_lsnHead = 0
    /\ suffixCase_attempt_attempt_S_open = <<>>
    /\ suffixCase_attempt_attempt_S_reserved
      = suffixCase_attempt_attempt_S_RESERVE
    /\ suffixCase_attempt_attempt_S_capacity = suffixCase_attempt_attempt_S_J
    /\ suffixCase_attempt_attempt_S_start = 0
    /\ suffixCase_attempt_attempt_S_region
      = [
        suffixCase_attempt_attempt_S_u_2221 \in
          0 .. suffixCase_attempt_attempt_S_J - 1 |->
          suffixCase_attempt_attempt_S_none
      ]
    /\ suffixCase_attempt_attempt_S_pending = {}
    /\ suffixCase_attempt_attempt_S_replaced = -1
    /\ suffixCase_attempt_attempt_S_durable = 0
    /\ suffixCase_attempt_attempt_S_certified = 0
    /\ suffixCase_attempt_attempt_S_chain = <<>>
    /\ suffixCase_attempt_attempt_S_owed = 0
    /\ suffixCase_attempt_attempt_S_applied = SetAsFun({})
    /\ suffixCase_attempt_attempt_S_departed = {}
    /\ suffixCase_attempt_attempt_S_damagedRead = <<0, <<>>>>
    /\ suffixCase_attempt_attempt_S_cut = 0
    /\ suffixCase_attempt_attempt_S_base = {}
    /\ suffixCase_attempt_attempt_S_named = TRUE
    /\ suffixCase_attempt_attempt_S_passCut = -1
    /\ suffixCase_attempt_attempt_S_passBase = {}
    /\ suffixCase_attempt_attempt_S_held = {}
    /\ suffixCase_attempt_attempt_S_payload
      = [
        suffixCase_attempt_attempt_S_u_2277 \in
          suffixCase_attempt_attempt_S_UNITS |->
          0
      ]
    /\ suffixCase_attempt_attempt_S_liveAt = SetAsFun({})
    /\ suffixCase_attempt_attempt_S_durableLive = {}
    /\ suffixCase_attempt_attempt_S_before = {}
    /\ suffixCase_attempt_attempt_S_phase = "serving"
    /\ suffixCase_attempt_attempt_S_recovered = {}
    /\ suffixCase_attempt_attempt_S_damage = FALSE
    /\ suffixCase_attempt_attempt_S_conflict = FALSE
    /\ suffixCase_attempt_attempt_S_excludedIds = {}
    /\ suffixCase_attempt_attempt_S_supersededIds = {}
    /\ suffixCase_attempt_attempt_S_droppedIds = {}
    /\ suffixCase_attempt_attempt_S_removedIds = {}
    /\ suffixCase_attempt_attempt_S_tombAt = SetAsFun({})
    /\ suffixCase_attempt_attempt_S_insAt = SetAsFun({})
    /\ suffixCase_attempt_attempt_S_damagedLsns = {}
    /\ suffixCase_attempt_attempt_S_drainPublished = FALSE
    /\ suffixCase_attempt_attempt_S_missed = {}
    /\ suffixCase_attempt_attempt_S_gone = {}
    /\ suffixCase_attempt_attempt_S_dropFloor = 0
    /\ suffixCase_attempt_attempt_S_sealedRecord = <<0, {}, <<>>, TRUE>>
    /\ suffixCase_attempt_attempt_S_drainLoss
      = suffixCase_attempt_attempt_S_noLoss
    /\ suffixCase_attempt_attempt_S_prior = <<{}, {}, <<>>, 0, 0>>
    /\ suffixCase_attempt_attempt_S_turn = 0
    /\ suffixCase_attempt_attempt_S_origin = 0
    /\ suffixCase_attempt_attempt_S_ring = "once"
    /\ suffixCase_attempt_attempt_S_seenFloor = 0
    /\ suffixCase_attempt_attempt_S_stray = {}
    /\ suffixCase_attempt_attempt_S_hidden = {}
    /\ suffixCase_attempt_attempt_S_askedCut = -1
    /\ suffixCase_attempt_attempt_S_askedBase = {}
    /\ suffixCase_attempt_attempt_S_askedRaises = FALSE
    /\ suffixCase_attempt_attempt_S_askedLanded = FALSE
    /\ suffixCase_attempt_attempt_S_ev = "init"

(*
  @type: (() => { bytes: Int, header: { id: Int, key: Int, sum: Int }, id: Int, key: Int, out: Int, step: Str, unit: Int });
*)
suffixCase_attempt_NO_READ ==
  [step |-> "none",
    id |-> 0,
    key |-> 0,
    unit |-> 0,
    header |-> suffixCase_attempt_BLANK,
    bytes |-> 0,
    out |-> suffixCase_attempt_NOTHING]

(*
  @type: (() => Bool);
*)
suffixCase_attempt_idle == suffixCase_attempt_read["step"] = "none"

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameLog ==
  suffixCase_attempt_attempt_S_lsnHead' := suffixCase_attempt_attempt_S_lsnHead
    /\ suffixCase_attempt_attempt_S_open' := suffixCase_attempt_attempt_S_open
    /\ suffixCase_attempt_attempt_S_reserved'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_capacity'
      := suffixCase_attempt_attempt_S_capacity
    /\ suffixCase_attempt_attempt_S_start' := suffixCase_attempt_attempt_S_start

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameBlocks ==
  suffixCase_attempt_attempt_S_region' := suffixCase_attempt_attempt_S_region
    /\ suffixCase_attempt_attempt_S_pending'
      := suffixCase_attempt_attempt_S_pending
    /\ suffixCase_attempt_attempt_S_replaced'
      := suffixCase_attempt_attempt_S_replaced
    /\ suffixCase_attempt_attempt_S_durable'
      := suffixCase_attempt_attempt_S_durable
    /\ suffixCase_attempt_attempt_S_certified'
      := suffixCase_attempt_attempt_S_certified
    /\ suffixCase_attempt_attempt_S_liveAt'
      := suffixCase_attempt_attempt_S_liveAt
    /\ suffixCase_attempt_attempt_S_durableLive'
      := suffixCase_attempt_attempt_S_durableLive
    /\ suffixCase_attempt_attempt_S_before'
      := suffixCase_attempt_attempt_S_before

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameAttempts ==
  suffixCase_attempt_attempt_S_stray' := suffixCase_attempt_attempt_S_stray
    /\ suffixCase_attempt_attempt_S_hidden'
      := suffixCase_attempt_attempt_S_hidden

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameAsked ==
  suffixCase_attempt_attempt_S_askedCut'
      := suffixCase_attempt_attempt_S_askedCut
    /\ suffixCase_attempt_attempt_S_askedBase'
      := suffixCase_attempt_attempt_S_askedBase
    /\ suffixCase_attempt_attempt_S_askedRaises'
      := suffixCase_attempt_attempt_S_askedRaises
    /\ suffixCase_attempt_attempt_S_askedLanded'
      := suffixCase_attempt_attempt_S_askedLanded

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameReach ==
  suffixCase_attempt_attempt_S_origin' := suffixCase_attempt_attempt_S_origin
    /\ suffixCase_attempt_attempt_S_ring' := suffixCase_attempt_attempt_S_ring
    /\ suffixCase_attempt_attempt_S_seenFloor'
      := suffixCase_attempt_attempt_S_seenFloor

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameStore ==
  suffixCase_attempt_attempt_S_chain' := suffixCase_attempt_attempt_S_chain
    /\ suffixCase_attempt_attempt_S_owed' := suffixCase_attempt_attempt_S_owed
    /\ suffixCase_attempt_attempt_S_applied'
      := suffixCase_attempt_attempt_S_applied
    /\ suffixCase_attempt_attempt_S_departed'
      := suffixCase_attempt_attempt_S_departed
    /\ suffixCase_attempt_attempt_S_cut' := suffixCase_attempt_attempt_S_cut
    /\ suffixCase_attempt_attempt_S_base' := suffixCase_attempt_attempt_S_base
    /\ suffixCase_attempt_attempt_S_passCut'
      := suffixCase_attempt_attempt_S_passCut
    /\ suffixCase_attempt_attempt_S_passBase'
      := suffixCase_attempt_attempt_S_passBase
    /\ suffixCase_attempt_attempt_S_recovered'
      := suffixCase_attempt_attempt_S_recovered
    /\ suffixCase_attempt_attempt_S_damage'
      := suffixCase_attempt_attempt_S_damage
    /\ suffixCase_attempt_attempt_S_conflict'
      := suffixCase_attempt_attempt_S_conflict
    /\ suffixCase_attempt_attempt_S_excludedIds'
      := suffixCase_attempt_attempt_S_excludedIds
    /\ suffixCase_attempt_attempt_S_supersededIds'
      := suffixCase_attempt_attempt_S_supersededIds
    /\ suffixCase_attempt_attempt_S_droppedIds'
      := suffixCase_attempt_attempt_S_droppedIds
    /\ suffixCase_attempt_attempt_S_session'
      := suffixCase_attempt_attempt_S_session
    /\ suffixCase_attempt_attempt_S_named' := suffixCase_attempt_attempt_S_named

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameLate ==
  suffixCase_attempt_attempt_S_missed' := suffixCase_attempt_attempt_S_missed
    /\ suffixCase_attempt_attempt_S_gone' := suffixCase_attempt_attempt_S_gone

(*
  @type: (({ failed: Bool, id: Int, key: Int, sent: Int, unit: Int }, Str, Int) => Bool);
*)
suffixCase_attempt_submit(suffixCase_attempt_f_366, suffixCase_attempt_part_366,
suffixCase_attempt_inRun_366) ==
  suffixCase_attempt_commands'
      := (suffixCase_attempt_commands
        \union {[id |-> suffixCase_attempt_f_366["id"],
          key |-> suffixCase_attempt_f_366["key"],
          unit |-> suffixCase_attempt_f_366["unit"],
          part |-> suffixCase_attempt_part_366,
          inRun |-> suffixCase_attempt_inRun_366]})
    /\ suffixCase_attempt_right'
      := (suffixCase_attempt_right \union {suffixCase_attempt_f_366["id"]})
    /\ suffixCase_attempt_header' := suffixCase_attempt_header
    /\ suffixCase_attempt_bytes' := suffixCase_attempt_bytes
    /\ suffixCase_attempt_ended' := suffixCase_attempt_ended
    /\ suffixCase_attempt_broke' := suffixCase_attempt_broke
    /\ suffixCase_attempt_waiting' := suffixCase_attempt_waiting
    /\ suffixCase_attempt_poisoned' := suffixCase_attempt_poisoned
    /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_appending ==
  suffixCase_attempt_attempt_S_phase
    \in { "serving", "fillsStopped", "published" }

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
*)
suffixCase_attempt_attempt_S_fits(suffixCase_attempt_attempt_S_r_3186) ==
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_last_3185 ==
    IF suffixCase_attempt_attempt_S_r_3186["split"]
    THEN suffixCase_attempt_attempt_S_lsnHead + 1
    ELSE suffixCase_attempt_attempt_S_lsnHead
  IN
  suffixCase_attempt_attempt_S_last_3185 < suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_last_3185
      < suffixCase_attempt_attempt_S_certified
        + suffixCase_attempt_attempt_S_UNCERTIFIED

(*
  @type: (() => Int);
*)
suffixCase_attempt_attempt_S_BOUND == suffixCase_attempt_BOUND

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_tenureOpen ==
  suffixCase_attempt_attempt_S_phase
    \in { "serving", "fillsStopped", "published", "sealed" }

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_recorded ==
  suffixCase_attempt_attempt_S_start < suffixCase_attempt_attempt_S_reserved

(*
  @type: (() => Int);
*)
suffixCase_attempt_attempt_S_storedEnd ==
  IF suffixCase_attempt_attempt_S_certified > suffixCase_attempt_attempt_S_start
  THEN suffixCase_attempt_attempt_S_certified
  ELSE suffixCase_attempt_attempt_S_start

(*
  @type: ((Int) => { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
*)
suffixCase_attempt_attempt_S_blockAt(suffixCase_attempt_attempt_S_l_2857) ==
  suffixCase_attempt_attempt_S_region[
    (suffixCase_attempt_attempt_S_l_2857 % suffixCase_attempt_attempt_S_J)
  ]

(*
  @type: (() => Bool);
*)
suffixCase_attempt_keepDevice ==
  suffixCase_attempt_header' := suffixCase_attempt_header
    /\ suffixCase_attempt_bytes' := suffixCase_attempt_bytes
    /\ suffixCase_attempt_commands' := suffixCase_attempt_commands
    /\ suffixCase_attempt_ended' := suffixCase_attempt_ended
    /\ suffixCase_attempt_broke' := suffixCase_attempt_broke

(*
  @type: (() => Bool);
*)
suffixCase_attempt_keepUnits ==
  suffixCase_attempt_fill' := suffixCase_attempt_fill
    /\ suffixCase_attempt_second' := suffixCase_attempt_second
    /\ suffixCase_attempt_right' := suffixCase_attempt_right
    /\ suffixCase_attempt_free' := suffixCase_attempt_free
    /\ suffixCase_attempt_waiting' := suffixCase_attempt_waiting
    /\ suffixCase_attempt_poisoned' := suffixCase_attempt_poisoned

(*
  @type: ((Int, Int) => { id: Int, key: Int, sum: Int });
*)
suffixCase_attempt_headerOf(suffixCase_attempt_key_74, suffixCase_attempt_id_74) ==
  [key |-> suffixCase_attempt_key_74,
    id |-> suffixCase_attempt_id_74,
    sum |->
      suffixCase_attempt_checksum((suffixCase_attempt_bytesOf(suffixCase_attempt_id_74)))]

(*
  @type: (() => Set(Int));
*)
suffixCase_attempt_attempt_S_owned ==
  {
    suffixCase_attempt_attempt_S_r_3051["unit"]:
      suffixCase_attempt_attempt_S_r_3051 \in suffixCase_attempt_attempt_S_live
  }
    \union suffixCase_attempt_attempt_S_held

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Bool);
*)
suffixCase_attempt_attempt_S_outstanding(suffixCase_attempt_attempt_S_b_3724) ==
  suffixCase_attempt_attempt_S_b_3724["lsn"]
    < suffixCase_attempt_attempt_S_durable + suffixCase_attempt_attempt_S_RUN

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
*)
suffixCase_attempt_attempt_S_sent(suffixCase_attempt_attempt_S_b_3740) ==
  IF suffixCase_attempt_attempt_S_b_3740["command"] >= 0
  THEN suffixCase_attempt_attempt_S_b_3740
  ELSE [
    suffixCase_attempt_attempt_S_b_3740 EXCEPT
      !["command"] = suffixCase_attempt_attempt_S_durable
  ]

(*
  @type: ((Int, Int) => Int);
*)
suffixCase_attempt_attempt_S_room(suffixCase_attempt_attempt_S_f_4344, suffixCase_attempt_attempt_S_done_4344) ==
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_bound ==
    IF suffixCase_attempt_attempt_S_ring = "turns"
    THEN suffixCase_attempt_attempt_S_done_4344
    ELSE suffixCase_attempt_attempt_S_origin
  IN
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_end ==
    suffixCase_attempt_attempt_S_lower(suffixCase_attempt_attempt_S_f_4344, (suffixCase_attempt_attempt_S_bound))
      + suffixCase_attempt_attempt_S_J
  IN
  IF suffixCase_attempt_attempt_S_end > suffixCase_attempt_attempt_S_capacity
  THEN suffixCase_attempt_attempt_S_end
  ELSE suffixCase_attempt_attempt_S_capacity

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Int);
*)
suffixCase_attempt_attempt_S_displaced(suffixCase_attempt_attempt_S_b_3712) ==
  IF suffixCase_attempt_attempt_S_region[
    (suffixCase_attempt_attempt_S_b_3712["lsn"] % suffixCase_attempt_attempt_S_J)
  ][
    "lsn"
  ]
    = suffixCase_attempt_attempt_S_b_3712["lsn"]
  THEN suffixCase_attempt_attempt_S_replaced
  ELSE suffixCase_attempt_attempt_S_region[
    (suffixCase_attempt_attempt_S_b_3712["lsn"] % suffixCase_attempt_attempt_S_J)
  ][
    "lsn"
  ]

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Set(Int));
*)
suffixCase_attempt_attempt_S_releases(suffixCase_attempt_attempt_S_b_3145) ==
  LET (*
    @type: (() => { command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int });
  *)
  suffixCase_attempt_attempt_S_prior_3144 ==
    suffixCase_attempt_attempt_S_region[
      (((suffixCase_attempt_attempt_S_b_3145["lsn"]
        + suffixCase_attempt_attempt_S_J)
        - 1)
        % suffixCase_attempt_attempt_S_J)
    ]
  IN
  LET (*
    @type: (() => Set(Int));
  *)
  suffixCase_attempt_attempt_S_own ==
    LET (*
      @type: ((Set(Int), { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Set(Int));
    *)
    __QUINT_LAMBDA2(suffixCase_attempt_attempt_S_acc_3096, suffixCase_attempt_attempt_S_r_3096) ==
      IF suffixCase_attempt_attempt_S_r_3096["kind"] /= "ins"
        /\ ~(suffixCase_attempt_attempt_S_r_3096["split"])
      THEN suffixCase_attempt_attempt_S_acc_3096
        \union {suffixCase_attempt_attempt_S_r_3096["oldUnit"]}
      ELSE suffixCase_attempt_attempt_S_acc_3096
    IN
    ApaFoldSeqLeft(__QUINT_LAMBDA2, {}, suffixCase_attempt_attempt_S_b_3145[
      "recs"
    ])
  IN
  IF suffixCase_attempt_attempt_S_b_3145["lsn"] > 0
    /\ (suffixCase_attempt_attempt_S_prior_3144)["lsn"]
      = suffixCase_attempt_attempt_S_b_3145["lsn"] - 1
  THEN suffixCase_attempt_attempt_S_own
    \union LET (*
      @type: ((Set(Int), { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Set(Int));
    *)
    __QUINT_LAMBDA3(suffixCase_attempt_attempt_S_acc_3138, suffixCase_attempt_attempt_S_r_3138) ==
      IF suffixCase_attempt_attempt_S_r_3138["kind"] /= "ins"
        /\ suffixCase_attempt_attempt_S_r_3138["split"]
      THEN suffixCase_attempt_attempt_S_acc_3138
        \union {suffixCase_attempt_attempt_S_r_3138["oldUnit"]}
      ELSE suffixCase_attempt_attempt_S_acc_3138
    IN
    ApaFoldSeqLeft(__QUINT_LAMBDA3, {}, (suffixCase_attempt_attempt_S_prior_3144)[
      "recs"
    ])
  ELSE suffixCase_attempt_attempt_S_own

(*
  @type: ((Int, Bool) => Int);
*)
suffixCase_attempt_attempt_S_raisedStart(suffixCase_attempt_attempt_S_c_4303, suffixCase_attempt_attempt_S_raises_4303) ==
  IF suffixCase_attempt_attempt_S_raises_4303
    /\ suffixCase_attempt_attempt_S_c_4303 > suffixCase_attempt_attempt_S_start
  THEN suffixCase_attempt_attempt_S_c_4303
  ELSE suffixCase_attempt_attempt_S_start

(*
  @type: ((Int) => Bool);
*)
suffixCase_attempt_attempt_S_tombDamaged(suffixCase_attempt_attempt_S_id_6944) ==
  suffixCase_attempt_attempt_S_id_6944
      \in DOMAIN suffixCase_attempt_attempt_S_tombAt
    /\ (LET (*
      @type: (() => <<Int, Int>>);
    *)
    suffixCase_attempt_attempt_S_t ==
      suffixCase_attempt_attempt_S_tombAt[suffixCase_attempt_attempt_S_id_6944]
    IN
    (suffixCase_attempt_attempt_S_t)[1]
        \in suffixCase_attempt_attempt_S_damagedLsns
      \/ (suffixCase_attempt_attempt_S_t)[2]
        \in suffixCase_attempt_attempt_S_damagedLsns)

(*
  @type: (() => Bool);
*)
suffixCase_attempt_forget ==
  suffixCase_attempt_fill' := (suffixCase_attempt_NO_FILL)
    /\ suffixCase_attempt_second' := (suffixCase_attempt_NO_FILL)
    /\ suffixCase_attempt_right' := {}
    /\ suffixCase_attempt_free' := {}
    /\ suffixCase_attempt_waiting' := {}
    /\ suffixCase_attempt_poisoned' := suffixCase_attempt_poisoned

(*
  @type: ((Seq({ certified: Int, end: Int, session: Int, start: Int }), Int) => Seq({ certified: Int, end: Int, session: Int, start: Int }));
*)
suffixCase_attempt_attempt_S_raised(suffixCase_attempt_attempt_S_sfxs_2806, suffixCase_attempt_attempt_S_end_2806) ==
  [
    suffixCase_attempt_attempt_S_sfxs_2806 EXCEPT
      ![Len(suffixCase_attempt_attempt_S_sfxs_2806) - 1 + 1] =
        [
          (suffixCase_attempt_attempt_S_last(suffixCase_attempt_attempt_S_sfxs_2806))
            EXCEPT
            !["certified"] = suffixCase_attempt_attempt_S_end_2806
        ]
  ]

(*
  @type: (() => Bool);
*)
suffixCase_attempt_named ==
  suffixCase_attempt_read["header"]["key"] = suffixCase_attempt_read["key"]
    /\ suffixCase_attempt_read["header"]["id"] = suffixCase_attempt_read["id"]

(*
  @type: (() => Bool);
*)
suffixCase_attempt_summed ==
  suffixCase_attempt_read["header"]["sum"]
    = suffixCase_attempt_checksum(suffixCase_attempt_read["bytes"])

(*
  @type: (() => Int);
*)
suffixCase_attempt_handed == suffixCase_attempt_read["bytes"]

(*
  @type: (() => Bool);
*)
suffixCase_attempt_StaleAttemptServesNoHit ==
  suffixCase_attempt_read["step"] = "done"
    => suffixCase_attempt_read["out"]
      \in { (suffixCase_attempt_NOTHING),
        (suffixCase_attempt_bytesOf(suffixCase_attempt_read["id"])) }

(*
  @type: (() => Bool);
*)
suffixCase_attempt_refused ==
  suffixCase_attempt_read["step"] = "done"
    /\ suffixCase_attempt_read["out"] = suffixCase_attempt_NOTHING

(*
  @type: (() => Bool);
*)
suffixCase_attempt_init ==
  suffixCase_attempt_attempt_S_init
    /\ suffixCase_attempt_header
      = [
        suffixCase_attempt_u_264 \in suffixCase_attempt_attempt_S_UNITS |->
          suffixCase_attempt_BLANK
      ]
    /\ suffixCase_attempt_bytes
      = [
        suffixCase_attempt_u_271 \in suffixCase_attempt_attempt_S_UNITS |->
          0
      ]
    /\ suffixCase_attempt_commands = {}
    /\ suffixCase_attempt_ended = {}
    /\ suffixCase_attempt_broke = FALSE
    /\ suffixCase_attempt_fill = suffixCase_attempt_NO_FILL
    /\ suffixCase_attempt_second = suffixCase_attempt_NO_FILL
    /\ suffixCase_attempt_right = {}
    /\ suffixCase_attempt_free = suffixCase_attempt_attempt_S_UNITS
    /\ suffixCase_attempt_waiting = {}
    /\ suffixCase_attempt_poisoned = FALSE
    /\ suffixCase_attempt_read = suffixCase_attempt_NO_READ

(*
  @type: (() => Bool);
*)
suffixCase_attempt_filling ==
  ((suffixCase_attempt_idle /\ suffixCase_attempt_attempt_S_session = 2)
      /\ suffixCase_attempt_attempt_S_phase = "serving")
    /\ ~suffixCase_attempt_poisoned

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameRing ==
  suffixCase_attempt_attempt_S_sameAttempts
    /\ suffixCase_attempt_attempt_S_sameAsked
    /\ suffixCase_attempt_attempt_S_sameReach

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameRecord ==
  suffixCase_attempt_attempt_S_sameStore
    /\ suffixCase_attempt_attempt_S_drainPublished'
      := suffixCase_attempt_attempt_S_drainPublished

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameGhost ==
  suffixCase_attempt_attempt_S_removedIds'
      := suffixCase_attempt_attempt_S_removedIds
    /\ suffixCase_attempt_attempt_S_tombAt'
      := suffixCase_attempt_attempt_S_tombAt
    /\ suffixCase_attempt_attempt_S_insAt' := suffixCase_attempt_attempt_S_insAt
    /\ suffixCase_attempt_attempt_S_damagedLsns'
      := suffixCase_attempt_attempt_S_damagedLsns
    /\ suffixCase_attempt_attempt_S_sameLate

(*
  @type: (() => Seq({ certified: Int, end: Int, session: Int, start: Int }));
*)
suffixCase_attempt_attempt_S_suffixes ==
  IF ~suffixCase_attempt_attempt_S_named
  THEN <<>>
  ELSE IF ~suffixCase_attempt_attempt_S_recorded
  THEN suffixCase_attempt_attempt_S_chain
  ELSE Append(suffixCase_attempt_attempt_S_chain, [session |->
      suffixCase_attempt_attempt_S_session,
    start |-> suffixCase_attempt_attempt_S_start,
    certified |-> suffixCase_attempt_attempt_S_storedEnd,
    end |-> suffixCase_attempt_attempt_S_reserved])

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }, Int) => Bool);
*)
suffixCase_attempt_attempt_S_valid(suffixCase_attempt_attempt_S_sfx_2885, suffixCase_attempt_attempt_S_l_2885) ==
  ((suffixCase_attempt_attempt_S_blockAt(suffixCase_attempt_attempt_S_l_2885))[
        "lsn"
      ]
        = suffixCase_attempt_attempt_S_l_2885
      /\ (suffixCase_attempt_attempt_S_blockAt(suffixCase_attempt_attempt_S_l_2885))[
        "session"
      ]
        = suffixCase_attempt_attempt_S_sfx_2885["session"])
    /\ ~((suffixCase_attempt_attempt_S_blockAt(suffixCase_attempt_attempt_S_l_2885))[
      "damaged"
    ])

(*
  @type: (({ id: Int, inRun: Int, key: Int, part: Str, unit: Int }) => Bool);
*)
suffixCase_attempt_write(suffixCase_attempt_c_687) ==
  suffixCase_attempt_header'
      := (IF suffixCase_attempt_c_687["part"] = "bytes"
      THEN suffixCase_attempt_header
      ELSE [
        suffixCase_attempt_header EXCEPT
          ![suffixCase_attempt_c_687["unit"]] =
            suffixCase_attempt_headerOf(suffixCase_attempt_c_687["key"], suffixCase_attempt_c_687[
              "id"
            ])
      ])
    /\ suffixCase_attempt_bytes'
      := (IF suffixCase_attempt_c_687["part"] = "header"
      THEN suffixCase_attempt_bytes
      ELSE [
        suffixCase_attempt_bytes EXCEPT
          ![suffixCase_attempt_c_687["unit"]] =
            suffixCase_attempt_bytesOf(suffixCase_attempt_c_687["id"])
      ])

(*
  @type: (({ id: Int, inRun: Int, key: Int, part: Str, unit: Int }) => Bool);
*)
suffixCase_attempt_lies(suffixCase_attempt_c_642) ==
  (suffixCase_attempt_c_642["part"] = "bytes"
      \/ suffixCase_attempt_header[suffixCase_attempt_c_642["unit"]]
        = suffixCase_attempt_headerOf(suffixCase_attempt_c_642["key"], suffixCase_attempt_c_642[
          "id"
        ]))
    /\ (suffixCase_attempt_c_642["part"] = "header"
      \/ suffixCase_attempt_bytes[suffixCase_attempt_c_642["unit"]]
        = suffixCase_attempt_bytesOf(suffixCase_attempt_c_642["id"]))

(*
  @type: (() => Bool);
*)
suffixCase_attempt_ofSuffix ==
  suffixCase_attempt_keepUnits
    /\ suffixCase_attempt_keepDevice
    /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: ((Int) => Bool);
*)
suffixCase_attempt_attempt_S_floorSettles(suffixCase_attempt_attempt_S_c_5054) ==
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_moved ==
    suffixCase_attempt_attempt_S_raisedStart(suffixCase_attempt_attempt_S_c_5054,
    (suffixCase_attempt_attempt_S_ring = "turns"))
  IN
  suffixCase_attempt_attempt_S_start' := (suffixCase_attempt_attempt_S_moved)
    /\ suffixCase_attempt_attempt_S_capacity'
      := (suffixCase_attempt_attempt_S_room((suffixCase_attempt_attempt_S_lower(suffixCase_attempt_attempt_S_c_5054,
      (suffixCase_attempt_attempt_S_moved))), suffixCase_attempt_attempt_S_durable))
    /\ suffixCase_attempt_attempt_S_origin'
      := suffixCase_attempt_attempt_S_origin
    /\ suffixCase_attempt_attempt_S_ring' := suffixCase_attempt_attempt_S_ring
    /\ suffixCase_attempt_attempt_S_seenFloor'
      := (suffixCase_attempt_attempt_S_lower(suffixCase_attempt_attempt_S_c_5054,
      (suffixCase_attempt_attempt_S_moved)))

(*
  @type: ((Int) => (Int -> <<Int, Int>>));
*)
suffixCase_attempt_attempt_S_openTombs(suffixCase_attempt_attempt_S_end_2667) ==
  [
    suffixCase_attempt_attempt_S_id_2665 \in
      {
        suffixCase_attempt_attempt_S_id_2659 \in
          DOMAIN suffixCase_attempt_attempt_S_tombAt:
          suffixCase_attempt_attempt_S_tombAt[
              suffixCase_attempt_attempt_S_id_2659
            ][
              2
            ]
              < suffixCase_attempt_attempt_S_end_2667
            \/ suffixCase_attempt_attempt_S_tombDamaged(suffixCase_attempt_attempt_S_id_2659)
      } |->
      suffixCase_attempt_attempt_S_tombAt[suffixCase_attempt_attempt_S_id_2665]
  ]

(*
  @type: (() => Bool);
*)
suffixCase_attempt_oldBytes ==
  suffixCase_attempt_read["header"]
      = suffixCase_attempt_headerOf(suffixCase_attempt_read["key"], suffixCase_attempt_read[
        "id"
      ])
    /\ suffixCase_attempt_read["bytes"]
      /= suffixCase_attempt_bytesOf(suffixCase_attempt_read["id"])

(*
  @type: (() => Bool);
*)
q_init == suffixCase_attempt_init

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameMedia ==
  suffixCase_attempt_attempt_S_sameBlocks
    /\ suffixCase_attempt_attempt_S_sameRing

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Int);
*)
suffixCase_attempt_attempt_S_readEnd(suffixCase_attempt_attempt_S_sfx_2826) ==
  IF suffixCase_attempt_attempt_S_sfx_2826["session"]
    = (suffixCase_attempt_attempt_S_last((suffixCase_attempt_attempt_S_suffixes)))[
      "session"
    ]
  THEN suffixCase_attempt_attempt_S_sfx_2826["end"]
  ELSE suffixCase_attempt_attempt_S_sfx_2826["certified"]

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_sameLive ==
  suffixCase_attempt_attempt_S_live' := suffixCase_attempt_attempt_S_live
    /\ suffixCase_attempt_attempt_S_ever' := suffixCase_attempt_attempt_S_ever
    /\ suffixCase_attempt_attempt_S_nextId'
      := suffixCase_attempt_attempt_S_nextId
    /\ suffixCase_attempt_attempt_S_held' := suffixCase_attempt_attempt_S_held
    /\ suffixCase_attempt_attempt_S_payload'
      := suffixCase_attempt_attempt_S_payload
    /\ suffixCase_attempt_attempt_S_sameGhost

(*
  @type: ((Bool) => Bool);
*)
suffixCase_attempt_attempt_S_closing(suffixCase_attempt_attempt_S_closes_2723) ==
  suffixCase_attempt_attempt_S_live' := suffixCase_attempt_attempt_S_live
    /\ suffixCase_attempt_attempt_S_ever' := suffixCase_attempt_attempt_S_ever
    /\ suffixCase_attempt_attempt_S_nextId'
      := suffixCase_attempt_attempt_S_nextId
    /\ suffixCase_attempt_attempt_S_held' := suffixCase_attempt_attempt_S_held
    /\ suffixCase_attempt_attempt_S_payload'
      := suffixCase_attempt_attempt_S_payload
    /\ suffixCase_attempt_attempt_S_removedIds'
      := suffixCase_attempt_attempt_S_removedIds
    /\ suffixCase_attempt_attempt_S_insAt' := suffixCase_attempt_attempt_S_insAt
    /\ suffixCase_attempt_attempt_S_damagedLsns'
      := suffixCase_attempt_attempt_S_damagedLsns
    /\ suffixCase_attempt_attempt_S_missed'
      := suffixCase_attempt_attempt_S_missed
    /\ suffixCase_attempt_attempt_S_gone'
      := (IF suffixCase_attempt_attempt_S_closes_2723
      THEN suffixCase_attempt_attempt_S_gone
        \union suffixCase_attempt_attempt_S_missed
      ELSE suffixCase_attempt_attempt_S_gone)
    /\ suffixCase_attempt_attempt_S_tombAt'
      := (IF suffixCase_attempt_attempt_S_closes_2723
        /\ Len(suffixCase_attempt_attempt_S_chain) > 0
      THEN suffixCase_attempt_attempt_S_openTombs((suffixCase_attempt_attempt_S_last(suffixCase_attempt_attempt_S_chain))[
        "certified"
      ])
      ELSE suffixCase_attempt_attempt_S_tombAt)

(*
  @type: (() => Bool);
*)
suffixCase_attempt_neverRecoveredOldBytesRefused ==
  ~((suffixCase_attempt_refused /\ suffixCase_attempt_oldBytes)
    /\ suffixCase_attempt_attempt_S_session > 2)

(*
  @type: (() => Bool);
*)
suffixCase_attempt_beside ==
  suffixCase_attempt_attempt_S_turn < suffixCase_attempt_BOUND
    /\ suffixCase_attempt_attempt_S_turn'
      := (suffixCase_attempt_attempt_S_turn + 1)
    /\ suffixCase_attempt_attempt_S_ev' := suffixCase_attempt_attempt_S_ev
    /\ suffixCase_attempt_attempt_S_prior' := suffixCase_attempt_attempt_S_prior
    /\ suffixCase_attempt_attempt_S_dropFloor'
      := suffixCase_attempt_attempt_S_dropFloor
    /\ suffixCase_attempt_attempt_S_sealedRecord'
      := suffixCase_attempt_attempt_S_sealedRecord
    /\ suffixCase_attempt_attempt_S_drainLoss'
      := suffixCase_attempt_attempt_S_drainLoss
    /\ suffixCase_attempt_attempt_S_damagedRead'
      := suffixCase_attempt_attempt_S_damagedRead
    /\ suffixCase_attempt_attempt_S_phase' := suffixCase_attempt_attempt_S_phase
    /\ suffixCase_attempt_attempt_S_sameLog
    /\ suffixCase_attempt_attempt_S_sameMedia
    /\ suffixCase_attempt_attempt_S_sameRecord
    /\ suffixCase_attempt_attempt_S_sameGhost
    /\ suffixCase_attempt_attempt_S_live' := suffixCase_attempt_attempt_S_live
    /\ suffixCase_attempt_attempt_S_ever' := suffixCase_attempt_attempt_S_ever
    /\ suffixCase_attempt_attempt_S_held' := suffixCase_attempt_attempt_S_held
    /\ suffixCase_attempt_attempt_S_payload'
      := suffixCase_attempt_attempt_S_payload

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Set(Int));
*)
suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_sfx_2847) ==
  (IF suffixCase_attempt_attempt_S_sfx_2847["start"]
    > suffixCase_attempt_attempt_S_cut
  THEN suffixCase_attempt_attempt_S_sfx_2847["start"]
  ELSE suffixCase_attempt_attempt_S_cut)
    .. suffixCase_attempt_attempt_S_readEnd(suffixCase_attempt_attempt_S_sfx_2847)
      - 1

(*
  @type: (() => Bool);
*)
q_inv ==
  suffixCase_attempt_StaleAttemptServesNoHit
    /\ suffixCase_attempt_neverRecoveredOldBytesRefused

(*
  @type: (() => Bool);
*)
suffixCase_attempt_still ==
  suffixCase_attempt_beside
    /\ suffixCase_attempt_attempt_S_nextId'
      := suffixCase_attempt_attempt_S_nextId

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Int);
*)
suffixCase_attempt_attempt_S_firstInvalid(suffixCase_attempt_attempt_S_sfx_2948) ==
  LET (*
    @type: ((Int, Int) => Int);
  *)
  __QUINT_LAMBDA0(suffixCase_attempt_attempt_S_h_2946, suffixCase_attempt_attempt_S_l_2946) ==
    IF suffixCase_attempt_attempt_S_l_2946 < suffixCase_attempt_attempt_S_h_2946
      /\ ~(suffixCase_attempt_attempt_S_valid(suffixCase_attempt_attempt_S_sfx_2948,
      suffixCase_attempt_attempt_S_l_2946))
    THEN suffixCase_attempt_attempt_S_l_2946
    ELSE suffixCase_attempt_attempt_S_h_2946
  IN
  ApaFoldSet(__QUINT_LAMBDA0, (suffixCase_attempt_attempt_S_readEnd(suffixCase_attempt_attempt_S_sfx_2948)),
  (suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_sfx_2948)))

(*
  @type: (() => Bool);
*)
suffixCase_attempt_abort ==
  suffixCase_attempt_filling
    /\ suffixCase_attempt_fill /= suffixCase_attempt_NO_FILL
    /\ suffixCase_attempt_beside
    /\ suffixCase_attempt_attempt_S_nextId'
      := (suffixCase_attempt_attempt_S_nextId + 1)
    /\ suffixCase_attempt_fill' := suffixCase_attempt_second
    /\ suffixCase_attempt_second' := (suffixCase_attempt_NO_FILL)
    /\ suffixCase_attempt_waiting'
      := (suffixCase_attempt_waiting
        \union {[unit |-> suffixCase_attempt_fill["unit"],
          id |-> suffixCase_attempt_fill["id"]]})
    /\ suffixCase_attempt_right' := suffixCase_attempt_right
    /\ suffixCase_attempt_free' := suffixCase_attempt_free
    /\ suffixCase_attempt_poisoned' := suffixCase_attempt_poisoned
    /\ suffixCase_attempt_keepDevice
    /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }, Int) => Bool);
*)
suffixCase_attempt_attempt_S_whole(suffixCase_attempt_attempt_S_sfx_2924, suffixCase_attempt_attempt_S_l_2924) ==
  suffixCase_attempt_attempt_S_valid(suffixCase_attempt_attempt_S_sfx_2924, suffixCase_attempt_attempt_S_l_2924)
    /\ LET (*
      @type: ((Bool, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
    *)
    __QUINT_LAMBDA5(suffixCase_attempt_attempt_S_ok_2921, suffixCase_attempt_attempt_S_r_2921) ==
      suffixCase_attempt_attempt_S_ok_2921
        /\ (~(suffixCase_attempt_attempt_S_r_2921["split"])
          \/ (suffixCase_attempt_attempt_S_l_2924 + 1
              \in suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_sfx_2924)
            /\ suffixCase_attempt_attempt_S_valid(suffixCase_attempt_attempt_S_sfx_2924,
            (suffixCase_attempt_attempt_S_l_2924 + 1))))
    IN
    ApaFoldSeqLeft(__QUINT_LAMBDA5, TRUE, (suffixCase_attempt_attempt_S_blockAt(suffixCase_attempt_attempt_S_l_2924))[
      "recs"
    ])

(*
  @type: ((Int, Int) => Bool);
*)
suffixCase_attempt_begin(suffixCase_attempt_k_427, suffixCase_attempt_u_427) ==
  suffixCase_attempt_filling
    /\ suffixCase_attempt_fill = suffixCase_attempt_NO_FILL
    /\ suffixCase_attempt_u_427 \in suffixCase_attempt_free
    /\ (\A suffixCase_attempt_r_387 \in suffixCase_attempt_attempt_S_live:
      suffixCase_attempt_r_387["key"] /= suffixCase_attempt_k_427)
    /\ suffixCase_attempt_still
    /\ suffixCase_attempt_fill'
      := [id |-> suffixCase_attempt_attempt_S_nextId,
        key |-> suffixCase_attempt_k_427,
        unit |-> suffixCase_attempt_u_427,
        sent |-> 1,
        failed |-> FALSE]
    /\ suffixCase_attempt_second' := suffixCase_attempt_second
    /\ suffixCase_attempt_submit([id |-> suffixCase_attempt_attempt_S_nextId,
      key |-> suffixCase_attempt_k_427,
      unit |-> suffixCase_attempt_u_427,
      sent |-> 1,
      failed |-> FALSE], "bytes", 0)
    /\ suffixCase_attempt_free'
      := (suffixCase_attempt_free \ {suffixCase_attempt_u_427})

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Bool);
*)
suffixCase_attempt_attempt_S_damagedAt(suffixCase_attempt_attempt_S_sfx_3018) ==
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_hole ==
    suffixCase_attempt_attempt_S_firstInvalid(suffixCase_attempt_attempt_S_sfx_3018)
  IN
  suffixCase_attempt_attempt_S_hole
      < suffixCase_attempt_attempt_S_sfx_3018["certified"]
    \/ (\E suffixCase_attempt_attempt_S_l_3014 \in suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_sfx_3018):
      (suffixCase_attempt_attempt_S_l_3014 > suffixCase_attempt_attempt_S_hole
          /\ suffixCase_attempt_attempt_S_valid(suffixCase_attempt_attempt_S_sfx_3018,
          suffixCase_attempt_attempt_S_l_3014))
        /\ (suffixCase_attempt_attempt_S_blockAt(suffixCase_attempt_attempt_S_l_3014))[
          "command"
        ]
          > suffixCase_attempt_attempt_S_hole)

(*
  @type: ((Int) => Bool);
*)
suffixCase_attempt_take(suffixCase_attempt_k_1416) ==
  \E suffixCase_attempt_r \in {
    suffixCase_attempt_x_1372 \in suffixCase_attempt_attempt_S_live:
      suffixCase_attempt_x_1372["key"] = suffixCase_attempt_k_1416
  }:
    suffixCase_attempt_idle
      /\ suffixCase_attempt_attempt_S_phase = "serving"
      /\ suffixCase_attempt_still
      /\ suffixCase_attempt_keepUnits
      /\ suffixCase_attempt_keepDevice
      /\ suffixCase_attempt_read'
        := [step |-> "taken",
          id |-> suffixCase_attempt_r["id"],
          key |-> suffixCase_attempt_r["key"],
          unit |-> suffixCase_attempt_r["unit"],
          header |-> suffixCase_attempt_header[suffixCase_attempt_r["unit"]],
          bytes |-> suffixCase_attempt_bytes[suffixCase_attempt_r["unit"]],
          out |-> suffixCase_attempt_NOTHING]

(*
  @type: ((Int) => Bool);
*)
suffixCase_attempt_giveBack(suffixCase_attempt_u_1261) ==
  \E suffixCase_attempt_w \in {
    suffixCase_attempt_w_1199 \in suffixCase_attempt_waiting:
      suffixCase_attempt_w_1199["unit"] = suffixCase_attempt_u_1261
  }:
    LET (*
      @type: (() => Bool);
    *)
    suffixCase_attempt_counted ==
      suffixCase_attempt_w["id"] \in suffixCase_attempt_right
    IN
    LET (*
      @type: (() => Bool);
    *)
    suffixCase_attempt_countedAtReturn ==
      suffixCase_attempt_w["id"] \in suffixCase_attempt_right
    IN
    suffixCase_attempt_filling
      /\ ~(suffixCase_attempt_u_1261 \in suffixCase_attempt_attempt_S_held)
      /\ ~suffixCase_attempt_counted
      /\ suffixCase_attempt_still
      /\ suffixCase_attempt_poisoned' := (suffixCase_attempt_countedAtReturn)
      /\ suffixCase_attempt_free'
        := (IF suffixCase_attempt_countedAtReturn
        THEN suffixCase_attempt_free
        ELSE suffixCase_attempt_free \union {suffixCase_attempt_u_1261})
      /\ suffixCase_attempt_waiting'
        := (IF suffixCase_attempt_countedAtReturn
        THEN suffixCase_attempt_waiting
        ELSE suffixCase_attempt_waiting \ {suffixCase_attempt_w})
      /\ suffixCase_attempt_fill' := suffixCase_attempt_fill
      /\ suffixCase_attempt_second' := suffixCase_attempt_second
      /\ suffixCase_attempt_right' := suffixCase_attempt_right
      /\ suffixCase_attempt_keepDevice
      /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (({ id: Int, inRun: Int, key: Int, part: Str, unit: Int }) => Bool);
*)
suffixCase_attempt_terminal(suffixCase_attempt_c_817) ==
  LET (*
    @type: (() => Bool);
  *)
  suffixCase_attempt_last ==
    \A suffixCase_attempt_o_756 \in suffixCase_attempt_commands:
      suffixCase_attempt_o_756 = suffixCase_attempt_c_817
        \/ suffixCase_attempt_o_756["id"] /= suffixCase_attempt_c_817["id"]
  IN
  suffixCase_attempt_filling
    /\ suffixCase_attempt_c_817 \in suffixCase_attempt_commands
    /\ suffixCase_attempt_c_817["inRun"] = 0
    /\ suffixCase_attempt_still
    /\ suffixCase_attempt_write(suffixCase_attempt_c_817)
    /\ suffixCase_attempt_commands'
      := (suffixCase_attempt_commands \ {suffixCase_attempt_c_817})
    /\ suffixCase_attempt_ended'
      := (suffixCase_attempt_ended \union {suffixCase_attempt_c_817})
    /\ suffixCase_attempt_broke' := suffixCase_attempt_broke
    /\ suffixCase_attempt_right'
      := (IF suffixCase_attempt_last
      THEN suffixCase_attempt_right \ {suffixCase_attempt_c_817["id"]}
      ELSE suffixCase_attempt_right)
    /\ suffixCase_attempt_fill' := suffixCase_attempt_fill
    /\ suffixCase_attempt_second' := suffixCase_attempt_second
    /\ suffixCase_attempt_free' := suffixCase_attempt_free
    /\ suffixCase_attempt_waiting' := suffixCase_attempt_waiting
    /\ suffixCase_attempt_poisoned' := suffixCase_attempt_poisoned
    /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (({ id: Int, inRun: Int, key: Int, part: Str, unit: Int }) => Bool);
*)
suffixCase_attempt_land(suffixCase_attempt_c_738) ==
  suffixCase_attempt_attempt_S_session = 2
    /\ suffixCase_attempt_read["step"] /= "done"
    /\ suffixCase_attempt_c_738
      \in suffixCase_attempt_commands \union suffixCase_attempt_ended
    /\ (suffixCase_attempt_c_738 \in suffixCase_attempt_commands
      => suffixCase_attempt_c_738["inRun"] >= 0)
    /\ ~(suffixCase_attempt_lies(suffixCase_attempt_c_738))
    /\ suffixCase_attempt_still
    /\ suffixCase_attempt_write(suffixCase_attempt_c_738)
    /\ suffixCase_attempt_commands' := suffixCase_attempt_commands
    /\ suffixCase_attempt_ended' := suffixCase_attempt_ended
    /\ suffixCase_attempt_broke'
      := (suffixCase_attempt_broke
        \/ suffixCase_attempt_c_738 \in suffixCase_attempt_ended)
    /\ suffixCase_attempt_keepUnits
    /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (() => Bool);
*)
suffixCase_attempt_sendHeader ==
  suffixCase_attempt_filling
    /\ suffixCase_attempt_fill["sent"] = 1
    /\ suffixCase_attempt_still
    /\ suffixCase_attempt_fill'
      := [ suffixCase_attempt_fill EXCEPT !["sent"] = 2 ]
    /\ suffixCase_attempt_second' := suffixCase_attempt_second
    /\ suffixCase_attempt_submit(suffixCase_attempt_fill, "header", 0)
    /\ suffixCase_attempt_free' := suffixCase_attempt_free

(*
  @type: (({ certified: Int, end: Int, session: Int, start: Int }, Set(Int)) => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
*)
suffixCase_attempt_attempt_S_recordsOf(suffixCase_attempt_attempt_S_sfx_2984, suffixCase_attempt_attempt_S_ls_2984) ==
  LET (*
    @type: ((Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), Int) => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
  *)
  __QUINT_LAMBDA7(suffixCase_attempt_attempt_S_acc_2982, suffixCase_attempt_attempt_S_l_2982) ==
    suffixCase_attempt_attempt_S_acc_2982
      \union LET (*
        @type: ((Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
      *)
      __QUINT_LAMBDA6(suffixCase_attempt_attempt_S_t_2979, suffixCase_attempt_attempt_S_r_2979) ==
        suffixCase_attempt_attempt_S_t_2979
          \union {suffixCase_attempt_attempt_S_r_2979}
      IN
      ApaFoldSeqLeft(__QUINT_LAMBDA6, {}, (suffixCase_attempt_attempt_S_blockAt(suffixCase_attempt_attempt_S_l_2982))[
        "recs"
      ])
  IN
  ApaFoldSet(__QUINT_LAMBDA7, {}, {
    suffixCase_attempt_attempt_S_l_2962 \in suffixCase_attempt_attempt_S_ls_2984:
      suffixCase_attempt_attempt_S_whole(suffixCase_attempt_attempt_S_sfx_2984, suffixCase_attempt_attempt_S_l_2962)
  })

(*
  @type: (() => Bool);
*)
suffixCase_attempt_answer ==
  suffixCase_attempt_read["step"] = "taken"
    /\ suffixCase_attempt_still
    /\ suffixCase_attempt_keepUnits
    /\ suffixCase_attempt_keepDevice
    /\ suffixCase_attempt_read'
      := [
        [ suffixCase_attempt_read EXCEPT !["step"] = "done" ] EXCEPT
          !["out"] =
            IF suffixCase_attempt_named /\ suffixCase_attempt_summed
            THEN suffixCase_attempt_handed
            ELSE suffixCase_attempt_NOTHING
      ]

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_damaged ==
  LET (*
    @type: ((Bool, { certified: Int, end: Int, session: Int, start: Int }) => Bool);
  *)
  __QUINT_LAMBDA1(suffixCase_attempt_attempt_S_d_3028, suffixCase_attempt_attempt_S_sfx_3028) ==
    suffixCase_attempt_attempt_S_d_3028
      \/ suffixCase_attempt_attempt_S_damagedAt(suffixCase_attempt_attempt_S_sfx_3028)
  IN
  ApaFoldSeqLeft(__QUINT_LAMBDA1, FALSE, (suffixCase_attempt_attempt_S_suffixes))

(*
  @type: ((Str) => Bool);
*)
suffixCase_attempt_attempt_S_tick(suffixCase_attempt_attempt_S_act_2473) ==
  suffixCase_attempt_attempt_S_turn < suffixCase_attempt_attempt_S_BOUND
    /\ suffixCase_attempt_attempt_S_phase /= "refused"
    /\ suffixCase_attempt_attempt_S_turn'
      := (suffixCase_attempt_attempt_S_turn + 1)
    /\ suffixCase_attempt_attempt_S_ev' := suffixCase_attempt_attempt_S_act_2473
    /\ suffixCase_attempt_attempt_S_prior'
      := <<
        suffixCase_attempt_attempt_S_live, suffixCase_attempt_attempt_S_held, suffixCase_attempt_attempt_S_open,
        suffixCase_attempt_attempt_S_lsnHead, suffixCase_attempt_attempt_S_reserved
      >>
    /\ suffixCase_attempt_attempt_S_dropFloor'
      := (IF suffixCase_attempt_attempt_S_act_2473 = "fallBack"
      THEN suffixCase_attempt_attempt_S_nextId
      ELSE suffixCase_attempt_attempt_S_dropFloor)
    /\ suffixCase_attempt_attempt_S_sealedRecord'
      := (IF suffixCase_attempt_attempt_S_act_2473 = "stopMutations"
      THEN <<
        suffixCase_attempt_attempt_S_cut, suffixCase_attempt_attempt_S_base, suffixCase_attempt_attempt_S_chain,
        suffixCase_attempt_attempt_S_named
      >>
      ELSE suffixCase_attempt_attempt_S_sealedRecord)
    /\ suffixCase_attempt_attempt_S_drainLoss'
      := (IF suffixCase_attempt_attempt_S_phase = "serving"
      THEN suffixCase_attempt_attempt_S_noLoss
      ELSE IF suffixCase_attempt_attempt_S_act_2473 = "lose"
        /\ suffixCase_attempt_attempt_S_tenureOpen
      THEN [phase |-> suffixCase_attempt_attempt_S_phase,
        cut |-> suffixCase_attempt_attempt_S_cut,
        head |-> suffixCase_attempt_attempt_S_lsnHead,
        certified |-> suffixCase_attempt_attempt_S_certified]
      ELSE suffixCase_attempt_attempt_S_drainLoss)
    /\ suffixCase_attempt_attempt_S_damagedRead'
      := (IF suffixCase_attempt_attempt_S_act_2473
          \in { "recover", "load", "handoffRecover" }
        /\ suffixCase_attempt_attempt_S_damaged
      THEN <<
        suffixCase_attempt_attempt_S_cut, (suffixCase_attempt_attempt_S_suffixes)
      >>
      ELSE suffixCase_attempt_attempt_S_damagedRead)

(*
  @type: ((Str) => Bool);
*)
suffixCase_attempt_attempt_S_refuse(suffixCase_attempt_attempt_S_act_3044) ==
  suffixCase_attempt_attempt_S_tick(suffixCase_attempt_attempt_S_act_3044)
    /\ suffixCase_attempt_attempt_S_sameLog
    /\ suffixCase_attempt_attempt_S_sameMedia
    /\ suffixCase_attempt_attempt_S_sameRecord
    /\ suffixCase_attempt_attempt_S_sameLive
    /\ suffixCase_attempt_attempt_S_phase' := suffixCase_attempt_attempt_S_phase

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }, Str) => Bool);
*)
suffixCase_attempt_attempt_S_stage(suffixCase_attempt_attempt_S_r_3222, suffixCase_attempt_attempt_S_act_3222) ==
  suffixCase_attempt_attempt_S_appending
    /\ Len(suffixCase_attempt_attempt_S_open) = 0
    /\ suffixCase_attempt_attempt_S_tick(suffixCase_attempt_attempt_S_act_3222)
    /\ suffixCase_attempt_attempt_S_phase' := suffixCase_attempt_attempt_S_phase
    /\ suffixCase_attempt_attempt_S_sameMedia
    /\ suffixCase_attempt_attempt_S_sameRecord
    /\ suffixCase_attempt_attempt_S_open'
      := <<suffixCase_attempt_attempt_S_r_3222>>
    /\ suffixCase_attempt_attempt_S_lsnHead'
      := suffixCase_attempt_attempt_S_lsnHead
    /\ suffixCase_attempt_attempt_S_reserved'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_capacity'
      := suffixCase_attempt_attempt_S_capacity
    /\ suffixCase_attempt_attempt_S_start' := suffixCase_attempt_attempt_S_start

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_seal ==
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_blocks ==
    IF suffixCase_attempt_attempt_S_open[(0 + 1)]["split"] THEN 2 ELSE 1
  IN
  suffixCase_attempt_attempt_S_appending
    /\ Len(suffixCase_attempt_attempt_S_open) = 1
    /\ suffixCase_attempt_attempt_S_tick("seal")
    /\ suffixCase_attempt_attempt_S_phase' := suffixCase_attempt_attempt_S_phase
    /\ suffixCase_attempt_attempt_S_sameRecord
    /\ suffixCase_attempt_attempt_S_live' := suffixCase_attempt_attempt_S_live
    /\ suffixCase_attempt_attempt_S_ever' := suffixCase_attempt_attempt_S_ever
    /\ suffixCase_attempt_attempt_S_nextId'
      := suffixCase_attempt_attempt_S_nextId
    /\ suffixCase_attempt_attempt_S_held' := suffixCase_attempt_attempt_S_held
    /\ suffixCase_attempt_attempt_S_payload'
      := suffixCase_attempt_attempt_S_payload
    /\ suffixCase_attempt_attempt_S_removedIds'
      := suffixCase_attempt_attempt_S_removedIds
    /\ suffixCase_attempt_attempt_S_damagedLsns'
      := suffixCase_attempt_attempt_S_damagedLsns
    /\ suffixCase_attempt_attempt_S_sameLate
    /\ suffixCase_attempt_attempt_S_tombAt'
      := (IF suffixCase_attempt_attempt_S_open[(0 + 1)]["kind"] = "ins"
      THEN suffixCase_attempt_attempt_S_tombAt
      ELSE LET (*
        @type: (() => (Int -> <<Int, Int>>));
      *)
      __quint_var0 == suffixCase_attempt_attempt_S_tombAt
      IN
      LET (*@type: (() => Set(Int)); *) __quint_var1 == DOMAIN __quint_var0 IN
      [
        __quint_var2 \in
          {suffixCase_attempt_attempt_S_open[(0 + 1)]["old"]}
            \union __quint_var1 |->
          IF __quint_var2 = suffixCase_attempt_attempt_S_open[(0 + 1)]["old"]
          THEN <<
            suffixCase_attempt_attempt_S_lsnHead, ((suffixCase_attempt_attempt_S_lsnHead
              + suffixCase_attempt_attempt_S_blocks)
              - 1)
          >>
          ELSE (__quint_var0)[__quint_var2]
      ])
    /\ suffixCase_attempt_attempt_S_insAt'
      := (IF suffixCase_attempt_attempt_S_open[(0 + 1)]["kind"] /= "rem"
      THEN LET (*
        @type: (() => (Int -> Int));
      *)
      __quint_var3 == suffixCase_attempt_attempt_S_insAt
      IN
      LET (*@type: (() => Set(Int)); *) __quint_var4 == DOMAIN __quint_var3 IN
      [
        __quint_var5 \in
          {suffixCase_attempt_attempt_S_open[(0 + 1)]["id"]} \union __quint_var4 |->
          IF __quint_var5 = suffixCase_attempt_attempt_S_open[(0 + 1)]["id"]
          THEN suffixCase_attempt_attempt_S_lsnHead
          ELSE (__quint_var3)[__quint_var5]
      ]
      ELSE suffixCase_attempt_attempt_S_insAt)
    /\ suffixCase_attempt_attempt_S_sameRing
    /\ suffixCase_attempt_attempt_S_lsnHead'
      := (suffixCase_attempt_attempt_S_lsnHead
        + suffixCase_attempt_attempt_S_blocks)
    /\ suffixCase_attempt_attempt_S_open' := <<>>
    /\ suffixCase_attempt_attempt_S_reserved'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_capacity'
      := suffixCase_attempt_attempt_S_capacity
    /\ suffixCase_attempt_attempt_S_start' := suffixCase_attempt_attempt_S_start
    /\ suffixCase_attempt_attempt_S_region'
      := suffixCase_attempt_attempt_S_region
    /\ suffixCase_attempt_attempt_S_replaced'
      := suffixCase_attempt_attempt_S_replaced
    /\ suffixCase_attempt_attempt_S_durable'
      := suffixCase_attempt_attempt_S_durable
    /\ suffixCase_attempt_attempt_S_certified'
      := suffixCase_attempt_attempt_S_certified
    /\ suffixCase_attempt_attempt_S_durableLive'
      := suffixCase_attempt_attempt_S_durableLive
    /\ suffixCase_attempt_attempt_S_before'
      := suffixCase_attempt_attempt_S_before
    /\ suffixCase_attempt_attempt_S_liveAt'
      := (LET (*
        @type: (() => (Int -> Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int })));
      *)
      __quint_var6 == suffixCase_attempt_attempt_S_liveAt
      IN
      LET (*@type: (() => Set(Int)); *) __quint_var7 == DOMAIN __quint_var6 IN
      [
        __quint_var8 \in
          {((suffixCase_attempt_attempt_S_lsnHead
            + suffixCase_attempt_attempt_S_blocks)
            - 1)}
            \union __quint_var7 |->
          IF __quint_var8
            = (suffixCase_attempt_attempt_S_lsnHead
              + suffixCase_attempt_attempt_S_blocks)
              - 1
          THEN suffixCase_attempt_attempt_S_live
          ELSE (__quint_var6)[__quint_var8]
      ])
    /\ suffixCase_attempt_attempt_S_pending'
      := ((suffixCase_attempt_attempt_S_pending
        \union {[lsn |-> suffixCase_attempt_attempt_S_lsnHead,
          session |-> suffixCase_attempt_attempt_S_session,
          recs |-> suffixCase_attempt_attempt_S_open,
          damaged |-> FALSE,
          command |-> -1]})
        \union (IF suffixCase_attempt_attempt_S_blocks = 2
        THEN {[lsn |-> suffixCase_attempt_attempt_S_lsnHead + 1,
          session |-> suffixCase_attempt_attempt_S_session,
          recs |-> <<>>,
          damaged |-> FALSE,
          command |-> -1]}
        ELSE {}))

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Bool);
*)
suffixCase_attempt_attempt_S_land(suffixCase_attempt_attempt_S_b_3816) ==
  suffixCase_attempt_attempt_S_b_3816 \in suffixCase_attempt_attempt_S_pending
    /\ suffixCase_attempt_attempt_S_outstanding(suffixCase_attempt_attempt_S_b_3816)
    /\ suffixCase_attempt_attempt_S_region[
      (suffixCase_attempt_attempt_S_b_3816["lsn"]
        % suffixCase_attempt_attempt_S_J)
    ][
      "lsn"
    ]
      < suffixCase_attempt_attempt_S_b_3816["lsn"]
    /\ suffixCase_attempt_attempt_S_tick("land")
    /\ suffixCase_attempt_attempt_S_phase' := suffixCase_attempt_attempt_S_phase
    /\ suffixCase_attempt_attempt_S_sameLog
    /\ suffixCase_attempt_attempt_S_sameRecord
    /\ suffixCase_attempt_attempt_S_sameLive
    /\ suffixCase_attempt_attempt_S_sameRing
    /\ suffixCase_attempt_attempt_S_region'
      := [
        suffixCase_attempt_attempt_S_region EXCEPT
          ![suffixCase_attempt_attempt_S_b_3816["lsn"]
            % suffixCase_attempt_attempt_S_J] =
            suffixCase_attempt_attempt_S_sent(suffixCase_attempt_attempt_S_b_3816)
      ]
    /\ suffixCase_attempt_attempt_S_replaced'
      := suffixCase_attempt_attempt_S_region[
        (suffixCase_attempt_attempt_S_b_3816["lsn"]
          % suffixCase_attempt_attempt_S_J)
      ][
        "lsn"
      ]
    /\ suffixCase_attempt_attempt_S_pending'
      := (suffixCase_attempt_attempt_S_pending
        \ {suffixCase_attempt_attempt_S_b_3816})
    /\ suffixCase_attempt_attempt_S_durable'
      := suffixCase_attempt_attempt_S_durable
    /\ suffixCase_attempt_attempt_S_certified'
      := suffixCase_attempt_attempt_S_certified
    /\ suffixCase_attempt_attempt_S_liveAt'
      := suffixCase_attempt_attempt_S_liveAt
    /\ suffixCase_attempt_attempt_S_durableLive'
      := suffixCase_attempt_attempt_S_durableLive
    /\ suffixCase_attempt_attempt_S_before'
      := suffixCase_attempt_attempt_S_before

(*
  @type: (({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }) => Bool);
*)
suffixCase_attempt_attempt_S_complete(suffixCase_attempt_attempt_S_b_3943) ==
  suffixCase_attempt_attempt_S_tenureOpen
    /\ suffixCase_attempt_attempt_S_b_3943
      \in suffixCase_attempt_attempt_S_pending
    /\ suffixCase_attempt_attempt_S_b_3943["lsn"]
      = suffixCase_attempt_attempt_S_durable
    /\ suffixCase_attempt_attempt_S_tick("complete")
    /\ suffixCase_attempt_attempt_S_phase' := suffixCase_attempt_attempt_S_phase
    /\ suffixCase_attempt_attempt_S_sameRecord
    /\ suffixCase_attempt_attempt_S_lsnHead'
      := suffixCase_attempt_attempt_S_lsnHead
    /\ suffixCase_attempt_attempt_S_open' := suffixCase_attempt_attempt_S_open
    /\ suffixCase_attempt_attempt_S_reserved'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_start' := suffixCase_attempt_attempt_S_start
    /\ suffixCase_attempt_attempt_S_capacity'
      := (suffixCase_attempt_attempt_S_room(suffixCase_attempt_attempt_S_seenFloor,
      (suffixCase_attempt_attempt_S_durable + 1)))
    /\ suffixCase_attempt_attempt_S_sameAsked
    /\ suffixCase_attempt_attempt_S_sameReach
    /\ suffixCase_attempt_attempt_S_stray' := suffixCase_attempt_attempt_S_stray
    /\ suffixCase_attempt_attempt_S_hidden'
      := {
        suffixCase_attempt_attempt_S_h_3869 \in
          suffixCase_attempt_attempt_S_hidden:
          suffixCase_attempt_attempt_S_h_3869["lsn"]
            /= suffixCase_attempt_attempt_S_b_3943["lsn"]
      }
    /\ suffixCase_attempt_attempt_S_region'
      := [
        suffixCase_attempt_attempt_S_region EXCEPT
          ![suffixCase_attempt_attempt_S_b_3943["lsn"]
            % suffixCase_attempt_attempt_S_J] =
            suffixCase_attempt_attempt_S_sent(suffixCase_attempt_attempt_S_b_3943)
      ]
    /\ suffixCase_attempt_attempt_S_replaced'
      := (suffixCase_attempt_attempt_S_displaced(suffixCase_attempt_attempt_S_b_3943))
    /\ suffixCase_attempt_attempt_S_pending'
      := (suffixCase_attempt_attempt_S_pending
        \ {suffixCase_attempt_attempt_S_b_3943})
    /\ suffixCase_attempt_attempt_S_durable'
      := (suffixCase_attempt_attempt_S_durable + 1)
    /\ suffixCase_attempt_attempt_S_certified'
      := suffixCase_attempt_attempt_S_certified
    /\ suffixCase_attempt_attempt_S_liveAt'
      := suffixCase_attempt_attempt_S_liveAt
    /\ suffixCase_attempt_attempt_S_before'
      := suffixCase_attempt_attempt_S_before
    /\ suffixCase_attempt_attempt_S_durableLive'
      := (IF suffixCase_attempt_attempt_S_b_3943["lsn"]
        \in DOMAIN suffixCase_attempt_attempt_S_liveAt
      THEN suffixCase_attempt_attempt_S_liveAt[
        suffixCase_attempt_attempt_S_b_3943["lsn"]
      ]
      ELSE suffixCase_attempt_attempt_S_durableLive)
    /\ suffixCase_attempt_attempt_S_live' := suffixCase_attempt_attempt_S_live
    /\ suffixCase_attempt_attempt_S_ever' := suffixCase_attempt_attempt_S_ever
    /\ suffixCase_attempt_attempt_S_nextId'
      := suffixCase_attempt_attempt_S_nextId
    /\ suffixCase_attempt_attempt_S_payload'
      := suffixCase_attempt_attempt_S_payload
    /\ suffixCase_attempt_attempt_S_sameGhost
    /\ suffixCase_attempt_attempt_S_held'
      := (suffixCase_attempt_attempt_S_held
        \ suffixCase_attempt_attempt_S_releases(suffixCase_attempt_attempt_S_b_3943))

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_publish ==
  suffixCase_attempt_attempt_S_phase \in { "serving", "fillsStopped" }
    /\ Len(suffixCase_attempt_attempt_S_open) = 0
    /\ suffixCase_attempt_attempt_S_passCut < 0
    /\ suffixCase_attempt_attempt_S_tick("publish")
    /\ suffixCase_attempt_attempt_S_askedCut < 0
    /\ suffixCase_attempt_attempt_S_sameAttempts
    /\ suffixCase_attempt_attempt_S_sameAsked
    /\ suffixCase_attempt_attempt_S_floorSettles(suffixCase_attempt_attempt_S_lsnHead)
    /\ suffixCase_attempt_attempt_S_phase'
      := (IF suffixCase_attempt_attempt_S_phase = "fillsStopped"
      THEN "published"
      ELSE suffixCase_attempt_attempt_S_phase)
    /\ suffixCase_attempt_attempt_S_closing((~suffixCase_attempt_attempt_S_recorded))
    /\ suffixCase_attempt_attempt_S_lsnHead'
      := suffixCase_attempt_attempt_S_lsnHead
    /\ suffixCase_attempt_attempt_S_open' := suffixCase_attempt_attempt_S_open
    /\ suffixCase_attempt_attempt_S_reserved'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_region'
      := suffixCase_attempt_attempt_S_region
    /\ suffixCase_attempt_attempt_S_pending'
      := suffixCase_attempt_attempt_S_pending
    /\ suffixCase_attempt_attempt_S_replaced'
      := suffixCase_attempt_attempt_S_replaced
    /\ suffixCase_attempt_attempt_S_durable'
      := suffixCase_attempt_attempt_S_durable
    /\ suffixCase_attempt_attempt_S_certified'
      := suffixCase_attempt_attempt_S_certified
    /\ suffixCase_attempt_attempt_S_liveAt'
      := [
        suffixCase_attempt_attempt_S_l_5125 \in
          {
            suffixCase_attempt_attempt_S_l_5119 \in
              DOMAIN suffixCase_attempt_attempt_S_liveAt:
              suffixCase_attempt_attempt_S_l_5119
                >= suffixCase_attempt_attempt_S_lsnHead
          } |->
          suffixCase_attempt_attempt_S_liveAt[
            suffixCase_attempt_attempt_S_l_5125
          ]
      ]
    /\ suffixCase_attempt_attempt_S_durableLive'
      := suffixCase_attempt_attempt_S_live
    /\ suffixCase_attempt_attempt_S_before'
      := suffixCase_attempt_attempt_S_before
    /\ suffixCase_attempt_attempt_S_cut' := suffixCase_attempt_attempt_S_lsnHead
    /\ suffixCase_attempt_attempt_S_base' := suffixCase_attempt_attempt_S_live
    /\ suffixCase_attempt_attempt_S_named' := TRUE
    /\ suffixCase_attempt_attempt_S_passCut'
      := suffixCase_attempt_attempt_S_passCut
    /\ suffixCase_attempt_attempt_S_passBase'
      := suffixCase_attempt_attempt_S_passBase
    /\ suffixCase_attempt_attempt_S_recovered'
      := suffixCase_attempt_attempt_S_recovered
    /\ suffixCase_attempt_attempt_S_damage'
      := suffixCase_attempt_attempt_S_damage
    /\ suffixCase_attempt_attempt_S_conflict'
      := suffixCase_attempt_attempt_S_conflict
    /\ suffixCase_attempt_attempt_S_excludedIds'
      := suffixCase_attempt_attempt_S_excludedIds
    /\ suffixCase_attempt_attempt_S_supersededIds'
      := suffixCase_attempt_attempt_S_supersededIds
    /\ suffixCase_attempt_attempt_S_droppedIds'
      := suffixCase_attempt_attempt_S_droppedIds
    /\ suffixCase_attempt_attempt_S_session'
      := suffixCase_attempt_attempt_S_session
    /\ suffixCase_attempt_attempt_S_owed' := suffixCase_attempt_attempt_S_owed
    /\ suffixCase_attempt_attempt_S_applied'
      := suffixCase_attempt_attempt_S_applied
    /\ suffixCase_attempt_attempt_S_departed'
      := suffixCase_attempt_attempt_S_departed
    /\ suffixCase_attempt_attempt_S_chain'
      := (LET (*
        @type: ((Seq({ certified: Int, end: Int, session: Int, start: Int }), { certified: Int, end: Int, session: Int, start: Int }) => Seq({ certified: Int, end: Int, session: Int, start: Int }));
      *)
      __QUINT_LAMBDA4(suffixCase_attempt_attempt_S_kept_5194, suffixCase_attempt_attempt_S_sfx_5194) ==
        IF suffixCase_attempt_attempt_S_sfx_5194["end"]
          <= suffixCase_attempt_attempt_S_lsnHead
        THEN suffixCase_attempt_attempt_S_kept_5194
        ELSE Append(suffixCase_attempt_attempt_S_kept_5194, suffixCase_attempt_attempt_S_sfx_5194)
      IN
      ApaFoldSeqLeft(__QUINT_LAMBDA4, <<>>, suffixCase_attempt_attempt_S_chain))
    /\ suffixCase_attempt_attempt_S_drainPublished'
      := (suffixCase_attempt_attempt_S_phase = "fillsStopped")

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_extend ==
  suffixCase_attempt_attempt_S_appending
    /\ suffixCase_attempt_attempt_S_reserved
      < suffixCase_attempt_attempt_S_capacity
    /\ suffixCase_attempt_attempt_S_tick("extend")
    /\ suffixCase_attempt_attempt_S_phase' := suffixCase_attempt_attempt_S_phase
    /\ suffixCase_attempt_attempt_S_sameMedia
    /\ suffixCase_attempt_attempt_S_sameRecord
    /\ suffixCase_attempt_attempt_S_sameLive
    /\ suffixCase_attempt_attempt_S_lsnHead'
      := suffixCase_attempt_attempt_S_lsnHead
    /\ suffixCase_attempt_attempt_S_open' := suffixCase_attempt_attempt_S_open
    /\ suffixCase_attempt_attempt_S_reserved'
      := (suffixCase_attempt_attempt_S_reserved + 1)
    /\ suffixCase_attempt_attempt_S_capacity'
      := suffixCase_attempt_attempt_S_capacity
    /\ suffixCase_attempt_attempt_S_start' := suffixCase_attempt_attempt_S_start

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_lose ==
  (suffixCase_attempt_attempt_S_tenureOpen
      \/ suffixCase_attempt_attempt_S_phase = "loaded")
    /\ suffixCase_attempt_attempt_S_tick("lose")
    /\ suffixCase_attempt_attempt_S_phase' := "lost"
    /\ suffixCase_attempt_attempt_S_sameLog
    /\ suffixCase_attempt_attempt_S_sameMedia
    /\ suffixCase_attempt_attempt_S_sameStore
    /\ suffixCase_attempt_attempt_S_drainPublished' := FALSE
    /\ suffixCase_attempt_attempt_S_sameLive

(*
  @type: ((Set({ command: Int, damaged: Bool, lsn: Int, recs: Seq({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }), session: Int }), Bool, Str) => Bool);
*)
suffixCase_attempt_attempt_S_replay(suffixCase_attempt_attempt_S_late_6591, suffixCase_attempt_attempt_S_writes_6591,
suffixCase_attempt_attempt_S_act_6591) ==
  LET (*
    @type: (() => Bool);
  *)
  suffixCase_attempt_attempt_S_cold == ~suffixCase_attempt_attempt_S_named
  IN
  LET (*
    @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Int);
  *)
  suffixCase_attempt_attempt_S_firstHole(suffixCase_attempt_attempt_S_sfx_5827) ==
    LET (*
      @type: ((Int, Int) => Int);
    *)
    __QUINT_LAMBDA8(suffixCase_attempt_attempt_S_h_5825, suffixCase_attempt_attempt_S_l_5825) ==
      IF suffixCase_attempt_attempt_S_l_5825
          < suffixCase_attempt_attempt_S_h_5825
        /\ ~(suffixCase_attempt_attempt_S_whole(suffixCase_attempt_attempt_S_sfx_5827,
        suffixCase_attempt_attempt_S_l_5825))
      THEN suffixCase_attempt_attempt_S_l_5825
      ELSE suffixCase_attempt_attempt_S_h_5825
    IN
    ApaFoldSet(__QUINT_LAMBDA8, suffixCase_attempt_attempt_S_sfx_5827["end"], (suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_sfx_5827)))
  IN
  LET (*
    @type: (() => Set(<<Int, { certified: Int, end: Int, session: Int, start: Int }>>));
  *)
  suffixCase_attempt_attempt_S_levels ==
    {
      <<
        suffixCase_attempt_attempt_S_k_5841, (suffixCase_attempt_attempt_S_suffixes)[
          (suffixCase_attempt_attempt_S_k_5841 - 1 + 1)
        ]
      >>:
        suffixCase_attempt_attempt_S_k_5841 \in
          1 .. Len((suffixCase_attempt_attempt_S_suffixes))
    }
  IN
  LET (*
    @type: (() => Set(<<Int, Int>>));
  *)
  suffixCase_attempt_attempt_S_frontier ==
    LET (*
      @type: ((Set(<<Int, Int>>), <<Int, { certified: Int, end: Int, session: Int, start: Int }>>) => Set(<<Int, Int>>));
    *)
    __QUINT_LAMBDA9(suffixCase_attempt_attempt_S_acc_5880, suffixCase_attempt_attempt_S_ks_5880) ==
      suffixCase_attempt_attempt_S_acc_5880
        \union {
          <<
            suffixCase_attempt_attempt_S_ks_5880[1], suffixCase_attempt_attempt_S_r_5877[
              "old"
            ]
          >>:
            suffixCase_attempt_attempt_S_r_5877 \in
              {
                suffixCase_attempt_attempt_S_r_5867 \in
                  suffixCase_attempt_attempt_S_recordsOf(suffixCase_attempt_attempt_S_ks_5880[
                    2
                  ], (suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_ks_5880[
                    2
                  ]))):
                  suffixCase_attempt_attempt_S_r_5867["kind"] /= "ins"
              }
        }
    IN
    ApaFoldSet(__QUINT_LAMBDA9, {}, (suffixCase_attempt_attempt_S_levels))
  IN
  LET (*
    @type: (({ certified: Int, end: Int, session: Int, start: Int }) => Set(Int));
  *)
  suffixCase_attempt_attempt_S_counted(suffixCase_attempt_attempt_S_sfx_5899) ==
    {
      suffixCase_attempt_attempt_S_l_5897 \in
        suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_sfx_5899):
        suffixCase_attempt_attempt_S_l_5897
            < suffixCase_attempt_attempt_S_firstInvalid(suffixCase_attempt_attempt_S_sfx_5899)
          \/ suffixCase_attempt_attempt_S_damagedAt(suffixCase_attempt_attempt_S_sfx_5899)
    }
  IN
  LET (*
    @type: (() => Set(<<Int, Int>>));
  *)
  suffixCase_attempt_attempt_S_excluded ==
    suffixCase_attempt_attempt_S_frontier
      \intersect LET (*
        @type: ((Set(<<Int, Int>>), <<Int, { certified: Int, end: Int, session: Int, start: Int }>>) => Set(<<Int, Int>>));
      *)
      __QUINT_LAMBDA10(suffixCase_attempt_attempt_S_acc_5926, suffixCase_attempt_attempt_S_ks_5926) ==
        suffixCase_attempt_attempt_S_acc_5926
          \union {
            <<
              suffixCase_attempt_attempt_S_ks_5926[1], suffixCase_attempt_attempt_S_r_5923[
                "old"
              ]
            >>:
              suffixCase_attempt_attempt_S_r_5923 \in
                suffixCase_attempt_attempt_S_recordsOf(suffixCase_attempt_attempt_S_ks_5926[
                  2
                ], (suffixCase_attempt_attempt_S_counted(suffixCase_attempt_attempt_S_ks_5926[
                  2
                ])))
          }
      IN
      ApaFoldSet(__QUINT_LAMBDA10, {}, (suffixCase_attempt_attempt_S_levels))
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixCase_attempt_attempt_S_inserted ==
    LET (*
      @type: ((Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>), <<Int, { certified: Int, end: Int, session: Int, start: Int }>>) => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
    *)
    __QUINT_LAMBDA11(suffixCase_attempt_attempt_S_acc_5969, suffixCase_attempt_attempt_S_ks_5969) ==
      suffixCase_attempt_attempt_S_acc_5969
        \union {
          <<
            suffixCase_attempt_attempt_S_ks_5969[1], suffixCase_attempt_attempt_S_r_5966
          >>:
            suffixCase_attempt_attempt_S_r_5966 \in
              {
                suffixCase_attempt_attempt_S_r_5958 \in
                  suffixCase_attempt_attempt_S_recordsOf(suffixCase_attempt_attempt_S_ks_5969[
                    2
                  ], {
                    suffixCase_attempt_attempt_S_l_5949 \in
                      suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_ks_5969[
                        2
                      ]):
                      suffixCase_attempt_attempt_S_l_5949
                        < suffixCase_attempt_attempt_S_firstHole(suffixCase_attempt_attempt_S_ks_5969[
                          2
                        ])
                  }):
                  suffixCase_attempt_attempt_S_r_5958["kind"] /= "rem"
              }
        }
    IN
    ApaFoldSet(__QUINT_LAMBDA11, {}, (suffixCase_attempt_attempt_S_levels))
  IN
  LET (*
    @type: (() => Set(Int));
  *)
  suffixCase_attempt_attempt_S_dropped ==
    LET (*
      @type: ((Set(Int), <<Int, { certified: Int, end: Int, session: Int, start: Int }>>) => Set(Int));
    *)
    __QUINT_LAMBDA12(suffixCase_attempt_attempt_S_acc_6014, suffixCase_attempt_attempt_S_ks_6014) ==
      suffixCase_attempt_attempt_S_acc_6014
        \union {
          suffixCase_attempt_attempt_S_r_6011["id"]:
            suffixCase_attempt_attempt_S_r_6011 \in
              {
                suffixCase_attempt_attempt_S_r_6005 \in
                  suffixCase_attempt_attempt_S_recordsOf(suffixCase_attempt_attempt_S_ks_6014[
                    2
                  ], {
                    suffixCase_attempt_attempt_S_l_5996 \in
                      suffixCase_attempt_attempt_S_lsns(suffixCase_attempt_attempt_S_ks_6014[
                        2
                      ]):
                      suffixCase_attempt_attempt_S_l_5996
                          >= suffixCase_attempt_attempt_S_firstHole(suffixCase_attempt_attempt_S_ks_6014[
                            2
                          ])
                        /\ suffixCase_attempt_attempt_S_damagedAt(suffixCase_attempt_attempt_S_ks_6014[
                          2
                        ])
                  }):
                  suffixCase_attempt_attempt_S_r_6005["kind"] /= "rem"
              }
        }
    IN
    ApaFoldSet(__QUINT_LAMBDA12, {}, (suffixCase_attempt_attempt_S_levels))
  IN
  LET (*
    @type: ((Int) => { ins: Set(Int), rem: Set(Int) });
  *)
  suffixCase_attempt_attempt_S_took(suffixCase_attempt_attempt_S_k_6055) ==
    [ins |->
        {
          suffixCase_attempt_attempt_S_p_6035[2]["id"]:
            suffixCase_attempt_attempt_S_p_6035 \in
              {
                suffixCase_attempt_attempt_S_p_6027 \in
                  suffixCase_attempt_attempt_S_inserted:
                  suffixCase_attempt_attempt_S_p_6027[1]
                    = suffixCase_attempt_attempt_S_k_6055
              }
        },
      rem |->
        {
          suffixCase_attempt_attempt_S_p_6051[2]:
            suffixCase_attempt_attempt_S_p_6051 \in
              {
                suffixCase_attempt_attempt_S_p_6045 \in
                  suffixCase_attempt_attempt_S_excluded:
                  suffixCase_attempt_attempt_S_p_6045[1]
                    = suffixCase_attempt_attempt_S_k_6055
              }
        }]
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixCase_attempt_attempt_S_eligible ==
    {
      suffixCase_attempt_attempt_S_p_6081 \in
        {
          <<0, suffixCase_attempt_attempt_S_r_6062>>:
            suffixCase_attempt_attempt_S_r_6062 \in
              suffixCase_attempt_attempt_S_base
        }
          \union suffixCase_attempt_attempt_S_inserted:
        ~(\E suffixCase_attempt_attempt_S_x_6078 \in suffixCase_attempt_attempt_S_excluded:
          suffixCase_attempt_attempt_S_x_6078[2]
            = suffixCase_attempt_attempt_S_p_6081[2]["id"])
    }
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixCase_attempt_attempt_S_candidates ==
    {
      suffixCase_attempt_attempt_S_p_6113 \in
        suffixCase_attempt_attempt_S_eligible:
        \A suffixCase_attempt_attempt_S_q_6111 \in suffixCase_attempt_attempt_S_eligible:
          suffixCase_attempt_attempt_S_q_6111[2]["key"]
              /= suffixCase_attempt_attempt_S_p_6113[2]["key"]
            \/ suffixCase_attempt_attempt_S_q_6111[2]["id"]
              <= suffixCase_attempt_attempt_S_p_6113[2]["id"]
    }
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixCase_attempt_attempt_S_loaded ==
    {
      suffixCase_attempt_attempt_S_p_6145 \in
        suffixCase_attempt_attempt_S_candidates:
        \A suffixCase_attempt_attempt_S_q_6143 \in suffixCase_attempt_attempt_S_candidates:
          (suffixCase_attempt_attempt_S_q_6143
                = suffixCase_attempt_attempt_S_p_6145
              \/ suffixCase_attempt_attempt_S_q_6143[2]["unit"]
                /= suffixCase_attempt_attempt_S_p_6145[2]["unit"])
            \/ suffixCase_attempt_attempt_S_q_6143[1]
              < suffixCase_attempt_attempt_S_p_6145[1]
    }
  IN
  LET (*
    @type: (() => Set(<<Int, { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }>>));
  *)
  suffixCase_attempt_attempt_S_superseded ==
    {
      suffixCase_attempt_attempt_S_p_6178 \in
        suffixCase_attempt_attempt_S_eligible:
        ~(suffixCase_attempt_attempt_S_p_6178
            \in suffixCase_attempt_attempt_S_candidates)
          \/ (\E suffixCase_attempt_attempt_S_q_6175 \in suffixCase_attempt_attempt_S_candidates:
            suffixCase_attempt_attempt_S_q_6175[2]["unit"]
                = suffixCase_attempt_attempt_S_p_6178[2]["unit"]
              /\ suffixCase_attempt_attempt_S_q_6175[1]
                > suffixCase_attempt_attempt_S_p_6178[1])
    }
  IN
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_floor ==
    IF suffixCase_attempt_attempt_S_cold
    THEN suffixCase_attempt_attempt_S_reserved
    ELSE suffixCase_attempt_attempt_S_cut
  IN
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_capacityNext ==
    (IF suffixCase_attempt_attempt_S_floor
      < suffixCase_attempt_attempt_S_reserved
    THEN suffixCase_attempt_attempt_S_floor
    ELSE suffixCase_attempt_attempt_S_reserved)
      + suffixCase_attempt_attempt_S_J
  IN
  LET (*
    @type: (() => Bool);
  *)
  suffixCase_attempt_attempt_S_bare ==
    Len((suffixCase_attempt_attempt_S_suffixes)) = 0
  IN
  LET (*
    @type: (() => Int);
  *)
  suffixCase_attempt_attempt_S_end ==
    IF suffixCase_attempt_attempt_S_bare
      \/ suffixCase_attempt_attempt_S_firstInvalid((suffixCase_attempt_attempt_S_last((suffixCase_attempt_attempt_S_suffixes))))
        <= (suffixCase_attempt_attempt_S_last((suffixCase_attempt_attempt_S_suffixes)))[
          "certified"
        ]
    THEN 0
    ELSE suffixCase_attempt_attempt_S_firstInvalid((suffixCase_attempt_attempt_S_last((suffixCase_attempt_attempt_S_suffixes))))
  IN
  LET (*
    @type: (() => Bool);
  *)
  suffixCase_attempt_attempt_S_refused == suffixCase_attempt_attempt_S_damaged
  IN
  LET (*
    @type: (() => Bool);
  *)
  suffixCase_attempt_attempt_S_opens ==
    suffixCase_attempt_attempt_S_cold
      \/ (suffixCase_attempt_attempt_S_writes_6591
        /\ ~suffixCase_attempt_attempt_S_refused)
  IN
  LET (*
    @type: (() => Set({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }));
  *)
  suffixCase_attempt_attempt_S_installed ==
    IF suffixCase_attempt_attempt_S_refused
    THEN {}
    ELSE {
      suffixCase_attempt_attempt_S_p_6232[2]:
        suffixCase_attempt_attempt_S_p_6232 \in
          suffixCase_attempt_attempt_S_loaded
    }
  IN
  LET (*
    @type: (() => Set(Int));
  *)
  suffixCase_attempt_attempt_S_unloaded ==
    {
      suffixCase_attempt_attempt_S_id_6252 \in
        1 .. suffixCase_attempt_attempt_S_nextId - 1:
        ~(\E suffixCase_attempt_attempt_S_r_6249 \in suffixCase_attempt_attempt_S_installed:
          suffixCase_attempt_attempt_S_r_6249["id"]
            = suffixCase_attempt_attempt_S_id_6252)
    }
  IN
  suffixCase_attempt_attempt_S_phase \in { "lost", "transferred", "dropped" }
    /\ suffixCase_attempt_attempt_S_tick((IF suffixCase_attempt_attempt_S_cold
    THEN "coldOpen"
    ELSE IF suffixCase_attempt_attempt_S_phase = "transferred"
    THEN "handoffRecover"
    ELSE suffixCase_attempt_attempt_S_act_6591))
    /\ suffixCase_attempt_attempt_S_phase'
      := (IF suffixCase_attempt_attempt_S_opens
      THEN "serving"
      ELSE IF suffixCase_attempt_attempt_S_refused THEN "refused" ELSE "loaded")
    /\ suffixCase_attempt_attempt_S_pending'
      := {
        suffixCase_attempt_attempt_S_sent(suffixCase_attempt_attempt_S_b_6284):
          suffixCase_attempt_attempt_S_b_6284 \in
            suffixCase_attempt_attempt_S_late_6591
      }
    /\ suffixCase_attempt_attempt_S_region'
      := suffixCase_attempt_attempt_S_region
    /\ suffixCase_attempt_attempt_S_replaced'
      := suffixCase_attempt_attempt_S_replaced
    /\ suffixCase_attempt_attempt_S_durable'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_certified'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_liveAt' := (SetAsFun({}))
    /\ suffixCase_attempt_attempt_S_durableLive'
      := (suffixCase_attempt_attempt_S_installed)
    /\ suffixCase_attempt_attempt_S_before'
      := (IF suffixCase_attempt_attempt_S_cold
      THEN {}
      ELSE suffixCase_attempt_attempt_S_durableLive)
    /\ suffixCase_attempt_attempt_S_chain'
      := (IF suffixCase_attempt_attempt_S_opens
        /\ suffixCase_attempt_attempt_S_end > 0
      THEN suffixCase_attempt_attempt_S_raised((suffixCase_attempt_attempt_S_suffixes),
      (suffixCase_attempt_attempt_S_end))
      ELSE suffixCase_attempt_attempt_S_suffixes)
    /\ suffixCase_attempt_attempt_S_owed'
      := (IF suffixCase_attempt_attempt_S_opens
        \/ suffixCase_attempt_attempt_S_refused
      THEN 0
      ELSE suffixCase_attempt_attempt_S_end)
    /\ suffixCase_attempt_attempt_S_applied'
      := (IF suffixCase_attempt_attempt_S_bare
      THEN suffixCase_attempt_attempt_S_applied
      ELSE LET (*
        @type: (() => (Int -> { ins: Set(Int), rem: Set(Int) }));
      *)
      __quint_var9 == suffixCase_attempt_attempt_S_applied
      IN
      LET (*@type: (() => Set(Int)); *) __quint_var10 == DOMAIN __quint_var9 IN
      [
        __quint_var11 \in
          {(suffixCase_attempt_attempt_S_last((suffixCase_attempt_attempt_S_suffixes)))[
            "session"
          ]}
            \union __quint_var10 |->
          IF __quint_var11
            = (suffixCase_attempt_attempt_S_last((suffixCase_attempt_attempt_S_suffixes)))[
              "session"
            ]
          THEN suffixCase_attempt_attempt_S_took((Len((suffixCase_attempt_attempt_S_suffixes))))
          ELSE (__quint_var9)[__quint_var11]
      ])
    /\ suffixCase_attempt_attempt_S_departed'
      := {
        suffixCase_attempt_attempt_S_ks_6375[2]["session"]:
          suffixCase_attempt_attempt_S_ks_6375 \in
            {
              suffixCase_attempt_attempt_S_ks_6367 \in
                suffixCase_attempt_attempt_S_levels:
                suffixCase_attempt_attempt_S_ks_6367[1]
                    < Len((suffixCase_attempt_attempt_S_suffixes))
                  /\ suffixCase_attempt_attempt_S_took(suffixCase_attempt_attempt_S_ks_6367[
                    1
                  ])
                    /= suffixCase_attempt_attempt_S_applied[
                      suffixCase_attempt_attempt_S_ks_6367[2]["session"]
                    ]
            }
      }
    /\ suffixCase_attempt_attempt_S_cut' := (suffixCase_attempt_attempt_S_floor)
    /\ suffixCase_attempt_attempt_S_base' := suffixCase_attempt_attempt_S_base
    /\ suffixCase_attempt_attempt_S_named' := suffixCase_attempt_attempt_S_named
    /\ suffixCase_attempt_attempt_S_passCut' := (-1)
    /\ suffixCase_attempt_attempt_S_passBase' := {}
    /\ suffixCase_attempt_attempt_S_recovered'
      := {
        suffixCase_attempt_attempt_S_p_6400[2]:
          suffixCase_attempt_attempt_S_p_6400 \in
            suffixCase_attempt_attempt_S_loaded
      }
    /\ suffixCase_attempt_attempt_S_damage'
      := (suffixCase_attempt_attempt_S_damaged)
    /\ suffixCase_attempt_attempt_S_conflict'
      := (Cardinality((suffixCase_attempt_attempt_S_loaded))
        + Cardinality((suffixCase_attempt_attempt_S_superseded))
        /= Cardinality((suffixCase_attempt_attempt_S_eligible)))
    /\ suffixCase_attempt_attempt_S_excludedIds'
      := {
        suffixCase_attempt_attempt_S_p_6422[2]:
          suffixCase_attempt_attempt_S_p_6422 \in
            suffixCase_attempt_attempt_S_excluded
      }
    /\ suffixCase_attempt_attempt_S_supersededIds'
      := {
        suffixCase_attempt_attempt_S_p_6433[2]["id"]:
          suffixCase_attempt_attempt_S_p_6433 \in
            suffixCase_attempt_attempt_S_superseded
      }
    /\ suffixCase_attempt_attempt_S_droppedIds'
      := (suffixCase_attempt_attempt_S_dropped)
    /\ suffixCase_attempt_attempt_S_session'
      := (suffixCase_attempt_attempt_S_session + 2)
    /\ suffixCase_attempt_attempt_S_drainPublished' := FALSE
    /\ suffixCase_attempt_attempt_S_live'
      := (suffixCase_attempt_attempt_S_installed)
    /\ suffixCase_attempt_attempt_S_ever' := suffixCase_attempt_attempt_S_ever
    /\ suffixCase_attempt_attempt_S_nextId'
      := suffixCase_attempt_attempt_S_nextId
    /\ suffixCase_attempt_attempt_S_held' := {}
    /\ suffixCase_attempt_attempt_S_payload'
      := suffixCase_attempt_attempt_S_payload
    /\ suffixCase_attempt_attempt_S_removedIds'
      := suffixCase_attempt_attempt_S_removedIds
    /\ suffixCase_attempt_attempt_S_insAt' := suffixCase_attempt_attempt_S_insAt
    /\ suffixCase_attempt_attempt_S_damagedLsns'
      := suffixCase_attempt_attempt_S_damagedLsns
    /\ suffixCase_attempt_attempt_S_missed'
      := (suffixCase_attempt_attempt_S_unloaded)
    /\ suffixCase_attempt_attempt_S_gone'
      := (IF suffixCase_attempt_attempt_S_cold
        \/ (suffixCase_attempt_attempt_S_opens
          /\ suffixCase_attempt_attempt_S_reserved
            < suffixCase_attempt_attempt_S_capacityNext)
      THEN suffixCase_attempt_attempt_S_gone
        \union suffixCase_attempt_attempt_S_unloaded
      ELSE suffixCase_attempt_attempt_S_gone)
    /\ suffixCase_attempt_attempt_S_tombAt'
      := (IF (suffixCase_attempt_attempt_S_opens
          /\ suffixCase_attempt_attempt_S_reserved
            < suffixCase_attempt_attempt_S_capacityNext)
        /\ ~suffixCase_attempt_attempt_S_bare
      THEN suffixCase_attempt_attempt_S_openTombs((IF suffixCase_attempt_attempt_S_end
        > 0
      THEN suffixCase_attempt_attempt_S_end
      ELSE (suffixCase_attempt_attempt_S_last((suffixCase_attempt_attempt_S_suffixes)))[
        "certified"
      ]))
      ELSE suffixCase_attempt_attempt_S_tombAt)
    /\ suffixCase_attempt_attempt_S_lsnHead'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_open' := <<>>
    /\ suffixCase_attempt_attempt_S_capacity'
      := (suffixCase_attempt_attempt_S_capacityNext)
    /\ suffixCase_attempt_attempt_S_start'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_origin'
      := suffixCase_attempt_attempt_S_reserved
    /\ suffixCase_attempt_attempt_S_ring' := "once"
    /\ suffixCase_attempt_attempt_S_seenFloor'
      := (suffixCase_attempt_attempt_S_lower((suffixCase_attempt_attempt_S_floor),
      suffixCase_attempt_attempt_S_reserved))
    /\ suffixCase_attempt_attempt_S_stray' := {}
    /\ suffixCase_attempt_attempt_S_hidden' := {}
    /\ suffixCase_attempt_attempt_S_askedCut' := (-1)
    /\ suffixCase_attempt_attempt_S_askedBase' := {}
    /\ suffixCase_attempt_attempt_S_askedRaises' := FALSE
    /\ suffixCase_attempt_attempt_S_askedLanded' := FALSE
    /\ suffixCase_attempt_attempt_S_reserved'
      := (IF ~suffixCase_attempt_attempt_S_opens
      THEN suffixCase_attempt_attempt_S_reserved
      ELSE IF suffixCase_attempt_attempt_S_reserved
        + suffixCase_attempt_attempt_S_RESERVE
        < suffixCase_attempt_attempt_S_capacityNext
      THEN suffixCase_attempt_attempt_S_reserved
        + suffixCase_attempt_attempt_S_RESERVE
      ELSE suffixCase_attempt_attempt_S_capacityNext)

(*
  @type: (({ id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int }) => Bool);
*)
suffixCase_attempt_attempt_S_evict(suffixCase_attempt_attempt_S_r_3398) ==
  LET (*
    @type: (() => { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_t ==
    [kind |-> "rem",
      key |-> suffixCase_attempt_attempt_S_r_3398["key"],
      unit |-> suffixCase_attempt_attempt_S_r_3398["unit"],
      id |-> 0,
      old |-> suffixCase_attempt_attempt_S_r_3398["id"],
      oldUnit |-> suffixCase_attempt_attempt_S_r_3398["unit"],
      split |-> FALSE]
  IN
  suffixCase_attempt_attempt_S_appending
    /\ Len(suffixCase_attempt_attempt_S_open) = 0
    /\ suffixCase_attempt_attempt_S_r_3398 \in suffixCase_attempt_attempt_S_live
    /\ (IF ~(suffixCase_attempt_attempt_S_fits((suffixCase_attempt_attempt_S_t)))
    THEN suffixCase_attempt_attempt_S_refuse("refusedRange")
    ELSE suffixCase_attempt_attempt_S_stage((suffixCase_attempt_attempt_S_t), "evict")
      /\ suffixCase_attempt_attempt_S_live'
        := (suffixCase_attempt_attempt_S_live
          \ {suffixCase_attempt_attempt_S_r_3398})
      /\ suffixCase_attempt_attempt_S_ever' := suffixCase_attempt_attempt_S_ever
      /\ suffixCase_attempt_attempt_S_nextId'
        := suffixCase_attempt_attempt_S_nextId
      /\ suffixCase_attempt_attempt_S_payload'
        := suffixCase_attempt_attempt_S_payload
      /\ suffixCase_attempt_attempt_S_held'
        := (suffixCase_attempt_attempt_S_held
          \union {suffixCase_attempt_attempt_S_r_3398["unit"]})
      /\ suffixCase_attempt_attempt_S_removedIds'
        := (suffixCase_attempt_attempt_S_removedIds
          \union {suffixCase_attempt_attempt_S_r_3398["id"]})
      /\ suffixCase_attempt_attempt_S_tombAt'
        := suffixCase_attempt_attempt_S_tombAt
      /\ suffixCase_attempt_attempt_S_insAt'
        := suffixCase_attempt_attempt_S_insAt
      /\ suffixCase_attempt_attempt_S_damagedLsns'
        := suffixCase_attempt_attempt_S_damagedLsns
      /\ suffixCase_attempt_attempt_S_sameLate)

(*
  @type: ((Int, Int, Bool) => Bool);
*)
suffixCase_attempt_attempt_S_fill(suffixCase_attempt_attempt_S_k_3308, suffixCase_attempt_attempt_S_u_3308,
suffixCase_attempt_attempt_S_split_3308) ==
  LET (*
    @type: (() => { id: Int, key: Int, kind: Str, old: Int, oldUnit: Int, split: Bool, unit: Int });
  *)
  suffixCase_attempt_attempt_S_r ==
    [kind |-> "ins",
      key |-> suffixCase_attempt_attempt_S_k_3308,
      unit |-> suffixCase_attempt_attempt_S_u_3308,
      id |-> suffixCase_attempt_attempt_S_nextId,
      old |-> 0,
      oldUnit |-> 0,
      split |-> suffixCase_attempt_attempt_S_split_3308]
  IN
  suffixCase_attempt_attempt_S_phase = "serving"
    /\ Len(suffixCase_attempt_attempt_S_open) = 0
    /\ ~(suffixCase_attempt_attempt_S_u_3308
      \in suffixCase_attempt_attempt_S_owned)
    /\ (\A suffixCase_attempt_attempt_S_x_3265 \in suffixCase_attempt_attempt_S_live:
      suffixCase_attempt_attempt_S_x_3265["key"]
        /= suffixCase_attempt_attempt_S_k_3308)
    /\ (IF ~(suffixCase_attempt_attempt_S_fits((suffixCase_attempt_attempt_S_r)))
    THEN suffixCase_attempt_attempt_S_refuse("refusedRange")
    ELSE suffixCase_attempt_attempt_S_stage((suffixCase_attempt_attempt_S_r), "fill")
      /\ suffixCase_attempt_attempt_S_live'
        := (suffixCase_attempt_attempt_S_live
          \union {(suffixCase_attempt_attempt_S_r)})
      /\ suffixCase_attempt_attempt_S_ever'
        := (suffixCase_attempt_attempt_S_ever
          \union {(suffixCase_attempt_attempt_S_r)})
      /\ suffixCase_attempt_attempt_S_nextId'
        := (suffixCase_attempt_attempt_S_nextId + 1)
      /\ suffixCase_attempt_attempt_S_held' := suffixCase_attempt_attempt_S_held
      /\ suffixCase_attempt_attempt_S_sameGhost
      /\ suffixCase_attempt_attempt_S_payload'
        := [
          suffixCase_attempt_attempt_S_payload EXCEPT
            ![suffixCase_attempt_attempt_S_u_3308] =
              (suffixCase_attempt_attempt_S_r)["id"]
        ])

(*
  @type: (() => Bool);
*)
suffixCase_attempt_seal ==
  suffixCase_attempt_filling
    /\ suffixCase_attempt_attempt_S_seal
    /\ suffixCase_attempt_ofSuffix

(*
  @type: (() => Bool);
*)
suffixCase_attempt_blockLands ==
  \E suffixCase_attempt_b \in suffixCase_attempt_attempt_S_pending:
    suffixCase_attempt_idle
      /\ suffixCase_attempt_attempt_S_session = 2
      /\ suffixCase_attempt_attempt_S_land(suffixCase_attempt_b)
      /\ suffixCase_attempt_ofSuffix

(*
  @type: (() => Bool);
*)
suffixCase_attempt_blockDone ==
  \E suffixCase_attempt_b \in suffixCase_attempt_attempt_S_pending:
    suffixCase_attempt_filling
      /\ suffixCase_attempt_attempt_S_complete(suffixCase_attempt_b)
      /\ suffixCase_attempt_ofSuffix

(*
  @type: (() => Bool);
*)
suffixCase_attempt_capture ==
  suffixCase_attempt_filling
    /\ suffixCase_attempt_attempt_S_publish
    /\ suffixCase_attempt_ofSuffix

(*
  @type: (() => Bool);
*)
suffixCase_attempt_extend ==
  suffixCase_attempt_filling
    /\ suffixCase_attempt_attempt_S_extend
    /\ suffixCase_attempt_ofSuffix

(*
  @type: (() => Bool);
*)
suffixCase_attempt_lose ==
  suffixCase_attempt_filling
    /\ suffixCase_attempt_attempt_S_lose
    /\ suffixCase_attempt_forget
    /\ suffixCase_attempt_keepDevice
    /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (() => Bool);
*)
suffixCase_attempt_attempt_S_recover ==
  suffixCase_attempt_attempt_S_replay({}, TRUE, "recover")

(*
  @type: ((Int) => Bool);
*)
suffixCase_attempt_remove(suffixCase_attempt_k_1187) ==
  \E suffixCase_attempt_r \in {
    suffixCase_attempt_x_1121 \in suffixCase_attempt_attempt_S_live:
      suffixCase_attempt_x_1121["key"] = suffixCase_attempt_k_1187
  }:
    suffixCase_attempt_filling
      /\ suffixCase_attempt_attempt_S_evict(suffixCase_attempt_r)
      /\ suffixCase_attempt_attempt_S_fits([kind |-> "rem",
        key |-> suffixCase_attempt_r["key"],
        unit |-> suffixCase_attempt_r["unit"],
        id |-> 0,
        old |-> suffixCase_attempt_r["id"],
        oldUnit |-> suffixCase_attempt_r["unit"],
        split |-> FALSE])
      /\ suffixCase_attempt_waiting'
        := (suffixCase_attempt_waiting
          \union {[unit |-> suffixCase_attempt_r["unit"],
            id |-> suffixCase_attempt_r["id"]]})
      /\ suffixCase_attempt_fill' := suffixCase_attempt_fill
      /\ suffixCase_attempt_second' := suffixCase_attempt_second
      /\ suffixCase_attempt_right' := suffixCase_attempt_right
      /\ suffixCase_attempt_free' := suffixCase_attempt_free
      /\ suffixCase_attempt_poisoned' := suffixCase_attempt_poisoned
      /\ suffixCase_attempt_keepDevice
      /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (() => Bool);
*)
suffixCase_attempt_publish ==
  suffixCase_attempt_filling
    /\ suffixCase_attempt_fill["sent"] = 2
    /\ (\A suffixCase_attempt_c_1045 \in suffixCase_attempt_commands:
      suffixCase_attempt_c_1045["id"] /= suffixCase_attempt_fill["id"])
    /\ ~(suffixCase_attempt_fill["id"] \in suffixCase_attempt_right)
    /\ ~(suffixCase_attempt_fill["failed"])
    /\ suffixCase_attempt_attempt_S_fits([kind |-> "ins",
      key |-> suffixCase_attempt_fill["key"],
      unit |-> suffixCase_attempt_fill["unit"],
      id |-> suffixCase_attempt_fill["id"],
      old |-> 0,
      oldUnit |-> 0,
      split |-> FALSE])
    /\ suffixCase_attempt_attempt_S_fill(suffixCase_attempt_fill["key"], suffixCase_attempt_fill[
      "unit"
    ], FALSE)
    /\ suffixCase_attempt_fill' := suffixCase_attempt_second
    /\ suffixCase_attempt_second' := (suffixCase_attempt_NO_FILL)
    /\ suffixCase_attempt_right' := suffixCase_attempt_right
    /\ suffixCase_attempt_free' := suffixCase_attempt_free
    /\ suffixCase_attempt_waiting' := suffixCase_attempt_waiting
    /\ suffixCase_attempt_poisoned' := suffixCase_attempt_poisoned
    /\ suffixCase_attempt_keepDevice
    /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (() => Bool);
*)
suffixCase_attempt_recover ==
  suffixCase_attempt_attempt_S_session = 2
    /\ suffixCase_attempt_attempt_S_recover
    /\ suffixCase_attempt_forget
    /\ suffixCase_attempt_header' := suffixCase_attempt_header
    /\ suffixCase_attempt_bytes' := suffixCase_attempt_bytes
    /\ suffixCase_attempt_commands' := {}
    /\ suffixCase_attempt_ended' := {}
    /\ suffixCase_attempt_broke' := suffixCase_attempt_broke
    /\ suffixCase_attempt_read' := suffixCase_attempt_read

(*
  @type: (() => Bool);
*)
suffixCase_attempt_step ==
  (\E suffixCase_attempt_k \in suffixCase_attempt_attempt_S_KEYS:
      \E suffixCase_attempt_u \in suffixCase_attempt_attempt_S_UNITS:
        suffixCase_attempt_begin(suffixCase_attempt_k, suffixCase_attempt_u))
    \/ (\E suffixCase_attempt_k \in suffixCase_attempt_attempt_S_KEYS:
      suffixCase_attempt_remove(suffixCase_attempt_k)
        \/ suffixCase_attempt_take(suffixCase_attempt_k))
    \/ (\E suffixCase_attempt_u \in suffixCase_attempt_attempt_S_UNITS:
      suffixCase_attempt_giveBack(suffixCase_attempt_u))
    \/ (\E suffixCase_attempt_c \in suffixCase_attempt_commands:
      suffixCase_attempt_terminal(suffixCase_attempt_c))
    \/ (\E suffixCase_attempt_c \in suffixCase_attempt_commands
      \union suffixCase_attempt_ended:
      suffixCase_attempt_land(suffixCase_attempt_c))
    \/ suffixCase_attempt_sendHeader
    \/ suffixCase_attempt_abort
    \/ suffixCase_attempt_publish
    \/ suffixCase_attempt_seal
    \/ suffixCase_attempt_blockLands
    \/ suffixCase_attempt_blockDone
    \/ suffixCase_attempt_capture
    \/ suffixCase_attempt_extend
    \/ suffixCase_attempt_lose
    \/ suffixCase_attempt_recover
    \/ suffixCase_attempt_answer

(*
  @type: (() => Bool);
*)
q_step == suffixCase_attempt_step

================================================================================
