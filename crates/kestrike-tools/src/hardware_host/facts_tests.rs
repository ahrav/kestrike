//! Each case builds its `/proc` and `/sys` trees in a scratch directory and its [`Kernel`] from fixed
//! values. The recorded rows hold the values the Python lane gave for the same trees and values.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{FactsError, Kernel, device_identities, host_facts, read, word};
use crate::cpuinfo::cpu_model;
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
        let scratch = Scratch::new("host-facts");
        let mut later = Vec::new();
        for entry in entries {
            let entry = items(entry);
            let below = PathBuf::from(text(&entry[0]).to_os().expect("a path of bytes"));
            assert!(
                below
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
                "{below:?} names a path below the root"
            );
            let path = scratch.0.join(below);
            let kind = text(&entry[1]);
            if kind == "mode" {
                later.push((path, number(&entry[2])));
                continue;
            }
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path.parent().expect("a path below the root"))
                .expect("the parent is made");
            if kind == "file" {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .and_then(|mut file| file.write_all(&bytes(&text(&entry[2]))))
                    .expect("the file is written");
            } else if kind == "dir" {
                DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&path)
                    .expect("the directory is made");
            } else if kind == "link" {
                symlink(text(&entry[2]).to_str().expect("a UTF-8 target"), &path)
                    .expect("the link is made");
            } else {
                panic!("an entry of kind {kind:?}");
            }
        }
        let mut modes = Vec::new();
        let mut bypassed = false;
        for (path, mode) in later {
            let mode = u32::try_from(mode).expect("a mode");
            let status = fs::symlink_metadata(&path).expect("the mode's target stands");
            assert!(status.is_dir(), "{path:?} is a directory the tree made");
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
        Self {
            scratch,
            modes,
            bypassed,
        }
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

/// `kernel` converts each recorded `memlock` limit of `-1` to `RLIM_INFINITY`.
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
    assert_eq!(rows.len(), 130);
    assert_eq!(moded, 6);
    assert!(
        bypassed == 0 || bypassed == moded,
        "{bypassed} of {moded} refusals bypassed"
    );
}

#[test]
fn each_recorded_cpuinfo_file_gives_the_recorded_model() {
    let rows = recorded("cpu_model_read");
    let failed = failures(rows, |row| {
        let tree = Tree::new(items(field(row, "tree")));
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
            (None, Err(_)) if text(field(row, "fault")) == "UnicodeDecodeError" => Ok(()),
            (value, found) => Err(format!("{found:?}, recorded {value:?}")),
        }
    });
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(rows.len(), 24);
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
