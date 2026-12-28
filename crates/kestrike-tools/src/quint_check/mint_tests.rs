//! `mint_recorded.json` records the mint family's cases from its Python module and, for each case, its
//! argv and each input text's file name and SHA-256 digest.
//! Each `strays` row stores a mutant row outside its form and the refusal it gets.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::super::case_tests::{array, fields, object, text};
use super::super::forms_tests::{probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::{self, control};
use super::super::{Command, DISPATCH, Dispatch};
use super::*;
use crate::json::Value;
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("mint_recorded.json");

fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, member).unwrap()
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn model() -> String {
    crate::text::newlines(include_str!("../../../../quint/mint.qnt").into())
}

fn generated() -> Vec<Case> {
    let cases: Vec<_> = DISPATCH
        .cases(&source())
        .unwrap()
        .into_iter()
        .filter(|c| c.fields().family == "mint")
        .collect();
    assert_eq!(cases, cases_with(Some(&model()), MUTANTS).unwrap());
    cases
}

fn named(name: &str) -> Case {
    let found = generated().into_iter().find(|c| c.fields().name == name);
    found.unwrap_or_else(|| panic!("the mint family lists {name}"))
}

fn mint_dispatch() -> Dispatch {
    let entry = DISPATCH.0.iter().find(|(name, _)| *name == "mint").unwrap();
    Dispatch(std::slice::from_ref(entry))
}

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, "mint", 41);
}

const ADDED: &str = "mint-mutant-write-skips-a-version-at-the-write";
const FREE: &str = "mint-mutant-write-skips-a-version";
const DIRECTED: &str = "mint-mutant-write-moves-the-binding";

#[test]
fn the_added_directed_skip_holds_the_recorded_search_of_one_case_and_mutation_of_another() {
    let recorded = |member: &str, name: &str| {
        let found = rows(member)
            .into_iter()
            .find(|row| text(object(row).get("name").unwrap()) == name);
        found.unwrap_or_else(|| panic!("{member} records {name}"))
    };
    assert!(
        rows("cases")
            .iter()
            .all(|row| text(object(row).get("name").unwrap()) != ADDED)
    );
    let mut wanted = fields(&recorded("cases", DIRECTED));
    wanted.name = ADDED.into();
    wanted.mutations = fields(&recorded("cases", FREE)).mutations;
    let case = named(ADDED);
    assert_eq!(case.fields(), &wanted);

    let input = recorded("inputs", DIRECTED);
    let argv: Vec<OsString> = array(object(&input).get("argv").unwrap())
        .iter()
        .map(|word| text(word).into())
        .collect();
    let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
    assert_eq!(
        DISPATCH.command(&case, quint, directory, Some(9999), None),
        Ok(argv)
    );

    let digest = |name: &str, file: &str| {
        let input = recorded("inputs", name);
        let found =
            array(object(&input).get("texts").unwrap())
                .iter()
                .find_map(|pair| match array(pair) {
                    [named, digest] if text(named) == file => Some(text(digest).to_owned()),
                    _ => None,
                });
        (
            file.to_owned(),
            found.unwrap_or_else(|| panic!("{name} records {file}")),
        )
    };
    let texts = [digest(FREE, "mint.qnt"), digest(DIRECTED, "case.qnt")];
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    let (_, model) = blobs
        .iter()
        .find(|(path, _)| path == "quint/mint.qnt")
        .unwrap();
    let same = recorded_tests::other_blob(&source().join("mint.qnt"), model).is_none();
    assert_eq!(
        recorded_tests::row_holds(&case, &texts, &source(), "mint.qnt", same),
        Ok(())
    );
}

/// Rows follow the order of `added_cases.json`. Each row lists a case name, its invariant, `after` for
/// a free search or `None` for a directed run, and the SHA-256 digests of `mint.qnt` and `case.qnt`.
#[rustfmt::skip]
const ADDED_ROWS: [(&str, &str, Option<u64>, &str, &str); 12] = [
    ("mint-mutant-sender-adopts-the-committed-value", "MintAfterBump", Some(6),
     "1628a965abc9cd1cc6b1937cd0afdf2c5df77f6fefeaced6ccf3d19080075478",
     "dcfcf5685b047b76836383668868f59e915d47e4f32a7f996a3cf086ab0fc0ef"),
    ("mint-mutant-acknowledgment-names-the-next-value", "MintAfterBump", Some(6),
     "430041d33d999d6905cc66745a2cc39d35c325a1ffead7fc6bb1ee0028840fad",
     "dcfcf5685b047b76836383668868f59e915d47e4f32a7f996a3cf086ab0fc0ef"),
    ("mint-mutant-write-replaces-the-initial-value", "InDomain", None,
     "70c83454ef38dfe35d292f81821231486736d8ba55323bc634b13c498c425e0c",
     "2347e995bafe6ec1f60b5e1a6c57a7841e5e1979cff32853dd143bd290b37eb4"),
    ("mint-mutant-issue-skips-a-value", "InDomain", None,
     "5516252f0d67f993ce66b90e9fe55ece7b988e268a5a4d03813435a1d621d47c",
     "86d04db64b09eb93e6ff6b274cdc1ec847304c1e26804bc19463927ab8e4f409"),
    ("mint-mutant-write-keeps-the-version", "InDomain", Some(1),
     "6381b2b014ee345ccffe7100773bac3c9cdc291d95d73b054e5d4489d435e7a5",
     "dcfcf5685b047b76836383668868f59e915d47e4f32a7f996a3cf086ab0fc0ef"),
    ("mint-mutant-write-clears-the-binding", "InDomain", None,
     "9346841b56e96d297b700ce5f1d5a948c062fd93a5475d560e4e1aede27365ac",
     "2347e995bafe6ec1f60b5e1a6c57a7841e5e1979cff32853dd143bd290b37eb4"),
    ("mint-mutant-write-binds-the-slot-nobody-numbers", "InDomain", None,
     "f53189c68249a83d561165d798ff89e60b9a7dfb8ba9ada82372665d5e80eebf",
     "b2ff03c615818b244cbc4656cd368e971ee1a276a48216cadde7c40081c6b65e"),
    ("mint-mutant-mint-under-the-earlier-session", "InDomain", None,
     "fb7a50f449545aa142aed245b157c74facc5adef30a086d710d7bb6d99f89a9d",
     "2f8bc3fd6bff8e3e129eead63659de4ffbae0cfafcb876a8438cb62709fdfba2"),
    ("mint-mutant-crossing-under-the-earlier-session", "InDomain", None,
     "7e84d9c0bc7e6987507df1cea46061f99440ebaabcf6200341635f3a909e83fd",
     "98e6e223b3ea35df3bef8c968b7d322ca0e90818cd5624a87013a6484f6a9656"),
    ("mint-mutant-crossing-under-another-slots-session", "CrossBehindMint", None,
     "1f9c9e8b6a609977fe0e09608509750354e2e3f1ac6b3868b06493328063bd01",
     "cc670062b00d5217b88452f98fde7a241dffbf4e7c80667d1bf670b41c7edd96"),
    ("mint-mutant-fresh-bumps-commit-behind-the-write", "NoEpochReuse", None,
     "7e89725666417e8d293cfd6e699fa1a13054e7fb0d9172bd17202e8522ec8f3d",
     "2a76c7552efaa8b2f65aca4e90aac7b349a989116cb72076012dd3e6dea46b9f"),
    ("mint-mutant-restart-bumps-commit-behind-the-write", "NoEpochReuse", None,
     "7e89725666417e8d293cfd6e699fa1a13054e7fb0d9172bd17202e8522ec8f3d",
     "2f3fa5d41f8cac483653c502baab0107b91d2c7a0e6624e5e21572b88626092e"),
];

/// The `case.qnt` digest covers a directed run's initial record and recipe. The `mint.qnt` digest covers
/// the mutated line. The test compares that digest only when `quint/mint.qnt` matches the recorded blob.
#[test]
fn each_added_case_takes_a_recorded_argv_under_its_invariant_and_renders_the_texts_of_its_row() {
    let listed: Vec<&str> = super::super::names_tests::ADDED
        .iter()
        .filter(|case| case.family == "mint")
        .map(|case| case.name.as_str())
        .collect();
    let rowed: Vec<&str> = [ADDED]
        .into_iter()
        .chain(ADDED_ROWS.iter().map(|row| row.0))
        .collect();
    assert_eq!(listed, rowed);
    let inputs = rows("inputs");
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    let (_, blob) = blobs
        .iter()
        .find(|(path, _)| path == "quint/mint.qnt")
        .unwrap();
    let same = recorded_tests::other_blob(&source().join("mint.qnt"), blob).is_none();
    for (name, invariant, after, model, instance) in ADDED_ROWS {
        let like = if after.is_some() { FREE } else { DIRECTED };
        let row = inputs
            .iter()
            .find(|row| text(object(row).get("name").unwrap()) == like)
            .unwrap();
        let argv: Vec<OsString> = array(object(row).get("argv").unwrap())
            .iter()
            .map(|word| match text(word) {
                "InDomain" => invariant.into(),
                word => word.into(),
            })
            .collect();
        let case = named(name);
        let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
        assert_eq!(
            DISPATCH.command(&case, quint, directory, Some(9999), None),
            Ok(argv),
            "{name}"
        );
        let f = case.fields();
        assert_eq!(f.expected, Expected::Violation, "{name}");
        assert_eq!(f.after, after.map(Integer::from), "{name}");
        let texts = [("mint.qnt", model), ("case.qnt", instance)]
            .map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        let held = recorded_tests::row_holds(&case, &texts, &source(), "mint.qnt", same);
        assert_eq!(held, Ok(()), "{name}");
    }
}

#[test]
fn each_argv_takes_the_given_executable_directory_and_port() {
    probe_unbound_argv(DOCUMENT, "mint");
}

#[test]
fn a_reached_run_trace_holds_the_whole_recipe_and_a_witness_trace_stays_inside_the_bound() {
    let cases = generated();
    let named = |name: &str| {
        cases
            .iter()
            .find(|c| c.fields().name == name)
            .unwrap()
            .fields()
    };
    for run in RUNS {
        let reached = named(&format!("{}-reached", run.name));
        let states = Integer::from(run.recipe.len() + 1);
        assert_eq!(reached.trace.as_ref(), Some(&states), "{}", run.name);
        assert_eq!(reached.recipe, run.recipe, "{}", run.name);
        assert_eq!(named(run.name).trace, None);
    }
    let witnesses: Vec<_> = forms::witnesses(&model()).map(str::to_owned).collect();
    for witness in witnesses {
        let reach = cases
            .iter()
            .find(|c| c.fields().name == format!("mint-reach-{witness}"))
            .unwrap();
        assert_eq!(reach.fields().after, Some(Integer::from(1u64)));
        assert!(reach.fields().settings.entries().is_empty());
        let bound = DISPATCH.constants(reach).unwrap();
        assert_eq!(bound.entries()[0], ("BOUND".into(), "28".into()));
    }
}

enum Form<'a> {
    Free(u64),
    Directed(Vec<&'a str>, u64),
}

fn count(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Integer(n) => n.to_string().parse().ok(),
        _ => None,
    }
}

fn form(row: &Value) -> Option<(&str, (&str, &str), Form<'_>)> {
    let row = object(row);
    let mut keys: Vec<_> = row.iter().map(|(k, _)| k.to_str().unwrap()).collect();
    keys.sort_unstable();
    let [old, new] = array(row.get("mutation")?) else {
        return None;
    };
    let mutation = (text(old), text(new));
    let invariant = text(row.get("invariant")?);
    let form = match keys[..] {
        ["after", "invariant", "mutation"] => Form::Free(count(row.get("after"))?),
        ["invariant", "mutation", "recipe", "start"] => {
            let Value::Array(recipe) = row.get("recipe")? else {
                return None;
            };
            let recipe = recipe
                .iter()
                .map(|v| match v {
                    Value::String(t) => t.to_str(),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Form::Directed(recipe, count(row.get("start"))?)
        }
        _ => return None,
    };
    Some((invariant, mutation, form))
}

fn with_stray(stray: Mutant<'_>) -> Result<Vec<Case>, Refusal> {
    let mut rows = MUTANTS.to_vec();
    rows.push(stray);
    cases_with(Some(&model()), &rows)
}

fn stray<'a>(invariant: &'a str, mutation: (&'a str, &'a str), search: Search<'a>) -> Mutant<'a> {
    Mutant {
        name: "mint-mutant-stray",
        invariant,
        mutation,
        search,
    }
}

#[test]
fn a_mutant_row_outside_its_form_refuses_by_name() {
    let rows = rows("strays");
    assert_eq!(rows.len(), 12);
    let mut untyped = 0;
    for row in &rows {
        let script = text(object(row).get("result").unwrap());
        assert!(script.starts_with("mint-mutant-stray: "), "{row:?}");
        let Some((invariant, mutation, form)) = form(object(row).get("row").unwrap()) else {
            untyped += 1;
            continue;
        };
        let search = match &form {
            Form::Free(after) => Search::Free { after: *after },
            Form::Directed(recipe, start) => Search::Directed {
                recipe,
                start: *start,
            },
        };
        let refusal = with_stray(stray(invariant, mutation, search)).unwrap_err();
        assert_eq!(refusal.to_string(), script, "{row:?}");
    }
    assert_eq!(untyped, 8);
    let empty: [&[&str]; 3] = [&[""], &["write", ""], &["", "write"]];
    for recipe in empty {
        let reason = with_stray(stray(
            "InDomain",
            BINDS,
            Search::Directed { recipe, start: 1 },
        ))
        .unwrap_err()
        .to_string();
        assert_eq!(
            reason,
            text(object(&rows[0]).get("result").unwrap()),
            "{recipe:?}"
        );
    }
    for search in [
        Search::Free { after: 1 },
        Search::Free { after: 28 },
        Search::Directed {
            recipe: &["write"],
            start: 0,
        },
        Search::Directed {
            recipe: &["write"],
            start: 1,
        },
    ] {
        let cases = with_stray(stray("InDomain", BINDS, search)).unwrap();
        assert_eq!(cases.len(), generated().len() + 1);
        assert_eq!(cases.last().unwrap().fields().name, "mint-mutant-stray");
    }
}

#[test]
fn the_model_copy_takes_each_mutation_target_once_and_reads_strict_utf8() {
    let root = Scratch::new("mint-inputs");
    let last = MUTANTS.last().unwrap().name;
    let mut f = named(last).fields().clone();
    f.mutations = vec![("X".into(), "Y".into())];
    let case = Case::try_from(f).unwrap();
    let missing = DISPATCH.inputs(&case, &root.0).unwrap_err().to_string();
    assert!(
        missing.starts_with(&format!("{}: ", root.0.join("mint.qnt").display())),
        "{missing}"
    );
    let refused = format!("{}: mutation target is not unique", case.fields().name);
    for (model, copy) in [
        ("a\r\nX\rb", Some("a\nY\nb")),
        ("a b", None),
        ("X and X", None),
    ] {
        std::fs::write(root.0.join("mint.qnt"), model).unwrap();
        let result = DISPATCH.inputs(&case, &root.0);
        match copy {
            Some(copy) => assert_eq!(result.unwrap()[0], ("mint.qnt".into(), copy.into())),
            None => assert_eq!(result.unwrap_err().to_string(), refused),
        }
    }
    let mut spanning = case.fields().clone();
    spanning.mutations = vec![("X\nb".into(), "Z\rW".into())];
    let spanning = Case::try_from(spanning).unwrap();
    std::fs::write(root.0.join("mint.qnt"), "a\r\nX\r\nb").unwrap();
    let copy = DISPATCH.inputs(&spanning, &root.0).unwrap();
    assert_eq!(copy[0], ("mint.qnt".into(), "a\nZ\rW".into()));
    std::fs::write(root.0.join("mint.qnt"), b"X\xff").unwrap();
    let invalid = DISPATCH.inputs(&case, &root.0).unwrap_err().to_string();
    let path = root.0.join("mint.qnt");
    let error = std::fs::read_to_string(&path).unwrap_err();
    assert_eq!(invalid, format!("{}: {error}", path.display()));
    assert_eq!(
        mint_dispatch().cases(&root.0).unwrap_err().to_string(),
        invalid
    );
    std::fs::remove_file(root.0.join("mint.qnt")).unwrap();
    let entry = mint_dispatch().cases(&root.0).unwrap_err().to_string();
    assert!(
        entry.starts_with(&format!("{}: ", root.0.join("mint.qnt").display())),
        "{entry}"
    );
    assert_eq!(
        cases_with(None, MUTANTS).unwrap_err().to_string(),
        "mint: the cases read the witnesses of mint.qnt"
    );
}

#[test]
fn a_verify_argv_requires_the_cases_invariant() {
    let mut f = named("mint-safety").fields().clone();
    f.command = Command::Simulate;
    let quint = OsStr::new("quint");
    let dir = Path::new("/evidence");
    let named = Case::try_from(f.clone()).unwrap();
    assert!(DISPATCH.command(&named, quint, dir, None, None).is_ok());
    f.invariant = None;
    f.temporal = Some("live".into());
    let case = Case::try_from(f).unwrap();
    assert_eq!(
        DISPATCH
            .command(&case, quint, dir, None, None)
            .unwrap_err()
            .to_string(),
        "mint-safety: the mint command needs an invariant"
    );
}

const MADE: &str = concat!(
    "  val witnessB = 1\n",
    "  val witnessA = 2\n",
    "   val witnessC = 3\n",
    "  // val witnessD = 4\n",
    "  val witness = 5\n",
    "  val witnessE: bool = 6\n",
    "  val witnessF= 7\n",
    "  val witness\u{08be} = 8\n",
    "  val witness\u{1e290} = 9\n",
    "  val witness\u{0663}x = 10\n",
    "val witnessG = 11\n",
);

fn reach_names(cases: &[Case]) -> Vec<&str> {
    cases
        .iter()
        .map(|c| c.fields().name.as_str())
        .filter(|name| name.starts_with("mint-reach-"))
        .collect()
}

#[test]
fn the_witnesses_are_the_model_lines_of_the_pattern_in_file_order() {
    let want = [
        "mint-reach-witnessB",
        "mint-reach-witnessA",
        "mint-reach-witness\u{08be}",
        "mint-reach-witness\u{0663}x",
    ];
    let made = cases_with(Some(MADE), MUTANTS).unwrap();
    assert_eq!(reach_names(&made), want);
    let root = Scratch::new("mint-witnesses");
    std::fs::write(root.0.join("mint.qnt"), MADE).unwrap();
    let listed = mint_dispatch().cases(&root.0).unwrap();
    assert_eq!(listed, made);
}

#[test]
fn a_replay_of_a_mint_case_takes_the_input_texts_of_its_tlc_twin() {
    probe_unbound_replay("mint");
}
