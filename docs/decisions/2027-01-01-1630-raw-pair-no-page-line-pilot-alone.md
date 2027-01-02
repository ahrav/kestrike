# 2027-01-01. `measure-raw-pair lines` marks each line of a volume's file with no page line

Where `measure-raw-pair lines` takes a pair whose volume's file holds no
page line, each `MEASURE` line that it prints carries the member
`no_page_lines` at the number 1 in its `members`, with `--purpose pilot`
and without it. Such a file has the form of one that a raw volume case
wrote ahead of its readings of the volume's statistics page. The entry
of 2026-12-20 under "What is committed" in [Decisions](../DECISIONS.md),
the entry that opens "The raw path's measure of the device kind, which
the entries of 2026-12-15 and 2026-12-19 above keep committed, takes two
observations more", says that `lines` "takes a volume's file with both
readings' records at every part or a page line at none". That clause
stands as written, and that entry keeps its bytes.

The member is the line's last, in the form in which `measure-pair lines`
writes `no_install` and `no_digests`. `measure-compare` of this tree
turns away an input that holds a line with that member, as it turns away
one with either of those two. A comparison built ahead of this change
does not know the member.

The name is the comparison's from this change on. It turns away an input
that holds a line with a member of that name, at the number 0 as at the
number 1, so a member `no_page_lines` that a driven client's header
states is turned away there too. That is new.

The reader prepares one sentence, ahead of the reference, that names the
file and the mark. Nothing is promised of standard error.

The record states each missing reading as failed, with the reason "the
file holds no page line", and names no form. It does not tell such a
file from one whose page lines each failed with those words. A record
holds no line and no digest of one, so the mark stands in the lines
alone.

Where the reader takes a pair whose volume's file holds both readings at
every part, no line carries the mark. A file of the first unit's form is
read as
[the entry of 2026-12-31 on the first unit's form](2026-12-31-0931-raw-pair-first-unit-form.md)
states, which stays as it is. Beside `--page-lines first-unit-form` a
file with no page line gives no line, with `--purpose pilot` as without
it.

Reason: `verification/measurement/targets/value-rules-io2-served.md`
says that a run of record of the raw pair is built at a head that holds
the second unit of the page writer and reader, and that neither the
lines nor a record of a pair whose volume's file holds no page line
stands for a ceiling, a target, a noise reading or a seal. The mark lets
`measure-compare` of this tree turn such lines away.

The form that was turned down is a refusal. Under it `lines` gave such a
file no line and no record, at exit 1, unless the call stated
`--purpose pilot`. For a call that states no pilot, that takes back the
clause of the entry of 2026-12-20. This file keeps the name it got under
the form that was turned down, and the entry of 2027-01-02 at the end of
"What is committed" names it.

The rule file's paragraph on the provisioned limit gains one sentence:
where the reader takes such a pair, each line that it gives carries the
mark, and neither those lines nor a record of such a pair stands for a
ceiling, a target, a noise reading or a seal. No other sentence of the
rule file changes: the row of the rule file in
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
page. The reader there reads it: `failed` of
`crates/kestrike-tools/src/tools/measure_raw_pair/raw.rs` refuses a
state outside the closed set, and a failed page line with a state in a
file that holds one with none.

Limits: the cases of the tools crate hold the mark on each printed line,
the record and the comparison's refusal on made files. No stored samples
file was judged again for this entry, and no run on a device was made.
The comparison reads the members of the lines that it is given and does
not show which program wrote a line.
