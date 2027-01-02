//! The host's identity and PCI driver state as the kernel reports them, the
//! [`Kernel`] that changes it, and the forms EBS gives a volume ID.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::net::{Ipv4Addr, UdpSocket};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::eni::{TABLE_LISTINGS, priority};
use super::held_directory::HeldDirectory;
#[cfg(test)]
use super::identity::ControllerIdentity;
use super::identity::{IDENTITIES, IdentityRow, Mounts};
use super::listing::{self, Value};
use super::tool::{LIMITS, Running, idle};

/// The search path of every tool the bind runs, as root.
const TOOL_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";
/// The discard service's port. An empty datagram sent to it makes the
/// kernel resolve the next hop.
const DISCARD: u16 = 9;
/// Listings of `class/net` one lookup of a MAC's devices makes while each
/// differs from the listing before it.
const NETDEV_LISTINGS: u32 = 4;
/// What one listing of `class/net` read: each listed name that may be a
/// device, with its `address`, `None` where it has none.
type Listing = Vec<(OsString, Option<String>)>;

/// A reading of the kernel's own counts of the tables a listing walks,
/// which a settled listing run takes around its runs
/// ([`Kernel::start_settled_listing`]). Two readings that are equal show
/// equal counts at the two readings and no more: changes between them can
/// cancel, and the kernel keeps its counts apart from the tables. A
/// reading that cannot be taken returns its error, which fails the run
/// that asked for it. A reading runs on the calling thread under no bound
/// of the run's, so it has to return promptly. A capture gives the census of its network
/// namespace's IPv6 route tables (`Host::shown_census` in `eni.rs`): four of
/// the kernel's seven counts, each in its place.
pub type Census<'c> = dyn Fn() -> io::Result<[u32; 7]> + 'c;

/// Writes the kernel's control files, whose success is the kernel's
/// acceptance, runs the host's network tools, solicits neighbors, opens
/// and queries VFIO group files, and opens a namespace's block device,
/// reads and sets its soft block size and syncs it.
///
/// The route read and the route commands of a replay of an ENI's network
/// state, in a release and in a failed bind's rollback, run under the
/// host's route-step lock (`RouteStepLock` in `lock.rs`), which the replay
/// holds to its return, and so do the runs of a bind's last capture of an
/// ENI and the driver writes of that ENI's move. An implementation starts
/// and waits for no other replay of that host, and for no other bind of
/// an ENI on it, from the runs and the writes it is asked for: that
/// replay or bind would wait for the lock its caller holds.
pub trait Kernel {
    /// # Errors
    ///
    /// The kernel's refusal.
    fn write(&self, path: &Path, value: &str) -> io::Result<()>;

    /// Starts `program` with `args`. An implementation that starts a
    /// process starts it at once, with a pipe as its standard input that
    /// holds no input yet: the program runs from its start, and only what
    /// it does with its standard input waits for [`Started::feed`], which
    /// gives it that input. A program that acts by its arguments may act
    /// ahead of the feed, and the return of `start` does not show whether
    /// it has.
    ///
    /// # Errors
    ///
    /// The spawn error.
    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>>;

    /// Runs `program` with `args` and `input` on its standard input, and
    /// returns its standard output.
    ///
    /// # Errors
    ///
    /// The spawn error, or as [`Fed::finish`].
    fn run(&self, program: &str, args: &[&str], input: &str) -> io::Result<String> {
        self.start(program, args)?.feed(input).finish()
    }

    /// Runs `program` as [`run`](Self::run) does, with `stdout` bytes as the
    /// most standard output the run captures, where the implementation
    /// bounds a run's output: for a run that prints several listings in one
    /// process, each of which a run of its own holds inside the
    /// implementation's bound. An implementation with no such bound runs
    /// the program as `run` does.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run).
    fn run_within(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        stdout: usize,
    ) -> io::Result<String> {
        let _ = stdout;
        self.run(program, args, input)
    }

    /// Runs `program` as [`run`](Self::run) does, with the open file `held`
    /// kept open in the program for as long as the program lives, where the
    /// implementation starts a process: a lock taken on that file then
    /// stands until the program has exited, also where the caller's own
    /// descriptor closes first. The route commands of a replay run through
    /// this method with the file of the host's route-step lock, so no other
    /// replay of the host makes its route read while one of them still
    /// writes.
    ///
    /// NOT KEPT where the program closes its descriptor of `held` ahead of
    /// its exit, or where the open file is unlocked ahead of that exit
    /// through any descriptor of it: the start hands the file over and can
    /// hold no program to it, and a lock on the file could then end while
    /// that program still writes. So the method needs of `program` that it
    /// keeps the file, and the writer of a replay's routes owes this: it
    /// keeps the locked open file, with no unlock, to its exit. A replay
    /// runs no other program through this method.
    ///
    /// An implementation says in a body of its own what its run does with
    /// `held`. One that starts a process starts the program holding `held`,
    /// as [`SysfsKernel`] does. One that starts its programs through
    /// another kernel hands the call to that kernel's `run_holding`, with
    /// `held`. An implementation drops `held` and calls its own `run` only
    /// where no write of the run can outlive the call: each write has ended
    /// when the call returns, on an error as on an answer, and none goes on
    /// where the caller ends during the call. That no process is started is
    /// not that ground: an implementation that hands the batch to a helper
    /// which already runs starts none, and its helper can write behind the
    /// caller's end, so it keeps `held` open in that helper or refuses. The
    /// provided body is what an implementation that says nothing gets: it
    /// starts no program and refuses the call, so an implementation that
    /// says nothing starts no program without `held`.
    ///
    /// The provided body answers every call alike and runs nothing, so a
    /// second call cannot succeed and there is nothing for it to repair.
    /// Its refusal is therefore told apart from a program's error by its
    /// type (`HoldingUnstated`), and `Binder::restore_net` returns it as
    /// it stands, with no lookup of the device and no second round of link
    /// and address commands behind it.
    ///
    /// A started program's three standard streams stand at descriptors 0, 1
    /// and 2, so it can hold `held` at the caller's number only from
    /// descriptor 3 on: [`SysfsKernel`] refuses a `held` at descriptor 0, 1
    /// or 2 ahead of the start and starts no program.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run); from the provided body `Unsupported`, in a
    /// line that names this method; from [`SysfsKernel`] `InvalidInput` for
    /// a `held` at descriptor 0, 1 or 2.
    fn run_holding(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        held: BorrowedFd<'_>,
    ) -> io::Result<String> {
        let _ = (program, args, input, held);
        Err(io::Error::new(io::ErrorKind::Unsupported, HoldingUnstated))
    }

    /// Runs `program` as [`run`](Self::run) does, with `input` reaching it
    /// no earlier than `at`, so a program that acts on its input, such as
    /// `ip -batch -`, acts at or after `at`. The program starts before the
    /// wait, so its startup overlaps the wait.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run), `InvalidInput` for an instant the
    /// implementation's deadline for a run or further ahead of the clock
    /// as this call reads it ahead of the program's start, and `Other`
    /// where the wait ended ahead of
    /// `at`: in both the program got no input.
    fn run_at(&self, program: &str, args: &[&str], input: &str, at: Instant) -> io::Result<String> {
        let ahead = self.now();
        finish_at(self, self.start(program, args)?, input, at, ahead)
    }

    /// Starts `program` as [`start`](Self::start) does, for a listing run:
    /// a run of `ip` whose standard output the caller judges as a listing
    /// of the kernel's state. Where the implementation captures a run's
    /// standard error, a listing run that ends with status 0 fails where
    /// `ip` wrote anything there, as it does for a listing the kernel
    /// flagged as interrupted.
    /// A listing run of `SysfsKernel` also fails where its standard output
    /// is no valid UTF-8, since its caller compares the listing's words.
    /// A run of `ip` that writes is no listing run. `stdout` is the most
    /// standard output the run captures, in the place of the
    /// implementation's own bound, where the implementation bounds a run's
    /// output, as [`run_within`](Self::run_within) takes it; `None` keeps
    /// that bound.
    ///
    /// This is the plain listing primitive: [`list`](Self::list),
    /// [`list_within`](Self::list_within) and [`list_at`](Self::list_at)
    /// are built on it, so an implementation that judges a listing run, or
    /// answers one itself, does so here and in none of the three. The
    /// three programs of a capture that list routes and rules, a
    /// replay's route read and the proxy listing of a neighbor read start
    /// through
    /// [`start_settled_listing`](Self::start_settled_listing) instead. An
    /// implementation that starts a process for a listing, or wraps one
    /// that does, overrides or forwards this method as well: with no bound,
    /// the provided
    /// primitive starts the program as `start` does, which for the system
    /// kernel is a run that is no listing run, with neither that run's
    /// judgment nor the bound on its drop (`Running::listing` in
    /// `tool.rs`). The
    /// provided primitive serves an implementation that captures no
    /// standard error: with no bound it starts the program as `start`
    /// does, and with one it runs the program through `run_within` once it
    /// is fed and finished. A neighbor read shows a next hop free of a
    /// proxy entry by the standard error of its run of lookups alone, so
    /// under such an implementation each bind that resolves a next hop is
    /// refused.
    ///
    /// # Errors
    ///
    /// The spawn error.
    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        match stdout {
            None => self.start(program, args),
            Some(_) => Ok(run_once_finished(self, program, args, stdout)),
        }
    }

    /// Starts `program` as [`start_listing`](Self::start_listing) does, for
    /// a settled listing run: a listing run read again until two of its
    /// runs agree, as `settled_table` in `eni.rs` reads a table again
    /// until two of its listings do. The input a settled listing run is
    /// fed holds its commands, one on a line, and `args` say how the
    /// program takes them, by one rule (`one_command_a_process`). A
    /// program whose `args` end in the two words `-batch -` takes every
    /// command on its standard input: one run is one process, fed the
    /// input, and the first run's process is started by this call. Any
    /// other program takes one command a process: one run starts the
    /// program once for each line of the input, the line's words behind
    /// `args`, with no input, each start behind the end of the process
    /// before it, and the run's output is those outputs in the lines'
    /// order. This call then starts no process, and the first one starts
    /// at the finish. The deadline such a program's runs share, the first
    /// run's below, is the one a process started by this call would have,
    /// and holds the input, output and exit waits of each process; the
    /// start of each process lies outside it. A process of such a run
    /// that fails, by the rules a plain listing run fails by, ends the
    /// read with its error, and no further process is started. `ip` asks the kernel for a strict listing only
    /// where it runs one command of its arguments: under `-batch` it asks
    /// for one that is not strict, in which the kernel walks each IPv4
    /// route's cached exceptions, and where a reply ends among those it
    /// passes over each later route of that destination's leaf, in every
    /// run alike and with no change of the table. A read of IPv4 routes
    /// is therefore a program of the second kind, and no part of it runs
    /// as a batch. Each process of such a run is a listing run of its own
    /// under the implementation's bounds, the bound on its standard
    /// output among them. Its
    /// [`finish`](Fed::finish) runs the program again on the same input,
    /// each run started behind the end of the one before, until two runs
    /// that count agree, with no run that counts between them, and hold
    /// each line or element that a run before them printed,
    /// in `TABLE_LISTINGS` runs at the most, the bound `settled_table`
    /// has, and returns the later one's output as that run printed it.
    /// Every run counts where the caller gives no `census`, so those two
    /// are then two runs in a row. Two
    /// runs agree where they print the same bytes but for two things that
    /// move with no write to a table: the count of seconds of a countdown,
    /// the number `ip` prints behind `expires`, which falls with the clock
    /// alone; and the words
    /// `linkdown` and `dead`, which `ip` prints on a route by the state of
    /// its device's link, as a release's own link set up changes it while
    /// its route read runs. Both are left out of a route's printed line
    /// alone: a printed line that a priority leads is a rule's and counts
    /// as printed, and on a route's line the word behind `dev` is a
    /// device's name and stays, whatever it spells. The compare knows
    /// that word by its spelling and not by its place among a route's
    /// attributes: an operand that spells `dev`, as a names file can
    /// name a table, a protocol, a scope, a realm or a type of service,
    /// is taken for it, and the word behind it for a name.
    ///
    /// A run's output is compared in one of two forms (`compared`). An
    /// output that reads as one array of the tool's JSON for each command
    /// the run was fed, in the closed form of `listing`, is compared
    /// element for element, as the three arrays of a capture's IPv6
    /// program are: two runs agree where each array holds the same
    /// elements in the same order, with the number of a route's member
    /// `expires`, the strings `linkdown` and `dead` of a route's member
    /// `flags` and of each of its next hops', and a link's member
    /// `linkinfo` left out and no more, and the
    /// later of the two holds each
    /// element that a run before them printed, in the same array at
    /// whatever place. A number with a sign, a fraction or an exponent,
    /// or past 64 bits, counts as one value wherever it stands in an
    /// element, since the closed form reads it as one: its presence
    /// counts and its digits do not. The count and the kind of
    /// the arrays are read from the input's lines, one command a line, as
    /// the binder writes each input, and a line is read for no comment
    /// and no continuation: an output that holds another count of arrays
    /// than the input holds lines is compared as printed lines, as the
    /// output of an input with a blank line is, and one that holds that
    /// count is compared element for element, also where a comment stands
    /// behind a command on its line. Every other output is compared as its printed
    /// lines, one that leaves that form at any byte among them: no part
    /// of an output is passed over because it could not be read. A link's
    /// element counts between the two runs that agree without its member
    /// `linkinfo`, the details of the device's driver, which hold counts
    /// and timers that move with no write to a table and no member the
    /// binder reads: a count there costs no run, and a link
    /// whose state changes between two runs costs one more run. Against a
    /// run before those two a link is held by its `ifindex` and by each of
    /// its names, its `ifname` and each of its `altnames`: the later
    /// run holds the link's element where it holds an element with the
    /// same `ifindex` that carries each of those names, so two runs that
    /// agree and lack the `ifindex` of a
    /// link that a run before them listed, or a name that such a run
    /// listed for it, do not settle the read, as two
    /// that lack such a route do not. A rule keeps selecting a device by
    /// the index that a name of the device once resolved to, so a name
    /// that left its device still says whose a rule is, and the listing
    /// handed out holds each name a run of the read listed. The index and
    /// the names are compared and no more:
    /// another device that took a freed index under those names holds the
    /// earlier link's element as well. An
    /// element of a link
    /// listing outside the link's row of the closed form, as one that
    /// holds no member `ifindex` that is a number, is held
    /// whole.
    ///
    /// The kernel answers a listing of routes or of rules in several
    /// replies once it passes one reply's size, holds no lock between two
    /// replies and resumes by a count of what it has passed: of the routes
    /// of one destination in an IPv4 listing, of the rules in
    /// a rule listing, and, in an IPv6 listing once its tree changed, of
    /// the tree's nodes that hold routes, a node holding every route of one
    /// prefix. An entry removed between two replies therefore keeps a
    /// later one, which stood throughout, out of the listing. The kernel
    /// flags no such listing as interrupted, so `ip` prints nothing on its
    /// standard error and a plain listing run reads the listing as whole. A
    /// read of routes or of rules is therefore a settled listing run: the
    /// three programs of a capture that list routes and rules and a
    /// replay's route read. The kernel answers a listing of proxy neighbor
    /// entries the same way, resumes it within a bucket by a count and
    /// flags none, so the proxy listing of a neighbor read is a settled
    /// listing run as well. No one change of
    /// the table hides an entry from both of the two runs that agree, and
    /// the listing handed out lacks no line that any run of the read
    /// printed, and no element but an earlier state of a link whose
    /// `ifindex` and names it still holds: two runs that agree and lack an entry
    /// that a run before them listed do not settle the read, whether the
    /// entry left the table or both of them lost it, and the read runs
    /// on. It fails where no two later runs agree and hold that entry
    /// inside the bound, as where the entry stays away. Two runs that
    /// agree are no snapshot of the table. An entry
    /// that every run lost is left out, and `HostRoutes` in `eni.rs`
    /// names the way: two removals where the main and the local table
    /// share one trie. A strict listing of IPv4 routes leaves a route
    /// that stood throughout out only behind such a write to the table.
    ///
    /// `census`, where the caller gives one, holds the runs to the
    /// kernel's own count of the changes to the tables the program lists.
    /// The implementation takes the reading ahead of the first run's input
    /// and behind each run, and a run counts toward the agreement only
    /// where the reading behind it equals the one ahead of it: the
    /// listing handed out is then that of two runs that count and agree,
    /// the later one's, with no run that counts between them. It takes
    /// no other reading, so the last one a finish that hands out a
    /// listing took is the reading behind that listing's run, which a
    /// capture keeps (`IpShows` in `eni.rs`). A run the
    /// census moved across does not count, and its lines or elements still bind the
    /// answer, as those of a run that counts do. A
    /// reading that fails ends the read with its error. A census is valid
    /// only for a program of which no process reads the kernel ahead of
    /// the feed, which takes the first reading: a program that takes
    /// every listing command on its standard input, and one that takes
    /// one command a process, whose processes start at the finish. A
    /// process that this call starts and that lists by its arguments can
    /// read the kernel ahead of that reading, and such a program must not
    /// be started with one. An input of zero bytes
    /// is the one form that means no command: such a run lists nothing,
    /// and no reading is taken around it. Every other input takes the
    /// readings. With
    /// no census every run counts. A capture holds its IPv6 program to the
    /// census of the IPv6 route tables: the kernel begins a listing of
    /// those tables again at the root once the tree changed between two
    /// replies and passes over as many of the tree's nodes that hold routes
    /// as it had finished, so that restart loses a route that
    /// stood throughout only where a node ahead of it left the
    /// tree meanwhile, which takes a route's deletion, and each deletion
    /// raises the seventh count of that census by one, a count of 32 bits
    /// that wraps. Two
    /// equal readings show equal counts and no more: other changes between
    /// them can cancel, as the siblings a replaced multipath route takes
    /// with it, which lower the count of routes with no deletion counted,
    /// and a route added behind them. The kernel also keeps its counts apart from the
    /// trees a listing walks, so a run under a still census can still
    /// have lost a route. A run can also lack a route with no change on
    /// the host at all: the kernel prints the routes of one prefix and
    /// metric that are siblings of one multipath route as one record and
    /// goes on behind the last of them, so a route of that prefix and
    /// metric that stands between two of the siblings in the node's
    /// chain, as a route with no gateway that was appended between two
    /// routes through gateways does, is in no run. A second cause stands
    /// on a reading of the kernel's source and on no run of a host: on
    /// some kernels a multipath record that fits no reply of the kernel's
    /// dump ends the dump as complete, so every route behind that record
    /// is in no run. Every run lacks such routes alike, so
    /// the runs agree without them, and the census, which counts changes,
    /// shows nothing of them. The census counts the routes of the IPv6 tables
    /// and no link or rule, so it shows no lost link or rule; it still decides whether a
    /// run of the IPv6 program counts, with that program's listings of links and of rules.
    /// The IPv4 program's listings are settled by the agreement alone.
    ///
    /// The runs share the first run's deadline for their input, output and
    /// exit waits. Outside it lie the starts of the further runs, the last
    /// pass of each run's capture (`capture` in `tool.rs`), which waits for
    /// nothing and takes a run begun behind that deadline where its tool
    /// has ended ahead of the pass, the cleanup bound of a run
    /// that is stopped, and each reading of a census, which runs on the
    /// calling thread under no bound of the tool runner's. A run that fails,
    /// by the rules a plain listing run fails by, ends the read with its
    /// error, and no further run is started. Where no two runs that count,
    /// with no run that counts between them,
    /// agree and hold each line or element of the runs before them, the read fails:
    /// it returns no listing.
    ///
    /// An implementation says in a body of its own how it reads the listing
    /// again: the method has no provided body, so a kernel that leaves it
    /// out does not build, and none makes a read that needs the second run
    /// with one. One that starts a process runs the program again, as
    /// [`SysfsKernel`] does. One that answers a listing itself from one
    /// scripted table, which nothing changes between two answers, names its
    /// own [`start_listing`](Self::start_listing): one answer is whole
    /// there, and it counts as a run does, only under a still `census`;
    /// for a program that takes one command a process, told by the same
    /// rule, its one answer is its answers to the input's lines in order.
    /// One that starts its programs through another kernel hands the call
    /// to that kernel's `start_settled_listing`, with `census`.
    ///
    /// # Errors
    ///
    /// The spawn error of the process this call starts. For a program that
    /// takes one command a process the call starts none and fails for
    /// none: the finish returns the lookup or spawn error of each process.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>>;

    /// Runs `program` as [`run`](Self::run) does, as a listing run: it is
    /// started through [`start_listing`](Self::start_listing), fed and
    /// finished.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run), and the implementation's refusal of a
    /// listing beside which `ip` wrote to its standard error.
    fn list(&self, program: &str, args: &[&str], input: &str) -> io::Result<String> {
        self.start_listing(program, args, None)?
            .feed(input)
            .finish()
    }

    /// Runs `program` as [`run_within`](Self::run_within) does, as a
    /// listing run: it is started through
    /// [`start_listing`](Self::start_listing) with `stdout` as its bound,
    /// fed and finished.
    ///
    /// # Errors
    ///
    /// As [`list`](Self::list).
    fn list_within(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        stdout: usize,
    ) -> io::Result<String> {
        self.start_listing(program, args, Some(stdout))?
            .feed(input)
            .finish()
    }

    /// Runs `program` as [`run_at`](Self::run_at) does, as a listing run:
    /// it is started through [`start_listing`](Self::start_listing), and
    /// fed and finished no earlier than `at`.
    ///
    /// # Errors
    ///
    /// As [`list`](Self::list), and as [`run_at`](Self::run_at) for an
    /// instant too far ahead and for a
    /// wait that ended ahead of `at`.
    fn list_at(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        at: Instant,
    ) -> io::Result<String> {
        let ahead = self.now();
        finish_at(
            self,
            self.start_listing(program, args, None)?,
            input,
            at,
            ahead,
        )
    }

    /// Sends `hop` one empty datagram through `netdev`, so the kernel
    /// resolves `hop`'s neighbor entry on `netdev`.
    ///
    /// # Errors
    ///
    /// `solicit` returns errors from socket creation, binding to `netdev`, or
    /// sending.
    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()>;

    /// Waits `interval` for the kernel to finish an asynchronous change.
    fn settle(&self, interval: Duration);

    /// The monotonic time the waits and the ENI resolution's deadline are
    /// measured on.
    fn now(&self) -> Instant;

    /// Opens the VFIO group file at `path` for reading and writing, which
    /// the kernel grants one holder at a time.
    ///
    /// # Errors
    ///
    /// The open's error: `EBUSY` while another process holds the group file
    /// or one of the group's devices.
    fn open_group(&self, path: &Path) -> io::Result<File>;

    /// The flags `VFIO_GROUP_GET_STATUS` reports for the open group `group`.
    ///
    /// # Errors
    ///
    /// The ioctl's error.
    fn group_status(&self, group: &File) -> io::Result<u32>;

    /// Opens the block device node at `node` for reading, without blocking,
    /// and with the exclusive claim when `claim`. The kernel counts the open
    /// file on the device until its last reference is gone.
    ///
    /// # Errors
    ///
    /// The open's error: `EBUSY` for a claim while another holder claims
    /// the device or one of its partitions.
    fn open_device(&self, node: &Path, claim: bool) -> io::Result<File>;

    /// The logical block size and the size in bytes of the block device
    /// `device` is open on, which fix the soft block size a first open
    /// sets.
    ///
    /// # Errors
    ///
    /// The requests' error.
    fn device_geometry(&self, device: &File) -> io::Result<(u32, u64)>;

    /// The soft block size of the block device `device` is open on.
    ///
    /// # Errors
    ///
    /// The request's error.
    fn block_size(&self, device: &File) -> io::Result<u32>;

    /// Sets the soft block size of the block device `device` claims. Where
    /// the size changes, the kernel writes the device's dirty pages back and
    /// then drops its page cache. A store another holder of the device makes
    /// through a shared mapping behind the write-back of its page and ahead
    /// of that page's drop is dropped with the page, and no error is
    /// recorded for it; so is a buffered write in that span on a kernel
    /// that takes no lock around the write and the set, as Linux before
    /// 6.15.
    ///
    /// # Errors
    ///
    /// The request's error: `EACCES` without `CAP_SYS_ADMIN`, `EINVAL` for
    /// a size the device does not take, `EBUSY` for a descriptor without
    /// the claim while another holder claims the device.
    fn set_block_size(&self, device: &File, size: u32) -> io::Result<()>;

    /// Writes back every dirty page of the block device `device` is open
    /// on and flushes the device.
    ///
    /// # Errors
    ///
    /// The sync's error.
    fn sync_device(&self, device: &File) -> io::Result<()>;
}

/// The refusal of the provided body of [`Kernel::run_holding`], carried by
/// its `Unsupported` error: the answer of an implementation that does not
/// say how a program it starts holds the file. The type tells that answer
/// apart from a program's error, whose kind can be `Unsupported` as well.
/// The body started no program, and every call of it answers alike.
///
/// The debug print gives the words of the display. An `io::Error` prints
/// the error it carries by that error's debug print, and a failed
/// rollback's line prints its two errors by theirs
/// (`BindError::Unrestored`), so the line of a bind whose rollback met the
/// refusal names the method as the line of a release does.
pub(super) struct HoldingUnstated;

impl HoldingUnstated {
    /// Whether `error` carries the provided body's refusal.
    pub(super) fn of(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Self>())
    }
}

impl std::fmt::Debug for HoldingUnstated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl std::fmt::Display for HoldingUnstated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "Kernel::run_holding: this implementation does not say how a started program holds the file",
        )
    }
}

impl std::error::Error for HoldingUnstated {}

/// A program [`Kernel::start`] started. Where the implementation started a
/// process, the program runs from its start, and its standard input holds
/// no input until [`feed`](Self::feed) gives it one: only what the program
/// does with that input waits for the feed.
pub trait Started {
    /// Gives the program `input` as its whole standard input. The program
    /// acts on the input from this call on, beside whatever the caller does
    /// before it calls [`Fed::finish`].
    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's;
}

/// Waits on `kernel` until `at`, then feeds `started` its `input` and
/// finishes it. The program is started ahead of the wait, and the tool
/// runner counts a run's deadline from its start ([`LIMITS`]): an instant
/// that lies that deadline or further ahead leaves the run no time, and is
/// refused ahead of the wait. The deadline is counted from `ahead`, the
/// kernel's clock as its caller read it ahead of the program's start: the
/// start itself takes time, so a reading behind it would pass an instant
/// that lies the whole deadline behind the run's start, or behind that by
/// less than the start took. The wait is counted from the clock as it
/// reads behind the start. A wait that ends ahead of `at`, as
/// [`SysfsKernel`]'s does
/// where its `poll` fails, gives the program no input ahead of the
/// instant. In either case the program reads an empty input and is
/// finished inside its bounds, and the run fails.
///
/// # Errors
///
/// As [`Fed::finish`], `InvalidInput` for an instant a run's deadline or
/// further ahead of `ahead`, and `Other` for a wait that ended ahead of `at`.
fn finish_at<K: Kernel + ?Sized>(
    kernel: &K,
    started: Box<dyn Started + '_>,
    input: &str,
    at: Instant,
    ahead: Instant,
) -> io::Result<String> {
    if at.saturating_duration_since(ahead) >= LIMITS.total {
        let _ended = started.feed("").finish();
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the run's instant lies its deadline or further ahead, and the run got no input",
        ));
    }
    let wait = at.saturating_duration_since(kernel.now());
    if !wait.is_zero() {
        kernel.settle(wait);
        if kernel.now() < at {
            let _ended = started.feed("").finish();
            return Err(io::Error::other(
                "the wait for the run's instant ended ahead of it, and the run got no input",
            ));
        }
    }
    started.feed(input).finish()
}

/// A program acting on the input [`Started::feed`] gave it.
pub trait Fed {
    /// Returns the program's standard output once it exits.
    ///
    /// # Errors
    ///
    /// `Other` for a nonzero exit, whose text an implementation that
    /// captures standard error gives as that stream's text with nothing
    /// added, the system kernel with one character in the place of each
    /// byte sequence that is no UTF-8: a neighbor read's lookups decide
    /// from that text and refuse under any other. The error of a write that left the
    /// input short, which for a program started as a listing run comes
    /// ahead of that `Other`, the implementation's refusal of a run past its
    /// bounds, after which the program's effect on the host is unknown,
    /// or its refusal of a listing beside which `ip` wrote to its standard
    /// error, for a program started as
    /// a listing run ([`Kernel::start_listing`]), or of a listing of which
    /// no two runs that count, with no run that counts between them, agree
    /// and hold each line or element of the runs before
    /// them, for one started as a
    /// settled listing run ([`Kernel::start_settled_listing`]). A settled
    /// listing run starts each further run inside this call, and each
    /// process of a program that takes one command a process, so it also
    /// returns the lookup or spawn error of such a run or process, behind a start that
    /// succeeded, and the error of a reading of its census that fails. The system kernel answers a read that settled on no
    /// listing as `InvalidData`; another implementation names its own kind.
    fn finish(self: Box<Self>) -> io::Result<String>;
}

/// A listing run of `program` with `args` on `kernel` that starts once it
/// is fed and finished: it then runs through [`Kernel::run`], or through
/// [`Kernel::run_within`] under the bound `stdout`. For a kernel that
/// captures no standard error and answers a run in one of those two, as
/// the provided [`Kernel::start_listing`] is under a bound.
pub(crate) fn run_once_finished<'k, K: Kernel + ?Sized>(
    kernel: &'k K,
    program: &str,
    args: &[&str],
    stdout: Option<usize>,
) -> Box<dyn Started + 'k> {
    Box::new(Unstarted {
        kernel,
        program: program.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        stdout,
        input: String::new(),
    })
}

/// A run [`run_once_finished`] holds until its finish.
struct Unstarted<'k, K: Kernel + ?Sized> {
    kernel: &'k K,
    program: String,
    args: Vec<String>,
    stdout: Option<usize>,
    input: String,
}

impl<K: Kernel + ?Sized> Started for Unstarted<'_, K> {
    fn feed<'s>(mut self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        input.clone_into(&mut self.input);
        self
    }
}

impl<K: Kernel + ?Sized> Fed for Unstarted<'_, K> {
    fn finish(self: Box<Self>) -> io::Result<String> {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        match self.stdout {
            Some(stdout) => (self.kernel).run_within(&self.program, &args, &self.input, stdout),
            None => self.kernel.run(&self.program, &args, &self.input),
        }
    }
}

/// `SysfsKernel` writes control values through sysfs, runs tools with `PATH`
/// as their whole environment, and sends solicitations from a UDP socket
/// bound to the device.
#[derive(Debug, Clone, Copy)]
pub struct SysfsKernel;

impl Started for Running {
    /// Writes the part of `input` the program's input pipe takes at once,
    /// and closes the pipe when that is all of it; [`Fed::finish`] writes
    /// the rest.
    fn feed<'s>(mut self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        Running::feed(&mut self, input);
        self
    }
}

impl Fed for Running {
    /// # Errors
    ///
    /// As [`Fed::finish`], and `TimedOut` or `FileTooLarge` carrying
    /// the tool's [`Stopped`](super::tool::Stopped) record when it passed
    /// its deadline or an output bound; that tool's effect on the host is
    /// unknown, and the caller reconciles it under the binder's safety
    /// procedure; or a `pidfd_open`, `poll`, `fcntl`, wait or signal error,
    /// or the error of a failed read of the tool's output; or, for a
    /// listing run that ends with status 0, `InvalidData` where its
    /// standard error holds any byte, as the sentence `ip` prints for a
    /// listing the kernel flagged as interrupted, and where its standard
    /// output is no valid UTF-8, and the error of a failed read of
    /// its standard error.
    fn finish(mut self: Box<Self>) -> io::Result<String> {
        self.run()
    }
}

/// Whether a settled listing run of a program with `args` takes one
/// command a process ([`Kernel::start_settled_listing`] states the rule):
/// the arguments do not end in the two words `-batch -`, under which `ip`
/// takes every command on its standard input in one process.
pub(super) fn one_command_a_process(args: &[&str]) -> bool {
    !args.ends_with(&["-batch", "-"])
}

/// A settled listing run of [`SysfsKernel`]
/// ([`Kernel::start_settled_listing`]): the program, arguments and input
/// each run is started with, the deadline its runs share, and
/// the census its runs are held to, where its caller gave one.
struct SettledListing<'c> {
    /// The one process of the first run of a program that takes its
    /// commands on its standard input, started with the settled run. None
    /// for a program that takes one command a process
    /// ([`one_command_a_process`]): its processes start at the finish.
    first: Option<Running>,
    /// What every run's input, output and exit waits end by: the deadline
    /// of `first`, or the one a process started with the settled run
    /// would have.
    deadline: Instant,
    program: String,
    args: Vec<String>,
    input: String,
    census: Option<Box<Census<'c>>>,
    /// The reading ahead of the first run, which the feed takes: none
    /// with no census and for an input of zero bytes.
    ahead: Option<io::Result<[u32; 7]>>,
}

impl SettledListing<'_> {
    /// One run of the program with `args`: the listing it prints. `first`
    /// is the process the settled run started with its own start, where
    /// this is the first run and the program takes its commands on its
    /// standard input; every other run of such a program is one process
    /// started here and fed the input. A program that takes one command a
    /// process is started once for each line of the input, the line's
    /// words behind `args`, each as a listing run fed nothing, one behind
    /// the end of the one before, and the run's listing is their outputs
    /// in that order. Each process ends by the settled run's deadline. A
    /// process that fails ends the run with its error, and none is
    /// started behind it.
    fn listed(&self, first: Option<Running>, args: &[&str]) -> io::Result<String> {
        let by_deadline = |words: &[&str]| {
            Ok::<_, io::Error>(
                SysfsKernel::listing(&self.program, words, None)?.ending_by(self.deadline),
            )
        };
        if !one_command_a_process(args) {
            let mut fed = match first {
                Some(first) => first,
                None => {
                    let mut again = by_deadline(args)?;
                    again.feed(&self.input);
                    again
                }
            };
            return fed.run();
        }
        let mut listed = String::new();
        for command in self.input.lines() {
            let words: Vec<&str> = (args.iter().copied())
                .chain(command.split_ascii_whitespace())
                .collect();
            let mut one = by_deadline(&words)?;
            one.feed("");
            listed.push_str(&one.run()?);
        }
        Ok(listed)
    }
}

impl Started for SettledListing<'_> {
    /// Takes the census's reading ahead of the first run, where `input`
    /// is not empty, then feeds that run's process, as [`Running`]'s feed
    /// does, where the settled run started one,
    /// and keeps `input` for the runs behind it. The program reads the
    /// kernel from its feed on, so the reading stands ahead of what the
    /// first run lists.
    fn feed<'s>(mut self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        input.clone_into(&mut self.input);
        if !input.is_empty() {
            self.ahead = self.census.as_ref().map(|census| census());
        }
        if let Some(first) = &mut self.first {
            first.feed(input);
        }
        self
    }
}

impl Fed for SettledListing<'_> {
    /// Finishes the first run, then runs the program
    /// again ([`listed`](SettledListing::listed)), one run behind the end of the one before, until two runs
    /// that count agree ([`compared`]), with no run that counts between
    /// them, and hold each line or element a run before them printed, in
    /// [`TABLE_LISTINGS`] runs at the most, and returns the later one's
    /// output as it printed it. Each run's output is compared
    /// in the form it reads in, as the elements of the tool's arrays for
    /// the commands this run was fed or as printed lines, and two runs of
    /// different forms do not agree. The later run holds a line where it
    /// holds the same compared line, an element where the same array
    /// holds the same compared element at whatever place, and a link's
    /// element in the link's row of the closed form where the same array
    /// holds an element of that `ifindex` and one that carries each of
    /// its names ([`Unit::held`]), and it holds each line
    /// or element of a run that does not count as it holds those of one
    /// that does. Every run counts where the feed took no
    /// reading of a census. Where it took one, a reading is taken behind
    /// each run, and a run counts where that reading equals the one ahead
    /// of the run, which the feed or the run before it left. Each process
    /// of each run is a listing run given the settled run's deadline for its input,
    /// output and exit waits, so every process has ended, reaped or given up
    /// inside its cleanup bound, when this returns. The readings of the
    /// census run between the runs on the calling thread, outside that
    /// deadline.
    ///
    /// # Errors
    ///
    /// The error of the first run that fails, as [`Running`]'s finish
    /// gives it, the lookup or spawn error of a process this call starts, or the error of the
    /// first reading of the census that fails: none is tried again, and a
    /// reading that failed ahead of the first run leaves a process that
    /// the settled run's start started to its
    /// drop. `InvalidData` where no two runs that count agreed and held
    /// each line or element an earlier run printed.
    fn finish(mut self: Box<Self>) -> io::Result<String> {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        // The reading ahead of the next run.
        let mut ahead = self.ahead.take().transpose()?;
        // The units of the last run that counts, and the units of every other run so far.
        let mut listed: Option<Vec<Unit>> = None;
        let mut printed = BTreeSet::new();
        for _ in 0..TABLE_LISTINGS {
            let first = self.first.take();
            let output = self.listed(first, &args)?;
            let relisted = compared(&output, &self.input);
            let behind = match (&self.census, ahead) {
                (Some(census), Some(_)) => Some(census()?),
                _ => None,
            };
            let counts = behind == ahead;
            ahead = behind;
            if !counts {
                printed.extend(relisted);
                continue;
            }
            if listed.as_ref() == Some(&relisted) {
                let held: BTreeSet<Held<'_>> = relisted.iter().flat_map(Unit::held).collect();
                if (printed.iter().flat_map(Unit::held)).all(|held_by| held.contains(&held_by)) {
                    return Ok(output);
                }
            }
            printed.extend(listed.replace(relisted).into_iter().flatten());
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "no two runs of the settled listing run that count, with no run that counts between them, agree and hold each line or element of the runs before them, in {TABLE_LISTINGS} runs"
            ),
        ))
    }
}

/// One unit of what a settled listing run compares of a run's output
/// ([`compared`]): a printed line, or an element of one of the tool's
/// arrays.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Unit {
    /// One printed line, as [`compared`] keeps it.
    Line(String),
    /// One element of the array at the place `array` among the arrays of
    /// the run's output, as [`compared`] keeps it. `link` holds the
    /// `ifindex` of an element of a link listing that names one as a
    /// number.
    Element {
        array: usize,
        link: Option<u64>,
        element: Value,
    },
}

/// What the later of two runs that agree holds a unit of a run before
/// them by ([`Unit::held`]).
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Held<'u> {
    /// A printed line, by its compared text.
    Line(&'u str),
    /// A link of the array at this place, by its `ifindex`.
    Link(usize, u64),
    /// A name of the link at this `ifindex` of the array at this place:
    /// its `ifname` or one of its `altnames`.
    Name(usize, u64, &'u str),
    /// An element of the array at this place, by its compared value.
    Element(usize, &'u Value),
}

impl Unit {
    /// What a later run holds this unit by: each of the answers, all of
    /// which the later run has to hold. A link's element in the link's
    /// row of the closed form ([`listing::links`]) is held by its
    /// `ifindex` and by each of its names under that index, its `ifname`
    /// and each of its `altnames`: a link's state moves
    /// with no write to a table, the index names the device for as
    /// long as it stands, and a rule keeps selecting a device by the
    /// index that a name of it once resolved to, so a name an earlier run
    /// listed for a link is asked of the later run's link at that index.
    /// A link's element outside that row, as one that names no `ifindex`
    /// as a number, is held whole,
    /// as every other element and every line is.
    pub(super) fn held(&self) -> Vec<Held<'_>> {
        match self {
            Self::Line(line) => vec![Held::Line(line)],
            Self::Element {
                array,
                link: Some(index),
                element,
            } => match listing::links(std::slice::from_ref(element)).as_deref() {
                Ok([link]) => {
                    let names = std::iter::once(link.name).chain(link.altnames.iter().copied());
                    std::iter::once(Held::Link(*array, *index))
                        .chain(names.map(|name| Held::Name(*array, *index, name)))
                        .collect()
                }
                _ => vec![Held::Element(*array, element)],
            },
            Self::Element {
                array,
                link: None,
                element,
            } => vec![Held::Element(*array, element)],
        }
    }
}

/// The units of `elements`, the array at the place `array` of a run's
/// output, which answered `command`: [`compared`] states what each kind
/// of array keeps. A command is told by its first two words.
fn elements(array: usize, command: &str, elements: Vec<Value>) -> impl Iterator<Item = Unit> {
    let mut words = command.split_ascii_whitespace();
    let listed = (words.next(), words.next());
    elements.into_iter().map(move |element| match listed {
        (Some("route"), Some("show")) => Unit::Element {
            array,
            link: None,
            element: still(element),
        },
        (Some("link"), Some("show")) => Unit::Element {
            array,
            link: ifindex(&element),
            element: undetailed(element),
        },
        _ => Unit::Element {
            array,
            link: None,
            element,
        },
    })
}

/// A route's element without what moves with no write to a table: the
/// number of its member `expires`, in the place of which the one value
/// of a number in no plain form stands, and the strings `linkdown` and
/// `dead` of its member `flags` and of the member `flags` of each object
/// of its member `nexthops`. An element that is no object, a member
/// `expires` that is no number, a member `nexthops` that is no array and
/// a next hop that is no object stay as they are.
fn still(route: Value) -> Value {
    let Value::Object(members) = route else {
        return route;
    };
    let hop = |hop: Value| match hop {
        Value::Object(members) => Value::Object(
            (members.into_iter())
                .map(|(name, value)| match name.as_str() {
                    "flags" => (name, unflagged(value)),
                    _ => (name, value),
                })
                .collect(),
        ),
        hop => hop,
    };
    let members = members.into_iter().map(|(name, value)| {
        let value = match (name.as_str(), value) {
            ("expires", Value::Number(_) | Value::OtherNumber) => Value::OtherNumber,
            ("flags", flags) => unflagged(flags),
            ("nexthops", Value::Array(hops)) => Value::Array(hops.into_iter().map(hop).collect()),
            (_, value) => value,
        };
        (name, value)
    });
    Value::Object(members.collect())
}

/// A member `flags` without its strings `linkdown` and `dead`, which
/// follow the state of a device's link. One that is no array, or that
/// holds anything but strings, stays as it is.
fn unflagged(flags: Value) -> Value {
    match flags {
        Value::Array(flags) if (flags.iter()).all(|flag| matches!(flag, Value::String(_))) => {
            let moving = |flag: &Value| matches!(flag, Value::String(word) if word == "linkdown" || word == "dead");
            Value::Array(flags.into_iter().filter(|flag| !moving(flag)).collect())
        }
        flags => flags,
    }
}

/// A link's element without its member `linkinfo`, the details of the
/// device's driver that `ip` prints under `-details`: they hold counts
/// that traffic moves with no write to a table, as the sequence number of
/// an HSR device and the learned entries of a bridge, and no member the
/// binder reads. An element that is no object stays as it is.
fn undetailed(link: Value) -> Value {
    match link {
        Value::Object(members) => Value::Object(
            (members.into_iter())
                .filter(|(name, _)| name != "linkinfo")
                .collect(),
        ),
        link => link,
    }
}

/// The member `ifindex` of a link's element, where it is a number.
fn ifindex(link: &Value) -> Option<u64> {
    let Value::Object(members) = link else {
        return None;
    };
    members.iter().find_map(|(name, value)| match value {
        Value::Number(index) if name == "ifindex" => Some(*index),
        _ => None,
    })
}

/// What a settled listing run compares of one run's output, which answered
/// the commands of `input`, one on a line: the output's units, in their
/// order. An output is read in one of two forms. The count and the kind
/// of the arrays are taken from the lines of `input` as they stand, each
/// line as one command, told by its first two words: a line is read for
/// no comment and no continuation.
///
/// An output that reads as one array for each line of `input`, in the
/// closed form of [`listing`], gives one unit for each element of an
/// array, in its array's place, as the three arrays of a capture's IPv6
/// program do. An element of the array that answers a `route show`
/// command is kept without two things that move with no write to a
/// table: the number of its member `expires`, a count of seconds that
/// falls with the clock alone, and the strings `linkdown` and `dead` of
/// its member `flags` and of the member `flags` of each of its next
/// hops, the objects of its member `nexthops`, which follow the state of
/// a device's link. A
/// member `expires` that is no number and a member `flags` that is no
/// array of strings count as they stand, and so does every other member
/// of a route and of a next hop, and every other string of a `flags`. An element of
/// the array that answers a `link show` command counts without its
/// member `linkinfo` ([`undetailed`]), and
/// carries its `ifindex` where that member is a number: two runs that
/// agree hold the same element for each link, that member apart, and the
/// later of them
/// holds a link of a run before them by that number and by each of its
/// names ([`Unit::held`]), so
/// a link whose state changed since stands, and a link whose `ifindex` the
/// two lack, or a name of which they lack, does not; another device at
/// that index under those names stands for the earlier
/// link as well. An element of every other array, as a rule's, counts whole. In
/// every array a number with a sign, a fraction or an exponent, or past
/// 64 bits, counts as one value wherever it stands, since the closed
/// form reads it as one (`Value::OtherNumber`): its presence counts and
/// its digits do not, and no judgment of
/// the binder reads a number of that form.
///
/// Every other output gives one unit for each of its lines: an output of
/// printed lines, and one that leaves the closed form at any byte or
/// holds another count of arrays than `input` holds lines, as the output
/// of an input with a blank line, a line of a comment alone or a
/// continued line does, so no part
/// of an output is passed over because it could not be read. An output
/// that holds that count of arrays is read by its elements also where a
/// comment stands behind a command on its line. A line whose first
/// word is a priority, decimal digits and a colon, is a rule's. It counts
/// as the run printed it: a rule holds no countdown and no flag of a
/// link, and the name of the device it selects by can spell either flag.
/// Every other line
/// counts as the run printed it but for the count of seconds of
/// a countdown and the two flags of a link's state. `ip` prints a route's
/// expiry behind `expires`, as a count
/// of seconds that falls with the clock alone on a table nothing changed.
/// The count directly behind that word, digits with `sec`
/// behind them and a minus sign ahead of them where `ip` prints one, is
/// left out. `ip` prints the words `linkdown` and `dead` on a route whose
/// device has no carrier or is down: they follow the link's state and no
/// write to the table, and a release reads its routes right behind its own
/// link set up, where the carrier can arrive between two runs. Each whole
/// word `linkdown` or `dead` is left out but the word directly behind
/// `dev`, which is a device's name whatever it spells, a route's own
/// device and a next hop's alike; a word `dev` or `expires` that is such
/// a name opens no name and no count. A word of either spelling behind
/// another attribute, as the name a host's file gives a protocol, a
/// scope, a table or a realm, is left out as a flag is, of both runs
/// alike. Every other byte
/// counts: a count with no `sec` behind it,
/// a word gained or lost, a line's place and each line's end.
pub(super) fn compared(output: &str, input: &str) -> Vec<Unit> {
    let commands: Vec<&str> = input.lines().collect();
    if let Ok(arrays) = listing::arrays_of(output, commands.len()) {
        return (commands.iter().zip(arrays).enumerate())
            .flat_map(|(array, (command, listed))| elements(array, command, listed))
            .collect();
    }
    let line = |line: &str| {
        if (line.split_ascii_whitespace().next()).is_some_and(priority) {
            return line.to_owned();
        }
        let (mut counted, mut named) = (false, false);
        let words = line.split(' ').filter_map(|word| {
            // Whether this word is the name behind `dev`.
            let name = named;
            named = !name && word == "dev";
            if !name && matches!(word, "linkdown" | "dead") {
                return None;
            }
            let seconds = word.strip_suffix("sec").is_some_and(|count| {
                let count = count.strip_prefix('-').unwrap_or(count);
                !count.is_empty() && count.bytes().all(|digit| digit.is_ascii_digit())
            });
            let kept = if counted && seconds { "sec" } else { word };
            counted = !name && word == "expires";
            Some(kept)
        });
        words.collect::<Vec<&str>>().join(" ")
    };
    (output.split('\n'))
        .map(|printed| Unit::Line(line(printed)))
        .collect()
}

impl SysfsKernel {
    /// Starts `program`, found on [`TOOL_PATH`], with `args` and that path
    /// as its whole environment.
    ///
    /// # Errors
    ///
    /// `NotFound` for a program no directory of the path holds as an
    /// executable file, or the spawn error.
    fn spawn(program: &str, args: &[&str]) -> io::Result<Running> {
        Ok(Running::new(Self::command(program, args)?.spawn()?))
    }

    /// Starts `program` as [`spawn`](Self::spawn) does, with the open file
    /// `held` kept open in the program: the program's process holds a
    /// descriptor of that file from its start to its exit, at the number
    /// the caller's descriptor has. No other process the caller starts
    /// takes one: the caller's own descriptor keeps its close-on-exec
    /// flag, which the forked child clears in its own table alone.
    ///
    /// NOT KEPT where the program closes its descriptor of the file ahead
    /// of its exit, where the open file is unlocked ahead of that exit
    /// through any descriptor of it, and where a copy of the
    /// caller's descriptor that carries no close-on-exec flag goes to a
    /// program through another start. The start hands the file over at
    /// the exec and holds no program to it: the program's process has a
    /// descriptor of the file across its exec. What the writer of a
    /// replay's routes owes for that stands at [`Kernel::run_holding`],
    /// and a replay starts no other program through this start.
    /// The close-on-exec flag of the descriptor that the caller hands in,
    /// which the forked child clears in its own table alone, closes that
    /// descriptor at the exec of another process that the caller starts,
    /// and holds no more than that: a copy of the descriptor at another
    /// number, which carries no flag, passes that exec. The
    /// flag closes a descriptor at an exec and at nothing else: a child
    /// that the caller forks and that makes no exec holds the file until
    /// it closes it or ends.
    ///
    /// `held` stands at descriptor 3 or above. The forked child puts the
    /// program's three standard streams at descriptors 0, 1 and 2 ahead of
    /// that clearing, so a file held at one of those numbers would be
    /// closed there, the flag would be cleared on a stream, and the program
    /// would run without the file. Such a `held` is refused ahead of the
    /// program's lookup and of the fork: no program starts.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a `held` at descriptor 0, 1 or 2, in a line that
    /// names this function, the descriptor and the least number it takes.
    /// Otherwise as [`spawn`](Self::spawn); the spawn error carries the
    /// error of the child's `fcntl` where that call fails.
    pub(super) fn spawn_holding(
        program: &str,
        args: &[&str],
        held: BorrowedFd<'_>,
    ) -> io::Result<Running> {
        let held = held.as_raw_fd();
        if held <= libc::STDERR_FILENO {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "SysfsKernel::spawn_holding: the file to hold stands at descriptor {held}, which a \
                     started program's standard streams take: hold it at descriptor 3 or above"
                ),
            ));
        }
        let mut command = Self::command(program, args)?;
        // SAFETY: the closure runs in the forked child, between its fork and its exec, and makes one
        // `fcntl` call, which is async-signal-safe, allocates nothing and takes no lock. `held` is a
        // descriptor the caller's borrow keeps open for this whole call, so the fork copied it and
        // the child's table holds it at that number: the number stands above 2, so no standard
        // stream of the child took its place. `F_SETFD` with 0 clears its close-on-exec flag
        // in the child's table and touches no memory. `last_os_error` reads `errno` and builds its
        // value on the stack.
        unsafe {
            command.pre_exec(move || match libc::fcntl(held, libc::F_SETFD, 0) {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        Ok(Running::new(command.spawn()?))
    }

    /// The command that starts `program`, found on [`TOOL_PATH`], with
    /// `args`, that path as its whole environment and a pipe at each of its
    /// three standard streams.
    ///
    /// # Errors
    ///
    /// `NotFound` for a program no directory of the path holds as an
    /// executable file.
    fn command(program: &str, args: &[&str]) -> io::Result<Command> {
        let path = TOOL_PATH
            .split(':')
            .map(|directory| Path::new(directory).join(program))
            .find(|path| {
                fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.mode() & 0o111 != 0)
            })
            .ok_or(io::ErrorKind::NotFound)?;
        let mut command = Command::new(path);
        command
            .args(args)
            .env_clear()
            .env("PATH", TOOL_PATH)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(command)
    }

    /// Starts `program` as [`spawn`](Self::spawn) does, as a listing run of
    /// the tool runner (`Running::listing`), with `stdout`, where one is
    /// given, in the place of the runner's standard-output bound
    /// (`Running::within`).
    ///
    /// # Errors
    ///
    /// As [`spawn`](Self::spawn).
    fn listing(program: &str, args: &[&str], stdout: Option<usize>) -> io::Result<Running> {
        let running = Self::spawn(program, args)?;
        let running = match stdout {
            Some(stdout) => running.within(stdout),
            None => running,
        };
        Ok(running.listing())
    }
}

impl Kernel for SysfsKernel {
    /// The write opens `path` with `O_NOFOLLOW`, so a symbolic link at the path's last name fails the open
    /// with `ELOOP`.
    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        let mut file = File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        io::Write::write_all(&mut file, value.as_bytes())
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        Ok(Box::new(Self::spawn(program, args)?))
    }

    /// The run stays inside the tool runner's bounds with `stdout` in the
    /// place of their standard-output bound (`Running::within`).
    fn run_within(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        stdout: usize,
    ) -> io::Result<String> {
        let mut running = Self::spawn(program, args)?.within(stdout);
        running.feed(input);
        running.run()
    }

    /// The program is started by [`spawn_holding`](Self::spawn_holding), so
    /// it keeps `held` open until it exits.
    ///
    /// NOT KEPT where the program closes its descriptor of `held` ahead of
    /// its exit, or where the open file is unlocked ahead of that exit
    /// through any descriptor of it: the start hands the file over at
    /// the exec and holds no program to it, so this method needs of
    /// `program` what the trait's method asks. A `held` at descriptor 0, 1
    /// or 2 is refused with no program started.
    fn run_holding(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        held: BorrowedFd<'_>,
    ) -> io::Result<String> {
        let mut running = Self::spawn_holding(program, args, held)?;
        running.feed(input);
        running.run()
    }

    /// The run is a listing run of the tool runner (`Running::listing`),
    /// inside the runner's bounds with `stdout`, where one is given, in the
    /// place of their standard-output bound (`Running::within`).
    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        Ok(Box::new(Self::listing(program, args, stdout)?))
    }

    /// The first run of a program that takes its commands on its standard
    /// input starts here, a listing run of the tool runner inside
    /// the runner's bounds; a program that takes one command a process
    /// ([`one_command_a_process`]) starts no process here. The finish starts
    /// each further run and each process of such a program
    /// (`SettledListing`), and takes the readings of `census` around the
    /// runs. Every run shares the deadline a process started here has.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        let started = Instant::now();
        let first = match one_command_a_process(args) {
            true => None,
            false => Some(Self::listing(program, args, None)?),
        };
        Ok(Box::new(SettledListing {
            deadline: (first.as_ref()).map_or(started + LIMITS.total, Running::deadline),
            first,
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            input: String::new(),
            census,
            ahead: None,
        }))
    }

    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        let length = libc::socklen_t::try_from(netdev.len()).map_err(io::Error::other)?;
        // SAFETY: the option value is `netdev`'s bytes, valid for `length`
        // bytes for the call's duration, on a descriptor `socket` owns.
        let bound = unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_BINDTODEVICE,
                netdev.as_ptr().cast(),
                length,
            )
        };
        if bound != 0 {
            return Err(io::Error::last_os_error());
        }
        socket.send_to(&[], (hop, DISCARD)).map(drop)
    }

    /// Waits in `poll(2)` with no descriptor until `interval` has passed
    /// (`tool::idle`), on no path through the standard library's sleep,
    /// which panics where the host's system call policy answers its call
    /// with an error. A `poll` that fails ends the wait ahead of its
    /// interval, with no further `poll` and no panic: the lookups of a
    /// restore then follow one another with no wait between them, inside
    /// their count, and a run with an instant fails with no input given
    /// (`finish_at`).
    fn settle(&self, interval: Duration) {
        let _ended = idle(interval);
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn open_group(&self, path: &Path) -> io::Result<File> {
        File::options().read(true).write(true).open(path)
    }

    fn group_status(&self, group: &File) -> io::Result<u32> {
        super::group::status(group)
    }

    fn open_device(&self, node: &Path, claim: bool) -> io::Result<File> {
        let exclusive = if claim { libc::O_EXCL } else { 0 };
        File::options()
            .read(true)
            .custom_flags(exclusive | libc::O_NONBLOCK)
            .open(node)
    }

    fn device_geometry(&self, device: &File) -> io::Result<(u32, u64)> {
        super::count::geometry(device)
    }

    fn block_size(&self, device: &File) -> io::Result<u32> {
        super::count::soft_size(device)
    }

    fn set_block_size(&self, device: &File, size: u32) -> io::Result<()> {
        super::count::set_soft_size(device, size)
    }

    fn sync_device(&self, device: &File) -> io::Result<()> {
        device.sync_all()
    }
}

/// The read size of [`Host::stream`]: its stack buffer holds this many bytes
/// of the file at once, whatever the file's size.
pub(crate) const CHUNK: usize = 16 * 1024;

const ID_BYTES: u64 = 4096;

/// [`Host::attribute`] counts the final newline toward the size limit.
pub(super) const ATTRIBUTE_BYTES: u64 = 64 << 10;

pub(crate) const MOUNT_TABLE_BYTES: u64 = 64 << 20;

pub(crate) const STATUS_BYTES: u64 = 1 << 20;

/// The mark of one kernel device object: what a bind records of the instance it bound, and what a host shows of
/// the function that stands at an address. It is opaque: two marks are equal or they are not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanceMark(u64);

impl InstanceMark {
    pub(crate) const fn of(mark: u64) -> Self {
        Self(mark)
    }

    pub(crate) const fn number(self) -> u64 {
        self.0
    }
}

/// The file of a test host's function directory that holds the function's mark.
#[cfg(test)]
pub(crate) const INSTANCE_MARK: &str = "instance_mark";

/// Where the host's kernel state is read: the sysfs, procfs and device roots.
#[derive(Debug, Clone)]
pub struct Host {
    /// The filesystem root that absolute host paths, such as `/boot`, resolve under.
    pub root: PathBuf,
    pub sys: PathBuf,
    pub proc: PathBuf,
    pub dev: PathBuf,
    /// The controller identity a test's host accepts in place of an EBS
    /// volume's; one value governs both resolution and release.
    #[cfg(test)]
    pub(crate) controller: ControllerIdentity,
    /// Whether a test's device nodes are regular files. The exclusive claim
    /// then also accepts a regular-file descriptor whose filesystem and inode
    /// match the resolved node and whose filesystem device number is the
    /// namespace's sysfs `dev`.
    #[cfg(test)]
    pub(crate) file_nodes: bool,
    #[cfg(test)]
    pub(crate) unwatched: bool,
}

impl Host {
    /// The running host's roots.
    pub fn system() -> Self {
        Self {
            root: "/".into(),
            sys: "/sys".into(),
            proc: "/proc".into(),
            dev: "/dev".into(),
            #[cfg(test)]
            controller: ControllerIdentity::EBS,
            #[cfg(test)]
            file_nodes: false,
            #[cfg(test)]
            unwatched: false,
        }
    }

    /// Resolution and release both check controller identity against
    /// [`IDENTITIES`].
    #[cfg(not(test))]
    pub(crate) fn identity_rows(&self) -> [IdentityRow; IDENTITIES.len()] {
        IDENTITIES
    }

    /// Resolution and release both check controller identity against
    /// [`IDENTITIES`], with this test host's identity in each row that
    /// names [`ControllerIdentity::EBS`].
    #[cfg(test)]
    pub(crate) fn identity_rows(&self) -> [IdentityRow; IDENTITIES.len()] {
        IDENTITIES.map(|row| IdentityRow {
            identity: if row.identity == ControllerIdentity::EBS {
                self.controller
            } else {
                row.identity
            },
            ..row
        })
    }

    /// This host, accepting `controller` in place of an EBS volume's
    /// controller.
    #[cfg(test)]
    pub(crate) fn expecting(self, controller: ControllerIdentity) -> Self {
        Self { controller, ..self }
    }

    /// `stream` reads the file at `path` in one pass, handing `sink` each
    /// piece of at most [`CHUNK`] bytes in file order and retrying a read the
    /// kernel interrupts; `None` when opening or a read fails, after `sink`
    /// has seen every earlier piece.
    pub(crate) fn stream(path: &Path, sink: impl FnMut(&[u8])) -> Option<()> {
        Self::drain(File::open(path).ok()?, sink).ok()
    }

    pub(crate) fn stream_regular(path: &Path, sink: impl FnMut(&[u8])) -> Option<()> {
        Self::drain(Self::regular(path).ok()?, sink).ok()
    }

    /// `drain` reads `file` from its offset to its end in one pass, handing `sink` each piece of at most
    /// [`CHUNK`] bytes in order and retrying a read the kernel interrupts.
    ///
    /// # Errors
    ///
    /// The error of the read that failed, after `sink` has seen every earlier piece.
    pub(crate) fn drain(mut file: File, mut sink: impl FnMut(&[u8])) -> io::Result<()> {
        let mut buffer = [0u8; CHUNK];
        loop {
            match file.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(n) => sink(&buffer[..n]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// `read` returns the file's trimmed text, or `None` for an unreadable
    /// file or bytes outside UTF-8.
    pub(crate) fn read(path: &Path) -> Option<String> {
        let mut bytes = Vec::new();
        Self::stream(path, |chunk| bytes.extend_from_slice(chunk))?;
        Some(String::from_utf8(bytes).ok()?.trim().to_owned())
    }

    /// The UTF-8 text of `source` when it holds at most `limit` bytes. The read takes one byte beyond `limit` to tell
    /// an exact fit from a longer source, so a file that never ends costs `limit + 1` bytes.
    pub(crate) fn bounded(source: impl Read, limit: u64) -> Option<String> {
        Self::fitting(source, limit).ok()?
    }

    /// `bytes_within` returns `Ok(None)` when the bounded read succeeds and yields more than `limit` bytes.
    pub(crate) fn bytes_within(source: impl Read, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let mut bytes = Vec::new();
        source
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)?;
        let fits = u64::try_from(bytes.len()).is_ok_and(|len| len <= limit);
        Ok(fits.then_some(bytes))
    }

    pub(crate) fn bytes_of(path: &Path, limit: u64) -> Option<Vec<u8>> {
        Self::bytes_within(Self::regular(path).ok()?, limit).ok()?
    }

    /// `status_field` accepts arbitrary bytes outside the first matching line and requires UTF-8 only for that
    /// line's value.
    pub(crate) fn status_field<'s>(status: &'s [u8], prefix: &str) -> Option<&'s str> {
        status
            .split(|&byte| byte == b'\n')
            .find_map(|line| line.strip_prefix(prefix.as_bytes()))
            .and_then(|value| std::str::from_utf8(value).ok())
    }

    /// `fitting` returns `Ok(None)` when the bounded read succeeds and yields more than `limit` bytes. I/O and UTF-8
    /// errors propagate as `Err`.
    pub(crate) fn fitting(source: impl Read, limit: u64) -> io::Result<Option<String>> {
        let Some(bytes) = Self::bytes_within(source, limit)? else {
            return Ok(None);
        };
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    /// `escaped` preserves valid UTF-8 and encodes each remaining byte as a three-digit octal escape (`\ooo`).
    pub(crate) fn escaped(bytes: Vec<u8>) -> String {
        String::from_utf8(bytes).unwrap_or_else(|outside| {
            let bytes = outside.as_bytes();
            let mut text = String::with_capacity(bytes.len());
            for chunk in bytes.utf8_chunks() {
                text.push_str(chunk.valid());
                for byte in chunk.invalid() {
                    text.push('\\');
                    text.extend([6, 3, 0].map(|shift| char::from(b'0' + (byte >> shift & 7))));
                }
            }
            text
        })
    }

    /// Opens the regular file at `path` for a bounded read. `O_NONBLOCK` makes the open of a FIFO with no writer
    /// return at once. `regular` checks the type through the descriptor it returns, so replacing `path` after the
    /// open cannot change which file the caller reads.
    ///
    /// # Errors
    ///
    /// `regular` propagates errors from `open` and `metadata`. It returns `InvalidInput` for a FIFO, a directory or
    /// a device node.
    pub(crate) fn regular(path: &Path) -> io::Result<File> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        if file.metadata()?.is_file() {
            Ok(file)
        } else {
            Err(io::Error::from(io::ErrorKind::InvalidInput))
        }
    }

    /// `read_within` returns `None` when the file at `path` holds more than `limit` bytes.
    pub(crate) fn read_within(path: &Path, limit: u64) -> Option<String> {
        Some(
            Self::bounded(Self::regular(path).ok()?, limit)?
                .trim()
                .to_owned(),
        )
    }

    /// Reads the kernel attribute at `path` and removes one final newline,
    /// the one the kernel appends. Every other byte, edge whitespace
    /// included, is part of the value. `None` for an unreadable file, a
    /// file of more than [`ATTRIBUTE_BYTES`] bytes or bytes outside UTF-8.
    pub(super) fn attribute(path: &Path) -> Option<String> {
        Self::attribute_in(File::open(path).ok()?)
    }

    /// As [`attribute`](Self::attribute), of a file that is open.
    pub(super) fn attribute_in(file: File) -> Option<String> {
        let mut text = Self::bounded(file, ATTRIBUTE_BYTES)?;
        if text.ends_with('\n') {
            text.pop();
        }
        Some(text)
    }

    /// The instance ID and boot ID of the running host. `instance_and_boot` returns `None` if either ID file exceeds
    /// `ID_BYTES` bytes.
    pub fn instance_and_boot(&self) -> Option<(String, String)> {
        self.instance_and_boot_by(|entry| Self::read_within(entry, ID_BYTES).ok_or(()))
            .ok()
    }

    /// The instance ID and boot ID a bind or a release stamps and compares
    /// its record by, and a start compares the record with: each is the
    /// kernel's text only where no mount covers it, by the calling thread's
    /// mount table. `None` where either file cannot be read, exceeds
    /// `ID_BYTES` bytes or stands under a mount, and where the mount table
    /// cannot be read or fails its check.
    pub fn shown_instance_and_boot(&self) -> Option<(String, String)> {
        self.read_instance_and_boot().ok()
    }

    pub(crate) fn read_instance_and_boot(&self) -> Result<(String, String), String> {
        self.instance_and_boot_by(|entry| {
            (self.shown_text(entry, ID_BYTES))
                .map_err(|error| format!("{}: {error}", entry.display()))
        })
    }

    pub fn shown_instance(&self) -> Option<String> {
        let entry = self.sys.join("devices/virtual/dmi/id/board_asset_tag");
        self.shown_text(&entry, ID_BYTES).ok()
    }

    fn instance_and_boot_by<E>(
        &self,
        read: impl Fn(&Path) -> Result<String, E>,
    ) -> Result<(String, String), E> {
        Ok((
            read(&self.sys.join("devices/virtual/dmi/id/board_asset_tag"))?,
            read(&self.proc.join("sys/kernel/random/boot_id"))?,
        ))
    }

    /// `meminfo_bytes` returns the value of the `name` field of a procfs `meminfo` text, in bytes. The kernel
    /// writes a field as `<name>:`, spaces, a decimal count of kibibytes and ` kB`. `meminfo_bytes` returns
    /// `None` when zero or several lines carry the name, when the line has another form, and when the bytes
    /// exceed `u64`.
    pub(crate) fn meminfo_bytes(meminfo: &str, name: &str) -> Option<u64> {
        let mut values = meminfo
            .lines()
            .filter_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
        let (value, None) = (values.next()?, values.next()) else {
            return None;
        };
        let count = value.strip_suffix(" kB")?.trim_start_matches(' ');
        if count.is_empty() || !count.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        count.parse::<u64>().ok()?.checked_mul(1024)
    }

    /// `available_memory` returns `MemAvailable` in bytes from a procfs `meminfo` entry of at most
    /// [`STATUS_BYTES`] bytes. Each call reports an estimate at the time of the read; available memory can
    /// change before allocation.
    ///
    /// # Errors
    ///
    /// `available_memory` propagates open and read errors. `available_memory` returns `InvalidData` when the
    /// text exceeds the bound or causes [`meminfo_bytes`](Self::meminfo_bytes) to return `None` for
    /// `MemAvailable`.
    pub fn available_memory(&self) -> io::Result<u64> {
        self.meminfo_field("MemAvailable")
    }

    /// `total_memory` returns the `MemTotal` field of `meminfo` in bytes.
    ///
    /// # Errors
    ///
    /// `total_memory` propagates open and read errors. It returns `InvalidData` when the text exceeds
    /// [`STATUS_BYTES`] bytes or holds no single well-formed `MemTotal` line.
    pub fn total_memory(&self) -> io::Result<u64> {
        self.meminfo_field("MemTotal")
    }

    /// `contiguous_memory` returns the kernel's contiguous memory areas (CMA) together, in bytes: the `CmaTotal`
    /// field of `meminfo`, and 0 where the whole text holds no line of the areas, whose names start with `Cma`, as
    /// under a kernel built without them. The kernel writes `Hugepagesize` behind those lines, so a text that ends
    /// ahead of their place shows no absence.
    ///
    /// # Errors
    ///
    /// `contiguous_memory` returns an error of kind `Other` where a mount covers `meminfo`, where the record of
    /// the `proc` it stands in names `subset=`, under which `Host::shown` passes no path below `proc`, or where
    /// the mount table cannot be read or fails its check. It propagates open and read errors of `meminfo`, and
    /// returns
    /// `InvalidData` when the text exceeds [`STATUS_BYTES`] bytes, when it holds a line of the areas and no single
    /// well-formed `CmaTotal` line, and when it holds neither a line of the areas nor a single well-formed
    /// `Hugepagesize` line.
    pub(crate) fn contiguous_memory(&self) -> io::Result<u64> {
        self.kernel(&self.proc.join("meminfo"))?;
        let text = self.meminfo()?;
        if text.lines().any(|line| line.starts_with("Cma")) {
            return Self::field_of(&text, "CmaTotal");
        }
        Self::field_of(&text, "Hugepagesize").map(|_| 0)
    }

    /// Whether the kernel offlines a page with many corrected memory errors by itself, which moves what the page
    /// holds: the switch `vm.enable_soft_offline`, 1 or 0. `None` where the kernel does so and has no such
    /// switch: it has `vm.memory_failure_recovery`, which every kernel built with the handling of memory
    /// failures has. A kernel with neither file is built without that handling and offlines no page, which reads
    /// `Some(false)`.
    ///
    /// # Errors
    ///
    /// `soft_offline` returns an error of kind `Other` where a mount covers either file it asks for, where the
    /// record of the `proc` they stand in names `subset=`, under which `Host::shown` passes no path below `proc`,
    /// one the mount shows as one it lacks, or where the mount table cannot be read or fails its check, and
    /// `InvalidData` for a switch that reads neither 0 nor 1. It propagates every other open or read error but the
    /// absence of a file.
    pub(crate) fn soft_offline(&self) -> io::Result<Option<bool>> {
        let setting = |name: &str| {
            let entry = self.proc.join("sys/vm").join(name);
            // An absent entry is the kernel's own absence only where no mount covers its place.
            self.kernel(&entry)?;
            match self.shown_text(&entry, ATTRIBUTE_BYTES) {
                Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(None),
                text => text.map(Some),
            }
        };
        match setting("enable_soft_offline")?.as_deref() {
            Some("0") => Ok(Some(false)),
            Some("1") => Ok(Some(true)),
            Some(_) => Err(io::ErrorKind::InvalidData.into()),
            None if setting("memory_failure_recovery")?.is_some() => Ok(None),
            None => Ok(Some(false)),
        }
    }

    fn meminfo_field(&self, name: &str) -> io::Result<u64> {
        Self::field_of(&self.meminfo()?, name)
    }

    fn meminfo(&self) -> io::Result<String> {
        Self::fitting(Self::regular(&self.proc.join("meminfo"))?, STATUS_BYTES)?.ok_or_else(|| {
            let long = format!("meminfo holds more than {STATUS_BYTES} bytes");
            io::Error::new(io::ErrorKind::InvalidData, long)
        })
    }

    fn field_of(meminfo: &str, name: &str) -> io::Result<u64> {
        Self::meminfo_bytes(meminfo, name).ok_or_else(|| {
            let unread = format!("meminfo holds no single well-formed {name} line");
            io::Error::new(io::ErrorKind::InvalidData, unread)
        })
    }

    /// The host path of `absolute` under [`root`](Self::root).
    pub(crate) fn under_root(&self, absolute: &Path) -> PathBuf {
        self.root
            .join(absolute.strip_prefix("/").unwrap_or(absolute))
    }

    /// `proc_mounts` returns each `proc` mount point in the calling thread's mount table as a host path
    /// under [`root`](Self::root).
    ///
    /// # Errors
    ///
    /// `proc_mounts` propagates the mount table's read error. It returns `InvalidData` for any record
    /// that the table parser, `records`, rejects, of any file system type.
    pub(crate) fn proc_mounts(&self) -> io::Result<Vec<PathBuf>> {
        let mut mounts = Vec::new();
        for record in super::identity::records(&self.mount_table()?) {
            let record = record.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
            if record.kind != "proc" {
                continue;
            }
            let at = super::identity::unescaped(record.at)
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
            mounts.push(self.under_root(&at));
        }
        Ok(mounts)
    }

    pub(crate) fn pci(&self, bdf: &str) -> PathBuf {
        self.sys.join("bus/pci/devices").join(bdf)
    }

    /// The `bind` file of PCI driver `driver`.
    pub(crate) fn bind_file(&self, driver: &str) -> PathBuf {
        self.sys.join("bus/pci/drivers").join(driver).join("bind")
    }

    /// The `unbind` file of PCI driver `driver`. The kernel refuses a device
    /// written there with `ENODEV` unless `driver` holds it as the write
    /// arrives. It checks the driver before it takes the device's lock and
    /// then detaches whichever driver holds the device, so a move that
    /// completes while the write waits for that lock is detached too.
    pub(crate) fn unbind_file(&self, driver: &str) -> PathBuf {
        self.sys.join("bus/pci/drivers").join(driver).join("unbind")
    }

    /// The PCI vendor and device IDs of `bdf`; `None` when either is
    /// unreadable, malformed or under a mount that
    /// [covers](Self::kernel) it.
    pub(crate) fn pci_id(&self, bdf: &str) -> Option<(u16, u16)> {
        let hex = |file| {
            let attribute = self.pci(bdf).join(file);
            let text = Self::read_within(self.kernel(&attribute).ok()?, ATTRIBUTE_BYTES)?;
            u16::from_str_radix(text.strip_prefix("0x")?, 16).ok()
        };
        Some((hex("vendor")?, hex("device")?))
    }

    /// Attach compares the sysfs directory's inode number with the mark recorded at bind time to check that
    /// `bdf` still identifies the bound device instance.
    #[cfg(not(test))]
    pub fn instance_mark(&self, bdf: &str) -> Option<InstanceMark> {
        self.function_inode(bdf).map(InstanceMark)
    }

    /// `function_inode` returns the inode number of the directory that `bus/pci/devices/<bdf>` leads to, and
    /// `None` when a mount [covers](Self::kernel) the entry, when its metadata cannot be read, or when it leads
    /// to something other than a directory.
    pub(crate) fn function_inode(&self, bdf: &str) -> Option<u64> {
        use std::os::unix::fs::MetadataExt;
        let function = self.held(&self.pci(bdf)).ok()?.metadata().ok()?;
        function.is_dir().then(|| function.ino())
    }

    #[cfg(not(test))]
    pub(crate) fn held_mark(function: &HeldDirectory) -> Option<InstanceMark> {
        let held = function.metadata().ok()?;
        held.is_dir().then(|| InstanceMark(held.ino()))
    }

    #[cfg(test)]
    pub(crate) fn held_mark(function: &HeldDirectory) -> Option<InstanceMark> {
        match function.regular(std::ffi::OsStr::new(INSTANCE_MARK), false) {
            Ok(mark) => Self::fitting(mark, ID_BYTES).ok()??.trim().parse().ok(),
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {
                let held = function.metadata().ok()?;
                held.is_dir().then(|| held.ino())
            }
            Err(_) => None,
        }
        .map(InstanceMark)
    }

    #[cfg(test)]
    pub fn instance_mark(&self, bdf: &str) -> Option<InstanceMark> {
        match self.kernel_text(&self.pci(bdf).join(INSTANCE_MARK)) {
            Some(mark) => mark.parse().ok().map(InstanceMark),
            None => self.function_inode(bdf).map(InstanceMark),
        }
    }

    /// The network devices whose MAC is `mac`, from a listing of the class
    /// in which every device was read under its listed name. An entry that
    /// is no directory, as the bonding driver's `bonding_masters` file is,
    /// is no device and is left out.
    ///
    /// One listing does not show the class: a device renamed while the
    /// directory is read may be returned under neither name, and a device
    /// renamed after it may leave its listed name to another device or to
    /// none, and either may carry `mac` under a name the listing does not
    /// hold. The class is therefore listed until two successive listings
    /// agree on every name and on what was read beneath it. A listed name
    /// with no `address` beneath it in both is no device and is left out.
    ///
    /// # Errors
    ///
    /// The error of the mount table, of the listing, of an entry of it, or
    /// of reading a device's `address`, a [covered](Self::shown) one
    /// included: a device that cannot be read may carry `mac`, so the list
    /// would not show the match unique. `NotFound` when each of
    /// [`NETDEV_LISTINGS`] listings differed from the listing before.
    /// `InvalidData` for a device that
    /// carries `mac` under a name outside UTF-8: the list cannot hold that
    /// name, and leaving the device out would show another device's match
    /// unique.
    pub(crate) fn netdevs_with_mac(&self, mac: [u8; 6]) -> io::Result<Vec<String>> {
        let mut before = None;
        for _ in 0..NETDEV_LISTINGS {
            let (found, listed) = self.listed_netdevs_with_mac(mac)?;
            if before.as_ref() == Some(&listed) {
                return Ok(found);
            }
            before = Some(listed);
        }
        Err(io::Error::from(io::ErrorKind::NotFound))
    }

    /// One listing of `class/net` with the read of each entry's `address`,
    /// for [`netdevs_with_mac`](Self::netdevs_with_mac): the devices whose
    /// MAC is `mac`, and every listed name that may be a device with its
    /// `address`, `None` where it has none, in sorted order.
    fn listed_netdevs_with_mac(&self, mac: [u8; 6]) -> io::Result<(Vec<String>, Listing)> {
        let (mut found, mut listed) = (Vec::new(), Vec::new());
        let text = self.mount_table()?;
        let mounts = Mounts::of(&text, self)?;
        let class = self.sys.join("class/net");
        let held = HeldDirectory::duplicate(self.held(&class)?.as_fd())?;
        let mut entry = |name: OsString| {
            let address = class.join(&name).join("address");
            let address = match self.shown(&mounts, &address).and_then(fs::read_to_string) {
                Ok(address) => address,
                Err(error) if error.kind() == io::ErrorKind::NotADirectory => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    listed.push((name, None));
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            if super::eni::parse_mac(&address) == Some(mac) {
                let name = name
                    .clone()
                    .into_string()
                    .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
                found.push(name);
            }
            listed.push((name, Some(address)));
            Ok(())
        };
        let mut read = Ok(());
        held.names_where(|name| {
            if read.is_ok() {
                read = entry(OsString::from_vec(name.to_vec()));
            }
            false
        })?;
        read?;
        listed.sort_unstable();
        Ok((found, listed))
    }

    /// What `read` reads of `attribute` of the device named `netdev`, when
    /// that device sits on PCI function `bdf`; `None` when it sits on
    /// another function, its directory or function cannot be read, or a
    /// mount [covers](Self::shown) the attribute or the function link.
    ///
    /// A name can pass from one device to another between two reads under
    /// it. The attribute and the function are therefore read through one
    /// open directory of the device, which stays that device's directory
    /// under any name, so both are the same device's. `read` takes the
    /// attribute's path, which the kernel resolves through that open
    /// directory itself.
    fn netdev_on<T>(
        &self,
        netdev: &str,
        bdf: &str,
        attribute: &str,
        read: impl FnOnce(&Path) -> Option<T>,
    ) -> Option<T> {
        // The device's directory is the kernel's own, and so are the two
        // entries read through it, only where no mount covers them.
        let named = self.sys.join("class/net").join(netdev);
        let text = self.mount_table().ok()?;
        let mounts = Mounts::of(&text, self).ok()?;
        for entry in [attribute, "device"] {
            self.shown(&mounts, &named.join(entry)).ok()?;
        }
        let device = File::open(named).ok()?;
        let held = PathBuf::from(format!("/proc/thread-self/fd/{}", device.as_raw_fd()));
        let found = read(&held.join(attribute))?;
        let function = fs::read_link(held.join("device")).ok()?;
        (function.file_name()?.to_str()? == bdf).then_some(found)
    }

    /// The interface index of the device named `netdev`, which the kernel
    /// keeps for a device across its renames, when that device sits on PCI
    /// function `bdf`, both read from one device as
    /// [`netdev_on`](Self::netdev_on) reads them; `None` when it sits on
    /// another function or either cannot be read.
    pub(crate) fn netdev_index_on(&self, netdev: &str, bdf: &str) -> Option<u32> {
        self.netdev_on(netdev, bdf, "ifindex", |index| {
            Self::read(index)?.parse().ok()
        })
    }

    /// Whether the device named `netdev` carries `mac` and sits on PCI
    /// function `bdf` now, both read from one device as
    /// [`netdev_on`](Self::netdev_on) reads them. An unreadable or
    /// malformed `address` reads as another MAC.
    pub(crate) fn netdev_carries_on(&self, netdev: &str, mac: [u8; 6], bdf: &str) -> bool {
        self.netdev_on(netdev, bdf, "address", |address| {
            Self::read(address).and_then(|address| super::eni::parse_mac(&address))
        }) == Some(mac)
    }

    /// The PCI function the device named `netdev` sits on; `None` when its
    /// function link cannot be resolved or a mount [covers](Self::kernel)
    /// it.
    pub(crate) fn netdev_function(&self, netdev: &str) -> Option<String> {
        let device = self.sys.join("class/net").join(netdev).join("device");
        let device = (self.kernel(&device).and_then(fs::canonicalize)).ok()?;
        Some(device.file_name()?.to_str()?.to_owned())
    }

    /// Whether this process runs in the initial PID namespace, where its
    /// process table lists every process on the host. The kernel gives the
    /// initial namespace's `ns/pid` file the fixed inode `PROC_PID_INIT_INO`;
    /// every other PID namespace has an ordinary one.
    ///
    /// # Errors
    ///
    /// The error from reading the namespace file's metadata.
    pub fn in_initial_pid_namespace(&self) -> std::io::Result<bool> {
        use std::os::unix::fs::MetadataExt;
        const PROC_PID_INIT_INO: u64 = 0xEFFF_FFFC;
        Ok(fs::metadata(self.proc.join("self/ns/pid"))?.ino() == PROC_PID_INIT_INO)
    }

    /// Whether the kernel's IOMMU class lists a guest IOMMU unit:
    /// `Some(false)` for an empty or absent class, `None` when the class
    /// cannot be read or a mount [covers](Self::kernel) it.
    pub(crate) fn guest_iommu(&self) -> Option<bool> {
        match self.shown_names(&self.sys.join("class/iommu")) {
            Ok(units) => Some(!units.is_empty()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }

    /// The driver `bdf` is bound to, if any; `None` as well when its
    /// `driver` link cannot be read or names a driver outside UTF-8, which
    /// only a comparison against a known driver may treat as absent.
    pub(crate) fn driver(&self, bdf: &str) -> Option<String> {
        self.driver_link(bdf).flatten()
    }

    /// The driver `bdf` is bound to: `Some(None)` for none, when its
    /// `driver` link is absent, and `None` when the link cannot be read, a
    /// mount [covers](Self::kernel) it, or it names a driver outside UTF-8.
    pub(crate) fn driver_link(&self, bdf: &str) -> Option<Option<String>> {
        let text = self.mount_table().ok()?;
        self.driver_link_in(&Mounts::of(&text, self).ok()?, bdf)
    }

    /// As [`driver_link`](Self::driver_link), judged by `mounts`, the mount
    /// table the caller's check holds. The link's directory is held under a
    /// table read behind its lookup.
    pub(super) fn driver_link_in(&self, mounts: &Mounts<'_>, bdf: &str) -> Option<Option<String>> {
        let link = self.pci(bdf).join("driver");
        match self.shown_target(mounts, &link) {
            Ok(link) => Some(Some(link.file_name()?.to_str()?.to_owned())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(None),
            Err(_) => None,
        }
    }

    /// The `driver_override` of `bdf`: `Some(None)` for none, which the
    /// kernel writes as `(null)`, and `None` when the attribute is
    /// unreadable, a mount [covers](Self::kernel) it, or its text, up to the one newline the kernel appends, begins or ends
    /// with whitespace. The kernel keeps an override byte for byte and
    /// matches it whole against a driver's name, so the trimmed text would
    /// name another override than the one the device holds.
    pub(crate) fn driver_override(&self, bdf: &str) -> Option<Option<String>> {
        let path = self.pci(bdf).join("driver_override");
        let value = Self::attribute(self.kernel(&path).ok()?)?;
        if value != value.trim() {
            return None;
        }
        Some(Some(value).filter(|value| value != "(null)" && !value.is_empty()))
    }
}

/// The `ip -batch` input that runs each of `commands` on its own line, or
/// `None` when `commands` contains an empty word, a word holding
/// whitespace, `#` (starts a comment), a NUL (ends the line `ip` reads,
/// which drops the rest of the command) or `\`, or a word opening with a
/// quote. `ip` joins a line that ends in a backslash to the next; every word
/// here ends with a space, so no word's backslash ends a line, and the
/// refusal of `\` is wider than the join.
pub(crate) fn batch<'w, C>(commands: impl IntoIterator<Item = C>) -> Option<String>
where
    C: IntoIterator<Item = &'w str>,
{
    let mut input = String::new();
    for command in commands {
        for word in command {
            let special = |c: char| c == '#' || c == '\\' || c == '\0' || c.is_whitespace();
            if word.is_empty() || word.contains(special) || word.starts_with(['"', '\'']) {
                return None;
            }
            input.push_str(word);
            input.push(' ');
        }
        input.push('\n');
    }
    Some(input)
}

/// Whether an `ip` process that has read `read`, the commands of its batch
/// so far, would resolve a word of `command` to another value than the word
/// names.
///
/// `ip` resolves a route's protocol, scope, realm and type of service
/// through one name file each, and keeps per file the last name it resolved
/// beside one result slot. A name equal to the kept name returns the slot
/// without a lookup, and a number is parsed into the slot while the kept
/// name stays, so a name read again after a number returns that number. The
/// state lasts for the process.
///
/// The test errs toward `true`. It takes the word after every word spelled
/// as one of a file's keywords as resolved through that file, whether or
/// not `ip` reads that position as the attribute, and takes a word that
/// opens with a digit or a sign as a number. It takes a realm's word apart
/// at its first `/`, where `ip` reads a pair of realms and resolves each
/// side in turn, and the word of every other file whole, as `ip` resolves
/// it: a name that holds `/` is one name there. A type of service is a
/// number as well where its word is hexadecimal digits alone, as `c` or
/// `a0`: `ip` reads a type of service no name matches in base 16, with or
/// without `0x`, where it reads the other three in the base their first
/// characters give.
pub(crate) fn rereads_name_after_number(read: &[Vec<&str>], command: &[&str]) -> bool {
    const FILES: [&[&str]; 4] = [
        &["proto", "protocol"],
        &["scope"],
        &["realm", "realms"],
        &["tos", "dsfield", "tc"],
    ];
    fn resolved<'w>(command: &[&'w str], keywords: &[&str]) -> Vec<&'w str> {
        let sides = if keywords.contains(&"realm") { 2 } else { 1 };
        command
            .windows(2)
            .filter(|pair| keywords.contains(&pair[0]))
            .flat_map(|pair| pair[1].splitn(sides, '/'))
            .collect()
    }
    FILES.iter().any(|keywords| {
        let hexadecimal = keywords.contains(&"tos");
        let numbered = |word: &str| {
            word.starts_with(|c: char| c.is_ascii_digit() || c == '+' || c == '-')
                || (hexadecimal && word.bytes().all(|digit| digit.is_ascii_hexdigit()))
        };
        let mut seen: Vec<&str> = read
            .iter()
            .flat_map(|earlier| resolved(earlier, keywords))
            .collect();
        resolved(command, keywords).into_iter().any(|word| {
            let reread = seen
                .iter()
                .position(|earlier| *earlier == word)
                .is_some_and(|first| {
                    seen[first + 1..]
                        .iter()
                        .any(|between| *between != word && numbered(between))
                });
            seen.push(word);
            reread
        })
    })
}

/// The device number a sysfs `dev` attribute states as `major:minor`, or
/// `None` when either part is missing or not a decimal `u32`.
pub(super) fn device_number(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.trim().split_once(':')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// The serial EBS reports for `volume`: `vol-0123` and `vol0123` both name
/// the controller whose serial reads `vol0123`. `serial_of` returns `Some`
/// for `vol-` or `vol` followed by one or more ASCII hexadecimal digits, and
/// `None` for all other inputs.
pub fn serial_of(volume: &str) -> Option<String> {
    let digits = volume
        .strip_prefix("vol-")
        .or_else(|| volume.strip_prefix("vol"))?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| format!("vol{digits}"))
}

/// Whether `text` is a volume ID: `vol-` or `vol` followed by hexadecimal
/// digits, the grammar [`Host::resolve`] requires.
pub fn is_volume_id(text: &str) -> bool {
    serial_of(text).is_some()
}

/// Whether `text`, with either the `vol` or `vol-` prefix, names a volume
/// [`is_volume`](crate::failover::identity::is_volume) accepts in its
/// `vol-` form.
pub fn is_cache_volume(text: &str) -> bool {
    volume_id_of(text).is_some_and(|name| crate::failover::identity::is_volume(&name))
}

/// The volume ID's `vol-` form.
pub(crate) fn volume_id_of(volume: &str) -> Option<String> {
    serial_of(volume).map(|serial| format!("vol-{}", &serial["vol".len()..]))
}

#[cfg(test)]
#[path = "host_batch_tests.rs"]
mod batch_tests;
