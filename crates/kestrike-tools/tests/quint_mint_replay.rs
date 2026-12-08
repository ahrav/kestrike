#![cfg(target_os = "linux")]

#[test]
fn mint_replays_its_frozen_cli_outcomes_and_refusals() {
    crate::quint_family_cli::check(
        "mint",
        41,
        "74859fd8269fa1d9534b85597bb2597823dbe247",
        "272b14f2dda1f67fdb0e3c6a473132143c644cbe",
        include_str!("quint_mint_cli_recorded.json"),
    );
}
