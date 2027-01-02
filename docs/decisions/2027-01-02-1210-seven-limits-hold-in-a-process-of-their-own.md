# 2027-01-02. Seven cases of the tools crate's process runners hold a limit of the wall clock in a process of their own, beside a twin of no work

Seven cases under `crates/kestrike-tools/src` bound a start or a return by
the wall clock. Beside the library's other cases each waits ten minutes:
a start through `fork` copies the page tables of a test process grown to
many gigabytes, and a child that another thread forked meanwhile can hold
its return. Each of the seven now has a second case beside it that runs the
same body in a process of its own and holds the span to the tighter limit:

<!-- figures: bound -->
| Case of the library's process | The case in a process of its own | Limit |
| --- | --- | --- |
| `a_forked_child_gets_sigkill_when_the_thread_that_forked_it_ends` (`restart/watcher_tests.rs`) | `a_sleeper_forked_in_a_process_of_its_own_starts_and_sleeps_within_the_bound` | 10 s to the hand-over of the started sleeper, 10 s more to its first sleep |
| `a_declared_deadline_stands_in_the_place_of_the_runner_s_seconds` (`quint_check/run_case_tests.rs`) | `a_declared_second_returns_the_run_within_thirty_seconds_in_a_process_of_its_own` | 30 s from ahead of the stand-in's install to the run's return |
| `a_signal_ends_the_case_with_its_code_and_no_result` (same file) | `a_stand_in_s_mark_stands_within_thirty_seconds_in_a_process_of_its_own` | 30 s from the waiter's start to the stand-in's mark |
| `a_java_deadline_retains_only_the_files_reached_before_it` (`tla_check/run_tests.rs`) | `a_stalled_stand_in_s_stamp_stands_within_the_gate_budget_in_a_process_of_its_own` | 10 s from the hold's making to the read that observes `java.pid` |
| `a_recorded_signal_ends_the_run_after_reaping_the_java_child` (same file) | `a_recorded_signal_returns_the_run_within_twenty_seconds_in_a_process_of_its_own` | 10 s from a row's start to the mark, 20 s to the run's return |
| `a_pause_behind_the_cuts_first_clock_reading_refuses_no_start_that_returns_inside_its_limit` (`fixtures/pooled_tests.rs`) | `a_start_beside_a_paused_cut_returns_within_three_seconds_in_a_process_of_its_own` | 3 s from the cut's first reading to the return, with a setter that sleeps 1 s |
| `the_limit_stops_the_process_group_of_a_pooled_job` (same file) | `a_pooled_job_s_member_is_pinned_within_ten_seconds_of_its_start_in_a_process_of_its_own` | 10 s to the member's pin, and 2 s to less than 20 s for the whole call of `started` |

The form, in `restart/twin.rs`: `alone_beside_a_twin` starts the case twice
at one moment through the `reran` of `rerun`, each a process that runs the
one case on one thread. The act's process runs the body once. The body
keeps its ten-minute waits as watchdogs and returns the span it measured,
and the case holds the span to the limit through `in_time`. The twin's
process sleeps what the act waits by its design, starts `/bin/true` with
no hook, so that no fork handler of the crate runs, and holds the two
together to the act's tightest limit. `judged` owns the verdict:

- an act that passes holds, whatever its twin did;
- an act that fails by anything other than a line of `in_time` fails,
  whatever its twin did;
- an act that ran out of its time fails beside a twin that kept the
  limit;
- an act that ran out of its time beside a twin that ran out of it as
  well gives no verdict: the case writes `not run: ` with its name and
  both spans to the process's own standard error, which the test harness
  does not keep, so the line stands in the output of a run whose case
  passed. The case fails where `KESTRIKE_REQUIRE_BODY` is set.

Reason: a limit of ten minutes passes a runner that loses a quarter of a
minute by a fault, and the tighter limit in the library's process fails a
sound runner on a busy host. A process that runs one case has no other
thread that forks and no grown address space, so what is left of the host
shows in a program of no work started at the same moment.

Why no case asks its limit of a clock that it turns: each of the seven
spans holds a start, and the seconds a fault loses lie in the thread that
starts while another thread reads the clock. A clock that runs while the
starting thread stands counts another case's `fork` against the runner,
and a clock that stands while it stands cannot see the fault. The Quint
runner reads the monotonic clock itself and takes none from a case; the
held clock of the TLC cases reads its budget on the real clock; the cut's
clock of `limited_with` is read by the thread that polls.

The cases of the library's process keep their names, their waits and every
assertion. Five of their bodies became functions that return the span, and the
case calls the function; the sleeper's body returns its two spans, and `member`
takes its wait through `member_within`.

Limits. The twin samples the host once, at the start of the pair, so a host
that stalls later in the act and not at the start fails the case. The span
of the cut's case holds the stand-in's run as well as its start. Seconds a
runner loses outside the spans in the table are not held: behind the mark
in the Quint signal case, where the return keeps ten minutes, and behind
the stamp's observation in the TLC deadline case, where four seconds
stand as before.
