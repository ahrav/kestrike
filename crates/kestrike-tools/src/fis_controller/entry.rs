use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use super::bounds::{check_grace, check_profiles, episode_bound};
use super::close_out::episode;
use super::command::{Command, TOOL, Word, read_with_lane};
use super::episode::{Invocation, Stopped};
use super::error::{Error, Rejected};
use super::failure::{Failure, SystemError};
use super::operator::{Operator, check_operator};
use super::profiles::{Manifest, check_attachments, check_episode, check_manifest};
use super::seam::Seam;
use super::seconds::Seconds;
use super::section::read_closed;
use super::system::Real;
use super::whole::{make_directory, pure};
use crate::args::Parsed;
use crate::environ::{self, Environ};
use crate::fixtures::close;
use crate::hardware_host::{
    BOOT_ID, Clocks, CustodyError, Reservation, held_custody_strict, holding_custody, reserve_host,
};
use crate::hardware_lane::{self, HELD, INTERRUPTED, platform_refusal, read_manifest};
use crate::host_stop::{Delivered, Disk, Files};
use crate::host_stop_controller::os_error_class;
use crate::json::{self, Value};
use crate::python::{format_g, hexdigest, repr, say, truthy};
use crate::text::{Text, text};
use crate::tools::fis_controller::writable_and_searchable;

const UTF8_MARK: &[u8] = b"\xef\xbb\xbf";

#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Rejected(Text),
    Uncaught(Text),
    Output(String),
}

/// `entry` returns 120 where `out` returns an error for the help or its flush, or `err` for the
/// text of a refused command line or its flush, and the code of [`run`] for a command it reads.
pub fn entry(
    top: &Path,
    arguments: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
    delivered: &Delivered,
) -> u8 {
    entry_with_lane(top, arguments, environ, out, err, delivered, None)
}

/// `entry_with_lane` runs as [`entry`] and passes `lane` to [`read_with_lane`].
pub fn entry_with_lane(
    top: &Path,
    arguments: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
    delivered: &Delivered,
    lane: Option<Text>,
) -> u8 {
    let command = match read_with_lane(top, environ, arguments, lane) {
        Parsed::Run(command) => command,
        Parsed::Help(help) => {
            return written(
                out.write_all(help.as_bytes()).and_then(|()| out.flush()),
                0,
                err,
            );
        }
        Parsed::Refused { code, text } => {
            let refused = err.write_all(text.as_bytes()).and_then(|()| err.flush());
            return if refused.is_ok() { code } else { STREAM_FAILED };
        }
    };
    let mut seam = Real::new(&command.aws);
    run(
        &mut seam, &Disk, top, &command, environ, out, err, delivered,
    )
}

const STREAM_FAILED: u8 = 120;

/// Standard error of one run. `failed` stays true after `write` returns an error other than
/// `Interrupted`, or `write_all`, `write_fmt`, the flush `write_fmt` makes behind its line, or
/// `flush` returns any error.
struct Tracked<'a> {
    err: &'a mut dyn Write,
    failed: bool,
}

impl Write for Tracked<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let wrote = self.err.write(bytes);
        self.failed |= matches!(&wrote, Err(error) if error.kind() != io::ErrorKind::Interrupted);
        wrote
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let wrote = self.err.write_all(bytes);
        self.failed |= wrote.is_err();
        wrote
    }

    fn write_fmt(&mut self, line: fmt::Arguments<'_>) -> io::Result<()> {
        let wrote = self.err.write_fmt(line).and_then(|()| self.err.flush());
        self.failed |= wrote.is_err();
        wrote
    }

    fn flush(&mut self) -> io::Result<()> {
        let flushed = self.err.flush();
        self.failed |= flushed.is_err();
        flushed
    }
}

fn written(result: io::Result<()>, code: u8, err: &mut dyn Write) -> u8 {
    match result {
        Ok(()) => code,
        Err(error) => {
            let _ = writeln!(err, "{TOOL}: standard output: {error}");
            STREAM_FAILED
        }
    }
}

/// For each standard-error line, `run` calls `err.write_fmt` and calls `err.flush` only if
/// `err.write_fmt` succeeds, and returns 120 if either returns an error. The 120 replaces every
/// code, including 4 when the final marker write fails; the host can then lack a custody
/// marker.
///
/// `run` also returns 120 where `out` returns an error for a held host's line, for the line of
/// a rejected input or for the flush at its end. An error of `out` for a verdict's line, an
/// unrun line or the matrix line ends the run as rejected input.
#[allow(clippy::too_many_arguments)]
pub fn run<S: Seam>(
    seam: &mut S,
    files: &impl Files,
    top: &Path,
    command: &Command,
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
    delivered: &Delivered,
) -> u8 {
    let mut err = Tracked { err, failed: false };
    let err = &mut err;
    let code = match checked(seam, files, top, command, environ, out, err, delivered) {
        Ok(code) => written(out.flush(), code, err),
        Err(Ended::Rejected(classed)) => {
            let line = text!("rejected input: ", classed);
            let shown = written_line(out, &line).and_then(|()| out.flush());
            written(shown, 2, err)
        }
        Err(Ended::Output(error)) => {
            let _ = writeln!(err, "{TOOL}: standard output: {error}");
            STREAM_FAILED
        }
        Err(Ended::Uncaught(shown)) => {
            let _ = writeln!(err, "{TOOL}: {shown}");
            written(out.flush(), 1, err)
        }
    };
    if err.failed { STREAM_FAILED } else { code }
}

/// `written_line` writes `line` and a line feed in one write through [`say`] and makes no flush.
/// `say` escapes each code point of U+0000 to U+001F, U+007F to U+009F, U+2028 and U+2029 as
/// Python's `repr` does and writes each surrogate as `\udXXX`, the surrogate that stands for a
/// byte that is no UTF-8 among them, so the line is one line whatever a name, a path or a text in
/// it holds.
fn written_line(mut out: &mut dyn Write, line: &Text) -> io::Result<()> {
    say(&mut out, line)
}

fn rejected(rejected: Rejected) -> Ended {
    Ended::Rejected(text!("Rejected: ", rejected.sentence()))
}

fn sentence(sentence: Text) -> Ended {
    Ended::Rejected(text!("Rejected: ", sentence))
}

fn bound(error: Error) -> Ended {
    match error {
        Error::Rejected(refusal) => rejected(refusal),
        other => Ended::Uncaught(Text::from(other.to_string())),
    }
}

fn system(error: &io::Error, names: &[&Path]) -> Ended {
    classed_system(&SystemError::of(error, names))
}

/// The whole file at `path`, with `close` as its close. A failed open, read or close is the system
/// error that names `path`.
fn input(path: &Path, close: impl FnOnce(File) -> io::Result<()>) -> Result<Vec<u8>, Ended> {
    read_closed(path, close).map_err(|error| system(&error, &[path]))
}

fn classed_system(error: &SystemError) -> Ended {
    Ended::Rejected(Failure::System(error.clone()).classed())
}

fn stopped(stopped: Stopped) -> Ended {
    match stopped {
        Stopped::Rejected(refusal) => rejected(refusal),
        Stopped::Bound(error) => Ended::Uncaught(Text::from(error.to_string())),
        Stopped::Failed(
            failure @ (Failure::System(_) | Failure::Unreadable(_) | Failure::Value(_)),
        ) => Ended::Rejected(failure.classed()),
        Stopped::Failed(
            failure @ (Failure::Refused(_) | Failure::Overflow(_) | Failure::Interrupted(_)),
        ) => Ended::Uncaught(failure.classed()),
    }
}

/// The line of the custody directory `custody` for a campaign that has just run an episode,
/// where a file of the hardware lane there holds the host by the judgment of the campaign's
/// admission, and none where no such file holds. The read removes nothing: a lane that a
/// launcher started can still write there. It judges the files that a lane writes, by their
/// names: the fence of a start, the marker of a process group, of a dead supervisor, of a
/// kill and of a silent controller. The campaign's own marker is judged by the episode that
/// wrote it, and a custody directory that is also the directory of the receipts holds
/// files that are no markers. `named` is the directory as the command names it. A directory
/// that cannot be read gives the line of one that holds.
fn held_behind(custody: &Path, named: &OsStr) -> Option<Text> {
    let of_a_lane = |name: &Text| {
        let name = name.as_bytes();
        let stem = name.strip_suffix(b".json").unwrap_or(name);
        ["starting-", "supervisor-", "killed-", "controller-"]
            .iter()
            .any(|head| name.starts_with(head.as_bytes()))
            || (!stem.is_empty() && stem.iter().all(u8::is_ascii_digit))
    };
    match holding_custody(custody, Path::new("/proc"), Path::new(BOOT_ID)) {
        Ok(holding) => {
            let lines: Vec<Value> = holding
                .into_iter()
                .filter(|file| of_a_lane(&file.name))
                .map(|file| Value::String(file.line))
                .collect();
            if lines.is_empty() {
                return None;
            }
            let listed = Value::Array(lines);
            Some(text!(
                "custody held on this host behind the episode: ",
                repr(&listed),
                "; contain the groups and remove their markers under ",
                shown(named),
                " before any FIS profile runs here"
            ))
        }
        Err(error) => Some(text!(
            "custody is unknown on this host behind the episode: the custody directory ",
            shown(named),
            " could not be read: ",
            error.to_string()
        )),
    }
}

fn custody_failure(error: &CustodyError) -> Ended {
    let class = match error {
        CustodyError::Listing(cause)
        | CustodyError::Processes(cause)
        | CustodyError::Unread(_, cause) => cause.raw_os_error().map_or("OSError", os_error_class),
        CustodyError::Undecodable(_) => "UnicodeDecodeError",
        CustodyError::Number(_) => "ValueError",
    };
    Ended::Rejected(text!(class, ": ", error.to_string()))
}

fn decoded(bytes: &[u8]) -> Result<Value, Ended> {
    let skipped = if bytes.starts_with(UTF8_MARK) { 3 } else { 0 };
    parsed(utf8(&bytes[skipped..])?)
}

/// [`parsed`] counts the outermost array or object as depth 1 and ends the run with an uncaught
/// `RecursionError` at depth [`NESTING`].
const NESTING: usize = 992;

/// The offset of the first `[` or `{` in `text` that opens depth [`NESTING`]. Only delimiters
/// outside strings affect the depth.
fn nested(text: &[u8]) -> Option<usize> {
    let (mut open, mut quoted, mut escaped) = (0usize, false, false);
    for (at, byte) in text.iter().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b'[' | b'{' if !quoted => {
                open += 1;
                if open == NESTING {
                    return Some(at);
                }
            }
            b']' | b'}' if !quoted => open = open.saturating_sub(1),
            _ => {}
        }
    }
    None
}

/// If nesting reaches [`NESTING`] before the first JSON error, `parsed` returns the
/// `RecursionError`.
fn parsed(text: &str) -> Result<Value, Ended> {
    let parsed = json::parse(text);
    let read = parsed
        .as_ref()
        .map_or_else(json::Error::offset, |_| text.len());
    if let Some(at) = nested(&text.as_bytes()[..read]) {
        let reason = format!("an array or an object is nested {NESTING} deep at byte {at}");
        return Err(Ended::Uncaught(text!("RecursionError: ", reason)));
    }
    parsed.map_err(|error| Ended::Rejected(text!("JSONDecodeError: ", error.to_string())))
}

fn utf8(bytes: &[u8]) -> Result<&str, Ended> {
    std::str::from_utf8(bytes)
        .map_err(|error| Ended::Rejected(text!("UnicodeDecodeError: ", error.to_string())))
}

fn shown(path: &OsStr) -> Text {
    Text::from_os(path)
}

#[allow(clippy::too_many_arguments)]
fn checked<S: Seam>(
    seam: &mut S,
    files: &impl Files,
    top: &Path,
    command: &Command,
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
    delivered: &Delivered,
) -> Result<u8, Ended> {
    let episode_name = command.episode.clone().unwrap_or_else(|| {
        let nanoseconds = seam.clocks().wall() * 1e9;
        text!(
            "fis-",
            std::process::id().to_string(),
            "-",
            format!("{nanoseconds:.0}")
        )
    });
    let manifest_path = pure(Path::new(&command.manifest));
    let manifest_bytes = input(&manifest_path, close)?;
    let document = decoded(&manifest_bytes)?;
    let profiles_sha256 = hexdigest(&manifest_bytes);
    let operator_path = pure(Path::new(&command.operator));
    let operator_bytes = input(&operator_path, close)?;
    let operator_document = parsed(utf8(&operator_bytes)?)?;
    let operator = check_operator(&operator_document).map_err(rejected)?;
    let manifest = check_manifest(&document).map_err(rejected)?;
    check_episode(&episode_name, &manifest).map_err(rejected)?;
    let hardware_manifest = pure(Path::new(&command.hardware_manifest));
    let platforms = read_manifest(&hardware_manifest).map_err(|error| {
        let reason = match error {
            hardware_lane::Error::System(cause) => {
                SystemError::of(&cause, &[&hardware_manifest]).to_string()
            }
            other => other.to_string(),
        };
        sentence(text!(
            "the hardware manifest ",
            shown(&command.hardware_manifest),
            " is unusable: ",
            reason
        ))
    })?;
    let row = environ::get(environ, "KESTRIKE_HARDWARE_PLATFORM").map(|row| Text::from_os(row));
    if row
        .as_ref()
        .is_none_or(|row| platforms.get_text(row).is_none())
    {
        let refusal = platform_refusal(row.as_ref(), "KESTRIKE_HARDWARE_PLATFORM");
        return Err(sentence(Text::from(refusal.to_string())));
    }
    let custody = Path::new(&command.custody);
    let unusable = |reason: String| {
        sentence(text!(
            "the custody directory ",
            shown(&command.custody),
            " is unusable: ",
            reason
        ))
    };
    make_directory(files, custody).map_err(|error| unusable(error.to_string()))?;
    let listing = |error: io::Error| unusable(SystemError::of(&error, &[custody]).to_string());
    for entry in fs::read_dir(custody).map_err(listing)? {
        entry.map_err(listing)?;
    }
    if !writable_and_searchable(&command.custody) {
        return Err(sentence(text!(
            "the custody directory ",
            shown(&command.custody),
            " is not writable by this account, so a held group or an unconfirmed fault could \
             leave no marker"
        )));
    }
    let lock = pure(&custody.join("fis.lock"));
    let Some(reservation) = reserve_host(custody).map_err(|error| system(&error, &[&lock]))? else {
        let line = text!(
            "another sweep or FIS controller holds this host through ",
            shown(lock.as_os_str())
        );
        written_line(out, &line).map_err(|error| Ended::Output(error.to_string()))?;
        return Ok(HELD);
    };
    let held =
        held_custody_strict(custody, Path::new("/proc"), Path::new(BOOT_ID)).map_err(|error| {
            match error {
                CustodyError::Listing(cause) => listing(cause),
                other => custody_failure(&other),
            }
        })?;
    if !held.is_empty() {
        let listed = Value::Array(held.into_iter().map(Value::String).collect());
        let line = text!(
            "custody held on this host: ",
            repr(&listed),
            "; contain the groups and remove their markers under ",
            shown(&command.custody),
            " before any FIS profile runs here"
        );
        written_line(out, &line).map_err(|error| Ended::Output(error.to_string()))?;
        return Ok(HELD);
    }
    let admitted = Admitted {
        top,
        command,
        environ,
        manifest,
        operator: &operator,
        episode: &episode_name,
        profiles_sha256: &profiles_sha256,
        reservation: &reservation,
        delivered,
    };
    match command.word {
        Word::Episode => admitted.episode(seam, files, out, err),
        Word::Campaign => admitted.campaign(seam, files, out, err),
    }
}

struct Admitted<'a> {
    top: &'a Path,
    command: &'a Command,
    environ: &'a Environ,
    manifest: Manifest<'a>,
    operator: &'a Operator,
    episode: &'a Text,
    profiles_sha256: &'a str,
    reservation: &'a Reservation,
    delivered: &'a Delivered,
}

impl Admitted<'_> {
    fn check_bounds(&self, names: &[Text]) -> Result<(), Ended> {
        let command = self.command;
        check_profiles(&self.manifest, names, self.operator, command.aws_seconds).map_err(bound)?;
        check_attachments(&self.manifest, names, self.operator).map_err(rejected)?;
        Ok(())
    }

    fn check_grace(&self, names: &[Text]) -> Result<(), Ended> {
        let command = self.command;
        check_grace(
            &self.manifest,
            names,
            self.operator,
            command.aws_seconds,
            command.kill_grace_seconds,
            &pure(Path::new(&command.hardware_manifest)),
        )
        .map_err(bound)
    }

    fn episode<S: Seam>(
        &self,
        seam: &mut S,
        files: &impl Files,
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> Result<u8, Ended> {
        let profile = &self.command.profile;
        if self.manifest.profiles().get_text(profile).is_none() {
            return Err(sentence(text!("no FIS profile ", profile.repr())));
        }
        let names = [profile.clone()];
        self.check_bounds(&names)?;
        self.check_grace(&names)?;
        let (code, _) = self.one(seam, files, profile, self.episode, out, err)?;
        Ok(self.signalled(code))
    }

    fn signalled(&self, code: u8) -> u8 {
        match self.delivered.stored() {
            Some(_) if code != HELD => INTERRUPTED,
            _ => code,
        }
    }

    fn one<S: Seam>(
        &self,
        seam: &mut S,
        files: &impl Files,
        name: &Text,
        episode_name: &Text,
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> Result<(u8, bool), Ended> {
        let command = self.command;
        let episode_os = episode_name
            .to_os()
            .ok_or_else(|| Ended::Rejected(text!("ValueError: ", episode_name.repr())))?;
        let invocation = Invocation {
            episode: &episode_os,
            observer: &command.observer,
            artifacts: &command.artifacts,
            custody: &command.custody,
            hardware_manifest: Path::new(&command.hardware_manifest),
            lane: &command.lane,
            aws_seconds: command.aws_seconds,
            poll: command.poll,
            top: self.top,
            environ: self.environ,
            reservation: Some(self.reservation),
            profiles_sha256: Some(self.profiles_sha256),
        };
        let (code, section) = episode(
            seam,
            files,
            self.delivered,
            invocation,
            self.manifest,
            name,
            self.operator,
            out,
            err,
        )
        .map_err(stopped)?;
        let unconfirmed = section.get("fault_end_unconfirmed").is_some_and(truthy);
        Ok((code, unconfirmed))
    }

    fn campaign<S: Seam>(
        &self,
        seam: &mut S,
        files: &impl Files,
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> Result<u8, Ended> {
        let command = self.command;
        let named = command.profiles.split();
        let declared = self.manifest.profiles();
        let mut undeclared: Vec<&Text> = named
            .iter()
            .filter(|name| declared.get_text(name).is_none())
            .collect();
        undeclared.sort();
        undeclared.dedup();
        if !undeclared.is_empty() {
            let listed = Value::Array(undeclared.into_iter().cloned().map(Value::String).collect());
            return Err(sentence(text!(
                "KESTRIKE_FIS_PROFILES names undeclared profiles ",
                repr(&listed)
            )));
        }
        let chosen: Vec<Text> = declared
            .iter()
            .map(|(name, _)| name.clone())
            .filter(|name| named.contains(name))
            .collect();
        if chosen.is_empty() {
            return Err(sentence(Text::from(
                "KESTRIKE_FIS_PROFILES names no profile, so the contract would qualify nothing; \
                 name the provisioned profiles",
            )));
        }
        self.check_bounds(&chosen)?;
        let hardware_manifest = pure(Path::new(&command.hardware_manifest));
        let mut needed = 0.0;
        for name in &chosen {
            let profile = self.manifest.profile(name).map_err(rejected)?;
            needed += episode_bound(
                profile,
                self.operator,
                command.aws_seconds,
                &hardware_manifest,
            )
            .map_err(bound)?;
        }
        if Seconds::Real(needed).exceeds(&Seconds::Whole(command.budget_seconds.clone())) {
            return Err(sentence(text!(
                "the chosen profiles need up to ",
                format_g(needed),
                " s, past the ",
                command.budget_seconds.to_string(),
                " s budget"
            )));
        }
        self.check_grace(&chosen)?;
        let mut worst = 0;
        let mut stopped: Option<&str> = None;
        let mut unrun = 0usize;
        let mut ran = false;
        for (name, _) in declared.iter() {
            if ran
                && stopped.is_none()
                && chosen.contains(name)
                && self.delivered.stored().is_some()
            {
                stopped = Some("the campaign was interrupted");
                worst = worse(worst, INTERRUPTED);
            }
            if !chosen.contains(name) || stopped.is_some() {
                unrun += 1;
                let reason = match stopped {
                    Some(reason) if chosen.contains(name) => reason,
                    _ => "this host is not provisioned for it",
                };
                let line = text!("- ", name, ": unrun; ", reason);
                written_line(out, &line).map_err(|error| system(&error, &[]))?;
                continue;
            }
            ran = true;
            let episode_name = text!(self.episode, "-", name);
            let (code, unconfirmed) = self.one(seam, files, name, &episode_name, out, err)?;
            let mut code = self.signalled(code);
            stopped = match code {
                HELD => Some("custody is held"),
                INTERRUPTED => Some("the campaign was interrupted"),
                _ => None,
            };
            if stopped.is_none() && unconfirmed {
                stopped = Some("the previous fault's end is unconfirmed");
                code = code.max(1);
            }
            // Behind an episode that neither held the host by its own code nor stopped the
            // campaign, the campaign reads the custody directory by its admission's judgment
            // and removes nothing: the episode's lane can end with another code than 4 and
            // leave a file that holds, as where its ending step unwound. A file that holds
            // keeps every later episode unrun and ends the campaign with 4; a directory
            // that cannot be read counts as held.
            if stopped.is_none()
                && let Some(line) = held_behind(Path::new(&command.custody), &command.custody)
            {
                written_line(out, &line).map_err(|error| system(&error, &[]))?;
                stopped = Some("custody is held");
                code = HELD;
            }
            worst = worse(worst, code);
        }
        let line = text!(
            "- the matrix credits only with every profile HELD; ",
            unrun,
            " unrun"
        );
        written_line(out, &line).map_err(|error| system(&error, &[]))?;
        Ok(worst)
    }
}

fn worse(worst: u8, code: u8) -> u8 {
    if worst == HELD || code == HELD {
        HELD
    } else {
        worst.max(code)
    }
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
