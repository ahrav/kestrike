use std::{collections::BTreeMap, fs, path::PathBuf};

use super::{CASE, evidence, trace};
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
