# 2026-12-31. Step 5 of the activation runbook states a history for each guard of each alarm row that states `again`, and each history names the records the row fires on

Step 5 of `docs/runbooks/failover/RB-activation.md` holds the alarm
evaluator a deployment runs to histories for each row of
`crates/kestrike/src/failover/report/alarms.json` that states `again`.
From this entry on the step keeps three rules.

- Each guard of such a row has a history in which one record reads the
  guard's flag in the state the guard names, and over which an evaluator
  that skips the guard fires on another record than a sound one.
- Each history names the statuses or the reports on which the row fires,
  and the total is no substitute for them.
- A row that states `again`, or a guard of such a row, with no history
  in the step has no credit, and the gate stays closed for it.

Reason: the step said that each guard has a history, and four guards and
one row had none. `moved-unserved` and `no-standby-past-target` state a
guard on `zones.flags.warm-up`, and every status of their histories read
that flag false. `quorum-unreachable` and `standby-silent` state guards on
`zones.flags.reports` and `zones.flags.instances`, and their histories read
only the store flag false. `owner-unstarted`, the one row of the host
report that states `again` 0, stood in no history. An evaluator that
skipped those guards, or that heard `again` 0 on a status row alone,
passed the check. Such an evaluator raises an alarm inside a zone's
warm-up, or raises one twice for one condition, or misses a second host's
ticket.

The histories the step gains:

- for the warm-up flag, three statuses whose count reads 0, 1 and 1 and
  whose flag reads false, true and false: one firing, on the third status.
  An evaluator that skips the guard also fires once, on the second, which
  is why the step names statuses;
- for the reports flag and for the instances flag, counts of 1, 0 and 1
  where the status that counts 0 reads that one flag false: one firing, on
  the first status. This is the form the step already has for the store
  flag and for each flag of `shard-blocked` and `owner-lost-unfenced`;
- for `owner-unstarted`, three reports of one host and one writer boot,
  which is the row's series, whose `unstarted_owners` reads 0, 1 and 2,
  then 0, 1 and 1, then 2, 1 and 2: the count histories of the eight
  status rows of `again` 0.

The evidence for the deployed evaluator lists its firings over each
guard's history and over the histories of `surveys-late`, as the evidence
for a switch does.

Two cases of `crates/kestrike/src/failover/report/alarm_tests/rises.rs`
hold the reference evaluator to the step's histories. One runs each
`positive` status row of `again` 0 over them, takes each of its guards
out in turn and requires a firing on another status; the other runs
`owner-unstarted` over its reports. The word rows of
`crates/kestrike-tools/tests/readiness_words/tables/RB-activation.json`
hold the step's sentences beside those histories, the guards of the four
rows and the list of the catalog's rows that state `again`. So a change
that gives a row `again`, or a guard to a row that states it, fails a
word row until the step, the cases and the rows state its history, in the
same change.

Not taken: histories of 2, 1 and 2 and of 1, 2 and 2 for the reports flag
and the instances flag. The store flag's three histories already tell how
an evaluator holds a guarded status, by a count of zero alone or by every
guarded status; the two new histories only have to show that each further
guard is read at all. Not taken either: a change of the catalog, of a
contract or of the reference evaluator. The rows and the evaluator were
sound, and the step's text was short of them.

This decision replaces no earlier one.
