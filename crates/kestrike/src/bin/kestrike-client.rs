//! One hosted client's dataplane as a unit of the service manager, and the
//! steps a host exercise runs against it. The first word names the step and
//! `--state <dir>` addresses the client:
//!
//! ```text
//! kestrike-client serve --state <dir> --mappings <bind dir>/mappings \
//!     --peer <owner IPv4>:<port> [--peer <second owner IPv4>:<port>] \
//!     --shard <number> <identity words> <size words>
//! kestrike-client fill|get|miss --state <dir> --seed <n> --limit-ms <n>
//! kestrike-client put --state <dir> --seed <n> --cycle <n> --place <n> --limit-ms <n>
//! kestrike-client concurrent-gets --state <dir> --seed <n> --threads <n> \
//!     --gets <n> --limit-ms <n>
//! kestrike-client status --state <dir>
//! kestrike-client check requests --state <dir> --seed <n> --cycle <n> \
//!     --threads <n> --gets <n> [--arm control|restart|takeover]
//! kestrike-client loaded-stop --state <dir> --seed <n> --gets <n> --limit-ms <n>
//! kestrike-client stop --state <dir> -- systemctl stop <unit>
//! kestrike-client check --state <dir>
//! kestrike-client start-fail --state <dir> --mappings <bind dir>/mappings \
//!     --peer <IPv4 with no recorded next hop>:<port> [--peer <IPv4>:<port>] \
//!     --shard <number> <identity words> <size words>
//! kestrike-client check --state <dir>
//! kestrike-client --version
//! kestrike-client format-set
//! ```
//!
//! `docs/client-host.md` gives a client host's unit, its size words, its hugepages and its stop timeout.
//!
//! `main` answers through `version::answer` and returns its status where `--version` or `-V` stands among
//! the words ahead of a `--`, or the first word is `version`. The words behind a `--` are the command a
//! `stop` runs.
//!
//! `format-set` addresses no client: it prints the format set this build
//! declares under the SHA-256 of the regular file at `/proc/self/exe`, which
//! on the kernel's own `/proc` is the file the kernel started, this program's
//! own executable where the program is started by its path, in the form
//! `kestrike-inspect format-set` prints its own
//! (`kestrike::failover::rollout::print::word`), and exits 0, or 2 with no
//! set where the executable could not be read and 2 where the set could not
//! be written. It takes no lock and reads no state directory, and a word
//! behind it is refused with exit 2, except `--version` and `-V`, which
//! answer the version.
//!
//! `<dir>`, the state directory, is an existing directory of this client's
//! own and, like the mappings file, an absolute path: a unit runs in
//! another working directory than the steps beside it. Neither path may
//! read an entry of a proc file system, as `/proc/self/cwd/<dir>` does:
//! such a path is absolute and names another directory to each process,
//! and every step refuses it, a start and a stop with exit 1 and a
//! `check` with `check:state`. A start removes and
//! replaces the entries `ready` and `end` there and their staging names
//! `ready.tmp` and `end.tmp`, removes the socket `requests` and binds it
//! anew once it serves, and keeps the lock file `bind.lock`; keep no
//! other file under those names. A start refuses an entry `requests` that
//! is no socket, with exit 1, and leaves it and the records as they
//! stand. While it binds its socket a served start makes and removes the
//! directory `requests.new` there. A start removes what an earlier start
//! left of that directory, one that holds nothing or its socket alone, and
//! refuses any other entry `requests.new`, with exit 1, as it stands. A start
//! reads the `end` record under its locks, ahead of its removal of the two
//! records and of their staging names, and refuses, with exit 1 and one
//! line that names the record's `run` and the stage, a state directory
//! whose whole `end` record names the stage a release held at: that record
//! is the word of an unresolved stop, no start that reads it as whole
//! removes it, and a start begins there only once a person has removed
//! it. The refused start leaves `end`, `ready`, `end.tmp` and `ready.tmp`
//! as they stand. A start whose read of the entry `end` fails for another
//! cause than the entry's absence, as it does over a symbolic link under
//! that name, cannot tell whether that record names a held release: it
//! is refused the same way, with exit 1 and one line that holds the
//! read's error, leaves the same four entries as they stand, and a start
//! begins there once the record reads or is gone.
//! A `ready` record alone, an `end` record that reads as
//! none and a whole staged `end.tmp` are no cause of either refusal,
//! whatever they name: a start goes on to its removal over them where no
//! mark of the boot refuses it, which the kill that leaves a `ready`
//! record alone behind a served start leaves as well, and an
//! entry `end` that is a directory still ends it. The lock file of `<dir>`, and of
//! `<bind dir>`, is its directory's owner's, with mode 0600. A step opens
//! the lock file and makes none: where none stands, only a step that runs
//! as the directory's owner makes it, and any other is refused with
//! nothing made. A step refuses a lock file another user owns, one that
//! is a second name of another file or stands on another mount than its
//! directory, and a directory whose owner reads as the kernel's overflow
//! user ID; it sets a lock file that stands at another mode, as an earlier
//! build left it, to 0600 ahead of its attempt at the lock, and refuses
//! one that still reads a wider mode with the lock in hand. That change
//! of mode keeps out later opens only: a process of another user that
//! opened the file while it stood at the wider mode keeps its descriptor
//! and can still take the lock through it, which refuses a start and
//! makes `check` answer `check:running` with no start up. The runbook of
//! the bind (`docs/runbooks/failover/RB-bind-volume.md`) has the read
//! that shows no other process has the lock file open. `<bind dir>` is the directory
//! `kestrike-bind` wrote for the client's ENI, and the mappings file is its
//! `mappings` entry: a client's inventory, which records that ENI and no
//! storage controller. A start refuses mappings that record a controller,
//! as the inventory of an owner's bind does, and mappings that record no
//! ENI, with exit 1 and ahead of its first count. A start whose recorded
//! interface does not stand on `vfio-pci` or shows another device than an
//! ENA by its PCI id, or whose function's `config`
//! does not open, is refused ahead of its environment, as mappings that
//! are not this boot's are. Only root and the process's user may own or be able to
//! write `<dir>`, `<bind dir>` and every directory above them: each step
//! refuses a directory another user could change, and a start refuses a
//! mappings file that another user owns or can write. An owner that reads
//! as the kernel's overflow user ID (`/proc/sys/kernel/overflowuid`), the
//! ID every user unmapped in the process's user namespace shows, counts as
//! another user for a directory, a record and the mappings file alike,
//! and a step that names a directory and cannot read that ID is refused;
//! `format-set` names none and reads no such ID. A start holds the lock of
//! `<bind dir>` and the lock of `<dir>`, so a second start that names
//! either leaves the records of a unit that is up as they are. A start that
//! finds the lock of `<dir>` in another holder's hands waits for it up to
//! two seconds, since a `check` beside it holds that lock for one read; it
//! takes the lock where the holder lets go in that time and is refused,
//! with exit 1, where the holder keeps it. The lock of a `<bind dir>` that
//! is another directory than `<dir>` is not waited for: no `check` and no
//! `stop` takes it, and a start that finds it held is refused at once.
//!
//! A start reads the mark of the boot in `<bind dir>`, its entry
//! `cell-unstopped`, under both locks, behind its read of the `end`
//! record and ahead of its removal of the records. The mark
//! holds the ID of a boot in which a start over that directory kept
//! memory its network device may still reach: a start that parked, was
//! killed, unwound or ended with its release held. A start in that boot
//! is refused with exit 1 and a line that names the reboot, whatever
//! `<dir>` it names: it removes no record, reads no count and calls no
//! stage. No word lifts the mark: the host is rebooted. A mark that holds
//! no boot's ID refuses the same way, and so does any mark on a host
//! whose boot ID does not read. An entry that a removal of the mark left
//! at `cell-unstopped.<pid>.aside` is judged as the mark is: it refuses
//! the same way unless it holds another boot's ID, and a start leaves
//! such an entry where it stands. A start whose listing of `<bind dir>`
//! for such an entry fails in this read is refused with exit 1 as well,
//! by a line that names no reboot, and removes no record, and so is one
//! that finds, at the mark's name or at such a name, an entry that is no
//! regular file, does not read or is not held by the mount of
//! `<bind dir>` (it stands on another mount, as a file mounted over the
//! name does, the kernel gives no mount ID for it, or its mount does not
//! read); where the listing or the read of such an entry fails as the
//! start reads the mark again ahead of its lay, the start is refused
//! behind that removal and its first count. A start
//! removes the mark of another boot,
//! lays its own ahead of its arena's stage, on every host, whatever
//! `--no-iommu` reads, and lifts it only behind a release that ran to its
//! end with its network function out of reach. A start that cannot lay
//! its mark, or cannot lift it, exits 1. Where the lift failed, the `end`
//! record holds no word of the mark, so `stop` and `check` answer from
//! that record as they do behind a lifted mark, and the start's own line
//! names the reboot. Keep no other file in
//! `<bind dir>` under that name or under a name that opens with it.
//!
//! `--shard <number>`, required, is the shard number the client's one slot
//! declares: the shard of each owner a `--peer` names, the shard's owner or,
//! where `--peer` is given twice, that owner and its standby. The hosted configuration's
//! checks refuse zero, as the paragraph below has it. The program lends its
//! clients' driver the port's transport, so the request driver holds each
//! activating READY of each such owner to the number: an owner whose READY names
//! another shard is offered no request, and where no other owner of the
//! slot serves, a request word's requests then
//! end `OwnerUnavailable` and fail their step at its limit.
//!
//! The identity words, each required, say whom the client speaks as and to:
//!
//! ```text
//! --principal <n>                 the principal the client authenticates as
//! --endpoint <n>                  the owner endpoint's identifier
//!                                 of the owner at a `--peer`: once for each
//!                                 `--peer`, twice at the most, each for the
//!                                 `--peer` of the same place, the first for
//!                                 the first, whatever words stand between; a
//!                                 third is refused with the usage, at 2
//! --key-file <file>               an absolute path to a file closed to its group
//!                                 and to others, as mode 0600 is, in a
//!                                 directory only root and this user can write,
//!                                 that holds the one line
//!                                 <principal>=<64 hexadecimal digits>
//! --slots <n>                     the client's request-slot cap, at or under the
//!                                 owner's share for one peer
//! --idle-sleep-us <n>             the polling thread's idle sleep, in
//!                                 microseconds; zero is the product's value
//! ```
//!
//! The key file is read by the owner's own loader of principal keys, with
//! the principal as its one peer: a file that holds a second line, another
//! principal's line or a malformed key, and one its group or others can
//! read, is refused ahead of both locks, with exit 1, a reason that names a
//! principal, a line or the rule of the file that refused it, and never a
//! digit of a key, and no record changed. The loader takes a file closed to
//! its group and to others, as one of mode 0600 is.
//! The key's epoch is no word: it is the loader's, `kestrike::host::keys::EPOCH`.
//!
//! The size words, each required, give every field of the dataplane's
//! configuration and the limit of what the start charges. A start is a
//! hosted client's start, so its words meet the hosted configuration's
//! checks, ahead of every stage: one `--peer` for each `--endpoint`, so one
//! of each or two of each, a `--shard` above zero, and
//! a `read-response` pool
//! of at least one buffer for each `--peer`, of 8,192 bytes or more, beside the two packet
//! pools. Words those checks refuse end the start at 1 with an `end`
//! record whose `failed` reads `unstarted`, with one exception: where the
//! words give the arena no valid configuration, `failed` reads `Arena`,
//! the arena's stage, though no stage ran. A `--recovery-ms` or a
//! `--teardown-ms` of zero ends earlier: the program refuses it where it
//! reads the word, by the rule the hosted configuration holds its
//! deadlines to, and the start exits 2 with the usage line before any
//! effect, as for any value a word does not take. The start's table holds eight
//! requests, or `--slots` of them where that is more, of 48 bytes of
//! metadata and 262,144 of body each, which its
//! budget is charged first; its client's batch is `--batch`, held under
//! `--reserve` and under 64; the client at each `--peer` sets its fetch box count to `min(32 × slots, UINT32_MAX)`,
//! and the receive pool's buffers beyond the reserve must hold the boxes of every `--peer` together.
//!
//! ```text
//! --pool <kind>:<count>x<bytes>   once for each pool of the arena: packet-receive,
//!                                 packet-header, read-response, receive-write,
//!                                 maintenance, reservation
//! --page 2M|1G                    the arena's hugepage size
//! --node <n>                      the NUMA node the arena binds to
//! --reserve <buffers>             receive buffers kept from data use
//! --descriptors <count>           descriptors of the payload pool
//! --batch <datagrams>             datagrams one transport call carries at most,
//!                                 up to 65535
//! --port <UDP port>               this host's base UDP port
//! --hugepage-dir <dir>            the hugepage mount of the environment
//! --engine-bytes <bytes>          the bytes the start may charge: first the
//!                                 entries of the start's table, each its buffer,
//!                                 its record and its waiter; then the arena's
//!                                 page-rounded hugepage backing and its pool
//!                                 records, then the heap state the transport
//!                                 retains, then the program's own client, whose
//!                                 charge grows with the count of read-response
//!                                 buffers; the configuration's checks hold the
//!                                 whole against it ahead of every stage, so a
//!                                 budget short of any part is a word those
//!                                 checks refuse, with the bytes needed and the
//!                                 first part past it
//! --recovery-ms <n>               the deadline of an in-place recovery of the port,
//!                                 1000 to 86400000
//! --teardown-ms <n>               the deadline of the release's watched steps,
//!                                 1000 to 86400000
//! --no-iommu allowed|refused      whether this host may run without an IOMMU
//! ```
//!
//! A number is decimal digits with no sign and no leading zero, and `0` for zero. A value outside a
//! word's range or spelling is refused with the usage, at 2, ahead of every lock and record.
//!
//! The receive ring's bound is the count of the `packet-receive` pool.
//!
//! `serve` is a client host's lifecycle and its service: the bring-up, the
//! `ready` record, the requests, the stop and the return of the host's
//! pages. It is a start of the hosted client the library's `start` gives a
//! service, with the words' clients in the place of a service's, one for
//! each `--peer` in one slot that lists them in the words' order: its driver
//! is lent the port's transport and attempts a session with each owner a
//! `--peer` names by itself, at the start and again inside the session
//! policy's backoff while that owner does not answer. The start waits for
//! no session, and behind its `READY` line it answers the request
//! words below, one at a time, until its stop. Where its two `--peer`
//! words name a shard's owner and the standby, in either order, a request
//! is offered to the first one first and goes to the one
//! that holds the shard's route. An owner's READY binds that route only
//! where it answers the opening that is pending and the route admits its
//! tenure, as it admits the higher tenure of a takeover, so the service can
//! follow a takeover with no new start; a session that reads up at a tenure
//! the route no longer admits is opened anew behind the leaving of the owner
//! that served or behind a request. A get in flight at the former owner that
//! the route's move decides ends `Failed`, and a put `Unknown` where a frame
//! of it was handed to a send call and `NotStarted` where none was; a
//! request whose deadline comes first ends `Expired`. None is sent to the
//! other owner, and an object that owner does not hold reads `Missing`; the
//! word `put` submits the same object again as a new write, as its entry
//! below states, which goes to the owner that then holds the route.
//!
//! `serve` takes the locks, reads the state directory's `end` record and is
//! refused where it names a held release or its read fails, removes the `end` and `ready`
//! records, reads
//! the free hugepages of each page size, brings the dataplane up on the
//! polling thread of its client's runtime, reads
//! them again, publishes the `ready` record with each stage's time, prints
//! its `READY` line and, where the variable `NOTIFY_SOCKET` names the
//! service manager's socket, sends `READY=1` there. It then answers its
//! request words until SIGTERM, a SIGINT or a SIGHUP that it was not started
//! with ignored, or the word `loaded-stop`, or until its listener fails, stops its runtime, whose polling thread releases the dataplane in order, reads the free hugepages a
//! third time, publishes the `end` record and prints its `END` line. It
//! exits 0 only where it reported ready, its service did not fail, the release ran to its end, the
//! count behind the arena's stage is the first count less the arena's
//! backing pages, the
//! third count is at or above the level and the second count is lower than the level. A notify socket
//! that is no absolute path and no `@` name, or that takes no datagram
//! within two seconds, leaves ready unreported: the start releases and
//! exits 1. So does a socket of the request words that cannot be bound,
//! as where an entry stands at its name or the staging directory cannot
//! be made.
//!
//! A reader of the unit's output that takes none of it does not hold the
//! start. The `READY` line and its flush wait at most two seconds on
//! standard output; a line that did not go out whole in that time leaves
//! ready unreported as well: the start sends no `READY=1`, waits for no
//! stop, releases, publishes an `end` record with `ready=false` and exits
//! with status 1. The `ready` record, published ahead of the line, is no
//! proof that
//! the line went out. The two waits add: between the `ready` record's
//! publication and the wait for the stop, or the release, lie at most two
//! seconds for the line and then at most two for the notify, four seconds
//! in all. Between its first stage and the `end` record's publication a
//! start writes no line on the error stream, a start asked to contain
//! apart, which writes the native log named below ahead of its park. Behind that publication it
//! writes its reasons on the error stream and then its `END` line and
//! waits at most two seconds for the two streams to take them: a reader
//! that takes none holds the process, and the locks it keeps to its exit,
//! no longer than that on the program's own lines. The wait's end does
//! not cancel the thread that writes a line: a line a stream did not take
//! in that time can still go out, whole or in part, where its reader takes
//! it before the process exits, and it changes neither the
//! `end` record nor the exit status. A start whose `READY` line was still
//! waiting at its bound writes no `END` line, and that `READY` line can
//! still go out where its reader takes it before the process exits: the
//! `end` record's `ready=false` is the start's verdict. The native log of
//! the environment's initialization, which holds each device driver's
//! probe report, is among the lines held back: the start keeps it while
//! the dataplane is up and writes it on the error stream behind the `end`
//! record, ahead of its reasons and inside the same two seconds. A start
//! asked to contain, which publishes no `end` record, writes it ahead of
//! its park, inside two seconds of its own. A start that is killed ahead
//! of either write writes none of it, and one killed inside a write
//! leaves the lines the stream had taken by then; a start that parks
//! behind its attempt at its `end` record writes none of it. These bounds cover the
//! program's own lines, not what the native libraries write to the same
//! streams themselves while the dataplane comes up and while it is released, and
//! they do not bound the stop as a
//! whole, which the last part of this text sizes.
//!
//! The level equals the first count minus the environment's share.
//! A start reads the free hugepages once after its arena is mapped and once after the storage environment starts; the drop between those two reads is the environment's share: the most the environment can keep to the process's exit, and no measurement of the pages that stay, so the rule cannot tell a page the environment keeps from another stage's page within that share.
//! The environment retains its pages until process exit, so the third count is measured while those pages are still allocated.
//! For each page size, the first count bounds the arena count and the third count, and the arena count bounds the environment count and the second count, which is read with the arena still mapped; a count above its bound is a failed read and ends the start at 1.
//! The arena lays out nonempty pools in one fixed order of their kinds, `read-response`, `receive-write`, `maintenance`, `packet-receive`, `packet-header` and `reservation`, whatever the order of the `--pool` words, aligning each start to its pool's buffer length. The backing page count is the arena's end offset, including alignment padding, divided by the `--page` size and rounded up.
//! The arena's stage maps and populates exactly those, so for the `--page` size the first count less the arena count equals the backing pages, and for every other page size the arena count equals the first count. This is an equality on the net change between those two reads and no bound: a start whose free count of the `--page` size fell between them by another number than the backing pages, or whose free count of another size changed between them, ends at 1 and says so. An arena's stage that took no page of that size, another number of them or a page of another size gives such a difference, and so does a page of the arena that comes from the pool's surplus, which leaves the free count where it was. Another process that takes or returns a page of that size across the arena's stage gives such a difference only where its takes and returns leave a net change: changes that cancel out between the two reads pass unseen. Exclusive use of the pool across the start is the operator's prerequisite, which the end of this text states.
//! One count is read between the receive view's drop and the arena's release, with every release step run but the arena's unmap: the `end` record holds it as `view`, or as `noview` for a start that made no view. It shows which of the returned pages came back ahead of the unmap and which from it on, so a deficit that `check` reports behind the exit can be told to the arena's unmap, or to the stages ahead of it together. It is one observation and no bound: no exit status, no `stop` and no `check` reads it, and within the environment's share the rule still cannot tell a page the environment keeps from another stage's.
//!
//! `stop` runs the words behind `--` as the service manager's stop of the
//! unit, whatever the records read, so a unit that is still coming up gets
//! its stop. It exits 0 only where the words ended at 0, a whole `ready`
//! record stood ahead of them and no `end` record did, and the `end`
//! record they left reads a `serve` that ended as above, of the `run` that
//! `ready` record named. A `ready` record is whole where it holds the
//! word `serve`, a `run`, `first`, `second` and `start_us` and ends with
//! `us.Burst`, the time of the last stage, and that pair's line feed: one
//! cut behind its `run`, at the end of a pair ahead of its last or inside
//! a pair, and another record under its name, bind no start. A stop that finds no whole `ready` record ahead
//! of its words, as for a unit that is still coming up, runs them and
//! exits 1: the `end` record they leave is bound to no start. The words
//! run ahead of every line the step writes on the error stream. The state
//! directory keeps one `end` record: a start that begins there between the
//! words' return and the step's read of it removes it, and the stop of a
//! start that met its rule then exits 1.
//! `stop` requires the end record to name `serve` and match the ready record's run and first two counts.
//!
//! `start-fail` is a start one of whose peers has no recorded next hop, and its second count is read where the release begins.
//! It takes the words of a `serve`, reads the same key file and builds the same clients, and fails ahead of the transport's first use: it opens no session, sends no datagram and binds no socket.
//! `start-fail` exits with status 0 only if startup fails at the stations stage, release completes, the count behind the arena's stage is the first count less the arena's backing pages, the second count is below the level, and the third count is at or above the level.
//! Its status of 0 holds its pages to the level alone: the environment's
//! share comes back when the process exits, which a `check` behind that
//! exit shows and no other step does.
//!
//! `check` takes the state directory's lock, which a start keeps until its
//! process exits, reads the `end` record and then the host's free
//! hugepages, gives the lock back and
//! prints one line, `RESULT {"ok": <bool>, "open": null, "reason_code": <text or
//! null>, "format_version": null, "first_hit_ms": null, "refill_s": null}`.
//! A monitor that takes none of that line holds no lock and no start.
//! It tries the lock once and answers at once: a start beside it waits for
//! the lock, `check` does not. A monitor runs one `check` at a time for
//! one state directory, since a second `check` that runs at the same
//! moment finds the lock held and answers `check:running` with no start up.
//! `ok` is true only where the state directory was admitted and its lock
//! was free, it read both,
//! the host's count equals the recorded first count, the record reads a
//! release that ran to its end, and the start it records met its own rule
//! with the host's count in the third's place. The host's count stands in
//! the third's place because the environment gives its own hugepages back
//! when the process exits, behind the third count the start read. A start
//! whose third count fell short by no more than the share passes its own
//! status already; `check` can read `ok` true for a start whose own
//! status, record and `stop` read otherwise only where its third count
//! inside the process was below the level, above the first or unread. A `check` behind a `start-fail` holds the
//! host to that start's first count in the same way, so the pages a failed
//! start's environment kept to its exit are counted back there and by no
//! other step. `reason_code` names the first that fails:
//! `check:state` (the state directory is refused), `check:running`
//! (another holder has the state directory's lock: a running start that
//! names the directory, another `check`, a `kestrike-bind` bind or
//! release of a state directory that `kestrike-bind` wrote, or another
//! program that locks the directory), `check:count` (the
//! host's count is unreadable), `check:record` (no whole `end` record),
//! `check:first` (the record holds no first count), `check:unequal` (the
//! host's count differs from the first), `check:release` (the release
//! held), `check:start` (the start did not meet its own rule, the arena's
//! backing pages among its facts). It exits 0
//! once the line went out whole on standard output, and 1, with the reason
//! on the error stream, where standard output refuses the line, as a
//! descriptor open for reading alone does. Behind the `RESULT` line the
//! step waits at most two seconds in all for the error stream to take its
//! lines: a line that stream did not take in that time can still go out
//! before the process exits, and the step's status is the `RESULT` line's
//! alone.
//!
//! A request word is a short process: it sends one line, its step and its
//! own words, over the Unix stream socket `requests` of the state
//! directory, which a served start binds ahead of its `READY` line at mode
//! 0600, prints the one line that comes back and exits by it: 0 for a reply
//! whose first word is `ok`, whole, 1 for one that reads `failed`, whose
//! first pair is `code=check:<fact>`, or any other, and 1, with the reason
//! on the error stream, where
//! no service listens, the entry `requests` is none a served start binds,
//! no whole reply came within the step's limit and
//! one minute, or standard output refuses the line. A word reads the entry
//! through the state directory as it holds it, follows no link there, and
//! connects only to a socket that root or this user owns and that neither
//! its group nor others can write. A word's whole exchange has one bound,
//! the step's limit and one minute, and `check requests` one of two
//! seconds: the connect, the request's line and the reply each take what
//! is left of it, so a service that accepts no connection, takes no line
//! or sends no whole reply ends the word inside that bound, however the
//! bytes arrive. The service gives a
//! connection two seconds from its accept for its whole line, and takes a
//! stop that came meanwhile ahead of that line's step. It runs each
//! step but `status` through its runtime's public
//! handle, one request word at a time, and decides nothing of a request:
//! it submits again only a request the table refused for want of a free
//! entry or one that ended with nothing sent, until the step's limit.
//! The word `put` is beside that a caller that puts again, by its own
//! decision and as a new write, which its entry below states.
//! A step whose asker has closed its end, as a word that ended for want of
//! its reply, is not run. A reply holds at most 4,096 bytes with its line
//! feed; one that would pass them is answered `failed code=check:frame`,
//! which a status reaches near the 34th put of a start whose `get` read
//! each of them, with the owners of its last two puts stated beside its
//! facts. Once the puts a start
//! keeps fill such a frame by
//! themselves, a further `put` is refused with that same line ahead of
//! its submit, so what a start keeps of its puts has that bound.
//! An accept that a signal cut, or whose connection was lost ahead of it,
//! is tried again. A listener that fails otherwise ends the service at
//! that error, though such an error might have passed, and with it the
//! start: it stops as by its stop. Where that stop is proven and the
//! `end` record is published, the start ends at 1 with a record that
//! keeps `ready=true` and whose `failed` reads `Service`; where the
//! port's stop stays unproven it parks, as behind any stop; and where
//! the record's publication fails it ends at 1 with no record.
//! `--seed` gives every key and every byte, through the content generator
//! of `kestrike::soak`: object `n` of the fill set is the generator's
//! number `n`, from 1, at the seed's generation; the object of a `put` is
//! number 100 plus `--place` at the seed plus `--cycle`; and the key no
//! step puts is number 255. The first 32 bytes are the key and the bytes
//! behind them the object, 48 of metadata and then the body. `--limit-ms`
//! is the deadline of each request of the step, from the step's start.
//!
//! - `fill` puts the fill set, bodies of 8,192, 15,743, 200,000 and 241,011
//!   bytes, and passes where each put ended `Published`.
//! - `put` publishes one further object, of 30,000 bytes of body, and
//!   passes where it ended `Published`. It is a caller that puts again:
//!   behind an attempt that ended otherwise than `Published`, `Stopped` or
//!   `Contained`, a failed put of any status and a put that may have
//!   published among them, it rests 5 ms and submits the same key, version
//!   and bytes as a new write, while that leaves time ahead of the step's
//!   deadline. It ends at the first `Published` or at that limit, with the
//!   last attempt's ending as its answer, and its reply states the count
//!   of its attempts as `attempts` and, for a put that did not publish,
//!   the owner's status of its latest attempt that ended `Failed` as
//!   `refused`, whatever the last attempt's ending: an attempt the limit
//!   cut says nothing of the owner.
//!   NOT KEPT for the end of a put of which an attempt was
//!   started behind its first `Published` one: that attempt's
//!   session was not read and time was left for the rest
//!   and a further attempt, so the word put again, shown by the case
//!   `a_put_that_published_unread_and_was_then_left_unanswered_replies_with_its_published_attempt`
//!   of `crates/kestrike/src/native/hosted/words_tests.rs`. NOT KEPT
//!   for the end at a submit that the table refused for another cause
//!   than want of a free entry: no wait follows such a refusal and
//!   the word ends at once, at neither the first `Published` nor the
//!   limit, and no case holds that end. NOT KEPT for the answer of
//!   a put of which some attempt ended `Published` and the final one
//!   did not: the answer is the ending of the latest attempt that ended
//!   `Published`, so the reply of a service that is not contained reads
//!   `ok`, shown by the first case. NOT KEPT for the count of attempts in
//!   two replies: that of a service that reads contained behind the step,
//!   `failed code=check:contained` with no other pair, shown by the case
//!   `every_step_of_a_contained_runtime_replies_the_one_contained_error`
//!   of that file, and that of a put behind kept puts that fill a
//!   frame, `failed code=check:frame` with no submit, shown by the case
//!   `a_put_behind_a_history_that_fills_the_frame_is_refused_ahead_of_its_submit`
//!   of that file. Kept for the end of every other put: of one whose
//!   first `Published` attempt had its session read, shown by the case
//!   `a_put_whose_attempt_began_with_no_session_states_the_session_it_published_under`
//!   of that file; of one whose first `Published`
//!   attempt left no time for the rest and a further
//!   attempt, which ends at the limit, shown by the case
//!   `a_put_whose_owner_was_replaced_ahead_of_the_second_read_of_its_row_states_no_session`
//!   of that file; and of one of which an attempt ended
//!   `Stopped` or `Contained`, behind which the older sentence
//!   submits nothing, by the ending alone, shown by the case
//!   `the_put_word_submits_again_behind_each_ending_but_published_stopped_and_contained`
//!   of that file. Kept for the answer of a put whose final attempt
//!   ended `Published`, as the two cases of the kept end show,
//!   and of a put of which no attempt did, whose answer is its last
//!   attempt's ending beside the status of its latest refusal: the cases
//!   `a_put_the_owner_refuses_is_put_again_and_its_reply_names_the_last_status`
//!   and
//!   `a_put_refused_and_then_left_unanswered_names_the_status_of_its_latest_refusal`
//!   of that file hold that such a reply reads `failed` with two attempts
//!   or more and the status of the latest refusal, the second that its put
//!   fact is no `Failed`, and no case holds that the fact names the last
//!   attempt's ending. Kept for the count of attempts in the reply of a
//!   put that made an attempt and whose service does not read contained
//!   behind it. It ends at
//!   the first attempt that ends `Published` with the
//!   same session read ahead of its submit and behind its completion, as
//!   stated below; at an attempt that ends `Stopped` or `Contained`; at a
//!   submit the table refuses for another cause than want of a free
//!   entry; or at that limit. Its answer is the ending of its last attempt
//!   that ended `Published`, or of its last attempt where none did: the
//!   put fact and its `us` are of that attempt, which need not be the
//!   last. An attempt is one turn of the word at
//!   its put, to one ending: a submit the table refused
//!   for want of a free entry, and a request that ended with nothing sent,
//!   are offered again after 1 ms inside the attempt and counted with it,
//!   an attempt that drew such refusals alone among them,
//!   and the word rests 5 ms between two attempts, whatever the first of
//!   them ended as. Where the client still
//!   holds the session of an owner that is gone, the first attempt behind
//!   the change goes out on that session and ends undecided, and a later
//!   one is served once the client holds a session of the owner that
//!   serves. Where an earlier attempt had published and the client did not
//!   read it so, the owner can publish the later attempt as well, a second
//!   write of the same object, since the key, the version and the bytes
//!   are the word's own; it can also refuse it, as while the earlier
//!   attempt stands open at it.
//!   For a put it published the service reads the put's deciding
//!   endpoint and that endpoint's session, for `status`: the session is
//!   read ahead of the submit of the request that published and behind its
//!   completion, so an attempt that was offered again reads it ahead of
//!   its last submit. The service states the session only
//!   where both reads hold the same one: a session that came between the
//!   two is one that need not have published the put. Behind an attempt
//!   that ended `Published` and whose two reads differ, `put` rests 5 ms
//!   and puts the same object again, as behind an attempt that did not
//!   publish, until one attempt holds one session at both reads, and the
//!   service states that attempt's owner. A further attempt is a new
//!   write. Where it publishes, it costs the rest and one more put of the
//!   object. It need not publish: an owner can refuse it, as one whose
//!   index shard's fill serials are spent does, and `put` then puts again
//!   until the step's limit and answers with the attempt that published.
//!   More than one further attempt can publish, and the session that both
//!   reads hold in the end need not be another owner's. Where the word
//!   ends ahead of an attempt that publishes with one session at both
//!   reads, the service keeps the put with its endpoint and no session:
//!   at a stop, a containment, a submit the table refuses for another
//!   cause than want of a free entry, and at the step's limit, which asks
//!   a limit that ends within the rest behind the second read or ahead of
//!   the first later attempt that publishes so.
//! - `get` reads the fill set and each object a `put` of this start
//!   published, writes nothing, and passes where each get ended `Complete`
//!   with the object's exact bytes. It starts no read at or behind the
//!   step's deadline, and a walk the deadline cut fails the step. Once
//!   the start saw an owner change, a put published by another endpoint,
//!   under another owner boot nonce or under another tenure than the put
//!   before it, a get of an object put ahead of that change, the fill set
//!   among them, passes as `Missing` as well: a cold owner holds nothing
//!   an earlier tenure held. Each object put from the change on must read
//!   exact at each place of the walk it stands at, a place of before the
//!   change among them, and every other ending, and other bytes, fail the
//!   step.
//! - `miss` reads the key no step puts and passes only where its get ended
//!   `Missing`, which the owner decided: an expiry, a refusal and a failure
//!   are no miss.
//! - `concurrent-gets` makes `--gets` gets of the fill set from `--threads`
//!   threads, each with a clone of the handle, and passes where every get
//!   returned its object's exact bytes. A get the owner refused under
//!   pressure fails the step and stands in its reply; the step submits it
//!   no second time. `--gets` is no fewer than `--threads`, so each thread
//!   makes a get, and a thread makes no get at or behind the step's
//!   deadline: a step cut there fails. So does a step for one of whose
//!   threads the system has no thread: that worker makes no get, the
//!   others are waited for, and the service answers on.
//! - `status` prints the facts of the steps so far: `fill`, `put`, `get`,
//!   `miss` and `concurrent`, each as its last step left it, a start's puts
//!   in one fact and the miss with the name of the key it read. Beside
//!   them it prints `session`, the owners of the last two puts the start
//!   published, the later one last, each as
//!   `<object>:<endpoint>:<nonce>:<generation>.<epoch>`: the put's
//!   deciding endpoint, and the owner boot nonce, 32 hexadecimal digits,
//!   and the tenure of that endpoint's session, where the session is read
//!   ahead of the submit of the request that published and behind its
//!   completion, with `-` for a value that was not read,
//!   as a session is where the two reads differ; and `first_hit_us`, the
//!   microseconds from the service's taking of a `put` word that met an
//!   owner change to the end of the first `Complete` get of the `get` step
//!   behind it, which the next `put` clears. It makes no
//!   request of the handle.
//! - `loaded-stop` stops the start with requests in flight. It publishes
//!   the fill set's third object and waits for it, submits a put of the
//!   fourth and then `--gets` gets of the third, keeps their tickets, and,
//!   once the engine counted each get's first send, or at `--limit-ms` at
//!   the latest, has the start stop its
//!   runtime by the one stop a SIGTERM takes. A `loaded-stop` the reader
//!   admits always stops the start, also where the first put or a submit
//!   failed; the reply then grades the load. The put and the gets share the
//!   session's slot cap, the smaller of `--slots` and the cap the owner
//!   advertises: a request above it waits unadmitted, and a load that
//!   passes it fails its reply. The owner's share for one peer is a limit
//!   of the owner's own: a request above it is admitted here and refused
//!   there under pressure. Where that refusal reaches the request ahead of
//!   the stop, the reply fails; where the stop comes first, the request
//!   reads `Stopped` with its admission and the reply does not tell it
//!   from a request under the share, so an order keeps the load at or
//!   under the owner's share. Its reply goes out behind the
//!   release and the attempt at the `end` record, ahead of the start's
//!   exit: `prepared`, how the first put ended;
//!   `put` and `gets`, each outcome with `admitted` or `unadmitted`; and
//!   `first`, `second` and `third`, the start's three counts. It reads `ok`
//!   only where the first put was published, the load's put ended `Stopped`
//!   with its admission published, and not `NotStarted` or `Published`,
//!   each get ended `Stopped` with its
//!   admission published, the engine counted each get's first send ahead
//!   of the stop, the second count is lower than the first, the
//!   third stands between the first less the `end` record's own share and
//!   the first at each of the first count's page sizes,
//!   and the `end` record stands with its verdict of `ok` and the start's
//!   mark of the boot was lifted; the code names
//!   the first that fails,
//!   `prepared`, `put`, `get`, `sent`, `held`, `freed` or `end`. The
//!   environment keeps up to its share of pages to the process's exit, so
//!   a third count inside that band does not say that
//!   every page is free: that is the count behind the exit alone, which
//!   `check` holds to the first. A share the record does not hold as a
//!   count of the first's page sizes fails `freed`, and none is read as a
//!   share of no page. A stop
//!   that came at `--limit-ms` with a get's first frame not yet taken by
//!   the transport fails with `check:sent`, though that get reads
//!   `Stopped` with its admission: it met no stop under load. Where the port's
//!   stop stays unproven the start parks, no reply is sent, and the word
//!   ends at 1 once its wait has passed. The start's own status and its
//!   `end` record keep the rule of a `serve`. An order that runs `check`
//!   behind the word waits for the unit to be inactive first: until the
//!   start has exited, `check` answers `check:running`.
//!
//! `check requests` is a process apart that holds no lock: it asks the
//! service for its status, derives each object's bytes and digest from its
//! own `--seed` and `--cycle`, and prints the same one line as `check`,
//! `RESULT` with `ok`,
//! `open`, `reason_code` and `first_hit_ms`. Which puts the start made it takes from
//! the status: it holds each put of the put fact to the generation that
//! seed and cycle give and
//! asks a read of each, and no word gives it the places an order expects.
//! A status is read only where its first word is `ok`, whole, every
//! other word is a pair of a key, not empty, given once, and its
//! `first_hit_us`, where it holds one, is a number. `ok` is true only where the
//! fill set's
//! four puts read `Published`, the start's put fact holds one put or more
//! and each of its puts is of the generation that seed and cycle give,
//! their sum, and reads
//! `Published`, the gets of all of them read `Complete` with the digest of
//! the bytes the seed gives, the miss names the seed's absent key and reads
//! `Missing`, and `--gets` gets
//! from `--threads` threads read `Complete` with their objects' digests.
//! NOT KEPT under `restart` and `takeover` for a status in
//! which a get of another object than the last put's read
//! `Missing`: `ok` still reads true, with `open` at `cold` where
//! a get of the fill set missed, shown by the first row of the case
//! `check_requests_under_an_arm_holds_the_owners_of_the_last_two_puts_and_their_tenures`
//! of `crates/kestrike/tests/client_cli.rs`, and at `warm` where each
//! get of the fill set read exact and an earlier put's object missed,
//! for which that case holds no row. Kept under each arm for a status
//! with no missing read, shown by that case's row of a restart over a
//! warm owner, and for the gets of the last put's object, shown by its
//! row of a restart whose last put read `Missing`; kept under `control`,
//! shown by its row of a control over a missed fill set. An event arm asks
//! of the gets what the next paragraph states.
//! It takes `--threads` and `--gets` as `concurrent-gets` does and exits 2
//! for a count that word refuses.
//!
//! `--arm` names the owner change the checked run went through, `control`,
//! `restart` or `takeover`; a check that names no arm is a control's, and
//! an arm of another name exits 2. The arm is held to the status's
//! `session`, the owners of the start's last two puts. The check holds
//! each owner to bounds of its form. Its endpoint is `-` or a number
//! below 65535, the most clients a driver takes: the check does not know
//! which endpoints the start was given. Its session is `-` for the nonce
//! and the tenure together or, beside an endpoint alone, a nonce that is
//! not zero with the tenure of a session an owner activates: a generation
//! of 1 to 4294967294 and an even epoch of 2 to 4294967292. A `session`
//! that states any other owner holds under no arm, as one of another form
//! does not: no start states such an owner. Once the status, the fill and
//! the put facts hold, its code is `check:session`. Under
//! `control` two
//! endpoints that were both read and differ fail the check, whatever was
//! read of their sessions, and so do two owners read whole that differ in
//! owner boot nonce or
//! tenure: a run that met an owner change is no control. A control
//! compares the last two puts alone: a check belongs directly behind the
//! put that stands behind an act, and a pass says nothing of a change
//! ahead of the put before the last.
//! A status that states no owner, or one put's, passes a control, as the
//! status of a service that reads no owner does. `restart` and `takeover`
//! ask two puts or more of the put fact, the put behind the change beside
//! the one ahead of it, and a `session` that names the last two of them in
//! their order, each with its owner read: under `restart` the same
//! endpoint under another owner boot nonce, under `takeover` another
//! endpoint, and under both the later tenure above the earlier one,
//! generation first and then epoch. Of the gets they ask what a cold
//! owner gives: the last put's object `Complete` with its digest at each
//! place it stands in the get fact, and each
//! other object so or `Missing`. So under an event arm `ok` is true only
//! where the start's last put was published by the owner the arm names,
//! under a tenure above that of the put before it, and a get returned
//! that put's bytes. The check reads the client's facts alone: what the
//! owner kept across the change is no fact of the client.
//!
//! `open` reads the fill set's four gets of the get fact, whatever `ok`
//! reads: `warm` where each returned its object's bytes, `cold` where one
//! or more ended `Missing` and each other returned its bytes, `refused`
//! where each ended `OwnerUnavailable`, and null for every other reading
//! and for a status that was not read. `first_hit_ms` is the status's
//! `first_hit_us` in whole milliseconds, rounded up, under `restart` and
//! `takeover`, and null under `control` and where the status holds none.
//! `reason_code` names the first fact that was not read or does not hold:
//! `check:status`, `check:fill`, `check:put`, `check:session`,
//! `check:tenure`, `check:get`, `check:miss`,
//! `check:concurrent`; it is null where `ok` is true. It exits 0 once the line went out, as `check` does.
//!
//! Every step exits 2 for words it refuses, a start's deadline word of zero
//! among them, with the usage line, before any
//! effect. The usage line is a best effort: the step waits at most two
//! seconds on an error stream that does not take the line, and exits 2
//! whether or not the line went out. A `format-set` exits 2 as well where it printed no set whole, with its
//! own line, a best effort as the usage line is, and no usage line. A start, a stop and a check exit 1 where the step could not run
//! or ended otherwise than its rule for 0 asks, with the reason on the
//! error stream, but for a start that parks, which does not exit; for a start that ran, the `END` line and the `end` record
//! hold the facts, and their `ok` reads `true` only by the rule.
//!
//! The records and the lines hold the same pairs, `key=value` with no
//! space in a value, one to a line in a record and space-separated behind
//! `READY` or `END` on a line. A count reads `<size>kB:<pages>` for each
//! page size, joined by commas, and `unread` where the host showed none.
//! In an `end` record `arena`, `environment`, `share`, `second` and `view` read
//! `unasked` where the start ended ahead of the place that count is read
//! at, or, for `view`, where its release held ahead of that place, and `share` and `stayed` read `unread` where their two counts give
//! no difference: one is unread, they name other page sizes, or the later
//! is above the earlier. The `ready` record holds `format`, `word`, `run` (the
//! start's identity, which no other start has), `first`, `second`,
//! `start_us` and `us.<Stage>` for each stage, in microseconds. `start_us`
//! runs from behind the first count to the last stage's end and holds the
//! start's checks of its configuration, the start of its polling thread and
//! that thread's claim of the network function and its read and lay of the
//! mark of the boot, with the lay's two syncs, which no `us.<Stage>` holds,
//! ahead of the first stage, and the
//! two count reads behind the arena's and the environment's stages; each
//! `us.<Stage>` is the time since the stage before it, or since the end of
//! the count read before it, so no stage's time holds a read:
//! neither covers the locks and the removal ahead of the first count, nor
//! the `ready` record's publication and the notify behind the last stage,
//! so neither is the time from the process's start to `READY=1`.
//! The `end` record holds `format`, `word`, `run`, `ready` (whether ready
//! was reported), `failed` (the stage that refused, `none`, or
//! `unstarted`; beside the bring-up's stages a start names `Thread`,
//! `Memory` and `Driver`, the stages of its client's runtime around
//! them: the polling thread the system refused, the client's memory
//! and the client's driver; and `Service` for a served start
//! that came up and whose service of the request words then failed), `held` (the release stage that held, or `none`), `page`
//! (the `--page` size, `2048kB` or `1048576kB`), `backing` (the pages of
//! that size the `--pool` words back the arena with, or `none` where the
//! words give the arena no valid configuration), `first`,
//! `arena`, `environment`, `share`, `second`, `view` (the count read between the view's drop and the arena's release; `noview` in its place for a start that made no view), `third`, `stayed`, the stages' times again and, last, `ok`. A step that reads
//! a record takes only one the program can have written: a regular file
//! that root or the step's user owns and no other user can write, each key once,
//! each count spelled as above, and an `ok` that agrees with the record's
//! other pairs and, in an `end` record, stands last, so a record cut short
//! reads as none: one cut at the end of a pair holds no verdict, and one
//! cut inside a pair, its last line feed alone included, does not end as
//! the program ends every pair. An `end` record without `page` or `backing`, with a
//! `backing` of `0`, which no valid `--pool` words give, with a `backing`
//! whose pages of the `page` size pass the largest backing the program
//! admits for an arena, 2^63 - 1 bytes, or whose
//! `ok` is not what those two pairs and its counts give, reads as none too. An `end` record with neither `view` nor `noview`, as a build of the program that makes no such reading writes it under the same `format`, reads as one with `view=unasked`, and one with both reads as none. No step judges the stages' times: they are for the
//! reader of the record.
//! The end record holds the environment's share as `share` and the first count less the third count as `stayed`, the pages still allocated after the release.
//!
//! Asked to contain, by the port behind a stop the device does not prove or
//! by a watchdog whose deadline passed, the program writes the native log
//! of the environment's initialization, which it held back, on the error
//! stream, and then parks with its memory held and publishes no `end`
//! record. The log goes out line by line on a helper thread that the
//! asking thread waits on for at most two seconds, so the drivers' probe
//! report of a contained start reaches the unit's journal as a best
//! effort: a log the error stream did not take in that time, or refused,
//! is cut or lost, and the park follows either way. The program makes
//! that helper ahead of the bring-up, so a request to contain starts no
//! thread and allocates nothing on its way to the park. The helper begins no
//! line past those two seconds; the one line the stream was taking then
//! can go out behind the park's line or inside it. Under the unit the service manager's stop timeout
//! can end that park with no further act, and neither that timeout's
//! settings nor the process's exit shows a contained device; a
//! `start-fail`, which runs under no unit, parks until it is killed.
//! A turn of the serving loop that unwinds contains the client as well,
//! and no supervisor is asked: the program then writes none of that
//! native log and parks no thread at the unwind. The polling thread goes
//! on to the ordered release, which makes the port's stop and gives a
//! stage back only behind that stop's proof, so the memory stays held
//! only where that stop stays unproven, and there the port asks to
//! contain as above. From the unwind on each request word is answered
//! `failed code=check:contained`; the stop returns on the containment's
//! notice, and the starter then parks and publishes no `end` record, as
//! the end of this section says.
//!
//! A start that ends at or behind its environment's native initialization
//! with no stop of its port proven has its network function shown
//! stopped, once, on its polling thread: its bus mastering cleared and read
//! back where the start is shown to control that function, by a port of
//! its environment at the recorded address, and read, with nothing
//! written, where it is not, and behind either no request of the
//! function's own pending. Where that shows the function stopped, nothing
//! of the record changes: `failed` names the stage that refused, or
//! `none`, and `held` the stage where the release held, or `none`. Where
//! it does not, the start parks the same way in place of exiting: behind
//! its attempt at the same `end` record where its starter did not
//! unwind, whether or not that record's publication succeeded, and with
//! no attempt at the record where the starter unwinds. The starter can
//! park so with no attempt at the record and no unwind of its own as
//! well: where its start or its stop returned on a containment's notice
//! and the polling thread had armed the hold by then, as it does behind
//! a turn's unwind whose release leaves the function in reach. A starter
//! that returns ahead of that arming parks with the contained line
//! below instead. The device may
//! still reach memory the process
//! hands back at its exit. That holds for a `serve`'s stop and for a
//! refused start, a `start-fail` among them, which parks until it is
//! killed. A start refused at its registration or its port's attach, or
//! whose environment a refused page hold left live and not ready, is
//! asked for that stop inside its release, ahead of everything the
//! release gives back, and behind it for the function's reset, read
//! back through the port that holds it: a clear alone ends no such
//! start at its exit, and neither does a function that reads quiet and
//! has no port. Where its stop or its reset is not shown the release is held
//! there, and `held` reads `PortStop`: that start ends held, and the
//! host then wants a reboot by a platform reset. The start
//! prints no `END` line and none of the lines behind the record. As it
//! parks it makes at most one attempt at two lines on the error stream, its
//! reason below and the line on what ends the custody,
//! which a unit's journal can hold where the attempt was made and the
//! stream took it; each line is best effort, and even a write the stream
//! took need not appear in that journal:
//! `kestrike: the client's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, which takes its bus mastering off and no request of its own pending; custody stays held until the host is contained`.
//! A client asked to contain makes the same one attempt at its own line:
//! `kestrike: a stop of the client's dataplane stayed unproven or passed its deadline; custody stays held until the host is contained`.
//! The starter of a contained start parks as well, behind its reply to a
//! loaded stop where one waits, since its start or its stop returned on the
//! containment's notice and nothing else then holds the process; it makes
//! one attempt at that same line, so a journal can hold the line twice.
//! The parking thread first blocks SIGXFSZ, SIGPIPE and SIGTTOU on
//! itself, so the line of a park that runs as a background job goes to
//! its terminal under the terminal's `TOSTOP` and stops no thread. It
//! skips its attempt where it cannot block the three, and
//! a line the error stream refuses is dropped, so a park can stand with
//! no line, and a `start-fail` run in the foreground has no unit journal.
//! The runbook of the bind reads either line as a reason to keep custody
//! and a journal that holds neither as showing nothing. Neither park is a
//! timeout to wait out: the process stays until the host or the device is
//! confirmed contained from outside. The
//! parked process keeps its locks, so a `check` beside it answers
//! `check:running`. Once that process has ended, a `check` answers by
//! the first of its reasons, listed above, that then holds:
//! `check:running` while another holder has the lock, `check:record`
//! where no whole `end` record stands, as behind a park that published
//! none, and `check:release` only where no reason ahead of it is the
//! answer. A start that proved its port's stop, and one that did not
//! enter its environment's native initialization, ask nothing of the
//! function. Where the release of such a start held, it ends at 1 and
//! `held` names the stage; else its word's own criterion, the record's
//! publication and the lift of its mark of the boot decide its status.
//!
//! The process runs as root on a host with the hugepages its words size
//! reserved, and `serve` as a unit with unlimited locked memory. The unit's
//! stop timeout covers the whole stop, from the signal to the process's
//! exit. A request word's step that is under way when the signal comes
//! runs to its end first, at the latest to its `--limit-ms`, so the
//! timeout holds the longest limit of the words the unit's order sends
//! beside the stop itself. The guard that holds SIGTERM stands behind the
//! start's locks and
//! ahead of its first count: a stop that reaches a start ahead of the
//! guard ends the process by the signal, with no `end` record written, and
//! one inside the wait for the state directory's lock finds the records as
//! the start found them. A start sets SIGTERM to its default action and
//! unblocks it ahead of its first lock, behind the read of its words, so
//! from there on a start that was given SIGTERM ignored or blocked is
//! stopped ahead of the guard as any other. Two stops ahead of the guard
//! are lost and end nothing: one that reaches a start given SIGTERM
//! ignored while it still reads its words, and every one that reaches a
//! start that is the first process of its PID namespace, as the first
//! process of a container is, since the kernel sends such a process no
//! signal whose action is the default. Either start goes on to its guard,
//! and a stop sent behind `READY` reaches it.
//! For each of SIGINT and SIGHUP, the guard preserves an inherited ignore disposition and otherwise stops the start as on SIGTERM.
//! A start ignores SIGXFSZ from ahead of its output streams and its locks:
//! a write of a line or of a record that meets the process's file size
//! limit fails as a write, and the start ends by its exit status. The
//! threads that write the lines of a start behind its guard, its `READY`
//! line, its last lines and the native log of a start asked to contain, block SIGXFSZ, SIGPIPE and SIGTTOU on
//! themselves ahead of what they write: such a line to a pipe whose
//! reader closed fails as a write, and such a line of a start that runs
//! as a background job goes to its terminal under the terminal's
//! `TOSTOP`, so the write of such a line neither ends nor stops the
//! process. If a start is refused before its guard runs, a helper thread writes the refusal line.
//! The start waits at most two seconds for the helper.
//! The start exits 1 even if the refusal write fails.
//! The thread writes a line only if it blocks SIGXFSZ, SIGPIPE and SIGTTOU. The process reports readiness only if it writes the `READY` line.
//! On AArch64 Linux, the CPU check runs before `main`. If the host CPU lacks a required feature, the check attempts to write its own refusal line to standard error and exits with status 126 regardless of the write result (`crates/spdk-sys/src/lib.rs`, under "CPU check", and `docs/client-host.md`).
//! A `check` and every step whose words are refused block SIGXFSZ on the writing thread. If a `RESULT` or usage line reaches the process's file size limit, the write fails and the step exits with status 1 or 2.
//! A `format-set` ignores SIGXFSZ ahead of its set: a set that meets that limit fails as a write, and the step exits 2.
//! A `stop` that runs its words keeps the disposition and the mask it was started with, which those words inherit.
//! For a stop asked for ahead of ready: the rest of the bring-up,
//! the second count,
//! the `ready` record's publication, up to two seconds for the `READY`
//! line and up to two seconds of notify, four seconds at most for the two,
//! all of which run before the release begins. Then the
//! port's stop, which waits about a second at most for the function's
//! pending requests, then waits out the device's own admin timeout and, where
//! a reset of the port is pending, the reset's register-read timeouts, and
//! the pools' release, none under a deadline of the program; the
//! `--teardown-ms` deadline, which is armed only behind those; up to two
//! seconds, behind that deadline's disarm, for the native libraries'
//! queued log lines; the count
//! ahead of the arena's release, under no deadline of the program; the
//! arena's release; where the release held with no stop of the port
//! accepted, the start's own clear of the function and its wait of about
//! a second; the third count, the `end` record and up to two
//! seconds for
//! the last lines, with a
//! margin. None of these bounds how long a stop takes: each waits on the
//! host to schedule the process and on its I/O to make progress, the four
//! seconds bound the start's two waits on its readers and no other step,
//! and the
//! stop timeout is no fence for a stop the device does not prove. The counts are the host's free hugepages,
//! not pages this process owns: they show this start's release only while
//! no other user of hugepages takes, returns or reserves a page between the
//! first read and the `check`, and on a host whose pools hold and allow no
//! surplus page (`surplus_hugepages` and `nr_overcommit_hugepages` of 0 for
//! each page size the start uses, and an `nr_hugepages` that does not
//! change in that time). For the `--page` size, the program exits with status 1 if the first free count minus the arena count differs from the arena's backing page count.
//! The program reads `free_hugepages` alone, so these conditions are prerequisites that the operator establishes.
//! On a host that allows surplus pages, the expected free-count decrease still holds when the arena draws all its backing pages from the persistent pool and the other prerequisites hold.

use std::ffi::OsString;
use std::process::ExitCode;

use kestrike::failover::rollout::Family;
use kestrike::version::{self, Access, Format};

const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

const FORMATS: [Format; 2] = [
    Format::Family(Family::Mappings, Access::Reads),
    Format::Family(Family::Frame, Access::Both),
];

fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    let own = words.iter().position(|word| word == "--");
    let own = &words[..own.unwrap_or(words.len())];
    if version::asked(own) || own.first().is_some_and(|word| word == "version") {
        return ExitCode::from(version::answer("kestrike-client", REVISION, &FORMATS));
    }
    let notify = std::env::var_os("NOTIFY_SOCKET");
    ExitCode::from(kestrike::native::run_client(words, notify))
}
