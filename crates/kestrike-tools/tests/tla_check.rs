#![cfg(target_os = "linux")]

use std::process::Command;
use std::time::Duration;

use crate::judge_tlc::fixture::top;
use crate::verify_tlc::capture;

#[test]
fn the_runner_root_dispatches_the_help_and_document_words() {
    use kestrike_tools::json::{self, Object, Value};
    let mut outcomes = Object::new();
    for case in kestrike_tools::tla_check::cases() {
        outcomes.insert(case.name, Value::String(case.expected.into()));
    }
    let document = format!("{}\n", json::line(&Value::Object(outcomes)));
    for (args, code, output) in [
        (&["--help"][..], 0, "usage: tla-check "),
        (&["profiles"], 0, "[\"pr\", \"scheduled\"]\n"),
        (&["cases"], 0, document.as_str()),
        (
            &["profiles", "pr"],
            2,
            "tla-check: profiles takes no arguments\n",
        ),
        (&["cases", "pr"], 2, "tla-check: cases takes no arguments\n"),
        (
            &["properties"],
            2,
            "tla-check: properties needs one .tla file name\n",
        ),
        (
            &["properties", "../Lifecycle.tla"],
            2,
            "tla-check: properties needs one .tla file name\n",
        ),
    ] {
        let mut binary = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"));
        binary
            .arg(top())
            .arg("tla-check")
            .args(args)
            .env_remove("TLA_TOOLS_JAR");
        let status = capture(&mut binary, Duration::from_secs(10));
        assert_eq!(status.code, Some(code), "{args:?}");
        let (read, empty) = if code == 0 {
            (&status.stdout, &status.stderr)
        } else {
            (&status.stderr, &status.stdout)
        };
        assert!(empty.is_empty(), "{args:?}: {empty:?}");
        if args == ["--help"] {
            assert!(read.starts_with(output.as_bytes()), "{args:?}: {read:?}");
        } else {
            assert_eq!(read, output.as_bytes(), "{args:?}");
        }
    }
}
