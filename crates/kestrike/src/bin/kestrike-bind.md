Binds the configured EBS volume's NVMe controller, the dataplane ENI, or
both to `vfio-pci` for Kestrike, or releases them back to their
kernel drivers.

```text
kestrike-bind --wc-manifest <file> [--volume vol-0123456789abcdef0 [--kind <ebs|nvme|hdd>] [--serial <text>]]
    [--eni eni-0123456789abcdef0 --peer <ipv4>...] [--allow-no-iommu] [--state-dir /run/kestrike]
    [--other-state-dir <dir>...]
kestrike-bind --release [--state-dir /run/kestrike] [--other-state-dir <dir>...]
kestrike-bind --help
```

`--help` or `-h`, where the tool reads it as an option's name, prints this
text on standard output and exits 0 before the privilege check, the
PID-namespace check or any file, kernel or metadata effect.

`--kind` states what the volume is, `ebs` when absent, and `--serial` the
controller's serial, which a kind whose serial is no volume ID requires;
the bind refuses a statement the controller's model, PCI pair or serial
contradicts and prints the refusal's code with what it read.

An owner binds its volume and its ENI; a client binds its ENI alone. Each
`--peer` names a peer's IPv4 address, whose next-hop MAC the bind records.
Each `--other-state-dir` names another owner's state directory on this
host; a bind or release of a device its mappings file records refuses
before any driver write or record change. A read error on such a
mappings file also fails the bind or release before any driver write.
The manifest names the approved write-combining kernel and VFIO modules;
`--wc-manifest` names the manifest file itself, which the tool opens with
`O_NOFOLLOW`. The manifest is text, one `key=value` a line: `kernel=` with
the running kernel's release as `uname -r` prints it, `config_sha256=` with
the SHA-256 of `/boot/config-<release>` in lowercase hexadecimal, `patch=`
with the patch revision, and one `module=<name>:<file>:<sha256>:<srcversion>`
for each approved module: its name as `/sys/module` lists it, its
uncompressed file by an absolute path, that file's SHA-256 and the
`srcversion` the file declares. Each of the first three keys stands once
and no module twice, no value is empty or holds a `=`, and a line of
whitespace alone is skipped. A bind refuses with `Wc` unless the manifest
holds a line for `vfio_pci` and for each loaded module among `vfio`,
`vfio_pci_core` and `vfio_pci`, and each module it names is loaded and
reports its line's `srcversion`.
Run as root in the host's PID namespace. The state directory and every
directory above it, the manifest and each approved module file must be
root-owned and writable by root only.

A bind of a volume checks the volume twice, and each check reads the
process table three times: once for open descriptors and, before and
after that, for files registered with io_uring instances. Each of the
three readings ends only once the host has started no process or thread
through one further listing of the process table and the 100 ms behind
it. On a host that keeps starting them the bind refuses with
`Identity(Unverifiable("processes"))` before any driver write; run it
again once the starts have stopped.

Behind the second check the kernel counts the open files of the
namespace's block device and of its partitions. The bind sets the
device's soft block size to another size than a first open sets,
through its exclusive claim, closes the claim, opens it again and reads
the size: the kernel sets the size at an open that finds no open file
and at no other. Where an open file stood from the bind's set of the
size to that open, in any process and whether a descriptor, a ring, a
socket's queue or a mapping holds it, and no other process set the
size meanwhile, the bind sets the size it found again and refuses with
`Identity(OpenFile("<namespace>"))` before any driver write, and prints
that the kernel counts an open file the check's readings did not show.
Each set that changes the size makes the kernel write the device's
dirty pages back and then drop its page cache, and a store that a
process holding the namespace open makes through a mapping between the
two is lost with no error, so the refusal can cost that process a
store. The size's
set takes `CAP_SYS_ADMIN`; without it the bind refuses with
`Identity(Unverifiable("canary"))`. A process that opens the namespace
afresh during the bind's last calls is not counted, nor is an open file
beside which another process sets the device's block size between the
bind's two claims, and the count reads neither of the namespace's two
character devices. So nothing may start on the volume, or set its
block size, while a bind of it runs.

A bind admits the ENI's network state only inside the domain release
restores: its MTU, link state, global IPv4 addresses and main-table IPv4
routes (see `Host::net_state`). A route of the ENI in a table other
than main, apart from the kernel's local-table entries of its addresses,
refuses the bind with `routes`. So does a main-table route of the ENI
unless release replays it as the same route. Release replays a unicast
or multicast route whose every word is its destination, a `via` gateway
or one of these attributes: `proto`, `scope` as `host`, `link`, `global`,
`site`, `nowhere` or a number, `src`, `metric`, `tos`, `onlink`, a
numeric `realm`, a numeric `realms` pair with each side at most 255,
`mtu`, `advmss`, `window`, `ssthresh`, `cwnd`, `initcwnd`, `initrwnd`,
`reordering`, `hoplimit` and `congctl`, each with an optional `lock`,
`quickack` and `fastopen_no_cookie` of 0 or 1, and `features` of one
feature. A route with any other word refuses, for example a tunnel
encapsulation, an `rtt`, `rttvar` or `rto_min` metric, an offload or trap
flag, a nexthop object, or a realm or scope under a name the host gave
it. A route with no listed scope refuses unless it is a unicast route
through a gateway, and so does a `default` route through an IPv6
gateway. The ENI's routes refuse together when two share one
destination, type of service and metric, and when a route's gateway is
neither one of the ENI's addresses nor inside a prefix route the kernel
adds with an address or a link-scope or host-scope route that release
replays first; a route with `onlink` needs neither, and an IPv6 gateway
must be link-local or `onlink`, on an ENI whose MTU is at least 1280 and
a host whose `net.ipv6.conf.default.disable_ipv6` is 0. An address or
route line with whitespace outside ASCII refuses.
The routes of the host's other devices, and its `blackhole`,
`unreachable`, `prohibit`, `throw`, `nat` and `xresolve` routes, which
belong to no device, do not refuse the bind, with these exceptions: a
main-table one that shares a destination, type of service and metric
with a route of the ENI, or the destination and metric when it has a
tunnel encapsulation, which release would write over; a main-table one
whose `src` is one of the ENI's addresses, which the kernel removes with
the address; a multipath one with a next hop on the ENI; and one through
a nexthop object, unless `ip` lists another device for the object, which
it does for none when `net.ipv4.nexthop_compat_mode` is 0. Two
interfaces in one subnet hold prefix routes under one destination, so
give the ENI's addresses a `metric` of their own. Any IPv6 route of
the ENI other than the kernel's entries of its link-local address also
refuses with `routes`; an IPv4 or IPv6 rule
naming the ENI, one of its altnames or one of its addresses refuses with
`rules`. Remove those routes and rules before binding, and keep them
from returning.

Release replays the recorded MTU, link state, addresses and main-table
routes. The kernel derives the returned ENI's other entries from those
addresses and the host's IPv6 settings at release: the prefix route of
the first address of each network and prefix length unless that address
has `noprefixroute` or the network lies in 0.0.0.0/8, the local table's
entries, and the IPv6 link-local address with its routes. A link-local
address assigned
by hand, or a derived route deleted before the bind, is replaced by the
kernel's own. Release replays an address's `noprefixroute`, which keeps
the kernel from adding that address's prefix route. The returned ENI
starts from `net.ipv6.conf.default.disable_ipv6`, and the kernel takes
a route through an IPv6 gateway only while that setting is 0, so keep it
0 until release.

The bind removes the ENI's device with the rest of its state: link
attributes such as `alias`, `group` and `qlen`, altnames, nexthop
objects that name the device, neighbor entries, queueing disciplines and
device sysctls. The returned ENI starts from the kernel's defaults for
that state, so apply it again after release. The capture supports Linux
5.14 and later: an earlier kernel's `broadcast` entry for a prefix's
network address refuses the bind with `routes`.

Arguments are read as OS strings. `--wc-manifest`, `--state-dir` and
`--other-state-dir` take any path the OS can name, its bytes passed
through unchanged; option names and the `--volume`, `--kind`, `--serial`,
`--eni` and `--peer` values must be UTF-8 and match their grammar: a
`vol-` or `vol` volume ID, `ebs`, `nvme` or `hdd`, 1 to 20 characters
from `!` to `~` other than `=`, an `eni-` ENI ID, an IPv4 peer. `--kind`
and `--serial` come with `--volume` alone. A missing, conflicting, unknown or
malformed argument, a non-UTF-8 textual one, a single-valued option
given twice, or a bind without `--wc-manifest`, exits 2 with the
usage line before the privilege check, the PID-namespace check or any
file, kernel or metadata effect. Every other refusal and failure exits 1;
a failed driver step, or a recorded address that changed, also prints the
device's actual state.

The first line a refusal prints on standard error is its code. Behind the
code of a refusal that the command's own inputs cause, the tool prints a
line `kestrike-bind: cause:` with the condition that failed, or the
conditions the code stands for, and a line `kestrike-bind: next:` with the
act that answers it: a manifest the reader refuses, a module file that
cannot be read, a kernel or a loaded module that differs from the manifest
(`Wc(Kernel)`, `Wc(Loaded(..))`), a state directory that already holds a
record (`AlreadyBound`), and a record that is absent or of another format
(`Mappings`). Every other refusal prints its code alone.

Release each binding before installing another build or changing the
running kernel or VFIO modules: `Binder::release` applies the running
binary's kernel and VFIO checks to the running host against the manifest
the mappings file records, and refuses a binding those checks reject
with `Wc`, leaving its devices on `vfio-pci`.
`kestrike::bind::Mappings::read` refuses a mappings file whose
`format` differs from the one `kestrike::bind::Mappings::write`
writes.
