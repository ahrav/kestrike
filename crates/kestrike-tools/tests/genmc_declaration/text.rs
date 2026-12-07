use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use kestrike_tools::json::Value;

use super::{
    EXPECTED, ROOT, array, entries, entry, has, member, members, package, parsed, read_repo,
    string, text, texts,
};

fn expectations<'n>(pairs: impl IntoIterator<Item = (String, &'n str)>) -> BTreeMap<String, Value> {
    pairs
        .into_iter()
        .map(|(name, expect)| (name, text(expect)))
        .collect()
}

#[test]
fn the_declaration_names_the_pinned_route_and_cases() {
    assert_eq!(
        member(&EXPECTED, "upstream"),
        &text("9f6c4c0772d0c42b325681581acc6a0f3eb9b5f7")
    );
    assert_eq!(
        (
            member(&EXPECTED, "llvm"),
            member(member(&EXPECTED, "rustc"), "llvm")
        ),
        (&text("22.1.8"), &text("22.1.8"))
    );
    assert_eq!(
        member(&EXPECTED, "options"),
        &texts(&["-rc11", "--disable-estimation"])
    );
    let cases = member(&EXPECTED, "cases");
    let qualification = expectations(
        [
            ("sb_sc", "positive"),
            ("sb_prior_rmw", "positive"),
            ("sb_relaxed", "violation"),
            ("intrinsic_boundaries", "positive"),
            ("wrap_falsifier", "violation"),
        ]
        .map(|(name, expect)| (name.to_owned(), expect)),
    );
    let declared: BTreeMap<String, Value> = qualification
        .keys()
        .map(|name| (name.clone(), member(member(cases, name), "expect").clone()))
        .collect();
    assert_eq!(declared, qualification);
    let credit = expectations(["seq", "fenced", "nopark", "noclear"].into_iter().flat_map(
        |strength| {
            ["empty", "stale", "pool1", "two"].map(|state| {
                let holds = ["seq", "fenced"].contains(&strength) || state == "empty";
                (
                    format!("credit-{strength}-{state}"),
                    if holds { "positive" } else { "violation" },
                )
            })
        },
    ));
    let strengths = [
        "seq",
        "fenced",
        "weakpin",
        "readeralone",
        "weakretire",
        "weakcertify",
        "bumprelaxed",
        "startrelaxed",
    ];
    let mut grace = expectations(["1", "2"].into_iter().flat_map(|readers| {
        strengths.map(|strength| {
            let holds = ["seq", "fenced", "weakretire", "weakcertify"].contains(&strength);
            (
                format!("grace{readers}-{strength}"),
                if holds { "positive" } else { "violation" },
            )
        })
    }));
    for name in ["grace1-claimmisencoded", "grace2-claimmisencoded"] {
        grace.insert(name.to_owned(), text("violation"));
    }
    let cutoff = expectations(
        [
            ("cutoff-pinfirst", "positive"),
            ("cutoff-cutofffirst", "violation"),
            ("cutoff-admitted", "violation"),
            ("cutoff-refused", "violation"),
            ("cutoff-refusalkeeps", "violation"),
            ("terminal-own", "positive"),
            ("terminal-none", "violation"),
            ("terminal-observed", "violation"),
        ]
        .map(|(name, expect)| (name.to_owned(), expect)),
    );
    let join = expectations(
        [
            ("join-production", "positive"),
            ("join-relaxedobserve", "violation"),
            ("join-relaxeddepart", "violation"),
            ("join-earlydetach", "violation"),
            ("join-ignoresobservers", "violation"),
        ]
        .map(|(name, expect)| (name.to_owned(), expect)),
    );
    let declared: BTreeMap<String, Value> = members(cases)
        .into_iter()
        .map(|(name, case)| (name.to_owned(), member(case, "expect").clone()))
        .collect();
    let mut all = qualification.clone();
    for part in [&credit, &grace, &cutoff, &join] {
        all.extend(part.clone());
    }
    assert_eq!(declared, all);
    let profiles = member(&EXPECTED, "profiles");
    let scheduled: Vec<&str> = grace
        .keys()
        .map(String::as_str)
        .filter(|name| name.starts_with("grace2-"))
        .collect();
    assert_eq!(member(profiles, "scheduled"), &texts(&scheduled));
    let mut pr: Vec<&str> = array(member(profiles, "pr")).iter().map(string).collect();
    pr.sort_unstable();
    let scheduled: BTreeSet<&str> = array(member(profiles, "scheduled"))
        .iter()
        .map(string)
        .collect();
    let unscheduled: Vec<&str> = members(cases)
        .into_iter()
        .map(|(name, _)| name)
        .collect::<BTreeSet<_>>()
        .difference(&scheduled)
        .copied()
        .collect();
    assert_eq!(pr, unscheduled);
    let violation = text("violation");
    for (name, case) in members(cases) {
        if name.starts_with("credit-") && member(case, "expect") == &violation {
            assert_eq!(
                member(case, "checks"),
                &texts(&["a record holding credits is flagged"]),
                "{name}"
            );
        }
        if name.starts_with("grace") && member(case, "expect") == &violation {
            assert_eq!(
                member(case, "checks"),
                &texts(&[
                    "protection violated: anchor released under a pinned reader",
                    "protection violated: a pinned reader's retain refused",
                ]),
                "{name}"
            );
        }
    }
    let mut intrinsics: Vec<String> = ["uadd.sat", "usub.sat", "umin", "umax", "smin", "smax"]
        .iter()
        .map(|op| format!("llvm.{op}.i64"))
        .collect();
    intrinsics.sort_unstable();
    let intrinsics: Vec<&str> = intrinsics.iter().map(String::as_str).collect();
    assert_eq!(
        member(member(cases, "intrinsic_boundaries"), "intrinsics"),
        &texts(&intrinsics)
    );
    let patches = fs::read_dir(ROOT.join("verification/genmc/patches"))
        .expect("the patches list")
        .map(|entry| entry.expect("the patches list").file_name())
        .filter(|name| name.as_encoded_bytes().ends_with(b".patch"))
        .count();
    assert_eq!(patches, 3);
}

#[test]
fn the_kernel_stand_in_keeps_the_production_terminal_era() {
    let config = read_repo("crates/kestrike/src/storage/config.rs");
    let stand_in = read_repo(&format!("{}/src/storage.rs", package()));
    let line = "pub(crate) const ERA_TERMINAL: u64 = 1 << 63;";
    assert!(config.contains(line));
    assert!(stand_in.contains(line));
    for module in ["credit", "grace", "word"] {
        let target = format!("../../../../../crates/kestrike/src/storage/{module}.rs");
        assert!(
            stand_in.contains(&format!("#[path = \"{target}\"]")),
            "{module}"
        );
        let path = ROOT.join(package()).join("src").join(&target);
        assert!(
            fs::metadata(&path).is_ok_and(|found| found.is_file()),
            "{module}"
        );
    }
}

#[test]
fn the_bindings_name_the_return_mask_claim_era_and_sequence_operations_production_performs() {
    assert_eq!(
        member(entry("reserve-return-clear"), "operands"),
        &texts(&["!(FLAGS | VISITED | STATE | POLICY | MARKER)"])
    );
    assert!(!has(
        member(entry("reserve-return-clear"), "kernel"),
        "operands"
    ));
    assert_eq!(
        (
            member(entry("reserve-next-claim"), "orderings"),
            has(member(entry("reserve-next-claim"), "kernel"), "operands")
        ),
        (&texts(&["Release", "Relaxed"]), false)
    );
    assert_eq!(
        (
            member(entry("retire-stamp"), "kind"),
            member(entry("retire-stamp"), "orderings")
        ),
        (&text("store"), &texts(&["Release"]))
    );
    assert_eq!(
        member(member(entry("retire-era-read"), "kernel"), "after"),
        &texts(&["anchored-sighting"])
    );
    assert_eq!(
        member(member(entry("claim-before-pin"), "kernel"), "before"),
        &texts(&["pin::<_, S>(&SLOT.era, &SLOT.records[record])"])
    );
    let records = parsed("verification/obligations.json");
    let catalog: BTreeMap<&str, &Value> = array(member(&records, "records"))
        .iter()
        .map(|record| (string(member(record, "id")), record))
        .collect();
    for (id, entry) in entries() {
        let obligation = string(member(entry, "obligation"));
        let record = catalog
            .get(obligation)
            .unwrap_or_else(|| panic!("{id}: no catalog record {obligation}"));
        assert_eq!(member(record, "job"), &text("genmc"), "{id}");
        assert!(
            string(member(record, "reference")).contains(&format!("`{id}`")),
            "{id}"
        );
    }
    assert!(catalog.contains_key("mc-correspondence-contract"));
}
