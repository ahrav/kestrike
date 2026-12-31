use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::*;
use crate::measure::sha256::hex;
use crate::quint_check::names_tests::ADDED;
use crate::quint_check::{Case, DISPATCH};

/// Each row gives a case, its invariant, the action its command steps under, and the SHA-256 of its `case.qnt`.
#[rustfmt::skip]
const CASES: [(&str, &str, &str, &str); 15] = [
    ("tenure-pause-safety", "pauseSafety", "pauseStep",
     "865a7f903a8db55ffa2f6c085790b9a943e38e69b8ea3208e6119017fe322490"),
    ("tenure-reach-witnessResumeBehindBoundary", "unreached", "pauseStep",
     "8f8ea9711f9bbe016c6a618b5ba53085f009dc9d784517e3a1fcd84632e9852a"),
    ("tenure-reach-witnessCloseGivesTenure", "unreached", "pauseStep",
     "6aeb23ce984ccfb5f356aa48f76fc9fdfe55ecaf52c06f01acf46ba0a4e0cfd3"),
    ("tenure-run-resumeFollowsAStartPausedAtItsBoundary", "runSafety", "recipe",
     "5cbdb7c026f50e12622ede345eb16dfae3e6e720fcd77e1c358fa7ccaecb5da1"),
    ("tenure-run-resumeHoldsBehindAPausedStartsPageFence", "runSafety", "recipe",
     "6df941da6c87cac4b307ae24d73de64c50bb653b44bd93eec9dc00489c2bc31f"),
    ("tenure-run-pausedStartLosesItsCloseToTheResume", "runSafety", "recipe",
     "09046951321f47780993e1bb8278f9cc42d12cb3f4e608e134ae2e3f49ee0d73"),
    ("tenure-run-pausedStartClosesAheadOfTheResumesBump", "runSafety", "recipe",
     "0538da3298dc70fd6cf23701de5721a1424dbf1bed8afa9ed98b024e0ae5a19d"),
    ("tenure-run-unheardCloseEndsTheStartForItsRestart", "runSafety", "recipe",
     "adaf9497d267c6fc7467ce9e05dc59c0a0f16bd30a90e3f779623fb4714aea2d"),
    ("tenure-run-restartClosesOnItsOwnBump", "runSafety", "recipe",
     "48d09465c107db080f649703a2c2696edf6ab316f778b4eee76b033c6f288622"),
    ("tenure-run-pausedRestartLosesItsCloseToTheResume", "runSafety", "recipe",
     "d3eef2a50ce9d18c2427ddbd9489364a2ba5b4164f05eb753edad42538467ac5"),
    ("tenure-run-activationWriteStandsAheadOfTheTenure", "runSafety", "recipe",
     "0ac309c4ac0f0d2a9122f449ac5d2e6d0a238a34ddce125ea31d8e476a62be84"),
    ("tenure-run-pausedStartLosesItsCloseToTheResume-close-commits-at-any-version", "PausedStartYieldsToSuccessor", "recipe",
     "8913d46e2572982132b5e88f00b764ecc89076f749a4b68d537bf72a685d012a"),
    ("tenure-run-pausedRestartLosesItsCloseToTheResume-close-commits-at-any-version", "PausedStartYieldsToSuccessor", "recipe",
     "ebb8317e211228a088b0a9d57408551b9ae10aa9ab658f189d36c7da7dac5e28"),
    ("tenure-run-pausedStartClosesAheadOfTheResumesBump-bump-asks-no-version", "PausedStartYieldsToSuccessor", "recipe",
     "c19de4723b42a63fe434c53eac070313c90578426aae0026263f9c26406c34dd"),
    ("tenure-run-activationWriteStandsAheadOfTheTenure-commands-at-the-boundary", "UntenuredWritesActivationOnly", "recipe",
     "e38c68dbd04d4ec7394544d1e4022d5a691f003f21256b827421a077e6b9aef9"),
];

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn model_of(case: &Case) -> String {
    let inputs = DISPATCH.inputs(case, &source()).unwrap();
    assert_eq!(inputs[0].0, "tenure.qnt");
    inputs[0].1.clone()
}

#[test]
fn the_added_rows_place_the_cases_of_a_pause_directly_ahead_of_the_cases_of_a_mark_in_doubt() {
    let built = pause_cases().unwrap();
    let names: Vec<&str> = built.iter().map(|c| c.fields().name.as_str()).collect();
    assert_eq!(names, CASES.map(|row| row.0));
    let family = super::cases::family_cases().unwrap();
    let behind = doubt_cases().unwrap().len()
        + held_cases().unwrap().len()
        + asked_cases().unwrap().len()
        + 1;
    let ahead = &family[..family.len() - behind];
    assert_eq!(ahead[ahead.len() - built.len()..], built);
    let rows: Vec<_> = ADDED.iter().filter(|row| row.family == "tenure").collect();
    let (next, rows) = (rows[rows.len() - behind], &rows[..rows.len() - behind]);
    assert_eq!(
        (next.name.as_str(), next.after.as_str()),
        ("tenure-mark-safety", names[14])
    );
    let rows = &rows[rows.len() - names.len()..];
    let added: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(added, names);
    let after: Vec<&str> = rows.iter().map(|row| row.after.as_str()).collect();
    let ahead = "tenure-run-againRefusesBesideAPausedTwin-goes-on-by-a-read";
    assert_eq!(after, [&[ahead][..], &names[..14]].concat());
}

#[test]
fn each_case_of_a_pause_gives_its_argv_and_its_recorded_case_text() {
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for (case, (name, invariant, step, digest)) in pause_cases().unwrap().iter().zip(CASES) {
        let argv = DISPATCH.command(case, quint, evidence, Some(1), None);
        let argv: Vec<String> = argv
            .unwrap()
            .iter()
            .map(|arg| arg.to_str().unwrap().into())
            .collect();
        #[rustfmt::skip]
        let expected = [
            "quint", "verify", "case.qnt", "--main", "coreCase", "--server-endpoint", "127.0.0.1:1", "--backend",
            "tlc", "--tlc-config", "evidence/tlc.json", "--invariant", invariant, "--step", step,
        ];
        assert_eq!(argv, expected, "{name}");
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        assert_eq!(inputs[1].0, "case.qnt", "{name}");
        assert_eq!(hex(inputs[1].1.as_bytes()), digest, "{name}");
    }
}

#[test]
fn each_edit_of_a_pause_replaces_one_text_of_the_model_its_case_reads() {
    let built = pause_cases().unwrap();
    let named = |name: &str| built.iter().find(|c| c.fields().name == name).unwrap();
    let pairs = [
        (
            "tenure-run-pausedStartLosesItsCloseToTheResume",
            "tenure-run-pausedStartLosesItsCloseToTheResume-close-commits-at-any-version",
            CLOSE_COMMITS_AT_ANY_VERSION,
        ),
        (
            "tenure-run-pausedRestartLosesItsCloseToTheResume",
            "tenure-run-pausedRestartLosesItsCloseToTheResume-close-commits-at-any-version",
            CLOSE_COMMITS_AT_ANY_VERSION,
        ),
        (
            "tenure-run-pausedStartClosesAheadOfTheResumesBump",
            "tenure-run-pausedStartClosesAheadOfTheResumesBump-bump-asks-no-version",
            BUMP_ASKS_NO_VERSION,
        ),
        (
            "tenure-run-activationWriteStandsAheadOfTheTenure",
            "tenure-run-activationWriteStandsAheadOfTheTenure-commands-at-the-boundary",
            COMMAND_AT_THE_BOUNDARY,
        ),
    ];
    for (plain, edited, (old, new)) in pairs {
        let (plain, edited) = (model_of(named(plain)), model_of(named(edited)));
        assert_eq!(plain.matches(old).count(), 1, "{old}");
        assert_eq!(plain.matches(new).count(), 0, "{new}");
        assert_eq!(edited.matches(old).count(), 0, "{old}");
        assert_eq!(edited.matches(new).count(), 1, "{new}");
    }
}

#[test]
fn the_control_of_a_bump_runs_the_recipe_of_its_run_and_the_resume_s_three_steps_behind_it() {
    let built = pause_cases().unwrap();
    let recipe = |name: &str| {
        let case = built.iter().find(|c| c.fields().name == name).unwrap();
        case.fields().recipe.clone()
    };
    let run = recipe("tenure-run-pausedStartClosesAheadOfTheResumesBump");
    let control = recipe("tenure-run-pausedStartClosesAheadOfTheResumesBump-bump-asks-no-version");
    assert_eq!(control[..run.len()], run);
    assert_eq!(
        control[run.len()..],
        ["reply(2)", "restartRegister(2)", "resumeReport(2)"]
    );
}
