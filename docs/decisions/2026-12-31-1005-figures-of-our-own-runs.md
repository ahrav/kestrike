# 2026-12-31. A check refuses a page that adds a figure of our own runs

The tool `scan-document-figures` compares a commit with its merge base with a
given base and refuses a time, a rate or a share that a run of ours read where
the commit adds it to a page under `docs/`. The tool `pre-push-checks` runs it
for each pushed tip whose range changes `docs/`.
[Figures of a run](../agents/writing.md#figures-of-a-run) gives the rule, the
five free kinds and their marks.

Reason: this repository is public, and people found such figures by reading, at
the last minute of a landing.

**A figure is a time, a rate or a share.** The rule names those three
([the decision](2026-12-31-0915-run-figures.md)). A first form refused every
number beside a verb of the past. Over the last 80 landings of `main` it stopped
twice as many lines, most of them rows of the runbooks and guides that name an
exit status, a step or a count of rows, and a mark there would say nothing.

**Between a bound and a reading the wording decides, and no unit does.** A bound
and a reading can have the same number and the same unit. What parts them is
that a reading is told as a run: with a verb of the past, or with a word such as
"reading" or "percentile". A table's row also takes the wording of its column's
head and of the sentence that introduces the table.

**The tool refuses what it cannot tell, and a mark frees it.** The tool cannot
check a mark, so it prints each part that passed by one. A figure added to a
paragraph that was marked before passes by that mark and is printed too.

**A figure of a simulated run has a mark of its own.** Under the mark for a
bound a reader would take a scene's result for a promise of the code. The mark
names the committed case that gives the same digits at each start, so a reader
can run it. The tool asks for the name and does not look for the case.

**Text that stands at the base is free,** also moved or wrapped anew, so a
figure that `main` already holds stays unnamed until its sentence changes.

**A push is compared with its fork from `main`,** the base of a landing, and
not with the branch's last pushed commit. A branch that merges `main` is then
judged by its own pages alone.

**Each commit that a push sends is judged,** since each one is public from then
on. Below the tip the tool names only text that the tip no longer holds, so a
figure stands in one line of the report and a mark that a later commit adds
still frees it. The tip's copy of a table row counts only under the same head
and behind the same introducing sentence, since the same cells say another thing
in another table. A figure of a parent counts only under the mark it had there,
so one that lost its mark is named. A tip with no comparison base has no free
text: a scan that was left out there would let a whole `docs/` pass unread.

Limits: the tool misses a figure written in words or in a code span, a count
that a run read, a figure in a picture, and a sentence that tells of a run by
words the tool does not know.

This replaces no decision.
