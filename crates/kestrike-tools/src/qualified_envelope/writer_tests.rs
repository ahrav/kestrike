//! Each recorded row holds a run's arguments, its environment, the files it plants over the document's
//! layout and the script's outcome: the envelope text, the refusal sentence plus, when present, the
//! text of the error it was raised from, or the exception it raised. A row plants its files into a
//! fresh scratch top and a fresh directory of its own, runs the writer with each marker replaced by its
//! directory, and compares the outcome with each directory written back as its marker.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch as Owned;
use crate::python::{hexdigest, truthy};
use crate::qualified_envelope::records::{checkout_path, exhausted};
use crate::qualified_envelope::{
    ACCELERATORS, Accel, Args, AsanArgs, Basis, Domain, QemuArgs, Refusal, Run, deadline_gaps,
    envelope, envelope_text, measurement_gaps,
};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("envelope_recorded.json"))
        .expect("the recorded document is JSON")
});

fn document() -> &'static Object {
    object(&RECORDED, "the recorded document")
}

fn object<'a>(value: &'a Value, what: &str) -> &'a Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{what} is an object, not {other:?}"),
    }
}

fn text<'a>(value: &'a Value, what: &str) -> &'a Text {
    match value {
        Value::String(text) => text,
        other => panic!("{what} is a string, not {other:?}"),
    }
}

fn list<'a>(value: &'a Value, what: &str) -> &'a [Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{what} is a list, not {other:?}"),
    }
}

fn utf8(text: &Text) -> &str {
    text.to_str().expect("the document's texts are UTF-8")
}

#[derive(Debug)]
enum Recorded {
    Envelope(&'static str),
    Refuses {
        sentence: &'static str,
        cause: Option<Cause>,
    },
    Raises(&'static str),
}

#[derive(Debug)]
struct Cause {
    text: &'static str,
    class: &'static str,
    errno: Option<i32>,
}

struct Row {
    group: &'static str,
    name: &'static str,
    domain: Domain,
    args: &'static Object,
    environ: &'static Object,
    measurement: &'static Text,
    plants: &'static [Value],
    recorded: Recorded,
}

fn rows() -> Vec<Row> {
    let rows = document().get("rows").expect("the document holds its rows");
    list(rows, "the rows")
        .iter()
        .map(|row| {
            let row = object(row, "a row");
            let member = |key: &str| {
                row.get(key)
                    .unwrap_or_else(|| panic!("a row holds {key}: {row:?}"))
            };
            let field = |key: &str| row.get(key).map(|value| utf8(text(value, key)));
            let name = utf8(text(member("row"), "a row's name"));
            let recorded = match (field("envelope"), field("refuses"), field("raises")) {
                (Some(written), None, None) => Recorded::Envelope(written),
                (None, Some(sentence), None) => Recorded::Refuses {
                    sentence,
                    cause: field("cause").map(|cause| Cause {
                        text: cause,
                        class: field("cause_type").expect("a cause names its class"),
                        errno: row.get("errno").map(|errno| match errno {
                            Value::Integer(errno) => {
                                errno.to_string().parse().expect("an errno fits an i32")
                            }
                            other => panic!("an errno is an integer, not {other:?}"),
                        }),
                    }),
                },
                (None, None, Some(raised)) => Recorded::Raises(raised),
                _ => panic!("the row {name} holds one outcome"),
            };
            Row {
                group: utf8(text(member("group"), "a row's group")),
                name,
                domain: Domain::from_name(utf8(text(member("domain"), "a domain")))
                    .expect("a recorded domain is asan or qemu"),
                args: object(member("args"), "a row's arguments"),
                environ: object(member("environ"), "a row's environment"),
                measurement: text(member("measurement"), "a row's measurement"),
                plants: list(member("plants"), "a row's plants"),
                recorded,
            }
        })
        .collect()
}

/// `top` and `case` stand side by side inside `owned`, which the case made and removes.
struct Scratch {
    top: PathBuf,
    case: PathBuf,
    locked: Vec<PathBuf>,
    _owned: Owned,
}

impl Scratch {
    fn new() -> Self {
        Self::within(Owned::new("envelope"))
    }

    fn within(owned: Owned) -> Self {
        let made = |name: &str| {
            let made = owned.0.join(name);
            DirBuilder::new()
                .mode(0o700)
                .create(&made)
                .expect("a scratch directory is made");
            made
        };
        Self {
            top: made("top"),
            case: made("case"),
            locked: Vec::new(),
            _owned: owned,
        }
    }

    fn place(&self, written: &Text) -> Text {
        written
            .replace(&Text::from("<top>"), &Text::from_os(self.top.as_os_str()))
            .replace(&Text::from("<case>"), &Text::from_os(self.case.as_os_str()))
    }

    /// `path` panics for a planted path outside the two directories or with a `..` step.
    fn path(&self, written: &Text) -> PathBuf {
        let inside = ["<top>/", "<case>/"]
            .iter()
            .any(|marker| written.as_bytes().starts_with(marker.as_bytes()));
        let stepped = written
            .as_bytes()
            .split(|&byte| byte == b'/')
            .any(|name| name == b"..");
        assert!(
            inside && !stepped,
            "a plant stays in its directories: {written}"
        );
        self.target(written)
    }

    fn target(&self, written: &Text) -> PathBuf {
        PathBuf::from(
            self.place(written)
                .to_os()
                .expect("a planted path is encodable"),
        )
    }

    /// `mark` writes each directory back as its marker in a sentence or a returned path. A fault that
    /// writes its path through `repr` matches the raw spelling where the directories' names hold no
    /// quote and no backslash.
    fn mark(&self, written: &Text) -> String {
        written
            .replace(&Text::from_os(self.top.as_os_str()), &Text::from("<top>"))
            .replace(&Text::from_os(self.case.as_os_str()), &Text::from("<case>"))
            .to_string()
    }

    /// `mark_json` writes each directory back as its marker in an envelope's text, which spells the
    /// directories as JSON escapes them.
    fn mark_json(&self, written: &str) -> String {
        let escaped = |path: &Path| {
            let quoted = json::text(&Value::String(Text::from_os(path.as_os_str())));
            quoted[1..quoted.len() - 1].to_owned()
        };
        written
            .replace(&escaped(&self.top), "<top>")
            .replace(&escaped(&self.case), "<case>")
    }

    fn plant(&mut self, plant: &Value) {
        let plant = object(plant, "a plant");
        let path = self.path(text(
            plant.get("path").expect("a plant names its path"),
            "a path",
        ));
        let parent = path.parent().expect("a planted path has a parent");
        let directories = || {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .expect("a plant's parent is made");
        };
        let set = |key: &str| match plant.get(key) {
            None => false,
            Some(Value::Bool(true)) => true,
            Some(other) => panic!("the plant's {key} is true, not {other:?}"),
        };
        if let Some(bytes) = plant
            .get("text")
            .map(|written| utf8(text(written, "a planted text")).as_bytes().to_vec())
            .or_else(|| plant.get("hex").map(|written| unhex(text(written, "hex"))))
        {
            directories();
            if fs::symlink_metadata(&path).is_ok() {
                fs::remove_file(&path).expect("the layout's file is removed");
            }
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .and_then(|mut file| file.write_all(&bytes))
                .expect("a planted file is written");
        } else if set("remove") {
            let status = fs::symlink_metadata(&path).expect("a removed entry stands");
            if status.is_dir() {
                fs::remove_dir_all(&path).expect("a directory is removed");
            } else {
                fs::remove_file(&path).expect("a file is removed");
            }
        } else if set("directory") {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&path)
                .expect("a planted directory is made");
        } else if let Some(target) = plant.get("link") {
            directories();
            symlink(self.target(text(target, "a link's target")), &path).expect("a link is made");
        } else if let Some(Value::Integer(mode)) = plant.get("mode") {
            let mode = mode.to_string().parse().expect("a mode fits a u32");
            fs::set_permissions(&path, Permissions::from_mode(mode)).expect("a mode is set");
            self.locked.push(path);
        } else {
            panic!("a plant names one action: {plant:?}");
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for path in &self.locked {
            let _ = fs::set_permissions(path, Permissions::from_mode(0o700));
        }
    }
}

fn unhex(written: &Text) -> Vec<u8> {
    let digits = utf8(written).as_bytes();
    assert!(digits.len().is_multiple_of(2), "hex digits come in pairs");
    digits
        .chunks(2)
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).expect("hex digits"), 16)
                .expect("hex digits")
        })
        .collect()
}

/// `locks` flags a row with a plant of a `mode` key, so `found` skips it where the effective user id
/// is 0, whose reads ignore the mode.
fn locks(row: &Row) -> bool {
    row.plants
        .iter()
        .any(|plant| object(plant, "a plant").get("mode").is_some())
}

fn superuser() -> bool {
    // SAFETY: `geteuid` reads the calling process's effective user id and has no preconditions.
    unsafe { libc::geteuid() == 0 }
}

/// The writer's outcome on a row, each scratch path written as its marker: the envelope's text, the
/// refusal's sentence, or the fault's display text.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Envelope(String),
    Sentence(String),
    Fault(String),
}

fn arguments(row: &Row, scratch: &Scratch) -> Args {
    let word = |name: &str| {
        scratch.place(text(
            row.args.get(name).expect("a row holds each argument"),
            name,
        ))
    };
    let number = |name: &str| match row.args.get(name) {
        Some(Value::Integer(number)) => number.clone(),
        other => panic!("the argument {name} is an integer, not {other:?}"),
    };
    match row.domain {
        Domain::Asan => Args::Asan(AsanArgs {
            record: word("record"),
            bindings: word("bindings"),
            target: word("target"),
            rustflags: word("rustflags"),
            sanitizer: word("sanitizer"),
            compilers: word("compilers"),
            configure: word("configure"),
            archives: word("archives"),
            lineage: word("lineage"),
            runtime: word("runtime"),
            rustc: word("rustc"),
            llvm: word("llvm"),
            build_minutes: number("build_minutes"),
            run_minutes: number("run_minutes"),
        }),
        Domain::Qemu => Args::Qemu(QemuArgs {
            artifact: word("artifact"),
            compilers: word("compilers"),
            configure: word("configure"),
            lineage: word("lineage"),
            host_kernel: word("host_kernel"),
            host_machine: word("host_machine"),
            runner: word("runner"),
            accel: Accel::from_name(utf8(&word("accel")))
                .expect("a recorded accelerator is kvm or tcg"),
            inputs: word("inputs"),
            executable: word("executable"),
            initrd: word("initrd"),
            cpus: number("cpus"),
            memory_mib: number("memory_mib"),
            backing_mib: number("backing_mib"),
            handshake_minutes: number("handshake_minutes"),
            run_minutes: number("run_minutes"),
        }),
    }
}

/// The writer's outcome on `row` over its own scratch directories, or `None` for a row that `locks`
/// where the effective user is the superuser.
fn found(row: &Row) -> Option<Found> {
    if locks(row) && superuser() {
        eprintln!(
            "the row {} plants an unreadable entry and is skipped for the superuser",
            row.name
        );
        return None;
    }
    Some(found_in(row, Scratch::new()))
}

fn found_in(row: &Row, mut scratch: Scratch) -> Found {
    let layout = document()
        .get("layout")
        .expect("the document holds its layout");
    for plant in list(layout, "the layout").iter().chain(row.plants) {
        scratch.plant(plant);
    }
    let variable = |name: &str| row.environ.get(name).map(|value| text(value, name).clone());
    let run = Run {
        attempt: variable("GITHUB_RUN_ATTEMPT"),
        id: variable("GITHUB_RUN_ID"),
    };
    let outcome = envelope(
        &arguments(row, &scratch),
        &scratch.top,
        &run,
        &scratch.place(row.measurement),
    );
    match outcome {
        Ok(written) => Found::Envelope(scratch.mark_json(&envelope_text(&written))),
        Err(Refusal::Sentence(sentence)) => Found::Sentence(scratch.mark(&sentence)),
        Err(Refusal::Fault(fault)) => {
            Found::Fault(scratch.mark(&Text::from(fault.to_string().as_str())))
        }
    }
}

const LONG_NAME: &str = concat!(
    "the status of <case>/",
    "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
    "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
    "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
    "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
    " is unread: File name too long (os error 36)"
);

/// The rows on which the writer's outcome differs from the script's, each with the writer's outcome: a
/// fault where the script raised, or where it computed on an inventory entry whose deadline is a float,
/// a sentence where the script's recursion ended it, and a code point unassigned in Unicode 13.0
/// written as itself.
const OTHERWISE: [(&str, &str, Expected); 35] = [
    (
        "an inventory member nested past 1000 levels",
        "RecursionError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json is no JSON: nesting deeper than the reader takes at byte 2041",
        ),
    ),
    (
        "a handshake deadline gap and an inventory member nested past 1000 levels",
        "RecursionError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json is no JSON: nesting deeper than the reader takes at byte 2041",
        ),
    ),
    (
        "a runtime path whose last name is 256 bytes",
        "OSError: ",
        Expected::Fault(LONG_NAME),
    ),
    (
        "an installs directory that cannot be searched",
        "PermissionError: ",
        Expected::Fault(
            "the status of <top>/crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2 is unread: Permission denied (os error 13)",
        ),
    ),
    (
        "an outputs directory that cannot be searched",
        "PermissionError: ",
        Expected::Fault(
            "the status of <top>/crates/spdk-sys/src/generated/outputs/649a72e0cb52d21e/bindings.rs is unread: Permission denied (os error 13)",
        ),
    ),
    (
        "committed bindings that are no UTF-8",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "<top>/crates/spdk-sys/src/generated/outputs/649a72e0cb52d21e/bindings.rs holds bytes that are no UTF-8",
        ),
    ),
    (
        "committed bindings that are no UTF-8 and another generator digest",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "<top>/crates/spdk-sys/src/generated/outputs/649a72e0cb52d21e/bindings.rs holds bytes that are no UTF-8",
        ),
    ),
    (
        "an inputs path holding a NUL",
        "ValueError: ",
        Expected::Fault(
            "the path '<case>/guest-inputs.env\\x00' holds a code point the file system cannot encode",
        ),
    ),
    (
        "an initrd path holding a lone surrogate",
        "UnicodeEncodeError: ",
        Expected::Fault(
            "the path '<case>/guest-initrd.img\\ud800' holds a code point the file system cannot encode",
        ),
    ),
    (
        "a record path holding a lone surrogate",
        "UnicodeEncodeError: ",
        Expected::Fault(
            "the path '<case>/installs/x86_64-unknown-linux-gnu-native-asan\\ud800' holds a code point the file system cannot encode",
        ),
    ),
    (
        "a runtime under a directory that cannot be searched",
        "PermissionError: ",
        Expected::Fault(
            "the status of <case>/locked/librustc-nightly_rt.asan.a is unread: Permission denied (os error 13)",
        ),
    ),
    (
        "a record that is no UTF-8",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds bytes that are no UTF-8",
        ),
    ),
    (
        "bindings that are no UTF-8",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "<case>/outputs/cebb931293040bd0/bindings.rs holds bytes that are no UTF-8",
        ),
    ),
    (
        "a record path holding a NUL",
        "ValueError: ",
        Expected::Fault(
            "the path '<case>/installs/x86_64-unknown-linux-gnu-native-asan\\x00' holds a code point the file system cannot encode",
        ),
    ),
    (
        "an artifact reference that is a list",
        "AttributeError: ",
        Expected::Fault(
            "the artifact reference <case>/artifact.json holds list, where a record is required",
        ),
    ),
    (
        "an artifact reference that is a text",
        "AttributeError: ",
        Expected::Fault(
            "the artifact reference <case>/artifact.json holds str, where a record is required",
        ),
    ),
    (
        "an artifact reference naming a code point unassigned in Unicode 13.0",
        "the artifact reference names install record '\\u0378', which <top>/crates/spdk-sys/src/generated/installs lacks",
        Expected::Sentence(
            "the artifact reference names install record '\u{378}', which <top>/crates/spdk-sys/src/generated/installs lacks",
        ),
    ),
    (
        "a committed record that is no UTF-8",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "<top>/crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2 holds bytes that are no UTF-8",
        ),
    ),
    (
        "a runtime under a directory that cannot be searched and an absent record",
        "PermissionError: ",
        Expected::Fault(
            "the status of <case>/locked/librustc-nightly_rt.asan.a is unread: Permission denied (os error 13)",
        ),
    ),
    (
        "a record that is no UTF-8 and absent bindings",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds bytes that are no UTF-8",
        ),
    ),
    (
        "bindings that are no UTF-8 and another target",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "<case>/outputs/cebb931293040bd0/bindings.rs holds bytes that are no UTF-8",
        ),
    ),
    (
        "an artifact reference that is a list and a stale lineage",
        "AttributeError: ",
        Expected::Fault(
            "the artifact reference <case>/artifact.json holds list, where a record is required",
        ),
    ),
    (
        "a committed record that is no UTF-8 and a stale lineage",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "<top>/crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2 holds bytes that are no UTF-8",
        ),
    ),
    (
        "a handshake deadline gap and an absent inventory",
        "FileNotFoundError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json under the top is unread: No such file or directory (os error 2)",
        ),
    ),
    (
        "an absent inventory and another runner",
        "FileNotFoundError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json under the top is unread: No such file or directory (os error 2)",
        ),
    ),
    (
        "a measurement member nested past 1000 levels",
        "RecursionError: ",
        Expected::Sentence(
            "unreadable measurement <case>/measurement.json: nesting deeper than the reader takes at byte 1187",
        ),
    ),
    (
        "an artifact member nested past 1000 levels",
        "RecursionError: ",
        Expected::Sentence(
            "unreadable artifact reference <case>/artifact.json: nesting deeper than the reader takes at byte 1473",
        ),
    ),
    (
        "an absent inventory",
        "FileNotFoundError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json under the top is unread: No such file or directory (os error 2)",
        ),
    ),
    (
        "an unreadable inventory",
        "PermissionError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json under the top is unread: Permission denied (os error 13)",
        ),
    ),
    (
        "an inventory that is no UTF-8",
        "UnicodeDecodeError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json holds bytes that are no UTF-8",
        ),
    ),
    (
        "an inventory that is no JSON",
        "JSONDecodeError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json is no JSON: expected a key at byte 1",
        ),
    ),
    (
        "an inventory that is a list",
        "TypeError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json holds list, where a record is required",
        ),
    ),
    (
        "an inventory without qemu",
        "KeyError: ",
        Expected::Fault(
            "the inventory's qemu entry is unread: scripts/test-inventory.json holds no qemu member",
        ),
    ),
    (
        "an inventory whose qemu entry is a list",
        "TypeError: ",
        Expected::Fault("the inventory's qemu entry holds list, where a record is required"),
    ),
    (
        "an inventory with a float deadline",
        "{",
        Expected::Fault(
            "the inventory's qemu entry.namespace_cases[0].deadline_seconds holds 30.5, where an integer is required",
        ),
    ),
];

#[derive(Clone, Copy, Debug)]
enum Expected {
    Fault(&'static str),
    Sentence(&'static str),
}

/// `TAILS` maps row names to the text the writer places behind the colon: the JSON reader's error.
const TAILS: [(&str, &str); 5] = [
    (
        "a measurement path holding a NUL",
        "the path holds a code point the file system cannot encode",
    ),
    (
        "an artifact path holding a NUL",
        "the path holds a code point the file system cannot encode",
    ),
    (
        "an unreadable artifact reference",
        "expected a key at byte 1",
    ),
    ("a measurement that is no JSON", "expected a key at byte 1"),
    (
        "a measurement with an integer of 4301 digits",
        "an integer of more digits than the reader takes at byte 189",
    ),
];

/// `reason` returns the writer's error text behind the colon for a recorded cause: the system's text
/// of an errno, the writer's text of bytes that are no UTF-8, or the row's entry in [`TAILS`].
fn reason(row: &Row, cause: &Cause) -> Option<String> {
    match (cause.errno, cause.class) {
        (Some(errno), _) => Some(io::Error::from_raw_os_error(errno).to_string()),
        (None, "UnicodeDecodeError") => Some("the bytes are no UTF-8".to_owned()),
        _ => TAILS
            .iter()
            .find(|(name, _)| *name == row.name)
            .map(|(_, tail)| (*tail).to_owned()),
    }
}

fn script(recorded: &Recorded) -> &'static str {
    match recorded {
        Recorded::Envelope(written) => written,
        Recorded::Refuses { sentence, .. } => sentence,
        Recorded::Raises(raised) => raised,
    }
}

/// `checked` compares the writer's outcome on `row` with the script's. For a row of [`OTHERWISE`] it
/// requires the script's outcome to start with the entry's second member and the writer's to equal
/// the entry's third.
fn checked(row: &Row) -> Option<Result<Found, String>> {
    found(row).map(|found| judged(row, found))
}

fn judged(row: &Row, found: Found) -> Result<Found, String> {
    let otherwise = OTHERWISE.iter().find(|(name, _, _)| *name == row.name);
    let agrees = match (otherwise, &row.recorded, &found) {
        (Some((_, start, expected)), recorded, found) => {
            script(recorded).starts_with(start)
                && match (expected, found) {
                    (Expected::Fault(fault), Found::Fault(written)) => written == fault,
                    (Expected::Sentence(sentence), Found::Sentence(written)) => written == sentence,
                    _ => false,
                }
        }
        (None, Recorded::Envelope(recorded), Found::Envelope(written)) => written == recorded,
        (
            None,
            Recorded::Refuses {
                sentence,
                cause: None,
            },
            Found::Sentence(written),
        ) => written == sentence,
        (
            None,
            Recorded::Refuses {
                sentence,
                cause: Some(cause),
            },
            Found::Sentence(written),
        ) => {
            let head = sentence
                .strip_suffix(cause.text)
                .expect("a sentence ends with the text of its cause");
            written
                .strip_prefix(head)
                .is_some_and(|rest| reason(row, cause).is_some_and(|reason| rest == reason))
        }
        (None, _, _) => false,
    };
    if agrees {
        Ok(found)
    } else {
        Err(format!(
            "the row {} ({}) gives {found:?} where the script gives {:?}",
            row.name, row.group, row.recorded
        ))
    }
}

fn group(group: &str) -> Vec<(&'static str, Option<Found>)> {
    let rows: Vec<Row> = rows()
        .into_iter()
        .filter(|row| row.group == group)
        .collect();
    assert!(!rows.is_empty(), "the document holds rows of {group}");
    rows.iter()
        .map(|row| {
            let found = checked(row)
                .map(|outcome| outcome.unwrap_or_else(|difference| panic!("{difference}")));
            (row.name, found)
        })
        .collect()
}

#[test]
fn every_recorded_row_gives_the_script_s_outcome_or_its_stated_difference() {
    let rows = rows();
    let outcomes: Vec<Option<Result<Found, String>>> = rows.iter().map(checked).collect();
    let skipped = outcomes.iter().filter(|outcome| outcome.is_none()).count();
    let differences: Vec<String> = outcomes
        .into_iter()
        .flatten()
        .filter_map(Result::err)
        .collect();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    if superuser() {
        assert_eq!(skipped, rows.iter().filter(|row| locks(row)).count());
    } else {
        assert_eq!(
            skipped, 0,
            "every row runs for a user other than the superuser"
        );
    }
    assert_eq!(rows.len(), 222);
    for (name, _, _) in OTHERWISE {
        let named = rows.iter().filter(|row| row.name == name).count();
        assert_eq!(named, 1, "the row {name} stands once");
    }
    let raised = rows
        .iter()
        .filter(|row| matches!(row.recorded, Recorded::Raises(raised) if !raised.is_empty()))
        .count();
    assert_eq!(
        raised, 33,
        "every row the script raised on stands in OTHERWISE"
    );
}

/// A row run under a scratch parent whose name JSON escapes, or whose name is no UTF-8, gives the
/// script's outcome with each directory written back as its marker.
#[test]
fn the_markers_stand_for_directories_whose_names_need_escapes() {
    let rows = rows();
    let row = |name: &str| {
        rows.iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("the document holds the row {name}"))
    };
    let undecoded = Owned::new("envelope-undecoded");
    let parent = undecoded.0.join(OsStr::from_bytes(b"n\xff"));
    DirBuilder::new()
        .mode(0o700)
        .create(&parent)
        .expect("the parent is made");
    for name in [
        "the asan envelope",
        "the qemu envelope",
        "a missing runtime",
    ] {
        for owned in [
            Owned::new("envelope-\"quoted\\back\u{e9}"),
            Owned::under(&parent, "envelope"),
        ] {
            let shown = owned.0.display().to_string();
            let found = found_in(row(name), Scratch::within(owned));
            judged(row(name), found).unwrap_or_else(|difference| panic!("{shown}: {difference}"));
        }
    }
}

/// An allocation failure carries no errno and faults; the system's `ENOMEM` reads as a failed read.
#[test]
fn a_read_buffer_that_cannot_be_allocated_is_told_from_the_system_s_enomem() {
    assert!(exhausted(&io::Error::from(io::ErrorKind::OutOfMemory)));
    assert!(!exhausted(&io::Error::from_raw_os_error(libc::ENOMEM)));
    assert!(!exhausted(&io::Error::from_raw_os_error(libc::EIO)));
}

const HEADER: &str = "0000000000000000000000000000000000000000000000000000000000000001";
const GENERATOR: &str = "0000000000000000000000000000000000000000000000000000000000000002";
const COMMITTED_HEADER: &str = "5db5edc8e4819fdc9f78b843bc6843002137e872626f2b14eb7a786d7fbe1957";
const COMMITTED_GENERATOR: &str =
    "bd0154033a020295da69a8fd462e38b7f5ba70d07c499faa19c0091619a0ddf8";
const ASAN_MEASURED: &str = r#"{"domain": "asan", "date": "2026-10-16", "host": "stub", "cpus": 4,
    "memory_mib": 12288, "build_seconds": 175, "run_seconds": 61, "build_peak_rss_mib": 3468,
    "peak_rss_mib": 8815}"#;
const QEMU_MEASURED: &str = r#"{"domain": "qemu", "date": "2026-10-16", "host": {"machine": "x86_64",
    "runners": ["kestrike-heavy-1", "kestrike-heavy-2"], "accel": "kvm"}, "guest": {"cpus": 2,
    "memory_mib": 2048, "backing_mib": 64}, "cpus": 4, "memory_mib": 12288, "handshake_seconds": 40,
    "run_seconds": 30, "build_peak_rss_mib": 3500, "peak_rss_mib": 3000}"#;

const ENVELOPE: [&str; 10] = [
    "target",
    "rustflags",
    "install",
    "generated",
    "header_digest",
    "generator_digest",
    "generator",
    "native",
    "deadlines",
    "measured",
];
const ENVELOPED_ASAN: [&str; 2] = ["sanitizer", "runtime"];
const ENVELOPED_QEMU: [&str; 5] = ["artifact", "host", "inputs", "executable", "initrd"];

fn sorted(value: &Value) -> String {
    json::text_sorted(value)
}

fn parsed(written: &str) -> Value {
    json::parse(written).expect("a constant of the case is JSON")
}

fn written(found: &Found) -> Value {
    match found {
        Found::Envelope(written) => parsed(written),
        other => panic!("the writer gives an envelope, not {other:?}"),
    }
}

fn sentence(found: &Found) -> &str {
    match found {
        Found::Sentence(sentence) => sentence,
        other => panic!("the writer refuses with a sentence, not {other:?}"),
    }
}

fn member<'a>(envelope: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(envelope, |value, name| {
        object(value, "an envelope's record")
            .get(name)
            .unwrap_or_else(|| panic!("the envelope holds {path:?}"))
    })
}

fn string(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn integer(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

/// The bytes the document's layout plants at `path`.
fn planted(path: &str) -> Vec<u8> {
    let layout = document()
        .get("layout")
        .expect("the document holds its layout");
    let plant = list(layout, "the layout")
        .iter()
        .map(|plant| object(plant, "a plant"))
        .find(|plant| plant.get("path") == Some(&string(path)))
        .unwrap_or_else(|| panic!("the layout plants {path}"));
    match (plant.get("text"), plant.get("hex")) {
        (Some(written), None) => utf8(text(written, "a planted text")).as_bytes().to_vec(),
        (None, Some(written)) => unhex(text(written, "hex")),
        _ => panic!("the plant at {path} writes a file"),
    }
}

fn named<'a>(found: &'a [(&str, Option<Found>)], name: &str) -> Option<&'a Found> {
    found
        .iter()
        .find(|(row, _)| *row == name)
        .unwrap_or_else(|| panic!("the group holds the row {name}"))
        .1
        .as_ref()
}

fn every_field_filled(envelope: &Value, fields: &[&str]) {
    for field in fields {
        let filled = object(envelope, "an envelope")
            .get(field)
            .is_some_and(truthy);
        assert!(filled, "the envelope fills {field}");
    }
}

#[test]
fn the_asan_envelope_names_every_qualified_field_from_its_inputs() {
    let found = group("the_asan_envelope_names_every_qualified_field_from_its_inputs");
    let written = written(named(&found, "the asan envelope").expect("the row locks nothing"));
    let at = |path: &[&str]| member(&written, path).clone();
    assert_eq!(at(&["domain"]), string("asan"));
    assert_eq!(
        (at(&["attempt"]), at(&["run"])),
        (string("2"), string("77"))
    );
    assert_eq!(
        (at(&["header_digest"]), at(&["generator_digest"])),
        (string(HEADER), string(GENERATOR))
    );
    assert_eq!(
        at(&["generator"]),
        string("bindgen 0.73.2, clang version 15.0.7, rustfmt 1.10.0-stable")
    );
    assert_eq!(
        (at(&["install"]), at(&["generated"])),
        (
            string("<case>/installs/x86_64-unknown-linux-gnu-native-asan"),
            string("<case>/outputs/cebb931293040bd0")
        )
    );
    let native = format!(
        r#"{{"compilers": "GCC: (GNU) 11.5.0", "configure": "{}", "archives": "{}", "lineage": "unrecorded"}}"#,
        "c".repeat(64),
        "a".repeat(64)
    );
    assert_eq!(sorted(&at(&["native"])), sorted(&parsed(&native)));
    assert_eq!(
        at(&["runtime", "archive"]),
        string("<case>/librustc-nightly_rt.asan.a")
    );
    assert_eq!(at(&["runtime", "sha256"]), string(&hexdigest(b"!<arch>\n")));
    assert_eq!(
        (at(&["runtime", "rustc"]), at(&["runtime", "llvm"])),
        (
            string("rustc 1.99.0-nightly (dc3f85158 2026-07-26)"),
            string("22.1.8")
        )
    );
    let deadlines =
        r#"{"build_minutes": 15, "run_minutes": 20, "build_factor": 4, "run_factor": 10}"#;
    assert_eq!(sorted(&at(&["deadlines"])), sorted(&parsed(deadlines)));
    assert_eq!(sorted(&at(&["measured"])), sorted(&parsed(ASAN_MEASURED)));
    every_field_filled(&written, &ENVELOPE);
    every_field_filled(&written, &ENVELOPED_ASAN);
}

#[test]
fn the_lineage_names_the_record_s_digest_or_unrecorded_and_a_stale_one_is_refused() {
    let found =
        group("the_lineage_names_the_record_s_digest_or_unrecorded_and_a_stale_one_is_refused");
    let row = |name: &str| named(&found, name).expect("the row locks nothing");
    let unrecorded = written(row("a record without lineage is unrecorded"));
    assert_eq!(
        member(&unrecorded, &["native", "lineage"]),
        &string("unrecorded")
    );
    for name in ["a stale asan lineage", "a stale qemu lineage"] {
        assert!(
            sentence(row(name)).contains("the record is stale"),
            "{name}"
        );
    }
    let mut record = planted("<case>/installs/x86_64-unknown-linux-gnu-native-asan");
    record.extend_from_slice(
        format!(
            "Source: SPDK a DPDK b\nArchive: {}  librte_eal.a\n",
            "a".repeat(64)
        )
        .as_bytes(),
    );
    let digest = hexdigest(&record);
    let lineaged = written(row("a record with lineage names its digest"));
    assert_eq!(member(&lineaged, &["native", "lineage"]), &string(&digest));
    let stale = sentence(row("a record with lineage refuses unrecorded"));
    assert!(stale.contains(&format!("is not {digest}")), "{stale}");
}

#[test]
fn the_qemu_envelope_binds_the_artifact_reference_to_the_committed_record_and_bindings() {
    let found = group(
        "the_qemu_envelope_binds_the_artifact_reference_to_the_committed_record_and_bindings",
    );
    let written = written(named(&found, "the qemu envelope").expect("the row locks nothing"));
    let at = |path: &[&str]| member(&written, path).clone();
    assert_eq!(
        (at(&["domain"]), at(&["attempt"]), at(&["run"])),
        (string("qemu"), string("3"), string("78"))
    );
    assert_eq!(at(&["target"]), string("x86_64-unknown-linux-gnu"));
    assert_eq!(at(&["rustflags"]), string("-Ctarget-cpu=x86-64-v2"));
    assert_eq!(
        (at(&["install"]), at(&["generated"])),
        (
            string("crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2"),
            string("<top>/crates/spdk-sys/src/generated/outputs/649a72e0cb52d21e")
        )
    );
    assert_eq!(
        (at(&["header_digest"]), at(&["generator_digest"])),
        (string(COMMITTED_HEADER), string(COMMITTED_GENERATOR))
    );
    let generator = "bindgen 0.73.2, clang version 15.0.7 (AWS 15.0.7-3.amzn2023.0.4), rustfmt 1.10.0-stable (b940084d7e 2026-09-28).";
    assert_eq!(at(&["generator"]), string(generator));
    let bindings =
        planted("<top>/crates/spdk-sys/src/generated/outputs/649a72e0cb52d21e/bindings.rs");
    let bindings = String::from_utf8(bindings).expect("the planted bindings are UTF-8");
    assert!(bindings.contains(&format!(
        "// Generator digest: {COMMITTED_GENERATOR}\n// {generator}\n"
    )));
    let native = format!(
        r#"{{"compilers": "GCC: (GNU) 11.5.0", "configure": "{}", "archives": "{}", "lineage": "unrecorded"}}"#,
        "c".repeat(64),
        "a".repeat(64)
    );
    assert_eq!(sorted(&at(&["native"])), sorted(&parsed(&native)));
    let reference = planted("<case>/artifact.json");
    let reference =
        parsed(std::str::from_utf8(&reference).expect("the planted reference is UTF-8"));
    assert_eq!(sorted(&at(&["artifact"])), sorted(&reference));
    assert_eq!(
        sorted(&at(&["host"])),
        sorted(&parsed(
            r#"{"kernel": "6.12.0", "machine": "x86_64", "runner": "kestrike-heavy-1", "accel": "kvm"}"#
        ))
    );
    for (field, path) in [
        ("inputs", "<case>/guest-inputs.env"),
        ("executable", "<case>/kestrike-0123abcd"),
        ("initrd", "<case>/guest-initrd.img"),
    ] {
        assert_eq!(at(&[field, "path"]), string(path));
        assert_eq!(at(&[field, "sha256"]), string(&hexdigest(&planted(path))));
    }
    let deadlines =
        r#"{"handshake_minutes": 5, "run_minutes": 15, "handshake_factor": 4, "run_factor": 10}"#;
    assert_eq!(sorted(&at(&["deadlines"])), sorted(&parsed(deadlines)));
    assert_eq!(sorted(&at(&["measured"])), sorted(&parsed(QEMU_MEASURED)));
    assert_eq!(
        sorted(&at(&["guest"])),
        sorted(&parsed(
            r#"{"cpus": 2, "memory_mib": 2048, "backing_mib": 64}"#
        ))
    );
    every_field_filled(&written, &ENVELOPE);
    every_field_filled(&written, &ENVELOPED_QEMU);
}

#[test]
fn an_artifact_reference_off_the_committed_records_or_short_a_field_is_refused() {
    let found =
        group("an_artifact_reference_off_the_committed_records_or_short_a_field_is_refused");
    let refused = |name: &str, part: &str| {
        let found = named(&found, name).expect("the row locks nothing");
        assert!(sentence(found).contains(part), "{name}: {found:?}");
    };
    for (name, part) in [
        ("another digest", "artifact's header_digest"),
        ("another target", "records another target"),
        ("unknown record", "which"),
        ("escaping record", "names install record"),
        ("parent directory", "names install record"),
        ("missing field", "lacks ['source']"),
        (
            "an unreadable artifact reference",
            "unreadable artifact reference",
        ),
        (
            "another runner",
            "taken on runners ['kestrike-heavy-1', 'kestrike-heavy-2'], this run is on 'kestrike-heavy-3'",
        ),
        (
            "another machine",
            "taken on machine 'x86_64', this run is on 'aarch64'",
        ),
        (
            "another accelerator",
            "taken under accelerator 'kvm', this run is under 'tcg'",
        ),
        ("absent inputs", "unreadable"),
    ] {
        refused(name, part);
    }
    for runner in ["kestrike-heavy-1", "kestrike-heavy-2"] {
        let found =
            named(&found, &format!("registration {runner}")).expect("the row locks nothing");
        assert_eq!(
            member(&written(found), &["host", "runner"]),
            &string(runner)
        );
    }
    for host in [
        "not a record",
        "single runner field",
        "no accelerator",
        "unknown accelerator",
        "no runners",
        "blank runner",
        "no machine",
    ] {
        refused(
            &format!("a measured host {host}"),
            "the guest lane needs a record of its machine, its runner registrations and its accelerator",
        );
    }
}

#[test]
fn outside_actions_the_run_and_attempt_are_explicit() {
    let found = group("outside_actions_the_run_and_attempt_are_explicit");
    let written = written(named(&found, "no variable").expect("the row locks nothing"));
    assert_eq!(
        (member(&written, &["attempt"]), member(&written, &["run"])),
        (&string("local"), &string("local"))
    );
}

#[test]
fn a_record_or_bindings_file_without_a_digest_or_a_missing_runtime_or_measurement_is_refused() {
    let found = group(
        "a_record_or_bindings_file_without_a_digest_or_a_missing_runtime_or_measurement_is_refused",
    );
    for (name, part) in [
        (
            "bindings without a generator digest",
            "records no generator digest line",
        ),
        (
            "a record without a header digest",
            "records no header digest line",
        ),
        ("a missing runtime", "sanitizer runtime"),
        ("missing figure", "the measurement lacks ['run_seconds']"),
        ("foreign domain", "the measurement is of domain 'qemu'"),
        ("zero figure", "the measurement records build_seconds as 0"),
        ("peak over memory", "exceeds the measured memory 12288 MiB"),
        ("an absent measurement", "unreadable measurement"),
    ] {
        let found = named(&found, name).expect("the row locks nothing");
        assert!(sentence(found).contains(part), "{name}: {found:?}");
    }
}

#[test]
fn a_measured_figure_at_or_past_its_bound_is_refused_and_the_largest_below_it_is_a_basis() {
    let found = group(
        "a_measured_figure_at_or_past_its_bound_is_refused_and_the_largest_below_it_is_a_basis",
    );
    let digits = format!("1{}", "0".repeat(400));
    for (name, shown) in [
        ("the bound", "9007199254740992"),
        ("an infinite float", "inf"),
        ("a float whose product overflows", "1e+308"),
        ("an integer no float holds", digits.as_str()),
    ] {
        let found = named(&found, name).expect("the row locks nothing");
        let expected = format!(
            "<case>/measurement.json: the measurement records build_seconds as {shown}; a figure below 9007199254740992 is required"
        );
        assert_eq!(sentence(found), expected, "{name}");
    }
    let least = "the build deadline 15m is below 4 times the measured 9007199254740991 s (600479950316067m)";
    let text_figure =
        "the measurement records build_seconds as '175'; a positive number is required";
    let peak = "the measurement records peak_rss_mib as 9007199254740992; a figure below 9007199254740992 is required";
    let row = |name: &str| sentence(named(&found, name).expect("the row locks nothing")).to_owned();
    assert_eq!(row("the largest figure below the bound"), least);
    assert_eq!(
        row("a figure that is a text"),
        format!("<case>/measurement.json: {text_figure}")
    );
    assert_eq!(
        row("a peak at the bound"),
        format!("<case>/measurement.json: {peak}")
    );
    let measured = |key: &str, figure: Value| {
        let Value::Object(mut measured) = parsed(ASAN_MEASURED) else {
            panic!("the measurement is a record");
        };
        measured.insert(key, figure);
        Value::Object(measured)
    };
    let below = measured("build_seconds", integer(9_007_199_254_740_991));
    assert_eq!(measurement_gaps(&below, Domain::Asan), Vec::<Text>::new());
    let basis =
        Basis::new(&below, Domain::Asan).expect("the largest figure below the bound is a basis");
    let deadlines =
        parsed(r#"{"build_minutes": 15, "build_factor": 4, "run_minutes": 20, "run_factor": 10}"#);
    let gaps = deadline_gaps(&basis, &deadlines, || {
        panic!("the asan deadlines read no inventory")
    });
    assert_eq!(gaps, Ok(vec![Text::from(least)]));
    assert_eq!(
        measurement_gaps(&measured("build_seconds", string("175")), Domain::Asan),
        [Text::from(text_figure)]
    );
    assert_eq!(
        measurement_gaps(
            &measured("peak_rss_mib", integer(9_007_199_254_740_992)),
            Domain::Asan
        ),
        [Text::from(peak)]
    );
}

#[test]
fn the_inventory_is_read_behind_a_positive_run_deadline_of_the_guest_lane_alone() {
    let rows = rows();
    let row = |name: &str| {
        rows.iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("the document holds the row {name}"))
    };
    let (read, unread) = (
        row("an absent inventory"),
        row("an absent inventory under a zero run deadline"),
    );
    assert_eq!(read.plants, unread.plants);
    assert_eq!(
        read.args.without("run_minutes"),
        unread.args.without("run_minutes")
    );
    assert_ne!(read.args.get("run_minutes"), unread.args.get("run_minutes"));
    let unread_inventory = "the inventory's qemu entry is unread: scripts/test-inventory.json under the top is unread: No such file or directory (os error 2)";
    assert_eq!(found(read), Some(Found::Fault(unread_inventory.to_owned())));
    assert_eq!(
        found(unread),
        Some(Found::Sentence(
            "the run deadline 0m is no positive bound".to_owned()
        ))
    );
}

/// Each tuple holds the row name, the script's exception prefix and the writer's fault text, in that
/// order.
const UNRESOLVED: [(&str, &str, &str); 2] = [
    (
        "a loop of links",
        "RuntimeError: ",
        "the resolution of <case>/a fails: symlink loop from <case>/a",
    ),
    (
        "a path holding a lone surrogate",
        "UnicodeEncodeError: ",
        "the path '<top>/x\\ud800' holds a code point the file system cannot encode",
    ),
];

#[test]
fn the_install_record_is_named_relative_to_the_top_where_it_resolves_under_it() {
    let resolved = document()
        .get("resolved")
        .expect("the document holds its resolved rows");
    let mut faults = 0;
    for row in list(resolved, "the resolved rows") {
        let row = object(row, "a resolved row");
        let member = |key: &str| row.get(key).map(|value| utf8(text(value, key)));
        let name = member("row").expect("a resolved row names itself");
        let mut scratch = Scratch::new();
        let plants = row.get("plants").expect("a resolved row holds its plants");
        for plant in list(plants, "a resolved row's plants") {
            scratch.plant(plant);
        }
        let path = text(
            row.get("path").expect("a resolved row holds its path"),
            "a path",
        );
        let found = checkout_path(&scratch.place(path), &scratch.top)
            .map(|resolved| scratch.mark(&resolved))
            .map_err(|refusal| scratch.mark(&Text::from(refusal.to_string().as_str())));
        match (member("returns"), member("raises")) {
            (Some(returned), None) => {
                assert_eq!(found.as_ref().map(String::as_str), Ok(returned), "{name}")
            }
            (None, Some(raised)) => {
                let (_, start, fault) = UNRESOLVED
                    .iter()
                    .find(|(row, _, _)| *row == name)
                    .unwrap_or_else(|| panic!("the row {name} stands in UNRESOLVED"));
                assert!(raised.starts_with(start), "{name}: {raised}");
                assert_eq!(
                    found.as_ref().map_err(String::as_str),
                    Err(*fault),
                    "{name}"
                );
                faults += 1;
            }
            _ => panic!("the resolved row {name} holds one outcome"),
        }
    }
    assert_eq!(faults, UNRESOLVED.len());
    assert_eq!(list(resolved, "the resolved rows").len(), 7);
}

#[test]
fn each_accelerator_a_run_names_is_one_a_measurement_admits() {
    assert_eq!([Accel::Kvm, Accel::Tcg].map(Accel::name), ACCELERATORS);
}

#[test]
fn the_recorded_documents_first_member_names_its_recording() {
    const COMMIT: &str = "at commit 1859e27627db57b342bc9350aa97f05c0f4ba745,";
    const INTERPRETER: &str = "under Python 3.9.25 (Unicode 13.0.0) started as python3 -I -B";
    const RECORDER: &str = "e194f9ed8eb38948de4435d5ef58d2da251e20b334e1388550cb5aaec166b6e3";
    let (key, value) = document()
        .iter()
        .next()
        .expect("the document holds a member");
    assert_eq!(key, &Text::from("recorded"));
    let recorded = utf8(text(value, "the recording"));
    for fact in [COMMIT, INTERPRETER, RECORDER] {
        assert!(recorded.contains(fact), "{fact} in {recorded}");
    }
}

/// The verifier writes the two tables with double-quoted names that hold no quote or backslash, so a
/// scan of quotes and brackets reads each level's keys.
#[test]
fn the_verifiers_envelope_tables_name_the_writers_fields() {
    use crate::qualified_envelope::records::ARTIFACT_FIELDS;

    fn keys(dict: &str) -> Vec<&str> {
        let (mut depth, mut found, mut at) = (0, Vec::new(), 0);
        while let Some(letter) = dict[at..].chars().next() {
            match letter {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => {
                    depth -= 1;
                    if depth == 0 {
                        return found;
                    }
                }
                '"' => {
                    let end = at + 1 + dict[at + 1..].find('"').expect("a text ends");
                    if depth == 1 && dict[end + 1..].trim_start().starts_with(':') {
                        found.push(&dict[at + 1..end]);
                    }
                    at = end;
                }
                _ => {}
            }
            at += letter.len_utf8();
        }
        panic!("the dict closes: {dict}");
    }
    fn strings(tuple: &str) -> Vec<&str> {
        let (tuple, _) = tuple.split_once(')').expect("the tuple closes");
        tuple.split('"').skip(1).step_by(2).collect()
    }
    fn after<'a>(text: &'a str, opening: &str) -> &'a str {
        let (_, rest) = text
            .split_once(opening)
            .unwrap_or_else(|| panic!("the verifier holds {opening}"));
        &rest[rest.find('{').unwrap_or(0)..]
    }
    let verifier = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/verify-receipts.py"),
    )
    .expect("the receipt verifier reads");
    let envelope = after(&verifier, "\nENVELOPE = ");
    let enveloped = after(&verifier, "\nENVELOPED = ");
    assert_eq!(keys(envelope), ENVELOPE);
    assert_eq!(keys(enveloped), ["asan", "qemu"]);
    assert_eq!(keys(after(enveloped, "\"asan\": ")), ENVELOPED_ASAN);
    let qemu = after(enveloped, "\"qemu\": ");
    assert_eq!(keys(qemu), ENVELOPED_QEMU);
    let (_, artifact) = qemu
        .split_once("\"artifact\": (")
        .expect("the qemu table holds artifact");
    assert_eq!(strings(artifact), ARTIFACT_FIELDS);
    let asan_found = group("the_asan_envelope_names_every_qualified_field_from_its_inputs");
    let asan = written(named(&asan_found, "the asan envelope").expect("the row locks nothing"));
    let qemu_found = group(
        "the_qemu_envelope_binds_the_artifact_reference_to_the_committed_record_and_bindings",
    );
    let qemu_written =
        written(named(&qemu_found, "the qemu envelope").expect("the row locks nothing"));
    for (written, table, name) in [
        (&asan, envelope, "native"),
        (&asan, enveloped, "runtime"),
        (&qemu_written, envelope, "native"),
        (&qemu_written, qemu, "artifact"),
        (&qemu_written, qemu, "host"),
        (&qemu_written, qemu, "inputs"),
        (&qemu_written, qemu, "executable"),
        (&qemu_written, qemu, "initrd"),
    ] {
        let (_, tuple) = table
            .split_once(&format!("\"{name}\": ("))
            .unwrap_or_else(|| panic!("the table holds {name}"));
        let mut subfields = strings(tuple);
        subfields.sort_unstable();
        let mut members: Vec<String> = object(member(written, &[name]), name)
            .iter()
            .map(|(key, _)| key.to_string())
            .collect();
        members.sort_unstable();
        assert_eq!(members, subfields, "{name}");
    }
}
