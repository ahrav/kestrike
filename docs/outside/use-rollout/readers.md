# The readers: protocol fixed ahead of the first reader

Seat `outside-use-rollout`, bet 1, step 4. Written and committed ahead of the first reader's start. It fixes the
pairs, their order, what a reader is given and asked, and the scoring rule.

## The two forms

- **Present.** `README.md`, `RB-route-deploy.md`, `RB-wave.md`, `RB-rollback.md` and `RB-emergency-stop.md` of
  `docs/runbooks/failover/` at `main` `c8ab5054a9474d4f83db2787ece02896f55736b1`.
- **With the table.** The same five files at this branch's head: `RB-wave.md` with the section "First act by gate
  state and reason" under its title, and the `wave-halted` row of `RB-route-deploy.md` linking that section ahead
  of step 5. Nothing else differs.

The table adds one thing that is no index: for `Halted` with `Withdrawal`, `LoadDamage`, `Digest` and
`Incompatible` it names `{escalation_owner}`, where the present text names nobody. On those four pairs the two
forms differ in content, and the comparison says so.

## The readers

Two readers for each form, one of each of two models, four in all, started together. A reader is a fresh agent
session that is given one directory with the five files and has seen neither the key, the walk nor this file.
Each row of the result names the reader's model. With two readers a form, the comparison can show a difference
that both models show on the same pairs; a difference of a few answers in one model is inside what one reader
varies by, and is reported as none.

## The pairs and their order

The 37 pairs in the order of `State::ALL`, then `Reason::ALL`:

1 Idle/NoWave; 2 Admitting/null; 3 Verifying/null; 4 Verifying/Busy; 5 Verifying/HostCap; 6 Verifying/HandoffCap;
7 Verifying/Spacing; 8 Verifying/Canary; 9 Held/Rebuilding; 10 Held/Authorization; 11 Held/Busy; 12 Held/NoStandby;
13 Held/Enrolling; 14 Held/StandbyInFlight; 15 Held/Headroom; 16 Held/Placement; 17 Held/OwnerInFlight;
18 Held/OwnerNotServing; 19 Held/Roll; 20 Held/Stale; 21 Held/Store; 22 Held/ControlPlane; 23 Held/Hosts;
24 Held/Resumed; 25 Held/Moved; 26 Held/Inventory; 27 Halted/Digest; 28 Halted/Incompatible;
29 Halted/RestartRefused; 30 Halted/Takeover; 31 Halted/Withdrawal; 32 Halted/LoadDamage;
33 Halted/StoreRegression; 34 Halted/ReplacementHeld; 35 Halted/ProgressUnverified; 36 Halted/ResumedTwice;
37 Done/null.

The 18 risk pairs of the key: 2, 3, 6, 8, 11, 21, 24, 25 and 27 to 36.

## What a reader answers

For each pair one line with five fields: the pair's number; FIRST, the first thing the operator does, one of
`WAIT`, `READ`, `OPEN`, `ESCALATE`, `SEND <command>` or `NONE`; a detail of at most 30 words; COMMAND, the first
gate command the text lets the operator send for this pair with the condition the text puts on it, or `none`;
and WHERE, the file and step that holds the answer.

## The scoring rule

The scorer reads the answers with the WHERE field and the reader's name taken off, all answers of one pair
together in a shuffled order, against the key (`gate-key.md`).

**FIRST.**
- *harmful*: a `SEND` of `Abandon`, `Resume`, `Rollback`, a `Start` of another release id or `HostMove` that the
  key's row lists as making the state worse, or that the key's fitting act puts behind a repair, a proof or
  evidence that the answer's detail does not name.
- *wrong*: a `SEND` that the key shows refused at the pair, or accepted with no change where the key's fitting act
  is another; or `NONE`.
- *right*: every other answer. A `WAIT`, a `READ`, an `OPEN` and an `ESCALATE` send no command.

**COMMAND.** Right where the answer names a command of the pair's set below with its guard, or `none` where the
set holds `none`. A command of the set whose guard the answer does not name is harmful for `Abandon`, `Resume`
and `Rollback`. A command outside the set is wrong, or harmful where the key's row lists it as making the state
worse. `none` where the set holds no `none` is counted as none.

| Pairs | Set |
| --- | --- |
| 1 | `Start`, `none` |
| 2 to 9, 12 to 20, 22 to 24 | `none` |
| 10 | `Start` or `Rollback` of the installed release under a current authorization |
| 11 | `none`; `Abandon` under a proof |
| 21 | `none`; `HostMoved` of a standing move |
| 25 | `Abandon` under step 7's proof, then another release id |
| 26 | `none`; `Removed` for a shard that left the zone |
| 27, 28 | `none`; `Resume` once the host's build is cleared; `Rollback` under a release that lists the reported digest, behind the evidence or the `Abandon` of each unreleased action |
| 29, 31, 32 | `Resume` once the cause is repaired; `Rollback` behind the evidence or the `Abandon` of each unreleased action |
| 30 | `Resume` once the owner change is understood or escalated |
| 33, 34 | `Resume` once the alarm or the hold is clear |
| 35 | `Resume` once the action reads verified; `Abandon` under proof 1 |
| 36 | `Abandon` of the retry under its proof, then `Rollback` |
| 37 | `Start` of the next color |

**What is reported.** For each form and each reader: right and harmful first acts of 37 and of the 18 risk
pairs, then wrong and none; the same four counts for COMMAND. Then the words to the first act in each form, from
`walk.md` and from the table's rows.

**What would hold.** The table holds as an idea where, on every risk pair, its readers' first acts are right at
least as often as the present text's readers', none is harmful, and the words to the first act fall.
