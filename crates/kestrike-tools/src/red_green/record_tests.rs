use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::{Leg, Record, record};
use crate::json::Value;
use crate::red_green::evidence::{Evidence, Readings};
use crate::red_green::options::{DEFAULT_WATCHDOG, Options};
use crate::red_green::reasons::NO_EVIDENCE;
use crate::red_green::reasons::tests::options;
use crate::text::Text;

const PROVEN: &str = r#"{
  "base": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "cargo_target_dir": "/t/red-green/build",
  "carried": [
    {
      "blob": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "path": "t.rs"
    },
    {
      "blob": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "path": "caf\u00e9.rs"
    }
  ],
  "command": "bash scripts/tool.sh red-green --package=p --target=lib --test=storage::device::table_tests::a_poll_reports_each_completion_once '--expect=a poll counts that completion as delivered' --carry=t.rs --base=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --head=cccccccccccccccccccccccccccccccccccccccc --watchdog=30.0 --release --artifacts=/r",
  "expect": "a poll counts that completion as delivered",
  "head": "cccccccccccccccccccccccccccccccccccccccc",
  "legs": {
    "base": {
      "artifact": "/r/local-1-1/local-1-1-1-base/artifact.json",
      "attempt_sha256": {
        "stderr": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "stdout": "860ebd846fe743c125dc562151f7e0ec10392d082826092fd05bd8724a358a3b"
      },
      "codegen_units": null,
      "environment": null,
      "exit": 1,
      "expect_streams": [
        "stdout"
      ],
      "lto": null,
      "seconds": 12.346,
      "sha256": "ca3d163bab055381827226140568f3bef7eaac187cebd76878e0b63e9e442356",
      "verdict": "reproduced: on attempt 1"
    },
    "head": {
      "artifact": "/r/local-1-1/local-1-1-1-head/artifact.json",
      "attempt_sha256": {
        "stderr": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "stdout": "dc51b8c96c2d745df3bd5590d990230a482fd247123599548e0632fdbf97fc22"
      },
      "codegen_units": null,
      "environment": null,
      "exit": 0,
      "lto": null,
      "seconds": 0.001,
      "sha256": "ca3d163bab055381827226140568f3bef7eaac187cebd76878e0b63e9e442356",
      "verdict": "not reproduced in 1 attempts"
    }
  },
  "package": "p",
  "release": true,
  "result": "proven",
  "target": "lib",
  "test": "storage::device::table_tests::a_poll_reports_each_completion_once",
  "tool": {
    "executable": "3333333333333333333333333333333333333333333333333333333333333333"
  },
  "watchdog_seconds": 30.0
}
"#;

const WITHOUT_THE_TEXT: &str = r#"{
  "base": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "cargo_target_dir": "/t/red-green/build",
  "carried": [
    {
      "blob": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "path": "t.rs"
    },
    {
      "blob": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "path": "caf\u00e9.rs"
    }
  ],
  "command": "bash scripts/tool.sh red-green --package=p --target=lib --test=storage::device::table_tests::a_poll_reports_each_completion_once '--expect=a poll counts that completion as delivered' --carry=t.rs --base=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --head=cccccccccccccccccccccccccccccccccccccccc --watchdog=30.0 --release --artifacts=/r",
  "expect": "a poll counts that completion as delivered",
  "head": "cccccccccccccccccccccccccccccccccccccccc",
  "legs": {
    "base": {
      "artifact": "/r/local-1-1/local-1-1-1-base/artifact.json",
      "attempt_sha256": {
        "stderr": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "stdout": "73cb3858a687a8494ca3323053016282f3dad39d42cf62ca4e79dda2aac7d9ac"
      },
      "codegen_units": null,
      "environment": null,
      "exit": 1,
      "expect_streams": [],
      "lto": null,
      "seconds": 3.0,
      "sha256": "ca3d163bab055381827226140568f3bef7eaac187cebd76878e0b63e9e442356",
      "verdict": "reproduced: on attempt 1"
    }
  },
  "package": "p",
  "release": true,
  "result": "refused: the test failed on the base without the expected text",
  "target": "lib",
  "test": "storage::device::table_tests::a_poll_reports_each_completion_once",
  "tool": {
    "executable": null
  },
  "watchdog_seconds": 30.0
}
"#;

const REFUSED_AT_THE_BASE: &str = r#"{
  "base": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "cargo_target_dir": "/t/red-green/build",
  "carried": [
    {
      "blob": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "path": "t.rs"
    },
    {
      "blob": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "path": "caf\u00e9.rs"
    }
  ],
  "command": "bash scripts/tool.sh red-green --package=p --target=lib --test=storage::device::table_tests::a_poll_reports_each_completion_once '--expect=a poll counts that completion as delivered' --carry=t.rs --base=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --head=cccccccccccccccccccccccccccccccccccccccc --watchdog=30.0 --artifacts=/r",
  "expect": "a poll counts that completion as delivered",
  "head": "cccccccccccccccccccccccccccccccccccccccc",
  "legs": {
    "base": {
      "artifact": null,
      "attempt_sha256": {},
      "codegen_units": null,
      "environment": null,
      "evidence_error": "an error",
      "exit": 1,
      "lto": null,
      "seconds": 2.062,
      "sha256": null,
      "verdict": "reproduced"
    }
  },
  "package": "p",
  "release": false,
  "result": "refused: the base leg failed but x",
  "target": "lib",
  "test": "storage::device::table_tests::a_poll_reports_each_completion_once",
  "tool": {
    "executable": "3333333333333333333333333333333333333333333333333333333333333333"
  },
  "watchdog_seconds": 30.0
}
"#;

const SIGNAL_DEATH: &str = r#"{
  "base": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "cargo_target_dir": "/t/red-green/build",
  "carried": [
    {
      "blob": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "path": "t.rs"
    },
    {
      "blob": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "path": "caf\u00e9.rs"
    }
  ],
  "command": "bash scripts/tool.sh red-green --package=p --target=lib --test=storage::device::table_tests::a_poll_reports_each_completion_once '--expect=a poll counts that completion as delivered' --carry=t.rs --base=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --head=cccccccccccccccccccccccccccccccccccccccc --watchdog=30.0 --artifacts=/r",
  "expect": "a poll counts that completion as delivered",
  "head": "cccccccccccccccccccccccccccccccccccccccc",
  "legs": {
    "base": {
      "artifact": null,
      "attempt_sha256": {},
      "codegen_units": null,
      "environment": null,
      "exit": -9,
      "lto": null,
      "seconds": 1.5,
      "sha256": null,
      "verdict": ""
    }
  },
  "package": "p",
  "release": false,
  "result": "refused: exit -9",
  "target": "lib",
  "test": "storage::device::table_tests::a_poll_reports_each_completion_once",
  "tool": {
    "executable": "3333333333333333333333333333333333333333333333333333333333333333"
  },
  "watchdog_seconds": 30.0
}
"#;

const NO_LEG: &str = r#"{
  "base": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "cargo_target_dir": "/t/red-green/build",
  "carried": [
    {
      "blob": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "path": "t.rs"
    },
    {
      "blob": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "path": "caf\u00e9.rs"
    }
  ],
  "command": "bash scripts/tool.sh red-green --package=p --target=lib --test=storage::device::table_tests::a_poll_reports_each_completion_once '--expect=a poll counts that completion as delivered' --carry=t.rs --base=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --head=cccccccccccccccccccccccccccccccccccccccc --watchdog=30.0 --artifacts=/r",
  "expect": "a poll counts that completion as delivered",
  "head": "cccccccccccccccccccccccccccccccccccccccc",
  "legs": {},
  "package": "p",
  "release": false,
  "result": "refused: the base leg's tree differs",
  "target": "lib",
  "test": "storage::device::table_tests::a_poll_reports_each_completion_once",
  "tool": {
    "executable": "3333333333333333333333333333333333333333333333333333333333333333"
  },
  "watchdog_seconds": 30.0
}
"#;

const PARTIAL: &str = r#"{
  "base": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "cargo_target_dir": "/t/red-green/build",
  "carried": [
    {
      "blob": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "path": "t.rs"
    },
    {
      "blob": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "path": "caf\u00e9.rs"
    }
  ],
  "command": "bash scripts/tool.sh red-green --package=p --target=lib --test=storage::device::table_tests::a_poll_reports_each_completion_once '--expect=a poll counts that completion as delivered' --carry=t.rs --base=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --head=cccccccccccccccccccccccccccccccccccccccc --watchdog=30.0 --artifacts=/r",
  "expect": "a poll counts that completion as delivered",
  "head": "cccccccccccccccccccccccccccccccccccccccc",
  "legs": {
    "base": {
      "artifact": "/r/local-1-1/local-1-1-1-base.\udcff/artifact.json",
      "attempt_sha256": {
        "stdout": "95aebb28195b8d737effe0df18d71d39c8d8ba6569286fd3930fbc9f9767181e"
      },
      "codegen_units": null,
      "environment": null,
      "exit": 1,
      "lto": null,
      "seconds": 4.0,
      "sha256": "ca3d163bab055381827226140568f3bef7eaac187cebd76878e0b63e9e442356",
      "verdict": "reproduced: on attempt 1"
    }
  },
  "package": "p",
  "release": false,
  "result": "refused: the base leg failed but left no readable artifact.json or attempt output of its own in the receipt: reproduced: on attempt 1",
  "target": "lib",
  "test": "storage::device::table_tests::a_poll_reports_each_completion_once",
  "tool": {
    "executable": "3333333333333333333333333333333333333333333333333333333333333333"
  },
  "watchdog_seconds": 30.0
}
"#;

const TEST: &str = "storage::device::table_tests::a_poll_reports_each_completion_once";
const EXPECT: &str = "a poll counts that completion as delivered";
const COMMAND: &str = "bash scripts/tool.sh red-green --package=p --target=lib \
    --test=storage::device::table_tests::a_poll_reports_each_completion_once \
    '--expect=a poll counts that completion as delivered' --carry=t.rs \
    --base=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --head=cccccccccccccccccccccccccccccccccccccccc \
    --watchdog=30.0 --artifacts=/r";

fn leg(exit: i32, verdict: &str, seconds: f64, evidence: Evidence) -> Leg {
    Leg {
        exit,
        verdict: Text::from(verdict),
        seconds,
        evidence,
        expect_streams: None,
    }
}

/// Seconds round to three places, half to even on the binary value: 0.0005 lies above the half and
/// 2.0625 on it. The proven run and the run refused without the expected text are release runs, the
/// others debug runs. The head leg enters with `expect_streams` set and its entry holds no such member.
#[test]
fn record_writes_each_state_of_the_receipt() {
    let options = Options {
        watchdog: 30.0,
        artifacts: Some(Text::from("r")),
        ..options(TEST, EXPECT)
    };
    assert_ne!(options.watchdog, DEFAULT_WATCHDOG);
    let released = Options {
        release: true,
        ..options.clone()
    };
    let released_command = Text::from(COMMAND.replace(" --artifacts", " --release --artifacts"));
    let (base, head, command) = (
        Text::from("b".repeat(40)),
        Text::from("c".repeat(40)),
        Text::from(COMMAND),
    );
    let carried = [
        (Text::from("t.rs"), Text::from("a".repeat(40))),
        (Text::from("caf\u{e9}.rs"), Text::from("b".repeat(40))),
    ];
    let executable = "3".repeat(64);
    let read = Evidence::Read(Readings {
        artifact: PathBuf::from("/r/local-1-1/local-1-1-1-base/artifact.json"),
        data: b"{}\n".to_vec(),
        outputs: [Some(EXPECT.as_bytes().to_vec()), Some(Vec::new())],
    });
    let red = Leg {
        expect_streams: Some(vec!["stdout"]),
        ..leg(1, "reproduced: on attempt 1", 12.34567, read)
    };
    let green = Leg {
        expect_streams: Some(vec!["stdout"]),
        ..leg(
            0,
            "not reproduced in 1 attempts",
            0.0005,
            Evidence::Read(Readings {
                artifact: PathBuf::from("/r/local-1-1/local-1-1-1-head/artifact.json"),
                data: b"{}\n".to_vec(),
                outputs: [Some(b"ok\n".to_vec()), Some(Vec::new())],
            }),
        )
    };
    let textless = Leg {
        expect_streams: Some(vec![]),
        ..leg(
            1,
            "reproduced: on attempt 1",
            3.0,
            Evidence::Read(Readings {
                artifact: PathBuf::from("/r/local-1-1/local-1-1-1-base/artifact.json"),
                data: b"{}\n".to_vec(),
                outputs: [Some(b"x\n".to_vec()), Some(Vec::new())],
            }),
        )
    };
    let unreadable = leg(
        1,
        "reproduced",
        2.0625,
        Evidence::Unreadable(Text::from("an error")),
    );
    let signal = leg(-9, "", 1.5, Evidence::Absent);
    let partial = leg(
        1,
        "reproduced: on attempt 1",
        4.0,
        Evidence::Read(Readings {
            artifact: PathBuf::from(OsStr::from_bytes(
                b"/r/local-1-1/local-1-1-1-base.\xff/artifact.json",
            )),
            data: b"{}\n".to_vec(),
            outputs: [Some(b"partial\n".to_vec()), None],
        }),
    );
    let no_evidence = format!("the base leg failed but {NO_EVIDENCE}: reproduced: on attempt 1");
    type Row<'a> = (&'a str, Vec<(&'a str, Leg)>, Option<&'a str>, bool, &'a str);
    let rows: [Row; 6] = [
        (
            "proven",
            vec![("base", red), ("head", green)],
            None,
            true,
            PROVEN,
        ),
        (
            "refused without the expected text",
            vec![("base", textless)],
            Some("the test failed on the base without the expected text"),
            true,
            WITHOUT_THE_TEXT,
        ),
        (
            "refused at the base",
            vec![("base", unreadable)],
            Some("the base leg failed but x"),
            false,
            REFUSED_AT_THE_BASE,
        ),
        (
            "refused with standard output alone",
            vec![("base", partial)],
            Some(&no_evidence),
            false,
            PARTIAL,
        ),
        (
            "refused by a signal death",
            vec![("base", signal)],
            Some("exit -9"),
            false,
            SIGNAL_DEATH,
        ),
        (
            "no leg",
            vec![],
            Some("the base leg's tree differs"),
            false,
            NO_LEG,
        ),
    ];
    for (name, legs, reason, release, expected) in rows {
        let reason = reason.map(Text::from);
        let written = record(&Record {
            options: if release { &released } else { &options },
            base: &base,
            head: &head,
            carried: &carried,
            cargo_target_dir: Path::new("/t/red-green/build"),
            executable: (name != "refused without the expected text")
                .then_some(executable.as_str()),
            legs: &legs,
            reason: reason.as_ref(),
            command: if release { &released_command } else { &command },
        });
        assert_eq!(written.as_deref(), Ok(expected), "{name}");
    }
}

/// Each leg of one receipt holds what its own file records, and null where that file records nothing that
/// the receipt can hold. The receipt is written in each row.
#[test]
fn each_leg_of_a_receipt_holds_its_own_environment() {
    let (base, head) = (Text::from("b".repeat(40)), Text::from("c".repeat(40)));
    let (options, command) = (options(TEST, EXPECT), Text::from(COMMAND));
    let (one, other) = (
        r#"{"environment": {"RUSTFLAGS": "--cfg one"}}"#,
        r#"{"environment": {"RUSTFLAGS": "--cfg other"}}"#,
    );
    let (at_one, at_other) = (
        r#"{"RUSTFLAGS":"--cfg one"}"#,
        r#"{"RUSTFLAGS":"--cfg other"}"#,
    );
    for (documents, expected) in [
        ([one, other], [at_one, at_other]),
        (["{}", other], ["null", at_other]),
        ([one, r#"{"environment": {"A": 1e400}}"#], [at_one, "null"]),
    ] {
        let [red, green] = documents.map(|document| {
            let read = Readings {
                artifact: PathBuf::from("/r/artifact.json"),
                data: document.as_bytes().to_vec(),
                outputs: [None, None],
            };
            leg(0, "", 0.0, Evidence::Read(read))
        });
        let written = record(&Record {
            options: &options,
            base: &base,
            head: &head,
            carried: &[],
            cargo_target_dir: Path::new("/t"),
            executable: None,
            legs: &[("base", red), ("head", green)],
            reason: None,
            command: &command,
        });
        let receipt = crate::json::parse(&written.expect("a receipt")).expect("JSON");
        let held = ["base", "head"].map(|name| {
            let mut value = &receipt;
            for key in ["legs", name, "environment"] {
                let Value::Object(object) = value else {
                    panic!("{key} stands in no object");
                };
                value = object.get(key).expect(key);
            }
            crate::json::text(value)
        });
        assert_eq!(held, expected, "{documents:?}");
    }
}

/// A leg's `codegen_units` is the text its `artifact.json` records for
/// `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` in its `environment`, and null for every other document: no
/// such member, a member that is no text, an `environment` or a document that is no object, and bytes
/// that are no JSON or no UTF-8. Its `lto` is the text recorded for `CARGO_PROFILE_RELEASE_LTO`, which
/// the `named` document alone names, and null for the rest. Its `environment` names each variable of the
/// document's object, with the value of a setting that the receipt quotes and null for any other, as for
/// a token, a path or a wrapper. It is null where there is no object and where a member is no text, one
/// that the receipt's writer refuses among them.
#[test]
fn a_leg_holds_the_names_its_artifact_records_and_the_values_of_the_settings_alone() {
    let named = br#"{"environment": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "CARGO_PROFILE_RELEASE_LTO": "false", "RUSTFLAGS": ""}}"#;
    let rows: [(&[u8], Option<&str>, &str); 13] = [
        (
            br#"{"environment": {"KESTRIKE_A_TOKEN": "mark", "LOOM_CHECKPOINT_FILE": "mark", "LOOM_MAX_BRANCHES": "9", "RUSTC_WRAPPER": "mark", "RUSTFLAGS_": "mark", "RUST_MIN_STACK": "8", "SPDK_PKG_CONFIG_PATH": "mark"}}"#,
            None,
            r#"{"KESTRIKE_A_TOKEN":null,"LOOM_CHECKPOINT_FILE":null,"LOOM_MAX_BRANCHES":"9","RUSTC_WRAPPER":null,"RUSTFLAGS_":null,"RUST_MIN_STACK":"8","SPDK_PKG_CONFIG_PATH":null}"#,
        ),
        (
            br#"{"environment": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "KESTRIKE_A": 1e400}}"#,
            Some("16"),
            "null",
        ),
        (
            named,
            Some("16"),
            r#"{"CARGO_PROFILE_RELEASE_CODEGEN_UNITS":"16","CARGO_PROFILE_RELEASE_LTO":"false","RUSTFLAGS":""}"#,
        ),
        (
            br#"{"environment": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16"}}"#,
            Some("16"),
            r#"{"CARGO_PROFILE_RELEASE_CODEGEN_UNITS":"16"}"#,
        ),
        (
            b"\xef\xbb\xbf{\"environment\": {\"CARGO_PROFILE_RELEASE_CODEGEN_UNITS\": \"16\", \"RUSTFLAGS\": \"\"}}",
            None,
            "null",
        ),
        (
            br#"{"environment": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": ""}}"#,
            Some(""),
            r#"{"CARGO_PROFILE_RELEASE_CODEGEN_UNITS":""}"#,
        ),
        (
            br#"{"environment": {"RUSTFLAGS": ""}}"#,
            None,
            r#"{"RUSTFLAGS":""}"#,
        ),
        (
            br#"{"environment": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": 16}}"#,
            None,
            "null",
        ),
        (
            br#"{"environment": ["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"]}"#,
            None,
            "null",
        ),
        (br#"{"release": true}"#, None, "null"),
        (br#"["environment"]"#, None, "null"),
        (b"{\"environment\": {", None, "null"),
        (
            b"{\"environment\": {\"CARGO_PROFILE_RELEASE_CODEGEN_UNITS\": \"\xff\"}}",
            None,
            "null",
        ),
    ];
    for (data, units, environment) in rows {
        let read = Evidence::Read(Readings {
            artifact: PathBuf::from("/r/artifact.json"),
            data: data.to_vec(),
            outputs: [None, None],
        });
        let entry = super::leg("head", &leg(0, "", 0.0, read));
        let Value::Object(entry) = entry else {
            panic!("a leg's entry is an object");
        };
        assert_eq!(
            entry.get("codegen_units"),
            Some(&units.map_or(Value::Null, |units| Value::String(Text::from(units)))),
            "{}",
            String::from_utf8_lossy(data)
        );
        let lto = (data == named).then(|| Value::String(Text::from("false")));
        assert_eq!(
            entry.get("lto"),
            Some(&lto.unwrap_or(Value::Null)),
            "{}",
            String::from_utf8_lossy(data)
        );
        assert_eq!(
            entry.get("environment").map(crate::json::text),
            Some(environment.to_owned()),
            "{}",
            String::from_utf8_lossy(data)
        );
    }
    for evidence in [
        Evidence::Absent,
        Evidence::Unreadable(Text::from("an error")),
    ] {
        let Value::Object(entry) = super::leg("head", &leg(0, "", 0.0, evidence)) else {
            panic!("a leg's entry is an object");
        };
        assert_eq!(entry.get("codegen_units"), Some(&Value::Null));
        assert_eq!(entry.get("lto"), Some(&Value::Null));
        assert_eq!(entry.get("environment"), Some(&Value::Null));
    }
}

#[test]
fn a_non_finite_seconds_is_refused() {
    let options = options(TEST, EXPECT);
    let empty = Text::new();
    let legs = [("base", leg(1, "", f64::NAN, Evidence::Absent))];
    let written = record(&Record {
        options: &options,
        base: &empty,
        head: &empty,
        carried: &[],
        cargo_target_dir: Path::new("/t"),
        executable: None,
        legs: &legs,
        reason: None,
        command: &empty,
    });
    assert!(written.is_err());
}
