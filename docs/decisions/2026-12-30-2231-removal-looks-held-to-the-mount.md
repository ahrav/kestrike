# 2026-12-30. Each look of a removal of the mark of the boot holds its entry to the state directory's mount

Each look of a removal holds the entry it reads to the directory's mount
(`removed` in `crates/kestrike/src/bind/boot_mark.rs`, by
`HeldDirectory::link_placed`): an entry on another mount, one whose
mount ID the kernel does not give and one whose mount does not read fail
the look by an error that names the entry. At the mark's name the
removal then ends with no rename. Behind its first look at its process's
name it unlinks nothing, renames what stands there back to the mark's
name with no entry replaced, syncs the directory and refuses by the
look's error, or by the error of a return or sync that fails. A lay
whose look found its entry on another mount makes no removal; its
cleanup behind every other refusal is a removal.

The entry of 2026-12-28 in [Decisions](../DECISIONS.md) that opens "An
owner's admission judges an entry of the mark of the boot only as the
held directory's own entry on the directory's mount" says "the removal's
later looks at a name are not held to it", and of its case "it is not
among the lane's cases that mount outside the hold". Neither holds now.

Reason: a lookup through the directory's descriptor crosses a file
mounted at the name in the descriptor's mount namespace, and the kernel
refuses the rename and the unlink of a mount point only in the calling
thread's own. So a removal in another mount namespace, with its own file
mounted over the name, passed both looks and unlinked the entry beneath.

Limits: a file mounted over the mark's name between the first look and
the rename, in the descriptor's namespace alone, goes aside with the
entry under it and comes back with it. The module's three cases that
mount run their bodies only where a host grants a user namespace.
