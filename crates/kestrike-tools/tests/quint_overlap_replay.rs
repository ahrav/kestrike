#![cfg(target_os = "linux")]

#[test]
fn overlap_replays_its_frozen_cli_outcomes_and_refusals() {
    crate::quint_family_cli::check(
        "overlap",
        61,
        "3f77bbdb0cedd5e56f2c53c3235f81802650a501",
        "420f920d3da2ec2be91f23e9045126830aea90ee",
        include_str!("quint_overlap_cli_recorded.json"),
    );
}
