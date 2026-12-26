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

const LISTING_SHA256: &str = "1edca767ae6bb4c7eb2befaabccbb93fe46c1038367b2a93183a0970e803ce87";

fn recorded_only(listing: Vec<Value>) -> Vec<Value> {
    use crate::quint_check::case_tests::{object, text};
    use crate::quint_check::names_tests::recorded;
    recorded(listing, |case| text(object(case).get("family").unwrap()))
}

/// The frozen listing records each case by its name and the SHA-256 of its JSON text, and each
/// projected join case by its position, its name and its module. A row whose text has another digest
/// is a directed reach twin, frozen with a null `trace`, or a reach case of the session family, frozen
/// with a null `after`.
#[test]
fn the_listing_holds_the_frozen_listing_row_by_row() {
    use crate::python::hexdigest;
    use crate::quint_check::case_tests::{array, count, object, text};
    use crate::quint_check::{names_tests, recorded_tests, sweep_tests};

    const RECORD: &str = include_str!("sweep_listing_recorded.json");
    assert_eq!(hexdigest(RECORD.as_bytes()), LISTING_SHA256);
    for (path, id) in recorded_tests::blobs(RECORD).unwrap() {
        assert_eq!(sweep_tests::frozen_blob(&path), id, "{path}");
    }
    let projections = recorded_tests::rows(RECORD, "joins").unwrap();
    let digests = recorded_tests::rows(RECORD, "rows").unwrap();
    assert_eq!(projections.len(), 25);
    assert_eq!(digests.len(), 2741);

    let whole = recorded_only(listed(top(), RUN_TABLE).unwrap());
    let listing: Vec<_> = whole
        .iter()
        .filter(|case| !names_tests::added(text_of(object(case), "name")))
        .collect();
    assert_eq!(whole.len(), listing.len() + names_tests::ADDED.len());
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
    let (mut twins, mut floored) = (0, 0);
    for (case, row) in listing.iter().zip(&digests) {
        let [name, digest] = array(row) else {
            panic!("a digest row has a name and digest");
        };
        let digest_of = |text: &str| format!("sha256:{}", hexdigest(text.as_bytes()));
        if digest_of(&json::text(case)) == text(digest) {
            continue;
        }
        let (frozen, departed) = match recorded_tests::untraced_text(case) {
            Some(untraced) => (Some(untraced), &mut twins),
            None => (recorded_tests::unfloored_text(case), &mut floored),
        };
        let frozen = frozen.as_deref().map(digest_of);
        assert_eq!(frozen.as_deref(), Some(text(digest)), "{}", text(name));
        *departed += 1;
    }
    assert_eq!((twins, floored), (176, 29));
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

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// No operand selects the whole listing, the one word `--fields` the fields, and `--case NAME`
/// pairs the named cases in the pairs' order. Every other form, and a name given twice, is refused.
#[test]
fn the_operands_select_the_whole_listing_the_fields_or_named_cases() {
    assert_eq!(chosen(&[]), Ok(Listing::Whole));
    assert_eq!(chosen(&words(&["--fields"])), Ok(Listing::Fields));
    let pairs = words(&["--case", "b", "--case", "--fields", "--case", "a"]);
    let names = ["b", "--fields", "a"].map(OsStr::new).to_vec();
    assert_eq!(chosen(&pairs), Ok(Listing::Named(names)));
    for refused in [
        &["--fields", "--fields"][..],
        &["--fields", "--case", "a"],
        &["--case", "a", "--fields"],
        &["--case"],
        &["--case", "a", "--case"],
        &["--case=a"],
        &["a"],
        &[""],
    ] {
        assert_eq!(
            chosen(&words(refused)),
            Err(Unlisted::Failed(OPERANDS.into())),
            "{refused:?}"
        );
    }
    assert_eq!(
        chosen(&words(&["--case", "a", "--case", "b", "--case", "a"])),
        Err(Unlisted::Failed("cases names 'a' twice".into()))
    );
}

/// A listing of named cases holds those cases alone, in the runner's order whatever the order of
/// the names, each with the fields the whole listing gives it: the frozen listing records such a case
/// with a null `trace` where it is a directed reach twin and a null `after` where it is a reach case of
/// the session family. The list of fields holds the same case with
/// empty inputs and a null module. A name that no case holds ends the listing with the unknown
/// names, sorted and each once.
#[test]
fn a_listing_of_named_cases_holds_the_frozen_rows_of_those_cases() {
    use crate::python::hexdigest;
    use crate::quint_check::case_tests::{array, object, text};
    use crate::quint_check::recorded_tests;

    const RECORD: &str = include_str!("sweep_listing_recorded.json");
    assert_eq!(hexdigest(RECORD.as_bytes()), LISTING_SHA256);
    let digests = recorded_tests::rows(RECORD, "rows").unwrap();
    let projections = recorded_tests::rows(RECORD, "joins").unwrap();
    let [_, joined, _] = array(&projections[0]) else {
        panic!("a projection row has a position, name and module");
    };
    let twin = "fill-run-replacement-reached";
    let wanted = [text(joined), "read-safety", twin, "typecheck"].map(OsStr::new);
    let recorded: Vec<_> = digests
        .iter()
        .map(|row| {
            let [name, digest] = array(row) else {
                panic!("a digest row has a name and digest");
            };
            (text(name), text(digest))
        })
        .filter(|(name, _)| wanted.contains(&OsStr::new(name)))
        .collect();
    assert_eq!(recorded.len(), wanted.len());
    assert_ne!(
        recorded[0].0, wanted[0],
        "the names are out of the runner's order"
    );

    let named = gathered(top(), RUN_TABLE, &Listing::Named(wanted.to_vec())).unwrap();
    let listed: Vec<_> = named
        .iter()
        .map(|case| {
            let name = text_of(object(case), "name");
            let frozen = if name == twin {
                let eight = Value::Integer(8usize.into());
                assert_eq!(object(case).get("trace"), Some(&eight));
                recorded_tests::untraced_text(case).expect("a twin at its recipe's length")
            } else {
                json::text(case)
            };
            let digest = format!("sha256:{}", hexdigest(frozen.as_bytes()));
            (name.to_owned(), digest)
        })
        .collect();
    let recorded: Vec<_> = recorded
        .iter()
        .map(|(name, digest)| ((*name).to_owned(), (*digest).to_owned()))
        .collect();
    assert_eq!(listed, recorded);

    let fields = recorded_only(listed_fields(top()).unwrap());
    assert_eq!(
        fields.len(),
        digests.len() + crate::quint_check::names_tests::ADDED.len()
    );
    for case in &named {
        let Value::Object(mut emptied) = case.clone() else {
            panic!("a listed case is an object");
        };
        assert_ne!(emptied.get("inputs"), Some(&Value::Object(Object::new())));
        emptied.insert("inputs", Value::Object(Object::new()));
        emptied.insert("module", Value::Null);
        let name = text_of(object(case), "name");
        let field = fields
            .iter()
            .find(|field| text_of(object(field), "name") == name);
        let stated = field.and_then(|field| object(field).get("stepped"));
        let stated = stated.expect("the fields form holds the member of its own");
        emptied.insert("stepped", stated.clone());
        assert_eq!(field, Some(&Value::Object(emptied)), "{name}");
    }

    let unknown = ["nope", "read-safety", "absent", "nope"].map(OsStr::new);
    assert_eq!(
        gathered(top(), RUN_TABLE, &Listing::Named(unknown.to_vec())),
        Err(Unlisted::Failed("unknown cases: ['absent', 'nope']".into()))
    );
}

/// A listing whose read of a model is refused a reservation of its buffer ends with a status
/// of its own, 3, which is neither success nor the runner's refusal at exit 2: the read says
/// nothing of the model. The model stands padded past the thread's limit, so the buffer, which
/// doubles from its first chunk, is refused the one reservation past that limit. Two reads
/// are held to it: a witness model, which the load of the cases reads, and a source of a join
/// case, which the listing of the named case's inputs reads. A listing that words the refused
/// reservation as its refusal exits 2 for each.
///
/// A replay that binds committed traces reads its model and its traces through the trace
/// binder's own reader, and two reads of the loss replay are held to the same status: its
/// model, padded as the others are, for which that reader is refused its one reservation of
/// the file's size, and its first declared trace with an array wide enough that the JSON
/// reader is refused the room for its next eighth. A binder whose reader leaves no note ends
/// each as the runner's refusal, exit 2. With the limit lifted the padded model is read whole
/// and refused as a model that drifted from its traces, and the widened trace binds, since the
/// binding reads none of a trace's other members.
///
/// The control is a model that is absent, which the runner refuses of its own accord by one
/// line at exit 2. It runs on this thread behind a read outside any listing that found no
/// room, so a listing that kept an earlier read's kind would end the refusal with status 3.
#[test]
fn a_model_read_that_finds_no_room_ends_the_listing_with_a_status_of_its_own() {
    use crate::heap::{limited, refusals};
    use crate::paths::tests::Scratch;
    const ROOM: usize = 1 << 23;
    let scratch = Scratch::new("listing-no-room");
    let models = scratch.0.join("quint");
    std::fs::create_dir(&models).expect("the models' directory is made");
    let real =
        |name: &str| crate::quint_check::sweep_tests::source_text(&top().join("quint"), name);
    let write = |name: &str, more: &str| {
        let text = real(name) + more;
        std::fs::write(models.join(name), text).expect("the model is written");
    };
    for entry in std::fs::read_dir(top().join("quint")).expect("the models list") {
        let name = entry.expect("the models list").file_name();
        write(name.to_str().expect("a model's name is UTF-8"), "");
    }
    let named = words(&["--case", "join-prefix-saturation-safety"]);
    let listed = |padded: &str| {
        write(padded, &" ".repeat(ROOM));
        let ended = refusals(|| limited(ROOM, || run(&scratch.0, &named)));
        write(padded, "");
        ended
    };
    assert_eq!(listed("mint.qnt"), (3, 1));
    assert_eq!(listed("joins.qnt"), (3, 1));

    let replay = words(&["--case", "loss-replay"]);
    let cases = DISPATCH
        .cases(&top().join("quint"))
        .expect("the cases load");
    let case = cases
        .iter()
        .find(|case| case.fields().name == "loss-replay");
    let declared = DISPATCH
        .replay_traces(case.expect("the runner lists the loss replay"))
        .expect("the loss replay declares its traces")
        .expect("the loss replay binds traces");
    let fixtures = scratch.0.join(declared.directory());
    std::fs::create_dir_all(&fixtures).expect("the traces' directory is made");
    for entry in std::fs::read_dir(top().join(declared.directory())).expect("the traces list") {
        let entry = entry.expect("the traces list");
        std::fs::copy(entry.path(), fixtures.join(entry.file_name())).expect("a trace is copied");
    }
    let under = || refusals(|| limited(ROOM, || run(&scratch.0, &replay)));
    let with_room = || {
        gathered(
            &scratch.0,
            RUN_TABLE,
            &Listing::Named(vec![OsStr::new("loss-replay")]),
        )
    };
    write("loss.qnt", &" ".repeat(ROOM));
    let padded = under();
    let drifted = "fixture model, recipe or bounds drifted";
    assert!(
        matches!(with_room(), Err(Unlisted::Refused(refusal)) if refusal.ends_with(drifted)),
        "with room the padded model is read whole"
    );
    write("loss.qnt", "");
    let first = fixtures.join(format!("{}.itf.json", declared.traces()[0].name()));
    let trace = std::fs::read_to_string(&first).expect("the trace reads");
    let wide = "0,".repeat(ROOM / size_of::<Value>());
    let widened = trace.replacen('{', &format!("{{\"wide\": [{wide}0],"), 1);
    std::fs::write(&first, widened).expect("the trace is written");
    let widened = under();
    assert_eq!(with_room().map(|listed| listed.len()), Ok(1));
    assert_eq!(
        [padded, widened],
        [(3, 1); 2],
        "the padded model, then the widened trace"
    );

    write("joins.qnt", &" ".repeat(ROOM));
    let joins = models.join("joins.qnt");
    let unread = limited(ROOM, || crate::quint_check::read_model(&joins));
    assert!(unread.is_err(), "the read finds no room");
    std::fs::remove_file(joins).expect("the model is removed");
    assert_eq!(run(&scratch.0, &named), 2);
}

#[test]
fn a_line_table_that_finds_no_room_ends_the_listing_with_the_no_room_status() {
    use crate::heap::{limited, refusals};
    use crate::paths::tests::Scratch;
    const ROOM: usize = 3 << 20;
    let scratch = Scratch::new("listing-no-table");
    let models = scratch.0.join("quint");
    std::fs::create_dir(&models).expect("the models' directory is made");
    let padded = |name: &str, lines: usize| {
        let text = std::fs::read_to_string(top().join("quint").join(name));
        let text = text.expect("the model reads") + &"\n".repeat(lines);
        std::fs::write(models.join(name), text).expect("the model is written");
    };
    for entry in std::fs::read_dir(top().join("quint")).expect("the models list") {
        let name = entry.expect("the models list").file_name();
        padded(name.to_str().expect("a model's name is UTF-8"), 0);
    }
    let families = [
        ("standbys.qnt", "standbys-safety"),
        ("tenure.qnt", "tenure-safety"),
    ];
    for (model, case) in families {
        let named = words(&["--case", case]);
        padded(model, 140_000);
        let unroomed = refusals(|| limited(ROOM, || run(&scratch.0, &named)));
        assert_eq!(unroomed, (NO_ROOM, 1), "{case}");
        padded(model, 300_000);
        crate::quint_check::dispatch::no_room();
        assert_eq!(run(&scratch.0, &named), 2, "{case}: a model past the bound");
        padded(model, 0);
    }
}

/// A note that an earlier read left on its thread says nothing of a later listing, whichever
/// entry gathers it. The fields listing of a tree that holds no model is the runner's
/// refusal of the absent model. A read outside any listing then finds no room and leaves the
/// note, and the same listing is that refusal still. The fields listing reaches `gathered`
/// without `run`, as the Quint judge's roster does, so a listing that takes the note in `run`
/// alone reads the refusal behind that read as a read that found no room.
#[test]
fn a_note_an_earlier_read_left_says_nothing_of_a_later_listing() {
    use crate::heap::limited;
    use crate::paths::tests::Scratch;
    const CHUNK: usize = 1 << 16;
    let scratch = Scratch::new("listing-earlier-note");
    let refused =
        |listed: &Result<Vec<Value>, Unlisted>| matches!(listed, Err(Unlisted::Refused(_)));
    assert!(refused(&listed_fields(&scratch.0)), "no note stands");
    let long = scratch.0.join("long.qnt");
    std::fs::write(&long, " ".repeat(2 * CHUNK)).expect("the model is written");
    let unread = limited(CHUNK, || crate::quint_check::read_model(&long));
    assert!(unread.is_err(), "the read finds no room");
    let listed = listed_fields(&scratch.0);
    assert!(refused(&listed), "behind the read: {listed:?}");
}
