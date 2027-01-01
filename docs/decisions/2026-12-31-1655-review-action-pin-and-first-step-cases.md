# 2026-12-31. The restored paths were read at one commit of the review action, and nine cases hold the job's first step

This adds to two entries under "Tooling" of
[the decision record](../DECISIONS.md) and changes neither.

The entry of 2026-12-20 that opens "The step `Diff of the reviewed
commits`" says that the prompt names the nine paths of `SENSITIVE_PATHS`
as the action's source lists them at the commit the workflow pins. That
commit is `92108e372b32161ccd627db3f850fe4b36e58a10`. A list read at
another commit can differ, and the case on the restored paths fails when
the pin moves.

The entry of 2026-12-22 that opens "The job `review`" counts four cases
on the step `Exact name of the base branch`, which was true at its date.
Nine cases of `crates/kestrike-tools/tests/review_workflow/` hold the
step now.

Four read the committed step:

- `a_base_branch_whose_name_differs_from_the_default_branchs_in_case_ends_the_first_step`
  runs its body under the fifteen spellings of `main` that hold a
  capital, against `main`, and under `main` against a default branch
  named `Main`.
- `a_base_branch_named_as_the_default_branch_passes_the_first_step` runs
  it under two equal names.
- `the_compare_of_the_base_branchs_name_is_the_jobs_first_step` holds the
  step's place and its keys.
- `the_first_step_reads_both_names_from_its_environment_and_its_body_holds_no_expression`
  holds its `env` whole.

Five run a body of their own through the step's runner, so they show how
the suite starts a step and nothing of the committed body:

- `a_child_process_of_the_first_steps_body_reads_both_names`
- `the_first_and_diff_shells_receive_the_job_step_and_fixture_environment`
- `a_failed_compare_left_of_a_pipeline_passes_and_one_on_its_own_ends_the_first_steps_body`
- `the_first_step_and_fetch_shells_start_with_only_errexit_added`
- `the_first_steps_body_runs_as_a_script_file_of_its_scratch_tree_and_as_no_command_string`

Beside them, `each_run_body_has_the_digest_the_case_holds` holds the
committed body by its digest, as it does the bodies of five other steps.

Reason: a reader of the two entries could take neither the commit of the
list nor the count of the cases from them. No hosted run stands behind
this entry.
