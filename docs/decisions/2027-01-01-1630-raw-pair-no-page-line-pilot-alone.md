# 2027-01-01. `measure-raw-pair lines` reads a volume's file with no page line for a pilot alone

From 2027-01-01 `measure-raw-pair lines` gives a volume's file that
holds no page line no line and no record unless the call states
`--purpose pilot`. Such a file has the form of one that a raw volume
case wrote ahead of its readings of the volume's statistics page.
Without the word the call ends at exit 1 with one sentence that names
the file and the missing page lines and names no form. The refusal
stands where the first unit's form is refused, behind the reads of both
files and ahead of the derivation, so a pair that a read of either file
refuses, or that is refused as the first unit's form, keeps that cause's
sentence. With the word the file gives the lines, the notes and the
record that it gave before this decision.

The record of such a pilot states each reading of the volume as failed
with the reason "the file holds no page line", as it did before, and
gets no new word. It names no form: it holds no `page_lines`, since the
file is not of the first unit's form. So a record over a file with no
page line does not show that its call stated a pilot, and a record of
that kind written before this decision came from a call that needed no
such word.

Three readings stay as they were. A volume's file that holds both
readings at every part and is not of the first unit's form gives its
lines and its record to a call that states no purpose. A file of the
first unit's form is read as the entry of 2026-12-31 states. And
`--page-lines first-unit-form` beside a file with no page line ends at
the reader's refusal of that word, with `--purpose pilot` and without
it.

This adds to
[the entry of 2026-12-31 on the first unit's form](2026-12-31-0931-raw-pair-first-unit-form.md),
which stays as it is. It narrows one clause of the entry of 2026-12-20
under "What is committed" in [Decisions](../DECISIONS.md), the entry
that opens "The raw path's measure of the device kind, which the entries
of 2026-12-15 and 2026-12-19 above keep committed, takes two
observations more". That entry keeps its bytes, and a separate file
cannot amend an entry of that section: the entry of 2027-01-02 at the
end of the section names it and narrows the clause. The entry of
2026-12-20 says that `lines` "takes a volume's file with both readings'
records at every part or a page line at none": the reader still takes
both, and the command now gives the second its output for a pilot alone.

Reason: `verification/measurement/targets/value-rules-io2-served.md`
says that a run of record of the raw pair is built at a head that holds
the second unit of the page writer and reader, whose volume case writes
both readings at every part. A file with no page line is no file of such
a run, and its record states each reading of the page as failed. `lines`
is told no purpose but a pilot, so it holds the refusal itself, as it
does for the first unit's form. The rule file's paragraph on the
provisioned limit gains one sentence that states what the command does
with such a file. No other sentence of the rule file changes: the row of
the rule file in
`verification/measurement/targets/workload-io2-served.json` moves for
that one sentence, and the row of
`crates/kestrike-tools/src/tools/measure_raw_pair/command.rs` with the
command.

Behind the form of a failed page line, whose `state` stands between
`page` and `failed`, the rule file says "The tip's programs do not yet
keep this form." That sentence speaks of the commit that the rule file
names as the tip, and this change leaves it as it is. What the code
holds at the head this entry was written at is a fact of that head and
no word on the tip. The writer there holds the form: `pageless` of
`crates/kestrike/src/storage/device/spdk/page_reading.rs` writes the
member, and `page` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/raw_volume.rs`
calls it with a state of the closed set at each reading that gave no
page. The reader there holds it: `failed` and `paged` of
`crates/kestrike-tools/src/tools/measure_raw_pair/raw.rs` judge the
order of the readings and the looks by the state, and refuse a state
outside the closed set and a file whose failed lines hold a state at
some and none at others.

Limits: the cases of the tools crate hold the refusal, the pilot's
output and the place of the refusal on made files. No stored samples
file was judged again for this entry, and no run on a device was made.
