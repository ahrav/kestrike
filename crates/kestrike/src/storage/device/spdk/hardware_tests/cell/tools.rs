//! The two runs of the tools binary (`measure-tape tape`, `measure-judge samples`) under the command's limit.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, PipeReader, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::inputs::Inputs;
use super::tape::Tape;

pub(crate) const TAPE: &str = "cell-tape";
pub(crate) const MEASURES: &str = "cell-measures";
const POLL: Duration = Duration::from_millis(5);
const BLOCK: usize = 1 << 16;
pub(crate) const MEASURES_BYTES: u64 = 1 << 16;

pub(crate) type Clock<'c> = (&'c mut dyn FnMut() -> Option<u64>, u64);

/// `Tools` holds the tools binary open with the digest taken through that descriptor. A child starts from the descriptor's `/proc/self/fd` path, which stays valid while the `Tools` lives.
pub(crate) struct Tools {
    file: File,
    sha256: String,
}

impl Tools {
    pub(crate) fn pinned(path: &Path) -> Option<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.mode() & 0o111 == 0 {
            return None;
        }
        let sha256 = sha256_through(&file).ok()?;
        let mut magic = [0u8; 4];
        let executable = file.read_exact_at(&mut magic, 0).is_ok() && &magic == b"\x7fELF";
        executable.then_some(Self { file, sha256 })
    }

    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.file.as_raw_fd()))
    }

    pub(crate) fn unchanged(&self) -> Result<(), String> {
        let mut file = &self.file;
        let read = file
            .seek(SeekFrom::Start(0))
            .and_then(|_| sha256_through(file));
        match read {
            Ok(now) if now == self.sha256 => Ok(()),
            _ => Err("the tools binary changed behind its digest".to_owned()),
        }
    }
}

pub(crate) fn hex(digest: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(digest.len() * 2);
    for &byte in digest {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

pub(crate) fn sha256_through(mut file: &File) -> std::io::Result<String> {
    let (mut hasher, mut block) = (Sha256::new(), vec![0; 65536]);
    loop {
        match file.read(&mut block)? {
            0 => return Ok(hex(&hasher.finalize())),
            read => hasher.update(&block[..read]),
        }
    }
}

pub(crate) fn sha256_of(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// `Staged` means the stage received the entire block. `Over` means the block exceeded the remaining byte budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Output {
    Quiet,
    Staged,
    Over,
}

/// `readable` returns `Ok(true)` for any event reported by `poll`, including a pipe hangup, and `Ok(false)` for a `POLL` timeout. It calls an interrupted `poll` again.
fn readable(pipe: &PipeReader) -> io::Result<bool> {
    let mut polled = libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: `polled` is one valid, writable `pollfd` for the call, and `pipe` holds its descriptor open across it.
        let ready = unsafe { libc::poll(&mut polled, 1, POLL.as_millis() as libc::c_int) };
        match (ready, io::Error::last_os_error()) {
            (-1, error) if error.kind() == io::ErrorKind::Interrupted => {}
            (-1, error) => return Err(error),
            (ready, _) => return Ok(ready > 0),
        }
    }
}

/// `drained` moves one block of the child's output from `pipe` to `stage` and subtracts its length from `left`. A block longer than `left` returns `Over` and leaves `stage` unchanged. At the pipe's end, it sleeps for `POLL` and returns `Quiet`.
fn drained(pipe: &mut PipeReader, stage: &mut File, left: &mut u64) -> io::Result<Output> {
    if !readable(pipe)? {
        return Ok(Output::Quiet);
    }
    let mut block = vec![0; BLOCK];
    let read = loop {
        match pipe.read(&mut block) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            read => break read?,
        }
    };
    match read {
        0 => {
            std::thread::sleep(POLL);
            Ok(Output::Quiet)
        }
        read if read as u64 > *left => Ok(Output::Over),
        read => {
            stage.write_all(&block[..read])?;
            *left -= read as u64;
            Ok(Output::Staged)
        }
    }
}

fn over(name: &str, budget: u64) -> String {
    format!("{name}: printed more than {budget} bytes")
}

/// `turn` gives output errors precedence over wait errors, and both take precedence over `timely`. While `timely` holds, `Staged` requests another turn even after the child exits. A `Quiet` turn returns the child's exit code, reports signal termination, or requests another turn if the child is still running.
pub(crate) fn turn(
    (name, budget): (&str, u64),
    output: io::Result<Output>,
    waited: io::Result<Option<ExitStatus>>,
    timely: bool,
) -> Result<Option<i32>, String> {
    match (output, waited) {
        (Ok(Output::Over), _) => Err(over(name, budget)),
        (Err(error), _) => Err(format!("{name}: its output: {:?}", error.kind())),
        (_, Err(error)) => Err(format!("{name}: its wait: {:?}", error.kind())),
        (Ok(Output::Staged), Ok(_)) | (Ok(Output::Quiet), Ok(None)) if timely => Ok(None),
        (Ok(Output::Quiet), Ok(Some(status))) if timely => {
            (status.code().map(Some)).ok_or_else(|| format!("{name}: ended by a signal"))
        }
        (Ok(_), Ok(Some(_))) => Err(format!("{name}: ended at or past the limit")),
        (Ok(_), Ok(None)) => Err(format!("{name}: unfinished at the limit")),
    }
}

/// Runs `inputs.tools` with `inputs.top` and `words`, and returns its exit code with its standard output. A child still running when the clock reaches the limit, or whose output passes `budget` bytes, is killed and reaped.
pub(crate) fn tool(
    (inputs, tools): (&Inputs, &Tools),
    words: &[&OsStr],
    (name, budget): (&str, u64),
    clock: Clock<'_>,
) -> Result<(i32, String), String> {
    let (code, stage) = captured((inputs, tools), words, (name, budget), clock)?;
    let mut bytes = Vec::new();
    (&stage)
        .take(budget.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    if bytes.len() as u64 > budget {
        return Err(over(name, budget));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{name}: not UTF-8"))?;
    Ok((code, text))
}

/// `captured` returns the child's exit code and a file positioned at the start of the child's standard output.
fn captured(
    (inputs, tools): (&Inputs, &Tools),
    words: &[&OsStr],
    (name, budget): (&str, u64),
    (clock, limit_us): Clock<'_>,
) -> Result<(i32, File), String> {
    let first = clock();
    if !first.is_some_and(|now| now < limit_us) {
        return Err(format!("{name}: the limit passed ahead of its start"));
    }
    let failed = |error: std::io::Error| format!("{name}: {:?}", error.kind());
    let staged = inputs.state.join(format!(
        ".{name}.{}.{}.out",
        std::process::id(),
        first.unwrap_or(0)
    ));
    let mut stage = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .map_err(failed)?;
    fs::remove_file(&staged).map_err(failed)?;
    let ended = io::pipe().map_err(failed).and_then(|(mut pipe, out)| {
        let quiet = super::binding::spawn_quiet();
        let spawned = Command::new(tools.path())
            .arg(&inputs.top)
            .args(words)
            .stdin(Stdio::null())
            .stdout(out)
            .spawn();
        drop(quiet);
        let mut child =
            spawned.map_err(|error| format!("{}: {:?}", inputs.tools.display(), error.kind()))?;
        let mut left = budget;
        let seen = loop {
            let waited = child.try_wait();
            let output = drained(&mut pipe, &mut stage, &mut left);
            let timely = clock().is_some_and(|now| now < limit_us);
            if let Some(seen) = turn((name, budget), output, waited, timely).transpose() {
                break seen;
            }
        };
        if seen.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        seen
    });
    ended.and_then(|code| {
        stage.seek(SeekFrom::Start(0)).map_err(failed)?;
        Ok((code, stage))
    })
}

pub(crate) fn taped(
    (inputs, tools): (&Inputs, &Tools),
    (kind, workload_sha256): (&str, &str),
    (rows, budget): ([u64; 3], u64),
    clock: Clock<'_>,
) -> Result<Tape, String> {
    let seed = inputs.seed.to_string();
    let words: [&OsStr; 6] = [
        "measure-tape".as_ref(),
        "tape".as_ref(),
        "--workload".as_ref(),
        inputs.workload.as_os_str(),
        "--seed".as_ref(),
        seed.as_ref(),
    ];
    let (code, stage) = captured((inputs, tools), &words, (TAPE, budget), clock)?;
    if code != 0 {
        return Err(format!("measure-tape exited {code}"));
    }
    let tape = Tape::read(BufReader::new((&stage).take(budget)), rows)?;
    let header = &tape.header;
    if header.workload_sha256 != workload_sha256
        || header.kind != kind
        || header.seed != inputs.seed
    {
        return Err(format!(
            "the tape is of another workload, kind or seed: {header:?}"
        ));
    }
    Ok(tape)
}

/// `measure` returns the name from a judge line matching `MEASURE {"target": "<kind>.<name>", "value": N, "low": N, "high": N}` with the spacing and key order shown. The numbers must share a decimal precision and satisfy `low <= value <= high`.
fn measure<'l>(line: &'l str, kind: &str) -> Option<&'l str> {
    let rest = line.strip_prefix("MEASURE {\"target\": \"")?;
    let (target, rest) = rest.split_once("\", \"value\": ")?;
    let (value, rest) = rest.split_once(", \"low\": ")?;
    let (low, rest) = rest.split_once(", \"high\": ")?;
    let high = rest.strip_suffix('}')?;
    let name = target.strip_prefix(kind)?.strip_prefix('.')?;
    let word = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    if name.is_empty() || !name.bytes().all(word) {
        return None;
    }
    let (value, low, high) = (decimal(value)?, decimal(low)?, decimal(high)?);
    let one_form = value.1 == low.1 && low.1 == high.1;
    (one_form && low.0 <= value.0 && value.0 <= high.0).then_some(name)
}

/// `decimal` accepts 0, 3, or 6 fractional digits and returns `(scaled, precision)`, where `scaled` is the input value multiplied by `10^precision`.
fn decimal(text: &str) -> Option<(u128, usize)> {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) if matches!(fraction.len(), 3 | 6) => (whole, fraction),
        Some(_) => return None,
        None => (text, ""),
    };
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let plain = !whole.is_empty() && (whole == "0" || !whole.starts_with('0'));
    if !plain || !digits(whole) || !digits(fraction) {
        return None;
    }
    let scaled = format!("{whole}{fraction}").parse().ok()?;
    Some((scaled, fraction.len()))
}

/// `relayed` returns an empty vector for empty output. Otherwise, it returns the judge's lines in order, preserving their text, if each line ends with a line feed and parses as a measure of `kind` with a unique name. Any violation yields `Err`.
pub(crate) fn relayed(text: &str, kind: &str) -> Result<Vec<String>, String> {
    let mut names = HashSet::new();
    let Some(body) = text.strip_suffix('\n').or(text.is_empty().then_some("")) else {
        return Err("measure-judge printed a last line with no line feed".to_owned());
    };
    let lines = || body.split('\n').filter(|_| !text.is_empty());
    for line in lines() {
        let name = measure(line, kind).ok_or_else(|| format!("measure-judge printed {line:?}"))?;
        if !names.insert(name) {
            return Err(format!("measure-judge printed {name} twice"));
        }
    }
    Ok(lines().map(str::to_owned).collect())
}

pub(crate) fn judged(
    (inputs, tools): (&Inputs, &Tools),
    kind: &str,
    samples: &Path,
    clock: Clock<'_>,
) -> Result<Vec<String>, String> {
    let mut words: Vec<&OsStr> = vec![
        "measure-judge".as_ref(),
        "samples".as_ref(),
        "--workload".as_ref(),
        inputs.workload.as_os_str(),
        "--samples".as_ref(),
        samples.as_os_str(),
    ];
    if let Some(targets) = &inputs.targets {
        words.extend(["--targets".as_ref(), targets.as_os_str()]);
    }
    let (code, text) = tool((inputs, tools), &words, (MEASURES, MEASURES_BYTES), clock)?;
    if code != 0 {
        return Err(format!("measure-judge exited {code}"));
    }
    relayed(&text, kind)
}
