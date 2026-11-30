//! The two runs of the tools binary (`measure-tape tape`, `measure-judge samples`) under the command's limit.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::inputs::Inputs;
use super::state;
use super::tape::Tape;

pub(crate) const TAPE: &str = "cell-tape";
pub(crate) const MEASURES: &str = "cell-measures";
const POLL: Duration = Duration::from_millis(5);

pub(crate) type Clock<'c> = (&'c mut dyn FnMut() -> Option<u64>, u64);

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn sha256(path: &Path) -> Result<String, String> {
    let failed = |error: std::io::Error| format!("{}: {:?}", path.display(), error.kind());
    let mut file = File::open(path).map_err(failed)?;
    let (mut hasher, mut block) = (Sha256::new(), vec![0; 65536]);
    loop {
        match file.read(&mut block).map_err(failed)? {
            0 => return Ok(hex(&hasher.finalize())),
            read => hasher.update(&block[..read]),
        }
    }
}

pub(crate) fn sha256_of(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Runs `inputs.tools` with `inputs.top` and `words`, and returns its exit code with its standard output, which is published as the state directory's file `name`. A child still running when the clock reaches the limit is killed and reaped.
pub(crate) fn tool(
    inputs: &Inputs,
    words: &[&OsStr],
    name: &str,
    (clock, limit_us): Clock<'_>,
) -> Result<(i32, String), String> {
    let staged = inputs.state.join(format!(
        ".{name}.{}.{}.out",
        std::process::id(),
        clock().unwrap_or(0)
    ));
    let out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let ended = (|| {
        let mut child = Command::new(&inputs.tools)
            .arg(&inputs.top)
            .args(words)
            .stdin(Stdio::null())
            .stdout(out)
            .spawn()
            .map_err(|error| format!("{}: {:?}", inputs.tools.display(), error.kind()))?;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return status
                        .code()
                        .ok_or_else(|| format!("{name}: ended by a signal"));
                }
                Ok(None) if clock().is_some_and(|now| now < limit_us) => std::thread::sleep(POLL),
                waited => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{name}: unfinished at the limit ({waited:?})"));
                }
            }
        }
    })();
    let read = ended.and_then(|code| {
        let bytes = fs::read(&staged).map_err(|error| format!("{name}: {:?}", error.kind()))?;
        let text = String::from_utf8(bytes).map_err(|_| format!("{name}: not UTF-8"))?;
        state::publish(&inputs.state, name, text.as_bytes())
            .map_err(|error| format!("{name}: {:?}", error.kind()))?;
        Ok((code, text))
    });
    let _ = fs::remove_file(&staged);
    read
}

pub(crate) fn taped(
    inputs: &Inputs,
    (kind, workload_sha256): (&str, &str),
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
    let (code, text) = tool(inputs, &words, TAPE, clock)?;
    if code != 0 {
        return Err(format!("measure-tape exited {code}"));
    }
    let tape = Tape::parse(&text)?;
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

pub(crate) fn judged(
    inputs: &Inputs,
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
    let (code, text) = tool(inputs, &words, MEASURES, clock)?;
    if code != 0 {
        return Err(format!("measure-judge exited {code}"));
    }
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let whole = |line: &&String| {
        let object = line
            .strip_prefix("MEASURE ")
            .filter(|json| json.starts_with('{'));
        object.is_some_and(|json| serde_json::from_str::<serde_json::Value>(json).is_ok())
    };
    match lines.iter().find(|line| !whole(line)) {
        Some(line) => Err(format!("measure-judge printed {line:?}")),
        None => Ok(lines),
    }
}
