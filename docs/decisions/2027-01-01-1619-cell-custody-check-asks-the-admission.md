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
path. The head form holds no rule for an entry at an aside name, and it
reads no name by the form of one: the listing is the admission's.

A mark of an earlier boot at an aside name passes the check and stays
until a `wipe` removes it. It can still refuse a command: a removal of
the mark by a process of the number in the entry's name takes the mark to
that name, and is refused beside the entry.

Reason: a removal that ends between its rename and its unlink leaves the
mark at its process's name. An owner's admission already judges those
names, and two judgments of one entry can come apart.

## A directory that does not open

The check fails where the state directory does not open or does not
list, in both forms. `judged` of `cell/binding/proof.rs` holds no
exception for an absent directory.

Under the owner lock the callers hand the check the path of the lock's
own descriptor, under `/proc/thread-self/fd`. That path names the locked
directory only on a thread that holds the descriptor at that number.
Where it stops resolving, the lock still holds a directory that the
check did not read, and the error of that open says nothing of an
absent directory.

One caller may be handed a path that names no directory: `unmarked` of
`cell/counted.rs`, the read that a run of several owners makes ahead of
its bind. It reads by the run's configured path, with no lock held and
ahead of the step that makes the state directory. It looks the path up
itself and passes where the path names no entry.

Reason: a directory that was not read shows no name free of a mark. A
path that did not resolve read as a directory with no mark for every
caller, the holders of the lock among them.

## The start form

`unmarked_boot` of `cell/binding_start.rs` stands where the head form
asks the admission. The crate of the start commit holds no admission, so
the start form judges no entry's bytes. It returns the answer of
`aside_unjudged` of `cell/measure.rs`, which lists the state directory
and refuses an entry at a name that a removal sets the mark aside to,
whatever boot the entry names and whatever it holds. The refusal names
the entry by its path and tells the reader to take a new state directory
and to leave the entry where it is. A directory that does not open or
does not list fails the check. A directory that lists and holds no such
name passes.

The name is the custody mark's alone: `cell-unstopped.<pid>.aside` in
any ASCII case, for a process number above 0. The removal name of
another record, as `cell-open.<ordinal>.<pid>.aside`, refuses nothing.
The form stands once in the cell, in `aside_of` of `cell/state.rs`. The
cell's removals write it through `aside_name`, and the start form's
check reads it through `set_aside`. The admission reads the same form in
`crates/kestrike/src/bind/boot_mark.rs`, and a case of
`cell/binding/quiet_tests.rs` holds the two readers to one answer over a
table of names.

A mark of an earlier boot at an aside name so refuses each command of a
start-form cell on that directory, its release among them, until the
cell takes a new directory. The head form releases a device that is
still bound under the old one.

Reason: a removal that ends between its rename and its unlink leaves
this boot's mark at an aside name alone, and a start form that read the
mark's own name alone started beside it. The start form cannot tell a
stale entry from a current one, since that rule is the admission's and a
second body of it would be a copy. So it refuses by the name, and the
entry stays as the evidence of a stop that was not proven.

Limit: `bash scripts/tool.sh start-form-overlays` is red for the row
`cell` at the commit this change starts from, so no build compiled the
one line that the start form holds. The look it returns is compiled and
run in the head tree's test build.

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

The read decides from one pass of the check, `judged_mark` of
`cell/measure.rs`. The pass's refusal carries whether the entry that
refuses holds the running boot's id and whether it stands at the mark's
own name or at an aside name. The read makes the proof for a mark of the
running boot at the mark's own name, starts its environment where the
pass refuses nothing, and returns every other refusal by its own line. It
asks no second pass. So a pass that failed at a read, a listing or an
open refuses the start by that failure, whatever a later pass would
read. The proof's last step still removes the mark only where two reads
of the entry through one descriptor hold the running boot's id.

Reason: the proof's last step removes the mark at its own name alone.
Two histories went wrong before. With a mark of the running boot at both
kinds of name, the check answered on the mark's own name, the proof
lifted that mark, and the environment started beside the aside entry;
the tenure was refused only behind that start. With the aside entry
alone, the proof reached the controller, and its removal then refused at
the mark's own name, which held nothing.
