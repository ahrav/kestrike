# 2026-12-31. A reset of several owners sweeps each owner's directory behind its last lock and its looks at the kept files and the record files, so a reset refused there removes nothing of an owner

`reset_swept` of `crates/kestrike/src/host/provision.rs` takes each
owner's lock by a take that makes the lock's file and does not sweep
(`OwnerLock::acquire_below_ahead_of_sweep` of
`crates/kestrike/src/bind/lock.rs`). Behind the last of those locks it
reads the two kept files and looks at the supervisor's two record files,
and only then sweeps each owner's directory, in the owners' order
(`OwnerLock::sweep`, the sweep that an acquisition which sweeps runs
behind its checks). A reset that an owner's lock refuses, or that
refuses at a kept file or at a record file, has removed no entry of any
owner's directory, a staged file included, and returns no sweep's
report. Its line keeps its words: "nothing is removed". Such a reset can
leave a lock file that one of its takes made.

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

Three limits stay. The reset's text states the first two, and the text
of `emptied_with` the third.

The root's directory is swept by the acquisition of the root's lock,
which the command makes ahead of the reset and which `init` and the
other lab words make the same way. A refused reset's line therefore
speaks of what the reset does behind that lock.

The refusals of `emptied_with` of `crates/kestrike/src/soak/store.rs`
ahead of its first removal stand behind the owners' sweeps: an entry of
the store directory or a local record that cannot be read, is no regular
file or is a kept file under another name, and the refusals of its plan.
There `emptied_with` has removed nothing, and a sweep may have removed a
whole or empty staged file of an owner's mappings or of its authority
records, the authority record's staging entry among them. The order
cannot turn: that pass reads the store's entries and then each
directory's local records, and judges its plan of removals over both.
Its read of a directory's local records lists and pins the authority
record's staging entries, so the read follows that directory's sweep: a
sweep behind it would unlink an entry that the read pinned, and the
removal of that entry would then fail.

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
reports each directory's own sweep.
