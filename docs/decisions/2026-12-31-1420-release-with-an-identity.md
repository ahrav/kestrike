# 2026-12-31. A release can name the identity of the record it was licensed for, and then touches no device of another record

`kestrike-bind --release` takes
`--record nvme.volume=<id>,nvme.bdf=<address>,eni.id=<id>`, by the record's
own keys (`RecordIdentity` in `crates/kestrike/src/bind/record_identity.rs`,
`Binder::release_identified` in `crates/kestrike/src/bind/binder.rs`,
`released_line` in `crates/kestrike/src/bin/kestrike-bind.rs`). A record of a
controller alone is named by the first two, and one of an ENI alone by the
last. The option stands beside no `--volume` and no `--detached`: a detached
volume keeps its own form. A release without `--record` keeps each behavior
it had, over a record of either format.

**The record.** The release compares the identity with the record's own, and
exactly both ways: a record that holds a device which the identity leaves
out is another record, and so is one that lacks a device which it names. The
comparison stands under the owner lock, behind the checks of the record's
instance and boot and ahead of every device lock. The refusal,
`OtherIdentity`, takes no device lock, writes no driver file and no record,
and leaves the record's bytes. The owner lock's sweep of staging files stands
ahead of it, as it stands ahead of every release. Reason: an operator reads a
record, decides, and starts the release later, and the record can change in
between.

The comparison is of the three keys and of nothing else. A later bind of the
same devices leaves a record of the same identity, so a release that is meant
to clear the record of an earlier boot can meet one of this boot, and then
restores that record's devices. The help says what an operator does who means
the earlier record: he reads the record's `boot` once more directly ahead of
the release, and starts no bind between the two.

**The device.** Over a record of the running boot, such a release also holds
each device that it is to restore to the recorded identity, behind every
other refusal ahead of the restore and ahead of the first driver write. The
driver that the device sits on tells whether its identity can be read, and
not the presence of an entry under `class/nvme` or `class/net`:

- A controller on `nvme` shows a serial. The look that finds a controller by
  its serial has to find the recorded volume's at the recorded address, and
  the serial is then read once more on the PCI function that the release
  holds open and restores. Everything else refuses with `Unidentified`:
  another address, no such controller, two of them, a listing that cannot be
  read, and a serial that is not the record's. Reason for the second read:
  the look goes by a class name, and a controller can leave and another take
  its name between two reads.
- An ENI on `ena` shows a MAC. Every release holds it to the recorded one
  there already, and refuses with `Network`.
- On `vfio-pci` and on no driver a device shows neither. The mark that a
  record of format 5 states stands for the identity, and every release
  compares it. It names the function on whatever driver, so it still names
  the device where a driver takes it between this look and the restore. A
  record of format 4 states no mark, so a release with an
  identity refuses there with `Unidentified` and writes nothing. Reason: it
  cannot tell whose device it would move, and its caller asked for a release
  that can. A release without `--record` restores such a device by its
  address, its PCI IDs and its driver, as before.

**An address that a release passes over** is asked nothing: one whose
function left the host, and one at which a function shows another mark than
a record of format 5 states. The release writes nothing there and removes
the record, as every release does. Reason: a refusal would keep the record of
a device that is gone, and a skip touches no device.

**The clear of a record of an earlier boot** compares the record alone and
asks no device for a live identity. Reason: it writes no driver, no override
and no network state.

Weighed and not taken: one option for each part, since an operator copies
one line of the record's own keys with less room for a part left out; the
SHA-256 of the record, since nobody sees from a digest which volume a release
acts on; one tool that compares the record and releases it under one hold of
the owner lock, since that puts the operator's comparison into code that no
runbook describes; and a refusal of every record of format 4, since a device
of it that stands on its kernel driver shows its identity.
