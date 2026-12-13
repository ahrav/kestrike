#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json;
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::tools::cargo_config::{USAGE, answer};
use kestrike_tools::tools::json_field::document::Stop;

use crate::plant_runner::roots::pinned_cargo;
use crate::planted_support::{WORD, note, token, url};
use crate::scratch_support::scratch_root;
use crate::stand_in::executable_private;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const CARGO: &str = r#"#!/bin/bash
state=${0%/*}/../state
printf '%s\n' "$PWD" "RUSTC_BOOTSTRAP=${RUSTC_BOOTSTRAP-unset}" "$@" > "$state/started"
printf 'note: The following environment variables may affect the loaded values.\n' >&2
printf '%s\n' "$(< "$state/note")" >&2
if [ /proc/self/fd/2 -ef /dev/null ]; then echo null; else echo other; fi > "$state/stderr"
[ ! -e "$state/stall" ] || { echo "$$" > "$state/pid"; exec sleep 600; }
[ ! -e "$state/padding" ] || printf '%*s' "$(< "$state/padding")" ''
while IFS= read -r -d '' -n 1 byte || [ -n "$byte" ]; do printf '%s' "$byte"; done < "$state/printed"
exit "$(< "$state/code")"
"#;

const LSE: &str = r#"{"cfg(target_arch = \"aarch64\")":{"rustdocflags":["-C","target-feature=+lse"],"rustflags":["-C","target-feature=+lse"]}}"#;

const VARIABLES: &str = "which Cargo or rustc reads as a compiler, flag, target, profile or \
                         source override";

struct Case(PathBuf);

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

impl Case {
    fn new(printed: &[u8], code: u8) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let case = Self(make_temp_dir("cargo-config-", &root).expect("the scratch is made"));
        for name in ["bin", "state", "work", "out"] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(case.0.join(name))
                .expect("a directory of the case is made");
        }
        executable_private(&case.0.join("bin/cargo"), CARGO);
        fs::write(case.0.join("state/printed"), printed).expect("the configuration is written");
        fs::write(case.0.join("state/code"), format!("{code}\n")).expect("the code is written");
        fs::write(case.0.join("state/note"), note()).expect("the note is written");
        case
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn text(&self, name: &str) -> String {
        self.path(name)
            .to_str()
            .expect("the scratch path is UTF-8")
            .to_owned()
    }

    fn ran(&self, args: &[&str], env: &[(&str, &str)]) -> Ran {
        let output = Command::new(BINARY)
            .arg(self.path("work"))
            .arg("cargo-config")
            .args(args)
            .env_clear()
            .env("PATH", self.path("bin"))
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .output()
            .expect("the binary starts");
        Ran {
            code: output.status.code(),
            out: String::from_utf8(output.stdout).expect("standard output is UTF-8"),
            err: String::from_utf8(output.stderr).expect("standard error is UTF-8"),
        }
    }

    fn started(&self) -> Option<Vec<String>> {
        fs::read_to_string(self.path("state/started"))
            .ok()
            .map(|text| text.lines().map(str::to_owned).collect())
    }

    fn check(&self, env: &[(&str, &str)], assigned: &[&str]) -> Ran {
        let work = self.text("work");
        let mut args = vec!["check", "--directory", &work];
        for name in assigned {
            args.extend(["--assigned", name]);
        }
        self.ran(&args, env)
    }
}

fn refused(sentence: &str) -> String {
    format!("cargo-config: {sentence}\n")
}

fn listed(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| {
            entry
                .expect("an entry reads")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn holding_planted() -> String {
    format!(
        r#"{{"registry":{{"token":"{}"}},"http":{{"proxy":"{}"}},"env":{{"OTHER":"{WORD}-env"}},"build":{{"jobs":3,"rustc-wrapper":"/opt/{WORD}/wrapper"}},"alias":{{"kani":"kani --token {WORD}"}},"source":{{"mirror":{{"registry":"{}"}}}}}}"#,
        token("registry"),
        url("http", "alice", "proxy.example:3128"),
        url("https", "user", "mirror.example/index")
    )
}

#[test]
fn record_writes_the_projection_and_no_value_of_the_configuration_or_of_cargo_s_note() {
    let case = Case::new(holding_planted().as_bytes(), 0);
    let (work, output) = (case.text("work"), case.text("out/cargo-config.json"));
    fs::write(&output, "an earlier run's record\n").expect("the earlier record is written");
    let args = ["record", "--directory", &work, "--output", &output];
    let ran = case.ran(
        &[&args[..], &["--toolchain", "nightly-2026-07-27"]].concat(),
        &[],
    );
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (Some(0), "", "")
    );
    assert_eq!(
        fs::read_to_string(&output).expect("the record reads"),
        concat!(
            r#"{"alias":{"kani":null},"build":{"rustc-wrapper":null},"env":{"OTHER":null},"#,
            r#""source":null}"#,
            "\n"
        )
    );
    assert_eq!(listed(&case.path("out")), ["cargo-config.json"]);
    assert_eq!(
        fs::read_to_string(case.path("state/stderr")).expect("the stand-in noted its stream"),
        "null\n",
        "the tool gives Cargo the null device as standard error"
    );
    assert_eq!(
        case.started().expect("cargo started"),
        [
            work.as_str(),
            "RUSTC_BOOTSTRAP=1",
            "+nightly-2026-07-27",
            "-Zunstable-options",
            "config",
            "get",
            "--format",
            "json"
        ]
    );
    let ran = case.ran(&args, &[]);
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (Some(0), "", "")
    );
    assert_eq!(
        case.started().expect("cargo started")[2..],
        ["-Zunstable-options", "config", "get", "--format", "json"]
    );
}

/// The stand-in prints `state/padding` spaces ahead of `{}`, so each output is one JSON table.
#[test]
fn record_takes_an_output_of_its_ceiling_and_refuses_one_byte_more() {
    const CEILING: usize = 1 << 20;
    for (bytes, taken) in [(CEILING, true), (CEILING + 1, false)] {
        let case = Case::new(b"{}", 0);
        fs::write(case.path("state/padding"), format!("{}\n", bytes - 2))
            .expect("the padding is written");
        let (work, output) = (case.text("work"), case.text("out/cargo-config.json"));
        let ran = case.ran(&["record", "--directory", &work, "--output", &output], &[]);
        if taken {
            assert_eq!(
                (ran.code, ran.out.as_str(), ran.err.as_str()),
                (Some(0), "", ""),
                "{bytes} bytes"
            );
            assert_eq!(
                fs::read_to_string(&output).expect("the record reads"),
                "{}\n"
            );
        } else {
            let sentence = refused(&format!(
                "cargo config get in '{work}' printed more than {CEILING} bytes on standard output"
            ));
            assert_eq!(
                (ran.code, ran.out.as_str(), ran.err.as_str()),
                (Some(1), "", sentence.as_str()),
                "{bytes} bytes"
            );
            assert_eq!(listed(&case.path("out")), Vec::<String>::new());
        }
    }
}

#[test]
fn a_cargo_that_fails_ends_both_words_with_its_code_and_none_of_its_output() {
    let printed = format!(
        "error: TOML parse error: token = \"{}\"\n",
        token("printed")
    );
    let case = Case::new(printed.as_bytes(), 101);
    let (work, output) = (case.text("work"), case.text("out/cargo-config.json"));
    let sentence = refused(&format!(
        "cargo config get in '{work}' exited 101; its standard error is withheld, since it can \
         quote a configuration value"
    ));
    let ran = case.ran(&["record", "--directory", &work, "--output", &output], &[]);
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (Some(1), "", sentence.as_str())
    );
    assert_eq!(listed(&case.path("out")), Vec::<String>::new());
    let ran = case.check(&[], &[]);
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (Some(1), "", sentence.as_str())
    );
}

#[test]
fn what_cargo_prints_is_one_json_table_or_the_tool_refuses_without_quoting_it() {
    let unterminated = format!("{{\"token\": \"{WORD}");
    let rows: [(&[u8], &str); 7] = [
        (b"[\"marigold\"]", "printed a JSON value other than a table"),
        (
            unterminated.as_bytes(),
            "printed invalid JSON at byte 19: an unterminated string",
        ),
        (b"", "printed invalid JSON at byte 0: "),
        (
            b"{\"env\":{},\"env\":{\"marigold\":1}}",
            "printed a table that repeats a key",
        ),
        (
            b"{\"token\":\"\xff\"}",
            "printed bytes that are invalid UTF-8",
        ),
        (b"{\"build\":\"marigold\"}", ""),
        (b"{\"alias\":[\"marigold\"]}", ""),
    ];
    for (printed, words) in rows {
        let case = Case::new(printed, 0);
        let (work, output) = (case.text("work"), case.text("out/cargo-config.json"));
        let ran = case.ran(&["record", "--directory", &work, "--output", &output], &[]);
        let shown = String::from_utf8_lossy(printed);
        assert_eq!((ran.code, ran.out.as_str()), (Some(1), ""), "{shown}");
        let lead = if words.is_empty() {
            "cargo-config: the cargo configuration's ".to_owned()
        } else {
            format!("cargo-config: cargo config get in '{work}' {words}")
        };
        assert!(ran.err.starts_with(&lead), "{shown}: {}", ran.err);
        assert!(!ran.err.contains(WORD), "{shown}: {}", ran.err);
        assert_eq!(listed(&case.path("out")), Vec::<String>::new(), "{shown}");
    }
    let case = Case::new(b"{\"env\":7}", 0);
    assert_eq!(
        case.check(&[], &[]).err,
        refused("the cargo configuration's env is a value other than a table")
    );
}

#[test]
fn record_leaves_an_output_that_is_no_regular_file_as_it_is() {
    let case = Case::new(b"{}", 0);
    let (work, output) = (case.text("work"), case.text("out/cargo-config.json"));
    fs::write(case.path("state/kept"), "kept\n").expect("the link's target is written");
    symlink(case.path("state/kept"), &output).expect("the link is made");
    let ran = case.ran(&["record", "--directory", &work, "--output", &output], &[]);
    assert_eq!((ran.code, ran.out.as_str()), (Some(1), ""));
    assert_eq!(
        ran.err,
        refused(&format!(
            "--output '{output}' names an existing entry that is not a regular file"
        ))
    );
    assert_eq!(
        fs::read_to_string(case.path("state/kept")).expect("the target reads"),
        "kept\n"
    );
    assert_eq!(listed(&case.path("out")), ["cargo-config.json"]);
}

#[test]
fn check_names_each_shaping_variable_without_its_value_and_starts_no_cargo() {
    let case = Case::new(b"{}", 0);
    let env = [
        ("RUSTFLAGS", "--cfg marigold"),
        ("CARGO_BUILD_TARGET", "marigold-triple"),
        ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
        ("RUSTC_WRAPPER", ""),
        ("CARGO_TARGET_DIR", "/marigold/target"),
        ("CARGO_BUILD_JOBS", "4"),
        ("CARGO_TERM_COLOR", "never"),
        ("RUSTUP_TOOLCHAIN", "1.99.0"),
    ];
    let ran = case.check(&env, &[]);
    assert_eq!((ran.code, ran.out.as_str()), (Some(1), ""));
    assert_eq!(
        ran.err,
        refused(&format!(
            "the environment sets CARGO_BUILD_TARGET, CARGO_PROFILE_DEV_OPT_LEVEL, \
             CARGO_TARGET_DIR, RUSTC_WRAPPER, RUSTFLAGS, {VARIABLES}"
        ))
    );
    assert_eq!(case.started(), None);
    let ran = case.check(&env, &["CARGO_PROFILE_DEV_OPT_LEVEL", "CARGO_TARGET_DIR"]);
    assert_eq!(
        ran.err,
        refused(&format!(
            "the environment sets CARGO_BUILD_TARGET, RUSTC_WRAPPER, RUSTFLAGS, {VARIABLES}"
        ))
    );
    assert_eq!(case.started(), None);
    let ran = case.check(
        &env[2..3],
        &["CARGO_PROFILE_DEV_OPT_LEVEL", "CARGO_TARGET_DIR"],
    );
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (Some(0), "", "")
    );
    assert_eq!(
        case.started().expect("cargo started")[..3],
        [
            case.text("work").as_str(),
            "RUSTC_BOOTSTRAP=1",
            "-Zunstable-options"
        ]
    );
    let ran = case.check(&env[5..], &[]);
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (Some(0), "", "")
    );
}

#[test]
fn check_names_each_entry_of_the_configuration_that_shapes_a_build() {
    let admitted = format!(
        r#"{{"target":{LSE},"build":{{"jobs":2}},"http":{{"proxy":"{}"}},"registry":{{"token":"{WORD}"}},"alias":{{"b":"build"}}}}"#,
        url("http", "a", "p")
    );
    let planted = holding_planted();
    let rows = [
        ("{}", ""),
        (admitted.as_str(), ""),
        (planted.as_str(), "source, build.rustc-wrapper, env.OTHER"),
        (
            r#"{"paths":["/marigold"],"env":{"OTHER":"marigold","CARGO_X":"1","A":"2"},"build":{"rustflags":["marigold"]}}"#,
            "paths, build.rustflags, env.CARGO_X, env.A, env.OTHER",
        ),
        (
            r#"{"target":{"x86_64-unknown-linux-gnu":{"linker":"marigold"}}}"#,
            "target",
        ),
        (
            r#"{"profile":{"dev":{"opt-level":3}},"unstable":{"build-std":["std"]}}"#,
            "profile, unstable",
        ),
        (
            r#"{"host":{"linker":"/opt/marigold/ld","rustflags":["--cfg","marigold"]}}"#,
            "host",
        ),
        (
            r#"{"host":{"aarch64-unknown-linux-gnu":{"runner":"marigold"}},"target-applies-to-host":false}"#,
            "host, target-applies-to-host",
        ),
    ];
    for (printed, entries) in rows {
        let case = Case::new(printed.as_bytes(), 0);
        let ran = case.check(&[], &[]);
        let (code, err) = if entries.is_empty() {
            (0, String::new())
        } else {
            (
                1,
                refused(&format!("the cargo configuration sets {entries}")),
            )
        };
        assert_eq!(
            (ran.code, ran.out.as_str(), ran.err),
            (Some(code), "", err),
            "{printed}"
        );
    }
    let ran = Case::new(b"{}", 0).check(&[("CARGO_HOST_LINKER", "/opt/marigold/ld")], &[]);
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err),
        (
            Some(1),
            "",
            refused(&format!(
                "the environment sets CARGO_HOST_LINKER, {VARIABLES}"
            ))
        )
    );
}

#[test]
fn the_host_s_cargo_prints_both_host_tables_and_the_host_switch_which_the_tool_names() {
    let case = Case::new(b"", 0);
    fs::remove_file(case.path("bin/cargo")).expect("the stand-in is removed");
    symlink(pinned_cargo(), case.path("bin/cargo")).expect("the host's cargo is linked");
    for directory in [".cargo", "home"] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(case.path(directory))
            .expect("a configuration directory is made");
    }
    let home = case.text("home");
    let env = [("CARGO_HOME", home.as_str())];
    let (work, output) = (case.text("work"), case.text("out/cargo-config.json"));
    let record = ["record", "--directory", &work, "--output", &output];
    let rows = [
        (format!("[host]\nlinker = \"/opt/{WORD}/ld\"\n"), "host"),
        (
            format!("[host.{WORD}-triple]\nrunner = \"{WORD}\"\n"),
            "host",
        ),
        (
            "target-applies-to-host = false\n".to_owned(),
            "target-applies-to-host",
        ),
    ];
    for (text, entry) in rows {
        fs::write(case.path(".cargo/config.toml"), &text).expect("the file is written");
        let ran = case.check(&env, &[]);
        assert_eq!(
            (ran.code, ran.out.as_str(), ran.err),
            (
                Some(1),
                "",
                refused(&format!("the cargo configuration sets {entry}"))
            ),
            "{text}"
        );
        let ran = case.ran(&record, &env);
        assert_eq!(
            (ran.code, ran.out.as_str(), ran.err.as_str()),
            (Some(0), "", ""),
            "{text}"
        );
        let written = fs::read_to_string(&output).expect("the record reads");
        let json::Value::Object(parsed) = json::parse(&written).expect("the record is JSON") else {
            panic!("the record is a table: {written}");
        };
        assert_eq!(parsed.get(entry), Some(&json::Value::Null), "{written}");
        assert!(!written.contains(WORD), "{written}");
    }
}

#[test]
fn a_command_line_outside_the_usage_ends_with_the_usage_and_starts_no_cargo() {
    let case = Case::new(b"{}", 0);
    let (work, output) = (case.text("work"), case.text("out/cargo-config.json"));
    let rows: [&[&str]; 14] = [
        &[],
        &["record"],
        &["check"],
        &["judge", "--directory", &work],
        &["record", "--directory", &work],
        &["record", "--output", &output],
        &["record", "--directory", &work, "--output"],
        &[
            "record",
            "--directory",
            &work,
            "--output",
            &output,
            "--output",
            &output,
        ],
        &[
            "record",
            "--directory",
            &work,
            "--directory",
            &work,
            "--output",
            &output,
        ],
        &[
            "record",
            "--directory",
            &work,
            "--output",
            &output,
            "--assigned",
            "RUSTFLAGS",
        ],
        &[
            "record",
            "--directory",
            &work,
            "--output",
            &output,
            "--evidence",
            &output,
        ],
        &["check", "--directory", &work, "--output", &output],
        &[
            "check",
            "--directory",
            &work,
            "--assigned",
            "CARGO_BUILD_JOBS",
        ],
        &[
            "check",
            "--directory",
            &work,
            "--toolchain",
            "a",
            "--toolchain",
            "b",
        ],
    ];
    for args in rows {
        let ran = case.ran(args, &[]);
        assert_eq!(
            (ran.code, ran.out.as_str(), ran.err),
            (Some(2), "", format!("{USAGE}\n")),
            "{args:?}"
        );
    }
    assert_eq!(case.started(), None);
    assert_eq!(listed(&case.path("out")), Vec::<String>::new());
}

#[test]
fn a_cargo_that_runs_past_the_limit_is_killed_and_reaped_and_the_refusal_names_the_limit() {
    let case = Case::new(b"{}", 0);
    fs::write(case.path("state/stall"), "").expect("the stall is asked for");
    let work = case.text("work");
    let mut path = case.path("bin").into_os_string();
    path.push(":/usr/bin:/bin");
    let environ = vec![("PATH".into(), path)];
    let args = ["check", "--directory", &work].map(OsString::from);
    let began = Instant::now();
    let ended = answer(&args, &environ, Duration::from_millis(300));
    let took = began.elapsed();
    assert_eq!(
        ended,
        Err(Stop::refused(format!(
            "cargo config get in '{work}' did not end within 0.3 seconds"
        )))
    );
    assert!(took < Duration::from_secs(10), "{took:?}");
    let pid = fs::read_to_string(case.path("state/pid")).expect("the stand-in wrote its id");
    assert!(
        !Path::new("/proc").join(pid.trim()).exists(),
        "the stand-in {pid} is reaped"
    );
}

#[test]
fn a_cargo_that_does_not_start_is_a_refusal_that_names_the_directory() {
    let case = Case::new(b"{}", 0);
    fs::remove_file(case.path("bin/cargo")).expect("the stand-in is removed");
    let ran = case.check(&[], &[]);
    assert_eq!((ran.code, ran.out.as_str()), (Some(1), ""));
    let lead = format!(
        "cargo-config: cargo config get in '{}' did not start: ",
        case.text("work")
    );
    assert!(ran.err.starts_with(&lead), "{}", ran.err);
}

#[test]
fn the_host_s_cargo_merges_the_files_above_the_directory_and_under_the_cargo_home() {
    let case = Case::new(b"", 0);
    fs::remove_file(case.path("bin/cargo")).expect("the stand-in is removed");
    symlink(pinned_cargo(), case.path("bin/cargo")).expect("the host's cargo is linked");
    let above = format!(
        "[build]\nrustflags = [\"--cfg\", \"{WORD}_above\"]\n[registry]\ntoken = \"{WORD}\"\n"
    );
    let under = format!(
        "[env]\nHOME_SET = \"{WORD}-home\"\n[http]\nproxy = \"{}\"\n",
        url("http", "a", "proxy.example")
    );
    for (directory, text) in [(".cargo", above), ("home", under)] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(case.path(directory))
            .expect("a configuration directory is made");
        fs::write(case.path(directory).join("config.toml"), text)
            .expect("a configuration file is written");
    }
    let home = case.text("home");
    let env = [("CARGO_HOME", home.as_str())];
    let ran = case.check(&env, &[]);
    assert_eq!((ran.code, ran.out.as_str()), (Some(1), ""), "{}", ran.err);
    let lead = "cargo-config: the cargo configuration sets ";
    assert!(ran.err.starts_with(lead), "{}", ran.err);
    let entries: Vec<&str> = ran.err[lead.len()..].trim_end().split(", ").collect();
    for entry in ["build.rustflags", "env.HOME_SET"] {
        assert!(entries.contains(&entry), "{entry}: {}", ran.err);
    }
    assert!(!ran.err.contains(WORD), "{}", ran.err);
    let (work, output) = (case.text("work"), case.text("out/cargo-config.json"));
    let ran = case.ran(&["record", "--directory", &work, "--output", &output], &env);
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (Some(0), "", "")
    );
    let record = fs::read_to_string(&output).expect("the record reads");
    let json::Value::Object(parsed) = json::parse(&record).expect("the record is JSON") else {
        panic!("the record is a table: {record}");
    };
    for (table, key) in [("build", "rustflags"), ("env", "HOME_SET")] {
        let Some(json::Value::Object(members)) = parsed.get(table) else {
            panic!("the record holds the table {table}: {record}");
        };
        assert_eq!(
            members.get(key),
            Some(&json::Value::Null),
            "{table}.{key}: {record}"
        );
    }
    assert!(!record.contains(WORD), "{record}");
}

#[test]
fn a_name_that_holds_a_line_feed_stays_inside_the_one_line_of_the_refusal() {
    let case = Case::new(br#"{"env":{"A\n::warning::planted":"1"}}"#, 0);
    let ran = case.check(&[], &[]);
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (
            Some(1),
            "cargo-config: the cargo configuration sets 'env.A\\n::warning::planted'\n"
        )
    );
    let ran = case.check(&[("CARGO_PROFILE_DEV\n::warning::planted", "1")], &[]);
    assert_eq!(
        (ran.code, ran.err),
        (
            Some(1),
            refused(&format!(
                "the environment sets 'CARGO_PROFILE_DEV\\n::warning::planted', {VARIABLES}"
            ))
        )
    );
}
