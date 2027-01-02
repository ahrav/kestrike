# 2027-01-02. An evidence read of the bind holds every object on its way to the mount that the cover check accepted

`Host::held` in `crates/kestrike/src/bind/identity.rs` walks an entry first,
by `binder::pinned` in `crates/kestrike/src/bind/binder.rs`. The walk is the
one the state-directory rule makes: it opens every name in the directory it
holds above it, from the root directory down, reads a link's text through the
link's own descriptor, follows `..` only to the directory it came through, and
ends at its bound of forty links. For a held read the walk keeps a descriptor
of each entry it opened; for the state-directory rule and the owner lock it
closes each entry's as it leaves the entry, as before. `held` then reads the
calling thread's mount table and judges the entry by name as `Host::shown`
does. The cover check hands out what it accepted (`Accepted`): the directory
it walked the entry from, the whole mount that the base stands on, and the
mount that answers for the entry, which is that mount or, under the admitted
layout, the bind of the `proc` instance's `sys` directory on itself. Behind
the verdict `held` takes one look at each kept descriptor, a `statx` that
gives its device, its inode and its mount ID together, and hands out the
descriptor the walk ended at only where two rules pass, on that one table and
that one walk:

- one entry of the walk is the accepted directory on the whole mount, and
  every entry the walk took behind it stands on the answering mount. The base
  is the first entry whose device, inode and mount are the accepted ones;
- the table lists the mount of the object that the walk ended at for the
  entry's base (`Host::stands`, `Mounts::lists`): a record that path lookup
  reaches, of the base's kind, that carries that mount's ID, with its decoded
  mount point at or above the name the walk resolved.

The caller reads through that descriptor and opens the entry by name no second
time.

The invariant: a read that the binder takes as evidence comes from the object
on the mount that the cover rule accepted, held from ahead of the verdict to
the read.

What follows from it:

- **A link is the kernel's own where the link itself stands on the accepted
  mount.** A function's link in `bus/pci/devices`, a device's in `class/net`
  and a group's `iommu_group` are objects of the `sysfs` mount and are
  followed. A link that another mount supplies stands on that mount, as the
  directory it is looked up in does, so the entry is refused wherever the
  link's text leads.
- **A walk that leaves its base is refused,** with an error of another kind
  than `NotFound`. A text that leads above the base takes the walk, behind the
  base, through a directory of another mount: the base's parent for a relative
  text and the root directory for an absolute one. The kernel writes no
  absolute text into a link of `sysfs`.
- **A link of `proc` that leads to a held place is refused.** A link that
  stands on a `proc` file system and prints an absolute text, as a task's
  `root`, `cwd` and `exe` and a descriptor's link do, leads to the place the
  kernel holds for it and not along its text, so `held` turns the walk down at
  that entry. The cover check refuses an entry through `root`, `cwd` or `exe`
  by name beside it. The held reads of the binder's own names below `proc`
  pass no link: the boot ID, the release and the IPv6 switch stand below the
  directory `proc/sys`. The links `self`, `thread-self` and `net` print
  relative texts and are followed.
- **A base whose mount the table prints under another spelling is turned
  down.** The cover rule shows such an entry by the mount's ID, and its held
  objects stand on the mount that answers. The second rule compares the name
  the walk resolved with the table's spelling and finds no record above it, so
  the held read refuses a healthy entry there, as it did before this rule. A
  base that moves between the walk and the table's read is turned down the
  same way, since the name the walk resolved is the one compared.
- **An absent name reads `NotFound`** only where the walk found a name absent
  from the directory it held above it, that directory passes a held read of
  its own, and a second lookup of the name in it, behind the verdict, finds it
  absent still. A name that came between the walk and the verdict, and a link
  whose text ends at no object, are errors of another kind.
- **A failed look at an object that stands is unread, never absent.** Each
  look at a kept descriptor goes through `Opened::read`, which gives an
  `ENOENT` from an object the walk opened as an error of another kind. A walk
  that cannot take a descriptor at the process's limit gives the limit's own
  error.
- **The boot ID, the kernel's release and the IPv6 switch for new devices,**
  the three reads that rest on the admitted layout, are held ahead of the
  table's read. The release of `Host::check_wc_kernel`
  (`crates/kestrike/src/bind/wc.rs`) and the switch of the capture
  (`crates/kestrike/src/bind/eni.rs`) leave `Host::kernel_text` for
  `Host::shown_text`, and the ring reading's choice of version (`Release::read`
  in `crates/kestrike/src/bind/rings.rs`) takes the release by the same read,
  where it read the name with no judgment. Each of the two now reads at most
  65,536 bytes, and a longer file is an error where the read by name took the
  whole file. The unused check reads the release once for its two ring
  readings, and `Host::check_wc_kernel` once for its check; each ring reading
  reads on its entry whether `proc` numbers tasks as `kcmp` does. A release
  that a mount covers reads there as an unreadable one does.
- **The text of a held file counts only where the descriptor that is read
  shows its whole place.** `Host::shown_text` reopens the held file for
  reading and compares the device, inode and mount ID of the two descriptors.
  Where the kernel reports no mount ID for either, the read is refused. The
  other callers of the reopen keep its comparison as it was.
- **Each base is judged by itself.** An entry below a base that fails a rule
  reads nothing, while an entry below the other base reads on.
- **`Host::shown`, `Host::kernel` and `Host::kernel_text` are verdicts on the
  table as read,** on a path alone, and their documentation says so. Three
  kinds of read still open a name behind such a verdict: a device's `address`
  in `Host::listed_netdevs_with_mac` (`crates/kestrike/src/bind/host.rs`), the
  nine readers of `crates/kestrike/src/bind/eni.rs` that go by
  `Host::kernel_text`, and the link of `Host::shown_target`, which is judged on
  the caller's table and then opened in its parent, on the mount of that
  parent, which a held read of its own holds.

`binder::pinned` hands out the entries of its walk, each with its kept
descriptor, where it handed out the resolved name and the descriptor of the
walk's end.

This replaces nothing of [the decision record](../DECISIONS.md). The entry of
2026-12-28 that opens "Eight of the bind's reads of a kernel entry hold the
object they read to the mount table" stands, and on 2027-01-02 the first rule
above is added beside its comparison. Four of its sentences read beside this
file as follows.

- "requires the table to list the descriptor's mount for the entry's base":
  stands whole, as the second rule above. By itself it compared the resolved
  path with the entry nowhere: a mount that stood over the entry's directory
  while the descriptor was taken, held the entry's name as a link into the
  base's own mount and was gone when the table was read gave another file's
  text as the entry's. The first rule refuses that read, and an entry reads
  where both rules pass.
- "An absent name reads `NotFound` only where the entry's directory, held the
  same way, lists no such name, and a name that the directory lists while the
  lookup ended at no object, as a link with no target, reads as an error of
  another kind.": kept as written.
  `a_name_that_comes_between_the_walk_and_the_verdict_is_no_absence` and
  `an_absent_name_is_the_kernel_s_absence_only_in_a_held_directory_of_the_accepted_mount`
  in `crates/kestrike/src/bind/held_tie_tests.rs` hold it.
- "Every other read of the bind that judges a path by the table and then opens
  it by name stands as it was, `Host::kernel_text` and the directory check of
  the `vfio-pci` driver in `Binder::vfio_ready` among them.": not kept for two
  reads, the kernel's release in `wc.rs` and the IPv6 switch in `eni.rs`,
  which are now held ahead of the table's read. The others stand as they
  were.
  `a_file_put_in_the_release_s_place_behind_its_hold_is_not_the_one_the_kernel_s_check_reads`
  in `crates/kestrike/src/bind/held_tie_tests.rs` and
  `a_file_put_in_the_ipv6_switch_s_place_behind_its_hold_is_not_the_one_the_capture_reads`
  in `crates/kestrike/src/bind/round_trip_tests.rs` hold the two.
- "Limits: a fixture's host passes the comparison of the descriptor's mount
  unread, so the cases over a fixture show the descriptor's part, and one case
  on the running host shows the comparison, on a host whose sysfs no mount
  covers.": not kept for a fixture whose case states the mount of a held
  object. Such a host runs the walk, the judgment and both rules on the stated
  mount. The statement is made in test code alone; an object that a case
  states nothing for passes both rules unread, since a fixture makes no mount.
  The cases of `crates/kestrike/src/bind/held_tie_tests.rs` state them, and
  `a_link_that_a_mount_supplied_while_the_tag_was_held_gives_no_instance_id`
  among them holds the first rule.

Reason: the held read exists so that a mount placed in the tool's own mount
namespace cannot change what the binder reads as the kernel's. The actor it is
written against holds the right to mount there. The comparison of a resolved
path alone left that actor a file of its choice among those of `sysfs` as the
instance ID, and the read by name left it the release and the IPv6 switch
between the verdict and the open.

Limits:

- One answer is a test host's alone and is compiled for tests alone, as the
  fixture's planted table is: the mount of a held object by the case's
  statement. A fixture writes its links with the absolute paths of their
  targets, and a held read follows them where the case states no mount for the
  root directory; on a host the root directory stands on another mount than a
  base's, so the product turns down every absolute text.
- A host whose table prints a base's mount under another spelling than the
  name the walk resolves for the base reads no held entry. The layout is
  derived, as one under a directory that folds case above a base, and no run
  on such a file system has shown what the kernel prints there.
- Under the admitted layout the answering mount is the bind, so an entry
  whose walk passes an object of the whole `proc` behind the base and ahead of
  `proc/sys`, as a link beside `sys` whose text leads into it does, is refused
  by the held read, where the table's judgment alone shows it. No caller
  passes one.
- A held read keeps a descriptor of each entry of its walk until the verdict,
  and the walk has no bound on its entries. At the process's limit of
  descriptors the read is unread.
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
