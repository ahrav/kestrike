//! Each recorded row holds a run's arguments, its environment, the files it plants over the document's
//! layout and the script's outcome: the envelope text, the refusal sentence plus, when present, the
//! text of the error it was raised from, or the exception it raised. A row plants its files into a
//! fresh scratch top and a fresh directory of its own, runs the writer with each marker replaced by its
//! directory, and compares the outcome with each directory written back as its marker.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::fixtures::close;
use crate::heap;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch as Owned;
use crate::python::{hexdigest, truthy};
use crate::qualified_envelope::records::{
    LINEAGE_LINE, Unread, checkout_path, exhausted, lineage, pure, read_closed, read_json, sha256,
};
use crate::qualified_envelope::{
    ACCELERATORS, Accel, ArchiveRows, Args, AsanArgs, Basis, Domain, QemuArgs, Refusal, Run,
    WriterFault, deadline_gaps, envelope, envelope_text, measurement_gaps,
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
struct Bench {
    top: PathBuf,
    case: PathBuf,
    locked: Vec<(Root, Vec<OsString>)>,
    _owned: Owned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    Top,
    Case,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Write(Vec<u8>),
    Remove,
    Directory,
    Link(Text),
    Mode(u32),
}

/// The runner decodes every `Plant` in a row, converting path components to `OsString`, before
/// applying any action.
#[derive(Debug)]
struct Plant {
    root: Root,
    names: Vec<OsString>,
    action: Action,
}

const ACTIONS: [&str; 6] = ["text", "hex", "remove", "directory", "link", "mode"];

fn components(written: &Text) -> Vec<Text> {
    let mut names = vec![Text::new()];
    for code in written.code_points() {
        if code == u32::from(b'/') {
            names.push(Text::new());
        } else if let Some(name) = names.last_mut() {
            name.push_code_point(code)
                .expect("a code point of a text lies at or below U+10FFFF");
        }
    }
    names
}

/// `decoded` requires a path starting with `<top>/` or `<case>/` followed by one or more names, and
/// panics for a name that is empty, equals `.` or `..`, contains NUL or has no file system bytes. It
/// accepts only `path` and keys from `ACTIONS`, requires exactly one action key and the value `true`
/// for each supplied flag, and panics for a text that is no UTF-8 and for a link target with no file
/// system bytes.
fn decoded(plant: &Value) -> Plant {
    let plant = object(plant, "a plant");
    let written = text(plant.get("path").expect("a plant names its path"), "a path");
    let mut names = components(written);
    let root = match names.remove(0) {
        marker if marker == "<top>" => Root::Top,
        marker if marker == "<case>" => Root::Case,
        _ => panic!("a plant's path starts with <top>/ or <case>/: {written}"),
    };
    let single = |name: &Text| {
        !name.is_empty()
            && *name != "."
            && *name != ".."
            && name.code_points().all(|code| code != 0)
    };
    assert!(
        !names.is_empty() && names.iter().all(single),
        "a plant names one or more single names below its directory: {written}"
    );
    for (key, _) in plant.iter() {
        let known = *key == "path" || ACTIONS.iter().any(|action| key == action);
        assert!(known, "a plant holds no key {key}: {plant:?}");
    }
    let names: Vec<OsString> = names
        .iter()
        .map(|name| name.to_os().expect("a planted name is encodable"))
        .collect();
    let actions: Vec<&str> = ACTIONS
        .into_iter()
        .filter(|action| plant.get(action).is_some())
        .collect();
    let [action] = actions[..] else {
        panic!("a plant names one action: {plant:?}");
    };
    let flag = |key: &str| match plant.get(key) {
        Some(Value::Bool(true)) => {}
        other => panic!("the plant's {key} is true, not {other:?}"),
    };
    let value = plant.get(action).expect("the plant holds its action");
    let action = match action {
        "text" => Action::Write(utf8(text(value, "a planted text")).as_bytes().to_vec()),
        "hex" => Action::Write(unhex(text(value, "hex"))),
        "remove" => {
            flag("remove");
            Action::Remove
        }
        "directory" => {
            flag("directory");
            Action::Directory
        }
        "link" => {
            let target = text(value, "a link's target");
            assert!(target.to_os().is_some(), "a link's target is encodable");
            Action::Link(target.clone())
        }
        _ => match value {
            Value::Integer(mode) => {
                Action::Mode(mode.to_string().parse().expect("a mode fits a u32"))
            }
            other => panic!("a mode is an integer, not {other:?}"),
        },
    };
    Plant {
        root,
        names,
        action,
    }
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|status| status.file_type().is_symlink())
}

fn unlinked(root: &Path, names: &[OsString]) -> bool {
    let mut path = root.to_path_buf();
    names.iter().all(|name| {
        path.push(name);
        fs::symlink_metadata(&path).is_ok_and(|status| !status.file_type().is_symlink())
    })
}

impl Bench {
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

    /// `place` writes each marker of `written` as its directory in one pass, so the text a directory's
    /// name brings remains literal.
    fn place(&self, written: &Text) -> Text {
        let codes: Vec<u32> = written.code_points().collect();
        let markers = [("<top>", &self.top), ("<case>", &self.case)];
        let mut placed = Text::new();
        let mut at = 0;
        while at < codes.len() {
            let marked = markers.iter().find(|(marker, _)| {
                codes[at..]
                    .iter()
                    .copied()
                    .take(marker.len())
                    .eq(marker.bytes().map(u32::from))
            });
            match marked {
                Some((marker, directory)) => {
                    placed.push_text(&Text::from_os(directory.as_os_str()));
                    at += marker.len();
                }
                None => {
                    placed
                        .push_code_point(codes[at])
                        .expect("a code point of a text lies at or below U+10FFFF");
                    at += 1;
                }
            }
        }
        placed
    }

    fn target(&self, written: &Text) -> PathBuf {
        PathBuf::from(
            self.place(written)
                .to_os()
                .expect("a planted path is encodable"),
        )
    }

    fn root(&self, root: Root) -> &Path {
        match root {
            Root::Top => &self.top,
            Root::Case => &self.case,
        }
    }

    /// `inside` joins the plant's names to its directory and panics where a directory above the plant's
    /// own entry is a symlink, whose target can lie outside the plant's root.
    fn inside(&self, plant: &Plant) -> PathBuf {
        let mut path = self.root(plant.root).to_path_buf();
        let (leaf, parents) = plant.names.split_last().expect("a plant names a name");
        for name in parents {
            path.push(name);
            match fs::symlink_metadata(&path) {
                Ok(status) => assert!(
                    !status.file_type().is_symlink(),
                    "a plant's parent {} is no link",
                    path.display()
                ),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => panic!("the status of {} is read: {error}", path.display()),
            }
        }
        path.push(leaf);
        path
    }

    fn marked(&self, written: &Text) -> Text {
        written
            .replace(&Text::from_os(self.top.as_os_str()), &Text::from("<top>"))
            .replace(&Text::from_os(self.case.as_os_str()), &Text::from("<case>"))
    }

    /// `mark` writes each directory back as its marker in a sentence or a returned path.
    fn mark(&self, written: &Text) -> String {
        self.marked(written).to_string()
    }

    fn mark_shown(&self, shown: &str) -> String {
        let spelled = |path: &Path| Text::from_os(path.as_os_str()).to_string();
        shown
            .replace(&spelled(&self.top), "<top>")
            .replace(&spelled(&self.case), "<case>")
    }

    /// `mark_fault` writes each directory back as its marker in the fault's paths ahead of its display,
    /// which escapes a path's characters by its own rules.
    fn mark_fault(&self, fault: WriterFault) -> String {
        let path = |path: Text| self.marked(&path);
        let marked = match fault {
            WriterFault::Gap(fault) => WriterFault::Gap(fault),
            WriterFault::Undecoded { path: at } => WriterFault::Undecoded { path: path(at) },
            WriterFault::Unencodable { path: at } => WriterFault::Unencodable { path: path(at) },
            WriterFault::Exhausted { path: at } => WriterFault::Exhausted { path: path(at) },
            WriterFault::Unchecked { path: at, error } => WriterFault::Unchecked {
                path: path(at),
                error: self.mark_shown(&error),
            },
            WriterFault::Unresolved { path: at, error } => WriterFault::Unresolved {
                path: path(at),
                error: self.mark_shown(&error),
            },
            WriterFault::Reference { path: at, found } => WriterFault::Reference {
                path: path(at),
                found,
            },
        };
        marked.to_string()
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

    fn plant(&mut self, plant: &Plant) {
        let path = self.inside(plant);
        let parent = path.parent().expect("a planted path has a parent");
        let directories = || {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .expect("a plant's parent is made");
        };
        let write = |bytes: &[u8]| {
            directories();
            if fs::symlink_metadata(&path).is_ok() {
                fs::remove_file(&path).expect("the layout's file is removed");
            }
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .and_then(|mut file| file.write_all(bytes))
                .expect("a planted file is written");
        };
        match &plant.action {
            Action::Write(bytes) => write(bytes),
            Action::Remove => {
                let status = fs::symlink_metadata(&path).expect("a removed entry stands");
                if status.is_dir() {
                    fs::remove_dir_all(&path).expect("a directory is removed");
                } else {
                    fs::remove_file(&path).expect("a file is removed");
                }
            }
            Action::Directory => {
                DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&path)
                    .expect("a planted directory is made");
            }
            Action::Link(target) => {
                directories();
                symlink(self.target(target), &path).expect("a link is made");
            }
            Action::Mode(mode) => {
                assert!(!is_link(&path), "a mode plant names no link");
                fs::set_permissions(&path, Permissions::from_mode(*mode)).expect("a mode is set");
                self.locked.push((plant.root, plant.names.clone()));
            }
        }
    }

    /// If decoding any plant panics, `planted` leaves the scratch directories unchanged.
    fn planted<'a>(&mut self, plants: impl IntoIterator<Item = &'a Value>) {
        let plants: Vec<Plant> = plants.into_iter().map(decoded).collect();
        for plant in &plants {
            self.plant(plant);
        }
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        for (root, names) in &self.locked {
            let root = self.root(*root);
            if unlinked(root, names) {
                let path: PathBuf = names
                    .iter()
                    .fold(root.to_path_buf(), |path, name| path.join(name));
                let _ = fs::set_permissions(path, Permissions::from_mode(0o700));
            }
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

/// `locks` flags a row with a plant of a mode, so `found` skips it where the effective user id is 0,
/// whose reads ignore the mode.
fn locks(row: &Row) -> bool {
    row.plants
        .iter()
        .any(|plant| matches!(decoded(plant).action, Action::Mode(_)))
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

fn arguments(row: &Row, scratch: &Bench) -> Args {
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
            archive_rows: None,
            lineage: word("lineage"),
            runtime: word("runtime"),
            rustc: word("rustc"),
            llvm: word("llvm"),
            build_minutes: number("build_minutes"),
            run_minutes: number("run_minutes"),
        }),
        Domain::Qemu => Args::Qemu(QemuArgs {
            artifact: word("artifact"),
            archive_rows: None,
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
    (!(locks(row) && superuser())).then(|| found_in(row, Bench::new()))
}

fn found_in(row: &Row, scratch: Bench) -> Found {
    found_with(row, scratch, |_, _| {})
}

/// The `edit` hook lets tests modify planted files or prepared arguments before the writer runs.
fn found_with(row: &Row, mut scratch: Bench, edit: impl FnOnce(&Bench, &mut Args)) -> Found {
    let layout = document()
        .get("layout")
        .expect("the document holds its layout");
    scratch.planted(list(layout, "the layout").iter().chain(row.plants));
    let variable = |name: &str| row.environ.get(name).map(|value| text(value, name).clone());
    let run = Run {
        attempt: variable("GITHUB_RUN_ATTEMPT"),
        id: variable("GITHUB_RUN_ID"),
    };
    let mut args = arguments(row, &scratch);
    edit(&scratch, &mut args);
    let outcome = envelope(&args, &scratch.top, &run, &scratch.place(row.measurement));
    match outcome {
        Ok(written) => Found::Envelope(scratch.mark_json(&envelope_text(&written).unwrap())),
        Err(Refusal::Sentence(sentence)) => Found::Sentence(scratch.mark(&sentence)),
        Err(Refusal::Fault(fault)) => Found::Fault(scratch.mark_fault(fault)),
    }
}

/// The 256 bytes of the last name of the runtime in the row `a runtime path whose last name is 256
/// bytes`.
const LONG: &str = concat!(
    "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
    "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
    "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
    "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
);

/// The rows on which the writer's outcome differs from the script's, each with the writer's outcome: a
/// fault where the script raised, or where it computed on an inventory entry whose deadline is a float,
/// a sentence where the script's recursion ended it, and a code point unassigned in Unicode 13.0
/// written as itself.
const OTHERWISE: [(&str, &str, Expected); 49] = [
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
        Expected::TooLong,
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
    (
        "a record whose one lineage line is Patches names its digest",
        "{",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds 0 lines that start with Source; a record's lineage holds Source and Patches once each",
        ),
    ),
    (
        "a record whose one lineage line is Patches refuses unrecorded",
        "the lineage unrecorded is not e3bc43df06000e62b5fe651a73de5e7d0f86d36ce3a2b7e1e824ad0f0222766c,",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds 0 lines that start with Source; a record's lineage holds Source and Patches once each",
        ),
    ),
    (
        "a committed record with lineage names its digest",
        "{",
        Expected::Sentence(
            "<top>/crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2 holds 0 lines that start with Patches; a record's lineage holds Source and Patches once each",
        ),
    ),
    (
        "a record whose one lineage line is Build inputs names its digest",
        "{",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Build inputs, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record whose one lineage line is Build inputs refuses unrecorded",
        "the lineage unrecorded is not 3688bfcc88f37474f3ff9d25abc79fa24a950e024f2445b52f7c1f9da765d9e0,",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Build inputs, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record whose one lineage line is Compilers names its digest",
        "{",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Compilers, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record whose one lineage line is Compilers refuses unrecorded",
        "the lineage unrecorded is not 3d2d76f3d8441f704944c6345c78a6c791e0617c935fbec5f36c9c6cb768696a,",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Compilers, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record whose one lineage line is Configure names its digest",
        "{",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Configure, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record whose one lineage line is Configure refuses unrecorded",
        "the lineage unrecorded is not 8441e4e1dcbe6b15e6e63a6258ab81ae190bc8135cf2b09076e79ff60203f861,",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Configure, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record whose one lineage line is Archive names its digest",
        "{",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Archive, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record whose one lineage line is Archive refuses unrecorded",
        "the lineage unrecorded is not 0e3fe7c2c3369d4db4a69e52445a6bae29362e36e4e824d0a86b3f1e3c4823ec,",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Archive, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record with lineage names its digest",
        "{",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Archive, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record with lineage refuses unrecorded",
        "the lineage unrecorded is not 3e8cd0cf80ed529ec7038340e4dc4904bd6aad0d307643f5ec5228d6a08040d0,",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Archive, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
    (
        "a record with lineage and lone carriage returns names the digest of its bytes",
        "{",
        Expected::Sentence(
            "<case>/installs/x86_64-unknown-linux-gnu-native-asan holds a line that starts with Archive, which measures one build; a record's lineage holds Source and Patches alone",
        ),
    ),
];

#[derive(Clone, Copy, Debug)]
enum Expected {
    Fault(&'static str),
    Sentence(&'static str),
    /// The status fault of the runtime `<case>/` and [`LONG`], with the target's text of
    /// `ENAMETOOLONG`.
    TooLong,
}

/// `TAILS` maps row names to the text the writer places behind the colon: the JSON reader's error, or
/// the writer's own text for a path the file system cannot encode.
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
                    (Expected::TooLong, Found::Fault(written)) => {
                        *written
                            == format!(
                                "the status of <case>/{LONG} is unread: {}",
                                io::Error::from_raw_os_error(libc::ENAMETOOLONG)
                            )
                    }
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

fn row_named<'a>(rows: &'a [Row], name: &str) -> &'a Row {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("the document holds the row {name}"))
}

/// The rows that plant a mode, which the superuser reads past.
const LOCKING: [&str; 20] = [
    "an unreadable measurement",
    "a runtime under a directory that cannot be searched",
    "an unreadable record",
    "unreadable bindings",
    "an unreadable runtime",
    "an unreadable artifact reference",
    "an unreadable committed record",
    "unreadable committed bindings",
    "an unreadable initrd",
    "a runtime under a directory that cannot be searched and an absent record",
    "a measurement gap and a runtime under a directory that cannot be searched",
    "a deadline gap and an unreadable runtime",
    "a parent directory and an unreadable committed record",
    "an unreadable committed record and another digest",
    "an unreadable inventory",
    "an installs directory that cannot be searched",
    "a missing field and an installs directory that cannot be searched",
    "an outputs directory that cannot be searched",
    "no output line and an outputs directory that cannot be searched",
    "a parent directory and an installs directory that cannot be searched",
];

#[test]
fn every_recorded_row_gives_the_script_s_outcome_or_its_stated_difference() {
    let rows = rows();
    let outcomes: Vec<Option<Result<Found, String>>> = rows.iter().map(checked).collect();
    let skipped: Vec<&str> = rows
        .iter()
        .zip(&outcomes)
        .filter(|(_, outcome)| outcome.is_none())
        .map(|(row, _)| row.name)
        .collect();
    let differences: Vec<String> = outcomes
        .into_iter()
        .flatten()
        .filter_map(Result::err)
        .collect();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    let mut locking: Vec<&str> = rows
        .iter()
        .filter(|row| locks(row))
        .map(|row| row.name)
        .collect();
    locking.sort_unstable();
    let mut listed = LOCKING.to_vec();
    listed.sort_unstable();
    assert_eq!(locking, listed, "the rows that plant a mode are LOCKING");
    if superuser() {
        let mut skipped = skipped;
        skipped.sort_unstable();
        assert_eq!(skipped, listed, "the superuser skips the rows of LOCKING");
    } else {
        assert_eq!(
            skipped,
            Vec::<&str>::new(),
            "every row runs for a user other than the superuser"
        );
    }
    assert_eq!(rows.len(), 245);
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

/// A row run under a scratch parent whose name JSON and `repr` escape, or whose name is no UTF-8, gives
/// the script's outcome with each directory written back as its marker.
#[test]
fn the_markers_stand_for_directories_whose_names_need_escapes() {
    let rows = rows();
    let undecoded = Owned::new("envelope-undecoded");
    let parent = undecoded.0.join(OsStr::from_bytes(b"n\xff"));
    DirBuilder::new()
        .mode(0o700)
        .create(&parent)
        .expect("the parent is made");
    let owners = || {
        [
            Owned::new("envelope-\"quoted\\back'\u{e9}"),
            Owned::under(&parent, "envelope"),
        ]
    };
    for name in [
        "the asan envelope",
        "the qemu envelope",
        "a missing runtime",
        "a record that is no UTF-8",
        "a record path holding a NUL",
    ] {
        for owned in owners() {
            let shown = owned.0.display().to_string();
            let found = found_in(row_named(&rows, name), Bench::within(owned));
            judged(row_named(&rows, name), found)
                .unwrap_or_else(|difference| panic!("{shown}: {difference}"));
        }
    }
    for name in ["a loop of links", "a path holding a lone surrogate"] {
        let row = resolved()
            .into_iter()
            .find(|row| resolved_member(row, "row") == Some(name))
            .unwrap_or_else(|| panic!("the document holds the resolved row {name}"));
        for owned in owners() {
            resolved_agrees(row, resolved_in(row, Bench::within(owned)));
        }
    }
}

/// An allocation failure carries no errno and faults; the system's `ENOMEM` reads as a failed read.
#[test]
fn a_read_buffer_that_cannot_be_allocated_is_told_from_the_system_s_enomem() {
    assert!(exhausted(&io::Error::from(io::ErrorKind::OutOfMemory)));
    assert!(!exhausted(&io::Error::from_raw_os_error(libc::ENOMEM)));
    assert!(!exhausted(&io::Error::from_raw_os_error(libc::EIO)));
    assert!(!exhausted(&io::Error::from(io::ErrorKind::Other)));
    let path = Text::from("<case>/record");
    let refusal = |error: io::Error| Unread::of(error).refusal(&path, Some("record"));
    assert_eq!(
        refusal(io::Error::from(io::ErrorKind::OutOfMemory)),
        Refusal::Fault(WriterFault::Exhausted { path: path.clone() })
    );
    let enomem = io::Error::from_raw_os_error(libc::ENOMEM).to_string();
    assert_eq!(
        refusal(io::Error::from_raw_os_error(libc::ENOMEM)),
        Refusal::Sentence(Text::from(format!(
            "unreadable record <case>/record: {enomem}"
        )))
    );
}

fn written_file(path: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .expect("a case's file is written");
}

/// Under the 16 KiB heap limit, the JSON file holding 64 KiB of `a` bytes exhausts its read buffer,
/// and the 4,000-element list exhausts the heap during parsing. All three reads succeed when the limit
/// lifts.
#[test]
fn a_read_or_a_parse_that_finds_no_room_is_the_exhausted_fault() {
    let owned = Owned::new("envelope-exhausted");
    let (large, wide) = (owned.0.join("large.json"), owned.0.join("wide.json"));
    written_file(
        &large,
        format!(r#"{{"pad": "{}"}}"#, "a".repeat(64 * 1024)).as_bytes(),
    );
    written_file(&wide, format!("[{}1]", "1,".repeat(3999)).as_bytes());
    let (large, wide) = (
        Text::from_os(large.as_os_str()),
        Text::from_os(wide.as_os_str()),
    );
    let reads = || {
        (
            read_json(&large, "measurement"),
            sha256(&large),
            read_json(&wide, "measurement"),
        )
    };
    let (unread, undigested, unparsed) = heap::limited(16 * 1024, reads);
    let fault = |path: &Text| Refusal::Fault(WriterFault::Exhausted { path: path.clone() });
    assert_eq!(unread, Err(fault(&large)));
    assert_eq!(undigested.map(|_| ()), Err(fault(&large)));
    assert_eq!(unparsed, Err(fault(&wide)));
    let (read, digested, parsed) = reads();
    assert!(read.is_ok() && digested.is_ok() && parsed.is_ok());
}

/// A close error overrides either read outcome; a successful close preserves each read's own outcome.
#[test]
fn a_failed_close_takes_the_place_of_the_read_s_outcome() {
    let owned = Owned::new("envelope-close");
    let file = owned.0.join("file");
    written_file(&file, b"bytes");
    let failing = |file: File| {
        close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let code = |outcome: io::Result<Vec<u8>>| outcome.map_err(|error| error.raw_os_error());
    assert_eq!(code(read_closed(&file, close)), Ok(b"bytes".to_vec()));
    assert_eq!(code(read_closed(&file, failing)), Err(Some(libc::EIO)));
    assert_eq!(code(read_closed(&owned.0, close)), Err(Some(libc::EISDIR)));
    assert_eq!(code(read_closed(&owned.0, failing)), Err(Some(libc::EIO)));
}

/// `decoded` panics on every `REFUSED` input. Attempting to remove `<top>/` leaves the top directory in
/// place.
#[test]
fn a_plant_outside_its_directories_or_of_no_single_action_is_refused() {
    const REFUSED: [&str; 14] = [
        r#"{"path": "/elsewhere", "text": "x"}"#,
        r#"{"path": "<case>/../x", "text": "x"}"#,
        r#"{"path": "<top>/", "remove": true}"#,
        r#"{"path": "<case>/", "text": "x"}"#,
        r#"{"path": "<top>/.", "text": "x"}"#,
        r#"{"path": "<top>//x", "text": "x"}"#,
        r#"{"path": "<case>/./x", "text": "x"}"#,
        r#"{"path": "<case>/x", "text": "x", "remove": true}"#,
        r#"{"path": "<case>/x", "text": "x", "colour": 1}"#,
        r#"{"path": "<case>/x", "remove": false}"#,
        r#"{"path": "<case>/x", "remove": null}"#,
        r#"{"path": "<case>/x", "directory": false}"#,
        r#"{"path": "<case>/x", "hex": "00", "placed": true}"#,
        r#"{"path": "<case>/x"}"#,
    ];
    for plant in REFUSED {
        let plant = parsed(plant);
        assert!(catch_unwind(|| decoded(&plant)).is_err(), "{plant:?}");
    }
    let mut scratch = Bench::new();
    let root = parsed(REFUSED[2]);
    let outcome = catch_unwind(AssertUnwindSafe(|| scratch.planted([&root])));
    assert!(outcome.is_err() && scratch.top.is_dir());
    let accepted = parsed(r#"{"path": "<case>/x", "text": "x"}"#);
    scratch.planted([&accepted]);
    assert_eq!(fs::read(scratch.case.join("x")).ok(), Some(b"x".to_vec()));
}

/// `scratch.planted` panics on a write below a planted link or a mode change on the link. The target
/// directory retains its entries, file contents and mode. The write succeeds below a real directory.
#[test]
fn a_plant_through_a_planted_link_is_refused() {
    let owned = Owned::new("envelope-guard");
    let sentinel = owned.0.join("sentinel");
    DirBuilder::new()
        .mode(0o700)
        .create(&sentinel)
        .expect("the sentinel is made");
    written_file(&sentinel.join("kept"), b"kept");
    let mode = |path: &Path| {
        fs::metadata(path)
            .map(|status| status.permissions().mode() & 0o7777)
            .ok()
    };
    let before = mode(&sentinel);
    let target = json::text(&Value::String(Text::from_os(sentinel.as_os_str())));
    let mut scratch = Bench::within(owned);
    let link = parsed(&format!(r#"{{"path": "<case>/out", "link": {target}}}"#));
    scratch.planted([&link]);
    for plant in [
        r#"{"path": "<case>/out/planted", "text": "x"}"#,
        r#"{"path": "<case>/out", "mode": 0}"#,
    ] {
        let plant = parsed(plant);
        let outcome = catch_unwind(AssertUnwindSafe(|| scratch.planted([&plant])));
        assert!(outcome.is_err(), "{plant:?}");
    }
    let entries: Vec<_> = fs::read_dir(&sentinel)
        .expect("the sentinel is listed")
        .map(|entry| entry.expect("an entry is read").file_name())
        .collect();
    assert_eq!(entries, [OsStr::new("kept")]);
    assert_eq!(fs::read(sentinel.join("kept")).ok(), Some(b"kept".to_vec()));
    assert!(before.is_some() && mode(&sentinel) == before);
    scratch.planted([&parsed(r#"{"path": "<case>/real/planted", "text": "x"}"#)]);
    assert!(scratch.case.join("real/planted").is_file());
}

/// When a plant replaces `d` by a link to a directory outside the scratch after a mode plant on
/// `<case>/d/f`, the outside file `f` keeps its mode once the scratch is dropped.
#[test]
fn a_mode_whose_parent_a_link_replaced_is_left_as_it_stands() {
    let keeper = Owned::new("envelope-outside");
    let outside = keeper.0.join("outside");
    DirBuilder::new()
        .mode(0o700)
        .create(&outside)
        .expect("the outside directory is made");
    written_file(&outside.join("f"), b"outside");
    fs::set_permissions(outside.join("f"), Permissions::from_mode(0o400)).expect("a mode is set");
    let target = json::text(&Value::String(Text::from_os(outside.as_os_str())));
    let scratch_of = |owned| {
        let mut scratch = Bench::within(owned);
        let plants = [
            r#"{"path": "<case>/d/f", "text": "x"}"#.to_owned(),
            r#"{"path": "<case>/d/f", "mode": 256}"#.to_owned(),
            r#"{"path": "<case>/d", "remove": true}"#.to_owned(),
            format!(r#"{{"path": "<case>/d", "link": {target}}}"#),
        ];
        let plants: Vec<Value> = plants.iter().map(|plant| parsed(plant)).collect();
        scratch.planted(&plants);
        scratch
    };
    drop(scratch_of(Owned::new("envelope-restore")));
    let mode = fs::metadata(outside.join("f")).map(|status| status.permissions().mode() & 0o777);
    assert_eq!(mode.ok(), Some(0o400));
}

/// A good plant ahead of one whose name has no file system bytes leaves nothing on disk, since
/// `planted` decodes the whole batch before the first plant acts.
#[test]
fn a_batch_with_a_malformed_plant_plants_nothing() {
    let mut scratch = Bench::new();
    let plants = [
        parsed(r#"{"path": "<case>/good", "text": "x"}"#),
        parsed(r#"{"path": "<case>/bad\ud800", "text": "x"}"#),
    ];
    let outcome = catch_unwind(AssertUnwindSafe(|| scratch.planted(&plants)));
    assert!(outcome.is_err());
    assert!(fs::symlink_metadata(scratch.case.join("good")).is_err());
    scratch.planted(&plants[..1]);
    assert!(scratch.case.join("good").is_file());
}

/// Under the 16 KiB heap limit, an inventory whose qemu entry is followed by a 4,000-element list
/// exhausts the heap during parsing. `inventory` reports the file as unparsed under the limit and
/// returns its `qemu` entry once the limit lifts.
#[test]
fn an_inventory_that_finds_no_room_is_unparsed() {
    let mut scratch = Bench::new();
    let written = format!(
        r#"{{"qemu": {{"namespace_cases": [], "member_drain_seconds": 10}}, "pad": [{}1]}}"#,
        "1,".repeat(3999)
    );
    let plant = Value::Object({
        let mut plant = Object::new();
        plant.insert("path", string("<top>/scripts/test-inventory.json"));
        plant.insert("text", string(&written));
        plant
    });
    scratch.planted([&plant]);
    let unparsed = heap::limited(16 * 1024, || super::inventory(&scratch.top));
    let reason = unparsed.expect_err("the inventory finds no room");
    assert!(
        reason.starts_with(&Text::from("scripts/test-inventory.json is unparsed: ")),
        "{reason}"
    );
    assert_eq!(
        super::inventory(&scratch.top),
        Ok(parsed(
            r#"{"namespace_cases": [], "member_drain_seconds": 10}"#
        ))
    );
}

/// `checkout_path` returns `x` when the path's top prefix matches `scratch.top` code point for code
/// point. Replacing `é` with two surrogate escapes preserves the OS bytes but changes the code points,
/// so `checkout_path` returns the path as given.
#[test]
fn the_top_is_compared_with_the_resolution_code_point_for_code_point() {
    let scratch = Bench::within(Owned::new("envelope-\u{e9}"));
    let decoded = Text::from_os(scratch.top.as_os_str());
    let escaped = Text::from_code_points(decoded.code_points().flat_map(|code| {
        if code == 0xe9 {
            vec![0xdcc3, 0xdca9]
        } else {
            vec![code]
        }
    }))
    .expect("the escapes are code points");
    assert_ne!(escaped, decoded);
    assert_eq!(escaped.to_os(), decoded.to_os());
    let below = |top: &Text| {
        let mut path = top.clone();
        path.push_str("/x");
        path
    };
    assert_eq!(
        checkout_path(&below(&decoded), &scratch.top),
        Ok(Text::from("x"))
    );
    assert_eq!(
        checkout_path(&below(&escaped), &scratch.top),
        Ok(below(&escaped))
    );
}

/// An empty path's pure form is `.`, which the sentence of a missing runtime writes for it.
#[test]
fn an_empty_path_s_pure_form_is_the_current_directory() {
    assert_eq!(pure(&Text::new()), Text::from("."));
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

#[cfg(target_os = "linux")]
#[test]
fn the_verifier_credits_the_fields_the_writer_fills() {
    let (common, domains, artifact) = crate::verify_receipts::enveloped_fields();
    let mut common: Vec<&str> = common;
    common.sort_unstable();
    let mut expected = ENVELOPE;
    expected.sort_unstable();
    assert_eq!(common, expected);
    let mut names: Vec<&str> = domains.iter().map(|(domain, _)| *domain).collect();
    names.sort_unstable();
    let mut expected = super::super::DEADLINES.map(|(domain, _)| domain.name());
    expected.sort_unstable();
    assert_eq!(names, expected);
    for (domain, fields) in [
        ("asan", ENVELOPED_ASAN.as_slice()),
        ("qemu", ENVELOPED_QEMU.as_slice()),
    ] {
        let (_, found) = domains
            .iter()
            .find(|(named, _)| *named == domain)
            .expect(domain);
        let mut found = found.clone();
        found.sort_unstable();
        let mut expected = fields.to_vec();
        expected.sort_unstable();
        assert_eq!(found, expected, "{domain}");
    }
    assert_eq!(artifact, super::super::records::ARTIFACT_FIELDS);
}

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
    for name in [
        "a record with lineage names its digest",
        "a record with lineage refuses unrecorded",
    ] {
        let refused = sentence(row(name));
        let reason = "holds a line that starts with Archive, which measures one build";
        assert!(refused.contains(reason), "{name}: {refused}");
    }
    let lines = group("lineage lines");
    let row = |name: &str| named(&lines, name).expect("the row locks nothing");
    for name in [
        "a record whose one lineage line is Patches names its digest",
        "a record whose one lineage line is Patches refuses unrecorded",
    ] {
        let refused = sentence(row(name));
        let reason = "holds 0 lines that start with Source; a record's lineage holds Source and \
                      Patches once each";
        assert!(refused.ends_with(reason), "{name}: {refused}");
    }
}

#[test]
fn a_lineage_holds_source_and_patches_once_each_with_a_value() {
    let scratch = Owned::new("lineage-lines");
    let record = scratch.0.join("record");
    let path = Text::from_os(record.as_os_str());
    let head = "Target: t\nHeader digest: h\nOutput: o\n";
    let judged = |lines: &str| {
        let text = format!("{head}{lines}");
        fs::write(&record, &text).expect("the record is written");
        let digest = hexdigest(text.as_bytes());
        let named = lineage(&path, &Text::from(digest.as_str()));
        (named, lineage(&path, &Text::from("unrecorded")), digest)
    };
    for whole in [
        "Source: SPDK a DPDK b\nPatches: p\n",
        "Patches: p\rSource: SPDK a DPDK b\r\n",
    ] {
        let (named, unrecorded, digest) = judged(whole);
        assert_eq!(named, Ok(Text::from(digest.as_str())), "{whole:?}");
        let stale = format!(
            "the lineage unrecorded is not {digest}, the identity of {}; the record is stale",
            record.display()
        );
        assert_eq!(
            unrecorded,
            Err(Refusal::Sentence(Text::from(stale))),
            "{whole:?}"
        );
    }
    for (lines, held) in [
        ("Patches: p\n", "0 lines that start with Source"),
        ("Source: SPDK a DPDK b\n", "0 lines that start with Patches"),
        (
            "Source: SPDK a DPDK b\nPatches: p\nPatches: p\n",
            "2 lines that start with Patches",
        ),
        (
            "Source: SPDK a DPDK b\rSource: SPDK a DPDK b\nPatches: p\n",
            "2 lines that start with Source",
        ),
        (
            "Source: \nPatches: p\n",
            "a Source line that names no value",
        ),
        (
            "Source: SPDK a DPDK b\nPatches: unrecorded\n",
            "a Patches line that names no value",
        ),
        (
            "Source: SPDK a DPDK b\nPatches: stale\n",
            "a Patches line that names no value",
        ),
    ] {
        let refusal = Refusal::Sentence(Text::from(format!(
            "{} holds {held}; a record's lineage holds Source and Patches once each",
            record.display()
        )));
        let (named, unrecorded, _) = judged(lines);
        assert_eq!(named, Err(refusal.clone()), "{lines:?}");
        assert_eq!(unrecorded, Err(refusal), "{lines:?}");
    }
}

/// The allocation bound distinguishes counting repeated `Source: ` lines from storing a slice for each.
#[test]
fn a_repeated_lineage_line_is_counted_without_a_list_of_the_record_s_lines() {
    const LINES: usize = 100_000;
    let scratch = Owned::new("lineage-repeated");
    let record = scratch.0.join("record");
    let path = Text::from_os(record.as_os_str());
    let text = format!(
        "Target: t\nHeader digest: h\nOutput: o\n{}",
        "Source: x\n".repeat(LINES)
    );
    fs::write(&record, text).expect("the record is written");
    let (matched, pass) = heap::asked(|| {
        let read = read_closed(&record, close).expect("the record is read");
        let read = str::from_utf8(&read).expect("the record is UTF-8");
        LINEAGE_LINE
            .captures_iter(read)
            .filter(|found| &found[1] == "Source")
            .count()
    });
    assert_eq!(matched, LINES);
    let (refused, counted) = heap::asked(|| lineage(&path, &Text::from("unrecorded")));
    let held = format!(
        "{} holds {LINES} lines that start with Source; a record's lineage holds Source and \
         Patches once each",
        record.display()
    );
    assert_eq!(refused, Err(Refusal::Sentence(Text::from(held))));
    assert!(
        counted < pass + LINES * size_of::<&str>(),
        "the refusal requested {counted} bytes and one pass over the record {pass}"
    );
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
    let generator = "bindgen 0.73.2, clang version 15.0.7 (<distribution-release-id>), rustfmt 1.10.0-stable (b940084d7e 2026-09-28).";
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

/// `sha256sum` gives [`ROWS_SHA256`] for the bytes of `ROWS`.
const ROWS: &str = concat!(
    "Archive: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  libisal.a\n",
    "Archive: bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  librte_eal.a\n",
    "Archive: cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  libspdk_nvme.a\n",
);
const ROWS_SHA256: &str = "c29ef44cad096418b69678c7cf30e18e97d03939e56c7bcf22a35c02271349f1";
/// `sha256sum` gives [`REBUILT_SHA256`] for the bytes of `REBUILT`. Only the `libisal.a` digest
/// differs between `REBUILT` and [`ROWS`].
const REBUILT: &str = concat!(
    "Archive: dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd  libisal.a\n",
    "Archive: bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  librte_eal.a\n",
    "Archive: cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  libspdk_nvme.a\n",
);
const REBUILT_SHA256: &str = "8c87ed3101484b76bbf52a0f5843a4721a86349ae15b9f8cd5a1cab85e48e2ff";
/// `sha256sum` gives [`ESCAPED_SHA256`] for the bytes of `ESCAPED`, the row of an archive whose
/// name holds a backslash.
const ESCAPED: &str =
    "Archive: \\eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee  lib\\\\n.a\n";
const ESCAPED_SHA256: &str = "b4540d6e6ae7097c6d9eb8190802ddb3730050427cba059a3d03a95315a0e25d";

fn with_rows(name: &str, listed: Option<&[u8]>, reference: Option<&str>) -> Found {
    let measured = listed.map(hexdigest);
    with_measured(name, listed.zip(measured.as_deref()), reference)
}

fn with_measured(name: &str, listed: Option<(&[u8], &str)>, reference: Option<&str>) -> Found {
    let recorded = rows();
    found_with(row_named(&recorded, name), Bench::new(), |scratch, args| {
        if let Some(reference) = reference {
            fs::write(scratch.case.join("artifact.json"), reference).expect("the reference");
        }
        let Some((listed, measured)) = listed else {
            return;
        };
        fs::write(scratch.case.join("rows.txt"), listed).expect("the rows are written");
        let rows = Some(ArchiveRows {
            path: scratch.place(&Text::from("<case>/rows.txt")),
            measured: Text::from(measured),
        });
        match args {
            Args::Asan(args) => args.archive_rows = rows,
            Args::Qemu(args) => args.archive_rows = rows,
        }
    })
}

fn reference_with(member: &str) -> String {
    let reference = planted("<case>/artifact.json");
    let reference = std::str::from_utf8(&reference).expect("the planted reference is UTF-8");
    let (head, members) = reference
        .split_once('{')
        .expect("the reference is an object");
    format!("{head}{{\"archives_sha256\": {member}, {members}")
}

/// The asan envelope records the SHA-256 of its archive rows as `native.archives_sha256` and keeps
/// `native.archives`. A rebuilt `libisal.a` row changes the recorded digest.
#[test]
fn the_asan_envelope_records_the_digest_of_its_archive_rows_and_keeps_its_archives() {
    let native = |rows: &str| {
        let found = with_rows("the asan envelope", Some(rows.as_bytes()), None);
        member(&written(&found), &["native"]).clone()
    };
    let expected = |digest: &str| {
        let native = format!(
            r#"{{"compilers": "GCC: (GNU) 11.5.0", "configure": "{}", "archives": "{}", "archives_sha256": "{digest}", "lineage": "unrecorded"}}"#,
            "c".repeat(64),
            "a".repeat(64)
        );
        sorted(&parsed(&native))
    };
    assert_eq!(sorted(&native(ROWS)), expected(ROWS_SHA256));
    assert_eq!(sorted(&native(REBUILT)), expected(REBUILT_SHA256));
    assert_eq!(sorted(&native(ESCAPED)), expected(ESCAPED_SHA256));
}

#[test]
fn an_archive_rows_file_off_the_form_of_its_rows_is_refused() {
    let row = |digest: &str, name: &str| format!("Archive: {digest}  {name}\n");
    let (sum, upper) = ("a".repeat(64), "A".repeat(64));
    let listed = format!("{sum}  libspdk_nvme.a\n");
    let cases: [(String, &str); 9] = [
        (String::new(), "<case>/rows.txt holds no Archive row"),
        (
            ROWS.trim_end().to_owned(),
            "<case>/rows.txt ends in a line without its line feed",
        ),
        (listed, "line 1 of <case>/rows.txt is no Archive row"),
        (
            format!("{ROWS}\n"),
            "line 4 of <case>/rows.txt is no Archive row",
        ),
        (
            row(&upper, "libisal.a"),
            "line 1 of <case>/rows.txt is no Archive row",
        ),
        (
            row(&sum[1..], "libisal.a"),
            "line 1 of <case>/rows.txt is no Archive row",
        ),
        (row(&sum, ""), "line 1 of <case>/rows.txt is no Archive row"),
        (
            ROWS.replace('\n', "\r\n"),
            "line 1 of <case>/rows.txt is no Archive row",
        ),
        (
            format!("{ROWS}{}", row(&sum, "librte_eal.a")),
            "line 4 of <case>/rows.txt names an archive that an earlier row names",
        ),
    ];
    for (listed, refusal) in cases {
        for name in ["the asan envelope", "the qemu envelope"] {
            let reference = reference_with(&format!("\"{ROWS_SHA256}\""));
            let found = with_rows(name, Some(listed.as_bytes()), Some(&reference));
            assert_eq!(sentence(&found), refusal, "{name}: {listed:?}");
        }
    }
    let recorded = rows();
    let absent = found_with(
        row_named(&recorded, "the asan envelope"),
        Bench::new(),
        |scratch, args| {
            let Args::Asan(args) = args else {
                panic!("the row is an asan run");
            };
            args.archive_rows = Some(ArchiveRows {
                path: scratch.place(&Text::from("<case>/rows.txt")),
                measured: Text::from(ROWS_SHA256),
            });
        },
    );
    assert_eq!(
        sentence(&absent),
        format!(
            "unreadable archive rows <case>/rows.txt: {}",
            io::Error::from_raw_os_error(libc::ENOENT)
        )
    );
}

#[test]
fn archive_rows_off_the_measured_digest_are_refused_ahead_of_every_other_read() {
    let replaced = Some((ROWS.as_bytes(), REBUILT_SHA256));
    let refusal = format!(
        "the archive rows in <case>/rows.txt have the SHA-256 {ROWS_SHA256}, and the run measured \
         {REBUILT_SHA256}"
    );
    let published = reference_with(&format!("\"{ROWS_SHA256}\""));
    for (name, reference) in [
        ("the asan envelope", None),
        ("an absent measurement", None),
        ("the qemu envelope", None),
        ("the qemu envelope", Some(published.as_str())),
        ("the qemu envelope", Some("no JSON")),
    ] {
        let found = with_measured(name, replaced, reference);
        assert_eq!(sentence(&found), refusal, "{name}: {reference:?}");
    }
    let upper = ROWS_SHA256.to_uppercase();
    for measured in ["", &ROWS_SHA256[1..], upper.as_str()] {
        for name in ["the asan envelope", "the qemu envelope"] {
            let found = with_measured(name, Some((ROWS.as_bytes(), measured)), None);
            assert_eq!(
                sentence(&found),
                format!(
                    "the run measured the archive rows as {measured}, which is no SHA-256 digest"
                ),
                "{name}"
            );
        }
    }
}

#[test]
fn the_qemu_envelope_reads_the_reference_s_archives_sha256_against_the_archive_rows() {
    let quoted = |digest: &str| format!("\"{digest}\"");
    let published = reference_with(&quoted(ROWS_SHA256));
    let run = |rows: Option<&str>, reference: Option<&str>| {
        with_rows("the qemu envelope", rows.map(str::as_bytes), reference)
    };
    let bound = written(&run(Some(ROWS), Some(&published)));
    let native = format!(
        r#"{{"compilers": "GCC: (GNU) 11.5.0", "configure": "{}", "archives": "{}", "archives_sha256": "{ROWS_SHA256}", "lineage": "unrecorded"}}"#,
        "c".repeat(64),
        "a".repeat(64)
    );
    assert_eq!(
        sorted(member(&bound, &["native"])),
        sorted(&parsed(&native))
    );
    let recorded = written(&run(None, None));
    assert_eq!(
        sorted(member(&bound, &["artifact"])),
        sorted(member(&recorded, &["artifact"]))
    );
    assert_eq!(
        sorted(&written(&run(Some(REBUILT), None))),
        sorted(&recorded)
    );
    assert_eq!(
        sentence(&run(Some(REBUILT), Some(&published))),
        format!(
            "the artifact's archives_sha256 {ROWS_SHA256} differs from {REBUILT_SHA256}, the \
             SHA-256 of the archive rows in <case>/rows.txt"
        )
    );
    assert_eq!(
        sentence(&run(None, Some(&published))),
        "the artifact reference <case>/artifact.json holds archives_sha256, and the run names no \
         archive rows to read it against"
    );
    let upper = quoted(&ROWS_SHA256.to_uppercase());
    for member in ["null", "7", "\"\"", &quoted(&ROWS_SHA256[1..]), &upper] {
        assert_eq!(
            sentence(&run(Some(ROWS), Some(&reference_with(member)))),
            "the artifact reference <case>/artifact.json holds an archives_sha256 that is no \
             SHA-256 digest",
            "{member}"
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
    let (read, unread) = (
        row_named(&rows, "an absent inventory"),
        row_named(&rows, "an absent inventory under a zero run deadline"),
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

fn resolved() -> Vec<&'static Object> {
    let resolved = document()
        .get("resolved")
        .expect("the document holds its resolved rows");
    list(resolved, "the resolved rows")
        .iter()
        .map(|row| object(row, "a resolved row"))
        .collect()
}

fn resolved_member(row: &'static Object, key: &str) -> Option<&'static str> {
    row.get(key).map(|value| utf8(text(value, key)))
}

fn resolved_in(row: &'static Object, mut scratch: Bench) -> Result<String, String> {
    let plants = row.get("plants").expect("a resolved row holds its plants");
    scratch.planted(list(plants, "a resolved row's plants"));
    let path = text(
        row.get("path").expect("a resolved row holds its path"),
        "a path",
    );
    checkout_path(&scratch.place(path), &scratch.top)
        .map(|resolved| scratch.mark(&resolved))
        .map_err(|refusal| match refusal {
            Refusal::Fault(fault) => scratch.mark_fault(fault),
            Refusal::Sentence(sentence) => panic!("a resolution gives no sentence: {sentence}"),
        })
}

/// `resolved_agrees` panics unless `found` is the row's recorded return, or the fault that
/// [`UNRESOLVED`] pairs with the row's recorded exception. It returns whether the row is a fault.
fn resolved_agrees(row: &'static Object, found: Result<String, String>) -> bool {
    let name = resolved_member(row, "row").expect("a resolved row names itself");
    match (
        resolved_member(row, "returns"),
        resolved_member(row, "raises"),
    ) {
        (Some(returned), None) => {
            assert_eq!(found.as_ref().map(String::as_str), Ok(returned), "{name}");
            false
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
            true
        }
        _ => panic!("the resolved row {name} holds one outcome"),
    }
}

#[test]
fn the_install_record_is_named_relative_to_the_top_where_it_resolves_under_it() {
    let rows = resolved();
    let faults = rows
        .iter()
        .filter(|row| resolved_agrees(row, resolved_in(row, Bench::new())))
        .count();
    assert_eq!(faults, UNRESOLVED.len());
    assert_eq!(rows.len(), 7);
}

#[test]
fn each_accelerator_a_run_names_is_one_a_measurement_admits() {
    assert_eq!([Accel::Kvm, Accel::Tcg].map(Accel::name), ACCELERATORS);
}

#[test]
fn the_recorded_documents_first_member_names_its_recording() {
    let recorded_text = include_str!("envelope_recorded.json");
    for local in ["/home/", "/data/", "amzn2023"] {
        assert_eq!(
            recorded_text.find(local),
            None,
            "the byte offset of {local} in the recording"
        );
    }
    const COMMIT: &str = "at commit 1859e27627db57b342bc9350aa97f05c0f4ba745,";
    const INTERPRETER: &str = "under Python 3.9.25 (Unicode 13.0.0) started as python3 -I -B";
    const RECORDER: &str = "7a683b500e19cd2f1ed66a76a34f35d4228395797ed228fd08b74c7ab951ad7f";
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

/// The case places either a directory or a FIFO with no writer at the reference's name. A writer
/// that opens the reference with a blocking open waits on the FIFO. A writer that reads the
/// reference without a type check reports the directory with the system's `EISDIR` text.
#[test]
fn the_qemu_envelope_refuses_a_reference_that_is_no_regular_file_with_no_wait() {
    use std::sync::mpsc;
    use std::time::Duration;

    for kind in ["directory", "fifo"] {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let recorded = rows();
            let row = row_named(&recorded, "the qemu envelope");
            let found = found_with(row, Bench::new(), |scratch, _| {
                let reference = scratch.case.join("artifact.json");
                fs::remove_file(&reference).expect("the planted reference is removed");
                if kind == "directory" {
                    DirBuilder::new()
                        .mode(0o700)
                        .create(&reference)
                        .expect("the directory is made");
                } else {
                    let named = std::ffi::CString::new(reference.as_os_str().as_bytes())
                        .expect("the path holds no NUL");
                    // SAFETY: `named` is a NUL-terminated C string that lives until `mkfifo` returns.
                    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
                }
            });
            sender.send(sentence(&found).to_owned()).ok();
        });
        let refused = receiver
            .recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|error| panic!("{kind}: the writer gave no outcome: {error}"));
        assert_eq!(
            refused, "unreadable artifact reference <case>/artifact.json: it is no regular file",
            "{kind}"
        );
    }
}
