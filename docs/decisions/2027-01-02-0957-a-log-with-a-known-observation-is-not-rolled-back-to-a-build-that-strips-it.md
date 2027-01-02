# 2027-01-02. A log that holds a known observation is not rolled back to a build that strips it

Two runbooks stated this stop under a condition: "while the observation must be
kept". The condition is gone from both. This file replaces no entry.

**What the stop is for.** The store client's watermark log, in format 3, holds
for each shard record whether the client last saw a checkpoint in it. A build
that reads format 3 and writes format 2 records the log in format 2 at its
open, and format 2 has no place for that observation. A client that opens on a
log with no observation takes its first read of each shard record as given. It
then admits a record that was cleared too early, and a checkpoint that was
dropped and came back. The log was there to refuse both.

**What the two runbooks said.**

- `docs/runbooks/failover/RB-rollback.md`, under "What the code does", in the
  paragraph that opens "A rollback rewinds nothing": "So a log that holds a
  known observation is not rolled back to a build that writes format 2 while
  the observation must be kept: the gate admits that rollback, since step 1
  finds compatible ranges, and the stop is the operator's."
- `docs/runbooks/failover/RB-activation.md`, step 9, in the Action's item on
  the checkpoint presence: "no log that holds a known observation is rolled
  back to a build that writes format 2 while the observation must be kept, a
  rollback the gate admits".

**What they say now.** Each sentence stands without the words "while the
observation must be kept", and no other word of it changes:

- RB-rollback: "So a log that holds a known observation is not rolled back to
  a build that writes format 2: the gate admits that rollback, since step 1
  finds compatible ranges, and the stop is the operator's."
- RB-activation: "no log that holds a known observation is rolled back to a
  build that writes format 2, a rollback the gate admits".

The sentence of RB-rollback behind it stays as it was: the store clients and
the retained artifact run the writer before a composition that drops runs, and
a rollback below the writer is unsupported while a cleared record stands or a
drop is unanswered. It adds the order of the builds ahead of a composition that
drops. It takes nothing back from the stop.

**Reason.** No text said when an observation need not be kept, and no step told
an operator how to find that out. So the condition left the stop to a judgment
that nothing informed. The entry of 2026-12-28 on the watermark log, under
"Failover rollout" in `docs/DECISIONS.md`, stood without the condition: "a log
that holds a known observation is not rolled back to a build that writes format
2, which strips it, though the gate admits that rollback (RB-rollback)". The
runbooks now say what that entry says.

**What an operator gives up.** Once a build that writes format 3 has run on a
host, a rollback to a build that writes format 2 is closed for every log that
holds an observation. The way back is a build that writes format 3.

**No program holds this stop.** The deploy gate compares the format ranges that
two builds declare and reads no watermark log. A build that reads formats 2 to
3 and writes format 2 passes that comparison beside a build that writes format
3, in both directions, so the gate admits the rollback. The open of the build
that writes format 2 refuses nothing and strips the observation. The stop is the
operator's. The word rows of the case
`a_committed_rollback_leaves_a_log_that_holds_a_known_observation_with_a_build_that_keeps_it`
in `crates/kestrike-tools/tests/readiness_words/tables/RB-rollback.json` hold
the two sentences to these words and refuse the condition's words in both
places. They hold the text and stop no rollback.

**The entry of 2026-12-19.** That entry, on format 3 and its two builds, says
of the rollback to the bridge: "the rule that withholds it while an observation
must be kept is the runbook's and comes with the writer". It keeps its words.
It speaks of the time ahead of the writer: the change it records is the bridge,
no build wrote format 3 yet, and it says where the rule would stand once one
did. The rule that came with the writer is the one of 2026-12-28, which holds
no condition.
