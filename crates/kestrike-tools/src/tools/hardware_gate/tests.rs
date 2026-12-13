use std::ffi::OsString;
use std::path::Path;

use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
#[cfg(target_os = "linux")]
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds how an inline program of the hardware workflow ended under Python
/// 3.9.25 over a run's jobs or a revision's workflow and lane script, with the `GITHUB_ENV` and
/// `GITHUB_OUTPUT` files it left, and the tool's word ends alike and leaves the same bytes.
#[cfg(target_os = "linux")]
#[test]
fn each_recorded_step_ends_as_the_program_did_and_leaves_its_files() {
    replay(include_str!("recorded.json"), |row| {
        answer(&row.words(), row.dir, &|name| {
            row.env(name).map(OsString::from)
        })
    });
}

#[test]
fn a_command_line_of_another_form_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["admission"],
        &["admission", "jobs.json", "more"],
        &["revision"],
        &["revision", "workspace"],
        &["gate", "jobs.json"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let refused = answer(&args, Path::new("."), &|_| None);
        assert_eq!(refused, Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_revision_file_behind_a_link_is_refused_with_its_target_unread() {
    use std::fs;
    use std::os::unix::fs::symlink;

    use crate::paths::tests::Scratch;

    const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
    const LANE: &str = "scripts/rust-lane.sh";
    const PINNED: &str = "env:\n  OUTSIDE: \"outside-bytes\"\n\njobs:\n";
    let arms: [(&str, &str, &str, &[u8]); 5] = [
        ("hardware", WORKFLOW, "outside/workflow", PINNED.as_bytes()),
        ("fis", WORKFLOW, "outside/workflow", PINNED.as_bytes()),
        ("fis", LANE, "outside/lane", b"\xffoutside-bytes\n"),
        ("hardware", ".github", "outside/github", b""),
        ("hardware", WORKFLOW, "revision/kept.yml", PINNED.as_bytes()),
    ];
    for (job, linked, target, bytes) in arms {
        let scratch = Scratch::new("revision-link");
        let (top, target) = (scratch.0.join("revision"), scratch.0.join(target));
        for file in [WORKFLOW, LANE] {
            let path = top.join(file);
            fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
            fs::write(&path, if file == WORKFLOW { PINNED } else { "" }).expect("a file");
        }
        if linked == ".github" {
            let held = target.join("workflows");
            fs::create_dir_all(&held).expect("a directory outside");
            fs::write(held.join("agent-checks.yml"), PINNED).expect("a file outside");
            fs::remove_dir_all(top.join(linked)).expect("the revision's directory");
        } else {
            fs::create_dir_all(target.parent().expect("a parent")).expect("a directory");
            fs::write(&target, bytes).expect("the link's target");
            fs::remove_file(top.join(linked)).expect("the revision's file");
        }
        symlink(&target, top.join(linked)).expect("a link");
        let (pins, output) = (scratch.0.join("env"), scratch.0.join("output"));
        let env = |name: &str| match name {
            "GITHUB_ENV" => Some(OsString::from(&pins)),
            "GITHUB_OUTPUT" => Some(OsString::from(&output)),
            "NATIVE_SPDK" => Some(OsString::new()),
            _ => None,
        };
        let args = [OsString::from("revision"), OsString::from(job)];
        let stop = answer(&args, &top, &env).expect_err("a link is refused");
        let named = if linked == ".github" {
            WORKFLOW
        } else {
            linked
        };
        assert_eq!(
            (stop.code, stop.named, stop.stdout.as_str()),
            (1, true, ""),
            "{job} {linked}: {}",
            stop.stderr
        );
        assert_eq!(
            stop.stderr,
            format!(
                "{named} is no regular file of the revision: a link, another entry or a refused \
                 open stands on its path"
            ),
            "{job} {linked}"
        );
        assert!(!pins.exists(), "{job} {linked}: the pins are written");
        assert!(!output.exists(), "{job} {linked}: the split is written");
    }
}
