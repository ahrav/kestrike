//! `check verify` checks the saturation of `cell-samples` after one successful measure run.

use std::fs;
use std::io::BufReader;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use crate::building::{NAMES, OUT};
use crate::samples::{self, Saturation};

const MEASURE: &str = "storage::device::spdk::hardware_tests::cell::measure::measure";

const PASSED: [&str; 3] = [
    "CAMPAIGN_PERF_DEVICE",
    "CAMPAIGN_PERF_WC_MANIFEST",
    "CAMPAIGN_PERF_STATE_ROOT",
];

pub(crate) const ALLOWANCES: [&str; 1] = ["KESTRIKE_ALLOW_NO_IOMMU"];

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
            return ExitCode::from(2);
        }
    };
    let status = match run.command().status() {
        Ok(status) => status,
        Err(error) => {
            eprintln!(
                "check verify: {} cannot start: {error}",
                run.measure.display()
            );
            return ExitCode::from(2);
        }
    };
    assert!(
        status.success(),
        "the measure run {} exited {status}; its records stand in {}",
        run.name,
        run.state.display()
    );
    let samples = run.state.join("cell-samples");
    let counted = fs::File::open(&samples)
        .map_err(|error| samples::Fault::Read(error.to_string()))
        .and_then(|file| samples::saturation(BufReader::new(file)));
    let counted = match counted {
        Ok(counted) => counted,
        Err(fault) => {
            eprintln!(
                "check verify: the measure run {} exited 0 and its outcome is unknown: {}: {fault}",
                run.name,
                samples.display()
            );
            return ExitCode::from(2);
        }
    };
    hold(&run.name, &counted);
    println!(
        "verify: run {}: the saturation's {} get rows hold {} hits and no error row",
        run.name, counted.gets, counted.hits
    );
    ExitCode::SUCCESS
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
    allowed: Vec<(String, std::ffi::OsString)>,
}

impl Run {
    fn prepare(top: &Path, options: &Options) -> Result<Self, String> {
        let [device, manifest, root] = PASSED.map(passed);
        let (device, manifest, root) = (device?, manifest?, root?);
        let regular = |path: PathBuf| match fs::symlink_metadata(&path) {
            Ok(found) if found.is_file() => Ok(path),
            Ok(_) => Err(format!("{} is no regular file", path.display())),
            Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
        };
        let measure = regular(top.join(OUT).join(NAMES[0]))?;
        let tools = regular(top.join(OUT).join(NAMES[1]))?;
        let workload = regular(top.join("campaign-perf/workload.json"))?;
        let shape = regular(top.join("campaign-perf/shape.json"))?;
        let commit = commit(top)?;
        let name = name()?;
        let state = PathBuf::from(&root).join(&name);
        let text = |path: &Path| {
            path.to_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{} is not UTF-8", path.display()))
        };
        let cell = vec![
            ("RUN", name.clone()),
            ("CYCLE", "1".to_owned()),
            ("DEVICE", device),
            ("BYTES", options.bytes.to_string()),
            ("STATE", text(&state)?),
            ("LIMIT_S", options.limit_s.to_string()),
            ("WC_MANIFEST", manifest),
            ("WORKLOAD", text(&workload)?),
            ("SEED", options.seed.to_string()),
            ("COMMIT", commit),
            ("TOOLS", text(&tools)?),
            ("TOP", text(top)?),
            ("CLASS", "characterization".to_owned()),
            ("SHAPE", text(&shape)?),
        ];
        let cell = cell
            .into_iter()
            .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value))
            .collect();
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
        })
    }

    fn command(&self) -> Command {
        measure_command(
            &self.measure,
            &self.cell,
            &self.allowed,
            std::env::vars_os().map(|(name, _)| name),
        )
    }
}

pub(crate) fn measure_command(
    measure: &Path,
    cell: &[(String, String)],
    allowed: &[(String, std::ffi::OsString)],
    inherited: impl Iterator<Item = std::ffi::OsString>,
) -> Command {
    let mut command = Command::new(measure);
    command
        .args(["--ignored", "--exact", MEASURE, "--nocapture"])
        .stdin(Stdio::null());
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

fn passed(name: &str) -> Result<String, String> {
    let value = std::env::var(name).map_err(|_| format!("{name} is unset or not UTF-8"))?;
    if Path::new(&value).is_absolute() {
        Ok(value)
    } else {
        Err(format!("{name} is no absolute path: {value:?}"))
    }
}

fn commit(top: &Path) -> Result<String, String> {
    let output = Command::new("git")
        .args(["-C"])
        .arg(top)
        .args(["rev-parse", "--verify", "HEAD^{commit}"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("git cannot start: {error}"))?;
    let said = String::from_utf8_lossy(&output.stdout);
    let id = said.strip_suffix('\n').unwrap_or_default();
    let hex = id.len() == 40
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if output.status.success() && hex {
        Ok(id.to_owned())
    } else {
        Err(format!(
            "the checkout's HEAD reads no commit: git exited {}",
            output.status
        ))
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
