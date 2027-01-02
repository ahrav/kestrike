//! The registry `verification/quint/expected.json` names each case with its outcome, and a case's name
//! names its family. The cases hold the runner's declarations to both.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};
use std::sync::LazyLock;

use regex::Regex;

use super::case_tests::{array, count, object, text, texts};
use super::dispatch::{ORDER, family_names};
use super::*;
use crate::classes;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

/// `Born` represents one `families` entry in `tests/quint_starts/born_in_rust.json`, the list of the
/// families with no row recorded from the Python runner. `cases` is the count the entry states, which
/// the cases of this module hold to the runner's declarations; `tests/quint_starts/mod.rs` states what a
/// listed family owes.
pub(crate) struct Born {
    pub(crate) family: String,
    pub(crate) cases: usize,
    pub(crate) models: Vec<String>,
}

pub(crate) fn born() -> Vec<Born> {
    let list = include_str!("../../tests/quint_starts/born_in_rust.json");
    let list = json::parse_unique(list).unwrap();
    let row = |row: &Value| {
        let member = |key| object(row).get(key).unwrap();
        let cases = count(member("cases")).unwrap().to_string();
        Born {
            family: text(member("family")).into(),
            cases: cases.parse().unwrap(),
            models: texts(member("models")),
        }
    };
    let families = object(&list).get("families").unwrap();
    array(families).iter().map(row).collect()
}

pub(super) struct Added {
    pub(super) family: String,
    pub(super) name: String,
    /// `after` names a case in the same family, either from the recording or from another
    /// `added_cases.json` row.
    pub(super) after: String,
}

pub(super) static ADDED: LazyLock<Vec<Added>> = LazyLock::new(|| {
    let document = json::parse_unique(include_str!("added_cases.json")).unwrap();
    array(object(&document).get("cases").unwrap())
        .iter()
        .map(|row| {
            let member = |key| text(object(row).get(key).unwrap()).to_owned();
            Added {
                family: member("family"),
                name: member("name"),
                after: member("after"),
            }
        })
        .collect()
});

pub(super) fn added(name: &str) -> bool {
    ADDED.iter().any(|case| case.name == name)
}

const REGISTRY: &str = include_str!("../../../../verification/quint/expected.json");

/// `owner` returns the family that a case's name names: the family whose name and a hyphen start
/// it, `capture` for the two cases of that family's counterexample, and otherwise `session`,
/// whose cases stand without a prefix.
fn owner(name: &str) -> &'static str {
    let prefixed = |family: &&str| {
        name.strip_prefix(family)
            .is_some_and(|s| s.starts_with('-'))
    };
    let mut owners = family_names().filter(prefixed);
    let owner = owners.next();
    assert!(owners.next().is_none(), "ambiguous family for {name}");
    let bare = match name {
        "cxT1" | "cxT1-reachable" => "capture",
        _ => "session",
    };
    owner.unwrap_or(bare)
}

fn source() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

/// The families of the registry's case names are the families of each table, the listing holds
/// each case under the family its name names, and the modules generate their cases in the order
/// of [`ORDER`], each module's cases together.
#[test]
fn each_table_holds_the_families_that_the_registry_s_case_names_name() {
    let pin = json::parse_unique(REGISTRY).unwrap();
    let pinned = object(object(&pin).get("cases").unwrap()).iter();
    let wanted: BTreeSet<_> = pinned
        .map(|(name, _)| owner(name.to_str().unwrap()))
        .collect();
    let tables = [
        ("DISPATCH", DISPATCH.0.iter().map(|r| r.0).collect()),
        ("ORDER", family_names().collect()),
        ("RUN_TABLE", RUN_TABLE.to_vec()),
    ];
    for (table, mut names) in tables as [(&str, Vec<&str>); 3] {
        names.sort_unstable();
        assert!(names.iter().eq(&wanted), "{table}: {names:?}");
    }
    assert!(DISPATCH.0.windows(2).all(|pair| pair[0].0 < pair[1].0));

    let generated = DISPATCH.cases(&source()).unwrap();
    let mut modules = Vec::new();
    for f in generated.iter().map(Case::fields) {
        assert_eq!(f.family, owner(&f.name), "{}", f.name);
        let group = ORDER.iter().find(|g| g.contains(&f.family.as_str()));
        modules.push(group.unwrap()[0]);
    }
    modules.dedup();
    let order = "session detect tenure prefix coverage capture preserve suffix fill watchdog put \
                 identity board read burst escrow mempool custody settle episode claims pool gate \
                 grace window visit reclaim extent watermark loss lookup allowance report creation \
                 endbind standbys parked register marklog mint saturation keyops join binder overlap starting \
                 siblings reopen payload rewrite tail displaced shell following tails";
    assert_eq!(modules, order.split(' ').collect::<Vec<_>>());
    for family in &born() {
        let own = generated.iter().map(Case::fields);
        let own = own.filter(|f| f.family == family.family).count();
        assert!(own > 0 && own == family.cases, "{}: {own}", family.family);
    }
    let mut once = BTreeSet::new();
    for case in &*ADDED {
        assert!(once.insert(&case.name), "{} has two rows", case.name);
        let at = generated.iter().position(|c| c.fields().name == case.name);
        let at = at.unwrap_or_else(|| panic!("no case is named {}", case.name));
        let ahead = generated[..at].last().map(|c| c.fields().name.as_str());
        assert_eq!(ahead, Some(case.after.as_str()), "{}", case.name);
        assert_eq!(generated[at].fields().family, case.family, "{}", case.name);
    }
}

#[test]
fn the_registry_and_the_models_on_disk_hold_each_listed_count_and_file() {
    let pin = json::parse_unique(REGISTRY).unwrap();
    let member = |key| object(&pin).get(key).unwrap();
    let mut tests: Vec<&str> = array(member("tests")).iter().map(text).collect();
    let cases = object(member("cases")).iter();
    let mut cases: Vec<&str> = cases.map(|(name, _)| name.to_str().unwrap()).collect();
    let generated = DISPATCH.cases(&source()).unwrap();
    let mut names: Vec<&str> = generated.iter().map(|c| c.fields().name.as_str()).collect();
    for held in [&mut tests, &mut cases, &mut names] {
        held.sort_unstable();
    }
    assert_eq!(tests, names);
    assert_eq!(cases, names);
    let mut models = Vec::new();
    for family in born() {
        let prefix = format!("{}-", family.family);
        let own = generated.iter().map(Case::fields);
        let own = own.filter(|f| f.family == family.family);
        assert!(own.clone().all(|f| f.name.starts_with(&prefix)), "{prefix}");
        let prefixed = names.iter().filter(|name| name.starts_with(&prefix));
        assert_eq!(
            (own.count(), prefixed.count()),
            (family.cases, family.cases)
        );
        for model in &family.models {
            assert!(source().join(model).is_file(), "{model}");
        }
        let read = READ.get(family.family.as_str()).cloned();
        models.push((family.family, family.models, read.unwrap_or_default()));
    }
    assert_eq!(own_models(&models), Ok(()));
    assert_eq!(unread(&source()), Vec::<String>::new());
}

/// A family's name, the `models` its list entry names and the model files its cases read.
type Models = (String, Vec<String>, BTreeSet<String>);

static READ: LazyLock<BTreeMap<String, BTreeSet<String>>> = LazyLock::new(|| {
    let mut read: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for case in DISPATCH.cases(&source()).unwrap() {
        let texts = DISPATCH.inputs(&case, &source()).unwrap();
        let names = texts.into_iter().map(|(name, _)| name);
        let models = names.filter(|name| name != "case.qnt" && name.ends_with(".qnt"));
        let family = case.fields().family.clone();
        read.entry(family).or_default().extend(models);
    }
    read
});

fn unread(directory: &Path) -> Vec<String> {
    let entries = fs::read_dir(directory).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let models: BTreeSet<String> = names.filter(|name| name.ends_with(".qnt")).collect();
    let read = |model: &String| READ.values().any(|models| models.contains(model));
    models.into_iter().filter(|model| !read(model)).collect()
}

#[test]
fn a_model_file_that_no_case_of_the_dispatch_reads_is_named() {
    let dir = Scratch::new("orphan-model");
    for entry in fs::read_dir(source()).unwrap() {
        fs::write(dir.0.join(entry.unwrap().file_name()), "").unwrap();
    }
    assert_eq!(unread(&dir.0), Vec::<String>::new());
    fs::write(dir.0.join("orphan.qnt"), "module orphan {}\n").unwrap();
    fs::write(dir.0.join("orphan.txt"), "").unwrap();
    fs::create_dir(dir.0.join("below")).unwrap();
    fs::write(dir.0.join("below/inner.qnt"), "").unwrap();
    assert_eq!(unread(&dir.0), ["orphan.qnt"]);
}

/// `own_models` accepts families whose listed models are `.qnt` file names of one path component, each
/// listed once across all families, and whose listed set equals the set the family's cases read.
fn own_models(families: &[Models]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for (family, listed, read) in families {
        for model in listed {
            let mut parts = Path::new(model).components();
            let parts = (parts.next(), parts.next());
            let single =
                matches!(parts, (Some(Component::Normal(part)), None) if part == model.as_str());
            if !single || !model.ends_with(".qnt") {
                return Err(format!("{family}: {model} is no model file name"));
            }
            if !seen.insert(model) {
                return Err(format!("{family}: {model} is listed twice"));
            }
        }
        let listed: BTreeSet<&String> = listed.iter().collect();
        if listed != read.iter().collect() {
            return Err(format!(
                "{family}: the list names {listed:?} and the cases read {read:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_listed_model_other_than_the_one_its_family_reads_is_refused() {
    fn row(family: &str, listed: &[&str], read: &[&str]) -> Models {
        let owned = |name: &&str| (*name).to_owned();
        let listed = listed.iter().map(owned).collect();
        (family.into(), listed, read.iter().map(owned).collect())
    }
    let own = ["starting.qnt"];
    let starting = |listed: &[&str]| row("starting", listed, &own);
    assert_eq!(own_models(&[]), Ok(()));
    assert_eq!(own_models(&[starting(&own)]), Ok(()));
    let pair = row("pair", &["b.qnt", "a.qnt"], &["a.qnt", "b.qnt"]);
    assert_eq!(own_models(&[starting(&own), pair]), Ok(()));
    let refused = |families: &[Models], words: &str| {
        let fault = own_models(families).unwrap_err();
        assert!(fault.contains(words), "{fault}");
    };
    let read = "starting: the list names";
    refused(&[starting(&["session.qnt"])], read);
    refused(&[starting(&[])], read);
    refused(&[starting(&["starting.qnt", "session.qnt"])], read);
    let twice = "starting.qnt is listed twice";
    refused(&[starting(&["starting.qnt", "starting.qnt"])], twice);
    let later = row("later", &own, &own);
    refused(&[starting(&own), later], &format!("later: {twice}"));
    for name in [
        "../quint/starting.qnt",
        "sub/starting.qnt",
        "/starting.qnt",
        "./starting.qnt",
        "starting.qnt/",
        "..",
        "starting",
    ] {
        let words = format!("starting: {name} is no model file name");
        refused(&[starting(&[name])], &words);
    }
}

fn outcome(case: &Case) -> String {
    let f = case.fields();
    let expected = match f.expected {
        Expected::Ok => "ok",
        Expected::Violation => "violation",
    };
    if f.command == Command::Tlc {
        let property = f
            .invariant
            .as_deref()
            .filter(|p| !p.is_empty())
            .or(f.temporal.as_deref())
            .unwrap();
        format!("{expected} {property}")
    } else {
        expected.into()
    }
}

fn compare(pin: &Object, cases: &[Case], registered: &[&str]) -> Result<(), String> {
    let mut pinned = BTreeMap::new();
    for (key, v) in pin.iter() {
        let name = key.to_str().unwrap();
        let family = owner(name);
        if registered.contains(&family) {
            pinned.insert(
                (family, name),
                text(object(v).get("outcome").unwrap()).to_owned(),
            );
        }
    }
    let mut generated = BTreeMap::new();
    for c in cases {
        let f = c.fields();
        assert!(
            generated
                .insert((f.family.as_str(), f.name.as_str()), outcome(c))
                .is_none()
        );
    }
    if generated == pinned {
        Ok(())
    } else {
        Err(format!(
            "generated {generated:?} differs from pin {pinned:?}"
        ))
    }
}

#[test]
fn registered_names_and_outcomes_match_the_tree_pin() {
    let pin = json::parse_unique(REGISTRY).unwrap();
    let registered: Vec<_> = DISPATCH.0.iter().map(|r| r.0).collect();
    compare(
        object(object(&pin).get("cases").unwrap()),
        &DISPATCH.cases(&source()).unwrap(),
        &registered,
    )
    .unwrap();
}

#[test]
fn the_pin_rejects_a_changed_outcome_a_missing_case_and_a_case_of_a_named_owner() {
    let mut f = CaseFields::new("cxT1");
    f.family = "capture".into();
    f.invariant = Some(String::new());
    f.temporal = Some("live".into());
    f.expected = Expected::Violation;
    let cases = [
        Case::try_from(f).unwrap(),
        forms::safety("capture").unwrap(),
        forms::typecheck("join").unwrap(),
    ];
    let names = ["cxT1-reachable", "capturex-new", "route-new", "typecheck"];
    assert_eq!(names.map(owner), ["capture", "session", "route", "session"]);
    let pin = r#"{"cxT1":{"outcome":"violation live"},"capture-safety":{"outcome":"ok safety"},"join-typecheck":{"outcome":"ok"},"capturex-new":{"outcome":"ok"},"route-new":{"outcome":"ok"}}"#;
    let check = |pin: &str, families: &[&str]| {
        let pin = json::parse_unique(pin).unwrap();
        compare(object(&pin), &cases, families)
    };
    let own = ["capture", "join"];
    check(pin, &own).unwrap();
    let outcome = pin.replace("violation live", "ok live");
    check(&outcome, &own).unwrap_err();
    let missing = pin.replace(r#""join-typecheck":{"outcome":"ok"},"#, "");
    check(&missing, &own).unwrap_err();
    check(pin, &["capture", "join", "route"]).unwrap_err();
    check(pin, &["capture", "join", "session"]).unwrap_err();
}

/// The values at the top of the modules of `code`, each name with its definition as words parted by one blank.
/// It reads the one form that every model here has: `val` or `temporal` two blanks deep, with its `=` on that line,
/// and each further line four blanks deep or more. A blank line ends no definition.
fn values(code: &str) -> BTreeMap<&str, String> {
    let mut held: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut open = None;
    for line in code.lines() {
        let declared = ["  val ", "  temporal "]
            .iter()
            .find_map(|head| line.strip_prefix(head))
            .and_then(|rest| rest.split_once('='));
        if let Some((name, body)) = declared {
            let name = name.split(':').next().unwrap().trim();
            held.insert(name, body.split_whitespace().collect());
            open = Some(name);
        } else if line.starts_with("    ") || line.trim().is_empty() {
            let body = open.and_then(|name| held.get_mut(name));
            body.into_iter()
                .for_each(|body| body.extend(line.split_whitespace()));
        } else {
            open = None;
        }
    }
    let joined = held.into_iter();
    joined.map(|(name, body)| (name, body.join(" "))).collect()
}

/// `other_forms` gives the line of each `val` or `temporal` of `code` with a capital first letter that stands in another
/// form than [`values`] reads, or under a name that an earlier line of `code` declares. A `pure val` is no clause.
fn other_forms(code: &str) -> Vec<String> {
    static CLAUSE: LazyLock<Regex> =
        LazyLock::new(|| classes::compiled(r"(\bpure\s+)?\b(val|temporal)\s+([A-Z][0-9A-Za-z_]*)"));
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for clause in CLAUSE.captures_iter(code) {
        if clause.get(1).is_some() {
            continue;
        }
        let at = clause.get(0).unwrap().start();
        let start = code[..at].rfind('\n').map_or(0, |feed| feed + 1);
        let (kind, name) = (&clause[2], clause.get(3).unwrap().as_str());
        let form = format!("  {kind} {name} =");
        let number = code[..at].matches('\n').count() + 1;
        if !code[start..].starts_with(&form) {
            found.push(format!("{number}: write `{form} ...`, with no type"));
        } else if !seen.insert(name) {
            found.push(format!("{number}: {name} is declared a second time"));
        }
    }
    found
}

/// `unbroken` names each clause of the model's `code` that no case shows to fail. A clause is a value with a capital
/// first letter. `broken` holds the names that a case violates: a clause needs its own there or, where its
/// definition is names joined by `and`, each of theirs. A name of another module, as `L::Kept`, needs its own
/// last part there, and its definition is looked for nowhere.
fn unbroken(code: &str, broken: &BTreeSet<&str>) -> Vec<String> {
    fn shown(
        name: &str,
        values: &BTreeMap<&str, String>,
        broken: &BTreeSet<&str>,
        above: &[&str],
    ) -> bool {
        if let Some((_, last)) = name.rsplit_once("::") {
            return broken.contains(last);
        }
        let named = |part: &str| {
            let plain = |c: char| c.is_alphanumeric() || "_:".contains(c);
            !part.is_empty() && part.chars().all(plain)
        };
        let joins = |body: &String| {
            let above = [above, &[name]].concat();
            let mut parts = body.split(" and ");
            parts.all(|part| named(part) && shown(part, values, broken, &above))
        };
        broken.contains(name) || !above.contains(&name) && values.get(name).is_some_and(joins)
    }
    let values = values(code);
    let clauses = values
        .keys()
        .filter(|name| name.starts_with(char::is_uppercase));
    let missing = clauses.filter(|name| !shown(name, &values, broken, &[]));
    missing.map(|name| (*name).to_owned()).collect()
}

/// `violated` gives, by family, the names that a TLC search of `cases` expects to be violated. A case of another
/// command searches nothing, whatever it declares.
fn violated(cases: &[Case]) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut broken: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let searches = cases.iter().map(Case::fields);
    let searches =
        searches.filter(|f| f.command == Command::Tlc && f.expected == Expected::Violation);
    for f in searches {
        let names = f.invariant.iter().chain(&f.temporal).map(String::as_str);
        broken.entry(&f.family).or_default().extend(names);
    }
    broken
}

/// `check_model` reads the model `path` from its whole text `raw` and names each clause that the check refuses:
/// one in a form that it does not read as `path:line: ...`, and one that no name of `broken` shows to fail as
/// `path: clause`.
fn check_model(path: &str, raw: &str, broken: &BTreeSet<&str>) -> Vec<String> {
    let code = forms::quint_code(raw);
    let odd = other_forms(&code).into_iter();
    let missing = unbroken(&code, broken).into_iter();
    odd.map(|line| format!("{path}:{line}"))
        .chain(missing.map(|clause| format!("{path}: {clause}")))
        .collect()
}

/// A case violates a clause where its invariant or its temporal property has the clause's name and its family reads
/// the clause's model. A name that models of two families share therefore counts for each of them apart, and one that
/// two models of one family share counts once.
#[test]
fn each_clause_of_a_model_has_a_case_that_violates_it_or_joins_values_that_have_one() {
    let cases = DISPATCH.cases(&source()).unwrap();
    let broken = violated(&cases);
    let models: BTreeSet<&String> = READ.values().flatten().collect();
    let mut refused = Vec::new();
    for model in models {
        let readers = READ.iter().filter(|(_, read)| read.contains(model));
        let names = readers.filter_map(|(family, _)| broken.get(family.as_str()));
        let names = names.flatten().copied().collect();
        let raw = fs::read_to_string(source().join(model)).unwrap();
        refused.extend(check_model(model, &raw, &names));
    }
    assert_eq!(
        refused,
        Vec::<String>::new(),
        "a line number names a clause in a form that this check does not read; no case violates each other one, and \
         one that joins others passes where each has a case, written `a and b`"
    );
}

/// The clauses that [`check_model`] refuses in a made model where `broken` are violated, its other findings whole.
fn refused(model: &str, broken: &[&str]) -> Vec<String> {
    let found = check_model("made.qnt", model, &broken.iter().copied().collect());
    let clause = |line: String| {
        line.strip_prefix("made.qnt: ")
            .map(str::to_owned)
            .unwrap_or(line)
    };
    found.into_iter().map(clause).collect()
}

#[test]
fn a_clause_that_no_case_violates_is_named_and_one_that_joins_violated_values_is_not() {
    let model = "module made {\n  val Kept = a == b\n  /// What it says.\n  val low = true\n  \
                 val Joined = other::Kept\n    and low\n  temporal Ends = always(a)\n  \
                 val Spread =\n    a == b and\n      b == c\n  val Pair =\n    Kept and low\n  \
                 def Helper(x: int): bool = x > 0\n}\n";
    let names = |broken: &[&str]| refused(model, broken);
    assert_eq!(names(&[]), ["Ends", "Joined", "Kept", "Pair", "Spread"]);
    assert_eq!(names(&["Kept", "Ends", "Spread"]), ["Joined", "Pair"]);
    assert_eq!(
        names(&["low", "Ends", "Spread"]),
        ["Joined", "Kept", "Pair"]
    );
    assert_eq!(names(&["Joined"]), ["Ends", "Kept", "Pair", "Spread"]);
    assert_eq!(names(&["Kept", "low", "Ends", "Spread"]), [""; 0]);
}

/// Each row is a model's text, the names that its family's cases violate and the clauses that the check names.
#[test]
fn a_clause_takes_no_evidence_from_a_comment_another_module_or_a_part_of_its_text() {
    let rows: [(&str, &str, &[&str], &[&str]); 7] = [
        (
            "a name in a comment is no clause",
            "  val Kept = a\n  /*\n  val Phantom = false\n  */\n",
            &["Kept"],
            &[],
        ),
        (
            "a copy in a comment is not the clause's definition",
            "  val Kept = a\n  val Fresh = b <= 3\n  /*\n  val Fresh = Kept\n  */\n",
            &["Kept"],
            &["Fresh"],
        ),
        (
            "a definition goes on behind a blank line",
            "  val Kept = a\n  val More = Kept\n\n    and b <= 3\n",
            &["Kept"],
            &["More"],
        ),
        (
            "a name of another module is not the one of this file",
            "  val low = b\n  val Kept = low\n  val Pair = L::Kept and low\n",
            &["low"],
            &["Pair"],
        ),
        (
            "a clause that joins another module's of its own name",
            "  val low = b\n  val HostLoss = L::HostLoss and low\n",
            &["low"],
            &["HostLoss"],
        ),
        (
            "two values that lead to each other",
            "  val A = b\n  val b = A\n",
            &[],
            &["A"],
        ),
        (
            "a join in the other form is refused",
            "  val low = b\n  val Kept = and { low, low }\n",
            &["low"],
            &["Kept"],
        ),
    ];
    for (what, model, broken, named) in rows {
        assert_eq!(refused(model, broken), named, "{what}");
    }
}

#[test]
fn a_clause_in_a_form_that_the_check_does_not_read_is_named_with_its_line() {
    let rows = [
        ("  val Split: bool\n    = a <= 3\n", "  val Split ="),
        ("  val Split\n    = a <= 3\n", "  val Split ="),
        ("    val Deep = a <= 3\n", "  val Deep ="),
        ("val Flat = a <= 3\n", "  val Flat ="),
        ("  val Free: Set[int] = st.free\n", "  val Free ="),
        (
            "  val low = a   temporal Beside = b\n",
            "  temporal Beside =",
        ),
    ];
    for (text, form) in rows {
        let model = format!("module made {{\n{text}}}\n");
        assert_eq!(
            refused(&model, &["Free"]),
            [format!("made.qnt:2: write `{form} ...`, with no type")],
            "{text}"
        );
    }
    let twice = "module a {\n  val Kept = a\n}\nmodule b {\n  val Kept = b\n}\n";
    assert_eq!(
        refused(twice, &["Kept"]),
        ["made.qnt:5: Kept is declared a second time"]
    );
    assert_eq!(refused("  pure val LIMIT: int = 3\n", &[]), [""; 0]);
}

/// A search that finds nothing and a command that searches nothing are both no evidence.
#[test]
fn a_case_that_finds_no_violation_by_a_search_shows_no_clause() {
    let declared = |command, expected| {
        let mut f = CaseFields::new("capture-odd");
        f.family = "capture".into();
        f.invariant = Some("Kept".into());
        f.expected = expected;
        f.command = command;
        Case::try_from(f).unwrap()
    };
    let search = [declared(Command::Tlc, Expected::Violation)];
    assert_eq!(violated(&search)["capture"], BTreeSet::from(["Kept"]));
    for (command, expected) in [
        (Command::Tlc, Expected::Ok),
        (Command::Typecheck, Expected::Violation),
    ] {
        assert!(violated(&[declared(command, expected)]).is_empty());
    }
}
