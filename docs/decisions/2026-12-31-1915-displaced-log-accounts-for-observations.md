# 2026-12-31. A reload removes a log at the displaced name only where the watermark accounts for its observations

This narrows the entry of 2026-12-26 in [Decisions](../DECISIONS.md) that
opens "A reload of the watermark log publishes the log's file again". That
entry lets a reload remove an entry at the log's displaced name where the
live log meets its every mark with no conflict, and says that this "loses
no mark". A mark of a format 3 log also holds an observation, the
checkpoint presence the client last observed for a shard record
(PRESENCE-KEPT in `crates/kestrike/src/storage/store/watermark.rs`), and
the comparison of marks, `Watermark::covers`, reads none. The words hold
for a mark's version, value and adopted checkpoint, and from this entry on
for its observation beside a watermark of format 3.

Beside a watermark of format 3, `FileLog::clears` also holds the entry to
its observations. For each observation the entry holds, the watermark's
mark of that key holds the same observation at an equal version, or an
observation of its own at a higher version. Where one observation is not
accounted for, the entry stands and the reload refuses `AlreadyExists` by
name, as it does over an entry whose marks the watermark lacks. The reset
of a soak store with no shard record (`unguarded` in
`crates/kestrike/src/soak/store.rs`) calls the same function with the
format of the watermark it loaded, so it refuses its plan over such an
entry. `Watermark::covers` keeps its meaning for its other callers, the
staging sweep and the shared log of the test and measure builds.

Beside a watermark of format 2 the rule stays the comparison of marks. A
format 2 file holds no observation and the reload converts it with each
presence not observed. A format 3 file at the displaced name beside it is
what a build that writes format 2 leaves behind its exchange, and that
build dropped each presence by its own rule.

Reason: a format 3 watermark with the entry's marks and fewer
observations passed the comparison of marks, as the file a conversion
records does beside a format 3 file at the displaced name. The start
unlinked the entry, and the client reopened with no presence to hold the
next result to, so a shard record whose checkpoint presence went back at
the marked version passed its check.

What an operator sees: a start over such an entry, which was admitted and
removed the entry, ends at the record writer's refusal
`the displaced name "watermark.displaced" holds an entry, and this write changed nothing`,
exit 4 for the reconciler. `kestrike-reconciler marks` prints each mark's
observation behind its adopted checkpoint:
`, observed at generation <g>: checkpoint slot <slot> session <session> capture <capture> units <units>`
for a record observed to name a checkpoint, and
`, observed at generation <g>: no checkpoint, attempts <E>` for one
observed to name none. The reconciler guide and step 3 of RB-control-plane
state the comparison of two files by those lines, and RB-activation states
the copy that a lab build's reset removes at the displaced name by the
same rule.

Limits: an observation of the entry at a lower version than the
watermark's counts as accounted for where the watermark holds any
observation at its higher version; the two are not compared. The case
`a_reload_beside_a_format_3_log_keeps_a_displaced_entry_whose_observations_the_log_does_not_hold`
of `crates/kestrike/src/storage/store/watermark_formats_tests.rs` holds
the refusal and two entries that clear. No start of a service over such a
state directory was run for this entry.
