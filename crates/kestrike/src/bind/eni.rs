//! Identity of the dataplane ENI, resolved from instance metadata to one
//! PCI function on the `ena` driver, its kernel network state, and the
//! next-hop MAC toward each peer, all read while the ENI is still on `ena`.
//!
//! The configured ENI ID must name exactly one interface in the metadata,
//! which is not the primary one (device and network-card index zero), and
//! whose permanent MAC names exactly one network device, a function of an
//! ENA PCI ID the pinned driver supports, that carries no default route of
//! the main IPv4 table, no IPv6 default route and no global IPv6 address,
//! since release restores IPv4 state. Each peer in the ENI's subnet is reached directly;
//! any other is reached through the subnet's router, the subnet's first host
//! address.
//!
//! A bind admits the device's network state only inside the restoration
//! domain release replays: the MTU, the administrative link state, IPv4
//! addresses with their local address and prefix, broadcast, `metric` and
//! `noprefixroute`, each a local address of `scope global` labeled with the
//! device's name outside 127.0.0.0/8, and main-table IPv4 routes with one
//! next hop whose every listed word release replays as the same route (see
//! `RouteWords::captured`), each with a listed scope unless it is a unicast
//! route through a gateway, and each gateway reached by an address or a
//! route release replays first (see `Reach`), an
//! IPv6 gateway only at an MTU of at least 1280 and on a host whose
//! `net.ipv6.conf.default.disable_ipv6` reads 0, since the kernel takes an
//! IPv6 next hop only on a device with IPv6 enabled and the returned device
//! starts from that default: no two under one destination, type of service
//! and metric, and none that shares those three with a host route, a
//! main-table route of another device or of a device-less type
//! (`blackhole`, `unreachable`, `prohibit`, `throw`, `nat`, `xresolve`).
//! The capture reads its IPv4 routes as members of the tool's JSON, in
//! the binder's closed form (`listing`). Whose route a route is rests on
//! the host's complete listing of every table: the `dev` of a route, and
//! of each next hop, is the one link of that name in the link array of the
//! program of the links and the IPv4 rules, and that link's interface
//! index decides. `ip` before 6.10 leaves out of a listing by device each
//! route that names its device only in a next hop or a nexthop object, or
//! names none, so no listing by device is taken as the whole of a device's
//! routes. The capture asks the listing by device in the same form as a
//! check of the complete one, and refuses with `"routes"` where the two
//! disagree on the device's routes (`agrees`). A host route stays when the device leaves `ena`, and the
//! capture passes over it. It refuses with `"routes"` for a route the bind
//! would remove: a main-table route of any device whose `src` is one of the
//! device's addresses, and a route with an encapsulation and such a `src`
//! in whatever table it stands, as the read of printed words judged it; a multipath route with a next hop on the device; a
//! device-less route through a nexthop object unless the listing names
//! another device for it; and any other route that names no device, which
//! is every route through a nexthop object on a host with
//! `net.ipv4.nexthop_compat_mode` set to 0. `ip` prints the annotation of a
//! program an `encap` block names, behind `in`, `out`, `xmit` or
//! `endpoint`, as it stands, with its spaces and its newlines, so no word
//! behind the program's name can be told from the route's own in a printed
//! line, which a release still reads. In the tool's JSON, which the
//! capture reads for both families, an annotation is one string inside
//! the object `encap` and takes no member of its route. The capture
//! refuses with `"routes"` where its IPv4 listing holds a route whose
//! encapsulation, or a next hop's, names a program
//! (`listing::Route::annotated`), of any type and on any device, a
//! device-less route among them, and rests on no other member of such a
//! route. A host that holds an IPv4 route with a program therefore binds no
//! ENI until that route is gone. The tool prints that object from
//! iproute2 6.3.0 on; under 6.2.0 it prints the string `encap` with the
//! encapsulation's members among the route's own. The closed form takes
//! each member name once in an object. The `dst` of an `mpls`, `ip` or
//! `ip6` encapsulation repeats the `dst` of a route's object, and the
//! capture refuses the duplicate with `"ip"`. In an item of `nexthops`
//! the encapsulation supplies the only `dst`. Where the member names of
//! each object are distinct, a string `encap` reaches the route's row,
//! and the capture refuses
//! a listing that holds one with `"routes"`, on whatever device the route
//! stands. It also refuses with `"routes"`
//! for a device-less route of the main or local table, or of a table a
//! policy rule reads before the main table, that the kernel's lookup of a
//! recorded gateway returns, for a policy rule that ends that lookup before
//! the main table, and for a rule listing in which no rule reads the main
//! table for that gateway (see `Reach`). A route of the IPv4 listing with
//! a member that holds white space, ASCII or not, or no character refuses,
//! on whatever device it stands, since a record would hold that member as
//! another count of words (`written`). The capture reads the device's IPv4 addresses and its
//! names from the JSON of the device's address listing, in the binder's
//! closed form (`listing`), where a label and an alias are each one
//! string. `ip` prints a rule's device name as it stands in the lines of
//! a rule listing, and the words behind a newline in one print on a line of
//! their own. The program of a capture that prints lines lists the IPv4
//! rules alone, and a line of its output that no index leads refuses
//! with `"text"`. An alternative name of the device that holds a line feed
//! refuses with `"text"` as well, since a rule that selects by it prints
//! over two lines and an index can lead the second, and so does one that
//! holds no word, since a rule that selects by it holds no word of it. The listing by device prints no route's device, and a route of it
//! that names one is outside its form and refuses with `"routes"`. `ip` looks the word `all` of `table all` up among the
//! host's table names before it reads it as every table, and on a host
//! whose names file gives a table that name it lists that one table.
//! Under `-details` a listing of every table holds the member `table` on
//! each route and a listing of one table on none: a route without the
//! member refuses with `"tables"`, in either family and in either IPv4
//! listing. For a listing that holds a route the member already shows
//! that the listing is of every table. The witness of a route outside the
//! main table is kept from the printed read all the same, in members: the
//! capture takes its IPv4 route listings as of every table only where one
//! route of either, with no encapsulation, stands outside the main table,
//! as the local-table entries of an address do, and refuses with
//! `"tables"` where none does, behind every refusal of what the listings
//! hold. The IPv6 program looks
//! the word up on its own, in names files it reads on its own, so the
//! witness of the IPv4 listings says nothing of the IPv6 listing, whose
//! witness refuses a
//! namespace with an IPv6 address whose IPv6 routes all stand in the main
//! table. Where
//! the network namespace holds an IPv6 address, whose local-table entry a
//! listing of every table holds, the capture refuses with
//! `"tables"` where no route of the IPv6 listing stands in another table
//! than main. A namespace with no IPv6 address can hold an IPv6 route all
//! the same: a device that is up with IPv6 enabled can take one, and
//! holds the kernel's `multicast ff00::/8` in the local table once its
//! link is ready. On a host with
//! IPv6 the capture therefore reads, behind its programs' end, the
//! kernel's own listing of the routes of every IPv6 table, `ipv6_route`
//! (see `settled_table`), which no table's name narrows and which rests
//! on the state of no one device, on each capture that no refusal ahead
//! of that read ends. It is the capture's
//! second view of the device's IPv6 routes: the tool's listing can lack
//! a route with no change on the host, since the kernel's dump prints
//! the siblings of a multipath route as one record and goes on behind
//! the last of them, past a route that stands between two of them, and
//! the kernel's own listing prints each route as a line of its own. A
//! line of that listing on the device that is none of the kernel's own
//! entries for it (see `kernel_line6`) refuses with `"routes"`, as a
//! line outside the listing's form of ten fields does. The listing
//! prints no table and no protocol, so a line in an entry's shape may
//! be a route of another table: the capture admits no more lines of an
//! entry than the tool's listing holds routes of it, and a line beyond
//! them refuses with `"routes"` as well. The listing names one device
//! a line, and the capture takes a line for the device's by that name.
//! It prints a route through a nexthop group, whose hops can stand on
//! several devices, on one line under the device of the group's first
//! hop: a run on Linux 6.1.193 with iproute2 6.10.0 shows it, on that
//! one kernel. A route through a group whose hop on the device is a
//! later one, at a place that the tool's dump skips, is therefore seen
//! by neither view. The capture then admits the device, and the group
//! loses its member on it, as stated below for a group that spans
//! devices. A listing that
//! cannot be read, of which no two readings under a still census agree,
//! or that is larger than the bound of a mount table refuses with
//! `"ipv6_route"`, with a witness in the tool's listing and with none. Where the IPv6
//! listing holds no witness and the namespace no address, that listing
//! also decides whether the witness is asked: where it holds a route,
//! the capture refuses with `"tables"`, as beside an
//! address, unless a line of it refuses with `"routes"`, which is
//! judged first; where it holds nothing but the entries the kernel lists for
//! the roots of its tables (see `null_entry6`), the namespace holds no IPv6 route for
//! a listing to have left out, and the capture asks no witness of the
//! IPv6 listing. A namespace with no IPv6 address
//! that holds an IPv6 route and none outside the main table therefore
//! refuses beside a listing of every table, as a namespace does whose only
//! IPv6 addresses hold no local-table entry and whose listing holds no
//! other route outside the main table. The capture drops what the kernel derives: the `secondary` and `dynamic`
//! flags, the lifetimes of the members `valid_life_time` and
//! `preferred_life_time`, which replay renews
//! to forever, the `linkdown` and `dead` route flags, the local table's
//! `proto kernel` entries of the device's local and broadcast addresses, and
//! the kernel's own IPv6 entries: `fe80::/64` and the `local` entry of its
//! one link-local address, and `multicast ff00::/8`, which a device whose
//! link is up and ready with IPv6 enabled holds with or without an
//! address. It refuses every other member of an
//! address, including another scope, any label other than the device's name,
//! a peer's `address` and `deprecated`, any other route of the device in either family,
//! an IPv4 rule that holds, as a word behind its priority, the device's
//! name, a word of an altname or one of its IPv4 addresses, a rule of
//! either family whose `iif` or `oif` is, whole, the device's name or an
//! altname, an IPv6 rule
//! whose `src` or `dst` is its link-local address, a rule of either
//! family of the
//! host whose `iif` or `oif` the kernel does not mark as detached and no
//! link of the link listing of the rule's own `ip` process holds as a
//! name (`unheld`), which
//! may select the device by a name it has lost, and any IPv6 address beyond one link-local
//! address, in the kernel's address table or, as a second view of the
//! device's addresses, among the `inet6` objects of its address listing,
//! where an address the table did not give refuses whatever its state. The
//! capture reads the host's IPv4 rules twice, in two processes at two
//! instants. The printed lines of its IPv4 program are read for their
//! words: against
//! the device's name, each word of each altname and each of its IPv4
//! addresses, alone or ahead of a prefix length. A printed line shows
//! neither a rule's name whole, since a name with white space prints as
//! several words, nor what the rule is attached to, since the kernel's
//! mark of a detached name is a word that a name can spell. So the
//! capture lists the IPv4 rules a second time as JSON, beside the host's
//! links in one process (`IP_RULES4`), on a host with IPv6 and on one
//! without, and judges each rule of that listing as it judges an IPv6
//! rule: by the name it selects by, whole, and by the links of its own
//! process. The lookup of each recorded gateway (`Reach`) reads the rules
//! of that listing, whose tables are numbers as the routes' are. No judgment rests on the agreement of the two listings: each
//! reads one of them, and a rule that arrives between them is to each
//! judgment a rule that came ahead of its listing or behind it. The
//! kernel resolves the name a rule selects by to a device's index when
//! the rule is made and matches by that index from then on, so a rule
//! made by an altname still selects its device once the name is taken
//! off: it lists with no mark, under a name that no link holds. A host
//! that holds such a rule, for whatever device, binds no ENI until the
//! rule is removed or a device carries the name again, since the bind
//! would detach the rule and no release attaches it again. A rule whose
//! name another device holds by now is admitted, also where the kernel
//! still has it attached to this device: no listing shows the index a
//! rule is attached to. A host forwarding IPv6 holds the kernel's `anycast fe80::` entry
//! in the local table, so the capture returns `"routes"`. A
//! route through a nexthop object, `nhid N`, refuses in either family
//! where a listing shows it on the device, in a next hop on it, or with
//! neither a device nor a next hop, since
//! `route replace` needs the object, which the kernel removes with the
//! device or, where it is a group that spans devices, leaves without
//! its member on the device; one with no next hop on the device stays
//! where it names another device, or where it names no device of its
//! own and lists next hops on other devices.
//! An IPv4 route of a type that belongs to no device is judged by its
//! own line instead: through an object it refuses where the line names
//! no device or names this one, whatever its next hops, and stays where
//! it names another. The capture supports Linux 5.14 and later: an earlier kernel
//! also derives a `broadcast` entry for a prefix's network address, so the
//! capture returns `"routes"`. The capture finishes its five `ip` programs
//! ahead of its first judgment of any listing, so each of its answers
//! behind their feed waits for the five finishes, inside each program's
//! bounds. A refusal ahead of the feed leaves the five programs to their
//! drops. The drop of the IPv6 program, that of the program of the links
//! and the IPv4 rules and that of the address listing
//! each kills a listing run of the system kernel, for each of the first
//! two
//! the first run of its settled listing run, and awaits its reap for up
//! to the tool runner's cleanup bound; the program of the printed IPv4
//! rules and the program of the IPv4 routes, which take one
//! command a process, have started none by then, and no further run has
//! started. Where a route of the device holds metrics the capture runs a
//! sixth program, the route dump (`IP_SAVE`), for the lock of those
//! metrics, which the tool's JSON holds in no member, and holds each
//! metric's value of the listing against the dump's: it starts that
//! program where it feeds and finishes it, so no return leaves it to its
//! drop. Each of the four programs that list routes and rules, and the
//! dump,
//! is a settled listing run (`Kernel::start_settled_listing`): the
//! kernel flags no listing of routes or of rules whose table changed
//! between two of its replies, so the capture runs each of them again
//! until two runs that count agree, with no run that counts between them,
//! and hold each line or element of the runs before
//! them, six runs at the most that share the first run's deadline for
//! their input, output and exit waits, and refuses with `"ip"` where
//! none do. Every run of the two IPv4 programs, of the dump and of the program of the
//! links and the IPv4 rules counts, and a run of the IPv6
//! program counts under the census below. Two runs that agree and lack a
//! route that a run before them printed, which a route that leaves a
//! table between two runs of the capture is, do not settle the read: it
//! runs on, and fails where no two later runs agree and hold that route
//! inside the six. A route that left ahead of every run's listing of it
//! stands in no run, so no later run has to hold it; the deletion of such
//! an IPv6 route can still move the census below and keep a run from
//! counting. No one change of a table hides a route from both of those
//! runs, and two listings that agree are no snapshot of a table
//! (`HostRoutes` states what they can still leave
//! out). On a host with IPv6 the capture also holds the runs of its IPv6
//! program to the census of the IPv6 route tables (`Host::shown_census`),
//! four of the seven counts of `route_census`, which
//! it reads ahead of the first run and behind each run, on the calling
//! thread and under no bound of the runs': the kernel begins
//! a listing of those tables again at the root once the tree changed
//! between two of its replies and passes over as many of the tree's nodes
//! that hold routes as it had finished,
//! so two runs can each lose a route that stood throughout and agree, and
//! each such loss has a deletion ahead of it, which the census counts. The
//! three counts that census leaves out move with traffic while no route
//! is deleted. The kernel's own files, `ipv6_route` and `if_inet6`, are
//! read under all seven (`settled_table`): the listing of `ipv6_route`
//! can pass over a record with no route deleted. A
//! run the census moved across does not count toward the agreement, its
//! elements still bind the answer, and it costs one further run of the six;
//! a reading of the census that fails around those runs refuses with
//! `"ip"`, behind the resolution's `"ipv6_route"` and the capture's
//! `"addresses"`, which a host whose census cannot be read at all meets
//! first. The fifth program,
//! the address listing, lists no route and no
//! rule: it is a plain listing run (`Kernel::start_listing`), read once. Its
//! refusals keep their order among themselves; a resolution of the ENI
//! that counts the capture inside its deadline answers `"deadline"` ahead
//! of the capture's refusal where a program runs past that deadline.
//!
//! Release replays `NetState` alone: the MTU, the link state, each recorded
//! address through `addr replace` and each recorded main-table route,
//! through `route replace` unless a route that is not the device's holds
//! its key at the release (below), host-scope routes first, then link-scope routes
//! and every other route with no gateway, then the rest, so each gateway's
//! route precedes the routes through it. Between the addresses and the
//! routes it reads the host's IPv4 routes (see `HostRoutes`), because the
//! kernel appends an address's prefix route behind a route another device
//! holds under the same destination, type of service and metric, refuses
//! with `EEXIST` a replace whose exact match stands behind another route of
//! that key, and writes a replace with no exact match over the first route
//! of the key. A recorded route whose key a route that is not the device's
//! holds at the release gets no command where the device's own listing
//! holds it in its recorded words, and `route append` where it does not,
//! which adds it behind the other route; a record holds no order among the
//! routes of one key. A record holds a value by its number or by the name
//! `ip` has built in, and that listing holds it under the name the host's
//! names files give it: where the device's listing holds a route to the
//! recorded destination under such a name, the release asks the device's
//! listing once more by numbers (`IP_SHOW_NUMBERS`), and the recorded
//! route gets no command where that listing holds it
//! (`HostRoutes::asks_numbers`). The read records nothing and admits no state of the
//! device. It refuses the states `HostRoutes` lists, whatever the record
//! holds, and its release then fails at its `network` step: a record with
//! no route is spared the judgment of the tables alone, and not the read. A
//! route another device gains between the read and a route's command is not
//! seen, and neither is a route that stood through the read while every
//! run of it left the route out, as each listing of several
//! replies can while the route table changes under it. The read's `ip`
//! processes take one command each and no batch, so each listing is a
//! strict one, which walks no cached exception of a route, and leaves a
//! route that stood throughout out only behind a write to the table; a route's command
//! can still fail on such a
//! route or write over it (`HostRoutes` lists what the read does not see).
//! The kernel derives the returned device's other
//! entries from those addresses and the host's IPv6 settings at release:
//! the prefix route of the first address of each network and prefix length
//! unless that address holds `noprefixroute` or the network lies in
//! 0.0.0.0/8, the local table's entries, and the IPv6 link-local address
//! with its routes. The
//! capture admits each derived entry by its shape (`derived_entry`) and admits a
//! device that holds any subset of them. A link-local address assigned by
//! hand, or a derived entry deleted before the bind, is replaced by the
//! kernel's own on the returned device.
//!
//! A device with a master refuses with `"master"`. A device that another
//! device of its network namespace is stacked on, which sysfs links from the
//! device's directory as `upper_<name>`, refuses with `"upper"`: the kernel
//! removes a VLAN, a macvlan, a MACsec device and a VXLAN device with the
//! device beneath it, with their addresses and routes, and release replays
//! the state of the ENI's device alone. Sysfs holds an `upper_<name>` link
//! only between two devices of one network namespace. The capture therefore
//! admits a device whose upper device resides in another network namespace,
//! such as a macvlan moved into a container, and the kernel removes that
//! upper device with the ENI's device. The bind removes the
//! device with the rest of its state: the link's `alias`, `group` and
//! `qlen`, its altnames, nexthop objects that name the device, neighbor
//! entries, queueing disciplines and device sysctls. The capture admits
//! the device whatever that state is, and the returned device starts from
//! the kernel's defaults for it. A nexthop group that spans devices keeps
//! its other members and loses the one on this device.

use std::fs;
use std::io::{self, Read as _};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use super::host::{Census, Host, Kernel, MOUNT_TABLE_BYTES, Started, SysfsKernel, batch};
use super::identity::Mounts;
use super::listing;
use super::metadata::Metadata;
use super::names::{self, NamesRefusal};
use super::saved;

/// The ENA PCI vendor and device IDs the pinned driver probes.
pub(crate) const ENA_PCI: [(u16, u16); 2] = [(0x1d0f, 0xec20), (0x1d0f, 0xec21)];
pub(crate) const ENA_DRIVER: &str = "ena";
/// `ip IP_SHOW <command>` prints one show command's output, one entry
/// per line. The program holds no `-batch`: a settled listing run starts
/// it once for each command of its input, the command's words behind
/// these ([`Kernel::start_settled_listing`]), since `ip` asks the kernel
/// for a strict route listing, which walks no cached exception of a
/// route, only where it runs one command of its arguments. A capture
/// feeds the run the host's IPv4 rules alone ([`RULES`]), whose printed
/// lines it reads for their words; a
/// release's route read feeds it
/// [`HostRoutes::shows`], which asks for its route listings ahead of
/// every listing that prints a text as it stands, and the run's output is
/// the listings in that order. Each listing has to itself the 1 MiB a
/// tool's run may print.
pub(crate) const IP_SHOW: [&str; 2] = ["-4", "-o"];
/// `ip IP_SHOW_NUMBERS <command>` prints the listing of `ip IP_SHOW` with
/// each protocol, scope, table and realm as its number and each type of
/// service as `0x` and two hexadecimal digits, whatever name the host's
/// names files give the value. A release runs it, fed
/// [`HostRoutes::shows_own`], only where a recorded route may stand on
/// the ENI under such a name ([`HostRoutes::asks_numbers`]).
pub(crate) const IP_SHOW_NUMBERS: [&str; 3] = ["-4", "-o", "-N"];
/// The command a capture feeds `ip IP_SHOW`: the host's IPv4 rules.
const RULES: &str = "rule show\n";
/// `ip IP_ROUTES4 <command>` prints the JSON array of each of the two
/// listings a capture feeds it, every IPv4 route of the host and then
/// the routes of the device ([`Host::net_state_pass`]), read in
/// the closed form of [`listing`]. The options are those of [`IP_SHOW6`]
/// but for the family and the batch, so a route's type, table, protocol
/// and scope print as numbers, its type of service as `0x` and two
/// hexadecimal digits and its realms as numbers, and no name of a host's
/// file stands in a member the capture decides from. The program holds no
/// `-batch`, as `ip IP_SHOW` holds none and for its reason: the listing
/// is a strict one, which a batch's is not
/// ([`Kernel::start_settled_listing`]). Its process therefore lists no
/// link, and a route's device is the link of that name in the link array
/// of `ip IP_RULES4` ([`SHOWS4`]), another process of the same capture: a
/// device that is renamed, that leaves or that arrives between the two
/// moves the host's count of uevents, under which the capture returns no
/// state ([`Host::net_state_from`]). Each array has a standard-output
/// bound of its own ([`ROUTES4_STDOUT`]), under which each set of routes
/// fits whose printed listing fits the megabyte of a tool's run; a host
/// whose listing prints more refuses each bind with `ip`.
const IP_ROUTES4: [&str; 4] = ["-4", "-json", "-details", "-N"];
/// The standard-output bound of each route listing of `ip IP_ROUTES4` and
/// of the route dump of `ip IP_SAVE`, in the place of the megabyte of a
/// tool's run. Among the routes a capture admits, the object that
/// `print_route` of iproute2 6.2.0 to 6.10.0 prints under
/// `-json -details -N` is longest against the route's printed line for
/// a route of another device through a resilient nexthop group of one
/// member, whose group the details print as the member `nh_info`: its
/// line, `1.1.1.1 nhid 2 \` and a tab, `nexthop dev a weight 2 ` and a
/// line feed, is 41 bytes, and its object with its comma is at most 408
/// at 6.10.0 and 366 at 6.2.0, so a megabyte of printed lines is at most
/// 9.96 megabytes of objects, which ten hold. A route's message in the
/// dump is at most 52 bytes for a line of 15, `1.1.1.1 dev a ` and a
/// line feed, so the dump of those routes stays under four megabytes and
/// inside the same bound.
const ROUTES4_STDOUT: usize = 10 << 20;
/// The two listings a capture feeds `ip IP_ROUTES4`, each the words of
/// one command: the complete listing of every table, and that listing
/// by the device, which the capture's own device name follows. Whose
/// route a route is rests on the complete listing, on its `dev` and on
/// each next hop's. The listing by device is a check and never the
/// source: no listing by device is taken as the whole of a device's
/// routes, and the capture refuses where the two disagree on them.
const ROUTES4: [&str; 4] = ["route", "show", "table", "all"];
const ROUTES4_BY: [&str; 5] = ["route", "show", "table", "all", "dev"];
/// `ip IP_SAVE <command>` writes the route dump of the one command a
/// capture feeds it ([`SAVES`]): the kernel's own messages of every IPv4
/// route of the host ([`saved`]). A capture runs it only where a route
/// of the device holds the member `metrics`, whose lock the JSON of
/// `ip IP_ROUTES4` holds in no member, takes the lock of that route
/// from it, and refuses where the route's metrics there are not the
/// listing's. The program holds no `-batch`, so its listing is a strict
/// one, as that of `ip IP_ROUTES4` is.
const IP_SAVE: [&str; 1] = ["-4"];
/// The command a capture feeds `ip IP_SAVE`.
const SAVES: &str = "route save table all\n";
/// `ip IP_SHOW6` prints one JSON array for each command a capture feeds
/// it on a host with IPv6, each on a line of its own, read in the closed
/// form of [`listing`]: the host's links, every IPv6 route of the host and
/// the host's IPv6 rules ([`SHOWS6`]). Under `-details` the tool prints a
/// route's type, table, protocol and scope whatever they hold, and under
/// `-N` each as its number, so no name of a host's file stands in a member
/// the capture decides from. The three arrays share the 1 MiB a tool's
/// run may print: a link's object takes about 500 bytes of it and a
/// route's about 125, so about 8,000 IPv6 routes fit beside a few links,
/// and a host whose three listings print more refuses each bind with
/// `ip`. On a host without IPv6 the capture feeds it
/// no command. The
/// device's IPv6 addresses
/// come from the kernel's `if_inet6` table.
const IP_SHOW6: [&str; 6] = ["-6", "-json", "-details", "-N", "-batch", "-"];
/// The commands a capture feeds `ip IP_SHOW6`, one on a line. The links
/// stand first: the
/// tool names a route's device by the name its process first read for the
/// device's index, and the link listing ahead of the routes reads that
/// name for each device that stands when it runs, so each route's `dev`
/// is the `ifname` of its device in that listing. The complete listing is
/// asked alone: whose route a route is rests on its `dev` and on each next
/// hop's, and no listing by device is taken as the whole of a device's
/// routes. The three hold no word of a host, so the input is this text
/// as it stands. A settled listing run's compare (`compared` in
/// `host.rs`) tells the kind of each array by the first two words of the
/// line that asked for it.
pub(super) const SHOWS6: &str = "link show\nroute show table all\nrule show\n";
/// `ip IP_RULES4` prints one JSON array for each of the two commands a
/// capture feeds it ([`SHOWS4`]), each on a line of its own, read in the
/// closed form of [`listing`]: the host's links and the host's IPv4
/// rules, on a host with IPv6 and on one without. It is the capture's
/// second listing of the IPv4 rules, beside the printed one of
/// `ip IP_SHOW`, and the one that says what a rule is attached to: the
/// tool prints the name a rule selects by as the one string of the
/// member `iif` or `oif`, and the kernel's mark of a detached name as a
/// member of its own, where a printed line gives the name as words, of
/// which a name with white space is several, and the mark as a word that
/// a name can spell. The two arrays come from one process, since each
/// rule is held to the links of its own process ([`unheld`],
/// [`selects`]) and a settled listing run compares and holds what one
/// run printed: a name that leaves its device between two runs makes
/// them differ. The program is a batch, so `ip` asks the kernel for
/// listings that are not strict. For the rules and for the links that
/// changes what the kernel checks of the request and nothing of what it
/// lists: a rule holds no cached exception. The options are those of
/// [`IP_SHOW6`] but for the family, so a rule's table prints as its
/// number and no name of a host's file stands in a member. The two
/// arrays share the 1 MiB a tool's run may print: a link's object takes
/// about 500 bytes of it and a rule's about 80, so about 2,000 links fit
/// beside a few rules, and a host whose two listings print more refuses
/// each bind with `ip`.
const IP_RULES4: [&str; 6] = ["-4", "-json", "-details", "-N", "-batch", "-"];
/// The commands a capture feeds `ip IP_RULES4`, one on a line: the links
/// ahead of the rules, as in [`SHOWS6`]. The two hold no word of a host,
/// so the input is this text as it stands.
pub(super) const SHOWS4: &str = "link show\nrule show\n";
/// The numbers `-N` prints for what the kernel's own IPv6 entries of a
/// device hold: the route types unicast, local and multicast, the local
/// table and the protocol of a route the kernel wrote.
const UNICAST: u32 = 1;
const LOCAL: u32 = 2;
const MULTICAST: u32 = 5;
const LOCAL_TABLE: u32 = 255;
const KERNEL: u32 = 2;
/// The protocol of a route added with no `proto` word, which `ip` lists
/// without one outside `-details`.
const BOOT: u32 = 3;
/// The word `ip` prints for each route type but unicast, by the number
/// `-N` prints for the type. The kernel holds no other type.
const TYPES: [(u32, &str); 10] = [
    (LOCAL, "local"),
    (3, "broadcast"),
    (4, "anycast"),
    (MULTICAST, "multicast"),
    (6, "blackhole"),
    (7, "unreachable"),
    (8, "prohibit"),
    (9, "throw"),
    (10, "nat"),
    (11, "xresolve"),
];
/// The members a route of the device may hold: those of the attributes
/// release replays, and `dev`, `table` and `flags`. A route of the
/// device with any other member refuses the capture.
const REPLAYED: [&str; 14] = [
    "type", "dst", "tos", "gateway", "via", "dev", "table", "protocol", "scope", "prefsrc",
    "metric", "flags", "flow", "metrics",
];
/// The number of the metric that holds a route's features.
const FEATURES: u32 = 12;
/// The number of the metric that holds a route's congestion control,
/// whose value is a name.
const CONGESTION: u32 = 16;
/// The bits of a route's features that the tool prints as a member of
/// their own: `ecn`, and `tcp_usec_ts` from 6.8.0 on.
const ECN: u32 = 1;
const TCP_USEC_TS: u32 = 1 << 4;
/// The metrics of a route: the word `ip` prints for each, the metric's
/// number, which is the place of its bit in the mask of a route's locked
/// metrics, and the names of the members the tool's JSON holds for it.
/// `print_rta_metrics` of iproute2 prints these and no other from 6.2.0
/// to 6.10.0, and `tcp_usec_ts` from 6.8.0 on.
const METRICS: [(&str, u32, &[&str]); 16] = [
    ("mtu", 2, &["mtu"]),
    ("window", 3, &["window"]),
    ("rtt", 4, &["rtt"]),
    ("rttvar", 5, &["rttvar"]),
    ("ssthresh", 6, &["ssthresh"]),
    ("cwnd", 7, &["cwnd"]),
    ("advmss", 8, &["advmss"]),
    ("reordering", 9, &["reordering"]),
    ("hoplimit", 10, &["hoplimit"]),
    ("initcwnd", 11, &["initcwnd"]),
    ("features", FEATURES, &["ecn", "tcp_usec_ts", "features"]),
    ("rto_min", 13, &["rto_min"]),
    ("initrwnd", 14, &["initrwnd"]),
    ("quickack", 15, &["quickack"]),
    ("congctl", 16, &["congestion"]),
    ("fastopen_no_cookie", 17, &["fastopen_no_cookie"]),
];
/// `ip IP_DEVICE` prints the JSON of the one listing a capture feeds it,
/// the device's address listing: the device's link object with its
/// addresses in the member `addr_info`, read in the closed form of
/// [`listing`]. `-N` prints an address's scope as its number. The
/// arguments hold no family word: under `-4` the tool leaves a device with
/// no IPv4 address out of the listing.
const IP_DEVICE: [&str; 5] = ["-json", "-details", "-N", "-batch", "-"];
/// `ip IP_NEIGHBORS` prints one JSON array for each show command on its
/// standard input, each on a line of its own, which a neighbor read takes
/// in the closed form of [`listing`]. `-4` holds each listing to the IPv4
/// entries, and under `-N` the tool prints an entry's protocol as its
/// number and reads no names file of the host. A neighbor read starts
/// the program for each of its two listings with that listing's one
/// command, the proxy listing in two to six runs where it succeeds and
/// the ordinary listing in one, so each array of each run has to itself
/// the 1 MiB a tool's run may
/// print: the proxy listing with the proxy entries of other devices among
/// them, and the ordinary listing with the entries of addresses no peer
/// routes through. A reachable entry with its hardware address and no
/// flag or protocol member takes 69
/// to 77 bytes by the length of its address, so a table of about 13,600
/// to 15,000 such entries fits the ordinary listing, fewer where entries
/// hold more members. The ordinary listing names the ENI's device, so one
/// that prints more refuses each bind of that ENI with `neighbors`; the
/// proxy listing names no device, so one that prints more refuses each
/// bind of an ENI in the network namespace.
const IP_NEIGHBORS: [&str; 5] = ["-4", "-json", "-N", "-batch", "-"];
/// `ip IP_LOOKUPS` asks the kernel for one proxy entry with each command
/// on its standard input ([`without_proxy`]). `-force` makes the tool run
/// each command whatever became of those before it, so one run answers for
/// every hop of a read, and end with a failure where one of them failed.
/// The other options are those of [`IP_NEIGHBORS`], so an entry the kernel
/// finds prints as one of the proxy listing.
const IP_LOOKUPS: [&str; 6] = ["-4", "-json", "-N", "-force", "-batch", "-"];
/// What `ip` prints for a proxy entry the kernel answered with `ENOENT`:
/// the message the kernel sends with that answer, behind `Error: ` and
/// closed with a full stop by the tool. The kernel gives the message at
/// one place, `neigh_get` of `net/core/neighbour.c`, for this answer
/// alone, in the same words at 5.6, 5.10, 5.14, 6.1, 6.6, 6.12, 6.16 and
/// 6.18; an ordinary entry it does not find reads `Neighbour entry not
/// found`. An `ip` built with libmnl prints that message in the place of
/// the error's own text, and one built without it the error's text alone.
/// No other wording shows an entry absent: on a host whose kernel words
/// the message otherwise, or whose `ip` prints none, no hop is shown
/// absent and no bind of an ENI takes a MAC. A bind that resolves a next
/// hop refuses there with `neighbors`, or with `Neighbor` for a proxy
/// entry that a listing or a lookup shows.
const NO_PROXY_ENTRY: &str = "Error: Proxy neighbour entry not found.";
const IFF_UP: u32 = 1;
/// Listings of one table [`settled_table`] takes before it refuses, and
/// runs of one program a settled listing run takes
/// ([`Kernel::start_settled_listing`]).
pub(super) const TABLE_LISTINGS: usize = 6;
/// Passes over a device's sysfs entries and route tables [`Host::ena_function`] takes before it refuses.
const NAME_PASSES: u32 = 8;

/// The seven counts of `proc/thread-self/net/rt6_stats`, as the kernel prints them, the IPv6 tables' nodes and
/// routes among them. A route's deletion moves
/// `fib_rt_entries` and `fib_discarded_routes`, a count of 32 bits that each deletion raises and that wraps, and a
/// change to the tables' shape moves
/// `fib_nodes`. The third count, `fib_rt_alloc`, the fifth, `fib_rt_cache`, and the sixth, the destination entries
/// that live, move with traffic while no route is added or deleted: the kernel allocates a destination entry for
/// each neighbor-discovery message it sends, which a peer on the link can ask of it at will, and for each cached
/// exception it inserts, and `fib_rt_cache` counts the cached exceptions. The two readers hold different counts:
/// [`settled_table`] compares all seven around a listing of the kernel's own files, and [`Host::shown_census`]
/// hands the capture's IPv6 program the four that traffic leaves still.
///
/// # Errors
///
/// The error of a failed read, or `InvalidData` for a file other than seven hexadecimal counts.
fn route_census(net: &Path) -> io::Result<[u32; 7]> {
    let text = fs::read_to_string(net.join("rt6_stats"))?;
    let malformed = || io::Error::new(io::ErrorKind::InvalidData, "rt6_stats");
    let fields: Vec<&str> = text.split_whitespace().collect();
    let mut counts = [0; 7];
    if fields.len() != counts.len() {
        return Err(malformed());
    }
    for (count, field) in counts.iter_mut().zip(fields) {
        *count = u32::from_str_radix(field, 16).map_err(|_| malformed())?;
    }
    Ok(counts)
}

/// The text of `table`, `ipv6_route` or `if_inet6` under `proc/thread-self/net`, from two listings that agree, each between two
/// equal reads of [`route_census`], and each behind a call of `judged` of its own, which fails the read where the
/// table is not to be opened, as [`Host::shown_table`] judges the mounts ahead of each listing's open. Two
/// listings agree where their lines are equal, a line of ten fields, a route's of `ipv6_route`, without its
/// seventh field, the route's reference count, which use of the route moves with no change of the table; the
/// later listing's text is returned as the kernel printed it. A listing is read to `MOUNT_TABLE_BYTES`, the
/// bound of a mount table, and a larger one fails the read. The kernel resumes either listing at each `read` call by a count of the records
/// it has returned, over the whole route table or within one bucket of the address table, so a record deleted
/// between two calls keeps a later record, present throughout, out of the listing, in the route table at any size
/// above one call's page and in the address table wherever a call ends, and one added lists a record twice. An
/// address that leaves or arrives takes its local route with it, which moves the census. The census is all seven
/// counts, for both tables. The route table's listing keeps no count of the nodes it has returned, so where the
/// serial of a table's root is renewed inside one `read` call it begins again at the first node that call
/// returned: it returns records twice, its count of records runs ahead, and the next call passes over records it
/// never returned. A cached exception's insert renews that serial with no route added or deleted, and the third
/// count, `fib_rt_alloc`, is the one count that moves at every such insert, also where the exception replaces
/// another. The kernel updates its
/// counts apart from the tables its listings walk, so a listing under a still census can still have lost a record;
/// two such listings that lost the same record would each have raced a change, and the answer takes at most
/// `TABLE_LISTINGS` listings, else refuses.
///
/// # Errors
///
/// The error of opening the table, `NotFound` for a host without IPv6 included, and the error of `judged`.
/// Otherwise an error of another kind
/// when a read fails, a listing is larger than its bound, `rt6_stats` is missing or malformed, or no two listings under a still census agreed.
fn settled_table(
    net: &Path,
    table: &str,
    judged: impl Fn() -> io::Result<()>,
) -> io::Result<String> {
    // Once the table opens, a missing census is a failure to verify, not a host without IPv6.
    let census = || route_census(net).map_err(|error| io::Error::other(error.to_string()));
    // A line of ten fields is a route's, and counts without its seventh, the route's reference count.
    fn counted(line: &str) -> Vec<&str> {
        let mut fields: Vec<&str> = line.split_ascii_whitespace().collect();
        match fields.len() {
            10 => drop(fields.remove(6)),
            _ => fields = vec![line],
        }
        fields
    }
    let mut still: Option<String> = None;
    for _ in 0..TABLE_LISTINGS {
        judged()?;
        // The kernel starts the listing at the first `read`, so the open may precede the census.
        let listing = fs::File::open(net.join(table))?;
        let before = census()?;
        let mut text = String::new();
        listing
            .take(MOUNT_TABLE_BYTES + 1)
            .read_to_string(&mut text)?;
        if u64::try_from(text.len()).is_ok_and(|read| read > MOUNT_TABLE_BYTES) {
            return Err(io::Error::other(
                "the table is larger than the bound of a listing",
            ));
        }
        if census()? != before {
            continue;
        }
        let agrees = |still: &String| still.lines().map(counted).eq(text.lines().map(counted));
        if still.as_ref().is_some_and(agrees) {
            return Ok(text);
        }
        still = Some(text);
    }
    Err(io::Error::other(
        "no two listings of the table under a still census agreed",
    ))
}

/// Whether `line` of `ipv6_route` under `proc/thread-self/net` reads as the entry the kernel keeps at the root of
/// an IPv6 table and lists with the table's routes while the table holds no route to `::/0`: the destination
/// `::/0` from no source at the metric
/// `ffffffff` with the flags `00200200`, those of a reject route with no next hop. A line holds ten fields, in
/// this order: the destination and its prefix length, the source and its prefix length, the next hop, the
/// metric, the reference count, a word the kernel prints as zero, the flags and the device. Beside that entry
/// the kernel
/// gives those flags to a route it holds as a reject route, whose next hop it puts on the loopback device. A
/// reject route to `::/0` with no source at that metric, which a caller wrote, therefore lists in the root's
/// words, word for word: it stands on the loopback device, is no route of an ENI, and the capture asks nothing
/// for it, so a bind leaves it where it stands.
fn null_entry6(line: &str) -> bool {
    let fields: Vec<&str> = line.split_ascii_whitespace().collect();
    fields.len() == 10
        && fields[0].len() == 32
        && fields[0].bytes().all(|digit| digit == b'0')
        && fields[1] == "00"
        && fields[2] == fields[0]
        && fields[3] == "00"
        && fields[5] == "ffffffff"
        && fields[8] == "00200200"
}

/// The lines of `table`, a listing of `ipv6_route` under `proc/thread-self/net`, each as its ten fields in the
/// order [`null_entry6`] names, cut at ASCII white space; `None` where a line holds another count of fields, which
/// no reader of the table takes for a route or for none.
fn table6(table: &str) -> Option<Vec<[&str; 10]>> {
    (table.lines())
        .map(|line| {
            // Ten fields are taken and an eleventh is asked for, so a line of any length costs no
            // collection of its words.
            let mut fields = line.split_ascii_whitespace();
            let mut row = [""; 10];
            for field in &mut row {
                *field = fields.next()?;
            }
            fields.next().is_none().then_some(row)
        })
        .collect()
}

/// Which entry the kernel keeps of its own for the device `line`, a line of `ipv6_route` on the device, reads
/// as, by its place among the entries [`kernel_entry6`] admits in the tool's listing, or `None` where it reads
/// as none: `fe80::/64` at the metric 256 with the flags
/// `00000001`, beside a link-local address; the device's one link-local address `link_local`, whole, at the metric
/// 0 with the flags `80200001`, those of a local entry; and `ff00::/8` at the metric 256 with the flags
/// `00000001`. Each has no source and no next hop. The line holds no protocol and no table, so the check holds a
/// line to the shape of an entry the kernel makes again on the returned device; it does not show who wrote the
/// route, and a route of another table in that shape reads as the entry. The capture therefore admits no more
/// lines of one entry than the tool's listing holds routes of it, whose table and protocol that listing gives.
fn kernel_line6(line: &[&str; 10], link_local: Option<Ipv6Addr>) -> Option<usize> {
    let [
        destination,
        length,
        source,
        source_length,
        hop,
        metric,
        _,
        _,
        flags,
        _,
    ] = *line;
    let none = |address: &str| address.len() == 32 && address.bytes().all(|digit| digit == b'0');
    let own = |address: &str| {
        let address = u128::from_str_radix(address, 16).ok().map(Ipv6Addr::from);
        address.is_some() && address == link_local
    };
    let entry = match (destination, length, metric, flags) {
        ("fe800000000000000000000000000000", "40", "00000100", "00000001") => link_local.map(|_| 0),
        (address, "80", "00000000", "80200001") => {
            (address.len() == 32 && own(address)).then_some(1)
        }
        ("ff000000000000000000000000000000", "08", "00000100", "00000001") => Some(2),
        _ => None,
    };
    entry.filter(|_| none(source) && source_length == "00" && none(hop))
}

/// The `if_inet6` scope bits of host, link and site addresses. An address
/// with all three bits clear has global scope.
const IPV6_LOCAL_SCOPES: u32 = 0x10 | 0x20 | 0x40;
/// The `if_inet6` scope of a link-local address.
const IPV6_LINK_SCOPE: u32 = 0x20;
/// Rounds of solicitations an unresolved next hop gets before `next_hops`
/// refuses it.
const SOLICITS: u32 = 5;
/// The most interfaces a metadata listing may name.
pub(crate) const LISTING_LIMIT: usize = 128;
const REQUESTS_AT_ONCE: usize = 1 + 32 + 5;
/// The time an ENI resolution may take on the kernel's monotonic clock: a
/// round of metadata requests that ends past it refuses the resolution, so
/// a refused resolution has run at most this long plus one round, `during`
/// included.
pub(crate) const DISCOVERY_LIMIT: Duration = Duration::from_secs(15);
/// When each round reads the neighbor table again, by time since its
/// solicitations went out: the earliest instant at which a read feeds its
/// listings, the proxy listing first and the ordinary one right behind
/// it, with the lookup of the hops' proxy entries behind both. A read whose
/// instant the reads before it ran past feeds at once. A
/// round that leaves a hop unresolved ends when its last read finishes,
/// no earlier than the last offset. A hop that answers before the first
/// offset resolves at that read.
/// A hop that never answers is refused after at least 5 s.
const READS: [Duration; 4] = [
    Duration::from_millis(1),
    Duration::from_millis(10),
    Duration::from_millis(100),
    Duration::from_millis(1000),
];

/// The `ip IP_SHOW`, `ip IP_ROUTES4`, `ip IP_SHOW6`, `ip IP_RULES4` and
/// `ip IP_DEVICE` programs a network read feeds and finishes. The first
/// four, which list routes and rules,
/// are each a settled listing run
/// ([`Kernel::start_settled_listing`]): a listing beside which `ip` wrote
/// to its standard error fails its run, a listing of which no two runs
/// that count, with no run that counts between them, agree and hold each
/// line or element of the runs before them fails it as
/// well, and the read refuses as
/// it refuses a failed run. The kernel flags no listing of routes or of
/// rules whose table changed between two of its replies, so each of the
/// four programs
/// is run again until two such runs agree and hold each line or element of the
/// runs before them. Two runs that agree and lack a route that a run
/// before them printed, as a route that leaves a table between two runs
/// of its program is, do not settle the read, which refuses with `"ip"`
/// where no two later runs agree and hold that route inside its bound. A
/// route that left ahead of every run's listing of it stands in no run,
/// so no later run has to hold it; the deletion of such an IPv6 route can
/// still move the census and keep a run from counting. Every run of the
/// two IPv4 programs that take one command a process counts. A run of the IPv6 program counts toward that agreement only under
/// a still census of the IPv6 route tables ([`Host::shown_census`]), which the
/// read takes ahead of the first run and behind each run, as it takes
/// one of all seven counts around each listing of the address table: two runs that each lost
/// the same IPv6 route to a change of the tree between two replies
/// agree, and each stands across a deletion the census counts. The elements
/// of a run that does not count still bind the answer, and a reading of
/// the census that fails fails the run. The census counts no link, no rule and no IPv4
/// route, so it shows no lost link or rule; it still decides whether a run of the
/// IPv6 program counts, with that program's listings of links and of rules. The
/// listings of the two IPv4 programs and those of the program that lists the links and
/// the IPv4 rules as JSON are
/// settled by the agreement alone.
/// The fifth program, the address listing, lists no route and no rule: it
/// is a plain listing run ([`Kernel::start_listing`]), read once, and a
/// listing beside which `ip` wrote to its standard error fails its run.
pub(crate) struct IpShows<'k> {
    ip: Box<dyn Started + 'k>,
    routes4: Box<dyn Started + 'k>,
    /// The kernel the read starts its route dump on (`ip IP_SAVE`), at
    /// the place that needs it: a program that is started and not
    /// finished is left to its drop, so the dump is started, fed and
    /// finished in one expression, and a read that asks for none has
    /// started none.
    kernel: &'k dyn Kernel,
    ip6: Box<dyn Started + 'k>,
    rules4: Box<dyn Started + 'k>,
    device: Box<dyn Started + 'k>,
}

impl<'k> IpShows<'k> {
    /// Starts the IPv6 program, the program of the links and the IPv4
    /// rules and the address listing on `kernel`, the
    /// IPv6 program held to the route census of `host`'s network
    /// namespace ([`Host::shown_census`]), and takes the settled listing
    /// runs of the printed IPv4 rules and of the IPv4 routes, whose
    /// processes start at their finishes. The capture feeds and finishes
    /// the five on each pass.
    pub(crate) fn start(kernel: &'k dyn Kernel, host: &'k Host) -> io::Result<Self> {
        Ok(Self {
            ip: kernel.start_settled_listing("ip", &IP_SHOW, None)?,
            routes4: kernel.start_settled_listing_within("ip", &IP_ROUTES4, ROUTES4_STDOUT)?,
            kernel,
            ip6: kernel.start_settled_listing("ip", &IP_SHOW6, Some(host.shown_census()))?,
            rules4: kernel.start_settled_listing("ip", &IP_RULES4, None)?,
            device: kernel.start_listing("ip", &IP_DEVICE, None)?,
        })
    }
}

/// The interfaces the metadata listed and the MAC the ENI ID matched in one
/// resolution. A later resolution of the same ENI requests the listing, the
/// ID of each listed interface and the matched interface's fields at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sighting {
    listed: Vec<[u8; 6]>,
    mac: [u8; 6],
}

#[cfg(test)]
impl Sighting {
    /// A sighting of `listed` interfaces that matched `mac`.
    pub(crate) fn new(listed: Vec<[u8; 6]>, mac: [u8; 6]) -> Self {
        Self { listed, mac }
    }
}

/// The resolved dataplane ENI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eni {
    pub id: String,
    pub mac: [u8; 6],
    pub ipv4: Ipv4Addr,
    pub subnet: String,
    /// The subnet's network address and prefix length.
    pub cidr: (Ipv4Addr, u8),
    pub device_number: u32,
    pub network_card: u32,
    /// The kernel's network device for the ENI, and its PCI address.
    pub netdev: String,
    pub bdf: String,
}

/// The kernel network state of the ENI's device, which release restores:
/// its MTU, its administrative link state, its IPv4 addresses and its
/// main-table IPv4 routes. The capture admits only the module's restoration
/// domain. A bind uses `same_configuration` to compare addresses in listed
/// order and routes as a multiset. Release replays a record as it
/// stands, whatever the admission rule a later binder applies: that holds for
/// the captured addresses and routes, and not for a record that the mappings
/// read refuses, which no release replays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetState {
    /// The device's MTU, as the kernel reports it.
    pub mtu: NonZeroU32,
    pub up: bool,
    /// IPv4 addresses with their prefix, their `brd` broadcast address when
    /// they have one, and the `metric` and `noprefixroute` that shape their
    /// prefix route, `10.0.1.5/24 brd 10.0.1.255 metric 1003`. Replay assigns
    /// each address with a forever lifetime.
    pub addresses: Vec<String>,
    /// Main-table IPv4 routes through the device, as `ip route` prints them
    /// without the device and without state flags the kernel derives, in
    /// listed order. Release replays them by scope: host, then link, then
    /// the others.
    pub routes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EniClass {
    pub listed: Vec<String>,
    pub whole: bool,
}

/// `EniClasses` holds what one capture read of a device's main-table default routes, of its routes in other
/// tables and of the rules that name it. `Default` represents each class as empty with `whole` set to `false`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EniClasses {
    /// The device's `default` routes of the main table, of either family.
    pub defaults: EniClass,
    pub tables: EniClass,
    /// The rules of either family that name the device, one of its altnames or one of its addresses, and the
    /// rules of either family attached to a name that no link of the link listing of their own `ip` process
    /// holds. An IPv4 rule that names the device by a word stands as its printed line, and one that only its
    /// JSON listing shows, as an IPv6 rule does, by its members.
    pub rules: EniClass,
}

#[derive(Debug, Default)]
pub(crate) struct Listings {
    output: Option<String>,
    routes4: Option<String>,
    output6: Option<String>,
    rules4: Option<String>,
    device: Option<String>,
    netdev: String,
    link_local: Option<Ipv6Addr>,
    listed6: bool,
}

impl Listings {
    pub(crate) fn classes(&self) -> EniClasses {
        #[cfg(test)]
        super::replay_control::act_ahead_of("classesRead");
        let netdev = self.netdev.as_str();
        let mut classes = EniClasses::default();
        let device = (self.device.as_deref()).and_then(|output| addressed(output, netdev).ok());
        let (mut assigned, mut selected, mut rules) = (Vec::new(), Vec::new(), Vec::new());
        for address in device.iter().flat_map(|device| &device.addresses) {
            assigned.extend(Assigned::read(address));
            selected.extend(address.split('/').next());
        }
        // A line of the printed IPv4 rule listing that no index leads is no rule's, and the
        // listing then stands for no rule.
        let mut led = false;
        if let Some(output) = self.output.as_deref() {
            let plain = output.is_ascii() && !output.as_bytes().contains(&0x0b);
            led = device.is_some();
            for line in lines(output) {
                match first_word(line, plain) {
                    None => {}
                    Some(first) if priority(first) => rules.push(line),
                    Some(_) => led = false,
                }
            }
            if !led {
                rules.clear();
            }
        }
        let whole = self.routes4(&mut classes, device.as_ref(), &assigned);
        let (whole6, ruled6, rules6) = self.classes6(&mut classes, device.as_ref());
        let whole = whole && whole6;
        let names = rule_names(
            netdev,
            device.as_ref().map_or(&[], |device| &device.altnames),
        );
        selected.sort_unstable();
        let own = |address: &str| selected.binary_search(&address).is_ok();
        let naming: Vec<String> = (rules.iter())
            .filter(|rule| names_device(rule, &names, own))
            .map(|rule| rule.split_ascii_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        let (ruled4, rules4) = self.classes4(device.as_ref(), &naming);
        classes.rules.whole = led && device.is_some() && ruled4 && ruled6;
        classes.rules.listed = (naming.into_iter()).chain(rules4).chain(rules6).collect();
        (classes.defaults.whole, classes.tables.whole) = (whole, whole);
        classes
    }

    /// The IPv4 rules that [`classes`](Self::classes) lists from the
    /// capture's JSON listing of the links and the IPv4 rules, beside the
    /// printed lines that name the device: each rule that selects the
    /// device by a name held whole ([`selects`]) or is attached to a name
    /// that no link of that listing holds ([`unheld`]), as the listing
    /// shows it member by member, and whether those rules were read
    /// whole. `device` is the device's address listing where it was read,
    /// which gives the device's interface index and its alternative
    /// names, and `printed` the printed lines the class lists, each with
    /// one space between two words: a rule that one of those lines shows
    /// ([`shows`]) stands in the class as that line and is not listed a
    /// second time. The two listings are two processes, so a rule of this
    /// listing that no listed line shows is listed by its members,
    /// whatever its name: the class then holds each rule that refused the
    /// capture, but for a rule that `shows` cannot tell from the rule of
    /// a listed line. Where the
    /// listing is outside the closed form or holds a rule outside its
    /// row, no rule is listed; where it holds a link outside its row or
    /// no link at the index, the rules read are listed all the same, by
    /// the address listing's names, and do not count as read whole.
    fn classes4(
        &self,
        device: Option<&listing::Addressed>,
        printed: &[String],
    ) -> (bool, Vec<String>) {
        let Some(Ok([links, rules])) = self.rules4.as_deref().map(listing::arrays) else {
            return (false, Vec::new());
        };
        let Ok(rules) = listing::rules(&rules) else {
            return (false, Vec::new());
        };
        let altnames = device.map_or(&[][..], |device| &device.altnames);
        let links = listing::links(&links).ok();
        let own = device
            .zip(links.as_deref())
            .and_then(|(device, links)| (links.iter()).find(|link| link.index == device.index));
        let listed = (rules.iter())
            .filter(|rule| {
                selects(rule, &self.netdev, altnames, own, None)
                    || links.as_deref().is_some_and(|links| unheld(rule, links))
            })
            .filter(|rule| !printed.iter().any(|line| shows(line, rule)))
            .map(listing::Rule::words);
        (own.is_some(), listed.collect())
    }

    /// The IPv6 half of [`classes`](Self::classes): the device's IPv6
    /// default routes of the main table and its IPv6 routes of other
    /// tables go into `classes`, each as the listing shows it member by
    /// member ([`listing::Route::words`]). The answer is whether those two
    /// classes were read whole, whether the IPv6 rules that name the
    /// device were, and those rules, none where the rule listing was not
    /// read. `device` is the device's address listing where it was read:
    /// it gives the device's interface index and its alternative names.
    /// The rules are held against those names and against the names of
    /// the link at that index in the IPv6 program's own link listing
    /// ([`selects`]), and a rule attached to a name that no link of that
    /// listing holds is listed with them ([`unheld`]). Where that listing is outside its row or holds no
    /// link at the index, the rules read are listed all the same, by the
    /// address listing's names, and neither they nor the route classes
    /// count as read whole.
    fn classes6(
        &self,
        classes: &mut EniClasses,
        device: Option<&listing::Addressed>,
    ) -> (bool, bool, Vec<String>) {
        let Some(output) = self.output6.as_deref() else {
            return (false, false, Vec::new());
        };
        // A host without IPv6 was fed no command and holds no IPv6 entry.
        if !self.listed6 {
            return (true, true, Vec::new());
        }
        let Ok([links, routes, rules]) = listing::arrays(output) else {
            return (false, false, Vec::new());
        };
        let altnames = device.map_or(&[][..], |device| &device.altnames);
        let links = listing::links(&links).ok();
        let own = device
            .zip(links.as_deref())
            .and_then(|(device, links)| (links.iter()).find(|link| link.index == device.index));
        let rules = listing::rules(&rules).ok().map(|rules| {
            (rules.iter())
                .filter(|rule| {
                    selects(rule, &self.netdev, altnames, own, self.link_local)
                        || links.as_deref().is_some_and(|links| unheld(rule, links))
                })
                .map(listing::Rule::words)
                .collect::<Vec<String>>()
        });
        let ruled = rules.is_some() && own.is_some();
        let rules = rules.unwrap_or_default();
        let (Some(device), Some(links), Some(_)) = (device, links.as_deref(), own) else {
            return (false, ruled, rules);
        };
        let Ok(routes) = listing::routes(&routes, links) else {
            return (false, ruled, rules);
        };
        // A listing no route shows to be of every table may be of one table: its entries stand
        // for no class.
        if routes.iter().all(|route| route.table == listing::MAIN) {
            return (false, ruled, rules);
        }
        let mut whole = true;
        for route in &routes {
            if route.device != Some(device.index) {
                whole &= !route.hops.contains(&device.index)
                    && (route.device.is_some() || !route.hops.is_empty());
                continue;
            }
            if kernel_entry6(route, self.link_local).is_some() {
                continue;
            }
            match (route.table, route.destination) {
                (listing::MAIN, "default") => classes.defaults.listed.push(route.words()),
                (listing::MAIN, _) => {}
                _ => classes.tables.listed.push(route.words()),
            }
        }
        (whole, ruled, rules)
    }

    /// The IPv4 routes of [`classes`](Self::classes): the device's IPv4
    /// default routes of the main table and its IPv4 routes of other
    /// tables that are none of the local-table entries the kernel derives
    /// from `assigned`, its addresses, go into `classes`, each as the
    /// listing shows it member by member ([`listing::Route::words`]). The
    /// answer is whether those two classes were read whole. `device` is
    /// the device's address listing where it was read, which gives the
    /// device's interface index. A route is the device's where its `dev`
    /// names the link at that index in the link listing of the program of
    /// the links and the IPv4 rules. Where the route listing or that link
    /// listing is outside the form, a link or a route stands outside its
    /// row, the link listing holds no link at the index, or no route
    /// without an encapsulation stands in another table than main, no
    /// route is listed and the classes do not count as read whole. They
    /// do not count as read whole either beside a route that names
    /// neither a device nor a next hop, a route with a next hop on the
    /// device, a route of the device through a nexthop object, a route
    /// with a program's annotation, a
    /// device-less route through one that names no other device, and a
    /// listing by device that is outside the form or disagrees with the
    /// complete listing on the device's routes ([`agrees`]).
    fn routes4(
        &self,
        classes: &mut EniClasses,
        device: Option<&listing::Addressed>,
        assigned: &[Assigned],
    ) -> bool {
        let (Some(routes), Some(rules4), Some(device)) =
            (self.routes4.as_deref(), self.rules4.as_deref(), device)
        else {
            return false;
        };
        let (Ok([routes, by_device]), Ok([links, _])) =
            (listing::arrays(routes), listing::arrays(rules4))
        else {
            return false;
        };
        let Ok(links) = listing::links(&links) else {
            return false;
        };
        if links.iter().all(|link| link.index != device.index) {
            return false;
        }
        let Ok(routes) = listing::routes(&routes, &links) else {
            return false;
        };
        // A listing no route shows to be of every table may be of one table: its entries stand
        // for no class.
        if !(routes.iter()).any(|route| route.table != listing::MAIN && !route.encapsulated) {
            return false;
        }
        let by_device = listing::routes(&by_device, &links).ok();
        let mut whole = by_device
            .is_some_and(|by_device| agrees(&by_device, &routes, device.index, assigned).is_some());
        for route in &routes {
            // The capture refuses a route with a program and rests on no member of it.
            whole &= !route.annotated;
            let Some(words) = written(route, None) else {
                whole = false;
                continue;
            };
            if DEVICE_LESS
                .iter()
                .any(|kind| words.first().map(String::as_str) == Some(kind))
            {
                whole &= !(route.object && route.device.is_none_or(|on| on == device.index));
                continue;
            }
            if route.device != Some(device.index) {
                whole &= !route.hops.contains(&device.index)
                    && (route.device.is_some() || !route.hops.is_empty());
                continue;
            }
            let derived = || {
                let words: Vec<&str> = words.iter().map(String::as_str).collect();
                route.holds_only(&REPLAYED)
                    && route.metrics.is_none()
                    && RouteWords::read(&words, true)
                        .is_some_and(|strict| derived_entry(assigned, &strict.words))
            };
            match (route.table, route.destination) {
                _ if route.object => whole = false,
                (listing::MAIN, "default") => classes.defaults.listed.push(route.words()),
                (listing::MAIN, _) => {}
                _ if derived() => {}
                _ => classes.tables.listed.push(route.words()),
            }
        }
        whole
    }
}

/// The names a rule's line is held against: the device's name and each
/// word of each of its alternative names. `ip` prints the name a rule
/// selects by as it stands in the rule's line, whose words
/// [`names_device`] compares one by one, and the kernel takes an
/// alternative name that holds whitespace: a rule that selects by such a
/// name holds each of its words. A name that holds no word refuses the
/// capture where its address listing is read (`addressed`), so each name
/// here gives a word. A name is cut at ASCII whitespace, as
/// `names_device` cuts the rule's line and as `ip` ends a word: cut at
/// any other whitespace, a name with a space outside ASCII would give
/// words that no word of the rule's line equals, and a rule that selects
/// by that name would name nothing.
fn rule_names<'n>(netdev: &'n str, altnames: &'n [String]) -> Vec<&'n str> {
    let mut names = vec![netdev];
    names.extend(
        altnames
            .iter()
            .flat_map(|name| name.split_ascii_whitespace()),
    );
    names
}

fn names_device(rule: &str, names: &[&str], holds: impl Fn(&str) -> bool) -> bool {
    (rule.split_ascii_whitespace().skip(1))
        .any(|word| names.contains(&word) || word.split('/').next().is_some_and(&holds))
}

/// Why ENI resolution refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EniError {
    /// The ENI ID is not `eni-` followed by hexadecimal digits.
    Id,
    /// The metadata service did not answer for this path.
    Metadata(String),
    NotFound,
    /// More than one interface, or more than one network device, matches.
    Duplicate,
    /// The ENI is the instance's primary interface.
    Primary,
    /// A metadata or device attribute is missing or malformed, the MAC is not permanent, or the listed
    /// address lies outside the listed subnet or names no one station: the unspecified address, a loopback
    /// or a multicast address, or the limited broadcast address.
    Attribute(&'static str),
    /// The device is not on `ena`, or its PCI ID is not one the pinned driver supports.
    NotEna,
    /// The device carries the main IPv4 table's default route or an IPv6 default route, so it manages the host.
    Management,
    /// A route or neighbor table or the device's network state is
    /// unreadable, a neighbor read's lookups of its hops' proxy entries end
    /// in neither a hop's entry nor the kernel's not-found of each hop, or
    /// that read's device gives no interface index, another one at the
    /// read's end or a count of uevents that moved (`"neighbors"`; an
    /// entry the lookups find refuses as `Neighbor`), the device's address
    /// listing is outside the binder's
    /// closed form, is of another device or holds no `addr_info`,
    /// or a route object contains a duplicate member name, or the
    /// output of the IPv6 program or of the program of the links and the
    /// IPv4 rules is outside that form, holds a link outside
    /// its row or holds no link at the device's index (`"ip"`),
    /// the MTU is zero or malformed, an address has a `broadcast`
    /// that is no IPv4 address, a route has more than one next hop, an
    /// address or route holds a word `ip -batch` would not replay as itself,
    /// or the device's state lies outside the restoration domain: an address
    /// of another scope or in 127.0.0.0/8 (`"scope"`), a label other than the device's name,
    /// an alias such as `ens6:1` included (`"label"`), a peer's address
    /// (`"peer"`), `deprecated` (`"deprecated"`) or another member
    /// (`"addresses"`), on a link that is up, a listed address whose `broadcast`,
    /// or the last address of whose prefix, is the local address of another
    /// listed address (`"broadcast"`), a route in another table, a local-table entry of
    /// another address, a main-table route of type `local`, `broadcast` or
    /// `anycast`, a main-table route with a word outside the attributes
    /// `RouteWords::captured` admits, or with no scope word and no gateway, or
    /// of type multicast with no scope word, or `default` through an IPv6
    /// gateway, or through a gateway no address or route that release
    /// replays first reaches, or through an IPv6 gateway on a device whose
    /// MTU is below 1280 or on a host whose new devices start with IPv6
    /// disabled, two main-table routes under one destination,
    /// type of service and metric, a route under those three of a host
    /// route of another device or of none, a host route the bind would
    /// remove, a multipath route with a next hop on the device, a route of
    /// the complete listing that names no device, a route line of an IPv4
    /// listing with whitespace outside ASCII, a route of the IPv6 listing
    /// outside its row of the module `listing`, one with a string `encap` among
    /// them, or an IPv6 route of the device other than
    /// three entries of the kernel's, the main table's `fe80::/64` and the
    /// local table's `local` entry of its one link-local address and the
    /// local table's `multicast ff00::/8` (`"routes"`), a line behind the first IPv4
    /// rule that no index leads, as the words behind a newline of
    /// the device name a rule selects by print, or an alternative name of
    /// the device that holds a line feed or no word
    /// (`"text"`), IPv4 route listings in which no
    /// route without an `encap` block lists a `table`, as `ip` prints the
    /// one table a host names `all`, an IPv6 route without its member
    /// `table`, as the tool prints each route of such a table, or an IPv6
    /// route listing with no route outside the main table in a
    /// network namespace that holds an IPv6 address, or, on a host with
    /// IPv6, in one that holds none while the kernel's own listing of its IPv6
    /// routes holds a route and no line of it refuses first
    /// (`"tables"`), on a host with IPv6 a line of
    /// that listing on the device that is none of the kernel's own entries
    /// for it or stands beyond the routes the tool's listing holds of that
    /// entry, or a line of it outside its form of ten fields (`"routes"`),
    /// or such a listing that cannot be read or settled or passes its bound
    /// (`"ipv6_route"`), an IPv4 rule that holds, as a word behind
    /// its priority, the device's name, a word of one of its altnames or
    /// one of its IPv4 addresses, or a rule of the JSON listing of either
    /// family outside its row or one
    /// whose `iif` or `oif` is, whole, the device's name or one of its
    /// altnames, or an IPv6 rule whose `src` or `dst` is its link-local
    /// address, or a
    /// rule of either family attached to a name that no link of the link
    /// listing of its own `ip` process holds (`"rules"`),
    /// an IPv6 address beyond one link-local address, or one in the
    /// device's address listing that the kernel's table did not give
    /// (`"ipv6"`), a master
    /// (`"master"`), or a device of its network namespace stacked on the
    /// device (`"upper"`); release
    /// replays the MTU, link state and IPv4 state.
    Unverifiable(&'static str),
    /// This next hop stays unresolved after `SOLICITS` rounds.
    NextHop(Ipv4Addr),
    /// The kernel's neighbor entry for this next hop is one the bind refuses
    /// and leaves in place: `NOARP`, a proxy entry, an unknown state, an
    /// entry with more than one state or with a state the tool names no
    /// word for, an entry whose `lladdr` is no
    /// well-formed MAC, or a `REACHABLE` or `PERMANENT` entry with no MAC or
    /// one that is zero, multicast or broadcast.
    Neighbor(Ipv4Addr),
    /// Resolution passed one of its bounds: `"listing"` for a metadata
    /// listing, or a prefetched one, of more than `LISTING_LIMIT`
    /// interfaces, refused before any request for them starts, and
    /// `"deadline"` for a batch of requests that ended past
    /// `DISCOVERY_LIMIT`.
    Limit(&'static str),
    /// The host's names files of `ip` are outside the closed form of `names.rs`, which a bind that names the
    /// interface and a release that restores it judge ahead of their first `ip` process.
    Names(NamesRefusal),
}

/// One distinct next hop while `next_hops` resolves it.
struct Hop {
    address: Ipv4Addr,
    mac: Option<[u8; 6]>,
    /// The most recent read that listed the hop's entry found it `STALE`,
    /// `DELAY`, `PROBE`, `FAILED`, `INCOMPLETE` or `NONE`.
    stale: bool,
}

/// Whether `mac` names one station: neither all zeros nor a group address,
/// which covers broadcast.
pub(super) fn unicast(mac: [u8; 6]) -> bool {
    mac != [0; 6] && mac[0] & 1 == 0
}

pub(crate) fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let mut mac = [0; 6];
    let mut parts = text.trim().split(':');
    for byte in &mut mac {
        *byte = u8::from_str_radix(parts.next()?, 16).ok()?;
    }
    parts.next().is_none().then_some(mac)
}

pub(crate) fn format_mac(mac: &[u8; 6]) -> String {
    mac.map(|b| format!("{b:02x}")).join(":")
}

/// The network address and prefix of `a.b.c.d/p`, with the address masked
/// to its top `p` bits.
///
/// The ENI resolver and the mappings reader both admit CIDRs through this
/// function. It accepts a prefix of 1 through 30 written in ASCII digits,
/// so every subnet holds a network address, a router at network plus one
/// and at least one more host, and every mask shift `32 - p` stays below
/// 32. Returns `None` for text without a `/`, any other prefix or a
/// malformed address.
pub(crate) fn parse_cidr(text: &str) -> Option<(Ipv4Addr, u8)> {
    let text = text.trim();
    // The prefix follows the last `/`; an address that holds another `/`
    // fails to parse.
    let slash = text.bytes().rposition(|byte| byte == b'/')?;
    let (address, prefix) = (&text[..slash], &text.as_bytes()[slash + 1..]);
    if prefix.is_empty() {
        return None;
    }
    let prefix = prefix
        .iter()
        .try_fold(0u8, |prefix, &digit| {
            let digit = digit.is_ascii_digit().then(|| digit - b'0')?;
            prefix.checked_mul(10)?.checked_add(digit)
        })
        .filter(|prefix| (1..=30).contains(prefix))?;
    let address: Ipv4Addr = address.parse().ok()?;
    let mask = u32::MAX << (32 - prefix);
    Some((Ipv4Addr::from(u32::from(address) & mask), prefix))
}

/// Whether `ip` lies inside subnet `cidr`.
fn in_subnet(cidr: (Ipv4Addr, u8), ip: Ipv4Addr) -> bool {
    let mask = u32::MAX << (32 - cidr.1);
    u32::from(ip) & mask == u32::from(cidr.0)
}

/// Whether `ip` names one station. It is not the unspecified address or a loopback one, which name no host on
/// the network, nor a multicast one or the limited broadcast address `255.255.255.255`, which name a group of
/// them. The ENI resolver and the mappings reader hold the ENI's own address to this function, beside its
/// subnet's membership, and a bind request holds each of its peers to it.
pub fn one_station(ip: Ipv4Addr) -> bool {
    !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast())
}

/// Whether `ip` is an address the dedicated ENI can hold in subnet `cidr`: one inside the subnet that names
/// one station ([`one_station`]).
/// The ENI resolver and the mappings reader both hold the ENI's address to this function. It does not refuse
/// an address for being its subnet's network or broadcast address: the limited broadcast address is refused
/// as itself and not as a subnet's last address. It compares `ip` with no address the
/// ENI's device carries. `cidr` is a subnet [`parse_cidr`] admits, whose prefix keeps the subnet test's shift
/// below 32: both callers pass that function's result.
pub(super) fn valid_eni_ipv4(cidr: (Ipv4Addr, u8), ip: Ipv4Addr) -> bool {
    in_subnet(cidr, ip) && one_station(ip)
}

/// The address `ip` is reached through from subnet `cidr`: itself inside the subnet, the subnet's router outside it.
pub(crate) fn next_hop(cidr: (Ipv4Addr, u8), ip: Ipv4Addr) -> Ipv4Addr {
    if in_subnet(cidr, ip) {
        ip
    } else {
        Ipv4Addr::from(u32::from(cidr.0) + 1)
    }
}

impl NetState {
    /// Whether `other` records the same configuration: the MTU, the link
    /// state, the addresses in listed order, and the routes as a multiset.
    ///
    /// Release assigns the addresses in recorded order, and the kernel uses
    /// that order: the first address of a network and prefix length is the
    /// prefix's primary, and a route with no `src` takes its source from the
    /// first primary its lookup admits. The comparison therefore checks
    /// every address.
    pub(crate) fn same_configuration(&self, other: &Self) -> bool {
        fn sorted(items: &[String]) -> Vec<&str> {
            let mut items: Vec<&str> = items.iter().map(String::as_str).collect();
            items.sort_unstable();
            items
        }
        let Self {
            mtu,
            up,
            addresses,
            routes,
        } = self;
        (*mtu, *up) == (other.mtu, other.up)
            && *addresses == other.addresses
            && (*routes == other.routes || sorted(routes) == sorted(&other.routes))
    }

    /// Whether one of the device's addresses is `ip`.
    pub(crate) fn holds(&self, ip: Ipv4Addr) -> bool {
        self.addresses.iter().any(|address| {
            address
                .split('/')
                .next()
                .and_then(|address| address.parse().ok())
                == Some(ip)
        })
    }
}

/// `get_all` returns answers in `paths` order and the result of `during`,
/// which runs on the calling thread while the first batch is out.
fn get_all<T>(
    metadata: &dyn Metadata,
    paths: &[String],
    in_time: impl Fn() -> Result<(), EniError>,
    during: impl FnOnce() -> T,
) -> Result<(Vec<io::Result<String>>, T), EniError> {
    let mut batches = paths.chunks(REQUESTS_AT_ONCE);
    let (mut answers, ran) = get_batch(metadata, batches.next().unwrap_or_default(), during);
    for batch in batches {
        in_time()?;
        answers.extend(get_batch(metadata, batch, || ()).0);
    }
    Ok((answers, ran))
}

/// The answer to each of `paths`, in order, with every request sent at once
/// from its own thread, and the result of `during`, which runs on the
/// calling thread while the requests are out; a request whose thread cannot
/// start fails with the spawn error.
fn get_batch<T>(
    metadata: &dyn Metadata,
    paths: &[String],
    during: impl FnOnce() -> T,
) -> (Vec<io::Result<String>>, T) {
    thread::scope(|scope| {
        let requests: Vec<_> = paths
            .iter()
            .map(|path| requester(path).spawn_scoped(scope, move || metadata.get(path)))
            .collect();
        let ran = during();
        let answers = requests
            .into_iter()
            .map(|request| match request {
                Ok(handle) => handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                Err(error) => Err(error),
            })
            .collect();
        (answers, ran)
    })
}

#[cfg(test)]
thread_local! {
    /// The path whose request thread a test makes fail to start: its
    /// builder asks for a 4 EiB stack, past any user virtual address space,
    /// which the kernel refuses under every overcommit setting.
    pub(crate) static UNSTARTABLE: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

/// The builder of `path`'s request thread. Under test, the builder for the
/// [`UNSTARTABLE`] path requests a stack the kernel refuses.
fn requester(path: &str) -> thread::Builder {
    let builder = thread::Builder::new();
    #[cfg(test)]
    if UNSTARTABLE.with_borrow(|unstartable| unstartable.as_deref() == Some(path)) {
        return builder.stack_size(1 << 62);
    }
    let _ = path;
    builder
}

impl Host {
    /// Resolves `eni` through `metadata` to its one network device and PCI
    /// function on `ena`. Independent requests run concurrently, at most
    /// `REQUESTS_AT_ONCE` in flight: every listed interface's ID, then the
    /// matched interface's fields. Their answers are checked in listing and
    /// field order.
    ///
    /// # Errors
    ///
    /// [`EniError`] naming the first failed check.
    pub fn resolve_eni(&self, metadata: &dyn Metadata, eni: &str) -> Result<Eni, EniError> {
        self.resolve_eni_while(&SysfsKernel, metadata, eni, None, |_| ())
            .map(|(eni, (), _)| eni)
    }

    /// Resolves `eni` as [`resolve_eni`](Self::resolve_eni) does, and runs
    /// `during`, followed by the device checks of
    /// [`ena_function`](Self::ena_function), on the network device of the
    /// interface the ENI ID names, when exactly one device carries its MAC,
    /// while that interface's fields are fetched. The result of `during` and
    /// what the resolution saw return with the ENI.
    ///
    /// With `seen`, the listing, the ID of each interface `seen` lists and
    /// the fields of the interface it matched go out in one round, and the
    /// device work runs on the one device carrying `seen`'s MAC while that
    /// round is out. When the listing and match remain unchanged, the
    /// prefetched IDs and fields serve, and that device work serves if the
    /// same one device still carries the matched MAC; otherwise it runs again
    /// on the device the resolution locates, so `during` runs at most twice.
    ///
    /// The resolution refuses once a round of requests ends past
    /// [`DISCOVERY_LIMIT`] from its start on `clock`'s monotonic time, and
    /// refuses a listing, or a prefetched one, of more than
    /// [`LISTING_LIMIT`] interfaces before any request for them starts.
    ///
    /// The device's function is read under the name the listing of the
    /// class gave. A rename can hand that name to another device between
    /// the listing and the read, and hand it back after, so the function is
    /// returned only when one device, read once the function is known,
    /// carries the ENI's MAC and sits on that function
    /// ([`Host::netdev_carries_on`]).
    ///
    /// # Errors
    ///
    /// As [`resolve_eni`](Self::resolve_eni), and `Unverifiable("class/net")`
    /// when the device under the located name, once its function is read,
    /// does not carry the ENI's MAC on that function.
    pub(crate) fn resolve_eni_while<R>(
        &self,
        clock: &dyn Kernel,
        metadata: &dyn Metadata,
        eni: &str,
        seen: Option<&Sighting>,
        during: impl Fn((&str, [u8; 6])) -> R,
    ) -> Result<(Eni, R, Sighting), EniError> {
        if !is_eni_id(eni) {
            return Err(EniError::Id);
        }
        let deadline = clock.now() + DISCOVERY_LIMIT;
        let in_time = || {
            (clock.now() <= deadline)
                .then_some(())
                .ok_or(EniError::Limit("deadline"))
        };
        let base = "network/interfaces/macs/";
        let names = [
            "device-number",
            "network-card",
            "local-ipv4s",
            "subnet-id",
            "subnet-ipv4-cidr-block",
        ];
        let id_path = |mac: &[u8; 6]| format!("{base}{}/interface-id", format_mac(mac));
        let field_paths =
            |mac: &[u8; 6]| names.map(|name| format!("{base}{}/{name}", format_mac(mac)));
        let answer = |path: &String, body: &io::Result<String>| {
            body.as_ref()
                .map(|text| text.trim().to_owned())
                .map_err(|_| EniError::Metadata(path.clone()))
        };
        let mut early = vec![base.to_owned()];
        if let Some(seen) = seen {
            if seen.listed.len() > LISTING_LIMIT {
                return Err(EniError::Limit("listing"));
            }
            early.extend(seen.listed.iter().map(id_path));
            early.extend(field_paths(&seen.mac));
        }
        // The device's work, `during` first, then its function on `ena`. The
        // function is read under the name the listing gave, so it stands only
        // when the device then under that name carries the MAC the listing
        // matched and sits on that function.
        let on_device = |mac: [u8; 6], netdev: &String| {
            let ran = during((netdev, mac));
            let bdf = self.ena_function(netdev).and_then(|bdf| {
                if self.netdev_carries_on(netdev, mac, &bdf) {
                    Ok(bdf)
                } else {
                    Err(EniError::Unverifiable("class/net"))
                }
            });
            (netdev.clone(), ran, bdf)
        };
        let early_locate = || match seen.map(|seen| (seen.mac, self.netdevs_with_mac(seen.mac))) {
            Some((mac, Ok(found))) => match found.as_slice() {
                [netdev] => Some(on_device(mac, netdev)),
                _ => None,
            },
            _ => None,
        };
        let (mut answers, early_located) = get_all(metadata, &early, in_time, early_locate)?;
        in_time()?;
        let mut ahead = answers.split_off(1);
        let listing = answer(&early[0], &answers[0])?;
        if listing.lines().count() > LISTING_LIMIT {
            return Err(EniError::Limit("listing"));
        }
        let listed = listing
            .lines()
            .map(|line| {
                parse_mac(line.trim().trim_end_matches('/')).ok_or(EniError::Attribute("mac"))
            })
            .collect::<Result<Vec<_>, EniError>>()?;
        let paths: Vec<String> = listed.iter().map(id_path).collect();
        let seen = seen.filter(|seen| seen.listed == listed);
        let ids = match seen {
            Some(_) => ahead.drain(..listed.len()).collect(),
            None => get_all(metadata, &paths, in_time, || ())?.0,
        };
        in_time()?;
        let mut matched = None;
        for ((path, body), mac) in paths.iter().zip(&ids).zip(&listed) {
            if answer(path, body)? == eni && matched.replace(*mac).is_some() {
                return Err(EniError::Duplicate);
            }
        }
        let mac = matched.ok_or(EniError::NotFound)?;
        let paths = field_paths(&mac);
        let devices = self.netdevs_with_mac(mac);
        let locate = || match devices.as_deref() {
            Ok([netdev]) => Some(on_device(mac, netdev)),
            _ => None,
        };
        let (bodies, located) = match seen {
            Some(seen) if seen.mac == mac => {
                let located = match (early_located, devices.as_deref()) {
                    (Some(early), Ok([netdev])) if early.0 == *netdev => Some(early),
                    _ => locate(),
                };
                (ahead, located)
            }
            _ => get_all(metadata, &paths, in_time, locate)?,
        };
        in_time()?;
        let field = |index: usize| answer(&paths[index], &bodies[index]);
        let number = |index: usize| -> Result<u32, EniError> {
            field(index)?
                .parse()
                .map_err(|_| EniError::Attribute(names[index]))
        };
        let device_number = number(0)?;
        // A missing `network-card` entry reads as card 0.
        let network_card = match &bodies[1] {
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            _ => number(1)?,
        };
        if device_number == 0 && network_card == 0 {
            return Err(EniError::Primary);
        }
        // The dedicated ENI carries exactly one address, one it can hold in its own subnet.
        let addresses = field(2)?;
        let mut addresses = addresses
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty());
        let ipv4: Ipv4Addr = match (addresses.next(), addresses.next()) {
            (Some(only), None) => only.parse().ok(),
            _ => None,
        }
        .ok_or(EniError::Attribute("local-ipv4s"))?;
        let subnet = field(3)?;
        let cidr = parse_cidr(&field(4)?).ok_or(EniError::Attribute("subnet-ipv4-cidr-block"))?;
        if !valid_eni_ipv4(cidr, ipv4) {
            return Err(EniError::Attribute("local-ipv4s"));
        }
        let (netdev, ran, bdf) = match (devices, located) {
            (Ok(_), Some(located)) => located,
            (Ok(found), None) if found.is_empty() => return Err(EniError::NotFound),
            (Ok(_), None) => return Err(EniError::Duplicate),
            (Err(_), _) => return Err(EniError::Unverifiable("class/net")),
        };
        let bdf = bdf?;
        let eni = Eni {
            id: eni.to_owned(),
            mac,
            ipv4,
            subnet,
            cidr,
            device_number,
            network_card,
            netdev,
            bdf,
        };
        Ok((eni, ran, Sighting { listed, mac }))
    }

    /// The PCI function of `netdev`, a device with a permanent MAC on `ena`
    /// with a supported PCI ID, carrying neither the main IPv4 table's
    /// default route nor an IPv6 default route.
    ///
    /// # Errors
    ///
    /// `Attribute("addr_assign_type")` for a MAC the host assigned or
    /// changed, or an unreadable assignment type,
    /// `Attribute("device")` for a device without a PCI function, `NotEna`
    /// for another driver or PCI ID, `Management` for a default route, or
    /// `Unverifiable` for an unreadable route table, or an IPv6 route table
    /// of which no two listings under a still census agreed (`"ipv6_route"`).
    ///
    /// The route tables and `proc/thread-self/net/dev` name a device by the name it has
    /// when they are read, so a device renamed after its sysfs entries were
    /// read has its routes under a name this search does not look for. The
    /// kernel changes that name first, then renames the device's sysfs
    /// entry and sends a uevent, which `sys/kernel/uevent_seqnum` counts, all
    /// before another rename starts. A pass is therefore returned only when
    /// `proc/thread-self/net/dev`, read after the route tables, still lists `netdev`
    /// and the counter reads the same before and after the pass: a rename
    /// that left the name before the route read either still holds the
    /// device under its new name in that listing, or sent its uevent before
    /// a later rename gave the name back. A pass that fails either test is
    /// read again, at most [`NAME_PASSES`] in all; `Unverifiable("route")`
    /// when the counter or `proc/thread-self/net/dev` is unreadable, the counter is not a
    /// number, or every pass failed a test.
    fn ena_function(&self, netdev: &str) -> Result<String, EniError> {
        let counter = self.sys.join("kernel/uevent_seqnum");
        let sequence = || {
            self.kernel_text(&counter)
                .and_then(|text| text.parse::<u64>().ok())
                .ok_or(EniError::Unverifiable("route"))
        };
        let mut before = sequence()?;
        for _pass in 0..NAME_PASSES {
            self.leader_network("route")?;
            let bdf = self.ena_function_pass(netdev)?;
            let named = self.holds_name(netdev)?;
            let after = sequence()?;
            if named && after == before {
                return Ok(bdf);
            }
            before = after;
        }
        Err(EniError::Unverifiable("route"))
    }

    /// Whether `proc/thread-self/net/dev`, which lists each device by the
    /// name it has when the listing is read, lists `netdev`.
    ///
    /// # Errors
    ///
    /// `Unverifiable("route")` when `proc/thread-self/net/dev` is unreadable.
    fn holds_name(&self, netdev: &str) -> Result<bool, EniError> {
        let devices = self
            .kernel_text(&self.task_net().join("dev"))
            .ok_or(EniError::Unverifiable("route"))?;
        // Two header lines precede one `name: counters` line a device. The kernel pads a name
        // with ASCII spaces ahead of it, and a name can hold white space outside ASCII: the
        // padding alone is cut, so that a name is compared whole.
        Ok(devices.lines().skip(2).any(|line| {
            line.split_once(':')
                .is_some_and(|(name, _)| name.trim_ascii() == netdev)
        }))
    }

    /// The network tables of the calling thread's network namespace,
    /// `thread-self/net` under [`proc`](Self::proc).
    fn task_net(&self) -> PathBuf {
        self.proc.join("thread-self/net")
    }

    /// `thread-self/net` exposes the route tables and device statistics for
    /// the calling thread's network namespace. The namespace files
    /// `thread-self/ns/net` and `self/ns/net` name one network namespace
    /// when their device and inode are equal.
    ///
    /// # Errors
    ///
    /// `leader_network` reports namespace verification failures as
    /// `Unverifiable(what)`.
    pub(super) fn leader_network(&self, what: &'static str) -> Result<(), EniError> {
        use std::os::unix::fs::MetadataExt;
        let namespaces = || -> io::Result<bool> {
            let shown = || -> io::Result<[PathBuf; 2]> {
                let text = self.mount_table()?;
                let mounts = Mounts::of(&text, self)?;
                let route = |task| self.shown_link(&mounts, &self.proc.join(task).join("ns/net"));
                Ok([route("thread-self")?, route("self")?])
            };
            let named = |route| fs::metadata(route).map(|meta| (meta.dev(), meta.ino()));
            let [own, leader] = shown()?;
            let same = named(own)? == named(leader)?;
            shown().map(|_| same)
        };
        match namespaces() {
            Ok(true) => Ok(()),
            _ => Err(EniError::Unverifiable(what)),
        }
    }

    /// The [`settled_table`] of `table` under `proc/thread-self/net`, read where no
    /// mount [covers](Self::kernel) the table or the census that settles
    /// it. The cover check is a snapshot of the mount table taken ahead of
    /// each listing's opens of the table and of the census, so a mount
    /// placed between two listings fails the later one, and a mount placed between
    /// a check and its open is not judged.
    ///
    /// # Errors
    ///
    /// As [`settled_table`], with `NotFound` for a table the kernel does
    /// not have, and an error of another kind when a mount covers the table
    /// or the census or the mount table cannot be read.
    fn shown_table(&self, table: &str) -> io::Result<String> {
        let net = self.task_net();
        let judged = || {
            let text = self.mount_table()?;
            let mounts = Mounts::of(&text, self)?;
            [table, "rt6_stats"]
                .into_iter()
                .try_for_each(|entry| self.shown(&mounts, &net.join(entry)).map(drop))
        };
        settled_table(&net, table, judged)
    }

    /// The reading a capture's IPv6 program is held to
    /// ([`Kernel::start_settled_listing`]): four of the seven counts of
    /// [`route_census`] of the calling thread's network namespace, each in
    /// its place, with the third, the fifth and the sixth as zero, read
    /// where no mount [covers](Self::kernel) the file. The program reads
    /// the kernel's dump of the route tables, which begins again with the
    /// count of the nodes it had finished and takes the node it stood in
    /// again from that node's first route: a route can print twice, and
    /// that restart loses none unless a node ahead of it left the tree,
    /// which takes a route's deletion, and each deletion raises the
    /// seventh count, a count of 32 bits that wraps. The reading shows
    /// nothing of a route that every run lacks with no change on the
    /// host. [`Kernel::start_settled_listing`] names two causes: a route
    /// that stands between two siblings of a multipath route, and, by a
    /// reading of the kernel's source and no run of a host, each route
    /// behind a multipath record that fits no reply of the kernel's dump,
    /// on a kernel that then ends the dump as complete.
    /// The three counts left out move with traffic while no route
    /// is deleted, at a destination entry the kernel allocates and at a
    /// cached exception's insert or removal ([`route_census`]), so a
    /// reading that held one of them would count no run on a host under
    /// such traffic and show no deletion that the seventh count does not
    /// show. [`settled_table`] holds all
    /// seven around the kernel's own listings, which can pass over a
    /// record with no route deleted. Each reading judges the mounts by the
    /// mount table read then, ahead of its open of the census, so a mount
    /// placed between two readings fails the later one; a mount placed
    /// between a judgment and its open is not judged. The
    /// capture feeds its IPv6 program an input of zero bytes in a namespace
    /// without `if_inet6`, and such a run takes no reading, so a host
    /// without IPv6, which has no census, is asked for none.
    ///
    /// A reading fails with the error of the mount table's read, with an
    /// error of a kind other than `NotFound` where a mount covers the
    /// census, and as [`route_census`] fails.
    fn shown_census(&self) -> Box<Census<'_>> {
        let net = self.task_net();
        Box::new(move || {
            self.kernel(&net.join("rt6_stats"))?;
            let mut counts = route_census(&net)?;
            (counts[2], counts[4], counts[5]) = (0, 0, 0);
            Ok(counts)
        })
    }

    /// One pass of [`ena_function`](Self::ena_function): the device's sysfs
    /// entries, then the route tables, each read by the name `netdev`.
    fn ena_function_pass(&self, netdev: &str) -> Result<String, EniError> {
        // A MAC the host assigned or changed could stand for another interface's.
        let permanent = self.kernel_text(
            &self
                .sys
                .join("class/net")
                .join(netdev)
                .join("addr_assign_type"),
        );
        if permanent.as_deref() != Some("0") {
            return Err(EniError::Attribute("addr_assign_type"));
        }
        let bdf = self
            .netdev_function(netdev)
            .ok_or(EniError::Attribute("device"))?;
        if self.driver(&bdf).as_deref() != Some(ENA_DRIVER)
            || !self.pci_id(&bdf).is_some_and(|id| ENA_PCI.contains(&id))
        {
            return Err(EniError::NotEna);
        }
        let routes = self
            .kernel_text(&self.task_net().join("route"))
            .ok_or(EniError::Unverifiable("route"))?;
        // The kernel parts a table's fields with ASCII white space, and a device's name can hold
        // white space outside ASCII: a field is cut at ASCII white space alone, here and in the
        // IPv6 table below, so that a name is compared whole.
        let default = routes.lines().skip(1).any(|line| {
            let mut fields = line.split_ascii_whitespace();
            fields.next() == Some(netdev) && fields.next() == Some("00000000")
        });
        // A host without IPv6 has no IPv6 route table; any other read failure leaves the routes unknown.
        let v6_table = match self.shown_table("ipv6_route") {
            Ok(table) => Some(table),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return Err(EniError::Unverifiable("ipv6_route")),
        };
        let v6_default = match &v6_table {
            Some(table) => {
                // A line outside the table's form reads as no route and as none absent.
                let lines = table6(table).ok_or(EniError::Unverifiable("ipv6_route"))?;
                let zero = "0".repeat(32);
                (lines.iter()).any(|line| line[0] == zero && line[1] == "00" && line[9] == netdev)
            }
            None => false,
        };
        if default || v6_default {
            return Err(EniError::Management);
        }
        Ok(bdf)
    }

    /// The ENI device's MTU, link state, IPv4 addresses and main-table routes.
    ///
    /// # Errors
    ///
    /// `net_state` returns `Unverifiable` when the device flags are unreadable
    /// or malformed, the IPv6 address table is unreadable or malformed or no
    /// two of its listings under a still census agreed, the MTU is missing, zero,
    /// non-numeric or above `u32::MAX` (`"mtu"`), the `ip` read fails or
    /// prints malformed output, an address has a `broadcast` that is no IPv4
    /// address (`"addresses"`), a route has more than one next hop, an
    /// address or route holds a word `ip -batch` cannot replay unchanged, two
    /// routes share one replace key, the device has a master or carries a device of its network namespace
    /// stacked on it, its state lies outside the restoration domain,
    /// with the detail [`EniError::Unverifiable`] names, no route of the
    /// IPv4 route listings shows them to be of every table, or none of the
    /// IPv6 route listing in a network namespace that holds an IPv6
    /// address, or, on a host with IPv6, that holds none and whose IPv6
    /// route table the kernel lists a route in, where no line of that
    /// table refuses first
    /// (`"tables"`), or, on a capture that reaches its read of it,
    /// the kernel's IPv6 route table holds a line on the
    /// device that is none of the kernel's own entries for it or stands
    /// beyond the routes the tool's listing holds of that entry, or a line
    /// outside its form (`"routes"`), or cannot be read on a host with
    /// IPv6 (`"ipv6_route"`), or the host's uevent
    /// counter is unreadable, is not a number or moved while the state was
    /// read (`"name"`).
    pub fn net_state(&self, kernel: &dyn Kernel, netdev: &str) -> Result<NetState, EniError> {
        self.net_state_listed(kernel, None, netdev, None).0
    }

    pub(crate) fn net_state_listed<'k>(
        &'k self,
        kernel: &'k dyn Kernel,
        shows: Option<IpShows<'k>>,
        netdev: &str,
        carried: Option<[u8; 6]>,
    ) -> (Result<NetState, EniError>, Listings) {
        let mut kept = Listings::default();
        let shows = match shows {
            Some(shows) => Ok(shows),
            None => IpShows::start(kernel, self).map_err(|_| EniError::Unverifiable("ip")),
        };
        let state = shows.and_then(|shows| self.net_state_from(shows, netdev, carried, &mut kept));
        (state, kept)
    }

    /// The device's network state, as [`net_state`](Self::net_state)
    /// returns it, with the printed IPv4 rules through `ip IP_SHOW`, the
    /// IPv4 routes through `ip IP_ROUTES4` and, for the lock of a metric,
    /// `ip IP_SAVE`, the
    /// IPv6 routes and rules through `ip IP_SHOW6`, the host's links and its IPv4
    /// rules as JSON through `ip IP_RULES4`, and the device's IPv4 addresses and
    /// names through `ip IP_DEVICE`.
    ///
    /// The address and route tables, and `ip`, name a device by the name it
    /// has when they are read, so a device renamed while its state is read
    /// has entries under a name this read does not look for. The kernel
    /// sends a uevent when a network device is renamed, and
    /// `sys/kernel/uevent_seqnum` counts every uevent sent on the host, so a
    /// state is returned only when the counter reads the same before and
    /// after the read. The pass is made once, each of its four programs that
    /// list routes and rules a settled listing run and its address listing a
    /// plain one, so a read the counter moved across
    /// refuses and is not repeated.
    ///
    /// # Errors
    ///
    /// As [`net_state`](Self::net_state).
    fn net_state_from(
        &self,
        shows: IpShows<'_>,
        netdev: &str,
        carried: Option<[u8; 6]>,
        kept: &mut Listings,
    ) -> Result<NetState, EniError> {
        let counter = self.sys.join("kernel/uevent_seqnum");
        let sequence = || {
            self.kernel_text(&counter)
                .and_then(|text| text.parse::<u64>().ok())
                .ok_or(EniError::Unverifiable("name"))
        };
        #[cfg(test)]
        super::replay_control::act_ahead_of("captureRead");
        let before = sequence()?;
        self.leader_network("addresses")?;
        let state = self.net_state_pass(shows, netdev, kept);
        let listed = kept.output.is_some()
            || kept.routes4.is_some()
            || kept.output6.is_some()
            || kept.rules4.is_some()
            || kept.device.is_some();
        if state.is_err() && !listed {
            return state;
        }
        let address = self.sys.join("class/net").join(netdev).join("address");
        let held = carried.is_none_or(|mac| {
            self.kernel_text(&address).and_then(|text| parse_mac(&text)) == Some(mac)
        });
        let still = sequence().ok() == Some(before);
        if !(still && held) {
            *kept = Listings::default();
        }
        let state = state?;
        match (still, held) {
            (false, _) => Err(EniError::Unverifiable("name")),
            (true, false) => Err(EniError::Unverifiable("class/net")),
            (true, true) => Ok(state),
        }
    }

    /// The one pass of [`net_state_from`](Self::net_state_from): the
    /// device's sysfs entries, the IPv6 address table and the `ip`
    /// listings, each read by the name `netdev`, and behind them, on a host
    /// with IPv6, the kernel's IPv6 route
    /// table, the second view of the device's IPv6 routes, which also
    /// decides whether a witness of its tables is asked of an IPv6 listing
    /// that holds none in a network namespace with no IPv6 address.
    fn net_state_pass(
        &self,
        shows: IpShows<'_>,
        netdev: &str,
        kept: &mut Listings,
    ) -> Result<NetState, EniError> {
        let IpShows {
            ip,
            routes4,
            kernel,
            ip6,
            rules4,
            device,
        } = shows;
        // The address listing is the JSON program's one command. Its object is the device's link with
        // its addresses, so it gives the device's name and alternative names as well, and no link
        // listing is fed: in one `ip` process an address listing behind a link listing prints no
        // `addr_info`.
        let shown: [&str; 4] = ["addr", "show", "dev", netdev];
        let input_device = batch([shown]);
        // The complete listing of the routes stands ahead of the listing by device, each a process
        // of its own.
        let by_device: Vec<&str> = ROUTES4_BY.iter().copied().chain([netdev]).collect();
        let input4 = batch([&ROUTES4[..], &by_device].map(|command| command.iter().copied()));
        // Disabling IPv6 removes `net/if_inet6`, so a missing table reads
        // as empty, and `ip` then refuses IPv6 route and rule reads, so the
        // capture feeds its IPv6 program no command.
        let task_net = self.task_net();
        let v6_table = task_net.join("if_inet6");
        let ipv6 = match self.kernel(&v6_table).and_then(fs::symlink_metadata) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                (self.kernel(&task_net).and_then(fs::metadata))
                    .map_err(|_| EniError::Unverifiable("addresses"))?;
                false
            }
            _ => true,
        };
        let net = self.sys.join("class/net").join(netdev);
        // Release replays no master membership, so a port of a bond, bridge or VRF refuses.
        // A master link a mount hides is no absence.
        let master = net.join("master");
        if !matches!(
            self.kernel(&master).and_then(fs::symlink_metadata),
            Err(error) if error.kind() == io::ErrorKind::NotFound
        ) {
            return Err(EniError::Unverifiable("master"));
        }
        // Sysfs links each device stacked on this one in its network namespace as `upper_<name>` in this
        // directory. An entry that cannot be read refuses as a link does, and a missing directory refuses
        // at the flags.
        let stacked = match self.shown_names(&net) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            names => names.map(|names| {
                let mut names = names.iter().map(|name| name.as_encoded_bytes());
                names.any(|name| name.starts_with(b"upper_"))
            }),
        };
        if !matches!(stacked, Ok(false)) {
            return Err(EniError::Unverifiable("upper"));
        }
        let flags = self
            .kernel_text(&net.join("flags"))
            .and_then(|text| u32::from_str_radix(text.trim_start_matches("0x"), 16).ok())
            .ok_or(EniError::Unverifiable("flags"))?;
        let mtu = self
            .kernel_text(&net.join("mtu"))
            .and_then(|text| text.parse::<NonZeroU32>().ok())
            .ok_or(EniError::Unverifiable("mtu"))?;
        // One listing can leave out an address the device holds throughout, so the table is settled as the
        // route table is.
        let v6_addresses = if ipv6 {
            self.shown_table("if_inet6")
                .map_err(|_| EniError::Unverifiable("addresses"))?
        } else {
            String::new()
        };
        let mut link_local = None;
        for line in v6_addresses.lines() {
            // The kernel parts the table's fields with ASCII white space, and a device's name can
            // hold white space outside ASCII, as a name that is this device's and such a
            // character: a field is cut at ASCII white space alone, so that the address of a
            // device of that name is not read as this device's.
            let fields: Vec<&str> = line.split_ascii_whitespace().collect();
            let [address, _, _, scope, _, device] = fields[..] else {
                return Err(EniError::Unverifiable("addresses"));
            };
            let scope =
                u32::from_str_radix(scope, 16).map_err(|_| EniError::Unverifiable("addresses"))?;
            let address = u128::from_str_radix(address, 16)
                .map_err(|_| EniError::Unverifiable("addresses"))?;
            if device == netdev {
                if link_local.is_some() || scope & IPV6_LOCAL_SCOPES != IPV6_LINK_SCOPE {
                    return Err(EniError::Unverifiable("ipv6"));
                }
                link_local = Some(Ipv6Addr::from(address));
            }
        }
        // A device name `batch` cannot pass refuses here, after the sysfs and
        // `if_inet6` refusals.
        let input6 = if ipv6 { SHOWS6 } else { "" };
        let input4 = input4.ok_or(EniError::Unverifiable("ip"))?;
        let input_device = input_device.ok_or(EniError::Unverifiable("ip"))?;
        // The five programs hold their commands from here. The IPv6
        // program, the program of the links and the IPv4 rules and the
        // address listing read the kernel from this feed
        // on. The program of the printed IPv4 rules and the program of
        // the IPv4 routes each take one command a process and start their
        // first at their finish, the first two of the five finishes
        // below: their listings are read one behind the other, while
        // those three run or behind their end. Each is finished here,
        // inside the bounds of its run, ahead of the first judgment of
        // any listing: a refusal below returns with no program left to
        // its drop but one, and a finish
        // that fails has reaped its tool or given it up inside its own
        // cleanup bound. The one is the first run of the IPv6 program
        // where the census's reading at its feed failed: that run is fed,
        // and its finish returns the reading's error and leaves the run to
        // its drop, inside the finish. A refusal above returns ahead of the feed and
        // leaves the five programs to their drops. Where the system kernel's
        // `start_settled_listing` and `start_listing` started them, each
        // drop kills a listing run, for the IPv6 program and for the
        // program of the links and the IPv4 rules
        // the first run of its settled listing run, and
        // awaits its reap for up to the cleanup
        // bound (`Drop for Running` in `tool.rs`); the two programs that
        // take one command a process have
        // started no process by then, and no further run has
        // started. The finish of each of the four programs that list routes
        // and rules runs its program
        // again, one run behind
        // the end of the one before, until two runs that count agree, with
        // no run that counts between them, and hold
        // each line or element of the runs before them; the runs of one program share
        // the first run's deadline for their input, output and exit waits.
        // The IPv6 program's settled run also takes the route census at
        // its feed, where its input is not empty, and behind each of its
        // runs, and counts a run only under a still one (`shown_census`).
        // The address listing is a plain listing run, read once.
        // The five finishes follow one another, so the five
        // end within the latest program's deadline, one cleanup bound for
        // each of the five, the starts of their further runs and of each
        // process of the two programs that take one command a process, the last
        // pass of each run's capture (`capture` in `tool.rs`) and the
        // readings of the census, which run on this thread under no bound
        // of the runs'. The failure of the program of the IPv4 routes and
        // that of the program of the links and the IPv4 rules are judged
        // where the routes are read, since a route's device is a link of
        // the second: behind the judgment of the address listing and of a
        // line of the printed IPv4 rule listing that no index leads, and
        // ahead of each judgment of a route. The IPv6
        // run's failure is judged where its listing is read: behind
        // those, behind the judgment of each IPv4 route and of the
        // gateways' lookups,
        // and ahead of the judgment of the IPv4 rules, of the words
        // `ip -batch` takes and of the tables.
        // Each answer behind this feed waits for
        // the five finishes, and a resolution of the ENI that
        // counts the capture inside its deadline answers `deadline` ahead of
        // a refusal where a program runs past it.
        let (ip, routes4, ip6, rules4, device) = (
            ip.feed(RULES),
            routes4.feed(&input4),
            ip6.feed(input6),
            rules4.feed(SHOWS4),
            device.feed(&input_device),
        );
        let (output, routes4, output6, rules4, device) = (
            ip.finish(),
            routes4.finish(),
            ip6.finish(),
            rules4.finish(),
            device.finish(),
        );
        let addressed6 = v6_addresses.lines().any(|line| !line.trim().is_empty());
        // On a host without IPv6 the IPv6 program is fed no command, and a program fed none
        // prints nothing. An output it prints all the same is outside the form, which holds one
        // array for each command: it is kept as no output, so the capture refuses it where it
        // refuses a failed run and the classes do not read it as whole.
        let output6 = output6.ok().filter(|output| ipv6 || output.is_empty());
        *kept = Listings {
            output: output.ok(),
            routes4: routes4.ok(),
            output6,
            rules4: rules4.ok(),
            device: device.ok(),
            netdev: netdev.to_owned(),
            link_local,
            listed6: ipv6,
        };
        let output = (kept.output.as_deref()).ok_or(EniError::Unverifiable("ip"))?;
        let device = (kept.device.as_deref()).ok_or(EniError::Unverifiable("ip"))?;
        let listing::Addressed {
            index,
            altnames,
            addresses,
            addresses6,
        } = addressed(device, netdev)?;
        // The device's listing is the second view of its IPv6 addresses, behind the kernel's table: an
        // address the listing holds and the table did not give arrived between the two, or the table's
        // listing lost it.
        if addresses6
            .iter()
            .any(|address| Some(*address) != link_local)
        {
            return Err(EniError::Unverifiable("ipv6"));
        }
        let names = rule_names(netdev, &altnames);
        let mut rules = Vec::new();
        // What the kernel derives each address's local-table entries from.
        let assigned: Vec<Assigned> = (addresses.iter())
            .filter_map(|address| Assigned::read(address))
            .collect();
        // `ip` ends a word at ASCII whitespace alone, and this read ends one at any whitespace. The vertical
        // tab is the one ASCII character that is whitespace to this read alone, so in a listing of other
        // ASCII characters both end every word at the same place.
        let plain = output.is_ascii() && !output.as_bytes().contains(&0x0b);
        for line in lines(output) {
            // A line of whitespace holds nothing.
            let Some(first) = first_word(line, plain) else {
                continue;
            };
            // `ip` prints a rule's device name as it stands, and the words behind a newline in one print
            // on a line of their own, which no index leads. Such a line is no line of the rule listing:
            // the capture reads no word of it.
            if !priority(first) {
                return Err(EniError::Unverifiable("text"));
            }
            rules.push(line);
        }
        // The local table holds the `broadcast` entry of one address and the `local` entry of another at
        // one destination in the order of their assignments, and a lookup returns the first. The address
        // listing can reverse assignment order: the kernel lists a primary ahead of a secondary assigned
        // before it. A release assigns the addresses as listed, so it can leave the other entry first. The
        // kernel derives a `broadcast` entry only when the link is up.
        let crossed = |(place, address): (usize, &Assigned)| {
            address.broadcasts().any(|broadcast| {
                (assigned.iter().enumerate())
                    .any(|(other, listed)| other != place && listed.local == broadcast)
            })
        };
        if flags & IFF_UP != 0 && assigned.iter().enumerate().any(crossed) {
            return Err(EniError::Unverifiable("broadcast"));
        }
        // The IPv4 routes are the members of the complete listing of every table, and whose route a
        // route is rests on the link its `dev` names, and each next hop's: the one link of that name
        // in the link array of the program of the links and the IPv4 rules, by its interface index.
        // The device's own index comes from its address listing, and a link listing with no link
        // there answers nothing of the device.
        let routes4 = (kept.routes4.as_deref()).ok_or(EniError::Unverifiable("ip"))?;
        let rules4 = (kept.rules4.as_deref()).ok_or(EniError::Unverifiable("ip"))?;
        let [links, ruled] = listing::arrays(rules4).map_err(|_| EniError::Unverifiable("ip"))?;
        let links = listing::links(&links).map_err(|_| EniError::Unverifiable("ip"))?;
        let link =
            (links.iter().find(|link| link.index == index)).ok_or(EniError::Unverifiable("ip"))?;
        let [listed, by_device] =
            listing::arrays(routes4).map_err(|_| EniError::Unverifiable("ip"))?;
        let outside = |refusal| match refusal {
            listing::Refusal::NoTable => EniError::Unverifiable("tables"),
            _ => EniError::Unverifiable("routes"),
        };
        let listed = listing::routes(&listed, &links).map_err(outside)?;
        // Each route as the words `ip` prints for it with no names file, which the typed route is read
        // from: a route of the device strictly, as the words release replays, and every other route
        // for what the guard on keys and the gateways' lookups ask of it. The tool's JSON holds a
        // route's metrics without their lock, so where a route of the device holds metrics the
        // capture asks for the route dump, a sixth program that no other capture starts, and takes
        // the lock from the one message of the dump that names the route. The dump is another
        // process than the listing, so each metric's value of the listing is held against the
        // message's: a lock is recorded only beside the value it stood with. The dump's program
        // is started, fed and finished here, so no return of this pass leaves it to its drop.
        let metered =
            |route: &listing::Route<'_>| route.device == Some(index) && route.metrics.is_some();
        let dumped = match listed.iter().any(metered) {
            true => {
                let dump = (kernel.start_settled_dump("ip", &IP_SAVE, ROUTES4_STDOUT))
                    .and_then(|dump| dump.feed(SAVES).finish());
                let dump = dump.map_err(|_| EniError::Unverifiable("ip"))?;
                saved::routes(&dump).ok_or(EniError::Unverifiable("routes"))?
            }
            false => Vec::new(),
        };
        let mut written = Vec::with_capacity(listed.len());
        for route in &listed {
            let mut met = dumped.iter().filter(|saved| saves(saved, route, index));
            let message = match (metered(route), met.next(), met.next()) {
                (false, ..) => None,
                (true, Some(saved), None) => Some(saved),
                (true, ..) => return Err(EniError::Unverifiable("routes")),
            };
            let words = self::written(route, message).ok_or(EniError::Unverifiable("routes"))?;
            written.push(words);
        }
        let written: Vec<Vec<&str>> = (written.iter())
            .map(|words: &Vec<String>| words.iter().map(String::as_str).collect())
            .collect();
        let (mut admitted, mut host_routes) = (Vec::new(), Vec::new());
        // Whether a route shows the listing to be of every table: one that stands in another table
        // than main and holds no encapsulation.
        let mut witnessed = false;
        for (route, words) in listed.iter().zip(&written) {
            // A release reads the printed listing, in which no word behind a program's name can
            // be told from the route's own. A host that holds an IPv4 route with a program
            // therefore binds no ENI until that route is gone: such a route refuses, of any type
            // and on any device, and the capture rests on no other member of it.
            if route.annotated {
                return Err(EniError::Unverifiable("routes"));
            }
            witnessed |= route.table != listing::MAIN && !route.encapsulated;
            let foreign =
                || RouteWords::listed(route, words, false).ok_or(EniError::Unverifiable("routes"));
            // A route of these types belongs to no device, so the capture records none. The bind removes one
            // all the same when its nexthop object is on the device, which the listing shows only by naming
            // another device. Each other one stays, a host route.
            if DEVICE_LESS.iter().any(|kind| words.first() == Some(kind)) {
                if route.object && route.device.is_none_or(|device| device == index) {
                    return Err(EniError::Unverifiable("routes"));
                }
                host_routes.push(foreign()?);
                continue;
            }
            // The bind removes a multipath route whole with one next hop on the device, and a route that
            // names neither a device nor a next hop may be the device's. Each other route that is not
            // the device's belongs to another device and stays, like a host route.
            if route.hops.contains(&index) || (route.device.is_none() && route.hops.is_empty()) {
                return Err(EniError::Unverifiable("routes"));
            }
            if route.device != Some(index) {
                host_routes.push(foreign()?);
                continue;
            }
            // A route of the device holds the members of the attributes release replays and no other:
            // an encapsulation, next hops and a nexthop object each refuse.
            if !route.holds_only(&REPLAYED) {
                return Err(EniError::Unverifiable("routes"));
            }
            let route =
                RouteWords::listed(route, words, true).ok_or(EniError::Unverifiable("routes"))?;
            // A route of any table other than main lists a `table` attribute.
            if route.table.is_some() {
                if !derived_entry(&assigned, &route.words) {
                    return Err(EniError::Unverifiable("routes"));
                }
                continue;
            }
            if !route.replays_unchanged() {
                return Err(EniError::Unverifiable("routes"));
            }
            admitted.push(route);
        }
        // The gateways' lookups read the rules of the JSON listing, whose tables are numbers as the
        // routes' are.
        let ruled = listing::rules(&ruled).map_err(|_| EniError::Unverifiable("rules"))?;
        // Release replays each route as `route replace` on a host where no route that is not the device's stands
        // under its key. Of two recorded routes under one key the second replace writes over the first, and a host
        // route under a recorded key, which belongs to another device or to none, would leave release to append
        // the recorded route behind it, in an order no record holds. The kernel takes each gateway only
        // through a route release has replayed by then, and an IPv6 gateway only on a device with IPv6
        // enabled: one at the recorded MTU, which release restores before the routes, on a host whose new
        // devices start with IPv6 enabled, as the returned device does.
        let ipv6_by_default = || {
            self.kernel_text(&self.proc.join("sys/net/ipv6/conf/default/disable_ipv6"))
                .as_deref()
                == Some("0")
        };
        let reached = || {
            let reach = Reach::of(&admitted, &addresses, &host_routes, &ruled);
            admitted
                .iter()
                .enumerate()
                .all(|(place, route)| reach.reaches_gateway(route, place))
        };
        let mut keys: Vec<_> = admitted.iter().map(RouteWords::key).collect();
        keys.sort_unstable();
        // The kernel removes a main-table route with the address its `src` names, on whatever device. A
        // route with an encapsulation and such a `src` refuses in whatever table it stands.
        let mut locals: Vec<&str> = addresses
            .iter()
            .filter_map(|address| address.split(['/', ' ']).next())
            .collect();
        locals.sort_unstable();
        let held = |host: &RouteWords| {
            (host.encap || host.table.is_none())
                && host
                    .source
                    .is_some_and(|source| locals.binary_search(&source).is_ok())
        };
        // The keys stand in order of their destinations, so the keys of one destination are one run.
        let overwritten = |host: &RouteWords| {
            let from = keys.partition_point(|key| key.0 < host.destination);
            keys[from..]
                .iter()
                .take_while(|key| key.0 == host.destination)
                .any(|key| host.replaced_under(*key))
        };
        if keys.windows(2).any(|pair| pair[0] == pair[1])
            || host_routes.iter().any(overwritten)
            || host_routes.iter().any(held)
            || !reached()
            || (admitted.iter().any(|route| route.inet6)
                && (mtu.get() < IPV6_MIN_MTU || !ipv6_by_default()))
        {
            return Err(EniError::Unverifiable("routes"));
        }
        let routes: Vec<String> = admitted.iter().map(|route| route.words.join(" ")).collect();
        let output6 = (kept.output6.as_deref()).ok_or(EniError::Unverifiable("ip"))?;
        // A host without IPv6 fed its IPv6 program no command, and the program printed no
        // listing to read.
        let (witnessed6, mut admitted6) = match ipv6 {
            true => ipv6_state(output6, index, netdev, &altnames, link_local)?,
            false => (false, [0; 3]),
        };
        // Release replays the main table alone, so a rule naming the device
        // by any of its names, or one of its addresses, refuses.
        let mut selected: Vec<&str> = addresses
            .iter()
            .filter_map(|address| address.split('/').next())
            .collect();
        selected.sort_unstable();
        let own = |address: &str| selected.binary_search(&address).is_ok();
        if rules.iter().any(|rule| names_device(rule, &names, own)) {
            return Err(EniError::Unverifiable("rules"));
        }
        // A printed line gives the name a rule selects by as words and the kernel's mark of a
        // detached name as a word. What an IPv4 rule is attached to is judged from the JSON
        // listing, which gives the name whole and the mark as a member beside the links of the
        // rules' own process, on a host with IPv6 and on one without: a rule that selects the
        // device by a name held whole ([`selects`]) refuses, and so does one that is attached to
        // a name no link of that listing holds ([`unheld`]). An IPv4 rule is judged as an IPv6
        // rule of the IPv6 program's listing is, but for its addresses, which the words of its
        // printed line are held against.
        if (ruled.iter())
            .any(|rule| selects(rule, netdev, &altnames, Some(link), None) || unheld(rule, &links))
        {
            return Err(EniError::Unverifiable("rules"));
        }
        // Release replays each address and route through `ip -batch`. A recorded route is its words
        // joined by spaces, and no word holds whitespace, so release splits it into these words.
        if batch(addresses.iter().map(|address| address.split_whitespace())).is_none() {
            return Err(EniError::Unverifiable("addresses"));
        }
        if batch(admitted.iter().map(|route| route.words.iter().copied())).is_none() {
            return Err(EniError::Unverifiable("routes"));
        }
        // The listing by device is a check and never the source: no listing by device is taken as
        // the whole of a device's routes. A disagreement with the complete listing on the device's
        // routes is judged once, here, and no listing is read again for it.
        let by_device = listing::routes(&by_device, &links).map_err(outside)?;
        witnessed |= agrees(&by_device, &listed, index, &assigned)
            .ok_or(EniError::Unverifiable("routes"))?;
        // `ip` looks the word `all` up among the host's table names ahead of reading it as every table, and
        // then lists the one table of that name, with no `table` word on any route. Neither listing then
        // shows what the capture judges, and no route in them shows otherwise: this judgment stands last,
        // behind every refusal of what the listings do hold. The IPv6 program looks the word up on its
        // own, in names files it reads on its own, so its listing is judged by a witness of its own:
        // an address in use has an entry in the local table, so where the namespace holds an IPv6 address
        // a listing of every table holds a route outside the main table; where its only addresses have no
        // such entry, as a tentative address on a device that is down, and no other route stands outside
        // the main table, the capture refuses as beside a narrowed listing. A namespace with no
        // IPv6 address can hold an IPv6 route all the same, of this device among them. The kernel's own
        // listing of the routes of every IPv6 table takes no table's name, so on a host with IPv6, where
        // no witness stands and the namespace holds no address, that listing decides: with a route in it
        // the witness is asked; with nothing but the
        // entries the kernel keeps at its tables' roots, the namespace holds no IPv6 route for a listing
        // to have left out, and no witness is asked of the IPv6 listing.
        if !witnessed {
            return Err(EniError::Unverifiable("tables"));
        }
        // The tool's listing can lack a route of the device with no change on the host: the kernel's dump
        // prints the siblings of a multipath route as one record and goes on behind the last of them, past
        // a route that stands between two of them, and every run lacks that route alike. The kernel's own
        // listing prints each route as a line of its own, so on a host with IPv6 it is read on each
        // capture that reaches this place, behind its programs' end and behind each refusal
        // above: a line on the device has to be one of the kernel's own entries for it, as each route
        // of the device in the tool's listing has to be.
        if ipv6 {
            let table = (self.shown_table("ipv6_route"))
                .map_err(|_| EniError::Unverifiable("ipv6_route"))?;
            let lines = table6(&table).ok_or(EniError::Unverifiable("routes"))?;
            // The file prints no table and no protocol, so a line in an entry's shape beyond the routes
            // the tool's listing held of that entry may be a route of another table, which that listing
            // left out and the kernel does not make again.
            for line in lines.iter().filter(|line| line[9] == netdev) {
                let entry = kernel_line6(line, link_local).filter(|&entry| admitted6[entry] > 0);
                admitted6[entry.ok_or(EniError::Unverifiable("routes"))?] -= 1;
            }
            let routed6 = table.lines().any(|line| !null_entry6(line));
            if !witnessed6 && (addressed6 || routed6) {
                return Err(EniError::Unverifiable("tables"));
            }
        }
        Ok(NetState {
            mtu,
            up: flags & IFF_UP != 0,
            addresses,
            routes,
        })
    }

    /// The MAC of the next hop toward each of `peers`, from the kernel's
    /// neighbor entries on the ENI's device. A `REACHABLE` entry is the
    /// kernel's current confirmation, and a `PERMANENT` one is configuration
    /// the deployment trusts; either gives its MAC at once. Every other hop
    /// gets up to `SOLICITS` rounds. The first read selects the entries it
    /// finds `STALE`, `DELAY`, `PROBE`, `FAILED`, `INCOMPLETE` or `NONE`, and
    /// one `ip -batch` flushes them before the first solicitation, so each
    /// flushed hop's next entry is a fresh resolution. Each round solicits
    /// every unresolved hop once and reads the table no earlier than each of
    /// the `READS` offsets after
    /// its solicitations, stopping once every hop resolves. One read serves
    /// every hop: hops all resolved at the first read take one read, and hops
    /// resolved at the first read after the solicitations take two. A read
    /// is two listings and a lookup (`read_neighbors`): the proxy entries, a
    /// settled listing run of two runs of `ip` at the least, the ordinary
    /// entries, one run, and the kernel's answer for the proxy entry of each
    /// hop, one run for all of them. A hop has its MAC only where the lookup
    /// of the read that gave it, and of every read behind that one, found no
    /// proxy entry of the hop.
    ///
    /// Flushing an entry and soliciting change the ENI's neighbor state. A
    /// bind refused before its record writes no driver attribute but can
    /// leave that state changed. The MACs hold for the owner's run: a gateway or peer that
    /// changes identity later needs a controlled refresh and an endpoint
    /// restart.
    ///
    /// # Errors
    ///
    /// `NextHop` naming the hop of the first peer without a MAC after the
    /// rounds; `Neighbor` for a hop whose entry the bind refuses as it is;
    /// `Unverifiable("neighbors")` when the calling thread's network
    /// namespace is not the process's or cannot be shown to be, which is
    /// checked once ahead of the first listing, when a listing cannot be
    /// read, as a proxy listing of which no two runs in a row print the
    /// same array cannot, when a read's lookups end in anything but the
    /// kernel's not-found of each hop or the entry of the first hop with
    /// one, a not-found of the second run for one hop among those ends,
    /// when the device's interface index cannot be read or changes across
    /// a read, when the host's count of uevents moves across a read's two
    /// index readings or reads as no number, when a
    /// listing's output or one entry of either listing, of any address, stands
    /// outside the closed form that `bind/listing.rs` states, as an entry
    /// whose `dst` is no IPv4 address does, or
    /// when the device's name is one `batch`
    /// cannot pass to `ip -batch` as one word.
    pub fn next_hops(
        &self,
        kernel: &dyn Kernel,
        eni: &Eni,
        peers: &[Ipv4Addr],
    ) -> Result<Vec<(Ipv4Addr, [u8; 6])>, EniError> {
        self.leader_network("neighbors")?;
        let mut hops: Vec<Hop> = Vec::new();
        for &peer in peers {
            let hop = next_hop(eni.cidr, peer);
            if !hops.iter().any(|known| known.address == hop) {
                hops.push(Hop {
                    address: hop,
                    mac: None,
                    stale: false,
                });
            }
        }
        let unresolved = |hops: &[Hop]| hops.iter().any(|hop| hop.mac.is_none());
        read_neighbors(self, kernel, eni, &mut hops, kernel.now())?;
        let stale: Vec<String> = hops
            .iter()
            .filter(|hop| hop.stale)
            .map(|hop| hop.address.to_string())
            .collect();
        let flushes = stale.iter().map(|address| {
            let netdev = eni.netdev.as_str();
            ["neigh", "flush", "to", address.as_str(), "dev", netdev]
        });
        // The flushes run before any solicitation, so an entry a solicitation
        // starts stays. A flush of an absent entry succeeds, so the batch
        // continues past it. A failed flush stops the batch, and the rounds
        // then solicit and read the hops whose entries it leaves.
        if !stale.is_empty() {
            let input = batch(flushes).ok_or(EniError::Unverifiable("neighbors"))?;
            let _flushed = kernel.run("ip", &["-4", "-batch", "-"], &input);
        }
        for _ in 0..SOLICITS {
            if !unresolved(&hops) {
                break;
            }
            for hop in hops.iter().filter(|hop| hop.mac.is_none()) {
                // A failed send leaves the hop unresolved, as one that does not answer.
                let _sent = kernel.solicit(&eni.netdev, hop.address);
            }
            let solicited = kernel.now();
            for after in READS {
                read_neighbors(self, kernel, eni, &mut hops, solicited + after)?;
                if !unresolved(&hops) {
                    break;
                }
            }
        }
        peers
            .iter()
            .map(|&peer| {
                let hop = next_hop(eni.cidr, peer);
                hops.iter()
                    .find(|known| known.address == hop)
                    .and_then(|known| known.mac)
                    .map(|mac| (peer, mac))
                    .ok_or(EniError::NextHop(hop))
            })
            .collect()
    }
}

/// Reads every proxy entry of the network namespace, then every neighbor
/// entry on the device of `eni` in any state (`nud all`), then asks the
/// kernel for the proxy entry of each hop of `hops`, and updates each
/// unresolved hop from its ordinary entries. Each listing comes from an
/// `ip IP_NEIGHBORS` of its own as JSON and is read as members, in the
/// closed form of [`listing`]: a name that holds a space or spells a word
/// of the tool is one string of one member. `ip` lists proxy entries only
/// for `neigh show proxy`, and that listing is read first, as a settled
/// listing run ([`Kernel::start_settled_listing`]) that the read starts
/// and feeds no earlier than `at`: the read waits for that instant ahead
/// of the listing's start, so the listing's runs, which share the first
/// run's deadline, keep the whole of it, and a wait that ends ahead of
/// the instant refuses the read with no listing started. The kernel
/// answers a proxy
/// listing in several replies once it passes one reply's size, resumes
/// within a bucket by a count of the entries it has passed and flags no
/// such listing as interrupted, so an entry that leaves a bucket between
/// two replies keeps a later one, which stood throughout, out of the
/// listing. The listing is one array, which a settled listing run
/// compares by its entries (`compared` in `host.rs`), so the read takes it
/// only where two runs in a row print the same entries in the same order
/// and hold each entry a run before them printed, at whatever place. Two
/// runs that agree and lack a proxy entry of the namespace, of whatever
/// device, that a run of the read before them printed do not settle the
/// read, which refuses where no two later runs agree and hold that entry
/// inside the bound; an entry
/// that an earlier run lacked and those two print is read with them, and
/// two runs that each lost the same entry agree. Proxy entries that leave
/// in another network namespace can make two runs lose the same entry
/// with no trace in either: the kernel counts the entries of every
/// namespace of a bucket toward the index it resumes a listing by and
/// prints those of the caller's namespace alone. So the listing shows
/// entries that stand and shows none absent. That a hop has no proxy
/// entry the kernel says itself, asked for the hop's one entry by its
/// address and the device ([`without_proxy`]): behind both listings, and
/// so no earlier than `at`, and ahead of the first MAC the read takes, the
/// read asks for every hop, those an earlier read resolved among them, and
/// refuses where the answer for one of them is anything else. A lookup
/// that finds no entry takes back none that the listing printed. The
/// ordinary listing is a plain listing run right behind the proxy listing
/// ([`Kernel::list_at`], whose instant `at` has passed by then): no wait
/// stands between the two listings and the lookup, which are still no one
/// snapshot of the two tables. An ordinary entry changes its state while its hop resolves, so two
/// runs of that listing need not agree, and an entry it leaves out leaves
/// its hop unresolved. A hop with a proxy entry refuses before an
/// ordinary entry could resolve it, and a proxy entry that a later read of
/// the same resolution lists or finds refuses a hop an earlier read
/// resolved. A lookup's not-found tells of the kernel's one walk for it
/// ([`without_proxy`]): of one instant where the walk holds the table's
/// lock, and elsewhere that no entry the lookup matches stood through the
/// walk. A proxy entry added behind a read's lookup is not seen by that
/// read, and one added behind the resolution's last lookup by none. The
/// proxy listing is asked by no device: the kernel holds a proxy entry of
/// no device for every device, and a listing asked by a device leaves it
/// out. A proxy entry refuses its hop where it names the ENI's device or
/// no device, and one that names another device is held to its row and
/// passed over.
///
/// The ordinary listing and the lookup name the ENI by its device's name.
/// The read takes the interface index of the device of that name, on the
/// ENI's PCI function ([`Host::netdev_index_on`]), ahead of the ordinary
/// listing and again behind the lookup, and refuses where one of the two
/// gives none, as for a name the device holds as an alternative name
/// alone, or where they differ. A name stands for one device at a time,
/// and one that left the ENI's device and came back between two equal
/// readings was renamed twice. The kernel sends a uevent for a rename
/// before another rename starts, and `sys/kernel/uevent_seqnum` counts
/// every uevent sent on the host: the read takes that counter ahead of
/// the first index reading and behind the second, and refuses where it
/// moved or reads as no number. Between two equal readings under one
/// count both programs therefore asked for the ENI's device, and an entry
/// the lookup found refuses for its hop only behind them. The counter
/// counts the uevents of every device, so a device event elsewhere on the
/// host inside those readings refuses the read as well; the read is not
/// made again.
///
/// Each program of a read has the tool runner's 30 seconds (`LIMITS` in
/// `tool.rs`) from its own start: the proxy listing's runs together, the
/// ordinary listing, the lookup, and the second lookup of one hop on the
/// way to a refusal. The runs of a read that takes a MAC therefore have
/// 90 seconds together, and those of one that refuses 120 seconds and the
/// 5 seconds that a run it stops is awaited. The read's wait, the start
/// of each run, the last pass of each run's capture (`capture` in
/// `tool.rs`), the readings of the device's index and of the count of
/// uevents, and the reading of the listings stand outside those sums: no
/// deadline holds the read as a whole.
///
/// A hop
/// absent from both listings stays
/// unresolved, as does one whose
/// entry is `STALE`, `DELAY`, `PROBE`, `FAILED`, `INCOMPLETE` or in the
/// kernel's state zero, `NONE`, for which `ip` prints no `state` member. A
/// proxy entry returns `Neighbor` for its hop whether or not the hop holds
/// a MAC. An ordinary entry of a hop that holds a MAC from an earlier read
/// is passed over as it is, and one of a hop without a MAC returns
/// `Neighbor` where the bind refuses it: one with a
/// `state` of another count of words than one, or of a word outside the
/// two that resolve and the five that do not, with a `lladdr` that is no
/// MAC, `REACHABLE` or `PERMANENT` with no `lladdr`, or resolved to a MAC
/// that names no one station. The
/// output of both listings is held to the form ahead of any entry's
/// judgment: an unreadable listing, as one that `ip` flags as interrupted
/// is, since each is a listing run, and as a proxy listing is whose runs
/// settled on no array, lookups that end in anything but the not-found
/// of each hop or the entry of the first hop with one, a not-found of the
/// second run among those ends, a device that gives no index or two, a
/// count of uevents that moved across the two or reads as no number,
/// an output outside the form, an entry outside its row, an entry of the
/// proxy listing without the member `proxy`, an address that two entries
/// of one listing hold, or a `netdev`
/// that `batch` cannot pass as one word
/// returns `Unverifiable("neighbors")`.
fn read_neighbors(
    host: &Host,
    kernel: &dyn Kernel,
    eni: &Eni,
    hops: &mut [Hop],
    at: Instant,
) -> Result<(), EniError> {
    let unreadable = || EniError::Unverifiable("neighbors");
    let netdev = eni.netdev.as_str();
    let proxies = batch([["neigh", "show", "proxy"]]).ok_or_else(unreadable)?;
    let entries = batch([["neigh", "show", "dev", netdev, "nud", "all"]]).ok_or_else(unreadable)?;
    // The proxy listing's runs share the deadline of its first run, counted from that run's start,
    // so the wait for the read's instant ends ahead of the start.
    let wait = at.saturating_duration_since(kernel.now());
    if !wait.is_zero() {
        kernel.settle(wait);
        if kernel.now() < at {
            return Err(unreadable());
        }
    }
    let proxies = (kernel.start_settled_listing("ip", &IP_NEIGHBORS, None))
        .and_then(|ip| ip.feed(&proxies).finish())
        .map_err(|_| unreadable())?;
    // The ordinary listing and the lookup name the device. A rename sends its uevent before
    // another rename starts, so a name that gives the ENI's index on both sides of them, under a
    // count of uevents that stood from ahead of the first reading to behind the second, named the
    // ENI's device throughout.
    let counter = host.sys.join("kernel/uevent_seqnum");
    let sequence = || (host.kernel_text(&counter)).and_then(|text| text.parse::<u64>().ok());
    let index = || host.netdev_index_on(netdev, &eni.bdf);
    let before = sequence().ok_or_else(unreadable)?;
    let device = index().ok_or_else(unreadable)?;
    let entries = kernel
        .list_at("ip", &IP_NEIGHBORS, &entries, at)
        .map_err(|_| unreadable())?;
    let [proxies] = listing::arrays(&proxies).map_err(|_| unreadable())?;
    let [entries] = listing::arrays(&entries).map_err(|_| unreadable())?;
    let proxies = listing::proxies(&proxies).map_err(|_| unreadable())?;
    let entries = listing::neighbors(&entries, netdev).map_err(|_| unreadable())?;
    // A proxy entry refuses its hop whether or not an earlier read of the same resolution gave the
    // hop its MAC: one the listing shows here, and one the kernel finds for the hop below.
    let asked: Vec<Ipv4Addr> = hops.iter().map(|hop| hop.address).collect();
    let refuses = |entry: &&listing::Neighbor<'_>| {
        answers_on(entry, netdev) && asked.contains(&entry.address)
    };
    if let Some(entry) = proxies.iter().find(refuses) {
        return Err(EniError::Neighbor(entry.address));
    }
    // An entry the lookup found is the ENI's only where the name was: its refusal waits for that.
    let looked = without_proxy(kernel, netdev, &asked);
    if index() != Some(device) || sequence() != Some(before) {
        return Err(unreadable());
    }
    looked?;
    for entry in &entries {
        let address = entry.address;
        let Some(hop) = hops.iter_mut().find(|hop| hop.address == address) else {
            continue;
        };
        let refused = || EniError::Neighbor(address);
        if entry.proxy {
            return Err(refused());
        }
        if hop.mac.is_some() {
            continue;
        }
        let mac = match entry.link_address {
            Some(text) => Some(parse_mac(text).ok_or_else(refused)?),
            None => None,
        };
        hop.stale = false;
        // An entry with no `state` member is in the kernel's state zero, `NONE`. One whose member
        // holds no word is in a state the tool names none for, and refuses with every other count
        // of words than one.
        match entry.states.as_deref() {
            Some(["REACHABLE" | "PERMANENT"]) => {
                hop.mac = Some(mac.filter(|&mac| unicast(mac)).ok_or_else(refused)?);
            }
            None | Some(["STALE" | "DELAY" | "PROBE" | "FAILED" | "INCOMPLETE"]) => {
                hop.stale = true;
            }
            Some(_) => return Err(refused()),
        }
    }
    Ok(())
}

/// Whether a lookup of the proxy table for the device `netdev` matches
/// `entry`, a proxy entry: an entry of no device matches for every device
/// of its network namespace, and one of another device for none of this
/// one's addresses. A match is the table's alone: whether the host
/// replies to ARP for the address rests on its routes and forwarding too.
fn answers_on(entry: &listing::Neighbor<'_>, netdev: &str) -> bool {
    entry.device.is_none_or(|named| named == netdev)
}

/// Asks the kernel for the proxy entry of each of `hops` that a lookup
/// for the device `netdev` matches, and returns `Ok` only where it
/// answered for every one that it found none. One run of `ip IP_LOOKUPS`
/// makes one request for each hop, by the hop's address and the device
/// (`RTM_GETNEIGH` with `NTF_PROXY`, no dump), which the kernel answers
/// from one walk of the address's bucket, with no reply to resume: with
/// the entry of the device or of none, and with `ENOENT` where the walk
/// met neither, so an entry of another device alone reads as not found.
/// Through Linux 6.16 the walk holds the table's lock, and a not-found is
/// the table's at one instant. At 6.18 the walk stands under RCU, with no
/// lock against a writer: it meets each entry that stands through it, and
/// where one entry the lookup matches takes the place of another during
/// it, as an entry of no device that of the device's own, it can meet
/// neither. A not-found says there that no such entry stood through the
/// walk. No answer excludes a later entry.
///
/// Each command names the device, and `ip` resolves the name for each: it
/// reuses the index that its first link request cached, and resolves the
/// name again where that request gave it none. A run alone therefore
/// holds its hops to no one device: the index readings of
/// [`read_neighbors`] and its count of uevents do.
///
/// A hop is shown absent by its own two lines on the run's standard error
/// alone, [`NO_PROXY_ENTRY`] and the tool's line for the hop's command,
/// and that text holds those lines, in the hops' order, and nothing else.
/// It is the text of the `Other` error that a [`Kernel`] hands on for a
/// listing run's nonzero exit: a kernel that hands on another text there,
/// or captures none, shows no hop absent, and the read refuses. A run
/// that was stopped, or whose standard error holds any other text,
/// refuses with no second run.
/// The first hop that is not shown absent refuses, for its entry where a
/// run printed it. A run whose every command succeeded printed one array
/// for each hop, in the hops' order, and is read as it stands: each array
/// holds its hop's one entry, and the read refuses for the first hop. A
/// run in which one command failed hands out no output, so its first hop
/// not shown absent is asked once more alone; that second run admits
/// nothing, and a not-found in it refuses as every other answer does.
///
/// Each run stays inside the tool runner's bounds (`LIMITS` in
/// `tool.rs`): 30 seconds from its start and 1 MiB of each stream. A hop
/// shown absent takes 63 bytes or fewer, up to the 99,999th, so a run
/// answers for at least 16,644 hops, more than one run of the ordinary
/// listing has room for the entries of ([`IP_NEIGHBORS`]). A read of more
/// hops than a run answers for refuses.
///
/// # Errors
///
/// `Neighbor` for the first hop with an entry, where the kernel printed
/// that one entry; `Unverifiable("neighbors")` for every other end: a run
/// that fails to start or passes a bound, another text on its standard
/// error, such as that of a device the host lacks, of a refused or of an
/// unknown request, an output outside the form, an entry of another
/// address or of another device, and a second run that does not print
/// the entry it asks for, a not-found among its ends.
pub(super) fn without_proxy(
    kernel: &dyn Kernel,
    netdev: &str,
    hops: &[Ipv4Addr],
) -> Result<(), EniError> {
    let unreadable = || EniError::Unverifiable("neighbors");
    let asked: Vec<String> = hops.iter().map(Ipv4Addr::to_string).collect();
    let ask = |asked: &[String]| {
        let lookup = |hop| ["neigh", "get", "proxy", hop, "dev", netdev];
        let input = batch(asked.iter().map(|hop| lookup(hop.as_str())));
        let input = input.ok_or(io::ErrorKind::InvalidInput)?;
        kernel.list("ip", &IP_LOOKUPS, &input)
    };
    let answer = ask(&asked);
    let told = match &answer {
        Ok(_) => String::new(),
        // The runner answers a listing run that ended with a failure, behind an input it wrote
        // whole, with the run's standard error read to its end.
        Err(error) if error.kind() == io::ErrorKind::Other => error.to_string(),
        Err(_) => return Err(unreadable()),
    };
    let (mut rest, mut unshown) = (told.as_str(), None);
    for at in 0..asked.len() {
        let absent = format!("{NO_PROXY_ENTRY}\nCommand failed -:{}\n", at + 1);
        match rest.strip_prefix(&absent) {
            Some(behind) => rest = behind,
            None => unshown = unshown.or(Some(at)),
        }
    }
    if !rest.is_empty() {
        return Err(unreadable());
    }
    let Some(at) = unshown else {
        return Ok(());
    };
    // A run whose every command succeeded printed one array a hop. One in which a command failed
    // hands out no output, and its first hop not shown absent is asked once more alone.
    let (printed, found) = match answer {
        Ok(printed) => (printed, hops),
        Err(_) => {
            let again = ask(&asked[at..=at]).map_err(|_| unreadable())?;
            (again, &hops[at..=at])
        }
    };
    let arrays = listing::arrays_of(&printed, found.len()).map_err(|_| unreadable())?;
    for (hop, entries) in found.iter().zip(&arrays) {
        let entries = listing::proxies(entries).map_err(|_| unreadable())?;
        let own =
            |entry: &listing::Neighbor<'_>| entry.address == *hop && answers_on(entry, netdev);
        if !matches!(&entries[..], [entry] if own(entry)) {
            return Err(unreadable());
        }
    }
    Err(EniError::Neighbor(hops[at]))
}

/// The lines of `text`, each up to a newline or the text's end, from one
/// search of the text for newlines. A carriage return before a newline
/// stays at its line's end, and a text that ends in a newline yields an
/// empty last line.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut start = 0;
    memchr::memchr_iter(b'\n', text.as_bytes())
        .chain([text.len()])
        .map(move |end| {
            let line = &text[start.min(end)..end];
            start = end + 1;
            line
        })
}

/// What the kernel derives an address's local-table entries from.
struct Assigned {
    local: u32,
    /// The bits of an address below the prefix.
    host_bits: u32,
    /// The address's `brd`.
    broadcast: Option<Ipv4Addr>,
}

impl Assigned {
    /// Reads `captured`, an address specification as
    /// [`listing::Addressed::addresses`] holds it;
    /// `None` for one with no prefix length, an address that is no IPv4
    /// address or a prefix length that is no number. A prefix length of 32
    /// or more leaves no host bits.
    fn read(captured: &str) -> Option<Self> {
        let mut words = captured.split_whitespace();
        let (local, prefix) = words.next()?.split_once('/')?;
        let local = u32::from(local.parse::<Ipv4Addr>().ok()?);
        let host_bits = u32::MAX.checked_shr(prefix.parse().ok()?).unwrap_or(0);
        let broadcast = words.skip_while(|word| *word != "brd").nth(1);
        Some(Self {
            local,
            host_bits,
            broadcast: broadcast.and_then(|broadcast| broadcast.parse().ok()),
        })
    }

    /// The addresses the kernel derives a local-table `broadcast` entry
    /// for: the address's `brd`, unless that is 255.255.255.255 or
    /// 0.0.0.0, and, below a /31 prefix whose network lies outside
    /// 0.0.0.0/8, the last address of its prefix. A secondary address
    /// shares its primary's prefix, so it names the same last address.
    fn broadcasts(&self) -> impl Iterator<Item = u32> {
        let network = self.local & !self.host_bits;
        let last = (self.host_bits > 1 && network >> 24 != 0).then_some(network | self.host_bits);
        let brd = self.broadcast.map(u32::from);
        brd.filter(|brd| !matches!(*brd, 0 | u32::MAX))
            .into_iter()
            .chain(last)
    }
}

/// Whether `words` read as the kernel prints a local-table entry it derives
/// from one of `addresses`, the captured addresses in the kernel's order:
/// `local <address> table local proto kernel scope host src <primary>` for
/// the address itself, and `broadcast <entry> table local proto kernel
/// scope link src <primary>` for each of its
/// [`broadcasts`](Assigned::broadcasts). The primary is the first of
/// `addresses` with
/// the address's prefix length and network. It supplies `src` for every
/// address with that prefix length and network.
fn derived_entry(addresses: &[Assigned], words: &[&str]) -> bool {
    let [
        kind,
        entry,
        "table",
        "local",
        "proto",
        "kernel",
        "scope",
        scope,
        "src",
        src,
    ] = *words
    else {
        return false;
    };
    let (Ok(entry), Ok(src)) = (entry.parse::<Ipv4Addr>(), src.parse::<Ipv4Addr>()) else {
        return false;
    };
    addresses.iter().any(|address| {
        let network = address.local | address.host_bits;
        let derives = match (kind, scope) {
            ("local", "host") => u32::from(entry) == address.local,
            ("broadcast", "link") => address
                .broadcasts()
                .any(|derived| derived == u32::from(entry)),
            _ => false,
        };
        let primary = || {
            addresses.iter().find(|other| {
                other.host_bits == address.host_bits && other.local | other.host_bits == network
            })
        };
        derives && primary().is_some_and(|primary| primary.local == u32::from(src))
    })
}

/// The words `ip` prints for `route`, a route of the tool's JSON, with
/// no names file and without its device: the type unless it is unicast,
/// the destination, `tos`, `via` with the gateway, and with its family
/// ahead of it where that is another than the route's, `table` outside
/// the main table, with `local` for the local table and the number for
/// every other, `proto` unless it is the protocol of a route added with
/// no such word, `scope` unless it is global, `src`, `metric`, each flag
/// but `linkdown` and `dead`, which follow the state of the device's link,
/// `realm` or `realms`, and, where `message` is given, the metrics. A
/// protocol and a scope print under the name
/// `ip` holds built in for the number ([`names::protocol`],
/// [`names::scope`]) and under the number where it holds none, so no name
/// of a host's file stands in a word. The words hold no encapsulation, no
/// next hop and no nexthop object: the members of those stand
/// in the route, and a route of the device that holds one is refused
/// ahead of its words ([`REPLAYED`]).
///
/// `message` is the route's message of the route dump ([`saved`]), which
/// holds the mask of the route's locked metrics, where the tool's JSON
/// holds the lock in no member: the bit at a metric's number is set where
/// the metric is locked. Each metric prints as its name, `lock` where it
/// is locked, and its value, in the tool's order, which is the order of
/// the members: `mtu`, `window`, `rtt`, `rttvar`, `ssthresh`, `cwnd`,
/// `advmss`, `reordering`, `hoplimit`, `initcwnd`, `features` with each
/// feature, `rto_min`, `initrwnd`, `quickack`, `congctl` and
/// `fastopen_no_cookie`. With no `message`, for a route that is not the
/// device's, the words hold no metric.
///
/// The listing and the dump are two processes, so the metrics of the
/// listing are held against the message's: each metric of the message
/// stands in the listing, a member's number is the number the message
/// holds for the metric, and 0 for a locked metric that the message does
/// not hold, which is what `print_rta_metrics` of iproute2 prints for
/// it; the congestion control is the name the message's payload holds;
/// and the features the listing names by `ecn` and `tcp_usec_ts` are the
/// message's whole number. The tool prints three values otherwise than
/// the kernel holds them: `rtt` as an eighth and `rttvar` as a fourth of
/// the kernel's number, and the features that hold another bit with a
/// member of the whole number. Each is held to the message as every
/// other member is, so a route of the device with one of those gives no
/// words here, but for an `rtt` or an `rttvar` of 0, and the typed route
/// refuses each of them for what a release would replay.
///
/// These are the words a capture records for a route of the device, and
/// [`RouteWords::captured`] judges them as it judges a listed line. On a
/// host whose names files name no protocol and no scope otherwise, they
/// are the words `ip` prints for the route in a listing by device.
///
/// `None` for a type that is none of the kernel's, for a type of service
/// in another form than `0x` and two hexadecimal digits, for a member
/// whose string is no one word, which a record would hold as two, for a
/// metric the tool prints under no name of that list or with a value of
/// another type than the tool gives it, for a lock on anything but a
/// metric the route holds, for a member whose value is not the one the
/// tool prints for the message's, and for a metric of the message that
/// the listing does not hold.
fn written(route: &listing::Route<'_>, message: Option<&saved::Saved>) -> Option<Vec<String>> {
    let word = |text: &str| {
        let whole = !text.is_empty() && !text.contains(char::is_whitespace);
        whole.then(|| text.to_owned())
    };
    let mut words = Vec::new();
    if route.kind != UNICAST {
        let (_, kind) = TYPES.iter().find(|(number, _)| *number == route.kind)?;
        words.push((*kind).to_owned());
    }
    words.push(word(route.destination)?);
    if let Some(tos) = route.tos {
        let digits = tos.strip_prefix("0x")?;
        let hexadecimal = |digit: u8| digit.is_ascii_digit() || (b'a'..=b'f').contains(&digit);
        if digits.len() != 2 || !digits.bytes().all(hexadecimal) {
            return None;
        }
        words.extend(["tos".to_owned(), tos.to_owned()]);
    }
    if let Some(gateway) = route.gateway {
        words.extend(["via".to_owned(), word(gateway)?]);
    }
    if let Some((family, host)) = route.via {
        words.extend(["via".to_owned(), word(family)?, word(host)?]);
    }
    match route.table {
        listing::MAIN => {}
        LOCAL_TABLE => words.extend(["table".to_owned(), "local".to_owned()]),
        table => words.extend(["table".to_owned(), table.to_string()]),
    }
    let named = |name: Option<&str>, number: u32| name.map_or(number.to_string(), str::to_owned);
    if route.protocol != BOOT {
        let protocol = named(names::protocol(route.protocol), route.protocol);
        words.extend(["proto".to_owned(), protocol]);
    }
    if route.scope != 0 {
        let scope = named(names::scope(route.scope), route.scope);
        words.extend(["scope".to_owned(), scope]);
    }
    if let Some(source) = route.source {
        words.extend(["src".to_owned(), word(source)?]);
    }
    if let Some(metric) = route.metric {
        words.extend(["metric".to_owned(), metric.to_string()]);
    }
    for flag in &route.flags {
        if !matches!(*flag, "linkdown" | "dead") {
            words.push(word(flag)?);
        }
    }
    match route.realms {
        None => {}
        Some((None, to)) => words.extend(["realm".to_owned(), word(to)?]),
        Some((Some(from), to)) => {
            words.extend(["realms".to_owned(), word(&format!("{from}/{to}"))?]);
        }
    }
    if let Some(message) = message {
        let locks = message.locks;
        // The payload of the message's metric at `number`.
        let held = |number: u32| {
            let numbered = |(held, _): &&(u16, Vec<u8>)| u32::from(*held) == number;
            (message.metrics.iter().find(numbered)).map(|(_, payload)| &payload[..])
        };
        // The number the message holds for the metric at `number`: the tool reads a locked
        // metric that the message does not hold as 0.
        let kept = |number: u32| match held(number) {
            None => (locks & (1 << number) != 0).then_some(0),
            Some(payload) => Some(u32::from_ne_bytes(payload.try_into().ok()?)),
        };
        // The bits of `locks` that no metric of the route has answered for, and the metrics
        // the listing holds, each as the bit at its number.
        let (mut unmet, mut listed) = (locks, 0u32);
        // The number of the metric printed last: the features of a route are one metric.
        let mut last = 0;
        // The features the listing names by a member of their own.
        let mut featured = 0;
        for (name, value) in route.metrics.unwrap_or_default() {
            let (number, metric) = METRICS.iter().find_map(|(metric, number, names)| {
                (names.contains(&name.as_str())).then_some((*number, *metric))
            })?;
            if number != last {
                words.push(metric.to_owned());
                if locks & (1 << number) != 0 {
                    words.push("lock".to_owned());
                }
            }
            (last, unmet, listed) = (number, unmet & !(1 << number), listed | 1 << number);
            words.push(match (name.as_str(), value) {
                ("ecn", listing::Value::Null) => {
                    featured |= ECN;
                    name.clone()
                }
                ("tcp_usec_ts", listing::Value::Null) => {
                    featured |= TCP_USEC_TS;
                    name.clone()
                }
                ("features", listing::Value::String(text)) => word(text)?,
                ("congestion", listing::Value::String(text)) => {
                    // The payload is the name and the byte that ends it.
                    let named = held(number)?.split(|byte| *byte == 0).next()?;
                    if named != text.as_bytes() {
                        return None;
                    }
                    word(text)?
                }
                (_, listing::Value::Number(value))
                    if number != FEATURES && number != CONGESTION =>
                {
                    if u64::from(kept(number)?) != *value {
                        return None;
                    }
                    value.to_string()
                }
                _ => return None,
            });
        }
        if unmet != 0 {
            return None;
        }
        // The two features are the message's whole number: one that holds another bit is
        // another route than these words name.
        if listed & (1 << FEATURES) != 0 && kept(FEATURES)? != featured {
            return None;
        }
        // A metric of the message that the listing does not hold came between the two.
        let answered = |(number, _): &(u16, Vec<u8>)| {
            let number = u32::from(*number);
            number < u32::BITS && listed & (1 << number) != 0
        };
        if !message.metrics.iter().all(answered) {
            return None;
        }
    }
    Some(words)
}

/// Whether `by_device`, the routes of the listing by the device at
/// `index`, and `listed`, the routes of the complete listing, hold the
/// same routes of the device: `None` where they do not, and otherwise
/// whether a route of `by_device` stands in another table than main with
/// no encapsulation, which shows that listing to be of every table.
///
/// The listing by device is a check and never the source: no listing by
/// device is taken as the whole of a device's routes. The tool prints
/// each route of it without a `dev`, and a route of the device's kind in
/// it that names a device is none of its form. The two listings have to
/// hold the same routes of the device, each as often, by the words a
/// record keeps of a route ([`written`]) and by its metrics, whose lock
/// the tool prints in neither. An entry the kernel derives from
/// `assigned`, the device's addresses, in another table than main counts
/// in neither listing: the kernel makes it again with the address.
///
/// A route of a type that belongs to no device stands in a listing by
/// device only where the tool prints it there ([`DEVICE_LESS`]), so the
/// complete listing may hold one that this listing lacks. One that this
/// listing holds is judged as the complete listing's is: through a
/// nexthop object that names this device or none it refuses, and so does
/// one the complete listing does not hold. A multipath route with a next
/// hop on the device refuses as it does in the complete listing, and
/// every other multipath route is the complete listing's to judge.
fn agrees(
    by_device: &[listing::Route<'_>],
    listed: &[listing::Route<'_>],
    index: u32,
    assigned: &[Assigned],
) -> Option<bool> {
    let device_less = |words: &[String]| {
        let kind = words.first().map(String::as_str);
        DEVICE_LESS.iter().any(|less| kind == Some(less))
    };
    let derived = |route: &listing::Route<'_>, words: &[String]| {
        let spelled: Vec<&str> = words.iter().map(String::as_str).collect();
        route.table != listing::MAIN && derived_entry(assigned, &spelled)
    };
    let (mut unclaimed, mut witnessed) = (Vec::new(), false);
    for route in by_device {
        witnessed |= route.table != listing::MAIN && !route.encapsulated;
        if !route.hops.is_empty() {
            if route.hops.contains(&index) {
                return None;
            }
            continue;
        }
        let words = written(route, None)?;
        if device_less(&words) {
            let same = |other: &listing::Route<'_>| {
                (other.device, other.object) == (route.device, route.object)
                    && written(other, None).as_ref() == Some(&words)
            };
            let own = route.object && route.device.is_none_or(|on| on == index);
            if own || !listed.iter().any(same) {
                return None;
            }
            continue;
        }
        if route.device.is_some() {
            return None;
        }
        if !derived(route, &words) {
            unclaimed.push((words, route.metrics));
        }
    }
    let own = |route: &&listing::Route<'_>| route.device == Some(index) && route.hops.is_empty();
    for route in listed.iter().filter(own) {
        let words = written(route, None)?;
        if device_less(&words) || derived(route, &words) {
            continue;
        }
        let claimed = (unclaimed.iter())
            .position(|(own, metrics)| *own == words && *metrics == route.metrics)?;
        unclaimed.swap_remove(claimed);
    }
    unclaimed.is_empty().then_some(witnessed)
}

/// Whether `saved`, a route of the route dump, is `route`, a route of the
/// JSON listing, on the device at `index`: the two name one route where
/// they hold one type, one destination with its prefix length, one type
/// of service, one table, one metric, and the message names that device.
/// The kernel holds no two routes of one table that agree in all of
/// those.
fn saves(saved: &saved::Saved, route: &listing::Route<'_>, index: u32) -> bool {
    let tos = match route.tos {
        None => Some(0),
        Some(tos) => (tos.strip_prefix("0x")).and_then(|tos| u8::from_str_radix(tos, 16).ok()),
    };
    let (address, length) = saved.destination;
    network(route.destination) == Some((address, u32::from(length)))
        && tos == Some(saved.tos)
        && route.kind == u32::from(saved.kind)
        && route.table == saved.table
        && route.metric.unwrap_or(0) == saved.metric
        && saved.device == Some(index)
}

/// Whether `word` is a decimal priority followed by a colon, as `ip -o`
/// leads a rule, `32765:`. A
/// route's first word is its destination, which for an IPv6 host route
/// such as `2001:db8::` also ends in a colon.
pub(super) fn priority(word: &str) -> bool {
    (word.strip_suffix(':')).is_some_and(|number| number.parse::<u32>().is_ok())
}

fn first_word(line: &str, plain: bool) -> Option<&str> {
    if plain {
        line.split_ascii_whitespace().next()
    } else {
        line.split_whitespace().next()
    }
}

/// Checks the output of `ip IP_SHOW6` for the device `netdev` at the
/// interface index `index`, whose alternative names are `altnames` and
/// whose one link-local address is `link_local`. The output is held to
/// the closed form, and each link, route and rule to its row, ahead of
/// any judgment. A route is the device's where its `dev` names the link
/// at the device's index. Each IPv6 route of the device must be one of
/// the kernel's own entries ([`kernel_entry6`]): a route a user labels
/// with the kernel's protocol under a gateway, next hops or another
/// metric fails the check, because the kernel regenerates only its own
/// entries when the device returns. The check also fails if an IPv6 rule
/// names the device ([`selects`]) or is attached to a name that no link
/// of the listing holds ([`unheld`]). The check returns whether a route of
/// the listing stands in another table than main, which shows the listing
/// to be of every table, and how many routes of the device the listing
/// holds of each of the kernel's three entries, by the entry's place in
/// [`kernel_entry6`].
///
/// # Errors
///
/// `"ip"` for an output outside the form, for a link outside its row and
/// for a link listing that holds no link at the device's index;
/// `"tables"` for a route without its `table` member, as a listing of
/// one table prints each, which is judged ahead of that route's other
/// members; `"routes"` for any other route outside its row, a `table`
/// that is no number in a string, a string `encap` and a device's name
/// that no link or two links carry among them, for a multipath route with a
/// next hop on the device, for a route that names neither a device nor
/// a next hop and for a
/// route of the device that is none of the kernel's own entries; and
/// `"rules"` for a rule outside its row, for one that names the device
/// or its link-local address, and for one that is attached to a name no
/// link of the listing holds.
fn ipv6_state(
    output: &str,
    index: u32,
    netdev: &str,
    altnames: &[String],
    link_local: Option<Ipv6Addr>,
) -> Result<(bool, [usize; 3]), EniError> {
    let [links, routes, rules] =
        listing::arrays(output).map_err(|_| EniError::Unverifiable("ip"))?;
    let links = listing::links(&links).map_err(|_| EniError::Unverifiable("ip"))?;
    // Whose route a route is, and by which names a rule selects the device, rest on the link at
    // the device's index. A listing with no link there answers neither.
    let own =
        (links.iter().find(|link| link.index == index)).ok_or(EniError::Unverifiable("ip"))?;
    let routes = listing::routes(&routes, &links).map_err(|refusal| match refusal {
        listing::Refusal::NoTable => EniError::Unverifiable("tables"),
        _ => EniError::Unverifiable("routes"),
    })?;
    let rules = listing::rules(&rules).map_err(|_| EniError::Unverifiable("rules"))?;
    let (mut witnessed, mut admitted) = (false, [0; 3]);
    for route in &routes {
        witnessed |= route.table != listing::MAIN;
        // The bind removes a multipath route whole with one next hop on the device, and a route
        // that names no device may be the device's: release replays no IPv6 route, the device's
        // own beside the kernel's entries among them.
        if route.hops.contains(&index) || (route.device.is_none() && route.hops.is_empty()) {
            return Err(EniError::Unverifiable("routes"));
        }
        if route.device == Some(index) {
            let entry = kernel_entry6(route, link_local).ok_or(EniError::Unverifiable("routes"))?;
            admitted[entry] += 1;
        }
    }
    if (rules.iter())
        .any(|rule| selects(rule, netdev, altnames, Some(own), link_local) || unheld(rule, &links))
    {
        return Err(EniError::Unverifiable("rules"));
    }
    Ok((witnessed, admitted))
}

/// Whether `line`, a printed IPv4 rule, shows `rule`, a rule of the JSON
/// listing of the IPv4 rules, by what the tool prints in both forms. The
/// line leads with the rule's priority. Behind the priority, and behind
/// a `not`, it holds `from` with the rule's source and, where the rule
/// holds a destination and only there, `to` with it; an address is
/// compared ahead of its prefix length, which the JSON form gives in a
/// member of its own. For each of `iif` and `oif` the line holds that
/// word with the words of the rule's name directly behind it where the
/// rule holds the member, and holds the word nowhere where it does not.
///
/// The match is one of words, and several rules can stand at one
/// priority. What still collides: two rules at one priority with the
/// same source, destination, `iif` and `oif`, which differ in a member
/// the match does not read, as the table, or in a prefix length; and a
/// name with white space, whose line holds the words of a shorter name
/// and of what follows it. A class that lists one such rule as its line
/// then lists the other by no members. Everywhere else the match errs to
/// the other side: where the two forms print an address differently, or
/// the word `iif` or `oif` stands in a line as a name, the line shows no
/// rule that it should, its own among them, and the class lists that
/// rule twice, by its line and by its members, and leaves none out.
fn shows(line: &str, rule: &listing::Rule<'_>) -> bool {
    let words: Vec<&str> = line.split_ascii_whitespace().collect();
    let Some((first, rest)) = words.split_first() else {
        return false;
    };
    let leads =
        (first.strip_suffix(':')).is_some_and(|digits| digits.parse().ok() == Some(rule.priority));
    let rest = rest.strip_prefix(&["not"]).unwrap_or(rest);
    // An address of the line stands ahead of its prefix length.
    fn address(word: &str) -> Option<&str> {
        word.split('/').next()
    }
    let placed = match (rest, rule.destination) {
        (["from", source, "to", destination, ..], Some(held)) => {
            address(source) == Some(rule.source) && address(destination) == Some(held)
        }
        (["from", _, "to", ..], None) => false,
        (["from", source, ..], None) => address(source) == Some(rule.source),
        _ => false,
    };
    let selected = |selector: &str, name: Option<&str>| match name {
        Some(name) => {
            let name: Vec<&str> = name.split_ascii_whitespace().collect();
            (words.windows(name.len() + 1))
                .any(|window| window[0] == selector && window[1..] == name[..])
        }
        None => !words.contains(&selector),
    };
    leads && placed && selected("iif", rule.incoming) && selected("oif", rule.outgoing)
}

/// Whether `rule`, of either family, is attached to a device by a name
/// that no device of `links` holds, the link listing of the rules' own
/// process: its `iif`
/// or its `oif` stands without the kernel's mark of a detached name and
/// is no link's name or alternative name. The kernel resolves the name a
/// rule selects by to a device's index when the rule is made and matches
/// by that index from then on. Its mark of a detached name says that the
/// rule is attached to no device by that selector, and not that no
/// device holds the name:
/// a rule made by an alternative name stays attached to its device once
/// that name is taken off, with no mark, and the listing then shows no
/// device for it. That device may be the ENI: the bind would then detach
/// the rule, and no release attaches it again. A rule whose name another
/// device holds by
/// now is not such a rule, also where the kernel still has it attached
/// to the ENI: no listing shows the index a rule is attached to.
fn unheld(rule: &listing::Rule<'_>, links: &[listing::Link<'_>]) -> bool {
    let lost = |name: Option<&str>, detached: bool| {
        name.is_some_and(|name| !detached && !links.iter().any(|link| link.holds(name)))
    };
    lost(rule.incoming, rule.incoming_detached) || lost(rule.outgoing, rule.outgoing_detached)
}

/// Whether `rule`, of either family, selects by the device `netdev`, by one of its
/// alternative names `altnames`, as the device's address listing gives
/// them, or by a name that `link` holds, the link at the device's index
/// in the link listing of the rules' own process; or holds the device's
/// link-local address `link_local` as its source or its destination,
/// which an IPv4 rule, read with no such address, does not. The
/// kernel keeps the name a rule selects by as the rule was given it, and
/// the tool prints it whole as the member `iif` or `oif`, so a name is
/// compared whole. The two listings are two processes: a name the device
/// gains between them stands in one alone, and a rule that selects by a
/// name of either is the device's. A name the device gains behind both is
/// in neither.
fn selects(
    rule: &listing::Rule<'_>,
    netdev: &str,
    altnames: &[String],
    link: Option<&listing::Link<'_>>,
    link_local: Option<Ipv6Addr>,
) -> bool {
    let named = |name: &str| {
        name == netdev
            || altnames.iter().any(|held| held == name)
            || link.is_some_and(|link| link.holds(name))
    };
    let local = |address: &str| {
        (address.parse().ok()).is_some_and(|address: Ipv6Addr| link_local == Some(address))
    };
    rule.incoming.is_some_and(named)
        || rule.outgoing.is_some_and(named)
        || local(rule.source)
        || rule.destination.is_some_and(local)
}

/// Which entry the kernel keeps of its own for the device `route`, a
/// route of the device in the IPv6 listing, reads as, by its place among
/// the three, or `None` where it reads as none: the main table's
/// `fe80::/64` at metric 256 and the local table's `local` entry of the
/// device's one link-local address `link_local` at metric 0, and the
/// local table's `multicast ff00::/8` at metric 256, which a device can
/// hold with or without an address. Each holds the kernel's protocol, the
/// global scope, the preference `medium`, each of the flags `linkdown`
/// and `dead` once at the most and no other flag, and exactly these nine
/// members, `flags` among them: the tool prints that member on every
/// route under `-details`. The check holds a route to the shape of an
/// entry the kernel makes again; it does not show who wrote the route.
fn kernel_entry6(route: &listing::Route<'_>, link_local: Option<Ipv6Addr>) -> Option<usize> {
    const MEMBERS: [&str; 9] = [
        "type", "dst", "dev", "table", "protocol", "scope", "metric", "flags", "pref",
    ];
    let flags = matches!(
        route.flags[..],
        [] | ["linkdown" | "dead"] | ["linkdown", "dead"] | ["dead", "linkdown"]
    );
    let own = route.holds_exactly(&MEMBERS)
        && route.protocol == KERNEL
        && route.scope == 0
        && route.holds("pref", "medium")
        && flags;
    let entry = match (route.kind, route.destination, route.table, route.metric) {
        (UNICAST, "fe80::/64", listing::MAIN, Some(256)) => link_local.map(|_| 0),
        (LOCAL, address, LOCAL_TABLE, Some(0)) => (address.parse().ok())
            .filter(|address: &Ipv6Addr| link_local == Some(*address))
            .map(|_| 1),
        (MULTICAST, "ff00::/8", LOCAL_TABLE, Some(256)) => Some(2),
        _ => None,
    };
    entry.filter(|_| own)
}

/// What a capture takes from `output`, the JSON of the address listing of
/// `netdev`: the device's alternative names and its IPv4 addresses, as
/// [`listing::addressed`] reads them. The capture and the classes of a
/// refusal both read the listing here.
///
/// # Errors
///
/// `Unverifiable` with the word of an address outside its row; `"ip"` for
/// a listing outside the closed form, of another device or with no
/// `addr_info` array; and `"text"` for an alternative name that holds a
/// line feed or no word. `ip` prints the name a rule selects by as it
/// stands in the
/// rule's line, so a rule that selects by a name with a line feed prints
/// over two
/// lines, and where an index leads the second, as behind the name of a line
/// feed and `7:`, both read as rules' lines and no word of either is a
/// word of the name: the rules would name no name of the device. A name of
/// ASCII whitespace alone, or of no byte, gives [`rule_names`] no word, so
/// a rule that selects by it would name no name of the device either.
fn addressed(output: &str, netdev: &str) -> Result<listing::Addressed, EniError> {
    let read = || {
        let [devices] = listing::arrays(output)?;
        listing::addressed(&devices, netdev)
    };
    let device = read().map_err(|refusal| match refusal {
        listing::Refusal::Address(word) => EniError::Unverifiable(word),
        _ => EniError::Unverifiable("ip"),
    })?;
    let unprinted =
        |name: &String| name.contains('\n') || name.split_ascii_whitespace().next().is_none();
    if device.altnames.iter().any(unprinted) {
        return Err(EniError::Unverifiable("text"));
    }
    Ok(device)
}

/// The route types that name no device. `ip` lists a route of one by its
/// type. A listing by device can hold one: `ip` from 6.10 on passes a
/// route with no device and no next hops through its own filter by
/// device, and so prints each such route that the kernel sends it. A dump
/// that is not strict, as under `-batch`, sends every route. The strict
/// dump that `ip` asks for a command of its arguments, the form of each
/// IPv4 listing here, is filtered by the kernel, which by its source
/// (`fn_trie_dump_leaf`, Linux 5.14 to 6.12) sends no route of which no
/// next hop uses the device. The capture passes such a route over
/// wherever a listing holds it.
const DEVICE_LESS: [&str; 6] = [
    "blackhole",
    "unreachable",
    "prohibit",
    "throw",
    "nat",
    "xresolve",
];

/// The fields one listed IPv4 route holds for the capture and for release:
/// `ip route show` prints a route's type when it is not unicast, then its
/// destination, then its attributes, each a word or a word and its value.
struct RouteWords<'r> {
    /// The type word, such as `multicast`; a unicast route lists none.
    kind: Option<&'r str>,
    destination: &'r str,
    /// The route's own type of service, as listed, and its metric.
    tos: Option<&'r str>,
    metric: Option<&'r str>,
    /// The gateway `via` names, and whether it is an IPv6 address.
    gateway: Option<&'r str>,
    inet6: bool,
    onlink: bool,
    /// The listed scope; `ip` lists none for scope global.
    scope: Option<&'r str>,
    /// The listed table, where `None` is the main table.
    table: Option<&'r str>,
    /// `ip` prints a route's `encap` block behind its destination, ahead of
    /// the route's own type of service, gateway, device and what follows,
    /// so a read can mistake an encapsulation `tos` or a `seg6local` `table`
    /// for a route attribute.
    encap: bool,
    /// Whether an `encap` block names a program, behind `in`, `out`,
    /// `xmit` or `endpoint`. `ip` prints a program's annotation as it
    /// stands, with its spaces and its newlines, and the read takes its
    /// first word as the name: each word behind it may be the annotation's
    /// and read as an attribute of the route, its device, table, metric,
    /// source and next hops among them. A capture and a release's route
    /// read refuse a route with this mark and rely on no other field of it.
    annotated: bool,
    /// The route's own preferred source address, `src`, which `ip` prints
    /// ahead of a multipath route's next hops. A `src` behind a `nexthop`
    /// word is the source a tunnel block of that next hop names, and is no
    /// source of the route.
    source: Option<&'r str>,
    /// Whether the route goes through a nexthop object, `nhid N`, and the
    /// device a listing that is not by device names with `dev`.
    object: bool,
    device: Option<&'r str>,
    dev_word_at: usize,
    /// How many next hops a multipath route lists, each behind a `nexthop`
    /// word that is no other word's value, and the device each names.
    nexthops: usize,
    hops: Vec<&'r str>,
    /// The listed words of a strictly read route without the `linkdown` and
    /// `dead` state flags; empty for any other read.
    words: Vec<&'r str>,
}

/// The scope numbers the kernel orders routes by: a gateway is reached
/// through a route at `link` or `host`.
const LINK: u8 = 253;
const HOST: u8 = 254;

/// The smallest MTU at which the kernel holds IPv6 state for a device. On a
/// device below it the kernel refuses a route through an IPv6 gateway, and
/// keeps listing one added at a larger MTU.
const IPV6_MIN_MTU: u32 = 1280;

/// `named_scope` maps `ip`'s built-in scope names to numbers.
fn named_scope(scope: &str) -> Option<u8> {
    match scope {
        "global" => Some(0),
        "site" => Some(200),
        "link" => Some(LINK),
        "host" => Some(HOST),
        "nowhere" => Some(255),
        _ => None,
    }
}

/// The number of a scope listed under one of `ip`'s own names or as a
/// number, and `None` for a name the host's `rt_scopes` gives.
fn scope_number(scope: &str) -> Option<u8> {
    named_scope(scope).or_else(|| scope.parse().ok())
}

/// The network and prefix length of `prefix`, a destination or an address
/// with its prefix length as `ip` lists it; `None` for any other text.
fn network(prefix: &str) -> Option<(u32, u32)> {
    if prefix == "default" {
        return Some((0, 0));
    }
    let (address, length) = prefix.split_once('/').unwrap_or((prefix, "32"));
    let address = address.parse::<Ipv4Addr>().ok()?;
    let length = length.parse::<u32>().ok().filter(|length| *length <= 32)?;
    Some((u32::from(address) & mask(length), length))
}

/// The number `text` spells in canonical decimal: digits only, with a
/// leading zero only for `0`. `ip` reads a prefix length and a route's
/// numeric words in base 0: it reads `010` as 8 and refuses `08`. Release
/// replays each word as recorded.
fn canonical(text: &str) -> Option<u32> {
    super::canonical_number(text.as_bytes())
}

fn prefix_length(text: &str) -> Option<u32> {
    canonical(text).filter(|length| *length <= 32)
}

/// The bits of an address that a prefix of `length` bits holds, for a
/// `length` of at most 32.
fn mask(length: u32) -> u32 {
    u32::MAX.checked_shl(32 - length).unwrap_or(0)
}

/// Whether the network and prefix length [`network`] returned hold
/// `address`.
fn holds((network, length): (u32, u32), address: u32) -> bool {
    address & mask(length) == network
}

impl<'r> RouteWords<'r> {
    /// Reads `listed`, the words of one listed route.
    ///
    /// The read takes the word after `proto`, `tos` and `congctl` as a
    /// value, whatever it spells, because `ip` lists those by the names the
    /// host's tables give. `linkdown` and `dead` where an attribute may
    /// stand are state flags, which the read leaves out of the words it
    /// keeps. It returns `None` for an attribute with no value and for a
    /// strictly read multipath route's `nexthop`.
    ///
    /// A `strict` read judges the words of a route of the device and keeps
    /// them for release, and [`replays_unchanged`](Self::replays_unchanged)
    /// judges its type, table and scope. It returns `None` for every word
    /// outside the attributes `ip route replace` takes back as the same
    /// route: a destination, a `via`
    /// gateway, `proto`, `scope` as `host`, `link`, `global`, `site`,
    /// `nowhere` or a number, `src`, `metric`, `tos`, `onlink`, `table`, a
    /// numeric `realm`, `realms` with both sides numeric and at most 255,
    /// the metrics `mtu`, `advmss`, `window`, `ssthresh`, `cwnd`,
    /// `initcwnd`, `initrwnd`, `reordering`, `hoplimit` and `congctl`, each
    /// with an optional `lock`, `quickack` and `fastopen_no_cookie` of `0`
    /// or `1`, and `features` of one feature word. `ip` lists the other
    /// attributes in words its parser refuses or reads as another value:
    /// `rto_min`, listed as `rto_min lock <time>` when locked, which the
    /// parser refuses, and replayed as a locked value when listed without
    /// `lock`; `rtt` and `rttvar`, listed rounded; an `encap` block, whose
    /// type of service lists in decimal and reads back in hexadecimal; the
    /// `offload`, `trap`, `rt_offload`, `rt_trap` and `rt_offload_failed`
    /// flags; a realm listed by name; a scope under a name the host gave
    /// it, whose number release cannot order by; a locked `quickack` or
    /// feature; and `nhid`, a nexthop object, which leaves with the device.
    ///
    /// A read that is not `strict` passes over a word it does not know, for
    /// a route recorded under an earlier admission rule and for a host
    /// route the capture records nothing of, and keeps what such a route
    /// lists beyond a route of the device: `encap`, `nhid`, `dev`, and each
    /// `nexthop` with its `dev`. Behind an `encap` word it takes the word
    /// after `link_dev`, `oif`, `iif`, `vrftable`, `lookup`, `endpoint`,
    /// `in`, `out` and `xmit` as that word's name, of a device, a table or
    /// a program, whatever it spells, and returns `None` where the name is
    /// missing. Those nine are the words of a block that iproute2's source
    /// prints a name behind; the name behind a word that a later release
    /// of iproute2 adds is read by its spelling, as a word of the route.
    /// A `seg6local` block prints a tenth, `table` and the name of the
    /// table its action looks up: the read takes that pair as it takes the
    /// route's own `table`, the word behind it as its value whatever it
    /// spells, so the listed table of a route with a block may be the
    /// block's ([`witnesses`](Self::witnesses)).
    /// The name behind `endpoint`, `in`, `out` and `xmit` is a program's
    /// annotation, which may run on over further words, so the read marks
    /// such a route ([`annotated`](Self::annotated)).
    fn read(listed: &[&'r str], strict: bool) -> Option<Self> {
        Self::parse(listed, strict, false, &mut |_| ())
    }

    /// `captured` returns `None` where a `strict` read does, and for a
    /// destination with a bit set below its prefix length, for a numeric
    /// `scope`, a `metric`, a `realm`, a side of `realms` or a numeric
    /// metric outside [`canonical`] decimal, for a `scope` of `nowhere` or
    /// 255, for a `realm` above 65535, and for a `hoplimit` above
    /// 255, an `mtu` above 65520 or an `advmss` above 65495.
    fn captured(listed: &[&'r str]) -> Option<Self> {
        Self::parse(listed, true, true, &mut |_| ())
    }

    /// The typed route of `route`, a route of the tool's JSON, read from
    /// `words`, what [`written`] gives for it: as
    /// [`captured`](Self::captured) reads a route of the device where
    /// `own`, and as a read that is not strict reads any other. The words
    /// hold no encapsulation and no nexthop object, so the route takes
    /// both from the members.
    fn listed(route: &listing::Route<'_>, words: &[&'r str], own: bool) -> Option<Self> {
        let mut read = match own {
            true => Self::captured(words)?,
            false => Self::read(words, false)?,
        };
        read.encap = route.encapsulated;
        read.object = route.object;
        Some(read)
    }

    /// With `exact`, strict parsing applies the capture-time replay
    /// constraints of [`captured`](Self::captured).
    /// `parse` hands `judge` each word it takes as a type of service, behind `tos`, at
    /// the word: ahead of a later word that ends the read with no route or writes over the type of service.
    fn parse(
        listed: &[&'r str],
        strict: bool,
        exact: bool,
        judge: &mut dyn FnMut(&'r str),
    ) -> Option<Self> {
        let number = |text: &str| match exact {
            true => canonical(text),
            false => text.parse::<u32>().ok(),
        };
        let mut words = listed.iter();
        let kind = listed.first().copied().filter(|word| {
            matches!(*word, "multicast" | "local" | "broadcast" | "anycast")
                || DEVICE_LESS.contains(word)
        });
        if kind.is_some() {
            words.next();
        }
        let destination = *words.next()?;
        if strict && destination != "default" {
            let (address, prefix) = destination.split_once('/').unwrap_or((destination, "32"));
            let address = u32::from(address.parse::<Ipv4Addr>().ok()?);
            let length = prefix_length(prefix)?;
            // The kernel refuses a destination with a bit set below its prefix length.
            if exact && address & !mask(length) != 0 {
                return None;
            }
        }
        // A strict read keeps the route's words, at most the listed ones, in one allocation.
        let mut kept = Vec::new();
        if strict {
            kept.reserve_exact(listed.len());
            kept.extend_from_slice(&listed[..listed.len() - words.as_slice().len()]);
        }
        let mut route = Self {
            kind,
            destination,
            tos: None,
            metric: None,
            gateway: None,
            inet6: false,
            onlink: false,
            scope: None,
            table: None,
            encap: false,
            annotated: false,
            source: None,
            object: false,
            device: None,
            dev_word_at: 0,
            nexthops: 0,
            hops: Vec::new(),
            words: kept,
        };
        // Whether a `nexthop` has passed, so a `dev` names a next hop's device.
        let mut multipath = false;
        loop {
            let from = words.as_slice();
            let Some(&word) = words.next() else { break };
            match word {
                "linkdown" | "dead" => continue,
                "via" => {
                    let mut gateway = *words.next()?;
                    let known = if gateway == "inet6" {
                        route.inet6 = true;
                        gateway = *words.next()?;
                        !strict || gateway.parse::<Ipv6Addr>().is_ok()
                    } else {
                        !strict || gateway.parse::<Ipv4Addr>().is_ok()
                    };
                    if !known {
                        return None;
                    }
                    route.gateway = Some(gateway);
                }
                "proto" => {
                    words.next()?;
                }
                "scope" => {
                    let scope = *words.next()?;
                    if strict {
                        let listed = match exact {
                            true => named_scope(scope)
                                .map(u32::from)
                                .or_else(|| canonical(scope)),
                            false => scope_number(scope).map(u32::from),
                        };
                        let most = if exact { 254 } else { 255 };
                        listed.filter(|scope| *scope <= most)?;
                    }
                    route.scope = Some(scope);
                }
                "table" => route.table = Some(*words.next()?),
                "encap" if !strict => route.encap = true,
                // A word of an encapsulation block that takes a name, of a device, a table or a program,
                // takes it whatever it spells, so that no name reads as an attribute of the route.
                "link_dev" | "oif" | "iif" | "vrftable" | "lookup" if !strict && route.encap => {
                    words.next()?;
                }
                // A program's annotation prints as it stands: its first word is taken here, and the
                // words behind it may be the annotation's as well.
                "endpoint" | "in" | "out" | "xmit" if !strict && route.encap => {
                    words.next()?;
                    route.annotated = true;
                }
                "nhid" if !strict => {
                    words.next()?;
                    route.object = true;
                }
                "dev" if !strict && multipath => route.hops.push(*words.next()?),
                "dev" if !strict => {
                    route.device = Some(*words.next()?);
                    route.dev_word_at = listed.len() - from.len();
                }
                "nexthop" if !strict => {
                    multipath = true;
                    route.nexthops += 1;
                }
                "nexthop" => return None,
                "src" => {
                    let source = *words.next()?;
                    if strict && source.parse::<Ipv4Addr>().is_err() {
                        return None;
                    }
                    // Behind a `nexthop` the word is a tunnel block's, inside that next hop.
                    if !multipath {
                        route.source = Some(source);
                    }
                }
                "metric" => {
                    let metric = *words.next()?;
                    if strict && number(metric).is_none() {
                        return None;
                    }
                    route.metric = Some(metric);
                }
                "tos" => {
                    let tos = *words.next()?;
                    judge(tos);
                    route.tos = Some(tos);
                }
                "onlink" => route.onlink = true,
                "realm" => {
                    let realm = *words.next()?;
                    let single = |realm: u32| !exact || realm <= 65_535;
                    if strict && !number(realm).is_some_and(single) {
                        return None;
                    }
                }
                "realms" => {
                    let realms = *words.next()?;
                    let sides = realms.split_once('/');
                    let small = |side: &str| number(side).is_some_and(|realm| realm <= 255);
                    if strict && !sides.is_some_and(|(from, to)| small(from) && small(to)) {
                        return None;
                    }
                }
                "mtu" | "advmss" | "window" | "ssthresh" | "cwnd" | "initcwnd" | "initrwnd"
                | "reordering" | "hoplimit" | "congctl" => {
                    if words.as_slice().first() == Some(&"lock") {
                        words.next();
                    }
                    let value = *words.next()?;
                    let limit = match word {
                        "hoplimit" => 255,
                        "mtu" => 65_520,
                        "advmss" => 65_495,
                        _ => u32::MAX,
                    };
                    let stored = |value: u32| !exact || value <= limit;
                    if strict && word != "congctl" && !number(value).is_some_and(stored) {
                        return None;
                    }
                }
                "quickack" | "fastopen_no_cookie" => {
                    let value = *words.next()?;
                    if strict && !matches!(value, "0" | "1") {
                        return None;
                    }
                }
                "features" => {
                    let feature = *words.next()?;
                    if strict && !matches!(feature, "ecn" | "tcp_usec_ts") {
                        return None;
                    }
                }
                _ if strict => return None,
                _ => {}
            }
            if strict {
                route
                    .words
                    .extend_from_slice(&from[..from.len() - words.as_slice().len()]);
            }
        }
        Some(route)
    }

    /// Whether this route shows that its listing is of every table: it
    /// lists a `table` word and holds no `encap` block. `ip route show
    /// table all` prints the `table` word on each route outside the main
    /// table, and on no route where it listed one table, as it does on a
    /// host whose names file gives a table the name `all`. A route with an
    /// `encap` block shows nothing: the `table` it lists can be the block's.
    fn witnesses(&self) -> bool {
        self.table.is_some() && !self.encap
    }

    /// Whether `ip route replace` of this strictly read main-table route's
    /// words writes the same route to the main table. `ip` writes a `local`,
    /// `broadcast` or `anycast` route without a table word to table local.
    /// It lists no scope for a route at scope global, and without a scope
    /// word writes a route with no gateway, and a multicast route, at scope
    /// link. It reads a `default` destination through an IPv6 gateway as an
    /// IPv6 route.
    fn replays_unchanged(&self) -> bool {
        let multicast = match self.kind {
            None => false,
            Some("multicast") => true,
            Some(_) => return false,
        };
        (self.scope.is_some() || (self.gateway.is_some() && !multicast))
            && !(self.inet6 && self.destination == "default")
    }

    /// The group release replays this route in: 0 for a host-scope route, 1
    /// for a link-scope route and every other route with no gateway, 2 for
    /// the rest.
    fn order(&self) -> u8 {
        match self.scope.and_then(scope_number) {
            Some(HOST) => 0,
            Some(LINK) => 1,
            _ if self.gateway.is_none() => 1,
            _ => 2,
        }
    }

    /// The key under which the kernel's `ip route replace` finds an
    /// existing main-table IPv4 route: its destination, type of service and
    /// metric, not its gateway or its type. `ip route append` leaves two
    /// routes under one key, which list as two lines. A replace that
    /// matches neither writes over the first, and a replace of the second,
    /// whose exact match stands behind the first, is refused with `EEXIST`.
    fn key(&self) -> (&'r str, Option<&'r str>, Option<&'r str>) {
        (self.destination, self.tos, self.metric)
    }

    /// Whether a main-table `route replace` under `key` can write over this
    /// listed route. A route with an `encap` block matches under any type
    /// of service and table, because the block's options can stand in for
    /// the route's own `tos` and `table` in the listing.
    fn replaced_under(
        &self,
        (destination, tos, metric): (&str, Option<&str>, Option<&str>),
    ) -> bool {
        self.destination == destination
            && self.metric == metric
            && (self.encap || (self.table.is_none() && self.tos == tos))
    }

    /// Whether this route, listed at a release and not the ENI's, stands
    /// under the key of `recorded`, a recorded main-table route, so that a
    /// `route replace` of `recorded` could write over it or be refused
    /// behind it.
    ///
    /// The rule is [`replaced_under`](Self::replaced_under)'s, widened
    /// where a miss would let a replace write over this route, because the
    /// record's words and this listing's come from two `ip` processes a
    /// bind apart. A route with an `encap` block, listed or recorded,
    /// matches under any metric as well: the reader takes the names it
    /// knows a block to hold, of a device or a table, and a word of a block
    /// the reader does not know
    /// can still read as the route's metric. A recorded type of service matches
    /// every listed one and none: `ip` lists a value by the name the host's
    /// table gives it, reads a name ahead of a number, and lists no word
    /// for zero, so the table at the release decides what a recorded word
    /// writes. A recorded route with no type of service writes zero, and
    /// matches only a listed route with none, unless the listed route or
    /// the recorded one holds an `encap` block: a listed type of service
    /// may then be a block's, and a recorded route with a block matches by
    /// its destination alone.
    fn holds_key_of(&self, recorded: &Self) -> bool {
        let same_tos = recorded.tos.is_some() || self.tos.is_none();
        self.destination == recorded.destination
            && (self.encap
                || recorded.encap
                || (self.metric == recorded.metric && self.table.is_none() && same_tos))
    }
}

/// What release's replay gives the kernel to reach gateways through, from a
/// capture's addresses and admitted routes.
///
/// The kernel looks a gateway up through the policy rules in their listed
/// order, with no source address, the gateway as destination and no mark,
/// and each rule that matches reads its table or ends the lookup. A rule
/// with a `from` prefix that does not hold 0.0.0.0, or a `to` prefix that
/// does not hold the gateway, does not match; a rule with `not`, and a rule
/// with any other selector, counts as matching every gateway, since the
/// capture reads no other selector.
///
/// The kernel takes a gateway that is one of the device's addresses at the
/// rule `from all lookup local`, or `from all to <prefix> lookup local` with
/// a prefix that holds it, unless an entry of the local table stands
/// before the address's own under that one address at metric 0 and an
/// adequate scope, since the lookup returns the earlier entry: a
/// device-less route that stays through the bind, after which release
/// assigns the address, or the `broadcast` entry of an address listed
/// earlier, which release assigns first. For any other gateway a rule that
/// reads the local table refuses it when that table holds, at a scope
/// nearer than the gateway route's and at least `link`, a `broadcast` entry
/// the kernel derives from the device's addresses at the gateway, or a
/// device-less route with no type of service over it. Such a route refuses
/// the gateway whatever its prefix length: on a host that has held no
/// policy rule the lookup reads the local and main tables as one, and on
/// any other it reads the local table first. At the rule
/// `from all lookup main` the lookup reads the main table's entries with no
/// type of service at that scope: the device's routes, and the host's
/// routes of a device-less type, which the lookup returns whatever device
/// it names. Of those that hold the gateway, the entry with the longest
/// prefix decides, and of several with that prefix the one with the lowest
/// metric. The kernel takes the gateway when that entry is a unicast route
/// and refuses it for any other, a multicast route or a device-less route,
/// whatever unicast route holds the gateway at a shorter prefix or a higher
/// metric.
///
/// A matching rule listed before `from all lookup main` refuses the gateway
/// when its action is anything but a table lookup, such as `prohibit` or
/// `goto`, and when the table it reads holds a device-less route other than
/// `throw` over the gateway at that scope, whatever its prefix length. A
/// rule `from all to <prefix> lookup main` decides as `from all lookup main`
/// does for the gateways its prefix holds. Any other rule that reads the
/// main table refuses the gateway when the entry its lookup returns is no
/// unicast route, and otherwise leaves the lookup to the rules after it,
/// since the capture does not read what makes it match or pass. A
/// listing in which no rule reaches the gateway's entry refuses the gateway:
/// for a gateway that is no address of the device, one with no rule
/// `from all lookup main` and no rule `from all to <prefix> lookup main`
/// whose prefix holds the gateway, and for every gateway, one with no rule
/// at all. A `nop` rule passes the lookup on, and a rule's `proto` and
/// `realms` words change no lookup.
///
/// Release assigns the addresses in order, and the kernel adds a link-scope
/// prefix route with the first address of each network and prefix length
/// unless that address holds `noprefixroute` or the network lies in
/// 0.0.0.0/8. Release then replays the routes in their
/// [`order`](RouteWords::order) groups, each group in listed order, and each
/// replay writes over the route of the same network, prefix length, type of
/// service and metric, on a host where no route that is not the device's
/// holds that key, the state a capture admits. A prefix route therefore stands at a gateway route's
/// replay when every route of its network and prefix length, with the
/// default type of service and its address's metric, is the gateway's own
/// route or is replayed after it. A listed route at scope `link` or `host`
/// is replayed in an earlier group than every gateway route whose lookup
/// takes that scope, so it stands at each of their replays. A gateway route
/// stays listed after the address or route that reached it is removed, and
/// the kernel refuses its replay.
struct Reach {
    /// The device's addresses, ascending.
    locals: Vec<u32>,
    /// The main-table entries a gateway's lookup can return, ascending: the
    /// prefix routes the kernel derives from the addresses, each listed
    /// route with no type of service at scope `link` or nearer, and each
    /// such host route of a device-less type.
    near: Vec<Near>,
    /// The addresses the kernel derives a local-table `broadcast` entry
    /// for, ascending.
    broadcasts: Vec<u32>,
    /// Each host route of a device-less type in the local table with no type
    /// of service at scope `link` or nearer.
    local_rejects: Vec<Near>,
    typed: Vec<(u32, u32, u32, bool)>,
    /// Each prefix length of `near`, once, longest first.
    lengths: Vec<u32>,
    /// The device's addresses that an earlier listed address derives a
    /// `broadcast` entry for, ascending. Release assigns the addresses in
    /// listed order, so that entry stands before the address's own.
    shadowed: Vec<u32>,
    /// The `to` prefix and the action of each rule that may match a
    /// gateway's lookup, in listed order through the first rule
    /// `from all lookup main`.
    rules: Vec<((u32, u32), Step)>,
}

/// The members of a rule of the tool's JSON behind which a gateway's
/// lookup goes on to the rule's table, or past a rule that is `nop`: the
/// priority, the selectors, the table with what it suppresses, the realms
/// the rule assigns and its origin. `print_rule` of iproute2 prints no
/// other member for such a rule from 6.2.0 to 6.10.0. A rule that holds
/// any other member ends the lookup: `goto` with `unresolved`, `action`,
/// a NAT's `nat_gateway` and `masquerade`, and a member a later tool
/// adds.
const PASSING: [&str; 31] = [
    "priority",
    "not",
    "src",
    "srclen",
    "dst",
    "dstlen",
    "tos",
    "fwmark",
    "fwmask",
    "iif",
    "iif_detached",
    "oif",
    "oif_detached",
    "l3mdev",
    "uid_start",
    "uid_end",
    "ipproto",
    "sport",
    "sport_start",
    "sport_end",
    "dport",
    "dport_start",
    "dport_end",
    "tun_id",
    "table",
    "suppress_prefixlen",
    "suppress_ifgroup",
    "flow_from",
    "flow_to",
    "nop",
    "protocol",
];
/// The selectors of [`PASSING`] that the tool prints behind the table of a
/// device's VRF, `l3mdev`.
const BEHIND_VRF: [&str; 10] = [
    "uid_start",
    "uid_end",
    "ipproto",
    "sport",
    "sport_start",
    "sport_end",
    "dport",
    "dport_start",
    "dport_end",
    "tun_id",
];

/// What a policy rule does to a gateway's lookup that it matches.
enum Step {
    /// A lookup of the local table: a device-less route of that table over
    /// the gateway refuses it, and a rule that holds `from all`, a `to`
    /// prefix at most and no other word, marked `true`, takes a gateway
    /// that is one of the device's addresses.
    Local(bool),
    /// A lookup of the main table. Under a rule that holds `from all`, a
    /// `to` prefix at most and no other word, marked `true`, the entry of
    /// `near` the lookup returns decides. Under any other rule an entry
    /// that is no unicast route refuses the gateway, and a unicast one
    /// leaves the lookup to the rules that follow.
    Main(bool),
    /// An action other than a table lookup, which ends the lookup.
    Ends,
    /// A lookup of another table, with that table's device-less routes
    /// other than `throw` with no type of service at scope `link` or nearer.
    Table(Vec<Near>),
}

/// An entry a gateway's lookup can return. The order of the fields sorts the
/// entries of one network and prefix length as the lookup reads them: by
/// rising metric, and under one metric an entry that is no unicast route
/// first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Near {
    length: u32,
    network: u32,
    metric: u32,
    /// Whether the entry is a unicast route, through which the kernel takes
    /// a gateway. A multicast route and a device-less route are the other
    /// entries.
    unicast: bool,
    scope: u8,
    /// For a prefix route the kernel derives from an address, the order
    /// group and listed place of the first route release replays under its
    /// key, which writes over it.
    replaced: Option<(u8, usize)>,
}

impl Reach {
    /// Reads `addresses`, `routes`, `host_routes` and `rules`, the rules
    /// of the JSON listing of the IPv4 rules, `routes` and `rules` in
    /// listed order. A rule is read by its members, which tell the same
    /// rules apart as the words of `ip rule show` do: `not`; `src` and
    /// `dst`, each with its prefix length; `table`, the number of the
    /// table it looks up; `nop`; and whether it holds a member beyond
    /// those that select or that change no lookup ([`PASSING`]), as
    /// `goto`, `action` and a NAT's do, which ends the lookup.
    fn of(
        routes: &[RouteWords],
        addresses: &[String],
        host_routes: &[RouteWords],
        rules: &[listing::Rule<'_>],
    ) -> Self {
        let mut reach = Self {
            locals: Vec::new(),
            near: Vec::new(),
            broadcasts: Vec::new(),
            local_rejects: Vec::new(),
            typed: Vec::new(),
            lengths: Vec::new(),
            shadowed: Vec::new(),
            rules: Vec::new(),
        };
        // The listed prefix length and the network of each address that is the first of its network and
        // prefix length.
        let mut primaries: Vec<(Option<&str>, (u32, u32))> = Vec::new();
        for address in addresses {
            let mut words = address.split(' ');
            let prefix = words.next().unwrap_or_default();
            let (local, length) = match prefix.split_once('/') {
                Some((local, length)) => (local, Some(length)),
                None => (prefix, None),
            };
            let local = local.parse::<Ipv4Addr>().ok().map(u32::from);
            // The entries of the addresses read so far stand before this address's own.
            let first =
                |local: &u32| reach.broadcasts.contains(local) && !reach.locals.contains(local);
            reach.shadowed.extend(local.filter(first));
            reach.locals.extend(local);
            if let Some(assigned) = Assigned::read(address) {
                reach.broadcasts.extend(assigned.broadcasts());
            }
            let Some(network) = network(prefix) else {
                continue;
            };
            // An address after another of its network and prefix length is a secondary, which brings no prefix route.
            let secondary = |local| {
                primaries
                    .iter()
                    .any(|(listed, primary)| *listed == length && holds(*primary, local))
            };
            if local.is_some_and(secondary) {
                continue;
            }
            primaries.push((length, network));
            // A network in 0.0.0.0/8 gets no prefix route, and neither does a /32 address. The prefix has
            // such a network when it holds the address with its first octet cleared.
            let zero_network = local.is_some_and(|local| holds(network, local & 0x00ff_ffff));
            let alone = zero_network || network.1 == 32;
            if alone || words.clone().any(|word| word == "noprefixroute") {
                continue;
            }
            // The metric an address gives its prefix route; an address lists none at zero.
            let metric = words
                .skip_while(|word| *word != "metric")
                .nth(1)
                .map_or(Some(0), |metric| metric.parse().ok());
            let Some(metric) = metric else {
                continue;
            };
            reach.near.push(Near {
                length: network.1,
                network: network.0,
                metric,
                unicast: true,
                scope: LINK,
                replaced: None,
            });
        }
        reach.locals.sort_unstable();
        reach.shadowed.sort_unstable();
        reach.broadcasts.sort_unstable();
        let derived = reach.near.len();
        for (place, route) in routes.iter().enumerate() {
            if route.tos.is_some() {
                continue;
            }
            let Some((network, length)) = network(route.destination) else {
                continue;
            };
            let Some(metric) = route.metric.map_or(Some(0), |metric| metric.parse().ok()) else {
                continue;
            };
            let at = (route.order(), place);
            for prefix in &mut reach.near[..derived] {
                if (prefix.network, prefix.length, prefix.metric) == (network, length, metric)
                    && prefix.replaced.is_none_or(|first| at < first)
                {
                    prefix.replaced = Some(at);
                }
            }
            let scope = route.scope.and_then(scope_number);
            if let Some(scope) = scope.filter(|scope| *scope >= LINK) {
                reach.near.push(Near {
                    length,
                    network,
                    metric,
                    unicast: route.kind.is_none(),
                    scope,
                    replaced: None,
                });
            }
        }
        // No replayed route writes over a host route, so these entries stand at every replay.
        let hides = |network, scope| Near {
            length: 32,
            network,
            metric: 0,
            unicast: false,
            scope,
            replaced: None,
        };
        // The device-less routes of each table but local and main, under the table's listed word.
        let mut tables: Vec<(&str, Near)> = Vec::new();
        for host in host_routes {
            let typed = host.kind.is_some_and(|kind| !DEVICE_LESS.contains(&kind));
            let local_table = matches!(host.table, Some("local" | "255"));
            let counts = match typed {
                true => host.encap || local_table || host.table.is_none(),
                false => local_table && !host.encap && host.tos.is_none(),
            };
            let metric = host.metric.map_or(Some(0), |metric| metric.parse().ok());
            if let (true, Some((network, length))) = (counts, network(host.destination))
                && let Some(metric) = metric.or(typed.then_some(0))
            {
                reach.typed.push((length, network, metric, typed));
            }
            // A scope under a name the host gave counts as the nearest. A route with an `encap` block
            // lists the block's `tos` and counts whatever it lists.
            let scope = host
                .scope
                .map_or(0, |scope| scope_number(scope).unwrap_or(u8::MAX));
            let device_less = host.kind.is_some_and(|kind| DEVICE_LESS.contains(&kind));
            if !device_less || scope < LINK || !(host.encap || host.tos.is_none()) {
                continue;
            }
            let Some((network, length)) = network(host.destination) else {
                continue;
            };
            let metric = host.metric.and_then(|metric| metric.parse().ok());
            let reject = Near {
                length,
                metric: metric.unwrap_or(0),
                ..hides(network, scope)
            };
            match host.table {
                Some("local" | "255") => reach.local_rejects.push(reject),
                None => reach.near.push(reject),
                Some(table) => {
                    // The words of an `encap` block may stand in for the route's own table, so such a
                    // route counts in the main table and in the table it lists.
                    if host.encap {
                        reach.near.push(reject);
                    }
                    if host.kind != Some("throw") {
                        tables.push((table, reject));
                    }
                }
            }
        }
        reach.near.sort_unstable();
        reach.lengths = reach.near.iter().rev().map(|near| near.length).collect();
        reach.lengths.dedup();
        for rule in rules {
            // The network a rule's `src` or `dst` names with its prefix length, which the tool
            // prints for an address that is no host address.
            let named = |address: &str, length: Option<u32>| {
                let address = address.parse::<Ipv4Addr>().ok()?;
                let length = length.unwrap_or(32);
                (length <= 32).then(|| (u32::from(address) & mask(length), length))
            };
            let to = (rule.destination).map(|to| named(to, rule.destination_length));
            // A rule that holds `from all`, a `to` prefix at most, its table and no other member
            // but its origin and the realms it assigns, which change no lookup.
            let bare = !rule.inverted
                && rule.source == "all"
                && rule.table.is_some()
                && rule.holds_only(&[
                    "priority",
                    "src",
                    "dst",
                    "dstlen",
                    "table",
                    "protocol",
                    "flow_from",
                    "flow_to",
                ]);
            let plain = bare && to.is_none();
            if plain && rule.table == Some(listing::MAIN) {
                reach.rules.push(((0, 0), Step::Main(true)));
                break;
            }
            // Whether the rule matches every lookup of a gateway its `to` prefix holds.
            let sure = bare && matches!(to, Some(Some(_)));
            // A prefix the capture cannot read counts as one that holds every address.
            let from = named(rule.source, rule.source_length).unwrap_or((0, 0));
            if !rule.inverted && rule.source != "all" && from.0 != 0 {
                continue;
            }
            let to = match rule.inverted {
                true => (0, 0),
                false => to.map_or((0, 0), |to| to.unwrap_or((0, 0))),
            };
            // A device's name that holds the word `lookup`, `iif` or `oif` ends the lookup,
            // whatever the rule does: no gateway is admitted behind a rule that selects by such a
            // name. So does a rule of a device's VRF that holds a selector the tool prints behind
            // that table.
            let spelled = |name: Option<&str>| {
                let words = name.into_iter().flat_map(str::split_ascii_whitespace);
                { words }.any(|word| matches!(word, "lookup" | "iif" | "oif"))
            };
            let step = match rule.table {
                _ if spelled(rule.incoming) || spelled(rule.outgoing) => Step::Ends,
                _ if !rule.holds_only(&PASSING) => Step::Ends,
                _ if rule.holds("nop") => continue,
                Some(LOCAL_TABLE) => Step::Local(plain || sure),
                Some(listing::MAIN) => Step::Main(sure),
                Some(table) => {
                    let table = table.to_string();
                    Step::Table(
                        tables
                            .iter()
                            .filter(|(listed, _)| *listed == table)
                            .map(|(_, reject)| *reject)
                            .collect(),
                    )
                }
                // The table of a device's VRF, which the capture reads no route of.
                None if rule.holds("l3mdev") && !BEHIND_VRF.iter().any(|name| rule.holds(name)) => {
                    Step::Table(Vec::new())
                }
                None => Step::Ends,
            };
            reach.rules.push((to, step));
        }
        reach
    }

    /// Whether the replay gives the kernel a route to the gateway of
    /// `route`, the route listed at `place`. A route with `onlink` needs no
    /// route to its gateway, and an IPv6 gateway counts as reached when it
    /// is link-local.
    fn reaches_gateway(&self, route: &RouteWords, place: usize) -> bool {
        let Some(gateway) = route.gateway else {
            return true;
        };
        if route.inet6 {
            let local = |gateway: Ipv6Addr| gateway.is_unicast_link_local();
            return route.onlink || gateway.parse().is_ok_and(local);
        }
        if route.onlink {
            let held = |gateway: u32| {
                let listed = (self.typed.iter())
                    .filter(|(length, network, ..)| holds((*network, *length), gateway))
                    .min_by_key(|(length, _, metric, _)| (std::cmp::Reverse(*length), *metric));
                self.locals.binary_search(&gateway).is_ok()
                    || self.broadcasts.binary_search(&gateway).is_ok()
                    || listed.is_some_and(|(.., typed)| *typed)
            };
            return (gateway.parse::<Ipv4Addr>()).is_ok_and(|gateway| !held(gateway.into()));
        }
        let scope = route.scope.map_or(Some(0), scope_number);
        let (Ok(gateway), Some(scope)) = (gateway.parse::<Ipv4Addr>(), scope) else {
            return false;
        };
        let gateway = u32::from(gateway);
        let nearer = scope.saturating_add(1).max(LINK);
        let own = nearer <= HOST && self.locals.binary_search(&gateway).is_ok();
        // Release assigns an address after a device-less route that stays under that address and metric 0,
        // and the lookup returns the earlier entry of the two. Any other entry stands after the address's own.
        let rejected = |reject: &Near| {
            reject.scope >= nearer
                && holds((reject.network, reject.length), gateway)
                && (!own || (reject.length, reject.metric) == (32, 0))
        };
        // A lookup at scope `link` returns a `broadcast` entry at the gateway: for a gateway that is no
        // address of the device any such entry, and for one that is, the entry of an earlier address.
        let entries = if own {
            &self.shadowed
        } else {
            &self.broadcasts
        };
        let behind = nearer == LINK && entries.binary_search(&gateway).is_ok();
        // A prefix route stands at this route's replay when no route under its key is replayed first.
        let at = (route.order(), place);
        let stands =
            |near: &&Near| near.scope >= nearer && near.replaced.is_none_or(|first| first >= at);
        // The first route that stands under the longest prefix holding the gateway is the one the lookup returns.
        let found = || {
            self.lengths.iter().find_map(|&length| {
                let network = (length, gateway & mask(length));
                let start = self
                    .near
                    .partition_point(|near| (near.length, near.network) < network);
                self.near[start..]
                    .iter()
                    .take_while(|near| (near.length, near.network) == network)
                    .find(stands)
            })
        };
        let over = |reject: &Near| {
            reject.scope >= nearer && holds((reject.network, reject.length), gateway)
        };
        // Each rule that may match reads its table or ends the lookup, in listed order.
        for (to, step) in &self.rules {
            if !holds(*to, gateway) {
                continue;
            }
            match step {
                Step::Local(_) if self.local_rejects.iter().any(rejected) || behind => {
                    return false;
                }
                Step::Local(plain) if *plain && own => return true,
                Step::Local(_) => {}
                Step::Main(sure) => match found() {
                    Some(near) if *sure || !near.unicast => return near.unicast,
                    _ => {}
                },
                Step::Ends => return false,
                Step::Table(rejects) if rejects.iter().any(over) => return false,
                Step::Table(_) => {}
            }
        }
        false
    }
}

/// The order release replays a recorded route in. The kernel resolves a
/// gateway through a route of a nearer scope, so host-scope routes come
/// first, then link-scope routes and every other route with no gateway,
/// then the rest. A record lists a scope as `host` or `link`, or as its
/// number.
pub(crate) fn replay_order(route: &str) -> u8 {
    let words: Vec<&str> = route.split_whitespace().collect();
    RouteWords::read(&words, false).map_or(2, |route| route.order())
}

/// Whether `ip` reads a word the recorded route `route` holds behind `tos` as a number in another form than
/// `0x` and hexadecimal digits, on a host whose files of `rt_dsfield` name the types of service `named`
/// ([`names::respells_number`]). Each such word is judged where the route's read takes it, whatever the read
/// makes of the words behind it.
pub(crate) fn respells_tos(route: &str, named: &std::collections::BTreeMap<Vec<u8>, u32>) -> bool {
    let words: Vec<&str> = route.split_whitespace().collect();
    let mut respelled = false;
    RouteWords::parse(&words, false, false, &mut |tos| {
        respelled |= names::respells_number(tos, named);
    });
    respelled
}

/// What a release reads of the host's IPv4 routes between its replay of the
/// recorded addresses and of the recorded routes, through a settled listing
/// run of `ip IP_SHOW`
/// fed [`HostRoutes::shows`], with the name the host's link listing gives
/// the device at the ENI's interface index
/// ([`listing::sole_name`](super::listing::sole_name)).
///
/// The kernel finds a main-table IPv4 route by its [key](RouteWords::key),
/// and it appends the prefix route of an address behind a route another
/// device holds under that key. `ip route replace` answers `EEXIST` where
/// its exact match stands behind another route of the key, and with no
/// exact match it writes over the first route of the key; `ip route append`
/// answers `EEXIST` on an exact match and otherwise adds its route behind
/// the key's routes. A recorded route whose key a route that is not the
/// ENI's holds is therefore left where the ENI's own listing shows it and
/// appended where it does not, and every other recorded route is replaced
/// ([`EveryTable::verb`]).
///
/// The read records nothing. It refuses three states, and the release then
/// fails at its `network` step with the record kept, on every run while
/// the state stands:
///
/// - A route with a program. `ip` prints the annotation of a program an
///   `encap` block names as it stands, with its spaces and its newlines,
///   so no word behind the program's name can be told from the route's
///   own, and the read takes none: a route the reader marks as holding a
///   program's annotation, in the ENI's own listing or in the complete
///   listing, of any type and on any device, refuses the read. An
///   annotation's newline can end a line ahead of the program's name,
///   where the reader has no route to mark: a line of either listing that
///   the reader cannot read refuses the read as well. A host that
///   holds an IPv4 route with a program releases no ENI, as it binds none,
///   until that route is gone, wherever the read's listings hold that
///   route. Listings of the one table a host names `all` leave a route of
///   another table out, and a record with no route is released beside
///   them, since the judgment of the tables is asked for a record that
///   holds a route.
/// - Route listings that no route shows to be of every table, for a record
///   that holds a route ([`of_every_table`](Self::of_every_table)). `ip`
///   looks the word `all` of `table all` up among the host's table names
///   before it reads it as every table, and on a host whose names file
///   gives a table that name both route listings, and a bind's capture,
///   hold that one table, with no `table` word on any route. The same
///   listings stand in a network namespace that holds no route outside
///   the main table.
/// - A line of either route listing that an index leads. No route command
///   prints one, and the reader would take its words for a route: the read
///   takes no route and no witness of the tables from it.
///
/// A listing beside which `ip` wrote to its standard error ahead of an
/// exit with success fails the read's run, as it writes there for a
/// listing the kernel flagged as interrupted, for a dump it reports as
/// ended early and for a reply that reached it cut short
/// ([`Running::listing`](super::tool::Running::listing)), and so does a
/// listing whose bytes are no valid UTF-8, and a read of which no two runs
/// in a row agree and hold each line of the runs before them: the replay that made the read
/// fails at its `network` step ahead of every route command. The restore
/// then looks the returned ENI up again, and replays from its first
/// command, with a read of its own, where the ENI's name changed
/// meanwhile; under an unchanged name, and behind its last such rerun, the
/// release fails at its `network` step with the record kept, and a later
/// release lists again.
///
/// The read applies no other admission rule of the capture and refuses no
/// other state of the device. What it does not see, or
/// restores otherwise than a host with no such route:
///
/// - A route another device gains between this read and a route's command:
///   the command can still fail on it, or write over it. A release or a
///   rollback of another owner makes no route read and runs no route
///   command in that gap:
///   each replay holds the host's route-step lock
///   from ahead of this read to behind its last route command, and each
///   `ip` that writes its routes holds the lock's open file to its exit
///   (`RouteStepLock` in `lock.rs`). Its address batch runs ahead of that
///   lock, so a prefix route the kernel derives from one of its addresses
///   can be such a gained route. Where a replace writes over it and that
///   owner's record holds the route, that owner's own route step, which
///   follows this one, reads its recorded route as missing beside another
///   device's and appends it. Where its record holds no such route, as a
///   capture admits, no command of that owner puts the route back: a
///   recorded route through a gateway that only the derived route reached
///   then fails at its command, with the record kept, and where no
///   recorded route needs it the derived route stays off the host.
/// - A route that stood through the whole read and that every run of it
///   left out. The kernel answers a listing in several
///   replies once the routes
///   pass one reply's size, holds no lock between two replies and marks no
///   listing as interrupted; it resumes among the routes of one destination
///   by their count, so a route of that destination removed between two
///   replies leaves a later one out of the listing. The read is therefore
///   a settled listing run ([`Kernel::start_settled_listing`]), as each
///   of the four programs of a capture that list routes and rules is: `ip`
///   runs again until two runs in a row
///   agree and hold each line of the runs before them. No one change of
///   the table hides a route from both of those runs, and a route that
///   any run of the read printed is not missing from the listing it hands
///   out: the read fails instead. Two outputs that agree are still no
///   snapshot of the table, and a route is left out where each run lost
///   it. Two removals by a program that takes no route-step lock can do
///   that. On a host with no rule of its own the main and the local table
///   share one trie, and the count the kernel resumes by passes over the
///   other table's routes of a destination without printing them: a local
///   route of the destination removed between two replies of the first
///   run, and a main route of it removed between two replies of the
///   second, each make the kernel pass over the same later route, and the
///   two outputs are equal. Each listing of the read is a strict one,
///   asked by an `ip` that runs that one command and no batch, so the
///   kernel walks no route's cached exceptions inside it, and such an
///   omission takes a write to the table. A recorded route under
///   the key of a route left out in that way is replaced, and the replace
///   writes over that route, or is refused where the recorded route stands
///   behind it.
/// - A route of the device under a recorded key in other words than the
///   record's, which the kernel tells from the recorded route, as a prefix
///   route changed behind the address that made it,
///   beside another device's route of that key: the recorded route is
///   appended, and the device keeps both. Where the other device's route
///   is gone at a later run, the recorded route stands behind the
///   device's other route with no route of another device under its key,
///   and the replace it then gets is refused on every run.
/// - A device that holds the word `if<index>`, as a name or an altname,
///   only while the listing by device runs. `ip` reads that device for the
///   word, the link listing behind the route listings no longer shows it,
///   and its
///   routes read as the ENI's own: a recorded route it lists in the
///   recorded words gets no command where another route holds the key.
/// - A route that the listing by device leaves out in each run. The kernel counts the
///   routes of every device where it resumes, and the listing by device
///   prints the device's alone, so a removal of another device's route
///   of one destination between two replies leaves a
///   route of the ENI under that destination out of that listing. A run's
///   whole output is compared, the complete listing behind the listing by
///   device with it, and the complete listing shows such a removal: two
///   runs agree on a listing by device that lacks the route only where
///   the table's changes leave their complete listings equal as well.
///   Where they do, a recorded route that stands on the ENI reads as
///   absent, is appended beside another device's route of its key, and the
///   kernel refuses the append, so that run fails at its `network` step. A
///   capture holds each route of the complete listing that names its
///   device, apart from the entries the kernel derives, to the listing by
///   device, and refuses with `"routes"` where that listing lacks one.
/// - A name that moves inside the read. `ip` prints each route of the
///   complete listing under the name its process first resolved for the
///   route's device, and the link listing, which another process prints
///   behind the routes,
///   gives each device's name as it then stands. A rename of the ENI
///   between the first of its routes that `ip` prints and the link listing
///   leaves its routes under the earlier name, and
///   they read as another device's; a device whose routes `ip` printed
///   under a name the ENI holds by the link listing, as where that device is
///   renamed or leaves and the ENI takes its old name, reads as the ENI.
/// - A name two devices of the link listing carry, as a listing across a
///   rename can show. The ENI's name is the `ifname` of the object at its
///   index, and only where no other object carries that name
///   ([`listing::sole_name`](super::listing::sole_name)); the routes under
///   a name two objects carry, the ENI's own
///   among them, read as another device's.
/// - A route with an `encap` block. A route's own block prints behind its
///   destination, ahead of its type of service, gateway, device and what
///   follows, and a next hop's inside that hop. The reader takes the names
///   it knows a block to hold, of a device or a table. A
///   block's `tos` and `table`, the `src` of a route's own block
///   and a word of a block the reader does not know
///   still read as the route's own, so such a route holds every key of its
///   destination and is no route of the ENI, whatever device it names.
/// - A recorded type of service. `ip` lists a value by the name the host's
///   table gives it and otherwise as `0x` and its hexadecimal digits, reads
///   a name ahead of a number, and lists no word for zero, so the table at
///   the release decides what a recorded word writes. A recorded route
///   with a type of service therefore counts every route of its
///   destination and metric as holding its key, whatever type of service
///   that route lists. Where no such route stands, the recorded route is
///   replaced under the value its word has at the release.
/// - A recorded route that stands on the ENI in other words than the
///   record's while the kernel takes the two for one route: under a word no
///   record holds, as a route flagged `rt_offload` is listed, under a
///   protocol, scope or realm that gained or lost its name on the host
///   behind the bind, or as a line the strict read refuses of a record made
///   under an earlier admission rule. The route is appended beside another
///   device's route of its key, and the kernel refuses the append as it
///   refuses the replace, so the release fails at its `network` step on
///   every run.
///
/// The read runs under an `ip` of iproute2 6.2.0 or newer: the binder
/// refuses an older one ahead of a bind's first other `ip` process and of
/// a release's first driver write
/// ([`listing::FLOOR`](super::listing::FLOOR)). That floor stands above the
/// release that first printed a device's alternative names, so no release
/// runs under an `ip` whose link listing leaves them out, and above the
/// releases whose `ip` copies a host route's destination onto itself as it
/// prints a route, 5.12.0 to 6.1.0.
///
/// What the read needs of the host and of the deployment, and cannot hold
/// for them, each with what a release does where it does not hold:
///
/// - The deployment keeps the ENI's name and the word `if<index>` off
///   every other device's name and alternative names from the bind to the
///   release. The read finds such a device only by the link listings it is
///   given. A link listing that the kernel cut with no word of `ip` on its
///   standard error is read as
///   whole, and a device it left out goes unseen: `ip` resolves the word
///   to that device where it holds it, the release has set the MTU, the
///   link state and the addresses on it, the listing by device is of its
///   routes, the route commands go to it, and the release removes the
///   record where they succeed.
/// - The ENI stays registered in its network namespace from the release's
///   read of its interface index to the release's last command, so the
///   index stays the ENI's. A rename keeps the index and fails no command.
///   Where the ENI leaves and another device takes the freed index, the
///   restore holds the device at the index to the recorded MAC, in the
///   object of its first listing and in the object of this read's, and fails at its
///   `network` step where either names another; a device that takes the
///   index behind this read, or that was given the recorded MAC, takes the
///   commands that follow, and the release removes the record where they
///   succeed.
/// - The bind tool runs in the network namespace whose devices its `/sys`
///   shows. The restore finds the returned ENI and its index under `/sys`
///   and names it to `ip` by that index: in another network namespace the
///   release replays the record onto the device that holds the index
///   there, and removes the record where its commands succeed.
/// - A recorded route is one a capture wrote. A record another hand wrote,
///   with a `table` word, or with a type of service behind another word
///   than `tos` or under another name than `ip` lists, is outside what the
///   read compares (a release refuses, ahead of its first command, the
///   record whose word behind `tos` `ip` reads as a number in another form
///   than it lists, [`respells_tos`]): it holds a recorded key
///   against main-table routes, whatever table the recorded route names.
///   A recorded route with a `table` word is replaced in that table where
///   no main-table route that is not the ENI's holds its key, under a key
///   the read compared with no route of that table; where one holds it,
///   the route is appended in that table, or gets no command where the
///   ENI's own listing holds it in the record's words.
/// - A recorded name that stands for another value at the release than
///   at the bind, and a names file that changes behind its check. A bind
///   and a release judge the host's names files ahead of their first `ip`
///   process (`names.rs`): no name spells a number, each name stands for
///   one value, and each built-in name of a protocol and of a scope stands
///   for its built-in value, so equal words of the read stand for equal
///   values while the files stay as judged. Each `ip` reads the files
///   again by itself. The deployment keeps the files as judged through the
///   bind and through the release, and each recorded name at its value
///   from the bind through the release's last replay. Where one does not
///   hold, two values can share a printed spelling at the release's read:
///   where another device's route holds a recorded key and the ENI's own
///   listing holds a route in the recorded words under another value, the
///   recorded route gets no command, and the release ends `Ok` with that
///   route missing and removes the record. Otherwise the release replays
///   the route under the value the name has at
///   the replay: where the kernel takes it, the release ends `Ok` with the
///   route under another protocol, scope, realm or type of service than
///   the capture found, and removes the record; where the name stands for
///   no value by then, or the kernel refuses the route under its value,
///   the replay fails at its `network` step on every run, with the record
///   kept.
///
/// The host gate that admits a host to serve
/// ([`HostGate`](crate::host::HostGate)) establishes none of these: the
/// deployment holds them for the bind tool.
///
/// Where the ENI's routes read as another device's, a recorded route is
/// left alone or appended where a replace was due; where another device's
/// read as the ENI's, it is replaced where an append or no command was due.
pub(crate) struct HostRoutes<'o> {
    /// The words of each route of the ENI's own listing that a strict read
    /// takes, as a capture records them.
    own: Vec<Vec<&'o str>>,
    /// The destination of each route of the ENI's own listing that holds
    /// a value under a name of the host's names files ([`names_a_value`]),
    /// whether or not a strict read takes the line.
    named: Vec<&'o str>,
    /// The words of each route of the ENI's own listing by numbers, in
    /// the spelling a capture writes for those numbers
    /// ([`number`](Self::number)); none where the release did not ask for
    /// that listing.
    numbered: Vec<Vec<String>>,
    /// Each route of the complete listing that is not the ENI's: a route of
    /// another device, of a device-less type, with an `encap` block, with a
    /// next hop on another device or on none, or naming no device.
    others: Vec<RouteWords<'o>>,
    /// The interface index the read was made for.
    index: u32,
    /// Whether a route of either listing shows the listings to be of every
    /// table ([`RouteWords::witnesses`]).
    witnessed: bool,
}

impl<'o> HostRoutes<'o> {
    /// The input of the `ip IP_SHOW` run whose output [`read`](Self::read)
    /// takes, or `None` for a `device` [`batch`] cannot pass: the routes in
    /// every table of the device `device` names, and every IPv4 route of
    /// the host.
    ///
    /// The listing by device prints a route without its `dev` word, and the
    /// complete listing names each route's device by its name, so the
    /// first route that names its device ends the
    /// device's listing. `ip` printed the routes
    /// of the complete listing each under the name its
    /// process first resolved for the route's device; the link listing a
    /// release runs behind this one gives the name of the device at the
    /// ENI's interface index as it then stands.
    pub(crate) fn shows(device: &str) -> Option<String> {
        batch(
            [
                &["route", "show", "table", "all", "dev", device][..],
                &["route", "show", "table", "all"],
            ]
            .into_iter()
            .map(|command| command.iter().copied()),
        )
    }

    /// The input of the `ip IP_SHOW_NUMBERS` run whose output
    /// [`number`](Self::number) takes, or `None` for a `device` [`batch`]
    /// cannot pass: the routes in every table of the device `device`
    /// names.
    pub(crate) fn shows_own(device: &str) -> Option<String> {
        batch([["route", "show", "table", "all", "dev", device]])
    }

    /// Whether the verb of one of `recorded`, a record's routes, rests on
    /// the ENI's own listing by numbers. A record holds a protocol, a
    /// scope, a type of service and a realm as a capture writes them, by
    /// `ip`'s built-in name or by the number, and the listing a release
    /// reads holds each under the name the host's names files give it. So
    /// a recorded route can stand on the ENI in other words than its
    /// recorded ones, behind a first run of a release that replayed it:
    /// where another route holds its key, the ENI's own listing does not
    /// hold its recorded words, and that listing holds a route to its
    /// destination with a value under a host's name. A listing with no
    /// such route starts no further program.
    pub(crate) fn asks_numbers(&self, recorded: &[&str]) -> bool {
        recorded.iter().any(|route| {
            let words: Vec<&str> = route.split_whitespace().collect();
            self.holds_key_of(&words)
                && !self.own.contains(&words)
                && RouteWords::read(&words, false)
                    .is_some_and(|recorded| self.named.contains(&recorded.destination))
        })
    }

    /// Whether a route of the read that is not the ENI's holds the key of
    /// the recorded route `words` ([`RouteWords::holds_key_of`]).
    fn holds_key_of(&self, words: &[&str]) -> bool {
        RouteWords::read(words, false).is_some_and(|recorded| {
            self.others
                .iter()
                .any(|other| other.holds_key_of(&recorded))
        })
    }

    /// Takes `output`, what `ip IP_SHOW_NUMBERS` printed for
    /// [`shows_own`](Self::shows_own) of the read's device: each route a
    /// strict read takes, as the ENI's own listing is read, with a
    /// protocol's and a scope's number under the name `ip` holds built in
    /// for it ([`names::protocol`], [`names::scope`]), which is how a
    /// capture writes them. The tool prints every other value of a
    /// main-table route under `-N` as a capture writes it, and a record
    /// holds no route of another table.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a line an index leads, which no route command
    /// prints.
    pub(crate) fn number(&mut self, output: &str) -> io::Result<()> {
        for line in lines(output) {
            let listed: Vec<&str> = line.split_ascii_whitespace().collect();
            if listed.first().is_some_and(|first| priority(first)) {
                let shown: String = line.chars().take(240).collect();
                let said = format!("the route read by numbers: a line an index leads: {shown:?}");
                return Err(io::Error::new(io::ErrorKind::InvalidData, said));
            }
            let Some(route) = RouteWords::read(&listed, true) else {
                continue;
            };
            let mut words: Vec<String> =
                route.words.iter().map(|word| (*word).to_owned()).collect();
            for at in 1..words.len() {
                let number = words[at].parse::<u32>().ok();
                let named = match words[at - 1].as_str() {
                    "proto" => number.and_then(names::protocol),
                    "scope" => number.and_then(names::scope),
                    _ => None,
                };
                if let Some(name) = named {
                    name.clone_into(&mut words[at]);
                }
            }
            self.numbered.push(words);
        }
        Ok(())
    }

    /// Reads `output`, what `ip IP_SHOW` printed for
    /// [`shows`](Self::shows) of the device at interface index `index`:
    /// the device's own routes, then the complete listing. `name` is that
    /// device's name where it tells the device's routes from another's
    /// ([`listing::sole_name`](super::listing::sole_name)), and `None`
    /// where it does not. A line ahead of the first
    /// route that names its device, of a device's type, with no next hop
    /// and no nexthop
    /// object, is of the device's own listing: one that a strict read
    /// refuses is no route a capture records, and the read passes over it
    /// where the loose read takes it for a route with no program's
    /// annotation. A line the loose read
    /// cannot read either may end inside an annotation, whose next line
    /// then reads as a route of its own, and refuses the read. A route of
    /// a device-less type, a multipath route and a route through a nexthop
    /// object that names no device
    /// print the same in both listings, and each counts as the complete
    /// listing's wherever it stands.
    ///
    /// A route of the complete listing is the ENI's where it is of no
    /// device-less type, holds no `encap` block, and names the ENI's device
    /// and no other: as its one device, or on every next hop of a multipath
    /// route, each of which names its device. A next hop is a `nexthop`
    /// word the reader takes as one: the same word as a device's name or as
    /// the name the host gives a protocol, scope, table or realm is that
    /// attribute's value. A name is the ENI's where it is `name`.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a line of either route listing that the loose
    /// [`RouteWords::read`] cannot read, for a route of either listing
    /// that the reader marks as holding a program's annotation, and for a
    /// line an index leads, which no route command prints.
    pub(crate) fn read(output: &'o str, index: u32, name: Option<&str>) -> io::Result<Self> {
        /// Where a line of the output stands.
        #[derive(PartialEq)]
        enum Section {
            Own,
            Complete,
        }
        // An error shows the head of its line: a multipath route's line can run to kilobytes.
        let unreadable = |what: &str, line: &str| {
            let shown: String = line.chars().take(240).collect();
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the route read of interface index {index}: {what}: {shown:?}"),
            )
        };
        let (mut own, mut named, mut listed_others) = (Vec::new(), Vec::new(), Vec::new());
        let mut witnessed = false;
        let mut section = Section::Own;
        let mut listed: Vec<&str> = Vec::new();
        for line in lines(output) {
            // `ip` ends a word at ASCII whitespace, so a device name holding other whitespace stays one word.
            listed.clear();
            listed.extend(line.split_ascii_whitespace());
            let Some(first) = listed.first() else {
                continue;
            };
            // A route prints led by its type or its destination. A line an index leads is no line a
            // route command prints: the read takes no route and no witness of the tables from it.
            if priority(first) {
                return Err(unreadable(
                    "a line an index leads, which is no route's",
                    line,
                ));
            }
            let route = RouteWords::read(&listed, false).ok_or_else(|| {
                let what = match section {
                    Section::Own => "a line of the device's own listing",
                    Section::Complete => "a line of the complete listing",
                };
                unreadable(what, line)
            })?;
            // `ip` prints a program's annotation as it stands, so no word behind the reader's mark can be
            // told from the route's own, and the read takes none: such a route refuses it, in either listing.
            // An annotation's newline can end the line ahead of the program's name, where the reader has no
            // route to mark, and the words behind the newline then read as a route: the line the reader
            // could not read refused the read above.
            if route.annotated {
                return Err(unreadable("a route with a program's annotation", line));
            }
            witnessed |= route.witnesses();
            // The listing by device prints no route's device, and the complete listing prints the device
            // of each route that has one: the first route that names its device ends the device's own
            // listing.
            if route.device.is_some() {
                section = Section::Complete;
            }
            // A route of a device-less type, a multipath route and one through a nexthop object that names
            // no device print the same in both listings: each counts as the complete listing's wherever it
            // stands.
            let device_less = route.kind.is_some_and(|kind| DEVICE_LESS.contains(&kind));
            let either = device_less || route.object || route.nexthops > 0;
            if section == Section::Own && !either {
                if names_a_value(&listed) {
                    named.push(route.destination);
                }
                // A line a strict read refuses is no route a capture records.
                if let Some(route) = RouteWords::read(&listed, true) {
                    own.push(route.words);
                }
                continue;
            }
            listed_others.push(route);
        }
        // A route of a device-less type is no device's, whatever device its line names, and a route
        // with an `encap` block lists the block's words beside its own, some of which read as the
        // route's. A next hop that names no
        // device may leave through any.
        let ours = |route: &RouteWords| {
            let device_less = route.kind.is_some_and(|kind| DEVICE_LESS.contains(&kind));
            let mut devices = route.device.iter().chain(&route.hops).peekable();
            !device_less
                && !route.encap
                && route.hops.len() == route.nexthops
                && devices.peek().is_some()
                && devices.all(|device| name == Some(*device))
        };
        listed_others.retain(|route| !ours(route));
        Ok(Self {
            own,
            named,
            numbered: Vec::new(),
            others: listed_others,
            index,
            witnessed,
        })
    }

    /// The read's routes as of every table, which a
    /// release needs before it writes a recorded route, and without which
    /// the read hands out no verb ([`EveryTable::verb`]). `ip` looks the
    /// word `all` of `table all` up among the host's table names before it
    /// reads it as every table: where a names file gives a table that
    /// name, both listings hold that one table, and a main-table route of
    /// another device under a recorded key is left out, so a verb chosen
    /// among them could be a replace over that route. A listing of every
    /// table prints the `table` word on each route outside the main table,
    /// so the listings count as of every table where one route of either,
    /// with no `encap` block, lists a `table` of its own, as the
    /// local-table entries of an interface's address do.
    ///
    /// # Errors
    ///
    /// `InvalidData`, naming both listings, where no such route stands in
    /// either: on a host whose word `all` names one table, and in a network
    /// namespace whose route listings hold no route outside the main table.
    pub(crate) fn of_every_table(&self) -> io::Result<EveryTable<'_, 'o>> {
        if self.witnessed {
            return Ok(EveryTable(self));
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "the route read of interface index {}: neither the device's own listing nor the \
                 complete listing holds a route that lists a table, so `table all` may have listed \
                 one table",
                self.index
            ),
        ))
    }
}

/// Whether `listed`, the words of a printed route, hold a value under a
/// name of the host's names files: a word behind `proto`, `scope`, `tos`,
/// `realm` or `realms` that is none a capture writes for a value
/// ([`written`]), no number in the capture's form and no name `ip` holds
/// built in. A route that holds none stands in the printed listing in the
/// words a record holds for it.
fn names_a_value(listed: &[&str]) -> bool {
    let number = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    let named = |attribute: &str, word: &str| match attribute {
        "proto" => !number(word) && (0..=255).all(|value| names::protocol(value) != Some(word)),
        "scope" => !number(word) && (0..=255).all(|value| names::scope(value) != Some(word)),
        "tos" => !word.strip_prefix("0x").is_some_and(|digits| {
            digits.len() == 2 && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
        }),
        "realm" => !number(word),
        "realms" => !(word.split_once('/')).is_some_and(|(from, to)| number(from) && number(to)),
        _ => false,
    };
    (1..listed.len()).any(|at| named(listed[at - 1], listed[at]))
}

/// The routes of a read whose listings are of every table
/// ([`HostRoutes::of_every_table`]): the one place a recorded route's verb
/// is chosen, so no verb is chosen among listings that may have left a
/// route out for being of one table.
pub(crate) struct EveryTable<'h, 'o>(&'h HostRoutes<'o>);

impl EveryTable<'_, '_> {
    /// The `ip route` verb that writes the recorded route `route` beside
    /// these routes, or `None` for a route that needs no command.
    ///
    /// `replace` where no route that is not the ENI's stands under the
    /// route's key ([`RouteWords::holds_key_of`]), and for a recorded route
    /// the reader cannot read, which has no key. Where one stands: `None`
    /// when the ENI's own listing holds the route in its recorded words,
    /// and `append` when it does not.
    ///
    /// That is one question, whether the ENI's own listing holds the
    /// recorded words, and it has two prints to answer from: the printed
    /// listing first, and the listing by numbers, written in the spelling
    /// of a record, where the first could not say because it holds a
    /// value under a name of the host's files
    /// ([`HostRoutes::asks_numbers`]).
    pub(crate) fn verb(&self, route: &str) -> Option<&'static str> {
        let words: Vec<&str> = route.split_whitespace().collect();
        // Whether the ENI's own listing holds the recorded words, in either print.
        let stands = || {
            self.0.own.contains(&words)
                || (self.0.numbered.iter()).any(|own| own.iter().eq(words.iter()))
        };
        match self.0.holds_key_of(&words) {
            false => Some("replace"),
            true if stands() => None,
            true => Some("append"),
        }
    }
}

/// Whether `text` is an ENI ID: `eni-` followed by hexadecimal digits, the
/// grammar ENI resolution requires.
pub fn is_eni_id(text: &str) -> bool {
    text.strip_prefix("eni-")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
#[path = "eni_route_census_tests.rs"]
mod route_census_tests;
