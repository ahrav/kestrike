# 2027-01-01. `formats built` refuses a record that the writer does not write

`kestrike-inspect formats built` refuses a build record whole, at status
2 with nothing on standard output, unless the record names the seven
programs a release ships and holds their prints as `build-record write`
writes them. This adds to choice (6) of the entry of 2026-12-30 under
"Failover rollout" in [Decisions](../DECISIONS.md) that opens "The tool
`build-record write` makes one release build of the seven programs a
release ships" (BUILD-RECORD), as
[the entry of 2026-12-31](2026-12-31-1058-build-record-syncs.md) amended
it. Every word of that choice stands.

The reader refuses three records more, each of the lines' form:

1. A record whose output lines are not `kestrike-bind`,
   `kestrike-client`, `kestrike-inspect`, `kestrike-owner`,
   `kestrike-reconciler`, `kestrike-record` and `kestrike-soak`, in that
   order and no other. The sentence names the first line that does not
   name its program, or the line that names an eighth output.
2. A record whose sets do not stand in the order of the outputs that
   printed them, each output but the owner. The sentence names the line
   that opens the first set out of that order.
3. A record with a set that holds other rows than the first set, row by
   row. The sentence names the line that opens that set.

A record that the form of choice (6) refuses is refused by that choice's
sentence as before: the three refusals stand behind it. The lines and
the status for a record that the writer writes do not change.

Reason. Until this entry the reader took the outputs from the record
itself. Its last line counts the outputs that read `equal` among the
record's own output lines, and the run ends 0 where that count is whole.
A record with the owner's line taken out, beside the six other files,
read `laid=6/6` and ended 0. A count of the record's own lines cannot
show that a release is whole: the record that lacks a program lacks the
line that would count it. The same reader ended 0 over a record that
names another program in a release's place, or an eighth, beside a file
of that name. The writer builds the programs of its own table,
`PACKAGES`, writes their prints in the order of the outputs, and writes
no record unless the six prints hold equal rows. A record that departs
from that is the record of no build the tool made, and a set with other
rows passed seven equal files where no capture of that set was given.
These are faults of the record and no mismatch of a laid file, so they
take the status of a refused record, 2, and no verdict line.

The inspector holds the seven names in a list of its own, `PROGRAMS` of
the module `built` in `crates/kestrike/src/bin/kestrike-inspect.rs`, and
takes none from the record. No list of the kernel crate names the
release's programs, and that crate does not depend on the tools crate,
which holds the writer's table. The unit case
`the_inspector_s_list_of_a_release_s_programs_is_the_tool_s_table_in_the_order_of_the_names`
of `crates/kestrike-tools/src/tools/build_record/tests.rs` holds the
list to the table, and the row of
`crates/kestrike-tools/src/tools/build_record/mod.rs` under "Rules held
twice" in `docs/agents/tools.md` names the pair.

Limits. The record still carries no signature: a record of the seven
names, in their order, with equal rows can be written by hand. The
reader holds the record's sets to each other and to no set of a
release's list. No run of either command on a deployment is recorded.
