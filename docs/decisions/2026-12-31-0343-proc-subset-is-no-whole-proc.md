# 2026-12-31. A `proc` whose record names `subset=` is no whole `proc`

The binder's reader of the mount table, `records` of
`crates/kestrike/src/bind/identity.rs`, keeps the superblock options of
each record, the record's last field. `Mount::whole` answers no for a
`proc` record whose superblock options name `subset=`, at any place among
them. The per-mount options, the record's sixth field, decide nothing of
it, and neither do the same words on a record of another type.

Reason: the root of a `proc` mounted with `subset=pid` holds the task
directories and the links `self` and `thread-self` and no other entry:
`sys` and `meminfo` are absent there. Its record has
the type `proc` and the root `/`, and `Mount::whole` judged a mount by
those two alone. `Host::shown` therefore passed an entry that is absent
under the option, the read ended `NotFound`, and the caller took that for the
kernel's own absence: `Host::soft_offline` of `bind/host.rs` read both of
its switches as absent and answered that soft offline is off.

What a caller sees: each reader of a whole `proc` turns such a mount
down. These are the mount on top at the base in the cover rule, the place
of the rule's second judgment, the parent of the admitted bind of
`/proc/sys` on itself, and `Host::whole`. Under such a mount `Host::shown`
ends with an error of kind `Other` for every entry below `proc`, one the
mount shows as one it lacks, so a read through it gives no answer. `Host::soft_offline`
ends with that error where it answered `Some(false)`, and
`Host::contiguous_memory` ends with it where it ended `NotFound`. Where a
plain `proc` is remounted with the option under a standing bind of
`/proc/sys` on itself, the boot ID still reads from a shell, and
`Host::shown_instance_and_boot` of `bind/host.rs` gives no pair: a start
of `kestrike-client`, of an owner and of `kestrike-soak` is refused there.
A process that links the hosted client sees
`StartError::Config(ConfigError::Mappings(..))`, with the mappings' path
and the words of `unheld` of `native/hosted/runtime.rs`, and a caller of
the C library sees the number `KESTRIKE_START_CONFIG_MAPPINGS`; the cause
inside is the dataplane's `Inventory("host")` (`current` of
`native/dataplane.rs`). On a host with no guest IOMMU,
`Host::contiguous_memory` and `Host::soft_offline` end with kind `Other`
there as well, and a start is refused for a setting that gives no reading
where the DMA check is the one that decides. Under a policy that allows
such a host, `kestrike-soak` samples both readings ahead of its look at
the mark of the boot and judges neither there (`unmarked` of
`soak/marked.rs`); where no mark stands in its state directory, it then
ends at `instance and boot` (`current` of `soak/bound.rs`). A plain
`proc`, a read-only one and the admitted bind on a plain parent read as
before, and so do `sysfs`, `debugfs` and `configfs`, which print no option
that hides an entry. An operator gives the process a `proc` mounted
without the option; under systemd that is a unit without `ProcSubset=pid`.

This narrows the entry of 2026-12-17 under "Device identity and attach" in
[Decisions](../DECISIONS.md) that opens "The binder's covering rule admits
one layout below a base": the whole `proc` mount that the entry names is
one whose superblock options name no `subset=`.

The cases are the four of `crates/kestrike/src/bind/proc_subset_tests.rs`.
Over a `Mount::whole` that reads the type and the root alone each of them
fails, one run on an aarch64 host: an entry below `proc` is shown under a
record ending `rw,subset=pid`, `Host::whole` names that mount, the second
judgment reads the uptime from its place, and `Host::soft_offline`
answers `Some(false)` over a `proc` with no `sys`.

Evidence: the records of the cases follow the kernel's source,
`proc_show_options` of `fs/proc/inode.c` and `show_mountinfo` of
`fs/proc_namespace.c`, read at v5.8 and at v6.12, and one run on one
kernel (6.1, x86-64), in a mount namespace of its own, printed them:
`rw,subset=pid` for a mount with `subset=pid` and for one with
`hidepid=off,subset=pid`, `rw,hidepid=invisible,subset=pid`, and
`rw,gid=5,hidepid=invisible,subset=pid`. In that run the mount showed
`self` and `thread-self` beside the task directories and hid `sys`,
`meminfo`, `uptime`, `swaps`, `filesystems` and `kallsyms`, and the
calling thread's mount table read through it whole.

That kernel also took a remount of a plain `proc` with `subset=pid`. The
mount's record and the record of a bind of its `sys` directory on itself
then both named the option, and the bind went on showing the entries
below `sys`. So a `proc` can become such a mount under a running binder.
Each read judges by the table it reads, and the rule refuses that pair
with every other entry below the mount.

Limits: one run on one kernel stands behind the records, and no mount
table of a host that runs the binder under such a `proc` has been read.
`hidepid=` is not judged by this rule: the in-use check asks for
`CAP_SYS_PTRACE` in the initial user namespace, and a task that a
security module denies that reader stays hidden under
`hidepid=invisible` and `hidepid=ptraceable`.
