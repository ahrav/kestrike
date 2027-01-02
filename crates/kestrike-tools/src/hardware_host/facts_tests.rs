//! Each case builds its `/proc` and `/sys` trees in a scratch directory and its [`Kernel`] from fixed
//! values. The recorded rows hold the values the Python lane gave for the same trees and values at
//! the commit the document's `recorded` member names, beside the blob of each file the recorder
//! loaded and the recorder's program.
//!
//! A change that departs by intent from a rule the recorded script held removes the rows that rule
//! decides in the same change and names them there with its reason; the repository's history keeps
//! the rows.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{
    FactsError, Kernel, Refused, Unread, bytes_within, device_identities, host_facts, read,
    read_made, read_within, text_looked, word,
};
use crate::cpuinfo::cpu_model;
use crate::hardware_host::registry::recording;
use crate::hardware_host::within::{fifo, partner, released};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("facts_recorded.json")).expect("the recorded document is JSON")
});

fn recorded(name: &str) -> &'static [Value] {
    let Value::Object(document) = &*RECORDED else {
        panic!("the recorded document is an object");
    };
    match document.get(name) {
        Some(Value::Array(rows)) => rows,
        other => panic!("the recorded document holds the rows {name}, not {other:?}"),
    }
}

fn field<'a>(row: &'a Value, key: &str) -> &'a Value {
    let Value::Object(row) = row else {
        panic!("a recorded row is an object, not {row:?}");
    };
    row.get(key)
        .unwrap_or_else(|| panic!("the row {row:?} holds {key}"))
}

fn text(value: &Value) -> Text {
    match value {
        Value::String(text) => text.clone(),
        other => panic!("a text, not {other:?}"),
    }
}

fn number(value: &Value) -> i64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("an i64"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn bytes(hex: &Text) -> Vec<u8> {
    let digits = hex.to_str().expect("hexadecimal digits").as_bytes();
    assert!(
        digits.len().is_multiple_of(2) && digits.iter().all(u8::is_ascii_hexdigit),
        "pairs of hexadecimal digits, not {hex:?}"
    );
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).expect("ASCII"), 16).expect("a byte")
        })
        .collect()
}

struct Tree {
    scratch: Scratch,
    modes: Vec<PathBuf>,
    bypassed: bool,
}

impl Tree {
    fn new(entries: &[Value]) -> Self {
        Self::build(entries).unwrap_or_else(|refused| panic!("{refused}"))
    }

    /// `build` creates every directory itself, one level at a time, and keeps the set it created. It
    /// rejects an entry when `components()` yields a non-`Normal` component, when the spelling ends in
    /// `/` or `/.`, or when an ancestor matches a previously recorded link entry. It also rejects mode
    /// entries outside the set of directories it created; a refusal precedes every change of a mode.
    fn build(entries: &[Value]) -> Result<Self, String> {
        let scratch = Scratch::new("host-facts");
        let mut made = BTreeSet::from([scratch.0.clone()]);
        let (mut links, mut later) = (Vec::new(), Vec::new());
        for entry in entries {
            let entry = items(entry);
            let spelled = text(&entry[0]).to_os().expect("a path of bytes");
            let below = PathBuf::from(&spelled);
            let plain = below
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            let raw = spelled.as_bytes();
            if !plain || raw.ends_with(b"/") || raw.ends_with(b"/.") {
                return Err(format!("{below:?} spells no path of plain names"));
            }
            if below
                .ancestors()
                .skip(1)
                .any(|above| links.contains(&above.to_owned()))
            {
                return Err(format!("{below:?} lies below a link entry"));
            }
            let path = scratch.0.join(&below);
            let kind = text(&entry[1]);
            if kind == "mode" {
                later.push((path, number(&entry[2])));
                continue;
            }
            let directories = if kind == "dir" {
                below.as_path()
            } else {
                below.parent().expect("a path below the root")
            };
            let mut directory = scratch.0.clone();
            for name in directories.components() {
                directory.push(name);
                match DirBuilder::new().mode(0o700).create(&directory) {
                    Ok(()) => drop(made.insert(directory.clone())),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => panic!("{directory:?} is made: {error}"),
                }
            }
            if !made.contains(&directory) {
                return Err(format!("{directory:?} is no directory the tree made"));
            }
            if kind == "file" {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .and_then(|mut file| file.write_all(&bytes(&text(&entry[2]))))
                    .expect("the file is written");
            } else if kind == "link" {
                symlink(text(&entry[2]).to_str().expect("a UTF-8 target"), &path)
                    .expect("the link is made");
                links.push(below);
            } else if kind != "dir" {
                panic!("an entry of kind {kind:?}");
            }
        }
        if let Some((path, _)) = later.iter().find(|(path, _)| !made.contains(path)) {
            return Err(format!("{path:?} is no directory the tree made"));
        }
        let mut modes = Vec::new();
        let mut bypassed = false;
        for (path, mode) in later {
            let mode = u32::try_from(mode).expect("a mode");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
            modes.push(path.clone());
            let refused = |result: io::Result<()>| match result {
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => false,
                Err(error) if error.kind() == io::ErrorKind::NotFound => true,
                Ok(()) => true,
                Err(error) => panic!("{path:?} answers the probe with {error}"),
            };
            if mode & 0o100 == 0 {
                bypassed |= refused(fs::metadata(path.join("probe")).map(drop));
            }
            if mode & 0o400 == 0 {
                bypassed |= refused(fs::read_dir(&path).map(drop));
            }
        }
        Ok(Self {
            scratch,
            modes,
            bypassed,
        })
    }

    fn root(&self) -> &Path {
        &self.scratch.0
    }

    fn spelled(&self) -> Text {
        Text::from_os(self.root().as_os_str())
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        for path in &self.modes {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        }
    }
}

fn swapped(value: &Value, from: &Text, to: &Text) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| swapped(item, from, to)).collect())
        }
        Value::Object(object) => {
            let mut swapped_object = Object::new();
            for (key, item) in object.iter() {
                swapped_object.insert(key.replace(from, to), swapped(item, from, to));
            }
            Value::Object(swapped_object)
        }
        other => other.clone(),
    }
}

fn placed(value: &Value, tree: &Tree) -> Value {
    swapped(value, &Text::from("{root}"), &tree.spelled())
}

/// The recorded `memlock` value `-1` encodes the all-ones 64-bit limit.
fn kernel(row: &Value) -> Kernel {
    let words = items(field(row, "uname"));
    let processor = match field(row, "processor") {
        Value::Null => Text::new(),
        other => text(other),
    };
    let limits = items(field(row, "memlock"));
    Kernel::new(
        [0, 1, 2, 3, 4].map(|at| text(&words[at])),
        processor,
        number(field(row, "page_size")),
        [0, 1].map(|at| number(&limits[at]).cast_unsigned()),
    )
}

/// A predicate that tests whether a [`FactsError`] matches the recorded Python exception `fault`.
fn kinds(fault: &Text) -> fn(&FactsError) -> bool {
    match fault.to_str().expect("an exception name") {
        "PermissionError" => |error| {
            matches!(
                error,
                FactsError::Question { .. } | FactsError::Listing { .. }
            )
        },
        "IndexError" => |error| matches!(error, FactsError::Hugepage(_)),
        "AttributeError" => |error| matches!(error, FactsError::Shape { .. }),
        "TypeError" => |error| matches!(error, FactsError::Walk { .. } | FactsError::Member { .. }),
        "ValueError" | "UnicodeEncodeError" => |error| matches!(error, FactsError::Name(_)),
        other => panic!("a recorded exception {other}"),
    }
}

fn judged(
    row: &Value,
    found: Result<Value, FactsError>,
    tree: &Tree,
    key: &str,
) -> Result<(), String> {
    let Value::Object(members) = row else {
        panic!("a recorded row is an object");
    };
    match (members.get("value"), found) {
        (Some(value), Ok(found)) => {
            let value = placed(value, tree);
            (found == value)
                .then_some(())
                .ok_or_else(|| format!("{found:?}, recorded {value:?}"))
        }
        (None, Err(error)) => {
            let fault = text(field(row, "fault"));
            let Value::Bool(handled) = *field(row, "handled") else {
                panic!("a recorded handled is a boolean");
            };
            let sentence = error.to_string();
            let shown = tree.root().display().to_string();
            let expected = SENTENCES
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, sentence)| sentence.replace("{root}", &shown));
            (kinds(&fault)(&error)
                && error.handled() == handled
                && expected.as_deref() == Some(sentence.as_str()))
            .then_some(())
            .ok_or_else(|| {
                format!("{sentence}, recorded {fault} handled {handled}, expected {expected:?}")
            })
        }
        (Some(value), Err(error)) => Err(format!("{error}, recorded {value:?}")),
        (None, Ok(found)) => Err(format!("{found:?}, recorded {:?}", field(row, "fault"))),
    }
}

fn failures(rows: &[Value], mut judge: impl FnMut(&Value) -> Result<(), String>) -> Vec<String> {
    rows.iter()
        .enumerate()
        .filter_map(|(at, row)| judge(row).err().map(|why| format!("row {at}: {why}")))
        .collect()
}

/// The families of the document behind its head, each with the count of its rows.
const FAMILIES: [(&str, usize); 6] = [
    ("cpuinfo", 330),
    ("cpu_model_read", 24),
    ("read", 17),
    ("device_identities", 29),
    ("host_facts", 128),
    ("device_identities_tree", 25),
];

#[test]
fn the_document_names_its_recording_and_holds_each_family_s_rows() {
    let Value::Object(document) = &*RECORDED else {
        panic!("the recorded document is an object");
    };
    let head = document.get("recorded").expect("the document's head");
    recording(head, &["SENTENCES", "kinds"]).expect("the head holds");
    let families: Vec<(String, usize)> = document
        .iter()
        .skip(1)
        .map(|(name, rows)| (name.to_string(), items(rows).len()))
        .collect();
    let expected: Vec<(String, usize)> = FAMILIES
        .iter()
        .map(|(name, count)| ((*name).to_owned(), *count))
        .collect();
    assert_eq!(families, expected);
}

#[test]
fn each_recorded_read_gives_the_recorded_text() {
    let rows = recorded("read");
    let failed = failures(rows, |row| {
        let tree = Tree::new(items(field(row, "tree")));
        let mut path = OsString::from(tree.root());
        path.push(
            text(field(row, "spelling"))
                .to_os()
                .expect("a path of bytes"),
        );
        let found = read(Path::new(&path)).map_or(Value::Null, Value::String);
        judged(row, Ok(found), &tree, "")
    });
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(rows.len(), 17);
}

#[test]
fn each_recorded_name_list_gives_the_recorded_identities() {
    let tree = Tree::new(recorded("device_identities_tree"));
    let rows = recorded("device_identities");
    let failed = failures(rows, |row| {
        let names: Vec<Text> = items(&placed(field(row, "names"), &tree))
            .iter()
            .map(text)
            .collect();
        let found = device_identities(&tree.root().join("sys"), &names).map(Value::Object);
        let key = names.iter().map(Text::repr).collect::<Vec<_>>().join(" ");
        judged(row, found, &tree, &key)
    });
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(rows.len(), 29);
}

#[test]
fn each_recorded_host_gives_the_recorded_facts() {
    let rows = recorded("host_facts");
    let (mut moded, mut bypassed) = (0, 0);
    let failed = failures(rows, |row| {
        let entries = items(field(row, "tree"));
        let tree = Tree::new(entries);
        moded += usize::from(!tree.modes.is_empty());
        if tree.bypassed {
            bypassed += 1;
            return Ok(());
        }
        let found = host_facts(
            &tree.root().join("proc"),
            &tree.root().join("sys"),
            &kernel(field(row, "kernel")),
            &placed(field(row, "row"), &tree),
        )
        .map(Value::Object);
        let label = text(field(row, "label"));
        let key = label.to_str().expect("a UTF-8 label");
        judged(row, found, &tree, key).map_err(|why| format!("{label}: {why}"))
    });
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(rows.len(), 128);
    assert_eq!(moded, 6);
    assert!(
        bypassed == 0 || bypassed == moded,
        "{bypassed} of {moded} refusals bypassed"
    );
}

#[test]
fn each_recorded_cpuinfo_file_gives_the_recorded_model() {
    let rows = recorded("cpu_model_read");
    let mut undecodable = 0;
    let failed = failures(rows, |row| {
        let entries = items(field(row, "tree"));
        let tree = Tree::new(entries);
        let found = cpu_model(
            None,
            &tree.root().join("proc"),
            &text(field(row, "machine")),
            &text(field(row, "processor")),
        );
        let Value::Object(members) = row else {
            panic!("a recorded row is an object");
        };
        match (members.get("value"), found) {
            (Some(value), Ok(model)) if *value == Value::String(model.clone()) => Ok(()),
            (None, Err(error))
                if text(field(row, "fault")) == "UnicodeDecodeError"
                    && *field(row, "handled") == Value::Bool(true) =>
            {
                undecodable += 1;
                let [entry] = entries else {
                    panic!("an undecodable row holds the one file");
                };
                let file = bytes(&text(&items(entry)[2]));
                let cut = std::str::from_utf8(&file).expect_err("the file is no UTF-8");
                (error.as_bytes() == file && error.utf8_error() == cut)
                    .then_some(())
                    .ok_or_else(|| format!("{error:?} names other bytes than the file's"))
            }
            (value, found) => Err(format!("{found:?}, recorded {value:?}")),
        }
    });
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(rows.len(), 24);
    assert_eq!(undecodable, 3);
}

fn host_with_cpuinfo(cpuinfo: &str, machine: &str, processor: &str) -> Object {
    let tree = Scratch::new("host-cpuinfo");
    let proc = tree.0.join("proc");
    DirBuilder::new()
        .mode(0o700)
        .create(&proc)
        .expect("proc is made");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(proc.join("cpuinfo"))
        .and_then(|mut file| file.write_all(cpuinfo.as_bytes()))
        .expect("cpuinfo is written");
    let kernel = Kernel::new(
        ["Linux", "node", "6.12.0", "#1 SMP", machine].map(Text::from),
        Text::from(processor),
        4096,
        [65536, 65536],
    );
    host_facts(&proc, &tree.0.join("sys"), &kernel, &Value::Null).expect("the facts are read")
}

fn texts(words: &[&str]) -> Value {
    Value::Array(
        words
            .iter()
            .map(|word| Value::String(Text::from(*word)))
            .collect(),
    )
}

#[test]
fn the_cpu_features_are_those_every_processor_record_reports() {
    let x86 = "flags\t\t: fpu sse4_2 pclmulqdq avx512f vpclmulqdq\nvmx flags\t: ept\n";
    let arm = "Features\t: fp asimd aes pmull\n";
    let fewer = x86.replace(" vpclmulqdq", "");
    let cases: [(String, &[&str]); 6] = [
        (
            format!("processor\t: 0\n{x86}\nprocessor\t: 1\n{fewer}"),
            &["avx512f", "fpu", "pclmulqdq", "sse4_2"],
        ),
        (
            format!("processor\t: 0\n{x86}\nprocessor\t: 1\n{x86}"),
            &["avx512f", "fpu", "pclmulqdq", "sse4_2", "vpclmulqdq"],
        ),
        (
            format!("processor\t: 0\n{arm}"),
            &["aes", "asimd", "fp", "pmull"],
        ),
        (format!("processor\t: 0\n{arm}\nprocessor\t: 1\n"), &[]),
        (format!("processor\t: 0\n{arm}\nprocessor 1\n{arm}"), &[]),
        ("processor\t: 0\n".to_owned(), &[]),
    ];
    for (cpuinfo, features) in cases {
        let host = host_with_cpuinfo(&cpuinfo, "x86_64", "x86_64");
        assert_eq!(
            host.get("cpu_features"),
            Some(&texts(features)),
            "{cpuinfo:?}"
        );
    }
}

fn core(n: u32, part: &str) -> String {
    format!(
        "processor\t: {n}\nBogoMIPS\t: 2000.00\nFeatures\t: fp asimd aes pmull\nCPU implementer\t: 0x41\n\
         CPU architecture: 8\nCPU variant\t: 0x0\nCPU part\t: {part}\nCPU revision\t: 1\n"
    )
}

fn family(lines: &[(&str, &str)]) -> Value {
    let mut identity = Object::new();
    for (name, value) in lines {
        identity.insert(*name, Value::String(Text::from(*value)));
    }
    Value::Object(identity)
}

/// The family is the identity lines every record reports: implementer and part on aarch64, vendor,
/// family and model on x86_64. Disagreeing, repeated, missing or blank lines, no record, and a machine
/// without identity lines give `unreadable`; `cpu` falls back to the same lines from the same read.
#[test]
fn the_cpu_family_is_the_identity_every_processor_record_reports() {
    let arm = [core(0, "0xd4f"), core(1, "0xd4f")].join("\n");
    let x86 = "processor\t: 0\nvendor_id\t: GenuineIntel\ncpu family\t: 6\nmodel\t\t: 143\nmodel name\t: Xeon\n";
    let graviton = [("CPU implementer", "0x41"), ("CPU part", "0xd4f")];
    let intel = [
        ("vendor_id", "GenuineIntel"),
        ("cpu family", "6"),
        ("model", "143"),
    ];
    assert!(!arm.contains("model name"));
    let part = "CPU part\t: 0xd4f\n";
    type Row<'a> = (String, &'a str, Option<&'a [(&'a str, &'a str)]>);
    let rows: [Row; 11] = [
        (arm.clone(), "aarch64", Some(&graviton)),
        (core(0, "0xd4f") + "\n" + &core(1, "0xd40"), "aarch64", None),
        (core(0, "0xd40") + &core(1, "0xd4f"), "aarch64", None),
        (arm.replace(part, &format!("{part}{part}")), "aarch64", None),
        (arm.replacen(part, "", 1), "aarch64", None),
        (arm.replace(part, ""), "aarch64", None),
        (arm.replace(part, "CPU part\t:\n"), "aarch64", None),
        (
            arm.replace("processor\t: 1\n", "processor 1\n"),
            "aarch64",
            None,
        ),
        (String::new(), "aarch64", None),
        (arm.clone(), "riscv64", None),
        (x86.to_owned(), "x86_64", Some(&intel)),
    ];
    let proc = Path::new("/nonexistent-proc");
    for (cpuinfo, machine, lines) in rows {
        let text = Text::from(cpuinfo.as_str());
        let identity = crate::cpuinfo::cpu_identity(&text, &Text::from(machine));
        let expected = lines.map(family);
        assert_eq!(
            identity.as_deref().map(family_of),
            expected,
            "{cpuinfo:?} on {machine}"
        );
        let host = host_with_cpuinfo(&cpuinfo, machine, "fallback");
        let unreadable = Value::String(Text::from("unreadable"));
        assert_eq!(
            host.get("cpu_family"),
            Some(expected.as_ref().unwrap_or(&unreadable))
        );
        let model = cpu_model(
            Some(&text),
            proc,
            &Text::from(machine),
            &Text::from("fallback"),
        )
        .expect("a given text is read");
        assert_eq!(
            host.get("cpu"),
            Some(&Value::String(model)),
            "one cpuinfo read feeds both"
        );
    }
    let models = [
        (
            arm.clone(),
            "aarch64",
            "CPU implementer 0x41, CPU part 0xd4f",
        ),
        (x86.to_owned(), "x86_64", "Xeon"),
        (
            x86.replace("Xeon", ""),
            "x86_64",
            "vendor_id GenuineIntel, cpu family 6, model 143",
        ),
        (
            x86.replace("model name\t: Xeon", "model name"),
            "x86_64",
            "vendor_id GenuineIntel, cpu family 6, model 143",
        ),
        (format!("{x86}model name\t: Xeon\n"), "x86_64", "fallback"),
        (String::new(), "aarch64", "fallback"),
    ];
    for (cpuinfo, machine, model) in models {
        let found = cpu_model(
            Some(&Text::from(cpuinfo.as_str())),
            proc,
            &Text::from(machine),
            &Text::from("fallback"),
        );
        assert_eq!(found.expect("a given text is read"), model, "{cpuinfo:?}");
    }
    let tree = Scratch::new("cpuinfo-reads");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tree.0.join("cpuinfo"))
        .and_then(|mut file| file.write_all(arm.as_bytes()))
        .expect("cpuinfo is written");
    let aarch64 = Text::from("aarch64");
    let read = cpu_model(None, &tree.0, &aarch64, &Text::from("fallback"));
    assert_eq!(read.expect("UTF-8"), "CPU implementer 0x41, CPU part 0xd4f");
    let absent = cpu_model(None, &tree.0.join("absent"), &aarch64, &Text::new());
    assert_eq!(absent.expect("a failed read is the empty text"), "unknown");
}

fn family_of(identity: &[(&'static str, Text)]) -> Value {
    let mut lines = Object::new();
    for (name, value) in identity {
        lines.insert(*name, Value::String(value.clone()));
    }
    Value::Object(lines)
}

const SENTENCES: [(&str, &str); 27] = [
    (
        "iommu_groups refused question",
        "iommu_groups: the status of {root}/sys/kernel/iommu_groups cannot be read: Permission denied \
         (os error 13)",
    ),
    (
        "iommu_groups refused listing",
        "iommu_groups: {root}/sys/kernel/iommu_groups cannot be listed: Permission denied (os error 13)",
    ),
    (
        "vfio_pci refused question",
        "vfio_pci_loaded: the status of {root}/sys/module/vfio_pci cannot be read: Permission denied \
         (os error 13)",
    ),
    (
        "meminfo no colon",
        "hugepage_size: the first Hugepagesize line of meminfo holds no colon: 'Hugepagesize 2048 kB'",
    ),
    (
        "row truthy list row",
        "devices: the row is truthy and of kind list, no object",
    ),
    (
        "row truthy text row",
        "devices: the row is truthy and of kind str, no object",
    ),
    (
        "row truthy number row",
        "devices: the row is truthy and of kind int, no object",
    ),
    (
        "row true row",
        "devices: the row is truthy and of kind bool, no object",
    ),
    (
        "row list envelope",
        "devices: the envelope is truthy and of kind list, no object",
    ),
    (
        "row text envelope",
        "devices: the envelope is truthy and of kind str, no object",
    ),
    (
        "row number devices",
        "devices: the envelope's devices is of kind int, which cannot be walked",
    ),
    (
        "row true devices",
        "devices: the envelope's devices is of kind bool, which cannot be walked",
    ),
    (
        "row float devices",
        "devices: the envelope's devices is of kind float, which cannot be walked",
    ),
    (
        "row integer item",
        "devices: a device name is of kind int, no text",
    ),
    (
        "row mixed items",
        "devices: a device name is of kind int, no text",
    ),
    (
        "row null item",
        "devices: a device name is of kind NoneType, no text",
    ),
    (
        "row nested item",
        "devices: a device name is of kind list, no text",
    ),
    (
        "row two nested",
        "devices: a device name is of kind list, no text",
    ),
    ("row nul name", "devices: the name 'a\\x00' names no path"),
    (
        "row surrogate name",
        "devices: the name '\\ud800' names no path",
    ),
    (
        "two faults: no colon, list row",
        "hugepage_size: the first Hugepagesize line of meminfo holds no colon: 'Hugepagesize 2048 kB'",
    ),
    (
        "two faults: refused listing, no colon",
        "iommu_groups: {root}/sys/kernel/iommu_groups cannot be listed: Permission denied (os error 13)",
    ),
    (
        "two faults: list envelope, refused vfio_pci",
        "devices: the envelope is truthy and of kind list, no object",
    ),
    (
        "two faults: integer item, refused vfio_pci",
        "devices: a device name is of kind int, no text",
    ),
    ("'a\\x00b'", "devices: the name 'a\\x00b' names no path"),
    ("'\\ud800'", "devices: the name '\\ud800' names no path"),
    (
        "'0000:00:1f.0' '\\ud800'",
        "devices: the name '\\ud800' names no path",
    ),
];

#[test]
fn a_uname_field_reads_up_to_its_first_nul_with_each_other_byte_escaped() {
    let field = |bytes: &[u8]| -> Vec<libc::c_char> {
        bytes
            .iter()
            .map(|&byte| libc::c_char::from_ne_bytes([byte]))
            .collect()
    };
    assert_eq!(word(&field(b"\0aarch64")), Text::new());
    let escaped = Text::from_code_points([0xdcff, u32::from(b'a')]).expect("code points");
    assert_eq!(word(&field(b"\xffa\0after")), escaped);
    assert_eq!(word(&field(b"no nul")), "no nul");
    assert_eq!(word(&field("\u{e9}t\u{e9}\0".as_bytes())), "\u{e9}t\u{e9}");
}

fn spelled(root: &Path, tail: &str) -> PathBuf {
    let mut path = OsString::from(root);
    path.push(tail);
    PathBuf::from(path)
}

/// A FIFO with no writer stands at a fact file's name. `read` returns `None` for each spelling of
/// the name and for a link to a character device, and `cpu_model` returns the fallback `"word"`
/// while the `cpuinfo` FIFO has no writer.
#[test]
fn a_read_of_a_target_that_is_no_regular_file_gives_no_text() {
    let tree = Scratch::new("host-facts-fifo");
    let name = tree.0.join("f");
    fifo(&name);
    for tail in ["/f", "/f/", "/f/."] {
        let (path, held) = (spelled(&tree.0, tail), name.clone());
        let found = released(
            "the read of a FIFO",
            move || read(&path),
            move || partner(&held),
        );
        assert_eq!(found, None, "{tail}");
    }
    symlink("/dev/null", tree.0.join("device")).expect("the link is made");
    assert_eq!(read(&tree.0.join("device")), None);
    let proc = tree.0.join("proc");
    DirBuilder::new()
        .mode(0o700)
        .create(&proc)
        .expect("proc is made");
    let cpuinfo = proc.join("cpuinfo");
    fifo(&cpuinfo);
    let model = released(
        "the model's read of a FIFO",
        move || cpu_model(None, &proc, &Text::from("aarch64"), &Text::from("word")),
        move || partner(&cpuinfo),
    );
    assert_eq!(model.expect("no byte is decoded"), "word");
}

/// What stands at the name of the VFIO parameter `enable_unsafe_noiommu_mode` in a row of
/// [`a_noiommu_parameter_that_stands_unread_makes_vfio_unreadable`].
#[derive(Clone, Copy, Debug)]
enum Parameter {
    Absent,
    Holds(&'static str),
    Directory,
    Fifo,
    /// A file that holds `Y` and whose mode grants no read.
    Closed,
    /// A link to `/proc/self/mem`, which opens as a regular file and fails its first read with `EIO`.
    Failing,
    /// The last of a chain of 41 links, each to the one made ahead of it, whose first names a
    /// regular file that holds `Y`: one link more than the kernel follows in a lookup.
    Chained,
    /// A link to itself.
    Looped,
    /// A link to a name that holds no entry.
    Dangling,
}

/// A parameter of 64 bytes: `Y` and 63 line feeds.
const PARAMETER_AT_BOUND: &str = concat!(
    "Y\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n",
    "\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n",
    "\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n",
    "\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n",
);

/// A parameter of 65 bytes: [`PARAMETER_AT_BOUND`] and one line feed more.
const PARAMETER_PAST_BOUND: &str = concat!(
    "Y\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n",
    "\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n",
    "\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n",
    "\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n",
    "\n",
);

/// A parameter that stands and was not read may hold `Y`, so `vfio` is `unreadable` for it, beside
/// an IOMMU group and beside none, and `vfio_noiommu` is null. A directory and a FIFO at the
/// parameter's name give no user a text. A file of mode 0 gives none to a user whom its mode bits
/// bind; a user who passes them, as root does, reads its `Y`, and the row then holds `noiommu`. A
/// link to `/proc/self/mem` opens for every user and gives none its first read. A chain of 41
/// links that ends at a file holding `Y` gives the lookup `ELOOP`, as a link to itself does: the
/// lookup read no parameter, and a reader that takes `ELOOP` for an absent path records `iommu`
/// or `unavailable` there. The plain readers still give none for the chain. A parameter of 64
/// bytes, `Y` and 63 line feeds, reads as `Y`; one byte longer it is no such parameter and
/// stands unread, where a read with no bound strips the same text to `Y` and records `noiommu`.
/// The control rows
/// hold the facts of an absent parameter, of a link to nothing and of each text. A read that
/// waited for the FIFO's
/// writer fails the case at the bound.
#[test]
fn a_noiommu_parameter_that_stands_unread_makes_vfio_unreadable() {
    use Parameter::{Absent, Chained, Closed, Dangling, Directory, Failing, Fifo, Holds, Looped};
    // What stands, `vfio` beside an IOMMU group and beside none, and `vfio_noiommu`.
    let (at_bound, past_bound) = (PARAMETER_AT_BOUND, PARAMETER_PAST_BOUND);
    assert_eq!((at_bound.len(), past_bound.len()), (64, 65));
    let rows: [(Parameter, [&str; 2], Option<&str>); 13] = [
        (Directory, ["unreadable", "unreadable"], None),
        (Holds(past_bound), ["unreadable", "unreadable"], None),
        (Holds(at_bound), ["noiommu", "noiommu"], Some("Y")),
        (Fifo, ["unreadable", "unreadable"], None),
        (Closed, ["unreadable", "unreadable"], None),
        (Failing, ["unreadable", "unreadable"], None),
        (Chained, ["unreadable", "unreadable"], None),
        (Looped, ["unreadable", "unreadable"], None),
        (Absent, ["iommu", "unavailable"], None),
        (Dangling, ["iommu", "unavailable"], None),
        (Holds("N"), ["iommu", "unavailable"], Some("N")),
        (Holds("Y"), ["noiommu", "noiommu"], Some("Y")),
        (Holds(""), ["iommu", "unavailable"], Some("")),
    ];
    let kernel = Kernel::new(
        ["Linux", "node", "6.12.0", "#1 SMP", "aarch64"].map(Text::from),
        Text::from("aarch64"),
        4096,
        [65536, 65536],
    );
    let mut failed = Vec::new();
    for (planted, vfio, noiommu) in rows {
        for (grouped, vfio) in [true, false].into_iter().zip(vfio) {
            let tree = Scratch::new("host-vfio");
            let (proc, sys) = (tree.0.join("proc"), tree.0.join("sys"));
            let parameter = sys.join("module/vfio/parameters/enable_unsafe_noiommu_mode");
            let above = parameter.parent().expect("the parameter's directory");
            fs::create_dir_all(above).expect("the parameter's directory is made");
            if grouped {
                fs::create_dir_all(sys.join("kernel/iommu_groups/0")).expect("the group is made");
            }
            let mut expected = (vfio, noiommu);
            match planted {
                Absent => {}
                Holds(text) => fs::write(&parameter, text).expect("the parameter is written"),
                Directory => fs::create_dir(&parameter).expect("the directory is made"),
                Fifo => fifo(&parameter),
                Failing => symlink("/proc/self/mem", &parameter).expect("the link is made"),
                Looped => symlink(&parameter, &parameter).expect("the link is made"),
                Dangling => symlink(above.join("gone"), &parameter).expect("the link is made"),
                Chained => {
                    let mut to = above.join("held");
                    fs::write(&to, "Y").expect("the chain's file is written");
                    for link in 0..41 {
                        let at = match link {
                            40 => parameter.clone(),
                            _ => above.join(format!("link-{link}")),
                        };
                        symlink(&to, &at).expect("the link is made");
                        to = at;
                    }
                    let held = fs::read_to_string(above.join("link-39"));
                    assert_eq!(held.expect("40 links are followed"), "Y");
                    let lookup = fs::metadata(&parameter).expect_err("41 links are not");
                    assert_eq!(lookup.raw_os_error(), Some(libc::ELOOP));
                    assert_eq!(read(&parameter), None, "the reader with no bound");
                    let bounded = read_within(&parameter, 8);
                    assert!(matches!(bounded, Ok(None)), "the bounded reader");
                }
                Closed => {
                    fs::write(&parameter, "Y").expect("the parameter is written");
                    fs::set_permissions(&parameter, fs::Permissions::from_mode(0o000))
                        .expect("the mode is set");
                    if fs::File::open(&parameter).is_ok() {
                        expected = ("noiommu", Some("Y"));
                    }
                }
            }
            let (held, kernel) = (parameter.clone(), kernel.clone());
            let facts = released(
                "the facts' read of the parameter",
                move || host_facts(&proc, &sys, &kernel, &Value::Null),
                move || partner(&held),
            )
            .expect("the facts are read");
            let string = |text: &str| Value::String(Text::from(text));
            let wanted = (string(expected.0), expected.1.map_or(Value::Null, string));
            let fact = |name: &str| facts.get(name).unwrap_or_else(|| panic!("the fact {name}"));
            let found = (fact("vfio"), fact("vfio_noiommu"));
            if found != (&wanted.0, &wanted.1) {
                failed.push(format!(
                    "{planted:?}, grouped {grouped}: {found:?}, not {wanted:?}"
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The reader's one lookup of a path decides between an absent path and one it did not read,
/// and no later state of the path does. Each row hands the reader a lookup's answer that the
/// path itself would not give. For a regular file that holds `Y`, a lookup that ends in `ELOOP`
/// makes the path unread, and the file is not opened: a reader that looks again, finds the file
/// and answers absent, or reads it, fails this row. For a link to itself, a lookup that finds a
/// status makes the path unread and not absent: a reader that takes the opener's own lookup for
/// the absence fails this row. For the same file, a lookup that finds no entry makes the path
/// absent, and a lookup that finds a status reads its `Y`. Each read makes the one lookup. The
/// rows show what the reader does with one lookup's answer, and nothing of the path at a later
/// time.
#[test]
fn the_reader_s_one_lookup_decides_between_an_absent_path_and_an_unread_one() {
    let tree = Scratch::new("host-lookup");
    let held = tree.0.join("held");
    fs::write(&held, "Y").expect("the file is written");
    let looped = tree.0.join("looped");
    symlink(&looped, &looped).expect("the link is made");
    let looks = Cell::new(0);
    let read = |path: &Path, errno: Option<i32>| {
        let lookup = |_: &Path| {
            looks.set(looks.get() + 1);
            errno.map_or(Ok(()), |errno| Err(io::Error::from_raw_os_error(errno)))
        };
        match text_looked(path, 8, lookup, None) {
            Ok(text) => Ok(text.map(|text| text.to_string())),
            Err(Unread::Failed) => Err("unread"),
            Err(Unread::TooLong) => Err("too long"),
            Err(Unread::Other) => Err("another file"),
        }
    };
    let rows = [
        (
            "ELOOP for a regular file",
            &held,
            Some(libc::ELOOP),
            Err("unread"),
        ),
        (
            "a status for a link to itself",
            &looped,
            None,
            Err("unread"),
        ),
        (
            "ENOENT for a regular file",
            &held,
            Some(libc::ENOENT),
            Ok(None),
        ),
        (
            "a status for a regular file",
            &held,
            None,
            Ok(Some("Y".to_owned())),
        ),
    ];
    for (at, (what, path, errno, expected)) in rows.into_iter().enumerate() {
        assert_eq!(read(path, errno), expected, "{what}");
        assert_eq!(looks.get(), at + 1, "{what}: one lookup a read");
    }
}

/// Each padded root holds enough `/.` components to exceed `PATH_MAX`, so the kernel refuses every
/// path spelled under it; the facts equal those of the plain roots and the recorded ones. A root with
/// a name longer than `NAME_MAX` is refused, and the error's sentence shows the root's pure form.
#[test]
fn host_facts_reads_each_root_in_its_pure_form() {
    let whole = &recorded("host_facts")[0];
    assert_eq!(text(field(whole, "label")), "whole");
    let tree = Tree::new(items(field(whole, "tree")));
    let (kernel, row) = (
        kernel(field(whole, "kernel")),
        placed(field(whole, "row"), &tree),
    );
    let (proc, sys) = (tree.root().join("proc"), tree.root().join("sys"));
    let padded = |name: &str| spelled(tree.root(), &format!("{}/{name}/./", "/.".repeat(2100)));
    let limit = usize::try_from(libc::PATH_MAX).expect("a positive limit");
    assert!(padded("sys").as_os_str().len() > limit);
    let plain = host_facts(&proc, &sys, &kernel, &row).expect("the plain roots are read");
    let found = host_facts(&padded("proc"), &padded("sys"), &kernel, &row)
        .expect("the padded roots are read");
    assert_eq!(found, plain);
    judged(whole, Ok(Value::Object(found)), &tree, "").expect("the recorded facts");

    let long = "n".repeat(300);
    let refused = host_facts(
        &proc,
        &spelled(tree.root(), &format!("/./{long}//")),
        &kernel,
        &Value::Null,
    )
    .expect_err("a name past NAME_MAX has no status");
    assert_eq!(
        refused.to_string(),
        format!(
            "iommu_groups: the status of {}/{long}/kernel/iommu_groups cannot be read: File name too \
             long (os error 36)",
            tree.root().display()
        )
    );
}

/// A link entry can point outside the tree, here at a witness directory of mode 0710 in another
/// scratch directory. `Tree::build` refuses every entry spelled at or through the link. The witness
/// retains mode `0710` and stays empty. `Tree::build` rejects a `mode` entry for a tree-created
/// directory when its path ends in `/` or `/.`. The control verifies that `Tree::build` accepts a
/// `dir` entry at `kept/inner` and a `mode` entry at `kept`.
#[test]
fn a_tree_changes_nothing_behind_a_link_entry() {
    let outside = Scratch::new("host-facts-witness");
    let witness = outside.0.join("witness");
    DirBuilder::new()
        .mode(0o700)
        .create(&witness)
        .expect("the witness is made");
    fs::set_permissions(&witness, fs::Permissions::from_mode(0o710)).expect("the mode is set");
    let mode = |path: &str| {
        Value::Array(vec![
            Value::String(Text::from(path)),
            Value::String(Text::from("mode")),
            Value::Integer(json::Integer::from(0o500_usize)),
        ])
    };
    let door = texts(&["door", "link", witness.to_str().expect("a UTF-8 path")]);
    let refused = [
        mode("door"),
        mode("door/"),
        mode("door/."),
        mode("door/inner"),
        texts(&["door/inner", "dir"]),
        texts(&["door/inner", "file", ""]),
        texts(&["door/inner", "link", "elsewhere"]),
    ];
    for entry in refused {
        let built = Tree::build(&[door.clone(), entry.clone()]);
        assert!(built.is_err(), "{entry:?} is refused");
        let status = fs::metadata(&witness).expect("the witness stands");
        assert_eq!(status.permissions().mode() & 0o7777, 0o710, "{entry:?}");
        let entries = fs::read_dir(&witness).expect("the witness lists").count();
        assert_eq!(entries, 0, "{entry:?}");
    }
    for tail in ["kept/", "kept/."] {
        let built = Tree::build(&[texts(&["kept", "dir"]), mode(tail)]);
        assert!(built.is_err(), "{tail} is refused");
    }
    let control = Tree::build(&[texts(&["kept/inner", "dir"]), mode("kept")])
        .expect("a directory the tree made takes an entry and a mode");
    let kept = fs::metadata(control.root().join("kept")).expect("the directory stands");
    assert_eq!(kept.permissions().mode() & 0o7777, 0o500);
    assert!(control.root().join("kept/inner").is_dir());
}

#[test]
fn the_receipt_preserves_a_wide_finite_memlock_limit_beside_infinity() {
    let tree = Scratch::new("host-wide-memlock");
    let kernel = Kernel::new(
        ["Linux", "stand-in", "6.12.0", "#1 SMP", "i686"].map(Text::from),
        Text::from("i686"),
        4096,
        [8 * 1024 * 1024 * 1024 + 4096, u64::MAX],
    );
    let facts = host_facts(
        &tree.0.join("proc"),
        &tree.0.join("sys"),
        &kernel,
        &Value::Null,
    )
    .expect("the stand-in facts are read");
    let expected = json::parse("[8589938688,-1]").expect("the receipt's memlock array");
    assert_eq!(facts.get("memlock"), Some(&expected));
}

#[test]
fn the_words_of_uname_alone_are_the_words_the_kernel_read_joins() {
    const ROLE: &str = "KESTRIKE_HARDWARE_KNOWN_MEMLOCK";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "the_words_of_uname_alone_are_the_words_the_kernel_read_joins",
            ROLE,
        );
        return;
    }
    let mut limits = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: The getter and setter use the live `rlimit64` object for this process's limits.
    unsafe {
        assert_eq!(libc::getrlimit64(libc::RLIMIT_MEMLOCK, &raw mut limits), 0);
        limits.rlim_max = limits.rlim_max.min(8192);
        limits.rlim_cur = limits.rlim_max.min(4096);
        assert_eq!(
            libc::setrlimit64(libc::RLIMIT_MEMLOCK, &raw const limits),
            0
        );
    }
    let words = Kernel::words().expect("uname answers");
    let kernel = Kernel::read().expect("the kernel's values read");
    assert_eq!(
        kernel.memlock,
        [limits.rlim_cur, limits.rlim_max].map(u64::cast_signed)
    );
    assert_eq!(Text::join(" ", &words), kernel.uname());
    assert_eq!(&words[4], kernel.machine());
    assert_eq!(&words[5], kernel.processor());
}

/// A soft limit of 2^32 bytes is the smallest past the range of a 32-bit `rlim_t`, whose getter
/// gives `0xffff_ffff` for it and for infinity. [`Kernel::read`] keeps that soft limit beside the
/// hard limit as read, -1 where it is infinite. On a target whose `rlim_t` has 64 bits the two
/// getters agree, and the case shows that the read keeps a limit past 32 bits.
///
/// The case reaches [`Kernel::read`] only if the hard limit is at least 2^32 bytes and
/// `getrlimit64` reports a soft limit of 2^32 bytes. Under
/// a hard limit below 2^32 bytes the soft limit cannot be set, since a process without
/// `CAP_SYS_RESOURCE` cannot raise the hard limit. On a kernel whose `long` has 32 bits the
/// kernel stores a soft limit past that range as infinity, which the case reads back through
/// `getrlimit64` ahead of [`Kernel::read`].
#[test]
fn the_kernel_read_keeps_a_memlock_limit_past_32_bits_beside_the_hard_limit() {
    const ROLE: &str = "KESTRIKE_HARDWARE_WIDE_MEMLOCK";
    const WIDE: u64 = 1 << 32;
    let limits = || {
        let mut limits = libc::rlimit64 {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: The getter writes the live `rlimit64` object, which outlives the call.
        let read = unsafe { libc::getrlimit64(libc::RLIMIT_MEMLOCK, &raw mut limits) };
        assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
        limits
    };
    let inherited = limits();
    if inherited.rlim_max < WIDE {
        eprintln!(
            "skipped: the hard memlock limit of {} bytes is below the {WIDE} bytes the case sets",
            inherited.rlim_max
        );
        return;
    }
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "the_kernel_read_keeps_a_memlock_limit_past_32_bits_beside_the_hard_limit",
            ROLE,
        );
        return;
    }
    let wanted = libc::rlimit64 {
        rlim_cur: WIDE,
        rlim_max: inherited.rlim_max,
    };
    // SAFETY: The setter reads the live `rlimit64` object, which outlives the call.
    let set = unsafe { libc::setrlimit64(libc::RLIMIT_MEMLOCK, &raw const wanted) };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
    let stored = limits();
    assert_eq!(stored.rlim_max, inherited.rlim_max);
    if stored.rlim_cur == libc::RLIM64_INFINITY && inherited.rlim_max == libc::RLIM64_INFINITY {
        eprintln!("skipped: the kernel stores a soft memlock limit of {WIDE} bytes as infinity");
        return;
    }
    assert_eq!(stored.rlim_cur, WIDE);
    let kernel = Kernel::read().expect("the kernel's values read");
    assert_eq!(
        kernel.memlock,
        [WIDE, inherited.rlim_max].map(u64::cast_signed)
    );
}

/// On a target whose `rlim_t` has 64 bits the C library's `getrlimit` and `getrlimit64` are one
/// function, so no run there tells which of them `memlock` calls. The names `memlock` takes from
/// `libc` are therefore held to the 64-bit getter, its record and the memlock resource: a getter
/// of the native width, or a record of it, fails the case on every target.
#[test]
fn memlock_reads_through_the_64_bit_getter_into_the_64_bit_record() {
    use syn::visit::Visit;

    struct Names(std::collections::BTreeSet<String>);
    impl Visit<'_> for Names {
        fn visit_path(&mut self, path: &syn::Path) {
            let parts: Vec<String> = path
                .segments
                .iter()
                .map(|part| part.ident.to_string())
                .collect();
            if parts.first().is_some_and(|first| first == "libc") {
                self.0.insert(parts.join("::"));
            }
            syn::visit::visit_path(self, path);
        }
    }
    let module = syn::parse_file(include_str!("facts.rs")).expect("the module parses");
    let mut found = module.items.iter().filter_map(|item| match item {
        syn::Item::Fn(function) if function.sig.ident == "memlock" => Some(function),
        _ => None,
    });
    let memlock = found.next().expect("the module holds memlock");
    assert!(found.next().is_none(), "the module holds one memlock");
    let mut names = Names(std::collections::BTreeSet::new());
    names.visit_item_fn(memlock);
    assert_eq!(
        names.0.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "libc::RLIMIT_MEMLOCK",
            "libc::getrlimit64",
            "libc::rlimit64"
        ]
    );
}

/// `read_made` gives a path's text only where the file it opens there is the one its caller holds
/// open. It reads the file by its own name and by a second name of the same file, a hard link.
/// Once the name is taken away and another regular file stands there, it refuses the path, for a
/// file of other bytes and for one of the same bytes, and reads no text of it: a reader that
/// compares no file, or that compares what the files hold, reads the planted one. A name with no
/// entry and a directory there give none, as the plain reader does for them. The read is within
/// its caller's budget: the file of 16 bytes reads at a budget of 16 and is refused as too long
/// at 15, where a reader with no bound returns it; the bytes' reader holds the same budget, and
/// returns the file's bytes as they stand.
#[test]
fn read_made_reads_a_path_only_where_it_holds_the_file_its_caller_holds_open() {
    let tree = Scratch::new("host-made");
    let (made, linked) = (tree.0.join("made"), tree.0.join("linked"));
    fs::write(&made, "the case's line\n").expect("the file is written");
    fs::hard_link(&made, &linked).expect("the second name is made");
    let held = fs::File::open(&made).expect("the file opens");
    let within = |path: &Path, most: usize| match read_made(path, &held, most) {
        Ok(text) => Ok(text.map(|text| text.to_string())),
        Err(Refused::Replaced) => Err("another file"),
        Err(Refused::TooLong) => Err("too long"),
    };
    let text = |path: &Path| within(path, 16);
    let line = Ok(Some("the case's line".to_owned()));
    assert_eq!(text(&made), line);
    assert_eq!(text(&linked), line);
    assert_eq!(within(&made, 15), Err("too long"));
    let bytes = |most: usize| bytes_within(&made, most).map_err(|_| "too long");
    assert_eq!(bytes(16), Ok(Some(b"the case's line\n".to_vec())));
    assert_eq!(bytes(15), Err("too long"));
    for planted in ["planted\n", "the case's line\n"] {
        fs::remove_file(&made).expect("the name is taken away");
        fs::write(&made, planted).expect("another file is written");
        assert_eq!(text(&made), Err("another file"), "{planted:?}");
    }
    assert_eq!(text(&linked), line);
    fs::remove_file(&made).expect("the name is taken away");
    assert_eq!(text(&made), Ok(None));
    fs::create_dir(&made).expect("a directory is made");
    assert_eq!(text(&made), Ok(None));
}

/// An entry of the IOMMU groups directory is a group only where it is a directory under a
/// canonical decimal name. Beside the directories `0`, `7` and `12`, the directories `07`, `x`
/// and `7a`, the regular files `3` and `4` and a link `5` to the directory `7` are none, so the
/// count is 3 and `vfio` reads `iommu`. A count of every entry gives 9; of the names of digits
/// among the directories 4; of the decimal names whatever stands under them 6; of the decimal
/// directories behind their links 4; and of the names that start with no `0` it gives 2. With
/// the three groups taken away the count is 0 and `vfio` reads `unavailable`, where a count of
/// entries still reads `iommu`. Last, with the directory `07` taken away and a directory `30`
/// made, the tree holds one group beside the regular files `3` and `4`, and the count is 1. The
/// tree of the retired recorded row `iommu_groups filled` held the directory `3` and the regular
/// file `4`, and its script counted both.
#[test]
fn an_iommu_group_is_a_directory_under_a_canonical_decimal_name() {
    let kernel = Kernel::new(
        ["Linux", "node", "6.12.0", "#1 SMP", "aarch64"].map(Text::from),
        Text::from("aarch64"),
        4096,
        [65536, 65536],
    );
    let tree = Scratch::new("host-groups");
    let (proc, sys) = (tree.0.join("proc"), tree.0.join("sys"));
    let groups = sys.join("kernel/iommu_groups");
    for name in ["0", "7", "12", "07", "x", "7a"] {
        fs::create_dir_all(groups.join(name)).expect("the directory is made");
    }
    for name in ["3", "4"] {
        fs::write(groups.join(name), "").expect("the file is written");
    }
    symlink(groups.join("7"), groups.join("5")).expect("the link is made");
    let read = || {
        let facts = host_facts(&proc, &sys, &kernel, &Value::Null).expect("the facts are read");
        let fact = |name: &str| facts.get(name).map(json::text);
        (fact("iommu_groups"), fact("vfio"))
    };
    let counted = |count: &str, vfio: &str| (Some(count.to_owned()), Some(format!("\"{vfio}\"")));
    assert_eq!(read(), counted("3", "iommu"));
    for name in ["0", "7", "12"] {
        fs::remove_dir(groups.join(name)).expect("the group is taken away");
    }
    assert_eq!(read(), counted("0", "unavailable"));
    fs::remove_dir(groups.join("07")).expect("the directory is taken away");
    fs::create_dir(groups.join("30")).expect("the directory is made");
    assert_eq!(read(), counted("1", "iommu"));
}
