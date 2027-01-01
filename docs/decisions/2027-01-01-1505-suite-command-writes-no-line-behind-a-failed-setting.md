# 2027-01-01. The suite command writes no line where the signal setting ahead of the line fails

The tool `suite-with-selection` writes two of its lines behind a signal setting
that it makes for them: a run of the suite catches SIGXFSZ ahead of every line,
and the runner's entry catches SIGXFSZ and ignores SIGPIPE ahead of its one
line. Where one of those three settings fails, the tool now writes no line and
ends with the status it ended with before: 1 for the run, and for the entry 2,
1 or 126, as its refusal has it.

Reason: under the default action of either signal, a write that moves no byte
ends the process by the signal, with no status. The run wrote the line that
says SIGXFSZ could not be caught with the signal at whatever action it had, and
the entry dropped the results of both settings and then wrote.

Rejected: to block the signal in the writing thread and keep the line. With no
write, the way behind a failed setting holds no call that a signal's default
action can end. What it costs is that a caller reads the status there with no
line beside it. No input of the tool is known to make one of the settings fail.

One line of the run still stands behind a failed setting, the one that says the
stop signals cannot be handled: SIGXFSZ is caught by then. The run sets no
action of SIGPIPE, as its documentation states.

The cases, in `crates/kestrike-tools/src/tools/suite_with_selection/tests.rs`,
one for each setting, each on a thread on which the kernel refuses that setting
alone: `a_run_that_cannot_catch_sigxfsz_ends_1_and_writes_no_line`,
`an_entry_that_cannot_catch_sigxfsz_returns_its_status_and_writes_no_line` and
`an_entry_that_cannot_ignore_sigpipe_returns_its_status_and_writes_no_line`.
