//! The tests hold each tenure case of `added_cases.json` to its row of `ADDED` and to the argv form of
//! `tenure_recorded.json`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::cases::family_cases;
use super::family::undocumented;
use super::ready::UNDOCUMENTED;
use crate::json::Integer;
use crate::python::hexdigest;
use crate::quint_check::case_tests::{array, text};
use crate::quint_check::recorded_tests;
use crate::quint_check::{Case, DISPATCH, Expected, names_tests};

const RECORDED: &str = include_str!("tenure_recorded.json");
const MODEL_BLOB: &str = "156bbca6eff8d7cedf521074eda7944e7e3c55e9";
const ADDED: [[&str; 6]; 16] = [
    [
        "tenure-run-readyWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "68543f8433d5ae1b4961411d4bec8020da1e4e7ebfefbb1d259177716c944289",
        "998a4eab52a39807f3083307057fa08631ca2e92e832a40668d208258313ddab",
        "22a20145cb7d0da8206664a12d38558aa37f2a908e4db8b175500f12ff6b141d",
    ],
    [
        "tenure-run-readyWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "2126a8123d0739dee419b7ff80a3e9fa453b6b46fc91b8b46de1842e0574799e",
        "dab0ae3d5a3e0cdb9b408a2ed882bd322f7b090c439f380bb32a5e7842b7875c",
        "22a20145cb7d0da8206664a12d38558aa37f2a908e4db8b175500f12ff6b141d",
    ],
    [
        "tenure-run-readyWaitsOutDecidedPreempt-ignores-preempt",
        "waitEnd",
        "recipe",
        "1657b08908360af21151841e8d630e60f431b784a219b8f985bfd19929626568",
        "5b74ff98a7434041c0b65ee77f56761016bbda52ccfb18ac6827238239dbac3a",
        "4d8b17bdace13806c9aa289364fef81fc341ec6b60a24955763b7a3a7c867880",
    ],
    [
        "tenure-run-restartBehindLandedPreemptReachesFb",
        "runSafety",
        "recipe",
        "68543f8433d5ae1b4961411d4bec8020da1e4e7ebfefbb1d259177716c944289",
        "f692d7ae5740e21b45e5930189a3689b317db2294ceaab95b41b5936f9cca64c",
        "22a20145cb7d0da8206664a12d38558aa37f2a908e4db8b175500f12ff6b141d",
    ],
    [
        "tenure-run-restartBehindLandedPreemptReachesFb-reached",
        "runWitness",
        "recipe",
        "2126a8123d0739dee419b7ff80a3e9fa453b6b46fc91b8b46de1842e0574799e",
        "ed97260d35d14c3e0711eb3c92514b3b9e933a11f88794deae0ee08a6bb15499",
        "22a20145cb7d0da8206664a12d38558aa37f2a908e4db8b175500f12ff6b141d",
    ],
    [
        "tenure-mutant-reclaim-no-wait-on-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "30a7a023a35cfa9d27213d1e2809ab580ea1d5be42a325815d4a8b286cd1805d",
        "a3b6f9c9ddd5f0da5a350c54249e9a7fb7b2bd8f5596f614fbbb744954d73bb1",
        "95a7eba27512b55930b31248a45437fbf84d4e13caa152c185a26855bacfd753",
    ],
    [
        "tenure-mutant-reclaim-landing-ignores-issuer",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "a9711ea48428b66407aaafb17c2b120824adab07db571bbea6b685af4ac63931",
        "bccff8ed01adc11d1ec2468bba799864155048e6ef3ccee19e9cc92096e18e82",
        "be072d6a242fb1b9fb58561fe95b7226e274df696a0d1ca8882935cd21980073",
    ],
    [
        "tenure-run-takeoverRegisterWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "64059ddb73556ce741062ba7c83ea19c20239cfe1758ca4e150bf3b280e44d8a",
        "981a4cf3b827c079b4b26e02d039584768ceff4461df483cbd329fec1d94225b",
        "a57dd882079a23eac16bec71c64b2a3d945d978ecb2ed1cac417a06f3beba8d1",
    ],
    [
        "tenure-run-takeoverRegisterWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "edec5d2e5ba02fa59ca041cbe99992e2f658e4a3f8c206c9db07bddb529389fd",
        "54aef8bf3507f408f3293a0f266a100b5bc2c15ed8b03ce363e9a29be68b2f11",
        "a57dd882079a23eac16bec71c64b2a3d945d978ecb2ed1cac417a06f3beba8d1",
    ],
    [
        "tenure-mutant-reclaim-takeover-register-ignores-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "364f31e6c6c4d77cfcc9a3871c766a3d4b38442f1f2226687a78280312792e81",
        "c241e7ca14f4c93afccb11f1c3b4fcc04970de82b89d4d7ac2ba5f4c158e9ce6",
        "1ccc2668ac542d4c1ae75675514cc73d9aaa53434dde70e9ceb89803b36b8f52",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "700f093b1ee2995159bc3c1a1855259ae5e6075b909a33927a510e0e42483cd6",
        "635c303b92eed5d7e7c76491e38dfa3e888b809566b88cd2acb4d0e46d81e6c3",
        "351df4de1cc26196b8b6abc52fec5ac64040caa0828538b8b14cebb1b4861177",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "fc86baad8be9204d69a8b4fd5ff5bdeb61dfd40f7bc96d030dc7aafae7051e20",
        "cbe035d409d8cb2db761c01e727d4a3ed9d675570531fef96bd5f4abcf1847fd",
        "351df4de1cc26196b8b6abc52fec5ac64040caa0828538b8b14cebb1b4861177",
    ],
    [
        "tenure-mutant-reclaim-arm-register-ignores-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "4eeab867130cec38799a07f3b54a82edfae7ea8d30647565bcb3b530c3c5e56f",
        "94f884d76ae82d03e0664dd45a93be8a976c1751ea137670c53215cdcf14977f",
        "019243f1fe6c24007d49c44ea11f6bb36c649b53ce3236cf0e913b939449e0eb",
    ],
    [
        "tenure-reclaim-afterDecidedPreempt",
        "reclaimSafety",
        "prefixed",
        "512240b6dda2d7be1703a639a11470802ff4669ab67bac41d82379a942ea8a48",
        "7faade65fb2c82ef3acf0f5d710b51692615001c219c89127ba2133a5699afdc",
        "a57dd882079a23eac16bec71c64b2a3d945d978ecb2ed1cac417a06f3beba8d1",
    ],
    [
        "tenure-reclaim-afterDecidedPreempt-mutant-no-wait-on-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "prefixed",
        "db75de13e4a623237be457c67e18dc6181031d3cb2d3c6c9180d6a7cf0deeb1d",
        "7faade65fb2c82ef3acf0f5d710b51692615001c219c89127ba2133a5699afdc",
        "22cce9716df35666d2f82bce7d2c7f6945a9e8a52bab55c29323293bf5c81741",
    ],
    [
        "tenure-reach-witnessEndedPreemptMovesHolder-registerAheadOfDecision",
        "unreached",
        "recipe",
        "6815ade46951d0e94db626bca15c309615146d39cd01deca34bff48fb4da9d1d",
        "c029b3df925dddb495adb54894c7b152267a36113674fc9e10c1747b99d19cce",
        "351df4de1cc26196b8b6abc52fec5ac64040caa0828538b8b14cebb1b4861177",
    ],
];

#[test]
fn each_added_case_takes_the_recorded_argv_form_and_renders_the_input_texts_of_its_row() {
    let listed: Vec<&str> = names_tests::ADDED
        .iter()
        .filter(|case| case.family == "tenure")
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(listed[..ADDED.len()], ADDED.map(|row| row[0]));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let same = recorded_tests::other_blob(&source.join("tenure.qnt"), MODEL_BLOB).is_none();
    let rows = recorded_tests::rows(RECORDED, "argv").unwrap();
    let form = rows
        .iter()
        .find(|row| text(&array(row)[0]) == "tenure-run-fourthAttachTakesOver")
        .map(|row| array(&array(row)[1]).iter().map(text).collect::<Vec<_>>())
        .unwrap();
    assert_eq!(
        form[form.len() - 5..],
        ["runSafety", "--init", "caseInit", "--step", "recipe"]
    );
    let recorded: Vec<&str> = rows.iter().map(|row| text(&array(row)[0])).collect();
    let cases = family_cases().unwrap();
    let names = cases.iter().map(|case| case.fields().name.as_str());
    let unrecorded: Vec<&str> = names.filter(|name| !recorded.contains(name)).collect();
    assert_eq!(unrecorded, listed);
    let at = |name: &str| cases.iter().position(|case| case.fields().name == name);
    let last = at("tenure-reach-witnessEndedPreemptMovesHolder").unwrap();
    assert_eq!(at(ADDED[0][0]), Some(last + 1));
    for (index, [name, invariant, step, model, instance, mutations]) in
        ADDED.into_iter().enumerate()
    {
        let case = &cases[last + 1 + index];
        let f = case.fields();
        assert_eq!(f.name, name);
        let mut argv: Vec<OsString> = form.iter().map(|word| (*word).into()).collect();
        let words = argv.len();
        argv[words - 5] = invariant.into();
        argv[words - 1] = step.into();
        let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
        assert_eq!(
            DISPATCH.command(case, quint, evidence, Some(1), None),
            Ok(argv),
            "{name}"
        );
        let pairs: String = f
            .mutations
            .iter()
            .map(|(old, new)| format!("{old}\0{new}\0"))
            .collect();
        assert_eq!(hexdigest(pairs.as_bytes()), mutations, "{name}");
        let whole = Integer::from(f.recipe.len() + 1);
        let directed = f.expected == Expected::Violation && !f.recipe.is_empty();
        assert_eq!(f.trace, directed.then_some(whole), "{name}");
        let texts = [("tenure.qnt", model), ("case.qnt", instance)]
            .map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        let got = DISPATCH.inputs(case, &source).expect(name);
        let held = recorded_tests::texts_hold(name, &got, &texts, "tenure.qnt", same);
        assert_eq!(held, Ok(()), "{name}");
    }
}

fn doc(line: &str) -> bool {
    line.trim_start().starts_with("///")
}

/// `gone` matches each line of `part` to the earliest remaining equal line in `whole`. It returns the skipped
/// and trailing lines on success, or `None` if a match fails.
fn gone<'t>(whole: &'t str, part: &str) -> Option<Vec<&'t str>> {
    let mut kept = part.split('\n').peekable();
    let mut gone = Vec::new();
    for line in whole.split('\n') {
        if kept.peek() == Some(&line) {
            kept.next();
        } else {
            gone.push(line);
        }
    }
    kept.next().is_none().then_some(gone)
}

fn defined(text: &str) -> usize {
    let opens = |line: &&str| {
        let line = line.trim_start();
        let line = line.strip_prefix("pure ").unwrap_or(line);
        let words = ["def ", "val ", "var ", "action ", "temporal "];
        words.iter().any(|word| line.starts_with(word))
    };
    text.split('\n').filter(opens).count()
}

#[test]
fn the_search_past_the_decision_and_its_control_read_the_model_less_its_doc_comment_lines() {
    let text =
        "module m {\n  /// a doc\n  // a note\n  val a = 1\n    /// deeper\n  def b = \"///\"\n}\n";
    let less = "module m {\n  // a note\n  val a = 1\n  def b = \"///\"\n}\n";
    assert_eq!(undocumented(text), less);
    assert_eq!(
        UNDOCUMENTED,
        [
            "tenure-reclaim-afterDecidedPreempt",
            "tenure-reclaim-afterDecidedPreempt-mutant-no-wait-on-decided-preempt",
        ]
    );
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let cases = family_cases().unwrap();
    let named = |name: &str| {
        let found = cases.iter().find(|case| case.fields().name == name);
        found.expect(name)
    };
    let model = |case: &Case| DISPATCH.inputs(case, &source).unwrap().remove(0).1;
    for name in UNDOCUMENTED {
        let mut twin = named(name).fields().clone();
        twin.name.push_str("-documented");
        let whole = model(&Case::try_from(twin).unwrap());
        let taken = model(named(name));
        assert!(!taken.split('\n').any(doc), "{name}");
        let gone = gone(&whole, &taken).expect(name);
        assert!(!gone.is_empty(), "{name}");
        assert!(gone.iter().all(|line| doc(line)), "{name}: {gone:?}");
        assert!(defined(&taken) > 0, "{name}");
        assert_eq!(defined(&taken), defined(&whole), "{name}");
    }
    let third = model(named("tenure-reclaim-paused-h4"));
    assert!(third.split('\n').any(doc));
}
