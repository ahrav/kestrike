//! Each test reads the runner's listing through a script that `/bin/sh` runs in the supervisor's
//! place. The script appends one line to `supervisor.starts`. For a start that names no case it
//! prints `supervisor.cases`. For a start with `--case` pairs it prints an array of the cases of
//! that listing that a pair names, in the listing's order.

use std::fs;

use super::quint_cases::{LISTING, Listed, Runner};
use super::starts_tests::stand_in;
use super::test_support::{ROOM, no_room, wide};
use crate::heap::{limited, refusals};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

/// The stand-in reads the case at each position from `supervisor.case.<position>` and the names,
/// one a line in the listing's order, from `supervisor.names`.
const STAND_IN: &str = r#"echo "$*" >> "$0.starts"
while [ "$1" != cases ]; do shift; done
shift
if [ "$1" != --case ]; then cat "$0.cases"; exit; fi
at=0 between=
printf '['
while read -r name; do
  at=$((at + 1))
  for word in "$@"; do
    if [ "$word" = "$name" ]; then
      printf '%s' "$between"
      cat "$0.case.$at"
      between=', '
      break
    fi
  done
done < "$0.names"
echo ']'
"#;

/// `listing` gives a runner whose stand-in lists `cases`. Where `cases` is a JSON array of
/// objects that each hold a text `name`, the stand-in also answers a start with `--case` pairs,
/// with each named case as `cases` holds it less its member `stepped`, which the runner's
/// fields form alone holds.
pub(super) fn listing(scratch: &Scratch, cases: &str) -> Runner {
    let file = |name: &str| scratch.0.join(format!("supervisor.{name}"));
    fs::write(file("cases"), cases).expect("the listing is written");
    if let Ok(Value::Array(listed)) = json::parse_unique(cases) {
        let name = |case: &Value| match case {
            Value::Object(members) => match members.get("name") {
                Some(Value::String(name)) => name.to_str().map(str::to_owned),
                _ => None,
            },
            _ => None,
        };
        if let Some(names) = listed.iter().map(name).collect::<Option<Vec<_>>>() {
            let lines: String = names.iter().map(|name| format!("{name}\n")).collect();
            fs::write(file("names"), lines).expect("the names are written");
            for (at, mut named) in listed.into_iter().enumerate() {
                if let Value::Object(members) = &mut named {
                    members.remove("stepped");
                }
                fs::write(file(&format!("case.{}", at + 1)), json::line(&named))
                    .expect("the case is written");
            }
        }
    }
    Runner::new(stand_in(scratch, STAND_IN))
}

/// `case` supplies defaults for fields whose quoted names followed by `:` are absent from
/// `members`.
pub(super) fn case(name: &str, family: &str, members: &str) -> String {
    let defaults = [
        ("command", "\"tlc\""),
        ("expected", "\"ok\""),
        ("invariant", "null"),
        ("temporal", "null"),
        ("extra", "\"\""),
        ("mutations", "[]"),
        ("recipe", "[]"),
        ("step", "null"),
        ("inputs", "{}"),
        ("module", "null"),
    ];
    let mut case = format!(r#"{{"name": "{name}", "family": "{family}""#);
    for (member, value) in defaults {
        if !members.contains(&format!("\"{member}\":")) {
            case.push_str(&format!(", \"{member}\": {value}"));
        }
    }
    if !members.is_empty() {
        case.push_str(", ");
        case.push_str(members);
    }
    case + "}"
}

pub(super) fn starts(scratch: &Scratch) -> Vec<String> {
    let started = fs::read_to_string(scratch.0.join("supervisor.starts")).unwrap_or_default();
    started.lines().map(str::to_owned).collect()
}

/// The line the stand-in records for a start of `quint-check cases` with `words` behind it.
pub(super) fn start(words: &str) -> String {
    format!(
        "bounded-start --seconds {} --bytes {} -- quint-check cases {words}",
        LISTING.seconds(),
        LISTING.bytes()
    )
}

/// On the first read, the runner starts `quint-check cases --fields` with limits of 300 seconds
/// and 536870912 bytes and caches the listing. Each case's outcome is its expected result and its
/// invariant, its temporal property when the invariant is null or empty, or `None`. For a
/// repeated name, `outcomes()` uses the last case's outcome; `cases()` retains both entries.
#[test]
fn the_runner_lists_its_cases_once_and_gives_each_its_outcome() {
    let scratch = Scratch::new("quint-cases");
    let cases = [
        case("a-safe", "a", r#""invariant": "Safe""#),
        case("a-live", "a", r#""invariant": "", "temporal": "Live""#),
        case("a-typed", "a", r#""command": "typecheck""#),
        case("a-twice", "a", r#""invariant": "First""#),
        case(
            "a-twice",
            "a",
            r#""invariant": "Last", "expected": "violation""#,
        ),
    ];
    let runner = listing(&scratch, &format!("[{}]", cases.join(", ")));
    assert!(starts(&scratch).is_empty(), "no read, no start");
    let mut outcomes: Vec<_> = runner.outcomes().unwrap().into_iter().collect();
    outcomes.sort();
    let expected = [
        ("a-live", "ok Live"),
        ("a-safe", "ok Safe"),
        ("a-twice", "violation Last"),
        ("a-typed", "ok None"),
    ];
    let expected = expected.map(|(name, outcome)| (name.to_owned(), outcome.to_owned()));
    assert_eq!(outcomes, expected);
    assert_eq!(runner.cases().unwrap().len(), 5);
    assert_eq!(starts(&scratch), [start("--fields")]);
    assert_eq!((LISTING.seconds(), LISTING.bytes()), (300, 1 << 29));
}

const TEXTS: &str =
    r#""extra": "  val x = y\n", "inputs": {"a.qnt": "module a {}\n"}, "module": "m""#;

/// The runner reads each replacement a case declares as its old text with its new one, in the
/// case's order, and none for a case that declares none. A replacement's texts are kept as
/// the listing holds them, a line feed and a quote among them.
#[test]
fn the_runner_reads_each_replacement_a_case_declares_in_the_case_s_order() {
    let scratch = Scratch::new("quint-cases");
    let cases = [
        case("kept", "a", ""),
        case("once", "a", r#""mutations": [["keep(x)", "drop(x)"]]"#),
        case(
            "twice",
            "a",
            r#""mutations": [["b\n", "a \"b\""], ["keep(x)", "drop(x)"]]"#,
        ),
    ];
    let runner = listing(&scratch, &format!("[{}]", cases.join(", ")));
    let read: Vec<_> = runner.cases().unwrap().iter().collect();
    let pair = |old: &str, new: &str| (old.to_owned(), new.to_owned());
    assert!(read[0].replacements.is_empty());
    assert_eq!(read[1].replacements, [pair("keep(x)", "drop(x)")]);
    assert_eq!(
        read[2].replacements,
        [pair("b\n", "a \"b\""), pair("keep(x)", "drop(x)")]
    );
    assert_eq!(starts(&scratch), [start("--fields")]);
}

/// The five cases of one family: two that pass, then one that expects a violation, one that
/// applies a mutation and one that runs another command.
fn family() -> String {
    let cases = [
        case("kept", "a", TEXTS),
        case(
            "simulated",
            "a",
            &format!(r#""command": "simulate", {TEXTS}"#),
        ),
        case(
            "violated",
            "a",
            &format!(r#""expected": "violation", {TEXTS}"#),
        ),
        case(
            "mutated",
            "a",
            &format!(r#""mutations": [["a", "b"]], {TEXTS}"#),
        ),
        case("typed", "a", &format!(r#""command": "typecheck", {TEXTS}"#)),
    ];
    format!("[{}]", cases.join(", "))
}

/// A case passes where it is a `tlc` or `simulate` case that expects `ok` and applies no
/// mutation. Each case here names no step, and such a case is an exhaustive check where it is
/// the `tlc` case of those and follows no recipe. The runner reads the texts of the passing
/// cases it is given from one start that names each of them, in their order, and an empty
/// selection starts nothing.
#[test]
fn the_runner_reads_the_texts_of_the_passing_cases_it_names_in_one_start() {
    let scratch = Scratch::new("quint-cases");
    let runner = listing(&scratch, &family());
    let cases = runner.cases().unwrap();
    let passes: Vec<_> = cases
        .iter()
        .map(|case| (case.name.as_str(), case.passes, case.exhaustive))
        .collect();
    let expected = [
        ("kept", true, true),
        ("simulated", true, false),
        ("violated", false, false),
        ("mutated", false, false),
        ("typed", false, false),
    ];
    assert_eq!(passes, expected);
    assert!(runner.passing(&[]).unwrap().is_empty());
    assert_eq!(starts(&scratch), [start("--fields")], "no case, no start");
    let chosen: Vec<&Listed> = cases.iter().filter(|case| case.passes).collect();
    let texts = runner.passing(&chosen).unwrap();
    assert_eq!(texts.len(), 2);
    for passing in &texts {
        assert_eq!(passing.extra, "  val x = y\n");
        assert_eq!(
            passing.inputs,
            [("a.qnt".to_owned(), "module a {}\n".to_owned())]
        );
        assert_eq!(passing.module.as_deref(), Some("m"));
    }
    let last = runner.passing(&chosen[1..]).unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(
        starts(&scratch),
        [
            start("--fields"),
            start("--case kept --case simulated"),
            start("--case simulated")
        ]
    );
}

/// A `tlc` case that follows a recipe passes and is no exhaustive check: the runner checks it
/// along the one trace its recipe scripts, so it stands for no check of every state within the
/// case's bounds.
#[test]
fn a_case_that_follows_a_recipe_passes_and_is_no_exhaustive_check() {
    let scratch = Scratch::new("quint-cases");
    let scripted = format!(r#""recipe": ["seal", "open"], {TEXTS}"#);
    let cases = format!(
        "[{}, {}]",
        case("kept", "a", TEXTS),
        case("scripted", "a", &scripted)
    );
    let runner = listing(&scratch, &cases);
    let read: Vec<_> = runner
        .cases()
        .unwrap()
        .iter()
        .map(|case| (case.name.as_str(), case.passes, case.exhaustive))
        .collect();
    assert_eq!(read, [("kept", true, true), ("scripted", true, false)]);
}

/// A `tlc` case that steps under an action its own text scripts passes and is no exhaustive
/// check: the runner searches the states behind the one prefix that action admits, so it stands
/// for no check of every state within the case's bounds.
#[test]
fn a_case_that_steps_under_a_scripted_prefix_passes_and_is_no_exhaustive_check() {
    let scratch = Scratch::new("quint-cases");
    let prefixed = r#""step": "prefixed", "extra": "  action prefix = all { turn == 0, seal }\n  action prefixed = any { prefix, all { turn >= 1, step } }\n", "inputs": {"a.qnt": "module a {}\n"}, "module": "m""#;
    let cases = format!(
        "[{}, {}]",
        case("kept", "a", TEXTS),
        case("prefixed", "a", prefixed)
    );
    let runner = listing(&scratch, &cases);
    let read: Vec<_> = runner
        .cases()
        .unwrap()
        .iter()
        .map(|case| (case.name.as_str(), case.passes, case.exhaustive))
        .collect();
    assert_eq!(read, [("kept", true, true), ("prefixed", true, false)]);
}

/// A step of which the listing states nothing stands for no exhaustive check, an action of
/// the model among them: the reader counts what the runner states of a step and takes no step
/// by its name. A step that is the empty text is no step, as the runner takes it, and the
/// case counts as the one beside it that names none.
#[test]
fn a_step_that_names_an_action_of_the_model_is_no_exhaustive_check_and_an_empty_one_no_step() {
    let scratch = Scratch::new("quint-cases");
    let cases = format!(
        "[{}, {}, {}]",
        case("kept", "a", TEXTS),
        case("named", "a", &format!(r#""step": "restartStep", {TEXTS}"#)),
        case("unset", "a", &format!(r#""step": "", {TEXTS}"#))
    );
    let runner = listing(&scratch, &cases);
    let read: Vec<_> = runner
        .cases()
        .unwrap()
        .iter()
        .map(|case| (case.name.as_str(), case.passes, case.exhaustive))
        .collect();
    assert_eq!(
        read,
        [
            ("kept", true, true),
            ("named", true, false),
            ("unset", true, true)
        ]
    );
}

/// Two cases under one name are named once, and the texts are those of the one that passes.
#[test]
fn a_name_the_runner_lists_twice_is_named_once() {
    let scratch = Scratch::new("quint-cases");
    let cases = [
        case(
            "twice",
            "a",
            &format!(r#""mutations": [["a", "b"]], {TEXTS}"#),
        ),
        case("twice", "a", TEXTS),
        case("twice", "a", TEXTS),
    ];
    let runner = listing(&scratch, &format!("[{}]", cases.join(", ")));
    let chosen: Vec<&Listed> = runner.cases().unwrap().iter().skip(1).collect();
    assert_eq!(runner.passing(&chosen).unwrap().len(), 2);
    assert_eq!(starts(&scratch), [start("--fields"), start("--case twice")]);
}

/// `answering` gives a runner whose stand-in prints `fields` for the start that names no case
/// and `named` for a start with `--case` pairs.
fn answering(scratch: &Scratch, fields: &str, named: &str) -> Runner {
    fs::write(scratch.0.join("supervisor.cases"), fields).expect("the listing is written");
    fs::write(scratch.0.join("supervisor.named"), named).expect("the listing is written");
    let body = "case \"$*\" in *--case*) cat \"$0.named\" ;; *) cat \"$0.cases\" ;; esac\n";
    Runner::new(stand_in(scratch, body))
}

/// A listing of named cases that holds a case no pair names, that lacks a named case, or whose
/// case differs in a field from the case of that name in the list of every case, its step and
/// its recipe among them, ends the read as a crash.
#[test]
fn a_listing_of_other_cases_than_the_ones_named_is_a_crash() {
    let head = "Crash: quint-check cases printed no list of cases: ";
    let other = "its passing cases differ from the cases named";
    let fields = format!(
        "[{}, {}]",
        case("kept", "a", TEXTS),
        case("next", "a", TEXTS)
    );
    let rows = [
        (
            format!(
                "[{}, {}, {}]",
                case("kept", "a", TEXTS),
                case("next", "a", TEXTS),
                case("unnamed", "a", TEXTS)
            ),
            "it lists the case unnamed, which no --case names",
        ),
        (format!("[{}]", case("kept", "a", TEXTS)), other),
        (
            format!(
                "[{}, {}]",
                case("next", "a", TEXTS),
                case("kept", "a", TEXTS)
            ),
            other,
        ),
        (
            format!(
                "[{}, {}]",
                case("kept", "a", TEXTS),
                case("next", "b", TEXTS)
            ),
            other,
        ),
        (
            format!(
                "[{}, {}]",
                case("kept", "a", TEXTS),
                case(
                    "next",
                    "a",
                    &format!(r#""mutations": [["a", "b"]], {TEXTS}"#)
                )
            ),
            other,
        ),
        (
            format!(
                "[{}, {}]",
                case("kept", "a", TEXTS),
                case("next", "a", &format!(r#""step": "prefixed", {TEXTS}"#))
            ),
            other,
        ),
        (
            format!(
                "[{}, {}]",
                case("kept", "a", TEXTS),
                case("next", "a", &format!(r#""recipe": ["seal"], {TEXTS}"#))
            ),
            other,
        ),
        ("[]".to_owned(), other),
        ("{}".to_owned(), "it holds no JSON array"),
    ];
    for (named, reason) in rows {
        let scratch = Scratch::new("quint-cases");
        let runner = answering(&scratch, &fields, &named);
        let chosen: Vec<&Listed> = runner.cases().unwrap().iter().collect();
        let fault = runner.passing(&chosen).err().expect(reason);
        assert_eq!(fault.to_string(), format!("{head}{reason}"), "{named}");
    }
}

/// A listing of named cases whose case differs from the case of that name in the fields
/// listing in one member of its declaration ends the read as a crash, also where the reader
/// takes no field from that member: the definitions the case adds, the depth it declares, and
/// one action of a recipe of the same length. A reader that compares the fields it reads of a
/// case alone, with a recipe as the count of its actions, takes each of the three as the case
/// named. A reply that differs in the members one form alone states, the input texts and the
/// module, is the case named. The read of a case's input files by name holds its reply to the
/// fields entry alike: each of the three is a crash of that read, and the case named gives the
/// names of its inputs.
#[test]
fn a_named_case_that_differs_from_its_fields_entry_in_one_declared_member_is_a_crash() {
    let other = "its passing cases differ from the cases named";
    let another = "its cases differ from the cases named";
    let declared = |extra: &str, depth: u8, action: &str, form: &str| {
        let members =
            format!(r#""extra": "{extra}", "depth": {depth}, "recipe": ["{action}"], {form}"#);
        format!("[{}]", case("scripted", "a", &members))
    };
    let (y, z) = (r"  val x = y\n", r"  val x = z\n");
    let texts = r#""inputs": {"a.qnt": "module a {}\n"}, "module": "m""#;
    let fields = declared(y, 12, "seal", r#""inputs": {}, "module": null"#);
    let read = [
        ("the case named", declared(y, 12, "seal", texts)),
        ("extra", declared(z, 12, "seal", texts)),
        ("depth", declared(y, 13, "seal", texts)),
        ("recipe", declared(y, 12, "bind", texts)),
    ]
    .map(|(kind, named)| {
        let scratch = Scratch::new("quint-cases-declared");
        let runner = answering(&scratch, &fields, &named);
        let chosen: Vec<&Listed> = runner.cases().unwrap().iter().collect();
        let read = runner.passing(&chosen).map(|texts| texts.len());
        let inputs = runner.inputs(&["scripted"]);
        let names = inputs.map(|inputs| inputs.map(|mut inputs| inputs.remove("scripted")));
        let said = |fault: super::fault::Fault| fault.to_string();
        (kind, read.map_err(said), names.map_err(said))
    });
    let crash =
        |reason: &str| format!("Crash: quint-check cases printed no list of cases: {reason}");
    let differs = || (Err(crash(other)), Err(crash(another)));
    let named = (Ok(1), Ok(Ok(Some(vec!["a.qnt".to_owned()]))));
    let expected = [
        ("the case named", named),
        ("extra", differs()),
        ("depth", differs()),
        ("recipe", differs()),
    ]
    .map(|(kind, (read, names))| (kind, read, names));
    assert_eq!(read, expected);
}

/// An output that is no array of cases, and a case that lacks a member or holds it as another
/// kind, ends the listing as a crash that names the command and the reason. A case that holds
/// no `step` member is such a crash and never reads as a case that names no step. A start that
/// fails is the start's own crash, which names the start's words.
#[test]
fn an_output_that_lists_no_cases_is_a_crash() {
    let head = "Crash: quint-check cases printed no list of cases: ";
    let rows = [
        ("{}", "it holds no JSON array"),
        ("[7]", "a case is no object"),
        (r#"[{"name": "a"}]"#, "a case holds no mutations"),
        (
            &case("a", "a", r#""recipe": 7"#),
            "a case's recipe is no array",
        ),
        (
            &case("a", "a", r#""command": 7"#),
            "a case's command is no text",
        ),
        (&case("a", "a", r#""step": 7"#), "a case's step is no text"),
        (
            &case("a", "a", "").replace(r#", "step": null"#, ""),
            "a case holds no step",
        ),
        (
            &case("a", "a", r#""inputs": {"a.qnt": 7}"#),
            "a case's inputs hold a value that is no text",
        ),
        (
            &case("a", "a", r#""mutations": [["old"]]"#),
            "a case's mutations hold a value that is no pair of texts",
        ),
        (
            &case("a", "a", r#""mutations": [["old", "new"], ["old", 7]]"#),
            "a case's mutations hold a value that is no pair of texts",
        ),
        (
            &case("a", "a", r#""mutations": ["old", "new"]"#),
            "a case's mutations hold a value that is no pair of texts",
        ),
        (
            &case("a", "a", r#""mutations": [["old", "new", "newer"]]"#),
            "a case's mutations hold a value that is no pair of texts",
        ),
        (
            &case("a", "a", r#""mutations": [[]]"#),
            "a case's mutations hold a value that is no pair of texts",
        ),
    ];
    for (cases, reason) in rows {
        let scratch = Scratch::new("quint-cases");
        let cases = if cases.starts_with('{') && cases.len() > 2 {
            format!("[{cases}]")
        } else {
            cases.to_owned()
        };
        let fault = listing(&scratch, &cases).cases().expect_err(reason);
        assert_eq!(fault.to_string(), format!("{head}{reason}"), "{cases}");
    }
    let scratch = Scratch::new("quint-cases");
    let failing = Runner::new(stand_in(&scratch, "echo refused >&2; exit 2\n"));
    assert_eq!(
        failing.cases().expect_err("a crash").to_string(),
        "Crash: quint-check cases --fields ended with exit 2 and standard error 'refused\\n'"
    );
    let scratch = Scratch::new("quint-cases");
    let body = "case \"$*\" in *--case*) echo refused >&2; exit 2 ;; *) cat \"$0.cases\" ;; esac\n";
    fs::write(scratch.0.join("supervisor.cases"), family()).expect("the listing is written");
    let failing = Runner::new(stand_in(&scratch, body));
    let chosen: Vec<&Listed> = failing.cases().unwrap().iter().take(1).collect();
    assert_eq!(
        failing.passing(&chosen).err().expect("a crash").to_string(),
        "Crash: quint-check cases --case kept ended with exit 2 and standard error 'refused\\n'"
    );
}

/// A valid listing whose parse finds no room is a crash of the read, which names the start
/// and the reservation, and not a runner that printed no list of cases: under the thread's
/// limit the reader is refused the one reservation of a case's wide array, and with the limit
/// lifted the same output lists the case. The control is an output that is no JSON ahead of
/// its wide array, which is the runner's own crash under the limit, on no refused request,
/// and without it.
#[test]
fn a_listing_whose_parse_finds_no_room_is_a_crash_of_the_read_and_no_other_listing() {
    let listed = |first: &str| {
        let sampled = format!(r#""invariant": "Safe", "samples": {}"#, wide(first, "0"));
        format!("[{}]", case("a-safe", "a", &sampled))
    };
    let count = |runner: &Runner| {
        let cases = runner.cases();
        cases
            .map(<[Listed]>::len)
            .map_err(|fault| fault.to_string())
    };
    let scratch = Scratch::new("quint-cases-no-room");
    let runner = listing(&scratch, &listed("0"));
    let fault = format!(
        "Crash: quint-check cases --fields printed an output whose read found no room: {}",
        no_room(&listed("0"))
    );
    let under = refusals(|| limited(ROOM, || count(&runner)));
    assert_eq!(under, (Err(fault), 1));
    assert_eq!(count(&runner), Ok(1));

    let scratch = Scratch::new("quint-cases-no-room-blamed");
    let runner = listing(&scratch, &listed("NaN"));
    let blamed = Err(
        "Crash: quint-check cases printed no list of cases: holds NaN, which is no JSON value"
            .to_owned(),
    );
    let under = refusals(|| limited(ROOM, || count(&runner)));
    assert_eq!(under, (blamed.clone(), 0));
    assert_eq!(count(&runner), blamed);
}

/// What the fields listing states of a step that leaves a search whole, for a case under the
/// step `rooted`.
const WHOLE: &str = r#"{"step": "rooted", "turns": [], "count": 0, "action": "step", "model_init": true, "reduced": false, "pinned": true}"#;

/// A `tlc` case under a step is an exhaustive check where the listing states of that step no
/// scripted turn, the model's whole `step`, the model's own `init`, unreduced inputs and a
/// depth pinned at the bound plus one, and nowhere else. Each refused case differs from the
/// counted one in one statement: a script of one turn, a narrower action, a start of the
/// case's own, reduced inputs, a depth nothing pins, a passed step other than the case's, a
/// count that is not its turns', a turn the count leaves out, a member that lacks a statement,
/// a member that holds a statement more, turns that are null beside a count of none, a null
/// member, a member of another form, and no member. A case that applies a mutation,
/// follows a recipe, samples or expects a violation is none whatever the listing states of its
/// step. A reader that counts a step by its name, or by one statement of the member, counts
/// one of the refused cases; one that reads the statements it knows and passes over a further
/// one counts the member that holds one more, and one that takes turns that are no array as
/// no turn counts the null turns. A case that names no step counts as it did, whatever the
/// listing states of the step the runner passes for it: a narrower action and no pinned depth
/// here.
#[test]
fn a_case_under_a_step_is_an_exhaustive_check_only_where_the_listing_states_its_search_whole() {
    let other = |old: &str, new: &str| {
        let stated = WHOLE.replace(old, new);
        assert_ne!(stated, WHOLE, "{old}");
        stated
    };
    let rows: [(&str, String, &str, bool); 18] = [
        ("whole", WHOLE.to_owned(), "", true),
        (
            "scripted",
            other(
                r#""turns": [], "count": 0"#,
                r#""turns": ["seal"], "count": 1"#,
            ),
            "",
            false,
        ),
        (
            "narrower",
            other(r#""action": "step""#, r#""action": "reclaimStep""#),
            "",
            false,
        ),
        (
            "own-start",
            other(r#""model_init": true"#, r#""model_init": false"#),
            "",
            false,
        ),
        (
            "reduced",
            other(r#""reduced": false"#, r#""reduced": true"#),
            "",
            false,
        ),
        (
            "unpinned",
            other(r#""pinned": true"#, r#""pinned": false"#),
            "",
            false,
        ),
        (
            "another-step",
            other(r#""step": "rooted""#, r#""step": "prefixed""#),
            "",
            false,
        ),
        (
            "uncounted",
            other(r#""count": 0"#, r#""count": 1"#),
            "",
            false,
        ),
        (
            "miscounted",
            other(r#""turns": []"#, r#""turns": ["seal"]"#),
            "",
            false,
        ),
        ("partial", other(r#", "pinned": true"#, ""), "", false),
        (
            "further",
            other(r#""pinned": true"#, r#""pinned": true, "fair": false"#),
            "",
            false,
        ),
        (
            "unlisted-turns",
            other(r#""turns": []"#, r#""turns": null"#),
            "",
            false,
        ),
        ("unstated", "null".to_owned(), "", false),
        ("misstated", r#""whole""#.to_owned(), "", false),
        (
            "mutated",
            WHOLE.to_owned(),
            r#""mutations": [["a", "b"]], "#,
            false,
        ),
        (
            "scheduled",
            WHOLE.to_owned(),
            r#""recipe": ["seal"], "#,
            false,
        ),
        (
            "simulated",
            WHOLE.to_owned(),
            r#""command": "simulate", "#,
            false,
        ),
        (
            "violated",
            WHOLE.to_owned(),
            r#""expected": "violation", "#,
            false,
        ),
    ];
    let cases: Vec<String> = rows
        .iter()
        .map(|(name, stated, more, _)| {
            let members = format!(r#""step": "rooted", "stepped": {stated}, {more}{TEXTS}"#);
            case(name, "a", &members)
        })
        .collect();
    let mark = |case: &Listed| (case.name.clone(), case.exhaustive);
    let scratch = Scratch::new("quint-cases-stepped");
    let runner = listing(&scratch, &format!("[{}]", cases.join(", ")));
    let read: Vec<_> = runner.cases().unwrap().iter().map(mark).collect();
    let expected: Vec<_> = rows.iter().map(|row| (row.0.to_owned(), row.3)).collect();
    assert_eq!(read, expected);

    let absent = case("absent", "a", &format!(r#""step": "rooted", {TEXTS}"#));
    let fixed = WHOLE
        .replace("rooted", "fixedStep")
        .replace(r#""action": "step""#, r#""action": "fixedStep""#)
        .replace(r#""pinned": true"#, r#""pinned": false"#);
    let unnamed = format!(r#""step": null, "temporal": "progress", "stepped": {fixed}, {TEXTS}"#);
    let unnamed = case("unnamed", "a", &unnamed);
    let scratch = Scratch::new("quint-cases-stepped-absent");
    let runner = listing(&scratch, &format!("[{absent}, {unnamed}]"));
    let read: Vec<_> = runner.cases().unwrap().iter().map(mark).collect();
    let expected =
        [("absent", false), ("unnamed", true)].map(|(name, mark)| (name.to_owned(), mark));
    assert_eq!(read, expected);
}

/// Of the cases the checkout's runner lists under a step, the reader counts two as exhaustive
/// checks: the loss family's safety case over the root with no prefix and the join projection
/// whose row holds no prefix and no reduction. The runner's member and the reader's expectation
/// of it are written apart, and this case holds them to one another on the tree's own cases: a
/// site that comes to state a whole search for another case, or a member the reader no longer
/// takes, changes this list.
#[test]
fn the_tree_s_cases_under_a_step_that_count_are_the_two_whose_search_the_runner_states_whole() {
    use crate::quint_check::listing::listed_fields;
    let real = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let listed = listed_fields(real).expect("the tree's cases list");
    let scratch = Scratch::new("quint-cases-stepped-tree");
    let runner = answering(&scratch, &json::dump(&Value::Array(listed)), "[]");
    let counted: Vec<&str> = runner
        .cases()
        .unwrap()
        .iter()
        .filter(|case| case.exhaustive && case.step.is_some())
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(
        counted,
        ["loss-safety-init", "join-prefix-saturation-safety"]
    );
}

/// The texts of a case that counts under its step are read by name: the runner's named form
/// holds no statement of a step, so the case it lists reads as no exhaustive check there, and
/// the reader takes that mark from the case's entry of the fields listing and compares every
/// other field. A reader that compares the mark ends this read as a crash for cases that
/// differ in nothing the named form states. The fields form holds no input text and no module,
/// as the runner's does, and each case's texts stand in the named reply alone, so a reader
/// that returns the texts of the fields entry, or of another case, returns other texts.
#[test]
fn the_texts_of_a_case_under_a_step_read_by_name_whatever_the_named_form_states_of_the_step() {
    let texts = |name: &str| {
        format!(r#""inputs": {{"{name}.qnt": "module {name} {{}}\n"}}, "module": "{name}""#)
    };
    let listed = |name: &str, step: &str, form: &str| {
        let members = format!(r#"{step}"extra": "  val {name} = y\n", {form}"#);
        case(name, "a", &members)
    };
    let (rooted, bare) = (r#""step": "rooted", "#, r#""inputs": {}, "module": null"#);
    let fields = format!(
        "[{}, {}]",
        listed("kept", "", bare),
        listed("whole", &format!(r#"{rooted}"stepped": {WHOLE}, "#), bare)
    );
    let scratch = Scratch::new("quint-cases-stepped-named");
    let runner = listing(&scratch, &fields);
    let named = [
        listed("kept", "", &texts("kept")),
        listed("whole", rooted, &texts("whole")),
    ];
    for (at, named) in named.iter().enumerate() {
        let file = scratch.0.join(format!("supervisor.case.{}", at + 1));
        fs::write(file, named).expect("the named case is written");
    }
    let cases = runner.cases().unwrap();
    let marks: Vec<_> = cases.iter().map(|case| case.exhaustive).collect();
    assert_eq!(marks, [true, true]);
    let chosen: Vec<&Listed> = cases.iter().collect();
    let read = runner.passing(&chosen).unwrap();
    let read: Vec<_> = read
        .into_iter()
        .map(|passing| (passing.extra, passing.inputs, passing.module))
        .collect();
    let expected = ["kept", "whole"].map(|name| {
        let input = (format!("{name}.qnt"), format!("module {name} {{}}\n"));
        (
            format!("  val {name} = y\n"),
            vec![input],
            Some(name.to_owned()),
        )
    });
    assert_eq!(read, expected);
    assert_eq!(
        starts(&scratch),
        [start("--fields"), start("--case kept --case whole")]
    );
}
