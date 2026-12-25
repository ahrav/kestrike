//! Cases of `instance` beside `prune`: a case's text is the prune of its whole mutated text, whichever items
//! its mutations edit and whatever an edit changes outside its item.

use std::path::Path;

use super::reduce::{Names, entries, instance, model, prune};
use crate::quint_check::forms::mutated;
use crate::quint_check::{Case, CaseFields, Command, DISPATCH, Refusal};

/// `whole` is `instance` as its text states it, each prune a read of the whole mutated text.
fn whole(
    case: &Case,
    original: &str,
    own_init: Option<&str>,
    names: Names,
) -> Result<String, Refusal> {
    let f = case.fields();
    let text = mutated(&f.name, original.to_owned(), &f.mutations)?;
    if matches!(f.command, Command::Typecheck | Command::Replay) {
        return Ok(text);
    }
    let keep = entries(case, own_init);
    let text = prune(&text, &keep, &f.name, names)?;
    for at in 0..f.mutations.len() {
        let others = f.mutations.iter().take(at).chain(&f.mutations[at + 1..]);
        let left_out = mutated(&f.name, original.to_owned(), others);
        let needed = format!(
            "{}: mutation {} cannot be left out: a later mutation needs it",
            f.name,
            at + 1
        );
        if prune(
            &left_out.map_err(|_| Refusal(needed))?,
            &keep,
            &f.name,
            names,
        )? == text
        {
            let same = format!(
                "{}: mutation {} changes no item of the case's instance",
                f.name,
                at + 1
            );
            return Err(Refusal(same));
        }
    }
    Ok(text)
}

/// A case of the invariant `safety` that applies `mutations` to its model.
fn stray(mutations: &[(&str, &str)]) -> Case {
    let mut f = CaseFields::new("stray");
    f.family = "tenure".into();
    f.invariant = Some("safety".into());
    f.mutations = mutations
        .iter()
        .map(|&(old, new)| (old.into(), new.into()))
        .collect();
    Case::try_from(f).unwrap()
}

const MODEL: &str = "module stray {\n  const N: int\n  pure def used(x: int): int = x + 1\n  pure def unused(x: int): int = x + 2\n  \
                     pure def spare(x: int): int = {\n    /* a comment\n       of two lines */\n    x + 3\n  }\n  \
                     /// The property.\n  val safety = used(1) > 0\n  action init = true\n  action step = {\n    used(2) > 0\n  }\n}\n";

#[test]
fn an_edit_inside_one_item_changes_what_the_case_reaches() {
    let reaches = [("used(1) > 0", "unused(1) > 0")];
    let found = instance(&stray(&reaches), MODEL, None, Names::TypesApart).unwrap();
    let kept = MODEL
        .replace("used(1) > 0", "unused(1) > 0")
        .replace("  pure def spare(x: int): int = {\n    /* a comment\n       of two lines */\n    x + 3\n  }\n", "");
    assert_eq!(found, kept);
    let rows: [&[(&str, &str)]; 6] = [
        &reaches,
        &[("    used(2) > 0", "    used(2) > 0\n    // and a line more")],
        &[("of two lines", "of two lines, unused(0)")],
        &[("x + 3", "unused(x) + 3"), ("used(1) > 0", "spare(1) > 0")],
        &[
            ("used(1) > 0", "spare(1) > 0"),
            ("= true\n  action step", "= spare(0) > 0\n  action step"),
        ],
        &[("x + 2", "x + 4")],
    ];
    for row in rows {
        let case = stray(row);
        assert_eq!(
            instance(&case, MODEL, None, Names::TypesApart),
            whole(&case, MODEL, None, Names::TypesApart),
            "{row:?}"
        );
    }
    let unreached = instance(
        &stray(&[("x + 2", "x + 4")]),
        MODEL,
        None,
        Names::TypesApart,
    );
    let same = "stray: mutation 1 changes no item of the case's instance";
    assert_eq!(unreached.unwrap_err().to_string(), same);
}

#[test]
fn an_edit_that_changes_the_text_outside_its_item_is_read_from_the_whole_text() {
    let instanced = |model: &str, old: &str, new: &str| {
        let case = stray(&[(old, new)]);
        let found = instance(&case, model, None, Names::TypesApart);
        assert_eq!(
            found,
            whole(&case, model, None, Names::TypesApart),
            "{old:?}"
        );
        found.map_err(|refusal| refusal.to_string())
    };
    // The doc comment's line was the first of the item `safety`; blank, it is the last line of
    // `unused`, which the case does not reach.
    let blank = instanced(MODEL, "  /// The property.", "");
    let spare = "  pure def spare(x: int): int = {\n    /* a comment\n       of two lines */\n    x + 3\n  }\n";
    let kept = MODEL
        .replace("  pure def unused(x: int): int = x + 2\n", "")
        .replace(spare, "")
        .replace("  /// The property.\n", "");
    assert_eq!(blank, Ok(kept));
    // The item `used` takes another name, so `safety` and `step` name no item.
    let renamed = instanced(MODEL, "pure def used(", "pure def other(");
    let kept = MODEL
        .replace("  pure def used(x: int): int = x + 1\n", "")
        .replace("  pure def unused(x: int): int = x + 2\n", "")
        .replace(spare, "");
    assert_eq!(renamed, Ok(kept));
    // The second line opens an item of its own, which the case does not reach.
    let opened = instanced(MODEL, "used(1) > 0", "used(1) > 0\n  val more = unused(1)");
    let same = "stray: mutation 1 changes no item of the case's instance";
    assert_eq!(opened, Err(same.to_owned()));
    // The second line opens another item of the first's kind and name.
    let twice = instanced(
        MODEL,
        "used(1) > 0",
        "used(1) > 0\n  val safety = used(2) > 1",
    );
    let defined = "stray: the model defines ['safety'] more than once";
    assert_eq!(twice, Err(defined.to_owned()));
    // A string or a comment that the edit opens runs into the items behind it.
    let quoted = instanced(MODEL, "x + 1", "x + 1 \"");
    let open = "stray: the model holds a string or a block comment that has no end: '  pure def used(x: int): int = x + 1 \"'";
    assert_eq!(quoted, Err(open.to_owned()));
    let runs = instanced(MODEL, "x + 2", "x + 2 /*");
    let continues = "stray: the model holds a string or a block comment that continues onto a line not indented past two \
                     spaces: '  pure def spare(x: int): int = {'";
    assert_eq!(runs, Err(continues.to_owned()));
    let brace = instanced(MODEL, "action step = {", "action step = {{");
    assert_eq!(
        brace,
        Err("stray: the model holds an item that ends with a brace open: 'step'".to_owned())
    );
    // Behind an open parenthesis a line may hold a second declaration; the edit closes it.
    let nested = "module stray {\n  pure def used(x: int): int = (x + 1\n  val safety = used(1) + val\n  action init = \
                  true\n  action step = true\n}\n";
    assert_eq!(
        instanced(nested, "x + 1", "x + 2"),
        Ok(nested.replace("x + 1", "x + 2"))
    );
    let closed = instanced(nested, "(x + 1", "(x + 1)");
    let second = "stray: the model holds a second declaration on an item's line: '  val safety = used(1) + val'";
    assert_eq!(closed, Err(second.to_owned()));
    for (old, new) in [
        ("module stray {", "module other {"),
        ("pure def unused", "def unused"),
        ("int = x + 1\n  pure", "int = x + 5\n  pure"),
        ("  action init = true\n", ""),
        ("\n}\n", "\n"),
    ] {
        let _ = instanced(MODEL, old, new);
    }
}

#[test]
fn a_case_of_each_count_of_mutations_gets_the_prune_of_its_whole_text_of_the_tree_s_model() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let cases = DISPATCH.cases(&source).unwrap();
    let rules = [
        ("standbys", None, Names::Shared),
        ("tenure", Some("action caseInit"), Names::TypesApart),
    ];
    for (family, own_init, names) in rules {
        let original = model(&source, &format!("{family}.qnt")).unwrap();
        let mut counts = Vec::new();
        for case in cases.iter().filter(|case| case.fields().family == family) {
            let f = case.fields();
            if counts.contains(&f.mutations.len())
                || matches!(f.command, Command::Typecheck | Command::Replay)
            {
                continue;
            }
            counts.push(f.mutations.len());
            let found = instance(case, &original, own_init, names);
            assert_eq!(found, whole(case, &original, own_init, names), "{}", f.name);
        }
        assert!(
            counts.contains(&0) && counts.contains(&2),
            "{family}: {counts:?}"
        );
    }
}
