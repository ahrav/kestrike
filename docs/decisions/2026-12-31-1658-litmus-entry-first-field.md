# 2026-12-31. The selector takes the first field alone of a litmus entry

`bash scripts/tool.sh select-tests check` gives the command of the litmus step
to one path of an entry of `LITMUS_TESTS` in `scripts/rust-lane.sh`: the path
that opens the entry, behind its quotes alone, and ends at the entry's end or
ahead of a space. Every other path of the list is one that no command
explains. The check refuses it as such where the library's target builds a
test at or below it, and it answers for no keeper.

`first_field` of `crates/kestrike-tools/src/selector/check.rs` holds the rule,
for this one row of the table `DECLARED`. The other rows give their command to
each path that their declaration holds, as before.

This replaces one sentence of the entry of 2026-12-21 in
[Decisions](../DECISIONS.md) that opens "`bash scripts/tool.sh select-tests
check` judges each path": "Each row gives its names the package and the
targets of the command that runs them." The row `LITMUS_TESTS` gives them to
an entry's first field alone.

Reason: the lane hands `${entry%% *}` of each entry to the test executable
under `--exact` and reads the rest as the loop's label. The check read a test
path in a label as a test that the step runs, so a label could give a keeper
of the library's target the witness of a run that no command makes.

The rule follows that expansion to the byte. An entry that opens with a blank
hands on no name, and one that goes on with a tab hands on a name that holds
the tab, so the check credits the path of neither.
