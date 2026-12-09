use std::path::Path;
use std::process::Command;

use kestrike_tools::json::{self, Value, parse_unique};

use super::{BINARY, Host, LIMIT, Verdict, made, put, shown, verified_in};
use crate::genmc_declaration::{ROOT, Scratch, array, object, string, text};
use crate::restart::bounded;

fn standin(command: &str, end: &str) -> String {
    let top = shown(&ROOT);
    assert!(
        !BINARY.contains('\'') && !top.contains('\''),
        "the paths hold no apostrophe"
    );
    let run = format!("'{BINARY}' '{top}' \"$@\"");
    format!(
        "[ \"$8\" = {command} ] || exec {run}\n{}",
        end.replace("{run}", &run)
    )
}

fn crash(verdict: &Verdict) -> Option<&str> {
    object(&verdict.report).get("crash").map(string)
}

/// `credited` starts the verifier's read-only `credit` of the GenMC lane `module` over `evidence`
/// in `cwd`. Each value is attached to its option with `=`, so a value that begins with a dash
/// reaches the verifier's parser as a value.
fn credited(host: &Host, cwd: &Path, module: &str, evidence: &str) -> Verdict {
    let args = [
        "credit".to_owned(),
        "--job=genmc".to_owned(),
        format!("--module={module}"),
        format!("--receipt={evidence}/receipt.json"),
        format!("--evidence={evidence}"),
        format!("--revision={}", super::REVISION),
        "--read-only".to_owned(),
    ];
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    verified_in(cwd, &args, &host.env())
}

/// From the evidence directory's parent, the verifier credits `-lane` for profile `pr`, and
/// `judge-genmc derive` receives module `-x` as a profile and refuses credit with `uncovered-lane`.
#[test]
fn values_that_begin_with_a_dash_reach_judge_genmc_as_values() {
    let scratch = Scratch::new("verify-dash");
    let host = Host::new(scratch.path().join("host"));
    let judged = host.judged("pr", &[]);
    std::fs::rename(&judged, host.dir.join("-lane")).expect("the evidence is renamed");
    let verdict = credited(&host, &host.dir, "pr", "-lane");
    assert_eq!(
        (verdict.code, crash(&verdict)),
        (0, None),
        "{}",
        verdict.text
    );
    let verdict = credited(&host, &host.dir, "-x", "-lane");
    assert_eq!(crash(&verdict), None, "{}", verdict.text);
    assert!(
        verdict.codes().contains(&"uncovered-lane"),
        "{}",
        verdict.text
    );
}

const KANI_ENTRY: &str = "import importlib.util, json, sys\n\
    spec = importlib.util.spec_from_file_location('judge_kani', sys.argv[1])\n\
    judge = importlib.util.module_from_spec(spec)\n\
    spec.loader.exec_module(judge)\n\
    judge.TOOL = json.loads(sys.argv[2])\n\
    try:\n        judge.check_config(sys.argv[3])\n\
    except judge.Refusal as refusal:\n        print(json.dumps([refusal.code, str(refusal)]))\n";

/// `configured` runs the Kani judge's `check_config` on `evidence` in `cwd`, with `tool` as the words
/// ahead of `bounded-start`, and returns `null` for a pass or the refusal's code and reason.
fn configured(cwd: &Path, tool: &[&str], evidence: &str) -> Value {
    let words = Value::Array(tool.iter().map(|word| text(word)).collect());
    let mut command = Command::new("python3");
    command
        .args(["-c", KANI_ENTRY])
        .arg(ROOT.join("scripts/judge-kani.py"))
        .arg(json::line(&words))
        .arg(evidence)
        .current_dir(cwd);
    let out = bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {stderr}", out.status);
    let printed = String::from_utf8(out.stdout).expect("the refusal is UTF-8");
    if printed.is_empty() {
        return Value::Null;
    }
    parse_unique(&printed).unwrap_or_else(|error| panic!("{error}: {printed:?}"))
}

fn refused(value: &Value) -> (String, &str) {
    let pair = array(value);
    (json::line(&pair[0]), string(&pair[1]))
}

/// The Kani judge passes a configuration only where `judge-genmc config` exits 0 with both streams
/// empty, and takes the tool's words only from exit 2 with standard output empty and one line on
/// standard error that begins `judge-genmc: `. For every other outcome the reason names the
/// command, the exit status or signal, and standard error. A tool refusal containing a line feed
/// reaches the judge as `bounded-start`'s exit 125.
#[test]
fn the_kani_judge_reads_the_tools_refusal_from_one_end_alone() {
    let scratch = Scratch::new("kani-ends");
    let evidence = scratch.path().join("-lane");
    made(&evidence);
    let config = evidence.join("cargo-config.json");
    let tool = [BINARY, shown(&ROOT)];
    put(&config, "{}");
    assert_eq!(configured(&ROOT, &tool, shown(&evidence)), Value::Null);
    put(
        &config,
        "{\"build\": {\"target-dir\": \"x\"}, \"profile\": {}}",
    );
    let words = "the cargo configuration sets profile, build.target-dir";
    let value = configured(scratch.path(), &tool, "-lane");
    assert_eq!(refused(&value), ("2".to_owned(), words));
    put(&config, "{\"env\": {\"CARGO_A\\nB\": \"x\"}}");
    let value = configured(&ROOT, &tool, shown(&evidence));
    let reason = format!(
        "{BINARY} {} bounded-start --seconds 300 --bytes 65536 -- judge-genmc config --evidence={} \
         ended with exit 125 and standard error 'bounded-start: standard error held more than one line\\n'",
        shown(&ROOT),
        shown(&evidence)
    );
    assert_eq!(refused(&value), ("2".to_owned(), reason.as_str()));
    put(&config, "{}");
    for (end, ended) in [
        ("{run}; echo x", "exit 0 and standard error ''"),
        ("{run}; echo w >&2", "exit 0 and standard error 'w\\n'"),
        (
            "printf 'judge-genmc: a\\njudge-genmc: b\\n' >&2; exit 2",
            "exit 2 and standard error 'judge-genmc: a\\njudge-genmc: b\\n'",
        ),
        (
            "echo x; echo 'judge-genmc: a' >&2; exit 2",
            "exit 2 and standard error 'judge-genmc: a\\n'",
        ),
        (
            "echo 'judge-genmc:a' >&2; exit 2",
            "exit 2 and standard error 'judge-genmc:a\\n'",
        ),
        (
            "echo 'judge-genmc: a' >&2; exit 3",
            "exit 3 and standard error 'judge-genmc: a\\n'",
        ),
        ("kill -TERM $$", "signal 15 and standard error ''"),
    ] {
        let script = standin("config", end);
        let value = configured(&ROOT, &["sh", "-c", &script, "sh"], shown(&evidence));
        let (code, reason) = refused(&value);
        assert_eq!(
            (
                code,
                reason.split_once(" ended with ").map(|(_, rest)| rest)
            ),
            ("2".to_owned(), Some(ended)),
            "{end}"
        );
    }
}
