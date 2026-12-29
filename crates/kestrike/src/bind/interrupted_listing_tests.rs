//! A listing beside which `ip` writes to its standard error is a failed
//! read.
//!
//! Where the kernel flags a reply of a listing as interrupted, `ip` prints
//! [`DUMP_INTERRUPTED`] on its standard error and ends with status 0, and
//! the listing may lack an entry that stood throughout; where a reply
//! reaches it cut short it prints [`TRUNCATED`] and reads on. The binder
//! judges
//! no such listing: the replay of a release that read it fails at its
//! `network` step, ahead of the commands that would rest on the listing,
//! and a bind refuses. A release whose replay failed replays again, with
//! listings of its own, only where the returned ENI's name changed
//! meanwhile; in these cases it did not, and the release fails with the
//! record kept. Any other text on standard error beside status 0 fails a
//! listing run the same way, and a run beside an empty standard error is
//! the control.
//!
//! Each case runs the binder over the fake kernel, with the listing runs
//! the case names going through the tool runner itself: a stand-in tool,
//! started through [`SysfsKernel`] as a listing run, prints the fake host's
//! listing on its standard output and the case's text on its standard
//! error, and ends with status 0. The stand-ins start ahead of the case's
//! fixture and behind the fixture's spawn guard, since a child shares the
//! test process's open files until it executes.
//!
//! The runner counts a stand-in's deadline from its start, so the case's
//! fixture and the binder's work ahead of the listing run fall inside that
//! deadline. Deadline expiry and a flagged listing both produce `Err`, and
//! a bind refuses both. Each case asserts the [`Ended`] of each stand-in's
//! run beside the binder's answer. When the runner stops a stand-in at its
//! deadline, [`failure`] identifies the timed-out stand-in.
//! The wait for the spawn guard ends ahead of each stand-in's start.
//!
//! The kernel flags no listing of routes whose table changed between two
//! of its replies, and such a listing can lack a route that stood
//! throughout: `ip` prints the rest, nothing on its standard error, and
//! ends with status 0. The two programs of a capture that list routes and
//! rules, a release's route read and the proxy listing of a bind's
//! neighbor read are
//! therefore settled listing runs ([`Kernel::start_settled_listing`]),
//! which run the program again until two runs in a row agree and hold each
//! line of the runs before them. Cases of this file put
//! such a listing run through a [`TORN`]
//! stand-in, which the tool runner starts itself, once for each run: it
//! prints the fake host's listing without one route on the runs the case
//! names and whole on the others. The runner starts those stand-ins while
//! the case's fixture lives, so each of those cases runs in a child of its
//! own.
//!
//! A capture also holds the listings of its IPv6 program to the route
//! census: it counts a run only where the census, read ahead of the first
//! run and behind each run, stood still across it. The case
//! `a_bind_whose_ipv6_capture_runs_across_a_moved_route_census_counts_no_such_run`
//! scripts
//! that census read by read, as a file of the fixture's `proc` that hands
//! each read the next of the case's texts, and the case of a host without
//! IPv6 takes the census away.
//!
//! The proxy listing of a bind's neighbor read is one JSON array on one
//! line, and the kernel flags no listing of proxy entries either. The
//! case of that listing puts it through a [`TORN`] stand-in with a fourth
//! argument, which
//! prints another array in that line's place on its first run.

use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::binder::{BindError, BindRequest, Binder, EniRequest, mappings_path};
use super::binder_tests::{ALLOWLISTED, PEERS, bind_eni, new_binder, observed};
use super::eni::EniError;
use super::eni_classes_tests::{COMPLETE6, DERIVED6, ROUTES6};
use super::eni_tests::table_reads;
use super::fake_neighbors::Entry;
use super::fixture::{
    ENI, ENI_BDF, ENS6_LOCAL, FakeKernel, FakeMetadata, Fixture, LOOPBACK6_LOCAL, ROUTE_READ,
    one_answer, spawn_quiet,
};
use super::host::{Census, Fed, Kernel, Started, SysfsKernel, compared, run_once_finished};
use super::replay_control::lists;
use super::tool::{self, LIMITS, Stopped};
use super::tool_tests::{DUMP_INTERRUPTED, stop_record};
use crate::exact_child;

/// The kernel whose runner the stand-ins run under.
static RUNNER: SysfsKernel = SysfsKernel;

/// The stand-in for `ip`, as `sh` runs it: it prints its input on its
/// standard output, then its first argument and a newline on its standard
/// error where that argument is no empty text, and ends with status 0.
const STAND_IN: &str = "cat; [ -z \"$1\" ] || printf '%s\\n' \"$1\" >&2";

/// The stand-in for an `ip` whose listing the kernel answered in several
/// replies while the table changed, as `sh` runs it. It notes its run as
/// one line of the file its first argument names, and prints its input on
/// its standard output, whole or, on a torn run, without each line that
/// holds its second argument. Its third argument names the torn runs among
/// those the file counts: `first` for the first run alone, `odd` for the
/// first, the third and every other odd run, `later` for every run behind
/// the first, `second-fourth` for the second and the fourth run alone,
/// `twice` for the first and the second run alone, `every` for every run;
/// any other word tears no run. A torn run prints what `ip`
/// prints of a listing in which a removal between two replies made the
/// kernel pass over a route that stood throughout: every other line, and
/// nothing on its standard error. The entry whose removal tore such a run
/// is one that no run printed, so a read behind one torn run settles on
/// its third; a route that a run printed and the later runs lack fails the
/// read. `not-second` tears every run but the second. Where the third
/// argument starts with
/// `ticking`, each run prints an expiry of 3000 seconds one second lower
/// than the run before it, as `ip` prints a route's expiry one second
/// later; `ticking-odd` tears the runs `odd` tears as well, and
/// `ticking-first` the first run. For `linkdown` the first run alone
/// prints the word `linkdown` behind each route of metric 1003, as `ip`
/// prints a route whose device has no carrier.
///
/// With a fourth argument a torn run prints that text in the place of
/// each line that holds the second argument. A proxy listing is one JSON
/// array on one line. The kernel resumes that
/// listing within a bucket by a count of the entries it has passed, so an
/// entry that leaves the bucket between two replies makes it pass over a
/// later entry, which stood throughout: `ip` then prints an array that
/// holds the entry that left and lacks the later one, and nothing on its
/// standard error.
const TORN: &str = "runs=0; [ -f \"$1\" ] && runs=$(wc -l < \"$1\"); echo run >> \"$1\"; \
     moved() { case \"$1:$runs\" in \
     ticking*) sed \"s/expires 3000sec/expires $((3000 - runs))sec/g\" ;; \
     linkdown:0) sed 's/ metric 1003 $/ metric 1003 linkdown /' ;; \
     *) cat ;; esac; }; \
     torn() { [ \"$#\" = 1 ] && { grep -v -F -- \"$1\"; return; }; \
     while IFS= read -r line; do case \"$line\" in \
     *\"$1\"*) printf '%s\\n' \"$2\" ;; *) printf '%s\\n' \"$line\" ;; esac; done; }; \
     case \"$3:$((runs % 2)):$runs\" in \
     first:0:0 | odd:0:* | ticking-odd:0:* | ticking-first:0:0 | later:*:[!0]* \
     | second-fourth:1:[13] | not-second:0:* | not-second:1:[!1]* | twice:?:[01] | every:*) \
     torn \"$2\" ${4+\"$4\"} ;; \
     *) cat ;; esac | moved \"$3\"";

/// A main-table route of another device whose preferred source is the
/// fixture ENI's address, as the complete listing prints it: the kernel
/// removes it with that address, so a capture that lists it refuses the
/// bind with `"routes"`.
const HELD: &str = "10.50.0.0/16 via 10.2.64.1 dev ens5 src 10.0.1.5 ";

/// The route the fixture's bind records first: the prefix route of the
/// ENI's one address, as `ip` lists it by device.
const PREFIX_ROUTE: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003";

/// A route through the subnet's router, which a case's bind records behind
/// the prefix route. The replay of the ENI's address does not make it, so
/// the ENI does not hold it when the release reads the routes.
const GATEWAY_ROUTE: &str = "10.9.0.0/16 via 10.0.1.1";

/// The ENI's routes at a capture, listed by its name.
const CAPTURED_ROUTES: &str = "ip -4 -o route show table all dev ens6";

/// What the listing by the ENI's index prints at a release, behind the
/// replay of its address: the prefix route the kernel made with the
/// address and the local-table entries it derives from it.
const OWN_ROUTES: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 \n\
     local 10.0.1.5 table local proto kernel scope host src 10.0.1.5 \n\
     broadcast 10.0.1.255 table local proto kernel scope link src 10.0.1.5 \n";

/// The ENI's prefix route as the complete listing prints it.
const OWN_PREFIX: &str = "10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 1003 ";

/// A route of another device under the destination of [`GATEWAY_ROUTE`],
/// as the complete listing prints it: a release that lists it appends its
/// recorded route behind it, and one that does not replaces, which writes
/// over it.
const OTHER_GATEWAY: &str = "10.9.0.0/16 via 10.0.1.1 dev ens7 ";

/// How long a case that runs in a child of its own may take.
const ALONE: Duration = Duration::from_secs(60);

/// A line `ip` does not print, for a run whose standard error holds text
/// that is none of `ip`'s.
const OTHER_TEXT: &str = "a line that flags no listing";

/// The words `ip` prints on its standard error for a reply of a dump that
/// reached it cut short: it passes over that reply, reads on, and ends
/// with status 0 where no later reply fails. The entries of the reply are
/// missing from the listing. The words are those of iproute2 from 6.2.0
/// to 6.10.0.
const TRUNCATED: &str = "Message truncated";

/// A listing the binder reads, by the call it reads it through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// The tool's version, ahead of a bind's first other `ip` process and
    /// of a release's first driver write.
    Version,
    /// A restore's link listing, ahead of its first command and again
    /// behind the route listings of its route read.
    Links,
    /// The route listings of a restore's route read, between its addresses
    /// and its routes.
    Routes,
    /// A capture's IPv4 listings.
    Capture,
    /// A capture's IPv6 listings.
    Capture6,
    /// A capture's address listing, the JSON of the device's addresses and
    /// names.
    Addresses,
    /// A listing of a bind's neighbor read: the proxy entries of every
    /// device, a settled listing run, then the ordinary entries of the
    /// ENI's device, a plain one.
    Neighbors,
}

/// `Ended` classifies a stand-in run's result for the case's property. For
/// a [`Torn`] stand-in it classifies the whole settled listing run, which
/// is several runs of the stand-in, by the listing or the error that run
/// handed the binder.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
    /// The run returned the listing the stand-in was fed.
    Listed,
    /// The run failed as `InvalidData` with an error that shows what the
    /// stand-in wrote to its standard error.
    Flagged,
    /// A settled listing run ended behind the most runs it takes with no
    /// two runs in a row that agree and hold each line of the runs before
    /// them: it failed as `InvalidData` in the settled read's own line.
    Unsettled,
    /// The run's error carries the runner's [`Stopped`] record for this
    /// bound.
    Stopped(tool::Bound),
    /// `Other` carries the `Debug` form of unexpected output or an
    /// unclassified error.
    Other(String),
}

impl Ended {
    /// `listing` is the input fed to the stand-in that produced `answer`.
    /// A [`Stopped`] record decides ahead of the error's kind and text.
    fn of(answer: &io::Result<String>, listing: &str) -> Self {
        match answer {
            Ok(printed) if printed == listing => Self::Listed,
            Ok(printed) => Self::Other(format!("{printed:?}")),
            Err(error) => match stop_record(error) {
                Some(Stopped { bound, .. }) => Self::Stopped(bound),
                None if error.kind() == io::ErrorKind::InvalidData
                    && (error.to_string())
                        .starts_with("the listing run wrote to its standard error: ") =>
                {
                    Self::Flagged
                }
                None if error.kind() == io::ErrorKind::InvalidData
                    && (error.to_string()).starts_with(
                        "the settled listing run printed no two outputs in a row that agree",
                    ) =>
                {
                    Self::Unsettled
                }
                None => Self::Other(format!("{error:?}")),
            },
        }
    }
}

/// A [`FakeKernel`] whose listing runs go through the stand-ins started for
/// them, each stand-in for the next run of its [`Read`], and through the
/// fake alone where none is left for a run. A stand-in prints what the fake
/// printed for the run, so the binder reads the fake host's listing with
/// the stand-in's exit and standard error.
struct StoodIn {
    inner: FakeKernel,
    stand_ins: RefCell<Vec<(Read, Box<dyn Started>)>>,
    /// The [`TORN`] stand-in of one listing run, for a run that no
    /// stand-in of `stand_ins` is left for.
    torn: Option<Torn>,
    /// Each listing run the binder asked for, in order.
    reads: RefCell<Vec<Read>>,
    /// `ended` pairs each [`Read`] a stand-in ran for with its outcome, in
    /// finish order.
    ended: RefCell<Vec<(Read, Ended)>>,
}

/// A listing run of the binder that goes through a [`TORN`] stand-in which
/// the tool runner starts itself: once for a plain listing run, and once
/// for each run of a settled one.
struct Torn {
    /// The listing run the stand-in stands in for.
    read: Read,
    /// The line a torn run leaves out.
    line: &'static str,
    /// The text a torn run prints in the place of each line it leaves
    /// out, the stand-in's fourth argument; none for a stand-in
    /// whose torn runs print nothing in that place.
    other: Option<&'static str>,
    /// The torn runs of one start, as the stand-in names them.
    runs: &'static str,
    /// The directory that holds one file for each start, named by the
    /// start's place among the starts, with one line for each run.
    noted: PathBuf,
    /// How many listing runs went through the stand-in.
    starts: Cell<usize>,
}

impl Torn {
    /// The stand-in of `read` under `fixture`'s root, which leaves `line`
    /// out on the runs `runs` names.
    fn of(fixture: &Fixture, read: Read, line: &'static str, runs: &'static str) -> Self {
        let noted = fixture.root.join("torn-runs");
        fs::create_dir(&noted).expect("premise: the directory of the stand-in's runs is made");
        Self {
            read,
            line,
            other: None,
            runs,
            noted,
            starts: Cell::new(0),
        }
    }

    /// The stand-in of `read` under `fixture`'s root, which prints `other`
    /// in the place of each line that holds `line` on the runs `runs`
    /// names.
    fn swapping(
        fixture: &Fixture,
        read: Read,
        line: &'static str,
        other: &'static str,
        runs: &'static str,
    ) -> Self {
        Self {
            other: Some(other),
            ..Self::of(fixture, read, line, runs)
        }
    }

    /// Starts the stand-in for the next listing run: through the runner's
    /// settled listing run where the binder asked for one, with the
    /// `census` the binder holds that run to, and through its
    /// plain listing run where it did not.
    fn start<'k>(
        &self,
        settled: bool,
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        crate::exact_child::child_only();
        let at = self.starts.replace(self.starts.get() + 1);
        let noted = self.noted.join(at.to_string());
        let noted = noted
            .to_str()
            .expect("premise: the fixture's path is UTF-8");
        let mut args = vec!["-c", TORN, "ip", noted, self.line, self.runs];
        args.extend(self.other);
        match settled {
            true => RUNNER.start_settled_listing("sh", &args, census),
            false => RUNNER.start_listing("sh", &args, None),
        }
    }

    /// The count of the stand-in's runs for each listing run, in the order
    /// of the listing runs.
    fn ran(&self) -> Vec<usize> {
        (0..self.starts.get())
            .map(|at| {
                fs::read_to_string(self.noted.join(at.to_string()))
                    .map_or(0, |noted| noted.lines().count())
            })
            .collect()
    }
}

/// Starts a stand-in for each of `listings`, the [`Read`] it stands in for
/// and the text it prints on its standard error.
fn stand_ins(listings: &[(Read, &str)]) -> Vec<(Read, Box<dyn Started>)> {
    if listings.is_empty() {
        return Vec::new();
    }
    let quiet = spawn_quiet();
    let started = (listings.iter())
        .map(|&(read, text)| {
            let stand_in = RUNNER
                .start_listing("sh", &["-c", STAND_IN, "ip", text], None)
                .expect("premise: the stand-in starts");
            (read, stand_in)
        })
        .collect();
    drop(quiet);
    started
}

impl StoodIn {
    /// Notes the listing run `read` and takes the stand-in started for it.
    fn stand_in(&self, read: Read) -> Option<Box<dyn Started>> {
        self.reads.borrow_mut().push(read);
        let mut stand_ins = self.stand_ins.borrow_mut();
        let next = stand_ins.iter().position(|(stood, _)| *stood == read)?;
        Some(stand_ins.remove(next).1)
    }

    /// The listing of each stand-in that no listing run took.
    fn unused(&self) -> Vec<Read> {
        (self.stand_ins.borrow().iter())
            .map(|&(read, _)| read)
            .collect()
    }
}

/// A listing run on the fake, with the stand-in that prints what it lists.
/// The run is told by its words once it is fed: the read of the tool's
/// version and the restore's link listings
/// by their arguments, a
/// capture's address listing by its arguments as well, a
/// capture's IPv6 program by its family, the neighbor listing and a
/// capture's IPv4 program by their input, which lists the neighbors or the
/// rules, and the route listings of a restore's route read as the
/// remaining one. `settled` holds whether the binder asked for a settled
/// listing run, which a [`Torn`] stand-in is then started as, held to
/// `census`, the census the binder gave for the run.
struct Relisted<'k> {
    kernel: &'k StoodIn,
    program: String,
    args: Vec<String>,
    stdout: Option<usize>,
    settled: bool,
    census: Option<Box<Census<'k>>>,
}

impl Started for Relisted<'_> {
    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let read = match (args.as_slice(), self.stdout) {
            (["-V"], _) => Read::Version,
            (["-json", "-details", "link", "show"], _) => Read::Links,
            (["-json", "-details", "-N", "-batch", "-"], _) => Read::Addresses,
            (args, _) if args.contains(&"-6") => Read::Capture6,
            _ if input.starts_with("neigh ") => Read::Neighbors,
            _ if input.contains("rule show") => Read::Capture,
            _ => Read::Routes,
        };
        let fake = &self.kernel.inner;
        let listing = run_once_finished(fake, &self.program, &args, self.stdout)
            .feed(input)
            .finish();
        let stood = self.kernel.stand_in(read);
        let torn = (self.kernel.torn.as_ref()).filter(|torn| torn.read == read);
        match (listing, stood, torn) {
            (Ok(listing), Some(stand_in), _) => Box::new(Noted {
                kernel: self.kernel,
                read,
                run: stand_in.feed(&listing),
                listing,
            }),
            (Ok(listing), None, Some(torn)) => {
                // The runner takes its readings by its input, which is the fake's listing here
                // and not the binder's commands.
                assert!(
                    self.census.is_none() || listing.is_empty() == input.is_empty(),
                    "premise: a run held to a census lists nothing exactly where it is fed nothing"
                );
                match torn.start(self.settled, self.census) {
                    Ok(stand_in) => Box::new(Noted {
                        kernel: self.kernel,
                        read,
                        run: stand_in.feed(&listing),
                        listing,
                    }),
                    Err(error) => Box::new(Listed(Err(error))),
                }
            }
            (listing, _, _) => Box::new(Listed(listing)),
        }
    }
}

/// `finish` records the run's [`Ended`] on `kernel` under `read` and
/// returns the run's result.
struct Noted<'k> {
    kernel: &'k StoodIn,
    read: Read,
    listing: String,
    run: Box<dyn Fed + 'k>,
}

impl Fed for Noted<'_> {
    fn finish(self: Box<Self>) -> io::Result<String> {
        let answer = self.run.finish();
        let ended = Ended::of(&answer, &self.listing);
        self.kernel.ended.borrow_mut().push((self.read, ended));
        answer
    }
}

/// A run the fake answered, which no stand-in prints.
struct Listed(io::Result<String>);

impl Fed for Listed {
    fn finish(self: Box<Self>) -> io::Result<String> {
        self.0
    }
}

impl Kernel for StoodIn {
    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        self.inner.write(path, value)
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        self.inner.start(program, args)
    }

    fn run(&self, program: &str, args: &[&str], input: &str) -> io::Result<String> {
        self.inner.run(program, args, input)
    }

    fn run_within(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        stdout: usize,
    ) -> io::Result<String> {
        self.inner.run_within(program, args, input, stdout)
    }

    fn run_holding(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        held: BorrowedFd<'_>,
    ) -> io::Result<String> {
        self.inner.run_holding(program, args, input, held)
    }

    /// Every plain listing run of the binder comes through here, the plain
    /// listing primitive: the three listing forms are the trait's own.
    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        Ok(Box::new(Relisted {
            kernel: self,
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            stdout,
            settled: false,
            census: None,
        }))
    }

    /// A settled listing run is told and answered as a plain one is. The
    /// fake prints the listing from its one scripted table, which nothing
    /// writes between two answers, so one answer of it is whole, and a
    /// stand-in started ahead prints that answer once: such an answer is
    /// held to `census` as the fake holds its own ([`one_answer`]). A
    /// [`Torn`] stand-in is started through the runner's own settled
    /// listing run, which runs it again and takes the readings of `census`
    /// around its runs: the capture's IPv6 program is the one run the
    /// binder gives a census, so the census goes to the runner where the
    /// case's stand-in is that program's.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        let relisted = |census| Relisted {
            kernel: self,
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            stdout: None,
            settled: true,
            census,
        };
        let torn = (self.torn.as_ref()).is_some_and(|torn| torn.read == Read::Capture6);
        Ok(match torn {
            true => Box::new(relisted(census)),
            false => one_answer(Box::new(relisted(None)), census),
        })
    }

    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()> {
        self.inner.solicit(netdev, hop)
    }

    fn settle(&self, interval: Duration) {
        self.inner.settle(interval);
    }

    fn now(&self) -> Instant {
        self.inner.now()
    }

    fn open_group(&self, path: &Path) -> io::Result<File> {
        self.inner.open_group(path)
    }

    fn group_status(&self, group: &File) -> io::Result<u32> {
        self.inner.group_status(group)
    }

    fn open_device(&self, node: &Path, claim: bool) -> io::Result<File> {
        self.inner.open_device(node, claim)
    }

    fn device_geometry(&self, device: &File) -> io::Result<(u32, u64)> {
        self.inner.device_geometry(device)
    }

    fn block_size(&self, device: &File) -> io::Result<u32> {
        self.inner.block_size(device)
    }

    fn set_block_size(&self, device: &File, size: u32) -> io::Result<()> {
        self.inner.set_block_size(device, size)
    }

    fn sync_device(&self, device: &File) -> io::Result<()> {
        self.inner.sync_device(device)
    }
}

/// The binder of `fixture` over the fake kernel `kernel`, with the
/// stand-ins `stand_ins` for its listing runs and the [`Torn`] stand-in
/// `torn`, where a case has one.
fn stood_in(
    fixture: &Fixture,
    kernel: FakeKernel,
    stand_ins: Vec<(Read, Box<dyn Started>)>,
    torn: Option<Torn>,
) -> Binder<StoodIn> {
    // A queued stand-in is chosen at a run's feed, behind the start that hands the census to the
    // runner for a torn one, and would then answer with no census.
    assert!(
        !(torn.as_ref()).is_some_and(|torn| torn.read == Read::Capture6)
            || stand_ins.iter().all(|(read, _)| *read != Read::Capture6),
        "premise: no stand-in of the IPv6 program is queued beside a torn one of it"
    );
    Binder {
        host: fixture.host.clone(),
        kernel: StoodIn {
            inner: kernel,
            stand_ins: RefCell::new(stand_ins),
            torn,
            reads: RefCell::default(),
            ended: RefCell::default(),
        },
        state_dir: fixture.state_dir(),
    }
}

/// What one release showed: its answer, whether the record stayed as the
/// bind wrote it, whether a record stands at all, the ENI's driver behind
/// it, each command line the fake
/// kernel ran, each listing run the release asked for and each stand-in
/// that no listing run took.
/// `ended` holds the [`Ended`] of each stand-in's run.
struct Released {
    answer: Result<(), String>,
    intact: bool,
    kept: bool,
    driver: Option<String>,
    runs: Vec<String>,
    reads: Vec<Read>,
    unused: Vec<Read>,
    ended: Vec<(Read, Ended)>,
}

impl Released {
    /// The command lines the release ran that are no listing a restore
    /// reads: its commands that write.
    fn writes(&self) -> Vec<&str> {
        (self.runs.iter().map(String::as_str))
            .filter(|run| !lists(run))
            .collect()
    }

    /// Whether the release failed at its `network` step with an error that
    /// names `ip`'s sentence, and left the record as the bind wrote it.
    fn failed_on_the_flag(&self) -> bool {
        self.failed_naming(DUMP_INTERRUPTED)
    }

    /// Whether the release failed at its `network` step with an error that
    /// holds `text`, and left the record as the bind wrote it.
    fn failed_naming(&self, text: &str) -> bool {
        let named = (self.answer.as_ref())
            .is_err_and(|error| error.contains("step: \"network\"") && error.contains(text));
        named && self.intact
    }
}

/// Binds the fixture's ENI over the fake kernel, then releases it with a
/// stand-in for each of `listings`: the listing run it stands in for and
/// the text it prints on its standard error.
fn released_through(listings: &[(Read, &str)]) -> Released {
    released_beside("", stand_ins(listings), |_, _| None).0
}

/// Binds the fixture's ENI over the fake kernel, the ENI holding
/// `captured`, route lines as `ip` lists them by device, behind its prefix
/// route where `captured` is no empty text. It then releases the ENI with
/// `stand_ins` for its listing runs and with the [`Torn`] stand-in `torn`
/// gives for the fixture and the fake kernel behind the bind, which it may
/// script. Returns what the release showed and the count of that
/// stand-in's runs for each listing run it stood in for.
fn released_beside(
    captured: &str,
    stand_ins: Vec<(Read, Box<dyn Started>)>,
    torn: impl FnOnce(&Fixture, &FakeKernel) -> Option<Torn>,
) -> (Released, Vec<usize>) {
    let fixture = Fixture::new(4096);
    let Binder { kernel, .. } = {
        let binder = new_binder(&fixture);
        if !captured.is_empty() {
            let listed = Some(format!("{PREFIX_ROUTE} \n{captured}"));
            (binder.kernel.outputs.borrow_mut()).insert(CAPTURED_ROUTES.to_owned(), listed);
        }
        bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
        binder
    };
    kernel.runs.borrow_mut().clear();
    let record = mappings_path(&fixture.state_dir());
    let written = std::fs::read(&record).expect("premise: the bind wrote its record");
    let torn = torn(&fixture, &kernel);
    let binder = stood_in(&fixture, kernel, stand_ins, torn);
    let answer = binder.release(&[]).map_err(|error| format!("{error:?}"));
    let ran = binder.kernel.torn.as_ref().map_or_else(Vec::new, Torn::ran);
    let released = Released {
        answer,
        intact: std::fs::read(&record).is_ok_and(|kept| kept == written),
        kept: record.exists(),
        driver: observed(&fixture, ENI_BDF).0,
        runs: binder.kernel.inner.runs.take(),
        reads: binder.kernel.reads.take(),
        unused: binder.kernel.unused(),
        ended: binder.kernel.ended.take(),
    };
    (released, ran)
}

/// The release names the device in its commands by the word `if<N>`, which
/// `ip` reads as a device's name or alternative name before it reads it as
/// an index. A device that holds that word, and that a flagged link
/// listing left out, would take the MTU, the link state and the addresses
/// of the record. The stand-in prints the fake host's whole
/// link listing with `ip`'s sentence on its standard error and ends with
/// status 0: the release fails at its `network` step with the record as
/// the bind wrote it, and runs no command that writes, so no MTU, no link
/// state and no address reaches a device. The ENI is back on `ena`, which
/// the step ahead of the network restored.
#[test]
fn a_release_whose_link_listing_ip_flags_as_interrupted_fails_before_any_command_that_writes() {
    let seen = released_through(&[(Read::Links, DUMP_INTERRUPTED)]);
    assert_eq!(
        (
            seen.failed_on_the_flag(),
            seen.writes(),
            seen.driver.as_deref(),
            &seen.reads[..],
            &seen.unused[..],
            &seen.ended[..]
        ),
        (
            true,
            vec![],
            Some("ena"),
            &[Read::Version, Read::Links][..],
            &[][..],
            &[(Read::Links, Ended::Flagged)][..]
        ),
        "{}",
        failure(
            &seen.ended,
            &format!(
                "(failed at the network step on `ip`'s sentence with the record as written, the \
                 commands that write, the ENI's driver, the listing runs, the stand-ins no run took, \
                 each stand-in's run) of {:?}",
                seen.answer
            )
        )
    );
}

/// A link listing in which a reply reached `ip` cut short lacks that
/// reply's devices, one that holds the word `if<N>` among them, and `ip`
/// says so in other words than those of an interrupted dump
/// ([`TRUNCATED`]) and ends with status 0. The release reads no such
/// listing: it fails at its `network` step with the record as the bind
/// wrote it and runs no command that writes, so the device the listing
/// left out takes no MTU, no link state and no address.
#[test]
fn a_release_whose_link_listing_ip_notes_as_truncated_fails_before_any_command_that_writes() {
    let seen = released_through(&[(Read::Links, TRUNCATED)]);
    assert_eq!(
        (
            seen.failed_naming(TRUNCATED),
            seen.writes(),
            seen.driver.as_deref(),
            &seen.unused[..],
        ),
        (true, vec![], Some("ena"), &[][..]),
        "{}",
        failure(
            &seen.ended,
            &format!(
                "(failed at the network step on `ip`'s words with the record as written, the \
                 commands that write, the ENI's driver, the stand-ins no run took) of {:?}",
                seen.answer
            )
        )
    );
}

/// The route read's flag fails the step behind the MTU, the link state and
/// the address, which rest on the link listing alone, and ahead of every
/// route command: a route the flagged read left out would be written over
/// by a replace.
#[test]
fn a_release_whose_route_read_ip_flags_as_interrupted_fails_ahead_of_every_route_command() {
    let seen = released_through(&[(Read::Routes, DUMP_INTERRUPTED)]);
    let kinds: Vec<&str> = (seen.writes().iter())
        .filter_map(|run| run.split_whitespace().nth(1))
        .collect();
    assert_eq!(
        (
            seen.failed_on_the_flag(),
            kinds,
            &seen.reads[..],
            &seen.unused[..],
            &seen.ended[..]
        ),
        (
            true,
            vec!["link", "link", "addr"],
            &[Read::Version, Read::Links, Read::Routes][..],
            &[][..],
            &[(Read::Routes, Ended::Flagged)][..]
        ),
        "{}",
        failure(
            &seen.ended,
            &format!(
                "(failed at the network step on `ip`'s sentence with the record as written, the \
                 object of each command that writes, the listing runs, the stand-ins no run took, \
                 each stand-in's run) of {:?} behind {:?}",
                seen.answer, seen.runs
            )
        )
    );
}

/// The link listing behind the route listings is a listing run as the
/// first is: where `ip` flags it, behind a first listing and route
/// listings it does not flag, the release fails behind the MTU, the link
/// state and the address and ahead of every route command, since the
/// flagged listing may lack the device that holds the word `if<N>`.
#[test]
fn a_release_whose_second_link_listing_ip_flags_as_interrupted_fails_ahead_of_every_route_command()
{
    let seen = released_through(&[(Read::Links, ""), (Read::Links, DUMP_INTERRUPTED)]);
    let kinds: Vec<&str> = (seen.writes().iter())
        .filter_map(|run| run.split_whitespace().nth(1))
        .collect();
    assert_eq!(
        (
            seen.failed_on_the_flag(),
            kinds,
            &seen.reads[..],
            &seen.unused[..],
            &seen.ended[..]
        ),
        (
            true,
            vec!["link", "link", "addr"],
            &[Read::Version, Read::Links, Read::Routes, Read::Links][..],
            &[][..],
            &[(Read::Links, Ended::Listed), (Read::Links, Ended::Flagged)][..]
        ),
        "{}",
        failure(
            &seen.ended,
            &format!(
                "(failed at the network step on `ip`'s sentence with the record as written, the \
                 object of each command that writes, the listing runs, the stand-ins no run took, \
                 each stand-in's run) of {:?} behind {:?}",
                seen.answer, seen.runs
            )
        )
    );
}

/// Text on a listing's standard error that is none of `ip`'s sentences
/// fails the listing run as `ip`'s sentence does: beside the link listing
/// the release fails at its `network` step with the record as the bind
/// wrote it and runs no command that writes, and beside the route read it
/// fails behind the MTU, the link state and the address and ahead of every
/// route command.
#[test]
fn a_release_whose_listings_print_other_text_on_standard_error_fails_as_one_ip_flags() {
    let links = released_through(&[(Read::Links, OTHER_TEXT)]);
    let routes = released_through(&[(Read::Routes, OTHER_TEXT)]);
    let kinds: Vec<&str> = (routes.writes().iter())
        .filter_map(|run| run.split_whitespace().nth(1))
        .collect();
    assert_eq!(
        (
            links.failed_naming(OTHER_TEXT),
            links.writes(),
            &links.ended[..],
            routes.failed_naming(OTHER_TEXT),
            kinds,
            &routes.ended[..],
            (&links.unused[..], &routes.unused[..]),
        ),
        (
            true,
            vec![],
            &[(Read::Links, Ended::Flagged)][..],
            true,
            vec!["link", "link", "addr"],
            &[(Read::Routes, Ended::Flagged)][..],
            (&[][..], &[][..]),
        ),
        "{}",
        failure(
            &[links.ended.clone(), routes.ended.clone()].concat(),
            &format!(
                "(failed at the network step on the text with the record as written, the commands \
                 that write and the stand-in's run, beside the link listing; the same beside the \
                 route read, with the object of each command that writes; the stand-ins no run \
                 took) of {:?} and {:?}",
                links.answer, routes.answer
            )
        )
    );
}

/// The control for the cases above: the same listings through stand-ins
/// that write nothing to their standard error and end
/// with status 0 are read as the fake's own. The release ends `Ok`,
/// removes the record and runs the command lines of a release with no
/// stand-in.
#[test]
fn a_release_whose_listings_print_nothing_on_standard_error_restores_as_one_with_no_stand_in() {
    let noted = released_through(&[(Read::Links, ""), (Read::Routes, "")]);
    let plain = released_through(&[]);
    assert_eq!(
        (
            noted.answer,
            noted.intact,
            noted.kept,
            &noted.runs,
            &noted.reads[..],
            &noted.unused[..],
            &noted.ended[..]
        ),
        (
            Ok(()),
            false,
            false,
            &plain.runs,
            &[Read::Version, Read::Links, Read::Routes, Read::Links][..],
            &[][..],
            &[(Read::Links, Ended::Listed), (Read::Routes, Ended::Listed)][..]
        ),
        "{}",
        failure(
            &noted.ended,
            "(the answer, the record as the bind wrote it, a record standing, the command lines, the \
             listing runs, the stand-ins no run took, each stand-in's run) of the release through \
             quiet stand-ins"
        )
    );
    assert_eq!(
        (
            &plain.answer,
            plain.intact,
            plain.kept,
            plain.writes().len()
        ),
        (&Ok(()), false, false, 4),
        "(the answer, the record as the bind wrote it, a record standing, the commands that write) of \
         the release with no stand-in: {:?}",
        plain.runs
    );
}

/// What one bind showed: its answer, whether it wrote a driver attribute,
/// whether its record stands, the ENI's driver behind it and each stand-in
/// that no listing run took.
/// `ended` holds the [`Ended`] of each stand-in's run.
struct Bound {
    answer: Result<(), String>,
    wrote: bool,
    recorded: bool,
    driver: Option<String>,
    unused: Vec<Read>,
    ended: Vec<(Read, Ended)>,
}

/// Binds the fixture's ENI over the fake kernel with a stand-in for each of
/// `listings`: the listing run it stands in for and the text it prints on
/// its standard error.
fn bound_through(listings: &[(Read, &str)]) -> Bound {
    bound_with(stand_ins(listings))
}

/// Binds the fixture's ENI over the fake kernel with `stand_ins` for its
/// listing runs.
fn bound_with(stand_ins: Vec<(Read, Box<dyn Started>)>) -> Bound {
    bound_beside(stand_ins, |_, _| None).0
}

/// Binds the fixture's ENI over the fake kernel with `stand_ins` for its
/// listing runs and with the [`Torn`] stand-in `torn` gives for the
/// fixture and its fake kernel, which it may script. Returns what the bind
/// showed and the count of that stand-in's runs for each listing run it
/// stood in for.
fn bound_beside(
    stand_ins: Vec<(Read, Box<dyn Started>)>,
    torn: impl FnOnce(&Fixture, &FakeKernel) -> Option<Torn>,
) -> (Bound, Vec<usize>) {
    bound_on(&Fixture::new(4096), stand_ins, torn)
}

/// Binds the ENI of `fixture`, a fixture the case made and may have
/// scripted, as [`bound_beside`] binds that of its own.
fn bound_on(
    fixture: &Fixture,
    stand_ins: Vec<(Read, Box<dyn Started>)>,
    torn: impl FnOnce(&Fixture, &FakeKernel) -> Option<Torn>,
) -> (Bound, Vec<usize>) {
    let kernel = FakeKernel::new(&fixture.host);
    let torn = torn(fixture, &kernel);
    let binder = stood_in(fixture, kernel, stand_ins, torn);
    let manifest = Fixture::manifest_of(&binder.host);
    let metadata = FakeMetadata::new();
    let request = BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let answer = (binder.bind(&request).map(drop)).map_err(|error| format!("{error:?}"));
    let ran = binder.kernel.torn.as_ref().map_or_else(Vec::new, Torn::ran);
    let bound = Bound {
        answer,
        wrote: !binder.kernel.inner.writes.borrow().is_empty(),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(fixture, ENI_BDF).0,
        unused: binder.kernel.unused(),
        ended: binder.kernel.ended.take(),
    };
    (bound, ran)
}

/// What a case of a [`Torn`] stand-in shows of how its listing runs ended,
/// through [`failure`]: a stand-in stopped at its deadline makes the case
/// inconclusive.
fn settled(ended: &[(Read, Ended)]) -> String {
    failure(
        ended,
        "each listing run through the torn stand-in, with how it ended",
    )
}

/// A stand-in stopped at its deadline makes the case inconclusive about
/// `property`.
fn failure(ended: &[(Read, Ended)], property: &str) -> String {
    let late: Vec<Read> = (ended.iter())
        .filter(|(_, ended)| *ended == Ended::Stopped(tool::Bound::Deadline))
        .map(|&(read, _)| read)
        .collect();
    if late.is_empty() {
        return property.to_owned();
    }
    format!(
        "premise: each stand-in ends inside a tool run's deadline of {:?} from its start, and the \
         runner stopped the stand-ins for {late:?} at it. A host under heavy load can hold a case \
         that long between a stand-in's start and its listing run, and so can a stand-in that stays \
         open once it is fed. The case shows nothing of its property: {property}",
        LIMITS.total
    )
}

/// The refusal of a bind whose read of `what` failed.
fn unverifiable(what: &'static str) -> Result<(), String> {
    Err(format!(
        "{:?}",
        BindError::Eni(EniError::Unverifiable(what))
    ))
}

/// A capture admits a bind by what its listings hold: a route, a rule or
/// an address a
/// flagged listing left out is state the bind would not record and the
/// release would not restore. The capture's IPv4 listing, its IPv6
/// listing and its address listing each refuse the bind where `ip` flags them, as a failed run of
/// `ip` does, before any driver write and with no record.
#[test]
fn a_bind_whose_capture_ip_flags_as_interrupted_is_refused_before_any_driver_write() {
    for read in [Read::Capture, Read::Capture6, Read::Addresses] {
        refused_on_the_flag(read, &bound_through(&[(read, DUMP_INTERRUPTED)]));
    }
}

/// The deadline control uses the flagged-capture assertion so that both
/// tests check for [`Ended::Flagged`].
#[track_caller]
fn refused_on_the_flag(read: Read, seen: &Bound) {
    assert_eq!(
        (
            &seen.answer,
            seen.wrote,
            seen.recorded,
            seen.driver.as_deref(),
            &seen.unused[..],
            &seen.ended[..]
        ),
        (
            &unverifiable("ip"),
            false,
            false,
            Some("ena"),
            &[][..],
            &[(read, Ended::Flagged)][..]
        ),
        "{}",
        failure(
            &seen.ended,
            &format!(
                "(the answer, a driver write, a record, the ENI's driver, the stand-ins no run took, \
                 each stand-in's run) of the bind whose {read:?} is flagged"
            )
        )
    );
}

/// `finish` reproduces the runner's error for a tool stopped at its
/// deadline: `TimedOut` carrying the [`Stopped`] record.
struct Late;

impl Started for Late {
    fn feed<'s>(self: Box<Self>, _input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        self
    }
}

impl Fed for Late {
    fn finish(self: Box<Self>) -> io::Result<String> {
        let stopped = Stopped {
            pid: 0,
            bound: tool::Bound::Deadline,
            reaped: true,
        };
        Err(io::Error::new(io::ErrorKind::TimedOut, stopped))
    }
}

/// A bind returns the same refusal for a capture listing whose run was
/// stopped at its deadline as for a flagged one. The stand-in's [`Ended`]
/// distinguishes the two outcomes, and the flagged-capture assertion fails
/// on the deadline premise.
#[test]
#[should_panic(expected = "the runner stopped the stand-ins for [Capture] at it")]
fn a_bind_whose_capture_stand_in_is_stopped_at_its_deadline_fails_the_case_on_its_premise() {
    let seen = bound_with(vec![(Read::Capture, Box::new(Late))]);
    assert_eq!(
        (
            &seen.answer,
            seen.wrote,
            seen.recorded,
            seen.driver.as_deref(),
            &seen.unused[..]
        ),
        (&unverifiable("ip"), false, false, Some("ena"), &[][..]),
        "(the answer, a driver write, a record, the ENI's driver, the stand-ins no run took) of the \
         bind whose capture was stopped"
    );
    refused_on_the_flag(Read::Capture, &seen);
}

/// A bind takes each peer's next hop from the ENI's neighbor entries, and
/// refuses a hop with a proxy entry: a flagged listing may lack that
/// entry. A neighbor read lists the proxy entries first and the ordinary
/// entries behind them, each in a run of its own. The bind refuses where
/// `ip` flags either listing, the second behind a first it does not flag,
/// as where the listing cannot be read, and leaves no record.
#[test]
fn a_bind_whose_neighbor_listing_ip_flags_as_interrupted_is_refused_with_no_record() {
    let refused = |listings: &[(Read, &str)], ended: &[(Read, Ended)]| {
        let seen = bound_through(listings);
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                &seen.unused[..],
                &seen.ended[..]
            ),
            (
                unverifiable("neighbors"),
                false,
                false,
                Some("ena"),
                &[][..],
                ended
            ),
            "{}",
            failure(
                &seen.ended,
                "(the answer, a driver write, a record, the ENI's driver, the stand-ins no run took, \
                 each stand-in's run)"
            )
        );
    };
    refused(
        &[(Read::Neighbors, DUMP_INTERRUPTED)],
        &[(Read::Neighbors, Ended::Flagged)],
    );
    refused(
        &[(Read::Neighbors, ""), (Read::Neighbors, DUMP_INTERRUPTED)],
        &[
            (Read::Neighbors, Ended::Listed),
            (Read::Neighbors, Ended::Flagged),
        ],
    );
}

/// Text on a listing's standard error that is none of `ip`'s sentences
/// refuses a bind as `ip`'s sentence does: beside each listing of the
/// capture and beside the neighbor listing, before any driver write and
/// with no record.
#[test]
fn a_bind_whose_listings_print_other_text_on_standard_error_is_refused_as_one_ip_flags() {
    for read in [Read::Capture, Read::Capture6, Read::Addresses] {
        refused_on_the_flag(read, &bound_through(&[(read, OTHER_TEXT)]));
    }
    let seen = bound_through(&[(Read::Neighbors, OTHER_TEXT)]);
    assert_eq!(
        (
            seen.answer,
            seen.wrote,
            seen.recorded,
            &seen.unused[..],
            &seen.ended[..]
        ),
        (
            unverifiable("neighbors"),
            false,
            false,
            &[][..],
            &[(Read::Neighbors, Ended::Flagged)][..]
        ),
        "{}",
        failure(
            &seen.ended,
            "(the answer, a driver write, a record, the stand-ins no run took, each stand-in's run)"
        )
    );
}

/// The control for the cases above: the first run of each listing a
/// bind reads, the two of its neighbor read among them, goes through a
/// stand-in that writes nothing to its
/// standard error and ends with status 0, and the bind succeeds with its
/// record written and the ENI on `vfio-pci`.
#[test]
fn a_bind_whose_listings_print_nothing_on_standard_error_succeeds() {
    let seen = bound_through(&[
        (Read::Capture, ""),
        (Read::Capture6, ""),
        (Read::Addresses, ""),
        (Read::Neighbors, ""),
        (Read::Neighbors, ""),
    ]);
    assert_eq!(
        (
            seen.answer,
            seen.recorded,
            seen.driver.as_deref(),
            &seen.unused[..],
            &seen.ended[..]
        ),
        (
            Ok(()),
            true,
            Some("vfio-pci"),
            &[][..],
            &[
                (Read::Capture, Ended::Listed),
                (Read::Capture6, Ended::Listed),
                (Read::Addresses, Ended::Listed),
                (Read::Neighbors, Ended::Listed),
                (Read::Neighbors, Ended::Listed)
            ][..]
        ),
        "{}",
        failure(
            &seen.ended,
            "(the answer, a record, the ENI's driver, the stand-ins no run took, each stand-in's run)"
        )
    );
}

/// Binds the fixture's ENI with [`GATEWAY_ROUTE`] behind its prefix route,
/// then releases it on a host whose listing by the ENI's index prints
/// [`OWN_ROUTES`] and whose complete listing holds the ENI's prefix route
/// and [`OTHER_GATEWAY`], with the route read going through a [`TORN`]
/// stand-in that leaves the other device's route out on the runs `runs`
/// names.
fn released_beside_another_gateway(runs: &'static str) -> (Released, Vec<usize>) {
    released_beside(
        &format!("{GATEWAY_ROUTE} \n"),
        Vec::new(),
        |fixture, kernel| {
            let mut outputs = kernel.outputs.borrow_mut();
            outputs.insert(ROUTE_READ[0].to_owned(), Some(OWN_ROUTES.to_owned()));
            let complete = Some(format!("{OWN_PREFIX}\n{OTHER_GATEWAY}\n"));
            outputs.insert(ROUTE_READ[1].to_owned(), complete);
            Some(Torn::of(fixture, Read::Routes, OTHER_GATEWAY, runs))
        },
    )
}

/// Binds the fixture's ENI on a host whose complete IPv4 listing holds
/// [`HELD`] from the start, with each IPv4 listing run of a capture going
/// through a [`TORN`] stand-in that leaves that route out on the runs
/// `runs` names.
fn bound_beside_a_held_route(runs: &'static str) -> (Bound, Vec<usize>) {
    bound_beside(Vec::new(), |fixture, kernel| {
        let complete = Some(format!("{HELD}\n{ENS6_LOCAL}"));
        (kernel.outputs.borrow_mut()).insert(ROUTE_READ[1].to_owned(), complete);
        Some(Torn::of(fixture, Read::Capture, HELD, runs))
    })
}

/// A route of another device in the host's IPv6 main table that expires,
/// as the complete IPv6 listing prints one that a router advertisement
/// made, 3000 seconds ahead of its expiry.
const EXPIRING6: &str = "2001:db8:5::/64 dev ens5 proto ra metric 100 expires 3000sec pref medium";

/// A route that the complete IPv6 listing names under the fixture's ENI
/// and that is none of the kernel's own entries for it: a capture that
/// lists it refuses the bind with `"routes"`.
const HELD6: &str = "2001:db8:50::/64 dev ens6 metric 1024 pref medium";

/// Scripts `fixture` and `kernel` as a host with IPv6 whose complete IPv6
/// listing is `complete`. The ENI holds its one link-local address and the
/// kernel's own entries for it, which a capture admits.
fn with_ipv6(fixture: &Fixture, kernel: &FakeKernel, complete: String) {
    fixture.file(
        "proc/thread-self/net/if_inet6",
        "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
    );
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(ROUTES6.to_owned(), Some(DERIVED6.to_owned()));
    outputs.insert(COMPLETE6.to_owned(), Some(complete));
    let rules = "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n";
    outputs.insert("ip -6 -o rule show".to_owned(), Some(rules.to_owned()));
}

/// Binds the fixture's ENI on a host with IPv6 whose complete IPv6 listing
/// holds [`EXPIRING6`] from the start, and [`HELD6`] behind it where
/// `held` is set, with each IPv6 listing run of a capture going through a
/// [`TORN`] stand-in that leaves [`HELD6`] out on the runs `runs` names.
fn bound_beside_an_expiring_route(held: bool, runs: &'static str) -> (Bound, Vec<usize>) {
    bound_beside(Vec::new(), |fixture, kernel| {
        let held = if held {
            format!("{HELD6}\n")
        } else {
            String::new()
        };
        with_ipv6(
            fixture,
            kernel,
            format!("{EXPIRING6}\n{held}{LOOPBACK6_LOCAL}"),
        );
        Some(Torn::of(fixture, Read::Capture6, HELD6, runs))
    })
}

/// A capture judges the routes its listings show, and a listing the kernel
/// answered in several replies can lack a route that stood throughout. A
/// route of another device whose preferred source is the ENI's address
/// stands on the host from the start. The first run of the capture's IPv4
/// program prints the listings without it, as `ip` prints them where a
/// removal between two replies made the kernel pass over it, and every
/// later run prints them whole. The capture's read runs the program again
/// until two runs in a row agree, so it judges the whole listing and
/// refuses the bind with `"routes"` at its first check, before any driver
/// write and with no record, behind three runs: the torn one and the two
/// that agree. A capture that judged its one run would pass the route at
/// both of its checks, and the kernel would remove the route with the
/// ENI's address.
#[test]
fn a_bind_whose_capture_s_first_run_leaves_out_a_held_route_reads_again_and_is_refused() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_s_first_run_leaves_out_a_held_route_reads_again_and_is_refused";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_a_held_route("first");
        assert_eq!(
            seen.ended,
            [(Read::Capture, Ended::Listed)],
            "{}",
            settled(&seen.ended)
        );
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("routes"), false, false, Some("ena"), vec![3]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv4 listing run of a capture)"
        );
    });
}

/// A settled read hands out no listing that no second run confirmed. The
/// capture's IPv4 program leaves the route out on its first run and on
/// every other odd one, and prints it on each even one, so no two runs in
/// a row agree. The read ends behind the most runs it takes and fails as a
/// failed listing run does: the bind is refused with `"ip"`, before any
/// driver write and with no record. A read that handed out its last run's
/// listing at that bound would judge the whole listing, which the sixth
/// run prints, and answer `"routes"`.
#[test]
fn a_bind_whose_capture_never_prints_one_listing_twice_in_a_row_is_refused_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_never_prints_one_listing_twice_in_a_row_is_refused_at_the_bound";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_a_held_route("odd");
        assert_eq!(
            seen.ended,
            [(Read::Capture, Ended::Unsettled)],
            "{}",
            settled(&seen.ended)
        );
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("ip"), false, false, Some("ena"), vec![6]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv4 listing run of a capture)"
        );
    });
}

/// A read of a table that nothing changes takes two runs and no third.
/// Every run of the capture's IPv4 program prints the listings whole, with
/// the route of another device whose preferred source is the ENI's
/// address: the bind is refused with `"routes"` behind exactly two runs. A
/// read that ran its program a third time would add a run to every
/// capture of a quiet host.
#[test]
fn a_bind_whose_capture_prints_every_run_whole_is_judged_behind_two_runs() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_prints_every_run_whole_is_judged_behind_two_runs";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_a_held_route("never");
        assert_eq!(
            seen.ended,
            [(Read::Capture, Ended::Listed)],
            "{}",
            settled(&seen.ended)
        );
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("routes"), false, false, Some("ena"), vec![2]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv4 listing run of a capture)"
        );
    });
}

/// The last two runs a read takes can be the two that agree. The capture's
/// IPv4 program leaves the route out on its second and its fourth run and
/// prints it on every other one, so no two runs in a row agree ahead of
/// the fifth and the sixth, which both print the listings whole and hold
/// each line of the runs before them. The read hands out that listing and
/// the bind is refused with `"routes"` behind exactly six runs. A read
/// that stopped one run short of its bound would refuse with `"ip"`.
#[test]
fn a_bind_whose_capture_agrees_on_its_fifth_and_sixth_run_is_judged_behind_six_runs() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_agrees_on_its_fifth_and_sixth_run_is_judged_behind_six_runs";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_a_held_route("second-fourth");
        assert_eq!(
            seen.ended,
            [(Read::Capture, Ended::Listed)],
            "{}",
            settled(&seen.ended)
        );
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("routes"), false, false, Some("ena"), vec![6]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv4 listing run of a capture)"
        );
    });
}

/// A release chooses the verb of each recorded route by the routes its
/// route read lists: it appends a recorded route behind a route of another
/// device under its destination, and replaces where it lists
/// none, which writes over such a route. The bind records a route through
/// the subnet's router, which the replay of the ENI's address does not
/// make, and another device's route stands under that route's destination
/// from ahead of the release. The ENI's own prefix route, which the kernel
/// made with the address, stands in both listings. The first run of the
/// route read prints the listings without the other device's route and
/// every later run prints them whole. The read runs `ip` again
/// until two runs in a row agree, three runs in all, so the release lists
/// the other device's route, appends its recorded route behind it, runs no
/// replace of it and ends `Ok`. A release that took its one run would
/// replace.
#[test]
fn a_release_whose_route_read_s_first_run_leaves_out_another_device_s_route_reads_again_and_appends()
 {
    let id = "bind::interrupted_listing_tests::\
              a_release_whose_route_read_s_first_run_leaves_out_another_device_s_route_reads_again_and_appends";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = released_beside_another_gateway("first");
        assert_eq!(
            seen.ended,
            [(Read::Routes, Ended::Listed)],
            "{}",
            settled(&seen.ended)
        );
        let routes: Vec<&str> = (seen.writes().into_iter())
            .filter(|run| run.starts_with("ip route "))
            .collect();
        assert_eq!(
            (&seen.answer, routes, seen.kept, ran),
            (
                &Ok(()),
                vec![
                    "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 \
                     dev if6",
                    "ip route append 10.9.0.0/16 via 10.0.1.1 dev if6"
                ],
                false,
                vec![3]
            ),
            "(the answer, the route commands, a record standing, the stand-in's runs for each route \
             read) of the release behind {:?}",
            seen.runs
        );
    });
}

/// A settled read hands out no listing that lacks a line one of its runs
/// printed. The first run of the capture's IPv4 program prints the route of
/// another device whose preferred source is the ENI's address, and every
/// later run prints the listings without it, as `ip` prints them where
/// each of those runs lost the route to a removal between two replies. The
/// second and the third run agree, and so does each pair behind them, but
/// none holds the route the first run printed: the read ends behind the
/// most runs it takes and the bind is refused with `"ip"`, before any
/// driver write and with no record. A read that took the first two runs
/// that agree would judge the listing without the route and bind, and the
/// kernel would remove the route with the ENI's address.
#[test]
fn a_bind_whose_capture_lists_a_held_route_on_its_first_run_alone_is_refused_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_lists_a_held_route_on_its_first_run_alone_is_refused_at_the_bound";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_a_held_route("later");
        assert_eq!(
            seen.ended,
            [(Read::Capture, Ended::Unsettled)],
            "{}",
            settled(&seen.ended)
        );
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("ip"), false, false, Some("ena"), vec![6]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv4 listing run of a capture)"
        );
    });
}

/// A release replaces a recorded route where its route read lists no
/// route of another device under the route's destination, and
/// the replace writes over such a route. The bind records a route through
/// the subnet's router, which the ENI does not hold at the release. The
/// first run of the route read
/// prints another device's route under that route's destination, and
/// every later run prints the listings without it. No
/// two runs in a row that agree hold the line the first run printed, so
/// the read fails behind the most runs it takes: the release fails at its
/// `network` step with the record as the bind wrote it and runs no route
/// command. A read that took the second and the third run would list no
/// route under the key, and the release would replace.
#[test]
fn a_release_whose_route_read_lists_another_device_s_route_on_its_first_run_alone_fails_its_step() {
    let id = "bind::interrupted_listing_tests::\
              a_release_whose_route_read_lists_another_device_s_route_on_its_first_run_alone_fails_its_step";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = released_beside_another_gateway("later");
        assert_eq!(
            seen.ended,
            [(Read::Routes, Ended::Unsettled)],
            "{}",
            settled(&seen.ended)
        );
        let routes: Vec<&str> = (seen.writes().into_iter())
            .filter(|run| run.starts_with("ip route "))
            .collect();
        assert_eq!(
            (
                seen.failed_naming("hold each line of the runs before them"),
                routes,
                seen.kept,
                ran
            ),
            (true, Vec::new(), true, vec![6]),
            "(failed at the network step on the settled read's line with the record as written, \
             the route commands, a record standing, the stand-in's runs for each route read) of \
             {:?} behind {:?}",
            seen.answer,
            seen.runs
        );
    });
}

/// Two runs agree though a countdown moved between them. The host's IPv6
/// table holds a route of another device that expires, and `ip` prints
/// its expiry as a count of seconds: each run of the capture's IPv6
/// program prints it one second lower than the run before it, so no two
/// runs print the same bytes, and nothing of the table changed. Each
/// capture of the bind settles on its first two runs and the bind
/// succeeds. A read that compared the bytes would find no two runs that
/// agree and refuse the bind with `"ip"` behind six runs.
#[test]
fn a_bind_whose_capture_prints_a_lifetime_one_second_lower_on_each_run_settles_in_two_runs() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_prints_a_lifetime_one_second_lower_on_each_run_settles_in_two_runs";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_an_expiring_route(false, "ticking");
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (Ok(()), true, true, Some("vfio-pci"), vec![2, 2]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv6 listing run of a capture)"
        );
    });
}

/// The compare leaves out a countdown's count and no line of a route. Each run
/// of the capture's IPv6 program prints the expiry of another device's
/// route one second lower than the run before it, and the odd runs also
/// leave out a route that the complete listing names under the ENI. No two
/// runs in a row agree, so the bind is refused with `"ip"` behind six runs,
/// before any driver write and with no record. A compare that passed over
/// more than the counts would take two runs of which one lacks the route.
#[test]
fn a_bind_whose_capture_drops_a_route_on_odd_runs_beside_a_moving_lifetime_is_refused_at_the_bound()
{
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_drops_a_route_on_odd_runs_beside_a_moving_lifetime_is_refused_at_the_bound";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_an_expiring_route(true, "ticking-odd");
        assert_eq!(
            seen.ended,
            [(Read::Capture6, Ended::Unsettled)],
            "{}",
            settled(&seen.ended)
        );
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("ip"), false, false, Some("ena"), vec![6]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv6 listing run of a capture)"
        );
    });
}

/// A rule of the host's IPv6 rules that names the fixture's ENI, as `ip`
/// lists it: a capture that lists it refuses the bind with `"rules"`.
const RULE6: &str = "32765:\tfrom all iif ens6 lookup 7";

/// The capture's IPv6 program is a settled listing run as its IPv4 program
/// is. The host has IPv6, and a rule of its IPv6 rules names the ENI from
/// the start. The first run of the IPv6 program prints the listings
/// without that rule, as `ip` prints them where a removal between two
/// replies made the kernel pass over it, and every later run prints them
/// whole. The read runs the program again until two runs in a row agree,
/// so the capture judges the whole listing and refuses the bind with
/// `"rules"`, before any driver write and with no record, behind three
/// runs. A capture that read its IPv6 program as one plain listing run
/// would pass the rule.
#[test]
fn a_bind_whose_ipv6_capture_s_first_run_leaves_out_a_rule_reads_again_and_is_refused() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_ipv6_capture_s_first_run_leaves_out_a_rule_reads_again_and_is_refused";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside(Vec::new(), |fixture, kernel| {
            fixture.file(
                "proc/thread-self/net/if_inet6",
                "fe80000000000000081122fffe334455 03 40 20 80     ens6\n",
            );
            let mut outputs = kernel.outputs.borrow_mut();
            let derived = "fe80::/64 proto kernel metric 256 pref medium\n\
                           local fe80::811:22ff:fe33:4455 table local proto kernel metric 0 pref medium\n\
                           multicast ff00::/8 table local proto kernel metric 256 pref medium\n";
            outputs.insert(
                "ip -6 -o route show table all dev ens6".to_owned(),
                Some(derived.to_owned()),
            );
            let rules =
                format!("0:\tfrom all lookup local\n{RULE6}\n32766:\tfrom all lookup main\n");
            outputs.insert("ip -6 -o rule show".to_owned(), Some(rules));
            Some(Torn::of(fixture, Read::Capture6, RULE6, "first"))
        });
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("rules"), false, false, Some("ena"), vec![3]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv6 listing run of a capture)"
        );
    });
}

/// A release reads its routes right behind its own link set up, and `ip`
/// prints the word `linkdown` on a route whose device has no carrier. The
/// first run of the route read prints the ENI's routes with that word, as
/// `ip` does until the carrier arrives, and every later run prints them
/// without it; nothing wrote to the table. The compare leaves the flags of
/// a link's state out, so the first two runs agree: the release appends
/// its recorded route behind the other device's and ends `Ok` behind two
/// runs. A compare that counted the word would find the first run's lines
/// in no later run, and the release would fail its `network` step behind
/// six runs on a host that nothing changed.
#[test]
fn a_release_whose_route_read_s_first_run_prints_linkdown_on_the_eni_s_routes_settles_in_two_runs()
{
    let id = "bind::interrupted_listing_tests::\
              a_release_whose_route_read_s_first_run_prints_linkdown_on_the_eni_s_routes_settles_in_two_runs";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = released_beside_another_gateway("linkdown");
        let routes: Vec<&str> = (seen.writes().into_iter())
            .filter(|run| run.starts_with("ip route "))
            .collect();
        assert_eq!(
            (&seen.answer, routes, seen.kept, ran),
            (
                &Ok(()),
                vec![
                    "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 \
                     dev if6",
                    "ip route append 10.9.0.0/16 via 10.0.1.1 dev if6"
                ],
                false,
                vec![2]
            ),
            "(the answer, the route commands, a record standing, the stand-in's runs for each route \
             read) of the release behind {:?}",
            seen.runs
        );
        assert_eq!(
            seen.ended,
            [(Read::Routes, Ended::Listed)],
            "{}",
            settled(&seen.ended)
        );
    });
}

/// What a settled listing run compares of an output leaves out a
/// countdown's count of seconds and the two flags of a link's state, and
/// nothing else. Two outputs that differ in the count behind `expires`, in
/// a count with a minus sign, or in the
/// word `linkdown` or `dead` on a route compare equal. Two that differ in
/// a route that lost its `expires`, in a
/// count with no `sec` behind it, in a line one of them lacks or in the
/// order of two lines do not.
#[test]
fn the_compare_leaves_out_a_countdown_s_count_and_a_link_s_flags_and_nothing_else() {
    let route = "default via fe80::1 dev ens5 proto ra metric 100";
    let prefix = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003";
    let alike = [
        (
            format!("{route} expires 1797sec pref medium\n"),
            format!("{route} expires 1796sec pref medium\n"),
        ),
        (
            format!("{route} expires -3sec pref medium\n"),
            format!("{route} expires -4sec pref medium\n"),
        ),
        (format!("{prefix} linkdown \n"), format!("{prefix} \n")),
        (format!("{prefix} dead linkdown \n"), format!("{prefix} \n")),
    ];
    for (one, other) in &alike {
        assert_eq!(compared(one), compared(other), "{one:?} and {other:?}");
    }
    let apart = [
        (
            format!("{route} expires 1797sec pref medium\n"),
            format!("{route} pref medium\n"),
        ),
        (
            format!("{route} expires 1797 pref medium\n"),
            format!("{route} expires 1796 pref medium\n"),
        ),
        (
            format!("{route} metric 1797sec pref medium\n"),
            format!("{route} metric 1796sec pref medium\n"),
        ),
        (format!("{prefix} \n{route}\n"), format!("{prefix} \n")),
        (
            format!("{prefix} \n{route}\n"),
            format!("{route}\n{prefix} \n"),
        ),
        (format!("{prefix} \n"), format!("{prefix} ")),
    ];
    for (one, other) in &apart {
        assert_ne!(compared(one), compared(other), "{one:?} and {other:?}");
    }
}

/// A line that any run printed is held against every pair that agrees
/// behind it, the second run's lines among them. The capture's IPv4
/// program prints the route of another device whose preferred source is
/// the ENI's address on its second run alone. The third and the fourth run
/// agree, and so do the fifth and the sixth, but neither pair holds the
/// route the second run printed: the read fails behind six runs and the
/// bind is refused with `"ip"`, before any driver write and with no
/// record. A read that held the first run's lines alone would take the
/// third and the fourth run and bind.
#[test]
fn a_bind_whose_capture_lists_a_held_route_on_its_second_run_alone_is_refused_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_lists_a_held_route_on_its_second_run_alone_is_refused_at_the_bound";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_a_held_route("not-second");
        assert_eq!(
            seen.ended,
            [(Read::Capture, Ended::Unsettled)],
            "{}",
            settled(&seen.ended)
        );
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("ip"), false, false, Some("ena"), vec![6]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv4 listing run of a capture)"
        );
    });
}

/// A torn first run and a moving lifetime do not add up to a refusal. The
/// first run of the capture's IPv6 program lacks a route that the complete
/// listing names under the ENI, every later run prints it, and each run
/// prints the expiry of another device's route one second lower than the
/// run before it. The second and the third run agree, and they hold each
/// line of the first under the same compare: the capture judges the whole
/// listing and refuses the bind with `"routes"` behind three runs. A read
/// that held the first run's lines by their bytes would find its expiring
/// route's line in no later run and refuse with `"ip"` behind six.
#[test]
fn a_bind_whose_capture_s_first_run_is_torn_beside_a_moving_lifetime_is_judged_behind_three_runs() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_capture_s_first_run_is_torn_beside_a_moving_lifetime_is_judged_behind_three_runs";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside_an_expiring_route(true, "ticking-first");
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (unverifiable("routes"), false, false, Some("ena"), vec![3]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv6 listing run of a capture)"
        );
    });
}

/// How many reads of a still census stand ready behind the reads a case
/// scripts around the IPv6 program of one capture. A bind that passed that
/// capture reads the census again at its second capture and takes of
/// these, so the case then shows what the bind came to and no census
/// that ran out.
const STILL_BEHIND: usize = 8;

/// Binds the fixture's ENI on a host with IPv6 whose complete IPv6 listing
/// holds [`HELD6`] from the start, with each IPv6 listing run of a capture
/// going through a [`TORN`] stand-in that leaves that route out on the
/// runs `runs` names, under a route census scripted read by read. The
/// address table of a capture settles in two listings, which take four
/// reads of a census that counts no deletion. Each read behind those holds
/// the count of deletions `deletions` gives for it, in order: the read
/// ahead of the IPv6 program's first run, then the read behind each of its
/// runs. The count of routes stands in every read. With `traffic`, the
/// third, the fifth and the sixth count of each read behind the address
/// table's four hold the read's place in the script, so that no two of
/// those reads agree in them; without it, and in the address table's
/// four reads, all three hold zero, since the address table settles
/// under a census of all seven counts.
/// [`STILL_BEHIND`] reads
/// of the last count stand ready behind them. Returns what the bind
/// showed, the count of the stand-in's runs for each IPv6 listing run of a
/// capture, and how many of the scripted reads the bind left untaken.
fn bound_under_a_census(
    runs: &'static str,
    deletions: &[u32],
    traffic: bool,
) -> (Bound, Vec<usize>, usize) {
    let fixture = Fixture::new(4096);
    let last = deletions[deletions.len() - 1];
    let reads: Vec<String> = ([0; 4].iter().chain(deletions))
        .chain(&[last; STILL_BEHIND])
        .enumerate()
        .map(|(read, &deleted)| {
            let moved = if traffic && read >= 4 { read } else { 0 };
            format!("0003 0002 {moved:04x} 0002 {moved:04x} {moved:04x} {deleted:04x}\n")
        })
        .collect();
    let reads: Vec<&str> = reads.iter().map(String::as_str).collect();
    let census = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &reads);
    let (seen, ran) = bound_on(&fixture, Vec::new(), |fixture, kernel| {
        with_ipv6(fixture, kernel, format!("{HELD6}\n{LOOPBACK6_LOCAL}"));
        Some(Torn::of(fixture, Read::Capture6, HELD6, runs))
    });
    (seen, ran, census.left())
}

/// A capture counts a run of its IPv6 program toward the agreement only
/// under a still route census, read ahead of the first run and behind each
/// run. The kernel begins a listing of the IPv6 routes again at the root
/// once the tree changed between two of its replies and passes over as
/// many of the tree's nodes that hold routes as it had finished, so a
/// route that stood throughout is lost where
/// a node ahead of it left meanwhile, and two runs can each lose it and agree. Every
/// such loss has a deletion ahead of it, which the census counts. A route
/// that the complete IPv6 listing names under the ENI stands on the host
/// from the start, and each row scripts the census read by read: only its
/// count of deletions moves, and its count of routes stands.
///
/// In the first row the first two runs print the listings without the
/// route, each across a deletion, and the third and the fourth print them
/// whole under a still census. The capture takes neither of the first two,
/// reads on, judges the whole listing and refuses the bind with `"routes"`
/// behind four runs. A capture that read no census around its IPv6 program
/// would take the first two runs, which agree, and bind; so would one that
/// held the count of routes alone.
///
/// In the second row every run prints the listings without the route,
/// each across a deletion. No two of the six runs stand under a still
/// census, so the read fails and the bind is refused with `"ip"`.
///
/// In the third row the first run alone prints the route, across a
/// deletion, and every later run lacks it under a still census. The first
/// run does not count, and its lines still bind the answer: the runs that
/// agree lack a line it printed, so the read fails behind six runs and the
/// bind is refused with `"ip"`. A read that dropped the lines of a run the
/// census moved across would take the second and the third run and pass
/// that capture.
///
/// In the fourth row every run prints the listings whole and the census
/// moves across the second run alone. The first and the third run stand
/// under a still census and agree, so the capture judges the listing
/// behind three runs: a run the census moved across costs one further
/// run. A read that counted the second run would end behind two runs, and
/// one that began its agreement again behind it would take four.
///
/// In the fifth row every run prints the listings whole and the census
/// counts no deletion, while its third, its fifth and its sixth count
/// move at every read around the runs: the kernel's allocations of
/// destination entries, its cached exceptions and the entries that
/// live, which traffic moves with no change of a table. The census of
/// the runs leaves the three out, so the first two runs count and agree
/// and the capture judges the listing behind two runs. A census of the
/// runs that held one of those counts would count no run and refuse the
/// bind with `"ip"` behind six.
///
/// In the sixth row the first two runs print the listings without the
/// route, the first across a deletion and the second under a still
/// census. The first does not count, so the second, which agrees with it,
/// has no partner in it: the capture reads on, takes the third and the
/// fourth run, which print the listings whole, and refuses the bind with
/// `"routes"` behind four runs. A read that kept a run that does not
/// count as the listing the next run is compared with would take the
/// first two runs and bind.
///
/// Each bind is refused before any driver write and with no record, and
/// takes the census reads of its one capture and none of those that stand
/// ready behind them.
#[test]
fn a_bind_whose_ipv6_capture_runs_across_a_moved_route_census_counts_no_such_run() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_ipv6_capture_runs_across_a_moved_route_census_counts_no_such_run";
    exact_child::run(id, ALONE, || {
        // A row: the stand-in's torn runs, the count of deletions each census read holds, whether
        // the three counts the census of the runs leaves out move, the refusal, the stand-in's
        // runs and how the listing run ended.
        type Row = (
            &'static str,
            &'static [u32],
            bool,
            &'static str,
            usize,
            Ended,
        );
        let rows: [Row; 6] = [
            ("twice", &[0, 1, 2, 2, 2], false, "routes", 4, Ended::Listed),
            (
                "every",
                &[0, 1, 2, 3, 4, 5, 6],
                false,
                "ip",
                6,
                Ended::Unsettled,
            ),
            (
                "later",
                &[0, 1, 1, 1, 1, 1, 1],
                false,
                "ip",
                6,
                Ended::Unsettled,
            ),
            ("never", &[0, 0, 1, 1], false, "routes", 3, Ended::Listed),
            ("never", &[0, 0, 0], true, "routes", 2, Ended::Listed),
            ("twice", &[0, 1, 1, 1, 1], false, "routes", 4, Ended::Listed),
        ];
        let mut ended = Vec::new();
        let (mut shown, mut expected) = (Vec::new(), Vec::new());
        for (runs, deletions, traffic, refusal, ran, end) in rows {
            let (seen, taken, untaken) = bound_under_a_census(runs, deletions, traffic);
            ended.extend(seen.ended.clone());
            shown.push((
                runs,
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver,
                taken,
                untaken,
                seen.ended,
            ));
            expected.push((
                runs,
                unverifiable(refusal),
                false,
                false,
                Some("ena".to_owned()),
                vec![ran],
                STILL_BEHIND,
                vec![(Read::Capture6, end)],
            ));
        }
        assert_eq!(
            shown,
            expected,
            "{}",
            failure(
                &ended,
                "for each row: (the torn runs, the answer, a driver write, a record, the ENI's \
                 driver, the stand-in's runs for each IPv6 listing run of a capture, the scripted \
                 census reads left untaken, how each such listing run ended)"
            )
        );
    });
}

/// The proxy entry of the first of the bind's peers, which lies in the
/// ENI's subnet and is its own next hop, on the ENI's device: the object
/// the proxy listing prints for it inside its array.
const PROXIED: &str = "{\"dst\":\"10.0.1.9\",\"dev\":\"ens6\",\"proxy\":null}";

/// A proxy listing that holds the entry of another address alone, as
/// `ip` prints it: one array on one line.
const LEFT: &str = "[{\"dst\":\"10.0.1.77\",\"dev\":\"ens6\",\"proxy\":null}]";

/// A bind refuses a peer whose next hop the host answers by proxy, and a
/// proxy listing the kernel answered in several replies can lack an entry
/// that stood throughout. The host holds a proxy entry of the first
/// peer's next hop from the start, beside that hop's reachable entry.
///
/// In the first row the first run of the proxy listing prints the entry
/// of another address, which then left, and lacks the hop's: what `ip`
/// prints where that entry left the hop's bucket between two replies and
/// the kernel passed over the hop's. Every later run prints the hop's
/// entry alone. The read runs `ip` again, no two runs in a row agree and
/// hold the line the first run printed, and the bind is refused with
/// `"neighbors"` behind six runs, before any driver write and with no
/// record: proxy runs of one read that print different listings refuse
/// the bind. A
/// bind that read the proxy listing once would find no proxy entry of the
/// hop, take the hop's MAC from its reachable entry and succeed.
///
/// The second row is the control: every run prints the hop's entry, the
/// read settles in two runs, and the bind is refused for the hop itself,
/// with `Neighbor`, behind those two runs and one of the ordinary
/// listing.
#[test]
fn a_bind_whose_proxy_listing_s_first_run_lacks_the_hop_s_entry_reads_again_and_is_refused() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_proxy_listing_s_first_run_lacks_the_hop_s_entry_reads_again_and_is_refused";
    exact_child::run(id, ALONE, || {
        let hop = format!("{:?}", BindError::Eni(EniError::Neighbor(PEERS[0])));
        let rows = [
            (
                "first",
                unverifiable("neighbors"),
                vec![6],
                vec![(Read::Neighbors, Ended::Unsettled)],
            ),
            (
                "never",
                Err(hop),
                vec![2, 1],
                vec![(Read::Neighbors, Ended::Listed); 2],
            ),
        ];
        let mut ended = Vec::new();
        let (mut shown, mut expected) = (Vec::new(), Vec::new());
        for (runs, answer, ran, ends) in rows {
            let (seen, taken) = bound_beside(Vec::new(), |fixture, _| {
                fs::create_dir_all(fixture.root.join("proxy"))
                    .expect("premise: the directory of the proxy entries is made");
                let proxied = Entry::at("10.0.1.9").flag("proxy").line();
                fs::write(fixture.root.join("proxy/ens6"), proxied)
                    .expect("premise: the hop's proxy entry is written");
                Some(Torn::swapping(
                    fixture,
                    Read::Neighbors,
                    PROXIED,
                    LEFT,
                    runs,
                ))
            });
            ended.extend(seen.ended.clone());
            shown.push((
                runs,
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver,
                taken,
                seen.ended,
            ));
            expected.push((
                runs,
                answer,
                false,
                false,
                Some("ena".to_owned()),
                ran,
                ends,
            ));
        }
        assert_eq!(
            shown,
            expected,
            "{}",
            failure(
                &ended,
                "for each row: (the runs that print the other entry, the answer, a driver write, a \
                 record, the ENI's driver, the stand-in's runs for each neighbor listing run, how \
                 each such listing run ended)"
            )
        );
    });
}

/// A host without IPv6 has no route census, and a capture asks it for
/// none. Such a host has neither `if_inet6` nor `rt6_stats`, and the
/// fixture's is taken away here. The capture feeds its IPv6 program an
/// input of zero bytes there, and such a run takes no reading: each of the
/// bind's two captures settles in two runs of that program, which print
/// nothing, and the bind succeeds. A settled listing run that took a
/// reading around every run would fail the IPv6 read for the census it
/// cannot open and refuse the bind with `"ip"`, on every host without
/// IPv6.
#[test]
fn a_bind_on_a_host_without_ipv6_and_without_its_census_reads_none_and_succeeds() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_on_a_host_without_ipv6_and_without_its_census_reads_none_and_succeeds";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside(Vec::new(), |fixture, _| {
            let net = fixture.root.join("proc/thread-self/net");
            assert!(
                !net.join("if_inet6").exists(),
                "premise: the fixture's host has no IPv6"
            );
            fs::remove_file(net.join("rt6_stats"))
                .expect("premise: the fixture's census is taken away");
            Some(Torn::of(fixture, Read::Capture6, HELD6, "never"))
        });
        assert_eq!(
            seen.ended,
            [
                (Read::Capture6, Ended::Listed),
                (Read::Capture6, Ended::Listed)
            ],
            "{}",
            settled(&seen.ended)
        );
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                ran
            ),
            (Ok(()), true, true, Some("vfio-pci"), vec![2, 2]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
             IPv6 listing run of a capture)"
        );
    });
}
