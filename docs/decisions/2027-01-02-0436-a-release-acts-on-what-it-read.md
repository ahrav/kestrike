# 2027-01-02. A release acts on the record, the directory and the function that it judged

A release of `kestrike-bind` reads its record once under the owner lock,
judges each recorded device and then acts. Each act is held to the thing that
was judged as far as the kernel's calls allow, and each paragraph below says
where that ends.

**The record.** `Mappings::discard_read` of
`crates/kestrike/src/bind/mappings.rs` removes the record by the file whose
bytes the locked read decoded. It looks at `mappings`, moves the entry to
`mappings.removing` with no entry replaced, looks at it there and unlinks it
there. `mappings.removing` is the removal's own name: the record writer
refuses it as a record's name, no sweep lists it, no write displaces an entry
to it, and a build that knows no such name neither makes nor reads an entry
there. Such a build takes a directory in the state of an ended removal for one
that holds no record. The release that left it there had ended its work on the
devices ahead of the move. Another file at `mappings` stays with its inode and its bytes, and the
release refuses at its `mappings` step. Reason: the kernel unlinks by a name
and takes no file, so a look at `mappings` and an unlink of it leave a gap,
and the owner lock holds off no maintenance act. The unlink at
`mappings.removing` takes a name as well. What the removal shows of it is the
count of links of the file that it holds: it reads the count behind its look
at `mappings.removing` and once more behind the unlink, and where the second
is not one less than the first it refuses with a text that says that an entry
was unlinked there and is not shown to be the file that was read. The release
then returns the `mappings` step and does not print `released`. The limit
that stays: a party that puts a file at `mappings.removing` between that look
and the unlink loses that file. Where it put the file there by a rename over
the entry, that rename took the read file's name, the count falls by one all
the same, and the release answers as for its own removal, with no word of the
other file.

`mappings.displaced` has no part in a removal. It is the name of the entry
that an exchanging record write displaced, and an older writer's file,
another party's file and kept evidence can stand there. No release moves an
entry to it, no recovery takes one from it, no read takes an entry there for
the directory's record, and an entry there holds no release up.

A process that ends between the move and the unlink leaves the record at
`mappings.removing`. The next acquisition of the directory's owner lock that
sweeps, a bind's, a release's or an owner's, moves it back to `mappings`
ahead of its sweep (`Mappings::returned_in`, called by the lock), so the
sweep's witness of a staged record and every look under that lock find the
record at its name. The move is made only where `mappings` links nothing and
the entry passes the judgment of the record's own read: a regular file on the
directory's mount that the directory's rule of trust admits and that decodes
as a record. An entry that fails it stays, and the acquisition refuses with a
text that names `mappings.removing`. A read that takes no such lock, as the
look at another owner's record, takes the entry at `mappings.removing` where
`mappings` links nothing, judges it by its own rule and names it by that name
in a refusal.

Where an entry stands at `mappings.removing` beside a record at `mappings`,
as where a build that knows no such name bound anew in a directory that an
ended removal left, the record at `mappings` is the directory's record:
nothing moves, the entry is read for no decision, and a bind, a read and an
acquisition go on as without it. A release needs that name free to remove its
record. It looks at it under its lock ahead of its first act on a device and
refuses at its `mappings` step with a text that names the entry, with no
device written to and neither entry moved. For an entry that comes later the
removal's own move refuses at the same step, behind what the release did to
the devices, with neither entry moved. Nobody removes the entry for the
operator.

A change of the record's file in place behind the read is removed with the
file. A bind that fails removes its own record by the name, as before: the
bind holds no descriptor of the file that it wrote, since
`Mappings::written_in` drops the one that the publication returns, and that
line would have to hand the file on for the cleanup to take this removal.

**The directory.** `admit_state_dir` returns the directory that its walk
ended at, held open, and `Binder::release_admitted` locks, sweeps and reads
that one. Behind the walk it looks the given path up whole, as it did before
this change: the kernel has to take the whole spelling and lead to a
directory, and to the one that the walk holds, before any file of the
directory is made or changed. A release that names no record answers
`nothing to release` for an admitted directory that holds no lock file, and
no record at `mappings` or at `mappings.removing`, only while the path still
leads there, and refuses as its lock would otherwise. The return type of `admit_state_dir` changed from
`io::Result<()>` to `io::Result<HeldDirectory>`, which a caller outside the
crate has to follow. An empty spelling of the state path names the working
directory on a release's road, as at the owner lock. A bind still opens its
state directory by the path behind its own check.

**The function.** A release through the shipped kernel (`SysfsKernel`) writes
`driver_override` through the function's held directory
(`Kernel::write_held`). The provided body of `Kernel::write_held` writes by
the address, as before, behind the release's own comparison: it stays for a
kernel that judges a write by its path, as the fixture's kernel and the three
guards of the hardware tests' cell do, so those stand as they are. Behind its
last write the release reads the device's driver and override by the address.
Where that read shows the recorded state, the release compares the address
with the held directory once more and refuses with `Changed` where they
differ. A closing read that fails or shows another state is the refusal of
the `restore` step, ahead of that comparison. This narrows one claim of the
entry of 2026-12-28 in `docs/DECISIONS.md` that opens "A release holds the
directory of each recorded function from ahead of its checks to its last
write": that a function which takes the address between a comparison and the
write behind it takes that write "of the override as of the `bind` and
`unbind` files". Through the shipped kernel the override's write no longer
goes by the address. The `unbind` and `bind` files of a driver take an
address and nothing else, so a function that takes the address between a
comparison and one of those two writes takes it, and the rule to attach and
detach nothing until the release has returned stands.

**Other owners.** The release's own record and each other owner's record that
it reads are entries of their directory's own mount. The look at other owners
passes over a listed directory that has the device and the inode of the
release's own, whatever mount view names it: the release reads that
directory's record once, as its own, and not again through the other view.

At another owner's record a release asks for a serial in one case, which the
help of `kestrike-bind` states under `OtherOwner`: a release of a record of the running boot and of
format 4 that meets another owner's record of an earlier boot at its
controller's address, where that controller stands on `nvme` under no
`vfio-pci` override and the release is not told that its volume is detached.
The serial is the releasing record's own, not the other owner's. In every
other case one of the four other grounds decides, and no serial is read there.
The release
holds the address only where the look over every controller finds one at the
recorded address under that serial and the function at that address states
it once more; the function is held open for that look alone. A release with
`--record` and the clear of a detached volume's record read a serial as
before.
