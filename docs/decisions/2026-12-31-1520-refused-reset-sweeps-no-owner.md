# 2026-12-31. A reset of several owners sweeps each owner's directory behind its last lock and its looks at the kept files, the record files and the local records, so a reset refused there removes nothing of an owner

`reset_swept` of `crates/kestrike/src/host/provision.rs` takes each
owner's lock by a take that makes the lock's file and does not sweep
(`OwnerLock::acquire_below` of `crates/kestrike/src/bind/lock.rs`, which
sweeps where its caller says so). Behind the last of those locks it
reads the two kept files, looks at the supervisor's two record files and
looks at the local records of the root's directory and of each owner's
(`local_judged` of `crates/kestrike/src/soak/store.rs`), and only then
sweeps each owner's directory, in the owners' order (`OwnerLock::sweep`,
the sweep that an acquisition which sweeps runs behind its checks). A
reset that an owner's lock refuses, or that refuses at a kept file, at a
record file or at a local record, has removed no entry of any owner's
directory, a staged file included, and returns no sweep's report. Its
line keeps its words: "nothing is removed". Such a reset can leave a
lock file that one of its takes made.

Reason: a reset that is refused ahead of its first removal is to leave
every record of every owner as it stood. The one store holds every
owner's shard, and the reset's operator reads such a refusal as a root
whose records a later reset finds unchanged. The take that the reset
used swept the staging names of each owner's directory as it took that
owner's lock, so a reset refused at a later owner's lock had removed a
staged file of an earlier owner and reported the removal ahead of the
line that said nothing was removed. The other form, a line and two texts
that say what a sweep may have removed, was not taken: it keeps the
removal and weakens the promise, and the first form costs no guarantee
of the lock. Every other acquisition is as it was: those that swept
still sweep behind their checks, the provision's take of each owner's
lock among them, and those that neither make the lock's file nor sweep
(`acquire_unswept`, `acquire_below` without `make`) still do neither. A
reset that goes on sweeps the same names and returns the same reports
ahead of its first removal.

The reset looks at the local records twice. Its look ahead of the sweeps
reads and judges them as `emptied_with` of
`crates/kestrike/src/soak/store.rs` does ahead of its first removal, and
keeps no entry pinned: that read lists and pins the authority record's
staging entries as records to remove, and a sweep behind it unlinks
those that are whole or empty, so a removal planned over the first look
would fail at an entry that is gone. `emptied_with` therefore reads and
judges the same records again over what the sweeps left, and plans its
removals over that second look. The owners' locks are held for one more
read of the local records, and the order of the locks, the looks and the
removals is otherwise as it was. Only a change from outside between the
two looks, made under the held locks, lets the second look refuse what
the first took.

Each refusal of `emptied_with` ahead of its first removal is written to
what was done. It closes with the words that nothing is removed only
where no sweep of an owner's directory removed an entry. Where a sweep
removed a staged file it says that no record is removed behind the
sweeps of the owners' directories, which removed a staged file. That
holds for the second look at the local records and for the refusals at
the store directory and at the plan of removals (`unguarded`,
`reset_order`), which take the words as an argument. The refusal of an
entry of the store directory that is no regular file said nothing of a
removal; it closes with the same words, since an operator reads the
silence as nothing.

Three limits stay. The reset's text states each.

The root's directory is swept by the acquisition of the root's lock,
which the command makes ahead of the reset and which `init` and the
other lab words make the same way. A refused reset's line therefore
speaks of what the reset does behind that lock.

The store directory and the plan of removals are looked at behind the
owners' sweeps alone: an entry of the store directory that cannot be
read, is no regular file or is a kept file under another name, and the
refusals of the plan. There `emptied_with` has removed nothing, a sweep
may have removed a whole or empty staged file of an owner's mappings or
of its authority records, and the line says which. A look at the whole
plan ahead of the sweeps was not taken: it reads the store directory and
takes its lock a second time, for a refusal whose line is true either
way.

A reset that fails behind its first removal, by an unlink or a sync that
fails or by its process's end, can leave the records of some owners
removed and those of others standing. It rolls nothing back; its line
says what stands, and a further reset removes what is left.

The cases, of `crates/kestrike/src/host/provision_tests.rs`: a staged
`mappings.tmp` in owner 0's directory, owner 1's lock held and the reset
asked once, then every lock free and a record file that is no regular
file; each refusal leaves the listing as it stood and reports no sweep,
and the reset that goes on sweeps the file. A second case resets a root
whose owners no lock has taken: the reset makes each lock file and
reports each directory's own sweep. A third plants a link under the
authority record's name in owner 1's directory: the reset is refused
with the listing as it stood and no sweep. A fourth replaces an entry by
a link ahead of the first sweep, through a seam of the test build: that
record, between the reset's two looks, and then an entry of the store
directory; it reads the line of each form for both.
