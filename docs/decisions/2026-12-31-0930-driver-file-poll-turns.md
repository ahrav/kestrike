# 2026-12-31. The pair's reader refuses a driver's file that states counters by its count of poll turns

From 2026-12-31 `read` of
`crates/kestrike-tools/src/tools/measure_pair/driven.rs` refuses a
driver's file that states counters and whose opening or closing line of
`load`, `steady` or `saturation` states no `poll_turns`, or whose count
falls from a phase's opening line to its closing line, as the served
kind's rule file asks of a file offered for a candidate. A file of the
earlier form states no counters and no count: it reads as the entry of
2026-12-22 under "Measurement tools" in [Decisions](../DECISIONS.md)
says, the entry that opens "`measure-pair lines` reads two forms of a
driver's file", with its retries unknown, and stands for no candidate.

That entry stays as it is. It says that a phase line of the form that
states counters "may state `poll_turns`"; this decision asks the count
of that form at both bounds of each of the three phases. The refusal
names the line, the phase and the fault, and `measure-pair lines` ends at
exit 1 with no line and no record. Equal counts are taken, no order is
held between two phases, and the read-back's two lines need no count.
The count is held once every line of the file stands in its form, so a
fault of a line's form keeps its words and is named first.

Reason: `verification/measurement/targets/value-rules-io2-served.md`
seals the kind `io2-served` only at a head whose measuring programs keep
each of its sentences, and it says that a file offered for a candidate
without the count at either bound, or with a falling count, must be
refused. The same file says that the earlier driven form reads as that
form and stands for no candidate, so the count is asked of the form that
states counters alone.
