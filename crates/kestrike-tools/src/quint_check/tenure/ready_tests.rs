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
const MODEL_BLOB: &str = "dbc69a9e84d1953a460559e74f567de000b92f2b";
const ADDED: [[&str; 6]; 16] = [
    [
        "tenure-run-readyWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "0d253d364dc12644dac9ba2b08d86d1303bf7e0dffae16511c4c7dd55e7bd954",
        "1186bc9c2164296c4ba60eccfd95368b6aa86f43546f3f504a9f5c1d4350a300",
        "e96b89f84f31399b0be4bb2447c2b658cbe3bdff8ec1a0320b0851b6d302cb5f",
    ],
    [
        "tenure-run-readyWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "4d6314b7410896be7172e4a2fa619aeb7546b7dbccab3202d9451953931ffafd",
        "e4a8d15b7dcf9194fcc66651b02482fb9e0eaf270794237ada1ff8596747a99d",
        "e96b89f84f31399b0be4bb2447c2b658cbe3bdff8ec1a0320b0851b6d302cb5f",
    ],
    [
        "tenure-run-readyWaitsOutDecidedPreempt-ignores-preempt",
        "waitEnd",
        "recipe",
        "6fa1ca9f9f04689219adf4d42d89b10b0962eb0c72f2cb134f6f3bfe2030e2d9",
        "31e78aa5f4681c7c018986430d1ac583895f3c5f2587745382de5c5c5c407a8b",
        "061b00adb4ccb7e96a43f96124abb72c2ee33f709ec68b8d35439594a6d24822",
    ],
    [
        "tenure-run-restartBehindLandedPreemptReachesFb",
        "runSafety",
        "recipe",
        "0f651deec59fae2ca4b8bef75469d1e29f84bb7e7591c0505ba6205b8840b4ef",
        "940a03082ea02ad42d000e2eb9f7dce228ea0149726766cafe148ce4cd4f2b1c",
        "e96b89f84f31399b0be4bb2447c2b658cbe3bdff8ec1a0320b0851b6d302cb5f",
    ],
    [
        "tenure-run-restartBehindLandedPreemptReachesFb-reached",
        "runWitness",
        "recipe",
        "1aba261061b478773915940f8b5e0474d0a7dd7518fd345b5f138d057811e09d",
        "a6794f12d763034026aa20ade58ca1aa4b5685c9522881be4558703117ad23e8",
        "e96b89f84f31399b0be4bb2447c2b658cbe3bdff8ec1a0320b0851b6d302cb5f",
    ],
    [
        "tenure-mutant-reclaim-no-wait-on-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "cd33b75415f8fa78f4eb44540994515a479f0b779c7ca7219cc8e152d21046fd",
        "1420149a652bf61ed8c1315ab474731ab255a8313b43f31e91896b65ec8a7302",
        "1630f8df48d9b1d37e3b9ae4bed6888a759cb220accc547054d5f2233edee576",
    ],
    [
        "tenure-mutant-reclaim-landing-ignores-issuer",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "24a9212eb88701f8385de72e78fc4778a2d8206547c9148f02494c68a3f047e5",
        "a798412216ddc12c17c3adb4d544a9523069f6fcfdd18770f98cb3b8caeff716",
        "046cb277ff1731a4f7f35bebb2d591c643e66448b36ace04d055a23fd70135ed",
    ],
    [
        "tenure-run-takeoverRegisterWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "675c3972362c1e706eedebafe46fba68fc7911f35f8a3bb4d0a2d81a82a07bcb",
        "981a4cf3b827c079b4b26e02d039584768ceff4461df483cbd329fec1d94225b",
        "e96b89f84f31399b0be4bb2447c2b658cbe3bdff8ec1a0320b0851b6d302cb5f",
    ],
    [
        "tenure-run-takeoverRegisterWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "5a555e47898abf3bae76e6aa498d1e9bd9c55359ddc63d97ec9be148a0b68bef",
        "54aef8bf3507f408f3293a0f266a100b5bc2c15ed8b03ce363e9a29be68b2f11",
        "e96b89f84f31399b0be4bb2447c2b658cbe3bdff8ec1a0320b0851b6d302cb5f",
    ],
    [
        "tenure-mutant-reclaim-takeover-register-ignores-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "0f92acecfc6e6a4ac8c66934f460ec3c69174d33d885a47a8ab7ea6e29de2fa5",
        "c241e7ca14f4c93afccb11f1c3b4fcc04970de82b89d4d7ac2ba5f4c158e9ce6",
        "94902f84e003ab3e3ca01640e3216cec3c77b2f2f8ecded11bfd45e6ff9c295d",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "99c542117c187d3aa32ac72678127dc1fade054588e8ee0fafeb9a64d0f746f9",
        "635c303b92eed5d7e7c76491e38dfa3e888b809566b88cd2acb4d0e46d81e6c3",
        "2521206bd3845a7054f1b27ff5973ea0f60ec51854e6c455c1fa3cb13bb4152f",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "eca83b7b098d379825bfe4e5ca0e60d1c817371fc5b03e4eea39b0135351aa1b",
        "cbe035d409d8cb2db761c01e727d4a3ed9d675570531fef96bd5f4abcf1847fd",
        "2521206bd3845a7054f1b27ff5973ea0f60ec51854e6c455c1fa3cb13bb4152f",
    ],
    [
        "tenure-mutant-reclaim-arm-register-ignores-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "498a7cb21c7d411d1903ebb7982a9f6d7c1fd498d80d185cc106e07fd5055909",
        "94f884d76ae82d03e0664dd45a93be8a976c1751ea137670c53215cdcf14977f",
        "18ce2b81bfc754894277196ca49813fa17400662423d1a0c7b79b0ab7ea7c2db",
    ],
    [
        "tenure-reclaim-afterDecidedPreempt",
        "reclaimSafety",
        "prefixed",
        "32a6f878ca162f4dd24a23f9555d67262e3fe45a67f8516915c7e3cb42ba2526",
        "32be3beb8efd855c712fd5a4359618abf852150b559b901cc3cdb6443d5eb9b4",
        "e96b89f84f31399b0be4bb2447c2b658cbe3bdff8ec1a0320b0851b6d302cb5f",
    ],
    [
        "tenure-reclaim-afterDecidedPreempt-mutant-no-wait-on-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "prefixed",
        "2baa9b81e010a77afbd6fa8db5063e464a247249a0f323f15d6784aef3b7a0ff",
        "32be3beb8efd855c712fd5a4359618abf852150b559b901cc3cdb6443d5eb9b4",
        "1630f8df48d9b1d37e3b9ae4bed6888a759cb220accc547054d5f2233edee576",
    ],
    [
        "tenure-reach-witnessEndedPreemptMovesHolder-registerAheadOfDecision",
        "unreached",
        "recipe",
        "b48d9959fc8b59485706b566f9bba7b2ed579da242dab2364f8ffa0d542e78eb",
        "c029b3df925dddb495adb54894c7b152267a36113674fc9e10c1747b99d19cce",
        "2521206bd3845a7054f1b27ff5973ea0f60ec51854e6c455c1fa3cb13bb4152f",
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
