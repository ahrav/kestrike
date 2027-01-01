//! The case of the stream that takes a command's lines in the library's test build.

/// Each road on which a command writes its lines leaves the test program's standard output
/// to libtest. In a process of its own the case prints through [`line`](super::line) and
/// [`launch_line`](super::launch_line) and runs a command of the `campaign` binary through
/// [`campaign::run`](crate::campaign::run). On one test thread libtest writes the case's
/// name ahead of its run and the verdict behind it, so a command's line that reaches the
/// process's standard output stands between the two each time. The program's text is
/// libtest's alone up to the outcome, whose line ends at its verdict, and
/// `--show-output` then lists the three lines as what the case printed.
#[test]
fn a_command_s_lines_inside_a_case_leave_its_outcome_line_whole() {
    const ROLE: &str = "CAMPAIGN_OUTPUT_CASE_PRINTS";
    const ID: &str =
        "output::captured_tests::a_command_s_lines_inside_a_case_leave_its_outcome_line_whole";
    if std::env::var_os(ROLE).is_some() {
        super::line("{\"printed\":\"a result\"}");
        super::launch_line("{\"printed\":\"a launch\"}");
        let help = crate::campaign::run("collect", &["--help".into()]);
        assert_eq!(help, crate::exit::Supervisor::Success);
        return;
    }
    let _processes = crate::store::fixture::processes();
    let ran = std::process::Command::new(std::env::current_exe().expect("the test program"))
        .args(["--exact", ID, "--test-threads=1", "--show-output"])
        .env(ROLE, "1")
        .env_remove("RUST_TEST_NOCAPTURE")
        .output()
        .expect("the test program starts");
    let text = String::from_utf8(ran.stdout).expect("the program's text is UTF-8");
    let (outcome, shown) = text
        .split_once("\nsuccesses:\n")
        .unwrap_or_else(|| panic!("no case passed: {text}"));
    assert_eq!(
        outcome,
        format!("\nrunning 1 test\ntest {ID} ... ok\n"),
        "a command's line stands on the program's standard output"
    );
    for printed in [
        "{\"printed\":\"a result\"}\n",
        "{\"printed\":\"a launch\"}\n",
        "usage: campaign collect ",
    ] {
        assert!(shown.contains(printed), "{printed:?} is not in {shown}");
    }
}
