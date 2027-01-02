# 2027-01-02. A capture holds the span between its two views of the IPv6 routes to the route census, and a census that moved refuses it

Rulings on `Host::net_state` of `crates/kestrike/src/bind/eni.rs`, the
capture of a device's network state that a bind of an ENI takes. On a host
with IPv6 the capture reads the device's IPv6 routes twice: as the listing
of `ip`, whose runs it holds to four counts of `/proc/net/rt6_stats`, the
kernel's census of its IPv6 routes, and as the kernel's own listing
`/proc/net/ipv6_route`, which prints no table. A line of the kernel's
listing in the shape of one of the kernel's own entries is admitted for a
route of that entry in the listing of `ip`.

**A census that moved between the two views refuses the capture, and the
capture runs nothing again.** The read of the kernel's listing hands the
capture the census that its answering listing stood under: the reading
ahead of that listing, which the reading behind it equals. The capture
returns a state only where the four counts of that census equal the
reading behind the kept run of its IPv6 program. A census that differs
refuses. A census that cannot be read around the kernel's listing fails
that listing's read, which refuses under the same word. The capture runs
nothing again because of the mismatch and takes no reading behind the
listing. Where that refusal is the error that the bind returns, the
command ends at status 1. A bind is not held to read nothing further: its
definitive lookup of the name can take a fresh capture in the same bind. A
bind that an operator starts behind his check reads both views anew.

**The detail is `ipv6_route`.** It stands behind each refusal of what the
two listings hold, `routes` and `tables` among them, so a capture that was
refused for what its listings hold keeps its word. A capture that was
refused with `name` or with `class/net`, and whose census moved as well,
reads `ipv6_route` in that word's place: the refusal of the state stands
ahead of those two judgments.

**Four counts are compared: the first, the second, the fourth and the
seventh.** They count the tables' nodes, the nodes that hold routes, the
routes and the deleted routes. The third, the fifth and the sixth count
the kernel's allocations of destination entries, its cached exceptions
and the destination entries that live. Traffic moves those three while no
route is deleted, so they are not compared: across a span that is longer
than a run they would refuse a bind on a busy link.

Reason: each view was held still by itself, and nothing held the counts
still between the two. Where the kernel's own main-table `fe80::/64` of
the device is deleted behind the last run of `ip` and ahead of the
kernel's listing, the one line of that shape which the kernel's listing
still holds can be a route of another table that no run of `ip` printed.
Such a capture returned a state, the bind took the device, and no release
makes that route again.

**The census of the listing is compared, and no reading behind it.** The
lines that the capture admits stood under the census of the kernel's
listing, so that census is the one held to the kept run's reading. A
reading behind the listing does not stand in its place: the counts can
read otherwise while the listing is read and as behind the kept run once
more behind it, as where a route is added ahead of the listing and a
further sibling of a multipath route is taken out by a replacement behind
it. What moves behind the listing moves behind the capture's whole read,
and a reading there would hold nothing that the lines rest on.

Against the compare that this entry first ruled, of one reading taken
behind the kernel's listing, the answer moves in both directions. Turned
down now and answered with a state then: counts that read otherwise
around the kernel's listing than behind the kept run and as behind the
kept run once more in the reading behind the listing. Answered with a
state now and turned down then: counts that read as behind the kept run
around the kernel's listing and otherwise in the reading behind it, and a
census that could not be read behind the listing. No reading is taken
there now, so none moves and none fails.

**A census that moved inside the read of the kernel's listing refuses as
well.** That read takes up to six listings, two readings of the census
around each, and answers with the last listing and the census it stood
under. An earlier listing of the same read can have stood under other
counts. Where the main table's `fe80::/64` has left the device by the
first listing, and the counts read as behind the kept run once more around
two later listings that agree, the answering census equals the kept run's
reading and the one line in the entry's shape can be another table's. So
the read also says whether the four counts differed between any two
readings that it took, those around a listing that it discarded and
around one that the census moved across among them, and the capture
refuses on that answer as it does on a census that differs: with
`ipv6_route`, at the same place, behind `routes` and `tables`, with
nothing run again. The three counts that traffic moves are in no compare
of that answer, and no reading is taken for it. The two other reads of
that kind keep what they answered: the read of the kernel's IPv6 routes
in `Host::ena_function_pass`, which looks for a default route on the
device, and the capture's read of the kernel's address table both take
the table's text alone. That answer holds the readings of the one read to
each other and compares none with the kept run's reading: the compare
with the kept run stands beside it, and the capture asks both. Counts
that are back by the last reading are so told from counts that read the
same at every reading: the first pass the compare with the kept run's
reading and are refused on this answer, and the second alone return a
state. Together the two hold every reading of the span, from the one
behind the kept run to the last of the read, to one value of the four
counts.

**What no count shows.** A replacement of a route in place moves none of
the four counts, so no reading of the census shows it. Changes that leave
all four counts as they were at every reading of the span are not shown
either, as a route added and a further sibling of a multipath route
taken out by a replacement, with no reading of the span between the two.
Under such counts the capture judges the two listings as they read.

**What the rule does not reach.** A record that a build ahead of this rule
captured is replayed as it stands where a release replays it. Which
record that is stays as it was: a record of an earlier boot restores
nothing, as the entry of 2026-12-15 on an earlier boot's record in
`docs/DECISIONS.md` says, and a release still reads, clears, passes over
or refuses a record by the rules that stood. A route of another table
that such a bind took away is in no record. Nobody judges it again, since
the census of its capture is gone. A release and a failed bind's rollback take no
capture, and the rule changes no field of the record. A host without IPv6
has no `if_inet6`: its capture feeds the IPv6 program no command, takes
no reading of the census and makes no compare. That such a host holds no
IPv6 route to lose is held by reading, of the capture's code and of what
disabling IPv6 takes away, and by no run. A second capture in one bind,
at the definitive lookup of the name, has a kept run and a read of its
own and so a span of its own; that is read from the code and played by no
case.

The ground, for which change moves which count: every entry the capture
admits has no next hop. `kernel_line6` of `eni.rs` admits a hop of zeros
alone, under flags that hold no gateway flag. Such an entry is no sibling
of a multipath route. It leaves its table by a deletion, which the
seventh count keeps, or by a replacement in place, which moves no count.
The ground is established by the kernel's own source, its tree at the tag
`v6.12`, in two functions:

- `rt6_qualify_for_ecmp` of `include/net/ip6_route.h`: a route can be a
  sibling only where its flags hold no `RTF_ADDRCONF`, it names no nexthop
  object and its next hop has a gateway family.
- `fib6_add_rt2node` of `net/ipv6/ip6_fib.c`: it links a new route to
  siblings only where both routes pass that test. Its replacing branch
  puts the new route in the old one's place and changes neither the count
  of entries nor the count of discarded routes; it lowers the count of
  entries only for the further siblings of an old multipath route.

In the same file a deletion lowers the count of entries and raises the
count of discarded routes, and `ipv6_route_native_seq_show` prints a hop
of zeros, and no gateway flag, exactly where the route's next hop has no
gateway family.

Limits of the ground: it is a reading of that one tag and no run. A kernel
whose test of a sibling no longer asks for a gateway would break it, and
no case of this tree would show that. Nothing is claimed for another
release of the kernel.

Cases: five cases of `bind::eni_tests` hold the refusal for each of the
four counts, for counts that read otherwise at the listing and as before
behind it, for the later of the kernel's two listings under counts that
the first did not stand under, for each of the four counts read otherwise
around the first of three listings and as behind the kept run around the
two that agree, for a first listing that the census moved across, by the
reading ahead of it alone and by the reading behind it alone, ahead of
two that agree under the kept run's counts, each of those with a listing
and two readings that stand ready behind the refusal and are left
untaken, and for a reading inside the listing that fails and is not
taken again; the record under still counts with no reading behind the
listing, where a reading of other counts stands behind it and is left
untaken; the three counts that are left out, between the two views and
at the readings of the kernel's listing; and `routes` and `tables`
ahead of the counts. One case of `bind::interrupted_listing_tests` holds
the listing's census to the reading behind the kept run and to no earlier
reading of the program's census. One case of `bind::eni::route_census_tests`
holds the three answers of the read one by one: the later listing's text,
that listing's census in all seven counts, and whether a still count
differed between two readings.
