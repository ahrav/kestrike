use super::{Operator, form};

const SLOTS: [&str; 2] = ["escalation_owner", "approver"];

fn read(text: &str) -> Result<Operator, String> {
    Operator::read("op.json".to_owned(), text, &SLOTS)
}

#[test]
fn each_role_slot_binds_the_persons_its_list_names_and_two_lists_may_overlap() {
    let apart = r#"{"escalation_owner": ["ada"], "approver": ["grace"], "store_table": "t"}"#;
    let apart = read(apart).expect("two lists of one person each");
    assert_eq!(apart.path(), "op.json");
    assert_eq!(apart.list("escalation_owner"), ["ada"]);
    assert_eq!(apart.list("approver"), ["grace"]);
    assert!(apart.list("store_table").is_empty() && apart.list("oncall").is_empty());
    assert!(apart.holds("ada") && apart.holds("grace"));
    assert!(!apart.holds("Ada") && !apart.holds("t") && !apart.holds("approver"));
    let overlap = r#"{"approver": ["grace", "ada"], "escalation_owner": ["ada"]}"#;
    let overlap = read(overlap).expect("two lists that share a person");
    assert_eq!(overlap.list("escalation_owner"), ["ada"]);
    assert_eq!(overlap.list("approver"), ["grace", "ada"]);
}

#[test]
fn a_role_that_is_absent_or_no_list_of_distinct_names_is_refused_without_its_value() {
    #[rustfmt::skip]
    let refused = [
        (r#"{"approver": ["zed"]}"#, "it holds no role `escalation_owner`"),
        (r#"{"escalation_owner": ["zed"], "approver": "storage-pager"}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed"], "approver": []}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed"], "approver": ["storage-pager", "storage-pager"]}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed"], "approver": ["storage-pager", "Storage-Pager"]}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed"], "approver": ["storage pager"]}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed"], "approver": ["{storage-pager}"]}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed"], "approver": [7]}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed"], "approver": ["zed"]}"#, "the role slots list one person between them, and two different persons sign"),
        (r#"{"escalation_owner": ["zed"], "approver": ["ZED"]}"#, "the role slots list one person between them, and two different persons sign"),
        (r#"{"escalation_owner": ["zed"], "escalation_owner": ["storage-pager"], "approver": ["ada"]}"#, "an object repeats a key"),
        (r#"["zed", "storage-pager"]"#, "it is no JSON object"),
        (r#"{"escalation_owner": ["zed"], "approver": ["storage-pager"], "n": 1e999}"#, "it holds a number that strict JSON does not write"),
    ];
    let mut wrong = Vec::new();
    for (text, reason) in refused {
        match read(text) {
            Err(found) if found == reason => {}
            other => wrong.push(format!("{text} reads {other:?}, with no {reason:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let cut = read(r#"{"escalation_owner": ["zed"], "approver": ["storage-pager"]"#);
    let cut = cut.expect_err("a text that ends inside its object");
    assert!(cut.starts_with("it is no JSON: "), "{cut}");
    assert!(!cut.contains("zed") && !cut.contains("storage"), "{cut}");
    assert_eq!(
        form(&SLOTS),
        "for each of the role slots [escalation_owner, approver] the file holds a list of one or \
         more persons' names, each a text of visible ASCII characters with no brace, and each \
         once, a letter's case set aside; a pager or a group binds no signer"
    );
}
