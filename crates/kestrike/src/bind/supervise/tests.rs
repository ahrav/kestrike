//! The shell's cases, over stub children: each child is `sh` under one script, which marks itself as the
//! volume's holder, prints what its act says, writes the frames its act names to its status pipe and ends
//! as its act says. A child of a named act writes its line of `starts` last: once its lines stand written
//! and, where it serves, its trap of `SIGTERM` stands, so a script that waits for that line signals or stops
//! a child that is ready for it. A child of a list of steps writes that line where its step `b` stands,
//! behind its trap where the case stops it. A case that starts a child runs in a
//! fresh process of the test executable (`exact_child`), on whose one test thread the shell runs, so the
//! parent-death request of a child is tied to that thread and no other case's descriptors or locks stand in
//! the process.
//!
//! The holder mark is the lock the children show one at a time by: a child reads the process ID the mark
//! holds and, where the process table still shows that process as a child of the case's process, running or
//! ended and unreaped, writes that it stands beside it; then it writes its own ID as the mark. The mark is
//! read once the next child runs. The kill case also judges the reap at the start itself: it holds a
//! descriptor of the first child and, when the shell asks for the second start's words, requires a wait
//! that consumes nothing to read that child as reaped.
//!
//! A case lays the frames of each start out as files, encoded by the link's codec with the incarnation the
//! core gave that start, and the stub writes a file to the status pipe in one write. It does so through
//! `bash`, whose redirection takes a descriptor number of any length. A case that tells a hand-over from a
//! status's publication when it came holds the cell, as its other side would, while the shell takes the
//! child's frames, so the cell refuses each of those publications and takes the hand-over alone. The child
//! of such a case waits, ahead of its first frame, for a file that the case makes once it holds the cell,
//! and the case reads under its hold that the cell took none of the frames: a case whose thread came late
//! would otherwise let the cell take a frame and pass a shell that hands nothing over.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::super::authority_tests::{private, states};
use super::super::descriptor;
use super::super::fixture::{make_fifo, temp_base};
use super::super::held_directory::PINNED;
use super::super::mappings::STAGING_SUFFIX;
use super::super::mappings_tests;
use super::super::tool_tests::{forbid, refuse};
use super::super::walk::leader_start_tick;
use super::child::{Child, HELD, Launch, file_sha256, launch};
use super::reader::Exposed;
use super::record::{Record, emptied_in_place, label_form, reset_files};
use super::report::{INSTALLED, REPORT_NAME};
use super::shell::{DRAIN, LEFT, OFFERS, PLANT, Plant, TURN, TURNS, Turn, reading, taken};
use super::{
    EndLabel, Exited, Failed, IMAGE_WAIT, KILL_NAME, LABELS, OPEN_NAME, POLICY, Program,
    RECORD_NAME, Stopped, Supervision, Unkilled, Waited, newest, recorded, supervise, word,
};
use crate::exact_child;
use crate::failover::assignment::AuthenticatedAssignment;
use crate::failover::assignment_tests::{HOST_KEY, sample, verified};
use crate::failover::attachments::InstanceId;
use crate::failover::poll::Holder;
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::alarm_tests::{Deltas, Fired, Input, catalog, evaluate, row};
use crate::failover::report::tests::bare;
use crate::failover::report::tests::view;
use crate::failover::report::{
    BuildIdentity, Ended, Health, HostReport, Members, Phase, Reader, RecordedRole, ReportKey,
    VolumeEntry, Withdrawal, shown_instance,
};
use crate::failover::report::{Metadata, RecoveryKind, RecoveryNext, RecoveryOutcome};
use crate::failover::serving;
use crate::host::Exit;
use crate::host::agent::RESTART_GRACE_US;
use crate::host::duties::STATUS_US;
use crate::host::incarnation::tests::early_end::{fresh_refusal_final, short_rise_final};
use crate::host::link::{Incarnation, STATUS_LEN, Status, StatusCell, VERSION, encode_status};
use crate::host::recover::setup_fault_status;
use crate::host::supervise::{Policy, Terms};
use crate::host::time_namespace::Source;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::oracle::guard_tests::tokens;
use crate::sim::chaos_guard_tests::{enclosing, functions};
use crate::soak::store::HOST;
use crate::storage::{BootClock, ServingClock};
use crate::storage::{MetadataOutcome, Slot};

/// Bounds each case's fresh process from its spawn.
pub(super) const CHILD_DEADLINE: Duration = Duration::from_secs(60);
/// How long a case waits for a state its children reach.
const REACHED: Duration = Duration::from_secs(30);
/// The first backoff of the cases' policy, 10 ms.
const BACKOFF_US: u64 = 10_000;
/// The one line the shell says over a stage with no key file ([`Stage::new`]): its read refuses for the host
/// key, and the supervision builds no agent.
const NO_AGENT: &str = "kestrike-owner: supervise: agent none: host key\n";

/// The harness's judge of a supervision over a stage with no key file: what the shell said opens with
/// [`NO_AGENT`], whole, and holds it once. Returns what the shell said behind that line, which is what a
/// shell with no read says.
fn behind_the_refusal(said: &str) -> Result<&str, String> {
    let Some(behind) = said.strip_prefix(NO_AGENT) else {
        return Err(format!(
            "the shell's first line is not the refused read's: {said:?}"
        ));
    };
    match behind.contains(NO_AGENT) {
        false => Ok(behind),
        true => Err(format!(
            "the shell said the refused read's line twice: {said:?}"
        )),
    }
}

/// The instance the cases' supervisions name for their attachment: the one a keyed stage's assignment names.
pub(super) fn instance() -> InstanceId {
    InstanceId::new(&sample().instance).unwrap()
}

/// The host key and the verified assignment of a keyed stage, as its files hold them: what the shell's one
/// read returns over one, and what a planted shell builds its agent from over any stage.
pub(super) fn fixture_pair() -> ([u8; 32], AuthenticatedAssignment) {
    (HOST_KEY, verified(&sample()))
}

/// The stub child: `sh -c STUB stub <directory> <incarnation> <label> <act> <status descriptor>`. An act
/// that begins `lock:` first takes the owner lock of the state directory with no wait, by `flock` on its
/// standard input, which it opens on the lock's file and keeps to its end and which no step reads, and
/// writes its incarnation to `locked` where it holds the lock. An act
/// that holds a comma is a list of steps, run in their order: `t` traps `SIGTERM` with an exit of 0,
/// `f=<name>` writes the frame the case laid out under that name to the status pipe in one write, `b`
/// writes the start line, `w=<name>` waits for the file of that name, `x=<code>` exits, `i` idles until a
/// signal ends the child, `s` ends the child by a `SIGKILL` of its own, and `k` starts a process that keeps
/// the status pipe's write end, and neither of
/// the child's output streams, for 90 s and writes its process ID to the file `keeper`; `h` starts such a
/// process that ends by itself once the file `released` stands, and after 90 s at the latest. A list whose
/// child the case stops opens with `t`, so the stop finds the trap. The act `parked` prints a parked
/// request's line, writes the start line and waits for the file [`ENDS`], behind which it ends itself as
/// `s` does.
///
/// A case ends a child by a signal through the child's own step: it gives the child a word of its own, a
/// file the child waits for (`w=<name>`, [`ENDS`]), and the child takes `s` behind it. No case opens a
/// process by a number that it read from a stage's files and signals it: a child that ended by itself was
/// reaped by the shell, and its number can name another process by the time a script looks.
const STUB: &str = r#"
dir=$1 n=$2 label=$3 act=$4 fd=$5
held=
[ -r "$dir/holder" ] && read -r held < "$dir/holder"
[ -n "$held" ] && grep -qs "^PPid:[[:space:]]*$PPID\$" "/proc/$held/status" && echo "$n beside $held" >> "$dir/beside"
echo $$ > "$dir/holder"
case $act in
  lock:*)
    act=${act#lock:}
    exec < "$dir/state/bind.lock" && flock -x -n 0 && echo "$n" >> "$dir/locked" ;;
esac
began() { echo "$n $label $$" >> "$dir/starts"; }
idle() { while :; do sleep 0.01; done; }
serve() { trap "$1" TERM; began; idle; }
frame() { bash -c 'cat "$1" >&"$2"' frame "$dir/frame-$n-$1" "$fd"; }
await() { while [ ! -e "$dir/$1" ]; do sleep 0.01; done; }
case $act in
  serve) echo "open volume=vol-0a incarnation=$n opened-cold tenure=1.1"; serve 'exit 0' ;;
  linger) serve 'sleep 1; exit 0' ;;
  lines)
    echo "open volume=vol-0a incarnation=$n opened-warm tenure=1.1"
    echo "registrant volume=vol-0a key=7"
    echo "open volume=vol-0a incarnation=$n opened-cold tenure=2.1"
    serve 'exit 0' ;;
  parked)
    echo "retirement volume=vol-0a request=flip target=3.7.2"
    trap 'exit 0' TERM; began; await ends; kill -KILL $$ ;;
  held) echo "open volume=vol-0a incarnation=$n refused LoadRefusal::Unreadable unread_units=1"; began; exit 4 ;;
  exit-*) began; exit "${act#exit-}" ;;
  *,*)
    IFS=,
    for step in $act; do
      case $step in
        t) trap 'exit 0' TERM ;;
        f=*) frame "${step#f=}" ;;
        b) began ;;
        w=*) await "${step#w=}" ;;
        x=*) exit "${step#x=}" ;;
        i) idle ;;
        k) sh -c 'echo $$ > "$1"; exec sleep 90' keeper "$dir/keeper" > /dev/null 2>&1 & ;;
        h) sh -c 'echo $$ > "$1"; n=0; while [ ! -e "$2" ] && [ "$n" -lt 9000 ]; do sleep 0.01; n=$((n + 1)); done' \
             keeper "$dir/keeper" "$dir/released" > /dev/null 2>&1 & ;;
        s) kill -KILL $$ ;;
      esac
    done ;;
esac
"#;

/// The name of the file by which a script tells a stub child to end itself by `SIGKILL`: the word of a child
/// whose act waits for it and takes the stub's step `s` behind it ([`STUB`]).
const ENDS: &str = "ends";

/// One case's directory: the stub's files, and the state directory below it.
pub(super) struct Stage {
    pub(super) dir: PathBuf,
    pub(super) state: PathBuf,
    /// Whether the state directory holds a lab host's key files ([`Stage::keyed`]).
    keyed: bool,
}

/// One line of the stub's `starts` file: the incarnation and the label its command line gave it, and its
/// process ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Began {
    pub(super) incarnation: u64,
    pub(super) label: String,
    pub(super) pid: u32,
}

impl Stage {
    /// A stage whose state directory holds no file: the shell's one read refuses over it for the host key,
    /// says [`NO_AGENT`] and builds no agent, so a case over it is the cell's other side and the
    /// supervision's every other line is as a shell with no read writes it ([`behind_the_refusal`]).
    pub(super) fn new(tag: &str) -> Self {
        Self::laid(tag, false)
    }

    /// A stage whose state directory holds what a lab host's does: the mappings record, the host key and the
    /// assignment signed under that key, for the instance [`instance`] gives and the volume
    /// [`Stage::volume`] gives. The shell's one read passes over it.
    pub(super) fn keyed(tag: &str) -> Self {
        Self::laid(tag, true)
    }

    /// A stage under the directory the owner lock's cases take their state directories from, which the
    /// lock's directory check admits on every host those cases pass on, so the read's class over a stage is
    /// the same on each.
    fn laid(tag: &str, keyed: bool) -> Self {
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let dir = crate::scratch::own_dir(&states(owner), tag, 0o700);
        let state = dir.join("state");
        DirBuilder::new().mode(0o700).create(&state).unwrap();
        if keyed {
            mappings_tests::sample(None)
                .write(&state.join("mappings"))
                .unwrap();
            private(&state.join("host.key"), &HOST_KEY);
            private(
                &state.join("assignment"),
                &sample().sign(&HOST_KEY).unwrap(),
            );
        }
        Self { dir, state, keyed }
    }

    /// The volume a supervision over the stage names: the volume of a keyed stage's assignment and mappings
    /// record, and `vol-0a` for a stage with no key file.
    pub(super) fn volume(&self) -> VolumeId {
        let name = match self.keyed {
            true => sample().volume,
            false => "vol-0a".to_owned(),
        };
        VolumeId::new(&name).unwrap()
    }

    pub(super) fn text(&self, name: &str) -> String {
        match fs::read_to_string(self.dir.join(name)) {
            Ok(text) => text,
            Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("read {name}: {error}"),
        }
    }

    pub(super) fn starts(&self) -> Vec<Began> {
        let began = |line: &str| {
            let mut fields = line.split(' ');
            let mut field = || fields.next().expect("a field of a start").to_owned();
            Began {
                incarnation: field().parse().unwrap(),
                label: field(),
                pid: field().parse().unwrap(),
            }
        };
        self.text("starts").lines().map(began).collect()
    }

    /// The record's lines, and none for a record the shell has not made yet: a script runs on a second
    /// thread and can read ahead of the shell's first act.
    pub(super) fn record(&self) -> Vec<String> {
        let record = match fs::read_to_string(self.state.join(RECORD_NAME)) {
            Ok(record) => record,
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("read the record: {error}"),
        };
        assert!(
            record.is_empty() || record.ends_with('\n'),
            "the record ends in a whole line"
        );
        record.lines().map(str::to_owned).collect()
    }

    /// Makes the file `name`, which a stub child waits for.
    fn make(&self, name: &str) {
        fs::write(self.dir.join(name), b"").unwrap();
    }

    /// Waits for a line of the record that begins with `kind` and ends with `tail`.
    fn recorded(&self, kind: &str, tail: &str) -> String {
        let found = |line: &String| line.starts_with(kind) && line.ends_with(tail);
        until(tail, || self.record().into_iter().find(found))
    }

    /// The record's lines as a case states them whole: each line's kind, the place among the stage's starts
    /// of the start it names, and its own fields; a start's own fields are left out.
    fn told(&self) -> Vec<String> {
        let starts = self.starts();
        let told = |line: &String| {
            let incarnation: u64 = field(line, "incarnation=").parse().unwrap();
            let named = |began: &Began| began.incarnation == incarnation;
            let nth = starts.iter().position(named).map_or(0, |at| at + 1);
            let mut words = line.split(' ');
            let kind = words.next().unwrap_or_default();
            let own: Vec<&str> = words.skip(3).collect();
            match kind {
                "start" => format!("start {nth}"),
                _ => format!("{kind} {nth} {}", own.join(" ")),
            }
        };
        self.record().iter().map(told).collect()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            fs::remove_dir_all(&self.dir).unwrap();
        }
    }
}

/// The record of `stage`'s state directory for `volume`, with the supervisor's lock taken.
fn record_of(stage: &Stage, volume: VolumeId) -> Record {
    let opened = Record::open(&stage.state, volume).expect("the record's open");
    opened.expect("the supervisor's lock")
}

/// The value of `field` in a line of the record, to the next space.
fn field<'l>(line: &'l str, field: &str) -> &'l str {
    let (_, behind) = line
        .split_once(field)
        .unwrap_or_else(|| panic!("{field} in {line:?}"));
    behind.split(' ').next().unwrap_or_default()
}

/// Waits for `reached` to return a value, up to [`REACHED`].
pub(super) fn until<T>(what: &str, mut reached: impl FnMut() -> Option<T>) -> T {
    let bound = Instant::now() + REACHED;
    loop {
        if let Some(value) = reached() {
            return value;
        }
        assert!(Instant::now() < bound, "{what}: not reached in {REACHED:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The cases' policy: a 10 ms backoff that doubles to 80 ms.
fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: 8 * BACKOFF_US,
        run_behind_us: 1_000_000,
        start_us: 1_000_000,
        tries: 3,
    };
    Policy::new(terms, None).unwrap()
}

/// The cases' table of exit codes: 0 a stop, 3 a rerun, 4 a hold, 5 a deposed end, 6 a fault, 9 the volume's
/// last end, as a fault, 11 a planned rerun, 1 the label the start carried, and no label for any other code.
fn exited(code: i32, carried: Option<Ended>) -> Exited {
    let label = match code {
        0 => Some(Ended::Stopped),
        1 => carried,
        3 => Some(Ended::Rerun),
        4 => Some(Ended::Held),
        5 => Some(Ended::Deposed),
        6 | 9 => Some(Ended::Fault),
        11 => Some(Ended::Rerun),
        _ => None,
    };
    Exited {
        label,
        planned: code == 11,
        last: code == 9,
    }
}

/// Sets the stop flag when it drops, so a script that panics still ends the supervision it drives.
struct Stops<'s>(&'s AtomicBool);

impl Drop for Stops<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// An error stream that keeps each write apart.
#[derive(Default)]
struct Writes(Vec<Vec<u8>>);

impl io::Write for Writes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.push(bytes.to_vec());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// An error stream that takes nothing and answers each offer as interrupted, and keeps what it was
/// offered. The third offer of one line it answers with another error, so a writer that offers a line again
/// behind each interruption ends there and does not hold its case.
#[derive(Default)]
struct Interrupts(Vec<Vec<u8>>);

impl io::Write for Interrupts {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.push(bytes.to_vec());
        let offers = (self.0.iter()).filter(|offered| offered.as_slice() == bytes);
        Err(match offers.count() {
            1 | 2 => io::ErrorKind::Interrupted.into(),
            _ => io::ErrorKind::BrokenPipe.into(),
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A status of the run of `incarnation` in `phase` that carries the label `ended`, with nothing observed.
fn status(incarnation: Incarnation, phase: Phase, ended: Option<Ended>) -> Status {
    let volume = VolumeId::new("vol-0a").unwrap();
    Status {
        ended,
        ..Status::idle(Shard::new(1).unwrap(), volume, (1, incarnation), phase)
    }
}

/// The frames a case lays out for one start, each under the name the stub's step writes it by.
type Laid<'l> = &'l dyn Fn(Incarnation, Option<Ended>) -> Vec<(&'static str, Status)>;

/// A `Withdrawn` status of the run of `incarnation` ([`status`]) whose entry names `volume` and `shard` and
/// holds the withdrawal label `label` beside the flip bit `flip`. An entry of `vol-0a` and shard 1, the
/// status's own volume and shard, is the status's own; one of another volume or shard is not.
fn withdrawn(
    incarnation: Incarnation,
    (volume, shard): (&str, u32),
    (label, flip): (Withdrawal, bool),
) -> Status {
    let entry = VolumeEntry {
        shard: Shard::new(shard).unwrap(),
        serving: Some(serving::State::Withdrawn),
        flip,
        withdrawal: Some(label),
        ..bare(volume, RecordedRole::Owner)
    };
    Status {
        entry: Some(entry),
        ..status(incarnation, Phase::Withdrawn, None)
    }
}

/// What one supervision of a case runs over beside its stage and its acts.
struct Staging<'s> {
    /// Called on the shell's thread each time the shell asks for a start's words, which is ahead of that
    /// start's launch, with the count of the starts before it.
    ahead: &'s dyn Fn(usize),
    /// The volume's cell.
    cell: &'s StatusCell,
    /// The table that reads each child's exit code, called on the shell's thread behind the wait that returned
    /// the end.
    exited: &'s dyn Fn(i32, Option<Ended>) -> Exited,
    /// The frames laid out in the stage's directory ahead of each start.
    laid: Laid<'s>,
    policy: Policy,
    ranges: &'s [VolumeId],
    /// Called on the shell's thread with each write of the shell to its error stream, ahead of the write's
    /// return.
    said: &'s dyn Fn(&[u8]),
}

/// The shell's error stream in a case: what the shell wrote, each write passed to the staging's hook first.
struct Said<'s>(Vec<u8>, &'s dyn Fn(&[u8]));

impl io::Write for Said<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (self.1)(bytes);
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Runs one supervision over `stage` on the calling thread, each start's child taking the next act of `acts`
/// and the last act again behind them, while `script` runs on a second thread and the supervision stops at
/// the script's end. Returns how the supervision ended and what the shell printed.
fn supervised(
    stage: &Stage,
    acts: &[&str],
    script: impl FnOnce(&Stage) + Send,
) -> (Result<Stopped, Failed>, String) {
    supervised_with(stage, acts, &|_| (), script)
}

/// [`supervised`], with `ahead` called on the shell's thread each time the shell asks for a start's words,
/// which is ahead of that start's launch, with the count of the starts before it.
pub(super) fn supervised_with(
    stage: &Stage,
    acts: &[&str],
    ahead: &dyn Fn(usize),
    script: impl FnOnce(&Stage) + Send,
) -> (Result<Stopped, Failed>, String) {
    let staging = Staging {
        ahead,
        cell: &StatusCell::default(),
        exited: &exited,
        laid: &|_, _| Vec::new(),
        policy: policy(),
        ranges: &[],
        said: &|_| (),
    };
    ran(stage, acts, &staging, script)
}

/// [`supervised`] with `cell` as the volume's cell and with the frames `laid` gives for each start laid out
/// in the stage's directory ahead of that start.
fn staged(
    stage: &Stage,
    acts: &[&str],
    cell: &StatusCell,
    laid: Laid<'_>,
    script: impl FnOnce(&Stage) + Send,
) -> (Result<Stopped, Failed>, String) {
    let staging = Staging {
        ahead: &|_| (),
        cell,
        exited: &exited,
        laid,
        policy: policy(),
        ranges: &[],
        said: &|_| (),
    };
    ran(stage, acts, &staging, script)
}

/// [`supervised`] over `staging`. Each frame of a start is laid out as the link's encoder writes it, and
/// beside it, as `short`, a frame cut one byte short, which the shell refuses. Over a stage with no key file
/// the shell's first line is held to the refused read's ([`behind_the_refusal`]) and the case is handed what
/// the shell said behind it; over a keyed stage the case is handed every line.
fn ran(
    stage: &Stage,
    acts: &[&str],
    staging: &Staging<'_>,
    script: impl FnOnce(&Stage) + Send,
) -> (Result<Stopped, Failed>, String) {
    let stop = AtomicBool::new(false);
    let mut err = Said(Vec::new(), staging.said);
    let started = Cell::new(0);
    let words = |incarnation: Incarnation, ended: Option<Ended>, _: bool, status: RawFd| {
        (staging.ahead)(started.get());
        let act = acts[started.get().min(acts.len() - 1)];
        started.set(started.get() + 1);
        let file = |name: &str| {
            let name = format!("frame-{}-{name}", incarnation.get());
            stage.dir.join(name)
        };
        for (name, laid) in (staging.laid)(incarnation, ended) {
            let mut frame = [0; STATUS_LEN];
            assert_eq!(encode_status(&laid, &mut frame), Ok(STATUS_LEN));
            fs::write(file(name), frame).unwrap();
            fs::write(file("short"), &frame[..STATUS_LEN - 1]).unwrap();
            frame[..2].copy_from_slice(&(crate::host::link::READS.1 + 1).to_be_bytes());
            fs::write(file("later"), frame).unwrap();
        }
        let (incarnation, status) = (incarnation.get().to_string(), status.to_string());
        let dir = stage.dir.as_os_str().to_owned();
        let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
        let own = [incarnation.as_str(), word(ended), act, status.as_str()].map(OsString::from);
        words.chain([dir]).chain(own).collect()
    };
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            let _stops = Stops(&stop);
            script(stage);
        });
        supervise(Supervision {
            state: &stage.state,
            volume: stage.volume(),
            instance: instance(),
            program: Program {
                path: Path::new("/bin/sh"),
                words: &words,
                exited: staging.exited,
            },
            policy: staging.policy,
            time: &Source::INITIAL,
            cell: staging.cell,
            ranges: staging.ranges,
            stop: &stop,
            err: &mut err,
        })
    });
    let said = String::from_utf8(err.0).unwrap();
    let said = match stage.keyed {
        true => said,
        false => behind_the_refusal(&said)
            .unwrap_or_else(|refused| panic!("{refused}"))
            .to_owned(),
    };
    (ended, said)
}

/// The judge of a reap ahead of a start: a wait through `process` that consumes nothing answers `ECHILD`,
/// as it does once the child was reaped. A child that still runs, or that has ended and stands unreaped, is
/// told.
fn reaped(process: &OwnedFd) -> Result<(), String> {
    match waitable(process) {
        Ok(Waitable::NoChild) => Ok(()),
        Ok(Waitable::Ended) => Err("the earlier child stood unreaped at the next start".to_owned()),
        Ok(Waitable::Runs) => Err("the earlier child still ran at the next start".to_owned()),
        Err(refused) => Err(format!("the wait that consumes nothing: {refused}")),
    }
}

/// What a wait that consumes nothing reads of a process descriptor's process ([`waitable`]).
#[derive(Debug, PartialEq, Eq)]
enum Waitable {
    /// No child of this process: another process, or a child that was reaped.
    NoChild,
    /// A child of this process that has ended and stands unreaped.
    Ended,
    /// A child of this process that still runs.
    Runs,
}

/// What a wait through `process` that consumes nothing reads of its process, and the wait's error where it
/// is another than `ECHILD`.
fn waitable(process: &OwnedFd) -> io::Result<Waitable> {
    // SAFETY: all-zero bytes are a value of `siginfo_t`.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let id = libc::id_t::try_from(process.as_raw_fd()).expect("a descriptor's number");
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `waitid` writes only to `info`, which outlives the call, and `process` stays open across it.
    let waited = unsafe { libc::waitid(libc::P_PIDFD, id, &raw mut info, options) };
    let refused = io::Error::last_os_error();
    // SAFETY: a `waitid` for `WEXITED` that returned 0 wrote the record's child fields.
    let reported = waited == 0 && unsafe { info.si_pid() } != 0;
    match waited {
        -1 if refused.raw_os_error() == Some(libc::ECHILD) => Ok(Waitable::NoChild),
        0 if reported => Ok(Waitable::Ended),
        0 => Ok(Waitable::Runs),
        _ => Err(refused),
    }
}

/// Reaps the children a planted shell left, each through the descriptor the shell held of it.
fn reap_left() {
    for left in LEFT.take() {
        let _ended = descriptor::wait(&left, true);
    }
}

/// The judge of one child at a time: no child of the stage wrote that it stood beside an earlier holder.
fn one_at_a_time(stage: &Stage) -> Result<(), String> {
    match stage.text("beside") {
        beside if beside.is_empty() => Ok(()),
        beside => Err(format!(
            "one child of a volume at a time: {}",
            beside.trim_end()
        )),
    }
}

/// The judge of a stop: the process table shows no child of this process among those the stage started. A
/// process ID that another process took since is no child of this one.
fn no_child_stands(stage: &Stage) -> Result<(), String> {
    let own = format!("PPid:\t{}", std::process::id());
    let stands = |began: &Began| {
        let status = fs::read_to_string(format!("/proc/{}/status", began.pid));
        status.is_ok_and(|status| status.lines().any(|line| line == own))
    };
    match stage.starts().iter().find(|began| stands(began)) {
        None => Ok(()),
        Some(began) => Err(format!(
            "a stop leaves no child: the child {} still stands",
            began.pid
        )),
    }
}

/// The history of a kill: the first child serves, the script kills it with `SIGKILL` through a descriptor of
/// its own and waits for the second start, and the supervision stops. The third value is the judge of the
/// reap ([`reaped`]) over that descriptor, taken on the shell's thread when the shell asks for the second
/// start's words, ahead of that start's launch. The script opens the descriptor by the number the first
/// child wrote and holds it, ahead of the signal, to a child of this process that still runs
/// ([`waitable`]): where that child had ended by itself and its number named another process, the wait
/// would read no child and the case would fail with nobody signalled. No second child of the shell runs
/// ahead of that open, since the shell's question for the second start's words finds the descriptor.
fn killed(stage: &Stage) -> (Result<Stopped, Failed>, String, Result<(), String>) {
    let first = Mutex::new(None);
    let judged = Mutex::new(Err("no second start asked for its words".to_owned()));
    let ahead = |starts: usize| {
        if starts == 1 {
            let held = first.lock().unwrap();
            let process = held.as_ref().expect("a descriptor of the first child");
            *judged.lock().unwrap() = reaped(process);
        }
    };
    let (ended, said) = supervised_with(stage, &["serve"], &ahead, |stage| {
        let began = until("the first start", || stage.starts().first().cloned());
        let mut held = first.lock().unwrap();
        let process = held.insert(kept_threads::descriptor::of_process(began.pid).unwrap());
        let read = waitable(process).ok();
        assert_eq!(read, Some(Waitable::Runs), "the first child's descriptor");
        descriptor::signal(process, libc::SIGKILL).unwrap();
        drop(held);
        until("the second start", || stage.starts().get(1).cloned());
    });
    (ended, said, judged.into_inner().unwrap())
}

/// A clock of the tree's trait for the shell's reading: it reads `at_us`, refuses while it stands suspended,
/// counts each acknowledgement, and stays suspended behind one where it is `stuck`.
struct Scripted {
    at_us: u64,
    suspended: bool,
    stuck: bool,
    acknowledged: u32,
}

impl ServingClock for Scripted {
    fn now_us(&self) -> Option<u64> {
        (!self.suspended).then_some(self.at_us)
    }

    fn clear_suspend(&mut self) {
        self.acknowledged += 1;
        self.suspended = self.stuck;
    }
}

/// The shell's reading of its clock goes on behind a suspend. A clock that refuses until it is acknowledged
/// is acknowledged once and read again; a clock that reads is not acknowledged; and a clock that refuses
/// behind the acknowledgement as well repeats the last reading. A reading that repeated the last one at a
/// refusal and acknowledged nothing would stand still behind one suspend, so that no backoff ended.
#[test]
fn the_shell_s_reading_acknowledges_a_suspend_and_reads_again() {
    let mut clock = Scripted {
        at_us: 70,
        suspended: true,
        stuck: false,
        acknowledged: 0,
    };
    assert_eq!((reading(&mut clock, 50), clock.acknowledged), (70, 1));
    assert_eq!((reading(&mut clock, 70), clock.acknowledged), (70, 1));
    let mut failed = Scripted {
        at_us: 90,
        suspended: true,
        stuck: true,
        acknowledged: 0,
    };
    assert_eq!((reading(&mut failed, 50), failed.acknowledged), (50, 1));
}

/// The shell's policy holds the core's backoff of 1 s, its cap of 8 s and its three publish tries, with 42 s
/// behind an incarnation's last status and 10 s for a start, which sum to the restart grace of 60 s, so the
/// policy names no wait.
#[test]
fn the_shell_s_policy_states_the_two_bounds_and_sums_to_the_restart_grace() {
    let terms = POLICY.terms();
    let stated = Terms {
        backoff_us: 1_000_000,
        cap_us: 8_000_000,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: 3,
    };
    assert_eq!(terms, stated);
    assert_eq!(terms.sum_us(), Some(60_000_000));
    assert_eq!(terms.sum_us(), Some(RESTART_GRACE_US));
    assert_eq!(POLICY.wait(), None);
}

/// A child killed with `SIGKILL` is read through its descriptor as a death by signal 9 with no label, and
/// behind the backoff one child starts with a greater incarnation, while the
/// holder mark shows one child at a time and the first child reads as reaped when the shell asks for the
/// second start's words. The stop then ends the second child, whose exit names its label, and the record's
/// reader returns that start and that end as the newest. The first start's
/// line holds the tick its process started in and its command line. A shell that started the second child
/// and reaped the first right behind it would pass the holder mark and fail the read at the start.
#[test]
fn a_killed_child_s_end_is_read_as_signal_9_and_one_child_starts_with_the_next_incarnation() {
    exact_child::run(
        "bind::supervise::tests::a_killed_child_s_end_is_read_as_signal_9_and_one_child_starts_with_the_next_incarnation",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-kill");
            let clock = BootClock::default();
            let before_us = clock.now_us().expect("a reading ahead of the supervision");
            let (ended, said, reaped_first) = killed(&stage);
            let behind_us = clock.now_us().expect("a reading behind the supervision");
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            let [first, second] = &starts[..] else {
                panic!("two starts: {starts:?}");
            };
            assert!(first.incarnation < second.incarnation, "{starts:?}");
            assert_eq!(
                (first.label.as_str(), second.label.as_str()),
                ("none", "fault")
            );
            let record = stage.record();
            let [start, counts, end, restart, last_counts, stopped] = &record[..] else {
                panic!("six lines: {record:#?}");
            };
            let head = |kind: &str, began: &Began| {
                format!(
                    "{kind} volume=vol-0a incarnation={} at_us=",
                    began.incarnation
                )
            };
            assert!(start.starts_with(&head("start", first)), "{start}");
            assert_eq!(field(start, "pid="), first.pid.to_string());
            let tick = field(start, "started=");
            assert!(tick.parse::<u64>().is_ok(), "{start}");
            assert!(start.contains(" command=/bin/sh -c "), "{start}");
            let words = format!(
                " stub {} {} none serve ",
                stage.dir.display(),
                first.incarnation
            );
            // The command line's last word is the number of the status pipe's write end.
            let number = start.rsplit_once(&words).map(|(_, number)| number);
            assert!(
                number.is_some_and(|number| number.parse::<RawFd>().is_ok()),
                "{start}"
            );
            assert!(counts.starts_with(&head("counts", first)), "{counts}");
            assert!(counts.ends_with(" reports_late=none"), "{counts}");
            assert!(end.starts_with(&head("end", first)), "{end}");
            assert!(end.ends_with(" signal=9 label=none"), "{end}");
            assert!(restart.starts_with(&head("start", second)), "{restart}");
            assert_eq!(field(restart, "pid="), second.pid.to_string());
            assert!(
                last_counts.starts_with(&head("counts", second)),
                "{last_counts}"
            );
            assert!(stopped.starts_with(&head("end", second)), "{stopped}");
            assert!(stopped.ends_with(" exit=0 label=stopped"), "{stopped}");
            // The restart stands a backoff behind the end: the second incarnation is the reading of the tick
            // that started it.
            let at_us = |line: &str| field(line, "at_us=").parse::<u64>().unwrap();
            assert!(second.incarnation >= at_us(end) + BACKOFF_US, "{record:#?}");
            assert!(second.incarnation <= at_us(restart), "{record:#?}");
            // The record's times stand, in their order, between two readings of the case's own clock.
            let times = [
                before_us,
                first.incarnation,
                at_us(start),
                at_us(end),
                at_us(restart),
                at_us(stopped),
                behind_us,
            ];
            assert!(times.is_sorted(), "{times:?}");
            assert_eq!(one_at_a_time(&stage), Ok(()));
            assert_eq!(reaped_first, Ok(()), "the first child at the second start");
            assert_eq!(no_child_stands(&stage), Ok(()));
            // The reader takes the same record for its newest start and its newest end.
            let reading = newest(&stage.state).unwrap();
            let started = reading
                .start
                .map(|start| (start.incarnation.get(), start.pid));
            assert_eq!(started, Some((second.incarnation, second.pid)));
            let ended = (reading.end).map(|end| (end.incarnation.get(), end.waited, end.label));
            let stopped = EndLabel::Known(Some(Ended::Stopped));
            let stop = (second.incarnation, Waited::Exit(0), stopped);
            assert_eq!(ended, Some(stop));
            let opened = fs::read_to_string(stage.state.join(OPEN_NAME)).unwrap();
            let line = format!(
                "open volume=vol-0a incarnation={} opened-cold tenure=1.1\n",
                second.incarnation
            );
            assert_eq!(opened, line);
        },
    );
}

/// Control: a shell that gives the core a child's end ahead of the wait that reaps it starts the next child
/// while the killed one still stands in the process table, and both judges refuse the run: the holder mark,
/// and the read of the first child at the second start, which finds it ended and unreaped.
#[test]
fn control_a_shell_that_starts_ahead_of_the_wait_fails_one_child_at_a_time() {
    exact_child::run(
        "bind::supervise::tests::control_a_shell_that_starts_ahead_of_the_wait_fails_one_child_at_a_time",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-unreaped");
            PLANT.set(Some(Plant::StartsUnreaped));
            let (ended, _, reaped_first) = killed(&stage);
            PLANT.set(None);
            reap_left();
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let starts = stage.starts();
            let [first, second] = &starts[..] else {
                panic!("two starts: {starts:?}");
            };
            let refusal = format!(
                "one child of a volume at a time: {} beside {}",
                second.incarnation, first.pid
            );
            assert_eq!(one_at_a_time(&stage), Err(refusal));
            let unreaped = "the earlier child stood unreaped at the next start".to_owned();
            assert_eq!(reaped_first, Err(unreaped));
        },
    );
}

/// A stop reaches a child whatever state of `SIGTERM` the supervisor's process handed down: with the signal
/// ignored in the case's process, and then blocked on its thread as well, the stub takes the forwarded stop
/// by its trap and exits 0. A launch that left the child the inherited action would give `sh` a signal it
/// cannot trap, and one that left the mask would leave the signal pending: the child would not end, and the
/// case's process would run into its deadline.
#[test]
fn a_stop_reaches_a_child_whatever_state_of_sigterm_its_starter_handed_down() {
    exact_child::run(
        "bind::supervise::tests::a_stop_reaches_a_child_whatever_state_of_sigterm_its_starter_handed_down",
        Duration::from_secs(20),
        || {
            // SAFETY: `signal` takes its arguments by value and changes this process's action for `SIGTERM`.
            let ignored = unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
            assert_ne!(ignored, libc::SIG_ERR);
            for (tag, blocked) in [("supervise-ignored", false), ("supervise-blocked", true)] {
                if blocked {
                    let term = crate::net::serving::only(libc::SIGTERM);
                    // SAFETY: `pthread_sigmask` reads `term`, which outlives the call, and writes no earlier
                    // mask through its null third argument.
                    let masked = unsafe {
                        libc::pthread_sigmask(
                            libc::SIG_BLOCK,
                            &raw const term,
                            std::ptr::null_mut(),
                        )
                    };
                    assert_eq!(masked, 0);
                }
                let stage = Stage::new(tag);
                let (ended, said) = supervised(&stage, &["serve"], |stage| {
                    until("the start", || stage.starts().first().cloned());
                });
                assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
                assert_eq!(said, "");
                let record = stage.record();
                let stopped = record.last().expect("the record's end line");
                assert!(stopped.ends_with(" exit=0 label=stopped"), "{stopped}");
                assert_eq!(no_child_stands(&stage), Ok(()));
            }
        },
    );
}

/// A stop is forwarded to the running child, the child is reaped, and the shell returns with no process
/// left: the child takes a second to end behind its stop request, and the shell's return follows that end.
#[test]
fn a_stop_is_forwarded_the_child_is_reaped_and_the_shell_leaves_no_process() {
    exact_child::run(
        "bind::supervise::tests::a_stop_is_forwarded_the_child_is_reaped_and_the_shell_leaves_no_process",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-stop");
            let (ended, said) = supervised(&stage, &["linger"], |stage| {
                until("the start", || stage.starts().first().cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            assert_eq!(no_child_stands(&stage), Ok(()));
            let (starts, record) = (stage.starts(), stage.record());
            assert_eq!(starts.len(), 1, "{starts:?}");
            let [_, _, stopped] = &record[..] else {
                panic!("three lines: {record:#?}");
            };
            assert!(stopped.ends_with(" exit=0 label=stopped"), "{stopped}");
        },
    );
}

/// Control: a shell that exits on the forwarded stop, ahead of its child's end, leaves that child standing,
/// and the judge of a stop refuses the run.
#[test]
fn control_a_shell_that_exits_ahead_of_its_child_s_end_fails_a_stop_leaves_no_child() {
    exact_child::run(
        "bind::supervise::tests::control_a_shell_that_exits_ahead_of_its_child_s_end_fails_a_stop_leaves_no_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-left");
            PLANT.set(Some(Plant::ExitsAheadOfTheEnd));
            let (ended, _) = supervised(&stage, &["linger"], |stage| {
                until("the start", || stage.starts().first().cloned());
            });
            PLANT.set(None);
            let judged = no_child_stands(&stage);
            reap_left();
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let pid = stage.starts()[0].pid;
            let refusal = format!("a stop leaves no child: the child {pid} still stands");
            assert_eq!(judged, Err(refusal));
        },
    );
}

/// What the kernel says of the task at `path`, a process's or a thread's directory below `/proc`: its state, its
/// parent, its signals and the kernel function it waits in. A task that is gone has none of them.
fn told(path: &str) -> String {
    let named = ["State", "PPid", "Sig", "ShdPnd"];
    let status = fs::read_to_string(format!("{path}/status")).unwrap_or_default();
    let lines = status
        .lines()
        .filter(|line| named.iter().any(|name| line.starts_with(name)));
    let lines: Vec<&str> = lines.collect();
    let waits = fs::read_to_string(format!("{path}/wchan"));
    format!("{path} {lines:?} waits in {waits:?}")
}

/// The judge of a child at the end of `starter`, the thread that launched it (ORPHAN-ENDS): inside `bound`, `child`
/// ends with exit 0, the stub's answer to `SIGTERM`, and is reaped here. A child that still runs at the bound is told,
/// with the child's own children, or the error of their list, and with the starter: the kernel sends the signal once
/// the thread's exit lets go of its children, which can be later than a join returns. The child is sent its `SIGTERM` through its descriptor,
/// so that no stub is left.
fn ended_with_its_starter(
    child: &Child,
    starter: libc::pid_t,
    bound: Duration,
) -> Result<(), String> {
    let process = [(Some(child.descriptor.as_raw_fd()), libc::POLLIN)];
    let until = Instant::now() + bound;
    let ended = loop {
        let left = until.saturating_duration_since(Instant::now());
        let polled = descriptor::poll(process, left);
        let [ended] = polled.map_err(|error| format!("the poll of the child: {error}"))?;
        if ended || left.is_zero() {
            break ended;
        }
    };
    if !ended {
        let pid = child.pid;
        let below = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"));
        let below = below.map(|below| {
            let below = below.split_whitespace();
            let below: Vec<String> = below.map(|pid| told(&format!("/proc/{pid}"))).collect();
            below
        });
        eprintln!(
            "behind its starter's end: {}; its children {below:#?}; its starter {}",
            told(&format!("/proc/{pid}")),
            told(&format!("/proc/self/task/{starter}")),
        );
        let sent = descriptor::signal(&child.descriptor, libc::SIGTERM);
        sent.map_err(|error| format!("the stop of a child that outlived its starter: {error}"))?;
    }
    let waited = descriptor::wait(&child.descriptor, true);
    let status = waited.map_err(|error| format!("the wait for the child's end: {error}"))?;
    match (ended, status.and_then(|status| status.code())) {
        (false, _) => Err("the child outlived the thread that started it".to_owned()),
        (true, Some(0)) => Ok(()),
        (true, _) => Err(format!(
            "the child ended otherwise than by its answer to `SIGTERM`: {status:?}"
        )),
    }
}

/// The premise of a starter's end: an exec of `/bin/sh` leaves this process's SELinux domain as it is. The kernel
/// drops a request for a signal at the starter's end where the exec changes the domain, so no launch of the stub
/// holds one there. The installed policy and the unit decide whether one does; `docs/agents/ci.md` states the
/// unit's form that kept the domain on the hosts it names.
///
/// Where this process's domain does not read, the premise stays unchecked, and the case judges the child's end.
fn an_exec_keeps_the_domain() {
    crate::exact_child::child_only();
    let text = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes);
        text.trim_matches(['\0', '\n']).to_owned()
    };
    let Ok(own) = fs::read("/proc/self/attr/current") else {
        return;
    };
    let own = text(&own);
    let words = "read -r domain < /proc/$$/attr/current; echo \"$domain\"";
    let started = std::process::Command::new("/bin/sh")
        .args(["-c", words])
        .output();
    let started = text(&started.expect("premise: /bin/sh starts").stdout);
    assert_eq!(
        started, own,
        "premise: /bin/sh runs in the domain of this process; name /usr/bin/bash as the program of the suite's unit"
    );
}

/// The history of a starter's end: a second thread launches the stub with its serving act, under `plant`,
/// lives until the stub's start line stands, which the stub writes behind its trap of `SIGTERM`, and ends
/// with the child handed back. The case's thread then judges the child's end inside `bound`
/// ([`ended_with_its_starter`]).
fn orphaned(stage: &Stage, plant: Option<Plant>, bound: Duration) -> Result<(), String> {
    let dir = stage.dir.as_os_str().to_owned();
    let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
    let own = ["1", "none", "serve"].map(OsString::from);
    let words: Vec<OsString> = words.chain([dir]).chain(own).collect();
    let (child, starter) = std::thread::scope(|scope| {
        let starter = scope.spawn(|| {
            PLANT.set(plant);
            // SAFETY: the call takes no argument and returns the calling thread's ID.
            let own = unsafe { libc::gettid() };
            let first = Incarnation::new(1).unwrap();
            let launched = launch(
                Path::new("/bin/sh"),
                &|_| words.clone(),
                (first, false),
                None,
            );
            let Launch::Started(child) = launched else {
                panic!("the stub's launch: {launched:?}");
            };
            until("the start", || stage.starts().first().cloned());
            (child, own)
        });
        starter.join().expect("the thread that started the child")
    });
    ended_with_its_starter(&child, starter, bound)
}

/// A child takes `SIGTERM` at the end of the thread that started it (ORPHAN-ENDS): a thread launches the
/// stub, which serves until it is stopped, and ends once the stub's trap stands; no stop is forwarded and
/// no descriptor is signalled, and the wait through the child's descriptor returns exit 0, the stub's answer
/// to `SIGTERM`. A launch whose hook asked the kernel for no signal would leave the stub serving behind its
/// starter.
#[test]
fn a_child_takes_sigterm_at_the_end_of_the_thread_that_started_it() {
    exact_child::run(
        "bind::supervise::tests::a_child_takes_sigterm_at_the_end_of_the_thread_that_started_it",
        CHILD_DEADLINE,
        || {
            an_exec_keeps_the_domain();
            let stage = Stage::new("supervise-orphan");
            assert_eq!(orphaned(&stage, None, REACHED), Ok(()));
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

/// Control: a launch whose hook leaves out the request for a signal at its starter's end starts a child
/// that serves on behind the thread that started it, and the judge refuses the run at its bound. The judge
/// then stops the stub itself, so the control leaves no process either.
#[test]
fn control_a_hook_that_asks_for_no_signal_leaves_its_child_behind_its_starter_s_end() {
    exact_child::run(
        "bind::supervise::tests::control_a_hook_that_asks_for_no_signal_leaves_its_child_behind_its_starter_s_end",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-unasked");
            let judged = orphaned(&stage, Some(Plant::AsksNoSignal), Duration::from_secs(1));
            let refusal = "the child outlived the thread that started it".to_owned();
            assert_eq!(judged, Err(refusal));
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

/// An exit code names the label the caller's table gives it, the next start carries that label, an exit
/// code the table reads under the carried label keeps it, and behind the exit the table reads as the
/// volume's last end the shell starts no child, says which exit ended it, and ends by itself: the script
/// asks for no stop until the lock of the state directory is free, which it is only behind the
/// supervision's return. A shell that dropped the label a start carried would write the second end with no
/// label, and one that waited for a stop behind the last end would hold the lock until the script gave up.
#[test]
fn an_exit_code_names_its_label_and_the_volume_s_last_end_starts_no_child() {
    exact_child::run(
        "bind::supervise::tests::an_exit_code_names_its_label_and_the_volume_s_last_end_starts_no_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-last");
            let volume = VolumeId::new("vol-0a").unwrap();
            let acts = ["exit-4", "exit-1", "exit-9"];
            let (ended, said) = supervised(&stage, &acts, |stage| {
                // The supervisor holds its lock once a child has started.
                until("the first start", || stage.starts().first().cloned());
                until("the supervision's own return", || {
                    let free = Record::open(&stage.state, volume);
                    free.ok().flatten().map(drop)
                });
            });
            assert!(matches!(ended, Ok(Stopped::Last(9))), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            let labels: Vec<&str> = starts.iter().map(|began| began.label.as_str()).collect();
            assert_eq!(labels, ["none", "held", "held"], "{starts:?}");
            let record = stage.record();
            let ends: Vec<&String> = (record.iter())
                .filter(|line| line.starts_with("end "))
                .collect();
            let [held, kept, last] = &ends[..] else {
                panic!("three ends: {record:#?}");
            };
            assert!(held.ends_with(" exit=4 label=held"), "{held}");
            assert!(kept.ends_with(" exit=1 label=held"), "{kept}");
            assert!(last.ends_with(" exit=9 label=fault"), "{last}");
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

#[test]
fn a_child_that_ends_as_planned_starts_again_behind_the_first_backoff() {
    exact_child::run(
        "bind::supervise::tests::a_child_that_ends_as_planned_starts_again_behind_the_first_backoff",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-planned");
            let planned = "exit-11";
            let acts = [
                planned, planned, planned, planned, planned, planned, planned, planned, "serve",
            ];
            let (ended, said) = supervised(&stage, &acts, |stage| {
                until("the ninth start", || stage.starts().get(8).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let record = stage.record();
            let ends: Vec<&String> = (record.iter())
                .filter(|line| line.starts_with("end "))
                .collect();
            let starts = stage.starts();
            assert_eq!((ends.len(), starts.len()), (9, 9), "{record:#?}");
            for end in &ends[..8] {
                assert!(end.ends_with(" exit=11 label=rerun"), "{end}");
            }
            let labels: Vec<&str> = starts.iter().map(|began| began.label.as_str()).collect();
            assert_eq!(labels[1..], ["rerun"; 8], "{starts:?}");
            let waits_us: Vec<u64> = (ends.iter().zip(&starts[1..]))
                .map(|(end, next)| next.incarnation - field(end, "at_us=").parse::<u64>().unwrap())
                .collect();
            assert!(
                waits_us.iter().all(|wait| *wait >= BACKOFF_US),
                "{waits_us:?}"
            );
            let least_behind_the_fourth_end = waits_us[3..].iter().min().unwrap();
            assert!(
                *least_behind_the_fourth_end < 4 * BACKOFF_US,
                "{waits_us:?}"
            );
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

/// A supervision over a stage with no key file whose program is a link to `sh` that is gone from the second
/// start on, each child taking the act `first`, stopped once `starts` starts were asked for, with `err` as
/// the shell's error stream. Returns the stage and each start's incarnation and label.
fn unstarted_over(
    name: &str,
    first: &str,
    starts: usize,
    err: &mut dyn io::Write,
) -> (Stage, Vec<(u64, Option<Ended>)>) {
    let stage = Stage::new(name);
    let program = stage.dir.join("sh");
    std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
    let stop = AtomicBool::new(false);
    let asked = RefCell::new(Vec::new());
    let cell = StatusCell::default();
    let read = RefCell::new(Vec::new());
    let words = |incarnation: Incarnation, ended: Option<Ended>, _: bool, status: RawFd| {
        let mut asked = asked.borrow_mut();
        asked.push((incarnation.get(), ended));
        read.borrow_mut().push(cell.unstarted());
        if asked.len() == 2 {
            fs::remove_file(&program).unwrap();
        }
        if asked.len() >= starts {
            stop.store(true, Ordering::Release);
        }
        let dir = stage.dir.as_os_str().to_owned();
        let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
        let (incarnation, status) = (incarnation.get().to_string(), status.to_string());
        let own = [incarnation.as_str(), word(ended), first, status.as_str()];
        words.chain([dir]).chain(own.map(OsString::from)).collect()
    };
    let ended = supervise(Supervision {
        state: &stage.state,
        volume: stage.volume(),
        instance: instance(),
        program: Program {
            path: &program,
            words: &words,
            exited: &exited,
        },
        policy: policy(),
        time: &Source::INITIAL,
        cell: &cell,
        ranges: &[],
        stop: &stop,
        err,
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    let unsent: Vec<bool> = (0..starts).map(|ended| ended >= 3).collect();
    assert_eq!(
        read.into_inner(),
        unsent,
        "the starts that ended with no status"
    );
    (stage, asked.into_inner())
}

/// [`unstarted_over`] an error stream that keeps each write apart. Returns the stage, each start's
/// incarnation and label, and the shell's writes behind its first, which is held to the refused read's line,
/// whole in one write.
fn unstarted(name: &str, first: &str, starts: usize) -> (Stage, Vec<(u64, Option<Ended>)>, Writes) {
    let mut err = Writes::default();
    let (stage, asked) = unstarted_over(name, first, starts, &mut err);
    let first = err.0.first().map(|write| String::from_utf8_lossy(write));
    assert_eq!(
        first.as_deref(),
        Some(NO_AGENT),
        "the shell's first write is the refused read's line"
    );
    let said = String::from_utf8(err.0.concat()).unwrap();
    behind_the_refusal(&said).unwrap_or_else(|refused| panic!("{refused}"));
    err.0.remove(0);
    (stage, asked, err)
}

/// A start that makes no child is answered with that start's end under the label the start carried: the
/// first child ends held, the program is gone at each later start, and every later start still carries the
/// hold's label, with a greater incarnation each time and a line of the shell for each start that made no
/// child. The case's error stream keeps each write apart, as a writer that takes a line whole or refuses it
/// does: each of the shell's lines reaches it in one write, its line feed with it. A shell that handed a
/// line over in parts would make more writes than lines.
#[test]
fn a_start_that_makes_no_child_is_answered_under_the_label_it_carried() {
    exact_child::run(
        "bind::supervise::tests::a_start_that_makes_no_child_is_answered_under_the_label_it_carried",
        CHILD_DEADLINE,
        || {
            let (stage, asked, writes) = unstarted("supervise-unstarted", "exit-4", 4);
            let labels: Vec<Option<Ended>> = asked.iter().map(|(_, ended)| *ended).collect();
            let held = Some(Ended::Held);
            assert_eq!(labels, [None, held, held, held]);
            assert!(
                asked.is_sorted_by(|(earlier, _), (later, _)| earlier < later),
                "{asked:?}"
            );
            let lines: Vec<&str> = (writes.0.iter())
                .map(|write| std::str::from_utf8(write).unwrap())
                .collect();
            assert_eq!(lines.len(), 3, "{lines:?}");
            for (line, (incarnation, _)) in lines.iter().zip(&asked[1..]) {
                let opening = format!(
                    "kestrike-owner: supervise: incarnation {incarnation} did not start, and no child stands: "
                );
                assert!(line.starts_with(&opening), "{line}");
                assert_eq!(line.find('\n'), Some(line.len() - 1), "{line:?}");
            }
            let record = stage.record();
            let [start, _, end] = &record[..] else {
                panic!("three lines: {record:#?}");
            };
            assert!(
                start.starts_with("start volume=vol-0a incarnation="),
                "{start}"
            );
            assert!(end.ends_with(" exit=4 label=held"), "{end}");
        },
    );
}

/// A line that the error stream answers as interrupted is offered once, and the shell goes on. Over a
/// stream that takes nothing and answers `Interrupted`, a supervision of one start that made a child and
/// three that made none runs to its stop: each later start carries the label of the first child's end, the
/// record holds that child's three lines, and the stream was offered four lines, each once and whole, the
/// refused read's and one for each start that made no child, in that order. A shell that handed a line to
/// `write_all` would offer it again behind each interruption: the stream ends such a writer at a line's
/// third offer, and the case would count twelve offers.
#[test]
fn a_line_the_error_stream_answers_as_interrupted_is_offered_once_and_the_shell_goes_on() {
    exact_child::run(
        "bind::supervise::tests::a_line_the_error_stream_answers_as_interrupted_is_offered_once_and_the_shell_goes_on",
        CHILD_DEADLINE,
        || {
            let mut err = Interrupts::default();
            let (stage, asked) =
                unstarted_over("supervise-interrupted-line", "exit-4", 4, &mut err);
            let labels: Vec<Option<Ended>> = asked.iter().map(|(_, ended)| *ended).collect();
            let held = Some(Ended::Held);
            assert_eq!(labels, [None, held, held, held]);
            let offered: Vec<&str> = (err.0.iter())
                .map(|offer| std::str::from_utf8(offer).unwrap())
                .collect();
            assert_eq!(offered.len(), 4, "one offer a line: {offered:#?}");
            assert_eq!(offered[0], NO_AGENT);
            for (line, (incarnation, _)) in offered[1..].iter().zip(&asked[1..]) {
                let opening = format!(
                    "kestrike-owner: supervise: incarnation {incarnation} did not start, and no child stands: "
                );
                assert!(line.starts_with(&opening), "{line}");
                assert_eq!(line.find('\n'), Some(line.len() - 1), "{line:?}");
            }
            let record = stage.record();
            let [start, _, end] = &record[..] else {
                panic!("three lines: {record:#?}");
            };
            assert!(
                start.starts_with("start volume=vol-0a incarnation="),
                "{start}"
            );
            assert!(end.ends_with(" exit=4 label=held"), "{end}");
        },
    );
}

#[test]
fn starts_that_make_no_child_behind_a_planned_end_double_their_backoff() {
    exact_child::run(
        "bind::supervise::tests::starts_that_make_no_child_behind_a_planned_end_double_their_backoff",
        CHILD_DEADLINE,
        || {
            let (stage, asked, writes) = unstarted("supervise-planned-unstarted", "exit-11", 6);
            let labels: Vec<Option<Ended>> = asked.iter().map(|(_, ended)| *ended).collect();
            let rerun = Some(Ended::Rerun);
            assert_eq!(labels, [None, rerun, rerun, rerun, rerun, rerun]);
            assert_eq!(
                writes.0.len(),
                5,
                "one line for each start that made no child"
            );
            let record = stage.record();
            let end = record.last().expect("the first child's end");
            assert!(end.ends_with(" exit=11 label=rerun"), "{record:#?}");
            let waits_us: Vec<u64> = asked[1..]
                .windows(2)
                .map(|two| two[1].0 - two[0].0)
                .collect();
            for (wait, least) in waits_us.iter().zip([1, 2, 4, 8]) {
                assert!(*wait >= least * BACKOFF_US, "{waits_us:?}");
            }
            assert_eq!(waits_us.len(), 4);
        },
    );
}

#[test]
fn the_start_behind_a_signal_takes_fault_and_one_behind_an_exit_with_no_label_takes_none() {
    exact_child::run(
        "bind::supervise::tests::the_start_behind_a_signal_takes_fault_and_one_behind_an_exit_with_no_label_takes_none",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-signal-label");
            let (ended, said) = supervised(&stage, &["b,w=ends,s", "exit-7", "serve"], |stage| {
                until("the first start", || stage.starts().first().cloned());
                stage.make(ENDS);
                until("the third start", || stage.starts().get(2).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            let labels: Vec<&str> = starts.iter().map(|began| began.label.as_str()).collect();
            assert_eq!(labels, ["none", "fault", "none"]);
        },
    );
}

fn asked_over(
    name: &str,
    acts: &[&str],
    gone: usize,
    exited: &dyn Fn(i32, Option<Ended>) -> Exited,
) -> Vec<(Option<Ended>, bool)> {
    asked_of(name, acts, gone, exited, &[])
}

fn asked_of(
    name: &str,
    acts: &[&str],
    gone: usize,
    exited: &dyn Fn(i32, Option<Ended>) -> Exited,
    ranges: &[VolumeId],
) -> Vec<(Option<Ended>, bool)> {
    let stage = Stage::new(name);
    let program = stage.dir.join("sh");
    std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
    let stop = AtomicBool::new(false);
    let asked = RefCell::new(Vec::new());
    let words = |incarnation: Incarnation, ended: Option<Ended>, unsettled: bool, sink: RawFd| {
        let mut asked = asked.borrow_mut();
        let act = acts[asked.len()];
        if asked.len() == gone {
            fs::remove_file(&program).unwrap();
        }
        asked.push((ended, unsettled));
        if asked.len() == acts.len() {
            stop.store(true, Ordering::Release);
        }
        let mut frame = [0; STATUS_LEN];
        let named = (
            ShardGeneration::new(1).unwrap(),
            ActivatedEpoch::new(2).unwrap(),
        );
        let second = ranges.get(1).copied();
        let ahead = if second.is_some() { 5 } else { 0 };
        let run = Incarnation::new(incarnation.get() + ahead).unwrap();
        let own = status(run, Phase::Serving, ended);
        let serving = Status {
            tenure: Some(named),
            volume: second.unwrap_or(own.volume),
            shard: second.map_or(own.shard, |_| Shard::new(2).unwrap()),
            ..own
        };
        assert_eq!(encode_status(&serving, &mut frame), Ok(STATUS_LEN));
        let incarnation = incarnation.get().to_string();
        fs::write(
            stage.dir.join(format!("frame-{incarnation}-serving")),
            frame,
        )
        .unwrap();
        let dir = stage.dir.as_os_str().to_owned();
        let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
        let sink = sink.to_string();
        let own = [incarnation.as_str(), word(ended), act, sink.as_str()];
        words.chain([dir]).chain(own.map(OsString::from)).collect()
    };
    let mut err = Vec::new();
    let ended = supervise(Supervision {
        state: &stage.state,
        volume: VolumeId::new("vol-0a").unwrap(),
        instance: instance(),
        program: Program {
            path: &program,
            words: &words,
            exited,
        },
        policy: policy(),
        time: &Source::INITIAL,
        cell: &StatusCell::default(),
        ranges,
        stop: &stop,
        err: &mut err,
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    assert_eq!(no_child_stands(&stage), Ok(()));
    asked.into_inner()
}

#[test]
fn each_start_s_words_take_the_core_s_label_and_its_unsettled_state() {
    exact_child::run(
        "bind::supervise::tests::each_start_s_words_take_the_core_s_label_and_its_unsettled_state",
        CHILD_DEADLINE,
        || {
            let labelled = |code: i32, carried: Option<Ended>| {
                let label = match code {
                    11 => Some(Ended::RoleChanged),
                    12 => Some(Ended::Takeover),
                    code => return exited(code, carried),
                };
                Exited {
                    label,
                    last: false,
                    planned: false,
                }
            };
            let acts = ["exit-11", "exit-12", "exit-4", "exit-4"];
            let asked = asked_over("supervise-unsettled", &acts, acts.len(), &labelled);
            let expected = [
                (None, true),
                (Some(Ended::RoleChanged), false),
                (Some(Ended::Takeover), true),
                (Some(Ended::Held), true),
            ];
            assert_eq!(asked, expected);
        },
    );
}

#[test]
fn a_signal_s_label_stands_in_the_words_and_the_core_reads_no_label() {
    exact_child::run(
        "bind::supervise::tests::a_signal_s_label_stands_in_the_words_and_the_core_reads_no_label",
        CHILD_DEADLINE,
        || {
            let fault = Some(Ended::Fault);
            let kept = [(None, true), (fault, false), (fault, true), (fault, true)];
            let acts = ["f=serving,s", "exit-1", "exit-1", "serve"];
            let asked = asked_over("supervise-signal-kept", &acts, acts.len(), &exited);
            assert_eq!(asked, kept, "a code that keeps the label of its start");
            let asked = asked_over("supervise-signal-gone", &acts, 1, &exited);
            assert_eq!(asked, kept, "a start that makes no child");
            let acts = ["f=serving,s", "exit-7", "serve"];
            let asked = asked_over("supervise-signal-over", &acts, acts.len(), &exited);
            let over = [(None, true), (fault, false), (None, true)];
            assert_eq!(asked, over, "a code with no label");
        },
    );
}

#[test]
fn a_served_child_that_ends_unplanned_shows_its_successor_fault_and_one_that_ends_as_planned_rerun()
{
    exact_child::run(
        "bind::supervise::tests::a_served_child_that_ends_unplanned_shows_its_successor_fault_and_one_that_ends_as_planned_rerun",
        CHILD_DEADLINE,
        || {
            let shown = |acts: &[&'static str]| -> Vec<Option<Ended>> {
                let asked = asked_over("supervise-unplanned", acts, acts.len(), &exited);
                asked.into_iter().map(|(ended, _)| ended).collect()
            };
            let (rerun, fault) = (Some(Ended::Rerun), Some(Ended::Fault));
            assert_eq!(shown(&["f=serving,x=3", "serve"]), [None, fault]);
            assert_eq!(shown(&["f=serving,x=11", "serve"]), [None, rerun]);
            assert_eq!(
                shown(&["exit-3", "serve"]),
                [None, rerun],
                "no tenure served"
            );
            let kept = ["f=serving,x=3", "exit-1", "f=serving,x=11", "serve"];
            assert_eq!(shown(&kept), [None, fault, fault, rerun]);
        },
    );
}

#[test]
fn a_child_whose_second_range_served_and_that_ends_unplanned_shows_its_successor_fault() {
    exact_child::run(
        "bind::supervise::tests::a_child_whose_second_range_served_and_that_ends_unplanned_shows_its_successor_fault",
        CHILD_DEADLINE,
        || {
            let ranges = the_ranges();
            let shown = |acts: &[&'static str]| -> Vec<Option<Ended>> {
                let name = "supervise-unplanned-ranges";
                let asked = asked_of(name, acts, acts.len(), &exited, &ranges);
                asked.into_iter().map(|(ended, _)| ended).collect()
            };
            let (rerun, fault) = (Some(Ended::Rerun), Some(Ended::Fault));
            assert_eq!(shown(&["f=serving,x=3", "serve"]), [None, fault]);
            assert_eq!(shown(&["f=serving,x=11", "serve"]), [None, rerun]);
            let unserved = ["f=serving,x=11", "exit-3", "serve"];
            assert_eq!(
                shown(&unserved),
                [None, rerun, rerun],
                "no range served since the second start"
            );
        },
    );
}

/// A `/proc` that cannot pass the descriptor module's checks makes no child (DESCRIPTOR-OR-NO-CHILD). With
/// `openat2` answered `EACCES` on the case's thread, as a host's system call policy can answer it, the
/// checks' first lookup beneath `/proc` is refused, and the launch answers as one that made no child: the
/// program, which would make a file, has not run, and the process has no child to wait for. On the
/// launch's path the descriptor module's lookups beneath `/proc` are the one caller of `openat2`: the spawn
/// makes none, so a launch that checked `/proc` behind its spawn would make the child and answer as a
/// launch that holds no descriptor of it.
#[test]
fn a_proc_that_refuses_the_descriptor_s_checks_makes_no_child() {
    exact_child::run(
        "bind::supervise::tests::a_proc_that_refuses_the_descriptor_s_checks_makes_no_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-proc");
            let made = stage.dir.join("made");
            let words = ["-c", ": > \"$1\"", "stub"].map(OsString::from);
            let words: Vec<OsString> = (words.into_iter())
                .chain([made.clone().into_os_string()])
                .collect();
            let first = Incarnation::new(1).unwrap();
            refuse(libc::SYS_openat2, libc::EACCES);
            let launched = launch(
                Path::new("/bin/sh"),
                &|_| words.clone(),
                (first, false),
                None,
            );
            let Launch::None(refused) = launched else {
                panic!("a launch under a `/proc` that refuses the checks: {launched:?}");
            };
            // SAFETY: `waitpid` for any child, with `WNOHANG` and a null status pointer, writes nothing.
            let waited = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
            let no_child = io::Error::last_os_error().raw_os_error();
            assert_eq!((waited, no_child), (-1, Some(libc::ECHILD)), "{refused}");
            assert!(!made.exists(), "the program ran: {refused}");
        },
    );
}

/// The open file holds the newest open line the child printed, whole, and a line of another tag neither
/// counts as an open line nor is dropped: it goes into the record as the child wrote it. An entry that
/// stands at the open file's staging name ahead of the supervision, as a replacement that was cut short
/// leaves one, does not keep the open file from being replaced, and behind it the state directory holds,
/// beside the owner lock's file that the shell's one read made, the record and the open file alone. The
/// script stops the supervision once the stub's start line stands, which the stub writes behind its lines
/// and its trap.
#[test]
fn the_open_file_holds_the_newest_open_line_and_a_line_of_another_tag_goes_into_the_record() {
    exact_child::run(
        "bind::supervise::tests::the_open_file_holds_the_newest_open_line_and_a_line_of_another_tag_goes_into_the_record",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-lines");
            let open = stage.state.join(OPEN_NAME);
            let stale = stage.state.join(format!("{OPEN_NAME}{STAGING_SUFFIX}"));
            fs::write(stale, "a replacement that was cut short").unwrap();
            let (ended, said) = supervised(&stage, &["lines"], |stage| {
                until("the start", || stage.starts().first().cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let incarnation = stage.starts()[0].incarnation;
            let opened = fs::read_to_string(&open).unwrap();
            let newest =
                format!("open volume=vol-0a incarnation={incarnation} opened-cold tenure=2.1\n");
            assert_eq!(opened, newest);
            let record = stage.record();
            let [start, line, _, end] = &record[..] else {
                panic!("four lines: {record:#?}");
            };
            assert!(start.starts_with("start "), "{start}");
            let head = format!("line volume=vol-0a incarnation={incarnation} at_us=");
            assert!(line.starts_with(&head), "{line}");
            assert!(
                line.ends_with(" text=registrant volume=vol-0a key=7"),
                "{line}"
            );
            assert!(end.ends_with(" exit=0 label=stopped"), "{end}");
            assert!(
                !record.iter().any(|line| line.contains("text=open ")),
                "{record:#?}"
            );
            let mut names: Vec<OsString> = fs::read_dir(&stage.state)
                .unwrap()
                .map(|entry| entry.expect("an entry of the state directory").file_name())
                .collect();
            names.sort();
            assert_eq!(names, ["bind.lock", OPEN_NAME, RECORD_NAME]);
        },
    );
}

/// A held incarnation's refused open line stands in the open file alone, and there until the next open line.
/// The first child prints the line and ends held. With the second child started and silent, the open file
/// still holds the line, and the reading that `status` prints holds the second start and the first end with
/// no line of it. The third child's open line then replaces it. A shell that wrote an open line into the
/// record would leave a `line` of the first start, and one that emptied the open file at a start would lose
/// the held incarnation's line while its successor runs.
#[test]
fn a_held_incarnation_s_refused_open_line_stands_in_the_open_file_until_the_next_open_line_and_in_no_reading()
 {
    exact_child::run(
        "bind::supervise::tests::a_held_incarnation_s_refused_open_line_stands_in_the_open_file_until_the_next_open_line_and_in_no_reading",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-held-open");
            let open = stage.state.join(OPEN_NAME);
            let acts = ["held", "t,b,w=go,x=4", "serve"];
            let (ended, said) = supervised(&stage, &acts, |stage| {
                let second = until("the second start", || stage.starts().get(1).cloned());
                let first = stage.starts()[0].clone();
                let refused = format!(
                    "open volume=vol-0a incarnation={} refused LoadRefusal::Unreadable unread_units=1\n",
                    first.incarnation
                );
                assert_eq!(fs::read_to_string(&open).unwrap(), refused);
                let of = |kind: &str, began: &Began| {
                    let head = format!("{kind} volume=vol-0a incarnation={} ", began.incarnation);
                    stage.recorded(&head, "")
                };
                let (end, start) = (of("end", &first), of("start", &second));
                let printed = format!(
                    "start volume=vol-0a incarnation={} at_us={} pid={} phase=none\n\
                     end volume=vol-0a incarnation={} at_us={} exit=4 label=held withdrawal=none\n",
                    second.incarnation,
                    field(&start, "at_us="),
                    second.pid,
                    first.incarnation,
                    field(&end, "at_us="),
                );
                assert_eq!(newest(&stage.state).unwrap().to_string(), printed);
                assert!(
                    !stage.record().iter().any(|line| line.starts_with("line ")),
                    "the record keeps no line of a child that printed its open line alone"
                );
                assert_eq!(fs::read_to_string(&open).unwrap(), refused);
                stage.make("go");
                let third = until("the third start", || stage.starts().get(2).cloned());
                let cold = format!(
                    "open volume=vol-0a incarnation={} opened-cold tenure=1.1\n",
                    third.incarnation
                );
                until("the third child's open line", || {
                    (fs::read_to_string(&open).ok()? == cold).then_some(())
                });
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
        },
    );
}

/// A second supervisor of one state directory is refused at the lock of that directory, ahead of its first
/// child: it asks for no command line and makes no record. The record's name is no part of the lock: with
/// the record renamed away under the first supervisor, and then removed, a second one is refused alike and
/// no record appears at the name. A lock on the record's file would leave the name free behind the rename,
/// and the second supervisor would make a record there, lock it and start a child.
#[test]
fn a_second_supervisor_of_one_state_directory_is_refused_ahead_of_its_first_child() {
    exact_child::run(
        "bind::supervise::tests::a_second_supervisor_of_one_state_directory_is_refused_ahead_of_its_first_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-second");
            let volume = VolumeId::new("vol-0a").unwrap();
            let named = stage.state.join(RECORD_NAME);
            let first = record_of(&stage, volume);
            let second = || {
                let stop = AtomicBool::new(false);
                let mut err = Vec::new();
                let cell = StatusCell::default();
                let ended = supervise(Supervision {
                    state: &stage.state,
                    volume,
                    instance: instance(),
                    program: Program {
                        path: Path::new("/bin/sh"),
                        words: &|_, _, _, _| panic!("a refused supervisor starts no child"),
                        exited: &exited,
                    },
                    policy: policy(),
                    time: &Source::INITIAL,
                    cell: &cell,
                    ranges: &[],
                    stop: &stop,
                    err: &mut err,
                });
                assert!(matches!(ended, Err(Failed::Supervised)), "{ended:?}");
                assert_eq!(err, b"");
                assert_eq!(cell.take(), None);
            };
            second();
            assert_eq!(stage.record(), Vec::<String>::new());
            let rotated = stage.state.join("supervisor.1");
            fs::rename(&named, &rotated).unwrap();
            second();
            assert!(!named.exists(), "a record made by a refused supervisor");
            fs::remove_file(&rotated).unwrap();
            second();
            assert!(!named.exists(), "a record made by a refused supervisor");
            drop(first);
        },
    );
}

/// The core refuses a supervisor whose time source reads another namespace before `Record::open`: the state
/// directory stays empty and supervision ends before `supervise` calls `Program::words`.
#[test]
fn a_supervisor_in_another_time_namespace_is_refused_ahead_of_its_record() {
    let stage = Stage::new("supervise-time");
    let stop = AtomicBool::new(false);
    let mut err = Vec::new();
    let ended = supervise(Supervision {
        state: &stage.state,
        volume: VolumeId::new("vol-0a").unwrap(),
        instance: instance(),
        program: Program {
            path: Path::new("/bin/sh"),
            words: &|_, _, _, _| panic!("a refused supervisor starts no child"),
            exited: &exited,
        },
        policy: policy(),
        time: &Source::reading(4_026_531_835),
        cell: &StatusCell::default(),
        ranges: &[],
        stop: &stop,
        err: &mut err,
    });
    let said = match ended {
        Err(refused @ Failed::TimeNamespace(_)) => refused.to_string(),
        ended => panic!("the supervision ended {ended:?}"),
    };
    assert_eq!(
        said,
        "refused: time_namespace::Refused::Other inode=4026531835 initial=4026531834 rule=ONE-TIME-NAMESPACE"
    );
    assert_eq!(err, b"");
    assert_eq!(fs::read_dir(&stage.state).unwrap().count(), 0);
}

/// At the record's name the open takes a regular file of the state directory alone (HELD-STATE): a link to
/// a regular file, a directory and a FIFO that no reader holds are each refused with the error the held
/// directory's open of a record gives for that entry, and a regular file that has a second name is refused
/// as a record with more than one link, with that second name's file left as it stood. The record then
/// opens over a regular file that stands. An open by the record's path that follows no final link refuses
/// the first two as well and waits on the FIFO for a reader, and a record that took a file with a second
/// name would append its lines to the file both names link. The case runs in a fresh process under its
/// deadline, so an open that waited on the FIFO would fail it there.
#[test]
fn the_record_s_name_opens_as_a_regular_file_of_the_state_directory_alone() {
    exact_child::run(
        "bind::supervise::tests::the_record_s_name_opens_as_a_regular_file_of_the_state_directory_alone",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-entry");
            let volume = VolumeId::new("vol-0a").unwrap();
            let named = stage.state.join(RECORD_NAME);
            let elsewhere = stage.dir.join("elsewhere");
            fs::write(&elsewhere, b"kept\n").unwrap();
            let told = |opened: std::io::Result<Option<Record>>| match opened {
                Ok(Some(_)) => "opened".to_owned(),
                Ok(None) => "held".to_owned(),
                Err(error) => match error.raw_os_error() {
                    Some(code) => format!("errno {code}"),
                    None => format!("{:?}", error.kind()),
                },
            };
            std::os::unix::fs::symlink(&elsewhere, &named).unwrap();
            let link = told(Record::open(&stage.state, volume));
            fs::remove_file(&named).unwrap();
            fs::create_dir(&named).unwrap();
            let directory = told(Record::open(&stage.state, volume));
            fs::remove_dir(&named).unwrap();
            make_fifo(&named);
            let fifo = told(Record::open(&stage.state, volume));
            fs::remove_file(&named).unwrap();
            fs::hard_link(&elsewhere, &named).unwrap();
            let linked =
                Record::open(&stage.state, volume).expect_err("a record with a second name");
            assert_eq!(linked.kind(), io::ErrorKind::InvalidData, "{linked}");
            assert!(
                linked.to_string().contains("more than one link"),
                "{linked}"
            );
            fs::remove_file(&named).unwrap();
            fs::write(&named, b"").unwrap();
            let regular = told(Record::open(&stage.state, volume));
            assert_eq!(
                [link, directory, fifo, regular],
                [
                    format!("errno {}", libc::ELOOP),
                    format!("errno {}", libc::EISDIR),
                    "InvalidData".to_owned(),
                    "opened".to_owned(),
                ],
                "(a link, a directory, a FIFO, a regular file) at the record's name"
            );
            assert_eq!(
                fs::read(&elsewhere).unwrap(),
                b"kept\n",
                "the file a link and a second name led to"
            );
        },
    );
}

/// The status flags the kernel reports, in `fdinfo`, for this process's one descriptor of the file at `path`.
fn status_flags(path: &Path) -> libc::c_int {
    let file = fs::canonicalize(path).unwrap();
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc/self/fd").unwrap() {
        let number = entry.unwrap().file_name();
        let linked = fs::read_link(Path::new("/proc/self/fd").join(&number));
        if linked.is_ok_and(|linked| linked == file) {
            let info = fs::read_to_string(Path::new("/proc/self/fdinfo").join(&number)).unwrap();
            let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
            let flags = flags
                .expect("the flags line of a descriptor's record")
                .trim();
            found.push(libc::c_int::from_str_radix(flags, 8).unwrap());
        }
    }
    assert_eq!(found.len(), 1, "one descriptor of {file:?}: {found:?}");
    found[0]
}

/// The record's descriptor appends (LINES-WHOLE), and the record's lines and the open file stand in the
/// directory the record holds (HELD-STATE). A first record writes a line and is dropped; a second one opens
/// the same file and writes another, and both lines stand in their order. The file is then emptied in place
/// through a descriptor of the case's own, and the record's next line stands alone at the file's start. The
/// kernel reports `O_APPEND` among the status flags of the record's descriptor: no case can empty the file
/// between a seek and a write, so this read is what holds a writer that seeks to the end and then writes.
/// The state directory is then moved aside and an empty directory made at its path: the open file the
/// record replaces next lands beside the record in the moved directory, and the directory at the path
/// stays empty. A record that wrote from its descriptor's own offset would write the second line over the
/// first and would leave zero bytes ahead of the third, and one that joined the open file's name to the
/// state directory's path would write it into the directory at the path. The case runs in a fresh process:
/// a child that another case forked holds this process's descriptors, and the first record's lock with
/// them, until it executes or ends.
#[test]
fn a_record_appends_behind_the_lines_that_stand_and_writes_into_the_directory_it_holds() {
    exact_child::run(
        "bind::supervise::tests::a_record_appends_behind_the_lines_that_stand_and_writes_into_the_directory_it_holds",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-held");
            let volume = VolumeId::new("vol-0a").unwrap();
            let first = Incarnation::new(1).unwrap();
            let named = stage.state.join(RECORD_NAME);
            let mut record = record_of(&stage, volume);
            record.line(first, 5, b"the first run's line").unwrap();
            drop(record);
            let mut record = record_of(&stage, volume);
            record.line(first, 7, b"the second run's line").unwrap();
            assert_eq!(
                stage.record(),
                [
                    "line volume=vol-0a incarnation=1 at_us=5 text=the first run's line",
                    "line volume=vol-0a incarnation=1 at_us=7 text=the second run's line",
                ]
            );
            assert_ne!(status_flags(&named) & libc::O_APPEND, 0, "O_APPEND");
            let emptied = fs::OpenOptions::new().write(true).open(&named).unwrap();
            emptied.set_len(0).unwrap();
            drop(emptied);
            record
                .line(first, 9, b"the line behind the emptying")
                .unwrap();
            assert_eq!(
                fs::read(&named).unwrap(),
                b"line volume=vol-0a incarnation=1 at_us=9 text=the line behind the emptying\n"
            );
            let moved = stage.dir.join("moved");
            fs::rename(&stage.state, &moved).unwrap();
            DirBuilder::new().mode(0o700).create(&stage.state).unwrap();
            record.opened(b"open volume=vol-0a incarnation=1").unwrap();
            assert_eq!(
                fs::read(moved.join(OPEN_NAME)).unwrap(),
                b"open volume=vol-0a incarnation=1\n"
            );
            let at_path: Vec<_> = fs::read_dir(&stage.state).unwrap().collect();
            assert!(at_path.is_empty(), "the directory at the path: {at_path:?}");
        },
    );
}

/// A record whose file ends in a part of a line, as an earlier supervisor's last write leaves it where the
/// disk took a part of that line, takes its next line on a line of its own (LINES-WHOLE): the part stands
/// as the earlier run left it, a carriage return and a line feed close it, and the new line follows whole.
/// The part here is an `end` line cut two bytes short, which reads as a whole line under another label of
/// the table, `retire` for `retired`; its last byte tells it from one. A record that opened as if its file
/// ended in a whole line would write the new line onto the part, and one that closed the part by a line
/// feed alone would leave it as a whole line. The case runs in a fresh process, as each case that holds the
/// supervisor's lock does.
#[test]
fn a_record_opened_behind_a_part_of_a_line_writes_its_next_line_on_a_line_of_its_own() {
    exact_child::run(
        "bind::supervise::tests::a_record_opened_behind_a_part_of_a_line_writes_its_next_line_on_a_line_of_its_own",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-tail");
            let volume = VolumeId::new("vol-0a").unwrap();
            let named = stage.state.join(RECORD_NAME);
            let part = "end volume=vol-0a incarnation=1 at_us=5 exit=3 label=retire";
            fs::write(&named, part).unwrap();
            let mut record = record_of(&stage, volume);
            let second = Incarnation::new(2).unwrap();
            record.line(second, 7, b"the next run's line").unwrap();
            assert_eq!(
                fs::read_to_string(&named).unwrap(),
                format!(
                    "{part}\r\nline volume=vol-0a incarnation=2 at_us=7 text=the next run's line\n"
                )
            );
        },
    );
}

/// Sets this process's soft limit on the size of a file it writes to `bytes`, or lifts it to the hard limit.
pub(super) fn file_size_limit(bytes: Option<usize>) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, and `limit` outlives the call.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) };
    assert_eq!(read, 0, "getrlimit: {}", io::Error::last_os_error());
    limit.rlim_cur = bytes.map_or(limit.rlim_max, |bytes| {
        libc::rlim_t::try_from(bytes).expect("a limit in bytes")
    });
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer, and `limit` outlives the call.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) };
    assert_eq!(set, 0, "setrlimit: {}", io::Error::last_os_error());
}

/// The record's mark of a part follows what a write left in the file (LINES-WHOLE). Under a limit on the
/// file's size, with `SIGXFSZ` ignored, a first line fills the file to the limit and a second is refused
/// with nothing written. With the limit 20 bytes further a third line is cut there, which leaves a part, and
/// a fourth is refused with nothing written. With the limit lifted the fifth line closes the part and follows
/// whole, and no empty line stands behind the refusals. A record that marked a part behind a write that took
/// nothing would open the third line with a carriage return and a line feed.
#[test]
fn a_record_closes_a_part_a_write_left_and_adds_no_line_behind_a_write_that_took_nothing() {
    exact_child::run(
        "bind::supervise::tests::a_record_closes_a_part_a_write_left_and_adds_no_line_behind_a_write_that_took_nothing",
        CHILD_DEADLINE,
        || {
            // SAFETY: `signal` takes its arguments by value and changes this process's action for `SIGXFSZ`.
            let ignored = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
            assert_ne!(ignored, libc::SIG_ERR);
            let stage = Stage::new("supervise-short");
            let volume = VolumeId::new("vol-0a").unwrap();
            let first = Incarnation::new(1).unwrap();
            let one = "line volume=vol-0a incarnation=1 at_us=5 text=one\n";
            let three = "line volume=vol-0a incarnation=1 at_us=7 text=three\n";
            let five = "line volume=vol-0a incarnation=1 at_us=9 text=five\n";
            let mut record = record_of(&stage, volume);
            file_size_limit(Some(one.len()));
            record.line(first, 5, b"one").unwrap();
            let refused = record
                .line(first, 6, b"two")
                .expect_err("a line at the limit");
            assert_eq!(refused.raw_os_error(), Some(libc::EFBIG), "{refused}");
            file_size_limit(Some(one.len() + 20));
            let cut = (record.line(first, 7, b"three")).expect_err("a line across the limit");
            assert_eq!(cut.kind(), io::ErrorKind::WriteZero, "{cut}");
            let refused = record
                .line(first, 8, b"four")
                .expect_err("a line at the limit");
            assert_eq!(refused.raw_os_error(), Some(libc::EFBIG), "{refused}");
            file_size_limit(None);
            record.line(first, 9, b"five").unwrap();
            assert_eq!(
                fs::read_to_string(stage.state.join(RECORD_NAME)).unwrap(),
                format!("{one}{}\r\n{five}", &three[..20])
            );
        },
    );
}

/// A child of the shell's own launch that has ended and been reaped, whose standard output the case reads
/// from a regular file of `bytes` in place of the child's pipe: the reader the child holds is made over the
/// file's descriptor. Every byte then stands unread when the case takes the lines, and no pipe's capacity
/// bounds it.
fn fed(stage: &Stage, name: &str, bytes: &[u8]) -> Child {
    let words = ["-c", "exit 0"].map(OsString::from);
    let first = Incarnation::new(1).unwrap();
    let mut child = match launch(
        Path::new("/bin/sh"),
        &|_| words.to_vec(),
        (first, false),
        None,
    ) {
        Launch::Started(child) => child,
        other => panic!("the stub's launch: {other:?}"),
    };
    let ended = descriptor::wait(&child.descriptor, true).unwrap();
    assert_eq!(ended.and_then(|status| status.code()), Some(0));
    let path = stage.dir.join(name);
    fs::write(&path, bytes).unwrap();
    let file = fs::File::open(&path).unwrap();
    child.out = Some(io::PipeReader::from(OwnedFd::from(file)));
    child
}

/// `count` numbered lines of unequal length, 13 to 109 bytes with their line feeds, so that a read of 4,096
/// bytes ends inside a line.
fn numbered(count: usize) -> Vec<Vec<u8>> {
    let line = |at: usize| format!("line {at:06} {}", "x".repeat(at % 97)).into_bytes();
    (0..count).map(line).collect()
}

/// `lines` as a stream: each with its line feed.
fn stream(lines: &[Vec<u8>]) -> Vec<u8> {
    lines
        .iter()
        .flat_map(|line| [line.as_slice(), b"\n"].concat())
        .collect()
}

/// The drain behind a child's end, [`DRAIN`] reads, takes what the child left whole and tells where its
/// count ended it with the stream still open; the record's `cut` line states that bound.
///
/// A first stream holds 9,000 numbered lines, about 540 KiB, then a line of 5,000 bytes, a last line that
/// opens with the open line's tag, and a part with no line feed. The take gives every numbered line as it
/// was written, though reads end inside lines; the long line cut at 4,096 bytes; the tagged line last; and
/// no line for the part. It ends at the stream's end. A drain of 64 reads would stop at 256 KiB.
///
/// A second stream holds 20,000 numbered lines, more than 1 MiB. The take gives the lines that end inside
/// its first 1,048,576 bytes and ends at its count with the stream open. A take that told no such end would
/// leave the shell silent on what stands behind the bound.
#[test]
fn the_drain_behind_an_end_takes_what_the_child_left_whole_and_tells_where_its_bound_cut_it() {
    exact_child::run(
        "bind::supervise::tests::the_drain_behind_an_end_takes_what_the_child_left_whole_and_tells_where_its_bound_cut_it",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-drain");
            let mut left = numbered(9_000);
            let whole = stream(&left);
            assert!(
                whole.len() > 272 * 1024 && whole.len() < 1 << 20,
                "{}",
                whole.len()
            );
            let long = [b'L'; 5_000];
            let last = b"open volume=vol-0a the last line";
            let fed_bytes = [&whole[..], &long[..], b"\n", &last[..], b"\na part"].concat();
            let mut ended = fed(&stage, "left", &fed_bytes);
            let mut lines = Vec::new();
            let cut = ended.lines(DRAIN, |line| lines.push(line.to_vec()));
            assert!(!cut, "the take of what the child left ended at its count");
            left.extend([long[..4096].to_vec(), last.to_vec()]);
            assert_eq!(lines.len(), left.len());
            let differs = lines
                .iter()
                .zip(&left)
                .position(|(took, wrote)| took != wrote);
            assert_eq!(differs, None, "the first line that differs");

            let many = numbered(20_000);
            let mut flowing = fed(&stage, "flowing", &stream(&many));
            let mut taken = Vec::new();
            let cut = flowing.lines(DRAIN, |line| taken.push(line.to_vec()));
            assert!(
                cut,
                "the take of more than its bound ended ahead of its count"
            );
            let mut end = 0;
            let inside = many.iter().take_while(|line| {
                end += line.len() + 1;
                end <= 1 << 20
            });
            let inside: Vec<&Vec<u8>> = inside.collect();
            assert!(
                inside.len() < many.len(),
                "the stream is longer than the bound"
            );
            assert_eq!(taken.len(), inside.len());
            assert!(
                taken.iter().eq(inside.iter().copied()),
                "the lines inside the bound"
            );

            let volume = VolumeId::new("vol-0a").unwrap();
            let mut record = record_of(&stage, volume);
            let third = Incarnation::new(3).unwrap();
            record.cut(third, 11, DRAIN * 4096).unwrap();
            assert_eq!(
                fs::read_to_string(stage.state.join(RECORD_NAME)).unwrap(),
                "cut volume=vol-0a incarnation=3 at_us=11 bound=1048576\n"
            );
        },
    );
}

#[test]
fn the_table_of_the_labels_words_holds_one_word_for_each_exit_label() {
    let spelled = |label: Ended| match label {
        Ended::Stopped => "stopped",
        Ended::Rerun => "rerun",
        Ended::Held => "held",
        Ended::Deposed => "deposed",
        Ended::Retire => "retire",
        Ended::Refused => "refused",
        Ended::Retired => "retired",
        Ended::Fault => "fault",
        Ended::RoleChanged => "role-changed",
        Ended::Takeover => "takeover",
    };
    let labels = [
        Ended::Stopped,
        Ended::Rerun,
        Ended::Held,
        Ended::Deposed,
        Ended::Retire,
        Ended::Refused,
        Ended::Retired,
        Ended::Fault,
        Ended::RoleChanged,
        Ended::Takeover,
    ];
    for label in labels {
        assert_eq!(word(Some(label)), spelled(label));
    }
    assert_eq!(word(None), "none");
    let mut words: Vec<&str> = LABELS.iter().map(|(word, _)| *word).collect();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), 11, "{words:?}");
    for listed in words {
        assert!(label_form(listed), "{listed}");
    }
    for formed in ["x", "role-changed", "handed-over"] {
        assert!(label_form(formed), "{formed}");
    }
    for other in [
        "",
        "Held",
        "role_changed",
        "held2",
        "held again",
        "halt\u{e9}",
    ] {
        assert!(!label_form(other), "{other:?}");
    }
}

/// The frames of a start that reaches a tenure: its `Starting` status and its `Serving` status, each with
/// the label the start carried.
fn tenure(incarnation: Incarnation, ended: Option<Ended>) -> Vec<(&'static str, Status)> {
    vec![
        ("starting", status(incarnation, Phase::Starting, ended)),
        ("serving", status(incarnation, Phase::Serving, ended)),
    ]
}

/// The incarnation a start of the stage was given.
fn run_of(began: &Began) -> Incarnation {
    Incarnation::new(began.incarnation).unwrap()
}

/// A child that exits leaves its newest status with its end where the cell refused it and it ends the
/// incarnation's publications, and the shell hands that status over to the volume's cell ahead of the next
/// start: the cell is held while the shell takes the child's frames, so it refuses each of them, and behind
/// the end it reads the child's closing status, unchanged. The record holds the child's first status and
/// each change of its phase, the withdrawal label of a status that withdrew on a deposing status among
/// them, and the next child starts a backoff behind the end with the end's label. A shell that handed
/// nothing over would leave the cell empty, and one that handed over the withdrawn status it had kept ahead
/// of the closing one would publish an earlier status.
#[test]
fn an_exit_hands_over_the_closing_status_the_cell_refused_and_the_next_child_starts_behind_it() {
    exact_child::run(
        "bind::supervise::tests::an_exit_hands_over_the_closing_status_the_cell_refused_and_the_next_child_starts_behind_it",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-normal-end");
            let cell = StatusCell::default();
            let withdrawn = |incarnation: Incarnation| {
                withdrawn(incarnation, ("vol-0a", 1), (Withdrawal::Conflict, false))
            };
            let closing = |incarnation: Incarnation| status(incarnation, Phase::Closing, None);
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("withdrawn", withdrawn(incarnation)));
                frames.push(("final", closing(incarnation)));
                frames
            };
            let first = "w=hold,f=starting,f=serving,f=withdrawn,f=final,b,w=go,x=5";
            let (ended, said) = staged(&stage, &[first, "serve"], &cell, &laid, |stage| {
                let held = cell.hold();
                stage.make("hold");
                stage.recorded("status ", " phase=Closing");
                assert_eq!(*held, None, "the held cell refused each frame");
                drop(held);
                stage.make("go");
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            let [first, second] = &starts[..] else {
                panic!("two starts: {starts:?}");
            };
            assert_eq!(
                (first.label.as_str(), second.label.as_str()),
                ("none", "deposed")
            );
            // The second child wrote no frame: the cell holds the hand-over.
            assert_eq!(cell.take(), Some(closing(run_of(first))));
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "status 1 phase=Withdrawn withdrawal=Conflict",
                "status 1 phase=Closing",
                "counts 1 reports_late=none",
                "end 1 exit=5 label=deposed",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
            let record = stage.record();
            let at_us = |line: &str| field(line, "at_us=").parse::<u64>().unwrap();
            assert!(
                second.incarnation >= at_us(&record[6]) + BACKOFF_US,
                "{record:#?}"
            );
            let reading = newest(&stage.state).unwrap();
            assert_eq!(reading.withdrawal, Some(Withdrawal::Conflict));
            assert_eq!((reading.phase, reading.served), (None, false));
        },
    );
}

/// A withdrawn tenure's cause can change while its phase stays `Withdrawn`, and the record follows it: a
/// child writes a `Withdrawn` status under one withdrawal label twice, one under a second label twice and
/// one that carries no entry, and exits. The record holds one `status` line for each label and none for a
/// repeated label or for the status with no entry, and the reader returns the second label beside the end.
/// A shell that wrote a line at a change of phase alone would leave the first label beside the end, one
/// that wrote a line for every `Withdrawn` status would write five, and one that took a status with no
/// label for another label would write a third and leave no label beside the end.
#[test]
fn a_withdrawn_tenure_s_later_label_is_recorded_once_and_the_reader_returns_it() {
    exact_child::run(
        "bind::supervise::tests::a_withdrawn_tenure_s_later_label_is_recorded_once_and_the_reader_returns_it",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-relabelled");
            let cell = StatusCell::default();
            let withdrawn = |incarnation: Incarnation, label: Withdrawal, flip: bool| {
                withdrawn(incarnation, ("vol-0a", 1), (label, flip))
            };
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("one", withdrawn(incarnation, Withdrawal::Unverified, false)));
                frames.push(("two", withdrawn(incarnation, Withdrawal::Report, true)));
                frames.push(("bare", status(incarnation, Phase::Withdrawn, None)));
                frames
            };
            let first = "f=starting,f=serving,f=one,f=one,f=two,f=two,f=bare,b,x=5";
            let (ended, said) = staged(&stage, &[first, "serve"], &cell, &laid, |stage| {
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "status 1 phase=Withdrawn withdrawal=Unverified",
                "status 1 phase=Withdrawn withdrawal=Report",
                "counts 1 reports_late=none",
                "end 1 exit=5 label=deposed",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
            let reading = newest(&stage.state).unwrap();
            assert_eq!(reading.withdrawal, Some(Withdrawal::Report));
        },
    );
}

/// The record takes the cause of a withdrawal from an entry that is the status's own alone. The first child
/// writes two `Withdrawn` statuses of the supervised volume and shard and of its own incarnation whose
/// entries are not their own, one of another shard and one of another volume, each with the cause
/// `Conflict`, and exits. The record then holds one `status` line of the phase `Withdrawn` with no cause,
/// the reader returns no label beside that end, and the cell holds the second of the two statuses as the
/// child sent it, so an agent that takes it judges its entry itself. The second child writes the status
/// of the other shard and then one whose entry is its own, under the same cause: the record holds the
/// phase's line with no cause and a second line with the cause, and the reader returns that cause beside
/// the end. A shell that read the cause of whatever entry a status carries would write `Conflict` into the
/// first child's line and return it beside that child's end; one that dropped or changed such a status
/// would leave the cell another status; one that wrote no line for it would leave the phase out; and one
/// that took the foreign label for its child's would write no second line for the second child.
#[test]
fn a_withdrawn_status_whose_entry_is_not_its_own_writes_its_phase_line_with_no_cause() {
    exact_child::run(
        "bind::supervise::tests::a_withdrawn_status_whose_entry_is_not_its_own_writes_its_phase_line_with_no_cause",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-foreign-cause");
            let cell = StatusCell::default();
            let cause = (Withdrawal::Conflict, false);
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("shard", withdrawn(incarnation, ("vol-0a", 7), cause)));
                frames.push(("volume", withdrawn(incarnation, ("vol-0b", 1), cause)));
                frames.push(("own", withdrawn(incarnation, ("vol-0a", 1), cause)));
                frames
            };
            let first = "f=starting,f=serving,f=shard,f=volume,b,x=5";
            let second = "w=go,f=starting,f=serving,f=shard,f=own,b,x=5";
            let acts = [first, second, "serve"];
            let (ended, said) = staged(&stage, &acts, &cell, &laid, |stage| {
                stage.recorded("end ", " exit=5 label=deposed");
                let first = Incarnation::new(stage.starts()[0].incarnation).unwrap();
                let sent = withdrawn(first, ("vol-0b", 1), cause);
                assert_eq!(cell.take(), Some(sent), "the cell holds the status as sent");
                let reading = newest(&stage.state).unwrap();
                assert_eq!(reading.withdrawal, None, "no label beside the first end");
                stage.make("go");
                until("the third start", || stage.starts().get(2).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "status 1 phase=Withdrawn",
                "counts 1 reports_late=none",
                "end 1 exit=5 label=deposed",
                "start 2",
                "status 2 phase=Starting",
                "status 2 phase=Serving",
                "status 2 phase=Withdrawn",
                "status 2 phase=Withdrawn withdrawal=Conflict",
                "counts 2 reports_late=none",
                "end 2 exit=5 label=deposed",
                "start 3",
                "counts 3 reports_late=none",
                "end 3 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
            let reading = newest(&stage.state).unwrap();
            assert_eq!(reading.withdrawal, Some(Withdrawal::Conflict));
        },
    );
}

#[test]
fn the_record_states_the_late_reports_of_each_child_s_last_status_ahead_of_its_end() {
    exact_child::run(
        "bind::supervise::tests::the_record_states_the_late_reports_of_each_child_s_last_status_ahead_of_its_end",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-late-reports");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, _: Option<Ended>| {
                let counted = |late: Option<u32>| Status {
                    entry: Some(VolumeEntry {
                        shard: Shard::new(1).unwrap(),
                        reports_late: late,
                        ..bare("vol-0a", RecordedRole::Owner)
                    }),
                    ..status(incarnation, Phase::Serving, None)
                };
                vec![
                    ("zero", counted(Some(0))),
                    ("one", counted(Some(1))),
                    ("two", counted(Some(2))),
                    ("three", counted(Some(3))),
                    ("unknown", counted(None)),
                ]
            };
            let acts = [
                "f=one,f=three,b,x=3",
                "b,x=3",
                "f=two,f=unknown,b,x=3",
                "f=zero,b,s",
                "serve",
            ];
            let (ended, said) = staged(&stage, &acts, &cell, &laid, |stage| {
                until("the fifth start", || stage.starts().get(4).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let told = [
                "start 1",
                "status 1 phase=Serving",
                "counts 1 reports_late=3",
                "end 1 exit=3 label=rerun",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=3 label=rerun",
                "start 3",
                "status 3 phase=Serving",
                "counts 3 reports_late=none",
                "end 3 exit=3 label=rerun",
                "start 4",
                "status 4 phase=Serving",
                "counts 4 reports_late=0",
                "end 4 signal=9 label=none",
                "start 5",
                "counts 5 reports_late=none",
                "end 5 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

#[test]
fn the_record_counts_the_late_reports_of_an_entry_that_is_the_status_s_own_alone() {
    exact_child::run(
        "bind::supervise::tests::the_record_counts_the_late_reports_of_an_entry_that_is_the_status_s_own_alone",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-foreign-late-reports");
            let cell = StatusCell::default();
            let tenure = |epoch: u32| {
                let epoch = ActivatedEpoch::new(epoch).unwrap();
                Some((ShardGeneration::new(1).unwrap(), epoch))
            };
            let laid = |incarnation: Incarnation, _: Option<Ended>| {
                let serving = |entry: Option<VolumeEntry>| Status {
                    tenure: tenure(2),
                    entry,
                    ..status(incarnation, Phase::Serving, None)
                };
                let counted = |volume: &str, shard: u32, epoch: u32, late: u32| {
                    serving(Some(VolumeEntry {
                        shard: Shard::new(shard).unwrap(),
                        tenure: tenure(epoch),
                        reports_late: Some(late),
                        ..bare(volume, RecordedRole::Owner)
                    }))
                };
                vec![
                    ("own", counted("vol-0a", 1, 2, 3)),
                    ("volume", counted("vol-0b", 1, 2, 41)),
                    ("shard", counted("vol-0a", 7, 2, 42)),
                    ("tenure", counted("vol-0a", 1, 4, 43)),
                    ("bare", serving(None)),
                ]
            };
            let acts = [
                "f=volume,b,x=3",
                "f=shard,b,x=3",
                "f=tenure,b,x=3",
                "f=volume,f=shard,f=tenure,f=own,b,x=3",
                "f=own,f=volume,b,x=3",
                "f=own,f=shard,b,x=3",
                "f=own,f=tenure,b,x=3",
                "f=own,f=bare,b,x=3",
                "serve",
            ];
            let (ended, said) = staged(&stage, &acts, &cell, &laid, |stage| {
                until("the ninth start", || stage.starts().get(8).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let mut told = stage.told();
            told.retain(|line| line.starts_with("counts "));
            let counts = [
                "counts 1 reports_late=none",
                "counts 2 reports_late=none",
                "counts 3 reports_late=none",
                "counts 4 reports_late=3",
                "counts 5 reports_late=3",
                "counts 6 reports_late=3",
                "counts 7 reports_late=3",
                "counts 8 reports_late=3",
                "counts 9 reports_late=none",
            ];
            assert_eq!(told, counts);
        },
    );
}

/// The history of an end behind a held final status: the first child publishes a held status as its last
/// and exits with `code`; the cell is held while the shell takes that child's frames, and is read once the
/// second child has started and again once that child, which waits for the case, has published its first
/// status. Returns the first child's held status, the two statuses the cell read, the label the second start
/// carried with the status that start laid out as its first, and the record as a case states it.
fn held_final(tag: &str, code: u8) -> ([Status; 3], (String, Status), Vec<String>) {
    let stage = Stage::new(tag);
    let cell = StatusCell::default();
    let held = |incarnation: Incarnation| status(incarnation, Phase::Held, Some(Ended::Held));
    let laid = |incarnation: Incarnation, ended: Option<Ended>| {
        let mut frames = tenure(incarnation, ended);
        frames.push(("final", held(incarnation)));
        frames
    };
    let read = std::sync::OnceLock::new();
    let first = format!("w=hold,f=starting,f=serving,f=final,b,w=go,x={code}");
    let acts = [first.as_str(), "t,b,w=announce,f=starting,i"];
    let (ended, said) = staged(&stage, &acts, &cell, &laid, |stage| {
        let other_side = cell.hold();
        stage.make("hold");
        stage.recorded("status ", " phase=Held");
        assert_eq!(*other_side, None, "the held cell refused each frame");
        drop(other_side);
        stage.make("go");
        let second = until("the second start", || stage.starts().get(1).cloned());
        // The second child waits for the case, so the cell holds what the end left in it.
        let handed = until("the hand-over", || cell.take());
        stage.make("announce");
        let own = format!("status volume=vol-0a incarnation={} ", second.incarnation);
        stage.recorded(&own, " phase=Starting");
        let successor = until("the successor's first status", || cell.take());
        read.set((handed, successor)).unwrap();
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    assert_eq!(said, "");
    let starts = stage.starts();
    let [first, second] = &starts[..] else {
        panic!("two starts: {starts:?}");
    };
    let (handed, successor) = read.into_inner().unwrap();
    let label = exited(i32::from(code), None).label;
    let announced = status(run_of(second), Phase::Starting, label);
    (
        [held(run_of(first)), handed, successor],
        (second.label.clone(), announced),
        stage.told(),
    )
}

/// The lines of the record that [`held_final`] leaves behind an exit with `code` under `label`.
fn held_final_told(code: u8, label: &str) -> Vec<String> {
    let end = format!("end 1 exit={code} label={label}");
    let told = [
        "start 1",
        "status 1 phase=Starting",
        "status 1 phase=Serving",
        "status 1 phase=Held",
        "counts 1 reports_late=none",
        &end,
        "start 2",
        "status 2 phase=Starting",
        "counts 2 reports_late=none",
        "end 2 exit=0 label=stopped",
    ];
    told.map(str::to_owned).to_vec()
}

/// A held end hands over the held status the cell refused, and the label of the end is the one the
/// successor's statuses carry: behind the end the cell reads the held status, and the successor's first
/// status, which replaces it, carries `held`. A shell that opened no hand-over behind a held end would leave
/// the cell empty until the successor's first status.
#[test]
fn a_held_end_hands_the_held_status_over_and_the_successor_s_statuses_carry_its_label() {
    exact_child::run(
        "bind::supervise::tests::a_held_end_hands_the_held_status_over_and_the_successor_s_statuses_carry_its_label",
        CHILD_DEADLINE,
        || {
            let ([held, handed, successor], (label, announced), told) =
                held_final("supervise-held-end", 4);
            assert_eq!(handed, held);
            assert_eq!(label, "held");
            assert_eq!(successor, announced);
            assert_eq!(successor.ended, Some(Ended::Held));
            assert_eq!(told, held_final_told(4, "held"));
        },
    );
}

/// Behind an end whose exit label names a fault while the child's last status states a held owner, the cell
/// reads the held status, as the child left it, until the successor's first status replaces it, and that
/// status carries the end's label, `fault`: the shell hands the final status over unchanged and compares it
/// with no label. A shell that wrote the exit's label into the status it hands over would publish a held
/// phase under the label `fault`, and one that took the next start's label from the status would start the
/// successor under `held`.
#[test]
fn behind_a_fault_s_end_the_cell_reads_the_held_final_status_until_the_successor_s_first_status() {
    exact_child::run(
        "bind::supervise::tests::behind_a_fault_s_end_the_cell_reads_the_held_final_status_until_the_successor_s_first_status",
        CHILD_DEADLINE,
        || {
            let ([held, handed, successor], (label, announced), told) =
                held_final("supervise-fault-held", 6);
            assert_eq!(handed, held);
            assert_eq!(
                (handed.phase, handed.ended),
                (Phase::Held, Some(Ended::Held))
            );
            assert_eq!(label, "fault");
            assert_eq!(successor, announced);
            assert_eq!(successor.ended, Some(Ended::Fault));
            assert_eq!(told, held_final_told(6, "fault"));
        },
    );
}

/// A status of an incarnation other than the running child's, a status of another volume, a status of
/// another shard than the lab store's and a frame the
/// reader refuses are each dropped: none reaches the cell or the record, the shell says what it dropped, one
/// line a frame, and the frames around them count as they stand. A shell that published a frame of another
/// incarnation, volume or shard would leave a line of it in the record. The same four frames then stand as a
/// child's last ones ahead of its exit, behind a serving status the case took from the cell: no later status
/// replaces what the cell holds, so the cell reads empty behind the second start. A shell that published a
/// status ahead of its judgment, and then dropped it with its line, would leave that status in the cell.
#[test]
fn a_status_of_another_incarnation_or_volume_and_a_refused_frame_are_dropped_and_the_frames_around_them_count()
 {
    exact_child::run(
        "bind::supervise::tests::a_status_of_another_incarnation_or_volume_and_a_refused_frame_are_dropped_and_the_frames_around_them_count",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-stale");
            let cell = StatusCell::default();
            let other = |incarnation: Incarnation| Incarnation::new(incarnation.get() + 1).unwrap();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("stale", status(other(incarnation), Phase::Parked, None)));
                let alien = Status {
                    volume: VolumeId::new("vol-0b").unwrap(),
                    ..status(incarnation, Phase::Parked, None)
                };
                frames.push(("alien", alien));
                let apart = Status {
                    shard: Shard::new(2).unwrap(),
                    ..status(incarnation, Phase::Parked, None)
                };
                frames.push(("apart", apart));
                frames
            };
            let act = "t,f=starting,f=stale,f=alien,f=apart,f=short,f=serving,b,i";
            let (ended, said) = staged(&stage, &[act], &cell, &laid, |stage| {
                stage.recorded("status ", " phase=Serving");
                until("the start", || stage.starts().first().cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let dropped = |running: Incarnation| {
                format!(
                    "kestrike-owner: supervise: a status of incarnation {} is dropped: the child runs as \
                 incarnation {running}\n\
                 kestrike-owner: supervise: a status of volume vol-0b is dropped: the supervised volume is \
                 vol-0a\n\
                 kestrike-owner: supervise: a status of shard 2 is dropped: the lab store's shard is 1\n\
                 kestrike-owner: supervise: a frame of incarnation {running}'s status pipe is refused and \
                 dropped: Length\n",
                    other(running).get(),
                    running = running.get()
                )
            };
            let running = run_of(&stage.starts()[0]);
            assert_eq!(said, dropped(running));
            assert_eq!(cell.take(), Some(status(running, Phase::Serving, None)));
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "counts 1 reports_late=none",
                "end 1 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);

            let stage = Stage::new("supervise-stale-last");
            let cell = StatusCell::default();
            let read = std::sync::OnceLock::new();
            let act = "f=starting,f=serving,b,w=on,f=stale,f=alien,f=apart,f=short,x=3";
            let (ended, said) = staged(&stage, &[act, "serve"], &cell, &laid, |stage| {
                stage.recorded("status ", " phase=Serving");
                let took = cell.take();
                stage.make("on");
                until("the second start", || stage.starts().get(1).cloned());
                read.set((took, cell.take())).unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let running = run_of(&stage.starts()[0]);
            assert_eq!(said, dropped(running));
            let serving = status(running, Phase::Serving, None);
            assert_eq!(read.into_inner(), Some((Some(serving), None)));
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "counts 1 reports_late=none",
                "end 1 exit=3 label=rerun",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

#[test]
fn each_frame_of_another_link_version_counts_in_the_cell_and_a_child_s_first_one_takes_the_line() {
    exact_child::run(
        "bind::supervise::tests::each_frame_of_another_link_version_counts_in_the_cell_and_a_child_s_first_one_takes_the_line",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-later");
            let cell = StatusCell::default();
            let acts = [
                "f=starting,f=later,f=short,f=later,f=serving,b,x=3",
                "t,f=later,f=serving,b,i",
            ];
            let (ended, said) = staged(&stage, &acts, &cell, &tenure, |stage| {
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let starts = stage.starts();
            let line = |began: &Began, refusal: &str| {
                format!(
                    "kestrike-owner: supervise: a frame of incarnation {}'s status pipe is refused and \
                     dropped: {refusal}\n",
                    began.incarnation
                )
            };
            let version = "Version; the child's later frames of another link version are counted and not said";
            let lines = [
                line(&starts[0], version),
                line(&starts[0], "Length"),
                line(&starts[1], version),
            ];
            assert_eq!(said, lines.concat());
            assert_eq!(cell.take_other_version(), 3);
            assert_eq!(cell.take_other_version(), 0);
            let serving = status(run_of(&starts[1]), Phase::Serving, Some(Ended::Rerun));
            assert_eq!(cell.take(), Some(serving));
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "counts 1 reports_late=none",
                "end 1 exit=3 label=rerun",
                "start 2",
                "status 2 phase=Serving",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

#[test]
fn a_report_counts_its_supervised_owner_from_the_third_start_in_a_row_that_sends_no_status_to_the_next_status()
 {
    exact_child::run(
        "bind::supervise::tests::a_report_counts_its_supervised_owner_from_the_third_start_in_a_row_that_sends_no_status_to_the_next_status",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-unstarted-report");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                vec![("starting", starting(&stage, incarnation, ended))]
            };
            let read = OnceLock::new();
            let acts = [
                "b,w=go-0,x=10",
                "b,w=go-1,x=10",
                "b,w=go-2,x=10",
                "t,b,w=go-3,f=starting,b,i",
            ];
            let (ended, _) = staged(&stage, &acts, &cell, &laid, |stage| {
                let mut counted = Vec::new();
                for at in 0..acts.len() {
                    until("a start", || stage.starts().get(at).cloned());
                    let ahead = sealed(stage).map_or(0, |report| report.sequence);
                    let behind = |report: &HostReport| report.sequence > ahead + 1;
                    let report = until("a report of that start", || sealed(stage).filter(behind));
                    counted.push(report.host.unstarted_owners);
                    stage.make(&format!("go-{at}"));
                }
                let served = |report: &HostReport| report.host.unstarted_owners == Some(0);
                until("a report behind the status", || {
                    sealed(stage).filter(served)
                });
                read.set(counted).unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let counted = read.into_inner().expect("the counts the script read");
            assert_eq!(counted, [Some(0), Some(0), Some(0), Some(1)]);
        },
    );
}

fn unstarted_at_each_start(tag: &str, acts: &[&str]) -> (Vec<bool>, bool, Result<Stopped, Failed>) {
    let stage = Stage::new(tag);
    let cell = StatusCell::default();
    let read = Mutex::new(Vec::new());
    let laid: Vec<String> = (acts.iter().enumerate())
        .map(|(at, act)| act.replace('?', &format!("b,w=go-{at}")))
        .collect();
    let acts: Vec<&str> = laid.iter().map(String::as_str).collect();
    let (ended, _) = staged(&stage, &acts, &cell, &tenure, |stage| {
        for (at, act) in acts.iter().enumerate() {
            let began = until("a start", || stage.starts().get(at).cloned());
            if ["f=starting", "f=serving"]
                .iter()
                .any(|frame| act.starts_with(frame))
            {
                let incarnation = format!("incarnation={} ", began.incarnation);
                let sent =
                    |line: &String| line.starts_with("status ") && line.contains(&incarnation);
                until("its first status", || stage.record().into_iter().find(sent));
            }
            read.lock().unwrap().push(cell.unstarted());
            stage.make(&format!("go-{at}"));
        }
        if !acts[acts.len() - 1].ends_with('i') {
            until("the supervision's own return", || {
                let free = Record::open(&stage.state, VolumeId::new("vol-0a").unwrap());
                free.ok().flatten().map(drop)
            });
        }
    });
    (read.into_inner().unwrap(), cell.unstarted(), ended)
}

#[test]
fn an_owner_reads_unstarted_from_its_third_start_in_a_row_that_ends_ahead_of_a_status() {
    exact_child::run(
        "bind::supervise::tests::an_owner_reads_unstarted_from_its_third_start_in_a_row_that_ends_ahead_of_a_status",
        CHILD_DEADLINE,
        || {
            let killed = "f=serving,?,s";
            let serves = "f=serving,t,?,i";
            let rows: [(&str, &[&str], &[bool]); 7] = [
                ("one-lift", &[killed, "?,x=10", serves], &[false; 3]),
                (
                    "refused-then-lifted",
                    &[killed, "?,x=10", "?,x=10", serves],
                    &[false; 4],
                ),
                (
                    "refused",
                    &[killed, "?,x=10", "?,x=10", "?,x=10", "?,x=10", serves],
                    &[false, false, false, false, true, false],
                ),
                (
                    "no-pages",
                    &["?,x=1", "?,x=1", "?,x=1", "?,x=1", "t,?,i"],
                    &[false, false, false, true, true],
                ),
                (
                    "signals",
                    &["?,s", "?,s", "?,s", "t,?,i"],
                    &[false, false, false, true],
                ),
                (
                    "a-status-between",
                    &[
                        "?,x=10",
                        "?,x=10",
                        "f=starting,?,x=7",
                        "?,x=10",
                        "?,x=10",
                        "t,?,i",
                    ],
                    &[false; 6],
                ),
                (
                    "a-later-link-version-between",
                    &[
                        "?,x=10",
                        "?,x=10",
                        "f=later,?,x=7",
                        "?,x=10",
                        "?,x=10",
                        "t,?,i",
                    ],
                    &[false; 6],
                ),
            ];
            for (name, acts, expected) in rows {
                let (read, _, ended) = unstarted_at_each_start(name, acts);
                assert_eq!(read, expected, "{name}");
                assert!(matches!(ended, Ok(Stopped::Requested)), "{name}: {ended:?}");
            }
            for (name, acts) in [
                ("last-at-once", &["?,x=9"][..]),
                ("last", &[killed, "f=serving,?,x=9"]),
            ] {
                let (read, resting, ended) = unstarted_at_each_start(name, acts);
                assert_eq!((read, resting), (vec![false; acts.len()], true), "{name}");
                assert!(matches!(ended, Ok(Stopped::Last(9))), "{name}: {ended:?}");
            }
        },
    );
}

/// A child that a signal ends behind its last frame leaves no status with its end: no hand-over opens, and
/// the cell keeps the status it held. The cell is held while the shell takes the child's frames, the last
/// of them a closing status, and then takes a status of the case's own, which a hand-over of that closing
/// status would replace. A shell that handed a refused final status over behind every end would do so.
#[test]
fn a_child_a_signal_ends_behind_its_last_frame_opens_no_hand_over_and_the_cell_keeps_its_status() {
    exact_child::run(
        "bind::supervise::tests::a_child_a_signal_ends_behind_its_last_frame_opens_no_hand_over_and_the_cell_keeps_its_status",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-signal-frame");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("final", status(incarnation, Phase::Closing, ended)));
                frames
            };
            let kept = status(Incarnation::new(1).unwrap(), Phase::Standby, None);
            let first = "w=hold,f=starting,f=serving,f=final,b,w=ends,s";
            let (ended, said) = staged(&stage, &[first, "serve"], &cell, &laid, |stage| {
                let other_side = cell.hold();
                stage.make("hold");
                stage.recorded("status ", " phase=Closing");
                assert_eq!(*other_side, None, "the held cell refused each frame");
                drop(other_side);
                until("the cell's own status", || cell.publish(kept).then_some(()));
                until("the first start", || stage.starts().first().cloned());
                stage.make(ENDS);
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            assert_eq!(cell.take(), Some(kept));
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "status 1 phase=Closing",
                "counts 1 reports_late=none",
                "end 1 signal=9 label=none",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
            assert_eq!(stage.starts()[1].label, "fault");
        },
    );
}

/// A hand-over that the cell refuses on each of its tries is abandoned ahead of the next start: the case
/// holds the cell, as its other side would, from the child's frames until the second start stands, so each
/// publication and each of the hand-over's three tries is refused. The next child starts behind the end all
/// the same, with the end's label, and the cell holds nothing, under the hold and behind it. A shell that
/// tried until the cell took the status would start no child while the cell is held, and the wait for the
/// second start would fail.
#[test]
fn a_hand_over_the_cell_refuses_on_each_try_is_abandoned_and_the_next_child_starts() {
    exact_child::run(
        "bind::supervise::tests::a_hand_over_the_cell_refuses_on_each_try_is_abandoned_and_the_next_child_starts",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-abandoned");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                let held = status(incarnation, Phase::Held, Some(Ended::Held));
                frames.push(("final", held));
                frames
            };
            let read = std::sync::OnceLock::new();
            let first = "w=hold,f=starting,f=serving,f=final,b,w=go,x=4";
            let (ended, said) = staged(&stage, &[first, "serve"], &cell, &laid, |stage| {
                let other_side = cell.hold();
                stage.make("hold");
                stage.recorded("status ", " phase=Held");
                stage.make("go");
                until("the second start", || stage.starts().get(1).cloned());
                let under = *other_side;
                drop(other_side);
                read.set((under, cell.take())).unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            assert_eq!(read.into_inner(), Some((None, None)));
            let starts = stage.starts();
            let labels: Vec<&str> = starts.iter().map(|began| began.label.as_str()).collect();
            assert_eq!(labels, ["none", "held"]);
        },
    );
}

/// While a supervisor's child serves, a second supervisor of the same state directory is refused ahead of
/// its first child and of any status: its cell stays empty and it prints nothing, no second child starts,
/// and the serving child's later status, with its progress, reaches the first supervisor's cell. A second
/// supervisor that announced a child ahead of its lock would put a `Starting` status of its own into a
/// cell, and one that was admitted would start a child beside the serving one.
#[test]
fn a_second_supervisor_is_refused_while_the_first_one_s_child_serves_and_that_child_s_progress_reaches_the_cell()
 {
    exact_child::run(
        "bind::supervise::tests::a_second_supervisor_is_refused_while_the_first_one_s_child_serves_and_that_child_s_progress_reaches_the_cell",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-second-serving");
            let cell = StatusCell::default();
            let progressed = |incarnation: Incarnation| Status {
                io: 5,
                completions: 9,
                ..status(incarnation, Phase::Serving, None)
            };
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("progress", progressed(incarnation)));
                frames
            };
            let act = "t,f=starting,f=serving,b,w=go,f=progress,i";
            let (ended, said) = staged(&stage, &[act], &cell, &laid, |stage| {
                stage.recorded("status ", " phase=Serving");
                let began = until("the start", || stage.starts().first().cloned());
                let (later, stop, mut err) =
                    (StatusCell::default(), AtomicBool::new(false), Vec::new());
                let refused = supervise(Supervision {
                    state: &stage.state,
                    volume: VolumeId::new("vol-0a").unwrap(),
                    instance: instance(),
                    program: Program {
                        path: Path::new("/bin/sh"),
                        words: &|_, _, _, _| panic!("a refused supervisor starts no child"),
                        exited: &exited,
                    },
                    policy: policy(),
                    time: &Source::INITIAL,
                    cell: &later,
                    ranges: &[],
                    stop: &stop,
                    err: &mut err,
                });
                assert!(matches!(refused, Err(Failed::Supervised)), "{refused:?}");
                assert_eq!((later.take(), err), (None, Vec::new()));
                stage.make("go");
                let running = run_of(&began);
                let reached = || cell.take().filter(|status| *status == progressed(running));
                until("the serving child's progress", reached);
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            assert_eq!(stage.starts().len(), 1);
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "counts 1 reports_late=none",
                "end 1 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// A line of another tag that a child printed is read from the record while that child still runs, with no
/// lock and with the fields of its record line, and it is not returned behind a later start: the reader
/// returns the kept lines of the newest start alone. A reader that took the supervisor's lock would be
/// refused beside the running shell, and one that returned every kept line of the record would show a
/// parked restart's request behind the start that superseded it.
#[test]
fn a_kept_line_is_read_while_its_child_still_runs_and_is_not_returned_behind_a_later_start() {
    exact_child::run(
        "bind::supervise::tests::a_kept_line_is_read_while_its_child_still_runs_and_is_not_returned_behind_a_later_start",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-kept-line");
            let (ended, said) = supervised(&stage, &["parked", "serve"], |stage| {
                let text = " text=retirement volume=vol-0a request=flip target=3.7.2";
                let line = stage.recorded("line ", text);
                let first = until("the first start", || stage.starts().first().cloned());
                assert!(Path::new(&format!("/proc/{}", first.pid)).exists());
                let start = stage.recorded("start ", "");
                let printed = format!(
                    "start volume=vol-0a incarnation={incarnation} at_us={} pid={} phase=none\n\
                     no end\n\
                     line volume=vol-0a incarnation={incarnation} at_us={}{text}\n",
                    field(&start, "at_us="),
                    first.pid,
                    field(&line, "at_us="),
                    incarnation = first.incarnation,
                );
                assert_eq!(newest(&stage.state).unwrap().to_string(), printed);
                stage.make(ENDS);
                let second = until("the second start", || stage.starts().get(1).cloned());
                let later = until("the second start's line", || {
                    let reading = newest(&stage.state).unwrap();
                    let restarted = |start: &super::Started| start.pid == second.pid;
                    reading
                        .start
                        .as_ref()
                        .is_some_and(restarted)
                        .then_some(reading)
                });
                assert!(later.lines.is_empty(), "{later:?}");
                let ended = later.end.map(|end| (end.incarnation.get(), end.waited));
                assert_eq!(ended, Some((first.incarnation, Waited::Signal(9))));
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
        },
    );
}

/// The history of an exit behind a child's last frames. The first child writes its `Starting` status, which
/// the case takes from the cell, and then the status of each entry of `last`, one at a time: the entry's
/// frame name, its phase, and whether the case holds the cell, as its other side would, while that frame
/// comes, so that the cell refuses it. Behind each frame the case takes what the cell holds. The child then
/// exits with `code`, and the case takes from the cell once more behind the second start, whose child
/// writes no frame. The record's `end` line of the first child is held to that exit status. Returns the
/// first child's incarnation, what the cell held behind each frame, and what it held behind the exit.
fn exited_behind(
    tag: &str,
    last: &[(&'static str, Phase, bool)],
    code: u8,
) -> (Incarnation, Vec<Option<Status>>, Option<Status>) {
    let stage = Stage::new(tag);
    let cell = StatusCell::default();
    let laid = |incarnation: Incarnation, ended: Option<Ended>| {
        let mut frames = vec![("starting", status(incarnation, Phase::Starting, ended))];
        for (name, phase, _) in last {
            frames.push((*name, status(incarnation, *phase, None)));
        }
        frames
    };
    let steps: Vec<String> = last
        .iter()
        .map(|(name, ..)| format!("w=on-{name},f={name}"))
        .collect();
    let first = format!("f=starting,{},b,w=go,x={code}", steps.join(","));
    let read = std::sync::OnceLock::new();
    let (ended, said) = staged(&stage, &[&first, "serve"], &cell, &laid, |stage| {
        stage.recorded("status ", " phase=Starting");
        assert!(cell.take().is_some(), "the cell took the `Starting` status");
        let mut took = Vec::new();
        for (name, phase, refused) in last {
            let other_side = refused.then(|| cell.hold());
            stage.make(&format!("on-{name}"));
            stage.recorded("status ", &format!(" phase={phase:?}"));
            drop(other_side);
            took.push(cell.take());
        }
        stage.make("go");
        until("the second start", || stage.starts().get(1).cloned());
        read.set((took, cell.take())).unwrap();
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    assert_eq!(said, "");
    // The history's premise: the first child ended by the exit status the case named.
    let label = word(exited(i32::from(code), None).label);
    let end = format!("end 1 exit={code} label={label}");
    assert!(stage.told().contains(&end), "{end}: {:#?}", stage.record());
    let (took, behind) = read.into_inner().unwrap();
    (run_of(&stage.starts()[0]), took, behind)
}

/// A serving status that stands as a child's last frame is published once, when it comes, and handed over
/// behind no exit: where the cell took it, the cell holds that one publication until its take and nothing
/// behind the exit, and where the cell refused it, it is dropped with its child. A shell that handed on
/// whatever frame came last would publish the serving status a second time behind the exit, and one that
/// handed on every refused last frame would publish a serving status for a process that has ended.
#[test]
fn a_serving_status_that_stands_last_is_published_once_and_handed_over_behind_no_exit() {
    exact_child::run(
        "bind::supervise::tests::a_serving_status_that_stands_last_is_published_once_and_handed_over_behind_no_exit",
        CHILD_DEADLINE,
        || {
            let (first, took, behind) = exited_behind(
                "supervise-serving-last",
                &[("serving", Phase::Serving, false)],
                0,
            );
            let serving = status(first, Phase::Serving, None);
            assert_eq!((took, behind), (vec![Some(serving)], None), "taken");
            let (_, took, behind) = exited_behind(
                "supervise-serving-refused",
                &[("serving", Phase::Serving, true)],
                0,
            );
            assert_eq!((took, behind), (vec![None], None), "refused");
        },
    );
}

/// A final status that the cell took when it came is published no second time behind the exit, and a status
/// the cell refused is not kept behind a later one that it took: a child whose last frame is a held status
/// the cell took leaves the cell empty behind that take and behind the exit, and a child whose parked
/// status the cell refused and whose later closing status it took leaves it empty as well. A shell that
/// handed a final status over although the cell held it would publish the held status twice, and one that
/// kept the last refused status until the exit would publish the parked status over the closing one.
#[test]
fn a_final_status_the_cell_took_is_handed_over_no_more_and_a_refused_one_is_not_kept_behind_a_later_one()
 {
    exact_child::run(
        "bind::supervise::tests::a_final_status_the_cell_took_is_handed_over_no_more_and_a_refused_one_is_not_kept_behind_a_later_one",
        CHILD_DEADLINE,
        || {
            let (first, took, behind) =
                exited_behind("supervise-final-taken", &[("held", Phase::Held, false)], 4);
            let held = status(first, Phase::Held, None);
            assert_eq!((took, behind), (vec![Some(held)], None), "taken");
            let last = [
                ("parked", Phase::Parked, true),
                ("closing", Phase::Closing, false),
            ];
            let (first, took, behind) = exited_behind("supervise-final-later", &last, 3);
            let closing = status(first, Phase::Closing, None);
            assert_eq!((took, behind), (vec![None, Some(closing)], None), "later");
        },
    );
}

/// Which refused status an exit hands over: a parked status that the cell refused when it came reads back
/// from the cell behind the exit, and a refused status of a phase behind which an agent counts an owner's
/// silence does not. A recovering, a standby and a withdrawn status, each as a child's last frame, and a
/// `Starting` status as a child's only frame leave the cell empty behind the exit. A shell that handed no
/// parked status over would leave the cell empty behind the first exit, and one that handed over a status
/// of one of the four phases would publish it for a process that has ended.
#[test]
fn a_refused_parked_status_is_handed_over_and_a_refused_status_of_a_running_phase_is_not() {
    exact_child::run(
        "bind::supervise::tests::a_refused_parked_status_is_handed_over_and_a_refused_status_of_a_running_phase_is_not",
        CHILD_DEADLINE,
        || {
            let last = [("parked", Phase::Parked, true)];
            let (first, took, behind) = exited_behind("supervise-phase-parked", &last, 3);
            let parked = status(first, Phase::Parked, None);
            assert_eq!((took, behind), (vec![None], Some(parked)), "Parked");
            for phase in [Phase::Recovering, Phase::Standby, Phase::Withdrawn] {
                let tag = format!("supervise-phase-{phase:?}");
                let (_, took, behind) = exited_behind(&tag, &[("last", phase, true)], 3);
                assert_eq!((took, behind), (vec![None], None), "{phase:?}");
            }
            // A second `Starting` status writes no line to the record, so the refused one is the child's
            // only frame here, and the child waits for the hold of the cell ahead of it.
            let stage = Stage::new("supervise-phase-starting");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                vec![("starting", status(incarnation, Phase::Starting, ended))]
            };
            let read = std::sync::OnceLock::new();
            let first = "w=hold,f=starting,b,w=go,x=3";
            let (ended, said) = staged(&stage, &[first, "serve"], &cell, &laid, |stage| {
                let other_side = cell.hold();
                stage.make("hold");
                stage.recorded("status ", " phase=Starting");
                let under = *other_side;
                drop(other_side);
                stage.make("go");
                until("the second start", || stage.starts().get(1).cloned());
                read.set((under, cell.take())).unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            assert_eq!(read.into_inner(), Some((None, None)), "Starting");
        },
    );
}

/// The numbers of the entries of a descriptor table, `/proc/<process>/fd`. An entry that is gone by the time
/// it is read is left out: the listing itself holds a descriptor while it runs.
fn table(process: &str) -> BTreeSet<RawFd> {
    let listed = fs::read_dir(format!("/proc/{process}/fd")).expect("a descriptor table");
    let number = |entry: io::Result<fs::DirEntry>| {
        let name = entry.ok()?.file_name();
        name.to_str()?.parse::<RawFd>().ok()
    };
    listed.filter_map(number).collect()
}

/// The file a descriptor of a process names, as the process table links it.
fn linked(process: &str, number: RawFd) -> Option<String> {
    let link = fs::read_link(format!("/proc/{process}/fd/{number}")).ok()?;
    Some(link.to_string_lossy().into_owned())
}

/// The access mode of a descriptor of a process, from its status flags in the process table.
fn access(process: &str, number: RawFd) -> libc::c_int {
    let info = fs::read_to_string(format!("/proc/{process}/fdinfo/{number}")).expect("its flags");
    let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
    let flags = libc::c_int::from_str_radix(flags.expect("a flags line").trim(), 8).unwrap();
    flags & libc::O_ACCMODE
}

/// A child takes the write end of its status pipe and no other descriptor of its supervisor
/// (STATUS-END-TO-THE-CHILD). The case reads the descriptor table of a stub child that serves: it holds the
/// three standard streams, the number the child's command line names, and beside them only what this
/// process held open across an exec ahead of the supervision. The case waits for the table to read so,
/// since the stub holds one descriptor more while it stands inside a redirection of its own. That number
/// is a pipe's write end in the child, and this process holds one descriptor on the same pipe, its read
/// end. A launch that made the pipe without close-on-exec would show the read end in the child's table, and
/// one that kept its own copy of the write end would hold two descriptors on the pipe.
#[test]
fn a_child_takes_the_write_end_of_its_status_pipe_and_no_other_descriptor_of_its_supervisor() {
    exact_child::run(
        "bind::supervise::tests::a_child_takes_the_write_end_of_its_status_pipe_and_no_other_descriptor_of_its_supervisor",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-descriptors");
            // What a child of this process takes whatever the shell does: its descriptors that stand open
            // across an exec.
            let inherited: BTreeSet<RawFd> = (table("self").into_iter())
                .filter(|number| {
                    // SAFETY: `fcntl` with `F_GETFD` takes its arguments by value and reads one flag.
                    let flags = unsafe { libc::fcntl(*number, libc::F_GETFD) };
                    flags >= 0 && flags & libc::FD_CLOEXEC == 0
                })
                .collect();
            let (ended, said) = supervised(&stage, &["serve"], |stage| {
                let began = until("the start", || stage.starts().first().cloned());
                let start = stage.recorded("start ", "");
                let named = start.rsplit(' ').next().expect("a last word");
                let status: RawFd = named.parse().expect("the status descriptor's number");
                let child = began.pid.to_string();
                let mut expected = inherited.clone();
                expected.extend([0, 1, 2, status]);
                // A child inside a redirection of its own holds one descriptor more for that moment.
                until("the child's descriptor table", || {
                    (table(&child) == expected).then_some(())
                });
                let pipe = linked(&child, status).expect("the status descriptor's file");
                assert!(pipe.starts_with("pipe:["), "{pipe}");
                assert_eq!(access(&child, status), libc::O_WRONLY);
                let own: Vec<RawFd> = (table("self").into_iter())
                    .filter(|number| linked("self", *number).as_deref() == Some(&pipe))
                    .collect();
                let [read] = own[..] else {
                    panic!("one descriptor of this process on the status pipe: {own:?}");
                };
                assert_eq!(access("self", read), libc::O_RDONLY);
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
        },
    );
}

/// A process that outlives a child with the write end of its status pipe holds no start: at the child's end
/// the shell takes what the pipe holds and waits for no end of the pipe. The first child starts a process
/// that keeps the write end until the script's word, the file `released`, and for 90 s at the most, writes
/// a starting and a held status and exits, and the second start
/// stands while that process still holds a pipe under the status descriptor's number. A shell that read the
/// pipe to its end would start no child before that process ended, past the 30 s a case waits for a state.
/// The script gives the word at its end, and the process ends by itself: it is no child of the case, so the
/// case sends it no signal.
#[test]
fn a_process_that_keeps_the_status_pipe_s_write_end_behind_its_child_holds_no_start() {
    exact_child::run(
        "bind::supervise::tests::a_process_that_keeps_the_status_pipe_s_write_end_behind_its_child_holds_no_start",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-kept-end");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let held = status(incarnation, Phase::Held, Some(Ended::Held));
                let starting = status(incarnation, Phase::Starting, ended);
                vec![("starting", starting), ("final", held)]
            };
            let kept = std::sync::OnceLock::new();
            let first = "h,f=starting,f=final,b,x=4";
            let (ended, said) = staged(&stage, &[first, "serve"], &cell, &laid, |stage| {
                until("the second start", || stage.starts().get(1).cloned());
                let keeper = until("the keeping process", || {
                    stage.text("keeper").trim().parse::<u32>().ok()
                });
                let start = stage.recorded("start ", "");
                let named = start.rsplit(' ').next().expect("a last word");
                let status: RawFd = named.parse().expect("the status descriptor's number");
                kept.set(linked(&keeper.to_string(), status)).unwrap();
                stage.make("released");
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let kept = kept
                .into_inner()
                .flatten()
                .expect("the keeper's descriptor");
            assert!(kept.starts_with("pipe:["), "{kept}");
            // The cell holds the child's last status: the shell took the frames ahead of the end.
            let held = status(run_of(&stage.starts()[0]), Phase::Held, Some(Ended::Held));
            assert_eq!(cell.take(), Some(held));
        },
    );
}

/// Whether the process `pid` has ended and stands unreaped, as the process table states it.
fn ended_unreaped(pid: u32) -> bool {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let state = stat.rsplit_once(')').map(|(_, behind)| behind.trim_start());
    state.is_some_and(|state| state.starts_with('Z'))
}

/// The frames a child left in its status pipe are taken whole at its end, ahead of the wait that reaps it.
/// The first child writes a starting status, a frame the shell refuses and eight statuses behind it, each
/// of another phase than the one before it, and exits. The shell's line for the refused frame returns, as a
/// slow error stream's would, only once that child has ended and stands unreaped, so the eight frames stand
/// in the pipe then: the turn that said the line takes three of them at the most, and the turn of the end
/// the rest. A shell that took no frame at a child's end would leave five or more of them unread, and one
/// that took a turn's four would leave one or more.
#[test]
fn the_frames_a_child_left_behind_a_blocked_line_are_taken_whole_at_its_end() {
    exact_child::run(
        "bind::supervise::tests::the_frames_a_child_left_behind_a_blocked_line_are_taken_whole_at_its_end",
        CHILD_DEADLINE,
        || {
            const BEHIND: [(&str, Phase); 8] = [
                ("a", Phase::Recovering),
                ("b", Phase::Serving),
                ("c", Phase::Withdrawn),
                ("d", Phase::Serving),
                ("e", Phase::Withdrawn),
                ("f", Phase::Serving),
                ("g", Phase::Withdrawn),
                ("h", Phase::Closing),
            ];
            let stage = Stage::new("supervise-left-frames");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = vec![("starting", status(incarnation, Phase::Starting, ended))];
                frames.extend(BEHIND.map(|(name, phase)| (name, status(incarnation, phase, None))));
                frames
            };
            let blocked = |line: &[u8]| {
                if line.ends_with(b"is refused and dropped: Length\n") {
                    let began = until("the first start", || stage.starts().first().cloned());
                    until("the first child's end", || {
                        ended_unreaped(began.pid).then_some(())
                    });
                }
            };
            let staging = Staging {
                ahead: &|_| (),
                cell: &cell,
                exited: &exited,
                laid: &laid,
                policy: policy(),
                ranges: &[],
                said: &blocked,
            };
            let left: Vec<String> = BEHIND.iter().map(|(name, _)| format!("f={name}")).collect();
            let first = format!("b,f=starting,f=short,{},x=3", left.join(","));
            let (ended, said) = ran(&stage, &[&first, "serve"], &staging, |stage| {
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let running = run_of(&stage.starts()[0]);
            let one_line =
                said.lines().count() == 1 && said.ends_with("is refused and dropped: Length\n");
            assert!(one_line, "{said}");
            let mut told = vec!["start 1".to_owned(), "status 1 phase=Starting".to_owned()];
            told.extend(BEHIND.map(|(_, phase)| format!("status 1 phase={phase:?}")));
            told.push("counts 1 reports_late=none".to_owned());
            told.push("end 1 exit=3 label=rerun".to_owned());
            assert_eq!(stage.told().get(..told.len()), Some(&told[..]));
            assert_eq!(cell.take(), Some(status(running, Phase::Closing, None)));
        },
    );
}

/// The backoff starts over behind each incarnation that served (CORE-DECIDES): the shell steps the core with
/// each status of the running child, so an incarnation that published `Serving` ends with the core's count
/// of ends at zero, and the next start stands the policy's first backoff behind it. Twelve
/// children in a row each write a `Starting` status and a `Serving` status that names a tenure, which is the
/// status the core reads as a served tenure's (`Status::served`), and exit, under a policy whose backoff
/// of 10 ms doubles to a cap of 40 s, and the thirteenth start is reached. A shell that read the frames and
/// never stepped the core with one would double the backoff behind each of the twelve ends, 10 ms to
/// 20.48 s, and would have waited 40.95 s by the thirteenth start, which is past the 30 s a case waits for
/// a state: the wait for that start fails. The record's times are held to the backoff from below alone.
#[test]
fn the_backoff_starts_over_behind_each_incarnation_that_served() {
    exact_child::run(
        "bind::supervise::tests::the_backoff_starts_over_behind_each_incarnation_that_served",
        CHILD_DEADLINE,
        || {
            const SERVED: usize = 12;
            let stage = Stage::new("supervise-served");
            let terms = Terms {
                backoff_us: BACKOFF_US,
                cap_us: 40_000_000,
                run_behind_us: 1_000_000,
                start_us: 1_000_000,
                tries: 3,
            };
            let named = (
                ShardGeneration::new(1).unwrap(),
                ActivatedEpoch::new(2).unwrap(),
            );
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let serving = Status {
                    tenure: Some(named),
                    ..status(incarnation, Phase::Serving, ended)
                };
                vec![
                    ("starting", status(incarnation, Phase::Starting, ended)),
                    ("serving", serving),
                ]
            };
            let staging = Staging {
                ahead: &|_| (),
                cell: &StatusCell::default(),
                exited: &exited,
                laid: &laid,
                policy: Policy::new(terms, None).unwrap(),
                ranges: &[],
                said: &|_| (),
            };
            let mut acts = vec!["f=starting,f=serving,b,x=0"; SERVED];
            acts.push("serve");
            let (ended, said) = ran(&stage, &acts, &staging, |stage| {
                until("the start behind the twelfth end", || {
                    stage.starts().get(SERVED).cloned()
                });
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            assert_eq!(starts.len(), SERVED + 1, "{starts:?}");
            let served = |nth: usize| {
                [
                    format!("start {nth}"),
                    format!("status {nth} phase=Starting"),
                    format!("status {nth} phase=Serving"),
                    format!("counts {nth} reports_late=none"),
                    format!("end {nth} exit=0 label=stopped"),
                ]
            };
            let mut told: Vec<String> = (1..=SERVED).flat_map(served).collect();
            let last = SERVED + 1;
            told.extend([
                format!("start {last}"),
                format!("counts {last} reports_late=none"),
                format!("end {last} exit=0 label=stopped"),
            ]);
            assert_eq!(stage.told(), told);
            let record = stage.record();
            let ends = record.iter().filter(|line| line.starts_with("end "));
            let at_us = |line: &String| field(line, "at_us=").parse::<u64>().unwrap();
            for (end, next) in ends.map(at_us).zip(&starts[1..]) {
                assert!(next.incarnation >= end + BACKOFF_US, "{record:#?}");
            }
        },
    );
}

/// The backoff doubles behind each end the core counts (CORE-DECIDES): a status that is no `Serving` one
/// steps the core and counts for no tenure. Four children in a row each write a `Starting` status and exit
/// at once, unplanned and under no label the core leaves uncounted, under the cases' policy, whose backoff
/// of 10 ms doubles to 80 ms, and the record's times hold each next start to its backoff from below: 10,
/// 20, 40 and 80 ms behind the four ends. A shell that gave the core `Serving` for every status would start
/// each child 10 ms behind the end before it, so the third start would stand less than 20 ms behind the
/// second end and the fifth less than 80 ms behind the fourth.
#[test]
fn the_backoff_doubles_behind_each_incarnation_that_published_no_serving_status() {
    exact_child::run(
        "bind::supervise::tests::the_backoff_doubles_behind_each_incarnation_that_published_no_serving_status",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-unserved");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                vec![("starting", status(incarnation, Phase::Starting, ended))]
            };
            let unserved = "f=starting,b,x=0";
            let acts = [unserved, unserved, unserved, unserved, "serve"];
            let (ended, said) = staged(&stage, &acts, &cell, &laid, |stage| {
                until("the fifth start", || stage.starts().get(4).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            assert_eq!(starts.len(), 5, "{starts:?}");
            let unserved = |nth: usize| {
                [
                    format!("start {nth}"),
                    format!("status {nth} phase=Starting"),
                    format!("counts {nth} reports_late=none"),
                    format!("end {nth} exit=0 label=stopped"),
                ]
            };
            let mut told: Vec<String> = (1..=4).flat_map(unserved).collect();
            let last = [
                "start 5",
                "counts 5 reports_late=none",
                "end 5 exit=0 label=stopped",
            ];
            told.extend(last.map(str::to_owned));
            assert_eq!(stage.told(), told);
            let record = stage.record();
            let ends = record.iter().filter(|line| line.starts_with("end "));
            let at_us = |line: &String| field(line, "at_us=").parse::<u64>().unwrap();
            let backoffs = [10_000, 20_000, 40_000, 80_000];
            for ((end, next), backoff) in ends.map(at_us).zip(&starts[1..]).zip(backoffs) {
                assert!(next.incarnation >= end + backoff, "{backoff}: {record:#?}");
            }
        },
    );
}

/// The harness's judge of a supervision over a stage with no key file refuses a shell that says no line,
/// that says another line ahead of the refused read's, that says another class's line, and that says the
/// refused read's line twice, and hands on what a shell says behind the one line. A judge that looked for
/// the line anywhere in what the shell said, or that took any line of a refused read for it, would pass a
/// shell that no longer says this line first and once.
#[test]
fn the_harness_holds_a_stage_with_no_key_file_to_the_refused_read_s_one_line() {
    assert_eq!(behind_the_refusal(NO_AGENT), Ok(""));
    let followed = format!("{NO_AGENT}a line of the shell\n");
    assert_eq!(behind_the_refusal(&followed), Ok("a line of the shell\n"));
    let other_class = NO_AGENT.replace("host key", "state directory");
    let late = format!("a line of the shell\n{NO_AGENT}");
    for said in ["", "a line of the shell\n", &other_class, &late] {
        let refused = behind_the_refusal(said).expect_err("a shell with another first line");
        let opens = "the shell's first line is not the refused read's: ";
        assert!(refused.starts_with(opens), "{said:?}: {refused}");
    }
    for said in [
        format!("{NO_AGENT}{NO_AGENT}"),
        format!("{followed}{NO_AGENT}"),
    ] {
        let refused = behind_the_refusal(&said).expect_err("a shell that says the line twice");
        let opens = "the shell said the refused read's line twice: ";
        assert!(refused.starts_with(opens), "{said:?}: {refused}");
    }
}

/// The report the file of `stage`'s state directory holds, as the report's reader accepts its bytes under
/// the report key of the stage's host key, and `None` where no file stands. Each read is judged by a reader
/// of its own, so a seal read twice is accepted twice.
pub(super) fn sealed(stage: &Stage) -> Option<HostReport> {
    let bytes = match fs::read(stage.state.join(REPORT_NAME)) {
        Ok(bytes) => bytes,
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => panic!("read the report file: {error}"),
    };
    let accepted = Reader::default().accept(&bytes, |_| Some(ReportKey::derive(&HOST_KEY)));
    Some(
        accepted
            .unwrap_or_else(|refused| panic!("the report's reader refuses the file: {refused:?}")),
    )
}

/// The first status of the run `incarnation` on a keyed stage's volume: `Starting`, with the label the start
/// carried and no entry.
fn starting(stage: &Stage, incarnation: Incarnation, ended: Option<Ended>) -> Status {
    let shard = Shard::new(1).unwrap();
    Status {
        ended,
        ..Status::idle(shard, stage.volume(), (1, incarnation), Phase::Starting)
    }
}

/// The final status of the run `incarnation` on a keyed stage's volume whose bring-up ended on a setup fault,
/// as that end's own builder makes it (`host::recover::setup_fault_status`).
fn setup_fault(stage: &Stage, incarnation: Incarnation) -> Status {
    let key = (&holder(stage), Shard::new(1).unwrap(), (1, incarnation));
    let fault = Exit::Fault("volume attach: Closed".to_owned());
    setup_fault_status(key, &fault).expect("a setup fault's final status")
}

/// What a report carries of `status`: its entry, under the status's phase and exit label.
pub(super) fn carried(status: &Status) -> VolumeEntry {
    VolumeEntry {
        phase: Some(status.phase),
        ended: status.ended,
        ..status.entry.expect("a status with an entry")
    }
}

/// The wall clock in microseconds since the Unix epoch, as a case reads it.
fn wall_us() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    u64::try_from(since.expect("a wall clock behind the epoch").as_micros()).unwrap()
}

/// The wall clock beside a reading of a clock that does not step, the two taken less than a millisecond
/// apart: a pair that a longer stand of the thread fell into is read again, so such a stand is not read as
/// a step of the wall clock.
fn wall_beside_steady() -> (u64, Instant) {
    loop {
        let steady = Instant::now();
        let wall = wall_us();
        if steady.elapsed() < Duration::from_millis(1) {
            return (wall, steady);
        }
    }
}

/// The boot clock in microseconds, which the shell reads for its agent's turns and so paces the seals, as
/// a case reads it.
fn boot_us() -> u64 {
    let clock = BootClock::default();
    clock.now_us().expect("a reading of the boot clock")
}

/// An early end's entry reaches the report file through a child, the status pipe, the shell's turn and the
/// agent's seal: a stub child writes its `Starting` status and then the final status the setup fault's own
/// builder made for its run, and exits as a fault; the next child serves and writes no status. The file
/// then holds a report that the report's reader accepts under the key derived from the state directory's
/// host key, whose one entry is the builder's, under the phase and the label of the final status, and whose
/// writer is the host of the store's host number. The report reads its detector 0 of 0, its producer
/// gauge unavailable and its health bit healthy, as an agent with no sync does. Its stamp is held from
/// below by the higher of two readings taken on the shell's thread ahead of the first start, behind the
/// agent's construction and its first seal and ahead of any status: the first seal's stamp, read from the
/// file, and the wall clock, read behind it. From above it is held by the script's reading of the wall
/// clock behind the report's read, or by the first seal's stamp where that stands higher. The writer stamps
/// a seal with the higher of the wall clock and the stamp before it, so behind a wall clock that stepped
/// back between the first seal and the reading behind it, a stamp that repeats the first seal's is the
/// right one, and the bracket admits it. Each reading of the wall clock is taken less than a millisecond
/// from a reading of a clock that does not step, so the case sees where the two clocks differ by more than
/// 10 ms over the span between the two pairs, and holds the stamp to no bracket then. It sees no step that
/// the wall clock made and took back inside that span, and a difference it sees is no proof of a step. The
/// report's
/// instance is the one the host shows of itself, which is not the one the stage's configuration names, and
/// its build is the running executable's. A shell that took nothing
/// from its cell, an agent built under another key, and a turn that installed no seal each leave no such
/// report; a turn that gave its agent no wall clock stamps its seals 0, one that kept the wall clock of the
/// agent's construction stamps them below the reading ahead of the first start, on a wall clock that did
/// not step back behind the construction, an agent that sealed the
/// configuration's instance names another than the host shows, and an agent built with no build identity
/// seals no digest. What the host shows of itself is the run's own host's: the agent's construction reads
/// it with no fixture a case can set. On a host that shows an instance the case holds the sealed one to it;
/// on a host that shows none it holds the report to none, and cannot tell there an agent that seals what
/// the host shows from one that seals no instance.
#[test]
fn an_early_end_s_entry_reads_in_the_report_file_as_the_report_s_reader_accepts_it() {
    exact_child::run(
        "bind::supervise::tests::an_early_end_s_entry_reads_in_the_report_file_as_the_report_s_reader_accepts_it",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-early-end");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                vec![
                    ("starting", starting(&stage, incarnation, ended)),
                    ("final", setup_fault(&stage, incarnation)),
                ]
            };
            let read = OnceLock::new();
            let acts = ["f=starting,f=final,b,x=6", "serve"];
            let ahead = Cell::new(None);
            let first_start = |starts: usize| {
                if starts == 0 {
                    let first = sealed(&stage).map(|report| report.sealed_at_us);
                    ahead.set(Some((first, wall_beside_steady())));
                }
            };
            let staging = Staging {
                ahead: &first_start,
                cell: &cell,
                exited: &exited,
                laid: &laid,
                policy: policy(),
                ranges: &[],
                said: &|_| (),
            };
            let (ended, said) = ran(&stage, &acts, &staging, |stage| {
                let entered = |report: &HostReport| !report.entries.is_empty();
                let report = until("a report that holds an entry", || {
                    sealed(stage).filter(entered)
                });
                read.set((report, wall_beside_steady())).unwrap();
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let (report, (behind_us, behind)) =
                read.into_inner().expect("the report the script read");
            let first = run_of(&stage.starts()[0]);
            assert_eq!(report.entries, [carried(&setup_fault(&stage, first))]);
            assert_eq!(report.writer.host, Host::new(HOST).unwrap());
            let (first_us, (ahead_us, ahead)) =
                ahead.take().expect("the readings ahead of the first start");
            let first_us = first_us.expect("the first seal's report ahead of the first start");
            let stamp_us = report.sealed_at_us;
            assert_ne!(stamp_us, 0);
            // The two clocks agree on the span between the two pairs within the slew a disciplined clock
            // is given, or the stamp is held to no bracket.
            let steady = i128::try_from(behind.duration_since(ahead).as_micros()).unwrap();
            let walked = i128::from(behind_us) - i128::from(ahead_us);
            let differ = (walked - steady).abs() > 10_000;
            let held = ahead_us.max(first_us)..=behind_us.max(first_us);
            assert!(
                differ || held.contains(&stamp_us),
                "a stamp of {stamp_us} outside {held:?}"
            );
            let tracked = Members::Known { used: 0, limit: 0 };
            let host = report.host;
            assert_eq!(
                (host.detector.peers, host.producer_missing, host.health),
                (tracked, Members::Unavailable, Some(Health::Healthy))
            );
            let shown = shown_instance(&super::super::Host::system());
            assert_ne!(shown, Some(instance()));
            assert_eq!(host.instance, shown);
            assert!(host.build.digest.is_some());
            assert_eq!(host.build, BuildIdentity::running());
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "counts 1 reports_late=none",
                "end 1 exit=6 label=fault",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// The exit table's sleep under which a seal is due at the successor's start: longer than the report period.
const PAST_THE_PERIOD: Duration = Duration::from_micros(STATUS_US + STATUS_US / 10);
/// The exit table's sleep under which no seal is due at the successor's start: past the backoff of the
/// cases' policy and well inside the report period.
const PAST_THE_BACKOFF: Duration = Duration::from_micros(2 * BACKOFF_US);

/// What one hand-over ahead of a start left ([`handed_over`]).
struct Handed {
    /// The final status's entry, as a report carries it.
    entry: VolumeEntry,
    /// The sequence of the report that stood at the first child's end, read in the exit table on the
    /// shell's thread, behind the turn that reaped the child and ahead of the table's sleep.
    seen: u64,
    /// The boot clock, which paces the agent's seals, when the shell asked for the successor's words, read
    /// beside `at_start`.
    at_us: u64,
    /// A reading of the boot clock behind which the seal the script saw ahead of the first child's end was
    /// installed: the reading ahead of the script's last look at the file that did not show that seal.
    seal_behind_us: u64,
    /// Whether the cell held no status when the shell asked for the successor's words, behind the start's
    /// turn and ahead of the launch.
    drained: bool,
    /// The report the file held when the shell asked for the successor's words, ahead of its launch.
    at_start: Option<HostReport>,
    /// The report the file held once two seals had followed the record's line of the successor's first
    /// status.
    behind: HostReport,
    /// The record as a case states it.
    told: Vec<String>,
}

/// The history of a hand-over ahead of a start: the first child writes its `Starting` status and, as its
/// final one, the park of a setup fault's final status, while the case holds the cell, so the cell refuses
/// both and the keeper hands the final status over behind the child's end. The child ends right behind a
/// seal the case saw, and the exit table reads the report that stands at the end and then sleeps for `slept`
/// on the shell's thread, past the backoff: the
/// tick at the hand-over's close is due, the start comes back from the loop's rest with no `poll`, and the
/// turn in the start is the one take between the hand-over and the successor, whose first act is its
/// `Starting` status.
fn handed_over(tag: &str, slept: Duration) -> Handed {
    let stage = Stage::keyed(tag);
    let cell = StatusCell::default();
    let fault = Exit::Fault("volume attach: Closed".to_owned());
    let parked = |incarnation: Incarnation| setup_fault(&stage, incarnation).parked(&fault);
    let laid = |incarnation: Incarnation, ended: Option<Ended>| {
        vec![
            ("starting", starting(&stage, incarnation, ended)),
            ("final", parked(incarnation)),
        ]
    };
    let at_end = Cell::new(None);
    let table = |code: i32, carried: Option<Ended>| {
        if code == 6 {
            at_end.set(sealed(&stage).map(|report| report.sequence));
            std::thread::sleep(slept);
        }
        exited(code, carried)
    };
    let at_start = Cell::new(None);
    let at_us = Cell::new(0);
    let drained = Cell::new(false);
    let ahead = |starts: usize| {
        if starts == 1 {
            at_start.set(sealed(&stage));
            at_us.set(boot_us());
            drained.set(cell.hold().is_none());
        }
    };
    let staging = Staging {
        ahead: &ahead,
        cell: &cell,
        exited: &table,
        laid: &laid,
        policy: policy(),
        ranges: &[],
        said: &|_| (),
    };
    let behind = OnceLock::new();
    let acts = ["w=hold,f=starting,f=final,b,w=go,x=6", "t,f=starting,b,i"];
    let (ended, said) = ran(&stage, &acts, &staging, |stage| {
        let other_side = cell.hold();
        stage.make("hold");
        stage.recorded("status ", " phase=Parked");
        assert_eq!(*other_side, None, "the held cell refused each frame");
        drop(other_side);
        // Each look at the file stands behind a reading of the boot clock, and the reading ahead of the
        // last look that showed no later seal stands ahead of that seal's install.
        let mut looked_us = 0;
        let seen = until("a seal", || {
            looked_us = boot_us();
            sealed(stage)
        })
        .sequence;
        until("the next seal", || {
            let ahead_us = boot_us();
            let next = sealed(stage).filter(|report| report.sequence > seen);
            if next.is_none() {
                looked_us = ahead_us;
            }
            next
        });
        stage.make("go");
        let second = until("the second start", || stage.starts().get(1).cloned());
        let own = format!(
            "status volume={} incarnation={} ",
            stage.volume().as_str(),
            second.incarnation
        );
        stage.recorded(&own, " phase=Starting");
        let taken = until("a seal", || sealed(stage)).sequence;
        let later = |report: &HostReport| report.sequence >= taken + 2;
        let report = until("two seals behind the successor's first status", || {
            sealed(stage).filter(later)
        });
        behind.set((report, looked_us)).unwrap();
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    assert_eq!(said, "");
    let first = run_of(&stage.starts()[0]);
    let (behind, seal_behind_us) = behind.into_inner().expect("the report the script read");
    Handed {
        entry: carried(&parked(first)),
        seen: at_end.take().expect("a report at the first child's end"),
        at_us: at_us.get(),
        seal_behind_us,
        drained: drained.get(),
        at_start: at_start.take(),
        behind,
        told: stage.told(),
    }
}

/// The judge of the take ahead of a start, behind a hand-over that closed with a seal due: the report the
/// file held when the shell asked for the successor's words carries the final status's entry alone.
fn sealed_ahead_of_the_successor(handed: &Handed) -> Result<(), String> {
    match &handed.at_start {
        Some(report) if report.entries == [handed.entry] => Ok(()),
        _ => {
            Err("the report at the successor's start holds no entry of the final status".to_owned())
        }
    }
}

/// The judge of the take ahead of a start on either side of a seal deadline: the cell held no status when
/// the shell asked for the successor's words.
fn taken_ahead_of_the_successor(handed: &Handed) -> Result<(), String> {
    match handed.drained {
        true => Ok(()),
        false => Err("the cell holds a status at the successor's start".to_owned()),
    }
}

/// The history of a hand-over with no seal due at the successor's start ([`handed_over`] under
/// [`PAST_THE_BACKOFF`]), which holds only where less than a report period passed between the last seal
/// ahead of the first child's end and that start. The premise is read by the boot clock, which paces the
/// seals, and not by the file alone, since a shell that takes nothing ahead of a start installs no seal
/// there, whatever fell due: the report at the start is the one that stood at the end, and the boot clock
/// at the start reads less than a report period past a reading behind which the seal the script saw ahead
/// of the end was installed. That seal's own reading of the clock stands ahead of its install by the work
/// of its turn, which no case reads: under a shell that installs nothing at a start the premise is as near
/// as that, and under a shell that does, the unchanged sequence tells that no seal fell due. Where either
/// fails, a seal fell due in between, on a host that stalled for most of a period, and the history is run
/// again, three times at the most. Each history that `run` makes, one that is then run again among them,
/// is first held to `fixed`, the case's judgment of what stands on both sides of that premise: a history
/// that fails it fails the case there, whether or not a seal fell due in it, and no later history is made.
///
/// # Panics
///
/// Where a history fails `fixed`, at that history and with the judgment's words. Where a seal fell due in
/// each of three histories.
fn handed_over_early(
    tag: &str,
    fixed: impl Fn(&Handed) -> Result<(), String>,
    mut run: impl FnMut(&str) -> Handed,
) -> Handed {
    for history in 1..=3 {
        let handed = run(&format!("{tag}-{history}"));
        if let Err(wrong) = fixed(&handed) {
            panic!("history {history}: {wrong}");
        }
        let early = handed.at_start.as_ref().is_some_and(|report| {
            report.sequence == handed.seen && handed.at_us < handed.seal_behind_us + STATUS_US
        });
        if early {
            return handed;
        }
    }
    panic!(
        "a seal fell due between the first child's end and the successor's start in each of three \
         histories: the early side's premise was never met"
    );
}

/// What stands of a hand-over on both sides of a seal's deadline, and so whether or not a seal fell due
/// between the first child's end and the successor's start ([`handed_over_early`]): the cell held no status
/// at the successor's start, the report at that start carries no entry or the final status's entry alone,
/// the report two seals behind the successor's first status carries no entry, and the record is `told`.
fn handed_on_both_sides(handed: &Handed, told: &[&str]) -> Result<(), String> {
    taken_ahead_of_the_successor(handed)?;
    let at_start = handed.at_start.as_ref().map(|report| &*report.entries);
    match at_start {
        Some([]) => {}
        Some([entry]) if *entry == handed.entry => {}
        _ => {
            return Err(
                "the report at the successor's start holds another entry or is none".to_owned(),
            );
        }
    }
    if !handed.behind.entries.is_empty() {
        return Err("a report behind the successor's first status holds an entry".to_owned());
    }
    match handed.told == told {
        true => Ok(()),
        false => Err(format!("the record reads {:?}", handed.told)),
    }
}

/// A final status the keeper hands over reaches the agent ahead of the successor, on both sides of a seal
/// deadline: on both the cell holds no status when the shell asks for the successor's words. Where a seal is
/// due when the start is carried out, the report that stands in the file ahead of
/// the successor's launch carries the final status's entry. Where none is due, the report that stands there
/// is the one that stood at the first child's end and
/// carries no entry, since the agent took the status and sealed nothing for its sake. On both sides, once
/// the shell has recorded the successor's first status and two seals have followed, the report carries no
/// entry: the successor's status replaced the final one in the agent's one row of the volume, so no later
/// report holds it. The record is that of a restart behind a fault on both sides. A shell that took the
/// cell only behind a turn's `poll` would let the successor's first status replace the final one untaken:
/// the cell would hold it at the start on both sides,
/// and the report at the start would carry no entry on the first side.
#[test]
fn a_final_status_handed_over_ahead_of_a_start_is_sealed_where_a_seal_is_due_and_stands_in_no_report_behind_its_successor()
 {
    exact_child::run(
        "bind::supervise::tests::a_final_status_handed_over_ahead_of_a_start_is_sealed_where_a_seal_is_due_and_stands_in_no_report_behind_its_successor",
        CHILD_DEADLINE,
        || {
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Parked",
                "counts 1 reports_late=none",
                "end 1 exit=6 label=fault",
                "start 2",
                "status 2 phase=Starting",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            let due = handed_over("supervise-handed-due", PAST_THE_PERIOD);
            assert_eq!(sealed_ahead_of_the_successor(&due), Ok(()));
            assert_eq!(taken_ahead_of_the_successor(&due), Ok(()));
            assert_eq!(due.behind.entries, []);
            assert_eq!(due.told, told);
            let fixed = |handed: &Handed| handed_on_both_sides(handed, &told);
            let early = handed_over_early("supervise-handed-early", fixed, |tag| {
                handed_over(tag, PAST_THE_BACKOFF)
            });
            assert_eq!(taken_ahead_of_the_successor(&early), Ok(()));
            let at_start = early.at_start.expect("a report at the successor's start");
            assert_eq!(at_start.entries, []);
            assert_eq!(early.behind.entries, []);
            assert_eq!(early.told, told);
        },
    );
}

/// The control of the two judges above: a shell that leaves out the agent's turn of the tick that starts a
/// child takes nothing between the hand-over and the successor's launch, so with a seal due the report that
/// stands at the successor's start carries no entry of the final status, and with none due the cell still
/// holds that status there.
#[test]
fn control_a_shell_that_takes_nothing_ahead_of_a_start_fails_the_final_status_is_sealed_ahead_of_the_successor()
 {
    exact_child::run(
        "bind::supervise::tests::control_a_shell_that_takes_nothing_ahead_of_a_start_fails_the_final_status_is_sealed_ahead_of_the_successor",
        CHILD_DEADLINE,
        || {
            PLANT.set(Some(Plant::StartsUntaken));
            let untaken = handed_over("supervise-handed-untaken", PAST_THE_PERIOD);
            // The control reads the planted shell's history as it is: its own judgment below is the one
            // that the plant fails, so the history is held to nothing ahead of its premise.
            let early = handed_over_early(
                "supervise-handed-untaken-early",
                |_| Ok(()),
                |tag| handed_over(tag, PAST_THE_BACKOFF),
            );
            PLANT.set(None);
            assert_eq!(
                sealed_ahead_of_the_successor(&untaken),
                Err(
                    "the report at the successor's start holds no entry of the final status"
                        .to_owned()
                )
            );
            let held = Err("the cell holds a status at the successor's start".to_owned());
            assert_eq!(taken_ahead_of_the_successor(&untaken), held);
            assert_eq!(taken_ahead_of_the_successor(&early), held);
        },
    );
}

/// A hand-over's history that fails on both sides of its premise fails the case at that history, ahead of
/// the premise, and no second history is made. Each row gives [`handed_over_early`], under the judgment of
/// the case of a final status handed over ahead of a start ([`handed_on_both_sides`]), one history made by
/// hand from a sealer's two reports, one with no entry and one with the parked final status's entry, and an
/// early history with nothing wrong behind it. A history in which the cell held a status at the
/// successor's start fails at once beside a seal that fell due, and so does one whose report behind the
/// successor's first status holds the entry. A history with nothing wrong in which a seal fell due is run
/// again, and an early one is returned. A loop that asked its premise first would throw the first two
/// away and return the early history behind each.
#[test]
fn a_hand_over_s_history_that_fails_on_both_sides_of_its_premise_fails_ahead_of_a_second_history() {
    let stage = Stage::keyed("supervise-handed-fixed");
    let mut over = sealer_over(&stage);
    let fault = Exit::Fault("volume attach: Closed".to_owned());
    let parked = setup_fault(&stage, Incarnation::new(7).unwrap()).parked(&fault);
    let entry = carried(&parked);
    let bare = sealed_report(&mut over, &stage, 1, &[]);
    let with = sealed_report(&mut over, &stage, 2, &[parked]);
    assert_eq!((&bare.entries, &with.entries), (&vec![], &vec![entry]));
    let told = ["start 1", "end 1 exit=6 label=fault"];
    // A history made by hand: whether the cell held no status at the start, the report at the start, the
    // report behind the successor's first status, and whether no seal fell due.
    type Made<'m> = (bool, &'m HostReport, &'m HostReport, bool);
    let history = |(drained, at_start, behind, early): Made<'_>| Handed {
        entry,
        seen: if early { at_start.sequence } else { 0 },
        at_us: 0,
        seal_behind_us: 0,
        drained,
        at_start: Some(at_start.clone()),
        behind: behind.clone(),
        told: told.map(str::to_owned).to_vec(),
    };
    let early: Made<'_> = (true, &bare, &bare, true);
    let rows: [(&str, Made<'_>, usize, Option<&str>); 4] = [
        (
            "a cell that held a status, and a seal that fell due",
            (false, &with, &bare, false),
            1,
            Some("history 1: the cell holds a status at the successor's start"),
        ),
        (
            "an entry behind the successor's first status, and a seal that fell due",
            (true, &with, &with, false),
            1,
            Some("history 1: a report behind the successor's first status holds an entry"),
        ),
        (
            "nothing wrong, and a seal that fell due",
            (true, &with, &bare, false),
            2,
            None,
        ),
        ("an early history", early, 1, None),
    ];
    for (name, first, makes, fails) in rows {
        let mut made = 0;
        let fixed = |handed: &Handed| handed_on_both_sides(handed, &told);
        let ruled = caught(|| {
            handed_over_early("supervise-handed-fixed", fixed, |_| {
                made += 1;
                history(if made == 1 { first } else { early })
            })
        });
        let ruled = ruled.map(|handed| handed.drained);
        assert_eq!(
            ruled,
            fails.map_or(Ok(true), |words| Err(words.to_owned())),
            "{name}"
        );
        assert_eq!(made, makes, "{name}");
    }
}

/// The first backoff of [`slow_policy`], three and a half report periods.
const SLOW_BACKOFF_US: u64 = 3 * STATUS_US + STATUS_US / 2;

/// A policy whose backoff behind an end that is not planned is [`SLOW_BACKOFF_US`] at every count of ends,
/// inside the product's range of 1 s to 8 s, under which a shell rests behind such an end with no child
/// for longer than three report periods.
fn slow_policy() -> Policy {
    let terms = Terms {
        backoff_us: SLOW_BACKOFF_US,
        cap_us: SLOW_BACKOFF_US,
        ..policy().terms()
    };
    Policy::new(terms, None).unwrap()
}

/// The count of the seals that a writer of the report period makes over turns of its agent at `readings` of
/// the boot clock, in their order: one in the first turn, and one in each turn that reads a report period
/// or more behind the reading of the last seal (REPORT-PER-PERIOD of `host::agent`).
fn seals_due(readings: impl IntoIterator<Item = u64>) -> u64 {
    let (mut seals, mut due_us) = (0, 0);
    for read_us in readings {
        if read_us >= due_us {
            seals += 1;
            due_us = read_us + STATUS_US;
        }
    }
    seals
}

/// The readings of the agent's turns among `turns` ([`TURNS`]).
fn agent_turns(turns: &[Turn]) -> impl Iterator<Item = u64> + '_ {
    turns.iter().filter_map(|turn| match turn {
        Turn::Agent(read_us) => Some(*read_us),
        Turn::Rested => None,
    })
}

/// The agent has its turns while the shell rests with no child, and each turn of the rest at which a seal
/// is due makes it: under a backoff of three and a half report periods the case reads, in a test build,
/// what the shell did of its agent's turns ([`TURNS`]): each wake of the rest's sleep and the reading of
/// the boot clock at each turn it gave its agent. The report at the first child's end and the report that
/// stands when the shell asks for the successor's words are both read on the shell's thread: the one at
/// the end in the exit table, behind the turn that reaped the child and ahead of the backoff, and the one
/// at the start behind the turn of the tick that starts it. Each of the two stands at the sequence that a
/// writer of the report period reaches over the turns the shell had given by then ([`seals_due`]): no turn
/// that ran left a due seal unmade, and none made a seal that was not due. Each wake of the rest is
/// followed by a turn of the agent, and among the rest's turns ahead of the start's tick one was due. So
/// the case judges by the turns that were due and ran, and by no count of the turns that a sleep's length
/// leaves room for: a thread that stood still gave fewer turns, and the case holds the shell to those. A
/// shell that gave its agent no turn in its rest has a wake with no turn behind it, and a writer that
/// seals at each third period alone stands below the count at the start.
#[test]
fn the_agent_seals_through_a_backoff_with_no_child() {
    exact_child::run(
        "bind::supervise::tests::the_agent_seals_through_a_backoff_with_no_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-sealed-backoff");
            let (at_end, at_start) = (Cell::new(None), Cell::new(None));
            let table = |code: i32, carried: Option<Ended>| {
                if code == 6 {
                    at_end.set(Some((sealed(&stage), TURNS.with_borrow(Vec::len))));
                }
                exited(code, carried)
            };
            let ahead = |starts: usize| {
                if starts == 1 {
                    at_start.set(Some((sealed(&stage), TURNS.with_borrow(Vec::len))));
                }
            };
            let staging = Staging {
                ahead: &ahead,
                cell: &StatusCell::default(),
                exited: &table,
                laid: &|_, _| Vec::new(),
                policy: slow_policy(),
                ranges: &[],
                said: &|_| (),
            };
            TURNS.take();
            let (ended, said) = ran(&stage, &["b,x=6", "serve"], &staging, |stage| {
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let turns = TURNS.take();
            let (at_end, ended_at) = at_end.take().expect("the first child's end");
            let (at_start, started_at) = at_start.take().expect("the successor's start");
            let at_end = at_end.expect("a report at the first child's end");
            let at_start = at_start.expect("a report at the successor's start");
            let due = |up_to: usize| seals_due(agent_turns(&turns[..up_to]));
            assert_eq!(
                (at_end.sequence, at_start.sequence),
                (due(ended_at), due(started_at)),
                "the sequences at the end and at the start, and the seals due at the turns up to each"
            );
            let rest = &turns[ended_at..started_at];
            let unturned = |pair: &[Turn]| pair[0] == Turn::Rested && pair[1] == Turn::Rested;
            assert!(
                !rest.windows(2).any(unturned) && rest.last() != Some(&Turn::Rested),
                "a wake of the rest with no turn of the agent behind it: {rest:?}"
            );
            let tick = rest.iter().rposition(|turn| *turn == Turn::Rested);
            let ahead_of_the_tick = tick.map_or(0, |at| ended_at + at + 2);
            assert!(
                due(ahead_of_the_tick) > at_end.sequence,
                "no turn of the rest ahead of the start's tick was due: {rest:?}"
            );
            let told = [
                "start 1",
                "counts 1 reports_late=none",
                "end 1 exit=6 label=fault",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// A rest of two and a half report periods with no child holds two seals: the report that stands at its
/// end is at least two sequences above the report that stood at its beginning, whatever the time of the
/// last seal ahead of it. The case steps the turns itself, at times it sets: a sealer is given a turn each
/// [`TURN`] of the shell, with nothing in its cell, from its first turn, which seals, to a turn that stands
/// a part of a report period behind that seal, where the rest begins, and then through two and a half
/// report periods. The rest begins at the seal itself, a quarter, a half, three quarters and nineteen
/// twentieths of a period behind it. Two seals fall due in such a rest and the case asks for both, so a
/// writer that makes one of them a period late fails, and one that seals at each third period alone makes
/// none. The shell's own loop, which reads a clock that no case sets, is held to its turns by
/// [`the_agent_seals_through_a_backoff_with_no_child`].
#[test]
fn a_rest_of_two_and_a_half_report_periods_holds_two_seals_whatever_its_phase() {
    let turn_us = u64::try_from(TURN.as_micros()).unwrap();
    let rest_us = 2 * STATUS_US + STATUS_US / 2;
    for twentieths in [0, 5, 10, 15, 19] {
        let stage = Stage::keyed("supervise-stepped-rest");
        let (mut sealer, mut record, cell) = sealer_over(&stage);
        let mut turn = |at_us: u64| {
            let turned = sealer.turn(&[(stage.volume(), &cell)], &mut record, at_us);
            assert!(turned.sealed.is_ok(), "{twentieths}: {turned:?}");
            sealed(&stage).expect("a report behind the first turn")
        };
        let first_us = STATUS_US;
        let begins_us = first_us + twentieths * STATUS_US / 20;
        let mut at_us = first_us;
        let mut at_end = turn(at_us);
        while at_us < begins_us {
            at_us += turn_us;
            at_end = turn(at_us);
        }
        let mut at_start = at_end.clone();
        while at_us < begins_us + rest_us {
            at_us += turn_us;
            at_start = turn(at_us);
        }
        assert!(
            at_start.sequence >= at_end.sequence + 2,
            "sequence {} at the start behind sequence {} at the end",
            at_start.sequence,
            at_end.sequence
        );
    }
}

/// A report that does not replace the report file is said once, where the failure begins, and changes no
/// later turn: over a keyed stage with a directory at the report's staging name, which no install removes,
/// every install fails. The shell says the one line of the first, ahead of its first start, runs both
/// starts as a supervision whose installs pass does, and says no line for the installs that fail behind
/// it, with no report file in the state directory. The script waits three report periods, a lower bound
/// on the time that passes and no count of the installs tried, and then removes the directory. The report
/// that then stands in the file tells what was tried: seals are numbered as they are made, installed or
/// not, and none was installed before it, so its sequence of 3 or more shows two seals or more that were
/// made and not installed, the first of them said and the others not. The seals went on being made and
/// installed. A shell that said each failure would say a line a second, one that ended at the failure would
/// change a start or the stop, and one that dropped its agent there, or sealed no more behind it, would
/// never write the file.
#[test]
fn a_report_that_is_not_installed_is_said_once_and_changes_no_start() {
    exact_child::run(
        "bind::supervise::tests::a_report_that_is_not_installed_is_said_once_and_changes_no_start",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-uninstalled");
            let staging = stage.state.join(format!("{REPORT_NAME}{STAGING_SUFFIX}"));
            DirBuilder::new().mode(0o700).create(&staging).unwrap();
            let (ended, said) = supervised(&stage, &["b,x=6", "serve"], |stage| {
                until("the second start", || stage.starts().get(1).cloned());
                std::thread::sleep(3 * PAST_THE_PERIOD);
                assert!(sealed(stage).is_none(), "no report file stands");
                assert!(staging.is_dir(), "the entry at the staging name stands");
                fs::remove_dir(&staging).unwrap();
                let first = until("a report behind the removal", || sealed(stage));
                let unsaid = first.sequence >= 3;
                assert!(unsaid, "sequence {}: one failed install", first.sequence);
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(
                said,
                "kestrike-owner: supervise: the report file was not replaced: Is a directory (os \
                 error 21)\n"
            );
            let told = [
                "start 1",
                "counts 1 reports_late=none",
                "end 1 exit=6 label=fault",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// The time an install ahead of a start takes is no part of the run the core reads for that start's child:
/// the core dates a start by the tick that asks for it, and that tick's reading of the boot clock stands
/// behind the agent's turn. Over a keyed stage with a directory at the report's staging name, the agent's
/// first seal is due at its first turn, ahead of the first start, and its install fails with one line,
/// which the shell says from that turn. Inside that line, on the shell's thread, the case reads the boot
/// clock until it reads a later microsecond, so no tick read ahead of the turn ties with the later reading.
/// The first incarnation is the first start's tick, with no earlier incarnation to pass, so it reads at or
/// above that later reading. A shell that read the tick first and gave its agent the turn behind it, on the
/// way to the launch, would start an incarnation below it.
#[test]
fn an_install_ahead_of_a_start_stands_ahead_of_the_reading_that_dates_the_start() {
    exact_child::run(
        "bind::supervise::tests::an_install_ahead_of_a_start_stands_ahead_of_the_reading_that_dates_the_start",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-start-behind-install");
            let at = stage.state.join(format!("{REPORT_NAME}{STAGING_SUFFIX}"));
            DirBuilder::new().mode(0o700).create(&at).unwrap();
            let uninstalled = "the report file was not replaced: Is a directory (os error 21)\n";
            let behind_us = Cell::new(None);
            let failed = |line: &[u8]| {
                if line.ends_with(uninstalled.as_bytes()) {
                    let read_us = boot_us();
                    let later = std::iter::repeat_with(boot_us).find(|&us| us > read_us);
                    behind_us.set(later);
                }
            };
            let staging = Staging {
                ahead: &|_| (),
                cell: &StatusCell::default(),
                exited: &exited,
                laid: &|_, _| Vec::new(),
                policy: policy(),
                ranges: &[],
                said: &failed,
            };
            let (ended, said) = ran(&stage, &["serve"], &staging, |stage| {
                until("the start", || stage.starts().first().cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, format!("kestrike-owner: supervise: {uninstalled}"));
            let behind_us = behind_us.get().expect("the failed install's line");
            let first = run_of(&stage.starts()[0]).get();
            assert!(
                first >= behind_us,
                "incarnation {first} below {behind_us}, read inside the install's line"
            );
        },
    );
}

/// A wait's error that is no interruption ends the supervision behind the agent's turn, which takes what the
/// turn's frames published. The child writes its start line and waits. Once a first report stands, the
/// case puts a directory at the report's staging name, so the next due seal is not installed, and the
/// shell says so once, from its agent's turn, which stands behind that turn's frames. Inside that line, on
/// the shell's thread, the case lets the child go on and waits for its end through a descriptor of its own,
/// which reaps it: the child's final status, the park of a setup fault's, stands in the pipe then, one
/// frame, behind the frames of the turn that said the line. Every later `poll` reads the child's descriptor
/// ended, so the turn that reads that status and publishes it is the one whose wait answers that no child
/// stands, whatever a turn's count of reads is. The record holds the status's line, which the shell writes
/// behind the cell's publish, so the frame was written and published, and the supervision ends on `ECHILD`
/// with the cell empty. A shell that returned the wait's error ahead of its agent's turn would leave the
/// final status in the cell.
#[test]
fn a_wait_s_error_ends_the_supervision_behind_the_agent_s_turn() {
    exact_child::run(
        "bind::supervise::tests::a_wait_s_error_ends_the_supervision_behind_the_agent_s_turn",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-wait-error");
            let cell = StatusCell::default();
            let fault = Exit::Fault("volume attach: Closed".to_owned());
            let laid = |incarnation: Incarnation, _: Option<Ended>| {
                vec![("final", setup_fault(&stage, incarnation).parked(&fault))]
            };
            let uninstalled = "the report file was not replaced: Is a directory (os error 21)\n";
            let reaped = AtomicBool::new(false);
            let blocked = |line: &[u8]| {
                if line.ends_with(uninstalled.as_bytes()) {
                    let began = until("the start", || stage.starts().first().cloned());
                    let process = kept_threads::descriptor::of_process(began.pid).unwrap();
                    stage.make("go");
                    let ended = descriptor::wait(&process, true).expect("the case's wait");
                    assert!(ended.is_some(), "the child's end, which the case reaps");
                    reaped.store(true, Ordering::Release);
                }
            };
            let staging = Staging {
                ahead: &|_| (),
                cell: &cell,
                exited: &exited,
                laid: &laid,
                policy: policy(),
                ranges: &[],
                said: &blocked,
            };
            let (ended, said) = ran(&stage, &["b,w=go,f=final,x=6"], &staging, |stage| {
                until("the start", || stage.starts().first().cloned());
                until("a first report", || sealed(stage));
                let at = stage.state.join(format!("{REPORT_NAME}{STAGING_SUFFIX}"));
                until("a directory at the report's staging name", || {
                    DirBuilder::new().mode(0o700).create(&at).ok()
                });
                until("the case's reap of the child", || {
                    reaped.load(Ordering::Acquire).then_some(())
                });
            });
            let Err(Failed::Wait(error)) = &ended else {
                panic!("a wait's error: {ended:?}");
            };
            assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
            assert_eq!(said, format!("kestrike-owner: supervise: {uninstalled}"));
            assert_eq!(stage.starts().len(), 1);
            assert_eq!(stage.told(), ["start 1", "status 1 phase=Parked"]);
            assert_eq!(
                cell.take(),
                None,
                "the final status the last turn published"
            );
        },
    );
}

/// A setup fault's final status of the run `incarnation` on a keyed stage's volume whose entry says one
/// recovery attempt, as an owner counts the attempts of its own incarnation.
fn attempted(stage: &Stage, incarnation: Incarnation) -> Status {
    let mut status = setup_fault(stage, incarnation);
    let entry = status.entry.as_mut().expect("a status with an entry");
    entry.recovery.attempts = Some(1);
    status
}

/// The final status of a restart of the run `incarnation` on a keyed stage's volume that held at a bump the
/// store refused, as that end's own builder makes it (`host::recover::held_status`), with an entry that
/// says `count` recovery attempts. The agent latches such a status, and a cell holds it in its second slot.
pub(super) fn held_restart(stage: &Stage, incarnation: Incarnation, count: u32) -> Status {
    use crate::failover::report::{RecoveryKind, RecoveryRefusal, RecoveryStatus};
    use crate::failover::restart::{Check, Refused};
    use crate::failover::retire::Target;
    use crate::storage::store::StoreError;
    let holder = Holder {
        volume: stage.volume(),
        host: Host::new(HOST).unwrap(),
        instance: instance(),
    };
    let target = Target {
        generation: ShardGeneration::new(1).unwrap(),
        owner: holder.host,
        attempts: 1,
    };
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    recovery.start(RecoveryKind::Restart, 0);
    recovery.refuse(RecoveryRefusal::from(&Refused {
        check: Check::Bump(StoreError::Unavailable),
        flip: None,
        recovery: Some(target),
    }));
    let key = (&holder, Shard::new(1).unwrap(), (1, incarnation));
    let exit = Exit::Held { recovery: target };
    let mut status = crate::host::recover::held_status(key, &exit, &recovery, 5)
        .expect("a held restart's final status");
    let entry = status.entry.as_mut().expect("a status with an entry");
    entry.recovery.attempts = Some(count);
    status
}

/// A report counts a volume's recovery attempts since its writer's boot, across the supervision's
/// children, on the path from a child's frame through the shell's turn to the report file. Two children in
/// turn each write one status, the final status of a restart that held, whose entry says one attempt, the
/// count of its own incarnation. The agent latches such a status, and each seal carries its entry until a
/// later start publishes a status, however long the shell's thread stands still, so the script reads each
/// count from the file and no clock: it waits for a report that says 1 while the first child waits, lets
/// that child end, and waits for a report that says 2 beside the second. Both are reports of one writer
/// boot. A supervisor that sealed each status as it came would say 1 twice, a count that stands still while
/// the attempts go on.
#[test]
fn a_report_counts_the_recovery_attempts_of_its_writer_s_boot_across_children() {
    exact_child::run(
        "bind::supervise::tests::a_report_counts_the_recovery_attempts_of_its_writer_s_boot_across_children",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-attempts");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, _: Option<Ended>| {
                vec![("final", held_restart(&stage, incarnation, 1))]
            };
            let read = OnceLock::new();
            let acts = ["f=final,b,w=go,x=6", "t,f=final,b,i"];
            let (ended, said) = staged(&stage, &acts, &cell, &laid, |stage| {
                let says =
                    |count: u32| move |report: &HostReport| attempts(report).0 == [Some(count)];
                let first = until("a report that says one attempt", || {
                    sealed(stage).filter(says(1))
                });
                stage.make("go");
                let second = until("a report that says two attempts", || {
                    sealed(stage).filter(says(2))
                });
                read.set((first, second)).unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let (first, second) = read.into_inner().expect("the reports the script read");
            assert_eq!(first.writer, second.writer);
            assert!(first.sequence < second.sequence);
            let told = [
                "start 1",
                "status 1 phase=Held",
                "counts 1 reports_late=none",
                "end 1 exit=6 label=fault",
                "start 2",
                "status 2 phase=Held",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// The attempt counts and the count of refused entries of `report`.
fn attempts(report: &HostReport) -> (Vec<Option<u32>>, Option<u64>) {
    let counts = report.entries.iter().map(|entry| entry.recovery.attempts);
    (counts.collect(), report.host.entries_refused)
}

/// A recovery attempt is counted only from an entry the agent accepts as its status's own. A sealer is
/// given four final statuses of the supervised volume, each of a later run than the one before, one a
/// turn, at turns a report period apart ([`sealed_turn`]): the first one's entry says seven attempts and
/// names another volume, the third one's says twenty and names another shard, and the second's and the
/// fourth's say one attempt each and are their status's own. The reports behind the first and the third
/// hold no entry and count one refused entry, so the refused status reached the agent as it came; the
/// report behind the second says 1 and the one behind the fourth says 2. A supervisor that took a count
/// ahead of the agent's judgment of its entry would say 8 and 29.
#[test]
fn a_status_whose_entry_the_agent_refuses_adds_no_attempt_to_the_boot_s_count() {
    let stage = Stage::keyed("supervise-attempts-refused");
    let mut over = sealer_over(&stage);
    let entered = |incarnation: u64, count: u32, edit: &dyn Fn(&mut VolumeEntry)| {
        let mut status = attempted(&stage, Incarnation::new(incarnation).unwrap());
        let entry = status.entry.as_mut().expect("a status with an entry");
        entry.recovery.attempts = Some(count);
        edit(entry);
        status
    };
    let alien = |entry: &mut VolumeEntry| entry.volume = VolumeId::new("vol-0b").unwrap();
    let apart = |entry: &mut VolumeEntry| entry.shard = Shard::new(2).unwrap();
    let own = |_: &mut VolumeEntry| ();
    let refused = (Vec::new(), Some(1));
    let counted = |count: u32| (vec![Some(count)], Some(0));
    let turns = [
        (entered(1, 7, &alien), refused.clone()),
        (entered(2, 1, &own), counted(1)),
        (entered(3, 20, &apart), refused),
        (entered(4, 1, &own), counted(2)),
    ];
    for (nth, (status, read)) in (1..).zip(turns) {
        let sealed = sealed_turn(&mut over, &stage, nth, &[status]);
        assert_eq!(sealed, read, "turn {nth}");
    }
}

/// An incarnation's attempt count is its highest. A sealer is given a final status of one run whose entry
/// says five attempts, the same status with two, and a final status of a later run that says one, one a
/// turn, at turns a report period apart ([`sealed_turn`]). The reports say 5, 5 and 6. A supervisor that
/// kept an incarnation's last count would say 5, 2 and 3: a count that falls under one writer boot, and a
/// sum that lost three attempts.
#[test]
fn a_lower_count_of_one_incarnation_lowers_neither_its_report_nor_the_boot_s_count() {
    let stage = Stage::keyed("supervise-attempts-lower");
    let mut over = sealer_over(&stage);
    let counted = |incarnation: u64, count: u32| {
        let mut status = attempted(&stage, Incarnation::new(incarnation).unwrap());
        let entry = status.entry.as_mut().expect("a status with an entry");
        entry.recovery.attempts = Some(count);
        status
    };
    let turns = [(counted(1, 5), 5), (counted(1, 2), 5), (counted(2, 1), 6)];
    for (nth, (status, count)) in (1..).zip(turns) {
        let sealed = sealed_turn(&mut over, &stage, nth, &[status]);
        assert_eq!(sealed, (vec![Some(count)], Some(0)), "turn {nth}");
    }
}

/// A sealer over a keyed stage, with the stage's record open under the supervisor's lock, as a shell holds
/// it, into whose state directory the sealer's turns install, and an empty cell: what a case gives one
/// status at a time, at turns whose times it sets.
pub(super) fn sealer_over(stage: &Stage) -> (super::agent::Sealer, Record, StatusCell) {
    let (key, assignment) = fixture_pair();
    let sealer = super::agent::Sealer::new(&key, &assignment, &Source::INITIAL);
    (
        sealer.expect("an agent over the stage's key and assignment"),
        record_of(stage, stage.volume()),
        StatusCell::default(),
    )
}

/// The turn `nth` of a sealer of [`sealer_over`], one report period behind the turn before it, over a cell
/// that is first given `statuses`: a seal is due in the turn that takes them, so the agent holds them
/// fresh at it, by times the case sets. Returns the report that the turn installed.
fn sealed_report(
    over: &mut (super::agent::Sealer, Record, StatusCell),
    stage: &Stage,
    nth: u64,
    statuses: &[Status],
) -> HostReport {
    told_report(over, stage, nth, statuses).1
}

/// [`sealed_report`], with what the turn returned of an emptied record ahead of its report: the volumes
/// of which the agent still holds an entry of the erased cycle, and `None` for a turn that read no
/// emptying.
fn told_report(
    (sealer, record, cell): &mut (super::agent::Sealer, Record, StatusCell),
    stage: &Stage,
    nth: u64,
    statuses: &[Status],
) -> (Option<Vec<VolumeId>>, HostReport) {
    for status in statuses {
        assert!(cell.publish(*status), "turn {nth}");
    }
    let turned = sealer.turn(&[(stage.volume(), cell)], record, nth * STATUS_US);
    assert!(turned.sealed.is_ok(), "turn {nth}: {turned:?}");
    assert_eq!(cell.take(), None, "turn {nth} took what the cell held");
    let report = sealed(stage).expect("a report behind each turn");
    assert_eq!(report.sequence, nth, "a seal was due in turn {nth}");
    (turned.emptied.map(|emptied| emptied.0), report)
}

/// What the report of [`sealed_report`]'s turn says ([`attempts`]).
fn sealed_turn(
    over: &mut (super::agent::Sealer, Record, StatusCell),
    stage: &Stage,
    nth: u64,
    statuses: &[Status],
) -> (Vec<Option<u32>>, Option<u64>) {
    attempts(&sealed_report(over, stage, nth, statuses))
}

/// The boot's attempt count is the sum, over the incarnations the agent took a status of, of the highest
/// count the agent took. A sealer is given one status a turn through a cell, at times the case sets: a turn
/// whose report the case reads stands one report period behind the last such turn, so a seal is due in it
/// while the agent holds that turn's status fresh, and a turn that reads none stands an eighth of a period
/// behind the turn before it, so no seal is due in it and the file keeps its sequence. Each count below is a
/// literal. One incarnation's count rises and falls behind a sum that is not zero, and a third counted
/// incarnation follows: the reports read 3, 4, 9, 9 and 10, where a supervisor that kept an incarnation's
/// first count would say 4 for the third and one that kept the sum as the incarnation's highest would say
/// 13 for the fifth. Then four statuses that move no count. Three the agent's receipt drops, each given
/// where no seal is due: a sample of a tenure whose `io` fell, which says 70 attempts, and a status of an
/// earlier tenure, which says 90, between samples of that tenure that say 1 and 2; and a late status of an
/// earlier incarnation than one the agent took a status with no entry of, which says 40. One the agent
/// takes and its seal leaves out: a status whose entry is its own and does not encode under its phase and
/// exit label, which says 50 and which the report counts as one refused entry. The reports read 11, 12, no
/// entry beside one refused, 13, no entry and 14. A supervisor that committed a count ahead of the agent's
/// receipt and seal would say 100 where the case reads 12.
#[test]
fn the_boot_s_attempt_count_sums_the_highest_count_the_agent_took_of_each_incarnation() {
    use crate::failover::report::{
        Recovery, RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome, StoreClass,
    };
    let stage = Stage::keyed("supervise-attempts-taken");
    let (mut sealer, mut record, cell) = sealer_over(&stage);
    let (volume, shard) = (stage.volume(), Shard::new(1).unwrap());
    let run = |incarnation: u64| Incarnation::new(incarnation).unwrap();
    let counted = |incarnation: u64, count: u32| {
        let mut status = attempted(&stage, run(incarnation));
        let entry = status.entry.as_mut().expect("a status with an entry");
        entry.recovery.attempts = Some(count);
        status
    };
    let tenure = |epoch: u32| {
        (
            ShardGeneration::new(1).unwrap(),
            ActivatedEpoch::new(epoch).unwrap(),
        )
    };
    let serving = |incarnation: u64, epoch: u32, io: u64, count: u32| {
        let mut entry = VolumeEntry {
            volume,
            shard,
            tenure: Some(tenure(epoch)),
            ..bare("vol-0", RecordedRole::Owner)
        };
        entry.recovery.attempts = Some(count);
        Status {
            tenure: Some(tenure(epoch)),
            io,
            entry: Some(entry),
            ..Status::idle(shard, volume, (1, run(incarnation)), Phase::Serving)
        }
    };
    // An entry of a held restart's recovery part under a tenure encodes with no phase on it, and under the
    // phase `Held` only in a held shape, which the exit label `stopped` is none of.
    let unsealed = {
        let recovery = Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Bump),
            next: Some(RecoveryNext::Hold),
            store: Some(StoreClass::Unknown),
            attempts: Some(50),
            age_us: None,
        };
        let entry = VolumeEntry {
            role: Some(RecordedRole::Owner),
            tenure: Some(tenure(2)),
            recovery,
            ..VolumeEntry::unobserved(volume, shard)
        };
        Status {
            tenure: entry.tenure,
            entry: Some(entry),
            ended: Some(Ended::Stopped),
            ..Status::idle(shard, volume, (1, run(5)), Phase::Held)
        }
    };
    let alone = unsealed.entry.expect("the entry").encode().map(drop);
    assert_eq!(alone, Ok(()), "the entry encodes with no phase on it");
    let stamped = carried(&unsealed).encode().map(drop);
    assert!(
        stamped.is_err(),
        "and not under its status's phase and label"
    );
    let read = |count: u32| Some((vec![Some(count)], Some(0)));
    let rows = [
        ("the first incarnation", counted(1, 3), read(3)),
        ("a second incarnation", counted(2, 1), read(4)),
        ("its count rises", counted(2, 6), read(9)),
        ("its count falls", counted(2, 2), read(9)),
        ("a third incarnation", counted(3, 1), read(10)),
        ("a tenure's first sample", serving(4, 4, 10, 1), read(11)),
        ("a sample whose io fell", serving(4, 4, 9, 70), None),
        ("an earlier tenure", serving(4, 2, 12, 90), None),
        ("the tenure's next sample", serving(4, 4, 11, 2), read(12)),
        (
            "an entry no seal carries",
            unsealed,
            Some((vec![], Some(1))),
        ),
        ("the incarnation behind it", counted(6, 1), read(13)),
        (
            "a start with no entry",
            starting(&stage, run(8), None),
            Some((vec![], Some(0))),
        ),
        ("an earlier incarnation, late", counted(7, 40), None),
        ("the newest incarnation's count", counted(8, 1), read(14)),
    ];
    let (mut now_us, mut sealed_us, mut sequence) = (0, 0, 0);
    for (name, status, reads) in rows {
        // A seal falls due one period behind the last one, and an eighth of a period further none does.
        now_us = match reads {
            Some(_) => sealed_us + STATUS_US,
            None => now_us + STATUS_US / 8,
        };
        if reads.is_some() {
            sealed_us = now_us;
        }
        assert!(cell.publish(status), "{name}");
        let turned = sealer.turn(&[(stage.volume(), &cell)], &mut record, now_us);
        assert!(turned.sealed.is_ok(), "{name}: {turned:?}");
        assert_eq!(cell.take(), None, "{name}: the turn took the status");
        let report = sealed(&stage).expect("a report behind the first turn");
        sequence += u64::from(reads.is_some());
        assert_eq!(report.sequence, sequence, "{name}");
        if let Some(reads) = reads {
            assert_eq!(attempts(&report), reads, "{name}");
        }
    }
}

/// The final status of the run `incarnation` on a keyed stage's volume whose bring-up held on a warm load that
/// ended `collided`, as that end's own builder makes it (`host::recover::held_load_status`), at a tenure of
/// the recorded generation 2, with an entry that says `count` recovery attempts. The agent latches such a
/// status and gives it no row: the row of an earlier tenure stays.
fn held_load(stage: &Stage, incarnation: Incarnation, count: u32) -> Status {
    use crate::failover::report::tests::undamaged;
    use crate::failover::report::{Metadata, RecoveryKind, RecoveryStatus, RefusedLoad};
    use crate::failover::retire::Target;
    let holder = Holder {
        volume: stage.volume(),
        host: Host::new(HOST).unwrap(),
        instance: instance(),
    };
    let target = Target {
        generation: ShardGeneration::new(2).unwrap(),
        owner: holder.host,
        attempts: 1,
    };
    let load = RefusedLoad {
        metadata: Metadata::Collided,
        refusal: None,
        cause: None,
        class: None,
        retention: Some(undamaged(0)),
        served: 0,
    };
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    recovery.start(RecoveryKind::Restart, 0);
    recovery.complete();
    let key = (&holder, Shard::new(1).unwrap(), (1, incarnation));
    let exit = Exit::Held { recovery: target };
    let mut status = crate::host::recover::held_load_status(key, (&exit, Some(load)), recovery, 5)
        .expect("a held load's final status");
    let entry = status.entry.as_mut().expect("a status with an entry");
    entry.recovery.attempts = Some(count);
    status
}

/// No report of one writer boot says a lower attempt count for an entry than a report sealed before it, a
/// retained status's entry among them. A sealer is given the statuses of three children at times the case
/// sets. The first child's tenure says one attempt in the report of turn 1; its next sample, which counts a
/// refused capture start and stands where no seal is due, is in no report yet. The second child leaves one
/// status, the final one of a hold on a collided load at a later tenure, which says one attempt of its own:
/// the agent latches it beside the first child's row, and the report of turn 2 carries its entry with 2.
/// The third child's `Starting` status, labelled `held` and with no entry, replaces that row, so the agent
/// retains the first tenure's last status for the count no report carried: the report of turn 3 carries that
/// tenure's entry with its refused capture start and, as the boot's count, 2. Behind it the latch's entry
/// stands again, with 2. A last status that says the greatest count there is then seals with it, so a sum
/// that saturates is a count an entry carries. A supervisor that wrote the sum into each status at its
/// receipt would say 1 in turn 3, below the 2 of the report before it, and one that dropped the first
/// tenure's entry would lose its refused capture start.
#[test]
fn a_retained_status_s_entry_carries_the_boot_s_attempt_count_and_none_lower_than_a_report_before_it()
 {
    use crate::failover::report::Captures;
    let stage = Stage::keyed("supervise-attempts-retained");
    let (mut sealer, mut record, cell) = sealer_over(&stage);
    let (volume, shard) = (stage.volume(), Shard::new(1).unwrap());
    let run = |incarnation: u64| Incarnation::new(incarnation).unwrap();
    let tenure = (
        ShardGeneration::new(1).unwrap(),
        ActivatedEpoch::new(2).unwrap(),
    );
    let sample = |io: u64, refused: u64| {
        let mut entry = VolumeEntry {
            volume,
            shard,
            tenure: Some(tenure),
            ..bare("vol-0", RecordedRole::Owner)
        };
        entry.recovery.attempts = Some(1);
        entry.captures = Captures {
            refused: Some(refused),
            ..entry.captures
        };
        Status {
            tenure: Some(tenure),
            io,
            entry: Some(entry),
            ..Status::idle(shard, volume, (1, run(1)), Phase::Serving)
        }
    };
    let (held, last) = (held_load(&stage, run(2), 1), sample(20, 1));
    let mut greatest = attempted(&stage, run(4));
    let entry = greatest.entry.as_mut().expect("a status with an entry");
    entry.recovery.attempts = Some(u32::MAX);
    let behind_us = STATUS_US / 8;
    let sealing = |status: &Status, count: u32| {
        let mut entry = carried(status);
        entry.recovery.attempts = Some(count);
        entry
    };
    let turns = [
        (
            "the first tenure",
            Some(sample(10, 0)),
            0,
            Some((sample(10, 0), 1)),
        ),
        ("its refused capture start", Some(last), behind_us, None),
        ("the held load", Some(held), 0, Some((held, 2))),
        (
            "the third child's start",
            Some(starting(&stage, run(3), Some(Ended::Held))),
            0,
            Some((last, 2)),
        ),
        ("a turn with no status", None, 0, Some((held, 2))),
        (
            "the greatest count",
            Some(greatest),
            0,
            Some((greatest, u32::MAX)),
        ),
    ];
    let (mut sequence, mut writer) = (0, None);
    for (name, status, behind_us, reads) in turns {
        // A turn whose report is read stands one report period behind the last such turn, so a seal is due.
        sequence += u64::from(reads.is_some());
        if let Some(status) = status {
            assert!(cell.publish(status), "{name}");
        }
        let at_us = sequence * STATUS_US + behind_us;
        let turned = sealer.turn(&[(stage.volume(), &cell)], &mut record, at_us);
        assert!(turned.sealed.is_ok(), "{name}: {turned:?}");
        let report = sealed(&stage).expect("a report behind the first turn");
        assert_eq!(report.sequence, sequence, "{name}");
        assert_eq!(
            *writer.get_or_insert(report.writer),
            report.writer,
            "{name}"
        );
        if let Some((status, count)) = reads {
            assert_eq!(report.entries, [sealing(&status, count)], "{name}");
            assert_eq!(report.host.entries_refused, Some(0), "{name}");
        }
    }
}

/// A turn that takes two statuses counts each as the agent's receipt takes it. Behind a first incarnation
/// that said 3 attempts, the cell holds a status of a second incarnation in its first slot, which says 2
/// and raises the incarnation the agent holds as newest, and behind it in its second slot that
/// incarnation's final held status, which says 5: one turn takes both. The agent takes both, and its seal
/// carries the held status's entry from its latch, so the report reads 8, the first incarnation's 3 and the
/// second's highest, 5; a third incarnation that says 1 then reads 9. A supervisor that judged the second
/// status dropped behind the first would seal its entry with the 5 it came with and would say 6 for the
/// third incarnation.
#[test]
fn a_turn_that_takes_two_statuses_counts_each_as_the_agent_s_receipt_takes_it() {
    let stage = Stage::keyed("supervise-attempts-two");
    let mut over = sealer_over(&stage);
    let run = |incarnation: u64| Incarnation::new(incarnation).unwrap();
    let counted = |incarnation: u64, count: u32| {
        let mut status = attempted(&stage, run(incarnation));
        let entry = status.entry.as_mut().expect("a status with an entry");
        entry.recovery.attempts = Some(count);
        status
    };
    let first = sealed_turn(&mut over, &stage, 1, &[counted(1, 3)]);
    assert_eq!(first, (vec![Some(3)], Some(0)));
    let cell = &over.2;
    assert!(cell.publish(counted(2, 2)));
    assert!(cell.publish(held_restart(&stage, run(2), 5)));
    assert_eq!(*cell.hold(), Some(counted(2, 2)), "the first slot's status");
    let second = sealed_turn(&mut over, &stage, 2, &[]);
    assert_eq!(second, (vec![Some(8)], Some(0)));
    let phases: Vec<_> = (sealed(&stage).unwrap().entries.iter())
        .map(|entry| entry.phase)
        .collect();
    assert_eq!(phases, [Some(Phase::Held)], "the held status's entry");
    let third = sealed_turn(&mut over, &stage, 3, &[counted(3, 1)]);
    assert_eq!(third, (vec![Some(9)], Some(0)));
}

/// A report states the statuses the shell refused for their link version, each once: the first child
/// writes two frames of another link version ahead of its `Starting` status, and the second writes one
/// such frame and no status of its own. The report sealed while the first child waits reads 2 in its host
/// part: both frames stand ahead of the status in the pipe, so a turn that takes the status finds both
/// counted. The report sealed behind the second child's frame reads 3, by a turn whose takes gave no
/// status: the first child's status leaves the cell in the turn that reads it, ahead of that child's end,
/// and the second child
/// publishes none. A later seal of the same writer boot reads 3 again, and the cell holds no count behind
/// the supervision. A turn that handed the agent no count of the cell's would seal 0 throughout, one that
/// handed a count it left in the cell would seal more with each turn, and one that took the cell's count
/// only where a take gave a status would seal 2 and never the second child's frame.
#[test]
fn a_report_counts_each_status_the_shell_refused_for_its_link_version_once() {
    exact_child::run(
        "bind::supervise::tests::a_report_counts_each_status_the_shell_refused_for_its_link_version_once",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-other-version");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                vec![("starting", starting(&stage, incarnation, ended))]
            };
            let read = OnceLock::new();
            let acts = ["f=later,f=later,f=starting,b,w=go,x=3", "t,f=later,b,i"];
            let (ended, said) = staged(&stage, &acts, &cell, &laid, |stage| {
                let counts = |count: u64| {
                    move |report: &HostReport| report.host.other_version_statuses == Some(count)
                };
                let first = until("a report of the first child's two refused statuses", || {
                    sealed(stage).filter(counts(2))
                });
                stage.make("go");
                let second = until("a report of the three refused statuses", || {
                    sealed(stage).filter(counts(3))
                });
                let behind = |report: &HostReport| report.sequence > second.sequence;
                let later = until("a seal behind that report", || sealed(stage).filter(behind));
                read.set((first, second, later)).unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let starts = stage.starts();
            let line = |began: &Began| {
                format!(
                    "kestrike-owner: supervise: a frame of incarnation {}'s status pipe is refused and \
                     dropped: Version; the child's later frames of another link version are counted and not \
                     said\n",
                    began.incarnation
                )
            };
            assert_eq!(said, [line(&starts[0]), line(&starts[1])].concat());
            let (first, second, later) = read.into_inner().expect("the reports the script read");
            assert_eq!(later.host.other_version_statuses, Some(3));
            assert_eq!(first.writer, second.writer);
            assert_eq!(second.writer, later.writer);
            assert_eq!(cell.take_other_version(), 0);
        },
    );
}

/// A held entry leaves the report behind the restart grace of the first frame a later child wrote that the
/// shell refused for its link version, on the path from the child's frame to the report file. The first
/// child writes the final status of a restart that held and exits; the second writes one frame of another
/// link version, waits for the script, writes a second one and serves on, and publishes no status. The case
/// gives the agent a restart grace of three report periods. While the first child waits, the report carries
/// its entry and counts no refused status. Behind the second child's first frame the count reads 1 and,
/// once the grace has passed, a report carries no entry of the volume; behind its second frame the count
/// reads 2, and that report and a later one carry none either. All are reports of one writer boot, in the
/// order of their sequences. A shell that counted and dropped the frames and told the agent of no later
/// child would seal the first child's entry in every report for as long as the second child runs.
#[test]
fn a_child_s_first_frame_of_another_link_version_ends_its_predecessor_s_held_entry_behind_the_grace()
 {
    exact_child::run(
        "bind::supervise::tests::a_child_s_first_frame_of_another_link_version_ends_its_predecessor_s_held_entry_behind_the_grace",
        CHILD_DEADLINE,
        || {
            super::agent::GRACE_US.set(Some(3 * STATUS_US));
            let stage = Stage::keyed("supervise-unread-successor");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, _: Option<Ended>| {
                vec![("final", held_restart(&stage, incarnation, 1))]
            };
            let read = OnceLock::new();
            let acts = ["f=final,b,w=go,x=6", "t,f=later,b,w=more,f=later,b,i"];
            let (ended, _) = staged(&stage, &acts, &cell, &laid, |stage| {
                let says = |count: u64, entries: usize| {
                    move |report: &HostReport| {
                        report.host.other_version_statuses == Some(count)
                            && report.entries.len() == entries
                    }
                };
                let held = until("a report with the first child's entry", || {
                    sealed(stage).filter(says(0, 1))
                });
                stage.make("go");
                let left = until("a report with no entry behind the first frame", || {
                    sealed(stage).filter(says(1, 0))
                });
                stage.make("more");
                let second = until("a report with no entry behind the second frame", || {
                    sealed(stage).filter(says(2, 0))
                });
                let behind = |report: &HostReport| report.sequence > second.sequence;
                let later = until("a seal behind that report", || sealed(stage).filter(behind));
                read.set([held, left, second, later]).unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let read = read.into_inner().expect("the reports the script read");
            let first = run_of(&stage.starts()[0]);
            assert_eq!(read[0].entries, [carried(&held_restart(&stage, first, 1))]);
            assert_eq!(read[3].entries, []);
            assert_eq!(read[3].host.other_version_statuses, Some(2));
            assert!(read.windows(2).all(|two| two[0].writer == two[1].writer));
            assert!(read.is_sorted_by(|one, next| one.sequence < next.sequence));
            let told = [
                "start 1",
                "status 1 phase=Held",
                "counts 1 reports_late=none",
                "end 1 exit=6 label=fault",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// A readable `Starting` status labelled `held` behind a refused frame takes the restart grace over from the
/// notice's count, on the path from the children's frames to the report file. The first child writes the
/// final status of a restart that held and exits as a hold. The second writes one frame of another link
/// version, which the shell refuses and tells its agent of, waits for the script and exits as a hold, with
/// no status of its own. The third writes its `Starting` status, which carries the label `held`, and idles.
/// The case gives the agent a restart grace of ten report periods. The script gives the second child its
/// word once it has read the fourth report behind the first that counts the refused frame, so the third
/// child's status reaches the agent behind that fourth report. The reports read:
///
/// - The report that stands eleven sequences or more behind the first that counts the frame carries the
///   first child's entry. A report is sealed a period or more behind the one before it, and the first that
///   counts the frame was sealed in the notice's turn or behind it, so this one was sealed more than the
///   grace behind the notice, where the notice's own count would have ended the entry.
/// - The first report whose stamp stands more than the grace behind the stamp of a report that the script
///   read behind the status's line in the record carries no entry, and neither does the one behind it:
///   the grace counted from the status and was started once.
///
/// Two readings of the reports' stamps hold the history to the order it wants, and the case fails on a
/// supervision that missed one, with the stamps: the third child's status stood in the record inside one
/// grace of the report read ahead of the first child's end, so the latch stood when the agent took it; and
/// the report that is read past the notice's grace was sealed inside one grace of the fourth report, so
/// inside one grace of the status. A shell that lost or mislabelled the third child's status, and an agent
/// that counted the grace from the notice whatever followed, would seal no entry in that report.
#[test]
fn a_readable_start_labelled_held_behind_a_refused_frame_takes_the_grace_over_from_the_notice_s_count()
 {
    exact_child::run(
        "bind::supervise::tests::a_readable_start_labelled_held_behind_a_refused_frame_takes_the_grace_over_from_the_notice_s_count",
        CHILD_DEADLINE,
        || {
            let periods = 10;
            let grace_us = periods * STATUS_US;
            super::agent::GRACE_US.set(Some(grace_us));
            let stage = Stage::keyed("supervise-grace-handed-over");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                vec![
                    ("final", held_restart(&stage, incarnation, 1)),
                    ("starting", starting(&stage, incarnation, ended)),
                ]
            };
            let read = OnceLock::new();
            let acts = [
                "f=final,b,w=go,x=4",
                "t,f=later,b,w=more,x=4",
                "t,f=starting,b,i",
            ];
            let (ended, _) = staged(&stage, &acts, &cell, &laid, |stage| {
                let says = |count: u64, entries: usize| {
                    move |report: &HostReport| {
                        report.host.other_version_statuses == Some(count)
                            && report.entries.len() == entries
                    }
                };
                let from = |sequence: u64| move |report: &HostReport| report.sequence >= sequence;
                let held = until("a report with the first child's entry", || {
                    sealed(stage).filter(says(0, 1))
                });
                stage.make("go");
                let noticed = until("a report that counts the refused frame", || {
                    sealed(stage).filter(says(1, 1))
                });
                let fourth = until("the fourth report behind it", || {
                    sealed(stage).filter(from(noticed.sequence + 4))
                });
                stage.make("more");
                stage.recorded("status ", " phase=Starting");
                let standing = sealed(stage).expect("a report").sequence;
                let behind = until("a report behind the status's line", || {
                    sealed(stage).filter(from(standing + 1))
                });
                let past = until("a report past the notice's grace", || {
                    sealed(stage).filter(from(noticed.sequence + periods + 1))
                });
                let ended_us = behind.sealed_at_us + grace_us;
                let left = until("a report past the status's grace", || {
                    sealed(stage).filter(|report| {
                        report.sequence > past.sequence && report.sealed_at_us > ended_us
                    })
                });
                let later = until("a seal behind that report", || {
                    sealed(stage).filter(from(left.sequence + 1))
                });
                read.set([held, noticed, fourth, behind, past, left, later])
                    .unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let [held, noticed, fourth, behind, past, left, later] =
                read.into_inner().expect("the reports the script read");
            let stamps = [&held, &noticed, &fourth, &behind, &past, &left, &later]
                .map(|report| (report.sequence, report.sealed_at_us));
            assert!(
                behind.sealed_at_us - held.sealed_at_us <= grace_us,
                "the third child's status came more than the grace behind the first child's end: {stamps:?}"
            );
            assert!(
                past.sealed_at_us - fourth.sealed_at_us <= grace_us,
                "the report past the notice's grace was sealed more than the grace behind the fourth: \
                 {stamps:?}"
            );
            let first = run_of(&stage.starts()[0]);
            let entry = carried(&held_restart(&stage, first, 1));
            assert_eq!(held.entries, [entry]);
            assert_eq!(noticed.entries, [entry]);
            assert_eq!(past.entries, [entry], "{stamps:?}");
            assert!(
                left.entries.is_empty() && later.entries.is_empty(),
                "{stamps:?}"
            );
            assert_eq!(later.host.other_version_statuses, Some(1));
            let read = [held, noticed, fourth, behind, past, left, later];
            assert!(read.windows(2).all(|two| two[0].writer == two[1].writer));
            assert!(read.is_sorted_by(|one, next| one.sequence <= next.sequence));
            let labels: Vec<String> = (stage.starts().iter())
                .map(|began| began.label.clone())
                .collect();
            assert_eq!(labels, ["none", "held", "held"]);
            let told = [
                "start 1",
                "status 1 phase=Held",
                "counts 1 reports_late=none",
                "end 1 exit=4 label=held",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=4 label=held",
                "start 3",
                "status 3 phase=Starting",
                "counts 3 reports_late=none",
                "end 3 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// The restart grace of a held entry runs from the first readable `Starting` status labelled `held` of a
/// later child and is started once, and the first refused frame of a later child starts a count of its own.
/// A sealer is given the final status of a held restart of run 1 in its first turn, and one turn a
/// report period behind it, at times the case sets, under the product's grace of 60 s. Each row gives what
/// else the sealer hears and the last turn whose report carries the entry; every later turn's report
/// carries none, and the case reads four turns behind the grace of the latest row. Heard at turn 2, the
/// first refused frame of run 2 leaves the entry in the report of turn 62, 60 s behind it, and in no later
/// one. The first refused frame of a run 3 at turn 30 starts no second count. A readable `Starting` status
/// labelled `held` of that run there starts the restart grace: the entry stands in the report of turn 90,
/// 60 s behind that status, and in no later one, and neither such a status of a run 4 nor a refused frame
/// of it, at turn 50, starts the grace again. Such a status at turn 63, past the first frame's count, finds
/// no entry to keep. A `Starting` status of run 2 labelled `held` at turn 2 starts the grace, and a refused
/// frame of run 3 behind that status starts no count. A frame refused half a period
/// ahead of turn 3, where no seal is due, is heard then and not at turn 3: 60.5 s have passed at turn 63. A
/// frame heard in the turn that takes the final status itself starts its count at that turn. With no
/// notice the entry stands in every report, where the cell counted no refused frame and where it counted
/// two, and a notice of the held run itself starts nothing. A sealer that held a notice back until a seal
/// is due would carry the entry in turn 63 of that row, an agent that started a count again at each
/// notice would carry the entry of the second row up to turn 90, an agent that ended the entry one grace
/// behind the first frame, whatever followed, would end the third row's at turn 62, an agent that started
/// the grace again at each such status would carry the fourth row's up to turn 110, and a sealer that
/// started a count at a count of the cell's would end the entry of the row with two counted frames at
/// turn 62.
#[test]
fn a_held_entry_stands_for_the_restart_grace_from_the_first_evidence_of_a_later_child() {
    let run = |incarnation: u64| Incarnation::new(incarnation).unwrap();
    let (grace, last) = (RESTART_GRACE_US / STATUS_US, 94);
    assert_eq!(grace, 60, "the turns below are counted under this grace");
    // What a row hears: at a time in half periods, a refused frame of a run, a readable start of it, or a
    // refused frame that the cell counts and of which the sealer is told nothing.
    enum Heard {
        Unread(u64, u64),
        Started(u64, u64),
        Counted(u64),
    }
    use Heard::{Counted, Started, Unread};
    let rows: [(&str, &[Heard], u64); 12] = [
        ("one later child", &[Unread(4, 2)], 62),
        ("two later children", &[Unread(4, 2), Unread(60, 3)], 62),
        ("a start behind", &[Unread(4, 2), Started(60, 3)], 90),
        (
            "two starts behind",
            &[Unread(4, 2), Started(60, 3), Started(100, 4)],
            90,
        ),
        (
            "a later child behind a start behind",
            &[Unread(4, 2), Started(60, 3), Unread(100, 4)],
            90,
        ),
        (
            "a start past the first child's grace",
            &[Unread(4, 2), Started(126, 3)],
            62,
        ),
        ("a start ahead", &[Started(4, 2), Unread(60, 3)], 62),
        ("between two seals", &[Unread(5, 2)], 62),
        ("in the final status's turn", &[Unread(2, 2)], 61),
        ("no notice", &[], last),
        ("counted, no notice", &[Counted(4), Counted(60)], last),
        ("the held run itself", &[Unread(4, 1)], last),
    ];
    for (name, heard, carries) in rows {
        let stage = Stage::keyed("supervise-held-grace");
        let (mut sealer, mut record, cell) = sealer_over(&stage);
        let held = held_restart(&stage, run(1), 1);
        assert!(cell.publish(held), "{name}");
        for half in 2..=2 * last {
            for at in heard {
                match *at {
                    Unread(at, incarnation) if at == half => {
                        cell.count_other_version();
                        sealer.unread(stage.volume(), run(incarnation));
                    }
                    Started(at, incarnation) if at == half => {
                        let status = starting(&stage, run(incarnation), Some(Ended::Held));
                        assert!(cell.publish(status), "{name}");
                    }
                    Counted(at) if at == half => cell.count_other_version(),
                    _ => {}
                }
            }
            let at_us = half * STATUS_US / 2;
            let turned = sealer.turn(&[(stage.volume(), &cell)], &mut record, at_us);
            assert!(
                turned.sealed.is_ok(),
                "{name}, half period {half}: {turned:?}"
            );
            let report = sealed(&stage).expect("a report behind the first turn");
            assert_eq!(report.sequence, half / 2, "{name}, half period {half}");
            let turn = half / 2;
            let entries: &[VolumeEntry] = match turn <= carries {
                true => &[carried(&held)],
                false => &[],
            };
            assert_eq!(report.entries, entries, "{name}, turn {turn}");
        }
        let refused = |heard: &&Heard| matches!(heard, Unread(..) | Counted(..));
        let refused = heard.iter().filter(refused).count() as u64;
        let counted = sealed(&stage).unwrap().host.other_version_statuses;
        assert_eq!(counted, Some(refused), "{name}");
    }
}

/// A reset's emptied record ends the latch of the volume and leaves a fresh status its entry: behind the
/// emptying a report carries no final held status of the store cycle the reset erased, and it carries the
/// entry of a status the agent took within three status periods, for those periods. A sealer stands over a
/// stage's record, which holds a child's `start` line, and is given one status of that child at turn 1, the
/// turns standing a status period apart: in the first row the final status of a restart that held, which the
/// agent latches, and in the others a setup fault's final status, which the agent holds as the volume's
/// fresh row. The reports of turns 1 and 2 carry that status's entry. The record is then emptied in place,
/// by the two functions a reset empties it by, and the report file still holds the seal of turn 2, which
/// was made ahead of the emptying. In the second and the third row the next child's `start` line is
/// appended behind the emptying, as a shell writes it ahead of its agent's next turn; the first row appends
/// none. Turn 3 is the turn that reads the emptying. In the first row the reports of turns 3 to 5 carry no
/// entry: the latch ended with the reading, and a final held status seals from its latch alone. In the
/// second row the reports of turns 3 and 4 carry the fresh row's entry as its status gave it, turn 4
/// standing three status periods behind the status's receipt, and the report of turn 5 carries none. In the
/// third row the next child's own setup fault's final status is given in turn 3, which takes it ahead of
/// its question to the record: the reports of turns 3 to 5 carry that status's entry, with the boot's
/// attempt count, 2, and none of the first child's. A late status of an earlier incarnation, given at turn
/// 4, is dropped in each row as it was before the reset. A later child's own held final status, given at
/// turn 6, stands in the reports of turns 6 to 8 with the boot's attempt count, 2, and 3 in the third row.
/// A supervisor whose agent dropped the volume's fresh row at the reading would carry no entry in turn 3 of
/// the second row; one whose agent kept what it held would carry the latched status's entry in turn 3 of
/// the first; one whose agent kept a fresh row past its three periods would carry its entry in turn 5; one
/// whose agent kept the first child's status beside the next child's would seal the first's entry in turn
/// 3 of the third row; one that held the record's length to a reading behind its last append would miss an
/// emptying that an append followed; one whose record told its emptying at every turn would lose the later
/// child's entry at turn 7; and one that built its agent anew would take the late status at turn 4 and say
/// 1 for the count at turn 6.
#[test]
fn a_reset_s_emptied_record_ends_the_latch_and_leaves_a_fresh_status_its_entry() {
    let run = |incarnation: u64| Incarnation::new(incarnation).unwrap();
    let command = [OsString::from("owner"), OsString::from("run")];
    type Held = fn(&Stage, Incarnation) -> Status;
    let latched: Held = |stage, run| held_restart(stage, run, 1);
    // A row names the first child's status, whether its entry stands behind the emptying, whether the next
    // child's `start` line is appended there, and whether that child's status is given in turn 3.
    let rows: [(&str, Held, bool, bool, bool); 3] = [
        ("a latched final status", latched, false, false, false),
        ("a fresh row", attempted, true, true, false),
        (
            "a fresh row and a status in turn 3",
            attempted,
            true,
            true,
            true,
        ),
    ];
    for (name, held, stays, appended, taken) in rows {
        let stage = Stage::keyed("supervise-reset-sign");
        let mut over = sealer_over(&stage);
        let written = over.1.started(run(2), 1, (7, None, None), &command);
        written.expect("the first child's start line");
        let first = held(&stage, run(2));
        for (nth, given) in [(1, &[first][..]), (2, &[])] {
            let (told, report) = told_report(&mut over, &stage, nth, given);
            assert_eq!(report.entries, [carried(&first)], "{name}, turn {nth}");
            assert_eq!(told, None, "{name}, turn {nth}: no emptying is read");
        }
        let records = reset_files(over.1.state(), &[]).expect("the record's file");
        emptied_in_place(records).expect("the emptying");
        let ahead = sealed(&stage).expect("the report of turn 2");
        assert_eq!(
            (ahead.sequence, ahead.entries),
            (2, vec![carried(&first)]),
            "{name}: the seal made ahead of the emptying"
        );
        if appended {
            let written = over.1.started(run(3), 2, (8, None, None), &command);
            written.expect("the second child's start line");
        }
        let next = attempted(&stage, run(3));
        let mut own = carried(&next);
        own.recovery.attempts = Some(2);
        let late = held_restart(&stage, run(1), 1);
        let behind: [(u64, &[Status], Vec<VolumeEntry>); 3] = match (taken, stays) {
            (true, _) => [
                (3, &[next], vec![own]),
                (4, &[late], vec![own]),
                (5, &[], vec![own]),
            ],
            (false, true) => [
                (3, &[], vec![carried(&first)]),
                (4, &[late], vec![carried(&first)]),
                (5, &[], vec![]),
            ],
            (false, false) => [(3, &[], vec![]), (4, &[late], vec![]), (5, &[], vec![])],
        };
        // What the turn that reads the emptying returns for the shell's line: the volume, where the agent
        // still holds an entry of the erased cycle behind that turn.
        let held: Vec<VolumeId> = match stays && !taken {
            true => vec![stage.volume()],
            false => Vec::new(),
        };
        for (nth, given, carries) in behind {
            let (told, report) = told_report(&mut over, &stage, nth, given);
            assert_eq!(
                report.entries, carries,
                "{name}, appended {appended}, turn {nth}"
            );
            assert_eq!(
                told,
                (nth == 3).then(|| held.clone()),
                "{name}, appended {appended}, turn {nth}: what the turn tells of the emptying"
            );
        }
        let second = held_restart(&stage, run(if taken { 4 } else { 3 }), 1);
        let mut stands = carried(&second);
        stands.recovery.attempts = Some(if taken { 3 } else { 2 });
        for (nth, given) in [(6, &[second][..]), (7, &[]), (8, &[])] {
            let (told, report) = told_report(&mut over, &stage, nth, given);
            assert_eq!(
                report.entries,
                [stands],
                "{name}, appended {appended}, turn {nth}"
            );
            assert_eq!(told, None, "{name}, turn {nth}: the emptying is told once");
        }
    }
    let volume = VolumeId::new("vol-0a").unwrap();
    let said = |held: &[VolumeId]| super::agent::Emptied(held.to_vec()).to_string();
    assert_eq!(
        said(&[]),
        "the record reads emptied, as a reset leaves it; entries of the erased cycle still held: 0"
    );
    assert_eq!(
        said(&[volume]),
        "the record reads emptied, as a reset leaves it; entries of the erased cycle still held: 1, of \
         volume vol-0a; a report carries such an entry for at most three status periods behind its \
         status, and it says nothing of the store behind the reset"
    );
}

/// The shell says once what its agent's turn returns of an emptied record, and no more for it. A
/// supervision stands over a keyed stage whose child sends no status, so its agent holds no entry. Behind
/// the child's `start` line in the record, since a record that held no byte at its cut tells nothing, and
/// behind a first report, the record's file is cut to no byte in place, as a reset leaves it,
/// and the script waits for two more reports, so the turn that read the emptying has returned. What the
/// shell said is one line: the record reads emptied, and the agent holds no entry of the erased cycle. A
/// shell that dropped what the turn returned would say nothing, and one that said it at each later turn
/// would say the line twice.
#[test]
fn the_shell_says_once_that_its_record_reads_emptied_and_what_its_agent_still_holds() {
    exact_child::run(
        "bind::supervise::tests::the_shell_says_once_that_its_record_reads_emptied_and_what_its_agent_still_holds",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-reset-said");
            let (ended, said) = supervised(&stage, &["serve"], |stage| {
                let started = |line: &String| line.starts_with("start ");
                until("the child's start line", || {
                    stage.record().into_iter().find(started)
                });
                let first = until("a first report", || sealed(stage));
                let named = stage.state.join(RECORD_NAME);
                let record = fs::OpenOptions::new().write(true).open(&named).unwrap();
                record.set_len(0).unwrap();
                drop(record);
                until("two reports behind the emptying", || {
                    sealed(stage).filter(|report| report.sequence >= first.sequence + 2)
                });
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(
                said,
                "kestrike-owner: supervise: the record reads emptied, as a reset leaves it; entries of \
                 the erased cycle still held: 0\n"
            );
        },
    );
}

/// The shell says which entry of an erased cycle its agent still holds, in the turn that reads the emptying
/// and in no later one. A supervision stands over a keyed stage whose child writes a setup fault's final
/// status and stays. Once a report carries that status's entry, the record's file is cut to no byte in
/// place, as a reset leaves it, and the script waits for two more reports, so the turn that read the
/// emptying has returned and a turn behind it has run. What the shell said is one line, with the count 1
/// and the stage's volume. A shell that dropped what the turn returned would say nothing, one that said
/// the count alone would name no volume, and one that said the line at each turn behind the emptying
/// would say it twice.
#[test]
fn the_shell_says_once_which_entry_of_an_erased_cycle_its_agent_still_holds() {
    exact_child::run(
        "bind::supervise::tests::the_shell_says_once_which_entry_of_an_erased_cycle_its_agent_still_holds",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-reset-held");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, _: Option<Ended>| {
                vec![("fault", attempted(&stage, incarnation))]
            };
            let (ended, said) = staged(&stage, &["t,f=fault,b,i"], &cell, &laid, |stage| {
                let carries = |report: &HostReport| !report.entries.is_empty();
                let ahead = until("a report that carries the entry", || {
                    sealed(stage).filter(carries)
                });
                let named = stage.state.join(RECORD_NAME);
                let record = fs::OpenOptions::new().write(true).open(&named).unwrap();
                record.set_len(0).unwrap();
                drop(record);
                until("two reports behind the emptying", || {
                    sealed(stage).filter(|report| report.sequence >= ahead.sequence + 2)
                });
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let line = format!(
                "kestrike-owner: supervise: the record reads emptied, as a reset leaves it; entries of \
                 the erased cycle still held: 1, of volume {}; a report carries such an entry for at \
                 most three status periods behind its status, and it says nothing of the store behind \
                 the reset\n",
                stage.volume().as_str()
            );
            assert_eq!(said, line);
        },
    );
}

/// Foreign bytes left at the report file's name ahead of a supervision change no line of the supervisor's
/// record and no start: over a state directory whose report file holds bytes of another writer, the shell
/// says nothing, its record and the labels of its starts are those of a supervision over a directory with
/// no report file, and behind it the file holds a seal the report's reader accepts. A shell that read the
/// file ahead of a start, to refuse it or to resume from it, would say a line or change a start.
#[test]
fn foreign_bytes_in_the_report_file_change_no_line_of_the_record_and_no_start() {
    exact_child::run(
        "bind::supervise::tests::foreign_bytes_in_the_report_file_change_no_line_of_the_record_and_no_start",
        CHILD_DEADLINE,
        || {
            let supervised_over = |foreign: Option<&[u8]>| {
                let stage = Stage::keyed("supervise-foreign");
                if let Some(bytes) = foreign {
                    fs::write(stage.state.join(REPORT_NAME), bytes).unwrap();
                }
                let (ended, said) = supervised(&stage, &["exit-1", "serve"], |stage| {
                    until("the second start", || stage.starts().get(1).cloned());
                });
                assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
                assert_eq!(said, "");
                let labels: Vec<String> = (stage.starts().iter())
                    .map(|began| began.label.clone())
                    .collect();
                let report = sealed(&stage).expect("a report file behind the supervision");
                (stage.told(), labels, report.entries)
            };
            let clean = supervised_over(None);
            let foreign =
                supervised_over(Some(b"bytes of another writer, and no seal of a report"));
            assert_eq!(foreign, clean);
            let told = [
                "start 1",
                "counts 1 reports_late=none",
                "end 1 exit=1 label=none",
                "start 2",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(
                clean,
                (
                    told.map(str::to_owned).to_vec(),
                    vec!["none".to_owned(); 2],
                    vec![]
                )
            );
        },
    );
}

/// The holder of a keyed stage's volume, as the stage's supervision names it.
fn holder(stage: &Stage) -> Holder {
    Holder {
        volume: stage.volume(),
        host: Host::new(HOST).unwrap(),
        instance: instance(),
    }
}

/// The final status of the run `incarnation` on a keyed stage's volume whose fresh first acquisition refused
/// at a bump its client did not send and reruns, as that end's own builder makes it
/// (`host::recover::fresh_rerun_status`, through the early ends' fixture).
fn fresh_refusal(stage: &Stage, incarnation: Incarnation) -> Status {
    let key = (&holder(stage), Shard::new(1).unwrap(), (1, incarnation));
    fresh_refusal_final(key)
}

/// A root of another encoding version in slot A, which a bring-up reads as unsupported.
const UNSUPPORTED: MetadataOutcome = MetadataOutcome::Unsupported {
    slot: Slot::A,
    version: 0x8003,
};

/// The final status of the run `incarnation` on a keyed stage's volume whose bring-up held short of `Live`
/// under the authority state and over the root's outcome that `risen` gives, as that end's own builder
/// makes it (`host::recover::unsupported_status`, through the early ends' fixture), and `None` where that
/// builder builds no status.
fn short_rise(
    stage: &Stage,
    incarnation: Incarnation,
    risen: (serving::State, MetadataOutcome),
) -> Option<Status> {
    let key = (&holder(stage), Shard::new(1).unwrap(), (1, incarnation));
    short_rise_final(key, risen)
}

/// The report file's successive bytes as one reader of the report accepts them (the alarm rows' cases).
#[derive(Default)]
struct Taken {
    reader: Reader,
    /// The bytes of the last read that the reader was given.
    bytes: Vec<u8>,
    /// Each report the reader accepted, in the order the file held them.
    reports: Vec<HostReport>,
}

impl Taken {
    /// Reads the report file of `stage` once. Bytes that differ from the last read's go to the one reader,
    /// under the report key of the stage's host key, and the report it accepts joins the reports; the
    /// reader refuses a report at or below the highest sequence it holds of the writer's boot, so the
    /// reports stand in rising sequence. A file that is absent or holds the last read's bytes adds nothing.
    ///
    /// # Panics
    ///
    /// Where the reader refuses the file's bytes.
    fn read(&mut self, stage: &Stage) {
        let bytes = match fs::read(stage.state.join(REPORT_NAME)) {
            Ok(bytes) => bytes,
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => return,
            Err(error) => panic!("read the report file: {error}"),
        };
        if bytes == self.bytes {
            return;
        }
        let accepted = (self.reader).accept(&bytes, |_| Some(ReportKey::derive(&HOST_KEY)));
        let report = accepted
            .unwrap_or_else(|refused| panic!("the report's reader refuses the file: {refused:?}"));
        self.bytes = bytes;
        self.reports.push(report);
    }
}

/// A seal that the next one replaced between two looks of a script reaches no reader: the report file holds
/// the latest seal alone, and a script gives its reader the bytes that a look finds. A sealer is turned three
/// times, a report period apart, and installs the reports 1, 2 and 3. The script's reader ([`Taken`]) looks
/// at the file behind the first turn and behind the third, and the reports it holds are 1 and 3. A script
/// that read each change of the file's bytes would hold 2 between them.
#[test]
fn a_seal_that_the_next_one_replaced_between_two_looks_of_the_script_reaches_no_reader() {
    let stage = Stage::keyed("supervise-unread-seal");
    let mut over = sealer_over(&stage);
    let mut taken = Taken::default();
    sealed_report(&mut over, &stage, 1, &[]);
    taken.read(&stage);
    sealed_report(&mut over, &stage, 2, &[]);
    sealed_report(&mut over, &stage, 3, &[]);
    taken.read(&stage);
    let read: Vec<u64> = (taken.reports.iter())
        .map(|report| report.sequence)
        .collect();
    assert_eq!(read, [1, 3]);
}

/// The frames an alarm row's case lays out for one start of its stage.
type Frames<'l> = &'l dyn Fn(&Stage, Incarnation, Option<Ended>) -> Vec<(&'static str, Status)>;

/// What an alarm row's case keeps of one supervision ([`sealed_run`]).
struct Sealed {
    /// The stage the supervision ran over, whose directory stands until the case drops it.
    stage: Stage,
    /// Each report the script read from the file up to its stop, as one reader of the report accepted its
    /// bytes.
    reports: Vec<HostReport>,
    /// The record as a case states it.
    told: Vec<String>,
    /// The span from ahead of the first start to behind the script's read of the boot's third report, where
    /// it read one ([`stalled`]).
    aged_us: Option<u64>,
    /// For each report of `reports`, a reading of the boot clock behind which the shell installed it: the
    /// reading ahead of the script's last look at the file that did not show it, and for a report the first
    /// look showed, the reading ahead of the supervision.
    behind_us: Vec<u64>,
    /// For each report of `reports`, a reading of the boot clock behind the look that read it, so one ahead
    /// of which the shell installed it.
    read_us: Vec<u64>,
    /// The reading of the boot clock at which the shell asked for its first start's words, ahead of that
    /// start's launch, and `None` where it asked for none.
    began_us: Option<u64>,
    /// The time the record gives the first child's end, the shell's own reading of the boot clock.
    ended_us: Option<u64>,
    /// The time the record gives the first status line behind that end, which is the successor's first in
    /// the record a case expects.
    followed_us: Option<u64>,
    /// The longest span between two successive readings of the boot clock among the one ahead of the
    /// supervision, the one ahead of each look of the script at the file, and the one behind its last look.
    idle_us: u64,
    /// The reading behind the script's last look at the file.
    stopped_us: u64,
    /// Each report the writer installed in the supervision, in the installs' order, as the writer's own hand
    /// kept its bytes (`INSTALLED` of `report`) and a reader of its own accepted them, whatever the script
    /// read of the file ([`written`]).
    installed: Vec<HostReport>,
}

/// One supervision of a keyed stage under the shell's own policy ([`POLICY`]), a first backoff of 1 s that
/// doubles to 8 s, read for an alarm row: each start's child takes the next act of `acts`, and the last act
/// again behind them, over the frames `frames` lays out for that start. The script looks at the report
/// file again and again, with a sleep of 2 ms between two looks, gives the file's bytes to one reader of
/// the report wherever a look finds them changed ([`Taken`]), so that a seal which the next one replaced
/// between two looks reaches no reader, and stops the supervision once `done` returns true for the stage
/// and the reports accepted so far; `done` is called behind each read and may act on the stage, as the
/// case that ends a child by a signal does. The supervision ends on that stop and the shell says nothing.
/// The boot clock is read ahead of the supervision, on the calling thread, which then runs the shell, and
/// by the script ahead of each look and behind the last one. Where a look adds a report, the reading ahead
/// of the look before it is kept for that report, and for a report the first look adds, the reading ahead
/// of the supervision; the longest span between two successive readings is kept as well ([`stalled`],
/// [`skipped`]). The shell runs on the calling thread, where the writer's own hand keeps the bytes of each
/// report it installs (`INSTALLED` of `report`): the list is emptied ahead of the supervision and taken
/// behind its end, each report of it read by a reader of its own ([`written`]).
fn sealed_run(
    tag: &str,
    acts: &[String],
    frames: Frames<'_>,
    mut done: impl FnMut(&Stage, &[HostReport]) -> bool + Send,
) -> Sealed {
    let stage = Stage::keyed(tag);
    let acts: Vec<&str> = acts.iter().map(String::as_str).collect();
    let laid = |incarnation: Incarnation, ended: Option<Ended>| frames(&stage, incarnation, ended);
    let (began, aged) = (OnceLock::new(), OnceLock::new());
    let staging = Staging {
        ahead: &|_| {
            began.get_or_init(boot_us);
        },
        cell: &StatusCell::default(),
        exited: &exited,
        laid: &laid,
        policy: POLICY,
        ranges: &[],
        said: &|_| (),
    };
    let read = OnceLock::new();
    INSTALLED.take();
    let mut looked_us = boot_us();
    let (ended, said) = ran(&stage, &acts, &staging, |stage| {
        let (mut taken, mut behind_us, mut idle_us) = (Taken::default(), Vec::new(), 0);
        let mut read_us = Vec::new();
        until("the reports the case waits for", || {
            let ahead_us = boot_us();
            idle_us = idle_us.max(ahead_us - looked_us);
            taken.read(stage);
            behind_us.resize(taken.reports.len(), looked_us);
            read_us.resize(taken.reports.len(), boot_us());
            looked_us = ahead_us;
            if taken.reports.iter().any(|report| report.sequence == 3) {
                aged.get_or_init(|| boot_us() - began.get().expect("a first start"));
            }
            done(stage, &taken.reports).then_some(())
        });
        let stopped_us = boot_us();
        idle_us = idle_us.max(stopped_us - looked_us);
        assert!(
            read.set((taken.reports, behind_us, read_us, idle_us, stopped_us))
                .is_ok()
        );
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    assert_eq!(said, "");
    let (reports, behind_us, read_us, idle_us, stopped_us) =
        read.into_inner().expect("the reports the script read");
    let record = stage.record();
    let at_us = |line: &String| field(line, "at_us=").parse::<u64>().expect("a line's time");
    let mut from_the_end = record.iter().skip_while(|line| !line.starts_with("end "));
    let ended_us = from_the_end.next().map(at_us);
    let followed_us = from_the_end
        .find(|line| line.starts_with("status "))
        .map(at_us);
    let told = stage.told();
    let accepted = |bytes: Vec<u8>| {
        let accepted = Reader::default().accept(&bytes, |_| Some(ReportKey::derive(&HOST_KEY)));
        accepted
            .unwrap_or_else(|refused| panic!("the reader refuses an installed report: {refused:?}"))
    };
    let installed = INSTALLED.take().into_iter().map(accepted).collect();
    Sealed {
        stage,
        reports,
        told,
        aged_us: aged.into_inner(),
        behind_us,
        read_us,
        began_us: began.into_inner(),
        ended_us,
        followed_us,
        idle_us,
        stopped_us,
        installed,
    }
}

/// The firings of the shipped catalog's row `id` over `reports`: each accepted report goes to the catalog's
/// test evaluator as its contract view, in the order the file held them, under the catalog's own row. The
/// evaluator's time for a report is the report's sequence number. The three rows of these cases count
/// reports and read no time, so a firing names the sequence of the report it fired on. A row with a window
/// in time keeps every rise in its window under such a clock: no rise leaves its sum, so a silence the
/// control reads of such a row stands, and no latch clears, so two bursts can read as one firing and no
/// case counts the firings of such a row.
fn fired(id: &str, reports: &[HostReport]) -> Vec<Fired> {
    let record = |report: &HostReport| Input::Record {
        at_us: report.sequence,
        source: "report",
        view: view(report),
    };
    let inputs: Vec<Input> = reports.iter().map(record).collect();
    evaluate(&row(&catalog(), id), &inputs, Deltas::ResetAware)
}

/// Whether `reports` are two or more of one writer boot from its first seal, whose sequence is 1, with
/// sequence numbers that rise by one from each to the next: the script read every seal from the
/// supervision's first to the last it read, and a count of reports in a row is a count of seals.
fn unbroken(reports: &[HostReport]) -> Result<(), String> {
    let follows = |pair: &[HostReport]| {
        pair[1].writer == pair[0].writer && pair[1].sequence == pair[0].sequence + 1
    };
    let first = reports.first().is_some_and(|report| report.sequence == 1);
    match first && reports.windows(2).all(follows) {
        true if reports.len() >= 2 => Ok(()),
        _ => Err("the file gave no gapless run of one boot's reports from its first".to_owned()),
    }
}

/// The judge of a row's positive sequence: the reports stand unbroken and the row `id` fired once over them.
/// Returns the sequence number of the report it fired on.
fn fired_once(id: &str, reports: &[HostReport]) -> Result<u64, String> {
    unbroken(reports)?;
    match fired(id, reports).as_slice() {
        [once] => Ok(once.at_us),
        fired => Err(format!(
            "{id} fired {} times on the sealed reports",
            fired.len()
        )),
    }
}

/// The reports as a failed case shows them: each one's sequence number with the phase and the exit label of
/// each entry it carries.
fn shown(reports: &[HostReport]) -> String {
    let labels = |entry: &VolumeEntry| (entry.phase, entry.ended);
    let one = |report: &HostReport| {
        let entries: Vec<_> = report.entries.iter().map(labels).collect();
        format!("{}: {entries:?}", report.sequence)
    };
    let each: Vec<String> = reports.iter().map(one).collect();
    each.join(", ")
}

/// The sequence numbers of the reports that carry an entry and whose every entry `own` holds for.
fn carrying(reports: &[HostReport], own: impl Fn(&VolumeEntry) -> bool) -> Vec<u64> {
    let carries =
        |report: &&HostReport| !report.entries.is_empty() && report.entries.iter().all(&own);
    let sequence = |report: &HostReport| report.sequence;
    reports.iter().filter(carries).map(sequence).collect()
}

/// The sequence numbers of no report: what [`carrying`] gives where no report carries such an entry.
const NO_REPORT: [u64; 0] = [];

/// Whether `entry` reads as `fresh-refused` reads a refusal: kind `fresh`, outcome `refused`, next `stop`.
fn refusal(entry: &VolumeEntry) -> bool {
    let read = (
        entry.recovery.kind,
        entry.recovery.outcome,
        entry.recovery.next,
    );
    let stops = (
        Some(RecoveryKind::Fresh),
        Some(RecoveryOutcome::Refused),
        Some(RecoveryNext::Stop),
    );
    read == stops
}

/// A stop for [`sealed_run`]: the record, as [`Stage::told`] states it, holds what `reached` asks for, and
/// the script has read two reports behind its first read of the report file that followed the one in which
/// it found so. A report read behind that read was sealed behind the record's line, by the agent's turn in
/// the shell's turn that wrote the line or by a later one, so behind the agent's take of what that turn
/// published.
fn two_reports_behind(
    reached: fn(&[String]) -> bool,
) -> impl FnMut(&Stage, &[HostReport]) -> bool + Send {
    let (mut found, mut from) = (false, None);
    move |stage, reports| {
        if found && from.is_none() {
            from = Some(reports.len());
        }
        found = found || reached(&stage.told());
        from.is_some_and(|at| reports.len() >= at + 2)
    }
}

/// Whether the record holds the first status of the stage's second start: the successor's, which replaces
/// its predecessor's final status in the agent's one row of the volume.
fn successor(told: &[String]) -> bool {
    told.iter().any(|line| line == "status 2 phase=Starting")
}

/// Whether the record holds the ends of three children.
fn three_ends(told: &[String]) -> bool {
    let ends = told.iter().filter(|line| line.starts_with("end "));
    ends.count() >= 3
}

/// Whether the record's first three ends are each a rerun of exit 3, as a fresh refusal's child ends.
fn three_reruns(told: &[String]) -> bool {
    let ends = told.iter().filter(|line| line.starts_with("end "));
    let reruns = ends
        .take(3)
        .filter(|line| line.ends_with(" exit=3 label=rerun"));
    reruns.count() == 3
}

/// The count of attempts in the one entry of `report`, where that entry reads as a refusal and says a
/// count, and `None` for any other report: one that carries no entry or several, one whose entry is no
/// refusal, and one whose refusal says no count. The supervisor's agent sums the volume's recovery attempts
/// over its boot (ATTEMPTS-SINCE-BOOT of `agent`) and writes that sum into the entry it seals, whichever
/// status of the volume the entry is of. So the count tells how many refusals the agent had counted at that
/// seal, 1, 2 or 3, and does not tell which start's status the report carries: the three refusals' entries
/// are equal but for this count.
fn refusal_count(report: &HostReport) -> Option<u32> {
    match &*report.entries {
        [entry] if refusal(entry) => entry.recovery.attempts,
        _ => None,
    }
}

/// Whether the script of a refusal at every start stops ahead of its two reports behind the third end: a
/// report that carries no entry stands among `reports` behind the first report that carries a refusal's
/// entry. A report behind that one whose entry is no refusal, or that carries several entries, does not
/// stop the script: it reads on, and the supervision that read such a report fails the case at once,
/// ahead of every reason to run it again ([`refusals_alone`], [`decided`]).
fn bare_behind_a_refusal(reports: &[HostReport]) -> bool {
    let refused = |report: &&HostReport| report.entries.iter().any(refusal);
    let mut behind = reports.iter().skip_while(|report| !refused(report));
    behind.any(|report| report.entries.is_empty())
}

/// The name of the file by which a script gives a waiting successor its word ([`word_at_the_entry`]).
const WORD: &str = "word";

/// A stop for [`sealed_run`] over an early end whose successor waits for the script's word ahead of its
/// first status ([`ended_early`]): the script gives the word, the file [`WORD`] of the stage's directory,
/// once it has read a report that carries an entry, and behind that the stop is `behind`'s. So the
/// successor's first status follows a report that the script holds with its predecessor's entry in it, by
/// the script's own sequence, and no case's verdict rests on which of the seal's timer and the backoff's
/// comes first. A supervision whose reports carry no entry gets no word: a successor laid out to wait for
/// it ([`AWAITS`]) then waits on, and where no entry is due the cases lay out a successor with no wait
/// ([`ended_bare`]).
fn word_at_the_entry(
    mut behind: impl FnMut(&Stage, &[HostReport]) -> bool + Send,
) -> impl FnMut(&Stage, &[HostReport]) -> bool + Send {
    let mut given = false;
    move |stage, reports| {
        if !given && reports.iter().any(|report| !report.entries.is_empty()) {
            stage.make(WORD);
            given = true;
        }
        behind(stage, reports)
    }
}

/// Whether the reports that carry an ended child's entry, `carried`, are the boot's second report alone,
/// with the third behind it: the report the script read ahead of its word ([`word_at_the_entry`]), and the
/// first report without the entry. The ordinals do not date that seal, and an entry no status replaced
/// leaves the reports too, by age, past the three periods for which the agent reads a status fresh
/// (`STALE_US` of `host::agent`). So the supervision measured the boot clock, which dates the agent's takes
/// and seals, from ahead of its first start to behind the script's read of that report: inside the bound
/// the entry was fresh at that seal, so where the third report lacks it, it was replaced or released, and
/// a supervision past the bound decided nothing and was run again ([`decided`]).
fn displaced(sealed: &Sealed, carried: &[u64]) -> bool {
    carried == [2] && (sealed.reports.iter()).any(|report| report.sequence == 3)
}

/// Why `sealed` decided nothing of what [`displaced`] reads, and `None` for a supervision that meets the
/// three readings below. Each of the three is a comparison of readings of the boot clock, which paces the
/// seals: the ordinals choose the second and the third report, and no ordinal stands in for a reading.
///
/// - The first child's final status reached the cell ahead of the time the record gives that child's end:
///   the shell takes a child's last frames ahead of the wait that returns its end and reads the end's time
///   behind that wait, ahead of its agent's turn. The reading is the `end` line's, which stands in the
///   record behind a `counts` line whose own reading is later. Where that time stands ahead of a reading
///   behind which the second report was installed, the agent held the status at the second seal.
/// - The successor's first status reached the cell ahead of the time the record gives its status line,
///   which the shell reads behind the publication and ahead of its agent's turn. Where that time stands
///   ahead of a reading behind which the third report was installed, the agent held the status at the
///   third seal.
/// - The script read the third report inside the three periods for which the agent reads a status fresh,
///   counted from ahead of the first start: the first child's final status was fresh at the third seal, so
///   an entry that the third report lacks did not leave by age.
///
/// A supervision in which one of the three fails is run again ([`decided`]): its readings do not show that
/// the agent held a status at the seal the reading names, or that the first child's entry was fresh at the
/// third seal, and the reports then do not tell an agent that keeps a replaced row from one that was given
/// the status late. A failed reading does not show that a status came late. The first is the time of the
/// child's end, and a status that reached the cell in time can stand ahead of an exit that came late; and
/// each of the first two also fails for a time that stands ahead of the seal and as near to it as two looks
/// of the script are apart. Nor do the readings say who was late, the host or the shell: a shell that is
/// late in each supervision fails the case at the third. One that seals the first child's entry a report
/// late is such a shell, and fails the second reading, since the script's word, and with it the
/// successor's status, then follows the third report. The first reading is taken where the script read the
/// second report, and the other two where it read the third. A reading the supervision could not take
/// fails nothing by itself: [`displaced`] holds for no supervision whose script read no third report, and
/// [`skipped`] reads whether the script may have missed a report. A supervision that meets all three
/// decided this premise alone and is still run again where [`skipped`] says so ([`decided`]). Once neither
/// stands against it, reports that are not what a case wants fail that case, as those of an agent that
/// keeps a row whose status was replaced.
fn stalled(sealed: &Sealed) -> Option<String> {
    let installed = |sequence: u64| {
        let at = (sealed.reports.iter()).position(|report| report.sequence == sequence)?;
        Some(sealed.behind_us[at])
    };
    let (second_us, third_us) = (installed(2), installed(3));
    let late = |at_us: Option<u64>, seal_us: Option<u64>| {
        (at_us.zip(seal_us)).is_some_and(|(at_us, seal_us)| at_us >= seal_us)
    };
    let aged = (sealed.aged_us).is_some_and(|aged_us| aged_us > crate::host::agent::STALE_US);
    let late = late(sealed.ended_us, second_us) || late(sealed.followed_us, third_us);
    (aged || late).then(|| {
        format!(
            "the first child's end at {:?} and the second report behind {second_us:?}, the successor's \
             first status at {:?} and the third report behind {third_us:?}, read {:?} us behind the first \
             start",
            sealed.ended_us, sealed.followed_us, sealed.aged_us
        )
    })
}

/// Why the writer of `sealed` fails its case, and `Ok` for a writer that left nothing out. The writer's own
/// hand kept each report it installed (`INSTALLED` of `report`, [`sealed_run`]), and no stall of the script
/// changes that list. The list is one boot's from its first report, sequence 1, with sequence numbers that
/// rise by one, and each report the script read is one of the list. [`decided`] holds every supervision to
/// this, one that it then runs again among them: a writer that left a sequence number out fails its case
/// also where the script stood still in that supervision, and a supervision is run again only for a report
/// that the list holds and the script's reports lack ([`skipped`]).
fn written(sealed: &Sealed) -> Result<(), String> {
    let numbers: Vec<u64> = (sealed.installed.iter())
        .map(|report| report.sequence)
        .collect();
    let one_boot = |pair: &[HostReport]| pair[0].writer == pair[1].writer;
    let whole = numbers.iter().copied().eq(1..=numbers.len() as u64);
    if !whole || !sealed.installed.windows(2).all(one_boot) {
        return Err(format!(
            "the writer installed {numbers:?}, which is no run of one boot from 1 that rises by one"
        ));
    }
    let foreign = |read: &&HostReport| !sealed.installed.contains(read);
    match sealed.reports.iter().find(foreign) {
        Some(read) => Err(format!(
            "the script read a report {} that is none of those the writer installed, {numbers:?}",
            read.sequence
        )),
        None => Ok(()),
    }
}

/// Why the reports of `sealed` lack a report that the report's writer installed and its script missed,
/// and `None` where the script read each report of the writer's list up to the last it read, or the
/// readings show that the script missed none. The writer's list says what was installed ([`written`]): a
/// report of it below the last that the script read, which the script's reports lack, is one that the
/// script missed. The report
/// file holds the latest seal alone, so a script that stood still across two seals reads reports that skip
/// a sequence number, or a first report that is not the boot's first, whose sequence is 1. The missed
/// report and the one behind it were then both installed between the reads of two successive looks, or
/// between the reading ahead of the supervision and the first look's read. Two seals read the clock a
/// report period apart or more, and an install stands behind its seal's reading by the work of its turn up
/// to there, so the two installs stand a period apart or more, less that work of the first. Each read
/// stands between the reading ahead of its look and the next reading, so of the two successive spans around
/// those installs one is half of that distance at the least, which is more than a third of a period while
/// the work between a seal's reading and its install stays under a third of one. With no stall two
/// readings stand a few milliseconds apart. The span kept is the supervision's longest, wherever it stood,
/// so the readings do not say where a gap came from: a supervision whose script missed a report and whose
/// longest span passes that third is run again, whether the script stood still at the gap or elsewhere. A
/// report that the script missed in a supervision whose readings all stood close was installed nearer to
/// the next one than that bound on a turn's work allows: this reading then says nothing of it, and a
/// supervision that is decided with such a gap ([`decided`])
/// fails a case that holds its reports to a run with no gap from the boot's first. A number that the
/// writer's list lacks as well is no report that the script missed: [`written`] fails the case for it.
fn skipped(sealed: &Sealed) -> Option<String> {
    let last = (sealed.reports.last()).map_or(0, |report| report.sequence);
    let missed: Vec<u64> = (sealed.installed.iter())
        .filter(|installed| installed.sequence < last && !sealed.reports.contains(installed))
        .map(|installed| installed.sequence)
        .collect();
    let idle = sealed.idle_us > STATUS_US / 3 && !missed.is_empty();
    idle.then(|| {
        let apart_us = sealed.idle_us;
        format!(
            "the script missed the reports {missed:?} that the writer installed, and two readings stood \
             {apart_us} us apart"
        )
    })
}

/// The reading of a supervision whose case holds no premise of its own: only a report that its script may
/// have missed leaves it undecided ([`decided`]).
fn no_premise(_: &Sealed) -> Option<String> {
    None
}

/// Why a report that the script of `sealed` read fails its case whatever the supervision's premise says, and
/// `Ok` where each report the script read holds no second owner and carries no entry, or one entry alone
/// that `own` holds for, and none that was read ahead of the first start carries an entry. A
/// status line that came late and a script that stood still change which reports carry a case's entry, and
/// neither gives a report another entry than the one the case's builder made, or a second one, in its
/// entries or in its list of second owners, which a seal of one owner leaves empty. A report that the
/// script had read when the shell asked for its first start's words was sealed ahead of every child, so an
/// entry in it is the status of no child. So
/// [`decided`] asks each case's judgment of this kind ahead of every reason to run a supervision again: a
/// supervision whose script read such a report fails its case there, whether or not its readings decided
/// anything, and no later supervision is made.
fn carries_alone(sealed: &Sealed, own: impl Fn(&VolumeEntry) -> bool) -> Result<(), String> {
    let wrong = |(report, read_us): (&HostReport, &u64)| {
        let ahead = (sealed.began_us).is_some_and(|began_us| *read_us < began_us);
        let what = match &*report.entries {
            _ if !report.second_owners.is_empty() => Some("a second owner"),
            [] => None,
            [_] if ahead => Some("an entry, read ahead of the first start"),
            [entry] if own(entry) => None,
            [_] => Some("an entry that is not the case's own"),
            _ => Some("several entries"),
        };
        what.map(|what| (report.sequence, what))
    };
    match (sealed.reports.iter().zip(&sealed.read_us)).find_map(wrong) {
        None => Ok(()),
        Some((sequence, what)) => Err(format!(
            "the script read the report {sequence} with {what}: {}",
            shown(&sealed.reports)
        )),
    }
}

/// The judgment of a supervision whose reports carry no entry ([`carries_alone`]).
fn no_entry(sealed: &Sealed) -> Result<(), String> {
    carries_alone(sealed, |_| false)
}

/// The judgment of a supervision of refusals at every start ([`carries_alone`]): each report the script read
/// carries no entry, or one entry alone, the refusal that the builder made for the stage's first run but for
/// its count of attempts, and that entry says a count. The agent lays the boot's count into each entry it
/// seals that says one (ATTEMPTS-SINCE-BOOT of `agent`), and the builder's refusal says one, so a sealed
/// refusal with no count is no entry of a right writer, ahead of the first counted one as behind it. Two
/// more readings are disproved whatever the premise says. The boot's count never falls, so a count below
/// the count of a report read before it fails; a count that rises past the third is a fourth start's, which
/// rests on the premise. And a report with no entry behind the first refusal fails where the last refusal
/// was fresh at its seal by the readings themselves: the latest status line whose time stands ahead of a
/// reading behind which the report was installed is of a status the agent had taken at that seal, and where
/// the reading behind the look that read the report stands at most three status periods behind that line,
/// the status was no older than that at the seal. Every other report with no entry behind the first refusal,
/// and the order of the counts, rest on the supervision's premise ([`lapsed`]) and are asked behind it, by
/// the case.
fn refusals_alone(sealed: &Sealed) -> Result<(), String> {
    let first = run_of(&sealed.stage.starts()[0]);
    let built = carried(&fresh_refusal(&sealed.stage, first));
    carries_alone(sealed, |entry| {
        let mut counted = *entry;
        counted.recovery.attempts = built.recovery.attempts;
        entry.recovery.attempts.is_some() && counted == built
    })?;
    let count = |report: &HostReport| Some((report.sequence, refusal_count(report)?));
    let counts: Vec<(u64, u32)> = sealed.reports.iter().filter_map(count).collect();
    if let Some(fell) = counts.windows(2).find(|pair| pair[1].1 < pair[0].1) {
        return Err(format!(
            "the script read the report {} with the count {} behind the count {}: {}",
            fell[1].0,
            fell[1].1,
            fell[0].1,
            shown(&sealed.reports)
        ));
    }
    let at_us = |line: &String| field(line, "at_us=").parse::<u64>().expect("a line's time");
    let record = sealed.stage.record();
    let statuses = record.iter().filter(|line| line.starts_with("status "));
    let lines: Vec<u64> = statuses.map(at_us).collect();
    let carries = |report: &HostReport| !report.entries.is_empty();
    let from = (sealed.reports.iter().position(carries)).unwrap_or(sealed.reports.len());
    for at in from..sealed.reports.len() {
        let taken = |line_us: &&u64| **line_us < sealed.behind_us[at];
        let Some(line_us) = lines.iter().filter(taken).max() else {
            continue;
        };
        let read_us = sealed.read_us[at];
        let fresh = read_us.saturating_sub(*line_us) <= crate::host::agent::STALE_US;
        if fresh && !carries(&sealed.reports[at]) {
            return Err(format!(
                "the script read the report {} with no entry while the last refusal was fresh, its status \
                 line at {line_us} us and the report read by {read_us} us: {}",
                sealed.reports[at].sequence,
                shown(&sealed.reports)
            ));
        }
    }
    Ok(())
}

/// The judgment of a supervision over a setup fault's end ([`carries_alone`]): the one entry a report
/// carries is the one the fault's builder made for the stage's first run.
fn faults_alone(sealed: &Sealed) -> Result<(), String> {
    let first = run_of(&sealed.stage.starts()[0]);
    let built = carried(&setup_fault(&sealed.stage, first));
    carries_alone(sealed, |entry| *entry == built)
}

/// The supervision that `run` makes under the tag it is given, run again while it decided nothing, three
/// times at the most, as [`handed_over_early`] runs its history again. A supervision decided nothing
/// where its script may have missed a report ([`skipped`]), which every case reads, since each holds its
/// reports to a run with no gap, or where `undecided` reads that the supervision missed the case's own
/// premise: [`stalled`] for a supervision that reads an ended child's entry leave the reports, [`lapsed`]
/// for one of refusals at every start, [`no_premise`] for every other. Each supervision is first held to
/// what its writer installed ([`written`]) and to what its reports may carry, which `own` judges
/// ([`carries_alone`]), one that decided nothing among them: no supervision is run again for a sequence
/// number that its writer left out, and none whose script read a report with an entry that is not the
/// case's own. Both are asked ahead of [`skipped`] and of `undecided`.
///
/// # Panics
///
/// Where a supervision's writer left a sequence number out or installed no report that its script read, at
/// that supervision and with the writer's list. Where the script of a supervision read a report that `own`
/// fails, at that supervision and with the reports read. Where the third supervision decided nothing
/// either, with the readings of all three. The readings do not
/// say whether the host or the shell was late, and the panic names neither.
fn decided(
    tag: &str,
    own: impl Fn(&Sealed) -> Result<(), String>,
    undecided: fn(&Sealed) -> Option<String>,
    mut run: impl FnMut(&str) -> Sealed,
) -> Sealed {
    let mut readings = Vec::new();
    for supervision in 1..=3 {
        let sealed = run(&format!("{tag}-{supervision}"));
        if let Err(wrong) = written(&sealed).and_then(|()| own(&sealed)) {
            panic!("supervision {supervision}: {wrong}");
        }
        match skipped(&sealed).or_else(|| undecided(&sealed)) {
            None => return sealed,
            Some(stall) => readings.push(stall),
        }
    }
    panic!("three supervisions decided nothing: {readings:#?}");
}

/// Why a supervision of refusals at every start decided nothing of a run of reports that each carry a
/// refusal's entry, and `None` for one that meets the bound below. The record gives each child's status
/// line the time the shell reads right behind giving that status to the cell. The agent takes a status in
/// a turn behind that reading and reads it fresh while that take is at most `STALE_US` old (`fresh_at` of
/// `host::agent`). So where the lines of two successive children stand no more than that bound apart,
/// each seal between the agent's take of the earlier refusal and the later status's line reads the
/// earlier refusal fresh, and where the reading behind the script's last look stands no further behind the
/// last of the lines, so does each seal the script read behind the take of that last refusal. Where two of
/// the first three lines stand further apart, a refusal could age out ahead of its successor's status: the
/// later line came too late, which does not show that its child was launched late, since a line stands
/// behind the child's write of its status and the shell's read of it as well. Where the last look stands
/// further behind the last of them, the script read on to where the last refusal could age out, which
/// shows no line that came late. Three refusals' runs that each end inside the restart grace leave the
/// fourth start a backoff of 4 s behind the third end (`Core::end` of `host::supervise`), which stands
/// behind the third line, so behind such runs a supervision that meets the bound read no report of a fourth
/// child, and no count of a fourth refusal stands in for the count of the third. The readings do not hold
/// the runs to that grace: a first run past it would leave the fourth start a backoff of 2 s behind the
/// third end, which can fall inside the bound. The stub's children exit at once. The case's script stops
/// two reports behind the third end, which holds it inside the bound where nothing stalled, or sooner, at a
/// report behind the first refusal that carries no entry.
fn lapsed(sealed: &Sealed) -> Option<String> {
    let at_us = |line: &String| field(line, "at_us=").parse::<u64>().expect("a line's time");
    let record = sealed.stage.record();
    let statuses = record.iter().filter(|line| line.starts_with("status "));
    let at: Vec<u64> = (statuses.take(3).map(at_us))
        .chain([sealed.stopped_us])
        .collect();
    let apart = |pair: &[u64]| pair[1].saturating_sub(pair[0]) > crate::host::agent::STALE_US;
    (at.windows(2).any(apart)).then(|| {
        format!("the first three children's status lines and the script's last look at {at:?}")
    })
}

/// The acts of an early end and of the start behind it: a child that writes its `Starting` status and the
/// final status the case laid out and exits with `code`, and a successor that waits for the script's word
/// ([`WORD`]), writes its `Starting` status and idles until it is stopped.
fn ended_early(code: u8) -> [String; 2] {
    [format!("f=starting,f=final,b,x={code}"), AWAITS.to_owned()]
}

/// The act of a successor that waits for the script's word, the file [`WORD`], ahead of its first status.
const AWAITS: &str = "t,w=word,f=starting,b,i";

/// The acts of an end that hands over no final status and of the start behind it: a child that writes its
/// `Starting` status alone and exits with `code`, and a successor that writes its `Starting` status and
/// idles until it is stopped, with no word to wait for, since no report carries an entry. An end for which
/// its builder builds no final status ends so, and so does the plant that withholds a final status.
fn ended_bare(code: u8) -> [String; 2] {
    [
        format!("f=starting,b,x={code}"),
        "t,f=starting,b,i".to_owned(),
    ]
}

/// The record of an early end under the exit `end` and of the successor the case stopped, each end behind
/// the line of its child's counts, which reads `none` where the child's last status holds no count.
fn told_of(end: &str) -> Vec<String> {
    let told = [
        "start 1",
        "status 1 phase=Starting",
        "counts 1 reports_late=none",
        end,
        "start 2",
        "status 2 phase=Starting",
        "counts 2 reports_late=none",
        "end 2 exit=0 label=stopped",
    ];
    told.map(str::to_owned).to_vec()
}

/// `owner-ended-fault` fires once on the reports a supervised host sealed from a setup fault's end: a stub
/// child writes its `Starting` status and then the final status the setup fault's own builder made for its
/// run, and exits as a fault; the next child waits for the script's word, writes its `Starting` status and
/// idles. The script gives one reader of the report each change of the report file that its looks find,
/// gives its word at the first report that carries an entry, and reads on until two reports stand behind
/// the successor's first status. Those reports are one boot's from its first seal with no gap in their
/// sequence, the entry they carry is the builder's under the label `fault`, and it stands in the boot's
/// second report alone ([`displaced`]): the successor's status replaced it in the agent's one row of the
/// volume while it was fresh. The catalog's test evaluator, given each report's contract view under the
/// catalog's own row, fires once, on that second report. The seal is a test build's, under the crate-test
/// gate; outside the tests a lab build alone seals, and no build of a deployment does.
///
/// Under the plant that withholds the end's final status the child writes its `Starting` status alone and
/// exits as a fault all the same: the record reads the same lines, the reports carry no entry, and the
/// judge of the positive sequence fails on them, since the row fired no time. So the entry is the status
/// the child wrote: a shell that made one from the end's label alone would seal it under the plant as
/// well, and the row would fire there.
#[test]
fn a_setup_fault_s_end_fires_owner_ended_fault_once_on_the_reports_its_supervised_host_sealed() {
    exact_child::run(
        "bind::supervise::tests::a_setup_fault_s_end_fires_owner_ended_fault_once_on_the_reports_its_supervised_host_sealed",
        CHILD_DEADLINE,
        || {
            let faulted = |stage: &Stage, incarnation: Incarnation, ended: Option<Ended>| {
                vec![
                    ("starting", starting(stage, incarnation, ended)),
                    ("final", setup_fault(stage, incarnation)),
                ]
            };
            let sealed = decided("supervise-row-fault", faults_alone, stalled, |tag| {
                let stop = word_at_the_entry(two_reports_behind(successor));
                sealed_run(tag, &ended_early(6), &faulted, stop)
            });
            let reports = &sealed.reports;
            let first = run_of(&sealed.stage.starts()[0]);
            let entry = carried(&setup_fault(&sealed.stage, first));
            assert_eq!(entry.ended, Some(Ended::Fault));
            let carried = carrying(reports, |own| *own == entry);
            assert_eq!(carrying(reports, |_| true), carried, "{}", shown(reports));
            assert!(displaced(&sealed, &carried), "{}", shown(reports));
            assert_eq!(
                fired_once("owner-ended-fault", reports),
                Ok(2),
                "{}",
                shown(reports)
            );
            assert_eq!(sealed.told, told_of("end 1 exit=6 label=fault"));

            let withheld = "supervise-row-fault-withheld";
            let planted = decided(withheld, no_entry, no_premise, |tag| {
                sealed_run(tag, &ended_bare(6), &faulted, two_reports_behind(successor))
            });
            assert_eq!(carrying(&planted.reports, |_| true), NO_REPORT);
            assert_eq!(
                fired_once("owner-ended-fault", &planted.reports),
                Err("owner-ended-fault fired 0 times on the sealed reports".to_owned())
            );
            assert_eq!(planted.told, told_of("end 1 exit=6 label=fault"));
        },
    );
}

/// The twin of a setup fault's end: a child that a signal ends hands over no final status, and its end reads
/// no label in the record. The shell shows the next start a fault's end all the same, which the case holds
/// as the label that the second start's frames were laid out with, so the successor's `Starting` status
/// carries the label `fault`. A stub child writes its `Starting` status and waits for the script's word
/// ([`ENDS`]), which the script gives once the record holds that status; behind the word the child ends
/// itself with `SIGKILL`, so the script opens no process by a number, and a first child that ended by
/// itself ahead of the word fails the case on the record's lines with nobody signalled. The next child
/// writes its `Starting`
/// status and idles: this successor stays in `Starting` and publishes no entry. So the reports the script
/// read, from the supervision's first to two behind the successor's first status, one boot's with no gap in
/// their sequence, carry no entry, `owner-ended-fault` fires on none, and under the positive case's judge
/// they fail it: the row fired no time. A successor that serves publishes its entry under `fault`, and the
/// row then fires: step 5 of RB-activation names a death by a signal among the ends whose label it reads.
#[test]
fn a_child_a_signal_ends_leaves_no_entry_in_the_sealed_reports_and_owner_ended_fault_stays_silent()
{
    exact_child::run(
        "bind::supervise::tests::a_child_a_signal_ends_leaves_no_entry_in_the_sealed_reports_and_owner_ended_fault_stays_silent",
        CHILD_DEADLINE,
        || {
            let labels = Mutex::new(Vec::new());
            let started = |stage: &Stage, incarnation: Incarnation, ended: Option<Ended>| {
                labels.lock().unwrap().push(ended);
                vec![("starting", starting(stage, incarnation, ended))]
            };
            let acts = ["f=starting,b,w=ends,s", "t,f=starting,b,i"].map(str::to_owned);
            let sealed = decided("supervise-row-fault-twin", no_entry, no_premise, |tag| {
                labels.lock().unwrap().clear();
                let (mut behind, mut signalled) = (two_reports_behind(successor), false);
                let killed = move |stage: &Stage, reports: &[HostReport]| {
                    // The record numbers a status 1 only once its start stands first among the stage's
                    // starts.
                    let running =
                        (stage.told().iter()).any(|told| told == "status 1 phase=Starting");
                    if !signalled && running {
                        stage.make(ENDS);
                        signalled = true;
                    }
                    behind(stage, reports)
                };
                sealed_run(tag, &acts, &started, killed)
            });
            let reports = &sealed.reports;
            assert_eq!(unbroken(reports), Ok(()), "{}", shown(reports));
            assert_eq!(carrying(reports, |_| true), NO_REPORT, "{}", shown(reports));
            assert_eq!(fired("owner-ended-fault", reports), []);
            assert_eq!(
                fired_once("owner-ended-fault", reports),
                Err("owner-ended-fault fired 0 times on the sealed reports".to_owned())
            );
            assert_eq!(sealed.told, told_of("end 1 signal=9 label=none"));
            assert_eq!(*labels.lock().unwrap(), [None, Some(Ended::Fault)]);
        },
    );
}

/// The frames of a start whose fresh acquisition refuses: the `Starting` status and the final status the
/// refusal's own builder made for the run.
fn refusal_frames(
    stage: &Stage,
    incarnation: Incarnation,
    ended: Option<Ended>,
) -> Vec<(&'static str, Status)> {
    vec![
        ("starting", starting(stage, incarnation, ended)),
        ("final", fresh_refusal(stage, incarnation)),
    ]
}

/// The act of a child whose fresh acquisition refuses within one period of its relay: it writes the final
/// status the case laid out and no status ahead of it, and exits as a rerun. An incarnation's relay writes
/// so where the final status replaced the `Starting` status in the link's cell ahead of the relay's take.
const REFUSES_AT_ONCE: &str = "f=final,b,x=3";

/// `fresh-refused` fires once on the reports a supervised host sealed from a fresh acquisition that refuses
/// at every start: each stub child writes the final status the refusal's own builder made for its run
/// ([`REFUSES_AT_ONCE`]) and exits as a rerun, and the shell starts the next one behind its backoff, 1 s and
/// then 2 s where each run ends inside the restart grace. So the agent's one row of the volume holds a
/// refusal's entry from the first end on: the first child's until the second's replaces it, and the
/// second's until the third's does, each while it is fresh.
/// The script looks at the report file again and again and gives one reader of the report each change of
/// its bytes that a look finds, on past the row's firing, until it has read two reports behind the third
/// end in the record ([`two_reports_behind`]), whatever those reports carry, so no count the case asserts
/// ends the supervision. It stops sooner at a report behind the first refusal that carries no entry
/// ([`bare_behind_a_refusal`]), and the judgments fail on such a run. A report that the script read and
/// that carries several entries, an entry that is not the builder's refusal but for its count, or a
/// refusal that says no count fails the case in the supervision that read it, ahead of each reason to run
/// that supervision again ([`refusals_alone`]). The reports are one boot's from
/// its first seal with no gap in their sequence, and from the first
/// that carries an entry on each carries one refusal's entry, the builder's but for its count of attempts.
/// That count, which the supervisor's agent sums over its boot and writes into whichever entry of the volume
/// it seals, is read ([`refusal_count`]): over the reports it reads 1, 2 and 3 in that order, so the agent
/// counted three refusals, and the record's first three ends are reruns of exit 3. The three refusals'
/// entries are equal but for that count, so no assertion tells which start's status a report carries. The
/// catalog's test evaluator, given each report's contract view under the catalog's own row, fires once over
/// every report read: on the third report that carries a refusal, whichever of the three counts the timers
/// give that report. More than three reports carry a refusal, so a report stands behind that firing, and
/// both reports that the script read behind the third end carry the count 3. A right shell and agent give
/// that behind three runs that each end inside the restart grace, for four reasons. The shell writes a
/// child's `end` line behind the turn of its agent that took that child's status from the cell (AGENT-TURN
/// of `shell`), and that turn counts the refusal ahead of its own seal and of every later one
/// (`Sealer::turn`). The script first read both reports behind the look that followed the one which found
/// the third end in the record, so both were sealed behind that take. [`lapsed`] holds the script's last
/// look to three status periods behind the third status line, which stands ahead of that take, so the agent
/// read the third refusal fresh at both seals. And behind such runs the fourth start is not due until a
/// backoff of 4 s behind the third end, which is past that bound, so no later status had replaced the third
/// refusal. The stub's children exit at once, which makes such runs likely, and no reading holds the runs to
/// that grace: behind a first run past it the fourth start can be due inside the bound, and a report that
/// carries a fourth refusal's count fails the assertion on the order of the counts, which stands ahead of
/// the one on those two reports. The refusal is a bump that the client did not send: a store request the
/// class refused ends no cycle, so an owner's process behind it exits as the rerun the stub exits with. The
/// seal is a test build's, under the crate-test gate; outside the tests a lab build alone seals, and no
/// build of a deployment does.
///
/// Under the plant that withholds each end's final status the children write their `Starting` status alone
/// and exit the same way: the record's first three ends are the same reruns, the reports the script read,
/// to two behind the third end, carry no entry, and the judge of the positive sequence fails on them, since
/// the row fired no time.
#[test]
fn a_fresh_refusal_at_every_start_fires_fresh_refused_once_on_the_reports_its_supervised_host_sealed()
 {
    exact_child::run(
        "bind::supervise::tests::a_fresh_refusal_at_every_start_fires_fresh_refused_once_on_the_reports_its_supervised_host_sealed",
        CHILD_DEADLINE,
        || {
            // The stop: two reports behind the third end in the record, whatever those reports carry; or
            // a report behind the first refusal that carries none, on which the judgments below fail. A
            // report read with another entry than one counted refusal fails in `decided`, in each
            // supervision.
            let acts = [REFUSES_AT_ONCE.to_owned()];
            let sealed = decided("supervise-row-fresh", refusals_alone, lapsed, |tag| {
                let mut behind = two_reports_behind(three_ends);
                let stop = move |stage: &Stage, reports: &[HostReport]| {
                    behind(stage, reports) || bare_behind_a_refusal(reports)
                };
                sealed_run(tag, &acts, &refusal_frames, stop)
            });
            let reports = &sealed.reports;
            let first = run_of(&sealed.stage.starts()[0]);
            let built = carried(&fresh_refusal(&sealed.stage, first));
            assert!(refusal(&built), "{built:?}");
            let from = reports.iter().position(|report| !report.entries.is_empty());
            let run = &reports[from.expect("a report that carries an entry")..];
            let mut counts = Vec::new();
            for report in run {
                let sequence = report.sequence;
                assert_eq!(report.entries.len(), 1, "{sequence}: {}", shown(reports));
                let mut entry = report.entries[0];
                counts.push(entry.recovery.attempts);
                entry.recovery.attempts = built.recovery.attempts;
                assert_eq!(entry, built, "report {sequence}");
            }
            counts.dedup();
            assert_eq!(counts, [Some(1), Some(2), Some(3)], "{}", shown(reports));
            assert!(run.len() > 3, "{}", shown(reports));
            // Every report of the run carries an entry, so the script's stop was no report without one: it
            // stopped at the second report it read behind the third end, and the run ends in those two.
            let behind: Vec<_> = run[run.len() - 2..].iter().map(refusal_count).collect();
            assert_eq!(behind, [Some(3); 2], "{}", shown(reports));
            assert_eq!(
                fired_once("fresh-refused", reports),
                Ok(run[2].sequence),
                "{}",
                shown(reports)
            );
            assert!(three_reruns(&sealed.told), "{:?}", sealed.told);

            let acts = ["f=starting,b,x=3".to_owned()];
            let withheld = "supervise-row-fresh-withheld";
            let planted = decided(withheld, no_entry, no_premise, |tag| {
                sealed_run(tag, &acts, &refusal_frames, two_reports_behind(three_ends))
            });
            assert_eq!(carrying(&planted.reports, |_| true), NO_REPORT);
            assert_eq!(
                fired_once("fresh-refused", &planted.reports),
                Err("fresh-refused fired 0 times on the sealed reports".to_owned())
            );
            assert!(three_reruns(&planted.told), "{:?}", planted.told);
        },
    );
}

/// The clean twin of a fresh refusal at every start: the same refusal cured by the next start. The first
/// stub child writes the refusal's final status ([`REFUSES_AT_ONCE`]) and exits as a rerun; the next one
/// waits for the script's word, writes its `Starting` status and idles. The script gives its word at the
/// first report that carries an entry. The reports it read, from the supervision's first to two behind the
/// successor's first status, are one boot's with no gap in their sequence, and the refusal's entry stands
/// in the boot's second report alone ([`displaced`]): the successor's status replaced it while it was
/// fresh. `fresh-refused` fires on none: the row reads a refusal on three reports in a row, and one report
/// carried this one. A refusal that no later status replaces stands in each seal for which the agent reads
/// it fresh, three seals a period apart and four where the agent took it on a seal's own turn, so the row
/// can fire on one refusal that stays unreplaced; this case holds the refusal that the next start cured.
#[test]
fn a_fresh_refusal_the_next_start_cured_stands_in_fewer_than_three_sealed_reports_and_fresh_refused_stays_silent()
 {
    exact_child::run(
        "bind::supervise::tests::a_fresh_refusal_the_next_start_cured_stands_in_fewer_than_three_sealed_reports_and_fresh_refused_stays_silent",
        CHILD_DEADLINE,
        || {
            let acts = [REFUSES_AT_ONCE, AWAITS].map(str::to_owned);
            let refusals = |sealed: &Sealed| carries_alone(sealed, refusal);
            let sealed = decided("supervise-row-fresh-twin", refusals, stalled, |tag| {
                let stop = word_at_the_entry(two_reports_behind(successor));
                sealed_run(tag, &acts, &refusal_frames, stop)
            });
            let reports = &sealed.reports;
            assert_eq!(unbroken(reports), Ok(()), "{}", shown(reports));
            let carried = carrying(reports, refusal);
            assert_eq!(carrying(reports, |_| true), carried, "{}", shown(reports));
            assert!(displaced(&sealed, &carried), "{}", shown(reports));
            assert_eq!(fired("fresh-refused", reports), []);
            assert_eq!(sealed.told, told_of("end 1 exit=3 label=rerun"));
        },
    );
}

/// The script of a refusal at every start reads on behind a report that carries an entry, whatever the
/// entry, and stops at a report with none behind the first refusal. A sealer is given nothing in its first
/// turn, a fresh refusal's final status of run 1 in its second and a setup fault's final status of run 2 in
/// its third, a report period apart, and then nothing, until a report carries no entry: the fault's status
/// has aged out. The reports read: none, the refusal with its count, the fault's entry, which is no
/// refusal, in each report while it is fresh, and none. The stop holds for no run of these reports that
/// ends ahead of the last one, the two reports in a row among them of which the first carries the refusal
/// and the second the fault's entry, and holds for the run that ends in the last. A stop at each report
/// from which no count of a refusal is read would end the script at the fault's entry.
#[test]
fn the_script_of_a_refusal_at_every_start_reads_on_behind_a_report_whose_entry_is_no_refusal() {
    let run = |incarnation: u64| Incarnation::new(incarnation).unwrap();
    let stage = Stage::keyed("supervise-row-fresh-stop");
    let mut over = sealer_over(&stage);
    let fault = attempted(&stage, run(2));
    let mut reports = vec![
        sealed_report(&mut over, &stage, 1, &[]),
        sealed_report(&mut over, &stage, 2, &[fresh_refusal(&stage, run(1))]),
        sealed_report(&mut over, &stage, 3, &[fault]),
    ];
    assert_eq!(reports[0].entries, []);
    assert_eq!(refusal_count(&reports[1]), Some(1), "{}", shown(&reports));
    let mut sealed_fault = carried(&fault);
    sealed_fault.recovery.attempts = Some(2);
    assert_eq!(reports[2].entries, [sealed_fault], "{}", shown(&reports));
    assert!(!refusal(&sealed_fault), "{sealed_fault:?}");
    assert!(
        !bare_behind_a_refusal(&reports[1..]),
        "a refusal and then an entry that is none: {}",
        shown(&reports)
    );
    while !reports.last().unwrap().entries.is_empty() {
        let nth = reports.len() as u64 + 1;
        assert!(nth <= 8, "the fault's status ages out: {}", shown(&reports));
        reports.push(sealed_report(&mut over, &stage, nth, &[]));
    }
    for ahead in 1..reports.len() {
        assert!(
            !bare_behind_a_refusal(&reports[..ahead]),
            "the first {ahead} of {}",
            shown(&reports)
        );
    }
    assert!(bare_behind_a_refusal(&reports), "{}", shown(&reports));
}

/// A supervision is held to what its writer installed, whether or not it is run again, and a gap in the
/// sequence of its reports runs it again only where its script alone missed the report. Each row gives
/// [`decided`] up to three supervisions made
/// by hand from five reports of one sealer: the sequence numbers the script read, those the writer
/// installed, whether two readings of the script stood further apart than a third of a status period, and
/// whether the case's own premise failed, which here is [`stalled`]'s over a third report read too late.
/// A writer that left 3 out beside a script that stood still fails the case at that supervision, and no
/// second one is made. A script that alone missed 3 while it stood still is run again, and the whole
/// second supervision is the one returned. A script that missed 3 beside close readings is returned as it
/// is, for its case to fail on the gap. A writer that left 3 out beside close readings fails the case at
/// once. Three supervisions whose scripts each missed a report are the most: the case fails behind the
/// third. The premise is a reason of its own beside the gap: a whole supervision whose premise failed is
/// run again, and so is one whose script missed 3 beside close readings and whose premise failed, since a
/// supervision that missed its premise decided nothing, of the gap as of the rest; a writer that left 3 out
/// fails the case at that supervision also where the premise failed. A judgment that read the script's
/// reports alone would throw the first row's supervision away and
/// return the whole one behind it, and one that ran no supervision again but for a missed report would
/// return the two whose premise failed.
#[test]
fn a_supervision_is_held_to_what_its_writer_installed_and_run_again_only_for_what_its_script_missed()
 {
    let stage = Stage::keyed("supervise-decided-writer");
    let mut over = sealer_over(&stage);
    let sealed: Vec<HostReport> = (1..=5)
        .map(|nth| sealed_report(&mut over, &stage, nth, &[]))
        .collect();
    let laid = RefCell::new(Vec::new());
    let supervision = |tag: &str, (read, installed, still, aged): Made<'_>| {
        let of = |sequence: &u64| sealed[usize::try_from(*sequence).unwrap() - 1].clone();
        let reports: Vec<HostReport> = read.iter().map(of).collect();
        let stage = Stage::keyed(tag);
        laid.borrow_mut().push(stage.dir.clone());
        Sealed {
            stage,
            behind_us: vec![0; reports.len()],
            read_us: vec![0; reports.len()],
            began_us: None,
            reports,
            told: Vec::new(),
            aged_us: aged.then_some(crate::host::agent::STALE_US + 1),
            ended_us: None,
            followed_us: None,
            idle_us: if still { STATUS_US } else { 0 },
            stopped_us: 0,
            installed: installed.iter().map(of).collect(),
        }
    };
    // A supervision made by hand: the sequence numbers the script read, those the writer installed, whether
    // the script stood still, and whether the premise failed.
    type Made<'m> = (&'m [u64], &'m [u64], bool, bool);
    let whole: Made<'_> = (&[1, 2, 3, 4, 5], &[1, 2, 3, 4, 5], false, false);
    let missed: Made<'_> = (&[1, 2, 4, 5], &[1, 2, 3, 4, 5], true, false);
    // Each row: the supervisions it has to give, how many of them are made, and the sequence numbers of
    // the supervision returned or a part of the failure's words.
    type Row<'r> = (&'r str, &'r [Made<'r>], usize, Result<&'r [u64], &'r str>);
    let rows: [Row<'_>; 8] = [
        (
            "the writer left 3 out and the script stood still",
            &[(&[1, 2, 4, 5], &[1, 2, 4, 5], true, false), whole],
            1,
            Err("the writer installed [1, 2, 4, 5]"),
        ),
        (
            "the script alone missed 3 while it stood still",
            &[missed, whole],
            2,
            Ok(&[1, 2, 3, 4, 5]),
        ),
        (
            "the script missed 3 beside close readings",
            &[(&[1, 2, 4, 5], &[1, 2, 3, 4, 5], false, false), whole],
            1,
            Ok(&[1, 2, 4, 5]),
        ),
        (
            "the writer left 3 out beside close readings",
            &[(&[1, 2, 4, 5], &[1, 2, 4, 5], false, false), whole],
            1,
            Err("the writer installed [1, 2, 4, 5]"),
        ),
        (
            "three scripts that each missed 3",
            &[missed, missed, missed, whole],
            3,
            Err("three supervisions decided nothing"),
        ),
        (
            "a whole supervision whose premise failed",
            &[(&[1, 2, 3, 4, 5], &[1, 2, 3, 4, 5], false, true), whole],
            2,
            Ok(&[1, 2, 3, 4, 5]),
        ),
        (
            "the script missed 3 beside close readings and the premise failed",
            &[(&[1, 2, 4, 5], &[1, 2, 3, 4, 5], false, true), whole],
            2,
            Ok(&[1, 2, 3, 4, 5]),
        ),
        (
            "the writer left 3 out and the premise failed",
            &[(&[1, 2, 4, 5], &[1, 2, 4, 5], false, true), whole],
            1,
            Err("the writer installed [1, 2, 4, 5]"),
        ),
    ];
    for (name, gives, makes, wants) in rows {
        let mut made = 0;
        let ruled = ruling(|| {
            decided(
                "supervise-decided",
                |_| Ok(()),
                stalled,
                |tag| {
                    made += 1;
                    supervision(tag, gives[made - 1])
                },
            )
        });
        match (&ruled, wants) {
            (Ok(read), Ok(wanted)) => assert_eq!(read, wanted, "{name}"),
            (Err(words), Err(part)) => assert!(words.contains(part), "{name}: {words}"),
            _ => panic!("{name}: {ruled:?}"),
        }
        assert_eq!(made, makes, "{name}: {ruled:?}");
        swept(laid.take());
    }
}

/// What `decide` ruled of supervisions made by hand: the sequence numbers of the reports that the script of
/// the supervision it returned read, or the words of its failure.
fn ruling(decide: impl FnOnce() -> Sealed) -> Result<Vec<u64>, String> {
    let read = |sealed: Sealed| -> Vec<u64> {
        (sealed.reports.iter())
            .map(|report| report.sequence)
            .collect()
    };
    caught(decide).map(read)
}

/// What `made` returned, or the words of its panic.
fn caught<T>(made: impl FnOnce() -> T) -> Result<T, String> {
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(made));
    let words = |panic: Box<dyn std::any::Any + Send>| {
        let words = panic.downcast_ref::<String>();
        words.cloned().unwrap_or_default()
    };
    made.map_err(words)
}

/// Removes the directories of stages made by hand that still stand: a stage that was dropped under a
/// failure's unwinding left its directory.
fn swept(laid: Vec<PathBuf>) {
    for dir in laid {
        if dir.exists() {
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}

/// A report that a supervision's script read and that is disproved whatever the supervision's premise says
/// fails the case at that supervision, ahead of every reason to run the supervision again. Each row gives
/// [`decided`], under the judgment and the premise of the positive case of refusals at every start
/// ([`refusals_alone`], [`lapsed`]), one supervision made by hand and a whole one behind it. A sealer is
/// given nothing in its first turn and a fresh refusal of the runs 7, 8 and 9 in its next three, a report
/// period apart, so its five reports carry no entry and then the refusal with the counts 1, 2, 3 and 3. By
/// the readings made for it, the script read each report a twentieth of a period behind its turn, the shell
/// asked for its first start's words between the first and the second turn, and each refusal's status line
/// stands a tenth of a period ahead of the turn that took it. A row changes one report, or leaves the five
/// as they are, and gives its supervision a reason to be run again, or none: a third status line more than
/// three status periods behind the second, a last look more than that behind the third line, or a fourth
/// report that the script missed while it stood still.
///
/// These fail at once with the report's sequence number, whatever the reason, and the whole supervision
/// behind is not made: a setup fault's entry with a count, the refusal with no count, the refusal twice,
/// which a hand alone makes since the report's reader turns down two primary entries of one volume, the
/// refusal under another shard, a second owner beside the refusal, an entry in the first report, which was
/// read ahead of the first start, a count of 1 behind the count of 2, and a fifth report with no entry,
/// read a period behind the third refusal's line, while that refusal was fresh. These rest on the premise
/// and are run again beside a reason: the five reports as they are, a fifth report that says a fourth
/// count, and a fifth report with no entry that was read more than three status periods behind the third
/// refusal's line, where that refusal could have aged out. With no reason the five reports are returned. A
/// judgment that asked the reasons first would throw each disproved supervision away and return the whole
/// one behind it.
#[test]
fn a_wrong_report_that_a_supervision_read_fails_its_case_ahead_of_every_reason_to_run_it_again() {
    use crate::failover::report::SecondOwner;
    let run = |incarnation: u64| Incarnation::new(incarnation).unwrap();
    let stage = Stage::keyed("supervise-decided-shape");
    let mut over = sealer_over(&stage);
    let refused = [7, 8, 9].map(|incarnation| fresh_refusal(&stage, run(incarnation)));
    let sealed = [
        sealed_report(&mut over, &stage, 1, &[]),
        sealed_report(&mut over, &stage, 2, &refused[..1]),
        sealed_report(&mut over, &stage, 3, &refused[1..2]),
        sealed_report(&mut over, &stage, 4, &refused[2..]),
        sealed_report(&mut over, &stage, 5, &[]),
    ];
    let counts: Vec<_> = sealed.iter().map(refusal_count).collect();
    assert_eq!(counts, [None, Some(1), Some(2), Some(3), Some(3)]);
    let refusal = sealed[2].entries[0];
    let mut fault = carried(&attempted(&stage, run(8)));
    fault.recovery.attempts = Some(2);
    let (mut uncounted, mut elsewhere) = (refusal, refusal);
    uncounted.recovery.attempts = None;
    elsewhere.shard = Shard::new(2).unwrap();
    let (mut fell, mut fourth) = (refusal, refusal);
    fell.recovery.attempts = Some(1);
    fourth.recovery.attempts = Some(4);
    let second = SecondOwner {
        entry: 0,
        ranges: 2,
        index: 1,
        reading: refusal,
    };
    #[derive(Clone, Copy, PartialEq)]
    enum Reason {
        None,
        LateLine,
        LateLook,
        Missed,
    }
    // What a row changes of the five reports: the entries of one, the second owners of one, or the fifth
    // report's entries with the reading behind the look that read it.
    #[derive(Clone, Copy)]
    enum Change<'c> {
        None,
        Entries(usize, &'c [VolumeEntry]),
        Second(usize),
        Bare(u64),
    }
    let stale_us = crate::host::agent::STALE_US;
    let turn_us = |nth: usize| nth as u64 * STATUS_US;
    // The third refusal's status line, a tenth of a period ahead of the fourth turn, which took it.
    let third_us = turn_us(4) - STATUS_US / 10;
    let laid = RefCell::new(Vec::new());
    let supervision = |tag: &str, change: Change<'_>, reason: Reason| {
        let mut installed = sealed.to_vec();
        let mut read_us: Vec<u64> = (1..=5).map(|nth| turn_us(nth) + STATUS_US / 20).collect();
        match change {
            Change::None => {}
            Change::Entries(nth, entries) => installed[nth - 1].entries = entries.to_vec(),
            Change::Second(nth) => installed[nth - 1].second_owners = vec![second],
            Change::Bare(read) => {
                installed[4].entries = Vec::new();
                read_us[4] = read;
            }
        }
        let mut reports = installed.clone();
        if reason == Reason::Missed {
            reports.remove(3);
            read_us.remove(3);
        }
        let late_us = match reason {
            Reason::LateLine => turn_us(3) + stale_us + STATUS_US / 5,
            _ => third_us,
        };
        let looked_us = read_us.last().copied().unwrap_or_default();
        let stopped_us = match reason {
            Reason::LateLook => late_us + stale_us + STATUS_US / 2,
            _ => looked_us.max(late_us) + STATUS_US / 20,
        };
        let stage = Stage::keyed(tag);
        laid.borrow_mut().push(stage.dir.clone());
        fs::write(stage.dir.join("starts"), "7 none 1\n").unwrap();
        let lines: Vec<String> = [turn_us(2), turn_us(3), late_us + STATUS_US / 10]
            .iter()
            .map(|at_us| format!("status at_us={}\n", at_us - STATUS_US / 10))
            .collect();
        fs::write(stage.state.join(RECORD_NAME), lines.concat()).unwrap();
        Sealed {
            stage,
            behind_us: read_us.iter().map(|read| read - STATUS_US / 10).collect(),
            read_us,
            began_us: Some(turn_us(1) + STATUS_US / 2),
            reports,
            told: Vec::new(),
            aged_us: None,
            ended_us: None,
            followed_us: None,
            idle_us: if reason == Reason::Missed {
                STATUS_US
            } else {
                0
            },
            stopped_us,
            installed,
        }
    };
    use Reason::{LateLine, LateLook, Missed};
    // Each row: what it changes, the reason, how many supervisions are made, and the sequence number in
    // the failure's words, where the row fails.
    type Row<'r> = (&'r str, Change<'r>, Reason, usize, Option<u64>);
    let aged_us = third_us + stale_us + STATUS_US / 5;
    let rows: [Row<'_>; 19] = [
        (
            "a fault's entry and a late third line",
            Change::Entries(3, &[fault]),
            LateLine,
            1,
            Some(3),
        ),
        (
            "a fault's entry and a late last look",
            Change::Entries(3, &[fault]),
            LateLook,
            1,
            Some(3),
        ),
        (
            "a fault's entry and a missed report behind it",
            Change::Entries(3, &[fault]),
            Missed,
            1,
            Some(3),
        ),
        (
            "a refusal with no count and a late third line",
            Change::Entries(3, &[uncounted]),
            LateLine,
            1,
            Some(3),
        ),
        (
            "two entries and a late third line",
            Change::Entries(3, &[refusal, refusal]),
            LateLine,
            1,
            Some(3),
        ),
        (
            "another shard's refusal and a missed report",
            Change::Entries(3, &[elsewhere]),
            Missed,
            1,
            Some(3),
        ),
        (
            "a fault's entry ahead of the first refusal",
            Change::Entries(2, &[fault]),
            LateLine,
            1,
            Some(2),
        ),
        (
            "a first refusal with no count",
            Change::Entries(2, &[uncounted]),
            LateLook,
            1,
            Some(2),
        ),
        (
            "a fault's entry and no reason",
            Change::Entries(3, &[fault]),
            Reason::None,
            1,
            Some(3),
        ),
        (
            "a second owner and a late third line",
            Change::Second(3),
            LateLine,
            1,
            Some(3),
        ),
        (
            "an entry read ahead of the first start and a late last look",
            Change::Entries(1, &[fell]),
            LateLook,
            1,
            Some(1),
        ),
        (
            "a count that falls and a late third line",
            Change::Entries(4, &[fell]),
            LateLine,
            1,
            Some(4),
        ),
        (
            "no entry while the last refusal was fresh and a late last look",
            Change::Bare(turn_us(5) + STATUS_US / 20),
            LateLook,
            1,
            Some(5),
        ),
        (
            "no entry while the last refusal was fresh and no reason",
            Change::Bare(turn_us(5) + STATUS_US / 20),
            Reason::None,
            1,
            Some(5),
        ),
        (
            "no entry behind a refusal that could have aged out",
            Change::Bare(aged_us),
            Reason::None,
            2,
            None,
        ),
        (
            "a fourth count and a late third line",
            Change::Entries(5, &[fourth]),
            LateLine,
            2,
            None,
        ),
        (
            "the reports as they are and a late third line",
            Change::None,
            LateLine,
            2,
            None,
        ),
        (
            "the reports as they are and a missed report",
            Change::None,
            Missed,
            2,
            None,
        ),
        (
            "the reports as they are and no reason",
            Change::None,
            Reason::None,
            1,
            None,
        ),
    ];
    for (name, change, reason, makes, fails) in rows {
        let mut made = 0;
        let ruled = ruling(|| {
            decided("supervise-decided-shape", refusals_alone, lapsed, |tag| {
                made += 1;
                match made {
                    1 => supervision(tag, change, reason),
                    _ => supervision(tag, Change::None, Reason::None),
                }
            })
        });
        match (&ruled, fails) {
            (Err(words), Some(sequence)) => {
                let part = format!("supervision 1: the script read the report {sequence} with ");
                assert!(words.starts_with(&part), "{name}: {words}");
            }
            (Ok(read), None) => assert_eq!(read, &[1, 2, 3, 4, 5], "{name}"),
            _ => panic!("{name}: {ruled:?}"),
        }
        assert_eq!(made, makes, "{name}: {ruled:?}");
        swept(laid.take());
    }
}

/// Whether `entry` reads the metadata label `unsupported` under the phase `phase`.
fn unsupported(entry: &VolumeEntry, phase: Phase) -> bool {
    (entry.metadata, entry.phase) == (Some(Metadata::Unsupported), Some(phase))
}

/// One supervision over a short rise that ended held under the authority state and over the root's outcome
/// that `risen` gives: the first stub child takes the first of `acts`, over its `Starting` status and, where
/// the end's own builder builds one, the final status that builder made for its run, and exits as a hold;
/// the next child writes its `Starting` status, which carries the label `held`, and idles. Where the acts
/// make that child wait for the script's word ([`ended_early`]), the script gives it at the first report
/// that carries an entry ([`word_at_the_entry`]), and the supervision's own premise is the one [`stalled`]
/// reads; with no such wait it holds none. Either is run again while it decided nothing ([`decided`]).
/// The script stops once it has read two reports behind its first look after the
/// one that found the successor's first status in the record ([`two_reports_behind`]). Returns the
/// supervision with the entry of the builder's final status, where it builds one.
fn short_rise_run(
    tag: &str,
    risen: (serving::State, MetadataOutcome),
    acts: &[String],
) -> (Sealed, Option<VolumeEntry>) {
    let held = |stage: &Stage, incarnation: Incarnation, ended: Option<Ended>| {
        let first = ("starting", starting(stage, incarnation, ended));
        let last = short_rise(stage, incarnation, risen).map(|status| ("final", status));
        std::iter::once(first).chain(last).collect()
    };
    let run = |tag: &str| {
        let stop = word_at_the_entry(two_reports_behind(successor));
        sealed_run(tag, acts, &held, stop)
    };
    let reading: fn(&Sealed) -> Option<String> = match acts[1] == AWAITS {
        true => stalled,
        false => no_premise,
    };
    let own = |sealed: &Sealed| {
        let first = run_of(&sealed.stage.starts()[0]);
        let built = short_rise(&sealed.stage, first, risen);
        let built = built.as_ref().map(carried);
        carries_alone(sealed, |entry| Some(*entry) == built)
    };
    let sealed = decided(tag, own, reading, run);
    let first = run_of(&sealed.stage.starts()[0]);
    let entry = short_rise(&sealed.stage, first, risen)
        .as_ref()
        .map(carried);
    (sealed, entry)
}

/// `metadata-unsupported` fires once on the reports a supervised host sealed from a short rise over an
/// unsupported root, in each of the row's two phases: under an authority that stands the end's own builder
/// makes a final status of phase `Recovering`, and under one that withdrew, of phase `Withdrawn`. A stub
/// child writes its `Starting` status and that final status and exits as a hold, and the next child waits
/// for the script's word, writes its `Starting` status and idles. The reports the script read, from the
/// supervision's first to two behind the successor's first status, are one boot's with no gap in their
/// sequence, the entry they carry is the builder's, and it stands in the boot's second report alone
/// ([`displaced`]). The catalog's test evaluator, given each report's contract view under the catalog's own
/// row, fires once, on that second report. No later report carries the entry: the agent drops the copy it
/// keeps of such a final status apart from its volume's row once a sealed report carried the entry
/// (LATEST-INSTALLED of `agent` states each end of that keep), and the successor's status holds the row
/// from its receipt, which the script's word puts behind that report. The seal is a test
/// build's, under the crate-test gate; outside the tests a lab build alone seals, and no build of a
/// deployment does. The plant of this case is its clean twin's supervision, whose child is this one's with
/// the final status withheld.
#[test]
fn a_short_rise_over_an_unsupported_root_fires_metadata_unsupported_once_in_each_of_its_two_phases()
{
    exact_child::run(
        "bind::supervise::tests::a_short_rise_over_an_unsupported_root_fires_metadata_unsupported_once_in_each_of_its_two_phases",
        CHILD_DEADLINE,
        || {
            let phases = [
                ("recovering", serving::State::Recovering, Phase::Recovering),
                ("withdrawn", serving::State::Withdrawn, Phase::Withdrawn),
            ];
            for (name, state, phase) in phases {
                let tag = format!("supervise-row-unsupported-{name}");
                let (sealed, entry) = short_rise_run(&tag, (state, UNSUPPORTED), &ended_early(4));
                let reports = &sealed.reports;
                let entry = entry.expect("the builder's final status");
                assert!(unsupported(&entry, phase), "{entry:?}");
                let carried = carrying(reports, |own| *own == entry);
                assert_eq!(
                    carrying(reports, |_| true),
                    carried,
                    "{name}: {}",
                    shown(reports)
                );
                assert!(displaced(&sealed, &carried), "{name}: {}", shown(reports));
                assert_eq!(
                    fired_once("metadata-unsupported", reports),
                    Ok(2),
                    "{name}: {}",
                    shown(reports)
                );
                assert_eq!(sealed.told, told_of_a_hold(Some(phase)), "{name}");
            }
        },
    );
}

/// The record of a short rise that ended held and of the successor the case stopped: the first child's
/// `Starting` status, its final status of `phase` where it handed one over, and its end as a hold.
fn told_of_a_hold(phase: Option<Phase>) -> Vec<String> {
    let mut told = told_of("end 1 exit=4 label=held");
    if let Some(phase) = phase {
        told.insert(2, format!("status 1 phase={phase:?}"));
    }
    told
}

/// The clean twin of a short rise over an unsupported root, and the plant of its positive case: the same
/// rise over open metadata, for which the end's own builder builds no final status. A stub child writes its
/// `Starting` status and exits as a hold, which is the positive case's child with its final status
/// withheld, and the next child writes its `Starting` status and idles. The reports the script read, from
/// the supervision's first to two behind the successor's first status, are one boot's with no gap in their
/// sequence, none carries an entry, and `metadata-unsupported` fires on none. The same reports under the
/// positive case's judge fail it: the row fired no time.
#[test]
fn a_short_rise_over_open_metadata_leaves_no_entry_in_the_sealed_reports_and_metadata_unsupported_stays_silent()
 {
    exact_child::run(
        "bind::supervise::tests::a_short_rise_over_open_metadata_leaves_no_entry_in_the_sealed_reports_and_metadata_unsupported_stays_silent",
        CHILD_DEADLINE,
        || {
            let risen = (serving::State::Recovering, MetadataOutcome::Open);
            let (sealed, entry) =
                short_rise_run("supervise-row-unsupported-twin", risen, &ended_bare(4));
            let reports = &sealed.reports;
            assert_eq!(
                entry, None,
                "the builder builds no status over open metadata"
            );
            assert_eq!(unbroken(reports), Ok(()), "{}", shown(reports));
            assert_eq!(carrying(reports, |_| true), NO_REPORT, "{}", shown(reports));
            assert_eq!(fired("metadata-unsupported", reports), []);
            assert_eq!(
                fired_once("metadata-unsupported", reports),
                Err("metadata-unsupported fired 0 times on the sealed reports".to_owned())
            );
            assert_eq!(sealed.told, told_of_a_hold(None));
        },
    );
}

/// The control of phase `closing`: the short rise over an unsupported root where the authority reads
/// closed, for which the end's own builder makes a final status of phase `Closing`. A stub child writes its
/// `Starting` status and that final status and exits as a hold, and the next child waits for the script's
/// word, writes its `Starting` status and idles. The reports the script read, from the supervision's first
/// to two behind the successor's first status, are one boot's with no gap in their sequence, and the
/// builder's entry, which reads `unsupported` in phase `closing`, stands in the boot's second report alone
/// ([`displaced`]). No report row of the shipped
/// catalog fires on them: `metadata-unsupported` reads the phases `recovering` and `withdrawn` alone, and no
/// other row reads this entry.
#[test]
fn control_an_unsupported_root_under_a_closed_authority_seals_a_closing_entry_and_no_report_row_fires()
 {
    exact_child::run(
        "bind::supervise::tests::control_an_unsupported_root_under_a_closed_authority_seals_a_closing_entry_and_no_report_row_fires",
        CHILD_DEADLINE,
        || {
            let risen = (serving::State::Closed, UNSUPPORTED);
            let (sealed, entry) =
                short_rise_run("supervise-row-unsupported-closing", risen, &ended_early(4));
            let reports = &sealed.reports;
            let entry = entry.expect("the builder's final status");
            assert!(unsupported(&entry, Phase::Closing), "{entry:?}");
            assert_eq!(unbroken(reports), Ok(()), "{}", shown(reports));
            let carried = carrying(reports, |own| *own == entry);
            assert_eq!(carrying(reports, |_| true), carried, "{}", shown(reports));
            assert!(displaced(&sealed, &carried), "{}", shown(reports));
            let catalog = catalog();
            let rows = catalog["rows"].as_array().expect("the catalog's rows");
            let of_reports = rows.iter().filter(|row| row["source"] == "report");
            let ids: Vec<&str> = of_reports.filter_map(|row| row["id"].as_str()).collect();
            assert!(ids.contains(&"metadata-unsupported"), "{ids:?}");
            let firing: Vec<&str> = (ids.into_iter())
                .filter(|id| !fired(id, reports).is_empty())
                .collect();
            assert_eq!(firing, [""; 0], "{}", shown(reports));
            assert_eq!(sealed.told, told_of_a_hold(Some(Phase::Closing)));
        },
    );
}

/// The words of the shell's sources that would signal a process otherwise than through its descriptor, or
/// with `SIGKILL`, or wait for one by its process ID: a call of `kill`, `tgkill` or `killpg`, the tool
/// runner's signal by process ID, the descriptor module's wait by process ID, the selector of such a wait,
/// the C library's `waitpid` and `waitid`, which the shell reaches through the descriptor module alone, and
/// the standard library's `try_wait` on the child it spawned, a wait by process ID as well.
fn signals_by_id(source: &str) -> Vec<&str> {
    let by_id = [
        "kill",
        "tgkill",
        "killpg",
        "kill_by_pid",
        "SIGKILL",
        "P_PID",
        "wait_by_pid",
        "waitpid",
        "waitid",
        "try_wait",
    ];
    let mut found = tokens(source);
    found.retain(|token| by_id.contains(token));
    found
}

/// The shell's sources outside its cases, each by its file's name.
const SOURCES: [(&str, &str); 10] = [
    ("agent.rs", include_str!("agent.rs")),
    ("child.rs", include_str!("child.rs")),
    ("frames.rs", include_str!("frames.rs")),
    ("keyed.rs", include_str!("keyed.rs")),
    ("mod.rs", include_str!("mod.rs")),
    ("reader.rs", include_str!("reader.rs")),
    ("record.rs", include_str!("record.rs")),
    ("report.rs", include_str!("report.rs")),
    ("shell.rs", include_str!("shell.rs")),
    ("volumes.rs", include_str!("volumes.rs")),
];

#[test]
fn the_shell_s_sources_signal_by_no_process_id_and_name_no_sigkill() {
    for (name, source) in SOURCES {
        let exported: &[&str] = if name == "mod.rs" { &["kill"] } else { &[] };
        assert_eq!(signals_by_id(source), exported, "{name}");
    }
    let named: Vec<&str> = (SOURCES.iter())
        .flat_map(|(_, source)| tokens(source))
        .filter(|token| token.starts_with("SIG") && !token.starts_with("SIG_"))
        .collect();
    assert_eq!(
        named, ["SIGTERM"; 4],
        "the hook's set, its reset and its request, and the forward"
    );
    let planted = "fn stop(child: &Child, pid: i32) { let _ = descriptor::wait_by_pid(child, true); \
                   unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0); libc::kill(pid, libc::SIGKILL) }; }";
    assert_eq!(
        signals_by_id(planted),
        ["wait_by_pid", "waitpid", "kill", "SIGKILL"]
    );
    assert_eq!(
        signals_by_id(include_str!("exercise.rs")),
        ["kill", "SIGKILL"],
        "the exercise's function by its own name, and its one signal"
    );
}

/// The findings of the gate's one use over `binder`, the text of the binder's module file, and `shell`, the
/// shell's sources outside its cases. The module file declares the agent's function once, and inside that
/// function alone it calls the gate's lab constructor, the fixture's constructor, the qualification's
/// constructor and the agent's constructor once each, and names the gate and the qualification nowhere
/// else: no field, static, signature or second function holds either. A use stands inside that function
/// where it is the innermost function that holds the use. No source of the shell names the
/// gate or the qualification, or calls the agent's constructor. That no source of the shell spells the
/// cfg a lab build sets is the closed-gates rule's own clause, which lists the sources that may.
fn gate_uses(binder: &str, shell: &[(&str, &str)]) -> Vec<String> {
    let words = tokens(binder);
    let stands = |sequence: &[&str]| -> Vec<usize> {
        let starts = (0..words.len()).filter(|at| words[*at..].starts_with(sequence));
        starts.collect()
    };
    let declared = stands(&["fn", "supervised_agent"]);
    let [opens] = declared[..] else {
        return vec![format!(
            "the binder's module file declares the agent's function {} times",
            declared.len()
        )];
    };
    let functions = functions(binder, &words);
    let agent =
        |at: &&usize| enclosing(&functions, **at).is_some_and(|function| function.start == opens);
    let once: [&[&str]; 4] = [
        &["HostGate", "::", "lab"],
        &["HostGate", "::", "qualified"],
        &["LabQualification", "::", "new"],
        &["Agent", "::", "new"],
    ];
    let named: [(&[&str], usize); 2] = [(&["HostGate"], 2), (&["LabQualification"], 1)];
    let rule = (once.into_iter().map(|call| (call, 1))).chain(named);
    let mut found = Vec::new();
    for (sequence, uses) in rule {
        let at = stands(sequence);
        let inside = at.iter().filter(agent).count();
        if (at.len(), inside) != (uses, uses) {
            found.push(format!(
                "the binder's module file holds `{}` {} times, {inside} of them in the agent's function, \
                 where the rule is {uses} and each of them there",
                sequence.concat(),
                at.len()
            ));
        }
    }
    for (name, source) in shell {
        let words = tokens(source);
        for word in ["HostGate", "LabQualification"] {
            if words.contains(&word) {
                found.push(format!("{name} names {word}"));
            }
        }
        if (0..words.len()).any(|at| words[at..].starts_with(&["Agent", "::", "new"])) {
            found.push(format!("{name} calls the agent's constructor"));
        }
    }
    found
}

/// The gate of the supervisor's agent has one use: the binder's module file makes it in the one function
/// that calls the agent's constructor and names it nowhere else, and no source of the shell names a gate or
/// a qualification. Outside the tests of the workspace the agent's constructor has that one
/// caller, and the gate's lab constructor two: it and the lab word `run`. A second function of the module
/// file that makes a lab gate, a call of the agent's constructor moved into an item behind the function,
/// and a source of the shell that makes the fixture's gate, are each told.
#[test]
fn the_gate_of_the_supervisor_s_agent_is_made_once_in_the_function_that_calls_the_agent_s_constructor()
 {
    let binder = include_str!("../mod.rs");
    assert_eq!(gate_uses(binder, &SOURCES), Vec::<String>::new());
    let rows = |rows: &[(&str, usize)]| -> Vec<(String, usize)> {
        let owned = |(path, count): &(&str, usize)| ((*path).to_owned(), *count);
        rows.iter().map(owned).collect()
    };
    assert_eq!(
        named_outside_tests(&["Agent", "::", "new"]),
        rows(&[("crates/kestrike/src/bind/mod.rs", 1)])
    );
    assert_eq!(
        named_outside_tests(&["HostGate", "::", "lab"]),
        rows(&[
            ("crates/kestrike-aws/src/bin/kestrike-owner/run/start.rs", 1),
            ("crates/kestrike/src/bind/mod.rs", 1),
        ])
    );
    let second = format!(
        "{binder}\nfn second(verified: &AuthenticatedAssignment) {{ \
         let _gate = crate::host::HostGate::lab(&crate::host::LabQualification::new(verified)); }}\n"
    );
    let told = [
        "the binder's module file holds `HostGate::lab` 2 times, 1 of them in the agent's function, where \
         the rule is 1 and each of them there",
        "the binder's module file holds `LabQualification::new` 2 times, 1 of them in the agent's \
         function, where the rule is 1 and each of them there",
        "the binder's module file holds `HostGate` 3 times, 2 of them in the agent's function, where the \
         rule is 2 and each of them there",
        "the binder's module file holds `LabQualification` 2 times, 1 of them in the agent's function, \
         where the rule is 1 and each of them there",
    ];
    assert_eq!(gate_uses(&second, &SOURCES), told);
    let call = "crate::host::agent::Agent::new";
    let (ahead, behind) = binder
        .rsplit_once(call)
        .expect("the agent's constructor call");
    let moved = format!("{ahead}made{behind}\nstatic MADE: Made = {call};\n");
    let told = "the binder's module file holds `Agent::new` 1 times, 0 of them in the agent's function, \
                where the rule is 1 and each of them there";
    assert_eq!(gate_uses(&moved, &SOURCES), [told]);
    let shell = format!(
        "{}\nfn gated() {{ let _gate = crate::host::HostGate::qualified(); }}\n",
        SOURCES[0].1
    );
    let mut planted: [(&str, &str); 10] = SOURCES;
    planted[0].1 = &shell;
    assert_eq!(gate_uses(binder, &planted), ["agent.rs names HostGate"]);
}

/// Each count covers token-sequence matches in production Rust code; the tokenizer skips comments.
fn named_outside_tests(sequence: &[&str]) -> Vec<(String, usize)> {
    let files = crate::oracle::guard_tests::workspace();
    let counted = files.iter().filter_map(|(path, source)| {
        let tested = path.ends_with("tests.rs") || path.contains("_tests/");
        if tested || !source.contains(sequence[0]) {
            return None;
        }
        let tokens = tokens(source);
        let (inactive, _) = crate::sim::chaos_guard_tests::test_only(source, &tokens);
        let active = |at: &usize| !inactive.iter().any(|range| range.contains(at));
        let starts = (0..tokens.len()).filter(|at| tokens[*at..].starts_with(sequence));
        let count = starts.filter(active).count();
        (count > 0).then(|| (path.clone(), count))
    });
    counted.collect()
}

#[test]
fn a_planned_rerun_is_written_behind_a_serving_tenure_s_planned_withdrawal_alone() {
    let rows = |rows: &[(&str, usize)]| -> Vec<(String, usize)> {
        let owned = |(path, count): &(&str, usize)| ((*path).to_owned(), *count);
        rows.iter().map(owned).collect()
    };
    assert_eq!(
        named_outside_tests(&["Rerun", "::", "Planned"]),
        rows(&[
            ("crates/kestrike-aws/src/bin/kestrike-owner/run/exits.rs", 1),
            ("crates/kestrike/src/host/duties_roll.rs", 2),
            ("crates/kestrike/src/host/range_serves.rs", 1),
            ("crates/kestrike/src/host/serve.rs", 1),
        ])
    );
    assert_eq!(
        named_outside_tests(&["Cause", "::", "Planned"]),
        rows(&[
            ("crates/kestrike/src/failover/report.rs", 1),
            ("crates/kestrike/src/failover/serving.rs", 1),
            ("crates/kestrike/src/host/duties_roll.rs", 2),
            ("crates/kestrike/src/host/serve.rs", 1),
            ("crates/kestrike/src/net/owner.rs", 1),
        ])
    );
    assert_eq!(
        named_outside_tests(&["Withdraw", "(", "Cause", "::", "Planned", ")"]),
        rows(&[("crates/kestrike/src/host/duties_roll.rs", 1)])
    );
}

#[test]
fn the_start_s_bit_reads_true_for_its_one_word_and_false_for_a_missing_or_another_word() {
    use std::ffi::OsStr;

    assert!(crate::host::supervise::spaced_of(Some(OsStr::new("1"))));
    for word in [
        None,
        Some("0"),
        Some(""),
        Some("2"),
        Some("true"),
        Some("1 "),
    ] {
        assert!(
            !crate::host::supervise::spaced_of(word.map(OsStr::new)),
            "{word:?}"
        );
    }
}

/// A launch gives its child the start's bit under [`SPACED_NAME`](crate::host::supervise::SPACED_NAME), `1` for a spaced start and `0` for
/// every other, and the same words either way: the stub prints its count of words and the name's value. A
/// launch that carried the bit as a word would start a program that reads no such word with a command line
/// it refuses.
#[test]
fn a_launch_gives_its_child_the_start_s_bit_in_the_environment_and_the_same_words_either_way() {
    exact_child::run(
        "bind::supervise::tests::a_launch_gives_its_child_the_start_s_bit_in_the_environment_and_the_same_words_either_way",
        CHILD_DEADLINE,
        || {
            use std::io::Read;

            let script = format!(
                "echo \"$# ${{{}-unset}}\"",
                crate::host::supervise::SPACED_NAME
            );
            let words = ["-c", script.as_str(), "stub", "a", "b"].map(OsString::from);
            let said = |spaced: bool| {
                let first = Incarnation::new(1).unwrap();
                let launched = launch(
                    Path::new("/bin/sh"),
                    &|_| words.to_vec(),
                    (first, spaced),
                    None,
                );
                let Launch::Started(mut child) = launched else {
                    panic!("the stub's launch: {launched:?}");
                };
                let ended = descriptor::wait(&child.descriptor, true).unwrap();
                assert_eq!(ended.and_then(|status| status.code()), Some(0));
                let mut out = String::new();
                let mut pipe = child.out.take().expect("the stub's standard output");
                pipe.read_to_string(&mut out).unwrap();
                (out, child.words.clone())
            };
            let (spaced, close) = (said(true), said(false));
            assert_eq!((spaced.0.as_str(), close.0.as_str()), ("2 1\n", "2 0\n"));
            assert_eq!(spaced.1, close.1);
        },
    );
}

/// The SHA-256 of the bytes of the file at `path` as 64 lowercase hexadecimal digits: the case reads the
/// file itself and hashes what it read, with no code of the shell, so a digest the shell wrote is held to
/// bytes the case knows apart from it.
fn hashed(path: &Path) -> String {
    use sha2::{Digest, Sha256};

    let bytes = fs::read(path).unwrap_or_else(|error| panic!("premise: {path:?} reads: {error}"));
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// One supervision of `stage` over `program`, whose one child is started with `words` and the path of the
/// stage's file `go` behind them. The child each case gives waits for that file and then exits with status
/// 9, the volume's last end in the cases' table, behind which the shell starts no child. A second thread
/// makes the file once the record holds a `start` line, so the child stands while the shell writes that
/// line, and asks for a stop where no such line came. Returns how the supervision ended and the record's
/// lines.
fn started_once(
    stage: &Stage,
    program: &Path,
    words: &[&str],
) -> (Result<Stopped, Failed>, Vec<String>) {
    let stop = AtomicBool::new(false);
    let go = stage.dir.join("go").into_os_string();
    let words: Vec<OsString> = (words.iter().map(OsString::from).chain([go])).collect();
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            let bound = Instant::now() + REACHED;
            let started = || stage.record().iter().any(|line| line.starts_with("start "));
            while !started() && Instant::now() < bound {
                std::thread::sleep(Duration::from_millis(2));
            }
            stop.store(!started(), Ordering::Release);
            stage.make("go");
        });
        supervise(Supervision {
            state: &stage.state,
            volume: VolumeId::new("vol-0a").unwrap(),
            instance: instance(),
            program: Program {
                path: program,
                words: &|_, _, _, _| words.clone(),
                exited: &exited,
            },
            policy: policy(),
            time: &Source::INITIAL,
            cell: &StatusCell::default(),
            ranges: &[],
            stop: &stop,
            err: &mut io::sink(),
        })
    });
    (ended, stage.record())
}

/// A `start` line states the SHA-256 of the image its child runs, in one field between the tick the process
/// started in and the command line. The child is a script the kernel starts through its interpreter, so the
/// image is the shell's file and not the file at the program's path: the field holds the digest of the bytes
/// the case reads of `/bin/sh`, which differs from the script's. A shell that hashed the file at the path it
/// spawns would state the script's digest, one that hashed its own executable would state this test
/// executable's, and the `end` line stands as it stood.
#[test]
fn a_start_line_states_the_sha_256_of_the_image_its_child_runs_ahead_of_the_command_line() {
    exact_child::run(
        "bind::supervise::tests::a_start_line_states_the_sha_256_of_the_image_its_child_runs_ahead_of_the_command_line",
        CHILD_DEADLINE,
        || {
            use std::os::unix::fs::PermissionsExt;

            let stage = Stage::new("supervise-image");
            let script = stage.dir.join("child");
            let waits = "#!/bin/sh\nwhile [ ! -e \"$1\" ]; do sleep 0.01; done\nexit 9\n";
            fs::write(&script, waits).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
            let image = hashed(Path::new("/bin/sh"));
            assert_ne!(
                image,
                hashed(&script),
                "premise: the script's bytes are not its interpreter's"
            );
            let (ended, record) = started_once(&stage, &script, &[]);
            assert!(matches!(ended, Ok(Stopped::Last(9))), "{ended:?}");
            let [start, _, end] = &record[..] else {
                panic!("a start, its counts and an end: {record:#?}");
            };
            let (pid, tick) = (field(start, "pid="), field(start, "started="));
            assert!(tick.parse::<u64>().is_ok(), "{start}");
            let own = format!(
                " pid={pid} started={tick} executable-sha256={image} command={} {}",
                script.display(),
                stage.dir.join("go").display()
            );
            assert!(start.ends_with(&own), "{start}");
            assert!(end.ends_with(" exit=9 label=fault"), "{end}");
        },
    );
}

/// A child whose image the supervisor cannot read is started all the same, and its `start` line states
/// `unread` in the digest's place. The child runs a copy of the shell that its user may execute and not
/// read, so the kernel's link of the started process refuses the supervisor's open. The shell writes the
/// line, reads the child's end and ends the supervision behind it: a shell that refused such a start, or
/// held it back, would write no `start` line or no `end` line, and one that hashed the file at the
/// program's path would fail the same open and must not state a digest. Where the case's user opens such a
/// file all the same, as the superuser does, the case judges nothing.
#[test]
fn a_child_whose_image_cannot_be_read_is_started_and_its_start_line_states_unread() {
    exact_child::run(
        "bind::supervise::tests::a_child_whose_image_cannot_be_read_is_started_and_its_start_line_states_unread",
        CHILD_DEADLINE,
        || {
            use std::os::unix::fs::PermissionsExt;

            let stage = Stage::new("supervise-unread");
            let copy = stage.dir.join("unread");
            fs::copy("/bin/sh", &copy).unwrap();
            fs::set_permissions(&copy, fs::Permissions::from_mode(0o111)).unwrap();
            if fs::File::open(&copy).is_ok() {
                return super::super::fixture::not_run(
                    "the case's user opens a file it may only execute",
                );
            }
            let waits = "while [ ! -e \"$0\" ]; do sleep 0.01; done; exit 9";
            let (ended, record) = started_once(&stage, &copy, &["-c", waits]);
            assert!(matches!(ended, Ok(Stopped::Last(9))), "{ended:?}");
            let [start, _, end] = &record[..] else {
                panic!("a start, its counts and an end: {record:#?}");
            };
            let (pid, tick) = (field(start, "pid="), field(start, "started="));
            let own = format!(
                " pid={pid} started={tick} executable-sha256=unread command={} -c ",
                copy.display()
            );
            assert!(start.contains(&own), "{start}");
            assert!(end.ends_with(" exit=9 label=fault"), "{end}");
        },
    );
}

/// How long the case of the pending read watches the record for a `start` line, by its own clock. The
/// watch stands against a shell that the held read holds: it measures no bound of the shell and is not
/// counted from a launch.
const PENDING: Duration = Duration::from_secs(10);

/// A read of a child's image that stays pending holds neither the child's `start` line nor its supervision,
/// and a start that is made while that read is out hands the reader no second read. The case holds the
/// first read pending by its own pipe ([`HELD`]) until the supervision has ended. The first child stands,
/// at the stub's `w=` step, until its read has taken the hold and its `start` line is written, so the held
/// read is that child's: the hold records the process ID the read was given, which is the one the first
/// `start` line states. That line states `unread`, and the child's end is read and written. The second
/// child is started while the read is still out. The shell's reader took the first start's read and
/// refused the second's as busy ([`OFFERS`]), where a reader that queued the second read behind the first
/// would take it. The second line states `unread` as well, where a shell that gave each start a reader of
/// its own would state that child's digest, since the case holds one read alone.
/// The second child's status reaches the cell and the record, the stop reaches it, since it ends with the
/// status of its trap, and it is reaped, all ahead of the read's release. A shell that reads the image on
/// the thread that attends the child writes no `start` line while the read is held: the case watches the
/// record for [`PENDING`] and then releases the read, so that shell ends, and fails at the line that says
/// so.
#[test]
fn a_read_of_a_child_s_image_that_stays_pending_holds_neither_the_start_line_nor_the_child_s_supervision()
 {
    exact_child::run(
        "bind::supervise::tests::a_read_of_a_child_s_image_that_stays_pending_holds_neither_the_start_line_nor_the_child_s_supervision",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-image-pending");
            let (held, release) = io::pipe().unwrap();
            HELD.lock().unwrap().end = Some(held);
            let release = Mutex::new(Some(release));
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                vec![("serving", status(incarnation, Phase::Serving, ended))]
            };
            let acts = ["b,w=go,x=3", "t,f=serving,b,i"];
            let (ended, said) = staged(&stage, &acts, &cell, &laid, |stage| {
                let bound = Instant::now() + PENDING;
                let started = || stage.record().iter().any(|line| line.starts_with("start "));
                while !started() {
                    if Instant::now() >= bound {
                        drop(release.lock().unwrap().take());
                        panic!(
                            "no start line stood in the record inside the case's watch of {PENDING:?} \
                             while the read of the child's image was held"
                        );
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                until("the first read's take of the hold", || {
                    HELD.lock().unwrap().taker
                });
                stage.make("go");
                stage.recorded("status ", " phase=Serving");
                let second = until("the second start", || stage.starts().get(1).cloned());
                let serving = status(run_of(&second), Phase::Serving, Some(Ended::Rerun));
                until("the second child's status in the cell", || {
                    cell.take().filter(|status| *status == serving)
                });
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let told = [
                "start 1",
                "counts 1 reports_late=none",
                "end 1 exit=3 label=rerun",
                "start 2",
                "status 2 phase=Serving",
                "counts 2 reports_late=none",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
            assert_eq!(
                OFFERS.take(),
                [Ok(()), Err(io::ErrorKind::WouldBlock)],
                "the reader took the first start's read and refused the second's as busy"
            );
            let starts: Vec<String> = (stage.record().into_iter())
                .filter(|line| line.starts_with("start "))
                .collect();
            for start in &starts {
                assert!(
                    start.contains(" executable-sha256=unread command=/bin/sh "),
                    "{start}"
                );
            }
            assert_eq!(no_child_stands(&stage), Ok(()));
            let hold = HELD.lock().unwrap();
            assert!(
                hold.end.is_none(),
                "a read of a child's image began and took the case's hold"
            );
            assert_eq!(
                hold.taker.map(|pid| pid.to_string()).as_deref(),
                Some(field(&starts[0], "pid=")),
                "the read that took the hold was given the first child's process ID"
            );
            assert!(
                release.lock().unwrap().is_some(),
                "the case held that read pending to the supervision's end"
            );
        },
    );
}

/// The bound on a start's wait for its digest is an absolute cutoff ([`taken`]). A digest that already
/// stands in the channel is dropped for a child whose spawn returned more than [`IMAGE_WAIT`] ago, and is
/// taken for a child whose spawn returns now. The case sets both instants and waits for no read. A wait
/// that gave the channel what was left of the bound, and no time behind it, takes a queued digest however
/// late the shell comes for it.
#[test]
fn a_digest_that_is_ready_behind_the_bound_is_dropped_and_one_inside_the_bound_is_taken() {
    let digest = [0x5a; 32];
    let ready = || {
        let (answer, answered) = std::sync::mpsc::sync_channel(1);
        answer.send(Some(digest)).unwrap();
        (answer, answered)
    };
    let late = Instant::now()
        .checked_sub(IMAGE_WAIT + Duration::from_millis(1))
        .expect("premise: the monotonic clock reads more than the bound");
    let (_answer, answered) = ready();
    assert_eq!(
        taken(&answered, late + IMAGE_WAIT),
        None,
        "a spawn that returned more than the bound ago"
    );
    let (_answer, answered) = ready();
    assert_eq!(
        taken(&answered, Instant::now() + IMAGE_WAIT),
        Some(digest),
        "a spawn that returns now"
    );
}

/// The digest of a candidate file is read behind a pin of its entry. [`file_sha256`] of a FIFO gives no
/// digest and opens the FIFO for no data: an inotify watch of the FIFO stands across the call and reads no
/// open (`data_opened` of the fixture), on a kernel whose watch does not report a pin. The control is the
/// case's own open of the FIFO for reading, which a second watch reads: each call of `data_opened` makes a
/// watch of its own on the same entry. A regular file beside the FIFO
/// gives the SHA-256 of the bytes the case wrote. A read that opened the path for data ahead of the check
/// of its type, as the open of a device runs its driver's open, is read by the watch.
#[test]
fn a_candidate_that_is_no_regular_file_gives_no_digest_and_is_opened_for_no_data() {
    use std::os::unix::fs::OpenOptionsExt;

    use super::super::fixture::{NO_WATCH, data_opened, watch_tells_a_pin};

    let dir = crate::scratch::own_dir(&temp_base(), "supervise-candidate", 0o700);
    let (fifo, file) = (dir.join("fifo"), dir.join("file"));
    make_fifo(&fifo);
    fs::write(&file, b"the bytes of a candidate\n").unwrap();
    let mut read = None;
    let opened = data_opened(&fifo, || read = Some(file_sha256(&fifo)));
    let mut options = fs::File::options();
    let own = options.read(true).custom_flags(libc::O_NONBLOCK);
    let control = data_opened(&fifo, || drop(own.open(&fifo).unwrap()));
    let tells = watch_tells_a_pin(&fifo);
    let hex =
        |digest: [u8; 32]| -> String { digest.iter().map(|byte| format!("{byte:02x}")).collect() };
    let regular = (file_sha256(&file).map(hex), hashed(&file));
    fs::remove_dir_all(&dir).unwrap();
    assert!(tells, "{NO_WATCH}");
    assert_eq!(
        (read, opened, control),
        (Some(None), false, true),
        "(the FIFO's digest, a data open of the FIFO by the read, the watch's reading of the case's own open)"
    );
    assert_eq!(regular.0, Some(regular.1));
}

/// The exercise's kill signals the process that a descriptor names, opened for the process ID of the
/// record's newest child, and sends nothing unless that process's start tick and command line are the
/// record's; its note names that child. While the first child serves, the script lays eight records in a
/// second state directory, each the first child's `start` line with one thing changed: a start tick one
/// greater, one less, another word in the command line, no start tick, an `end` line behind it, a `start`
/// line behind it whose process ID does not read, behind it the `start` line and the `end` line of a
/// newer child under another process ID, and behind it its own `start` line with a command of no bytes.
/// A kill over each is refused by its own cause, writes no kill
/// file, and leaves the child running, which a descriptor of the child shows: a kill that signalled the
/// recorded process ID, with no comparison of the tick and the command line, would end the child under
/// the first three, and one that compared the tick by its order under the first or the second; a kill
/// that fell back to the child ahead of a start it cannot read would end it under the sixth, where the
/// record's newest child is another process, and a kill that took the newest child with no end, in the
/// place of the newest child, would end it under the seventh; under the last, a reader that took a
/// command of no bytes for a child's would answer that the process could not be held to the record, and
/// not that the record shows none. Two further kills are refused over the first child's own `start`
/// line, which names a process that runs with its tick and its command line. Where the record is one
/// that its group can write, the kill refuses the record by the state directory's rule, with the
/// record's path, owner and mode, in a line that names the supervisor's record, and an earlier kill's
/// note, one of the kill's own form, reads through [`killed`](super::killed) behind the refusal as it
/// read ahead of it: a kill that read such
/// a record would send its signal. Where the record passes that rule and a directory stands at the kill
/// file's name, the kill is refused at its removal of the earlier kill file and the directory stands: a
/// kill that sent its signal ahead of that removal would end the child. The child runs behind both.
/// Each of the two refused calls runs on a thread on which the kernel ends the process at a `kill` or a
/// `pidfd_send_signal`, so a kill that came as far as its signal fails the case at that call; the kills
/// that send run outside it.
/// Each record the case writes stands at a stated mode, 0600 but for the one its group can write,
/// whatever the caller's umask leaves a new file: under a umask that leaves the group its write, a
/// record at the umask's mode would be refused by the rule in every row.
/// The first child has started a process that
/// sleeps, a child of its shell and no child of the case's process: behind the open of a descriptor of
/// it the case reads by hand that its parent is the first child, then its start tick, then that the
/// descriptor shows it as not ended. A kill over a record that names that
/// process by its ID, its start tick and its command line, behind the first child's own `start` line
/// under a greater incarnation and a later time and with no end, ends it, which a descriptor opened ahead of the
/// kill shows: a kill that could hold a child of its caller alone would refuse it, as it would refuse
/// every kill on a host, where the supervisor's child is no child of the command that kills, and a kill
/// that took the child of the greatest incarnation, or of the latest time, would signal the first child. That kill holds its
/// state directory once: behind its pin of the record the case renames the directory and lays a new one
/// at its path, and the note stands in the renamed directory, beside the record that was read, and none
/// at the path, where a kill that opened the path again for its note would write it. The kill
/// over the supervisor's own state directory then ends the first child: the shell reads that end as
/// signal 9 and starts the second child, which runs to the stop, so the signal reached neither the
/// supervising process, which is the case's own, nor the next child. The note names the first child and
/// not the second, its first reading stands between the time of the first child's `start` line and that
/// of its `end` line, its second reading is no earlier than its first, and the kill file holds the note's
/// one line.
///
/// [`running`](super::running) reads the same identity and sends nothing. While the first child serves it
/// reads the supervisor's own record's child as one that runs, and the last child of each changed record
/// as one that does not, but for the three records whose last child is the first child with its tick and
/// its command line as they are: the one whose change is the `end` line, and the two whose change is a
/// `start` line that gives no child, one that does not read and one with a command of no bytes. Behind
/// the supervision's end it reads neither
/// child of the record as running, the first among them, which the record shows with its end: a reading
/// that asked for no more than a process under the recorded ID, or that read a child with no end as one
/// that runs, would differ on the first three changed records.
#[test]
fn the_exercise_s_kill_ends_the_recorded_child_alone_and_its_note_names_that_child() {
    exact_child::run(
        "bind::supervise::tests::the_exercise_s_kill_ends_the_recorded_child_alone_and_its_note_names_that_child",
        CHILD_DEADLINE,
        || {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};

            let stage = Stage::new("supervise-exercise-kill");
            let other = stage.dir.join("other");
            DirBuilder::new().mode(0o700).create(&other).unwrap();
            let unread = super::kill(&stage.dir).expect_err("a directory with no record");
            assert!(
                matches!(&unread, Unkilled::Record(absent) if absent.kind() == io::ErrorKind::NotFound),
                "{unread}"
            );
            let sent = Mutex::new(None);
            let (ended, said) = supervised(&stage, &["t,k,b,i", "serve"], |stage| {
                let began = until("the first start", || stage.starts().first().cloned());
                let line = until("the first start's line", || {
                    stage.record().into_iter().next()
                });
                let tick = format!(" started={} ", field(&line, "started="));
                let later: u64 = field(&line, "started=").parse::<u64>().unwrap() + 1;
                let earlier = later - 2;
                let end = format!(
                    "{line}\nend volume=vol-0a incarnation={} at_us=1 exit=0 label=stopped",
                    began.incarnation
                );
                let pid = format!(" pid={} ", began.pid);
                let unread = format!("{line}\n{}", line.replace(&pid, " pid=x "));
                let (named, next) = (began.incarnation, began.incarnation + 1);
                let newer = line.replace(&pid, " pid=1 ").replace(
                    &format!(" incarnation={named} "),
                    &format!(" incarnation={next} "),
                );
                let newer = format!(
                    "{line}\n{newer}\nend volume=vol-0a incarnation={next} at_us=2 exit=0 label=stopped"
                );
                let (words, _) = line.split_once("command=").expect("the line's command");
                let empty = format!("{line}\n{words}command=");
                let changed = [
                    (
                        line.replace(&tick, &format!(" started={later} ")),
                        "unheld",
                        false,
                    ),
                    (
                        line.replace(&tick, &format!(" started={earlier} ")),
                        "unheld",
                        false,
                    ),
                    (line.replace(" stub ", " stud "), "unheld", false),
                    (line.replace(&tick, " started=none "), "unnamed", false),
                    (end, "no child", true),
                    (unread, "no child", true),
                    (newer, "no child", false),
                    (empty, "no child", true),
                ];
                // Each record the case writes stands at a stated mode, whatever the caller's umask leaves a
                // new file: `kill` refuses a record that its group or others can write.
                let wrote = |record: String, mode: u32| {
                    let named = other.join(RECORD_NAME);
                    fs::write(&named, record).unwrap();
                    fs::set_permissions(&named, fs::Permissions::from_mode(mode)).unwrap();
                };
                for (record, cause, runs_on) in changed {
                    assert_ne!(record, line, "{cause}");
                    wrote(format!("{record}\n"), 0o600);
                    let runs = recorded(&other).unwrap();
                    assert_eq!(runs.last().map(super::running), Some(runs_on), "{cause}");
                    let refused = super::kill(&other).expect_err(cause);
                    let named = match refused {
                        Unkilled::Unheld => "unheld",
                        Unkilled::Unnamed => "unnamed",
                        Unkilled::NoChild => "no child",
                        _ => "another cause",
                    };
                    assert_eq!(named, cause, "{refused}");
                    assert!(!other.join(KILL_NAME).exists(), "{cause}");
                }
                let process = kept_threads::descriptor::of_process(began.pid).unwrap();
                let ready = [(Some(process.as_raw_fd()), libc::POLLIN)];
                let [gone] = descriptor::poll(ready, Duration::ZERO).unwrap();
                assert!(!gone, "the refused kills left the first child running");
                // Each of the two refusals below is of the first child's own line, which names a process
                // that runs. The refused call runs on a thread of its own on which the kernel ends this
                // process at a `kill` or a `pidfd_send_signal`, so a kill that came as far as its signal
                // fails the case at that call. Behind each the child is read for a tenth of a second as
                // well: a signal sent by another call ends it inside that span.
                let refused_with_no_signal = |cause: &str| {
                    std::thread::scope(|scope| {
                        let refusing = scope.spawn(|| {
                            forbid(libc::SYS_kill);
                            forbid(libc::SYS_pidfd_send_signal);
                            super::kill(&other).expect_err(cause)
                        });
                        refusing.join().expect("the refused kill's thread")
                    })
                };
                let still_runs = |refusal: &str| {
                    let ready = [(Some(process.as_raw_fd()), libc::POLLIN)];
                    let [gone] = descriptor::poll(ready, Duration::from_millis(100)).unwrap();
                    assert!(!gone, "{refusal}: the first child has ended");
                };
                // The first child's own line in a record that its group can write is refused unread, and an
                // earlier kill's note, one of the kill's own form, reads as it read ahead of the refusal.
                let earlier = super::Killed {
                    volume: VolumeId::new("vol-0a").unwrap(),
                    incarnation: Incarnation::new(7).unwrap(),
                    pid: 41,
                    start_us: 9,
                    before_us: 20,
                    after_us: 21,
                };
                wrote(format!("{line}\n"), 0o660);
                fs::write(other.join(KILL_NAME), format!("{earlier}\n")).unwrap();
                assert_eq!(super::killed(&other).unwrap(), Some(earlier));
                let refused = refused_with_no_signal("a record that its group can write");
                let Unkilled::Record(exposed) = &refused else {
                    panic!("{refused}");
                };
                let exposed = exposed.get_ref().and_then(|payload| payload.downcast_ref());
                let record = other.join(RECORD_NAME);
                let owner = fs::metadata(&other).unwrap().uid();
                let written = Exposed {
                    path: record.clone(),
                    owner,
                    mode: 0o660,
                };
                assert_eq!(exposed, Some(&written));
                // The refusal's line names the supervisor's record, and no mappings record.
                assert_eq!(
                    refused.to_string(),
                    format!(
                        "the supervisor's record: \"{}\" is user {owner}'s, with mode 0660: a kill reads \
                         a record that root or its state directory's owner owns and no other user can \
                         write",
                        record.display()
                    )
                );
                assert_eq!(
                    super::killed(&other).unwrap(),
                    Some(earlier),
                    "behind the refusal"
                );
                still_runs("a record that its group can write");
                fs::remove_file(other.join(RECORD_NAME)).unwrap();
                fs::remove_file(other.join(KILL_NAME)).unwrap();
                // The same line in a record of the directory's rule, with a directory at the kill file's
                // name: the kill is refused at its removal of the earlier kill file, ahead of its signal.
                wrote(format!("{line}\n"), 0o600);
                DirBuilder::new().create(other.join(KILL_NAME)).unwrap();
                let refused = refused_with_no_signal("a kill file that does not unlink");
                assert!(matches!(refused, Unkilled::Earlier(_)), "{refused}");
                assert!(other.join(KILL_NAME).is_dir(), "the entry stands");
                still_runs("a kill file that does not unlink");
                fs::remove_dir(other.join(KILL_NAME)).unwrap();
                let runs = recorded(&stage.state).unwrap();
                assert_eq!(runs.last().map(super::running), Some(true));
                // The keeper is a child of the first child's shell and no child of this process.
                let keeper = until("the keeping process", || {
                    let keeper = stage.text("keeper").trim().parse::<u32>().ok()?;
                    let words = fs::read(format!("/proc/{keeper}/cmdline")).ok()?;
                    (words == b"sleep\x0090\x00").then_some(keeper)
                });
                let kept = kept_threads::descriptor::of_process(keeper).unwrap();
                // Behind the descriptor's open, by hand: the keeper's parent, the field behind the state
                // letter of its `stat` entry, is the first child; then its tick; then the descriptor reads it
                // as not ended. Only then the record names it.
                let stat = fs::read_to_string(format!("/proc/{keeper}/stat")).unwrap();
                let (_, fields) = stat.rsplit_once(") ").expect("the entry's name");
                let parent = fields.split(' ').nth(1).and_then(|id| id.parse().ok());
                assert_eq!(parent, Some(began.pid), "{stat}");
                let started = leader_start_tick(Path::new("/proc"), keeper).expect("its tick");
                let ready = [(Some(kept.as_raw_fd()), libc::POLLIN)];
                let [gone] = descriptor::poll(ready, Duration::ZERO).unwrap();
                assert!(!gone, "the keeper runs ahead of its kill");
                let (head, _) = line.split_once(" pid=").expect("the line's process ID");
                // Ahead of the keeper's line stands an older child with no end, a greater incarnation and a
                // later time: the first child's own line, which names a process that runs, under the
                // incarnation behind `next` and one microsecond behind its own time. The keeper's line
                // keeps the first child's incarnation and time, so a kill that took the child of the
                // greatest incarnation, or of the latest time, would take the older line.
                let at_us: u64 = field(&line, "at_us=").parse().unwrap();
                let older = line
                    .replace(
                        &format!(" incarnation={named} "),
                        &format!(" incarnation={} ", next + 1),
                    )
                    .replace(
                        &format!(" at_us={at_us} "),
                        &format!(" at_us={} ", at_us + 1),
                    );
                assert_ne!(field(&older, "incarnation="), field(&line, "incarnation="));
                assert_ne!(field(&older, "at_us="), field(&line, "at_us="));
                let record =
                    format!("{older}\n{head} pid={keeper} started={started} command=sleep 90\n");
                wrote(record, 0o600);
                // The kill's one hold: behind the record's pin the directory is renamed and a new one laid at
                // its path, and the note stands beside the record that was read.
                let moved = stage.dir.join("moved");
                let (from, to) = (other.clone(), moved.clone());
                PINNED.set(Some(Box::new(move || {
                    fs::rename(&from, &to).unwrap();
                    DirBuilder::new().mode(0o700).create(&from).unwrap();
                })));
                let (killed, noted) =
                    super::kill(&other).expect("the kill of no child of the caller");
                assert!(PINNED.take().is_none(), "the record's pin ran the rename");
                noted.expect("the kill file's write");
                assert_eq!(killed.pid, keeper);
                let note = fs::read_to_string(moved.join(KILL_NAME));
                let note = note.expect("the note in the directory the kill holds");
                assert_eq!(note, format!("{killed}\n"));
                assert!(
                    !other.join(KILL_NAME).exists(),
                    "a note at the path's new directory"
                );
                until("the keeper's end", || {
                    let ready = [(Some(kept.as_raw_fd()), libc::POLLIN)];
                    let [gone] = descriptor::poll(ready, Duration::ZERO).unwrap();
                    gone.then_some(())
                });
                let (killed, noted) = super::kill(&stage.state).expect("the recorded child's kill");
                noted.expect("the kill file's write");
                *sent.lock().unwrap() = Some(killed);
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let sent = sent.into_inner().unwrap().expect("the note of the kill");
            let runs = recorded(&stage.state).unwrap();
            let [first, second] = &runs[..] else {
                panic!("two children: {runs:#?}");
            };
            assert!(sent.names(first) && !sent.names(second), "{sent}");
            assert_eq!(
                runs.iter().map(super::running).collect::<Vec<_>>(),
                [false, false]
            );
            let waited = |end: &Option<super::Finished>| end.as_ref().map(|end| end.waited);
            assert_eq!(waited(&first.end), Some(Waited::Signal(9)));
            assert_eq!(waited(&second.end), Some(Waited::Exit(0)));
            let end_us = first.end.as_ref().map(|end| end.at_us);
            let times = [
                Some(first.start.at_us),
                Some(sent.before_us),
                Some(sent.after_us),
            ];
            assert!(
                times.is_sorted() && Some(sent.before_us) <= end_us,
                "{sent} {end_us:?}"
            );
            assert_eq!(one_at_a_time(&stage), Ok(()));
            assert_eq!(super::killed(&stage.state).unwrap(), Some(sent));
            let note = fs::read_to_string(stage.state.join(KILL_NAME)).unwrap();
            assert_eq!(note, format!("{sent}\n"));
            // A state directory with no kill file holds no note, one that does not stand is an error, and a
            // kill file of other bytes is refused. So is one longer than the reader's bound, in two forms. The
            // note's last number padded with zeros to the bound reads as the note. Padded to one byte above the
            // bound, the line feed last, it reads as a note but for its length, and a reader with no bound
            // would answer it. Padded to the bound with one byte behind it, its first bytes are the note, and a
            // reader that cut at the bound would answer it.
            assert_eq!(super::killed(&other).unwrap(), None);
            let absent = super::killed(&other.join("absent"));
            let absent = absent.expect_err("a state directory that does not stand");
            assert_eq!(absent.kind(), io::ErrorKind::NotFound);
            fs::write(other.join(KILL_NAME), note.replace(" pid=", " pid=x")).unwrap();
            let unread = super::killed(&other).expect_err("a kill file that holds no note");
            assert_eq!(unread.kind(), io::ErrorKind::InvalidData);
            let padded = |bytes: usize| {
                let zeros = "0".repeat(bytes - note.len());
                note.replace(" after_us=", &format!(" after_us={zeros}"))
            };
            fs::write(other.join(KILL_NAME), padded(1 << 16)).unwrap();
            assert_eq!(super::killed(&other).unwrap(), Some(sent));
            let longer = padded((1 << 16) + 1);
            assert_eq!(
                (longer.len(), longer.ends_with('\n')),
                ((1 << 16) + 1, true)
            );
            for oversized in [longer, format!("{}x", padded(1 << 16))] {
                let feed_last = oversized.ends_with('\n');
                fs::write(other.join(KILL_NAME), oversized).unwrap();
                let cut = super::killed(&other).map_err(|cut| cut.kind());
                let refused = Err(io::ErrorKind::InvalidData);
                assert_eq!(cut, refused, "the line feed last: {feed_last}");
            }
        },
    );
}

/// The run of a bind command returns the command's status and the first line of its standard output,
/// whatever the command prints behind that line. The first command prints one line, then two mebibytes
/// with no line feed, more than a pipe takes while nobody reads it (a pipe holds sixteen pages, a
/// mebibyte where a page is 64 KiB), and exits 75 only where those bytes were written whole: a run that
/// stopped reading behind the first line would leave the command waiting on its pipe, and the case's
/// process would pass its deadline, and a run that closed its end of the pipe there would end the write
/// short and the command at another status. The command runs in the caller's working directory and with
/// its search path, and its standard input is the null device. A command that prints nothing returns an
/// empty line, a first line longer than the function's bound is cut at 65,536 bytes, a command that a
/// signal ends returns no exit code, and a program that does not stand is the start's error.
#[test]
fn a_bind_command_s_run_returns_its_status_and_its_first_line_and_reads_its_output_to_the_end() {
    exact_child::run(
        "bind::supervise::tests::a_bind_command_s_run_returns_its_status_and_its_first_line_and_reads_its_output_to_the_end",
        CHILD_DEADLINE,
        || {
            let shell = |script: &str| {
                let words = ["-c", script].map(OsString::from);
                super::ran("/bin/sh".as_ref(), &words).expect("the run of the shell")
            };
            let flood = "echo 'bound Mappings { boot: 7 }'; head -c 2097152 /dev/zero && exit 75";
            let (status, line) = shell(flood);
            assert_eq!(status.code(), Some(75));
            assert_eq!(line, b"bound Mappings { boot: 7 }");
            let here = std::env::current_dir().expect("the working directory");
            assert_eq!(
                shell("pwd -P").1,
                here.canonicalize().unwrap().as_os_str().as_encoded_bytes()
            );
            let path = std::env::var_os("PATH").expect("a search path");
            assert_eq!(shell("printf %s \"$PATH\"").1, path.as_encoded_bytes());
            assert_eq!(shell("readlink /proc/self/fd/0").1, b"/dev/null");
            let (status, line) = shell("exit 0");
            assert_eq!((status.code(), line), (Some(0), Vec::new()));
            let (status, line) = shell("head -c 70000 /dev/zero | tr '\\0' x; echo; echo behind");
            assert_eq!((status.code(), line), (Some(0), vec![b'x'; 1 << 16]));
            let (status, line) = shell("echo first; kill -9 $$");
            assert_eq!((status.code(), line), (None, b"first".to_vec()));
            let absent = super::ran("/nonexistent/kestrike-bind".as_ref(), &[]);
            let absent = absent.expect_err("a program that does not stand");
            assert_eq!(absent.kind(), io::ErrorKind::NotFound);
        },
    );
}

fn each_range_reported(report: &HostReport, ranges: &[VolumeId]) -> Result<(), String> {
    let held = |range: &VolumeId| report.entries.iter().any(|entry| entry.volume == *range);
    match ranges.iter().position(|range| !held(range)) {
        None => Ok(()),
        Some(owner) => Err(format!(
            "owner {owner}: the report holds no entry of range {}",
            ranges[owner].as_str()
        )),
    }
}

fn the_ranges() -> [VolumeId; 2] {
    ["vol-0123456789abcd20", "vol-0123456789abcd21"].map(|name| VolumeId::new(name).unwrap())
}

fn of_range(ranges: &[VolumeId], at: usize, run: u64, phase: Phase) -> Status {
    let (volume, shard) = (ranges[at], Shard::new(at as u32 + 1).unwrap());
    let run = (7, Incarnation::new(run).unwrap());
    let entry = VolumeEntry {
        volume,
        shard,
        served: Some(run.1.get()),
        reports_late: Some(5 + at as u32),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    Status {
        entry: Some(entry),
        ..Status::idle(shard, volume, run, phase)
    }
}

fn two_ranges(tag: &str) -> (String, Vec<String>, HostReport) {
    let stage = Stage::keyed(tag);
    let ranges = the_ranges();
    let laid = |incarnation: Incarnation, _: Option<Ended>| {
        let child = incarnation.get();
        let own = |at, run, phase| of_range(&ranges, at, child + run, phase);
        let drive = Status {
            volume: stage.volume(),
            ..own(0, 5, Phase::Recovering)
        };
        let crossed = Status {
            shard: Shard::new(1).unwrap(),
            ..own(1, 5, Phase::Recovering)
        };
        vec![
            ("first", own(0, 5, Phase::Recovering)),
            ("second", own(1, 9, Phase::Recovering)),
            ("drive", drive),
            ("crossed", crossed),
            ("behind", own(1, 8, Phase::Withdrawn)),
            ("again", own(1, 12, Phase::Withdrawn)),
        ]
    };
    let staging = Staging {
        ahead: &|_| (),
        cell: &StatusCell::default(),
        exited: &exited,
        laid: &laid,
        policy: policy(),
        ranges: &ranges,
        said: &|_| (),
    };
    let read = OnceLock::new();
    let act = "t,f=first,f=second,f=drive,f=crossed,f=behind,f=again,b,i";
    let (ended, said) = ran(&stage, &[act], &staging, |stage| {
        let last = until("the start line behind the child's frames", || {
            (!stage.starts().is_empty()).then(boot_us)
        });
        let behind = |report: &HostReport| boot_us() > last + 2 * STATUS_US && report.sequence > 1;
        let report = until("a report behind the frames", || {
            sealed(stage).filter(behind)
        });
        read.set(report).unwrap();
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    (said, stage.told(), read.into_inner().unwrap())
}

#[test]
fn the_shell_takes_the_statuses_of_each_range_and_the_report_holds_an_entry_for_each() {
    exact_child::run(
        "bind::supervise::tests::the_shell_takes_the_statuses_of_each_range_and_the_report_holds_an_entry_for_each",
        CHILD_DEADLINE,
        || {
            let ranges = the_ranges();
            let (said, told, report) = two_ranges("supervise-ranges");
            assert_eq!(each_range_reported(&report, &ranges), Ok(()));
            let phases: Vec<_> = report.entries.iter().map(|entry| entry.phase).collect();
            assert_eq!(phases, [Some(Phase::Recovering), Some(Phase::Withdrawn)]);
            let wanted = [
                "start 1",
                "status 1 phase=Recovering shard=1",
                "status 1 phase=Recovering shard=2",
                "status 1 phase=Withdrawn shard=2",
                "counts 1 reports_late=5 shard=1",
                "counts 1 reports_late=6 shard=2",
                "end 1 exit=0 label=stopped",
            ];
            assert_eq!(told, wanted);
            let lines: Vec<&str> = said.lines().collect();
            let drops = [
                "a status of volume vol-0123456789abcdef0 is dropped: the supervised volume is \
                 vol-0123456789abcdef0, and the child serves its 2 ranges",
                "a status of shard 1 is dropped: the shard of range vol-0123456789abcd21 is 2",
                "range vol-0123456789abcd21 runs as incarnation ",
            ];
            assert_eq!(lines.len(), drops.len(), "{said}");
            for (line, dropped) in lines.iter().zip(drops) {
                assert!(line.contains(dropped), "{line}");
            }
        },
    );
}

#[test]
fn control_a_shell_that_drops_a_second_range_fails_the_judge_of_each_range_s_entry() {
    exact_child::run(
        "bind::supervise::tests::control_a_shell_that_drops_a_second_range_fails_the_judge_of_each_range_s_entry",
        CHILD_DEADLINE,
        || {
            PLANT.set(Some(Plant::DropsASecondRange));
            let (_, _, report) = two_ranges("supervise-ranges-dropped");
            PLANT.set(None);
            assert_eq!(report.entries.len(), 1, "the neighbour's entry stands");
            assert_eq!(
                each_range_reported(&report, &the_ranges()),
                Err("owner 1: the report holds no entry of range vol-0123456789abcd21".to_owned())
            );
        },
    );
}

#[test]
fn a_report_counts_each_range_of_a_drive_from_the_third_start_in_a_row_that_sends_no_status() {
    exact_child::run(
        "bind::supervise::tests::a_report_counts_each_range_of_a_drive_from_the_third_start_in_a_row_that_sends_no_status",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("supervise-unstarted-ranges");
            let two = ["vol-0a20", "vol-0a21"].map(|range| VolumeId::new(range).unwrap());
            let read = OnceLock::new();
            let acts = [
                "b,w=go-0,x=10",
                "b,w=go-1,x=10",
                "b,w=go-2,x=10",
                "t,b,w=go-3,i",
            ];
            let staging = Staging {
                ahead: &|_| (),
                cell: &StatusCell::default(),
                exited: &exited,
                laid: &|_, _| Vec::new(),
                policy: policy(),
                ranges: &two,
                said: &|_| (),
            };
            let (ended, _) = ran(&stage, &acts, &staging, |stage| {
                let mut counted = Vec::new();
                for at in 0..acts.len() {
                    until("a start", || stage.starts().get(at).cloned());
                    let ahead = sealed(stage).map_or(0, |report| report.sequence);
                    let behind = |report: &HostReport| report.sequence > ahead + 1;
                    let report = until("a report of that start", || sealed(stage).filter(behind));
                    counted.push(report.host.unstarted_owners);
                    stage.make(&format!("go-{at}"));
                }
                read.set(counted).unwrap();
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let counted = read.into_inner().expect("the counts the script read");
            assert_eq!(counted, [Some(0), Some(0), Some(0), Some(2)]);
        },
    );
}

#[test]
fn the_process_s_backoff_starts_over_behind_each_child_of_which_a_range_served() {
    exact_child::run(
        "bind::supervise::tests::the_process_s_backoff_starts_over_behind_each_child_of_which_a_range_served",
        CHILD_DEADLINE,
        || {
            let ranges = the_ranges();
            let named = (
                ShardGeneration::new(1).unwrap(),
                ActivatedEpoch::new(2).unwrap(),
            );
            let laid = |incarnation: Incarnation, _: Option<Ended>| {
                let of = |phase| of_range(&ranges, 1, incarnation.get() + 9, phase);
                let serving = Status {
                    tenure: Some(named),
                    entry: None,
                    ..of(Phase::Serving)
                };
                vec![("serving", serving), ("starting", of(Phase::Starting))]
            };
            let terms = Terms {
                backoff_us: BACKOFF_US,
                cap_us: 40_000_000,
                run_behind_us: 1_000_000,
                start_us: 1_000_000,
                tries: 3,
            };
            let staging = Staging {
                ahead: &|_| (),
                cell: &StatusCell::default(),
                exited: &exited,
                laid: &laid,
                policy: Policy::new(terms, None).unwrap(),
                ranges: &ranges,
                said: &|_| (),
            };
            let stage = Stage::new("supervise-served-ranges");
            let (unserved, served) = ("f=starting,b,x=0", "f=serving,b,x=0");
            let mut acts = vec![unserved; 4];
            acts.extend([served; 12]);
            acts.push("serve");
            let (ended, _) = ran(&stage, &acts, &staging, |stage| {
                until("the start behind the last end", || {
                    stage.starts().get(acts.len() - 1).cloned()
                });
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let record = stage.record();
            let ends = record.iter().filter(|line| line.starts_with("end "));
            let ends = ends.map(|line| field(line, "at_us=").parse::<u64>().unwrap());
            let starts = stage.starts();
            for ((end, next), nth) in ends.zip(&starts[1..]).zip(0..4) {
                let backoff = BACKOFF_US << nth;
                assert!(next.incarnation >= end + backoff, "{nth}: {record:#?}");
            }
        },
    );
}
