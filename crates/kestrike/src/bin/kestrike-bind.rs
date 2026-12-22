//! Binds the configured EBS volume's NVMe controller, the dataplane ENI, or
//! both to `vfio-pci` for Kestrike, or releases them back to their
//! kernel drivers.
//!
//! ```text
//! kestrike-bind --wc-manifest <file> [--volume vol-0123456789abcdef0 [--kind <ebs|nvme|hdd>] [--serial <text>]]
//!     [--eni eni-0123456789abcdef0 --peer <ipv4>...] [--allow-no-iommu] [--state-dir /run/kestrike]
//!     [--other-state-dir <dir>...]
//! kestrike-bind --release [--state-dir /run/kestrike] [--other-state-dir <dir>...]
//! kestrike-bind --help
//! ```
//!
//! `--help`, or `-h`, as the only argument prints this text on standard
//! output and exits 0, unprivileged; beside another word it is an unknown
//! argument.
//!
//! A bind that succeeds leaves its record as the file `mappings` in the
//! state directory, the file a client's start takes as `--mappings`,
//! prints `bound` and the record's fields on standard output, as one
//! line, and exits 0. A release that succeeds restores each recorded
//! device, removes that file, prints `released` and exits 0. A bind or a
//! release that refuses or fails prints its line on standard error and
//! exits 1.
//!
//! `--kind` states what the volume is, `ebs` when absent, and `--serial` the
//! controller's serial, which a kind whose serial is no volume ID requires;
//! the bind refuses a statement the controller's model, PCI pair or serial
//! contradicts and prints the refusal's code with what it read.
//!
//! An owner binds its volume and its ENI; a client binds its ENI alone. Each
//! `--peer` names a peer's IPv4 address, whose next-hop MAC the bind records.
//! Each `--other-state-dir` names another owner's state directory on this
//! host; a bind or release of a device its mappings file records refuses
//! before any driver write or record change. A read error on such a
//! mappings file also fails the bind or release before any driver write.
//! The manifest names the approved write-combining kernel and VFIO modules;
//! `--wc-manifest` names the manifest file itself, which the tool opens with
//! `O_NOFOLLOW`.
//! Run as root in the host's PID namespace. The state directory and every
//! directory above it, the manifest and each approved module file must be
//! root-owned and writable by root only.
//! The state directory must reside on a local file system type.
//! A bind makes a state directory that does not exist, with mode 0700, and
//! each directory above it that does not. A release makes none: where its
//! state directory, `/run/kestrike` when `--state-dir` is absent, does not
//! exist, it prints the directory's path and exits 1.
//!
//! For an ENI a bind and a release read the host's links and routes as
//! `ip` prints them, and refuse the listings they cannot take whole. A
//! listing `ip` flags as interrupted, with a warning on its standard error
//! and an exit of success, is a failed read, and so are a listing whose
//! dump `ip` reports as ended early beside such an exit and a listing whose
//! bytes are no valid UTF-8: a bind refuses, and the replay of a release
//! that read it fails at its `network` step, ahead of the commands that
//! would rest on the listing. A release whose replay failed looks the
//! returned ENI up again and replays from its first command, with listings
//! of its own, where the ENI's name changed meanwhile; under an unchanged
//! name, and behind the last such rerun, it fails at its `network` step
//! with the mappings file kept. `ip` prints an address's label, the device
//! name a policy rule selects by and a link's alias as they stand, so the
//! words behind a newline in one print on a line of their own. A bind and
//! a release ask each `ip` program for its route listings first and read a
//! line as a route only ahead of the first line an index opens: a line
//! behind that one that no index opens refuses a bind with `text`, and
//! fails a release at its `network` step before any route command, with
//! the mappings file kept. A bind and a release ask
//! `ip` for the routes of `table all`, and `ip` looks the word up among the
//! host's table names before it reads it as every table: where the table
//! names file names a table `all`, the listings hold that one table, with
//! no `table` word on any route. A listing of every table prints that word
//! on each route outside the main table, so a bind and a release take
//! their IPv4 route listings as of every table only where one route of
//! them, with no tunnel encapsulation, lists a `table`, as the local-table
//! routes of an address do. Where none does, and no other refusal of what
//! the listings hold answers first, a bind refuses with `tables`,
//! and a release whose mappings file holds a route fails at its `network`
//! step before any route command, with the mappings file kept: on a host
//! that names a table `all`, and in a network namespace whose route
//! listings hold no route outside the main table. A bind's second `ip`
//! program lists the IPv6 routes and looks the word up on its own, so a
//! bind judges its IPv6 listings by a route of their own that lists a
//! `table`, where the network namespace holds an IPv6 address; in a
//! namespace with no IPv6 address it asks nothing of them.
//!
//! What a release reads and cannot check stays with the host and the
//! deployment. Each line states what a release does where it does not
//! hold:
//!
//! - The bind tool runs in the network namespace whose devices its `/sys`
//!   shows. A release finds the returned ENI and its interface index
//!   under `/sys` and names it to `ip` by that index: in another network
//!   namespace than the one its `/sys` shows, the release sets the MTU,
//!   the link state, the addresses and the routes on the device that
//!   holds that index there, and removes the mappings file where its
//!   commands succeed.
//! - The host's `ip` is iproute2 5.5 or newer: from that release its link
//!   listing prints each device's alternative names. Under an older one
//!   the listing ahead of a release's first command does not show a
//!   device that holds the word `if<N>` as an alternative name. `ip`
//!   resolves the word to that device: the release sets the MTU, the link
//!   state and the addresses on it, and removes the mappings file where
//!   its route read and its route commands succeed as well.
//! - From the bind to the release the deployment keeps the ENI's name and
//!   the word `if<N>` off every other device's name and alternative
//!   names: a release names the ENI by that word and tells its routes by
//!   its link line's name, and it finds another device under either only
//!   in the link listings it reads. A listing that was cut and carries no
//!   flag is read as whole, and a device it left out takes the release's
//!   commands as under an older `ip`.
//! - From the release's read of the ENI's interface index to its last
//!   command the ENI stays registered in its network namespace, so the
//!   index stays the ENI's. A rename keeps the index and fails no
//!   command. Where the ENI leaves and another device takes the freed
//!   index, the release holds the link line of that index to the recorded
//!   MAC in the listing ahead of its first command and in its route read,
//!   and fails at its `network` step where the line holds another; a
//!   device that takes the index behind the route read, or holds the
//!   recorded MAC, takes the commands that follow, and the release removes
//!   the mappings file where they succeed.
//! - No address of the ENI, no policy rule and no link of the host holds
//!   a label, a device name or an alias with a newline. `ip` prints each
//!   as it stands, so the words behind the newline print on a line of
//!   their own, an alias's with the alternative names of its device.
//!   Where no index opens that line, a bind refuses with `text`, and a
//!   release counts the line in the listing ahead of its first command as
//!   holding the word: it fails at its `network` step before any command,
//!   with the mappings file kept, while the alias stands, whether or not
//!   that device holds the word. A line behind the newline that is blank,
//!   or that an index opens, reads as nothing or as a link line of that
//!   index, and stops no release by itself.
//! - No other device's alias holds a backslash ahead of the words
//!   `altname if<N>`. It reads as that alternative name, since `ip` prints
//!   the alias's backslash as it prints its own separator: the release
//!   fails at its `network` step before any command, with the mappings
//!   file kept, while the alias stands, though no device holds the word.
//!   The ENI's own alias with such words fails no release.
//! - The mappings file holds each route as a bind wrote it. A route
//!   another hand wrote into it, with a `table` word or a type of service
//!   in another spelling than `ip` lists, is outside what a release
//!   compares: a release holds such a route's destination, type of
//!   service and metric against the main table's routes, whatever table
//!   the route names. With a `table` word it replaces the route in that
//!   table where no main-table route that is not the ENI's stands under
//!   those three, and otherwise appends it there, or runs no command
//!   where the ENI's own listing holds the route in the file's words.
//! - In each of the host's name files for protocols, scopes, realms and
//!   types of service no two values share a printed spelling: each name
//!   stands for one value, and no name spells another value's number. A
//!   release compares those words as `ip` prints them, and equal words
//!   pass for equal values, in a file unchanged since the bind as in a
//!   changed one: where another device's route stands under a recorded
//!   route's destination, type of service and metric, and the ENI lists a
//!   route in the recorded words that holds another value, the release
//!   runs no command for the recorded route, ends with status 0 with that
//!   route missing, and removes the mappings file.
//! - In those files the names `ip` has built in for protocols and scopes
//!   keep their built-in values, and each name a mappings file holds keeps
//!   its value from the bind through the release's last replay. `ip`
//!   prints a protocol or a scope under its built-in name without reading
//!   the file, and reads every name through the file first, so a file
//!   that gives a built-in name to another value, unchanged since the
//!   bind, makes a bind record one value and a release write another, as
//!   a name whose value changed behind the bind does. The release replays
//!   the route under the value the name has at the replay: where the
//!   kernel takes it, the release ends with status 0 with the route under
//!   another protocol, scope, realm or type of service than the bind
//!   found, and removes the mappings file; where the name stands for no
//!   value by then, or the kernel refuses the route under its value, the
//!   replay fails at its `network` step on every run, with the mappings
//!   file kept.
//!
//! So a deployment that binds an ENI holds these for the bind tool: the
//! network namespace whose devices its `/sys` shows; an
//! `ip` of iproute2 5.5 or newer; the ENI's name and the word `if<N>`
//! reserved against other devices' names and alternative names, and the
//! ENI's interface index kept through a release; labels, rule device
//! names and link
//! aliases with no newline, and aliases with no backslash ahead of
//! `altname`; names
//! files in which each name stands for one value and no name spells
//! another value's number, with each built-in name at its built-in value
//! and each recorded name at its value through the release; and
//! mappings files that the
//! bind tool alone writes. The host gate that admits a host to serve
//! establishes none of them.
//!
//! A bind of a volume checks the volume twice, and each check reads the
//! process table three times: once for open descriptors and, before and
//! after that, for files registered with io_uring instances. Each of the
//! second check's three readings answers only behind a quiet window: one
//! further pass over the process table and the 100 ms behind it, through
//! which the host has started no process or thread. A reading waits for
//! such a window through 300 windows, so it can wait 30 seconds, with the
//! time of its 300 passes on top, and the three readings together three
//! times that: a bind of a volume on a host that keeps starting tasks can
//! run more than 90 seconds before it answers, and it holds its owner
//! lock, its device locks and its record that long. A check also reads
//! the host's count of device events ahead of its three readings and
//! behind them and refuses the bind as `loops` where that count moved, so
//! a check that waits longer leaves such an event more time to fall
//! inside it.
//! A reading that has no answer refuses the bind before any driver write,
//! and the tool prints `identity: unverifiable what=<label>` with the
//! label of the reading's cause. The list of labels is closed, and of a
//! check's three readings the first that has no answer names the label.
//! Ahead of the first
//! reading each check tests the tool's capability and user namespace,
//! and a tool without them prints the capability's label, whatever a
//! reading would meet. The
//! reading of open descriptors: `processes-moving`, the host started a
//! task in every window; `processes-listing`, every listing of the process
//! table the reading allows found a new process or followed a fall of the
//! last task ID; `processes-threads` and `processes-descriptors`, a
//! process's threads or a table's descriptors changed through every
//! listing the reading allows of them; `processes-capability`, the tool
//! lacks `CAP_SYS_PTRACE` or runs outside the initial user namespace, or
//! `/proc` does not show which; `processes-walker`, a thread of the
//! reading failed to start or panicked; `processes-unread`, any other read
//! failed, or the host refused the tool the wait behind a pass or
//! interrupted it eight times in a row with no fall of the span left. A
//! reading of the rings: `rings-moving`, as for the
//! descriptors; `rings-listing`, every listing of the process table the
//! reading allows found a new process; `rings-threads`, no two listings
//! of a process's threads agreed within the reading's bound;
//! `rings-reads`, a ring showed no whole listing of its registered files
//! at every read; `rings-passes`, a task's descriptors showed a sign of a
//! moved ring in every pass, a number that vanished, rings at other
//! numbers, or a ring whose `fdinfo` entry was missing while its
//! descriptor stood; `rings-unread`, any other failed or malformed read,
//! or a wait behind a pass that failed as for the descriptors.
//! Either reading: `processes-covered`, a mount covers an entry of `/proc`
//! that the readings judge, or the tool cannot tell where `/proc` stands
//! among the mounts. Under a `moving`, `listing` or `threads`
//! label, run the bind again once the starts have stopped.
//!
//! Behind the second check the kernel counts the open files of the
//! namespace's block device and of its partitions. The bind sets the
//! device's soft block size to another size than a first open sets,
//! through its exclusive claim, closes the claim, opens it again and reads
//! the size: the kernel sets the size at an open that finds no open file
//! and at no other. Where an open file stood from the bind's set of the
//! size to that open, in any process and whether a descriptor, a ring, a
//! socket's queue or a mapping holds it, and no other process set the
//! size meanwhile, the bind sets the size it found again and refuses with
//! `Identity(OpenFile("<namespace>"))` before any driver write, and prints
//! that the kernel counts an open file the check's readings did not show.
//! Each set that changes the size makes the kernel write the device's
//! dirty pages back and then drop its page cache, and a store that a
//! process holding the namespace open makes through a mapping between the
//! two is lost with no error, so the refusal can cost that process a
//! store. The size's
//! set takes `CAP_SYS_ADMIN`; without it the bind refuses with
//! `Identity(Unverifiable("canary"))`. A process that opens the namespace
//! afresh during the bind's last calls is not counted, nor is an open file
//! beside which another process sets the device's block size between the
//! bind's two claims, and the count reads neither of the namespace's two
//! character devices. So nothing may start on the volume, or set its
//! block size, while a bind of it runs.
//!
//! A bind or a release that refuses prints its refusal as its line: one of
//! the codes below with what it carries.
//!
//! - `Lock`: another holder has the owner lock of the state directory or
//!   the lock of a device the request names or the record holds, or a
//!   lock's file or directory fails its checks.
//! - `OtherOwner`: a directory that `--other-state-dir` names records the
//!   device at the address printed.
//! - `RecordChanged`: the mappings record of such a directory was found
//!   and then could not be read, as while that owner's bind or release
//!   runs.
//! - `AlreadyBound`: the state directory holds an entry under the record's
//!   name that is no symbolic link, and the bind was not performed.
//! - `Request`: the bind names no device, an ENI with no peer, or more
//!   peers than a record holds.
//! - `Wc`: the running kernel or the VFIO modules fail the manifest, at a
//!   release the manifest the record holds.
//! - `identity: <cause>`: the volume's controller is not found
//!   (`not-found`) or is found twice (`duplicate`), contradicts the stated
//!   kind or serial, is in use (`in-use device=<name>`), or has a check
//!   with no answer (`unverifiable what=<label>`); the paragraphs above
//!   state the labels of a reading of the processes. An open file that the
//!   kernel counts and the readings did not show prints
//!   `Identity(OpenFile("<namespace>"))` with a sentence behind it.
//! - `Eni`: the ENI fails its checks, under the codes of the next list.
//! - `Changed`: the device is off its kernel driver; its identity, driver
//!   or override, or the ENI's network state, changed between the bind's
//!   two checks; or a release finds it on a driver it may not unbind it
//!   from.
//! - `Posture`: `vfio-pci` is not loaded; a host with a guest IOMMU has
//!   VFIO's no-IOMMU mode on; a host with none has that mode off, or the
//!   bind lacks `--allow-no-iommu`; or what shows these cannot be read.
//! - `Group`: the device's IOMMU group holds another device, cannot be
//!   listed, or is missing under a guest IOMMU.
//! - `Host`: the host's instance ID or boot ID cannot be read.
//! - `Mappings`: a mappings record cannot be read, is malformed, or was
//!   written on another instance or in another boot. `Mappings(Io(...))`
//!   with `NotFound` is a release whose state directory holds no record,
//!   or a bind or a release with a directory of `--other-state-dir` that
//!   does not exist.
//! - `NotRecorded`: a recorded address no longer holds its recorded device
//!   on `vfio-pci`, on its original driver or on none.
//! - `VfioInUse`: a process still holds the VFIO group of a recorded
//!   device, so its application runs.
//! - `VfioGroup`: the guard of that group cannot be verified, at the step
//!   printed.
//! - `Network`: the released ENI's device did not return under its MAC,
//!   and its network state was not restored.
//! - `Unrestored`: a bind failed with the first error printed, the restore
//!   of the devices it had moved failed with the second, and the record
//!   stays for a release.
//! - A line `<step> failed` or `<step> did not take effect` names the step:
//!   a driver write, `mappings` for the record or `network` for the ENI's
//!   network state, with the device's state behind it.
//!
//! The codes inside `Eni`:
//!
//! - `Id`: the ENI ID is not `eni-` and hexadecimal digits.
//! - `Metadata`: the instance metadata service gave no answer for the path
//!   printed.
//! - `NotFound`: the service lists no interface under the ENI ID, or no
//!   network device of the host carries that interface's MAC.
//! - `Duplicate`: more than one listed interface, or more than one network
//!   device, matches.
//! - `Primary`: the ENI is the instance's primary interface.
//! - `Attribute`: the metadata or device attribute printed is missing or
//!   malformed, or the MAC is not the device's permanent one. As
//!   `local-ipv4s`: the ENI holds another count of private IPv4 addresses
//!   than one, its address lies outside its subnet, or the device does not
//!   hold it.
//! - `NotEna`: the device is not on the `ena` driver, or its PCI ID is not
//!   one the pinned driver supports.
//! - `Management`: the device carries the main table's IPv4 default route
//!   or an IPv6 default route, so the host is reached through it.
//! - `Unverifiable`: the device's network state, or a listing the bind
//!   reads it from, cannot be read or lies outside what a release
//!   restores, under the word printed, as `routes`, `rules`, `text` and
//!   `tables` in this text.
//! - `NextHop`: the next hop toward a peer, at the address printed, stayed
//!   unresolved through every round of the bind's solicits.
//! - `Neighbor`: the kernel's neighbor entry of that next hop is one the
//!   bind refuses and leaves in place.
//! - `Limit`: the metadata listing holds more interfaces than the bind
//!   reads (`listing`), or its requests ended past their deadline
//!   (`deadline`).
//!
//! A bind admits the ENI's network state only inside the domain release
//! restores: its MTU, link state, global IPv4 addresses and main-table IPv4
//! routes (see [`Host::net_state`]). A route of the ENI in a table other
//! than main, apart from the kernel's local-table entries of its addresses,
//! refuses the bind with `routes`. So does a main-table route of the ENI
//! unless release replays it as the same route. Release replays a unicast
//! or multicast route whose every word is its destination, a `via` gateway
//! or one of these attributes: `proto`, `scope` as `host`, `link`, `global`,
//! `site`, `nowhere` or a number, `src`, `metric`, `tos`, `onlink`, a
//! numeric `realm`, a numeric `realms` pair with each side at most 255,
//! `mtu`, `advmss`, `window`, `ssthresh`, `cwnd`, `initcwnd`, `initrwnd`,
//! `reordering`, `hoplimit` and `congctl`, each with an optional `lock`,
//! `quickack` and `fastopen_no_cookie` of 0 or 1, and `features` of one
//! feature. A route with any other word refuses, for example a tunnel
//! encapsulation, an `rtt`, `rttvar` or `rto_min` metric, an offload or trap
//! flag, a nexthop object, or a realm or scope under a name the host gave
//! it. A route with no listed scope refuses unless it is a unicast route
//! through a gateway, and so does a `default` route through an IPv6
//! gateway. The ENI's routes refuse together when two share one
//! destination, type of service and metric, and when a route's gateway is
//! neither one of the ENI's addresses nor inside a prefix route the kernel
//! adds with an address or a link-scope or host-scope route that release
//! replays first; a route with `onlink` needs neither, and an IPv6 gateway
//! must be link-local or `onlink`, on an ENI whose MTU is at least 1280 and
//! a host whose `net.ipv6.conf.default.disable_ipv6` is 0. An address or
//! route line with whitespace outside ASCII refuses.
//! The routes of the host's other devices, and its `blackhole`,
//! `unreachable`, `prohibit`, `throw`, `nat` and `xresolve` routes, which
//! belong to no device, do not refuse the bind, with these exceptions: a
//! main-table one that shares a destination, type of service and metric
//! with a route of the ENI, or the destination and metric when it has a
//! tunnel encapsulation, beside which release could restore the ENI's
//! route only behind it, in an order the record does not hold; a main-table one
//! whose `src` is one of the ENI's addresses, which the kernel removes with
//! the address, and one with a tunnel encapsulation and such a `src` in
//! whatever table it lists, since the encapsulation's words can hold a
//! `table` of their own; a multipath one with a next hop on the ENI; and one through
//! a nexthop object, unless `ip` lists another device for the object, which
//! it does for none when `net.ipv4.nexthop_compat_mode` is 0. A route whose
//! tunnel encapsulation names a program, behind `in`, `out`, `xmit` or
//! `endpoint`, lists the program's annotation as it stands, with its
//! spaces and its newlines, and no word behind the program's name can be
//! told from the route's own. A bind therefore refuses with `routes` where
//! the host holds such a route, in either family, of any type and on any
//! device, and a release, which reads the host's IPv4 routes, fails at its
//! `network` step with the mappings file kept where it holds such an IPv4
//! route: a host that holds a route with a program binds no ENI, and one
//! that holds an IPv4 route with a program releases none, until that route
//! is gone. A bind and a release take the word behind `link_dev`, `oif`,
//! `iif`, `vrftable` and `lookup` of a tunnel encapsulation as the name of
//! a device or a table, whatever it spells; these five and the four that
//! name a program are the words iproute2's source prints a name behind,
//! and the name behind a word that a later release of iproute2 adds is
//! read by its spelling, as a word of the route. Two
//! interfaces in one subnet hold prefix routes under one destination, so
//! give the ENI's addresses a `metric` of their own. Any IPv6 route of
//! the ENI other than the kernel's entries of its link-local address also
//! refuses with `routes`; an IPv4 or IPv6 rule
//! naming the ENI, one of its altnames or one of its addresses refuses with
//! `rules`. Remove those routes and rules before binding, and keep them
//! from returning.
//!
//! Release replays the recorded MTU, link state, addresses and main-table
//! routes. Between the addresses and the routes it reads the host's IPv4
//! routes, since a route may have come to stand under the destination, type
//! of service and metric of a recorded route after the bind, as the prefix
//! route of a second interface in the ENI's subnet does once that interface
//! holds an address at the ENI's metric. The kernel refuses `ip route
//! replace` of the ENI's route there with `File exists` when the ENI holds
//! the route already behind the other route, changes nothing when the
//! ENI's route stands first, and otherwise writes the replace over the
//! first route there. So release runs no command for such a recorded route
//! that the ENI's own listing already holds, appends one that it does not
//! hold behind the other route, and replaces every other recorded route. It
//! tells the ENI's routes in the host's listing by the name the ENI's link
//! line gives in that same read, and writes over no route it read as
//! another device's. What it can still write over, or fail on: a route
//! gained between that read and a route's command; a route that stood
//! through the read while the kernel's listing left it out, as the listing
//! of a route table that changes while it is listed can; and the route of a
//! device whose routes `ip` printed under a name that the ENI holds once
//! the links are listed, behind the routes of that same read. Where
//! another device holds the word `if<N>` the read names the ENI by only
//! while the ENI's own routes are listed, that device's routes read as the
//! ENI's own, and a recorded route among them gets no command. A name that
//! another link's line can spell as well, as a name with `@` beside the
//! name ahead of its `@`, a route with a
//! tunnel encapsulation and a
//! recorded type of service each read toward the other device:
//! release then appends, or runs no command, where a replace was due.
//! Where the ENI's own link line prints its name with `@`, or with the
//! character that stands for bytes that are no UTF-8, release takes no
//! name out of that word, since a device the listing does not show may
//! hold the name it reads as: it fails at its `network` step with the
//! mappings file kept, until the ENI is renamed.
//! Where the ENI itself holds a route
//! under such a recorded route's destination, type of service and metric
//! in other words than the record's, as a prefix route changed after its
//! address made it, release appends the recorded route and the ENI keeps
//! both; where the kernel takes the two for one route, as under a flag the
//! record does not hold or a protocol the host has named since the bind,
//! it refuses the append and the release fails at its
//! `network` step. A release that failed behind an append finds the
//! appended route on its rerun and runs no command for it; where the other
//! device's route is gone by then and the ENI holds another route under
//! that destination, type of service and metric, the rerun's replace is
//! refused until that other route of the ENI is removed. A read that fails, a line of
//! either route listing that release cannot read, a line behind the first
//! link line that no index opens, as a link whose alias holds a newline
//! prints one, or a link line at the ENI's index with another MAC than
//! the recorded one, fails the
//! release at its
//! `network` step before any route command, with the mappings file kept;
//! run the release again, behind the change of the host's state where the
//! failure names one. The read is one `ip` run of at most 30 seconds
//! and 2 MiB of output, twice the output bound of every other tool the bind
//! starts, since it prints the host's link lines beside its IPv4 routes: a
//! host whose link lines and IPv4 routes together print more fails the read
//! on every run.
//! The link listing ahead of a release's first command and the route
//! listing of a bind's capture each run inside 1 MiB. A failed bind
//! restores the ENI's network state the same way.
//! The kernel derives the returned ENI's other entries from those
//! addresses and the host's IPv6 settings at release: the prefix route of
//! the first address of each network and prefix length unless that address
//! has `noprefixroute` or the network lies in 0.0.0.0/8, the local table's
//! entries, and the IPv6 link-local address with its routes. A link-local
//! address assigned
//! by hand, or a derived route deleted before the bind, is replaced by the
//! kernel's own. Release replays an address's `noprefixroute`, which keeps
//! the kernel from adding that address's prefix route. The returned ENI
//! starts from `net.ipv6.conf.default.disable_ipv6`, and the kernel takes
//! a route through an IPv6 gateway only while that setting is 0, so keep it
//! 0 until release.
//!
//! The bind removes the ENI's device with the rest of its state: link
//! attributes such as `alias`, `group` and `qlen`, altnames, nexthop
//! objects that name the device, neighbor entries, queueing disciplines and
//! device sysctls. The returned ENI starts from the kernel's defaults for
//! that state, so apply it again after release. The capture supports Linux
//! 5.14 and later: an earlier kernel's `broadcast` entry for a prefix's
//! network address refuses the bind with `routes`.
//!
//! Arguments are read as OS strings. `--wc-manifest`, `--state-dir` and
//! `--other-state-dir` take any path the OS can name, its bytes passed
//! through unchanged, and an empty value, which names none, is a usage
//! fault; option names and the `--volume`, `--kind`, `--serial`,
//! `--eni` and `--peer` values must be UTF-8 and match their grammar: a
//! `vol-` or `vol` volume ID, `ebs`, `nvme` or `hdd`, 1 to 20 characters
//! from `!` to `~` other than `=`, an `eni-` ENI ID, an IPv4 peer. `--kind`
//! and `--serial` come with `--volume` alone. A missing, conflicting, unknown or
//! malformed argument, a non-UTF-8 textual one, a single-valued option
//! given twice, or a bind without `--wc-manifest`, exits 2 with the
//! usage line before the privilege check, the PID-namespace check or any
//! file, kernel or metadata effect. The line opens with the fault ahead of
//! the usage: a release names each word of a bind beside it, and an ENI
//! with no peer, a peer with no ENI and a kind or a serial with no volume
//! each name the word they lack. Every other refusal and failure exits 1;
//! a failed driver step, or a recorded address that changed, also prints the
//! device's actual state.
//!
//! Release each binding before installing another build or changing the
//! running kernel or VFIO modules: [`Binder::release`] applies the running
//! binary's kernel and VFIO checks to the running host against the manifest
//! the mappings file records, and refuses a binding those checks reject
//! with `Wc`, leaving its devices on `vfio-pci`.
//! [`kestrike::bind::Mappings::read`] refuses a mappings file whose
//! `format` differs from the one [`kestrike::bind::Mappings::write`]
//! writes.

use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kestrike::bind::{
    BindRequest, Binder, DeviceKind, DeviceRequest, EniRequest, Host, Imds, KEPT_ACT, KeptStaging,
    SysfsKernel, VfioPosture, WcManifest, is_cache_volume, is_eni_id, is_serial, is_volume_id,
    prepare_state_dir,
};

/// Seconds the metadata session token stays valid. A bind that names a volume and an ENI reads the service
/// for the ENI a second time behind the volume's second check and its move, and that check is the longest
/// part of a bind: three readings of the processes that each wait through up to 300 windows of one pass and
/// 100 ms, 90 seconds of waiting with the time of 900 passes on top. The token outlasts that check while
/// its passes average under 3.9 seconds.
const TOKEN_TTL: u32 = 3600;

/// What a validated request does.
enum Action {
    Release,
    /// A bind under the write-combining manifest at this path.
    Bind(PathBuf),
}

/// A request whose every argument matches its grammar and whose arguments
/// together choose one action.
struct Arguments {
    action: Action,
    volume: Option<String>,
    kind: Option<DeviceKind>,
    serial: Option<String>,
    eni: Option<String>,
    peers: Vec<Ipv4Addr>,
    allow_no_iommu: bool,
    state_dir: PathBuf,
    others: Vec<PathBuf>,
}

impl Arguments {
    fn device(&self) -> Option<DeviceRequest<'_>> {
        (self.volume.as_deref())
            .map(|volume| DeviceRequest::stated(self.kind, volume, self.serial.as_deref()))
    }
}

fn usage(message: &str) -> ExitCode {
    eprintln!(
        "kestrike-bind: {message}; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu]; or --release; and optionally --state-dir <dir> and --other-state-dir <dir>...; kestrike-bind --help prints the help"
    );
    ExitCode::from(2)
}

/// This file as the build reads it, which [`HELP`] alone takes from.
const SOURCE: &[u8] = include_bytes!("kestrike-bind.rs");

/// The head comment's bytes: the leading lines of this file that `//!` opens. `--help` prints them, so the help
/// is the comment the build read.
static HELP: [u8; head(SOURCE)] = {
    let mut help = [0; head(SOURCE)];
    let mut at = 0;
    while at < help.len() {
        help[at] = SOURCE[at];
        at += 1;
    }
    help
};

/// The length of the leading lines of `source` that `//!` opens.
const fn head(source: &[u8]) -> usize {
    let mut at = 0;
    while at + 3 <= source.len()
        && source[at] == b'/'
        && source[at + 1] == b'/'
        && source[at + 2] == b'!'
    {
        while at < source.len() && source[at] != b'\n' {
            at += 1;
        }
        if at < source.len() {
            at += 1;
        }
    }
    at
}

/// The head comment as `--help` prints it: each line without its `//!` and the one space behind it, and without
/// the lines that open and close a code block.
fn help() -> String {
    String::from_utf8_lossy(&HELP)
        .lines()
        .map(|line| line.strip_prefix("//!").unwrap_or(line))
        .map(|line| line.strip_prefix(' ').unwrap_or(line))
        .filter(|line| !line.starts_with("```"))
        .flat_map(|line| [line, "\n"])
        .collect()
}

/// `result` alone determines the exit status: 0 for `Ok`, 1 for `Err`.
///
/// After the bind or the release returns, `ended` ignores `SIGXFSZ`, so a write past the file size limit returns
/// an error and the process keeps the operation's exit status. If setting the `SIGXFSZ` disposition fails, `ended`
/// returns the operation's status before writing output.
fn ended(
    result: Result<String, impl std::fmt::Display>,
    kept: impl IntoIterator<Item = impl std::fmt::Display>,
    shared: impl FnOnce() -> bool + Send + 'static,
) -> u8 {
    let status = match result {
        Ok(_) => 0,
        Err(_) => 1,
    };
    if [libc::SIGXFSZ, libc::SIGTTOU]
        .into_iter()
        .any(|signal| ignored(signal).is_err())
    {
        return status;
    }
    let mut lines: String = kept
        .into_iter()
        .map(|kept| format!("kestrike-bind: owner lock: {kept}\n"))
        .collect();
    if let Err(error) = &result {
        lines.push_str(&format!("kestrike-bind: {error}\n"));
    }
    let verdict = result.map_or_else(|_| String::new(), |verdict| format!("{verdict}\n"));
    let both = !verdict.is_empty() && !lines.is_empty();
    if both && bounded(shared) == Some(true) {
        bounded(move || {
            written(std::io::stdout(), &verdict);
            written(std::io::stderr(), &lines);
        });
        return status;
    }
    if !lines.is_empty() {
        bounded(move || written(std::io::stderr(), &lines));
    }
    if !verdict.is_empty() {
        bounded(move || written(std::io::stdout(), &verdict));
    }
    status
}

fn ignored(signal: libc::c_int) -> std::io::Result<()> {
    // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of `signal`
    // alone.
    match unsafe { libc::signal(signal, libc::SIG_IGN) } {
        libc::SIG_ERR => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

fn one_pipe() -> bool {
    use std::os::fd::AsFd as _;
    use std::os::unix::fs::FileTypeExt as _;
    let pipe = |stream: std::os::fd::BorrowedFd<'_>| {
        let meta = std::fs::File::from(stream.try_clone_to_owned().ok()?)
            .metadata()
            .ok()?;
        (meta.file_type().is_fifo()).then(|| (meta.dev(), meta.ino()))
    };
    let (output, errors) = (std::io::stdout(), std::io::stderr());
    match (pipe(output.as_fd()), pipe(errors.as_fd())) {
        (Some(output), Some(errors)) => output == errors,
        _ => false,
    }
}

const PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

/// Owns the handle of each helper that outlasted [`PATIENCE`]; a later timeout joins the ones that have finished.
static HELPERS: kept_threads::Kept<()> = kept_threads::Kept::new();

fn bounded<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, wait) = std::sync::mpsc::sync_channel(1);
    let helper = std::thread::Builder::new().name("kestrike-bind-end".to_owned());
    #[expect(
        clippy::disallowed_methods,
        reason = "kestrike-bind's entry point runs outside simulation, and the helper bounds its wait on the stream"
    )]
    let helper = helper
        .spawn(move || {
            let _ = done.send(work());
        })
        .ok()?;
    let value = wait.recv_timeout(PATIENCE);
    match value {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            HELPERS.keep_and_join_finished(Some(helper), kept_threads::forget_payload);
        }
        _ => kept_threads::forget_payload(helper.join()),
    }
    value.ok()
}

#[expect(
    clippy::disallowed_methods,
    reason = "kestrike-bind's entry point runs outside simulation, and the deadline bounds the helper's wait for room"
)]
fn written(stream: impl std::os::fd::AsFd, text: &str) {
    use std::os::fd::AsRawFd as _;
    let Ok(sink) = stream.as_fd().try_clone_to_owned() else {
        return;
    };
    let mut sink = std::fs::File::from(sink);
    let until = std::time::Instant::now() + PATIENCE;
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
        match std::io::Write::write(&mut sink, rest) {
            Ok(0) => return,
            Ok(taken) => rest = &rest[taken..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                let left = until.saturating_duration_since(std::time::Instant::now());
                let wait = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
                let mut descriptor = libc::pollfd {
                    fd: sink.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                };
                // SAFETY: `descriptor` is one initialized `pollfd` that names this file's open descriptor, and `poll`
                // reads and writes that one entry.
                if wait == 0 || unsafe { libc::poll(&raw mut descriptor, 1, wait) } == 0 {
                    return;
                }
            }
            Err(_) => return,
        }
    }
}

fn arguments(mut args: impl Iterator<Item = OsString>) -> Result<Arguments, ExitCode> {
    let (mut volume, mut eni, mut manifest) = (None, None, None::<PathBuf>);
    let (mut kind, mut serial) = (None::<DeviceKind>, None::<String>);
    let (mut peers, mut release, mut allow_no_iommu) = (Vec::<Ipv4Addr>::new(), false, false);
    let mut state_dir = None::<PathBuf>;
    let mut others = Vec::new();
    while let Some(arg) = args.next() {
        let Some(name) = arg.to_str() else {
            return Err(usage(&format!("unknown argument {}", arg.display())));
        };
        let mut value = || {
            args.next()
                .ok_or_else(|| usage(&format!("{name} needs a value")))
        };
        // A textual value must be UTF-8 and match `grammar`; `what` names it.
        let mut text = |grammar: fn(&str) -> bool, what: &str| {
            let text = value()?
                .into_string()
                .map_err(|_| usage(&format!("{name} needs UTF-8")))?;
            if grammar(&text) {
                Ok(text)
            } else {
                Err(usage(&format!("{name} needs {what}")))
            }
        };
        // A single-valued option given twice is a conflict.
        let once = |slot: bool| {
            if slot {
                Err(usage(&format!("{name} given twice")))
            } else {
                Ok(())
            }
        };
        let parsed = match name {
            "--volume" => once(volume.is_some())
                .and_then(|()| text(is_volume_id, "a volume ID"))
                .map(|v| volume = Some(v)),
            "--kind" => once(kind.is_some())
                .and_then(|()| value())
                .and_then(|v| v.into_string().map_err(|_| usage("--kind needs UTF-8")))
                .and_then(|v| {
                    DeviceKind::parse(&v)
                        .map(|parsed| kind = Some(parsed))
                        .ok_or_else(|| usage("--kind needs ebs, nvme or hdd"))
                }),
            "--serial" => once(serial.is_some())
                .and_then(|()| text(is_serial, "1 to 20 characters from ! to ~ other than ="))
                .map(|v| serial = Some(v)),
            "--eni" => once(eni.is_some())
                .and_then(|()| text(is_eni_id, "an ENI ID"))
                .map(|v| eni = Some(v)),
            "--peer" => value().and_then(|v| {
                v.into_string()
                    .ok()
                    .and_then(|v| v.parse::<Ipv4Addr>().ok())
                    .map(|ip| peers.push(ip))
                    .ok_or_else(|| usage("--peer needs an IPv4 address"))
            }),
            "--wc-manifest" => once(manifest.is_some())
                .and_then(|()| value())
                .map(|v| manifest = Some(v.into())),
            "--state-dir" => once(state_dir.is_some())
                .and_then(|()| value())
                .map(|v| state_dir = Some(v.into())),
            "--other-state-dir" => value().map(|v| others.push(PathBuf::from(v))),
            "--release" => {
                release = true;
                Ok(())
            }
            "--allow-no-iommu" => {
                allow_no_iommu = true;
                Ok(())
            }
            other => Err(usage(&format!("unknown argument {other}"))),
        };
        parsed?;
    }
    // An empty value names no file and no directory, as the expansion of an unset shell variable gives one:
    // it is a usage fault of the option that takes the path.
    let unnamed = |path: &PathBuf| path.as_os_str().is_empty();
    let paths = [
        ("--wc-manifest", manifest.as_ref().is_some_and(unnamed)),
        ("--state-dir", state_dir.as_ref().is_some_and(unnamed)),
        ("--other-state-dir", others.iter().any(unnamed)),
    ];
    if let Some((name, _)) = paths.iter().find(|(_, unnamed)| *unnamed) {
        return Err(usage(&format!(
            "{name} needs a path, and the value given is empty"
        )));
    }
    let state_dir = state_dir.unwrap_or_else(|| PathBuf::from("/run/kestrike"));
    let binding = volume.is_some() || eni.is_some();
    let stated = kind.is_some() || serial.is_some();
    if release {
        // A release reads its devices from the record, so each word of a bind beside it is the fault.
        let beside = [
            ("--volume", volume.is_some()),
            ("--kind", kind.is_some()),
            ("--serial", serial.is_some()),
            ("--eni", eni.is_some()),
            ("--peer", !peers.is_empty()),
            ("--wc-manifest", manifest.is_some()),
            ("--allow-no-iommu", allow_no_iommu),
        ];
        let beside: Vec<&str> = (beside.iter())
            .filter_map(|&(word, given)| given.then_some(word))
            .collect();
        if let Some((last, first)) = beside.split_last() {
            let words = match first {
                [] => (*last).to_owned(),
                first => format!("{} or {last}", first.join(", ")),
            };
            return Err(usage(&format!("--release takes no {words}")));
        }
    } else {
        if stated && volume.is_none() {
            return Err(usage("--kind and --serial need --volume"));
        }
        // Peers come with an ENI, and an ENI with at least one peer.
        if eni.is_none() && !peers.is_empty() {
            return Err(usage("--peer needs --eni"));
        }
        if !binding {
            return Err(usage("choose one action"));
        }
        if eni.is_some() && peers.is_empty() {
            return Err(usage("--eni needs at least one --peer"));
        }
    }
    if serial.is_some() && !volume.as_deref().is_some_and(is_cache_volume) {
        return Err(usage(
            "--volume with --serial needs vol or vol- followed by 1 to 17 lowercase hexadecimal digits",
        ));
    }
    // Every argument is checked before the privilege check and any effect.
    let action = match manifest {
        None if release => Action::Release,
        Some(manifest) => Action::Bind(manifest),
        None => return Err(usage("--wc-manifest is required")),
    };
    Ok(Arguments {
        action,
        volume,
        kind,
        serial,
        eni,
        peers,
        allow_no_iommu,
        state_dir,
        others,
    })
}

fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let [word] = words.as_slice()
        && (word == "--help" || word == "-h")
    {
        written(std::io::stdout(), &help());
        return ExitCode::SUCCESS;
    }
    let arguments = match arguments(words.into_iter()) {
        Ok(arguments) => arguments,
        Err(code) => return code,
    };
    // SAFETY: reads the effective user ID.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("kestrike-bind: must run as root");
        return ExitCode::FAILURE;
    }
    let host = Host::system();
    // The in-use check walks this process's view of the process table, which
    // lists every holder of a device only in the host's PID namespace.
    match host.in_initial_pid_namespace() {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("kestrike-bind: must run in the host's PID namespace");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("kestrike-bind: cannot identify the PID namespace: {error}");
            return ExitCode::FAILURE;
        }
    }
    // A release reads the record of a directory that stands. One that does not exist holds none: the release
    // names the directory it was given and makes none in its place.
    if matches!(arguments.action, Action::Release) && absent(&arguments.state_dir) {
        eprintln!(
            "kestrike-bind: the state directory {:?} does not exist; the requested release was not performed",
            arguments.state_dir
        );
        return ExitCode::FAILURE;
    }
    // A directory another user can write, at or above the state directory,
    // could swap in a planted lock or mappings file, or redirect its creation.
    if let Err(error) = prepare_state_dir(&arguments.state_dir, 0) {
        eprintln!("kestrike-bind: {error}");
        return ExitCode::FAILURE;
    }
    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: arguments.state_dir.clone(),
    };
    let (result, kept) = match &arguments.action {
        Action::Release => {
            let (released, kept) = binder.release_kept(&arguments.others);
            (released.map(|()| "released".to_owned()), kept)
        }
        Action::Bind(manifest_path) => {
            let manifest = match WcManifest::read(manifest_path) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!(
                        "kestrike-bind: write-combining manifest {}: {error:?}",
                        manifest_path.display()
                    );
                    return ExitCode::FAILURE;
                }
            };
            let root_only = |path: &Path| {
                let trusted = std::fs::metadata(path)
                    .is_ok_and(|meta| meta.uid() == 0 && meta.mode() & 0o022 == 0);
                if !trusted {
                    eprintln!(
                        "kestrike-bind: {} must be root-owned and writable by root only",
                        path.display()
                    );
                }
                trusted
            };
            if !manifest
                .modules
                .iter()
                .all(|module| root_only(&module.file))
            {
                return ExitCode::FAILURE;
            }
            let metadata = match (arguments.eni.is_some())
                .then(|| Imds::connect(TOKEN_TTL))
                .transpose()
            {
                Ok(metadata) => metadata,
                Err(error) => {
                    eprintln!("kestrike-bind: instance metadata: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let request = BindRequest {
                device: arguments.device(),
                eni: (arguments.eni.as_deref())
                    .zip(metadata.as_ref())
                    .map(|(id, metadata)| EniRequest {
                        id,
                        peers: &arguments.peers,
                        metadata,
                    }),
                posture: VfioPosture {
                    allow_no_iommu: arguments.allow_no_iommu,
                },
                wc: &manifest,
                others: &arguments.others,
            };
            let (bound, kept) = binder.bind_kept(&request);
            (bound.map(|mappings| format!("bound {mappings:?}")), kept)
        }
    };
    let report = located(&kept, &arguments.state_dir);
    ExitCode::from(ended(result, report, one_pipe))
}

/// Whether no entry stands at `path`: the lookup of its last name, which follows no link there, finds none.
/// Every other answer, an entry of any kind and a lookup that fails for another cause, is left to the checks
/// of the state directory.
fn absent(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

fn located<'a>(
    kept: &'a [KeptStaging],
    state_dir: &'a Path,
) -> impl Iterator<Item = impl std::fmt::Display + 'a> {
    kept.iter()
        .map(move |kept| kept.located(state_dir, KEPT_ACT))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOLUME: &str = "vol-0123456789abcdef0";

    /// A path counts as absent only where no entry stands at its last name: a missing name and a name under a
    /// missing directory. A directory, a file and a symbolic link to nothing each stand there, and so does a
    /// name under a file, whose lookup fails for another cause than a missing entry. A test that follows the
    /// link, or takes every failed lookup for absence, fails here.
    #[test]
    fn only_a_missing_entry_counts_as_an_absent_state_directory() {
        let dir = std::env::temp_dir().join(format!("kestrike-bind-absent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("premise: a scratch directory");
        let file = dir.join("file");
        std::fs::write(&file, "").unwrap();
        let dangling = dir.join("dangling");
        std::os::unix::fs::symlink(dir.join("nothing"), &dangling).unwrap();
        let cases = [
            (dir.join("missing"), true),
            (dir.join("missing").join("below"), true),
            (dir.clone(), false),
            (file.clone(), false),
            (dangling, false),
            (file.join("below"), false),
        ];
        for (path, expected) in cases {
            assert_eq!(absent(&path), expected, "{}", path.display());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_parsed_request_carries_the_stated_kind_and_serial() {
        let cases: [(&[&str], DeviceRequest<'_>); 3] = [
            (
                &[],
                DeviceRequest {
                    kind: DeviceKind::Ebs,
                    volume: VOLUME,
                    serial: None,
                },
            ),
            (
                &["--kind", "hdd"],
                DeviceRequest {
                    kind: DeviceKind::Hdd,
                    volume: VOLUME,
                    serial: None,
                },
            ),
            (
                &["--kind", "nvme", "--serial", "AWS1"],
                DeviceRequest {
                    kind: DeviceKind::Nvme,
                    volume: VOLUME,
                    serial: Some("AWS1"),
                },
            ),
        ];
        for (extra, expected) in cases {
            let args = ["--wc-manifest", "m", "--volume", VOLUME]
                .iter()
                .chain(extra);
            let parsed = arguments(args.map(OsString::from)).expect("premise: a valid request");
            assert_eq!(parsed.device(), Some(expected), "{extra:?}");
        }
    }

    const REPORT_CHILD: &str = "KESTRIKE_BIND_REPORT_CHILD";
    const KEPT: [&str; 2] = ["a kept entry", "another kept entry"];
    const KEPT_LINES: &str =
        "kestrike-bind: owner lock: a kept entry\nkestrike-bind: owner lock: another kept entry\n";

    /// Runs the test `id` of this executable as a child with `REPORT_CHILD` set to `scenario` and standard error on
    /// `stderr`, and returns the child's exit status and standard output within 60 seconds.
    fn child(
        id: &str,
        scenario: &str,
        stderr: impl Into<std::process::Stdio>,
    ) -> (std::process::ExitStatus, String) {
        let piped = std::process::Stdio::piped();
        let (status, _, mut child) = child_onto(id, scenario, piped, stderr);
        let mut stdout = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut stdout).unwrap();
        (status, stdout)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the case bounds its wait for a child process with host time"
    )]
    fn child_onto(
        id: &str,
        scenario: &str,
        stdout: impl Into<std::process::Stdio>,
        stderr: impl Into<std::process::Stdio>,
    ) -> (
        std::process::ExitStatus,
        std::time::Duration,
        std::process::Child,
    ) {
        use std::time::{Duration, Instant};
        let started = Instant::now();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", id, "--test-threads=1", "--nocapture"])
            .env(REPORT_CHILD, scenario)
            .stdin(std::process::Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .expect("premise: the test executable starts");
        let deadline = started + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("the child ran past its deadline");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        (status, started.elapsed(), child)
    }

    /// The cases set their expected wait for a stalled stream or probe independently of `PATIENCE`.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(2);

    const ROOM: std::time::Duration = std::time::Duration::from_millis(1500);

    const HOLD: std::time::Duration = std::time::Duration::from_secs(5);

    const OBSERVED: &str = "status 6: the probe ran another number of times than once for two texts; 7: the report \
                            waited outside one wait for its stalled stream or probe; 8: the list held another \
                            number of unfinished helpers than the scenario stalls; 9: the list gave another number \
                            of handles to a join than the scenario stalls";

    fn pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
        use std::os::fd::{FromRawFd as _, OwnedFd};
        let mut ends = [0; 2];
        assert_eq!(
            // SAFETY: `ends` holds room for the two descriptors `pipe2` writes.
            unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) },
            0
        );
        // SAFETY: `pipe2` succeeded, so each entry is a descriptor this case now owns.
        unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) }
    }

    fn full_pipe(waits: bool) -> (std::os::fd::OwnedFd, std::fs::File) {
        use std::os::fd::AsRawFd as _;
        let (reader, writer) = pipe();
        let mut sink = std::fs::File::from(writer);
        let fd = sink.as_raw_fd();
        // SAFETY: `sink` keeps `fd` open through each `fcntl` call.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        // SAFETY: `sink` keeps `fd` open through each `fcntl` call.
        let set = |flags: libc::c_int| unsafe { libc::fcntl(fd, libc::F_SETFL, flags) };
        assert_eq!(set(flags | libc::O_NONBLOCK), 0);
        let block = [b'x'; 4096];
        while std::io::Write::write(&mut sink, &block).is_ok() {}
        if waits {
            assert_eq!(set(flags), 0);
        }
        (reader, sink)
    }

    fn stalled(onto: &[libc::c_int]) -> std::os::fd::OwnedFd {
        use std::os::fd::AsRawFd as _;
        let (reader, sink) = full_pipe(true);
        for &descriptor in onto {
            // SAFETY: `sink` keeps its descriptor open through the `dup2` call.
            let placed = unsafe { libc::dup2(sink.as_raw_fd(), descriptor) };
            assert_eq!(
                placed, descriptor,
                "premise: the full pipe as a standard stream"
            );
        }
        reader
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the case times the report and bounds its wait for a released helper with host time"
    )]
    fn released_in_the_child() -> ! {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        static PROBED: AtomicUsize = AtomicUsize::new(0);
        let scenario = std::env::var(REPORT_CHILD).unwrap_or_default();
        let result = match scenario.as_str() {
            "failed" => Err("the release refused".to_owned()),
            _ => Ok("released".to_owned()),
        };
        let kept: &[&str] = match scenario.as_str() {
            "bare" => &[],
            _ => &KEPT,
        };
        let both = result.is_ok() && !kept.is_empty();
        let reader = match scenario.as_str() {
            "stalled output" | "kept helper" => Some(stalled(&[1])),
            "one stalled pipe" => Some(stalled(&[1, 2])),
            _ => None,
        };
        let (release, held) = std::sync::mpsc::channel::<()>();
        if scenario == "one full pipe" {
            // SAFETY: Descriptor 2 stays open through the `dup2` call.
            let placed = unsafe { libc::dup2(2, 1) };
            assert_eq!(
                placed, 1,
                "premise: standard error's pipe as standard output"
            );
        }
        let holds = scenario == "held probe";
        let probe = move || {
            PROBED.fetch_add(1, Ordering::SeqCst);
            match holds {
                true => held.recv_timeout(HOLD).is_err(),
                false => one_pipe(),
            }
        };
        let stalls = usize::from(reader.is_some() || holds || scenario == "stalled");
        let began = Instant::now();
        let status = ended(result, kept, probe);
        let waited = began.elapsed();
        if PROBED.load(Ordering::SeqCst) != usize::from(both) {
            std::process::exit(6)
        }
        if stalls == 1 && !(WAIT <= waited && waited < WAIT + ROOM) {
            std::process::exit(7)
        }
        if HELPERS.unfinished() != stalls {
            std::process::exit(8)
        }
        if matches!(scenario.as_str(), "kept helper" | "held probe") {
            drop((release, reader));
            let deadline = Instant::now() + Duration::from_secs(10);
            while HELPERS.unfinished() != 0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut joined = 0;
            HELPERS.join_finished(|outcome| {
                joined += 1;
                kept_threads::forget_payload(outcome);
            });
            if joined != stalls {
                std::process::exit(9)
            }
        }
        std::process::exit(i32::from(status))
    }

    #[test]
    fn each_kept_entry_gets_its_line_on_a_working_standard_error_and_a_failure_its_own() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("kestrike-bind-lines-{}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .expect("premise: a fresh directory of this case");
        let id = "tests::each_kept_entry_gets_its_line_on_a_working_standard_error_and_a_failure_its_own";
        let mut seen = Vec::new();
        for scenario in ["released", "failed"] {
            let path = dir.join(scenario);
            let sink = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            let (status, stdout) = child(id, scenario, sink);
            let lines = std::fs::read_to_string(&path).unwrap();
            seen.push((status.code(), stdout.contains("released\n"), lines));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let kept = KEPT_LINES;
        assert_eq!(
            seen,
            [
                (Some(0), true, kept.to_owned()),
                (
                    Some(1),
                    false,
                    format!("{kept}kestrike-bind: the release refused\n")
                ),
            ],
            "(the status, the verdict, standard error's lines)"
        );
    }

    #[test]
    fn a_kept_staging_entry_s_line_names_its_directory_and_the_runbook_step() {
        if let Some(dir) = std::env::var_os(REPORT_CHILD) {
            let binder = Binder {
                host: Host::system(),
                kernel: SysfsKernel,
                state_dir: PathBuf::from(&dir),
            };
            let (released, kept) = binder.release_kept(&[]);
            let result = released.map(|()| "released".to_owned());
            std::process::exit(i32::from(ended(
                result,
                located(&kept, Path::new(&dir)),
                one_pipe,
            )))
        }
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("kestrike-bind-kept-{}", std::process::id()));
        let state = dir.join("state");
        for made in [&dir, &state] {
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(made)
                .expect("premise: a fresh directory of this case");
        }
        std::fs::write(state.join("mappings.tmp"), b"format=4\ninstance=cut").unwrap();
        let path = dir.join("stderr");
        let sink = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let id = "tests::a_kept_staging_entry_s_line_names_its_directory_and_the_runbook_step";
        let (status, stdout) = child(id, state.to_str().unwrap(), sink);
        let lines = std::fs::read_to_string(&path).unwrap();
        let staged = std::fs::read(state.join("mappings.tmp"));
        std::fs::remove_dir_all(&dir).unwrap();
        let kept = format!(
            "kestrike-bind: owner lock: kept the staging entry \"mappings.tmp\" in {}: bytes its record's \
             proof refuses; see RB-bind-volume step 3\n",
            state.display()
        );
        assert_eq!(status.code(), Some(1), "{status}: {stdout}{lines}");
        assert_eq!(
            lines.lines().next().map(|line| format!("{line}\n")),
            Some(kept)
        );
        assert_eq!(staged.ok().as_deref(), Some(&b"format=4\ninstance=cut"[..]));
    }

    /// Writes to `/dev/full` fail with `ENOSPC`, so `ended` meets a failed standard-error write in the child.
    #[test]
    fn a_kept_line_that_standard_error_refuses_leaves_the_verdict_and_the_exit_status() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("premise: /dev/full opens");
        let id =
            "tests::a_kept_line_that_standard_error_refuses_leaves_the_verdict_and_the_exit_status";
        let (status, stdout) = child(id, "full", full);
        assert_eq!(status.code(), Some(0), "{status}: {stdout}");
        assert!(
            stdout.contains("released\n"),
            "the verdict line follows the refused kept lines: {stdout}"
        );
    }

    /// With `SIGXFSZ` at its default disposition and unblocked, a write to a regular file at the process's soft file
    /// size limit ends the process by the signal.
    #[test]
    fn a_kept_line_past_the_file_size_limit_leaves_the_verdict_and_the_exit_status() {
        const LIMIT: u64 = 4096;
        if std::env::var_os(REPORT_CHILD).is_some() {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            let signal = {
                // SAFETY: `sigemptyset` initializes the zeroed set before `sigaddset` reads it.
                let mut set = unsafe { std::mem::zeroed::<libc::sigset_t>() };
                // SAFETY: `set` is a writable signal set.
                unsafe {
                    libc::sigemptyset(&mut set);
                    libc::sigaddset(&mut set, libc::SIGXFSZ);
                }
                set
            };
            // SAFETY: `limit` is an initialized `rlimit` and `signal` an initialized set; each call changes the
            // calling process's or thread's own state.
            let ready = unsafe {
                let inherited = libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) == 0;
                limit.rlim_cur = LIMIT.min(limit.rlim_max);
                inherited
                    && libc::setrlimit(libc::RLIMIT_FSIZE, &limit) == 0
                    && libc::signal(libc::SIGXFSZ, libc::SIG_DFL) != libc::SIG_ERR
                    && libc::pthread_sigmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) == 0
            };
            assert!(
                ready,
                "premise: the child lowers its soft limit under the hard limit it inherited and leaves SIGXFSZ at \
                 its default"
            );
            released_in_the_child();
        }
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("kestrike-bind-limit-{}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .expect("premise: a fresh directory of this case");
        let path = dir.join("stderr");
        std::fs::write(&path, vec![b'x'; LIMIT as usize]).unwrap();
        let at_limit = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let id =
            "tests::a_kept_line_past_the_file_size_limit_leaves_the_verdict_and_the_exit_status";
        let (status, stdout) = child(id, "limit", at_limit);
        let length = std::fs::metadata(&path).unwrap().len();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(status.code(), Some(0), "{status}: {stdout}");
        assert!(stdout.contains("released\n"), "{stdout}");
        assert_eq!(length, LIMIT, "the file at its limit took no byte");
    }

    /// Keeping `reader` open and idle makes a blocking write to the full pipe wait for space.
    #[test]
    fn a_stalled_standard_error_leaves_the_verdict_and_the_exit_status_within_the_patience() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let (reader, sink) = full_pipe(true);
        let id = "tests::a_stalled_standard_error_leaves_the_verdict_and_the_exit_status_within_the_patience";
        let piped = std::process::Stdio::piped();
        let (status, elapsed, mut child) = child_onto(id, "stalled", piped, sink);
        drop(reader);
        let mut stdout = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut stdout).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {stdout}");
        assert!(stdout.contains("released\n"), "{stdout}");
        assert!(
            WAIT <= elapsed,
            "the child ran {elapsed:?}, under the one wait its stalled stream costs"
        );
    }

    #[test]
    fn a_stalled_standard_output_leaves_the_kept_lines_and_the_exit_status_within_the_patience() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let (reader, writer) = pipe();
        let id = "tests::a_stalled_standard_output_leaves_the_kept_lines_and_the_exit_status_within_the_patience";
        let null = std::process::Stdio::null();
        let (status, elapsed, _) = child_onto(id, "stalled output", null, writer);
        let mut lines = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut lines).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {lines}");
        assert_eq!(lines, KEPT_LINES);
        assert!(
            WAIT <= elapsed,
            "the child ran {elapsed:?}, under the one wait its stalled stream costs"
        );
    }

    #[test]
    fn a_helper_that_outlasts_the_patience_leaves_its_handle_in_the_list_for_a_later_join() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::a_helper_that_outlasts_the_patience_leaves_its_handle_in_the_list_for_a_later_join";
        let null = std::process::Stdio::null;
        let (status, _, _) = child_onto(id, "kept helper", null(), null());
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}");
    }

    #[test]
    fn one_stalled_pipe_for_both_streams_costs_one_wait_and_one_helper() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::one_stalled_pipe_for_both_streams_costs_one_wait_and_one_helper";
        let null = std::process::Stdio::null;
        let (status, _, _) = child_onto(id, "one stalled pipe", null(), null());
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}");
    }

    #[test]
    fn a_report_of_one_text_runs_no_probe_and_a_report_of_two_texts_runs_one() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::a_report_of_one_text_runs_no_probe_and_a_report_of_two_texts_runs_one";
        let seen = ["failed", "bare", "released"]
            .map(|scenario| child(id, scenario, std::process::Stdio::null()).0.code());
        assert_eq!(seen, [Some(1), Some(0), Some(0)], "{OBSERVED}");
    }

    fn one_file(id: &str, scenario: &str) -> (std::process::ExitStatus, String) {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let name = scenario.replace(' ', "-");
        let dir = base.join(format!("kestrike-bind-{name}-{}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .expect("premise: a fresh directory of this case");
        let path = dir.join("both");
        let both = std::fs::OpenOptions::new()
            .append(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let second = both.try_clone().unwrap();
        let (status, _, _) = child_onto(id, scenario, both, second);
        let seen = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        (status, seen)
    }

    #[test]
    fn one_file_for_both_streams_takes_the_kept_lines_ahead_of_the_verdict() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::one_file_for_both_streams_takes_the_kept_lines_ahead_of_the_verdict";
        let (status, seen) = one_file(id, "one file");
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {seen}");
        assert!(
            seen.ends_with(&format!("{KEPT_LINES}released\n")),
            "{seen:?}"
        );
    }

    #[test]
    fn a_probe_that_outlasts_the_patience_leaves_both_texts_once_in_the_lines_first_order() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::a_probe_that_outlasts_the_patience_leaves_both_texts_once_in_the_lines_first_order";
        let (status, seen) = one_file(id, "held probe");
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {seen}");
        assert!(
            seen.ends_with(&format!("{KEPT_LINES}released\n")),
            "{seen:?}"
        );
        assert_eq!(seen.matches("released\n").count(), 1, "{seen:?}");
    }

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "the case drains the pipe from a thread of its own, half a second of host time behind the child's start"
    )]
    fn one_full_pipe_that_refuses_a_waiting_write_takes_both_texts_once_it_drains() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let (reader, sink) = full_pipe(false);
        let (started, output) = pipe();
        let drained = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let begun = std::io::Read::read_to_end(&mut std::fs::File::from(started), &mut bytes);
            std::thread::sleep(std::time::Duration::from_millis(500));
            bytes.clear();
            let emptied = std::io::Read::read_to_end(&mut std::fs::File::from(reader), &mut bytes);
            begun.and(emptied).map(|_| bytes)
        });
        let id =
            "tests::one_full_pipe_that_refuses_a_waiting_write_takes_both_texts_once_it_drains";
        let (status, _, _) = child_onto(id, "one full pipe", output, sink);
        let bytes = drained.join().unwrap().unwrap();
        let seen = String::from_utf8(bytes).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}");
        assert!(
            seen.starts_with('x'),
            "premise: the pipe was full: {seen:?}"
        );
        assert_eq!(
            seen.trim_start_matches('x'),
            format!("released\n{KEPT_LINES}")
        );
    }

    #[test]
    fn one_pipe_for_both_streams_takes_the_verdict_ahead_of_the_kept_lines() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let (reader, writer) = pipe();
        let second = writer.try_clone().unwrap();
        let id = "tests::one_pipe_for_both_streams_takes_the_verdict_ahead_of_the_kept_lines";
        let (status, _, child) = child_onto(id, "one pipe", writer, second);
        drop(child);
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut seen).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {seen}");
        let kept = KEPT_LINES;
        let places = (seen.find("released\n"), seen.find(kept));
        assert!(
            matches!(places, (Some(verdict), Some(lines)) if verdict < lines),
            "(the verdict's place, the kept lines' place) = {places:?} in {seen:?}"
        );
    }

    const TERMINAL: &str = "tests::a_kept_line_onto_a_terminal_from_a_background_group_leaves_the_verdict_and_the_exit_status";

    #[derive(Debug, PartialEq, Eq)]
    enum Reaped {
        Ended,
        Lost,
        Wait,
        Killed(i32),
    }

    fn reaped(waited: libc::pid_t, writer: libc::pid_t, stopped: bool, overdue: bool) -> Reaped {
        match waited {
            failed if failed < 0 => Reaped::Lost,
            ended if ended == writer && !stopped => Reaped::Ended,
            held if held == writer => Reaped::Killed(3),
            _ if overdue => Reaped::Killed(5),
            _ => Reaped::Wait,
        }
    }

    #[test]
    fn the_terminal_case_s_supervisor_signals_its_writer_only_behind_a_wait_that_left_it_unreaped()
    {
        let writer = 7;
        let seen = [
            (-1, false, false),
            (-1, false, true),
            (writer, false, false),
            (writer, true, false),
            (0, false, false),
            (0, false, true),
        ]
        .map(|(waited, stopped, overdue)| reaped(waited, writer, stopped, overdue));
        assert_eq!(
            seen,
            [
                Reaped::Lost,
                Reaped::Lost,
                Reaped::Ended,
                Reaped::Killed(3),
                Reaped::Wait,
                Reaped::Killed(5),
            ],
            "a failed wait, a failed wait past the deadline, an exit, a stop, a running writer, and one past \
             the deadline"
        );
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the case bounds its waits for the writer and for the terminal's bytes with host time"
    )]
    fn released_from_a_background_group_of_a_terminal() -> ! {
        use std::os::fd::{FromRawFd as _, OwnedFd};
        use std::os::unix::process::CommandExt as _;
        use std::time::{Duration, Instant};
        let mut name = [0 as libc::c_char; 64];
        // SAFETY: `ptsname_r` requires `name` to be writable for the supplied length. On success, `name` contains a
        // NUL-terminated path. `modes` is a writable `termios`.
        let (master, terminal) = unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            let ready = libc::setsid() != -1
                && master >= 0
                && libc::grantpt(master) == 0
                && libc::unlockpt(master) == 0
                && libc::ptsname_r(master, name.as_mut_ptr(), name.len()) == 0
                && libc::fcntl(master, libc::F_SETFL, libc::O_NONBLOCK) == 0;
            assert!(ready, "premise: a session of its own and a pseudoterminal");
            let terminal = libc::open(name.as_ptr(), libc::O_RDWR);
            let mut modes = std::mem::zeroed::<libc::termios>();
            let stops = terminal >= 0 && libc::tcgetattr(terminal, &mut modes) == 0 && {
                modes.c_lflag |= libc::TOSTOP;
                libc::tcsetattr(terminal, libc::TCSANOW, &modes) == 0
            };
            assert!(
                stops && libc::tcgetpgrp(terminal) == libc::getpgrp(),
                "premise: the pseudoterminal is the session's controlling terminal and stops background writers"
            );
            (master, terminal)
        };
        // SAFETY: `posix_openpt` and `open` succeeded, so each is a descriptor this case now owns.
        let (master, terminal) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(terminal)) };
        let mut master = std::fs::File::from(master);
        let onto = terminal
            .try_clone()
            .expect("premise: a second descriptor of the terminal");
        let writer = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TERMINAL, "--test-threads=1", "--nocapture"])
            .env(REPORT_CHILD, "terminal writer")
            .process_group(0)
            .stdin(std::process::Stdio::null())
            .stderr(onto)
            .spawn()
            .expect("premise: the test executable starts");
        let writer = libc::pid_t::try_from(writer.id()).expect("premise: a process ID in range");
        let deadline = Instant::now() + Duration::from_secs(30);
        let state = loop {
            let mut state = 0;
            // SAFETY: `state` is a writable `c_int` that outlives the call.
            let waited =
                unsafe { libc::waitpid(writer, &mut state, libc::WUNTRACED | libc::WNOHANG) };
            let stopped = waited == writer && libc::WIFSTOPPED(state);
            let status = match reaped(waited, writer, stopped, Instant::now() >= deadline) {
                Reaped::Ended => break state,
                Reaped::Lost => std::process::exit(5),
                Reaped::Wait => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Reaped::Killed(status) => status,
            };
            // SAFETY: `writer` holds the spawned child's PID, and `state` is a writable `c_int` that outlives the
            // call.
            unsafe {
                libc::kill(writer, libc::SIGKILL);
                libc::waitpid(writer, &mut state, 0);
            }
            std::process::exit(status)
        };
        if !libc::WIFEXITED(state) {
            std::process::exit(5)
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        let shown = loop {
            let mut part = [0; 4096];
            if let Ok(taken) = std::io::Read::read(&mut master, &mut part) {
                seen.extend_from_slice(&part[..taken]);
            }
            if String::from_utf8_lossy(&seen).replace("\r\n", "\n") == KEPT_LINES {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        drop(terminal);
        if libc::WEXITSTATUS(state) == 0 && !shown {
            std::process::exit(10)
        }
        std::process::exit(libc::WEXITSTATUS(state))
    }

    fn released_with_the_terminal_s_stop_armed() -> ! {
        // SAFETY: `sigemptyset` initializes the signal set before `sigaddset` reads it.
        let armed = unsafe {
            let mut set = std::mem::zeroed::<libc::sigset_t>();
            libc::sigemptyset(&mut set) == 0
                && libc::sigaddset(&mut set, libc::SIGTTOU) == 0
                && libc::signal(libc::SIGTTOU, libc::SIG_DFL) != libc::SIG_ERR
                && libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) == 0
        };
        if !armed {
            std::process::exit(4)
        }
        released_in_the_child()
    }

    #[test]
    fn a_kept_line_onto_a_terminal_from_a_background_group_leaves_the_verdict_and_the_exit_status()
    {
        match std::env::var(REPORT_CHILD).as_deref() {
            Ok("terminal writer") => released_with_the_terminal_s_stop_armed(),
            Ok(_) => released_from_a_background_group_of_a_terminal(),
            Err(_) => {}
        }
        let (status, stdout) = child(TERMINAL, "terminal", std::process::Stdio::null());
        assert_eq!(
            status.code(),
            Some(0),
            "status 3 is a writer that SIGTTOU stopped, 4 one that could not arm the stop, 5 one that a signal \
             ended or that ran past its bound, 10 a terminal that shows other bytes than the kept lines; \
             {OBSERVED}: {status}: {stdout}"
        );
        assert!(stdout.contains("released\n"), "{stdout}");
    }
}
