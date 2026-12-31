# 2026-12-31. A reset of several owners sweeps each owner's directory behind its last lock and its looks at the kept files and the record files, so a reset refused there removes nothing of an owner

`reset_swept` of `crates/kestrike/src/host/provision.rs` takes each
owner's lock by a take that makes the lock's file and does not sweep
(`OwnerLock::acquire_below_ahead_of_sweep` of
`crates/kestrike/src/bind/lock.rs`). Behind the last of those locks it
reads the two kept files and looks at the supervisor's two record files,
and only then sweeps each owner's directory, in the owners' order
(`OwnerLock::sweep`, the sweep that every other acquisition runs behind
its checks). A reset that an owner's lock refuses, or that refuses at a
kept file or at a record file, has removed no entry of any owner's
directory, a staged file included, and returns no sweep's report. Its
line keeps its words: "nothing is removed".

Reason: the reset's promise is all or nothing over the owners of one
root. The one store holds every owner's shard, so the reset removes the
local records of each owner or of none, and its operator reads a refusal
as a root that stands as it stood. The take that the reset used swept
the staging names of each owner's directory as it took that owner's
lock, so a reset refused at a later owner's lock had removed a staged
file of an earlier owner and reported the removal ahead of the line that
said nothing was removed. The other form, a line and two texts that say
what a sweep may have removed, was not taken: it keeps the removal and
weakens the promise, and the first form costs no guarantee of the lock.
Every other acquisition sweeps as before, the provision's among them,
and a reset that goes on sweeps the same names and returns the same
reports ahead of its first removal.

Two limits stay, and the reset's text states both.

The root's directory is swept by the acquisition of the root's lock,
which the command makes ahead of the reset and which `init` and the
other lab words make the same way. A refused reset's line therefore
speaks of what the reset does behind that lock.

The refusals of `emptied_with` of `crates/kestrike/src/soak/store.rs`
ahead of its first removal stand behind the owners' sweeps: an entry of
the store directory or a local record that cannot be read, is no regular
file or is a kept file under another name, and the refusals of its plan.
That pass reads the store's entries and then each directory's local
records, and judges its plan of removals over both. Its read of a
directory's local records lists and pins the authority record's staging
entries, which the sweep removes where they are whole or empty, so the
read follows that directory's sweep: a sweep behind it would unlink an
entry that the read pinned, and the removal of that entry would then
fail. In those lines "nothing is removed" speaks of the entries a reset
removes and counts, the store directory's files and the local records.

The case, of `crates/kestrike/src/host/provision_tests.rs`: a staged
`mappings.tmp` in owner 0's directory, owner 1's lock held and the reset
asked once, then every lock free and a record file that is no regular
file; each refusal leaves the listing as it stood and reports no sweep,
and the reset that goes on sweeps the file.
