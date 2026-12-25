use std::path::Path;

use super::{MEMBER, split};
use crate::measure::sha256;

const MEMBERS: &str = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures/members";

fn refusal(text: &str) -> String {
    match split(text.as_bytes()) {
        Ok(_) => panic!("split takes {text}"),
        Err(refused) => refused,
    }
}

#[test]
fn the_split_takes_and_refuses_each_file_of_the_cell_s_members_fixtures_as_their_list_states() {
    let members = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(MEMBERS);
    let read = |name: &str| {
        std::fs::read(members.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    };
    let list = String::from_utf8(read("expected.txt")).unwrap();
    let mut listed = Vec::new();
    for line in list.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let lettered = |name: &str| {
            name.bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        };
        assert!(
            words[0].strip_suffix(".json").is_some_and(lettered),
            "{line}"
        );
        listed.push(words[0].to_owned());
        let split = split(&read(words[0]));
        match words[1..] {
            ["refused"] => assert!(split.is_err(), "{line}"),
            ["taken", digest, retired, invalidate, replace, budget] => {
                let split = split.unwrap_or_else(|refused| panic!("{line}: {refused}"));
                assert_eq!(sha256::hex(split.plain.as_bytes()), digest, "{line}");
                let share = |share: (u64, u64)| format!("{}/{}", share.0, share.1);
                let member = split.member;
                let stated = [
                    member.retired_units.to_string(),
                    share(member.invalidate_share),
                    share(member.replace_share),
                    member.attach_budget_bytes.to_string(),
                ];
                assert_eq!(stated, [retired, invalidate, replace, budget], "{line}");
            }
            _ => panic!("{line}"),
        }
    }
    let mut files: Vec<String> = (std::fs::read_dir(&members).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".json"))
        .collect();
    files.sort();
    assert_eq!(listed, files, "the list names each file once, in order");
    assert!(listed.len() >= 16);
}

#[test]
fn each_refusal_names_its_member_and_its_rule() {
    let member = |values: &str| format!("{{\"kind\":\"a\",\"{MEMBER}\":{{{values}}}}}");
    let whole = "\"retired_units\":1,\"invalidate_share\":0,\"replace_share\":0,\"attach_budget_bytes\":268435456";
    assert!(split(member(whole).as_bytes()).is_ok());
    let cases = [
        (
            whole.replace("\"retired_units\":1", "\"retired_units\":0"),
            "composition.retired_units: is not an integer from 1 to 4294967295",
        ),
        (
            whole.replace("\"invalidate_share\":0", "\"invalidate_share\":1"),
            "composition.invalidate_share: is not a decimal from 0 to below 1 in 0 to 9 digits",
        ),
        (
            whole.replace("\"replace_share\":0", "\"replace_share\":0.1234567891"),
            "composition.replace_share: is not a decimal from 0 to below 1 in 0 to 9 digits",
        ),
        (
            whole.replace(
                "\"invalidate_share\":0,\"replace_share\":0",
                "\"invalidate_share\":0.5,\"replace_share\":0.51",
            ),
            "composition.replace_share: sums with invalidate_share to more than 1",
        ),
        (
            whole.replace("268435456", "134217728"),
            "composition.attach_budget_bytes: is not a power of two from 268435456 to 4294967296",
        ),
        (
            whole.replace("268435456", "8589934592"),
            "composition.attach_budget_bytes: is not a power of two from 268435456 to 4294967296",
        ),
        (
            format!("{whole},\"more\":1"),
            "composition.more: the key is unknown",
        ),
        (
            whole.replace("\"retired_units\":1,", ""),
            "composition.retired_units: the key is missing",
        ),
    ];
    for (values, refused) in cases {
        assert_eq!(refusal(&member(&values)), refused);
    }
    assert_eq!(
        refusal("{\"kind\":\"a\"}"),
        "composition: the key is missing"
    );
    let first = format!("{{\"{MEMBER}\":{{{whole}}},\"kind\":\"a\"}}");
    assert_eq!(
        refusal(&first),
        "composition: the member is not the file's last"
    );
    let escaped = member(whole).replace("\"composition\"", "\"compositio\\u006e\"");
    assert_eq!(
        refusal(&escaped),
        "composition: its text is not a plain last member"
    );
    assert_eq!(refusal("[]"), "is not an object");
}
