//! The recorder writes `replay_recorded.json` where `SCAN_BARRIERS_REPLAY_BASE` names a commit of this
//! checkout: it writes the commit's blobs of `scripts/scan-barriers.py`, `scripts/judge-rc11.py`,
//! `scripts/hit-gate.py` and `verification/barriers/expected.json` under each case's top and runs
//! `python3 -B` on the first, with `PYTHONDONTWRITEBYTECODE=1`, in the case's working directory. The
//! corpus has three sources: the self-test's images and declarations, which the commit's
//! `crates/kestrike-tools/src/scan_barriers/rules_recorded.json` holds under names that begin `T:`; the
//! words the lane `barriers` of `scripts/rust-lane.sh` gives the script; and generated cases, the other
//! rows of `rules_recorded.json` and of `identity_recorded.json` and one case for each refusal and exit
//! of the script. Each stand-in runs under `/bin/sh`, the recorder resolves `python3` and the
//! stand-ins' programs through `PATH`, and Python uses the interpreter's standard library; the record
//! names the interpreter's version. When `SCAN_BARRIERS_REPLAY_BASE` is unset, the case compares the
//! recorded blob ID with that of the checkout's `scripts/scan-barriers.py` if the file exists.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::red_green::tree::blob_id;
use kestrike_tools::text::Text;
use sha1::Sha1;
use sha2::{Digest, Sha256};

use super::replay::{
    RECORDED, WITHIN, array, document, entry, laid, marked_stream, object, shared, snapshot, string,
};
use super::tree;
use crate::restart::bounded;

const SCRIPT: &str = "scripts/scan-barriers.py";
const BASE: &str = "SCAN_BARRIERS_REPLAY_BASE";
const TOP: [&str; 4] = [
    SCRIPT,
    "scripts/judge-rc11.py",
    "scripts/hit-gate.py",
    "verification/barriers/expected.json",
];
const VERSION: &str =
    "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'stand-in 1.0'; exit 0; fi\n";

/// `Case::env` supplements the shared environment.
#[derive(Clone)]
struct Case {
    name: String,
    source: &'static str,
    words: Vec<String>,
    files: Object,
    env: Vec<(String, String)>,
    repository: bool,
    difference: Option<(&'static str, &'static [&'static str])>,
}

fn text(content: &str) -> Value {
    entry(content.as_bytes())
}

fn executable(content: &str) -> Value {
    let Value::Object(mut entry) = entry(content.as_bytes()) else {
        unreachable!("an entry is an object")
    };
    entry.insert("mode", Value::Integer(Integer::from(0o700u64)));
    Value::Object(entry)
}

fn link(target: &str) -> Value {
    let mut entry = Object::new();
    entry.insert("link", Value::String(Text::from(target)));
    Value::Object(entry)
}

fn folder() -> Value {
    let mut entry = Object::new();
    entry.insert("dir", Value::Bool(true));
    Value::Object(entry)
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|word| (*word).to_owned()).collect()
}

fn lane_env() -> Vec<(String, String)> {
    [
        ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
        ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
        ("CARGO_PROFILE_DEV_LTO", "false"),
        (
            "RUSTFLAGS",
            "-C symbol-mangling-version=v0 -C target-feature=+lse",
        ),
        ("GITHUB_RUN_ID", "4242"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_JOB", "barriers"),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .collect()
}

fn stand_in(name: &str) -> Value {
    let body = match name {
        "copy" => "exec cat\n",
        "suffix" => "sed 's/$/ (.llvm.7)/'\n",
        "hash" => "sed 's/$/::h0123456789abcdef/'\n",
        "both" => "sed 's/$/::h0123456789abcdef (.llvm.7)/'\n",
        "drop" => "tail -n +2\n",
        "exit1" => "cat >/dev/null\nexit 1\n",
        "killed" => "cat >/dev/null\nkill -9 $$\n",
        "badutf8" => "cat >/dev/null\nprintf '\\377\\n\\377\\n'\n",
        "crlf" => "sed 's/$/\\r/'\n",
        "noversion" => {
            return executable(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '\\n'; exit 0; fi\nexec cat\n",
            );
        }
        "errversion" => {
            return executable(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then printf 'v 1\\nline 2\\nline 3\\n' >&2; exit 3; fi\nexec cat\n",
            );
        }
        other => panic!("no stand-in {other}"),
    };
    executable(&format!("{VERSION}{body}"))
}

fn hex_entry(hex: &str) -> Value {
    let mut entry = Object::new();
    entry.insert("hex", Value::String(Text::from(hex)));
    Value::Object(entry)
}

/// The case passes `x` to `--executable`. When `image` is `Some`, the case seeds `x` with the supplied
/// hex. The case writes `sites` to the `sites` field of `decl.json` and passes `e.json` to
/// `--extents`. It passes `./{demangler}` to `--demangler` even when `"absent"` skips stand-in
/// creation.
#[expect(
    clippy::too_many_arguments,
    reason = "one argument for each part of a scan case"
)]
fn scan(
    name: &str,
    source: &'static str,
    image: Option<&str>,
    sites: &Value,
    demangler: &str,
    extra: &[&str],
    files: &[(&str, Value)],
    difference: Option<(&'static str, &'static [&'static str])>,
) -> Case {
    let mut planted = Object::new();
    if let Some(image) = image {
        planted.insert("x", hex_entry(image));
    }
    let mut declaration = Object::new();
    declaration.insert("sites", sites.clone());
    planted.insert("decl.json", text(&json::line(&Value::Object(declaration))));
    if demangler != "absent" {
        planted.insert(demangler, stand_in(demangler));
    }
    for (file, value) in files {
        planted.insert(*file, value.clone());
    }
    let mut words = words(&[
        "scan",
        "--executable",
        "x",
        "--output",
        "r.json",
        "--declaration",
        "decl.json",
        "--demangler",
    ]);
    words.push(format!("./{demangler}"));
    words.extend(["--extents".to_owned(), "e.json".to_owned()]);
    words.extend(extra.iter().map(|word| (*word).to_owned()));
    Case {
        name: name.to_owned(),
        source,
        words,
        files: planted,
        env: Vec::new(),
        repository: false,
        difference,
    }
}

fn plain(name: &str, source: &'static str, items: &[&str], files: &[(&str, Value)]) -> Case {
    let mut planted = Object::new();
    for (file, value) in files {
        planted.insert(*file, value.clone());
    }
    Case {
        name: name.to_owned(),
        source,
        words: words(items),
        files: planted,
        env: Vec::new(),
        repository: false,
        difference: None,
    }
}

fn artifact_line(executable: &str) -> String {
    format!(
        "{{\"reason\": \"compiler-artifact\", \"executable\": \"{executable}\", \"profile\": {{\"opt_level\": \"1\", \"debuginfo\": \"line-tables-only\", \"test\": true}}, \"target\": {{\"name\": \"kestrike\", \"kind\": [\"lib\"]}}}}\n"
    )
}

const PINS: &str = "- SPDK 25.5.1 at 44b23be7c35469bc0aba4b942c08c935125e2315\n- rustc 1.99.0 (b940084d7 2026-09-28)\n";
const IDENTITY: [&str; 9] = [
    "identity",
    "--cargo-json",
    "build.json",
    "--target-features",
    "neon,lse",
    "--pins",
    "pins.txt",
    "--output",
    "made.json",
];
const USAGE: &str = "the usage block and the program's name (stated difference 2)";
const WORDING: &str =
    "the tool's statement in place of the interpreter's words (stated difference 3)";
const TRACEBACK: &str = "one line in place of a traceback (stated difference 4)";

fn identity_case(
    name: &str,
    items: &[&str],
    files: &[(&str, Value)],
    env: Vec<(String, String)>,
) -> Case {
    let mut case = plain(name, "generated", items, files);
    case.env = env;
    case.repository = true;
    case
}

/// `lane` returns a `Case` for each `barriers()` invocation in `scripts/rust-lane.sh`. Every case uses
/// `lane_env()`. The `select`, `identity`, and `scan` cases seed `kestrike-0123` with the image of
/// `credited` and name that executable in `build.json`.
fn lane(credited: &Object) -> Vec<Case> {
    let image = string(credited.get("image"));
    let bytes: Vec<u8> = super::replay::entry_bytes(Some(&hex_entry(&image)));
    let build = format!(
        "{}{{\"reason\": \"build-finished\", \"success\": true}}\n",
        artifact_line("kestrike-0123")
    );
    let mut identity = Object::new();
    identity.insert("revision", Value::String(Text::from("r")));
    identity.insert("sha256", Value::String(Text::from(digest(&bytes).as_str())));
    let mut declaration = Object::new();
    declaration.insert("sites", Value::Array(array(credited.get("sites")).to_vec()));
    let files = [
        ("build.json", text(&build)),
        ("kestrike-0123", hex_entry(&image)),
        ("pins.txt", text(PINS)),
        ("identity.json", text(&json::line(&Value::Object(identity)))),
        ("copy", stand_in("copy")),
        ("decl.json", text(&json::line(&Value::Object(declaration)))),
    ];
    let scan_words = [
        "scan",
        "--executable",
        "kestrike-0123",
        "--output",
        "report.json",
        "--demangler",
        "./copy",
        "--identity",
        "identity.json",
        "--extents",
        "extents.json",
    ];
    let declared = [&scan_words[..], &["--declaration", "decl.json"]].concat();
    let mut cases = vec![
        plain("lane limits", "lane", &["limits"], &[]),
        plain(
            "lane select",
            "lane",
            &["select", "--cargo-json", "build.json"],
            &files,
        ),
        plain("lane identity", "lane", &IDENTITY, &files),
        plain(
            "lane scan, the committed declaration",
            "lane",
            &scan_words,
            &files,
        ),
        plain(
            "lane scan, the image's own declaration",
            "lane",
            &declared,
            &files,
        ),
    ];
    for case in &mut cases {
        case.env = lane_env();
        case.repository = true;
    }
    cases
}

fn source(name: &str) -> &'static str {
    if name.starts_with("T:") {
        "self-test"
    } else {
        "generated"
    }
}

fn corpus(rules: &Object, identity: &Object) -> Vec<Case> {
    let images = array(rules.get("images"));
    let credited = object(images.first());
    let good = string(credited.get("image"));
    let sites = Value::Array(array(credited.get("sites")).to_vec());
    let mut cases = Vec::new();
    for row in images {
        let row = object(Some(row));
        let name = string(row.get("name"));
        let image = string(row.get("image"));
        let row_sites = Value::Array(array(row.get("sites")).to_vec());
        cases.push(scan(
            &format!("image {name}"),
            source(&name),
            Some(&image),
            &row_sites,
            "copy",
            &[],
            &[],
            None,
        ));
    }
    for row in array(rules.get("declarations")) {
        let row = object(Some(row));
        let name = string(row.get("name"));
        let label = if row.get("suffix").is_some() {
            format!("declaration {name}, read as decl.json")
        } else {
            format!("declaration {name}")
        };
        let mut case = scan(
            &label,
            source(&name),
            Some(&good),
            &sites,
            "copy",
            &[],
            &[],
            None,
        );
        match (row.get("bytes"), row.get("text"), row.get("directory")) {
            (Some(_), _, _) => case
                .files
                .insert("decl.json", hex_entry(&string(row.get("bytes")))),
            (None, Some(Value::String(_)), _) => case
                .files
                .insert("decl.json", text(&string(row.get("text")))),
            (None, _, Some(Value::Bool(true))) => case.files.insert("decl.json", folder()),
            _ => {
                case.files.remove("decl.json");
            }
        }
        cases.push(case);
    }
    cases.extend(lane(credited));
    for row in array(identity.get("rows")) {
        let row = object(Some(row));
        let Some(lines) = array(row.get("lines"))
            .iter()
            .map(|line| match line {
                Value::String(line) => line.to_str().map(|line| format!("{line}\n")),
                _ => None,
            })
            .collect::<Option<String>>()
        else {
            continue;
        };
        let name = format!(
            "{} lines of {}",
            string(row.get("op")),
            string(row.get("name"))
        );
        if string(row.get("op")) != "identity" {
            cases.push(plain(
                &name,
                "generated",
                &["select", "--cargo-json", "build.json"],
                &[("build.json", text(&lines))],
            ));
            continue;
        }
        let pins: String = array(row.get("pins"))
            .iter()
            .map(|pin| format!("{}\n", string(Some(pin))))
            .collect();
        let env = object(row.get("env"))
            .iter()
            .filter(|(key, _)| key.to_str() != Some("PATH"))
            .filter_map(|(key, value)| {
                Some((
                    key.to_str()?.to_owned(),
                    match value {
                        Value::String(value) => value.to_str()?.to_owned(),
                        _ => return None,
                    },
                ))
            })
            .collect();
        let features = string(row.get("features"));
        let mut items = IDENTITY.to_vec();
        items[4] = &features;
        cases.push(identity_case(
            &name,
            &items,
            &[("build.json", text(&lines)), ("pins.txt", text(&pins))],
            env,
        ));
    }
    cases.extend(refusals(&good, &sites));
    for case in &mut cases {
        if case.difference.is_none() {
            case.difference = stated(&case.name);
        }
    }
    let launched: Vec<Case> = LAUNCHED
        .iter()
        .map(|name| {
            let mut case = cases
                .iter()
                .find(|case| case.name == *name)
                .unwrap_or_else(|| panic!("the corpus holds {name}"))
                .clone();
            case.name = format!("launcher {name}");
            case.source = "launcher";
            case
        })
        .collect();
    cases.extend(launched);
    cases
}

/// The cases `command_replay.rs` starts through `scripts/tool.sh`: a passing and a refusing one for
/// each command the lane starts.
const LAUNCHED: [&str; 8] = [
    "lane limits",
    "limits with a word",
    "lane select",
    "select none",
    "lane identity",
    "identity with no LTO",
    "lane scan, the image's own declaration",
    "declaration refused",
];

/// The rows of `rules_recorded.json` and `identity_recorded.json` whose standard error the script
/// writes in the interpreter's words or as a traceback, each with the stated difference it falls under.
fn stated(name: &str) -> Option<(&'static str, &'static [&'static str])> {
    const WORDED: [&str; 14] = [
        "no file",
        "an empty file",
        "no JSON",
        "a byte-order mark",
        "JSON with trailing text",
        "a list",
        "a text",
        "null",
        "a number",
        "true",
        "an object without sites",
        "an integer of 5000 digits",
        "no UTF-8",
        "a directory",
    ];
    const RAISED: [&str; 6] = [
        "an order of a list",
        "an order of an object",
        "an order of a list ahead of a site with no symbol",
        "nesting of 2000 levels",
        "a repeated symbol ahead of an order of a list",
        "a repeated site name ahead of an order of an object",
    ];
    const FAULTED: [&str; 10] = [
        "artifact lines of fault after two matches",
        "select lines of fault after two matches",
        "artifact lines of message",
        "artifact lines of profile",
        "artifact lines of target",
        "artifact lines of executable",
        "artifact lines of depth",
        "artifact lines of non-container 2",
        "artifact lines of non-container False",
        "artifact lines of non-container None",
    ];
    let declared = name.strip_prefix("declaration ");
    if declared.is_some_and(|rest| WORDED.contains(&rest)) {
        Some((WORDING, &["stderr"]))
    } else if declared.is_some_and(|rest| RAISED.contains(&rest)) || FAULTED.contains(&name) {
        Some((TRACEBACK, &["stderr"]))
    } else {
        None
    }
}

fn refusals(good: &str, sites: &Value) -> Vec<Case> {
    let generated = "generated";
    let mut cases = Vec::new();
    for demangler in [
        "suffix",
        "hash",
        "both",
        "drop",
        "exit1",
        "crlf",
        "noversion",
        "errversion",
        "absent",
    ] {
        cases.push(scan(
            &format!("demangler {demangler}"),
            generated,
            Some(good),
            sites,
            demangler,
            &[],
            &[],
            None,
        ));
    }
    cases.push(scan(
        "demangler killed",
        generated,
        Some(good),
        sites,
        "killed",
        &[],
        &[],
        Some((
            "a death by signal reads `died with signal N.` (stated difference 3)",
            &[],
        )),
    ));
    cases.push(scan(
        "demangler badutf8",
        generated,
        Some(good),
        sites,
        "badutf8",
        &[],
        &[],
        Some((WORDING, &["stderr"])),
    ));
    let mut empty = scan(
        "demangler empty",
        generated,
        Some(good),
        sites,
        "copy",
        &[],
        &[],
        Some((TRACEBACK, &["stderr"])),
    );
    empty.words[8] = " ".to_owned();
    cases.push(empty);
    cases.push(scan(
        "unreadable executable",
        generated,
        None,
        sites,
        "copy",
        &[],
        &[],
        None,
    ));
    let bytes = super::replay::entry_bytes(Some(&hex_entry(good)));
    let same = format!("{{\"sha256\": \"{}\"}}", digest(&bytes));
    let other = format!("{{\"sha256\": \"{}\"}}", "0".repeat(64));
    for (label, identity) in [
        ("identity other digest", other.as_str()),
        ("identity same digest", same.as_str()),
        ("identity no sha256", "{\"executable\": \"x\"}"),
        ("identity a list", "[1, 2]"),
        ("identity int digest", "{\"sha256\": 5}"),
        ("identity null", "null"),
    ] {
        cases.push(scan(
            label,
            generated,
            Some(good),
            sites,
            "copy",
            &["--identity", "id.json"],
            &[("id.json", text(identity))],
            None,
        ));
    }
    cases.push(scan(
        "identity not json",
        generated,
        Some(good),
        sites,
        "copy",
        &["--identity", "id.json"],
        &[("id.json", text("{"))],
        Some((WORDING, &["stderr"])),
    ));
    cases.push(scan(
        "identity absent",
        generated,
        Some(good),
        sites,
        "copy",
        &["--identity", "nothere.json"],
        &[],
        None,
    ));
    cases.push(scan(
        "identity empty argument",
        generated,
        Some(good),
        sites,
        "copy",
        &["--identity", ""],
        &[],
        None,
    ));
    let refused: Value =
        json::parse(r#"[{"site": "a", "symbol": "s", "order": "seqcst"}]"#).expect("JSON");
    let listed: Value =
        json::parse(r#"[{"site": "a", "symbol": "s", "order": []}]"#).expect("JSON");
    cases.push(scan(
        "declaration refused",
        generated,
        Some(good),
        &refused,
        "copy",
        &[],
        &[],
        None,
    ));
    cases.push(scan(
        "declaration order a list",
        generated,
        Some(good),
        &listed,
        "copy",
        &[],
        &[],
        Some((TRACEBACK, &["stderr"])),
    ));
    let mut absent = scan(
        "declaration absent",
        generated,
        Some(good),
        sites,
        "copy",
        &[],
        &[],
        Some((WORDING, &["stderr"])),
    );
    absent.words[6] = "none.json".to_owned();
    cases.push(absent);
    let targets = [
        ("target", text("kept\n")),
        ("real", folder()),
        ("linked", link("real")),
        ("target-link", link("target")),
    ];
    for (label, output, extents) in [
        ("report a link", "target-link", "e.json"),
        ("extents a link", "r.json", "target-link"),
        ("report under a linked directory", "linked/r.json", "e.json"),
        ("report a directory", "real", "e.json"),
        ("report with a dot-dot step", "real/../r.json", "e.json"),
    ] {
        let mut case = scan(
            &format!("write {label}"),
            generated,
            Some(good),
            sites,
            "copy",
            &[],
            &targets,
            None,
        );
        case.words[4] = output.to_owned();
        case.words[10] = extents.to_owned();
        cases.push(case);
    }
    for (label, items) in [
        ("no command", &[][..]),
        ("an unknown command", &["bogus"][..]),
        ("scan with no option", &["scan"][..]),
        ("help", &["-h"][..]),
    ] {
        let mut case = plain(label, generated, items, &[]);
        let stream: &'static [&'static str] = if label == "help" {
            &["stdout"]
        } else {
            &["stderr"]
        };
        case.difference = Some((USAGE, stream));
        cases.push(case);
    }
    cases.push(plain(
        "an option prefix",
        generated,
        &["select", "--cargo=b.json"],
        &[("b.json", text("not json\n"))],
    ));
    let one = format!("x\n{}", artifact_line("kestrike-1"));
    cases.push(plain(
        "select one",
        generated,
        &["select", "--cargo-json", "b.json"],
        &[("b.json", text(&one)), ("kestrike-1", text(""))],
    ));
    cases.push(plain(
        "select none",
        generated,
        &["select", "--cargo-json", "b.json"],
        &[("b.json", text("not json\r\n"))],
    ));
    cases.push(plain(
        "select absent",
        generated,
        &["select", "--cargo-json", "none.json"],
        &[],
    ));
    let mut bad = vec![0xffu8];
    bad.extend(artifact_line("kestrike-1").bytes());
    cases.push(plain(
        "select a byte that is no UTF-8",
        generated,
        &["select", "--cargo-json", "b.json"],
        &[("b.json", entry(&bad)), ("kestrike-1", text(""))],
    ));
    let files = [
        (
            "build.json",
            text(&format!("not json\n{}", artifact_line("kestrike-1"))),
        ),
        ("kestrike-1", text("")),
        ("pins.txt", text(PINS)),
    ];
    let env = lane_env();
    cases.push(identity_case("identity", &IDENTITY, &files, env.clone()));
    cases.push(identity_case(
        "identity with no LTO",
        &IDENTITY,
        &files,
        env.iter()
            .filter(|(key, _)| key != "CARGO_PROFILE_DEV_LTO")
            .cloned()
            .collect(),
    ));
    let mut no_features = IDENTITY.to_vec();
    no_features[4] = "";
    cases.push(identity_case(
        "identity with no features",
        &no_features,
        &files,
        env.clone(),
    ));
    let mut pins = identity_case(
        "identity pins that are no UTF-8",
        &IDENTITY,
        &files,
        env.clone(),
    );
    pins.files.insert("pins.txt", entry(b"\xff\n"));
    pins.difference = Some((WORDING, &["stderr"]));
    cases.push(pins);
    let mut linked = IDENTITY.to_vec();
    linked[8] = "target-link";
    cases.push(identity_case(
        "identity output a link",
        &linked,
        &[&files[..], &targets[..]].concat(),
        env.clone(),
    ));
    let mut unborn = identity_case("identity with no revision", &IDENTITY, &files, env);
    unborn.repository = false;
    cases.push(unborn);
    cases.push(plain("limits", generated, &["limits"], &[]));
    let mut worded = plain("limits with a word", generated, &["limits", "extra"], &[]);
    worded.difference = Some((USAGE, &["stderr"]));
    cases.push(worded);
    cases
}

fn shown(base: &str, path: &str) -> Vec<u8> {
    let mut command = Command::new("/usr/bin/git");
    command
        .args(["--no-replace-objects", "-C"])
        .arg(tree())
        .arg("show")
        .arg(format!("{base}:{path}"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null());
    let output = bounded(command, WITHIN);
    assert!(
        output.status.success(),
        "git show {base}:{path}: {output:?}"
    );
    output.stdout
}

fn parsed(bytes: &[u8]) -> Object {
    match json::parse(std::str::from_utf8(bytes).expect("a recorded document is UTF-8")) {
        Ok(Value::Object(document)) => document,
        other => panic!("a recorded document is an object, not {other:?}"),
    }
}

fn listed(items: &[String]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(Text::from(item.as_str())))
            .collect(),
    )
}

fn recorded_case(case: &Case, top_files: &Object) -> Value {
    let mut row = Object::new();
    row.insert("name", Value::String(Text::from(case.name.as_str())));
    row.insert("source", Value::String(Text::from(case.source)));
    row.insert("words", listed(&case.words));
    let mut env = Object::new();
    for (name, value) in &case.env {
        env.insert(name.as_str(), Value::String(Text::from(value.as_str())));
    }
    row.insert("env", Value::Object(env));
    row.insert("repository", Value::Bool(case.repository));
    row.insert("files", Value::Object(case.files.clone()));
    let laid = laid(&row, top_files);
    let mut command = Command::new("python3");
    command
        .arg("-B")
        .arg(laid.top.join(SCRIPT))
        .args(&case.words)
        .env_clear()
        .envs(shared(&laid.case))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .envs(
            case.env
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value))),
        )
        .current_dir(&laid.work)
        .stdin(Stdio::null());
    let output = bounded(command, WITHIN);
    let after = super::replay::changed(snapshot(&laid.work), &case.files);
    let _ = fs::remove_dir_all(&laid.case);
    row.insert("stdout", entry(&marked_stream(&output.stdout, &laid.case)));
    row.insert("stderr", entry(&marked_stream(&output.stderr, &laid.case)));
    let code = output
        .status
        .code()
        .unwrap_or_else(|| panic!("{}: the script ended by a signal", case.name));
    row.insert(
        "exit",
        Value::Integer(Integer::from(
            u64::try_from(code).expect("an exit is not negative"),
        )),
    );
    row.insert("after", Value::Object(after));
    if let Some((stated, outputs)) = case.difference {
        let mut difference = Object::new();
        difference.insert("stated", Value::String(Text::from(stated)));
        if case.name == "demangler killed" {
            let pair = ["died with <Signals.SIGKILL: 9>.", "died with signal 9."];
            let pair = Value::Array(
                pair.iter()
                    .map(|word| Value::String(Text::from(*word)))
                    .collect(),
            );
            difference.insert("words", Value::Array(vec![pair]));
        }
        difference.insert(
            "outputs",
            Value::Array(
                outputs
                    .iter()
                    .map(|name| Value::String(Text::from(*name)))
                    .collect(),
            ),
        );
        row.insert("difference", Value::Object(difference));
    }
    Value::Object(row)
}

fn record(base: &str) {
    let rules = parsed(&shown(
        base,
        "crates/kestrike-tools/src/scan_barriers/rules_recorded.json",
    ));
    let identity = parsed(&shown(
        base,
        "crates/kestrike-tools/src/scan_barriers/identity_recorded.json",
    ));
    let cases = corpus(&rules, &identity);
    let mut script_top = Object::new();
    let mut tool_top = Object::new();
    for path in TOP {
        let bytes = shown(base, path);
        script_top.insert(path, entry(&bytes));
        if path.starts_with("verification/") {
            tool_top.insert(path, entry(&bytes));
        }
    }
    let script = shown(base, SCRIPT);
    let mut version = Command::new("python3");
    version
        .arg("--version")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null());
    let version = bounded(version, WITHIN);
    let mut sources = Object::new();
    for name in ["self-test", "lane", "generated", "launcher"] {
        let count = cases.iter().filter(|case| case.source == name).count();
        sources.insert(
            name,
            Value::Integer(Integer::from(u64::try_from(count).expect("a count fits"))),
        );
    }
    let mut recorded = Object::new();
    recorded.insert("base", Value::String(Text::from(base)));
    recorded.insert(
        "script",
        Value::String(Text::from(blob_id::<Sha1>(&script).to_string().as_str())),
    );
    recorded.insert("python", entry(&version.stdout));
    recorded.insert("sources", Value::Object(sources));
    let rows: Vec<Value> = cases
        .iter()
        .map(|case| recorded_case(case, &script_top))
        .collect();
    let mut document = Object::new();
    document.insert("recorded", Value::Object(recorded));
    document.insert("top", Value::Object(tool_top));
    document.insert("cases", Value::Array(rows));
    publish(
        &tree().join("crates/kestrike-tools").join(RECORDED),
        &json::indented_in_order(&Value::Object(document)),
    );
}

fn publish(path: &Path, text: &str) {
    let beside: PathBuf = path.with_extension("json.new");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&beside)
        .unwrap_or_else(|error| panic!("{}: {error}", beside.display()));
    file.write_all(text.as_bytes())
        .expect("the record is written");
    file.write_all(b"\n").expect("the record is written");
    file.sync_all().expect("the record is synced");
    fs::rename(&beside, path).expect("the record is published");
}

#[test]
fn the_record_names_the_blob_of_the_script_and_records_again_where_a_base_is_named() {
    if let Some(base) = std::env::var_os(BASE) {
        record(base.to_str().expect("the base names a commit in UTF-8"));
        return;
    }
    let recorded = object(document().get("recorded"));
    match fs::read(tree().join(SCRIPT)) {
        Ok(bytes) => assert_eq!(
            blob_id::<Sha1>(&bytes).to_string(),
            string(recorded.get("script"))
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("{SCRIPT}: {error}"),
    }
}
