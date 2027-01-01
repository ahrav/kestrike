//! `check verify` checks the saturation of `cell-samples` after one successful measure run.

use std::ffi::OsString;
use std::fs;
use std::io::{BufReader, Read as _, Write};
use std::os::unix::fs::{
    DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _,
};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::Duration;

use crate::building::{MEASURE_NAME, OUT, TOOLS_NAME};
use crate::custody::{self, Lock};
use crate::inputs::{self, Kind, SHAPE, WORKLOAD};
use crate::record::{CLOCK, Launched, RECORD as CELL_RECORD, Record};
use crate::samples::{self, Saturation};
use crate::{json, sha256, system, tree};

/// `verify` exits `UNKNOWN` when preparation, command execution, sample processing, or a write of
/// one of its lines to standard output returns an error, or when [`unknown_end`] reports signal termination,
/// exit status 2, an exit status above 2, or exit status 1 with a record for the same launch that states exit status 0.
pub(crate) const UNKNOWN: u8 = 128;

pub(crate) const CACHE: &str = "vol-0";

pub(crate) const PASSED: [&str; 4] = [
    "CAMPAIGN_PERF_DEVICE",
    "CAMPAIGN_PERF_VOLUME",
    "CAMPAIGN_PERF_WC_MANIFEST",
    "CAMPAIGN_PERF_STATE_ROOT",
];

pub(crate) const BASE: &str = "CAMPAIGN_PERF_BASE_COMMIT";

pub(crate) const ALLOWANCES: [&str; 1] = ["KESTRIKE_ALLOW_NO_IOMMU"];

pub(crate) const GATE: &str = "device.lock";

pub(crate) const UNSTOPPED: &str = "cell-unstopped";

const TEXT_LIMIT: u64 = 1 << 20;

pub(crate) const RECORD: &str = "check-commit";

/// `verify` waits up to 120 seconds for `device.lock`.
pub(crate) const GATE_WAIT: Duration = Duration::from_secs(120);

pub(crate) const MAX_LIMIT_S: u64 = 604_800;

const AHEAD_OF_A_RUN: i32 = 2;

const REFUSED: i32 = 1;

pub(crate) fn gate_wait(limit_s: u64) -> Duration {
    GATE_WAIT.min(Duration::from_secs(limit_s))
}

const SAMPLES_BOUND: u64 = 8 << 30;

const RECORD_BOUND: u64 = 1 << 30;

pub(crate) const ROOM: u64 = SAMPLES_BOUND + RECORD_BOUND;

const DEVICE_DIR: &str = "/var/lib/kestrike-cell";

const STAGING: &str = "/var/lib/.kestrike-cell.staging.";

const RESERVED: [&str; 3] = ["/run", "/var/run", DEVICE_DIR];

const MAPPINGS: &str = "mappings";

const HANDOFF: &str = "cell-release";

const DISCARD: &str = "cell-discard";

const HEAD_BYTES: u64 = 4096;

const RECORD_BYTES: u64 = 65_535 * 34 + (1 << 20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) inputs: String,
    pub(crate) bytes: u64,
    pub(crate) seed: u64,
    pub(crate) limit_s: u64,
    pub(crate) whole: bool,
}

impl Options {
    pub(crate) fn compare(&self, kind: Kind) -> &'static str {
        kind.compare(self.whole)
    }

    pub(crate) fn parse(arguments: &[String]) -> Result<Self, String> {
        let mut found: [Option<u64>; 3] = [None; 3];
        let names = ["--bytes", "--seed", "--limit-s"];
        let (mut directory, mut whole) = (None, false);
        let mut rest = arguments.iter();
        while let Some(name) = rest.next() {
            if name == "--inputs" {
                let value = rest.next().ok_or("--inputs takes a value")?;
                inputs::directory(value).map_err(|refusal| format!("--inputs: {refusal}"))?;
                if directory.replace(value.clone()).is_some() {
                    return Err("--inputs stands twice".to_owned());
                }
                continue;
            }
            if name == "--compare" {
                match rest.next().map(String::as_str) {
                    Some("whole") if !whole => whole = true,
                    Some("whole") => return Err("--compare stands twice".to_owned()),
                    other => return Err(format!("--compare takes whole, not {other:?}")),
                }
                continue;
            }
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
        match (directory, found) {
            (_, [_, _, Some(limit_s)]) if !(1..=MAX_LIMIT_S).contains(&limit_s) => {
                Err(format!("--limit-s takes 1 to {MAX_LIMIT_S}, not {limit_s}"))
            }
            (Some(inputs), [Some(bytes), Some(seed), Some(limit_s)]) => Ok(Self {
                inputs,
                bytes,
                seed,
                limit_s,
                whole,
            }),
            _ => Err("verify takes --inputs, --bytes, --seed and --limit-s".to_owned()),
        }
    }
}

/// `verify` exits 0 when [`verified`] returns a count and [`UNKNOWN`] when [`Host::read`] or
/// [`verified`] returns an error. An assertion failure in [`judged`] propagates as a panic. A failed
/// write to standard output makes [`verified`] return an error, and a failed write to standard error
/// is ignored.
pub(crate) fn verify(top: &Path, options: &Options) -> ExitCode {
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr();
    ExitCode::from(match Host::read() {
        Ok(host) => status(top, options, &host, &mut out, &mut err),
        Err(reason) => unknown(&reason, &mut err),
    })
}

/// `status` returns the exit status of `verify` for `host`: 0 when [`verified`] returns a count and
/// [`UNKNOWN`] when it returns an error. On success, `out` receives both lines. On error, `status`
/// attempts to write the reason to `err`.
pub(crate) fn status(
    top: &Path,
    options: &Options,
    host: &Host,
    out: &mut impl Write,
    err: &mut impl Write,
) -> u8 {
    match verified(top, options, host, out) {
        Ok(_) => 0,
        Err(reason) => unknown(&reason, err),
    }
}

/// A diagnostic write failure leaves the exit status at [`UNKNOWN`].
fn unknown(reason: &str, err: &mut impl Write) -> u8 {
    let _ = writeln!(err, "check verify: {reason}");
    UNKNOWN
}

/// Flushing after the line returns a buffered writer's error from this call.
fn said(out: &mut impl Write, line: std::fmt::Arguments<'_>) -> Result<(), String> {
    writeln!(out, "{line}")
        .and_then(|()| out.flush())
        .map_err(|error| format!("standard output cannot be written: {error}"))
}

/// `verify` uses one `Host` for both run preparation and command construction.
pub(crate) struct Host {
    pub(crate) vars: Vec<(OsString, OsString)>,
    pub(crate) sys: PathBuf,
    pub(crate) boot: String,
    pub(crate) room: u64,
}

impl Host {
    pub(crate) fn read() -> Result<Self, String> {
        Ok(Self {
            vars: std::env::vars_os().collect(),
            sys: PathBuf::from("/sys/block"),
            boot: boot()?,
            room: ROOM,
        })
    }

    fn var(&self, name: &str) -> Option<&OsString> {
        (self.vars.iter())
            .find(|(known, _)| known == name)
            .map(|(_, value)| value)
    }

    pub(crate) fn gate<'a>(
        &'a self,
        root: &'a Path,
        device: &'a str,
        volume: &'a str,
        options: &Options,
        user: u32,
    ) -> Gate<'a> {
        Gate {
            root,
            sys: &self.sys,
            device,
            volume,
            wait: gate_wait(options.limit_s),
            boot: &self.boot,
            room: self.room,
            user,
        }
    }
}

pub(crate) fn verified(
    top: &Path,
    options: &Options,
    host: &Host,
    out: &mut impl Write,
) -> Result<Saturation, String> {
    let run = Run::prepare(top, options, host)?;
    said(
        out,
        format_args!(
            "verify: run {}: KESTRIKE_CELL_COMMIT {} is {}",
            run.launched.run,
            run.named.id(),
            run.named.said()
        ),
    )?;
    let status = (run.command(host)?.status())
        .map_err(|error| format!("{} cannot start: {error}", run.measure.display()))?;
    let counted = judged(&run.launched, &run.state, status)?;
    said(
        out,
        format_args!(
            "verify: run {}: the saturation's {} get rows hold {} hits and no error row",
            run.launched.run, counted.gets, counted.hits
        ),
    )?;
    Ok(counted)
}

pub(crate) fn judged(
    launched: &Launched,
    state: &Path,
    status: ExitStatus,
) -> Result<Saturation, String> {
    let name = &launched.run;
    if let Some(end) = unknown_end(launched, state, status) {
        return Err(format!(
            "the measure run {name} {end}, and its outcome is unknown; its records stand in {}",
            state.display()
        ));
    }
    assert!(
        status.success(),
        "the measure run {name} exited {status}; its records stand in {}",
        state.display()
    );
    let counted = bounded_text(&state.join(CELL_RECORD))
        .and_then(|text| recounted(launched, state, &text))
        .map_err(|fault| {
            format!("the measure run {name} exited 0 and its outcome is unknown: {fault}")
        })?;
    hold(name, &counted);
    Ok(counted)
}

/// `unknown_end` returns how the measure ended where `status` gives no verdict on the run: by a signal, with
/// exit [`AHEAD_OF_A_RUN`], with an exit above it unless the run's record of this launch states exit [`REFUSED`],
/// or with exit [`REFUSED`] while that record states exit 0. When [`REFUSED`] or an exit above [`AHEAD_OF_A_RUN`]
/// conflicts with a record of exit 0, [`hold`] checks samples accepted by [`recounted`] before `unknown_end` reports
/// the conflict.
fn unknown_end(launched: &Launched, state: &Path, status: ExitStatus) -> Option<String> {
    match status.code() {
        Some(0) => None,
        None => Some(format!("ended with {status}")),
        Some(AHEAD_OF_A_RUN) => Some(format!(
            "exited {AHEAD_OF_A_RUN}, its refusal ahead of a run"
        )),
        Some(code) => {
            let text = bounded_text(&state.join(CELL_RECORD)).unwrap_or_default();
            let stands = Record::of(&text, launched).is_ok();
            if stands && let Ok(counted) = recounted(launched, state, &text) {
                hold(&launched.run, &counted);
            }
            let refused = Record::exited(&text, launched, REFUSED.unsigned_abs().into());
            if stands {
                Some(format!("exited {status} over its record of exit 0"))
            } else if code == REFUSED || refused.is_ok() {
                None
            } else {
                Some(format!(
                    "exited {status}, a status that the measure names for no end"
                ))
            }
        }
    }
}

/// `recounted` counts the samples file of the bytes that the measure's judge read, by the digest in the run's record.
fn recounted(launched: &Launched, state: &Path, text: &str) -> Result<Saturation, String> {
    let (record, samples) = (state.join(CELL_RECORD), state.join("cell-samples"));
    let stated = |fault: String| format!("{}: {fault}", record.display());
    let record = Record::of(text, launched).map_err(stated)?;
    let named = |fault: String| format!("{}: {fault}", samples.display());
    let file = custody::regular(&samples).map_err(named)?;
    let mut reader = BufReader::new(sha256::Digested::new(file));
    let launch = (
        &*launched.run,
        launched.kind.word(),
        launched.seed,
        &*launched.workload_sha256,
    );
    let counted =
        samples::saturation(&mut reader, launch).map_err(|fault| named(fault.to_string()))?;
    match reader.into_inner().hex() == record.samples_sha256().map_err(stated)? {
        true => Ok(counted),
        false => Err(named("other bytes than the record states".to_owned())),
    }
}

pub(crate) fn hold(run: &str, counted: &Saturation) {
    assert!(
        counted.mismatched == 0,
        "the measure run {run}: {} get rows read mismatched, the first at line {} of its samples file",
        counted.mismatched,
        counted.first_mismatched.unwrap_or_default()
    );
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
    assert!(
        counted.hits == counted.gets,
        "the measure run {run}: {} of the saturation's {} get rows read refused or miss",
        counted.gets - counted.hits,
        counted.gets
    );
}

/// `verify` passes the selected Git object id to the measure as `KESTRIKE_CELL_COMMIT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    Base(String),
    Tree(String),
}

impl Named {
    pub(crate) fn of(top: &Path, base: Option<OsString>) -> Result<Self, String> {
        let Some(base) = base else {
            return tree::tree_id(top).map(Self::Tree);
        };
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        match base.into_string() {
            Ok(id) if id.len() == 40 && id.bytes().all(hex) => Ok(Self::Base(id)),
            Ok(id) => Err(format!(
                "{BASE} holds {id:?}, which is no commit id of 40 lowercase hexadecimal digits"
            )),
            Err(id) => Err(format!("{BASE} holds {id:?}, which is not UTF-8")),
        }
    }

    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Base(id) | Self::Tree(id) => id,
        }
    }

    pub(crate) fn said(&self) -> String {
        match self {
            Self::Base(_) => format!("the base commit {BASE} names"),
            Self::Tree(_) => "the Git tree id of the checkout's files".to_owned(),
        }
    }

    pub(crate) fn record(&self) -> String {
        let source = match self {
            Self::Base(_) => "base-commit",
            Self::Tree(_) => "tree",
        };
        format!("commit {}\nsource {source}\n", self.id())
    }
}

pub(crate) struct Contract {
    pub(crate) workload: PathBuf,
    pub(crate) shape: PathBuf,
    pub(crate) kind: Kind,
    pub(crate) workload_sha256: String,
    pub(crate) shape_sha256: String,
    pub(crate) named: Named,
}

pub(crate) fn contract(
    top: &Path,
    inputs: &str,
    base: Option<OsString>,
) -> Result<Contract, String> {
    let directory = inputs::placed(top, inputs)?;
    let workload = regular(directory.join(WORKLOAD))?;
    let shape = regular(directory.join(SHAPE))?;
    let text = bounded_text(&workload)?;
    let kind = json::parse(&text).and_then(|value| Kind::of(&value));
    Ok(Contract {
        kind: kind.map_err(|fault| format!("{}: {fault}", workload.display()))?,
        workload_sha256: sha256::hex(text.as_bytes()),
        shape_sha256: sha256::hex(bounded_text(&shape)?.as_bytes()),
        workload,
        shape,
        named: Named::of(top, base)?,
    })
}

/// `bounded_text` reads a regular file of at most [`TEXT_LIMIT`] bytes.
fn bounded_text(path: &Path) -> Result<String, String> {
    let named = |fault: String| format!("{}: {fault}", path.display());
    let found = fs::symlink_metadata(path).map_err(|error| named(error.to_string()))?;
    if !found.is_file() {
        return Err(named("it is no regular file".to_owned()));
    }
    let held = custody::read_held(path, &found, TEXT_LIMIT + 1)?;
    if held.len() as u64 > TEXT_LIMIT {
        return Err(named(format!("it passes {TEXT_LIMIT} bytes")));
    }
    String::from_utf8(held).map_err(|_| named("it is not UTF-8".to_owned()))
}

fn regular(path: PathBuf) -> Result<PathBuf, String> {
    match fs::symlink_metadata(&path) {
        Ok(found) if found.is_file() => Ok(path),
        Ok(_) => Err(format!("{} is no regular file", path.display())),
        Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
    }
}

struct Run {
    launched: Launched,
    measure: PathBuf,
    state: PathBuf,
    named: Named,
    cell: Vec<(String, String)>,
    allowed: Vec<(String, OsString)>,
    gate: Lock,
}

impl Run {
    fn prepare(top: &Path, options: &Options, host: &Host) -> Result<Self, String> {
        let [device, volume, manifest, root] = PASSED.map(|name| {
            (host.var(name).and_then(|value| value.to_str()))
                .map(str::to_owned)
                .ok_or_else(|| format!("{name} is unset or not UTF-8"))
        });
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
        placed(&root)?;
        custody::private(&root)?;
        node(&device)?;
        let measure = regular(top.join(OUT).join(MEASURE_NAME))?;
        let named = |fault: String| format!("{}: {fault}", measure.display());
        let published = custody::regular(&measure).map_err(named)?;
        let executable_sha256 = sha256::Digested::new(published).drained();
        let executable_sha256 =
            executable_sha256.map_err(|error| named(format!("it cannot be read: {error}")))?;
        let tools = regular(top.join(OUT).join(TOOLS_NAME))?;
        let contract = contract(top, &options.inputs, host.var(BASE).cloned())?;
        let user = custody::user()?;
        let gate = admitted(&host.gate(&root, &device, &volume, options, user))?;
        let name = name()?;
        let state = root.join(&name);
        let inputs = Inputs {
            name: &name,
            device: &device,
            volume: &volume,
            manifest: &manifest,
            commit: contract.named.id(),
            state: &state,
            workload: &contract.workload,
            tools: &tools,
            top,
            shape: &contract.shape,
            kind: contract.kind,
        };
        let cell = cell(&inputs, options)?;
        let held = made(&root, &state)?;
        recorded(&state, &held, &contract.named)?;
        let allowed = ALLOWANCES
            .iter()
            .filter_map(|name| Some(((*name).to_owned(), host.var(name)?.clone())))
            .collect();
        Ok(Self {
            launched: Launched {
                run: name,
                kind: contract.kind,
                seed: options.seed,
                workload_sha256: contract.workload_sha256,
                shape_sha256: contract.shape_sha256,
                compare: options.compare(contract.kind),
                executable_sha256,
            },
            measure,
            state,
            named: contract.named,
            cell,
            allowed,
            gate,
        })
    }

    fn command(&self, host: &Host) -> Result<Command, String> {
        let gate = (self.gate.descriptor())
            .map_err(|error| format!("{} cannot be held: {error}", self.gate.path.display()))?;
        Ok(measure_command(
            &self.measure,
            self.launched.kind,
            &self.cell,
            &self.allowed,
            host.vars.iter().map(|(name, _)| name.clone()),
            Stdio::from(gate),
        ))
    }
}

pub(crate) struct Inputs<'a> {
    pub(crate) name: &'a str,
    pub(crate) device: &'a str,
    pub(crate) volume: &'a str,
    pub(crate) manifest: &'a str,
    pub(crate) commit: &'a str,
    pub(crate) state: &'a Path,
    pub(crate) workload: &'a Path,
    pub(crate) tools: &'a Path,
    pub(crate) top: &'a Path,
    pub(crate) shape: &'a Path,
    pub(crate) kind: Kind,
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
        ("ADMITTED_SERIAL", inputs.volume.to_owned()),
        ("CLOCK", CLOCK.to_owned()),
        ("COMPARE", options.compare(inputs.kind).to_owned()),
    ];
    let local = match inputs.kind {
        Kind::Ebs => Vec::new(),
        Kind::Hdd if volume_id(inputs.volume) => vec![
            ("VOLUME", inputs.volume.to_owned()),
            ("KIND", inputs.kind.word().to_owned()),
        ],
        Kind::Nvme | Kind::Hdd => vec![
            ("VOLUME", CACHE.to_owned()),
            ("SERIAL", inputs.volume.to_owned()),
            ("KIND", inputs.kind.word().to_owned()),
        ],
    };
    Ok(cell
        .into_iter()
        .chain(local)
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value))
        .collect())
}

/// An `st1` volume's serial encodes its volume ID as `vol` followed by one or more ASCII hexadecimal digits.
fn volume_id(serial: &str) -> bool {
    let digits = serial.strip_prefix("vol").unwrap_or_default();
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) const fn measure_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Ebs => "measure",
        Kind::Nvme | Kind::Hdd => "kinds-measure",
    }
}

pub(crate) fn measure_command(
    measure: &Path,
    kind: Kind,
    cell: &[(String, String)],
    allowed: &[(String, OsString)],
    inherited: impl Iterator<Item = OsString>,
    input: Stdio,
) -> Command {
    let mut command = Command::new(measure);
    command.arg(measure_word(kind)).stdin(input);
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

pub(crate) struct Gate<'a> {
    pub(crate) root: &'a Path,
    pub(crate) sys: &'a Path,
    pub(crate) device: &'a str,
    pub(crate) volume: &'a str,
    pub(crate) wait: Duration,
    pub(crate) boot: &'a str,
    pub(crate) room: u64,
    pub(crate) user: u32,
}

/// `admitted` holds the gate lock across its checks and returns it to the caller on success.
pub(crate) fn admitted(gate: &Gate<'_>) -> Result<Lock, String> {
    let lock = Lock::take(&gate.root.join(GATE), gate.wait)?;
    quarantined(gate.root, gate.boot, gate.user)?;
    pinned(gate.sys, gate.device, gate.volume)?;
    room(gate.root, gate.room)?;
    Ok(lock)
}

pub(crate) fn placed(root: &Path) -> Result<(), String> {
    let staging = root.to_str().is_some_and(|text| text.starts_with(STAGING));
    let reserved = RESERVED.iter().any(|held| root.starts_with(held));
    if staging || reserved || Path::new(DEVICE_DIR).starts_with(root) {
        return Err(format!(
            "{} {} stands at or under /run, /var/run or the cell's device directory {DEVICE_DIR} or a \
             staging name of it, or holds that directory",
            PASSED[3],
            root.display()
        ));
    }
    Ok(())
}

pub(crate) fn node(device: &str) -> Result<&str, String> {
    (device.strip_prefix("/dev/"))
        .filter(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .ok_or_else(|| format!("{} is no /dev/<letters and digits>: {device:?}", PASSED[0]))
}

pub(crate) fn pinned(sys: &Path, device: &str, volume: &str) -> Result<(), String> {
    let path = sys.join(node(device)?).join("device/serial");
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

/// `quarantined` permits an optional regular file named [`GATE`] alongside run directories.
pub(crate) fn quarantined(root: &Path, boot: &str, user: u32) -> Result<(), String> {
    quarantined_by(root, boot, user, &mut |_| {})
}

pub(crate) fn quarantined_by(
    root: &Path,
    boot: &str,
    user: u32,
    ahead: &mut dyn FnMut(&Path),
) -> Result<(), String> {
    let failed =
        |path: &Path, error: std::io::Error| format!("{} cannot be read: {error}", path.display());
    for entry in fs::read_dir(root).map_err(|error| failed(root, error))? {
        let entry = entry.map_err(|error| failed(root, error))?;
        let path = entry.path();
        let found = fs::symlink_metadata(&path).map_err(|error| failed(&path, error))?;
        if found.is_file() && entry.file_name() == GATE {
            continue;
        }
        if !found.is_dir() {
            return Err(format!(
                "{} is no run directory: the state root holds run directories and {GATE} alone",
                path.display()
            ));
        }
        if ![0, user].contains(&found.uid()) || found.mode() & 0o022 != 0 {
            return Err(format!(
                "{} is no run directory that root or this user alone may change",
                path.display()
            ));
        }
        let mark = path.join(UNSTOPPED);
        if let Some(held) = held(&mark, HEAD_BYTES)?
            && !stale(&held, boot)
        {
            return Err(format!(
                "{} holds a stop left unproven in this boot, or no boot's id: reboot the host before the next bind; \
                 a mark that states no boot's id holds through the reboot, until the archive and removal of its run directory behind it",
                mark.display()
            ));
        }
        for record in bound(&path)? {
            ahead(&record);
            if let Some(held) = held(&record, RECORD_BYTES + 1)?
                && !stale(&boot_line(&held), boot)
            {
                return Err(format!(
                    "{} holds a bind of this boot, or of no boot, whose release is unproven: run the \
                     cell's pass that empties the state directory, or reboot the host, before the next bind; \
                     an entry that states no single boot's id holds through both, until a reboot and then \
                     the archive and removal of its run directory",
                    record.display()
                ));
            }
        }
    }
    Ok(())
}

/// Reading `mappings` again ensures the scan sees a record even if one rename moves it between `mappings` and `cell-discard` during the scan.
fn bound(run: &Path) -> Result<Vec<PathBuf>, String> {
    let handoff = run.join(HANDOFF);
    let mut records = vec![run.join(MAPPINGS), run.join(DISCARD), run.join(MAPPINGS)];
    match fs::symlink_metadata(&handoff) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(records),
        Err(error) => Err(format!("{} cannot be read: {error}", handoff.display())),
        Ok(found) if found.is_dir() => {
            records.push(handoff.join(MAPPINGS));
            Ok(records)
        }
        Ok(_) => Err(format!(
            "{} is no directory, as the cell's release handoff is",
            handoff.display()
        )),
    }
}

/// `held` returns `Ok(None)` for a missing entry and `Ok(Some(Vec::new()))` for a non-regular entry.
fn held(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
        Ok(found) if found.is_file() => custody::read_held(path, &found, limit).map(Some),
        Ok(_) => Ok(Some(Vec::new())),
    }
}

fn boot_line(record: &[u8]) -> Vec<u8> {
    let mut boots = record
        .split(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"boot="));
    match (boots.next(), boots.next()) {
        (Some(only), None) if record.len() as u64 <= RECORD_BYTES => only.to_vec(),
        _ => Vec::new(),
    }
}

fn stale(held: &[u8], boot: &str) -> bool {
    held != boot.as_bytes() && boot_id(held) && boot_id(boot.as_bytes())
}

pub(crate) fn room(root: &Path, need: u64) -> Result<(), String> {
    let free = system::available(root)
        .map_err(|error| format!("{} cannot be read: {error}", root.display()))?;
    if free >= need {
        Ok(())
    } else {
        Err(format!(
            "the file system of {} holds {free} free bytes, under the {need} of one run's records: \
             archive and remove run directories that hold no stop mark and no bind",
            root.display()
        ))
    }
}

/// Callers must pass a direct child of `root` as `state` for the `root` sync to persist the new
/// directory entry.
pub(crate) fn made(root: &Path, state: &Path) -> Result<fs::File, String> {
    let failed = |error: std::io::Error| {
        format!(
            "the state directory {} cannot be made: {error}",
            state.display()
        )
    };
    let parent = fs::File::open(root).map_err(failed)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(state)
        .map_err(failed)?;
    let opened = fs::File::open(state).map_err(failed)?;
    same(root, &parent)?;
    private_dir(state, &opened)?;
    parent.sync_all().map_err(failed)?;
    Ok(opened)
}

pub(crate) fn private_dir(path: &Path, opened: &fs::File) -> Result<(), String> {
    same(path, opened)?;
    opened
        .set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("{} cannot take mode 0700: {error}", path.display()))
}

fn same(path: &Path, opened: &fs::File) -> Result<(), String> {
    let held = opened
        .metadata()
        .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    let named = fs::symlink_metadata(path).ok();
    match named {
        Some(named) if named.is_dir() && (named.dev(), named.ino()) == (held.dev(), held.ino()) => {
            Ok(())
        }
        _ => Err(format!(
            "{} names another entry than the directory verify opened",
            path.display()
        )),
    }
}

pub(crate) fn recorded(state: &Path, held: &fs::File, named: &Named) -> Result<(), String> {
    let path = state.join(RECORD);
    let failed = |error: std::io::Error| format!("{} cannot be written: {error}", path.display());
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(failed)?;
    file.write_all(named.record().as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| held.sync_all())
        .map_err(failed)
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
