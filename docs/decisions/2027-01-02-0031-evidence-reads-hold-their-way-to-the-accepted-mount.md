# 2027-01-02. An evidence read of the bind holds every object on its way to the mount that the cover check accepted

`Host::held` in `crates/kestrike/src/bind/identity.rs` takes an entry's way
first (`Host::way` in `crates/kestrike/src/bind/held_way.rs`): a descriptor of
the base as the host spells it, and one of each object that the lookup passes
below the base, each opened `O_PATH | O_NOFOLLOW` in the held directory above
it. It then reads the calling thread's mount table and judges the entry by
name as `Host::shown` does. The cover check hands out what it accepted
(`Accepted`): the directory it walked the entry from, the whole mount that the
base stands on, and the mount that answers for the entry, which is that mount
or, under the admitted layout, the bind of the `proc` instance's `sys`
directory on itself. `held` hands out the entry's descriptor only where two
rules pass, on that one table and that one held walk:

- the held base is that directory on that whole mount, and every object held
  below the base stands on the answering mount, by the mount IDs that the
  kernel reports for the descriptors;
- the table lists the mount of the object that the walk ended at for the
  entry's base (`Host::stands`, `Mounts::lists`): a record that path lookup
  reaches, of the base's kind, that carries that mount's ID, with its decoded
  mount point at or above the place the walk ended at, taken from the base's
  canonical name.

The caller reads through that descriptor and opens the entry by name no second
time.

The invariant: a read that the binder takes as evidence comes from the object
on the mount that the cover rule accepted, held from ahead of the verdict to
the read.

What follows from it:

- **A link is the kernel's own where the link itself stands on the accepted
  mount.** The walk reads a link through the link's descriptor and walks its
  text from the held directory the link stands in. A function's link in
  `bus/pci/devices`, a device's in `class/net` and a group's `iommu_group` are
  objects of the `sysfs` mount and are followed. A link that another mount
  supplies stands on that mount, as the directory it is looked up in does, so
  the entry is refused wherever the link's text leads.
- **The walk never leaves its base.** A `..` that would step above the base
  and every absolute text are refused with an error of another kind than
  `NotFound`. The kernel writes no absolute text into a link of `sysfs`, and a
  link of `proc` with one leads to a held place and not along its text. Below
  `proc` a task's `root`, `cwd` and `exe` are refused where the walk meets
  them, and the base is opened with `RESOLVE_NO_MAGICLINKS`, so a base spelled
  through a process's `root` link or through a descriptor's path is not
  followed.
- **A base whose mount the table prints under another spelling is turned
  down.** The cover rule shows such an entry by the mount's ID, and its held
  objects stand on the mount that answers. The second rule compares
  spellings and finds no record above the entry, so the held road refuses a
  healthy entry there, as it did before this rule.
- **An absent name reads `NotFound`** only where a name of the entry's own path
  is absent from the held directory above it and that directory, with every
  object held down to it, passes both rules. A link whose text ends at no
  object stays an error of another kind.
- **The boot ID, the kernel's release and the IPv6 switch for new devices,**
  the three reads that rest on the admitted layout, are held ahead of the
  table's read. The release of `Host::check_wc_kernel`
  (`crates/kestrike/src/bind/wc.rs`) and the switch of the capture
  (`crates/kestrike/src/bind/eni.rs`) leave `Host::kernel_text` for
  `Host::shown_text`, and the ring reading's choice of version (`Kernel::read`
  in `crates/kestrike/src/bind/rings.rs`) takes the release by the same read,
  where it read the name with no judgment. The unused check reads it once for
  its two ring readings. A release that a mount covers reads there as an
  unreadable one does.
- **`Host::shown`, `Host::kernel` and `Host::kernel_text` are verdicts on the
  table as read,** on a path alone, and their documentation says so. The
  readers that still go by them open the path by name behind the verdict.

`binder::pinned` is gone with its one use: the held walk takes the descriptor
in its place.

This replaces nothing of [the decision record](../DECISIONS.md). The entry of
2026-12-28 that opens "Eight of the bind's reads of a kernel entry hold the
object they read to the mount table" stands, and on 2027-01-02 the first rule
above is added beside its comparison. Three of its sentences read beside this
file as follows.

- "requires the table to list the descriptor's mount for the entry's base":
  stands whole, as the second rule above. By itself it compared the resolved
  path with the entry nowhere: a mount that stood over the entry's directory
  while the descriptor was taken, held the entry's name as a link into the
  base's own mount and was gone when the table was read gave another file's
  text as the entry's. The first rule refuses that read, and an entry reads
  where both rules pass.
- "Every other read of the bind that judges a path by the table and then opens
  it by name stands as it was, `Host::kernel_text` ... among them": not kept
  for two reads, the kernel's release in `wc.rs` and the IPv6 switch in
  `eni.rs`, which are now held ahead of the table's read. The others stand as
  they were.
- "a fixture's host passes the comparison of the descriptor's mount unread":
  not kept for a fixture whose case states the mount of a held object. Such a
  host runs the walk, the judgment and both rules on the stated mount. The
  statement is made in test code alone; an object that a case states nothing
  for passes both rules unread, since a fixture makes no mount. The cases of
  `crates/kestrike/src/bind/held_tie_tests.rs` state them.

Reason: the held read exists so that a mount placed in the tool's own mount
namespace cannot change what the binder reads as the kernel's. The actor it is
written against holds the right to mount there. The comparison of a resolved
path alone left that actor a file of its choice among those of `sysfs` as the
instance ID, and the read by name left it the release and the IPv6 switch
between the verdict and the open.

Limits:

- Two answers are a test host's alone and are compiled for tests alone, as
  the fixture's planted table is: the mount of a held object by the case's
  statement, and a fixture's absolute link text taken as the names behind the
  base, since a fixture writes its links with the absolute paths of their
  targets. The product turns down every absolute text.
- A host whose table prints a base's mount under another spelling than the
  base's canonical name reads no held entry. The layout is derived, as one
  under a directory that folds case above a base, and no run on such a file
  system has shown what the kernel prints there.
- Under the admitted layout the answering mount is the bind, so an entry
  whose way passes an object of the whole `proc` ahead of `proc/sys`, as a
  link beside `sys` whose text leads into it does, is refused on the held
  road, where the table's judgment alone shows it. No caller passes one.
- The readers that judge a name by `Host::kernel_text` and open it again by
  name stand as they were: the uevent counter, a device's `address`,
  `addr_assign_type`, `flags` and `mtu`, and the device and route tables below
  `proc/thread-self/net`, all in `crates/kestrike/src/bind/eni.rs`. Each is one
  side of a pair whose other side is a listing or a second read by name, so
  moving one alone closes no window.
- The cases run on a fixture, which makes no mount, and on the running host,
  whose `sysfs` and `proc` no mount covers. The case that detaches a cover
  between the hold and the table's read, with a link that the cover supplies,
  needs a mount namespace and takes its `not run` path on a host that admits
  none.
