//! The cases run `judge` over a scratch checkout whose registry files admit or refuse the manifest.

use std::fs;
use std::path::PathBuf;

use kestrike_tools::fis_controller::{Judged, Judgment, judge};
use kestrike_tools::host_stop::{Delivered, Record};
use kestrike_tools::json::{self, Object, Text, Value};
use kestrike_tools::python::hexdigest;

use crate::fis_support::{Folder, member, member_mut, value};
use crate::recorded_support::head_form::head_inventory;

const IDENTITY: &str = r#"{"profile": "fis-read", "role": "owner", "episode": "e1", "revision": "abc", "mappings": null}"#;

struct Bench {
    scratch: Folder,
    root: PathBuf,
    manifest: PathBuf,
    identity: Value,
}

fn fixture(name: &str) -> Value {
    let recorded = value(include_str!(
        "../../src/hardware_host/registry_recorded.json"
    ));
    member(&recorded, &["fixtures", name]).clone()
}

/// `case_ids` returns case IDs in document order across profiles, roles and cases.
fn case_ids(manifest: &Value) -> Vec<Value> {
    let mut ids = Vec::new();
    let Value::Object(profiles) = member(manifest, &["profiles"]) else {
        panic!("the manifest's profiles")
    };
    for (_, profile) in profiles.iter() {
        let Value::Object(roles) = member(profile, &["roles"]) else {
            panic!("a profile's roles")
        };
        for (_, role) in roles.iter() {
            let Value::Array(cases) = member(role, &["cases"]) else {
                panic!("a role's cases")
            };
            ids.extend(cases.iter().map(|case| member(case, &["id"]).clone()));
        }
    }
    ids
}

impl Bench {
    /// `new` lays `<scratch>/root` with the inventory and catalog fixtures and the registry of
    /// [`Bench::rows`], and writes `<scratch>/manifest.json` with empty `profiles` and `platforms`.
    fn new(label: &str, rows: &[Value]) -> Self {
        let scratch = Folder::new(label);
        let root = scratch.path().join("root");
        for directory in ["scripts", "verification"] {
            fs::create_dir_all(root.join(directory)).expect("the scratch directory is made");
        }
        let bench = Self {
            manifest: scratch.file(
                "manifest.json",
                br#"{"version":1,"profiles":{},"platforms":{}}"#,
            ),
            root,
            scratch,
            identity: value(IDENTITY),
        };
        // The recorded inventory predates the situation names of its `fleet-scenarios` row, which the
        // inventory's schema rule asks; the registry's rows read the inventory's baseline alone.
        bench.lay(
            "scripts/test-inventory.json",
            &head_inventory(fixture("inventory")),
        );
        bench.lay("verification/obligations.json", &fixture("catalog"));
        bench.rows(rows);
        bench
    }

    fn lay(&self, path: &str, document: &Value) {
        fs::write(self.root.join(path), json::text(document)).expect("the file is written");
    }

    /// `rows` writes the registry fixture with its hardware-privileged rows removed and one such
    /// row added for each distinct ID in `ids` that the retained rows leave uncovered.
    fn rows(&self, ids: &[Value]) {
        let mut registry = fixture("registry");
        let Value::Array(rows) = member_mut(&mut registry, &["rows"]) else {
            panic!("the registry's rows")
        };
        let class = value(r#""hardware-privileged""#);
        rows.retain(|row| member(row, &["class"]) != &class);
        for id in ids {
            if rows.iter().any(|row| member(row, &["id"]) == id) {
                continue;
            }
            let mut row = Object::new();
            row.insert("cfg", value(r#""ordinary""#));
            row.insert("target", value(r#""kestrike""#));
            row.insert("id", id.clone());
            row.insert("class", class.clone());
            row.insert("cause", value(r#""needs the host's devices""#));
            rows.push(Value::Object(row));
        }
        self.lay("scripts/test-registry.json", &registry);
    }

    fn judgment<'a>(&'a self, receipt: &'a [u8]) -> Judgment<'a> {
        Judgment {
            top: &self.root,
            hardware_manifest: &self.manifest,
            identity: &self.identity,
            receipt,
        }
    }

    fn judge(&self, receipt: &[u8]) -> Judged {
        let store = Delivered::new();
        let mut record = Record::new(&store);
        judge(&mut record, &self.judgment(receipt)).expect("an unarmed record raises nothing")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }

    /// `refusing` removes the inventory, so a judgment that reaches the registry check is unjudged
    /// with the loader's refusal.
    fn refusing(&self) {
        fs::remove_file(self.root.join("scripts/test-inventory.json")).expect("the inventory goes");
    }
}

const REFUSED: &str = "the registry was refused: unreadable input ";

fn unjudged(judged: Judged) -> String {
    match judged {
        Judged::Unjudged(why) => why.to_str().expect("UTF-8").to_owned(),
        Judged::Reasons(reasons) => panic!("the judge gave reasons: {reasons:?}"),
    }
}

fn reasons(reasons: &[&str]) -> Judged {
    Judged::Reasons(reasons.iter().map(|reason| Text::from(*reason)).collect())
}

/// `credited` writes the recorded manifest `plain` and admits its cases in the registry; it returns
/// the manifest and the receipt of the recorded launch that the judgment credits.
fn credited(bench: &mut Bench) -> (Value, Value) {
    let recorded = value(include_str!("../../src/hardware_lane/judge_recorded.json"));
    let Value::String(plain) = member(&recorded, &["manifests", "plain"]) else {
        panic!("the recorded manifest text")
    };
    let plain = plain.to_str().expect("the manifest is UTF-8");
    fs::write(&bench.manifest, plain).expect("the manifest is written whole");
    bench.rows(&case_ids(&value(plain)));
    let Value::Array(rows) = member(&recorded, &["judge_launch"]) else {
        panic!("the recorded launches")
    };
    let name = value(r#""the launched identity""#);
    let row = rows
        .iter()
        .find(|row| member(row, &["name"]) == &name)
        .expect("the credited launch");
    bench.identity = member(row, &["expected"]).clone();
    let Value::String(name) = member(row, &["receipt_of"]) else {
        panic!("the recorded receipt name")
    };
    let receipt = member(&recorded, &["receipts", name.to_str().expect("UTF-8")]);
    (value(plain), receipt.clone())
}

#[test]
fn a_list_of_texts_is_the_judge_s_reasons() {
    let bench = Bench::new("judge-reasons", &[]);
    assert_eq!(
        bench.judge(b"{}"),
        reasons(&[
            "the receipt names profile None, not the launched 'fis-read'",
            "the receipt names role None, not the launched 'owner'",
            "the receipt names episode None, not the launched 'e1'",
            "the receipt names revision None, not the launched 'abc'",
            "the receipt records mappings [], not the launched None",
            "the manifest declares no profile 'fis-read'",
        ])
    );
}

#[test]
fn the_lane_s_refusal_is_no_credit_and_carries_its_text() {
    let bench = Bench::new("judge-raised", &[value(r#""h::unscheduled""#)]);
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "the profiles and the hardware-privileged registry rows differ: ['h::unscheduled']"
    );
}

#[test]
fn an_empty_list_credits_and_a_receipt_that_is_no_json_ends_ahead_of_the_registry() {
    let mut bench = Bench::new("judge-credit", &[]);
    let (_, receipt) = credited(&mut bench);
    let receipt = json::text(&receipt);
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    bench.refusing();
    assert!(unjudged(bench.judge(receipt.as_bytes())).starts_with(REFUSED));
    let utf16: Vec<u8> = receipt.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for input in [utf16, [b"\xef\xbb\xbf", receipt.as_bytes()].concat()] {
        assert!(unjudged(bench.judge(&input)).starts_with("the receipt is no JSON document: "));
    }
}

#[test]
fn the_registry_fault_and_the_unreadable_launch_inputs_are_unjudged() {
    let bench = Bench::new("judge-fault", &[]);
    let deep = format!("{}{}", "[".repeat(300), "]".repeat(300));
    fs::write(bench.root.join("scripts/test-inventory.json"), deep).expect("the inventory nests");
    let why = unjudged(bench.judge(b"{}"));
    assert!(why.starts_with("the registry's check failed: "), "{why}");
    let mut bench = Bench::new("judge-identity", &[]);
    bench.identity = Value::Null;
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "the launched identity: null stands where an object is read by key"
    );
    bench.refusing();
    assert!(unjudged(bench.judge(b"{}")).starts_with(REFUSED));
    assert!(unjudged(bench.judge(b"{")).starts_with("the receipt is no JSON document: "));
    for (input, offset) in [(b"\xff".as_slice(), 0), (b"{}\xff", 2)] {
        assert_eq!(
            unjudged(bench.judge(input)),
            format!("the receipt is not UTF-8 from byte {offset}")
        );
    }
}

fn bound_to(receipt: &mut Value, bytes: &[u8]) {
    *member_mut(receipt, &["hardware", "manifest_sha256"]) =
        Value::String(Text::from(hexdigest(bytes)));
}

#[test]
fn receipt_nesting_at_the_json_limit_still_reaches_judgment() {
    let mut bench = Bench::new("judge-receipt-depth", &[]);
    let (_, receipt) = credited(&mut bench);
    let document = json::text(&receipt);
    let members = document.strip_prefix('{').expect("a receipt object");
    for depth in [1000, 1001] {
        let arrays = depth - 1;
        let document = format!(
            "{{\"notes\":{}null{},{}",
            "[".repeat(arrays),
            "]".repeat(arrays),
            members
        );
        let judged = bench.judge(document.as_bytes());
        if depth == 1000 {
            assert_eq!(judged, reasons(&[]));
        } else {
            let why = unjudged(judged);
            assert!(
                why.starts_with("the receipt is no JSON document: ")
                    && why.contains(json::DEPTH_REASON),
                "{why}"
            );
        }
    }
}

#[test]
fn wide_manifests_are_unjudged_even_when_the_receipt_names_their_bytes() {
    let mut bench = Bench::new("judge-wide-manifest", &[]);
    let (_, mut receipt) = credited(&mut bench);
    assert_eq!(bench.judge(json::text(&receipt).as_bytes()), reasons(&[]));
    bench.refusing();
    assert!(unjudged(bench.judge(json::text(&receipt).as_bytes())).starts_with(REFUSED));
    let plain = fs::read_to_string(&bench.manifest).expect("the manifest text");
    let utf16 = [0xfeff]
        .into_iter()
        .chain(plain.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let utf32 = [0xfeff]
        .into_iter()
        .chain(plain.chars().map(u32::from))
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    for bytes in [utf16, utf32] {
        fs::write(&bench.manifest, &bytes).expect("the wide manifest is written");
        bound_to(&mut receipt, &bytes);
        assert_eq!(
            unjudged(bench.judge(json::text(&receipt).as_bytes())),
            "malformed hardware manifest: the bytes are not UTF-8 from byte 0"
        );
    }
}

#[test]
fn a_lone_surrogate_in_a_summary_note_withholds_credit() {
    let mut bench = Bench::new("judge-summary-note", &[]);
    let (_, mut receipt) = credited(&mut bench);
    let Value::Array(cases) = member_mut(&mut receipt, &["hardware", "cases"]) else {
        panic!("cases")
    };
    let Value::Array(summary) = member_mut(&mut cases[0], &["summary"]) else {
        panic!("summary")
    };
    let [Value::String(line)] = summary.as_mut_slice() else {
        panic!("one summary line")
    };
    let mut noted = Text::from("note: A\n");
    noted.push_text(line);
    *line = noted;
    let control = json::text(&receipt);
    assert_eq!(control.matches("note: A").count(), 1);
    assert_eq!(bench.judge(control.as_bytes()), reasons(&[]));
    let unusual = control.replace("note: A", r"note: \ud800");
    let Judged::Reasons(why) = bench.judge(unusual.as_bytes()) else {
        panic!("a rejected receipt")
    };
    assert_eq!(why.len(), 1);
    assert!(why[0].contains(&Text::from("exited 0 with")), "{why:?}");
}

#[test]
fn a_conjunction_field_with_an_explicit_string_conversion_is_unjudged() {
    let mut bench = Bench::new("judge-format-field", &[]);
    let (mut manifest, mut receipt) = credited(&mut bench);
    let mut event = json::Object::new();
    for name in ["role", "episode", "profile"] {
        event.insert(name, member(&bench.identity, &[name]).clone());
    }
    for (name, item) in [
        ("kind", "\"observed\""),
        ("ordinal", "1"),
        ("name", "\"idle\""),
        ("after", "{}"),
        ("detail", "\"1\""),
    ] {
        event.insert(name, value(item));
    }
    let Value::Array(cases) = member_mut(&mut receipt, &["hardware", "cases"]) else {
        panic!("cases")
    };
    let Value::Object(case) = &mut cases[0] else {
        panic!("a case")
    };
    case.insert("observed", Value::Array(vec![Value::Object(event)]));
    for (field, conversion) in [
        ("{KESTRIKE_IDLE_OBSERVATION_MS}", false),
        ("{KESTRIKE_IDLE_OBSERVATION_MS!s}", true),
    ] {
        let entry = format!("owner:idle {field}");
        let Value::Object(profile) = member_mut(&mut manifest, &["profiles", "spdk-volume-stop"])
        else {
            panic!("a profile")
        };
        profile.insert(
            "conjunction",
            Value::Array(vec![Value::Array(vec![Value::String(Text::from(
                entry.as_str(),
            ))])]),
        );
        let data = json::text(&manifest);
        fs::write(&bench.manifest, &data).expect("the checked manifest is written");
        bound_to(&mut receipt, data.as_bytes());
        let judged = bench.judge(json::text(&receipt).as_bytes());
        if conversion {
            assert_eq!(
                unjudged(judged),
                format!("the conjunction entry {entry} formats a field with a conversion")
            );
        } else {
            assert_eq!(judged, reasons(&[]));
        }
    }
}

#[test]
fn a_refused_or_missing_manifest_stops_before_the_registry() {
    let mut bench = Bench::new("judge-manifest", &[]);
    let (_, receipt) = credited(&mut bench);
    let receipt = json::text(&receipt);
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    bench.refusing();
    assert!(unjudged(bench.judge(receipt.as_bytes())).starts_with(REFUSED));
    fs::write(&bench.manifest, b"\xff").expect("the manifest is replaced");
    assert_eq!(
        unjudged(bench.judge(receipt.as_bytes())),
        "malformed hardware manifest: the bytes are not UTF-8 from byte 0"
    );
    fs::remove_file(&bench.manifest).expect("the manifest is removed");
    assert_eq!(
        unjudged(bench.judge(receipt.as_bytes())),
        std::io::Error::from_raw_os_error(libc::ENOENT).to_string()
    );
    bench.manifest = bench.path(&"x".repeat(libc::PATH_MAX as usize + 1));
    assert_eq!(
        unjudged(bench.judge(receipt.as_bytes())),
        std::io::Error::from_raw_os_error(libc::ENAMETOOLONG).to_string()
    );
}

#[test]
fn a_fifo_manifest_is_unjudged_before_the_registry_starts() {
    use crate::fis_support::window::{role, window};
    use std::process::Command;
    let name = crate::case_id(
        module_path!(),
        "a_fifo_manifest_is_unjudged_before_the_registry_starts",
    );
    if role().is_none() {
        let output = window(&name, "fifo", &[], &[]);
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
        return;
    }
    let mut bench = Bench::new("judge-fifo", &[]);
    let (_, receipt) = credited(&mut bench);
    let receipt = json::text(&receipt);
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    let target = bench.manifest.clone();
    bench.manifest = bench.path("manifest-link");
    std::os::unix::fs::symlink(&target, &bench.manifest).unwrap();
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    bench.refusing();
    assert!(unjudged(bench.judge(receipt.as_bytes())).starts_with(REFUSED));
    fs::remove_file(&target).expect("the manifest name is freed");
    let made = Command::new("/usr/bin/mkfifo")
        .args(["-m", "600", "--"])
        .arg(&target)
        .output()
        .expect("mkfifo runs");
    assert!(made.status.success(), "{made:?}");
    let mut sentence = Text::from("the hardware manifest ");
    sentence.push_text(&Text::from_os(bench.manifest.as_os_str()));
    sentence.push_str(" is no regular file");
    let expected = Judged::Unjudged(sentence);
    assert_eq!(bench.judge(receipt.as_bytes()), expected);
    bench.manifest.push(".");
    assert_eq!(bench.judge(receipt.as_bytes()), expected);
}

#[test]
fn a_judgment_s_debug_text_counts_the_receipt_s_bytes() {
    let bench = Bench::new("judge-debug", &[]);
    let receipt = b"sentinel-receipt-bytes";
    let shown = format!("{:?}", bench.judgment(receipt));
    assert!(!shown.contains("sentinel"), "{shown}");
    assert!(!shown.contains("115, 101, 110"), "{shown}");
    assert!(shown.contains("receipt_bytes: 22"), "{shown}");
}
