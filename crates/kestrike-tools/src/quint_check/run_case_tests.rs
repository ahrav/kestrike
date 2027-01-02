use std::collections::BTreeMap;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::super::*;
use super::gone;
use crate::fixtures::tests::script;
use crate::json::{self, Integer, Value};
use crate::measurement_frame::test_support::shell_word;
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{array, object, text};
use crate::quint_check::{CaseFields, DISPATCH, Settings, recorded_tests};

const DOCUMENT: &str = include_str!("run_case_recorded.json");

static ROWS: LazyLock<Vec<Value>> =
    LazyLock::new(|| recorded_tests::rows(DOCUMENT, "rows").unwrap());
static HEAD: LazyLock<json::Object> = LazyLock::new(|| {
    let Value::Object(document) = json::parse_unique(DOCUMENT).unwrap() else {
        panic!("the document is an object")
    };
    object(document.get("recorded").unwrap()).clone()
});
static SECONDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\d+\.\d+s\)").unwrap());

/// The recording's `standins` member maps exactly these roles to one body each. [`laid`] writes each
/// body at its role under the stand-ins directory.
const ROLES: [&str; 13] = [
    "apalache",
    "apalache-incomplete",
    "bin/cargo",
    "changes-input",
    "exit-15",
    "exit-9",
    "exit124",
    "exit130",
    "exit137",
    "exit143",
    "mismatch",
    "quint",
    "undecoded",
];

/// `ABSENT` names the path a case command attempts to execute in a missing-program row.
const ABSENT: &str = "absent";

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../quint")
        .canonicalize()
        .unwrap()
}

fn row(name: &str) -> &'static json::Object {
    let found = ROWS
        .iter()
        .find(|row| text(object(row).get("name").unwrap()) == name);
    object(found.unwrap_or_else(|| panic!("no row {name}")))
}

fn command_of(word: &str) -> Command {
    match word {
        "tlc" => Command::Tlc,
        "typecheck" => Command::Typecheck,
        "replay" => Command::Replay,
        "simulate" => Command::Simulate,
        other => panic!("no command {other}"),
    }
}

/// # Errors
///
/// The error identifies `name` and the reason for rejection: an absolute path, a `..` component, or
/// an unlisted role.
fn role(name: &str) -> Result<&'static str, String> {
    crate::paths::plain(Path::new(name)).map_err(|outside| outside.to_string())?;
    let listed = ROLES.iter().copied().find(|role| *role == name);
    listed.ok_or_else(|| format!("{name} is no stand-in role"))
}

/// `bodies` returns the body of each entry of [`ROLES`], in the table's order.
///
/// # Errors
///
/// The error identifies the first key rejected by [`role`] in `recorded` iteration
/// order. If all keys pass, it identifies the first role whose body is missing or is not text.
fn bodies(recorded: &json::Object) -> Result<Vec<&str>, String> {
    for (key, _) in recorded.iter() {
        role(&key.to_string()).map_err(|refusal| format!("stand-in key {refusal}"))?;
    }
    let body = |role: &&str| {
        let found = recorded.get(role);
        let found = found.ok_or_else(|| format!("the recording holds no stand-in {role}"))?;
        let body = match found {
            Value::String(body) => body.to_str(),
            _ => None,
        };
        body.ok_or_else(|| format!("the stand-in {role} is no text"))
    };
    ROLES.iter().map(body).collect()
}

/// One recording row determines both paths.
#[derive(Debug, PartialEq)]
struct Laid {
    /// The row's `quint` names this path under `standins`: a role of [`ROLES`] or [`ABSENT`].
    program: PathBuf,
    /// The row's `case` names this path under `output`. [`laid`] creates the directory when `premade`
    /// is `true`.
    directory: PathBuf,
}

/// `laid` writes each stand-in body of `recorded` at its role under `standins` and creates the case
/// directory of a premade `row` under `output`.
///
/// The checks precede the first write: [`bodies`] admits the keys of `recorded`, the row's `quint` is
/// a role or [`ABSENT`], and the row's `case` is one plain file name.
///
/// # Errors
///
/// The error identifies the rejected key, role or row member. `standins` and `output` are unchanged.
fn laid(
    standins: &Path,
    output: &Path,
    recorded: &json::Object,
    row: &json::Object,
) -> Result<Laid, String> {
    let bodies = bodies(recorded)?;
    let program = match text(row.get("quint").unwrap()) {
        ABSENT => ABSENT,
        name => role(name).map_err(|refusal| format!("row quint {refusal}"))?,
    };
    let case = text(row.get("case").unwrap());
    let case = plain(case).map_err(|refusal| format!("row case {refusal}"))?;
    mkdir(&standins.join("bin")).unwrap();
    for (role, body) in ROLES.iter().zip(bodies) {
        script(&standins.join(role), body);
    }
    let directory = output.join(case);
    if row.get("premade") == Some(&Value::Bool(true)) {
        mkdir(&directory).unwrap();
    }
    Ok(Laid {
        program: standins.join(program),
        directory,
    })
}

/// The run of one row's case through `run_case`, with the stand-ins of the head, and the masked
/// texts it left.
struct Made {
    end: End,
    lines: String,
    tree: Option<Vec<String>>,
    files: BTreeMap<String, (Vec<u8>, u32)>,
    port: Option<u64>,
}

fn made(name: &str) -> Made {
    let row = row(name);
    let source = source();
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let fields = object(row.get("fields").unwrap());
    let wanted = text(row.get("case").unwrap());
    let settings = object(fields.get("settings").unwrap());
    let listed = loaded
        .cases()
        .iter()
        .find(|case| case.fields().name == wanted);
    let case = match listed {
        Some(case) if settings.is_empty() => case.clone(),
        _ => {
            let mut made = CaseFields::new(wanted);
            made.command = command_of(text(fields.get("command").unwrap()));
            let mut given = Settings::default();
            for (key, value) in settings.iter() {
                given.insert(key.to_string(), text(value).to_owned());
            }
            made.settings = given;
            Case::try_from(made).unwrap()
        }
    };
    let standins = Scratch::new("quint-standins");
    let output = Scratch::new("quint-output");
    let recorded = object(HEAD.get("standins").unwrap());
    let Laid { program, directory } = laid(&standins.0, &output.0, recorded, row)
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    let mut environ: Environ = std::env::vars_os().collect();
    let mut path = standins.0.join("bin").into_os_string();
    path.push(":/usr/bin:/bin");
    environ::set(&mut environ, "PATH", path);
    environ::set(&mut environ, "TMPDIR", "/nonexistent-scratch".into());
    let jar = standins.0.join("tla2tools.jar");
    fs::write(&jar, "").unwrap();
    let jar = ToolsJar {
        path: jar,
        digest: "the jar's digest".into(),
    };
    if row.get("path") == Some(&Value::Bool(false)) {
        environ::remove(&mut environ, "PATH");
    }
    let interrupt = Interrupt::new();
    let mut out = Vec::new();
    let workers = Integer::from(3u64);
    let runner = Runner::new(&environ, &interrupt, &mut out);
    let end = runner.with_jar(Some(&jar)).run_case(
        &loaded,
        &case,
        &source,
        &output.0,
        program.as_os_str(),
        &workers,
    );
    let mut end = end;
    if let End::Passed(Value::Object(result)) = &mut end {
        let digest = case.fields().temporal.as_ref();
        let digest = digest.map(|_| Value::String(jar.digest.as_str().into()));
        assert_eq!(result.remove("tools_jar"), digest, "{name}");
    }
    let port = match &end {
        End::Passed(Value::Object(result)) => match result.get("port") {
            Some(Value::Integer(port)) => Some(port.to_string().parse().unwrap()),
            _ => None,
        },
        _ => None,
    };
    let mask = masker(&output.0, &standins.0, source.parent().unwrap(), port);
    let mut tree = directory.exists().then(|| listed_tree(&directory));
    if case.fields().temporal.is_some() {
        let tree = tree.as_mut().expect("the case's directory");
        assert_eq!(tree[..2], ["bin/", "bin/java"], "{name}");
        tree.drain(..2);
    }
    let mut files = BTreeMap::new();
    for entry in tree.iter().flatten().filter(|entry| !entry.ends_with('/')) {
        let path = directory.join(entry);
        let mut bytes = mask(&fs::read(&path).unwrap());
        if entry == "quint.log" && case.fields().command == Command::Replay {
            let started = b"argv: test --locked -p";
            assert!(bytes.windows(started.len()).any(|w| w == started), "{name}");
            bytes = replaced(&bytes, started, b"argv: test -p");
        }
        if entry == "quint.log" && case.fields().temporal.is_some() {
            let own = format!("path: <output>/{wanted}/bin\n");
            assert!(
                bytes.windows(own.len()).any(|w| w == own.as_bytes()),
                "{name}"
            );
            bytes = replaced(&bytes, own.as_bytes(), b"path: <standins>/bin\n");
        }
        let mode = fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o7777;
        files.insert(entry.clone(), (bytes, mode));
    }
    let lines = String::from_utf8(mask(&out)).unwrap();
    let lines = SECONDS.replace_all(&lines, "(<seconds>s)").into_owned();
    let end = masked_end(end, &mask, &output.0);
    Made {
        end,
        lines,
        tree,
        files,
        port,
    }
}

fn masker(
    output: &Path,
    standins: &Path,
    top: &Path,
    port: Option<u64>,
) -> impl Fn(&[u8]) -> Vec<u8> {
    let mut pairs: Vec<(Vec<u8>, &[u8])> = vec![
        (output.as_os_str().as_bytes().to_vec(), b"<output>"),
        (standins.as_os_str().as_bytes().to_vec(), b"<standins>"),
        (top.as_os_str().as_bytes().to_vec(), b"<top>"),
    ];
    if let Some(port) = port {
        pairs.push((
            format!("127.0.0.1:{port}").into_bytes(),
            b"127.0.0.1:<port>",
        ));
    }
    move |bytes: &[u8]| {
        let mut masked = bytes.to_vec();
        for (old, new) in &pairs {
            masked = replaced(&masked, old, new);
        }
        masked
    }
}

fn replaced(bytes: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(old) {
            out.extend_from_slice(new);
            at += old.len();
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

fn listed_tree(directory: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let mut open = vec![directory.to_owned()];
    while let Some(at) = open.pop() {
        for entry in fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(directory).unwrap().display().to_string();
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                names.push(format!("{name}/"));
                open.push(path);
            } else {
                names.push(name);
            }
        }
    }
    names.sort();
    names
}

/// A sentence names a path below `output` in the form of [`at`], so its mask looks for that form
/// without the double quotes around it.
fn masked_end(end: End, mask: &dyn Fn(&[u8]) -> Vec<u8>, output: &Path) -> End {
    let form = format!("{output:?}");
    let masked = |sentence: String| sentence.replace(form.trim_matches('"'), "<output>");
    match end {
        End::Passed(Value::Object(mut result)) => {
            let Some(Value::Float(seconds)) = result.get("seconds") else {
                panic!("the seconds are a float")
            };
            assert!(*seconds >= 0.0);
            result.insert("seconds", Value::String("<seconds>".into()));
            if let Some(Value::Integer(port)) = result.get("port") {
                assert!(*port > Integer::from(0u64) && *port < Integer::from(65536u64));
                result.insert("port", Value::String("<port>".into()));
            }
            let shown = mask(json::dump(&Value::Object(result)).as_bytes());
            let shown = String::from_utf8(shown).unwrap();
            End::Passed(json::parse_unique(&shown).unwrap())
        }
        End::Incomplete(sentence) => End::Incomplete(masked(sentence)),
        End::Failed(sentence) => End::Failed(masked(sentence)),
        other => other,
    }
}

fn recorded_end(row: &json::Object) -> End {
    let end = object(row.get("end").unwrap());
    let sentence = || text(end.get("text").unwrap()).to_owned();
    match text(end.get("kind").unwrap()) {
        "passed" => End::Passed(row.get("result").unwrap().clone()),
        "incomplete" => End::Incomplete(sentence()),
        _ => End::Failed(sentence()),
    }
}

fn recorded_tree(row: &json::Object) -> Option<Vec<String>> {
    match row.get("tree").unwrap() {
        Value::Null => None,
        names => Some(
            array(names)
                .iter()
                .map(|name| text(name).to_owned())
                .collect(),
        ),
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn compared(name: &str, made: &Made, lines: &str, tree: Option<Vec<String>>) {
    let row = row(name);
    assert_eq!(made.lines, lines, "{name}: lines");
    assert_eq!(made.tree, tree, "{name}: tree");
    let files = object(row.get("files").unwrap());
    let kept = |file: &String| made.tree.iter().flatten().any(|entry| entry == file);
    let recorded: Vec<_> = files
        .iter()
        .filter(|(file, _)| kept(&file.to_string()))
        .collect();
    assert_eq!(made.files.len(), recorded.len(), "{name}: files");
    for (file, recorded) in recorded {
        let recorded = object(recorded);
        let (bytes, mode) = &made.files[&file.to_string()];
        let want = unhex(text(recorded.get("bytes").unwrap()));
        assert_eq!(bytes, &want, "{name}: {file}");
        if *file == "bin/quint" {
            assert_eq!(text(recorded.get("mode").unwrap()), "0o755");
            assert_eq!(*mode, 0o755, "{name}: the shim's mode");
        }
    }
}

fn holds(name: &str) -> Made {
    let row = row(name);
    let made = made(name);
    compared(
        name,
        &made,
        text(row.get("lines").unwrap()),
        recorded_tree(row),
    );
    assert_eq!(made.end, recorded_end(row), "{name}: end");
    made
}

fn differs(name: &str, sentence: &str, class: &str) -> Made {
    let row = row(name);
    let made = made(name);
    compared(
        name,
        &made,
        text(row.get("lines").unwrap()),
        recorded_tree(row),
    );
    let end = object(row.get("end").unwrap());
    assert_eq!(
        text(end.get("class").unwrap()),
        class,
        "{name}: the script's class"
    );
    assert_eq!(made.end, End::Failed(sentence.to_owned()), "{name}: end");
    made
}

fn result(made: &Made) -> &json::Object {
    let End::Passed(result) = &made.end else {
        panic!("a passed case")
    };
    object(result)
}

#[test]
fn a_typecheck_a_tlc_case_and_the_connect_replay_write_the_script_s_files_lines_and_result() {
    for name in ["typecheck", "tlc", "replay"] {
        let made = holds(name);
        let members: Vec<String> = result(&made)
            .iter()
            .map(|(key, _)| key.to_string())
            .collect();
        assert_eq!(
            members[..7],
            [
                "case",
                "command",
                "expected",
                "returncode",
                "seconds",
                "port",
                "constants"
            ]
        );
        assert_eq!(members.last().map(String::as_str), Some("inputs"));
        assert_eq!(made.port.is_some(), name == "tlc");
    }
}

#[test]
fn each_incomplete_status_is_the_sentence_with_the_log_unread() {
    for status in [-15, -9, 124, 130, 137, 143] {
        let made = holds(&format!("exit{status}"));
        let sentence = format!("typecheck: incomplete command exit {status}");
        assert_eq!(made.end, End::Incomplete(sentence));
        assert!(!made.lines.contains("PASS"));
    }
}

#[test]
fn the_apalache_directory_is_removed_behind_a_pass_and_behind_an_incomplete_status() {
    for name in ["apalache", "apalache-incomplete"] {
        let made = holds(name);
        let tree = made.tree.unwrap();
        assert!(
            tree.iter().all(|entry| !entry.starts_with("_apalache-out")),
            "{name}"
        );
    }
}

#[test]
fn the_apalache_server_s_log_stays_where_the_case_does_not_pass() {
    for (status, stays) in [(1, true), (124, true), (0, false)] {
        let quint = format!("#!/bin/sh\nmkdir -p _apalache-out/server/run\nexit {status}\n");
        let ran = own(&typecheck("served", None), &quint, 600, &Interrupt::new());
        let tree = listed_tree(&ran.output.0.join("served"));
        let kept = tree
            .iter()
            .any(|entry| entry == "_apalache-out/server/run/");
        assert_eq!(kept, stays, "{status}: {:?}", ran.end);
    }
}

#[test]
fn each_digest_is_of_the_input_as_it_stands_behind_the_run() {
    let changed = holds("changes-input");
    let plain = holds("typecheck");
    let digest = |made: &Made| {
        let inputs = object(result(made).get("inputs").unwrap());
        text(inputs.get("session.qnt").unwrap()).to_owned()
    };
    assert_ne!(digest(&changed), digest(&plain));
    let (written, _) = &changed.files["session.qnt"];
    assert_eq!(digest(&changed), crate::python::hexdigest(written));
}

#[test]
fn a_mismatch_and_the_dispatch_s_refusals_end_with_the_script_s_sentences() {
    for name in ["mismatch", "settings", "unknown-setting"] {
        holds(name);
    }
}

#[test]
fn the_stated_differences_end_with_one_sentence_where_the_script_raises() {
    differs(
        "undecoded",
        "\"<output>/typecheck/quint.log\": invalid utf-8 sequence of 1 bytes from index 1",
        "UnicodeDecodeError",
    );
    differs(
        "exists",
        "\"<output>/typecheck\": File exists (os error 17)",
        "FileExistsError",
    );
    differs("no-path", "'PATH'", "KeyError");
    differs(
        "unstarted",
        "typecheck: the case command cannot start: No such file or directory (os error 2)",
        "FileNotFoundError",
    );
    let name = "simulate-no-invariant";
    let row = row(name);
    let made = made(name);
    let mut tree = recorded_tree(row).unwrap();
    tree.retain(|entry| entry != "quint.log");
    compared(name, &made, "", Some(tree));
    assert_eq!(
        text(object(row.get("end").unwrap()).get("class").unwrap()),
        "TypeError"
    );
    assert_eq!(
        made.end,
        End::Failed("sim: simulate needs an invariant".into())
    );
}

#[test]
fn the_recording_names_the_tree_s_runner_and_models() {
    assert_eq!(text(HEAD.get("python").unwrap()), "3.9.25");
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    let top = source().parent().unwrap().to_owned();
    for (path, blob) in &blobs {
        let found = crate::quint_check::sweep_tests::source_blob(&top, path).unwrap();
        assert_eq!(&found, blob, "{path}");
    }
    assert!(blobs.iter().any(|(path, _)| path == "quint/check.py"));
    assert!(!DOCUMENT.contains("/home/") && !DOCUMENT.contains("/data/"));
}

fn with(object: &json::Object, key: &str, value: &str) -> json::Object {
    let mut changed = object.clone();
    changed.insert(key, Value::String(value.into()));
    changed
}

#[test]
fn a_recorded_name_outside_the_listed_places_is_refused_before_a_file_is_written() {
    let recorded = object(HEAD.get("standins").unwrap());
    let premade = row("exists");
    let scratch = Scratch::new("quint-refused");
    let (standins, output) = (scratch.0.join("standins"), scratch.0.join("output"));
    for root in [&standins, &output] {
        mkdir(root).unwrap();
    }
    let escaped = scratch.0.join("escaped");
    let absolute = escaped.to_str().unwrap();
    let refused = |recorded: &json::Object, row: &json::Object, sentence: String| {
        let found = laid(&standins, &output, recorded, row);
        let left = listed_tree(&scratch.0);
        assert_eq!(
            (found, left),
            (Err(sentence), vec!["output/".into(), "standins/".into()])
        );
    };
    let keys = [
        (absolute, format!("stand-in key {absolute} is absolute")),
        (
            "../escaped",
            "stand-in key ../escaped holds a .. component".into(),
        ),
        ("escaped", "stand-in key escaped is no stand-in role".into()),
    ];
    for (key, sentence) in keys {
        refused(&with(recorded, key, "#!/bin/sh\n"), premade, sentence);
    }
    refused(
        &recorded.without("exit124"),
        premade,
        "the recording holds no stand-in exit124".into(),
    );
    let mut untexted = recorded.clone();
    untexted.insert("exit124", Value::Null);
    refused(&untexted, premade, "the stand-in exit124 is no text".into());
    let members = [
        (
            "quint",
            absolute,
            format!("row quint {absolute} is absolute"),
        ),
        (
            "quint",
            "../escaped",
            "row quint ../escaped holds a .. component".into(),
        ),
        (
            "quint",
            "escaped",
            "row quint escaped is no stand-in role".into(),
        ),
        (
            "case",
            absolute,
            format!("row case {absolute:?} is not a plain file name"),
        ),
        (
            "case",
            "../escaped",
            "row case \"../escaped\" is not a plain file name".into(),
        ),
        (
            "case",
            "bin/cargo",
            "row case \"bin/cargo\" is not a plain file name".into(),
        ),
        (
            "case",
            "type\0check",
            "row case \"type\\0check\" is not a plain file name".into(),
        ),
    ];
    for (member, name, sentence) in members {
        for row in [premade, row("typecheck")] {
            refused(recorded, &with(row, member, name), sentence.clone());
        }
    }
    let unstarted = with(premade, "quint", ABSENT);
    let found = laid(&standins, &output, recorded, &unstarted).unwrap();
    let wanted = Laid {
        program: standins.join(ABSENT),
        directory: output.join("typecheck"),
    };
    assert_eq!(found, wanted);
    let mut written: Vec<String> = ROLES
        .iter()
        .map(|role| format!("standins/{role}"))
        .collect();
    written
        .extend(["output/", "output/typecheck/", "standins/", "standins/bin/"].map(String::from));
    written.sort();
    assert_eq!(listed_tree(&scratch.0), written);
    for role in ROLES {
        let body = text(recorded.get(role).unwrap());
        let installed = fs::read(standins.join(role)).unwrap();
        assert_eq!(installed, body.as_bytes(), "{role}");
    }
    let (programs, cases) = (Scratch::new("quint-standins"), Scratch::new("quint-output"));
    let nested = with(row("typecheck"), "quint", "bin/cargo");
    let found = laid(&programs.0, &cases.0, recorded, &nested).unwrap();
    let wanted = Laid {
        program: programs.0.join("bin/cargo"),
        directory: cases.0.join("typecheck"),
    };
    assert_eq!(found, wanted);
    assert_eq!(fs::read_dir(&cases.0).unwrap().count(), 0);
}

struct Own {
    end: End,
    lines: String,
    output: Scratch,
    _standins: Scratch,
}

fn own(case: &Case, quint: &str, seconds: u64, interrupt: &Interrupt) -> Own {
    own_behind(case, quint, seconds, interrupt, &|_| ())
}

fn own_behind(
    case: &Case,
    quint: &str,
    seconds: u64,
    interrupt: &Interrupt,
    started: &dyn Fn(&Path),
) -> Own {
    let environ = std::env::vars_os().collect();
    own_with(case, quint, seconds, interrupt, environ, started)
}

fn own_under(
    case: &Case,
    quint: &str,
    seconds: u64,
    interrupt: &Interrupt,
    environ: Environ,
) -> Own {
    own_with(case, quint, seconds, interrupt, environ, &|_| ())
}

fn own_with(
    case: &Case,
    quint: &str,
    seconds: u64,
    interrupt: &Interrupt,
    environ: Environ,
    started: &dyn Fn(&Path),
) -> Own {
    let source = source();
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let standins = Scratch::new("quint-standins");
    let program = standins.0.join("quint");
    script(&program, quint);
    let output = Scratch::new("quint-output");
    let mut out = Vec::new();
    let workers = Integer::from(1u64);
    let end = Runner::new(&environ, interrupt, &mut out)
        .with_bounds(seconds, Duration::from_secs(1))
        .with_start_hook(started)
        .run_case(
            &loaded,
            case,
            &source,
            &output.0,
            program.as_os_str(),
            &workers,
        );
    Own {
        end,
        lines: String::from_utf8(out).unwrap(),
        output,
        _standins: standins,
    }
}

fn listed(name: &str) -> Case {
    let loaded = DISPATCH.load_cases(&source()).unwrap();
    let found = loaded
        .cases()
        .iter()
        .find(|case| case.fields().name == name);
    found.unwrap().clone()
}

fn typecheck(name: &str, deadline: Option<Integer>) -> Case {
    let mut fields = CaseFields::new(name);
    fields.command = Command::Typecheck;
    fields.deadline = deadline;
    Case::try_from(fields).unwrap()
}

/// The stand-in sleeps an hour, so that a deadline alone ends it. The runner counts its seconds
/// from the return of the stand-in's start, which beside other cases can stand minutes behind the
/// stand-in's own first line; a stand-in that sleeps a minute can have ended by itself by then.
const SLEEPER: &str =
    "#!/bin/sh\necho \"$*\" > args\necho $$ > pids\nsleep 3600 &\necho $! >> pids\nwait\n";

fn pids(directory: &Path) -> Vec<u32> {
    let read = fs::read_to_string(directory.join("pids")).unwrap();
    read.lines().map(|line| line.parse().unwrap()).collect()
}

fn slept(case: &Case, seconds: u64) -> (Own, Vec<u32>) {
    let written = std::cell::Cell::new(None);
    let ran = own_behind(case, SLEEPER, seconds, &Interrupt::new(), &|directory| {
        written.set(Some(super::lines_within(
            &directory.join("pids"),
            2,
            super::LONG,
        )));
    });
    let written = written.take();
    assert!(
        matches!(written, Some(Ok(true))),
        "the stand-in writes its two IDs: {written:?}"
    );
    let started = pids(&ran.output.0.join(&case.fields().name));
    assert_eq!(started.len(), 2);
    (ran, started)
}

#[test]
fn a_case_with_no_deadline_runs_under_the_runner_s_seconds_and_ends_as_the_sentence_with_124() {
    let case = typecheck("deadline", None);
    let (ran, started) = slept(&case, 1);
    let sentence = "deadline: incomplete command exit 124".to_owned();
    assert_eq!(ran.end, End::Incomplete(sentence));
    assert_eq!(ran.lines, "RUN  deadline\n");
    assert!(started.into_iter().all(gone));
}

/// A declared deadline of one second ends a run whose runner's seconds are `runner`, with the
/// deadline's sentence and both of the stand-in's processes gone. The stand-in sleeps an hour, so
/// a deadline alone ends the run. `a_declared_second_ends_a_run_under` returns the time from
/// ahead of the stand-in's install to the run's return.
fn a_declared_second_ends_a_run_under(runner: u64) -> Duration {
    let case = typecheck("declared", Some(Integer::from(1u64)));
    let at = std::time::Instant::now();
    let (ran, started) = slept(&case, runner);
    let took = at.elapsed();
    assert_eq!(
        ran.end,
        End::Incomplete("declared: incomplete command exit 124".into())
    );
    assert!(started.into_iter().all(gone));
    took
}

#[test]
fn a_declared_deadline_stands_in_the_place_of_the_runner_s_seconds() {
    // The runner's seconds bound the run as well. The stand-in sleeps an hour, past them, so a
    // deadline alone ends the run: the declared second returns it inside those seconds, and the
    // runner's own would return it no sooner than they pass.
    const RUNNER: u64 = 600;
    let took = a_declared_second_ends_a_run_under(RUNNER);
    assert!(took < Duration::from_secs(RUNNER));
    let safety = listed("safety");
    assert_eq!(safety.fields().deadline, Some(Integer::from(5400u64)));
}

/// A run that a declared second ends returns within thirty seconds of the stand-in's install, in
/// a process that runs this case alone on one thread: no other thread forks there, so the
/// install, the start and the stop take what the runner takes. The runner's seconds stay 600 and
/// the stand-in's sleep an hour, so the declared second alone ends the run. The act waits that
/// second by its design, and so does the twin of `alone_beside_a_twin` ahead of its program of no
/// work. The runner reads the monotonic clock itself and takes none from a case, so the bound is
/// one of the wall clock.
#[test]
fn a_declared_second_returns_the_run_within_thirty_seconds_in_a_process_of_its_own() {
    const NAME: &str =
        "a_declared_second_returns_the_run_within_thirty_seconds_in_a_process_of_its_own";
    const BOUND: Duration = Duration::from_secs(30);
    let roles = [
        "KESTRIKE_QUINT_DECLARED_ACT",
        "KESTRIKE_QUINT_DECLARED_TWIN",
    ];
    let waits = Duration::from_secs(1);
    if !crate::restart::alone_beside_a_twin(module_path!(), NAME, roles, waits, BOUND) {
        return;
    }
    crate::restart::in_time(a_declared_second_ends_a_run_under(600), BOUND);
}

#[test]
fn the_deadline_s_states_read_as_the_script_s_timer() {
    let integer = |negative, digits| Integer::from_digits(negative, digits);
    let at = |declared: Option<Integer>| deadline(declared.as_ref(), 1100);
    assert_eq!(at(None), Ok(Duration::from_secs(1100)));
    assert_eq!(at(integer(false, "0")), Ok(Duration::from_secs(1100)));
    assert_eq!(at(integer(false, "1")), Ok(Duration::from_secs(1)));
    assert_eq!(at(integer(false, "5400")), Ok(Duration::from_secs(5400)));
    assert_eq!(at(integer(true, "1")), Ok(Duration::ZERO));
    let past = "1".repeat(30);
    assert_eq!(
        at(integer(false, &past)),
        Err("deadline exceeds a duration".into())
    );
}

#[test]
fn a_deadline_below_zero_stops_the_case_at_its_start() {
    let case = typecheck("negative", Integer::from_digits(true, "5"));
    let ran = own(&case, "#!/bin/sh\nsleep 60\n", 600, &Interrupt::new());
    assert_eq!(
        ran.end,
        End::Incomplete("negative: incomplete command exit 124".into())
    );
}

/// A signal that follows the stand-in's mark ends the case `safety` with the signal's code, its
/// one progress line, its log and the endpoint among the stand-in's words, and the run returns
/// behind the record of the signal. `a_signal_behind_the_mark_ends_the_case` returns the time the
/// waiter spent from its start, ahead of the stand-in's install, to the mark.
fn a_signal_behind_the_mark_ends_the_case() -> Duration {
    let interrupt = Interrupt::new();
    let marks = Scratch::new("quint-marks");
    let args = marks.0.join("args");
    // The stand-in sleeps an hour, so that no start, which beside other cases can take minutes,
    // outlasts it and the signal finds the case running. The runner's seconds are that hour as
    // well: a runner whose wait reads no signal then returns no sooner than the hour, far past
    // the bound on the return behind the record, where under seconds within that bound it would
    // end the case at them with the signal's code.
    // The mark's path and the path it is staged at each stand in the stand-in's text as one shell
    // word, so the stand-in writes the file the case reads under a scratch root whose path holds
    // a space or another character that the shell reads.
    let (mark, staged) = (shell_word(&args), shell_word(args.with_extension("new")));
    let quint =
        format!("#!/bin/sh\necho \"$*\" > {staged}\nmv {staged} {mark}\nsleep 3600 &\nwait\n");
    let case = listed("safety");
    let (ran, returned, (marked, began, recorded)) = std::thread::scope(|scope| {
        let waiter = scope.spawn(|| {
            // The signal follows the stand-in's mark. The wait for the mark spans the stand-in's
            // install and start beside other cases, so it runs far past either. A wait that ends
            // with no mark records the signal as well, so that the case ends, and returns that it
            // saw none.
            let began = std::time::Instant::now();
            let limit = began + Duration::from_secs(600);
            let marked = loop {
                if args.exists() {
                    break true;
                }
                if std::time::Instant::now() >= limit {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            let recorded = std::time::Instant::now();
            interrupt.record(libc::SIGTERM);
            (marked, began, recorded)
        });
        let ran = own(&case, &quint, 3600, &interrupt);
        let returned = std::time::Instant::now();
        (ran, returned, waiter.join().expect("the waiter ends"))
    });
    assert!(
        marked,
        "the signal was recorded ahead of the stand-in's mark"
    );
    // The record can stand ahead of the return of the stand-in's start, which beside other cases
    // can take minutes, so the bound outlasts such a start. A return ahead of the record is no
    // answer to the signal and fails the bound as well.
    let span = returned.checked_duration_since(recorded);
    assert!(
        span.is_some_and(|span| span < Duration::from_secs(600)),
        "the run returned {span:?} behind the record"
    );
    assert_eq!(ran.end, End::Stopped(143));
    assert_eq!(ran.lines, "RUN  safety\n");
    let directory = ran.output.0.join("safety");
    assert!(directory.join("quint.log").exists());
    let words = fs::read_to_string(&args).unwrap();
    let endpoint = words
        .split(' ')
        .find_map(|word| word.strip_prefix("127.0.0.1:"));
    let port: u16 = endpoint.unwrap().trim().parse().unwrap();
    assert_ne!(port, 0);
    recorded.duration_since(began)
}

#[test]
fn a_signal_ends_the_case_with_its_code_and_no_result() {
    a_signal_behind_the_mark_ends_the_case();
}

/// The stand-in's mark stands within thirty seconds of the waiter's start, in a process that runs
/// this case alone on one thread: no other thread installs a stand-in or forks there, so the
/// span is the runner's own road to the launch. The signal, the run's return behind it and every
/// result are held as in the case above. The act waits for nothing ahead of the mark by its
/// design, so the twin of `alone_beside_a_twin` waits for nothing.
#[test]
fn a_stand_in_s_mark_stands_within_thirty_seconds_in_a_process_of_its_own() {
    const NAME: &str = "a_stand_in_s_mark_stands_within_thirty_seconds_in_a_process_of_its_own";
    const BOUND: Duration = Duration::from_secs(30);
    let roles = ["KESTRIKE_QUINT_MARK_ACT", "KESTRIKE_QUINT_MARK_TWIN"];
    if !crate::restart::alone_beside_a_twin(module_path!(), NAME, roles, Duration::ZERO, BOUND) {
        return;
    }
    crate::restart::in_time(a_signal_behind_the_mark_ends_the_case(), BOUND);
}

#[test]
fn an_interrupt_of_a_running_case_ends_it_with_130() {
    let interrupt = Interrupt::new();
    let case = typecheck("interrupted", None);
    let quint = "#!/bin/sh\nexec sleep 3600\n";
    let ran = own_behind(&case, quint, 3600, &interrupt, &|_| {
        interrupt.record(libc::SIGINT);
    });
    assert_eq!(ran.end, End::Stopped(130));
}

#[test]
fn a_case_name_other_than_one_plain_file_name_is_a_failure_with_nothing_made() {
    let ran = own(
        &typecheck("plain", None),
        "#!/bin/sh\nexit 0\n",
        600,
        &Interrupt::new(),
    );
    assert!(ran.output.0.join("plain").is_dir());
    for name in ["..", "a/b", "../escaped", "type\0check"] {
        let ran = own(
            &typecheck(name, None),
            "#!/bin/sh\nexit 0\n",
            600,
            &Interrupt::new(),
        );
        let sentence = format!("{name:?} is not a plain file name");
        assert_eq!(ran.end, End::Failed(sentence));
        assert_eq!(ran.lines, "");
        assert_eq!(fs::read_dir(&ran.output.0).unwrap().count(), 0, "{name}");
    }
}

#[test]
fn a_typecheck_refuses_a_replaced_log_before_judgment() {
    let case = typecheck("renamed", None);
    let quint = "#!/bin/sh\nset -eu\nprintf '%s\\n' 'Error: invalid model'\nmv quint.log written.log\n: > quint.log\n";
    let ran = own(&case, quint, 600, &Interrupt::new());
    let directory = ran.output.0.join("renamed");
    assert_eq!(fs::read(directory.join("quint.log")).unwrap(), b"");
    assert_eq!(
        fs::read(directory.join("written.log")).unwrap(),
        b"Error: invalid model\n"
    );
    let path = directory.join("quint.log");
    let sentence = format!("{path:?}: is not the log opened for this case");
    assert_eq!(ran.end, End::Failed(sentence));
    assert_eq!(ran.lines, "RUN  renamed\n");
}

#[test]
fn a_link_at_the_apalache_directory_is_a_failure_with_its_path() {
    let case = typecheck("linked", None);
    let quint = "#!/bin/sh\nln -s /nonexistent _apalache-out\n";
    let ran = own(&case, quint, 600, &Interrupt::new());
    let path = ran.output.0.join("linked/_apalache-out");
    let sentence = format!("{path:?}: is a symbolic link");
    assert_eq!(ran.end, End::Failed(sentence));
}

#[test]
fn an_input_that_the_command_removes_is_a_failure_with_its_path() {
    let case = typecheck("removed", None);
    let quint = "#!/bin/sh\nrm session.qnt\n";
    let ran = own(&case, quint, 600, &Interrupt::new());
    let path = ran.output.0.join("removed/session.qnt");
    let sentence = format!("{path:?}: No such file or directory (os error 2)");
    assert_eq!(ran.end, End::Failed(sentence));
}

#[test]
fn a_read_back_refuses_a_link_and_a_file_past_its_bound() {
    let scratch = Scratch::new("quint-read");
    let file = scratch.0.join("file");
    fs::write(&file, b"four").unwrap();
    let read = |name: &str, bound| read_bounded(&scratch.0, Path::new(name), bound, close);
    assert_eq!(read("file", 4).unwrap().into_bytes(), b"four");
    let over = read("file", 3).expect_err("the read refuses the bound");
    assert!(
        over.to_string().contains("file is larger than 3 bytes"),
        "{over}"
    );
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let linked = read("link", 4).expect_err("the read refuses the link");
    assert!(
        linked.to_string().contains("link is a symbolic link"),
        "{linked}"
    );
}

const COLORS: &str = r#"#!/bin/sh
case "${FORCE_COLOR-false}" in
0 | false) green='' red='' yellow='' grey='' plain='' ;;
*)
  green=$(printf '\033[32m') red=$(printf '\033[31m') yellow=$(printf '\033[33m')
  grey=$(printf '\033[90m') plain=$(printf '\033[39m')
  ;;
esac
if [ "$1" = run ]; then
  while [ "$1" != --witnesses ]; do shift; done
  shift
  printf '%s\n' "${green}[ok]${plain} No violation found ${grey}(12948ms at 31 traces/second).${plain}"
  printf '%s\n' "${grey}Trace length statistics: max=41, min=41, average=41.00${plain}"
  printf '%s\n' "Witnesses:"
  for witness in "$@"; do
    printf '%s\n' "${yellow}${witness}${plain} was witnessed in ${green}172${plain} trace(s) out of 400 explored ${grey}(43.00%)${plain}"
  done
  exit 0
fi
cat <<'END'
Parsing file /scratch/quint-tlc-qRWE8G/q1case.tla
Error: Invariant q_inv is violated.
Error: The behavior up to this point is:
State 1: <Initial predicate>
/\ q1case_session_last = [ act |-> "init", peer |-> "" ]

State 2: <q1case_session_reboot("c1") line 1471, col 3 to line 1507, col 7 of module q1case>
/\ q1case_session_last = [ act |-> "reboot", peer |-> "c1" ]

39 states generated, 30 distinct states found, 13 states left on queue.
The depth of the complete state graph search is 6.
Finished in 00s at (2026-12-24 13:03:03)
END
printf '%s\n' "${red}[violation]${plain} Found an issue ${grey}(557ms).${plain}"
printf '%s\n' "error: found a counterexample"
exit 1
"#;

#[test]
fn a_caller_s_force_color_reaches_no_quint_command_of_the_runner() {
    let inherited = std::env::vars_os().filter(|(name, _)| name != "FORCE_COLOR");
    let colored: Environ = inherited
        .chain([("FORCE_COLOR".into(), "1".into())])
        .collect();
    for name in ["simulation", "reach-witnessReboot"] {
        let case = listed(name);
        let ran = own_under(&case, COLORS, 600, &Interrupt::new(), colored.clone());
        assert!(matches!(ran.end, End::Passed(_)), "{name}: {:?}", ran.end);
        let log = fs::read(ran.output.0.join(name).join("quint.log")).unwrap();
        assert!(!log.is_empty() && !log.contains(&0x1b), "{name}");
    }
}

/// Writes the words that Apalache's start script and Quint's client read. Where the client's trace is on, it writes the
/// answer of a server that ran out of stack as that trace does, and it ends as Quint does there.
const OVERFLOWS: &str = r#"#!/bin/sh
echo "words: $JVM_ARGS"
[ "$GRPC_NODE_VERBOSITY $GRPC_NODE_TRACE" != "DEBUG subchannel_call" ] ||
  echo 'ended with status: code=13 details=""'
echo "error: error"
exit 1
"#;

#[test]
fn a_search_gives_its_server_a_stack_and_logs_the_server_s_answer() {
    let given = |words: Option<&str>| -> Environ {
        let inherited = std::env::vars_os().filter(|(name, _)| name != "JVM_ARGS");
        inherited
            .chain(words.map(|words| ("JVM_ARGS".into(), words.into())))
            .collect()
    };
    let answer = "ended with status: code=13 details=\"\"\nerror: error\n";
    for (words, stated) in [
        (None, "-Xss8m"),
        (Some("-Xss256k -Xmx1g"), "-Xss8m -Xss256k -Xmx1g"),
    ] {
        let case = listed("reach-witnessReboot");
        let ran = own_under(&case, OVERFLOWS, 600, &Interrupt::new(), given(words));
        assert!(matches!(ran.end, End::Failed(_)), "{:?}", ran.end);
        let log = ran.output.0.join("reach-witnessReboot/quint.log");
        let log = fs::read_to_string(log).unwrap();
        assert_eq!(log, format!("words: {stated}\n{answer}"));
    }
}

/// The runner's own record of the suffix replay, which `results.json` keeps, states what each trace ran under and the
/// steps driven of it. A runner that writes the case's constants there, whose limit is 4, fails here: `uncertifiedCap`
/// ran under 2.
#[test]
fn the_suffix_replay_s_result_states_each_trace_s_bounds_in_the_place_of_the_case_s_constants() {
    let bin = Scratch::new("quint-cargo");
    let report = "core replay: traces=42 actions=323 agreement=all\ntest result: ok. 1 passed;";
    script(
        &bin.0.join("cargo"),
        &format!("#!/bin/sh\necho '{report}'\n"),
    );
    let mut path = bin.0.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap());
    let inherited = std::env::vars_os().filter(|(name, _)| name != "PATH");
    let environ: Environ = inherited.chain([("PATH".into(), path)]).collect();
    let replay = listed("suffix-replay");
    let ran = own_under(&replay, SLEEPER, 600, &Interrupt::new(), environ);
    let End::Passed(result) = &ran.end else {
        panic!("{:?}", ran.end)
    };
    let result = object(result);
    assert_eq!(result.get("constants"), None);
    let bounds = object(result.get("trace_bounds").unwrap());
    let own = json::line_sorted(bounds.get("uncertifiedCap").unwrap());
    assert_eq!(own, r#"{"BOUND": 9, "UNCERTIFIED": 2, "driven": 9}"#);
}
