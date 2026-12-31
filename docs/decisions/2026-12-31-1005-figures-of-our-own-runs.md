# 2026-12-31. A check refuses a page that adds a figure of our own runs

The tool `scan-document-figures` compares a commit with its merge base with a
given base and refuses a figure that a run of ours read where the commit adds
it to a page under `docs/`. The tool `pre-push-checks` runs it for each pushed
tip whose range changes `docs/`.
[Figures of a run](../agents/writing.md#figures-of-a-run) gives the rule, the
five free kinds and their marks.

Reason: this repository is public, and people found such figures by reading, at
the last minute of a landing.

**The wording decides, and no unit does.** A bound and a reading can have the
same number and the same unit. What parts them is that a reading is told as a
run: with a verb of the past, or with a word such as "reading" or "percentile".
A table's row also takes the wording of its column's head and of the sentence
that introduces the table.

**The tool refuses what it cannot tell, and a mark frees it.** The tool cannot
check a mark, so it prints each part that passed by one. A figure added to a
paragraph that was marked before passes by that mark and is printed too.

**A figure of a simulated run has a mark of its own.** Under the mark for a
bound a reader would take a scene's result for a promise of the code. The mark
holds only where a committed case or command gives the same digits at each
start.

**Text that stands at the base is free,** also moved or wrapped anew, so a
figure that `main` already holds stays unnamed until its sentence changes.

**A push is compared with its fork from `main`,** the base of a landing, and
not with the branch's last pushed commit. A branch that merges `main` is then
judged by its own pages alone.

Limits: the tool misses a figure written in words or in a code span, a figure in
a picture, and a sentence that tells of a run by words the tool does not know.

This replaces no decision.
