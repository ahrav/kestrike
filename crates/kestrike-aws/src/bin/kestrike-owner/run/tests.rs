//! The cases of the word `run`: its usage and status table, its command line, the refusals that end it with
//! status 2 ahead of the owner lock, the bind of its thread to the owner's CPU, the rule of the boot's mark
//! around the dataplane's start, what keeps the process behind that start, the lab configuration's object
//! size, the end of an incarnation by its exit, by a store cycle's end and by a standby's wait, the two
//! callers of the composition's park, the run's end behind its handoffs, its handoffs in a child process
//! whose standard output is a pipe nobody reads or a regular file at its size limit, and the incarnation's
//! two clocks: that both follow the configuration's word, that no fixture stands in for a missing segment,
//! that the incarnation and the start take them from the one function that builds them, and that the start
//! says which source it loaded ahead of that function's call.
//!
//! A run behind its plan binds its thread and installs the process's one stop guard. So each run of a case
//! has a thread of its own, and the runs of this module go one at a time ([`ran_in`]). The cases need a
//! thread that is permitted two CPUs: a thread of one has no recovery CPU, and its run ends there. Such a
//! run also initializes the plan's storage on the host, so the cases need a base page of 4,096 bytes and
//! memory on NUMA node 0, and each such run leaves the storage's mappings in the test process: the
//! storage's drop unmaps none, by its own contract.
//!
//! No case runs the body of the dataplane, and none passes the assignment's admission: the host of a case
//! shows no instance as the binder stamps one, and this target's test build links the kernel crate without
//! its doubles. So the gates' construction, the store client's open, the bring-up and the incarnation's call
//! are held by no case of this module. The clocks' cases call the function that builds the two providers,
//! over a segment file of their own and a marker path that names no file, both in a directory that the case
//! made for itself, and start no owner: no case holds the function's wait beside a daemon that writes. The
//! start's line of its clock source, its call of the function and the incarnation's two uses of the result
//! are held by the code of their files, read as tokens, and the line under `fixture` also by each run of a
//! case that passes its place.

use std::cell::Cell;
use std::ffi::OsString;
use std::io::{self, BufRead, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kept_threads::child::{self, ExactChild, Launch, Launched};
use kestrike::bind::supervise::frames;
use kestrike::bind::supervise::page::{Edge, Request};
use kestrike::bind::{
    Custody, DeviceKind, HeldStart, Host, Mappings, Metadata, NvmeBinding, OwnerBudgets, OwnerLock,
    Seating,
};
use kestrike::failover::assignment::Content;
use kestrike::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use kestrike::failover::poll::{self, Holder, Reads, Verdict};
use kestrike::failover::records::{
    Ancestry, AttachmentEvent, CoveragePage, CreationSource, ERA, EventKind, Layout, Lineage,
    NamedCheckpoint, Namespace, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use kestrike::failover::report::Ended as Label;
use kestrike::failover::restart::Check;
use kestrike::failover::retire::Target;
use kestrike::host::config::{ClockSource, Config};
use kestrike::host::cycle::CycleEnd;
use kestrike::host::duties::{NamedVersion, PassEnd, Unpublished};
use kestrike::host::lab::LabStop;
use kestrike::host::lane::Plane;
use kestrike::host::link::Incarnation;
use kestrike::host::panic_note;
use kestrike::host::plan::{self, Plan};
use kestrike::host::recover::Role;
use kestrike::host::{BuiltHere, Exit, Refusal, Rerun};
use kestrike::native::{
    Cause, DataplaneError, DmaObserved, DmaPolicy, Ended, EnvError, Held, OpenRoad, OpenRoads,
    PinError, PinStep, PortError, RegistrationError, RegistrationStep, ReleaseReport, ReleaseStage,
    StartError, Supervisor,
};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::portable::{Reading, Trust, Untrusted};
use kestrike::storage::store::{
    Client, Item, Key, Store, StoreError, Unavailable, Watermark, WatermarkLog,
};
use kestrike::storage::{
    BufferConfigError, CpuSet, OsCode, Region, RetainedMapping, RunBounds, ServingClock,
};

use super::clock::{Clocks, clocks};
use super::exits::{ENDS, End, LABELS, usage, word};
use super::hold::{Parked, Unproven, in_reach};
use super::lines::{
    Counted, LINE_BYTES, Last, Lines, Under, kept_panic, kept_places, offered, panicked,
    quiet_panics, tell, tell_passes,
};
use super::listed::{Begun, Chosen, LIST_WORDS, PRINTED, Told, plane, plane_over, service};
use super::relayed::relayed;
use super::start::{
    Built, Seated, Start, Words, cleaned, closed, finished, first_records, first_writes, guarded,
    held_under, left, mapped, on, over, permits_format, settled,
};
use super::tenure::{Cycle, Outcome, Paging, Parking, Turns, lane_behind, park, reading};
use crate::lab_tests::{
    INSTANCE, identity_host, lab_host, locking, mapping, record, simulated, snapshot, spawning,
    state_dir, verified,
};

/// The usage text, whole.
const USAGE: &str = concat!(
    "usage: kestrike-owner run --config FILE --incarnation N --ended LABEL --takeover STATE\n",
    "  N      the incarnation the starter assigns this run, a whole number above zero\n",
    "  LABEL  the label of the volume's last end: none, stopped, rerun, held, deposed, retire, refused, ",
    "retired, fault, role-changed, takeover\n",
    "  STATE  the starter's reading of the takeovers of the volume's earlier runs: settled, or unsettled ",
    "where it keeps one or does not know one's outcome\n",
    "exit status:\n",
    "  0  the incarnation ended stopped, as a stop request ends a tenure or a park; a stop request inside ",
    "a bring-up ends it held, with status 4\n",
    "  1  the start ended short behind an accepted configuration and key file: the run's line says where, ",
    "and says what the next start does where a device was left in reach of memory\n",
    "  2  the command line, the configuration, the key file or a value the start is planned from is ",
    "refused, or another host built this program\n",
    "  3  the incarnation ended, or left its park, for a cause the next one resolves from the records\n",
    "  4  the sequence holds at the shard record's last known tenure, or the bring-up ended short of ",
    "serving, as on a stop request\n",
    "  5  a later tenure of the shard exists\n",
    "  6  the incarnation ended, or left its park, on a fault\n",
    "  7  the records name this host standby or in no role; this build runs no standby's wait, and no ",
    "recovery ran\n",
    "  8  a line of the run was not written whole; the last line on standard error names the tallies of ",
    "the two streams, and the line ahead of it the end\n",
    "  9  a store request ended unknown or failed as unavailable, or the cycle's end is not proven, as ",
    "behind any panic the process contained; the next start follows a reset\n",
    "  10  the mark of the boot in the state directory ended the start, with no memory of the dataplane ",
    "taken: a mark of this boot stands that no proven stop lifted, at its name or where a removal set ",
    "it aside, or the mark cannot be read, told stale or removed, or the directory cannot be listed ",
    "for it, or this start's proofs of each function the mappings record lifted the mark; the run's ",
    "line says which end it is, and names the reboot where one is asked; a proof that the line ",
    "names by a step has read its function, the volume's controller or the network function the ",
    "line names, and from step 6 on, as behind a lift, it can have written the controller's ",
    "disable or the network device's reset\n",
    "  11  the serving tenure ended as planned: a roll at its bound, a restart request, or a transfer that ",
    "left the records naming the tenure; the next incarnation resolves its role from the records\n",
    "  13  a stop of a device was not proven on a host that may run without an IOMMU, inside the ",
    "incarnation's stop, at a deadline or behind an unwind: a next start that finds the mark of the boot ",
    "proves the devices quiet or asks for a reboot of the host, and one that finds none goes on\n",
    "  behind a start or a stop that leaves a device unproven on a host with an IOMMU the process does ",
    "not end: it keeps its custody, and its line asks for its end",
);

/// The words of `--ended`, each with the label it names, written out: `none` and the eight labels of the
/// closed set.
const PAIRS: [(&str, Option<Label>); 11] = [
    ("none", None),
    ("stopped", Some(Label::Stopped)),
    ("rerun", Some(Label::Rerun)),
    ("held", Some(Label::Held)),
    ("deposed", Some(Label::Deposed)),
    ("retire", Some(Label::Retire)),
    ("refused", Some(Label::Refused)),
    ("retired", Some(Label::Retired)),
    ("fault", Some(Label::Fault)),
    ("role-changed", Some(Label::RoleChanged)),
    ("takeover", Some(Label::Takeover)),
];

#[test]
fn the_usage_text_and_the_statuses_are_one_table() {
    assert_eq!(usage(), USAGE);
    let statuses: Vec<u8> = ENDS.iter().map(|(_, status, _)| *status).collect();
    assert_eq!(statuses, (0..=11).chain([13]).collect::<Vec<u8>>());
    let named = [
        End::Stopped,
        End::Failed,
        End::Refused,
        End::Rerun,
        End::Held,
        End::Deposed,
        End::Fault,
        End::Waits,
        End::Unwritten,
        End::Cycle,
        End::Marked,
        End::Planned,
        End::Left,
    ];
    let numbers = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13];
    assert_eq!(named.map(End::status), numbers, "each end by its number");
    let listed: Vec<End> = ENDS.iter().map(|(end, ..)| *end).collect();
    assert_eq!(listed, named, "each row holds the end of its number");
    for (at, (end, status, _)) in ENDS.iter().enumerate() {
        assert_eq!(end.status(), *status);
        let again = ENDS.iter().skip(at + 1).any(|(other, ..)| other == end);
        assert!(!again, "{end:?} stands once");
    }
    assert_eq!(LABELS, PAIRS);
    for (named, label) in PAIRS {
        assert_eq!(word(label), named);
    }
}

pub(crate) fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The one form reads into its four values, for each label's word with the label the written pairs give it
/// and for each word of `--takeover`, and the incarnation reads through its whole type: the widest, 2^64 - 1,
/// reads as itself. Every other command line reads as none: a word missing or added, the six words ahead of
/// `--takeover` alone, the words in another order, an incarnation of zero, beyond its type or no number, a
/// label or a takeover word outside its closed set, and the one form with one of its four flag words in
/// another spelling and every other word as it reads.
#[test]
fn the_one_command_line_reads_into_its_words_and_every_other_reads_as_none() {
    const HEAD: [&str; 4] = ["--config", "/etc/owner.conf", "--incarnation", "7"];
    let with = |tail: &[&str]| words(&[&HEAD[..], tail].concat());
    for (named, label) in PAIRS {
        for (state, unsettled) in [("settled", false), ("unsettled", true)] {
            let line = with(&["--ended", named, "--takeover", state]);
            let read = Words::read(&line).expect("the one form");
            assert_eq!(read.config, PathBuf::from("/etc/owner.conf"));
            assert_eq!(Some(read.incarnation), Incarnation::new(7));
            assert_eq!((read.ended, read.unsettled), (label, unsettled));
        }
    }
    let widest = [
        "--config",
        "/etc/owner.conf",
        "--incarnation",
        "18446744073709551615",
        "--ended",
        "none",
        "--takeover",
        "unsettled",
    ];
    let read = Words::read(&words(&widest)).expect("the widest incarnation");
    assert_eq!(Some(read.incarnation), Incarnation::new(u64::MAX));
    let tail = ["--ended", "none", "--takeover", "settled"];
    let numbered = |number: &'static str| {
        let head = ["--config", "/etc/owner.conf", "--incarnation", number];
        words(&[&head[..], &tail[..]].concat())
    };
    let refused: [Vec<OsString>; 13] = [
        words(&[]),
        words(&HEAD),
        with(&["--ended", "none"]),
        with(&["--ended", "none", "--takeover"]),
        with(&["--ended", "none", "--takeover", "settled", "more"]),
        with(&["--takeover", "settled", "--ended", "none"]),
        words(&[&HEAD[2..], &HEAD[..2], &tail[..]].concat()),
        numbered("0"),
        numbered("18446744073709551616"),
        numbered("seven"),
        with(&["--ended", "Stopped", "--takeover", "settled"]),
        with(&["--ended", "parked", "--takeover", "settled"]),
        with(&["--ended", "none", "--takeover", "Settled"]),
    ];
    for line in &refused {
        assert_eq!(Words::read(line), None, "{line:?}");
    }
    for state in ["", "true", "false", "kept", "unknown"] {
        let line = with(&["--ended", "none", "--takeover", state]);
        assert_eq!(Words::read(&line), None, "{line:?}");
    }
    let form = [&HEAD[..], &tail[..]].concat();
    assert!(Words::read(&words(&form)).is_some(), "the one form");
    let others = [
        (0, "--conf"),
        (2, "--incarnations"),
        (4, "--end"),
        (6, "--takeovers"),
    ];
    for (at, other) in others {
        let mut line = form.clone();
        line[at] = other;
        assert_eq!(Words::read(&words(&line)), None, "{line:?}");
    }
}

/// The boot the cases' host reads as its own: the boot the lab host's mappings name, so a run that reads it
/// holds those mappings as its own and goes on to the assignment's read.
const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000001";
/// Another boot's id.
const EARLIER: &str = "f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0f";
/// The mark's name in a state directory.
const MARK: &str = "cell-unstopped";
/// The bytes the plan's budgets admit to one owner: 268,435,456 for the storage's engine, 1,073,741,824 for
/// the start and 1,073,741,824 for the capture's headroom.
const BUDGETS: u64 = 2_415_919_104;
const NVME_BUDGETS: u64 = 2_416_005_120;
/// A `meminfo` text whose `MemAvailable` is [`BUDGETS`]: 2,359,296 kB.
const HELD_MEMINFO: &str = "MemTotal:       16000000 kB\nMemAvailable:    2359296 kB\n";

/// Held across each run of this module: a run installs the process's one stop guard.
pub(super) static RUNS: Mutex<()> = Mutex::new(());

/// A sink that keeps what it is written, and the CPUs the thread of its last write was permitted.
#[derive(Clone, Default)]
pub(super) struct Kept {
    bytes: Arc<Mutex<Vec<u8>>>,
    cpus: Arc<Mutex<Option<CpuSet>>>,
}

impl Kept {
    pub(super) fn text(&self) -> String {
        let bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8(bytes.clone()).expect("the lines are text")
    }

    fn writer_cpus(&self) -> Option<CpuSet> {
        *self.cpus.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let permitted = CpuSet::current().ok();
        *self.cpus.lock().unwrap_or_else(PoisonError::into_inner) = permitted;
        let mut kept = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A metadata service that answers no read: no run of a case reaches one.
pub(super) struct Unread;

impl Metadata for Unread {
    fn get(&self, _: &str) -> io::Result<String> {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// What one run left: its status, the lines of its standard error (those written ahead of the handoffs, then
/// those the handoff's drain thread wrote), the lines of its standard output, the CPUs its thread was
/// permitted ahead of the run and behind it, and the CPUs the thread that wrote its last line was permitted.
struct Ran {
    status: u8,
    err: String,
    out: String,
    cpus: [CpuSet; 2],
    writer_cpus: Option<CpuSet>,
    postures: u32,
}

fn seated((recovery, processor): (CpuSet, u32)) -> Result<Seated, String> {
    super::start::bound(processor).map_err(|error| error.to_string())?;
    Ok(Seated {
        processor,
        node: None,
        recovery,
        checks: Vec::new(),
        shares: None,
        said: Vec::new(),
    })
}

const PAGES: &str = "kestrike-owner: run: bytes in 2 MiB pages: ";

fn unpaged(direct: Vec<u8>) -> String {
    let text = String::from_utf8(direct).expect("the lines are text");
    let lines = text.split_inclusive('\n');
    lines.filter(|line| !line.starts_with(PAGES)).collect()
}

/// One run of `line` on a thread of its own, on a host whose boot reads as `boot`.
fn ran_in(line: &[&str], boot: Option<&str>) -> Ran {
    ran_on(line, boot, UNCONTAINED)
}

const fn posture(guest_iommu: Option<bool>, vfio_no_iommu: Option<bool>) -> DmaObserved {
    DmaObserved {
        guest_iommu,
        vfio_no_iommu,
        movable: None,
    }
}

const CONTAINED: DmaObserved = posture(Some(true), Some(false));
pub(super) const UNCONTAINED: DmaObserved = posture(Some(false), Some(true));
const UNREAD: DmaObserved = posture(None, Some(false));

fn ran_on(line: &[&str], boot: Option<&str>, observed: DmaObserved) -> Ran {
    let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
    let run = || {
        let before = CpuSet::current().expect("the thread's affinity mask");
        let (host, mut direct) = (Host::system(), Vec::new());
        let (out, err) = (Kept::default(), Kept::default());
        let identity = || boot.map(|boot| ("i-0123456789abcdef0".to_owned(), boot.to_owned()));
        let handoffs = |_: usize| patient(out.clone(), err.clone());
        let readings = Cell::new(0);
        let start = Start {
            host: &host,
            built: &simulated,
            identity: &identity,
            metadata: &Unread,
            cpus: &plan::recovery_cpus,
            mapped: &|config| mapped(&config.state),
            memory: &|| Ok(BUDGETS),
            entered: &|_, _, _, sample| seated(sample),
            posture: &|| {
                readings.set(readings.get() + 1);
                observed
            },
            locks: Path::new(kestrike::bind::DEVICE_LOCKS),
            err: &mut direct,
            lines: &handoffs,
            rings: &|| Ok(()),
            gate: &|_| Ok(()),
        };
        let status = start.run(&words(line));
        let behind = CpuSet::current().expect("the thread's affinity mask");
        let direct = unpaged(direct);
        Ran {
            status,
            err: format!("{direct}{}", err.text()),
            out: out.text(),
            cpus: [before, behind],
            writer_cpus: err.writer_cpus(),
            postures: readings.get(),
        }
    };
    std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
}

/// The status and the lines of standard error of one run of `line` in the boot [`BOOT`].
fn ran(line: &[&str]) -> (u8, String) {
    let ran = ran_in(line, Some(BOOT));
    assert_eq!(
        ran.out, "",
        "a run that opens nothing writes no open's line"
    );
    (ran.status, ran.err)
}

/// The status and the lines of one run of `line`, which leaves every entry of `dirs` as it stood.
fn kept(dirs: [&Path; 2], line: &[&str]) -> (u8, String) {
    let before = snapshot(dirs);
    let ended = ran(line);
    assert_eq!(snapshot(dirs), before, "{line:?}");
    ended
}

/// The command line that runs the configuration at `config` as incarnation `incarnation` behind the last end
/// `ended`.
pub(super) fn line<'l>(config: &'l Path, incarnation: &'l str, ended: &'l str) -> [&'l str; 8] {
    let config = config.to_str().expect("the configuration's path is text");
    [
        "--config",
        config,
        "--incarnation",
        incarnation,
        "--ended",
        ended,
        "--takeover",
        "unsettled",
    ]
}

/// Writes `text` as the private file `path`, in place of a file that stands there.
pub(crate) fn private(path: &Path, text: &str) {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => panic!("{path:?}: {error}"),
        _ => {}
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the case's file");
    file.write_all(text.as_bytes()).expect("the file's text");
}

/// A command line of another form than the one ends with status 2 and the usage text alone.
#[test]
fn a_command_line_of_another_form_ends_with_the_usage_and_status_2() {
    let (status, lines) = ran(&["--config", "/etc/owner.conf"]);
    assert_eq!((status, lines), (2, format!("kestrike-owner: {USAGE}\n")));
}

/// The words of a supervisor's start read as the one form with the status descriptor's number behind it,
/// and the one form alone reads with none. Every other place or form of the descriptor's
/// words reads as none: the flag with no number, a number that is no number or is beyond a descriptor's
/// type, the two words ahead of the one form, and the two words twice. A reader that took the flag at any
/// place would read the line that opens with it, and one that dropped a number it could not read would
/// start a supervised run with no relay.
#[test]
fn the_status_descriptor_s_words_read_behind_the_one_form_alone() {
    let one = line(Path::new("/etc/owner.conf"), "7", "held");
    let read = Words::read(&words(&one)).expect("the one form");
    assert_eq!(Words::relayed(&words(&one)), Some((read.clone(), None)));
    let supervised = [&one[..], &["--status-fd", "12"][..]].concat();
    assert_eq!(Words::relayed(&words(&supervised)), Some((read, Some(12))));
    let behind: [&[&str]; 4] = [
        &["--status-fd"],
        &["--status-fd", "three"],
        &["--status-fd", "4294967296"],
        &["--status-fd", "3", "--status-fd", "4"],
    ];
    for behind in behind {
        let line = [&one[..], behind].concat();
        assert_eq!(Words::relayed(&words(&line)), None, "{line:?}");
    }
    let ahead = [&["--status-fd", "3"][..], &one[..]].concat();
    assert_eq!(Words::relayed(&words(&ahead)), None, "{ahead:?}");
}

/// A status descriptor that is no write end of a status pipe ends the run with status 2 and the one line
/// that says so, ahead of the configuration's load: a standard stream's number, and a number that names no
/// open descriptor. The write end of a status pipe is taken: the run goes on to its configuration, whose
/// refusal is then its line, it writes no frame, and its own descriptor on the pipe is closed by its
/// return, so the pipe reads closed once the case has dropped its end. A run that judged no descriptor
/// would load the configuration under a number that names nothing, and one that refused every descriptor
/// could not be supervised.
#[test]
fn a_status_descriptor_that_is_no_status_pipe_s_write_end_ends_the_run_with_status_2() {
    let config = Path::new("/nonexistent/owner.conf");
    let one = line(config, "1", "none");
    let relayed = |number: &str| ran(&[&one[..], &["--status-fd", number][..]].concat());
    let refusal = "kestrike-owner: run: the status descriptor is refused: ";
    let standard = format!("{refusal}a status descriptor stands above the standard streams\n");
    assert_eq!(relayed("0"), (2, standard));
    let (status, lines) = relayed("2147483647");
    assert_eq!(status, 2, "{lines}");
    assert!(
        lines.starts_with(refusal) && lines.ends_with("(os error 9)\n"),
        "{lines}"
    );
    assert_eq!(lines.matches('\n').count(), 1, "{lines}");

    let (mut read, theirs) = frames::pipe().expect("a status pipe");
    let (status, lines) = relayed(&theirs.as_raw_fd().to_string());
    assert_eq!(status, 2, "{lines}");
    let unloaded = "kestrike-owner: run: the configuration is refused: ";
    assert!(lines.starts_with(unloaded), "{lines}");
    drop(theirs);
    // A process another case forked holds a copy of the write end until its exec.
    let bound = Instant::now() + Duration::from_secs(30);
    loop {
        match frames::next(&mut read) {
            frames::Next::Closed => break,
            frames::Next::Empty => {
                assert!(Instant::now() < bound, "the status pipe did not close");
                std::thread::sleep(Duration::from_millis(1));
            }
            frames::Next::Frame(frame) => {
                panic!("a frame of a run that published nothing: {frame:?}")
            }
        }
    }
}

/// The lab host of one case with a key file for both of its configuration's clients: its files' directory,
/// its state directory and its configuration.
pub(super) fn keyed_host(row: &str) -> (PathBuf, PathBuf, PathBuf) {
    let (files, state, config) = lab_host(row, None);
    let keys = format!("11={}\n12={}\n", "1a".repeat(32), "2b".repeat(32));
    private(&files.join("principals.1"), &keys);
    (files, state, config)
}

/// The configuration at `config` with `from` replaced by `to`, as the private file `name` beside it.
pub(crate) fn changed(config: &Path, name: &str, from: &str, to: &str) -> PathBuf {
    let text = std::fs::read_to_string(config).expect("the configuration's text");
    assert!(text.contains(from), "{from:?} stands in the configuration");
    let path = config.with_file_name(name);
    private(&path, &text.replace(from, to));
    path
}

pub(crate) fn removed(dirs: [PathBuf; 2]) {
    for dir in dirs {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The lines a run of these cases ends with behind its plan and the mark's rule. The first names the clock
/// source the start loaded, the fixture's, since a case's configuration holds no `clock` line. The second
/// is cut behind its head: the state directory of a case holds no host key, so the assignment's read ends
/// the start ahead of the gates, the store and the dataplane.
const UNSTARTED: &str = concat!(
    "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n",
    "kestrike-owner: run: the clock source this start loaded: fixture\n",
    "kestrike-owner: run: the assignment: ",
);

const PLACED: &str = "kestrike-owner: run: the engine budget holds the last bytes of a record for 1156 of the \
                      storage's 1156 slots\n";

fn placed_unstarted(lines: &str) -> bool {
    let behind = lines.strip_prefix(PLACED);
    behind.is_some_and(|behind| behind.starts_with(UNSTARTED))
}

/// A program that another host built, or whose host shows no instance, ends with status 2 and one line that names both
/// hosts and the act, behind an accepted configuration and key file. It takes no lock: the state directory stands as it
/// stood. A start that asked behind its lock leaves the lock's file.
#[test]
fn a_run_on_a_host_that_did_not_build_it_ends_with_status_2_ahead_of_the_owner_lock() {
    let (files, state, config) = keyed_host("run-elsewhere");
    let before = snapshot([&files, &state]);
    // The host's trees are no `sysfs` mount, so the binder's reader takes no instance from them.
    let (host, trees) = identity_host(Some(("i-0123456789abcdef0", BOOT)));
    let mut direct = Vec::new();
    let handoffs = |_: usize| patient(Kept::default(), Kept::default());
    let line = words(&line(&config, "1", "none"));
    let asked = (&host, &BuiltHere::ask as &Built);
    let status = on(asked, &trees.join("locks"), &line, &mut direct, &handoffs);
    let said = String::from_utf8(direct).expect("the lines are text");
    assert_eq!(status, 2, "{said}");
    assert!(
        said.starts_with("kestrike-owner: run: this lab build names "),
        "{said}"
    );
    let act = "and the running host shows no instance: build it on the host that runs it\n";
    assert!(said.ends_with(act) && said.lines().count() == 1, "{said}");
    assert_eq!(snapshot([&files, &state]), before);
    std::fs::remove_dir_all(trees).expect("the host's trees");
    removed([files, state]);
}

const WORD_CASE: &str = "run::tests::the_environment_of_the_running_host_names_no_builder";

fn asked() -> String {
    match BuiltHere::ask(&Host::system()) {
        Ok(_) => "built here".to_owned(),
        Err(refused) => refused.to_string(),
    }
}

/// The builder's name stands in the binary: a process whose environment names its own host's instance in the build's
/// variable gets the answer that a process without the variable gets. A program that read the variable as it runs
/// answers the first one that it was built here. On a host with no instance the two answers agree under either
/// program, so there the case shows nothing.
#[test]
fn the_environment_of_the_running_host_names_no_builder() {
    if child::is_child(WORD_CASE) {
        one_case_child();
        child::report(&asked());
        return;
    }
    let shown = Host::system().shown_instance().unwrap_or_default();
    let env = [("KESTRIKE_LAB_INSTANCE", std::ffi::OsStr::new(&shown))];
    let started = ExactChild::spawn_through(alone, WORD_CASE, &env).expect("the child");
    let outcome = started.finish(Instant::now() + Duration::from_secs(60));
    let child::Outcome::Completed { reports } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(reports.last(), Some(&asked()), "{reports:?}");
}

/// REFUSE-BEFORE-ACCESS: a configuration that does not load, a key file that does not load, a key file that
/// holds a key for one of the configuration's two clients alone, a second configuration of the same host
/// whose `put` line grants a principal that is no client of it, a configuration that stands under a record's
/// staging name in its own state directory, and a configuration whose port the wire's constructor refuses
/// each end the run with status 2 and one line, the refusal. The grant and the place are refused by the
/// admission the lab's other words pass (`lab_provision`), in its words. Each refused run stands with no
/// owner lock held and no lock file in the state directory and leaves every entry of the two directories as
/// it stood, so a run that takes the lock ahead of a refusal, the plan's among them, leaves the lock's file
/// and fails the case; a run that takes it over the configuration at the staging name also has the lock's
/// sweep remove that file. A configuration that states a rate of 100 operations a second for its `ebs` volume
/// is refused by the plan with both numbers. The last runs, of the host's own configuration and of that
/// configuration with an io2 volume's two rates, stand under the lock the case then holds: behind accepted
/// values each ends at that lock with status 1 and changes no entry. A start that refused every stated rate
/// ends the second at status 2.
#[test]
fn a_refused_configuration_key_file_or_port_ends_with_status_2_ahead_of_the_owner_lock() {
    let _locks = locking();
    let (files, state, config) = lab_host("run-front", None);
    let dirs = [files.as_path(), state.as_path()];
    let absent = files.join("absent.conf");
    let unloaded = "kestrike-owner: run: the configuration is refused: File(Open)\n";
    let refused = kept(dirs, &line(&absent, "1", "none"));
    assert_eq!(refused, (2, unloaded.to_owned()));
    let unkeyed = "kestrike-owner: run: the key file is refused: File(Open)\n";
    let refused = kept(dirs, &line(&config, "1", "none"));
    assert_eq!(refused, (2, unkeyed.to_owned()));
    let keys = files.join("principals.1");
    private(&keys, &format!("11={}\n", "1a".repeat(32)));
    let unpaired =
        "kestrike-owner: run: the key file is refused: Ring(Missing { principal: 12 })\n";
    let refused = kept(dirs, &line(&config, "1", "none"));
    assert_eq!(refused, (2, unpaired.to_owned()));
    private(
        &keys,
        &format!("11={}\n12={}\n", "1a".repeat(32), "2b".repeat(32)),
    );
    let text = std::fs::read_to_string(&config).expect("the configuration's text");
    assert!(text.contains("\nput=11;12\n"), "{text}");
    let ungranted = files.join("ungranted.conf");
    private(&ungranted, &text.replace("\nput=11;12\n", "\nput=11;13\n"));
    let unknown = "kestrike-owner: run: the configuration is refused: the clients' keys are refused: \
                   Put(Unknown { principal: 13 })\n";
    let refused = kept(dirs, &line(&ungranted, "1", "none"));
    assert_eq!(refused, (2, unknown.to_owned()));
    // A configuration under a record's staging name in its own state directory, which the lock's sweep
    // removes where it reads as a whole record: the place is refused and the file stays, byte for byte.
    let staged = state.join("mappings.tmp");
    private(&staged, &text);
    let refused = kept(dirs, &line(&staged, "1", "none"));
    let unplaced = "kestrike-owner: run: the configuration is refused: the name of the configuration ends in \
                    \".tmp\" or \".displaced\", in some ASCII case, which the record writer reserves for its own \
                    entries\n";
    assert_eq!(refused, (2, unplaced.to_owned()));
    std::fs::remove_file(&staged).expect("the case's own file");
    // The owner's source ports run from its base port, and none lies past 65535.
    let unwired = changed(&config, "unwired.conf", "port=4000\n", "port=65535\n");
    let (status, lines) = kept(dirs, &line(&unwired, "1", "none"));
    let refused = "kestrike-owner: run: the configuration is refused for the mapped ebs device 0000:00:1f.0: the values of port, client are refused: ";
    assert!(
        status == 2 && lines.starts_with(refused),
        "{status}: {lines}"
    );
    // A volume of 100 operations a second ends 4 commands in the 45 ms that half the Report deadline of 100 ms
    // leaves beside a Report's own 5 ms.
    let rates = "port=4000\nvolume_iops=100\nvolume_bytes_per_sec=4194304000\n";
    let slow = changed(&config, "slow.conf", "port=4000\n", rates);
    let stated = "kestrike-owner: run: the configuration is refused for the mapped ebs device 0000:00:1f.0: the \
                  values of volume_iops, volume_bytes_per_sec, report_deadline_us are refused: the rate stated of \
                  the volume ends 4 commands in half the Report deadline of 100000 microseconds less the 5000 of a \
                  Report's own service, under the 16 commands of the kind's table: a Report behind a full table \
                  would pass half its deadline, the rule's target, so the plan raises the table to no such \
                  rate; state the rate the volume is provisioned for, or state none and plan the kind's table\n";
    let refused = kept(dirs, &line(&slow, "1", "none"));
    assert_eq!(refused, (2, stated.to_owned()));
    let rates = "port=4000\nvolume_iops=16000\nvolume_bytes_per_sec=4194304000\n";
    let rated = changed(&config, "rated.conf", "port=4000\n", rates);
    let held = OwnerLock::acquire(&state).expect("the case holds the owner lock");
    let locked = "kestrike-owner: run: refused: the state directory's lock is held\n";
    for accepted in [&config, &rated] {
        let accepted = kept(dirs, &line(accepted, "7", "rerun"));
        assert_eq!(accepted, (1, format!("{PLACED}{locked}")));
    }
    drop(held);
    removed([files, state]);
}

#[test]
fn a_run_behind_its_plan_binds_its_thread_to_one_cpu_it_was_permitted() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-cpu");
    drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
    let before = snapshot([&files, &state]);
    let absent = files.join("absent.conf");
    let refused = ran_in(&line(&absent, "1", "none"), Some(BOOT));
    let cpus = |set: &CpuSet| set.cpus().collect::<Vec<usize>>();
    let [ahead, behind] = refused.cpus;
    assert_eq!((refused.status, cpus(&behind)), (2, cpus(&ahead)));
    assert!(ahead.len() >= 2, "the cases need a thread of two CPUs");
    let bound = ran_in(&line(&config, "1", "none"), Some(BOOT));
    assert!(
        bound.status == 1 && placed_unstarted(&bound.err),
        "{}: {}",
        bound.status,
        bound.err
    );
    let [ahead, behind] = bound.cpus;
    assert_eq!(behind.len(), 1, "{:?}", cpus(&behind));
    assert!(cpus(&behind).iter().all(|&cpu| ahead.contains(cpu)));
    let writer = bound.writer_cpus.as_ref().map(cpus);
    let apart: Vec<usize> = cpus(&ahead)
        .into_iter()
        .filter(|&cpu| !behind.contains(cpu))
        .collect();
    assert_eq!(writer, Some(apart), "the drain thread");
    let (lowest, highest) = (cpus(&ahead)[0], cpus(&ahead)[ahead.len() - 1]);
    let mut recovery = ahead;
    recovery.remove(highest);
    let given = |sample: Result<(CpuSet, u32), String>, made: bool| {
        let one = CpuSet::from_cpus(&[lowest]).expect("a CPU of the mask");
        one.apply_current().expect("the bind to the lowest CPU");
        let (host, mut direct) = (Host::system(), Vec::new());
        let (out, err) = (Kept::default(), Kept::default());
        let handoffs = |_: usize| match made {
            true => patient(out.clone(), err.clone()),
            false => Err(io::Error::other("no thread starts")),
        };
        let start = Start {
            host: &host,
            built: &simulated,
            identity: &|| Some(("i-0123456789abcdef0".to_owned(), BOOT.to_owned())),
            metadata: &Unread,
            cpus: &|| sample.clone(),
            mapped: &|config| mapped(&config.state),
            memory: &|| Ok(BUDGETS),
            entered: &|_, _, _, sample| seated(sample),
            posture: &|| UNCONTAINED,
            locks: Path::new(kestrike::bind::DEVICE_LOCKS),
            err: &mut direct,
            lines: &handoffs,
            rings: &|| Ok(()),
            gate: &|_| Ok(()),
        };
        let status = start.run(&words(&line(&config, "1", "none")));
        let behind = CpuSet::current().expect("the thread's affinity mask");
        let direct = unpaged(direct);
        (status, format!("{direct}{}", err.text()), cpus(&behind))
    };
    let threaded = |sample, made| {
        let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
        let run = || given(sample, made);
        std::thread::scope(|scope| scope.spawn(run).join().expect("the start's thread"))
    };
    let said = |what: &str| format!("kestrike-owner: run: {what}\n");
    let unsampled = threaded(Err("the thread's CPUs: unread".to_owned()), true);
    let short = (1, said("the thread's CPUs: unread"), vec![lowest]);
    assert_eq!(unsampled, short, "a sample that failed");
    let sampled = Ok((recovery, highest as u32));
    let unmade = threaded(sampled.clone(), false);
    let short = (
        1,
        format!("{PLACED}{}", said("the output streams: no thread starts")),
        cpus(&recovery),
    );
    assert_eq!(unmade, short, "handoffs that cannot be made");
    let (status, lines, behind) = threaded(sampled, true);
    assert!(status == 1 && placed_unstarted(&lines), "{status}: {lines}");
    assert_eq!(behind, [highest]);
    assert_eq!(snapshot([&files, &state]), before);
    removed([files, state]);
}

/// If the available-memory reading fails or falls below [`BUDGETS`], the run ends with status 1 and one line
/// on `Start::err` before handoff. The run preserves its thread's CPUs and the entries of both directories.
/// A reading of exactly [`BUDGETS`] lets the run continue to the assignment's read. The run reads available
/// memory exactly once if its plan is accepted and zero times if its plan is refused.
#[test]
fn a_run_holds_its_host_s_available_memory_to_the_plan_s_budgets_ahead_of_its_handoffs() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-memory");
    drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
    let before = snapshot([&files, &state]);
    let given = |config: &Path, reading: Result<u64, String>| {
        let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
        let run = || {
            let cpus = || CpuSet::current().map(|set| set.cpus().collect::<Vec<usize>>());
            let ahead = cpus().expect("the thread's affinity mask");
            let (host, mut direct) = (Host::system(), Vec::new());
            let (out, err) = (Kept::default(), Kept::default());
            let (readings, made) = (Cell::new(0u32), Cell::new(0u32));
            let memory = || {
                readings.set(readings.get() + 1);
                reading.clone()
            };
            let handoffs = |_: usize| {
                made.set(made.get() + 1);
                patient(out.clone(), err.clone())
            };
            let start = Start {
                host: &host,
                built: &simulated,
                identity: &|| Some(("i-0123456789abcdef0".to_owned(), BOOT.to_owned())),
                metadata: &Unread,
                cpus: &plan::recovery_cpus,
                mapped: &|config| mapped(&config.state),
                memory: &memory,
                entered: &|_, _, _, sample| seated(sample),
                posture: &|| UNCONTAINED,
                locks: Path::new(kestrike::bind::DEVICE_LOCKS),
                err: &mut direct,
                lines: &handoffs,
                rings: &|| Ok(()),
                gate: &|_| Ok(()),
            };
            let status = start.run(&words(&line(config, "1", "none")));
            let kept = cpus().expect("the thread's affinity mask") == ahead;
            let direct = String::from_utf8(direct).expect("the lines are text");
            let counts = (readings.get(), made.get(), kept);
            (status, direct, err.text(), counts)
        };
        std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
    };
    let said = |what: &str| format!("kestrike-owner: run: {what}\n");
    let short = |available: u64| {
        said(&format!(
            "the host reports {available} bytes of memory available, fewer than the 2415919104 bytes the \
             plan's budgets admit to one owner"
        ))
    };
    let unstarted = (1, 0, true);
    assert_eq!(
        given(&config, Ok(BUDGETS - 1)),
        (1, short(2_415_919_103), String::new(), unstarted),
        "a start that admits a host one byte under the budgets, or that takes no reading, goes on"
    );
    assert_eq!(
        given(&config, Ok(1_342_177_280)),
        (1, short(1_342_177_280), String::new(), unstarted),
        "a start that holds the reading to the engine's budget and the start's alone admits this host"
    );
    let failed = "meminfo: Permission denied (os error 13)";
    assert_eq!(
        given(&config, Err(failed.to_owned())),
        (
            1,
            said(&format!(
                "the host's available memory does not read: {failed}"
            )),
            String::new(),
            unstarted
        ),
        "a start that takes a failed reading for enough goes on, and one that takes it for zero names a count"
    );
    assert_eq!(snapshot([&files, &state]), before);
    let (status, direct, lines, counts) = given(&config, Ok(BUDGETS));
    assert!(
        status == 1 && lines.starts_with(UNSTARTED),
        "a start that asks one byte above the budgets ends this run short: {status}: {direct}{lines}"
    );
    let paged = |text: &str| {
        let shares = text.strip_prefix(PAGES)?.strip_suffix(" bytes\n")?;
        let (control, index) = shares.split_once(" bytes, ")?;
        let control = control.strip_prefix("0 of the control mapping's ")?;
        let index = index.strip_prefix("0 of the index mapping's ")?;
        Some([control, index].map(|bytes| bytes.parse::<usize>().ok()))
    };
    assert!(
        matches!(
            direct.strip_prefix(PLACED).and_then(paged),
            Some([Some(4_096..2_097_152), Some(4_096..2_097_152)])
        ),
        "a table of less than 2 MiB lies in no page of 2 MiB, and the start's one line states both: {direct}"
    );
    assert_eq!(counts, (1, 1, false));
    assert_eq!(snapshot([&files, &state]), before);
    let unwired = changed(&config, "unwired.conf", "port=4000\n", "port=65535\n");
    let (status, direct, _, counts) = given(&unwired, Ok(0));
    let refused = "kestrike-owner: run: the configuration is refused for the mapped ebs device 0000:00:1f.0: the values of port, client are refused: ";
    assert!(
        status == 2 && direct.starts_with(refused),
        "a start that reads the host's memory ahead of its plan ends this run with status 1: {status}: {direct}"
    );
    assert_eq!(counts, (0, 0, true));
    let own = |meminfo: Option<&str>| {
        let (host, trees) = identity_host(Some(("i-0123456789abcdef0", BOOT)));
        if let Some(meminfo) = meminfo {
            std::fs::write(host.proc.join("meminfo"), meminfo).expect("the host's meminfo");
        }
        let run = || {
            let mut direct = Vec::new();
            let handoffs = |_: usize| patient(Kept::default(), Kept::default());
            let line = words(&line(&config, "1", "none"));
            let status = on(
                (&host, &simulated),
                &trees.join("locks"),
                &line,
                &mut direct,
                &handoffs,
            );
            (
                status,
                String::from_utf8(direct).expect("the lines are text"),
            )
        };
        let ended = {
            let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
            std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
        };
        std::fs::remove_dir_all(trees).expect("the host's trees");
        ended
    };
    assert_eq!(
        own(None),
        (
            1,
            said(
                "the host's available memory does not read: No such file or directory (os error 2)"
            )
        ),
        "a process's own run that reads another host's meminfo, or none, goes on"
    );
    assert_eq!(
        own(Some("MemAvailable:    2359295 kB\n")),
        (1, short(2_415_918_080)),
        "a process's own run that reads no meminfo of its host goes on, and one that takes the kernel's \
         count for bytes names 2359295"
    );
    let over = format!(
        "the host reports 2415918080 bytes of memory, fewer than the 2415919104 bytes the budgets of its \
         owners admit: this start's {} 2415919104 bytes",
        config.display()
    );
    assert_eq!(
        own(Some(
            "MemTotal:        2359295 kB\nMemAvailable:    2359296 kB\n"
        )),
        (1, said(&over)),
        "a process's own run that enters no budgets in its host's table goes on"
    );
    let (host, trees) = identity_host(Some(("i-0123456789abcdef0", BOOT)));
    let meminfo = "MemTotal:        2359296 kB\nMemAvailable:    2359296 kB\n";
    std::fs::write(host.proc.join("meminfo"), meminfo).expect("the host's meminfo");
    let locks = trees.join("locks");
    let beside = || {
        let seating = Seating {
            permitted: &[0, 1],
            standing: 0,
            controller: None,
            arena: 0,
            checks: 0,
            bind: &|_| Ok(None),
        };
        let entered = OwnerBudgets::enter(&host, &locks, Path::new("/beside.conf"), 1, &seating);
        entered.map(drop).map_err(|refused| refused.to_string())
    };
    let run = || {
        let (mut direct, asked) = (Vec::<u8>::new(), Cell::new(None));
        let handoffs = |_: usize| {
            asked.set(Some(beside()));
            patient(Kept::default(), Kept::default())
        };
        let line = words(&line(&config, "1", "none"));
        let _status = on((&host, &simulated), &locks, &line, &mut direct, &handoffs);
        asked.take()
    };
    let during = {
        let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
        std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
    };
    let standing = format!(
        "the host reports 2415919104 bytes of memory, fewer than the 2415919105 bytes the budgets of its \
         owners admit: {} 2415919104 bytes, this start's /beside.conf 1 bytes",
        config.display()
    );
    assert_eq!(
        during,
        Some(Err(standing)),
        "a run that drops its entry behind the enter admits a start beside it while it runs"
    );
    assert_eq!(beside(), Ok(()), "the run's entry stands behind its return");
    std::fs::remove_dir_all(trees).expect("the host's trees");
    removed([files, state]);
}

/// Runs `config` on a host that reports `available` bytes of memory. With `Some(binding)`, `planned_run`
/// supplies `binding` to the planner; with `None`, it reads the mapping from `config.state`. Returns the
/// status, the lines of standard error and the count of memory readings.
fn planned_run(config: &Path, stub: Option<NvmeBinding>, available: u64) -> (u8, String, u32) {
    let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
    let run = || {
        let (host, mut direct) = (Host::system(), Vec::new());
        let (out, err) = (Kept::default(), Kept::default());
        let readings = Cell::new(0u32);
        let memory = || {
            readings.set(readings.get() + 1);
            Ok(available)
        };
        let read = |config: &Config| match &stub {
            Some(entry) => Ok(entry.clone()),
            None => mapped(&config.state),
        };
        let handoffs = |_: usize| patient(out.clone(), err.clone());
        let start = Start {
            host: &host,
            built: &simulated,
            identity: &|| Some(("i-0123456789abcdef0".to_owned(), BOOT.to_owned())),
            metadata: &Unread,
            cpus: &plan::recovery_cpus,
            mapped: &read,
            memory: &memory,
            entered: &|_, _, _, sample| seated(sample),
            posture: &|| UNCONTAINED,
            locks: Path::new(kestrike::bind::DEVICE_LOCKS),
            err: &mut direct,
            lines: &handoffs,
            rings: &|| Ok(()),
            gate: &|_| Ok(()),
        };
        let status = start.run(&words(&line(config, "1", "none")));
        let direct = unpaged(direct);
        (status, format!("{direct}{}", err.text()), readings.get())
    };
    std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
}

type Rings = dyn Fn() -> Result<(), String> + Sync;

type Gate = dyn Fn(&NvmeBinding) -> Result<(), String> + Sync;

fn several_run(
    config: &Path,
    drive: &NvmeBinding,
    cpus: (CpuSet, u32),
    locks: &Path,
) -> (u8, String) {
    several_run_over(config, drive, cpus, locks, (&|| Ok(()), &|_| Ok(())))
}

fn several_run_over(
    config: &Path,
    drive: &NvmeBinding,
    cpus: (CpuSet, u32),
    locks: &Path,
    (rings, gate): (&Rings, &Gate),
) -> (u8, String) {
    let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
    let run = || {
        let (host, mut direct) = (Host::system(), Vec::new());
        let (out, err) = (Kept::default(), Kept::default());
        let handoffs = |_: usize| patient(out.clone(), err.clone());
        let start = Start {
            host: &host,
            built: &simulated,
            identity: &|| Some(("i-0123456789abcdef0".to_owned(), BOOT.to_owned())),
            metadata: &Unread,
            cpus: &|| Ok(cpus),
            mapped: &|_| Ok(drive.clone()),
            memory: &|| Ok(NVME_BUDGETS),
            entered: &|_, _, _, sample| {
                let said = vec!["body checks: what the seat lacks".to_owned()];
                seated(sample).map(|seat| Seated { said, ..seat })
            },
            posture: &|| UNCONTAINED,
            locks,
            err: &mut direct,
            lines: &handoffs,
            rings,
            gate,
        };
        let status = start.run(&words(&line(config, "1", "none")));
        let direct = String::from_utf8(direct).expect("the lines are text");
        (status, format!("{direct}{}", err.text()))
    };
    std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
}

#[test]
fn a_file_of_several_owners_is_planned_costed_and_started_through_the_gate_the_lock_the_lift_and_the_table()
 {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-several");
    let drive = NvmeBinding {
        volume: "vol-0123456789abcd".into(),
        capacity: 5_625_000_000_000,
        ..mapping(DeviceKind::Nvme, 0xcd01)
    };
    let table = files.join("table");
    drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
    let two_cpus = (
        CpuSet::from_cpus(&[1]).expect("a CPU inside the set's width"),
        0,
    );
    let dirs = [state.as_path(), state.as_path()];
    let before = snapshot(dirs);
    let two = changed(&config, "two.conf", "port=4000\n", "port=4000\nowners=2\n");
    let (status, lines) = several_run(&two, &drive, two_cpus, &table);
    let cost = "kestrike-owner: run: 2 owners of the mapped nvme device 0000:00:1f.0 take 171966464 bytes of \
                arena on 82 hugepages of 2 MiB, 4832010240 bytes of budgets, 8198 blocks of delta region, 60 \
                units a capture pass and 10 processors\n";
    let short =
        "kestrike-owner: run: owner 0 of this start's 2 owners takes 5 processors of its share";
    let named = lines
        .strip_prefix(cost)
        .is_some_and(|rest| rest.starts_with(short));
    assert!(
        status == 1 && named && lines.lines().count() == 2,
        "a process of two owners on two permitted processors is refused by the host's table: {status}: {lines}"
    );
    assert!(
        lines.ends_with(
            "; the thread that holds the drive takes processor 0 for itself, so this start asks 11 permitted \
             processors\n"
        ),
        "the refusal names the processor of the drive's thread: {lines}"
    );
    let listed: Vec<_> = std::fs::read_dir(&table)
        .expect("the table's directory")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(listed, ["budgets.lock"], "the admission wrote no entry");
    let mark = state.join(MARK);
    std::fs::write(&mark, BOOT).expect("the mark that a killed process left");
    let ahead = files.join("table-ahead-of-the-lift");
    let (status, lines) = several_run(&two, &drive, two_cpus, &ahead);
    let lift = "kestrike-owner: run: cell-unstopped holds this boot's id: a process may have taken this state \
                directory's device in this boot, and no proof of a quiet controller lifts the mark: ";
    assert!(
        status == 10
            && lines
                .strip_prefix(cost)
                .is_some_and(|rest| rest.starts_with(lift)),
        "the lift answers ahead of the host's table, which this host's processors do not pass: {status}: {lines}"
    );
    assert!(!ahead.exists(), "the table is not asked");
    std::fs::remove_file(&mark).expect("the case's mark");
    let unasked = files.join("table-of-an-older-driver");
    let lacks = "the linked ENA driver lacks its mark: build the native install again\n";
    let older = || Err(lacks.to_owned());
    let open = |_: &NvmeBinding| Ok(());
    let (status, lines) = several_run_over(&two, &drive, two_cpus, &unasked, (&older, &open));
    let refused = "kestrike-owner: run: a process of several owners starts none: the linked ENA driver lacks \
                   its mark: build the native install again";
    assert!(
        status == 2 && lines.strip_prefix(cost).map(str::trim_end) == Some(refused),
        "over a driver that keeps no rings the run ends refused by the mark's line: {status}: {lines}"
    );
    assert!(
        !unasked.exists(),
        "the driver is asked ahead of the host's table, so no lock of it is taken"
    );
    let held = OwnerLock::acquire(&state).expect("another process holds the drive's lock");
    let gate = kestrike::host::several::gated;
    let closed = several_run_over(&two, &drive, two_cpus, &unasked, (&|| Ok(()), &gate));
    let refused = "kestrike-owner: run: this build's serving gate refuses a drive of kind nvme, so the run takes \
                   no lock and opens no device\n";
    assert_eq!(
        closed,
        (2, format!("{cost}{refused}")),
        "a closed gate answers ahead of the lock that stands"
    );
    let locked = several_run(&two, &drive, two_cpus, &unasked);
    let refused = "kestrike-owner: run: refused: the state directory's lock is held\n";
    assert_eq!(locked, (1, format!("{cost}{refused}")));
    assert!(!unasked.exists(), "the table is asked behind the lock");
    drop(held);
    let nine = changed(&config, "nine.conf", "port=4000\n", "port=4000\nowners=9\n");
    let refused = "kestrike-owner: run: the configuration is refused for owner 0 of the mapped nvme device \
                   0000:00:1f.0: the values of owners are refused: 9 owners pass the 8 that share one device \
                   of kind `nvme`\n";
    let ended = several_run(&nine, &drive, two_cpus, &table);
    assert_eq!(ended, (2, refused.to_owned()));
    assert_eq!(
        snapshot(dirs),
        before,
        "no run of several owners wrote the state directory"
    );
    let one = changed(&config, "one.conf", "port=4000\n", "port=4000\nowners=1\n");
    let stated = several_run(&one, &drive, two_cpus, &table);
    let unstated = several_run(&config, &drive, two_cpus, &table);
    assert_eq!(
        stated, unstated,
        "a file that states one owner runs as the file without the key runs"
    );
    assert!(
        !unstated.1.contains("owners"),
        "the road of one owner says nothing of owners: {}",
        unstated.1
    );
    let checks: Vec<&str> = (unstated.1.lines())
        .filter(|line| line.contains("body checks: "))
        .collect();
    assert_eq!(
        checks,
        ["kestrike-owner: run: body checks: what the seat lacks"],
        "a start writes what its seat lacks, and once"
    );
    removed([files, state]);
}

#[test]
fn a_start_of_two_owners_names_each_owner_whose_blocks_outrun_two_passes_over_its_region() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-several-rates");
    let drive = NvmeBinding {
        volume: "vol-0123456789abcd".into(),
        capacity: 5_625_000_000_000,
        ..mapping(DeviceKind::Nvme, 0xcd01)
    };
    let cpus = CpuSet::from_cpus(&[1]).expect("a CPU inside the set's width");
    let small = "volume_bytes=1073741824\nkeys_max=1024\nobject_bytes=253888\n";
    let engine = 32 * kestrike::host::config::ENGINE_BYTES;
    let rows = [
        (small.to_owned(), None),
        (
            format!(
                "volume_bytes=34359738368\nkeys_max=3000000\nobject_bytes=1000\nengine_bytes={engine}\n"
            ),
            Some((65_539, 2_299, 4_800)),
        ),
    ];
    for (sizes, rates) in rows {
        let two = changed(&config, "two.conf", "port=4000\n", "port=4000\nowners=2\n");
        let sized = changed(&two, "sized.conf", small, &sizes);
        let gate = kestrike::host::several::gated;
        let table = files.join("table");
        let (status, lines) =
            several_run_over(&sized, &drive, (cpus, 0), &table, (&|| Ok(()), &gate));
        let gated = "kestrike-owner: run: this build's serving gate refuses a drive of kind nvme, so the run takes \
                     no lock and opens no device\n";
        assert!(
            status == 2 && lines.ends_with(gated),
            "premise: the plan stands and the closed gate ends the start: {status}: {lines}"
        );
        let said: Vec<_> = (lines.lines())
            .filter(|line| line.contains("delta region holds"))
            .collect();
        let expected: Vec<_> = (rates.into_iter())
            .flat_map(|(blocks, carried, sealed)| {
                [0, 1].map(|owner| {
                    format!(
                        "kestrike-owner: run: owner {owner}: the volume's delta region holds {blocks} blocks, \
                         which two capture passes of 3000000 objects fill at {carried} blocks a second; its \
                         owner seals up to {sealed}, and a PUT past the lesser rate can wait until a pass \
                         ends; no longer region is laid out for this volume"
                    )
                })
            })
            .collect();
        assert_eq!(said, expected, "{sizes}");
        let held = OwnerLock::acquire(&state).expect("another process holds the drive's lock");
        let (status, lines) = several_run(&sized, &drive, (cpus, 0), &table);
        drop(held);
        let refused = "kestrike-owner: run: refused: the state directory's lock is held";
        let mut ahead = lines.lines().skip(1);
        assert!(
            status == 1
                && lines.starts_with("kestrike-owner: run: 2 owners of the mapped nvme device ")
                && expected
                    .iter()
                    .all(|line| ahead.next() == Some(line.as_str()))
                && (ahead.next(), ahead.next()) == (Some(refused), None),
            "the cost and each warning stand ahead of the first lock: {status}: {lines}"
        );
        std::fs::remove_file(two).expect("the case's own file");
        std::fs::remove_file(sized).expect("the case's own file");
    }
    removed([files, state]);
}

#[test]
fn a_start_plans_the_pairs_and_the_depth_of_the_kind_its_mappings_file_records() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-kind");
    let host = Host::system();
    let loaded = kestrike::host::lab::lab_provision(&config, &host);
    let (_, loaded) = loaded.expect("the lab configuration loads");
    let recovery = CpuSet::current().expect("the thread's affinity mask");
    let asked = |kind: DeviceKind, device: u16| {
        record(&state, Some(&mapping(kind, device)));
        let mut direct = Vec::new();
        let planned = {
            let mut start = Start {
                host: &host,
                built: &simulated,
                identity: &|| None,
                metadata: &Unread,
                cpus: &plan::recovery_cpus,
                mapped: &|config| mapped(&config.state),
                memory: &|| Ok(BUDGETS),
                entered: &|_, _, _, sample| seated(sample),
                posture: &|| UNCONTAINED,
                locks: Path::new(kestrike::bind::DEVICE_LOCKS),
                err: &mut direct,
                lines: &|_| Err(io::Error::other("no handoff")),
                rings: &|| Ok(()),
                gate: &|_| Ok(()),
            };
            start.plan(&loaded, recovery)
        };
        let (binding, planned) = planned.unwrap_or_else(|status| {
            let lines = String::from_utf8_lossy(&direct);
            panic!("{kind}: status {status}: {lines}")
        });
        assert_eq!(binding, mapping(kind, device));
        let asked = planned.spdk();
        (asked.queue_pairs, asked.queue_depth)
    };
    let ebs = asked(DeviceKind::Ebs, 0x8061);
    let nvme = asked(DeviceKind::Nvme, 0xcd01);
    let hdd = asked(DeviceKind::Hdd, 0x8061);
    assert_eq!(
        (ebs, hdd),
        ((1, 16), (1, 48)),
        "one queue pair each, a table of 16 commands for ebs and of 48 for hdd"
    );
    assert_eq!(
        nvme.0, 2,
        "a start that plans on no binding asks an nvme drive for the one queue pair of ebs"
    );
    assert!(
        nvme.1 > 16,
        "{nvme:?}: the table of an nvme drive holds more commands than the sixteen of ebs"
    );
    removed([files, state]);
}

#[test]
fn a_run_whose_mappings_record_no_binding_or_another_than_its_plan_s_ends_with_status_1_by_name() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-mapped");
    std::fs::remove_file(state.join("mappings")).expect("the case's own file");
    let (status, lines, readings) = planned_run(&config, None, BUDGETS);
    let unread = "kestrike-owner: run: the mappings: Io(";
    assert!(
        status == 1 && lines.starts_with(unread) && lines.ends_with(")\n"),
        "{status}: {lines}"
    );
    assert_eq!(lines.lines().count(), 1, "{lines}");
    assert_eq!(
        readings, 0,
        "a run that plans ahead of its mappings reads memory"
    );
    record(&state, None);
    let unbound = "kestrike-owner: run: the mappings record no volume\n";
    assert_eq!(
        planned_run(&config, None, BUDGETS),
        (1, unbound.to_owned(), 0)
    );
    record(&state, Some(&mapping(DeviceKind::Ebs, 0x8061)));
    let planned = mapping(DeviceKind::Nvme, 0xcd01);
    let (status, lines, _) = planned_run(&config, Some(planned), NVME_BUDGETS);
    let loaded = kestrike::host::lab::lab_provision(&config, &Host::system());
    let slots = loaded.expect("the lab configuration loads").1.keys_max + 64 + 68;
    let other = format!(
        "kestrike-owner: run: the engine budget holds the last bytes of a record for {slots} of the \
         storage's {slots} slots\n\
         kestrike-owner: run: places of the payload that take new records at once: 1, and 8 from a payload of \
         48 GiB\n\
         kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n\
                  kestrike-owner: run: the clock source this start loaded: fixture\n\
         kestrike-owner: run: the mappings record another device entry under the owner lock than the plan \
         was made on: 0000:00:1f.0 of kind ebs against 0000:00:1f.0 of kind nvme\n"
    );
    assert_eq!(
        (status, lines.as_str()),
        (1, other.as_str()),
        "a run that holds its plan to no binding goes on to the assignment's read"
    );
    removed([files, state]);
}

#[test]
fn a_run_refuses_a_mappings_record_that_other_users_can_write_at_its_plan_and_under_the_owner_lock()
{
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let _locks = locking();
    let mode = |path: &Path, bits| {
        let bits = std::fs::Permissions::from_mode(bits);
        std::fs::set_permissions(path, bits).expect("the entry's mode");
    };
    for (row, directory) in [("run-ruled-0755", 0o755), ("run-ruled-0700", 0o700)] {
        let (files, state, config) = keyed_host(row);
        drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
        let record = state.join("mappings");
        mode(&state, directory);
        mode(&record, 0o666);
        let owner = std::fs::metadata(&record).expect("the record").uid();
        let refused = format!(
            "kestrike-owner: run: the mappings: Io(Custom {{ kind: InvalidData, error: Unruled {{ \
             path: \"{}\", owner: {owner}, mode: 0666 }} }})\n",
            record.display()
        );
        let before = snapshot([&files, &state]);
        assert_eq!(
            planned_run(&config, None, BUDGETS),
            (1, refused.clone(), 0),
            "{row}: the plan's read"
        );
        let planned = mapping(DeviceKind::Ebs, 0x8061);
        let (status, lines, _) = planned_run(&config, Some(planned), BUDGETS);
        let locked = format!(
            "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n\
                     kestrike-owner: run: the clock source this start loaded: fixture\n{refused}"
        );
        assert_eq!(
            (status, lines),
            (1, format!("{PLACED}{locked}")),
            "{row}: the read under the owner lock, behind a plan made on a stub of the record's entry"
        );
        assert_eq!(snapshot([&files, &state]), before, "{row}");
        drop(OwnerLock::acquire(&state).expect("the lock is free behind a refused run"));
        mode(&record, 0o600);
        let (status, lines, _) = planned_run(&config, None, BUDGETS);
        assert!(
            status == 1 && placed_unstarted(&lines),
            "{row}: a record of mode 0600 passes both reads, to the assignment's read: {status}: {lines}"
        );
        removed([files, state]);
    }
}

/// MARK-BEFORE-MEMORY through a whole run. A mark of the running boot ends the run with status 10 and the
/// `quiet_boot` refusal line. The run preserves the mark and all other entries and leaves the owner lock available. So
/// does every mark where the host's boot does not read, and so does a mark of the running boot that stands at
/// a process's aside name alone, where a removal set it aside, in a line that names that entry. A mark of
/// another boot is removed, and the run goes
/// on to its next steps under the mark. A run whose boot does not read ends with status 1 ahead of them: on a
/// host its configuration lists as one that may run without an IOMMU, since it can lay no mark, and on an
/// unlisted one, since its mappings are held to no boot. So ends a run on a host whose boot is another than
/// the one the mappings name. Behind a start that ended ahead of its dataplane the listed run leaves no mark.
/// A run that reads no mark, one that reads the mark's name alone, and one that goes on, on an unlisted
/// host, over a boot id it could not read or over another boot's mappings each fail it: the line of the
/// assignment's read would stand where the start's does. So does one that starts a listed host with no boot
/// id: where it still holds the mappings to the boot, the line of the mappings held to no boot would stand
/// where the line of the mark that is not laid does. The line of the start's clock source shows where the
/// two clocks are built: no run that the mark at its current name ended says it, and every other run says
/// it first, the runs that the full admission of the marks refused, at an aside name or beside no boot id,
/// and the run that laid no mark among them.
#[test]
fn a_run_reads_the_mark_of_the_boot_under_the_owner_lock_ahead_of_the_bring_up() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-mark");
    drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
    let mark = state.join(MARK);
    let run = |config: &Path, boot| {
        let ran = ran_in(&line(config, "3", "stopped"), boot);
        (ran.status, ran.err)
    };
    let placed = |line: &str| format!("{PLACED}{line}");

    std::fs::write(&mark, BOOT).expect("a mark of the running boot");
    let before = snapshot([&files, &state]);
    let current = "kestrike-owner: run: cell-unstopped holds this boot's id: a process may have taken this \
                   state directory's device in this boot, and no proof of a quiet controller lifts the mark: \
                   the mapped device entry carries no mark of the instance its bind bound; reboot the host \
                   before the next start\n";
    assert_eq!(run(&config, Some(BOOT)), (10, placed(current)));
    let unread = "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n\
                  kestrike-owner: run: the clock source this start loaded: fixture\n\
                  kestrike-owner: run: cell-unstopped stands and the host's boot id cannot be read; reboot \
                  the host before the next start\n";
    assert_eq!(run(&config, None), (10, placed(unread)));
    assert_eq!(snapshot([&files, &state]), before);
    drop(OwnerLock::acquire(&state).expect("the lock is free behind a refused run"));

    let record = state.join("mappings");
    let written = std::fs::read_to_string(&record).expect("the record's text");
    let rest = written.strip_prefix("format=4\n");
    let rest = rest.expect("the writer's format line");
    private(&record, &format!("format=5\n{rest}nvme.mark=4711\n"));
    let (status, lines) = run(&config, Some(BOOT));
    let (unlifted, _) = current
        .split_once("the mapped device entry")
        .expect("the refusal's words");
    let reboot = "; reboot the host before the next start\n";
    assert!(
        status == 10 && lines.starts_with(&placed(unlifted)) && lines.ends_with(reboot),
        "{status}: {lines}"
    );
    assert!(
        !lines.contains("carries no mark"),
        "a record of format 5 hands its mark to the proof: {lines}"
    );
    private(&record, &format!("format=5\n{rest}"));
    let unmarked = "kestrike-owner: run: the mappings: Format(\"nvme.mark\")\n";
    assert_eq!(run(&config, Some(BOOT)), (1, unmarked.to_owned()));
    private(&record, &written);

    let aside = state.join("cell-unstopped.4242.aside");
    std::fs::rename(&mark, &aside).expect("the mark at a process's aside name alone");
    let before = snapshot([&files, &state]);
    let set_aside = "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n\
                     kestrike-owner: run: the clock source this start loaded: fixture\n\
                     kestrike-owner: run: cell-unstopped.4242.aside holds this boot's id: a process may have \
                     taken this state directory's device in this boot, and no stop of it was proven; reboot \
                     the host before the next start\n";
    assert_eq!(run(&config, Some(BOOT)), (10, placed(set_aside)));
    assert_eq!(snapshot([&files, &state]), before);
    drop(OwnerLock::acquire(&state).expect("the lock is free behind a refused run"));
    std::fs::remove_file(&aside).expect("the entry at the aside name");

    std::fs::write(&mark, EARLIER).expect("a mark of another boot");
    let (status, lines) = run(&config, Some(BOOT));
    assert!(status == 1 && placed_unstarted(&lines), "{status}: {lines}");
    assert!(!mark.exists(), "the stale mark is removed");

    let listed = changed(&config, "listed.conf", "no_iommu=0\n", "no_iommu=1\n");
    let unlaid = "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n\
                  kestrike-owner: run: the clock source this start loaded: fixture\n\
                  kestrike-owner: run: the host's boot id cannot be read, so no mark of the boot is laid, \
                  and this host may run without an IOMMU\n";
    assert_eq!(run(&listed, None), (1, placed(unlaid)));
    let unheld = "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n\
                  kestrike-owner: run: the clock source this start loaded: fixture\n\
                  kestrike-owner: run: the host's instance and boot cannot be read, so the mappings are \
                  held to no boot\n";
    assert_eq!(run(&config, None), (1, placed(unheld)));
    let other = "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n\
                  kestrike-owner: run: the clock source this start loaded: fixture\n\
                 kestrike-owner: run: the mappings are not this host's from this boot: Boot\n";
    assert_eq!(run(&config, Some(EARLIER)), (1, placed(other)));
    let (status, lines) = run(&listed, Some(BOOT));
    assert!(status == 1 && placed_unstarted(&lines), "{status}: {lines}");
    assert!(
        !mark.exists(),
        "a start that acquired nothing leaves no mark"
    );
    removed([files, state]);
}

#[test]
fn a_first_start_of_one_owner_makes_its_two_records_behind_the_admission_and_makes_no_lost_one_again()
 {
    let start = tokens(include_str!("start.rs"));
    let at = |run: &str| {
        let run = tokens(run);
        let found = start.windows(run.len()).position(|held| *held == run);
        found.unwrap_or_else(|| panic!("{run:?} stands in the start"))
    };
    let call = "if let Err(refused) = first_writes(lock, &mappings, first, (config, instance), lines) { \
                return short(refused); } let (lock, client, (shard, serving, _)) = match lab_client(";
    assert_eq!(stands(&start, call), 1);
    // The start makes its first records in the one step that stands behind the compare and the line.
    assert_eq!(
        stands(&start, "first_writes("),
        2,
        "its declaration and one call"
    );
    assert_eq!(
        stands(&start, "first_records(lock,"),
        1,
        "the step's own call"
    );
    let (admitted, permitted) = (
        "lock.admitted_binding(host, metadata)",
        "permits_format(assignment.fields().content)",
    );
    assert!(at(admitted) < at(permitted) && at(permitted) < at(call));

    let _locks = locking();
    let (files, state, _) = lab_host("run-records", None);
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    let mappings = lock.mappings().expect("the mappings");
    let volume = VolumeId::new("vol-0123456789abcdef0").expect("the volume's name");
    let layout = Layout {
        units: 64,
        slots: 3,
        slot_units: 3,
        entries: 64,
    };
    let made = || first_records(&lock, &mappings, (&volume, layout), 0);
    let store = state.join("soak-store");
    let records = || {
        let read = |name: &str| std::fs::read(store.join(name)).ok();
        [read("shard-1"), read("volume-vol-0123456789abcdef0")]
    };
    assert_eq!(made(), Ok(()));
    let first = records();
    assert!(first.iter().all(Option::is_some), "{first:?}");
    assert_eq!(
        (made(), records()),
        (Ok(()), first),
        "a later start writes none"
    );
    std::fs::remove_file(store.join("shard-1")).expect("the lost record");
    let lost = made().expect_err("a lost record");
    let named = "soak store: shard 1 is absent while the watermark holds its mark; ";
    assert!(lost.starts_with(named), "{lost}");
    assert_eq!(records()[0], None);
    drop(lock);
    removed([files, state]);
}

#[test]
fn a_first_start_of_one_owner_that_its_client_would_refuse_makes_no_store() {
    let _locks = locking();
    let (files, state, _) = lab_host("run-records-refused", None);
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    let own = lock.mappings().expect("the mappings");
    let (shared, drive) = (
        own.nvme.clone().expect("the volume"),
        mapping(DeviceKind::Nvme, 0xcd01),
    );
    let unnamed = NvmeBinding {
        nsid: 0,
        ..shared.clone()
    };
    let other = NvmeBinding {
        capacity: shared.capacity * 2,
        ..shared
    };
    for (row, nvme, refused) in [
        (
            "the serving gate",
            drive,
            "the mappings record kind nvme on reach Instance, ",
        ),
        (
            "the device's form",
            unnamed,
            "the mappings record namespace ID 0x0, ",
        ),
        (
            "the record's binding",
            other,
            "soak store: the mappings of the locked state directory ",
        ),
    ] {
        let volume = VolumeId::new(&nvme.volume).expect("the volume's name");
        let mappings = Mappings {
            nvme: Some(nvme),
            ..own.clone()
        };
        let layout = Layout {
            units: 64,
            slots: 3,
            slot_units: 3,
            entries: 64,
        };
        let ended = first_records(&lock, &mappings, (&volume, layout), 0);
        let ended = ended.expect_err(row);
        assert!(ended.starts_with(refused), "{row}: {ended}");
        assert!(!state.join("soak-store").exists(), "{row}: no store stands");
    }
    drop(lock);
    removed([files, state]);
}

#[test]
fn a_run_of_one_owner_leaves_the_files_of_an_earlier_start_whatever_the_mode_of_their_directory() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let _locks = locking();
    let (files, state, config) = keyed_host("run-files");
    drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
    let pool = files.join("pool");
    let numbers = std::fs::metadata(&state).expect("the state directory's numbers");
    let own = pool.join(format!(
        "kestrike-held-{:x}-{:x}",
        numbers.dev(),
        numbers.ino()
    ));
    let pooled = format!("hugepages={}\n", pool.display());
    let config = changed(&config, "pool.conf", "hugepages=/dev/hugepages\n", &pooled);
    let run = || {
        let ran = ran_in(&line(&config, "3", "stopped"), Some(BOOT));
        (ran.status, ran.err)
    };
    std::fs::create_dir(&pool).expect("the pool");
    let bare = run();
    assert_eq!(bare.0, 1, "{}", bare.1);
    let start = own.join("0");
    let private = |of| std::fs::Permissions::from_mode(of);
    for (made, of) in [(&own, 0o700), (&start, 0o1700)] {
        std::fs::create_dir(made).expect("a directory of the pool");
        std::fs::set_permissions(made, private(of)).expect("the directory's mode");
    }
    std::fs::write(start.join("arena"), [0; 4096]).expect("the ended start's file");
    let behind = bare
        .1
        .strip_prefix(PLACED)
        .expect("the plan's line is the first");
    let stand = format!(
        "{PLACED}kestrike-owner: run: 1 file of 4096 bytes in length stands in {} from an earlier start, and stay \
         while the pool stays mounted and the files are left\n{behind}",
        own.display()
    );
    for mode in [0o1700, 0o5700] {
        std::fs::set_permissions(&start, private(mode)).expect("the start's mode");
        let (status, lines) = run();
        assert_eq!((status, &lines), (bare.0, &stand), "{mode:o}");
        assert!(start.join("arena").exists(), "{mode:o}: {lines}");
    }
    removed([files, state]);
}

/// The process's own run reads its host's boot by the reader the binder stamps its record by. The case's
/// host holds a well-formed boot id in a file that is no kernel's text, which the plain reader reads and the
/// binder's does not, and its state directory holds a mark of another boot than that id. The run ends with
/// status 10 and the line of a mark beside a boot id that does not read, and every entry stands as it stood,
/// the mark among them. A run that reads its boot by the plain reader takes the mark for another boot's,
/// removes it and goes on: it fails the case.
#[test]
fn the_process_s_own_run_reads_its_boot_by_the_binder_s_reader_and_removes_no_mark_it_cannot_judge()
{
    let _locks = locking();
    let (files, state, config) = keyed_host("run-reader");
    drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
    std::fs::write(state.join(MARK), EARLIER)
        .expect("a mark of another boot than the host's file names");
    let before = snapshot([&files, &state]);
    let (host, trees) = identity_host(Some(("i-0123456789abcdef0", BOOT)));
    std::fs::write(host.proc.join("meminfo"), HELD_MEMINFO)
        .expect("a meminfo that reports the plan's budgets exactly");
    let run = || {
        let mut direct = Vec::new();
        let (out, err) = (Kept::default(), Kept::default());
        let held = Cell::new(false);
        let handoffs = |_: usize| {
            let entry = std::fs::File::options()
                .write(true)
                .open(trees.join("locks/budgets.0"));
            let probed = entry.map(|entry| entry.try_lock());
            held.set(matches!(probed, Ok(Err(std::fs::TryLockError::WouldBlock))));
            patient(out.clone(), err.clone())
        };
        let line = words(&line(&config, "1", "none"));
        let status = on(
            (&host, &simulated),
            &trees.join("locks"),
            &line,
            &mut direct,
            &handoffs,
        );
        let direct = unpaged(direct);
        (status, direct, err.text(), held.get())
    };
    let ended = {
        let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
        std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
    };
    let unread = "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long\n\
                  kestrike-owner: run: the clock source this start loaded: fixture\n\
                  kestrike-owner: run: cell-unstopped stands and the host's boot id cannot be read; reboot \
                  the host before the next start\n";
    let (status, direct, lines, held) = ended;
    let (seat, rest) = direct.split_once('\n').expect("the line of the run's seat");
    assert!(
        seat.starts_with("kestrike-owner: run: the owner takes processor "),
        "{seat}"
    );
    assert_eq!(
        (status, format!("{rest}{lines}")),
        (10, format!("{PLACED}{unread}"))
    );
    assert!(
        held,
        "a run that drops its entry behind `enter` leaves it with no lock at its handoffs"
    );
    assert_eq!(snapshot([&files, &state]), before);
    std::fs::remove_dir_all(trees).expect("the host's trees");
    removed([files, state]);
}

/// MARK-BEFORE-MEMORY around the bring-up, which each row gives as a closure that reads the mark at its call.
/// On an unlisted host no mark stands at the bring-up or behind it. On a listed host the mark holds the
/// running boot's id at the bring-up; it is gone behind a release, and it stands behind a kept custody. The
/// boot's next start is then refused as marked with the bring-up not called, on a listed host and on an
/// unlisted one, and the next boot's start removes the mark and reaches its bring-up. A listed start whose
/// boot does not read ends ahead of the bring-up, and so does one whose lay refuses, as for a boot id that is
/// no boot's id: the bring-up is not called and nothing stands at the mark's name. A lift that refuses, as
/// where the bring-up left another file at the mark's name, comes back beside the release, and that entry
/// stays. A rule that lays the mark behind the bring-up, that lifts it behind a kept custody, that calls the
/// bring-up of a marked boot or behind a refused lay, or that drops a lift's refusal fails it.
#[test]
fn the_mark_stands_from_ahead_of_a_listed_bring_up_until_a_release_and_refuses_the_boot_s_next_start()
 {
    let _locks = locking();
    let (files, state, _) = lab_host("run-guarded", None);
    let mut lock = OwnerLock::acquire(&state).expect("the case's owner lock");
    let mark = state.join(MARK);
    let read = || std::fs::read_to_string(&mark).ok();
    // What the bring-up read at the mark's name where it was called, and what stands there behind the rule.
    let mut ruled = |boot: Option<&str>, listed: bool, kept: bool| {
        let mut at_bring_up = None;
        let up = |_: &mut OwnerLock| {
            at_bring_up = Some(read());
            match kept {
                true => Custody::Kept("a device in reach".to_owned()),
                false => Custody::Released(7),
            }
        };
        let ended = match guarded(&mut lock, boot, listed, up) {
            Ok((Custody::Released(seven), None)) => format!("released {seven}"),
            Ok((Custody::Kept(why), None)) => format!("kept: {why}"),
            Ok((Custody::Left(seven), None)) => format!("left {seven}"),
            Ok((_, Some(unlifted))) => format!("unlifted: {unlifted}"),
            Err((end, line)) => format!("{end:?}: {line}"),
        };
        (ended, at_bring_up, read())
    };
    let (released, kept) = (
        "released 7".to_owned(),
        "kept: a device in reach".to_owned(),
    );
    let marked = Some(BOOT.to_owned());

    assert_eq!(
        ruled(Some(BOOT), false, false),
        (released.clone(), Some(None), None)
    );
    assert_eq!(
        ruled(Some(BOOT), false, true),
        (kept.clone(), Some(None), None)
    );
    assert_eq!(
        ruled(Some(BOOT), true, false),
        (released.clone(), Some(marked.clone()), None)
    );
    let unread = "Failed: the host's boot id cannot be read, so no mark of the boot is laid, and this host \
                  may run without an IOMMU";
    assert_eq!(ruled(None, true, false), (unread.to_owned(), None, None));
    assert_eq!(
        ruled(Some(BOOT), true, true),
        (kept, Some(marked.clone()), marked.clone())
    );
    let current = "Marked: cell-unstopped holds this boot's id: a process may have taken this state \
                   directory's device in this boot, and no stop of it was proven; reboot the host before \
                   the next start";
    for listed in [true, false] {
        let refused = (current.to_owned(), None, marked.clone());
        assert_eq!(ruled(Some(BOOT), listed, false), refused, "listed {listed}");
    }
    assert_eq!(
        ruled(Some(EARLIER), true, false),
        (released, Some(Some(EARLIER.to_owned())), None),
        "the next boot"
    );
    let unlaid = "Failed: cell-unstopped is not laid: the host's boot id is malformed";
    assert_eq!(
        ruled(Some("no boot's id"), true, false),
        (unlaid.to_owned(), None, None)
    );
    let leaves = |_: &mut OwnerLock| Custody::Left(7);
    let ended = guarded(&mut lock, Some(BOOT), true, leaves);
    assert!(matches!(ended, Ok((Custody::Left(7), None))));
    assert_eq!(read(), marked, "a start that left its files keeps the mark");
    std::fs::remove_file(&mark).expect("the kept mark's entry");
    let displacing = |_: &mut OwnerLock| {
        std::fs::remove_file(&mark).expect("the laid mark's entry");
        std::fs::write(&mark, EARLIER).expect("another file at the mark's name");
        Custody::Released(7)
    };
    let unlifted = match guarded(&mut lock, Some(BOOT), true, displacing) {
        Ok((Custody::Released(7), Some(unlifted))) => unlifted.to_string(),
        _ => "the rule gave no release with a lift's refusal beside it".to_owned(),
    };
    let displaced = "cell-unstopped: its name links another file than the one this process laid or read, \
                     which stays as it stands";
    assert_eq!(
        (unlifted.as_str(), read()),
        (displaced, Some(EARLIER.to_owned()))
    );
    drop(lock);
    removed([files, state]);
}

/// A pin of device memory that refused with no device probed, in the owner's custody, under the rule of
/// the boot's mark on a listed host. The environment refused a posture it could not read, ahead of its
/// latch and of its native initialization, or the start's own pin refused at the ring, ahead of the
/// environment's stage: each release gave the arena back and stopped no function, since none was probed.
/// The custody is released with the end of a refused start, which a restart may follow, its line names the
/// refusal, and the mark that stood at the bring-up is lifted. The same boot's next start then reaches its
/// bring-up, as on a host whose settings were put right.
///
/// The control is the pin's one refusal behind the probe, a page's hold refused while the libraries
/// started. With no stop in its release the process is kept and the mark stands, so the boot's next start
/// is refused as marked. With the stop of the allowed functions proven ahead of the environment's finish
/// it is released.
///
/// The case rejects a rule that knows a refused configuration alone as ahead of the probe: it keeps the
/// process and the mark for each of the first two refusals, and the host starts no owner until it boots.
#[test]
fn a_pin_refused_with_no_device_probed_is_released_and_the_same_boot_starts_again() {
    use ReleaseStage::{ArenaRelease, EnvironmentFinish, PortStop};
    let _locks = locking();
    let (files, state, _) = lab_host("run-pin-refused", None);
    let mut lock = OwnerLock::acquire(&state).expect("the case's owner lock");
    let mark = state.join(MARK);
    let read = || std::fs::read_to_string(&mark).ok();
    let at = |step, code| PinError { step, code };
    // The custody of a start that ended refused with `refused` behind a release that ran `stages`, what
    // stood at the mark's name at the bring-up, and what stands there behind the rule.
    let mut ruled = |refused: StartError<String>, stages: &[ReleaseStage]| {
        let mut at_bring_up = None;
        let up = |_: &mut OwnerLock| {
            at_bring_up = Some(read());
            left(true, || Ended {
                body: Err(refused),
                release: Ok(ReleaseReport {
                    stages: stages.to_vec(),
                }),
            })
        };
        let ended = match guarded(&mut lock, Some(BOOT), true, up) {
            Ok((Custody::Released(((end, line), false)), None)) => format!("{end:?}: {line}"),
            Ok((Custody::Left(((end, line), _)), None)) => format!("left {end:?}: {line}"),
            Ok(_) => "a held release or a lift that refused".to_owned(),
            Err((end, line)) => format!("{end:?}: {line}"),
        };
        (ended, at_bring_up, read())
    };
    let marked = Some(BOOT.to_owned());
    let unread = StartError::Environment(EnvError::Pin(at(PinStep::Posture, 0)));
    let ringless = StartError::Pin(at(PinStep::Ring, libc::EPERM));
    let short = StartError::Environment(EnvError::Unprobed {
        code: -libc::EACCES,
        words: "EAL: No free 2048 kB hugepages reported on node 0".to_owned(),
    });
    for (refused, cause) in [
        (unread, "enable_unsafe_noiommu_mode is absent or reads"),
        (ringless, "kernel.io_uring_disabled"),
        (short, "No free 2048 kB hugepages reported"),
    ] {
        let (ended, at_bring_up, behind) = ruled(refused, &[ArenaRelease]);
        assert!(
            ended.starts_with("Failed: the dataplane did not start: ") && ended.contains(cause),
            "{ended}"
        );
        assert_eq!(
            (at_bring_up, behind),
            (Some(marked.clone()), None),
            "{cause}"
        );
    }
    let page = || StartError::Environment(EnvError::Pin(at(PinStep::Page, libc::ENOMEM)));
    let stopped = [PortStop, EnvironmentFinish, ArenaRelease];
    let (ended, at_bring_up, behind) = ruled(page(), &stopped);
    assert!(ended.starts_with("Failed: "), "{ended}");
    assert_eq!((at_bring_up, behind), (Some(marked.clone()), None));
    let (ended, at_bring_up, behind) = ruled(page(), &[ArenaRelease]);
    assert!(
        ended.starts_with("left Failed: ") && ended.ends_with(LEFT_WORDS),
        "{ended}"
    );
    assert_eq!(
        (at_bring_up, behind),
        (Some(marked.clone()), marked.clone())
    );
    let (ended, at_bring_up, behind) = ruled(page(), &stopped);
    assert!(ended.starts_with("Marked: "), "{ended}");
    assert_eq!((at_bring_up, behind), (None, marked));
    drop(lock);
    removed([files, state]);
}

/// KEPT-IN-REACH, by the stage a start was refused at and by what its release shows. A start refused at its
/// claim, as a second start, for an unreadable core or for its arena's configuration reached no device, and
/// neither did one whose environment refused its own configuration, which starts nothing. A start refused
/// at the environment's stage behind that left one in reach, though its release ran to its end: that
/// release stops no function. Behind the environment's probe, at the registration, at its caller's attach
/// or at the port's attach, a start with no port attached is released as the bring-up releases a start that
/// claimed no function, with its own stop of the functions the environment was allowed in the port's stop
/// stage, and two rows hold the releases it returns for a refused attach of the port: one that ran through
/// that stop, with each function proven stopped, left none in reach, and one held at that stop as unproven
/// left one. Five rows hold releases of those three refusals that stopped no function, whole and held; the
/// bring-up returns them to no start that claims nothing, and each left one in reach. A start whose
/// release ran through the port's stop left none, whether its body ran or a stage behind the port's attach
/// refused. A held release leaves a device in reach where it is held at the caller's stop, at the port's
/// stop or at the registration's undo, and where its undo ran with no port's stop ahead of it; it leaves
/// none where it is held behind the undo with the port's stop in it, at the port's close as at the caller's
/// detach. A start refused at its registration, or at an environment that a refused page hold left live,
/// registered nothing, so its release has no undo: held behind its stop of the allowed functions, at the
/// environment's finish by a teardown watchdog that did not arm or at the arena's release by a refused
/// unmap, it leaves none in reach, and held at that stop, or behind no such stop, it leaves one. A refused
/// attach of the caller's stage stands behind a registration, so its release held at the undo for a lease
/// that attach kept leaves one in reach behind the same stop. A rule that moves the boundary off the
/// environment's stage, that keeps the process behind an
/// environment that started nothing, that reads a release that ran to its end as proof, that reads the undo
/// alone as proof, that asks a held release for the port's close in the undo's place, that reads a held
/// release as none, that keeps a start refused behind the probe whatever its release stopped, that
/// reads a hold at the port's stop as none where no port attached, that asks the undo of a held release
/// whose start registered nothing, that reads every held release of such a start as proof, or that reads
/// the port's stop alone as proof behind a registration fails it.
#[test]
fn a_start_leaves_a_device_in_reach_unless_it_ended_ahead_of_the_environment_or_its_stops_are_proven()
 {
    use ReleaseStage::{
        ArenaRelease, CallerDetach, CallerStop, EnvironmentFinish, HeaderPool, PayloadPool,
        PortBack, PortClose, PortStop, ReceivePool, Undo, ViewDrop,
    };
    type Start = Ended<(), String>;
    let whole = |stages: &[ReleaseStage]| {
        Ok(ReleaseReport {
            stages: stages.to_vec(),
        })
    };
    let held = |stage, cause, ran: &[ReleaseStage]| {
        Err(Held {
            stage,
            cause,
            ran: ran.to_vec(),
        })
    };
    let refused = |refused: StartError<String>, release| Start {
        body: Err(refused),
        release,
    };
    let ran = |release| Start {
        body: Ok(()),
        release,
    };
    let words = || "refused".to_owned();
    // The release of a body that ran, in the order the one release path runs its stages, for a start with a
    // controller and a port.
    let down = [
        PortBack,
        CallerStop,
        PortStop,
        ReceivePool,
        HeaderPool,
        PayloadPool,
        Undo,
        PortClose,
        CallerDetach,
        EnvironmentFinish,
        ViewDrop,
        ArenaRelease,
    ];
    // Behind a stage that refused between the port's attach and its view: no body, no view and no pool.
    let unstarted = [
        CallerStop,
        PortStop,
        Undo,
        PortClose,
        CallerDetach,
        EnvironmentFinish,
        ArenaRelease,
    ];
    // Behind a refused attach of the port, with no function stopped: the controller's stop and detach around
    // the undo. The bring-up returns it to no start that claims nothing.
    let portless = [
        CallerStop,
        Undo,
        CallerDetach,
        EnvironmentFinish,
        ArenaRelease,
    ];
    // Behind a refused attach of the port, as the bring-up releases a start that claimed no function: its
    // stop of the functions the environment was allowed stands in the port's stop stage, behind the
    // controller's stop.
    let cleared = [
        CallerStop,
        PortStop,
        Undo,
        CallerDetach,
        EnvironmentFinish,
        ArenaRelease,
    ];
    let mode = RegistrationError {
        step: RegistrationStep::Mode,
        code: None,
        page: None,
        retained: false,
    };
    let unpooled = StartError::Config(BufferConfigError::NoPools);
    let unready = || {
        StartError::Environment(EnvError::Pin(PinError {
            step: PinStep::Page,
            code: libc::ENOMEM,
        }))
    };
    let unarmed = || Cause::Watchdog(io::ErrorKind::Other);
    let mapped = Cause::Mapping(RetainedMapping {
        region: Region::Buffers,
        base: 1 << 30,
        len: 1 << 21,
        code: OsCode(libc::EINVAL),
    });
    let rows: [(&str, Start, bool); 27] = [
        (
            "the claim",
            refused(StartError::CallerClaim(words()), whole(&[])),
            false,
        ),
        (
            "a second start",
            refused(StartError::Second, whole(&[])),
            false,
        ),
        ("the core", refused(StartError::Core, whole(&[])), false),
        (
            "the arena's configuration",
            refused(unpooled, whole(&[])),
            false,
        ),
        (
            "the environment's configuration",
            refused(
                StartError::Environment(EnvError::Config),
                whole(&[ArenaRelease]),
            ),
            false,
        ),
        (
            "the environment's native log",
            refused(
                StartError::Environment(EnvError::Capture),
                whole(&[ArenaRelease]),
            ),
            false,
        ),
        (
            "the environment's pre-init hook",
            refused(
                StartError::Environment(EnvError::PreInit(12)),
                whole(&[ArenaRelease]),
            ),
            false,
        ),
        (
            "the environment",
            refused(
                StartError::Environment(EnvError::Init(-1)),
                whole(&[ArenaRelease]),
            ),
            true,
        ),
        (
            "the registration",
            refused(
                StartError::Registration(mode),
                whole(&[EnvironmentFinish, ArenaRelease]),
            ),
            true,
        ),
        (
            "the caller's attach",
            refused(
                StartError::CallerAttach(words()),
                whole(&[Undo, EnvironmentFinish, ArenaRelease]),
            ),
            true,
        ),
        (
            "the caller's attach with its lease kept",
            refused(
                StartError::CallerAttach(words()),
                held(Undo, Cause::CallerUnstopped(1), &[]),
            ),
            true,
        ),
        (
            "the port's attach",
            refused(
                StartError::PortAttach(DataplaneError::NoEni),
                whole(&portless),
            ),
            true,
        ),
        (
            "the port's attach, held at the caller's detach",
            refused(
                StartError::PortAttach(DataplaneError::NoEni),
                held(CallerDetach, Cause::Caller(words()), &portless[..2]),
            ),
            true,
        ),
        (
            "the port's attach, the allowed functions proven stopped",
            refused(
                StartError::PortAttach(DataplaneError::NoEni),
                whole(&cleared),
            ),
            false,
        ),
        (
            "the port's attach, held at the stop of the allowed functions",
            refused(
                StartError::PortAttach(DataplaneError::NoEni),
                held(PortStop, Cause::Unproven, &cleared[..1]),
            ),
            true,
        ),
        (
            "the registration, held at the environment's finish behind the allowed functions' stop",
            refused(
                StartError::Registration(mode),
                held(EnvironmentFinish, unarmed(), &[PortStop]),
            ),
            false,
        ),
        (
            "an unready environment, held at the arena's release behind the allowed functions' stop",
            refused(
                unready(),
                held(ArenaRelease, mapped, &[PortStop, EnvironmentFinish]),
            ),
            false,
        ),
        (
            "an unready environment, held at the stop of the allowed functions",
            refused(unready(), held(PortStop, Cause::Unproven, &[])),
            true,
        ),
        (
            "the registration, held at the environment's finish with no stop ahead of it",
            refused(
                StartError::Registration(mode),
                held(EnvironmentFinish, unarmed(), &[]),
            ),
            true,
        ),
        (
            "the caller's attach with its lease kept, behind the allowed functions' stop",
            refused(
                StartError::CallerAttach(words()),
                held(Undo, Cause::CallerUnstopped(1), &[PortStop]),
            ),
            true,
        ),
        (
            "the check",
            refused(StartError::CallerCheck(words()), whole(&unstarted)),
            false,
        ),
        ("a body that ran", ran(whole(&down)), false),
        (
            "held at the caller's stop",
            ran(held(CallerStop, Cause::Caller(words()), &down[..1])),
            true,
        ),
        (
            "held at the port's stop",
            ran(held(PortStop, Cause::Unproven, &down[..2])),
            true,
        ),
        (
            "held at the undo",
            ran(held(
                Undo,
                Cause::Watchdog(io::ErrorKind::Other),
                &down[..6],
            )),
            true,
        ),
        (
            "held at the port's close",
            ran(held(PortClose, Cause::Port(PortError::State), &down[..7])),
            false,
        ),
        (
            "held at the caller's detach",
            ran(held(CallerDetach, Cause::Caller(words()), &down[..8])),
            false,
        ),
    ];
    for (what, start, reach) in rows {
        assert_eq!(in_reach(&start), reach, "{what}");
    }
}

/// KEPT-IN-REACH from the bring-up's end to the custody a run acts on. A bring-up that unwinds is stopped at
/// the start and kept, with no line of an end. One end holds a release that stopped no function, as the
/// bring-up returned for a refused attach until its release stopped the allowed functions itself, and it
/// stands here for each release with no proven stop: a start refused at its caller's attach, behind the
/// environment's probe, whose release stopped no port is kept, and its cause holds the refusal. A start
/// refused at its claim is released as a start that ended short, with the refusal as the run's line, and a
/// body that ran, here an incarnation a stop ended, with a release that ran to its end, is released with
/// that incarnation's end and line. Its release is the one the composition's stop leaves, which hands the
/// release a stopped port and so runs no hand-back of the transport; a standby's run, which returns its
/// transport with no stop, is released behind the release that hands it back. The stopped body behind a
/// release that is held at the caller's detach, with both stops proven and the registration undone, is
/// released with the held stage in its line, and the reading says that the owner lock stays with the
/// process. A reading that releases every end, one that releases an unwind, one that lets the unwind pass,
/// which ends the case's thread, and one that reads a held release as whole each fail it.
#[test]
fn the_bring_up_s_end_or_its_unwind_is_read_into_a_kept_or_a_released_custody() {
    use ReleaseStage::{
        ArenaRelease, CallerDetach, CallerStop, EnvironmentFinish, HeaderPool, PayloadPool,
        PortBack, PortClose, PortStop, ReceivePool, Undo, ViewDrop,
    };
    // The custody of a bring-up that returns `ended`, or that unwinds where there is none.
    let read = |ended: Option<Ended<Outcome, String>>| {
        let unwinds = || std::panic::resume_unwind(Box::new("a stage's panic"));
        match left(false, || ended.unwrap_or_else(unwinds)) {
            Custody::Kept(why) => format!("kept: {why}"),
            Custody::Left(((end, line), held)) => format!("left {end:?}, held {held}: {line}"),
            Custody::Released(((end, line), false)) => format!("released {end:?}: {line}"),
            Custody::Released(((end, line), true)) => {
                format!("released {end:?}, the lock kept: {line}")
            }
        }
    };
    let whole = |stages: &[ReleaseStage]| {
        Ok(ReleaseReport {
            stages: stages.to_vec(),
        })
    };
    let stopped = || Outcome::Ended {
        exit: Exit::Stopped,
        left: None,
        cycle: Cycle::Whole,
        install: None,
        late: None,
    };
    assert_eq!(
        read(None),
        "kept: the dataplane's start, the incarnation behind it or its release unwound, and no whole release \
         is proven; a device may be left in reach of memory"
    );
    let attach = Ended {
        body: Err(StartError::CallerAttach("no controller".to_owned())),
        release: whole(&[Undo, EnvironmentFinish, ArenaRelease]),
    };
    assert_eq!(
        read(Some(attach)),
        "kept: the dataplane did not start: CallerAttach(\"no controller\"); a device is left in reach of \
         memory"
    );
    let unported = Ended {
        body: Err(StartError::PortAttach(DataplaneError::Port(
            PortError::Identity,
        ))),
        release: Err(Held {
            stage: PortStop,
            cause: Cause::Unported,
            ran: vec![CallerStop],
        }),
    };
    assert_eq!(
        read(Some(unported)),
        "kept: the dataplane did not start: PortAttach(Port(Identity)); its release is held at PortStop \
         behind [CallerStop]: Unported; a device is left in reach of memory"
    );
    let claim = Ended {
        body: Err(StartError::CallerClaim("no mark".to_owned())),
        release: whole(&[]),
    };
    assert_eq!(
        read(Some(claim)),
        "released Failed: the dataplane did not start: CallerClaim(\"no mark\")"
    );
    let area = OpenRoad::ContiguousMemory { bytes: 128 << 20 };
    let roads = OpenRoads(area, Some(OpenRoad::SoftOffline));
    let words = "no IOMMU pins a huge page here, and the kernel may move one that a device addresses: \
                 CmaTotal: 131072 kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the \
                 host; and vm.enable_soft_offline = 1: set vm.enable_soft_offline=0";
    let movable = Ended {
        body: Err(StartError::Dma(DmaObserved {
            guest_iommu: Some(false),
            vfio_no_iommu: Some(true),
            movable: Some(roads),
        })),
        release: whole(&[]),
    };
    assert_eq!(
        read(Some(movable)),
        format!(
            "released Failed: the dataplane did not start: Dma(DmaObserved {{ guest_iommu: Some(false), \
             vfio_no_iommu: Some(true), movable: Some({words}) }})"
        )
    );
    let down = [
        PortBack,
        CallerStop,
        PortStop,
        ReceivePool,
        HeaderPool,
        PayloadPool,
        Undo,
        PortClose,
        CallerDetach,
        EnvironmentFinish,
        ViewDrop,
        ArenaRelease,
    ];
    // The composition's stop returns the stopped port, so the release behind it holds no hand-back.
    let came_up = Ended {
        body: Ok(stopped()),
        release: whole(&down[1..]),
    };
    let ended = "ended stopped: Stopped";
    assert_eq!(read(Some(came_up)), format!("released Stopped: {ended}"));
    let waited = Ended {
        body: Ok(Outcome::Standby),
        release: whole(&down),
    };
    let standby = "the records name this host standby; this build runs no standby's wait, and no recovery \
                   ran";
    assert_eq!(read(Some(waited)), format!("released Waits: {standby}"));
    let attached = Ended {
        body: Ok(stopped()),
        release: Err(Held {
            stage: CallerDetach,
            cause: Cause::Caller("it stayed attached".to_owned()),
            ran: down[1..8].to_vec(),
        }),
    };
    let held = "; its release is held at CallerDetach behind [CallerStop, PortStop, ReceivePool, \
                HeaderPool, PayloadPool, Undo, PortClose]: Caller(\"it stayed attached\")";
    assert_eq!(
        read(Some(attached)),
        format!("released Stopped, the lock kept: {ended}{held}")
    );
}

/// ORDER, the assignment's content. A bring-up formats a medium that reads unformatted whatever the
/// assignment says, so a start takes an assignment that permits a format alone. The lab cases' stored
/// assignment, which the kernel crate's sample signs with the expected content of incarnation 9, is refused
/// with that incarnation in its words, and a content that permits a format is taken. A start that reads no
/// content, and so lets a bring-up format a volume whose issuer expects content on it, fails the case.
#[test]
fn a_start_takes_an_assignment_that_permits_a_format_and_refuses_one_that_expects_content() {
    let stored = verified().fields().content;
    assert_eq!(stored, Content::Incarnation(9), "the stored assignment");
    let refused = "it expects the content of incarnation 9 and gives no permission to format; this build \
                   brings a volume up to no expected content";
    assert_eq!(permits_format(stored), Err(refused.to_owned()));
    assert_eq!(permits_format(Content::Format), Ok(()));
}

/// The lab configuration caps each object at 253,888 bytes so it fits in one extent: 62 × 4,096 payload bytes
/// minus 64 bytes for metadata.
#[test]
fn the_lab_configuration_s_largest_object_rests_in_one_extent() {
    let (files, state, config) = lab_host("run-extent", None);
    let loaded = Config::load(&config).expect("the lab configuration loads");
    assert_eq!((loaded.keys_max, loaded.object_bytes), (1_024, 253_888));
    let recovery = CpuSet::from_cpus(&[1, 2]).expect("two CPUs inside the set's width");
    let entries = |config: &Config| {
        let plan = Plan::of(config, recovery, None).map_err(|refused| refused.to_string());
        plan.map(|plan| plan.layout().entries)
    };
    assert_eq!(entries(&loaded), Ok(1_156));
    let wider = Config {
        object_bytes: 253_889,
        ..loaded
    };
    let refused = "the values of object_bytes are refused: the largest object of 253889 bytes passes its limit of \
                   253888 bytes: an owner caches objects of one extent, whose payload of 253952 bytes holds an \
                   object with the 64 bytes of its metadata; set object_bytes to the limit, and over a volume \
                   that a larger value laid out set keys_max to the count the start then names for the volume's record";
    assert_eq!(entries(&wider), Err(refused.to_owned()));
    removed([files, state]);
}

fn target() -> Target {
    Target {
        generation: ShardGeneration::new(3).expect("a generation"),
        owner: kestrike::failover::records::Host::new(11).expect("a host"),
        attempts: 1,
    }
}

/// Each exit ends the run by its label, and each of the three exits that park by its park's end: a stop, a
/// rerun, or, where no park ran, the rerun of a process that lost its store client.
#[test]
fn an_exit_ends_the_run_by_its_label_and_a_park_by_its_own_end() {
    let rerun = Exit::Rerun(Rerun::Records);
    let ended = [
        (Exit::Stopped, End::Stopped),
        (rerun.clone(), End::Rerun),
        (Exit::Rerun(Rerun::Planned), End::Planned),
        (Exit::Held { recovery: target() }, End::Held),
        (Exit::Deposed, End::Deposed),
        (Exit::Fault("fault".to_owned()), End::Fault),
    ];
    for (exit, end) in ended {
        assert!(!exit.parks());
        assert_eq!(End::of(&exit, None), end, "{exit:?}");
    }
    let refused = Exit::Refused(Refusal::Restart(Check::Unheld));
    for parked in [Exit::Retired, Exit::Retire(target()), refused] {
        assert!(parked.parks());
        assert_eq!(End::of(&parked, Some(&Exit::Stopped)), End::Stopped);
        let changed = Exit::Rerun(Rerun::RoleChanged);
        for left in [&changed, &rerun, &Exit::Rerun(Rerun::Unwound)] {
            assert_eq!(End::of(&parked, Some(left)), End::Rerun, "{left:?}");
        }
        assert_eq!(End::of(&parked, None), End::Rerun, "{parked:?}");
    }
}

/// The end of an incarnation and its last line. An exit ends the run by its label, with the park's end and
/// the connect's refused install in the line where one stands. The end of a store cycle takes the status of
/// the cycle, 9, for a request that ended unknown and for one that failed as unavailable, whether a serving
/// turn read it and ended the tenure on the fault it gives or the client's tally named it behind a stop; the
/// same exits with no cycle's end keep their own statuses, 6 and 0. A cycle whose end is not proven takes
/// status 9 as well, with words of its own, whatever the exit. A host the records name standby, and a
/// host in no role, end with the waiting role's status, 7, and the standby's line says that this build runs
/// no standby's wait. An end that gives a cycle's end the status of its exit, so that its starter starts
/// again with no reset, fails it; so does one that ends a standby's wait with the status of a stop.
#[test]
fn an_incarnation_ends_by_its_exit_by_a_store_cycle_s_end_or_as_a_waiting_role() {
    let ended = |exit: Exit, left, cycle, install| Outcome::Ended {
        exit,
        left,
        cycle,
        install,
        late: None,
    };
    let told = |outcome| {
        let (end, line) = closed(outcome);
        (end.status(), line)
    };
    assert_eq!(
        told(ended(Exit::Stopped, None, Cycle::Whole, None)),
        (0, "ended stopped: Stopped".to_owned())
    );
    let parked = ended(Exit::Retired, Some(Exit::Stopped), Cycle::Whole, None);
    let line = "ended retired: Retired; its park ended Stopped";
    assert_eq!(told(parked), (0, line.to_owned()));
    let uninstalled = ended(Exit::Deposed, None, Cycle::Whole, Some("Fenced".to_owned()));
    let line = "ended deposed: Deposed; the connect's install is refused: Fenced";
    assert_eq!(told(uninstalled), (5, line.to_owned()));
    let late = "restart::Check::Preempt failed=Failed(None) deadline=passed";
    let held = Exit::Held { recovery: target() };
    let line = format!("ended held: {held:?}; a device command passed its deadline: {late}");
    let timed_out = Outcome::Ended {
        exit: held,
        left: None,
        cycle: Cycle::Whole,
        install: None,
        late: Some(late.to_owned()),
    };
    assert_eq!(told(timed_out), (4, line));

    let cycles = [
        (CycleEnd::Unknown, "cycle: a store request ended unknown"),
        (
            CycleEnd::Unavailable,
            "cycle: a store request failed as unavailable",
        ),
    ];
    for (cycle, words) in cycles {
        // The turn that read the end ended the tenure on the fault the end gives.
        let fault = Exit::Fault(words.to_owned());
        assert_eq!(cycle.exit(), fault, "{cycle:?}");
        let line =
            format!("ended fault: Fault(\"{words}\"); {words}: the next start follows a reset");
        assert_eq!(
            told(ended(fault.clone(), None, Cycle::Ended(cycle), None)),
            (9, line)
        );
        assert_eq!(
            told(ended(fault, None, Cycle::Whole, None)).0,
            6,
            "{cycle:?}"
        );
        // The client's tally named the end behind a tenure that a stop ended.
        let line = format!("ended stopped: Stopped; {words}: the next start follows a reset");
        assert_eq!(
            told(ended(Exit::Stopped, None, Cycle::Ended(cycle), None)),
            (9, line)
        );
    }
    // A cycle whose end is not proven: an exit that unwound, and a retired role that lost its client.
    let unproven = "cycle: the cycle's end is not proven: the next start follows a reset";
    let unwound = Exit::Rerun(Rerun::Unwound);
    let line = format!("ended rerun: Rerun(Unwound); {unproven}");
    assert_eq!(told(ended(unwound, None, Cycle::Unproven, None)), (9, line));
    let line = format!("ended retired: Retired; {unproven}");
    assert_eq!(
        told(ended(Exit::Retired, None, Cycle::Unproven, None)),
        (9, line)
    );

    let standby = "the records name this host standby; this build runs no standby's wait, and no recovery \
                   ran";
    assert_eq!(told(Outcome::Standby), (7, standby.to_owned()));
    let unnamed = "the records name this host in no role (Unnamed); no recovery ran";
    assert_eq!(told(Outcome::Waits(Role::Unnamed)), (7, unnamed.to_owned()));
}

/// CYCLE-ENDS-THE-RUN, the reading at an incarnation's end. The cycle is whole behind a client that came
/// back with a tally that names no end and exits that did not unwind, a park's end by a changed role among
/// them. It is ended where the tally or a turn names an end, and the whole tally is read first: a turn that
/// read an unavailable read does not hide the unknown write the tally holds. It is not proven where the
/// incarnation returned no client, where its exit unwound, where its park ended on an unwind, and where
/// the process kept a panic: a store job that panicked on the lane's thread counts nothing in the tally,
/// and a stop request or a later tenure can end its incarnation with a clean client and an exit that did
/// not unwind. A reading that takes a lost client for a tally that names no end, one that reads an unwound
/// exit as every rerun, and one that reads a stopped or deposed end behind a kept panic as whole each fail
/// it.
#[test]
fn a_run_reads_its_cycle_as_whole_only_behind_a_returned_client_and_exits_that_did_not_unwind() {
    let clean = Some(None);
    let changed = Exit::Rerun(Rerun::RoleChanged);
    let unwound = Exit::Rerun(Rerun::Unwound);
    let read = |seen, tallied, exit: &Exit, left| Cycle::read(seen, tallied, exit, left, false);
    assert_eq!(read(None, clean, &Exit::Stopped, None), Cycle::Whole);
    assert_eq!(read(None, clean, &changed, None), Cycle::Whole);
    assert_eq!(
        read(None, clean, &Exit::Retired, Some(&changed)),
        Cycle::Whole
    );
    // The process kept a panic: a store call may stand behind it that no tally counted.
    for exit in [Exit::Stopped, Exit::Deposed, changed.clone()] {
        let kept = Cycle::read(None, clean, &exit, None, true);
        assert_eq!(kept, Cycle::Unproven, "{exit:?}");
    }
    let parked = Cycle::read(None, clean, &Exit::Retired, Some(&Exit::Stopped), true);
    assert_eq!(parked, Cycle::Unproven);
    let named = Cycle::read(
        None,
        Some(Some(CycleEnd::Unknown)),
        &Exit::Stopped,
        None,
        true,
    );
    assert_eq!(named, Cycle::Ended(CycleEnd::Unknown));

    let (unknown, unavailable) = (CycleEnd::Unknown, CycleEnd::Unavailable);
    let ended = [
        (Some(unavailable), clean, unavailable),
        (None, Some(Some(unknown)), unknown),
        (Some(unavailable), Some(Some(unknown)), unknown),
        (Some(unavailable), None, unavailable),
    ];
    for (seen, tallied, end) in ended {
        let cycle = read(seen, tallied, &unwound, None);
        assert_eq!(cycle, Cycle::Ended(end), "{seen:?}, {tallied:?}");
    }

    // No client came back: no tally stands to read.
    assert_eq!(read(None, None, &Exit::Stopped, None), Cycle::Unproven);
    assert_eq!(read(None, None, &Exit::Retired, None), Cycle::Unproven);
    // An exit, or a park's end, that unwound: a store call may stand that no tally counted.
    assert_eq!(read(None, clean, &unwound, None), Cycle::Unproven);
    assert_eq!(
        read(None, clean, &Exit::Retired, Some(&unwound)),
        Cycle::Unproven
    );
}

/// STANDBY-ENDS, the two callers of the composition's park. Ahead of every stop a call is a standby's wait:
/// it sets the stop request, marks the wait, answers that its period passed and sleeps for no time, also at
/// a second call and where a stop request stands already at the first. Behind the composition's stop a call
/// is an exit's park: it sets no stop request, sleeps its whole bound in slices of 50 ms and answers that
/// the period did not pass, and answers that it passed once a second of sleep is counted, from which the
/// count starts again; a stop request that stands behind a slice ends the call there. A park that waits out
/// a standby's period, so that the wait reads its role and goes on, one that ends a parked exit's period
/// with no sleep, and one that returns behind one slice of a longer bound each fail it.
#[test]
fn a_park_ahead_of_every_stop_ends_a_standby_s_wait_and_one_behind_the_stop_waits_its_period() {
    let (parking, parked) = (Cell::new(Parking::Unstopped), Cell::new(0_u64));
    let stop = AtomicBool::new(false);
    let unslept = |_: Duration| panic!("a standby's wait is ended, not slept");
    for call in 1..=2 {
        assert!(
            park(&parking, &stop, &parked, 500_000, unslept),
            "call {call}"
        );
        assert_eq!(
            (parking.get(), stop.load(Ordering::Acquire), parked.get()),
            (Parking::Standby, true, 0),
            "call {call}"
        );
    }
    // A stop request that stands at the first call, as one that landed in the role read, changes nothing.
    let (parking, stop) = (Cell::new(Parking::Unstopped), AtomicBool::new(true));
    assert!(park(&parking, &stop, &parked, 500_000, unslept));
    assert_eq!(parking.get(), Parking::Standby);

    let (parking, parked) = (Cell::new(Parking::Stopped), Cell::new(0_u64));
    let stop = AtomicBool::new(false);
    let slept = Cell::new(Vec::new());
    let sleeps = |time: Duration| {
        let mut all = slept.take();
        all.push(time.as_micros());
        slept.set(all);
    };
    // A call of a bound of 500 ms sleeps ten slices of 50 ms and answers that the period did not pass.
    assert!(!park(&parking, &stop, &parked, 500_000, sleeps));
    assert_eq!((slept.take(), parked.get()), (vec![50_000; 10], 500_000));
    // The second ends the period at one second of counted sleep, and the count starts again.
    assert!(park(&parking, &stop, &parked, 500_000, sleeps));
    assert_eq!((slept.take(), parked.get()), (vec![50_000; 10], 0));
    assert_eq!(
        (parking.get(), stop.load(Ordering::Acquire)),
        (Parking::Stopped, false)
    );
    // A bound under the slice is slept whole and counted as it is.
    assert!(!park(&parking, &stop, &parked, 7, sleeps));
    assert_eq!((slept.take(), parked.get()), (vec![7], 7));
    // A bound beyond the period ends at the period: 999,993 microseconds are left of it.
    assert!(park(&parking, &stop, &parked, 3_000_000, sleeps));
    let through: u128 = slept.take().iter().sum();
    assert_eq!((through, parked.get()), (999_993, 0));
    // A stop request that stands behind a slice ends the call there, with the period not passed.
    stop.store(true, Ordering::Release);
    assert!(!park(&parking, &stop, &parked, 500_000, sleeps));
    assert_eq!((slept.take(), parked.get()), (vec![50_000], 50_000));
}

/// A clock that gives no reading while it holds a suspend, as the boot clock does, and none at all where
/// `at` is empty.
struct Suspended {
    held: bool,
    at: Option<u64>,
}

impl ServingClock for Suspended {
    fn now_us(&self) -> Option<u64> {
        self.at.filter(|_| !self.held)
    }

    fn clear_suspend(&mut self) {
        self.held = false;
    }
}

/// TURNS-GO-ON. The turn clock rises with its readings and never falls. A clock that holds a detected
/// suspend gives its reading at the call that met it, once acknowledged, and reads on. A clock that gives no
/// reading behind that fails the turn clock for good: each reading sets the stop request, pauses one
/// millisecond and stands that millisecond past the one before it, also where the clock reads again, so a
/// hundred readings of a failed clock stand a hundred milliseconds apart and a teardown's patience of 30 s
/// passes behind its polls and not at the first. Where the failure raised the stop request, a stopped end
/// of the incarnation and a stopped end of its park are the clock's fault, and every other end stands.
/// Where a stop request stood ahead of the failure, as a SIGTERM whose teardown then meets a failed
/// reading, the stop stays a stop. A turn clock that repeats its last reading behind a refused one, one
/// that jumps a teardown's patience at a reading, one that never acknowledges a suspend, and one that
/// takes a stop that stood for its own each fail it.
#[test]
fn the_turn_clock_goes_on_behind_a_suspend_and_a_failed_clock_steps_on_and_owns_the_stop_it_raised()
{
    let unpaused = |_: Duration| panic!("a clock that reads pauses for nothing");
    let stop = AtomicBool::new(false);
    let turns = Turns::default();
    let read = [Some(100), Some(250), Some(240)].map(|read| turns.turn(read, &stop, unpaused));
    assert_eq!(read, [100, 250, 250]);

    let mut clock = Suspended {
        held: true,
        at: Some(900),
    };
    assert_eq!(reading(&mut clock), Some(900), "acknowledged where met");
    assert!(!clock.held);
    assert_eq!(turns.turn(reading(&mut clock), &stop, unpaused), 900);
    assert!(!stop.load(Ordering::Acquire));
    let retired = || (Exit::Retired, Some(Exit::Stopped));
    assert_eq!(turns.ended(Exit::Stopped, None), (Exit::Stopped, None));

    // No reading behind the acknowledgment either: the clock failed, and its failure raised the stop.
    let mut dead = Suspended {
        held: true,
        at: None,
    };
    assert_eq!(reading(&mut dead), None);
    let paused = Cell::new(0_u128);
    let pauses = |time: Duration| paused.set(paused.get() + time.as_micros());
    assert_eq!(turns.turn(reading(&mut dead), &stop, pauses), 1_900);
    assert!(stop.load(Ordering::Acquire));
    // A clock that reads again stays failed: the stop request is set again and the turn clock steps on.
    stop.store(false, Ordering::Release);
    assert_eq!(turns.turn(Some(5_000), &stop, pauses), 2_900);
    assert!(stop.load(Ordering::Acquire));
    let last = (0..98).map(|_| turns.turn(None, &stop, pauses)).last();
    assert_eq!(
        (last, turns.last(), paused.get()),
        (Some(100_900), 100_900, 100_000)
    );
    let fault = || Exit::Fault("clock: the boot clock gave no reading".to_owned());
    assert_eq!(turns.ended(Exit::Stopped, None), (fault(), None));
    let (exit, left) = retired();
    assert_eq!(turns.ended(exit, left), (Exit::Retired, Some(fault())));
    let changed = Some(Exit::Rerun(Rerun::RoleChanged));
    assert_eq!(
        turns.ended(Exit::Deposed, changed.clone()),
        (Exit::Deposed, changed)
    );

    // A stop request that stood ahead of the clock's failure is not the clock's.
    let (stop, turns) = (AtomicBool::new(true), Turns::default());
    assert_eq!(turns.turn(None, &stop, pauses), 1_000);
    assert!(stop.load(Ordering::Acquire));
    assert_eq!(turns.ended(Exit::Stopped, None), (Exit::Stopped, None));
    let (exit, left) = retired();
    assert_eq!(turns.ended(exit, left), retired());
}

/// A store that answers no read, so a client over it tallies each read as unavailable.
struct Unreachable;

impl Store for Unreachable {
    fn read(&mut self, _: &Key) -> Result<Option<Item>, Unavailable> {
        Err(Unavailable)
    }

    fn write(
        &mut self,
        _: &Key,
        _: &kestrike::storage::store::Write,
    ) -> kestrike::storage::store::Outcome {
        kestrike::storage::store::Outcome::Unknown
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([7; 16]).expect("a namespace")
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// A watermark log that holds an empty watermark and takes every record.
struct Marks;

impl WatermarkLog for Marks {
    fn load(&self) -> io::Result<Watermark> {
        Ok(Watermark::default())
    }

    fn record(&mut self, _: &Watermark) -> io::Result<()> {
        Ok(())
    }
}

/// CYCLE-ENDS-THE-RUN ahead of the lane. Behind a client whose own tally names no end the lane's start is
/// called with the client in its place. Behind a client that tallied one read as unavailable, and behind
/// one that tallied one write as unknown, no start is called: the error holds the end's words, the end is
/// kept for the run's status, and the client stays in its place for the incarnation's end. A start that
/// reads the duties' gain alone, which begins behind the lane's start, lets the tenure serve behind that
/// request and fails the case; so does one that refuses an unavailable read and starts behind an unknown
/// write, behind which the store may hold a value nobody acknowledged.
#[test]
fn no_lane_starts_behind_a_client_whose_own_tally_names_an_end_of_the_cycle() {
    let cycle = Cell::new(None);
    let opened = || Client::open(Unreachable, Marks).expect("a client");
    let mut clean = Some(opened());
    let started = lane_behind(&cycle, &mut clean, |client| Ok(client.take().is_some()));
    assert_eq!((started.ok(), cycle.get()), (Some(true), None));

    let unstarted = |_: &mut Option<Client<Unreachable, Marks>>| -> io::Result<bool> {
        panic!("no lane starts behind a cycle's end")
    };
    let mut unread = opened();
    let volume = VolumeId::new("vol-0123456789abcdef0").expect("a volume");
    assert!(unread.read_volume(volume).is_err(), "no read is answered");
    let mut unknown = opened();
    let page = Key::Page(Shard::new(7).expect("a shard"), 0);
    let created = unknown.create(page, CoveragePage::default()).map(drop);
    assert_eq!(created, Err(StoreError::Unknown), "the write ends unknown");
    let rows = [
        (
            unread,
            CycleEnd::Unavailable,
            "cycle: a store request failed as unavailable",
        ),
        (
            unknown,
            CycleEnd::Unknown,
            "cycle: a store request ended unknown",
        ),
    ];
    for (client, end, words) in rows {
        let (cycle, mut failed) = (Cell::new(None), Some(client));
        let refused = lane_behind(&cycle, &mut failed, unstarted);
        let refused = refused.map_err(|error| (error.kind(), error.to_string()));
        assert_eq!(refused, Err((io::ErrorKind::Other, words.to_owned())));
        assert_eq!(cycle.get(), Some(end));
        assert!(failed.is_some(), "the client stays in its place");
    }
}

/// The wiring of the page ask, by the text of the tenure's file. The incarnation's hook, the closure of
/// three parameters that `incarnate` is handed, runs the ask's turn ahead of its early return, the test
/// of the turn clock against the check period, so a request is served on every turn and not once in ten
/// milliseconds; that turn is the one place of the file whose code names the driver's service call, which
/// it hands the ask as `owner.service_disk()`, so the hook polls the driver on no turn with no request
/// open, while the owner's own turn services the driver for its own page; and the
/// turn stands behind one test of the hook's own value and one relaxed load of the flag. The turn reads
/// the cell `paged`, and one line of the file's code, the arm of the connect's result for a connect that
/// held, sets that cell to the driver's statistics handle: no case runs the connect, which installs a
/// controller, so the text alone holds that the handle reaches the ask. A hook that ran
/// the ask behind the early return would serve a request once in a check period, a second call of
/// the service in the file would have the hook poll the driver's admin queue on turns that no request asked
/// for, beside the polls of the owner's own turn for its own page, and a connect that
/// kept its handle from the cell would leave every request with no answer.
#[test]
fn the_hook_runs_the_page_ask_ahead_of_its_early_return_and_names_the_driver_s_service_once() {
    let tenure = include_str!("tenure.rs");
    let code = |line: &&str| !line.trim_start().starts_with("//");
    let calls: Vec<&str> = tenure.lines().filter(code).collect();
    let named = calls.iter().filter(|line| line.contains("service_disk"));
    assert_eq!(named.count(), 1, "one line of code names the service call");
    let capture = "Ok((disk, _)) => paged.set(Some(disk.statistics())),";
    let captured = calls.iter().filter(|line| line.trim() == capture);
    assert_eq!(
        captured.count(),
        1,
        "a connect that held sets the hook's cell"
    );
    let head =
        "|owner: &mut Owner<'_, '_, '_, _, _, _>, duties: &Duties<'_, _, _, _>, now: u64| {\n";
    let hooks: Vec<&str> = tenure.split(head).collect();
    let [_, hook] = hooks[..] else {
        panic!("the file holds the hook's head {} times", hooks.len() - 1);
    };
    let early = "if now.saturating_sub(checked) < CHECK_US {\n";
    let (ahead, _) = hook.split_once(early).expect("the hook's early return");
    let turn = concat!(
        "                if paging.asked() || waiting.load(Ordering::Relaxed) {\n",
        "                    paging.turn(&paged, || owner.service_disk());\n",
        "                }\n",
        "                ",
    );
    assert_eq!(
        ahead, turn,
        "the ask's turn alone stands ahead of the early return"
    );
}

/// The hook clears the helper's flag only where it received a request. A `Paging` over two channels and a
/// flag, with no statistics handle: with the flag set and the channel empty a turn leaves the flag set,
/// opens no request and offers nothing, so the next turn looks again; behind a send the next turn takes
/// the request, clears the flag and, with no handle to ask through, offers the request's `ID` with no
/// lines; and with the helper's end gone a turn clears the flag. No turn calls the driver's service, since
/// no ask stands. A hook that cleared the flag ahead of its look into the channel would leave a helper
/// that set it behind that look waiting for an answer that no later turn gives.
#[test]
fn the_hook_leaves_the_helper_s_flag_set_until_a_turn_received_the_request() {
    let waiting = AtomicBool::new(true);
    let (handing, requests) = std::sync::mpsc::sync_channel(1);
    let (answers, handed) = std::sync::mpsc::channel();
    let mut paging = Paging::over(&waiting, requests, answers);
    let (paged, calls) = (Cell::new(None), Cell::new(0));
    let mut turn = || paging.turn(&paged, || calls.set(calls.get() + 1));
    turn();
    let left = (waiting.load(Ordering::Relaxed), handed.try_recv().ok());
    assert_eq!(left, (true, None), "a turn over an empty channel");
    let request = Request::new("span-1", Edge::Open, 5_000_000, 4242).expect("a request");
    handing
        .send(request.clone())
        .expect("the hook's end stands");
    turn();
    let taken = (waiting.load(Ordering::Relaxed), handed.try_recv().ok());
    let unasked = Some((request.id, None));
    assert_eq!(taken, (false, unasked), "the turn behind a send");
    waiting.store(true, Ordering::Relaxed);
    drop(handing);
    turn();
    let ended = (waiting.load(Ordering::Relaxed), handed.try_recv().ok());
    assert_eq!(ended, (false, None), "a turn behind the helper's end");
    assert_eq!((paging.asked(), calls.get()), (false, 0));
}

/// How long a case's end waits for each drain thread, and a waiting sink for its event: far beyond what a
/// loaded runner holds a thread, so that no case reads a bound of the run's as a result.
const WAIT: Duration = Duration::from_secs(60);

/// The handoffs over `out` and `err` whose end waits [`WAIT`] for each drain thread, where a run's waits
/// two seconds: a case reads its sinks behind the drain's end and never behind the bound.
pub(super) fn patient(
    out: impl Write + Send + 'static,
    err: impl Write + Send + 'static,
) -> io::Result<Lines> {
    let mut lines = Lines::over(out, err, 1)?;
    lines.drain = WAIT;
    Ok(lines)
}

/// A sink of standard output whose write goes on only once standard error's sink holds a line, so it stands
/// behind the write of the run's last line by that event and by no pause. It then keeps what it is given,
/// or, where it `fails`, answers with the error of a file at its size limit.
struct Behind {
    out: Kept,
    watched: Kept,
    fails: bool,
}

impl Write for Behind {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let waiting = Instant::now();
        while self.watched.text().is_empty() {
            if waiting.elapsed() > WAIT {
                return Err(io::Error::other("standard error's sink took no line"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        match self.fails {
            true => Err(io::Error::from_raw_os_error(libc::EFBIG)),
            false => self.out.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// DRAINED: the end of a run whose handoff took the open's line returns only behind the drain thread's write
/// of it. The line is the one the library offers for a standby's refused open, in one write, and the stream
/// takes that write only once the run's last line stands written on standard error, so an end that returns
/// without the drain leaves the stream empty and the line's tally unwritten. Behind the end the stream
/// holds that line and no second line of the open's tag, standard error holds the run's own line, which
/// names the standby, and the status is the waiting role's. An end that forgets its handoffs, or that reads
/// their tallies and returns, fails it.
#[test]
fn a_run_s_end_returns_behind_the_write_of_each_line_its_handoffs_took() {
    let (out, err) = (Kept::default(), Kept::default());
    let behind = Behind {
        out: out.clone(),
        watched: err.clone(),
        fails: false,
    };
    let lines = patient(behind, err.clone()).expect("the handoffs");
    let open = "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Stopped\n";
    let took = (&lines.out).write(open.as_bytes());
    assert_eq!(took.ok(), Some(open.len()), "the handoff takes the line");
    let (end, line) = closed(Outcome::Standby);
    assert_eq!(finished(end, line, lines), 7);
    let written = out.text();
    assert_eq!(written, open);
    let opens = written.lines().filter(|line| line.starts_with("open "));
    assert_eq!(opens.count(), 1, "one line of the open's tag");
    let own = "kestrike-owner: run: the records name this host standby; this build runs no standby's wait, \
               and no recovery ran\n";
    assert_eq!(err.text(), own);
}

/// DRAINED, the line that names an unwritten line. Standard output's handoff took the open's line, and its
/// write fails in the drain thread once the run's last line stands written on standard error. The end still
/// says so on standard error: behind the run's own line stands one line that names standard output's last
/// tally, one line taken and that line failed, and the status is the one for a line that was not written
/// whole. An end that reads the tallies ahead of the drain's end names nothing, since no failure stood
/// yet, and fails the case.
#[test]
fn a_line_that_fails_in_its_drain_behind_the_run_s_last_line_is_named_on_standard_error() {
    let err = Kept::default();
    let late = Behind {
        out: Kept::default(),
        watched: err.clone(),
        fails: true,
    };
    let lines = patient(late, err.clone()).expect("the handoffs");
    let open = "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Stopped\n";
    let took = (&lines.out).write(open.as_bytes());
    assert_eq!(took.ok(), Some(open.len()), "the handoff takes the line");
    assert_eq!(finished(End::Stopped, "ended stopped: Stopped", lines), 8);
    let written = err.text();
    let said: Vec<&str> = written.lines().collect();
    let unwritten = "kestrike-owner: run: a line was not written whole: standard output Tally { taken: 1, \
                     refused: 0, written: 0, failed: 1 }, standard error ";
    assert_eq!(said.len(), 2, "{written}");
    assert_eq!(said[0], "kestrike-owner: run: ended stopped: Stopped");
    assert!(said[1].starts_with(unwritten), "{written}");
}

/// DRAINED, the one rule for the status behind an unwritten line. Standard output's handoff took a line
/// whose write fails. A stop and a rerun then end with the unwritten status, 8. A store cycle's end keeps
/// 9, so its starter still resets, a start that ended short keeps 1, and a mark of the boot keeps 10. Each
/// run's standard error names the unwritten line. A rule that gives a cycle's end the unwritten status,
/// and one that keeps a stop's status behind a failed line, each fail it.
#[test]
fn an_unwritten_line_takes_the_status_of_every_end_but_a_short_start_a_mark_and_a_cycle_s_end() {
    let rows = [
        (End::Stopped, 8),
        (End::Rerun, 8),
        (End::Planned, 8),
        (End::Cycle, 9),
        (End::Failed, 1),
        (End::Marked, 10),
    ];
    for (end, status) in rows {
        let err = Kept::default();
        let failing = Behind {
            out: Kept::default(),
            watched: err.clone(),
            fails: true,
        };
        let lines = patient(failing, err.clone()).expect("the handoffs");
        let took = (&lines.out).write(b"open\n");
        assert_eq!(took.ok(), Some(5), "the handoff takes the line");
        let ended = finished(end, "the run's last line", lines);
        assert_eq!(ended, status, "{end:?}");
        let said = err.text();
        let unwritten = "a line was not written whole: standard output";
        assert!(said.contains(unwritten), "{end:?}: {said}");
    }
}

/// DRAINED where the one lost line is standard error's. Standard output's handoff is whole, and standard
/// error's refuses a line of 4,097 bytes, one past its bound, as it refuses such a line of a port's reset
/// log. A stop then ends with the unwritten status, 8, a store cycle's end keeps 9, and each run's standard
/// error names the refusal in standard error's tally. A status rule that reads standard output's tally
/// alone fails it, and so does a condition of the tally line that does. The written count of standard
/// error's tally is not held: the drain thread may or may not have written the run's last line when the
/// tally is read.
#[test]
fn a_line_that_standard_error_alone_refuses_takes_the_unwritten_status_and_is_named() {
    for (end, status) in [(End::Stopped, 8), (End::Cycle, 9)] {
        let err = Kept::default();
        let lines = patient(io::sink(), err.clone()).expect("the handoffs");
        let long = format!("{}\n", "x".repeat(4096));
        let refused = (&lines.err).write(long.as_bytes());
        assert!(refused.is_err(), "the handoff refuses the line");
        assert_eq!(
            finished(end, "the run's last line", lines),
            status,
            "{end:?}"
        );
        let said = err.text();
        let named = "a line was not written whole: standard output Tally { taken: 0, refused: 0, \
                     written: 0, failed: 0 }, standard error Tally { taken: 1, refused: 1, ";
        assert!(said.contains(named), "{end:?}: {said}");
    }
}

/// The report of a child whose handoffs stand and whose standard output's handoff refused a line.
const ARMED: &str = "armed";
/// The case whose child's standard output is a pipe nobody reads.
const PIPE_CASE: &str = "run::tests::a_run_whose_standard_output_is_an_unread_pipe_ends_on_its_stop_request_with_its_status";
/// The case whose child's standard output is a regular file at its soft size limit.
const LIMIT_CASE: &str = "run::tests::a_run_whose_standard_output_is_a_file_at_its_size_limit_ends_with_the_unwritten_status";
/// The case whose child raises its own stop request inside the run's end.
const TERM_CASE: &str = "run::tests::a_stop_request_inside_the_run_s_end_ends_no_process_and_the_run_returns_its_status";
/// The case whose child keeps a panic as the process's own run does.
const KEPT_CASE: &str =
    "run::tests::a_kept_process_s_line_and_a_run_s_end_each_name_the_panic_the_process_kept";
/// The case whose child answers a lab word with its standard error a regular file at its soft size limit.
const UNPROTECTED_CASE: &str = "run::tests::a_lab_word_answered_under_a_file_size_limit_ends_with_its_status_and_not_on_a_signal";
/// The case whose child calls the binary's entry with a pipe or the full device in standard error's place:
/// for command lines that open with no lab word, and for each lab word.
const UNANSWERED_CASE: &str = "run::tests::a_command_line_that_opens_with_no_lab_word_ends_with_the_lab_build_s_refusal_and_status_2";

/// Holds a helper that changes the whole process to a one-case child: `swapped` replaces a standard stream
/// for every thread, `file_at_its_limit` lowers the process's file size limit, and
/// `exposed_to_the_size_signal` sets a signal's action. A child that `ExactChild` starts runs its one case
/// on one test thread. A process that runs several cases, with a case's marker inherited from its
/// environment, would enter that case's body among the others, which would then write to the replaced
/// stream or meet the limit. The check reads the marker and the form of the process's arguments
/// (`child::marked`), and not who started the process.
///
/// A child body whose first change of the process is none of those helpers calls this at its entry: `piped`
/// and `unread` set the write signals' actions, `panicking` sets the process's panic hook, and `termed` and
/// `guarded_stop` install the stop guard, each ahead of any helper's check or with none. Such a process is
/// then refused with nothing of it changed.
#[track_caller]
pub(crate) fn one_case_child() {
    assert!(
        child::marked(),
        "this helper changes the whole process and runs in a one-case child alone"
    );
}

/// The standard stream `stream` of this process as `target` until the guard drops, which puts the process's
/// own back.
pub(crate) struct Swapped(OwnedFd, i32);

pub(crate) fn swapped(target: BorrowedFd<'_>, stream: BorrowedFd<'_>) -> Swapped {
    one_case_child();
    let own = stream.try_clone_to_owned();
    let own = own.expect("the standard stream duplicates");
    let stream = stream.as_raw_fd();
    // SAFETY: `dup2` requires two open descriptors, and both are open: the caller lends `target` for the
    // call, and `stream` is a standard stream that this function has just duplicated.
    //
    // The swap itself is the whole process's: until the guard's drop `stream` names `target` for every
    // thread. That is this helper's contract and no condition of the call, and `one_case_child` holds it:
    // in a one-case child no other thread writes to `stream` while the case runs.
    assert_eq!(unsafe { libc::dup2(target.as_raw_fd(), stream) }, stream);
    Swapped(own, stream)
}

impl Drop for Swapped {
    fn drop(&mut self) {
        // SAFETY: as in `swapped`; the saved descriptor is open until this guard drops.
        assert_eq!(unsafe { libc::dup2(self.0.as_raw_fd(), self.1) }, self.1);
    }
}

/// An open's line of 200 bytes, which a pipe takes whole or not at all.
fn open_line() -> String {
    let cause = "x".repeat(143);
    format!("open volume=vol-0123456789abcdef0 incarnation=1 refused {cause}\n")
}

/// Fills `pipe` until it takes not one byte more, and leaves it blocking, as it stood.
pub(crate) fn filled(pipe: &io::PipeWriter) {
    let fd = pipe.as_raw_fd();
    // SAFETY: `fd` is the open descriptor of `pipe`, and each call reads or sets its status flags alone.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    assert!(flags >= 0, "the pipe's status flags are read");
    // SAFETY: as above.
    let set = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    assert_eq!(set, 0, "the pipe refuses a write it cannot take");
    for bytes in [[b'.'; 4096].as_slice(), b"."] {
        loop {
            match { pipe }.write(bytes) {
                Ok(_) => {}
                Err(full) if full.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("the pipe's fill: {error}"),
            }
        }
    }
    // SAFETY: as above.
    let unset = unsafe { libc::fcntl(fd, libc::F_SETFL, flags) };
    assert_eq!(
        unset, 0,
        "the pipe blocks a write it cannot take, as it stood"
    );
}

/// What the handoffs of a child wrote to `said`, the reading end of the pipe that stood as the child's
/// standard error while they were made: every writing end but the drain thread's is closed, and that
/// thread closed its own at its end.
pub(crate) fn heard(mut said: io::PipeReader) -> String {
    let mut text = String::new();
    let read = said.read_to_string(&mut text);
    read.expect("standard error's lines are text");
    text
}

/// The run's process side in a child whose standard output is a pipe nobody reads, from the handoffs to the
/// status: a pipe the child filled itself, so that it takes not one byte of a line, as its standard output
/// and a pipe of its own as its standard error while the two handoffs are made over the process's streams;
/// the stop guard; open lines until the handoff refuses one, which it does once its queue is full behind
/// the drain thread's first write; the stop request; and the run's end over the handoffs. Standard error
/// then holds the run's last line and the line that names standard output's tally: one line refused and
/// none written. The binary's entry sets the write signals ignored ahead of the word; this child sets them
/// as that entry does.
fn piped() {
    one_case_child();
    let (unread, writer) = io::pipe().expect("a pipe");
    filled(&writer);
    let (said, saying) = io::pipe().expect("a pipe");
    kestrike::native::ignore_write_signals().expect("the signals' dispositions");
    let lines = {
        let _piped = swapped(writer.as_fd(), io::stdout().as_fd());
        let _said = swapped(saying.as_fd(), io::stderr().as_fd());
        Lines::standard(1).expect("the handoffs")
    };
    drop((writer, saying));
    let stop = LabStop::install().expect("the stop guard");
    let line = open_line();
    assert_eq!(line.len(), 200);
    let offers = 0..1_000;
    let taken = offers
        .take_while(|_| (&lines.out).write(line.as_bytes()).is_ok())
        .count();
    assert!(
        (1..1_000).contains(&taken),
        "the handoff took {taken} lines ahead of its first refusal"
    );
    child::report(ARMED);
    let bound = Instant::now() + Duration::from_secs(30);
    while !stop.flag().load(Ordering::Acquire) {
        assert!(
            Instant::now() < bound,
            "no SIGTERM set the flag in thirty seconds"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let ending = Instant::now();
    let status = finished(End::Stopped, "ended stopped: Stopped", lines);
    let within = ending.elapsed().as_secs();
    let text = heard(said);
    let unwritten = format!(
        "kestrike-owner: run: ended stopped: Stopped\nkestrike-owner: run: a line was not written whole: \
         standard output Tally {{ taken: {taken}, refused: 1, written: 0, failed: 0 }}, standard error \
         Tally {{ taken: 1, refused: 0, written: "
    );
    assert!(
        text.starts_with(&unwritten) && text.lines().count() == 2,
        "{text}"
    );
    child::report(&format!("ended {status} within {within}"));
    drop((stop, unread));
}

/// A new regular file that holds one line, with the soft file size limit of this one-case child set to the
/// file's size: a write that would grow it is refused. Returns its path, the file and that size.
pub(crate) fn file_at_its_limit(tag: &str) -> (PathBuf, std::fs::File, u64) {
    one_case_child();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let name = format!("kestrike-owner-{tag}-limit-{}-{stamp}", std::process::id());
    let path = std::env::temp_dir().join(name);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .open(&path)
        .expect("the case's file");
    file.write_all(b"the file's first line\n").expect("a line");
    let size = file.metadata().expect("the file's size").len();
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid place for the call to fill.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) };
    assert_eq!(read, 0, "the file size limit is read");
    limit.rlim_cur = size;
    // SAFETY: `limit` is a valid limit for the call to read, and the call lowers the soft limit of this
    // one-case child alone.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) };
    assert_eq!(set, 0, "the soft file size limit is set");
    (path, file, size)
}

/// The run's process side in a child whose standard output is a regular file at its soft size limit and
/// whose standard error is a pipe of its own while the handoffs are made: with the signals ignored the open
/// line's write fails as a write, the handoff counts the line as failed, the process goes on, the file
/// keeps its size, and the end's status says that a line was not written whole. Standard error holds the
/// run's last line and the line that names standard output's tally: one line taken, and failed.
fn limited() {
    let (path, file, size) = file_at_its_limit("run");
    let (said, saying) = io::pipe().expect("a pipe");
    kestrike::native::ignore_write_signals().expect("the signals' dispositions");
    let lines = {
        let _filed = swapped(file.as_fd(), io::stdout().as_fd());
        let _said = swapped(saying.as_fd(), io::stderr().as_fd());
        Lines::standard(1).expect("the handoffs")
    };
    drop(saying);
    (&lines.out)
        .write_all(open_line().as_bytes())
        .expect("the handoff takes the line");
    let status = finished(End::Stopped, "ended stopped: Stopped", lines);
    assert_eq!(file.metadata().expect("the file's size").len(), size);
    let text = heard(said);
    let unwritten = "kestrike-owner: run: ended stopped: Stopped\nkestrike-owner: run: a line was not \
                     written whole: standard output Tally { taken: 1, refused: 0, written: 0, failed: 1 }, \
                     standard error Tally { taken: 1, refused: 0, written: ";
    assert!(
        text.starts_with(unwritten) && text.lines().count() == 2,
        "{text}"
    );
    child::report(&format!("ended {status}"));
    std::fs::remove_file(&path).expect("the case's file is removed");
}

/// Gives a write at the file size limit its signal's default action in this one-case child and opens that
/// signal on the calling thread, whatever action and mask the child inherited: an ignored signal stays
/// ignored across the start of a process, and a blocked one stays blocked on the thread that runs the case.
pub(crate) fn exposed_to_the_size_signal() {
    one_case_child();
    // SAFETY: sets one signal's action for this one-case child, which holds no handler of its own.
    let unset = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
    assert_ne!(unset, libc::SIG_ERR, "the signal's default action is set");
    // SAFETY: all-zero bytes are a valid set for `sigemptyset` to fill, `open` then holds `SIGXFSZ` alone,
    // and a null old mask is valid.
    let opened = unsafe {
        let mut open: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut open);
        libc::sigaddset(&mut open, libc::SIGXFSZ);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut())
    };
    assert_eq!(opened, 0, "`SIGXFSZ` is open on the case's thread");
}

/// A lab build's answer, as `main` gives it, in a child that starts with the default action for a write at the
/// file size limit and with that signal open on its thread, whatever action and mask it inherited, and whose
/// standard error is a regular file at its soft size limit. The child answers `run` and then `reset`, each
/// with no further word. Each answer writes the lab line and then the word's usage with the status of a
/// refused command line, and each write meets the limit: behind the answer's first act, which sets the write
/// signals ignored, each fails as a write, the file keeps its size, and each word's status stands.
fn unprotected() {
    exposed_to_the_size_signal();
    let (path, file, size) = file_at_its_limit("answer");
    let answers = {
        let _filed = swapped(file.as_fd(), io::stderr().as_fd());
        ["run", "reset"].map(|word| crate::answered(&words(&[word])))
    };
    // The answer to `run` set the process's quiet panic hook: a panic the child contains is kept. The
    // child then takes the default hook back, so that an assertion that fails below prints.
    let contained = std::panic::catch_unwind(|| panic!("contained behind the answer"));
    let kept = kept_panic().map(|kept| kept.ends_with(": contained behind the answer"));
    drop(std::panic::take_hook());
    assert_eq!((contained.is_err(), kept), (true, Some(true)));
    assert_eq!(file.metadata().expect("the file's size").len(), size);
    let refused = [Some(2), Some(2)];
    assert_eq!(answers, refused, "`run` and `reset`, each refused");
    std::fs::remove_file(&path).expect("the case's file is removed");
}

/// The lab build prints a newline-terminated refusal and exits with status 2 when it rejects the first argument.
/// It prints the same line for `format-set` with a word behind it. The line names thirteen of the fourteen lab words
/// and not `format-set`.
const UNANSWERED: &str = "kestrike-owner: refused: this lab build answers the words init, reset, retire, abandon, run, supervise, status, launch, start, kill, supervised-restart, stop and page, and this command line opens with none of them\n";

/// What the binary's entry answers for `line`, and what it writes to standard error while a pipe of the
/// child's own stands in that stream's place.
fn answered_over_a_pipe(line: &[OsString]) -> (Option<u8>, String) {
    let (said, saying) = io::pipe().expect("a pipe");
    let answer = {
        let _said = swapped(saying.as_fd(), io::stderr().as_fd());
        crate::answered(line)
    };
    drop(saying);
    (answer, heard(said))
}

/// The full device, opened for writing with no entry created, no byte cut and no link followed, and held on
/// the opened descriptor to the character device 1:7. A stream of that device refuses each write, so a
/// call that answers over it shows what the entry does with a refused line; a file of another kind under
/// that name would take the lines and show nothing.
fn full_device() -> std::fs::File {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let mut options = std::fs::OpenOptions::new();
    let full = options.write(true).custom_flags(flags).open("/dev/full");
    let full = full.expect("the full device opens for writing");
    let status = full.metadata().expect("the descriptor's status reads");
    assert!(
        status.file_type().is_char_device() && status.rdev() == libc::makedev(1, 7),
        "/dev/full is the character device 1:7"
    );
    full
}

/// A lab build's answers, as `main` gives them, in a child whose standard error is a pipe that the child
/// reads for each call but the last two, which go over the full device and over a pipe whose reader has
/// gone. For a first word that is none of the lab words, with a
/// lab word behind it, for no word, and for a first word that is no text, the bytes of `run` and one byte
/// that no UTF-8 text holds, with `reset` behind it, the answer is the status of a refused command line
/// and two lines,
/// the lab line and the lab build's refusal. For `reset` with no further word it is the same status and,
/// behind the lab line, the lab module's usage and no refusal: the status alone does not tell a word that
/// its module answered from a command line the entry refused. Every lab word but `format-set` takes a
/// configuration. For each of nine of the lab words, `init`, `reset`, `retire`, `abandon`, `supervise`,
/// `status`, `launch`, `page` and `run`, in its full
/// form over a configuration that a relative path names, which the loader refuses ahead of any open, it is
/// again that status and, behind the lab line, the word's own line on the refused configuration and no
/// other: the entry hands the word's module the whole command line. The form of `run` is sent once more
/// with the two words a supervisor adds behind it, `--status-fd 0`: a standard stream's number is no status
/// descriptor, which the run refuses ahead of its configuration, so the answer's line is the descriptor's
/// refusal, and an entry that handed the module of `run` the words without those two would answer the
/// configuration's. The answer to `run` sets the
/// process's quiet panic hook, so the child takes the default hook back ahead of the assertions on those,
/// which then print. The lab line is put
/// together here from the entry's own words and the pair of the build's digests, since the closed-gates
/// rule lets no source outside its list state the lab cfg's name; the lane's start of the built program
/// holds that line's words and the pair's form. With the full device in standard error's place, held to
/// its kind on the opened descriptor ([`full_device`]), and then with
/// a pipe whose reading end is closed, neither of which takes a byte of either line, the answer to no word
/// is still that status: a refusal that its stream refuses
/// changes no status and ends no process.
fn unanswered() {
    let pair = crate::lab::pair(kestrike::native::PATCHES);
    let lab_line = format!("{}{pair}\n", crate::LAB);
    let undecodable = OsString::from_vec(b"run\xff".to_vec());
    let lines = [
        words(&["owner", "reset"]),
        Vec::new(),
        vec![undecodable, "reset".into()],
    ];
    for line in &lines {
        let refusal = (Some(2), format!("{lab_line}{UNANSWERED}"));
        assert_eq!(answered_over_a_pipe(line), refusal, "{line:?}");
    }
    let usage = "kestrike-owner: usage: kestrike-owner init --config FILE\n       kestrike-owner reset --config FILE\n";
    let answer = answered_over_a_pipe(&words(&["reset"]));
    assert_eq!(answer, (Some(2), format!("{lab_line}{usage}")), "`reset`");
    let run: Vec<&str> = std::iter::once("run")
        .chain(line(Path::new("relative.conf"), "1", "none"))
        .collect();
    let relayed: Vec<&str> = run.iter().copied().chain(["--status-fd", "0"]).collect();
    let unloaded = "the configuration is refused: File(Relative)";
    let shard = ["--config", "relative.conf", "--shard", "1"];
    let act = |word, last: [&'static str; 2]| -> Vec<&str> {
        std::iter::once(word).chain(shard).chain(last).collect()
    };
    let retire = act("retire", ["--volume", "vol-0a"]);
    let mut abandon = act("abandon", ["--volume", "vol-0a"]);
    abandon.extend(["--others", "0"]);
    let paged = [
        "page",
        "--config",
        "relative.conf",
        "--run",
        "span-1",
        "--at",
        "open",
    ];
    let forms: [(&[&str], &str); 10] = [
        (&["init", "--config", "relative.conf"], unloaded),
        (&["reset", "--config", "relative.conf"], unloaded),
        (&retire, unloaded),
        (&abandon, unloaded),
        (&["supervise", "--config", "relative.conf"], unloaded),
        (&["status", "--config", "relative.conf"], unloaded),
        (&["launch", "--config", "relative.conf"], unloaded),
        (&paged, unloaded),
        (&run, unloaded),
        (
            &relayed,
            "the status descriptor is refused: a status descriptor stands above the standard streams",
        ),
    ];
    let answers = forms.map(|(form, _)| answered_over_a_pipe(&words(form)));
    drop(std::panic::take_hook());
    for ((form, said), answer) in forms.into_iter().zip(answers) {
        let word = form[0];
        let refused = format!("{lab_line}kestrike-owner: {word}: {said}\n");
        assert_eq!(answer, (Some(2), refused), "{form:?}");
    }
    let full = full_device();
    let (gone, unread) = io::pipe().expect("a pipe");
    drop(gone);
    let refusing = [
        (full.as_fd(), "the full device"),
        (unread.as_fd(), "a pipe whose reader has gone"),
    ];
    for (stream, named) in refusing {
        let answer = {
            let _refusing = swapped(stream, io::stderr().as_fd());
            crate::answered(&[])
        };
        assert_eq!(answer, Some(2), "no word, over {named}");
    }
}

/// Starts a child of this target while no case holds an owner lock.
pub(crate) fn alone(launch: &mut Launch) -> io::Result<Launched> {
    let _alone = spawning();
    launch.spawn()
}

/// Starts this case's child, waits for `armed` where the case names that report and sends the child its stop
/// request behind it, and returns the child's reports once it has ended inside its deadline, which runs from
/// the child's start.
fn supervised(id: &str, armed: Option<&str>) -> Vec<String> {
    let started = ExactChild::spawn_through(alone, id, &[]);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut child = started.unwrap_or_else(|error| panic!("spawn {id}: {error}"));
    if let Some(armed) = armed {
        let stood = std::iter::from_fn(|| child.next_report(deadline)).any(|said| said == armed);
        let sent = stood.then(|| child.terminate().map_err(|error| error.to_string()));
        assert_eq!(
            sent,
            Some(Ok(())),
            "the child's handoffs stood and took the signal"
        );
    }
    let outcome = child.finish(deadline);
    assert!(
        child::credited(id, &outcome),
        "{id} in a fresh child: {outcome:?}"
    );
    match outcome {
        child::Outcome::Completed { reports } => reports,
        _ => Vec::new(),
    }
}

/// A run whose standard output is a pipe nobody reads still ends on its stop request: no offer of an open
/// line waits for the pipe, the line its handoff cannot take is refused, the end waits for the stuck drain
/// thread no longer than its bound, the status is the one for a line that was not written whole, and the
/// run's last line and the line of the tallies stand on standard error ([`piped`]). Handoffs made with the
/// two streams exchanged, whose last lines go to the pipe nobody reads, fail it there.
#[test]
fn a_run_whose_standard_output_is_an_unread_pipe_ends_on_its_stop_request_with_its_status() {
    if child::is_child(PIPE_CASE) {
        child::report(&child::entered(PIPE_CASE));
        piped();
        return;
    }
    let reports = supervised(PIPE_CASE, Some(ARMED));
    let ended = reports
        .iter()
        .find_map(|said| said.strip_prefix("ended 8 within "));
    let within: u64 = ended
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or_else(|| panic!("the child ended with the unwritten status: {reports:?}"));
    assert!(
        within < 20,
        "the end waited for its bound alone: {within} s"
    );
}

/// A run whose standard output is a regular file at its soft size limit goes on behind the refused write
/// and ends with the status for a line that was not written whole, and its last line and the line of the
/// tallies stand on standard error ([`limited`]). Handoffs made with the two streams exchanged, whose open
/// line then goes to standard error and whose last lines meet the limit, fail it there.
#[test]
fn a_run_whose_standard_output_is_a_file_at_its_size_limit_ends_with_the_unwritten_status() {
    if child::is_child(LIMIT_CASE) {
        child::report(&child::entered(LIMIT_CASE));
        limited();
        return;
    }
    let reports = supervised(LIMIT_CASE, None);
    assert!(reports.iter().any(|said| said == "ended 8"), "{reports:?}");
}

/// The text the quiet panic hook keeps is one line a handoff takes whole: the hook's information prints a
/// panic's place and then its message on lines of their own, and the run names the panic in one line of
/// standard error. A text above 1,024 bytes is cut there, or at the character's boundary below where the
/// bound falls inside a character, and says that it is cut: the place takes 22 bytes of the joined text, so
/// 1,002 of a message's bytes are kept, and 1,001 where the next character is one of two bytes. A text kept
/// with its line feeds breaks the run's line in two, and one kept whole is a line the handoff refuses, which
/// loses the panic and turns the run's status into the unwritten one; each fails the case.
#[test]
fn a_panic_s_place_and_message_are_kept_as_one_line() {
    let information =
        "panicked at crates/kestrike/src/host/serve.rs:1062:9:\nthe owner's poll\n  failed";
    let line = "a panic stood: panicked at crates/kestrike/src/host/serve.rs:1062:9: the owner's poll failed";
    assert_eq!(panicked(information), line);

    let kept = |message: &str| panicked(&format!("panicked at a.rs:1:1:\n{message}"));
    let cut = |kept: usize| {
        let message = "x".repeat(kept);
        format!("a panic stood: panicked at a.rs:1:1: {message} (cut at 1024 bytes)")
    };
    assert_eq!(kept(&"x".repeat(2_000)), cut(1_002));
    let split = format!("{}\u{e9}{}", "x".repeat(1_001), "y".repeat(100));
    assert_eq!(kept(&split), cut(1_001));
    let whole = "x".repeat(1_002);
    let uncut = format!("a panic stood: panicked at a.rs:1:1: {whole}");
    assert_eq!(kept(&whole), uncut);
}

/// A child that keeps a panic as the process's own `run` does: it sets the process's quiet hook and contains
/// one panic. The run's end then offers the kept text ahead of its last line, and a kept process's one line
/// holds it between its cause and its last words. The kept process is a thread of the child that `hold`
/// parks for good; the child reads its line from a pipe that stands as standard error for that write.
fn panicking() {
    one_case_child();
    quiet_panics();
    let contained = std::panic::catch_unwind(|| panic!("the owner's poll failed"));
    assert!(contained.is_err(), "the panic is contained");
    let err = Kept::default();
    let lines = patient(io::sink(), err.clone()).expect("the handoffs");
    let status = finished(End::Rerun, "ended rerun", lines);
    let ended = err.text();
    let (said, saying) = io::pipe().expect("a pipe");
    let (shown, showing) = io::pipe().expect("a pipe");
    let first = |stream: &io::PipeReader| {
        let mut line = String::new();
        let read = io::BufReader::new(stream).read_line(&mut line);
        read.expect("the kept process's line");
        line
    };
    let (kept, recorded) = {
        let _said = swapped(saying.as_fd(), io::stderr().as_fd());
        let _shown = swapped(showing.as_fd(), io::stdout().as_fd());
        std::thread::spawn(|| -> () { Unproven::Parks.hold("a stop stayed unproven") });
        (first(&said), first(&shown))
    };
    // The default hook again, so that an assertion that fails below prints.
    drop(std::panic::take_hook());
    let text = "panicked at crates/kestrike-aws/src/bin/kestrike-owner/run/tests.rs:";
    let message = ": the owner's poll failed";
    let named = |line: &str, head: &str, tail: &str| {
        let stood = format!("{head}a panic stood: {text}");
        line.starts_with(&stood) && line.ends_with(&format!("{message}{tail}"))
    };
    let said: Vec<&str> = ended.lines().collect();
    assert_eq!((status, said.len()), (3, 2), "{ended}");
    assert!(named(said[0], "kestrike-owner: run: ", ""), "{ended}");
    assert_eq!(said[1], "kestrike-owner: run: ended rerun");
    let head = "kestrike-owner: run: a stop stayed unproven; ";
    let tail = "; the process keeps its custody: the host's IOMMU contains its devices, so end the process\n";
    assert!(named(&kept, head, tail), "{kept}");
    assert_eq!(recorded, format!("custody {kept}"));
}

#[test]
fn a_checkpoint_line_that_standard_output_refuses_is_offered_until_it_is_taken_and_once_for_each_version()
 {
    let named = |capture: u32, version: u32| NamedVersion {
        named: NamedCheckpoint {
            slot: 1,
            session: 4_294_967_298,
            capture,
            units: 9,
        },
        version: Some(version),
        published: true,
    };
    let (out, err) = (Kept::default(), Kept::default());
    let behind = Behind {
        out: out.clone(),
        watched: err.clone(),
        fails: false,
    };
    let lines = patient(behind, err.clone()).expect("the handoffs");
    let (mut taken, filling) = (0, Instant::now());
    while taken < 17 {
        assert!(filling.elapsed() < WAIT, "the handoff took {taken} lines");
        if (&lines.out).write(b"open\n").is_ok() {
            taken += 1;
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let mut told = None;
    tell(&lines.out, &mut told, Some(named(1, 4)));
    assert_eq!(told, None, "a full queue took the line");
    lines.say("the reader goes on");
    let waiting = Instant::now();
    while told.is_none() {
        assert!(waiting.elapsed() < WAIT, "the line was never taken");
        std::thread::sleep(Duration::from_millis(5));
        tell(&lines.out, &mut told, Some(named(2, 4)));
    }
    for later in [
        Some(named(3, 4)),
        None,
        Some(named(4, 3)),
        Some(named(5, 3)),
    ] {
        tell(&lines.out, &mut told, later);
    }
    lines.finish();
    let written = out.text();
    let said: Vec<&str> = written.lines().filter(|line| *line != "open").collect();
    let line = |capture: u32, version: u32| {
        format!(
            "kestrike-owner: run: checkpoint: slot 1 session 4294967298 capture {capture} units 9 version \
             {version} published"
        )
    };
    assert_eq!(said, [line(2, 4), line(4, 3)]);
}

/// A rate the configuration leaves out reads `unstated`, so an operator tells an owner of the small table from one
/// whose volume was stated. A line that left the absent rate out, or wrote 0, fails here.
#[test]
fn the_shape_line_states_the_bounds_the_checking_threads_and_each_rate_or_that_it_is_unstated() {
    let bounds = RunBounds {
        queue_pairs: 1,
        table_depth: 16,
        read_ops: 8,
        read_commands: 8,
        read_ahead: 0,
        metadata_commands: 1,
        write_commands: 5,
        open_writes: 6,
        write_join: 262_144,
        buffer_bytes: 262_144,
        read_buffers: 16,
        write_buffers: 64,
        maintenance_buffers: 16,
        submit_burst: 4,
        terminal_burst: 4,
        validate_bytes: 1_048_576,
        events: 18,
    };
    let line = |checks, operations, bytes| {
        let (out, err) = (Kept::default(), Kept::default());
        let lines = patient(out.clone(), err).expect("the handoffs");
        let under = Under {
            bounds,
            checks,
            operations,
            bytes,
        };
        assert!(offered(&lines.out, under), "an empty handoff takes a line");
        lines.finish();
        out.text()
    };
    let shape = "kestrike-owner: run: shape={\"queue_pairs\":1,\"table_depth\":16,\"read_ops\":8,\
                 \"read_commands\":8,\"read_ahead\":0,\"metadata_commands\":1,\"write_commands\":5,\
                 \"open_writes\":6,\"write_join\":262144,\"buffer_bytes\":262144,\"read_buffers\":16,\
                 \"write_buffers\":64,\"maintenance_buffers\":16,\"submit_burst\":4,\"terminal_burst\":4,\
                 \"validate_bytes\":1048576,\"events\":18}";
    let unstated = "body_check_threads=0 volume_iops=unstated volume_bytes_per_sec=unstated";
    assert_eq!(line(0, None, None), format!("{shape} {unstated}\n"));
    let stated = "body_check_threads=1 volume_iops=256000 volume_bytes_per_sec=4194304000";
    let rated = line(1, Some(256_000), Some(4_194_304_000));
    assert_eq!(rated, format!("{shape} {stated}\n"));
}

#[test]
fn the_line_of_the_kept_places_names_the_engine_bytes_that_give_each_slot_one_where_a_slot_has_none()
 {
    let held = "the engine budget holds the last bytes of a record for";
    assert_eq!(
        kept_places((595_099, 985_549), 321_536_600),
        format!(
            "{held} 595099 of the storage's 985549 slots, and an engine_bytes of 321536600 holds them for each"
        )
    );
    assert_eq!(
        kept_places((985_549, 985_549), 321_536_600),
        format!("{held} 985549 of the storage's 985549 slots")
    );
}

/// A tenure's one line gives the views of its last sample, the greatest view age of all of them, and the counts of
/// its owner's shutdown, each `none` where nothing gave it: an owner that did not shut down has no zero to say. A
/// line that gave the last age, or whose age fell back to `none` at a sample with no reading of the clock, hides
/// the gap that a record of a measured run asks for.
#[test]
fn the_tenure_s_line_gives_its_last_counts_and_the_greatest_age_that_its_view_reached() {
    let mut counted = Counted::default();
    let unread = "following_reads=none kept_reads=none undated_fills=none journal_waits=none \
                  page_waits=none";
    let bare = format!("tenure: views=0 view_age_most_us=none {unread}");
    assert_eq!(counted.to_string(), bare);
    for (views, age) in [
        (3, Some(990_000)),
        (5, Some(1_420_000)),
        (6, None),
        (7, Some(8_000)),
    ] {
        counted.take(views, age);
    }
    let sampled = "tenure: views=7 view_age_most_us=1420000";
    assert_eq!(counted.to_string(), format!("{sampled} {unread}"));
    counted.last = Some(Last {
        following_reads: 70,
        kept_reads: 700,
        undated_fills: 0,
        journal_waits: 3,
        page_waits: 5,
    });
    assert_eq!(
        counted.to_string(),
        format!(
            "{sampled} following_reads=70 kept_reads=700 undated_fills=0 journal_waits=3 page_waits=5"
        )
    );
}

/// Each pass that ended has one line, in the order of the ends, a pass that published nothing among them. A run that
/// wrote only the latest end, or only the published ones, hides a pass that a record of a measured run has to count.
#[test]
fn each_pass_that_ended_has_one_line_and_an_unpublished_one_says_why() {
    let (out, err) = (Kept::default(), Kept::default());
    let lines = patient(out, err.clone()).expect("the handoffs");
    let pass = |capture, published| PassEnd {
        capture,
        published,
        began_us_ago: 3_100_000,
        cut: 20_480,
        log: Some((24_000, 32_768)),
        objects: 1_165_536,
    };
    let (seventh, eighth) = (pass(7, Err(Unpublished::Refused)), pass(8, Ok(())));
    let ninth = PassEnd {
        log: None,
        ..pass(9, Err(Unpublished::Stopped))
    };
    let mut told = None;
    for ends in [
        &[][..],
        &[seventh],
        &[seventh],
        &[seventh, eighth],
        &[seventh, eighth, ninth],
    ] {
        tell_passes(&lines.err, &mut told, ends.iter().copied());
    }
    lines.finish();
    let said = |capture: u32, published: &str, head: &str, reach: &str| {
        format!(
            "kestrike-owner: run: pass: capture={capture} published={published} began_us_ago=3100000 cut=20480 \
             head={head} objects=1165536 reach={reach}\n"
        )
    };
    let lines = [
        said(7, "no:refused", "24000", "32768"),
        said(8, "yes", "24000", "32768"),
        said(9, "no:stopped", "none", "none"),
    ];
    assert_eq!(err.text(), lines.concat());
}

/// The panic a process kept is named where a line of the run is written ([`panicking`]): by the run's end,
/// ahead of its last line, and in the one line of a kept process, which never reaches that end. A `hold`
/// that appends nothing, which leaves the operator a held host with no place or message of the panic, and
/// an end that offers no kept text each fail it.
#[test]
fn a_kept_process_s_line_and_a_run_s_end_each_name_the_panic_the_process_kept() {
    child::run_through(alone, KEPT_CASE, Duration::from_secs(60), panicking);
}

/// A sink of standard error that raises the process's stop request at its first write, as a SIGTERM that
/// lands while the run's end drains its last line, and keeps what it is given.
struct Raising(Kept, bool);

impl Write for Raising {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !std::mem::replace(&mut self.1, true) {
            // SAFETY: raises one signal on the calling thread of this one-case child.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// A run of a lab host in a child whose stop request is raised by the write of the run's last line, inside
/// the run's end: the run returns its status, 1 at the assignment's read, and the line stands written.
fn termed() {
    one_case_child();
    let _locks = locking();
    let (files, state, config) = keyed_host("run-term");
    let (host, mut direct) = (Host::system(), Vec::new());
    let err = Kept::default();
    let handoffs = |_: usize| patient(io::sink(), Raising(err.clone(), false));
    let start = Start {
        host: &host,
        built: &simulated,
        identity: &|| Some(("i-0123456789abcdef0".to_owned(), BOOT.to_owned())),
        metadata: &Unread,
        cpus: &plan::recovery_cpus,
        mapped: &|config| mapped(&config.state),
        memory: &|| Ok(BUDGETS),
        entered: &|_, _, _, sample| seated(sample),
        posture: &|| UNCONTAINED,
        locks: Path::new(kestrike::bind::DEVICE_LOCKS),
        err: &mut direct,
        lines: &handoffs,
        rings: &|| Ok(()),
        gate: &|_| Ok(()),
    };
    let status = start.run(&words(&line(&config, "1", "none")));
    let lines = err.text();
    assert!(
        status == 1 && lines.starts_with(UNSTARTED),
        "{status}: {lines}"
    );
    removed([files, state]);
}

/// DRAINED, the stop guard: a stop request that lands while the run's end drains its last line ends no
/// process there, and the run returns its status behind the line ([`termed`]). A run that drops its guard
/// ahead of its end is ended by the signal there: its child is credited with nothing and fails the case.
/// The case does not read the guard's flag, which the run holds: a run that ignored the signal in its end
/// passes it as one that holds its guard does.
#[test]
fn a_stop_request_inside_the_run_s_end_ends_no_process_and_the_run_returns_its_status() {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, TERM_CASE, deadline, termed);
}

/// A lab word answered in a process that set no signal's action, with its standard error a regular file at
/// its soft size limit, ends with the word's own status and on no signal: the binary sets the write signals
/// ignored ahead of its lab line and of all lab words, so the write of the lab line and the write of
/// each word's usage fail as writes ([`unprotected`]). `launch` is one of those words. A child the signal ended
/// is credited with nothing and
/// fails the case, and so ends a child whose answer writes the lab line ahead of the signals' setting. The
/// child answers `run` and `reset` through the binary's entry and requires of each the status of a refused
/// command line. That status is also the entry's own for a command line it refuses, so it does not tell a
/// word that its module answered from one the entry refused: an entry that hands `run` to no module fails
/// here on the panic the child contains, which the process keeps only behind the word `run`, and one that
/// hands the lab module other words than the process's, or asks it under a wrong condition, fails the case
/// of the lab build's refusal, which reads the lines of each lab word in its full form. The
/// child's deadline runs from its start.
#[test]
fn a_lab_word_answered_under_a_file_size_limit_ends_with_its_status_and_not_on_a_signal() {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, UNPROTECTED_CASE, deadline, unprotected);
}

/// A command line that opens with none of the lab words, one with no word among them, ends with the
/// lab build's own refusal behind the lab line and with status 2 ([`unanswered`]): the default build's
/// refusal says that the build constructs no host gate, and a lab build's `run` constructs both gates. An
/// entry that answers nothing for such a command line, which leaves it to the default build's refusal,
/// fails the case, and so does one that answers the refusal only where a first word stands, one that reads
/// a lab word behind the first word, one that passes over a first word it cannot decode, one that decodes
/// such a word with loss and then takes a lab word at the start of what it decoded, one that panics on it,
/// one that writes the refusal ahead of the lab line or for a lab word
/// as well, one that hands a lab word to no module or hands its module less than the whole command line,
/// and one whose refusal, where its stream refuses the
/// line, panics or gives another status. An entry that decodes a first word with loss and compares the
/// whole of what it decoded answers the refusal as this entry does and passes. The child's deadline runs
/// from its start.
#[test]
fn a_command_line_that_opens_with_no_lab_word_ends_with_the_lab_build_s_refusal_and_status_2() {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, UNANSWERED_CASE, deadline, unanswered);
}

#[test]
fn a_failed_clean_up_keeps_the_end_of_an_incarnation_that_ran_and_ends_a_start_where_none_ran_failed()
 {
    let failed = || Err::<(), _>(io::Error::other("an entry stays"));
    for end in [End::Stopped, End::Failed, End::Held, End::Fault, End::Cycle] {
        for ran in [false, true] {
            assert_eq!(
                cleaned(end, ran, &Ok(())),
                end,
                "a clean-up that removed its files"
            );
        }
        assert_eq!(
            cleaned(end, true, &failed()),
            end,
            "an incarnation that ran keeps its end"
        );
    }
    assert_eq!(cleaned(End::Held, false, &failed()), End::Failed);
    assert_eq!(cleaned(End::Failed, false, &failed()), End::Failed);
    assert_eq!(
        cleaned(End::Cycle, false, &failed()),
        End::Cycle,
        "the reset is still owed"
    );
}

const LEFT_WORDS: &str = "this process ends and removes nothing more: this owner's next start proves the devices \
                          quiet or asks for a reboot of the host where it finds the mark of this boot, and goes \
                          on where it finds none";

/// Each end with no proven stop of a device, on a listed host.
#[test]
fn an_end_with_an_unproven_stop_leaves_its_files_and_the_mark_on_a_listed_host() {
    use ReleaseStage::{CallerStop, PayloadPool, PortStop, Undo};
    let ended = |body, stage, cause, ran: &[ReleaseStage]| {
        let ran = ran.to_vec();
        Some(Ended {
            body,
            release: Err(Held { stage, cause, ran }),
        })
    };
    let refused = || Err(StartError::CallerAttach("no controller".to_owned()));
    let stopped = |cycle| {
        Ok(Outcome::Ended {
            exit: Exit::Stopped,
            left: None,
            cycle,
            install: None,
            late: None,
        })
    };
    let unread = Err(StartError::Environment(EnvError::Init(-1)));
    let words = || Cause::Caller("its controller kept".to_owned());
    let state = || Cause::Port(PortError::State);
    let rows = [
        ("unwound", None, End::Left),
        (
            "the controller's stop",
            ended(refused(), CallerStop, words(), &[]),
            End::Failed,
        ),
        (
            "the card's stop",
            ended(refused(), PortStop, Cause::Unproven, &[CallerStop]),
            End::Failed,
        ),
        (
            "the probe",
            ended(refused(), PortStop, Cause::Unported, &[CallerStop]),
            End::Failed,
        ),
        (
            "the environment's initialization",
            ended(unread, PortStop, Cause::Unproven, &[]),
            End::Failed,
        ),
        (
            "the undo",
            ended(
                stopped(Cycle::Whole),
                Undo,
                state(),
                &[CallerStop, PortStop],
            ),
            End::Stopped,
        ),
        (
            "a pool behind a lost cycle",
            ended(
                stopped(Cycle::Unproven),
                PayloadPool,
                state(),
                &[CallerStop, PortStop],
            ),
            End::Cycle,
        ),
    ];
    let reset = "a device is left in reach of memory; no start follows until an operator has made the reset; ";
    for (what, bring_up, end) in rows {
        let unwinds = || std::panic::resume_unwind(Box::new("a stage's panic"));
        match left(true, || bring_up.unwrap_or_else(unwinds)) {
            Custody::Left(((ended, line), _)) => {
                assert_eq!(ended, end, "{what}: {line}");
                assert!(line.ends_with(LEFT_WORDS), "{what}: {line}");
                let resets = line.ends_with(&format!("{reset}{LEFT_WORDS}"));
                assert_eq!(resets, end == End::Cycle, "{what}: {line}");
            }
            _ => panic!("{what}: no end that leaves its files"),
        }
    }
    let lines = patient(io::sink(), io::sink()).expect("the handoffs");
    for files in [true, false] {
        let supervisor = Parked(Unproven::of(files, &lines.err));
        assert_eq!(
            supervisor.leaves(),
            files,
            "the library's line names the end"
        );
    }
}

const LEFT_CASE: &str = "run::tests::a_stop_that_is_not_proven_ends_the_process_with_its_files_and_the_mark_on_a_listed_host";

/// A sink whose reader takes each line behind a wait.
struct Slow(std::fs::File);

impl Write for Slow {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        std::thread::sleep(Duration::from_millis(300));
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// An owner's start on a listed host whose stop, named by `LEFT_ROW`, is not proven.
fn leaving() {
    one_case_child();
    let path = |name| PathBuf::from(std::env::var_os(name).expect("the case's directory"));
    let row = std::env::var("LEFT_ROW").expect("the case's row");
    let (state, pool) = (path("LEFT_STATE"), path("LEFT_POOL"));
    let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
    let err = io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .expect("standard error");
    let lines = Lines::over(io::sink(), Slow(std::fs::File::from(err)), 1).expect("the handoffs");
    let stop = LabStop::install().expect("the stop guard");
    let up = |lock: &mut OwnerLock| -> Custody<()> {
        let files = lock.held_memory(&pool).expect("the start's directory");
        std::fs::write(files.path().join("arena"), [7; 16]).expect("a file of the start");
        let unproven = Unproven::of(true, &lines.err);
        if row == "unread" {
            let (unread, full) = io::pipe().expect("a pipe");
            filled(&full);
            std::mem::forget((unread, swapped(full.as_fd(), io::stderr().as_fd())));
        }
        lines.say("the library's line");
        // SAFETY: raises one signal on the calling thread of this one-case child, whose guard stands.
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        assert!(
            stop.flag().load(Ordering::Acquire),
            "the stop request stands"
        );
        match row.as_str() {
            "late" => {
                files.clear_released().expect("the files' removal");
                return Custody::Released(());
            }
            "controller" => unproven.hold("the controller's stop stayed unproven"),
            "twice" => {
                let second = unproven.clone();
                std::thread::spawn(move || Parked(second).contain());
                Parked(unproven).contain();
            }
            _ => Parked(unproven).contain(),
        }
        unreachable!("the process has ended")
    };
    let ended = guarded(&mut lock, Some(BOOT), true, up);
    assert!(
        matches!(ended, Ok((Custody::Released(()), None))),
        "the owner's thread removed its files and lifted the mark"
    );
    let late = Unproven::of(true, &lines.err);
    std::thread::spawn(move || Parked(late).contain());
    loop {
        std::thread::park();
    }
}

/// The card's stop, by the supervisor's containment, and the controller's stop, by the tenure's own hold, on a listed host.
#[test]
fn a_stop_that_is_not_proven_ends_the_process_with_its_files_and_the_mark_on_a_listed_host() {
    if child::is_child(LEFT_CASE) {
        return leaving();
    }
    let card = "a stop of the dataplane stayed unproven or passed its deadline";
    let rows = [
        ("late", Some(card), None),
        ("card", Some(card), Some(BOOT)),
        ("twice", Some(card), Some(BOOT)),
        (
            "controller",
            Some("the controller's stop stayed unproven"),
            Some(BOOT),
        ),
        ("unread", None, Some(BOOT)),
    ];
    for (row, why, marked) in rows {
        let (files, state, _) = lab_host(&format!("run-left-{row}"), None);
        let env = [
            ("LEFT_ROW", std::ffi::OsStr::new(row)),
            ("LEFT_STATE", state.as_os_str()),
            ("LEFT_POOL", files.as_os_str()),
        ];
        let started = ExactChild::spawn_through(alone, LEFT_CASE, &env).expect("the child");
        let outcome = started.finish(Instant::now() + Duration::from_secs(60));
        let child::Outcome::Failed { status, stderr, .. } = &outcome else {
            panic!("{row}: {outcome:?}");
        };
        assert_eq!(status.code(), Some(13), "{row}: {outcome:?}");
        if let Some(why) = why {
            let last = [
                "kestrike-owner: run: the library's line".to_owned(),
                format!("kestrike-owner: run: {why}; {LEFT_WORDS}"),
            ];
            let first = stderr.windows(2).any(|lines| lines == last);
            assert!(first, "{row}: {stderr:#?}");
        }
        let _locks = locking();
        let lock = OwnerLock::acquire(&state).expect("the ended owner's lock");
        let mark = std::fs::read_to_string(state.join(MARK)).ok();
        assert_eq!(mark.as_deref(), marked, "{row}: the mark");
        let standing = lock.held_standing(&files).expect("the owner's files");
        assert_eq!(
            standing.held.files,
            u64::from(marked.is_some()),
            "{row}: {standing}"
        );
        drop(lock);
        removed([files, state]);
    }
}

const HANDLER_CASE: &str = "run::tests::no_exit_handler_runs_behind_a_device_that_was_left_and_each_runs_behind_a_proven_end";
const HANDLER_RAN: &str = "an exit handler ran";

/// A run's end in a process whose exit handler says that it ran.
fn handled() {
    extern "C" fn says() {
        let _ = writeln!(std::fs::File::from(stderr()), "{HANDLER_RAN}");
    }
    fn stderr() -> OwnedFd {
        io::stderr()
            .as_fd()
            .try_clone_to_owned()
            .expect("standard error")
    }
    one_case_child();
    // SAFETY: `says` is a function of the process and unwinds nowhere on an open standard error.
    assert_eq!(unsafe { libc::atexit(says) }, 0);
    let path = |name| PathBuf::from(std::env::var_os(name).expect("the case's directory"));
    let (state, pool) = (path("LEFT_STATE"), path("LEFT_POOL"));
    let leaves = std::env::var("LEFT_ROW").expect("the case's row") == "left";
    let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
    let lines = Lines::over(io::sink(), std::fs::File::from(stderr()), 1).expect("the handoffs");
    let ended = guarded(&mut lock, Some(BOOT), true, |lock| {
        let files = lock.held_memory(&pool).expect("the start's directory");
        std::fs::write(files.path().join("arena"), [7; 16]).expect("a file of the start");
        match leaves {
            true => left(true, || {
                std::panic::resume_unwind(Box::new("a stage's panic"))
            }),
            false => Custody::Released(((End::Held, "a proven end".to_owned()), false)),
        }
    });
    std::process::exit(over(settled(ended, lock), lines).into())
}

/// An exit handler of the native library's could close the device that the end left, or give its memory back.
#[test]
fn no_exit_handler_runs_behind_a_device_that_was_left_and_each_runs_behind_a_proven_end() {
    if child::is_child(HANDLER_CASE) {
        return handled();
    }
    for (row, status, words) in [("left", 13, LEFT_WORDS), ("proven", 4, "run: a proven end")] {
        let (files, state, _) = lab_host(&format!("run-handler-{row}"), None);
        let env = [
            ("LEFT_ROW", std::ffi::OsStr::new(row)),
            ("LEFT_STATE", state.as_os_str()),
            ("LEFT_POOL", files.as_os_str()),
        ];
        let started = ExactChild::spawn_through(alone, HANDLER_CASE, &env).expect("the child");
        let outcome = started.finish(Instant::now() + Duration::from_secs(60));
        let child::Outcome::Failed {
            status: ended,
            stderr,
            ..
        } = &outcome
        else {
            panic!("{row}: {outcome:?}");
        };
        assert_eq!(ended.code(), Some(status), "{row}: {outcome:?}");
        let said = stderr.iter().any(|line| line.ends_with(words));
        assert!(said, "{row}: the run's line: {stderr:#?}");
        let ran = stderr.iter().any(|line| line == HANDLER_RAN);
        assert_eq!(ran, row == "proven", "{row}: {stderr:#?}");
        assert_eq!(state.join(MARK).exists(), row == "left", "{row}");
        removed([files, state]);
    }
}

/// The case whose child contains a panic on one owner's thread and reads the kept panic on another's.
const NEIGHBOUR_CASE: &str =
    "run::tests::an_owner_s_contained_panic_leaves_its_neighbour_s_cycle_whole";

/// Two threads as two owners of one process: the first contains a panic, and the second ends its cycle whole.
fn neighbours() {
    one_case_child();
    quiet_panics();
    let own = panic_note::mark(0);
    let beside = panic_note::mark(1);
    let struck = std::thread::spawn(|| {
        panic_note::adopt(Some(0));
        std::panic::catch_unwind(|| panic!("owner 0's poll failed")).is_err()
    });
    assert!(struck.join().expect("the panic is contained"));
    assert!(
        kept_panic().is_some() && own.struck(),
        "premise: the process kept the panic, and owner 0's own count reads it"
    );
    let beside = std::thread::spawn(move || {
        panic_note::adopt(Some(1));
        Cycle::read(None, Some(None), &Exit::Stopped, None, beside.struck())
    });
    let cycle = beside.join().expect("the neighbour's end");
    drop(std::panic::take_hook());
    assert!(
        matches!(cycle, Cycle::Whole),
        "owner 1's own thread struck no panic, and its end reads {cycle:?}"
    );
}

#[test]
fn an_owner_s_contained_panic_leaves_its_neighbour_s_cycle_whole() {
    child::run_through(alone, NEIGHBOUR_CASE, Duration::from_secs(60), neighbours);
}

const POSED_CASE: &str = "run::tests::a_listed_start_that_ends_by_a_kill_leaves_its_files_and_the_mark_where_no_iommu_contains_its_devices";

const POSED: [(&str, DmaObserved, bool); 4] = [
    ("contained", CONTAINED, true),
    ("contained-unproven", CONTAINED, true),
    ("uncontained", UNCONTAINED, false),
    ("unread", UNREAD, false),
];

fn posing() {
    one_case_child();
    let path = |name| PathBuf::from(std::env::var_os(name).expect("the case's directory"));
    let row = std::env::var("POSED_ROW").expect("the case's row");
    let (_, observed, _) = POSED
        .into_iter()
        .find(|(name, ..)| *name == row)
        .expect("a row");
    let (state, pool) = (path("POSED_STATE"), path("POSED_POOL"));
    let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
    let lines = patient(io::sink(), io::sink()).expect("the handoffs");
    let up = |_: &mut OwnerLock, files: Option<Arc<HeldStart>>| {
        if let Some(files) = files.as_deref() {
            let made = files.directory().expect("the start's directory");
            std::fs::write(made.path().join("arena"), [7; 16]).expect("a file of the start");
        }
        let unproven = Unproven::of(files.is_some(), &lines.err);
        let said = match row.as_str() {
            "contained-unproven" => {
                let (said, saying) = io::pipe().expect("a pipe");
                let _said = swapped(saying.as_fd(), io::stderr().as_fd());
                std::thread::spawn(move || Parked(unproven).contain());
                let mut line = String::new();
                let read = io::BufReader::new(&said).read_line(&mut line);
                read.expect("the kept process's line");
                line.trim_end().to_owned()
            }
            _ => "under the mark's rule".to_owned(),
        };
        child::report(&said);
        loop {
            std::thread::park();
        }
    };
    let listed = observed.listed(DmaPolicy {
        allow_no_iommu: true,
    });
    let _ = held_under(&mut lock, Some(BOOT), listed, &pool, up);
}

#[test]
fn a_listed_start_that_ends_by_a_kill_leaves_its_files_and_the_mark_where_no_iommu_contains_its_devices()
 {
    if child::is_child(POSED_CASE) {
        return posing();
    }
    let refused = "kestrike-owner: run: cell-unstopped holds this boot's id: a process may have taken this \
                   state directory's device in this boot, and no proof of a quiet controller lifts the mark: \
                   the mapped device entry carries no mark of the instance its bind bound";
    let refused = format!("{PLACED}{refused}");
    let reboot = "; reboot the host before the next start\n";
    for (row, observed, contained) in POSED {
        let (files, state, config) = keyed_host(&format!("run-posed-{row}"));
        let pool = format!("hugepages={}\n", files.display());
        let config = changed(&config, "listed.conf", "no_iommu=0\n", "no_iommu=1\n");
        let config = changed(&config, "posed.conf", "hugepages=/dev/hugepages\n", &pool);
        let env = [
            ("POSED_ROW", std::ffi::OsStr::new(row)),
            ("POSED_STATE", state.as_os_str()),
            ("POSED_POOL", files.as_os_str()),
        ];
        let mut killed = ExactChild::spawn_through(alone, POSED_CASE, &env).expect("the child");
        let said = killed.next_report(Instant::now() + Duration::from_secs(60));
        let outcome = killed.kill();
        assert!(
            matches!(
                outcome,
                child::Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            ),
            "{row}: the start runs until its kill: {outcome:?}"
        );
        let custody = "kestrike-owner: run: a stop of the dataplane stayed unproven or passed its deadline; \
                       the process keeps its custody: the host's IOMMU contains its devices, so end the \
                       process";
        let expected = match row {
            "contained-unproven" => custody,
            _ => "under the mark's rule",
        };
        assert_eq!(said.as_deref(), Some(expected), "{row}: {outcome:?}");

        let _locks = locking();
        let mark = || std::fs::read_to_string(state.join(MARK)).ok();
        let standing = || {
            let lock = OwnerLock::acquire(&state).expect("the ended owner's lock");
            let standing = lock.held_standing(&files).expect("the owner's files");
            standing.held.files
        };
        let left = match contained {
            true => (None, 0),
            false => (Some(BOOT.to_owned()), 1),
        };
        assert_eq!((mark(), standing()), left, "{row}: behind the kill");

        let next = |boot| {
            let ran = ran_on(&line(&config, "2", "none"), boot, observed);
            assert_eq!(
                ran.postures,
                u32::from(ran.status != 10),
                "{row}: {}",
                ran.err
            );
            (ran.status, ran.err)
        };
        let (status, lines) = next(Some(BOOT));
        match contained {
            true => assert!(
                status == 1 && placed_unstarted(&lines),
                "{row}: the next start goes on: {status}: {lines}"
            ),
            false => assert!(
                status == 10 && lines.starts_with(&refused) && lines.ends_with(reboot),
                "{row}: {status}: {lines}"
            ),
        }
        assert_eq!((mark(), standing()), left, "{row}: behind the next start");

        std::fs::write(state.join(MARK), BOOT).expect("a mark that another build left");
        let (status, lines) = next(Some(BOOT));
        assert!(
            status == 10 && lines.starts_with(&refused) && lines.ends_with(reboot),
            "{row}: {status}: {lines}"
        );
        std::fs::remove_file(state.join(MARK)).expect("the mark's removal");

        let unread = match contained {
            true => {
                "the host's instance and boot cannot be read, so the mappings are held to no boot"
            }
            false => {
                "the host's boot id cannot be read, so no mark of the boot is laid, and this host may run \
                 without an IOMMU"
            }
        };
        let (status, lines) = next(None);
        assert!(
            status == 1 && lines.contains(unread),
            "{row}: {status}: {lines}"
        );
        removed([files, state]);
    }
}

#[test]
fn a_run_of_two_owners_relays_each_owner_s_statuses_and_names_a_range_whose_last_status_the_pipe_did_not_take()
 {
    use kestrike::bind::supervise::frames::{Next, Relayed, next, pipe};
    use kestrike::failover::records::VolumeId;
    use kestrike::failover::report::Phase;
    use kestrike::host::gone::Named;
    use kestrike::host::link::{Status, StatusCell};
    use kestrike::net::ownership::Shard;

    let named =
        [(1, "vol-0123456789abcd20"), (2, "vol-0123456789abcd21")].map(|(shard, range)| Named {
            shard: Shard::new(shard).expect("a shard"),
            volume: VolumeId::new(range).expect("a range's name"),
            process: Incarnation::new(3).expect("an incarnation"),
        });
    let status = |named: Named| {
        let run = (1, Incarnation::new(5).expect("an incarnation"));
        Status::idle(named.shard, named.volume, run, Phase::Starting)
    };
    let ran = |status_pipe: Option<&std::fs::File>| {
        let cells = [StatusCell::default(), StatusCell::default()];
        let owners: Vec<Relayed<'_>> = (cells.iter().zip(named))
            .map(|(cell, named)| Relayed { cell, named })
            .collect();
        let err = Kept::default();
        let lines = patient(io::sink(), err.clone()).expect("the handoffs");
        let ran = relayed(&owners, status_pipe, &lines.err, || {
            for (cell, named) in cells.iter().zip(named) {
                while !cell.publish(status(named)) {}
            }
            7
        });
        assert_eq!(ran, 7, "the run's own value");
        lines.finish();
        err.text()
    };
    let (mut reader, writer) = pipe().expect("a status pipe");
    let writer = std::fs::File::from(writer);
    assert_eq!(ran(Some(&writer)), "");
    let frames = [next(&mut reader), next(&mut reader)];
    let wanted = named.map(|named| Next::Frame(Ok(Box::new(status(named)))));
    assert_eq!(frames, wanted);
    assert_eq!(ran(None), "", "a run with no status pipe relays nothing");
    drop(reader);
    let named_both = |said: &String| {
        named.iter().enumerate().all(|(owner, named)| {
            let range = named.volume.as_str();
            said.contains(&format!(
                "kestrike-owner: run: owner {owner}: the status pipe did not take the last status of range \
                 {range}: "
            ))
        })
    };
    let said = (0..200).map(|_| ran(Some(&writer))).find(named_both);
    assert_eq!(said.expect("both ranges named").lines().count(), 2);
}

/// The length in bytes of the lexeme that opens `rest`, and whether it is a token of the code: white space
/// and a comment are none. A string or a character literal is one lexeme with its quotes, a raw string with
/// its prefix and its hashes, a word runs to the first character that is neither a letter, a digit nor an
/// underscore, `::` is one lexeme, and every other character stands alone, a lifetime's tick among them.
fn lexeme(rest: &str) -> (usize, bool) {
    let first = rest.chars().next().expect("a text that is not empty");
    let word = |read: char| read.is_alphanumeric() || read == '_';
    // The end of a literal whose body opens at `from`: behind the first `quote` that no backslash escapes.
    let cooked = |from: usize, quote: char| {
        let mut escaped = false;
        for (at, read) in rest[from..].char_indices() {
            match read {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                _ if read == quote => return from + at + 1,
                _ => {}
            }
        }
        panic!("a literal is not closed");
    };
    if first.is_whitespace() {
        return (first.len_utf8(), false);
    }
    if rest.starts_with("//") {
        return (rest.find('\n').unwrap_or(rest.len()), false);
    }
    if rest.starts_with("/*") {
        // Block comments nest.
        let (bytes, mut depth, mut at) = (rest.as_bytes(), 0_usize, 0);
        loop {
            match bytes.get(at..at + 2) {
                Some(b"/*") => (depth, at) = (depth + 1, at + 2),
                Some(b"*/") if depth == 1 => return (at + 2, false),
                Some(b"*/") => (depth, at) = (depth - 1, at + 2),
                Some(_) => at += 1,
                None => panic!("a block comment is not closed"),
            }
        }
    }
    if first == '"' {
        return (cooked(1, '"'), true);
    }
    if first == '\'' {
        let mut behind = rest[1..].chars();
        return match (behind.next(), behind.next()) {
            (Some('\\'), _) => (cooked(1, '\''), true),
            (Some(one), Some('\'')) => (one.len_utf8() + 2, true),
            _ => (1, true),
        };
    }
    if !word(first) {
        let pair = rest.starts_with("::");
        return (if pair { 2 } else { first.len_utf8() }, true);
    }
    let end = rest.find(|read| !word(read)).unwrap_or(rest.len());
    let hashes = rest[end..].bytes().take_while(|byte| *byte == b'#').count();
    let body = end + hashes + 1;
    if matches!(&rest[..end], "r" | "br" | "cr") && rest[end + hashes..].starts_with('"') {
        let close = format!("\"{}", "#".repeat(hashes));
        let closed = rest[body..].find(&close).expect("a raw string is closed");
        return (body + closed + close.len(), true);
    }
    (end, true)
}

/// The code of `source` as tokens ([`lexeme`]), with no token for a comma that stands directly ahead of a
/// closing bracket, since the code reads the same with that comma and without it. A name in a comment gives
/// no token, and a name inside a literal is a part of that literal's token, so a name counts here only
/// where the compiler reads it as one.
fn tokens(source: &str) -> Vec<&str> {
    let (mut tokens, mut rest) = (Vec::new(), source);
    while !rest.is_empty() {
        let (len, token) = lexeme(rest);
        let read = &rest[..len];
        if matches!(read, ")" | "]" | "}") && tokens.last() == Some(&",") {
            tokens.pop();
        }
        if token {
            tokens.push(read);
        }
        rest = &rest[len..];
    }
    tokens
}

/// How often the code `run`, read as tokens, stands in `code`, token for token.
fn stands(code: &[&str], run: &str) -> usize {
    let run = tokens(run);
    code.windows(run.len()).filter(|held| *held == run).count()
}

/// Each Rust source of the owner binary that is no file of its cases, by its path under the binary's
/// directory, with its text, as the package's directory holds them when the case runs.
fn production_sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/bin/kestrike-owner");
    let (mut dirs, mut sources) = (vec![root.clone()], Vec::new());
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("a directory of the binary's sources") {
            let path = entry.expect("an entry of the directory").path();
            let below = path.strip_prefix(&root).expect("a path under the root");
            let name = below.to_str().expect("a path of text").to_owned();
            if path.is_dir() {
                dirs.push(path);
            } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
                let text = std::fs::read_to_string(&path).expect("the source's text");
                sources.push((name, text));
            }
        }
    }
    sources
}

/// The statement by which a start says which clock source it loaded: the line of each of the two words.
const SAID: &str = "lines.say(match config.clock { \
                    ClockSource::Segment => \"the clock source this start loaded: segment\", \
                    ClockSource::Fixture => \"the clock source this start loaded: fixture\" });";

/// The start's call of the function that builds the two clocks, from the statement that names its paths to
/// the arm that keeps its result: the paths are the reader's two defaults, the first argument is the
/// configuration's word itself, and the contract is the plan's.
const CALL: &str = "let paths = (Path::new(DEFAULT_SEGMENT), Path::new(DEFAULT_MARKER)); \
                    let clocks = match clocks(config.clock, paths, &plan::CLOCK, stop.flag()) { \
                    Ok(clocks) => clocks,";

/// The function's arm for the word `segment`: the reader that opens with no wait is the restart's, the one
/// that opens through the wait is the attachment's, and between them and the pair stands the one reading of
/// the restart's reader that is let go.
const SEGMENT_ARM: &str = "ClockSource::Segment => { \
    let mut restart = SegmentV2::open(segment, marker, contract.scale, attempts, bracket_ns)?; \
    let attachment = SegmentV2::open_waiting(segment, marker, contract.scale, attempts, bracket_ns, WAIT, \
    || stop.load(Ordering::Acquire), contract.max_uncertainty_ns)?; \
    let _ = restart.read(); \
    Clocks { restart: Box::new(restart), attachment: Box::new(attachment) } }";

/// A start says which clock source it loaded, by one line on standard error that holds the word `segment`
/// or `fixture` and nothing of the file or of a clock, and says it directly ahead of the call that builds its
/// two clocks, so ahead of the wait that the call can hold under `segment`. The lines of a run then name the
/// source that the process loaded, whatever its file holds later. The case holds the statement, with the
/// line of each word written out, and its place as the code of the start's file: no case starts an owner
/// under `segment`, whose start opens the host's own segment and marker device. A start that says `fixture`
/// under both words and a start that says nothing each fail it. Under `fixture` the line itself stands in
/// each run of this module that passes its place ([`UNSTARTED`]).
#[test]
fn a_start_says_which_clock_source_it_loaded_directly_ahead_of_the_call_that_builds_its_clocks() {
    let start = tokens(include_str!("start.rs"));
    let said = stands(&start, SAID);
    assert_eq!(said, 1, "the statement of the start's line: {SAID}");
    let placed = stands(&start, &format!("{SAID} {CALL}"));
    assert_eq!(placed, 1, "the statement stands directly ahead of the call");
}

/// The two places of an incarnation that read a physical clock, the judgment of a planned restart's next
/// start and the volume's attachment, take theirs from the one function that builds both by the
/// configuration's word. The case holds each link as code, read as tokens, so a name in a comment or in a
/// string holds nothing. The start imports the function from its file and calls it once, with the
/// configuration's word itself as the first argument, the reader's two default paths and the plan's
/// contract, keeps the result under the name `clocks`, binds that name nowhere else and hands it to the
/// incarnation's parts. The incarnation takes the name from its parts, binds it nowhere else and gives
/// `clocks.restart` to the restart's judgment and `clocks.attachment` to the attachment, each directly.
/// In the function the reader that `SegmentV2::open` returns is the field `restart`, the one that
/// `SegmentV2::open_waiting` returns is the field `attachment`, and one `restart.read()` stands between
/// them and the pair. No other source of the binary names the fixture's constructor or the segment's
/// reader, by whose name every constructor of that reader is reached. A helper in another file that built
/// a provider for itself, a wrapper around the word that the start passes, a call between a provider and
/// its place, and the two readers exchanged in the function each fail it.
#[test]
fn both_places_that_read_a_clock_take_it_from_the_one_function_and_the_start_passes_the_configured_word()
 {
    // The reader's own rule, which the case rests on: a comment gives no token, a literal is one token.
    let read = tokens("a::b(\"lab_clock\", 'c', r#\"x\"#,) // lab_clock\n/* SegmentV2 */ &'l d");
    let whole = [
        "a",
        "::",
        "b",
        "(",
        "\"lab_clock\"",
        ",",
        "'c'",
        ",",
        "r#\"x\"#",
        ")",
        "&",
        "'",
        "l",
        "d",
    ];
    assert_eq!(read, whole);

    let sources = production_sources();
    let code = |name: &str| {
        let found = sources.iter().find(|(file, _)| file == name);
        let (_, text) = found.unwrap_or_else(|| panic!("{name} is no source of the binary"));
        tokens(text)
    };
    let (start, tenure, clock) = (
        code("run/start.rs"),
        code("run/tenure.rs"),
        code("run/clock.rs"),
    );
    let held = [
        ("run/start.rs", &start, "use super::clock::clocks;", 1),
        (
            "run/start.rs",
            &start,
            "use kestrike::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT};",
            1,
        ),
        (
            "run/start.rs",
            &start,
            "use kestrike::host::plan::{self, Plan};",
            1,
        ),
        ("run/start.rs", &start, CALL, 1),
        ("run/start.rs", &start, "clocks(", 1),
        ("run/start.rs", &start, "storage, clocks, cpus,", 1),
        ("run/start.rs", &start, "clocks", 6),
        ("run/tenure.rs", &tenure, "use super::clock::Clocks;", 1),
        ("run/tenure.rs", &tenure, "pub(crate) clocks: Clocks,", 1),
        ("run/tenure.rs", &tenure, "storage, clocks, cpus,", 1),
        (
            "run/tenure.rs",
            &tenure,
            "Hosted::read_at_once(clocks.restart,",
            1,
        ),
        (
            "run/tenure.rs",
            &tenure,
            "attachment: Attachment { storage, clock: clocks.attachment,",
            1,
        ),
        ("run/tenure.rs", &tenure, "clocks", 4),
        ("run/clock.rs", &clock, SEGMENT_ARM, 1),
        ("run/clock.rs", &clock, "SegmentV2::open(", 1),
        ("run/clock.rs", &clock, "SegmentV2::open_waiting(", 1),
        ("run/clock.rs", &clock, "restart.read()", 1),
    ];
    for (file, code, run, times) in held {
        assert_eq!(stands(code, run), times, "{file}: `{run}`");
    }
    for (file, text) in &sources {
        let code = tokens(text);
        for name in ["lab_clock", "SegmentV2"] {
            let names = code.contains(&name);
            assert!(file == "run/clock.rs" || !names, "{file} names {name}");
        }
    }
}

/// The bytes of a protocol v2 segment of the bounded-clock daemon, 80 bytes, little-endian: the magic number,
/// at 8 the segment's size, at 12 the layout version 2, at 14 the generation 2, an even one above zero, and at
/// 68, in the body, the clock status 3, disrupted. Every other byte is zero.
fn disrupted_segment() -> [u8; 80] {
    let mut segment = [0_u8; 80];
    segment[..8].copy_from_slice(&[0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43]);
    segment[8..12].copy_from_slice(&80_u32.to_le_bytes());
    segment[12..14].copy_from_slice(&2_u16.to_le_bytes());
    segment[14..16].copy_from_slice(&2_u16.to_le_bytes());
    segment[68..72].copy_from_slice(&3_i32.to_le_bytes());
    segment
}

/// One reading of each provider that the function builds for `source` over the two paths, under the plan's
/// contract and a stop flag that stays unset: the restart's, then the attachment's.
fn read_under(source: ClockSource, segment: &Path, marker: &Path) -> (Reading, Reading) {
    let stop = AtomicBool::new(false);
    let made = clocks(source, (segment, marker), &plan::CLOCK, &stop);
    let Clocks {
        mut restart,
        mut attachment,
    } = made.expect("a reader on an admitted target with admitted settings");
    (restart.read(), attachment.read())
}

/// Both providers follow the configuration's word. The segment is a file the case writes, whose status reads
/// disrupted, and the marker's path names no file. Both names stand in a directory that this case made for
/// itself by one exclusive `mkdir`, so the file the case writes and removes is its own. Under `fixture` each
/// provider reads the fixture's
/// interval, 2023-11-14T22:13:20Z and two milliseconds behind it, trusted, whatever the segment holds.
/// Under `segment` each is a reader of the case's file and reads untrusted as disrupted, the verdict a
/// reader gives on the status ahead of the marker, the instants and the writer. A function that kept the
/// fixture for either place under `segment`, or that exchanged the two words, reads otherwise in one of
/// the four readings. On AArch64 the attachment reader's wait over a segment that nobody writes ends
/// behind one second.
#[test]
fn both_clocks_of_an_owner_follow_its_configuration_s_word() {
    let dir = state_dir("clock-disrupted");
    let (segment, marker) = (dir.join("segment"), dir.join("marker"));
    std::fs::File::create_new(&segment)
        .and_then(|mut file| file.write_all(&disrupted_segment()))
        .expect("the case's segment");
    let fixture = read_under(ClockSource::Fixture, &segment, &marker);
    let (restart, attachment) = read_under(ClockSource::Segment, &segment, &marker);
    std::fs::remove_dir_all(&dir).expect("the case's directory is removed");
    let fixed = Reading {
        earliest: 1_700_000_000_000_000_000,
        latest: 1_700_000_000_002_000_000,
        trust: Trust::Trusted,
    };
    assert_eq!(fixture, (fixed, fixed), "under `fixture`");
    let disrupted = Trust::Untrusted(Untrusted::Disrupted);
    assert_eq!(
        (restart.trust, attachment.trust),
        (disrupted, disrupted),
        "under `segment`"
    );
}

/// No fixture stands in for a missing segment. Under `segment`, over a segment path and a marker path that
/// name no file, both providers are readers of that path, and each reads untrusted as missing. What follows
/// from such a reading is not this function's and no case's here: the construction succeeds, a warm load
/// judges its own reading by its own checks, a fill that is published under an untrusted reading takes an
/// absent pair, and the restart's judgment takes a reading of its own. The two names stand in a directory
/// that this case made for itself by one exclusive `mkdir`, and nothing creates them: the directory's
/// removal at the case's end takes an empty directory alone. A function that fell back to the lab clock
/// where the segment does not open would read trusted here.
#[test]
fn a_missing_segment_leaves_both_clocks_its_readers_and_the_fixture_stands_in_for_neither() {
    let dir = state_dir("clock-missing");
    let (segment, marker) = (dir.join("segment"), dir.join("marker"));
    let (restart, attachment) = read_under(ClockSource::Segment, &segment, &marker);
    let missing = Trust::Untrusted(Untrusted::Missing);
    assert_eq!((restart.trust, attachment.trust), (missing, missing));
    std::fs::remove_dir(&dir).expect("the case's directory holds no entry and is removed");
}

/// The volume of the cases of the list.
fn listed_volume() -> VolumeId {
    VolumeId::new("vol-0123456789abcdef0").expect("a volume ID")
}

/// The configuration of a lab host's file as `edit` changes its text, as the loader reads it.
fn edited(row: &str, edit: impl Fn(&str) -> String) -> Result<Config, String> {
    let (files, state, config) = lab_host(row, None);
    let text = std::fs::read_to_string(&config).expect("the configuration's text");
    let path = config.with_file_name("listed.conf");
    private(&path, &edit(&text));
    let loaded = Config::load(&path).map_err(|refused| format!("{refused:?}"));
    removed([files, state]);
    loaded
}

/// The configuration of a lab host's file with `lines` behind it, as the loader reads it.
fn with_lines(row: &str, lines: &str) -> Result<Config, String> {
    edited(row, |text| format!("{text}{lines}"))
}

/// FILE-CHOOSES and FILE-DEADLINE: a file that names a region chooses the provider's list of that region with
/// the file's own listing deadline, here the 6,000 us of the lab host's file, and the client's settings hold
/// that region's EC2 host, that deadline and EC2's body cap. A file without the key chooses the configured
/// listing. A program that read the configured listing under a region fails the first comparison, and one
/// that built its client with the service's own deadline
/// fails the settings. Each form of a region that the loader admits builds the client's settings, so the two
/// rules of a region's form hold one form.
#[test]
fn a_file_s_region_chooses_the_provider_s_list_under_the_file_s_deadline() {
    let named = with_lines("listed-named", "region=eu-west-1\n");
    let chosen = named.as_ref().map(Chosen::of);
    let provider = Chosen::Provider {
        region: "eu-west-1",
        deadline_us: 6_000,
    };
    assert_eq!(chosen, Ok(provider));
    let settings = service("eu-west-1", 6_000).expect("the client's settings");
    assert_eq!(settings.host(), "ec2.eu-west-1.amazonaws.com");
    let shown = format!("{settings:?}");
    for held in ["name: \"ec2\"", "deadline: 6ms", "body_cap: 4194304"] {
        assert!(shown.contains(held), "{held}: {shown}");
    }
    assert_eq!(
        provider.to_string(),
        "the list of the volume's attachments is the provider's, asked of ec2.eu-west-1.amazonaws.com with \
         each call under listing_deadline_us=6000"
    );
    let bare = with_lines("listed-bare", "").expect("the file with no region");
    assert_eq!(Chosen::of(&bare), Chosen::Configured(&bare));
    let longest = "a".repeat(32);
    for region in ["a", "us-gov-east-1", longest.as_str()] {
        let loaded = with_lines("listed-forms", &format!("region={region}\n"));
        let loaded = loaded.expect("a region in the loader's form");
        assert!(
            service(loaded.region.as_deref().expect("the region"), 6_000).is_some(),
            "the client takes {region}"
        );
    }
}

/// The layout of the first records in the cases of a start's first writes.
const FIRST: Layout = Layout {
    units: 64,
    slots: 3,
    slot_units: 3,
    entries: 64,
};

/// One call of a start's step of its first writes under `config` for the host whose verified assignment
/// names `verified`, over `mappings` and their volume: what the step returned and the lines it offered.
fn first_written(
    lock: &OwnerLock,
    mappings: &Mappings,
    (config, verified): (&Config, &str),
) -> (Result<(), String>, String) {
    let mapped = mappings.nvme.as_ref().expect("the mappings' volume");
    let volume = VolumeId::new(&mapped.volume).expect("the volume's name");
    let verified = InstanceId::new(verified).expect("an instance");
    let (out, err) = (Kept::default(), Kept::default());
    let lines = patient(out, err.clone()).expect("the handoffs");
    let ended = first_writes(lock, mappings, (&volume, FIRST), (config, verified), &lines);
    lines.finish();
    (ended, err.text())
}

/// The two records of a first start in `state`, each as its file's bytes.
fn first_two(state: &Path) -> [Option<Vec<u8>>; 2] {
    let store = state.join("soak-store");
    let read = |name: &str| std::fs::read(store.join(name)).ok();
    [read("shard-1"), read("volume-vol-0123456789abcdef0")]
}

/// A start without a region says which list it reads and that the run is no evidence of what a provider
/// reports, and it offers that line ahead of its first write of the failover store. Over mappings whose
/// first records the serving gate refuses, the step of a start's first writes offers the line and leaves no
/// store, which a start that said the line behind its records fails; over the host's own mappings it
/// offers the line and makes the two records. The start of several owners offers the line ahead of the
/// open of the ranges' store, by the order of its source. The configured listing then answers each read
/// with the file's own attachment and asks nobody.
#[test]
fn a_start_without_a_region_says_ahead_of_its_first_records_that_the_run_is_no_evidence_of_a_provider()
 {
    let bare = with_lines("listed-said", "").expect("the file with no region");
    let said = "the list of the volume's attachments is the configured one, the file's own attachment \
                i-0123456789abcdef0, and no provider is asked: this run is no evidence of what a provider \
                reports";
    assert_eq!(Chosen::of(&bare).to_string(), said);
    let own = Ok(vec!["i-0123456789abcdef0".to_owned()]);
    let mut list = plane(&bare, listed_volume());
    assert_eq!(list.attachments(&listed_volume()), own);
    assert_eq!(list.attachments(&listed_volume()), own);

    let _locks = locking();
    let (files, state, _) = lab_host("listed-said-first", None);
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    let held = lock.mappings().expect("the mappings");
    let drive = Mappings {
        nvme: Some(mapping(DeviceKind::Nvme, 0xcd01)),
        ..held.clone()
    };
    let line = format!("kestrike-owner: run: {said}\n");
    let (ended, lines) = first_written(&lock, &drive, (&bare, INSTANCE));
    let refused = ended.expect_err("the serving gate refuses the drive");
    let gate = "the mappings record kind nvme on reach Instance, ";
    assert!(refused.starts_with(gate), "{refused}");
    assert_eq!(
        lines, line,
        "the line is offered ahead of the refused write"
    );
    assert!(!state.join("soak-store").exists(), "no store stands");
    let (ended, lines) = first_written(&lock, &held, (&bare, INSTANCE));
    assert_eq!((ended, lines), (Ok(()), line));
    let made = first_two(&state);
    assert!(made.iter().all(Option::is_some), "{made:?}");
    drop(lock);
    removed([files, state]);

    let at = |code: &[&str], run: &str| {
        let run = tokens(run);
        let found = code.windows(run.len()).position(|held| *held == run);
        found.unwrap_or_else(|| panic!("{run:?} stands in the source"))
    };
    let ranges = tokens(include_str!("ranges.rs"));
    let (said, first) = (
        "said(err, listed::Chosen::of(&first.config));",
        "LabRangesStore::open(ready.lock(), count)",
    );
    assert_eq!(stands(&ranges, said), 1);
    assert!(at(&ranges, said) < at(&ranges, first));
}

/// FILE-CHOOSES, no list in the other's place: a region that the client's own rule refuses, which no loaded
/// file holds, builds no client, and each read is then `Unlisted`. A program that fell back to the configured
/// listing would answer with the file's attachment here. The case sends no request: no client stands.
#[test]
fn a_region_the_client_refuses_reads_no_list_and_no_configured_one() {
    let bare = with_lines("listed-refused", "").expect("the file with no region");
    let odd = Config {
        region: Some("EU".to_owned()),
        ..bare
    };
    assert_eq!(service("EU", 6_000), None);
    let mut list = plane(&odd, listed_volume());
    assert_eq!(list.attachments(&listed_volume()), Err(Unlisted));
    assert_eq!(list.attachments(&listed_volume()), Err(Unlisted));
    assert_eq!(
        Chosen::of(&odd).to_string(),
        "the list of the volume's attachments is the provider's, whose client takes no region \"EU\" under \
         listing_deadline_us=6000: every read gives no list"
    );
}

/// What one read of a list returns.
type Listed = Result<Vec<String>, Unlisted>;

/// A list that answers from a script, counts its reads, and runs `inside` within each read, ahead of its
/// answer, with the number of the read.
struct Scripted {
    script: Vec<Listed>,
    asked: Arc<Mutex<usize>>,
    inside: Box<dyn FnMut(usize) + Send>,
}

impl ControlPlane for Scripted {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let read = {
            let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
            *asked += 1;
            *asked - 1
        };
        (self.inside)(read);
        self.script.remove(0)
    }
}

/// The first reading of the scripted UTC clock, in microseconds since 1970.
const UTC_US: u64 = 1_798_862_640_000_001;

/// How many readings the scripted clock `clock` of a takeover's case gave on this thread ahead of this
/// one: clock 0 is UTC's and clock 1 the monotonic one.
fn readings_ahead(clock: usize) -> u64 {
    thread_local! {
        static READINGS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    }
    READINGS.with(|readings| readings[clock].replace(readings[clock].get() + 1))
}

/// A UTC clock whose readings on one thread each stand 1,000 us behind the one before.
fn stepped_utc_us() -> u64 {
    UTC_US + readings_ahead(0) * 1_000
}

/// A monotonic clock whose reading `k` on one thread stands `100 * k * k` us behind its origin, so the two
/// readings around the read `j` of a case, `2j` and `2j + 1`, stand `100 * (4j + 1)` us apart: 100, 500, 900.
fn stepped_instant() -> Instant {
    thread_local! {
        static ORIGIN: Instant = Instant::now();
    }
    let k = readings_ahead(1);
    ORIGIN.with(|origin| *origin + Duration::from_micros(100 * k * k))
}

/// The record of shard 7 that names host 41 owner of the listed volume at `attempts`.
fn shard_record(attempts: u32) -> ShardRecord {
    ShardRecord {
        shard: Shard::new(7).expect("a shard"),
        generation: ShardGeneration::new(3).expect("a generation"),
        active: listed_volume(),
        owner: kestrike::failover::records::Host::new(41).expect("a host"),
        attempts,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: std::num::NonZeroU16::MIN,
        page_cap: std::num::NonZeroU32::new(4096).expect("a page cap"),
        namespace: Namespace::new([1; 16]).expect("a namespace"),
        ancestry: Ancestry::default(),
        standby: kestrike::failover::records::Host::new(42),
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

/// How many of the lines `err` holds open with `word` behind the run's prefix.
fn lines_of(err: &Kept, word: &str) -> usize {
    let opens = format!("kestrike-owner: run: {word} ");
    (err.text().lines())
        .filter(|line| line.starts_with(&opens))
        .count()
}

/// Waits, for at most [`WAIT`], until `err` holds `begun` lines of `takeover-begun`, and requires that many
/// and fewer lines of `takeover-list`: a read that stands behind its takeover's first line and ahead of its
/// second.
fn inside_its_lines(err: &Kept, begun: usize) {
    let from = Instant::now();
    while lines_of(err, "takeover-begun") < begun && from.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        lines_of(err, "takeover-begun"),
        begun,
        "the first line stands ahead of the call"
    );
    assert!(
        lines_of(err, "takeover-list") < begun,
        "the second line stands behind the call"
    );
}

/// TAKEOVER-TOLD: a takeover's read offers two lines, `takeover-begun` ahead of the call and
/// `takeover-list` behind it, each with the shard, the attempt of the tenure the takeover would take, one
/// above the record's, and an instant of its own. The second states the time since the ask, which it reads
/// on the monotonic clock directly around the call, and what the list held, or that no usable list was read:
/// under a provider it names the file's deadline and no cause, and under the configured listing it names the
/// listing's other volume. The clocks of the case step at each reading, so a line that took its instant or
/// its time since the ask from another reading than its own fails. Each read looks, inside its call, whether
/// its takeover's first line is there and its second is not, so a wrapper that offered both lines behind
/// the call fails. A read with no takeover vetted, as a fresh start's, and a read behind the vetting of
/// another role offer no line, and each read asks its list once. A wrapper that named the record's own
/// attempt, that printed for every read or that kept an answer fails here.
#[test]
fn a_takeover_s_read_offers_its_two_lines_with_the_shard_the_attempt_and_the_instant() {
    let (own, lost) = ("i-0123456789abcdef0", "i-0fedcba9876543210");
    let record = shard_record(3);
    let standby = Role::Standby {
        target: Target::of(&record),
    };
    let script = vec![
        Ok(vec![own.to_owned()]),
        Ok(vec![lost.to_owned(), own.to_owned()]),
        Err(Unlisted),
        Ok(Vec::new()),
        Ok(vec![String::new(), own.to_owned()]),
        Ok(vec![own.to_owned()]),
        Err(Unlisted),
        Ok(vec![own.to_owned()]),
    ];
    let asked = Arc::new(Mutex::new(0));
    let (out, err) = (Kept::default(), Kept::default());
    let lines = patient(out, err.clone()).expect("the handoffs");
    let begun = Cell::new(None::<Begun>);
    // The reads 1 to 6 stand behind a vetted takeover: the takeovers one to six.
    let seen = err.clone();
    let inside = move |read: usize| {
        if (1..=6).contains(&read) {
            inside_its_lines(&seen, read);
        }
    };
    let mut told = Told {
        plane: Plane(Box::new(Scripted {
            script,
            asked: Arc::clone(&asked),
            inside: Box::new(inside),
        })),
        deadline_us: Some(6_000),
        begun: &begun,
        err: &lines.err,
        utc_us: stepped_utc_us,
        now: stepped_instant,
    };
    let volume = listed_volume();
    // A fresh start's read: no takeover was vetted.
    assert_eq!(told.attachments(&volume), Ok(vec![own.to_owned()]));
    begun.set(Begun::of(standby, &record));
    assert_eq!(
        told.attachments(&volume),
        Ok(vec![lost.to_owned(), own.to_owned()])
    );
    assert_eq!(told.attachments(&volume), Err(Unlisted));
    assert_eq!(told.attachments(&volume), Ok(Vec::new()));
    assert_eq!(
        told.attachments(&volume),
        Ok(vec![String::new(), own.to_owned()])
    );
    told.deadline_us = None;
    assert_eq!(told.attachments(&volume), Ok(vec![own.to_owned()]));
    assert_eq!(told.attachments(&volume), Err(Unlisted));
    begun.set(Begun::of(Role::Fresh, &record));
    assert_eq!(told.attachments(&volume), Ok(vec![own.to_owned()]));
    assert_eq!(
        *asked.lock().expect("the count"),
        8,
        "one read of the list a call"
    );
    drop(told);
    lines.finish();
    // Takeover `j`, from zero, reads UTC as its readings `2j` and `2j + 1` and the monotonic clock
    // `100 * (4j + 1)` us apart.
    let head = |j: u64| {
        format!(
            "kestrike-owner: run: takeover-begun shard=7 attempt=4 at_us={} lost_owner=41: the takeover \
             asks for its list, ahead of its compare-and-swap",
            UTC_US + 2 * j * 1_000
        )
    };
    let list = |j: u64| {
        format!(
            "kestrike-owner: run: takeover-list shard=7 attempt=4 at_us={} since_ask_us={}",
            UTC_US + (2 * j + 1) * 1_000,
            100 * (4 * j + 1)
        )
    };
    let marks = "the takeover goes on by the fence's marks";
    let expected = [
        head(0),
        format!(
            "{} records=2 listed={lost},{own} unreadable=0: the provider's list",
            list(0)
        ),
        head(1),
        format!(
            "{} unlisted=provider: no usable list was read under listing_deadline_us=6000, and the \
             reader tells no cause; {marks}",
            list(1)
        ),
        head(2),
        format!(
            "{} records=0 listed=none unreadable=0: the provider's list",
            list(2)
        ),
        head(3),
        format!(
            "{} records=2 listed={own} unreadable=1: the provider's list",
            list(3)
        ),
        head(4),
        format!(
            "{} records=1 listed={own} unreadable=0: the configured list, and no provider was asked",
            list(4)
        ),
        head(5),
        format!(
            "{} unlisted=volume: no list was read, since the configured list names another volume; \
             {marks}",
            list(5)
        ),
    ];
    let written = err.text();
    assert_eq!(written.lines().collect::<Vec<&str>>(), expected);
}

/// The reads of one vetted takeover after another over `script`, under a provider's list: what each read
/// returned, or that it unwound, and the lines they offered. `inside` runs within each read, with the
/// number of the read and the sink of the lines.
fn vetted_reads(
    script: Vec<Listed>,
    mut inside: impl FnMut(usize, &Kept) + Send + 'static,
) -> (Vec<Option<Listed>>, Vec<String>) {
    let record = shard_record(3);
    let standby = Role::Standby {
        target: Target::of(&record),
    };
    let reads = script.len();
    let (out, err) = (Kept::default(), Kept::default());
    let lines = patient(out, err.clone()).expect("the handoffs");
    let begun = Cell::new(Begun::of(standby, &record));
    let seen = err.clone();
    let mut told = Told {
        plane: Plane(Box::new(Scripted {
            script,
            asked: Arc::default(),
            inside: Box::new(move |read| inside(read, &seen)),
        })),
        deadline_us: Some(6_000),
        begun: &begun,
        err: &lines.err,
        utc_us: || UTC_US,
        now: Instant::now,
    };
    let volume = listed_volume();
    let read = |told: &mut Told<'_>| {
        let call = std::panic::AssertUnwindSafe(|| told.attachments(&volume));
        std::panic::catch_unwind(call).ok()
    };
    let returned = (0..reads).map(|_| read(&mut told)).collect();
    drop(told);
    lines.finish();
    let offered = err.text().lines().map(str::to_owned).collect();
    (returned, offered)
}

/// What a `takeover-list` line says of its list, behind its time since the ask.
fn said_of_the_list(line: &str) -> &str {
    let head =
        "kestrike-owner: run: takeover-list shard=7 attempt=4 at_us=1798862640000001 since_ask_us=";
    let rest = line.strip_prefix(head).expect("a line of the list");
    let (since, said) = rest.split_once(' ').expect("the time since the ask");
    assert!(since.parse::<u64>().is_ok(), "{since}");
    said
}

/// TAKEOVER-TOLD, what a line prints of a list: the count of its records, each instance in its proper form
/// as it is, and every other record by its count alone. A list of no record and a list of one record that
/// reads `none` print apart, though the first refuses a takeover and the second does not. A record with a
/// line break in it, and one that is an instance's form with a word behind it, print no byte of their text,
/// so each read leaves two lines and no more. A list of 128 instances prints each and stays inside the
/// longest line a handoff takes; one of 129 prints its counts in the fixed form. The takeover gets each
/// list as the provider gave it. A line that copied a record's text, or that printed an unreadable record
/// as the word of an empty list, fails here.
#[test]
fn a_takeover_s_line_prints_instances_in_their_form_alone_and_counts_each_other_record() {
    let (own, lost) = ("i-0123456789abcdef0", "i-0fedcba9876543210");
    let broken = "i-0123456789abcdef0\nkestrike-owner: run: takeover-list shard=7 listed=none";
    let many = |count: usize| -> Vec<String> {
        (0..count)
            .map(|at| format!("i-{at:017x}"))
            .chain([String::new()])
            .collect()
    };
    let script = vec![
        Ok(Vec::new()),
        Ok(vec!["none".to_owned()]),
        Ok(vec![broken.to_owned(), own.to_owned()]),
        Ok(vec![
            format!("{lost} unread"),
            lost.to_owned(),
            "i-12ab".to_owned(),
        ]),
        Ok(many(PRINTED)),
        Ok(many(PRINTED + 1)),
    ];
    let (returned, offered) = vetted_reads(script.clone(), |_, _| {});
    let given: Vec<_> = script.into_iter().map(Some).collect();
    assert_eq!(returned, given, "the takeover gets each list as it came");
    assert_eq!(offered.len(), 12, "two lines a read: {offered:?}");
    let said: Vec<&str> = (offered.iter().skip(1).step_by(2))
        .map(|line| said_of_the_list(line))
        .collect();
    let printed: Vec<String> = (0..PRINTED).map(|at| format!("i-{at:017x}")).collect();
    let expected = [
        "records=0 listed=none unreadable=0: the provider's list".to_owned(),
        "records=1 listed=none unreadable=1: the provider's list".to_owned(),
        format!("records=2 listed={own} unreadable=1: the provider's list"),
        format!("records=3 listed={lost} unreadable=2: the provider's list"),
        format!(
            "records=129 listed={} unreadable=1: the provider's list",
            printed.join(",")
        ),
        "records=130 listed=unprinted proper=129 unreadable=1: the provider's list".to_owned(),
    ];
    assert_eq!(said, expected);
    // The longest line: each number at its widest, the longest words behind the list, 128 instances.
    let widest = format!(
        "kestrike-owner: run: takeover-list shard={0} attempt={0} at_us={1} since_ask_us={1} records={1} \
         listed= unreadable={1}: the configured list, and no provider was asked\n",
        u32::MAX,
        u64::MAX
    );
    assert!(widest.len() <= LIST_WORDS, "{}", widest.len());
    assert!(widest.len() + printed.join(",").len() <= LINE_BYTES);
}

/// TAKEOVER-TOLD over a read that unwinds: the first line stands alone. The read looks, inside its call,
/// whether that line is there, and then unwinds; the wrapper offers no second line for it, and the unwind
/// reaches the caller, which ends its sequence unwound and reads no `Unlisted` from it. The next read
/// offers its own two lines. A wrapper that caught the unwind and reported no list would let a takeover go
/// on by the marks behind a read that gave no answer at all.
#[test]
fn a_read_that_unwinds_leaves_the_takeover_s_first_line_alone() {
    let own = "i-0123456789abcdef0";
    let script = vec![Ok(vec![own.to_owned()]), Ok(vec![own.to_owned()])];
    let looked = Arc::new(AtomicBool::new(false));
    let inside = {
        let looked = Arc::clone(&looked);
        move |read: usize, err: &Kept| {
            if read == 0 {
                inside_its_lines(err, 1);
                looked.store(true, Ordering::SeqCst);
                // No hook runs for this unwind, so the process keeps no panic of this case.
                std::panic::resume_unwind(Box::new("the read unwinds"));
            }
        }
    };
    let (returned, offered) = vetted_reads(script, inside);
    assert!(looked.load(Ordering::SeqCst));
    assert_eq!(returned, [None, Some(Ok(vec![own.to_owned()]))]);
    let begun = "kestrike-owner: run: takeover-begun shard=7 attempt=4 at_us=1798862640000001 \
                 lost_owner=41: the takeover asks for its list, ahead of its compare-and-swap";
    assert_eq!(offered.len(), 3, "{offered:?}");
    assert_eq!((offered[0].as_str(), offered[1].as_str()), (begun, begun));
    assert_eq!(
        said_of_the_list(&offered[2]),
        format!("records=1 listed={own} unreadable=0: the provider's list")
    );
}

/// A provider's reader at the client's boundary of the owner's maker: it answers from a script, keeps the
/// volume of each ask, and moves the case's clock by the time its answer takes inside each call, as the
/// parse of a reply does behind the send.
struct StandIn {
    script: Vec<(u64, Listed)>,
    asked: Arc<Mutex<Vec<VolumeId>>>,
    clock_us: Arc<AtomicU64>,
}

impl ControlPlane for StandIn {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.push(*volume);
        let (takes_us, answer) = self.script.remove(0);
        self.clock_us.fetch_add(takes_us, Ordering::SeqCst);
        answer
    }
}

/// What a case reads of one list that the owner's maker built over a [`StandIn`]: the list, the settings the
/// maker handed the client's boundary, and the volume of each ask.
struct Made {
    list: Plane,
    settings: Arc<Mutex<Vec<kestrike_aws::Config>>>,
    asked: Arc<Mutex<Vec<VolumeId>>>,
}

/// The list of the listed volume that the owner's maker builds under `config`, over a stand-in that answers
/// from `script`, each answer with the time it takes, and over a clock that reads a fixed instant and the
/// time the stand-in's answers took so far: no read of the case waits.
fn made(config: &Config, script: Vec<(u64, Listed)>) -> Made {
    let settings: Arc<Mutex<Vec<kestrike_aws::Config>>> = Arc::default();
    let asked: Arc<Mutex<Vec<VolumeId>>> = Arc::default();
    let clock_us = Arc::new(AtomicU64::new(0));
    let stand_in = StandIn {
        script,
        asked: Arc::clone(&asked),
        clock_us: Arc::clone(&clock_us),
    };
    let handed = Arc::clone(&settings);
    let build = move |service: kestrike_aws::Config| {
        let mut handed = handed.lock().unwrap_or_else(PoisonError::into_inner);
        handed.push(service);
        Some(stand_in)
    };
    let origin = Instant::now();
    let now = move || origin + Duration::from_micros(clock_us.load(Ordering::SeqCst));
    Made {
        list: plane_over(config, listed_volume(), build, now),
        settings,
        asked,
    }
}

/// The lab host's file with the region `eu-west-1` behind it and `from` replaced by `to`.
fn regional(row: &str, from: &str, to: &str) -> Config {
    let loaded = edited(row, |text| {
        assert!(text.contains(from), "{from:?} stands in the file");
        format!("{}region=eu-west-1\n", text.replace(from, to))
    });
    loaded.expect("the file with its region")
}

/// FILE-CHOOSES, FILE-DEADLINE and NO-CALL-AT-BUILD at the owner's own maker of a provider's list, over a
/// file whose listing deadline, 7,000 us, is another than the lab host's usual 6,000. The maker hands the
/// client's boundary the settings of that file once: the region's EC2 endpoint with EC2's name and body cap
/// and the file's deadline, which the case builds by hand. While the list is built the stand-in is asked
/// nothing. Each read then asks it once, for the file's volume: a list, a changed list, a denial, which
/// reads `Unlisted` with no earlier list in its place, and a success behind it. A maker that built no
/// reader for a valid region, one that passed the usual deadline or the service's own, and a reader that
/// kept a list across a denial each fail here.
#[test]
fn the_owner_s_maker_builds_the_provider_s_list_without_a_request_and_asks_at_each_read() {
    let (own, lost) = ("i-0123456789abcdef0", "i-0fedcba9876543210");
    let file = regional(
        "listed-maker",
        "listing_deadline_us=6000\n",
        "listing_deadline_us=7000\n",
    );
    let both = vec![lost.to_owned(), own.to_owned()];
    let alone = vec![own.to_owned()];
    let script = vec![
        (0, Ok(both.clone())),
        (0, Ok(alone.clone())),
        (0, Err(Unlisted)),
        (0, Ok(alone.clone())),
    ];
    let Made {
        mut list,
        settings,
        asked,
    } = made(&file, script);
    let service = kestrike_aws::Service {
        deadline: Duration::from_micros(7_000),
        ..kestrike_aws::EC2
    };
    let expected = kestrike_aws::Config::new(service, "eu-west-1").expect("the settings by hand");
    assert_eq!(expected.host(), "ec2.eu-west-1.amazonaws.com");
    assert_eq!(*settings.lock().expect("the settings"), [expected]);
    assert!(
        asked.lock().expect("the asks").is_empty(),
        "no ask at the build"
    );
    let volume = listed_volume();
    let read: Vec<_> = (0..4).map(|_| list.attachments(&volume)).collect();
    assert_eq!(
        read,
        [Ok(both), Ok(alone.clone()), Err(Unlisted), Ok(alone)]
    );
    assert_eq!(*asked.lock().expect("the asks"), [volume; 4]);
    assert_eq!(settings.lock().expect("the settings").len(), 1);
}

/// ONE-CUTOFF: a whole list that is finished behind the cutoff is no list. The file's listing deadline is
/// 6,000 us, the stand-in's answers are whole lists of the own instance alone, and each moves the case's
/// clock by the time it took, so no read waits. A list that is whole exactly at the cutoff stands; one that
/// is whole a microsecond behind it reads `Unlisted`; and the next read, whole in time, lists again, since
/// each read takes a cutoff of its own. A fresh start asks no age of the list it reads: it hands the read to
/// its judge as this case does (`ok()` into the judge's `listed`), and over records that continue on a list
/// in time, a list finished behind the cutoff leaves the judge `Unobserved`, on which the start takes no
/// step. A reader that returned the late list would continue it. A resumed first start hands its read to
/// its own judge in the same way; that judge and both sequences stand in the kernel crate, whose rows `a
/// listing that was not read` hold the resumed start on it
/// (`each_admission_term_holds_the_resume_with_no_write_and_no_register_or_acquire` and
/// `a_hold_reruns_behind_a_read_that_returned_nothing_or_one_holder_and_parks_behind_every_other`).
#[test]
fn a_whole_list_finished_behind_the_cutoff_is_no_list_for_the_reader_or_for_a_fresh_start() {
    let file = regional("listed-cutoff", "attachment=", "attachment=");
    let own = vec![INSTANCE.to_owned()];
    let whole = |takes_us: u64| (takes_us, Ok(own.clone()));
    let script = [6_000, 6_001, 0, 5_999, 6_001].map(whole);
    let Made {
        mut list, asked, ..
    } = made(&file, script.to_vec());
    let volume = listed_volume();
    assert_eq!(list.attachments(&volume), Ok(own.clone()), "at the cutoff");
    assert_eq!(
        list.attachments(&volume),
        Err(Unlisted),
        "behind the cutoff"
    );
    assert_eq!(list.attachments(&volume), Ok(own.clone()), "the next read");

    let holder = Holder {
        volume,
        host: shard_record(0).owner,
        instance: InstanceId::new(INSTANCE).expect("an instance"),
    };
    let held = VolumeRecord {
        volume,
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: FIRST,
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![AttachmentEvent {
            seq: 0,
            kind: EventKind::Attach,
            host: holder.host,
            era: ERA,
            instance: None,
        }],
        shard: Some(shard_record(0).shard),
    };
    let shard = shard_record(0);
    let mut judged = || {
        let listed = list.attachments(&volume).ok();
        let reads = Reads {
            shard: Some(&shard),
            volume: Some(&held),
            listed: listed.as_deref(),
            peers: &[],
        };
        poll::fresh(&holder, &reads)
    };
    assert_eq!(judged(), Verdict::Continue, "a fresh start, in time");
    assert_eq!(judged(), Verdict::Unobserved, "a fresh start, late");
    assert_eq!(*asked.lock().expect("the asks"), [volume; 5]);
}

/// ONE-IDENTITY: under a region a file whose `attachment` is another instance than the verified
/// assignment's ends the start's step of its first writes ahead of them. The refusal names both instances
/// and the region, no line of the list is offered, no store stands, and the provider, which would rightly
/// list the assignment's instance, is asked nothing. Without a region nothing is compared: the same two
/// instances make the first records as they did, behind the line of the configured listing, which names the
/// file's instance for the listing's own check. With the two instances equal a start under the region goes
/// on behind its line. A start that compared behind its records, or under no region, fails here.
#[test]
fn a_file_whose_instance_is_not_the_assignment_s_ends_a_start_under_a_region_ahead_of_its_first_record()
 {
    let other = "i-0fedcba9876543210";
    let own_line = format!("attachment={INSTANCE}\n");
    let other_line = format!("attachment={other}\n");
    let differing = regional("listed-identity", &own_line, &other_line);
    let equal = regional("listed-identity-equal", &own_line, &own_line);
    let bare = edited("listed-identity-bare", |text| {
        text.replace(&own_line, &other_line)
    });
    let bare = bare.expect("the file with no region");
    assert_eq!(
        (differing.attachment.as_str(), bare.attachment.as_str()),
        (other, other)
    );
    let provider = made(&differing, vec![(0, Ok(vec![INSTANCE.to_owned()]))]);

    let _locks = locking();
    let (files, state, _) = lab_host("listed-identity-first", None);
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    let held = lock.mappings().expect("the mappings");
    let (ended, lines) = first_written(&lock, &held, (&differing, INSTANCE));
    assert_eq!(
        ended,
        Err(format!(
            "the file's attachment {other} is not the instance {INSTANCE} of the verified assignment; \
             under region eu-west-1 no list of the file's is read that would be held to that instance, so \
             the start ends ahead of its first write of the failover store"
        ))
    );
    assert_eq!(lines, "", "no line of the list");
    assert!(!state.join("soak-store").exists(), "no store stands");
    assert!(provider.asked.lock().expect("the asks").is_empty());
    assert_eq!(provider.settings.lock().expect("the settings").len(), 1);

    let (ended, lines) = first_written(&lock, &held, (&bare, INSTANCE));
    let configured = format!(
        "kestrike-owner: run: the list of the volume's attachments is the configured one, the file's own \
         attachment {other}, and no provider is asked: this run is no evidence of what a provider reports\n"
    );
    assert_eq!((ended, lines), (Ok(()), configured));
    let records = first_two(&state);
    assert!(records.iter().all(Option::is_some), "{records:?}");

    let (ended, lines) = first_written(&lock, &held, (&equal, INSTANCE));
    let asked = "kestrike-owner: run: the list of the volume's attachments is the provider's, asked of \
                 ec2.eu-west-1.amazonaws.com with each call under listing_deadline_us=6000\n";
    assert_eq!((ended, lines.as_str()), (Ok(()), asked));
    assert_eq!(first_two(&state), records, "a later start writes none");
    drop(lock);
    removed([files, state]);
}
