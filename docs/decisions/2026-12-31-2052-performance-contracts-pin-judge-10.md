# 2026-12-31. Both performance contracts pin judge version 10

`campaign-perf/project.toml` and `campaign-perf/nvme/project.toml` state
`version = 10` under `[judge]`, where they stated 9.

Reason: the `campaign` binary that runs the next enrollment of `ebs-hit-path`
judges at version 10 and refuses a contract that names another version. Its
draft stage refused both files with `judge-version` while they stated 9, and
it exits 0 on both at 10.

Two entries of [Decisions](../DECISIONS.md) rest on the source of the
version-9 judge, which is no program of this repository. What was read of
version 10 for each:

- The copies. The entry of 2026-12-15 on `campaign-perf/` says that judge
  version 9 keeps `<contract>/bench/` alone of the contract directory in its
  copies. The source of version 10 was read for that rule, and a judged copy
  keeps the same there. Two cases of
  `campaign-perf/bench/check/src/contract_tests.rs` apply the rule as they
  state it, and neither starts the judge:
  `a_copy_of_judge_10_keeps_each_contract_s_inputs_and_the_check_they_share`
  holds the list of kept paths for both contracts, and
  `the_check_builds_and_reads_its_inputs_in_a_copy_made_as_judge_10_makes_one`
  builds the check in a copy made for `campaign-perf/`.
- The retry budget. The entry of 2026-12-28 on the retry budget of 0 of
  `campaign-perf/` states what `attempts` does behind a task by the source of
  the version-9 judge. Read in the source of version 10, the same holds: with
  a retry budget of 0, an agent command that exits non-zero, leaves no result
  file or runs out of time leaves its row stalled, and the row takes no new
  task unless a person grants that task a lease by name in the run's record.
  `retries = 0` stands in both files, and the case
  `each_retry_budget_is_0_so_a_request_that_a_provider_s_stop_ended_is_not_sent_again`
  of the same file holds the value.

This replaces the version that those two entries name. What each states of
the judge holds for version 10 as read above, and the limits of the entry of
2026-12-28 hold as they stand.
