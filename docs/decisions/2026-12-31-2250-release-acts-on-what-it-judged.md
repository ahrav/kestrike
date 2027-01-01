# 2026-12-31. A release acts on the record, the directory and the function that it judged

A release of the bind tool judged a record, a state directory or a PCI
function and reached it again by a name for the act that followed. An act of
another party outside the owner lock in between made the release act on
something that nobody had judged. The owner lock holds off every binder, and
no maintenance act. Five of these places are closed here. None of them is
known to have been met.

**The record's removal** (`Mappings::discard_read` in
`crates/kestrike/src/bind/mappings.rs`). A release removes the file that its
locked read decoded. The kernel gives no unlink by identity, and a look at the
name followed by an unlink of it leaves a gap. So the record moves to
`mappings.removing.<number>` by a rename that replaces no entry, is compared
there with the file that was read, and is unlinked there. The number is the
inode number of the file that was read, taken from its held descriptor ahead
of the move. An entry that is another file goes back to `mappings`, and so does
the record where its unlink fails. The release then ends at its `mappings`
step at exit 1, and says nothing of the other one. Where the way back fails as
well, the line states both causes and where the entry stands.

- **What a crash leaves.** Between the move and the unlink the record stands
  at the removal's name alone. The release had ended with each device by
  then, so nothing waits for that record.
- **The next lock ends the removal.** The name tells whose the file is:
  nobody else gives a file the number of its own inode for a name. So each
  acquisition of the owner lock that sweeps the directory unlinks an entry
  whose own number is the one in its name (`Mappings::removals_ended`). It
  publishes nothing, restores nothing and does not touch `mappings`. The
  command then goes on as if that release had ended, so a fresh release
  behind a cut converges as before.
- **A file of another number refuses.** It was moved there in the place of
  the record that the release had judged, or the directory is a copy.
  Nothing shows that a release has judged it. The lock refuses (`RemovalRefusal`), whatever
  stands at `mappings`, ahead of the sweep of staging files, of the mark of
  the boot, of the record and of every driver, and moves nothing. A person
  judges the file and moves it out. The help of the tool and the bind
  runbook say how.
- **The inode number alone.** A device number can change at a boot, and the
  name has to be read behind one.
- **Peers.** Another owner's release and bind read `mappings` alone, as
  before. Where the entry is the release's own record its devices are free.
  Where it is a record that somebody put at `mappings` while the release
  ran, no other owner sees its claim.
- **Weighed and not taken:** one fixed name with a way back to `mappings` at
  the next lock, since a file there shows nothing of who put it there, and
  an idle directory with a saved file at that name would get it as its
  record; one fixed name over which each lock refuses, since a fresh release
  behind a cut would no longer converge; the displaced name of an exchanging
  write, `mappings.displaced`, which a reader of this directory already
  knows as another thing; and the staging name, since the sweep removes a
  whole record that stands there alone.

**The state directory** (`admit_state_dir` and `Binder::release_found`,
`release_expecting` and `release_identified` in
`crates/kestrike/src/bind/binder.rs`). The tool's admission returns the
directory that its walk judged, held open, and the release takes the owner lock
in that directory. A directory that takes the path in between is refused with
`Lock`: it gets no `bind.lock`, and none of its staging files is swept. The
lookups that let a release answer `nothing to release` with no lock taken
read the admitted directory as well. They look for a removal's name in its
listing too, and behind them the path still has to name that directory, or
the release refuses with `Lock`.

**A `mappings` on a mount of its own** is refused by a release, for its own
record and for another owner's, ahead of every driver write. A mount point
cannot be unlinked, so the release restored the drivers and then failed with
the record in place.

**The look at another owner's older record** (`carried` in
`Binder::released`). It asked whether the recorded volume's controller stands
at the recorded address by a serial and an address that two reads of a class
name gave. It now holds the serial that the look found to the record's, and
reads the serial once more on the function that it holds open there, as a
release with `--record` does.

**The open of a sysfs attribute** (`Host::attribute` in
`crates/kestrike/src/bind/host.rs`), a `driver_override` among them, takes a
regular file and waits for no pipe. The kernel's attributes are regular files,
so no sound read changes. The reads of the look for a controller took that form
with the change that gives a release its record's identity. This ends what was
left of the plain open that the entry of 2026-12-27 on `Host::attribute` in
[Decisions](../DECISIONS.md) keeps: the cases that changed their fixture through
a pipe at a `driver_override` change it by an act behind the read's open.

**A release goes on behind a restore that failed.** Where the restore of the
controller fails, the release still restores the ENI and keeps the record.
That stands. Reason: the host gets the network of the ENI back, and a further
release repeats both restores from the record that was kept. It answers the
first error, and where a step of the controller's restore failed with an error
of the host, the line names what stopped the ENI as well.

Limits. A release still writes `driver_override`, and the unbind and the bind
of a driver, by the PCI address, as the entry of 2026-12-31 on the release that
names an identity states. A bind opens its state directory again by the path
behind the admission, and the rollback of a bind removes its own record by the
name: neither is changed here. An entry that takes the
removal's name between the look there and the unlink is unlinked. No writer of
the tree uses that name but the removal, under the owner lock. A release that
is killed behind a move of somebody else's record leaves that record at the
name, and a person rules on it.

The measuring cell of the hardware tests runs the release in a directory of
its own, `cell-release`, and clears what a cut run left there by a list of
three names. The list lacks the removal's name: a file that holds the same
three names is an input that the standing seal of the kind `io2` pins. A
release of the cell that is killed between the move and the unlink leaves that
entry, and each later release of the cell refuses with
`release: the handoff directory: DirectoryNotEmpty` until a person removes it.
