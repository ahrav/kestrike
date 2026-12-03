use kestrike_tools::json::Value;
use kestrike_tools::readiness::RUNBOOKS;

use super::scans::{
    Found, Read, SEALED_WORDS, journal_unread, sealed_unmarked, still_counts, unheld, unrouted,
};
use super::tree::{ALARMS, CASES, committed, index_path, inputs, list};

type Scan = fn(&[Value], &[Value], &Read) -> Result<Found, String>;

fn guide(path: &str) -> bool {
    path.starts_with(&format!("{RUNBOOKS}RB-route-"))
}

#[test]
fn each_scan_finds_rows_of_the_tree_once_the_guides_lose_the_words_its_rule_reads() {
    let (catalog, index) = inputs(&committed).unwrap_or_else(|failure| panic!("{failure}"));
    let rows = list(&catalog, "rows", ALARMS).unwrap_or_else(|failure| panic!("{failure}"));
    let entries =
        list(&index, "entries", &index_path()).unwrap_or_else(|failure| panic!("{failure}"));
    let blank = |path: &str| {
        if guide(path) {
            Ok(String::new())
        } else {
            committed(path)
        }
    };
    let unsealed = |path: &str| committed(path).map(|text| text.replace(SEALED_WORDS, ""));
    let scans: [(&str, Scan, &Read); 5] = [
        ("unrouted", unrouted, &blank),
        ("still_counts", still_counts, &blank),
        ("journal_unread", journal_unread, &blank),
        ("unheld", unheld, &blank),
        ("sealed_unmarked", sealed_unmarked, &unsealed),
    ];
    for (name, scan, planted) in scans {
        assert_eq!(scan(rows, entries, &committed), Ok(Found::new()), "{name}");
        let found = scan(rows, entries, planted).unwrap_or_else(|refusal| panic!("{refusal}"));
        assert!(
            !found.is_empty(),
            "{name} finds no row of the planted guides"
        );
    }
}

#[test]
fn a_case_over_the_tree_fails_and_names_the_path_it_cannot_read() {
    let index = index_path();
    let states = [
        (ALARMS, Err("no regular file")),
        (ALARMS, Err("no UTF-8")),
        (ALARMS, Ok("{")),
        (ALARMS, Ok(r#"{"rows": [], "rows": []}"#)),
        (index.as_str(), Err("no regular file")),
        (index.as_str(), Err("no UTF-8")),
        (index.as_str(), Ok("[")),
        (index.as_str(), Ok(r#"{"entries": [], "entries": []}"#)),
    ];
    for (name, case) in &CASES[..6] {
        assert_eq!(case(&committed), Ok(()), "{name}");
        for (path, state) in &states {
            let planted = |read: &str| match state {
                _ if read != *path => committed(read),
                Ok(text) => Ok((*text).to_owned()),
                Err(reason) => Err((*reason).to_owned()),
            };
            let failure = case(&planted).expect_err(name);
            assert!(
                failure.starts_with(&format!("{path}: ")),
                "{name} over {path} {state:?}: {failure}"
            );
        }
    }
    for (name, case) in CASES {
        for reason in ["no regular file", "no UTF-8"] {
            let planted = |read: &str| {
                if guide(read) {
                    Err(reason.to_owned())
                } else {
                    committed(read)
                }
            };
            let failure = case(&planted).expect_err(name);
            let (path, said) = failure
                .split_once(": ")
                .unwrap_or_else(|| panic!("{name}: {failure}"));
            assert!(guide(path) && said == reason, "{name}: {failure}");
        }
    }
}
