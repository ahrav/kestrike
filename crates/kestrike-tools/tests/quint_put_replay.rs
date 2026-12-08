#![cfg(target_os = "linux")]

#[test]
fn put_replays_its_frozen_cli_outcomes_and_refusals() {
    crate::quint_family_cli::check(
        "put",
        33,
        "264aa4b9bf274499f13fa032c37e3c29c5600710",
        "78f01445ee3f1724b11a33cbe084554026cde3b4",
        include_str!("quint_put_cli_recorded.json"),
    );
}
