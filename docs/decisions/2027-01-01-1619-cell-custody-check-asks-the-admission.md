# 2027-01-01. The measuring cell's custody check asks the admission's one judgment for the aside names, and the owner's proof lifts the mark at its own name alone

This adds to
[the decision of 2026-12-31 on the wipe and a mark at an aside name](2026-12-31-1258-gated-wipe-judges-aside-marks.md).
It supersedes one statement of `docs/DECISIONS.md`, for the cell alone.
The entry of 2026-12-27 on an owner's admission and the entries that a
removal set aside states as a limit that neither the measurement cell's
commands nor the performance contract's check looks for an entry at an
aside name. The cell's commands now look, as this decision states. The
performance contract's check still does not, and that entry stays as
written.

## What the check judges

The cell's commands check the custody mark ahead of a bind, a release and
a tenure, by `judged_mark` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/measure.rs`.
In the head form the check reads the entry at the mark's own name,
`cell-unstopped`. It refuses at once where that entry does not read,
where its bytes are neither the host's boot id as read nor a boot's id,
and where it holds another boot's id while the host's boot id is
malformed. An entry that equals the host's boot id byte for byte is a
mark of the running boot also where that id is malformed, and the check
does not refuse it at once. Behind that reading and every other of that
name, a mark of an earlier boot among them, it asks one function:
`bind::judged_marks` of `crates/kestrike/src/bind/boot_mark.rs`, the
judgment behind `OwnerLock::unmarked_boot`. The cell asks it in one
place, `judged` of `cell/binding/proof.rs`.

That function judges each entry at a name that a removal sets the mark
aside to, `cell-unstopped.<pid>.aside`, and then the entry at the mark's
own name. It turns down an entry that holds the running boot's id or no
boot's id, and one that does not read as a regular file on the
directory's own mount. It does not turn down a mark of an earlier boot.
The cell words the answer and names an entry at an aside name by its
path. The head form holds no rule for an entry at an aside name, and it
reads no name by the form of one: the listing is the admission's.

In the head form a mark of an earlier boot at an aside name passes the
check and stays until a `wipe` removes it. It can still refuse a
command: a removal of the mark by a process of the number in the entry's
name takes the mark to that name, and is refused beside the entry.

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

Reason: a directory that was not read shows no name free of a mark.
Before this change a path that did not resolve read as a directory with
no mark for every caller, the holders of the lock among them.

## The start form

`unmarked_boot` of `cell/binding_start.rs` stands where the head form
asks the admission. The crate of the start commit holds no admission, so
the start form judges no entry's bytes. It returns the answer of
`aside_unjudged` of `cell/measure.rs`, which lists the state directory
and refuses an entry at a name that a removal sets the mark aside to,
whatever boot the entry names and whatever it holds. The refusal names
the entry by its path and says four things, which are all that this form
knows: this build did not read the entry; the line is no clearance to
bind, in this or in another state directory, and no handback of a
device; a removal of the stop mark takes the entry's name; and the entry
stays where it is. The first two stand first: a record holds a bounded
part of a refusal's line, and behind a long path the end of the line is
what is cut. A directory that does not open or
does not list fails the check. A directory that lists and holds no such
name passes, a new and empty one among them: the check reads no
handback of a device, which is why the line names another state
directory.

The name is the custody mark's alone: `cell-unstopped.<pid>.aside` in
any ASCII case, for a process number above 0. The removal name of
another record, as `cell-open.<ordinal>.<pid>.aside`, refuses nothing.
The form stands once in the cell, in `aside_of` of `cell/state.rs`. The
cell's removals write it through `aside_name`, and the start form's
check reads it through `set_aside`. The admission reads the same form in
`crates/kestrike/src/bind/boot_mark.rs`, and a case of
`cell/binding/quiet_tests.rs` holds the two readers to one answer over a
table of names.

An entry at such a name so refuses each command of a start-form cell on
that directory, its release and its stop among them, for as long as the
name stands. The form does not read the boot, so a further reboot of the
host is no judgment of the entry: the same name is refused again by the
same line, and so is a retry behind a stop that ended with 1. Another
state directory lacks the entry and shows nothing
more: where the entry is a mark of this boot, the device may still write
into the host's memory, whatever directory the next command names. No
build releases a device that a start-form cell bound under that
directory while the entry stands: the start form refuses ahead of its
record, and the head form's release reads the mappings formats of
`crates/kestrike/src/bind/mappings.rs`, none of which the start commit's
crate writes. `docs/DECISIONS.md` states under "Device identity and
attach" that a bound host releases with the build that bound it, and its
entry of 2026-12-26 on recorded breaks turned down a later build's
release that trusts an earlier build's record. The one judgment of such
an entry in this tree is the admission's, which the head form asks
inside its own check, as "What the check judges" states, and its answer
for a mark of this boot is the reboot. No command of either form is a
look at the entry: a head-form command takes the owner lock and sweeps
staging files ahead of its read of the mark.

A refusal of the check marks the tenure that it refuses, in both forms,
and a measure whose tenure is so marked asks no release and states in
its record the note of an unproven stop and its reboot (`unstopped`).
That flag is one type for
every refusal of the check and stays: what it holds back is not given up
for a better word. Beside the start form's line the note says more than
that form knows, so there the line rules: a reboot does not end the
refusal, and the next start gives it again.

Reason: a removal that ends between its rename and its unlink leaves
the entry that it was removing at an aside name alone, a mark of this
boot among them, and a start form that read the
mark's own name alone started beside it. The start form cannot tell a
stale entry from a current one, since that rule is the admission's and a
second body of it would be a copy. So it refuses by the name, reads
nothing and says nothing of what the entry holds: its line calls the
entry neither stale nor a mark of this boot, and it names no way on.

Limit: `bash scripts/tool.sh start-form-overlays` is red for the row
`cell` at the commit this change starts from, so no build compiled the
one line that the start form holds. The look it returns is compiled and
run in the head tree's test build.

## Which mark the proof lifts, and when

The owner's read of the mark ahead of an environment is `proved` of
`cell/binding/proof.rs`. It makes the proof of a quiet controller, and
the proof's last step lifts the mark at its own name, only where both
reads of that name found a mark of the running boot there: the check's
own read, which comes first, and the admission's judgment, which turns
the mark down. The admission judges that name last, so it then
turned down no entry at an aside name. The check hands the admission's
judgment what its own read found. Where the two reads disagree, the read
refuses in words that say so, as no mark of the running boot, and makes
no proof, in either direction: the check read such a mark and the
admission turns nothing down, since the entry went or another took its
place between the two, or the check read none and the admission finds
one. Before the check asked the admission, the owner's read refused the
second of those without a proof, and it does so again. The start form
holds no admission and no proof, and there the check's own read of that
name decides.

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
Before this change the cell read the mark's own name and no other. With
a mark of the running boot at both kinds of name, the proof lifted the
mark at its own name and the environment started beside the aside entry,
and no read behind that start refused. That history did not happen where
the aside entry carried the starting process's own number: the proof's
last step takes the mark aside to that very name and replaces no entry,
so the removal was refused beside the entry, the mark stayed and no
environment started. With the aside entry alone, the
read made no proof and refused nothing, and the environment started
beside it. A check that looked at the aside names and still made the
proof on the mark's own name would keep the first history. One that made
the proof for a mark at an aside name would call the controller for a
removal that finds nothing at the mark's own name.
