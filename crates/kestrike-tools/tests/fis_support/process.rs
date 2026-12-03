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
    child: Child,
    stdout: JoinHandle<Vec<u8>>,
    stderr: JoinHandle<Vec<u8>>,
    shown: String,
}

impl Running {
    pub(crate) fn pid(&self) -> u32 {
        self.child.id()
    }

    fn reaped_within(&mut self, bound: Duration) -> std::io::Result<Option<ExitStatus>> {
        let begun = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(Some(status));
            }
            if begun.elapsed() > bound {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// `past` targets the unreaped child by PID with SIGKILL, then polls for exit using [`REAP`]
    /// as the timeout threshold. `past` panics with the supplied `group` value (`None` if `wait`
    /// attempted the group kill on an earlier iteration), the child kill result, and the reap
    /// result. Targeting the PID covers a child that has left its process group.
    fn past(&mut self, limit: Duration, group: Option<i32>) -> ! {
        let own = self.child.kill();
        let reaped = self.reaped_within(REAP);
        panic!(
            "{} ran past {limit:?}; group kill {group:?}, own kill {own:?}, wait {reaped:?}",
            self.shown
        );
    }

    pub(crate) fn wait(mut self, limit: Duration) -> (ExitStatus, String, String) {
        let begun = Instant::now();
        let group = -libc::pid_t::try_from(self.child.id()).expect("a process id fits");
        let mut stopped = false;
        loop {
            let over = begun.elapsed() > limit;
            if !stopped && (over || ended(self.child.id())) {
                // SAFETY: `kill` takes both integer arguments by value.
                let killed = unsafe { libc::kill(group, libc::SIGKILL) };
                stopped = true;
                if over {
                    self.past(limit, Some(killed));
                }
            }
            if stopped && self.stdout.is_finished() && self.stderr.is_finished() {
                break;
            }
            if over {
                self.past(limit, None);
            }
            thread::sleep(Duration::from_millis(10));
        }
        let status = self.child.wait().expect("the child is reaped");
        let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
        (
            status,
            text(
                self.stdout
                    .join()
                    .expect("the reader of standard output ends"),
            ),
            text(
                self.stderr
                    .join()
                    .expect("the reader of standard error ends"),
            ),
        )
    }
}

/// Whether the child `id`, which the caller holds unreaped, has ended. The look leaves the child
/// waitable, and a report that names the child with a code other than an exit, a kill or a dump
/// fails the case.
fn ended(id: u32) -> bool {
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone; with
    // `WNOHANG` it leaves the process id 0 there while the child runs, and `WNOWAIT` leaves the
    // child waitable for `Child::wait`.
    let (found, pid, code) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOWAIT | libc::WNOHANG;
        let found = libc::waitid(libc::P_PID, id, &mut info, options);
        (found, info.si_pid(), info.si_code)
    };
    assert_eq!(found, 0, "{}", std::io::Error::last_os_error());
    if pid == 0 {
        return false;
    }
    assert!(
        [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED].contains(&code),
        "the report of the child {id} holds the code {code}, which names no end"
    );
    true
}

pub(crate) fn spawn(mut command: Command) -> Running {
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
    let drain = |mut stream: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).expect("the stream reads");
            bytes
        })
    };
    let stdout = drain(Box::new(child.stdout.take().expect("piped")));
    let stderr = drain(Box::new(child.stderr.take().expect("piped")));
    Running {
        child,
        stdout,
        stderr,
        shown,
    }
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
        scratch.file(
            "mappings",
            format!(
                "format={}\nnvme.volume={VOLUME}\nnvme.bdf={BDF}\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n",
                mappings_format()
            )
            .as_bytes(),
        );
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

/// On timeout, `wait` targets the child by PID after the group kill attempt. A child that joined
/// the test process's group before exec survives the signal to its original group and receives
/// SIGKILL in [`Running::past`]. Control arm: a child that stayed in its group ends at the
/// signal to that group.
#[test]
fn a_child_that_left_its_group_is_killed_by_its_own_id_at_the_limit() {
    use std::os::unix::process::ExitStatusExt;
    let started = |leaves: bool| {
        let mut command = Command::new("/usr/bin/sleep");
        command.arg("120");
        if leaves {
            // SAFETY: between fork and exec the child calls `getppid`, `getpgid` and `setpgid`,
            // each async-signal-safe, and `last_os_error()` reads `errno` alone.
            unsafe {
                command.pre_exec(|| {
                    if libc::setpgid(0, libc::getpgid(libc::getppid())) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        spawn(command)
    };
    for leaves in [true, false] {
        let mut running = started(leaves);
        let own = libc::pid_t::try_from(running.pid()).expect("a process id fits");
        // SAFETY: `kill` takes both integers by value. `running` holds the child unreaped, so its
        // id names that child and the group it led at its start.
        let group = unsafe { libc::kill(-own, libc::SIGKILL) };
        assert_eq!(
            group == 0,
            !leaves,
            "the group's kill reaches a child that stayed in its group alone"
        );
        if leaves {
            assert!(
                matches!(running.child.try_wait(), Ok(None)),
                "the child that left its group outlives the group's kill"
            );
        }
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            running.past(Duration::ZERO, Some(group))
        }))
        .expect_err("a child past its limit fails the case");
        let message = refused
            .downcast_ref::<String>()
            .expect("the panic carries a formatted message");
        let killed = ExitStatus::from_raw(libc::SIGKILL);
        assert!(
            message.ends_with(&format!("wait Ok(Some({killed:?}))")),
            "the child ended by SIGKILL and was reaped: {message}"
        );
    }
}
