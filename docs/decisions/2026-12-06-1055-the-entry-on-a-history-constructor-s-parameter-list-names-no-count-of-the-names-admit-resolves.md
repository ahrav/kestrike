The entry
`docs/decisions/2026-12-06-0640-a-history-constructor-s-parameter-list-runs-to-the-parenthesis-that-closes-it.md`
says that no constructor of the tree holds a parenthesis in its list, "and
`admit` resolves the 553 names it resolved". This entry corrects that
sentence: the change of `history_names` left `admit` resolving each name
that it resolved before, and the statement holds for whatever count the
tree holds. The arrays of the histories held 571 names at
`7e5622fbf548`, the commit of `main` that carries the entry, as
`history_names` of `scripts/verify-receipts.py` counts them there. The
entry file of 06:40 stays as it landed. Reason: the entry states what the
change did, that no name stopped resolving, and a count of names is true of
one tree alone and wrong at the next landing that adds a history; the
entry landed with the earlier count while the tree it landed on already
held more names, and a landed entry file is corrected by a new entry that
names it.
