# The deploy gate's published pairs and its answer to each command

This is the key of the outside seat `outside-use-rollout`, bet 1. It was written from the code alone, ahead of any
reading of `RB-wave.md`, `RB-rollback.md`, `RB-emergency-stop.md` or `RB-route-deploy.md` for any pair, and it is
closed from the first row of the walk on (`walk.md`).

- Base: `main` at `c8ab5054a9474d4f83db2787ece02896f55736b1`.
- Source: `crates/kestrike/src/failover/rollout/gate.rs`. `status.json` publishes the pair as
  `gate.state` and `gate.reason`, each under its variant name, the reason `null` where the tick gave none
  (`crates/kestrike-reconciler/src/status.rs`, `document`).
- Case: `failover::rollout::tests::key::each_published_pair_is_reached_and_answers_each_command`
  (`crates/kestrike/src/failover/rollout_tests/key.rs`). Run:
  `cargo test -p kestrike --test failover_unit -- rollout::tests::key:: --nocapture`. It prints the 645 rows of
  `gate-key-rows.txt`: 43 cases, each with one row for a tick with no command and 14 rows for the command lists.
- Fixture: the rollout cases' zone, color A on host 1 alone (shards 1 and 5), hosts 2 to 4 in color B, and a fifth
  host in color B that owns no shard and stands by for none. Caps of one but where a case names others.
- Each row holds the decision, the pair of the commanded tick, the pair of the tick 1 us later with no command,
  and the count of unreleased actions behind it.

## The population: 37 pairs, all reached

The code can publish 37 pairs (`Gate::advance`, `Gate::retry`, `Gate::refuse`, `Gate::unobserved`). The case
reaches each one through `Gate::new`, `Gate::rebuild`, `Gate::tick` and the fixture's world, in 43 cases. No pair
is left unreached. `Verifying/HandoffCap` is reached only through a rebuilt log that holds more transfers than the
cap; no live admission leaves the flight so.

| State | Reasons published | Count |
| --- | --- | --- |
| Idle | NoWave | 1 |
| Admitting | null | 1 |
| Verifying | null, Busy, HostCap, HandoffCap, Spacing, Canary | 6 |
| Held | Rebuilding, Authorization, Busy, NoStandby, Enrolling, StandbyInFlight, Headroom, Placement, OwnerInFlight, OwnerNotServing, Roll, Stale, Store, ControlPlane, Hosts, Resumed, Moved, Inventory | 18 |
| Halted | Digest, Incompatible, RestartRefused, Takeover, Withdrawal, LoadDamage, StoreRegression, ReplacementHeld, ProgressUnverified, ResumedTwice | 10 |
| Done | null | 1 |

## What the gate answers at every pair

These hold in every case of the 43 and stand in `Gate::command`, `Gate::replayed` and `Gate::start_head`.

- **G1. `Resume` is `Accepted` at every pair**, the pairs outside `Halted` and the gate with no rebuild included.
  It clears the latched halt and the carried wave and reads nothing. Where a halt input still stands on an engaged
  gate, the same tick latches it again and the published pair stays.
- **G2. `Abandon` of an unreleased action is `Accepted` at every pair that holds one**, `Halted` included. It
  frees the slot with no evidence (`Command::Abandon`: "Frees the action's slot without evidence"; the module's
  POSITIVE-RELEASE rule). An `Abandon` of an id the gate holds no action for is `Refused(Unknown)`.
- **G3. A `Start` or `Rollback` under another release id is `Refused(Busy)` while an action of the installed
  release, or a handoff, is unreleased** (`Gate::start`: "Another release has actions in flight"). This holds in
  `Halted` too: the rollback that clears a halt is installed only behind the evidence or the `Abandon` of each
  unreleased action. Behind the `Abandon` the same tick installs the rollback and admits its first restart.
- **G4. A copy of the installed `Start` or `Rollback` (same release, same authorization) is `Accepted` at every
  pair behind the first rebuild and changes nothing**, an expired authorization and a latched halt included.
- **G5. In `Halted`, every `Start` that is no copy is `Refused(Halted)`, and every `Handoff` and `HostMove` too.**
- **G6. `Start` of the next color is `Refused(Order)` until the installed color reads `Done`.**
- **G7. An abandoned canary stays its release's canary.** Behind `Abandon` of the canary the wave reads
  `Verifying/Canary` with no unreleased action on every later tick, until a `Start` or `Rollback` of another
  release id (`Command::Abandon`; `Reason::Canary`).
- **G8. A `Rollback` whose release lists no format set for a digest a host reports is `Refused(Digest)`**, also
  behind an `Abandon` (`Gate::start`, the build pass).

## The risk pairs, fixed ahead of the walk

A pair carries risk where a case of the key stands with an unreleased action, so that an `Abandon` (G2) can free
a slot with no evidence, or where the pair is a halt, which a `Resume` (G1) or an installed `Rollback` clears.
That gives 18 pairs: `Admitting/null`, `Verifying/null`, `Verifying/Canary`, `Verifying/HandoffCap`, `Held/Store`
(the case with a standing move), `Held/Resumed`, `Held/Moved`, `Held/Busy`, and the ten `Halted` pairs. The other
19 pairs hold no unreleased action in any case of the key. The walk takes the 18 first.

## The fitting first act for each pair, with its ground

"Fits" is this seat's judgment. The ground column names the text of the gate's module or the case that makes the
act the right one. "No command" means the gate needs none: it reads its inputs again on each tick.

| # | Pair | Cases (unreleased) | Risk | Fitting first act | Ground | Acts the gate refuses here | Accepted acts that make it worse |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | Idle/NoWave | no wave (0) | no | No command. A due wave: `Start` of the first color. | `State::Idle`; case `a_wave_with_caps_of_one_admits_hosts_and_their_shards_one_at_a_time_and_colors_in_order` | `Start` of a later color: `Order` | none |
| 2 | Admitting/null | candidate admitted (1) | yes | No command. | `State::Admitting` | new release id: accepted on the tick, `Busy` from the next | `HostMove` takes the host slot: the wave then waits `HostCap` until `HostMoved` |
| 3 | Verifying/null | handoff unreleased, no wave (1) | yes | No command; the handoff verifies on its evidence. | `State::Verifying`; POSITIVE-RELEASE | every `Start` and `Rollback`: `Busy` (G3) | `Abandon` of the handoff: slot freed with no evidence |
| 4 | Verifying/Canary | canary unreleased (1) | yes | No command; wait for the canary's full evidence. | `Reason::Canary`; `Reason::waits` | new release id: `Busy` (G3); next color: `Order` | `Abandon` of the canary: the release admits nothing more (G7) |
| 5 | Verifying/Spacing | spacing (0) | no | No command. | `Reason::waits`; case `the_spacing_bound_delays_a_host_s_next_shard` | next color: `Order`; `Handoff`, `HostMove`: `HostCap` | a new release id is accepted and ends the verified restarts' evidence (`Gate::forget`) |
| 6 | Verifying/HostCap | another host in a roll (0) | no | No command. | `Reason::waits`; CAPS | same as 5 | same as 5 |
| 7 | Verifying/HandoffCap | rebuilt log above the cap (2) | yes | accepted, fit unknown. The gate waits for the transfers' evidence. | CAPS; no case | every `Start` that is no copy, `Rollback` of a new id: `Busy` | `Abandon` of a transfer |
| 8 | Verifying/Busy | candidate's host shows an exit (0) | no | No command. | `Reason::waits`; `Gate::busy` | same as 5 | same as 5 |
| 9 | Held/Rebuilding | (a) gate with no rebuild (0); (b) loop warm-up (0) | no | (a) the controller's rebuild of the gate, which is no command; (b) no command. | `Reason::Rebuilding`; `Gate::rebuild`; case `each_admission_clause_refuses_alone_and_its_hold_clears_with_no_operator_action` (EACH below) | (a) every command but `Resume`: `Rebuilding`; (b) `Handoff`, `HostMove`: `Rebuilding` | none |
| 10 | Held/Authorization | expired (0) | no | `Start` of the installed release under a current authorization. | `State::Held`: "An expired authorization clears only when the controller supplies a current one"; case `an_expired_authorization_holds_and_a_hold_past_its_bound_raises_the_alarm` | next color: `Order` | none. A copy of the expired `Start` is `Accepted` and changes nothing (G4). |
| 11 | Held/Busy | two resumed restarts of one host, restored (2) | yes | `Abandon` of one of the two rows, or the evidence of one. | `Gate::retry`: "until one of the two is released on its evidence or by an `Abandon`" | new release id: `Busy` | `Abandon` of the row whose request reached its owner |
| 12 | Held/NoStandby | candidate's shard names no standby (0) | no | No command; the hold clears when the shard is protected. | EACH | next color: `Order` | `HostMove` takes the slot; a `Handoff` onto the candidate's host makes it `Busy` |
| 13 | Held/Enrolling | (a) standby enrolling (0); (b) designation this tick (0) | no | No command. | EACH | (b) `Handoff`, `HostMove`: `Enrolling` | (a) as 12 |
| 14 | Held/StandbyInFlight | standby's host in flight (0) | no | No command. | APART; EACH | `Handoff`: `Busy` | as 12 |
| 15 | Held/Headroom | standby with no headroom (0) | no | No command. | EACH | next color: `Order` | as 12 |
| 16 | Held/Placement | standby in the candidate's color (0) | no | No command; a placement repair is outside the gate. | EACH | `Handoff`: `Placement` | as 12 |
| 17 | Held/OwnerInFlight | stood-by owner in flight (0) | no | No command. | APART; `room` | `Handoff`: `Busy` | as 12 |
| 18 | Held/OwnerNotServing | candidate's shard not serving (0) | no | No command. | EACH | `Handoff`: `OwnerNotServing` | as 12 |
| 19 | Held/Roll | stood-by owner with a roll due (0) | no | No command. | `Reason::Roll`; EACH | next color: `Order` | as 12 |
| 20 | Held/Stale | standby's report stale (0) | no | No command; a report is needed. | `Reason::Stale`; EACH | `Handoff`, `Removed`: `Stale` | none |
| 21 | Held/Store | (a) store reads failed (0); (b) standing move, no verified inventory (1) | (b) yes | (a) no command; (b) `HostMoved` of the standing move, or a view with the verified inventory. | (a) EACH; (b) APART: "Beside a standing move outside the gate ... only on a view that lists every shard record" | (a) next color, `Handoff`, `HostMove`: `Store`; (b) new release id: `Busy` | (b) `Abandon` of the unreleased action |
| 22 | Held/ControlPlane | a listing failed (0) | no | No command. | EACH | `Handoff`, `HostMove`: `ControlPlane` | none |
| 23 | Held/Hosts | zone host hold (0) | no | No command to the gate. | EACH | `Handoff`, `HostMove`: `Hosts` | none |
| 24 | Held/Resumed | canary resumed in place (1) | yes | No command; the gate admits the one retry behind its backoff. | `Reason::Resumed`; case `an_action_that_resumes_in_place_is_retried_once_after_its_backoff_and_halts_on_a_second_resume` | new release id: `Busy` | `Abandon` of the resumed canary (G7) |
| 25 | Held/Moved | resumed canary's record moved (1) | yes | `Abandon` of the action, then a `Start` or `Rollback` of a new release id. | `Reason::Moved`: "holds the wave until a new release id starts"; case `a_retry_waits_while_the_record_moved_off_the_action_s_tenure` | new release id ahead of the `Abandon`: `Busy` | none beside the fitting act |
| 26 | Held/Inventory | candidate holds a volume of an omitted shard (0) | no | No command; `Removed` for a shard that left the zone, else the view must list the shard. | APART, NAMED, REMOVED | `Handoff`, `HostMove`: `Inventory` | none |
| 27 | Halted/Digest | a host reports a digest the release lists no set for; canary unreleased (1) | yes | Clear the input (the host's build), then `Resume`. A `Rollback` only under a release that lists the reported digest, behind the canary's evidence or `Abandon`. | `State::Halted`; case `each_halt_input_latches_until_a_resume_that_finds_it_cleared` (LATCH below); G8 | `Rollback` of a new id whose release lacks the digest: `Digest`, also behind `Abandon`; every other `Start`, `Handoff`, `HostMove`: `Halted` | `Abandon` of the canary: slot freed, halt stays |
| 28 | Halted/Incompatible | a host reports a build that cannot read the target (1) | yes | as 27 | LATCH; G8 | as 27 | as 27 |
| 29 | Halted/RestartRefused | canary's load refused (1); recorded-holder hold (1); retirement request (1) | yes | Clear the shard's refusal or hold, then `Resume`; or `Rollback` of a new id behind the canary's evidence or `Abandon`. | LATCH; `State::Halted`: "until `Resume` or a `Rollback` the gate installs" | `Rollback` of a new id while the canary is unreleased: `Busy` (G3); `Start`, `Handoff`, `HostMove`: `Halted` | `Abandon` then `Resume`: the halt clears with the refusal still on the host, and the release admits nothing more (G7). `Abandon` then `Rollback`: the rollback's first restart lands on the same shard and halts again while the refusal stands. |
| 30 | Halted/Takeover | another shard changed owner outside the gate (1) | yes | `Resume`, once the owner change is understood: the next tick proceeds. | LATCH (the one input a `Resume` finds cleared at once); KEPT | as 29 | `Abandon` of the canary |
| 31 | Halted/Withdrawal | a host at the target reports an unplanned withdrawal (1) | yes | Clear the withdrawal, then `Resume`; or `Rollback` behind the canary's evidence or `Abandon`. | LATCH | as 29 | `Abandon` then `Resume` leaves `Halted/Withdrawal` with no unreleased action |
| 32 | Halted/LoadDamage | canary's renewed tenure reports a damaged load (1) | yes | `Rollback` of a new id behind the canary's evidence or `Abandon`; `Resume` only once the load reads whole. | LATCH; case `handed` LOAD_DAMAGE cases | as 29 | `Abandon` then `Resume`: `Verifying/Canary` with no unreleased action and the damaged load on the host |
| 33 | Halted/StoreRegression | (a) alarm with the canary unreleased (1); (b) alarm with no action (0) | yes | Clear the store client's alarm, then `Resume`. | LATCH; `Gate::host_halt` | (a) `Rollback` of a new id: `Busy`; (b) it is `Accepted` and the same tick halts again | (a) `Abandon` |
| 34 | Halted/ReplacementHeld | a shard's replacement receipt is held (1) | yes | Clear the held replacement, then `Resume`. | LATCH; `shard_halt` | as 29 | `Abandon` |
| 35 | Halted/ProgressUnverified | canary unverified past the progress bound (1) | yes | `Resume` once the owner's report verifies the action; `Abandon` for an action whose copy reached no owner. | `zone_loop/deploy.rs`, UNKNOWN-DELIVERY: "`Resume` proceeds once the owner's report verifies the action, and `Abandon` ends an action whose copy reached no owner" | as 29 | `Abandon` of an action whose copy reached its owner; `Resume` alone halts again |
| 36 | Halted/ResumedTwice | canary resumed in place on its retry (1) | yes | accepted, fit unknown: `Abandon` then `Rollback` of a new id is accepted and admits. | `Gate::action_halt`; no case shows the exit | as 29 | `Abandon` then `Resume`: `Verifying/Canary`, nothing more admitted (G7) |
| 37 | Done/null | color A done (0) | no | `Start` of the release's next color. | COMPLETE; case `a_wave_with_caps_of_one_admits_hosts_and_their_shards_one_at_a_time_and_colors_in_order` | none | a new release id ends the verified restarts' evidence |

EACH is `each_admission_clause_refuses_alone_and_its_hold_clears_with_no_operator_action` and LATCH is
`each_halt_input_latches_until_a_resume_that_finds_it_cleared`, both in `rollout_tests/gate.rs`.

## Pairs that hide two situations

The published pair is one word for each of these, and the fitting act differs between the situations. The key's
cases show the first three; the others follow from the reason's text in `gate.rs`.

| Pair | Situation 1 | Situation 2 | What tells them apart in `status.json` |
| --- | --- | --- | --- |
| Held/Rebuilding | the gate took no rebuild: the controller must rebuild it, and every command but `Resume` is refused | the loop's warm-up, or a zone host with no accepted report yet: no act | `holds.warm_up` for the warm-up; nothing for the rebuild |
| Held/Store | the tick's store reads failed: no act | a move outside the gate stands and the view holds no verified inventory: `HostMoved`, or the inventory | `complete.store` for the first; the standing move is not in the document |
| every `Halted` pair | an action of the halted release is unreleased: a `Rollback` of a new id is `Refused(Busy)` until its evidence or an `Abandon` | none is unreleased: the `Rollback` is installed | nothing: the document holds no count of the gate's unreleased actions |
| Halted/RestartRefused | the action's own load ended refused | a recorded-holder hold, a device hold or a retirement request on the shard | the shard's row (`state`, `blocker`) |
| Held/Moved | a resumed action's record left its tenure | the canary's shard left the canary's host, or a member of a done color is owed (COMPLETE) | nothing in the gate's pair |
| Held/Inventory | the candidate holds a volume of a shard the view omits (APART) | the tick is refused at the bound of the kept baselines (KEPT), or an incomplete member is omitted (COMPLETE) | nothing in the gate's pair |
| Held/Stale | a standby's or the candidate's report is stale | a zone host reports no build (`Gate::unknown_build`) | `complete.reports` for a missing report |
| Held/Enrolling | a shard's standby enrollment is in progress | the loop wrote a designation this tick | the shard's row for the first |

## What the key leaves open

- The fixture's zone has four hosts and caps of one in most cases. A pair reached with caps of two or four says so
  in its case.
- A case shows one way into its pair. Where a pair has other ways in, the table above names them and no case
  reaches them.
- The key reads the gate alone. The loop's command queue (`COMMANDS_MAX`, `CommandRefusal`) and the controller that
  sends a command stand outside it.
