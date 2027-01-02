//! The cases hold [`common_checks`] and [`check_result`] to a made case of each kind: a view with values
//! written here, the case's files in a scratch directory and a result that passes, each edited one
//! member, one file or one answer of the view at a time.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::result::{Checked, RunnerView, check_result, common_checks};
use crate::genmc::case::tests::socket_at;
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Integer, Object, Value};
use crate::judge_tlc::DeclaredJar;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::quint_check::{Case, CaseFields, Command, Expected};
use crate::text::Text;

const QUINT: &str = "/opt/quint/bin/quint";
const ROOT: &str = "/producer";
const MODEL: &str = "module m {}\n";
const INSTANCE: &str = "module c { import m.* }\n";

fn quoted(text: impl Into<Text>) -> Value {
    Value::String(text.into())
}

fn parsed(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn object(text: &str) -> Object {
    match parsed(text) {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

fn created(path: &Path) -> File {
    File::create_new(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// A case of each kind [`check_result`] tells apart, named for its kind: `loop` violates a temporal
/// property with a loop, and `committed` replays committed traces.
fn case(kind: &str) -> Case {
    let mut fields = CaseFields::new(kind);
    let (invariant, temporal) = (Some("safety".to_owned()), Some("progress".to_owned()));
    match kind {
        "typecheck" => (fields.command, fields.temporal) = (Command::Typecheck, temporal),
        "simulation" => (fields.command, fields.invariant) = (Command::Simulate, invariant),
        "replay" | "committed" => fields.command = Command::Replay,
        "passing" => fields.invariant = invariant,
        "violation" => {
            (fields.invariant, fields.expected) = (invariant, Expected::Violation);
        }
        "loop" => {
            (fields.temporal, fields.expected) = (temporal, Expected::Violation);
            fields.lasso = true;
        }
        other => panic!("no kind {other}"),
    }
    Case::try_from(fields).expect("the case validates")
}

/// The members of a passing result of `kind` behind those every result holds, and the port.
fn stated(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "typecheck" => ("null", "{}"),
        "simulation" => (
            "null",
            r#"{"traces": 400, "lengths": {"max": 9, "average": 4.5}, "witnessed": {"w1": 1, "w2": 0}}"#,
        ),
        "replay" => (
            "null",
            r#"{"traces": 3, "actions": 4, "longest": 2, "per_action": {"init": 3, "step": 1}}"#,
        ),
        "committed" => ("null", r#"{"traces": 2, "actions": 36}"#),
        "passing" => ("40000", r#"{"states": [9, 7, 0], "depth": 5}"#),
        "violation" => ("40000", r#"{"states": [9, 7, 1], "trace": 4}"#),
        "loop" => (
            "40000",
            r#"{"tools_jar": "ee", "states": [9, 7, 1], "depth": 5, "trace": 4, "lasso": [2, 3]}"#,
        ),
        other => panic!("no kind {other}"),
    }
}

/// The line in which the TLC of the declared jar names its version, and the log of the case with a temporal
/// property.
const JAR_BANNER: &str = "TLC2 Version 9 (rev: 0a1)";
const LOOP_LOG: &str = "a log\nTLC2 Version 9 (rev: 0a1)\n";

type Fault = fn() -> Error;

/// A view whose answers are its fields. `faults` names each method that fails, with its error.
/// `judged` keeps each log and exit status that `judge` receives, and `judge` writes over the log's
/// file, so a second read of it gives another text.
struct View {
    facts: Object,
    inputs: Vec<(String, String)>,
    actions: Vec<String>,
    samples: &'static str,
    witnesses: Vec<String>,
    faults: Vec<(&'static str, Fault)>,
    judged: RefCell<Vec<(String, String)>>,
    log: PathBuf,
}

impl View {
    fn answer<T>(&self, method: &str, value: T) -> Result<T, Error> {
        match self.faults.iter().find(|(named, _)| *named == method) {
            Some((_, error)) => Err(error()),
            None => Ok(value),
        }
    }
}

impl RunnerView for View {
    fn command(
        &self,
        _: &Case,
        quint: &Path,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let port = port.map_or("none".to_owned(), |port| port.to_string());
        let words = ["run", directory.to_str().unwrap(), &port];
        let words = std::iter::once(quint.to_str().unwrap()).chain(words);
        self.answer("command", words.map(Text::from).collect())
    }

    fn inputs(&self, _: &Case) -> Result<Vec<(String, String)>, Error> {
        self.answer("inputs", self.inputs.clone())
    }

    fn judge(&self, _: &Case, log: &str, returncode: &Integer) -> Result<Object, Error> {
        let mut judged = self.judged.borrow_mut();
        judged.push((log.to_owned(), returncode.to_string()));
        fs::write(&self.log, "written behind the judgment\n").expect("the log is written again");
        self.answer("judge", self.facts.clone())
    }

    fn tools_jar(&self) -> Result<DeclaredJar, Error> {
        let (sha256, banner) = ("ee".into(), JAR_BANNER.into());
        self.answer("tools_jar", DeclaredJar { sha256, banner })
    }

    fn constants(&self, _: &Case) -> Result<Object, Error> {
        self.answer("constants", object(r#"{"BOUND": "7"}"#))
    }

    fn replays(&self, case: &Case) -> Result<bool, Error> {
        self.answer("replays", case.fields().name == "committed")
    }

    fn replay_traces(&self) -> u64 {
        3
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        self.answer("replay_actions", self.actions.clone())
    }

    fn samples(&self) -> String {
        self.samples.into()
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        self.answer("witnesses", self.witnesses.clone())
    }
}

/// A case with evidence that passes: its files under `quint/<name>` of the scratch directory, the
/// view and the result.
struct Made {
    scratch: Scratch,
    case: Case,
    view: View,
    result: Object,
    pin: Option<Object>,
    producer: &'static str,
    shard: bool,
}

fn made(kind: &str) -> Made {
    let scratch = Scratch::new("judge-quint-result");
    let directory = scratch.0.join("quint").join(kind);
    fs::create_dir_all(&directory).expect("the case directory is made");
    for (file, text) in [
        ("m.qnt", MODEL),
        ("case.qnt", INSTANCE),
        (
            "quint.log",
            if kind == "loop" { LOOP_LOG } else { "a log\n" },
        ),
    ] {
        let mut file = created(&directory.join(file));
        file.write_all(text.as_bytes())
            .expect("the file is written");
    }
    let (case, (port, members)) = (case(kind), stated(kind));
    let passes = case.fields().expected == Expected::Ok;
    let (outcome, exit) = if passes { ("ok", 0) } else { ("violation", 12) };
    let named = port.replace("null", "none");
    let mut result = object(&format!(
        r#"{{"expected": "{outcome}", "command": ["run", "{ROOT}", "{named}"], "returncode": {exit}, "port": {port}, "seconds": 1.5, "inputs": {{"m.qnt": "{}", "case.qnt": "{}"}}}}"#,
        hexdigest(MODEL.as_bytes()),
        hexdigest(INSTANCE.as_bytes()),
    ));
    for (member, value) in object(members).iter() {
        result.insert(member.clone(), value.clone());
    }
    let mut facts = Object::new();
    if let Some(states) = result.get("states") {
        facts.insert("states", states.clone());
    }
    let owned = |names: [&str; 2]| names.map(str::to_owned).to_vec();
    let view = View {
        facts,
        inputs: vec![
            ("m.qnt".into(), MODEL.into()),
            ("case.qnt".into(), INSTANCE.into()),
        ],
        actions: owned(["init", "step"]),
        samples: "400",
        witnesses: owned(["w2", "w1"]),
        faults: Vec::new(),
        judged: RefCell::default(),
        log: directory.join("quint.log"),
    };
    Made {
        scratch,
        case,
        view,
        result,
        pin: Some(object(r#"{"outcome": "ok safety", "distinct": 7}"#)),
        producer: ROOT,
        shard: false,
    }
}

impl Made {
    fn directory(&self) -> PathBuf {
        self.scratch.0.join("quint").join(&self.case.fields().name)
    }

    /// Sets each member of the result to the JSON text beside it, or takes it out for an empty text.
    fn set(&mut self, edits: &[(&str, &str)]) {
        for (member, value) in edits {
            if value.is_empty() {
                self.result.remove(member).expect("the member stands");
            } else {
                self.result.insert(*member, parsed(value));
            }
        }
    }

    fn fails(&mut self, method: &'static str, error: Fault) {
        self.view.faults.push((method, error));
    }

    fn result(&self) -> Result<super::result::Credited, Error> {
        check_result(
            &self.view,
            &self.case,
            &self.result,
            &self.scratch.0.join("quint"),
            Path::new(&self.case.fields().name),
            Path::new(QUINT),
            self.pin.as_ref(),
            Path::new(self.producer),
            self.shard,
        )
    }

    /// The bounds behind `command`, `seconds` and `constants`, or the error as [`worded`] writes it.
    fn judged(&self) -> Result<String, String> {
        let credited = self.result().map_err(|error| self.worded(&error))?;
        let line = json::line(&Value::Object(credited.bounds().clone()));
        let opened = format!(
            r#"{{"command": "{}", "seconds": {}, "constants": {{"BOUND": "7"}}"#,
            self.case.fields().command.name(),
            json::line(
                self.result
                    .get("seconds")
                    .expect("a passing result's seconds")
            ),
        );
        let rest = line.strip_prefix(&opened);
        let rest = rest.unwrap_or_else(|| panic!("{line} opens with {opened}"));
        Ok(rest
            .trim_start_matches(", ")
            .trim_end_matches('}')
            .to_owned())
    }

    /// The error's class and its text, with `{dir}` for the case's directory.
    fn worded(&self, error: &Error) -> String {
        let class = match error {
            Error::Refusal(refusal) => match refusal.code() {
                Code::Mismatch => "mismatch",
                Code::ToolFailure => "tool failure",
                other => panic!("{other:?}: {error}"),
            },
            Error::Value(_) => "value",
            Error::Runtime(_) | Error::Loop(_) => "runtime",
            Error::Os(_) => "os",
            Error::Key(_) => "key",
            Error::Type(_) => "type",
            Error::Index(_) => "index",
        };
        let directory = self.directory();
        let text = error.to_string();
        let text = text.replace(directory.to_str().expect("a UTF-8 path"), "{dir}");
        format!("{class}: {text}")
    }
}

/// The judgment of the passing evidence of `kind` with `edits` made to its result.
fn edited(kind: &str, edits: &[(&str, &str)]) -> Result<String, String> {
    let mut made = made(kind);
    made.set(edits);
    made.judged()
}

/// The judgment of the passing evidence of `kind` behind `change`.
fn changed(kind: &str, change: impl FnOnce(&mut Made)) -> Result<String, String> {
    let mut made = made(kind);
    change(&mut made);
    made.judged()
}

/// Holds each row's edits of a passing result of `kind` to the refusal beside them.
fn refuses(kind: &str, rows: &[(&[(&str, &str)], &str)]) {
    for (edits, refusal) in rows {
        assert_eq!(edited(kind, edits), Err((*refusal).to_owned()), "{edits:?}");
    }
}

/// The digest is that of the log with each CR LF and CR read as a line feed, the text `judge`
/// receives with the result's exit status, and the log is read once.
#[test]
fn a_passing_result_gives_its_kind_s_bounds_and_the_digest_of_the_log_the_runner_judged() {
    for (kind, bounds) in [
        ("typecheck", ""),
        (
            "simulation",
            r#""traces": 400, "lengths": {"max": 9, "average": 4.5}, "witnessed": {"w1": 1, "w2": 0}"#,
        ),
        (
            "replay",
            r#""traces": 3, "actions": 4, "longest": 2, "per_action": {"init": 3, "step": 1}"#,
        ),
        ("committed", r#""traces": 2, "actions": 36"#),
        ("passing", r#""distinct": 7, "depth": 5"#),
        ("violation", r#""distinct": 7, "depth": null, "trace": 4"#),
        (
            "loop",
            r#""distinct": 7, "depth": 5, "trace": 4, "lasso": [2, 3]"#,
        ),
    ] {
        for shard in [false, true] {
            let bounds = bounds.trim_end_matches('}');
            let judged = changed(kind, |made| made.shard = shard);
            assert_eq!(judged.as_deref(), Ok(bounds), "{kind}");
        }
    }
    for exit in ["12", "-1", "137"] {
        let mut made = made("violation");
        made.set(&[("returncode", exit)]);
        fs::write(&made.view.log, "one\r\ntwo\rthree\n").expect("the log is written");
        let credited = made.result().expect("the evidence passes");
        let log = "one\ntwo\nthree\n";
        assert_eq!(credited.digest(), hexdigest(log.as_bytes()));
        assert_eq!(
            *made.view.judged.borrow(),
            [(log.to_owned(), exit.to_owned())]
        );
    }
    for seconds in ["0", "1.7976931348623157e308"] {
        assert_eq!(
            edited("typecheck", &[("seconds", seconds)]),
            Ok(String::new())
        );
    }
}

#[test]
fn a_port_other_than_a_tlc_case_s_own_integer_is_a_mismatch() {
    let refusal = |kind: &str, port: &str| {
        Err(format!(
            "mismatch: {kind} names port {port}; a TLC case requires its own integer port; other \
             cases require none"
        ))
    };
    for (port, written) in [
        ("null", "None"),
        ("", "None"),
        ("true", "True"),
        ("0", "0"),
        ("65536", "65536"),
        ("-1", "-1"),
        ("1234.0", "1234.0"),
        (r#""40000""#, "'40000'"),
    ] {
        let edits = [("port", port), ("expected", r#""other""#)];
        assert_eq!(edited("passing", &edits), refusal("passing", written));
    }
    for kind in ["typecheck", "simulation", "replay"] {
        assert_eq!(edited(kind, &[("port", "40000")]), refusal(kind, "40000"));
    }
    assert_eq!(edited("typecheck", &[("port", "")]), Ok(String::new()));
    for port in ["1", "65535"] {
        let command = format!(r#"["run", "{ROOT}", "{port}"]"#);
        let judged = edited("passing", &[("port", port), ("command", &command)]);
        assert_eq!(judged.as_deref(), Ok(r#""distinct": 7, "depth": 5"#));
    }
}

#[test]
fn a_jar_other_than_the_declared_one_of_a_temporal_case_and_any_of_another_case_is_a_tool_failure()
{
    for (kind, jar, ran, declared) in [
        ("loop", "", "None", "'ee'"),
        ("loop", r#""ff""#, "'ff'", "'ee'"),
        ("passing", r#""ee""#, "'ee'", "None"),
        ("typecheck", r#""ee""#, "'ee'", "None"),
    ] {
        let refusal =
            format!("tool failure: {kind} ran under the TLA+ tools jar {ran}, declared {declared}");
        assert_eq!(edited(kind, &[("tools_jar", jar)]), Err(refusal), "{kind}");
    }
    let unnamed = changed("passing", |made| {
        let mut fields = made.case.fields().clone();
        fields.temporal = Some(String::new());
        made.case = Case::try_from(fields).expect("an empty name counts as unset");
    });
    assert_eq!(unnamed.as_deref(), Ok(r#""distinct": 7, "depth": 5"#));
}

/// The TLC inside Apalache names the minute of its start and no revision. A result can name the declared jar
/// beside such a log.
#[test]
fn a_temporal_case_s_log_names_the_declared_jar_s_tlc_and_no_other() {
    let logged = |kind: &str, log: &str| {
        changed(kind, |made| {
            fs::write(made.directory().join("quint.log"), log).expect("the log is written");
        })
    };
    let own = JAR_BANNER;
    let other = "TLC2 Version 2026.12.31.075051";
    let long = "9".repeat(1 << 20);
    for (log, held) in [
        ("a log\n".to_owned(), "no line of a TLC version".to_owned()),
        (format!("{other}\n"), format!("'{other}'")),
        (format!("{own}\n{other}\n"), format!("'{other}'")),
        (format!("{own}\nthen {other}\n"), format!("'{other}'")),
        (format!("{own} \n"), format!("'{own} '")),
        (
            format!("TLC2 Version {long}\n"),
            format!("'TLC2 Version {}'", "9".repeat(87)),
        ),
    ] {
        let refusal = format!("tool failure: loop: quint.log holds {held}, declared '{own}'");
        assert_eq!(logged("loop", &log), Err(refusal), "{held}");
    }
    assert!(logged("loop", &format!("{own}\r\na log\n")).is_ok());
    assert!(logged("loop", &format!("{own}\na log\n{own}\n")).is_ok());
    assert!(logged("passing", &format!("{other}\n")).is_ok());
}

/// The outcome is read ahead of the view's command, and the command ahead of the exit status.
#[test]
fn another_outcome_command_or_exit_status_is_a_mismatch() {
    let ran = "mismatch: passing ran ['run', '/producer', '40000'] for";
    let other = format!("{ran} 'violation', declared 'ok'");
    let absent = format!("{ran} None, declared 'ok'");
    refuses(
        "passing",
        &[
            (
                &[("expected", r#""violation""#), ("returncode", "1")],
                &other,
            ),
            (&[("expected", "")], &absent),
            (
                &[
                    ("command", r#"["run", "/producer", "40001"]"#),
                    ("returncode", "1"),
                ],
                "mismatch: passing ran ['run', '/producer', '40001'] for 'ok', declared 'ok'",
            ),
            (
                &[("command", "")],
                "mismatch: passing ran None for 'ok', declared 'ok'",
            ),
            (
                &[("returncode", "1")],
                "mismatch: passing exited 1 for a declared 'ok'",
            ),
            (
                &[("returncode", "0.0"), ("inputs", "")],
                "mismatch: passing records exit status 0.0, not an integer",
            ),
            (
                &[("returncode", "false")],
                "mismatch: passing records exit status False, not an integer",
            ),
            (
                &[("returncode", "")],
                "mismatch: passing records exit status None, not an integer",
            ),
        ],
    );
    refuses(
        "violation",
        &[(
            &[("returncode", "0"), ("inputs", "")],
            "mismatch: violation exited 0 for a declared 'violation'",
        )],
    );
    let dropped = || Error::Value("the command drops the step".into());
    let refused = changed("passing", |made| made.fails("command", dropped));
    assert_eq!(refused, Err("value: the command drops the step".into()));
    let first = changed("passing", |made| {
        made.fails("command", dropped);
        made.set(&[("expected", r#""violation""#)]);
    });
    assert_eq!(first, Err(other));
}

/// The runner puts `bin` of the case's directory ahead on the `PATH` of a replay and of a TLC case with a temporal
/// property, so it starts neither where the directory's path holds a colon, and no run left such evidence. The path is
/// the one that the producer recorded. A case of another kind runs under such a path, the typecheck among them, which
/// declares a temporal property that no TLC checks. The refusal stands behind the one of a command that differs, and
/// ahead of the exit status.
#[test]
fn a_replay_or_a_temporal_case_of_a_producer_s_directory_that_holds_a_colon_is_a_mismatch() {
    let colon = "/build/a:b/quint/case";
    let under = |kind: &str, edits: &[(&str, &str)]| {
        changed(kind, |made| {
            let port = stated(kind).0.replace("null", "none");
            let command = format!(r#"["run", "{colon}", "{port}"]"#);
            made.producer = colon;
            made.set(&[("command", &command)]);
            made.set(edits);
        })
    };
    for kind in ["replay", "committed", "loop"] {
        let refusal = format!(
            "mismatch: {kind}: \"{colon}\": holds a colon, so its bin cannot be one entry of the case's PATH"
        );
        assert_eq!(under(kind, &[]), Err(refusal.clone()));
        assert_eq!(under(kind, &[("returncode", "")]), Err(refusal));
        let other = [("command", r#"["run", "/producer", "none"]"#)];
        let ran = under(kind, &other).unwrap_err();
        assert!(ran.starts_with(&format!("mismatch: {kind} ran ")), "{ran}");
    }
    for kind in ["typecheck", "simulation", "passing", "violation"] {
        assert_eq!(under(kind, &[]), edited(kind, &[]), "{kind}");
    }
}

#[test]
fn input_digests_other_than_the_runner_s_are_a_tool_failure() {
    let other = "tool failure: passing checked a model or an instance other than the runner's";
    let (model, instance) = (hexdigest(MODEL.as_bytes()), hexdigest(INSTANCE.as_bytes()));
    let third = format!(r#"{{"m.qnt": "{model}", "case.qnt": "{instance}", "x.qnt": "{model}"}}"#);
    let swapped = format!(r#"{{"m.qnt": "{model}", "case.qnt": "{model}"}}"#);
    let one = format!(r#"{{"m.qnt": "{model}"}}"#);
    for inputs in [third.as_str(), &swapped, &one, ""] {
        let judged = changed("passing", |made| {
            made.set(&[("inputs", inputs)]);
            (made.shard, made.view.inputs[0].1) = (true, MODEL.into());
            fs::remove_dir_all(made.directory()).expect("the case's files leave");
        });
        assert_eq!(judged, Err(other.into()), "{inputs}");
    }
    let reversed = format!(r#"{{"case.qnt": "{instance}", "m.qnt": "{model}"}}"#);
    edited("passing", &[("inputs", &reversed)]).expect("the digests agree by name");
    let settings = || Error::Value("settings name no constant".into());
    let refused = changed("passing", |made| made.fails("inputs", settings));
    let sentence = "tool failure: passing: settings name no constant";
    assert_eq!(refused, Err(sentence.into()));
    let absent = || Error::Os(io::ErrorKind::NotFound.into());
    let raised = changed("passing", |made| made.fails("inputs", absent));
    assert_eq!(raised, Err("os: entity not found".into()));
}

/// A link that stands for the case's directory or for one of its files, with a copy of what it
/// replaces as its target.
fn linked(made: &Made, file: &str) {
    let (path, target) = (made.directory().join(file), made.scratch.0.join("target"));
    let path = path.components().collect::<PathBuf>();
    fs::rename(&path, &target).expect("the entry moves");
    symlink(&target, &path).expect("the link is made");
}

/// A shard's links are refused ahead of every read, so an absent file beside a link changes nothing.
/// Outside a shard a link is refused where the file behind it is read.
#[test]
fn a_link_among_a_case_s_files_is_refused() {
    let sentence = "tool failure: passing: a case artifact contains a symbolic link";
    for file in ["", "m.qnt", "case.qnt", "quint.log"] {
        let shard = changed("passing", |made| {
            made.shard = true;
            linked(made, file);
            if file == "quint.log" {
                fs::remove_file(made.directory().join("m.qnt")).expect("the input leaves");
            }
        });
        assert_eq!(shard, Err(sentence.into()), "{file:?}");
        let single = changed("passing", |made| linked(made, file));
        let read = match file {
            "quint.log" => "mismatch: passing: raw evidence refused: ",
            "case.qnt" => "tool failure: passing retains no case.qnt: ",
            _ => "tool failure: passing retains no m.qnt: ",
        };
        let refusal = single.expect_err("a link is refused");
        assert!(refusal.starts_with(read), "{file:?}: {refusal}");
    }
    let named = changed("passing", |made| {
        let long = "n".repeat(300);
        made.shard = true;
        made.view.inputs[1].0.clone_from(&long);
        let mut inputs = Object::new();
        for (file, text) in &made.view.inputs {
            inputs.insert(file.as_str(), quoted(hexdigest(text.as_bytes())));
        }
        made.result.insert("inputs", Value::Object(inputs));
    });
    let refusal = named.expect_err("a name past the limit is refused");
    assert!(refusal.starts_with("os: "), "{refusal}");
}

/// An input that cannot be read, or whose bytes differ from the runner's text, is a tool failure, and
/// a log that cannot be read a mismatch. The inputs are read ahead of the log.
#[test]
fn a_retained_file_that_is_unreadable_or_another_text_is_refused() {
    let replaced = |file: &str, made: &Made, entry: &str| {
        let path = made.directory().join(file);
        fs::remove_file(&path).expect("the file leaves");
        match entry {
            "absent" => {}
            "directory" => fs::create_dir(&path).expect("the directory is made"),
            "socket" => socket_at(&path),
            text => fs::write(&path, text).expect("the file is written"),
        }
    };
    let differs = "tool failure: passing: executed input differs from the declared instance";
    for (file, own) in [("m.qnt", MODEL), ("case.qnt", INSTANCE)] {
        for text in ["another text\n", &own.replace('\n', "\r\n"), ""] {
            let judged = changed("passing", |made| replaced(file, made, text));
            assert_eq!(judged, Err(differs.into()), "{file}: {text:?}");
        }
    }
    let absent = "No such file or directory (os error 2)";
    for entry in ["absent", "directory", "socket"] {
        for (file, lead) in [
            ("m.qnt", "tool failure: passing retains no m.qnt: "),
            ("quint.log", "mismatch: passing: raw evidence refused: "),
        ] {
            let refusal = changed("passing", |made| replaced(file, made, entry));
            let refusal = refusal.expect_err("the entry is refused");
            assert!(refusal.starts_with(lead), "{file}, {entry}: {refusal}");
            let whole = refusal == format!("{lead}{absent}");
            assert_eq!(whole, entry == "absent", "{refusal}");
        }
    }
    let first = changed("passing", |made| {
        replaced("case.qnt", made, "other");
        replaced("quint.log", made, "absent");
    });
    assert_eq!(first, Err(differs.into()));
    let bytes = changed("passing", |made| {
        fs::write(&made.view.log, b"\xff\n").expect("the log is written");
    });
    let sentence = "value: invalid utf-8 sequence of 1 bytes from index 0";
    assert_eq!(bytes, Err(sentence.into()));
}

/// The runner's refusal of a log and its failed read are mismatches, and its other errors stand.
#[test]
fn a_log_that_the_runner_refuses_is_a_mismatch() {
    let lead = "mismatch: passing: raw evidence refused: ";
    let rows: [(Fault, String); 4] = [
        (
            || Error::Runtime("no outcome".into()),
            format!("{lead}no outcome"),
        ),
        (
            || Error::Os(io::ErrorKind::PermissionDenied.into()),
            format!("{lead}permission denied"),
        ),
        (
            || Error::Value("no verdict".into()),
            "value: no verdict".into(),
        ),
        (|| Error::Key("'BOUND'".into()), "key: 'BOUND'".into()),
    ];
    for (error, wanted) in rows {
        let judged = changed("passing", |made| {
            made.fails("judge", error);
            made.set(&[("states", "")]);
        });
        assert_eq!(judged, Err(wanted));
    }
}

/// Each fact equals the result's member of its name by value, so a float of the same value agrees
/// and an absent member agrees with a null.
#[test]
fn a_summary_off_the_log_s_facts_is_a_mismatch_ahead_of_its_seconds() {
    let facts =
        |made: &mut Made| made.view.facts = object(r#"{"states": [9, 7, 0], "depth": null}"#);
    for (edits, agrees) in [
        (&[("depth", "null")][..], true),
        (&[("depth", "")], true),
        (&[("depth", ""), ("states", "[9, 7.0, 0]")], true),
        (&[("depth", "5")], false),
        (&[("depth", "NaN"), ("seconds", "-1")], false),
        (&[("depth", ""), ("states", "[9, 7]")], false),
        (&[("depth", ""), ("states", "")], false),
    ] {
        let judged = changed("passing", |made| {
            facts(made);
            made.set(edits);
        });
        let differs = "mismatch: passing: summary differs from raw evidence";
        assert_eq!(judged.is_ok(), agrees, "{edits:?}: {judged:?}");
        assert!(
            agrees || judged == Err(differs.into()),
            "{edits:?}: {judged:?}"
        );
    }
    for (kind, fact, value) in [
        ("passing", "other", "1"),
        ("committed", "traces", "3"),
        ("committed", "actions", "37"),
        ("replay", "traces", "4"),
        ("replay", "actions", "5"),
        ("replay", "longest", "3"),
        ("replay", "per_action", r#"{"init": 3, "step": 2}"#),
        ("simulation", "traces", "401"),
        ("simulation", "lengths", r#"{"max": 9, "average": 4.0}"#),
        ("simulation", "witnessed", r#"{"w1": 2, "w2": 0}"#),
        ("violation", "trace", "5"),
        ("loop", "lasso", "[2, 4]"),
    ] {
        let judged = changed(kind, |made| {
            made.view.facts.insert(fact, parsed(value));
        });
        let differs = format!("mismatch: {kind}: summary differs from raw evidence");
        assert_eq!(judged, Err(differs), "{fact}");
    }
}

#[test]
fn seconds_other_than_a_finite_count_are_a_tool_failure_ahead_of_the_view_s_constants() {
    let above = format!("1{}", "0".repeat(400));
    for (seconds, written) in [
        ("Infinity", "inf"),
        ("NaN", "nan"),
        (&above, &above),
        ("-1.0", "-1.0"),
        (r#""1.0""#, "'1.0'"),
        ("true", "True"),
        ("null", "None"),
        ("", "None"),
    ] {
        let judged = changed("typecheck", |made| {
            made.set(&[("seconds", seconds)]);
            made.fails("constants", || Error::Key("'session'".into()));
        });
        let sentence = format!(
            "tool failure: malformed evidence: typecheck records {written} seconds, not a finite \
             count at or above zero"
        );
        assert_eq!(judged, Err(sentence));
    }
    for method in ["constants", "replays"] {
        let judged = changed("loop", |made| {
            made.fails(method, || Error::Key("'session'".into()));
            made.set(&[("lasso", "")]);
        });
        assert_eq!(judged, Err("key: 'session'".into()), "{method}");
    }
}

#[test]
fn a_replay_of_committed_traces_reports_its_traces_and_actions_as_they_stand() {
    let judged = edited("committed", &[("traces", "2.0"), ("actions", "[]")]);
    assert_eq!(judged.as_deref(), Ok(r#""traces": 2.0, "actions": []"#));
    refuses(
        "committed",
        &[
            (&[("traces", ""), ("actions", "")], "key: 'traces'"),
            (&[("actions", "")], "key: 'actions'"),
        ],
    );
}

/// The four conditions are read in this order: the traces, the longest, the actions, each action.
#[test]
fn a_connect_replay_short_of_a_condition_is_a_mismatch() {
    let own = "{'init': 3, 'step': 1}";
    for (edits, traces, actions, reached) in [
        (
            &[("traces", "2"), ("actions", r#""many""#)][..],
            "2",
            "many",
            own,
        ),
        (&[("traces", "4")], "4", "4", own),
        (&[("traces", r#""3""#)], "3", "4", own),
        (&[("traces", "")], "None", "4", own),
        (
            &[("longest", "0"), ("actions", r#""many""#)],
            "3",
            "many",
            own,
        ),
        (&[("longest", "")], "3", "4", own),
        (&[("actions", "3"), ("per_action", "[1]")], "3", "3", "[1]"),
        (&[("actions", "2")], "3", "2", own),
        (&[("actions", "")], "3", "None", own),
        (
            &[("per_action", r#"{"init": 3, "step": 0}"#)],
            "3",
            "4",
            "{'init': 3, 'step': 0}",
        ),
        (
            &[("per_action", r#"{"init": 3, "step": false}"#)],
            "3",
            "4",
            "{'init': 3, 'step': False}",
        ),
        (&[("per_action", r#"{"step": 1}"#)], "3", "4", "{'step': 1}"),
        (&[("per_action", "")], "3", "4", "{}"),
    ] {
        let sentence = format!(
            "mismatch: replay replayed {traces} traces of {actions} actions reaching {reached}, \
             declared 3 traces reaching every action"
        );
        assert_eq!(edited("replay", edits), Err(sentence), "{edits:?}");
    }
    refuses(
        "replay",
        &[
            (
                &[("actions", r#""many""#), ("per_action", "[1]")],
                "type: 'many' and 3 have no order",
            ),
            (
                &[("per_action", "[1]")],
                "type: the member init of a value that is no object",
            ),
        ],
    );
    let whole = [
        ("traces", "3.0"),
        ("actions", "3.5"),
        ("longest", r#""x""#),
        ("per_action", r#"{"step": "0", "init": null, "pause": 0}"#),
    ];
    let bounds = r#""traces": 3.0, "actions": 3.5, "longest": "x", "per_action": {"step": "0", "init": null, "pause": 0"#;
    assert_eq!(edited("replay", &whole).as_deref(), Ok(bounds));
    let none = changed("replay", |made| {
        made.view.actions.clear();
        made.set(&[("per_action", "0")]);
    });
    let bounds = r#""traces": 3, "actions": 4, "longest": 2, "per_action": {"#;
    assert_eq!(none.as_deref(), Ok(bounds));
    let raised = changed("replay", |made| {
        made.fails("replay_actions", || Error::Runtime("no action".into()));
    });
    assert_eq!(raised, Err("runtime: no action".into()));
}

/// The traces are read ahead of the witnesses, and both ahead of the lengths.
#[test]
fn a_simulation_off_its_samples_or_its_witnesses_is_a_mismatch() {
    for (edits, traces) in [
        (&[("traces", "399"), ("witnessed", "5")][..], "399"),
        (&[("traces", r#""400""#)], "400"),
        (&[("traces", "")], "None"),
        (&[("witnessed", r#"{"w1": 1}"#), ("lengths", "")], "400"),
        (&[("witnessed", r#"{"w1": 1, "w2": 1, "w3": 1}"#)], "400"),
        (&[("witnessed", r#"["w1", "w1"]"#)], "400"),
        (&[("witnessed", r#"["w1", "w1", "w2"]"#)], "400"),
        (&[("witnessed", r#""w1""#)], "400"),
        (&[("witnessed", "")], "400"),
    ] {
        let sentence = format!("mismatch: simulation records {traces} traces or other witnesses");
        assert_eq!(edited("simulation", edits), Err(sentence), "{edits:?}");
    }
    let listed = edited(
        "simulation",
        &[("traces", "400.0"), ("witnessed", r#"["w2", "w1"]"#)],
    );
    let bounds =
        r#""traces": 400.0, "lengths": {"max": 9, "average": 4.5}, "witnessed": ["w2", "w1"]"#;
    assert_eq!(listed.as_deref(), Ok(bounds));
    for (samples, traces) in [
        (" +4_00 ", "400"),
        ("\u{ff14}\u{ff10}\u{ff10}", "400"),
        ("7", "7"),
    ] {
        let judged = changed("simulation", |made| {
            made.view.samples = samples;
            made.set(&[("traces", traces)]);
        });
        assert!(judged.is_ok(), "{samples}: {judged:?}");
    }
    let words = changed("simulation", |made| made.view.samples = "x");
    let sentence = "value: invalid literal for int() with base 10: 'x'";
    assert_eq!(words, Err(sentence.into()));
    let raised = changed("simulation", |made| {
        made.fails("witnesses", || Error::Runtime("no witness".into()));
    });
    assert_eq!(raised, Err("runtime: no witness".into()));
    let none = changed("simulation", |made| {
        made.view.witnesses.clear();
        made.set(&[("witnessed", "")]);
    });
    let bounds = r#""traces": 400, "lengths": {"max": 9, "average": 4.5}, "witnessed": {"#;
    assert_eq!(none.as_deref(), Ok(bounds));
    let counted = "witnessed is not iterable";
    let mixed = "witnessed cannot be sorted: 1 and 'w1' have no order";
    for (witnessed, reason) in [("5", counted), ("true", counted), (r#"["w1", 1]"#, mixed)] {
        let refused = edited("simulation", &[("witnessed", witnessed)]);
        assert_eq!(refused, Err(format!("type: {reason}")), "{witnessed}");
    }
}

#[test]
fn a_simulation_s_average_is_a_finite_number_at_or_above_zero() {
    let lengths = |average: &str| format!(r#"{{"max": 9, "average": {average}}}"#);
    let above = format!("1{}", "0".repeat(400));
    for (average, written) in [
        ("Infinity", "inf"),
        ("NaN", "nan"),
        (&above, &above),
        ("-1.0", "-1.0"),
        ("true", "True"),
        (r#""4.5""#, "'4.5'"),
    ] {
        let sentence = format!(
            "tool failure: malformed evidence: simulation records an average trace length of \
             {written}, not a finite number at or above zero"
        );
        let judged = edited("simulation", &[("lengths", &lengths(average))]);
        assert_eq!(judged, Err(sentence));
    }
    for average in ["0", "-0.0", "1.7976931348623157e308"] {
        let judged = edited("simulation", &[("lengths", &lengths(average))]);
        assert!(judged.is_ok(), "{average}: {judged:?}");
    }
    refuses(
        "simulation",
        &[
            (&[("lengths", "")], "key: 'lengths'"),
            (&[("lengths", "{}")], "key: 'average'"),
            (
                &[("lengths", "[4.5]")],
                "type: the member average of a value that is no object",
            ),
        ],
    );
}

/// A passing check is held to its pin where the judgment has one, a violation to no pin.
#[test]
fn a_tlc_case_is_held_to_its_pin_then_its_counterexample_then_its_loop() {
    let pinned = |kind: &str, pin: Option<&str>, edits: &[(&str, &str)]| {
        changed(kind, |made| {
            made.pin = pin.map(object);
            made.set(edits);
        })
    };
    let passing = r#""distinct": 7, "depth": 5"#;
    let traced = r#""distinct": 7, "depth": null, "trace": 4"#;
    for (kind, pin, bounds) in [
        ("passing", None, passing),
        ("passing", Some(r#"{"distinct": 7.0}"#), passing),
        ("violation", None, traced),
        ("violation", Some(r#"{"distinct": 1}"#), traced),
        ("violation", Some("{}"), traced),
    ] {
        assert_eq!(
            pinned(kind, pin, &[]).as_deref(),
            Ok(bounds),
            "{kind}: {pin:?}"
        );
    }
    let records = "mismatch: passing's quint.log records 7 distinct states, the registry pins";
    for (pin, wanted) in [
        (r#"{"distinct": 8}"#, format!("{records} 8")),
        (r#"{"distinct": "7"}"#, format!("{records} 7")),
        ("{}", "key: 'distinct'".to_owned()),
    ] {
        let lasso = [("lasso", "[1, 2]")];
        assert_eq!(pinned("passing", Some(pin), &lasso), Err(wanted), "{pin}");
    }
    let states = |states: &str| {
        changed("passing", |made| {
            made.pin = None;
            made.view.facts = object(&format!(r#"{{"states": {states}}}"#));
            made.set(&[("states", states)]);
        })
    };
    assert_eq!(
        states(r#""ab""#).as_deref(),
        Ok(r#""distinct": "b", "depth": 5"#)
    );
    let single = "type: the item 1 of a value that is no array, object or text";
    for (value, refusal) in [
        ("[9]", "index: list index out of range"),
        (r#""a""#, "index: string index out of range"),
        (r#"{"1": 7}"#, "key: 1"),
        ("7", single),
        ("null", single),
    ] {
        assert_eq!(states(value), Err(refusal.to_owned()), "{value}");
    }
    let none = changed("violation", |made| {
        made.view.facts = Object::new();
        made.set(&[("trace", "")]);
    });
    assert_eq!(none, Err("key: 'states'".into()));

    let adds = "adds the broken variant's loop";
    for (kind, edits, wanted) in [
        (
            "violation",
            &[("trace", ""), ("lasso", "[1, 2]")][..],
            "records no counterexample",
        ),
        ("violation", &[("trace", "0")], "records no counterexample"),
        ("violation", &[("trace", "[]")], "records no counterexample"),
        ("violation", &[("lasso", "[1, 2]")], adds),
        ("passing", &[("lasso", "[1, 2]")], adds),
        (
            "loop",
            &[("trace", ""), ("lasso", "")],
            "records no counterexample",
        ),
        ("loop", &[("lasso", "")], "lacks the broken variant's loop"),
        (
            "loop",
            &[("lasso", "[]")],
            "lacks the broken variant's loop",
        ),
    ] {
        let sentence = format!("mismatch: {kind} {wanted}");
        assert_eq!(edited(kind, edits), Err(sentence), "{edits:?}");
    }
    for lasso in ["[]", "0", "null"] {
        let judged = edited("violation", &[("lasso", lasso)]);
        assert_eq!(judged.as_deref(), Ok(traced), "{lasso}");
    }
}

struct Bare {
    inputs: Vec<(String, String)>,
}

impl RunnerView for Bare {
    fn command(
        &self,
        _: &Case,
        quint: &Path,
        _: &Path,
        _: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let quint = quint.to_str().expect("the Quint path is UTF-8");
        Ok(vec![Text::from(quint), Text::from("typecheck")])
    }

    fn inputs(&self, _: &Case) -> Result<Vec<(String, String)>, Error> {
        Ok(self.inputs.clone())
    }

    fn judge(&self, _: &Case, _: &str, _: &Integer) -> Result<Object, Error> {
        Ok(Object::new())
    }

    fn constants(&self, _: &Case) -> Result<Object, Error> {
        panic!("constants is called")
    }

    fn replays(&self, _: &Case) -> Result<bool, Error> {
        panic!("replays is called")
    }

    fn replay_traces(&self) -> u64 {
        panic!("replay_traces is called")
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        panic!("replay_actions is called")
    }

    fn samples(&self) -> String {
        panic!("samples is called")
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        panic!("witnesses is called")
    }
}

/// `bare` runs `common_checks` on the typecheck case under the thread's allocation limit `limit`,
/// with a result that passes every check ahead of the reads and whose `inputs` are the digests of the
/// texts `view` gives.
fn bare(view: &Bare, evidence: &Path, below: &Path, limit: usize) -> Result<Checked, Error> {
    let mut digests = Object::new();
    for (file, text) in &view.inputs {
        digests.insert(file.as_str(), quoted(hexdigest(text.as_bytes())));
    }
    let result = r#"{"expected": "ok", "command": ["typecheck"], "returncode": 0, "seconds": 1}"#;
    let mut result = object(result);
    result.insert("inputs", Value::Object(digests));
    let case = case("typecheck");
    let (quint, root) = (Path::new(QUINT), Path::new(ROOT));
    crate::heap::limited(limit, || {
        common_checks(view, &case, &result, evidence, below, quint, root, false)
    })
}

fn written(path: &Path, size: usize) {
    crate::fixtures::fits(size).expect("the soft RLIMIT_FSIZE admits the file");
    created(path)
        .write_all(&vec![b'x'; size])
        .expect("the file is written");
}

fn unreserved(found: &Result<Checked, Error>) -> bool {
    matches!(found, Err(Error::Os(error))
        if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none())
}

/// Under a thread limit of 16,384 bytes the reservation for a retained input of 65,536 bytes fails,
/// and `common_checks` returns that `Error::Os` of kind `OutOfMemory` with no system error code; with
/// no limit the same input is read and differs from the view's text.
#[test]
fn a_failed_reservation_for_a_retained_input_is_returned_unwrapped() {
    let scratch = Scratch::new("judge-quint-result");
    let directory = scratch.0.join("typecheck");
    fs::create_dir(&directory).expect("the case directory is made");
    written(&directory.join("a.qnt"), 65_536);
    let view = Bare {
        inputs: vec![("a.qnt".to_owned(), "x".to_owned())],
    };
    let below = Path::new("typecheck");
    let limited = bare(&view, &scratch.0, below, 16_384);
    assert!(unreserved(&limited), "{limited:?}");
    match bare(&view, &scratch.0, below, usize::MAX) {
        Err(Error::Refusal(refusal)) => assert_eq!(
            refusal.reason(),
            "typecheck: executed input differs from the declared instance"
        ),
        other => panic!("{other:?} with no limit"),
    }
}

/// Under a thread limit of 16,384 bytes the reservation for a `quint.log` of 65,536 bytes fails, and
/// `common_checks` returns that `Error::Os` of kind `OutOfMemory` with no system error code; with no
/// limit the same log is read and passes.
#[test]
fn a_failed_reservation_for_the_log_is_returned_unwrapped() {
    let scratch = Scratch::new("judge-quint-result");
    let directory = scratch.0.join("typecheck");
    fs::create_dir(&directory).expect("the case directory is made");
    written(&directory.join("quint.log"), 65_536);
    let view = Bare { inputs: Vec::new() };
    let below = Path::new("typecheck");
    let limited = bare(&view, &scratch.0, below, 16_384);
    assert!(unreserved(&limited), "{limited:?}");
    let found = bare(&view, &scratch.0, below, usize::MAX);
    assert!(found.is_ok(), "{found:?} with no limit");
}

/// A case directory whose name holds a NUL makes the read of `quint.log` fail with `read_below`'s
/// `Error::Value`, which `common_checks` returns as it stands.
#[test]
fn a_nul_in_the_case_directory_is_a_value_error_at_the_logs_read() {
    let scratch = Scratch::new("judge-quint-result");
    let view = Bare { inputs: Vec::new() };
    match bare(&view, &scratch.0, Path::new("type\0check"), usize::MAX) {
        Err(Error::Value(text)) => assert_eq!(text, "embedded null byte"),
        other => panic!("{other:?} for a NUL in the case directory"),
    }
}

fn named_as(found: &[&str], declared: &[&str], limit: usize) -> bool {
    let found = found.iter().map(|name| Value::String((*name).into()));
    let witnessed = Value::Array(found.collect());
    let declared: Vec<String> = declared.iter().map(|name| (*name).to_owned()).collect();
    let matched = crate::heap::limited(limit, || {
        super::result::named(&witnessed, move || Ok(declared))
    });
    matched.expect("lists of texts compare")
}

#[test]
fn the_witness_names_compare_with_no_second_copy_of_the_declared_names() {
    let long = "w".repeat(1 << 20);
    let all = usize::MAX;
    assert!(named_as(&["b", "a", &long], &[&long, "a", "b"], 1 << 16));
    assert!(named_as(&["b", "a", "b"], &["b", "b", "a"], all));
    assert!(!named_as(&["a", "a", "b"], &["a", "b", "b"], all));
    assert!(!named_as(&["a"], &["a", "a"], all));
    assert!(named_as(
        &["\u{e9}", "z", "\u{10000}"],
        &["\u{10000}", "\u{e9}", "z"],
        all
    ));
}
