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
const ADDED: [[&str; 5]; 23] = [
    [
        "watermark-run-refused-drop-keeps-the-adopted-floor",
        "watermark-run-drop-refused-behind-another-writers-fifth-version",
        "5926ab2226a10444235ebbb8ecca07966dd42c4f218cb7d0a188c93a33b1b843",
        "4eb1ff0a22636ffb31377f8157b24414c097c16829d7e25907789d72520ec5ff",
        "8d89db79ed419fdc8815c9aead579345d1bf728f1dc6c4c3e693f06b632e1899",
    ],
    [
        "watermark-run-refused-drop-keeps-the-adopted-floor-reached",
        "watermark-run-drop-refused-behind-another-writers-fifth-version-reached",
        "5926ab2226a10444235ebbb8ecca07966dd42c4f218cb7d0a188c93a33b1b843",
        "55690af5830cf180ab0a5b40a6bab0cb5555b02613219d785db0984a9008df38",
        "8d89db79ed419fdc8815c9aead579345d1bf728f1dc6c4c3e693f06b632e1899",
    ],
    [
        "watermark-mutant-refused-drop-loses-the-floor",
        "watermark-mutant-floor-ignores-activation",
        "a6424688da7224d95afe12d7c8a2ce3f40b935fbc840b875e9393f26b2f9fc4e",
        "4eb1ff0a22636ffb31377f8157b24414c097c16829d7e25907789d72520ec5ff",
        "9728dd688f0740d08cb49258230b811b4a830f7eb610f75fc10fa1f7c036fcc7",
    ],
    [
        "watermark-run-clear-of-a-capture-at-the-flips-zero-refused",
        "watermark-run-clear-of-an-unactivated-capture-refused",
        "b760d4fd24b50216af7d9d542ee3ad804b4dc7ff5a8dfa405bdde07b00ff1c76",
        "55d5aea746bf7fd0b2311f30a8429e5894de9848770904c67894d919ab5bbc5a",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watermark-run-clear-of-a-capture-at-the-flips-zero-refused-reached",
        "watermark-run-clear-of-an-unactivated-capture-refused-reached",
        "b760d4fd24b50216af7d9d542ee3ad804b4dc7ff5a8dfa405bdde07b00ff1c76",
        "16756ea2bb1451d403442257110b8b34e8585557aa7f00b65e756ddcb255666e",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watermark-run-drop-timeout-behind-another-writers-fifth-version",
        "watermark-run-drop-refused-behind-another-writers-fifth-version",
        "5926ab2226a10444235ebbb8ecca07966dd42c4f218cb7d0a188c93a33b1b843",
        "fb8b6e73dc1d92e08fd679f68b3b7aa679109caade997712dac84fefda091c1b",
        "8d89db79ed419fdc8815c9aead579345d1bf728f1dc6c4c3e693f06b632e1899",
    ],
    [
        "watermark-run-drop-timeout-behind-another-writers-fifth-version-reached",
        "watermark-run-drop-refused-behind-another-writers-fifth-version-reached",
        "5926ab2226a10444235ebbb8ecca07966dd42c4f218cb7d0a188c93a33b1b843",
        "3ebc0098c96f50b557b904a9ae629b5bddd4d88a487067b7a1bf5254f7e5d53b",
        "8d89db79ed419fdc8815c9aead579345d1bf728f1dc6c4c3e693f06b632e1899",
    ],
    [
        "watermark-mutant-presence-ignores-activation",
        "watermark-mutant-presence-ignores-the-step",
        "4fe333f2ee1ea4b5ac672f42365704017eb148f8d8387d5aeca9357cc19ca3c2",
        "e0de7b8b0975fedb9f2c0548f770baccb38c03b3c54276b18b5ed44a3b17c3d5",
        "dcd9fe692c4c95c4e9f515ff3a75306c979627f875ac527538853929620a817f",
    ],
    [
        "watermark-mutant-presence-ignores-activation-behind-a-flip",
        "watermark-mutant-presence-ignores-the-step",
        "4fe333f2ee1ea4b5ac672f42365704017eb148f8d8387d5aeca9357cc19ca3c2",
        "d7edd02d66c1f6aef222b07c23f242d54382392bfb8b20e521ec3b847e0529c8",
        "dcd9fe692c4c95c4e9f515ff3a75306c979627f875ac527538853929620a817f",
    ],
    [
        "watermark-mutant-presence-ignores-the-capturing-value",
        "watermark-mutant-presence-ignores-the-step",
        "66244734bad5471c7ce8ef221d00b7f111cb75f0debac02f2f304171aa1b4087",
        "4de97f7b74e227025bf0f240de8e516661f950422b00ded8e0523e73559e997f",
        "da18b6bd59dfb9027bed415ca3a43891de7cfce4869a1d7c121a5785200ced16",
    ],
    [
        "watermark-mutant-floor-refuses-the-clear-behind-a-restart",
        "watermark-mutant-floor-refuses-the-clear",
        "4243eacae79bdc41fbaa530d15d3b5e88e333b0170d2054d1a373de66a904a95",
        "b774b9edec5449dba883227bcfd6ca405f622ec84ac1e1437005d589e9333208",
        "02b5c7c79b838e2bbec1b6c87b1e9568943e60815917cbb8863be04f5f16a1cd",
    ],
    [
        "watermark-mutant-floor-binds-every-generation",
        "watermark-mutant-floor-refuses-the-clear",
        "ffade4e344a7837c5691087e1752fa813aad377d1f53d216975b2c9debb70d01",
        "5a0a90f2ae25855897354143a17c2ccad2b7ea95141263d81bdcb6008232f009",
        "15075fda7167b5ee8635b1a65ca6595258e1ff788d8421069576c07f01b64364",
    ],
    [
        "watermark-mutant-drop-clears-an-unactivated-capture",
        "watermark-mutant-clears-ignores-the-generation",
        "640db00d30f32d05f2f0a7ed602a957c35f67cf3fc73cab925cb54610d3ceb38",
        "4d5769eb346895af1a0f828a0d20f4c21d176579cd9dbfaa528f8281d6af7f27",
        "9198144fb842bf395e91e0f1767767076e23e6ed044fec36dc858857e57bafe6",
    ],
    [
        "watermark-mutant-drop-clears-a-capture-at-the-flips-zero",
        "watermark-mutant-clears-ignores-the-generation",
        "640db00d30f32d05f2f0a7ed602a957c35f67cf3fc73cab925cb54610d3ceb38",
        "b3c6be129c5824af33b279bc19ac5690b82c1613289d6e0ecea48915e0deb407",
        "9198144fb842bf395e91e0f1767767076e23e6ed044fec36dc858857e57bafe6",
    ],
    [
        "watermark-mutant-drop-clears-at-the-capturing-value",
        "watermark-mutant-clears-ignores-the-generation",
        "f5a1a86a87e0a8b64cb95ea4c0bf7ad5428e5ce21516738e97b54984f8d599b4",
        "7d0de2133b4a2f01524e6f3b2b8729e9b6e6c4bd050d4e32428603e3eb2d9edf",
        "e6020ccc78f1be93add618394202614263384dd33a466dfc1f0041acc29623b1",
    ],
    [
        "watermark-mutant-floor-ignores-the-flips-zero",
        "watermark-mutant-floor-ignores-activation",
        "6c8226897051d33344d96d42d86af97f629aea26af52bae7048ec9493e64ce69",
        "55d5aea746bf7fd0b2311f30a8429e5894de9848770904c67894d919ab5bbc5a",
        "c73132c8d08f65365f0ffd12f82e7c55bec89d38b14bba38c98f55968a4bc3b5",
    ],
    [
        "watermark-mutant-drop-timeout-commits-at-any-version",
        "watermark-mutant-floor-ignores-activation",
        "80c0a191f1a96b20e9f5957ac0f10b5cbdc5e7b8318099f2f5dc6fd1879e39b2",
        "fb8b6e73dc1d92e08fd679f68b3b7aa679109caade997712dac84fefda091c1b",
        "71b5ff6b3c0a98cc996082bbe3dfb7e5b170f7e3341a1861383478b9ee62b611",
    ],
    [
        "watermark-mutant-floor-binds-every-generation-behind-a-restart",
        "watermark-mutant-floor-refuses-the-clear",
        "ffade4e344a7837c5691087e1752fa813aad377d1f53d216975b2c9debb70d01",
        "93eeda45f7ea20cf081454f6b32d07074746bcb8caf1a3b817b2722f71cbd926",
        "15075fda7167b5ee8635b1a65ca6595258e1ff788d8421069576c07f01b64364",
    ],
    [
        "watermark-run-first-observation-behind-a-failed-sync-refuses-the-early-clear",
        "watermark-run-clear-of-an-unactivated-capture-refused",
        "b760d4fd24b50216af7d9d542ee3ad804b4dc7ff5a8dfa405bdde07b00ff1c76",
        "2b89e84b18b0241e529367033e4b9f3a33ba706cd054a1fd84a7722921f808b1",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watermark-run-first-observation-behind-a-failed-sync-refuses-the-early-clear-reached",
        "watermark-run-clear-of-an-unactivated-capture-refused-reached",
        "b760d4fd24b50216af7d9d542ee3ad804b4dc7ff5a8dfa405bdde07b00ff1c76",
        "3e4f3ecd7f96abb5b21e4e537661be11c72c7550b331003e5181bfc79439fb39",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watermark-run-first-observation-lost-with-its-slot-admits-the-early-clear",
        "watermark-run-clear-of-an-unactivated-capture-refused",
        "b760d4fd24b50216af7d9d542ee3ad804b4dc7ff5a8dfa405bdde07b00ff1c76",
        "4322206e4f9ff32a75eeae64b8d9a46fbbe1c255ad9a86beea25187d816760c1",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watermark-run-first-observation-lost-with-its-slot-admits-the-early-clear-reached",
        "watermark-run-clear-of-an-unactivated-capture-refused-reached",
        "b760d4fd24b50216af7d9d542ee3ad804b4dc7ff5a8dfa405bdde07b00ff1c76",
        "79be07bd95b2188a64a30e175efd157ea6da45030f633efe3ed44e6bd88f5600",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watermark-mutant-failed-sync-always-leaves-the-old-slot",
        "watermark-mutant-unnamed-floor-alone-refuses-the-renaming",
        "73adfeaf442f64f1d071940f92480763a8f4159364cef2869888622ef7802bce",
        "b68e3f0c843d06f11983079b0f93dd5154c0be407bc75bbedefaa9004c7ee582",
        "37c6ab17732cea4f3ce9a7c1214f1ca0c5f0f4cfdce5edfb34fb2416dc27056c",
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
