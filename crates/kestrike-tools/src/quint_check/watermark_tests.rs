//! The tests compare watermark cases with the rows of `watermark_recorded.json`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::super::case_tests::{array, fields, object, text};
use super::super::recorded_tests::{self, control};
use super::super::{DISPATCH, names_tests};
use super::*;
use crate::json::Value;
use crate::python::hexdigest;

const DOCUMENT: &str = include_str!("watermark_recorded.json");

/// One row for each watermark case of `added_cases.json`, in that document's order: the case, a
/// recorded case with the same argv, and SHA-256 digests for `watermark.qnt`, `case.qnt` and the
/// case's mutations (hashed as concatenated `old\0new\0` pairs).
const ADDED: [[&str; 5]; 18] = [
    [
        "watermark-run-refused-drop-keeps-the-adopted-floor",
        "watermark-run-drop-refused-behind-another-writers-fifth-version",
        "e8faeb4af2cb088f66ac198ff737cdfa81bfeb5ce903a0af5310706850734aaa",
        "4eb1ff0a22636ffb31377f8157b24414c097c16829d7e25907789d72520ec5ff",
        "8d89db79ed419fdc8815c9aead579345d1bf728f1dc6c4c3e693f06b632e1899",
    ],
    [
        "watermark-run-refused-drop-keeps-the-adopted-floor-reached",
        "watermark-run-drop-refused-behind-another-writers-fifth-version-reached",
        "e8faeb4af2cb088f66ac198ff737cdfa81bfeb5ce903a0af5310706850734aaa",
        "55690af5830cf180ab0a5b40a6bab0cb5555b02613219d785db0984a9008df38",
        "8d89db79ed419fdc8815c9aead579345d1bf728f1dc6c4c3e693f06b632e1899",
    ],
    [
        "watermark-mutant-refused-drop-loses-the-floor",
        "watermark-mutant-floor-ignores-activation",
        "fb96270686cd407102b1abbe679ede1dfcf5adf309696f6e55cf32a6480fe91c",
        "4eb1ff0a22636ffb31377f8157b24414c097c16829d7e25907789d72520ec5ff",
        "9728dd688f0740d08cb49258230b811b4a830f7eb610f75fc10fa1f7c036fcc7",
    ],
    [
        "watermark-run-clear-of-a-capture-at-the-flips-zero-refused",
        "watermark-run-clear-of-an-unactivated-capture-refused",
        "cf6c82395434416eef7b9028b57de453ad972e8e3d6a18805c3afa83535f0606",
        "55d5aea746bf7fd0b2311f30a8429e5894de9848770904c67894d919ab5bbc5a",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watermark-run-clear-of-a-capture-at-the-flips-zero-refused-reached",
        "watermark-run-clear-of-an-unactivated-capture-refused-reached",
        "cf6c82395434416eef7b9028b57de453ad972e8e3d6a18805c3afa83535f0606",
        "16756ea2bb1451d403442257110b8b34e8585557aa7f00b65e756ddcb255666e",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watermark-run-drop-timeout-behind-another-writers-fifth-version",
        "watermark-run-drop-refused-behind-another-writers-fifth-version",
        "e8faeb4af2cb088f66ac198ff737cdfa81bfeb5ce903a0af5310706850734aaa",
        "fb8b6e73dc1d92e08fd679f68b3b7aa679109caade997712dac84fefda091c1b",
        "8d89db79ed419fdc8815c9aead579345d1bf728f1dc6c4c3e693f06b632e1899",
    ],
    [
        "watermark-run-drop-timeout-behind-another-writers-fifth-version-reached",
        "watermark-run-drop-refused-behind-another-writers-fifth-version-reached",
        "e8faeb4af2cb088f66ac198ff737cdfa81bfeb5ce903a0af5310706850734aaa",
        "3ebc0098c96f50b557b904a9ae629b5bddd4d88a487067b7a1bf5254f7e5d53b",
        "8d89db79ed419fdc8815c9aead579345d1bf728f1dc6c4c3e693f06b632e1899",
    ],
    [
        "watermark-mutant-presence-ignores-activation",
        "watermark-mutant-presence-ignores-the-step",
        "0c2d487efa5f8d15763b1f8fd4ff9afc6668ff59b695e1cd79560b4518388a7e",
        "e0de7b8b0975fedb9f2c0548f770baccb38c03b3c54276b18b5ed44a3b17c3d5",
        "dcd9fe692c4c95c4e9f515ff3a75306c979627f875ac527538853929620a817f",
    ],
    [
        "watermark-mutant-presence-ignores-activation-behind-a-flip",
        "watermark-mutant-presence-ignores-the-step",
        "0c2d487efa5f8d15763b1f8fd4ff9afc6668ff59b695e1cd79560b4518388a7e",
        "d7edd02d66c1f6aef222b07c23f242d54382392bfb8b20e521ec3b847e0529c8",
        "dcd9fe692c4c95c4e9f515ff3a75306c979627f875ac527538853929620a817f",
    ],
    [
        "watermark-mutant-presence-ignores-the-capturing-value",
        "watermark-mutant-presence-ignores-the-step",
        "4d4bbc385bf13032d075baeead0b9598180001d4637b87ed603b2c8e3c2e8485",
        "4de97f7b74e227025bf0f240de8e516661f950422b00ded8e0523e73559e997f",
        "da18b6bd59dfb9027bed415ca3a43891de7cfce4869a1d7c121a5785200ced16",
    ],
    [
        "watermark-mutant-floor-refuses-the-clear-behind-a-restart",
        "watermark-mutant-floor-refuses-the-clear",
        "2cf272cdfedd20e65a94109d071d5fa24e3b32968c0c233d11bd5de0f91ca594",
        "b774b9edec5449dba883227bcfd6ca405f622ec84ac1e1437005d589e9333208",
        "02b5c7c79b838e2bbec1b6c87b1e9568943e60815917cbb8863be04f5f16a1cd",
    ],
    [
        "watermark-mutant-floor-binds-every-generation",
        "watermark-mutant-floor-refuses-the-clear",
        "19c60466294d534224df8c50becccb156b30b134b4bbf6f957d11884583e123c",
        "5a0a90f2ae25855897354143a17c2ccad2b7ea95141263d81bdcb6008232f009",
        "15075fda7167b5ee8635b1a65ca6595258e1ff788d8421069576c07f01b64364",
    ],
    [
        "watermark-mutant-drop-clears-an-unactivated-capture",
        "watermark-mutant-clears-ignores-the-generation",
        "1b975551538d720599610456d499fdce55f75cb5a51e278a3c79992e0c592c2d",
        "4d5769eb346895af1a0f828a0d20f4c21d176579cd9dbfaa528f8281d6af7f27",
        "9198144fb842bf395e91e0f1767767076e23e6ed044fec36dc858857e57bafe6",
    ],
    [
        "watermark-mutant-drop-clears-a-capture-at-the-flips-zero",
        "watermark-mutant-clears-ignores-the-generation",
        "1b975551538d720599610456d499fdce55f75cb5a51e278a3c79992e0c592c2d",
        "b3c6be129c5824af33b279bc19ac5690b82c1613289d6e0ecea48915e0deb407",
        "9198144fb842bf395e91e0f1767767076e23e6ed044fec36dc858857e57bafe6",
    ],
    [
        "watermark-mutant-drop-clears-at-the-capturing-value",
        "watermark-mutant-clears-ignores-the-generation",
        "7bc8c105002eea3ff2aef908d91e03d66091a4fcb741fab94bb7ac41cc41a8ff",
        "7d0de2133b4a2f01524e6f3b2b8729e9b6e6c4bd050d4e32428603e3eb2d9edf",
        "e6020ccc78f1be93add618394202614263384dd33a466dfc1f0041acc29623b1",
    ],
    [
        "watermark-mutant-floor-ignores-the-flips-zero",
        "watermark-mutant-floor-ignores-activation",
        "36ca895dbdb456a583bf5cba983666932634c73c99ef43ed1aea7740dab5a25c",
        "55d5aea746bf7fd0b2311f30a8429e5894de9848770904c67894d919ab5bbc5a",
        "c73132c8d08f65365f0ffd12f82e7c55bec89d38b14bba38c98f55968a4bc3b5",
    ],
    [
        "watermark-mutant-drop-timeout-commits-at-any-version",
        "watermark-mutant-floor-ignores-activation",
        "3b783b69f4620a8802ec57f3792bb608640ba93c0f7c5f3dbb5c907e7b304942",
        "fb8b6e73dc1d92e08fd679f68b3b7aa679109caade997712dac84fefda091c1b",
        "71b5ff6b3c0a98cc996082bbe3dfb7e5b170f7e3341a1861383478b9ee62b611",
    ],
    [
        "watermark-mutant-floor-binds-every-generation-behind-a-restart",
        "watermark-mutant-floor-refuses-the-clear",
        "19c60466294d534224df8c50becccb156b30b134b4bbf6f957d11884583e123c",
        "93eeda45f7ea20cf081454f6b32d07074746bcb8caf1a3b817b2722f71cbd926",
        "15075fda7167b5ee8635b1a65ca6595258e1ff788d8421069576c07f01b64364",
    ],
];

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 146);
}

/// The test compares the `watermark.qnt` content digest when the model blob matches the recorded
/// blob. The test always checks the shared argv, the `case.qnt` digest, and the mutation digest.
#[test]
fn each_added_case_shares_a_recorded_argv_and_fields_and_renders_the_input_texts_of_its_row() {
    let listed: Vec<&str> = names_tests::ADDED
        .iter()
        .filter(|case| case.family == FAMILY_NAME)
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(listed, ADDED.map(|row| row[0]));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    let model = "quint/watermark.qnt";
    let (_, blob) = blobs.iter().find(|(path, _)| path == model).unwrap();
    let same = recorded_tests::other_blob(&source.join("watermark.qnt"), blob).is_none();
    let inputs = recorded_tests::rows(DOCUMENT, "inputs").unwrap();
    let declared = recorded_tests::rows(DOCUMENT, "cases").unwrap();
    let cases = cases(None).unwrap();
    for [name, recorded, model, instance, mutations] in ADDED {
        let named = |row: &&Value| text(object(row).get("name").unwrap()) == recorded;
        let row = inputs.iter().find(named).expect(recorded);
        let argv: Vec<OsString> = array(object(row).get("argv").unwrap())
            .iter()
            .map(|word| text(word).into())
            .collect();
        let case = cases.iter().find(|case| case.fields().name == name);
        let case = case.expect(name);
        let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
        assert_eq!(
            DISPATCH.command(case, quint, directory, Some(9999), None),
            Ok(argv),
            "{name}"
        );
        let f = case.fields();
        let pairs = f.mutations.iter();
        let pairs: String = pairs.map(|(old, new)| format!("{old}\0{new}\0")).collect();
        assert_eq!(hexdigest(pairs.as_bytes()), mutations, "{name}");
        let whole = Integer::from(f.recipe.len() + 1);
        let mut wanted = fields(declared.iter().find(named).expect(recorded));
        wanted.name = name.into();
        wanted.mutations.clone_from(&f.mutations);
        wanted.extra.clone_from(&f.extra);
        wanted.recipe.clone_from(&f.recipe);
        let bound = f.recipe.len().to_string();
        wanted.settings.insert("BOUND".into(), bound);
        wanted.trace = (wanted.expected == Expected::Violation).then_some(whole);
        assert_eq!(f, &wanted, "{name}");
        let texts = [("watermark.qnt", model), ("case.qnt", instance)]
            .map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        let got = DISPATCH.inputs(case, &source).expect(name);
        let held = recorded_tests::texts_hold(name, &got, &texts, "watermark.qnt", same);
        assert_eq!(held, Ok(()), "{name}");
    }
}

#[test]
fn the_restart_mutant_traces_through_the_first_restart_and_a_missing_mutant_refuses() {
    let case = restarted(&RUNS).unwrap();
    assert_eq!(case.fields().trace, Some(Integer::from(4usize)));
    assert_eq!(case.fields().recipe[2], "restart");
    let run = "watermark-run-restart-keeps-the-mark";
    let twice: [Run; 1] = [(run, &["read", "restart", "read", "restart"], "true", &[])];
    assert_eq!(
        restarted(&twice).unwrap().fields().trace,
        Some(Integer::from(3usize))
    );
    let none: [Run; 1] = [(run, &["read", "read"], "true", &[])];
    assert_eq!(
        restarted(&none).unwrap_err().to_string(),
        format!("{run}-from-empty-mark: the recipe holds no restart")
    );
    assert_eq!(
        restarted(&[]).unwrap_err().to_string(),
        format!("watermark: no run is named {run}")
    );
    assert_eq!(
        mutation("absent").unwrap_err().to_string(),
        "watermark: no mutant is named absent"
    );
}
