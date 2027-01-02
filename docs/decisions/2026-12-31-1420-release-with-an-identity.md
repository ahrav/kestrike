# 2026-12-31. A release can name the identity of the record it was licensed for, and then refuses every other record

`kestrike-bind --release` takes
`--record nvme.volume=<id>,nvme.bdf=<address>,eni.id=<id>`, by the record's
own keys (`RecordIdentity` in `crates/kestrike/src/bind/record_identity.rs`,
`Binder::release_identified` in `crates/kestrike/src/bind/binder.rs`,
`released_line` in `crates/kestrike/src/bin/kestrike-bind.rs`). A record of a
controller alone is named by the first two, and one of an ENI alone by the
last. The option stands beside no `--volume` and no `--detached`: a detached
volume keeps its own form, since no PCI function is left there whose identity
could be shown. That form compares the volume alone and no ENI, so it is
another release with an approval of its own. No remedy of the tool offers it
behind a release that names an identity, and none tells its caller to drop
the identity.

A release without `--record` keeps each behavior it had, over a record of
either format, but for one record: one that gives the controller and the ENI
one PCI address. Every reader that binds, starts, releases or writes refuses
it now. The stop of the hardware tests' cell, which only reads the record,
still takes it. The look that finds a controller by its serial, which every
bind and other checks share with this release, now opens each attribute that it
reads as a regular file and reads it up to a bound. For the kernel's attribute
files nothing changes by that, and every caller of the look refuses another
kind of file now. This ends, for `serial` and `model`, the plain open that the
entry of 2026-12-27 on `Host::attribute` in [Decisions](../DECISIONS.md) keeps.
The cases that changed their fixture through a pipe at `serial` change it by an
act between the open and the read.

One of them moved: `behind_its_own_bind_the_guard_refuses_a_show_at_the_window_s_end_and_a_link_lost_inside_a_read`
stands now in `cell/binding/kinds_tests.rs` of the hardware tests, at
`cell::binding::kinds::tests`. This takes the place of the path that the two
entries of 2026-12-27 in [Decisions](../DECISIONS.md) give for it. The cell's
start form does not compile that file, so its own copy of the guard, in
`cell/binding_start.rs`, has no case now for three scenes: the window's end
behind a first read that misses, the time of the confirming read, and a driver
link lost inside a read.

This narrows the entry of 2026-12-27 in [Decisions](../DECISIONS.md) on the
release that names a volume. What that entry says of a release with no
`--volume` holds for one with neither `--volume` nor `--record`: it takes
whatever record its directory holds, it ends at 0 where the directory holds
none, and over a record of another format its remedy can name another build's
release. A release with `--record` refuses in the first two cases, and in the
third its remedy names no build.

**The record.** The release compares the identity with the record's own, letter
for letter and exactly both ways: a record that holds a device which the identity leaves
out is another record, and so is one that lacks a device which it names. A
volume in its bare form and one in its `vol-` form are two texts, and name two
records. The
comparison stands under the owner lock, behind the checks of the record's
instance, boot, manifest and original drivers and ahead of every device lock. The refusal,
`OtherIdentity`, takes no device lock, writes no driver file and no record,
and leaves the record's bytes. The owner lock's sweep of staging files stands
ahead of it, as it does in every release that takes that lock, and a release
with `--record` always takes it. Reason: an operator reads a
record, decides, and starts the release later, and the record can change in
between.

The comparison is of the three keys and of nothing else. The option names no
boot: in which boot the record was written is not shown by it, and the
operator reads that from the record before he approves the release. A later
bind of the same devices at the same addresses leaves a record of the same
identity, so a release that is meant to clear the record of an earlier boot
can meet one of this boot, and then restores that record's devices. So the
help asks what the clear of an earlier boot's record asks already: every other
bind, release and client start stays off the directory from the read until the
release has returned. The serial is not compared either. It follows from the
volume's ID, but for a disk whose serial its operator states: there the volume
is a name that the operator chose, and two such disks bound under one name at
one address have one identity. The ENI's ID is compared, and nothing holds it
to the MAC that the record states beside it, since that takes a question to
the instance's metadata ahead of a release that works without it.

**The device.** Over a record of the running boot, such a release also holds
each device that it is to restore to the recorded identity, ahead of the first
driver write. A volume whose serial follows from its ID has to stand in the
record with that serial, on every driver. The driver that the device sits on
tells whether more can be read, and not the presence of an entry under
`class/nvme` or `class/net`:

- A controller on `nvme` shows a serial. The look that finds a controller by
  its serial has to find the recorded volume's at the recorded address, and
  the serial is then read once more on the PCI function that the release
  holds open. Everything else refuses with `Unidentified`: another address,
  no such controller, two of them, a listing that cannot be read, a serial
  that is not the record's, and no serial of a controller on that function.
  Reason for the second read:
  the look goes by a class name, and a controller can leave and another take
  its name between two reads.
- An ENI on `ena` shows a MAC. Every release holds it to the recorded one
  there already, and refuses with `Network`.
- On `vfio-pci` and on no driver a device shows neither. The mark that a
  record of format 5 states stands for the identity, and every release
  compares it. It names the function on whatever driver, so it still names
  the device where a driver takes it between this look and the restore. A
  record of format 4 states no mark, so a release with an
  identity refuses there with `Unidentified` and writes no driver file, no
  network state and no record. Reason: it
  cannot tell whose device it would move, and its caller asked for a release
  that can. A release without `--record` restores such a device by its
  address, its PCI IDs and its driver, as before.

The refusals with `Unidentified` stand behind every other one ahead of the
restore. The MAC of an ENI on `ena` and the mark of a record of format 5 are
compared earlier, by every release.

**The limit.** The restore writes a device's driver files by its PCI address,
and the kernel looks the address up at each write. The release compares the
address with the function that it holds ahead of each write, so a function
that took the address ahead of a comparison takes no write behind it. One that
takes it between a comparison and its write takes that write. Neither the held
directory nor a VFIO guard reserves the address, so nothing is attached and
nothing detached on the host until the release has returned.

**An address that a release passes over** is asked nothing: one whose
function left the host, and one at which a function shows another mark than
a record of format 5 states. The release writes nothing there, and where no
other device refuses it, it removes the record, as every release does. Reason: a refusal would keep the record of
a device that is gone, and a skip touches no device.

**The clear of a record of an earlier boot** compares the record alone and
asks no device for a live identity. Reason: it writes no driver, no override
and no network state.

**The runbooks keep their forms.** Those that release a binding, steps 3 and 4
of `RB-bind-volume`, step 9 of `RB-wave` and step 7 of `RB-retirement`, name no
`--record`. The option is a further check. It replaces no hold and no vouching
that a step asks for.

Weighed and not taken: one option for each part, since an operator copies
one line of the record's own keys with less room for a part left out; the
SHA-256 of the record, since nobody sees from a digest which volume a release
acts on; one tool that compares the record and releases it under one hold of
the owner lock, since that puts the operator's comparison into code that no
runbook describes; and a refusal of every record of format 4, since a device
of it that stands on its kernel driver shows its identity.
