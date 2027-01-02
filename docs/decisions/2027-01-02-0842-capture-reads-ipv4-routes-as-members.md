# 2027-01-02. A capture reads the ENI's IPv4 routes as members of the tool's JSON, joined to the links of another process under a still count of uevents

A bind's capture of an ENI reads the host's IPv4 routes through the
closed reader (`crates/kestrike/src/bind/listing.rs`), as it reads the
IPv6 state: `ip -4 -json -details -N route show table all`, with a
route's type, table, protocol and scope as numbers. Whose route a route
is rests on that complete listing, by the interface index of the link
its `dev` names, and each next hop's. The code is `Host::net_state_pass`
in `crates/kestrike/src/bind/eni.rs`. The release's route read and the
reader of a printed route line, which the release calls, stay as they
are until the release's read moves.

**The link array is another process's.** The route listing has to be a
strict one, which walks no route's cached exceptions, and `ip` asks the
kernel for a strict listing only for a command of its arguments: `batch`
of the tool's `ip/ip.c` opens its socket with no strict check, at 6.2.0
and at 6.10.0 alike, and `Kernel::start_settled_listing` states what a
listing that is not strict can leave out on a host that nothing changes.
A process that lists routes as a command of its arguments lists no link.
So a route's `dev` is joined by name to exactly one link of the link
array that the capture's program of the links and the IPv4 rules prints,
and from there by index. A link that is renamed, that leaves or that
arrives between the two processes sends a uevent, and a capture returns
no state where the host's count of uevents moved across its listings
(`Host::net_state_from`). The other form, one batch that lists the links
and the routes, was set aside: it would trade a listing that is whole on
a still host for one that is not.

**The listing by device stays, as a check.** No listing by device is
taken as the whole of a device's routes, since `ip` before 6.10 leaves
out of it each route that names its device only in a next hop or a
nexthop object. The capture asks it all the same, in the same JSON form
and as the second command of the same program, and refuses with `routes`
where the two listings do not hold the same routes of the device, each
as often, by the words a record keeps and by the metrics (`agrees`). The
capture of printed words refused a route that the complete listing alone
named under the device; that refusal stands, and the disagreement in
the other direction refuses as well, since the complete listing is the
source now and a route it lacked would be in no record. One capture
starts as many `ip` processes as before.

**The lock of a metric comes from the route dump.** The tool's JSON
prints a route's metrics without the word `lock`: `mtu lock 1400` and
`mtu 1400` are one object. A route of the ENI with metrics stays
admitted and is replayed exactly, so where one holds metrics the capture
runs `ip -4 route save table all`, which writes the kernel's own
messages of the same listing, and takes the lock mask from the one
message that names the route, by type, destination, type of service,
table, metric and device (`crates/kestrike/src/bind/saved.rs`). None or
two such messages refuse. The dump is a second read of the routes and
not a second source: it gives the lock, and a capture with no such
route does not start it. Refusing every route with metrics was set
aside, because it would turn away a bind that is made today.

**The listing's metrics are held against the message's.** A printed
line gave a metric's lock and its value in one reading; the listing and
the dump are two processes, and a route whose metrics change between
them, with its key kept, would be recorded with the value of one and
the lock of the other, a route that never stood. So the capture refuses
with `routes` where the message's metrics are not the listing's: a
member's number is the number the message holds, and 0 for a locked
metric the message does not hold, as the tool prints it; the congestion
control is the name in the message; the features the listing names are
the message's whole number; and each metric of the message stands in
the listing (`written`). The tool prints `rtt` and `rttvar` as a
fraction of the kernel's number and features of another bit under a
member of the whole number; a route of the ENI with one of those was
refused for what a release would replay and refuses here.

**A record's words come from the binder's own tables.** A protocol and a
scope are recorded under the name `ip` holds built in for the number and
under the number where it holds none, a type of service as `0x` and two
hexadecimal digits, and the local table as `local` (`written`). No name
of a host's names file stands in a record, and on a host with no names
file the record is byte for byte the one a capture of printed words
wrote: a case holds the writer to the lines a build of iproute2 6.10.0
printed for the same routes. The typed route and its judgments
(`RouteWords`) are fed from those words and stay as they are.

**A route under a value that the host's files name binds under the
number.** A capture of printed words refused a route of the ENI whose
scope or realm the host's files named, and one whose protocol they gave
a name that a release's batch could not take. Each refusal was of the
name: it could not be replayed, ordered by or read back. Under `-N` the
capture reads the number, records it, and a release replays the same
route by it; three cases carry one route of each kind through the whole
round (`bind::round_trip_tests`). Keeping the refusals was set aside: it
would take a name of a host's file into a decision, which the numeric
read is there to end. The check of the names files ahead of the first
`ip` process stays as it is.

**A route with a program still refuses on any device.** The release
reads printed lines, in which no word behind a program's name can be
told from the route's own, so a host that holds an IPv4 route with a
program binds no ENI until that route is gone. The capture tells such a
route by the member of its encapsulation that names the program, in the
route's own block and in a next hop's. The refusal leaves with the
release's printed read and not before.

**A number the capture decides from is read by its digits.** A metric,
the id of a nexthop object and the value of a metric of the device's
route refuse where the number holds a sign, a fraction or an exponent or
passes 32 bits. A settled run compares such a number by its presence
alone, which is sound for a member nothing reads; no admitted capture
rests on one.

**What a refusal prints.** The classes a bind prints behind
`Eni(Management)`, `routes` and `rules` list an IPv4 route by the
members of its object, as they list an IPv6 route: there is no printed
line of it left to show.

**The bound of a route listing.** A route's object is longer than its
printed line. The greatest quotient is that of a route of another
device through a resilient nexthop group of one member, whose group the
details print in the member `nh_info`: up to 408 bytes for the 41 of
its line. So each JSON route listing and the route dump may print
10 MiB where a tool's run may print 1 MiB: each set of routes whose
printed listing fitted that megabyte still fits, and a host whose
listing prints more refuses each bind with `ip`, as before.

**The limits.** A host whose `ip` is 6.2.0 prints an
encapsulation as a string, and a bind refuses with `routes` while its
complete listing holds an encapsulated route, on whatever device.
