# 2027-01-02. A release asks the ENI's own listing once more by numbers where that listing holds a value under a name of the host's files

A release reads the host's IPv4 routes between its addresses and its
routes and gives a recorded route no command where another route holds
its key and the ENI's own listing holds it in its recorded words
(`EveryTable::verb` in `crates/kestrike/src/bind/eni.rs`). That
question is unchanged. It now has two prints of the ENI's own listing to
answer from.

**Why one print is not enough.** A capture records a route's protocol,
scope, type of service and realm by the number, or by the name `ip` has
built in, so that no name of a host's names file stands in a record. The
listing a release reads is printed, and holds each value under the name
the host's files give it. A recorded route that stands on the ENI,
behind a first run of a release that replayed it and then failed, reads
`proto x` there beside the record's `proto 231`. A record of printed
words held `proto x`, and its release left the route. Held against the
printed listing alone, the record of numbers is not found, the release
appends the route that stands, the kernel answers that it exists, and
the network step fails on each run while the other device's route
stands.

**The second print.** Where another route holds a recorded route's key,
the printed listing does not hold the recorded words, and it holds a
route to the recorded destination with a value under a name of the
host's files (`HostRoutes::asks_numbers`), the release runs one settled
listing more, `ip -4 -o -N route show table all dev <name>`. It reads
that listing as it reads the printed one and writes a protocol's and a
scope's number under the name `ip` has built in, by the table the
capture's writer uses (`HostRoutes::number`): the listing of the ENI's
own routes in a record's spelling. The recorded route gets no command
where that print holds it, and `route append` where neither print does.

**What was set aside.** Reading the host's names files to turn a name
into its number: the names files stay out of what the binder decides
from. Asking the listing by numbers on every release: a release on a
host that names no value of a route would start a program more than
before. Asking it wherever the recorded words are missing: the same, in
the state where the route is gone and has to be appended. Moving the
release's whole read to the tool's JSON: that is the release's own
change and not this one.

**What a name is.** A word behind `proto`, `scope`, `tos`, `realm` or
`realms` that is none a capture writes for a value: no number in the
capture's form and no name `ip` has built in (`names_a_value`). The
check of the names files ahead of the first `ip` process refuses a host
whose files give a built-in value another name, so a built-in name in a
listing is the built-in value.

**The limits.** The two prints are two runs, and a route that changes
between them is seen as it stood in each. The second print is asked
once a release, for every recorded route together.
