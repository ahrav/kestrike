//! The tests check each resume case's argv and the SHA-256 digest of its `case.qnt`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::*;
use crate::measure::sha256::hex;
use crate::quint_check::names_tests::ADDED;
use crate::quint_check::{Case, DISPATCH};

/// Each row gives a case, the action its command steps under, and the SHA-256 of its `case.qnt`.
#[rustfmt::skip]
const CASES: [(&str, &str, &str); 18] = [
    ("tenure-reach-witnessResumeFb", "restartStep",
     "2cc2677ef3211cf94b22495d941521d06cbf6418a82e2da9ad1513bf063cbf5a"),
    ("tenure-reach-witnessResumeWrite", "restartStep",
     "b3f027dd2f6e2ba3e7144a579193b71aeab10055b0c991a3f2f55b691b639af6"),
    ("tenure-reach-witnessResumeRefusedFenced", "restartStep",
     "38ef7544d0da30dbe2bdad726eeadc3a1bda2881d024e5c5100e659f99c0f41f"),
    ("tenure-mutant-resume-ignores-page-fence", "restartStep",
     "94f27cbaba7227e18c7028e61117bd4feac81ad43a6be8a8f38e2e06dc535263"),
    ("tenure-run-resumeReachesFb", "recipe",
     "6c611efb681da8bf8bc5bd139333e10a6fd32493e620fa2bf74e2ba50df44212"),
    ("tenure-run-resumeRerunIssuesNoRegister", "recipe",
     "bf38fcfd9e1b97b9a08387ba9bb092423709d168ac363b87f5464817388054bb"),
    ("tenure-run-resumeRerunRegisterIssuesNothing", "recipe",
     "2736f3332402c83b608baeaf56f4d56ba11b3cad0c0097a00ad03eea5b1207d6"),
    ("tenure-run-resumeRereadRefusesBehindFence", "recipe",
     "c505c63b01fc3169cd0a47bef4880f8e0f79c72ddf95c8737bcd748963ae9fed"),
    ("tenure-run-resumeRefusesBehindSecondAttach", "recipe",
     "433f892f3fac9b0f3653ac80eb9c55e11479c9deb5cc7a091b5bc3479811db09"),
    ("tenure-run-resumeRefusesBehindUnrecordedAttach", "recipe",
     "7cf9f17e9de637c9221afb344cf052e1fb756de1ee20d4a09714580d27f5f970"),
    ("tenure-run-resumeAdmitsBehindEarlierGeneration", "recipe",
     "7e72ca496e91a3f8faa6fa44b2d1495f0f68b684b05b625a8544e0280820ed45"),
    ("tenure-run-resumeAcquireRefusesBehindHolder", "recipe",
     "2c50326ea5d9679a926079ee3747915685a84e4964ba26123edbc23c2fbded64"),
    ("tenure-run-resumeRereadRefusesBehindFence-skips-reread", "recipe",
     "189114686bcbf41aa30895059cbcfc6df656e128a3075aa10a88961db3bd6f49"),
    ("tenure-run-resumeRefusesBehindSecondAttach-ignores-attachments", "recipe",
     "d23b22043cc9c86c043613c2fae4c9b0a65ca4b59441e1b57ed2a15ce529f1e1"),
    ("tenure-run-resumeRefusesBehindUnrecordedAttach-ignores-listing", "recipe",
     "776ca3034645e23c649fc0afda15012ebbadb6c613964eff5425c3678999d1a7"),
    ("tenure-run-resumeAdmitsBehindEarlierGeneration-ignores-generation", "recipe",
     "b038dfcda4ac67fcfd73592392c7f0cb2b23f48a3bdafb964407b5a1c7ecf079"),
    ("tenure-run-resumeRerunRegisterIssuesNothing-registers", "recipe",
     "3d5a381aafd8e8ec043bcb49035703a79b68394fd89cc0352c63f87c73932bc6"),
    ("tenure-run-resumeAcquireRefusesBehindHolder-acquires", "recipe",
     "9ff75d2c788232115e2dc79fd46ce6c66f2f31a0eda52147a86e6b44d354dd6a"),
];

fn built() -> Vec<Case> {
    resume_cases(&*RESUME_RUNS, &RESUME_CONTROLS).unwrap()
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn model_of(case: &Case) -> String {
    let inputs = DISPATCH.inputs(case, &source()).unwrap();
    assert_eq!(inputs[0].0, "tenure.qnt");
    inputs[0].1.clone()
}

#[test]
fn the_added_rows_place_the_resume_s_cases_in_their_built_order_behind_the_replay() {
    let built = built();
    let names: Vec<&str> = built.iter().map(|c| c.fields().name.as_str()).collect();
    assert_eq!(names, CASES.map(|row| row.0));
    let family = super::cases::family_cases().unwrap();
    let behind = mark_cases().unwrap().len()
        + settle_cases().unwrap().len()
        + again_cases().unwrap().len()
        + pause_cases().unwrap().len()
        + doubt_cases().unwrap().len()
        + held_cases().unwrap().len()
        + asked_cases().unwrap().len()
        + 1;
    let own = family.len() - behind;
    assert_eq!(family[own - built.len()..own], built);
    let rows: Vec<_> = ADDED.iter().filter(|row| row.family == "tenure").collect();
    let own = rows.len() - behind;
    let rows = &rows[own - names.len()..own];
    let added: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, added);
    let after: Vec<&str> = rows.iter().map(|row| row.after.as_str()).collect();
    assert_eq!(after, [&["tenure-replay"][..], &names[..17]].concat());
}

#[test]
fn each_case_of_the_resume_gives_its_argv_and_its_recorded_case_text() {
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for (case, (name, step, digest)) in built().iter().zip(CASES) {
        let invariant = case.fields().invariant.as_deref().unwrap();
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
fn each_edit_of_the_resume_replaces_one_val_of_the_model_its_case_reads() {
    let built = built();
    let named = |name: &str| built.iter().find(|c| c.fields().name == name).unwrap();
    let pairs = [
        (
            "tenure-reach-witnessResumeFb",
            "tenure-mutant-resume-ignores-page-fence",
            RESUME_IGNORES_PAGE_FENCE,
        ),
        (
            "tenure-run-resumeRereadRefusesBehindFence",
            "tenure-run-resumeRereadRefusesBehindFence-skips-reread",
            RESUME_SKIPS_REREAD,
        ),
        (
            "tenure-run-resumeRefusesBehindSecondAttach",
            "tenure-run-resumeRefusesBehindSecondAttach-ignores-attachments",
            RESUME_IGNORES_ATTACHMENTS,
        ),
        (
            "tenure-run-resumeRefusesBehindUnrecordedAttach",
            "tenure-run-resumeRefusesBehindUnrecordedAttach-ignores-listing",
            RESUME_IGNORES_LISTING,
        ),
        (
            "tenure-run-resumeAdmitsBehindEarlierGeneration",
            "tenure-run-resumeAdmitsBehindEarlierGeneration-ignores-generation",
            RESUME_IGNORES_GENERATION,
        ),
        (
            "tenure-run-resumeRerunRegisterIssuesNothing",
            "tenure-run-resumeRerunRegisterIssuesNothing-registers",
            REGISTERS_ALWAYS,
        ),
        (
            "tenure-run-resumeAcquireRefusesBehindHolder",
            "tenure-run-resumeAcquireRefusesBehindHolder-acquires",
            RESUME_ACQUIRES,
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
fn a_control_whose_run_the_table_lacks_is_refused_by_the_control_s_name() {
    let refusal = resume_cases(&RESUME_RUNS[..1], &RESUME_CONTROLS).unwrap_err();
    assert_eq!(
        refusal.to_string(),
        "tenure-run-resumeRereadRefusesBehindFence-skips-reread: the resume runs hold no row \
         resumeRereadRefusesBehindFence"
    );
}
