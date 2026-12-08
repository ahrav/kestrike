#![cfg(target_os = "linux")]

#[test]
fn fill_replays_its_frozen_cli_outcomes_and_refusals() {
    crate::quint_family_cli::check(
        "fill",
        24,
        "e705e6baaf41f2e6004aa75fce3b9218d76b4e93",
        "c34dfe2c2d9c2d000fbf6f27a7b180e40bf96a70",
        include_str!("quint_fill_cli_recorded.json"),
    );
}
