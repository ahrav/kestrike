# 2027-01-01. The scan for weakened tests reads the length of a row's `members` list as a budget

The length of the list `members` of a qualified row of
`scripts/test-inventory.json` is a declared budget of every such row.
`bash scripts/tool.sh scan-weakened-tests` compares it at the same lane and
string `id` alone. There, a shorter list, or one that goes or stops being a
list where it had members, reports `budget-lowered`; a row that leaves no row
behind at its old place is not compared. A list of that name that is not the
field `members` of a qualified row is no budget. The line names the list, its
old length and its new one or `absent`, as `members: 16 -> 2`, and the class
blocks until a commit of the range gives a reason, as for every other budget
of the file.

Reason: 24 rows of the qualified lanes state their runs as that list, and in
22 of them no number beside it counts the runs. The scan compared numbers and
texts alone, so a change could take most seeds out of a row that stays and
pass with no line.

What it asks for is one `Weakens-Test` line with its reason, also where a
member goes because its case went. That line clears each `budget-lowered`
finding of `scripts/test-inventory.json`, a text that goes among them, and no
other key: a case of the tools crate that the same change removes is
`case-removed` and asks for a line of its own. One change of `main` since
1 December would have been asked for it: a scheduled root of the fleet left
its row, which went from 333 members to 332, when the case behind it had
changed.

The scan compares lengths and no names. A member that is added is no finding,
and neither is one that is renamed while the count stays: a name states no
budget, and the row's judge holds the names to the lines of the run. A row
that leaves whole stays no finding of this class, as a row with a number does.

The scan still reads neither end of a literal range of seeds in a Rust file,
and compares no budget across the two paths of a file that moves.
[The guide](../agents/ci.md#pre-push-checks) gives both to the reviewer. A
pattern for either would need a run over the tree and its past changes that
shows no false hit, and none was made.
