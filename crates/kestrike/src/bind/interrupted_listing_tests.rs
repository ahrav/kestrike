//! A listing `ip` flags as interrupted is a failed read.
//!
//! Where the kernel flags a reply of a listing as interrupted, `ip` prints
//! [`DUMP_INTERRUPTED`] on its standard error and ends with status 0, and
//! the listing may lack an entry that stood throughout. The binder judges
//! no such listing: the replay of a release that read it fails at its
//! `network` step, ahead of the commands that would rest on the listing,
//! and a bind refuses. A release whose replay failed replays again, with
//! listings of its own, only where the returned ENI's name changed
//! meanwhile; in these cases it did not, and the release fails with the
//! record kept. Any other text on standard error beside status 0 fails no run.
//!
//! Each case runs the binder over the fake kernel, with the listing runs
//! the case names going through the tool runner itself: a stand-in tool,
//! started through [`SysfsKernel`] as a listing run, prints the fake host's
//! listing on its standard output and the case's text on its standard
//! error, and ends with status 0. The stand-ins start ahead of the case's
//! fixture and behind the fixture's spawn guard, since a child shares the
//! test process's open files until it executes.

use std::cell::RefCell;
use std::fs::File;
use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::time::{Duration, Instant};

use super::binder::{BindError, BindRequest, Binder, EniRequest, mappings_path};
use super::binder_tests::{ALLOWLISTED, PEERS, bind_eni, new_binder, observed};
use super::eni::EniError;
use super::fixture::{ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, spawn_quiet};
use super::host::{Fed, Kernel, Started, SysfsKernel, run_once_finished};
use super::replay_control::lists;
use super::tool::{DUMP_INTERRUPTED, LIMITS};

/// The kernel whose runner the stand-ins run under.
static RUNNER: SysfsKernel = SysfsKernel;

/// The stand-in for `ip`, as `sh` runs it: it prints its input on its
/// standard output, then its first argument and a newline on its standard
/// error, and ends with status 0.
const STAND_IN: &str = "cat; printf '%s\\n' \"$1\" >&2";

/// A line `ip` does not print, for a run whose standard error holds text
/// and no flag.
const OTHER_TEXT: &str = "a line that flags no listing";

/// A listing the binder reads, by the call it reads it through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// A restore's link listing ahead of its first command.
    Links,
    /// A restore's route read between its addresses and its routes.
    Routes,
    /// A capture's IPv4 listings.
    Capture,
    /// A capture's IPv6 listings.
    Capture6,
    /// A bind's listing of the ENI's neighbor entries.
    Neighbors,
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
}

#[unit_fixture]
/// Starts a stand-in for each of `listings`, the [`Read`] it stands in for
/// and the text it prints on its standard error.
fn stand_ins(listings: &[(Read, &str)]) -> Vec<(Read, Box<dyn Started>)> {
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

    #[unit_fixture]
    /// The listing of each stand-in that no listing run took.
    fn unused(&self) -> Vec<Read> {
        (self.stand_ins.borrow().iter())
            .map(|&(read, _)| read)
            .collect()
    }
}

/// A listing run on the fake, with the stand-in that prints what it lists.
/// The run is told by its words once it is fed: the restore's link listing
/// by its arguments, its route read by the bound it runs within, a
/// capture's IPv6 program by its family, and the neighbor listing from a
/// capture's IPv4 program by its input.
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
            (["-o", "link", "show"], _) => Read::Links,
            (_, Some(_)) => Read::Routes,
            (args, None) if args.contains(&"-6") => Read::Capture6,
            _ if input.starts_with("neigh ") => Read::Neighbors,
            _ => Read::Capture,
        };
        let fake = &self.kernel.inner;
        let listing = run_once_finished(fake, &self.program, &args, self.stdout)
            .feed(input)
            .finish();
        match (listing, self.kernel.stand_in(read)) {
            (Ok(listing), Some(stand_in)) => stand_in.feed(&listing),
            (listing, _) => Box::new(Listed(listing)),
        }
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

#[unit_fixture]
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
        },
        state_dir: fixture.state_dir(),
    }
}

/// What one release showed: its answer, whether the record stayed as the
/// bind wrote it, whether a record stands at all, the ENI's driver behind
/// it, each command line the fake
/// kernel ran, each listing run the release asked for and each stand-in
/// that no listing run took.
struct Released {
    answer: Result<(), String>,
    intact: bool,
    kept: bool,
    driver: Option<String>,
    runs: Vec<String>,
    reads: Vec<Read>,
    unused: Vec<Read>,
}

impl Released {
    /// The command lines the release ran that are no listing a restore
    /// reads: its commands that write.
    fn writes(&self) -> Vec<&str> {
        (self.runs.iter().map(String::as_str))
            .filter(|run| !lists(run))
            .collect()
    }

    #[unit_fixture]
    /// Whether the release failed at its `network` step with an error that
    /// names `ip`'s sentence, and left the record as the bind wrote it.
    fn failed_on_the_flag(&self) -> bool {
        let named = (self.answer.as_ref()).is_err_and(|error| {
            error.contains("step: \"network\"") && error.contains(DUMP_INTERRUPTED)
        });
        named && self.intact
    }
}

#[unit_fixture]
/// Binds the fixture's ENI over the fake kernel, then releases it with a
/// stand-in for each of `listings`: the listing run it stands in for and
/// the text it prints on its standard error.
fn released_through(listings: &[(Read, &str)]) -> Released {
    let started = Instant::now();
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
    in_time(started);
    Released {
        answer,
        intact: std::fs::read(&record).is_ok_and(|kept| kept == written),
        kept: record.exists(),
        driver: observed(&fixture, ENI_BDF).0,
        runs: binder.kernel.inner.runs.take(),
        reads: binder.kernel.reads.take(),
        unused: binder.kernel.unused(),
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
            &seen.unused[..]
        ),
        (true, vec![], Some("ena"), &[Read::Links][..], &[][..]),
        "(failed at the network step on `ip`'s sentence with the record as written, the commands that \
         write, the ENI's driver, the listing runs, the stand-ins no run took) of {:?}",
        seen.answer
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
            &seen.unused[..]
        ),
        (
            true,
            vec!["link", "link", "addr"],
            &[Read::Links, Read::Routes][..],
            &[][..]
        ),
        "(failed at the network step on `ip`'s sentence with the record as written, the object of each \
         command that writes, the listing runs, the stand-ins no run took) of {:?} behind {:?}",
        seen.answer,
        seen.runs
    );
}

/// The control for the two cases above: the same listings through the same
/// stand-ins, which print another line on their standard error and end
/// with status 0, are read as the fake's own. The release ends `Ok`,
/// removes the record and runs the command lines of a release with no
/// stand-in.
#[test]
fn a_release_whose_listings_print_other_text_on_standard_error_restores_as_one_that_prints_none() {
    let noted = released_through(&[(Read::Links, OTHER_TEXT), (Read::Routes, OTHER_TEXT)]);
    let plain = released_through(&[]);
    assert_eq!(
        (
            noted.answer,
            noted.intact,
            noted.kept,
            &noted.runs,
            &noted.reads[..],
            &noted.unused[..]
        ),
        (
            Ok(()),
            false,
            false,
            &plain.runs,
            &[Read::Links, Read::Routes][..],
            &[][..]
        ),
        "(the answer, the record as the bind wrote it, a record standing, the command lines, the \
         listing runs, the stand-ins no run took) of the release beside text"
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
struct Bound {
    answer: Result<(), String>,
    wrote: bool,
    recorded: bool,
    driver: Option<String>,
    unused: Vec<Read>,
}

#[unit_fixture]
/// Binds the fixture's ENI over the fake kernel with a stand-in for each of
/// `listings`: the listing run it stands in for and the text it prints on
/// its standard error.
fn bound_through(listings: &[(Read, &str)]) -> Bound {
    let started = Instant::now();
    let stand_ins = stand_ins(listings);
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
    in_time(started);
    Bound {
        answer,
        wrote: !binder.kernel.inner.writes.borrow().is_empty(),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(&fixture, ENI_BDF).0,
        unused: binder.kernel.unused(),
    }
}

#[unit_fixture]
/// The stand-ins start ahead of the case's fixture, and the runner counts
/// each one's deadline from its start. A stand-in that passed its deadline
/// fails its run as a flagged listing does, so a case's answer shows the
/// flag only where the case ended inside that deadline from `started`, the
/// instant ahead of the first stand-in's start.
///
/// # Panics
///
/// Where the deadline of a tool run has passed since `started`.
fn in_time(started: Instant) {
    let took = started.elapsed();
    assert!(
        took < LIMITS.total,
        "premise: the case ends inside a stand-in's deadline, and took {took:?}"
    );
}

#[unit_fixture]
/// The refusal of a bind whose read of `what` failed.
fn unverifiable(what: &'static str) -> Result<(), String> {
    Err(format!(
        "{:?}",
        BindError::Eni(EniError::Unverifiable(what))
    ))
}

/// A capture admits a bind by what its listings hold: a route or a rule a
/// flagged listing left out is state the bind would not record and the
/// release would not restore. The capture's IPv4 listing and its IPv6
/// listing each refuse the bind where `ip` flags them, as a failed run of
/// `ip` does, before any driver write and with no record.
#[test]
fn a_bind_whose_capture_ip_flags_as_interrupted_is_refused_before_any_driver_write() {
    for read in [Read::Capture, Read::Capture6] {
        let seen = bound_through(&[(read, DUMP_INTERRUPTED)]);
        assert_eq!(
            (
                seen.answer,
                seen.wrote,
                seen.recorded,
                seen.driver.as_deref(),
                &seen.unused[..]
            ),
            (unverifiable("ip"), false, false, Some("ena"), &[][..]),
            "(the answer, a driver write, a record, the ENI's driver, the stand-ins no run took) of the \
             bind whose {read:?} is flagged"
        );
    }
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
            seen.recorded,
            seen.driver.as_deref(),
            &seen.unused[..]
        ),
        (unverifiable("neighbors"), false, Some("ena"), &[][..]),
        "(the answer, a record, the ENI's driver, the stand-ins no run took)"
    );
}

/// The control for the two cases above: the first run of each listing a
/// bind reads goes through a stand-in that prints another line on its
/// standard error and ends with status 0, and the bind succeeds with its
/// record written and the ENI on `vfio-pci`.
#[test]
fn a_bind_whose_listings_print_other_text_on_standard_error_succeeds() {
    let seen = bound_through(&[
        (Read::Capture, OTHER_TEXT),
        (Read::Capture6, OTHER_TEXT),
        (Read::Neighbors, OTHER_TEXT),
    ]);
    assert_eq!(
        (
            seen.answer,
            seen.recorded,
            seen.driver.as_deref(),
            &seen.unused[..]
        ),
        (Ok(()), true, Some("vfio-pci"), &[][..]),
        "(the answer, a record, the ENI's driver, the stand-ins no run took)"
    );
}
