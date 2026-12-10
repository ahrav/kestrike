use super::*;
use crate::quint_check::{CaseFields, Command};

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

fn top() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The frozen listing records each case by its name and the SHA-256 of its JSON text, and each
/// projected join case by its position, its name and its module.
#[test]
fn the_listing_holds_the_frozen_listing_row_by_row() {
    use crate::python::hexdigest;
    use crate::quint_check::case_tests::{array, count, object, text};
    use crate::quint_check::{recorded_tests, sweep_tests};

    const RECORD: &str = include_str!("sweep_listing_recorded.json");
    for (path, id) in recorded_tests::blobs(RECORD).unwrap() {
        assert_eq!(sweep_tests::frozen_blob(&path), id, "{path}");
    }
    let projections = recorded_tests::rows(RECORD, "joins").unwrap();
    let digests = recorded_tests::rows(RECORD, "rows").unwrap();
    assert_eq!(projections.len(), 25);
    assert_eq!(digests.len(), 2702);

    let listing = listed(top(), RUN_TABLE).unwrap();
    let names: Vec<_> = listing
        .iter()
        .map(|case| text_of(object(case), "name"))
        .collect();
    let recorded: Vec<_> = digests
        .iter()
        .map(|row| {
            let [name, _] = array(row) else {
                panic!("a digest row has a name and digest");
            };
            text(name)
        })
        .collect();
    assert_eq!(names, recorded);
    for (case, row) in listing.iter().zip(&digests) {
        let [name, digest] = array(row) else {
            panic!("a digest row has a name and digest");
        };
        let actual = format!("sha256:{}", hexdigest(json::text(case).as_bytes()));
        assert_eq!(actual, text(digest), "{}", text(name));
    }
    let modules = listing
        .iter()
        .enumerate()
        .filter(|(_, case)| object(case).get("module") != Some(&Value::Null));
    assert_eq!(modules.clone().count(), projections.len());
    for ((at, case), row) in modules.zip(&projections) {
        let [ordinal, name, module] = array(row) else {
            panic!("a projection row has a position, name and module");
        };
        assert_eq!(count(ordinal).unwrap().to_string(), at.to_string());
        assert_eq!(text_of(object(case), "name"), text(name));
        assert_eq!(text_of(object(case), "module"), text(module));
    }
}

#[test]
fn a_case_of_a_family_the_run_table_leaves_out_ends_the_listing_by_name() {
    let every: Vec<_> = super::super::dispatch::family_names().collect();
    let listing = listed(top(), &every).unwrap();
    let first = text_of(
        crate::quint_check::case_tests::object(&listing[0]),
        "family",
    );
    let others: Vec<_> = every.iter().copied().filter(|f| *f != first).collect();
    let name = text_of(crate::quint_check::case_tests::object(&listing[0]), "name");
    assert_eq!(
        listed(top(), &others),
        Err(Unlisted::Failed(format!(
            "{name}: family {first} is in no row of the run table"
        )))
    );
}
