//! A receipt names the judged row, the command, the digest of each evidence file the judge read, the
//! judge's digest, the rows' digests and the verdict. It goes into a directory under the resolved
//! `chaos/receipts/` of the judge's own tree. The parent of the normalized receipt path must match its
//! resolved path.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::AsFd as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::json::{Object, Text, Value};
use crate::judges;
use crate::paths::{join, normalize, realpath, split};
use crate::text::text;

use super::evidence::Evidence;
use super::read::{class_of, opened_under, words_of};
use super::values::{held, quoted, string};
use super::{Code, row_digest};

/// The judges' name in the build's table of digests, the name of their directory under `src`.
pub const LIBRARY: &str = "chaos_judges";

/// The members of the key that [`receipt_for`] writes for every judgement, in its order.
pub const KEY: [&str; 12] = [
    "row",
    "scenario",
    "mode",
    "defect",
    "command",
    "evidence",
    "system_build",
    "harness",
    "judge",
    "rows",
    "outcome",
    "detail",
];

/// `top` names the checkout root. `tool` supplies the first word of the receipt's command.
pub struct Start<'a> {
    pub top: &'a Path,
    pub tool: &'a str,
}

/// `stamp_at` writes the UTC time `seconds` after the epoch as `2026-11-20T22:58:00Z`, by the days
/// algorithm of the proleptic Gregorian calendar (Hinnant, *chrono-Compatible Low-Level Date
/// Algorithms*, `civil_from_days`).
pub fn stamp_at(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3_600, rest % 3_600 / 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

pub fn stamp_now() -> String {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    stamp_at(elapsed.map_or(0, |elapsed| elapsed.as_secs()))
}

/// The parts of one judgement that its receipt names.
pub struct Judged<'a> {
    pub row_id: &'a Text,
    pub row: Option<&'a Object>,
    pub scenario: Option<&'a Object>,
    pub evidence: Option<&'a Evidence>,
    pub code: Code,
    pub detail: &'a Text,
}

/// `receipt_for` builds the receipt of one judgement with `at` as its `judged` time. Its `evidence` map
/// holds the digest of each file the judge has read, so the caller reads every listed file first. The
/// `judge` map holds the tool's name with the build's digest of the sources under [`LIBRARY`], and
/// `interpreter` the tool's name with the package's version.
///
/// # Panics
///
/// `receipt_for` panics where the build's table of digests lacks [`LIBRARY`]; the build script hashes
/// that directory for every build.
pub fn receipt_for(start: &Start<'_>, judged: &Judged<'_>, at: &str) -> Object {
    let digest = judges::digest(LIBRARY).expect("the build hashes the judges' directory");
    let empty = Object::new();
    let run = judged.evidence.map_or(&empty, Evidence::run);
    let string_of = |text: &str| Value::String(Text::from(text));
    let mut rows = Object::new();
    if let Some(row) = judged.row.filter(|row| !row.is_empty()) {
        rows.insert(judged.row_id.clone(), string_of(&row_digest(row)));
    }
    if let Some(scenario) = judged.scenario.filter(|scenario| !scenario.is_empty())
        && let Some(id) = string(held(scenario, "id"))
    {
        rows.insert(id.clone(), string_of(&row_digest(scenario)));
    }
    let row_id = Value::String(judged.row_id.clone());
    let mut judge = Object::new();
    judge.insert(start.tool, string_of(digest));
    let mut key = Object::new();
    key.insert("row", row_id.clone());
    for member in ["scenario", "mode", "defect"] {
        key.insert(member, held(run, member).clone());
    }
    key.insert("command", Value::Array(vec![string_of(start.tool), row_id]));
    let read = judged
        .evidence
        .map_or_else(Object::new, Evidence::read_digests);
    key.insert("evidence", Value::Object(read));
    key.insert("system_build", held(run, "system_build").clone());
    key.insert("harness", held(run, "harness").clone());
    key.insert("judge", Value::Object(judge));
    key.insert("rows", Value::Object(rows));
    key.insert("outcome", string_of(judged.code.word()));
    key.insert("detail", Value::String(judged.detail.clone()));
    let mut times = Object::new();
    times.insert("run_id", held(run, "run_id").clone());
    times.insert("started", held(run, "started").clone());
    times.insert("judged", string_of(at));
    let version = env!("CARGO_PKG_VERSION");
    times.insert(
        "interpreter",
        string_of(&format!("{} {version}", start.tool)),
    );
    let mut receipt = Object::new();
    receipt.insert("key", Value::Object(key));
    receipt.insert("run", Value::Object(times));
    receipt
}

/// Why a receipt path is refused: the class a refusal line names and its words.
#[derive(Debug)]
pub struct Refused {
    pub class: &'static str,
    pub words: Text,
}

impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Self {
        Self::named(&error, None)
    }
}

impl Refused {
    fn named(error: &io::Error, named: Option<&Text>) -> Self {
        Self {
            class: class_of(error),
            words: words_of(error, named),
        }
    }
}

/// `receipt_directory` opens the directory a receipt goes into and gives it with the receipt's file
/// name. The path's parent is its own resolved form and lies below `<top>/chaos/receipts`; each
/// component below that directory is opened relative to the one above it with `O_NOFOLLOW`.
///
/// # Errors
///
/// `receipt_directory` returns `ValueError` with its sentence for a path through a link or outside a
/// directory under `chaos/receipts/`, and for a failed system call the class and the words of the
/// `OSError` Python 3.9 raises. A
/// component below `chaos/receipts` opens through the entry of the directory above it under
/// `/proc/thread-self/fd`, so the open fails with `ENOENT` if that entry is missing.
pub fn receipt_directory(top: &Path, path: &Text) -> Result<(File, OsString), Refused> {
    receipt_place(top, path).map(|(folder, name, _)| (folder, name))
}

/// `receipt_place` is [`receipt_directory`] with the number of directories it opened below
/// `chaos/receipts`.
pub(super) fn receipt_place(top: &Path, path: &Text) -> Result<(File, OsString, usize), Refused> {
    let linked = || Refused {
        class: "ValueError",
        words: text!("the receipt ", quoted(path), " names a path through a link"),
    };
    let spelled = path.to_os().ok_or_else(linked)?;
    let here = std::env::current_dir()?;
    let target = normalize(&join(here.as_os_str().as_bytes(), spelled.as_bytes()));
    let (parent, name) = split(&target);
    let base = top.join("chaos").join("receipts");
    let resolved = realpath(Path::new(&OsString::from_vec(parent.clone())))?;
    if name.is_empty() || resolved.as_os_str().as_bytes() != parent || base.is_symlink() {
        return Err(linked());
    }
    let root = realpath(&base)?;
    let below = Path::new(&OsString::from_vec(parent))
        .strip_prefix(&root)
        .ok()
        .map(Path::to_owned);
    let Some(below) = below.filter(|below| !below.as_os_str().is_empty()) else {
        let rule = " lies outside a directory under chaos/receipts/";
        let words = text!("the receipt ", quoted(path), rule);
        return Err(Refused {
            class: "ValueError",
            words,
        });
    };
    let depth = below.iter().count();
    Ok((descended(&base, &below)?, OsString::from_vec(name), depth))
}

/// `descended` opens the directory `base` and then each component of `below` from the directory
/// above it, through that descriptor's entry under `/proc/thread-self/fd`. Each open is for a
/// directory and follows no link at its last name.
///
/// # Errors
///
/// `descended` returns the first open error with the name the open was given: `base`, or the
/// component.
fn descended(base: &Path, below: &Path) -> Result<File, Refused> {
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let opened = File::options().read(true).custom_flags(flags).open(base);
    let mut held =
        opened.map_err(|error| Refused::named(&error, Some(&Text::from_os(base.as_os_str()))))?;
    for part in below {
        held = opened_under(held.as_fd(), Path::new(part), flags)
            .map_err(|error| Refused::named(&error, Some(&Text::from_os(part))))?;
    }
    Ok(held)
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
