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
capture runs nothing again.** Behind the kernel's listing the capture
reads the census once more and returns a state only where that reading
equals the one behind the kept run of its IPv6 program. A reading that
differs refuses, and so does one that cannot be taken. The capture makes
no further run and no further reading for it. The bind ends at status 1,
and a bind that an operator starts behind his check reads both views
anew.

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

**Limit: the last reading is held against the kept run's reading alone.**
The readings around the kernel's own listing are held to each other,
under all seven counts, and not to the reading behind the kept run. A
further reading kept around the kernel's listing is ruled out: it changes
the host's interface for no route that it protects.

The ground of that limit: every entry the capture admits has no next hop.
`kernel_line6` of `eni.rs` admits a hop of zeros alone, under flags that
hold no gateway flag. Such an entry is no sibling of a multipath route. It
leaves its table by a deletion, which the seventh count keeps, or by a
replacement in place, which moves no count and which no reading of the
census shows. The ground is established by the kernel's own source, its
tree at the tag `v6.12`, in two functions:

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
four counts and for a reading that cannot be taken, the one reading that
decides by its own value, the record under still counts, the three counts
that are left out, and `routes` and `tables` ahead of the counts. One case
of `bind::interrupted_listing_tests` holds the last reading to the one
behind the kept run and not to the first reading of the program's census.
