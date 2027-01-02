use std::ffi::OsString;
use std::io::Write;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::target::Target;
use super::{Error, name, runs, text};
use crate::record::{Hardware, HardwareClass, HardwareKind, HardwarePhase, Record};
use crate::store::Store;
use crate::sys;

const SCAN_REASON_BOUND: usize = 512;

const POLL: Duration = Duration::from_millis(10);

/// Each reap attempt gets at least five seconds: one after stdin closes
/// and, if the first times out, one after the SIGKILL attempt.
const UNRELEASED_FLOOR: Duration = Duration::from_secs(5);

/// Reaps a gate whose go byte was withheld and whose standard input is
/// closed. The gate has `bound` to end, then a SIGKILL attempt, whose
/// result is not kept, and `bound` again. `None` is a gate still
/// unreaped then, which the run records as held.
///
/// # Errors
///
/// `unreleased` returns each [`sys::reap_within`] error. If the first
/// [`sys::reap_within`] call returns `Ok(None)`, `unreleased` attempts
/// SIGKILL.
pub(super) fn unreleased(
    mut gate: std::process::Child,
    bound: Duration,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    let reaped = match sys::reap_within(&mut gate, bound, POLL) {
        Ok(None) => {
            let _ = gate.kill();
            sys::reap_within(&mut gate, bound, POLL)
        }
        reaped => reaped,
    };
    match &reaped {
        Ok(Some(_)) => {}
        Err(error) if sys::no_child(error) => {}
        Ok(None) | Err(_) => sys::retain(gate),
    }
    reaped
}

/// Waits for the end of `child` and returns its status, with whether a `SIGTERM` of this call went to it. The first
/// look that finds the child running sends that one `SIGTERM` where `signals` holds a stop, recorded ahead of this
/// call or during it, or where `wall` is past. A child that still runs `grace` later is returned with no status.
///
/// # Errors
///
/// `supervised` returns each error of the child's wait, of the read of `signals`, and of the `SIGTERM`. Where the
/// pause between two looks fails and a poll of `signals` in its place fails by another error than an interruption, it
/// tries to send the child `SIGTERM` unless a stop went out before, and returns the pause's error.
pub(super) fn supervised(
    child: &mut std::process::Child,
    signals: &sys::Signals,
    wall: Duration,
    grace: Duration,
) -> std::io::Result<(Option<std::process::ExitStatus>, bool)> {
    let began = Instant::now();
    let (mut stopped_at, mut stopped) = (None, false);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((Some(status), stopped));
        }
        let interrupted = signals.take()?.is_some();
        if stopped_at.is_none() && (interrupted || began.elapsed() >= wall) {
            stopped_at = Some(Instant::now());
            stopped = sys::terminate_child(child)?;
        }
        if stopped_at.is_some_and(|at: Instant| at.elapsed() >= grace) {
            return Ok((child.try_wait()?, stopped));
        }
        let left = match stopped_at {
            Some(at) => grace.saturating_sub(at.elapsed()),
            None => wall.saturating_sub(began.elapsed()),
        };
        let wait = POLL.min(left);
        if let Err(refused) = sys::pause(wait)
            && let Err(polled) = sys::PollSet::new(signals).poll(wait)
            && polled.kind() != std::io::ErrorKind::Interrupted
        {
            if stopped_at.is_none() {
                let _ = sys::terminate_child(child);
            }
            return Err(refused);
        }
    }
}

pub(super) fn overseen(
    mut child: std::process::Child,
    signals: &sys::Signals,
    wall: Duration,
    grace: Duration,
) -> std::io::Result<(Option<std::process::ExitStatus>, bool)> {
    let ended = supervised(&mut child, signals, wall, grace);
    if ended.is_err() {
        sys::retain(child);
    }
    ended
}

fn finish_reason(
    record: &Hardware,
    marker: &str,
    scan: &str,
    directory: &std::path::Path,
) -> Result<crate::record::Text, Error> {
    let word = |value: Option<u64>| value.map_or_else(|| "none".to_owned(), |n| n.to_string());
    text(&format!(
        "controller exit={}, signal={}, stopped={}, custody_marker={marker}, custody_scan={scan}; controller records under {}",
        word(record.exit),
        word(record.signal),
        record.stopped,
        directory.display()
    ))
}

fn argv(
    target: &Target,
    path: &std::path::Path,
    fleet_state: &std::path::Path,
) -> Result<Vec<OsString>, Error> {
    let mut argv: Vec<OsString> = Vec::new();
    let artifacts = path.join("artifacts");
    let observer = path.join("observer");
    let grace = target.grace.as_secs_f64().to_string();
    match target.kind {
        HardwareKind::Fleet => {
            let snapshot = path.join("episode-manifest.json");
            let state = fleet_state.to_path_buf();
            argv.extend([
                "bash".into(),
                target.lane.clone().into(),
                "hardware-lane".into(),
                "fleet".into(),
                "--episode-manifest".into(),
                snapshot.into(),
                "--manifest".into(),
                target.manifest.clone().into(),
                "--fis-manifest".into(),
                target.fis_manifest.clone().into(),
                "--state".into(),
                state.into(),
            ]);
        }
        HardwareKind::Episode => {
            argv.extend([
                "bash".into(),
                target.fis.clone().into(),
                "fis-controller".into(),
                "episode".into(),
                "--profile".into(),
                target.profile.clone().into(),
                "--operator".into(),
                target
                    .operator
                    .as_ref()
                    .expect("episode operator")
                    .clone()
                    .into(),
                "--manifest".into(),
                target.fis_manifest.clone().into(),
                "--hardware-manifest".into(),
                target.manifest.clone().into(),
                "--custody".into(),
                target
                    .custody
                    .as_ref()
                    .expect("episode custody")
                    .clone()
                    .into(),
                "--artifacts".into(),
                artifacts.into(),
                "--observer".into(),
                observer.into(),
                "--kill-grace-seconds".into(),
                grace.into(),
            ]);
            if target.lane_given {
                let lane = super::target::quoted_lane(&target.lane)?;
                argv.extend(["--lane".into(), lane.into()]);
            }
        }
        HardwareKind::Sweep => {
            argv.extend([
                "bash".into(),
                target.lane.clone().into(),
                "hardware-lane".into(),
                "sweep".into(),
                "--manifest".into(),
                target.manifest.clone().into(),
                "--platform".into(),
                target.platform.clone().into(),
                "--artifacts".into(),
                artifacts.into(),
                "--custody".into(),
                target
                    .custody
                    .as_ref()
                    .expect("sweep custody")
                    .clone()
                    .into(),
                "--cargo".into(),
                target.cargo.clone().into(),
                "--budget-seconds".into(),
                target.wall.as_secs_f64().to_string().into(),
            ]);
        }
    }
    Ok(argv)
}

pub(super) fn run(store: &Store, target: Target) -> Result<Hardware, Error> {
    text(
        store
            .path()
            .to_str()
            .ok_or_else(|| Error::Rejected("state path requires ASCII".into()))?,
    )?;
    let file_limit = sys::controller_file_limit()?;
    if target
        .fleet
        .as_ref()
        .is_some_and(|document| document.len() as u64 > file_limit)
    {
        return Err(Error::Rejected(
            "fleet document exceeds controller file-size limit".into(),
        ));
    }
    let (number, dir, path) = runs::allocate(store)?;
    let argv = argv(&target, &path, &store.path().join("fleet"))?;
    let mut record = Hardware {
        argv: argv
            .iter()
            .map(|value| {
                value
                    .to_str()
                    .ok_or_else(|| Error::Rejected("argv requires ASCII".into()))
                    .and_then(text)
            })
            .collect::<Result<_, _>>()?,
        class: None,
        custody_directory: target
            .custody
            .as_ref()
            .map(|p| text(p.to_str().expect("controller paths were validated")))
            .transpose()?,
        directory: text(
            path.to_str()
                .ok_or_else(|| Error::Rejected("state path requires ASCII".into()))?,
        )?,
        exit: None,
        kind: target.kind,
        number,
        phase: HardwarePhase::Intent,
        platform: text(&target.platform)?,
        profile: text(&target.profile)?,
        reason: text("admitted")?,
        signal: None,
        stopped: false,
    };
    let controller_records = if record.kind == HardwareKind::Fleet {
        store.path().join("fleet")
    } else {
        path.clone()
    };
    let mut terminal = record.clone();
    terminal.phase = HardwarePhase::Finished;
    terminal.class = Some(HardwareClass::Infrastructure);
    terminal.exit = Some(u64::MAX);
    terminal.signal = Some(u64::MAX);
    terminal.reason = if let Some(reason) = &target.gate {
        text(reason)?
    } else {
        finish_reason(
            &terminal,
            "not applicable",
            &"\\".repeat(SCAN_REASON_BOUND),
            &controller_records,
        )?
    };
    let terminal_bytes = terminal.encoded_len() as u64;
    if terminal_bytes > Hardware::BOUND || terminal_bytes > file_limit {
        return Err(Error::Rejected(
            "hardware terminal record exceeds byte bound".into(),
        ));
    }
    if let Some(document) = &target.fleet {
        store.create_once(&dir, &name("episode-manifest.json"), document)?;
    }
    if let Some(reason) = target.gate {
        record.phase = HardwarePhase::Finished;
        record.class = Some(HardwareClass::Gated);
        record.reason = text(&reason)?;
        runs::write(store, &dir, "finished", &record)?;
        return Ok(record);
    }
    let signals = sys::Signals::open()?;
    runs::write(store, &dir, "intent", &record)?;
    let mut command = sys::Passed::new(crate::store::canonical_host(std::path::Path::new(
        "/proc/self/exe",
    ))?);
    command
        .args([OsString::from("hardware-gate"), OsString::from("--")])
        .args(&argv)
        .stdin(Stdio::piped());
    command.stdout(
        store
            .launcher_output(&dir, &name("stdout"))?
            .ok_or_else(|| Error::Held("stdout already present".into()))?,
    );
    command.stderr(
        store
            .launcher_output(&dir, &name("stderr"))?
            .ok_or_else(|| Error::Held("stderr already present".into()))?,
    );
    if let Some(roles) = target.roles {
        command.env("KESTRIKE_HARDWARE_ROLES", roles);
    }
    command.env("KESTRIKE_HARDWARE_PLATFORM", record.platform.as_str());
    let working_directory = crate::store::absolute_host(std::path::Path::new("."))?;
    let mut child =
        sys::spawn_hardware(command, &working_directory).map_err(sys::Unstarted::retained)?;
    record.phase = HardwarePhase::Started;
    runs::write(store, &dir, "started", &record)?;
    let mut go = child.stdin.take().expect("gate stdin is piped");
    let interrupted = signals.take()?.is_some();
    let released = !interrupted && go.write_all(b"G").is_ok();
    drop(go);
    let status = if released {
        let (status, stopped) = overseen(child, &signals, target.wall, target.grace)?;
        record.stopped = stopped;
        status
    } else {
        record.stopped = interrupted;
        unreleased(child, target.grace.max(UNRELEASED_FLOOR))?
    };
    if let Some(status) = status {
        record.exit = status.code().map(|code| code as u64);
        record.signal = status.signal().map(|signal| signal as u64);
    }
    let (hold, marker, mut scan_reason) = match target
        .custody_pin
        .as_ref()
        .map(crate::store::hardware_markers)
    {
        Some(Ok(marker)) => (
            marker,
            if marker { "true" } else { "false" },
            "readable".to_owned(),
        ),
        Some(Err(error)) => (true, "unknown", error.to_string()),
        None => (false, "not applicable", "not applicable".to_owned()),
    };
    if scan_reason.len() > SCAN_REASON_BOUND {
        let mut bound = SCAN_REASON_BOUND;
        while !scan_reason.is_char_boundary(bound) {
            bound -= 1;
        }
        scan_reason.truncate(bound);
    }
    let class = classify(record.exit, record.signal, record.stopped, hold);
    record.phase = HardwarePhase::Finished;
    record.class = Some(class);
    record.reason = finish_reason(&record, marker, &scan_reason, &controller_records)?;
    if record.exit.is_some() || record.signal.is_some() {
        for file in ["stdout", "stderr"] {
            let output = store
                .open_file(&dir, &name(file))?
                .ok_or_else(|| Error::Held("controller log vanished".into()))?;
            store.sync_file(&dir, &output)?;
        }
    }
    runs::write(store, &dir, "finished", &record)?;
    Ok(record)
}

pub(super) fn classify(
    exit: Option<u64>,
    signal: Option<u64>,
    stopped: bool,
    marker: bool,
) -> HardwareClass {
    if exit.is_none() || signal.is_some() || exit == Some(4) || marker {
        HardwareClass::Held
    } else {
        match exit {
            Some(0) => HardwareClass::Completed,
            Some(1) => HardwareClass::Uncredited,
            Some(5) => HardwareClass::Interrupted,
            _ if stopped => HardwareClass::Interrupted,
            Some(2) => HardwareClass::Rejected,
            _ => HardwareClass::Infrastructure,
        }
    }
}

pub(crate) fn gate(args: &[OsString]) -> std::io::Result<std::convert::Infallible> {
    let (program, rest) = crate::custody::gate::released(args)?;
    sys::clear_parent_death()?;
    Err(Command::new(program).args(rest).stdin(Stdio::null()).exec())
}
