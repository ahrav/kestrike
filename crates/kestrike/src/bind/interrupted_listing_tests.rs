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

use std::cell::RefCell;
use std::fs::File;
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::BorrowedFd;
use std::path::Path;
use std::time::{Duration, Instant};

use super::binder::{BindError, BindRequest, Binder, EniRequest, mappings_path};
use super::binder_tests::{ALLOWLISTED, PEERS, bind_eni, new_binder, observed};
use super::eni::EniError;
use super::fixture::{ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, spawn_quiet};
use super::host::{Fed, Kernel, Started, SysfsKernel, run_once_finished};
use super::replay_control::lists;
use super::tool::{self, LIMITS, Stopped};
use super::tool_tests::{DUMP_INTERRUPTED, stop_record};

/// The kernel whose runner the stand-ins run under.
static RUNNER: SysfsKernel = SysfsKernel;

/// The stand-in for `ip`, as `sh` runs it: it prints its input on its
/// standard output, then its first argument and a newline on its standard
/// error where that argument is no empty text, and ends with status 0.
const STAND_IN: &str = "cat; [ -z \"$1\" ] || printf '%s\\n' \"$1\" >&2";

/// A line `ip` does not print, for a run whose standard error holds text
/// that is none of `ip`'s.
const OTHER_TEXT: &str = "a line that flags no listing";

/// The words `ip` prints on its standard error for a reply of a dump that
/// reached it cut short: it passes over that reply, reads on, and ends
/// with status 0 where no later reply fails. The entries of the reply are
/// missing from the listing. The words are those of iproute2 from 6.1.0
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
    /// A bind's listing of the ENI's neighbor entries.
    Neighbors,
}

/// `Ended` classifies a stand-in run's result for the case's property.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
    /// The run returned the listing the stand-in was fed.
    Listed,
    /// The run failed as `InvalidData` with an error that shows what the
    /// stand-in wrote to its standard error.
    Flagged,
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
    /// Each listing run the binder asked for, in order.
    reads: RefCell<Vec<Read>>,
    /// `ended` pairs each [`Read`] a stand-in ran for with its outcome, in
    /// finish order.
    ended: RefCell<Vec<(Read, Ended)>>,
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
/// remaining one.
struct Relisted<'k> {
    kernel: &'k StoodIn,
    program: String,
    args: Vec<String>,
    stdout: Option<usize>,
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
        match (listing, self.kernel.stand_in(read)) {
            (Ok(listing), Some(stand_in)) => Box::new(Noted {
                kernel: self.kernel,
                read,
                run: stand_in.feed(&listing),
                listing,
            }),
            (listing, _) => Box::new(Listed(listing)),
        }
    }
}

/// `finish` records the run's [`Ended`] on `kernel` under `read` and
/// returns the run's result.
struct Noted<'k> {
    kernel: &'k StoodIn,
    read: Read,
    listing: String,
    run: Box<dyn Fed>,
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

    /// Every listing run of the binder comes through here, the one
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
        }))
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
/// stand-ins `stand_ins` for its listing runs.
fn stood_in(
    fixture: &Fixture,
    kernel: FakeKernel,
    stand_ins: Vec<(Read, Box<dyn Started>)>,
) -> Binder<StoodIn> {
    Binder {
        host: fixture.host.clone(),
        kernel: StoodIn {
            inner: kernel,
            stand_ins: RefCell::new(stand_ins),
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
    let stand_ins = stand_ins(listings);
    let fixture = Fixture::new(4096);
    let Binder { kernel, .. } = {
        let binder = new_binder(&fixture);
        bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind succeeds");
        binder
    };
    kernel.runs.borrow_mut().clear();
    let record = mappings_path(&fixture.state_dir());
    let written = std::fs::read(&record).expect("premise: the bind wrote its record");
    let binder = stood_in(&fixture, kernel, stand_ins);
    let answer = binder.release(&[]).map_err(|error| format!("{error:?}"));
    Released {
        answer,
        intact: std::fs::read(&record).is_ok_and(|kept| kept == written),
        kept: record.exists(),
        driver: observed(&fixture, ENI_BDF).0,
        runs: binder.kernel.inner.runs.take(),
        reads: binder.kernel.reads.take(),
        unused: binder.kernel.unused(),
        ended: binder.kernel.ended.take(),
    }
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
    let fixture = Fixture::new(4096);
    let binder = stood_in(&fixture, FakeKernel::new(&fixture.host), stand_ins);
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
    Bound {
        answer,
        wrote: !binder.kernel.inner.writes.borrow().is_empty(),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(&fixture, ENI_BDF).0,
        unused: binder.kernel.unused(),
        ended: binder.kernel.ended.take(),
    }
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
/// entry. The bind refuses where `ip` flags the neighbor listing, as where
/// the listing cannot be read, and leaves no record.
#[test]
fn a_bind_whose_neighbor_listing_ip_flags_as_interrupted_is_refused_with_no_record() {
    let seen = bound_through(&[(Read::Neighbors, DUMP_INTERRUPTED)]);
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
            &[(Read::Neighbors, Ended::Flagged)][..]
        ),
        "{}",
        failure(
            &seen.ended,
            "(the answer, a driver write, a record, the ENI's driver, the stand-ins no run took, each \
             stand-in's run)"
        )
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
/// bind reads goes through a stand-in that writes nothing to its
/// standard error and ends with status 0, and the bind succeeds with its
/// record written and the ENI on `vfio-pci`.
#[test]
fn a_bind_whose_listings_print_nothing_on_standard_error_succeeds() {
    let seen = bound_through(&[
        (Read::Capture, ""),
        (Read::Capture6, ""),
        (Read::Addresses, ""),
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
