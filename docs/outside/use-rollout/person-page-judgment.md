# The person's page, judged: classes, three forms, the check and what it costs to keep

Seat `outside-use-rollout`, bet 5. Base: `main` at `d879575b15ad3e1dba1a1e447a2fa30cfe5d8bd5`. The page is
`person-page.md` beside this file. Its first form is commit `aa5d65f819cd` and its second `737617d4fc`. The
third form is the page at this branch's head: the second with two additions made behind its judgment.

## What was classed

Each Action field of RB-wave, RB-rollback and RB-emergency-stop was cut out by a script and split into
sentences (a sentence ends at ". " ahead of an upper-case letter or a code span): 673 sentences, 29,464 words.
The other fields of each step were split the same way: 229 sentences and 7,309 words in RB-wave, 102 and
3,552 in RB-rollback, 62 and 1,415 in RB-emergency-stop. Each Action sentence has one primary class, and each
reader's sentence one ground. In the other fields each reader's sentence is listed with its ground and the
rest stand unclassed. `runbook-sentence-classes.tsv` holds every row. Step 3 of RB-wave keeps the classes of
the earlier walk of that step.

- `P` an act of the runbook's reader. `R` a rule for the controller. `G` what the gate, the loop, a host or a
  shipped program does. `X` a reference or a convention of the text.
- Grounds of a `P` sentence, the one that ships last: `s` `status.json`, the hosts' reports, an alarm record;
  `k` a program of the tree; `o` a read outside the tree under a named role; `h` an act between people; `q` a
  gate reading that `status.json` does not print today; `b` a record or a program the text marks blocked; `c`
  the controller.

| Actions of | Sentences, words | `P` | `R` | `G` | `X` |
| --- | --- | --- | --- | --- | --- |
| RB-wave, 8 steps | 417, 18,263 | 142, 6,620 (36 %) | 101, 4,918 | 132, 5,614 | 42, 1,111 |
| RB-rollback, 3 steps | 215, 9,564 | 87, 3,908 (41 %) | 71, 3,694 | 35, 1,415 | 22, 547 |
| RB-emergency-stop, 4 steps | 41, 1,637 | 25, 1,072 (65 %) | 1, 43 | 14, 485 | 1, 37 |

| `P` words of the Actions by ground | `s` | `k` | `o` | `h` | today: `s` `k` `o` `h` | `q` | `b` | `c` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| RB-wave | 531 | 155 | 453 | 775 | 1,914 in 47 sentences | 245 | 1,766 | 2,695 |
| RB-rollback | 0 | 149 | 134 | 289 | 572 in 19 sentences | 0 | 1,245 | 2,091 |
| RB-emergency-stop | 42 | 0 | 0 | 68 | 110 in 5 sentences | 477 | 119 | 366 |

With the other fields, the reader's sentences over each runbook's steps whole:

| Steps of | Sentences, words | `P` outside Evidence | today: `s` `k` `o` `h` | `q` | `b` | `c` | Evidence |
| --- | --- | --- | --- | --- | --- | --- | --- |
| RB-wave | 646, 25,572 | 243, 9,467 | 2,504 | 262 | 1,920 | 4,781 | 31, 1,665 |
| RB-rollback | 317, 13,116 | 130, 5,432 | 828 | 0 | 1,593 | 3,011 | 12, 748 |
| RB-emergency-stop | 103, 3,052 | 56, 1,845 | 353 | 625 | 145 | 722 | 4, 121 |

A ground says what the act itself reads or uses. It does not say that the act's situation can arise: the
tree ships no controller, so no wave is installed today.

## The classes, tested

60 of the 500 newly classed sentences were drawn by an arithmetic rule, fixed while 150 of them were still
unclassed (index
`int(k * 500 / 60) + 4`). A fresh session of the same model classed them from the class definitions alone.

- The primary class agrees on 45 of 60. 13 of the 15 that differ are sentences the first pass classed `X`
  (6), `R` (4) or `G` (3) and the second classed `P`. So `P` runs into each other class, and the first pass
  draws it narrower: sentences that say when an act applies or what counts for it.
- In the sample the first pass has `P` at 1,005 of 2,383 words and the second at 1,325. With that spread the
  reader's share of RB-wave's Actions lies between 6,620 words and about 8,700, if the sample's ratio holds there.
- Of the 26 sentences both passes class `P`, the ground agrees on 14. All 7 that the first pass rests on `h`
  the second rests on `c`: "send no `Resume` and escalate" is an act between people in one reading and an act
  at the controller in the other. So the words a person can act on today in RB-wave's Actions lie between
  1,139 (`s`, `k`, `o`) and 1,914 (with `h`).

## The first form: every act restated

4,395 words. It cites each of the 274 `P` sentences of RB-wave's steps and no other sentence, by a script.
Judged against the 43 rows of the earlier walk of the 37 published pairs, by a rule fixed ahead of its first
line: on each of the 18 risk pairs the first act, each further act and mark, and the three guards must be the
text's, with no act the text does not give.

It does not hold. On 6 of the 18 risk pairs an act is lost or changed.

| Cause | Pairs | What happened |
| --- | --- | --- |
| A class swallowed an act | `Halted` with `digest`, `incompatible`, `withdrawal`, `load-damage` | Step 6's field "Rollback or roll-forward" holds one link, to RB-rollback. It was classed a reference, so a page built from the reader's sentences left it out |
| A restatement regrouped or widened a sentence | `Halted` with `restart-refused`, two of its three cases | Step 5 holds its ten reasons in five sentences of up to 235 words. The line for the first reason joined two clauses and put RB-unknown-write on a retirement request, and it gave the store hold's entry by one of its three field values |
| An act filed under its step's state | `Verifying` with a handoff and no wave | "Do not start" is step 1's, so it stood under `Idle` or `Done`, and the index sent `Verifying` to the section that says to read `gate` each tick |

The 19 other pairs read "same" on the first act. The line for `Held` with `authorization` left out one
alternative of its sentence and one warning that stands in a sentence classed `G`. No guard was lost.

## The second and third forms: RB-wave's own words between quotes

The counts of this section are the third form's. The second form, as first committed, had 6,251 words, 256
quoted spans and 281 cited sentences.

6,387 words. 259 spans between double quotes, 4,360 words, are cut word for word from the sentence whose id
stands on the same line, and the words outside the quotes join them. It cites 283 sentences: the 274 and nine
that the first classing left out (step 6's roll-forward, four sentences of step 6 that say when its checks and
its stop apply, one of step 6's Deviation, step 4's warning on a repeated `Start`, and the two sentences of steps 1
and 2 that send a stop of step 1 under an installed wave to step 2's end). The index sends a due
`Start` to the section that holds step 1's invariant from any state. Where the text has no act, the page says so:
at the four halts that step 5 only names, and at `progress-unverified` for an action that neither reads verified
nor fits a proof, as a copy that its owner refused.

Judged by the same rule, by the same judge, behind the first form's faults:

| Rows | (i) first act | (ii) further acts and marks | (iii) guards | (iv) act the text does not give |
| --- | --- | --- | --- | --- |
| The 21 rows of the 18 risk pairs | same on 21 | held on 21: the roll-forward of step 6 stands in the resume, the mark on the withheld delivery's readback is printed, "do not start" is reached from `Verifying` | held: an abandon only under a proof, a resume only behind a repaired cause, another release id only behind the evidence or the abandon of each unreleased action | none: each act is quoted |
| The 22 rows of the 19 other pairs | same on 22 | `Held` with `authorization` carries its whole sentence and the warning | - | none |

By the rule it holds. The pass is weaker than a first pass would be: the form was written against faults
that the judge had just listed, and no reader other than its author read it.

Words from the page's first line to the end of the first act (order), and from the section's heading (jump),
against the same two counts of the walk over the runbooks:

| Pair | Second form, order / jump | Runbooks, order / jump |
| --- | --- | --- |
| `Halted/RestartRefused` | 434 / 50 | 615 / 117 |
| `Halted/Withdrawal`, `Halted/LoadDamage`, to "no act" | 551 / 167, 578 / 194 | 778 / 280, 779 / 281 |
| `Halted/Takeover` | 595 / 211 | 908 / 410 |
| `Halted/ReplacementHeld` | 620 / 236 | 910 / 412 |
| `Halted/StoreRegression` | 685 / 301 | 988 / 490 |
| `Halted/Digest`, `Halted/Incompatible`, to "no act" | 702 / 318, 729 / 345 | 989 / 491, 990 / 492 |
| `Halted/ProgressUnverified` | 774 / 390 | 1,053 / 555 |
| `Halted/ResumedTwice` | 912 / 528 | 2,356 / 1,858 |
| the four halts with no act, to step 6's roll-forward | 1,085 / 701 | 2,212 to step 6's `Resume` |
| `Held/Resumed` and eight more holds that clear by themselves | 1,643 / 96 | 27,164 / 211 |
| `Held/Store` beside a standing move | 1,802 / 255 | 27,259 / 306 |
| `Held/Rebuilding` for a gate with no rebuild | 1,881 / 334 | 29,949 / 2,996 |
| `Held/Authorization` | 1,923 / 376 | 30,117 / 3,164 |
| `Held/Moved` for a resumed action | 2,104 / 557 | 30,165 / 3,212 |
| `Held/Busy` with two resumed restarts | 2,198 / 651 | 30,376 / 3,423 |
| `Held/Inventory` | 2,294 / 747 | 28,348 / 1,395 |
| `Verifying/Canary` and the `Verifying` waits | 2,891 / 34 | 17,162 / 93 |
| `Verifying` with a `Start` due, to "do not start" | 3,026 | 12,387 / 1,925 |
| `Idle/NoWave`, `Done/null` | 3,106 / 152 | 10,607 / 145 and 12,891 / 52 |

The words fall on every risk pair in both counts. They rise on the jump of the two pairs ahead of a `Start`:
152 against 145 for `Idle/NoWave`, and against 52 for `Done/null`, where the walk counted to step 2's
Precondition and the page counts to step 1's first read.

## The check, and what it catches

Two comparisons, in shell and awk, over RB-wave cut into sentences again:

1. Every quoted span of a line stands, word for word, in a sentence that the line cites.
2. Every kept sentence of `person-page-sentences.tsv` equals the sentence the runbook holds under that id now.

Seven changes were planted, six in a copy of RB-wave and one in a copy of the page:

| Planted change | Comparison 1 | Comparison 2 |
| --- | --- | --- |
| step 5 gives `takeover` "wait" in place of "escalate" | reports it | reports it |
| step 6 lets the `Resume` go out with a `Start` | reports it | reports it |
| one sentence added at the head of step 4's Action | 30 faults | 41 faults: every later id of the step moved |
| a clause changed outside every quoted span, inside a cited sentence | silent | reports it |
| step 5 gives `withdrawal` an act, where the page says the text has none | silent | reports it |
| an act written into a sentence of step 4 that the page does not cite | silent | silent |
| the page changes a quoted act | reports it | - |

The sixth row is what the check leaves: 363 of the 646 sentences are not cited, and an act that a later
change writes into one of them reaches the page only if somebody classes that sentence again.

## What it costs to keep the page true

The 283 cited sentences were compared with RB-wave at each of the 13 earlier landings on `main` that changed
the file, back to 11 December 2026.

| RB-wave as of | Sentences in its steps | Of the 283, text not found | Of the 283 ids, another sentence |
| --- | --- | --- | --- |
| 20 December, one landing back | 645 | 1 | 5 |
| 17 December, two back | 598 | 5 | 18 |
| 16 December, four back | 563 | 12 | 68 |
| 16 December, five back | 497 | 45 | 97 |
| 14 December, ten back | 400 | 87 | 132 |
| 11 December, thirteen back | 325 | 112 | 152 |

In eleven days 112 of the 283 sentences changed or are new, and 152 of the ids came to name another
sentence, since the ids count sentences by position. A page kept beside the runbook would have been stale
at 12 of those 13 landings, and the second comparison would have stopped each of the 12 until a person read the
changed lines again. An id by position turns one inserted sentence into dozens of reports.

## The third form by the key, and what a check would have to compare

Two additions stand between the second form and the third. Both were made behind the second form's
judgment, and the walk's 43 rows asked for neither in so many words:

- the rule that a stop of step 1 under an installed wave is step 2's end, which two sentences classed `X`
  hold (commit `f573857245`). The walk has no row for a check that fails at `Done` ahead of a later color;
- the line that says the text has no act for a halting action that neither reads verified nor fits a
  proof (commit `ce992cea97`). The second form gave that pair the acts the text gives it, and the walk's
  correction for a refused copy is the ground for saying that none of them ends the halt.

Read against the 43 rows again, the third form holds as the second did: the first act is the same on 43
rows, each further act and mark stands on the 21 risk rows, the three guards stand, and every act is quoted.

`person-page-key-rows.tsv` puts that reading into a form a script can repeat. For each row of the walk it
names the sentences that carry the row's first act, its marks and its guards, and the section or the table
row of the page in which they must be cited. It holds 48 rows: the 43, the three guards, the walk's own
correction on a refused tick, and one row that the walk never held, the rule of step 1 under an installed
wave.

| Form | Rows with every sentence in place | Rows that lack one |
| --- | --- | --- |
| first | 40 of 48 | the four halts with no act (the roll-forward), `Verifying` with a `Start` due, `Held/Authorization` (the warning), `Halted/ProgressUnverified` (the end for an action that fits no proof), the rule of step 1 |
| second, as first committed | 46 of 48 | `Halted/ProgressUnverified`, the rule of step 1 |
| third | 48 of 48 | none |

The script sees where a sentence is cited and not what the line says of it, so it is blind to the first
form's two restatement faults. The comparison of quoted spans is what sees those.

So a check that keeps the third form holding by the key compares three things, and a fourth to see past
the key:

| Comparison | Between | Planted change it reports | What it is blind to |
| --- | --- | --- | --- |
| 1. words | each quoted span and a sentence cited on its line | the runbook or the page changes a quoted act | a change outside the quotes |
| 2. kept sentences | each cited sentence as kept and as RB-wave holds it now | any change of a cited sentence, an act added to a halt that the page says has none included | the 363 sentences that the page does not cite |
| 3. the key | each row of `person-page-key-rows.tsv` and the ids cited in its section or table row | the page loses step 6's roll-forward (4 rows), or its pointer from `Verifying` to step 1's invariant (1 row) | a rule that no row of the key holds, as the rule of step 1 was |
| 4. every sentence | each of the 646 sentences of the steps as kept, with its class, and as RB-wave holds it now | an act written into an uncited sentence | nothing of the text; it asks a person to class each changed sentence |

The fourth is the dear one. Of the 646 sentences that RB-wave's steps hold now, 347 were not in the file
thirteen landings back, eleven days ago, against 112 of the 283 cited ones.

## Limits

- One model classed, wrote, judged and checked. The second classing is a second session of the same model.
- The judgment's key is the earlier walk's reading of the runbooks. A fault of that walk passes through.
- No sentence classed `G` or `R` was put to the code in this work, and the page inherits what they state.
- Seven of the nine sentences added to the second form were found behind the first form's faults, and two on a
  second look at the sentences classed `X`. The 13 of 60
  sentences that the second classing moved into `P` say that more of them stand in the 363 uncited ones.
- The words to a first act are counts of text. Nobody read either form under a page.
