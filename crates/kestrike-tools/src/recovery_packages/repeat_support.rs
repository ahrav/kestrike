//! The run builder writes one repeat's receipt and its two raw artifacts into a directory. The
//! stand-in lane uses the format [`crate::hit_gate::Lane`] accepts. The table lists 40 rows whose
//! repeats the admission refuses, each named by its recorded row.
//!
//! The builder writes the receipt as [`json::line`] writes it, so its bytes and digest match the
//! recorded document's. The script recorded `admit_recorded.json` under Python 3.9.25. Its sentences
//! and records use `{dir}` for the scratch directory.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::test_support::{detail, retained};
use crate::hardware_lane::artifact_name;
use crate::hit_gate::test_support::document;
use crate::json::{self, Integer, Object, Value};
use crate::text::{Text, strip_str};

pub(crate) const REVISION: &str = "cccccccccccccccccccccccccccccccccccccccc";
pub(crate) const MAPPINGS: &str =
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub(crate) const SUMMARY: &str =
    "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.00s";

pub(crate) static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("admit_recorded.json")).expect("the recorded document is JSON")
});

pub(crate) static MANIFEST: LazyLock<Value> = LazyLock::new(document);

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("the value holds {key}")),
        other => panic!("{key} is read from an object, not {other:?}"),
    }
}

pub(crate) fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the value is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

/// The recorded row `name`: its outcome under `refused`, `fault`, `admitted` or `value`.
pub(crate) fn row(name: &str) -> &'static Value {
    member(member(&RECORDED, "rows"), name)
}

pub(crate) fn campaign(package: &str) -> &'static str {
    text(member(member(&RECORDED, "campaigns"), package))
}

pub(crate) fn run_id(package: &str) -> String {
    format!("{}-{package}-r1", campaign(package))
}

pub(crate) fn package(document: &Value, name: &str) -> Object {
    match member(member(member(document, "packages"), "packages"), name) {
        Value::Object(package) => package.clone(),
        other => panic!("package {name} is an object, not {other:?}"),
    }
}

/// The first case of `package`'s role in `document`.
pub(crate) fn case(document: &Value, package: &Object) -> Object {
    let field = |key: &str| {
        text(
            package
                .get(key)
                .expect("the package names its profile and role"),
        )
    };
    let profile = member(member(document, "profiles"), field("profile"));
    let cases = member(member(member(profile, "roles"), field("role")), "cases");
    match cases {
        Value::Array(cases) => match &cases[0] {
            Value::Object(case) => case.clone(),
            other => panic!("a case is an object, not {other:?}"),
        },
        other => panic!("cases are a list, not {other:?}"),
    }
}

pub(crate) fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

pub(crate) fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// The detail of the line `name` before a run identity replaces `{run}`: the injection's line under its
/// label, and the retained line with the restart authority and fenced coverage.
pub(crate) fn base(name: &str) -> String {
    match name {
        "retained" => retained("{run}"),
        name => detail(name),
    }
}

pub(crate) type Edit = fn(&mut Object);

pub(crate) struct Run {
    pub(crate) package: &'static str,
    pub(crate) lines: Vec<(&'static str, Option<String>)>,
    pub(crate) credited: bool,
    pub(crate) episode: Option<&'static str>,
    pub(crate) raw: Option<String>,
    pub(crate) order: Option<Vec<&'static str>>,
    pub(crate) edit: Option<Edit>,
    pub(crate) stdout_extra: String,
    pub(crate) document: Option<Value>,
}

impl Run {
    pub(crate) fn new(package: &'static str) -> Self {
        Self {
            package,
            lines: Vec::new(),
            credited: true,
            episode: None,
            raw: None,
            order: None,
            edit: None,
            stdout_extra: String::new(),
            document: None,
        }
    }

    pub(crate) fn line(&mut self, name: &'static str, detail: impl Into<String>) {
        self.lines.push((name, Some(detail.into())));
    }
}

pub(crate) struct Written {
    pub(crate) receipt: PathBuf,
    pub(crate) stdout: PathBuf,
    pub(crate) stderr: PathBuf,
}

pub(crate) fn entry(section: &mut Object) -> &mut Object {
    match section.get_mut("cases") {
        Some(Value::Array(cases)) => match cases.first_mut() {
            Some(Value::Object(entry)) => entry,
            other => panic!("the first case is an object, not {other:?}"),
        },
        other => panic!("cases are a list, not {other:?}"),
    }
}

pub(crate) fn count(output: &str, witness: &str) -> usize {
    output.matches(witness).count()
}

pub(crate) fn create(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(bytes)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(crate) fn rewrite(path: &Path, bytes: &[u8]) {
    std::fs::remove_file(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    create(path, bytes);
}

fn printed(run: &Run, injection: &str, id: &str) -> Vec<(String, String)> {
    let mut printed: Vec<(String, Option<String>)> =
        [injection, "persisted", "retained", "residual"]
            .iter()
            .map(|name| ((*name).to_owned(), Some(base(name))))
            .collect();
    for (name, detail) in &run.lines {
        match printed.iter_mut().find(|(printed, _)| printed == name) {
            Some((_, slot)) => slot.clone_from(detail),
            None => printed.push(((*name).to_owned(), detail.clone())),
        }
    }
    printed
        .into_iter()
        .filter_map(|(name, detail)| Some((name, detail?.replace("{run}", id))))
        .collect()
}

/// `write_run` writes `receipt.json` and the two raw artifacts of repeat `repeat` of `run.package`
/// under `campaign` into `directory`, each by an exclusive create. The run identity ends in
/// `-r<repeat>`. The caller must supply a separate `directory` for each repeat to avoid a
/// `receipt.json` collision.
pub(crate) fn write_run(directory: &Path, campaign: &str, repeat: u64, run: &Run) -> Written {
    let document = run.document.as_ref().unwrap_or(&MANIFEST);
    let spec = package(document, run.package);
    let field = |key: &str| spec.get(key).cloned().expect("the package names its key");
    let case = case(document, &spec);
    let id = format!("{campaign}-{}-r{repeat}", run.package);
    let injection = match text(&field("injection")) {
        "controller-disable" => "controller-reset",
        _ => "process-kill",
    };
    let printed = printed(run, injection, &id);
    let observed = printed
        .iter()
        .zip(2_u64..)
        .map(|((name, detail), ordinal)| {
            object([
                ("kind", string("observed")),
                ("name", string(name)),
                ("detail", string(detail)),
                ("ordinal", Value::Integer(Integer::from(ordinal))),
            ])
        })
        .collect();
    let case_id = text(&field("case")).to_owned();
    let stdout = format!(
        "running 1 test\ntest {case_id} ... ok\n\n{SUMMARY}\n{}",
        run.stdout_extra
    );
    let stderr = run.raw.clone().unwrap_or_else(|| {
        let names: Vec<&str> = match &run.order {
            Some(order) => order.clone(),
            None => printed.iter().map(|(name, _)| name.as_str()).collect(),
        };
        names
            .iter()
            .map(|name| {
                let (_, detail) = printed
                    .iter()
                    .find(|(printed, _)| printed == name)
                    .expect("an ordered name is printed");
                format!("observe: {name} {detail}\n")
            })
            .collect()
    });
    let output = format!("{}\n{}", strip_str(&stdout), strip_str(&stderr));
    let mut counts = Object::new();
    if let Some(Value::Array(witnesses)) = case.get("witnesses") {
        for witness in witnesses {
            let witness = text(witness);
            counts.insert(
                witness,
                Value::Integer(Integer::from(count(&output, witness))),
            );
        }
    }
    let start = object([
        ("kind", string("start")),
        ("episode", string(&id)),
        ("ordinal", Value::Integer(Integer::from(1_u64))),
        ("profile", field("profile")),
        ("role", field("role")),
        ("case", field("case")),
    ]);
    let entry = object([
        ("id", field("case")),
        ("observed", Value::Array(observed)),
        ("start", start),
        (
            "mappings",
            object([("volume", string("vol-1")), ("sha256", string(MAPPINGS))]),
        ),
        ("mappings_after", string(MAPPINGS)),
        ("summary", Value::Array(vec![string(SUMMARY)])),
        (
            "restoration",
            case.get("restoration").cloned().unwrap_or(Value::Null),
        ),
        ("witness_counts", Value::Object(counts)),
    ]);
    let Value::Object(mut section) = object([
        ("profile", field("profile")),
        ("role", field("role")),
        ("episode", string(run.episode.unwrap_or(&id))),
        ("revision", string(REVISION)),
        ("credited", Value::Bool(run.credited)),
        ("host", object([("instance", string("i-1"))])),
        ("platform", object([("row", string("x86_64-nitro-ebs"))])),
        (
            "toolchain",
            object([("rustc", string("1")), ("cargo", string("1"))]),
        ),
        ("dependencies", Value::Array(vec![string("a 1")])),
        ("build_environment", object([])),
        ("cases", Value::Array(vec![entry])),
    ]) else {
        unreachable!("object builds an object");
    };
    if let Some(edit) = run.edit {
        edit(&mut section);
    }
    let receipt = object([
        (
            "envelope",
            object([
                ("version", Value::Integer(Integer::from(1_u64))),
                ("section", string("hardware")),
            ]),
        ),
        ("hardware", Value::Object(section)),
    ]);
    let stem = artifact_name(&Text::from(case_id.as_str()));
    let stem = stem.to_str().expect("a case ID of the manifest is UTF-8");
    assert!(
        matches!(
            Path::new(stem).components().collect::<Vec<_>>()[..],
            [std::path::Component::Normal(_)]
        ),
        "the artifact name {stem:?} is one name inside the scratch directory"
    );
    let written = Written {
        receipt: directory.join("receipt.json"),
        stdout: directory.join(format!("{stem}.stdout")),
        stderr: directory.join(format!("{stem}.stderr")),
    };
    create(&written.receipt, json::line(&receipt).as_bytes());
    create(&written.stdout, stdout.as_bytes());
    create(&written.stderr, stderr.as_bytes());
    written
}

pub(crate) fn stand_in(
    _: &Value,
    _: &Text,
    _: &Value,
    receipts: &[Value],
    _: &Text,
    revision: &Text,
) -> Result<Vec<Text>, Text> {
    let section = match receipts.first() {
        Some(Value::Object(receipt)) => receipt.get("hardware"),
        _ => None,
    };
    let Some(Value::Object(section)) = section else {
        return Err(Text::from("the receipt holds no hardware section"));
    };
    let named = section.get("revision").unwrap_or(&Value::Null);
    if !crate::python::equal(named, &Value::String(revision.clone())) {
        return Ok(vec![crate::text::text!(
            "the receipts name revision ",
            crate::python::str_of(named),
            ", not ",
            revision
        )]);
    }
    if !crate::python::truthy(section.get("credited").unwrap_or(&Value::Null)) {
        return Ok(vec![Text::from(
            "platform row unsupported: x86_64-nitro-ebs",
        )]);
    }
    Ok(Vec::new())
}

pub(crate) struct Row {
    pub(crate) name: &'static str,
    pub(crate) package: &'static str,
    pub(crate) build: fn(&mut Run),
    pub(crate) after: fn(&Written),
}

fn nothing(_: &Written) {}

fn row_of(name: &'static str, build: fn(&mut Run)) -> Row {
    Row {
        name,
        package: "CR-1",
        build,
        after: nothing,
    }
}

fn set(section: &mut Object, key: &str, value: Value) {
    entry(section).insert(key, value);
}

pub(crate) fn start(section: &mut Object, key: &str, value: Value) {
    match entry(section).get_mut("start") {
        Some(Value::Object(start)) => start.insert(key, value),
        other => panic!("the start event is an object, not {other:?}"),
    }
}

pub(crate) fn mappings(section: &mut Object) -> &mut Object {
    match entry(section).get_mut("mappings") {
        Some(Value::Object(mappings)) => mappings,
        other => panic!("the mappings are an object, not {other:?}"),
    }
}

fn retained_run() -> String {
    base("retained").replace("{run}", &run_id("CR-1"))
}

fn observe(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .map(|(name, detail)| format!("observe: {name} {detail}\n"))
        .collect()
}

fn without_retained() -> String {
    observe(&[
        ("controller-reset", base("controller-reset")),
        ("persisted", base("persisted")),
        ("residual", base("residual")),
    ])
}

fn one() -> [(&'static str, String); 4] {
    [
        (
            "controller-reset",
            base("controller-reset").replace("entries 24", "entries 2"),
        ),
        (
            "retained",
            retained_run()
                .replace("S 23/23 bytes 1012", "S 1/1 bytes 44")
                .replace(
                    "eligible-bytes 1012 unaffected-bytes 1012",
                    "eligible-bytes 44 unaffected-bytes 44",
                )
                .replace("omitted 1 installed 23", "omitted 1 installed 1"),
        ),
        ("residual", base("residual")),
        (
            "persisted",
            base("persisted").replace("entries 24 installed 23", "entries 2 installed 1"),
        ),
    ]
}

fn table_of_lines() -> Vec<Row> {
    vec![
        row_of("no residual line", |run| run.lines.push(("residual", None))),
        row_of("a line off its shape", |run| {
            run.line("residual", "filling 0")
        }),
        row_of("a register past 32 bits", |run| {
            run.line(
                "controller-reset",
                base("controller-reset").replace("0x460000", "0x100000000"),
            );
        }),
        row_of("a register of 4000 hex digits", |run| {
            let digits = format!("0x{}", "f".repeat(4000));
            run.line(
                "controller-reset",
                base("controller-reset").replace("0x460000", &digits),
            );
        }),
        row_of("a non-ASCII digit", |run| {
            run.line(
                "residual",
                base("residual").replace("filling +0", "filling +\u{661}"),
            );
        }),
        row_of("a line the raw artifact lacks", |run| {
            run.raw = Some("observe: unrelated\n".to_owned());
        }),
        row_of("two residual lines in raw stderr", |run| {
            let extra = observe(&[("retained", retained_run()), ("residual", base("residual"))]);
            run.raw = Some(without_retained() + &extra);
        }),
        row_of("a raw line other than the receipt's", |run| {
            let other = retained_run().replace("wrong 0", "wrong 9");
            run.raw = Some(without_retained() + &observe(&[("retained", other)]));
        }),
        row_of("a whole-S witness only inside another line", |run| {
            let one = one();
            for (name, detail) in &one {
                run.line(name, detail.clone());
            }
            run.raw = Some(observe(&one) + "expected observe: retained S 23/23 members\n");
        }),
        row_of("another lane episode", |run| run.episode = Some("other")),
        row_of("a retained line of another episode", |run| {
            run.line("retained", base("retained").replace("{run}", "other"));
        }),
        row_of("an uncredited lane receipt", |run| run.credited = false),
    ]
}

fn table_of_entries() -> Vec<Row> {
    vec![
        row_of("no observer log", |run| {
            run.edit = Some(|section| set(section, "start", Value::Null));
        }),
        row_of("a start past the first event", |run| {
            run.edit =
                Some(|section| start(section, "ordinal", Value::Integer(Integer::from(3_u64))));
        }),
        row_of("a mappings file changed during the case", |run| {
            run.edit = Some(|section| set(section, "mappings_after", string(&"b".repeat(64))));
        }),
        row_of("a mappings file unreadable at the end", |run| {
            run.edit = Some(|section| set(section, "mappings_after", Value::Null));
        }),
        row_of("no host instance", |run| {
            run.edit = Some(|section| section.insert("host", object([])));
        }),
        row_of("no bound volume", |run| {
            run.edit = Some(|section| {
                mappings(section).remove("volume");
            });
        }),
        row_of("a summary the raw artifacts lack", |run| {
            run.edit = Some(|section| {
                let summary = Value::Array(vec![string("test result: ok. 2 passed;")]);
                set(section, "summary", summary);
            });
        }),
        Row {
            after: |written| remove(&written.stdout),
            ..row_of("no stdout artifact", |_| {})
        },
        Row {
            after: |written| remove(&written.stderr),
            ..row_of("no stderr artifact", |_| {})
        },
        row_of("a witness line on stdout", |run| {
            run.stdout_extra = format!("observe: residual {}\n", base("residual"));
        }),
    ]
}

fn remove(path: &Path) {
    std::fs::remove_file(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn table_of_bindings() -> Vec<Row> {
    vec![
        row_of("a boolean start ordinal", |run| {
            run.edit = Some(|section| start(section, "ordinal", Value::Bool(true)));
        }),
        row_of("a float start ordinal", |run| {
            run.edit = Some(|section| start(section, "ordinal", Value::Float(1.0)));
        }),
        row_of("a ready event as the start", |run| {
            run.edit = Some(|section| start(section, "kind", string("ready")));
        }),
        row_of("a start of another episode", |run| {
            run.edit = Some(|section| start(section, "episode", string("other")));
        }),
        row_of("a start of another profile", |run| {
            run.edit = Some(|section| start(section, "profile", string("fis-read")));
        }),
        row_of("a start of another case", |run| {
            run.edit = Some(|section| start(section, "case", string("storage::other")));
        }),
        row_of("no mappings digest", |run| {
            run.edit = Some(|section| {
                mappings(section).remove("sha256");
            });
        }),
        row_of("a witness count off the raw artifacts", |run| {
            run.edit = Some(|section| match entry(section).get_mut("witness_counts") {
                Some(Value::Object(counts)) => {
                    counts.insert("observe: residual ", Value::Integer(Integer::from(2_u64)));
                }
                other => panic!("the witness counts are an object, not {other:?}"),
            });
        }),
        row_of("no receipt event for a raw line", |run| {
            run.edit = Some(|section| {
                let entry = entry(section);
                let Some(Value::Array(events)) = entry.get_mut("observed") else {
                    panic!("the observed events are a list");
                };
                events.retain(|event| match event {
                    Value::Object(event) => event.get("name") != Some(&string("residual")),
                    _ => true,
                });
            });
        }),
        row_of("a zero-padded count", |run| {
            run.line(
                "retained",
                base("retained").replace("reserved 41", "reserved 041"),
            );
        }),
        row_of("a slot past 32 bits", |run| {
            run.line(
                "persisted",
                base("persisted").replace("slot 0", "slot 4294967296"),
            );
        }),
        row_of("a residual past i64", |run| {
            run.line(
                "residual",
                base("residual").replace("filling +0", "filling +9223372036854775808"),
            );
        }),
        row_of("a zero-padded register", |run| {
            run.line(
                "controller-reset",
                base("controller-reset").replace("csts 0x0", "csts 0x00"),
            );
        }),
        row_of("damaged units past 32 bits", |run| {
            run.line(
                "retained",
                base("retained").replace(
                    "unaffected-bytes 1012 affected-bytes 0 damaged-units 0",
                    "unaffected-bytes unmeasured affected-bytes unmeasured damaged-units 4294967296",
                ),
            );
        }),
        Row {
            package: "PK-1",
            ..row_of("a pid past 32 bits", |run| {
                run.line(
                    "process-kill",
                    base("process-kill").replace("pid 7 ", "pid 4294967296 "),
                );
            })
        },
        Row {
            package: "PK-1",
            ..row_of("a zero-padded pid", |run| {
                run.line(
                    "process-kill",
                    base("process-kill").replace("pid 7 ", "pid 07 "),
                );
            })
        },
        Row {
            after: |written| {
                let stderr = std::fs::read_to_string(&written.stderr).expect("stderr reads");
                rewrite(&written.stderr, stderr.trim_end_matches('\n').as_bytes());
            },
            ..row_of("a raw retained line without its newline", |run| {
                run.order = Some(vec![
                    "controller-reset",
                    "persisted",
                    "residual",
                    "retained",
                ]);
            })
        },
        Row {
            after: |written| {
                let receipt = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
                let repeated =
                    receipt.replacen("{\"envelope\":", "{\"hardware\": {}, \"envelope\":", 1);
                rewrite(&written.receipt, repeated.as_bytes());
            },
            ..row_of("a receipt with a repeated key", |_| {})
        },
    ]
}

/// The 40 rows whose repeats the admission refuses: 22 that leave a repeat without its lines, its
/// artifacts or its binding, then 18 that each break one binding over the lane. Each row's recorded
/// outcome stands under `table/<name>`.
pub(crate) fn table() -> Vec<Row> {
    let mut rows = table_of_lines();
    rows.extend(table_of_entries());
    rows.extend(table_of_bindings());
    rows
}
