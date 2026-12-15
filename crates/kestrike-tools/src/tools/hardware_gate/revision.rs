//! The pins and the workflow shape of a checked-out revision. The pins are the scalar members
//! of the top-level `env:` block of `.github/workflows/agent-checks.yml`, so a device job builds
//! under the pins of the revision it checked out.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::python::is_word;
use crate::text::{Text, is_space, strip_str};
use crate::tools::json_field::document::Stop;

/// The device job a revision step belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Hardware,
    Fis,
}

const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
const LANE: &str = "scripts/rust-lane.sh";

/// The lines of the first `env:` block of `text`: the lines behind a line `env:` that each
/// open with two spaces and a character that is no white space, up to the first other line.
/// A line counts only with its line feed. `None` where no `env:` line has such a line behind
/// it.
fn block(text: &str) -> Option<Vec<&str>> {
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        if line != "env:\n" {
            continue;
        }
        let mut members = Vec::new();
        while let Some(member) = lines.peek().copied().filter(|line| pinned(line)) {
            members.push(
                member
                    .strip_suffix('\n')
                    .expect("a counted line ends in a line feed"),
            );
            lines.next();
        }
        if !members.is_empty() {
            return Some(members);
        }
    }
    None
}

/// Whether `line` is a line of an `env:` block: two spaces, a character that is no white
/// space, and a line feed at its end.
fn pinned(line: &str) -> bool {
    let after = line.strip_prefix("  ").and_then(|rest| rest.chars().next());
    line.ends_with('\n') && after.is_some_and(|c| c != '\n' && !is_space(u32::from(c)))
}

/// The name and the value of a block's line `  NAME: VALUE`, where the name is word characters
/// alone; the value is without the white space around it and without one pair of double quotes
/// around the rest.
fn pin(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("  ")?;
    let end = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
    let value = rest[end..].strip_prefix(": ")?;
    if end == 0 || value.is_empty() {
        return None;
    }
    let value = strip_str(value);
    let quoted = value.len() >= 2 && value.starts_with('"') && value.ends_with('"');
    Some((
        &rest[..end],
        if quoted {
            &value[1..value.len() - 1]
        } else {
            value
        },
    ))
}

/// Whether a line of `text` is exactly `line`.
fn holds_line(text: &str, line: &str) -> bool {
    text.split('\n').any(|held| held == line)
}

fn appended(path: &OsString, text: &str) -> Result<(), Stop> {
    let failed =
        |error: std::io::Error| Stop::refused(format!("{}: {error}", Path::new(path).display()));
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .map_err(failed)?;
    file.write_all(text.as_bytes()).map_err(failed)
}

#[cfg(target_os = "linux")]
fn held(top: &Path, name: &str) -> Result<String, Stop> {
    use std::io::Read;

    use crate::readiness::{Reached, open_beneath};
    use crate::tools::json_field::document::decoded;

    let shown = top.join(name);
    let reached = open_beneath(top, &Text::from(name))
        .map_err(|refusal| Stop::refused(refusal.sentence().to_string()))?;
    match reached {
        Reached::Opened(mut file, _) => {
            let mut bytes = Vec::new();
            let read = file.read_to_end(&mut bytes).map(|_| bytes);
            decoded(shown.as_os_str(), read)
        }
        Reached::Absent => decoded(
            shown.as_os_str(),
            Err(std::io::Error::from_raw_os_error(libc::ENOENT)),
        ),
        Reached::Other => Err(Stop::refused(format!(
            "{name} is no regular file of the revision: a link, another entry or a refused open \
             stands on its path"
        ))),
    }
}

#[cfg(not(target_os = "linux"))]
fn held(_top: &Path, _name: &str) -> Result<String, Stop> {
    Err(Stop::refused("a revision is read on a Linux host"))
}

/// `revision` appends each pin of the revision under `top` as `NAME=VALUE` to the file the
/// variable `GITHUB_ENV` names, and for the hardware job `SPDK_PKG_CONFIG_PATH` with the value of
/// `NATIVE_SPDK` where that is not empty. It appends `split=true` or `split=false` to the file
/// `GITHUB_OUTPUT` names and returns the line that states the split. The hardware job is split
/// where `agent-checks.yml` holds no line `  hardware:`; the FIS job where the lane script
/// holds a line that opens with `  fis) ` and `agent-checks.yml` holds no line `  fis:`.
///
/// # Errors
///
/// `revision` refuses a workflow or a lane script that cannot be read, a workflow without an
/// `env:` block, an environment without `GITHUB_ENV`, `GITHUB_OUTPUT` or, for the hardware job,
/// `NATIVE_SPDK`, and a file it cannot append to. The pins stand in the `GITHUB_ENV` file where
/// the refusal is of `NATIVE_SPDK` or of the output file.
pub fn revision(
    job: Job,
    top: &Path,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<String, Stop> {
    let text = crate::text::newlines(held(top, WORKFLOW)?);
    let lane = match job {
        Job::Fis => Some(crate::text::newlines(held(top, LANE)?)),
        Job::Hardware => None,
    };
    let members =
        block(&text).ok_or_else(|| Stop::refused(format!("{WORKFLOW} holds no env block")))?;
    let variable = |name: &str| {
        env(name).ok_or_else(|| Stop::refused(format!("the environment holds no {name}")))
    };
    let environment = variable("GITHUB_ENV")?;
    let mut pins = String::new();
    for (name, value) in members.into_iter().filter_map(pin) {
        pins.push_str(&format!("{name}={value}\n"));
    }
    let native = match job {
        Job::Hardware => Some(variable("NATIVE_SPDK")),
        Job::Fis => None,
    };
    if let Some(Ok(native)) = &native
        && !native.is_empty()
    {
        match Text::from_os(native).to_str() {
            Some(native) => pins.push_str(&format!("SPDK_PKG_CONFIG_PATH={native}\n")),
            None => {
                appended(&environment, &pins)?;
                return Err(Stop::refused("NATIVE_SPDK holds bytes that are no UTF-8"));
            }
        }
    }
    appended(&environment, &pins)?;
    if let Some(Err(stop)) = native {
        return Err(stop);
    }
    let (split, stated) = match &lane {
        None => (
            !holds_line(&text, "  hardware:"),
            "agent-checks.yml of this revision carries no hardware job:",
        ),
        Some(lane) => (
            lane.split('\n').any(|line| line.starts_with("  fis) "))
                && !holds_line(&text, "  fis:"),
            "this revision has the fis lane and agent-checks.yml carries no FIS job:",
        ),
    };
    appended(&variable("GITHUB_OUTPUT")?, &format!("split={split}\n"))?;
    Ok(format!(
        "{stated} {}\n",
        if split { "True" } else { "False" }
    ))
}
