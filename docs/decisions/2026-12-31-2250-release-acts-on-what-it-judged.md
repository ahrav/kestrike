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
`mappings.removing` by a rename that replaces no entry, is compared there with
the file that was read, and is unlinked there. An entry that is another file
goes back to `mappings`, and so does the record where its unlink fails. The
release then ends at its `mappings` step at exit 1: it restored the devices of
the record that it read, and says nothing of the other one.

- **What a crash leaves.** Between the move and the unlink the record stands
  at `mappings.removing` alone. Each acquisition of the owner lock that may
  write the directory puts it back ahead of its sweep of staging files
  (`Mappings::returned_in`). So that crash reads as one ahead of the removal
  did: a bind refuses with `AlreadyBound`, and a release restores once more
  and removes the record.
- **Two other records.** Where the move took another file and a third one
  stands at `mappings` ahead of the way back, the rename refuses, since it
  replaces no entry. The third file stays at `mappings` and the moved one at
  `mappings.removing`. The release's line names `mappings.removing`, and why
  the removal failed.
- **Both names taken.** Where another record took `mappings` behind such a
  crash, the lock moves neither, and each release ends at its `mappings` step
  with both kept. A person rules on it: the tool cannot tell which of the two
  the devices belong to.
- **Weighed and not taken:** the displaced name of an exchanging write,
  `mappings.displaced`, since an entry there waits for a person behind every
  crash; a name with the process number, as the mark of the boot has it, since
  nothing would put the record back; and the staging name, since the sweep
  removes a whole record that stands there alone.

**The state directory** (`admit_state_dir` and `Binder::release_found`,
`release_expecting` and `release_identified` in
`crates/kestrike/src/bind/binder.rs`). The tool's admission returns the
directory that its walk judged, held open, and the release takes the owner lock
in that directory. A directory that takes the path in between is refused with
`Lock`: it gets no `bind.lock`, and none of its staging files is swept. The
two lookups that let a release answer `nothing to release` with no lock taken
read the admitted directory as well.

**A `mappings` on a mount of its own** is refused by a release, for its own
record and for another owner's, ahead of every driver write. A mount point
cannot be unlinked, so the release restored the drivers and then failed with
the record in place.

**The look at another owner's older record** (`carried` in
`Binder::released`). It asked whether the recorded volume's controller stands
at the recorded address by a serial and an address that two reads of a class
name gave. It now reads the serial once more on the function that it holds
open there, as a release with `--record` does.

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
name: neither is changed here. An entry that takes the name
`mappings.removing` between the look there and the unlink is unlinked. No
writer of the tree uses that name but the removal, under the owner lock.

The measuring cell of the hardware tests runs the release in a directory of
its own, `cell-release`, and clears what a cut run left there by a list of
three names. The list lacks `mappings.removing`: a file that holds the same
three names is an input that the standing seal of the kind `io2` pins. A
release of the cell that is killed between the move and the unlink leaves that
entry, and each later release of the cell refuses with
`release: the handoff directory: DirectoryNotEmpty` until a person removes it.
