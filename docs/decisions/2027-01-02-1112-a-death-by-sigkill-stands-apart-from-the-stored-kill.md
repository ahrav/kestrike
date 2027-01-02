# 2027-01-02. The fault controller states a death by SIGKILL apart from the kill the lane stored, and the older rule on a negative exit stands with the input on which it is not kept

For an uncredited receipt of the launch that holds an exit of `-SIGKILL`
beside a kill the lane stored for the case with no `ended`, the fault
controller's reason (`credit` of
`crates/kestrike-tools/src/fis_controller/finish.rs`) is now

`the case's lane receipt is uncredited and its case died by signal 9; the lane stored a kill of that case at its declared point: <first failure>`

with ` and its test's result was not read` ahead of the colon where an
entry holds an exit and no summary. The verdict stays INCONCLUSIVE, the
judge is not asked and the section holds no digest of a credit. Every
other verdict of the reading stands: a failed summary line, a negative
exit beside no stored kill, another signal beside a stored kill, a
`killed` of another case or route, and a stored kill that holds `ended`
each disprove as before.

The older rule, as the controller held it ahead of `killed_as_declared`:

An uncredited receipt that holds a negative `exit` is DISPROVEN, by `the case's lane receipt is uncredited and its case died by signal <n>`.

NOT KEPT on the input that
`fis_controller::finish::a_death_by_a_signal_goes_ahead_of_an_unread_result_and_the_lane_s_declared_kill_is_none`
plays: a role that declares a kill, a lane that sends its SIGKILL at the
declared point and stores the kill, a case that exits by that signal,
and a receipt that is uncredited for another reason, as for a witness
the case lacks. The older rule calls that receipt DISPROVEN, so the kill
that the role asks for is the disproof, also where the receipt's only
fault is the lane's own. The case does not play a death by another
SIGKILL between the lane's last read of the leader's status and its
send, which leaves the same receipt: that one reads INCONCLUSIVE too,
and nothing says that it may be one.

The words this replaces:
`the case's lane receipt is uncredited and the lane killed its case as declared: <first failure>`.
They named a sender, and the receipt cannot show one: it holds the
case's exit and what the lane stored of its own send, and the entry of
2026-12-30 in [Decisions](../DECISIONS.md) that opens "A kill behind a
leader that had ended is no kill at the declared point" states under
its limits that the absence of `ended` does not show that the lane's
kill ended the leader. The reason now opens with the older rule's words
for the death, byte for byte, and gives the stored kill behind them as
evidence of its own.

The three consumers of a stored kill each turn down one that holds
`ended`, in the `killed` event, in the object of a kill the lane could
not record and in the object that a lane with no observer log stores,
and no code changes for that. The cases:
`hardware_run::case::tests::a_kill_role_whose_leader_had_ended_ahead_of_the_lane_s_kill_is_failed`
and `hardware_run::case::tests::a_kill_stored_with_no_log_behind_a_leader_that_had_ended_fails_the_role`
for the lane, `hardware_lane::defects::tests::a_killed_role_without_its_kill_is_the_defect`
for the judge, and the case named above for the controller.
