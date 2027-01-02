//! Each case plants one change in the committed registry, the runner's case list or a copy of the
//! committed `tla/` directory. Each case asserts the expected outcome; refusal cases also check the
//! rule's diagnostic. The committed arrangement, which meets the contract, is the control every
//! planted change departs from, and a case whose assertion is a pass or a class other than a tool
//! failure states its own control.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{Basis, contract, profile_cases, static_contract};
use crate::genmc::refusal::{Code, Error};
use crate::json::{Object, Value};
use crate::judge_tlc::{Model, model_digests, registry};
use crate::paths::tests::Scratch;
use crate::python;
use crate::text::Text;
use crate::tla_check::{self, Case};

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn source() -> PathBuf {
    top().join("tla")
}

struct Committed {
    registry: Object,
    models: Vec<Model>,
}

static COMMITTED: LazyLock<Committed> = LazyLock::new(|| Committed {
    registry: registry(&top()).expect("the committed registry reads").0,
    models: model_digests(&top()).expect("the committed models read"),
});

fn text(item: &str) -> Value {
    Value::String(Text::from(item))
}

fn texts(items: &[&str]) -> Value {
    Value::Array(items.iter().map(|item| text(item)).collect())
}

fn changed(change: impl FnOnce(&mut Object)) -> Object {
    let mut declared = COMMITTED.registry.clone();
    change(&mut declared);
    declared
}

fn inner<'o>(object: &'o mut Object, key: &str) -> &'o mut Object {
    match object.get_mut(key) {
        Some(Value::Object(inner)) => inner,
        _ => panic!("{key} holds no object"),
    }
}

fn list<'o>(object: &'o mut Object, key: &str) -> &'o mut Vec<Value> {
    match object.get_mut(key) {
        Some(Value::Array(items)) => items,
        _ => panic!("{key} holds no list"),
    }
}

fn without(items: &mut Vec<Value>, item: &str) {
    let at = items
        .iter()
        .position(|held| *held == text(item))
        .expect("the item stands");
    items.remove(at);
}

/// Panics if the runner has no case named `name`.
fn replaced(name: &str, change: impl FnOnce(&mut Case)) -> Vec<Case> {
    let mut cases = tla_check::cases();
    let case = cases
        .iter_mut()
        .find(|case| case.name == name)
        .expect("the case stands");
    change(case);
    cases
}

fn committed_text(name: &str) -> String {
    fs::read_to_string(source().join(name)).expect("the committed file reads")
}

/// Panics unless `from` occurs exactly once in the committed file `name`.
fn edited(name: &str, from: &str, to: &str) -> Entry {
    let committed = committed_text(name);
    assert_eq!(committed.matches(from).count(), 1, "{name}: {from:?}");
    Entry::Bytes(committed.replacen(from, to, 1).into_bytes())
}

/// An `Entry` specifies how a test populates one path in its `tla/` copy.
enum Entry {
    Bytes(Vec<u8>),
    Absent,
    Directory,
}

/// A `Tree` is a scratch top whose `tla/` holds the committed `.tla`, `.cfg` and `check.py` files with
/// each planted entry in place of the committed one.
struct Tree {
    _scratch: Scratch,
    top: PathBuf,
}

impl Tree {
    fn new(entries: &[(&str, Entry)]) -> Self {
        let scratch = Scratch::new("judge-tlc-contract");
        let top = scratch.0.clone();
        let folder = top.join("tla");
        DirBuilder::new()
            .mode(0o700)
            .create(&folder)
            .expect("the tla folder is made");
        let mut files: BTreeMap<String, Vec<u8>> = fs::read_dir(source())
            .expect("the committed tla folder lists")
            .map(|entry| entry.expect("the committed tla folder lists").file_name())
            .filter_map(|name| name.into_string().ok())
            .filter(|name| name.ends_with(".tla") || name.ends_with(".cfg") || name == "check.py")
            .map(|name| {
                let bytes = fs::read(source().join(&name)).expect("the committed file reads");
                (name, bytes)
            })
            .collect();
        for (name, entry) in entries {
            match entry {
                Entry::Bytes(bytes) => {
                    files.insert((*name).to_owned(), bytes.clone());
                }
                Entry::Absent | Entry::Directory => {
                    files.remove(*name);
                }
            }
        }
        for (name, bytes) in files {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(folder.join(name))
                .and_then(|mut file| file.write_all(&bytes))
                .expect("the planted file is written");
        }
        for (name, entry) in entries {
            if matches!(entry, Entry::Directory) {
                DirBuilder::new()
                    .mode(0o700)
                    .create(folder.join(name))
                    .expect("the planted directory is made");
            }
        }
        Self {
            _scratch: scratch,
            top,
        }
    }

    fn source(&self) -> PathBuf {
        self.top.join("tla")
    }

    fn models(&self) -> Vec<Model> {
        model_digests(&self.top).expect("the planted models read")
    }
}

/// A `Planted` arrangement replaces the committed registry, case list or source where its field is
/// set, and leaves out the rules on the `cases` map where `unpinned` holds.
#[derive(Default)]
struct Planted {
    registry: Option<Object>,
    cases: Option<Vec<Case>>,
    tree: Option<Tree>,
    unpinned: bool,
}

impl Planted {
    fn registry(registry: Object) -> Self {
        Self {
            registry: Some(registry),
            ..Self::default()
        }
    }

    fn cases(cases: Vec<Case>) -> Self {
        Self {
            cases: Some(cases),
            ..Self::default()
        }
    }

    fn tree(entries: &[(&str, Entry)]) -> Self {
        Self {
            tree: Some(Tree::new(entries)),
            ..Self::default()
        }
    }

    fn unpinned(self) -> Self {
        Self {
            unpinned: true,
            ..self
        }
    }

    fn run(&self) -> Result<BTreeMap<String, Basis>, Error> {
        self.call(|registry, cases, models, source| {
            static_contract(registry, cases, models, source, !self.unpinned)
        })
    }

    fn call<T>(&self, apply: impl FnOnce(&Object, &[Case], &[Model], &Path) -> T) -> T {
        let registry = self.registry.as_ref().unwrap_or(&COMMITTED.registry);
        let cases = self.cases.clone().unwrap_or_else(tla_check::cases);
        match &self.tree {
            Some(tree) => apply(registry, &cases, &tree.models(), &tree.source()),
            None => apply(registry, &cases, &COMMITTED.models, &source()),
        }
    }

    fn refused(&self) -> String {
        refusal(self.run())
    }
}

fn refusal<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Refusal(refusal)) if refusal.code() == Code::ToolFailure => {
            refusal.reason().to_owned()
        }
        other => panic!("no tool failure: {other:?}"),
    }
}

fn no_baseline(case: &str, property: &str) -> String {
    format!(
        "{case} has no passing baseline that checks {property} at its module, base, specification, \
         settings, symmetry, configuration and tier"
    )
}

fn basis(baseline: &str, mutated: &[&str]) -> Basis {
    Basis {
        baseline: baseline.to_owned(),
        mutated: mutated.iter().map(|&action| action.to_owned()).collect(),
    }
}

fn kill_names(cases: &[Case]) -> BTreeSet<String> {
    cases
        .iter()
        .filter(|case| {
            tla_check::killing(case)
                .expect("the committed cases read")
                .is_some()
        })
        .map(|case| case.name.clone())
        .collect()
}

#[test]
fn the_committed_tree_meets_the_contract_with_a_basis_for_every_kill_case() {
    let found = Planted::default().run().expect("the committed tree passes");
    let kills = kill_names(&tla_check::cases());
    assert_eq!(kills.len(), 113);
    assert_eq!(found.keys().cloned().collect::<BTreeSet<_>>(), kills);
    for (name, expected) in [
        ("provider-statement-false", basis("device", &["OldServe"])),
        ("commit-after-one-root", basis("device", &["Commit"])),
        (
            "cold-reset-skips-failing-verification",
            basis("cold-reset-verify-fault", &["CompleteClear"]),
        ),
        (
            "cold-reset-skips-verification",
            basis("cold-reset", &["CompleteClear"]),
        ),
        (
            "cold-reset-skips-second-survey",
            basis("cold-reset", &["FinishSurvey"]),
        ),
        (
            "cold-reset-overruns-clear",
            basis("cold-reset", &["IssueClear"]),
        ),
        (
            "cold-reset-opens-after-one-root",
            basis("cold-reset", &["RootWritten"]),
        ),
        (
            "reopen-drops-verifying-name",
            basis("reopen-safety", &["Inspect"]),
        ),
        (
            "reopen-names-under-hold",
            basis("reopen-safety", &["AckWrite", "StaleWrite"]),
        ),
        (
            "reopen-later-refusal-reads-moved",
            basis("reopen-safety", &["StaleWrite"]),
        ),
        (
            "reopen-later-ask-encoded-anew",
            basis("reopen-safety", &["SilentWrite", "ThrottleWrite"]),
        ),
        ("open-skips-label-compare", basis("device", &["Admit"])),
        ("attach-keeps-old-tenure", basis("device", &["Attach"])),
        ("exclude-keeps-binding", basis("recovery", &["Exclude"])),
        ("successor-keeps-label", basis("device", &["Succeed"])),
        (
            "loss-uses-earlier-park",
            basis("device-loss-instance", &["ClaimOpened"]),
        ),
        (
            "loss-takes-stopped-instance",
            basis("device-loss-instance", &["ClaimInstance"]),
        ),
        (
            "loss-ignores-receipt-mark",
            basis("device-loss-instance", &["ReadSuccessor"]),
        ),
        (
            "loss-successor-without-version",
            basis("device-loss-instance", &["CommitSuccessor"]),
        ),
        (
            "loss-names-old-after-commit",
            basis("device-loss-instance", &["OldSend"]),
        ),
        (
            "loss-crosses-without-wait",
            basis("device-loss-instance", &["CrossNew"]),
        ),
        (
            "loss-crosses-without-wait-dwelled",
            basis("device-loss-dwelled", &["CrossNew"]),
        ),
        (
            "loss-writes-pending-before-wait",
            basis("device-loss-instance", &["WritePending"]),
        ),
        (
            "admit-over-share",
            basis("identity-share-of-one", &["Admit", "Refuse"]),
        ),
        (
            "admit-over-put-cap",
            basis("identity-put-caps", &["Admit", "Refuse"]),
        ),
        ("replay-without-watermark", basis("identity", &["Replay"])),
        (
            "replay-without-epoch",
            basis("identity", &["Conflict", "Replay", "UnknownAnswer"]),
        ),
        ("result-after-replacement", basis("identity", &["End"])),
        (
            "data-after-end",
            basis(
                "put",
                &[
                    "CAck",
                    "CCancel",
                    "CError",
                    "CExpire",
                    "CNicReturn",
                    "CResult",
                ],
            ),
        ),
    ] {
        assert_eq!(found[name], expected, "{name}");
    }
    assert_eq!(Planted::default().unpinned().run().ok(), Some(found));
}

/// The contract reports each repeated case name once, in sorted order, before checking tiers.
#[test]
fn a_case_name_the_runner_repeats_is_drift() {
    let mut cases = tla_check::cases();
    let again: Vec<Case> = cases
        .iter()
        .filter(|case| ["put", "identity"].contains(&case.name.as_str()))
        .cloned()
        .collect();
    cases.extend(again.iter().cloned());
    cases.extend(again);
    cases[0].tier = "nightly".to_owned();
    assert_eq!(
        Planted::cases(cases).refused(),
        "the runner names the cases ['identity', 'put'] more than once"
    );
}

/// A case in a tier no profile runs is drift naming the case and the tier's `repr`.
#[test]
fn a_tier_no_profile_runs_is_drift() {
    let cases = replaced("admit-over-share", |case| {
        "nightly".clone_into(&mut case.tier)
    });
    assert_eq!(
        Planted::cases(cases).unpinned().refused(),
        "admit-over-share: no profile runs the tier 'nightly'"
    );
}

/// Pinned validation refuses a missing `cases` section, an array, and an object with missing or extra
/// case names; unpinned validation accepts each of those registries.
#[test]
fn the_cases_section_names_each_runner_case_once_when_pinned() {
    let stray = changed(|declared| {
        let put = inner(declared, "cases").get("put").cloned();
        inner(declared, "cases").insert("stray", put.expect("put stands"));
    });
    for (declared, sentence) in [
        (
            changed(|declared| {
                declared.remove("cases");
            }),
            "the registry's cases is None, not a JSON object",
        ),
        (
            changed(|declared| declared.insert("cases", Value::Array(Vec::new()))),
            "the registry's cases is [], not a JSON object",
        ),
        (
            changed(|declared| {
                inner(declared, "cases").remove("put");
            }),
            "the registry's cases omit ['put'] and add []",
        ),
        (stray, "the registry's cases omit [] and add ['stray']"),
    ] {
        assert_eq!(Planted::registry(declared.clone()).refused(), sentence);
        assert!(
            Planted::registry(declared).unpinned().run().is_ok(),
            "{sentence}"
        );
    }
}

/// The contract checks `target` only for cases with a mutation, so a missing target of `put` passes.
#[test]
fn each_configuration_is_a_base_and_each_base_and_mutation_target_is_in_the_source() {
    let extra = Entry::Bytes(committed_text("Lifecycle.cfg").into_bytes());
    for (entries, sentence) in [
        (
            vec![("Extra.cfg", extra)],
            "Extra.cfg is the base of no case",
        ),
        (
            vec![("Lifecycle.cfg", Entry::Absent)],
            "put: the source holds no Lifecycle.cfg",
        ),
        (
            vec![("Recovery.tla", Entry::Absent)],
            "successor-before-exclusion: the source holds no Recovery.tla",
        ),
    ] {
        assert_eq!(Planted::tree(&entries).refused(), sentence);
        assert_eq!(Planted::tree(&entries).unpinned().refused(), sentence);
    }
    let cases = replaced("put", |case| "Missing.cfg".clone_into(&mut case.base));
    assert_eq!(
        Planted::cases(cases).unpinned().refused(),
        "put: the source holds no Missing.cfg"
    );
    let cases = replaced("admit-over-share", |case| {
        "Missing.tla".clone_into(&mut case.target);
    });
    assert_eq!(
        Planted::cases(cases).unpinned().refused(),
        "admit-over-share: the source holds no Missing.tla"
    );
    let cases = replaced("put", |case| "Missing.tla".clone_into(&mut case.target));
    assert!(Planted::cases(cases).run().is_ok());
}

/// Pinned validation refuses an `outcome` that differs from the runner's; unpinned validation accepts
/// the mismatch.
#[test]
fn the_entries_of_the_cases_map_are_checked_when_pinned() {
    let declared = changed(|declared| {
        let entry = inner(inner(declared, "cases"), "NoPublication");
        entry.insert("outcome", text(&tla_check::violation("NoFailure")));
    });
    assert_eq!(
        Planted::registry(declared.clone()).refused(),
        "NoPublication: the registry declares outcome 'Error: Invariant NoFailure is violated.', \
         the runner 'Error: Invariant NoPublication is violated.'"
    );
    assert!(Planted::registry(declared).unpinned().run().is_ok());
}

/// When a `models` value has a type other than list, the diagnostic includes the Python `repr` of the
/// entire `models` object.
#[test]
fn the_models_section_is_an_object_of_lists() {
    let nulled = changed(|declared| inner(declared, "models").insert("Recovery.tla", Value::Null));
    let mut models = match nulled.get("models") {
        Some(Value::Object(models)) => models.clone(),
        _ => panic!("models holds no object"),
    };
    let held = format!(
        "the registry's models {} hold a value that is no JSON list",
        python::repr(&Value::Object(models.clone()))
    );
    assert!(held.contains("'Recovery.tla': None"), "{held}");
    for (declared, sentence) in [
        (
            changed(|declared| {
                declared.remove("models");
            }),
            "the registry's models is None, not a JSON object".to_owned(),
        ),
        (
            changed(|declared| declared.insert("models", Value::Array(Vec::new()))),
            "the registry's models is [], not a JSON object".to_owned(),
        ),
        (nulled, held),
    ] {
        assert_eq!(Planted::registry(declared).refused(), sentence);
    }
    models.insert("Recovery.tla", Value::Array(Vec::new()));
    let emptied = changed(|declared| declared.insert("models", Value::Object(models)));
    assert!(Planted::registry(emptied).refused().starts_with(
        "the registry's models for Recovery.tla omit the Safety conjuncts ['XBeforeV',"
    ));
}

/// Validation reports the first failing module in name order. For invalid UTF-8, duplicate
/// definitions, or invalid `Safety` conjuncts, the diagnostic names the file. The module reader
/// treats lone carriage returns as line feeds.
#[test]
fn each_modules_safety_is_read_from_its_bytes_in_name_order() {
    let identity = committed_text("Identity.tla");
    let mut undecodable = identity.clone().into_bytes();
    undecodable.push(0xff);
    let twice = edited("Identity.tla", "\nInit ==", "\nOne == 1\nOne == 2\nInit ==");
    let bracketed = edited("Identity.tla", " /\\ PutCaps /\\", " /\\ (PutCaps) /\\");
    let device = edited("Device.tla", "\nInit ==", "\nOne == 1\nOne == 2\nInit ==");
    for (entries, sentence) in [
        (
            vec![("Identity.tla", Entry::Bytes(undecodable))],
            format!(
                "Identity.tla: the bytes are not UTF-8 from byte {}",
                identity.len()
            ),
        ),
        (
            vec![("Identity.tla", twice)],
            "Identity.tla: the module defines One twice".to_owned(),
        ),
        (
            vec![("Identity.tla", bracketed)],
            "Identity.tla: Safety conjunct '(PutCaps)' is not a bare definition name".to_owned(),
        ),
    ] {
        assert_eq!(Planted::tree(&entries).unpinned().refused(), sentence);
    }
    let both = [
        (
            "Identity.tla",
            edited("Identity.tla", "\nInit ==", "\nTwo == 1\nTwo == 2\nInit =="),
        ),
        ("Device.tla", device),
    ];
    assert_eq!(
        Planted::tree(&both).unpinned().refused(),
        "Device.tla: the module defines One twice"
    );
    let returns = identity.replace('\n', "\r");
    assert_ne!(returns, identity);
    let planted = Planted::tree(&[("Identity.tla", Entry::Bytes(returns.into_bytes()))]);
    assert!(planted.run().is_ok());
}

/// The registry's `models` section must name exactly the models that define `Safety`. The suffix ` in
/// another order` marks the same items in different orders. An extra copy of a conjunct produces
/// `omit the Safety conjuncts [] and add []`.
#[test]
fn the_models_lists_equal_each_models_safety_conjuncts() {
    let recovery = |change: fn(&mut Vec<Value>)| {
        changed(|declared| change(list(inner(declared, "models"), "Recovery.tla")))
    };
    for (declared, sentence) in [
        (
            recovery(|items| items.reverse()),
            "the registry's models for Recovery.tla omit the Safety conjuncts [] and add [] in \
             another order",
        ),
        (
            recovery(|items| items.push(text("XBeforeV"))),
            "the registry's models for Recovery.tla omit the Safety conjuncts [] and add []",
        ),
        (
            changed(|declared| without(list(inner(declared, "models"), "Identity.tla"), "PutCaps")),
            "the registry's models for Identity.tla omit the Safety conjuncts ['PutCaps'] and add []",
        ),
        (
            changed(|declared| inner(declared, "models").insert("LifecycleMC.tla", texts(&["X"]))),
            "the registry's models for LifecycleMC.tla omit the Safety conjuncts [] and add ['X']",
        ),
        (
            changed(|declared| inner(declared, "models").insert("LifecycleMC.tla", texts(&[]))),
            "the registry's models name ['Device.tla', 'Identity.tla', 'Lifecycle.tla', \
             'LifecycleMC.tla', 'LossFence.tla', 'Recovery.tla'], the models that define Safety are \
             ['Device.tla', 'Identity.tla', 'Lifecycle.tla', 'LossFence.tla', 'Recovery.tla']",
        ),
    ] {
        assert_eq!(Planted::registry(declared).refused(), sentence);
    }
    let entries = [(
        "Identity.tla",
        edited("Identity.tla", " /\\ PutCaps /\\", " /\\"),
    )];
    assert_eq!(
        Planted::tree(&entries).refused(),
        "the registry's models for Identity.tla omit the Safety conjuncts [] and add ['PutCaps']"
    );
}

/// Inside the block of rules, an error of class `Value` or `Os` becomes a tool failure with its
/// sentence, and an error of class `Type` or `Runtime` passes on unchanged. Mutually incomparable
/// `models` items raise the `Type` error; comparable items that differ from the `Safety` conjuncts in
/// value or order cause a tool failure.
#[test]
fn value_and_os_errors_become_drift_and_type_and_runtime_errors_pass_on() {
    let unordered = changed(|declared| {
        let items = Value::Array(vec![Value::Integer(1u64.into()), text("a")]);
        inner(declared, "models").insert("Recovery.tla", items);
    });
    assert!(matches!(
        Planted::registry(unordered).run(),
        Err(Error::Type(_))
    ));
    let ordered =
        changed(|declared| inner(declared, "models").insert("Recovery.tla", texts(&["a"])));
    assert!(
        Planted::registry(ordered)
            .refused()
            .starts_with("the registry's models for Recovery.tla omit")
    );
    let cases = replaced("data-after-end", |case| {
        case.settings = vec![("Bad-Name".to_owned(), "1".to_owned())];
    });
    assert!(matches!(
        Planted::cases(cases.clone()).run(),
        Err(Error::Runtime(_))
    ));
    assert!(matches!(
        Planted::cases(cases).unpinned().run(),
        Err(Error::Runtime(_))
    ));
    let selecting = Planted::tree(&[(
        "Lifecycle.cfg",
        edited(
            "Lifecycle.cfg",
            "SPECIFICATION Spec",
            "SPECIFICATION FairSpec",
        ),
    )]);
    assert_eq!(
        selecting.refused(),
        "put: the configuration selects ['SPECIFICATION FairSpec'], not SPECIFICATION Spec alone"
    );
    let tree = Tree::new(&[("Lifecycle.cfg", Entry::Directory)]);
    let read = static_contract(
        &COMMITTED.registry,
        &tla_check::cases(),
        &COMMITTED.models,
        &tree.source(),
        true,
    );
    assert_eq!(
        refusal(read),
        format!(
            "[Errno 21] Is a directory: '{}'",
            tree.source().join("Lifecycle.cfg").display()
        )
    );
}

/// `put` is the one baseline of `data-after-end`; changing any one field the baseline rule reads on
/// `put` leaves `data-after-end` without a baseline. Settings compare as a map, so `admit-over-share`
/// with its settings reversed keeps `identity-share-of-one`, and one changed value loses it.
#[test]
fn a_baseline_shares_the_kill_cases_shape_tier_and_statements_and_completes_unmutated() {
    let changes: [fn(&mut Case); 9] = [
        |put| put.mutation = Some(("TypeOK ==".to_owned(), "TypeOK ==".to_owned())),
        |put| put.expected = tla_check::violation("NoPublication"),
        |put| "scheduled".clone_into(&mut put.tier),
        |put| "Lifecycle".clone_into(&mut put.module),
        |put| "Identity.cfg".clone_into(&mut put.base),
        |put| "FairSpec".clone_into(&mut put.spec),
        |put| put.settings = vec![("Get".to_owned(), "FALSE".to_owned())],
        |put| put.symmetry = true,
        |put| "CONSTANT Cover <- EachRange\n".clone_into(&mut put.extra),
    ];
    for change in changes {
        assert_eq!(
            Planted::cases(replaced("put", change)).unpinned().refused(),
            no_baseline("data-after-end", "NoDataAfterEnd")
        );
    }
    let reversed = replaced("admit-over-share", |case| case.settings.reverse());
    let found = Planted::cases(reversed)
        .unpinned()
        .run()
        .expect("the reversed settings pass");
    assert_eq!(found["admit-over-share"].baseline, "identity-share-of-one");
    let shared = replaced("admit-over-share", |case| {
        for (name, value) in &mut case.settings {
            if name == "Share" {
                "2".clone_into(value);
            }
        }
    });
    assert_eq!(
        Planted::cases(shared).unpinned().refused(),
        no_baseline("admit-over-share", "Capacity")
    );
}

/// A baseline checks an invariant kill's property among its invariants or through `Safety` when the
/// target's `Safety` holds it, and an action-property kill's property among its properties.
#[test]
fn a_baseline_checks_the_killing_property_in_the_kills_kind() {
    let changes: [fn(&mut Case); 2] = [
        |put| put.invariant = Some("PublishedComplete".to_owned()),
        |put| put.invariant = Some("TypeOK".to_owned()),
    ];
    for change in changes {
        assert_eq!(
            Planted::cases(replaced("put", change)).unpinned().refused(),
            no_baseline("data-after-end", "NoDataAfterEnd")
        );
    }
    let outside_safety = |extra: &str| {
        let extra = extra.to_owned();
        Planted {
            registry: Some(changed(|declared| {
                without(
                    list(inner(declared, "models"), "Lifecycle.tla"),
                    "NoDataAfterEnd",
                );
            })),
            cases: Some(replaced("put", move |put| put.extra = extra)),
            tree: Some(Tree::new(&[(
                "Lifecycle.tla",
                edited(
                    "Lifecycle.tla",
                    "/\\ SourceCustody /\\ NoDataAfterEnd",
                    "/\\ SourceCustody",
                ),
            )])),
            unpinned: true,
        }
    };
    for extra in ["", "PROPERTY NoDataAfterEnd\n"] {
        assert_eq!(
            outside_safety(extra).refused(),
            no_baseline("data-after-end", "NoDataAfterEnd")
        );
    }
    let direct = outside_safety("INVARIANT NoDataAfterEnd\n").run();
    assert_eq!(
        direct.expect("a direct check passes")["data-after-end"].baseline,
        "put"
    );
    for config in [
        edited("Lifecycle.cfg", "PROPERTY ClosedIsFinal\n", ""),
        edited(
            "Lifecycle.cfg",
            "PROPERTY ClosedIsFinal\nINVARIANTS TypeOK Safety",
            "INVARIANTS TypeOK Safety ClosedIsFinal",
        ),
    ] {
        assert_eq!(
            Planted::tree(&[("Lifecycle.cfg", config)])
                .unpinned()
                .refused(),
            no_baseline("result-after-close", "ClosedIsFinal")
        );
    }
}

/// The checker reports a kill basis reader refusal as drift and preserves the reader's diagnostic
/// sentence.
#[test]
fn a_kill_basis_refuses_an_edit_its_property_references_or_no_action_reaches() {
    let anchored = |anchor: &str, replacement: &str| {
        let mutation = Some((anchor.to_owned(), replacement.to_owned()));
        replaced("admit-over-share", move |case| case.mutation = mutation)
    };
    for (cases, sentence) in [
        (
            anchored("Capacity == Cardinality(Live) <= Table", "Capacity == TRUE"),
            "admit-over-share: the mutation edits Capacity, which its killing property Capacity \
             references",
        ),
        (
            anchored("    \\/ CAttach\n", "    \\/ CAttach \\/ Tick\n"),
            "admit-over-share: no action of Next reaches Next, the definition the mutation edits",
        ),
        (
            anchored("Cardinality(Live)", "Cardinality(Live) + 1"),
            "admit-over-share: the mutation anchor occurs 2 times in Identity.tla",
        ),
    ] {
        assert_eq!(Planted::cases(cases.clone()).refused(), sentence);
        assert_eq!(Planted::cases(cases).unpinned().refused(), sentence);
    }
}

/// The checker reports a missing baseline before a kill basis error, even where the kill basis error
/// belongs to a kill case earlier by name.
#[test]
fn each_baseline_is_found_before_the_first_kill_basis() {
    let mut cases = replaced("admit-over-share", |case| {
        case.mutation = Some((
            "Capacity == Cardinality(Live) <= Table".to_owned(),
            "Capacity == TRUE".to_owned(),
        ));
    });
    assert!(
        Planted::cases(cases.clone())
            .unpinned()
            .refused()
            .starts_with("admit-over-share: the mutation edits Capacity")
    );
    let put = cases
        .iter_mut()
        .find(|case| case.name == "put")
        .expect("put stands");
    "scheduled".clone_into(&mut put.tier);
    assert_eq!(
        Planted::cases(cases).unpinned().refused(),
        no_baseline("data-after-end", "NoDataAfterEnd")
    );
}

/// The `uncontrolled` section lists, for each model that defines `Safety`, the conjuncts no kill case
/// of that model kills, in `Safety`'s order. The diagnostic formats the model's `uncontrolled` value
/// with Python's `str`.
#[test]
fn the_uncontrolled_lists_hold_each_models_unkilled_conjuncts() {
    let lifecycle = |change: fn(&mut Vec<Value>)| {
        changed(|declared| change(list(inner(declared, "uncontrolled"), "Lifecycle.tla")))
    };
    for (declared, sentence) in [
        (
            lifecycle(|items| without(items, "HeaderLast")),
            "the registry's uncontrolled list for Lifecycle.tla is []; no mutation case kills \
             ['HeaderLast']",
        ),
        (
            lifecycle(|items| items.push(text("SupplyWithinCount"))),
            "the registry's uncontrolled list for Lifecycle.tla is ['HeaderLast', \
             'SupplyWithinCount']; no mutation case kills ['HeaderLast']",
        ),
        (
            changed(|declared| {
                list(inner(declared, "uncontrolled"), "Identity.tla").push(text("PutCaps"));
            }),
            "the registry's uncontrolled list for Identity.tla is ['PutCaps']; no mutation case \
             kills []",
        ),
        (
            changed(|declared| {
                inner(declared, "uncontrolled").remove("Device.tla");
            }),
            "the registry's uncontrolled list for Device.tla is None; no mutation case kills []",
        ),
        (
            changed(|declared| inner(declared, "uncontrolled").insert("Device.tla", text("x"))),
            "the registry's uncontrolled list for Device.tla is x; no mutation case kills []",
        ),
        (
            changed(|declared| {
                inner(declared, "uncontrolled").insert("LifecycleMC.tla", texts(&[]))
            }),
            "the registry's uncontrolled lists name ['Device.tla', 'Identity.tla', 'Lifecycle.tla', \
             'LifecycleMC.tla', 'LossFence.tla', 'Recovery.tla'], the models that define Safety are \
             ['Device.tla', 'Identity.tla', 'Lifecycle.tla', 'LossFence.tla', 'Recovery.tla']",
        ),
        (
            changed(|declared| {
                declared.remove("uncontrolled");
            }),
            "the registry's uncontrolled is None, not a JSON object",
        ),
    ] {
        assert_eq!(Planted::registry(declared).refused(), sentence);
    }
    let unkilled = replaced("receipt-as-publication", |case| case.mutation = None);
    assert_eq!(
        Planted::cases(unkilled).refused(),
        "the registry's uncontrolled list for Lifecycle.tla is ['HeaderLast']; no mutation case \
         kills ['PublishedNeedsResult', 'HeaderLast']"
    );
}

/// The `type_kills` list requires case names in sorted order. Membership requires both a `TypeOK`
/// kill and a mutation.
#[test]
fn the_type_kills_list_names_the_mutation_cases_typeok_kills() {
    for (declared, sentence) in [
        (
            changed(|declared| list(declared, "type_kills").clear()),
            "the registry's type_kills [] differ from the mutation cases TypeOK kills, \
             ['untyped-read-version']",
        ),
        (
            changed(|declared| {
                declared.remove("type_kills");
            }),
            "the registry's type_kills is None, not a JSON list",
        ),
        (
            changed(|declared| declared.insert("type_kills", Value::Object(Object::new()))),
            "the registry's type_kills is {}, not a JSON list",
        ),
    ] {
        assert_eq!(Planted::registry(declared).refused(), sentence);
    }
    let untyped = replaced("untyped-read-version", |case| case.mutation = None);
    assert_eq!(
        Planted::cases(untyped).unpinned().refused(),
        "the registry's type_kills ['untyped-read-version'] differ from the mutation cases TypeOK \
         kills, []"
    );
}

fn names(selected: &BTreeMap<String, Case>) -> BTreeSet<String> {
    selected.keys().cloned().collect()
}

/// `pr` selects the cases of the `pr` tier and `scheduled` those of both tiers, each against the names
/// the registry's `profiles` lists declare for those tiers.
#[test]
fn profile_cases_selects_the_cases_of_the_tiers_each_profile_runs() {
    let all: BTreeSet<String> = tla_check::cases()
        .into_iter()
        .map(|case| case.name)
        .collect();
    for profile in ["pr", "scheduled"] {
        let selected = Planted::default().call(|registry, cases, models, source| {
            profile_cases(registry, profile, cases, models, source)
        });
        assert_eq!(names(&selected.expect("the committed profile passes")), all);
    }
    let moved = replaced("admit-over-share", |case| {
        "scheduled".clone_into(&mut case.tier)
    });
    let split = changed(|declared| {
        let profiles = inner(declared, "profiles");
        without(list(profiles, "pr"), "admit-over-share");
        profiles.insert("scheduled", texts(&["admit-over-share"]));
    });
    let planted = Planted {
        registry: Some(split),
        cases: Some(moved.clone()),
        ..Planted::default()
    };
    let mut pr = all.clone();
    pr.remove("admit-over-share");
    for (profile, expected) in [("pr", pr), ("scheduled", all)] {
        let found = planted.call(|registry, cases, models, source| {
            contract(registry, profile, cases, models, source, true)
        });
        let (selected, basis) = found.expect("the split profiles pass");
        assert_eq!(names(&selected), expected);
        assert_eq!(basis.len(), 113);
    }
    let unsplit = Planted::cases(moved).call(|registry, cases, models, source| {
        profile_cases(registry, "pr", cases, models, source)
    });
    assert_eq!(
        refusal(unsplit),
        "profile pr declares ['admit-over-share'] the runner lacks and omits []"
    );
}

fn profile_outcome(declared: Object, profile: &str) -> Result<BTreeMap<String, Case>, Error> {
    Planted::registry(declared).call(|registry, cases, models, source| {
        profile_cases(registry, profile, cases, models, source)
    })
}

/// The `profiles` section is an object whose value for each tier of the profile is a list or absent,
/// and the union of those lists must match the selected case names. Validation reads only the
/// profile's tiers.
#[test]
fn the_profiles_section_declares_the_profiles_cases() {
    let pr = |change: fn(&mut Vec<Value>)| {
        changed(|declared| change(list(inner(declared, "profiles"), "pr")))
    };
    for (declared, sentence) in [
        (
            changed(|declared| {
                declared.remove("profiles");
            }),
            "the registry's profiles is None, not a JSON object",
        ),
        (
            changed(|declared| declared.insert("profiles", Value::Array(Vec::new()))),
            "the registry's profiles is [], not a JSON object",
        ),
        (
            changed(|declared| {
                inner(declared, "profiles").insert("pr", Value::Object(Object::new()))
            }),
            "the registry's profiles for pr are no JSON lists",
        ),
        (
            pr(|items| without(items, "put")),
            "profile pr declares [] the runner lacks and omits ['put']",
        ),
        (
            pr(|items| items.extend([text("zz"), text("aa"), text("zz")])),
            "profile pr declares ['aa', 'zz'] the runner lacks and omits []",
        ),
        (
            pr(|items| items.push(Value::Integer(1u64.into()))),
            "profile pr declares [1] the runner lacks and omits []",
        ),
    ] {
        assert_eq!(refusal(profile_outcome(declared, "pr")), sentence);
    }
    let listed_twice = pr(|items| items.push(text("put")));
    assert!(profile_outcome(listed_twice, "pr").is_ok());
    let scheduled = changed(|declared| {
        inner(declared, "profiles").insert("scheduled", Value::Integer(1u64.into()));
    });
    assert_eq!(
        refusal(profile_outcome(scheduled.clone(), "scheduled")),
        "the registry's profiles for scheduled are no JSON lists"
    );
    assert!(profile_outcome(scheduled, "pr").is_ok());
    for declared in [
        pr(|items| items.push(Value::Array(Vec::new()))),
        pr(|items| items.extend([text("a"), Value::Integer(1u64.into())])),
    ] {
        assert!(matches!(
            profile_outcome(declared, "pr"),
            Err(Error::Type(_))
        ));
    }
}

/// A profile outside the runner's profiles is a `Key` error naming its `repr` once the static
/// contract passes.
#[test]
fn an_unknown_profile_is_a_key_error_after_the_static_contract() {
    let unknown = profile_outcome(COMMITTED.registry.clone(), "nightly");
    assert!(matches!(unknown, Err(Error::Key(ref key)) if key == "'nightly'"));
    let cleared = changed(|declared| list(declared, "type_kills").clear());
    assert!(
        refusal(profile_outcome(cleared, "nightly")).starts_with("the registry's type_kills []")
    );
}
