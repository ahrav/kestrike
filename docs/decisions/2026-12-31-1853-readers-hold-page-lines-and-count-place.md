# 2026-12-31. The raw pair reads a volume's file with no page line for a pilot alone, and the pair's reader refuses a phase line whose `handle_counters` name `poll_turns`

From 2026-12-31 `measure-raw-pair lines` gives a volume's file that
holds no page line no line and no record unless the call states
`--purpose pilot`. Without the word it ends at exit 1 with one sentence
that names the file and the missing page lines, behind the reads of both
files, so a pair that is refused for another cause keeps that cause's
sentence. With the word the lines are those of the file's rows and the
record states each reading as failed, as before.

From the same day `read` of
`crates/kestrike-tools/src/tools/measure_pair/driven.rs` refuses a phase
line whose `handle_counters` name `poll_turns`, a line of the read-back
among them, at that line and with the member's name, whether the line
states its count beside the two maps or not. `measure-pair lines` then
ends at exit 1 with no line and no record.

A file that the served kind's rule file admits reads as before. A
volume's file with both readings of the statistics page at every part
gives the lines it gave, and a driver's file whose phase lines state the
count beside the maps and name it inside neither reads as it did. No
word of a call is added: the purpose of a pilot has its word.

This narrows three earlier records, and each of them stays as it is.

- The entry of 2026-12-20 under "What is committed" in
  [Decisions](../DECISIONS.md), the entry that opens "The raw path's
  measure of the device kind, which the entries of 2026-12-15 and
  2026-12-19 above keep committed, takes two observations more", says
  that `lines` "takes a volume's file with both readings' records at
  every part or a page line at none". The reader still takes both. The
  command now gives the second a line for a pilot alone.
- The decision of 2026-12-31 in
  `docs/decisions/2026-12-31-0931-raw-pair-first-unit-form.md` gives
  `--purpose pilot` one use, a file of the first unit's form. The word
  now admits a file with no page line as well. Under
  `--page-lines first-unit-form` the refusal of a file whose first part
  holds no open reading says what was read, that the file holds no page
  line behind its header, where the open reading of its first part
  stands, where it said that the file holds no page line; the exit stays
  1.
- The decision of 2026-12-31 in
  `docs/decisions/2026-12-31-0930-driver-file-poll-turns.md` asks the
  count at both bounds of each phase and none of the read-back's two
  lines, and that stays. Three files read otherwise than under it. A
  line of `load`, `steady` or `saturation` that names `poll_turns`
  inside `handle_counters` alone was refused as a line that states no
  count; it is now refused for the place of the name. A line of the
  read-back with the name inside the map alone was taken; it is now
  refused, and the read-back's lines still need no count. A line that
  states the count beside the maps and names it inside the map, on any
  of the eight lines, was taken; it is now refused.

Reason: `verification/measurement/targets/value-rules-io2-served.md`
seals the kind `io2-served` only at a head whose measuring programs keep
each of its sentences. It builds a run of record of the raw pair at a
head that holds the second unit of the page writer and reader, and gives
an intact file of the first unit's form pilot lines alone, so a file
with no page line comes from neither head and stands for no run of
record. It asks for `poll_turns` on each phase opening and closing line
"beside `counters` and `handle_counters` and not inside either map".
Until this decision the run's order alone kept both sentences: an order
that offered a file for a run of record checked ahead of the reader that
the volume's file holds page lines and that no `handle_counters` of a
phase line names `poll_turns`. One duty stays the order's: a first
unit's file whose every page read returned holds no line that shows its
form, so the order names it from the build record of the volume case.
