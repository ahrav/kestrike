use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use kestrike_tools::args::Parsed;
use kestrike_tools::fis_controller::{
    Invocation, Judged, Judgment, Launch, Seam, Stopped, check_manifest, check_operator, episode,
    read,
};
use kestrike_tools::host_stop::{Delivered, Disk, Files, Interrupted, Links, Record, Signal};
use kestrike_tools::json::{Object, Text, Value};

use super::case::Case;
use super::clock::Clock;
use super::ending::Closing;
use super::episode::Scene;
use super::fis::{Fis, Service, Stage};
use super::service::{Run, Seen};
use super::{delivered, hardware_manifest, tree, value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum When {
    Before,
    After,
}

#[derive(Clone, Debug)]
pub(crate) enum Act {
    Deliver(Signal),
    Panic,
    Look(PathBuf),
    Plant(PathBuf, PathBuf),
    Remove(PathBuf),
    Advance(f64),
}

#[derive(Clone, Debug)]
pub(crate) struct Tap {
    pub(crate) verb: &'static str,
    pub(crate) count: usize,
    pub(crate) when: When,
    pub(crate) act: Act,
}

impl Tap {
    pub(crate) fn signal(verb: &'static str, count: usize, when: When) -> Self {
        Self {
            verb,
            count,
            when,
            act: Act::Deliver(Signal::Terminate),
        }
    }

    pub(crate) fn on(verb: &'static str, count: usize, when: When, act: Act) -> Self {
        Self {
            verb,
            count,
            when,
            act,
        }
    }

    pub(crate) fn panic(verb: &'static str, count: usize) -> Self {
        Self {
            verb,
            count,
            when: When::Before,
            act: Act::Panic,
        }
    }
}

pub(crate) struct Tapped<'s> {
    stage: Stage<'s>,
    taps: Vec<Tap>,
    counts: HashMap<String, usize>,
    delivered: &'static Delivered,
    looked: Vec<Option<String>>,
    fired: Vec<bool>,
}

impl Tapped<'_> {
    fn act(&mut self, verb: &str, when: When) {
        let count = self.counts.get(verb).copied().unwrap_or(0);
        let mut due = Vec::new();
        for (at, tap) in self.taps.iter().enumerate() {
            if tap.verb == verb && tap.count == count && tap.when == when {
                due.push((at, tap.act.clone()));
            }
        }
        for (at, act) in due {
            self.fired[at] = true;
            match act {
                Act::Deliver(signal) => self.delivered.deliver(signal),
                Act::Panic => panic!("a planted panic at {verb} {count}"),
                Act::Look(path) => self.looked.push(fs::read_to_string(path).ok()),
                Act::Plant(link, target) => {
                    if let Some(directory) = link.parent() {
                        fs::create_dir_all(directory).expect("the link's directory is made");
                    }
                    std::os::unix::fs::symlink(target, link).expect("the link is planted");
                }
                Act::Remove(path) => fs::remove_file(path).expect("the entry is removed"),
                Act::Advance(seconds) => {
                    self.stage
                        .clocks()
                        .advance(Duration::from_secs_f64(seconds));
                }
            }
        }
    }
}

impl Seam for Tapped<'_> {
    type Clocks = Clock;
    type Case = Case;

    fn call(
        &mut self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        let verb = words[1].to_string_lossy().into_owned();
        *self.counts.entry(verb.clone()).or_insert(0) += 1;
        self.act(&verb, When::Before);
        let answer = self.stage.call(record, words, limit);
        self.act(&verb, When::After);
        answer
    }

    fn starts(&mut self, record: &mut Record<'_>, _: &[OsString]) -> Result<bool, Interrupted> {
        *self.counts.entry("call-start".to_owned()).or_insert(0) += 1;
        self.act("call-start", When::Before);
        record.read()?;
        self.act("call-start", When::After);
        Ok(true)
    }

    fn clocks(&mut self) -> &mut Clock {
        self.stage.clocks()
    }

    fn start(&mut self, launch: &Launch<'_>) -> io::Result<Case> {
        *self.counts.entry("lane-start".to_owned()).or_insert(0) += 1;
        self.act("lane-start", When::Before);
        let case = self.stage.start(launch);
        self.act("lane-start", When::After);
        case
    }

    fn close_log(&mut self, log: File) -> io::Result<()> {
        *self.counts.entry("lane-close".to_owned()).or_insert(0) += 1;
        self.act("lane-close", When::Before);
        let closed = self.stage.close_log(log);
        self.act("lane-close", When::After);
        closed
    }

    fn resolve(&mut self, path: &std::path::Path) -> io::Result<std::path::PathBuf> {
        self.stage.resolve(path)
    }

    fn judge(
        &mut self,
        record: &mut Record<'_>,
        judgment: &Judgment<'_>,
    ) -> Result<Judged, Interrupted> {
        self.stage.judge(record, judgment)
    }
}

#[derive(Default)]
pub(crate) struct Writes {
    pub(crate) receipt: PathBuf,
    pub(crate) marker: PathBuf,
    pub(crate) delivered: Option<&'static Delivered>,
    pub(crate) signals: Vec<(usize, Signal)>,
    pub(crate) refused: Vec<usize>,
    pub(crate) unsynced: Vec<usize>,
    pub(crate) unremovable_at: Option<usize>,
    pub(crate) barred: Cell<bool>,
    pub(crate) marker_signal: Option<(usize, Signal)>,
    pub(crate) marker_writes: RefCell<usize>,
    pub(crate) marker_refused: bool,
    pub(crate) marker_refused_at: Option<usize>,
    pub(crate) unlstat: Option<PathBuf>,
    pub(crate) unlstat_at: Option<usize>,
    pub(crate) lstats: Cell<usize>,
    pub(crate) refused_paths: Vec<PathBuf>,
    pub(crate) refusals: Rc<Cell<usize>>,
    pub(crate) log: RefCell<Vec<String>>,
    pub(crate) written: RefCell<usize>,
    pub(crate) last: RefCell<Option<PathBuf>>,
}

fn partial(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".partial");
    PathBuf::from(name)
}

fn named(file: &File) -> io::Result<PathBuf> {
    fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

impl Writes {
    pub(crate) fn receipt_writes(&self) -> usize {
        *self.written.borrow()
    }

    pub(crate) fn syncs_behind(&self, step: &str) -> usize {
        let log = self.log.borrow();
        let from = log
            .iter()
            .rposition(|logged| logged == step)
            .map_or(0, |at| at + 1);
        let directory = self.receipt.parent().expect("the receipt has a directory");
        let shown = format!("sync {}", directory.display());
        log[from..]
            .iter()
            .filter(|logged| **logged == shown)
            .count()
    }

    fn bar(&self) {
        let directory = self.receipt.parent().expect("the receipt has a directory");
        fs::set_permissions(directory, fs::Permissions::from_mode(0o555))
            .expect("the directory's mode is set");
        let probe = directory.join("probe");
        match File::create(&probe) {
            Ok(_) => fs::remove_file(&probe).expect("the probe is removed"),
            Err(_) => self.barred.set(true),
        }
    }

    pub(crate) fn unbar(&self) {
        let directory = self.receipt.parent().expect("the receipt has a directory");
        fs::set_permissions(directory, fs::Permissions::from_mode(0o755))
            .expect("the directory's mode is set");
    }

    fn deliver(&self, signal: Signal) {
        self.delivered
            .expect("a case that delivers a signal names its store")
            .deliver(signal);
    }
}

impl Files for Writes {
    fn fsync(&self, file: &File) -> io::Result<()> {
        let path = named(file)?;
        if path == partial(&self.receipt) {
            let write = {
                let mut written = self.written.borrow_mut();
                *written += 1;
                *written
            };
            self.log.borrow_mut().push(format!("receipt {write}"));
            *self.last.borrow_mut() = Some(self.receipt.clone());
            for (at, signal) in &self.signals {
                if *at == write {
                    self.deliver(*signal);
                }
            }
            if self.unremovable_at == Some(write) {
                self.bar();
            }
            if self.refused.contains(&write) {
                return Err(io::Error::from_raw_os_error(libc::ENOSPC));
            }
        } else if path == partial(&self.marker) {
            self.log.borrow_mut().push("marker".to_owned());
            let write = {
                let mut written = self.marker_writes.borrow_mut();
                *written += 1;
                *written
            };
            if let Some((at, signal)) = self.marker_signal
                && at == write
            {
                self.deliver(signal);
            }
            if self.marker_refused || self.marker_refused_at == Some(write) {
                return Err(io::Error::from_raw_os_error(libc::ENOSPC));
            }
        }
        if self
            .refused_paths
            .iter()
            .any(|refused| partial(refused) == path)
        {
            self.refusals.set(self.refusals.get() + 1);
            return Err(io::Error::from_raw_os_error(libc::ENOSPC));
        }
        file.sync_all()
    }

    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        let path = named(directory)?;
        self.log
            .borrow_mut()
            .push(format!("sync {}", path.display()));
        let behind = self.last.borrow_mut().take();
        if behind.as_deref() == Some(self.receipt.as_path())
            && self.receipt.parent() == Some(path.as_path())
            && self.unsynced.contains(&self.receipt_writes())
        {
            self.log.borrow_mut().push("refused".to_owned());
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        directory.sync_all()
    }

    fn lstat(&self, path: &Path) -> io::Result<fs::Metadata> {
        if self.unlstat.as_deref() == Some(path) {
            return Err(io::Error::from_raw_os_error(libc::EACCES));
        }
        if path == self.marker {
            self.lstats.set(self.lstats.get() + 1);
            if self.unlstat_at == Some(self.lstats.get()) {
                return Err(io::Error::from_raw_os_error(libc::EACCES));
            }
        }
        fs::symlink_metadata(path)
    }

    fn open_directory(&self, path: &Path, links: Links) -> io::Result<File> {
        Disk.open_directory(path, links)
    }
}

#[derive(Debug)]
pub(crate) struct Campaigned {
    pub(crate) code: u8,
    pub(crate) err: String,
    pub(crate) calls: Vec<String>,
    pub(crate) receipt: Option<Vec<u8>>,
    pub(crate) marker: Option<Vec<u8>>,
    pub(crate) waits: Vec<Option<Duration>>,
    pub(crate) signals: Vec<&'static str>,
    /// The count of writes that standard error refused.
    pub(crate) refusals: usize,
}

#[derive(Debug)]
pub(crate) struct Closed {
    pub(crate) result: Result<(u8, Object), Stopped>,
    pub(crate) out: String,
    pub(crate) err: String,
    pub(crate) receipt: Option<Vec<u8>>,
    pub(crate) marker: Option<Vec<u8>>,
    pub(crate) marker_path: PathBuf,
    pub(crate) receipt_path: PathBuf,
    pub(crate) calls: Vec<String>,
    pub(crate) seen: Seen,
    pub(crate) stopped: Vec<String>,
    pub(crate) deleted: Vec<String>,
    pub(crate) looked: Vec<Option<String>>,
}

impl Closed {
    pub(crate) fn code(&self) -> u8 {
        match &self.result {
            Ok((code, _)) => *code,
            Err(stopped) => panic!("the episode returns its code, not {stopped:?}"),
        }
    }

    pub(crate) fn section(&self) -> &Object {
        match &self.result {
            Ok((_, section)) => section,
            Err(stopped) => panic!("the episode returns its section, not {stopped:?}"),
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.section().get(key)
    }

    pub(crate) fn text(&self, key: &str) -> String {
        shown(self.get(key), key, self.section())
    }

    pub(crate) fn flag(&self, key: &str) -> bool {
        self.get(key) == Some(&Value::Bool(true))
    }

    pub(crate) fn written(&self) -> Object {
        let bytes = self.receipt.as_ref().expect("the receipt stands");
        let Value::Object(mut receipt) =
            value(std::str::from_utf8(bytes).expect("the receipt is UTF-8"))
        else {
            panic!("the receipt is an object");
        };
        match receipt.remove("fis") {
            Some(Value::Object(section)) => section,
            other => panic!("the receipt holds its section, not {other:?}"),
        }
    }

    pub(crate) fn written_text(&self, key: &str) -> String {
        let written = self.written();
        shown(written.get(key), key, &written)
    }

    pub(crate) fn marker_text(&self) -> String {
        let bytes = self.marker.as_ref().expect("the marker stands");
        let record = value(std::str::from_utf8(bytes).expect("the marker is UTF-8"));
        match super::member(&record, &["custody"]) {
            Value::String(custody) => custody.to_str().expect("UTF-8").to_owned(),
            other => panic!("the marker names its custody, not {other:?}"),
        }
    }

    pub(crate) fn marker_record(&self) -> Value {
        let bytes = self.marker.as_ref().expect("the marker stands");
        value(std::str::from_utf8(bytes).expect("the marker is UTF-8"))
    }

    pub(crate) fn count(&self, call: &str) -> usize {
        self.calls.iter().filter(|made| *made == call).count()
    }
}

fn shown(value: Option<&Value>, key: &str, section: &Object) -> String {
    match value {
        Some(Value::String(text)) => text.to_str().expect("UTF-8").to_owned(),
        other => panic!("{key} is a string, not {other:?}: {section:?}"),
    }
}

pub(crate) type Hook = Box<dyn FnMut(&str, &[OsString], Duration, &Seen) -> Option<Option<Value>>>;

#[derive(Default)]
pub(crate) struct Served {
    pub(crate) hook: Option<Hook>,
    pub(crate) lost: Option<&'static str>,
    pub(crate) unwritten: bool,
    pub(crate) stale: bool,
    pub(crate) out_broken: bool,
    pub(crate) err_broken: bool,
}

/// A stream that takes each write into `taken`, except that it refuses with `EPIPE` each write
/// whose bytes start with `refused` once it has taken `passes` such writes. An empty `refused`
/// matches every write, and `refusals` counts the refused writes. A formatted line reaches
/// `write` in pieces, starting with the literal prefix.
pub(crate) struct Refusing {
    pub(crate) refused: Option<&'static str>,
    pub(crate) passes: usize,
    pub(crate) refusals: usize,
    pub(crate) taken: Vec<u8>,
}

impl Refusing {
    pub(crate) fn of(refused: Option<&'static str>, passes: usize) -> Self {
        Self {
            refused,
            passes,
            refusals: 0,
            taken: Vec::new(),
        }
    }
}

impl io::Write for Refusing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self
            .refused
            .is_some_and(|refused| bytes.starts_with(refused.as_bytes()))
        {
            if self.passes == 0 {
                self.refusals += 1;
                return Err(io::Error::from_raw_os_error(libc::EPIPE));
            }
            self.passes -= 1;
        }
        self.taken.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The bytes of the regular file at `path`, a stand-in text for a directory or a link that stands
/// there, and none where no entry stands.
fn standing(path: &Path) -> Option<Vec<u8>> {
    let kind = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata.file_type(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => panic!("the entry at {} reads: {error}", path.display()),
    };
    if kind.is_symlink() {
        let target = fs::read_link(path).expect("the link reads");
        return Some(format!("<a link to {}>", target.display()).into_bytes());
    }
    if kind.is_dir() {
        return Some(b"<a directory>".to_vec());
    }
    Some(fs::read(path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display())))
}

/// The names of the final receipts under `directory`: `fis-*.json`, partials excluded.
fn finals(directory: &Path) -> Vec<OsString> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("the directory {} lists: {error}", directory.display()),
    };
    let mut names: Vec<OsString> = entries
        .map(|entry| entry.expect("the entry reads").file_name())
        .filter(|name| {
            let name = name.to_string_lossy();
            name.starts_with("fis-") && name.ends_with(".json")
        })
        .collect();
    names.sort();
    names
}

fn partials(directory: &Path) -> Vec<OsString> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("the directory {} lists: {error}", directory.display()),
    };
    entries
        .map(|entry| entry.expect("the entry reads").file_name())
        .filter(|name| name.to_string_lossy().ends_with(".json.partial"))
        .collect()
}

impl Scene {
    pub(crate) fn receipt_path(&self) -> PathBuf {
        let name = self.name.to_str().expect("UTF-8");
        self.path("artifacts")
            .join(format!("fis-{name}-{}.json", self.episode))
    }

    pub(crate) fn writes(&self, delivered: Option<&'static Delivered>) -> Writes {
        Writes {
            receipt: self.receipt_path(),
            marker: self.marker(),
            delivered,
            ..Writes::default()
        }
    }

    pub(crate) fn closed(&mut self, run: Run) -> Closed {
        self.closed_over(run, Vec::new(), &Disk)
    }

    pub(crate) fn closed_with(&mut self, run: Run, taps: Vec<Tap>) -> Closed {
        self.closed_over(run, taps, &Disk)
    }

    pub(crate) fn closed_over(&mut self, run: Run, taps: Vec<Tap>, files: &impl Files) -> Closed {
        self.served_over(run, taps, files, Served::default())
    }

    pub(crate) fn unwritten_over(
        &mut self,
        run: Run,
        taps: Vec<Tap>,
        files: &impl Files,
    ) -> Closed {
        let served = Served {
            unwritten: true,
            ..Served::default()
        };
        self.served_over(run, taps, files, served)
    }

    pub(crate) fn served_over(
        &mut self,
        run: Run,
        taps: Vec<Tap>,
        files: &impl Files,
        served: Served,
    ) -> Closed {
        let closing = run
            .closing
            .clone()
            .unwrap_or_else(|| Closing::of(&run.lane));
        self.close(closing);
        self.closed_served(run, taps, files, served)
    }

    pub(crate) fn campaigned(
        &mut self,
        run: Run,
        taps: Vec<Tap>,
        episode: &str,
        words: &[&str],
        out: &mut dyn std::io::Write,
    ) -> Campaigned {
        self.episode = episode.to_owned();
        self.reserves = true;
        let mut closing = run
            .closing
            .clone()
            .unwrap_or_else(|| Closing::of(&run.lane));
        closing.episode = Box::leak(episode.to_owned().into_boxed_str());
        self.close(closing);
        let _ = self.plane.clock.clone().patient();
        let delivered = match run.signal {
            Some((_, _, delivered)) => delivered,
            None => self.signals.unwrap_or_else(delivered),
        };
        let mut fis: Fis = self.fis(run.plan, run.lane);
        fis.signal = run.signal;
        let (_, service) = run.aws.service(self.plane.clock.clone(), self.receipt());
        fis.service = Some(service);
        for _ in 0..2 {
            self.plane.judges.answer(Judged::Reasons(Vec::new()));
        }
        fis.lane.before(&mut self.plane.clock.clone());
        let highest = self
            .events()
            .iter()
            .filter_map(|event| match super::member(event, &["ordinal"]) {
                Value::Integer(ordinal) => ordinal.to_string().parse::<u64>().ok(),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let now = self.plane.clock.now() as f64 / 1e9;
        self.ready_at(now + 0.01, highest + 1);
        let profiles = self.path("fis-profiles.json");
        let encoded = self
            .profiles_bytes
            .clone()
            .unwrap_or_else(|| kestrike_tools::json::line(&self.profiles).into_bytes());
        fs::write(&profiles, encoded).expect("the profiles");
        let operator = self.path("operator.json");
        fs::write(&operator, kestrike_tools::json::line(&self.contract)).expect("the contract");
        let hardware = self.hardware.clone().unwrap_or_else(hardware_manifest);
        let shown = |path: &Path| path.display().to_string();
        let aws_seconds = self.aws_seconds.to_string();
        let poll = self.poll.to_string();
        let (observer, artifacts, custody) = (
            shown(&self.path("observer")),
            shown(&self.path("artifacts")),
            shown(&self.custody()),
        );
        let mut args: Vec<std::ffi::OsString> = [
            words[0],
            "--operator",
            &shown(&operator),
            "--manifest",
            &shown(&profiles),
            "--artifacts",
            &artifacts,
            "--observer",
            &observer,
            "--custody",
            &custody,
            "--hardware-manifest",
            &shown(&hardware),
            "--episode",
            "e1",
            "--lane",
            &self.lane,
            "--aws-seconds",
            &aws_seconds,
            "--poll",
            &poll,
        ]
        .iter()
        .map(std::ffi::OsString::from)
        .collect();
        if self.unnamed {
            let at = args
                .iter()
                .position(|word| word == "--episode")
                .expect("the words name the episode");
            args.drain(at..at + 2);
        }
        args.extend(words[1..].iter().map(std::ffi::OsString::from));
        let mut environ = self.environ.clone();
        environ.push((
            std::ffi::OsString::from("KESTRIKE_HARDWARE_PLATFORM"),
            std::ffi::OsString::from("x86_64-nitro-ebs"),
        ));
        let command = match read(&tree(), &environ, &args) {
            Parsed::Run(command) => command,
            other => panic!("the command's words are read, not {other:?}"),
        };
        let mut err = Refusing::of(self.err_refused, self.err_passes);
        let fired = vec![false; taps.len()];
        let mut tapped = Tapped {
            stage: Stage {
                plane: &mut self.plane,
                fis: &mut fis,
            },
            taps,
            counts: HashMap::new(),
            delivered,
            looked: Vec::new(),
            fired,
        };
        let top = tree();
        let code = kestrike_tools::fis_controller::run(
            &mut tapped,
            &Disk,
            &top,
            &command,
            &environ,
            out,
            &mut err,
            delivered,
        );
        let receipt = standing(&self.receipt_path());
        let handle = self.handle.as_ref().expect("the scene holds its case");
        Campaigned {
            code,
            err: String::from_utf8(err.taken).expect("the error lines are UTF-8"),
            calls: fis.calls(),
            receipt,
            marker: standing(&self.marker()),
            refusals: err.refusals,
            waits: handle.waits(),
            signals: handle.signals(),
        }
    }

    pub(crate) fn closed_unheld(&mut self, run: Run, taps: Vec<Tap>, files: &impl Files) -> Closed {
        self.closed_served(run, taps, files, Served::default())
    }

    pub(crate) fn closed_served(
        &mut self,
        run: Run,
        taps: Vec<Tap>,
        files: &impl Files,
        served: Served,
    ) -> Closed {
        let _ = self.plane.clock.clone().patient();
        let delivered = match run.signal {
            Some((_, _, delivered)) => delivered,
            None => self.signals.unwrap_or_else(delivered),
        };
        let mut fis: Fis = self.fis(run.plan, run.lane);
        fis.signal = run.signal;
        let (seen, mut inner) = run.aws.service(self.plane.clock.clone(), self.receipt());
        let held = Rc::clone(&seen);
        let Served {
            mut hook,
            lost,
            unwritten,
            stale,
            out_broken,
            err_broken,
        } = served;
        let service: Service = Box::new(
            move |record: &mut Record<'_>, words: &[OsString], limit: Duration| {
                let verb = words[1].to_string_lossy().into_owned();
                if verb == "list-experiments" {
                    let at = words
                        .iter()
                        .position(|word| word == "--experiment-template-id");
                    assert_eq!(
                        at.and_then(|at| words.get(at + 1))
                            .map(|word| word.to_string_lossy().into_owned())
                            .as_deref(),
                        Some("EXT1"),
                        "a listing of the created template"
                    );
                }
                let looked = match hook.as_mut() {
                    Some(hook) => hook(&verb, words, limit, &held.borrow()),
                    None => None,
                };
                let answer = match looked {
                    Some(answer) => Some(answer),
                    None => inner(record, words, limit)?,
                };
                Ok(match answer {
                    Some(Some(_)) if lost == Some(verb.as_str()) => Some(None),
                    answer => answer,
                })
            },
        );
        fis.service = Some(service);
        for _ in 0..2 {
            self.plane.judges.answer(Judged::Reasons(Vec::new()));
        }
        fis.lane.before(&mut self.plane.clock.clone());
        let highest = self
            .events()
            .iter()
            .filter_map(|event| match super::member(event, &["ordinal"]) {
                Value::Integer(ordinal) => ordinal.to_string().parse::<u64>().ok(),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let now = self.plane.clock.now() as f64 / 1e9;
        self.ready_at(now + 0.01, highest + 1);
        let contract = check_operator(&self.contract).expect("the scene's contract is admitted");
        let (observer, artifacts, custody) = (
            self.path("observer").into_os_string(),
            self.path("artifacts").into_os_string(),
            self.custody().into_os_string(),
        );
        let hardware = self.hardware.clone().unwrap_or_else(hardware_manifest);
        let lane = Text::from(self.lane.as_str());
        let top = tree();
        let invocation = Invocation {
            episode: self.episode.as_ref(),
            observer: &observer,
            artifacts: &artifacts,
            custody: &custody,
            hardware_manifest: &hardware,
            lane: &lane,
            aws_seconds: self.aws_seconds,
            poll: self.poll,
            top: &top,
            environ: &self.environ,
            reservation: self.reservation.as_ref(),
            profiles_sha256: self.profiles_sha256.as_deref(),
        };
        let manifest = check_manifest(&self.profiles).expect("the scene's profiles are admitted");
        let mut out = Refusing::of(out_broken.then_some(""), 0);
        let mut err = Refusing::of(err_broken.then_some(""), 0);
        let mut expected = None;
        let fired = vec![false; taps.len()];
        let mut tapped = Tapped {
            stage: Stage {
                plane: &mut self.plane,
                fis: &mut fis,
            },
            taps,
            counts: HashMap::new(),
            delivered,
            looked: Vec::new(),
            fired,
        };
        let result = episode(
            &mut tapped,
            files,
            delivered,
            invocation,
            manifest,
            &self.name,
            &contract,
            &mut out,
            &mut err,
        )
        .map(|(code, section)| {
            let receipt = section.receipt();
            let mut text = kestrike_tools::json::indented(&receipt).unwrap_or_default();
            text.push('\n');
            expected = Some(text);
            let Value::Object(mut receipt) = receipt else {
                unreachable!("a receipt is an object");
            };
            let Some(Value::Object(members)) = receipt.remove("fis") else {
                unreachable!("a receipt holds its section");
            };
            (code, members)
        });
        let looked = std::mem::take(&mut tapped.looked);
        let unfired: Vec<&Tap> = tapped
            .taps
            .iter()
            .zip(&tapped.fired)
            .filter_map(|(tap, fired)| (!fired).then_some(tap))
            .collect();
        assert!(unfired.is_empty(), "each planted tap fires: {unfired:?}");
        let stray = partials(&self.path("artifacts"));
        assert!(
            stale || stray.is_empty(),
            "no partial receipt stays: {stray:?}"
        );
        let receipt_path = self.receipt_path();
        let marker_path = self.marker();
        let closed = Closed {
            result,
            out: String::from_utf8(out.taken).expect("the verdict line is UTF-8"),
            err: String::from_utf8(err.taken).expect("the receipt's line is UTF-8"),
            receipt: standing(&receipt_path),
            marker: standing(&marker_path),
            marker_path,
            receipt_path: receipt_path.clone(),
            calls: fis.calls(),
            seen: seen.borrow().clone(),
            stopped: fis.sent("stop-experiment", "--id"),
            deleted: fis.sent("delete-experiment-template", "--id"),
            looked,
        };
        if let Ok((_, section)) = &closed.result {
            for key in ["first_failure", "cleanup_failure"] {
                if let Some(Value::String(text)) = section.get(key) {
                    let text = text.to_string();
                    assert!(
                        !text.contains("panic: ") || text.contains("a planted panic"),
                        "{key}: a panic no row planted, from a fake: {text}"
                    );
                }
            }
        }
        if closed.result.is_ok() && !stale {
            let standing = finals(&self.path("artifacts"));
            let canonical = receipt_path
                .file_name()
                .expect("the receipt has a name")
                .to_owned();
            let expected_names = if unwritten {
                Vec::new()
            } else {
                vec![canonical]
            };
            assert_eq!(
                standing, expected_names,
                "one final receipt stands at its name, or none after a failed write"
            );
            if unwritten {
                assert!(
                    closed.receipt.is_none(),
                    "a receipt whose write failed stands at no name: {closed:?}"
                );
            } else {
                let bytes = closed
                    .receipt
                    .as_ref()
                    .expect("an episode that returns a code leaves its receipt");
                assert_eq!(
                    String::from_utf8_lossy(bytes),
                    expected.expect("the returned section has a JSON form"),
                    "the receipt's bytes are the returned section's, indented, and one line feed"
                );
            }
        }
        closed
    }
}
