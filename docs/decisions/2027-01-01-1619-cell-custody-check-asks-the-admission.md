# 2027-01-01. The measuring cell's custody check asks the admission's one judgment for the aside names, and the owner's proof lifts the mark at its own name alone

This adds to
[the decision of 2026-12-31 on the wipe and a mark at an aside name](2026-12-31-1258-gated-wipe-judges-aside-marks.md).
It replaces no decision.

## What the check judges

The cell's commands check the custody mark ahead of a bind, a release and
a tenure, by `judged_mark` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/measure.rs`.
In the head form the check reads the entry at the mark's own name,
`cell-unstopped`. It refuses at once where that entry does not read,
holds no boot's id, or stands beside a malformed boot id. Behind every
other reading of that name, a mark of the running boot and a mark of an
earlier boot among them, it asks one function: `bind::judged_marks` of
`crates/kestrike/src/bind/boot_mark.rs`, the judgment behind
`OwnerLock::unmarked_boot`. The cell asks it in one place, `judged` of
`cell/binding/proof.rs`.

That function judges each entry at a name that a removal sets the mark
aside to, `cell-unstopped.<pid>.aside`, and then the entry at the mark's
own name. It turns down an entry that holds the running boot's id or no
boot's id, and one that does not read as a regular file on the
directory's own mount. It does not turn down a mark of an earlier boot.
The cell words the answer and names an entry at an aside name by its
path. It holds no form of an aside name and no rule for an entry at one.

A mark of an earlier boot at an aside name passes the check and stays
until a `wipe` removes it. It can still refuse a command: a removal of
the mark by a process of the number in the entry's name takes the mark to
that name, and is refused beside the entry.

Reason: a removal that ends between its rename and its unlink leaves the
mark at its process's name. An owner's admission already judges those
names, and two judgments of one entry can come apart.

## The start form

`unmarked_boot` of `cell/binding_start.rs` stands where the head form
asks the admission. It turns no entry down, so the start tree's check is
the read of the mark's own name alone.

Reason: the crate of the start commit holds no such judgment. A second
body of the rule in the start form would be a copy of it. No build of
the start tree can be shown to compile such a copy while the row `cell`
of `bash scripts/tool.sh start-form-overlays` is red at the base.

## Which mark the proof lifts, and when

The owner's read of the mark ahead of an environment is `proved` of
`cell/binding/proof.rs`. It makes the proof of a quiet controller, and
the proof's last step lifts the mark at its own name, only where a mark
of the running boot stands and the admission's judgment turns down the
mark at its own name. The admission judges that name last, so it then
turned down no entry at an aside name.

Beside an aside entry that the judgment turns down, the read refuses by
the line that names that entry by its path. This holds with a mark of
the running boot at the mark's own name and with none there. The read
does not touch the controller, lifts no mark and starts no environment.

Reason: the proof's last step removes the mark at its own name alone.
Two histories went wrong before. With a mark of the running boot at both
kinds of name, the check answered on the mark's own name, the proof
lifted that mark, and the environment started beside the aside entry;
the tenure was refused only behind that start. With the aside entry
alone, the proof reached the controller, and its removal then refused at
the mark's own name, which held nothing.
