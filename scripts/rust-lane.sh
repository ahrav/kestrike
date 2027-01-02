#!/usr/bin/env bash
# A startup file that BASH_ENV names runs ahead of this script and can define functions and aliases
# that shadow the builtins the lane's cleanup runs. A child Bash can inherit exported functions.
# Assigning POSIXLY_CORRECT turns on posix mode, where the special builtins `unset`, `exit` and `set` run
# ahead of functions with the same names. A leading backslash suppresses alias expansion of a word.
# The lane clears the shadowing functions and every alias there, so each later call of those names runs
# the builtin. A readonly shadowing function ends the lane with status 2. Code such a file ran before
# the script keeps its effects.
# An assignment through a name reference writes the variable that the reference names, so the lane skips
# the assignment when POSIXLY_CORRECT is a name reference.
[[ -R POSIXLY_CORRECT || :$SHELLOPTS: == *:posix:* ]] || { POSIXLY_CORRECT=1; } 2> /dev/null
[[ :$SHELLOPTS: == *:posix:* ]] ||
  POSIX_MODE=${SHELLOPTS[1]:?POSIXLY_CORRECT does not turn posix mode on, so a function can stand in for a builtin the lane runs}
\unset -f unset exit set shopt unalias printf readonly disown && \unalias -a || {
  { \unset -f printf; } 2> /dev/null &&
    \printf 'rust-lane.sh: a function under the name of a builtin the lane runs does not unset\n' >&2 || :
  \exit 2
}
# The job table can hold jobs the startup file started, and `kill` rejects a job specification that matches two
# jobs. `disown -a` clears the startup file's jobs before the lane starts its own, so the stop's job
# specifications match the lane's jobs alone.
disown -a || {
  printf 'rust-lane.sh: `disown -a` fails, so a job the startup file left can match a job specification of the stop\n' >&2 || :
  exit 2
}
# Noninteractive Bash runs the startup file BASH_ENV names, and an interactive `sh` runs the file ENV names.
# Clearing `BASH_ENV` and `ENV` prevents those startup files from restoring variables the lane cleared.
# `unset -n` clears a name reference itself and `unset -v` the variable. The lane exits with status 2
# if either `unset` fails, as it does for a readonly name, or either name keeps a name reference or a
# value, including the empty string.
unset -n BASH_ENV ENV && unset -v BASH_ENV ENV &&
  [[ ! -R BASH_ENV && ! -R ENV && -z ${BASH_ENV+set}${ENV+set} ]] || {
  printf 'rust-lane.sh: BASH_ENV or ENV does not unset, so each shell the lane starts would run the file it names\n' >&2 || :
  exit 2
}
unset -n KESTRIKE_MEASURE_INSTALL_RUN && unset -v KESTRIKE_MEASURE_INSTALL_RUN &&
  [[ ! -R KESTRIKE_MEASURE_INSTALL_RUN && -z ${KESTRIKE_MEASURE_INSTALL_RUN+set} ]] || {
  printf 'rust-lane.sh: KESTRIKE_MEASURE_INSTALL_RUN does not unset, so a build the lane starts would take its install tick\n' >&2 || :
  exit 2
}
# The lane disables POSIX mode because Bash can lose the timeout on `read -t` in POSIX mode.
set +o posix
if shopt -qo posix; then
  printf 'rust-lane.sh: POSIX mode stays on behind `set +o posix`; a timed read of the lane can lose its timeout there\n' >&2
  exit 2
fi
# With job control on, Bash's `wait` for a child returns when the child stops. The lane turns job
# control off, so each `wait` for the tool returns at the tool's exit.
set +m
# The lanes name evidence files by brace expansion and by pathname expansion. `+B` leaves a brace list literal, and
# `-f` or `noglob` in an inherited SHELLOPTS leaves a pathname pattern literal, so the lane turns both expansions on.
set -B +f
shopt -u failglob nocaseglob nocasematch nullglob
# Inherited `xtrace` writes the expanded bearer token to standard error, which `step` redirects into a log under
# `EVIDENCE`.
set +x
# A `GLOBIGNORE` that the startup file set drops matches of the lane's pathname patterns.
# If `GLOBIGNORE` is readonly, `unset` fails and the lane exits with status 2.
unset GLOBIGNORE || {
  printf 'rust-lane.sh: GLOBIGNORE does not unset, so a pathname pattern of the lane would skip the names it matches\n' >&2
  exit 2
}
unset -v GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY || {
  printf 'rust-lane.sh: a variable that names the repository Git reads does not unset, so the lane could record the commit of another than its own\n' >&2
  exit 2
}
set -Eeuo pipefail

: "${EVIDENCE:=$PWD/evidence}"
# Lanes and the processes they start may change directory, so a relative
# EVIDENCE is anchored to the directory the lane started in. The judges' writer
# refuses a path that holds a `..` step, so the leading `..` steps of a relative
# EVIDENCE are folded here against the physical starting directory, which is
# where the kernel takes them, and a run of slashes behind a step goes with it,
# since the run parts two steps as one slash does. `rust-lane.sh` strips each
# trailing `/` and `/.` from `EVIDENCE` and preserves every other component as
# named: an evidence directory that is a link stays a link, and that writer
# refuses it.
case $EVIDENCE in
  /*) ;;
  .. | ../*)
    EVIDENCE_ANCHOR=$(pwd -P)
    while [[ $EVIDENCE == .. || $EVIDENCE == ../* ]]; do
      EVIDENCE_ANCHOR=${EVIDENCE_ANCHOR%/*}
      EVIDENCE=${EVIDENCE#..}
      while [[ $EVIDENCE == /* ]]; do EVIDENCE=${EVIDENCE#/}; done
    done
    EVIDENCE=$EVIDENCE_ANCHOR${EVIDENCE:+/$EVIDENCE}
    : "${EVIDENCE:=/}"
    ;;
  *) EVIDENCE=$PWD/$EVIDENCE ;;
esac
if [ "${1:-}" = tlc ]; then
  if [[ $# != 2 || ( $2 != pr && $2 != scheduled ) ]]; then
    printf 'usage: rust-lane.sh tlc pr|scheduled\n' >&2
    exit 2
  fi
  : "${STABLE:?tlc needs the pinned toolchain}"
  while [[ $EVIDENCE != / && ( $EVIDENCE == */ || $EVIDENCE == */. ) ]]; do
    EVIDENCE=${EVIDENCE%/*}
    : "${EVIDENCE:=/}"
  done
  if [[ $EVIDENCE/ == */../* || -L $EVIDENCE || ( -e $EVIDENCE && ! -d $EVIDENCE ) ]]; then
    printf 'tlc: the evidence path is not a plain directory: %s\n' "$EVIDENCE" >&2
    exit 2
  fi
  old_tlc=("$EVIDENCE"/{results.json,tlc.argv,tlc.exit,tlc.txt,tlctools.txt,identity.txt,identity.json,pins.txt,report.json,receipt.json,credit.json,exit.txt,failure.txt,commit.txt})
  for old in "${old_tlc[@]}"; do
    if [[ -L $old || ( -e $old && ! -f $old ) ]]; then
      printf 'tlc: an old evidence record is not a regular file: %s\n' "$old" >&2
      exit 2
    fi
  done
  if [[ -L $EVIDENCE/tlc || ( -e $EVIDENCE/tlc && ! -d $EVIDENCE/tlc ) ]]; then
    printf 'tlc: the old TLC output is not a directory: %s\n' "$EVIDENCE/tlc" >&2
    exit 2
  fi
  if [[ -d $EVIDENCE/tlc ]] && mountpoint -q -- "$EVIDENCE/tlc"; then
    printf 'tlc: the old TLC output is a mount point: %s\n' "$EVIDENCE/tlc" >&2
    exit 2
  fi
fi
while [[ $EVIDENCE == ?*/ || $EVIDENCE == ?*/. ]]; do EVIDENCE=${EVIDENCE%.}; EVIDENCE=${EVIDENCE%/}; done
SUMMARY_RECORD=(
  workspace:report.json
  long-run:report.json
  campaigns:report.json
  search:report.json
  search-nightly:report.json
  isa-x86-64:report.json
  isa-aarch64:report.json
  loom:report.json
  miri:report.json
  sweep:report.json
  asan:report.json
  qemu:report.json
  fuzz:fuzz.json
  fuzz-smoke:fuzz.json
  rc11:report.json
  verus:report.json
  genmc:report.json
  kani:report.json
  tlc:report.json
  quint:report.json
)
for RECORD in "${SUMMARY_RECORD[@]}" ''; do
  [ "${RECORD%%:*}" != "${1:-}" ] || break
done
RECORD=${RECORD#*:}
# The summary and toolchain steps of a lane's job share the lane's EVIDENCE and its guard against a linked or `..`
# path. The guard runs before the default summary path and `mkdir -p`. `%q` keeps the refusal on one line.
guarded=
case ${1:-} in
  toolchains | herdtools | kani-compare | barriers | tag-compare-x86-64 | tag-compare-aarch64) guarded=$1 ;;
  quint) ;;
  summary)
    case ${2:-} in
      '' | *[!abcdefghijklmnopqrstuvwxyz0123456789-]*) guarded=summary ;;
      *) guarded="summary $2" ;;
    esac
    ;;
  *) [ -z "$RECORD" ] || guarded=$1 ;;
esac
if [[ -n $guarded && ( $EVIDENCE/ == */../* || -L $EVIDENCE ) ]]; then
  printf '%s: the evidence path is a symbolic link or holds a `..` step: %q\n' "$guarded" "$EVIDENCE" >&2
  exit 2
fi
case ${1:-} in
  kani | genmc)
    # Cargo and rustup resolve a relative CARGO_HOME from their working directories. The lane anchors a nonempty
    # relative CARGO_HOME to its physical starting directory so Cargo and rustup resolve the same home in every
    # working directory.
    if [[ -n ${CARGO_HOME:-} && $CARGO_HOME != /* ]]; then
      CARGO_HOME_ANCHOR=$(pwd -P 2> /dev/null && printf .) && [[ $CARGO_HOME_ANCHOR == /*$'\n.' ]] || {
        printf '%s: the starting directory does not resolve, so the relative CARGO_HOME has no anchor: %s\n' "$1" "$CARGO_HOME" >&2
        exit 2
      }
      CARGO_HOME_ANCHOR=${CARGO_HOME_ANCHOR%$'\n.'}
      export CARGO_HOME=${CARGO_HOME_ANCHOR%/}/$CARGO_HOME
    fi
    ;;
esac
# The `kani` and `kani-compare` lanes and their provisioning child `kani-toolchain` enable `noclobber` before the
# script installs the stop handler's trap.
# With `noclobber`, Bash rejects `>` when the destination is a regular file or a symlink to one.
# The `kani`, `kani-compare` and `rc11` lanes own `$EVIDENCE/summary.md` when `GITHUB_STEP_SUMMARY` defaults to
# that path or names it explicitly. `fail` replaces an owned summary; child processes inherit
# `GITHUB_STEP_SUMMARY=/dev/null`.
OWN_SUMMARY=
case ${1:-} in
  kani | kani-compare | kani-toolchain) set -o noclobber ;;
esac
case ${1:-} in
  kani | kani-compare | rc11)
    if [ "${GITHUB_STEP_SUMMARY:-$EVIDENCE/summary.md}" = "$EVIDENCE/summary.md" ]; then
      OWN_SUMMARY=$EVIDENCE/summary.md
      export GITHUB_STEP_SUMMARY=/dev/null
    fi
    ;;
esac
: "${GITHUB_STEP_SUMMARY:=$EVIDENCE/summary.md}"
LANE_BEGUN=$SECONDS
NAMED=()
SUMMARY_AT=.
[[ $GITHUB_STEP_SUMMARY != */* ]] || SUMMARY_AT=${GITHUB_STEP_SUMMARY%/*}
[ "${SUMMARY_AT:-/}" != "$EVIDENCE" ] && [ ! "${SUMMARY_AT:-/}" -ef "$EVIDENCE" ] || NAMED+=("${GITHUB_STEP_SUMMARY##*/}")
case ${1:-} in
  tlc) NAMED+=(tlc) ;;
  tsan) NAMED+=(tsan-run tsan-control) ;;
  qemu) NAMED+=(guest) ;;
  fuzz | fuzz-smoke) NAMED+=(seeds artifacts campaign-control {campaign,record,wire}-{seeds,artifacts}) ;;
esac
# `plants-due` reads Git, the plant store and, through the launcher, Cargo's answer for the crate's test targets.
# It asks the Cargo of the toolchain STABLE names and starts with STABLE unset, where it asks none; every other
# lane needs a STABLE that is not empty, and `tlc` has asked for it above. A call for the usage needs no pin and
# writes nothing.
readonly USAGE="usage: rust-lane.sh toolchains|preflight|workspace|long-run|campaigns|search|search-nightly|isa-x86-64|isa-aarch64|loom MODULE|miri|asan|tsan|litmus|qemu|sweep|herdtools|rc11|verus|genmc PROFILE [CASE...]|kani PROFILE|tlctools|tlc PROFILE|quinttools|quint [0|1|join]|fuzz|fuzz-smoke|quarantine|hardware|fis|barriers|plants [ID...]|plants-due [BASE]|tag-compare-x86-64|tag-compare-aarch64|summary LANE"
case ${1:-} in
  '' | -h | --help) printf '%s\n' "$USAGE" >&2; exit 2 ;;
  plants-due) ;;
  *)
    : "${STABLE:?not set: export the values of the env block of .github/workflows/agent-checks.yml, which holds the pins of the lanes}"
    STABLE_CARGO=(cargo "+$STABLE")
    ;;
esac
REGISTRY_TESTS=4
# The simulation worker's protocol contract case, which the workspace lane runs under cfg(protocol_contract).
CONTRACT_CASE=contract::the_supervisor_parses_every_worker_form
readonly CONTRACT_CASE
# The owner binary's lab cases, which the workspace lane runs in its lab step, under the lab cfg: the cases of
# its lab module and, behind them, the cases of its word `run` and then those of its words `supervise`,
# `status` and `launch`, of the exercise's four words and of `page`. The workspace receipt binds the step's
# lab-test.txt, and `listed_gap` of the tool `verify-receipts` reads this declaration from this file's text for
# the credit, so each case stands unquoted on a line of its own behind two spaces.
LAB_CASES=(
  lab_tests::a_qualification_names_the_instance_and_the_volume_of_its_verified_assignment
  lab_tests::the_host_gate_s_lab_constructor_returns_a_gate_for_a_qualification
  lab_tests::the_standby_gate_s_lab_constructor_returns_a_gate_for_a_qualification
  lab_tests::the_stored_assignment_under_another_key_verifies_to_no_assignment
  lab_tests::the_lab_clock_reads_the_same_trusted_interval_twice
  lab_tests::the_configured_listing_names_the_configuration_s_attachment_for_its_own_volume_alone
  lab_tests::the_lab_client_serves_a_shared_mapping_and_refuses_every_other_ahead_of_the_store_directory
  lab_tests::the_lab_stop_s_flag_reads_set_behind_a_sigterm_and_one_guard_holds_the_signal
  lab_tests::a_lab_build_loads_the_key_store_call_us_up_to_the_file_s_store_deadline
  lab_tests::init_writes_files_the_loaders_accept_and_a_second_init_changes_no_byte
  lab_tests::init_over_a_root_of_two_owners_names_each_owner_s_files_in_its_one_line
  lab_tests::init_signs_for_the_zone_the_metadata_reports_and_publishes_nothing_where_it_cannot_be_read
  lab_tests::init_and_reset_refuse_a_link_under_a_name_they_remove_and_leave_it_as_it_was
  lab_tests::a_bad_configuration_or_command_line_exits_2_ahead_of_the_owner_lock
  lab_tests::init_on_a_host_whose_instance_cannot_be_read_fails_ahead_of_the_owner_lock
  lab_tests::init_on_a_host_whose_instance_or_boot_a_mount_covers_fails_ahead_of_the_owner_lock
  lab_tests::init_under_another_instance_or_a_held_lock_fails_with_status_1_and_writes_nothing
  lab_tests::init_over_a_kept_file_no_start_accepts_fails_with_status_1_and_writes_nothing
  lab_tests::reset_empties_the_volume_s_records_keeps_the_identities_and_refuses_under_a_held_lock
  lab_tests::an_act_word_refuses_every_other_command_line_and_a_configuration_with_status_2
  lab_tests::the_act_words_run_over_the_state_directory_s_store_and_report_its_versions
  lab_tests::an_act_s_report_gives_an_open_outcome_and_a_refused_line_statuses_of_their_own
  lab_tests::the_pair_of_this_build_s_two_digests_states_each_in_its_place_and_form
  lab_tests::the_pair_reads_null_for_an_install_that_gave_no_digest_beside_the_commit_s_digest
  lab_tests::format_set_prints_this_build_s_digest_and_declared_set_and_answers_no_word_behind_it
  run::tests::the_usage_text_and_the_statuses_are_one_table
  run::tests::the_one_command_line_reads_into_its_words_and_every_other_reads_as_none
  run::tests::a_command_line_of_another_form_ends_with_the_usage_and_status_2
  run::tests::the_status_descriptor_s_words_read_behind_the_one_form_alone
  run::tests::a_status_descriptor_that_is_no_status_pipe_s_write_end_ends_the_run_with_status_2
  run::tests::a_run_on_a_host_that_did_not_build_it_ends_with_status_2_ahead_of_the_owner_lock
  run::tests::the_environment_of_the_running_host_names_no_builder
  run::tests::a_refused_configuration_key_file_or_port_ends_with_status_2_ahead_of_the_owner_lock
  run::tests::a_run_behind_its_plan_binds_its_thread_to_one_cpu_it_was_permitted
  run::tests::a_run_holds_its_host_s_available_memory_to_the_plan_s_budgets_ahead_of_its_handoffs
  run::tests::a_file_of_several_owners_is_planned_costed_and_started_through_the_gate_the_lock_the_lift_and_the_table
  run::tests::a_start_of_two_owners_names_each_owner_whose_blocks_outrun_two_passes_over_its_region
  run::tests::a_start_plans_the_pairs_and_the_depth_of_the_kind_its_mappings_file_records
  run::tests::a_run_whose_mappings_record_no_binding_or_another_than_its_plan_s_ends_with_status_1_by_name
  run::tests::a_run_refuses_a_mappings_record_that_other_users_can_write_at_its_plan_and_under_the_owner_lock
  run::tests::a_run_reads_the_mark_of_the_boot_under_the_owner_lock_ahead_of_the_bring_up
  run::tests::a_first_start_of_one_owner_makes_its_two_records_behind_the_admission_and_makes_no_lost_one_again
  run::tests::a_first_start_of_one_owner_that_its_client_would_refuse_makes_no_store
  run::tests::a_run_of_one_owner_leaves_the_files_of_an_earlier_start_whatever_the_mode_of_their_directory
  run::tests::the_process_s_own_run_reads_its_boot_by_the_binder_s_reader_and_removes_no_mark_it_cannot_judge
  run::tests::the_mark_stands_from_ahead_of_a_listed_bring_up_until_a_release_and_refuses_the_boot_s_next_start
  run::tests::a_pin_refused_with_no_device_probed_is_released_and_the_same_boot_starts_again
  run::tests::a_start_leaves_a_device_in_reach_unless_it_ended_ahead_of_the_environment_or_its_stops_are_proven
  run::tests::the_bring_up_s_end_or_its_unwind_is_read_into_a_kept_or_a_released_custody
  run::tests::a_start_takes_an_assignment_that_permits_a_format_and_refuses_one_that_expects_content
  run::tests::the_lab_configuration_s_largest_object_rests_in_one_extent
  run::tests::an_exit_ends_the_run_by_its_label_and_a_park_by_its_own_end
  run::tests::an_incarnation_ends_by_its_exit_by_a_store_cycle_s_end_or_as_a_waiting_role
  run::tests::a_run_reads_its_cycle_as_whole_only_behind_a_returned_client_and_exits_that_did_not_unwind
  run::tests::a_park_ahead_of_every_stop_ends_a_standby_s_wait_and_one_behind_the_stop_waits_its_period
  run::tests::the_turn_clock_goes_on_behind_a_suspend_and_a_failed_clock_steps_on_and_owns_the_stop_it_raised
  run::tests::no_lane_starts_behind_a_client_whose_own_tally_names_an_end_of_the_cycle
  run::tests::the_hook_runs_the_page_ask_ahead_of_its_early_return_and_names_the_driver_s_service_once
  run::tests::the_hook_leaves_the_helper_s_flag_set_until_a_turn_received_the_request
  run::tests::a_run_s_end_returns_behind_the_write_of_each_line_its_handoffs_took
  run::tests::a_line_that_fails_in_its_drain_behind_the_run_s_last_line_is_named_on_standard_error
  run::tests::an_unwritten_line_takes_the_status_of_every_end_but_a_short_start_a_mark_and_a_cycle_s_end
  run::tests::a_line_that_standard_error_alone_refuses_takes_the_unwritten_status_and_is_named
  run::tests::a_run_whose_standard_output_is_an_unread_pipe_ends_on_its_stop_request_with_its_status
  run::tests::a_run_whose_standard_output_is_a_file_at_its_size_limit_ends_with_the_unwritten_status
  run::tests::a_panic_s_place_and_message_are_kept_as_one_line
  run::tests::a_checkpoint_line_that_standard_output_refuses_is_offered_until_it_is_taken_and_once_for_each_version
  run::tests::the_shape_line_states_the_bounds_the_checking_threads_and_each_rate_or_that_it_is_unstated
  run::tests::the_line_of_the_kept_places_names_the_engine_bytes_that_give_each_slot_one_where_a_slot_has_none
  run::tests::the_tenure_s_line_gives_its_last_counts_and_the_greatest_age_that_its_view_reached
  run::tests::each_pass_that_ended_has_one_line_and_an_unpublished_one_says_why
  run::tests::a_kept_process_s_line_and_a_run_s_end_each_name_the_panic_the_process_kept
  run::tests::a_stop_request_inside_the_run_s_end_ends_no_process_and_the_run_returns_its_status
  run::tests::a_lab_word_answered_under_a_file_size_limit_ends_with_its_status_and_not_on_a_signal
  run::tests::a_command_line_that_opens_with_no_lab_word_ends_with_the_lab_build_s_refusal_and_status_2
  run::tests::a_failed_clean_up_keeps_the_end_of_an_incarnation_that_ran_and_ends_a_start_where_none_ran_failed
  run::tests::an_end_with_an_unproven_stop_leaves_its_files_and_the_mark_on_a_listed_host
  run::tests::a_stop_that_is_not_proven_ends_the_process_with_its_files_and_the_mark_on_a_listed_host
  run::tests::no_exit_handler_runs_behind_a_device_that_was_left_and_each_runs_behind_a_proven_end
  run::tests::an_owner_s_contained_panic_leaves_its_neighbour_s_cycle_whole
  run::tests::a_listed_start_that_ends_by_a_kill_leaves_its_files_and_the_mark_where_no_iommu_contains_its_devices
  run::tests::a_run_of_two_owners_relays_each_owner_s_statuses_and_names_a_range_whose_last_status_the_pipe_did_not_take
  run::tests::a_start_says_which_clock_source_it_loaded_directly_ahead_of_the_call_that_builds_its_clocks
  run::tests::both_places_that_read_a_clock_take_it_from_the_one_function_and_the_start_passes_the_configured_word
  run::tests::both_clocks_of_an_owner_follow_its_configuration_s_word
  run::tests::a_missing_segment_leaves_both_clocks_its_readers_and_the_fixture_stands_in_for_neither
  run::ranges::tests::each_way_that_a_process_of_two_owners_ends_has_its_own_status_and_its_line_is_the_run_s_last
  run::ranges::tests::a_start_that_a_stop_gave_back_ends_with_status_0_where_nothing_stays_and_1_where_a_mark_or_a_directory_does
  run::ranges::tests::a_process_whose_devices_are_not_shown_stopped_ends_by_the_held_status_and_runs_no_exit_handler
  run::ranges::tests::the_word_of_the_process_s_last_end_and_its_number_reach_the_owners_loop_and_each_range_s_relay
  run::ranges::tests::a_start_of_two_owners_holds_the_drive_on_a_processor_of_its_own_and_ends_with_status_1_at_a_refused_bring_up
  run::ranges::tests::a_start_behind_no_record_makes_each_range_s_first_records_ahead_of_the_drive_and_a_store_of_another_split_is_refused
  run::ranges::tests::a_run_that_stands_on_the_processor_of_another_owner_is_refused_by_that_processor_s_number
  run::ranges::tests::a_file_that_admits_no_iommu_on_a_host_whose_iommu_contains_the_devices_lays_no_mark_and_no_directory
  run::ranges::tests::a_stop_that_is_asked_ahead_of_the_first_device_gives_the_start_back_and_ends_with_status_0
  supervise_tests::each_status_of_run_names_its_label_and_a_refusal_and_a_cycle_s_end_alone_start_no_child
  supervise_tests::the_supervisor_s_command_line_is_the_one_run_reads_back
  supervise_tests::the_supervisor_s_command_line_names_the_status_descriptor_as_run_reads_it
  supervise_tests::a_supervision_s_end_names_the_word_s_status
  supervise_tests::a_refused_command_line_or_configuration_ends_both_words_with_status_2_ahead_of_the_record
  supervise_tests::status_prints_the_record_s_newest_start_and_end_and_fails_where_no_record_stands
  supervise_tests::supervise_starts_no_child_behind_a_held_state_directory_or_a_stop_request_ahead_of_its_first_start
  supervise_tests::supervise_refuses_a_mappings_record_that_other_users_can_write_ahead_of_its_record_and_its_first_child
  supervise_tests::the_word_starts_each_child_with_the_last_end_s_label_and_ends_behind_a_refusal_or_a_cycle_s_end
  supervise_tests::a_record_write_at_the_file_size_limit_fails_as_a_write_and_does_not_end_the_supervisor
  supervise_tests::a_supervisor_whose_standard_error_nobody_reads_says_its_lines_and_ends_on_its_stop_request
  supervise_tests::a_supervision_seals_its_host_s_report_where_the_state_directory_s_assignment_verifies_and_none_where_it_does_not
  supervise_tests::launch_prints_the_answering_image_the_newest_start_and_the_file_it_would_start_each_by_a_digest_or_unread
  supervise_tests::launch_reads_the_file_at_its_path_anew_and_keeps_the_digest_the_newest_start_recorded
  supervise_tests::launch_states_three_different_digests_in_one_answer_each_of_the_thing_its_line_names
  supervise_tests::launch_prints_its_third_line_as_one_line_whatever_bytes_the_path_and_the_cause_hold
  supervise_tests::a_refused_command_line_file_or_bind_program_ends_each_word_of_the_exercise_with_status_2_and_runs_nothing
  supervise_tests::start_runs_the_bind_command_asks_for_the_unit_behind_it_and_ends_once_the_newest_child_serves
  supervise_tests::start_asks_for_no_unit_behind_a_bind_that_did_not_end_at_0_and_ends_short_where_its_unit_does
  supervise_tests::stop_asks_with_no_wait_and_ends_at_0_once_its_unit_reads_inactive_and_at_4_at_its_bound
  supervise_tests::supervised_restart_prints_the_restart_s_times_behind_a_kill_and_the_serving_child_without_one
  supervise_tests::a_child_that_keeps_its_custody_is_no_child_that_serves_for_start_and_for_supervised_restart_with_no_kill
  supervise_tests::kill_ends_the_child_the_record_names_through_its_descriptor_and_prints_its_note
  supervise_tests::the_process_s_own_word_ends_at_1_where_its_standard_output_refuses_its_report
  supervise_tests::page_prints_its_answer_s_lines_alone_and_ends_with_status_1_where_no_answer_comes
  supervise_tests::the_word_takes_the_statuses_of_each_range_of_a_shared_drive_and_refuses_a_ninth_owner_by_name
)
readonly LAB_CASES
# The kernel crate's documentation cases under the lab cfg, which the workspace lane runs in its lab step: the
# `compile_fail` blocks of the lab client, of the stop guard and of the lab door. Each entry is the head of a
# block's passing line, up to its line number, and behind the colon the count of blocks under that head.
LAB_DOC_CASES=("crates/kestrike/src/soak/store.rs - soak::store::lab_client:3"
  "crates/kestrike/src/net/serving.rs - net::serving::LabStop:1"
  "crates/kestrike/src/host/lab.rs - host::lab:1")
# With four test threads, the workspace lane fails if any process matched by `UNIT_TEST_PROCESSES` exceeds
# `LIBRARY_PEAK_MIB` MiB in its own peak resident memory.
LIBRARY_PEAK_MIB=4096
LIBRARY_TREE_PEAK_MIB=8192
# The workspace lane requires a separate receipt row for each matched process to verify its peak resident memory
# against `LIBRARY_PEAK_MIB`.
UNIT_TEST_PROCESSES=('kestrike-[0-9a-f]+' 'net_unit-[0-9a-f]+' 'failover_unit-[0-9a-f]+' 'storage_unit-[0-9a-f]+' 'cell_unit-[0-9a-f]+')
readonly LIBRARY_PEAK_MIB LIBRARY_TREE_PEAK_MIB UNIT_TEST_PROCESSES
# The bound applies to the highest peak resident memory of any single process in a workspace-lane build step.
# That process compiles a test target that holds Kestrike's whole module tree, or the tools crate's library tests.
COMPILER_PEAK_MIB=23552
COMPILER_REMEDY="a target that passes the bound needs the compile of Kestrike's whole module tree to shrink: about 6140 MiB of it is test support, which each target of the tree compiles again"
# The codegen units and the LTO setting of a release build of a test target that holds Kestrike's whole module
# tree: the library test target, which the `loom` and tag comparison lanes build, and the worker's target, which
# the fuzz lanes build instrumented. The release profile builds each crate as one unit (the root Cargo.toml). At
# one unit the compiler of the library test target, which holds the module tree and every unit test, passed 23
# GiB on an aarch64 host and did not finish inside 24 GiB; at 16 the `loom` lane's build of it peaked at 19,543
# MiB, the highest of six on an aarch64 host of 32 processors. The instrumented worker ships nowhere and builds
# on a runner whose step ends at 12288 MiB, so it keeps the count it had before the profile named one. None of
# these builds ships, so none is optimized across its crates at link time, whatever the profile sets for the
# programs and the library that ship. Each of these lanes sets CARGO_PROFILE_RELEASE_CODEGEN_UNITS and
# CARGO_PROFILE_RELEASE_LTO at these values on its build and records both: the loom and fuzz lanes as two lines
# of pins.txt, the tag comparison in its build identity.
LIBRARY_TEST_UNITS=16
LIBRARY_TEST_LTO=false
# The seconds of the longest run of the TLC lane's `scheduled` profile on `kestrike-ci-heavy`, the runner class the
# schedule uses, whose service gives a job a four-CPU quota and a 12 GiB memory maximum: the lane's seconds from
# its start to the end of its judgment. The lane runs `lock_check` and `commit_check` after judgment. A run that
# its limit stopped counts at that limit. The lane's allowance, which it counts from its start, holds twice the
# measure. A tenth above the measure is no margin for this lane:
# one set of cases takes a tenth longer on one night than on another, and each case the profile gains adds its
# seconds. The lane's `tlc-lane took` line states each run's figure, the lane's seconds from its start to the end of
# its judgment, beside the allowance; the line `tlc took` above it states the model check's part alone, beside the
# limit the check ran under. A scheduled run on that class that takes longer than this figure moves the figure, and
# with it the `timeout` of the workflow's step, which holds the allowance and five minutes.
TLC_MEASURED_SECONDS=6300
# The seconds of the longest run of the Kani lane's `scheduled` profile on `kestrike-ci-heavy`: the seconds of all
# batches, which the lane counts from the start of its run record. A run that the total stopped counts at the
# total. The figure is of runs at three workers, one fewer than the lane gives the profile, and a fourth worker
# shortens the batches of several harnesses, so the figure stands above a run at four until a scheduled run on
# that class states its own. The scheduled total holds twice the measure, for the
# TLC allowance's reasons: two nights on one cut differ by more than a tenth, and each harness the profile gains
# adds its seconds. The lane's `kani-run took` line states each run's seconds beside the total. A scheduled run on
# that class that takes longer than this figure moves the figure, and with it the `timeout` of the workflow's
# step, which holds the provision's and the listing's deadlines, the total and five minutes.
KANI_MEASURED_SECONDS=12600
# The cases of the ordinary suite that mount, one a line and each once. The first hides a process behind a `hidepid`
# procfs in namespaces of its own.
# The kernel refuses every mount(2) to a process of a Landlock domain that handles file-system rights, in
# a user namespace of its own too, so a held test binary's run of each case takes its `not run` path and passes
# without its body. The workspace lane runs the cases outside the hold in a step of its own, `unheld_case`, and
# `listed_gap` of the tool `verify-receipts` reads this declaration for the credit. The tool `lane-read unheld` reads
# it from this file's text for that step, so each case stands unquoted on a line of its own behind two spaces.
MOUNT_CASE=(
  bind::walk_thread_capability_tests::a_walk_from_a_thread_that_cannot_trace_every_process_has_no_answer
  bind::configfs_pin_tests::an_alias_gone_or_redirected_behind_the_pin_refuses_at_the_closing_read
  bind::configfs_pin_tests::a_pin_whose_alias_reaches_the_held_directory_on_another_mount_refuses_by_statx
  bind::held_sysfs_tests::a_held_base_that_is_a_mount_s_root_certifies_a_miss_only_on_sysfs
  bind::identity_thread_view_tests::a_listing_covered_in_the_calling_thread_s_mount_namespace_alone_is_refused
  bind::shown_ids_tests::a_cover_detached_between_the_pin_and_the_table_s_read_is_refused
  bind::held_directory_tests::a_directory_bound_at_a_second_path_has_two_places_of_one_device_and_inode
  soak::store::tests::a_store_directory_on_another_mount_than_the_state_directory_is_refused
  soak::receipt::tests::a_store_record_under_a_mount_point_refuses_a_receipt_that_links_it_and_keeps_its_bytes
  soak::receipt::tests::a_store_bound_over_itself_around_the_run_s_first_open_or_behind_the_scan_refuses_the_receipt
  bind::authority_mounts_tests::both_checks_refuse_a_tmpfs_or_ramfs_state_directory_and_admit_a_disk_directory_outside_run
  bind::authority_mounts_tests::both_checks_refuse_a_locked_disk_state_directory_that_a_tmpfs_is_mounted_over
  bind::authority_mounts_tests::a_mount_during_a_fresh_activation_or_a_refusal_s_handling_changes_no_verdict_and_no_record
  soak::store::tests::record_mount::a_file_mounted_at_a_record_s_name_is_refused_ahead_of_every_slot_step
  soak::store::tests::record_mount::a_record_of_a_store_directory_behind_a_mount_is_admitted
  soak::store::tests::record_mount::a_record_reopened_under_a_covered_descriptor_directory_is_refused
  soak::store::tests::record_mount::a_store_under_a_covered_descriptor_directory_reads_and_writes_its_own_records_or_refuses
  soak::store::tests::record_mount::a_store_directory_s_open_under_a_covered_descriptor_directory_is_refused
  soak::store::tests::record_mount::a_soak_whose_directory_is_opened_under_a_covered_descriptor_directory_is_told_to_escalate
  soak::store::tests::record_mount::a_log_under_a_covered_descriptor_directory_reads_its_held_directory_s_file_or_refuses
  soak::store::tests::record_mount::each_later_look_at_a_covered_watermark_answers_its_placement
  soak::store::tests::record_mount::a_file_mounted_at_the_watermark_s_name_is_refused_ahead_of_every_write
  state::tests::a_watermark_under_a_mount_is_refused_at_the_load_and_at_the_reload_and_keeps_its_bytes
  state::tests::the_link_check_under_a_mount_of_a_file_with_two_names_answers_the_placement
  state::tests::a_marked_stage_beside_a_watermark_under_a_mount_is_kept_for_the_placement_with_no_step
  state::tests::a_stage_under_a_mount_is_kept_for_its_placement_with_no_step_and_keeps_its_bytes
  state::tests::an_open_under_a_covered_descriptor_directory_is_refused_for_a_path_that_reaches_another_directory
  state::tests::a_recorded_watermark_is_found_in_the_held_directory_under_a_covered_descriptor_directory
  state::tests::an_empty_state_directory_lists_no_entry_under_a_covered_descriptor_directory
  state::tests::the_names_the_service_writes_are_compared_in_the_held_directory_under_a_covered_descriptor_directory
  status::tests::a_publish_under_a_covered_descriptor_directory_stages_and_renames_in_the_held_directory
  status::tests::a_publish_with_no_seal_under_a_covered_descriptor_directory_unlinks_in_the_held_directory
  bind::fuse_base_tests::a_scratch_base_under_a_fuse_mount_is_refused_at_the_mount
  bind::fuse_base_tests::a_home_fallback_under_a_fuse_mount_is_refused_before_anything_is_made_in_it
  bind::fuse_base_tests::a_home_fallback_at_a_fuse_mount_whose_root_read_fails_is_refused_at_the_mount
  bind::fuse_base_tests::a_state_directory_under_a_fuse_mount_is_refused_before_anything_is_made_in_it
  child::tests::descriptor::a_thread_names_itself_under_a_read_only_proc
  child::tests::descriptor::a_directory_takes_the_kind_of_the_mount_it_stands_on
  child::tests::descriptor::a_record_on_another_mount_is_refused
  child::tests::descriptor::a_refused_root_or_record_leaves_no_descriptor_open
  child::tests::descriptor::a_check_fails_where_the_callers_fdinfo_stands_behind_a_mount
  child::tests::descriptor::a_checked_root_opens_its_child_behind_a_mount_over_proc
  child::tests::descriptor::a_record_name_behind_a_mount_leaves_a_held_number_unowned
  store::publish_tests::a_held_directory_s_lookup_refuses_a_bind_mount_of_a_sibling_at_the_name
  store::publish_tests::a_name_s_status_is_read_across_no_mount_point
  store::publish_tests::a_tree_removal_stops_at_a_mount_and_leaves_what_stands_behind_it
  campaign::seeds::fuzz::tests::a_start_makes_and_removes_no_run_directory_behind_a_mount
  bind::boot_mark_tests::a_file_mounted_over_an_entry_refuses_the_start_as_an_entry_on_another_mount
  bind::boot_mark_tests::a_lay_whose_file_is_bound_over_its_replaced_name_is_refused_at_its_look
  bind::boot_mark_tests::a_removal_unlinks_no_entry_under_a_mount_from_another_mount_namespace
  bind::equated_names_tests::a_path_write_unlinks_an_empty_stage_only_where_the_listing_shows_its_exact_name
  rust_lane_checkers::kani::batches::a_kani_lane_ends_ahead_of_the_removal_of_a_directory_that_holds_a_mount
  rust_lane_fuzz::a_fuzz_lane_ends_ahead_of_the_removal_of_a_directory_that_holds_a_mount
  rust_lane_tsan::a_tsan_lane_ends_ahead_of_the_removal_of_a_report_directory_that_holds_a_mount
)
readonly MOUNT_CASE
# QUINT_UNCHECKED is nonempty from the start of a Quint lane until `quint` has checked EVIDENCE. A nonempty
# QUINT_UNCHECKED keeps EVIDENCE read-only for the lane, including its failure and signal handlers.
# QUINT_PHYSICAL is the physical path of EVIDENCE for a Quint lane: the deepest existing entry, resolved, and
# the remaining steps of EVIDENCE as named. It is empty where that entry cannot be entered.
# During reinstallation, CACHE_DIFFERS preserves the last line of the failed cache check for `fail`.
QUINT_UNCHECKED=
QUINT_PHYSICAL=
CACHE_DIFFERS=
LANE_WORD=${1:-}
if [ "${1:-}" = quint ]; then
  QUINT_UNCHECKED=1
  QUINT_STANDING=$EVIDENCE
  QUINT_ABSENT=
  while [ -n "$QUINT_STANDING" ] && [ ! -e "$QUINT_STANDING" ] && [ ! -L "$QUINT_STANDING" ]; do
    QUINT_ABSENT=/${QUINT_STANDING##*/}$QUINT_ABSENT
    QUINT_STANDING=${QUINT_STANDING%/*}
  done
  if QUINT_STANDING=$(CDPATH= cd -P -- "${QUINT_STANDING:-/}" 2>/dev/null && pwd -P && printf x); then
    QUINT_PHYSICAL=${QUINT_STANDING%$'\nx'}
    QUINT_PHYSICAL=${QUINT_PHYSICAL%/}$QUINT_ABSENT
    : "${QUINT_PHYSICAL:=/}"
  fi
else
  # `lane-read evidence lane` checks EVIDENCE before the lane opens, writes, or removes files there.
  # On refusal, the lane prints its name and the refusal message to standard error, then exits 2.
  case ${1:-} in
    toolchains | herdtools) ;;
    *)
      CHECKED=$( (bash scripts/tool.sh lane-read evidence lane "$EVIDENCE" "${NAMED[@]}") && printf 0 || printf '%s' "$?")
      case $CHECKED in
        0) ;;
        *$'\n'1)
          printf '%s: %s\n' "${1:-}" "${CHECKED%$'\n'1}" >&2
          exit 2
          ;;
        *)
          [[ $CHECKED =~ ^[1-9][0-9]*$ ]] || CHECKED=125
          printf 'rust-lane.sh: the tool lane-read did not check EVIDENCE and ended with status %s; the lane leaves EVIDENCE as it stands\n' "$CHECKED" >&2
          exit "$CHECKED"
          ;;
      esac
      ;;
  esac
  mkdir -p "$EVIDENCE"
  if [ "${1:-}" = tlc ]; then
    rm -f -- "${old_tlc[@]}"
    rm -rf --one-file-system --preserve-root=all -- "$EVIDENCE/tlc" || {
      printf 'tlc: the old TLC output holds an entry the lane could not remove: %s\n' "$EVIDENCE/tlc" >&2
      exit 2
    }
  fi
fi
trap 'on_error "$LINENO" "$BASH_COMMAND"' ERR
[ "${1:-}" != summary ] || trap - ERR

CHILD=
# The launcher by the lane's starting directory: a lane can change directory ahead of a `deadline`.
LAUNCHER=$PWD/scripts/tool.sh
# Non-empty while `deadline` starts the tool that runs its command, and `stopped` once a stop arrived meanwhile.
STARTING=${QUINT_UNCHECKED:+1}
# A QEMU lane holds a stop until `qemu` has unlinked the earlier records.
[ "${1:-}" != qemu ] || STARTING=1
# COPY_PID names only the copier that `judge` starts, so the lane clears any inherited value.
unset COPY_PID

# Background children inherit ignored SIGINT, so shutdown sends SIGTERM. The
# exit record marks the lane interrupted, whatever a judged run wrote before.
# The copier of a judged suite's output is no member of the suite's group and
# reads until the last holder of the suite's pipe closes it, which a process
# outside that group may never do, so the stop kills the copier: run.txt then
# holds what was copied until the stop. Bash unsets COPY_PID when it reaps the
# copier, so the kill goes to no process ID this shell has reaped. Bash runs a
# trap between two commands, so a stop can arrive behind the start of the tool
# that runs a command and ahead of the line that names it in CHILD. While
# STARTING is set the handler stops nothing: it leaves `stopped` there and
# returns, and `deadline` runs the stop once CHILD names the tool. CHILD is the
# launcher that becomes the tool `lane-supervise`, a child of this shell: the
# handler sends it TERM, the tool stops the process group of its command and
# exits, and the handler waits for it, so the lane exits with no child of its
# own left to list. A TERM that reaches the launcher ahead of its `exec` ends
# the launcher's shell alone: the build check it started runs on to its end,
# outside the lane, and no command starts. The
# tool ends inside its grace of 30 seconds and its reap of 10 seconds, and with
# `--end FILE` after up to 10 seconds to create FILE and up to 10 more to write
# the line and close FILE. The handler's `wait` ends when the tool exits. If a
# create, write, or close of FILE enters an uninterruptible wait, the tool can
# exit only after the system call returns. The handler waits only if its `kill`
# succeeds.
# The lane exits 125 where that wait returns 125 and 143 after every other stop; exit.txt holds 143 in both.
# The handler writes 143 to `exit.txt` only if `rm -f` succeeds. If the removal or the write
# fails, the handler continues the stop and reports the cause on stderr after it has reaped the tool.
on_signal() {
  local held job own='' record signal unwritten said='' code=143
  if [ -n "$STARTING" ]; then
    STARTING=stopped
    return
  fi
  trap '' TERM INT
  if [ -n "${QUINT_UNCHECKED-}" ] || [ "${LANE_WORD-}" = summary ]; then
    :
  elif ! unwritten=$(set +h; command -p rm -f -- "$EVIDENCE/exit.txt" 2>&1); then
    said="rust-lane.sh: the lane could not unlink exit.txt in the evidence and wrote no 143 there: $unwritten"
  elif ! unwritten=$({ set -C; printf '143\n' > "$EVIDENCE/exit.txt"; } 2>&1); then
    said="rust-lane.sh: the lane could not create exit.txt in the evidence and wrote no 143 there: $unwritten"
  fi
  record=''
  builtin read -r -d '' record 2>/dev/null < /proc/self/status || true
  [[ $record != *$'\nNStgid:\t'"$BASHPID"$'\n'* ]] || own=1
  for job in '%?lane-supervise' '%?COPY'; do
    held=$CHILD signal=TERM
    [ "$job" != '%?COPY' ] || held=${COPY_PID-} signal=KILL
    [ -n "$held" ] || continue
    if [ -n "$own" ]; then
      record=''
      builtin read -r -d '' record 2>/dev/null < "/proc/$held/stat" || true
      [[ ${record##*) } == ?" $BASHPID "* ]] || record=''
    else
      record=$held
      kill -0 "$held" 2>/dev/null || record=''
    fi
    if [ -z "$record" ]; then
      said+="${said:+$'\n'}rust-lane.sh: the ID $held that the shell holds for its job $job names no child of this shell: the lane sends no signal there"
    elif kill "-$signal" "$job" 2>/dev/null; then
      wait "$held" 2>/dev/null || [ "$?" -ne 125 ] || [ "$signal" != TERM ] || code=125
    else
      said+="${said:+$'\n'}rust-lane.sh: the signal $signal to the job $job, which the shell holds under the ID $held, failed: the lane waits for no end of that job"
    fi
  done
  if [ -n "$said" ]; then
    trap '' PIPE
    echo "$said" >&2 || true
  fi
  exit "$code"
}

# Runs a command under a limit through the tool `lane-supervise`, which starts the command as the leader of its own
# session and process group and is the command's only waiter. The tool stops the group when the limit passes and
# exits 124. With --drain, the tool stops what remains of the group after the leader exits. The tool exits with
# the command's status and with 125 for a limit it refuses, a command whose exit it could not read, or a stop or a
# drain that did not complete. The limit
# counts on the monotonic clock from the command's start, behind the launcher's build of the tool, which stands
# under no limit of the lane: a cold build or a wait for Cargo's lock lengthens the step by its own time. The tool
# takes the lane's TERM, stops the group and exits, so CHILD names the tool to the lane's stop handler. STARTING is
# set from ahead of the tool's start until CHILD names it, and a stop the handler put off in between runs on the
# line behind. The tool is this shell's child, so this shell's `wait` reaps it; the tool's own run ends within
# the two 10-second waits of its probe, the 60 seconds of the command's launch, the command's limit, the tool's
# grace of 30 seconds and the tool's reap of 10 seconds. The tool's drain wait has a 30-second timeout.
# With `--end FILE` the tool creates FILE ahead of the command's start and writes one line to it behind its reap
# of the command. The tool waits up to 10 seconds on the monotonic clock to create FILE and up to 10 more to write
# the line and close FILE. The tool exits 125 if either wait times out, if it cannot create FILE, or if it cannot
# write the command status it read. The tool starts the command only after it creates FILE.
# If the kernel holds a
# create, a write or a close of FILE in an uninterruptible wait, this shell's `wait` returns only after the call
# returns.
deadline() {
  local code=0 started
  STARTING=1
  bash "$LAUNCHER" lane-supervise "$@" &
  CHILD=$! started=$STARTING STARTING=''
  [ "$started" != stopped ] || on_signal
  wait "$CHILD" || code=$?
  CHILD=''
  return "$code"
}

fail() {
  local unwritten summary=.
  set -- "$1${CACHE_DIFFERS:+; $CACHE_DIFFERS}"
  # While QUINT_UNCHECKED is nonempty, fail writes `::error::$1` to standard error. If QUINT_PHYSICAL is
  # nonempty, fail attempts to append `- red: $1` when the resolved summary path lies outside EVIDENCE and its
  # final entry is a non-symlink or is missing.
  if [ -n "${QUINT_UNCHECKED-}" ]; then
    echo "::error::$1" >&2
    [ -n "${QUINT_PHYSICAL-}" ] || exit 1
    [[ $GITHUB_STEP_SUMMARY != */* ]] || summary=${GITHUB_STEP_SUMMARY%/*}
    summary=$(CDPATH= cd -P -- "${summary:-/}" 2>/dev/null && pwd -P && printf x) || exit 1
    summary=${summary%$'\nx'}/${GITHUB_STEP_SUMMARY##*/}
    [ -L "$summary" ] || [[ $summary == "${QUINT_PHYSICAL%/}"/* ]] || printf -- '- red: %s\n' "$1" >> "$summary" || true
    exit 1
  fi
  echo "::error::$1"
  # `command -p` uses the system's standard search path, independent of the caller's `PATH`, and `set +h` keeps
  # each lookup off the command hash, which Bash 5.1 reads ahead of the standard path.
  # Under `noclobber` Bash adds `O_EXCL` only where its `stat` of the name fails and opens an existing FIFO or
  # device without it, so the step refuses an entry at the staging name ahead of the open. After the open, the
  # step writes through `record` only if the descriptor checks identify an empty regular file.
  # Bash opens under the umask 077 to restrict the new staging file to owner access.
  # `ln -LT` hard-links the held file at `$EVIDENCE/failure.txt`. If that path already exists, `ln` fails and
  # preserves the existing entry. The `-ef` test skips the cleanup where the staging name refers to another file
  # than the held one at the test.
  if [ "${LANE_WORD-}" = summary ]; then
    :
  elif unwritten=$(set +h; command -p rm -f -- "$EVIDENCE/failure.txt" 2>&1); then
    unwritten=$(
      exec 2>&1
      set +h
      opened='' linked='' staged=''
      made=$(command -p mktemp -u "$EVIDENCE/failure.txt.XXXXXXXXXX") && {
        if [[ -e $made || -L $made ]]; then
          printf 'an entry stands at the staging name %s\n' "$made"
        else
          set -C
          umask 077
          if exec {record}> "$made"; then
            [ -f "/proc/self/fd/$record" ] && [ ! -s "/proc/self/fd/$record" ] && opened=1 \
              || printf 'the open of the staging name %s reached no new empty file\n' "$made"
          fi
        fi
      }
      [ -n "$opened" ] && command -p ln -LT -- "/proc/self/fd/$record" "$EVIDENCE/failure.txt" && linked=1
      [ -z "$linked" ] || printf '%s\n' "$1" >&"$record" || linked=''
      [ -z "$opened" ] || [ ! "$made" -ef "/proc/self/fd/$record" ] || command -p rm -f -- "$made" || staged=1
      [ -n "$linked" ] || exit 1
      [ -z "$staged" ] || exit 3
    ) || {
      if [ "$?" -eq 3 ]; then
        echo "rust-lane.sh: the lane wrote failure.txt in the evidence and could not unlink its staging name: $unwritten" >&2
      else
        echo "rust-lane.sh: the lane could not create failure.txt in the evidence for its refusal: $unwritten" >&2
      fi
    }
  else
    echo "rust-lane.sh: the lane could not unlink failure.txt in the evidence and wrote no line there: $unwritten" >&2
  fi
  if [ -z "${OWN_SUMMARY-}" ]; then
    printf -- '- red: %s\n' "$1" >> "$GITHUB_STEP_SUMMARY"
  elif unwritten=$(set +h; command -p rm -f -- "$OWN_SUMMARY" 2>&1); then
    unwritten=$({ set -o noclobber; printf -- '- red: %s\n' "$1" > "$OWN_SUMMARY"; } 2>&1) \
      || echo "rust-lane.sh: the lane could not create summary.md in the evidence for its refusal: $unwritten" >&2
  else
    echo "rust-lane.sh: the lane could not unlink summary.md in the evidence and wrote no line there: $unwritten" >&2
  fi
  exit 1
}

on_error() {
  fail "rust-lane.sh failed at line $1: ${2%%$'\n'*}"
}

RC11_SETS=(rc11 aarch64)
LINKED_SET=

kani_target() {
  local target top named lock code=0 evidence
  target="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/kani-target"
  # The appended `.` preserves trailing line feeds that command substitution strips.
  if ! KANI_PLACED=$(realpath -m -- "$target" && printf .) || ! top=$(pwd -P && printf .); then
    KANI_REFUSED="the Kani target directory $target does not resolve"
    return 0
  fi
  KANI_PLACED=${KANI_PLACED%$'\n.'} top=${top%$'\n.'}
  if [[ $KANI_PLACED == *$'\n'* || $top == *$'\n'* ]]; then
    printf -v KANI_REFUSED 'the path of the Kani target directory %q or of the checkout %q holds a line feed' "$KANI_PLACED" "$top"
  elif [[ "$KANI_PLACED/" == "$top"/* ]]; then
    KANI_REFUSED="the Kani target directory $KANI_PLACED stands in the checkout $top; set RUNNER_TEMP or TMPDIR to a directory outside it"
  elif [[ "$top/" == "${KANI_PLACED%/}/kani/"* ]]; then
    KANI_REFUSED="the checkout $top stands in ${KANI_PLACED%/}/kani, which the lane removes ahead of its build; set RUNNER_TEMP or TMPDIR to a directory whose kani-target/kani holds no checkout"
  elif ! evidence=$(realpath -m -- "$EVIDENCE"); then
    KANI_REFUSED="the evidence directory $EVIDENCE does not resolve"
  elif [[ "$evidence/" == "${KANI_PLACED%/}/kani/"* ]]; then
    KANI_REFUSED="the evidence directory $evidence stands in ${KANI_PLACED%/}/kani, which the lane removes ahead of its build; set RUNNER_TEMP or TMPDIR to another directory"
  elif ! { mkdir -p -m 755 -- "$KANI_PLACED" && exec {lock}< "$KANI_PLACED"; } 2> /dev/null || [ ! -d "/proc/self/fd/$lock" ]; then
    KANI_REFUSED="the lane could not open the Kani target directory $KANI_PLACED as a directory"
  elif ! named=$(stat -c %u -- "$target" "$KANI_PLACED") || [ "$named" != "$EUID"$'\n'"$EUID" ] \
    || [[ $(stat -c %A -- "$KANI_PLACED") != d????-??-? ]]; then
    KANI_REFUSED="the lane removes a directory in the Kani target directory $KANI_PLACED, and another user owns it or the link that names it, or its group or every user can write it; set RUNNER_TEMP or TMPDIR to a directory of your own"
  else
    flock -n "$lock" 2> /dev/null || code=$?
    if [ "$code" -eq 1 ]; then
      printf '%s: the lock of the Kani target directory %s is held: another Kani lane, or a process that one left, builds there; wait for it to end, or set RUNNER_TEMP or TMPDIR to another directory\n' "$LANE_WORD" "$KANI_PLACED" >&2
      exit 2
    fi
    [ "$code" -eq 0 ] || KANI_REFUSED="flock exited $code on the Kani target directory $KANI_PLACED; the lane needs flock on PATH"
  fi
}
KANI_PLACED= KANI_REFUSED=
case ${1:-} in kani | kani-compare) [ -z "${2:-}" ] || kani_target ;; esac

# Clear prior results before installing the trap so an interrupted run cannot inherit credit from an earlier run.
EARLIER=()
case ${1:-} in
  quint | qemu) ;;
  rc11)
    EARLIER=("$RECORD" receipt.json credit.json failure.txt exit.txt)
    [ -z "$OWN_SUMMARY" ] || EARLIER+=(summary.md)
    for set in "${RC11_SETS[@]:1}"; do
      if [ -L "$EVIDENCE/$set" ]; then
        LINKED_SET=$set
      else
        EARLIER+=("$set/$RECORD" "$set/receipt.json")
      fi
    done
    ;;
  verus) EARLIER=("$RECORD" receipt.json credit.json failure.txt exit.txt) ;;
  kani | kani-compare) [ -z "${2:-}" ] || EARLIER=(report.json receipt.json credit.json failure.txt) ;;
  genmc) [ -z "${2:-}" ] || EARLIER=("$RECORD" receipt.json credit.json failure.txt exit.txt) ;;
  workspace | loom)
    [[ $1 = loom && -z ${2:-} ]] \
      || EARLIER=("$RECORD" receipt.json selection.json
        {commit,exit,failure,run,pins,list,ignored,loom-env,contract,unheld,peak-rss,lab-test}.txt)
    ;;
  barriers | tag-compare-x86-64 | tag-compare-aarch64)
    EARLIER=(report.json receipt.json failure.txt end.txt)
    [ ! "$GITHUB_STEP_SUMMARY" -ef "$EVIDENCE/summary.md" ] || EARLIER+=(summary.md)
    ;;
  miri)
    EARLIER=("$RECORD" failure.txt controls.txt)
    for earlier in "$EVIDENCE"/control-*.txt; do EARLIER+=("${earlier##*/}"); done
    ;;
  *) [ -z "$RECORD" ] || EARLIER=("$RECORD" failure.txt) ;;
esac
if [ "${#EARLIER[@]}" -gt 0 ]; then
  for earlier in "${!EARLIER[@]}"; do EARLIER[earlier]=$EVIDENCE/${EARLIER[earlier]}; done
  unlinked=$(set +h; command -p rm -f -- "${EARLIER[@]}" 2>&1) \
    || fail "the lane could not unlink an earlier run's records in the evidence, which its summary reads, and starts no run: ${unlinked//$'\n'/; }"
fi
if [ -n "$LINKED_SET" ]; then
  printf 'rc11: the evidence directory of the set %s is a symbolic link: %q\n' "$LINKED_SET" "$EVIDENCE/$LINKED_SET" >&2
  exit 2
fi
trap on_signal TERM INT

# Runs the judge command that follows its first argument in this shell and sets the array that argument names to the
# command's output lines. A refusal fails the lane with the command's words and its own reason; the command's
# messages of a run that passes go to stderr.
judged() {
  local -n lines=$1
  local reason record= clobber=-C
  shift
  [[ $- == *C* ]] || clobber=+C
  [ "$clobber" = -C ] || [ -L "$EVIDENCE/judged.txt" ] || [ ! -f "$EVIDENCE/judged.txt" ] \
    || (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE/judged.txt") 2> /dev/null || :
  if [ ! -e "$EVIDENCE/judged.txt" ] && [ ! -L "$EVIDENCE/judged.txt" ]; then
    set -C
    { exec {record}> "$EVIDENCE/judged.txt"; } 2> /dev/null || record=
    set "$clobber"
  fi
  [ -n "$record" ] || fail "$* refused: the lane could not create judged.txt in the evidence, where an entry stands"
  reason=$("$@" 2>&1 >&"$record") || fail "$* refused: $reason"
  [ -z "$reason" ] || printf '%s\n' "$reason" >&2
  mapfile -t lines < "/proc/self/fd/$record"
  exec {record}>&-
  (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE/judged.txt")
}

summary() {
  printf '%s\n' "$@" >> "$GITHUB_STEP_SUMMARY"
}

# Each checker lane calls this ahead of its judgment, and a Quint shard ahead of its `quint.exit`, so a lane whose
# lock changed ends before a report, a receipt or a shard's exit exists. LOCK_PATH is empty where the start kept no
# digest.
lock_check() {
  local digest=
  [ -n "$LOCK_PATH" ] || return 0
  if [ -f "$LOCK_PATH" ] && [ ! -L "$LOCK_PATH" ]; then
    digest=$(sha256sum 2>/dev/null < "$LOCK_PATH") || digest=
  fi
  [ -n "$digest" ] && [ "$digest" = "$LOCK_DIGEST" ] \
    || fail "Cargo.lock changed during the lane; a command resolved the workspace without --locked"
}

# One `read` takes the mount list whole. A `read` of one line seeks back to that line's end and the kernel renders the
# list again, so where an earlier mount has gone since, the next line starts ahead of that place and is missed. A
# list that does not open, an empty one and one whose `read` fails at any block leave `mounts` empty.
unmounted() {
  local tree top point mounts
  for tree; do
    top=$(realpath -m -- "$tree") || fail "$tree, which the lane removes, does not resolve"
    mounts=()
    IFS=$'\n' read -r -d '' -a mounts < /proc/self/mountinfo || [ "${#mounts[@]}" -gt 0 ] \
      || fail "/proc/self/mountinfo did not read, and the lane removes $tree"
    for point in "${mounts[@]}"; do
      point=${point#* * * * }
      printf -v point %b "${point%% *}"
      [[ "$point/" != "$top/"* ]] || fail "$point is a mount point, and the lane removes $tree"
    done
  done
}

# `package_inputs` holds the names of a package's directory that Cargo builds it from by default, as INPUTS of
# crates/kestrike-tools/src/verify_receipts/row.rs does. A path there that Git does not track counts also where a rule
# has Git ignore it: the build reads it and no commit holds it. The last listing asks for those paths by name, so it
# walks no ordinary build cache beside them, and tells names apart by case, as the row command does. The two listings
# ahead of it go by the repository's own ignore rules and take its own say of case. Git names a link, a file and a
# repository of its own at a package's name or at `crates` by that name alone, so such an entry is asked for itself.
# Where that is `crates`, no path below it is asked beside it, since Git then lists neither. A stale `.git` in a tracked
# directory has Git walk and list the whole directory, caches among it, so the lines are held to the four names.
# The filter for them starts empty and is built without a change of `IFS`, which a startup file can hold readonly.
# `localvar_inherit` would hand a local name the caller's own value and its case or integer attribute, so it goes off
# ahead of them; an exported name stays exported. A path mode of Git can be a name reference, which `unset` would follow
# to an input of the list, so each reference goes itself ahead of the values. Each caller reads the function in a
# subshell, which its `exit` ends. A local name that the startup file holds readonly, a path mode of Git that keeps a
# reference or a value, a list or a filter that is empty, a `grep` that fails, which ends above 1, and an input that
# the shell cannot hand it read nothing, as a Git that fails does. The function trusts the shell's own builtins, and the
# `grep` and the `git` of the search path.
commit_changes() {
  shopt -u localvar_inherit
  {
    local status marks hidden others named entry name input asked=(crates) \
      && local -x LC_ALL=C \
      && local own=(-C "$1" --literal-pathspecs -c core.quotePath=true -c core.fsmonitor=false
        -c core.untrackedCache=false --no-optional-locks) \
      && local package_inputs=(src tests Cargo.toml build.rs)
  } || exit 1
  named=
  unset -n GIT_{LITERAL,GLOB,NOGLOB,ICASE}_PATHSPECS && unset -v GIT_{LITERAL,GLOB,NOGLOB,ICASE}_PATHSPECS \
    && [[ ! -R GIT_LITERAL_PATHSPECS && ! -R GIT_GLOB_PATHSPECS && ! -R GIT_NOGLOB_PATHSPECS && ! -R GIT_ICASE_PATHSPECS &&
      -z ${GIT_LITERAL_PATHSPECS+set}${GIT_GLOB_PATHSPECS+set}${GIT_NOGLOB_PATHSPECS+set}${GIT_ICASE_PATHSPECS+set} ]] \
    || exit 1
  if [[ -d $1/crates && ! -L $1/crates && ! -e $1/crates/.git && ! -L $1/crates/.git ]]; then
    asked=()
    for entry in "$1"/crates/{.*,*}; do
      name=crates/${entry##*/}
      [[ $name != crates/. && $name != crates/.. ]] || continue
      if [[ -d $entry && ! -L $entry && ! -e $entry/.git && ! -L $entry/.git ]]; then
        for input in "${package_inputs[@]}"; do asked+=("$name/$input"); done
      else
        asked+=("$name")
      fi
    done
  fi
  for input in "${package_inputs[@]}"; do named+="${named:+|}${input//./[.]}"; done
  [[ -n $named ]] || exit 1
  named="^\? \"?crates(/[^/]+(/($named)(/.*)?)?)?/?\"?$"
  status=$(deadline 60s git -C "$1" -c core.fsmonitor=false -c core.fileMode=true --no-optional-locks status --porcelain --untracked-files=no 2> /dev/null) \
    && marks=$(deadline 60s git "${own[@]}" ls-files -v --cached --others --exclude-standard 2> /dev/null) \
    && hidden=$(deadline 60s git "${own[@]}" ls-files -v --others --ignored --exclude-standard --directory 2> /dev/null) \
    && others=$(deadline 60s git "${own[@]}" -c core.ignoreCase=false ls-files -v --others -- "${asked[@]}" 2> /dev/null) \
    && marks=$({ grep -E -e '^[^H?]' -e '^\? "?crates/' || [ $? -eq 1 ]; } <<< "$marks" \
      && { grep -E '^\? "?(.*/)?\.(cargo|gitattributes|gitignore)(/|"?$)' || [ $? -eq 1 ]; } <<< "$marks"$'\n'"$hidden" \
      && { grep -E "$named" || [ $? -eq 1 ]; } <<< "$others") \
    || exit 1
  if [ -n "$status" ]; then
    printf 'git status shows %s' "${status%%$'\n'*}"
  elif [ -n "$marks" ]; then
    printf 'git ls-files marks an entry as other than a plain tracked file, %s' "${marks%%$'\n'*}"
  fi
}

commit_record() {
  local top=${LAUNCHER%/scripts/tool.sh} found changed why= earlier=
  local -x GIT_NO_REPLACE_OBJECTS=1
  LANE_COMMIT=
  [ -L "$EVIDENCE/commit.txt" ] || [ ! -f "$EVIDENCE/commit.txt" ] || earlier=$(< "$EVIDENCE/commit.txt") || earlier=
  (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE/commit.txt") \
    || fail "the lane could not unlink commit.txt in the evidence, the commit of an earlier run"
  if ! found=$(deadline 60s git -C "$top" rev-parse --show-toplevel 2> /dev/null); then
    why="Git reads no repository at the lane's start"
  elif [ ! "$found" -ef "$top" ]; then
    why="the lane starts below the top of its repository"
  elif ! found=$(deadline 60s git -C "$top" rev-parse --verify --quiet 'HEAD^{commit}' 2> /dev/null) \
    || [[ ! $found =~ ^([0-9a-f]{40}|[0-9a-f]{64})$ ]]; then
    why="HEAD names no commit"
  elif ! changed=$(commit_changes "$top"); then
    why="the checkout's status or index does not read"
  elif [ -n "$changed" ]; then
    why=$changed
  fi
  if [ -n "$why" ]; then
    echo "the lane writes no commit.txt, so verify-receipts credits no run of this evidence: $why" >&2
    return
  fi
  LANE_COMMIT=$found
  [ "$earlier" = "$LANE_COMMIT" ] || (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE"/{exit.txt,report.json}) \
    || fail "the lane could not unlink exit.txt or report.json in the evidence, the result of a run on another commit"
  printf '%s\n' "$LANE_COMMIT" > "$EVIDENCE/commit.txt"
}

build_settings() {
  local inputs
  judged inputs bash scripts/tool.sh cargo-config check --directory . --toolchain "$STABLE" --assigned CARGO_TARGET_DIR
}

commit_check() {
  local top=${LAUNCHER%/scripts/tool.sh} found changed
  local -x GIT_NO_REPLACE_OBJECTS=1
  [ -n "$LANE_COMMIT" ] || return 0
  found=$(deadline 60s git -C "$top" rev-parse --verify --quiet 'HEAD^{commit}' 2> /dev/null) || found=
  changed=$(commit_changes "$top") || changed="the checkout's status or index does not read"
  [ "$found" != "$LANE_COMMIT" ] || [ -n "$changed" ] || return 0
  rm -f -- "$EVIDENCE/commit.txt" || true
  fail "the checkout left the commit the lane started on, $LANE_COMMIT: HEAD names ${found:-no commit}${changed:+, and $changed}; the run's evidence is of no one commit"
}

# The words of pkg-config's answer to a query over the selected install's metadata alone, one a line. The word
# `answer` of the tool `native-install` starts pkg-config and holds the answer to the table of
# crates/kestrike-tools/src/tools/native_install/reader.rs, by which the crate's build takes the same words; it prints one line that
# names the query and exits 1 for a query outside that file's lists, for one that fails and for an answer
# outside the table.
native_pc() {
  bash scripts/tool.sh native-install answer "$SPDK_PKG_CONFIG_PATH" "$@"
}

pins() {
  local header spdk dpdk
  [[ :${SPDK_PKG_CONFIG_PATH-}: != *:[!/]* ]] \
    || fail "SPDK_PKG_CONFIG_PATH is \`${SPDK_PKG_CONFIG_PATH-}\`; each of its entries must be an absolute path"
  target_dir
  # SPDK installs its headers under the bundled DPDK's prefix, and only
  # libdpdk's metadata names the include directory.
  native_pc --print-errors --exists libdpdk 2>"$EVIDENCE/pkg-config.txt" \
    || fail "DPDK metadata unavailable in $SPDK_PKG_CONFIG_PATH: $(cat "$EVIDENCE/pkg-config.txt")"
  INCLUDEDIR=$(native_pc --variable=includedir libdpdk 2>"$EVIDENCE/pkg-config.txt") \
    || fail "DPDK pkg-config: $(cat "$EVIDENCE/pkg-config.txt")"
  header=$INCLUDEDIR/spdk/version.h
  spdk=$(awk '$1 == "#define" && $2 ~ /^SPDK_VERSION_(MAJOR|MINOR|PATCH)$/ {print $3}' "$header" 2>&1 \
    | paste -sd.) || fail "SPDK header: $spdk"
  dpdk=$(native_pc --modversion libdpdk 2>&1) \
    || fail "DPDK pkg-config: $dpdk"
  [ "$spdk" = "$SPDK_VERSION" ] || fail "SPDK $spdk, pinned $SPDK_VERSION"
  [ "$dpdk" = "$DPDK_VERSION" ] || fail "DPDK $dpdk, pinned $DPDK_VERSION"
  toolchain_pins
  PINS=("- SPDK $spdk at $SPDK_COMMIT; DPDK $dpdk at $DPDK_COMMIT"
    "- SPDK_PKG_CONFIG_PATH $SPDK_PKG_CONFIG_PATH; bindings crates/spdk-sys/src/generated"
    "${TOOLCHAIN_PINS[@]}")
}

toolchain_pins() {
  target_dir
  TOOLCHAIN_PINS=("- $(rustc "+$STABLE" --version); $(rustc "+$NIGHTLY" --version)"
    "- $("${STABLE_CARGO[@]}" fuzz --version); host $(uname -srm); CPU $CPU"
    "- host and toolchain key $CACHE_KEY")
}

toolchains() {
  rustup toolchain install "$STABLE" --profile minimal --component rustfmt,clippy \
    && rustup toolchain install "$NIGHTLY" --profile minimal --component miri,rust-src \
    && { [ "$("${STABLE_CARGO[@]}" fuzz --version 2>/dev/null)" = "cargo-fuzz $CARGO_FUZZ" ] \
      || "${STABLE_CARGO[@]}" install cargo-fuzz --version "$CARGO_FUZZ" --locked; }
}

# The host CPU keys the target cache: `model name` identifies it on x86, and
# on AArch64 the first core's `CPU implementer` and `CPU part` identify it.
# The checkout keys it as well. Cargo ties a built unit to its sources by file
# times and not by the checkout's path, so in one directory for two checkouts it
# takes the units of the one for the other wherever the other's files are older.
# The inode and the birth time of the checkout's top tell a checkout from
# another that stood at its path before. They are those of the directory that
# the path leads to, so a link to a checkout gives the checkout's own name. A
# file system that keeps no birth time gives 0 for it.
# An inherited CARGO_BUILD_BUILD_DIR would place the units of every checkout in
# one directory all the same. With it unset Cargo builds them in the target
# directory, unless a configuration file names another place.
target_dir() {
  local top=${LAUNCHER%/scripts/tool.sh}
  CPU=$(awk -F': ' '/^model name/ {name = $2; exit}
    /^CPU implementer/ && implementer == "" {implementer = $2}
    /^CPU part/ && part == "" {part = $2}
    END {print name != "" ? name : implementer != "" && part != "" ? "implementer " implementer " part " part : ""}' \
    /proc/cpuinfo)
  [ -n "$CPU" ] || fail "/proc/cpuinfo names no CPU model"
  CACHE_KEY=$(printf '%s %s' "$CPU" "$STABLE" | sha256sum | cut -c1-16)
  CHECKOUT_KEY=$({ realpath -- "$top" && stat -L -c '%i %W' -- "$top"; } | sha256sum | cut -c1-16)
  unset -v CARGO_BUILD_BUILD_DIR
  export CARGO_TARGET_DIR="$HOME/.cache/kestrike-target/$CACHE_KEY-$CHECKOUT_KEY${1:+-$1}"
}

# Runs a command with its output in the evidence file of the step's name. Behind the command it writes one line to
# the lane's output, which a job's log keeps: the step's name and the whole seconds the command took, and where
# the command is `deadline`, the limit it ran under. A deadline holds a multiple of its step's measured run on the
# runner class that runs the lane, and these lines are that measure for the runner of the job. A command that
# fails states its seconds ahead of the last lines of its file.
step() {
  local name=$1 code=0 began=$SECONDS limit= log= clobber=-C
  shift
  if [ "$1" = deadline ]; then
    limit=$2
    [ "$limit" != --drain ] || limit=$3
  fi
  # Unlinking the old log preserves its contents at any other hard links. `noclobber` protects any regular file
  # that appears at the log path before the open.
  [[ $- == *C* ]] || clobber=+C
  [ "$clobber" = -C ] || [ -L "$EVIDENCE/$name.txt" ] || [ ! -f "$EVIDENCE/$name.txt" ] \
    || (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE/$name.txt") 2> /dev/null || :
  if [ ! -e "$EVIDENCE/$name.txt" ] && [ ! -L "$EVIDENCE/$name.txt" ]; then
    set -C
    { exec {log}> "$EVIDENCE/$name.txt"; } 2> /dev/null || log=
    set "$clobber"
  fi
  if [ -n "$log" ]; then
    "$@" >&"$log" 2>&1 {log}>&- || code=$?
  else
    code=1
  fi
  echo "$name took $((SECONDS - began)) s${limit:+ of its $limit deadline}"
  [ "$code" -eq 0 ] || {
    if [ "$code" -eq 124 ]; then
      (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE/exit.txt" && set -C && printf '124\n' > "$EVIDENCE/exit.txt") \
        || echo "$name: the lane could not replace exit.txt in the evidence with the step's 124"
    fi
    if [ -z "$log" ] || [ -L "$EVIDENCE/$name.txt" ]; then
      echo "$name: $name.txt in the evidence is a link or a file this step did not create; the lane prints none of its lines"
    elif [ ! -f "/proc/self/fd/$log" ]; then
      echo "$name: the log this step opened is not a regular file; the lane prints none of its lines"
    else
      tail -n 40 "/proc/self/fd/$log" || echo "$name: the lane could not read the log it opened"
    fi
    case " $* " in
      *" PEAK_RSS_RECORD=$EVIDENCE/$name-peak.txt "*) compiler_bound --failed "$name" ;;
    esac
    fail "$name failed; see $name.txt in the evidence"
  }
  exec {log}>&-
}

# Records the selected install's identities: the compilers its archives name,
# its configure record, the hash of every archive and the install record its
# target, sanitizer and flags select, with the generated output the record
# names. The compile evidence covers this host's architecture alone. Leaves
# the selection in NATIVE_RECORD, NATIVE_OUTPUT, NATIVE_SANITIZER,
# NATIVE_COMPILERS, NATIVE_CONFIGURE, NATIVE_ARCHIVES, NATIVE_LIBDIR and
# NATIVE_LINEAGE: the record's sha256 when it carries the controlled build's
# lineage, `unrecorded` otherwise. native_identity appends NATIVE_LINEAGE to PINS.
native_identity() {
  local includedir=$INCLUDEDIR libdir flags cflags libs roots line normalized sanitizer stored records=() output compilers archives
  local configure_sha configure_keys measured lineage installs targets=() forms i status=0 found=0 linked nuls rows
  local returned=0
  # `line` below joins the install's flags by the first byte of IFS. Under a value a start-up file left, as a
  # comma, the lane would compare a line of another form than the crate's build writes and select a record of
  # that form, which the build matches with no install. The function joins under a value of its own.
  local IFS=$' \t\n'
  libdir=$(native_pc --variable=libdir libdpdk 2>"$EVIDENCE/pkg-config.txt") \
    || fail "DPDK pkg-config: $(cat "$EVIDENCE/pkg-config.txt")"
  flags=$(native_pc --cflags libdpdk spdk_nvme spdk_env_dpdk 2>"$EVIDENCE/pkg-config.txt") \
    || fail "native pkg-config: $(cat "$EVIDENCE/pkg-config.txt")"
  mapfile -t cflags <<<"$flags"
  [ "${cflags[0]}" = "-I$includedir" ] \
    || fail "the install's flags open with ${cflags[0]}, not its include root -I$includedir"
  roots=$(printf '%s\n' "${cflags[@]}" | grep -cxF -- "-I$includedir")
  [ "$roots" -eq 1 ] || fail "the install's flags name its include root -I$includedir $roots times"
  # The -lasan rule crates/spdk-sys/native/select.rs (sanitizer) reads an
  # ASan install by: the word is one of libdpdk's static libraries, a whole line of the answer. The test is a
  # pattern of the shell over the answer between two line feeds: it starts no process, so the answer alone
  # decides it.
  libs=$(native_pc --static --libs libdpdk 2>"$EVIDENCE/pkg-config.txt") \
    || fail "DPDK link metadata: $(cat "$EVIDENCE/pkg-config.txt")"
  sanitizer=
  [[ $'\n'"$libs"$'\n' != *$'\n'-lasan$'\n'* ]] || sanitizer=address
  # The line crates/spdk-sys/native/select.rs (flags_line) selects by, with
  # the install's include root normalized as that module normalizes it.
  line="Target: $(uname -m)-unknown-linux-gnu.${sanitizer:+ Sanitizer: $sanitizer.} Flags: ${cflags[*]} -Inative"
  installs=(crates/spdk-sys/src/generated/installs/*)
  # The target line of each record, one a line and empty for a record that holds none, as the word `target-line`
  # of the tool `native-install` reads it from the record's stored bytes. The crate's build refuses every record
  # for one whose target line is other than words of the answers' bytes parted by single spaces
  # (crates/spdk-sys/native/select.rs, spaced), and the word refuses such a record by its path, so the lane ends
  # here where a build would end for that line. The word judges a target line that is present: for a record
  # that holds none it gives an empty line, which the lane reads as the record of another install, where the
  # build refuses the record. It reads a record as the word `named-output` does, a regular file of at most 1 MiB
  # that is no link, so the lane ends here at a linked record, which the build follows. Of a record it reads, the
  # word judges the encoding and the target line and no other line: the build also refuses every record for one
  # that holds no `Header digest: ` line, an `Output: ` value of another form or a lineage outside its form, and
  # for such a record the lane ends at its build step, behind this function.
  stored=$(bash scripts/tool.sh native-install target-line "${installs[@]}" 2>"$EVIDENCE/pkg-config.txt") \
    || fail "an install record's target line: $(cat "$EVIDENCE/pkg-config.txt")"
  mapfile -t targets <<<"$stored"
  normalized=$(crates/spdk-sys/native/install.sh normalize "$line" "${targets[@]}") \
    || fail "normalizing the install records' target lines failed"
  mapfile -t forms <<<"$normalized"
  for i in "${!installs[@]}"; do
    [ "${forms[i + 1]:-}" != "${forms[0]}" ] || records+=("${installs[i]}")
  done
  [ "${#records[@]}" -eq 1 ] || fail "${#records[@]} install records name \`$line\`"
  nuls=$(LC_ALL=C tr -cd '\0' < "${records[0]}" | wc -c) || fail "reading ${records[0]} failed"
  [ "$nuls" -eq 0 ] || fail "${records[0]} holds a NUL byte; an install record is text"
  # The crate's build and the word `target-line` take a record's `Target: `, `Header digest: ` and `Output: `
  # fields from lines that a line feed ends. The qualified envelope's reader
  # (crates/kestrike-tools/src/qualified_envelope/records.rs) reads a carriage return as a line's end as well, so
  # one of those fields behind a carriage return that no line feed follows is a field to that reader alone, and
  # its value would stand in qualified.json where the build compares the record's own line.
  grep -qaE $'\r(Target|Header digest|Output): ' "${records[0]}" || returned=$?
  case $returned in
    0) fail "${records[0]} holds a Target, Header digest or Output field behind a carriage return that ends no line; the crate's build reads no field there" ;;
    1) ;;
    *) fail "reading ${records[0]} failed" ;;
  esac
  # The output's name without the carriage return that ends its line in a record whose lines a carriage return
  # and a line feed end: the crate's build and the word `target-line` above read such a record, so the name is
  # the one the build takes. A carriage return at the end of a record that ends short of a line feed is dropped
  # as well, where the build refuses the record.
  output=$(sed -n 's/^Output: //p' "${records[0]}")
  output=${output%$'\r'}
  # The name is held to the form in which the crate's build takes it, 16 lowercase hexadecimal digits
  # (crates/spdk-sys/native/select.rs, recorded). An empty name, as a line `Output: ` that a carriage return and
  # a line feed end gives, would name the outputs directory itself, which stands.
  [[ $output =~ ^[0123456789abcdef]{16}$ ]] \
    || fail "${records[0]} names the output \`$output\`, which is no 16 lowercase hexadecimal digits"
  [ -d "crates/spdk-sys/src/generated/outputs/$output" ] \
    || fail "${records[0]} names the output $output, which crates/spdk-sys/src/generated/outputs lacks"
  measured=$(crates/spdk-sys/native/install.sh measure "$libdir" "$includedir" "$EVIDENCE" 2> "$EVIDENCE/measure.txt") \
    || fail "measuring the install: $(cat "$EVIDENCE/measure.txt")"
  compilers=$(sed -n 's/^Compilers: //p' <<<"$measured")
  configure_sha=$(sed -n 's/^Configure: //p' <<<"$measured")
  archives=$(sha256sum < "$EVIDENCE/native-archives.txt" | cut -c1-64)
  rows=$(sed -n '/^Archive: /p' <<<"$measured" && echo .) || fail "reading the Archive rows of the measure failed"
  rows=${rows%.}
  linked=$(printf %s "$rows" | sha256sum | cut -c1-64)
  grep -qaE $'(^|\r)(Build inputs|Compilers|Configure|Archive): ' "${records[0]}" || status=$?
  case $status in
    0) fail "${records[0]} holds a Build inputs, Compilers, Configure or Archive line, which measures one build; write its lineage again with crates/spdk-sys/native/install.sh record" ;;
    1) ;;
    *) fail "reading ${records[0]} failed" ;;
  esac
  lineage=$(grep -aoE $'(^|\r)(Source|Patches): [^\r]*' "${records[0]}") || found=$?
  case $found in
    0|1) ;;
    *) fail "reading ${records[0]} failed" ;;
  esac
  lineage=${lineage//$'\r'/}
  if [ -n "$lineage" ]; then
    lineage=$(LC_ALL=C sort <<<"$lineage")
    { echo "Source: SPDK $SPDK_COMMIT DPDK $DPDK_COMMIT"; sed -n '/^Patches: /p' <<<"$measured"; } \
      | LC_ALL=C sort > "$EVIDENCE/native-lineage.txt"
    [ "$lineage" = "$(cat "$EVIDENCE/native-lineage.txt")" ] \
      || fail "${records[0]} records a lineage this install does not measure (native-lineage.txt); a changed source or patch set needs a new controlled build record"
    NATIVE_LINEAGE=$(sha256sum < "${records[0]}" | cut -c1-64)
  else
    NATIVE_LINEAGE=unrecorded
  fi
  configure_keys=$(grep -E 'SPDK_CONFIG_ARCH|RTE_MACHINE' "$EVIDENCE/native-configure.txt" | paste -sd';')
  NATIVE_RECORD=${records[0]} NATIVE_OUTPUT=crates/spdk-sys/src/generated/outputs/$output
  NATIVE_SANITIZER=$sanitizer NATIVE_COMPILERS=$compilers NATIVE_LIBDIR=$libdir
  NATIVE_CONFIGURE=$configure_sha NATIVE_ARCHIVES=$archives
  # crates/spdk-sys/build.rs reruns on a change of this value.
  export SPDK_SYS_ARCHIVES=$linked
  # crates/spdk-sys/build.rs checks each linked archive copy against its row in SPDK_SYS_ARCHIVE_ROWS.
  export SPDK_SYS_ARCHIVE_ROWS=$rows
  PINS+=("- install record ${records[0]} lineage $NATIVE_LINEAGE")
  {
    echo "- selected install $includedir; record ${records[0]} with generated crates/spdk-sys/src/generated/outputs/$output for \`$line\`"
    echo "- install compilers $compilers"
    echo "- install configure settings $configure_sha: $configure_keys"
    echo "- install archives $(wc -l < "$EVIDENCE/native-archives.txt") with sha256 $archives (native-archives.txt)"
    echo "- install record lineage $NATIVE_LINEAGE"
    echo "- compiling here is evidence for $(uname -m) alone; every other architecture's directory needs a receipt from its own host"
    echo "- the one-copy registry check scans library names in the process map; renamed, shared or static duplicates are outside its evidence"
  } > "$EVIDENCE/native.txt"
}

preflight() {
  local listed modules
  commit_record
  pins
  native_identity
  modules=$(bash scripts/tool.sh lane-read loom-modules)
  echo "loom-modules=$modules" >> "${GITHUB_OUTPUT:-/dev/null}"
  summary "### Native pins" "${PINS[@]}" "$(cat "$EVIDENCE/native.txt")" "- Loom modules $modules"
  step registry-list "${STABLE_CARGO[@]}" test --locked -p spdk-sys --lib registry_tests -- --list
  listed=$(grep -c ': test$' "$EVIDENCE/registry-list.txt" || true)
  [ "$listed" -eq "$REGISTRY_TESTS" ] || fail "$listed registry tests listed, declared $REGISTRY_TESTS"
  step registry-run deadline 20m \
    "${STABLE_CARGO[@]}" test --locked -p spdk-sys --lib registry_tests --no-fail-fast
  grep -Eq "^test result: ok\. $REGISTRY_TESTS passed; 0 failed; 0 ignored;" \
    "$EVIDENCE/registry-run.txt" || fail "the $REGISTRY_TESTS registry tests did not all pass"
  summary "- the $REGISTRY_TESTS device-free registry tests passed; no hardware qualification is claimed"
}

listings() {
  step list "${LIST[@]}" -- --list
  step ignored "${LIST[@]}" -- --list --ignored
  bash scripts/tool.sh select-tests listing "$@" --list "$EVIDENCE/list.txt" \
    --ignored "$EVIDENCE/ignored.txt" > "$EVIDENCE/selection.json"
}

# Runs RUN, the lane's suite, under its watchdog, records its exit status and judges what it printed. The suite's
# standard output and error are a pipe, and a copier of the lane's own, outside the suite's process group, writes
# what arrives into run.txt. No process of the suite holds a descriptor of that file, so through the streams it
# inherits a process of the suite adds to run.txt by printing and neither truncates the file nor writes over a line
# that stands in it. The file opened by its name is the hold's to refuse, in a lane that has one. The pipe is this
# shell's standard output while the suite runs, and the shell prints nothing there: run.txt holds what the suite
# printed and no line of the lane's, and the watchdog's line goes to the lane's standard error. The copier ends
# when the last holder of the pipe has closed it, and the lane waits for that end ahead of the judge, so run.txt
# holds the tail of a suite its watchdog stopped. The copier holds one end of a second pipe on its descriptor 3
# until it ends, and the lane reads the other: a process that outlives the suite with the suite's pipe open holds
# the lane 30 seconds, after which the lane kills the copier, says so on standard error and judges what the suite
# had printed by then. A copier that ended at anything but the pipe's end, on a signal or a failed write, fails the
# lane: run.txt may lack lines the suite printed. Behind the suite the lane writes one line to its own output, which
# a job's log keeps: the whole seconds from the suite's start to its end, or to the end of its stop at the watchdog,
# and the watchdog it ran under, as `step` writes a step's. A watchdog holds a multiple of its suite's measured run
# on the runner class that runs the lane, and that line is the measure for the runner of the job.
# The lane clears `$EVIDENCE/*.outcomes` so the judge reads only records from this run.
judge() {
  local -
  local watchdog=$1 code copier out ended waited began=$SECONDS unwritten=
  shift
  code=0 waited=0
  (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE"/{run.txt,exit.txt,report.json} "$EVIDENCE"/*.outcomes) \
    || fail "the lane could not unlink run.txt, exit.txt, report.json or an outcome record in the evidence and starts no suite"
  coproc COPY { set -C; exec cat 3>&1 > "$EVIDENCE/run.txt"; }
  copier=$COPY_PID
  exec {out}>&"${COPY[1]-}"- {ended}<&"${COPY[0]-}"-
  deadline "$watchdog" bash -c 'exec "$@" 2>&1' bash "${RUN[@]}" >&"$out" || code=$?
  (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE/exit.txt" && set -C && printf '%s\n' "$code" > "$EVIDENCE/exit.txt") \
    || unwritten=1
  echo "suite took $((SECONDS - began)) s of its $watchdog watchdog"
  exec {out}>&-
  read -r -t 30 -u "$ended" || waited=$?
  exec {ended}<&-
  if [ "$waited" -gt 128 ]; then
    echo "judge: a process holds the suite's output open 30 seconds after the suite ended; run.txt holds what the suite printed until now" >&2
    if kill -KILL '%?COPY' 2>/dev/null; then
      wait "$copier" 2>/dev/null || true
    else
      echo "judge: the signal KILL to the job %?COPY, which the shell holds under the ID $copier, failed: the lane waits for no end of that job" >&2
    fi
  else
    wait "$copier" || fail "the copy of the suite's output ended $? ahead of the output's end; run.txt may lack lines the suite printed"
  fi
  [ -z "$unwritten" ] || fail "the lane could not replace exit.txt in the evidence with the suite's code $code"
  commit_check
  (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE/report.json") \
    || fail "the lane could not unlink report.json in the evidence ahead of the selection judge"
  set -C
  bash scripts/tool.sh select-tests run "$@" --list "$EVIDENCE/list.txt" \
    --ignored "$EVIDENCE/ignored.txt" --output "$EVIDENCE/run.txt" --exit "$code" \
    > "$EVIDENCE/report.json"
}

# Sets RUNNER to the variable that names Cargo's target runner for the pinned stable's host target, and BUILT to the
# checkout-relative path of the tools' binary that the launcher builds for that host. A caller runs
# `runner_variable` as a plain command: in a command substitution its `fail` would end the subshell alone, and the
# caller's ERR trap would write its own line over the reason.
runner_variable() {
  local host upper
  host=$(rustc "+$STABLE" -vV | sed -n 's/^host: //p')
  [ -n "$host" ] || fail "rustc +$STABLE -vV names no host target"
  case $host in
    *[!abcdefghijklmnopqrstuvwxyz0123456789_-]*)
      fail "rustc +$STABLE -vV names a host target of another form than lowercase letters, digits, \`_\` and \`-\`: $(printf '%q' "$host")"
      ;;
  esac
  BUILT=target/tools/$host/debug/kestrike-tools
  # Cargo reads the runner from a variable named in ASCII capitals, and `${host^^}` follows the caller's locale,
  # so the case change runs in the C locale.
  upper=$(unset LC_ALL && LC_ALL=C && printf '%s' "${host^^}")
  [ -n "$upper" ] || fail "the host target $host has no upper-case form in the C locale, so Cargo's runner variable has no name"
  RUNNER=CARGO_TARGET_${upper//-/_}_RUNNER
}

# Sets HELD to the variable that has the peak runner start each test binary in a Landlock domain where no file under
# EVIDENCE opens for a change and no name there changes, and says so in the summary, where this host's kernel offers
# such a domain. A test process then opens no file under EVIDENCE for a change, and the standard output and error it
# starts with are no file there: they are the pipe `judge` copies into run.txt, so a test process changes no line that
# stands in that file. The checkout's other files stay the suite's to write, the scripts this lane runs after it and
# the tools' binary and sources among them. A process of the domain mounts nothing, which `unheld_case` answers for the cases of MOUNT_CASE. A held
# process makes no entry directly in a directory above EVIDENCE, the home directory among them where the checkout is
# below it, and the bind, SPDK connect and soak tests make their state below `~/.tmp` on first use. The measurement
# cell's tests use `~/.tmp` for scratch when both the temporary directory and the executable's directory fail to
# yield a usable scratch root. The lane therefore
# makes that directory first, private as `prepare_state_dir` makes a parent. The tools' launcher builds below `target`
# at the checkout's top, where the lane runs, so the lane makes that directory before the suite. Where the kernel
# refuses, or the probe has not answered in 30 seconds, HELD is empty, the reason goes to standard error, and the test
# binaries run as the lane's own processes do, EVIDENCE theirs to write.
suite_hold() {
  HELD=()
  if deadline 30s bash scripts/tool.sh peak-rss holds "$EVIDENCE"; then
    HELD=(PEAK_RSS_HOLD="$EVIDENCE")
    [ -z "${HOME:-}" ] || mkdir -p -m 700 "$HOME/.tmp"
    [ -e target ] || [ -L target ] || mkdir target || [ -d target ]
    summary "- each test binary of the suite starts in a Landlock domain where it opens no file under $EVIDENCE"\
" to change it, changes no name there and mounts nothing. Its standard output and error are a pipe this lane"\
" copies into run.txt, so it holds no descriptor of that file. It writes the files outside $EVIDENCE that its user"\
" may write, this lane's scripts among them"
  fi
}

# Prints one line for each regular file that stands under EVIDENCE, in the byte order of the paths: the file's
# SHA-256 and its path from EVIDENCE. `unheld.txt` at the top of EVIDENCE has no line: it is the file `unheld_case`'s
# step writes. A link is no regular file, so a file moved aside with a link left at its name has no line either.
standing() {
  (cd "$EVIDENCE" && find . -type f ! -path ./unheld.txt -print0 | LC_ALL=C sort -z | xargs -0 -r sha256sum)
}

# Runs the cases of MOUNT_CASE outside the hold, through no runner, in one command, and requires of a new
# unheld.txt, once for each case, its passing line and its `body ran` line, so the lane checks each case's body
# wherever this host mounts. The command sets KESTRIKE_REQUIRE_BODY, under which a `not run` path of a case fails
# the case, and passes `--show-output`, which prints what a passing case wrote: a case of the list prints
# `body ran <case>` once its child has returned from its body through no `not run` path. The lane fails with the
# gap `lane-read unheld` prints for MOUNT_CASE, for a case's two lines or for the count where unheld.txt holds a
# further outcome or body line, and with the command's exit status where it is other than 0. Where the suite
# runs held, the suite's own run of each case passes without its body; where it runs unheld the suite repeats this
# run, and the lane makes it all the same: the workspace receipt requires unheld.txt of every completed lane, and
# the tool `verify-receipts credit` reads each case's passing line there again, so no evidence stands for a suite
# that ran unheld by lacking the file. The command builds nothing: the lane's build steps built the workspace's
# test binaries, and each but the library's selects no case. The command starts each of those binaries outside the
# hold, EVIDENCE theirs to write, so it stands ahead of the suite: run.txt, report.json, exit.txt and peak-rss.txt
# do not stand yet, the suite writes them afterwards, and unheld.txt stands under the hold from the suite's start.
# The lane removes what stands at unheld.txt ahead of the command, so the file is this run's and a link left at
# the name leads the output nowhere. Other files stand by then: pins.txt, which the receipt binds, the output and
# the peak record of each earlier step, and the listings, list.txt, ignored.txt and selection.json, of which the
# credit reads the first two. The lane takes the digest of every regular file that stands under EVIDENCE ahead of
# the command, `standing`'s lines, fails where a listing has none, and fails where one of those lines does not
# stand behind the command, with the files' names: the run changed the file, removed it or put something else at
# its name. So the run leaves each file as the step that wrote it left it. A file the run makes at a new name fails
# nothing: no later step reads one, and the suite writes its own files over what stands at their names. The
# comparison reads the lines behind the run by the name of their input and not by a count of lines, so a run that
# left no regular file to list fails every line.
# The command excludes `kestrike-c`: that crate's library is no test target of `test --workspace`, and `--lib` names
# its unit-test executable all the same, which no build step built.
unheld_case() {
  local -
  local listed changed name gap code=0 began=$SECONDS log made= opened= linked= shown= mask
  listed=$(standing)
  for name in list.txt ignored.txt selection.json; do
    [[ $'\n'"$listed"$'\n' =~ $'\n'[0-9a-f]{64}"  ./$name"$'\n' ]] \
      || fail "the listings are not in the evidence ahead of the run of the cases that mount outside the hold"
  done
  rm -f "$EVIDENCE/unheld.txt"
  set -o noclobber
  mask=$(umask)
  made=$(mktemp -u "$EVIDENCE/unheld.txt.XXXXXXXXXX" 2> /dev/null) && [[ ! -e $made && ! -L $made ]] && {
    umask 077
    { exec {log}> "$made"; } 2> /dev/null && [ -f "/proc/self/fd/$log" ] && [ ! -s "/proc/self/fd/$log" ] && opened=1
    umask "$mask"
  }
  [ -n "$opened" ] && ln -LT -- "/proc/self/fd/$log" "$EVIDENCE/unheld.txt" 2> /dev/null && linked=1
  [ -z "$opened" ] || [ ! "$made" -ef "/proc/self/fd/$log" ] || rm -f -- "$made"
  [ -n "$linked" ] \
    || fail "the lane could not open unheld.txt in the evidence for the run of the cases that mount outside the hold"
  deadline 60s env KESTRIKE_REQUIRE_BODY=1 "${STABLE_CARGO[@]}" test --locked --workspace --lib --test tools \
    --exclude kestrike-c -- --exact "${MOUNT_CASE[@]}" --show-output >&"$log" 2>&1 {log}>&- || code=$?
  echo "unheld took $((SECONDS - began)) s of its 60s deadline"
  [ "$code" -ne 124 ] || { rm -f -- "$EVIDENCE/exit.txt"; printf '124\n' > "$EVIDENCE/exit.txt"; }
  changed=$(awk 'FILENAME == ARGV[1] { behind[$0]; next }
    !($0 in behind) { sub(/^[^ ]+  \.\//, ""); printf "%s%s", sep, $0; sep = ", " }' \
    <(standing 2>&1) <(printf '%s\n' "$listed"))
  [ -z "$changed" ] \
    || fail "the run of the cases that mount outside the hold changed, removed or replaced $changed in the evidence"
  if [ -L "$EVIDENCE/unheld.txt" ] || [ ! "$EVIDENCE/unheld.txt" -ef "/proc/self/fd/$log" ]; then
    shown="unheld.txt in the evidence is a link or a file this step did not create"
  fi
  [ -z "$shown" ] || {
    echo "unheld: $shown; the lane prints none of its lines"
    fail "$shown, in a run that exited $code; see unheld.txt in the evidence"
  }
  # A command substitution drops each NUL and every trailing line feed, so `tr` marks a NUL and the sentinel `.`
  # keeps the record's last bytes for the match.
  MOUNT_LOG_SHA256=$(sha256sum < "/proc/self/fd/$log" | LC_ALL=C tr '\000' '?' && printf .) \
    && [[ $MOUNT_LOG_SHA256 =~ ^([0-9a-f]{64})\ \ -$'\n'\.$ ]] \
    || fail "the lane could not take the digest of unheld.txt, in a run that exited $code; see unheld.txt in the evidence"
  MOUNT_LOG_SHA256=${BASH_REMATCH[1]}
  gap=$(bash scripts/tool.sh lane-read unheld "/proc/self/fd/$log") || {
    tail -n 40 "/proc/self/fd/$log" || echo "unheld: the lane could not read the log it opened"
    fail "${gap:-the tool lane-read did not read unheld.txt}, in a run that exited $code; see unheld.txt in the evidence"
  }
  [ "$code" -eq 0 ] || {
    tail -n 40 "/proc/self/fd/$log" || echo "unheld: the lane could not read the log it opened"
    fail "the run of the cases that mount outside the hold exited $code; see unheld.txt in the evidence"
  }
  [ ! -L "$EVIDENCE/unheld.txt" ] && [ "$EVIDENCE/unheld.txt" -ef "/proc/self/fd/$log" ] \
    || fail "unheld.txt in the evidence is a link or a file this step did not create, behind the read of the run's lines"
  exec {log}>&-
  for name in "${MOUNT_CASE[@]}"; do
    summary "- $name, a case that mounts, ran its body outside the hold, through no runner, and passed"
  done
}

# `unheld_kept` checks the hash of `$EVIDENCE/unheld.txt` against the hash `unheld_case` took through its open log
# descriptor before `lane-read unheld`.
unheld_kept() {
  local -
  set -o noclobber
  bash scripts/tool.sh lane-read unheld-kept "$EVIDENCE/unheld.txt" "$MOUNT_LOG_SHA256" \
    || fail "unheld.txt in the evidence holds other bytes than the log the lane read for the run of the cases that mount outside the hold"
}

peak_bound() {
  local process verdict
  [ "${#UNIT_TEST_PROCESSES[@]}" -gt 0 ] || fail "scripts/rust-lane.sh lists no test process in UNIT_TEST_PROCESSES"
  for process in "${UNIT_TEST_PROCESSES[@]}"; do
    verdict=$(bash scripts/tool.sh peak-rss own "$EVIDENCE/peak-rss.txt" "$process" "$LIBRARY_PEAK_MIB" \
      "$LIBRARY_TREE_PEAK_MIB") || fail "$verdict"
    summary "- $verdict"
  done
}

# Reads the record each of the named build steps left through the peak runner, which holds the largest resident set
# among the step's Cargo and the processes it waited for, its compilers, and writes each step's figure to the
# lane's output, where a job's log keeps it, and to the summary. On two Cargo jobs, the workflow's count, it fails
# the lane at the first step whose figure is above
# COMPILER_PEAK_MIB or whose record holds no row. On another count the compilers hold other peaks, more on more
# jobs, so the lane states the figure beside the count and goes on. A step that found its units built compiled
# nothing, and its figure is Cargo's own.
compiler_bound() {
  local name verdict failed= limited=()
  [ "${1-}" != --failed ] || { failed=1 && shift && limited=(timeout 30s); }
  for name in "$@"; do
    if verdict=$("${limited[@]}" bash scripts/tool.sh peak-rss check "$EVIDENCE/$name-peak.txt" cargo "$COMPILER_PEAK_MIB" \
      "the largest process of the $name step,"); then
      :
    elif [ -n "$failed" ] && [ -z "$verdict" ]; then
      verdict="the peak record of the $name step gave no verdict inside 30 s"
    elif [ "${CARGO_BUILD_JOBS:-}" = 2 ]; then
      [[ $verdict != *' above its bound of '* ]] || verdict="$verdict; $COMPILER_REMEDY"
      [ -n "$failed" ] || fail "$verdict"
    else
      verdict="$verdict; the bound is judged on two Cargo jobs, and this build ran on ${CARGO_BUILD_JOBS:-a count Cargo chose}"
    fi
    echo "$verdict"
    [ -n "$failed" ] || summary "- $verdict"
  done
}

# Writes `cargo tree`'s packages of a selection of `test --workspace`, each with the features the selection
# gives it, to `<name>-features.txt` and `<name>-target-features.txt` in the evidence: the whole selection under
# the name `workspace`, and under
# a build step's name the selection less the members that step excludes. Cargo gives a package the features
# that the members of a selection enable. Where an excluded member alone enables a feature of a package that a
# step's target reaches, the step builds that target under one hash and the suite needs it under another, so
# a later step compiles the target again beside its own compilers, two of the lane's largest in one build
# runner's memory. For a build step, `same_features` fails the lane ahead of every compile where a line of the
# step's listing is absent from the `workspace` listing of the same edges, with each such package and its
# features, and where
# the step's listing names no package. A package's line holds its name, `v` and its version, each note in
# parentheses and then its features in brackets, as `cargo tree` resolves the package for the host's target,
# and is read without the mark of a repeated package. Every other line of a listing counts for nothing: the
# empty line between two members' trees, and a line of Cargo's own, as the one it writes while it waits for
# the lock on the package cache. The `PACKAGE` pattern in `crates/kestrike-tools/src/tools/lane_read/listed.rs`
# defines which lines count as packages.
# A line identifies a package by its name, version and notes, so a step's line passes if any copy of that package in
# the `workspace` listing of the same edges has the line's features.
# `<name>-features.txt` lists package features across all dependency edges;
# `<name>-target-features.txt` lists them across normal and dev edges, with build and procedural-macro
# dependencies left out (`-e no-build,no-proc-macro`). Each of the six listings, two for each of the three
# selections, has a deadline of 5 s.
# The tool `lane-read other-features` makes the comparison and prints each step line the `workspace` listing lacks.
same_features() {
  local name=$1 kind differ
  local -a edges
  shift
  for kind in features target-features; do
    edges=()
    [ "$kind" = features ] || edges=(-e no-build,no-proc-macro)
    step "$name-$kind" deadline 5s "${STABLE_CARGO[@]}" tree --locked --workspace --prefix none \
      --format '{p} [{f}]' "${edges[@]}" "$@"
    [ "$name" != workspace ] || continue
    differ=$(bash scripts/tool.sh lane-read other-features "$EVIDENCE/workspace-$kind.txt" "$EVIDENCE/$name-$kind.txt") \
      || fail "the listing of $name's selection is not compared with the whole selection's: $differ; see $name-$kind.txt in the evidence"
    [ -z "$differ" ] \
      || fail "the selection of $name gives these packages other features than \`test --workspace\`: $differ; see $name-$kind.txt in the evidence, and name the features in a member the step keeps, or change the members it excludes"
  done
}

workspace() {
  local built library tools_library record began status=0 lab lab_flags lab_marker lab_cargo lab_cfg lab_line lab_guard lab_encoded
  local lab_case
  local lab_doc lab_rustdoc passed
  commit_record
  build_settings
  # Debug assertions and overflow checks keep their dev-profile defaults. The build override gives the units
  # that build scripts and procedural macros depend on the debug level of the ordinary units. At Cargo's default
  # such a unit takes the ordinary level only where the selection also holds it as an ordinary dependency, as
  # `test --workspace` holds `unicode-ident`, and level 0 elsewhere, as in a `--test NAME` selection. The hashes
  # of `proc-macro2`, `serde_derive`, `serde` and each target that takes them follow that unit's level, so with
  # one level in every selection `build` finds the three targets of the steps ahead of it built.
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  export CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=$CARGO_PROFILE_DEV_DEBUG
  # Incremental compilation is off, which lowers the peak memory of the compiler of the library's test target.
  # Cargo's dev profile takes 256 codegen units under incremental compilation and 16 without it, so the lane sets
  # the 256 it builds with. Both hold for every step, since Cargo builds a unit again where its profile differs.
  export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_CODEGEN_UNITS=256
  pins
  printf '%s\n' "${PINS[@]}" > "$EVIDENCE/pins.txt"
  step fmt deadline 3m "${STABLE_CARGO[@]}" fmt --all -- --check
  step check deadline 4m "${STABLE_CARGO[@]}" check --locked --workspace
  # The `kestrike-measure` target requires the `measure` feature. Any Clippy warning, including an unfulfilled
  # `expect`, fails the `measure` step. In posix mode bash refuses to import a function under the name of a
  # special builtin such as `unset`, and `unset -f` clears an inherited function `cargo`.
  step measure deadline 2m bash --posix -c '\unset -f cargo &&
    "$@" check --locked -p kestrike --features measure --bin kestrike-measure &&
    "$@" clippy --locked -p kestrike --features measure --bin kestrike-measure -- -D warnings' bash \
    "${STABLE_CARGO[@]}"
  began=$SECONDS
  deadline 1m bash scripts/tool.sh classify-atomics --help > "$EVIDENCE/classify-atomics-build.txt" 2>&1 \
    || status=$?
  echo "classify-atomics build took $((SECONDS - began)) s of its 1m deadline"
  [ "$status" -eq 0 ] \
    || fail "the classify-atomics tool did not build; see classify-atomics-build.txt in the evidence"
  step clippy deadline 39m "${STABLE_CARGO[@]}" clippy --locked --workspace --all-targets --jobs 1 -- -D warnings
  # The launcher built the tools' binary at the lane's first start of it, the check of the evidence directory at
  # the lane's opening, under no limit of the lane, so this step finds the binary built. Exit 0 says that the tool
  # `peak-rss` is registered and started and that its child `true` ended with 0.
  step tool deadline 1m env PEAK_RSS_RECORD=/dev/null bash scripts/tool.sh peak-rss run true
  # `check` and `clippy` link no test binary, so the build steps are the lane's first commands that compile and
  # link every test binary from an empty target directory.
  # The build steps name the listing's selection, `test --workspace`, so they build the units the listings and
  # the suite run. Listings reuse those artifacts. `--lib` selects the library test target of every member, so
  # `build-library` excludes each member whose absence keeps every unit of the selection a unit of
  # `test --workspace`. `campaign-monitor` and `kestrike-reconciler` stay in it: with either excluded, units
  # the kernel library depends on take other features and another hash. `build-library` so also builds those
  # two members' library test targets. The tools crate's tests enable `process` of `rustix`, which the kernel
  # library's tests reach through `quint-connect`, and the dev-dependencies of `campaign-monitor` name that
  # feature, so the step's selection has it with `kestrike-tools` excluded. `build-tools-library` names `--lib`
  # with `kestrike-tools` and `source-anchors` in its selection, whose dependencies give the tools crate's
  # packages their features, finds the kernel library's test target built and compiles the tools library's.
  # Both steps exclude `kestrike-c`, whose library is a shared object with `test = false`: `test --workspace`
  # builds no test target of that library, and `--lib` names its unit-test executable all the same, which would
  # link the native install once more for a target that holds no test.
  # A manifest change that makes an excluded member the only one to enable a feature of a package one of the
  # two selections holds moves that step's hashes, and a later step would compile the target again beside its
  # own compilers. `same_features` fails the lane ahead of the build steps where a selection's packages or
  # features differ from those of `test --workspace`. Each step's Cargo starts through
  # the peak runner, which records the step's largest process. `compiler_bound` enforces `COMPILER_PEAK_MIB`
  # when `CARGO_BUILD_JOBS` is `2`; at other job counts it reports the result.
  # A listing still compiles the workspace's doctests: rustdoc builds a crate's doctests each time it lists
  # them and keeps none, so no earlier step can leave them built. That compile is most of a listing: with the
  # workspace's 168 doctests a listing took 5.3 s and without them 0.5 s on an m8g.4xlarge aarch64 host
  # (Neoverse V2, 16 CPUs), 5.3 s again pinned to one CPU, at a peak under 0.5 GiB resident. Each listing has a
  # 1-minute deadline, about 11 times that runtime; reaching the deadline indicates a hang. On an aarch64 host
  # (Neoverse V2, 16 CPUs) at two Cargo jobs, the workflow's count for this lane's step, from an empty target
  # directory, in a cgroup with a runner service's four-CPU quota and 12 GiB memory maximum, each listing took
  # under 8 s. On an aarch64 host of 32 CPUs at two Cargo jobs, from an empty target directory, in such a cgroup
  # with no swap, `check` took 37 s and `clippy` on its one job 451 s. On such a host and in such a cgroup on
  # 2026-12-11 the seven build steps took 226 s, 444 s, 218 s, 281 s, 532 s, 534 s and 530 s, and their largest
  # processes read 5,939, 9,659, 7,292, 7,874, 10,394, 9,345 and 4,064 MiB.
  # Each of `same_features`' six listings has 5 s; in the lane's frame each of the three over every edge took
  # at most a second. On such a host
  # and in such a cgroup on 2026-12-11, on four test threads and from built test binaries, the suite took
  # 3,990 s: the `tools` test executable 1,595 s of them, the tools crate's library tests 676 s, the kernel
  # library's 382 s, the supervisor library's 376 s and `net_unit` 339 s. The `tools` executable alone took
  # 1,595 s, 1,607 s and 1,633 s in three runs.
  # At two Cargo jobs in such a cgroup on an aarch64 host of 16 CPUs (Neoverse V2), `fmt` took 25 s, and with the
  # binary already built the `tool` step took less than a second. The 60-second deadlines allow 2.4 times the
  # measured `fmt` runtime and more than 60 times the measured `tool` runtime.
  # The `build` step also prints Cargo's artifact messages, which name each unit's files whether the step compiled
  # the unit or found it built. The message of the kernel crate's library built outside `cfg(test)` names its
  # `.rlib`, and the dependency file rustc wrote for that unit stands beside it under the unit's name. The lookup
  # requires `lib` in the target's `kind`, as the lookup of `verus` does, so a build whose `kestrike` artifacts
  # all lack that kind gives a count of zero and fails the lane. Another lane of this checkout can build the same unit
  # into the target directory, so the lane copies the file into the evidence at once, with the time the check compares
  # with the sources' times; a build that lands between the `build` step's end and the copy is the window that
  # remains. The suite's run gets the copy's path as `WEAKEN_BUILD_RECORD`, the suite's hold preserves the copy
  # during test execution, and the case of the tools crate that runs `weaken-orderings check` on the checkout
  # passes it as `--record`. Where the
  # `build` step fails, the 40 lines `step` prints may hold message lines, and build.txt holds the compiler's errors.
  built=(bash scripts/tool.sh peak-rss run "${STABLE_CARGO[@]}" test --locked --workspace --no-run)
  library=(--exclude campaign-supervisor --exclude kept-threads --exclude kestrike-aws --exclude kestrike-c
    --exclude kestrike-tools --exclude sim-host --exclude source-anchors --exclude spdk-sys
    --exclude unit-test-attribute)
  tools_library=(--exclude campaign-supervisor --exclude kept-threads --exclude kestrike-aws --exclude kestrike-c
    --exclude sim-host --exclude spdk-sys --exclude unit-test-attribute)
  same_features workspace
  same_features build-library "${library[@]}"
  same_features build-tools-library "${tools_library[@]}"
  rm -f "$EVIDENCE/build-worker-peak.txt" "$EVIDENCE/build-net-peak.txt" "$EVIDENCE/build-failover-peak.txt" \
    "$EVIDENCE/build-storage-peak.txt" "$EVIDENCE/build-cell-peak.txt" "$EVIDENCE/build-library-peak.txt" \
    "$EVIDENCE/build-tools-library-peak.txt" "$EVIDENCE/build-peak.txt"
  step build-worker deadline 12m env PEAK_RSS_RECORD="$EVIDENCE/build-worker-peak.txt" "${built[@]}" --test sim_worker
  compiler_bound build-worker
  step build-net deadline 21m env PEAK_RSS_RECORD="$EVIDENCE/build-net-peak.txt" "${built[@]}" --test net_unit
  compiler_bound build-net
  step build-failover deadline 30m env PEAK_RSS_RECORD="$EVIDENCE/build-failover-peak.txt" "${built[@]}" --test failover_unit
  compiler_bound build-failover
  step build-storage deadline 20m env PEAK_RSS_RECORD="$EVIDENCE/build-storage-peak.txt" "${built[@]}" --test storage_unit
  compiler_bound build-storage
  step build-cell deadline 28m env PEAK_RSS_RECORD="$EVIDENCE/build-cell-peak.txt" "${built[@]}" --test cell_unit
  compiler_bound build-cell
  step build-library deadline 32m env PEAK_RSS_RECORD="$EVIDENCE/build-library-peak.txt" "${built[@]}" --lib \
    "${library[@]}"
  compiler_bound build-library
  step build-tools-library deadline 26m env PEAK_RSS_RECORD="$EVIDENCE/build-tools-library-peak.txt" "${built[@]}" \
    --lib "${tools_library[@]}"
  compiler_bound build-tools-library
  step build deadline 25m env PEAK_RSS_RECORD="$EVIDENCE/build-peak.txt" "${built[@]}" --message-format=json-render-diagnostics
  compiler_bound build
  record=$(bash scripts/tool.sh lane-read build-record "$EVIDENCE/build.txt") \
    || fail "the build step names no build record for the suite: $record; see build.txt in the evidence"
  cp -p --remove-destination "$record" "$EVIDENCE/build-record.d" \
    || fail "the build record $record was not copied into the evidence"
  summary "- the suite's run of \`weaken-orderings check\` on the checkout is given build-record.d in the evidence, a copy that keeps the time of the build record $record"
  record=$EVIDENCE/build-record.d
  LIST=(deadline 1m "${STABLE_CARGO[@]}" test --locked --workspace)
  listings --cfg ordinary
  unheld_case
  suite_hold
  # Cargo starts each test binary of the run through the tool peak-rss, whose `run` records the binary's peak
  # resident memory in peak-rss.txt. The launcher runs rustup, `rustc -vV` and a build under Cargo's lock on each
  # call, so the runner setting names `$BUILT`, the path relative to the checkout's root where the step tool and
  # the build steps left the tools' binary, and Cargo starts that binary directly at each test binary's start.
  # Cargo splits the runner value at whitespace and then resolves a program path that holds a slash against its
  # working directory, so `$BUILT` resolves even when the checkout path contains whitespace. A case of the suite
  # that starts the launcher can build the binary again between two test binaries; Cargo runs one test binary at
  # a time, so that build ends before Cargo starts the next one.
  # PEAK_RSS_OUTCOMES names EVIDENCE. For each test binary with libtest's harness, the runner passes a `--logfile`
  # path and copies that log to `<binary>.<runner's process ID>.outcomes` in EVIDENCE when the binary ends. The
  # judge reads those records under `--outcomes`.
  runner_variable
  RUN=(env "$RUNNER=$BUILT . peak-rss run" PEAK_RSS_RECORD="$EVIDENCE/peak-rss.txt" PEAK_RSS_OUTCOMES="$EVIDENCE"
    PEAK_RSS_THREADS=tools=8 WEAKEN_BUILD_RECORD="$record" "${HELD[@]}" "${STABLE_CARGO[@]}" test --locked --workspace --no-fail-fast)
  rm -f "$EVIDENCE/peak-rss.txt"
  judge 150m --cfg ordinary --outcomes "$EVIDENCE"
  # The census check runs after judge writes the suite's evidence, so a census break fails the lane
  # with the Rust evidence in place.
  step census deadline 1m bash scripts/tool.sh classify-atomics check
  peak_bound
  step campaign-perf deadline 2m env -u CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG -u CARGO_PROFILE_DEV_CODEGEN_UNITS -u CARGO_INCREMENTAL bash --posix -c '\unset -f cargo &&
    "$@" clippy --locked --manifest-path campaign-perf/bench/Cargo.toml --all-targets -- -D warnings &&
    "$@" test --locked --manifest-path campaign-perf/bench/Cargo.toml &&
    "$@" clippy --locked --manifest-path campaign-perf/bench/check/Cargo.toml --all-targets -- -D warnings &&
    "$@" test --locked --manifest-path campaign-perf/bench/check/Cargo.toml' bash \
    "${STABLE_CARGO[@]}"
  # The worker's protocol contract case links the supervisor's parser only under its own cfg, built in a
  # target directory of its own so the flag leaves the cache the later lanes reuse unchanged. That directory
  # holds nothing the lane's `build` step built, so where it is empty this step compiles the worker's
  # dependencies, the library and the worker, whose source is the crate's module tree under `cfg(test)`.
  # A run that selects no case exits 0, so the lane
  # also requires the case's passing line. The workspace receipt binds contract.txt, and credit requires the
  # same whole line there, as `contract_passed` of the tool `verify-receipts` reads it.
  step contract deadline 15m env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="--cfg protocol_contract" \
    CARGO_TARGET_DIR="$CARGO_TARGET_DIR-contract" "${STABLE_CARGO[@]}" test --locked -p kestrike --test sim_worker \
    -- --exact "$CONTRACT_CASE"
  grep -qxF "test $CONTRACT_CASE ... ok" "$EVIDENCE/contract.txt" \
    || fail "the protocol contract case $CONTRACT_CASE did not run and pass; see contract.txt in the evidence"
  # The lab step lints and tests the owner binary's package under the lab cfg, the build cfg under which the lab
  # constructors of the host gate and the standby gate compile. Each command of the step and of the lane case
  # behind it that builds takes the cfg from the step's one flags variable, in its own RUSTFLAGS with
  # CARGO_ENCODED_RUSTFLAGS unset or, for one refused build of the lane case, in its own CARGO_ENCODED_RUSTFLAGS;
  # each names the one package with `-p` and builds into a target
  # directory of the step's own, which CARGO_BUILD_BUILD_DIR names as well: Cargo writes a build's intermediate
  # units and its build lock into its build directory, which an inherited variable or a `build.build-dir` of a
  # configuration file would otherwise place elsewhere. So the step hands the cfg to no other command of the
  # lane, and no artifact a later
  # lane reuses holds it; a cfg that the lane's own environment carried would reach every command, and a command
  # that compiles the kernel crate then fails at that crate's lab guard unless the environment carries the guard's
  # marker as well. `-D warnings` stands in the same flags: Cargo gives them to every workspace unit of the
  # build, so a compiler warning in a lab item of the kernel crate fails the step. Clippy lints the package's
  # targets and the library of each workspace crate the package depends on, the kernel crate's among them, with
  # the lab items compiled; the kernel crate's test targets stand outside the build. A set RUSTFLAGS replaces the
  # flags of `.cargo/config.toml`, and the lab cfg is no exemption of the kernel crate's LSE guard, so on aarch64
  # the flags carry the `lse` target feature.
  # Behind its two commands the step runs a third, `lab-doc`: the kernel crate's documentation cases that hold the
  # lab items' `compile_fail` blocks. It stands behind an `env` of its own, which unsets both encoded forms,
  # carries the marker and gives the step's flags as RUSTFLAGS and as RUSTDOCFLAGS; it names the kernel crate's
  # package with `-p`, where the two name the owner binary's, and builds into the step's directory. It runs
  # behind the check of the lab cases and ahead of the lane case, whose refused builds leave the kernel library
  # to build again.
  # The third command runs the kernel crate's documentation cases whose
  # names hold `host::lab`, `lab_client` or `LabStop`: the `compile_fail` blocks of the lab door, of the lab
  # client and of the stop guard, which
  # compile in no other build. A block there that compiles fails its case and the step. The filter selects none
  # of the `compile_fail` doctests that name a lab constructor, which pass only where the cfg is unset, and the
  # pinned stable's rustdoc holds a block to its failure and not to its stated error code. A run that selects
  # no case exits 0, so the lane also
  # requires the passing line of each lab case and, of each entry of LAB_DOC_CASES, its count of passing lines.
  # The line ahead of the step states its flags, its package and its
  # target and build directory in the lane's output.
  # A second line there states the third command's flags, with both encoded forms unset, and the kernel crate's
  # package.
  # `docs/agents/ci.md` lists lane step durations measured on an aarch64 host.
  # Cargo builds the `kestrike` library and its development dependencies before running the `lab-doc` doctests.
  # The step's commands also carry the lab guard's marker, the one variable `lab_marker` assigns, in their `env`
  # prefix. The kernel crate's lab guard fails a build that received the lab cfg unless the build's environment
  # names the cfg's setter in that variable, and this step is the tree's one setter of both. The marker stands in
  # no flags variable, so a command that only inherits the step's flags carries none. The line ahead of the step
  # states the marker beside the flags. Each command's Cargo runs with CARGO_TERM_COLOR=never and
  # CARGO_TERM_PROGRESS_WHEN=never, so the tool `lane-probe` reads an error line as the compiler states it, at a
  # line's start, whatever the lane's own environment says of color and of progress.
  # The lane case of the guard stands behind the step's two commands, in the step's directory. `lab-owner` builds
  # the owner binary under the step's environment, as a setter's lab build makes it: without the package's
  # dev-dependencies, which give `lab-test`'s build other features of units the kernel library depends on, so
  # `lab-owner` compiles that library again. It and the four commands behind it each run through `step` under
  # `noclobber`, behind a removal of the log's name, so the open of a log follows no link left at that name and
  # truncates no file there; the step's two commands keep the open that every step of the lane has.
  # The step's third command, `lab-doc`, stands between those two and the lane case and keeps that open as well.
  # Each of the four commands behind `lab-owner` is the command of the tool `lane-probe`, which its step starts
  # under a deadline of one minute. The tool starts the command with its standard output at the null device, copies
  # the command's standard error to the step's log as it arrives, and exits 0 only where the command ended with the
  # status the lane gives and the first line of its standard error that starts with the prefix the lane gives is
  # the line the lane gives, whole and by its bytes, or, behind the word `pair`, is that line with a pair of
  # digests behind it. The tool reads that line from the command's pipe, so its
  # verdict rests on no file of the evidence. A probe that fails is a step that fails, with the tool's line last
  # in the step's log, and a probe that its deadline stopped leaves 124 in exit.txt, as every stopped step does.
  # `lab-line` starts the binary with an empty environment and no argument, and the lane requires exit status 2
  # and the lab line as the first line of the program's standard error: the prefix is empty,
  # which takes the first line. The lab line is the words the lane gives, which name the cfg and end with one
  # space and `patches=`, and behind them two digests of the native patch set, the linked install's and the build's,
  # as `{"install":H,"commit":H}`. The lane gives the tool the word `pair`: the tool holds the words by their bytes
  # and the pair to its form, with no space, each `H` 64 lowercase hexadecimal digits in double quotes and the
  # install's `null` where the build handed no digest of its install on, so the lane states no digest and holds
  # none to a value.
  # Cargo starts it: `run --quiet` under the step's environment finds the build
  # `lab-owner` made, links the binary at
  # its name again and hands that file to the target runner the command sets, `env -i nice -n 0`. `env -i` empties
  # the environment; `nice -n 0` changes nothing and stands between `env` and the path, since `env` reads a first
  # operand that holds `=` as an assignment. So the lane starts the file Cargo names for this run's build,
  # wherever a target triple of the lane's environment puts it. No other lane builds into the step's directory,
  # so no build puts another binary at that name between Cargo's link of this one and Cargo's start of the
  # program.
  # Three builds of the owner binary's package follow, each of which the guard must refuse: with the marker unset
  # and the step's flags in RUSTFLAGS, with the marker unset and the same flags in CARGO_ENCODED_RUSTFLAGS, whose
  # separator is the unit separator, and with the marker set to the empty string. The lane requires of each
  # Cargo's status for a build that failed, 101, and the build's own error line as the first error it states: the
  # line `env!` gives for an unset marker, and for the empty one the line of the assertion, which the compiler
  # states under E0080. The prefix is `error`, so the first line that states an error is compared: the compiler
  # also quotes the guard's source, which holds the message, under any error it reports at the item, and no
  # quoted line opens with `error`. A build that passed shows no refusal: it compiled the lab items, with no
  # setter named in
  # the command's environment, whatever a Cargo configuration of the host gave the compiler in the marker's
  # place. A build whose first
  # error is another one failed elsewhere. The binary is built first: a refused build leaves the kernel library
  # to build again in this run.
  # The lane expects the lab line's words and the guard's message as the sources hold them. It takes the cfg's name from
  # the word behind `--cfg ` at the head of the step's flags and the marker's name from the marker's assignment,
  # since the source rule and a case of the tools crate admit this script one occurrence of each name; another
  # case of that crate, the one of this lane case, holds the two texts to the words of the owner binary's lab line
  # and to the message in the gate's file.
  # The step's directory is the run's own. The lane makes it with `mktemp` under the checkout's `target`, where
  # the launcher builds the tools, and names it to each command of the step and of the lane case as Cargo's
  # target directory and as its build directory. A trap on the shell's exit removes it: at the lane's end, where
  # a step fails and where a stop ends the lane, since each leaves through `exit`. A directory that the lanes of
  # one account shared would hold the owner binary under one name for every checkout: a lane could start, and
  # judge, the file that a lane of another checkout built there in between, and two lanes would wait on each
  # other's build lock inside their deadlines. A lane that is killed with no handler run leaves its directory
  # under `target`, which a clean of the checkout takes. Each run so builds the lab tree from an empty directory,
  # the state in which the figures above were read.
  # Behind `lab-refused-empty`, the lane case's last probe and the last of the lane's lab commands, the lane
  # appends one line to lab-test.txt: that each lab command returned 0. Each command of the step and of the
  # lane case fails the lane where it returns another status than 0, and so does each check of a log's lines
  # between them, so the line stands only in the log of a run whose every lab command returned 0. A lane that is
  # lost among those commands leaves a log without the line, though the log may hold each case's passing line:
  # the test command prints those ahead of its return, and the log stands at its name from the command's start.
  # The workspace receipt binds the log, and `listed_gap` of the tool `verify-receipts` requires the line there
  # once and as the log's last line, in these words. The lane appends where the log's name holds a regular file
  # and no link, and fails where it cannot.
  lab_flags="--cfg kestrike_lab -D warnings"
  [ "$(uname -m)" != aarch64 ] || lab_flags+=" -C target-feature=+lse"
  lab_marker="KESTRIKE_LAB_SETTER=workspace-lane"
  unset -v LAB_DIR
  trap '[ -z "${LAB_DIR-}" ] || rm -rf "$LAB_DIR"' EXIT
  LAB_DIR=$(mktemp -d "$PWD/target/lab.XXXXXX") || fail "mktemp could not make the lab step's directory under target"
  lab_cargo=(CARGO_TERM_COLOR=never CARGO_TERM_PROGRESS_WHEN=never CARGO_TARGET_DIR="$LAB_DIR"
    CARGO_BUILD_BUILD_DIR="$LAB_DIR" "${STABLE_CARGO[@]}")
  lab=(env -u CARGO_ENCODED_RUSTFLAGS "$lab_marker" RUSTFLAGS="$lab_flags" "${lab_cargo[@]}")
  echo "lab: $lab_marker and RUSTFLAGS=\"$lab_flags\" with CARGO_ENCODED_RUSTFLAGS unset, package kestrike-aws, target and build directory $LAB_DIR"
  lab_rustdoc=(env -u CARGO_ENCODED_RUSTFLAGS -u CARGO_ENCODED_RUSTDOCFLAGS "$lab_marker" RUSTFLAGS="$lab_flags"
    RUSTDOCFLAGS="$lab_flags" "${lab_cargo[@]}")
  echo "lab: $lab_marker, RUSTFLAGS and RUSTDOCFLAGS=\"$lab_flags\" with their encoded forms unset, package kestrike (its documentation cases), target and build directory $LAB_DIR"
  step lab-clippy deadline 1m "${lab[@]}" clippy --locked -p kestrike-aws --all-targets
  step lab-test deadline 5m "${lab[@]}" test --locked -p kestrike-aws --bins
  for lab_case in "${LAB_CASES[@]}"; do
    grep -qxF "test $lab_case ... ok" "$EVIDENCE/lab-test.txt" \
      || fail "the lab case $lab_case did not run and pass; see lab-test.txt in the evidence"
  done
  step lab-doc deadline 4m "${lab_rustdoc[@]}" test --locked -p kestrike --doc -- host::lab lab_client LabStop
  for lab_doc in "${LAB_DOC_CASES[@]}"; do
    passed=$(grep -F "test ${lab_doc%:*} (line " "$EVIDENCE/lab-doc.txt" | grep -cE '\) - compile fail \.\.\. ok$' || true)
    [ "$passed" = "${lab_doc##*:}" ] \
      || fail "of the lab documentation cases ${lab_doc%:*}, $passed ran and passed where ${lab_doc##*:} are required; see lab-doc.txt in the evidence"
  done
  rm -f -- "$EVIDENCE/lab-owner.txt" 2> /dev/null || true
  set -o noclobber
  step lab-owner deadline 5m "${lab[@]}" build --locked -p kestrike-aws --bin kestrike-owner
  set +o noclobber
  lab_cfg=${lab_flags#--cfg }
  lab_cfg=${lab_cfg%% *}
  lab_line="kestrike-owner: lab build: this binary was compiled under the cfg $lab_cfg; it stays on the lab host that built it and is no release artifact patches="
  lab_guard="kestrike lab guard: the cfg $lab_cfg reached this build with no setter named in ${lab_marker%%=*}"
  lab_encoded=${lab_flags// /$'\037'}
  set -o noclobber
  rm -f -- "$EVIDENCE/lab-line.txt" 2> /dev/null || true
  step lab-line deadline 1m bash scripts/tool.sh lane-probe pair 2 '' "$lab_line" env "$RUNNER=env -i nice -n 0" "${lab[@]}" run --quiet --locked -p kestrike-aws --bin kestrike-owner
  rm -f -- "$EVIDENCE/lab-refused-flags.txt" 2> /dev/null || true
  step lab-refused-flags deadline 1m bash scripts/tool.sh lane-probe 101 error "error: $lab_guard" env -u "${lab_marker%%=*}" -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="$lab_flags" "${lab_cargo[@]}" build --locked -p kestrike-aws
  rm -f -- "$EVIDENCE/lab-refused-encoded.txt" 2> /dev/null || true
  step lab-refused-encoded deadline 1m bash scripts/tool.sh lane-probe 101 error "error: $lab_guard" env -u "${lab_marker%%=*}" -u RUSTFLAGS CARGO_ENCODED_RUSTFLAGS="$lab_encoded" "${lab_cargo[@]}" build --locked -p kestrike-aws
  rm -f -- "$EVIDENCE/lab-refused-empty.txt" 2> /dev/null || true
  step lab-refused-empty deadline 1m bash scripts/tool.sh lane-probe 101 error "error[E0080]: evaluation panicked: $lab_guard" env -u CARGO_ENCODED_RUSTFLAGS "${lab_marker%%=*}=" RUSTFLAGS="$lab_flags" "${lab_cargo[@]}" build --locked -p kestrike-aws
  set +o noclobber
  [ -f "$EVIDENCE/lab-test.txt" ] && [ ! -L "$EVIDENCE/lab-test.txt" ] \
    && printf '%s\n' 'lab commands ended: every command returned 0' >> "$EVIDENCE/lab-test.txt" \
    || fail "the lane could not write the end of its lab commands into lab-test.txt in the evidence"
  unheld_kept
}

# A test lane of the inventory's `qualified` map: its target built with the
# pinned stable under the workspace profile, its rows' tests run by exact ID,
# among the ignored cases when the lane declares them, with output uncaptured
# so credit needs those tests passed and each row's lines in run.txt, a
# library target's on one test thread. It sets two of the five profile values
# that `workspace` exports, so behind that lane of the same checkout, in one
# target directory, Cargo builds a unit again where no fresh artifact of its
# profile stands. A lane that starts tools of its own ahead of it gives the
# commit it recorded before them, and another commit here ends the lane.
qualified() {
  local lane=$1 spec harness crate target ignored ids selector threads
  commit_record
  [ "$#" -eq 1 ] || [ "$2" = "$LANE_COMMIT" ] || {
    rm -f -- "$EVIDENCE/commit.txt" || true
    fail "the checkout stood at ${2:-no one commit} for the lane's own tools and at ${LANE_COMMIT:-no one commit} for its suite; the run's evidence is of no one commit"
  }
  build_settings
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  pins
  printf '%s\n' "${PINS[@]}" > "$EVIDENCE/pins.txt"
  harness=$(bash scripts/tool.sh select-tests harness --module "$lane")
  mapfile -t spec < <(bash scripts/tool.sh lane-read qualified "$lane" "$harness")
  crate=${spec[0]} target=${spec[1]} ignored=${spec[2]} ids=("${spec[@]:4}")
  selector=(--test "$target") threads=()
  [ "$target" != "${crate//-/_}" ] || selector=(--lib)
  # libtest prints a case's start line only on one test thread, and credit
  # gives a libtest lane's case the lines between its start line and outcome.
  [ "${spec[3]}" != libtest ] || threads=(--test-threads=1)
  LIST=(deadline 15m "${STABLE_CARGO[@]}" test --locked -p "$crate" "${selector[@]}")
  listings --cfg qualified --module "$lane"
  RUN=("${STABLE_CARGO[@]}" test --locked -p "$crate" "${selector[@]}" -- ${ignored:+"$ignored"} --nocapture "${threads[@]}" --exact "${ids[@]}")
  printf 'CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only %s\n' "${RUN[*]}" \
    > "$EVIDENCE/replay.txt"
  judge 30m --cfg qualified --module "$lane"
}

# An architecture qualification lane: the host must be the lane's declared
# architecture and every processor record of /proc/cpuinfo must report every
# feature the lane's inventory entry declares, in cpuinfo's names, or the lane
# fails before it builds, leaving every row uncredited. A record opens with its
# `processor` line, and a host whose records and feature lines differ in number
# fails too. Its rows then run as any qualified lane's, each witness line naming
# its kernel's count and detected predicate, decided by runtime detection or the
# build configuration.
isa() {
  local lane=$1 arch features missing
  read -r arch features < <(bash scripts/tool.sh lane-read isa "$lane")
  [ "$(uname -m)" = "$arch" ] || fail "$lane qualifies $arch kernels; this host is $(uname -m)"
  missing=$(awk -F': ' -v want="$features" '/^processor[[:space:]]*:/ { processors++ }
    /^(flags|Features)[[:space:]]*:/ {
      records++; delete have; split($2, list, " "); for (i in list) have[list[i]] = 1
      for (name in have) seen[name]++ }
    END { if (records + 0 != processors + 0) { printf "%d of %d", records, processors; exit }
      split(want, need, " "); for (i = 1; i in need; i++) if (seen[need[i]] != records || !records) printf " %s", need[i] }' /proc/cpuinfo)
  [[ $missing != [0-9]* ]] || fail "/proc/cpuinfo states the features of $missing processors; every row stays uncredited"
  [ -z "$missing" ] || fail "this host's CPU lacks the $lane features${missing}; every row stays uncredited"
  summary "- $lane host $(uname -m) reports every declared feature on every processor: $features"
  qualified "$lane"
}

# The crate whose library holds the Loom module: the one crate of the
# inventory whose ordinary targets include the module's declared target.
loom_crate() {
  bash scripts/tool.sh lane-read loom-crate "$1"
}

loom() {
  local module=$1 version crate
  commit_record
  build_settings
  toolchain_pins
  target_dir loom
  unset "${!LOOM_@}"
  env | { grep '^LOOM_' || true; } > "$EVIDENCE/loom-env.txt"
  [ ! -s "$EVIDENCE/loom-env.txt" ] || fail "LOOM_* variables survived clearing"
  crate=$(loom_crate "$module") || fail "no crate holds Loom module $module"
  version=$("${STABLE_CARGO[@]}" tree --locked -p "$crate" -i loom --target all --depth 0 \
    --prefix none | awk '{print $2; exit}')
  [ "$version" = "v$LOOM" ] || fail "loom $version, pinned $LOOM"
  export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$LIBRARY_TEST_UNITS CARGO_PROFILE_RELEASE_LTO=$LIBRARY_TEST_LTO
  printf '%s\n' "${TOOLCHAIN_PINS[@]}" "- loom $version" \
    "- release codegen units $CARGO_PROFILE_RELEASE_CODEGEN_UNITS (CARGO_PROFILE_RELEASE_CODEGEN_UNITS)" \
    "- release LTO $CARGO_PROFILE_RELEASE_LTO (CARGO_PROFILE_RELEASE_LTO)" > "$EVIDENCE/pins.txt"
  export RUSTFLAGS="--cfg loom"
  unset CARGO_ENCODED_RUSTFLAGS
  LIST=(deadline 15m "${STABLE_CARGO[@]}" test --locked -p "$crate" --lib --release "$module")
  listings --cfg loom --module "$module"
  RUN=("${STABLE_CARGO[@]}" test --locked -p "$crate" --lib --release "$module" --no-fail-fast)
  judge 60m --cfg loom --module "$module"
}

ASAN_RUSTFLAGS="-Zsanitizer=address -Cforce-frame-pointers=yes"
# The Cargo job count of each of the five sanitized build steps. On 4 December
# 2026, with a four-CPU mask on an x86-64 host, the process tree of the `build`
# step peaked at 13066 MiB on four jobs and at 11377 MiB on two. The three runs
# of verification/asan/measurement.json use two jobs, and four of their five
# builds peak above 12288 MiB.
ASAN_BUILD_JOBS=2
ASAN_BUILD_MINUTES=83
ASAN_LIST_MINUTES=2
ASAN_RUN_MINUTES=531

# The address-sanitized lane: the unit tests of spdk-sys and of kestrike,
# the library's test target, `net_unit`, `failover_unit`, `storage_unit` and
# `cell_unit`, built
# with the pinned nightly's -Zbuild-std against the sanitized install
# SPDK_PKG_CONFIG_PATH names, judged under the asan cfg, with the qualified
# envelope the receipt binds written to qualified.json.
asan() {
  local machine target sysroot runtime llvm symbolizer version envelope archive sanitized failover storage cell measured code=0
  rm -f -- "$EVIDENCE"/{exit.txt,failure.txt,pins.txt,list.txt,ignored.txt,selection.json,qualified.json} \
    "$EVIDENCE"/{replay.txt,run.txt,report.json,build.txt,build-net.txt,build-failover.txt,build-storage.txt} \
    "$EVIDENCE"/{build-cell.txt,pkg-config.txt,measure.txt,native.txt,native-lineage.txt} \
    "$EVIDENCE"/{native-archives.txt,native-configure.txt,native-archive-rows.txt}
  machine=$(uname -m)
  [[ $machine == x86_64 || $machine == aarch64 ]] || fail "the ASan lane needs a native x86-64 or aarch64 host, not $machine"
  commit_record
  target=$machine-unknown-linux-gnu
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  pins
  native_identity
  [ "$NATIVE_SANITIZER" = address ] \
    || fail "the install in $SPDK_PKG_CONFIG_PATH links no -lasan; the ASan lane needs an --enable-asan install"
  # An object compiled under -fsanitize=address references __asan_init from
  # its module constructor. grep consumes the full listing so nm finishes
  # writing under pipefail.
  for archive in libspdk_nvme.a librte_eal.a; do
    nm --undefined-only "$NATIVE_LIBDIR/$archive" 2>/dev/null | grep ' U __asan_init$' > /dev/null \
      || fail "$NATIVE_LIBDIR/$archive references no __asan_init; the ASan lane needs archives compiled under -fsanitize=address"
  done
  target_dir asan
  unset CARGO_ENCODED_RUSTFLAGS
  # The sanitizer's allocator ends the process at a request above its largest size unless it may return null.
  # The library's tests hold a reservation the allocator must refuse, and under the option they get the null
  # the system allocator returns.
  export RUSTFLAGS="$ASAN_RUSTFLAGS" ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1
  [ "$machine" != aarch64 ] || RUSTFLAGS+=" -Ctarget-feature=+lse"
  # The sanitizer lays guard bytes around the locals of a frame, so a case that keeps to a test thread's 2 MiB of
  # stack elsewhere can pass them here. Each thread that states no stack of its own takes these 16 MiB.
  export RUST_MIN_STACK=16777216
  sysroot=$(rustc "+$NIGHTLY" --print sysroot)
  runtime=$sysroot/lib/rustlib/$target/lib/librustc-nightly_rt.asan.a
  [ -f "$runtime" ] || fail "the nightly supplies no address sanitizer runtime at $runtime"
  llvm=$(rustc "+$NIGHTLY" -vV | sed -n 's/^LLVM version: //p')
  [ -n "$llvm" ] || fail "the nightly reports no LLVM version"
  # The sanitizer runtime names report frames through llvm-symbolizer on
  # PATH, and the shim's overflow control requires the report to name the
  # shim frame.
  symbolizer=$(command -v llvm-symbolizer) \
    || fail "llvm-symbolizer is missing from PATH; the overflow control needs named frames; provision LLVM on the runner"
  version=$("$symbolizer" --version 2>&1) \
    || fail "llvm-symbolizer --version failed; provision LLVM on the runner"
  printf '%s\n' "${PINS[@]}" "- RUST_MIN_STACK=$RUST_MIN_STACK; RUSTFLAGS=$RUSTFLAGS; ASAN_OPTIONS=$ASAN_OPTIONS" \
    "- llvm-symbolizer $symbolizer; $(printf '%s' "$version" | tr -s '[:space:]' ' ' | sed 's/ $//')" > "$EVIDENCE/pins.txt"
  measured=$(bash scripts/tool.sh lane-read measured-rows "$EVIDENCE/native-archive-rows.txt" "$SPDK_SYS_ARCHIVES") \
    || code=$?
  [ "$code" -ne 1 ] || fail "the install's archive rows were refused: $measured"
  [ "$code" -eq 0 ] || fail "lane-read measured-rows ended with status $code and judged no archive rows of the install"
  printf '%s\n' "$measured" >> "$EVIDENCE/pins.txt"
  # The minutes `build-failover` may take are the build's factor times the seconds the measurement records for
  # that step, `build_failover_seconds`, taken behind the two build steps ahead of it in one target directory. A
  # record without the figure gives the step none, and the lane stops here, ahead of its envelope and of any
  # build: no other step's minutes stand in for a build nobody measured.
  failover=$(bash scripts/tool.sh qualified-envelope minutes asan build-failover) \
    || fail "the sanitized build of failover_unit has no measured deadline; verification/asan/measurement.json needs build_failover_seconds"
  storage=$(bash scripts/tool.sh qualified-envelope minutes asan build-storage) \
    || fail "the sanitized build of storage_unit has no measured deadline; verification/asan/measurement.json needs build_storage_seconds"
  cell=$(bash scripts/tool.sh qualified-envelope minutes asan build-cell) \
    || fail "the sanitized build of cell_unit has no measured deadline; verification/asan/measurement.json needs build_cell_seconds"
  envelope=$(bash scripts/tool.sh qualified-envelope asan --record "$NATIVE_RECORD" --bindings "$NATIVE_OUTPUT/bindings.rs" \
    --target "$target" \
    --rustflags="$RUSTFLAGS" --sanitizer address --compilers "$NATIVE_COMPILERS" --configure "$NATIVE_CONFIGURE" \
    --archives "$NATIVE_ARCHIVES" --archive-rows "$EVIDENCE/native-archive-rows.txt" --archive-rows-sha256 "$SPDK_SYS_ARCHIVES" --lineage "$NATIVE_LINEAGE" --runtime "$runtime" --rustc "$(rustc "+$NIGHTLY" --version)" --llvm "$llvm" \
    --build-minutes "$ASAN_BUILD_MINUTES" --run-minutes "$ASAN_RUN_MINUTES") \
    || fail "the qualified envelope was refused"
  printf '%s\n' "$envelope" > "$EVIDENCE/qualified.json"
  # The library's test target, `net_unit` and `failover_unit` each compile Kestrike's whole module tree,
  # and two of those compilers at once pass a runner's memory. `build` therefore builds the two library test
  # targets, `build-net` builds `net_unit` behind it and `build-failover` builds `failover_unit` behind that, and
  # the listings and the run, which name all three, compile nothing.
  # Each build step names the lane's job count, which Cargo takes ahead of the environment's CARGO_BUILD_JOBS.
  sanitized=(cargo "+$NIGHTLY" test --locked -Zbuild-std --target "$target" -p spdk-sys -p kestrike)
  step build deadline "${ASAN_BUILD_MINUTES}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --lib --no-run
  step build-net deadline "${ASAN_BUILD_MINUTES}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --test net_unit --no-run
  step build-failover deadline "${failover}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --test failover_unit --no-run
  step build-storage deadline "${storage}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --test storage_unit --no-run
  step build-cell deadline "${cell}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --test cell_unit --no-run
  LIST=(deadline "${ASAN_LIST_MINUTES}m" "${sanitized[@]}" --lib --test net_unit --test failover_unit --test storage_unit --test cell_unit)
  listings --cfg asan
  RUN=("${sanitized[@]}" --lib --test net_unit --test failover_unit --test storage_unit --test cell_unit --no-fail-fast)
  printf 'RUST_MIN_STACK=%s CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only SPDK_PKG_CONFIG_PATH=%s RUSTFLAGS="%s" ASAN_OPTIONS=%s %s\n' \
    "$RUST_MIN_STACK" "$SPDK_PKG_CONFIG_PATH" "$RUSTFLAGS" "$ASAN_OPTIONS" "${RUN[*]}" > "$EVIDENCE/replay.txt"
  judge "${ASAN_RUN_MINUTES}m" --cfg asan
}

# The ThreadSanitizer run over the library tests of the storage, index and
# client route modules and of the hosted client's handle and runtime, on
# aarch64 alone, and the planted race it must report.
# The filters select by substring; the listing check requires, per filter, a
# test whose ID starts with it. The hosted client's filter ends in the path
# separator, so it selects the cases of the modules below native::hosted and
# none of the client program's, which run a served start in a fresh child.
TSAN_FILTERS=(storage:: storage::device::spdk::hardware_tests::batch::
  storage::device::spdk::hardware_tests::cell:: storage::device::spdk::hardware_tests::gated::
  index:: net::client::route native::hosted::)
TSAN_CONTROL=storage::gate::tests::negative_control_a_relaxed_take_races_the_guarded_counter
# The production gate under the control's contention workload; its passing
# line ties the control's report to the control's Relaxed take.
TSAN_POSITIVE=storage::gate::tests::contending_takers_and_waiters_never_overlap_and_see_each_other
TSAN_EXECUTABLES=(--lib --test storage_unit --test cell_unit)
TSAN_RACE="ThreadSanitizer: data race"
TSAN_FRAME=storage::gate::tests::contend
TSAN_ACCESS="^SUMMARY: $TSAN_RACE .*/storage/gate\.rs:[0-9]+:[0-9]+ "
TSAN_TARGET=aarch64-unknown-linux-gnu
TSAN_RUSTFLAGS="-Zsanitizer=thread -C target-feature=+lse"
TSAN_BUILD_MINUTES=48
TSAN_BUILD_CELL_MINUTES=38
TSAN_RUN_MINUTES=178
TSAN_CONTROL_MINUTES=3

# The thread-sanitized step of the AArch64 job: the kestrike library tests
# and `storage_unit` built with the pinned nightly's -Zbuild-std under
# ThreadSanitizer, the selection run with the control skipped and no report
# allowed, then the control alone in the library's executable, which must
# report its race. The selection passes only where each executable of
# TSAN_EXECUTABLES reports a passing result of at least one test. The runtime
# writes each process's reports to log_path.PID. Any regular file matching
# report.* under tsan-run/ fails the step, and one report.PID under
# tsan-control/ must hold both TSAN_FRAME and a TSAN_ACCESS line. The step
# clears both report directories and its record files before testing and
# appends to the step summary.
tsan() {
  local symbolizer version filter listed passed exe code found reports report run_reports control_reports
  local verdict kind name rest results='' exes=()
  run_reports=$EVIDENCE/tsan-run control_reports=$EVIDENCE/tsan-control
  unmounted "$run_reports" "$control_reports"
  rm -rf --one-file-system --preserve-root=all -- "$run_reports" "$control_reports"
  rm -f -- "$EVIDENCE"/{pins,pkg-config,replay,build,build-cell,list,run,exit,control,controls,failure}.txt
  commit_record
  summary "- this step credits no obligation record; a clean run judges only the schedules that ran and is no evidence about reordering on a weakly ordered CPU"
  # The runtime splits TSAN_OPTIONS at whitespace, commas and colons and expands % patterns in log_path.
  case $EVIDENCE in *[[:space:],:%]*) fail "the evidence path $EVIDENCE holds a character TSAN_OPTIONS cannot carry in log_path" ;; esac
  [ "$(uname -m)" = aarch64 ] || fail "the ThreadSanitizer run needs a native AArch64 host, not $(uname -m)"
  symbolizer=$(command -v llvm-symbolizer) \
    || fail "llvm-symbolizer is missing from PATH; the reports need named frames; provision LLVM on the runner"
  version=$("$symbolizer" --version 2>&1) || fail "llvm-symbolizer --version failed; provision LLVM on the runner"
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  # The step needs Cargo's `Running` line visible, uncolored and in its concise form to extract the executable
  # path; the verbose form is the test command line, which holds the skipped control's ID.
  export CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false CARGO_TERM_VERBOSE=false
  unset CARGO_ENCODED_RUSTFLAGS
  # RUSTFLAGS replaces the flags of .cargo/config.toml, so the lane carries its LSE flag itself.
  export RUSTFLAGS="$TSAN_RUSTFLAGS"
  pins
  target_dir tsan
  mkdir -p "$run_reports" "$control_reports"
  export TSAN_OPTIONS="halt_on_error=0 allocator_may_return_null=1 report_thread_leaks=0 log_path=$run_reports/report"
  local control_options="halt_on_error=1 allocator_may_return_null=1 report_thread_leaks=0 log_path=$control_reports/report"
  printf '%s\n' "${PINS[@]}" "- RUSTFLAGS=$RUSTFLAGS; TSAN_OPTIONS=$TSAN_OPTIONS" \
    "- llvm-symbolizer $symbolizer; $(printf '%s' "$version" | tr -s '[:space:]' ' ' | sed 's/ $//')" > "$EVIDENCE/pins.txt"
  local sanitized=(cargo "+$NIGHTLY" test --locked -Zbuild-std --target "$TSAN_TARGET" -p kestrike)
  local build=("${sanitized[@]}" "${TSAN_EXECUTABLES[@]}")
  local run=("${build[@]}" -- "${TSAN_FILTERS[@]}" --skip "$TSAN_CONTROL")
  { printf '%q ' env -u CARGO_ENCODED_RUSTFLAGS CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
      CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false CARGO_TERM_VERBOSE=false \
      "CARGO_TARGET_DIR=$CARGO_TARGET_DIR" "SPDK_PKG_CONFIG_PATH=$SPDK_PKG_CONFIG_PATH" "RUSTFLAGS=$RUSTFLAGS" \
      "TSAN_OPTIONS=$TSAN_OPTIONS" "${run[@]}"; printf '\n'; } > "$EVIDENCE/replay.txt"
  step build deadline "${TSAN_BUILD_MINUTES}m" "${sanitized[@]}" --lib --no-run
  step build-cell deadline "${TSAN_BUILD_CELL_MINUTES}m" "${sanitized[@]}" --test cell_unit --no-run
  step list deadline "${TSAN_BUILD_MINUTES}m" "${build[@]}" -- --list
  for filter in "${TSAN_FILTERS[@]}"; do
    listed=$(grep -c -- "^${filter}.*: test$" "$EVIDENCE/list.txt" || true)
    [ "$listed" -gt 0 ] || fail "no listed test starts with the filter $filter"
    summary "- ThreadSanitizer filter $filter lists $listed tests by prefix"
  done
  grep -qxF "$TSAN_CONTROL: test" "$EVIDENCE/list.txt" \
    || fail "the build lists no $TSAN_CONTROL; it compiled without cfg(kestrike_tsan)"
  code=0
  deadline "${TSAN_RUN_MINUTES}m" "${run[@]}" > "$EVIDENCE/run.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  reports=$(find "$run_reports" -type f -name 'report.*' -printf ' %f')
  [ "$code" -ne 124 ] \
    || fail "the sanitized run reached its ${TSAN_RUN_MINUTES}-minute deadline${reports:+ after writing reports$reports}; see run.txt${reports:+ and tsan-run/}"
  [ -z "$reports" ] || fail "the sanitized run wrote reports$reports; see tsan-run/"
  [ "$code" -eq 0 ] || fail "the sanitized run exited $code; see run.txt"
  verdict=$(bash scripts/tool.sh select-tests sections --output "$EVIDENCE/run.txt" \
    "${TSAN_EXECUTABLES[@]}" --positive "$TSAN_POSITIVE" --skipped "$TSAN_CONTROL" \
    "${TSAN_FILTERS[@]/#/--filter=}" 2>&1) \
    || fail "the scan refused the sanitized run: $verdict; see run.txt"
  while read -r kind name rest; do
    case $kind in
      result) results+="$name $rest; " ;;
      library) exes+=("$name${rest:+ $rest}") ;;
      filter) summary "- ThreadSanitizer filter $name passed $rest tests" ;;
    esac
  done <<< "$verdict"
  [ "${#exes[@]}" -eq 1 ] && [ -x "${exes[0]}" ] || fail "the sanitized run names no one library-test executable"
  exe=${exes[0]}
  summary "- ThreadSanitizer run: ${results}no report."
  local control=("$exe" --exact "$TSAN_CONTROL")
  { printf '%q ' env "TSAN_OPTIONS=$control_options" "${control[@]}"; printf '\n'; } >> "$EVIDENCE/replay.txt"
  code=0
  TSAN_OPTIONS="$control_options" \
    deadline "${TSAN_CONTROL_MINUTES}m" "${control[@]}" > "$EVIDENCE/control.txt" 2>&1 || code=$?
  found=absent
  # The control requires the TSAN_ACCESS summary and TSAN_FRAME in the same report file.
  for report in "$control_reports"/report.*; do
    [ -f "$report" ] && grep -qF -- "$TSAN_FRAME" "$report" && grep -qE -- "$TSAN_ACCESS" "$report" && found=found
  done
  printf '%s\t%s\t%s\n' "$TSAN_CONTROL" "$code" "$found" > "$EVIDENCE/controls.txt"
  if [ "$code" -eq 125 ]; then
    printf '125\n' > "$EVIDENCE/exit.txt"
    fail "the exit of the ThreadSanitizer control $TSAN_CONTROL was not read (125) with its report $found; a control passes on its own nonzero exit alone; see control.txt and tsan-control/"
  fi
  # Exit codes 129, 130 and 143 indicate SIGHUP, SIGINT and SIGTERM, respectively, whether the tool stops the
  # command or the signal terminates the command directly. Exit code 137 indicates SIGKILL, of the command or of
  # the tool. Any of these codes fails the control even when ThreadSanitizer reports a race.
  case $code in
    129 | 130 | 137 | 143)
      printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
      fail "the ThreadSanitizer control $TSAN_CONTROL ended with $code, a stop by SIGHUP (129), SIGINT (130), SIGKILL (137) or SIGTERM (143), with its report $found; a control passes on its own nonzero exit alone; see control.txt and tsan-control/"
      ;;
  esac
  if [ "$code" -eq 0 ] || [ "$code" -eq 124 ] || [ "$found" != found ]; then
    [ "$code" -ne 124 ] || printf '124\n' > "$EVIDENCE/exit.txt"
    fail "the ThreadSanitizer control $TSAN_CONTROL exited $code with its report $found; it must exit nonzero inside its deadline with '$TSAN_RACE' in $TSAN_FRAME at storage/gate.rs in a report file; see control.txt and tsan-control/"
  fi
  summary "- ThreadSanitizer control $TSAN_CONTROL exited $code and reported its race in $TSAN_FRAME"
}

LITMUS_TESTS=(
  "storage::litmus_tests::a_parked_credit_keeps_its_record_flagged_against_a_scan credit"
  "storage::litmus_tests::a_pinned_reader_is_seen_by_a_pass_that_starts_past_the_bump grace"
  "storage::litmus_tests::a_departed_failure_is_seen_with_its_terminal fill"
)
LITMUS_ROUNDS=10000000
# On an r8gb.4xlarge aarch64 host (Neoverse V2, 16 CPUs) at four Cargo
# jobs, the cold library-test build took 304 s and the three loops 28 s; the
# build deadline is 4 times the build and the run deadline 10 times the run,
# rounded up.
LITMUS_BUILD_MINUTES=21
LITMUS_RUN_MINUTES=5

# The native litmus step of the AArch64 job: the kestrike library tests
# built with the pinned stable in the workspace profile, whose aarch64 flags
# come from .cargo/config.toml, then the ignored loops by exact ID on one
# test thread. Each loop prints one line; the step requires, per loop, exactly
# one line naming aarch64, the declared rounds, no forbidden outcome at
# production strength and a positive count from the weakened twin.
litmus() {
  local entry name ids=() line lines code
  commit_record
  summary "- this step credits no obligation record; zero forbidden outcomes is a finite sample for one build on one CPU"
  [ "$(uname -m)" = aarch64 ] || fail "the litmus loops need a native AArch64 host, not $(uname -m)"
  local profile=(CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only)
  export "${profile[@]}"
  # A set flag variable replaces the LSE flag of .cargo/config.toml.
  unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
  pins
  printf '%s\n' "${PINS[@]}" > "$EVIDENCE/pins.txt"
  for entry in "${LITMUS_TESTS[@]}"; do
    ids+=("${entry%% *}")
  done
  local build=("${STABLE_CARGO[@]}" test --locked -p kestrike --lib)
  local run=("${build[@]}" -- --ignored --nocapture --test-threads=1 --exact "${ids[@]}")
  {
    printf 'env -u RUSTFLAGS -u CARGO_ENCODED_RUSTFLAGS'
    printf ' %q' "${profile[@]}" "CARGO_TARGET_DIR=$CARGO_TARGET_DIR" \
      ${SPDK_PKG_CONFIG_PATH+"SPDK_PKG_CONFIG_PATH=$SPDK_PKG_CONFIG_PATH"} "${run[@]}"
    printf '\n'
  } > "$EVIDENCE/replay.txt"
  step build deadline "${LITMUS_BUILD_MINUTES}m" "${build[@]}" --no-run
  rm -f -- "$EVIDENCE/run.txt"
  code=0
  deadline "${LITMUS_RUN_MINUTES}m" "${run[@]}" > "$EVIDENCE/run.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -ne 124 ] || fail "the litmus loops reached their ${LITMUS_RUN_MINUTES}-minute deadline; see run.txt"
  # Every byte of a line is part of its record, and only ASCII digits form a
  # count: in the C locale grep's `.` matches each byte of a line. Reject NUL
  # bytes because GNU grep can suppress matching lines in binary input.
  local -x LC_ALL=C
  [ "$(tr -cd '\0' < "$EVIDENCE/run.txt" | wc -c)" -eq 0 ] || fail "the litmus run wrote a NUL byte; see run.txt"
  for entry in "${LITMUS_TESTS[@]}"; do
    name=${entry##* }
    line=$(grep -o "litmus: $name .*" "$EVIDENCE/run.txt" || true)
    lines=$(printf '%s' "$line" | grep -c . || true)
    [ "$lines" -eq 1 ] || fail "the $name loop printed $lines lines; it prints one"
    [[ "$line" =~ ^litmus:\ $name\ ran\ $LITMUS_ROUNDS\ rounds\;\ aarch64\ forbidden=0\ control=[1-9][0-9]*$ ]] \
      || fail "the $name loop did not report aarch64, $LITMUS_ROUNDS rounds, forbidden=0 and a positive control: $line"
    summary "- $line"
  done
  [ "$code" -eq 0 ] || fail "the litmus loops exited $code; see run.txt"
}

# Deadlines in minutes for the guest's ready handshake and for its run;
# qualified-envelope rounds up after adding the run's unscaled namespace deadlines and drains to the scaled
# basis verification/qemu/measurement.json records under the runner quota.
QEMU_HANDSHAKE_MINUTES=5
QEMU_RUN_MINUTES=15
# The guest inputs the platform owner provisions, one
# `KESTRIKE_GUEST_NAME=value` line each in the file
# KESTRIKE_GUEST_INPUTS names, and the ones every run needs.
GUEST_INPUTS=(QEMU KERNEL INITRD ARTIFACT ACCEL MEMORY_MIB CPUS BACKING_MIB)
GUEST_REQUIRED=(QEMU KERNEL INITRD ARTIFACT)
# Where the guest's init finds the test executable the lane appends to its initrd.
GUEST_EXECUTABLE=usr/lib/kestrike/kestrike-tests

# `guest_inputs` sets the GUEST_<NAME> variables from the guest inputs file.
# `GUEST_REFUSED` is empty when `guest_inputs` accepts the file. Otherwise,
# `GUEST_REFUSED` records the reason: an unset path or a missing file, a line
# outside `KESTRIKE_GUEST_NAME=value`, an unknown or repeated name, a carriage
# return, or a required input that the file leaves unset.
guest_inputs() {
  local line name value ref seen=" " copy=$1
  GUEST_ACCEL=kvm GUEST_MEMORY_MIB=2048 GUEST_CPUS=2 GUEST_BACKING_MIB=64
  GUEST_QEMU= GUEST_KERNEL= GUEST_INITRD= GUEST_ARTIFACT= GUEST_REFUSED=
  [ -n "${KESTRIKE_GUEST_INPUTS:-}" ] \
    || { GUEST_REFUSED="KESTRIKE_GUEST_INPUTS is unset; the platform owner provisions the guest inputs file"; return; }
  [ -f "$KESTRIKE_GUEST_INPUTS" ] \
    || { GUEST_REFUSED="the guest inputs file $KESTRIKE_GUEST_INPUTS is missing; the platform owner provisions it"; return; }
  [ -n "$copy" ] && cat -- "$KESTRIKE_GUEST_INPUTS" > "$copy" \
    || { GUEST_REFUSED="the lane could not copy the guest inputs file $KESTRIKE_GUEST_INPUTS into a directory of its own"; return; }
  while IFS= read -r line || [ -n "$line" ]; do
    [[ $line != *$'\r'* ]] \
      || { GUEST_REFUSED="the guest inputs file holds a carriage return; write it with Unix line ends"; return; }
    [[ $line =~ ^[[:space:]]*(#.*)?$ ]] && continue
    [[ $line =~ ^KESTRIKE_GUEST_([A-Z_]+)=(.*)$ ]] \
      || { GUEST_REFUSED="the guest inputs file holds a line outside KESTRIKE_GUEST_NAME=value: $line"; return; }
    name=${BASH_REMATCH[1]} value=${BASH_REMATCH[2]}
    [[ " ${GUEST_INPUTS[*]} " == *" $name "* ]] \
      || { GUEST_REFUSED="the guest inputs file names an unknown input $name"; return; }
    [[ $seen != *" $name "* ]] || { GUEST_REFUSED="the guest inputs file sets KESTRIKE_GUEST_$name twice"; return; }
    seen+="$name "
    printf -v "GUEST_$name" '%s' "$value"
  done < "$copy"
  for name in "${GUEST_REQUIRED[@]}"; do
    ref=GUEST_$name
    [ -n "${!ref}" ] || { GUEST_REFUSED="the guest inputs file sets no KESTRIKE_GUEST_$name"; return; }
  done
}

# The guest lane: the ignored guest binder case run by exact ID inside the
# disposable QEMU guest the tool guest-binder (scripts/tool.sh) starts from the provisioned
# inputs. The lane builds the kestrike library tests at this revision
# against the portable install the artifact reference names (its install
# record and archives must be the ones the reference names, and its archive
# rows the ones a reference with `archives_sha256` digests), with its
# rustflags, appends that executable to the provisioned initrd as a newc
# archive at GUEST_EXECUTABLE, and the guest runs it; the envelope binds the
# executable's and the combined initrd's digests, and the verifier requires
# the guest record's initrd digest to equal the combined one. The host lists
# the same build, so the guest's filtered-out count matches its census; the
# console is the run output the qemu cfg judges, and the harness's
# guest.json joins the receipt.
qemu() {
  local code=0 record install executable overlay initrd envelope size bound reference inputs refused earlier apart=0
  local provisioned input at line started
  earlier=("$EVIDENCE"/{exit.txt,failure.txt,pins.txt,list.txt,ignored.txt,selection.json,qualified.json} \
    "$EVIDENCE"/{replay.txt,run.txt,report.json,guest.json,native-archive-rows.txt,envelope.txt,receipt.json,credit.json} \
    "$EVIDENCE"/{build.txt,guest-initrd.img,guest.txt,pkg-config.txt,measure.txt,native.txt} \
    "$EVIDENCE"/{native-archives.txt,native-configure.txt,native-lineage.txt})
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  # The lane reads its own copies of the inputs file and of the artifact reference in QEMU_REFERENCE.
  # A failed `mktemp` leaves QEMU_REFERENCE empty, and `guest_inputs` then refuses the inputs file.
  unset -v QEMU_REFERENCE
  trap '[ -z "${QEMU_REFERENCE-}" ] || rm -rf "$QEMU_REFERENCE"' EXIT
  QEMU_REFERENCE=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/guest-reference.XXXXXX") || QEMU_REFERENCE=
  inputs=${QEMU_REFERENCE:+$QEMU_REFERENCE/guest-inputs.env}
  guest_inputs "$inputs"
  [[ $GUEST_QEMU == */* ]] || GUEST_QEMU=$(command -v -- "$GUEST_QEMU") || GUEST_QEMU=
  # `provisioned-apart` judges the five provisioned paths against EVIDENCE before the lane unlinks any file there.
  provisioned=("${KESTRIKE_GUEST_INPUTS:-}" "$GUEST_ARTIFACT" "$GUEST_KERNEL" "$GUEST_INITRD" "$GUEST_QEMU")
  refused=$(bash scripts/tool.sh lane-read provisioned-apart "$EVIDENCE" "${provisioned[0]}" "${provisioned[1]}" "${provisioned[2]}" "${provisioned[3]}" "${provisioned[4]}") \
    || apart=$?
  case $apart in
    0) refused=$GUEST_REFUSED ;;
    1) ;;
    *) refused="lane-read provisioned-apart ended with status $apart and judged no name of the lane's inputs" ;;
  esac
  if [ "$apart" -ne 0 ] || [ -n "$GUEST_REFUSED" ]; then
    # When `guest_inputs` refuses the inputs file, cleanup treats the text after each line's first `=` as a potential input path.
    # If cleanup cannot open the refused inputs file for reading, it preserves every earlier record.
    if [ -n "$GUEST_REFUSED" ] && [ -f "${KESTRIKE_GUEST_INPUTS:-}" ]; then
      while IFS= read -r line || [ -n "$line" ]; do
        line=${line%$'\r'}
        [[ $line != *=* ]] || provisioned+=("${line#*=}")
      done < "$KESTRIKE_GUEST_INPUTS" || earlier=()
    fi
    # On refusal, cleanup preserves symlinks, directories, and records that refer to the same file as any `provisioned` path.
    for input in "${provisioned[@]}"; do
      [ ! "$input" -ef "$GITHUB_STEP_SUMMARY" ] || GITHUB_STEP_SUMMARY=/dev/null
      for at in "${!earlier[@]}"; do
        [ ! "$input" -ef "${earlier[at]}" ] || unset "earlier[at]"
      done
    done
    for at in "${earlier[@]}"; do
      [ -L "$at" ] || [ -d "$at" ] || (set +h; command -p rm -f -- "$at") || :
    done
    [ -e "$EVIDENCE/failure.txt" ] || [ -L "$EVIDENCE/failure.txt" ] || fail "$refused"
    echo "::error::$refused"
    exit 1
  fi
  (trap - ERR; set +h; command -p rm -f -- "${earlier[@]}")
  started=$STARTING STARTING=''
  [ "$started" != stopped ] || on_signal
  [[ -L $EVIDENCE/guest || ! -d $EVIDENCE/guest ]] || ! mountpoint -q -- "$EVIDENCE/guest" \
    || fail "the old guest output is a mount point: $EVIDENCE/guest"
  (trap - ERR; set +h; command -p rm -rf --one-file-system --preserve-root=all -- "$EVIDENCE/guest") \
    || fail "the old guest output holds an entry the lane could not remove: $EVIDENCE/guest"
  commit_record
  [ -f "$GUEST_ARTIFACT" ] || fail "the artifact reference $GUEST_ARTIFACT is missing; the hardware build publishes it"
  reference=$QEMU_REFERENCE/artifact-reference.json
  cat -- "$GUEST_ARTIFACT" > "$reference" || fail "copying the artifact reference $GUEST_ARTIFACT failed"
  install=$(bash scripts/tool.sh json-field "$reference" install) \
    || fail "the artifact reference $GUEST_ARTIFACT names no install"
  export SPDK_PKG_CONFIG_PATH=$install/lib/pkgconfig
  pins
  native_identity
  [ "$(basename "$NATIVE_RECORD")" = "$(bash scripts/tool.sh json-field "$reference" generated)" ] \
    || fail "the artifact's install selects $NATIVE_RECORD, not the install record its reference names"
  [ "$NATIVE_ARCHIVES" = "$(bash scripts/tool.sh json-field "$reference" archives)" ] \
    || fail "the artifact's install holds archives $NATIVE_ARCHIVES, not the archives its reference names"
  bound=$(bash scripts/tool.sh lane-read artifact-rows "$reference" "$EVIDENCE/native-archive-rows.txt" "$SPDK_SYS_ARCHIVES") \
    || code=$?
  # On exit 1, `artifact-rows` reports its refusal reason. The lane reports every other nonzero status as a
  # failure to evaluate `archives_sha256`.
  [ "$code" -ne 1 ] || fail "the artifact reference's archives_sha256 was refused: ${bound//"$reference"/"$GUEST_ARTIFACT"}"
  [ "$code" -eq 0 ] || fail "lane-read artifact-rows ended with status $code and judged no archives_sha256 of the artifact reference"
  target_dir qemu
  unset CARGO_ENCODED_RUSTFLAGS
  RUSTFLAGS=$(bash scripts/tool.sh json-field "$reference" rustflags)
  export RUSTFLAGS
  printf '%s\n' "${PINS[@]}" "- RUSTFLAGS=$RUSTFLAGS" "$bound" \
    "- guest inputs $KESTRIKE_GUEST_INPUTS; accel $GUEST_ACCEL; memory $GUEST_MEMORY_MIB MiB; cpus $GUEST_CPUS; backing $GUEST_BACKING_MIB MiB" \
    > "$EVIDENCE/pins.txt"
  LIST=(deadline 15m "${STABLE_CARGO[@]}" test --locked -p kestrike --lib)
  listings --cfg qemu
  step build deadline 15m "${STABLE_CARGO[@]}" test --locked -p kestrike --lib --no-run --message-format=json-render-diagnostics
  executable=$(bash scripts/tool.sh lane-read test-executable "$EVIDENCE/build.txt")
  [ -n "$executable" ] || fail "the build named no unique kestrike library test executable; see build.txt"
  # The kernel unpacks concatenated archives in order, so the appended executable lands in the guest's root. After
  # a compressed member, the kernel skips NUL padding and requires the next newc header to start at a 4-byte-aligned
  # offset, so NULs pad the base to that boundary.
  overlay=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/guest-overlay.XXXXXX")
  mkdir -p "$overlay/$(dirname "$GUEST_EXECUTABLE")"
  install -m 0755 "$executable" "$overlay/$GUEST_EXECUTABLE"
  initrd=$EVIDENCE/guest-initrd.img
  size=$(stat -c %s "$GUEST_INITRD")
  { cat "$GUEST_INITRD"; head -c $(((4 - size % 4) % 4)) /dev/zero
    (cd "$overlay" && find usr | LC_ALL=C sort | cpio --quiet -o -H newc --reproducible -R 0:0); } > "$initrd" \
    || fail "appending the test executable to the guest initrd failed"
  rm -rf "$overlay"
  envelope=$(bash scripts/tool.sh qualified-envelope qemu --artifact "$reference" --archive-rows "$EVIDENCE/native-archive-rows.txt" --archive-rows-sha256 "$SPDK_SYS_ARCHIVES" --compilers "$NATIVE_COMPILERS" \
    --configure "$NATIVE_CONFIGURE" --lineage "$NATIVE_LINEAGE" --host-kernel "$(uname -r)" --host-machine "$(uname -m)" --runner "${RUNNER_NAME:-local}" \
    --cpus "$GUEST_CPUS" --memory-mib "$GUEST_MEMORY_MIB" --backing-mib "$GUEST_BACKING_MIB" \
    --accel "$GUEST_ACCEL" --inputs "$inputs" --executable "$executable" --initrd "$initrd" \
    --handshake-minutes "$QEMU_HANDSHAKE_MINUTES" --run-minutes "$QEMU_RUN_MINUTES" 2> "$EVIDENCE/envelope.txt") \
    || { refused=$(cat "$EVIDENCE/envelope.txt"); fail "the qualified envelope was refused: ${refused//"$reference"/"$GUEST_ARTIFACT"}"; }
  rm -rf "$QEMU_REFERENCE"
  trap - EXIT
  printf '%s\n' "$envelope" > "$EVIDENCE/qualified.json"
  [ -n "$GUEST_QEMU" ] || fail "the guest input KESTRIKE_GUEST_QEMU names no program on PATH"
  RUN=(bash scripts/tool.sh guest-binder --qemu "$GUEST_QEMU" --kernel "$GUEST_KERNEL" --initrd "$initrd"
    --artifacts "$EVIDENCE/guest" --accel "$GUEST_ACCEL" --memory-mib "$GUEST_MEMORY_MIB" --cpus "$GUEST_CPUS"
    --backing-mib "$GUEST_BACKING_MIB" --handshake-seconds $((QEMU_HANDSHAKE_MINUTES * 60))
    --deadline-seconds $((QEMU_RUN_MINUTES * 60)))
  { printf 'KESTRIKE_GUEST_INPUTS=%q ' "$KESTRIKE_GUEST_INPUTS"; printf '%q ' "${RUN[@]}"; printf '\n'; } > "$EVIDENCE/replay.txt"
  # The harness bounds its own run, so the wrapper allows it one more minute; a refused input leaves the
  # artifacts directory empty, with the harness's reason in guest.txt.
  mkdir "$EVIDENCE/guest"
  deadline "$((QEMU_RUN_MINUTES + 1))m" "${RUN[@]}" > "$EVIDENCE/guest.txt" 2>&1 || code=$?
  [ "$code" -ne 127 ] && [ "$code" -ne 126 ] || fail "the guest-binder tool did not build for the guest run; see guest.txt"
  # The harness exits 5 for an interruption and 6 for its run deadline; both are the lane's timeout.
  [ "$code" -ne 5 ] && [ "$code" -ne 6 ] || code=124
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  record=$(find "$EVIDENCE/guest" -name guest.json | head -n 1; true)
  [ -z "$record" ] || cp "$record" "$EVIDENCE/guest.json"
  # The console is the case's libtest output under the header cargo prints for the executable the guest ran.
  {
    printf '     Running unittests src/lib.rs (%s)\n' "$executable"
    [ -z "$record" ] || [ ! -f "$(dirname "$record")/console.log" ] || cat "$(dirname "$record")/console.log"
  } > "$EVIDENCE/run.txt"
  commit_check
  bash scripts/tool.sh select-tests run --cfg qemu --list "$EVIDENCE/list.txt" --ignored "$EVIDENCE/ignored.txt" \
    --output "$EVIDENCE/run.txt" --exit "$code" > "$EVIDENCE/report.json"
}

# Default detectors and Stacked Borrows; the permissive-provenance flag only
# silences the integer-to-pointer warning, whose text would split libtest's
# outcome lines.
PROVENANCE_FLAG="-Zmiri-permissive-provenance"
CORPUS_FLAGS="-Zmiri-seed=0 $PROVENANCE_FLAG"

# Prepares the interpreter for one Miri lane with MIRIFLAGS=$1. A runner's
# ambient compiler or interpreter settings would change what is interpreted
# without failing the run, so only the lane's own survive. The sysroot is
# rebuilt per run, so no earlier job's copy is interpreted. Runs `miri setup`
# and writes miri-env.txt and pins.txt.
interpreter() {
  local version survivors inputs record unlinked made='' linked='' opened='' clobber=+C mask
  toolchain_pins
  # Cargo reads rustflags from CARGO_ENCODED_RUSTFLAGS before any config file,
  # so its empty value also overrides config-file rustflags. A fresh
  # MIRI_SYSROOT directory isolates each run's sysroot. For a target with an
  # inherited CARGO_TARGET_<TRIPLE>_RUNNER, Cargo uses that runner to launch
  # test binaries, and Cargo runs an alias that CARGO_ALIAS_MIRI defines for
  # `cargo miri`, so the lane clears the CARGO_TARGET_ and CARGO_ALIAS_
  # families.
  unset "${!MIRI@}" "${!CARGO_PROFILE_@}" "${!CARGO_BUILD_@}" "${!CARGO_HOST_@}" "${!CARGO_UNSTABLE_@}" \
    "${!CARGO_TARGET_@}" "${!CARGO_ALIAS_@}" RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_RESOLVER_LOCKFILE_PATH
  target_dir miri
  export CARGO_ENCODED_RUSTFLAGS=
  export MIRIFLAGS=$1
  MIRI_SYSROOT=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/miri-sysroot.XXXXXX")
  export MIRI_SYSROOT
  # Unlinking a stale symlink, hard link, or FIFO lets the lane create a fresh regular file at `miri-env.txt`.
  # Reading via `/proc/self/fd/$record` keeps the check bound to the file the lane created even if another
  # process replaces `miri-env.txt`.
  # `command -p` finds `rm` on the system's standard path even when the caller's `PATH` omits `rm`, and `set +h`
  # keeps the lookup off the command hash, which Bash 5.1 reads ahead of the standard path.
  unlinked=$(set +h; command -p rm -f -- "$EVIDENCE/miri-env.txt" 2>&1) \
    || fail "the lane could not unlink miri-env.txt in the evidence for the check of the variables that survive clearing: $unlinked"
  # `mktemp -u` names the staging file without creating it. Under `noclobber` Bash adds `O_EXCL` only where its
  # `stat` of the name fails and opens an existing FIFO or device without it, so the step refuses an entry at the
  # staging name ahead of the open. After the open, the step writes through `record` only if the descriptor
  # checks identify an empty regular file. Bash opens under the umask 077 to restrict the new staging file to
  # owner access. The step restores the lane's umask and `noclobber` setting after the open. `ln -LT` hard-links
  # the file held by `$record` at `$EVIDENCE/miri-env.txt`. If an entry occupies that path at link time, `ln`
  # fails and leaves the entry intact. Cleanup runs `rm` only if `made` names the file held by `record` when
  # `-ef` runs.
  [[ $- != *C* ]] || clobber=-C
  mask=$(umask)
  made=$(mktemp -u "$EVIDENCE/miri-env.txt.XXXXXXXXXX" 2> /dev/null) && [[ ! -e $made && ! -L $made ]] && {
    set -C
    umask 077
    { exec {record}> "$made"; } 2> /dev/null && [ -f "/proc/self/fd/$record" ] && [ ! -s "/proc/self/fd/$record" ] \
      && opened=1
    umask "$mask"
    set "$clobber"
  }
  [ -n "$opened" ] && ln -LT -- "/proc/self/fd/$record" "$EVIDENCE/miri-env.txt" 2> /dev/null && linked=1
  [ -z "$opened" ] || [ ! "$made" -ef "/proc/self/fd/$record" ] || rm -f -- "$made"
  [ -n "$linked" ] \
    || fail "the lane could not create miri-env.txt in the evidence for the check of the variables that survive clearing"
  # The lane's four exported variables match the filter, so `grep` exits 0 on a complete read.
  env -0 | LC_ALL=C grep -zaE '^(MIRI|RUSTFLAGS=|CARGO_ENCODED_RUSTFLAGS=|CARGO_BUILD_|CARGO_PROFILE_|CARGO_TARGET_|CARGO_ALIAS_|CARGO_HOST_|CARGO_UNSTABLE_|RUSTC_(WORKSPACE_)?WRAPPER=|CARGO_RESOLVER_LOCKFILE_PATH=)' \
    | LC_ALL=C sort -z | tr '\0' '\n' >&"$record" \
    || fail "the lane could not read its environment into miri-env.txt for the check of the variables that survive clearing"
  survivors=$(cat "/proc/self/fd/$record") \
    || fail "the lane could not read miri-env.txt back for the check of the variables that survive clearing"
  exec {record}>&-
  [ "$survivors" = "$(printf 'CARGO_ENCODED_RUSTFLAGS=\nCARGO_TARGET_DIR=%s\nMIRIFLAGS=%s\nMIRI_SYSROOT=%s' "$CARGO_TARGET_DIR" "$1" "$MIRI_SYSROOT")" ] \
    || fail "ambient Miri, rustc flag, profile, target, alias, host, unstable or lock file variables survived clearing"
  # Cargo's merged configuration files can define a target runner, a `miri` alias and a forced `[env]` value
  # such as MIRIFLAGS.
  judged inputs bash scripts/tool.sh cargo-config check --directory . --toolchain "$NIGHTLY" \
    --assigned CARGO_ENCODED_RUSTFLAGS --assigned CARGO_TARGET_DIR
  step setup deadline 4m cargo "+$NIGHTLY" miri setup
  version=$(cargo "+$NIGHTLY" miri --version)
  printf '%s\n' "${TOOLCHAIN_PINS[@]}" "- $version; MIRIFLAGS=$MIRIFLAGS" \
    "- build-time native pins, checked by preflight: SPDK $SPDK_VERSION at $SPDK_COMMIT; DPDK $DPDK_VERSION at $DPDK_COMMIT" \
    > "$EVIDENCE/pins.txt"
}

# Prints one line per entry of the inventory's $1 list at key $2.
declared() {
  bash scripts/tool.sh json-field --lines scripts/test-inventory.json "$1" "$2"
}

miri() {
  local ids
  commit_record
  interpreter "$CORPUS_FLAGS"
  mapfile -t ids < <(declared miri tests)
  RUN=(cargo "+$NIGHTLY" miri test --locked -p kestrike --lib -- --exact "${ids[@]}" --test-threads=1)
  # The run interprets the selected IDs in one process from one seed, so only the
  # whole command replays its schedule; a per-ID command replays a failure
  # that reproduces in isolation. The empty CARGO_ENCODED_RUSTFLAGS outranks
  # RUSTFLAGS and every rustflags config source, so a replay from another
  # shell compiles with the lane's flags.
  {
    printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="%s" %s\n' "$MIRIFLAGS" "${RUN[*]}"
    for id in "${ids[@]}"; do
      printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="%s" cargo +%s miri test --locked -p kestrike --lib -- --exact %s --test-threads=1\n' \
        "$MIRIFLAGS" "$NIGHTLY" "$id"
    done
  } > "$EVIDENCE/replay.txt"
  LIST=(deadline 10m cargo "+$NIGHTLY" miri test --locked -p kestrike --lib)
  listings --cfg miri
  judge 20m --cfg miri
  miri_controls
}

# Each negative control of the inventory's `miri` entry runs on its own and
# must produce a nonzero exit and its declared diagnostic. Miri interprets the library test
# harness's startup before it runs the selected control. Exit 124 is the
# deadline's stop, so a control that timed out fails whatever it printed and
# leaves 124 in exit.txt, as a stopped step does. Exit codes 129, 130, 137 and 143 indicate SIGHUP, SIGINT, SIGKILL and
# SIGTERM. A control with any of these codes fails even when its log contains the declared diagnostic. The lane records the
# code in exit.txt. controls.txt records each run's id, exit and whether the diagnostic
# appeared, and control-N.txt holds the log of line N's run; the receipt binds both, and credit reads each control's
# diagnostic and failed run from its own log, whose test must be the line's and whose flag the line must agree with.
miri_controls() {
  local id diagnostic code n=0 controls found
  controls=$(bash scripts/tool.sh lane-read miri-controls) \
    || fail "the inventory's miri controls are unreadable"
  : > "$EVIDENCE/controls.txt"
  while IFS=$'\t' read -r id diagnostic; do
    [ -n "$id" ] || continue
    n=$((n + 1))
    code=0
    deadline 5m cargo "+$NIGHTLY" miri test --locked -p kestrike --lib -- --exact "$id" --test-threads=1 \
      > "$EVIDENCE/control-$n.txt" 2>&1 || code=$?
    printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="%s" cargo +%s miri test --locked -p kestrike --lib -- --exact %s --test-threads=1\n' \
      "$MIRIFLAGS" "$NIGHTLY" "$id" >> "$EVIDENCE/replay.txt"
    found=absent
    ! grep -qF -- "$diagnostic" "$EVIDENCE/control-$n.txt" || found=found
    printf '%s\t%s\t%s\n' "$id" "$code" "$found" >> "$EVIDENCE/controls.txt"
    if [ "$code" -eq 125 ]; then
      printf '125\n' > "$EVIDENCE/exit.txt"
      fail "the exit of the Miri control $id was not read (125); a control passes on its own nonzero exit alone; see control-$n.txt"
    fi
    case $code in
      129 | 130 | 137 | 143)
        printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
        fail "the Miri control $id ended with $code, a stop by SIGHUP (129), SIGINT (130), SIGKILL (137) or SIGTERM (143); a control passes on its own nonzero exit alone; see control-$n.txt"
        ;;
    esac
    if [ "$code" -eq 0 ] || [ "$code" -eq 124 ] || [ "$found" != found ]; then
      [ "$code" -ne 124 ] || printf '124\n' > "$EVIDENCE/exit.txt"
      fail "the Miri control $id exited $code without the diagnostic '$diagnostic'; see control-$n.txt"
    fi
  done <<< "$controls"
  [ "$n" -gt 0 ] || fail "the inventory declares no miri control"
}

# The sweep's one rustc thread runs its seeds in order, so each seed's output
# stays one block. A refused sweep appends a one-seed replay for each seed the
# run reported failing before the lane fails.
miri_sweep() {
  local ids seeds flags seed
  commit_record
  seeds=$(bash scripts/tool.sh json-field scripts/test-inventory.json miri_sweep seeds)
  flags="-Zmiri-many-seeds=0..$seeds $PROVENANCE_FLAG -Zthreads=1"
  interpreter "$flags"
  mapfile -t ids < <(declared miri_sweep tests)
  RUN=(cargo "+$NIGHTLY" miri test --locked -p kestrike --lib -- --exact "${ids[@]}" --test-threads=1)
  printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="%s" %s\n' "$flags" "${RUN[*]}" > "$EVIDENCE/replay.txt"
  # A listing interprets no test, so one seed lists what every seed would.
  LIST=(deadline 10m cargo "+$NIGHTLY" miri test --locked -p kestrike --lib)
  MIRIFLAGS=$CORPUS_FLAGS
  listings --cfg miri-sweep
  MIRIFLAGS=$flags
  judge 30m --cfg miri-sweep || {
    sed -n 's/^FAILING SEED: \([0-9][0-9]*\).*/\1/p' "$EVIDENCE/run.txt" | while read -r seed; do
      printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="-Zmiri-seed=%s %s" %s\n' "$seed" "$PROVENANCE_FLAG" "${RUN[*]}"
    done >> "$EVIDENCE/replay.txt"
    fail "the sweep was refused: $(bash scripts/tool.sh json-field "$EVIDENCE/report.json" reason)"
  }
}

# Runner provisioning owns the checker installation. A job must refuse a
# missing or mismatched checker without installing packages or using sudo.
# The judgment also verifies the model closure and records the binary digest.
herdtools() {
  local herd version
  herd=$(command -v herd7) \
    || fail "herd7 is missing from PATH; provision herdtools7 $HERDTOOLS7 on the runner"
  version=$("$herd" -version) \
    || fail "herd7 -version failed; provision herdtools7 $HERDTOOLS7 on the runner"
  [[ "$version" == "$HERDTOOLS7,"* ]] \
    || fail "herd7 reports '$version'; the runner requires herdtools7 $HERDTOOLS7"
}

# herd7 loads a model file from its working directory or HERDLIB before its
# library directory, so every herd7 call runs from an empty directory with
# HERDLIB unset and absolute paths.
rc11() {
  local herd set held log test name code options argv work cleared root=$PWD
  local -a chosen
  commit_record
  herdtools
  herd=$(command -v herd7) || fail "herd7 is not installed"
  unset HERDLIB
  work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/rc11.XXXXXX")
  cd "$work"
  for set in "${RC11_SETS[@]}"; do
    held=$EVIDENCE log=identity chosen=()
    [ "$set" = "${RC11_SETS[0]}" ] || held=$EVIDENCE/$set log=identity-$set chosen=(--set "$set")
    [ ! -d "$held" ] || [ -r "$held" ] \
      || fail "the lane cannot list the evidence directory of the set $set to unlink an earlier run's records there, and starts no run of the set"
    cleared=$(set +h; command -p rm -f -- "$held"/herd-*.argv "$held"/herd-*.txt "$held"/herd-*.exit \
      "$held/exit.txt" "$EVIDENCE/$log.txt" 2>&1) \
      || fail "the lane could not unlink an earlier run's records of the set $set: ${cleared//$'\n'/; }"
    if [ -L "$held/graphs" ]; then
      cleared=$(set +h; command -p rm -f -- "$held/graphs" 2>&1) \
        || fail "the lane could not unlink the link at the graph directory of the set $set: ${cleared//$'\n'/; }"
    fi
    step "$log" bash "$root/scripts/tool.sh" judge-rc11 "${chosen[@]}" identity --herd7 "$herd" \
      --libdir "$(herd7 -libdir)" --evidence "$held"
    mapfile -t options < <(bash "$root/scripts/tool.sh" judge-rc11 "${chosen[@]}" options)
    mkdir -p "$held/graphs"
    # The judge reads herd-<test>.argv, so the record and the run share one array.
    for test in "$root/verification/$set/litmus"/*.litmus; do
      name=$(basename "$test" .litmus)
      # herd7 opens `<test>.dot` in its `-o` directory for writing. Unlinking the name first keeps herd7 from writing
      # through a link an earlier run left there.
      cleared=$(set +h; command -p rm -f -- "$held/graphs/$name.dot" 2>&1) \
        || fail "the lane could not unlink an earlier run's graph of the test $name: ${cleared//$'\n'/; }"
      argv=("$herd" "${options[@]}" -show prop -o "$held/graphs" "$test")
      printf '%s\n' "${argv[@]}" > "$held/herd-$name.argv"
      code=0
      deadline 1m "${argv[@]}" > "$held/herd-$name.txt" 2>&1 || code=$?
      printf '%s\n' "$code" > "$held/herd-$name.exit"
    done
  done
  cd "$root"
  for set in "${RC11_SETS[@]:1}" "${RC11_SETS[0]}"; do
    lock_check
    held=$EVIDENCE name=RC11 chosen=()
    [ "$set" = "${RC11_SETS[0]}" ] || held=$EVIDENCE/$set name=$set chosen=(--set "$set")
    code=0
    bash scripts/tool.sh judge-rc11 "${chosen[@]}" judge --evidence "$held" > /dev/null || code=$?
    [ "$code" -eq 0 ] && [ "$held" = "$EVIDENCE" ] || printf '%s\n' "$code" > "$held/exit.txt"
    [ "$code" -eq 0 ] || {
      printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
      fail "the $name judgment refused: $(bash scripts/tool.sh json-field "$held/report.json" reason)"
    }
  done
  LANE_JUDGED=1
}

kani_toolchain() {
  local root="$HOME/.cache/kestrike-kani/$KANI"
  # `cargo kani setup` extracts the bundle before installing the toolchain
  # `rust-toolchain-version` names and linking it at `toolchain`.
  if [ -x "$root/bin/cargo-kani" ] && [ -f "$root/home/complete" ] && [ -x "$root/home/kani-$KANI/toolchain/bin/cargo" ]; then
    return
  fi
  rm -rf "$root/home"
  "${STABLE_CARGO[@]}" install --locked --root "$root" kani-verifier --version "$KANI"
  KANI_HOME="$root/home" "$root/bin/cargo-kani" setup
  touch "$root/home/complete"
}

# Prints the seconds of a positive deadline written as N, Ns, Nm or Nh, N in base 10 of at most 6 digits.
seconds_of() {
  local seconds
  [[ $1 =~ ^([0-9]{1,6})([smh]?)$ ]] || return 1
  seconds=$((10#${BASH_REMATCH[1]}))
  case ${BASH_REMATCH[2]} in
    h) seconds=$((seconds * 3600)) ;;
    m) seconds=$((seconds * 60)) ;;
  esac
  [ "$seconds" -gt 0 ] || return 1
  echo "$seconds"
}

# Clears the ambient compiler configuration, sets its caller's `root` and `jobs`, the latter from the default worker
# count in its argument, provisions Kani and exports the environment of a Kani run.
kani_setup() {
  local survived
  root="$HOME/.cache/kestrike-kani/$KANI"
  # Cargo replaces or wraps rustc, retargets and reflags a build from these
  # variables and from every config file it discovers under CARGO_HOME and the
  # ancestors of its working directory. Configuration discovered from
  # `crates/kestrike` includes configuration inherited from the repository
  # root, where the run starts. The `cargo install` that builds `cargo-kani`
  # reads the same variables, so they are cleared ahead of provisioning.
  # Cargo also reads target-scoped overrides (`CARGO_TARGET_<TRIPLE>_RUSTFLAGS`,
  # `_LINKER`, `_RUNNER`), subcommand aliases (`CARGO_ALIAS_KANI`), the path
  # of the lock file it resolves from (`CARGO_RESOLVER_LOCKFILE_PATH`) and its
  # unstable switches (`CARGO_UNSTABLE_*`, `CARGO_UNSTABLE_HOST_CONFIG` among
  # them) from the environment.
  unset RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER \
    CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_TARGET CARGO_BUILD_TARGET_DIR CARGO_BUILD_BUILD_DIR \
    CARGO_BUILD_DEP_INFO_BASEDIR RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS RUSTUP_TOOLCHAIN \
    CARGO_RESOLVER_LOCKFILE_PATH "${!CARGO_TARGET_@}" "${!CARGO_HOST_@}" \
    "${!CARGO_PROFILE_@}" "${!CARGO_ALIAS_@}" "${!CARGO_UNSTABLE_@}"
  survived=$(env -0 | { LC_ALL=C grep -zaE '^(RUSTC(_WORKSPACE_WRAPPER|_WRAPPER)?=|RUSTFLAGS=|CARGO_ENCODED_RUSTFLAGS=|CARGO_BUILD_(RUSTC|RUSTFLAGS|TARGET|BUILD_DIR|DEP_INFO_BASEDIR)|CARGO_TARGET_|CARGO_HOST_|CARGO_PROFILE_|CARGO_ALIAS_|CARGO_UNSTABLE_|CARGO_RESOLVER_LOCKFILE_PATH=)' || [ "$?" -eq 1 ]; } \
    | LC_ALL=C cut -z -d= -f1 | LC_ALL=C sort -z | tr '\0' ' ') \
    || fail "the lane could not read its environment for the check of the overrides that survive clearing"
  [ -z "$survived" ] || fail "ambient compiler, flag, target, profile or lock file overrides survived clearing: $survived"
  # The runner's per-job bound is CARGO_BUILD_JOBS. The run defaults to the
  # caller's worker count, two for the pr profile and a comparison and four
  # for the scheduled profile, or to the bound where it is lower; KANI_JOBS
  # sets another count within the bound.
  # kani-driver holds each harness's parsed CBMC output, about half of the
  # run's memory, and holds more of it at once with every worker: under the
  # heavy runner's four-CPU quota and 12 GiB memory maximum the pr profile at
  # four workers is killed for memory with the allocator's default arenas.
  jobs="${KANI_JOBS:-$1}"
  [ -n "${KANI_JOBS:-}" ] || [ -z "${CARGO_BUILD_JOBS:-}" ] || [ "$jobs" -le "$CARGO_BUILD_JOBS" ] || jobs=$CARGO_BUILD_JOBS
  [ "$jobs" -ge 2 ] || fail "the Kani run would use -j $jobs; the Kani judge credits only a run of 2 or more workers"
  [ -z "${CARGO_BUILD_JOBS:-}" ] || [ "$jobs" -le "$CARGO_BUILD_JOBS" ] \
    || fail "KANI_JOBS=$jobs exceeds the per-job worker bound CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS"
  [ -z "$KANI_REFUSED" ] || fail "$KANI_REFUSED"
  unmounted "$KANI_PLACED/kani"
  (trap - ERR; set +h; command -p rm -rf --one-file-system --preserve-root=all -- "$KANI_PLACED/kani") \
    || fail "$KANI_PLACED/kani holds an entry the lane could not remove ahead of its build"
  step provision deadline 40m bash scripts/rust-lane.sh kani-toolchain
  export KANI_HOME="$root/home" PATH="$root/bin:$PATH" KANI_TARGET="$KANI_PLACED"
  # Two malloc arenas keep kani-driver's resident set about 1 GiB lower at
  # three workers.
  export MALLOC_ARENA_MAX=2
}

# Cargo writes libkestrike.d as the kestrike library's dependency record.
kani_built() {
  local -a found
  found=("$KANI_TARGET"/kani/*/debug/libkestrike.d)
  [ "${#found[@]}" -eq 1 ] && [ -f "${found[0]}" ] || return 1
  cat "${found[0]}" > "$EVIDENCE/$1"
}

kani_unbuilt() {
  (trap - ERR; set +h; command -p rm -f -- "$KANI_TARGET"/kani/*/debug/libkestrike.d)
}

kani() {
  local profile=$1 root batches names name code argv jobs cbmc total
  local index count stem remaining begun left listed=1 named=0 opened started _recorded inexact stopped=''
  # Clearing both batch filename patterns keeps the evidence specific to this run when the batch set changes.
  (trap - ERR; set +h; command -p rm -f -- "$EVIDENCE"/kani.{argv,txt,exit,end,d} "$EVIDENCE"/kani-*.{argv,txt,exit,end,d} \
    "$EVIDENCE"/kani-run.json{,.tmp} "$EVIDENCE/kani-list.json" \
    "$EVIDENCE/exit.txt" "$EVIDENCE/failure.txt" "$EVIDENCE/cargo-config.json" "$EVIDENCE/Cargo.lock" \
    "$EVIDENCE"/{config,list,inventory,identity,provision,judged}.txt ${OWN_SUMMARY:+"$OWN_SUMMARY"})
  commit_record
  # One line a batch, its harnesses separated by spaces: the profile's sorted harnesses cut in order by the
  # declared weights within the profile's `batch_budget`. The judge refuses a profile the declaration lacks, which
  # fails the lane before Kani is provisioned.
  judged batches bash scripts/tool.sh judge-kani batches --profile "$profile"
  [ -n "${batches[0]:-}" ] || fail "the $profile profile names no Kani harness"
  # The scheduled profile runs at four workers, the CPUs of a runner
  # service's quota: a worker is one single-threaded CBMC process. The
  # declaration gives each proof it weighs a batch of its own, where a second
  # worker has no harness to take, so the count acts on the batches of several
  # harnesses alone, and those hold the proofs of weight 1, whose processes
  # together stay far under the service's memory-high threshold at four: on
  # an aarch64 host under a runner service's limits the sixteen such batches
  # peaked at 3.25 GiB at the most, one reading a batch. docs/agents/ci.md
  # holds the figures; none is from the x86-64 runner.
  if [ "$profile" = pr ]; then kani_setup 2; else kani_setup 4; fi
  if [ "$profile" = pr ]; then
    export KANI_TOTAL="${KANI_TOTAL:-72m}"
  else
    export KANI_TOTAL="${KANI_TOTAL:-$((2 * KANI_MEASURED_SECONDS))s}"
  fi
  total=$(seconds_of "$KANI_TOTAL") || fail "KANI_TOTAL=$KANI_TOTAL is no positive deadline of N, Ns, Nm or Nh"
  step identity bash scripts/tool.sh judge-kani identity --kani-home "$KANI_HOME" --cargo-kani "$root/bin/cargo-kani" \
    --evidence "$EVIDENCE"
  judged _recorded bash scripts/tool.sh cargo-config record --directory crates/kestrike --toolchain "$NIGHTLY" \
    --output "$EVIDENCE/cargo-config.json"
  # `cargo kani list` requires a configuration record that `judge-genmc config` accepts.
  bash scripts/tool.sh judge-genmc config --evidence "$EVIDENCE" > "$EVIDENCE/config.txt" 2>&1 || listed=0
  inexact=$(bash scripts/tool.sh lane-read exact-names .) || named=$?
  [ "$named" -ne 1 ] || fail "$inexact"
  [ "$named" -eq 0 ] || fail "lane-read exact-names ended with status $named and judged no name of the checkout"
  # `cargo kani list` builds the package under Kani and writes kani-list.json in its directory. The lane removes that
  # file first, so the listing it judges is the one this step wrote.
  [ "$listed" -eq 0 ] || rm -f crates/kestrike/kani-list.json
  [ "$listed" -eq 0 ] \
    || step list deadline 20m env -C crates/kestrike CARGO_TARGET_DIR="$KANI_TARGET" cargo kani --lib list --format json
  [ "$listed" -eq 0 ] || [ -f crates/kestrike/kani-list.json ] || fail "cargo kani --lib list wrote no kani-list.json"
  [ "$listed" -eq 0 ] || mv crates/kestrike/kani-list.json "$EVIDENCE/kani-list.json"
  [ "$listed" -eq 0 ] || kani_built kani-list.d \
    || fail "cargo kani --lib list left no one dependency record of the library in its target directory"
  # A listing whose harnesses differ from the declaration credits no batch, so the run goes to the judgment, which
  # refuses it by name.
  [ "$listed" -eq 0 ] \
    || bash scripts/tool.sh judge-kani inventory --evidence "$EVIDENCE" > "$EVIDENCE/inventory.txt" 2>&1 || listed=0
  # The declaration's CBMC arguments close each command: Kani passes everything
  # after --cbmc-args through, so no Kani option may follow them.
  judged cbmc bash scripts/tool.sh judge-kani arguments
  [ "${#cbmc[@]}" -gt 0 ] || fail "the Kani declaration names no CBMC arguments"
  # Each batch is one `cargo kani` process, so kani-driver releases the parsed
  # CBMC output of a batch's harnesses when the batch exits. The batches run in
  # order in one target directory, which the listing built; each recompiles
  # kestrike with its harness list, reusing the dependencies, about 20
  # seconds on an aarch64 host. They share one total on the run record's
  # monotonic clock: each gets the whole seconds that remain. A batch that fails
  # is judged with the rest, so the run goes on to the next. The run stops when
  # the total runs out or a batch exits 125, 129, 130, 137 or 143. The lane
  # writes each batch's `$stem.argv` from the argument array that launches the
  # batch. The judge requires each batch's recorded `$stem.argv` to match the
  # declared command for that batch's harnesses. kani-run.json records
  # each batch as its child exits. Behind each batch the lane writes the line a
  # step writes, under the batch's stem, with the seconds the total left it as
  # its limit, and behind the last one the line `kani-run`, the seconds since
  # the record began beside the total: the measure the total is judged by.
  count=${#batches[@]}
  [ "$listed" -eq 1 ] || count=0
  bash scripts/tool.sh judge-kani record begin --profile "$profile" --evidence "$EVIDENCE" --workers "$jobs" \
    --cap "${CARGO_BUILD_JOBS:-}" --total "$total"
  opened=$SECONDS
  for ((index = 0; index < count; index++)); do
    stem=kani
    [ "$count" -eq 1 ] || stem=kani-$((index + 1))
    judged left bash scripts/tool.sh judge-kani record remaining --evidence "$EVIDENCE"
    # The judge prints the whole seconds the total leaves and the seconds since `begin`, with three decimals. The
    # first is the batch's limit and the second its recorded start, so any other answer fails the lane here,
    # before a batch's argv is written.
    [[ "${left[0]:-}" =~ ^[0-9]+\ [0-9]+\.[0-9]+$ ]] || fail "record remaining printed no deadline: ${left[0]:-}"
    read -r remaining begun <<< "${left[0]:-}"
    if [ "$remaining" -le 0 ]; then
      bash scripts/tool.sh judge-kani record timeout --evidence "$EVIDENCE" --index $((index + 1))
      break
    fi
    read -ra names <<< "${batches[index]}"
    argv=(cargo kani -p kestrike --lib --exact)
    for name in "${names[@]}"; do
      argv+=(--harness "$name")
    done
    argv+=(-j "$jobs" --output-format terse --target-dir "$KANI_TARGET" -Z unstable-options --cbmc-args "${cbmc[@]}")
    printf '%s\n' "${argv[@]}" > "$EVIDENCE/$stem.argv"
    kani_unbuilt
    # `lane-supervise` records the command's termination in `$EVIDENCE/$stem.end`; `wait` returns the supervisor's
    # status.
    code=0 started=$SECONDS
    deadline --drain --end "$EVIDENCE/$stem.end" "$remaining" "${argv[@]}" > "$EVIDENCE/$stem.txt" 2>&1 || code=$?
    echo "$stem took $((SECONDS - started)) s of its ${remaining}s deadline"
    kani_built "$stem.d" || echo "$stem left no one dependency record of the library"
    printf '%s\n' "$code" > "$EVIDENCE/$stem.exit"
    bash scripts/tool.sh judge-kani record batch --evidence "$EVIDENCE" --index $((index + 1)) --start "$begun"
    # The exit file and the batch's record stand ahead of the reading of the end file.
    [ "$code" -ne 137 ] || bash scripts/tool.sh lane-read killed "$stem" "$EVIDENCE/$stem.end"
    if [ "$code" -eq 124 ]; then
      bash scripts/tool.sh judge-kani record timeout --evidence "$EVIDENCE" --index $((index + 1))
      break
    fi
    case $code in
      125 | 129 | 130 | 137 | 143)
        stopped="$stem exited $code; the run stops at this batch"
        echo "$stopped"
        break
        ;;
    esac
  done
  echo "kani-run took $((SECONDS - opened)) s of its $KANI_TOTAL deadline"
  bash scripts/tool.sh judge-kani record complete --evidence "$EVIDENCE"
  lock_check
  cat Cargo.lock > "$EVIDENCE/Cargo.lock"
  code=0
  bash scripts/tool.sh judge-kani judge --profile "$profile" --kani-home "$KANI_HOME" --cargo-kani "$root/bin/cargo-kani" \
    --evidence "$EVIDENCE" > /dev/null || code=$?
  if [ "$code" -ne 0 ]; then
    printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
    fail "the Kani judgment refused: $(bash scripts/tool.sh json-field "$EVIDENCE/report.json" reason)${stopped:+ ($stopped)}"
  fi
  LANE_JUDGED=1
}

# Runs the named harnesses once without the declaration's CBMC arguments and, where the status `deadline` returns for
# that run is outside 125, 129, 130, 137 and 143, once under them, each with --export-json for every check. It records
# the command and that status of each run it starts in compare-<arm>.argv and compare-<arm>.exit. The status can come
# from the supervisor with no command started, as 125 where it cannot create the end file. It then runs the judge,
# which checks each run's records in order, the run without the arguments first,
# and compares the two exports only where both records pass.
# The judge reads compare-without.argv and compare-with.argv, so each record and its run share one array. A harness
# joins the declaration's `compared` list after this lane passes for it.
# The supervisor creates compare-<arm>.end ahead of the command's start and writes the command's end to it once it
# reaps the command. When the supervisor returns 137, `lane-read killed` reports what that file states; an unreadable
# file leaves unknown which of the command and the supervisor SIGKILL ended.
kani_compare() {
  local root jobs cbmc arm argv code name log report reason
  local -a stale
  [ "$#" -gt 0 ] || fail "usage: rust-lane.sh kani-compare HARNESS..."
  # The lane unlinks stale evidence names before opening its outputs, so a leftover symlink, hard link or FIFO
  # cannot redirect a write.
  stale=("$EVIDENCE/compare.json" "$EVIDENCE/compare.txt" "$EVIDENCE/exit.txt" "$EVIDENCE/failure.txt"
    "$EVIDENCE/provision.txt" "$EVIDENCE/judged.txt")
  [ -z "$OWN_SUMMARY" ] || stale+=("$OWN_SUMMARY")
  for arm in without with; do
    stale+=("$EVIDENCE/compare-$arm.argv" "$EVIDENCE/compare-$arm.txt" "$EVIDENCE/compare-$arm.exit"
      "$EVIDENCE/compare-$arm.end" "$EVIDENCE/compare-$arm.json")
  done
  (trap - ERR; set +h; command -p rm -f -- "${stale[@]}")
  commit_record
  kani_setup 2
  export CARGO_BUILD_BUILD_DIR="$KANI_TARGET/kani"
  export KANI_TOTAL="${KANI_TOTAL:-30m}"
  judged cbmc bash scripts/tool.sh judge-kani arguments
  [ "${#cbmc[@]}" -gt 0 ] || fail "the Kani declaration names no CBMC arguments"
  for arm in without with; do
    argv=(cargo kani -p kestrike --lib --exact)
    for name in "$@"; do
      argv+=(--harness "$name")
    done
    argv+=(-j "$jobs" --output-format terse --target-dir "$KANI_TARGET" -Z unstable-options --export-json "$EVIDENCE/compare-$arm.json")
    [ "$arm" = without ] || argv+=(--cbmc-args "${cbmc[@]}")
    printf '%s\n' "${argv[@]}" > "$EVIDENCE/compare-$arm.argv"
    # A log setup failure aborts the lane before the arm starts or writes `compare-$arm.exit`.
    { exec {log}> "$EVIDENCE/compare-$arm.txt"; } 2> /dev/null && [ -f "/proc/self/fd/$log" ] \
      || fail "the lane could not create compare-$arm.txt in the evidence as a file of its own, so the run $arm the cbmc arguments did not start"
    code=0
    deadline --end "$EVIDENCE/compare-$arm.end" "$KANI_TOTAL" "${argv[@]}" >&"$log" 2>&1 {log}>&- || code=$?
    exec {log}>&-
    printf '%s\n' "$code" > "$EVIDENCE/compare-$arm.exit"
    [ "$code" -ne 137 ] || bash scripts/tool.sh lane-read killed "compare-$arm" "$EVIDENCE/compare-$arm.end"
    case $code in 125 | 129 | 130 | 137 | 143) break ;; esac
  done
  # The failure message reads through `$reason` and `$report` so it uses the judge's output even if another process
  # replaces the evidence paths.
  { exec {report}> "$EVIDENCE/compare.json" {reason}> "$EVIDENCE/compare.txt"; } 2> /dev/null \
    && [ -f "/proc/self/fd/$report" ] && [ -f "/proc/self/fd/$reason" ] \
    || fail "the lane could not create compare.json and compare.txt in the evidence as files of its own, so it judged no comparison"
  code=0
  bash scripts/tool.sh judge-kani compare --evidence "$EVIDENCE" >&"$report" 2>&"$reason" {report}>&- {reason}>&- || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the comparison refused: $(tail -n 1 "/proc/self/fd/$reason") $(head -c 2000 "/proc/self/fd/$report")"
  exec {report}>&- {reason}>&-
}

# GenMC runs `cargo clean` and `cargo build` in the package it is given and
# links every bitcode file under its target/*/deps, so each case runs in its
# own copy beside the package: kernels/ holds no build state and the manifest
# path names the case. Case arguments after the profile run only those
# cases of the profile, refuse a case outside it, and return 0 before the
# judgment, leaving the report, the receipt and credit to a full-profile
# run; each case's raw output stays in the evidence for a caller that judges
# each case itself. A case-list run removes the report, receipt, credit and
# exit record of a full-profile run from its evidence directory, since it
# replaces the case outputs that judgment read.
genmc() {
  local profile=$1 key prefix std toolchain case code options cases root=$PWD package=verification/genmc/packages argv survived listed member _recorded
  local held record name
  local -A pinned=() counted=()
  shift
  commit_record
  rm -f "$EVIDENCE/cargo-config.json"
  key=$({ printf '%s\n' "$NIGHTLY"; sha256sum verification/genmc/provision.sh verification/genmc/patches/*.patch crates/kestrike-tools/src/tools/genmc_record/record.rs; } \
    | sha256sum | cut -c1-16)
  prefix="$HOME/.cache/kestrike-genmc/$key"
  [ -f "$prefix/identity.json" ] || step provision deadline 40m bash verification/genmc/provision.sh "$prefix"
  step identity bash scripts/tool.sh judge-genmc identity --toolchain "$prefix" --evidence "$EVIDENCE"
  std=$(bash scripts/tool.sh json-field "$EVIDENCE/identity.json" genmc_std path)
  toolchain=$(bash scripts/tool.sh json-field "$EVIDENCE/identity.json" rustc toolchain)
  ln -sfn "$std" "$package/genmc-std"
  mapfile -t options < <(bash scripts/tool.sh judge-genmc options)
  mapfile -t cases < <(bash scripts/tool.sh judge-genmc cases --profile "$profile")
  [ "${#cases[@]}" -gt 0 ] || fail "the $profile profile names no GenMC case"
  for case in "$@"; do
    member=0
    for listed in "${cases[@]}"; do
      [ "$case" != "$listed" ] || member=1
    done
    [ "$member" -eq 1 ] || fail "$case is no GenMC case of the $profile profile"
  done
  for case in "$@"; do
    member=0
    for listed in "$@"; do
      [ "$case" != "$listed" ] || member=$((member + 1))
    done
    [ "$member" -eq 1 ] || fail "$case is named more than once"
  done
  [ "$#" -eq 0 ] || cases=("$@")
  # Cargo replaces or wraps rustc, retargets and reflags a build, and takes
  # the lock file it resolves from, from these variables and from every config
  # file it discovers under CARGO_HOME and the ancestors of its working
  # directory. RUSTC names the identified toolchain's compiler and the empty
  # wrappers disable a configured one, both ahead of any config file; GenMC's
  # own `cargo build` inherits them.
  # `cargo-config record` writes a projection of Cargo's merged file
  # configuration for the judge, which refuses entries that shape the build.
  unset CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_TARGET CARGO_BUILD_TARGET_DIR \
    CARGO_BUILD_BUILD_DIR RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_RESOLVER_LOCKFILE_PATH \
    "${!CARGO_TARGET_@}" "${!CARGO_PROFILE_@}" "${!CARGO_HOST_@}" "${!CARGO_UNSTABLE_@}"
  # The `unset` drops each attribute a startup file gave one of the four names, so each export holds the value
  # written here.
  unset RUSTUP_TOOLCHAIN RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
  export RUSTUP_TOOLCHAIN=$NIGHTLY RUSTC="$toolchain/bin/rustc" RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER=''
  # The lane's four pins match the filter, so `grep` exits 0 on a complete read. `tr` writes each record of the
  # children's environment as one line and marks a line feed inside a record with the byte 1.
  held=$(env -0 | LC_ALL=C grep -zaE '^(RUSTUP_TOOLCHAIN=|RUSTC(_WORKSPACE_WRAPPER|_WRAPPER)?=|RUSTFLAGS=|CARGO_ENCODED_RUSTFLAGS=|CARGO_BUILD_(RUSTC|RUSTFLAGS|TARGET|BUILD_DIR)|CARGO_TARGET_|CARGO_PROFILE_|CARGO_HOST_|CARGO_UNSTABLE_|CARGO_RESOLVER_LOCKFILE_PATH=)' \
    | LC_ALL=C sort -z | LC_ALL=C tr '\n\0' '\001\n') \
    || fail "the lane could not read its environment for the check of the overrides that survive clearing"
  survived=
  while IFS= read -r record; do
    name=${record%%=*}
    case $record in
      "RUSTUP_TOOLCHAIN=$NIGHTLY" | "RUSTC=$toolchain/bin/rustc" | RUSTC_WRAPPER= | RUSTC_WORKSPACE_WRAPPER=)
        pinned[$name]=$record counted[$name]=$((${counted[$name]-0} + 1))
        ;;
      ?*) survived+="$name " ;;
    esac
  done <<< "$held"
  for name in RUSTUP_TOOLCHAIN RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER; do
    [ "${counted[$name]-0}" -eq 1 ] \
      || fail "the environment of the lane's children holds the lane's pin of $name ${counted[$name]-0} times, where the lane exported it once"
  done
  [ -z "$survived" ] || fail "ambient compiler, flag, target, profile or lock file overrides survived clearing: $survived"
  judged _recorded bash scripts/tool.sh cargo-config record --directory "$package/kernels" --output "$EVIDENCE/cargo-config.json"
  step config bash scripts/tool.sh judge-genmc config --evidence "$EVIDENCE"
  # Every case output goes, a wider profile's included, so the judge sees
  # this profile's runs alone.
  rm -f "$EVIDENCE"/genmc-*
  [ "$#" -eq 0 ] || rm -f "$EVIDENCE/report.json" "$EVIDENCE/receipt.json" "$EVIDENCE/credit.json" "$EVIDENCE/exit.txt"
  for case in "${cases[@]}"; do
    rm -rf "$package/run-$case"
    mkdir -p "$package/run-$case"
    cp -r "$package/kernels/Cargo.toml" "$package/kernels/Cargo.lock" "$package/kernels/build.rs" \
      "$package/kernels/src" "$package/kernels/ops" "$package/run-$case/"
    CASE=$case step "check-$case" deadline 5m cargo check --locked --manifest-path "$package/run-$case/Cargo.toml"
    argv=("$prefix/build/bin/genmc" "${options[@]}" "--dump-error-graph=$EVIDENCE/genmc-$case.dot"
      "$root/$package/run-$case/Cargo.toml")
    printf '%s\n' "${argv[@]}" > "$EVIDENCE/genmc-$case.argv"
    printf '%s\n' "CASE=$case" "${pinned[RUSTUP_TOOLCHAIN]}" "${pinned[RUSTC]}" "${pinned[RUSTC_WRAPPER]}" \
      "${pinned[RUSTC_WORKSPACE_WRAPPER]}" > "$EVIDENCE/genmc-$case.env"
    code=0
    CASE=$case deadline 15m "${argv[@]}" > "$EVIDENCE/genmc-$case.txt" 2>&1 || code=$?
    printf '%s\n' "$code" > "$EVIDENCE/genmc-$case.exit"
    find "$package/run-$case/target" -name '*.bc' -exec llvm-dis-22 {} -o - \; 2> /dev/null \
      | grep -oE '@llvm\.(uadd|usub)\.sat\.i64\(|@llvm\.[us](min|max)\.i64\(' | tr -d '@(' | sort -u \
      > "$EVIDENCE/genmc-$case.intrinsics" || true
  done
  [ "$#" -eq 0 ] || return 0
  lock_check
  code=0
  bash scripts/tool.sh judge-genmc judge --profile "$profile" --toolchain "$prefix" --evidence "$EVIDENCE" > /dev/null || code=$?
  if [ "$code" -ne 0 ]; then
    printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
    fail "the GenMC judgment refused: $(bash scripts/tool.sh json-field "$EVIDENCE/report.json" reason)"
  fi
  LANE_JUDGED=1
}

# The cache entry appears only when the digest-checked, fully extracted staging directory is renamed into place,
# so the next run retries installation after an interrupted fetch or extraction.
verus_install() {
  local prefix=$1 url=$2 digest=$3 staging=$1.partial
  rm -rf --one-file-system --preserve-root=all -- "$prefix" "$staging"
  mkdir -p "$staging"
  step fetch deadline 10m curl -fsSL -o "$staging/verus.zip" "$url"
  [ "$(sha256sum "$staging/verus.zip" | cut -d' ' -f1)" = "$digest" ] \
    || fail "the Verus archive digest differs from the declared $digest"
  step unpack unzip -q "$staging/verus.zip" -d "$staging"
  rm "$staging/verus.zip"
  mv -T -- "$staging" "$prefix"
}

verus() {
  local url digest toolchain version prefix bin code=0 verdict=0 argv library refusal
  commit_record
  refusal=$(bash scripts/tool.sh judge-verus command 2>&1 > "$EVIDENCE/verus.argv") \
    || fail "the Verus command declaration was refused${refusal:+: ${refusal##*$'\n'}}"
  mapfile -t argv < "$EVIDENCE/verus.argv"
  [ -n "${argv[0]:-}" ] || fail 'the Verus command declaration has no executable'
  read -r url digest toolchain version < <(bash scripts/tool.sh lane-read verus verification/verus/expected.json)
  [[ $version =~ ^[0-9A-Za-z][0-9A-Za-z._+-]*$ ]] \
    || fail "the declared Verus version $version names no entry of the tool cache; the lane removes no other path"
  prefix=$HOME/.cache/kestrike-verus/$version
  bin=$prefix/verus-x86-linux
  [ -d "$prefix" ] || verus_install "$prefix" "$url" "$digest"
  step toolchain rustup toolchain install "$toolchain" --profile minimal
  export VERUS_Z3_PATH="$bin/z3"
  if ! bash scripts/tool.sh judge-verus identity --verus "$bin/verus" --evidence "$EVIDENCE" > "$EVIDENCE/identity.txt" 2>&1; then
    verus_install "$prefix" "$url" "$digest"
    step identity bash scripts/tool.sh judge-verus identity --verus "$bin/verus" --evidence "$EVIDENCE"
  fi
  export PATH="$bin:$PATH"
  rm -rf verification/verus/target
  mkdir -p verification/verus/target/verus
  deadline 20m env -C verification/verus "${argv[@]}" > "$EVIDENCE/verus.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/verus.exit"
  # Exit 125 signals an unread exit status or an incomplete stop. The lane fails before evaluating the Verus result.
  if [ "$code" -eq 125 ]; then
    printf '125\n' > "$EVIDENCE/exit.txt"
    fail "the exit of the Verus run was not read, or its stop did not complete (125); the lane judges no run behind it; see verus.txt"
  fi
  case $code in
    129 | 137)
      printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
      fail "the Verus run ended with $code, a stop by SIGHUP (129) or SIGKILL (137); the lane judges no run behind it; see verus.txt"
      ;;
  esac
  cat verification/verus/target/verus/kestrike_verus.d > "$EVIDENCE/verus.d" 2>/dev/null || true
  target_dir
  step check deadline 15m "${STABLE_CARGO[@]}" check --locked -p kestrike --lib --message-format=json-render-diagnostics
  # The check's artifact message identifies its library dep-info even when the check reuses existing output and the
  # shared target directory holds other kestrike units.
  library=$(bash scripts/tool.sh lane-read check-record "$EVIDENCE/check.txt")
  cat "$library" > "$EVIDENCE/cargo.d"
  step tree "${STABLE_CARGO[@]}" tree --locked -p kestrike -e normal,build --prefix none --target all
  lock_check
  bash scripts/tool.sh judge-verus judge --evidence "$EVIDENCE" > /dev/null || verdict=$?
  if [ "$verdict" -ne 0 ]; then
    printf '%s\n' "$verdict" > "$EVIDENCE/exit.txt"
    fail "the Verus judgment refused: $(bash scripts/tool.sh json-field "$EVIDENCE/report.json" reason)"
  fi
  LANE_JUDGED=1
}

# The JDK and the TLA+ tools jar are fetched once per declared digest into the runner's cache; the cache entry appears
# only when the digest-checked, fully extracted staging directory is renamed into place.
tlc_install() {
  local prefix=$1 staging=$1.partial java jar
  [ -n "${GH_TOKEN:-}" ] \
    || fail "GH_TOKEN must grant read access to the TLA+ tools release asset; locally, export GH_TOKEN=\$(gh auth token)"
  read -r java jar < <(bash scripts/tool.sh lane-read tlc-urls verification/tlc/expected.json) \
    || fail "the lane could not read the declared URLs of the TLC tools"
  [[ $jar == https://api.github.com/* ]] \
    || fail "the declared TLA+ tools jar stands at $jar, and the lane sends GH_TOKEN to https://api.github.com/ alone"
  rm -rf --one-file-system --preserve-root=all -- "$prefix" "$staging" \
    || fail "the lane could not remove the tool cache entry $prefix ahead of its install"
  mkdir -p "$staging/jdk" || fail "the lane could not make $staging/jdk"
  step fetch deadline 10m curl -fsSL -o "$staging/jdk.tar.gz" "$java"
  step fetch tlc_fetch_jar "$staging" "$jar"
  bash scripts/tool.sh lane-read tlc-digests verification/tlc/expected.json \
    | (cd "$staging" && sha256sum --check --strict --quiet) || fail "a TLC tool archive differs from its declared digest"
  step unpack tar -xzf "$staging/jdk.tar.gz" -C "$staging/jdk" --strip-components=1
  rm "$staging/jdk.tar.gz" || fail "the lane could not remove the JDK archive from $staging"
  mv -T -- "$staging" "$prefix" || fail "the lane could not put the TLC install in place at $prefix"
}

# curl reads the authorization header from a mode-0600 file to keep GH_TOKEN out of its argument list.
tlc_fetch_jar() {
  local staging=$1 url=$2 auth=$1/jar.auth code=0
  (umask 077 && printf 'Authorization: Bearer %s\n' "$GH_TOKEN" > "$auth") \
    || fail "the lane could not write the header file $auth"
  deadline 5m curl -q -fsSL --proto '=https' --proto-redir '=https' -H "@$auth" -H "Accept: application/octet-stream" \
    -o "$staging/tla2tools.jar" "$url" || code=$?
  rm -f "$auth" || fail "the lane could not remove the header file $auth"
  return "$code"
}

tlc_prefix() {
  bash scripts/tool.sh lane-read tlc-prefix verification/tlc/expected.json | sed "s|^|$HOME/.cache/kestrike-tlc/|"
}

tlc_tools() {
  local prefix=$1 cache=$HOME/.cache/kestrike-tlc differs
  local -a compared=(bash scripts/tool.sh judge-tlc installed --jdk "$prefix/jdk" --jar "$prefix/tla2tools.jar")
  [[ $prefix == "$cache"/* && ${prefix#"$cache"/} =~ ^[0-9a-f]{16}-[0-9a-f]{16}$ ]] \
    || fail "the TLC tool cache entry is not 16 lowercase hexadecimal digits of each declared digest under $cache: $prefix; the lane makes and removes no other path"
  if [ -f "$prefix/tla2tools.jar" ]; then
    differs=$("${compared[@]}" 2>&1) && return
    differs="the lane starts nothing of the cached TLC install, which did not pass the comparison with its declaration: ${differs##*$'\n'}"
    [ -n "${GH_TOKEN:-}" ] || fail "$differs; with GH_TOKEN the lane installs it anew"
    echo "$differs; the lane installs it anew"
    CACHE_DIFFERS=$differs
  fi
  tlc_install "$prefix"
  CACHE_DIFFERS=
  differs=$("${compared[@]}" 2>&1) \
    || fail "the TLC tools differ from their declaration behind their install: ${differs##*$'\n'}"
}

tlc() {
  local profile=$1 prefix workers code=0 verdict=0 argv jar output began limit allowance
  commit_record
  prefix=$(tlc_prefix)
  step tlctools tlc_tools "$prefix"
  workers=$(bash scripts/tool.sh json-field verification/tlc/expected.json workers)
  export PATH="$prefix/jdk/bin:$PATH"
  # The TLC runner prints the canonical output path
  # on its `Evidence:` line, so the judge compares them as written.
  jar=$(realpath "$prefix/tla2tools.jar") && output=$(realpath -m "$EVIDENCE/tlc") || fail "the TLC paths do not resolve"
  step identity bash scripts/tool.sh judge-tlc identity --java "$prefix/jdk/bin/java" --jar "$jar" \
    --evidence "$EVIDENCE"
  argv=(bash scripts/tool.sh tla-check --jar "$jar" --workers "$workers" --tier "$profile" --output "$output")
  printf '%s\n' "${argv[@]}" > "$EVIDENCE/tlc.argv"
  # The run's limit is what the tool check and identity left of the lane's
  # allowance, twice TLC_MEASURED_SECONDS, since the lane started, so a cold
  # tool install shortens the run and the workflow step, which holds the
  # allowance and five minutes, keeps those five for the 30-second shutdown
  # grace period and the judgment. Behind the run the lane writes the
  # line a step writes, under the name `tlc`: the run's seconds beside that
  # limit. Behind the judgment it writes the line `tlc-lane`: its seconds
  # since its start, the figure TLC_MEASURED_SECONDS is of, beside the
  # allowance.
  began=$SECONDS
  allowance=$((2 * TLC_MEASURED_SECONDS))
  limit=$((allowance - began))s
  deadline "$limit" "${argv[@]}" > "$EVIDENCE/tlc.txt" 2>&1 || code=$?
  echo "tlc took $((SECONDS - began)) s of its $limit deadline"
  printf '%s\n' "$code" > "$EVIDENCE/tlc.exit"
  # Exit 125 signals an unread exit status or an incomplete stop. The lane fails before evaluating the TLC result.
  if [ "$code" -eq 125 ]; then
    printf '125\n' > "$EVIDENCE/exit.txt"
    fail "the exit of the model check was not read, or its stop did not complete (125); the lane judges no run behind it; see tlc.txt"
  fi
  case $code in
    129 | 137)
      printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
      fail "the model check ended with $code, a stop by SIGHUP (129) or SIGKILL (137); the lane judges no run behind it; see tlc.txt"
      ;;
  esac
  cp "$EVIDENCE/tlc/results.json" "$EVIDENCE/results.json" 2>/dev/null || true
  lock_check
  commit_check
  bash scripts/tool.sh judge-tlc judge --profile "$profile" --evidence "$EVIDENCE" > /dev/null || verdict=$?
  echo "tlc-lane took $SECONDS s of its ${allowance}s allowance"
  if [ "$verdict" -ne 0 ]; then
    printf '%s\n' "$verdict" > "$EVIDENCE/exit.txt"
    fail "the TLC judgment refused: $(bash scripts/tool.sh json-field "$EVIDENCE/report.json" reason)"
  fi
  LANE_JUDGED=1
}

# The JDK, Node.js, Apalache and Quint archives are fetched once per declared digest into the runner's cache, and the cache
# entry appears only when every digest-checked archive is installed and the staging directory is renamed into place.
# `verification/quint/package-lock.json` pins each dependency's version and integrity, so `npm ci` installs the same tree
# after later registry releases, and the staged Node.js and `node_modules` trees must match their declared digests before
# the entry is published.
quint_install() {
  local prefix=$1 apalache=$2 staging=$1.partial name sha url archives
  archives=$(bash scripts/tool.sh lane-read quint-archives verification/quint/expected.json) \
    || fail "the lane could not read the declared Quint tool archives"
  rm -rf --one-file-system --preserve-root=all -- "$prefix" "$staging" \
    || fail "the lane could not remove the tool cache entry $prefix ahead of its install"
  mkdir -p "$staging/jdk" "$staging/node" "$staging/home/$apalache" "$staging/npm" || fail "the lane could not make $staging"
  while read -r name sha url; do
    step fetch deadline 10m curl -fsSL -o "$staging/$name" "$url"
    printf '%s  %s\n' "$sha" "$name" >> "$staging/archives.sha256" || fail "the lane could not write $staging/archives.sha256"
  done <<< "$archives"
  (cd "$staging" && sha256sum --check --strict --quiet archives.sha256) || fail "a Quint tool archive differs from its declared digest"
  step unpack tar -xzf "$staging/jdk.tar.gz" -C "$staging/jdk" --strip-components=1
  step unpack tar -xJf "$staging/node.tar.xz" -C "$staging/node" --strip-components=1
  step unpack tar -xzf "$staging/apalache.tgz" -C "$staging/home/$apalache"
  # The lockfile resolves Quint as `file:quint.tgz` beside it.
  cp verification/quint/package.json verification/quint/package-lock.json "$staging/npm/" \
    && mv "$staging/quint.tgz" "$staging/npm/quint.tgz" || fail "the lane could not stage the Quint package in $staging/npm"
  step npm deadline 10m "$staging/node/bin/node" "$staging/node/bin/npm" ci --prefix "$staging/npm" \
    --no-audit --no-fund --ignore-scripts
  # The declared digest covers the installed packages alone, without npm's hidden lockfile.
  rm "$staging/npm/node_modules/.package-lock.json" "$staging/npm/quint.tgz" \
    "$staging/jdk.tar.gz" "$staging/node.tar.xz" "$staging/apalache.tgz" "$staging/archives.sha256" \
    || fail "the lane could not remove the archives and npm's lockfile from $staging"
  step trees bash scripts/tool.sh judge-quint trees --node "$staging/node" --modules "$staging/npm/node_modules"
  mv -T -- "$staging" "$prefix" || fail "the lane could not put the Quint install in place at $prefix"
}

# Quint looks for Apalache under `QUINT_HOME/apalache-dist-VERSION`.
quint_apalache() {
  bash scripts/tool.sh lane-read quint-apalache verification/quint/expected.json
}

# The prefix names every archive digest and the declared `node_modules` digest, so a changed archive or Quint tree pin
# installs afresh.
quint_prefix() {
  bash scripts/tool.sh lane-read quint-prefix verification/quint/expected.json | sed "s|^|${HOME-}/.cache/kestrike-quint/|"
}

# Lanes that share a cache entry share the lock file beside it, which no install removes. `locked`, a local of
# quint_tools, is its descriptor: it stays open behind that function, and the lock on it goes with its last close, in
# the lane's shell or in a child that kept it. A lane runs the tools under the shared lock and installs under the
# exclusive one. Between the two kinds the lane can hold neither, and another lane can install there, so quint_tools
# compares the entry behind each lock. Each wait is 3600 seconds, and 75 is the status of a wait that passed them.
quint_lock() {
  local code=0
  deadline 61m flock "$1" -w 3600 -E 75 "$locked" || code=$?
  [ "$code" -ne 75 ] \
    || fail "the lock $lock of the Quint tool cache entry did not come free for this lane within 3600 seconds"
  [ "$code" -eq 0 ] \
    || fail "the lane could not take the lock $lock of the Quint tool cache entry: status $code"
}

# quint_cached reads `prefix` and `compared` of quint_tools, and passes where the entry holds the install that the
# declaration names. Behind a comparison that fails, CACHE_DIFFERS holds its last line.
quint_cached() {
  local differs
  CACHE_DIFFERS=
  [ -x "$prefix/npm/node_modules/.bin/quint" ] || return
  differs=$("${compared[@]}" 2>&1) && return
  CACHE_DIFFERS="the lane starts nothing of the cached Quint install, which did not pass the comparison with its declaration: ${differs##*$'\n'}"
  return 1
}

quint_tools() {
  local prefix=$1 apalache=$2 cache=${HOME-}/.cache/kestrike-quint differs lock=$1.lock locked=
  local -a compared
  # A search path splits at each colon, and a relative entry names another directory in a child that runs elsewhere,
  # so under such a `HOME` the bare name could reach another `quint` or `node`.
  [[ ${HOME-} == /* && $HOME != *:* ]] \
    || fail "HOME is no absolute path without a colon, so the pinned Quint cannot be one entry of the lane's search path: ${HOME-}"
  [[ $prefix == "$cache"/* && ${prefix#"$cache"/} =~ ^[0-9a-f]{12}(-[0-9a-f]{12}){4}$ ]] \
    || fail "the Quint tool cache entry is not 12 lowercase hexadecimal digits of each declared digest under $cache: $prefix; the lane removes no other path"
  [[ $apalache =~ ^apalache-dist-[0-9A-Za-z][0-9A-Za-z._+-]*$ ]] \
    || fail "the declared Apalache version gives ${apalache:-no name}, which names no one directory of the Quint tool cache entry; the lane makes no other path"
  compared=(bash scripts/tool.sh judge-quint installed --jdk "$prefix/jdk" --node "$prefix/node"
    --apalache "$prefix/home/$apalache" --modules "$prefix/npm/node_modules")
  # An open through a link would lock the file it names, which an install can remove.
  [[ ! -L $lock && ( ! -e $lock || -f $lock ) ]] \
    || fail "the lock $lock of the Quint tool cache entry is a link or no regular file"
  mkdir -p -- "$cache" && { exec {locked}<> "$lock"; } 2> /dev/null \
    || fail "the lane could not open the lock $lock of the Quint tool cache entry"
  quint_lock -s
  quint_cached && return
  quint_lock -x
  if ! quint_cached; then
    [ -z "$CACHE_DIFFERS" ] || echo "$CACHE_DIFFERS; the lane installs it anew"
    quint_install "$prefix" "$apalache"
    CACHE_DIFFERS=
    differs=$("${compared[@]}" 2>&1) \
      || fail "the Quint tools differ from their declaration behind their install: ${differs##*$'\n'}"
  fi
  quint_lock -s
  quint_cached || fail "the Quint tool cache entry $prefix did not pass its comparison behind the lane's second shared lock"
}

# Judges the Quint evidence under EVIDENCE, a single run's or a join's, and records the verdict's code.
quint_judge() {
  local verdict=0
  (trap - ERR; set -C; printf 'pending\n' > "$EVIDENCE/exit.txt") \
    || fail "the lane could not create exit.txt in the evidence ahead of the Quint judge"
  bash scripts/tool.sh judge-quint judge --evidence "$EVIDENCE" > /dev/null || verdict=$?
  if [ "$verdict" -ne 0 ]; then
    printf '%s\n' "$verdict" >| "$EVIDENCE/exit.txt"
    [ -f "$EVIDENCE/report.json" ] || fail "the Quint judge exited $verdict and wrote no report"
    fail "the Quint judgment refused: $(bash scripts/tool.sh json-field "$EVIDENCE/report.json" reason)"
  fi
  LANE_JUDGED=1
}

# `quint` runs model cases with pinned tools; `judge-quint` evaluates the evidence. Given a shard index, `quint` runs
# that shard's cases under the run the environment names, GitHub's run and attempt or a host run's name, and
# leaves the judgment to the join. With `join` it runs no case: EVIDENCE/shards holds a copy of each shard's
# evidence directory under the name that shard's lane printed, and the judge rejudges both as the run the
# environment names and writes the lane's receipt.
quint() {
  local prefix apalache tlc workers code=0 shard=$1 names name resolved refusal made head started read=0 capture
  local kind=run
  local -a argv identity=() artifact=() _sources=() inputs=() built old=()
  local -a own=(env -u GIT_LITERAL_PATHSPECS -u GIT_GLOB_PATHSPECS -u GIT_NOGLOB_PATHSPECS -u GIT_ICASE_PATHSPECS
    GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL=)
  local -a assigned=(--assigned CARGO_PROFILE_DEV_OPT_LEVEL --assigned CARGO_PROFILE_DEV_DEBUG --assigned CARGO_TARGET_DIR)
  # A reused EVIDENCE directory can contain `cargo-config.json` and `config.txt` from an earlier run.
  local -a records=(results.json quint.exit quint.argv report.json receipt.json credit.json exit.txt failure.txt
    cargo-config.json config.txt)
  # Before invoking the judge, the join removes the first seven `joined` entries from EVIDENCE.
  local -a joined=(receipt.json report.json credit.json failure.txt cargo-config.json config.txt exit.txt
    quint-shards.json pins.txt)
  export GIT_NO_REPLACE_OBJECTS=1
  [ "$shard" != join ] || kind=join
  # `lane-read evidence` prints the refusal reason. On status 1, the lane preserves EVIDENCE. On status 3,
  # `fail` writes the refusal reason to `failure.txt`.
  refusal=$( (bash scripts/tool.sh lane-read evidence "$kind" "$EVIDENCE" "$shard" "${NAMED[@]}") && printf 0 || printf '%s' "$?")
  case $refusal in
    0) ;;
    *$'\n'1)
      [ "$STARTING" != stopped ] || exit 143
      fail "${refusal%$'\n'1}"
      ;;
    *$'\n'3)
      QUINT_UNCHECKED=
      fail "${refusal%$'\n'3}"
      ;;
    *)
      [[ $refusal =~ ^[1-9][0-9]*$ ]] || refusal=125
      printf 'rust-lane.sh: the tool lane-read did not check EVIDENCE and ended with status %s; the lane leaves EVIDENCE as it stands\n' "$refusal" >&2
      exit "$refusal"
      ;;
  esac
  [ -n "$QUINT_PHYSICAL" ] || [ "$STARTING" != stopped ] || exit 143
  [ -n "$QUINT_PHYSICAL" ] || fail "EVIDENCE cannot be entered at $EVIDENCE, whose earlier records a Quint $kind removes"
  resolved=$QUINT_PHYSICAL
  QUINT_UNCHECKED=
  mkdir -p -- "$EVIDENCE" || fail "the Quint lane could not make EVIDENCE at $EVIDENCE"
  if [ "$kind" = join ]; then
    # The judge's writer and the tool `verify-receipts credit` refuse an evidence directory that is a link. The judge then
    # writes no report, where the lane reads a refusal's reason, so the join names the link itself, ahead of the judge.
    [ ! -L "$EVIDENCE" ] || fail "the Quint join reads EVIDENCE as it is named, and $EVIDENCE is a symbolic link"
    [ -d "$EVIDENCE/shards" ] || fail "the Quint join needs both shards' evidence under $EVIDENCE/shards"
    for name in "${joined[@]:0:7}"; do old+=("$EVIDENCE/$name"); done
    rm -f -- "${old[@]}"
    started=$STARTING STARTING=''
    [ "$started" != stopped ] || on_signal
    quint_judge
    return
  fi
  # `rm` continues with the remaining records after an unlink fails.
  for name in "${records[@]}"; do old+=("$resolved/$name"); done
  rm -f -- "${old[@]}"
  started=$STARTING STARTING=''
  [ "$started" != stopped ] || on_signal
  rm -rf --one-file-system "$resolved/quint"
  if [ -n "$shard" ]; then
    # A shard's evidence joins under its run's name, so a shard whose environment names no one run ends here,
    # ahead of the tools, with the judge's line.
    judged artifact bash scripts/tool.sh judge-quint artifact --shard "$shard"
    echo "Quint shard $shard's evidence joins as shards/${artifact[0]}"
    names=$(bash scripts/tool.sh judge-quint shard --shard "$shard") || fail "could not select Quint shard $shard"
    [ -n "$names" ] || fail "Quint shard $shard selected no cases"
    identity=(--shard "$shard")
  fi
  # The Connect replay case builds the library tests under the workspace profile and the pinned stable.
  export RUSTUP_TOOLCHAIN="$STABLE" CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  target_dir
  judged inputs bash scripts/tool.sh cargo-config check --directory . "${assigned[@]}"
  prefix=$(quint_prefix)
  apalache=$(quint_apalache)
  step quinttools quint_tools "$prefix" "$apalache"
  if [ -n "$shard" ]; then
    prefix=$(cd "$prefix" && pwd -P && printf x)
    prefix=${prefix%$'\nx'}
    [[ $prefix != *:* ]] \
      || fail "the Quint tool cache entry resolves to a path with a colon, which cannot be one entry of the lane's search path: $prefix"
    EVIDENCE=$resolved
  fi
  workers=$(bash scripts/tool.sh json-field verification/quint/expected.json workers)
  export PATH="$prefix/jdk/bin:$prefix/node/bin:$PATH" QUINT_HOME="$prefix/home"
  # An empty revision represents an unborn HEAD to `judge-quint sources`. `LC_ALL=C` keeps Git's failure line
  # untranslated for the comparison. The lane aborts on any other `show-ref` failure.
  capture=$(mktemp) || fail "mktemp could not make the file for the read of HEAD"
  deadline 60s "${own[@]}" LC_ALL=C git show-ref --verify --hash HEAD > "$capture" 2>&1 || read=$?
  head=$(cat "$capture") || head=
  rm -f -- "$capture"
  if [ "$read" -eq 0 ]; then
    [[ $head =~ ^([0-9a-f]{40}|[0-9a-f]{64})$ ]] \
      || fail "git show-ref printed no commit ID for HEAD: ${head%%$'\n'*}"
  elif [ "$read" -eq 124 ]; then
    fail "git show-ref --verify --hash HEAD did not end within its 60s deadline"
  elif [ "$head" = "fatal: 'HEAD' - not a valid ref" ]; then
    head=
  else
    fail "git show-ref could not read the checkout's commit: ${head%%$'\n'*}"
  fi
  step identity bash scripts/tool.sh judge-quint identity --java "$prefix/jdk/bin/java" --node "$prefix/node/bin/node" \
    --apalache "$prefix/home/$apalache" \
    --quint "$prefix/npm/node_modules/.bin/quint" --evidence "$EVIDENCE" "${identity[@]}"
  judged _sources bash scripts/tool.sh judge-quint sources --revision "$head"
  tlc=$(tlc_prefix)
  step tlctools tlc_tools "$tlc"
  TLA_TOOLS_JAR=$(realpath "$tlc/tla2tools.jar") || fail "the path of the TLA+ tools jar does not resolve: $tlc/tla2tools.jar"
  export TLA_TOOLS_JAR
  unset -v QUINT_TOOLS
  trap '[ -z "${QUINT_TOOLS-}" ] || rm -rf "$QUINT_TOOLS"' EXIT
  mkdir -p target || fail "the Quint lane could not make the directory target for its tools build"
  QUINT_TOOLS=$(mktemp -d target/quint-tools.XXXXXX) || fail "mktemp could not make the Quint lane's tools directory under target"
  made=$(cd "$QUINT_TOOLS" && pwd -P && printf x) || fail "the Quint lane's tools directory $QUINT_TOOLS cannot be entered"
  QUINT_TOOLS=${made%$'\nx'}
  step quint-tools deadline 30m bash scripts/tool.sh --fresh-build "$QUINT_TOOLS" binder_fixtures --help
  built=("$QUINT_TOOLS"/*/debug/kestrike-tools)
  [ "${#built[@]}" -eq 1 ] && [ -x "${built[0]}" ] || fail "the tools' build left no one binary under $QUINT_TOOLS"
  export KESTRIKE_REPLAY_TOOLS=${built[0]}
  # One start a run, a single run's or the first shard's, holds the TLA+ texts under `tla/` to the Quint modules
  # that they are made from.
  [ "${shard:-0}" != 0 ] || step quint-compiled deadline 10m bash scripts/tool.sh quint-check compiled \
    --quint "$prefix/npm/node_modules/.bin/quint" --output "$QUINT_TOOLS/compiled"
  argv=(bash scripts/tool.sh quint-check --quint "$prefix/npm/node_modules/.bin/quint" --workers "$workers"
    --output "$EVIDENCE/quint")
  if [ -n "$shard" ]; then
    while IFS= read -r name; do argv+=(--case "$name"); done <<< "$names"
  fi
  printf '%s\n' "${argv[@]}" > "$EVIDENCE/quint.argv"
  deadline 600m "${argv[@]}" > "$EVIDENCE/quint.txt" 2>&1 || code=$?
  rm -rf "$QUINT_TOOLS"
  trap - EXIT
  judged _sources bash scripts/tool.sh judge-quint sources --revision "$head"
  judged inputs bash scripts/tool.sh cargo-config check --directory . "${assigned[@]}"
  lock_check
  printf '%s\n' "$code" > "$EVIDENCE/quint.exit"
  cp "$EVIDENCE/quint/results.json" "$EVIDENCE/results.json" 2>/dev/null || true
  if [ -n "$shard" ]; then
    [ "$code" -eq 0 ] || fail "Quint shard $shard's runner exited $code"
    return
  fi
  quint_judge
}

# The fuzz lane $1, `fuzz` or `fuzz-smoke`: the doctests of the crates that hold `compile_fail` blocks, run under
# the pinned nightly; then the frame target and the worker's campaign and parser targets, each for the seconds its
# inventory row declares.
fuzz() {
  local dir=crates/kestrike/fuzz seeds runs code listing lse=()
  commit_record
  read -r FRAME_SECONDS CAMPAIGN_SECONDS RECORD_SECONDS WIRE_SECONDS < <(bash scripts/tool.sh lane-read fuzz-seconds "$1")
  toolchain_pins
  printf '%s\n' "${TOOLCHAIN_PINS[@]}" \
    "- release codegen units $LIBRARY_TEST_UNITS (CARGO_PROFILE_RELEASE_CODEGEN_UNITS), the instrumented worker build" \
    "- release LTO $LIBRARY_TEST_LTO (CARGO_PROFILE_RELEASE_LTO), the instrumented worker build" \
    > "$EVIDENCE/pins.txt"
  target_dir fuzz
  unmounted "$EVIDENCE/seeds" "$EVIDENCE/artifacts"
  rm -rf --one-file-system --preserve-root=all "$EVIDENCE/seeds" "$EVIDENCE/artifacts"
  mkdir -p "$EVIDENCE/seeds" "$EVIDENCE/artifacts"
  listing=$(mktemp) || fail "mktemp could not make the file for the listing of the frame corpus"
  deadline 60s git -C "$dir" ls-files -z corpus/frame > "$listing" \
    || { rm -f -- "$listing"; fail "git ls-files could not list the frame corpus under its 60s deadline"; }
  (cd "$dir" && xargs -0 -I{} cp {} "$EVIDENCE/seeds/") < "$listing" \
    || { rm -f -- "$listing"; fail "the copy of the frame corpus into the evidence failed"; }
  seeds=$(tr -cd '\0' < "$listing" | wc -c)
  rm -f -- "$listing"
  printf '{"seeds": %s}\n' "$seeds" > "$EVIDENCE/fuzz.json"
  # The pinned nightly's rustdoc fails a `compile_fail` block whose stated error code the compiler does not give;
  # the pinned stable's, under which the workspace lane runs the doctests, checks only that the block fails to
  # compile. The step names the crates whose documentation holds such blocks. From an empty target directory on an
  # aarch64 host of 16 processors, at four Cargo jobs and four test threads, the command took 87, 85 and 86 s,
  # 78, 76 and 77 s of them the build, and 8 s on a built directory; the deadline holds four times the longest of
  # these runs. The figures are of that aarch64 host; on the x86-64 runner classes that run the two lanes, the
  # measure is the step's `took` line in the log of a job whose fuzz target directory held no build: a built
  # directory's line of a few seconds says nothing of the cold build. The step stands behind the seeds-only
  # fuzz.json and behind the removal of a former run.txt and exit.txt, which `step` writes for a deadline's stop alone: a
  # doctest run that fails or is stopped in an evidence directory an earlier attempt filled leaves neither that
  # attempt's runs nor its output nor its exit.
  rm -f -- "$EVIDENCE"/{exit,run}.txt
  step fuzz-lock deadline 5m cargo "+$NIGHTLY" fetch --locked --manifest-path "$dir/Cargo.toml"
  step doctests deadline 6m cargo "+$NIGHTLY" test --locked --doc -p kestrike -p campaign-supervisor -p kestrike-reconciler -p kestrike-aws
  code=0
  [ "$(uname -m)" != aarch64 ] || lse=(env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="-C target-feature=+lse")
  deadline 20m "${lse[@]}" cargo "+$NIGHTLY" fuzz run --fuzz-dir "$dir" --sanitizer address frame \
    "$EVIDENCE/seeds" -- -max_total_time="$FRAME_SECONDS" -dict="$PWD/$dir/frame.dict" \
    -artifact_prefix="$EVIDENCE/artifacts/" > "$EVIDENCE/run.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the fuzz run exited $code; crash inputs are in artifacts/"
  grep -q "seed corpus: files: $seeds " "$EVIDENCE/run.txt" \
    || fail "the run loaded other than the $seeds tracked seeds"
  runs=$(sed -n 's/^Done \([0-9]*\) runs in \([0-9]*\) second.*/\1 \2/p' "$EVIDENCE/run.txt")
  # libFuzzer runs one empty input beside the seeds before it mutates.
  [ "${runs%% *}" -gt "$((seeds + 1))" ] 2>/dev/null || fail "the run executed no input past its $seeds seeds"
  printf '{"seeds": %s, "runs": %s, "seconds": %s}\n' "$seeds" "${runs%% *}" "${runs##* }" \
    > "$EVIDENCE/fuzz.json"
  campaign_fuzz
}

# The worker's fuzz targets run in the simulation worker itself, built on
# the pinned nightly with AddressSanitizer and libFuzzer's coverage. The
# build proof comes first: it must instrument and link with the native pins
# before any input runs. The build runs at LIBRARY_TEST_UNITS codegen units
# and the LTO setting LIBRARY_TEST_LTO, the values the lane's pins name,
# whatever values the step's environment names. Each target's seeds then each
# pass once. The planted target, run over the upload seed, is the wrong-byte control and must report its audit
# before it aborts nonzero. A timed run per target loads its seeds, must run
# past them and fail no input; a failure leaves its input, claim and any
# bundle in TARGET-artifacts/.
campaign_fuzz() {
  local exe code
  local flags="-Zsanitizer=address -Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=4"
  flags+=" -Cllvm-args=-sanitizer-coverage-inline-8bit-counters -Cllvm-args=-sanitizer-coverage-pc-table"
  flags+=" -Cllvm-args=-sanitizer-coverage-trace-compares -Cdebug-assertions"
  [ "$(uname -m)" != aarch64 ] || flags+=" -Ctarget-feature=+lse -Clink-arg=-Wl,-z,start-stop-gc"
  unmounted "$EVIDENCE/campaign-control"
  rm -rf --one-file-system --preserve-root=all "$EVIDENCE/campaign-control"
  mkdir -p "$EVIDENCE/campaign-control"
  code=0
  deadline 30m env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="$flags" CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$LIBRARY_TEST_UNITS" \
    CARGO_PROFILE_RELEASE_LTO="$LIBRARY_TEST_LTO" cargo "+$NIGHTLY" test --locked --release -p kestrike \
    --test sim_worker --no-run --target "$(uname -m)-unknown-linux-gnu" --message-format=json \
    > "$EVIDENCE/campaign-build.json" 2> "$EVIDENCE/campaign-build.txt" || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the instrumented worker build exited $code"
  exe=$(bash scripts/tool.sh lane-read worker-executables "$EVIDENCE/campaign-build.json" | tail -n 1)
  [ -x "$exe" ] || fail "the instrumented build named no sim_worker executable"
  nm "$exe" > "$EVIDENCE/campaign-nm.txt" || fail "nm could not read the instrumented worker"
  grep -q ' __asan_init$' "$EVIDENCE/campaign-nm.txt" || fail "the worker links no AddressSanitizer runtime"
  grep -q ' LLVMFuzzerRunDriver$' "$EVIDENCE/campaign-nm.txt" || fail "the worker links no libFuzzer driver"
  target_seeds campaign "$exe"
  code=0
  deadline 10m "$exe" --fuzz planted --artifacts "$EVIDENCE/campaign-control" -- \
    "$EVIDENCE/campaign-seeds/upload.input" > "$EVIDENCE/campaign-control.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  if [ "$code" -eq 124 ] || [ "$code" -eq 125 ]; then
    fail "the wrong-byte control ended with $code, the deadline's stop (124) or an exit that was not read (125); a control passes on its own nonzero exit alone; see campaign-control.txt"
  fi
  case $code in
    129 | 130 | 137 | 143)
      fail "the wrong-byte control ended with $code, a stop by SIGHUP (129), SIGINT (130), SIGKILL (137) or SIGTERM (143); a control passes on its own nonzero exit alone; see campaign-control.txt"
      ;;
  esac
  bash scripts/tool.sh fuzz-credit control "$EVIDENCE/campaign-control.txt" "$code" \
    || fail "the wrong-byte control did not audit before it aborted nonzero"
  target_run campaign "$exe" "$CAMPAIGN_SECONDS" 65536
  target_seeds record "$exe"
  # A record input is a format byte, a mode byte and at most 64 four-byte
  # ops; a wire input is a format byte and as many ops.
  target_run record "$exe" "$RECORD_SECONDS" 258
  target_seeds wire "$exe"
  target_run wire "$exe" "$WIRE_SECONDS" 257
}

# Writes TARGET's seeds and runs each once: every execution must pass and
# there must be one per seed. Inputs named as files run once each, and
# libFuzzer may run one of them again, hence at least one per seed.
target_seeds() {
  local target=$1 exe=$2 seeds code counts
  unmounted "$EVIDENCE/$target-seeds" "$EVIDENCE/$target-artifacts"
  rm -rf --one-file-system --preserve-root=all "$EVIDENCE/$target-seeds" "$EVIDENCE/$target-artifacts"
  mkdir -p "$EVIDENCE/$target-seeds" "$EVIDENCE/$target-artifacts"
  code=0
  deadline 2m "$exe" --seeds "$target" "$EVIDENCE/$target-seeds" || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the worker wrote no $target seeds"
  seeds=$(find "$EVIDENCE/$target-seeds" -type f | wc -l)
  code=0
  deadline 5m "$exe" --fuzz "$target" --artifacts "$EVIDENCE/$target-artifacts" -- \
    "$EVIDENCE/$target-seeds"/* > "$EVIDENCE/$target-seeded.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  counts=$({ grep "^fuzz: $target " "$EVIDENCE/$target-seeded.txt" || true; } | tail -n 1)
  [[ "$code" -eq 0 && "$counts" =~ \ executed=([0-9]+)\ pass=([0-9]+)\  ]] \
    && [ "${BASH_REMATCH[1]}" -eq "${BASH_REMATCH[2]}" ] && [ "${BASH_REMATCH[2]}" -ge "$seeds" ] \
    || fail "the $target seed pass exited $code without passing all $seeds seeds: $counts"
}

# Fuzzes TARGET for SECONDS over its seeds with inputs up to MAX_LEN bytes;
# the run must load every seed, run past them, fail no input, and reach the
# oracle checkpoint: a positive `nonseed_pass` count on its counts line. A
# generated input is one whose run differs from every seed's, and the count
# is of those the oracle judged a pass. The result joins fuzz.json under
# `campaign`, or `parsers` for another target.
target_run() {
  local target=$1 exe=$2 seconds=$3 max_len=$4 seeds code runs reason
  seeds=$(find "$EVIDENCE/$target-seeds" -type f | wc -l)
  code=0
  deadline "$((seconds + 180))s" "$exe" --fuzz "$target" --artifacts "$EVIDENCE/$target-artifacts" -- -max_total_time="$seconds" \
    -max_len="$max_len" -timeout=60 -rss_limit_mb=8192 -artifact_prefix="$EVIDENCE/$target-artifacts/" \
    "$EVIDENCE/$target-seeds" > "$EVIDENCE/$target.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the $target fuzz run exited $code; its first failure is in $target-artifacts/"
  grep -q "seed corpus: files: $seeds " "$EVIDENCE/$target.txt" \
    || fail "the $target run loaded other than the worker's $seeds seeds"
  runs=$(sed -n 's/^Done \([0-9]*\) runs in \([0-9]*\) second.*/\1 \2/p' "$EVIDENCE/$target.txt")
  commit_check
  reason=$(bash scripts/tool.sh fuzz-credit target "$EVIDENCE/fuzz.json" "$EVIDENCE/$target.txt" "$target" "$seeds" "${runs:-0 0}" 2>&1) \
    || fail "the $target run earned no credit: $reason"
}

# The scan matches the demangler's output against the declared names
# exactly, so the lane requires the pinned LLVM's llvm-cxxfilt. Runner
# provisioning owns the installation; the lane refuses a missing or
# mismatched tool without installing packages.
demangler() {
  local major=${LLVM%%.*} version
  DEMANGLER=$(command -v "llvm-cxxfilt-$major") \
    || fail "llvm-cxxfilt-$major is missing from PATH; provision LLVM $LLVM on the runner"
  version=$("$DEMANGLER" --version 2>&1) \
    || fail "llvm-cxxfilt-$major --version failed; provision LLVM $LLVM on the runner"
  [[ "$version" == *"LLVM version $LLVM"* ]] \
    || fail "llvm-cxxfilt-$major reports '$version'; the runner requires LLVM $LLVM"
}

# The target features of the pinned stable under the lane's RUSTFLAGS, comma-separated, for a build identity.
build_target_features() {
  local flags
  read -r -a flags <<<"$RUSTFLAGS"
  rustc "+$STABLE" "${flags[@]}" --print cfg | sed -n 's/^target_feature="\(.*\)"$/\1/p' | paste -sd, -
}

# The AArch64 barrier scan: one library-test build under the workspace
# profile with v0 symbol names, the barrier callers run by exact ID, then
# the tool scan-barriers checks each site in verification/barriers/expected.json
# for sufficient fences in its linked function extent.
barriers() {
  local exe code callers features
  commit_record
  summary "### Barrier scan limits"
  bash scripts/tool.sh scan-barriers limits | sed 's/^/- /' >> "$GITHUB_STEP_SUMMARY"
  [ "$(uname -m)" = aarch64 ] || fail "the barrier scan needs a native AArch64 host, not $(uname -m)"
  demangler
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only CARGO_PROFILE_DEV_LTO=false
  unset CARGO_ENCODED_RUSTFLAGS
  # RUSTFLAGS replaces the flags of .cargo/config.toml, so the lane carries its LSE flag itself.
  export RUSTFLAGS="-C symbol-mangling-version=v0 -C target-feature=+lse"
  pins
  target_dir barriers
  printf '%s\n' "${PINS[@]}" > "$EVIDENCE/pins.txt"
  code=0
  deadline 40m "${STABLE_CARGO[@]}" test --locked -p kestrike --lib --no-run --message-format=json \
    > "$EVIDENCE/build.json" 2> "$EVIDENCE/build.txt" || code=$?
  [ "$code" -eq 0 ] || { printf '%s\n' "$code" > "$EVIDENCE/exit.txt"; fail "the library-test build exited $code"; }
  exe=$(bash scripts/tool.sh scan-barriers select --cargo-json "$EVIDENCE/build.json") \
    || fail "no unique kestrike library-test executable in the build"
  mapfile -t callers < <(bash scripts/tool.sh json-field --lines verification/barriers/expected.json callers)
  deadline 10m "$exe" --exact --test-threads=1 "${callers[@]}" > "$EVIDENCE/callers.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the barrier callers exited $code"
  grep -q "^test result: ok. ${#callers[@]} passed; 0 failed; 0 ignored;" "$EVIDENCE/callers.txt" \
    || fail "the barrier callers did not report ${#callers[@]} passed, 0 failed, 0 ignored"
  features=$(build_target_features)
  bash scripts/tool.sh scan-barriers identity --cargo-json "$EVIDENCE/build.json" --target-features "$features" \
    --pins "$EVIDENCE/pins.txt" --output "$EVIDENCE/identity.json" 2> "$EVIDENCE/identity.txt" \
    || fail "the build identity was refused; see identity.txt"
  lock_check
  code=0
  bash scripts/tool.sh scan-barriers scan --executable "$exe" --output "$EVIDENCE/report.json" \
    --demangler "$DEMANGLER" --identity "$EVIDENCE/identity.json" --extents "$EVIDENCE/extents.json" \
    2> "$EVIDENCE/scan.txt" || code=$?
  [ -f "$EVIDENCE/report.json" ] || fail "the barrier scan exited $code before writing report.json; see scan.txt"
  bash scripts/tool.sh lane-summary barriers "$EVIDENCE/report.json" "$GITHUB_STEP_SUMMARY" "$code"
  [ "$code" -eq 0 ] || fail "the barrier scan exited $code; see report.json"
}

# The tag comparison inspection on lane $1's native host: one library-test
# build with the release profile at LIBRARY_TEST_UNITS codegen units, without
# LTO and with v0 symbol names, the declared callers run
# by exact ID, then the tool scan-tag-compare decodes each site of
# verification/tag-compare/expected.json with the pinned LLVM objdump and
# judges its dependency on the two tags; the judgment writes the receipt the
# credit step reads.
tag_compare() {
  local lane=$1 arch=${1#tag-compare-} exe code callers features objdump version
  commit_record
  summary "### Tag comparison inspection limits"
  bash scripts/tool.sh scan-tag-compare limits | sed 's/^/- /' >> "$GITHUB_STEP_SUMMARY"
  [ "$(uname -m)" = "${arch/x86-64/x86_64}" ] || fail "$lane inspects $arch code; this host is $(uname -m)"
  demangler
  objdump=$(command -v "llvm-objdump-${LLVM%%.*}") \
    || fail "llvm-objdump-${LLVM%%.*} is missing from PATH; provision LLVM $LLVM on the runner"
  version=$("$objdump" --version 2>&1) || fail "$objdump --version failed; provision LLVM $LLVM on the runner"
  [[ "$version" == *"LLVM version $LLVM"* ]] || fail "$objdump reports '$version'; the runner requires LLVM $LLVM"
  export CARGO_PROFILE_RELEASE_LTO=$LIBRARY_TEST_LTO CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$LIBRARY_TEST_UNITS
  unset CARGO_ENCODED_RUSTFLAGS
  # RUSTFLAGS replaces the flags of .cargo/config.toml, so the aarch64 lane carries its LSE flag itself.
  export RUSTFLAGS="-C symbol-mangling-version=v0"
  [ "$arch" != aarch64 ] || RUSTFLAGS+=" -C target-feature=+lse"
  pins
  target_dir tag-compare
  printf '%s\n' "${PINS[@]}" "- objdump ${version//$'\n'/ }" > "$EVIDENCE/pins.txt"
  code=0
  deadline 50m "${STABLE_CARGO[@]}" test --locked --release -p kestrike --lib --no-run --message-format=json \
    > "$EVIDENCE/build.json" 2> "$EVIDENCE/build.txt" || code=$?
  [ "$code" -eq 0 ] || { printf '%s\n' "$code" > "$EVIDENCE/exit.txt"; fail "the release library-test build exited $code"; }
  exe=$(bash scripts/tool.sh scan-tag-compare select --cargo-json "$EVIDENCE/build.json") \
    || fail "no unique kestrike library-test executable in the build"
  mapfile -t callers < <(bash scripts/tool.sh json-field --lines verification/tag-compare/expected.json callers)
  deadline 10m "$exe" --exact --test-threads=1 "${callers[@]}" > "$EVIDENCE/callers.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the tag comparison callers exited $code"
  grep -q "^test result: ok. ${#callers[@]} passed; 0 failed; 0 ignored;" "$EVIDENCE/callers.txt" \
    || fail "the tag comparison callers did not report ${#callers[@]} passed, 0 failed, 0 ignored"
  features=$(build_target_features)
  bash scripts/tool.sh scan-tag-compare identity --cargo-json "$EVIDENCE/build.json" --target-features "$features" \
    --pins "$EVIDENCE/pins.txt" --output "$EVIDENCE/identity.json" 2> "$EVIDENCE/identity.txt" \
    || fail "the build identity was refused; see identity.txt"
  lock_check
  code=0
  bash scripts/tool.sh scan-tag-compare scan --executable "$exe" --evidence "$EVIDENCE" --objdump "$objdump" \
    --demangler "$DEMANGLER" 2> "$EVIDENCE/scan.txt" || code=$?
  [ -f "$EVIDENCE/report.json" ] || fail "the inspection exited $code before writing report.json; see scan.txt"
  bash scripts/tool.sh lane-summary tag-compare "$EVIDENCE/report.json" "$GITHUB_STEP_SUMMARY" "$code"
  [ "$code" -eq 0 ] || fail "the inspection exited $code; see report.json"
}

# Runs the hardware roles this host is provisioned for, each case once by exact
# ID; every other role is listed unrun. The lane stays outside the Rust gate:
# a profile credits only through `hardware-lane judge` over every role's
# receipt.
hardware() {
  local code=0
  commit_record
  export RUSTUP_TOOLCHAIN="$STABLE"
  target_dir hardware
  # The job's whole evidence tree is the lane's artifacts directory: every file the job's steps write under
  # the checkout, this log and the earlier `toolchains.txt` included, is the untracked content a role accepts.
  # An interruption still summarizes the roles the sweep reported.
  trap 'summary "### Hardware: interrupted" "$(cat "$EVIDENCE/hardware.txt")"; on_signal' TERM INT
  # The step allows 240 minutes; the budget leaves ten for the build and the summary.
  bash scripts/tool.sh hardware-lane sweep --artifacts "$EVIDENCE" --budget-seconds 13800 \
    > "$EVIDENCE/hardware.txt" 2>&1 || code=$?
  trap on_signal TERM INT
  summary "### Hardware: provisioned roles by exact ID" "$(cat "$EVIDENCE/hardware.txt")"
  [ "$code" -eq 0 ] || fail "a provisioned hardware role was not credited; see hardware.txt"
}

# Runs the FIS profiles KESTRIKE_FIS_PROFILES names under the operator
# contract KESTRIKE_FIS_OPERATOR names; a host without a contract is red,
# since only a provisioned one carries the job's label. Like the hardware lane it stays outside
# the Rust gate. KESTRIKE_HARDWARE_PLATFORM must name a row of the checked
# hardware manifest before the build starts. FIS_STEP_SECONDS is the workflow step's `timeout` budget
# (225 minutes): a campaign runs the profiles of one attachment mode, and the four
# single-attachment profiles, the largest such set, need 12900 s under a 60 s
# effect timeout. The campaign's budget is FIS_STEP_SECONDS less 120 s for the summary and less
# the seconds of the build timer. That set fits the
# budget while the timer counts at most 480 s. The builds' deadline is FIS_STEP_SECONDS less those
# 120 s and FIS_LEAST_BUDGET_SECONDS. The platform check runs under that deadline, and the library's
# build gets what the timer has left of it. The
# tool's three cold builds took 28.1 s, 28.7 s and 28.4 s on an aarch64 host with 32
# processors; each run started with an empty build directory. These timings apply only to the
# tool build on that host.
# FIS_KILL_GRACE_SECONDS is the step's `--kill-after`, the time the controller's
# cleanup has after the step's signal; the controller admits only contracts
# whose cleanup fits it.
FIS_STEP_SECONDS=13500
FIS_KILL_GRACE_SECONDS=900
# The least campaign budget worth starting, the smallest checked-in profile's
# bound under a 60 s effect timeout with 60 s AWS calls; the build may take the
# step's time up to this remainder, and a smaller remainder fails the lane.
FIS_LEAST_BUDGET_SECONDS=3195
fis() {
  local code=0
  commit_record
  if [ -z "${KESTRIKE_FIS_OPERATOR:-}" ]; then
    # Only a registration provisioned with the contract carries the FIS job's label, so a host without one is
    # misprovisioned: red, as a host provisioned for no hardware role is.
    summary "### FIS: unrun"
    fail "this kestrike-fis host carries no operator contract; set KESTRIKE_FIS_OPERATOR"
  fi
  local refusal begun=$LANE_BEGUN budget left
  local allowance=$((FIS_STEP_SECONDS - 120 - FIS_LEAST_BUDGET_SECONDS))
  # `deadline` starts the check through the launcher, which builds the tools binary ahead of the check's limit.
  # The build's seconds count from `begun`, so the campaign's budget holds them, and the workflow step's
  # `timeout` alone bounds a compile that hangs.
  deadline "${allowance}s" bash scripts/tool.sh hardware-lane platform > "$EVIDENCE/fis-platform.txt" 2>&1 \
    || code=$?
  refusal=$(cat "$EVIDENCE/fis-platform.txt")
  rm -f "$EVIDENCE/fis-platform.txt"
  if [ "$code" -ne 0 ]; then
    summary "### FIS: unrun"
    [ "$code" -ne 124 ] \
      || fail "the platform check reached the builds' deadline of $allowance s"
    fail "this kestrike-fis host cannot run the hardware lane: ${refusal}"
  fi
  export RUSTUP_TOOLCHAIN="$STABLE"
  target_dir fis
  # The allowance reserves FIS_LEAST_BUDGET_SECONDS for the campaign and 120 s for the summary.
  left=$((allowance - (SECONDS - begun)))
  [ "$left" -gt 0 ] \
    || fail "the platform check took the builds' allowance; the kestrike library tests did not build"
  deadline "${left}s" \
    "${STABLE_CARGO[@]}" test --locked -p kestrike --lib --no-run > "$EVIDENCE/fis-build.txt" 2>&1 \
    || fail "the kestrike library tests did not build before the campaign; see fis-build.txt"
  left=$((allowance - (SECONDS - begun)))
  [ "$left" -gt 0 ] \
    || fail "the kestrike library tests took the build's allowance; the fis-controller tool did not build"
  deadline "${left}s" bash scripts/tool.sh fis-controller --help >> "$EVIDENCE/fis-build.txt" 2>&1 \
    || fail "the fis-controller tool did not build before the campaign; see fis-build.txt"
  # The step allows FIS_STEP_SECONDS; the campaign receives what the build left, less two minutes for the
  # summary, and refuses a profile set that no longer fits before it starts any episode. As in the hardware
  # lane, the job's whole evidence tree is the artifacts directory each case accepts untracked files under:
  # this log, `fis-build.txt` and the earlier `toolchains.txt` lie there. An interruption still summarizes the
  # episodes the campaign reported.
  budget=$((FIS_STEP_SECONDS - 120 - (SECONDS - begun)))
  [ "$budget" -ge "$FIS_LEAST_BUDGET_SECONDS" ] \
    || fail "the build left the campaign $budget s of the step's $FIS_STEP_SECONDS s, under the least profile's $FIS_LEAST_BUDGET_SECONDS s"
  trap 'summary "### FIS: interrupted" "$(cat "$EVIDENCE/fis.txt")"; on_signal' TERM INT
  bash scripts/tool.sh fis-controller campaign --operator "$KESTRIKE_FIS_OPERATOR" \
    --budget-seconds "$budget" --kill-grace-seconds "$FIS_KILL_GRACE_SECONDS" \
    --artifacts "$EVIDENCE" --observer "$EVIDENCE/fis/observer" > "$EVIDENCE/fis.txt" 2>&1 || code=$?
  trap on_signal TERM INT
  summary "### FIS: qualification episodes" "$(cat "$EVIDENCE/fis.txt")"
  [ "$code" -ne 127 ] && [ "$code" -ne 126 ] || fail "the fis-controller tool did not build for the campaign; see fis.txt"
  [ "$code" -eq 0 ] || fail "a FIS episode was not credited; see fis.txt"
}

quarantine() {
  commit_record
  export RUSTUP_TOOLCHAIN="$STABLE"
  target_dir quarantine
  bash scripts/tool.sh lane-quarantine "$EVIDENCE" "$GITHUB_STEP_SUMMARY"
}

# A name that ends in `/` is a directory and stands for
# every file under it. The modules of the tools crate that the runner shares with other tools stand outside the
# rule.
PLANTS_RUNNER_FILES=(crates/kestrike-tools/src/plants/ crates/kestrike-tools/src/plants_tests.rs
  crates/kestrike-tools/src/tools/plant_runner/ crates/kestrike-tools/tests/plant_runner/
)
# The files whose change makes the whole plant store due: the runner's, and the checkout's lock. Every tree the
# runner reruns a proof or builds an archive in is a worktree of the head and holds the head's lock, and the runner
# gives no verdict in a tree with another, so a change of the lock changes the dependencies of every plant's run,
# and no plant's record names the lock.
PLANTS_STORE_FILES=("${PLANTS_RUNNER_FILES[@]}" Cargo.lock)
# Deadlines in minutes for the build of the head's `campaign` and for the runner. On an aarch64 worker (Neoverse
# V2, 8 CPUs, 30 GiB) at four Cargo jobs and eight sweep workers, the cold build took 15 s and the runner over a
# store of nine plants 52 minutes: 16 for the proofs' reruns on the head and on each plant, and 35 for nine
# archives, three minutes each, and one 60-second sweep of each of the seven plants that name a profile. The
# build's deadline is 20 times its measure and the runner's 4 times, rounded up.
PLANTS_BUILD_MINUTES=5
PLANTS_RUN_MINUTES=210

# The plant store's run: the tool `plant-runner` (scripts/tool.sh) over every plant of verification/plants/, or
# over the plants named as arguments, with the head's `campaign`, built here under the pinned stable. The
# launcher's build of the tools crate runs at the lane's first `deadline`, ahead of that step's limit. The target cache is one a
# user, a host and a checkout for every plants lane, so another lane's build there replaces `debug/campaign` while this
# run's runner is at work: the runner gets a copy of the binary this lane built, in a directory the lane makes for
# the run under RUNNER_TEMP, TMPDIR or `/tmp` and removes behind the runner, at a stop of the lane or where the copy fails. The runner applies each
# plant, reruns its proof on the head and on the plant, and sweeps its expected profiles; the tool's `judge` then
# judges the score the runner wrote against the checkout's HEAD, the store and the record each proof rerun wrote
# under the runner's work directory, which the runner names in the first line of its error output that starts
# with `work: `. The lane takes the directory's path from that line's text, so a work directory whose path holds
# a line feed or bytes outside UTF-8 reaches the judge altered: the judge reads no record there and the lane is
# red. The judge's call of the launcher stands outside the runner's deadline and waits only on a build that
# another process holds in the same checkout or on Cargo's package cache lock, which a process of any checkout can hold. The lane is
# green when the score names HEAD and holds exactly the selected plants, a plant named twice counting once, each
# proof exits 0 on the head and 1 on its plant by the score and by the rerun's record, which the score names with
# its SHA-256, each plant is caught or is missed with the cause its record declares, and the runner exits 0. The
# runner writes those records' names and digests itself, so the judgment fails a score that sums a run up wrongly
# and passes a runner that writes false records. The heading of a credited summary carries
# the tally: how many of the plants were caught and how many missed with their declared cause. PLANTS_WORKERS
# sets the sweep's workers, by default one a processor up to the runner's own 28; PLANTS_WORK names the runner's
# work directory, by default one the runner makes under TMPDIR. The lane runs from the checkout's top and first
# removes an earlier run's evidence, the seven files a run writes there, so a run that fails keeps no file of an
# earlier one beside its failure, whichever step it fails at. The summary is such a file where it is the
# evidence directory's own `summary.md`, the default of a run by hand, and the lane removes it ahead of its first
# line; a summary that a job names keeps what the job wrote. The lane then removes the checkout's earlier score,
# ahead of the build, so the score it judges is this run's. A `target` or `target/plants` that is a link fails
# the lane before it removes that score: the runner refuses such a link, and a removal through it would take a
# file from outside the checkout. Where EVIDENCE is the score's own directory, the evidence's score is the
# checkout's and stays to that guard with it.
plants() {
  local code=0 workers run reason id place selected=() work=()
  [ "$GITHUB_STEP_SUMMARY" != "$EVIDENCE/summary.md" ] || rm -f "$GITHUB_STEP_SUMMARY"
  summary "- this lane credits no obligation record; a miss is one sample of one archive's seeds, and its cause is the store's own"
  rm -f "$EVIDENCE"/{exit.txt,runner.txt,runner-err.txt,failure.txt,pins.txt,campaign.txt,commit.txt}
  [ "$EVIDENCE/score.json" -ef target/plants/score.json ] || rm -f "$EVIDENCE/score.json"
  for place in target target/plants; do
    [ ! -L "$place" ] || fail "$place is a link; the score's directory must be a directory of the checkout"
  done
  rm -f target/plants/score.json
  commit_record
  export RUSTUP_TOOLCHAIN="$STABLE"
  target_dir plants
  workers=$(nproc)
  [ "$workers" -le 28 ] || workers=28
  workers=${PLANTS_WORKERS:-$workers}
  # One word with the option, so a name that opens with `-` stays the option's value in the runner's parser.
  for id in "$@"; do
    selected+=("--plant=$id")
  done
  [ -z "${PLANTS_WORK:-}" ] || work=(--work "$PLANTS_WORK")
  printf '%s\n' "- $(rustc "+$STABLE" --version); host $(uname -srm); CPU $CPU" "- host and toolchain key $CACHE_KEY" \
    "- plant runner: $workers workers, deadline ${PLANTS_RUN_MINUTES} minutes" > "$EVIDENCE/pins.txt"
  step campaign deadline "${PLANTS_BUILD_MINUTES}m" "${STABLE_CARGO[@]}" build --locked -p campaign-supervisor --bin campaign
  # The stop handler exits, so a stopped lane never reaches the removal behind the runner: the trap removes the
  # run's directory first. It stands ahead of `mktemp`, so no stop finds a directory the trap does not name.
  trap 'rm -rf "${run:-}"; on_signal' TERM INT
  run=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/plants.XXXXXX")
  # A copy that fails leaves a part of the binary in the run's directory: the directory goes ahead of the failure.
  cp "$CARGO_TARGET_DIR/debug/campaign" "$run/campaign" \
    || { rm -rf "$run"; fail "the copy of \`campaign\` into $run failed"; }
  deadline "${PLANTS_RUN_MINUTES}m" bash scripts/tool.sh plant-runner --campaign "$run/campaign" --workers "$workers" \
    "${work[@]}" "${selected[@]}" > "$EVIDENCE/runner.txt" 2> "$EVIDENCE/runner-err.txt" || code=$?
  rm -rf "$run"
  trap on_signal TERM INT
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -ne 124 ] || fail "the plant runner reached its ${PLANTS_RUN_MINUTES}-minute deadline; see runner-err.txt"
  [ -f target/plants/score.json ] || fail "the plant runner exited $code and wrote no score; see runner-err.txt"
  # Where EVIDENCE is the score's own directory, the score stands in the evidence already.
  [ target/plants/score.json -ef "$EVIDENCE/score.json" ] || cp target/plants/score.json "$EVIDENCE/score.json"
  place=$(sed -n '/^work: /{s///p;q;}' "$EVIDENCE/runner-err.txt")
  reason=$(bash scripts/tool.sh plant-runner judge --score="$EVIDENCE/score.json" --work="$place" \
    --summary="$GITHUB_STEP_SUMMARY" --runner-exit="$code" --workers="$workers" "${selected[@]}") \
    || fail "the plant score is not credited: ${reason:-the judge read no score it could judge; see score.json}"
}

# Says whether the plant lane is due for the change from the merge base of $1 (by default origin/main) and HEAD to
# HEAD, and prints the lane command that covers it, each plant's name quoted for the shell. A changed file of
# PLANTS_STORE_FILES makes the whole store due. So does a changed path of fewer than four parts under
# verification/plants/, which the checkout holds or the change removed: a plant's files lie four parts deep, so
# such a path is the store's own or one directly under it and belongs to no plant. So does a file the checkout
# holds deeper in the store outside a plant's directory, and a file removed from a directory of the store that
# the checkout still holds without its record: the runner refuses such a store. A directory whose record the rule cannot read, as
# one that is no JSON or names no `files` and no `proof`, is no plant's directory to it, so a change there makes
# the whole store due and the lane's run shows the runner's refusal. A changed file under a plant's directory, one that
# a plant's record names in `files`, or the file that holds its proof makes that plant due. A record names its
# proof by test ID, and the runner reruns it in its record's `target`, else in the library: the proof's file is the one that
# `module_walk` of the tool `verify-receipts` reaches for the ID's module path from that target's root, through
# each `mod` declaration and each `#[path]`, as the compiler looks a module up. A record without a `target` walks
# from the library's and the binary's roots. The root of a record's `target` is the one Cargo names: the tool
# `plant-runner roots` (scripts/tool.sh) starts `cargo metadata --no-deps` on the tree's manifest, with the Cargo
# of the toolchain STABLE names, and prints each test
# target of the crate with its root, in Git's spelling of the path, and whether the walk starts there: the root
# is a regular file inside the tree whose path resolves to itself. A changed
# root of a record's `target` makes its plant due, under the name Cargo gives it in the merge base as under the
# one it gives it in the checkout, and so does a change of the crate's manifest, which covers every key of a
# target's table. Where the walk starts at the root in one tree alone or in
# neither, every change under the crate makes that plant due, and the line says that Cargo names no root file:
# Cargo refused the merge base's manifest or listed other test targets alone,
# or the root is a link, lies behind one, lies outside the tree, or is a directory or absent. Where the tool
# gives no answer for the checkout, as with STABLE unset, a launcher or a Cargo that failed to start or a
# manifest Cargo refused, every changed path makes each plant with a `target` due. For a record whose
# walk starts at its target's root, the walk uses that root alone and reads files of the tree; a walk from the
# library's roots reads files of the crate, and a fault in the lookup of those roots
# ends the run for a record that walks from them. If the walk cannot resolve the proof in a tree, `place`
# returns `None` for that tree's
# proof file. A record with a `target` whose proof the walk resolves in neither tree is due for every change
# under the crate. The walk follows the first route to the proof's module regardless of `cfg` conditions. A change to a
# file on an alternate `cfg_attr` route makes the plant due only if another selection rule matches. For a test
# supplied through `include!`, the walk identifies the including module's file as the proof file. The lane
# extracts the merge base's links only within the crate's `src`. Where the change touches
# that crate, the proof's file is also the one the walk reaches in the merge base's tree, so a removed proof
# file makes its plant due, and so does a changed declaration that moves the proof's module to another file or
# cuts it off: the two trees then give the proof another file, and the line says which. A path of four parts
# or more in a directory of the store that the checkout no longer holds, as a removed plant's, makes nothing due.
# A moved file counts under both of its names.
plants_due() {
  local base=${1:-origin/main} cargo named=0
  deadline 60s git rev-parse --verify --quiet "$base^{commit}" > /dev/null || named=$?
  [ "$named" -ne 124 ] || { echo "plants-due: git rev-parse did not end within its 60s deadline" >&2; exit 2; }
  [ "$named" -eq 0 ] || { echo "plants-due: $base names no commit" >&2; exit 2; }
  # The Cargo that names the roots is the pinned toolchain's, by the path rustup gives for STABLE. With STABLE
  # unset, or where rustup gives no such path, the path is empty and the tool answers for neither tree.
  cargo=$(rustup which --toolchain "${STABLE:-}" cargo 2> /dev/null) || cargo=
  bash scripts/tool.sh plants-due "$base" "$cargo" "${PLANTS_STORE_FILES[@]}"
}

report() {
  bash scripts/tool.sh lane-summary report "$1" "$EVIDENCE" "${2:-}" >> "$GITHUB_STEP_SUMMARY"
}

# The check behind the dispatch rereads the starting directory's Cargo.lock by LOCK_PATH, so it finds the file
# even where the lane changed directory. The `.` behind `pwd -P` keeps a directory name's trailing newlines,
# which command substitution strips.
LOCK_PATH=
LOCK_DIGEST=
LANE_COMMIT=
LANE_JUDGED=
if [ -f Cargo.lock ] && [ ! -L Cargo.lock ]; then
  LOCK_PATH=$(pwd -P && printf .)
  LOCK_PATH=${LOCK_PATH%$'\n.'}/Cargo.lock
  LOCK_DIGEST=$(sha256sum < "$LOCK_PATH") && [ -n "$LOCK_DIGEST" ] \
    || fail "sha256sum cannot read Cargo.lock at the lane's start"
fi

case "${1:-}" in
  toolchains) step toolchains toolchains ;;
  preflight) preflight ;;
  workspace) workspace ;;
  long-run)
    # The lane records its commit ahead of its first tool.
    commit_record
    QUINT_COMMIT=$LANE_COMMIT
    QUINT_PREFIX=$(quint_prefix)
    QUINT_APALACHE=$(quint_apalache)
    step quinttools quint_tools "$QUINT_PREFIX" "$QUINT_APALACHE"
    # A search path passes over a file that this user cannot execute.
    [[ -x $QUINT_PREFIX/npm/node_modules/.bin/quint && -x $QUINT_PREFIX/node/bin/node ]] \
      || fail "the lane cannot execute the pinned Quint or its Node.js under $QUINT_PREFIX"
    export PATH="$QUINT_PREFIX/npm/node_modules/.bin:$QUINT_PREFIX/node/bin:$PATH"
    # `command` starts the pinned program; the bare word names this script's function `quint`.
    step quintversion command quint --version
    # The variable would hand a replay another checkout's trace writer, whose traces need no run of the pinned Quint.
    unset -v KESTRIKE_REPLAY_TOOLS
    qualified "$1" "$QUINT_COMMIT" ;;
  campaigns | search | search-nightly) qualified "$1" ;;
  isa-x86-64 | isa-aarch64) isa "$1" ;;
  loom) loom "${2:?usage: rust-lane.sh loom MODULE}" ;;
  miri) miri ;;
  asan) asan ;;
  tsan) tsan ;;
  litmus) litmus ;;
  qemu) qemu ;;
  sweep) miri_sweep ;;
  herdtools) step herdtools herdtools ;;
  rc11) rc11 ;;
  verus) verus ;;
  genmc) genmc "${2:?usage: rust-lane.sh genmc pr|scheduled [CASE...]}" "${@:3}" ;;
  kani) kani "${2:?usage: rust-lane.sh kani pr|scheduled}" ;;
  kani-compare) shift; kani_compare "$@" ;;
  kani-toolchain) kani_toolchain ;;
  tlctools)
    TLC_PREFIX=$(tlc_prefix)
    step tlctools tlc_tools "$TLC_PREFIX" ;;
  tlc) tlc "${2:?usage: rust-lane.sh tlc pr|scheduled}" ;;
  quinttools)
    QUINT_PREFIX=$(quint_prefix)
    QUINT_APALACHE=$(quint_apalache)
    step quinttools quint_tools "$QUINT_PREFIX" "$QUINT_APALACHE" ;;
  quint)
    [[ ${2:-} =~ ^(0|1|join)?$ ]] || { echo "usage: rust-lane.sh quint [0|1|join]" >&2; exit 2; }
    quint "${2:-}" ;;
  fuzz | fuzz-smoke) fuzz "$1" ;;
  quarantine) quarantine ;;
  hardware) hardware ;;
  fis) fis ;;
  barriers) barriers ;;
  plants) shift; plants "$@" ;;
  plants-due) plants_due "${2:-}" ;;
  tag-compare-x86-64 | tag-compare-aarch64) tag_compare "$1" ;;
  summary)
    for RECORD in "${SUMMARY_RECORD[@]}" ''; do
      [ "${RECORD%%:*}" != "${2:-}" ] || break
    done
    RECORD=${RECORD#*:}
    case "${RECORD:+$2}" in
      genmc | kani | tlc) report "$2" "${3:?usage: rust-lane.sh summary $2 PROFILE}" ;;
      loom) report loom "${3:?usage: rust-lane.sh summary loom MODULE}" ;;
      '') echo "usage: rust-lane.sh summary workspace|long-run|campaigns|search|search-nightly|isa-x86-64|isa-aarch64|fuzz|fuzz-smoke|miri|asan|qemu|sweep|rc11|verus|quint|genmc PROFILE|kani PROFILE|tlc PROFILE|loom MODULE" >&2; exit 2 ;;
      *) report "$2" ;;
    esac ;;
  *)
    printf '%s\n' "$USAGE" >&2
    exit 2 ;;
esac

lock_check
commit_check
[ "$LANE_WORD" = quint ] || set -C
[ -z "$LANE_JUDGED" ] || printf '0\n' > "$EVIDENCE/exit.txt"
case $LANE_WORD in
  barriers | tag-compare-x86-64 | tag-compare-aarch64) printf '0\n' > "$EVIDENCE/end.txt" ;;
esac
