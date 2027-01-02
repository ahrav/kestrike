# 2027-01-02. A release acts on the record, the directory and the function that it judged

A release of `kestrike-bind` reads its record once under the owner lock,
judges each recorded device and then acts. Each act reaches the thing that was
judged, and not what its name leads to by then.

**The record.** `Mappings::discard_read` of
`crates/kestrike/src/bind/mappings.rs` removes the file whose bytes the locked
read decoded. It moves the entry from `mappings` to `mappings.displaced`, the
name that the record writer reserves for an entry it displaces, with no entry
replaced, compares it there with the read's own descriptor and unlinks it
there. Another file goes back to `mappings`, and the release refuses at its
`mappings` step with its devices restored. Reason: the kernel unlinks by name
alone, so a look at the name and an unlink of it leave a gap, and the owner
lock holds off no maintenance act. A process that ends between the move and
the unlink leaves the record at `mappings.displaced`, and the next bind or
release of the directory moves it back ahead of its first look at the record
(`Mappings::returned_in`), so neither takes the directory for one that holds
no record. What it leaves: where an entry stands at each of the two names,
neither moves, and a release refuses at its `mappings` step with both kept. A
change of the file in place behind the read is removed with the file. A bind
that fails removes its own record by the name, as before.

**The directory.** `admit_state_dir` returns the directory that its walk ended
at, and `Binder::release_admitted` locks, sweeps and reads that one. A bind
still opens its state directory by the path behind its own check.

**The function.** A release writes `driver_override` through the function's
held directory (`Kernel::write_held`) and compares the address with that
directory once more behind its closing read. A kernel that judges a write by
its path, as the three guards of the hardware tests' cell do, takes the
provided body, which writes by the address as before, so those guards stand as
they are. This takes the place of the last two sentences of the entry of
2026-12-28 for the shipped kernel alone. The `unbind` and `bind` files of a
driver take an address and nothing else, so a function that takes the address
between a comparison and one of those writes takes it, and the rule to attach
and detach nothing stands.

**Other owners.** The release's own record and another owner's are read as
entries of their directory's own mount, and another owner's older record at an
address is passed over only where the function at that address itself states
the recorded serial. A look that moves nothing, as the one at another owner's
records, takes an entry at `mappings.displaced` beside no entry at `mappings`
as that owner's record.
