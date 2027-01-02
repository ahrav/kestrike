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
//! ends with status 0. The three programs of a capture that list routes and
//! rules, a release's route read and the proxy listing of a bind's
//! neighbor read are
//! therefore settled listing runs ([`Kernel::start_settled_listing`]),
//! which run the program again until two runs that count, with no run
//! that counts between them, agree and hold each
//! line or element of the runs before them. Cases of this file put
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
//! IPv6 takes the census away. The case
//! `a_capture_holds_the_census_of_the_kernel_s_listing_to_the_reading_behind_the_kept_run`
//! scripts it the same way through one capture that returns a state, on
//! through the readings around the capture's read of the kernel's own
//! listing of the IPv6 routes.
//!
//! The proxy listing of a bind's neighbor read is one JSON array on one
//! line, and the kernel flags no listing of proxy entries either. The two
//! cases of that listing put it through a [`TORN6`] stand-in, fed the
//! command the read feeds `ip`, which prints another array in that line's
//! place on the runs the case names.

use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::binder::{BindError, BindRequest, Binder, EniRequest, mappings_path};
use super::binder_tests::{ALLOWLISTED, PEERS, bind_eni, new_binder, observed};
use super::eni::{EniError, SHOWS6};
use super::eni_tests::table_reads;
use super::fake_links::{self, Link};
use super::fake_neighbors::{Entry, PROXIES_OF_NO_DEVICE, READ};
use super::fake_routes::{self, Route, Rule};
use super::fixture::{
    ENI, ENI_BDF, ENS6_LOCAL, FakeKernel, FakeMetadata, Fixture, ROUTE_READ, one_answer,
    spawn_quiet,
};
use super::host::{
    Census, Fed, Held, Kernel, Started, SysfsKernel, Unit, compared, run_once_finished,
};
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
/// the first, `second-fourth` for the second and the fourth run alone; any
/// other word tears no run. A torn run prints what `ip`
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
const TORN: &str = "runs=0; [ -f \"$1\" ] && runs=$(wc -l < \"$1\"); echo run >> \"$1\"; \
     moved() { case \"$1:$runs\" in \
     ticking*) sed \"s/expires 3000sec/expires $((3000 - runs))sec/g\" ;; \
     linkdown:0) sed 's/ metric 1003 $/ metric 1003 linkdown /' ;; \
     *) cat ;; esac; }; \
     case \"$3:$((runs % 2)):$runs\" in \
     first:0:0 | odd:0:* | ticking-odd:0:* | ticking-first:0:0 | later:*:[!0]* \
     | second-fourth:1:[13] | not-second:0:* | not-second:1:[!1]*) \
     grep -v -F -- \"$2\" ;; \
     *) cat ;; esac | moved \"$3\"";

/// The stand-in for an `ip` whose output is one array of the tool's JSON
/// for each command, a capture's IPv6 program or a listing of a bind's
/// neighbor read, as `sh` runs it. It
/// notes its run as one line of the file its first argument names and
/// reads its input, the commands, to their end, as `ip` does. It then
/// prints the file its second argument names, the arrays whole, or, on a
/// torn run, the file its third argument names: the same arrays without
/// one element, or with another array in the place of one. Its fourth
/// argument names the torn runs as the third
/// argument of [`TORN`] does: `first`, `later`, `ticking-odd` and
/// `ticking-first` tear the runs they tear there, `twice` tears the first
/// and the second run alone, `second-third` the second and the third run
/// alone and `every` every run, and any other word
/// tears no run. Where
/// that argument starts with `ticking`, each run prints a member
/// `expires` of 3000 one lower than the run before it, as `ip` prints a
/// route's expiry one second later.
const TORN6: &str = "runs=0; [ -f \"$1\" ] && runs=$(wc -l < \"$1\"); echo run >> \"$1\"; \
     cat > /dev/null; \
     case \"$4:$((runs % 2)):$runs\" in \
     first:0:0 | ticking-odd:0:* | ticking-first:0:0 | later:*:[!0]* | twice:?:[01] \
     | second-third:?:[12] | every:*) \
     listed=\"$3\" ;; \
     *) listed=\"$2\" ;; esac; \
     case \"$4\" in \
     ticking*) sed \"s/\\\"expires\\\":3000/\\\"expires\\\":$((3000 - runs))/g\" \"$listed\" ;; \
     *) cat \"$listed\" ;; esac";

/// The stand-in for an `ip` that prints what one run after another of a
/// settled listing run reads, as `sh` runs it. It notes its run as one
/// line of the file its first argument names, reads its input to its
/// end, and prints the file of the directory its second argument names
/// that the count of the runs before it names, `0` for the first run, or
/// the file `last` where the directory holds none of that name.
const SCRIPTED: &str = "runs=0; [ -f \"$1\" ] && runs=$(wc -l < \"$1\"); echo run >> \"$1\"; \
     cat > /dev/null; \
     if [ -f \"$2/$runs\" ]; then cat \"$2/$runs\"; else cat \"$2/last\"; fi";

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
    /// A capture's JSON listings of the host's links and its IPv4 rules.
    CaptureRules,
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
    /// two runs that count, with no run that counts between them, that
    /// agree and hold each line or element of the runs before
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
                    && (error.to_string())
                        .starts_with("no two runs of the settled listing run that count") =>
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

/// A listing run of the binder that goes through a [`TORN`] or a
/// [`TORN6`] stand-in which
/// the tool runner starts itself: once for a plain listing run, and once
/// for each run of a settled one.
struct Torn {
    /// The listing run the stand-in stands in for.
    read: Read,
    /// The line a torn run leaves out, or, for a stand-in that prints
    /// arrays, the element a torn run leaves out of one of them or the
    /// text that tells the line it prints `other` in the place of.
    line: &'static str,
    /// The array a torn run of a stand-in that prints arrays prints in
    /// the place of each line that holds `line`; none for a stand-in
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

    /// The stand-in of `read`, a listing run that prints arrays, under
    /// `fixture`'s root, which prints the array `other` in the place of
    /// each line that holds `line` on the runs `runs` names. The kernel
    /// resumes a listing of proxy entries within a bucket by a count of
    /// the entries it has passed, so an entry that leaves the bucket
    /// between two replies makes it pass over a later entry, which stood
    /// throughout: `ip` then prints an array that holds the entry that
    /// left and lacks the later one, and nothing on its standard error.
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

    /// Starts the stand-in for the next listing run of printed lines, a
    /// capture's IPv4 program or the route listings of a restore's route
    /// read: through the runner's
    /// settled listing run where the binder asked for one, and through its
    /// plain listing run where it did not. The stand-in is fed the fake's
    /// listing, which it prints, so the runner's input is that listing
    /// and not the run's commands. The binder holds no such run
    /// to a census.
    fn start(&self, settled: bool) -> io::Result<Box<dyn Started>> {
        crate::exact_child::child_only();
        assert!(
            self.other.is_none(),
            "premise: a stand-in that is fed the fake's listing prints nothing in the place of a \
             line it leaves out"
        );
        let at = self.starts.replace(self.starts.get() + 1);
        let noted = self.noted.join(at.to_string());
        let noted = noted
            .to_str()
            .expect("premise: the fixture's path is UTF-8");
        let args = ["-c", TORN, "ip", noted, self.line, self.runs, "-batch", "-"];
        match settled {
            true => RUNNER.start_settled_listing("sh", &args, None),
            false => RUNNER.start_listing("sh", &args, None),
        }
    }

    /// Starts the stand-in of a listing run that prints arrays, a
    /// capture's IPv6 program or a listing of a bind's neighbor read, for
    /// the next listing run, as [`start`](Self::start) starts one of
    /// printed lines: a [`TORN6`] stand-in that prints `listing`, the
    /// arrays the fake printed for the run, and on a torn run the same
    /// arrays without the element `line`, or, for a stand-in that holds
    /// `other`, with that array in the place of each line that holds
    /// `line`. The stand-in is fed the run's
    /// commands, since a settled listing run reads the count and the
    /// kind of its arrays from them, and takes the readings of `census`,
    /// the census the binder holds that run to, by that input.
    fn start_arrays<'k>(
        &self,
        settled: bool,
        listing: &str,
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        crate::exact_child::child_only();
        assert!(
            !self.runs.starts_with("ticking") || listing.contains("\"expires\":3000"),
            "premise: the arrays of a ticking run hold the member `expires` of 3000 that the \
             stand-in counts down"
        );
        let at = self.starts.replace(self.starts.get() + 1);
        let file = |name: &str| {
            let path = self.noted.join(format!("{at}{name}"));
            path.to_str()
                .expect("premise: the fixture's path is UTF-8")
                .to_owned()
        };
        let (noted, whole, torn) = (file(""), file(".whole"), file(".torn"));
        fs::write(&whole, listing).expect("premise: the whole arrays are written");
        let replaced: String = match self.other {
            Some(other) => (listing.split_inclusive('\n'))
                .map(|line| match line.contains(self.line) {
                    true => format!("{other}\n"),
                    false => line.to_owned(),
                })
                .collect(),
            None => without(listing, self.line),
        };
        fs::write(&torn, replaced).expect("premise: the torn arrays are written");
        let args = [
            "-c", TORN6, "ip", &noted, &whole, &torn, self.runs, "-batch", "-",
        ];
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

/// `listing`, the arrays of a run, without `element` and without the
/// comma that parts it from its neighbor in its array. Arrays that hold
/// no such element stay whole, as a [`TORN`] stand-in leaves out no line
/// where none holds its text.
fn without(listing: &str, element: &str) -> String {
    let parted = [format!("{element},"), format!(",{element}")];
    let held =
        (parted.iter().map(String::as_str).chain([element])).find(|text| listing.contains(text));
    held.map_or_else(|| listing.to_owned(), |held| listing.replacen(held, "", 1))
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
            (["-json", "link", "show"], _) => Read::Links,
            (["-json", "-details", "-N", "-batch", "-"], _) => Read::Addresses,
            (["-4", "-json", "-details", "-N", "-batch", "-"], _) => Read::CaptureRules,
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
                // A run that prints arrays, a capture's IPv6 program, its program of the links and
                // the IPv4 rules or a listing of a neighbor
                // read, has a stand-in that is fed the commands, as `ip` is, and prints the fake's
                // arrays from a file: the runner compares that run's output by the binder's own
                // input and takes its readings of the census by it. Every other stand-in is fed
                // the fake's listing, and the binder holds no such run to a census.
                let fed = match read {
                    Read::Capture6 | Read::CaptureRules | Read::Neighbors => {
                        (torn.start_arrays(self.settled, &listing, self.census))
                            .map(|stand_in| stand_in.feed(input))
                    }
                    _ => {
                        assert!(
                            self.census.is_none(),
                            "premise: no census holds a run whose stand-in is fed the fake's listing"
                        );
                        (torn.start(self.settled)).map(|stand_in| stand_in.feed(&listing))
                    }
                };
                match fed {
                    Ok(run) => Box::new(Noted {
                        kernel: self.kernel,
                        read,
                        run,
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
    /// A run of keyed proxy lookups, told by its `-force`, is no listing the
    /// case stands in for: the fake answers it from the entries the host
    /// holds, whatever the stand-ins of the listings leave out.
    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        if args.contains(&"-force") {
            return self.inner.start_listing(program, args, stdout);
        }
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
    /// around its runs. The census goes to that runner only where the
    /// case's stand-in is the capture's IPv6 program's and the program
    /// started is that program, told by its arguments as the feed tells
    /// it: that program is the one run the binder gives a census. Every
    /// other settled start is held to the census it was handed by its one
    /// answer, so a census handed to another program is read there, and a
    /// reading that fails fails that program's read.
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
        let torn = args.contains(&"-6")
            && (self.torn.as_ref()).is_some_and(|torn| torn.read == Read::Capture6);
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
/// `ended` holds the [`Ended`] of each stand-in's run, and `lookups` the
/// count of the runs of keyed proxy lookups the bind fed.
struct Bound {
    answer: Result<(), String>,
    wrote: bool,
    recorded: bool,
    driver: Option<String>,
    unused: Vec<Read>,
    ended: Vec<(Read, Ended)>,
    lookups: usize,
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
        lookups: binder.kernel.inner.lookups.borrow().len(),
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
/// listing, its listing of the links and the IPv4 rules and its address
/// listing each refuse the bind where `ip` flags them, as a failed run of
/// `ip` does, before any driver write and with no record.
#[test]
fn a_bind_whose_capture_ip_flags_as_interrupted_is_refused_before_any_driver_write() {
    for read in [
        Read::Capture,
        Read::Capture6,
        Read::CaptureRules,
        Read::Addresses,
    ] {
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
    for read in [
        Read::Capture,
        Read::Capture6,
        Read::CaptureRules,
        Read::Addresses,
    ] {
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
        (Read::CaptureRules, ""),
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
                (Read::CaptureRules, Ended::Listed),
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
/// as a router advertisement makes one, 3000 seconds ahead of its
/// expiry: the listing of every table prints its member `expires`.
fn expiring6() -> Route {
    (Route::to("2001:db8:5::/64").dev("ens5").protocol(9))
        .metric(100)
        .behind(",\"expires\":3000")
}

/// A route that the listing of every table names under the fixture's ENI
/// and that is none of the kernel's own entries for it, as the element
/// the fixture prints for `Route::to("2001:db8:50::/64").dev("ens6")`: a
/// capture that lists it refuses the bind with `"routes"`.
const HELD6: &str = "{\"type\":\"1\",\"dst\":\"2001:db8:50::/64\",\"dev\":\"ens6\",\"table\":\"254\",\
                     \"protocol\":\"3\",\"scope\":\"0\",\"metric\":1024,\"flags\":[],\"pref\":\"medium\"}";

/// The `if_inet6` line of the ENI's link-local address, and the address
/// as `ip` prints it.
const LINK_LOCAL6: &str = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n";
const ADDRESS6: &str = "fe80::811:22ff:fe33:4455";

/// The kernel's own IPv6 entries of the ENI and of the loopback device,
/// which a capture admits.
fn own6() -> Vec<Route> {
    vec![
        Route::link_local("ens6"),
        Route::local("::1", "lo"),
        Route::local(ADDRESS6, "ens6"),
        Route::multicast("ens6"),
    ]
}

/// Binds the fixture's ENI on a host with IPv6 whose listing of every
/// IPv6 table holds [`expiring6`] from the start, and [`HELD6`] behind it
/// where `held` is set, with each IPv6 listing run of a capture going
/// through a [`TORN6`] stand-in that leaves [`HELD6`] out on the runs
/// `runs` names. The ENI holds its one link-local address and the
/// kernel's own entries for it, which a capture admits.
fn bound_beside_an_expiring_route(held: bool, runs: &'static str) -> (Bound, Vec<usize>) {
    bound_beside(Vec::new(), |fixture, kernel| {
        fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL6);
        let mut routes = vec![expiring6()];
        if held {
            routes.push(Route::to("2001:db8:50::/64").dev("ens6"));
        }
        routes.extend(own6());
        kernel.routes6.replace(routes);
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
                seen.failed_naming("hold each line or element of the runs before them"),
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
/// its expiry as the number of the route's member `expires`: each run of
/// the capture's IPv6
/// program prints it one lower than the run before it, so no two
/// runs print the same bytes, and nothing of the table changed. Each
/// capture of the bind settles on its first two runs and the bind
/// succeeds. A read that compared the bytes, as one that compared the
/// program's three lines does, would find no two runs that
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

/// The compare leaves out a countdown's count and no element of a route. Each run
/// of the capture's IPv6 program prints the expiry of another device's
/// route one lower than the run before it, and the odd runs also
/// leave out a route that the listing of every table names under the ENI. No two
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

/// A rule of the host's IPv6 rules that names the fixture's ENI, as the
/// element the fixture prints for `Rule::lookup(32765, 7).iif("ens6")`: a
/// capture that lists it refuses the bind with `"rules"`.
const RULE6: &str =
    "{\"priority\":32765,\"src\":\"all\",\"iif\":\"ens6\",\"table\":\"7\",\"protocol\":\"3\"}";

/// An IPv4 rule that selects by a name no link of the fixture's host
/// holds, as `ip -4 -o rule show` prints it, and the element the tool's
/// JSON listing holds for it: a capture that lists the element refuses
/// the bind with `"rules"`.
const LOST_RULE: &str = "32765:\tfrom all iif uplink0 lookup 7\n";
const LOST_RULE4: &str =
    "{\"priority\":32765,\"src\":\"all\",\"iif\":\"uplink0\",\"table\":\"7\",\"protocol\":\"0\"}";

/// The capture's program of the links and the IPv4 rules is a settled
/// listing run as its two other programs of routes and rules are. An
/// IPv4 rule that selects by a name no link holds stands on the host
/// from the start. The first run of the program prints the two arrays
/// without that rule, as `ip` prints them where a removal between two
/// replies made the kernel pass over it, and every later run prints them
/// whole. The read runs the program again until two runs in a row agree,
/// so the capture judges the whole listing and refuses the bind with
/// `"rules"`, before any driver write and with no record, behind three
/// runs. A capture that read the program as one plain listing run would
/// pass the rule and bind.
#[test]
fn a_bind_whose_json_rule_listing_s_first_run_leaves_out_a_rule_reads_again_and_is_refused() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_json_rule_listing_s_first_run_leaves_out_a_rule_reads_again_and_is_refused";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside(Vec::new(), |fixture, kernel| {
            let rules = format!(
                "0:\tfrom all lookup local\n{LOST_RULE}32766:\tfrom all lookup main\n\
                 32767:\tfrom all lookup default\n"
            );
            // The stand-in leaves the rule out by its text in the fixture's JSON listing.
            let listed = fake_routes::rules4_json(&rules);
            assert_ne!(
                without(&listed, LOST_RULE4),
                listed,
                "premise: a torn run's rule array lacks the rule that the whole array holds"
            );
            let mut outputs = kernel.outputs.borrow_mut();
            outputs.insert("ip -4 -o rule show".to_owned(), Some(rules));
            Some(Torn::of(fixture, Read::CaptureRules, LOST_RULE4, "first"))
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
             listing run of a capture's links and IPv4 rules)"
        );
    });
}

/// The capture's IPv6 program is a settled listing run as its IPv4 program
/// is. The host has IPv6, and a rule of its IPv6 rules names the ENI from
/// the start. The first run of the IPv6 program prints the listings
/// without that rule, as `ip` prints them where a removal between two
/// replies made the kernel pass over it, and every later run prints them
/// whole. The read runs the program again until two runs in a row agree,
/// so the capture judges the whole listing and refuses the bind with
/// `"rules"`, before any driver write and with no record, behind three
/// runs. A capture that read its IPv6 program as one plain listing run
/// would pass the rule. A read that compared the program's three lines
/// would hold the first run's rule listing, a line no later run prints,
/// against every pair and refuse with `"ip"` behind six runs: the rule
/// that joins is an element the later runs hold beside each element of
/// the first.
#[test]
fn a_bind_whose_ipv6_capture_s_first_run_leaves_out_a_rule_reads_again_and_is_refused() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_ipv6_capture_s_first_run_leaves_out_a_rule_reads_again_and_is_refused";
    exact_child::run(id, ALONE, || {
        let (seen, ran) = bound_beside(Vec::new(), |fixture, kernel| {
            fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL6);
            kernel.routes6.replace(own6());
            let mut rules = fake_routes::host_rules();
            rules.insert(1, Rule::lookup(32765, 7).iif("ens6"));
            kernel.rules6.replace(rules);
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

/// The commands of a run that lists routes as printed lines, as a
/// capture's IPv4 program and a release's route read are fed them.
const ROUTES_SHOWN: &str = "route show table all\n";

/// What a settled listing run compares of an output of printed lines
/// leaves out a countdown's count of seconds and the two flags of a
/// link's state, and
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
        assert_eq!(
            compared(one, ROUTES_SHOWN),
            compared(other, ROUTES_SHOWN),
            "{one:?} and {other:?}"
        );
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
        assert_ne!(
            compared(one, ROUTES_SHOWN),
            compared(other, ROUTES_SHOWN),
            "{one:?} and {other:?}"
        );
    }
}

/// The compare keeps a device's name, whatever it spells. `ip` prints
/// `linkdown` and `dead` as flags of a route, and a device can carry
/// either word as its name. A rule's line, which its priority leads, holds
/// no flag and is compared as printed: two rules that select by the
/// devices `dead` and `linkdown` compare apart. On a route's line the word
/// behind `dev` is the device's name: two routes on those two devices
/// compare apart, in a route's own device and in a next hop's. The same
/// two words behind the name are the flags, and are still left out, the
/// flag `dead` behind the device `dead` among them. A device named `dev`
/// opens no further name, so a flag behind it is left out, and one named
/// `expires` opens no count, so the word behind it counts as printed. A
/// compare that leaves
/// the two words out wherever they stand finds each of the three pairs
/// alike.
#[test]
fn the_compare_keeps_a_device_s_name_that_spells_a_flag_of_a_link_s_state() {
    let rule = |device: &str| {
        format!("0:\tfrom all lookup local\n32765:\tfrom all iif {device} lookup 7\n")
    };
    let route = |device: &str| format!("10.9.0.0/16 via 10.0.1.1 dev {device} metric 5 \n");
    let hops = |device: &str| {
        format!(
            "10.9.0.0/16 metric 5 \\\tnexthop via 10.0.1.1 dev {device} weight 1 \
             \\\tnexthop via 10.0.2.1 dev ens5 weight 1 \n"
        )
    };
    // A rule's line, a route's and a multipath route's, each on `device`.
    let lines = |device: &str| [rule(device), route(device), hops(device)];
    let named = ["a rule's device", "a route's device", "a next hop's device"];
    for (what, (dead, linkdown)) in
        (named.into_iter()).zip(lines("dead").iter().zip(&lines("linkdown")))
    {
        assert_ne!(
            compared(dead, ROUTES_SHOWN),
            compared(linkdown, ROUTES_SHOWN),
            "{what}: the devices `dead` and `linkdown`"
        );
    }
    let flagged = [
        "10.9.0.0/16 via 10.0.1.1 dev dead metric 5 dead linkdown \n",
        "10.9.0.0/16 via 10.0.1.1 dev dead metric 5 linkdown \n",
        "10.9.0.0/16 via 10.0.1.1 dev dead dead metric 5 \n",
    ];
    for line in flagged {
        assert_eq!(
            compared(line, ROUTES_SHOWN),
            compared(&route("dead"), ROUTES_SHOWN),
            "{line:?}: a flag behind the name of the device `dead`"
        );
    }
    assert_eq!(
        compared("10.9.0.0/16 dev dev dead \n", ROUTES_SHOWN),
        compared("10.9.0.0/16 dev dev \n", ROUTES_SHOWN),
        "a flag behind the name of the device `dev`"
    );
    assert_ne!(
        compared("10.9.0.0/16 dev expires 30sec \n", ROUTES_SHOWN),
        compared("10.9.0.0/16 dev expires 40sec \n", ROUTES_SHOWN),
        "a word behind the name of the device `expires`"
    );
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
/// first run of the capture's IPv6 program lacks a route that the listing
/// of every table names under the ENI, every later run prints it, and each run
/// prints the expiry of another device's route one lower than the
/// run before it. The second and the third run agree, and they hold each
/// element of the first under the same compare: the capture judges the whole
/// listing and refuses the bind with `"routes"` behind three runs. A read
/// that held the first run's elements by their bytes would find its expiring
/// route in no later run and refuse with `"ip"` behind six.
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

/// Binds the fixture's ENI on a host with IPv6 whose listing of every
/// IPv6 table
/// holds [`HELD6`] from the start, with each IPv6 listing run of a capture
/// going through a [`TORN6`] stand-in that leaves that route out on the
/// runs `runs` names, under a route census scripted read by read. The ENI
/// holds its one link-local address and the kernel's own entries for it,
/// which a capture admits. The
/// address table of a capture settles in two listings, which take four
/// reads of a census in which no count moves. Each read behind those holds
/// the census's count at the place `place` raised by what `moved` gives
/// for the read, in order: the read
/// ahead of the IPv6 program's first run, then the read behind each of its
/// runs. At the seventh place that count is the count of deletions, which
/// stands at zero behind the address table; the first, the second and the
/// fourth count stand at three, two and two. Every other count stands in
/// every read. With `traffic`, the
/// third, the fifth and the sixth count of each read behind the address
/// table's four hold the read's place in the script, so that no two of
/// those reads agree in them; without it, and in the address table's
/// four reads, all three hold zero, since the address table settles
/// under a census of all seven counts. The host's own listing of its IPv6
/// routes is taken away, so that each read of the script is one around
/// the address table or around the IPv6 program: with that listing in
/// place the bind's check of the device behind a capture's turn-down
/// settles it under the census as well. Each row's capture ends at its
/// IPv6 program or at that program's listing, ahead of its own read of
/// the kernel's listing.
/// [`STILL_BEHIND`] reads
/// of the last count stand ready behind them. Returns what the bind
/// showed, the count of the stand-in's runs for each IPv6 listing run of a
/// capture, and how many of the scripted reads the bind left untaken.
fn bound_under_a_census(
    runs: &'static str,
    place: usize,
    moved: &[usize],
    traffic: bool,
) -> (Bound, Vec<usize>, usize) {
    let fixture = Fixture::new(4096);
    let last = moved[moved.len() - 1];
    let reads: Vec<String> = ([0; 4].iter().chain(moved))
        .chain(&[last; STILL_BEHIND])
        .enumerate()
        .map(|(read, &by)| {
            let busy = if traffic && read >= 4 { read } else { 0 };
            let mut counts = [3, 2, busy, 2, busy, busy, 0];
            counts[place] += by;
            let counts = counts.map(|count| format!("{count:04x}"));
            format!("{}\n", counts.join(" "))
        })
        .collect();
    let reads: Vec<&str> = reads.iter().map(String::as_str).collect();
    let census = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &reads);
    let (seen, ran) = bound_on(&fixture, Vec::new(), |fixture, kernel| {
        fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL6);
        fs::remove_file(fixture.root.join("proc/thread-self/net/ipv6_route"))
            .expect("premise: the fixture's route table stands beside its address table");
        let mut routes = vec![Route::to("2001:db8:50::/64").dev("ens6")];
        routes.extend(own6());
        kernel.routes6.replace(routes);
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
/// that the listing of every IPv6 table names under the ENI stands on the host
/// from the start, and each row scripts the census read by read: in the
/// first six rows only its count of deletions moves, and its count of
/// routes stands.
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
/// run does not count, and its elements still bind the answer: the runs that
/// agree lack an element it printed, so the read fails behind six runs and the
/// bind is refused with `"ip"`. A read that dropped the elements of a run the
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
/// The last three rows are the fourth with another count moved across
/// the second run, each alone: the first count of the file, the tables'
/// nodes, the second, the nodes that hold routes, and the fourth, the
/// routes. With the count of deletions, which the fourth row moves, they
/// are the four counts the census of the runs holds. In each the second
/// run does not count and the capture judges the listing behind three
/// runs. A census of the runs that left one of the four out would count
/// that row's second run and end behind two.
///
/// Each bind is refused before any driver write and with no record, and
/// takes the census reads of its one capture and none of those that stand
/// ready behind them.
#[test]
fn a_bind_whose_ipv6_capture_runs_across_a_moved_route_census_counts_no_such_run() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_ipv6_capture_runs_across_a_moved_route_census_counts_no_such_run";
    exact_child::run(id, ALONE, || {
        // A row: the stand-in's torn runs, the place of the census's count that moves, what each
        // census read adds to that count, whether the three counts the census of the runs leaves
        // out move, the refusal, the stand-in's runs and how the listing run ended.
        type Row = (
            &'static str,
            usize,
            &'static [usize],
            bool,
            &'static str,
            usize,
            Ended,
        );
        let rows: [Row; 9] = [
            (
                "twice",
                6,
                &[0, 1, 2, 2, 2],
                false,
                "routes",
                4,
                Ended::Listed,
            ),
            (
                "every",
                6,
                &[0, 1, 2, 3, 4, 5, 6],
                false,
                "ip",
                6,
                Ended::Unsettled,
            ),
            (
                "later",
                6,
                &[0, 1, 1, 1, 1, 1, 1],
                false,
                "ip",
                6,
                Ended::Unsettled,
            ),
            ("never", 6, &[0, 0, 1, 1], false, "routes", 3, Ended::Listed),
            ("never", 6, &[0, 0, 0], true, "routes", 2, Ended::Listed),
            (
                "twice",
                6,
                &[0, 1, 1, 1, 1],
                false,
                "routes",
                4,
                Ended::Listed,
            ),
            ("never", 0, &[0, 0, 1, 1], false, "routes", 3, Ended::Listed),
            ("never", 1, &[0, 0, 1, 1], false, "routes", 3, Ended::Listed),
            ("never", 3, &[0, 0, 1, 1], false, "routes", 3, Ended::Listed),
        ];
        let mut ended = Vec::new();
        let (mut shown, mut expected) = (Vec::new(), Vec::new());
        for (runs, place, moved, traffic, refusal, ran, end) in rows {
            let (seen, taken, untaken) = bound_under_a_census(runs, place, moved, traffic);
            ended.extend(seen.ended.clone());
            shown.push((
                runs,
                place,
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
                place,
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
                "for each row: (the torn runs, the place of the count that moves, the answer, a \
                 driver write, a record, the ENI's \
                 driver, the stand-in's runs for each IPv6 listing run of a capture, the scripted \
                 census reads left untaken, how each such listing run ended)"
            )
        );
    });
}

/// A capture holds the census that its read of the kernel's own listing
/// of the IPv6 routes stood under to the reading behind the kept run of
/// its IPv6 program, and to no earlier reading of that program's census.
/// The stand-in prints three equal outputs, and the census counts one
/// deletion across the second run and stands before it and behind it.
/// The first run counts under the earlier counts; the second does not
/// count; the third counts under the later ones and agrees with the
/// first, so the third is the kept run and its reading holds the later
/// counts; and the kernel's listing settles under those. The capture
/// returns a state behind three runs of the stand-in, which tears none,
/// and takes each of the twelve scripted readings and no more: four
/// around the two listings of the address table, one ahead of the
/// program's first run, one behind each of its three runs, and four
/// around the two listings of the kernel's route table. The host's own
/// listing of its IPv6 routes stands, the root entries of two tables,
/// beside a listing of `ip` that holds the kernel's own entries of the
/// ENI.
///
/// The wrong builds this rejects keep an earlier reading of the program's
/// census: the one behind the first run that completed, or the one ahead
/// of it. Each holds the earlier counts, the listing's census differs
/// from them by the deletion, and such a capture refuses with
/// `"ipv6_route"`. Each case of `eni_tests` that scripts the census around
/// the two views reads it around the fake kernel's one answer, where the
/// reading ahead of the run and the one behind it are equal, and passes
/// those builds.
#[test]
fn a_capture_holds_the_census_of_the_kernel_s_listing_to_the_reading_behind_the_kept_run() {
    let id = "bind::interrupted_listing_tests::\
              a_capture_holds_the_census_of_the_kernel_s_listing_to_the_reading_behind_the_kept_run";
    exact_child::run(id, ALONE, || {
        let fixture = Fixture::new(4096);
        let counts = |deleted: u32| format!("0003 0002 0000 0002 0000 0000 {deleted:04x}\n");
        let (earlier, later) = (counts(0), counts(1));
        let reads: Vec<&str> = (std::iter::repeat_n(earlier.as_str(), 6))
            .chain(std::iter::repeat_n(later.as_str(), 6))
            .collect();
        let census = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &reads);
        let kernel = FakeKernel::new(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL6);
        kernel.routes6.replace(own6());
        let torn = Torn::of(&fixture, Read::Capture6, HELD6, "never");
        let binder = stood_in(&fixture, kernel, Vec::new(), Some(torn));
        let state = (binder.host.net_state(&binder.kernel, "ens6")).map(drop);
        let ran = binder.kernel.torn.as_ref().map_or_else(Vec::new, Torn::ran);
        let ended = binder.kernel.ended.take();
        assert_eq!(
            (state, ran, census.left(), ended.as_slice()),
            (Ok(()), vec![3], 0, &[(Read::Capture6, Ended::Listed)][..]),
            "{}",
            failure(
                &ended,
                "(the capture, the stand-in's runs for its IPv6 listing run, the scripted census \
                 reads left untaken, how that listing run ended)"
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

/// A proxy listing that holds no entry, as `ip` prints it.
const NONE_LISTED: &str = "[]";

/// A bind refuses a peer whose next hop has a proxy entry on the ENI's
/// device or on none, and a
/// proxy listing the kernel answered in several replies can lack an entry
/// that stood throughout. The host holds a proxy entry of the first
/// peer's next hop from the start, beside that hop's reachable entry. The
/// lookup of the two hops shows each absent, as where the entry left
/// ahead of it, so the listing alone can refuse the bind here, and no row
/// feeds a run of lookups: a listed entry refuses ahead of the lookup.
///
/// In the first row the first run of the proxy listing prints the entry
/// of another address, which then left, and lacks the hop's: what `ip`
/// prints where that entry left the hop's bucket between two replies and
/// the kernel passed over the hop's. Every later run prints the hop's
/// entry alone. The read runs `ip` again, no two runs in a row agree and
/// hold the entry the first run printed, and the bind is refused with
/// `"neighbors"` behind six runs, before any driver write and with no
/// record: two runs that agree and lack a proxy entry that a run of the
/// read before them printed do not settle it, and here no later pair
/// holds that entry inside the six. A
/// bind that read the proxy listing once would find no proxy entry of the
/// hop, take the hop's MAC from its reachable entry and succeed.
///
/// In the second row the first run prints an array of no entry and
/// every later run the hop's entry alone. The first run printed no entry
/// for a later run to hold, so the second and the third run agree and
/// the read settles on the third: the bind is refused for the hop
/// itself, with `Neighbor`, behind those three runs and one of the
/// ordinary listing. A read that handed out the first run's listing
/// would find no proxy entry of the hop and bind, and one that compared
/// a listing as its one printed line would hold the first run's line
/// against every pair and refuse with `"neighbors"` behind six runs.
/// The stand-in is fed the command the read feeds `ip`, and the runner
/// reads the form of a run's output from that input: a read that fed the
/// proxy listing a second line, a blank one among them, would have its
/// runs compared as printed lines and be refused so.
///
/// In the third row the first run prints the hop's entry, the second and
/// the third an array of no entry, and every later run the hop's entry
/// again. The second and the third run agree and lack the entry the
/// first run printed, so they do not settle the read, which runs on: the
/// fourth and the fifth run agree and hold that entry, and the read
/// settles on the fifth. The bind is refused for the hop itself, with
/// `Neighbor`, behind those five runs and one of the ordinary listing. A
/// read that failed at the first pair that agrees and lacks an earlier
/// entry would refuse with `"neighbors"` behind three runs, and one that
/// never settled behind such a pair would refuse so behind six.
///
/// The fourth row is the control: every run prints the hop's entry, the
/// read settles in two runs, and the bind is refused for the hop itself,
/// with `Neighbor`, behind those two runs and one of the ordinary
/// listing.
#[test]
fn a_bind_whose_proxy_listing_s_first_run_lacks_the_hop_s_entry_reads_again_and_is_refused() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_proxy_listing_s_first_run_lacks_the_hop_s_entry_reads_again_and_is_refused";
    exact_child::run(id, ALONE, || {
        let hop = format!("{:?}", BindError::Eni(EniError::Neighbor(PEERS[0])));
        // A row: the torn runs, the array a torn run prints in the place of the hop's, the
        // answer, the stand-in's runs for each neighbor listing run and how each ended.
        let rows = [
            (
                "first",
                LEFT,
                unverifiable("neighbors"),
                vec![6],
                vec![(Read::Neighbors, Ended::Unsettled)],
            ),
            (
                "first",
                NONE_LISTED,
                Err(hop.clone()),
                vec![3, 1],
                vec![(Read::Neighbors, Ended::Listed); 2],
            ),
            (
                "second-third",
                NONE_LISTED,
                Err(hop.clone()),
                vec![5, 1],
                vec![(Read::Neighbors, Ended::Listed); 2],
            ),
            (
                "never",
                LEFT,
                Err(hop),
                vec![2, 1],
                vec![(Read::Neighbors, Ended::Listed); 2],
            ),
        ];
        let mut ended = Vec::new();
        let (mut shown, mut expected) = (Vec::new(), Vec::new());
        for (runs, other, answer, ran, ends) in rows {
            let (seen, taken) = bound_beside(Vec::new(), |fixture, kernel| {
                kernel.show_absent(2, 1);
                fs::create_dir_all(fixture.root.join("proxy"))
                    .expect("premise: the directory of the proxy entries is made");
                let proxied = Entry::at("10.0.1.9").flag("proxy").line();
                fs::write(fixture.root.join("proxy/ens6"), proxied)
                    .expect("premise: the hop's proxy entry is written");
                Some(Torn::swapping(
                    fixture,
                    Read::Neighbors,
                    PROXIED,
                    other,
                    runs,
                ))
            });
            ended.extend(seen.ended.clone());
            shown.push((
                runs,
                other,
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver,
                taken,
                seen.ended,
                seen.lookups,
            ));
            expected.push((
                runs,
                other,
                answer,
                false,
                false,
                Some("ena".to_owned()),
                ran,
                ends,
                0,
            ));
        }
        assert_eq!(
            shown,
            expected,
            "{}",
            failure(
                &ended,
                "for each row: (the runs that print the other array, that array, the answer, a \
                 driver write, a record, the ENI's driver, the stand-in's runs for each neighbor \
                 listing run, how each such listing run ended, the runs of lookups)"
            )
        );
    });
}

/// A change inside a run of a bind of `fixture`'s ENI: the ENI's device
/// gives its name to the fixture's other ENA device and takes it back,
/// and the host's count of uevents moves by the four renames.
fn renamed_and_back(fixture: &Fixture) -> impl FnOnce() + 'static {
    let net = fixture.host.sys.join("class/net");
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    move || {
        for (from, to) in [
            ("ens6", "ens9"),
            ("ens5", "ens6"),
            ("ens6", "ens5"),
            ("ens9", "ens6"),
        ] {
            fs::rename(net.join(from), net.join(to)).expect("premise: the device is renamed");
        }
        let count: u64 = (fs::read_to_string(&counter).ok())
            .and_then(|count| count.trim().parse().ok())
            .expect("premise: the fixture holds a count of uevents");
        fs::write(&counter, format!("{}\n", count + 4)).expect("premise: the count is written");
    }
}

/// Has the first run of lookups of a bind of `fixture`'s ENI ask another
/// device: the name passes to that device and back inside the run
/// ([`renamed_and_back`]), and the run answers each of the bind's two
/// hops with the not-found of the device that held the name.
fn renamed_inside_the_lookup(fixture: &Fixture, kernel: &FakeKernel) {
    kernel.show_absent(2, 1);
    let during = format!("neigh get proxy {} dev ens6", PEERS[0]);
    let renamed = Box::new(renamed_and_back(fixture));
    kernel.during_run.replace(Some((during, renamed)));
}

/// The MAC under which the fixture's other ENA device holds the first
/// peer's next hop, in the case that lists its entries under the ENI's
/// name.
const OTHER_DEVICE_S: &str = "0a:00:00:00:05:09";

/// Has the ordinary listing of the first read of a bind of `fixture`'s
/// ENI be another device's: the name passes to that device and back
/// inside the listing's run ([`renamed_and_back`]), and the listing
/// prints the first peer's next hop as that device holds it, reachable
/// under a MAC of its own.
fn renamed_inside_the_listing(fixture: &Fixture, kernel: &FakeKernel) {
    let table = fixture.root.join("neigh/ens6");
    let renamed = renamed_and_back(fixture);
    let listed = Box::new(move || {
        renamed();
        let other = (Entry::at("10.0.1.9").lladdr(OTHER_DEVICE_S))
            .state("REACHABLE")
            .line();
        let entries = fs::read_to_string(&table).expect("premise: the ENI's entries are read");
        let entries: String = (entries.lines())
            .map(|line| match line.contains("\"dst\":\"10.0.1.9\"") {
                true => other.clone(),
                false => format!("{line}\n"),
            })
            .collect();
        assert!(
            entries.contains(OTHER_DEVICE_S),
            "premise: the ENI held an entry of the hop for the other device's to stand in for"
        );
        fs::write(&table, entries).expect("premise: the other device's entries are written");
    });
    kernel
        .during_run
        .replace(Some((READ[1].to_owned(), listed)));
}

/// Two runs of the proxy listing that agree do not show a proxy entry
/// absent. The kernel resumes a listing of several replies by a count of
/// the entries of every network namespace, so an entry that leaves in
/// another namespace can make each of two runs pass over the same entry
/// of the host, and no run prints a trace of it. In the first two rows
/// the host holds a proxy entry of the first peer's next hop, on the
/// ENI's device or on none, from the start, beside that hop's reachable
/// entry, and every run of the proxy listing prints an array of no entry:
/// the read settles in two runs that lack it. The kernel's answer to the
/// lookup of that one hop shows the entry, and the bind is refused for
/// the hop, with `Neighbor`, before any driver write and with no record.
/// A bind that took the two runs for the entry's absence would take the
/// hop's MAC from its reachable entry and succeed.
///
/// In the third row the lost entry is another device's, which a lookup
/// for the ENI's device does not match, and in the fourth no proxy entry stands.
/// The lookup finds none for the ENI's device in either, and the bind
/// takes the reachable entries' MACs and succeeds: a lookup that asked
/// for the address on any device would refuse the third.
///
/// In the fifth row every run prints the hop's entry under another
/// device's name, as `ip` prints it while the ENI's device has another
/// name, which it gives up again ahead of the ordinary listing. The
/// listing then shows no entry of the ENI's device, the lookup finds it,
/// and the bind is refused for the hop. A read that looked up only the
/// hops the listing shows no entry of would succeed.
///
/// In the sixth row another device is renamed onto the ENI's name while
/// the first read looks its hops up, and back before the read's second
/// reading of the index: the lookup asked that device, which holds no
/// proxy entry, and answers each hop with a not-found, while the ENI's
/// own entry of the hop stands. Both readings give the ENI's index. The
/// host's count of uevents moved by the four renames, and the bind is
/// refused with `neighbors`, before any driver write and with no record.
/// A bind that held the name to its two index readings alone would take
/// the hop's MAC and succeed.
///
/// In the seventh row the other device holds the ENI's name while `ip`
/// lists the ordinary entries, and the listing is that device's: the hop
/// reads reachable under that device's MAC. No proxy entry stands, and
/// the lookup shows each hop absent. The name is the ENI's again at the
/// read's second reading of the index, the count of uevents moved, and
/// the bind is refused with `neighbors`, before any driver write and with
/// no record. A bind that held the name to its two index readings alone
/// would record the other device's MAC for the hop and succeed.
#[test]
fn a_bind_whose_proxy_listing_s_agreeing_runs_both_lack_the_hop_s_entry_is_refused_by_its_lookup() {
    let id = "bind::interrupted_listing_tests::\
              a_bind_whose_proxy_listing_s_agreeing_runs_both_lack_the_hop_s_entry_is_refused_by_its_lookup";
    exact_child::run(id, ALONE, || {
        let hop = format!("{:?}", BindError::Eni(EniError::Neighbor(PEERS[0])));
        // A row: the file of the host's one proxy entry, the entry as the listing prints it, the
        // array every run prints in the place of the one that holds it, and the bind's answer.
        // The sixth row is the one whose lookup asks another device under the ENI's name, and
        // the last row is the one whose ordinary listing is that device's.
        // Behind the answer stands the count of the bind's runs of lookups: a run with a hop
        // found and a hop absent is followed by a second run for the found hop.
        let renamed = BindError::Eni(EniError::Unverifiable("neighbors"));
        let rows = [
            ("proxy/ens6", PROXIED, NONE_LISTED, Err(hop.clone()), 2),
            (
                PROXIES_OF_NO_DEVICE,
                "{\"dst\":\"10.0.1.9\",\"proxy\":null}",
                NONE_LISTED,
                Err(hop.clone()),
                2,
            ),
            (
                "proxy/ens7",
                "{\"dst\":\"10.0.1.9\",\"dev\":\"ens7\",\"proxy\":null}",
                NONE_LISTED,
                Ok(()),
                1,
            ),
            ("no-proxy-entry", PROXIED, NONE_LISTED, Ok(()), 1),
            (
                "proxy/ens6",
                PROXIED,
                "[{\"dst\":\"10.0.1.9\",\"dev\":\"ens9\",\"proxy\":null}]",
                Err(hop),
                2,
            ),
            (
                "proxy/ens6",
                PROXIED,
                NONE_LISTED,
                Err(format!("{renamed:?}")),
                1,
            ),
            (
                "no-proxy-entry",
                PROXIED,
                NONE_LISTED,
                Err(format!("{renamed:?}")),
                1,
            ),
        ];
        let mut ended = Vec::new();
        let (mut shown, mut expected) = (Vec::new(), Vec::new());
        for (row, (file, listed, other, answer, lookups)) in rows.into_iter().enumerate() {
            let (seen, taken) = bound_beside(Vec::new(), |fixture, kernel| {
                fs::create_dir_all(fixture.root.join("proxy"))
                    .expect("premise: the directory of the proxy entries is made");
                let proxied = Entry::at("10.0.1.9").flag("proxy").line();
                fs::write(fixture.root.join(file), proxied)
                    .expect("premise: the hop's proxy entry is written");
                match row {
                    5 => renamed_inside_the_lookup(fixture, kernel),
                    6 => renamed_inside_the_listing(fixture, kernel),
                    _ => (),
                }
                Some(Torn::swapping(
                    fixture,
                    Read::Neighbors,
                    listed,
                    other,
                    "every",
                ))
            });
            ended.extend(seen.ended.clone());
            shown.push((
                file,
                other,
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver,
                taken,
                seen.ended,
                seen.lookups,
            ));
            let bound = answer.is_ok();
            let driver = if bound { "vfio-pci" } else { "ena" };
            // The proxy listing hands the binder the other array where the host holds an entry
            // for it to stand in for, and the ordinary listing is the fake's own.
            let proxies = match file {
                "no-proxy-entry" => Ended::Listed,
                _ => Ended::Other(format!("{:?}", format!("{other}\n"))),
            };
            expected.push((
                file,
                other,
                answer,
                bound,
                bound,
                Some(driver.to_owned()),
                vec![2, 1],
                vec![(Read::Neighbors, proxies), (Read::Neighbors, Ended::Listed)],
                lookups,
            ));
        }
        assert_eq!(
            shown,
            expected,
            "{}",
            failure(
                &ended,
                "for each row: (the file of the proxy entry, the array each proxy run prints, the \
                 answer, a driver write, a record, the ENI's driver, the stand-in's runs for each \
                 neighbor listing run, how each such listing run ended, the runs of lookups)"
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
/// IPv6. So would a capture that handed the census to its IPv4 program,
/// which is fed its commands on every host: the stand-in kernel holds
/// that program's one answer to the census it was handed.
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

/// The fixture's two devices, as a capture's IPv6 program lists them.
fn links6() -> Vec<Link> {
    vec![
        Link::ether(5, "ens5", "0a:00:00:00:00:05"),
        fake_links::ens6(),
    ]
}

/// What one run of a capture's IPv6 program prints for `links`, `routes`
/// and the two rules a host holds until one is added: three arrays, one
/// on a line.
fn arrays6(links: &[Link], routes: &[Route]) -> String {
    let rules = fake_routes::rules_json(&fake_routes::host_rules());
    let links = fake_links::json_numeric(links);
    format!("{links}{}{rules}", fake_routes::json(routes))
}

/// `arrays` with the first link that is up printed as down, as `ip`
/// prints a link that lost its carrier.
fn first_link_down(arrays: &str) -> String {
    let (up, down) = ("\"operstate\":\"UP\"", "\"operstate\":\"DOWN\"");
    assert!(arrays.contains(up), "premise: a link of the arrays is up");
    arrays.replacen(up, down, 1)
}

/// Runs a settled listing run of the tool runner on the commands of a
/// capture's IPv6 program, through a [`SCRIPTED`] stand-in that prints
/// `runs` one after another and the last of them on each further run,
/// held to `census` where the case gives one.
/// Returns the run's answer and how many runs it took.
fn settled_answer(runs: &[&str], census: Option<Box<Census<'_>>>) -> (io::Result<String>, usize) {
    crate::exact_child::child_only();
    let fixture = Fixture::new(4096);
    let printed = fixture.root.join("scripted-runs");
    fs::create_dir(&printed).expect("premise: the directory of the stand-in's outputs is made");
    let (last, earlier) = (runs.split_last()).expect("premise: a case scripts one run or more");
    for (at, run) in earlier.iter().enumerate() {
        fs::write(printed.join(at.to_string()), run).expect("premise: a run's output is written");
    }
    fs::write(printed.join("last"), last).expect("premise: the last run's output is written");
    let noted = fixture.root.join("scripted-noted");
    let text = |path: &Path| {
        (path.to_str())
            .expect("premise: the fixture's path is UTF-8")
            .to_owned()
    };
    let (noted_at, printed_at) = (text(&noted), text(&printed));
    let args = ["-c", SCRIPTED, "ip", &noted_at, &printed_at, "-batch", "-"];
    let answer = (RUNNER.start_settled_listing("sh", &args, census))
        .expect("premise: the stand-in starts")
        .feed(SHOWS6)
        .finish();
    let ran = fs::read_to_string(&noted).map_or(0, |noted| noted.lines().count());
    (answer, ran)
}

/// [`settled_answer`], with how the run ended, held against the last of
/// `runs`, in the answer's place.
fn settled_under(runs: &[&str], census: Option<Box<Census<'_>>>) -> (Ended, usize) {
    let (answer, ran) = settled_answer(runs, census);
    let last = runs
        .last()
        .expect("premise: a case scripts one run or more");
    (Ended::of(&answer, last), ran)
}

/// [`settled_under`] with no census, so that every run counts.
fn settled_through(runs: &[&str]) -> (Ended, usize) {
    settled_under(runs, None)
}

/// An output that reads as one array for each command fed is compared
/// element for element, and what the compare leaves out of it is the
/// number of a route's member `expires`, the strings `linkdown` and
/// `dead` of a route's member `flags` and of each of its next hops', and
/// a link's member `linkinfo`, and nothing else. A number with a sign, a
/// fraction or an exponent, or past 64 bits, counts as one value
/// wherever it stands, since the closed form reads it as one: its
/// presence counts and its digits do not. Two outputs of a
/// capture's IPv6 program that differ in a route's expiry, in those
/// flags or in such a number's digits alone compare equal, a fraction
/// and a signed number of a route among them: a compare that kept such
/// a number's digits would hold them apart. What is left out of a link
/// is held by
/// `a_link_whose_details_hold_a_count_that_moves_on_every_run_settles_in_two_runs`. Two
/// that differ in a route that lost its `expires`, in an `expires` that
/// is a string, in another number of a route, in a plain number against
/// one of the other form, in a `flags` that holds
/// more than strings, in another string of a next hop's flags, in
/// another member of a next hop, in a route's own `onlink` or a later
/// next hop's, in an `expires` of a next hop or inside an `encap`, in a
/// `flags` inside an `encap` or a `linkdown` of another array member, in
/// an `expires` or a `linkdown` flag of a link or of a rule, in a route
/// one of them
/// lacks, in the order of two routes, in a link's state or in a rule's
/// device do not. A compare of the program's three lines would find each
/// pair of the first table apart.
#[test]
fn the_compare_of_arrays_leaves_out_a_route_s_expiry_its_link_flags_and_the_digits_of_a_number_in_no_plain_form()
 {
    let route = |members: &str| vec![Route::to("2001:db8:5::/64").dev("ens5").behind(members)];
    let flagged = |flags: &[&'static str]| {
        let route = Route::to("2001:db8:5::/64").dev("ens5");
        vec![flags.iter().fold(route, |route, flag| route.flag(flag))]
    };
    let listed = |routes: &[Route]| arrays6(&links6(), routes);
    // A multipath route with one next hop of the weight `weight` whose member `flags` holds
    // `flags`.
    let hop = |weight: u32, flags: &str| {
        let hops =
            format!(",\"nexthops\":[{{\"dev\":\"ens5\",\"weight\":{weight},\"flags\":[{flags}]}}]");
        listed(&[Route::to("2001:db8:5::/64").behind(&hops)])
    };
    // A multipath route of two next hops whose second hop's member `flags` holds `flags`.
    let second_hop = |flags: &str| {
        let hops = format!(
            ",\"nexthops\":[{{\"dev\":\"ens5\",\"weight\":1,\"flags\":[]}},\
             {{\"dev\":\"ens6\",\"weight\":1,\"flags\":[{flags}]}}]"
        );
        listed(&[Route::to("2001:db8:5::/64").behind(&hops)])
    };
    let alike = [
        (listed(&route(",\"rtt\":-3")), listed(&route(",\"rtt\":-4"))),
        (
            listed(&route(",\"rtt\":98.16")),
            listed(&route(",\"rtt\":97.93")),
        ),
        (
            listed(&route(",\"expires\":1797")),
            listed(&route(",\"expires\":1796")),
        ),
        (
            listed(&route(",\"expires\":-3")),
            listed(&route(",\"expires\":-4")),
        ),
        (
            listed(&route(",\"expires\":2")),
            listed(&route(",\"expires\":-1")),
        ),
        (listed(&flagged(&["linkdown"])), listed(&flagged(&[]))),
        (
            listed(&flagged(&["dead", "linkdown"])),
            listed(&flagged(&[])),
        ),
        (
            listed(&flagged(&["linkdown", "onlink"])),
            listed(&flagged(&["onlink"])),
        ),
        (hop(1, "\"linkdown\""), hop(1, "")),
        (hop(1, "\"dead\",\"linkdown\""), hop(1, "")),
        (second_hop("\"dead\",\"onlink\""), second_hop("\"onlink\"")),
        (
            listed(&route(",\"rtt\":1e3")),
            listed(&route(",\"rtt\":2e3")),
        ),
        (
            listed(&route(",\"rtt\":18446744073709551616")),
            listed(&route(",\"rtt\":18446744073709551617")),
        ),
    ];
    for (one, other) in &alike {
        assert_ne!(one, other, "premise: the two outputs differ");
        assert_eq!(
            compared(one, SHOWS6),
            compared(other, SHOWS6),
            "{one:?} and {other:?}"
        );
    }
    let rule = |device: &str| {
        let rules = fake_routes::rules_json(&[Rule::lookup(5, 7).iif(device)]);
        let links = fake_links::json_numeric(&links6());
        format!("{links}{}{rules}", fake_routes::json(&[]))
    };
    let lone =
        |links: &str, routes: &str, rules: &str| format!("[{links}]\n[{routes}]\n[{rules}]\n");
    let other = Route::to("2001:db8:6::/64").dev("ens5");
    let both = [route(""), vec![other.clone()]].concat();
    let turned = [vec![other], route("")].concat();
    let apart = [
        (listed(&route(",\"rtt\":3")), listed(&route(",\"rtt\":-3"))),
        (listed(&route(",\"expires\":1797")), listed(&route(""))),
        (
            listed(&route(",\"expires\":\"1797\"")),
            listed(&route(",\"expires\":\"1796\"")),
        ),
        (
            listed(&route(",\"rtt\":1797")),
            listed(&route(",\"rtt\":1796")),
        ),
        (
            listed(&route(",\"expires\":1797"))
                .replace("\"flags\":[]", "\"flags\":[\"linkdown\",1]"),
            listed(&route(",\"expires\":1797")).replace("\"flags\":[]", "\"flags\":[1]"),
        ),
        (hop(1, "\"onlink\""), hop(1, "")),
        (hop(1, "\"linkdown\",1"), hop(1, "1")),
        (hop(1, ""), hop(2, "")),
        (listed(&both), listed(&route(""))),
        (listed(&both), listed(&turned)),
        (first_link_down(&listed(&route(""))), listed(&route(""))),
        (rule("linkdown"), rule("dead")),
        (listed(&flagged(&["onlink"])), listed(&flagged(&[]))),
        (second_hop("\"onlink\""), second_hop("")),
        (
            listed(&route(",\"nexthops\":[{\"dev\":\"ens5\",\"expires\":7}]")),
            listed(&route(",\"nexthops\":[{\"dev\":\"ens5\",\"expires\":6}]")),
        ),
        (
            listed(&route(",\"encap\":{\"expires\":7}")),
            listed(&route(",\"encap\":{\"expires\":6}")),
        ),
        (
            listed(&route(",\"encap\":{\"flags\":[\"linkdown\"]}")),
            listed(&route(",\"encap\":{\"flags\":[]}")),
        ),
        (
            listed(&route(",\"other\":[\"linkdown\"]")),
            listed(&route(",\"other\":[]")),
        ),
        (
            lone("{\"expires\":7}", "", ""),
            lone("{\"expires\":6}", "", ""),
        ),
        (
            lone("{\"flags\":[\"linkdown\"]}", "", ""),
            lone("{\"flags\":[]}", "", ""),
        ),
        (
            lone("", "", "{\"expires\":7}"),
            lone("", "", "{\"expires\":6}"),
        ),
        (
            lone("", "", "{\"flags\":[\"linkdown\"]}"),
            lone("", "", "{\"flags\":[]}"),
        ),
    ];
    for (one, other) in &apart {
        for output in [one, other] {
            assert!(
                (compared(output, SHOWS6).iter()).all(|unit| matches!(unit, Unit::Element { .. })),
                "premise: {output:?} reads as one array for each command"
            );
        }
        assert_ne!(
            compared(one, SHOWS6),
            compared(other, SHOWS6),
            "{one:?} and {other:?}"
        );
    }
}

/// One change of an output's text.
type Change = Box<dyn Fn(&str) -> String>;

/// An output that does not read as one array for each command fed is
/// compared as its printed lines, and nothing of it is passed over because
/// it could not be read. An output of the IPv6 program's commands that is
/// printed lines is compared as the printed form is: the count behind
/// `expires` is left out of a line. Two outputs outside the closed form
/// that differ in the number of an `expires` member compare apart, each
/// as its lines: one that holds two arrays for the three commands, one
/// whose last array is cut short, one that holds a member's name twice
/// and one with text behind its last array. An arm that read the
/// elements out of such an output would pass their moving numbers over.
/// A fourth array triggers line-by-line comparison of the entire output.
#[test]
fn an_output_that_is_no_array_for_each_command_is_compared_as_its_lines() {
    let route = "default via fe80::1 dev ens5 proto ra metric 100";
    let (one, other) = (
        format!("{route} expires 1797sec pref medium\n"),
        format!("{route} expires 1796sec pref medium\n"),
    );
    assert_eq!(
        compared(&one, SHOWS6),
        compared(&other, SHOWS6),
        "printed lines under the commands of the IPv6 program"
    );
    assert_eq!(
        compared(&one, SHOWS6),
        compared(&one, ROUTES_SHOWN),
        "printed lines are the same units under whatever commands"
    );
    let expiring = |expires: u32| {
        let members = format!(",\"expires\":{expires}");
        arrays6(
            &links6(),
            &[Route::to("2001:db8:5::/64").dev("ens5").behind(&members)],
        )
    };
    let (whole, later) = (expiring(1797), expiring(1796));
    assert_eq!(
        compared(&whole, SHOWS6),
        compared(&later, SHOWS6),
        "premise: the three arrays whole differ in nothing the compare counts"
    );
    // Each change takes the output out of the closed form for the three commands.
    let changes: [(&str, Change); 5] = [
        (
            "two arrays for three commands",
            Box::new(|output| {
                let rules = fake_routes::rules_json(&fake_routes::host_rules());
                output.strip_suffix(&rules).unwrap().to_owned()
            }),
        ),
        (
            "a last array cut short",
            Box::new(|output| output.strip_suffix("]\n").unwrap().to_owned()),
        ),
        (
            "a member's name twice in a route",
            Box::new(|output| {
                output.replace("\"pref\":\"medium\"", "\"pref\":\"medium\",\"pref\":1")
            }),
        ),
        (
            "text behind the last array",
            Box::new(|output| format!("{output}\n")),
        ),
        (
            "four arrays for three commands",
            Box::new(|output| format!("{output}[]\n")),
        ),
    ];
    for (name, change) in &changes {
        let (one, other) = (change(&whole), change(&later));
        assert_ne!(one, whole, "premise: {name} changes the output");
        assert_ne!(
            compared(&one, SHOWS6),
            compared(&other, SHOWS6),
            "{name}: {one:?} and {other:?}"
        );
        for output in [&one, &other] {
            let lines: Vec<Unit> = (output.split('\n'))
                .map(|line| Unit::Line(line.to_owned()))
                .collect();
            assert_eq!(
                compared(output, SHOWS6),
                lines,
                "{name}: each printed line is one unit, in the printed order"
            );
        }
    }
}

/// The count and the kind of a run's arrays follow the commands the run
/// was fed, and each element counts in its array's place. One array
/// under one `route show` command is kept without its expiry, and under
/// `rule show` or `link show` its number counts. With the route command
/// fed ahead of the link command the first array is the routes' and the
/// second the links', held by `ifindex`; with the two turned, the kinds
/// turn. The same element in the first or in the second of two arrays is
/// another unit under another held key, for two route commands and for
/// two link commands. Three arrays under two commands are compared as
/// lines. A compare that told an array's kind by its place among three,
/// or that took three arrays whatever it was fed, passes every case that
/// feeds a capture's three commands.
#[test]
fn an_array_s_kind_count_and_place_follow_the_commands_a_run_was_fed() {
    let elements = |units: &[Unit]| (units.iter()).all(|unit| matches!(unit, Unit::Element { .. }));
    let (seven, six) = ("[{\"expires\":7}]\n", "[{\"expires\":6}]\n");
    for command in [ROUTES_SHOWN, "rule show\n", "link show\n"] {
        for output in [seven, six] {
            let units = compared(output, command);
            assert!(
                units.len() == 1 && elements(&units),
                "premise: {output:?} reads as one element under {command:?}"
            );
        }
    }
    assert_eq!(
        compared(seven, ROUTES_SHOWN),
        compared(six, ROUTES_SHOWN),
        "one array under one route command is kept without its expiry"
    );
    for command in ["rule show\n", "link show\n"] {
        assert_ne!(
            compared(seven, command),
            compared(six, command),
            "the same array's number counts under {command:?}"
        );
    }
    let read = |commands: &str, state: &str, expires: u32| {
        let output = format!(
            "[{{\"expires\":{expires}}}]\n[{{\"ifindex\":5,\"ifname\":\"ens5\",\"operstate\":\"{state}\"}}]\n"
        );
        let units = compared(&output, commands);
        assert!(
            units.len() == 2 && elements(&units),
            "premise: {output:?} reads as two arrays of one element each"
        );
        units
    };
    let turned = "route show table all\nlink show\n";
    let (one, other) = (read(turned, "UP", 7), read(turned, "DOWN", 6));
    assert_eq!(
        one[0], other[0],
        "the first array answers the route command"
    );
    assert_ne!(
        one[1], other[1],
        "a link's state counts in the second array"
    );
    assert_eq!(
        (one[1].held(), other[1].held()),
        (
            vec![Held::Link(1, 5), Held::Name(1, 5, "ens5")],
            vec![Held::Link(1, 5), Held::Name(1, 5, "ens5")]
        ),
        "the second array answers the link command"
    );
    let straight = "link show\nroute show table all\n";
    let (one, other) = (read(straight, "UP", 7), read(straight, "DOWN", 6));
    assert_ne!(one[0], other[0], "the first array answers the link command");
    assert_ne!(
        one[1].held(),
        other[1].held(),
        "the second array answers the route command, which holds an element whole"
    );
    let (ahead, behind) = ("[{\"ifindex\":5}]\n[]\n", "[]\n[{\"ifindex\":5}]\n");
    for (commands, kind) in [
        ("route show\nroute show\n", "a route"),
        ("link show\nlink show\n", "a link"),
    ] {
        let (first, second) = (compared(ahead, commands), compared(behind, commands));
        assert!(
            (first.len(), second.len()) == (1, 1) && elements(&first) && elements(&second),
            "premise: each output reads as one element under {commands:?}"
        );
        assert_ne!(first, second, "{kind} counts in its array's place");
        assert_ne!(
            first[0].held(),
            second[0].held(),
            "{kind} is held in its array's place"
        );
    }
    let link = "{\"ifindex\":5,\"ifname\":\"ens5\"}";
    let twice = compared(&format!("[{link}]\n[{link}]\n"), "link show\nlink show\n");
    let held: Vec<Held<'_>> = twice.iter().flat_map(Unit::held).collect();
    assert_eq!(
        held,
        [
            Held::Link(0, 5),
            Held::Name(0, 5, "ens5"),
            Held::Link(1, 5),
            Held::Name(1, 5, "ens5")
        ],
        "two link arrays hold one ifindex and its name, each in its array's place"
    );
    let surplus = "[{\"ifindex\":5}]\n[]\n[]\n";
    let whole = compared(surplus, SHOWS6);
    assert!(
        whole.len() == 1 && elements(&whole),
        "premise: {surplus:?} reads as one element under three commands"
    );
    let lines: Vec<Unit> = (surplus.split('\n'))
        .map(|line| Unit::Line(line.to_owned()))
        .collect();
    assert_eq!(
        compared(surplus, turned),
        lines,
        "three arrays under two commands are compared as lines"
    );
}

/// What the later of two runs that agree holds a unit of an earlier run
/// by. A link's element in the link's row of the closed form is held by
/// its `ifindex` and by each of its names under that index, so the same
/// link in another state is held, and so is one that gained a name; a
/// link of another index is not, and neither is the link at that index
/// under another name or without one of its alternative names. Every
/// other element is held whole: a
/// link's element with no `ifindex`, one whose `ifindex` is a string, one
/// that names no `ifname` or whose `altnames` are no array, and
/// a route's or a rule's element that holds a member `ifindex`. No element
/// is passed over because it could not be named, and no array but the one
/// that answers `link show` is held by an index.
#[test]
fn a_link_is_held_by_its_ifindex_and_every_other_element_whole() {
    // The units of three arrays whose link, route and rule elements are the texts given.
    let units = |link: &str, route: &str, rule: &str| {
        let units = compared(&format!("[{link}]\n[{route}]\n[{rule}]\n"), SHOWS6);
        assert_eq!(units.len(), 3, "premise: three arrays of one element each");
        units
    };
    let (down, up) = (
        "{\"ifindex\":5,\"ifname\":\"ens5\",\"operstate\":\"DOWN\"}",
        "{\"ifindex\":5,\"ifname\":\"ens5\",\"operstate\":\"UP\"}",
    );
    let (earlier, later) = (units(down, down, down), units(up, up, up));
    assert_ne!(earlier[0], later[0], "a link's state counts");
    assert_eq!(
        earlier[0].held(),
        later[0].held(),
        "a link in another state is held by its ifindex"
    );
    for (array, kind) in [(1, "a route"), (2, "a rule")] {
        assert_ne!(
            earlier[array].held(),
            later[array].held(),
            "{kind} that holds an ifindex is held whole"
        );
    }
    let other = units(
        "{\"ifindex\":7,\"ifname\":\"ens5\",\"operstate\":\"DOWN\"}",
        down,
        down,
    );
    assert_ne!(
        earlier[0].held(),
        other[0].held(),
        "a link at another index holds no link of this one"
    );
    let changed = units(
        "{\"ifindex\":5,\"ifname\":\"ens5\",\"operstate\":\"DOWN\",\"flags\":[\"NO-CARRIER\"]}",
        down,
        down,
    );
    assert_ne!(
        earlier[0], changed[0],
        "premise: the two links' elements differ"
    );
    assert_eq!(
        earlier[0].held(),
        changed[0].held(),
        "a link with another member is held by its ifindex and its name"
    );
    // Whether the later link holds each answer the earlier one is held by.
    let holds = |later: &Unit, earlier: &Unit| {
        let held = later.held();
        earlier.held().iter().all(|by| held.contains(by))
    };
    let named = |names: &str| {
        let link = format!("{{\"ifindex\":5,\"ifname\":\"ens5\",\"altnames\":[{names}]}}");
        units(&link, down, down)
    };
    let (one, two) = (named("\"uplink0\""), named("\"uplink0\",\"enp0s5\""));
    assert!(
        holds(&two[0], &one[0]) && holds(&one[0], &earlier[0]),
        "a link that gained an alternative name holds the link without it"
    );
    assert!(
        !holds(&one[0], &two[0]) && !holds(&earlier[0], &one[0]),
        "a link that lost an alternative name holds no link that carried it"
    );
    let renamed = units(
        "{\"ifindex\":5,\"ifname\":\"uplink\",\"operstate\":\"DOWN\"}",
        down,
        down,
    );
    assert!(
        !holds(&renamed[0], &earlier[0]) && !holds(&earlier[0], &renamed[0]),
        "a link under another name holds no link of the earlier name at its ifindex"
    );
    let unnamed = [
        (
            "{\"ifname\":\"ens5\",\"operstate\":\"DOWN\"}",
            "{\"ifname\":\"ens5\",\"operstate\":\"UP\"}",
        ),
        (
            "{\"ifindex\":5,\"operstate\":\"DOWN\"}",
            "{\"ifindex\":5,\"operstate\":\"UP\"}",
        ),
        (
            "{\"ifindex\":5,\"ifname\":\"ens5\",\"altnames\":\"uplink0\",\"operstate\":\"DOWN\"}",
            "{\"ifindex\":5,\"ifname\":\"ens5\",\"altnames\":\"uplink0\",\"operstate\":\"UP\"}",
        ),
        (
            "{\"ifindex\":\"5\",\"operstate\":\"DOWN\"}",
            "{\"ifindex\":\"5\",\"operstate\":\"UP\"}",
        ),
        (
            "{\"ifindex\":-5,\"operstate\":\"DOWN\"}",
            "{\"ifindex\":-5,\"operstate\":\"UP\"}",
        ),
        ("\"ens5\"", "\"ens6\""),
    ];
    for (one, other) in unnamed {
        let (one, other) = (units(one, down, down), units(other, down, down));
        assert_ne!(
            one[0].held(),
            other[0].held(),
            "a link's element outside the link's row is held whole: {one:?} and {other:?}"
        );
    }
}

/// A link whose state changes while the read runs costs one more run. The
/// first run of a capture's IPv6 program lists the fixture's first device
/// as down, as `ip` prints a link with no carrier, and every later run
/// lists it as up. The second and the third run agree, and the third
/// holds the link of the first run by its `ifindex`, so the run settles
/// on its third run and hands out the third run's output. A read that
/// held a link's element whole, as it holds a route's, would find the
/// first run's link in no later run and fail behind six runs, and so
/// would a read that compared the program's three lines.
#[test]
fn a_link_whose_state_changes_between_the_first_run_and_the_second_settles_on_the_third_run() {
    let id = "bind::interrupted_listing_tests::\
              a_link_whose_state_changes_between_the_first_run_and_the_second_settles_on_the_third_run";
    exact_child::run(id, ALONE, || {
        let up = arrays6(&links6(), &own6());
        let down = first_link_down(&up);
        assert_eq!(
            settled_through(&[&down, &up]),
            (Ended::Listed, 3),
            "(how the settled listing run ended, its runs)"
        );
    });
}

/// A link that one run listed and the later runs lack fails the read, as
/// such a route does. The first run of a capture's IPv6 program lists a third
/// device and every later run lists the fixture's two alone. Each pair of
/// later runs agrees, and none holds a link at the third device's
/// `ifindex`: the run fails behind six runs. A read that held no link
/// against the runs before the two that agree would settle on its third
/// run and hand out a listing without a device that stood while it read.
#[test]
fn a_link_that_leaves_between_the_first_run_and_the_second_fails_the_run_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_link_that_leaves_between_the_first_run_and_the_second_fails_the_run_at_the_bound";
    exact_child::run(id, ALONE, || {
        let stays = arrays6(&links6(), &own6());
        let mut links = links6();
        links.push(Link::ether(7, "ens7", "0a:00:00:00:00:07"));
        let leaves = arrays6(&links, &own6());
        assert_eq!(
            settled_through(&[&leaves, &stays]),
            (Ended::Unsettled, 6),
            "(how the settled listing run ended, its runs)"
        );
    });
}

/// A route that joins while the read runs costs one more run. The first
/// run of a capture's IPv6 program lists the kernel's own entries and
/// every later run lists a route of another device behind them. The
/// second and the third run agree and hold each element of the first, in
/// whatever place, so the run settles on its third run with the route
/// listed. A read that compared the program's three lines would hold the
/// first run's route listing, a line no later run prints, against every
/// pair and fail behind six runs.
#[test]
fn a_route_that_joins_between_the_first_run_and_the_second_settles_on_the_third_run() {
    let id = "bind::interrupted_listing_tests::\
              a_route_that_joins_between_the_first_run_and_the_second_settles_on_the_third_run";
    exact_child::run(id, ALONE, || {
        let before = arrays6(&links6(), &own6());
        let joined = [vec![Route::to("2001:db8:6::/64").dev("ens5")], own6()].concat();
        let after = arrays6(&links6(), &joined);
        assert_eq!(
            settled_through(&[&before, &after]),
            (Ended::Listed, 3),
            "(how the settled listing run ended, its runs)"
        );
    });
}

/// A route that one run listed and the later runs lack fails the read.
/// The first run
/// of a capture's IPv6 program lists a route of another device and every
/// later run lists the kernel's own entries alone. Each pair of later
/// runs agrees, and none holds the first run's route: the run fails
/// behind six runs. A read that took two runs that agree, and held no
/// element of the runs before them, would settle on its third run.
#[test]
fn a_route_that_leaves_between_the_first_run_and_the_second_fails_the_run_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_route_that_leaves_between_the_first_run_and_the_second_fails_the_run_at_the_bound";
    exact_child::run(id, ALONE, || {
        let after = arrays6(&links6(), &own6());
        let left = [vec![Route::to("2001:db8:6::/64").dev("ens5")], own6()].concat();
        let before = arrays6(&links6(), &left);
        assert_eq!(
            settled_through(&[&before, &after]),
            (Ended::Unsettled, 6),
            "(how the settled listing run ended, its runs)"
        );
    });
}

/// A route's link flags move with no write to a table. The first run of a
/// capture's IPv6 program lists a route of another device, and every
/// later run lists it with the flag `linkdown`, as `ip` prints a route
/// whose device lost its carrier. The compare leaves the flag out of
/// the route's element, so the first two runs agree and the run settles
/// on its second run. A read that counted the flag, as one that compared
/// the program's three lines does, would find the first run's route in no
/// later run and fail behind six runs.
#[test]
fn a_route_that_gains_linkdown_between_the_first_run_and_the_second_settles_in_two_runs() {
    let id = "bind::interrupted_listing_tests::\
              a_route_that_gains_linkdown_between_the_first_run_and_the_second_settles_in_two_runs";
    exact_child::run(id, ALONE, || {
        let route = Route::to("2001:db8:6::/64").dev("ens5");
        let listed = |route: Route| arrays6(&links6(), &[vec![route], own6()].concat());
        let (up, down) = (listed(route.clone()), listed(route.flag("linkdown")));
        assert_eq!(
            settled_through(&[&up, &down]),
            (Ended::Listed, 2),
            "(how the settled listing run ended, its runs)"
        );
    });
}

/// A rule that one run alone lists is held against every pair behind it.
/// The second run of a capture's IPv6 program lists a rule that selects
/// by the ENI in the place of one that selects by another device, at an
/// equal count of rules and at equal priorities, and every other run
/// lists the first run's output, with the links and the routes the same
/// throughout. Each pair of runs behind the second agrees, and none
/// holds the second run's rule: the run
/// fails behind six runs. A read that held the first run's elements
/// alone would settle on its fourth run, on a listing without a rule
/// that stood while it read.
#[test]
fn a_rule_that_the_second_run_alone_lists_in_the_place_of_another_fails_the_run_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_rule_that_the_second_run_alone_lists_in_the_place_of_another_fails_the_run_at_the_bound";
    exact_child::run(id, ALONE, || {
        let listed = |device: &str| {
            let mut rules = fake_routes::host_rules();
            rules.insert(1, Rule::lookup(5, 7).iif(device));
            let links = fake_links::json_numeric(&links6());
            let routes = fake_routes::json(&own6());
            format!("{links}{routes}{}", fake_routes::rules_json(&rules))
        };
        let (stands, between) = (listed("ens5"), listed("ens6"));
        let (first, second) = (compared(&stands, SHOWS6), compared(&between, SHOWS6));
        let differing = (first.iter().zip(&second))
            .filter(|(one, other)| one != other)
            .count();
        assert!(
            first.len() == second.len()
                && differing == 1
                && (first.iter().chain(&second)).all(|unit| matches!(unit, Unit::Element { .. })),
            "premise: the two outputs read as elements of one count and differ in one element"
        );
        assert_eq!(
            settled_through(&[&stands, &between, &stands]),
            (Ended::Unsettled, 6),
            "(how the settled listing run ended, its runs)"
        );
    });
}

/// Two runs agree where each array holds the same elements in the same
/// order. The first run of a capture's IPv6 program lists the fixture's
/// two links in the opposite order from every later run, with the same
/// elements. The first two runs do not agree; the second and the third
/// do, and the third holds each element of the first at whatever place,
/// so the run settles on its third run. An agreement that took two runs
/// of the same elements in whatever order would settle on the second.
#[test]
fn two_links_that_the_first_run_lists_in_the_other_order_settle_on_the_third_run() {
    let id = "bind::interrupted_listing_tests::\
              two_links_that_the_first_run_lists_in_the_other_order_settle_on_the_third_run";
    exact_child::run(id, ALONE, || {
        let mut links = links6();
        let later = arrays6(&links, &own6());
        links.reverse();
        let first = arrays6(&links, &own6());
        let (mut turned, mut straight) = (compared(&first, SHOWS6), compared(&later, SHOWS6));
        assert!(
            (turned.iter()).all(|unit| matches!(unit, Unit::Element { .. })),
            "premise: the first run's output reads as elements"
        );
        assert_ne!(turned, straight, "premise: the two outputs differ in order");
        turned.sort();
        straight.sort();
        assert_eq!(
            turned, straight,
            "premise: the two outputs hold the same elements"
        );
        assert_eq!(
            settled_through(&[&first, &later]),
            (Ended::Listed, 3),
            "(how the settled listing run ended, its runs)"
        );
    });
}

/// A run that reads as printed lines is held against the runs of arrays
/// behind it. The first run's output is cut short of the closed form,
/// without its last close and its newline, and every later run prints
/// the three arrays whole. The first run gives lines and the later runs
/// give elements, and no element holds a line: the run fails behind six
/// runs. A read that passed over a run it could not read as arrays would
/// settle on its third run.
#[test]
fn a_first_run_cut_short_of_the_closed_form_fails_the_run_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_first_run_cut_short_of_the_closed_form_fails_the_run_at_the_bound";
    exact_child::run(id, ALONE, || {
        let whole = arrays6(&links6(), &own6());
        let cut = (whole.strip_suffix("]\n"))
            .expect("premise: the arrays end with a close and a newline");
        assert!(
            (compared(cut, SHOWS6).iter()).all(|unit| matches!(unit, Unit::Line(_))),
            "premise: the output cut short gives lines"
        );
        assert!(
            (compared(&whole, SHOWS6).iter()).all(|unit| matches!(unit, Unit::Element { .. })),
            "premise: the whole output gives elements"
        );
        assert_eq!(
            settled_through(&[cut, &whole]),
            (Ended::Unsettled, 6),
            "(how the settled listing run ended, its runs)"
        );
    });
}

/// A census whose count of deletions moves across the second run of a
/// read alone: the reading ahead of the first run and the one behind it
/// count no deletion, and each reading from the one behind the second run
/// on counts one.
fn moved_across_the_second_run() -> Box<Census<'static>> {
    let taken = Cell::new(0_u32);
    Box::new(move || {
        let at = taken.replace(taken.get() + 1);
        Ok([3, 2, 0, 2, 0, 0, u32::from(at >= 2)])
    })
}

/// A run the census moved across binds the answer by its links and its
/// rules, as a run that counts does. In each row the census's count of
/// deletions moves across the second run of a capture's IPv6 program
/// alone, so that run does not count, and it alone prints what differs:
/// every other run prints the first run's output, and the routes are the
/// same in every run.
///
/// In the first row the second run lists the fixture's first device as
/// down. The first and the third run count and agree, and the third holds
/// the second run's link by its `ifindex`: the read settles on its third
/// run and hands out that run's output. A read that held the link of a
/// run that does not count whole would find it in no later run and fail
/// behind six runs, and one that took such a run as the listing the next
/// run is compared with, or counted it, would settle on its fourth run.
///
/// In the second row the second run lists a third device, and in the
/// third row a rule that selects by the ENI in the place of one that
/// selects by another device. No later run holds a link at that device's
/// `ifindex`, or that rule, so the read fails behind six runs. A read
/// that kept the routes alone of a run that does not count, or none of
/// its elements, would settle on its third run, on a listing without a
/// device or a rule that stood while it read.
#[test]
fn a_run_the_census_moved_across_binds_the_answer_by_its_links_and_its_rules() {
    let id = "bind::interrupted_listing_tests::\
              a_run_the_census_moved_across_binds_the_answer_by_its_links_and_its_rules";
    exact_child::run(id, ALONE, || {
        let up = arrays6(&links6(), &own6());
        let down = first_link_down(&up);
        let mut links = links6();
        links.push(Link::ether(7, "ens7", "0a:00:00:00:00:07"));
        let third = arrays6(&links, &own6());
        let ruled = |device: &str| {
            let mut rules = fake_routes::host_rules();
            rules.insert(1, Rule::lookup(5, 7).iif(device));
            let links = fake_links::json_numeric(&links6());
            let routes = fake_routes::json(&own6());
            format!("{links}{routes}{}", fake_routes::rules_json(&rules))
        };
        let (other, own) = (ruled("ens5"), ruled("ens6"));
        // A row: its name, the output of every run that counts, the output of the second run,
        // and how the read ends.
        let rows = [
            ("a link's state", &up, &down, (Ended::Listed, 3)),
            ("a third device", &up, &third, (Ended::Unsettled, 6)),
            ("a rule", &other, &own, (Ended::Unsettled, 6)),
        ];
        for (name, counted, uncounted, ended) in rows {
            let (one, second) = (compared(counted, SHOWS6), compared(uncounted, SHOWS6));
            assert!(
                one != second
                    && (one.iter().chain(&second)).all(|unit| matches!(unit, Unit::Element { .. })),
                "premise: {name}: the two outputs read as elements and differ"
            );
            assert_eq!(
                settled_under(
                    &[counted, uncounted, counted],
                    Some(moved_across_the_second_run())
                ),
                ended,
                "{name}: (how the settled listing run ended, its runs)"
            );
        }
    });
}

/// A line of an earlier run holds its device's name. The first run of a
/// read prints a route on the device `dead`, and every later run prints
/// the same route on the device `linkdown` in its place, as where the
/// route was replaced between two runs. Each pair of later runs agrees,
/// and none holds the first run's line: the read fails behind six runs. A
/// compare that left both words out of each line would hold the first
/// run's line by the later runs' and settle on the third run. In the
/// control the first run prints the route on `ens5` with both flags
/// behind it, as while that device had no carrier, and every later run
/// without them: the read settles in two runs.
#[test]
fn a_route_on_a_device_named_dead_that_the_first_run_alone_lists_fails_the_run_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_route_on_a_device_named_dead_that_the_first_run_alone_lists_fails_the_run_at_the_bound";
    exact_child::run(id, ALONE, || {
        let route = |device: &str| format!("10.9.0.0/16 via 10.0.1.1 dev {device} \n");
        assert_eq!(
            settled_through(&[&route("dead"), &route("linkdown")]),
            (Ended::Unsettled, 6),
            "a device named `dead`: (how the settled listing run ended, its runs)"
        );
        let down = "10.9.0.0/16 via 10.0.1.1 dev ens5 dead linkdown \n";
        assert_eq!(
            settled_through(&[down, &route("ens5")]),
            (Ended::Listed, 2),
            "the two flags: (how the settled listing run ended, its runs)"
        );
    });
}

/// The fixture's two devices and an HSR device at interface index 9, whose
/// details hold `count` as the sequence number of its supervision frames,
/// which each frame it sends raises, and `members` behind them.
fn links_with_a_count(count: u32, name: &str, members: &str) -> Vec<Link> {
    let details = format!(
        ",\"linkinfo\":{{\"info_kind\":\"hsr\",\"info_data\":{{\"slave1\":\"ens5\",\
         \"seq_nr\":{count},\"supervision_addr\":\"01:15:4e:00:01:00\"}}}}{members}"
    );
    let mut links = links6();
    links.push(Link::ether(9, name, "0a:00:00:00:00:09").with(&details));
    links
}

/// A count of a link's details that traffic moves costs no run. `ip`
/// prints a device's details under `-details` in the member `linkinfo`,
/// a plain whole number that each frame raises among them, as the
/// sequence number of an HSR device, and the binder reads no member of
/// it. Here that number moves on every run of a capture's IPv6 program,
/// on a device that is not the ENI, and nothing else does: the read
/// settles in two runs and hands out the second run's output as that run
/// printed it, the count of the second run in it. A compare of the whole
/// element would find no two of the six runs alike and fail the read, and
/// a read that handed out the copy it compared would lack the member.
///
/// The controls move one other thing on the second run, which then
/// stays: another member of the device, which costs one run more, and
/// the device's name, which the later runs then lack, so that read fails
/// behind six runs.
#[test]
fn a_link_whose_details_hold_a_count_that_moves_on_every_run_settles_in_two_runs() {
    let id = "bind::interrupted_listing_tests::\
              a_link_whose_details_hold_a_count_that_moves_on_every_run_settles_in_two_runs";
    exact_child::run(id, ALONE, || {
        let printed = |count: u32, name: &str, members: &str| {
            arrays6(&links_with_a_count(count, name, members), &own6())
        };
        let moving: Vec<String> = (17..23).map(|count| printed(count, "hsr0", "")).collect();
        let moving: Vec<&str> = moving.iter().map(String::as_str).collect();
        let (answer, ran) = settled_answer(&moving, None);
        assert_eq!(
            (answer.as_deref().map_err(ToString::to_string), ran),
            (Ok(moving[1]), 2),
            "a count alone moves: (the listing handed out, its runs)"
        );
        let one = printed(17, "hsr0", "");
        let slower = printed(18, "hsr0", ",\"parentbus\":\"pci\"");
        assert_eq!(
            settled_through(&[&one, &slower]),
            (Ended::Listed, 3),
            "another member moves once: (how the settled listing run ended, its runs)"
        );
        let renamed = printed(18, "hsr9", "");
        assert_eq!(
            settled_through(&[&one, &renamed]),
            (Ended::Unsettled, 6),
            "the name moves once: (how the settled listing run ended, its runs)"
        );
    });
}

/// A name that one run listed for a link and the later runs lack fails
/// the read. The kernel keeps matching a rule by the index it resolved a
/// name to, so a rule that selects by an alternative name of the ENI
/// still selects the ENI once that name is gone, and a listing without
/// the name shows no device for the rule.
///
/// In the first row the first run of a capture's IPv6 program lists the
/// ENI with the alternative name `uplink0` and every later run lists it
/// without. Each pair of later runs agrees and holds a link at the ENI's
/// `ifindex`, and none holds that name there: the read fails behind six
/// runs. A read that held a link by its `ifindex` alone would settle on
/// its third run, on a listing without the name.
///
/// In the second row the second run alone lists the name, and the census
/// moved across that run, so it does not count. The first and the third
/// run count and agree, and neither holds the name: the read fails behind
/// six runs. A read that asked the names of the runs that count alone
/// would settle on its third run.
///
/// In the control every run but the first lists the name: a name that a
/// link gains stands in the two runs that agree, and the read settles on
/// its third run.
#[test]
fn a_link_s_name_that_one_run_listed_and_the_later_runs_lack_fails_the_run_at_the_bound() {
    let id = "bind::interrupted_listing_tests::\
              a_link_s_name_that_one_run_listed_and_the_later_runs_lack_fails_the_run_at_the_bound";
    exact_child::run(id, ALONE, || {
        let plain = arrays6(&links6(), &own6());
        let named = {
            let links = [
                Link::ether(5, "ens5", "0a:00:00:00:00:05"),
                fake_links::ens6().altname("uplink0"),
            ];
            arrays6(&links, &own6())
        };
        assert_eq!(
            settled_through(&[&named, &plain]),
            (Ended::Unsettled, 6),
            "a name of the first run alone: (how the settled listing run ended, its runs)"
        );
        assert_eq!(
            settled_under(
                &[&plain, &named, &plain],
                Some(moved_across_the_second_run())
            ),
            (Ended::Unsettled, 6),
            "a name of a run that does not count: (how the settled listing run ended, its runs)"
        );
        assert_eq!(
            settled_through(&[&plain, &named]),
            (Ended::Listed, 3),
            "a name the link gains: (how the settled listing run ended, its runs)"
        );
    });
}
