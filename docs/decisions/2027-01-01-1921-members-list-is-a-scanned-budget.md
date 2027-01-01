# 2027-01-01. The scan for weakened tests reads the length of a row's `members` list as a budget

`bash scripts/tool.sh scan-weakened-tests` reports `budget-lowered` where a
row of `scripts/test-inventory.json` stands at both ends of the range and its
list `members` grows shorter or goes absent. The line names the list and its
two lengths, as `members: 16 -> 2`, and the class blocks until a commit of the
range gives a reason, as for every other budget of the file.

Reason: 24 rows of the qualified lanes state their runs as that list, and in
22 of them no number beside it counts the runs. The scan compared numbers and
texts alone, so a change could take most seeds out of a row that stays and
pass with no line.

What it asks for is one `Weakens-Test` line with its reason. A member that
goes because its case went passes with that line. One change of `main` since
1 December would have been asked for it: a scheduled root of the fleet left
its row, which went from 333 members to 332, when the case behind it had
changed.

The scan compares lengths and no names. A member that is added is no finding,
and neither is one that is renamed while the count stays: a name states no
budget, and the row's judge holds the names to the lines of the run. A row
that leaves whole stays no finding of this class, as a row with a number does.

A range of seeds in a Rust file and a budget in a file that moves stay unread.
[The guide](../agents/ci.md#pre-push-checks) gives both to the reviewer. A
pattern for either would need a run over the tree and its past changes that
shows no false hit, and none was made.
