//! The case of the refusal that the word `revisions` holds for each runbook it refuses.

use super::refusal;

/// A row's content can be nearly as long as its runbook, and a head can change many runbooks. The
/// refusal of each is held at the length that the tool prints, with the count of the characters left
/// out, and not with the whole contents of both commits.
#[test]
fn a_refusal_is_held_at_the_length_of_its_line() {
    let long = || Err("x".repeat(4_194_304));
    let held = refusal(b"docs/RB-a.md", "base", long(), long()).expect("the runbook is refused");
    assert!(held.starts_with("activation-records: docs/RB-a.md: at the head xxx"));
    assert!(held.ends_with(" characters more)\n"));
    assert!(held.len() < 1_100, "{} bytes", held.len());
}
