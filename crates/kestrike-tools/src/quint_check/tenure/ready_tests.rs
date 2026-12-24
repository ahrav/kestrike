//! The tests hold each tenure case of `added_cases.json` to its row of `ADDED` and to the argv form of
//! `tenure_recorded.json`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::cases::family_cases;
use crate::json::Integer;
use crate::python::hexdigest;
use crate::quint_check::case_tests::{array, text};
use crate::quint_check::recorded_tests;
use crate::quint_check::{DISPATCH, Expected, names_tests};

const RECORDED: &str = include_str!("tenure_recorded.json");
const MODEL_BLOB: &str = "7d0abc2fa82eebe8a542f4e3f9db25da1c4414f1";
const ADDED: [[&str; 6]; 15] = [
    [
        "tenure-run-readyWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "10f7ba00914a2cd87e9523618260bf783a919d08b83dd2ce6b6aad51b2f544d0",
        "1186bc9c2164296c4ba60eccfd95368b6aa86f43546f3f504a9f5c1d4350a300",
        "e0e6fb25cdf18ac9012eb7de13a297f7d8d5db54f307a2b35f6a9f4fceb6151e",
    ],
    [
        "tenure-run-readyWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "2af8880f76352b7287022273e4d73a1897edc698eb517bd62116c6a51fac0e78",
        "e4a8d15b7dcf9194fcc66651b02482fb9e0eaf270794237ada1ff8596747a99d",
        "e0e6fb25cdf18ac9012eb7de13a297f7d8d5db54f307a2b35f6a9f4fceb6151e",
    ],
    [
        "tenure-run-readyWaitsOutDecidedPreempt-ignores-preempt",
        "waitEnd",
        "recipe",
        "6f676166c6d67e69f4261629322a540fc5bda1880d86cd88e694edc8964d05da",
        "31e78aa5f4681c7c018986430d1ac583895f3c5f2587745382de5c5c5c407a8b",
        "de04f11b527b43a91f5c7e28dff10d1a44e2eb17a356dd9eb76171e57fd58cb4",
    ],
    [
        "tenure-run-restartBehindLandedPreemptReachesFb",
        "runSafety",
        "recipe",
        "d474721cfacc18d4673c7aa5902e6b8fc28c91cadfb8f313159757ded15e4436",
        "940a03082ea02ad42d000e2eb9f7dce228ea0149726766cafe148ce4cd4f2b1c",
        "e0e6fb25cdf18ac9012eb7de13a297f7d8d5db54f307a2b35f6a9f4fceb6151e",
    ],
    [
        "tenure-run-restartBehindLandedPreemptReachesFb-reached",
        "runWitness",
        "recipe",
        "345b090c1ccb2d70fbeba0e1b8c3af41c5c601141db78355f030a05c5ed36cb7",
        "a6794f12d763034026aa20ade58ca1aa4b5685c9522881be4558703117ad23e8",
        "e0e6fb25cdf18ac9012eb7de13a297f7d8d5db54f307a2b35f6a9f4fceb6151e",
    ],
    [
        "tenure-mutant-reclaim-no-wait-on-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "9f6f19463a601b7255114e05dadb597544dd085f2734436903ae59ff19a056e8",
        "1420149a652bf61ed8c1315ab474731ab255a8313b43f31e91896b65ec8a7302",
        "8deed0aec90ab1215a0c9eb923f0b87c33c73485ae1f0d37d753b0d75e8ff37a",
    ],
    [
        "tenure-mutant-reclaim-landing-ignores-issuer",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "402cb31e3f70e03db6123664001bee326a542bdd2fa2c58bea4a21fdd60acb70",
        "a798412216ddc12c17c3adb4d544a9523069f6fcfdd18770f98cb3b8caeff716",
        "a02fc14b142ac8eaf7bc7851353019307bd445b5bcf6da3a044b0cac07d0d3b2",
    ],
    [
        "tenure-run-takeoverRegisterWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "62e8010a2777e43440018f63ae1d430ab8caee4b5c5f1e193919857c256f65bf",
        "981a4cf3b827c079b4b26e02d039584768ceff4461df483cbd329fec1d94225b",
        "e0e6fb25cdf18ac9012eb7de13a297f7d8d5db54f307a2b35f6a9f4fceb6151e",
    ],
    [
        "tenure-run-takeoverRegisterWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "abf89a0876be9d5c7baab6644c9356ba80bdebec7d450b1ac8fa070c9e36bfe0",
        "54aef8bf3507f408f3293a0f266a100b5bc2c15ed8b03ce363e9a29be68b2f11",
        "e0e6fb25cdf18ac9012eb7de13a297f7d8d5db54f307a2b35f6a9f4fceb6151e",
    ],
    [
        "tenure-mutant-reclaim-takeover-register-ignores-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "b52165e2ca66894cfe954ddf4c80d7701b6a5579767fc65a6fb5b13222ad1130",
        "c241e7ca14f4c93afccb11f1c3b4fcc04970de82b89d4d7ac2ba5f4c158e9ce6",
        "9dfc1a3fb80a75a389370ed53e7ba077cd7ddc8a6d4d01318739d63f3c257b9d",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "47b096d2ddadba767e164f397246d113d9038bc9e99ab48ca2c67bc3163bea97",
        "635c303b92eed5d7e7c76491e38dfa3e888b809566b88cd2acb4d0e46d81e6c3",
        "b6529438ec0bb9f9c36ea6c9cc34f136096f80fa775bf10b1df6bd1fd39c6111",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "b6a1662e4c322e3d1e5ed96dd1319e26dc1995c40ec779b90675317d5126a8e1",
        "cbe035d409d8cb2db761c01e727d4a3ed9d675570531fef96bd5f4abcf1847fd",
        "b6529438ec0bb9f9c36ea6c9cc34f136096f80fa775bf10b1df6bd1fd39c6111",
    ],
    [
        "tenure-mutant-reclaim-arm-register-ignores-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "9356a14ea7c737218ce07147f43260d8c1d93f4889c42181d941d3a3faf51670",
        "94f884d76ae82d03e0664dd45a93be8a976c1751ea137670c53215cdcf14977f",
        "1100a7a953c6979bde92a0b51843cf10c335c12a4dc9fbd689e3ec8dbdc27409",
    ],
    [
        "tenure-reclaim-afterDecidedPreempt",
        "reclaimSafety",
        "prefixed",
        "5627c6cdffeb221ebcf18b9149fa1f640f16943cff28c5b91cfc237f1b6fbb92",
        "32be3beb8efd855c712fd5a4359618abf852150b559b901cc3cdb6443d5eb9b4",
        "e0e6fb25cdf18ac9012eb7de13a297f7d8d5db54f307a2b35f6a9f4fceb6151e",
    ],
    [
        "tenure-reclaim-afterDecidedPreempt-mutant-no-wait-on-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "prefixed",
        "99d9a1f23ca56dbd4e83e7ed8766e6fc960ffb9fbe8de4f81938082e36e141e7",
        "32be3beb8efd855c712fd5a4359618abf852150b559b901cc3cdb6443d5eb9b4",
        "8deed0aec90ab1215a0c9eb923f0b87c33c73485ae1f0d37d753b0d75e8ff37a",
    ],
];

#[test]
fn each_added_case_takes_the_recorded_argv_form_and_renders_the_input_texts_of_its_row() {
    let listed: Vec<&str> = names_tests::ADDED
        .iter()
        .filter(|case| case.family == "tenure")
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(listed, ADDED.map(|row| row[0]));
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
    let cases = family_cases().unwrap();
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
