# 2027-01-01. `measure-raw-pair lines` marks each line of a volume's file with no page line

`measure-raw-pair lines` gives a volume's file that holds no page line
its lines and its record, with `--purpose pilot` and without it. Such a
file has the form of one that a raw volume case wrote ahead of its
readings of the volume's statistics page. That is what the entry of
2026-12-20 under "What is committed" in [Decisions](../DECISIONS.md)
gives, the entry that opens "The raw path's measure of the device kind,
which the entries of 2026-12-15 and 2026-12-19 above keep committed,
takes two observations more": it says that `lines` "takes a volume's
file with both readings' records at every part or a page line at none".
That clause stands as written, and that entry keeps its bytes.

This decision adds a mark. Each `MEASURE` line that `lines` prints of
such a file carries the member `no_page_lines` at the number 1 in its
`members`, as the line's last member: the form in which
`measure-pair lines` writes `no_install` and `no_digests`. But for the
mark each line is the line of the file's rows. The mark stands with
`--purpose pilot` and without it, since the word changes nothing of what
the file holds. One sentence on standard error, ahead of the reference,
names the file, the missing page lines and the mark.
`measure-compare rows` refuses a line that carries the mark, as it
refuses a line that carries one of the other two, so no line of such a
file stands in a comparison.

The record of such a file is the one the command wrote before. It
states each reading of the volume as failed with the reason "the file
holds no page line", names no form, since the file is not of the first
unit's form, and gains no member. A record holds no line and no digest
of one, so the mark stands in the lines alone; the failed readings show
a reader of the record that the file held no page line.

Three readings stay as they were. A volume's file that holds both
readings at every part and is not of the first unit's form gives its
lines, none marked, and its record to a call that states no purpose. A
file of the first unit's form is read as
[the entry of 2026-12-31 on the first unit's form](2026-12-31-0931-raw-pair-first-unit-form.md)
states, which stays as it is. And `--page-lines first-unit-form` beside
a file with no page line ends at the reader's refusal of that word,
with `--purpose pilot` and without it.

Reason: `verification/measurement/targets/value-rules-io2-served.md`
says that a run of record of the raw pair is built at a head that holds
the second unit of the page writer and reader, whose volume case writes
both readings at every part. A file with no page line is no file of such
a run, so no line of it may stand for a ceiling, a target, a noise
reading or a seal. The mark holds that at the comparison, the place
where such a line would be taken, and leaves each caller what the entry
of 2026-12-20 gives.

The form that was turned down is a refusal. Under it `lines` gave such a
file no line and no record, at exit 1, unless the call stated
`--purpose pilot`. A call that gives nothing takes back what the entry
of 2026-12-20 gives: each caller that got lines and a record of such a
file would have got neither. The mark keeps that entry's clause whole
and still keeps the lines out of a comparison. This file keeps the name
it got under the form that was turned down, and the entry of 2027-01-02
at the end of "What is committed" names it.

The rule file's paragraph on the provisioned limit gains one sentence
that states what the command does with such a file. No other sentence of
the rule file changes: the row of the rule file in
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

Limits: the cases of the tools crate hold the lines, the mark, the
record and the comparison's refusal on made files. No stored samples
file was judged again for this entry, and no run on a device was made.
The comparison reads the marks of the file of lines that it is given
and does not show which program wrote a line: a line whose mark was
taken out behind the command is an unmarked line to it.
