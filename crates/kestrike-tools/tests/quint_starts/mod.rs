#![cfg(target_os = "linux")]
//! Each `<family>_run_recorded.json` holds starts of `quint/check.py` on the cases of allowance,
//! board, capture or claims, recorded at the commit its head names: one start for each case, one that
//! names every case, one for each probe of [`probes::PROBES`], whose report or signal makes the case
//! fail, and for capture, whose mutants declare the length of an earlier trace, one for each probe of
//! [`probes::TRACED`]. A case whose command is `replay` has no start: the rows were recorded before
//! the capture family declared one, and the corpus passes over it. The rows use the `tests/quint_replay/` schema. A case starts
//! `bash scripts/tool.sh quint-check` on the same words in a Git tree of its own, whose launcher
//! execs the `kestrike-tools` binary of this build, and compares the exit code, standard output,
//! standard error and every entry under the output directory with the row.
//!
//! The tree uses the model recorded in the head, so the rows remain valid when the checkout's model
//! changes. [`corpus::checked`] requires the head to name the pinned commit, the family's declared
//! recording blobs and the pinned programs. It requires the model text to match the recorded blob.
//! It checks for one row per family case but a replay, the all-cases run and the probes, in that
//! order, each with
//! the reports of its position.
//!
//! The recordings of `quint/check.py` cover the families outside `born_in_rust.json`. Each family in
//! `born_in_rust.json` has exactly one replay holder: `tests/quint_<family>_cli.rs`. The holder quotes
//! each case name the runner declares for that family, and a `_recorded.json` name in its text fails
//! `each_family_of_the_run_table_has_one_command_level_replay`.

mod corpus;
mod probes;
mod state;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::quint_check::{DISPATCH, RUN_TABLE};

use self::corpus::{
    COMMIT, Corpus, MEMBERS, PROGRAMS, PYTHON, RUNNER, array, checked, member, object, string, text,
};
use self::probes::OK;
use self::state::{Run, State, unescaped, usable};
use crate::pre_push_checks::push::fresh;
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

/// Each family pairs its recorded runs with the case declarations from `src/quint_check/` that
/// constrain their order.
struct Family {
    name: &'static str,
    runs: &'static str,
    declared: &'static str,
    rows: usize,
}

const FAMILIES: [Family; 4] = [
    Family {
        name: "allowance",
        runs: include_str!("allowance_run_recorded.json"),
        declared: include_str!("../../src/quint_check/allowance_recorded.json"),
        rows: 54,
    },
    Family {
        name: "board",
        runs: include_str!("board_run_recorded.json"),
        declared: include_str!("../../src/quint_check/board_recorded.json"),
        rows: 52,
    },
    Family {
        name: "capture",
        runs: include_str!("capture_run_recorded.json"),
        declared: include_str!("../../src/quint_check/capture_recorded.json"),
        rows: 53,
    },
    Family {
        name: "claims",
        runs: include_str!("claims_run_recorded.json"),
        declared: include_str!("../../src/quint_check/claims_recorded.json"),
        rows: 63,
    },
];

/// `replay` starts each row of `corpus`, or the one row labelled `only`, and returns the count of
/// rows it started and compared.
///
/// # Errors
///
/// `replay` returns the first row's label with what differs, and refuses a replay that starts no
/// row.
fn replay(corpus: &Corpus<'_>, state: &State, only: Option<&str>) -> Result<usize, String> {
    let mut executed = 0;
    for row in &corpus.rows {
        if only.is_some_and(|label| label != row.label) {
            continue;
        }
        let compared = state.start(row).and_then(|run| state.compared(row, &run));
        compared.map_err(|error| format!("{}: {error}", row.label))?;
        executed += 1;
    }
    if executed == 0 {
        return Err("the replay executed no row".into());
    }
    Ok(executed)
}

fn named(name: &str) -> &'static Family {
    let found = FAMILIES.iter().find(|family| family.name == name);
    found.unwrap_or_else(|| panic!("{name} is a family of the replay"))
}

fn parsed(family: &Family) -> Value {
    json::parse_unique(family.runs).expect("the document is JSON with no repeated member")
}

fn whole(name: &str) {
    let family = named(name);
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    assert_eq!(
        replay(&corpus, &state, None),
        Ok(family.rows),
        "{}",
        family.name
    );
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_allowance_row() {
    whole("allowance");
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_board_row() {
    whole("board");
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_capture_row() {
    whole("capture");
}

#[test]
fn the_tool_gives_the_script_s_exit_streams_and_files_on_every_claims_row() {
    whole("claims");
}

/// `NAMED` maps families to explicit command-level replay filenames in `tests/`.
const NAMED: [(&str, &str); 6] = [
    ("creation", "quint_last_cli.rs"),
    ("detect", "quint_detect_route_cli.rs"),
    ("route", "quint_detect_route_cli.rs"),
    ("session", "quint_last_cli.rs"),
    ("standbys", "standbys_replay.rs"),
    ("suffix", "quint_suffix.rs"),
];

/// `Born` represents one `families` entry in `born_in_rust.json`, the list of the families outside the
/// Python runner's recordings. `family` and `models` come from the JSON entry. [`DISPATCH`] supplies
/// `names`, the runner's case names of the family; `born_in_rust.json` supplies the `cases` count, which
/// the library's names cases (`src/quint_check/names_tests.rs`) check against the runner.
///
/// Recording comparisons cover families outside `born_in_rust.json`. [`RUN_TABLE`] selects the families
/// `run_case` runs; [`DISPATCH`] defines each family's cases.
/// Each listed family has exactly one command-level replay holder: `tests/quint_<family>_cli.rs`. The
/// holder quotes each of the family's case names, and a `_recorded.json` name in its text fails
/// [`each_family_of_the_run_table_has_one_command_level_replay`]. That test checks source text, and the
/// file's own cases determine which of the family's cases run.
pub(crate) struct Born {
    pub(crate) family: String,
    pub(crate) models: Vec<String>,
    pub(crate) names: Vec<String>,
}

/// `born_in_rust` returns the entries in file order with case names from [`DISPATCH`].
pub(crate) fn born_in_rust() -> Vec<Born> {
    let list = json::parse_unique(include_str!("born_in_rust.json")).expect("the list is JSON");
    let quint = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let cases = DISPATCH.cases(&quint).expect("the runner lists its cases");
    let family = |row: &Value| -> Result<Born, String> {
        let row = object(row)?;
        let family = text(row, "family")?.to_owned();
        let own = cases.iter().map(|case| case.fields());
        let own = own.filter(|fields| fields.family == family);
        let models = array(row, "models")?.iter().map(string);
        Ok(Born {
            names: own.map(|fields| fields.name.clone()).collect(),
            models: models
                .map(|model| model.map(str::to_owned))
                .collect::<Result<_, _>>()?,
            family,
        })
    };
    let families = object(&list).and_then(|list| array(list, "families"));
    let families = families.and_then(|rows| rows.iter().map(family).collect());
    families.unwrap_or_else(|fault| panic!("born_in_rust.json: {fault}"))
}

/// A family of `RUN_TABLE` runs through the native runner alone, so a command-level replay holds
/// it: this module's for a family of [`FAMILIES`], and for each other one exactly one of the run
/// document of a directory `tests/quint_replay*/`, whose cases that directory's module runs, and
/// the family's own test file `tests/quint_<family>_replay.rs` or `tests/quint_<family>_cli.rs`,
/// or the file [`NAMED`] gives it.
///
/// For families outside [`born_in_rust`], each test-file holder must name a `_recorded.json` document.
/// Each family in [`born_in_rust`] uses `tests/quint_<family>_cli.rs` as its holder. This test fails if
/// the holder's source contains `_recorded.json`, and it requires the source to quote each case name
/// the runner declares for the family.
#[test]
fn each_family_of_the_run_table_has_one_command_level_replay() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let file = |path: &Path| match fs::symlink_metadata(path) {
        Ok(entry) => entry.is_file(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let mut replays = Vec::new();
    for entry in fs::read_dir(&tests).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let replay = name == "quint_starts" || name.starts_with("quint_replay");
        if replay && entry.file_type().unwrap().is_dir() {
            replays.push(name);
        }
    }
    replays.sort_unstable();
    assert!(replays.iter().any(|replay| replay == "quint_starts"));
    assert!(replays.len() > 1, "{replays:?}");
    let born = born_in_rust();
    for family in RUN_TABLE {
        let document = format!("{family}_run_recorded.json");
        let mut holders: Vec<String> = replays
            .iter()
            .filter(|replay| file(&tests.join(replay).join(&document)))
            .cloned()
            .collect();
        for form in ["replay", "cli"] {
            let own = format!("quint_{family}_{form}.rs");
            if file(&tests.join(&own)) {
                holders.push(own);
            }
        }
        for (_, own) in NAMED.iter().filter(|(name, _)| name == family) {
            if file(&tests.join(own)) {
                holders.push((*own).into());
            }
        }
        let own = FAMILIES.iter().any(|own| own.name == *family);
        assert_eq!(holders.len(), 1, "{family}: {holders:?}");
        assert_eq!(holders[0] == "quint_starts", own, "{family}: {holders:?}");
        let holder = holders[0].as_str();
        let native = born.iter().find(|listed| listed.family == *family);
        if !holder.ends_with(".rs") {
            assert!(native.is_none(), "{family}: {holder}");
            continue;
        }
        let source = fs::read_to_string(tests.join(holder)).unwrap();
        let names_recording = source.contains("_recorded.json");
        let Some(native) = native else {
            assert!(names_recording, "{family}: {holder} names no recording");
            continue;
        };
        assert_eq!(holder, format!("quint_{family}_cli.rs"));
        assert!(!names_recording, "{family}: {holder} names a recording");
        assert!(!native.names.is_empty(), "{family}");
        for name in &native.names {
            let quoted = format!("\"{name}\"");
            assert!(source.contains(&quoted), "{family}: {holder} lacks {name}");
        }
    }
    for listed in &born {
        assert!(
            RUN_TABLE.contains(&listed.family.as_str()),
            "{}",
            listed.family
        );
    }
    for family in &FAMILIES {
        assert!(RUN_TABLE.contains(&family.name), "{}", family.name);
    }
}

/// `changed` is `document` with `change` applied to its head and its rows.
fn changed(document: &Value, change: impl FnOnce(&mut Object, &mut Vec<Value>)) -> Value {
    let Value::Object(mut document) = document.clone() else {
        panic!("the document is an object");
    };
    let (Some(Value::Object(mut head)), Some(Value::Array(mut rows))) =
        (document.remove("recorded"), document.remove("rows"))
    else {
        panic!("the document holds a head and rows");
    };
    change(&mut head, &mut rows);
    document.insert("recorded", Value::Object(head));
    document.insert("rows", Value::Array(rows));
    Value::Object(document)
}

fn labelled(rows: &[Value], label: &str) -> usize {
    let found = rows.iter().position(|row| match row {
        Value::Object(row) => text(row, "label") == Ok(label),
        _ => false,
    });
    found.unwrap_or_else(|| panic!("the document holds the row {label}"))
}

/// `edited` applies `edit` to the member `key` of the row labelled `label`.
fn edited(rows: &mut [Value], label: &str, key: &str, edit: impl FnOnce(&mut Value)) {
    let Value::Object(row) = &mut rows[labelled(rows, label)] else {
        panic!("a row is an object");
    };
    edit(row.get_mut(key).expect("the row holds the member"));
}

/// `held` is the member `key` of the row labelled `label`.
fn held(rows: &[Value], label: &str, key: &str) -> Value {
    let row = object(&rows[labelled(rows, label)]).expect("a row is an object");
    member(row, key).expect("the row holds the member").clone()
}

fn refusal(family: &Family, document: &Value) -> String {
    match checked(family, document) {
        Ok(_) => panic!("{}: the changed document passes", family.name),
        Err(sentence) => sentence,
    }
}

/// `flipped` is `id` with another first digit.
fn flipped(id: &str) -> String {
    let first = if id.starts_with('0') { "1" } else { "0" };
    format!("{first}{}", &id[1..])
}

fn files(value: &mut Value) -> &mut Object {
    let Value::Object(files) = value else {
        panic!("files is an object");
    };
    files
}

/// The capture family's declared recording holds its replay case, which the recorded runner never
/// started. The corpus passes over it, and the same case declared as a check wants a row of its own
/// at its place.
#[test]
fn a_declared_replay_case_has_no_row_and_the_same_case_as_a_check_wants_one() {
    let family = named("capture");
    let document = parsed(family);
    let replay = r#"{"name": "capture-replay", "command": "replay","#;
    assert_eq!(family.declared.matches(replay).count(), 1);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    assert_eq!(corpus.rows.len(), family.rows);
    assert!(corpus.rows.iter().all(|row| row.label != "capture-replay"));
    let check = r#"{"name": "capture-replay", "command": "tlc","#;
    let checking = Family {
        declared: family.declared.replace(replay, check).leak(),
        ..*family
    };
    assert_eq!(
        refusal(&checking, &document),
        "capture: row 18 is capture/every-case, where capture-replay stands"
    );
}

#[test]
fn the_runner_refuses_a_missing_row_a_missing_output_wrong_provenance_and_no_row() {
    for family in &FAMILIES {
        let name = family.name;
        let document = parsed(family);
        let corpus = checked(family, &document).expect("the document is the family's corpus");
        assert_eq!(corpus.rows.len(), family.rows, "{name}");
        let labels: Vec<&str> = corpus.rows.iter().map(|row| row.label).collect();
        let (third, fourth, last) = (labels[2], labels[3], labels[family.rows - 1]);
        let rows = |change: fn(&mut Vec<Value>)| changed(&document, |_, rows| change(rows));
        assert_eq!(
            refusal(family, &rows(|rows| drop(rows.remove(2)))),
            format!("{name}: row 2 is {fourth}, where {third} stands")
        );
        assert_eq!(
            refusal(family, &rows(|rows| drop(rows.pop()))),
            format!("{name}: the row {last} is missing")
        );
        assert_eq!(
            refusal(family, &rows(|rows| rows.push(rows[0].clone()))),
            format!("{name}: the row {name}-typecheck stands behind the last")
        );
        assert_eq!(
            refusal(family, &rows(Vec::clear)),
            format!("{name}: the document holds no row")
        );
        let typecheck = format!("{name}-typecheck");
        let in_row = |label: &str, key: &'static str, edit: &dyn Fn(&mut Value)| {
            refusal(
                family,
                &changed(&document, |_, rows| edited(rows, label, key, edit)),
            )
        };
        for file in ["results.json", "/", "/case.qnt", "/tlc.json", "/quint.log"]
            .map(|file| {
                if file.starts_with('/') {
                    format!("{typecheck}{file}")
                } else {
                    file.to_owned()
                }
            })
            .into_iter()
            .chain([format!("{typecheck}/{name}.qnt")])
        {
            let unrecorded = in_row(&typecheck, "files", &|entries| {
                files(entries)
                    .remove(&file)
                    .expect("the row records the file");
            });
            assert_eq!(
                unrecorded,
                format!("{typecheck}: the row records no {file}")
            );
        }
        let instance = format!("{typecheck}/case.qnt");
        let text_for_digest = in_row(&typecheck, "files", &|entries| {
            files(entries).insert(instance.as_str(), Value::String("".into()));
        });
        assert_eq!(
            text_for_digest,
            format!("{typecheck}: the row records {instance} as another kind of entry")
        );
        let stopped = format!("{name}-safety/runner-term");
        let kept = format!("{name}-safety/_apalache-out/");
        let cleared = in_row(&stopped, "files", &|entries| {
            files(entries)
                .remove(&kept)
                .expect("the stopped runner keeps the directory");
        });
        assert_eq!(cleared, format!("{stopped}: the row records no {kept}"));
        let extra = changed(&document, |_, rows| {
            let Value::Object(row) = &mut rows[0] else {
                panic!("a row is an object");
            };
            row.insert("note", Value::Null);
        });
        assert_eq!(
            refusal(family, &extra),
            format!("{typecheck}: the row holds other members than its {MEMBERS}")
        );
        let outside = in_row(&typecheck, "cases", &|cases| {
            *cases = Value::Array(vec![Value::String("../outside".into())]);
        });
        assert_eq!(
            outside,
            format!("{typecheck}: \"../outside\" is no file name")
        );
        let below = Integer::from_digits(true, "1").expect("an integer");
        for (exit, shown) in [
            (Value::Integer(256u64.into()), "256"),
            (Value::Integer(below), "-1"),
        ] {
            let unheld = in_row(&typecheck, "reports", &|reports| {
                let pair = vec![Value::String("".into()), exit.clone()];
                files(reports).insert(typecheck.as_str(), Value::Array(pair));
            });
            assert_eq!(
                unheld,
                format!(
                    "{typecheck}: the report of {typecheck}: {shown} is no exit status of a command"
                )
            );
        }
        let (plain, second) = (
            format!("{name}-safety/no-marker"),
            format!("{name}-safety/second-terminal"),
        );
        let rows_now = array(object(&document).unwrap(), "rows").unwrap();
        let sibling = held(rows_now, &second, "reports");
        assert_ne!(sibling, held(rows_now, &plain, "reports"), "{name}");
        let traded = in_row(&plain, "reports", &|reports| *reports = sibling.clone());
        assert_eq!(
            traded,
            format!("{plain}: the row's reports are not those of its start")
        );
        let killed = format!("{name}-safety/killed");
        let signalled = in_row(&killed, "probe", &|probe| {
            *probe = Value::String("term".into())
        });
        assert_eq!(
            signalled,
            format!("{killed}: the row starts other cases or another probe")
        );
        let head = |key: &'static str, value: &str| {
            let value = Value::String(value.into());
            refusal(
                family,
                &changed(&document, |head, _| head.insert(key, value)),
            )
        };
        let recorded = object(member(object(&document).unwrap(), "recorded").unwrap()).unwrap();
        assert_eq!(
            head("blob", &flipped(RUNNER)),
            format!(
                "the run recording names the runner's blob {}, where {RUNNER} stands",
                flipped(RUNNER)
            )
        );
        assert_eq!(
            head("commit", &flipped(COMMIT)),
            format!(
                "the rows were recorded at the commit {}, where {COMMIT} stands",
                flipped(COMMIT)
            )
        );
        assert_eq!(
            head("python", "3.9.24"),
            format!("the rows were recorded under another Python than {PYTHON}")
        );
        assert_eq!(head("recorder", " "), "recorded.recorder is empty");
        for (key, _) in PROGRAMS {
            let altered = format!("{}\n", text(recorded, key).unwrap());
            assert_eq!(
                head(key, &altered),
                format!("recorded.{key} is another text than the pinned program")
            );
        }
        let model = format!("{} ", text(recorded, "model").unwrap());
        assert!(head("model", &model).starts_with("recorded.model is blob "));
        for path in [
            format!("quint/{name}_check.py"),
            format!("quint/{name}.qnt"),
        ] {
            let other = changed(&document, |head, _| {
                let Some(Value::Object(blobs)) = head.get_mut("blobs") else {
                    panic!("the head holds blobs");
                };
                let id = flipped(string(blobs.get(&path).unwrap()).unwrap());
                blobs.insert(path.as_str(), Value::String(id.as_str().into()));
            });
            let sentence = refusal(family, &other);
            assert!(
                sentence.starts_with(&format!("{path} is recorded as blob ")),
                "{sentence}"
            );
        }
    }
}

/// The control of the replay itself, on the capture rows: each changed document fails where its
/// unchanged row passes on the same state, the rows of the mutant that declares an earlier trace
/// among them.
#[test]
fn an_altered_verdict_a_removed_refusal_row_and_an_unwritten_output_each_fail_the_replay() {
    let family = named("capture");
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let (safety, violated) = ("capture-safety", "capture-safety/violated");
    for label in [safety, violated] {
        assert_eq!(replay(&corpus, &state, Some(label)), Ok(1), "{label}");
    }
    assert_eq!(
        replay(&corpus, &state, Some("capture-absent")),
        Err("the replay executed no row".into())
    );
    let record = |label: &'static str, from: &'static str, to: &'static str| {
        changed(&document, |_, rows| {
            edited(rows, label, "files", |entries| {
                let entries = files(entries);
                let text = string(entries.get("results.json").unwrap()).unwrap();
                let altered = text.replace(from, to);
                assert_ne!(altered, text, "{label}: the record holds {from}");
                entries.insert("results.json", Value::String(altered.as_str().into()));
            });
        })
    };
    let dynamic = [
        (
            safety,
            record(safety, r#""returncode": 0"#, r#""returncode": 1"#),
        ),
        (
            safety,
            record(safety, r#""complete": true"#, r#""complete": false"#),
        ),
        (violated, record(violated, "(exit 1)", "(exit 0)")),
    ];
    for (label, altered) in &dynamic {
        let corpus = checked(family, altered).expect("the altered record passes the head's check");
        assert_eq!(
            replay(&corpus, &state, Some(label)),
            Err(format!("{label}: the output results.json differs"))
        );
    }
    let absent = changed(&document, |_, rows| {
        edited(rows, safety, "files", |entries| {
            files(entries).insert("capture-safety/absent.log", Value::String("".into()));
        });
    });
    let corpus_absent = checked(family, &absent).expect("the added file passes the head's check");
    assert_eq!(
        replay(&corpus_absent, &state, Some(safety)),
        Err(format!(
            "{safety}: the output capture-safety/absent.log is missing"
        ))
    );
    let exit = changed(&document, |_, rows| {
        edited(rows, safety, "exit", |exit| {
            *exit = Value::Integer(1u64.into())
        });
    });
    assert_eq!(
        refusal(family, &exit),
        "capture-safety: the row records no passing start"
    );
    let verdict = changed(&document, |_, rows| {
        edited(rows, violated, "refusal", |refusal| {
            let Value::Array(pair) = refusal else {
                panic!("the refusal is a pair");
            };
            pair[1] = Value::String(format!("capture-safety: {OK} (exit 0)").as_str().into());
        });
    });
    assert_eq!(
        refusal(family, &verdict),
        format!(
            "{violated}: the row records another end than exit 1 with RuntimeError: capture-safety: {OK} (exit 1)"
        )
    );
    let unreached = "capture-reach-witnessLoaded/unreached";
    let at = labelled(
        array(object(&document).unwrap(), "rows").unwrap(),
        unreached,
    );
    let next = corpus.rows[at + 1].label;
    let removed = changed(&document, |_, rows| drop(rows.remove(at)));
    assert_eq!(
        refusal(family, &removed),
        format!("capture: row {at} is {next}, where {unreached} stands")
    );
    replay(&corpus, &state, Some(unreached)).expect("the unchanged refusal row passes");
    let traced = "capture-mutant-CaptureConsistent";
    let probes = ["late", "early", "recipe-end"].map(|suffix| format!("{traced}/{suffix}"));
    for label in [traced]
        .into_iter()
        .chain(probes.iter().map(String::as_str))
    {
        assert_eq!(replay(&corpus, &state, Some(label)), Ok(1), "{label}");
    }
    let longer = record(traced, r#""trace": 12"#, r#""trace": 14"#);
    let corpus = checked(family, &longer).expect("the altered record passes the head's check");
    assert_eq!(
        replay(&corpus, &state, Some(traced)),
        Err(format!("{traced}: the output results.json differs"))
    );
    let early = probes[2].as_str();
    let ended = changed(&document, |_, rows| {
        edited(rows, early, "refusal", |refusal| {
            let Value::Array(pair) = refusal else {
                panic!("the refusal is a pair");
            };
            let sentence = string(&pair[1]).unwrap().replace("1 to 12", "1 to 14");
            pair[1] = Value::String(sentence.as_str().into());
        });
    });
    assert_eq!(
        refusal(family, &ended),
        format!(
            "{early}: the row records another end than exit 1 with RuntimeError: {traced}: the \
             violation's trace holds 14 states, not states 1 to 12 in order"
        )
    );
}

/// `after` is the text of `record` between `key` and the next `end`.
fn after<'a>(record: &'a str, key: &str, end: char) -> &'a str {
    let from = record.find(key).expect("the record holds the key") + key.len();
    let rest = &record[from..];
    &rest[..rest.find(end).expect("the value ends")]
}

/// The controls of [`State::compared`], on one start of `capture-safety`: the unchanged run passes,
/// and each copy of it with one observation changed fails with that observation's sentence.
#[test]
fn each_changed_observation_of_a_passing_run_fails_its_own_comparison() {
    let family = named("capture");
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let safety = "capture-safety";
    let row = corpus.rows.iter().find(|row| row.label == safety);
    let row = row.expect("the corpus holds the safety case");
    let run = state.start(row).expect("the row starts");
    assert_eq!(state.compared(row, &run), Ok(()));
    let with = |change: &dyn Fn(&mut Run)| {
        let mut run = run.clone();
        change(&mut run);
        state
            .compared(row, &run)
            .expect_err("the changed run fails")
    };
    let rewritten = |name: &'static str, from: &str, to: &str| {
        with(&|run| {
            let bytes = run.files.get_mut(name).and_then(Option::as_mut);
            let bytes = bytes.expect("the run wrote the file");
            let text = String::from_utf8(bytes.clone()).expect("the file is text");
            assert!(text.contains(from), "{name} holds {from}");
            *bytes = text.replace(from, to).into_bytes();
        })
    };
    assert_eq!(
        with(&|run| run.code = Some(7)),
        "the exit is Some(7), recorded 0"
    );
    assert!(with(&|run| run.stdout.push_str("more\n")).starts_with("standard output differs: "));
    assert!(with(&|run| run.stderr.push_str("more\n")).starts_with("standard error differs: "));
    assert_eq!(with(&|run| run.python = true), "the run started python3");
    assert_eq!(
        with(&|run| run.process = Some("process 1 in /state".into())),
        "the run left process 1 in /state"
    );
    assert_eq!(
        with(&|run| run.stray.push("tmp/left".into())),
        "the run left tmp/left in the state directory"
    );
    for name in ["case.qnt", "capture.qnt", "quint.log", "tlc.json"] {
        let name = format!("{safety}/{name}");
        let longer = with(&|run| {
            let bytes = run.files.get_mut(&name).and_then(Option::as_mut);
            bytes.expect("the run wrote the file").push(b'\n');
        });
        assert_eq!(longer, format!("the output {name} differs"));
    }
    let settings = format!("{safety}/tlc.json");
    assert_eq!(
        with(&|run| drop(run.files.insert(settings.clone(), None))),
        format!("the output {settings} differs")
    );
    assert_eq!(
        with(&|run| drop(run.files.remove(&settings))),
        format!("the output {settings} is missing")
    );
    let extra = format!("{safety}/extra.log");
    assert_eq!(
        with(&|run| drop(run.files.insert(extra.clone(), Some(Vec::new())))),
        format!("the output {extra} is not recorded")
    );

    let record = run.files["results.json"]
        .clone()
        .expect("the record is a file");
    let record = String::from_utf8(record).expect("the record is text");
    let port: u16 = after(&record, "\"port\": ", ',').parse().expect("a port");
    let other = if port == u16::MAX { port - 1 } else { port + 1 };
    let seconds = after(&record, "\"seconds\": ", ',');
    let date = after(&record, "\"date\": \"", '"');
    let (held, moved) = (format!("\"port\": {port}"), format!("127.0.0.1:{port}"));
    let unequal = |held: u16, commanded: u16, logged: u16| {
        format!(
            "results.json: {safety}: the port Some({held}) is not the endpoint of the command, \
             Some({commanded}), and of the log, Some({logged})"
        )
    };
    assert_eq!(
        rewritten("results.json", &held, &format!("\"port\": {other}")),
        unequal(other, port, port)
    );
    assert_eq!(
        rewritten("results.json", &moved, &format!("127.0.0.1:{other}")),
        unequal(port, other, port)
    );
    let log = "capture-safety/quint.log";
    assert_eq!(
        rewritten(
            log,
            &format!("arg={moved}\n"),
            &format!("arg=127.0.0.1:{other}\n")
        ),
        unequal(port, port, other)
    );
    assert_eq!(
        rewritten(log, &format!("arg={moved}\n"), "arg=127.0.0.1:0\n"),
        format!("{log}: \"127.0.0.1:0\" is no endpoint of a localhost port")
    );
    assert_eq!(
        rewritten("results.json", &held, "\"port\": 0"),
        format!("results.json: {safety}: 0 is no port")
    );
    let timed = format!("\"seconds\": {seconds}");
    let unequal = |written: &str, printed: &str| {
        format!(
            "results.json: {safety}: the seconds {written} are not those of the PASS line, \
             Some({printed:?})"
        )
    };
    for written in ["-1.5", "86400.25", &format!("{seconds}0"), "1e-05"] {
        assert_eq!(
            rewritten("results.json", &timed, &format!("\"seconds\": {written}")),
            unequal(written, seconds)
        );
    }
    let line = format!("PASS {safety} ({seconds}s)");
    let printed = with(&|run| {
        assert!(run.stdout.contains(&line), "{}", run.stdout);
        run.stdout = run
            .stdout
            .replace(&line, &format!("PASS {safety} (86400.25s)"));
    });
    assert_eq!(printed, unequal(seconds, "86400.25"));
    for spelled in ["0.123", "1.20"] {
        let both = with(&|run| {
            let bytes = run.files.get_mut("results.json").and_then(Option::as_mut);
            let bytes = bytes.expect("the run wrote the record");
            let text = String::from_utf8(bytes.clone()).expect("the record is text");
            *bytes = text
                .replace(&timed, &format!("\"seconds\": {spelled}"))
                .into_bytes();
            run.stdout = run
                .stdout
                .replace(&line, &format!("PASS {safety} ({spelled}s)"));
        });
        let sentence = format!(
            "results.json: {safety}: the seconds {spelled} are not those of the PASS line, None"
        );
        assert_eq!(both, sentence);
    }
    for other in [
        "2026-12-08 23:00:00",
        "2026-02-30T23:00:00+00:00",
        "2026-12-08T24:00:00+00:00",
        "2026-12-08T23:00:00.5+00:00",
        "2026-12-08T23:00:00+01:00",
    ] {
        assert_eq!(
            rewritten("results.json", date, other),
            format!("results.json: the date {other:?} is no UTC time of the script's form")
        );
    }
    for same in [
        "2024-02-29T23:59:59+00:00",
        "2026-12-08T00:00:00.000001+00:00",
    ] {
        let mut run = run.clone();
        let bytes = run.files.get_mut("results.json").and_then(Option::as_mut);
        let bytes = bytes.expect("the run wrote the record");
        let text = String::from_utf8(bytes.clone()).expect("the record is text");
        *bytes = text.replace(date, same).into_bytes();
        assert_eq!(state.compared(row, &run), Ok(()), "{same}");
    }
}

/// The control arms of the three absences a passing row shows, each on a start that leaves what
/// the comparison refuses: a process that works in the state directory, an entry in `tmp`, and a
/// start of `python3` on the state's search path, which makes the marker `State::start` reads.
#[test]
fn a_start_that_leaves_a_process_an_entry_or_a_python_start_is_seen() {
    let family = named("capture");
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let row = &corpus.rows[0];
    assert_eq!(state.lingering(Duration::ZERO), Ok(None));
    let mut sleeper = Command::new("/usr/bin/sleep")
        .arg("30")
        .current_dir(state.dir.join("tmp"))
        .stdin(Stdio::null())
        .spawn()
        .expect("sleep starts");
    let found = state.lingering(Duration::ZERO);
    sleeper.kill().expect("the sleeper is killed");
    sleeper.wait().expect("the sleeper is reaped");
    let found = found
        .expect("the processes list")
        .expect("the sleeper is found");
    assert!(
        found.starts_with(&format!("process {} in ", sleeper.id())),
        "{found}"
    );
    assert_eq!(state.lingering(Duration::from_secs(5)), Ok(None));

    let left = state.dir.join("tmp/left");
    fs::write(&left, "").expect("the entry is made");
    let littered = state.start(row).expect("the row starts");
    assert_eq!(littered.stray, ["tmp/left"]);
    assert_eq!(
        state.compared(row, &littered),
        Err("the run left tmp/left in the state directory".into())
    );
    fs::remove_file(&left).expect("the entry is removed");
    let clean = state.start(row).expect("the row starts");
    assert_eq!(state.compared(row, &clean), Ok(()));
    assert!(!clean.python);

    let place = state.dir.to_str().expect("the state's path is text");
    let status = Command::new("/bin/sh")
        .args(["-c", "python3"])
        .env_clear()
        .env("PATH", format!("{place}/bin:/usr/bin:/bin"))
        .env("HOME", &state.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("sh runs");
    assert_eq!(status.code(), Some(97));
    assert!(state.dir.join("python-started").is_file());
}

#[test]
fn a_scratch_path_with_the_word_error_or_a_colon_is_refused() {
    assert_eq!(usable("/work/target/tmp/quint-starts-abcdefgh"), Ok(()));
    assert_eq!(usable("/work/terror/errors"), Ok(()));
    for path in ["/work/error/tmp", "/work/build-Error.reports/tmp"] {
        assert_eq!(
            usable(path),
            Err(format!(
                "{path}: the scratch path holds the word error, which fails every typecheck's log"
            ))
        );
    }
    assert_eq!(
        usable("/work/a:b"),
        Err("/work/a:b: the scratch path holds a colon, which splits the search path".into())
    );
}

#[test]
fn a_record_spells_the_state_path_as_a_json_string_and_the_marker_replaces_that_spelling() {
    let state = "/work/\u{e9}t\u{e9}/a\"b\\c";
    let record = Value::String(format!("{state}/out/case/tlc.json").as_str().into());
    let written = json::indented_in_order(&record);
    assert_eq!(
        written,
        r#""/work/\u00e9t\u00e9/a\"b\\c/out/case/tlc.json""#
    );
    assert_eq!(unescaped(&written, state), r#""{state}/out/case/tlc.json""#);
    let plain = "/work/target/tmp/quint-starts-abcdefgh";
    let record = format!("\"{plain}/out/case/tlc.json\"");
    assert_eq!(unescaped(&record, plain), r#""{state}/out/case/tlc.json""#);
}

/// A scratch directory of one case, which its drop removes.
struct Kept(std::path::PathBuf);

impl Kept {
    fn new(prefix: &str) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Kept(fresh(&root, prefix))
    }

    fn entries(&self) -> usize {
        fs::read_dir(&self.0).expect("the directory lists").count()
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn board() -> (&'static Family, Value) {
    let family = named("board");
    (family, parsed(family))
}

/// The control arm starts a plain `git init` under a template directory whose `pre-commit` hook
/// fails, and the new repository holds the hook. The state's tree, made under the same template
/// directory, holds no hook and takes its commit, which a row's record then names.
#[test]
fn the_tree_s_git_setup_copies_no_template_and_runs_no_hook() {
    let (family, document) = board();
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let scratch = Kept::new("quint-starts-template-");
    let template = scratch.0.join("template");
    fs::create_dir_all(template.join("hooks")).expect("the template is made");
    let hook = template.join("hooks/pre-commit");
    executable(&hook, "#!/bin/sh\nexit 1\n");
    let mode = fs::metadata(&hook)
        .expect("the hook is made")
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111);
    let plain = scratch.0.join("plain");
    let mut init = Command::new("git");
    init.args(["init", "-q"])
        .arg(&plain)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &scratch.0)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TEMPLATE_DIR", &template)
        .stdin(Stdio::null());
    let done = bounded(init, Duration::from_secs(120));
    assert!(done.status.success(), "{done:?}");
    assert!(plain.join(".git/hooks/pre-commit").is_file());

    let state = State::under(&scratch.0, &corpus, Some(&template));
    let hooks = state.dir.join("tree/.git/hooks/pre-commit");
    let absent = fs::symlink_metadata(&hooks).map_err(|error| error.kind());
    assert_eq!(absent.err(), Some(std::io::ErrorKind::NotFound));
    assert_eq!(replay(&corpus, &state, Some("board-typecheck")), Ok(1));
}

/// The state owns its directory from the directory's making: a setup that panics leaves none
/// under its parent, and the control arm's setup leaves one until the state drops.
#[test]
fn a_setup_that_panics_removes_the_state_directory() {
    let (family, document) = board();
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let parent = Kept::new("quint-starts-parent-");
    let broken = Corpus {
        family: "no/such",
        model: corpus.model,
        quint: corpus.quint,
        java: corpus.java,
        launcher: corpus.launcher,
        rows: Vec::new(),
    };
    let setup = std::panic::AssertUnwindSafe(|| State::under(&parent.0, &broken, None));
    let panicked = std::panic::catch_unwind(setup);
    assert!(panicked.is_err());
    assert_eq!(parent.entries(), 0);
    let state = State::under(&parent.0, &corpus, None);
    assert_eq!(parent.entries(), 1);
    drop(state);
    assert_eq!(parent.entries(), 0);
}
