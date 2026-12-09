use super::*;
use crate::quint_check::{CaseFields, Command};

/// `listed` builds a listed case of `name` and `family` with each other member at its default.
fn listed(name: &str, family: &str) -> Value {
    let mut case = Object::new();
    for (field, _) in FIELDS {
        let value = match field {
            "name" => Value::String(name.into()),
            "family" => Value::String(family.into()),
            "command" => Value::String("tlc".into()),
            "expected" => Value::String("ok".into()),
            "extra" => Value::String("".into()),
            "lasso" => Value::Bool(false),
            "settings" | "inputs" => Value::Object(Object::new()),
            "recipe" | "mutations" => Value::Array(Vec::new()),
            _ => Value::Null,
        };
        case.insert(field, value);
    }
    Value::Object(case)
}

fn names(cases: &[Value]) -> Vec<&str> {
    cases
        .iter()
        .map(|case| match case {
            Value::Object(members) => text_of(members, "name"),
            _ => panic!("a listed case is an object"),
        })
        .collect()
}

fn with(case: Value, field: &str, value: Value) -> Value {
    let Value::Object(mut members) = case else {
        panic!("a listed case is an object");
    };
    *members.get_mut(field).expect("the member stands") = value;
    Value::Object(members)
}

#[test]
fn an_empty_run_table_lists_every_script_case_in_its_order() {
    let script = vec![
        listed("a", "session"),
        listed("b", "route"),
        listed("c", "detect"),
        listed("d", "tenure"),
    ];
    let merged = merged(script.clone(), Vec::new(), &[]).expect("the script's order holds");
    assert_eq!(merged, script);
}

#[test]
fn a_registered_familys_library_cases_replace_its_script_cases_at_its_group() {
    let script = vec![
        listed("a", "session"),
        listed("b", "detect"),
        listed("c", "route"),
        listed("d", "tenure"),
    ];
    let library = vec![listed("x", "detect"), listed("y", "route")];
    let merged = merged(script, library, &["detect", "route"]).expect("both orders hold");
    assert_eq!(names(&merged), ["a", "x", "y", "d"]);
}

#[test]
fn library_cases_take_their_group_where_the_script_lists_none_of_their_family() {
    let script = vec![listed("a", "session"), listed("d", "tenure")];
    let library = vec![listed("x", "detect"), listed("z", "overlap")];
    let merged = merged(script, library, &["detect", "overlap"]).expect("both orders hold");
    assert_eq!(names(&merged), ["a", "x", "d", "z"]);
}

#[test]
fn library_cases_precede_the_script_cases_of_their_group() {
    let script = vec![listed("b", "route")];
    let library = vec![listed("x", "detect")];
    let merged = merged(script, library, &["detect"]).expect("both orders hold");
    assert_eq!(names(&merged), ["x", "b"]);
}

#[test]
fn a_case_behind_a_later_group_is_refused() {
    let script = vec![listed("d", "tenure"), listed("a", "session")];
    let refusal = merged(script, Vec::new(), &[]).expect_err("session precedes tenure");
    assert_eq!(
        refusal,
        "the case \"a\" of the family session comes behind a later group of the runner's order"
    );
}

#[test]
fn a_family_of_no_group_is_refused() {
    let refusal = merged(vec![listed("a", "nowhere")], Vec::new(), &[]).expect_err("no group");
    assert_eq!(
        refusal,
        "the case \"a\" names the family \"nowhere\", which no group of the runner's order holds"
    );
}

#[test]
fn a_library_case_of_an_unregistered_family_is_refused() {
    let refusal = merged(Vec::new(), vec![listed("x", "detect")], &["route"])
        .expect_err("detect is not registered");
    assert_eq!(
        refusal,
        "the library lists a case of the family detect, which the run table leaves out"
    );
}

#[test]
fn a_case_of_every_member_in_its_kind_passes_the_check() {
    let case = with(listed("a", "tenure"), "settings", {
        let mut settings = Object::new();
        settings.insert("BOUND", Value::String("4".into()));
        Value::Object(settings)
    });
    let case = with(
        case,
        "recipe",
        Value::Array(vec![Value::String("seal".into())]),
    );
    let pair = Value::Array(vec![
        Value::String("old".into()),
        Value::String("new".into()),
    ]);
    let case = with(case, "mutations", Value::Array(vec![pair]));
    let case = with(case, "trace", Value::Integer(Integer::from(5u64)));
    let case = with(case, "step", Value::String("step".into()));
    assert_eq!(checked(case.clone()), Ok(case));
}

#[test]
fn a_case_of_other_members_or_another_order_is_refused() {
    let fields = FIELDS.map(|(field, _)| field).join(", ");
    let other = format!("the case \"a\" holds other members than {fields}, in that order");
    let Value::Object(members) = listed("a", "session") else {
        panic!("a listed case is an object");
    };
    let mut short = members.clone();
    short.remove("deadline");
    assert_eq!(checked(Value::Object(short)), Err(other.clone()));
    let mut long = members.clone();
    long.insert("sources", Value::Null);
    assert_eq!(checked(Value::Object(long)), Err(other.clone()));
    let mut turned = Object::new();
    let mut items: Vec<_> = members.into_members().collect();
    items.swap(3, 4);
    for (key, value) in items {
        turned.insert(key, value);
    }
    assert_eq!(checked(Value::Object(turned)), Err(other));
    assert_eq!(
        checked(Value::Array(Vec::new())),
        Err("a listed case is no object".to_owned())
    );
}

#[test]
fn a_member_of_another_kind_is_refused() {
    let text = |text: &str| Value::String(text.into());
    let three = Value::Array(vec![text("a"), text("b"), text("c")]);
    let mut table = Object::new();
    table.insert("BOUND", Value::Integer(Integer::from(4u64)));
    for (field, value) in [
        ("name", Value::Null),
        ("command", Value::Null),
        ("settings", Value::Object(table)),
        ("invariant", Value::Bool(true)),
        ("extra", Value::Null),
        ("lasso", Value::Null),
        ("recipe", Value::Array(vec![Value::Null])),
        ("mutations", Value::Array(vec![three])),
        (
            "mutations",
            Value::Array(vec![Value::Array(vec![text("a")])]),
        ),
        ("trace", text("5")),
        ("depth", Value::Float(3.0)),
        ("inputs", Value::Array(Vec::new())),
        ("module", Value::Bool(false)),
    ] {
        let case = with(listed("a", "session"), field, value);
        let name = if field == "name" { "" } else { "a" };
        assert_eq!(
            checked(case),
            Err(format!("the case {name:?} holds {field} as another kind")),
            "{field}"
        );
    }
}

#[test]
fn a_library_case_lists_each_field_under_its_member() {
    let mut fields = CaseFields::new("mutant-x");
    fields.command = Command::Tlc;
    fields.settings.insert("BOUND".into(), "6".into());
    fields.settings.insert("FAULTS".into(), "2".into());
    fields.invariant = Some("safety".into());
    fields.extra = "  val x = 1\n".into();
    fields.expected = Expected::Violation;
    fields.lasso = true;
    fields.family = "tenure".into();
    fields.recipe = vec!["seal".into(), "open".into()];
    fields.mutations = vec![("a".into(), "b".into())];
    fields.trace = Some(Integer::from(3u64));
    fields.after = Some(Integer::from(2u64));
    fields.deadline = Some(Integer::from(90u64));
    let case = Case::try_from(fields).expect("the declaration is valid");
    let inputs = vec![
        ("tenure.qnt".to_owned(), "module tenure {}\n".to_owned()),
        ("case.qnt".to_owned(), "module case {}\n".to_owned()),
    ];
    let listed = case_value(&case, &inputs).expect("the case lists");
    assert_eq!(
        json::text(&listed),
        concat!(
            r#"{"name":"mutant-x","command":"tlc","settings":{"BOUND":"6","FAULTS":"2"},"#,
            r#""invariant":"safety","temporal":null,"extra":"  val x = 1\n","expected":"violation","#,
            r#""lasso":true,"family":"tenure","recipe":["seal","open"],"mutations":[["a","b"]],"#,
            r#""step":null,"trace":3,"depth":null,"after":2,"deadline":90,"#,
            r#""inputs":{"tenure.qnt":"module tenure {}\n","case.qnt":"module case {}\n"},"module":null}"#
        )
    );
    assert_eq!(checked(listed.clone()), Ok(listed));
}

#[test]
fn a_library_case_lists_its_command_its_depth_and_its_step() {
    let listed_as = |command, depth: Option<u64>| {
        let mut fields = CaseFields::new("c");
        fields.command = command;
        fields.family = "tenure".into();
        fields.step = Some("step".into());
        fields.temporal = Some("progress".into());
        fields.depth = depth.map(|depth| Integer::from(depth).into());
        let case = Case::try_from(fields).expect("the declaration is valid");
        let Value::Object(members) = case_value(&case, &Vec::new()).expect("the case lists") else {
            panic!("a listed case is an object");
        };
        let member = |field| json::text(members.get(field).expect("the member stands"));
        [
            member("command"),
            member("depth"),
            member("step"),
            member("temporal"),
        ]
    };
    assert_eq!(
        listed_as(Command::Typecheck, Some(7)),
        [r#""typecheck""#, "7", r#""step""#, r#""progress""#]
    );
    assert_eq!(
        listed_as(Command::Replay, None)[..2],
        [r#""replay""#, "null"]
    );
    assert_eq!(listed_as(Command::Simulate, None)[0], r#""simulate""#);
}

#[test]
fn a_join_case_with_an_unknown_projection_is_refused() {
    let mut fields = CaseFields::new("join-x-safety");
    fields.family = "join".into();
    fields.invariant = Some("safety".into());
    let case = Case::try_from(fields).expect("the declaration is valid");
    assert_eq!(
        case_value(&case, &Vec::new()),
        Err("join-x-safety: names no projection".into())
    );
}

fn verify_digests(listing: &[Value], digests: &[Value]) -> Result<(), String> {
    use crate::quint_check::case_tests::{array, object, text};

    if listing.len() != digests.len() {
        return Err(format!(
            "{} cases, {} recorded digests",
            listing.len(),
            digests.len()
        ));
    }
    for (at, (case, row)) in listing.iter().zip(digests).enumerate() {
        let [name, digest] = array(row) else {
            return Err(format!("invalid digest row {at}"));
        };
        let actual = text_of(object(case), "name");
        if actual != text(name) {
            return Err(format!("case {at}: {actual}, recorded {}", text(name)));
        }
        if crate::python::hexdigest(json::text(case).as_bytes()) != text(digest) {
            return Err(format!("case {at}: {actual} differs from its digest"));
        }
    }
    Ok(())
}

#[test]
fn the_frozen_listing_holds_each_row_and_each_native_join_projection() {
    use crate::quint_check::case_tests::{array, count, object, text};
    use crate::quint_check::{recorded_tests, sweep_tests};

    const RECORD: &str = include_str!("sweep_listing_recorded.json");
    for (path, id) in recorded_tests::blobs(RECORD).unwrap() {
        assert_eq!(sweep_tests::frozen_blob(&path), id, "{path}");
    }
    let projections = recorded_tests::rows(RECORD, "joins").unwrap();
    let digests = recorded_tests::rows(RECORD, "rows").unwrap();
    assert_eq!(projections.len(), 23);
    assert_eq!(digests.len(), 2607);

    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = top.join("quint");
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let native: Vec<_> = loaded
        .cases()
        .iter()
        .filter(|case| case.fields().family == "join")
        .map(|case| {
            let inputs = DISPATCH.inputs(case, &source).unwrap();
            checked(case_value(case, &inputs).unwrap()).unwrap()
        })
        .collect();
    assert_eq!(native.len(), 24);
    assert_eq!(text_of(object(&native[0]), "name"), "join-typecheck");
    assert_eq!(object(&native[0]).get("module"), Some(&Value::Null));

    let bridge::Made::Cases(roster) = bridge::made(&top, &["join"]).unwrap() else {
        panic!("the legacy roster lists its cases");
    };
    let roster = roster
        .into_iter()
        .map(checked)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let merged = merged(roster, native, &["join"]).unwrap();
    assert_eq!(verify_digests(&merged, &digests), Ok(()));
    let mut altered = digests.clone();
    let Value::Array(first) = &mut altered[0] else {
        panic!("the first digest row is an array");
    };
    let name = text(&first[0]).to_owned();
    assert!(!name.starts_with("join-"));
    first[1] = Value::String("0".repeat(64).into());
    assert_eq!(
        verify_digests(&merged, &altered),
        Err(format!("case 0: {name} differs from its digest"))
    );
    for row in &projections {
        let [ordinal, name, module] = array(row) else {
            panic!("a projection row has a position, name and module");
        };
        let at: usize = count(ordinal).unwrap().to_string().parse().unwrap();
        let actual = &merged[at];
        let [digest_name, _] = array(&digests[at]) else {
            panic!("a digest row has a name and digest");
        };
        assert_eq!(text_of(object(actual), "name"), text(name));
        assert_eq!(
            text_of(object(actual), "module"),
            text(module),
            "{}",
            text(name)
        );
        assert_eq!(name, digest_name);
    }
}

#[test]
fn the_field_listing_holds_the_listing_s_cases_and_asks_for_no_library_input() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let asked = AtomicUsize::new(0);
    let whole = gathered(&top, |_, _| {
        asked.fetch_add(1, Ordering::Relaxed);
        Ok(vec![("made.qnt".into(), "text".into())])
    })
    .expect("the listing");
    let fields = listed_fields(&top).expect("the field listing");
    assert_eq!(names(&fields), names(&whole));
    let mut made = Object::new();
    made.insert("made.qnt", Value::String("text".into()));
    let mut library = 0;
    for (field, listed) in fields.iter().zip(&whole) {
        let (Value::Object(members), Value::Object(listed)) = (field, listed) else {
            panic!("a listed case is an object");
        };
        if RUN_TABLE.contains(&text_of(members, "family")) {
            library += 1;
            assert_eq!(listed.get("inputs"), Some(&Value::Object(made.clone())));
            assert_eq!(members.get("inputs"), Some(&Value::Object(Object::new())));
            let mut filled = members.clone();
            *filled.get_mut("inputs").expect("the member stands") = Value::Object(made.clone());
            assert_eq!(&filled, listed);
        } else {
            assert_eq!(members, listed);
        }
    }
    assert!(library > 0, "the run table lists a family");
    assert_eq!(library, asked.load(Ordering::Relaxed));
}

#[test]
fn each_case_s_inputs_stand_at_its_place_and_the_first_refusal_in_order_ends_the_listing() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = top.join("quint");
    let cases = DISPATCH.cases(&source).expect("the library's cases");
    let cases: Vec<&Case> = cases.iter().collect();
    assert!(cases.len() > 2, "the library declares cases");
    let named = |case: &Case, _: &Path| Ok(vec![(case.fields().name.clone(), String::new())]);
    let texts = each_inputs(&cases, &source, &named);
    assert_eq!(texts.len(), cases.len());
    for (case, texts) in cases.iter().zip(texts) {
        let texts = texts.unwrap_or_else(|refusal| panic!("{refusal}"));
        assert_eq!(texts, [(case.fields().name.clone(), String::new())]);
    }
    let library: Vec<&str> = cases
        .iter()
        .filter(|case| RUN_TABLE.contains(&case.fields().family.as_str()))
        .map(|case| case.fields().name.as_str())
        .collect();
    assert!(library.len() > 2, "the run table lists cases");
    let (first, last) = (library[1], library[library.len() - 1]);
    let refused = gathered(&top, |case, _| {
        let name = case.fields().name.as_str();
        if name == first || name == last {
            Err(crate::quint_check::Refusal(format!("{name}: refused")))
        } else {
            Ok(InputTexts::new())
        }
    });
    assert_eq!(refused, Err(Unlisted::Refused(format!("{first}: refused"))));
}
