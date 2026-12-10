use std::ffi::OsString;
use std::path::Path;
use std::{collections::BTreeMap, fs, path::PathBuf};

use super::{CASE, evidence, trace};
use crate::fixtures::tests::script;
use crate::measurement_frame::tracked_tree::{commit, repository};
use crate::paths::tests::Scratch;

const END: &str = "+++ exited with 0 +++\n";

fn judge(tape: &str, extra: &str, inherited: bool, socket: bool) -> Result<(), String> {
    let scratch = Scratch::new("measure-trace");
    fs::write(
        scratch.0.join("trace.100"),
        format!("execve(\"/test\", [\"/test\", \"--exact\", \"{CASE}\"], 0x1) = 0\n{extra}{END}"),
    )
    .unwrap();
    let tool = |verb: &str, action: &str| {
        format!(
            "execve(\"/proc/self/fd/3\", [\"/proc/self/fd/3\", \"/top\", \"{verb}\", \"{action}\", \"--flag\"], 0x1) = 0 (DELAYED)\n"
        )
    };
    fs::write(
        scratch.0.join("trace.200"),
        format!("{}{tape}", tool("measure-tape", "tape")),
    )
    .unwrap();
    fs::write(
        scratch.0.join("trace.300"),
        format!("{}{END}", tool("measure-judge", "samples")),
    )
    .unwrap();
    let census = |inherit, parent_socket| {
        let count = if inherit { 4 } else { 3 };
        let child = (0..count)
            .map(|fd| (fd, PathBuf::from("/dev/null")))
            .collect();
        let parent = if parent_socket {
            BTreeMap::from([(3, "socket:[12]".into())])
        } else {
            BTreeMap::new()
        };
        trace::Census { child, parent }
    };
    let stops = BTreeMap::from([
        (200, census(inherited, false)),
        (300, census(false, socket)),
    ]);
    trace::judge(&scratch.0, &stops).map_err(|e| e.to_string())
}

#[test]
fn a_complete_trace_keeps_only_standard_descriptors() {
    assert_eq!(judge(END, "", false, false), Ok(()));
    assert!(
        judge(END, "", true, false)
            .unwrap_err()
            .contains("descriptors")
    );
    assert!(
        judge(END, "", false, true)
            .unwrap_err()
            .contains("after attach")
    );
}

#[test]
fn a_socket_attempt_or_extra_exec_or_incomplete_trace_is_refused() {
    assert!(
        judge(
            END,
            "socket(AF_NETLINK, SOCK_DGRAM, NETLINK_KOBJECT_UEVENT) = 7\n",
            true,
            false
        )
        .unwrap_err()
        .contains("socket creation")
    );
    assert!(
        judge(
            &format!("socketpair(AF_UNIX, SOCK_STREAM, 0, []) = -1 EPERM\n{END}"),
            "",
            false,
            false
        )
        .unwrap_err()
        .contains("socket creation")
    );
    assert!(
        judge(
            END,
            "execve(\"/usr/bin/systemctl\", [\"systemctl\"], 0x1) = 0\n",
            false,
            false
        )
        .unwrap_err()
        .contains("unexpected exec")
    );
    assert!(
        judge("", "", false, false)
            .unwrap_err()
            .contains("successful end")
    );
}

#[test]
fn only_a_whole_record_of_the_expected_executables_credits_attach() {
    let id = evidence::Identity {
        commit: "commit".into(),
        exe: "exe".into(),
        tools: "tools".into(),
    };
    let whole = r#"RECORD {"commit":"commit","executable_sha256":"exe","tools_sha256":"tools","kernel_read":"ok","cut":null,"judge":null,"teardown":null,"release":null,"limit":null,"unstopped":null,"opens":[{"open":"cold","session":1}]}"#;
    evidence::record(whole, &id).unwrap();
    for bad in [
        whole.replace("\"exe\"", "\"other\""),
        whole.replace("\"cold\"", "\"refused\""),
        whole.replace("\"cut\":null,", ""),
        whole.replace("\"cut\":null", "\"cut\":null,\"cut\":null"),
        format!("{whole}\n{whole}"),
    ] {
        assert!(evidence::record(&bad, &id).is_err(), "{bad}");
    }
}

fn handed(other: &Path, sudo_uid: &str) -> Vec<(OsString, OsString)> {
    vec![
        ("GIT_DIR".into(), other.join(".git").into()),
        ("GIT_WORK_TREE".into(), other.into()),
        ("HOME".into(), other.into()),
        ("SUDO_UID".into(), sudo_uid.into()),
    ]
}

#[test]
fn the_head_is_the_selected_checkout_s_under_another_repository_s_git_dir() {
    let selected = repository("measure-trace-selected", &[("file", b"selected")]);
    let head = commit(&selected.0, "selected");
    let other = repository("measure-trace-other", &[("file", b"other")]);
    assert_ne!(commit(&other.0, "other"), head);
    let found = evidence::head(
        Path::new("/usr/bin/git"),
        &selected.0,
        handed(&other.0, "4242"),
    );
    assert_eq!(found.map_err(|error| error.to_string()), Ok(head));
}

#[test]
fn a_refusing_git_gets_sudo_uid_alone_and_its_standard_error_ends_the_error_within_the_bound() {
    let scratch = Scratch::new("measure-trace-git");
    let git = scratch.0.join("git");
    script(
        &git,
        r#"#!/bin/sh
if [ "${SUDO_UID-}" = flood ]; then printf '%02000d' 0 >&2; exit 128; fi
echo "owner ${SUDO_UID-unset} dir ${GIT_DIR-unset} tree ${GIT_WORK_TREE-unset} home ${HOME-unset}" >&2
exit 128
"#,
    );
    let refused = |sudo_uid: &str| {
        evidence::head(&git, &scratch.0, handed(&scratch.0, sudo_uid))
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        refused("4242"),
        "git rev-parse: exit status: 128: owner 4242 dir unset tree unset home unset"
    );
    assert_eq!(
        refused("flood"),
        format!("git rev-parse: exit status: 128: {}", "0".repeat(1024))
    );
}
