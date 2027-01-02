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
directory on itself. `held` hands out the entry's descriptor only where the
held base is that directory on that whole mount and every object held below
the base stands on the answering mount, by the mount IDs that the kernel
reports for the descriptors. The caller reads through that descriptor and
opens the entry by name no second time.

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
  through a process's `root` link is not followed.
- **Spelling decides nothing.** Where the table names the base's mount under
  another spelling than the base's canonical name, the mount IDs decide and
  the entry reads.
- **An absent name reads `NotFound`** only where a name of the entry's own path
  is absent from the held directory above it and every object held down to
  that directory stands on the accepted mount. A link whose text ends at no
  object stays an error of another kind.
- **The boot ID, the kernel's release and the IPv6 switch for new devices,**
  the three reads that rest on the admitted layout, are held ahead of the
  table's read. The release of `Host::check_wc_kernel`
  (`crates/kestrike/src/bind/wc.rs`) and the switch of the capture
  (`crates/kestrike/src/bind/eni.rs`) leave `Host::kernel_text` for
  `Host::shown_text`, and the ring reading's choice of version (`Kernel::read`
  in `crates/kestrike/src/bind/rings.rs`) takes the release by the same read,
  where it read the name with no judgment. A release that a mount covers reads
  there as an unreadable one does.
- **`Host::shown`, `Host::kernel` and `Host::kernel_text` are verdicts on the
  table as read,** on a path alone, and their documentation says so. The
  readers that still go by them open the path by name behind the verdict.

`binder::pinned`, `Host::stands` and `Mounts::lists` are gone with their one
use.

This replaces three statements of the entry of 2026-12-28 in
[the decision record](../DECISIONS.md) that opens "Eight of the bind's reads of
a kernel entry hold the object they read to the mount table". The rest of that
entry stands.

- "requires the table to list the descriptor's mount for the entry's base":
  the table listed a mount of the descriptor's ID above the path that the
  lookup resolved, and compared that path with the entry nowhere. A mount that
  stood over the entry's directory while the descriptor was taken, held the
  entry's name as a link into the base's own mount and was gone when the table
  was read gave another file's text as the entry's; and a table that named the
  base's mount under another spelling refused an entry that the cover rule
  passed.
- "Every other read of the bind that judges a path by the table and then opens
  it by name stands as it was, `Host::kernel_text` ... among them": the release
  and the IPv6 switch no longer do.
- "a fixture's host passes the comparison of the descriptor's mount unread": a
  test host over a fixture now runs the walk, the judgment and the comparison.
  A fixture makes no mount, so a case states the mount of a held object, and an
  object it states nothing for stands where the rule accepted. The cases of
  `crates/kestrike/src/bind/held_tie_tests.rs` state them.

Reason: the held read exists so that a mount placed in the tool's own mount
namespace cannot change what the binder reads as the kernel's. The actor it is
written against holds the right to mount there. The comparison of a resolved
path left that actor a file of its choice among those of `sysfs` as the
instance ID, and the read by name left it the release and the IPv6 switch
between the verdict and the open.

Limits:

- Two answers are a test host's alone and are compiled for tests alone, as
  the fixture's planted table is: the mount of a held object by the case's
  statement, and a fixture's absolute link text taken as the names behind the
  base, since a fixture writes its links with the absolute paths of their
  targets. The product turns down every absolute text.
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
