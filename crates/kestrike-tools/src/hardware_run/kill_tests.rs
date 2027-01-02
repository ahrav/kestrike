//! Each case starts `/bin/sh` as the case's leader through [`Lane::supervise`]. The leader prints the
//! readiness line and reads a line of the case's [`Cue`], a FIFO whose one writer is the test
//! process, so the leader ends when the test gives the cue and when the test process ends. The
//! custody directory, the boot identity and the observer directory stand in the case's scratch
//! directory.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::Environ;
use crate::hardware_host::{Observer, System};
use crate::hardware_run::held::{Held, held};
use crate::hardware_run::lane::tests::{BOOT, Place, entry, lane_in, role};
use crate::hardware_run::{Case, Ended, Lane, Start, Supervised};
use crate::json::{self, Object, Value};
use crate::process::Interrupt;
use crate::text::Text;

pub(crate) const LIMIT: Duration = Duration::from_secs(60);
const KILLED: &str = "killed-e1.json";
const SERVE: &str = r#"echo READY; read line < "$CUE"; exit 0"#;
/// [`SERVE`] with a member in the leader's group that outlives the leader.
const BROOD: &str = r#"sleep 600 & echo READY; read line < "$CUE"; exit 0"#;

/// `Group` holds the process group of a case its test started, by the identity of its leader.
/// [`Group::new`] opens the leader's record in the kernel's process table while this process
/// holds the leader as an unreaped child, so the open record names that one process, whatever
/// process holds its number later. On drop, while that record still reads, which it does until
/// the leader is reaped, the PID names that group: the group gets SIGKILL, which also ends a
/// stopped member, and `Group` polls `waitpid` for the process it bound until it reaps that
/// process, encounters an error, or reaches [`LIMIT`]. Behind a reap of the bound process the
/// drop sends nothing: the number can by then name a child that another case of the test
/// process started.
pub(crate) struct Group {
    group: u32,
    /// The process whose record the guard holds and for which alone its drop waits: the
    /// leader, or a member that this process holds as an unreaped child of its own.
    bound: u32,
    record: File,
    /// What the drop does with the group's number and the bound process's number where the
    /// bound process's record still reads.
    sink: fn(libc::pid_t, libc::pid_t),
}

/// The sink of a `Group` that ends what it holds: SIGKILL to the group, then a poll of `waitpid`
/// for the bound process until it is reaped, an error comes back or [`LIMIT`] is reached. It
/// waits by the bound process's own number and by no other: the number of a leader that was
/// reaped can name another child of this process.
fn ended_by_sigkill(group: libc::pid_t, bound: libc::pid_t) {
    // SAFETY: `killpg` takes two integers. The caller read the bound process's record just
    // now, so that process is an unreaped child of this process and a member of `group`,
    // and `group` names the group the test started.
    unsafe { libc::killpg(group, libc::SIGKILL) };
    let begun = Instant::now();
    while begun.elapsed() < LIMIT {
        let mut status = 0;
        // SAFETY: `waitpid` writes only `status`, a live local; `bound` is the PID of a child
        // of this process that no other value waits on.
        let reaped = unsafe { libc::waitpid(bound, &mut status, libc::WNOHANG) };
        if reaped != 0 {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

impl Group {
    /// `group` is the PID of a leader that this process holds unreaped at the call.
    pub(crate) fn new(group: u32) -> Self {
        let pid = libc::pid_t::try_from(group).expect("a pid fits pid_t");
        Self {
            group,
            bound: group,
            record: crate::process::tests::open_record(pid),
            sink: ended_by_sigkill,
        }
    }

    /// `late` binds the leader `group` for a caller that may come behind the leader's reap: the
    /// thread that alone waits for the case calls it once the role's run has returned, where a
    /// case that was reaped inside that run has given its number up. It opens the entry of
    /// `group` in the kernel's process table once and reads the command line and the record
    /// through that one descriptor, so both are of one process, whatever process holds the
    /// number later. It binds that process only where its command line holds `token`, a text
    /// that the test put into the command of its own case alone, such as the path of the
    /// stand-in under the test's scratch directory. For an entry that is gone, that reads no
    /// more or that holds another command line it gives none, and nobody is signalled.
    pub(crate) fn late(group: u32, token: &str) -> Option<Self> {
        Self::late_to((group, group), token, ended_by_sigkill)
    }

    /// `late_member` binds the process `member` of the group `group` as [`Group::late`] binds
    /// a leader, for a group whose leader has ended and left that member: it binds the member
    /// only where its command line holds `token`, its record names `group` as its group and
    /// this process as its parent. A member of a leader that was reaped has this process for
    /// its parent only where this process is a subreaper, as a case that runs [`alone`] and
    /// calls [`adopting`] is: it
    /// then stands unreaped until this process waits for it, so its record reads until the
    /// guard's drop, the number of its group stays in use until then, and the drop waits for
    /// the member by the member's own number. A member that another process would reap
    /// binds nothing, and nobody is signalled.
    pub(crate) fn late_member(group: u32, member: u32, token: &str) -> Option<Self> {
        Self::late_to((group, member), token, ended_by_sigkill)
    }

    fn late_to(
        (group, bound): (u32, u32),
        token: &str,
        sink: fn(libc::pid_t, libc::pid_t),
    ) -> Option<Self> {
        let entry = File::open(format!("/proc/{bound}")).ok()?;
        let within = |name: &std::ffi::CStr| {
            let flags = libc::O_RDONLY | libc::O_CLOEXEC;
            // SAFETY: `openat` reads the descriptor of `entry`, which stands open, and the
            // NUL-terminated `name`.
            let opened = unsafe { libc::openat(entry.as_raw_fd(), name.as_ptr(), flags) };
            // SAFETY: a descriptor that `openat` returned is open and owned by nothing else.
            (opened >= 0).then(|| unsafe { File::from_raw_fd(opened) })
        };
        let mut line = Vec::new();
        within(c"cmdline")?.read_to_end(&mut line).ok()?;
        let named = line
            .windows(token.len())
            .any(|part| part == token.as_bytes());
        if token.is_empty() || !named {
            return None;
        }
        let mut record = within(c"stat")?;
        let mut fields = String::new();
        record.read_to_string(&mut fields).ok()?;
        // The parent stands second behind the command, behind the state, and the group third.
        let (_, fields) = fields.rsplit_once(") ")?;
        let mut fields = fields.split(' ').skip(1);
        let parent = fields.next()?;
        if fields.next()? != group.to_string() {
            return None;
        }
        if bound != group && parent != std::process::id().to_string() {
            return None;
        }
        Some(Self {
            group,
            bound,
            record,
            sink,
        })
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if crate::process::tests::released(&self.record) {
            return;
        }
        let number = |pid: u32| libc::pid_t::try_from(pid).expect("a pid fits pid_t");
        (self.sink)(number(self.group), number(self.bound));
    }
}

/// `alone` runs the calling case `name` of `module` in a process of its own and returns
/// whether this process is that one. In the process that libtest started with other cases it
/// starts the test executable once more for the one case, waits for it under the rerun's
/// limit, requires that it passed, and returns false: the caller returns at once. In the
/// process of the one case it returns true.
///
/// A case that answers a lane's reads of a FIFO runs so: no other case forks beside it, so
/// no process between its fork and its `exec` holds a copy of the reader of an earlier read,
/// an open for writing that succeeds shows the lane's own read under way, and what the
/// writer gives is not dropped with a stranger's descriptor. A read that no writer answers
/// ends with the rerun's limit, which kills the process of the one case.
pub(crate) fn alone(module: &str, name: &str) -> bool {
    const START: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_ALONE";
    if crate::restart::started_again(START).is_some() {
        return true;
    }
    let command = std::process::Command::new(std::env::current_exe().expect("the test executable"));
    crate::restart::rerun(command, module, name, START);
    false
}

/// `adopting` makes this process a subreaper, for a case that runs [`alone`] and leaves a
/// member behind a reaped leader: the member becomes a child of this process, which alone
/// can wait for it ([`Group::late_member`]). Each other orphan of the case's groups becomes
/// one as well and stands unreaped until this process ends, so a case whose lane counts the
/// members of a group behind their end does not call it.
pub(crate) fn adopting() {
    let zero: libc::c_ulong = 0;
    // SAFETY: `PR_SET_CHILD_SUBREAPER` takes an unsigned long flag and three unused unsigned
    // longs, and changes no memory of this process.
    let set = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, zero + 1, zero, zero, zero) };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
}

/// `Cue` is a FIFO that this process holds open for reading and writing. A leader's read of a line
/// from it returns the line that [`Cue::give`] writes, whether the write precedes or follows the
/// leader's open, or reports EOF once the drop of the `Cue` or the end of this process closes the
/// one writer.
pub(crate) struct Cue {
    pub(crate) path: PathBuf,
    held: File,
}

impl Cue {
    pub(crate) fn new(path: PathBuf) -> Self {
        fifo(&path);
        let both = OpenOptions::new().read(true).write(true).open(&path);
        Self {
            path,
            held: both.expect("the cue opens"),
        }
    }

    /// `give` writes one line, which the FIFO keeps for a reader that opens it later.
    pub(crate) fn give(&self) {
        (&self.held).write_all(b"go\n").expect("the cue is given");
    }
}

pub(crate) fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path holds no NUL");
    // SAFETY: `mkfifo` reads the NUL-terminated `name`, which outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", std::io::Error::last_os_error());
}

pub(crate) fn shell(script: &str) -> Vec<OsString> {
    ["/bin/sh", "-c", script].map(OsString::from).to_vec()
}

pub(crate) fn environ(cue: &Cue) -> Environ {
    vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("CUE".into(), cue.path.clone().into_os_string()),
    ]
}

pub(crate) fn declared(case: &str) -> Case {
    let Value::Object(case) = json::parse(case).expect("a case is JSON") else {
        panic!("a case is an object");
    };
    Case::new(&case).expect("the case is admitted")
}

fn the_case(grace: &str) -> Case {
    declared(&format!(
        r#"{{"id":"the::case","deadline":60,"grace":{grace},"closes_on_sigterm":false,"restoration":"none"}}"#
    ))
}

pub(crate) fn parsed(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(object)) => object,
        other => panic!("{text:?} is a JSON object, not {other:?}"),
    }
}

pub(crate) fn marker(place: &Place, name: &str) -> Object {
    let path = place.custody.join(name);
    parsed(&fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

/// `kinds` returns one text for each line of the observer log `<directory>/e1.jsonl`, in the log's
/// order: the event's string `kind` if present, or the original line otherwise. `kinds` returns an
/// empty vector if reading the log fails.
pub(crate) fn kinds(directory: &Path) -> Vec<String> {
    let log = fs::read_to_string(directory.join("e1.jsonl")).unwrap_or_default();
    log.lines()
        .map(|line| match json::parse(line) {
            Ok(Value::Object(event)) => match event.get("kind") {
                Some(Value::String(kind)) => kind.to_string(),
                _ => line.to_owned(),
            },
            _ => line.to_owned(),
        })
        .collect()
}

pub(crate) fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

pub(crate) fn member(object: &Object, name: &str) -> Value {
    object.get(name).cloned().unwrap_or(Value::Null)
}

/// `until` polls `met` every 5 ms and panics with `what` where it does not hold within [`LIMIT`].
pub(crate) fn until(what: &str, met: impl Fn() -> bool) {
    let begun = Instant::now();
    while !met() {
        assert!(begun.elapsed() < LIMIT, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// `Served` is a case at its kill point: the leader printed the readiness line and waits in its
/// read of the cue, and `supervised.ended()` returned `Ok(Ended::Kill)`.
struct Served {
    case: Case,
    entry: Object,
    supervised: Supervised,
    _group: Group,
}

fn served<'a>(lane: &mut Lane<'a, System>, place: &Place, cue: &Cue, grace: &str) -> Served {
    served_by(lane, place, cue, grace, SERVE)
}

/// [`served`] for a case that runs `script`.
fn served_by<'a>(
    lane: &mut Lane<'a, System>,
    place: &Place,
    cue: &Cue,
    grace: &str,
    script: &str,
) -> Served {
    let case = the_case(grace);
    let mut entry = entry();
    let (argv, environ) = (shell(script), environ(cue));
    let start = Start {
        argv: &argv,
        environ: &environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let supervised = match lane.supervise(&case, &mut entry, &start) {
        Ok(supervised) => supervised,
        Err(error) => panic!("the case starts: {error}"),
    };
    let group = Group::new(supervised.pid());
    match supervised.ended() {
        Ok(Ended::Kill) => {}
        other => panic!("the case reaches its kill point, not {other:?}"),
    }
    Served {
        case,
        entry,
        supervised,
        _group: group,
    }
}

fn killing() -> crate::hardware_run::Role {
    role("owner", r#"{"ready": "READY", "kill": 0}"#)
}

fn live<'a>(place: &Place, interrupt: &'a Interrupt) -> Lane<'a, System> {
    let host = place.host(place.observer.as_os_str());
    match Lane::new(&host, killing(), interrupt, System) {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made over the live table: {error}"),
    }
}

fn held_text(pid: u32) -> Text {
    Text::from(format!(
        "held: process group {pid} stopped until an operator contains it"
    ))
}

/// The name of the lane's fence in a case of this process: the sentinel of the start.
fn fence() -> String {
    format!("starting-{}.json", std::process::id())
}

/// The row under group 0 of a fence that stays for the cause `why`, over an entry that names
/// no mappings file.
fn fenced(why: &str) -> (u32, Text) {
    let row = format!(
        "unknown: the stop of the case's device functions is unproven: {why}; no mappings file \
         names its port; the host is left for an operator"
    );
    (0, Text::from(row))
}

/// The cause of a fence that stays behind a containment that no controller acknowledged.
const UNACKNOWLEDGED: &str = "no controller acknowledged the case's containment";

fn kill_marker() -> Object {
    parsed(&format!(
        r#"{{"boot":"{BOOT}","case":"the::case",
        "custody":"the killed owner's host awaits the deployment owner's containment",
        "episode":"e1","pgid":null,"profile":"host-pair","role":"owner","supervisor":{}}}"#,
        std::process::id()
    ))
}

#[test]
fn a_kill_at_its_point_sends_sigkill_behind_the_marker_and_records_the_kill() {
    let place = Place::new("kill-sent");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(&place, &interrupt);
    let mut served = served(&mut lane, &place, &cue, "20");
    let pid = served.supervised.pid();
    let (status, acted) = lane.kill(
        &served.case,
        &mut served.entry,
        &mut served.supervised,
        None,
        30.0,
    );
    assert!(acted.is_ok(), "{acted:?}");
    assert_eq!(status, Some(-libc::SIGKILL));
    let Some(Value::Object(killed)) = served.entry.get("killed") else {
        panic!("the kill is recorded in {:?}", served.entry);
    };
    assert_eq!(member(killed, "kind"), text("killed"));
    assert_eq!(member(killed, "case"), text("the::case"));
    assert_eq!(kinds(&place.observer), ["ready", "killed"]);
    assert_eq!(marker(&place, KILLED), kill_marker());
    assert_eq!(
        place.markers(),
        [format!("{pid}.json"), KILLED.to_owned(), fence()],
        "the fence stands beside the kill marker behind the kill"
    );
    assert!(served.entry.get("stop").is_none() && served.entry.get("custody").is_none());
    assert_eq!(lane.first_failure(), None);
    let ended = lane.end(&mut served.supervised, &mut served.entry);
    assert!(ended.is_ok(), "{ended:?}");
    assert!(lane.held().is_empty());
    assert_eq!(held(pid).ok(), Some(Held::Gone), "the ending step reaps");
    assert_eq!(
        place.markers(),
        [format!("{pid}.json"), KILLED.to_owned()],
        "the ending step passes the fence's hold on to the kill marker"
    );
}

#[test]
fn a_kill_marker_that_cannot_be_written_withholds_the_kill_and_closes_the_case() {
    let place = Place::new("kill-unmarked");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(&place, &interrupt);
    let mut served = served(&mut lane, &place, &cue, "20");
    let pid = served.supervised.pid();
    let taken = place.custody.join(KILLED);
    fs::create_dir_all(&taken).expect("a directory takes the marker's name");
    let (status, acted) = lane.kill(
        &served.case,
        &mut served.entry,
        &mut served.supervised,
        None,
        30.0,
    );
    assert!(acted.is_ok(), "{acted:?}");
    assert_eq!(status, None);
    let failure = format!(
        "the::case was not killed: its kill marker could not be written under {}: {} is no regular \
         file, so no custody marker is written there",
        place.custody.display(),
        taken.display()
    );
    assert_eq!(lane.first_failure().map(ToString::to_string), Some(failure));
    let entry = &served.entry;
    let withheld = "kill withheld: its marker could not be written";
    assert_eq!(member(entry, "stop"), text(withheld));
    let unasked = "not requested: the case does not close on SIGTERM";
    assert_eq!(member(entry, "grace"), text(unasked));
    assert!(entry.get("killed").is_none(), "{entry:?}");
    assert_eq!(kinds(&place.observer), ["ready"]);
    assert_eq!(
        held(pid).ok(),
        Some(Held::Running),
        "the leader runs behind a withheld kill"
    );
    let ended = lane.end(&mut served.supervised, &mut served.entry);
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(
        lane.held(),
        [fenced(UNACKNOWLEDGED), (pid, held_text(pid))],
        "a kill that was withheld takes the close, and the fence stays"
    );
}

/// What happens while the kill marker's write waits in its read of the boot identity.
enum Meanwhile {
    Nothing,
    Signal,
    GroupEnds,
    /// The leader ends by a SIGKILL of its own while a member of its group lives; with
    /// `unrecorded`, the lane's observer cannot append.
    LeaderKilled {
        unrecorded: bool,
    },
}

struct Marked {
    pid: u32,
    status: Option<i32>,
    entry: Object,
    markers: Vec<String>,
    kinds: Vec<String>,
    held: Vec<(u32, Text)>,
}

/// `writer` opens `fifo` for writing once a reader holds it open, polling every 2 ms within
/// [`LIMIT`].
pub(crate) fn writer(fifo: &Path) -> File {
    let begun = Instant::now();
    loop {
        let opened = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo);
        match opened {
            Ok(file) => return file,
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) && begun.elapsed() < LIMIT => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("the marker's write reads the boot identity: {error}"),
        }
    }
}

/// `answered` writes `line` to the FIFO that `writer` holds open for writing, keeps the writer
/// open until a reader has taken every byte, within [`LIMIT`], and closes it. A writer that
/// closes ahead of that read can lose its bytes: a process between its fork and its exec
/// holds a copy of each descriptor of this process, the reader's of an earlier read of the
/// FIFO among them, so [`writer`]'s open can succeed with no read under way, and a FIFO drops
/// what it holds once its last descriptor closes. The read that comes then would wait for a
/// writer for good.
pub(crate) fn answered(mut writer: File, line: &[u8]) {
    writer.write_all(line).expect("the identity is written");
    let begun = Instant::now();
    loop {
        let mut unread: libc::c_int = 0;
        // SAFETY: `FIONREAD` writes one `int` through the pointer, which names a live `int`.
        let asked = unsafe { libc::ioctl(writer.as_raw_fd(), libc::FIONREAD, &raw mut unread) };
        assert_eq!(asked, 0, "{}", std::io::Error::last_os_error());
        if unread == 0 {
            return;
        }
        assert!(begun.elapsed() < LIMIT, "a read takes the boot identity");
        thread::sleep(Duration::from_millis(2));
    }
}

/// `at_the_marker` runs [`Lane::kill`] with the lane's boot identity at a FIFO. The kill marker's
/// write blocks in its read of the identity, behind the kill's first read of the group, until a
/// second thread has done `meanwhile` and written the identity.
fn at_the_marker(label: &str, meanwhile: &Meanwhile) -> Marked {
    at_the_marker_of(label, meanwhile, true)
}

/// [`at_the_marker`] for a lane that has its observer log where `logged` holds, and none where it
/// does not: the lane serves the case with its log and kills it with an observer of an empty
/// directory text, which appends no event.
fn at_the_marker_of(label: &str, meanwhile: &Meanwhile, logged: bool) -> Marked {
    let place = Place::new(label);
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(&place, &interrupt);
    let script = match meanwhile {
        Meanwhile::LeaderKilled { .. } => BROOD,
        _ => SERVE,
    };
    let mut served = served_by(&mut lane, &place, &cue, "20", script);
    let pid = served.supervised.pid();
    let boot = place.scratch.0.join("boot-fifo");
    fifo(&boot);
    lane.boot.clone_from(&boot);
    if let Meanwhile::LeaderKilled { unrecorded: true } = meanwhile {
        let file = place.scratch.0.join("file");
        fs::write(&file, "").expect("the file is written");
        lane.observer = Observer::new(
            file.join("observer").as_os_str(),
            OsStr::new("e1"),
            Text::from("host-pair"),
            Text::from("owner"),
            Duration::from_secs(5),
        );
    }
    if !logged {
        lane.observer = Observer::new(
            OsStr::new(""),
            OsStr::new("e1"),
            Text::from("host-pair"),
            Text::from("owner"),
            Duration::from_secs(5),
        );
    }
    let (status, acted) = thread::scope(|scope| {
        scope.spawn(|| {
            let identity = writer(&boot);
            match meanwhile {
                Meanwhile::Nothing => {}
                Meanwhile::Signal => interrupt.record(libc::SIGTERM),
                Meanwhile::GroupEnds => {
                    cue.give();
                    until("the leader ends on its cue", || {
                        held(pid).ok() == Some(Held::Ended(0))
                    });
                }
                Meanwhile::LeaderKilled { .. } => {
                    let leader = libc::pid_t::try_from(pid).expect("a PID is positive");
                    // SAFETY: `kill` takes no pointer, and this process holds the leader
                    // unreaped, so the PID names the leader.
                    let sent = unsafe { libc::kill(leader, libc::SIGKILL) };
                    assert_eq!(sent, 0, "{}", std::io::Error::last_os_error());
                    until("the leader ends by its signal", || {
                        held(pid).ok() == Some(Held::Ended(-libc::SIGKILL))
                    });
                }
            }
            let line = format!("{BOOT}\n");
            // The answer stays until the marker's read has taken it.
            answered(identity, line.as_bytes());
        });
        lane.kill(
            &served.case,
            &mut served.entry,
            &mut served.supervised,
            None,
            30.0,
        )
    });
    assert!(acted.is_ok(), "{acted:?}");
    lane.boot.clone_from(&place.boot);
    let ended = lane.end(&mut served.supervised, &mut served.entry);
    assert!(ended.is_ok(), "{ended:?}");
    let marked = Marked {
        pid,
        status,
        entry: served.entry.clone(),
        markers: place.markers(),
        kinds: kinds(&place.observer),
        held: lane.held().to_vec(),
    };
    if matches!(meanwhile, Meanwhile::GroupEnds) {
        // The lane sent no kill, since the group had ended at its read: the fence stays, and
        // a sweep of another episode that then asks admission is refused for it.
        let root = place.scratch.0.to_str().expect("the scratch path is UTF-8");
        let unsent = "the lane sent no kill at the case's kill point";
        crate::hardware_run::sweep::tests::fenced_at(root, Some(unsent));
    }
    marked
}

/// The control arm of the two cases below: with nothing done during the marker's write, the group
/// takes SIGKILL, the entry and the log record the kill and the marker stays.
fn killed_at_the_marker(label: &str) {
    let sent = at_the_marker(label, &Meanwhile::Nothing);
    assert_eq!(sent.status, Some(-libc::SIGKILL));
    assert!(sent.entry.get("killed").is_some(), "{:?}", sent.entry);
    assert!(sent.entry.get("stop").is_none(), "{:?}", sent.entry);
    assert_eq!(sent.kinds, ["ready", "killed"]);
    assert_eq!(
        sent.markers,
        [format!("{}.json", sent.pid), KILLED.to_owned()]
    );
    assert!(sent.held.is_empty());
}

#[test]
fn a_signal_recorded_during_the_marker_s_write_withholds_the_kill_and_removes_the_marker() {
    const NAME: &str =
        "a_signal_recorded_during_the_marker_s_write_withholds_the_kill_and_removes_the_marker";
    if !alone(module_path!(), NAME) {
        return;
    }
    killed_at_the_marker("kill-signal-control");
    let withheld = at_the_marker("kill-signal", &Meanwhile::Signal);
    assert_eq!(withheld.status, None);
    assert_eq!(member(&withheld.entry, "stop"), text("lane signal 15"));
    assert!(
        withheld.entry.get("killed").is_none(),
        "{:?}",
        withheld.entry
    );
    assert_eq!(withheld.kinds, ["ready"]);
    assert_eq!(
        withheld.markers,
        [format!("{}.json", withheld.pid), fence()]
    );
    assert_eq!(
        withheld.held,
        [
            fenced(UNACKNOWLEDGED),
            (withheld.pid, held_text(withheld.pid))
        ]
    );
}

#[test]
fn a_group_that_ends_during_the_marker_s_write_takes_no_sigkill_and_loses_the_marker() {
    const NAME: &str =
        "a_group_that_ends_during_the_marker_s_write_takes_no_sigkill_and_loses_the_marker";
    if !alone(module_path!(), NAME) {
        return;
    }
    killed_at_the_marker("kill-ended-control");
    let ended = at_the_marker("kill-ended", &Meanwhile::GroupEnds);
    assert_eq!(ended.status, Some(0), "the leader's own exit status stands");
    assert!(ended.entry.get("killed").is_none(), "{:?}", ended.entry);
    assert!(ended.entry.get("stop").is_none(), "{:?}", ended.entry);
    assert_eq!(ended.kinds, ["ready"]);
    // The lane sent no kill, since the group had ended at its read, and no close was made:
    // the end shows nothing of the case's device functions, whatever the leader's status,
    // so the fence stays with its row.
    assert_eq!(ended.markers, [format!("{}.json", ended.pid), fence()]);
    assert_eq!(
        ended.held,
        [fenced("the lane sent no kill at the case's kill point")]
    );
}

/// A leader that had ended at the read just ahead of the kill's send stands in what the lane
/// stores of the kill. The leader of a case with a member in its group takes a SIGKILL of its
/// own during the marker's write, behind the kill's first read: the lane still kills the
/// group, and the `killed` event in the entry holds the leader's status, -9, as `ended`; where
/// the observer cannot append, the object of the unrecorded kill holds it. The control arm,
/// a leader that runs at that read, leaves a `killed` event with no such member. A lane that
/// stores the kill alike in both arms leaves no `ended`.
#[test]
fn a_leader_that_ended_ahead_of_the_kill_s_send_stands_in_what_the_lane_stores_of_the_kill() {
    const NAME: &str =
        "a_leader_that_ended_ahead_of_the_kill_s_send_stands_in_what_the_lane_stores_of_the_kill";
    if !alone(module_path!(), NAME) {
        return;
    }
    let running = at_the_marker("kill-leader-control", &Meanwhile::Nothing);
    let Some(Value::Object(killed)) = running.entry.get("killed") else {
        panic!("the kill is recorded in {:?}", running.entry);
    };
    assert_eq!(member(killed, "kind"), text("killed"));
    assert_eq!(killed.get("ended"), None, "{killed:?}");
    let ended = super::super::case::integer(-i64::from(libc::SIGKILL));
    for unrecorded in [false, true] {
        let dead = at_the_marker("kill-leader-dead", &Meanwhile::LeaderKilled { unrecorded });
        assert_eq!(dead.status, Some(-libc::SIGKILL), "{unrecorded}");
        let Some(Value::Object(killed)) = dead.entry.get("killed") else {
            panic!("the kill is recorded in {:?}", dead.entry);
        };
        assert_eq!(killed.get("ended"), Some(&ended), "{killed:?}");
        let stored = ["kind", "unrecorded"].map(|member| killed.get(member).is_some());
        assert_eq!(stored, [!unrecorded, unrecorded], "{killed:?}");
        let kinds: &[&str] = match unrecorded {
            true => &["ready"],
            false => &["ready", "killed"],
        };
        assert_eq!(dead.kinds, kinds, "{unrecorded}");
    }
}

/// A lane with no observer log appends no `killed` event, and what it stores of its kill still
/// says whether the read just ahead of the send found the leader ended. Where the leader ran
/// at the read just ahead of the
/// send, the entry's `killed` is null. Where the leader had ended by a SIGKILL of its own
/// beside a living member of its group, it is an object that holds the leader's status, -9, as
/// `ended` and no other member. The log holds the readiness event alone in both arms. A lane
/// that stores the null in both arms drops the leader's status, and a reader of the entry then
/// takes that leader's death for the lane's kill.
#[test]
fn a_lane_with_no_observer_log_keeps_the_status_of_a_leader_that_ended_ahead_of_its_kill() {
    let running = at_the_marker_of("kill-unlogged-control", &Meanwhile::Nothing, false);
    assert_eq!(running.status, Some(-libc::SIGKILL));
    assert_eq!(running.entry.get("killed"), Some(&Value::Null));
    assert_eq!(running.kinds, ["ready"]);
    let leader = Meanwhile::LeaderKilled { unrecorded: false };
    let dead = at_the_marker_of("kill-unlogged-dead", &leader, false);
    assert_eq!(dead.status, Some(-libc::SIGKILL));
    let stored = Value::Object(parsed(r#"{"ended": -9}"#));
    assert_eq!(dead.entry.get("killed"), Some(&stored));
    assert_eq!(dead.kinds, ["ready"]);
}

#[test]
fn a_group_that_ended_ahead_of_the_kill_gets_no_marker_and_no_sigkill() {
    let place = Place::new("kill-gone");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(&place, &interrupt);
    let mut served = served(&mut lane, &place, &cue, "20");
    let pid = served.supervised.pid();
    cue.give();
    until("the leader ends on its cue", || {
        held(pid).ok() == Some(Held::Ended(0))
    });
    let (status, acted) = lane.kill(
        &served.case,
        &mut served.entry,
        &mut served.supervised,
        None,
        30.0,
    );
    assert!(acted.is_ok(), "{acted:?}");
    assert_eq!(status, Some(0));
    assert!(served.entry.get("killed").is_none(), "{:?}", served.entry);
    assert_eq!(kinds(&place.observer), ["ready"]);
    assert_eq!(place.markers(), [format!("{pid}.json"), fence()]);
}

/// `outlived` kills a case over the built process table, in which the row `other` of the leader's
/// group stands in state `state` behind the SIGKILL, and returns the leader's PID, `other`, the
/// entry, the lane's held rows and the group's marker.
fn outlived(label: &str, state: &str) -> (u32, u32, Object, Vec<(u32, Text)>, Object) {
    let place = Place::new(label);
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = lane_in(&place, killing(), &interrupt, System);
    let mut served = served(&mut lane, &place, &cue, "0.2");
    let pid = served.supervised.pid();
    let other = pid + 1;
    let row = place.proc.join(other.to_string());
    fs::create_dir(&row).expect("the member's row is made");
    let stat =
        format!("{other} (member) {state} 1 {pid} {pid} 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 777 0\n");
    fs::write(row.join("stat"), stat).expect("the member's record is written");
    let (status, acted) = lane.kill(
        &served.case,
        &mut served.entry,
        &mut served.supervised,
        None,
        30.0,
    );
    assert!(acted.is_ok(), "{acted:?}");
    assert_eq!(status, Some(-libc::SIGKILL), "the leader took the SIGKILL");
    assert!(served.entry.get("killed").is_some(), "{:?}", served.entry);
    assert_eq!(marker(&place, KILLED), kill_marker());
    let ended = lane.end(&mut served.supervised, &mut served.entry);
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(
        held(pid).ok(),
        Some(Held::Ended(-libc::SIGKILL)),
        "the ending step leaves the leader of a killed group unreaped"
    );
    let marked = marker(&place, &format!("{pid}.json"));
    (
        pid,
        other,
        served.entry.clone(),
        lane.held().to_vec(),
        marked,
    )
}

#[test]
fn a_killed_group_whose_member_lives_past_the_grace_is_left_with_its_marker() {
    let (pid, other, entry, held, marked) = outlived("kill-outlived", "S");
    let custody = format!(
        "unknown: members [{other}] of process group {pid} alive 0.2 s after the SIGKILL of the \
         role's kill point: the kill has not completed; the group is left for an operator"
    );
    assert_eq!(member(&entry, "custody"), text(&custody));
    assert_eq!(held, [(pid, Text::from(custody.as_str()))]);
    assert_eq!(member(&marked, "custody"), text(&custody));
    let members = parsed(&format!(r#"{{"{other}": 777}}"#));
    assert_eq!(member(&marked, "members"), Value::Object(members));
}

#[test]
fn a_killed_group_of_unreaped_members_past_the_grace_is_left_with_its_marker() {
    let (pid, _, entry, held, marked) = outlived("kill-unreaped", "Z");
    let custody = format!(
        "unknown: process group {pid} not reaped 0.2 s after the SIGKILL of the role's kill \
         point: no member holds memory, and each awaits its parent's wait; the group is left \
         for an operator"
    );
    assert_eq!(member(&entry, "custody"), text(&custody));
    assert_eq!(held, [(pid, Text::from(custody.as_str()))]);
    assert_eq!(member(&marked, "custody"), text(&custody));
    assert_eq!(member(&marked, "members"), Value::Object(Object::new()));
}

#[test]
fn a_group_left_killed_joins_the_held_rows_with_the_custody_its_marker_write_left() {
    for taken in [false, true] {
        let place = Place::new("kill-left");
        let interrupt = Interrupt::new();
        let mut lane = lane_in(&place, killing(), &interrupt, System);
        let name = place.custody.join("4242.json");
        if taken {
            fs::create_dir_all(&name).expect("a directory takes the marker's name");
        }
        let mut entry = entry();
        let left = lane.leave_killed(&mut entry, 4242, &Text::from("a reading"));
        assert!(left.is_ok(), "{left:?}");
        let mut custody = "unknown: a reading; the group is left for an operator".to_owned();
        if taken {
            custody.push_str(&format!(
                "; its marker could not be written under {} ({} is no regular file, so no custody \
                 marker is written there), so take this host offline",
                place.custody.display(),
                name.display()
            ));
        } else {
            let marked = marker(&place, "4242.json");
            assert_eq!(member(&marked, "custody"), text(&custody));
            assert_eq!(member(&marked, "case"), text("the::case"));
        }
        assert_eq!(member(&entry, "custody"), text(&custody));
        assert_eq!(lane.held(), [(4242, Text::from(custody.as_str()))]);
    }
}

/// A group left killed for an entry that carries the member `device_stop` has that sentence
/// behind its custody text, in the entry, in the held row and in the group's marker alike.
///
/// The case rejects a left-killed custody that drops the sentence: a ready case that outlived
/// its grace and then its acknowledged SIGKILL would stand in the record with no word of its
/// device functions.
#[test]
fn a_group_left_killed_keeps_its_entry_s_device_stop_behind_its_custody() {
    let unproven = "the stop of the case's device functions is unproven: the ready case outlived \
                    its grace behind SIGTERM; no mappings file names its port";
    let place = Place::new("kill-left-unproven");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, killing(), &interrupt, System);
    let mut entry = entry();
    entry.insert("device_stop", Value::String(Text::from(unproven)));
    let left = lane.leave_killed(&mut entry, 4242, &Text::from("a reading"));
    assert!(left.is_ok(), "{left:?}");
    let custody = format!("unknown: a reading; the group is left for an operator; {unproven}");
    assert_eq!(member(&entry, "custody"), text(&custody));
    assert_eq!(lane.held(), [(4242, Text::from(custody.as_str()))]);
    assert_eq!(
        member(&marker(&place, "4242.json"), "custody"),
        text(&custody)
    );
}

#[test]
fn a_kill_the_log_cannot_record_stands_in_the_entry_and_fails_the_role() {
    let place = Place::new("kill-unrecorded");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(&place, &interrupt);
    let mut served = served(&mut lane, &place, &cue, "20");
    let file = place.scratch.0.join("file");
    fs::write(&file, "").expect("the file is written");
    lane.observer = Observer::new(
        file.join("observer").as_os_str(),
        OsStr::new("e1"),
        Text::from("host-pair"),
        Text::from("owner"),
        Duration::from_secs(5),
    );
    let (status, acted) = lane.kill(
        &served.case,
        &mut served.entry,
        &mut served.supervised,
        None,
        30.0,
    );
    assert!(acted.is_ok(), "{acted:?}");
    assert_eq!(status, Some(-libc::SIGKILL), "the SIGKILL was sent");
    let made = "the observer log's directory cannot be made: ";
    let Some(Value::Object(killed)) = served.entry.get("killed") else {
        panic!("the entry records the kill: {:?}", served.entry);
    };
    let Some(Value::String(unrecorded)) = killed.get("unrecorded") else {
        panic!("the kill is unrecorded: {killed:?}");
    };
    assert!(unrecorded.to_string().starts_with(made), "{unrecorded}");
    assert_eq!(killed.len(), 1);
    let failure = lane.first_failure().expect("a first failure").to_string();
    assert_eq!(
        failure,
        format!("the::case could not record its kill: {unrecorded}")
    );
    assert_eq!(marker(&place, KILLED), kill_marker());
    let ended = lane.end(&mut served.supervised, &mut served.entry);
    assert!(ended.is_ok(), "{ended:?}");
}

thread_local! {
    /// The numbers that the sink [`noted`] was given on this thread: the group's and the bound
    /// process's.
    static NOTED: std::cell::RefCell<Vec<(libc::pid_t, libc::pid_t)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A sink for a [`Group`] that records the group's number and the bound process's, and
/// signals nobody.
fn noted(group: libc::pid_t, bound: libc::pid_t) {
    NOTED.with(|noted| noted.borrow_mut().push((group, bound)));
}

/// A child of this test in a group of its own that waits on its standard input, which the
/// test holds open, with `mark` as a word of its command line. `waiting` returns once the
/// kernel's table shows the child's own command line, which holds `mark`: between its fork and
/// its `exec` the child shows this test's command line, and while the `exec` runs an empty one.
fn waiting(mark: &str) -> std::process::Child {
    use std::os::unix::process::CommandExt;
    let child = std::process::Command::new("/bin/sh")
        .args(["-c", "read line", mark])
        .stdin(std::process::Stdio::piped())
        .process_group(0)
        .spawn()
        .expect("the child starts");
    let line = format!("/proc/{}/cmdline", child.id());
    until("the child shows its own command line", || {
        fs::read(&line)
            .is_ok_and(|line| line.windows(mark.len()).any(|part| part == mark.as_bytes()))
    });
    child
}

/// The double that ends a case's group by its number binds one process, and a binding that
/// comes late signals nobody. The case's leader holds the test's mark in its command line.
/// Bound while the leader lives and dropped, the double gives the sink the leader's number
/// once: the control. Bound while the leader lives and dropped behind the leader's reap, it
/// gives the sink nothing. Asked for the number behind that reap, it binds nothing. Asked for
/// the number of another live child of this test, whose command line holds no such mark, as
/// a process that took the case's number would, it binds nothing, and that child runs on.
///
/// The case rejects a double that binds whatever process holds the number at its call: it
/// gives the sink the number of the other child.
#[test]
fn a_late_binding_of_a_case_s_group_signals_no_process_that_is_not_the_case() {
    let place = Place::new("kill-late-binding");
    let mark = place.scratch.0.join("exe");
    let mark = mark.to_str().expect("the scratch path is UTF-8");
    let taken = || NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut()));
    let mut case = waiting(mark);
    let number = libc::pid_t::try_from(case.id()).expect("a pid fits pid_t");
    let bound = Group::late_to((case.id(), case.id()), mark, noted).expect("a live case binds");
    drop(bound);
    assert_eq!(
        taken(),
        [(number, number)],
        "a live case that is bound is ended"
    );
    let bound = Group::late_to((case.id(), case.id()), mark, noted).expect("a live case binds");
    case.kill().expect("the case is killed");
    case.wait().expect("the case is reaped");
    drop(bound);
    assert!(
        taken().is_empty(),
        "a binding dropped behind the reap signals nobody"
    );
    assert!(
        Group::late_to((case.id(), case.id()), mark, noted).is_none(),
        "a number whose process was reaped binds nothing"
    );
    let mut other = waiting("another");
    assert!(
        Group::late_to((other.id(), other.id()), mark, noted).is_none(),
        "a process that holds the number and is not the case binds nothing"
    );
    assert!(taken().is_empty(), "nobody is signalled");
    assert_eq!(held(other.id()).ok(), Some(Held::Running));
    other.kill().expect("the other child is killed");
    other.wait().expect("the other child is reaped");
}

/// The double binds a member that a reaped leader left only where the member is a child of
/// this process, and waits for it by the member's own number. The case runs [`alone`] and
/// calls [`adopting`], so
/// this process is a subreaper. A leader in a group of its own starts a member whose command
/// line holds the test's mark. While the leader lives the member is the leader's child, and
/// the double binds nothing. Behind the leader's reap the member is this process's child: the
/// double binds it and, dropped, gives its sink the group's number and the member's, once.
/// With the sink that ends what it holds, the drop then reaps the member by the member's
/// own number: the member's state reads as gone to this process.
///
/// The case rejects a double that binds a member whose parent is another process, and one
/// that waits by the number of the reaped leader, which the sink then holds in the place of
/// the member's.
#[test]
fn a_member_behind_a_reaped_leader_binds_as_a_child_of_this_process_and_is_waited_for_by_its_own_number()
 {
    use std::os::unix::process::CommandExt;
    const NAME: &str = "a_member_behind_a_reaped_leader_binds_as_a_child_of_this_process_and_is_waited_for_by_its_own_number";
    if !alone(module_path!(), NAME) {
        return;
    }
    adopting();
    let place = Place::new("kill-late-member");
    let mark = place.scratch.0.join("exe");
    let mark = mark.to_str().expect("the scratch path is UTF-8");
    let written = place.scratch.0.join("member");
    let taken = || NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut()));
    // The member reads the leader's standard input, which this test holds open, through a
    // descriptor of its own: a shell gives a background command no standard input.
    let script = format!(
        "exec 3<&0; /bin/sh -c 'read line <&3' '{mark}' & echo $! > '{}'; read line",
        written.display()
    );
    let mut leader = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .stdin(std::process::Stdio::piped())
        .process_group(0)
        .spawn()
        .expect("the leader starts");
    // The wait for the leader closes the handle it holds of the leader's standard input;
    // this one keeps the member's read open behind it.
    let _input = leader.stdin.take();
    until("the leader writes its member's pid", || {
        fs::read_to_string(&written).is_ok_and(|pid| pid.ends_with('\n'))
    });
    let member = fs::read_to_string(&written).expect("the member's pid reads");
    let member: u32 = member.trim().parse().expect("the member's pid is a number");
    let line = format!("/proc/{member}/cmdline");
    until("the member shows its own command line", || {
        fs::read(&line)
            .is_ok_and(|line| line.windows(mark.len()).any(|part| part == mark.as_bytes()))
    });
    let group = leader.id();
    assert!(
        Group::late_to((group, member), mark, noted).is_none(),
        "a member that another process would reap binds nothing"
    );
    leader.kill().expect("the leader is killed");
    leader.wait().expect("the leader is reaped");
    let parent = || {
        let record = fs::read_to_string(format!("/proc/{member}/stat")).ok()?;
        let (_, fields) = record.rsplit_once(") ")?;
        fields.split(' ').nth(1).map(str::to_owned)
    };
    until("the member is a child of this process", || {
        parent() == Some(std::process::id().to_string())
    });
    let bound = Group::late_to((group, member), mark, noted).expect("the member binds");
    drop(bound);
    let number = |pid: u32| libc::pid_t::try_from(pid).expect("a pid fits pid_t");
    assert_eq!(
        taken(),
        [(number(group), number(member))],
        "the sink gets the group's number and the member's, and not the leader's twice"
    );
    assert_eq!(held(member).ok(), Some(Held::Running));
    let bound = Group::late_member(group, member, mark).expect("the member binds");
    drop(bound);
    assert_eq!(
        held(member).ok(),
        Some(Held::Gone),
        "the drop reaped the member by the member's own number"
    );
}

/// Whether each of the two files that hold the host for a case whose kill the lane sends, the
/// fence and then the kill marker, reads to the admission's reader as one that holds the host
/// in the running boot with no process group.
fn holding(place: &Place) -> [bool; 2] {
    [fence(), KILLED.to_owned()].map(|name| {
        let stem = name.strip_suffix(".json").expect("a marker's name");
        crate::hardware_host::holds_with_no_group(&place.custody, stem, &place.boot).is_ok()
    })
}

/// A kill that the lane sent passes the fence's hold of the host on to the kill marker, and
/// at no step of the case does neither file hold. The case reads the custody directory behind
/// the start, behind the kill and behind the ending step. Behind the start the fence holds.
/// Behind the kill both files hold. In the row `stands` the ending step then reads the kill
/// marker back as one that holds in this boot and takes the fence away, so the kill marker
/// holds alone and the lane holds no row, as it did before the fence stood through a case. In
/// the other rows the kill marker does not read back so: it is removed, it holds no record,
/// it records another boot, or it names a process group, as the marker of a group does that
/// a census removes with the group. The ending step then leaves the fence, which holds on,
/// with a row that names the kill marker and says what the reading found, and the fence's
/// file stands in the custody directory.
///
/// The case rejects a hand-over that takes the fence away because the kill was sent, with no
/// reading of the marker: in the later rows neither file then holds. Its reading behind
/// the kill rejects a hand-over at the kill itself, ahead of the ending step. Its row of a
/// process group rejects a reading that takes each record of this boot at the marker's name
/// for one that holds: a later census drops a group's marker once the group has gone.
#[test]
fn a_sent_kill_passes_the_fence_s_hold_to_a_kill_marker_that_reads_back() {
    let another = "ffffffff-0000-4000-8000-00000000beef";
    for (row, found) in [
        ("stands", None),
        ("gone", Some("is missing")),
        ("no record", Some("does not read as a marker")),
        ("another boot", Some("records another boot")),
        ("a group", Some("names a process group")),
    ] {
        let place = Place::new("kill-hand-over");
        let interrupt = Interrupt::new();
        let cue = Cue::new(place.scratch.0.join("cue"));
        let mut lane = live(&place, &interrupt);
        let mut served = served(&mut lane, &place, &cue, "20");
        let pid = served.supervised.pid();
        assert_eq!(holding(&place), [true, false], "{row}: behind the start");
        let (status, acted) = lane.kill(
            &served.case,
            &mut served.entry,
            &mut served.supervised,
            None,
            30.0,
        );
        assert!(acted.is_ok(), "{row}: {acted:?}");
        assert_eq!(status, Some(-libc::SIGKILL), "{row}");
        assert_eq!(holding(&place), [true, true], "{row}: behind the kill");
        let killed = place.custody.join(KILLED);
        match row {
            "gone" => fs::remove_file(&killed).expect("the kill marker is removed"),
            "no record" => fs::write(&killed, "no record").expect("the kill marker is written"),
            "another boot" => {
                let record = fs::read_to_string(&killed).expect("the kill marker reads");
                assert!(record.contains(BOOT), "{record}");
                fs::write(&killed, record.replace(BOOT, another))
                    .expect("the kill marker is written");
            }
            "a group" => {
                let record = fs::read_to_string(&killed).expect("the kill marker reads");
                let null = "\"pgid\": null";
                assert!(record.contains(null), "{record}");
                fs::write(&killed, record.replace(null, &format!("\"pgid\": {pid}")))
                    .expect("the kill marker is written");
            }
            _ => {}
        }
        let ended = lane.end(&mut served.supervised, &mut served.entry);
        assert!(ended.is_ok(), "{row}: {ended:?}");
        match found {
            None => {
                assert_eq!(
                    holding(&place),
                    [false, true],
                    "{row}: behind the ending step"
                );
                assert_eq!(
                    place.markers(),
                    [format!("{pid}.json"), KILLED.to_owned()],
                    "{row}"
                );
                assert!(lane.held().is_empty(), "{row}: {:?}", lane.held());
            }
            Some(found) => {
                assert_eq!(
                    holding(&place),
                    [true, false],
                    "{row}: behind the ending step"
                );
                let why = format!(
                    "the lane sent the case's kill, and its kill marker killed-e1.json {found}"
                );
                assert_eq!(lane.held(), [fenced(&why)], "{row}");
                // The fence's file stands: it is what holds behind the group's end.
                let fences = place
                    .markers()
                    .iter()
                    .filter(|name| **name == fence())
                    .count();
                assert_eq!(fences, 1, "{row}: {:?}", place.markers());
            }
        }
    }
}

/// A kill point whose read of the core-dump flag fails sends no kill. The lane reads a built
/// process table. The leader prints its readiness line on a first cue, and ahead of that cue
/// a second thread puts a directory at the name of the leader's `status` in the table, so
/// the read of the flag on the turn the kill falls due fails with an error that is no
/// absence. The read decides nothing of a dump: the watch ends with that read's error, and
/// the case does not reach its kill.
///
/// The case rejects a watch that takes a flag it could not read for no dump: it returns the
/// kill point, and the lane sends SIGKILL to a leader whose core the kernel may be dumping.
#[test]
fn a_kill_point_whose_read_of_the_dump_flag_fails_sends_no_kill() {
    let place = Place::new("kill-dump-unread");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = lane_in(&place, killing(), &interrupt, System);
    let script = r#"read line < "$CUE"; echo READY; read line < "$CUE"; exit 0"#;
    let case = the_case("20");
    let mut entry = entry();
    let (argv, environ) = (shell(script), environ(&cue));
    let start = Start {
        argv: &argv,
        environ: &environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let marked = || {
        let group = |name: &String| name.strip_suffix(".json")?.parse::<u32>().ok();
        place.markers().iter().find_map(group)
    };
    let supervised = thread::scope(|scope| {
        scope.spawn(|| {
            until("the lane marks the case's group", || marked().is_some());
            let leader = marked().expect("the group's marker stands");
            let status = place.proc.join(leader.to_string()).join("status");
            fs::create_dir_all(status).expect("a directory takes the status's name");
            cue.give();
        });
        lane.supervise(&case, &mut entry, &start)
    });
    let supervised = supervised.unwrap_or_else(|error| panic!("the case starts: {error}"));
    let _group = Group::new(supervised.pid());
    let unread = place.proc.join(supervised.pid().to_string()).join("status");
    match supervised.ended() {
        Err(crate::hardware_run::Error::Processes(error)) => {
            let named = error.to_string();
            assert!(named.contains(unread.to_str().expect("UTF-8")), "{named}");
        }
        other => panic!("the watch ends with the error of the flag's read, not {other:?}"),
    }
    assert!(entry.get("killed").is_none(), "{entry:?}");
}

/// A start leaves a file that stands at the name of its fence in this boot, and is refused.
/// The file is the fence of an earlier case of this boot under this process's number, as a
/// lane's start writes it. A second lane of this process then starts a case over the same
/// custody directory: in the first row a lane signal stands ahead of the start, in the
/// second the case's program does not exist, in the third nothing keeps the case from
/// starting. Each start is refused ahead of its write. The file stands with the bytes it
/// held, and a sweep of another episode that asks admission is refused for it.
///
/// The case rejects a start that writes its fence over a file at that name: it cuts the
/// earlier hold's file, and removes it where its own case does not start or where its own
/// case ends with a lift, so the next admission finds the host free.
#[test]
fn a_start_leaves_a_file_that_stands_at_its_fence_s_name_in_this_boot_and_is_refused() {
    for road in ["signal", "spawn", "started"] {
        let place = Place::new("kill-fence-stands");
        let own = std::process::id();
        let earlier = parsed(&format!(
            r#"{{"pgid":null,"supervisor":{own},"episode":"e1","profile":"host-pair",
            "role":"owner","case":"the::case",
            "custody":"unknown: the::case was starting when its supervisor ended"}}"#
        ));
        let name = format!("starting-{own}");
        crate::hardware_host::write_custody_marker(&place.custody, &name, &earlier, &place.boot)
            .expect("the earlier fence is written");
        let stood = fs::read(place.custody.join(fence())).expect("the earlier fence reads");
        let interrupt = Interrupt::new();
        let cue = Cue::new(place.scratch.0.join("cue"));
        let mut lane = live(&place, &interrupt);
        if road == "signal" {
            interrupt.record(libc::SIGTERM);
        }
        let argv = if road == "spawn" {
            vec![place.scratch.0.join("no-program").into_os_string()]
        } else {
            shell("exit 0")
        };
        let environ = environ(&cue);
        let start = Start {
            argv: &argv,
            environ: &environ,
            cwd: Some(&place.scratch.0),
            stdout: place.stdout(),
            stderr: place.stderr(),
        };
        let (case, mut entry) = (the_case("20"), entry());
        match lane.supervise(&case, &mut entry, &start) {
            Ok(mut supervised) => {
                let ended = lane.end(&mut supervised, &mut entry);
                panic!("{road}: the start is refused, and did not end with {ended:?}");
            }
            Err(crate::hardware_run::Error::Refused { reason, .. }) => {
                let reason = reason.to_string();
                assert!(reason.contains(&fence()), "{road}: {reason}");
            }
            Err(other) => panic!("{road}: the start is refused for the file, not {other}"),
        }
        let stands = fs::read(place.custody.join(fence())).ok();
        assert_eq!(
            stands.as_ref(),
            Some(&stood),
            "{road}: the file stands as it stood"
        );
        let root = place.scratch.0.to_str().expect("the scratch path is UTF-8");
        crate::hardware_run::sweep::tests::fenced_at(root, None);
    }
}

/// An entry that holds a containment ahead of its case's start is refused, as one that holds
/// a readiness is: the containment reads its acknowledgement from the entry at its return,
/// and an acknowledgement that stood there ahead of the start answers no request of this
/// case. The start writes no fence and starts no process.
///
/// The case rejects a start that takes the entry as it is given: a containment that then
/// ends with an error ahead of its own answer reads the old acknowledgement, and the
/// ending step lifts the fence for it.
#[test]
fn an_entry_that_holds_a_containment_ahead_of_its_start_is_refused() {
    let place = Place::new("kill-old-containment");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(&place, &interrupt);
    let mut entry = entry();
    let old =
        r#"{"requested": null, "acknowledged": true, "answer": "exit 0: contained the::case"}"#;
    entry.insert("containment", Value::Object(parsed(old)));
    let (argv, environ) = (shell("exit 0"), environ(&cue));
    let start = Start {
        argv: &argv,
        environ: &environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    match lane.supervise(&the_case("20"), &mut entry, &start) {
        Ok(mut supervised) => {
            let ended = lane.end(&mut supervised, &mut entry);
            panic!("the start is refused, and did not end with {ended:?}");
        }
        Err(crate::hardware_run::Error::Refused { reason, .. }) => {
            let reason = reason.to_string();
            assert!(reason.contains("already holds a containment"), "{reason}");
        }
        Err(other) => panic!("the start is refused for the entry, not {other}"),
    }
    assert!(place.markers().is_empty(), "{:?}", place.markers());
}

/// The twentieth field behind the command of the kernel's record of `pid`: its start time.
fn start_time(pid: u32) -> u64 {
    let record = fs::read_to_string(format!("/proc/{pid}/stat")).expect("the record reads");
    let (_, fields) = record
        .rsplit_once(") ")
        .expect("the record holds a command");
    let started = fields.split(' ').nth(19).expect("a start time");
    started.parse().expect("the start time is a number")
}

/// `laid` writes the file `<name>.json` into the place's custody directory: a record of the
/// place's boot with no process group, of another episode and case, with `members` as the
/// JSON text of its further members, each behind a comma.
fn laid(place: &Place, name: &str, members: &str) {
    let record = parsed(&format!(
        r#"{{"pgid":null,"episode":"e0","profile":"host-pair","role":"owner",
        "case":"the::earlier","custody":"unknown: laid by a case"{members}}}"#
    ));
    crate::hardware_host::write_custody_marker(&place.custody, name, &record, &place.boot)
        .expect("the file is laid");
}

/// `started_beside` starts a case of a lane over `place` that writes the file `ran` into the
/// place's scratch directory, and returns the start's result with the lane's held rows. A
/// case that started is ended through the lane's ending step.
fn started_beside(place: &Place) -> (Result<(), String>, Vec<(u32, Text)>) {
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(place, &interrupt);
    let (argv, environ) = (shell("echo ran > ran"), environ(&cue));
    let start = Start {
        argv: &argv,
        environ: &environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let mut entry = entry();
    let started = match lane.supervise(&the_case("20"), &mut entry, &start) {
        Ok(mut supervised) => {
            let pid = supervised.pid();
            until("the case ends", || matches!(held(pid), Ok(Held::Ended(_))));
            let ended = lane.end(&mut supervised, &mut entry);
            assert!(ended.is_ok(), "{ended:?}");
            Ok(())
        }
        Err(crate::hardware_run::Error::Refused { reason, .. }) => Err(reason.to_string()),
        Err(other) => panic!("the start passes or is refused, not {other}"),
    };
    (started, lane.held().to_vec())
}

/// A file that holds the host refuses a case's start, straight ahead of the spawn. Each row
/// lays one file into the custody directory of a lane with no case yet: a file with no
/// process group and no supervisor; the marker of a kill; the fence of a supervisor that
/// has ended; the fence of a live process under another start time than that process's,
/// as of an earlier process of its number; the fence of a live process that records no
/// start time; the fence of a live process that carries the word of a held end; and a file
/// that does not read. The lane writes its own fence, reads the directory, and is refused:
/// the refusal names the file, the lane takes its own fence away again and holds a row
/// under group 0, and no process is made.
///
/// The case rejects a lane that asks no file at a case's start: a role that is run by hand,
/// a role whose peer of the same batch left the host held, and a role of a sweep that was
/// signalled behind its last check each start their case on a host that a file holds.
#[test]
fn a_file_that_holds_the_host_refuses_a_start_straight_ahead_of_the_spawn() {
    let mut peer = waiting("a live peer");
    let (live, since) = (peer.id(), start_time(peer.id()));
    let mut ended = waiting("an ended peer");
    let (dead, dead_since) = (ended.id(), start_time(ended.id()));
    ended.kill().expect("the ended peer is killed");
    ended.wait().expect("the ended peer is reaped");
    let rows = [
        ("stray".to_owned(), String::new()),
        ("killed-e0".to_owned(), String::new()),
        (
            format!("starting-{dead}"),
            format!(r#","supervisor":{dead},"supervisor_started":{dead_since}"#),
        ),
        (
            format!("starting-{live}"),
            format!(r#","supervisor":{live},"supervisor_started":{}"#, since + 1),
        ),
        (
            format!("starting-{live}"),
            format!(r#","supervisor":{live}"#),
        ),
        (
            format!("starting-{live}"),
            format!(r#","supervisor":{live},"supervisor_started":{since},"held":true"#),
        ),
        ("unread".to_owned(), "not a record".to_owned()),
    ];
    for (name, members) in rows {
        let place = Place::new("kill-held-ahead");
        if name == "unread" {
            fs::create_dir_all(&place.custody).expect("the custody directory is made");
            fs::write(place.custody.join("unread.json"), &members).expect("the file is laid");
        } else {
            laid(&place, &name, &members);
        }
        let (started, rows) = started_beside(&place);
        let reason = started.expect_err(&format!("{name}{members}: the start is refused"));
        assert!(reason.contains(&format!("{name}.json")), "{reason}");
        assert_eq!(
            place.markers(),
            [format!("{name}.json")],
            "{name}{members}: the lane took its own fence away, and the file stands"
        );
        assert!(
            !place.scratch.0.join("ran").exists(),
            "{name}{members}: no process was made"
        );
        let groups: Vec<u32> = rows.iter().map(|(group, _)| *group).collect();
        assert_eq!(groups, [0], "{name}{members}: {rows:?}");
    }
    peer.kill().expect("the peer is killed");
    peer.wait().expect("the peer is reaped");
}

/// The files of a live peer do not refuse a case's start: the fence of another process that
/// lives, with the start time of that process and no word of a held end, and the marker of
/// that process's group, which names it as its supervisor. The lane starts its case beside
/// them, ends it, and leaves both files as they stood.
///
/// The case rejects a lane that takes each file that holds for a refusal: two roles of one
/// batch, and two roles that are run by hand side by side, could then not run their cases
/// beside each other.
#[test]
fn the_files_of_a_live_peer_do_not_refuse_a_start() {
    let mut peer = waiting("a live peer");
    let (live, since) = (peer.id(), start_time(peer.id()));
    let place = Place::new("kill-live-peer");
    laid(
        &place,
        &format!("starting-{live}"),
        &format!(r#","supervisor":{live},"supervisor_started":{since}"#),
    );
    let group = parsed(&format!(
        r#"{{"pgid":{live},"members":{{"{live}":{since}}},"supervisor":{live},"episode":"e0",
        "profile":"host-pair","role":"owner","case":"the::earlier",
        "custody":"running: laid by a case"}}"#
    ));
    crate::hardware_host::write_custody_marker(
        &place.custody,
        &live.to_string(),
        &group,
        &place.boot,
    )
    .expect("the peer's group marker is laid");
    let stood = place.markers();
    let (started, rows) = started_beside(&place);
    assert_eq!(started, Ok(()), "the case starts beside a live peer");
    assert!(rows.is_empty(), "{rows:?}");
    assert!(place.scratch.0.join("ran").exists(), "the case ran");
    let stands: Vec<String> = place
        .markers()
        .into_iter()
        .filter(|name| stood.contains(name))
        .collect();
    assert_eq!(stands, stood, "the peer's files stand");
    peer.kill().expect("the peer is killed");
    peer.wait().expect("the peer is reaped");
}

/// The case of a kill role that closes on SIGTERM with a grace of 5 s.
fn closing_case() -> Case {
    declared(
        r#"{"id":"the::case","deadline":60,"grace":5,"closes_on_sigterm":true,"restoration":"none"}"#,
    )
}

/// A kill that the lane's kill withheld for its marker's write is no clean close, however the
/// case then ends. The role's kill point stands at its readiness, and a directory at the
/// kill marker's name fails the marker's write, so the kill is withheld and the case takes
/// the close. The case closes on SIGTERM: its leader exits 0 inside its grace and leaves no
/// member. The ending step passes, and the fence stays with the withheld kill as its cause.
/// A sweep of another episode that then asks admission is refused for the fence.
///
/// The case rejects a close that reads such a case clean, as it reads one whose kill nobody
/// withheld: the ending step then lifts the fence of a case that stood at its kill point,
/// with no kill sent and no controller asked.
#[test]
fn a_kill_withheld_for_its_marker_s_write_is_no_clean_close_however_the_case_ends() {
    let place = Place::new("kill-withheld-clean");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(&place, &interrupt);
    let script = "trap 'exit 0' TERM; echo READY; while :; do /usr/bin/sleep 0.05; done";
    let case = closing_case();
    let mut entry = entry();
    let (argv, environ) = (shell(script), environ(&cue));
    let start = Start {
        argv: &argv,
        environ: &environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let mut supervised = match lane.supervise(&case, &mut entry, &start) {
        Ok(supervised) => supervised,
        Err(error) => panic!("the case starts: {error}"),
    };
    let _group = Group::new(supervised.pid());
    assert!(matches!(supervised.ended(), Ok(Ended::Kill)));
    let taken = place.custody.join(KILLED);
    fs::create_dir_all(&taken).expect("a directory takes the marker's name");
    let (status, acted) = lane.kill(&case, &mut entry, &mut supervised, None, 30.0);
    assert!(acted.is_ok(), "{acted:?}");
    assert_eq!(status, None);
    assert_eq!(member(&entry, "grace"), text("exited within grace"));
    let ended = lane.end(&mut supervised, &mut entry);
    assert!(ended.is_ok(), "{ended:?}");
    let why = "the case's kill was withheld at its kill point: its marker could not be written";
    assert_eq!(lane.held(), [fenced(why)]);
    fs::remove_dir(&taken).expect("the directory at the marker's name goes");
    let root = place.scratch.0.to_str().expect("the scratch path is UTF-8");
    crate::hardware_run::sweep::tests::fenced_at(root, Some(why));
}

/// A leader that had ended ahead of the close's SIGTERM is no clean close. A lane signal
/// stops a ready case that closes on SIGTERM. Ahead of the close the leader exits 0 by
/// itself, on its cue, and leaves no member: the close finds it ended ahead of its signal,
/// so the exit 0 is no answer to that signal. The ending step passes, and the fence stays
/// with that cause. A sweep of another episode that then asks admission is refused for it.
///
/// The case rejects a close that reads each exit 0 that it finds inside the grace as the
/// case's clean close: it then lifts the fence for an exit that the watch did not read and
/// that no SIGTERM of the lane brought about.
#[test]
fn a_leader_that_had_ended_ahead_of_the_close_s_sigterm_is_no_clean_close() {
    let place = Place::new("kill-ended-ahead");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let host = place.host(place.observer.as_os_str());
    let ready = role("owner", r#"{"ready": "READY"}"#);
    let mut lane = match Lane::new(&host, ready, &interrupt, System) {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made over the live table: {error}"),
    };
    let case = closing_case();
    let mut entry = entry();
    let (argv, environ) = (shell(SERVE), environ(&cue));
    let start = Start {
        argv: &argv,
        environ: &environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let log = place.observer.join("e1.jsonl");
    let supervised = thread::scope(|scope| {
        scope.spawn(|| {
            until("the lane records the readiness", || {
                fs::read_to_string(&log).is_ok_and(|log| log.contains("\"ready\""))
            });
            interrupt.record(libc::SIGTERM);
        });
        lane.supervise(&case, &mut entry, &start)
    });
    let mut supervised = supervised.unwrap_or_else(|error| panic!("the case starts: {error}"));
    let pid = supervised.pid();
    let _group = Group::new(pid);
    assert!(matches!(supervised.ended(), Ok(Ended::Stopped(_))));
    cue.give();
    until("the leader ends on its cue", || {
        held(pid).ok() == Some(Held::Ended(0))
    });
    let closed = lane.close(&case, &mut entry, &supervised, None, 30.0);
    assert!(closed.is_ok(), "{closed:?}");
    let ended = lane.end(&mut supervised, &mut entry);
    assert!(ended.is_ok(), "{ended:?}");
    let why = "the ready case had ended ahead of the close's SIGTERM";
    assert_eq!(lane.held(), [fenced(why)]);
    let root = place.scratch.0.to_str().expect("the scratch path is UTF-8");
    crate::hardware_run::sweep::tests::fenced_at(root, Some(why));
}

/// A custody notice that stands in the output of a case at its clean close is no clean
/// close. The case is ready, closes on SIGTERM and has written a custody notice to its
/// standard error: a line that ends with `custody stays held until the host is contained`,
/// as a thread of the case writes it that parks for good with the case's memory. The role
/// has no kill point, so the watch reads no output for a notice. A lane signal stops the
/// watch, the close sends SIGTERM, and the leader exits 0 inside its grace and leaves no
/// member. The close then reads the case's output, finds the notice and shows no clean
/// close. The ending step passes, and the fence stays with the notice as its cause. A sweep
/// of another episode that then asks admission is refused for the fence.
///
/// The case rejects a close that reads the output of a case for a notice at a kill point
/// alone: a case that a deadline or a lane signal stops then closes clean over its own
/// notice, and the ending step lifts its fence.
#[test]
fn a_custody_notice_in_the_output_of_a_case_that_closes_clean_leaves_the_host_held() {
    let place = Place::new("kill-noticed-clean");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let host = place.host(place.observer.as_os_str());
    let ready = role("owner", r#"{"ready": "READY"}"#);
    let mut lane = match Lane::new(&host, ready, &interrupt, System) {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made over the live table: {error}"),
    };
    let case = closing_case();
    let mut entry = entry();
    let script = "trap 'exit 0' TERM; \
                  echo 'kestrike: the stop of the port is not shown; custody stays held until \
                  the host is contained' >&2; \
                  echo READY; while :; do /usr/bin/sleep 0.05; done";
    let (argv, environ) = (shell(script), environ(&cue));
    let start = Start {
        argv: &argv,
        environ: &environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let log = place.observer.join("e1.jsonl");
    let supervised = thread::scope(|scope| {
        scope.spawn(|| {
            until("the lane records the readiness", || {
                fs::read_to_string(&log).is_ok_and(|log| log.contains("\"ready\""))
            });
            interrupt.record(libc::SIGTERM);
        });
        lane.supervise(&case, &mut entry, &start)
    });
    let mut supervised = supervised.unwrap_or_else(|error| panic!("the case starts: {error}"));
    let _group = Group::new(supervised.pid());
    assert!(matches!(supervised.ended(), Ok(Ended::Stopped(_))));
    let closed = lane.close(&case, &mut entry, &supervised, None, 30.0);
    assert!(closed.is_ok(), "{closed:?}");
    assert_eq!(member(&entry, "grace"), text("exited within grace"));
    let ended = lane.end(&mut supervised, &mut entry);
    assert!(ended.is_ok(), "{ended:?}");
    let why = "the case's output holds a custody notice behind the ready case's exit 0 inside \
               its grace";
    assert_eq!(lane.held(), [fenced(why)]);
    let root = place.scratch.0.to_str().expect("the scratch path is UTF-8");
    crate::hardware_run::sweep::tests::fenced_at(root, Some(why));
}

/// An older boot's file at the name of a start's fence does not refuse the start. The file
/// is the fence of a case of another boot under this process's number, which a reading of
/// the custody directory judges to hold nothing. The start takes it away, as an admission
/// removes it, and makes its own fence at the name: while the case runs, the file there
/// records the running boot and this case. Behind the case's own exit 0 the ending step
/// lifts the fence, and the lane holds no row.
///
/// The case rejects a start that refuses every file at its fence's name: a role whose
/// process number a role of an earlier boot had would never start on the host again.
#[test]
fn an_older_boot_s_file_at_the_fence_s_name_goes_and_the_start_makes_its_own() {
    let place = Place::new("kill-fence-older-boot");
    let own = std::process::id();
    let another = "ffffffff-0000-4000-8000-00000000beef";
    let older = format!(
        "{{\"boot\": \"{another}\", \"case\": \"the::earlier\", \"custody\": \"unknown: \
         the::earlier was starting when its supervisor ended\", \"episode\": \"e0\", \"pgid\": \
         null, \"profile\": \"host-pair\", \"role\": \"owner\", \"supervisor\": {own}}}\n"
    );
    fs::create_dir_all(&place.custody).expect("the custody directory is made");
    let at_the_name = place.custody.join(fence());
    fs::write(&at_the_name, &older).expect("the older boot's file is laid");
    let interrupt = Interrupt::new();
    let cue = Cue::new(place.scratch.0.join("cue"));
    let mut lane = live(&place, &interrupt);
    let script = r#"read line < "$CUE"; exit 0"#;
    let (argv, given) = (shell(script), environ(&cue));
    let start = Start {
        argv: &argv,
        environ: &given,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let (case, mut entry) = (the_case("20"), entry());
    let supervised = thread::scope(|scope| {
        scope.spawn(|| {
            let made = || {
                fs::read_to_string(&at_the_name).is_ok_and(|record| {
                    record.contains(BOOT) && record.contains("\"case\": \"the::case\"")
                })
            };
            until("the start makes its own fence at the name", made);
            cue.give();
        });
        lane.supervise(&case, &mut entry, &start)
    });
    let mut supervised = supervised.unwrap_or_else(|error| panic!("the case starts: {error}"));
    let _group = Group::new(supervised.pid());
    let clean = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert!(
        matches!(supervised.ended(), Ok(ended) if *ended == clean),
        "{:?}",
        supervised.ended()
    );
    let ended = lane.end(&mut supervised, &mut entry);
    assert!(ended.is_ok(), "{ended:?}");
    assert!(lane.held().is_empty(), "{:?}", lane.held());
    assert!(
        !place.markers().contains(&fence()),
        "the ending step lifts the fence: {:?}",
        place.markers()
    );
}
