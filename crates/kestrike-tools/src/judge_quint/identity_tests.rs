//! The cases replay the rows of `identity_recorded.json`. Each row holds the files a case makes below
//! a scratch directory of its own, the arguments, the shard, the listing and the environment of one
//! call, plus the outcome, the tools in execution order, and the evidence path's entries. When
//! `difference` is null, the case requires a byte-for-byte match with the recording.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use sha1::Sha1;

use super::identity::{Paths, Shard, identity, identity_within};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::refusal::{Error, tool_failure};
use crate::install_digest::DigestError;
use crate::json::{self, Object, Value};
use crate::ownership::real_uid;
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RECORDED: &str = include_str!("identity_recorded.json");

const RULES: [(&str, usize); 21] = [
    ("bound", 1),
    ("decode", 3),
    ("digest", 2),
    ("distribution", 4),
    ("environment", 1),
    ("evidence", 4),
    ("listing", 4),
    ("loop", 3),
    ("modules", 3),
    ("nul", 2),
    ("output", 10),
    ("pins", 3),
    ("refused", 5),
    ("registry", 3),
    ("run", 3),
    ("start", 5),
    ("surrogate", 1),
    ("tag", 10),
    ("tree", 3),
    ("unsharded", 2),
    ("writer", 4),
];

const RUN_VARIABLES: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "QUINT_HOST_RUN"];

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is no JSON object: {other:?}"),
});

fn get<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| {
        panic!(
            "no member {key} in {}",
            json::line(&Value::Object(object.clone()))
        )
    })
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("{other:?} is no text"),
    }
}

fn string(value: &Value) -> &str {
    text(value).to_str().expect("a recorded text is UTF-8")
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no array"),
    }
}

fn number(value: &Value) -> u32 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a small integer"),
        other => panic!("{other:?} is no integer"),
    }
}

fn text_value(text: impl Into<Text>) -> Value {
    Value::String(text.into())
}

fn integer_value(number: impl ToString) -> Value {
    Value::Integer(json::Integer::from_digits(false, &number.to_string()).expect("decimal digits"))
}

fn members(pairs: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(get(&DOCUMENT, "rows")).iter().map(object)
}

fn ruled(rule: &str) -> Vec<&'static Object> {
    let found: Vec<_> = rows()
        .filter(|row| string(get(row, "rule")) == rule)
        .collect();
    assert!(!found.is_empty(), "no row holds the rule {rule}");
    found
}

fn os(text: &Text) -> OsString {
    text.to_os().expect("a recorded text has bytes")
}

fn scratch_text(scratch: &Path) -> Text {
    Text::from_os(scratch.as_os_str())
}

fn filled(text: &Text, scratch: &Path) -> OsString {
    os(&text.replace(&Text::from("<scratch>"), &scratch_text(scratch)))
}

/// `named` writes `<scratch>` in each text of `value` that holds the scratch directory's path, as
/// written or as a JSON string writes it, so a file's text that holds an escaped path maps alike.
fn named(value: &Value, scratch: &Path) -> Value {
    match value {
        Value::String(text) => {
            let marker = Text::from("<scratch>");
            let spelled = scratch_text(scratch);
            let quoted = json::line(&Value::String(spelled.clone()));
            let escaped = Text::from(&quoted[1..quoted.len() - 1]);
            text_value(text.replace(&spelled, &marker).replace(&escaped, &marker))
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| named(item, scratch)).collect())
        }
        Value::Object(object) => {
            let mut named_object = Object::new();
            for (key, item) in object.iter() {
                named_object.insert(key.clone(), named(item, scratch));
            }
            Value::Object(named_object)
        }
        other => other.clone(),
    }
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "{text:?} holds whole bytes");
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

/// `within` holds where the relative `target` of a link at the plain path `below`, read name by name
/// from the link's directory with each `..` taking one name off, stays at or below the directory
/// that `below` is relative to.
fn within(below: &Path, target: &Path) -> bool {
    let mut depth = below
        .parent()
        .map_or(0, |parent| parent.components().count());
    for part in target.components() {
        match part {
            std::path::Component::Normal(_) => depth += 1,
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return false,
            },
            std::path::Component::RootDir | std::path::Component::Prefix(_) => return false,
        }
    }
    true
}

/// `made` makes each entry of `files` below `scratch` with its missing parents. It writes a file
/// that carries an execute bit through [`script`], so this process holds no descriptor that is
/// open for writing on a file a case then starts.
fn made(scratch: &Path, files: &Value) {
    let mut links: Vec<PathBuf> = Vec::new();
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in array(files).iter().map(object) {
        let below = os(text(get(entry, "path")));
        assert!(
            below
                .as_bytes()
                .split(|&byte| byte == b'/')
                .all(|name| !matches!(name, b"" | b"." | b"..") && !name.contains(&0)),
            "{below:?} is no relative path of plain names"
        );
        assert!(
            links
                .iter()
                .all(|link| !Path::new(&below).starts_with(link)),
            "{below:?} stands at or below a link"
        );
        assert!(
            !entries.iter().any(|made| made == Path::new(&below)),
            "{below:?} stands twice"
        );
        entries.push(PathBuf::from(&below));
        let path = scratch.join(&below);
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(path.parent().expect("a path below the scratch directory"))
            .expect("the parents are made");
        match string(get(entry, "kind")) {
            "directory" => DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("the directory is made"),
            "link" => {
                let target = os(text(get(entry, "target")));
                assert!(
                    within(Path::new(&below), Path::new(&target)),
                    "{below:?} links to {target:?} outside the scratch directory"
                );
                symlink(&target, &path).expect("the link is made");
                links.push(PathBuf::from(below));
            }
            "file" => {
                let mode = number(get(entry, "mode"));
                if mode & 0o111 == 0 {
                    let bytes = match entry.get("hex") {
                        Some(hex) => unhex(string(hex)),
                        None => string(get(entry, "text")).as_bytes().to_vec(),
                    };
                    File::options()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&path)
                        .and_then(|mut file| file.write_all(&bytes))
                        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                } else {
                    script(&path, string(get(entry, "text")));
                }
                fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                    .expect("the mode is set");
            }
            other => panic!("no entry kind {other}"),
        }
    }
}

/// What stands at `path`: nothing, a link with its target, a directory with its entries, or a
/// file's text.
fn state(path: &Path) -> Value {
    let kind = |kind: &str| ("kind", text_value(kind));
    if path.as_os_str().as_bytes().contains(&0) {
        return members(vec![kind("absent")]);
    }
    match fs::symlink_metadata(path) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            members(vec![kind("absent")])
        }
        Err(error) => panic!("{}: {error}", path.display()),
        Ok(found) if found.file_type().is_symlink() => {
            let target = fs::read_link(path).expect("the link reads");
            let target = text_value(Text::from_os(target.as_os_str()));
            members(vec![kind("link"), ("target", target)])
        }
        Ok(found) if found.is_dir() => {
            let mut names: Vec<OsString> = fs::read_dir(path)
                .expect("the directory lists")
                .map(|entry| entry.expect("the directory lists").file_name())
                .collect();
            names.sort();
            let mut entries = Object::new();
            for name in names {
                entries.insert(Text::from_os(&name), state(&path.join(&name)));
            }
            members(vec![kind("directory"), ("entries", Value::Object(entries))])
        }
        Ok(found) if found.is_file() => {
            let text = fs::read_to_string(path).expect("the file reads as UTF-8");
            members(vec![kind("file"), ("text", text_value(text))])
        }
        Ok(found) => panic!("{}: {:?}", path.display(), found.file_type()),
    }
}

fn errno(error: &io::Error) -> Option<i32> {
    let Some(held) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<DigestError>())
    else {
        return error.raw_os_error();
    };
    match held {
        DigestError::Entry(entry) => entry.error().raw_os_error(),
        DigestError::Walk { error, .. } => error.raw_os_error(),
        DigestError::NameNotUtf8 { .. } => panic!("{held} is held by no operating-system error"),
    }
}

/// `raised` writes `error` as a row writes the script's end: the class, the sentence and the exit
/// status a command gives that class, 2 for a refusal or an operating-system error and 1 for the
/// classes the script ends on with a traceback.
fn raised(error: &Error) -> Value {
    let class = |name: &str, sentence: &str| {
        members(vec![
            ("class", text_value(name)),
            ("sentence", text_value(sentence)),
            ("exit", integer_value(1)),
        ])
    };
    match error {
        Error::Refusal(refusal) => members(vec![
            ("class", text_value("Refusal")),
            ("code", integer_value(refusal.code().exit())),
            ("completion", text_value(refusal.completion())),
            ("sentence", text_value(refusal.reason())),
            ("exit", integer_value(refusal.code().exit())),
        ]),
        Error::Os(error) => members(vec![
            ("class", text_value("OSError")),
            ("errno", errno(error).map_or(Value::Null, integer_value)),
            ("sentence", text_value(error.to_string())),
            ("exit", integer_value(2)),
        ]),
        Error::Value(sentence) => class("ValueError", sentence),
        Error::Index(sentence) => class("IndexError", sentence),
        Error::Runtime(sentence) | Error::Loop(sentence) => class("RuntimeError", sentence),
        other => panic!("{other:?} is no class the identity raises"),
    }
}

/// `outcome` makes the row's files below `scratch`, calls [`identity`], or [`identity_within`] for
/// a row with a bound, and returns how the call ended with the tools that ran and what stands at
/// the evidence path.
fn outcome(row: &Object, scratch: &Path) -> Value {
    made(scratch, get(row, "files"));
    let arguments = object(get(row, "arguments"));
    let argument = |key: &str| filled(text(get(arguments, key)), scratch);
    let (java, node, apalache) = (argument("java"), argument("node"), argument("apalache"));
    let (quint, evidence) = (argument("quint"), argument("evidence"));
    let paths = Paths {
        java: &java,
        node: &node,
        apalache: &apalache,
        quint: &quint,
        evidence: &evidence,
    };
    let run = match get(row, "shard") {
        Value::Null => None,
        shard => Some(object(shard)),
    };
    let variable = |key: &str| {
        run.and_then(|run| match get(run, key) {
            Value::Null => None,
            value => Some(text(value)),
        })
    };
    let shard = run.map(|run| Shard {
        index: usize::try_from(number(get(run, "index"))).expect("an index"),
        run_id: variable(RUN_VARIABLES[0]),
        attempt: variable(RUN_VARIABLES[1]),
        host: variable(RUN_VARIABLES[2]),
    });
    let mut environ: Environ = object(get(row, "environ"))
        .iter()
        .map(|(name, value)| (os(name), os(text(value))))
        .collect();
    for key in RUN_VARIABLES {
        if let Some(value) = variable(key) {
            environ.push((OsString::from(key), os(value)));
        }
    }
    let models = object(get(row, "models"));
    let listing = match models.get("listing") {
        Some(listing) => Ok(object(listing)),
        None => Err(match string(get(models, "failure")) {
            "absent" => Error::Os(io::Error::from_raw_os_error(libc::ENOENT)),
            "refusal" => tool_failure("the listing's own refusal".to_owned()),
            other => panic!("no listing failure {other}"),
        }),
    };
    let top = scratch.join("top");
    let ended = match get(row, "bound") {
        Value::Null => identity(&top, &paths, shard.as_ref(), listing, &environ),
        seconds => {
            let limit = Duration::from_secs(u64::from(number(seconds)));
            identity_within(&top, &paths, shard.as_ref(), listing, &environ, limit)
        }
    };
    let ended = match ended {
        Ok(()) => ("returned", integer_value(0)),
        Err(error) => ("raised", raised(&error)),
    };
    let ran = match fs::read_to_string(scratch.join("ran")) {
        Ok(marks) => marks.lines().map(text_value).collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("the marks: {error}"),
    };
    let after = members(vec![
        ("ran", Value::Array(ran)),
        ("evidence", state(Path::new(&evidence))),
    ]);
    named(&members(vec![ended, ("after", after)]), scratch)
}

fn expected(row: &Object) -> Value {
    match get(row, "library") {
        Value::Null => {
            let ended = match (row.get("returned"), row.get("raised")) {
                (Some(value), None) => ("returned", value.clone()),
                (None, Some(error)) => ("raised", error.clone()),
                _ => panic!("a row holds returned or raised"),
            };
            members(vec![ended, ("after", bound(get(row, "after")))])
        }
        library => {
            let mut library = object(library).clone();
            if let Some(after) = library.get("after") {
                let after = bound(after);
                library.insert("after", after);
            }
            Value::Object(library)
        }
    }
}

fn bound(after: &Value) -> Value {
    let mut after = object(after).clone();
    let digest = crate::judges::digest("judge_quint").expect("the judge's digest");
    let Some(Value::Object(evidence)) = after.get_mut("evidence") else {
        return Value::Object(after);
    };
    let Some(Value::Object(entries)) = evidence.get_mut("entries") else {
        return Value::Object(after);
    };
    let Some(Value::Object(identity)) = entries.get_mut("identity.json") else {
        return Value::Object(after);
    };
    let Some(Value::String(text)) = identity.get_mut("text") else {
        return Value::Object(after);
    };
    let Ok(Value::Object(mut record)) = json::parse_unique(text.to_str().expect("UTF-8")) else {
        panic!("a recorded identity.json is a JSON object");
    };
    if let Some(Value::Object(models)) = record.get_mut("models") {
        models.insert("judge_quint", Value::String(Text::from(digest)));
    }
    let mut written = json::indented_by_nonfinite(&Value::Object(record), 2);
    written.push('\n');
    *text = Text::from(written);
    if let Some(Value::Object(pins)) = entries.get_mut("pins.txt")
        && let Some(Value::String(text)) = pins.get_mut("text")
    {
        text.push_str(&format!(
            "- crates/kestrike-tools/src/judge_quint sha256 {digest}\n"
        ));
    }
    Value::Object(after)
}

fn difference(row: &Object) -> Option<&str> {
    match get(row, "difference") {
        Value::Null => None,
        said => Some(string(said)),
    }
}

/// `unworded` is an outcome with its error's sentence removed: the class, the exit status, an
/// operating-system error's number and what stands behind the call.
fn unworded(outcome: &Value, label: &str) -> Value {
    let mut outcome = object(outcome).clone();
    let Some(Value::Object(raised)) = outcome.get_mut("raised") else {
        panic!("{label}: a `words` row ends with an error");
    };
    let mut kept = Object::new();
    for (key, value) in raised.iter().filter(|(key, _)| *key != "sentence") {
        kept.insert(key.clone(), value.clone());
    }
    *raised = kept;
    Value::Object(outcome)
}

fn label(row: &Object) -> String {
    format!(
        "{} ({}) on {}",
        string(get(row, "case")),
        string(get(row, "rule")),
        json::line(&Value::Object(row.clone()))
    )
}

fn replay_in(row: &Object, scratch: &Path) {
    let label = label(row);
    let found = outcome(row, scratch);
    let wanted = expected(row);
    let (found, wanted) = match difference(row) {
        Some("words") => (unworded(&found, &label), unworded(&wanted, &label)),
        _ => (found, wanted),
    };
    assert_eq!(
        json::line_sorted(&found),
        json::line_sorted(&wanted),
        "{label}"
    );
}

/// Root opens a file of mode 0, so a row that holds one replays only for another user.
fn needs_permissions(row: &Object) -> bool {
    array(get(row, "files"))
        .iter()
        .map(object)
        .any(|entry| entry.get("mode") == Some(&integer_value(0)))
}

fn replayed(rule: &str) {
    let mut ran = 0;
    for row in ruled(rule) {
        if real_uid() == 0 && needs_permissions(row) {
            eprintln!("{}: skipped, since root reads a file of mode 0", label(row));
            continue;
        }
        let scratch = Scratch::new("judge-quint-identity");
        replay_in(row, &scratch.0);
        ran += 1;
    }
    assert!(ran > 0, "every row of the rule {rule} was skipped");
}

#[test]
fn the_identity_binds_the_whole_apalache_distribution() {
    replayed("distribution");
}

#[test]
fn a_shard_identity_names_its_run_by_kind() {
    replayed("run");
}

#[test]
fn an_unsharded_identity_reads_no_run() {
    replayed("unsharded");
}

#[test]
fn a_shard_identity_under_no_one_run_is_refused_before_a_tool_runs() {
    replayed("refused");
}

#[test]
fn the_pin_lines_name_each_tool_and_each_listed_file_under_quint_in_the_listings_order() {
    replayed("pins");
}

#[test]
fn a_tools_text_is_its_stripped_output_then_error_whatever_its_exit() {
    replayed("output");
}

#[test]
fn a_stream_that_is_no_utf8_is_a_value_error() {
    replayed("decode");
}

#[test]
fn a_tree_that_cannot_be_digested_ends_the_identity_behind_its_tool() {
    replayed("digest");
}

#[test]
fn a_tool_that_cannot_start_is_an_operating_system_error() {
    replayed("start");
}

#[test]
fn the_launched_apalache_is_the_first_assignment_of_the_tag_file_or_null() {
    replayed("tag");
}

#[test]
fn the_modules_root_is_two_levels_above_the_quint_path_as_given() {
    replayed("modules");
}

#[test]
fn each_tree_is_digested_at_its_resolved_path() {
    replayed("tree");
}

#[test]
fn the_evidence_directory_is_made_and_both_files_are_replaced() {
    replayed("evidence");
}

#[test]
fn a_destination_the_writer_refuses_stays_as_it_stood() {
    replayed("writer");
}

#[test]
fn a_link_loop_at_the_output_of_a_shard_is_a_runtime_error() {
    replayed("loop");
}

#[test]
fn a_host_shard_binds_one_read_of_the_registry() {
    replayed("registry");
}

#[test]
fn a_failed_listing_ends_the_identity_behind_the_tools() {
    replayed("listing");
}

#[test]
fn each_tool_runs_with_the_given_environment_the_null_device_and_one_argument() {
    replayed("environment");
}

#[test]
fn a_nul_in_a_path_is_a_value_error() {
    replayed("nul");
}

#[test]
fn a_path_outside_utf8_is_recorded_escaped_and_ends_the_pin_lines() {
    replayed("surrogate");
}

fn alive(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

/// The bound's row starts a `java` that writes its process id and replaces itself with `sleep 2`.
/// Under a bound of one second the capture ends that process and reaps it, so no entry of `/proc`
/// holds its id once the call returns. The control arm runs the same files with no bound: the
/// probe reads that `java` as alive while it sleeps.
#[test]
fn a_tool_past_the_bound_is_ended_and_reaped_and_nothing_is_written() {
    let [row] = ruled("bound")[..] else {
        panic!("one row holds the rule bound");
    };
    let pid = |scratch: &Path| -> Option<u32> {
        let text = fs::read_to_string(scratch.join("java.pid")).ok()?;
        text.trim().parse().ok()
    };
    let control = Scratch::new("judge-quint-identity");
    made(&control.0, get(row, "files"));
    let mut sleeper = std::process::Command::new(control.0.join("jdk/bin/java"))
        .arg("-version")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .spawn()
        .expect("the stand-in starts");
    let started = std::time::Instant::now();
    let id = loop {
        if let Some(id) = pid(&control.0) {
            break id;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the stand-in wrote no process id"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(id, sleeper.id());
    assert!(alive(id), "the probe sees a stand-in that sleeps");
    sleeper.wait().expect("the stand-in ends by itself");
    assert!(!alive(id), "the probe sees no reaped stand-in");

    let scratch = Scratch::new("judge-quint-identity");
    replay_in(row, &scratch.0);
    let id = pid(&scratch.0).expect("the stand-in ran and wrote its process id");
    assert!(!alive(id), "the capture ended and reaped process {id}");
}

/// The case that holds the bound's row reads the row itself, since it probes the row's process.
const BOUND_CASE: &str = "\n    let [row] = ruled(\"bound\")[..] else {\n";

#[test]
fn the_rows_hold_exactly_the_listed_rules() {
    let mut found: Vec<&str> = rows().map(|row| string(get(row, "rule"))).collect();
    found.sort_unstable();
    found.dedup();
    let listed: Vec<&str> = RULES.iter().map(|(rule, _)| *rule).collect();
    assert_eq!(found, listed);
}

#[test]
fn each_listed_rule_has_its_count_of_rows_and_one_case_that_replays_them() {
    let source = include_str!("identity_tests.rs");
    assert!(!source.contains(concat!("#[", "ignore")));
    for (rule, count) in RULES {
        assert_eq!(ruled(rule).len(), count, "the rows of {rule}");
        let call = match rule {
            "bound" => BOUND_CASE.to_owned(),
            rule => format!("\n    replayed({rule:?});\n"),
        };
        let at = source
            .find(&call)
            .unwrap_or_else(|| panic!("no case calls {call}"));
        let case = source[..at]
            .rfind("\n}\n")
            .expect("an item ahead of the case");
        let head = &source[case..at];
        assert!(
            head.contains("\n#[test]\nfn ") && head.matches("\nfn ").count() == 1,
            "{call} stands in no case"
        );
        assert_eq!(
            source.matches(&call).count(),
            1,
            "the cases that call {call}"
        );
    }
}

#[test]
fn each_row_names_the_self_test_case_it_was_recorded_for_or_composed() {
    let mut cases: Vec<&str> = rows().map(|row| string(get(row, "case"))).collect();
    cases.sort_unstable();
    cases.dedup();
    assert_eq!(
        cases,
        [
            "a_shard_identity_names_its_run_by_kind",
            "a_shard_identity_under_no_one_run_is_refused_before_a_tool_runs",
            "an_unsharded_identity_reads_no_run",
            "composed",
            "the_identity_binds_the_whole_apalache_distribution",
        ]
    );
}

fn raised_of(outcome: &Value) -> Option<&Object> {
    object(outcome).get("raised").map(object)
}

/// A row states its difference from the script or none. `words` stands for an error whose class,
/// exit status and effects are the script's and whose sentence is the library's own. `bound`,
/// `read` and `writer` record the library's result: under a bound the script lacks, for a read
/// the library refuses, and for the writer's sentence, which names the path as a text where the
/// script's names it as `PosixPath('<path>')`.
#[test]
fn every_row_holds_one_result_and_a_stated_difference_or_none() {
    for row in rows() {
        let label = label(row);
        assert!(
            row.get("returned").is_some() != row.get("raised").is_some(),
            "{label}: a row holds the script's result once"
        );
        let library = match get(row, "library") {
            Value::Null => None,
            library => Some(library),
        };
        let bounded = !matches!(get(row, "bound"), Value::Null);
        assert_eq!(bounded, string(get(row, "rule")) == "bound", "{label}");
        match (difference(row), library) {
            (None, None) => {}
            (Some("words"), None) => {
                assert!(row.get("raised").is_some(), "{label}: a script's error")
            }
            (Some("bound"), Some(library)) => {
                assert!(bounded && raised_of(library).is_some(), "{label}");
            }
            (Some("read"), Some(library)) => {
                let raised = raised_of(library).expect("the library refuses the read");
                assert_eq!(string(get(raised, "class")), "Refusal", "{label}");
                assert_eq!(get(raised, "exit"), &integer_value(2), "{label}");
                let sentence = string(get(raised, "sentence"));
                assert!(
                    sentence.ends_with(" is a symbolic link")
                        || sentence.ends_with(" is no regular file"),
                    "{label}"
                );
            }
            (Some("writer"), Some(library)) => {
                let script = object(get(row, "raised"));
                let ours = raised_of(library).expect("the library's refusal");
                let recorded = string(get(script, "sentence"));
                let (lead, rest) = recorded
                    .split_once("PosixPath('")
                    .expect("the script names the path as PosixPath");
                let (path, tail) = rest.split_once("')").expect("the path's end");
                assert_eq!(
                    string(get(ours, "sentence")),
                    format!("{lead}'{path}'{tail}"),
                    "{label}"
                );
                for key in ["class", "code", "completion", "exit"] {
                    assert_eq!(get(ours, key), get(script, key), "{label}: {key}");
                }
                assert_eq!(
                    json::line_sorted(get(object(library), "after")),
                    json::line_sorted(get(row, "after")),
                    "{label}"
                );
            }
            (difference, library) => panic!(
                "{label}: {difference:?} with the library's result {library:?} is no stated \
                 difference"
            ),
        }
    }
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const LOADED: [&str; 2] = ["scripts/hit-gate.py", "scripts/judge-verus.py"];

#[test]
fn the_recorded_head_names_its_commit_release_command_method_and_blobs() {
    let head = object(get(&DOCUMENT, "recorded"));
    let keys: Vec<String> = head.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["commit", "python", "command", "method", "blobs"]);
    let commit = string(get(head, "commit"));
    assert!(
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{commit}"
    );
    assert!(string(get(head, "python")).starts_with("3.9."));
    assert!(string(get(head, "command")).starts_with("python3 -I -B "));
    let blobs: Vec<String> = object(get(head, "blobs"))
        .iter()
        .map(|(path, _)| path.to_string())
        .collect();
    assert_eq!(blobs, ["scripts/judge-quint.py", LOADED[0], LOADED[1]]);
}

/// The rows were recorded through the two files the script loads for a tree's digest and for a
/// write. While either stands in the tree, its blob is the recorded one.
#[test]
fn the_recorded_blobs_of_the_loaded_scripts_are_the_blobs_in_the_tree() {
    let blobs = object(get(object(get(&DOCUMENT, "recorded")), "blobs"));
    for path in LOADED {
        let script = match fs::read(top().join(path)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => panic!("{path}: {error}"),
        };
        let wanted = super::live_script_blob(path, string(get(blobs, path)));
        assert_eq!(wanted, blob_id::<Sha1>(&script), "{path}");
    }
}

/// `pins.txt` holds the literal scratch path, its double quote and its character outside ASCII
/// included; `identity.json` holds the JSON string form, which escapes the double quote.
#[test]
fn the_scratch_path_maps_to_its_marker_as_written_and_as_a_json_string_writes_it() {
    let scratch = Path::new("/s/a\"\u{e9}b");
    let record = json::line(&text_value("/s/a\"\u{e9}b/evidence"));
    assert_eq!(
        named(&text_value(record.as_str()), scratch),
        text_value("\"<scratch>/evidence\"")
    );
    assert_eq!(
        named(&text_value("java /s/a\"\u{e9}b/jdk"), scratch),
        text_value("java <scratch>/jdk")
    );
}
