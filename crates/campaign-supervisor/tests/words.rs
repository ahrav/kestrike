#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::process::{Command, Output, Stdio};

const COMMANDS: [&str; 17] = [
    "admit",
    "calibrate",
    "collect",
    "configure",
    "confirm",
    "corpus",
    "dispatch",
    "dispose",
    "findings",
    "fuzz",
    "fuzz-status",
    "report",
    "show",
    "status",
    "sweep",
    "sweep-status",
    "triage",
];

const ROUTES: [&str; 5] = [
    "sim",
    "hardware",
    "hardware-gate",
    "gate",
    "admission-probe",
];

fn campaign(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_campaign"))
        .args(args)
        .env_remove("CAMPAIGN_CGROUP_ROOT")
        .stdin(Stdio::null())
        .output()
        .expect("the binary starts")
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("the binary prints UTF-8")
}

fn listed(list: &str) -> Vec<&str> {
    list.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|word| COMMANDS.contains(word) || ROUTES.contains(word))
        .collect()
}

#[test]
fn the_command_list_answers_help_at_exit_0_and_no_command_at_exit_2() {
    let help = campaign(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert_eq!(text(&help.stderr), "");
    let list = text(&help.stdout);
    assert!(list.starts_with("usage: campaign <command> "), "{list}");
    let mut named = listed(list);
    named.sort_unstable();
    let mut expected: Vec<&str> = COMMANDS.into_iter().chain(ROUTES).collect();
    expected.sort_unstable();
    assert_eq!(named, expected, "{list}");

    let none = campaign(&[]);
    assert_eq!(none.status.code(), Some(2));
    assert_eq!(text(&none.stdout), "");
    assert_eq!(text(&none.stderr), list);

    let unknown = campaign(&["swep"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert_eq!(text(&unknown.stdout), "");
    assert_eq!(
        text(&unknown.stderr),
        format!("campaign: no such command\n{list}")
    );
}
