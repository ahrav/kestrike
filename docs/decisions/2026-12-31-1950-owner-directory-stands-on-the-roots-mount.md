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
request, so it makes and locks nothing.

Every caller of the opener gets the refusal: `OwnerLock::acquire_below`,
through which the provision of a root of several owners and the start
of several owners take each owner's lock; the reset's take of each
owner's lock; and `recorded_owners`, by which the start that lifts a
root's mark lists the owners below it.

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
  further: a file system mounted on a directory below `owner.<k>` and a
  root that is itself a mount point are not looked at.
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
not report. Of `crates/kestrike/src/host/provision_tests.rs`:
`a_reset_of_a_root_whose_owner_s_directory_stands_on_another_mount_removes_no_record`
asks a reset under a scripted answer of the two mounts at owner 1's
name, and reads the refusal's line and every record as it stood.
