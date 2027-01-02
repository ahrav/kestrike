# 2027-01-02. A push is refused for a row of a workload file that it left off its file

The pre-push tool compares each row of `inputs` of each
`verification/measurement/targets/workload-*.json` with the file it names, at
the base and at the tip of each pushed range. It refuses the push for a row
that the range itself left off its file, and it never writes. Reason: a
changed file left its rows stale with no word to its writer, and stale rows
were found and recorded by hand afterwards.

**The rule.** A row that is off passes in two cases alone: the new table
`verification/measurement/targets/later-digests.tsv` states the digest that
the file has now, or the range's base, or the tip's merge base with the
clone's `origin/main`, holds the same row off with the same digests. The second case
keeps a landing of another change from stopping every later push. Such a row
is printed as one with no record. It does not hold where the table of such a
base stated the file and the tip's table does not: a line leaves the table only
where its file is back at its rows. A line of the table is held to its file as
a row is. A workload file or a table that does not read ends the push with
exit 3. [The pre-push checks](../agents/ci.md#pre-push-checks) give each line
that the tool prints.

**What it asks of a writer.** A change of a listed file records its rows anew
in the same push, for each list that is not sealed. For a sealed list it
leaves the list and states the file's new digest in the table. The cost is
one more line in such a push.
[The table of later digests](../agents/tools.md#the-table-of-later-digests)
gives the form.

**The older sentence that turns.** The check was first asked for with the
sentence "a kind whose inputs a seal holds takes no change of a listed file".
It no longer holds. `main` has changed files that the sealed list of `io2`
names since 2026-12-27, kept the list and stated each later digest in the
same commit. The other sealed lists had no place for such a digest, and the
table is that place for every list. So a repair of a file in a sealed list is
possible, and it is never silent: each push prints a line for each listed
file that it changed. The first half of the sentence stands: a row is
recorded in the same change where the kind's entry lets a row be recorded
anew. The tool says of no kind that it is sealed, since no tracked file tells
a program so.

**The start.** This change gives a line to each listed file that is off any
of its rows, so no drift starts without one. It records no row of a workload
file anew. The case `each_input_the_io2_workload_s_seal_pins_holds_its_pinned_digest`
keeps its own table, and a change of a file that `workload-io2.json` lists
writes both.

**Two standing sentences that this makes untrue.** Both stand in
[Decisions](../DECISIONS.md) under "What is committed" and keep their bytes:

- "No program of the tree names the directory.", in the entry of 2026-12-10
  on `verification/measurement/targets/`. The entry of 2026-12-28 on the three
  measuring tools had it read "no command of the tree names the directory".
  The pre-push tool now names it.
- "No program of the tree compares a row of `inputs` with its file", in the
  entry of 2026-12-15 on the 48 `inputs` of `workload-ebs.json`. The entry of
  2026-12-22 on the case of `io2` left it standing for the kinds `ebs` and
  `nvme`. The tool `workload-inputs` compares on a call, and the pre-push tool
  on each push.

**Limits.** The hook alone runs the step, so a push without the hook is not
compared. The case
`the_checkout_s_table_states_each_listed_file_that_is_off_a_row` reads the
checkout's commit for that reason, and it has a cost: behind a landing that
turned a listed file and stated nothing, the tools' cases are red until the
line lies. The table can state no absent file, so a listed file leaves the
tree only with its row.
