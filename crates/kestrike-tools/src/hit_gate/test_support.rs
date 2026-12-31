//! The inputs the cases of the gate's rules share: the checkout's top, the committed manifest and
//! catalog read in place, the revisions and digest of a campaign with its recorded seed and id, and the
//! committed manifest with the open items an approved campaign fills.
//!
//! [`sparse`] sizes the file a case plants at or past a read limit and panics where the soft
//! file-size limit is below the length. [`fitting`] makes the same refusal for a fixture's whole
//! length before a writer's first byte: [`file`] and [`placed_again`] call it, and so do the
//! fixture writers of other modules' test support.

use std::fs::{File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::{MANIFEST, OBLIGATIONS, ObligationIds, obligation_ids};
use crate::hit_gate::Form;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

#[path = "replay_support.rs"]
pub(crate) mod replay_support;

pub(crate) const MAIN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub(crate) const CANDIDATE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
/// A manifest digest of 64 `d`s.
pub(crate) const DIGEST: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
/// The campaign seed of [`DIGEST`], [`MAIN`] and [`CANDIDATE`], recorded from the gate: the first 16 hex
/// digits of the SHA-256 of `<DIGEST>/<MAIN>/<CANDIDATE>`.
pub(crate) const SEED: u64 = 16_124_867_073_825_663_251;
/// The campaign id of [`SEED`], recorded from the gate.
pub(crate) const CAMPAIGN: &str = "hit-gate-dfc7092ba1c56913";
/// The nominal workload's idle cell: workload, phase and permille.
pub(crate) const CELL: (&str, &str, u64) = ("request-weighted", "idle", 0);
pub(crate) const RATE: u64 = 2000;
pub(crate) const REQUESTS: u64 = 25_000;
/// The build environment of [`filled`]: one variable and its value.
pub(crate) const BUILD: [(&str, &str); 1] = [("CARGO_PROFILE_DEV_OPT_LEVEL", "3")];

/// The checkout's top level.
pub(crate) fn top() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The committed manifest, decoded.
pub(crate) fn document() -> Value {
    let path = top().join(MANIFEST);
    let data = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    json::parse(std::str::from_utf8(&data).expect("the manifest is UTF-8"))
        .expect("the manifest is JSON")
}

/// The committed catalog's ids.
pub(crate) fn ids() -> ObligationIds {
    obligation_ids(&top().join(OBLIGATIONS), Form::Text)
        .expect("the committed catalog gives its ids")
}

fn member<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("the manifest holds {key}")),
        other => panic!("{key} is read from an object, not {other:?}"),
    }
}

fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

/// The committed manifest with the open items an approved campaign fills: the x86-64 platform supported,
/// the offered rate, the build environment, the protocol's counts and tolerances, the recovery's `n_max`
/// and a qualified preservation, and no workload blocked. The phases other than idle and the recovery stay
/// blocked, since no receipt binds their evidence.
pub(crate) fn filled() -> Value {
    let mut document = document();
    let platform = member(member(&mut document, "platforms"), "x86_64-nitro-ebs");
    object(platform).insert("supported", Value::Bool(true));
    let q = object(member(&mut document, "qualification"));
    q.insert("offered_rate", Value::Integer(Integer::from(RATE)));
    let mut build = Object::new();
    for (name, value) in BUILD {
        build.insert(name, Value::String(Text::from(value)));
    }
    q.insert("build_environment", Value::Object(build));
    let protocol = format!(
        r#"{{"null_blocks": 2, "blocks": 2, "repeats": 1, "requests": {REQUESTS}, "max_lag_us": 1000,
            "position_hits": 1000, "max_non_hits": 100, "band_coverage": 0.5,
            "tolerance_ms": {{"p90": 0.05, "p99": 0.2}}}}"#
    );
    q.insert(
        "protocol",
        json::parse(&protocol).expect("the protocol is JSON"),
    );
    let workloads = object(
        q.get_mut("workloads")
            .expect("the qualification holds workloads"),
    );
    let names: Vec<Text> = workloads.iter().map(|(name, _)| name.clone()).collect();
    for name in &names {
        let workload = workloads.get_mut(name.to_str().expect("a workload's name is UTF-8"));
        object(workload.expect("the workload stands"))
            .remove("blocked")
            .expect("each workload of the committed manifest is blocked");
    }
    let recovery = object(
        q.get_mut("recovery")
            .expect("the qualification holds a recovery"),
    );
    recovery.insert("n_max", Value::Integer(Integer::from(1_u64 << 28)));
    let preservation = object(
        q.get_mut("preservation")
            .expect("the qualification holds a preservation"),
    );
    preservation.insert("qualified", Value::Bool(true));
    document
}

/// `plain` is whether `shown` is printable ASCII with no single quote, no double quote and no
/// backslash. Python's `repr` writes such a text between single quotes with each character as it
/// stands.
pub(crate) fn plain(shown: &str) -> bool {
    shown
        .bytes()
        .all(|byte| (b' '..=b'~').contains(&byte) && !b"'\"\\".contains(&byte))
}

/// `plain_scratch` makes a scratch directory whose name holds `label`, so an expected sentence can
/// splice the directory's displayed path between single quotes.
///
/// # Panics
///
/// `plain_scratch` panics, naming the path, where [`plain`] is false for the displayed path, as it
/// is under a temporary directory whose path contains a single quote, a double quote, a backslash or
/// a byte outside printable ASCII.
pub(crate) fn plain_scratch(label: &str) -> Scratch {
    let scratch = Scratch::new(label);
    let shown = scratch.0.display().to_string();
    assert!(
        plain(&shown),
        "the scratch path {shown} is printable ASCII with no single quote, double quote or backslash"
    );
    scratch
}

/// `sparse` uses `File::set_len` to resize `file` to `len` bytes; any added region reads as zeros.
///
/// The runner's soft file-size limit (`RLIMIT_FSIZE`) must admit `len` bytes: a case that plants a
/// file one byte past [`READ_LIMIT`](super::READ_LIMIT) needs a runner whose limit lies above the
/// read limit. Extending a file past `RLIMIT_FSIZE` raises SIGXFSZ, whose default action ends the
/// whole test process, so `sparse` reads the limit before it extends the file.
///
/// # Panics
///
/// `sparse` panics, which fails the calling case alone, where the soft file-size limit is below
/// `len`, `len` exceeds `usize::MAX`, or `File::set_len` returns an error.
pub(crate) fn sparse(file: &File, len: u64) {
    let length = usize::try_from(len).expect("a file's length fits usize");
    if let Err(error) = crate::fixtures::fits(length) {
        panic!(
            "the case needs a runner whose soft file-size limit (RLIMIT_FSIZE) admits a file of \
             {len} bytes: {error}"
        );
    }
    file.set_len(len)
        .unwrap_or_else(|error| panic!("the file takes {len} bytes: {error}"));
}

/// `fitting` panics, which fails the calling case alone, when the soft file size limit forbids a
/// file of `len` bytes at `path`. A write past that limit raises SIGXFSZ, whose default action ends
/// the whole test process.
pub(crate) fn fitting(path: &Path, len: usize) {
    if let Err(error) = crate::fixtures::fits(len) {
        panic!(
            "{}: a fixture of {len} bytes needs a higher soft file size limit: {error}",
            path.display()
        );
    }
}

/// `file` creates the file at `path` with the mode 0600 and writes `bytes` to it. `file` checks
/// `bytes.len()` through [`fitting`] before opening `path`, so a refused length leaves `path`
/// unchanged.
///
/// # Panics
///
/// `file` panics where [`fitting`] does, where an entry stands at `path`, and where the create,
/// the write or the change of mode returns an error.
pub(crate) fn file(path: &Path, bytes: &[u8]) {
    fitting(path, bytes.len());
    let mut made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    made.write_all(bytes).expect("the file is written");
    made.set_permissions(Permissions::from_mode(0o600))
        .expect("the file's mode is set");
}

/// `placed_again` removes the file at `path` and makes it anew through [`file`], which sets the
/// mode 0600 regardless of the previous file's mode. `placed_again` checks `bytes.len()` through
/// [`fitting`] before the removal, so a length refused at that check leaves `path` unchanged.
pub(crate) fn placed_again(path: &Path, bytes: &[u8]) {
    fitting(path, bytes.len());
    std::fs::remove_file(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file(path, bytes);
}

/// The thread's limit under which a case runs a command whose reservation is to fail. The committed
/// catalog, the largest file a command reads in place, is smaller.
pub(crate) const UNFIT_LIMIT: usize = 16 << 20;

/// The greatest power of two that [`UNFIT_LIMIT`] admits. A writer that takes an escaped text in
/// small parts grows its buffer by doubling, to such a size. An escaped text that is to be written
/// under the limit stays under this size, and one that is not passes the limit.
pub(crate) const UNFIT_BUFFER: usize = 1 << UNFIT_LIMIT.ilog2();

/// The count of zeros whose parsed array requires a reservation of more than twice [`UNFIT_LIMIT`]:
/// each takes the size of a [`Value`]. A zero and its comma are two bytes of text, so the array's
/// text stays under half of the limit.
pub(crate) const UNFIT_ZEROS: usize = 2 * UNFIT_LIMIT / size_of::<Value>() + 1;

/// The text of `object` with a first member `key` of an array of [`UNFIT_ZEROS`] zeros: for a small
/// `object` a read under [`UNFIT_LIMIT`] takes the file, and the parse finds no room for the array.
/// Where `object` holds `key` again, a read that gives a repeated key its last value returns the
/// value that `object` holds for it, at the place of the padded member, which stays first. The text
/// of an array of `n` zeros has `2 * n + 1` bytes, about an eighth of the limit where a [`Value`]
/// takes 32 bytes: from a limit of 64 MiB on it passes 8 MiB, and a caller that writes it to a file
/// has to ask for its size ahead, as [`fitting`] does.
///
/// # Panics
///
/// `padded` panics where `object` opens with another byte than `{`, where `key` holds a character
/// that JSON escapes, since it writes `key` as given, and where the committed catalog no longer fits
/// under the limit, since a command that reads it in place would then refuse the catalog and never
/// reach the padding.
pub(crate) fn padded(object: &str, key: &str) -> String {
    assert!(
        !key.contains(|c| matches!(c, '"' | '\\' | '\0'..='\x1f')),
        "the key {key:?} holds a character that JSON escapes"
    );
    let catalog = std::fs::metadata(top().join(OBLIGATIONS))
        .expect("the committed catalog stands")
        .len();
    assert!(
        usize::try_from(catalog).is_ok_and(|catalog| catalog < UNFIT_LIMIT),
        "the committed catalog holds {catalog} bytes, which no longer fit under the limit of \
         {UNFIT_LIMIT} bytes: raise UNFIT_LIMIT, which the count of zeros follows"
    );
    let rest = object.strip_prefix('{').expect("an object's text");
    let comma = if rest.trim_start().starts_with('}') {
        ""
    } else {
        ","
    };
    let zeros = vec!["0"; UNFIT_ZEROS].join(",");
    format!("{{\"{key}\": [{zeros}]{comma} {rest}")
}

/// The member that [`repeated`] plants and then spells as the repeated key.
const SECOND: &str = "the-second-spelling";

fn nested(value: &Value, root: bool) -> Option<&Object> {
    match value {
        Value::Object(members) if !root && !members.is_empty() => Some(members),
        Value::Object(members) => members.iter().find_map(|(_, value)| nested(value, false)),
        Value::Array(items) => items.iter().find_map(|value| nested(value, false)),
        _ => None,
    }
}

fn planted(members: &Object, ahead: bool) -> Object {
    let mut found = Object::new();
    if ahead {
        found.insert(SECOND, Value::Null);
    }
    for (key, value) in members.iter() {
        found.insert(key.clone(), value.clone());
    }
    if !ahead {
        found.insert(SECOND, Value::Null);
    }
    found
}

fn planted_below(value: &Value, root: bool, done: &mut bool, ahead: bool) -> Value {
    match value {
        Value::Object(members) if !root && !*done && !members.is_empty() => {
            *done = true;
            Value::Object(planted(members, ahead))
        }
        Value::Object(members) => {
            let mut found = Object::new();
            for (key, value) in members.iter() {
                found.insert(key.clone(), planted_below(value, false, done, ahead));
            }
            Value::Object(found)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|value| planted_below(value, false, done, ahead))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `repeated` returns four texts of the object `sound`, each with one key spelled twice, beside
/// that key as [`Text::repr`] writes it. Two texts repeat the first key of the top level, and two
/// repeat the first key of the first nonempty object in a depth-first traversal below the root.
/// In each pair the second spelling holds null and stands once ahead of the object's members and
/// once behind them.
///
/// # Panics
///
/// `repeated` panics unless `sound` is a nonempty object containing a nonempty nested object. It
/// also panics unless each planted document's serialized text contains exactly one occurrence of
/// `"the-second-spelling": null`.
pub(crate) fn repeated(sound: &Value) -> Vec<(String, String)> {
    let Value::Object(top) = sound else {
        panic!("the sound document is an object");
    };
    let first = |members: &Object| {
        let (key, _) = members.iter().next().expect("the object holds a member");
        key.clone()
    };
    let below = nested(sound, true).expect("the sound document nests an object");
    let spelled = |key: &Text| format!("{}: null", json::line(&Value::String(key.clone())));
    let mark = spelled(&Text::from(SECOND));
    let mut texts = Vec::new();
    for (key, deep) in [(first(top), false), (first(below), true)] {
        for ahead in [true, false] {
            let document = if deep {
                planted_below(sound, true, &mut false, ahead)
            } else {
                Value::Object(planted(top, ahead))
            };
            let line = json::line(&document);
            assert_eq!(line.matches(&mark).count(), 1, "{SECOND} stands once");
            texts.push((line.replace(&mark, &spelled(&key)), key.repr()));
        }
    }
    texts
}

#[cfg(test)]
#[path = "test_support_tests.rs"]
mod tests;
