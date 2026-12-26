//! One plant of the store: its record `plant.json`, checked field by field, and its patch `plant.patch`,
//! whose paths Git reads without applying it. Each file is read once, at most [`RECORD_BOUND`] bytes, and
//! must equal the regular file of mode 100644 that the head commit holds at its path.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::files::strerror;
use super::git::{self, Done};
use super::proof_log::regular;
use super::stop::Stop;
use super::store::STORE;
use super::values::{argument, cause, count, keys, printable, profile_name, strings, text};
use crate::environ::Environ;
use crate::json::{self, Integer, Object, Value};
use crate::ownership::ignored;
use crate::text::{Text, strip_str, words};

/// The most bytes `plant.json` or `plant.patch` holds.
pub const RECORD_BOUND: usize = 1 << 20;
/// The fields of a record, each once.
pub const FIELDS: [&str; 8] = [
    "id",
    "row",
    "fix",
    "files",
    "restores",
    "proof",
    "expected",
    "miss_cause",
];
/// The one field a record may hold beside [`FIELDS`]: the test target of `kestrike` that builds the
/// proof, where that is another target than the library's.
pub const TARGET: &str = "target";
/// The helper's name for the library's test target, which a record without [`TARGET`] names.
pub const LIBRARY: &str = "lib";
/// The longest plant id whose proof logs, `plant-<id>.out` and `plant-<id>.err`, fit a file name of 255
/// bytes, counted in code points.
const ID_BOUND: usize = 255 - "plant-".len() - ".out".len();
/// The `git apply --summary` lines that do more than change a file's contents.
const ODD: [&str; 4] = ["rename ", "copy ", "mode change ", "delete mode "];

/// A plant whose record holds the eight [`FIELDS`], and [`TARGET`] where its proof builds in another
/// test target than the library's, with the values their rules take, in the record's order, and whose
/// patch bytes equal the head commit's.
#[derive(Clone, Debug, PartialEq)]
pub struct Plant {
    record: Object,
    patch: Vec<u8>,
}

fn field<'a>(record: &'a Object, name: &str) -> &'a Value {
    record
        .get(name)
        .unwrap_or_else(|| panic!("a checked record holds {name}"))
}

fn fields(record: &Object) -> bool {
    let held = record.get(TARGET).map(|_| TARGET);
    let wanted: Vec<&str> = FIELDS.iter().copied().chain(held).collect();
    keys(record, &wanted)
}

fn string<'a>(record: &'a Object, name: &str) -> &'a Text {
    match field(record, name) {
        Value::String(text) => text,
        _ => panic!("a checked record's {name} is text"),
    }
}

fn list<'a>(record: &'a Object, name: &str) -> Vec<&'a Text> {
    match field(record, name) {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text,
                _ => panic!("a checked record's {name} holds text"),
            })
            .collect(),
        _ => panic!("a checked record's {name} is a list"),
    }
}

impl Plant {
    /// The plant's name: its directory's name and its record's `id`.
    pub fn id(&self) -> &Text {
        string(&self.record, "id")
    }

    pub fn row(&self) -> &Integer {
        match field(&self.record, "row") {
            Value::Integer(row) => row,
            _ => panic!("a checked record's row is an integer"),
        }
    }

    /// The fix: `commit`, text.
    pub fn fix(&self) -> &Object {
        match field(&self.record, "fix") {
            Value::Object(fix) => fix,
            _ => panic!("a checked record's fix is an object"),
        }
    }

    pub fn files(&self) -> Vec<&Text> {
        list(&self.record, "files")
    }

    pub fn restores(&self) -> &Text {
        string(&self.record, "restores")
    }

    /// The proof's test id: UTF-8 text without NUL.
    pub fn proof(&self) -> &Text {
        string(&self.record, "proof")
    }

    /// The rerun the plant asks for: its proof's test target, [`LIBRARY`] where the record holds none,
    /// and its proof.
    pub fn rerun(&self) -> (Text, Text) {
        let target = match self.record.get(TARGET) {
            Some(Value::String(target)) => target.clone(),
            Some(_) => panic!("a checked record's target is text"),
            None => Text::from(LIBRARY),
        };
        (target, self.proof().clone())
    }

    pub fn expected(&self) -> Vec<&Text> {
        list(&self.record, "expected")
    }

    /// The miss cause, `None` for `null`: an object of `cause` and `evidence` in the record's order.
    pub fn miss_cause(&self) -> Option<&Object> {
        match field(&self.record, "miss_cause") {
            Value::Null => None,
            Value::Object(cause) => Some(cause),
            _ => panic!("a checked record's miss_cause is null or an object"),
        }
    }

    /// The record as `plant.json` holds it, members in its order.
    pub fn record(&self) -> &Object {
        &self.record
    }

    pub fn patch(&self) -> &[u8] {
        &self.patch
    }
}

fn rejected(name: &Text, rule: impl Into<Text>) -> Stop {
    let mut reason = name.clone();
    reason.push_str(": ");
    reason.push_text(&rule.into());
    Stop::rejected(reason)
}

fn unreadable(name: &Text, path: &Path, error: &std::io::Error) -> Stop {
    let mut reason = Text::from_os(path.file_name().unwrap_or_default());
    reason.push_str(" is unreadable: ");
    reason.push_str(&strerror(error));
    rejected(name, reason)
}

/// `opened` returns the handle that [`regular`] checked, so a later replacement of `path` leaves the caller
/// reading the original file.
fn opened(name: &Text, path: &Path) -> Result<Option<File>, Stop> {
    match regular(path, libc::O_NOFOLLOW) {
        Ok(file) => Ok(file),
        Err(error) if ignored(&error) || error.raw_os_error() == Some(libc::ENXIO) => Ok(None),
        Err(error) => Err(unreadable(name, path, &error)),
    }
}

/// The extra byte distinguishes an oversized file from one exactly [`RECORD_BOUND`] bytes long.
fn bounded(name: &Text, path: &Path, file: File) -> Result<Option<Vec<u8>>, Stop> {
    let mut data = Vec::new();
    file.take(RECORD_BOUND as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|error| unreadable(name, path, &error))?;
    Ok((data.len() <= RECORD_BOUND).then_some(data))
}

/// `files_and_record` reads both files and the record, or refuses the pair as the first failing check
/// states.
fn files_and_record(
    name: &Text,
    record: &Path,
    patch: &Path,
) -> Result<(Vec<u8>, Vec<u8>, Value), Stop> {
    let unreadable = |error: &dyn std::fmt::Display| {
        rejected(name, format!("plant.json is unreadable: {error}"))
    };
    let (record_file, patch_file) = match (opened(name, record), opened(name, patch)) {
        (Ok(Some(record_file)), Ok(Some(patch_file))) => (record_file, patch_file),
        (Ok(None), _) | (_, Ok(None)) => {
            return Err(rejected(
                name,
                "plant.json and plant.patch are both required, as regular files",
            ));
        }
        (Err(stop), _) | (_, Err(stop)) => return Err(stop),
    };
    let data = bounded(name, record, record_file)?;
    let patch_bytes = bounded(name, patch, patch_file)?;
    let (Some(data), Some(patch_bytes)) = (data, patch_bytes) else {
        return Err(rejected(
            name,
            format!("plant.json or plant.patch holds more than {RECORD_BOUND} bytes"),
        ));
    };
    let document = std::str::from_utf8(&data).map_err(|error| unreadable(&error))?;
    let value = json::parse_unique(document).map_err(|error| match error {
        json::UniqueError::Repeated(member, _) => {
            let mut reason = Text::from("plant.json is unreadable: repeated member ");
            reason.push_text(&member);
            rejected(name, reason)
        }
        json::UniqueError::Syntax(error) => unreadable(&error),
    })?;
    Ok((data, patch_bytes, value))
}

/// `rules` returns the nine field checks in evaluation order and pairs each result with the sentence
/// its refusal states.
/// `target_name` holds for the name of a test target a record may hold: ASCII letters, digits, `_` and
/// `-` behind a first letter or digit, so the helper reads the name as no option, and another name than
/// [`LIBRARY`], which a record names by holding no target, so each target has one spelling.
fn target_name(value: &Value) -> bool {
    let Value::String(name) = value else {
        return false;
    };
    let Some(name) = name.to_str() else {
        return false;
    };
    name != LIBRARY
        && name.starts_with(|first: char| first.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn rules(name: &Text, record: &Object) -> [(bool, String); 10] {
    let [fix, files, expected, miss] =
        ["fix", "files", "expected", "miss_cause"].map(|key| field(record, key));
    [
        (
            name.len() <= ID_BOUND,
            format!(
                "id holds at most {ID_BOUND} bytes, so the proof's logs plant-<id>.out and \
                 plant-<id>.err are file names"
            ),
        ),
        (
            matches!(field(record, "id"), Value::String(id) if id == name)
                && printable(name)
                && *name == name.strip(),
            "id names the plant's directory in printable ASCII without edge spaces, so campaign takes \
             plant-<id>"
                .to_owned(),
        ),
        (count(field(record, "row")), "row is a positive integer".to_owned()),
        (
            matches!(fix, Value::Object(fix) if keys(fix, &["commit"])
                && fix.get("commit").is_some_and(text)),
            "fix holds a commit".to_owned(),
        ),
        (
            strings(files) && matches!(files, Value::Array(items) if !items.is_empty()),
            "files is a nonempty list of paths".to_owned(),
        ),
        (
            text(field(record, "restores")) && text(field(record, "proof")),
            "restores and proof are nonempty text".to_owned(),
        ),
        (
            argument(field(record, "proof")),
            "proof holds no NUL and is UTF-8 text a process takes as an argument".to_owned(),
        ),
        (
            record.get(TARGET).is_none_or(target_name),
            "target names a test target in letters, digits, `_` and `-` behind a first letter or digit, \
             and a proof of the library's target holds none"
                .to_owned(),
        ),
        (
            strings(expected)
                && matches!(expected, Value::Array(items) if items.iter().all(profile_name)),
            "expected is a list of profile names campaign can take".to_owned(),
        ),
        (
            matches!(miss, Value::Null) || cause(miss),
            "miss_cause is null or a cause with evidence".to_owned(),
        ),
    ]
}

/// `lossy_lines` decodes Git's output as UTF-8 with each invalid sequence replaced by U+FFFD and splits it
/// as Python's `str.splitlines` does.
fn lossy_lines(bytes: &[u8]) -> Vec<String> {
    Text::from(String::from_utf8_lossy(bytes).into_owned())
        .splitlines()
        .iter()
        .map(|line| {
            line.to_str()
                .expect("a decoded line holds no surrogate")
                .to_owned()
        })
        .collect()
}

/// `patch_paths` checks the patch with `git apply --numstat` and `--summary`: it must change some path,
/// exactly the record's files, and only file contents. A `--numstat` that exits nonzero refuses the patch
/// with Git's first error line; the exit code of `--summary` is not read, so a summary that fails with no
/// output passes the patch.
fn patch_paths(
    env: &Environ,
    top: &Path,
    name: &Text,
    mut files: Vec<&Text>,
    patch: &[u8],
) -> Result<(), Stop> {
    let args = |flag: &'static str| [OsStr::new("apply"), OsStr::new(flag)];
    let stats = git::bytes(env, top, &args("--numstat"), patch).map_err(Stop::git)?;
    let mut paths: Vec<Text> = lossy_lines(&stats.stdout)
        .iter()
        .filter(|line| line.matches('\t').count() >= 2)
        .map(|line| Text::from(line.splitn(3, '\t').last().expect("a split yields a part")))
        .collect();
    if stats.code != 0 || paths.is_empty() {
        let err = String::from_utf8_lossy(&stats.stderr).into_owned();
        let lines = lossy_lines(strip_str(&err).as_bytes());
        let first = lines.first().map_or("it changes no path", String::as_str);
        return Err(rejected(name, format!("plant.patch is no patch: {first}")));
    }
    paths.sort();
    files.sort();
    if !paths.iter().eq(files.iter().copied()) {
        let mut reason = Text::from("plant.patch changes ");
        reason.push_text(&Text::join(", ", &paths));
        reason.push_str(", and files names ");
        reason.push_text(&Text::join(", ", files.iter().copied()));
        return Err(rejected(name, reason));
    }
    let Done { stdout, .. } = git::bytes(env, top, &args("--summary"), patch).map_err(Stop::git)?;
    let lines = lossy_lines(&stdout);
    let odd = lines.iter().map(|line| strip_str(line)).find(|line| {
        ODD.iter().any(|prefix| line.starts_with(prefix))
            || (line.starts_with("create mode ") && !line.starts_with("create mode 100644 "))
    });
    if let Some(odd) = odd {
        return Err(rejected(
            name,
            format!("plant.patch does more than change file contents: {odd}"),
        ));
    }
    Ok(())
}

/// `committed` refuses `data`, read at `relative` under the top, unless the output of `git ls-tree`
/// names a regular file of mode 100644 there and the output of `git cat-file blob` for its object equals
/// `data`. Neither exit code is read: a failed read whose output differs reads as a difference from HEAD,
/// and one whose output matches passes. The row's mode, type and object are read, and its path is taken
/// to be `relative`, the one path Git was asked for.
fn committed(
    env: &Environ,
    top: &Path,
    head: &str,
    relative: &str,
    data: &[u8],
) -> Result<(), Stop> {
    let listing = [
        OsStr::new("ls-tree"),
        OsStr::new("-z"),
        OsStr::new(head),
        OsStr::new("--"),
        OsStr::new(relative),
    ];
    let listed = git::text(env, top, &listing).map_err(Stop::git)?.stdout;
    let listed: Vec<&str> = listed.trim_end_matches('\0').split('\0').collect();
    let fields = match listed.as_slice() {
        [only] if !only.is_empty() => words(only).take(4).collect(),
        _ => Vec::new(),
    };
    let blob = match fields.as_slice() {
        ["100644", "blob", object, _] => {
            let show = [
                OsStr::new("cat-file"),
                OsStr::new("blob"),
                OsStr::new(object),
            ];
            Some(git::bytes(env, top, &show, b"").map_err(Stop::git)?.stdout)
        }
        _ => None,
    };
    if blob.as_deref() != Some(data) {
        return Err(Stop::rejected(format!(
            "the plant store differs from HEAD at {relative}; commit the plants first"
        )));
    }
    Ok(())
}

/// `load_plant` reads and checks the plant in `directory`, a directory of the store named `name`, against
/// the head commit `head`.
///
/// # Errors
///
/// The first check that fails, in the order the module states, refuses the plant with its reason; a Git
/// call that cannot run or prints no UTF-8 text is a failure.
pub(super) fn load_plant(
    env: &Environ,
    top: &Path,
    head: &str,
    directory: &Path,
) -> Result<Plant, Stop> {
    let name = Text::from_os(directory.file_name().unwrap_or_default());
    let (record_path, patch_path) = (directory.join("plant.json"), directory.join("plant.patch"));
    let (data, patch, value) = files_and_record(&name, &record_path, &patch_path)?;
    let record = match value {
        Value::Object(record) if fields(&record) => record,
        _ => {
            return Err(rejected(
                &name,
                format!(
                    "plant.json holds exactly the fields {}, and {TARGET} where its proof builds in \
                     another test target than the library's",
                    FIELDS.join(", ")
                ),
            ));
        }
    };
    for (holds, rule) in rules(&name, &record) {
        if !holds {
            return Err(rejected(&name, rule));
        }
    }
    let files = list(&record, "files");
    patch_paths(env, top, &name, files, &patch)?;
    let id = name.to_str().expect("a checked id is ASCII");
    for (file, held) in [("plant.json", &data), ("plant.patch", &patch)] {
        committed(env, top, head, &format!("{STORE}/{id}/{file}"), held)?;
    }
    Ok(Plant { record, patch })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::{field, fields, files_and_record, rules};
    use crate::json::{self, Value};
    use crate::paths::tests::Scratch;
    use crate::text::Text;

    const ID: &str = "i6-later-tenure-epoch";

    fn miss_cause(document: &str) -> Value {
        let Ok(Value::Object(record)) = json::parse_unique(document) else {
            panic!("a plant record is one JSON object with no repeated member");
        };
        assert!(fields(&record), "the record holds exactly its fields");
        for (holds, rule) in rules(&Text::from(ID), &record) {
            assert!(holds, "{rule}");
        }
        field(&record, "miss_cause").clone()
    }

    #[test]
    fn the_stored_record_of_the_later_tenure_plant_holds_a_null_miss_cause() {
        let store = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/plants");
        let plant = store.join(ID);
        let (record, patch) = (plant.join("plant.json"), plant.join("plant.patch"));
        let Ok((stored, _, _)) = files_and_record(&Text::from(ID), &record, &patch) else {
            panic!("the store's loader reads the stored record");
        };
        let stored = String::from_utf8(stored).expect("the loader read UTF-8");
        assert_eq!(miss_cause(&stored), Value::Null);
        let member = r#""miss_cause": null"#;
        assert_eq!(stored.matches(member).count(), 1);
        let property = r#""miss_cause": {"cause": "property", "evidence": "a sentence"}"#;
        let changed = miss_cause(&stored.replace(member, property));
        assert!(matches!(changed, Value::Object(_)), "{changed:?}");
    }

    #[test]
    fn a_record_name_that_changes_to_a_link_during_the_load_yields_no_byte_of_the_links_target() {
        const LOADS: usize = 20_000;
        const LIMIT: Duration = Duration::from_secs(60);
        let scratch = Scratch::new("record-name-changes");
        let [record, patch, outside, next] =
            ["plant.json", "plant.patch", "outside.json", "next"].map(|name| scratch.0.join(name));
        fs::write(&record, "[1]").expect("written");
        fs::write(&patch, "inside").expect("written");
        fs::write(&outside, "[2]").expect("written");
        let done = AtomicBool::new(false);
        let (mut read, mut refused) = (0, 0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    symlink(&outside, &next).expect("linked");
                    fs::rename(&next, &record).expect("renamed");
                    fs::write(&next, "[1]").expect("written");
                    fs::rename(&next, &record).expect("renamed");
                }
            });
            let (mut foreign, mut loads) = (0, 0);
            let started = Instant::now();
            while loads < LOADS || (read == 0 || refused == 0) && started.elapsed() < LIMIT {
                loads += 1;
                match files_and_record(&Text::from(ID), &record, &patch) {
                    Ok((data, ..)) if data == b"[1]" => read += 1,
                    Ok(_) => foreign += 1,
                    Err(_) => refused += 1,
                }
            }
            done.store(true, Ordering::Relaxed);
            assert_eq!(foreign, 0, "loads that read the link's target of {loads}");
        });
        assert!(read > 0 && refused > 0, "read {read} refused {refused}");
    }
}
