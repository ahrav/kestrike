//! `check verify` checks the saturation of `cell-samples` after one successful measure run.

use std::ffi::OsString;
use std::fs;
use std::io::{BufReader, Read as _};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::Duration;

use crate::building::{MEASURE_NAME, OUT, TOOLS_NAME};
use crate::custody::{self, Lock};
use crate::samples::{self, Saturation};

/// `verify` returns `UNKNOWN` when preparation, command execution, or sample processing returns an
/// error.
pub(crate) const UNKNOWN: u8 = 128;

const MEASURE: &str = "storage::device::spdk::hardware_tests::cell::measure::measure";

const PASSED: [&str; 4] = [
    "CAMPAIGN_PERF_DEVICE",
    "CAMPAIGN_PERF_VOLUME",
    "CAMPAIGN_PERF_WC_MANIFEST",
    "CAMPAIGN_PERF_STATE_ROOT",
];

pub(crate) const ALLOWANCES: [&str; 1] = ["KESTRIKE_ALLOW_NO_IOMMU"];

pub(crate) const GATE: &str = "device.lock";

pub(crate) const UNSTOPPED: &str = "cell-unstopped";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) bytes: u64,
    pub(crate) seed: u64,
    pub(crate) limit_s: u64,
}

impl Options {
    /// Reads `--bytes`, `--seed` and `--limit-s`, each once, each a whole number of decimal digits.
    pub(crate) fn parse(arguments: &[String]) -> Result<Self, String> {
        let mut found: [Option<u64>; 3] = [None; 3];
        let names = ["--bytes", "--seed", "--limit-s"];
        let mut rest = arguments.iter();
        while let Some(name) = rest.next() {
            let at = (names.iter().position(|known| known == name))
                .ok_or_else(|| format!("verify takes no argument {name:?}"))?;
            let value = rest.next().ok_or_else(|| format!("{name} takes a value"))?;
            let digits = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
            let number = (digits.then(|| value.parse::<u64>().ok()).flatten())
                .ok_or_else(|| format!("{name} takes a whole number, not {value:?}"))?;
            if found[at].replace(number).is_some() {
                return Err(format!("{name} stands twice"));
            }
        }
        match found {
            [Some(bytes), Some(seed), Some(limit_s)] => Ok(Self {
                bytes,
                seed,
                limit_s,
            }),
            _ => Err("verify takes --bytes, --seed and --limit-s".to_owned()),
        }
    }
}

pub(crate) fn verify(top: &Path, options: &Options) -> ExitCode {
    let run = match Run::prepare(top, options) {
        Ok(run) => run,
        Err(reason) => {
            eprintln!("check verify: {reason}");
            return ExitCode::from(UNKNOWN);
        }
    };
    let status = run.command().and_then(|mut command| {
        command
            .status()
            .map_err(|error| format!("{} cannot start: {error}", run.measure.display()))
    });
    let judged = status.and_then(|status| judged(&run.name, &run.state, status));
    match judged {
        Ok(counted) => {
            println!(
                "verify: run {}: the saturation's {} get rows hold {} hits and no error row",
                run.name, counted.gets, counted.hits
            );
            ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!("check verify: {reason}");
            ExitCode::from(UNKNOWN)
        }
    }
}

pub(crate) fn judged(name: &str, state: &Path, status: ExitStatus) -> Result<Saturation, String> {
    assert!(
        status.success(),
        "the measure run {name} exited {status}; its records stand in {}",
        state.display()
    );
    let samples = state.join("cell-samples");
    let counted = fs::File::open(&samples)
        .map_err(|error| samples::Fault::Read(error.to_string()))
        .and_then(|file| samples::saturation(BufReader::new(file)))
        .map_err(|fault| {
            format!(
                "the measure run {name} exited 0 and its outcome is unknown: {}: {fault}",
                samples.display()
            )
        })?;
    hold(name, &counted);
    Ok(counted)
}

pub(crate) fn hold(run: &str, counted: &Saturation) {
    assert!(
        counted.errors == 0,
        "the measure run {run}: {} of the saturation's {} get rows read error, the first at line {} of its \
         samples file",
        counted.errors,
        counted.gets,
        counted.first_error.unwrap_or_default()
    );
    assert!(
        counted.hits > 0,
        "the measure run {run}: the saturation's {} get rows hold no hit",
        counted.gets
    );
}

struct Run {
    name: String,
    measure: PathBuf,
    state: PathBuf,
    cell: Vec<(String, String)>,
    allowed: Vec<(String, OsString)>,
    gate: Lock,
}

impl Run {
    fn prepare(top: &Path, options: &Options) -> Result<Self, String> {
        let [device, volume, manifest, root] = PASSED
            .map(|name| std::env::var(name).map_err(|_| format!("{name} is unset or not UTF-8")));
        let (device, volume, manifest, root) = (device?, volume?, manifest?, root?);
        for (name, value) in [
            (PASSED[0], &device),
            (PASSED[2], &manifest),
            (PASSED[3], &root),
        ] {
            if !custody::plain(value) {
                return Err(format!(
                    "{name} is no absolute path in normal form: {value:?}"
                ));
            }
        }
        let root = PathBuf::from(root);
        if root.starts_with("/run") {
            return Err(format!("{} stands under /run", PASSED[3]));
        }
        custody::trusted(&root)?;
        pinned(Path::new("/sys/block"), &device, &volume)?;
        let regular = |path: PathBuf| match fs::symlink_metadata(&path) {
            Ok(found) if found.is_file() => Ok(path),
            Ok(_) => Err(format!("{} is no regular file", path.display())),
            Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
        };
        let measure = regular(top.join(OUT).join(MEASURE_NAME))?;
        let tools = regular(top.join(OUT).join(TOOLS_NAME))?;
        let workload = regular(top.join("campaign-perf/workload.json"))?;
        let shape = regular(top.join("campaign-perf/shape.json"))?;
        let commit = commit(top)?;
        let gate = Lock::take(&root.join(GATE), Duration::from_secs(options.limit_s))?;
        quarantined(&root, &boot()?)?;
        let name = name()?;
        let state = root.join(&name);
        let inputs = Inputs {
            name: &name,
            device: &device,
            manifest: &manifest,
            commit: &commit,
            state: &state,
            workload: &workload,
            tools: &tools,
            top,
            shape: &shape,
        };
        let cell = cell(&inputs, options)?;
        let made = |error: std::io::Error| {
            format!(
                "the state directory {} cannot be made: {error}",
                state.display()
            )
        };
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&state)
            .map_err(made)?;
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).map_err(made)?;
        fs::File::open(&root)
            .and_then(|root| root.sync_all())
            .map_err(made)?;
        let allowed = ALLOWANCES
            .iter()
            .filter_map(|name| Some(((*name).to_owned(), std::env::var_os(name)?)))
            .collect();
        Ok(Self {
            name,
            measure,
            state,
            cell,
            allowed,
            gate,
        })
    }

    fn command(&self) -> Result<Command, String> {
        let gate = (self.gate.descriptor())
            .map_err(|error| format!("{} cannot be held: {error}", self.gate.path.display()))?;
        Ok(measure_command(
            &self.measure,
            &self.cell,
            &self.allowed,
            std::env::vars_os().map(|(name, _)| name),
            Stdio::from(gate),
        ))
    }
}

pub(crate) struct Inputs<'a> {
    pub(crate) name: &'a str,
    pub(crate) device: &'a str,
    pub(crate) manifest: &'a str,
    pub(crate) commit: &'a str,
    pub(crate) state: &'a Path,
    pub(crate) workload: &'a Path,
    pub(crate) tools: &'a Path,
    pub(crate) top: &'a Path,
    pub(crate) shape: &'a Path,
}

pub(crate) fn cell(
    inputs: &Inputs<'_>,
    options: &Options,
) -> Result<Vec<(String, String)>, String> {
    let text = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{} is not UTF-8", path.display()))
    };
    let cell = [
        ("RUN", inputs.name.to_owned()),
        ("CYCLE", "1".to_owned()),
        ("DEVICE", inputs.device.to_owned()),
        ("BYTES", options.bytes.to_string()),
        ("STATE", text(inputs.state)?),
        ("LIMIT_S", options.limit_s.to_string()),
        ("WC_MANIFEST", inputs.manifest.to_owned()),
        ("WORKLOAD", text(inputs.workload)?),
        ("SEED", options.seed.to_string()),
        ("COMMIT", inputs.commit.to_owned()),
        ("TOOLS", text(inputs.tools)?),
        ("TOP", text(inputs.top)?),
        ("CLASS", "characterization".to_owned()),
        ("SHAPE", text(inputs.shape)?),
    ];
    Ok(cell
        .into_iter()
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value))
        .collect())
}

pub(crate) fn measure_command(
    measure: &Path,
    cell: &[(String, String)],
    allowed: &[(String, OsString)],
    inherited: impl Iterator<Item = OsString>,
    input: Stdio,
) -> Command {
    let mut command = Command::new(measure);
    command
        .args(["--ignored", "--exact", MEASURE, "--nocapture"])
        .stdin(input);
    for name in inherited {
        if name
            .to_str()
            .is_none_or(|name| name.starts_with("KESTRIKE_CELL_") || ALLOWANCES.contains(&name))
        {
            command.env_remove(name);
        }
    }
    command.envs(cell.iter().map(|(name, value)| (name, value)));
    command.envs(allowed.iter().map(|(name, value)| (name, value)));
    command
}

pub(crate) fn pinned(sys: &Path, device: &str, volume: &str) -> Result<(), String> {
    let name = (device.strip_prefix("/dev/"))
        .filter(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .ok_or_else(|| format!("{} is no /dev/<letters and digits>: {device:?}", PASSED[0]))?;
    let path = sys.join(name).join("device/serial");
    let mut text = String::new();
    fs::File::open(&path)
        .and_then(|file| file.take(4096).read_to_string(&mut text))
        .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    let serial = text
        .strip_suffix('\n')
        .unwrap_or(&text)
        .trim_end_matches(' ');
    if !volume.is_empty() && serial == volume {
        Ok(())
    } else {
        Err(format!(
            "{device} holds the volume {serial:?}, which {} names otherwise",
            PASSED[1]
        ))
    }
}

pub(crate) fn quarantined(root: &Path, boot: &str) -> Result<(), String> {
    let failed =
        |path: &Path, error: std::io::Error| format!("{} cannot be read: {error}", path.display());
    for entry in fs::read_dir(root).map_err(|error| failed(root, error))? {
        let entry = entry.map_err(|error| failed(root, error))?;
        let path = entry.path();
        if !entry
            .file_type()
            .map_err(|error| failed(&path, error))?
            .is_dir()
        {
            continue;
        }
        let mark = path.join(UNSTOPPED);
        let held = match fs::symlink_metadata(&mark) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(failed(&mark, error)),
            Ok(found) if found.is_file() => {
                let mut held = Vec::new();
                fs::File::open(&mark)
                    .and_then(|file| file.take(256).read_to_end(&mut held))
                    .map_err(|error| failed(&mark, error))?;
                held
            }
            Ok(_) => Vec::new(),
        };
        let stale = held != boot.as_bytes() && boot_id(&held) && boot_id(boot.as_bytes());
        if !stale {
            return Err(format!(
                "{} holds a stop left unproven in this boot, or no boot's id: reboot the host before the next bind",
                mark.display()
            ));
        }
    }
    Ok(())
}

fn boot_id(boot: &[u8]) -> bool {
    let hex = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    let placed = |(at, byte): (usize, &u8)| match at {
        8 | 13 | 18 | 23 => *byte == b'-',
        _ => hex(byte),
    };
    boot.len() == 36 && boot.iter().enumerate().all(placed)
}

fn boot() -> Result<String, String> {
    let path = "/proc/sys/kernel/random/boot_id";
    fs::read_to_string(path)
        .map(|text| text.trim().to_owned())
        .map_err(|error| format!("{path} cannot be read: {error}"))
}

fn commit(top: &Path) -> Result<String, String> {
    let parent = top.parent().unwrap_or(top);
    let output = Command::new("git")
        .arg("-C")
        .arg(top)
        .args(["rev-parse", "--show-toplevel", "HEAD^{commit}"])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_CEILING_DIRECTORIES", parent)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| format!("git cannot start: {error}"))?;
    let said = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = said.lines().collect();
    let resolved = fs::canonicalize(top).ok();
    match lines.as_slice() {
        [toplevel, id]
            if output.status.success()
                && resolved.as_deref() == Some(Path::new(toplevel))
                && id.len() == 40
                && id
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            Ok((*id).to_owned())
        }
        _ => Err(format!(
            "{} holds no commit of its own: git exited {}",
            top.display(),
            output.status
        )),
    }
}

fn name() -> Result<String, String> {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("the clock reads before 1970: {error}"))?;
    Ok(format!(
        "check-{}-{}-{:09}",
        std::process::id(),
        since.as_secs(),
        since.subsec_nanos()
    ))
}
