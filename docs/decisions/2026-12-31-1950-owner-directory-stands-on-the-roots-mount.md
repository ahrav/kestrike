# 2026-12-31. The directory at an owner's name stands on the root's mount: the shared opener refuses one of another mount

`owners_root::own_directory` of `crates/kestrike/src/bind/owners_root.rs`
opens `owner.<k>` through the root it is given and follows no link
there. It now compares the mount ID of the directory it opened with the
root's, by `HeldDirectory::mounts`, the read that already holds a
record's file to its directory's mount, which it hands a duplicate of
the opened directory's descriptor. Where the two differ, as for a
directory that is mounted at the name, it refuses with both mount IDs.
Where the duplicate cannot be made or either mount ID cannot be read, a
kernel that reports no mount ID among the causes, it refuses with that
error. The refusal stands ahead of the lock's file and of the lock's
request, so in the directory it refuses it makes and locks nothing.

A read that fails behind the open is no answer of the lookup. The
opener makes the comparison's read through `Opened::read`, so a
`NotFound` of that read, which `statx` can answer on a held descriptor,
is an `Other` error that names the read behind its open and no absent
name; a `WouldBlock` of that read is `Other` as well, and no held lock.
`recorded_owners` and `recorded_volumes` skip an owner whose name is
absent at the lookup and no other, and the reset's line for an owner's
lock says that the lock is held for the lock's own `WouldBlock` alone.

Every caller of the opener gets the refusal: `OwnerLock::acquire_below`,
through which the provision of a root of several owners and the start
of several owners take each owner's lock; the reset's take of each
owner's lock; `recorded_owners`, by which the start that lifts a root's
mark lists the owners below it; `recorded_volumes`, by which a restart
reads whether its drive's root shows its own layout alone, which opens
the root once and each owner's directory through it; and the words of
a provision that ended short on which owners' assignments stand. A
start that lifts a mark ends with the list's error, proves no device
quiet and leaves the mark and the files as they were. A restart whose
root does not read asks the store for the other layouts, as it does
for a root that shows another. An owner whose directory the opener
refuses reads as one whose assignment's name cannot be read.

This replaces, in the entry of 2026-12-29 in
[Decisions](../DECISIONS.md) that opens "The process of a drive's
owners and the start that lifts its mark open `owner.<k>` through the
held root and follow no link", the sentence "Limit: a directory mounted
over the name is no link and is opened." OWN-DIRECTORY's text in the
module states the rule with its new clause.

Reason: the root's rules read the directories below it as the root's
own tree. The process of a root's owners lays one mark of the boot in
the root and takes the lock of each `owner.<k>` behind it; a bind and a
release judge the records there; and a reset removes the local records
there. A directory that is mounted at an owner's name is another tree
under that name. A reset removed whatever local records stood in it,
its authority record, that record's staging entry, the retained
refusals and holds and the staged files that the lock's sweep takes,
and a start took its lock and read its record as the root's owner's.
The fault was found by reading; no run shows a loss.

The other choice, a sentence in the provision's text and in a guide
that a mount at an owner's name is the operator's to keep out, was not
taken. The comparison costs one duplicate of a descriptor and one read
of two mount IDs at an open that is made once for a lock, and one place
holds it for every caller, where a sentence would hold it for none.

Limits:

- The comparison is made once, at the open. A mount that is made at the
  name behind it covers the name for a later lookup by path and leaves
  the held descriptor on the root's own directory.
- It holds the owner's directory to the root's mount and looks no
  further: a file system mounted on a directory below `owner.<k>`, a
  file that is mounted at a name inside `owner.<k>`, the record's name
  among them, and a root that is itself a mount point are not looked
  at. The owner's lock reads its record through a pin of the name and
  compares no mount of that file.
- A refusal of one owner's directory says nothing of the directories of
  the owners ahead of it: a lock that a provision or a reset took there
  has swept that directory's staging names by then.
- A host whose owners' directories are file systems of their own,
  mounted at `owner.<k>`, is refused from this change on. The guides
  and runbooks under `docs/` describe no such layout.
- Not established: a whole provision, start or reset against a real
  mount at an owner's name. That takes the right to mount, which the
  cases do not ask for.

The cases. Of `crates/kestrike/src/bind/owners_root_tests.rs`:
`the_opener_of_an_owner_s_directory_refuses_a_directory_of_another_mount_than_the_root_s`
asks the opener for `proc` below the host's root, a mount point of its
own on the hosts that run the cases, and reads the refusal with the
kernel's own two mount IDs; it opens a directory of the root's mount;
and it reads the refusal of a directory whose mount ID the kernel does
not report.
`the_list_of_recorded_owners_names_a_read_that_fails_behind_an_owner_s_open`
fails the read of the root's mount behind the open of `owner.0`, which
holds a record, and reads a named error where a shorter list was, and
no `WouldBlock`. Of `crates/kestrike/src/host/provision_tests.rs`:
`a_reset_of_a_root_whose_owner_s_directory_stands_on_another_mount_removes_no_record`
asks a reset under a scripted answer of the two mounts at owner 1's
name, and reads the refusal's line and every record as it stood;
`a_reset_whose_read_of_an_owner_s_mount_would_block_does_not_say_that_the_lock_is_held`
reads the comparison's own words in the reset's line; and
`a_provision_refused_for_an_owner_s_directory_on_another_mount_counts_no_assignment_in_it`
reads that owner as one whose assignment's name cannot be read. Of
`crates/kestrike/src/host/ranges_tests.rs`:
`a_restart_asks_the_store_where_an_owner_s_directory_of_its_root_stands_on_another_mount`
reads the store's refusal of a drive that is live under another
layout. Of `crates/kestrike/src/storage/device/spdk/marked_start_tests.rs`:
`a_lift_whose_read_fails_behind_the_open_of_a_recorded_owner_asks_no_card_and_keeps_the_mark`
reads the list's error in the start's line, no card asked and the mark
as it stood.
