#![cfg(target_os = "linux")]
//! The tests run `hardware-lane` through the tools binary in a scratch directory.
//! `laid(true)` copies the committed hardware manifest into that directory.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const NAMED_BY: &str = "; name the host's row with KESTRIKE_HARDWARE_PLATFORM\n";
const USAGE: &str = "usage: hardware-lane [-h] {run,judge,sweep,platform} ...\n";

fn laid(manifest: bool) -> Scratch {
    let scratch = Scratch::within(scratch_root(), "hardware-lane");
    fs::create_dir(scratch.0.join("scripts")).expect("the scripts directory is made");
    if manifest {
        let committed =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/hardware-profiles.json");
        fs::copy(committed, scratch.0.join("scripts/hardware-profiles.json"))
            .expect("the manifest is copied");
    }
    scratch
}

fn ran(scratch: &Scratch, words: &[&str], platform: Option<&str>) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command
        .arg(&scratch.0)
        .arg("hardware-lane")
        .args(words)
        .current_dir(&scratch.0)
        .stdin(Stdio::null())
        .env_remove("KESTRIKE_HARDWARE_PLATFORM");
    if let Some(platform) = platform {
        command.env("KESTRIKE_HARDWARE_PLATFORM", platform);
    }
    let output = command.output().expect("the tool runs");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn platform_exits_0_for_a_row_of_the_manifest_and_1_with_the_refusal_otherwise() {
    let scratch = laid(true);
    let empty = String::new;
    assert_eq!(
        ran(&scratch, &["platform"], Some("x86_64-nitro-ebs")),
        (Some(0), empty(), empty())
    );
    assert_eq!(
        ran(&scratch, &["platform"], None),
        (Some(1), empty(), format!("no platform row named{NAMED_BY}"))
    );
    for row in ["no-such-row", ""] {
        assert_eq!(
            ran(&scratch, &["platform"], Some(row)),
            (
                Some(1),
                empty(),
                format!("no platform row '{row}'{NAMED_BY}")
            )
        );
    }
    let bare = laid(false);
    let (code, out, err) = ran(&bare, &["platform"], Some("x86_64-nitro-ebs"));
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert!(
        err.ends_with("No such file or directory (os error 2)\n"),
        "{err}"
    );
}

/// The refusal of the manifest's check is one line whatever a name in it holds. The manifest
/// declares an empty profile under a name that holds a carriage return and a line feed, U+2028 and
/// the no-break space U+00A0, and the check's refusal names that profile as the manifest does. A
/// `platform` that writes the refusal as it stands writes more than one line here. One that
/// replaces a line feed alone leaves the carriage return and U+2028, at each of which a reader of
/// lines ends a line, and one that writes the line through `text::escaped` writes U+00A0 as
/// `\xa0`.
#[test]
fn a_manifest_name_that_holds_a_line_feed_leaves_platform_s_refusal_on_one_line() {
    use kestrike_tools::json::{self, Object, Value};

    let scratch = laid(true);
    let path = scratch.0.join("scripts/hardware-profiles.json");
    let committed = fs::read_to_string(&path).expect("the manifest reads");
    let Ok(Value::Object(mut manifest)) = json::parse(&committed) else {
        panic!("the committed manifest is a JSON object");
    };
    let Some(Value::Object(profiles)) = manifest.get_mut("profiles") else {
        panic!("the committed manifest holds its profiles as an object");
    };
    profiles.insert("a\r\nb\u{2028}c\u{a0}d", Value::Object(Object::new()));
    fs::write(&path, json::line(&Value::Object(manifest))).expect("the manifest is written");
    assert_eq!(
        ran(&scratch, &["platform"], Some("x86_64-nitro-ebs")),
        (
            Some(1),
            String::new(),
            "malformed hardware manifest: profile a\\r\\nb\\u2028c\u{a0}d\n".to_owned()
        )
    );
}

#[test]
fn the_root_refuses_a_missing_or_unknown_command_with_its_usage_and_prints_it_for_help() {
    let scratch = laid(true);
    let required =
        format!("{USAGE}hardware-lane: error: the following arguments are required: command\n");
    assert_eq!(ran(&scratch, &[], None), (Some(2), String::new(), required));
    let unknown = format!(
        "{USAGE}hardware-lane: error: argument command: invalid choice: 'fleet' (choose from 'run', \
         'judge', 'sweep', 'platform')\n"
    );
    assert_eq!(
        ran(&scratch, &["fleet"], None),
        (Some(2), String::new(), unknown)
    );
    for help in ["-h", "--help"] {
        assert_eq!(
            ran(&scratch, &[help], None),
            (Some(0), USAGE.to_owned(), String::new())
        );
    }
}
