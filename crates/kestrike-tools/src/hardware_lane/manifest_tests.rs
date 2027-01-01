//! The manifest check over a base manifest and its changed copies, and the reader over the committed
//! manifest, over a document's own rules, and over bytes that are no UTF-8 JSON document. The last
//! cases hold the check of a kill role's case to its table, and the table's row to the source of the
//! case it names.
//!
//! Each copy of `copies.json` lists its edits of the base, the sentence of its refusal (`lane`), the
//! sentence the module gives where it differs (`tool`), and the names of its platform rows where it passes.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::{read_manifest_closing, shaped_field};
use crate::fixtures::close;
use crate::hardware_lane::shape::Fault;
use crate::hardware_lane::{
    CHANNEL, ENVELOPE_FIELDS, Error, check_manifest, identity_lines, manifest_path, read_manifest,
};
use crate::heap;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

const COPIES: &str = include_str!("copies.json");

const COPY_COUNT: usize = 289;

/// The committed manifest's platform rows as the lane at the base returns them, written as
/// `json.dumps(rows, separators=(",", ":"))`.
const COMMITTED_ROWS: &str = include_str!("committed-rows.json");

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a string, not {other:?}"),
    }
}

fn place<'a, 'b>(document: &'a mut Value, path: &'b [Value]) -> (&'a mut Value, &'b Value) {
    let (last, parents) = path.split_last().expect("an edit names a key");
    let mut target = document;
    for key in parents {
        target = step(target, key);
    }
    (target, last)
}

fn step<'a>(target: &'a mut Value, key: &Value) -> &'a mut Value {
    match (target, key) {
        (Value::Object(object), Value::String(key)) => object
            .get_mut(key.to_str().expect("a fixture key is a scalar text"))
            .expect("the fixture's path stands in the base"),
        (Value::Array(items), Value::Integer(at)) => {
            &mut items[at.to_string().parse::<usize>().expect("an index")]
        }
        (target, key) => panic!("no step {key:?} into {target:?}"),
    }
}

/// `apply` preserves Python dict insertion order: new keys go last.
fn apply(document: &mut Value, edit: &[Value]) {
    let op = text(&edit[0]).to_str().expect("an operation name");
    let Value::Array(path) = &edit[1] else {
        panic!("an edit's path is an array")
    };
    let (target, last) = place(document, path);
    let value = match op {
        "set" => Some(edit[2].clone()),
        "set-float" => Some(Value::Float(
            match text(&edit[2]).to_str().expect("a float's name") {
                "nan" => f64::NAN,
                "inf" => f64::INFINITY,
                "-inf" => f64::NEG_INFINITY,
                other => panic!("set-float names a non-finite float, not {other}"),
            },
        )),
        "delete" => None,
        other => panic!("no operation {other}"),
    };
    match (target, last, value) {
        (Value::Object(object), Value::String(key), Some(value)) => {
            object.insert(key.clone(), value)
        }
        (Value::Object(object), Value::String(key), None) => {
            object
                .remove(key.to_str().unwrap())
                .expect("a deleted key stands");
        }
        (target, key, _) => panic!("no edit at {key:?} of {target:?}"),
    }
}

fn names(platforms: &Object) -> Vec<Text> {
    platforms.iter().map(|(name, _)| name.clone()).collect()
}

/// `UNASSIGNED` identifies the copy with U+0378 in a platform name.
const UNASSIGNED: &str =
    "a platform name holding an unassigned code point is refused with its repr";

/// These prefixes identify interpreter errors after `malformed hardware manifest: ` in a `lane` sentence.
const INTERPRETER_ERRORS: [&str; 4] = [
    "TypeError: ",
    "AttributeError: ",
    "KeyError: ",
    "OverflowError: ",
];

const TOOL_COUNT: usize = 42;

/// The endings of the module's statements of a shape, one for each kind of [`Fault`].
fn fault_endings() -> Vec<String> {
    let mut endings: Vec<String> = [
        Fault::Keyed(""),
        Fault::Iterated(""),
        Fault::Hashed(""),
        Fault::Counted(""),
        Fault::Text(""),
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    let absent = Fault::Absent(String::new()).to_string();
    let after = absent
        .find("  ")
        .expect("the absent role's statement holds the name");
    endings.push(absent[after + 1..].to_owned());
    endings.push(Fault::Overflow.to_string());
    endings
}

/// Whether a copy's `tool` sentence differs from its `lane` sentence as a stated difference: beside a lane
/// sentence that names an interpreter error, a statement of a shape; on the unassigned code point's copy,
/// the lane sentence with its `\u0378` escape written as the code point.
fn differs_as_stated(name: &Text, lane: Option<&Value>, tool: &Value) -> bool {
    let (Some(Value::String(lane)), Value::String(tool)) = (lane, tool) else {
        return false;
    };
    let (Some(lane), Some(tool)) = (lane.to_str(), tool.to_str()) else {
        return false;
    };
    let prefix = "malformed hardware manifest: ";
    let raised = lane.strip_prefix(prefix).is_some_and(|rest| {
        INTERPRETER_ERRORS
            .iter()
            .any(|class| rest.starts_with(class))
    });
    let shaped = tool.strip_prefix(prefix).is_some_and(|rest| {
        rest.contains(": ")
            && fault_endings()
                .iter()
                .any(|ending| rest.ends_with(ending.as_str()))
    });
    if *name == UNASSIGNED {
        return lane != tool && lane.replace("\\u0378", "\u{378}") == tool;
    }
    raised && shaped
}

/// Each copy passes with the platform rows of its document under the names it records, or is refused with
/// its sentence: the copy's `tool` sentence where it holds one, and its `lane` sentence otherwise. The 35
/// copies named `check N:` each fail the check of that number first; the copies named `order` fail two
/// checks and are refused with the first.
#[test]
fn each_copy_passes_or_is_refused_with_its_recorded_sentence() {
    let fixture = json::parse(COPIES).expect("the fixture is JSON");
    let Value::Object(fixture) = fixture else {
        panic!("the fixture is an object")
    };
    let base = fixture.get("base").expect("a base");
    let Some(Value::Array(copies)) = fixture.get("copies") else {
        panic!("the fixture lists its copies")
    };
    let mut checks = Vec::new();
    let mut tools = 0;
    for copy in copies {
        let Value::Object(copy) = copy else {
            panic!("a copy is an object")
        };
        let name = text(copy.get("name").expect("a name"));
        let Some(Value::Array(edits)) = copy.get("edits") else {
            panic!("{name}: edits")
        };
        let mut document = base.clone();
        for edit in edits {
            let Value::Array(edit) = edit else {
                panic!("{name}: an edit is an array")
            };
            apply(&mut document, edit);
        }
        let expected = match copy.get("tool") {
            Some(tool) => {
                assert!(
                    differs_as_stated(name, copy.get("lane"), tool),
                    "{name}: a tool sentence stands beside a lane sentence of the check's own"
                );
                tools += 1;
                tool
            }
            None => copy.get("lane").expect("an outcome"),
        };
        match (check_manifest(&document), expected) {
            (Ok(platforms), Value::Null) => {
                let Value::Object(top) = &document else {
                    unreachable!()
                };
                let Some(Value::Object(rows)) = top.get("platforms") else {
                    panic!("{name}: the platforms")
                };
                assert!(std::ptr::eq(platforms, rows), "{name}");
                let Some(Value::Array(recorded)) = copy.get("platforms") else {
                    panic!("{name}: a passing copy records its platform names")
                };
                let recorded: Vec<Text> = recorded.iter().map(|name| text(name).clone()).collect();
                assert_eq!(names(platforms), recorded, "{name}");
            }
            (Err(Error::Refused(sentence)), Value::String(expected)) => {
                assert_eq!(&sentence, expected, "{name}");
            }
            (outcome, expected) => panic!("{name}: {outcome:?}, recorded {expected:?}"),
        }
        if let Some(number) = name
            .to_str()
            .and_then(|name| name.strip_prefix("check "))
            .and_then(|rest| rest.split(':').next())
        {
            checks.push(number.parse::<usize>().expect("a check number"));
        }
    }
    assert_eq!(checks, (1..=35).collect::<Vec<_>>(), "one copy per check");
    assert_eq!(copies.len(), COPY_COUNT, "the fixture holds every copy");
    assert_eq!(tools, TOOL_COUNT, "the copies holding a tool sentence");
}

#[test]
fn a_tool_sentence_stands_only_where_the_lane_raised_an_interpreter_error() {
    let name = Text::from("a copy");
    let string = |text: &str| Value::String(Text::from(text));
    let tool =
        string("malformed hardware manifest: case a: an integer stands where items are read");
    let raised = string("malformed hardware manifest: TypeError: 'int' object is not iterable");
    let ordinary = string("malformed hardware manifest: case a inputs");
    assert!(differs_as_stated(&name, Some(&raised), &tool));
    assert!(!differs_as_stated(&name, Some(&ordinary), &tool));
    assert!(!differs_as_stated(&name, Some(&Value::Null), &tool));
    assert!(!differs_as_stated(&name, None, &tool));
    assert!(!differs_as_stated(&name, Some(&raised), &raised));
    assert!(!differs_as_stated(&name, Some(&raised), &ordinary));
    let unassigned = Text::from(UNASSIGNED);
    let escaped =
        string("malformed hardware manifest: platform name 'h\\u0378st' is not an episode name");
    let written =
        string("malformed hardware manifest: platform name 'h\u{378}st' is not an episode name");
    assert!(differs_as_stated(&unassigned, Some(&escaped), &written));
    assert!(!differs_as_stated(&unassigned, Some(&ordinary), &tool));
    assert!(!differs_as_stated(&unassigned, Some(&escaped), &escaped));
}

/// The committed manifest passes with its three platform rows, all of them unsupported, which equal the
/// rows the lane returns. A change of the manifest records the lane's rows again.
#[test]
fn the_committed_manifest_gives_its_platform_rows_in_document_order() {
    let path = manifest_path(&top());
    let platforms = read_manifest(&path).expect("the committed manifest passes");
    let names: Vec<Text> = [
        "x86_64-nitro-ebs",
        "aarch64-r8gb-4xlarge-ebs",
        "aarch64-r8gb-8xlarge-ebs",
    ]
    .into_iter()
    .map(Text::from)
    .collect();
    assert_eq!(self::names(&platforms), names);
    assert_eq!(
        json::text(&Value::Object(platforms)),
        COMMITTED_ROWS.trim_end()
    );
}

/// Whether `value`, which is not null, holds the form of the envelope field `field` on a row whose
/// machine has the identity lines `lines`. A host-read field's form is the type in which the lane
/// writes the host fact that the judge compares with it by equality: a text, and an integer for
/// `page_size`. A declared field's form is the one the platform owner declares it in: a text, an
/// object for `volume`, `eni` and `limits`, and an array of texts for `disposable_resources`.
/// `cpu_features`, `cpu_family` and `devices` take the reader's own shape.
///
/// # Panics
///
/// Where `field` is no field of [`ENVELOPE_FIELDS`].
fn formed(field: &str, value: &Value, lines: &[&str]) -> bool {
    match field {
        "instance_type"
        | "kernel"
        | "firmware"
        | "vfio"
        | "numa_nodes"
        | "hugepage_size"
        | "address_mode"
        | "coherence"
        | "reset_blast_radius"
        | "fis_blast_radius"
        | "restoration_authority"
        | "containment_authority" => matches!(value, Value::String(_)),
        "page_size" => matches!(value, Value::Integer(_)),
        "volume" | "eni" | "limits" => matches!(value, Value::Object(_)),
        "disposable_resources" => matches!(value, Value::Array(resources)
            if resources.iter().all(|resource| matches!(resource, Value::String(_)))),
        "cpu_features" | "cpu_family" | "devices" => shaped_field(field, Some(value), lines),
        other => panic!("the envelope field {other} has no stated form"),
    }
}

/// Each platform row of the committed manifest holds each envelope field as `null` or in its form.
/// The reader holds three fields to a shape and passes any type in the other seventeen, on a
/// supported row as well. A host-read field of another type than the host fact's never equals
/// the fact, which shows at a run alone, and nothing compares a declared field, so a `page_size`
/// of `"4096"`, a `numa_nodes` of `0`, a `volume` that is a text and a `disposable_resources`
/// that holds a number each pass the reader and fail here. The case reads the committed manifest:
/// a manifest that `--manifest` names is held by the reader alone.
#[test]
fn each_envelope_field_of_a_committed_row_is_null_or_holds_its_form() {
    let platforms = read_manifest(&manifest_path(&top())).expect("the committed manifest passes");
    let mut unformed = Vec::new();
    for (name, row) in platforms.iter() {
        let Value::Object(row) = row else {
            panic!("the row {name} is an object")
        };
        let Some(Value::String(machine)) = row.get("machine") else {
            panic!("the row {name} names its machine")
        };
        let Some(Value::Object(envelope)) = row.get("envelope") else {
            continue;
        };
        for field in ENVELOPE_FIELDS {
            match envelope.get(field) {
                None | Some(Value::Null) => {}
                Some(value) if formed(field, value, identity_lines(machine)) => {}
                Some(value) => {
                    unformed.push(format!("{name}: {field} holds {}", json::text(value)))
                }
            }
        }
    }
    assert!(
        unformed.is_empty(),
        "an envelope field of the committed manifest is neither null nor in its form: {unformed:#?}"
    );
}

fn written(scratch: &Scratch, name: &str, bytes: &[u8]) -> PathBuf {
    let path = scratch.0.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

const MINIMAL: &[u8] = br#"{"version": 1, "platforms": {}, "profiles": {}}"#;

/// One leading UTF-8 byte order mark is dropped before the document is read, so the committed manifest
/// behind one mark gives the lane's rows.
#[test]
fn one_byte_order_mark_is_dropped() {
    let scratch = Scratch::new("hardware-lane");
    let committed = fs::read(manifest_path(&top())).unwrap();
    let marked = written(
        &scratch,
        "bom.json",
        &[b"\xef\xbb\xbf", committed.as_slice()].concat(),
    );
    let platforms = read_manifest(&marked).unwrap();
    assert_eq!(
        json::text(&Value::Object(platforms)),
        COMMITTED_ROWS.trim_end()
    );
    assert_eq!(
        read_manifest(&written(&scratch, "minimal.json", MINIMAL)).unwrap(),
        Object::new()
    );
}

/// Bytes that are no UTF-8, the UTF-8 bytes of a surrogate, UTF-16 and text that is no JSON document are
/// each refused after `malformed hardware manifest: ` with the reader's statement.
#[test]
fn bytes_that_are_no_utf8_json_document_are_refused() {
    let scratch = Scratch::new("hardware-lane");
    let utf16: Vec<u8> = std::iter::once(0xfeff_u16)
        .chain(std::str::from_utf8(MINIMAL).unwrap().encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let surrogate: &[u8] =
        b"{\"version\": 1, \"platforms\": {}, \"profiles\": {}, \"packages\": {\"\xed\xa0\x80\": 1}}";
    let rows: [(&str, &[u8], &str); 5] = [
        (
            "not-utf8",
            &[b"\xff", MINIMAL].concat(),
            "the bytes are not UTF-8 from byte 0",
        ),
        (
            "surrogate",
            surrogate,
            "the bytes are not UTF-8 from byte 62",
        ),
        ("utf16", &utf16, "the bytes are not UTF-8 from byte 0"),
        (
            "not-json",
            b"{",
            "the bytes are no JSON document: expected a key at byte 1",
        ),
        (
            "empty",
            b"",
            "the bytes are no JSON document: expected a value at byte 0",
        ),
    ];
    for (name, bytes, statement) in rows {
        let Err(Error::Refused(sentence)) = read_manifest(&written(&scratch, name, bytes)) else {
            panic!("{name} is refused")
        };
        assert_eq!(
            sentence,
            format!("malformed hardware manifest: {statement}").as_str(),
            "{name}"
        );
    }
}

/// A document is read whole before its check: a manifest of version 2 is refused, a document that is an
/// array is refused by the first check, a platform row naming an unknown machine is refused, and a
/// platform row named twice stands once, at its first place, with its last value.
#[test]
fn the_reader_checks_the_document_it_decodes() {
    let scratch = Scratch::new("hardware-lane");
    let version = written(
        &scratch,
        "version.json",
        br#"{"version": 2, "platforms": {}, "profiles": {}}"#,
    );
    let array = written(&scratch, "array.json", b"[]");
    let machine = written(
        &scratch,
        "machine.json",
        br#"{"version": 1, "platforms": {"h": {"machine": "riscv64", "supported": false, "owner": "o"}}, "profiles": {}}"#,
    );
    for (path, sentence) in [
        (version, "version 2"),
        (array, "top-level keys"),
        (
            machine,
            "platform h names machine 'riscv64', which has no CPU identity lines",
        ),
    ] {
        let Err(Error::Refused(refused)) = read_manifest(&path) else {
            panic!("{} is refused", path.display())
        };
        assert_eq!(
            refused,
            format!("malformed hardware manifest: {sentence}").as_str()
        );
    }
    let repeated = written(
        &scratch,
        "repeated.json",
        br#"{"version": 1, "platforms": {"a": {"machine": "x86_64", "supported": false, "owner": "first"}, "b": {"machine": "aarch64", "supported": false, "owner": "b"}, "a": {"machine": "x86_64", "supported": false, "owner": "last"}}, "profiles": {}}"#,
    );
    let platforms = read_manifest(&repeated).expect("a repeated row name passes");
    assert_eq!(names(&platforms), [Text::from("a"), Text::from("b")]);
    let Some(Value::Object(first)) = platforms.get("a") else {
        panic!("the row a")
    };
    assert_eq!(first.get("owner"), Some(&Value::String(Text::from("last"))));
}

/// A path that names no file and a path that names a directory give the read's system error, numbers 2 and
/// 21.
#[test]
fn an_absent_path_and_a_directory_give_the_system_error() {
    let scratch = Scratch::new("hardware-lane");
    for (path, code) in [(scratch.0.join("absent.json"), 2), (scratch.0.clone(), 21)] {
        let Err(Error::System(error)) = read_manifest(&path) else {
            panic!("{} gives a system error", path.display())
        };
        assert_eq!(error.raw_os_error(), Some(code), "{}", path.display());
    }
}

/// The directory opens, but reading it fails.
#[test]
fn a_failed_close_gives_its_system_error_in_place_of_the_read_s_outcome() {
    let closing = |fails: bool| {
        let injected = fails.then(|| io::Error::from_raw_os_error(libc::EIO));
        move |file: fs::File| close(file).and(injected.map_or(Ok(()), Err))
    };
    let scratch = Scratch::new("hardware-lane");
    let file = written(&scratch, "minimal.json", MINIMAL);
    let read = read_manifest_closing(&file, closing(false));
    assert_eq!(read.unwrap(), Object::new());
    for (path, fails, code) in [
        (&file, true, libc::EIO),
        (&scratch.0, false, libc::EISDIR),
        (&scratch.0, true, libc::EIO),
    ] {
        let row = format!("{}, a failing close: {fails}", path.display());
        let Err(Error::System(error)) = read_manifest_closing(path, closing(fails)) else {
            panic!("a system error: {row}")
        };
        assert_eq!(error.raw_os_error(), Some(code), "{row}");
    }
}

const NESTED: &[u8] = br#"{"version": 1, "platforms": {"h": {"machine": "x86_64", "supported": false, "owner": "o"}}, "profiles": {"p": {"platforms": {"h": "runs"}, "retries": 0, "roles": {"r": {"cases": [{"id": "a", "expected": 1, "inputs": [], "deadline": 60, "grace": true, "witnesses": [], "restoration": "none", "closes_on_sigterm": false}]}}}}}"#;

/// The reader's refusals at the limits it reads: a check inside a profile, a version nested 999 lists deep
/// read and refused by the check, 1,001 levels refused by the reader, an integer of 4,300 digits read and
/// one of 4,301 refused, offsets counted from the file's first byte after a byte order mark, UTF-16 and
/// UTF-32 with no mark read as UTF-8 text that is no JSON document, and a version whose long run of
/// fraction zeros leaves its long exponent infinite. A version whose zeros cancel the exponent reads as 1.
#[test]
fn the_reader_refuses_at_its_limits_with_the_statements_it_composes() {
    let scratch = Scratch::new("hardware-lane");
    let deep = format!(
        r#"{{"version": {}{}, "platforms": {{}}, "profiles": {{}}}}"#,
        "[".repeat(999),
        "]".repeat(999)
    );
    let deeper = format!("{}{}", "[".repeat(1001), "]".repeat(1001));
    let digits = |count: usize| {
        format!(
            r#"{{"version": 1, "platforms": {{}}, "profiles": {{}}, "packages": {{"x": {}}}}}"#,
            "9".repeat(count)
        )
    };
    let minimal = std::str::from_utf8(MINIMAL).unwrap();
    let utf16: Vec<u8> = minimal.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let utf16_big: Vec<u8> = minimal.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let utf32_big: Vec<u8> = minimal
        .chars()
        .flat_map(|code| u32::from(code).to_be_bytes())
        .collect();
    let version = format!("version {}{}", "[".repeat(999), "]".repeat(999));
    let exponent = |zeros: usize| {
        format!(
            r#"{{"version": 0.{}1e655360, "platforms": {{}}, "profiles": {{}}}}"#,
            "0".repeat(zeros)
        )
    };
    let rows: [(&str, Vec<u8>, &str); 11] = [
        (
            "nested",
            NESTED.to_vec(),
            "case a needs a finite positive deadline and grace",
        ),
        ("deep", deep.into_bytes(), &version),
        (
            "deeper",
            deeper.into_bytes(),
            "the bytes are no JSON document: nesting deeper than the reader takes at byte 1000",
        ),
        (
            "digits",
            digits(4301).into_bytes(),
            "the bytes are no JSON document: an integer of more digits than the reader takes at byte 66",
        ),
        (
            "marked-not-utf8",
            [b"\xef\xbb\xbf\xff".as_slice(), MINIMAL].concat(),
            "the bytes are not UTF-8 from byte 3",
        ),
        (
            "two-marks",
            [b"\xef\xbb\xbf\xef\xbb\xbf".as_slice(), MINIMAL].concat(),
            "the bytes are no JSON document: expected a value at byte 3",
        ),
        (
            "utf16-unmarked",
            utf16,
            "the bytes are no JSON document: expected a key at byte 1",
        ),
        (
            "utf16-big-unmarked",
            utf16_big,
            "the bytes are no JSON document: expected a value at byte 0",
        ),
        (
            "utf32-big-unmarked",
            utf32_big,
            "the bytes are no JSON document: expected a value at byte 0",
        ),
        (
            "long-exponent",
            exponent(65_535).into_bytes(),
            "version inf",
        ),
        (
            "long-version-2",
            exponent(655_358).into_bytes(),
            "version 10.0",
        ),
    ];
    for (name, bytes, statement) in rows {
        let Err(Error::Refused(sentence)) = read_manifest(&written(&scratch, name, &bytes)) else {
            panic!("{name} is refused")
        };
        assert_eq!(
            sentence,
            format!("malformed hardware manifest: {statement}").as_str(),
            "{name}"
        );
    }
    let held = written(&scratch, "held", digits(4300).as_bytes());
    assert_eq!(read_manifest(&held).unwrap(), Object::new());
    let cancelled = written(&scratch, "cancelled", exponent(655_359).as_bytes());
    assert_eq!(read_manifest(&cancelled).unwrap(), Object::new());
}

/// The reader opens the path as a pure POSIX path: a file's name with a trailing `/`, with a trailing `/.`,
/// with a doubled `/` or with a `./` component reads the file, and an empty path reads `.`, a directory,
/// which gives error 21.
#[test]
fn the_reader_opens_the_path_as_a_pure_posix_path() {
    let scratch = Scratch::new("hardware-lane");
    let file = written(&scratch, "minimal.json", MINIMAL);
    let bytes = file.as_os_str().as_bytes();
    let directory = scratch.0.as_os_str().as_bytes();
    let aliases = [
        [bytes, b"/"].concat(),
        [bytes, b"/."].concat(),
        [directory, b"//minimal.json"].concat(),
        [directory, b"/./minimal.json"].concat(),
    ];
    for alias in aliases {
        let path = PathBuf::from(OsString::from_vec(alias));
        assert_eq!(
            read_manifest(&path).unwrap(),
            Object::new(),
            "{}",
            path.display()
        );
    }
    let Err(Error::System(error)) = read_manifest(Path::new("")) else {
        panic!("an empty path reads the working directory")
    };
    assert_eq!(error.raw_os_error(), Some(21));
}

const ROW: &str = r#"{"machine": "x86_64", "supported": false, "owner": "o"}"#;

/// A document that passes but for the value written in the place of `FIELD`, under a name for the place.
/// `ROW` stands for a platform row that passes. The role of `lined cases` holds a readiness and a closing
/// line, so its cases are first read where the check lists them; the role of `cases` holds neither, so
/// its cases are first read for a case that closes on SIGTERM.
const PLACES: [(&str, &str); 8] = [
    (
        "top level",
        r#"{"version": 1, "platforms": {}, "profiles": {}, FIELD}"#,
    ),
    (
        "platform row",
        r#"{"version": 1, "platforms": {"h": FIELD}, "profiles": {}}"#,
    ),
    (
        "profile",
        r#"{"version": 1, "platforms": {"h": ROW}, "profiles": {"p": FIELD}}"#,
    ),
    (
        "role",
        r#"{"version": 1, "platforms": {"h": ROW}, "profiles": {"p": {"platforms": {"h": "runs"}, "retries": 0, "roles": {"r": FIELD}}}}"#,
    ),
    (
        "cases",
        r#"{"version": 1, "platforms": {"h": ROW}, "profiles": {"p": {"platforms": {"h": "runs"}, "retries": 0, "roles": {"r": {"cases": FIELD}}}}}"#,
    ),
    (
        "lined cases",
        r#"{"version": 1, "platforms": {"h": ROW}, "profiles": {"p": {"platforms": {"h": "runs"}, "retries": 0, "roles": {"r": {"ready": "r ready", "closing": "r closing", "cases": FIELD}}}}}"#,
    ),
    (
        "case",
        r#"{"version": 1, "platforms": {"h": ROW}, "profiles": {"p": {"platforms": {"h": "runs"}, "retries": 0, "roles": {"r": {"cases": [FIELD]}}}}}"#,
    ),
    (
        "inputs",
        r#"{"version": 1, "platforms": {"h": ROW}, "profiles": {"p": {"platforms": {"h": "runs"}, "retries": 0, "roles": {"r": {"cases": [{"id": "a", "expected": 1, "inputs": FIELD, "deadline": 60, "grace": 5, "witnesses": [], "restoration": "none", "closes_on_sigterm": false}]}}}}}"#,
    ),
];

/// The JSON text of a field of `count` members, by its kind. `repeated` kinds hold one member `count`
/// times and `distinct` kinds hold `count` different members, so a set of the members has one member or
/// `count`. A distinct string holds the code points from U+10000 up. The `prefixed` kinds are a case's
/// inputs that pass the prefix's check and name one end of the channel, last. `members` are the members
/// of an object without its braces.
fn field(kind: &str, count: usize) -> String {
    let listed = |member: &dyn Fn(usize) -> String| -> String {
        (0..count).map(member).collect::<Vec<_>>().join(", ")
    };
    let ack = r#""KESTRIKE_CONTROLLER_ACKS""#;
    match kind {
        "repeated string" => format!(r#""{}""#, "x".repeat(count)),
        "distinct string" => {
            let codes = (0x1_0000..).take(count).map(|code| {
                char::from_u32(code).expect("a code point from U+10000 up is a scalar value")
            });
            format!(r#""{}""#, codes.collect::<String>())
        }
        "repeated array" => format!("[{}]", listed(&|_| r#""x""#.to_owned())),
        "distinct array" => format!("[{}]", listed(&|at| format!(r#""x{at}""#))),
        "prefixed array" => format!("[{}, {ack}]", listed(&|at| format!(r#""KESTRIKE_{at}""#))),
        "object" => format!("{{{}}}", listed(&|at| format!(r#""k{at}": 0"#))),
        "prefixed object" => format!(
            "{{{}, {ack}: 0}}",
            listed(&|at| format!(r#""KESTRIKE_{at}": 0"#))
        ),
        "members" => listed(&|at| format!(r#""k{at}": 0"#)),
        other => panic!("no field of the kind {other}"),
    }
}

/// The most bytes one check may ask of the allocator in the rows below. A check asks for its sentence
/// and, where its pattern's pool holds no scratch space free for the thread, for that space; which
/// threads matched before decides the second, and the bound stands above both. It is under seven bytes
/// for each member of the smallest field the rows hold.
const BUILT: usize = 1 << 16;

/// The refusal of the document of `place` with `field` written into it, and the bytes the check asked of
/// the allocator. The document is decoded ahead of the count.
fn refused(place: &str, field: &str) -> (Text, usize) {
    let (_, document) = PLACES
        .iter()
        .find(|(name, _)| *name == place)
        .unwrap_or_else(|| panic!("no place {place}"));
    let document = document.replace("ROW", ROW).replace("FIELD", field);
    let document = json::parse(&document).expect("the row's document is JSON");
    match heap::asked(|| check_manifest(&document).map(|_| ())) {
        (Err(Error::Refused(sentence)), bytes) => (sentence, bytes),
        (outcome, _) => panic!("the check at {place} gave {outcome:?}, not a refusal"),
    }
}

/// A field of many members in each place where the check iterates one is refused with the sentence a
/// field of ten members gets, and the check asks the allocator for at most [`BUILT`] bytes: it builds
/// nothing for each member of the field. A string holds a million code points, an array a hundred
/// thousand items and an object ten thousand keys. The strings and the arrays stand once with one member
/// repeated and once with every member distinct. The inputs that pass the prefix's check are read whole
/// by the channel's check, and the cases of a role with both lines by the pass that lists them.
///
/// The count is of bytes the check's calls request on the test's thread, after the document is decoded.
/// It reads no clock. A pattern's scratch space is its one part that the other threads move, and the
/// bound stands above it.
///
/// The count sees what a check builds for each member: a case that is an object of ten thousand keys is
/// refused with a sentence that names every key, and that check asks for more than [`BUILT`] bytes.
#[test]
fn a_field_of_many_members_is_refused_as_one_of_ten_is_and_the_check_builds_nothing_for_a_member() {
    const STRING: usize = 1_000_000;
    const ARRAY: usize = 100_000;
    const OBJECT: usize = 10_000;
    let keyed = "role p/r: a string stands where an object is read by key";
    let rows = [
        ("platform row", "repeated string", STRING, "platform h"),
        ("platform row", "distinct string", STRING, "platform h"),
        ("platform row", "repeated array", ARRAY, "platform h"),
        ("platform row", "distinct array", ARRAY, "platform h"),
        ("platform row", "object", OBJECT, "platform h"),
        ("profile", "repeated string", STRING, "profile p"),
        ("profile", "distinct string", STRING, "profile p"),
        ("role", "repeated string", STRING, "role p/r"),
        ("role", "distinct string", STRING, "role p/r"),
        ("cases", "repeated string", STRING, keyed),
        ("cases", "distinct string", STRING, keyed),
        ("lined cases", "repeated string", STRING, keyed),
        ("lined cases", "distinct string", STRING, keyed),
        ("inputs", "repeated string", STRING, "case a inputs"),
        ("inputs", "distinct string", STRING, "case a inputs"),
        (
            "inputs",
            "prefixed array",
            ARRAY,
            "case a names half a channel",
        ),
        (
            "inputs",
            "prefixed object",
            OBJECT,
            "case a names half a channel",
        ),
        ("top level", "members", OBJECT, "top-level keys"),
    ];
    let mut over = Vec::new();
    for (place, kind, count, sentence) in rows {
        let expected = format!("malformed hardware manifest: {sentence}");
        let (few, _) = refused(place, &field(kind, 10));
        let (many, bytes) = refused(place, &field(kind, count));
        assert_eq!(few, expected.as_str(), "{kind} of 10 at {place}");
        assert_eq!(many, expected.as_str(), "{kind} of {count} at {place}");
        if bytes > BUILT {
            over.push(format!("{kind} of {count} at {place}: {bytes} bytes"));
        }
    }
    assert!(
        over.is_empty(),
        "the check asked the allocator for more than {BUILT} bytes: {over:#?}"
    );
    let mut keys: Vec<String> = (0..OBJECT).map(|at| format!("k{at}")).collect();
    keys.sort();
    let keys: Vec<String> = keys.iter().map(|key| format!("'{key}'")).collect();
    let expected = format!(
        "malformed hardware manifest: case None keys [{}]",
        keys.join(", ")
    );
    let (named, bytes) = refused("case", &field("object", OBJECT));
    assert!(
        named == expected.as_str(),
        "an object of {OBJECT} as a case"
    );
    assert!(
        bytes > BUILT,
        "an object of {OBJECT} as a case: the check asked the allocator for {bytes} bytes"
    );
}

#[test]
fn a_profile_with_two_kill_roles_is_refused_and_one_kill_role_passes() {
    let read = fs::read_to_string(manifest_path(&top())).expect("the committed manifest is read");
    let mut document = json::parse(&read).expect("the committed manifest is JSON");
    check_manifest(&document).expect("the profile's one kill role passes");
    let profile = "host-pair-two-owners-sigkill";
    let path: Vec<Value> = ["profiles", profile, "roles"]
        .into_iter()
        .map(|key| Value::String(Text::from(key)))
        .collect();
    let mut roles = &mut document;
    for key in &path {
        roles = step(roles, key);
    }
    let Value::Object(roles) = roles else {
        panic!("the roles are an object")
    };
    let kill = roles
        .get("owner-a")
        .and_then(|role| match role {
            Value::Object(role) => role.get("kill").cloned(),
            _ => None,
        })
        .expect("owner-a declares kill");
    let Some(Value::Object(second)) = roles.get_mut("owner-b") else {
        panic!("owner-b is a role")
    };
    second.insert("kill", kill);
    let Err(Error::Refused(sentence)) = check_manifest(&document) else {
        panic!("two kill roles pass")
    };
    assert_eq!(
        sentence,
        Text::from(format!(
            "malformed hardware manifest: profile {profile} kills the roles ['owner-a', \
             'owner-b'], which would share the episode's one kill marker"
        ))
    );
}

/// The sentence with which the manifest check refuses the fixture's base under `edits`, a JSON array
/// of edits in the form of `copies.json`, or `None` where the check passes the copy.
fn checked(edits: &str) -> Option<String> {
    let fixture = json::parse(COPIES).expect("the fixture is JSON");
    let Value::Object(fixture) = fixture else {
        panic!("the fixture is an object")
    };
    let Value::Array(edits) = json::parse(edits).expect("the edits are JSON") else {
        panic!("the edits are an array")
    };
    let mut document = fixture.get("base").expect("a base").clone();
    for edit in &edits {
        let Value::Array(edit) = edit else {
            panic!("an edit is an array")
        };
        apply(&mut document, edit);
    }
    match check_manifest(&document) {
        Ok(_) => None,
        Err(Error::Refused(sentence)) => Some(sentence.to_string()),
        Err(other) => panic!("{edits:?}: {other}"),
    }
}

/// The first case of the base's role `owner` of the profile `pair`, `a`: the path of its `inputs`.
const INPUTS: &str = r#"["profiles", "pair", "roles", "owner", "cases", 0, "inputs"]"#;

/// The path of the member `name` of that role's `env`.
fn pinned(name: &str) -> String {
    format!(r#"["profiles", "pair", "roles", "owner", "env", "{name}"]"#)
}

/// The lane gives a case the names of its `inputs` and of its role's `env` and takes the case's
/// mappings file from `KESTRIKE_MAPPINGS` ahead of `KESTRIKE_RELEASE_STATE_DIR`, while a case that
/// releases its binding reads the state directory's file. So a case that can receive both names is
/// refused: where the case declares both, where the case declares one and its role's `env` the
/// other, each way round, and where the `env` declares both, also with values that name one file. A
/// case of one selector passes, declared by the case or by the `env`. A check that counts the
/// case's `inputs` alone passes the three copies whose `env` holds a name, and a check that
/// compares the two values passes the copy whose two values name one file.
#[test]
fn a_case_with_both_selectors_of_its_mappings_file_is_refused_and_one_selector_passes() {
    let inputs = INPUTS;
    let (file, directory) = ("KESTRIKE_MAPPINGS", "KESTRIKE_RELEASE_STATE_DIR");
    let refused = "malformed hardware manifest: case a names both KESTRIKE_MAPPINGS and \
                   KESTRIKE_RELEASE_STATE_DIR, two selectors of its mappings file";
    for edits in [
        format!(r#"[["set", {inputs}, ["{file}", "{directory}"]]]"#),
        format!(r#"[["set", {}, "/state"]]"#, pinned(directory)),
        format!(
            r#"[["set", {inputs}, ["{directory}"]], ["set", {}, "/state/mappings"]]"#,
            pinned(file)
        ),
        format!(
            r#"[["set", {inputs}, []], ["set", {}, "/state/mappings"], ["set", {}, "/state"]]"#,
            pinned(file),
            pinned(directory)
        ),
    ] {
        assert_eq!(checked(&edits).as_deref(), Some(refused), "{edits}");
    }
    for edits in [
        "[]".to_owned(),
        format!(r#"[["set", {inputs}, ["{directory}"]]]"#),
        format!(
            r#"[["set", {inputs}, []], ["set", {}, "/state/mappings"]]"#,
            pinned(file)
        ),
        format!(
            r#"[["set", {inputs}, []], ["set", {}, "/state"]]"#,
            pinned(directory)
        ),
    ] {
        assert_eq!(checked(&edits), None, "{edits}");
    }
}

/// The lane sets `KESTRIKE_RECORD_SHA256` in a case's environment itself, to the SHA-256 it recorded
/// of the case's mappings file ahead of the case. So a case that names the variable among its
/// `inputs`, and a case whose role's `env` pins it, is refused with the sentence `KESTRIKE_EPISODE`
/// gets, and the base passes. A check that refuses the episode's name alone passes both copies, and
/// the lane would then hand such a case a declared value where it has no digest of its own to set.
#[test]
fn a_case_that_names_the_record_digest_the_lane_sets_is_refused() {
    let refused = "malformed hardware manifest: case a names KESTRIKE_RECORD_SHA256, which the lane \
                   sets itself";
    let copies = [
        format!(r#"[["set", {INPUTS}, ["KESTRIKE_RECORD_SHA256"]]]"#),
        format!(
            r#"[["set", {}, "{}"]]"#,
            pinned("KESTRIKE_RECORD_SHA256"),
            "0".repeat(64)
        ),
        "[]".to_owned(),
    ];
    assert_eq!(
        copies.map(|edits| checked(&edits)),
        [Some(refused.to_owned()), Some(refused.to_owned()), None],
        "(the name among the case's inputs, the name in its role's env, the base)"
    );
}

/// The lane makes a case's containment channel itself, behind a controller, and sets the two names
/// of [`CHANNEL`] to the paths it made, for a case whose `inputs` name the channel; the judge asks
/// an acknowledged exchange of that case. So a role whose `env` holds either name is refused at its
/// first case, `a`, and the base passes: its role `owner` names the channel among the `inputs` of
/// its second case, `b`, and in no `env`. A check that reads a case's `inputs` alone for the
/// channel passes each copy whose `env` holds a name, and the lane would then hand the case `a`,
/// which names no channel among its `inputs`, a channel path it did not make, with no controller
/// required and no exchange judged. In the third copy `a` names both ends of the channel among its
/// `inputs` and does not close on SIGTERM, and the `env` holds the acknowledgements' name: `a` is
/// refused alike, where a check that refuses the `env`'s name only for a case that names no
/// channel passes the copy.
#[test]
fn a_role_whose_env_holds_a_name_of_the_containment_channel_is_refused() {
    let [requests, acks] = CHANNEL;
    let refused = |name: &str| {
        Some(format!(
            "malformed hardware manifest: case a is given {name} by its role's env, and a case \
             names its channel among its inputs alone"
        ))
    };
    let copies = [
        format!(
            r#"[["set", {}, "/run/kestrike/requests"]]"#,
            pinned(requests)
        ),
        format!(r#"[["set", {}, "/run/kestrike/acks"]]"#, pinned(acks)),
        format!(
            r#"[["set", {INPUTS}, ["{requests}", "{acks}"]],
                ["set", ["profiles", "pair", "roles", "owner", "cases", 0, "closes_on_sigterm"], false],
                ["set", {}, "/run/kestrike/acks"]]"#,
            pinned(acks)
        ),
        "[]".to_owned(),
    ];
    assert_eq!(
        copies.map(|edits| checked(&edits)),
        [refused(requests), refused(acks), refused(acks), None],
        "(the requests' name in the role's env, the acknowledgements' name there, that name where \
         the case names the channel among its inputs, the base)"
    );
}

/// The check of a role's `env` for a name of [`CHANNEL`] is the last check of a case, so the role's
/// first case keeps the sentence of an earlier check that refuses it. The copy holds a name of the
/// channel in the `env` of the role `owner` and gives the role's first case, `a`, both selectors of
/// its mappings file, which the check ahead of it refuses: the refusal is the selectors' sentence.
/// A check that reads the `env` for the channel ahead of the selectors refuses the copy with the
/// channel's sentence.
#[test]
fn a_case_with_both_selectors_keeps_its_sentence_where_its_role_s_env_holds_a_channel_name() {
    let edits = format!(
        r#"[["set", {INPUTS}, ["KESTRIKE_MAPPINGS", "KESTRIKE_RELEASE_STATE_DIR"]],
            ["set", {}, "/run/kestrike/requests"]]"#,
        pinned(CHANNEL[0])
    );
    assert_eq!(
        checked(&edits).as_deref(),
        Some(
            "malformed hardware manifest: case a names both KESTRIKE_MAPPINGS and \
             KESTRIKE_RELEASE_STATE_DIR, two selectors of its mappings file"
        ),
        "{edits}"
    );
}

/// The case of the committed manifest's one role with `kill`, which the table of the kill roles'
/// cases names in its one row.
const SERVES: &str = "net::host_pair_tests::the_owner_serves_the_volume";

/// The path of the `id` of the one case of the base's role `victim` of the profile `kill`, the
/// base's one role that declares `kill`.
const VICTIM: &str = r#"["profiles", "kill", "roles", "victim", "cases", 0, "id"]"#;

/// The sentence of the refusal of the role `role` of the profile `profile`, which declares `kill`
/// over `case`, a case the table names in no row: it names the three and says what a row needs.
fn unnamed(profile: &str, role: &str, case: &str) -> String {
    format!(
        "malformed hardware manifest: role {profile}/{role} declares kill over the case {case}, \
         which no row of KILL_PARKS of crates/kestrike-tools/src/hardware_lane/manifest.rs names: \
         a row needs the case's full name and one sentence, from a read of the case's source, \
         that says through what its process parks behind a stop that is not shown, and a row \
         stands only for a case whose every such park goes through hold or hold_once of \
         crates/kestrike/src/storage/device/spdk/connect.rs, which write the custody notice the \
         kill point reads; a case that parks otherwise is admitted by no row, and the change \
         that moves its profile adds its kind of park to this check with the condition that \
         makes its kill safe"
    )
}

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

/// Each role of the manifest `document` that declares `kill`: its profile, its name and the ids
/// of its cases, in document order.
fn kill_roles(document: &Value) -> Vec<(String, String, Vec<String>)> {
    let profiles = members(members(document).get("profiles").expect("the profiles"));
    let mut found = Vec::new();
    for (profile, entry) in profiles.iter() {
        let roles = members(members(entry).get("roles").expect("a profile's roles"));
        for (name, role) in roles.iter() {
            let role = members(role);
            if role.get("kill").is_none() {
                continue;
            }
            let Some(Value::Array(cases)) = role.get("cases") else {
                panic!("{profile}/{name}: the cases are an array")
            };
            let ids = cases
                .iter()
                .map(|case| text(members(case).get("id").expect("a case's id")).to_string())
                .collect();
            found.push((profile.to_string(), name.to_string(), ids));
        }
    }
    found
}

/// At a role's kill point a case whose two streams the lane read and found no custody notice in
/// passes the lane's one read ahead of the kill, and a park of the cache crate that goes through
/// neither `hold` nor `hold_once` writes no such notice. So a role that declares `kill` over a
/// case the table names in no row is refused, with a sentence that names the profile, the role
/// and the case and says what a row needs: the base's role `victim` over a case of no crate,
/// `k`, and over a case of the cache crate that the table does not name. The same role over the
/// case the table names passes. A check that asks a kill role for a readiness line and for one
/// case alone passes the first two copies, and a check that refuses every role with `kill`
/// refuses the third.
#[test]
fn a_role_that_declares_kill_over_a_case_the_table_names_in_no_row_is_refused() {
    let over = |case: &str| checked(&format!(r#"[["set", {VICTIM}, "{case}"]]"#));
    let fetches = "net::host_pair_tests::the_client_fetches_the_volume";
    assert_eq!(
        [over("k"), over(fetches), over(SERVES)],
        [
            Some(unnamed("kill", "victim", "k")),
            Some(unnamed("kill", "victim", fetches)),
            None
        ],
        "(a case of no crate, a case of the cache crate with no row, the case the table names)"
    );
}

/// The committed manifest declares `kill` for one role, `owner-a` of the profile
/// `host-pair-two-owners-sigkill`, over one case, the case the table names, and passes the check.
/// A table whose row names another case, and a check that refuses every role with `kill`, refuse
/// the committed manifest.
#[test]
fn the_committed_manifest_s_one_kill_role_runs_the_case_the_table_names_and_passes() {
    let read = fs::read_to_string(manifest_path(&top())).expect("the committed manifest is read");
    let document = json::parse(&read).expect("the committed manifest is JSON");
    assert_eq!(
        kill_roles(&document),
        [(
            "host-pair-two-owners-sigkill".to_owned(),
            "owner-a".to_owned(),
            vec![SERVES.to_owned()]
        )]
    );
    check_manifest(&document).expect("the committed manifest passes");
}

/// The committed role's `kill`, moved to the role `client-a` of its profile, stands over
/// `net::host_pair_tests::the_client_fetches_from_two_owners`, a case the table names in no row,
/// and the manifest is refused with the sentence that names that profile, role and case. The copy
/// gives `client-a` a readiness line, which a role with `kill` needs, and leaves the profile one
/// role with `kill`, one case under it and its evidence gate, so it passes each other check of a
/// kill role. A check that holds the committed case by its profile, or that passes each case of
/// the committed manifest, passes the copy.
#[test]
fn the_committed_kill_moved_to_another_case_of_its_profile_is_refused() {
    let read = fs::read_to_string(manifest_path(&top())).expect("the committed manifest is read");
    let mut document = json::parse(&read).expect("the committed manifest is JSON");
    let profile = "host-pair-two-owners-sigkill";
    let mut roles = &mut document;
    for key in ["profiles", profile, "roles"] {
        roles = step(roles, &Value::String(Text::from(key)));
    }
    let Value::Object(roles) = roles else {
        panic!("the roles are an object")
    };
    let Some(Value::Object(first)) = roles.get_mut("owner-a") else {
        panic!("owner-a is a role")
    };
    let kill = first.remove("kill").expect("owner-a declares kill");
    let Some(Value::Object(client)) = roles.get_mut("client-a") else {
        panic!("client-a is a role")
    };
    client.insert("kill", kill);
    client.insert(
        "ready",
        Value::String(Text::from("observe: failure owner ")),
    );
    let fetches = "net::host_pair_tests::the_client_fetches_from_two_owners";
    assert_eq!(
        kill_roles(&document),
        [(
            profile.to_owned(),
            "client-a".to_owned(),
            vec![fetches.to_owned()]
        )]
    );
    let Err(Error::Refused(sentence)) = check_manifest(&document) else {
        panic!("the moved kill passes")
    };
    assert_eq!(sentence, Text::from(unnamed(profile, "client-a", fetches)));
}

/// The file of the cache crate at `path` below the repository's top, as source text with its
/// comments blanked and each of its literals blanked behind its first character.
fn cache_source(path: &str) -> String {
    let path = top().join(path);
    let text = fs::read_to_string(&path).expect("the case's file reads");
    let code = crate::rust_text::code_text(&text, &path).expect("the file's comments close");
    crate::rust_text::masked_literals(&code)
}

/// The text of one item of `code`: from the one line that starts with `opening` through the first
/// line behind it that is `}`, where rustfmt closes an item of a file's top level.
fn item<'a>(code: &'a str, opening: &str) -> &'a str {
    let starts: Vec<usize> = code
        .match_indices(opening)
        .map(|(at, _)| at)
        .filter(|&at| at == 0 || code.as_bytes()[at - 1] == b'\n')
        .collect();
    let [start] = starts[..] else {
        panic!("{} lines start with {opening}", starts.len())
    };
    let length = code[start..]
        .find("\n}\n")
        .unwrap_or_else(|| panic!("no line closes the item of {opening}"));
    &code[start..start + length + 2]
}

/// The manifest check admits a case to a kill role by its row's name, and the row's sentence says
/// through what the case parks, from a read of the case's source. The case holds the one row to
/// that source, outside its comments and literals, in the checkout this crate is built from. It
/// counts text. The function of [`SERVES`] holds `served(` once and one line with `Arc::new(`,
/// which builds `Unexpected`. `served` holds `served_under(` once, and `served_under` holds
/// `stopped_or_held(` once. That runner holds `hold(` three times, each behind the arrow of an
/// arm, and no `park(` and no `sleep(`, and its file imports `hold` from the park's module in
/// one line. The `impl` of `Supervisor` for `Unexpected` holds `panic!(` once. The row's sentence
/// holds `stopped_or_held`, the runner's file, `hold`, `served` and `Unexpected` between
/// backquotes. A row of another case fails here until this case reads that case's source.
///
/// An edit of that source can make the row's sentence false while the check admits the case as
/// before. The case rejects the edits that change one of those counts or lines: a function of
/// the committed case with another count of `served(` or another line with `Arc::new(`, and a
/// runner with another count of `hold(`, or with a `park(` or a `sleep(`. A park under another
/// name, or one added in a function that the case's body or the runner calls, passes it.
#[test]
fn the_row_of_a_kill_role_s_case_stands_on_a_reading_of_the_case_s_source() {
    let file = "crates/kestrike/src/net/ena_hardware_tests.rs";
    for (case, sentence) in super::KILL_PARKS {
        assert_eq!(
            case, SERVES,
            "the row of {case} has no reading of its source"
        );
        for name in ["stopped_or_held", file, "hold", "served", "Unexpected"] {
            assert!(
                sentence.contains(&format!("`{name}`")),
                "the row names {name}"
            );
        }
        let pair = cache_source("crates/kestrike/src/net/host_pair_tests.rs");
        let body = item(&pair, "fn the_owner_serves_the_volume() {");
        assert_eq!(body.matches("served(").count(), 1, "the case's one start");
        let built: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("Arc::new("))
            .collect();
        assert_eq!(built, ["let supervisor = Arc::new(Unexpected);"]);
        let runner = cache_source(file);
        let calls = |opening: &str, callee: &str| item(&runner, opening).matches(callee).count();
        assert_eq!(calls("pub(super) fn served<C>(", "served_under("), 1);
        assert_eq!(
            calls("pub(super) fn served_under<C>(", "stopped_or_held("),
            1
        );
        let parks = "pub(crate) fn stopped_or_held<";
        assert_eq!(
            (calls(parks, "=> hold("), calls(parks, "hold(")),
            (3, 3),
            "each park of the runner is an arm through hold"
        );
        assert_eq!((calls(parks, "park("), calls(parks, "sleep(")), (0, 0));
        let imports = runner
            .lines()
            .filter(|line| *line == "use crate::storage::device::connect::hold;")
            .count();
        assert_eq!(imports, 1, "the runner's hold is the park's");
        assert_eq!(calls("impl Supervisor for Unexpected {", "panic!("), 1);
    }
}
