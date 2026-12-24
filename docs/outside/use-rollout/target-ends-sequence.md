# The sequence and the walk of a transfer's target

Outside seat `outside-use-rollout`, bet 8, part 2. Made on 24 December 2026 between 01:55Z and 03:00Z, behind
the key (`target-ends-key.md`), at `main` `742abf15d6e2`. Each case also ran once at the landing branch's tip
`fb357a77185b`: the results stand under "Both tips".

## 1. The gate's grade of the entries the runs handed over

The case `host::incarnation::tests::standby::target::the_gate_grades_the_entries_these_runs_handed_over_as_the_key_states`
takes the last status of each run of the host's cases, gives its entry the phase and the label as the agent's
seal does, and puts it with the store's own record to the shipped `graded`, for a transfer admitted at `E = 4`.
The observation around it is the gate's test fixture: the target's report, the clock, and for the second
column a standby the fixture enrolls and a served count set to 1, since each run stops at its first entry with
served 0. The six expected pairs were worked by hand ahead of the run and held on the first run.

| The run | The entry as handed over | With a standby enrolled and one read served |
| --- | --- | --- |
| a transfer, then the restart | inconclusive, lineage kept | healthy, lineage kept: the gate releases beside condition 2 |
| a takeover of the target that ended behind its write, then the restart | inconclusive, lineage kept | healthy, lineage kept: the same |
| a restart held at Report #1, then the rerun | inconclusive, lineage kept | healthy, lineage kept |
| a restart held at the arm's preempt, then the rerun | inconclusive, no lineage | healthy, no lineage: the slot is kept |
| a restart held at Report #2, then the rerun | inconclusive, no lineage | healthy, no lineage: the slot is kept |
| a restart held on a lost reply of its bump | unhealthy `restart-refused` | unhealthy `restart-refused` |

So the second row holds by the runs' own entries: the grade of a target behind a transfer and the grade of a
target behind its own unfinished takeover are one grade.

## 2. Four handoffs of the fleet, by round

The case `net::takeover_history_tests::fleet::target_end_tests::a_gated_handoff_to_an_ended_target_pages_the_halt_and_its_outgoing_owner_takes_the_shard_back`
runs four scenarios of the fleet on root 1 and prints each run's gate states, transfer, designations,
takeovers, parks and alarm rows (`target-ends-fleet-rows.tsv`). A round is 100 microseconds, a host seals a
report every 10 rounds and the loop ticks every 2. Rounds below count from the hosts' start: an alarm's receive
time lies 320 rounds above, which the two halts show (160 and 480, 80 and 400). No event of the scripted run
checks that offset, so its alarm rounds rest on the other three runs. The row `owner-stalled`, which every
judged run of the fleet fires on an idle owner, is left out.

| Event | A handoff that goes well | The target's attach ended, through the gate | The same end, scripted with no gate | The target dies |
| --- | --- | --- | --- | --- |
| The gate admits | 20 | 20 | | 20 |
| The owner stops | 49 | 49 | | 49 |
| The loop designates | 62: the former owner as standby | 52: the former owner for the fresh need, its attach live | 22: another host with a live attach | 74: the former owner for the fresh need |
| `owner-attach-ended`, ticket | | 52 | 4 | |
| `need-fresh`, ticket | | does not fire | 4 | |
| `shard-silent`, ticket | 58 | 58 | 28 | 58 |
| `producer-missing`, ticket | | 68 | 28 | |
| `host-silent`, ticket | | | | 60 |
| The loop reads the target's owner entry | 70: `lineage` `completed` | never: the target parks on `Local::Ended` | | never |
| Who takes the shard over | nobody | the former owner | the designated host | the former owner |
| The gate's last state | 80: idle, released | 160: halted `takeover` | | 80: halted `takeover` |
| `wave-halted`, page | | 160 | | 80 |

Three readings:

- **A handoff that goes well tickets once.** `shard-silent` fires 9 rounds behind the owner's stop. The loop
  reads the target's owner entry 21 rounds behind the stop, which is 2.1 report periods at the fleet's scale.
- **Through the gate, the ended target's history has one page, and it fires at the takeover that ends the
  outage.**
  The parked target is silent for the restart grace, which the scenario scales to 100 rounds and which is 60
  seconds in the shipped constant. Three tickets fire in the first 19 rounds. The page comes at round 160, with
  the former owner's takeover, 111 rounds behind the owner's stop.
- **The fresh-need row fires in the scripted form and not through the gate.** There the loop designates the
  former owner within two statuses, and the row counts three.

## 3. The walk

`RB-handoff.md` at the base: step 4, read whole at 05:50Z on 23 December, and the section "A transfer to an
ended target", read whole at 07:14Z. No act of either is refused by the code or makes a state worse, in what I
read: both are reads and waits. The rows are sentences.

| Sentence | Rows of the key | Ground | Verdict |
| --- | --- | --- | --- |
| Step 4, Action: the target's entry reads `completed`, `serving`, served above 0, at the record's tenure | S1 | the gate's case and the runs' entries | holds |
| "At `E + 2` a completed transfer's target reads `lineage`" | R9, S1 | three runs | holds |
| The kind "leaves open which write moved the record" | T3 | a run: 0 differing fields, one grade | holds, and no other field of the target closes it |
| "Above `E + 2` the entry reports ... `restart` after a completed transfer, or `lineage` where the target's lineage arm held after its bump and its rerun took the arm again" | R5 | two runs | holds in part: behind a hold at Report #2 the rerun takes the plain arm and reads `restart` at `E + 3`, with no completed recovery below it |
| "the target's first completed lineage recovery stands at `E + 3` or above" | R5 | the same runs | the same: that first completed recovery can read `restart` |
| "A Register, a preempt or a Report #2 of the arm that did not complete pages `hold-recorded-holder`" | R5 | two runs: the held restart's cell holds nothing | does not hold today; it is known work, with a repair written as a ticket |
| "A bump of unknown outcome pages `unknown-recovery-write` under check `bump`" | R4 | a run: the held entry is handed over | holds for the entry; bet 6 counted the page |
| The four readings that halt | T1, T6, R4, B2, B3, S4 to S6 | the gate's case, one row by a run's entry | holds |
| "A target that completes no read ... keeps `entries.served` at 0: the action then stays unreleased" | S2 | the gate's case and the runs' entries, which read served 0 | holds |
| Deviation: "the target refuses `Local::Ended`: see a transfer to an ended target" | R2 | the fleet's run | the section it sends to, below |
| The section: "The zone counts `need-fresh` and `owner-attach-ended` fire for the shard" | R2 | the fleet's run and its stated set | through the gate `need-fresh` does not fire while a host with a live attach is designated at once |
| The section: "a third host, attached fresh to the retained volume, recovers it by takeover" | R2 | the fleet's run | known work, with a reviewed wording in a ticket: the former owner takes it where designated |
| The section, whole | R2 | the fleet's run | it has no word of the gate: the halt `takeover`, its page and the kept slot stand in step 3's and step 4's Deviations and in no sentence a reader of this section meets |

Two more readings of the walk:

- **The words.** The runbook is 13,042 words at the base. Step 4's Deviation, which names the ended target,
  lies 1,834 words into the step and 10,645 from the top. The section is 155 words.
- **The road behind the halt.** The halt `takeover` keeps the transfer's slot. `RB-wave.md` step 7 releases it
  by an approved `Abandon`, and step 4 says that none of that step's proofs holds while the former owner's host
  is live. In this history that host is live and owns the shard again. By reading, as in bet 7: I ran no
  `Abandon` here.

## 4. Rows for the lead's table

None reaches the weight high, so none has a file of its own. Each row names its case. Row 1 has a case that
fails at both tips: it asks the gate for two grades where it gives one. The other cases pass: each holds what
the code does today, with the sentence or the wanted reading beside it. The two rows on a text have no case
that a repair turns, since the repair is a sentence: the tools crate's word rows are that kind of case, and I
build no test target of that crate.

| Row | What stands | Its case | Weight and harm | Known work and motion |
| --- | --- | --- | --- | --- |
| 1 | On the target's side nothing tells a handoff from the target's own unfinished takeover: 0 fields of the serving entry differ, and the gate gives the two one grade | fails at both tips: `host::incarnation::tests::standby::target::the_gate_grades_a_target_behind_its_own_unfinished_takeover_apart_from_one_behind_a_transfer`. The two cases of section 1 and of "The lead's question" in the key pass and hold the equal entries and grades | medium: beside the former owner's reported exit the gate releases, as a verified handoff, an action whose transfer write did not commit, so a wave or a drain goes on behind a takeover that a nomination started | a row for the ruled repair that gives an ended process's exit a field of its own. On the target's side that field would carry `Rerun(RoleChanged)` against `Rerun(Takeover)`, which `Ended::from` folds into one label today |
| 2 | The section "A transfer to an ended target" names `need-fresh` for a history in which, through the gate, the row does not fire, and has no word of the gate's halt `takeover`, its page or the kept slot | the fleet's case of section 2 | low: a person sent there by step 4's Deviation waits for a ticket that does not come and reads no word of the page that does. The page's own route still opens the halt's step | the taker's sentence of the same section is known work with a reviewed wording. Three open pull requests change the runbook, none this section |
| 3 | Step 4 names two readings above `E + 2`. A third exists: `restart` at `E + 3` as the target's first completed recovery, behind a hold at Report #2 | the held case of the host's side, its third row | low: a reader takes a recovery to have completed at `E + 2` and looks for a tick that missed it | one open pull request changes other lines of step 4 |
| 4 | Step 4 says that a failed Register, preempt or Report #2 of the arm pages `hold-recorded-holder`. The held restart hands its agent no entry, in two runs | the held case of the host's side, its second and third rows | none of its own: known work, with the repair written as a ticket | the same |
| 5 | Six situations of the target read alike at the gate, `verifying` with no reason, one of them a shard that no host serves, until `progress-unverified` at the progress bound | the gate's case, its first six rows | none of its own: the kind of the published gate's readings, which is known work | |
| 6 | A handoff that goes well puts tickets into the queue: `shard-silent` at the base, and `producer-missing` beside it at the landing branch's tip | the fleet's case, its run `planned` | for the next bet, which counts what a wave puts into the queue | |

## Both tips

| Case | At `742abf15d6e2` | At `fb357a77185b` |
| --- | --- | --- |
| `failover::rollout::tests::target_ends::` (1 case, 21 rows) | passes | passes, the same 21 rows |
| `host::incarnation::tests::standby::target::` (4 cases that hold today's readings) | pass | pass, the same grades and 0 differing fields |
| the same module's case of row 1, which asks for two grades | fails: both grades read healthy with the lineage reading kept | fails the same way |
| `net::takeover_history_tests::fleet::target_end_tests::` (1 case) | passes | passes. Two lines of the run `planned` differ: the loop first reads the target's owner entry at round 80, where the base reads 70, and `producer-missing` fires at round 68 |

At the landing branch's tip the cases ran in a second worktree with my three case files copied in and nothing
committed there.
