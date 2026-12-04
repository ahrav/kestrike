use std::ffi::OsString;
use std::path::Path;

use super::{HELP, parsed};
use crate::args::Parsed;
use crate::hardware_lane::manifest_path;

fn arguments(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

#[test]
fn the_help_is_the_tool_s_own_text_for_run() {
    let top = Path::new("/top");
    match parsed(top, &arguments(&["-h"])) {
        Parsed::Help(help) => assert_eq!(help, HELP),
        _ => panic!("-h asks for the help"),
    }
    assert!(HELP.contains("The checkout tracks\n`Cargo.lock`"));
}

#[test]
fn the_defaults_are_the_lane_s() {
    let top = Path::new("/top");
    let Parsed::Run(options) = parsed(top, &arguments(&["--profile", "p", "--role", "r"])) else {
        panic!("the two required options suffice");
    };
    assert_eq!(options.manifest, manifest_path(top));
    assert_eq!(options.artifacts, "target/hardware");
    assert_eq!(options.cargo, "cargo");
    assert_eq!(options.observer, "");
    assert_eq!(options.controller, None);
    assert_eq!(options.environment, None);
    assert_eq!(options.run_id, None);
    let episode = options
        .episode
        .into_string()
        .expect("the default episode is UTF-8");
    let rest = episode
        .strip_prefix(&format!("local-{}-", std::process::id()))
        .expect("the default episode names this process");
    assert!(
        !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()),
        "{episode}"
    );
}

#[test]
fn an_empty_environment_file_names_none_and_an_empty_controller_stands() {
    let top = Path::new("/top");
    let given = arguments(&[
        "--profile",
        "p",
        "--role",
        "r",
        "--environment",
        "",
        "--controller",
        "",
    ]);
    let Parsed::Run(options) = parsed(top, &given) else {
        panic!("the options are read");
    };
    assert_eq!(options.environment, None);
    assert_eq!(
        options.controller.map(|text| text.to_string()),
        Some(String::new())
    );
}
