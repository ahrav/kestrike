# 2026-12-31. The window between a removal's look and its unlink stays a limit of the mark of the boot

A removal of the mark of the boot renames the mark's entry to a name of
its own process, looks at that name and unlinks it by name (`removed` in
`crates/kestrike/src/bind/boot_mark.rs`, and the cell's `unlinked_by` in
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/state.rs`).
The unlink takes what the name links at the call. That stays a limit of
the design, in four forms. An entry that replaces the process's name
behind the look is unlinked. A file with a second name hides the loss of
the process's name inside the look, which reads the file's link count
over all its names. An entry moved away ahead of the look and back ahead
of the return is returned, and the removal refuses as displaced over its
own file. A lay's look reads the same count, and answers that its mark
stands where the mark's name was unlinked or replaced behind its pin.
No product code changes. This adds a limit to the entry of 2026-12-10 in
[Decisions](../DECISIONS.md) that opens "The cell's custody mark is
installed by a link of a file with no name", which states the removal's
check and its unlink. It replaces no decision.

Reason, in three parts. No writer of the tree reaches the window: a read
of every writer of the mark's names found that each program holds the
owner lock at its write, renames to a name of its own process alone and
replaces no entry, and that no call gives the mark's file a second name
or changes its bytes in place. No road closes it against a writer that
keeps no rule: the kernel gives no unlink by identity, so each further
look leaves a window behind it. And a writer that keeps no rule needs
the right to write the state directory, with which it can unlink the
mark where it stands; the window gives it nothing more.

Rejected: holding every writer of the mark's names to the owner lock by
its type, which changes no step of a removal, since each program holds
the lock already; and a removal that moves its file into a directory of
its own and unlinks it there, which makes that place the removal's by a
rule of the writers, as its name is today, and puts a directory where
each operator text names a file.

Limits: the read is of this tree at one commit. A person, a deployment
or a foreign program that puts an entry at a removing process's name
inside the window loses that entry.
