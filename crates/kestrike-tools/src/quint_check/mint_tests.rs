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
