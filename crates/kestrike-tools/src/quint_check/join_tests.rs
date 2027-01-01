use std::collections::HashSet;
use std::sync::LazyLock;

use super::super::case_tests::{array, fields, object, text};
use super::super::coverage::tests::{
    Recorded, command_failure, command_row, holds_recording, probes, recorded,
    recorded_commands_give_the_scripts_argv_or_refuse, recorded_from, source,
};
use super::super::forms::declaration;
use super::super::keyops::tests::bound;
use super::super::names_tests;
use super::super::{CaseFields, DISPATCH, Depth};
use super::*;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::python::hexdigest as hex;

const MODELS: [&str; 7] = [
    "joins.qnt",
    "capture.qnt",
    "coverage.qnt",
    "prefix.qnt",
    "preserve.qnt",
    "saturation.qnt",
    "suffix.qnt",
];

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| {
    recorded(
        include_str!("join_recorded.json"),
        crate::quint_check::sweep_tests::frozen_blob("quint/join_check.py"),
        &MODELS,
    )
});

fn holds(name: &str) -> bool {
    let copied = if name == "case.qnt" {
        "joins.qnt"
    } else {
        name
    };
    RECORDED.held.contains(copied)
}

#[test]
fn every_case_gives_the_recorded_fields_argv_and_texts_while_their_models_are_recorded() {
    let mut cases = vec![forms::typecheck("join").unwrap()];
    cases.extend((FAMILY.module.cases)(None).unwrap());
    assert_eq!(cases.len(), 60);
    cases.retain(|case| !names_tests::added(&case.fields().name));
    assert_eq!(cases.len(), 26);
    holds_recording(&FAMILY, &cases, &RECORDED, holds);
}

type Replaced = Option<(&'static str, &'static str)>;

/// Each row gives an added mutant of `coverage-preserve` as its name, its property, its replacement and the SHA-256
/// of its `case.qnt`.
const ADDED: [(&str, &str, Replaced, &str); 4] = [
    (
        "join-coverage-preserve-mutant-acknowledged-entry-stays-live",
        "InvalidationNotReinstated",
        Some((
            "P::drop(r.k - 1, \"invalidate\")",
            concat!(
                "P::issuing, P::tick(\"invalidate\"), ",
                "P::st' = { ...P::st, acked: P::st.acked.union(Set(P::st.live.get(r.k - 1))) }"
            ),
        )),
        "ece38d0aa9c705ed8ecf75141449785da29d793385375618ac393192f3b7a4b6",
    ),
    (
        "join-coverage-preserve-mutant-recover-reads-acks-alone",
        "CoveredExcluded",
        Some(("P::cover(r.k - 1)", "keepP")),
        "81b2289f9bfafaa593d775bb46575c5a524c9b5747a01db0eea205ec929ff7fa",
    ),
    (
        "join-coverage-preserve-mutant-cover-at-submission",
        "ExclusionCovered",
        Some((
            "joint(\"invalidate\"), C::invalidate(P::st.srv, k + 1, 1), keepP,",
            "joint(\"invalidate\"), C::invalidate(P::st.srv, k + 1, 1), P::cover(k),",
        )),
        "c990e1f62e7291e43823bc9808b1fa4a47c017007e4983f4088cb928ce9ed952",
    ),
    (
        "join-coverage-preserve-mutant-acknowledgment-drops-as-expiry",
        "AcksAgree",
        Some((
            "P::drop(r.k - 1, \"invalidate\")",
            "P::drop(r.k - 1, \"expire\")",
        )),
        "ae856765cd5b02f65c8ef399a4b1e1ba91bfaebe8f82ae65346ede301e2dfc9f",
    ),
];

#[test]
fn each_added_mutant_holds_the_recorded_search_of_its_projection_under_its_own_replacement() {
    let models = ["coverage.qnt", "preserve.qnt"].map(|name| (name, first_module(name)));
    let twin = "join-coverage-preserve-mutant-fallback-before-page-fence";
    let cases = listed("join-coverage-preserve-mutant-");
    for (name, property, replaced, digest) in ADDED {
        let case = cases.iter().find(|case| case.fields().name == name);
        let case = case.expect(name);
        holds_twin(case, twin, 19, property, replaced, &models, digest);
    }
}

/// Each row gives a case of `coverage-replacement` as its name, its invariant or witness, its replacement and the
/// SHA-256 of its `case.qnt`.
const REPLACEMENT: [(&str, &str, Replaced, &str); 17] = [
    (
        "safety",
        "safety",
        None,
        "7ebc446e3bb69486815309352a52e68c7e76ccf061f2bcdcfc429702122ba66d",
    ),
    (
        "reach-witnessOldDiskReopened",
        "witnessOldDiskReopened",
        None,
        "165c0250ea180c35327b91b415c9b676f419c5ec0131af07659108c4f339b088",
    ),
    (
        "reach-witnessNewDiskReopened",
        "witnessNewDiskReopened",
        None,
        "c218d549d82a61a873adae8283762f160bd2f8f77d6c9c20dc13ef55c72e6ba6",
    ),
    (
        "reach-witnessReturnThenServes",
        "witnessReturnThenServes",
        None,
        "ec25ab279b3781e43a259a4cad90e83624a509f1e8a6cea64b939029ee6cf748",
    ),
    (
        "reach-witnessReturnBehindLabel",
        "witnessReturnBehindLabel",
        None,
        "ddba82c172e7386373886fa20a71c99c8b776076095249c37b980046e394080e",
    ),
    (
        "reach-witnessLateReply",
        "witnessLateReply",
        None,
        "9d840b58b273b1212846826ab9163826da92ee3aa8fcb1cb9ddf0c33e12ac7cc",
    ),
    (
        "reach-witnessLateReplyBehindReturn",
        "witnessLateReplyBehindReturn",
        None,
        "370297b878556fb416f56da2e169f72cf5f9ea53db5a2e9b887501f81424afb1",
    ),
    (
        "reach-witnessUnknownCommit",
        "witnessUnknownCommit",
        None,
        "ec7d5e6c5d7e62168e7a3c2146e68721aa33d513611b7ebe261fe12ed0389cff",
    ),
    (
        "mutant-generation-write-clears-the-pages",
        "NoCoveredBytes",
        Some((
            "keepC, base' = P::st.ten,",
            concat!(
                "keepRequests, C::pages' = C::PAGES.mapBy(p => { ...C::pages.get(p), entries: Set(), sat: false }), ",
                "base' = P::st.ten,"
            ),
        )),
        "23e6c7636d32d5dd4c8049c904fd5d08ca077c27a236edf4d4b19e5c56560c9f",
    ),
    (
        "mutant-warm-load-keeps-covered-entries",
        "NoCoveredBytes",
        Some((
            "acked: P::st.acked.union(omitted(P::st, C::extend(C::cov.get(r.t), r.page, r.value))) }",
            "acked: P::st.acked }",
        )),
        "86d2a9a0a49bbc2602fff38b4c02d2afda2a049285887942ddd7c98653c8a5a6",
    ),
    (
        "mutant-refused-write-acknowledged",
        "NoCoveredBytes",
        Some((
            "all { due(r), joined, C::replyId(i),",
            concat!(
                "all { due(r), joint, keepRecord, away' = away, C::replyId(i), ",
                "observed' = if (r.kind == \"cover\") observed.union(Set((r.t, r.k, r.v))) else observed,"
            ),
        )),
        "706ca6fd5d160fc98abc43ea6e93c7221129abc7fe0a1ed0c5b69c091b6a3aa0",
    ),
    (
        "mutant-generation-write-keeps-the-label",
        "OldDiskStaysClosed",
        Some(("label' = 0, disk' = 2,", "label' = label, disk' = 2,")),
        "1f0ce0ec1f94a9d070b5ed07fd7110b23da10289d6d2257e26abdcf5373842a6",
    ),
    (
        "mutant-label-compare-admits-any-disk",
        "OldDiskStaysClosed",
        Some(("label == d or (label == 0 and d == 2)", "true")),
        "594cc73dc34c4d35f1514361f6ffa9b8e6d64a2c1ab901c7b98ea9de2e2ba2dd",
    ),
    (
        "mutant-displaced-fill-ignores-coverage",
        "NoCoveredBytes",
        Some((
            "not(C::covered(C::cov.get(away.srv), k + 1, 1)), joint,",
            "joint,",
        )),
        "86edf5db92a2c406daedf6a5037cf8006bfb67de737cb308b0e553e26f1012ff",
    ),
    (
        "mutant-invalidate-keeps-the-entry",
        "NoCoveredBytesOnceAdopted",
        Some((
            concat!(
                "C::invalidate(P::st.ten, 1, 1),\n    P::tick(\"invalidate\"), ",
                "P::st' = { ...P::st, live: P::st.live.set(0, 0) },"
            ),
            "C::invalidate(P::st.ten, 1, 1),\n    P::tick(\"invalidate\"), P::st' = P::st,",
        )),
        "cb288c847876d4d58384ccadf952a931ec3164495771bbd388b59018ce20bad2",
    ),
    (
        "mutant-refused-write-observed",
        "ObservedIsAdopted",
        Some((
            "all { due(r), joined, C::replyId(i),",
            concat!(
                "all { due(r), joint, keepRecord, away' = away, C::replyId(i), ",
                "observed' = if (r.kind == \"cover\") observed.union(Set((r.t, r.k, r.v))) else observed,"
            ),
        )),
        "706ca6fd5d160fc98abc43ea6e93c7221129abc7fe0a1ed0c5b69c091b6a3aa0",
    ),
    (
        "mutant-moved-record-spends-the-requests",
        "RequestsSuffice",
        Some((
            "C::nextId' = C::nextId,",
            "C::nextId' = if (base > 0) C::REQUESTS + 1 else C::nextId,",
        )),
        "ac4b839658f5062a22975e33fcc9e11328c403ec713028fa02c6640bfa201336",
    ),
];

/// Holds `case` to the recorded row of `twin`, a case under the same root: its fields and its
/// argv are the row's under the case's own name, `bound`, `property` and replacement. Its texts are `models` and a
/// `case.qnt` whose SHA-256 is `digest`.
fn holds_twin(
    case: &Case,
    twin: &str,
    bound: u64,
    property: &str,
    replaced: Replaced,
    models: &[(&str, String)],
    digest: &str,
) {
    let name = &case.fields().name;
    let named = |row: &&Value| fields(object(row).get("fields").unwrap()).name == twin;
    let recorded = object(RECORDED.cases.iter().find(named).expect(twin));
    let mut wanted = fields(recorded.get("fields").unwrap());
    let invariant = wanted.invariant.clone().unwrap();
    wanted.name = name.clone();
    wanted.settings.insert("BOUND".into(), bound.to_string());
    if let Some((_, witness)) = twin.split_once("-reach-") {
        wanted.extra = wanted.extra.replace(witness, property);
    }
    if wanted.depth.is_some() {
        wanted.depth = Some(Depth::from(crate::json::Integer::from(bound + 1)));
    }
    if [
        "join-pass-publication-safety",
        "join-coverage-replacement-safety",
    ]
    .contains(&name.as_str())
    {
        wanted.deadline = Some(5400_u64.into());
    }
    if let Some((old, new)) = replaced {
        wanted.invariant = Some(property.into());
        wanted.mutations = vec![(old.into(), new.into())];
    }
    assert_eq!(case.fields(), &wanted, "against {twin}");

    let argv = array(recorded.get("argv").unwrap()).iter().map(text);
    let wanted: Vec<OsString> = argv
        .map(|word| match replaced {
            Some(_) if word == invariant => property.into(),
            _ => word.into(),
        })
        .collect();
    let (quint, evidence) = (OsStr::new("quint"), Path::new("/evidence"));
    let got = DISPATCH.command(case, quint, evidence, Some(1), None);
    assert_eq!(got.unwrap(), wanted, "{name} against {twin}");

    let texts = DISPATCH.inputs(case, &source()).unwrap();
    let ((file, body), copies) = texts.split_last().unwrap();
    let copies = copies.iter().map(|(name, body)| (name.as_str(), body));
    assert!(
        copies.eq(models.iter().map(|(name, body)| (*name, body))),
        "{name}"
    );
    assert_eq!(file, "case.qnt");
    assert_eq!(hex(body.as_bytes()), digest, "{name}");
}

/// The join family's cases whose names open with `prefix`, in their order.
fn listed(prefix: &str) -> Vec<Case> {
    let mut cases = (FAMILY.module.cases)(None).unwrap();
    cases.retain(|case| case.fields().name.starts_with(prefix));
    cases
}

/// The first module of the model `name`, through its closing line: the copy that a join takes of a source.
fn first_module(name: &str) -> String {
    let mut model = read(&source(), name).unwrap();
    model.truncate(model.find("\n}\n").unwrap() + "\n}\n".len());
    model
}

/// The first module of `name` with its one `old` as `new`.
fn reduced(name: &str, old: &str, new: &str) -> String {
    let model = first_module(name);
    assert_eq!(model.matches(old).count(), 1);
    model.replace(old, new)
}

#[test]
fn the_replacement_cases_hold_the_recorded_searches_of_coverage_preserve_over_their_own_module() {
    let prefix = "join-coverage-replacement-";
    // Each copy holds its model's two steps and its witnesses as two comments.
    let held = |text: String, marks: [(&str, &str); 4]| {
        let text = marks.iter().fold(text, |text, (old, new)| {
            assert_eq!(text.matches(old).count(), 1, "{old}");
            text.replace(old, new)
        });
        assert_eq!(text.matches("/*").count(), 2);
        assert_eq!(text.matches("*/").count(), 2);
        text
    };
    let coverage = [
        ("  action step = any {\n", "  /* action step = any {\n"),
        (
            "answer(t, WIDE, v) },\n  }\n",
            "answer(t, WIDE, v) },\n  } */\n",
        ),
        ("  val witnessFencedAll = ", "  /* val witnessFencedAll = "),
        ("pages.get(p).sat)\n}\n", "pages.get(p).sat) */\n}\n"),
    ];
    let limited = reduced(
        "coverage.qnt",
        "  pure val REQUESTS = 6\n",
        "  pure val REQUESTS = 13\n",
    );
    let preserve = [
        ("  action step = any {\n", "  /* action step = any {\n"),
        ("    corrupt(u),\n  }\n", "    corrupt(u),\n  } */\n"),
        ("  val witnessWarm = ", "  /* val witnessWarm = "),
        ("st.live.get(k) != 0)\n}\n", "st.live.get(k) != 0) */\n}\n"),
    ];
    let models = [
        ("coverage.qnt", held(limited, coverage)),
        ("preserve.qnt", held(first_module("preserve.qnt"), preserve)),
    ];
    let cases = listed(prefix);
    assert_eq!(cases.len(), REPLACEMENT.len());
    for (case, (name, property, replaced, digest)) in cases.iter().zip(REPLACEMENT) {
        assert_eq!(case.fields().name, format!("{prefix}{name}"));
        let twin = match name.split('-').next().unwrap() {
            "safety" => "join-coverage-preserve-safety",
            "reach" => "join-coverage-preserve-reach-witnessAckedExcludedRetained",
            _ => "join-coverage-preserve-mutant-fallback-before-page-fence",
        };
        holds_twin(case, twin, 51, property, replaced, &models, digest);
    }
}

/// Each row gives a case of `pass-publication` as its name, its invariant or witness, its replacement and the SHA-256 of
/// its `case.qnt`.
const PUBLICATION: [(&str, &str, Replaced, &str); 7] = [
    (
        "safety",
        "safety",
        None,
        "3df51504bd5fe967dc6838b64f1adc00841f1ba963f7cb24760151be40994310",
    ),
    (
        "reach-witnessLostBeforeCommit",
        "witnessLostBeforeCommit",
        None,
        "c5b4b2a4cc4c31847ac03a05f37233c040bed050bef2b3f3253a8e9af6672071",
    ),
    (
        "reach-witnessUnknownPublishRecovered",
        "witnessUnknownPublishRecovered",
        None,
        "670d1bc006949fb3336aef3fc01afde195a856f2ec73b6ccb7129800c09861cf",
    ),
    (
        "reach-witnessLostAfterCommit",
        "witnessLostAfterCommit",
        None,
        "098184cf338c5f888d1d67c300c5a7434e30dea8dd98853dc054b312660c5540",
    ),
    (
        "reach-witnessAppliedBehindLoss",
        "witnessAppliedBehindLoss",
        None,
        "3e7bf326d2ecc13dc1a28ff2acd60c0ead796d0cc86d36fa91fda2564361e914",
    ),
    (
        "mutant-publish-before-read-back",
        "NamedCutGivesOneMembership",
        Some((
            "pub == 0, back == STAGE, joint(\"submit\"),",
            "pub == 0, joint(\"submit\"),",
        )),
        "dcb938579f159bc3dc7370d38dfc55fd8de51ccab0018b942499c49f7435a1d8",
    ),
    (
        "mutant-replay-from-earlier-cut",
        "NamedCutGivesOneMembership",
        Some((
            "if (not(commits)) keepS else if (waits) S::publishPass else S::landAsked,",
            "keepS,",
        )),
        "d8f78801a9485160c942f4c27ab2fb31b978b94e60b13669933eb1377405e035",
    ),
];

#[test]
fn the_publication_cases_hold_the_recorded_searches_of_capture_suffix_over_their_own_module() {
    let prefix = "join-pass-publication-";
    let models = [
        (
            "capture.qnt",
            reduced("capture.qnt", "pure val CAP = 2", "pure val CAP = 1"),
        ),
        ("suffix.qnt", first_module("suffix.qnt")),
        ("prefix.qnt", first_module("prefix.qnt")),
    ];
    let cases = listed(prefix);
    assert_eq!(cases.len(), PUBLICATION.len());
    for (case, (name, property, replaced, digest)) in cases.iter().zip(PUBLICATION) {
        assert_eq!(case.fields().name, format!("{prefix}{name}"));
        let twin = match name.split('-').next().unwrap() {
            "safety" => "join-capture-suffix-safety",
            "reach" => "join-capture-suffix-reach-witnessLostMidPass",
            _ => "join-capture-suffix-mutant-release-ignores-hold",
        };
        holds_twin(case, twin, 27, property, replaced, &models, digest);
    }
}

fn join_probes() -> Vec<CaseFields> {
    let mut probes = probes("join");
    probes.push(CaseFields {
        invariant: Some("safety".into()),
        step: Some(String::new()),
        ..declaration("join", "stray".into())
    });
    probes
}

#[test]
fn a_command_without_its_invariant_or_step_refuses_where_the_script_leaves_a_hole() {
    recorded_commands_give_the_scripts_argv_or_refuse(&RECORDED, "join", &join_probes());
}

#[test]
fn a_command_row_repeated_in_the_place_of_another_fails_the_command_comparison() {
    let probes = join_probes();
    let mut rows: Vec<Value> = probes
        .iter()
        .map(|probe| command_row(&RECORDED, probe))
        .collect();
    assert_eq!(rows.len(), 10);
    rows[9] = rows[2].clone();
    let message = command_failure(rows, "join", &probes);
    assert!(
        message.contains("the command rows declare the family's probes"),
        "{message}"
    );
}

#[test]
fn a_tree_model_that_equals_a_reduced_copy_is_passed_over() {
    let root = Scratch::new("join-reduced-copy");
    for name in MODELS {
        crate::quint_check::sweep_tests::staged(&source(), name, &root.0).unwrap();
    }
    let reduced = "module capture {\n  pure val CAP = 1\n}\n";
    std::fs::write(root.0.join("capture.qnt"), reduced).unwrap();
    let safety = RECORDED
        .cases
        .iter()
        .map(object)
        .find(|row| fields(row.get("fields").unwrap()).name == "join-capture-suffix-safety")
        .unwrap();
    assert!(fields(safety.get("fields").unwrap()).mutations.is_empty());
    let copy = array(safety.get("texts").unwrap())
        .iter()
        .map(array)
        .find(|pair| text(&pair[0]) == "capture.qnt")
        .unwrap();
    let document =
        include_str!("join_recorded.json").replace(text(&copy[1]), &hex(reduced.as_bytes()));
    let module = crate::quint_check::sweep_tests::frozen_blob("quint/join_check.py");
    let passed = recorded_from(&document, module, &MODELS, &root.0);
    assert!(passed.passed.iter().any(|name| name == "capture.qnt"));
    assert!(!passed.held.contains("capture.qnt"));
}

fn edited(edit: &Value) -> impl Fn(&str) -> Result<String, Refusal> + '_ {
    move |name| {
        let text_of = read(&source(), name)?;
        Ok(match edit {
            Value::Null => text_of,
            edit => {
                let [file, old, new] = array(edit) else {
                    panic!("an edit is a file, a target and its replacement")
                };
                if text(file) == name {
                    text_of.replace(text(old), text(new))
                } else {
                    text_of
                }
            }
        })
    }
}

#[test]
fn recorded_input_rows_give_the_scripts_texts_or_refusal_while_their_models_are_recorded() {
    if !RECORDED.passed.is_empty() {
        println!(
            "{:?}: digests differ from the recording; the recorded input rows are passed over",
            RECORDED.passed
        );
        return;
    }
    let outside = [Row {
        reductions: &[("capture.qnt", "pure val CAP = 2", "pure val CAP = 1")],
        ..PROJECTIONS[1]
    }];
    let rows: Vec<_> = RECORDED
        .refusals
        .iter()
        .map(object)
        .filter(|row| text(row.get("op").unwrap()) == "inputs")
        .collect();
    assert_eq!(rows.len(), 12);
    let mut refused = 0;
    for row in rows {
        let case = Case::try_from(fields(row.get("fields").unwrap())).unwrap();
        let read = edited(row.get("edit").unwrap());
        match row.get("result").unwrap() {
            Value::Array(want) => {
                let texts = texts(&case, PROJECTIONS, read).unwrap();
                assert_eq!(texts.len(), want.len());
                for ((name, body), want) in texts.iter().zip(want) {
                    let [file, digest] = array(want) else {
                        panic!("a text row is a name and a digest")
                    };
                    assert_eq!(name, text(file));
                    if holds(name) {
                        assert_eq!(hex(body.as_bytes()), text(digest), "{name} of {row:?}");
                    }
                }
            }
            sentence if text(sentence) == "KeyError: 'capture.qnt'" => {
                refused += 1;
                assert_eq!(
                    texts(&case, &outside, read).unwrap_err().to_string(),
                    "join-coverage-preserve-stray: a reduction names capture.qnt, which is no source of its projection"
                );
            }
            sentence => {
                refused += 1;
                assert_eq!(
                    texts(&case, PROJECTIONS, read).unwrap_err().to_string(),
                    text(sentence),
                    "{row:?}"
                );
            }
        }
    }
    assert_eq!(refused, 8);
}

#[test]
fn a_module_name_is_literal_text_and_a_module_whose_braces_a_mutation_removes_refuses() {
    assert_eq!(
        module_text("module a.b {\n}\nmodule axb {\n  x\n}\n", "a.b").unwrap(),
        "module a.b {\n}\n"
    );
    assert_eq!(
        module_text("module axb {\n}\n", "a.b")
            .unwrap_err()
            .to_string(),
        "joins.qnt declares no module a.b"
    );
    for commented in [
        "/*\nmodule a {\n}\n*/\nmodule a {\n  x\n}\n",
        "/*\nmodule a {\n}\n*/\nmodule  a { \n  x\n}\n",
    ] {
        assert_eq!(
            module_text(commented, "a").unwrap_err().to_string(),
            "joins.qnt opens the module a more than once"
        );
    }
    // The header that the text is found by stands in a comment, with no live one or beside a live one of another form.
    for commented in [
        "/*\nmodule a {\n}\n*/\nmodule b {\n  x\n}\n",
        "/*\nmodule a {\n}\n*/\nmodule /* a */ a {\n  x\n}\n",
    ] {
        assert_eq!(
            module_text(commented, "a").unwrap_err().to_string(),
            "joins.qnt opens the module a in a comment alone"
        );
    }
    let case = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        mutations: vec![("}".into(), String::new())],
        ..declaration("join", "join-prefix-saturation-braces".into())
    })
    .unwrap();
    let made = |name: &str| {
        Ok(if name == "joins.qnt" {
            "module prefixSaturation {\n  const BOUND: int\n}\n".into()
        } else {
            String::new()
        })
    };
    assert_eq!(
        texts(&case, PROJECTIONS, made).unwrap_err().to_string(),
        "join-prefix-saturation-braces: the mutated module holds no closing brace"
    );
    let kept = Case::try_from(CaseFields {
        mutations: Vec::new(),
        ..case.fields().clone()
    })
    .unwrap();
    let texts = texts(&kept, PROJECTIONS, made).unwrap();
    assert_eq!(
        texts.last().unwrap(),
        &(
            "case.qnt".into(),
            "module joinCase {\n  pure val BOUND = 12\n}\n".into()
        )
    );
}

#[test]
fn every_declared_projection_runs_its_scheduler_after_its_prefix() {
    let cases = (FAMILY.module.cases)(None).unwrap();
    for row in PROJECTIONS {
        let bound: usize = row.bound.parse().unwrap();
        let step = if row.prefix.is_empty() {
            row.step
        } else {
            "component"
        };
        let base = format!("join-{}", row.name);
        let names = std::iter::once(format!("{base}-safety"))
            .chain(row.witnesses.iter().map(|w| format!("{base}-reach-{w}")))
            .chain(row.mutants.iter().map(|m| format!("{base}-mutant-{}", m.0)));
        for name in names {
            let case = cases.iter().find(|c| c.fields().name == name).unwrap();
            let f = case.fields();
            let argv = DISPATCH
                .command(
                    case,
                    OsStr::new("quint"),
                    Path::new("/evidence"),
                    Some(1),
                    None,
                )
                .unwrap();
            let at = argv.iter().position(|a| a == "--step").unwrap();
            assert_eq!(argv[at + 1], step, "{name}");
            let texts = DISPATCH.inputs(case, &source()).unwrap();
            let (file, text) = texts.last().unwrap();
            assert_eq!(file, "case.qnt");
            let opening: String = text.chars().take(80).collect();
            assert!(text.starts_with("module joinCase {\n"), "{name}: {opening}");
            assert!(text.ends_with(&format!("{}}}\n", f.extra)), "{name}");
            assert!(text.contains(&format!("  pure val BOUND = {bound}\n")));
            if row.prefix.is_empty() {
                assert!(!f.extra.contains("action component"), "{name}");
            } else {
                assert!(f.extra.contains("  action component = any {\n"), "{name}");
                for (at, action) in row.prefix.iter().enumerate() {
                    assert!(
                        f.extra
                            .contains(&format!("    all {{ turn == {at}, {action} }},\n"))
                    );
                }
                let len = row.prefix.len();
                assert!(
                    f.extra
                        .contains(&format!("    all {{ turn >= {len}, {} }},\n", row.step))
                );
            }
            if name.ends_with("-safety") {
                assert_eq!(
                    f.depth,
                    Some(Depth::from(crate::json::Integer::from(bound + 1)))
                );
                assert_eq!(f.after, None);
            } else {
                assert_eq!(f.depth, None);
                assert_eq!(f.after, Some((row.prefix.len() + 1).into()));
            }
        }
    }
}

#[test]
fn every_reduction_and_mutation_target_occurs_once_in_its_file() {
    let joins = read(&source(), "joins.qnt").unwrap();
    for row in PROJECTIONS {
        let module = module_text(&joins, row.module).unwrap();
        for &(file, old, _) in row.reductions {
            let text = first_module(file);
            assert_eq!(text.matches(old).count(), 1, "{} {old}", row.name);
        }
        for &(mutant, _, _, mutations) in row.mutants {
            for &(old, _) in mutations {
                assert_eq!(
                    module.matches(old).count(),
                    1,
                    "{} {mutant} {old}",
                    row.name
                );
            }
        }
    }
}

#[test]
fn the_floor_rule_is_the_prefix_models_shrink_condition() {
    let prefix = read(&source(), "prefix.qnt").unwrap();
    let joins = read(&source(), "joins.qnt").unwrap();
    assert!(prefix.contains("val newest = p.at + 1 >= known\n"));
    assert!(prefix.contains(
        "val shrink = newest and submitted.forall(q => q == p.id or succeeded.contains(q) or q < p.id)\n"
    ));
    assert!(joins.contains(concat!(
        "    p.at + 1 >= P::known and P::submitted.forall(q => q == p.id or P::succeeded.contains(q) ",
        "or q < p.id)\n"
    )));
}

const MADE: &str = "module other {\n  val target = 1\n  val absent = 0\n  const BOUND: int\n}\nmodule made {\n  const BOUND: int\n  val target = 1\n  val inner = { a: 1 }\n  const BOUND: int\n}\n";

fn made_rows() -> [Row; 2] {
    let first = Row {
        name: "a",
        module: "made",
        sources: &["one.qnt", "two.qnt"],
        reductions: &[("one.qnt", "x = 2", "x = 1")],
        ..PROJECTIONS[2]
    };
    let second = Row {
        name: "a-b",
        module: "other",
        ..PROJECTIONS[2]
    };
    [first, second]
}

fn made_read(name: &str) -> Result<String, Refusal> {
    Ok(match name {
        "joins.qnt" => MADE.into(),
        "one.qnt" => "val x = 2\n".into(),
        other => format!("// {other}\n"),
    })
}

fn made_case(name: &str, mutations: &[(&str, &str)]) -> Case {
    let mut f = declaration("join", name.into());
    f.invariant = Some("safety".into());
    f.settings.insert("BOUND".into(), "7".into());
    f.extra = "  val x = 1\n".into();
    f.mutations = mutations
        .iter()
        .map(|&(old, new)| (old.into(), new.into()))
        .collect();
    Case::try_from(f).unwrap()
}

#[test]
fn a_case_takes_the_first_row_its_name_opens_and_mutates_the_cut_module_ahead_of_its_header_and_bound()
 {
    let rows = made_rows();
    let overlapping = (
        "  const BOUND: int\n  val target = 1",
        "  const BOUND: int\n  val target = 2",
    );
    let case = made_case(
        "join-a-b-safety",
        &[overlapping, ("val target", "val goal")],
    );
    assert_eq!(
        texts(&case, &rows, made_read).unwrap(),
        [
            ("one.qnt".to_owned(), "val x = 1\n".to_owned()),
            ("two.qnt".to_owned(), "// two.qnt\n".to_owned()),
            (
                "case.qnt".to_owned(),
                "module joinCase {\n  pure val BOUND = 7\n  val goal = 2\n  val inner = { a: 1 }\n  const BOUND: int\n  val x = 1\n}\n"
                    .to_owned()
            ),
        ]
    );
    let refusal = |name: &str, mutations: &[(&str, &str)]| {
        texts(&made_case(name, mutations), &rows, made_read)
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        refusal("join-ax-safety", &[]),
        "join-ax-safety: names no projection"
    );
    let removed = ("val target = 1", "val t = 1");
    for mutations in [&[("val absent", "x")][..], &[removed, removed]] {
        assert_eq!(
            refusal("join-a-stray", mutations),
            "join-a-stray: mutation target is not unique"
        );
    }
    let twice = |name: &str| made_read(name).map(|text| text.repeat(2));
    assert_eq!(
        texts(&made_case("join-a-stray", &[]), &rows, twice)
            .unwrap_err()
            .to_string(),
        "join-a-stray: reduction target in one.qnt is not unique"
    );
    let absent = |name: &str| {
        made_read(name).map(|text| text.replace("module made {", "module elsewhere {"))
    };
    assert_eq!(
        texts(&made_case("join-a-stray", &[]), &rows, absent)
            .unwrap_err()
            .to_string(),
        "joins.qnt declares no module made"
    );
}

#[test]
fn every_row_names_two_or_more_distinct_sources_apart_from_the_joins_file_and_the_case_file() {
    for row in PROJECTIONS {
        let distinct: HashSet<_> = row.sources.iter().collect();
        assert!(row.sources.len() >= 2, "{}", row.name);
        assert_eq!(distinct.len(), row.sources.len(), "{}", row.name);
        for source in row.sources {
            assert!(!["joins.qnt", "case.qnt"].contains(source), "{}", row.name);
        }
    }
}

fn repeats(join: &[Case], others: &[Case]) -> Option<String> {
    join.iter()
        .filter(|case| !case.fields().mutations.is_empty())
        .find(|case| {
            others
                .iter()
                .any(|other| other.fields().mutations == case.fields().mutations)
        })
        .map(|case| case.fields().name.clone())
}

#[test]
fn no_join_mutant_repeats_a_mutant_of_another_family() {
    let cases = DISPATCH.cases(&source()).unwrap();
    let (join, others): (Vec<Case>, Vec<Case>) =
        cases.into_iter().partition(|c| c.fields().family == "join");
    let mutated = |cases: &[Case]| {
        cases
            .iter()
            .filter(|c| !c.fields().mutations.is_empty())
            .count()
    };
    assert_eq!(mutated(&join), 25);
    assert!(mutated(&others) > 0);
    assert_eq!(repeats(&join, &others), None);
    let twin = join
        .iter()
        .find(|c| !c.fields().mutations.is_empty())
        .unwrap();
    assert_eq!(
        repeats(&join, std::slice::from_ref(twin)),
        Some(twin.fields().name.clone())
    );
}

#[test]
fn the_registered_join_line_refuses_settings_as_the_dispatch_orders_and_a_tlc_recipe() {
    let stray = |f: CaseFields| {
        Case::try_from(CaseFields {
            name: "join-capture-suffix-stray".into(),
            ..f
        })
        .unwrap()
    };
    let mut unknown = declaration("join", String::new());
    unknown.invariant = Some("safety".into());
    unknown.settings.insert("BOUNDS".into(), "9".into());
    assert_eq!(
        DISPATCH
            .inputs(&stray(unknown), &source())
            .unwrap_err()
            .to_string(),
        "join-capture-suffix-stray: settings ['BOUNDS'] name no join constant"
    );
    let mut typecheck = declaration("join", String::new());
    typecheck.command = Command::Typecheck;
    typecheck.settings.insert("BOUND".into(), "9".into());
    assert_eq!(
        DISPATCH
            .inputs(&stray(typecheck), &source())
            .unwrap_err()
            .to_string(),
        "join-capture-suffix-stray: a typecheck applies no settings"
    );
    let mut replay = declaration("join", String::new());
    replay.command = Command::Replay;
    assert_eq!(
        DISPATCH
            .inputs(&stray(replay), &source())
            .unwrap_err()
            .to_string(),
        "join-capture-suffix-stray: names no replay of a projection"
    );
    let constants = DISPATCH
        .constants(&forms::typecheck("join").unwrap())
        .unwrap();
    assert_eq!(constants.entries(), &[("BOUND".into(), "12".into())]);
    for (invariant, temporal) in [
        (Some("safety"), None),
        (None, Some("live")),
        (Some(""), Some("live")),
    ] {
        let mut recipe = declaration("join", String::new());
        recipe.invariant = invariant.map(Into::into);
        recipe.temporal = temporal.map(Into::into);
        recipe.recipe = vec!["seal".into()];
        assert_eq!(
            DISPATCH
                .command(
                    &stray(recipe),
                    OsStr::new("quint"),
                    Path::new("/e"),
                    Some(1),
                    None
                )
                .unwrap_err()
                .to_string(),
            "join-capture-suffix-stray: the join command drops the case's recipe"
        );
    }
}

/// One lane replay of the family.
struct Replayed {
    case: &'static str,
    projection: &'static str,
    test: &'static str,
    fixtures: &'static str,
    /// The files that a trace pins, `joins.qnt` first.
    files: &'static [&'static str],
    /// The replayed witnesses in the traces' order, each with the steps of its recipe.
    witnessed: &'static [(&'static str, u64)],
}

const REPLAYED: [Replayed; 3] = [
    Replayed {
        case: "join-replay-capture-suffix",
        projection: "capture-suffix",
        test: "storage::join_replay_tests::generated_join_traces_replay",
        fixtures: "crates/kestrike/src/storage/join_replay_fixtures",
        files: &["joins.qnt", "capture.qnt", "suffix.qnt"],
        witnessed: &[
            ("witnessSavedExcluded", 18),
            ("witnessSavedKept", 16),
            ("witnessReuseAfterDurable", 25),
            ("witnessLostMidPass", 11),
            ("witnessRefusedInPass", 12),
        ],
    },
    Replayed {
        case: "join-replay-coverage-preserve",
        projection: "coverage-preserve",
        test: "net::takeover_history_tests::join_replay::generated_join_traces_replay",
        fixtures: "crates/kestrike/src/net/takeover_history_tests/join_replay_fixtures",
        files: &["joins.qnt", "coverage.qnt", "preserve.qnt"],
        witnessed: &[
            ("witnessAckedExcludedRetained", 18),
            ("witnessSuccessorRefusesAcked", 19),
            ("witnessFailedCasRetained", 17),
            ("witnessLostReplyExcluded", 18),
        ],
    },
    Replayed {
        case: "join-replay-pass-publication",
        projection: "pass-publication",
        test: "storage::join_replay_tests::pass::generated_pass_traces_replay",
        fixtures: "crates/kestrike/src/storage/join_pass_replay_fixtures",
        files: &["joins.qnt", "capture.qnt", "suffix.qnt", "prefix.qnt"],
        witnessed: &[
            ("witnessLostBeforeCommit", 19),
            ("witnessUnknownPublishRecovered", 22),
            ("witnessLostAfterCommit", 25),
            ("witnessAppliedBehindLoss", 22),
            ("witnessLostBeforeCommitPaired", 19),
        ],
    },
];

/// The family's replays, its last cases, each beside its row of [`REPLAYED`].
fn replays() -> Vec<(Case, &'static Replayed)> {
    let listed = (FAMILY.module.cases)(None).unwrap();
    let first = listed.len() - REPLAYED.len();
    let (searches, replays) = listed.split_at(first);
    let replay = |case: &Case| case.fields().command == Command::Replay;
    assert!(!searches.iter().any(replay));
    let fields = |row: &Replayed| CaseFields {
        command: Command::Replay,
        ..declaration("join", row.case.into())
    };
    let declared = replays.iter().map(|case| case.fields().clone());
    assert!(declared.eq(REPLAYED.iter().map(fields)));
    replays.iter().cloned().zip(&REPLAYED).collect()
}

#[test]
fn each_replay_names_its_test_and_hands_over_its_pinned_files_as_they_stand() {
    for (replay, row) in replays() {
        let argv = DISPATCH.command(&replay, OsStr::new("quint"), Path::new("/e"), None, None);
        assert_eq!(argv, Ok(forms::replay_argv(row.test)));
        let whole = |file: &str| std::fs::read_to_string(source().join(file)).unwrap();
        let wanted = row
            .files
            .iter()
            .map(|file| ((*file).to_owned(), whole(file)));
        let given = DISPATCH.inputs(&replay, &source()).unwrap();
        assert_eq!(given, wanted.collect::<Vec<_>>());
    }
}

/// The judge counts the steps of the traces of `joins.qnt`, since no model file carries the family's name.
#[test]
fn each_replay_declares_a_trace_for_each_witness_with_its_steps() {
    for (replay, row) in replays() {
        let steps = DISPATCH.replay_steps(&replay).unwrap().unwrap();
        let wanted = row.witnessed.iter();
        let wanted = wanted.map(|(_, steps)| crate::json::Integer::from(*steps));
        assert_eq!(steps, wanted.collect::<Vec<_>>());
        let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
        let held = (declared.directory(), declared.key());
        assert_eq!(held, (row.fixtures, "joins"));
        let names = declared.traces().iter().map(|trace| trace.name());
        let names: Vec<&str> = names.collect();
        assert!(
            names
                .iter()
                .eq(row.witnessed.iter().map(|(witness, _)| witness))
        );
        let (member, stated) = DISPATCH.stated(&replay).unwrap();
        assert_eq!(
            (member, stated.iter().count()),
            ("trace_bounds", names.len())
        );
        for (witness, steps) in row.witnessed {
            let own = crate::json::line_sorted(stated.get(witness).unwrap());
            assert_eq!(own, format!(r#"{{"BOUND": {steps}}}"#), "{witness}");
        }
        let of = PROJECTIONS.iter().find(|of| of.name == row.projection);
        assert!(
            names
                .iter()
                .map(|name| name.strip_suffix("Paired").unwrap_or(name))
                .all(|witness| of.unwrap().witnesses.contains(&witness))
        );
    }
}

#[test]
fn each_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    for (replay, row) in replays() {
        let first = (row.witnessed[0].0, "joins", "joins.qnt");
        bound(&replay, first, row.files);
    }
}

/// A trace pins the whole of `joins.qnt` and of each source: a line behind the last module of any of them, which no
/// case text of the projection holds, refuses the replay. After the digest check, the replay opens the files again
/// to copy them. With the checkout unchanged, it hands over the pinned bytes, including a carriage return. The judge
/// rereads the inputs and refuses a recorded digest or retained copy that differs from what it reads. The reads are not
/// an atomic snapshot.
#[test]
fn a_change_of_any_pinned_file_refuses_the_replay() {
    use crate::quint_check::sweep_tests::staged;

    for (replay, row) in replays() {
        let root = Scratch::new("join-pins");
        let (quint, fixtures) = (root.0.join("quint"), root.0.join(row.fixtures));
        std::fs::create_dir(&quint).unwrap();
        std::fs::create_dir_all(&fixtures).unwrap();
        let committed = source().parent().unwrap().join(row.fixtures);
        for (witness, _) in row.witnessed {
            staged(&committed, format!("{witness}.itf.json"), &fixtures).unwrap();
        }
        for &file in row.files {
            staged(&source(), file, &quint).unwrap();
        }
        assert_eq!(
            DISPATCH.inputs(&replay, &quint).unwrap().len(),
            row.files.len()
        );
        let first = row.witnessed[0].0;
        for &file in row.files {
            let kept = std::fs::read_to_string(quint.join(file)).unwrap();
            let changed = format!("{kept}// one line more\r\n");
            std::fs::write(quint.join(file), &changed).unwrap();
            let handed = (FAMILY.inputs)(&replay, &quint).unwrap();
            assert!(handed.contains(&(file.to_owned(), changed)), "{file}");
            let refused = DISPATCH.inputs(&replay, &quint).unwrap_err().to_string();
            let drifted = format!("{first}: fixture model, recipe or bounds drifted");
            assert_eq!(refused, drifted, "{file}");
            std::fs::write(quint.join(file), kept).unwrap();
        }
    }
}
