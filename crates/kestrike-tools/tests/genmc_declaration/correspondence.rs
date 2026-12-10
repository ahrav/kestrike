use std::collections::BTreeSet;

use kestrike_tools::genmc::correspondence::check_correspondence;
use kestrike_tools::genmc::refusal::Error;
use kestrike_tools::python::truthy;

use super::{
    EXPECTED, ROOT, array, member, member_mut, members, object, object_mut, parsed, string, text,
    texts,
};

#[test]
fn each_case_agrees_with_the_litmus_tests_it_names() {
    let declared = parsed("verification/rc11/expected.json");
    let litmus = member(&declared, "tests");
    let cases = member(&EXPECTED, "cases");
    let positive = text("positive");
    for (name, case) in members(cases) {
        let named = ["grace", "cutoff-", "terminal-"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
            || (name.starts_with("credit-") && !name.ends_with("-empty"))
            || (name.starts_with("join-")
                && !["join-earlydetach", "join-ignoresobservers"].contains(&name));
        assert_eq!(truthy(member(case, "litmus")), named, "{name}");
        let outcomes: BTreeSet<&str> = object(case)
            .get("litmus")
            .map_or(&[][..], array)
            .iter()
            .map(|test| string(member(member(litmus, string(test)), "outcome")))
            .collect();
        if named {
            let wanted = if member(case, "expect") == &positive {
                "Never"
            } else {
                "Sometimes"
            };
            assert_eq!(outcomes, BTreeSet::from([wanted]), "{name}");
        }
    }
    let composite = [
        ("fenced", "G10-composite-all-fences"),
        ("weakretire", "G11-composite-retire-fence-dropped"),
        ("weakcertify", "G12-composite-certify-fence-dropped"),
        ("readeralone", "G13-composite-reader-fences-alone"),
    ];
    for readers in ["1", "2"] {
        for (strength, test) in composite {
            let name = format!("grace{readers}-{strength}");
            assert!(
                array(member(member(cases, &name), "litmus")).contains(&text(test)),
                "{name}"
            );
        }
    }
    check_correspondence(&ROOT, &EXPECTED).expect("the cases agree with their litmus tests");
    let rows: [(&str, Option<&[&str]>, &str); 5] = [
        (
            "grace1-weakretire",
            Some(&["G2-grace-pin-fence-dropped"]),
            "grace1-weakretire is declared positive and its litmus tests",
        ),
        (
            "credit-nopark-two",
            Some(&["L1-both-fences"]),
            "credit-nopark-two is declared violation and its litmus tests",
        ),
        (
            "grace1-seq",
            Some(&["G99-absent"]),
            "grace1-seq names an undeclared litmus test",
        ),
        (
            "grace1-bumprelaxed",
            None,
            "grace1-bumprelaxed names no litmus list",
        ),
        (
            "grace1-weakpin",
            Some(&[
                "G2-grace-pin-fence-dropped",
                "G4-grace-retire-fence-dropped",
            ]),
            "grace1-weakpin is declared violation and its litmus tests",
        ),
    ];
    for (name, listed, reason) in rows {
        let mut drifted = EXPECTED.clone();
        let case = object_mut(member_mut(member_mut(&mut drifted, "cases"), name));
        match listed {
            None => {
                case.remove("litmus");
            }
            Some(tests) => case.insert("litmus", texts(tests)),
        }
        match check_correspondence(&ROOT, &drifted) {
            Err(Error::Refusal(refusal)) => {
                assert!(refusal.reason().contains(reason), "{name}: {refusal}");
            }
            other => panic!("{name}: a refusal, not {other:?}"),
        }
    }
}
