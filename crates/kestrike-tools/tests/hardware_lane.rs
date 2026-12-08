#![cfg(target_os = "linux")]
//! The tests run `hardware-lane` through the tools binary in a scratch directory.
//! `Scratch::new(true)` copies the committed hardware manifest into that directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const NAMED_BY: &str = "; name the host's row with KESTRIKE_HARDWARE_PLATFORM\n";
const USAGE: &str = "usage: hardware-lane [-h] {run,judge,sweep,platform} ...\n";

struct Scratch(PathBuf);

impl Scratch {
    fn new(manifest: bool) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let scratch = Self(make_temp_dir("hardware-lane-", &root).expect("the scratch is made"));
        fs::create_dir(scratch.0.join("scripts")).expect("the scripts directory is made");
        if manifest {
            let committed =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/hardware-profiles.json");
            fs::copy(committed, scratch.0.join("scripts/hardware-profiles.json"))
                .expect("the manifest is copied");
        }
        scratch
    }

    fn ran(&self, words: &[&str], platform: Option<&str>) -> (Option<i32>, String, String) {
        let mut command = Command::new(BINARY);
        command
            .arg(&self.0)
            .arg("hardware-lane")
            .args(words)
            .current_dir(&self.0)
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
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn platform_exits_0_for_a_row_of_the_manifest_and_1_with_the_refusal_otherwise() {
    let scratch = Scratch::new(true);
    let empty = String::new;
    assert_eq!(
        scratch.ran(&["platform"], Some("x86_64-nitro-ebs")),
        (Some(0), empty(), empty())
    );
    assert_eq!(
        scratch.ran(&["platform"], None),
        (Some(1), empty(), format!("no platform row named{NAMED_BY}"))
    );
    for row in ["no-such-row", ""] {
        assert_eq!(
            scratch.ran(&["platform"], Some(row)),
            (
                Some(1),
                empty(),
                format!("no platform row '{row}'{NAMED_BY}")
            )
        );
    }
    let bare = Scratch::new(false);
    let (code, out, err) = bare.ran(&["platform"], Some("x86_64-nitro-ebs"));
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert!(
        err.ends_with("No such file or directory (os error 2)\n"),
        "{err}"
    );
}

#[test]
fn the_root_refuses_a_missing_or_unknown_command_with_its_usage_and_prints_it_for_help() {
    let scratch = Scratch::new(true);
    let required =
        format!("{USAGE}hardware-lane: error: the following arguments are required: command\n");
    assert_eq!(scratch.ran(&[], None), (Some(2), String::new(), required));
    let unknown = format!(
        "{USAGE}hardware-lane: error: argument command: invalid choice: 'fleet' (choose from 'run', \
         'judge', 'sweep', 'platform')\n"
    );
    assert_eq!(
        scratch.ran(&["fleet"], None),
        (Some(2), String::new(), unknown)
    );
    for help in ["-h", "--help"] {
        assert_eq!(
            scratch.ran(&[help], None),
            (Some(0), USAGE.to_owned(), String::new())
        );
    }
}
