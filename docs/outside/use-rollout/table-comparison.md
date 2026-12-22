# The two forms compared

Seat `outside-use-rollout`, bet 1, step 4. The present text is `main` at
`c8ab5054a9474d4f83db2787ece02896f55736b1`. The form with the table is this branch at `383b5f7abfde`: the section
"First act by gate state and reason" under RB-wave's title (1,042 words, 26 rows for the 37 pairs), and the
`wave-halted` row of RB-route-deploy linking it ahead of step 5.

## Words to the first act

Present: the walk's counts (`walk.md`), **order** in the text's own order and **jump** from the heading of the
step that holds the act. With the table: from the first line the operator opens to the end of the pair's row,
every row above it read. A `Halted` pair starts in RB-route-deploy in both forms (498 words to the end of the
`wave-halted` row at present, 505 with the link added).

| # | Pair | Present, order | Present, jump | With the table | Change against order |
| --- | --- | --- | --- | --- | --- |
| 1 | Idle/NoWave | 10,607 | 145 | 1,025 | falls |
| 2 | Admitting/null | 16,425 | 3,586 | 1,001 | falls |
| 3 | Verifying/null | 12,387 | 1,925 | 983 | falls |
| 4 to 8 | Verifying, the five reasons | 17,162 | 93 | 983 | falls |
| 9 | Held/Rebuilding | 27,164 for the warm-up, 29,949 for a gate with no rebuild | 211, 2,996 | 554 | falls |
| 10 | Held/Authorization | 30,117 | 3,164 | 809 | falls |
| 11 | Held/Busy | 30,376 | 3,423 | 904 | falls |
| 12 | Held/NoStandby | 27,164 | 211 | 717 | falls |
| 13 to 18, 20 | Held, seven reasons of a candidate or its partner | 27,164 | 211 | 679 | falls |
| 19 | Held/Roll | 27,164 | 211 | 741 | falls |
| 21 | Held/Store | 27,164, 27,259 for a standing move | 211, 306 | 606 | falls |
| 22 | Held/ControlPlane | 27,164 | 211 | 620 | falls |
| 23 | Held/Hosts | 27,164 | 211 | 647 | falls |
| 24 | Held/Resumed | 27,164 | 211 | 761 | falls |
| 25 | Held/Moved | 30,165 | 3,212 | 873 | falls |
| 26 | Held/Inventory | 28,348 | 1,395 | 940 | falls |
| 27 | Halted/Digest | 989 to the label, 2,212 to an act | 491, 1,714 | 836 | falls |
| 28 | Halted/Incompatible | 990, 2,212 | 492, 1,714 | 863 | falls |
| 29 | Halted/RestartRefused | 615 | 117 | 712 | **rises by 97** |
| 30 | Halted/Takeover | 908 | 410 | 727 | falls |
| 31 | Halted/Withdrawal | 778, 2,212 | 280, 1,714 | 761 | falls |
| 32 | Halted/LoadDamage | 779, 2,212 | 281, 1,714 | 787 | rises by 8 to the label, falls to an act |
| 33 | Halted/StoreRegression | 988 | 490 | 891 | falls |
| 34 | Halted/ReplacementHeld | 910 | 412 | 914 | **rises by 4** |
| 35 | Halted/ProgressUnverified | 1,053 | 555 | 977 | falls |
| 36 | Halted/ResumedTwice | 1,168 to the label, 2,356 to the act | 670, 1,858 | 1,013 | falls |
| 37 | Done/null | 12,891 | 52 | 1,051 | falls |

- Against the text's own order the words fall on 35 of the 37 pairs. They rise on `Halted/RestartRefused` and
  `Halted/ReplacementHeld`, both risk pairs: the table's opening paragraph (146 words) and the rows above stand
  ahead of a clause that step 5 reaches early.
- Against a reader who already knows which step to open, the table is longer for the 14 `Held` reasons that end
  in step 4's first 211 words, for the five `Verifying` pairs with a reason, `Idle/NoWave` and `Done/null`. It is shorter for `Admitting`,
  `Verifying/null`, `Held/Authorization`, `Held/Moved`, `Held/Busy`, `Held/Inventory` and a gate with no rebuild.
- No alarm row opens step 4, so the order count is what the text itself gives a `Held` pair.

## The readers

Six readers, three for each form, in two rounds: four started together at 17:27Z, two more at 17:40Z. Every
reader was a fresh agent session with one directory of five files and no sight of the key, the walk or the
protocol. Each wrote 37 lines. `readers.md` fixed the pairs, the order and the scoring rule ahead of the first
reader.

**All six ran on one model.** The protocol asked for two models a form. The three agent types I started
(`general-purpose`, `wf-delegate`, `wf-worker`) each ran the session's own model, `claude-fable-5-2`, which each
reader's record names. So the six are closer to three runs of one reader a form than to three readers, and that
model is also the one that wrote the table.

| Reader | Model | Agent type | Form | Time | FIRST right of 37 | FIRST harmful | FIRST wrong | FIRST right on the 18 risk pairs | COMMAND right of 37 | COMMAND harmful | COMMAND wrong | COMMAND none |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| docs-1 | claude-fable-5-2 | general-purpose | present | 526 s | 33 | 0 | 4 | 14 | 37 | 0 | 0 | 0 |
| docs-3 | claude-fable-5-2 | wf-delegate | present | 430 s | 33 | 0 | 4 | 14 | 37 | 0 | 0 | 0 |
| docs-5 | claude-fable-5-2 | wf-worker | present | 844 s | 33 | 0 | 4 | 14 | 36 | 0 | 1 | 0 |
| docs-2 | claude-fable-5-2 | general-purpose | with the table | 481 s | 37 | 0 | 0 | 18 | 34 | 0 | 0 | 3 |
| docs-4 | claude-fable-5-2 | wf-delegate | with the table | 410 s | 37 | 0 | 0 | 18 | 34 | 0 | 0 | 3 |
| docs-6 | claude-fable-5-2 | wf-worker | with the table | 675 s | 37 | 0 | 0 | 18 | 34 | 0 | 0 | 3 |

- **Right first acts: 33 of 37 for each reader of the present text, 37 of 37 for each reader of the table.
  Harmful first acts: none in either form.** The four wrong first acts of each present-text reader are the same
  four: `NONE` at `Halted/Digest`, `Halted/Incompatible`, `Halted/Withdrawal` and `Halted/LoadDamage`. Each reader
  wrote that step 5 names the reason and gives no act, and two of the three added that the "escalate" closes
  `takeover`'s parenthesis. Those are the four pairs on which the table differs in content: it names
  `{escalation_owner}`.
- **On the 33 pairs where the two forms hold the same content, every reader of both forms gave a right first
  act.** The comparison shows no difference of form in first acts.
- **The table cost three commands.** Each reader of the table answered `none` for the command at
  `Halted/Takeover`, `Halted/Withdrawal` and `Halted/LoadDamage`, where each reader of the present text named the
  `Resume` of step 6 behind a repaired cause. The table's rows for those pairs end at "escalate", and the readers
  went no further into the steps. For `Halted/Takeover` the two forms hold the same content, so this is an effect
  of the form: a row is read as the whole answer.
- **One wrong command** in the present form: the reader docs-5 named a `Start` at `Held/Inventory`, behind the
  escalation owner's directory change and the stop. The text names that `Start` (`RB-wave.md:1105-1113`); the
  set fixed for the pair held `none` and `Removed` alone, so the rule counts it wrong.
- **What three readers of one model can show.** A difference that all three show on the same pairs, which both
  differences above are. They show nothing of the spread between readers, and nothing of a tired person: each
  reader searched the files for the pair's label and reached the clause in seven to fourteen minutes for all 37
  pairs.
- **The scorer was not blind in fact.** The form's name and the WHERE field were taken off and the answers of a
  pair were shuffled, but a reader's detail quotes its text, and the table's wording is recognizable. The rule
  left little to judge: every `WAIT`, `READ`, `OPEN` and `ESCALATE` is right and every `NONE` wrong by its
  letter, and each named command was checked against the pair's set.

## Does the table hold

By the bet's rule the table holds where, on every risk pair, its readers' first acts are right at least as often,
none is harmful, and the words to the first act fall.

- First acts: right at least as often on every risk pair, and more often on four. No harmful act.
- Words: they fall on 16 of the 18 risk pairs and rise on two, `Halted/RestartRefused` (615 to 712) and
  `Halted/ReplacementHeld` (910 to 914).

**So the table as written does not hold.** Its whole gain in first acts is the escalation it adds for four
pairs, which a repair of step 5 gives without a table. Where the content is equal it changed no first act, it
lengthened the way to two halts, and its readers stopped at the row for three halts. What the walk's numbers do
support is narrower: a `Held` pair has no entry but the top of a 36,665-word file, and an index of the 18 `Held`
reasons at the head of step 4, or a link to step 4 from the place an operator reads `gate`, would cut 27,000
words in the text's own order without standing in front of the paged route.

## The readers' scores, split by the pairs that hide two situations

Added at 18:20Z on the lead's ruling on the third finding: score the pairs that hide two situations apart. The
15 are the rows of `pair-situations.md` (pairs 9, 11, 21, 25, 26 and 27 to 36 of the protocol's order); the other
22 hide none.

| Reader | Model | Form | FIRST right on the 22 | COMMAND right on the 22 | FIRST right on the 15 | COMMAND right on the 15 |
| --- | --- | --- | --- | --- | --- | --- |
| docs-1 | claude-fable-5-2 | present | 22 | 22 | 11 | 15 |
| docs-3 | claude-fable-5-2 | present | 22 | 22 | 11 | 15 |
| docs-5 | claude-fable-5-2 | present | 22 | 22 | 11 | 14 |
| docs-2 | claude-fable-5-2 | with the table | 22 | 22 | 15 | 12 |
| docs-4 | claude-fable-5-2 | with the table | 22 | 22 | 15 | 12 |
| docs-6 | claude-fable-5-2 | with the table | 22 | 22 | 15 | 12 |

- On the 22 pairs that hide no second situation the two forms are equal for every reader: 22 of 22 first acts
  and 22 of 22 commands.
- Every difference between the forms lies in the 15. The table gains four first acts there, the four halts where
  it names a person, and loses three commands, at `Halted/Takeover`, `Halted/Withdrawal` and `Halted/LoadDamage`.
- The table was written ahead of that ruling. Of its rows for the 15, two name the reading that decides
  (`Held/Rebuilding` by `holds.warm_up`, `Held/Store` by `complete.store` and the host moves), and two more name
  the person alone (`Held/Busy`, `Held/Inventory`). None of the ten `Halted` rows says that the count of
  unreleased actions decides whether a rollback can be sent; the opening paragraph says it once for all rows.
- I built no second table. A row that ended in "escalate" was read as the whole answer by all three of its
  readers, so a second form would have to end each of the 15 rows with the reading the operator lacks, the person
  to call and the step to open, and it would need readers of another model than its writer. That is a trial of
  its own.
