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
const MODEL_BLOB: &str = "5f739651618251e8ef95ad18ad77a9d2ffaef95f";
const ADDED: [[&str; 6]; 29] = [
    [
        "tenure-run-readyWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "6d95d63bca60569067f1a25844808bd10a51a6d177ca6c1fcf856c4a5f58174f",
        "998a4eab52a39807f3083307057fa08631ca2e92e832a40668d208258313ddab",
        "22a20145cb7d0da8206664a12d38558aa37f2a908e4db8b175500f12ff6b141d",
    ],
    [
        "tenure-run-readyWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "4cd58ca32e9f9f68d65e589b54022b171407f1543966b19140a33b2d194aec0d",
        "dab0ae3d5a3e0cdb9b408a2ed882bd322f7b090c439f380bb32a5e7842b7875c",
        "22a20145cb7d0da8206664a12d38558aa37f2a908e4db8b175500f12ff6b141d",
    ],
    [
        "tenure-run-readyWaitsOutDecidedPreempt-ignores-preempt",
        "waitEnd",
        "recipe",
        "02aa9d455590adf721ee55662ce85ac24049732debe2a1e7e1e94a99818fa38f",
        "5b74ff98a7434041c0b65ee77f56761016bbda52ccfb18ac6827238239dbac3a",
        "4d8b17bdace13806c9aa289364fef81fc341ec6b60a24955763b7a3a7c867880",
    ],
    [
        "tenure-run-restartBehindLandedPreemptReachesFb",
        "runSafety",
        "recipe",
        "6d95d63bca60569067f1a25844808bd10a51a6d177ca6c1fcf856c4a5f58174f",
        "f692d7ae5740e21b45e5930189a3689b317db2294ceaab95b41b5936f9cca64c",
        "22a20145cb7d0da8206664a12d38558aa37f2a908e4db8b175500f12ff6b141d",
    ],
    [
        "tenure-run-restartBehindLandedPreemptReachesFb-reached",
        "runWitness",
        "recipe",
        "4cd58ca32e9f9f68d65e589b54022b171407f1543966b19140a33b2d194aec0d",
        "ed97260d35d14c3e0711eb3c92514b3b9e933a11f88794deae0ee08a6bb15499",
        "22a20145cb7d0da8206664a12d38558aa37f2a908e4db8b175500f12ff6b141d",
    ],
    [
        "tenure-mutant-reclaim-no-wait-on-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "ce0d21c0e6e4ffbbc3b9d30b06231e16e29516567de2a5fd7ae93ea5cd653ec0",
        "a3b6f9c9ddd5f0da5a350c54249e9a7fb7b2bd8f5596f614fbbb744954d73bb1",
        "fd353fa71d39f441cf4a302e939fc6a1120d6f2631899b170a842868680daa47",
    ],
    [
        "tenure-mutant-reclaim-landing-ignores-issuer",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "b454a0863d97f6d37bdec999301d49e7bc84759d6fc75909a4b6c05bffc439d9",
        "bccff8ed01adc11d1ec2468bba799864155048e6ef3ccee19e9cc92096e18e82",
        "be072d6a242fb1b9fb58561fe95b7226e274df696a0d1ca8882935cd21980073",
    ],
    [
        "tenure-run-takeoverRegisterWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "9d5e83531b47a6a08d8f329cf58c44c9ee9687d597622961144ff2fc7a6eb982",
        "981a4cf3b827c079b4b26e02d039584768ceff4461df483cbd329fec1d94225b",
        "a57dd882079a23eac16bec71c64b2a3d945d978ecb2ed1cac417a06f3beba8d1",
    ],
    [
        "tenure-run-takeoverRegisterWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "8b54c0533988ded823f41b9a8f1215d048799f6cee54d0e70d5285dbcc56efe9",
        "54aef8bf3507f408f3293a0f266a100b5bc2c15ed8b03ce363e9a29be68b2f11",
        "a57dd882079a23eac16bec71c64b2a3d945d978ecb2ed1cac417a06f3beba8d1",
    ],
    [
        "tenure-mutant-reclaim-takeover-register-ignores-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "d438cbb3b67e6d89928f86e1ca14ac12f6b0933da509051667eeb75f8b076f97",
        "c241e7ca14f4c93afccb11f1c3b4fcc04970de82b89d4d7ac2ba5f4c158e9ce6",
        "1ccc2668ac542d4c1ae75675514cc73d9aaa53434dde70e9ceb89803b36b8f52",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt",
        "runSafety",
        "recipe",
        "38e04f48ea55d57a7b628752cb82e735d35b52c9ff89fce154ffddc82cc1491a",
        "10f813f6c9e4267288667099ab77f3fde0f8e6d7f9b134b3c9238c61c6d3e6e1",
        "351df4de1cc26196b8b6abc52fec5ac64040caa0828538b8b14cebb1b4861177",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt-reached",
        "runWitness",
        "recipe",
        "92c7335ecbf32467f4faa074f1573420916dd81657f1ee3765b71c5d860cf5a0",
        "4d9b4aa1e8fb28f5ae72fe91bfd39232a81364bfc5b1d3811c8b42dac7541305",
        "351df4de1cc26196b8b6abc52fec5ac64040caa0828538b8b14cebb1b4861177",
    ],
    [
        "tenure-run-armRegisterWaitsOutDecidedPreempt-fails-ahead-of-landing",
        "waitEnd",
        "recipe",
        "a7449bd6547a01a5054d4427104bdd7d7d56e81ef28592ea6d48a5b59337c5c1",
        "d0b1cc7751dae2660d346c310b0cd43e0cb39420be24126bb1a1b42d23ed803a",
        "f50819a7472bb78e0f50c8771bfa9a065934a58e022d40ca5a94ea8b2e1a2d37",
    ],
    [
        "tenure-mutant-reclaim-arm-register-ignores-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "b6e494e87d4e4bfd6f0e70e5fb43694d52ef15efe91fd4c6093263013a242da3",
        "94f884d76ae82d03e0664dd45a93be8a976c1751ea137670c53215cdcf14977f",
        "019243f1fe6c24007d49c44ea11f6bb36c649b53ce3236cf0e913b939449e0eb",
    ],
    [
        "tenure-reclaim-afterDecidedPreempt",
        "reclaimSafety",
        "prefixed",
        "d8591ccc995075bb052a41ca2c9bf7ad5404e66db9b3cfcd495dd1ab36681efd",
        "7faade65fb2c82ef3acf0f5d710b51692615001c219c89127ba2133a5699afdc",
        "a57dd882079a23eac16bec71c64b2a3d945d978ecb2ed1cac417a06f3beba8d1",
    ],
    [
        "tenure-reclaim-afterDecidedPreempt-mutant-no-wait-on-decided-preempt",
        "EndedPreemptSparesLiveAttach",
        "prefixed",
        "19e8e22eb5235f74cc10eae445f59bd73abe50e10e6bac1a11372a05de3a9e9d",
        "7faade65fb2c82ef3acf0f5d710b51692615001c219c89127ba2133a5699afdc",
        "677063de6160014cb3dc6bb44e757d8da5fde24170084ce8f31f74849aa3acc1",
    ],
    [
        "tenure-reach-witnessEndedPreemptMovesHolder-registerAheadOfDecision",
        "unreached",
        "recipe",
        "4878b4f5e555a51b24dc607d0daebeaf6a05285247fc3528f9ebc50a32ac79a0",
        "c029b3df925dddb495adb54894c7b152267a36113674fc9e10c1747b99d19cce",
        "351df4de1cc26196b8b6abc52fec5ac64040caa0828538b8b14cebb1b4861177",
    ],
    [
        "tenure-mutant-reclaim-landing-leaves-holder",
        "unreached",
        "recipe",
        "0a41a4270ad65f33831cb1f818dfdb7fcbb175deaae259d0b22422dc6fe4522b",
        "ecf5be4debb7098848169cbe7bd157a45ed1e0c78bc0ba2c674c17a8a7681654",
        "0ca1448b13c08da63fda1b4f27ba2bf547fcdf8c9a2f629a57fe62439b349a19",
    ],
    [
        "tenure-mutant-reclaim-landing-moves-holder-unrecorded",
        "EndedPreemptSparesLiveAttach",
        "recipe",
        "0c2df00916521a845141861c60119aabf641f6a72a140cf90382848dcd88bd16",
        "c241e7ca14f4c93afccb11f1c3b4fcc04970de82b89d4d7ac2ba5f4c158e9ce6",
        "754bf249c0114f3142f267b4000cd6f1ab59d040af4e216163149beeb67ed3ab",
    ],
    [
        "tenure-run-readyWaitsOutTheLaterLanding",
        "runSafety",
        "recipe",
        "4b125df28faa8ae5a2b366ee8ff0787ed51c51123b8a93fbc3f32f6506871394",
        "6732d578cb9be9a285b0b263fe5b1dc533c43a994bf9d1d96bce6026f30c1141",
        "bfe25787117a5b77a7249b46e9f4abb76fce397ade8f175b241256bae69b8ea8",
    ],
    [
        "tenure-run-readyWaitsOutTheLaterLanding-reached",
        "runWitness",
        "recipe",
        "842ac3590a050fa505813e93b4ea00bafaff01507fe59b376a1118efc5ae2bee",
        "76a82c34ff42fc9907836b4bd9a9e6e40f0bd28e4c9a81776a1a6ebe6fcd65a3",
        "bfe25787117a5b77a7249b46e9f4abb76fce397ade8f175b241256bae69b8ea8",
    ],
    [
        "tenure-run-readyWaitsOutTheLaterLanding-first-landing-ends-both",
        "waitEnd",
        "recipe",
        "460916a1f27bc08cca2538e98eb96f1cdba21ff710ab1296e730bf654bb57298",
        "8403dfce26b2607ab2fdd3e07bdef69784fd1efee1da2a12ead8efb464381f5b",
        "59f051fb7c279c8d482609d84769e327c1c71b1734ea3dd104f05c74fb4cf4d2",
    ],
    [
        "tenure-run-registerWaitsOutTheLaterLanding",
        "runSafety",
        "recipe",
        "14bf18c84bf57e6b768a0d0a8a9df07f6ced07ec6953550103bec9fd1c032d9f",
        "8da4f5812ee62648b981ac3f7e0b19712b7508e3d1b4ba1a6fb1baf467a57531",
        "bfe25787117a5b77a7249b46e9f4abb76fce397ade8f175b241256bae69b8ea8",
    ],
    [
        "tenure-run-registerWaitsOutTheLaterLanding-reached",
        "runWitness",
        "recipe",
        "514f218c02eb0166c6887e7c67e63eb6353411ae1f542494d0854ea3c1d90b8b",
        "eeda06ada7beaecf5ba1d3ef6357a91d4f7d4078e154fe99ef4795aaabf242aa",
        "bfe25787117a5b77a7249b46e9f4abb76fce397ade8f175b241256bae69b8ea8",
    ],
    [
        "tenure-run-registerWaitsOutTheLaterLanding-first-landing-ends-both",
        "waitEnd",
        "recipe",
        "3266c81669813d84f02cb0d5dbb5d9ec395b0f6d09f9932a46ae0e11b82ac612",
        "833e1815a2db20d0ec607cc0e68a65743659726e953812e1dd48524979804126",
        "07f2e9675312a2a2f59f410de198e3c436c60cd5021bb0de6eef98d34c5b4b50",
    ],
    [
        "tenure-reclaim-afterTwoDecisions",
        "issuerSafety",
        "prefixed",
        "c9f201144d98b66af58fb5e6c7195c42b5c5180b80b49c39f8fc8b146b65a44b",
        "a8f72d64af0f0a19153b0599ea4179f1e411eb2fb0d644bf345c2b15633e4164",
        "e0e6fb25cdf18ac9012eb7de13a297f7d8d5db54f307a2b35f6a9f4fceb6151e",
    ],
    [
        "tenure-reclaim-afterTwoDecisions-mutant-no-wait-on-decided-preempt",
        "IssuersWait",
        "prefixed",
        "75a8d7d67b4122e7ac7c88814e31b8efc4e23213b24a43e94fb8494d8c9d3b30",
        "a8f72d64af0f0a19153b0599ea4179f1e411eb2fb0d644bf345c2b15633e4164",
        "0e9484f85f8ef70fd26a6f8fc986536d89644e447a8eb62b4e93ae0b44a525ba",
    ],
    [
        "tenure-reclaim-afterTwoDecisions-mutant-first-landing-ends-both",
        "IssuersWait",
        "prefixed",
        "4233e3fe0d76138e4152f1a333d8e5d1f1f14733bc138bb907f34c6308a772a0",
        "a8f72d64af0f0a19153b0599ea4179f1e411eb2fb0d644bf345c2b15633e4164",
        "024214abdd5aba36707efea8fbbd1fa04aa6e8a3906e31739b328752c7976999",
    ],
    [
        "tenure-reclaim-afterTwoDecisions-mutant-beside-landing-ends-both",
        "IssuersWait",
        "prefixed",
        "3eb1812f5c5f10b70c6ccbc6b33784f88afb7495cee2e1c387d529496b694fde",
        "a8f72d64af0f0a19153b0599ea4179f1e411eb2fb0d644bf345c2b15633e4164",
        "13cf76c32e716bca7fbd50fbc969588fe1852234910bbec83b7f363c918ff938",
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
