# 2027-01-02. An evidence read of the bind holds every object on its way to the mount that the cover check accepted

This changes one order of [the decision record](../DECISIONS.md), in the entry
of 2026-12-28 that opens "Eight of the bind's reads of a kernel entry hold the
object they read to the mount table": two reads that it left to a judgment of
the path and an open by name, the kernel's release and the IPv6 switch, are
held reads now. It adds a rule beside that entry's comparison, which stands.
The record's text is not changed; the sentences concerned are quoted below.

`Host::held` in `crates/kestrike/src/bind/identity.rs` walks an entry first,
by `binder::pinned` in `crates/kestrike/src/bind/binder.rs`: the walk of the
state-directory rule, which opens every name in the directory it holds above
it, from the root directory down, and reads a link's text through the link's
own descriptor. For a held read the walk takes its one look at each entry
through the descriptor it opened, a `statx` that reads the entry's type, its
device and inode and its mount, keeps a descriptor of each entry, and hands
out, for each name of the path as spelled, the entry at
which the path up to that name was resolved. `held` then reads the calling
thread's mount table and judges the entry by name as `Host::shown` does. The
cover check hands out what it accepted (`Accepted`): the place of the base,
which is its directory and the mount it stands on by one `statx`, and the
mount that answers for the entry, which is that mount or, under the admitted
layout, the bind of the `proc` instance's `sys` directory on itself. `held`
holds the walk's looks to that verdict and hands out the
descriptor the walk ended at only where two rules pass:

- the entry at which the walk resolved the base as spelled, its own links
  followed to their end, has the device, inode and mount of the accepted
  place, and every entry the walk took behind it stands on the answering
  mount. Nothing searches the walk for the base's directory;
- the table lists the mount of the object that the walk ended at for the
  entry's base (`Host::stands`, `Mounts::lists`): a record that path lookup
  reaches, of the base's kind, that carries that mount's ID, with its decoded
  mount point at or above the name the walk resolved.

The invariant: a held read answers from one walk, and each fact of its
verdict is read from that walk's own descriptors: where the base ends, on
which mount it stands, which name was missing and in which directory.
"Absent" is the answer of a lookup of a name in a held directory alone, and
is said only where that directory is shown to be one directory from the walk
to the answer; every other failure is "unread".

The walk's looks stand ahead of the table's read, and each says of its entry
what a look behind the verdict would say. A look reads the open file and no
name: the device, the inode and the mount of a descriptor do not change while
it is open, and the kept descriptor holds its mount, so the mount's ID is
given to no other mount before the comparison. Three steps between the walk
and the verdict leave that as it is:

- a cover detached behind the walk keeps its ID under the kept descriptor and
  has left the table, so the walk is refused;
- a mount moved behind the walk keeps its ID and is listed at its new place,
  which the second rule holds against the name the walk resolved;
- a mount laid over a name behind the walk is in the table that judges the
  entry by name, and laid behind the table's read it changes nothing of the
  objects that are held.

What follows from it:

- **A link is the kernel's own where the link itself stands on the accepted
  mount.** A function's link in `bus/pci/devices`, a device's in `class/net`
  and a group's `iommu_group` are objects of the `sysfs` mount and are
  followed. A link that another mount supplies stands on that mount, as the
  directory it is looked up in does.
- **A walk that leaves its base behind the base is refused.** A text that
  leads above the base takes the walk through a directory of another mount:
  the base's parent for a relative text, the root directory for an absolute
  one. A base whose own spelling leaves the mount and comes back is read.
- **A link of `proc` whose text is absolute stops the walk** where the walk
  reads that text, ahead of any step along it: a task's `root`, `cwd` and
  `exe` and a descriptor's link lead to a place the kernel holds and not
  along their text. No held read of the binder's own names passes a link of
  `proc`.
- **A base whose mount the table prints under another spelling is turned
  down,** for the entries below that base: the second rule finds no record
  above the name the walk resolved.
- **An absent name reads `NotFound`** from one place alone, the lookup of a
  name in a directory that the read holds. The walk's own lookup of a name of
  the entry as spelled found it absent; the directory the walk held above
  that name passes both rules; the same directory, held anew by its name
  through a held read of its own, is the walk's by device, inode and mount;
  and a lookup of the name in it finds it absent still. A directory that
  another one stands in the place of, a name of a link's text that its
  directory lacks, and a name that stands at the last lookup are errors of
  another kind. An entry spelled past a name, as `class/iommu/` is, is turned
  down as an input where a name on its way is missing.
- **Every other failure of a held read is unread, whatever its number:** a
  failed step of the walk, its look at an entry among them, of the table's
  read and of the judgment, and a failed look, read or listing in the readers
  of the held object's text, listing and link, the listing of the network
  class among them.
- **The kernel's release and the IPv6 switch for new devices are held ahead
  of the table's read,** as the boot ID and the two `vm` switches of
  `Host::soft_offline` already were; the five stand below `proc/sys` and
  rest on the admitted layout. The release of `Host::check_wc_kernel`
  (`crates/kestrike/src/bind/wc.rs`) and the switch of the capture
  (`crates/kestrike/src/bind/eni.rs`) leave `Host::kernel_text` for
  `Host::shown_text`, and the ring reading's choice of version
  (`Release::read` in `crates/kestrike/src/bind/rings.rs`) takes the release
  by the same read, where it read the name with no judgment. Each of the two
  now takes a file of at most 65,536 bytes. A try of the unused check that
  reaches its ring readings reads the release once for both: the release is
  a fact of the kernel's life. Whether `proc` numbers tasks as `kcmp` does is
  a fact of `proc` as read, and each ring reading reads it on its entry.
- **The text of a held file is read only where the descriptor read and the
  held one show one whole place:** the reopen of `Host::shown_text` compares
  device, inode and mount ID once and refuses a pair whose mount ID the
  kernel does not report. The other callers of the reopen keep its
  comparison.
- **`Host::shown`, `Host::kernel` and `Host::kernel_text` are verdicts on the
  table as read,** on a path alone, and their documentation says so. Reads
  that judge a path by them and then open it by name stand as they were.

Three sentences of the entry of 2026-12-28 read beside this file as follows.

- "requires the table to list the descriptor's mount for the entry's base":
  stands whole, as the second rule above. By itself it compared the resolved
  path with the entry nowhere, and the first rule is added beside it.
- "An absent name reads `NotFound` only where the entry's directory, held the
  same way, lists no such name, and a name that the directory lists while the
  lookup ended at no object, as a link with no target, reads as an error of
  another kind.": kept. The directory is the one the entry's own walk held,
  and the one that stands at its name behind the walk.
- "Every other read of the bind that judges a path by the table and then opens
  it by name stands as it was, `Host::kernel_text` and the directory check of
  the `vfio-pci` driver in `Binder::vfio_ready` among them.": changed for two
  reads, the kernel's release in `wc.rs` and the IPv6 switch in `eni.rs`. A
  file put in either's place behind the hold is no longer read: the check
  goes by the file that stood. The others stand as they were.
  `a_file_put_in_the_release_s_place_behind_its_hold_is_not_the_one_the_kernel_s_check_reads`
  in `crates/kestrike/src/bind/held_tie_tests.rs` and
  `a_file_put_in_the_ipv6_switch_s_place_behind_its_hold_is_not_the_one_the_capture_reads`
  in `crates/kestrike/src/bind/round_trip_tests.rs` hold the two.

The entry's limit, "a fixture's host passes the comparison of the
descriptor's mount unread", holds for a fixture whose case states no mount.
A case that states the mount of an object runs both rules on it, in test
code alone; the cases of `crates/kestrike/src/bind/held_tie_tests.rs` do.

Reason: the held read exists so that a mount placed in the tool's own mount
namespace cannot change what the binder reads as the kernel's. The actor it is
written against holds the right to mount there. The comparison of a resolved
path alone left that actor a file of its choice among those of `sysfs` as the
instance ID, and the read by name left it the release and the IPv6 switch
between the verdict and the open.

Limits:

- A fixture makes no mount. The mount of a held object, and of the base at
  the tie, is what a case states, and an object it states nothing for passes.
  A fixture writes its links with the absolute paths of their targets, which
  a held read follows where the case states no mount for the root directory.
- A host whose table prints a base's mount under another spelling than the
  name the walk resolves for the base reads no held entry below that base.
  The layout is derived, as one under a directory that folds case, and no run
  on such a file system has shown what the kernel prints there.
- Under the admitted layout the answering mount is the bind, so an entry
  whose walk passes an object of the whole `proc` behind the base and ahead
  of `proc/sys` is refused. No caller passes one.
- A held read keeps a descriptor of each entry of its walk until the verdict,
  and the walk has no bound on its entries. A read that cannot take a
  descriptor is unread. The read of an absent name holds its directory by two
  walks at once.
- The name that confirms an absence is looked up behind both verdicts. A name
  that is absent at the walk, comes, and goes again before that lookup reads
  as absent: it was absent at both instants, and between them nothing is
  seen. A directory of a miss that is removed behind the walk cannot be held
  anew, and the entry is then unread.
- The readers of `crates/kestrike/src/bind/eni.rs` that go by
  `Host::kernel_text` open a name again behind the verdict, and the link of
  `Host::shown_target` is judged on its caller's table and then opened in its
  parent, which a held read of its own holds.
- Within one ring reading, whether `proc` numbers tasks as `kcmp` does is
  read once, on the reading's entry, and the rounds of that reading list
  tasks by `proc` behind it. A `proc` that changes inside one reading is not
  seen by it. The start commit has the same window.
- The cases run on a fixture and on the running host, whose `sysfs` and
  `proc` no mount covers. The case that detaches a cover between the hold and
  the table's read needs a mount namespace and takes its `not run` path on a
  host that admits none.
