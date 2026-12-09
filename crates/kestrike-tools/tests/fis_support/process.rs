use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Text, Value};
use regex::Regex;

use super::lane_shape::{BDF, approved_envelope, mappings_format};
use super::role::{FAILED, plant};
use super::role_aws::{get, object, string};
use super::{Scratch, VOLUME, hardware_manifest, operator, value};

pub(crate) const LIMIT: Duration = Duration::from_secs(120);

pub(crate) const OWN_LIMIT: Duration = Duration::from_secs(60);

const REAP: Duration = Duration::from_secs(30);

pub(crate) const PLATFORM: &str = "x86_64-nitro-ebs";

const HOST_CUSTODY: &str = "/var/tmp/kestrike-hardware-custody";

const MARKERS: [&str; 41] = [
    "done",
    "stopped",
    "flaked",
    "started",
    "status-samples",
    "listings",
    "alarmed",
    "describes",
    "starts",
    "start-tokens.log",
    "deletes",
    "creates",
    "create-tokens.log",
    "template-deleted",
    "gets-after-stop",
    "lane-deadline",
    "settled",
    "deleted-ids.log",
    "exit-case",
    "template-listings",
    "lane-saw-ended-after-status-samples",
    "armed-at-start",
    "stop-calls",
    "lane-holds-reservation",
    "start-tags.log",
    "gets",
    "armed-at-create",
    "armed-text",
    "armed-text-at-create",
    "page-tokens.log",
    "page-times.log",
    "lane-ran",
    "waiting-describe",
    "describe-phases.log",
    "describe-replies.log",
    "attempts.log",
    "launches.log",
    "stopped-ids.log",
    "describe-holds.log",
    "setup-ended",
    "lane-locks.log",
];

pub(crate) fn volume(changes: &[(&str, Value)]) -> Value {
    let disposable = Value::Array(vec![object(vec![
        ("Key", string("disposable")),
        ("Value", string("true")),
    ])]);
    let attachment = object(vec![
        ("InstanceId", string("i-1")),
        ("State", string("attached")),
    ]);
    let Value::Object(mut described) = object(vec![
        ("VolumeId", string(VOLUME)),
        ("VolumeType", string("gp3")),
        ("Tags", disposable),
        ("Attachments", Value::Array(vec![attachment])),
    ]) else {
        unreachable!("an object");
    };
    for (key, changed) in changes {
        described.insert(*key, changed.clone());
    }
    Value::Object(described)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Run<'a> {
    pub(crate) profile: Option<&'a str>,
    pub(crate) campaign: bool,
    pub(crate) manifest: Option<PathBuf>,
    pub(crate) keep_observer: bool,
    pub(crate) aws_seconds: Option<&'a str>,
    pub(crate) episode: Option<String>,
    pub(crate) keep_custody: bool,
    pub(crate) extra: Vec<OsString>,
    pub(crate) environ: Vec<(&'a str, Option<OsString>)>,
}

#[derive(Debug)]
pub(crate) struct Ran {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) section: Object,
}

impl Ran {
    pub(crate) fn out(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }

    pub(crate) fn text(&self, key: &str) -> String {
        match self.section.get(key) {
            Some(Value::String(text)) => text.to_string(),
            other => panic!("{key} is a string, not {other:?}: {}", self.out()),
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.section.get(key)
    }

    pub(crate) fn flag(&self, key: &str) -> bool {
        self.get(key).is_some_and(kestrike_tools::python::truthy)
    }
}

pub(crate) struct Running {
    child: Option<Child>,
    id: u32,
    stdout: Option<JoinHandle<Vec<u8>>>,
    stderr: Option<JoinHandle<Vec<u8>>>,
    shown: String,
}

/// `report` calls `waitid` for `id` with `options | WNOHANG` and returns the report's code and
/// status, or `None` while the child has nothing to report.
pub(crate) fn report(id: u32, options: libc::c_int) -> std::io::Result<Option<(i32, i32)>> {
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone; with
    // `WNOHANG` it leaves the process id 0 there while the child has nothing to report.
    let (found, pid, code, status) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(libc::P_PID, id, &mut info, options | libc::WNOHANG);
        (found, info.si_pid(), info.si_code, info.si_status())
    };
    if found != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((pid != 0).then_some((code, status)))
}

/// `terminal` returns `Some(ExitStatus)` for `CLD_EXITED`, `CLD_KILLED`, or `CLD_DUMPED`. A stop
/// or a trap gives `None`.
fn terminal(code: i32, status: i32) -> Option<ExitStatus> {
    use std::os::unix::process::ExitStatusExt;
    match code {
        libc::CLD_EXITED => Some(ExitStatus::from_raw((status & 0xff) << 8)),
        libc::CLD_KILLED => Some(ExitStatus::from_raw(status & 0x7f)),
        libc::CLD_DUMPED => Some(ExitStatus::from_raw((status & 0x7f) | 0x80)),
        _ => None,
    }
}

impl Running {
    pub(crate) fn pid(&self) -> u32 {
        self.id
    }

    /// `ended` leaves the child waitable and returns `false` for a trace stop.
    ///
    /// # Panics
    ///
    /// `ended` panics if `waitid` returns an error.
    pub(crate) fn ended(&self) -> bool {
        let seen = report(self.id, libc::WEXITED | libc::WNOWAIT)
            .unwrap_or_else(|error| panic!("{}: the look at its end: {error}", self.shown));
        seen.is_some_and(|(code, status)| terminal(code, status).is_some())
    }

    /// `kill` sends SIGKILL first to the group identified by `self.id`, then to the child by PID.
    /// It returns the group signal's result followed by the child signal's result, or `None` if
    /// `self.child` is `None` on entry. Before any signal, `kill` looks at the child with
    /// `WEXITED | WNOWAIT`; if that look fails, `kill` gives the child up and returns `None`.
    fn kill(&mut self) -> Option<Killed> {
        if report(self.id, libc::WEXITED | libc::WNOWAIT).is_err() {
            self.child = None;
        }
        let child = self.child.as_mut()?;
        let group = -libc::pid_t::try_from(self.id).expect("a process id fits");
        // SAFETY: `kill` takes both integer arguments by value. While `child` is held unreaped, the
        // child retains its PID, which `kill` uses as the process group ID.
        let killed = unsafe { libc::kill(group, libc::SIGKILL) };
        Some((killed, child.kill()))
    }

    /// `reaped_within` sleeps for 10 ms between polls. A poll can reap the child after `bound`.
    /// If a poll yields no terminal status and elapsed time exceeds `bound`, `reaped_within`
    /// returns `Ok(None)` and retains the child. A failed poll gives up the child and returns the
    /// error.
    fn reaped_within(&mut self, bound: Duration) -> std::io::Result<Option<ExitStatus>> {
        let begun = Instant::now();
        while self.child.is_some() {
            match report(self.id, libc::WEXITED) {
                Err(error) => {
                    self.child = None;
                    return Err(error);
                }
                Ok(Some((code, status))) => {
                    if let Some(ended) = terminal(code, status) {
                        self.child = None;
                        return Ok(Some(ended));
                    }
                }
                Ok(None) => {}
            }
            if begun.elapsed() > bound {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(None)
    }

    /// `end` sends SIGKILL to the group and the child, then polls for exit with [`REAP`] as the
    /// foreground timeout. If `reaped_within` returns `Ok(None)`, `end` moves the child to a
    /// thread that waits for it. If the thread fails to start, `end` leaves the child unreaped.
    /// `end` returns both signal results and the poll result, or `None`
    /// if `self.child` is `None` on entry. If the pre-signal child status check fails, `end` returns
    /// `None` before sending either signal or polling for exit.
    fn end(&mut self) -> Option<(Killed, std::io::Result<Option<ExitStatus>>)> {
        let killed = self.kill()?;
        let reaped = self.reaped_within(REAP);
        if let Some(mut child) = self.child.take() {
            // `Drop for Running` calls `end` during an unwind, where a second panic aborts the
            // test executable, so `end` ignores the thread creation error.
            let _ = thread::Builder::new().spawn(move || child.wait());
        }
        Some((killed, reaped))
    }

    /// Waits for the child and for the end of both streams, and returns the status with the two
    /// texts. Once the child exits, `wait` sends SIGKILL to its group so a group member that holds
    /// a stream open ends too.
    ///
    /// # Panics
    ///
    /// If a poll starts after `limit` elapses, `wait` attempts to kill the group and the child,
    /// and the panic names both kills and the reap. If the look ahead of those kills fails, the
    /// panic states that no signal was sent.
    pub(crate) fn wait(mut self, limit: Duration) -> (ExitStatus, String, String) {
        let begun = Instant::now();
        let group = -libc::pid_t::try_from(self.id).expect("a process id fits");
        let mut stopped = false;
        let finished = |reader: &Option<JoinHandle<Vec<u8>>>| {
            reader.as_ref().is_none_or(JoinHandle::is_finished)
        };
        loop {
            if begun.elapsed() >= limit {
                let Some((killed, reaped)) = self.end() else {
                    panic!(
                        "{} ran past {limit:?}; the look at its child failed, so no signal was sent",
                        self.shown
                    );
                };
                panic!(
                    "{} ran past {limit:?}; group and own kill {killed:?}, wait {reaped:?}",
                    self.shown
                );
            }
            if !stopped && self.ended() {
                // SAFETY: `kill` takes both integer arguments by value. The ended child is held
                // unreaped and retains its PID, which `kill` uses as the process group ID.
                unsafe { libc::kill(group, libc::SIGKILL) };
                stopped = true;
            }
            if stopped && finished(&self.stdout) && finished(&self.stderr) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let status = self
            .reaped_within(REAP)
            .expect("the child is waited for")
            .expect("the child that ended is reaped");
        let text = |reader: &mut Option<JoinHandle<Vec<u8>>>, stream: &str| {
            let bytes = reader
                .take()
                .expect("the reader stands until the wait ends")
                .join()
                .unwrap_or_else(|_| panic!("the reader of {stream} ends"));
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let (stdout, stderr) = (
            text(&mut self.stdout, "standard output"),
            text(&mut self.stderr, "standard error"),
        );
        (status, stdout, stderr)
    }
}

type Killed = (i32, std::io::Result<()>);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

pub(crate) fn spawn(command: Command) -> Running {
    spawn_with(command, drain)
}

fn drain(mut stream: Box<dyn Read + Send>) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).expect("the stream reads");
        bytes
    })
}

fn spawn_with(
    mut command: Command,
    mut start: impl FnMut(Box<dyn Read + Send>) -> JoinHandle<Vec<u8>>,
) -> Running {
    let shown = format!("{:?}", command.get_program());
    crate::restart::waitable().unwrap_or_else(|reason| panic!("{shown} is not started: {reason}"));
    // SAFETY: Between fork and exec, the child calls async-signal-safe `signal` and uses
    // `last_os_error()` to capture errno on `SIG_ERR`.
    unsafe {
        command.pre_exec(|| {
            if libc::signal(libc::SIGHUP, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("{shown} starts: {error}"));
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let mut running = Running {
        id: child.id(),
        child: Some(child),
        stdout: None,
        stderr: None,
        shown,
    };
    running.stdout = Some(start(Box::new(stdout.expect("piped"))));
    running.stderr = Some(start(Box::new(stderr.expect("piped"))));
    running
}

pub(crate) struct Fixture {
    pub(crate) scratch: Scratch,
    pub(crate) state: PathBuf,
    pub(crate) starts: PathBuf,
    pub(crate) bin: PathBuf,
    pub(crate) aws: PathBuf,
    pub(crate) lane: PathBuf,
    pub(crate) controller: PathBuf,
    pub(crate) hardware_manifest: PathBuf,
    pub(crate) operator: Value,
    pub(crate) loaded: Value,
    pub(crate) stand_in_python: bool,
    pub(crate) program: Option<Vec<OsString>>,
    host_custody_existed: bool,
}

fn shell_word(path: &Path) -> String {
    let word = Text::from_os(path.as_os_str());
    kestrike_tools::shell::join([&word]).to_string()
}

fn made(path: &Path) {
    fs::create_dir(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// The mappings file of a fixture: one NVMe device of the base contract's volume, in the format
/// the checkout's lane judges.
pub(crate) fn mappings_text() -> String {
    format!(
        "format={}\nnvme.volume={VOLUME}\nnvme.bdf={BDF}\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n",
        mappings_format()
    )
}

impl Fixture {
    pub(crate) fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let state = scratch.path().to_path_buf();
        let starts = state.join("roles");
        let bin = state.join("bin");
        made(&starts);
        made(&bin);
        let aws = plant(&state.join("aws"), "aws", &starts);
        let lane = plant(&state.join("lane"), "lane", &starts);
        let controller = plant(&state.join("controller"), "controller", &starts);
        plant(&bin.join("python3"), "python3", &starts);
        scratch.file("mappings", mappings_text().as_bytes());
        let mut hardware =
            value(&fs::read_to_string(hardware_manifest()).expect("the manifest reads"));
        if let Value::Object(top) = &mut hardware
            && let Some(Value::Object(rows)) = top.get_mut("platforms")
        {
            let names: Vec<Text> = rows.iter().map(|(name, _)| name.clone()).collect();
            for name in names {
                let Some(Value::Object(row)) = rows.get_mut(&name.to_string()) else {
                    panic!("a platform row is an object");
                };
                let machine = match row.get("machine") {
                    Some(Value::String(machine)) => machine.clone(),
                    other => panic!("a row names its machine, not {other:?}"),
                };
                row.insert("supported", Value::Bool(true));
                row.insert("envelope", approved_envelope(&machine));
            }
        }
        let hardware_manifest =
            scratch.file("hardware-profiles.json", json::line(&hardware).as_bytes());
        let fixture = Self {
            scratch,
            state,
            starts,
            bin,
            aws,
            lane,
            controller,
            hardware_manifest,
            operator: operator("2"),
            loaded: Value::Null,
            stand_in_python: true,
            program: None,
            host_custody_existed: Path::new(HOST_CUSTODY).exists(),
        };
        fixture.plan(
            Some(object(vec![("volumes", Value::Array(vec![volume(&[])]))])),
            Some(object(vec![(
                "observe",
                Value::Array(vec![string("timeout"), string("restored")]),
            )])),
        );
        fixture
    }

    pub(crate) fn aws_word(&self) -> String {
        shell_word(&self.aws)
    }

    pub(crate) fn lane_word(&self) -> String {
        shell_word(&self.lane)
    }

    pub(crate) fn at(&self, name: &str) -> PathBuf {
        self.state.join(name)
    }

    pub(crate) fn plan(&self, aws: Option<Value>, lane: Option<Value>) {
        if let Some(aws) = aws {
            fs::write(self.at("aws.json"), json::line(&aws)).expect("the aws plan is written");
        }
        if let Some(lane) = lane {
            fs::write(self.at("lane.json"), json::line(&lane)).expect("the lane plan is written");
        }
    }

    pub(crate) fn manifest(&mut self, changes: &[(&str, Value)]) -> PathBuf {
        let mut manifest = super::profiles();
        if let Value::Object(top) = &mut manifest
            && let Some(Value::Object(profiles)) = top.get_mut("profiles")
        {
            let names: Vec<Text> = profiles.iter().map(|(name, _)| name.clone()).collect();
            for name in names {
                if let Some(Value::Object(profile)) = profiles.get_mut(&name.to_string()) {
                    for (key, changed) in changes {
                        profile.insert(*key, changed.clone());
                    }
                }
            }
        }
        self.loaded = manifest.clone();
        let path = self.at("fis-profiles.json");
        fs::write(&path, json::line(&manifest)).expect("the profiles are written");
        path
    }

    pub(crate) fn write_operator(&self) {
        fs::write(self.at("operator.json"), json::line(&self.operator)).expect("the operator");
    }

    pub(crate) fn path_variable(&self) -> OsString {
        let host = std::env::var_os("PATH").unwrap_or_default();
        if !self.stand_in_python {
            return host;
        }
        let mut entries = vec![self.bin.clone()];
        entries.extend(std::env::split_paths(&host).filter(|_| !host.is_empty()));
        std::env::join_paths(entries)
            .unwrap_or_else(|error| panic!("{} is no PATH entry: {error}", self.bin.display()))
    }

    pub(crate) fn environ(
        &self,
        changes: &[(&str, Option<OsString>)],
    ) -> Vec<(OsString, OsString)> {
        let mut environ: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(name, _)| !name.to_string_lossy().starts_with("FIS_ROLE"))
            .collect();
        let mut set = |name: &str, value: Option<OsString>| {
            environ.retain(|(named, _)| named != name);
            if let Some(value) = value {
                environ.push((OsString::from(name), value));
            }
        };
        set("PATH", Some(self.path_variable()));
        set("KESTRIKE_HARDWARE_PLATFORM", Some(OsString::from(PLATFORM)));
        set("FAKE_STATE", Some(self.state.clone().into_os_string()));
        set(
            "KESTRIKE_MAPPINGS",
            Some(self.at("mappings").into_os_string()),
        );
        for (name, value) in changes {
            set(name, value.clone());
        }
        environ
    }

    pub(crate) fn own_environ(
        &self,
        changes: &[(&str, Option<OsString>)],
    ) -> Vec<(OsString, OsString)> {
        let mut environ = self.environ(changes);
        environ.retain(|(name, _)| name != "FAKE_STATE" && name != "KESTRIKE_MAPPINGS");
        environ
    }

    pub(crate) fn start(&self, args: &[OsString], environ: &[(OsString, OsString)]) -> Running {
        let mut command = match &self.program {
            Some(program) => {
                let mut command = Command::new(&program[0]);
                command.args(&program[1..]);
                command
            }
            None => Command::new(&self.controller),
        };
        command
            .args(args)
            .env_clear()
            .envs(environ.iter().map(|(name, value)| (name, value)));
        spawn(command)
    }

    pub(crate) fn argv(&self, run: &Run<'_>, manifest: &Path) -> Vec<OsString> {
        let path = |name: &str| self.at(name).into_os_string();
        let mut argv: Vec<OsString> = vec![
            OsString::from(if run.campaign { "campaign" } else { "episode" }),
            "--operator".into(),
            path("operator.json"),
            "--artifacts".into(),
            path("artifacts"),
            "--observer".into(),
            path("observer"),
            "--episode".into(),
            OsString::from(run.episode.clone().unwrap_or_else(|| "e1".to_owned())),
            "--aws".into(),
            self.aws_word().into(),
            "--lane".into(),
            self.lane_word().into(),
            "--poll".into(),
            "0.05".into(),
            "--manifest".into(),
            manifest.as_os_str().to_owned(),
            "--custody".into(),
            path("custody"),
            "--hardware-manifest".into(),
            self.hardware_manifest.clone().into_os_string(),
        ];
        if let Some(seconds) = run.aws_seconds {
            argv.push("--aws-seconds".into());
            argv.push(seconds.into());
        }
        argv.extend(run.extra.iter().cloned());
        argv.push(
            if run.campaign {
                "--profiles"
            } else {
                "--profile"
            }
            .into(),
        );
        argv.push(run.profile.unwrap_or("fis-read-latency").into());
        argv
    }

    pub(crate) fn run_episode(&mut self, run: Run<'_>) -> Ran {
        if !run.keep_observer {
            let _ = fs::remove_dir_all(self.at("observer"));
        }
        if !run.keep_custody {
            let _ = fs::remove_dir_all(self.at("custody"));
        }
        for marker in MARKERS {
            match fs::remove_file(self.at(marker)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("{marker}: {error}"),
            }
        }
        self.write_operator();
        let manifest = match &run.manifest {
            Some(manifest) => manifest.clone(),
            None => self.manifest(&[("duration_seconds", Value::Integer(1u64.into()))]),
        };
        let argv = self.argv(&run, &manifest);
        let environ = self.environ(&run.environ);
        self.finish(self.start(&argv, &environ).wait(LIMIT))
    }

    pub(crate) fn run_own(&self, args: &[&str]) -> Ran {
        let argv: Vec<OsString> = args.iter().map(OsString::from).collect();
        let environ = self.own_environ(&[]);
        self.finish(self.start(&argv, &environ).wait(OWN_LIMIT))
    }

    pub(crate) fn finish(&self, (status, stdout, stderr): (ExitStatus, String, String)) -> Ran {
        self.no_failed_role();
        let receipt = stderr
            .lines()
            .find_map(|line| line.strip_prefix("receipt: "))
            .map(PathBuf::from);
        let section = match receipt {
            Some(receipt) => {
                let read = value(&fs::read_to_string(&receipt).expect("the receipt reads"));
                match get(&read, "fis") {
                    Some(Value::Object(section)) => section.clone(),
                    other => panic!("the receipt holds its section, not {other:?}"),
                }
            }
            None => Object::new(),
        };
        Ran {
            code: status.code(),
            stdout,
            stderr,
            section,
        }
    }

    pub(crate) fn no_failed_role(&self) {
        let failed = self.starts.join(FAILED);
        if failed.exists() {
            panic!(
                "a stand-in failed: {}",
                fs::read_to_string(failed).unwrap_or_default()
            );
        }
    }

    fn log(&self, name: &str) -> String {
        let path = self.at(name);
        match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("{}: {error}", path.display()),
        }
    }

    pub(crate) fn logged(&self, name: &str) -> Vec<String> {
        self.log(name)
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    }

    pub(crate) fn calls(&self) -> Vec<String> {
        self.log("calls.log").lines().map(str::to_owned).collect()
    }

    pub(crate) fn clear_calls(&self) {
        let _ = fs::remove_file(self.at("calls.log"));
    }

    pub(crate) fn clear_requests(&self) {
        let _ = fs::remove_file(self.at("requests.log"));
    }

    pub(crate) fn count(&self, call: &str) -> usize {
        self.calls().iter().filter(|made| *made == call).count()
    }

    pub(crate) fn undocumented(&self) -> Vec<String> {
        self.log("requests.log")
            .lines()
            .filter(|request| !documented(request))
            .map(str::to_owned)
            .collect()
    }
}

fn documented(request: &str) -> bool {
    let words: Vec<&str> = request.split(' ').collect();
    if words.len() < 2 {
        return false;
    }
    let verb = format!("{} {}", words[0], words[1]);
    let shape = match verb.as_str() {
        "ec2 describe-volumes" | "ec2 describe-volume-status" => format!("--volume-ids {VOLUME}"),
        "fis create-experiment-template" => {
            r"--cli-input-json \{.*\} --client-token template-[0-9a-f]{32}".to_owned()
        }
        "fis start-experiment" => {
            r"--experiment-template-id EXT1 --client-token (start-[0-9a-f]{32}) --tags request=(start-[0-9a-f]{32})"
                .to_owned()
        }
        "fis get-experiment" | "fis stop-experiment" => "--id EXP[01]".to_owned(),
        "fis list-experiments" => {
            r"--experiment-template-id EXT1( --(next|starting)-token \S+)?".to_owned()
        }
        "fis list-experiment-templates" => String::new(),
        "fis delete-experiment-template" => "--id EXT1".to_owned(),
        _ => return false,
    };
    let space = if shape.is_empty() { "" } else { " " };
    let pattern = format!(
        r"^{}{space}{shape} --region \S+ --output json$",
        regex::escape(&verb)
    );
    let Some(found) = Regex::new(&pattern)
        .expect("the shape compiles")
        .captures(request)
    else {
        return false;
    };
    verb != "fis start-experiment"
        || found.get(1).map(|m| m.as_str()) == found.get(2).map(|m| m.as_str())
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if thread::panicking() {
            return;
        }
        assert_eq!(
            Path::new(HOST_CUSTODY).exists(),
            self.host_custody_existed,
            "a test touched the host's custody directory; pass --custody under the fake state"
        );
        self.no_failed_role();
        assert_eq!(
            self.undocumented(),
            Vec::<String>::new(),
            "the controller sent a request outside its documented ones"
        );
    }
}

/// `Decoy` keeps a sleeper in its own process group. On drop, `Decoy` calls `kill` and then
/// `wait`.
struct Decoy(Child);

impl Decoy {
    fn started() -> Self {
        let child = Command::new("/usr/bin/sleep")
            .arg("120")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the decoy starts");
        Self(child)
    }

    fn group(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.0.id()).expect("a process id fits")
    }
}

impl Drop for Decoy {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Returns the panic message from [`Running::wait`] with `Duration::ZERO`.
fn past_its_limit(running: Running) -> String {
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        running.wait(Duration::ZERO)
    }))
    .expect_err("a child past its limit fails the case");
    refused
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message")
        .clone()
}

fn killed_and_reaped() -> String {
    use std::os::unix::process::ExitStatusExt;
    format!("wait Ok(Some({:?}))", ExitStatus::from_raw(libc::SIGKILL))
}

/// When the child changes groups before exec, the signal to its original group fails with
/// `ESRCH`, and the signal to the child's PID kills it. The control child stays in its group,
/// which the group's signal reaches.
#[test]
fn a_child_that_left_its_group_is_killed_by_its_own_id_at_the_limit() {
    let decoy = Decoy::started();
    let other = decoy.group();
    for leaves in [true, false] {
        let mut command = Command::new("/usr/bin/sleep");
        command.arg("120");
        if leaves {
            // SAFETY: between fork and exec the child calls `setpgid` alone, which is
            // async-signal-safe, and `last_os_error()` reads `errno` alone.
            unsafe {
                command.pre_exec(move || {
                    if libc::setpgid(0, other) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let running = spawn(command);
        let message = past_its_limit(running);
        let group = if leaves { -1 } else { 0 };
        assert!(
            message.contains(&format!("group and own kill ({group}, Ok(()))")),
            "leaves {leaves}: the group's kill reaches a child that stayed in its group alone: {message}"
        );
        assert!(
            message.ends_with(&killed_and_reaped()),
            "leaves {leaves}: the child ended by SIGKILL and was reaped: {message}"
        );
    }
}

/// A child the test process traces stops at its exec, and `waitid` reports that stop with the
/// code `CLD_TRAPPED`. `Running::ended` returns `false` for that stop, and `Running::wait` kills
/// and reaps the child at its limit.
#[test]
fn a_child_stopped_under_trace_is_no_end_and_is_killed_at_the_limit() {
    let mut command = Command::new("/usr/bin/sleep");
    command.arg("120");
    // SAFETY: between fork and exec the child calls `try_trace_me` alone, whose calls are
    // async-signal-safe.
    unsafe {
        command.pre_exec(crate::restart::try_trace_me);
    }
    let running = spawn(command);
    let begun = Instant::now();
    loop {
        let seen = report(running.pid(), libc::WEXITED | libc::WNOWAIT).expect("the look reads");
        if seen.is_some_and(|(code, _)| code == libc::CLD_TRAPPED) {
            break;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "the traced child stops at its exec: {seen:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!running.ended(), "a stop under trace is no end");
    let message = past_its_limit(running);
    assert!(
        message.ends_with(&killed_and_reaped()),
        "the traced child ended by SIGKILL and was reaped: {message}"
    );
}

/// A test thread inherits its starter's signal mask, and so does the child it forks.
#[test]
fn a_traced_child_s_stop_is_reported_where_the_starter_blocks_sigtrap() {
    const CASE: &str =
        "fis_support::process::a_child_stopped_under_trace_is_no_end_and_is_killed_at_the_limit";
    crate::restart::without_token_under(CASE, &[], &["--block-signal=TRAP"]).succeeded();
}

/// The member joins the child's process group, which outlives the child's reaping. A SIGKILL sent
/// to that group ends the member.
#[test]
fn a_child_reaped_outside_the_fixture_gets_no_signal_at_its_look_or_its_drop() {
    let mut command = Command::new("/usr/bin/sleep");
    command.arg("120");
    let running = spawn(command);
    let group = libc::pid_t::try_from(running.pid()).expect("a process id fits");
    let mut member = Command::new("/usr/bin/sleep");
    member
        .arg("120")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: between fork and exec the child calls `setpgid`, which is async-signal-safe, and
    // `last_os_error()` reads `errno`.
    unsafe {
        member.pre_exec(move || {
            if libc::setpgid(0, group) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut member = Decoy(member.spawn().expect("the member starts"));
    // SAFETY: `group` is the id of this process's unreaped child, and `waitpid` takes a null
    // status pointer, which it leaves unwritten.
    let reaped = unsafe {
        libc::kill(group, libc::SIGKILL);
        libc::waitpid(group, std::ptr::null_mut(), 0)
    };
    assert_eq!(reaped, group, "{}", std::io::Error::last_os_error());
    let looked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| running.ended()));
    assert!(
        looked.is_err(),
        "the look at a child reaped elsewhere fails"
    );
    let message = past_its_limit(running);
    assert!(
        message.ends_with("the look at its child failed, so no signal was sent"),
        "{message}"
    );
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_millis(300) {
        assert!(
            matches!(member.0.try_wait(), Ok(None)),
            "the group's other member got no signal"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// A failed assertion can drop `Running` before the test calls `wait`. The test checks reaping
/// after `end()`. After `drop(running)`, the pipe reader observes EOF when the child's write end
/// closes.
#[test]
fn a_running_child_dropped_ahead_of_its_wait_is_killed_and_reaped() {
    use std::os::fd::AsRawFd;
    let sleeper = |writer: std::io::PipeWriter| {
        let held = writer.as_raw_fd();
        let mut command = Command::new("/usr/bin/sleep");
        command.arg("120");
        // SAFETY: between fork and exec the child calls async-signal-safe `dup2` on the pipe's
        // descriptor, which `writer` keeps open until the spawn returns.
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(held, 3) != 3 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let running = spawn(command);
        drop(writer);
        assert!(!running.ended(), "the child runs while the case holds it");
        running
    };
    let (_, writer) = std::io::pipe().expect("the pipe opens");
    let mut running = sleeper(writer);
    let (killed, reaped) = running.end().expect("the child is held");
    assert!(matches!(killed, (0, Ok(()))), "{killed:?}");
    assert_eq!(format!("wait {reaped:?}"), killed_and_reaped());
    assert!(running.child.is_none(), "the end reaped the child");
    assert!(running.end().is_none(), "a reaped child gets no signal");

    let (mut reader, writer) = std::io::pipe().expect("the pipe opens");
    let running = sleeper(writer);
    drop(running);
    let (done, ended) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut rest = Vec::new();
        let read = reader.read_to_end(&mut rest).map(|_| rest);
        let _ = done.send(read);
    });
    let rest = ended
        .recv_timeout(Duration::from_secs(60))
        .expect("the sleeper of 120 s ends within 60 s of the drop")
        .expect("the pipe reads its end");
    assert!(rest.is_empty());
}

#[test]
fn a_reader_start_that_panics_leaves_its_child_reaped() {
    for panics_at in [Some(0), Some(1), None] {
        let id = std::cell::Cell::new(0_u32);
        let calls = std::cell::Cell::new(0);
        let start = |mut stream: Box<dyn Read + Send>| {
            let call = calls.replace(calls.get() + 1);
            if call == 0 {
                let mut line = Vec::new();
                let mut byte = [0_u8];
                while stream.read_exact(&mut byte).is_ok() && byte[0] != b'\n' {
                    line.push(byte[0]);
                }
                let line = String::from_utf8(line).expect("the id is UTF-8");
                id.set(line.parse().expect("the child prints its id"));
            }
            assert_ne!(Some(call), panics_at, "the start of reader {call} fails");
            drain(stream)
        };
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "echo $$; exec /usr/bin/sleep 120"]);
        let started =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| spawn_with(command, start)));
        let gone = |id: u32| {
            let error = report(id, libc::WEXITED).expect_err("the child is reaped");
            assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
        };
        match (panics_at, started) {
            (Some(_), Err(_)) => gone(id.get()),
            (None, Ok(running)) => {
                let seen = report(running.pid(), libc::WEXITED | libc::WNOWAIT);
                assert!(
                    matches!(seen, Ok(None)),
                    "the control is waitable: {seen:?}"
                );
                drop(running);
                gone(id.get());
            }
            (call, started) => panic!("panic at {call:?}, start {:?}", started.is_ok()),
        }
    }
}
