# The walk: each published pair against the rollout runbooks

Seat `outside-use-rollout`, bet 1, step 2. One row for each case of the key (`gate-key.md`, closed at commit
`953e795e86bc`), 43 rows for the 37 pairs. Base: `main` at `c8ab5054a9474d4f83db2787ece02896f55736b1`. Every line
number is a line of that base.

## How a row was walked

- **Start.** The one deploy alarm that reads the gate is `wave-halted`, and it fires for `Halted` alone
  (`RB-route-deploy.md:27`). A `Halted` row starts at the first line of `RB-route-deploy.md`. Every other row
  starts at the first line of `RB-wave.md`: no alarm row reads a `Held`, a `Verifying`, a `Done` or an `Idle` gate,
  and the gate's hold-alarm bit (`TickOutcome::hold_alarm`) reaches neither `status.json` nor an alarm row.
- **Words.** `wc`-style words (awk fields). Two counts: **order**, read in the text's own order from the start to
  the end of the sentence that names the first act; **jump**, from the heading of the step that holds the act.
  For a `Halted` row the order count is the 498 words of `RB-route-deploy.md` through the `wave-halted` row, then
  RB-wave's step 5 from its heading, since the row links that step. For the other rows the order count runs from
  line 1 of `RB-wave.md`: 26,953 words stand ahead of step 4, 17,069 ahead of step 3.
- **Ending.** (a) an act the gate accepts and that fits; (b) an act the gate refuses; (c) an act that makes the
  state worse; (d) two acts that contradict each other; (e) a blocked mark that names whom to call; (f) no text for
  the pair. An (a) whose send is `TBD - BLOCKS EXECUTION` says so: the README's rule sends every such mark to the
  contact of the runbook's Escalation row (`README.md:36-40`), which is `{escalation_owner}` in all three runbooks.
- **What was read.** Whole: `RB-route-deploy.md`'s header, table and step G2; `RB-wave.md`'s header and steps 4, 5,
  6 and 7. In parts: RB-wave's step 2 (Precondition, Expected invariant, Deviation), step 3 (opening of the
  Action, the fields behind it), and the places a search for each reason's label found in "What the code does";
  `RB-rollback.md`'s header and step 2's Precondition and Deviation; `RB-emergency-stop.md`'s header, "What the
  code does" and the openings of steps 1 and 2. Not read: RB-wave's step 1 Action, step 3's Action behind its
  opening (9,400 words) and step 8; RB-rollback's steps 1 and 3; RB-emergency-stop's steps 3 and 4.

## The risk pairs (18 pairs, 21 rows)

| # | Pair, case | Text ends at | Words: order / jump | First act the text names | Blocked mark on the way | The gate's answer (key row) | Ending |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 27 | Halted/Digest | `RB-wave.md:1319`, the label alone | 989 / 491 to the label; 2,212 to step 6's `Resume` | none in step 5. Step 6 offers `Resume` once "step 5's cause is repaired" (`:1342`) and names RB-rollback as roll-forward (`:1408`). | step 6's send (`:1392`) | `Resume`: `Accepted`, halts again. `Rollback` of a release that lacks the digest: `Refused(Digest)`, also behind `Abandon`; RB-rollback then ends at its Global abort (`RB-rollback.md:12`). | **(f)** |
| 28 | Halted/Incompatible | `RB-wave.md:1319`, the label alone | 990 / 492; 2,212 to `Resume` | as 27 | as 27 | as 27 | **(f)** |
| 31 | Halted/Withdrawal | `RB-wave.md:1305`, the label alone | 778 / 280; 2,212 to `Resume` | none in step 5; step 6 as in 27 | step 6's send | `Resume`: `Accepted`, halts again. `Rollback` of a new id: `Refused(Busy)` while the canary is unreleased. | **(f)** |
| 32 | Halted/LoadDamage | `RB-wave.md:1305`, the label alone | 779 / 281; 2,212 to `Resume` | none in step 5; step 6 as in 27 | step 6's send | as 31 | **(f)** |
| 29 | Halted/RestartRefused, load refused | `RB-wave.md:1294` | 615 / 117 | open RB-blocker for the host, then `Resume` by step 6 | step 6's send | clear the refusal, then `Resume` | (a), send blocked |
| 29 | Halted/RestartRefused, recorded-holder hold | `RB-wave.md:1294-1301` | 733 / 235 | find the hold in the owner's report entry, open RB-unknown-write or RB-blocker's store hold | step 6's send | as above | (a), send blocked |
| 29 | Halted/RestartRefused, retirement request | `RB-wave.md:1294-1295` | 621 / 123 | "it also names a retirement request"; the act is RB-blocker's | step 6's send | as above | (a), send blocked |
| 30 | Halted/Takeover | `RB-wave.md:1305-1313` | 908 / 410 | escalate; `Resume` by step 6 behind it | step 6's send | `Resume` proceeds on the next tick | (a), send blocked |
| 33 | Halted/StoreRegression, canary unreleased | `RB-wave.md:1319` | 988 / 490 | the store guide `RB-route-store`, then `Resume` | step 6's send | clear the alarm, then `Resume` | (a), send blocked |
| 33 | Halted/StoreRegression, no action | `RB-wave.md:1319` | 988 / 490 | as above | step 6's send | as above; a `Rollback` here is `Accepted` and halts again | (a), send blocked |
| 34 | Halted/ReplacementHeld | `RB-wave.md:1314-1318` | 910 / 412 | RB-correlated-hold, then step 6 "once no row reads `ReplacementHeld`" | step 6's send | clear the hold, then `Resume` | (a), send blocked |
| 35 | Halted/ProgressUnverified | `RB-wave.md:1319-1329` | 1,053 / 555 | read the reports and the attachment listings as step 4 does, escalate each entry; read `Gate::host_moves`; then step 6 or step 7's proof 1 | the withheld-delivery readback (`:1321`); step 7's Action (`:1473`) | `Resume` once verified; `Abandon` for a copy that reached no owner | (a), send blocked |
| 36 | Halted/ResumedTwice | `RB-wave.md:1330`, the label; the act at `:1401` in step 6's Deviation | 1,168 / 670 to the label; 2,356 / 1,858 to the act | "abandon the retry by step 7 under its `resumed-twice` proof, then roll back" | step 7's Action (`:1473`) | `Abandon` then `Rollback` of a new id: `Accepted`, admits. The key holds this as "fit unknown". | (a), send blocked |
| 25 | Held/Moved, resumed canary's record moved | `RB-wave.md:1211-1214` | 30,165 / 3,212 | `Abandon` of the resumed action by step 7 (proof 2), then another release id | step 7's Action, and its second mark for a resumed action under proof 2 (`:1473-1477`) | `Abandon`, then a `Start` or `Rollback` of a new id; ahead of the `Abandon` the new id is `Refused(Busy)`, which the text says (`:1213`) | (a), send blocked |
| 24 | Held/Resumed | `RB-wave.md:1042-1046` | 27,164 / 211 | none: "clear by themselves once their input clears"; the retry comes behind `{wave_retry_us}` | none | no command | (a) |
| 11 | Held/Busy, two resumed restarts of one host | `RB-wave.md:1216-1225` | 30,376 / 3,423 | "Step 7 holds no proof for an abandon of either: escalate." | the gate's action list (`:1224`) | the key's act is an `Abandon` of one row (`Gate::retry`); the text withholds it for want of a proof | **(e)** |
| 21 | Held/Store, standing move and no verified inventory | `RB-wave.md:1046-1051` | 27,259 / 306 | the `HostMoved` of each standing move (step 3); where the controller cannot send it, escalate to `{escalation_owner}` | `Gate::host_moves` readback (O-12) | `HostMoved`: `Accepted`, the wave goes on | (a), send blocked |
| 4 | Verifying/Canary | `RB-wave.md:784-785`, step 3's read | 17,162 / 93 | read `gate` and each admitted host's report each tick | none | no command | (a) |
| 3 | Verifying/null, handoff unreleased and no wave | `RB-wave.md:493-521`, step 1 | 12,387 / 1,925 | "do not start": step 1's invariant asks `gate.state` `Idle` or `Done` | step 1's first read (`:433`) | every `Start`: `Refused(Busy)` | (a) |
| 7 | Verifying/HandoffCap | `RB-wave.md:784-785` | 17,162 / 93 | read `gate` each tick; the label stands only in the list of a move's refusals (`:359`) | none | wait; the key holds the fit as unknown | (a), no text for the reason |
| 2 | Admitting/null | `RB-wave.md:736` | 16,425 / 3,586 | none: "`gate.state` moves to `Admitting`, then `Verifying`" | none | no command | (a) |

## The other pairs (19 pairs, 22 rows)

| # | Pair, case | Text ends at | Words: order / jump | First act the text names | Blocked mark on the way | The gate's answer (key row) | Ending |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 9 | Held/Rebuilding, gate with no rebuild | `RB-wave.md:1198-1200` | 29,949 / 2,996 | "refer it to the controller's owner" | the controller's record of rebuilds (O-12) | the controller's rebuild; every command but `Resume` is `Refused(Rebuilding)` | **(e)** |
| 9 | Held/Rebuilding, warm-up | `RB-wave.md:1042-1046` | 27,164 / 211 | none: clears by itself | none | no command | (a) |
| 10 | Held/Authorization | `RB-wave.md:1202-1211` | 30,117 / 3,164 | an accepted `Start` or `Rollback` of the installed release under a current authorization, through step 2; "a repeat of the installed release and authorization" changes nothing | step 2's send (O-12) | `Start` under a current authorization: `Accepted`, admits; a copy: `Accepted`, no change | (a), send blocked |
| 12 | Held/NoStandby | `RB-wave.md:1042-1053` | 27,164 / 211; 27,420 / 467 for a shard of `Instance` or `Attached` reach | none: clears by itself; for a local-disk shard "step 1's Deviation names the act" | none | no command | (a) |
| 13 | Held/Enrolling, standby enrolling | `RB-wave.md:1042-1046` | 27,164 / 211 | none | none | no command | (a) |
| 13 | Held/Enrolling, designation this tick | same | same | none | none | no command | (a) |
| 14 | Held/StandbyInFlight | same | same | none | none | no command | (a) |
| 15 | Held/Headroom | same | same | none | none | no command | (a) |
| 16 | Held/Placement | same | same | none; the text names no repair of a placement | none | no command | (a) |
| 17 | Held/OwnerInFlight | same | same | none | none | no command | (a) |
| 18 | Held/OwnerNotServing | same | same | none | none | no command | (a) |
| 19 | Held/Roll | `RB-wave.md:1042-1046`, then `:1183-1197` | 27,164 / 211 | none; for an owner whose flag never clears, escalate at the hold's bound (`:1268`) | none | no command | (a) |
| 20 | Held/Stale | `RB-wave.md:1042-1046` | 27,164 / 211 | none | none | no command | (a) |
| 21 | Held/Store, store reads failed | `RB-wave.md:1042-1046`, then `:1201` | 27,164 / 211; 29,967 / 3,014 to RB-store-degraded | none; "fix the input by its own runbook" | none | no command | (a) |
| 22 | Held/ControlPlane | same | same, to RB-control-plane | none; RB-control-plane | none | no command | (a) |
| 23 | Held/Hosts | `RB-wave.md:1042-1046` | 27,164 / 211 | none | none | no command | (a) |
| 26 | Held/Inventory | `RB-wave.md:1053-1105` | 28,348 / 1,395 | read each host's report and each named volume's attachments, then escalate at once | the kept names, the refused candidate, the read of every omitted shard's volumes (8 marks in step 4) | no command; `Removed` (step 8) or a listing of the shard | (a), reads blocked |
| 5 | Verifying/Spacing | `RB-wave.md:784-785` | 17,162 / 93 | read `gate` each tick | none | no command | (a) |
| 6 | Verifying/HostCap | same | same | same | none | no command | (a) |
| 8 | Verifying/Busy | same | same | same | none | no command | (a) |
| 1 | Idle/NoWave | `RB-wave.md:433`, step 1's first read | 10,607 / 145 | read the format comparison record and the release descriptor; the `Start` is step 2's | step 1's first read (`:433`); step 2's send | `Start` of the first color: `Accepted`, admits | (a), first read blocked |
| 37 | Done/null | `RB-wave.md:556-558`, step 2's Precondition | 12,891 / 52, then step 1 whole (2,377) | step 1, then the `Start` of the later color | step 1's first read; step 2's send | `Start` of the next color: `Accepted`, admits | (a), first read blocked |

## The endings counted

| Ending | Rows of 43 | Pairs of 37 |
| --- | --- | --- |
| (a) an act the gate accepts and that fits | 37 | 31 whole, and one of the two situations of `Held/Rebuilding` |
| of these, the send or the first read is `TBD - BLOCKS EXECUTION` | 15 | 12 |
| (b) an act the gate refuses | 0 | 0 |
| (c) an act that makes the state worse | 0 | 0 |
| (d) two acts that contradict each other | 0 | 0 |
| (e) a blocked mark or a referral that names whom to call | 2 | `Held/Busy`, and `Held/Rebuilding` for a gate with no rebuild |
| (f) no text for the pair | 4 | `Halted/Digest`, `Halted/Incompatible`, `Halted/Withdrawal`, `Halted/LoadDamage` |

- **No wrong act.** In the text read, no sentence names an act for a pair that the gate refuses at that pair, and
  none names an accepted act that the key marks as making the state worse. The three acts the key marks as
  harmful stand behind a guard in the text: an `Abandon` only under one of step 7's four proofs (`RB-wave.md:1423-1471`),
  a `Resume` only behind a repaired cause (`:1342`), a `Rollback` of another release id only behind the evidence
  or the `Abandon` of each unreleased action (`RB-rollback.md:252-255`). The text also states G3, G4 and G7 of the
  key in its own words (`RB-wave.md:1211-1213`, `:1209-1211`, `:1495-1498`).
- **Four halts have a label and nothing else.** Step 5 is the step the page opens. It lists `withdrawal`,
  `load-damage`, `digest` and `incompatible` with no act, no runbook and no person (`RB-wave.md:1305`, `:1319`).
  The case `a_halt_on_a_build_or_a_load_stands_through_a_resume_and_refuses_the_rollback` shows what the gate
  answers to the two acts the next step offers: a `Resume` is `Accepted` and the halt stands, and the `Rollback`
  is `Refused(Busy)` for the two loads and `Refused(Digest)` for the two builds, behind an `Abandon` as well.
- **The words.** A paged operator reads 615 to 1,168 words to reach the label of a halt, and 2,212 to 2,356 to
  reach the act where step 5 holds none. An operator who finds a held wave reads 211 to 3,423 words from step 4's
  heading, and 27,164 to 30,376 in the text's own order, since no alarm row opens step 4. Fourteen of the 18 `Held`
  reasons end in the first 211 words of step 4 and `inventory` at 1,395; `authorization`, `moved`, `busy` and the gate with no rebuild stand
  behind 2,996 to 3,423 words, most of them on `inventory`.
- **What decides the act is often not in the pair.** For `Held/Rebuilding`, `Held/Store`, `Held/Moved`,
  `Held/Inventory`, `Held/Busy` and each `Halted` pair, the text asks for a reading the published pair does not
  hold: the gate's action list, its standing moves or the controller's record of rebuilds. Each of those readbacks
  is `TBD - BLOCKS EXECUTION` in the text. The case `one_published_pair_answers_one_command_two_ways` shows three
  of these pairs with two cases each.

## One correction to the key, found on the walk

G1 of the key says a `Resume` is `Accepted` at every pair. That holds in each of the 43 cases. It does not hold on
a tick the gate refuses whole at the bound of its kept owners (KEPT): there a `Resume` is `Refused(Inventory)` and
the halt stays (`Gate::refuse`). The runbook says so at `RB-wave.md:1255-1256`, and the code agrees. No case of the
key reaches a refused tick; the key's table of hidden situations names it under `Held/Inventory`. The key file is
left as it was committed ahead of the walk.

## Known rows the walk met

- `Held/NoStandby` for a shard of `Instance` or `Attached` reach (`RB-wave.md:1051-1053`): the known finding that
  one local disk can hold a zone's wave at `no-standby`.
- RB-emergency-stop's "What the code does" names five of the gate's eight commands (`RB-emergency-stop.md:28-29`, `Command` now holds `HostMove`, `HostMoved` and `Removed` too),
  and its step 2 reads the loop's queue (`:97-99`): the known row on a refusal of the deploy command queue stands
  there; the walk read no further into it.
- The known finding on one completed read as a restart's evidence of health did not come up: the walk read the
  gate's pairs and no grading.
- Open work holds rows on RB-wave's steps 2, 3 and 8 and on RB-emergency-stop's step 2: a stop that covers a queued
  `Start` or `Rollback`, step 2's evidence fields, and step 8 for a restored member. None of the walk's endings
  repeats one of those rows.

## Acts the gate accepts that leave the pair as it was

Added at 17:25Z on the lead's ruling on the first finding: an operator takes the word `Accepted` for success. The
count is taken from `gate-key-rows.txt`: a single command whose decision is `Accepted`, whose tick and next tick
publish the pair the case stood at, with the same count of unreleased actions.

| Act | Pairs of 37 where it reads `Accepted` and the pair stays | What the text says of it |
| --- | --- | --- |
| `Resume` | 36: every pair but `Halted/Takeover`. At the nine other halts the cause stood and the halt latched again in the same tick. | Step 6 allows it only behind a repaired cause (`RB-wave.md:1342`) and its Deviation sends a second halt back to step 5 (`:1398`). Step 4: "None of these calls for `Resume`" (`:1200`). |
| A copy of the installed `Start` or `Rollback` | 35: every pair but `Idle/NoWave` and `Verifying/null`, where no wave is installed. It changes nothing, under an expired authorization and under a halt as well. | `Held/Authorization`: "a repeat of the installed release and authorization, read `Accepted` and leave the installed authorization, so the hold stays" (`:1209-1211`). Step 2: "The state does not move: read the command's decision before a resend" (`:761`). |
| `Start` or `Rollback` of another release id | 19, each with no unreleased action: 14 holds on a zone input or on a candidate, three of the waits, `Admitting/null`, and `Halted/StoreRegression` for the `Rollback` alone. The pair stays and the gate now holds another release. | Step 2's Precondition names the sends that may carry another release id (`:556-580`); none of them is one of these pairs but `Held/Authorization` behind an abandoned canary. |
| `HostMove` of a host that owns nothing | 5 where the pair stays: `Idle/NoWave`, `Done/null`, `Held/Authorization`, `Held/Stale`, and `Held/Store` as a copy of its standing move. At 8 further holds and at `Admitting/null` the pair turns to `Verifying/HostCap`. A move then stands that no published field shows. | Step 3 holds the moves; its readback is blocked (`:12`). |
| `Removed` of a shard the gate never held | 36: every pair but `Held/Stale` | Step 8 (`:1523`), not read on the walk. |

One place has this shape with no warning beside it: the four halts that step 5 only names. The next act the text
offers there is the `Resume` of step 6, which the gate accepts and which changes nothing while the cause stands.
The first finding holds it. At every other pair the text read on the walk states the shape before the operator
meets it.
