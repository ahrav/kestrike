use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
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
use super::fis::{Fis, Stage};
use super::service::{Run, Seen};
use super::{hardware_manifest, tree, value};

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
}

impl Tapped<'_> {
    fn act(&mut self, verb: &str, when: When) {
        let count = self.counts.get(verb).copied().unwrap_or(0);
        let due: Vec<Act> = self
            .taps
            .iter()
            .filter(|tap| tap.verb == verb && tap.count == count && tap.when == when)
            .map(|tap| tap.act.clone())
            .collect();
        for act in due {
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

    fn clocks(&mut self) -> &mut Clock {
        self.stage.clocks()
    }

    fn start(&mut self, launch: &Launch<'_>) -> io::Result<Case> {
        self.stage.start(launch)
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
    pub(crate) marker_signal: Option<(usize, Signal)>,
    pub(crate) marker_writes: RefCell<usize>,
    pub(crate) marker_refused: bool,
    pub(crate) unlstat: Option<PathBuf>,
    pub(crate) refused_paths: Vec<PathBuf>,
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
            if self.marker_refused {
                return Err(io::Error::from_raw_os_error(libc::ENOSPC));
            }
        }
        if self
            .refused_paths
            .iter()
            .any(|refused| partial(refused) == path)
        {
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
}

#[derive(Debug)]
pub(crate) struct Closed {
    pub(crate) result: Result<(u8, Object), Stopped>,
    pub(crate) out: String,
    pub(crate) err: String,
    pub(crate) receipt: Option<Vec<u8>>,
    pub(crate) marker: Option<Vec<u8>>,
    pub(crate) marker_path: PathBuf,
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
        let receipt = value(std::str::from_utf8(bytes).expect("the receipt is UTF-8"));
        match super::member(&receipt, &["fis"]) {
            Value::Object(section) => section.clone(),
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

pub(crate) fn store() -> &'static Delivered {
    Box::leak(Box::new(Delivered::new()))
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
        let closing = run
            .closing
            .clone()
            .unwrap_or_else(|| Closing::of(&run.lane));
        self.close(closing);
        self.closed_unheld(run, taps, files)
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
            None => self.signals.unwrap_or_else(store),
        };
        let mut fis: Fis = self.fis(run.plan, run.lane);
        fis.signal = run.signal;
        let (_, service) = run.aws.service(self.plane.clock.clone());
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
        fs::write(&profiles, kestrike_tools::json::line(&self.profiles)).expect("the profiles");
        let operator = self.path("operator.json");
        fs::write(&operator, kestrike_tools::json::line(&self.contract)).expect("the contract");
        let hardware = self.hardware.clone().unwrap_or_else(hardware_manifest);
        let shown = |path: &Path| path.display().to_string();
        let aws_seconds = self.aws_seconds.to_string();
        let poll = self.poll.to_string();
        let (observer, artifacts, custody) = (
            shown(&self.path("observer")),
            shown(&self.path("artifacts")),
            shown(&self.path("custody")),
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
        let mut err = Vec::new();
        let mut tapped = Tapped {
            stage: Stage {
                plane: &mut self.plane,
                fis: &mut fis,
            },
            taps,
            counts: HashMap::new(),
            delivered,
            looked: Vec::new(),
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
        let receipt = fs::read(self.receipt_path()).ok();
        Campaigned {
            code,
            err: String::from_utf8(err).expect("the error lines are UTF-8"),
            calls: fis.calls(),
            receipt,
            marker: fs::read(self.marker()).ok(),
        }
    }

    pub(crate) fn closed_unheld(&mut self, run: Run, taps: Vec<Tap>, files: &impl Files) -> Closed {
        let _ = self.plane.clock.clone().patient();
        let delivered = match run.signal {
            Some((_, _, delivered)) => delivered,
            None => self.signals.unwrap_or_else(store),
        };
        let mut fis: Fis = self.fis(run.plan, run.lane);
        fis.signal = run.signal;
        let (seen, service) = run.aws.service(self.plane.clock.clone());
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
            self.path("custody").into_os_string(),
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
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut tapped = Tapped {
            stage: Stage {
                plane: &mut self.plane,
                fis: &mut fis,
            },
            taps,
            counts: HashMap::new(),
            delivered,
            looked: Vec::new(),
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
            let Value::Object(receipt) = section.receipt() else {
                unreachable!("a receipt is an object");
            };
            let Some(Value::Object(members)) = receipt.get("fis") else {
                unreachable!("a receipt holds its section");
            };
            (code, members.clone())
        });
        let looked = std::mem::take(&mut tapped.looked);
        let stray: Vec<_> = fs::read_dir(self.path("artifacts"))
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
                    .filter(|name| name.to_string_lossy().ends_with(".json.partial"))
                    .collect()
            })
            .unwrap_or_default();
        assert!(stray.is_empty(), "no partial receipt stays: {stray:?}");
        let receipt_path = self.receipt_path();
        let marker_path = self.marker();
        let closed = Closed {
            result,
            out: String::from_utf8(out).expect("the verdict line is UTF-8"),
            err: String::from_utf8(err).expect("the receipt's line is UTF-8"),
            receipt: fs::read(&receipt_path).ok(),
            marker: fs::read(&marker_path).ok(),
            marker_path,
            calls: fis.calls(),
            seen: seen.borrow().clone(),
            stopped: fis.sent("stop-experiment", "--id"),
            deleted: fis.sent("delete-experiment-template", "--id"),
            looked,
        };
        if closed.result.is_ok() && closed.receipt.is_some() {
            let sorted = |section: &Object| {
                kestrike_tools::json::indented(&Value::Object(section.clone()))
                    .expect("the section has a JSON form")
            };
            assert_eq!(
                sorted(&closed.written()),
                sorted(closed.section()),
                "the receipt on disk holds the section returned"
            );
        }
        closed
    }
}
