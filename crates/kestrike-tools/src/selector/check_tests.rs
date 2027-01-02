use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use toml::de::{DeTable, DeValue};

use super::super::catalog_form::{REWRITE, catalog_form, form_problem};
use super::{Loaded, findings, gaps, load, put_census_problems};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::selector::{CATALOG, Day, Registry};
use crate::text::Text;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout resolves")
}

/// `Top` is a scratch top whose inventory, registry, catalog, hardware profiles and lane script are
/// copies of the checkout's, which a case may edit, and whose `crates`, `quint` and three directories of
/// `verification` are links to the checkout's.
struct Top {
    scratch: Scratch,
}

impl Top {
    fn new() -> Self {
        let scratch = Scratch::new("selector-check");
        for directory in ["scripts", "verification"] {
            fs::create_dir(scratch.0.join(directory)).expect("the directory is made");
        }
        for file in [
            "scripts/test-inventory.json",
            "scripts/test-registry.json",
            "verification/obligations.json",
            "scripts/hardware-profiles.json",
            "scripts/rust-lane.sh",
        ] {
            fs::copy(top().join(file), scratch.0.join(file)).expect("the file is copied");
        }
        for linked in [
            "crates",
            "quint",
            "verification/barriers",
            "verification/orderings",
            "verification/plants",
        ] {
            symlink(top().join(linked), scratch.0.join(linked)).expect("the link is made");
        }
        Self { scratch }
    }

    fn edit(&self, file: &str, change: impl FnOnce(&mut Value)) {
        let path = self.scratch.0.join(file);
        let mut value =
            json::parse(&fs::read_to_string(&path).expect("the file reads")).expect("JSON");
        change(&mut value);
        fs::write(&path, json::indented_in_order(&value)).expect("the file is written");
    }

    fn loaded(&self) -> Loaded<'_> {
        load(&self.scratch.0).unwrap_or_else(|error| panic!("the scratch top loads: {error}"))
    }
}

fn rows(registry: &mut Value) -> &mut Vec<Value> {
    match registry {
        Value::Object(object) => match object.get_mut("rows") {
            Some(Value::Array(rows)) => rows,
            _ => panic!("the registry holds rows"),
        },
        _ => panic!("the registry is an object"),
    }
}

fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    match row {
        Value::Object(object) => match object.get(key) {
            Some(Value::String(text)) => text.to_str().expect("UTF-8"),
            _ => "",
        },
        _ => "",
    }
}

fn set(row: &mut Value, key: &str, text: &str) {
    if let Value::Object(object) = row {
        object.insert(key, Value::String(Text::from(text)));
    }
}

fn shown(found: &[Text]) -> Vec<String> {
    found.iter().map(ToString::to_string).collect()
}

fn problems(top: &Path) -> Vec<Text> {
    findings(top, None).0
}

fn checked(top: &Path, err: &mut dyn std::io::Write) -> (u8, Vec<u8>) {
    let mut out = Vec::new();
    let code = crate::selector::serve(top, &["check".into()], &mut out, err);
    (code, out)
}

fn git_in(top: &Path, args: &[&str]) {
    let mut command = std::process::Command::new("git");
    for (variable, _) in std::env::vars_os() {
        if variable.to_string_lossy().starts_with("GIT_") {
            command.env_remove(variable);
        }
    }
    let status = command
        .arg("-C")
        .arg(top)
        .args(["-c", "core.excludesFile=/dev/null"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_TEMPLATE_DIR", "")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git starts");
    assert!(status.success(), "{args:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_copy_below_another_repository_lists_no_tracked_file() {
    let repository = Scratch::new("selector-copy");
    let copy = crate::kani::top::tests::copy_below_a_repository(&repository);
    assert_eq!(super::tracked(&repository.0).unwrap().len(), 1);
    assert!(super::tracked(&copy).is_err());
}

const GAP: &str = "select-tests: policy gap: ";

fn written(err: &str) -> (Vec<&str>, Vec<&str>) {
    let lines: Vec<&str> = err.lines().collect();
    let gap = |line: &&str| line.starts_with(GAP);
    let at = lines.iter().position(gap).unwrap_or(lines.len());
    let (problems, gaps) = lines.split_at(at);
    assert!(
        gaps.iter().all(|line| line.starts_with(GAP)),
        "a problem stands behind a gap: {err}"
    );
    (problems.to_vec(), gaps.to_vec())
}

fn staged<'a>(gaps: &[&'a str]) -> Vec<&'a str> {
    let named = |line: &&str| line.contains("staged::");
    gaps.iter().copied().filter(named).collect()
}

#[test]
fn the_checkout_holds_every_rule() {
    let mut err = Vec::new();
    let (code, out) = checked(&top(), &mut err);
    let err = String::from_utf8_lossy(&err);
    assert_eq!(
        (code, out.as_slice(), written(&err).0),
        (0, &b""[..], Vec::new())
    );
}

/// The committed catalog stands in its form exactly when the list of `check` names the rule that
/// holds it there. `check` holds a catalog to the form where it refuses, in the rule's words and
/// with the rule's cure, a top that loads and whose catalog stands on one line. A list that loses
/// the rule fails here while the file is in the form; a file that leaves the form fails here while
/// the list names the rule, and the failure prints the rule's refusal with the line that restores
/// the form.
#[test]
fn the_committed_catalog_stands_in_its_form_exactly_when_check_s_list_names_the_rule() {
    let scratch = Top::new();
    let path = scratch.scratch.0.join(CATALOG);
    let catalog =
        json::parse(&fs::read_to_string(&path).expect("the catalog reads")).expect("JSON");
    fs::write(&path, json::line(&catalog)).expect("the catalog is written");
    // A top that does not load gives the load's one problem and runs no rule.
    scratch.loaded();
    let listed = shown(&problems(&scratch.scratch.0))
        .iter()
        .any(|problem| problem.starts_with("the catalog's ") && problem.contains(REWRITE));
    let committed = super::read(&top().join(CATALOG)).expect("the catalog reads");
    let refused = form_problem(&committed).expect("the committed catalog is judged");
    let found = refused
        .as_ref()
        .map_or_else(|| "nothing".to_owned(), ToString::to_string);
    assert_eq!(
        refused.is_none(),
        listed,
        "the list of `check` {} the rule of the catalog's form, which finds in {CATALOG}: {found}",
        if listed { "names" } else { "lacks" }
    );
}

/// `formed` writes the scratch top's catalog in its form, the records in the order of their ids in
/// the layout with one final line feed, and returns the document and the text it wrote.
fn formed(scratch: &Top) -> (Value, String) {
    let path = scratch.scratch.0.join(CATALOG);
    let mut catalog =
        json::parse(&fs::read_to_string(&path).expect("the catalog reads")).expect("JSON");
    let id = |record: &Value| match super::at(record, &["id"]) {
        Some(Value::String(id)) => Some(id.clone()),
        _ => None,
    };
    records(&mut catalog).sort_by_key(id);
    let formed = format!("{}\n", json::indented_in_order(&catalog));
    fs::write(&path, &formed).expect("the catalog is written");
    (catalog, formed)
}

/// The rule's refusal of a catalog that is no longer the one the check loaded.
const CHANGED: &str = "the catalog changed since `check` loaded it; run `check` again";

/// The loaders read `\r\n` as `\n`, so a top whose catalog ends its lines in both loads as the
/// catalog in its form does. The rule of the form reads the file's bytes and refuses its first
/// line, with the line of the cure, since the file still reads as the document the check loaded.
/// It judges those bytes against that document, so a catalog replaced since the load by another
/// in its form is refused as well, as one that changed, with no line.
#[test]
fn the_rule_of_the_catalog_s_form_judges_the_bytes_of_the_top_s_file() {
    let scratch = Top::new();
    let path = scratch.scratch.0.join(CATALOG);
    let (mut catalog, formed) = formed(&scratch);
    assert_eq!(rule(&scratch, catalog_form), Vec::<String>::new());
    fs::write(&path, formed.replace('\n', "\r\n")).expect("the catalog is written");
    let found = rule(&scratch, catalog_form);
    assert_eq!(found.len(), 1, "{found:?}");
    let line =
        "the catalog's line 1 holds '\\r\\n' where its layout writes '\\n', from character 2; ";
    assert!(found[0].starts_with(line), "{found:?}");
    assert!(found[0].contains(REWRITE), "{found:?}");

    fs::write(&path, &formed).expect("the catalog is written");
    let loaded = scratch.loaded();
    records(&mut catalog).pop().expect("a last record");
    let shorter = format!("{}\n", json::indented_in_order(&catalog));
    fs::write(&path, &shorter).expect("the catalog is written");
    let found = shown(&catalog_form(&loaded).expect("the rule reads its inputs"));
    assert_eq!(found, [CHANGED]);
}

/// The line of `jq` cures the document the check judged and no other. A text that took the
/// catalog's place behind the load is one whose values the rule has not judged: it may hold a
/// lone surrogate or a number, which the line does not write as the layout does, or be no JSON.
/// Each is refused as a catalog that changed since the load, with no line.
#[test]
fn a_catalog_replaced_behind_the_load_gets_no_line_of_the_cure() {
    let scratch = Top::new();
    let path = scratch.scratch.0.join(CATALOG);
    let (_, formed) = formed(&scratch);
    let loaded = scratch.loaded();
    let surrogate = formed.replacen("\"invariant\": \"", "\"invariant\": \"\\udc00", 1);
    let number = formed.replacen("{\n", "{\n  \"count\": 1,\n", 1);
    let cut = formed
        .strip_suffix("}\n")
        .expect("the catalog's last line closes its object");
    let found = [surrogate.as_str(), number.as_str(), cut].map(|replaced| {
        assert_ne!(replaced, formed);
        fs::write(&path, replaced).expect("the catalog is written");
        shown(&catalog_form(&loaded).expect("the rule reads its inputs"))
    });
    assert_eq!(found, [[CHANGED], [CHANGED], [CHANGED]]);
}

/// The line names the catalog by a path relative to the directory it runs in, so in another tree
/// it reads that tree's catalog. A refusal of the rule that holds the line therefore names the
/// top whose catalog the check read, and its end is the whole sentence on that tree, held here by
/// its exact words: the line is run in that tree and in no other, on its catalog as the check
/// read it, and where that tree is gone or is not the reader's own tree, or its catalog has
/// changed since, `check` runs first in the reader's own tree. Between the line and that
/// sentence it holds the instruction to run the line with a home that holds no `.jq`, as every
/// refusal that holds the line does.
#[test]
fn a_refusal_that_holds_the_line_names_the_top_the_check_read() {
    let scratch = Top::new();
    let path = scratch.scratch.0.join(CATALOG);
    let (_, formed) = formed(&scratch);
    fs::write(&path, formed.replace('\n', "\r\n")).expect("the catalog is written");
    let found = rule(&scratch, catalog_form);
    let tree = format!(
        "`{REWRITE}` to a separate new file, never onto its own input and with no option that \
         sorts keys, and move that file into the catalog's place once `jq` has exited 0; run \
         this command with `HOME` set for this invocation to a directory containing no `.jq`; \
         if you cannot ensure that, do not run it or install its output; this \
         check read the tree {}: run the line in that tree and in no other, on its catalog as \
         this check read it; where that tree is gone or is not your own tree, or its catalog \
         has changed since, run `check` in your own tree first",
        scratch.scratch.0.display()
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with(&tree), "{found:?}");
}

/// A writer whose every write fails.
struct Failing;

impl std::io::Write for Failing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from_raw_os_error(libc::EBADF))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn check_writes_each_problem_on_standard_error_and_exits_2() {
    let scratch = Top::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        let row = first_row(registry, "ordinary", "kestrike");
        let cause = format!("{} edited", field(row, "cause"));
        set(row, "cause", &cause);
    });
    let mut err = Vec::new();
    let (code, out) = checked(&scratch.scratch.0, &mut err);
    assert_eq!(code, 2);
    assert!(out.is_empty());
    let err = String::from_utf8(err).expect("UTF-8");
    let expected: Vec<String> = shown(&problems(&scratch.scratch.0))
        .into_iter()
        .map(|problem| format!("select-tests: {problem}"))
        .collect();
    assert!(expected.len() >= 2, "{expected:?}");
    assert_eq!(written(&err).0, expected);
    assert!(
        err.lines()
            .any(|line| line.starts_with("select-tests: ordinary: the registry's cause ")),
        "{err}"
    );
    assert_eq!(checked(&scratch.scratch.0, &mut Failing).0, 120);
}

const STAGED: &str = "staged::a_staged_case_that_flakes";
const STAGED_TOOL: &str = "staged::a_staged_tool_case_that_flakes";
const STAGED_CAUSE: &str = "flaky: the staged case fails one run in many";

fn quarantine_row(cfg: &str, target: &str, id: &str, members: &[(&str, &str)]) -> Value {
    let mut row = Value::Object(json::Object::new());
    let fixed = [
        ("cfg", cfg),
        ("target", target),
        ("id", id),
        ("class", "flaky-quarantine"),
        ("cause", STAGED_CAUSE),
        ("ticket", "steady-the-staged-case"),
        ("recipe", "bash scripts/tool.sh reproduce-test"),
    ];
    for (member, text) in fixed.iter().chain(members) {
        set(&mut row, member, text);
    }
    row
}

fn three_rows() -> Vec<Value> {
    let first = ("first_failure", "the workspace lane's first red run");
    let (date, expiry) = (("date", "2026-06-10"), ("expiry", "2026-09-01"));
    vec![
        quarantine_row("ordinary", "kestrike", STAGED, &[date, expiry, first]),
        quarantine_row("miri", "kestrike", STAGED, &[date, expiry]),
        quarantine_row(
            "ordinary",
            "kestrike_tools",
            STAGED_TOOL,
            &[("date", "2026-03-20"), expiry, first],
        ),
    ]
}

fn appended(scratch: &Top, added: Vec<Value>) {
    scratch.edit("scripts/test-registry.json", |registry| {
        rows(registry).extend(added);
    });
}

fn alone(scratch: &Top, added: Vec<Value>) -> Registry {
    scratch.edit("scripts/test-registry.json", |registry| {
        rows(registry).retain(|row| field(row, "class") != "flaky-quarantine");
    });
    appended(scratch, added);
    scratch.loaded().registry
}

/// The private `crates` copy keeps generated test source in the scratch tree.
fn quarantined(scratch: &Top, added: Vec<Value>) {
    let mut names: Vec<&str> = added
        .iter()
        .map(|row| field(row, "id").rsplit("::").next().expect("a segment"))
        .collect();
    names.dedup();
    let source: String = names
        .iter()
        .map(|name| format!("#[test]\n#[ignore = \"{STAGED_CAUSE}\"]\nfn {name}() {{}}\n"))
        .collect();
    own_copy(scratch, "crates");
    let crates = scratch.scratch.0.join("crates");
    fs::create_dir(crates.join("staged")).expect("the directory is made");
    fs::write(crates.join("staged/flaky.rs"), source).expect("the source is written");
    appended(scratch, added);
    git_in(&scratch.scratch.0, &["init", "-q"]);
    let recipe = format!("{}start-commit-recipe.md", super::CELL_DIRECTORY);
    let setter = format!("{}environment.rs", super::BASELINE_TOOL);
    let holders = ["add", "--", super::WARM, &recipe, &setter];
    git_in(&scratch.scratch.0, &holders);
}

fn gap_line(row: &str, gap: &str) -> String {
    format!("{GAP}{row}: {gap}")
}

#[test]
fn check_writes_one_gap_line_for_each_of_three_quarantine_rows_and_exits_0() {
    let scratch = Top::new();
    quarantined(&scratch, three_rows());
    let mut err = Vec::new();
    let (code, out) = checked(&scratch.scratch.0, &mut err);
    let err = String::from_utf8(err).expect("UTF-8");
    let (problems, gaps) = written(&err);
    assert_eq!(
        (code, out.as_slice(), problems, staged(&gaps)),
        (
            0,
            &b""[..],
            Vec::new(),
            vec![
                gap_line(
                    "ordinary kestrike",
                    "staged::a_staged_case_that_flakes expired on 2026-09-01"
                )
                .as_str(),
                gap_line(
                    "miri kestrike",
                    "staged::a_staged_case_that_flakes lacks text for first_failure"
                )
                .as_str(),
                gap_line(
                    "ordinary kestrike_tools",
                    "staged::a_staged_tool_case_that_flakes expired on 2026-09-01"
                )
                .as_str(),
            ]
        )
    );
    assert_eq!(checked(&scratch.scratch.0, &mut Failing).0, 120);
}

#[test]
fn check_writes_a_gap_behind_a_problem_and_exits_2() {
    let scratch = Top::new();
    let mut added = three_rows();
    added.truncate(1);
    quarantined(&scratch, added);
    let mut err = Vec::new();
    let (code, out) = checked(&scratch.scratch.0, &mut err);
    let err = String::from_utf8(err).expect("UTF-8");
    let (problems, gaps) = written(&err);
    assert_eq!((code, out.as_slice()), (2, &b""[..]), "{err}");
    assert_eq!(
        problems,
        [format!(
            "select-tests: miri: the source ignore attribute of a_staged_case_that_flakes with cause '{STAGED_CAUSE}' has no registry row"
        )]
    );
    assert_eq!(
        staged(&gaps),
        [gap_line(
            "ordinary kestrike",
            "staged::a_staged_case_that_flakes expired on 2026-09-01"
        )]
    );
}

fn gaps_on(registry: &Registry, day: Option<&str>) -> (Vec<String>, Vec<String>) {
    let mut problems = Vec::new();
    let gaps = gaps(registry, on(day), &mut problems);
    (shown(&problems), shown(&gaps))
}

fn on(day: Option<&str>) -> Option<Day> {
    day.map(|day| Day::parse(day).expect("a calendar day"))
}

#[test]
fn each_quarantine_row_gives_its_first_gap_on_the_day_under_its_cfg_and_target() {
    let scratch = Top::new();
    let registry = alone(&scratch, three_rows());
    let twin = "miri kestrike: staged::a_staged_case_that_flakes lacks text for first_failure";
    assert_eq!(
        gaps_on(&registry, Some("2026-09-01")),
        (
            Vec::new(),
            vec![
                twin.to_owned(),
                "ordinary kestrike_tools: staged::a_staged_tool_case_that_flakes expires more than 90 days after 2026-03-20".to_owned(),
            ]
        )
    );
    assert_eq!(
        gaps_on(&registry, Some("2026-09-02")),
        (
            Vec::new(),
            vec![
                "ordinary kestrike: staged::a_staged_case_that_flakes expired on 2026-09-01"
                    .to_owned(),
                twin.to_owned(),
                "ordinary kestrike_tools: staged::a_staged_tool_case_that_flakes expired on 2026-09-01".to_owned(),
            ]
        )
    );
    let unknown = vec!["the local day is unknown".to_owned()];
    assert_eq!(gaps_on(&registry, None), (Vec::new(), unknown.clone()));
    assert_eq!(shown(&findings(&scratch.scratch.0, None).1), unknown);
}

#[test]
fn a_fault_of_a_row_s_gap_is_a_problem_and_the_rows_behind_it_keep_their_gaps() {
    let scratch = Top::new();
    let far = [
        ("date", "9999-11-01"),
        ("expiry", "9999-12-15"),
        ("first_failure", "the workspace lane's first red run"),
    ];
    let mut added = vec![quarantine_row(
        "ordinary",
        "kestrike_tools",
        STAGED_TOOL,
        &far,
    )];
    added.extend(three_rows().into_iter().take(1));
    let registry = alone(&scratch, added);
    let fault = "unexpected staged::a_staged_tool_case_that_flakes is dated 9999-11-01, whose limit of 90 days passes 9999-12-31";
    let gap = "ordinary kestrike: staged::a_staged_case_that_flakes expired on 2026-09-01";
    assert_eq!(
        gaps_on(&registry, Some("9999-12-01")),
        (vec![fault.to_owned()], vec![gap.to_owned()])
    );
    let (problems, gaps) = findings(&scratch.scratch.0, on(Some("9999-12-01")));
    assert_eq!(shown(&problems).last().map(String::as_str), Some(fault));
    assert_eq!(shown(&gaps), [gap]);
}

#[test]
fn a_registry_with_no_quarantine_row_has_no_gap_on_any_day_or_on_none() {
    let scratch = Top::new();
    let registry = alone(&scratch, Vec::new());
    assert!(!registry.rows().is_empty());
    for day in [None, Some("2026-09-02"), Some("9999-12-31")] {
        assert_eq!(gaps_on(&registry, day), (Vec::new(), Vec::new()), "{day:?}");
    }
}

#[test]
fn a_registry_the_load_refuses_is_the_one_problem() {
    let scratch = Top::new();
    fs::write(scratch.scratch.0.join("scripts/test-registry.json"), "{").expect("written");
    let (found, gaps) = findings(&scratch.scratch.0, None);
    let found = shown(&found);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("unreadable registry "), "{found:?}");
    assert_eq!(shown(&gaps), Vec::<String>::new());
}

/// A control sequence that the lane's reader removes stands in the bytes `check` parses.
#[test]
fn a_control_sequence_in_a_committed_document_is_the_one_problem() {
    for (file, kind) in [
        ("scripts/test-inventory.json", "inventory"),
        ("scripts/test-registry.json", "registry"),
        ("verification/obligations.json", "catalog"),
    ] {
        let scratch = Top::new();
        let path = scratch.scratch.0.join(file);
        let text = fs::read_to_string(&path).expect("the file reads");
        fs::write(&path, text.replacen('{', "{\x1b[0m", 1)).expect("written");
        let found = shown(&problems(&scratch.scratch.0));
        assert_eq!(found.len(), 1, "{file}: {found:?}");
        assert!(
            found[0].starts_with(&format!("unreadable {kind} ")),
            "{file}: {found:?}"
        );
    }
}

fn rule(top: &Top, rule: super::Rule) -> Vec<String> {
    shown(&rule(&top.loaded()).expect("the rule reads its inputs"))
}

#[test]
fn a_linked_directory_of_a_committed_document_is_the_one_problem() {
    for (directory, file) in [
        ("verification", "verification/obligations.json"),
        ("scripts", "scripts/test-inventory.json"),
    ] {
        let scratch = Top::new();
        let top = &scratch.scratch.0;
        scratch.loaded();
        let held = format!("{directory}-held");
        fs::rename(top.join(directory), top.join(&held)).expect("the directory is moved");
        symlink(&held, top.join(directory)).expect("the link is made");
        let words = format!(
            "unreadable input {}: {} is a symbolic link",
            top.join(file).display(),
            top.join(directory).display()
        );
        assert_eq!(shown(&problems(top)), [words], "{directory}");
    }
}

fn first_row<'a>(registry: &'a mut Value, cfg: &str, target: &str) -> &'a mut Value {
    rows(registry)
        .iter_mut()
        .find(|row| field(row, "cfg") == cfg && field(row, "target") == target)
        .expect("the registry holds such a row")
}

#[test]
fn a_registry_cause_that_differs_from_its_source_attribute_is_two_problems() {
    let scratch = Top::new();
    let mut id = String::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        let row = first_row(registry, "ordinary", "kestrike");
        id = field(row, "id").to_owned();
        let cause = format!("{} edited", field(row, "cause"));
        set(row, "cause", &cause);
    });
    let found = rule(&scratch, super::registry_causes);
    let name = id.rsplit("::").next().expect("a name");
    assert!(
        found.iter().any(
            |problem| problem.starts_with("ordinary: the registry's cause ")
                && problem.contains(name)
        ),
        "{found:?}"
    );
    assert!(
        found.iter().any(|problem| problem
            .starts_with("ordinary: the source ignore attribute of ")
            && problem.contains(name)),
        "{found:?}"
    );
}

#[test]
fn a_miri_row_outside_the_interpreter_classes_is_a_problem() {
    let scratch = Top::new();
    let mut id = String::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        let row = rows(registry)
            .iter_mut()
            .find(|row| {
                field(row, "cfg") == "miri" && field(row, "class") == "interpreter-exclusion"
            })
            .expect("an interpreter exclusion");
        id = field(row, "id").to_owned();
        set(row, "class", "hardware-privileged");
    });
    let found = rule(&scratch, super::miri_classes);
    assert_eq!(
        found,
        [format!(
            "the miri row {id} is hardware-privileged, not interpreter-exclusion or brittle-bound"
        )]
    );
}

fn put_row(id: &str, class: &str) -> (String, Text, String, String) {
    (
        "ordinary".to_owned(),
        Text::from(id),
        class.to_owned(),
        "kestrike".to_owned(),
    )
}

#[test]
fn a_put_row_whose_id_holds_a_lone_surrogate_stands_in_the_census() {
    let scratch = Top::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        let rows = rows(registry);
        let mut row = rows
            .iter()
            .find(|row| field(row, "cfg") == "ordinary" && field(row, "target") == "kestrike")
            .expect("an ordinary row of kestrike")
            .clone();
        let codes = "net::put_tests::zz".chars().map(u32::from).chain([0xdcff]);
        let id = Text::from_code_points(codes).expect("code points of a text");
        if let Value::Object(object) = &mut row {
            object.insert("id", Value::String(id));
        }
        set(&mut row, "class", "flaky-quarantine");
        set(&mut row, "cause", "flaky: the PUT races its own retry");
        rows.push(row);
    });
    let found = rule(&scratch, super::put_census);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("the registry [") && found[0].contains("'net::put_tests::zz\\udcff'"),
        "{found:?}"
    );
}

#[test]
fn the_put_census_names_an_unregistered_ignore_a_bare_ignore_and_a_class_outside_the_quarantine() {
    let cause = "flaky: the PUT races its own retry";
    let registry = [put_row(
        "net::put_tests::a_put_that_flakes",
        "flaky-quarantine",
    )];
    let held = [
        (
            "net::put_tests::",
            format!("#[test]\n#[ignore = \"{cause}\"]\nfn a_put_that_flakes() {{}}\n"),
        ),
        ("net::upload_tests::", String::new()),
    ];
    assert_eq!(put_census_problems(&registry, &held), Vec::<String>::new());
    let unregistered = [
        held[0].clone(),
        (
            "net::upload_tests::",
            format!("#[ignore = \"{cause}\"]\nfn an_upload_that_flakes() {{}}\n"),
        ),
    ];
    assert_eq!(
        put_census_problems(&registry, &unregistered),
        [
            "the registry ['net::put_tests::a_put_that_flakes'] and the source ['net::put_tests::a_put_that_flakes', 'net::upload_tests::an_upload_that_flakes'] disagree"
        ]
    );
    let bare = [
        held[0].clone(),
        (
            "net::upload_tests::",
            "#[ignore]\nfn an_upload_that_flakes() {}\n".to_owned(),
        ),
    ];
    assert_eq!(
        put_census_problems(&registry, &bare),
        ["net::upload_tests:: carries an ignore attribute without cause text on a test fn"]
    );
    let replay = "replays a captured trace; run on demand";
    let outside = [put_row(
        "net::put_tests::a_put_that_replays",
        "diagnostic-replay",
    )];
    let source = [
        (
            "net::put_tests::",
            format!("#[test]\n#[ignore = \"{replay}\"]\nfn a_put_that_replays() {{}}\n"),
        ),
        ("net::upload_tests::", String::new()),
    ];
    assert_eq!(
        put_census_problems(&outside, &source),
        [
            "net::put_tests::a_put_that_replays is diagnostic-replay; an ignored PUT or upload test is flaky-quarantine so the nightly job repeats it"
        ]
    );
}

const CELL: &str = "storage::device::spdk::hardware_tests::cell::";

#[test]
fn a_missing_cell_row_and_swapped_cell_causes_are_problems() {
    let scratch = Top::new();
    let measure = format!("{CELL}measure::measure");
    scratch.edit("scripts/test-registry.json", |registry| {
        rows(registry)
            .retain(|row| !(field(row, "cfg") == "ordinary" && field(row, "id") == measure));
    });
    let found = rule(&scratch, super::cell_rows);
    assert_eq!(
        found,
        [
            format!("the cell commands' registry lacks the ordinary row of {measure} in cell_unit"),
            format!("the cell commands' registry lacks the ordinary row of {measure} in kestrike"),
        ]
    );

    let scratch = Top::new();
    let pair = [
        format!("{CELL}commands::owner"),
        format!("{CELL}binding::kinds::owner"),
    ];
    scratch.edit("scripts/test-registry.json", |registry| {
        let causes: Vec<String> = pair
            .iter()
            .map(|id| {
                let row = rows(registry)
                    .iter()
                    .find(|row| field(row, "id") == id)
                    .expect("the row");
                field(row, "cause").to_owned()
            })
            .collect();
        assert_ne!(causes[0], causes[1]);
        for row in rows(registry).iter_mut() {
            if let Some(at) = pair.iter().position(|id| field(row, "id") == id) {
                set(row, "cause", &causes[1 - at]);
            }
        }
    });
    let found = rule(&scratch, super::cell_rows);
    let mut expected: Vec<String> = pair
        .iter()
        .flat_map(|id| {
            [
                ("miri", "kestrike"),
                ("ordinary", "kestrike"),
                ("ordinary", "cell_unit"),
            ]
            .map(|(cfg, target)| {
                format!(
                    "the cell commands' {cfg} row of {id} in {target} does not repeat its fn's one ignore cause"
                )
            })
        })
        .collect();
    expected.sort_unstable();
    let mut found = found;
    found.sort_unstable();
    assert_eq!(found, expected);
}

fn records(catalog: &mut Value) -> &mut Vec<Value> {
    match catalog {
        Value::Object(object) => match object.get_mut("records") {
            Some(Value::Array(records)) => records,
            _ => panic!("the catalog holds records"),
        },
        _ => panic!("the catalog is an object"),
    }
}

#[test]
fn a_torn_row_record_of_another_job_is_a_problem() {
    let scratch = Top::new();
    scratch.edit("verification/obligations.json", |catalog| {
        let record = records(catalog)
            .iter_mut()
            .find(|record| field(record, "id") == "warm-cycles-expose-no-entry-of-a-torn-row-unit")
            .expect("the record");
        set(record, "job", "campaigns");
    });
    let found = rule(&scratch, super::torn_row_record);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("the catalog's records that name cycles::torn_row_units"),
        "{found:?}"
    );
}

fn at_mut<'a>(value: &'a mut Value, path: &[&str]) -> &'a mut Value {
    path.iter().fold(value, |value, key| match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("{key} stands")),
        other => panic!("{other:?} is no object"),
    })
}

fn push_name(value: &mut Value, path: &[&str], name: &str) {
    push_text(value, path, Text::from(name));
}

fn push_text(value: &mut Value, path: &[&str], name: Text) {
    match at_mut(value, path) {
        Value::Array(items) => items.push(Value::String(name)),
        other => panic!("{other:?} is no list"),
    }
}

#[test]
fn a_loom_test_outside_its_module_is_a_problem() {
    let scratch = Top::new();
    let stray = "storage::stray_model::a_case";
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_name(inventory, &["loom", "credit_model", "tests"], stray);
    });
    let found = rule(&scratch, super::loom_keys);
    assert_eq!(
        found,
        [format!(
            "loom module credit_model declares {stray}, which lies outside the module"
        )]
    );
}

fn surrogate_bearing(name: &str) -> Text {
    let codes = name.chars().map(u32::from).chain([0xdcff]);
    Text::from_code_points(codes).expect("code points of a text")
}

#[test]
fn a_loom_test_with_no_utf_8_spelling_outside_its_module_is_a_problem() {
    let scratch = Top::new();
    let stray = surrogate_bearing("storage::stray_model::a_case");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_text(inventory, &["loom", "credit_model", "tests"], stray.clone());
    });
    let found = rule(&scratch, super::loom_keys);
    assert_eq!(
        found,
        [format!(
            "loom module credit_model declares {stray}, which lies outside the module"
        )]
    );
}

#[test]
fn a_native_chain_judge_with_no_utf_8_spelling_is_a_problem() {
    let scratch = Top::new();
    let judge = surrogate_bearing("native::chain_tests::a_judge");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        let path = ["asan", "required", "kestrike", "tests"];
        push_text(inventory, &path, judge.clone());
    });
    let found = rule(&scratch, super::native_chain_judges);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].ends_with(", not the four judges"), "{found:?}");
    let unspelled = format!("the native-chain judge {judge} has no UTF-8 spelling");
    assert_eq!(found[1], unspelled);
}

#[test]
fn a_failover_unit_test_with_no_utf_8_spelling_is_a_problem() {
    let scratch = Top::new();
    let stray = surrogate_bearing("failover::route_tests::a_case_no_record_cites");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        let path = ["ordinary", "kestrike", "required", "failover_unit", "tests"];
        push_text(inventory, &path, stray.clone());
    });
    let found = rule(&scratch, super::failover_unit_cited);
    assert_eq!(
        found,
        [format!(
            "failover_unit's tests in scripts/test-inventory.json hold {stray}, which no record of the workspace job cites"
        )]
    );
}

#[test]
fn a_workspace_citation_with_no_utf_8_spelling_is_a_problem_of_net_unit() {
    let scratch = Top::new();
    let cited = surrogate_bearing("net::cited_case");
    scratch.edit("verification/obligations.json", |catalog| {
        let tests = records(catalog)
            .iter_mut()
            .filter(|record| matches!(super::at(record, &["job"]), Some(Value::String(job)) if *job == "workspace"))
            .find_map(|record| match record {
                Value::Object(record) => match record.get_mut("tests") {
                    Some(Value::Array(tests)) => Some(tests),
                    _ => None,
                },
                _ => None,
            })
            .expect("a workspace record cites tests");
        tests.push(Value::String(cited.clone()));
    });
    let found = rule(&scratch, super::net_unit_cited);
    assert_eq!(
        found,
        [format!(
            "the cited test {cited} of net_unit is missing from net_unit's tests in scripts/test-inventory.json"
        )]
    );
}

#[test]
fn a_required_worker_module_with_no_case_is_a_problem() {
    let scratch = Top::new();
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_name(
            inventory,
            &["ordinary", "kestrike", "required", "sim_worker", "modules"],
            "nowhere",
        );
    });
    let found = rule(&scratch, super::worker_witnesses);
    assert_eq!(
        found,
        ["the required worker module nowhere names no case of crates/kestrike/src/worker.rs"]
    );
}

#[test]
fn a_required_worker_name_with_no_utf_8_spelling_is_a_missing_witness() {
    for (kind, name) in [
        ("modules", "worker"),
        (
            "tests",
            "branch::forked_suffixes_keep_the_pending_put_prefix",
        ),
    ] {
        for surrogate in [None, Some(0xdcff)] {
            let codes = name.chars().map(u32::from).chain(surrogate);
            let added = Text::from_code_points(codes).expect("code points of a text");
            let scratch = Top::new();
            scratch.edit("scripts/test-inventory.json", |inventory| {
                let path = ["ordinary", "kestrike", "required", "sim_worker", kind];
                match at_mut(inventory, &path) {
                    Value::Array(items) => {
                        let at = items
                            .iter()
                            .position(|item| *item == Value::String(Text::from(name)));
                        items[at.expect("the name stands")] = Value::String(added.clone());
                    }
                    other => panic!("{other:?} is no list"),
                }
            });
            let found = rule(&scratch, super::worker_witnesses);
            let singular = kind.trim_end_matches('s');
            let missing = format!(
                "the required worker {singular} {added} names no case of crates/kestrike/src/worker.rs"
            );
            match surrogate {
                None => assert_eq!(found, Vec::<String>::new()),
                Some(_) => assert_eq!(found, [missing]),
            }
        }
    }
}

#[test]
fn an_asan_entry_with_another_module_is_two_problems() {
    let scratch = Top::new();
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_name(
            inventory,
            &["asan", "required", "kestrike", "modules"],
            "nowhere",
        );
    });
    let found = rule(&scratch, super::asan_entry);
    assert_eq!(
        found,
        [
            "the asan entry's modules of kestrike are other than ['bind', 'native', 'index']",
            "the asan entry's module nowhere is not declared in crates/kestrike/src/mod.rs",
        ]
    );
}

#[test]
fn a_native_chain_judge_the_asan_entry_leaves_out_is_a_problem() {
    let scratch = Top::new();
    let judge = "native::chain_tests::real::the_real_case_inventory_is_frozen";
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Array(tests) = at_mut(inventory, &["asan", "required", "kestrike", "tests"]) {
            tests.retain(|test| !matches!(test, Value::String(name) if *name == judge));
        }
    });
    let found = rule(&scratch, super::native_chain_judges);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with(", not the four judges"), "{found:?}");
    assert_eq!(
        rule(&scratch, super::real_native_chain),
        Vec::<String>::new()
    );
}

#[test]
fn a_real_native_chain_case_without_its_asan_row_is_a_problem() {
    let scratch = Top::new();
    let text = fs::read_to_string(top().join(super::REAL)).expect("the real cases read");
    let case = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("run(\"")?.split('"').next())
        .expect("a real case")
        .to_owned();
    let id = format!("native::chain_tests::real::{case}");
    scratch.edit("scripts/test-registry.json", |registry| {
        rows(registry).retain(|row| !(field(row, "cfg") == "asan" && field(row, "id") == id));
    });
    let found = rule(&scratch, super::real_native_chain);
    assert_eq!(
        found,
        [format!("the real case {id} has no asan row of kestrike")]
    );
}

fn committed_names(path: &[&str]) -> Vec<String> {
    let text =
        fs::read_to_string(top().join("scripts/test-inventory.json")).expect("the inventory reads");
    let inventory = json::parse(&text).expect("JSON");
    super::names(&inventory, path)
}

#[test]
fn a_cited_test_of_net_unit_missing_from_its_entry_is_a_problem() {
    let scratch = Top::new();
    let path = ["ordinary", "kestrike", "required", "net_unit", "tests"];
    let cited = super::cited(&Top::new().loaded());
    let dropped = committed_names(&path)
        .into_iter()
        .find(|test| cited.contains(&Text::from(test.as_str())))
        .expect("a cited net_unit test");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Array(tests) = at_mut(inventory, &path) {
            tests.retain(|test| !matches!(test, Value::String(name) if *name == dropped.as_str()));
        }
    });
    let found = rule(&scratch, super::net_unit_cited);
    assert_eq!(
        found,
        [format!(
            "the cited test {dropped} of net_unit is missing from net_unit's tests in scripts/test-inventory.json"
        )]
    );
}

const STORAGE_UNIT_TESTS: [&str; 5] = ["ordinary", "kestrike", "required", "storage_unit", "tests"];

/// A name in a module of `storage` that `storage_unit` builds. No source defines a test of this
/// name and no list of the committed inventory names it; while both hold, the admission refuses a
/// record that cites it.
const MOVED: &str = "storage::hit_tests::a_case_no_source_defines";

/// A scratch top is no Git checkout, so the check of one holds the measure tick rule's fault beside
/// the problems of the other rules.
fn checked_problems(scratch: &Top) -> Vec<String> {
    shown(&problems(&scratch.scratch.0))
}

#[test]
fn a_cited_test_of_storage_unit_missing_from_its_entry_is_a_problem_of_the_check() {
    let scratch = Top::new();
    let cited = super::cited(&scratch.loaded());
    let dropped = committed_names(&STORAGE_UNIT_TESTS)
        .into_iter()
        .find(|test| cited.contains(&Text::from(test.as_str())))
        .expect("a cited storage_unit test");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Array(tests) = at_mut(inventory, &STORAGE_UNIT_TESTS) {
            tests.retain(|test| !matches!(test, Value::String(name) if *name == dropped.as_str()));
        }
    });
    let found = checked_problems(&scratch);
    let missing = format!(
        "the cited test {dropped} of storage_unit is missing from storage_unit's tests in scripts/test-inventory.json"
    );
    assert!(found.contains(&missing), "{found:?}");
}

/// The hardware runner starts each `id` of a role's `cases` in the library's test executable, so a
/// profile that names a test `storage_unit` builds names a test that executable does not list.
#[test]
fn a_hardware_case_that_storage_unit_builds_is_a_problem_of_the_check() {
    let scratch = Top::new();
    let kept = "storage::portable::segment_v2_tests::the_host_daemon_segment_reads_trusted_within_its_bound";
    scratch.edit("scripts/hardware-profiles.json", |profiles| {
        let cases = at_mut(
            profiles,
            &["profiles", "clockbound-host", "roles", "host", "cases"],
        );
        let Value::Array(cases) = cases else {
            panic!("the role holds its cases");
        };
        assert_eq!(field(&cases[0], "id"), kept);
        set(&mut cases[0], "id", MOVED);
    });
    let found = checked_problems(&scratch);
    let stray = format!(
        "the test {MOVED} of storage that a lane runs in the library's target by name builds in storage_unit"
    );
    assert!(found.contains(&stray), "{found:?}");
}

#[test]
fn an_uncited_test_in_failover_unit_s_entry_is_a_problem() {
    let scratch = Top::new();
    let stray = "failover::route_tests::a_case_no_record_cites";
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_name(
            inventory,
            &["ordinary", "kestrike", "required", "failover_unit", "tests"],
            stray,
        );
    });
    let found = rule(&scratch, super::failover_unit_cited);
    assert_eq!(
        found,
        [format!(
            "failover_unit's tests in scripts/test-inventory.json hold {stray}, which no record of the workspace job cites"
        )]
    );
}

/// `write_plants` isolates each case's plant records from the checkout by replacing the scratch
/// store's link.
fn write_plants(scratch: &Top, plants: &[(&str, &str, Option<&str>)]) {
    let store = scratch.scratch.0.join("verification/plants");
    fs::remove_file(&store).expect("the link goes");
    for (name, proof, target) in plants {
        fs::create_dir_all(store.join(name)).expect("the plant's directory is made");
        let target = target.map_or(String::new(), |target| {
            format!(", \"target\": \"{target}\"")
        });
        let record = format!("{{\"proof\": \"{proof}\"{target}}}\n");
        fs::write(store.join(name).join("plant.json"), record).expect("the record is written");
    }
}

#[test]
fn a_plant_that_names_another_target_than_its_proof_s_is_a_problem() {
    let scratch = Top::new();
    write_plants(
        &scratch,
        &[
            ("a-net", "net::client::tests::a_case", None),
            (
                "b-failover",
                "failover::route_tests::a_case",
                Some("failover_unit"),
            ),
            ("c-moved", "failover::route_tests::another_case", None),
            (
                "d-storage",
                "storage::hit_tests::a_case",
                Some("storage_unit"),
            ),
            ("e-kept", "storage::gate::tests::a_case", None),
            (
                "f-kept-named",
                "storage::readiness::authority_model::a_case",
                Some("storage_unit"),
            ),
            ("g-net-moved", "net::put_tests::a_case", Some("net_unit")),
        ],
    );
    let found = rule(&scratch, super::plant_targets);
    assert_eq!(
        found,
        [
            "the plant c-moved names another test target than the one that builds its proof failover::route_tests::another_case",
            "the plant f-kept-named names another test target than the one that builds its proof storage::readiness::authority_model::a_case"
        ]
    );
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir(to).expect("the directory is made");
    for entry in fs::read_dir(from).expect("the directory lists") {
        let entry = entry.expect("an entry");
        if entry.file_name() == "target" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type().expect("the entry's type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("the file is copied");
        }
    }
}

/// `with_storage` gives the scratch top a `crates` directory of its own, which every case may edit
/// independently of the checkout.
fn with_storage(scratch: &Top) -> PathBuf {
    with_module(scratch, "storage")
}

fn with_module(scratch: &Top, module: &str) -> PathBuf {
    let crates = scratch.scratch.0.join("crates");
    fs::remove_file(&crates).expect("the link is removed");
    let source = crates.join("kestrike/src");
    fs::create_dir_all(&source).expect("the source directory is made");
    let copy = source.join(module);
    copy_tree(&top().join("crates/kestrike/src").join(module), &copy);
    if module == "failover" {
        copy_tree(
            &top().join("crates/kestrike/src/host"),
            &source.join("host"),
        );
        symlink(
            top().join("crates/kestrike/src/storage"),
            source.join("storage"),
        )
        .expect("the link is made");
    }
    let keyops = "crates/kestrike-tools/src/quint_check/keyops.rs";
    fs::create_dir_all(crates.join("kestrike-tools/src/quint_check"))
        .expect("the directory is made");
    fs::copy(top().join(keyops), scratch.scratch.0.join(keyops)).expect("the driver is copied");
    copy
}

fn replace_in(path: &Path, text: &str, by: &str) {
    let source = fs::read_to_string(path).expect("the source reads");
    assert_eq!(source.matches(text).count(), 1, "{}", path.display());
    fs::write(path, source.replace(text, by)).expect("the source is written");
}

#[test]
fn a_module_of_storage_that_loses_its_unit_test_or_hands_it_elsewhere_is_a_problem() {
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
    replace_in(
        &storage.join("lookup_tests.rs"),
        UNIT_TEST,
        "macro_rules! other_test {",
    );
    replace_in(
        &storage.join("gate.rs"),
        "$crate::library_unit_test! {",
        "$crate::storage_unit_test! {",
    );
    let found = rule(&scratch, super::storage_unit_cited);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0].starts_with(
            "the modules of storage that define their own unit_test! are ['barrier_tests.rs', "
        ) && found[0].contains("'litmus_tests.rs', 'lookup_model.rs', 'parked_model.rs'")
            && found[0].contains(", not ['barrier_tests.rs', ")
            && found[0].contains("'lookup_model.rs', 'lookup_tests.rs', 'parked_model.rs'"),
        "{found:?}"
    );
    assert_eq!(
        found[1],
        "the unit_test! of crates/kestrike/src/storage/gate.rs hands its tests to another macro than library_unit_test!"
    );
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    replace_in(
        &storage.join("mod.rs"),
        "$crate::storage_unit_test! {",
        "$crate::library_unit_test! {",
    );
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [
            "the unit_test! of crates/kestrike/src/storage/mod.rs hands its tests to another macro than storage_unit_test!"
        ]
    );
    replace_in(
        &storage.join("mod.rs"),
        UNIT_TEST,
        "macro_rules! other_test {",
    );
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [
            "crates/kestrike/src/storage/mod.rs defines no unit_test! of the modules declared below it"
        ]
    );
}

/// A name in a module of `storage` that the library's target keeps. No source defines a test of
/// this name and no list of the committed inventory names it; while both hold, the admission
/// refuses a record that cites it.
const KEPT: &str = "storage::gate::tests::a_case_no_record_names";

#[test]
fn a_name_that_reaches_a_test_of_storage_in_another_target_than_its_own_is_a_problem() {
    const INVENTORY: &str = "scripts/test-inventory.json";
    type Change = fn(&mut Value);
    let rows: [(&str, Change, String); 9] = [
        (
            INVENTORY,
            |inventory| {
                let path = ["ordinary", "kestrike", "required", "kestrike", "tests"];
                push_name(inventory, &path, "storage::gate::tests");
            },
            "the library's tests in scripts/test-inventory.json name storage::gate::tests, which storage_unit builds".to_owned(),
        ),
        (
            INVENTORY,
            |inventory| {
                let path = ["asan", "required", "kestrike", "tests"];
                push_name(inventory, &path, "storage::gate::tests");
            },
            "the library's asan tests in scripts/test-inventory.json name storage::gate::tests, which storage_unit builds".to_owned(),
        ),
        (
            INVENTORY,
            |inventory| push_name(inventory, &["asan", "required", "kestrike", "tests"], MOVED),
            format!(
                "the library's asan tests in scripts/test-inventory.json name {MOVED}, which storage_unit builds"
            ),
        ),
        (
            "scripts/test-registry.json",
            |registry| {
                let mut row = first_row(registry, "miri", "kestrike").clone();
                set(&mut row, "id", MOVED);
                rows(registry).push(row);
            },
            format!(
                "the registry's miri row of {MOVED} binds a test of storage_unit to the library's target"
            ),
        ),
        (
            INVENTORY,
            |inventory| push_name(inventory, &STORAGE_UNIT_TESTS, KEPT),
            format!(
                "storage_unit's tests in scripts/test-inventory.json name {KEPT}, which the target does not build"
            ),
        ),
        (
            INVENTORY,
            |inventory| {
                let path = ["ordinary", "kestrike", "required", "kestrike", "tests"];
                push_name(inventory, &path, MOVED);
            },
            format!(
                "the library's tests in scripts/test-inventory.json name {MOVED}, which storage_unit builds"
            ),
        ),
        (
            INVENTORY,
            |inventory| {
                let path = ["ordinary", "kestrike", "required", "kestrike", "modules"];
                push_name(inventory, &path, "storage::oracle_custody_tests");
            },
            "the library's modules in scripts/test-inventory.json name storage::oracle_custody_tests, which storage_unit builds".to_owned(),
        ),
        (
            INVENTORY,
            |inventory| {
                let path = ["ordinary", "kestrike", "required", "storage_unit", "modules"];
                push_name(inventory, &path, "storage::hit_tests");
            },
            "storage_unit's modules in scripts/test-inventory.json are ['storage', 'storage::oracle_custody_tests', 'storage::hit_tests'], not ['storage', 'storage::oracle_custody_tests']".to_owned(),
        ),
        (
            INVENTORY,
            |inventory| push_name(inventory, &["miri_sweep", "tests"], MOVED),
            format!(
                "the test {MOVED} of storage that a lane runs in the library's target by name builds in storage_unit"
            ),
        ),
    ];
    for (file, change, problem) in rows {
        let scratch = Top::new();
        scratch.edit(file, change);
        assert_eq!(rule(&scratch, super::storage_unit_cited), [problem]);
    }
}

/// A record's citation exempts no name from the rule. No record cites `MOVED` or `KEPT`, so the
/// cases that read them pass a rule that holds uncited names alone. A test that a record of the
/// workspace job cites is a problem at four places: a test of `storage_unit` in the asan entry's
/// library tests, in a registry row of the library's target and in a lane's list of names, and a
/// test that the library's target keeps in `storage_unit`'s tests.
#[test]
fn a_cited_test_of_storage_named_in_another_target_than_its_own_is_a_problem() {
    const INVENTORY: &str = "scripts/test-inventory.json";
    let asan = Top::new();
    let cited = super::cited(&asan.loaded());
    let moved = committed_names(&STORAGE_UNIT_TESTS)
        .into_iter()
        .find(|test| cited.contains(&Text::from(test.as_str())))
        .expect("storage_unit's committed tests hold one that a record of the workspace job cites");
    let kept = cited
        .iter()
        .filter_map(Text::to_str)
        .find(|test| {
            super::STORAGE_LIBRARY
                .iter()
                .any(|(_, prefix)| test.starts_with(prefix))
        })
        .expect(
            "a record of the workspace job cites a test of storage that the library's target keeps",
        )
        .to_owned();
    asan.edit(INVENTORY, |inventory| {
        push_name(
            inventory,
            &["asan", "required", "kestrike", "tests"],
            &moved,
        );
    });
    let miri = Top::new();
    miri.edit("scripts/test-registry.json", |registry| {
        let mut row = first_row(registry, "miri", "kestrike").clone();
        set(&mut row, "id", &moved);
        rows(registry).push(row);
    });
    let lane = Top::new();
    lane.edit(INVENTORY, |inventory| {
        push_name(inventory, &["miri_sweep", "tests"], &moved);
    });
    let entry = Top::new();
    entry.edit(INVENTORY, |inventory| {
        push_name(inventory, &STORAGE_UNIT_TESTS, &kept);
    });
    let found =
        [&asan, &miri, &lane, &entry].map(|scratch| rule(scratch, super::storage_unit_cited));
    assert_eq!(
        found,
        [
            [format!(
                "the library's asan tests in scripts/test-inventory.json name {moved}, which storage_unit builds"
            )],
            [format!(
                "the registry's miri row of {moved} binds a test of storage_unit to the library's target"
            )],
            [format!(
                "the test {moved} of storage that a lane runs in the library's target by name builds in storage_unit"
            )],
            [format!(
                "storage_unit's tests in scripts/test-inventory.json name {kept}, which the target does not build"
            )],
        ]
    );
}

#[test]
fn a_storage_unit_entry_of_cited_tests_alone_and_a_keeper_no_lane_names_are_problems() {
    let scratch = Top::new();
    let cited = super::cited(&scratch.loaded());
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Array(tests) = at_mut(inventory, &STORAGE_UNIT_TESTS) {
            tests.retain(|test| matches!(test, Value::String(name) if cited.contains(name)));
        }
    });
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [
            "storage_unit's tests in scripts/test-inventory.json hold no test beside the ones a record of the workspace job cites"
        ]
    );
    let scratch = Top::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        rows(registry).retain(|row| !field(row, "id").starts_with("storage::churn_tests::"));
    });
    let found = rule(&scratch, super::storage_unit_cited);
    assert_eq!(
        found,
        [
            "the module storage::churn_tests:: of storage keeps its tests in the library's target and no lane names one there"
        ]
    );
}

#[test]
fn a_tracked_holder_of_the_measure_tick_variable_outside_its_places_is_a_problem() {
    let scratch = Scratch::new("selector-measure");
    let name = ["KESTRIKE_MEASURE_", "INSTALL_RUN"].concat();
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/";
    let tools = "crates/kestrike-tools/src/tools/";
    let tracked = [
        (
            "crates/kestrike/src/storage/volume/warm.rs".to_owned(),
            name.clone(),
        ),
        (format!("{cell}start-commit-recipe.md"), name.clone()),
        (
            format!("{tools}baseline_executor/environment.rs"),
            name.clone(),
        ),
        (
            "scripts/rust-lane.sh".to_owned(),
            format!(
                "{}\nexport {name}=shipped\n",
                cleared("scripts/rust-lane.sh", &name).join("\n")
            ),
        ),
        (
            "scripts/tool.sh".to_owned(),
            format!(
                "  unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTDOCFLAGS CARGO_ENCODED_RUSTDOCFLAGS RUSTDOC {name}\n"
            ),
        ),
        ("docs/agents/tools.md".to_owned(), name.clone()),
        (
            ".cargo/config.toml".to_owned(),
            format!("[env]\n{name} = \"shipped\"\n"),
        ),
        (
            ".github/workflows/ci.yml".to_owned(),
            format!("env:\n  {name}: shipped\n"),
        ),
        ("crates/kestrike/target/kept.rs".to_owned(), name.clone()),
        ("docs/unnamed.md".to_owned(), "no name\n".to_owned()),
    ];
    for (path, text) in &tracked {
        let file = scratch.0.join(path);
        fs::create_dir_all(file.parent().expect("a parent")).expect("the directory is made");
        fs::write(&file, text).expect("the file is written");
    }
    fs::write(scratch.0.join("untracked.md"), &name).expect("the file is written");
    let git = |args: &[&str]| git_in(&scratch.0, args);
    git(&["init", "-q"]);
    let mut add = vec!["add", "-f", "--"];
    add.extend(tracked.iter().map(|(path, _)| path.as_str()));
    git(&add);
    let listed = super::tracked(&scratch.0).expect("the listing reads");
    assert_eq!(listed.len(), 10, "{listed:?}");
    assert!(!listed.iter().any(|path| path == "untracked.md"));
    let found = super::holders(&scratch.0, &name).expect("the holders read");
    assert!(!found.contains("untracked.md"), "{found:?}");
    let setting = super::measure_setters(&scratch.0, &found, &name).expect("the clearers read");
    assert_eq!(
        setting,
        ["scripts/rust-lane.sh".to_owned()].into(),
        "{found:?}"
    );
    let probe = "storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick";
    let found = super::measure_problems(
        &found,
        &setting,
        &[probe.to_owned(), probe.to_owned(), probe.to_owned()],
    );
    let outside = "names the measure tick's variable outside the seam, the rig, the baseline's tool, the registry and its clearing";
    assert_eq!(
        shown(&found),
        [
            format!(".cargo/config.toml {outside}"),
            format!(".github/workflows/ci.yml {outside}"),
            format!("crates/kestrike/target/kept.rs {outside}"),
            "scripts/rust-lane.sh names the measure tick's variable on a line outside the clearing lines the rule holds".to_owned(),
            format!("scripts/tool.sh {outside}"),
        ]
    );
}

#[test]
fn a_clearer_that_names_the_measure_tick_variable_off_its_clearing_lines_sets_it() {
    let scratch = Scratch::new("selector-measure-setter");
    let name = ["KESTRIKE_MEASURE_", "INSTALL_RUN"].concat();
    let path = "scripts/rust-lane.sh";
    let file = scratch.0.join(path);
    fs::create_dir_all(file.parent().expect("a parent")).expect("the directory is made");
    let found: std::collections::BTreeSet<String> = [path.to_owned()].into();
    let kept = cleared(path, &name);
    let lines = kept.join("\n");
    let converted = kept.join("\r\n");
    let rows = [
        (format!("#!/bin/bash\n{lines}\n  exit 2\n}}\n"), false),
        (format!("{}\n", kept[0]), false),
        (format!("{lines}\nexport {name}=shipped\n"), true),
        (format!("export \\\n{lines}\n"), true),
        (format!("{lines} {name}=shipped\n"), true),
        (format!("{lines}\n{name}[0]=shipped\n"), true),
        (
            format!("{lines}\ncat <<EOF\n# $({name}=shipped cargo test)\nEOF\n"),
            true,
        ),
        (format!("{lines}\nunset {name}\n"), true),
        // A checkout that converts line endings writes each line's end as CR LF. One carriage return
        // directly ahead of a line feed belongs to the line's end; any other is a byte of its line.
        (
            format!("#!/bin/bash\r\n{converted}\r\n  exit 2\r\n}}\r\n"),
            false,
        ),
        (
            format!("{}\r\n", converted.replacen(" && ", " \r&& ", 1)),
            true,
        ),
        (format!("{converted}\r\nexport {name}=shipped\r\n"), true),
        (format!("export \\\r\n{converted}\r\n"), true),
        (format!("{}\r", kept[0]), true),
    ];
    let mut read = Vec::new();
    for (text, _) in &rows {
        fs::write(&file, text).expect("the file is written");
        let setting = super::measure_setters(&scratch.0, &found, &name).expect("the clearer reads");
        read.push((text.clone(), setting.contains(path)));
    }
    assert_eq!(read, rows);
    let elsewhere: std::collections::BTreeSet<String> = ["scripts/other.sh".to_owned()].into();
    assert_eq!(
        super::measure_setters(&scratch.0, &elsewhere, &name).expect("no clearer reads"),
        std::collections::BTreeSet::new(),
        "a path outside the clearers is read by measure_problems alone"
    );
    fs::remove_file(&file).expect("the file is removed");
    assert_eq!(
        super::measure_setters(&scratch.0, &found, &name).expect("the clearer reads"),
        found,
        "a clearer that reads as no regular file is taken as setting the variable"
    );
}

fn cleared(path: &str, name: &str) -> Vec<String> {
    let (_, kept) = super::MEASURE_CLEARING
        .iter()
        .find(|(clearer, _)| *clearer == path)
        .expect("the path is a clearer");
    kept.iter()
        .map(|line| line.replace("{tick}", name))
        .collect()
}

#[test]
fn a_link_to_a_holder_is_read_as_no_file() {
    let scratch = Scratch::new("selector-measure-link");
    let held = scratch.0.join("held.md");
    fs::write(&held, ["KESTRIKE_MEASURE_", "INSTALL_RUN"].concat()).expect("the file is written");
    symlink(&held, scratch.0.join("link.md")).expect("the link is made");
    assert!(super::regular_bytes(&held).expect("read").is_some());
    assert_eq!(
        super::regular_bytes(&scratch.0.join("link.md")).expect("read"),
        None
    );
    assert_eq!(
        super::regular_bytes(&scratch.0.join("absent.md")).expect("read"),
        None
    );
}

#[test]
fn a_lost_holder_and_another_registry_row_are_problems() {
    let warm = "crates/kestrike/src/storage/volume/warm.rs".to_owned();
    let recipe =
        "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe.md";
    let probe = "storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick";
    let setter = "crates/kestrike-tools/src/tools/baseline_executor/environment.rs";
    let both: std::collections::BTreeSet<String> =
        [warm.clone(), recipe.to_owned(), setter.to_owned()].into();
    let none = std::collections::BTreeSet::new();
    let probes = [probe.to_owned(), probe.to_owned(), probe.to_owned()];
    assert_eq!(
        shown(&super::measure_problems(&both, &none, &probes)),
        Vec::<String>::new()
    );
    let mut cleared = both.clone();
    cleared.extend(
        [
            "scripts/rust-lane.sh",
            "crates/kestrike-tools/tests/launcher.rs",
            "crates/kestrike-tools/tests/rust_lane_miri.rs",
            "docs/agents/tools.md",
        ]
        .map(str::to_owned),
    );
    assert_eq!(
        shown(&super::measure_problems(&cleared, &none, &probes)),
        Vec::<String>::new(),
        "the clearer, its cases, the launcher's cases and the guide may name the variable"
    );
    let set: std::collections::BTreeSet<String> = ["scripts/rust-lane.sh".to_owned()].into();
    assert_eq!(
        shown(&super::measure_problems(&cleared, &set, &probes)),
        [
            "scripts/rust-lane.sh names the measure tick's variable on a line outside the clearing lines the rule holds"
        ]
    );
    let mut launcher = both.clone();
    launcher.insert("scripts/tool.sh".to_owned());
    assert_eq!(
        shown(&super::measure_problems(&launcher, &none, &probes)),
        [
            "scripts/tool.sh names the measure tick's variable outside the seam, the rig, the baseline's tool, the registry and its clearing"
        ],
        "the launcher names the variable on no line"
    );
    let alone: std::collections::BTreeSet<String> = [warm].into();
    assert_eq!(
        shown(&super::measure_problems(&alone, &none, &probes)),
        [
            format!("{recipe} no longer names the measure tick's variable"),
            format!("{setter} no longer names the measure tick's variable"),
        ]
    );
    let other = [probe.to_owned(), probe.to_owned(), "a::stray".to_owned()];
    assert_eq!(
        shown(&super::measure_problems(&both, &none, &other)),
        [format!(
            "the registry rows that name the measure tick's variable are ['{probe}', '{probe}', 'a::stray'], not the probe's three"
        )]
    );
    let short = [probe.to_owned(), probe.to_owned()];
    assert_eq!(
        shown(&super::measure_problems(&both, &none, &short)),
        [format!(
            "the registry rows that name the measure tick's variable are ['{probe}', '{probe}'], not the probe's three"
        )]
    );
}

/// `measure_problems_of` returns the problems of the three paths that must name the measure tick's
/// variable, with `more` added and `less` taken out. The registry holds the probe's three rows, and
/// the set of setting clearers is empty.
fn measure_problems_of(more: &[&str], less: &[&str]) -> Vec<String> {
    let probe = "storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick";
    let must = [
        "crates/kestrike/src/storage/volume/warm.rs",
        "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe.md",
        "crates/kestrike-tools/src/tools/baseline_executor/environment.rs",
    ];
    let found: std::collections::BTreeSet<String> = must
        .iter()
        .chain(more)
        .filter(|path| !less.contains(path))
        .map(|path| (*path).to_owned())
        .collect();
    let none = std::collections::BTreeSet::new();
    shown(&super::measure_problems(
        &found,
        &none,
        &[probe.to_owned(), probe.to_owned(), probe.to_owned()],
    ))
}

const OUTSIDE: &str = "names the measure tick's variable outside the seam, the rig, the baseline's tool, the registry and its clearing";

#[test]
fn a_holder_inside_the_baseline_tool_s_directory_passes() {
    let tool = "crates/kestrike-tools/src/tools/baseline_executor/";
    let inside = [
        format!("{tool}tests.rs"),
        format!("{tool}kind.rs"),
        format!("{tool}below/environment.rs"),
    ];
    let inside: Vec<&str> = inside.iter().map(String::as_str).collect();
    assert_eq!(measure_problems_of(&inside, &[]), Vec::<String>::new());
}

#[test]
fn a_holder_in_a_sibling_tool_s_directory_is_reported() {
    let sibling = "crates/kestrike-tools/src/tools/reach_measure/environment.rs";
    assert_eq!(
        measure_problems_of(&[sibling], &[]),
        [format!("{sibling} {OUTSIDE}")]
    );
}

#[test]
fn a_holder_whose_path_only_begins_as_the_baseline_tool_s_directory_is_reported() {
    let longer = "crates/kestrike-tools/src/tools/baseline_executor_more/environment.rs";
    let file = "crates/kestrike-tools/src/tools/baseline_executor.rs";
    assert_eq!(
        measure_problems_of(&[longer, file], &[]),
        [format!("{file} {OUTSIDE}"), format!("{longer} {OUTSIDE}")],
        "a directory whose name only begins with the tool's, and a file named as the directory \
         with `.rs`"
    );
}

#[test]
fn the_baseline_tool_s_setter_without_the_name_is_reported() {
    let setter = "crates/kestrike-tools/src/tools/baseline_executor/environment.rs";
    let tests = "crates/kestrike-tools/src/tools/baseline_executor/tests.rs";
    assert_eq!(
        measure_problems_of(&[tests], &[setter]),
        [format!(
            "{setter} no longer names the measure tick's variable"
        )],
        "another file of the directory that names the variable does not stand in for the setter"
    );
}

fn lane_row<'a>(inventory: &'a mut Value, lane: &str, id: &str) -> &'a mut Value {
    match at_mut(inventory, &["qualified", lane, "rows"]) {
        Value::Array(rows) => rows
            .iter_mut()
            .find(|row| field(row, "id") == id)
            .expect("the lane holds the row"),
        other => panic!("{other:?} is no list"),
    }
}

#[test]
fn a_test_row_without_sample_lines_and_lines_of_no_row_are_problems() {
    let scratch = Top::new();
    assert_eq!(
        rule(&scratch, super::super::samples::sampled_rows),
        Vec::<String>::new()
    );
    scratch.edit("scripts/test-inventory.json", |inventory| {
        set(
            lane_row(inventory, "search", "serve-search-shallow"),
            "id",
            "a-row-with-no-samples",
        );
    });
    assert_eq!(
        rule(&scratch, super::super::samples::sampled_rows),
        [
            "the qualified row a-row-with-no-samples has no sample lines",
            "the sample lines of serve-search-shallow name no qualified test row",
        ]
    );
}

#[test]
fn a_bound_the_sample_lines_miss_leaves_its_lane_and_row_uncredited() {
    let scratch = Top::new();
    assert_eq!(
        rule(&scratch, super::super::samples::sampled_runs),
        Vec::<String>::new()
    );
    scratch.edit("scripts/test-inventory.json", |inventory| {
        set(
            lane_row(inventory, "search", "serve-search-shallow"),
            "bound",
            "^serve-search-shallow: Exhaustive Totals \\{ .*, depth: 9 \\}$",
        );
    });
    let found = rule(&scratch, super::super::samples::sampled_runs);
    assert!(
        found[0].starts_with("the sample run of the qualified lane search is not credited: "),
        "{found:?}"
    );
    assert_eq!(
        found[1..],
        [
            "the sample run of the qualified lane search leaves its row serve-search-shallow uncredited"
        ]
    );
}

#[test]
fn a_control_sequence_in_a_cohort_member_reaches_the_judge_as_a_lane_run_reads_it() {
    for planted in ["", "\x1b[1m"] {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", |inventory| {
            let row = lane_row(inventory, "campaigns", "history-cohorts");
            match at_mut(row, &["members"]) {
                Value::Array(members) => {
                    members[0] = Value::String(Text::from(format!("c1{planted}").as_str()));
                }
                other => panic!("{other:?} is no list"),
            }
        });
        let found = rule(&scratch, super::super::samples::sampled_runs);
        let refused = "the sample run of the qualified lane campaigns is not credited: ";
        match planted {
            "" => assert_eq!(found, Vec::<String>::new()),
            _ => assert!(
                found
                    .first()
                    .is_some_and(|first| first.starts_with(refused)),
                "{found:?}"
            ),
        }
    }
}

#[test]
fn a_torn_row_record_whose_tests_hold_more_than_the_case_is_a_problem() {
    let scratch = Top::new();
    assert_eq!(rule(&scratch, super::torn_row_record), Vec::<String>::new());
    scratch.edit("verification/obligations.json", |catalog| {
        let record = records(catalog)
            .iter_mut()
            .find(|record| field(record, "id") == "warm-cycles-expose-no-entry-of-a-torn-row-unit")
            .expect("the record");
        match at_mut(record, &["tests"]) {
            Value::Array(tests) => tests.push(Value::String("cycles::another_case".into())),
            other => panic!("{other:?} is no list"),
        }
    });
    let found = rule(&scratch, super::torn_row_record);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("the catalog's records that name cycles::torn_row_units"),
        "{found:?}"
    );
}

#[test]
fn an_inventory_without_the_worker_s_witnesses_is_a_problem() {
    let scratch = Top::new();
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Object(required) = at_mut(inventory, &["ordinary", "kestrike", "required"]) {
            required.remove("sim_worker");
        }
    });
    let found = rule(&scratch, super::worker_witnesses);
    assert_eq!(
        found,
        ["the ordinary kestrike entry requires no sim_worker witnesses"]
    );
}

#[test]
fn a_registry_id_with_a_lone_surrogate_is_a_problem_of_the_causes() {
    let scratch = Top::new();
    let path = scratch.scratch.0.join("scripts/test-registry.json");
    let text = fs::read_to_string(&path).expect("the registry reads");
    let (id, cause) = {
        let mut registry = json::parse(&text).expect("JSON");
        let row = first_row(&mut registry, "ordinary", "kestrike");
        (field(row, "id").to_owned(), field(row, "cause").to_owned())
    };
    let name = id.rsplit("::").next().expect("a name");
    let surrogate = format!("{}\\udc80", &id[..id.len() - name.len()]);
    let quoted = format!(
        "\"id\": {}",
        json::line(&Value::String(Text::from(id.as_str())))
    );
    assert!(text.contains(&quoted), "{quoted}");
    let edited = text.replacen(&quoted, &format!("\"id\": \"{surrogate}\""), 1);
    fs::write(&path, edited).expect("the registry is written");
    let found = rule(&scratch, super::registry_causes);
    let shown_cause = Text::from(cause.as_str()).repr();
    assert!(
        found.iter().any(|problem| problem.contains(&format!(
            "the source ignore attribute of {name} with cause {shown_cause} has no registry row"
        ))),
        "{found:?}"
    );
    assert!(
        found.iter().any(|problem| problem.contains("\\udc80")),
        "{found:?}"
    );
}

#[test]
fn a_socket_at_a_tracked_path_is_read_as_no_file() {
    let scratch = Scratch::new("selector-measure-socket");
    let held = scratch.0.join("held.md");
    fs::write(&held, ["KESTRIKE_MEASURE_", "INSTALL_RUN"].concat()).expect("the file is written");
    let git = |args: &[&str]| git_in(&scratch.0, args);
    git(&["init", "-q"]);
    git(&["add", "--", "held.md"]);
    let name = ["KESTRIKE_MEASURE_", "INSTALL_RUN"].concat();
    let found = super::holders(&scratch.0, &name).expect("the holders read");
    assert_eq!(found.into_iter().collect::<Vec<_>>(), ["held.md"]);
    fs::remove_file(&held).expect("the file goes");
    crate::genmc::case::tests::socket_at(&held);
    assert_eq!(super::regular_bytes(&held).expect("read"), None);
    let found = super::holders(&scratch.0, &name).expect("the holders read");
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn an_entry_under_a_regular_file_is_read_as_no_file() {
    let scratch = Scratch::new("selector-measure-under");
    let held = scratch.0.join("held.md");
    fs::write(&held, "text").expect("the file is written");
    assert_eq!(
        super::regular_bytes(&held.join("child")).expect("read"),
        None
    );
}

#[test]
fn a_source_reads_its_line_ends_as_python_does_and_refuses_a_pipe() {
    let scratch = Scratch::new("selector-source");
    let crlf = scratch.0.join("crlf.rs");
    fs::write(&crlf, "a\r\nb\rc\n").expect("the file is written");
    assert_eq!(super::source(&crlf).expect("read"), "a\nb\nc\n");
    let pipe = scratch.0.join("pipe.rs");
    let name = std::ffi::CString::new(pipe.as_os_str().as_encoded_bytes()).expect("a path");
    // SAFETY: `name` is a NUL-terminated path that stays alive through the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let refused = super::source(&pipe).expect_err("a pipe is no regular file");
    assert!(
        refused.to_string().ends_with("no regular file"),
        "{refused}"
    );
    symlink(&crlf, scratch.0.join("link.rs")).expect("the link is made");
    assert!(super::source(&scratch.0.join("link.rs")).is_err());
}

#[test]
fn a_linked_directory_is_no_failover_module() {
    let scratch = Scratch::new("selector-failover-walk");
    let directory = scratch.0.join("failover");
    fs::create_dir_all(directory.join("sub")).expect("the directory is made");
    let own = "macro_rules! unit_test { () => {}; }\n";
    fs::write(directory.join("mod.rs"), own).expect("written");
    fs::write(directory.join("sub/own.rs"), own).expect("written");
    let files = || -> (Vec<String>, Vec<(String, &'static str)>) {
        let census = super::own_unit_tests(&directory, |_| Ok(true)).expect("the walk reads");
        let own = census.own.into_iter().map(|(file, _)| file).collect();
        (own, census.unread)
    };
    assert_eq!(files(), (vec!["sub/own.rs".to_owned()], Vec::new()));
    symlink(directory.join("sub"), directory.join("alias")).expect("the link is made");
    assert_eq!(
        files(),
        (
            vec!["sub/own.rs".to_owned()],
            vec![("alias".to_owned(), super::LINKED)]
        )
    );
}

/// `with_plants` replaces the scratch top's link to the plant store with a directory of copies of each
/// plant's record, so a case may add a record.
fn with_plants(scratch: &Top) -> PathBuf {
    let store = scratch.scratch.0.join("verification/plants");
    fs::remove_file(&store).expect("the link is removed");
    fs::create_dir(&store).expect("the store is made");
    for entry in fs::read_dir(top().join("verification/plants")).expect("listed") {
        let entry = entry.expect("an entry");
        let record = entry.path().join("plant.json");
        if record.is_file() {
            let copy = store.join(entry.file_name());
            fs::create_dir(&copy).expect("the plant is made");
            fs::copy(&record, copy.join("plant.json")).expect("the record is copied");
        }
    }
    store
}

#[test]
fn a_plant_with_no_proof_or_a_target_that_is_no_text_is_a_problem() {
    let scratch = Top::new();
    let store = with_plants(&scratch);
    assert_eq!(rule(&scratch, super::plant_targets), Vec::<String>::new());
    for (name, record) in [
        ("zz-no-proof", "{\"target\": null}"),
        (
            "zz-numbered",
            "{\"proof\": \"storage::a_case\", \"target\": 7}",
        ),
        ("zz-list", "[]"),
        ("zz-null", "{\"proof\": \"bind::a_case\", \"target\": null}"),
        (
            "zz-twice",
            "{\"proof\": \"storage::hit_tests::a_case\", \"target\": null, \"target\": \"storage_unit\"}",
        ),
    ] {
        fs::create_dir(store.join(name)).expect("the plant is made");
        fs::write(store.join(name).join("plant.json"), record).expect("written");
    }
    assert_eq!(
        rule(&scratch, super::plant_targets),
        [
            "the plant zz-list holds no proof",
            "the plant zz-no-proof holds no proof",
            "the plant zz-null names a target that is no text",
            "the plant zz-numbered names a target that is no text",
            "the plant zz-twice holds the member target twice",
        ]
    );
}

#[test]
fn a_directory_or_a_dangling_link_at_a_plant_record_s_path_is_that_plant_s_problem() {
    let record = "{\"proof\": \"bind::a_case\"}";
    for arm in ["regular", "directory", "dangling"] {
        let scratch = Top::new();
        let plant = with_plants(&scratch).join("zz-planted");
        fs::create_dir(&plant).expect("the plant is made");
        let path = plant.join("plant.json");
        match arm {
            "regular" => fs::write(&path, record).expect("written"),
            "directory" => fs::create_dir(&path).expect("the directory is made"),
            _ => symlink(plant.join("absent"), &path).expect("the link is made"),
        }
        let found = super::plant_targets(&scratch.loaded()).map(|found| shown(&found));
        match found {
            Ok(found) => assert_eq!((arm, found), ("regular", Vec::new())),
            Err(error) => {
                let words = shown(&[super::problem_of(&error)]).join("");
                assert_ne!(arm, "regular", "{words}");
                let named = format!("unexpected {}: ", path.display());
                assert!(words.starts_with(&named), "{arm}: {words}");
            }
        }
    }
}

#[test]
fn a_miri_row_of_another_cause_than_its_ordinary_row_is_a_problem() {
    let scratch = Top::new();
    let mut id = String::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        let rows = rows(registry);
        let ordinary: Vec<String> = rows
            .iter()
            .filter(|row| field(row, "cfg") == "ordinary" && field(row, "target") == "kestrike")
            .map(|row| field(row, "id").to_owned())
            .collect();
        let row = rows
            .iter_mut()
            .find(|row| {
                field(row, "cfg") == "miri" && ordinary.iter().any(|id| id == field(row, "id"))
            })
            .expect("a miri row with an ordinary twin");
        id = field(row, "id").to_owned();
        let cause = format!("{} edited", field(row, "cause"));
        set(row, "cause", &cause);
    });
    let found = rule(&scratch, super::miri_classes);
    assert_eq!(
        found,
        [format!(
            "the miri row {id} takes another class or cause than its ordinary row"
        )]
    );
}

#[test]
fn a_miri_row_whose_id_holds_a_lone_surrogate_finds_its_ordinary_twin() {
    let scratch = Top::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        let rows = rows(registry);
        let twin = |row: &Value, cfg: &str| {
            field(row, "cfg") == cfg
                && !["interpreter-exclusion", "brittle-bound"].contains(&field(row, "class"))
        };
        let ordinary: Vec<String> = rows
            .iter()
            .filter(|row| twin(row, "ordinary") && field(row, "target") == "kestrike")
            .map(|row| field(row, "id").to_owned())
            .collect();
        let id = rows
            .iter()
            .find(|row| twin(row, "miri") && ordinary.iter().any(|id| id == field(row, "id")))
            .map(|row| field(row, "id").to_owned())
            .expect("a miri row of another class with an ordinary twin");
        let codes = id.chars().map(u32::from).chain([0xdcff]);
        let renamed = Text::from_code_points(codes).expect("code points of a text");
        for row in rows.iter_mut().filter(|row| field(row, "id") == id) {
            if let Value::Object(object) = row {
                object.insert("id", Value::String(renamed.clone()));
            }
        }
    });
    assert_eq!(rule(&scratch, super::miri_classes), Vec::<String>::new());
}

type Form = Result<super::Build, &'static str>;

fn selected(text: &str) -> Vec<(Option<String>, Form, bool)> {
    super::unit_tests(Path::new("a.rs"), text)
        .expect("the text reads")
        .into_iter()
        .map(|item| {
            let rules = if item.form.is_ok() { "()=>{};" } else { "" };
            assert_eq!(item.rules, rules);
            let leads = !(item.after_module || item.after_test);
            (item.module.as_deref().map(str::to_owned), item.form, leads)
        })
        .collect()
}

#[test]
fn unit_tests_reads_each_definition_s_form_its_module_and_its_place() {
    use super::Build::{Loom, Ordinary};
    use super::{OTHER_ATTRIBUTE, OTHER_MODULE, RAW};
    const ITEM: &str = "macro_rules! unit_test { () => {}; }";
    let rows: [(String, Option<&str>, Form, bool); 31] = [
        (ITEM.to_owned(), None, Ok(Ordinary), true),
        (format!("#[cfg(test)]\n{ITEM}"), None, Ok(Ordinary), true),
        (format!("#[cfg( test )]\n{ITEM}"), None, Ok(Ordinary), true),
        (
            format!("#[cfg(/* a */ test)]\n{ITEM}"),
            None,
            Ok(Ordinary),
            true,
        ),
        (format!("/// A line.\n{ITEM}"), None, Ok(Ordinary), true),
        (
            format!("fn helper() {{}}\n{ITEM}"),
            None,
            Ok(Ordinary),
            true,
        ),
        (
            format!("#[cfg(test)]\nmod tests {{\n    {ITEM}\n}}"),
            Some("tests"),
            Ok(Ordinary),
            true,
        ),
        (
            format!("#[cfg(test)]\nmod r#tests {{\n    {ITEM}\n}}"),
            Some("tests"),
            Ok(Ordinary),
            true,
        ),
        (
            format!("#[cfg(all(test, loom))]\npub(crate) mod authority_model {{ {ITEM} }}"),
            Some("authority_model"),
            Ok(Loom),
            true,
        ),
        (format!("mod before;\n{ITEM}"), None, Ok(Ordinary), false),
        (
            format!("#[tokio::test]\nasync fn early() {{}}\n{ITEM}"),
            None,
            Ok(Ordinary),
            false,
        ),
        (
            format!("#[/* a */ test]\nfn early() {{}}\n{ITEM}"),
            None,
            Ok(Ordinary),
            false,
        ),
        (
            format!("#[cfg_attr(test, test)]\nfn early() {{}}\n{ITEM}"),
            None,
            Ok(Ordinary),
            false,
        ),
        (
            format!(
                "#[cfg_attr(all(test, unix), allow(dead_code), tokio::test)]\nasync fn early() {{}}\n{ITEM}"
            ),
            None,
            Ok(Ordinary),
            false,
        ),
        (
            format!("#[cfg_attr(unix, cfg_attr(test, test))]\nfn early() {{}}\n{ITEM}"),
            None,
            Ok(Ordinary),
            false,
        ),
        (
            format!("#[cfg_attr(test, allow(dead_code))]\nfn early() {{}}\n{ITEM}"),
            None,
            Ok(Ordinary),
            true,
        ),
        (
            format!("#[cfg(not(test))]\n{ITEM}"),
            None,
            Err(OTHER_ATTRIBUTE),
            true,
        ),
        (
            format!("#[allow(unused_macros)]\n{ITEM}"),
            None,
            Err(OTHER_ATTRIBUTE),
            true,
        ),
        (
            format!("#[cfg(test)]\n#[cfg(not(test))]\n{ITEM}"),
            None,
            Err(OTHER_ATTRIBUTE),
            true,
        ),
        (
            format!("#[cfg_attr(test, cfg(any()))]\n{ITEM}"),
            None,
            Err(OTHER_ATTRIBUTE),
            true,
        ),
        (
            format!("#[cfg(all(test, loom))]\n{ITEM}"),
            None,
            Err(OTHER_ATTRIBUTE),
            true,
        ),
        (
            format!("#![cfg(not(test))]\n{ITEM}"),
            None,
            Err(OTHER_ATTRIBUTE),
            true,
        ),
        (
            format!("#[cfg(test)]\nmod tests {{\n    #![cfg(not(test))]\n    {ITEM}\n}}"),
            Some("tests"),
            Err(OTHER_ATTRIBUTE),
            true,
        ),
        (
            format!("#[cfg(test)]\nmod tests {{\n    #[cfg(test)]\n    {ITEM}\n}}"),
            Some("tests"),
            Err(OTHER_ATTRIBUTE),
            true,
        ),
        (
            format!("mod tests {{ {ITEM} }}"),
            Some("tests"),
            Err(OTHER_MODULE),
            true,
        ),
        (
            format!("#[cfg(not(test))]\nmod tests {{ {ITEM} }}"),
            Some("tests"),
            Err(OTHER_MODULE),
            true,
        ),
        (
            format!("#[cfg(all(loom, test))]\nmod tests {{ {ITEM} }}"),
            Some("tests"),
            Err(OTHER_MODULE),
            true,
        ),
        (
            format!("#[cfg(test)]\nmod outer {{ mod inner {{ {ITEM} }} }}"),
            None,
            Err(OTHER_MODULE),
            true,
        ),
        (
            format!("fn holder() {{ {ITEM} }}"),
            None,
            Err(OTHER_MODULE),
            true,
        ),
        (
            "macro_rules! r#unit_test { () => {}; }".to_owned(),
            None,
            Err(RAW),
            true,
        ),
        (
            "#[cfg(test)]\nmod tests { macro_rules! r#unit_test { () => {}; } }".to_owned(),
            Some("tests"),
            Err(RAW),
            true,
        ),
    ];
    for (text, module, form, leads) in rows {
        assert_eq!(
            selected(&text),
            [(module.map(str::to_owned), form, leads)],
            "{text}"
        );
    }
    assert_eq!(
        selected(&format!("{ITEM}\n#[cfg(test)]\nmod tests {{ {ITEM} }}")),
        [
            (None, Ok(Ordinary), true),
            (Some("tests".to_owned()), Ok(Ordinary), true)
        ]
    );
    for text in [
        format!("// {ITEM}"),
        format!("/* {ITEM} */"),
        format!("const TEXT: &str = \"{ITEM}\";"),
        "macro_rules! other_test { () => {}; }".to_owned(),
    ] {
        assert_eq!(selected(&text), [], "{text}");
    }
    assert!(super::unit_tests(Path::new("a.rs"), UNIT_TEST).is_err());
}

/// A refused definition keeps an empty `rules`, so a chain of nested definitions holds one spelled
/// copy of its text, in the accepted outermost definition.
#[test]
fn a_refused_unit_test_keeps_no_copy_of_its_body() {
    use super::Build::Ordinary;
    use super::OTHER_MODULE;
    let chain = (0..4).fold("()=>{};".to_owned(), |inner, _| {
        format!("() => {{ macro_rules! unit_test {{ {inner} }} }};")
    });
    let text = format!("macro_rules! unit_test {{ {chain} }}");
    let found: Vec<(Form, usize)> = super::unit_tests(Path::new("a.rs"), &text)
        .expect("the text reads")
        .into_iter()
        .map(|item| (item.form, item.rules.len()))
        .collect();
    let spelled: String = chain.split_whitespace().collect();
    let mut expected = vec![(Ok(Ordinary), spelled.len())];
    expected.extend([(Err(OTHER_MODULE), 0); 4]);
    assert_eq!(found, expected);
}

const UNIT_TEST: &str = "macro_rules! unit_test {";

const KEEPER: &str = "macro_rules! unit_test {\n    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };\n}\n";

fn keeper_problem(words: &str) -> String {
    format!("the unit_test! of crates/kestrike/src/storage/lookup_tests.rs{words}")
}

#[test]
fn a_keeper_whose_unit_test_stands_in_a_comment_is_no_keeper() {
    let commented: String = KEEPER.lines().map(|line| format!("// {line}\n")).collect();
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    replace_in(&storage.join("lookup_tests.rs"), KEEPER, &commented);
    let found = rule(&scratch, super::storage_unit_cited);
    assert_eq!(found.len(), 1, "{found:?}");
    let (own, expected) = found[0].split_once(", not ").expect("the two lists");
    assert!(
        own.starts_with("the modules of storage that define their own unit_test! are [")
            && !own.contains("'lookup_tests.rs'")
            && expected.contains("'lookup_tests.rs'"),
        "{found:?}"
    );
}

#[test]
fn a_keeper_s_unit_test_in_a_form_outside_the_tree_s_is_a_problem_by_its_form() {
    use super::{OTHER_ATTRIBUTE, OTHER_MODULE, RAW, SEVERAL};
    let rows = [
        (format!("#[cfg(not(test))]\n{KEEPER}"), OTHER_ATTRIBUTE),
        (format!("#[cfg(loom)]\n{KEEPER}"), OTHER_ATTRIBUTE),
        (
            format!("#[cfg(feature = \"absent\")]\n{KEEPER}"),
            OTHER_ATTRIBUTE,
        ),
        (
            format!("#[cfg(test)]\n#[cfg(not(test))]\n{KEEPER}"),
            OTHER_ATTRIBUTE,
        ),
        (
            format!("#[cfg_attr(test, cfg(any()))]\n{KEEPER}"),
            OTHER_ATTRIBUTE,
        ),
        (format!("mod inner {{\n{KEEPER}}}\n"), OTHER_MODULE),
        (
            format!("#[cfg(test)]\nmod outer {{\nmod inner {{\n{KEEPER}}}\n}}\n"),
            OTHER_MODULE,
        ),
        (KEEPER.replace("! unit_test {", "! r#unit_test {"), RAW),
        (format!("{KEEPER}{KEEPER}"), SEVERAL),
        (
            format!("#[test]\nfn early() {{}}\n{KEEPER}"),
            " stands behind a module or a test of its module",
        ),
        (
            format!("#[cfg_attr(test, test)]\nfn early() {{}}\n{KEEPER}"),
            " stands behind a module or a test of its module",
        ),
        (
            format!("#[/* a */ test]\nfn early() {{}}\n{KEEPER}"),
            " stands behind a module or a test of its module",
        ),
        (
            format!("mod early;\n{KEEPER}"),
            " stands behind a module or a test of its module",
        ),
        (
            format!("#[cfg(test)]\nmod inner {{\n{KEEPER}}}\n"),
            " stands in another module than the one whose tests it keeps",
        ),
        (
            format!("#[cfg(test)]\nmod lookup_tests {{\n{KEEPER}}}\n"),
            " stands in another module than the one whose tests it keeps",
        ),
    ];
    for (to, words) in rows {
        let scratch = Top::new();
        let storage = with_storage(&scratch);
        replace_in(&storage.join("lookup_tests.rs"), KEEPER, &to);
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [keeper_problem(words)],
            "{to}"
        );
    }
}

#[test]
fn the_root_s_unit_test_in_a_form_outside_the_tree_s_is_the_one_problem() {
    use super::{OTHER_ATTRIBUTE, OTHER_MODULE, RAW, SEVERAL};
    let root = format!("#[cfg(test)]\n{UNIT_TEST}");
    let rows = [
        (
            format!("#[cfg(not(test))]\n{UNIT_TEST}"),
            OTHER_ATTRIBUTE,
        ),
        (
            format!("#[cfg(all(test, loom))]\n{UNIT_TEST}"),
            OTHER_ATTRIBUTE,
        ),
        ("#[cfg(test)]\nmacro_rules! r#unit_test {".to_owned(), RAW),
        (
            format!("#[cfg(test)]\nmacro_rules! unit_test {{ () => {{}}; }}\n{root}"),
            SEVERAL,
        ),
        (
            "#[cfg(test)]\nmod inner { macro_rules! unit_test { () => {}; } }\n#[cfg(test)]\nmacro_rules! other_test {"
                .to_owned(),
            OTHER_MODULE,
        ),
        (
            format!("#[test]\nfn early() {{}}\n{root}"),
            " stands behind a test of its module",
        ),
    ];
    for (to, words) in rows {
        let scratch = Top::new();
        let storage = with_storage(&scratch);
        replace_in(&storage.join("mod.rs"), &root, &to);
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [format!(
                "the unit_test! of crates/kestrike/src/storage/mod.rs{words}"
            )],
            "{to}"
        );
    }
}

fn unmounted_in(module: &str, file: &str, link: &str) -> String {
    let root = format!("crates/kestrike/src/{module}/");
    format!("the keeper {root}{file} has no mount this check reads: {root}{link}")
}

fn storage_file(name: &str) -> &'static str {
    super::STORAGE_LIBRARY
        .iter()
        .map(|(file, _)| *file)
        .find(|file| super::stem(file).rsplit('/').next() == Some(name))
        .expect("a keeper of the name")
}

fn unmounted(file: &str, link: &str) -> String {
    unmounted_in("failover", file, link)
}

fn edited<T>(path: &Path, change: impl FnOnce(&Path), read: impl FnOnce() -> T) -> T {
    let source = fs::read(path).expect("the source reads");
    change(path);
    let found = read();
    fs::write(path, source).expect("the source is written back");
    found
}

fn failover_edit(scratch: &Top, failover: &Path, file: &str, text: &str, by: &str) -> Vec<String> {
    edited(
        &failover.join(file),
        |path| replace_in(path, text, by),
        || rule(scratch, super::failover_unit_cited),
    )
}

const UNREAD: &str = " under attributes outside the forms this check reads";
const LOOM_ALONE_LINE: &str =
    " for the Loom build alone, and the ordinary build compiles its tests";

#[test]
fn a_failover_keeper_line_the_ordinary_build_leaves_out_is_a_problem() {
    let line = "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\"))]\nmod tenure_replay_tests;\n";
    let ordinary = "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\"))]";
    let holder = "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]";
    let declares = |words: &str| format!("mod.rs declares the keeper tenure_replay_tests{words}");
    let absent = "mod.rs holds no mod line of the keeper tenure_replay_tests".to_owned();
    let rows = [
        (
            "#[cfg(any())]\nmod tenure_replay_tests;\n".to_owned(),
            declares(UNREAD),
        ),
        (
            format!("{ordinary}\nmod tenure_replay_tests {{\n    #![cfg(any())]\n}}\n"),
            absent.clone(),
        ),
        (
            format!("{ordinary}\nmod tenure_replay_tests {{\n    #![r#cfg(any())]\n}}\n"),
            absent.clone(),
        ),
        (
            "#[cfg(any())]\nunsafe mod tenure_replay_tests;\n".to_owned(),
            declares(UNREAD),
        ),
        (
            format!("{ordinary}\nmod tenure_replay_tests {{}}\n"),
            absent,
        ),
        ("mod tenure_replay_tests;\n".to_owned(), declares(UNREAD)),
        (
            format!("{holder}\nmod tenure_replay_tests;\n"),
            declares(UNREAD),
        ),
        (
            "#[cfg(all(test, loom))]\nmod tenure_replay_tests;\n".to_owned(),
            declares(LOOM_ALONE_LINE),
        ),
        (format!("{line}{line}"), declares(" in several mod lines")),
    ];
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    assert_eq!(rule(&scratch, super::failover_unit_cited), [""; 0]);
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (to, link) in rows {
        let problems = failover_edit(&scratch, &failover, "mod.rs", line, &to);
        found.push((to.clone(), problems));
        expected.push((to, vec![unmounted("tenure_replay_tests.rs", &link)]));
    }
    assert_eq!(found, expected);
}

#[test]
fn the_checkout_mounts_each_failover_keeper() {
    assert_eq!(rule(&Top::new(), super::failover_unit_cited), [""; 0]);
}

#[test]
fn a_failover_keeper_whose_own_mod_line_is_deleted_is_a_problem() {
    let ordinary = "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\"))]\n";
    let rows = [
        (
            "reconcile_tests.rs",
            "#[path = \"creation_replay_tests.rs\"]\npub(in crate::failover) mod creation_replay;\n"
                .to_owned(),
            "creation_replay_tests.rs",
            "creation_replay",
        ),
        (
            "mod.rs",
            format!("{ordinary}mod detect_route_replay_tests;\n"),
            "detect_route_replay_tests.rs",
            "detect_route_replay_tests",
        ),
        (
            "reconcile_tests.rs",
            "#[path = \"loss_replay_tests.rs\"]\nmod loss_replay;\n".to_owned(),
            "loss_replay_tests.rs",
            "loss_replay",
        ),
        (
            "planned/request.rs",
            "#[cfg(test)]\n#[path = \"request_tests.rs\"]\nmod tests;\n".to_owned(),
            "planned/request_tests.rs",
            "tests",
        ),
        (
            "report.rs",
            "#[cfg(test)]\nmod sha256_tests;\n".to_owned(),
            "report/sha256_tests.rs",
            "sha256_tests",
        ),
        (
            "reconcile_tests.rs",
            "#[path = \"standbys_replay_tests.rs\"]\nmod standbys_replay;\n".to_owned(),
            "standbys_replay_tests.rs",
            "standbys_replay",
        ),
        (
            "mod.rs",
            format!("{ordinary}mod tenure_replay_tests;\n"),
            "tenure_replay_tests.rs",
            "tenure_replay_tests",
        ),
    ];
    let keepers: Vec<&str> = rows.iter().map(|(_, _, keeper, _)| *keeper).collect();
    let library: Vec<&str> = super::FAILOVER_LIBRARY
        .iter()
        .map(|(file, _)| *file)
        .collect();
    assert_eq!(keepers, library);
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    assert_eq!(rule(&scratch, super::failover_unit_cited), [""; 0]);
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (parent, line, keeper, name) in rows {
        found.push((
            keeper,
            failover_edit(&scratch, &failover, parent, &line, ""),
        ));
        let link = format!("{parent} holds no mod line of the keeper {name}");
        expected.push((keeper, vec![unmounted(keeper, &link)]));
    }
    assert_eq!(found, expected);
}

#[test]
fn the_check_refuses_a_tree_whose_failover_keeper_lost_its_mod_line() {
    let rows = [
        (
            "mod.rs",
            "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\"))]\nmod tenure_replay_tests;\n",
            unmounted(
                "tenure_replay_tests.rs",
                "mod.rs holds no mod line of the keeper tenure_replay_tests",
            ),
        ),
        (
            "reconcile_tests.rs",
            "#[path = \"creation_replay_tests.rs\"]\npub(in crate::failover) mod creation_replay;\n",
            unmounted(
                "creation_replay_tests.rs",
                "reconcile_tests.rs holds no mod line of the keeper creation_replay",
            ),
        ),
    ];
    let lines = |scratch: &Top| -> (u8, Vec<u8>, Vec<String>) {
        let mut err = Vec::new();
        let (code, out) = checked(&scratch.scratch.0, &mut err);
        let lines = String::from_utf8_lossy(&err)
            .lines()
            .map(str::to_owned)
            .collect();
        (code, out, lines)
    };
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    let before = lines(&scratch);
    assert!(
        !before.2.iter().any(|line| line.contains("the keeper ")),
        "{before:?}"
    );
    for (parent, line, problem) in rows {
        let (code, out, after) = edited(
            &failover.join(parent),
            |path| replace_in(path, line, ""),
            || lines(&scratch),
        );
        let refusal = format!("select-tests: {problem}");
        let added: Vec<&String> = after
            .iter()
            .filter(|line| !before.2.contains(line))
            .collect();
        let lost: Vec<&String> = before
            .2
            .iter()
            .filter(|line| !after.contains(line))
            .collect();
        assert_eq!(
            (code, out, added, lost),
            (2, Vec::new(), vec![&refusal], Vec::new())
        );
    }
}

#[test]
fn a_failover_keeper_below_a_link_the_check_refuses_is_a_problem() {
    let ordinary = "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\"))]\n";
    let holder = "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\n";
    let replays = [
        ("creation_replay_tests.rs", "creation_replay"),
        ("loss_replay_tests.rs", "loss_replay"),
        ("standbys_replay_tests.rs", "standbys_replay"),
    ];
    let below_reconcile = |link: &dyn Fn(&str) -> String| -> Vec<String> {
        replays
            .iter()
            .map(|(keeper, name)| unmounted(keeper, &link(name)))
            .collect()
    };
    let rows = [
        (
            "mod.rs",
            format!("{ordinary}pub(crate) mod reconcile_tests;\n"),
            String::new(),
            below_reconcile(&|_| "mod.rs holds no mod line of the keeper reconcile_tests".into()),
        ),
        (
            "mod.rs",
            format!("{ordinary}pub(crate) mod reconcile_tests;\n"),
            "#[cfg(all(test, loom))]\npub(crate) mod reconcile_tests;\n".to_owned(),
            below_reconcile(&|_| {
                format!("mod.rs declares the keeper reconcile_tests{LOOM_ALONE_LINE}")
            }),
        ),
        (
            "reconcile_tests.rs",
            "use core::num::{NonZeroU16, NonZeroU32};\n".to_owned(),
            "#![cfg(any())]\nuse core::num::{NonZeroU16, NonZeroU32};\n".to_owned(),
            below_reconcile(&|name| {
                format!("reconcile_tests.rs declares the keeper {name}{UNREAD}")
            }),
        ),
        (
            "reconcile_tests.rs",
            "#[path = \"endbind_replay_tests.rs\"]\n".to_owned(),
            "#[path = concat!(\"endbind_replay_tests.rs\")]\n".to_owned(),
            below_reconcile(&|name| {
                format!(
                    "reconcile_tests.rs holds a #[path] attribute this check cannot resolve, so it reads no mount of the keeper {name}"
                )
            }),
        ),
        (
            "mod.rs",
            format!("{holder}pub mod planned;\n"),
            "#[cfg(any())]\npub mod planned;\n".to_owned(),
            vec![unmounted(
                "planned/request_tests.rs",
                &format!("mod.rs declares the keeper planned{UNREAD}"),
            )],
        ),
        (
            "planned/mod.rs",
            "pub mod request;\n".to_owned(),
            String::new(),
            vec![unmounted(
                "planned/request_tests.rs",
                "planned/mod.rs holds no mod line of the keeper request",
            )],
        ),
        (
            "planned/mod.rs",
            "pub mod request;\n".to_owned(),
            "pub mod request {}\n".to_owned(),
            vec![unmounted(
                "planned/request_tests.rs",
                "planned/mod.rs holds no mod line of the keeper tests",
            )],
        ),
        (
            "mod.rs",
            format!("{holder}pub mod report;\n"),
            String::new(),
            vec![unmounted(
                "report/sha256_tests.rs",
                "mod.rs holds no mod line of the keeper report",
            )],
        ),
    ];
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    assert_eq!(rule(&scratch, super::failover_unit_cited), [""; 0]);
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (parent, text, to, problems) in rows {
        found.push((
            to.clone(),
            failover_edit(&scratch, &failover, parent, &text, &to),
        ));
        expected.push((to, problems));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_failover_keeper_s_path_line_is_read_in_the_forms_that_mount_its_file() {
    const PATH: &str = "#[path = \"creation_replay_tests.rs\"]\n";
    const OTHER_FILE: &str = " without one #[path] this check resolves to the keeper's file";
    const CREATION: &str = "creation_replay_tests.rs";
    let line = format!("{PATH}pub(in crate::failover) mod creation_replay;\n");
    let named = "pub(in crate::failover) mod creation_replay;\n";
    let declares = |words: &str| {
        vec![(
            CREATION,
            format!("reconcile_tests.rs declares the keeper creation_replay{words}"),
        )]
    };
    let beside_unresolved = || {
        let unresolved = |name: &str| {
            format!(
                "reconcile_tests.rs holds a #[path] attribute this check cannot resolve, so it reads no mount of the keeper {name}"
            )
        };
        [
            declares(OTHER_FILE),
            vec![
                ("loss_replay_tests.rs", unresolved("loss_replay")),
                ("standbys_replay_tests.rs", unresolved("standbys_replay")),
            ],
        ]
        .concat()
    };
    let rows = [
        (
            format!("#[path = \"./creation_replay_tests.rs\"]\n{named}"),
            Vec::new(),
        ),
        (
            format!("#[path = r\"creation_replay_tests.rs\"]\n{named}"),
            Vec::new(),
        ),
        (format!("#[cfg(test)]\n{line}"), Vec::new()),
        (format!("{PATH}#[cfg(test)]\n{named}"), Vec::new()),
        (
            format!("#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\n{line}"),
            Vec::new(),
        ),
        (named.to_owned(), declares(OTHER_FILE)),
        (
            format!("#[path = \"creation_replay.rs\"]\n{named}"),
            declares(OTHER_FILE),
        ),
        (
            format!("#[path = \"../creation_replay_tests.rs\"]\n{named}"),
            beside_unresolved(),
        ),
        (
            format!("#[path = concat!(\"creation_replay_tests.rs\")]\n{named}"),
            beside_unresolved(),
        ),
        (
            format!("#[path = \"report/../creation_replay_tests.rs\"]\n{named}"),
            beside_unresolved(),
        ),
        (
            format!("#[path = \"linked/../creation_replay_tests.rs\"]\n{named}"),
            beside_unresolved(),
        ),
        (
            format!("#[path = \"absent/../creation_replay_tests.rs\"]\n{named}"),
            beside_unresolved(),
        ),
        (
            format!("#[path = \"mod.rs/../creation_replay_tests.rs\"]\n{named}"),
            beside_unresolved(),
        ),
        (format!("{PATH}{line}"), declares(OTHER_FILE)),
        (
            format!("#[cfg_attr(test, path = \"creation_replay_tests.rs\")]\n{named}"),
            declares(OTHER_FILE),
        ),
        (format!("#[cfg(any())]\n{line}"), declares(UNREAD)),
        (
            format!("#[cfg(test)]\n#[cfg(test)]\n{line}"),
            declares(UNREAD),
        ),
        (
            format!("#[cfg(all(test, loom))]\n{line}"),
            declares(LOOM_ALONE_LINE),
        ),
        (format!("{line}{line}"), declares(" in several mod lines")),
        (
            format!("{PATH}pub(in crate::failover) mod creation_replay {{}}\n"),
            vec![(
                CREATION,
                "reconcile_tests.rs holds no mod line of the keeper creation_replay".to_owned(),
            )],
        ),
    ];
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    let elsewhere = scratch.scratch.0.join("elsewhere");
    fs::create_dir_all(elsewhere.join("inner")).expect("the directory is made");
    fs::write(elsewhere.join(CREATION), "").expect("the file is written");
    symlink(elsewhere.join("inner"), failover.join("linked")).expect("the link is made");
    let linked = format!("crates/kestrike/src/failover/linked{}", super::LINKED);
    assert_eq!(
        rule(&scratch, super::failover_unit_cited),
        std::slice::from_ref(&linked)
    );
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (to, links) in rows {
        found.push((
            to.clone(),
            failover_edit(&scratch, &failover, "reconcile_tests.rs", &line, &to),
        ));
        let keepers = links.iter().map(|(keeper, link)| unmounted(keeper, link));
        let problems: Vec<String> = [linked.clone()].into_iter().chain(keepers).collect();
        expected.push((to, problems));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_failover_keeper_s_path_with_a_parent_step_is_a_problem() {
    const OTHER_FILE: &str = " without one #[path] this check resolves to the keeper's file";
    let line = "#[cfg(test)]\n#[path = \"request_tests.rs\"]\nmod tests;\n";
    let rows = [
        (
            "#[cfg(test)]\n#[path = \"./request_tests.rs\"]\nmod tests;\n",
            Vec::new(),
        ),
        (
            "#[cfg(test)]\n#[path = \"../planned/request_tests.rs\"]\nmod tests;\n",
            vec![unmounted(
                "planned/request_tests.rs",
                &format!("planned/request.rs declares the keeper tests{OTHER_FILE}"),
            )],
        ),
    ];
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (to, problems) in rows {
        found.push((
            to,
            failover_edit(&scratch, &failover, "planned/request.rs", line, to),
        ));
        expected.push((to, problems));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_failover_keeper_s_path_whose_last_component_is_empty_or_a_dot_is_a_problem() {
    const OTHER_FILE: &str = " without one #[path] this check resolves to the keeper's file";
    let keepers = [
        (
            "reconcile_tests.rs",
            "#[path = \"creation_replay_tests.rs\"]\npub(in crate::failover) mod creation_replay;\n",
            "creation_replay_tests.rs",
            "creation_replay_tests.rs",
            "creation_replay",
        ),
        (
            "planned/request.rs",
            "#[cfg(test)]\n#[path = \"request_tests.rs\"]\nmod tests;\n",
            "request_tests.rs",
            "planned/request_tests.rs",
            "tests",
        ),
    ];
    let forms = [
        ("{}/", false),
        ("{}/.", false),
        ("{}//", false),
        ("{}/./", false),
        ("{}/./.", false),
        ("./{}/", false),
        (".//{}", true),
        ("././{}", true),
    ];
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    assert_eq!(rule(&scratch, super::failover_unit_cited), [""; 0]);
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (parent, line, written, keeper, name) in keepers {
        let link = format!("{parent} declares the keeper {name}{OTHER_FILE}");
        for (form, mounts) in forms {
            let path = form.replace("{}", written);
            let to = line.replace(&format!("\"{written}\""), &format!("\"{path}\""));
            assert_ne!(to, line);
            found.push((
                to.clone(),
                failover_edit(&scratch, &failover, parent, line, &to),
            ));
            let problems = if mounts {
                Vec::new()
            } else {
                vec![unmounted(keeper, &link)]
            };
            expected.push((to, problems));
        }
    }
    assert_eq!(found, expected);
}

#[test]
fn a_second_path_mount_of_a_failover_keeper_s_file_is_a_problem() {
    let rows = [
        (
            "reconcile_tests.rs",
            "#[path = \"creation_replay_tests.rs\"]\npub(in crate::failover) mod creation_replay;\n",
            "#[path = \"creation_replay_tests.rs\"]\nmod again;\n",
            "creation_replay_tests.rs",
            "creation_replay",
        ),
        (
            "reconcile_tests.rs",
            "#[path = \"loss_replay_tests.rs\"]\nmod loss_replay;\n",
            "#[cfg(test)]\n#[path = \"./loss_replay_tests.rs\"]\nmod again;\n",
            "loss_replay_tests.rs",
            "loss_replay",
        ),
        (
            "planned/request.rs",
            "#[cfg(test)]\n#[path = \"request_tests.rs\"]\nmod tests;\n",
            "#[cfg(test)]\n#[path = \"request_tests.rs\"]\nmod again;\n",
            "planned/request_tests.rs",
            "tests",
        ),
        (
            "reconcile_tests.rs",
            "#[path = \"standbys_replay_tests.rs\"]\nmod standbys_replay;\n",
            "#[cfg_attr(test, path = \"standbys_replay_tests.rs\")]\nmod again;\n",
            "standbys_replay_tests.rs",
            "standbys_replay",
        ),
    ];
    let keepers: Vec<&str> = rows.iter().map(|(_, _, _, keeper, _)| *keeper).collect();
    let path_mounted: Vec<&str> = super::FAILOVER_LIBRARY
        .iter()
        .filter(|(file, prefix)| {
            *prefix != format!("failover::{}::", super::stem(file).replace('/', "::"))
        })
        .map(|(file, _)| *file)
        .collect();
    assert_eq!(keepers, path_mounted);
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    assert_eq!(rule(&scratch, super::failover_unit_cited), [""; 0]);
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (parent, line, second, keeper, name) in rows {
        let link =
            format!("{parent} declares the keeper {name} under another name through #[path]");
        for to in [format!("{line}{second}"), format!("{second}{line}")] {
            found.push((
                to.clone(),
                failover_edit(&scratch, &failover, parent, line, &to),
            ));
            expected.push((to, vec![unmounted(keeper, &link)]));
        }
    }
    assert_eq!(found, expected);
}

fn nested_modules(depth: usize) -> String {
    format!("{}{}\n", "mod deep {".repeat(depth), "}".repeat(depth))
}

fn nested_attributes(depth: usize) -> String {
    format!(
        "#[{}path = \"aside.rs\"{}]\nmod aside;\n",
        "cfg_attr(test, ".repeat(depth - 1),
        ")".repeat(depth - 1)
    )
}

#[test]
fn a_failover_holder_whose_groups_nest_past_the_bound_is_the_rule_s_fault() {
    const BOUND: usize = 128;
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    let path = failover.join("reconcile_tests.rs");
    let source = fs::read_to_string(&path).expect("the source reads");
    assert!(source.ends_with('\n'));
    let line = source.matches('\n').count() + 1;
    let fault = format!(
        "unexpected {}: line {line}: its groups nest deeper than {BOUND}",
        path.display()
    );
    type Nested = fn(usize) -> String;
    let shapes: [(&str, Nested); 2] = [
        ("inline modules", nested_modules),
        ("cfg_attr", nested_attributes),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (shape, nested) in shapes {
        for (depth, problems) in [(BOUND, Vec::new()), (BOUND + 1, vec![fault.clone()])] {
            fs::write(&path, format!("{source}{}", nested(depth))).expect("the source is written");
            let read = match super::failover_unit_cited(&scratch.loaded()) {
                Ok(problems) => shown(&problems),
                Err(error) => shown(&[super::problem_of(&error)]),
            };
            found.push((shape, depth, read));
            expected.push((shape, depth, problems));
        }
    }
    assert_eq!(found, expected);
}

#[test]
fn a_storage_keeper_declared_inline_beside_its_mod_line_is_a_problem() {
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    let line = "#[cfg(all(test, loom))]\nmod credit_model;\n";
    let inline = "#[cfg(all(test, not(loom)))]\nmod credit_model {}\n";
    replace_in(&storage.join("mod.rs"), line, &format!("{line}{inline}"));
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [unmounted_in(
            "storage",
            "credit_model.rs",
            "mod.rs declares the keeper credit_model in several mod lines"
        )]
    );
}

/// `with_net` isolates each case's edits of `net` from the checkout. Its plant store holds a plant whose
/// proof `net::client` keeps in the library's target and one whose proof builds in `net_unit`.
fn with_net(scratch: &Top) -> PathBuf {
    let crates = scratch.scratch.0.join("crates");
    fs::remove_file(&crates).expect("the link is removed");
    let net = crates.join("kestrike/src/net");
    fs::create_dir_all(&net).expect("the source directory is made");
    for entry in fs::read_dir(top().join("crates/kestrike/src/net")).expect("the directory lists") {
        let entry = entry.expect("an entry");
        if entry.file_type().expect("the entry's type").is_file() {
            fs::copy(entry.path(), net.join(entry.file_name())).expect("the file is copied");
        }
    }
    let root = "crates/kestrike/src/mod.rs";
    fs::copy(top().join(root), scratch.scratch.0.join(root)).expect("the root is copied");
    // The catalog cites tests that these modules below a directory of `net` keep.
    fs::create_dir(net.join("takeover_history_tests")).expect("the directory is made");
    for leaf in ["preserve_replay.rs", "join_replay.rs"] {
        let kept = Path::new("takeover_history_tests").join(leaf);
        let from = top().join("crates/kestrike/src/net").join(&kept);
        fs::copy(from, net.join(&kept)).expect("the file is copied");
    }
    write_plants(
        scratch,
        &[
            ("a-net", "net::client::tests::a_case", None),
            ("b-net-moved", "net::put_tests::a_case", Some("net_unit")),
        ],
    );
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
    net
}

fn net_rules(loaded: &Loaded) -> (Vec<String>, Vec<String>) {
    let read = |rule: super::Rule| shown(&rule(loaded).expect("the rule reads its inputs"));
    (read(super::net_unit_cited), read(super::plant_targets))
}

fn cite(scratch: &Top, test: &str) {
    scratch.edit("verification/obligations.json", |catalog| {
        let Value::Array(records) = at_mut(catalog, &["records"]) else {
            panic!("the catalog holds its records");
        };
        let record = records
            .iter_mut()
            .find(|record| field(record, "job") == "workspace")
            .expect("a record of the workspace job");
        push_name(record, &["tests"], test);
    });
}

fn add_plant(scratch: &Top, name: &str, proof: &str) {
    let plant = scratch.scratch.0.join("verification/plants").join(name);
    fs::create_dir(&plant).expect("the plant's directory is made");
    fs::write(
        plant.join("plant.json"),
        format!("{{\"proof\": \"{proof}\"}}\n"),
    )
    .expect("the record is written");
}

fn plant_problem(name: &str, proof: &str) -> String {
    format!("the plant {name} names another test target than the one that builds its proof {proof}")
}

/// When the tests under `under` and outside `kept` build in `net_unit`, `net_unit_cited` requires
/// `net_unit`'s entry to list each of them that a record of the workspace job cites.
fn moved(loaded: &Loaded, under: &[&str], kept: &[&str]) -> Vec<String> {
    let found: Vec<String> = super::cited(loaded)
        .iter()
        .map(ToString::to_string)
        .filter(|test| {
            under.iter().any(|prefix| test.starts_with(prefix))
                && !kept.iter().any(|prefix| test.starts_with(prefix))
        })
        .map(|test| {
            format!("the cited test {test} of net_unit is missing from net_unit's tests in scripts/test-inventory.json")
        })
        .collect();
    assert!(
        !found.is_empty(),
        "a record of the workspace job cites a test under {under:?} outside {kept:?}"
    );
    found
}

const LEFT_OUT: &str = "the net modules that stay in the library's target leave out net::client";

fn client_moved(loaded: &Loaded) -> Vec<String> {
    [
        vec![LEFT_OUT.to_owned()],
        moved(loaded, &["net::client::"], &[]),
    ]
    .concat()
}

const CLIENT_PLANT: &str = "the plant a-net names another test target than the one that builds its proof net::client::tests::a_case";

/// Where a comment or a string literal holds the `unit_test!` of `net/client.rs`, the rules assign the
/// tests of `net::client` to `net_unit`.
#[test]
fn a_keeper_of_net_client_in_a_comment_or_a_string_leaves_its_cited_tests_under_net_unit_s_entry() {
    let lines: String = KEEPER.lines().map(|line| format!("// {line}\n")).collect();
    let forms = [
        lines,
        format!("/* {KEEPER} */\n"),
        format!("/* /* */\n{KEEPER} */\n"),
        format!("const _: &str = \"{KEEPER}\";\n"),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for form in forms {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("client.rs"), KEEPER, &form);
        let loaded = scratch.loaded();
        found.push((form.clone(), net_rules(&loaded)));
        let plants = vec![CLIENT_PLANT.to_owned()];
        expected.push((form, (client_moved(&loaded), plants)));
    }
    assert_eq!(found, expected);
}

/// When the case removes the `unit_test!` of `net/client.rs` and writes `mod client;` inside a comment
/// or a string literal above the root's `unit_test!`, the rules assign the tests of `net::client` to
/// `net_unit`.
#[test]
fn a_mod_line_in_a_comment_or_a_string_above_the_root_s_unit_test_keeps_no_test_of_net() {
    let forms = [
        "/*\nmod client;\n*/\n",
        "/* /* */\nmod client;\n*/\n",
        "const _: &str = \"\nmod client;\n\";\n",
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for form in forms {
        let scratch = Top::new();
        above_the_root(&scratch, form, false);
        let loaded = scratch.loaded();
        found.push((form, net_rules(&loaded)));
        let plants = vec![CLIENT_PLANT.to_owned()];
        expected.push((form, (client_moved(&loaded), plants)));
    }
    assert_eq!(found, expected);
}

/// The fixture removes the `unit_test!` from `net/client.rs` to isolate the effect of `line`, which it
/// writes above the root's `unit_test!`. Where `moves` is true, it also drops the `mod client;` below
/// the root, so `line` holds the one declaration of `client`.
fn above_the_root(scratch: &Top, line: &str, moves: bool) {
    let root = format!("#[cfg(test)]\n{UNIT_TEST}");
    let net = with_net(scratch);
    replace_in(
        &net.join("client.rs"),
        &format!("#[cfg(test)]\n{KEEPER}"),
        "",
    );
    if moves {
        replace_in(&net.join("mod.rs"), "\nmod client;\n", "\n");
    }
    replace_in(&net.join("mod.rs"), &root, &format!("{line}{root}"));
}

#[test]
fn a_mod_line_above_the_root_s_unit_test_under_another_attribute_keeps_no_test_of_net() {
    let unread = "crates/kestrike/src/net/mod.rs declares the module client above its unit_test! under attributes outside the forms this check reads";
    let rows = [
        "#[cfg(any())]\nmod client;\n",
        "#[cfg(not(test))]\nmod client;\n",
        "#[cfg(all(test, loom))]\nmod client;\n",
        "#[cfg(test)]\n#[path = \"client.rs\"]\nmod client;\n",
        "#[cfg(all(test, target_os = \"lin ux\", target_pointer_width = \"64\"))]\nmod client;\n",
        "#[cfg(any())]\nmod client {}\n",
        "mod client {\n    #![cfg(any())]\n}\n",
        "mod client {\n    #![cfg_attr(test, cfg(any()))]\n}\n",
        "mod client {\n    #![r#cfg(any())]\n}\n",
        "#[cfg(any())]\nunsafe mod client;\n",
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for line in rows {
        let scratch = Top::new();
        above_the_root(&scratch, line, false);
        let loaded = scratch.loaded();
        found.push((line, net_rules(&loaded)));
        let cited = [vec![unread.to_owned()], client_moved(&loaded)].concat();
        expected.push((line, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_module_file_with_an_inner_cfg_above_the_root_s_unit_test_keeps_no_test_of_net() {
    let unread = "crates/kestrike/src/net/mod.rs declares the module client above its unit_test! under attributes outside the forms this check reads";
    let rows = [
        "#![cfg(any())]\n",
        "# /* a */ ! [cfg(any())]\n",
        "#\u{b}![cfg(any())]\n",
        "#\u{85}\u{200e}![cfg(any())]\n",
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for inner in rows {
        let scratch = Top::new();
        above_the_root(&scratch, "mod client;\n", true);
        let client = scratch.scratch.0.join("crates/kestrike/src/net/client.rs");
        let source = fs::read_to_string(&client).expect("the source reads");
        fs::write(&client, format!("{inner}{source}")).expect("the file is written");
        let loaded = scratch.loaded();
        found.push((inner, net_rules(&loaded)));
        let cited = [vec![unread.to_owned()], client_moved(&loaded)].concat();
        expected.push((inner, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

/// The check uses the root's `unit_test!` as the boundary for module declarations, even when an
/// earlier line comment contains `macro_rules! unit_test {`.
#[test]
fn a_mod_line_above_the_root_s_unit_test_in_a_form_the_check_reads_keeps_its_module_s_tests() {
    let rows = [
        "mod client;\n",
        "#[cfg(test)]\npub(crate) mod client;\n",
        "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\"))]\nmod client;\n",
        "#[cfg(/* a */ test)]\nmod client;\n",
        "mod r#client;\n",
        "// macro_rules! unit_test {\nmod client;\n",
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for line in rows {
        let scratch = Top::new();
        above_the_root(&scratch, line, true);
        found.push((line, net_rules(&scratch.loaded())));
        expected.push((line, (Vec::new(), Vec::new())));
    }
    assert_eq!(found, expected);
}

/// A test in an inline module above the root's `unit_test!` satisfies a targetless plant's proof
/// requirement.
#[test]
fn an_inline_module_above_the_root_s_unit_test_keeps_its_tests() {
    let root = format!("#[cfg(test)]\n{UNIT_TEST}");
    let scratch = Top::new();
    let net = with_net(&scratch);
    let line = "#[cfg(test)]\nmod inline_tests {\n    #[test]\n    fn a_case() {}\n}\n";
    replace_in(&net.join("mod.rs"), &root, &format!("{line}{root}"));
    add_plant(&scratch, "c-inline", "net::inline_tests::a_case");
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
}

/// The check reports `client` as declared on both sides of the root's `unit_test!` even when the
/// declarations have mutually exclusive `cfg` conditions.
#[test]
fn a_module_declared_above_and_below_the_root_s_unit_test_keeps_no_test_of_net() {
    let above = "#[cfg(all(test, target_arch = \"aarch64\", target_os = \"linux\", not(miri), not(loom)))]\nmod client;\n";
    let both = "crates/kestrike/src/net/mod.rs declares the module client both above and below its unit_test!";
    let rows = [
        "\n#[cfg(target_arch = \"x86_64\")]\nmod client;\n",
        "\n#[cfg(target_arch = \"x86_64\")]\nmod client {}\n",
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for below in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("mod.rs"), "\nmod client;\n", below);
        let root = format!("#[cfg(test)]\n{UNIT_TEST}");
        replace_in(&net.join("mod.rs"), &root, &format!("{above}{root}"));
        replace_in(
            &net.join("client.rs"),
            &format!("#[cfg(test)]\n{KEEPER}"),
            "",
        );
        let loaded = scratch.loaded();
        found.push((below, net_rules(&loaded)));
        let cited = [vec![both.to_owned()], client_moved(&loaded)].concat();
        expected.push((below, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_keeper_of_net_client_in_a_refused_form_is_its_problem_and_keeps_no_test() {
    use super::{BEHIND, ELSEWHERE, OTHER_ATTRIBUTE, OTHER_BUILD, OTHER_MODULE, RAW, SEVERAL};
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let elsewhere = kept.replace("library_unit_test", "net_unit_test");
    let rows = [
        (
            format!("#[cfg(not(test))]\n{KEEPER}"),
            vec![OTHER_ATTRIBUTE],
        ),
        (format!("#![cfg(test)]\n{kept}"), vec![OTHER_ATTRIBUTE]),
        (kept.replace("! unit_test {", "! r#unit_test {"), vec![RAW]),
        (format!("mod inner {{\n{KEEPER}}}\n"), vec![OTHER_MODULE]),
        (
            format!("#[cfg(test)]\nmod outer {{\nmod inner {{\n{KEEPER}}}\n}}\n"),
            vec![OTHER_MODULE],
        ),
        (format!("{kept}{KEEPER}"), vec![SEVERAL]),
        (format!("mod early;\n{kept}"), vec![BEHIND]),
        (format!("#[test]\nfn early() {{}}\n{kept}"), vec![BEHIND]),
        (
            format!("#[cfg_attr(test, test)]\nfn early() {{}}\n{kept}"),
            vec![BEHIND],
        ),
        (
            format!("#[/* a */ test]\nfn early() {{}}\n{kept}"),
            vec![BEHIND],
        ),
        (format!("#[r#test]\nfn early() {{}}\n{kept}"), vec![BEHIND]),
        (format!("#[test()]\nfn early() {{}}\n{kept}"), vec![BEHIND]),
        (
            format!("#[test = \"a\"]\nfn early() {{}}\n{kept}"),
            vec![BEHIND],
        ),
        (
            format!("#[cfg_attr(test, r#test)]\nfn early() {{}}\n{kept}"),
            vec![BEHIND],
        ),
        (
            format!("#[r#cfg_attr(test, test)]\nfn early() {{}}\n{kept}"),
            vec![BEHIND],
        ),
        (elsewhere.clone(), vec![ELSEWHERE]),
        (
            format!("#[cfg(all(test, loom))]\nmod tests {{\n{KEEPER}}}\n"),
            vec![OTHER_BUILD],
        ),
        (format!("mod early;\n{elsewhere}"), vec![ELSEWHERE, BEHIND]),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (to, words) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("client.rs"), &kept, &to);
        let loaded = scratch.loaded();
        found.push((to.clone(), net_rules(&loaded)));
        let refused = words
            .iter()
            .map(|words| format!("the unit_test! of crates/kestrike/src/net/client.rs{words}"));
        let cited = refused.chain(client_moved(&loaded)).collect();
        expected.push((to, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

/// `net_rules` recognizes the `net/client.rs` keeper under `#[cfg(/* a */ test)]`. It also
/// recognizes the keeper when an earlier function's `cfg_attr` installs `test::helper`, or both
/// `allow(dead_code)` and `helper::test::thing`.
#[test]
fn a_comment_inside_the_attribute_of_a_keeper_of_net_client_keeps_its_tests() {
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let rows = [
        format!("#[cfg(/* a */ test)]\n{KEEPER}"),
        format!("#[cfg_attr(test, test::helper)]\nfn early() {{}}\n{kept}"),
        format!(
            "#[cfg_attr(test, allow(dead_code), helper::test::thing)]\nfn early() {{}}\n{kept}"
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for to in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("client.rs"), &kept, &to);
        found.push((to.clone(), net_rules(&scratch.loaded())));
        expected.push((to, (Vec::new(), Vec::new())));
    }
    assert_eq!(found, expected);
}

/// The keeper covers only tests in its module, whose listed name keeps `r#` for a reserved word
/// alone.
#[test]
fn a_keeper_inside_a_test_module_of_net_client_keeps_that_module_s_tests_alone() {
    let rows = [
        ("kept_tests", "kept_tests"),
        ("r#kept_tests", "kept_tests"),
        ("r#yield", "r#yield"),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (name, listed) in rows {
        let kept = format!("net::client::{listed}::a_case");
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(
            &net.join("client.rs"),
            &format!("#[cfg(test)]\n{KEEPER}"),
            &format!(
                "#[cfg(test)]\nmod {name} {{\n{KEEPER}    #[test]\n    fn a_case() {{}}\n}}\n"
            ),
        );
        cite(&scratch, &kept);
        add_plant(&scratch, "c-kept", &kept);
        let loaded = scratch.loaded();
        assert!(super::cited(&loaded).contains(&Text::from(kept.as_str())));
        found.push((name, net_rules(&loaded)));
        let module = format!("net::client::{listed}::");
        let moved = moved(&loaded, &["net::client::"], &[module.as_str()]);
        let cited = [vec![LEFT_OUT.to_owned()], moved].concat();
        expected.push((name, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_keeper_below_a_directory_of_net_keeps_its_own_module_s_tests() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    replace_in(&net.join("client.rs"), &kept, "");
    fs::create_dir(net.join("client")).expect("the directory is made");
    fs::write(net.join("client/route.rs"), kept).expect("the file is written");
    let route = Text::from("net::client::route::");
    let loaded = scratch.loaded();
    assert!(
        super::cited(&loaded)
            .iter()
            .any(|test| test.starts_with(&route)),
        "a record of the workspace job cites a test of net::client::route"
    );
    let moved = moved(&loaded, &["net::client::"], &["net::client::route::"]);
    let cited = [vec![LEFT_OUT.to_owned()], moved].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn a_keeper_in_the_mod_rs_of_a_directory_of_net_keeps_its_directory_s_tests() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    fs::create_dir(net.join("client")).expect("the directory is made");
    fs::rename(net.join("client.rs"), net.join("client/mod.rs")).expect("the file moves");
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
}

#[test]
fn a_keeper_in_a_directory_named_mod_keeps_its_own_module_s_tests_alone() {
    const CHILD: &str = "net::client::r#mod::a_case";
    let scratch = Top::new();
    let net = with_net(&scratch);
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    replace_in(&net.join("client.rs"), &kept, "");
    replace_in(
        &net.join("client.rs"),
        "pub mod route;\n",
        "pub mod route;\n#[cfg(test)]\nmod r#mod;\n",
    );
    fs::create_dir_all(net.join("client/mod")).expect("the directory is made");
    let source = format!("{kept}#[test]\nfn a_case() {{}}\n");
    fs::write(net.join("client/mod/mod.rs"), source).expect("the file is written");
    cite(&scratch, CHILD);
    add_plant(&scratch, "c-mod", CHILD);
    let loaded = scratch.loaded();
    assert!(super::cited(&loaded).contains(&Text::from(CHILD)));
    let moved = moved(&loaded, &["net::client::"], &["net::client::r#mod::"]);
    let cited = [vec![LEFT_OUT.to_owned()], moved].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn a_keeper_in_a_file_its_parent_mounts_under_another_path_keeps_no_test() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let live = fs::read_to_string(net.join("client.rs")).expect("the source reads");
    fs::write(net.join("client_live.rs"), live.replace(&kept, "")).expect("the file is written");
    replace_in(
        &net.join("mod.rs"),
        "\nmod client;\n",
        "\n#[path = \"client_live.rs\"]\nmod client;\n",
    );
    let loaded = scratch.loaded();
    let mount = "crates/kestrike/src/net/mod.rs declares the keeper client under attributes outside the forms this check reads";
    let cited = [vec![mount.to_owned()], client_moved(&loaded)].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn a_keeper_in_a_nested_file_no_mod_line_mounts_keeps_no_test() {
    const STALE: &str = "net::fetch::close_tests::a_case";
    let scratch = Top::new();
    let net = with_net(&scratch);
    fs::create_dir(net.join("fetch")).expect("the directory is made");
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    fs::write(net.join("fetch/close_tests.rs"), kept).expect("the file is written");
    cite(&scratch, STALE);
    add_plant(&scratch, "c-close", STALE);
    let cited = vec![
        "crates/kestrike/src/net/fetch.rs declares the keeper close_tests under attributes outside the forms this check reads".to_owned(),
        format!("the cited test {STALE} of net_unit is missing from net_unit's tests in scripts/test-inventory.json"),
    ];
    let plants = vec![plant_problem("c-close", STALE)];
    assert_eq!(net_rules(&scratch.loaded()), (cited, plants));
}

#[test]
fn a_keeper_in_a_file_no_mod_line_reaches_keeps_no_test_and_is_a_problem() {
    const STALE: &str = "net::stale_tests::a_case";
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let raw = kept.replace("! unit_test {", "! r#unit_test {");
    let rows = [
        ("stale_tests.rs", kept.clone(), "stale_tests", None),
        (
            "put_replay_fixtures/stale_tests.rs",
            raw,
            "put_replay_fixtures",
            Some(super::RAW),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, source, link, form) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        fs::create_dir_all(net.join("put_replay_fixtures")).expect("the directory is made");
        fs::write(net.join(file), source).expect("the file is written");
        cite(&scratch, STALE);
        add_plant(&scratch, "c-stale", STALE);
        found.push((file, net_rules(&scratch.loaded())));
        let form =
            form.map(|words| format!("the unit_test! of crates/kestrike/src/net/{file}{words}"));
        let cited: Vec<String> = form
            .into_iter()
            .chain([
                unmounted_in(
                    "net",
                    file,
                    &format!("mod.rs holds no mod line of the keeper {link}"),
                ),
                format!(
                    "the cited test {STALE} of net_unit is missing from net_unit's tests in scripts/test-inventory.json"
                ),
            ])
            .collect();
        expected.push((file, (cited, vec![plant_problem("c-stale", STALE)])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_keeper_in_a_file_another_file_mounts_through_path_keeps_no_test_and_is_a_problem() {
    const CLOSE: &str = "net::fetch::close_tests::a_case";
    const PROBE: &str = "net::fetch::probe::a_case";
    let renamed = |parent: &str, keeper: &str| {
        format!(
            "crates/kestrike/src/net/{parent} declares the keeper {keeper} under another name through #[path]"
        )
    };
    let rows = [
        (
            "owner_tenure_tests",
            "",
            renamed("owner.rs", "owner_tenure_tests"),
            None,
        ),
        (
            "fetch_close_tests",
            "",
            renamed("fetch.rs", "fetch_close_tests"),
            Some(CLOSE),
        ),
        (
            "kept_probe",
            "#[cfg(test)]\n#[path = \"./kept_probe.rs\"]\nmod probe;\n",
            renamed("fetch.rs", "kept_probe"),
            Some(PROBE),
        ),
        (
            "raw_probe",
            "#[cfg_attr(test, path = r#\"raw_probe.rs\"#)]\nmod probe;\n",
            renamed("fetch.rs", "raw_probe"),
            Some(PROBE),
        ),
        (
            "macro_probe",
            "#[path = concat!(\"macro_probe.rs\")]\nmod probe;\n",
            "crates/kestrike/src/net/fetch.rs holds a #[path] attribute this check cannot resolve, so it reads no mount of the keeper macro_probe".to_owned(),
            Some(PROBE),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (keeper, mount, problem, test) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        let path = net.join(format!("{keeper}.rs"));
        let source = if mount.is_empty() {
            fs::read_to_string(&path).expect("the source reads")
        } else {
            let parent = fs::read_to_string(net.join("fetch.rs")).expect("the parent reads");
            fs::write(net.join("fetch.rs"), format!("{parent}{mount}"))
                .expect("the parent is written");
            String::new()
        };
        fs::write(&path, format!("#[cfg(test)]\n{KEEPER}{source}")).expect("the file is written");
        let mut cited = vec![problem];
        let mut plants = Vec::new();
        if let Some(test) = test {
            cite(&scratch, test);
            add_plant(&scratch, "c-close", test);
            cited.push(format!(
                "the cited test {test} of net_unit is missing from net_unit's tests in scripts/test-inventory.json"
            ));
            plants.push(plant_problem("c-close", test));
        }
        found.push((keeper, net_rules(&scratch.loaded())));
        expected.push((keeper, (cited, plants)));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_keeper_file_mounted_through_path_that_does_not_read_is_the_fault_of_each_rule() {
    let rows: [&[u8]; 2] = [b"// A line.\r", b"\xff"];
    let mut found = Vec::new();
    for prefix in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        let path = net.join("owner_tenure_tests.rs");
        let source = fs::read(&path).expect("the source reads");
        let keeper = format!("#[cfg(test)]\n{KEEPER}");
        fs::write(&path, [prefix, keeper.as_bytes(), &source].concat())
            .expect("the file is written");
        let rules: [super::Rule; 2] = [super::net_unit_cited, super::plant_targets];
        let loaded = scratch.loaded();
        for read in rules {
            let fault = read(&loaded)
                .err()
                .map(|error| shown(&[super::problem_of(&error)]).join(""));
            let opens = format!("unexpected {}: ", path.display());
            let refused = fault
                .as_deref()
                .is_some_and(|words| words.starts_with(&opens));
            found.push((prefix, refused, fault));
        }
    }
    assert!(found.iter().all(|(_, refused, _)| *refused), "{found:#?}");
}

#[test]
fn a_holder_whose_conditional_paths_give_more_scopes_than_the_walk_s_bound_is_the_rule_s_fault() {
    let nested = |depth: usize| {
        let open = "#[cfg_attr(loom, path = \"moved\")]\nmod inner {\n".repeat(depth);
        format!("{open}{}", "}\n".repeat(depth))
    };
    let mut found = Vec::new();
    for depth in [11, 12] {
        let scratch = Top::new();
        let net = with_net(&scratch);
        append_to(&net.join("mod.rs"), "#[cfg(test)]\nmod holder;\n");
        let holder = net.join("holder.rs");
        fs::write(&holder, nested(depth)).expect("the file is written");
        let keeper = format!("#[cfg(test)]\n{KEEPER}");
        fs::write(net.join("stale_tests.rs"), keeper).expect("the file is written");
        let fault = super::net_unit_cited(&scratch.loaded())
            .err()
            .map(|error| shown(&[super::problem_of(&error)]).join(""));
        let expected = (depth == 12).then(|| {
            format!(
                "unexpected {}: the path attributes of its inline modules give more than 4096 scopes to walk",
                holder.display()
            )
        });
        found.push((depth, fault == expected, fault));
    }
    assert!(found.iter().all(|(_, held, _)| *held), "{found:#?}");
}

#[test]
fn a_keeper_in_a_file_whose_name_keeps_r_hash_keeps_no_test() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let source = fs::read_to_string(net.join("client.rs")).expect("the source reads");
    fs::write(net.join("r#client.rs"), &source).expect("the file is written");
    replace_in(
        &net.join("client.rs"),
        &format!("#[cfg(test)]\n{KEEPER}"),
        "",
    );
    let loaded = scratch.loaded();
    let stale = unmounted_in(
        "net",
        "r#client.rs",
        "mod.rs holds no mod line of the keeper r#client",
    );
    let cited = [vec![stale], client_moved(&loaded)].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn a_keeper_below_an_ancestor_the_check_does_not_read_keeps_no_test() {
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let loom = "crates/kestrike/src/net/mod.rs declares the keeper client for the Loom build alone, and the ordinary build compiles its tests";
    let inner = "crates/kestrike/src/net/client.rs declares the keeper inner under attributes outside the forms this check reads";
    let moved = " under attributes outside the forms this check reads";
    let rows = [
        (
            "#[cfg(all(test, loom))]\nmod client;\n",
            "pub mod route;\n",
            loom.to_owned(),
        ),
        (
            "#[path = \"client.rs\"]\nmod client;\n",
            "pub mod route;\n",
            unmounted_in(
                "net",
                "client/route.rs",
                &format!("mod.rs declares the keeper client{moved}"),
            ),
        ),
        (
            "mod client;\n",
            "#[cfg(test)]\nmod inner {\n    #![cfg(any())]\n    pub mod route;\n}\n",
            inner.to_owned(),
        ),
        (
            "mod client;\n",
            "#[cfg(test)]\nmod inner {\n    #![path = \"elsewhere\"]\n    pub mod route;\n}\n",
            unmounted_in(
                "net",
                "client/inner/route.rs",
                &format!("client.rs declares the keeper inner{moved}"),
            ),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (client, route, problem) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("client.rs"), &kept, "");
        replace_in(
            &net.join("mod.rs"),
            "\nmod client;\n",
            &format!("\n{client}"),
        );
        replace_in(&net.join("client.rs"), "pub mod route;\n", route);
        let below = if route.contains("inner") {
            "client/inner"
        } else {
            "client"
        };
        fs::create_dir_all(net.join(below)).expect("the directory is made");
        fs::write(net.join(below).join("route.rs"), &kept).expect("the file is written");
        let loaded = scratch.loaded();
        found.push((client, net_rules(&loaded)));
        let cited = [vec![problem], client_moved(&loaded)].concat();
        expected.push((client, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_keeper_below_a_module_file_with_an_inner_cfg_keeps_no_test() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    replace_in(&net.join("client.rs"), &kept, "");
    let source = fs::read_to_string(net.join("client.rs")).expect("the source reads");
    fs::write(net.join("client.rs"), format!("#![cfg(any())]\n{source}"))
        .expect("the file is written");
    fs::create_dir(net.join("client")).expect("the directory is made");
    fs::write(net.join("client/route.rs"), &kept).expect("the file is written");
    let loaded = scratch.loaded();
    let inner = "crates/kestrike/src/net/client.rs declares the keeper route under attributes outside the forms this check reads";
    let cited = [vec![inner.to_owned()], client_moved(&loaded)].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn a_keeper_no_mod_line_reaches_below_a_refused_ancestor_is_a_problem() {
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let loom = "crates/kestrike/src/net/mod.rs declares the keeper client for the Loom build alone, and the ordinary build compiles its tests";
    let stale = unmounted_in(
        "net",
        "client/stale.rs",
        "mod.rs declares the keeper client for the Loom build alone, and the ordinary build compiles its tests",
    );
    let rows = [(kept, Some(stale)), ("// A line.\r".to_owned(), None)];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (source, stale) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(
            &net.join("mod.rs"),
            "\nmod client;\n",
            "\n#[cfg(all(test, loom))]\nmod client;\n",
        );
        fs::create_dir(net.join("client")).expect("the directory is made");
        fs::write(net.join("client/stale.rs"), &source).expect("the file is written");
        let loaded = scratch.loaded();
        found.push((source.clone(), net_rules(&loaded)));
        let own: Vec<String> = [loom.to_owned()].into_iter().chain(stale).collect();
        let cited = [own, client_moved(&loaded)].concat();
        expected.push((source, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_file_no_mod_line_reaches_that_does_not_read_as_source_is_the_fault_of_each_rule() {
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let rows = [
        (
            "put_replay_fixtures/torn.rs",
            format!("// A line.\r{kept}"),
            false,
        ),
        ("put_replay_fixtures/open.rs", format!("/*\n{kept}"), false),
        ("client/stale.rs", format!("/*\n{kept}"), true),
    ];
    let mut found = Vec::new();
    for (file, source, below_a_refused_ancestor) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        if below_a_refused_ancestor {
            replace_in(
                &net.join("mod.rs"),
                "\nmod client;\n",
                "\n#[cfg(all(test, loom))]\nmod client;\n",
            );
        }
        let path = net.join(file);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(&path, source).expect("the file is written");
        let rules: [super::Rule; 2] = [super::net_unit_cited, super::plant_targets];
        let loaded = scratch.loaded();
        for read in rules {
            let fault = read(&loaded)
                .err()
                .map(|error| shown(&[super::problem_of(&error)]).join(""));
            let opens = format!("unexpected {}: ", path.display());
            let refused = fault
                .as_deref()
                .is_some_and(|words| words.starts_with(&opens));
            found.push((file, refused, fault));
        }
    }
    assert!(found.iter().all(|(_, refused, _)| *refused), "{found:#?}");
}

#[test]
fn a_keeper_below_an_inline_module_keeps_its_own_module_s_tests() {
    const KEPT: &str = "net::client::inner::kept::a_case";
    let scratch = Top::new();
    let net = with_net(&scratch);
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    replace_in(&net.join("client.rs"), &kept, "");
    replace_in(
        &net.join("client.rs"),
        "pub mod route;\n",
        "pub mod route;\n#[cfg(test)]\nmod inner {\n    mod kept;\n}\n",
    );
    fs::create_dir_all(net.join("client/inner")).expect("the directory is made");
    let source = format!("{kept}#[test]\nfn a_case() {{}}\n");
    fs::write(net.join("client/inner/kept.rs"), source).expect("the file is written");
    cite(&scratch, KEPT);
    add_plant(&scratch, "c-inner", KEPT);
    let loaded = scratch.loaded();
    let moved = moved(&loaded, &["net::client::"], &["net::client::inner::kept::"]);
    let cited = [vec![LEFT_OUT.to_owned()], moved].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn a_keeper_file_of_net_client_mounted_twice_or_by_an_unread_line_keeps_no_test() {
    let shown = "crates/kestrike/src/net/mod.rs declares the keeper client";
    let aarch64 =
        "#[cfg(all(test, target_arch = \"aarch64\", target_os = \"linux\", not(miri), not(loom)))]";
    let rows = [
        (
            format!(
                "\n{aarch64}\nmod client;\n#[cfg(target_arch = \"x86_64\")]\nmod client {{}}\n"
            ),
            " in several mod lines",
        ),
        (
            "\nmod client;\n#[cfg(test)]\n#[path = \"client.rs\"]\nmod client_again;\n".to_owned(),
            " under another name through #[path]",
        ),
        (
            "\n#[cfg(any())]\nunsafe mod client;\n".to_owned(),
            " under attributes outside the forms this check reads",
        ),
        (
            "\nmod client;\n#[cfg_attr(test, path = \"client.rs\")]\nmod client_again;\n"
                .to_owned(),
            " under another name through #[path]",
        ),
        (
            "\nmod client;\n#[path = r\"client.rs\"]\nmod client_again;\n".to_owned(),
            " under another name through #[path]",
        ),
        (
            "\nmod client;\n#[path = \"./client.rs\"]\nmod client_again;\n".to_owned(),
            " under another name through #[path]",
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (lines, words) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("mod.rs"), "\nmod client;\n", &lines);
        let loaded = scratch.loaded();
        found.push((lines.clone(), net_rules(&loaded)));
        let cited = [vec![format!("{shown}{words}")], client_moved(&loaded)].concat();
        expected.push((lines, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_keeper_file_that_another_file_of_net_mounts_through_a_path_keeps_no_test() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let again = "#[cfg(test)]\n#[path = \"client.rs\"]\nmod client_again;\n";
    append_to(&net.join("ownership.rs"), again);
    let loaded = scratch.loaded();
    let refused = "crates/kestrike/src/net/ownership.rs declares the keeper client under another name through #[path]";
    let cited = [vec![refused.to_owned()], client_moved(&loaded)].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn a_keeper_of_net_whose_file_name_holds_the_word_path_is_refused_at_a_second_mount() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    append_to(&net.join("mod.rs"), "#[cfg(test)]\nmod path_x;\n");
    let (missing, plant) = stale_keeper(&scratch, &net, "path_x.rs", "c-path");
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
    let again = "#[cfg(test)]\n#[path = \"path_x.rs\"]\nmod x_again;\n";
    append_to(&net.join("ownership.rs"), again);
    let refused = "crates/kestrike/src/net/ownership.rs declares the keeper path_x under another name through #[path]";
    let cited = [vec![refused.to_owned()], missing].concat();
    assert_eq!(net_rules(&scratch.loaded()), (cited, plant));
}

#[test]
fn a_second_mount_in_net_behind_a_comment_that_holds_a_quote_is_refused() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let again = "#[cfg(test)]\n#[path /* \" */ = \"client.rs\"]\nmod client_again;\n";
    append_to(&net.join("ownership.rs"), again);
    let loaded = scratch.loaded();
    let refused = "crates/kestrike/src/net/ownership.rs declares the keeper client under another name through #[path]";
    let cited = [vec![refused.to_owned()], client_moved(&loaded)].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn a_path_the_check_cannot_resolve_beside_the_keepers_of_net_refuses_them() {
    let unread = |keeper: &str| {
        format!(
            "crates/kestrike/src/net/mod.rs holds a #[path] attribute this check cannot resolve, so it reads no mount of the keeper {keeper}"
        )
    };
    let rows = [
        "#[path = concat!(\"client.rs\")]\nmod client_again;\n",
        "#[path = \"client\\x2ers\"]\nmod client_again;\n",
        "#[path = \"/client.rs\"]\nmod client_again;\n",
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for line in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(
            &net.join("mod.rs"),
            "\nmod client;\n",
            &format!("\nmod client;\n{line}"),
        );
        let loaded = scratch.loaded();
        found.push((line, net_rules(&loaded)));
        let kept = [
            "net::client::",
            "net::owner::",
            "net::takeover_history_tests::preserve_replay::",
            "net::takeover_history_tests::join_replay::",
        ];
        let cited = [
            vec![
                unread("client"),
                unread("owner"),
                // One for each of the two keepers below that module.
                unread("takeover_history_tests"),
                unread("takeover_history_tests"),
                LEFT_OUT.to_owned(),
            ],
            moved(&loaded, &kept, &[]),
        ]
        .concat();
        expected.push((line, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

#[test]
fn an_inline_module_under_a_path_attribute_is_no_second_mount_of_a_keeper_file() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    replace_in(
        &net.join("mod.rs"),
        "\nmod client;\n",
        "\nmod client;\n#[path = \"client.rs\"]\nmod client_again {}\n",
    );
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
}

#[test]
fn a_keeper_in_a_file_its_parent_mounts_for_the_loom_build_alone_keeps_no_test() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    replace_in(&net.join("client.rs"), &kept, "");
    replace_in(
        &net.join("client.rs"),
        "pub mod route;\n",
        "pub mod route;\n#[cfg(all(test, loom))]\nmod loom_only;\n",
    );
    fs::create_dir(net.join("client")).expect("the directory is made");
    let source = format!("{kept}#[test]\nfn a_case() {{}}\n");
    fs::write(net.join("client/loom_only.rs"), source).expect("the file is written");
    cite(&scratch, "net::client::loom_only::a_case");
    let loaded = scratch.loaded();
    let loom = "crates/kestrike/src/net/client.rs declares the keeper loom_only for the Loom build alone, and the ordinary build compiles its tests";
    let cited = [vec![loom.to_owned()], client_moved(&loaded)].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

#[test]
fn the_refused_keepers_of_two_net_files_stand_in_the_order_of_their_paths() {
    use super::{RAW, SEVERAL};
    let scratch = Top::new();
    let net = with_net(&scratch);
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let raw = kept.replace("! unit_test {", "! r#unit_test {");
    replace_in(&net.join("owner.rs"), &kept, &format!("{kept}{KEEPER}"));
    replace_in(&net.join("client.rs"), &kept, &raw);
    let loaded = scratch.loaded();
    let cited = [
        vec![
            format!("the unit_test! of crates/kestrike/src/net/client.rs{RAW}"),
            format!("the unit_test! of crates/kestrike/src/net/owner.rs{SEVERAL}"),
            LEFT_OUT.to_owned(),
        ],
        moved(&loaded, &["net::client::", "net::owner::"], &[]),
    ]
    .concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));
}

/// `net_unit_cited` and `plant_targets` each report one problem for a missing, repeated or refused
/// root `unit_test!` of `net/mod.rs`.
#[test]
fn the_net_root_s_unit_test_in_a_refused_form_is_the_one_problem_of_each_rule() {
    use super::{OTHER_ATTRIBUTE, OTHER_MODULE, RAW, SEVERAL};
    const ROOT: &str = "crates/kestrike/src/net/mod.rs";
    let root = format!("#[cfg(test)]\n{UNIT_TEST}");
    let whole = format!(
        "#[cfg(test)]\n{}",
        KEEPER.replace("library_unit_test", "net_unit_test")
    );
    let commented: String = whole.lines().map(|line| format!("// {line}\n")).collect();
    let other = "#[cfg(test)]\nmacro_rules! other_test {";
    let none = format!("{ROOT} defines no unit_test! of the modules declared below it");
    let rows = [
        (
            root.clone(),
            format!("#[cfg(not(test))]\n{UNIT_TEST}"),
            format!("the unit_test! of {ROOT}{OTHER_ATTRIBUTE}"),
        ),
        (
            root.clone(),
            "#[cfg(test)]\nmacro_rules! r#unit_test {".to_owned(),
            format!("the unit_test! of {ROOT}{RAW}"),
        ),
        (
            root.clone(),
            format!("#[cfg(test)]\nmacro_rules! unit_test {{ () => {{}}; }}\n{root}"),
            format!("the unit_test! of {ROOT}{SEVERAL}"),
        ),
        (
            root.clone(),
            format!(
                "#[cfg(test)]\nmod inner {{ macro_rules! unit_test {{ () => {{}}; }} }}\n{other}"
            ),
            format!("the unit_test! of {ROOT}{OTHER_MODULE}"),
        ),
        (whole, commented, none.clone()),
        (root.clone(), other.to_owned(), none),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (from, to, problem) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("mod.rs"), &from, &to);
        found.push((to.clone(), net_rules(&scratch.loaded())));
        expected.push((to, (vec![problem.clone()], vec![problem])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_net_root_s_unit_test_that_hands_its_tests_elsewhere_or_stands_behind_a_test_is_a_problem() {
    let whole = format!(
        "#[cfg(test)]\n{}",
        KEEPER.replace("library_unit_test", "net_unit_test")
    );
    let rows = [
        (
            whole.replace("net_unit_test", "library_unit_test"),
            " hands its tests to another macro than net_unit_test!",
        ),
        (
            format!("#[test]\nfn early() {{}}\n{whole}"),
            " stands behind a test of its module",
        ),
        (
            format!("#[cfg_attr(test, test)]\nfn early() {{}}\n{whole}"),
            " stands behind a test of its module",
        ),
        (
            format!("emits_a_test!();\n{whole}"),
            " stands behind a test of its module",
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (to, words) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("mod.rs"), &whole, &to);
        found.push((to.clone(), net_rules(&scratch.loaded())));
        let problem = format!("the unit_test! of crates/kestrike/src/net/mod.rs{words}");
        expected.push((to, (vec![problem], Vec::new())));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_net_source_that_does_not_tokenize_is_the_fault_of_each_rule() {
    let root = format!("#[cfg(test)]\n{UNIT_TEST}");
    let lex = crate::rust_tokens::Reason::Lex.to_string();
    let rows = [
        (
            "client.rs",
            KEEPER.to_owned(),
            format!("// A line.\r{KEEPER}"),
            crate::text::LONE_RETURN,
        ),
        (
            "client.rs",
            KEEPER.to_owned(),
            format!("/*\n{KEEPER}"),
            lex.as_str(),
        ),
        ("mod.rs", root.clone(), format!("/*\n{root}"), lex.as_str()),
    ];
    let mut found = Vec::new();
    for (file, from, to, ends) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        let path = net.join(file);
        replace_in(&path, &from, &to);
        let rules: [super::Rule; 2] = [super::net_unit_cited, super::plant_targets];
        let loaded = scratch.loaded();
        for read in rules {
            let fault = read(&loaded)
                .err()
                .map(|error| shown(&[super::problem_of(&error)]).join(""));
            let opens = format!("unexpected {}: line ", path.display());
            let refused = fault
                .as_deref()
                .is_some_and(|words| words.starts_with(&opens) && words.ends_with(ends));
            found.push((file, refused, fault));
        }
    }
    assert!(found.iter().all(|(_, refused, _)| *refused), "{found:#?}");
}

fn own_copy(scratch: &Top, directory: &str) {
    let path = scratch.scratch.0.join(directory);
    fs::remove_file(&path).expect("the link is removed");
    copy_tree(&top().join(directory), &path);
}

const NO_LANE: &str = " keeps its tests in the library's target and no lane names one there";

#[test]
fn a_barrier_symbol_under_a_keeper_names_no_test_a_lane_runs_there() {
    let scratch = Top::new();
    own_copy(&scratch, "verification/barriers");
    scratch.edit("verification/barriers/expected.json", |barriers| {
        let Value::Array(sites) = at_mut(barriers, &["sites"]) else {
            panic!("the record holds its sites");
        };
        let mut site = sites[0].clone();
        set(
            &mut site,
            "symbol",
            "kestrike::storage::churn_tests::a_symbol",
        );
        sites.push(site);
    });
    scratch.edit("scripts/test-registry.json", |registry| {
        rows(registry).retain(|row| !field(row, "id").starts_with("storage::churn_tests::"));
    });
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [format!(
            "the module storage::churn_tests:: of storage{NO_LANE}"
        )]
    );
}

#[test]
fn a_barrier_caller_that_is_no_test_fn_of_its_keeper_is_a_problem() {
    const KEEPER: &str = "storage::barrier_tests::";
    let rows = [
        ("", "sequence_begin", false),
        ("", "a_case_the_file_lacks", false),
        (
            "#[test]\nfn the_caf\u{e9}_caller() {}\n",
            "the_caf\u{e9}_caller",
            false,
        ),
        (
            "mod inner {\n    #[test]\n    fn a_nested_case() {}\n}\n",
            "a_nested_case",
            false,
        ),
        (
            "/*\n#[test]\nfn a_commented_case() {}\n*/\n",
            "a_commented_case",
            false,
        ),
        ("#[cfg(test)]\nfn a_helper() {}\n", "a_helper", false),
        (
            "#[test]\n#[ignore = \"a reason\"]\npub(crate) fn a_visible_case() {}\n",
            "a_visible_case",
            true,
        ),
        ("#[test]\nfn r#a_raw_case() {}\n", "a_raw_case", true),
        ("#[test]\nfn r#a_raw_case() {}\n", "r#a_raw_case", false),
        ("#[test]\nfn a_plain_case() {}\n", "r#a_plain_case", false),
        ("#[test]\nfn r#type() {}\n", "type", false),
        ("#[test]\nfn r#type() {}\n", "r#type", true),
    ];
    for (added, name, test) in rows {
        let scratch = Top::new();
        own_copy(&scratch, "verification/barriers");
        let storage = with_storage(&scratch);
        let path = storage.join("barrier_tests.rs");
        let source = fs::read_to_string(&path).expect("the keeper reads");
        fs::write(&path, format!("{source}{added}")).expect("the keeper is written");
        let caller = Text::from(format!("{KEEPER}{name}"));
        scratch.edit("verification/barriers/expected.json", |barriers| {
            push_text(barriers, &["callers"], caller.clone());
        });
        let expected = if test {
            Vec::new()
        } else {
            vec![format!(
                "verification/barriers/expected.json names the caller {}, which is no test of a module that keeps its tests in the library's target",
                caller.repr()
            )]
        };
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            expected,
            "{name}"
        );
    }
    let scratch = Top::new();
    own_copy(&scratch, "verification/barriers");
    scratch.edit("verification/barriers/expected.json", |barriers| {
        push_name(
            barriers,
            &["callers"],
            "storage::gate::tests::gate_is_exclusive_and_reopens_on_release",
        );
    });
    assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
    let scratch = Top::new();
    own_copy(&scratch, "verification/barriers");
    let storage = with_storage(&scratch);
    replace_in(&storage.join("gate.rs"), "mod tests {", "mod r#tests {");
    scratch.edit("verification/barriers/expected.json", |barriers| {
        push_name(
            barriers,
            &["callers"],
            "storage::gate::tests::gate_is_exclusive_and_reopens_on_release",
        );
    });
    assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
}

fn parsed(text: &str) -> Value {
    json::parse(text).expect("JSON")
}

#[test]
fn a_record_of_another_shape_than_its_lane_reads_is_a_problem() {
    type Change = fn(&mut Value);
    const PROFILES: &str = "scripts/hardware-profiles.json";
    const HOST: [&str; 5] = ["profiles", "clockbound-host", "roles", "host", "cases"];
    let rows: [(&str, Change, &str); 24] = [
        (
            "verification/orderings/expected.json",
            |orderings| {
                let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
                    panic!("the record holds its rows");
                };
                if let Value::Object(row) = &mut rows[0] {
                    row.insert("kill", parsed("[{\"lane\": \"loom\"}]"));
                }
            },
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
        (
            "verification/orderings/expected.json",
            |orderings| {
                let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
                    panic!("the record holds its rows");
                };
                if let Value::Object(row) = &mut rows[0] {
                    row.insert(
                        "survives",
                        parsed("{\"passed\": [{\"lane\": \"loom\"}], \"reason\": \"a reason\"}"),
                    );
                }
            },
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
        (
            "verification/barriers/expected.json",
            |barriers| {
                let Value::Array(callers) = at_mut(barriers, &["callers"]) else {
                    panic!("the record holds its callers");
                };
                callers[0] = Value::String(Text::from("storage::barrier_tests::"));
            },
            "verification/barriers/expected.json names the caller 'storage::barrier_tests::', which is no test of a module that keeps its tests in the library's target",
        ),
        (
            "verification/barriers/expected.json",
            |barriers| {
                let Value::Array(callers) = at_mut(barriers, &["callers"]) else {
                    panic!("the record holds its callers");
                };
                let Value::String(caller) = &callers[0] else {
                    panic!("a caller is a text");
                };
                callers[0] = Value::String(Text::from(format!("{caller}\n")));
            },
            "verification/barriers/expected.json names the caller 'storage::barrier_tests::the_sequence_callers_bracket_and_terminate_a_shard\\n', which is no test of a module that keeps its tests in the library's target",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &HOST) = parsed("[]"),
            "the role host of the profile clockbound-host of scripts/hardware-profiles.json holds an empty list of cases",
        ),
        (
            "verification/orderings/expected.json",
            |orderings| {
                let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
                    panic!("the record holds its rows");
                };
                *at_mut(&mut rows[0], &["unrun", "needs"]) = parsed("[{\"lane\": \"loom\"}]");
            },
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
        (
            "verification/orderings/expected.json",
            |orderings| {
                let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
                    panic!("the record holds its rows");
                };
                if let Value::Object(row) = &mut rows[0] {
                    row.insert("twin", parsed("[{\"lane\": \"loom\", \"steps\": 1}]"));
                }
            },
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &["profiles"]) = parsed("[]"),
            "scripts/hardware-profiles.json holds no object of profiles",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &HOST[..3]) = parsed("[]"),
            "the profile clockbound-host of scripts/hardware-profiles.json holds no object of roles",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &HOST[..2]) = parsed("7"),
            "the profile clockbound-host of scripts/hardware-profiles.json holds no object of roles",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &HOST) = parsed("{}"),
            "the role host of the profile clockbound-host of scripts/hardware-profiles.json holds no list of cases",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &HOST[..4]) = parsed("{}"),
            "the role host of the profile clockbound-host of scripts/hardware-profiles.json holds no list of cases",
        ),
        (
            PROFILES,
            |manifest| {
                let Value::Array(cases) = at_mut(manifest, &HOST) else {
                    panic!("the role holds its cases");
                };
                *at_mut(&mut cases[0], &["id"]) = parsed("7");
            },
            "the role host of the profile clockbound-host of scripts/hardware-profiles.json holds a case whose id is no text",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &["packages"]) = parsed("[]"),
            "scripts/hardware-profiles.json holds no object of packages",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &["packages", "packages"]) = parsed("[]"),
            "scripts/hardware-profiles.json holds no object of packages",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &["packages", "packages", "CR-1", "case"]) = parsed("7"),
            "the package CR-1 of scripts/hardware-profiles.json names a case that is no text",
        ),
        (
            PROFILES,
            |manifest| *at_mut(manifest, &["packages", "packages", "CR-1"]) = parsed("{}"),
            "the package CR-1 of scripts/hardware-profiles.json names a case that is no text",
        ),
        (
            "verification/barriers/expected.json",
            |barriers| *at_mut(barriers, &["callers"]) = parsed("[7]"),
            "verification/barriers/expected.json holds no list of callers that are text",
        ),
        (
            "verification/barriers/expected.json",
            |barriers| *at_mut(barriers, &["callers"]) = parsed("{}"),
            "verification/barriers/expected.json holds no list of callers that are text",
        ),
        (
            "verification/orderings/expected.json",
            |orderings| {
                let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
                    panic!("the record holds its rows");
                };
                *at_mut(&mut rows[0], &["unrun", "needs"]) = parsed("[{\"tests\": [7]}]");
            },
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
        (
            "verification/orderings/expected.json",
            |orderings| {
                let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
                    panic!("the record holds its rows");
                };
                *at_mut(&mut rows[0], &["unrun"]) = parsed("{\"reason\": \"a reason\"}");
            },
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
        (
            "verification/orderings/expected.json",
            |orderings| {
                let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
                    panic!("the record holds its rows");
                };
                set(&mut rows[0], "survives", "a text");
            },
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
        (
            "verification/orderings/expected.json",
            |orderings| {
                let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
                    panic!("the record holds its rows");
                };
                if let Value::Object(row) = &mut rows[0] {
                    row.insert("kill", parsed("{\"lane\": \"loom\"}"));
                }
            },
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
        (
            "verification/orderings/expected.json",
            |orderings| *at_mut(orderings, &["rows"]) = parsed("{}"),
            "verification/orderings/expected.json holds no list of rows whose lane entries name their tests as text",
        ),
    ];
    for (file, change, problem) in rows {
        let scratch = Top::new();
        own_copy(&scratch, "verification/barriers");
        own_copy(&scratch, "verification/orderings");
        assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
        scratch.edit(file, change);
        let found = rule(&scratch, super::storage_unit_cited);
        assert!(
            found.iter().any(|line| line == problem)
                && found
                    .iter()
                    .all(|line| line == problem || line.ends_with(NO_LANE)),
            "{problem}: {found:?}"
        );
    }
}

#[test]
fn a_miri_control_of_another_shape_is_a_problem() {
    type Change = fn(&mut Value);
    let rows: [(Change, &str); 4] = [
        (
            |inventory| *at_mut(inventory, &["miri", "controls"]) = parsed("[]"),
            "miri in scripts/test-inventory.json holds an empty list of controls",
        ),
        (
            |inventory| {
                let Value::Array(controls) = at_mut(inventory, &["miri", "controls"]) else {
                    panic!("miri holds its controls");
                };
                if let Value::Object(control) = &mut controls[0] {
                    control.remove("diagnostic");
                }
            },
            "a control of miri in scripts/test-inventory.json names a diagnostic that is no text",
        ),
        (
            |inventory| {
                let Value::Array(controls) = at_mut(inventory, &["miri", "controls"]) else {
                    panic!("miri holds its controls");
                };
                *at_mut(&mut controls[0], &["test"]) = parsed("7");
            },
            "a control of miri in scripts/test-inventory.json names a test that is no text",
        ),
        (
            |inventory| *at_mut(inventory, &["miri", "controls"]) = parsed("{}"),
            "miri in scripts/test-inventory.json holds no list of controls",
        ),
    ];
    for (change, problem) in rows {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", change);
        let found = rule(&scratch, super::storage_unit_cited);
        assert!(
            found.iter().any(|line| line == problem)
                && found
                    .iter()
                    .all(|line| line == problem || line.ends_with(NO_LANE)),
            "{problem}: {found:?}"
        );
    }
}

#[test]
fn a_loom_entry_with_another_target_than_its_crate_s_library_is_a_problem() {
    for (model, target, krate) in [
        ("credit_model", "storage_unit", "kestrike"),
        ("route_model", "net_unit", "kestrike"),
    ] {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", |inventory| {
            set(at_mut(inventory, &["loom", model]), "target", target);
        });
        let loaded = super::load(&scratch.scratch.0);
        let found = match &loaded {
            Ok(loaded) => shown(&super::loom_keys(loaded).expect("the rule reads its inputs")),
            Err(error) => vec![shown(&[super::problem_of(error)]).join("")],
        };
        assert_eq!(
            found,
            [format!(
                "loom module {model}'s target {target} is another target than the library's of crate {krate}, which the Loom lane runs alone"
            )]
        );
    }
    assert_eq!(rule(&Top::new(), super::loom_keys), [""; 0]);
}

const LOOM_ALONE: &str = " of storage that a lane runs in the library's target by name builds there in the Loom build alone";

/// `killed` gives the first row of the scratch top's orderings record one `kill` entry of `lane`
/// that names `test`.
fn killed(scratch: &Top, lane: &str, test: &str) {
    own_copy(scratch, "verification/orderings");
    scratch.edit("verification/orderings/expected.json", |orderings| {
        let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
            panic!("the record holds its rows");
        };
        let Value::Object(row) = &mut rows[0] else {
            panic!("a row of the record is an object");
        };
        let entry = format!(r#"[{{"lane": "{lane}", "tests": ["{test}"]}}]"#);
        row.insert("kill", parsed(&entry));
    });
}

#[test]
fn a_keeper_the_loom_build_alone_compiles_keeps_the_loom_tests_alone() {
    let scratch = Top::new();
    let stray = "storage::readiness::authority_model::a_case_no_loom_entry_names";
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_name(inventory, &["miri_sweep", "tests"], stray);
    });
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [format!("the test {stray}{LOOM_ALONE}")]
    );
}

/// A `loom` entry of the kernel library answers for its names in the Loom lane and in no other
/// lane. `storage/mod.rs` declares `credit_model` for the Loom build alone, so no build outside
/// Loom compiles a test of it: a name of that keeper is refused in the Miri sweep's list, in an
/// entry of the orderings record of another lane than `loom` and on a command of the lane
/// script, though the entry `credit_model` of `loom` names it too. On the unchanged top the
/// entry alone holds the name, and the rule passes; it passes as well where an entry of the
/// orderings record of the lane `loom` names it.
#[test]
fn a_loom_test_of_a_loom_only_keeper_in_a_list_outside_loom_is_a_problem() {
    const NAME: &str = "storage::credit_model::two_returns_are_conserved_and_never_hidden";
    defined("kestrike/src/storage/credit_model.rs", NAME);
    let refused = vec![format!("the test {NAME}{LOOM_ALONE}")];
    let scratch = Top::new();
    assert!(committed_names(&["loom", "credit_model", "tests"]).contains(&NAME.to_owned()));
    assert!(!committed_names(&["miri_sweep", "tests"]).contains(&NAME.to_owned()));
    assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_name(inventory, &["miri_sweep", "tests"], NAME);
    });
    assert_eq!(rule(&scratch, super::storage_unit_cited), refused);
    for (lane, problems) in [("rc11", refused.clone()), ("loom", vec![])] {
        let scratch = Top::new();
        killed(&scratch, lane, NAME);
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            problems,
            "{lane}"
        );
    }
    let words = format!("-p kestrike --lib -- --exact {NAME}");
    assert_eq!(commanded(&words), refused);
}

/// A name under a Loom-only keeper is refused in every place outside Loom that puts it in the
/// library's target, though a `loom` entry names it too: `storage/mod.rs` declares `credit_model`
/// under `#[cfg(all(test, loom))]` alone. The name of `credit_model` that the entry of `loom` holds
/// is planted in one place at a time: each place of [`placements`] and the callers of the barrier
/// scan's record. The library's required modules take the keeper's module in the name's place. The
/// entry of the orderings record that `placements` writes is of the lane `loom`, the one place
/// among them that runs the Loom build, and it passes.
#[test]
fn a_loom_test_of_a_loom_only_keeper_is_a_problem_in_each_place_outside_loom() {
    const NAME: &str = "storage::credit_model::two_returns_are_conserved_and_never_hidden";
    const ORDERINGS: &str = "verification/orderings/expected.json";
    defined("kestrike/src/storage/credit_model.rs", NAME);
    let builder = "the Loom build alone";
    let named = format!(
        "the test {NAME} of storage that a lane runs in the library's target by name builds in {builder}"
    );
    let mut rows: Vec<Row> = placements(NAME, "storage::credit_model", "storage", builder)
        .into_iter()
        .map(|(file, change, problem)| match file {
            ORDERINGS => (file, change, vec![]),
            _ if problem == named => (file, change, vec![format!("the test {NAME}{LOOM_ALONE}")]),
            _ => (file, change, vec![problem]),
        })
        .collect();
    rows.push((
        "verification/barriers/expected.json",
        Box::new(|record| push_name(record, &["callers"], NAME)),
        vec![format!("the test {NAME}{LOOM_ALONE}")],
    ));
    let (found, expected) = placed(rows, super::storage_unit_cited);
    assert_eq!(found, expected);
}

/// Four rules read the library's lists and the registry's rows, one for each target's trees. A
/// name that the Loom build alone compiles in one of them is a problem of `storage_unit`'s rule,
/// whose tree holds it, and of no other, so the check prints its refusal once.
#[test]
fn a_loom_test_in_the_library_s_lists_or_a_registry_row_is_no_problem_of_another_tree_s_rule() {
    const NAME: &str = "storage::credit_model::two_returns_are_conserved_and_never_hidden";
    let others: [super::Rule; 3] = [
        super::failover_unit_cited,
        super::host_cited,
        super::cell_unit_cited,
    ];
    for other in others {
        let rows: Vec<Row> = placements(NAME, "storage::credit_model", "storage", "")
            .into_iter()
            .filter(|(_, _, problem)| !problem.starts_with("the test "))
            .map(|(file, change, _)| (file, change, vec![]))
            .collect();
        assert_eq!(rows.len(), 5);
        let (found, expected) = placed(rows, other);
        assert_eq!(found, expected);
    }
}

/// The library's required modules hold a module where the ordinary build keeps a test below it in
/// the library's target, also where a Loom-only keeper stands below it too: `storage::volume` holds
/// the ordinary keeper `lifecycle_tests` beside three Loom-only ones. `storage::volume::warm_model`
/// is one of those three and holds no other test.
#[test]
fn a_required_module_is_refused_only_where_no_ordinary_keeper_builds_a_test_below_it() {
    let path = &["ordinary", "kestrike", "required", "kestrike", "modules"];
    let row = |module: &'static str, problems: Vec<String>| -> Row {
        let change = Box::new(move |inventory: &mut Value| push_name(inventory, path, module));
        ("scripts/test-inventory.json", change, problems)
    };
    let refused = "the library's modules in scripts/test-inventory.json name storage::volume::warm_model, which the Loom build alone builds";
    let above = "the library's modules in scripts/test-inventory.json name storage::readiness, which storage_unit builds";
    let rows = vec![
        row("storage::volume", vec![]),
        row("storage::volume::warm_model", vec![refused.to_owned()]),
        row("storage::readiness", vec![above.to_owned()]),
    ];
    let (found, expected) = placed(rows, super::storage_unit_cited);
    assert_eq!(found, expected);
}

/// A module filter of a keeper that the Loom build alone compiles selects no test in a lane
/// outside Loom: the ordinary build of the library's target compiles none below it, and
/// `storage_unit` builds none of a keeper's. The filter is refused in the lane's list of
/// ThreadSanitizer filters and on a command of the library's target. Without its closing `::` the
/// filter names the module as well, and it takes the same one refusal with the name as it is written.
/// An element of the list whose quotes split it is the filter that Bash hands on, and no shorter one.
#[test]
fn a_module_filter_of_a_loom_only_keeper_in_a_lane_outside_loom_is_a_problem() {
    for line in [
        "TSAN_FILTERS+=(storage::credit_model::)\n",
        "TSAN_FILTERS+=(storage::'credit_model::')\n",
        "step extra deadline 1m cargo test --locked -p kestrike --lib -- storage::credit_model::\n",
    ] {
        let scratch = Top::new();
        put_ahead(&scratch.scratch.0.join("scripts/rust-lane.sh"), line);
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [format!("the test storage::credit_model::{LOOM_ALONE}")],
            "{line}"
        );
    }
    let line =
        "step extra deadline 1m cargo test --locked -p kestrike --lib -- storage::credit_model\n";
    let scratch = Top::new();
    append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), line);
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [format!("the test storage::credit_model{LOOM_ALONE}")],
        "{line}"
    );
}

/// A name in a comment of the lane script or of the keyops driver is not read: the module that no
/// other lane names keeps its problem. The same name outside the comment is read. On a command of
/// the lane script that selects the library's target it answers for the module, and in a string
/// of the driver that is not the replay constant's value it is refused as one no command
/// explains, so it answers for no module.
#[test]
fn a_name_in_a_comment_of_the_lane_script_or_of_the_keyops_driver_is_no_name_a_lane_runs() {
    const DRIVER: &str = "crates/kestrike-tools/src/quint_check/keyops.rs";
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let unread = format!(
        "{DRIVER} names storage::churn_tests::a_name outside a Cargo test command and a declaration that this check reads"
    );
    for (file, comment) in [
        ("scripts/rust-lane.sh", "# storage::churn_tests::a_name\n"),
        (
            "scripts/rust-lane.sh",
            "  # A lane runs storage::churn_tests::a_name here.\n",
        ),
        (DRIVER, "// storage::churn_tests::a_name\n"),
        (DRIVER, "/* \"storage::churn_tests::a_name\" */\n"),
    ] {
        let scratch = Top::new();
        with_storage(&scratch);
        scratch.edit("scripts/test-registry.json", |registry| {
            rows(registry).retain(|row| !field(row, "id").starts_with("storage::churn_tests::"));
        });
        let path = scratch.scratch.0.join(file);
        let text = fs::read_to_string(&path).expect("the file reads");
        fs::write(&path, format!("{text}{comment}")).expect("the file is written");
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            std::slice::from_ref(&unnamed),
            "{file}: {comment}"
        );
        let (named, read) = match file {
            "scripts/rust-lane.sh" => (
                "step extra deadline 1m cargo test --locked -p kestrike --lib -- --exact storage::churn_tests::a_name\n",
                Vec::new(),
            ),
            _ => (
                "const EXTRA: &str = \"storage::churn_tests::a_name\";\n",
                vec![unnamed.clone(), unread.clone()],
            ),
        };
        fs::write(&path, format!("{text}{named}")).expect("the file is written");
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            read,
            "{file}: {named}"
        );
    }
}

#[test]
fn a_script_name_with_a_reserved_module_segment_is_read_whole() {
    let rows = [
        (
            "scripts/rust-lane.sh",
            "TSAN_EXTRA=storage::r#type::tests::a_case\n",
            "storage::r#type::tests::a_case",
        ),
        (
            "crates/kestrike-tools/src/quint_check/keyops.rs",
            "const EXTRA: &str = \"storage::device::r#type::a_case\";\n",
            "storage::device::r#type::a_case",
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, named, test) in rows {
        let scratch = Top::new();
        with_storage(&scratch);
        append_to(&scratch.scratch.0.join(file), named);
        found.push((file, rule(&scratch, super::storage_unit_cited)));
        expected.push((file, vec![unread_in(file, test)]));
    }
    assert_eq!(found, expected);
}

/// The script readers capture a path of `storage` at every depth, as they capture one of `host`.
/// The module `storage::hit_tests`, whose tests `storage_unit` alone builds, its filter that
/// ends in `::`, a longer name under it, a test directly under `storage`, which no keeper holds, and a
/// name of a keeper that the Loom build alone compiles stand on a line of the lane script or in a
/// string of the keyops driver that the readers do not explain. Each is refused as such, and by no
/// sentence on the target that builds it. The root filter and the filter of `storage::device`, below
/// which the
/// library's target keeps tests, select tests there: they pass in the lane's list of
/// ThreadSanitizer filters and on a command of the library's target.
#[test]
fn a_path_of_storage_one_segment_deep_is_held_to_the_target_that_builds_it() {
    const SCRIPT: &str = "scripts/rust-lane.sh";
    const DRIVER: &str = "crates/kestrike-tools/src/quint_check/keyops.rs";
    let deep = "storage::hit_tests::a_case_no_source_defines";
    let rows = [
        (SCRIPT, "storage::hit_tests::"),
        (SCRIPT, "storage::hit_tests"),
        (SCRIPT, "storage::a_case_no_source_defines"),
        (SCRIPT, "storage::credit_model::a_name"),
        (DRIVER, "storage::hit_tests::"),
        (SCRIPT, deep),
        (DRIVER, deep),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, path) in rows {
        let scratch = Top::new();
        with_storage(&scratch);
        let named = match file {
            SCRIPT => format!("TSAN_EXTRA={path}\n"),
            _ => format!("const EXTRA: &str = \"{path}\";\n"),
        };
        append_to(&scratch.scratch.0.join(file), &named);
        found.push((file, path, rule(&scratch, super::storage_unit_cited)));
        expected.push((file, path, vec![unread_in(file, path)]));
    }
    assert_eq!(found, expected);
    for line in [
        "TSAN_FILTERS+=(storage::)\n",
        "TSAN_FILTERS+=(storage::device::)\n",
        "step extra deadline 1m cargo test --locked -p kestrike --lib -- storage::\n",
        "step extra deadline 1m cargo test --locked -p kestrike --lib -- storage::device::\n",
    ] {
        let scratch = Top::new();
        put_ahead(&scratch.scratch.0.join(SCRIPT), line);
        assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0], "{line}");
    }
}

/// The driver's strings are searched by the values that Rust gives them: a name written with an
/// escape, over a line that a backslash continues or in a byte string is the name that its plain
/// spelling gives, with the same one refusal.
#[test]
fn a_name_in_a_string_of_the_keyops_driver_is_read_by_the_string_s_value() {
    const DRIVER: &str = "crates/kestrike-tools/src/quint_check/keyops.rs";
    let refused = unread_in(DRIVER, "storage::hit_tests::a_case_no_source_defines");
    for literal in [
        r#""storage::hit_tests::a_case_no_source_defines""#,
        r#""\u{73}torage::hit_tests::a_case_no_source_defines""#,
        r#""storage::\x68it_tests::a_case_no_source_defines""#,
        "\"storage::hit_tests::\\\n        a_case_no_source_defines\"",
        r#"b"storage\x3a:hit_tests::a_case_no_source_defines""#,
        r##"r#"storage::hit_tests::a_case_no_source_defines"#"##,
    ] {
        let scratch = Top::new();
        with_storage(&scratch);
        let kind = if literal.starts_with('b') {
            "&[u8]"
        } else {
            "&str"
        };
        append_to(
            &scratch.scratch.0.join(DRIVER),
            &format!("const EXTRA: {kind} = {literal};\n"),
        );
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [refused.as_str()],
            "{literal}"
        );
    }
}

/// A `concat!` of literals in the driver is the reader's fault, at its line: its pieces would be judged
/// as names of their own. One that joins no quoted literal stands.
#[test]
fn a_concat_of_literals_in_the_keyops_driver_is_a_fault() {
    const DRIVER: &str = "crates/kestrike-tools/src/quint_check/keyops.rs";
    let found = |call: &str| {
        let scratch = Top::new();
        with_storage(&scratch);
        let driver = scratch.scratch.0.join(DRIVER);
        let line = 1 + fs::read_to_string(&driver)
            .expect("the driver reads")
            .lines()
            .count();
        append_to(&driver, &format!("const EXTRA: &str = {call};\n"));
        let judged = super::storage_unit_cited(&scratch.loaded());
        let words = judged.map_or_else(
            |error| shown(&[super::problem_of(&error)]),
            |problems| shown(&problems),
        );
        let place = format!("{}: line {line}: ", driver.display());
        Vec::from_iter(words.iter().map(|words| words.replace(&place, "")))
    };
    for call in [
        r#"concat!("storage::hit_tests::", "a_case_no_source_defines")"#,
        r#"::core::concat!("storage::hit_tests::", stringify!(a_case_no_source_defines))"#,
        r#"concat!(concat!("storage::hit_"), 1)"#,
    ] {
        assert_eq!(
            found(call),
            ["unexpected a concat! joins literals to a text that this check does not read"],
            "{call}"
        );
    }
    assert_eq!(found("concat!(1, 2)"), [""; 0]);
}

#[test]
fn a_moved_test_the_catalog_adds_to_the_asan_entry_s_library_tests_is_a_problem() {
    let scratch = Top::new();
    let mut loaded = scratch.loaded();
    assert_eq!(
        shown(&super::storage_unit_cited(&loaded).expect("the rule reads its inputs")),
        [""; 0]
    );
    push_name(
        &mut loaded.declared,
        &["asan", "required", "kestrike", "tests"],
        MOVED,
    );
    assert_eq!(
        shown(&super::storage_unit_cited(&loaded).expect("the rule reads its inputs")),
        [format!(
            "the library's asan tests in scripts/test-inventory.json name {MOVED}, which storage_unit builds"
        )]
    );
}

#[test]
fn the_root_s_module_order_is_read_from_its_tokens() {
    let root = format!("#[cfg(test)]\n{UNIT_TEST}");
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    replace_in(
        &storage.join("mod.rs"),
        &root,
        &format!("/*\nmod early;\n*/\n{root}"),
    );
    assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    replace_in(
        &storage.join("mod.rs"),
        &root,
        &format!("mod early {{}}\n{root}"),
    );
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        ["crates/kestrike/src/storage/mod.rs declares a module above its unit_test!"]
    );
}

#[test]
fn a_lone_carriage_return_in_a_keeper_s_source_is_the_rule_s_fault() {
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    let path = storage.join("lookup_tests.rs");
    replace_in(&path, KEEPER, &format!("// A line.\r{KEEPER}"));
    let error = super::storage_unit_cited(&scratch.loaded()).expect_err("the source is refused");
    let words = shown(&[super::problem_of(&error)]).join("");
    assert!(
        words.starts_with(&format!("unexpected {}: line ", path.display()))
            && words.ends_with(crate::text::LONE_RETURN),
        "{words}"
    );
}

#[test]
fn a_comment_inside_a_keeper_s_unit_test_is_no_fault_and_another_macro_is_one() {
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    replace_in(
        &storage.join("lookup_tests.rs"),
        KEEPER,
        "macro_rules! unit_test {\n    // A line.\n    ( $( $test:tt )* ) => {\n        $crate::library_unit_test! { $($test)* } /* A note. */\n    };\n}\n",
    );
    assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    replace_in(
        &storage.join("lookup_tests.rs"),
        KEEPER,
        &KEEPER.replace(
            "{ $crate::library_unit_test!",
            "{ /* $crate::library_unit_test! */ $crate::storage_unit_test!",
        ),
    );
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [keeper_problem(
            " hands its tests to another macro than library_unit_test!"
        )]
    );
}

#[test]
fn a_keeper_s_module_line_outside_the_form_of_its_build_is_a_problem() {
    const LITMUS: &str = "#[cfg(all(test, not(loom), target_os = \"linux\", target_pointer_width = \"64\"))]\nmod litmus_tests;";
    const CREDIT: &str = "#[cfg(all(test, loom))]\nmod credit_model;";
    const GATE: &str =
        "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\nmod gate;";
    const OUTSIDE: &str = " under attributes outside the forms this check reads";
    const LOOM: &str = " for the Loom build alone, and the ordinary build compiles its tests";
    const ORDINARY: &str = " for the ordinary build, and the Loom build alone compiles its tests";
    let keeper = |parent: &str, name: &str, words: &str| {
        let link = format!("{parent} declares the keeper {name}{words}");
        unmounted_in("storage", storage_file(name), &link)
    };
    let absent = |name: &str| {
        let link = format!("mod.rs holds no mod line of the keeper {name}");
        unmounted_in("storage", storage_file(name), &link)
    };
    let rows = [
        (
            "mod.rs",
            LITMUS,
            "#[cfg(not(test))]\nmod litmus_tests;".to_owned(),
            keeper("mod.rs", "litmus_tests", OUTSIDE),
        ),
        (
            "mod.rs",
            LITMUS,
            "mod litmus_tests;".to_owned(),
            keeper("mod.rs", "litmus_tests", OUTSIDE),
        ),
        (
            "mod.rs",
            LITMUS,
            format!("#[cfg(test)]\n{LITMUS}"),
            keeper("mod.rs", "litmus_tests", OUTSIDE),
        ),
        (
            "mod.rs",
            LITMUS,
            "#[cfg(all(test, loom))]\nmod litmus_tests;".to_owned(),
            keeper("mod.rs", "litmus_tests", LOOM),
        ),
        ("mod.rs", LITMUS, String::new(), absent("litmus_tests")),
        (
            "mod.rs",
            LITMUS,
            LITMUS.replace("mod litmus_tests;", "mod litmus_tests {}"),
            absent("litmus_tests"),
        ),
        (
            "mod.rs",
            LITMUS,
            LITMUS.replace(
                "mod litmus_tests;",
                "#[path = \"litmus_tests.rs\"]\nmod other_tests;",
            ),
            keeper(
                "mod.rs",
                "litmus_tests",
                " under another name through #[path]",
            ),
        ),
        (
            "mod.rs",
            LITMUS,
            format!("{LITMUS}\n{LITMUS}"),
            keeper("mod.rs", "litmus_tests", " in several mod lines"),
        ),
        (
            "mod.rs",
            CREDIT,
            "#[cfg(test)]\nmod credit_model;".to_owned(),
            keeper("mod.rs", "credit_model", ORDINARY),
        ),
        (
            "mod.rs",
            CREDIT,
            LITMUS.replace("litmus_tests", "credit_model"),
            keeper("mod.rs", "credit_model", ORDINARY),
        ),
        (
            "mod.rs",
            GATE,
            "#[cfg(test)]\nmod gate;".to_owned(),
            keeper("mod.rs", "gate", OUTSIDE),
        ),
        (
            "device/mod.rs",
            "#[cfg(test)]\nmod arena_tests;",
            "#[cfg(not(test))]\nmod arena_tests;".to_owned(),
            keeper("device/mod.rs", "arena_tests", OUTSIDE),
        ),
        (
            "device/spdk/statistics.rs",
            "#[cfg(all(test, loom))]\nmod statistics_model;",
            "#[cfg(test)]\nmod statistics_model;".to_owned(),
            keeper("device/spdk/statistics.rs", "statistics_model", ORDINARY),
        ),
    ];
    for (parent, line, to, problem) in rows {
        let scratch = Top::new();
        let storage = with_storage(&scratch);
        replace_in(&storage.join(parent), line, &to);
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [problem],
            "{parent}: {to}"
        );
    }
}

#[test]
fn a_keeper_inside_its_file_under_another_build_than_its_own_is_a_problem() {
    for (file, module, to) in [
        (
            "readiness.rs",
            "#[cfg(all(test, loom))]\nmod authority_model {",
            "#[cfg(test)]\nmod authority_model {",
        ),
        (
            "gate.rs",
            "#[cfg(test)]\nmod tests {",
            "#[cfg(all(test, loom))]\nmod tests {",
        ),
    ] {
        let scratch = Top::new();
        let storage = with_storage(&scratch);
        replace_in(&storage.join(file), module, to);
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [format!(
                "the unit_test! of crates/kestrike/src/storage/{file} stands in a module of another build than the one that compiles its tests"
            )],
            "{file}"
        );
    }
}

#[test]
fn each_file_counted_for_the_loom_build_is_a_keeper() {
    for file in super::STORAGE_LOOM {
        assert!(
            super::STORAGE_LIBRARY.iter().any(|(kept, _)| *kept == file),
            "{file}"
        );
    }
}

#[test]
fn the_ordinary_forms_the_loom_build_leaves_out_are_the_ones_that_name_not_loom() {
    let named: Vec<&str> = super::ORDINARY_LINES
        .into_iter()
        .filter(|line| line.contains("not(loom)"))
        .collect();
    assert_eq!(named, super::ORDINARY_ALONE_LINES);
}

#[test]
fn a_module_witness_of_the_library_above_a_keeper_is_the_library_s() {
    const MODULES: [&str; 5] = ["ordinary", "kestrike", "required", "kestrike", "modules"];
    for witness in ["storage::device", "storage::gate", "storage::gate::tests"] {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", |inventory| {
            push_name(inventory, &MODULES, witness);
        });
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [""; 0],
            "{witness}"
        );
    }
    for witness in ["storage::hit_tests", "storage::device::fidelity_tests"] {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", |inventory| {
            push_name(inventory, &MODULES, witness);
        });
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [format!(
                "the library's modules in scripts/test-inventory.json name {witness}, which storage_unit builds"
            )]
        );
    }
}

#[test]
fn an_ordinary_or_asan_ignore_of_a_unit_test_target_is_the_asan_entry_s() {
    let scratch = Top::new();
    assert_eq!(rule(&scratch, super::asan_entry), [""; 0]);
    for (cfg, target) in [
        ("asan", "storage_unit"),
        ("asan", "failover_unit"),
        ("asan", "net_unit"),
        ("ordinary", "storage_unit"),
        ("ordinary", "failover_unit"),
    ] {
        let id = format!("{target}::a_case_the_sanitizer_skips");
        let scratch = Top::new();
        scratch.edit("scripts/test-registry.json", |registry| {
            let from = if cfg == "asan" {
                "kestrike"
            } else {
                "net_unit"
            };
            let mut row = first_row(registry, cfg, from).clone();
            set(&mut row, "target", target);
            set(&mut row, "id", &id);
            rows(registry).push(row);
        });
        let loaded = super::load(&scratch.scratch.0);
        let found = match &loaded {
            Ok(loaded) => {
                let ignored = super::names(&loaded.declared, &["asan", "ignored", target]);
                assert!(ignored.contains(&id), "{cfg} {target}: {ignored:?}");
                shown(&super::asan_entry(loaded).expect("the rule reads its inputs"))
            }
            Err(error) => vec![shown(&[super::problem_of(error)]).join("")],
        };
        assert_eq!(found, [""; 0], "{cfg} {target}");
    }
}

#[test]
fn a_record_that_repeats_a_member_is_the_rule_s_fault() {
    for (file, member) in [
        ("scripts/hardware-profiles.json", "profiles"),
        ("verification/barriers/expected.json", "callers"),
        ("verification/orderings/expected.json", "rows"),
    ] {
        let scratch = Top::new();
        own_copy(&scratch, "verification/barriers");
        own_copy(&scratch, "verification/orderings");
        let path = scratch.scratch.0.join(file);
        let text = fs::read_to_string(&path).expect("the record reads");
        let repeated = text.replacen('{', &format!("{{\"{member}\": null, "), 1);
        fs::write(&path, repeated).expect("the record is written");
        let error =
            super::storage_unit_cited(&scratch.loaded()).expect_err("the record is refused");
        let words = shown(&[super::problem_of(&error)]).join("");
        assert_eq!(
            words,
            format!("unexpected {}: repeated member {member}", path.display())
        );
    }
}

/// The rules of `failover_unit`, `host`, `storage_unit` and `cell_unit` each read the barrier scan's
/// record, and each returns the fault of a record that repeats a member. The check prints it once.
#[test]
fn a_fault_that_several_rules_return_is_one_line_of_the_check() {
    let scratch = Top::new();
    own_copy(&scratch, "verification/barriers");
    let path = scratch
        .scratch
        .0
        .join("verification/barriers/expected.json");
    let text = fs::read_to_string(&path).expect("the record reads");
    fs::write(&path, text.replacen('{', "{\"callers\": null, ", 1)).expect("the record is written");
    let fault = format!("unexpected {}: repeated member callers", path.display());
    let loaded = scratch.loaded();
    let returning = super::RULES
        .iter()
        .filter_map(|rule| rule(&loaded).err())
        .filter(|error| super::problem_of(error).to_string() == fault);
    assert_eq!(returning.count(), 4);
    let mut err = Vec::new();
    let (code, _) = checked(&scratch.scratch.0, &mut err);
    let err = String::from_utf8(err).expect("UTF-8");
    let named = err
        .lines()
        .filter(|line| line.contains("repeated member callers"));
    assert_eq!(
        (code, named.collect::<Vec<_>>()),
        (2, vec![&*format!("select-tests: {fault}")])
    );
}

/// A record of the workspace job cites a test whose name starts with `storage::` and that no list
/// holds, so the check routes it to `storage_unit` and misses it in that target's entry. Once a
/// required target of the tools crate lists the id, it is that crate's test: the cited tests the
/// check routes hold it no longer, and the problem is gone.
#[test]
fn a_cited_test_another_crate_lists_is_routed_to_no_target_of_the_kernel_crate() {
    let scratch = Top::new();
    let foreign = "storage::a_case_of_the_tools_crate";
    scratch.edit("verification/obligations.json", |catalog| {
        let record = records(catalog)
            .iter_mut()
            .find(|record| field(record, "job") == "workspace")
            .expect("a record of the workspace job");
        push_name(record, &["tests"], foreign);
    });
    let missing = format!(
        "the cited test {foreign} of storage_unit is missing from storage_unit's tests in scripts/test-inventory.json"
    );
    assert!(super::cited(&scratch.loaded()).contains(&Text::from(foreign)));
    let found = rule(&scratch, super::storage_unit_cited);
    assert!(found.contains(&missing), "{found:?}");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        let listed = format!(r#"{{"tools": {{"modules": ["storage"], "tests": ["{foreign}"]}}}}"#);
        let Value::Object(tools) = at_mut(inventory, &["ordinary", "kestrike-tools"]) else {
            panic!("the tools crate's entry is an object");
        };
        tools.insert("required", json::parse(&listed).expect("JSON"));
    });
    assert!(!super::cited(&scratch.loaded()).contains(&Text::from(foreign)));
    let found = rule(&scratch, super::storage_unit_cited);
    assert!(!found.contains(&missing), "{found:?}");
}

fn without_catalog_jobs(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("catalog");
            let names: Vec<String> = object
                .iter()
                .filter_map(|(name, _)| name.to_str().map(str::to_owned))
                .collect();
            for name in names {
                without_catalog_jobs(object.get_mut(&name).expect("the member stands"));
            }
        }
        Value::Array(items) => items.iter_mut().for_each(without_catalog_jobs),
        _ => {}
    }
}

#[test]
fn a_catalog_record_of_the_wrong_shape_is_refused_where_no_target_names_a_catalog_job() {
    let scratch = Top::new();
    scratch.edit("scripts/test-inventory.json", without_catalog_jobs);
    assert!(load(&scratch.scratch.0).is_ok());
    scratch.edit("verification/obligations.json", |catalog| {
        let Some(Value::Array(records)) = (match catalog {
            Value::Object(catalog) => catalog.get_mut("records"),
            _ => None,
        }) else {
            panic!("the catalog holds a list of records");
        };
        let record = r#"{"id": "lacking", "job": "workspace", "tests": ["net::a_test"]}"#;
        records.insert(0, json::parse(record).expect("the record is JSON"));
    });
    let refused = "malformed catalog record 0 with id 'lacking': needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";
    assert_eq!(shown(&problems(&scratch.scratch.0)), [refused]);
}

/// A macro call that stands as an item above a `unit_test!` can expand to a test, which takes the
/// `unit_test!` in scope above the definition. A macro's definition and a call inside an
/// expression emit no item there.
#[test]
fn a_macro_call_above_a_unit_test_is_a_test_ahead_of_it() {
    const ITEM: &str = "macro_rules! unit_test { () => {}; }";
    let rows = [
        ("unit_test! {\n    #[test]\n    fn early() {}\n}\n", false),
        ("emits_a_test!();\n", false),
        ("crate::emits_a_test! { early }\n", false),
        ("::kestrike::emits_a_test![early];\n", false),
        ("fn helper() {}\nemits_a_test!();\n", false),
        ("#[cfg(test)]\nemits_a_test!();\n", false),
        ("/// A line.\nemits_a_test!();\n", false),
        ("macro_rules! emits_a_test { () => {}; }\n", true),
        ("const EARLY: &str = concat!(\"a\", \"b\");\n", true),
        ("static EARLY: usize = 1 + size!(u8);\n", true),
        ("fn helper() {\n    emits_a_test!();\n}\n", true),
        ("const _: u8 = { 1u16 } as ::a::ty!();\n", true),
        ("r#as::emits_a_test!();\n", false),
        ("self::emits_a_test!();\n", false),
        ("fn helper() {}\n::a::emits_a_test!();\n", false),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (above, leads) in rows {
        found.push((above, selected(&format!("{above}{ITEM}"))));
        expected.push((above, vec![(None, Ok(super::Build::Ordinary), leads)]));
        let inside = format!("#[cfg(test)]\nmod tests {{\n{above}{ITEM}\n}}");
        found.push((above, selected(&inside)));
        let module = Some("tests".to_owned());
        expected.push((above, vec![(module, Ok(super::Build::Ordinary), leads)]));
    }
    assert_eq!(found, expected);
}

/// A keeper of `net/client.rs` behind a call of the root's `unit_test!` keeps no test: the call's
/// test builds in `net_unit`.
#[test]
fn a_keeper_of_net_client_behind_a_macro_call_is_a_problem_and_keeps_no_test() {
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let behind = format!(
        "the unit_test! of crates/kestrike/src/net/client.rs{}",
        super::BEHIND
    );
    let rows = [
        "unit_test! {\n    #[test]\n    fn early() {}\n}\n",
        "emits_a_test!();\n",
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for call in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("client.rs"), &kept, &format!("{call}{kept}"));
        let loaded = scratch.loaded();
        found.push((call, net_rules(&loaded)));
        let cited = [vec![behind.clone()], client_moved(&loaded)].concat();
        expected.push((call, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

/// An inner `macro_use` carries a scope's `unit_test!` into the scope around it, where the
/// modules declared behind it would hand their tests to it.
#[test]
fn a_unit_test_under_an_inner_macro_use_is_refused_by_its_form() {
    use super::OTHER_ATTRIBUTE;
    const ITEM: &str = "macro_rules! unit_test { () => {}; }";
    let rows = [
        (format!("#![macro_use]\n{ITEM}"), None),
        (format!("#![r#macro_use]\n{ITEM}"), None),
        (format!("# /* a */ ! [macro_use]\n{ITEM}"), None),
        (
            format!("#[cfg(test)]\nmod tests {{\n    #![macro_use]\n    {ITEM}\n}}"),
            Some("tests".to_owned()),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (text, module) in rows {
        found.push((text.clone(), selected(&text)));
        expected.push((text, vec![(module, Err(OTHER_ATTRIBUTE), true)]));
    }
    assert_eq!(found, expected);
}

/// An inner `macro_use` at the top of `net/client.rs` refuses its keeper, and one at the top of
/// `net/mod.rs` refuses the root's `unit_test!`, which is then the one problem of each rule.
#[test]
fn an_inner_macro_use_on_a_keeper_file_or_on_the_root_of_net_is_a_problem() {
    let words = super::OTHER_ATTRIBUTE;
    let scratch = Top::new();
    let net = with_net(&scratch);
    let client = net.join("client.rs");
    let source = fs::read_to_string(&client).expect("the source reads");
    fs::write(&client, format!("#![macro_use]\n{source}")).expect("the file is written");
    let loaded = scratch.loaded();
    let keeper = format!("the unit_test! of crates/kestrike/src/net/client.rs{words}");
    let cited = [vec![keeper], client_moved(&loaded)].concat();
    assert_eq!(net_rules(&loaded), (cited, vec![CLIENT_PLANT.to_owned()]));

    let scratch = Top::new();
    let net = with_net(&scratch);
    let root = net.join("mod.rs");
    let source = fs::read_to_string(&root).expect("the source reads");
    fs::write(&root, format!("#![macro_use]\n{source}")).expect("the file is written");
    let problem = format!("the unit_test! of crates/kestrike/src/net/mod.rs{words}");
    assert_eq!(
        net_rules(&scratch.loaded()),
        (vec![problem.clone()], vec![problem])
    );
}

/// A macro call below the root's `unit_test!` can declare again a module that a line above it
/// keeps in the library's target, where the both-sides refusal reads no line.
#[test]
fn a_macro_call_below_the_root_s_unit_test_of_net_is_a_problem() {
    let rows = [
        ("emit! {\n    #[cfg(any())]\n    mod client;\n}\n", "emit"),
        ("crate::emit!(client);\n", "emit"),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (call, name) in rows {
        let scratch = Top::new();
        above_the_root(&scratch, "mod client;\n", true);
        let root = scratch.scratch.0.join("crates/kestrike/src/net/mod.rs");
        let source = fs::read_to_string(&root).expect("the source reads");
        fs::write(&root, format!("{source}{call}")).expect("the file is written");
        found.push((call, net_rules(&scratch.loaded())));
        let problem = format!(
            "crates/kestrike/src/net/mod.rs calls the macro {name} below its unit_test!, which can declare a module this check does not read"
        );
        expected.push((call, (vec![problem], Vec::new())));
    }
    assert_eq!(found, expected);
    let scratch = Top::new();
    above_the_root(&scratch, "mod client;\n", true);
    let root = scratch.scratch.0.join("crates/kestrike/src/net/mod.rs");
    let source = fs::read_to_string(&root).expect("the source reads");
    let cast = "const _: u8 = { 1u16 } as ::a::ty!();\n";
    fs::write(&root, format!("{source}{cast}")).expect("the file is written");
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
}

/// The compiler compares module names in Normalization Form C, so `cafe\u{301}` above the root's
/// `unit_test!` and `caf\u{e9}` below it are one module. The check compares text, and stops at a
/// module name outside ASCII in the root and in a file on a keeper's chain.
#[test]
fn a_module_name_outside_ascii_is_the_fault_of_each_rule() {
    let root = format!("#[cfg(test)]\n{UNIT_TEST}");
    let above = format!("#[cfg(test)]\nmod cafe\u{301};\n{root}");
    let rows = [
        ("mod.rs", root.clone(), above, "cafe\u{301}"),
        (
            "mod.rs",
            "\nmod client;\n".to_owned(),
            "\nmod client;\n#[cfg(any())]\nmod caf\u{e9};\n".to_owned(),
            "caf\u{e9}",
        ),
        (
            "mod.rs",
            "\nmod client;\n".to_owned(),
            "\nmod client;\nmod inner {\n    mod \u{212a}ind;\n}\n".to_owned(),
            "\u{212a}ind",
        ),
        (
            "client.rs",
            "pub mod route;\n".to_owned(),
            "pub mod route;\nmod caf\u{e9} {}\n".to_owned(),
            "caf\u{e9}",
        ),
    ];
    let mut found = Vec::new();
    for (file, from, to, name) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        let path = net.join(file);
        replace_in(&path, &from, &to);
        fs::create_dir(net.join("client")).expect("the directory is made");
        fs::write(net.join("client/kept.rs"), KEEPER).expect("the file is written");
        let source = fs::read_to_string(&path).expect("the source reads");
        let (head, _) = source
            .split_once(&format!("mod {name}"))
            .expect("the source holds the item");
        let expected = format!(
            "unexpected {}: line {}: the module name {name} holds a character outside ASCII, and this check compares no normalized names",
            path.display(),
            1 + head.matches('\n').count()
        );
        let rules: [super::Rule; 2] = [super::net_unit_cited, super::plant_targets];
        let loaded = scratch.loaded();
        for read in rules {
            let fault = read(&loaded)
                .err()
                .map(|error| shown(&[super::problem_of(&error)]).join(""));
            found.push((file, name, fault == Some(expected.clone()), fault));
        }
    }
    assert!(found.iter().all(|(_, _, same, _)| *same), "{found:#?}");
}

#[test]
fn a_keeper_in_the_mod_rs_of_an_inline_module_that_declares_mod_r_mod_is_a_problem() {
    const KEPT: &str = "net::client::inner::r#mod::kept::";
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let raw = "crates/kestrike/src/net/client.rs declares the keeper inner as the file of a mod r#mod that an inline module declares, a mount this check does not read";
    let beside = unmounted_in(
        "net",
        "client/inner/kept.rs",
        "client.rs holds no mod line of the keeper kept",
    );
    let rows = [
        ("client/inner/mod.rs", Some(raw.to_owned()), false),
        ("client/inner/kept.rs", Some(beside), false),
        ("client/inner/mod/kept.rs", None, true),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, problem, keeps) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("client.rs"), &kept, "");
        replace_in(
            &net.join("client.rs"),
            "pub mod route;\n",
            "pub mod route;\n#[cfg(test)]\nmod inner {\n    mod r#mod;\n}\n",
        );
        fs::create_dir_all(net.join("client/inner/mod")).expect("the directory is made");
        fs::write(net.join("client/inner/mod.rs"), "mod kept;\n").expect("the file is written");
        let source = format!("{kept}#[test]\nfn a_case() {{}}\n");
        fs::write(net.join(file), source).expect("the file is written");
        let case = format!("{KEPT}a_case");
        cite(&scratch, &case);
        add_plant(&scratch, "c-raw", &case);
        let loaded = scratch.loaded();
        found.push((file, net_rules(&loaded)));
        let under: &[&str] = if keeps { &[KEPT] } else { &[] };
        let moved = moved(&loaded, &["net::client::"], under);
        let cited = [
            problem.into_iter().collect(),
            vec![LEFT_OUT.to_owned()],
            moved,
        ]
        .concat();
        let plants = if keeps {
            vec![CLIENT_PLANT.to_owned()]
        } else {
            vec![CLIENT_PLANT.to_owned(), plant_problem("c-raw", &case)]
        };
        expected.push((file, (cited, plants)));
    }
    assert_eq!(found, expected);
}

/// A keeper's inline module is no `mod` item of a file on a chain, so its name is read where the
/// keeper's file is: a leaf keeper of `net` in a module named outside ASCII is the rule's fault.
#[test]
fn a_keeper_s_inline_module_named_outside_ascii_is_the_fault_of_each_rule() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let path = net.join("client.rs");
    let kept = format!("#[cfg(test)]\n{KEEPER}");
    let inside = format!("#[cfg(test)]\nmod cafe\u{301} {{\n{KEEPER}}}\n");
    replace_in(&path, &kept, &inside);
    let source = fs::read_to_string(&path).expect("the source reads");
    let (head, _) = source
        .split_once("mod cafe\u{301}")
        .expect("the source holds the item");
    let expected = format!(
        "unexpected {}: line {}: the module name cafe\u{301} holds a character outside ASCII, and this check compares no normalized names",
        path.display(),
        1 + head.matches('\n').count()
    );
    let rules: [super::Rule; 2] = [super::net_unit_cited, super::plant_targets];
    let loaded = scratch.loaded();
    for read in rules {
        let fault = read(&loaded)
            .err()
            .map(|error| shown(&[super::problem_of(&error)]).join(""));
        assert_eq!(fault.as_deref(), Some(expected.as_str()));
    }
}

const NO_KEEPER_TEST: &str =
    ", which is no test of a module that keeps its tests in the library's target";

fn barrier_caller(scratch: &Top, caller: &str) -> Vec<String> {
    scratch.edit("verification/barriers/expected.json", |barriers| {
        push_name(barriers, &["callers"], caller);
    });
    rule(scratch, super::storage_unit_cited)
}

/// A barrier caller is a test where its one `fn` stands under no `cfg` and under an attribute
/// that is a path alone and names the crate's `test` attribute or the built-in one, also with
/// `r#` on a segment. An attribute with arguments or a value is a form the reader leaves unread,
/// and a path of another crate or tool that ends in `test` is no test attribute.
#[test]
fn a_barrier_caller_s_test_attribute_is_read_from_its_tokens() {
    const KEEPER: &str = "storage::barrier_tests::";
    let rows = [
        ("#[r#test]", true),
        ("# [ r#test ]", true),
        ("#[::core::prelude::v1::r#test]", true),
        ("#[r#core::prelude::v1::test]", true),
        ("#[test()]", false),
        ("#[test = \"a value\"]", false),
        ("#[tokio::test(flavor = \"current_thread\")]", false),
        ("#[cfg_attr(test, test)]", false),
        ("#[attest]", false),
        ("#[rustfmt::r#test]", false),
        ("#[rustfmt::test]", false),
        ("#[doc = a::test]", false),
        ("#[te st]", false),
        ("#[cfg(any())]\n#[test]", false),
        ("#[cfg(any())]\n#[r#test]", false),
        ("#[cfg_attr(test, cfg(any()))]\n#[test]", false),
        (
            "#[cfg(any())]\n#[test]\nfn a_case() {}\n#[allow(dead_code)]",
            false,
        ),
        ("#[test]\n#[ignore = \"a reason\"]", true),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (attribute, test) in rows {
        let scratch = Top::new();
        own_copy(&scratch, "verification/barriers");
        let storage = with_storage(&scratch);
        let path = storage.join("barrier_tests.rs");
        let source = fs::read_to_string(&path).expect("the keeper reads");
        fs::write(&path, format!("{source}{attribute}\nfn a_case() {{}}\n"))
            .expect("the keeper is written");
        let caller = format!("{KEEPER}a_case");
        found.push((attribute, barrier_caller(&scratch, &caller)));
        let problem = format!(
            "verification/barriers/expected.json names the caller '{caller}'{NO_KEEPER_TEST}"
        );
        expected.push((attribute, if test { Vec::new() } else { vec![problem] }));
    }
    assert_eq!(found, expected);
}

/// Where a keeper's file holds two `mod` items of the name its prefix ends in, their attributes
/// decide which one builds. The check evaluates none, so a caller in either is no test: a
/// disabled `mod r#tests` ahead of the live `mod tests` is not read in its place.
#[test]
fn a_barrier_caller_in_a_keeper_module_declared_twice_is_no_test() {
    let rows = [
        (
            "#[cfg(any())]\nmod r#tests {\n    #[test]\n    fn a_case_of_the_twin() {}\n}\n",
            "storage::gate::tests::a_case_of_the_twin",
        ),
        (
            "#[cfg(any())]\nmod tests;\n",
            "storage::gate::tests::gate_is_exclusive_and_reopens_on_release",
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (twin, caller) in rows {
        let scratch = Top::new();
        own_copy(&scratch, "verification/barriers");
        let storage = with_storage(&scratch);
        let live = "#[cfg(test)]\nmod tests {";
        replace_in(&storage.join("gate.rs"), live, &format!("{twin}{live}"));
        found.push((twin, barrier_caller(&scratch, caller)));
        let problem = format!(
            "verification/barriers/expected.json names the caller '{caller}'{NO_KEEPER_TEST}"
        );
        expected.push((twin, vec![problem]));
    }
    assert_eq!(found, expected);
}

/// An inner `cfg` at the top of the file that declares a storage keeper decides whether the
/// keeper's module builds, so each keeper that file declares is a problem.
#[test]
fn a_storage_keeper_declared_by_a_file_with_an_inner_cfg_is_a_problem() {
    let rows = ["#![cfg(any())]\n", "#\u{b}![cfg_attr(test, cfg(any()))]\n"];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for inner in rows {
        let scratch = Top::new();
        let storage = with_storage(&scratch);
        let parent = storage.join("portable/mod.rs");
        let source = fs::read_to_string(&parent).expect("the source reads");
        fs::write(&parent, format!("{inner}{source}")).expect("the file is written");
        found.push((inner, rule(&scratch, super::storage_unit_cited)));
        let problems: Vec<String> = ["segment_v2_barrier_tests", "segment_v2_tests"]
            .iter()
            .map(|name| {
                let link = format!(
                    "portable/mod.rs declares the keeper {name}{}",
                    super::UNREAD_LINE
                );
                unmounted_in("storage", storage_file(name), &link)
            })
            .collect();
        expected.push((inner, problems));
    }
    assert_eq!(found, expected);
}

fn stale_keeper(
    scratch: &Top,
    net: &Path,
    keeper: &str,
    plant: &str,
) -> (Vec<String>, Vec<String>) {
    let path = net.join(keeper);
    fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
    let source = format!("#[cfg(test)]\n{KEEPER}#[test]\nfn a_case() {{}}\n");
    fs::write(&path, source).expect("the file is written");
    let module = keeper.trim_end_matches(".rs").replace('/', "::");
    if module.starts_with("client::") {
        return (Vec::new(), Vec::new());
    }
    let test = format!("net::{module}::a_case");
    cite(scratch, &test);
    add_plant(scratch, plant, &test);
    let missing = format!(
        "the cited test {test} of net_unit is missing from net_unit's tests in scripts/test-inventory.json"
    );
    (vec![missing], vec![plant_problem(plant, &test)])
}

fn append_to(path: &Path, text: &str) {
    let source = fs::read_to_string(path).expect("the source reads");
    fs::write(path, format!("{source}{text}")).expect("the source is written");
}

/// `put_ahead` writes `lines`, each with its line's end, into the lane script at `path` directly ahead
/// of the one `case` whose arms dispatch the lanes: a declaration there is one that its lane reads.
fn put_ahead(path: &Path, lines: &str) {
    const DISPATCH: &str = "case \"${1:-}\" in";
    replace_in(path, DISPATCH, &format!("{lines}{DISPATCH}"));
}

#[test]
fn a_keeper_another_mount_than_its_chain_loads_is_a_problem_and_keeps_no_test() {
    let renamed = " under another name through #[path]";
    let below = " below a #[path] attribute, a mount this check does not read";
    let rows = [
        (
            "client.rs",
            "#[cfg(test)]\nmod inner {\n    #[path = \"../../kept_probe.rs\"]\n    mod probe;\n}\n",
            None,
            "kept_probe.rs",
            "client.rs",
            renamed,
        ),
        (
            "client.rs",
            "#[cfg(test)]\n#[path = \"moved\"]\nmod inner {\n    mod kept;\n}\n",
            None,
            "moved/kept.rs",
            "client.rs",
            below,
        ),
        (
            "client.rs",
            "#[cfg(test)]\nmod inner {\n    #![path = \"moved\"]\n    mod kept;\n}\n",
            None,
            "moved/kept.rs",
            "client.rs",
            below,
        ),
        (
            "owner_tenure_tests.rs",
            "mod tenure_unit;\n",
            None,
            "tenure_unit.rs",
            "owner_tenure_tests.rs",
            below,
        ),
        (
            "client.rs",
            "#[cfg(test)]\nmod inner {\n    mod r#mod;\n}\n",
            Some((
                "client/inner/mod.rs",
                "#[path = \"kept_probe.rs\"]\nmod probe;\n",
            )),
            "client/inner/kept_probe.rs",
            "client/inner/mod.rs",
            renamed,
        ),
        (
            "client.rs",
            "#[cfg_attr(loom, path = \"elsewhere.rs\")]\nmod holder;\n",
            Some(("client/holder.rs", "mod kept;\n")),
            "client/holder/kept.rs",
            "client/holder.rs",
            below,
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (edited, text, written, keeper, parent, words) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        append_to(&net.join(edited), text);
        let (missing, plant) = stale_keeper(&scratch, &net, keeper, "c-walk");
        if let Some((file, source)) = written {
            fs::write(net.join(file), source).expect("the file is written");
        }
        found.push((text, net_rules(&scratch.loaded())));
        let name = keeper
            .trim_end_matches(".rs")
            .rsplit('/')
            .next()
            .expect("a name");
        let problem = format!("crates/kestrike/src/net/{parent} declares the keeper {name}{words}");
        expected.push((text, ([vec![problem], missing].concat(), plant)));
    }
    assert_eq!(found, expected);
}

#[test]
fn an_inner_path_at_the_top_of_a_module_file_is_a_path_the_check_does_not_resolve() {
    let rows = [
        (
            "client/holder.rs",
            "#![path = \"moved\"]\nmod kept;\n",
            "client/kept.rs",
        ),
        (
            "client/holder.rs",
            "#![cfg_attr(loom, path = \"deep/moved.rs\")]\nmod kept;\n",
            "client/deep/kept.rs",
        ),
        (
            "client/holder/mod.rs",
            "#![path = \"moved\"]\nmod kept;\n",
            "client/kept.rs",
        ),
        (
            "client/holder/mod.rs",
            "#![path = \"../outside/moved.rs\"]\nmod kept;\n",
            "client/outside/kept.rs",
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (holder, text, keeper) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        append_to(&net.join("client.rs"), "#[cfg(test)]\nmod holder;\n");
        let path = net.join(holder);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(&path, text).expect("the file is written");
        let (missing, plant) = stale_keeper(&scratch, &net, keeper, "c-inner");
        found.push((holder, text, net_rules(&scratch.loaded())));
        let problem = format!(
            "crates/kestrike/src/net/{holder} holds a #[path] attribute this check cannot resolve, so it reads no mount of the keeper kept"
        );
        expected.push((holder, text, ([vec![problem], missing].concat(), plant)));
    }
    assert_eq!(found, expected);
}

#[test]
fn the_readers_of_one_reading_stay_at_or_under_their_ceiling() {
    assert_eq!(
        [(32, 2000), (16, 2000), (4, 2000), (64, 3), (32, 0)]
            .map(|(processors, files)| super::readers(processors, files)),
        [16, 16, 4, 3, 0]
    );
}

#[test]
fn a_wide_scope_below_conditional_paths_is_the_rule_s_fault_at_the_walk_s_second_bound() {
    let nested = |depth: usize, wide: usize| {
        let open = "#[cfg_attr(loom, path = \"moved\")]\nmod inner {\n".repeat(depth);
        let lines: String = (0..wide).map(|at| format!("mod leaf{at};\n")).collect();
        format!("{open}{lines}{}", "}\n".repeat(depth))
    };
    let mut found = Vec::new();
    for wide in [50, 63] {
        let scratch = Top::new();
        let net = with_net(&scratch);
        append_to(&net.join("mod.rs"), "#[cfg(test)]\nmod holder;\n");
        let holder = net.join("holder.rs");
        fs::write(&holder, nested(10, wide)).expect("the file is written");
        let keeper = format!("#[cfg(test)]\n{KEEPER}");
        fs::write(net.join("stale_tests.rs"), keeper).expect("the file is written");
        let fault = super::net_unit_cited(&scratch.loaded())
            .err()
            .map(|error| shown(&[super::problem_of(&error)]).join(""));
        let expected = (wide == 63).then(|| {
            format!(
                "unexpected {}: the scopes of its inline modules give more than 65536 mod items and paths to walk",
                holder.display()
            )
        });
        found.push((wide, fault == expected, fault));
    }
    assert!(found.iter().all(|(_, held, _)| *held), "{found:#?}");
}

#[test]
fn a_long_name_a_long_path_value_and_two_files_below_conditional_paths_reach_the_walk_s_byte_bound()
{
    let nested = |leaf: &str| {
        let open = "#[cfg_attr(loom, path = \"moved\")]\nmod inner {\n".repeat(10);
        format!("{open}{leaf}\n{}", "}\n".repeat(10))
    };
    let named = |long: usize, wide: usize| {
        let name = "a".repeat(long - 2);
        let leaves: String = (0..wide)
            .map(|at| format!("mod {name}{at:02};\n"))
            .collect();
        nested(&leaves)
    };
    let pathed = |long: usize| {
        let value = "a".repeat(long);
        nested(&format!("#[path = \"{value}.rs\"]\nmod leaf;"))
    };
    let rows = [
        ("a name of 200 bytes", vec![named(200, 1)], false),
        ("a name of 16,000 bytes", vec![named(16_000, 1)], true),
        ("a path value of 200 bytes", vec![pathed(200)], false),
        ("a path value of 16,000 bytes", vec![pathed(16_000)], true),
        (
            "one file of twelve names of 250 bytes",
            vec![named(250, 12)],
            false,
        ),
        (
            "two files of twelve names of 250 bytes",
            vec![named(250, 12), named(250, 12)],
            true,
        ),
    ];
    let mut found = Vec::new();
    for (row, sources, over) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        let mut holders = Vec::new();
        for (module, source) in ["holder", "second"].iter().zip(&sources) {
            append_to(
                &net.join("mod.rs"),
                &format!("#[cfg(test)]\nmod {module};\n"),
            );
            let holder = net.join(format!("{module}.rs"));
            fs::write(&holder, source).expect("the file is written");
            holders.push(holder);
        }
        let keeper = format!("#[cfg(test)]\n{KEEPER}");
        fs::write(net.join("stale_tests.rs"), keeper).expect("the file is written");
        let fault = super::net_unit_cited(&scratch.loaded())
            .err()
            .map(|error| shown(&[super::problem_of(&error)]).join(""));
        let at_the_bound = |holder: &PathBuf| {
            format!(
                "unexpected {}: the walk of its tree builds more than 67108864 bytes of module paths",
                holder.display()
            )
        };
        let held = match &fault {
            Some(fault) => over && holders.iter().any(|holder| *fault == at_the_bound(holder)),
            None => !over,
        };
        found.push((row, held, fault));
    }
    assert!(found.iter().all(|(_, held, _)| *held), "{found:#?}");
}

#[test]
fn a_source_under_another_suffix_that_yields_more_than_the_read_s_bound_is_the_rule_s_fault() {
    let grown = std::io::Read::take(std::io::repeat(b' '), 268_435_457);
    let fault = super::marked_in(grown, Path::new("grown.inc"))
        .err()
        .map(|error| shown(&[super::problem_of(&error)]).join(""));
    let expected = "unexpected grown.inc: over 268435456 bytes".to_owned();
    assert_eq!(fault, Some(expected));
}

#[test]
fn an_entry_under_another_suffix_that_does_not_open_is_the_rule_s_fault() {
    let scratch = Scratch::new("selector-check");
    let kept = scratch.0.join("kept.inc");
    fs::write(&kept, KEEPER).expect("the file is written");
    let link = scratch.0.join("link.inc");
    std::os::unix::fs::symlink("kept.inc", &link).expect("the link is made");
    assert!(matches!(super::marked(&kept), Ok(true)));
    let fault = super::marked(&link)
        .err()
        .map(|error| shown(&[super::problem_of(&error)]).join(""));
    let looped = std::io::Error::from_raw_os_error(libc::ELOOP);
    let expected = format!("unexpected {}: {looped}", link.display());
    assert_eq!(fault, Some(expected));
}

#[test]
fn a_file_under_another_suffix_longer_than_the_read_s_bound_is_the_rule_s_fault() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    let sized = |name: &str, bytes: u64| {
        let path = net.join(name);
        let file = fs::File::create(&path).expect("the file is made");
        file.set_len(bytes).expect("the length is set");
        path
    };
    sized("bound.inc", 268_435_456);
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
    let over = sized("over.inc", 268_435_457);
    let fault = super::net_unit_cited(&scratch.loaded())
        .err()
        .map(|error| shown(&[super::problem_of(&error)]).join(""));
    let expected = format!("unexpected {}: over 268435456 bytes", over.display());
    assert_eq!(fault, Some(expected));
}

#[test]
fn an_entry_under_another_suffix_that_is_gone_at_its_open_holds_no_definition() {
    let scratch = Top::new();
    let gone = with_net(&scratch).join("gone.inc");
    fs::write(&gone, KEEPER).expect("the file is written");
    assert!(matches!(super::marked(&gone), Ok(true)));
    fs::remove_file(&gone).expect("the file is removed");
    assert!(matches!(super::marked(&gone), Ok(false)));
}

#[test]
fn a_keeper_outside_the_four_trees_is_a_problem_by_name() {
    let scratch = Top::new();
    assert_eq!(rule(&scratch, super::outside_keepers), [""; 0]);
    let net = with_net(&scratch);
    let source = net.parent().expect("the source directory");
    // The two rules that the admission reads for a test outside the trees.
    let outside = |scratch: &Top| {
        let rules: [super::Rule; 2] = [super::root_keeper, super::outside_keepers];
        rules.map(|judge| rule(scratch, judge)).concat()
    };
    // The one definition of the source root's `mod.rs` decides for every test outside the trees:
    // it hands to the library's root macro, stands alone, and nothing below it can shadow it.
    let root = source.join("mod.rs");
    let right = format!("{WRAPPER}#[cfg(test)]\n{KEEPER}");
    let handing = KEEPER.replace("library_unit_test", "net_unit_test");
    for (text, problem) in [
        (
            format!("#[cfg(test)]\n{handing}"),
            "the unit_test! of crates/kestrike/src/mod.rs hands its tests to another macro \
             than library_unit_test!",
        ),
        (
            format!("{right}#[cfg(test)]\n{handing}"),
            "the unit_test! of crates/kestrike/src/mod.rs is one of several in its file",
        ),
        (
            format!("{right}#[macro_use]\npub mod net;\n"),
            "crates/kestrike/src/mod.rs declares the module net under macro_use, which \
             carries a unit_test! the module defines over the modules declared below it",
        ),
        (
            format!("{right}declared! {{}}\npub mod net;\n"),
            "crates/kestrike/src/mod.rs calls the macro declared below its unit_test!, which \
             can declare a module this check does not read",
        ),
    ] {
        fs::write(&root, text).expect("the file is written");
        assert_eq!(outside(&scratch), [problem]);
    }
    fs::write(&root, format!("{right}pub mod net;\n")).expect("the file is written");
    assert_eq!(outside(&scratch), [""; 0]);
    // An inner `macro_use` at the head of a tree's `mod.rs` carries the tree's definition out.
    let tree = net.join("mod.rs");
    let unmarked = fs::read_to_string(&tree).expect("the file reads");
    fs::write(&tree, format!("#![macro_use]\n{unmarked}")).expect("the file is written");
    assert_eq!(
        outside(&scratch),
        [
            "crates/kestrike/src/net/mod.rs holds an inner cfg, macro_use or path attribute at \
             its top level, which this rule does not read and which can carry the tree's \
             unit_test! over the modules declared below the tree"
        ]
    );
    fs::write(&tree, unmarked).expect("the file is written");
    let elsewhere = source.join("elsewhere");
    fs::create_dir(&elsewhere).expect("the directory is made");
    let keeper = format!("#[cfg(test)]\n{KEEPER}#[test]\nfn a_case() {{}}\n");
    fs::write(elsewhere.join("kept.rs"), keeper).expect("the file is written");
    fs::write(elsewhere.join("plain.rs"), "fn a() {}\n").expect("the file is written");
    append_to(
        &net.join("fetch.rs"),
        "#[cfg(test)]\n#[path = \"../elsewhere/kept.rs\"]\nmod kept;\n",
    );
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
    assert_eq!(
        rule(&scratch, super::outside_keepers),
        [format!(
            "crates/kestrike/src/elsewhere/kept.rs{}",
            super::OUTSIDE
        )]
    );
}

#[test]
fn a_file_under_another_suffix_that_names_a_unit_test_and_a_link_below_a_tree_are_problems_by_name()
{
    let keeper = format!("#[cfg(test)]\n{KEEPER}#[test]\nfn a_case() {{}}\n");
    let scratch = Top::new();
    let net = with_net(&scratch);
    append_to(
        &net.join("fetch.rs"),
        "#[cfg(test)]\n#[path = \"kept.inc\"]\nmod kept;\n",
    );
    fs::write(net.join("kept.inc"), &keeper).expect("the file is written");
    fs::write(net.join("notes.inc"), "A unit_test! is a macro.\n").expect("the file is written");
    fs::write(net.join("bytes.inc"), b"macro_rules! unit_test \xff").expect("the file is written");
    let other = format!("crates/kestrike/src/net/kept.inc{}", super::OTHER_NAME);
    assert_eq!(net_rules(&scratch.loaded()), (vec![other], Vec::new()));

    let scratch = Top::new();
    let net = with_net(&scratch);
    let elsewhere = scratch.scratch.0.join("elsewhere");
    fs::create_dir(&elsewhere).expect("the directory is made");
    fs::write(elsewhere.join("mod.rs"), "mod kept;\n").expect("the file is written");
    fs::write(elsewhere.join("kept.rs"), &keeper).expect("the file is written");
    fs::create_dir(net.join("client")).expect("the directory is made");
    symlink(&elsewhere, net.join("client/linked")).expect("the link is made");
    append_to(&net.join("client.rs"), "#[cfg(test)]\nmod linked;\n");
    let linked = format!("crates/kestrike/src/net/client/linked{}", super::LINKED);
    assert_eq!(net_rules(&scratch.loaded()), (vec![linked], Vec::new()));

    let scratch = Top::new();
    let storage = with_storage(&scratch);
    fs::write(storage.join("kept.inc"), &keeper).expect("the file is written");
    symlink(&elsewhere, storage.join("linked")).expect("the link is made");
    let cell = storage.join(CELL_TREES).join("cell/linked");
    symlink(&elsewhere, cell).expect("the link is made");
    let shown = |file: &str, words: &str| format!("crates/kestrike/src/storage/{file}{words}");
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [
            shown("kept.inc", super::OTHER_NAME),
            shown("linked", super::LINKED)
        ]
    );
    let below = shown(&format!("{CELL_TREES}/cell/linked"), super::LINKED);
    let found = rule(&scratch, super::cell_unit_cited);
    assert!(found.contains(&below), "{found:?}");
}

#[test]
fn a_keeper_below_a_module_a_path_moves_or_a_file_that_does_not_exist_is_a_problem() {
    let unread = " under attributes outside the forms this check reads";
    let rows = [
        (
            "fetch.rs",
            "",
            "fetch/close_tests/stale.rs",
            format!("fetch.rs declares the keeper close_tests{unread}"),
        ),
        (
            "mod.rs",
            "#[cfg(test)]\nmod gone;\n",
            "gone/stale.rs",
            "mod.rs declares the keeper gone by a mod line whose file does not exist".to_owned(),
        ),
        (
            "client.rs",
            "#[cfg(test)]\n#[path = \"moved\"]\nmod inner {\n    mod kept;\n}\n",
            "client/inner/kept.rs",
            format!("client.rs declares the keeper inner{unread}"),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (edited, text, keeper, link) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        append_to(&net.join(edited), text);
        let (missing, plant) = stale_keeper(&scratch, &net, keeper, "c-stale");
        found.push((keeper, net_rules(&scratch.loaded())));
        let cited = [vec![unmounted_in("net", keeper, &link)], missing].concat();
        expected.push((keeper, (cited, plant)));
    }
    assert_eq!(found, expected);
}

#[test]
fn an_item_macro_call_outside_the_list_beside_or_above_an_unreached_keeper_is_a_problem() {
    const UNDECLARED: &str = "client.rs holds no mod line of the keeper stale";
    let inner = "#[cfg(test)]\nmod inner {\n    mounts! {}\n}\n";
    let quiet = "labels! { A => \"a\", }\nmacro_rules! mounts { () => { mod stale; }; }\n";
    let holder = "#[cfg(test)]\nmod holder;\n";
    let calling = Some(("client/holder.rs", "mounts! {}\n"));
    let rows = [
        (
            "client.rs",
            "mounts! {}\n",
            None,
            "client/stale.rs",
            Ok("mounts"),
        ),
        (
            "client.rs",
            "crate::mounts!();\n",
            None,
            "client/deep/stale.rs",
            Ok("mounts"),
        ),
        (
            "client.rs",
            "labels! { mod stale; }\n",
            None,
            "client/stale.rs",
            Ok("labels"),
        ),
        (
            "client.rs",
            inner,
            None,
            "client/inner/stale.rs",
            Ok("mounts"),
        ),
        ("client.rs", inner, None, "client/stale.rs", Err(UNDECLARED)),
        ("client.rs", quiet, None, "client/stale.rs", Err(UNDECLARED)),
        (
            "fetch.rs",
            "mounts! {}\n",
            None,
            "client/stale.rs",
            Ok("mounts"),
        ),
        (
            "client.rs",
            "mounts! {}\n",
            None,
            "stale_tests.rs",
            Ok("mounts"),
        ),
        (
            "client.rs",
            holder,
            calling,
            "client/stale.rs",
            Ok("mounts"),
        ),
        (
            "client.rs",
            holder,
            calling,
            "stale_tests.rs",
            Err("mod.rs holds no mod line of the keeper stale_tests"),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (edited, text, written, keeper, called) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        append_to(&net.join(edited), text);
        if let Some((file, source)) = written {
            fs::create_dir_all(net.join(file).parent().expect("a parent"))
                .expect("the directory is made");
            fs::write(net.join(file), source).expect("the file is written");
        }
        let (missing, plant) = stale_keeper(&scratch, &net, keeper, "c-stale");
        found.push(((text, written, keeper), net_rules(&scratch.loaded())));
        let caller = written.map_or(edited, |(file, _)| file);
        let name = keeper
            .trim_end_matches(".rs")
            .rsplit('/')
            .next()
            .expect("a name");
        let problem = match called {
            Ok(called) => format!(
                "crates/kestrike/src/net/{caller} calls the macro {called} beside or above the keeper {name}, whose expansion can declare a module this check does not read"
            ),
            Err(link) => unmounted_in("net", keeper, link),
        };
        let cited = [vec![problem], missing].concat();
        expected.push(((text, written, keeper), (cited, plant)));
    }
    assert_eq!(found, expected);
}

fn cited_alone(source: &Path, name: &str) -> Result<bool, crate::selector::Error> {
    Ok(!super::exempt(source)?
        .iter()
        .any(|(ended, _)| *ended == name))
}

fn defines(path: &Path, name: &str) -> bool {
    let text = super::read(path).expect("the source reads");
    assert!(text.len() <= super::CITED_BYTES, "{}", path.display());
    let tokens = super::tokens_of(path, &text).expect("the source tokenizes");
    let all = tokens.entries();
    (0..all.len()).any(|at| {
        super::unraw(super::word(&text, &all[at])) == "macro_rules"
            && super::definition(all, at, &text)
                .is_some_and(|(named, _)| super::unraw(super::word(&text, &all[named])) == name)
    })
}

#[test]
fn each_listed_item_macro_of_the_cache_crate_is_defined_with_no_mod_token() {
    let source = top().join(super::SOURCE);
    let exempt = super::exempt(&source).expect("the sources read");
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (name, cited) in super::ITEM_MACROS {
        let alone = !exempt.iter().any(|(ended, _)| *ended == name);
        let defining: Vec<&str> = cited
            .iter()
            .copied()
            .filter(|file| defines(&top().join(file), name))
            .collect();
        found.push((name, alone, defining));
        expected.push((name, true, cited.to_vec()));
    }
    assert_eq!(found, expected);
}

fn put(source: &Path, file: &str, text: &[u8]) {
    let path = source.join(file);
    fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
    fs::write(path, text).expect("the file is written");
}

#[test]
fn a_listed_item_macro_keeps_its_exemption_by_the_tokens_of_each_source_file() {
    const CITED: &str = "net/frame_seed_tests.rs";
    const QUIET: &[u8] = b"macro_rules! labels { () => {}; }\n";
    const FACTORY: &[u8] =
        b"macro_rules! make { ($n:ident) => { macro_rules! $n { () => {}; } }; }\n";
    const PLAIN: (&str, &[u8]) = ("sim/plain.rs", b"fn a() {}\n");
    const ROUNDS: (&str, &[u8]) = (
        "sim/rounds.rs",
        b"macro_rules! block { () => { macro_rules! step { () => {}; } }; }\n",
    );
    const OUTER: (&str, &[u8]) = (
        CITED,
        b"macro_rules! outer { ($($body:tt)*) => { macro_rules! labels { () => { $($body)* }; } }; }\nouter!(mod stale;);\n",
    );
    type Row = (
        &'static str,
        &'static [(&'static str, &'static [u8])],
        Option<&'static str>,
        bool,
    );
    let rows: [Row; 56] = [
        (
            "a definition with no mod in a cited file",
            &[(CITED, QUIET)],
            None,
            true,
        ),
        (
            "a definition with a mod in a cited file",
            &[(CITED, b"macro_rules! labels { () => { mod stale; }; }\n")],
            None,
            false,
        ),
        (
            "a definition with a parenthesis for its body in a cited file",
            &[(CITED, b"macro_rules! labels ( () => {}; );\n")],
            None,
            true,
        ),
        (
            "a definition with a bracket for its body and a mod in it",
            &[(CITED, b"macro_rules! labels [ () => { mod stale; }; ];\n")],
            None,
            false,
        ),
        (
            "a definition in a file named .rs",
            &[("sim/.rs", QUIET)],
            None,
            false,
        ),
        (
            "a factory with a metavariable for the name",
            &[("sim/make.rs", FACTORY)],
            None,
            false,
        ),
        (
            "the same factory in a cited file",
            &[(CITED, FACTORY)],
            None,
            false,
        ),
        (
            "a factory with a repetition for the name",
            &[(
                "sim/make.rs",
                b"macro_rules! make { ($($n:ident)?) => { macro_rules! $($n)? { () => { mod stale; }; } }; }\nmake!(labels);\n",
            )],
            None,
            false,
        ),
        (
            "a head that a macro completes with a body",
            &[(
                "sim/finish.rs",
                b"macro_rules! finish { ($($head:tt)*) => { $($head)* { () => { mod stale; }; } }; }\nfinish!(macro_rules! labels);\n",
            )],
            None,
            false,
        ),
        (
            "a head whose body is a metavariable",
            &[(
                "sim/shell.rs",
                b"macro_rules! shell { ($body:tt) => { macro_rules! labels $body }; }\nshell!({ () => { mod stale; }; });\n",
            )],
            None,
            false,
        ),
        (
            "a definition inside another macro's body in a cited file",
            &[OUTER],
            None,
            false,
        ),
        (
            "a definition of another name inside a macro's body",
            &[ROUNDS],
            None,
            true,
        ),
        (
            "a rename to a metavariable",
            &[(
                "sim/alias.rs",
                b"macro_rules! alias { ($n:ident) => { use $crate::mounts as $n; }; }\n",
            )],
            None,
            false,
        ),
        (
            "a rename to a repetition",
            &[(
                "sim/alias.rs",
                b"macro_rules! alias { ($($n:ident)?) => { use $crate::mounts as $($n)?; }; }\nalias!(labels);\n",
            )],
            None,
            false,
        ),
        (
            "an as at the end of its scope",
            &[("sim/tail.rs", b"tail!(crate::mounts as);\n")],
            None,
            false,
        ),
        (
            "casts to a pointer, a reference, a rooted path, an array, a qualified path and never",
            &[(
                "sim/casts.rs",
                b"fn f(a: u8) {\n    let _ = &a as *const u8;\n    let _ = &a as &dyn core::fmt::Debug;\n    let _ = a as ::core::primitive::u8;\n    let _ = [a] as [u8; 1];\n    let _ = a as <u8 as Clone>::Owned;\n    let _ = a as !;\n}\n",
            )],
            None,
            true,
        ),
        (
            "the metavariable forms inside a string",
            &[(
                "sim/narrated.rs",
                b"const RULE: &str = \"macro_rules! $n { () => {}; } use a as $n;\";\n",
            )],
            None,
            true,
        ),
        (
            "the three words as the last tokens of a file",
            &[("sim/ends.rs", b"ends! { macro_rules! labels }")],
            None,
            false,
        ),
        (
            "the three words ahead of a group of the scope around them",
            &[(
                "sim/indexed.rs",
                b"const A: u8 = ends!(macro_rules! labels)[0];\n",
            )],
            None,
            false,
        ),
        (
            "the name under a metavariable's matcher",
            &[(
                "sim/matched.rs",
                b"macro_rules! takes { ($labels:ident) => {}; }\n",
            )],
            None,
            true,
        ),
        (
            "a lone carriage return in a file without the name",
            &[("sim/returned.rs", b"// A line.\rfn a() {}\n")],
            None,
            false,
        ),
        (
            "a text that does not tokenize in a file without the name",
            &[("sim/open.rs", b"fn a( {\n")],
            None,
            false,
        ),
        (
            "a definition with CRLF line ends in a cited file",
            &[(CITED, b"macro_rules! labels {\r\n    () => {};\r\n}\r\n")],
            None,
            true,
        ),
        (
            "a directory whose name ends in .rs",
            &[("sim/held.rs/plain.rs", b"fn a() {}\n")],
            None,
            true,
        ),
        (
            "a definition below a directory whose name ends in .rs",
            &[("sim/held.rs/inner.rs", QUIET)],
            None,
            false,
        ),
        (
            "a link at a name that ends in .rs",
            &[PLAIN],
            Some("sim/linked.rs"),
            false,
        ),
        (
            "a link at a name that does not end in .rs",
            &[PLAIN],
            Some("sim/linked"),
            false,
        ),
        (
            "a path attribute that names a file under another suffix",
            &[(
                "sim/holder.rs",
                b"#[path = \"held.inc\"]\nmod held;\n",
            )],
            None,
            false,
        ),
        (
            "a conditional path attribute that names a file under another suffix",
            &[(
                "sim/holder.rs",
                b"/// A holder.\n#[cfg_attr(test, path = \"held.inc\")]\n#[cfg(test)]\npub(crate) mod held;\n",
            )],
            None,
            false,
        ),
        (
            "a path attribute that names the directory of an inline module",
            &[(
                "sim/holder.rs",
                b"#[path = \"moved\"]\nmod held {\n    #![path = \"deeper\"]\n}\n",
            )],
            None,
            true,
        ),
        (
            "a path attribute that leaves the source directory",
            &[(
                "sim/holder.rs",
                b"#[path = \"../../held.rs\"]\nmod held;\n",
            )],
            None,
            false,
        ),
        (
            "a path attribute on an item that is no module",
            &[(
                "sim/holder.rs",
                b"#[path = \"held.rs\"]\nmounts! {}\n",
            )],
            None,
            false,
        ),
        (
            "a path attribute that names a file under the suffix .rs",
            &[(
                "sim/holder.rs",
                b"#[path = \"held.rs\"]\nmod held;\nfn include() {}\n",
            )],
            None,
            true,
        ),
        (
            "an include of a file under another suffix",
            &[("sim/holder.rs", b"include!(\"held.inc\");\n")],
            None,
            false,
        ),
        (
            "an include of a file under the suffix .rs below the source directory",
            &[("sim/holder.rs", b"::core::include!(\"../held.rs\");\n")],
            None,
            true,
        ),
        (
            "an include of a file above the source directory",
            &[("sim/holder.rs", b"include!(\"../../held.rs\");\n")],
            None,
            false,
        ),
        (
            "an include whose argument is no plain string",
            &[(
                "sim/holder.rs",
                b"include!(concat!(\"held\", \".rs\"));\n",
            )],
            None,
            false,
        ),
        (
            "a whole definition of another name as the arguments of a macro that renames it",
            &[(
                "sim/rename.rs",
                b"macro_rules! rename { ($m:ident $b:tt $n:ident $body:tt) => { $m $b labels $body }; }\nrename!(macro_rules! other { () => { mod stale; }; });\n",
            )],
            None,
            false,
        ),
        (
            "a definition of another name as the arguments of a call inside a macro's body",
            &[(
                "sim/rename.rs",
                b"macro_rules! twice { () => { rename!(macro_rules! other { () => {}; }); }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body calls a macro of the crate",
            &[(
                CITED,
                b"macro_rules! labels { () => { helper! {} }; }\nmacro_rules! helper { () => { mod stale; }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body calls include",
            &[(
                CITED,
                b"macro_rules! labels { () => { include!(\"stale.rs\"); }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body calls a macro a metavariable names",
            &[(
                CITED,
                b"macro_rules! labels { ($m:ident) => { $m! {} }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body calls a listed name behind a path",
            &[(
                CITED,
                b"macro_rules! labels { () => { const A: &str = $crate::stringify!(a); }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body calls assert through a metavariable of that name",
            &[(
                CITED,
                b"macro_rules! labels { ($assert:ident) => { $assert! {} }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body calls stringify through a metavariable of that name",
            &[(
                CITED,
                b"macro_rules! labels { ($stringify:ident) => { const A: &str = $stringify! {}; }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body gives a call its group through a metavariable",
            &[(
                CITED,
                b"macro_rules! labels { ($body:tt) => { helper! $body }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body gives assert its group through a metavariable",
            &[(
                CITED,
                b"macro_rules! labels { ($body:tt) => { const _: () = assert! $body; }; }\n",
            )],
            None,
            true,
        ),
        (
            "a rename of include",
            &[(
                "sim/holder.rs",
                b"use core::include as pull;\npull!(\"held.inc\");\n",
            )],
            None,
            false,
        ),
        (
            "a rename of include in a group of imports",
            &[("sim/holder.rs", b"use core::{include as pull};\n")],
            None,
            false,
        ),
        (
            "a directory path with a parent step above a file path",
            &[(
                "sim/holder.rs",
                b"#[path = \"..\"]\nmod up {\n    #[path = \"../held.rs\"]\n    mod held;\n}\n",
            )],
            None,
            false,
        ),
        (
            "an inner path at the top level of a module file",
            &[(
                "sim/deep/mod.rs",
                b"#![path = \"m.rs\"]\n#[path = \"../../held.rs\"]\nmod held;\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body negates a group",
            &[(
                CITED,
                b"macro_rules! labels { () => { const A: bool = !(true); }; }\n",
            )],
            None,
            false,
        ),
        (
            "a cited definition whose body calls assert and stringify",
            &[(
                CITED,
                b"macro_rules! labels { ($a:ident) => { const A: &str = stringify!($a); const _: () = assert!(A.len() != 0); }; }\n",
            )],
            None,
            true,
        ),
        (
            "a definition of a name the body of a cited definition may call",
            &[(
                "sim/shadow.rs",
                b"macro_rules! stringify { () => { mod stale; }; }\n",
            )],
            None,
            false,
        ),
        (
            "a rename to a name the body of a cited definition may call",
            &[("sim/shadow.rs", b"use crate::mounts as assert;\n")],
            None,
            false,
        ),
        (
            "a definition of another name whose body calls a macro of the crate",
            &[(
                "sim/other.rs",
                b"macro_rules! other { () => { helper! {} }; }\n",
            )],
            None,
            true,
        ),
    ];
    let others: [(Row, &str); 4] = [
        (
            (
                "a definition of another name inside a macro's body",
                &[ROUNDS],
                None,
                true,
            ),
            "thread_local",
        ),
        (
            (
                "a definition of another name inside a macro's body",
                &[ROUNDS],
                None,
                true,
            ),
            "generated_corpus",
        ),
        (
            (
                "a definition of another name inside a macro's body",
                &[ROUNDS],
                None,
                true,
            ),
            "drawn_group_shards",
        ),
        (
            (
                "a definition of labels inside another macro's body in a cited file",
                &[OUTER],
                None,
                true,
            ),
            "drawn_group_shards",
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for ((form, files, link, alone), name) in
        rows.map(|row| (row, "labels")).into_iter().chain(others)
    {
        let scratch = Scratch::new("selector-check");
        for (file, text) in files {
            put(&scratch.0, file, text);
        }
        if let Some(link) = link {
            symlink("plain.rs", scratch.0.join(link)).expect("the link is made");
        }
        let read = cited_alone(&scratch.0, name).expect("the sources read");
        found.push((form, name, read));
        expected.push((form, name, alone));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_source_file_longer_than_the_bound_ends_a_listed_item_macro_s_exemption() {
    let scratch = Scratch::new("selector-check");
    let read = |bytes: usize| {
        put(&scratch.0, "sim/long.rs", " ".repeat(bytes).as_bytes());
        cited_alone(&scratch.0, "labels").expect("the sources read")
    };
    assert_eq!((read(8_388_608), read(8_388_609)), (true, false));
}

#[test]
fn a_source_entry_that_does_not_read_is_the_fault_of_a_listed_item_macro_s_reading() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("selector-check");
    let unread = scratch.0.join("unread");
    let closed = scratch.0.join("closed");
    let absent = scratch.0.join("absent");
    put(&unread, "sim/latin.rs", b"fn caf\xe9() {}\n");
    put(&closed, "sim/plain.rs", b"fn a() {}\n");
    let read = |source: &Path| {
        cited_alone(source, "labels").map_err(|error| shown(&[super::problem_of(&error)]).join(""))
    };
    let sim = closed.join("sim");
    fs::set_permissions(&sim, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let lists = fs::read_dir(&sim).is_ok();
    let found = [
        (unread.join("sim/latin.rs"), read(&unread)),
        (absent.clone(), read(&absent)),
        (sim.clone(), read(&closed)),
    ];
    fs::set_permissions(&sim, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    for (path, read) in found {
        if path == sim && lists {
            assert_eq!(read, Ok(true), "{}", path.display());
            continue;
        }
        let opens = format!("unexpected {}: ", path.display());
        assert!(
            read.as_ref().is_err_and(|words| words.starts_with(&opens)),
            "{read:?}"
        );
    }
}

#[test]
fn a_barrier_caller_of_a_keeper_file_named_by_a_reserved_word_is_a_test() {
    let scratch = Scratch::new("selector-check");
    let storage = scratch.0.join("crates/kestrike/src/storage");
    let inline = b"#[cfg(test)]\nmod tests {\n    #[test]\n    fn a_case() {}\n}\n";
    put(&storage, "type.rs", inline);
    put(&storage, "fn.rs", b"#[test]\nfn a_case() {}\n");
    let read = |file: &str, prefix: &str, name: &str| {
        super::kept_test(&scratch.0, file, prefix, name).expect("the keeper reads")
    };
    assert_eq!(
        (
            read("type.rs", "storage::r#type::tests::", "a_case"),
            read("fn.rs", "storage::r#fn::", "a_case"),
            read("type.rs", "storage::type::tests::", "a_case"),
            read(
                "type.rs",
                "storage::r#type::tests::",
                "a_case_the_file_lacks"
            ),
        ),
        (true, true, false, false)
    );
}

#[test]
fn a_file_named_rs_is_a_source_file_of_each_reader_that_lists_them() {
    let scratch = Scratch::new("selector-check");
    let source = scratch.0.join(super::SOURCE);
    let text = format!("{KEEPER}fn a_name_of_this_file_alone() {{}}\n");
    put(&source, ".rs", text.as_bytes());
    let census = super::own_unit_tests(&source, |_| Ok(true)).expect("the census reads");
    let keepers: Vec<&str> = census.own.iter().map(|(file, _)| file.as_str()).collect();
    let names = super::names_of(&scratch.0, "kestrike").expect("the names read");
    assert_eq!(
        (
            super::sources(&scratch.0).expect("the sources list"),
            names.contains("a_name_of_this_file_alone"),
            keepers,
        ),
        (vec![source.join(".rs")], true, vec![".rs"])
    );
}

#[test]
fn a_listed_item_macro_the_crate_defines_elsewhere_or_renames_to_is_a_problem() {
    type Written = &'static [(&'static str, &'static str)];
    let elsewhere: Written = &[(
        "../elsewhere.rs",
        "macro_rules! drawn_group_shards { () => {}; }\n",
    )];
    let twice: Written = &[(
        "frame_seed_tests.rs",
        "macro_rules! r#labels { () => { mod stale; }; }\n",
    )];
    let factory: Written = &[
        (
            "../factory.rs",
            "macro_rules! make { ($n:ident) => { macro_rules! $n { () => { mod stale; }; } }; }\n",
        ),
        ("../made.rs", "make!(labels);\n"),
    ];
    const STALE: &str = "client/stale.rs";
    const CLIENT: &str = "net/client.rs";
    type Row = (
        &'static str,
        Written,
        &'static str,
        Option<(&'static str, &'static str)>,
    );
    let rows: [Row; 11] = [
        (
            "macro_rules! labels { () => { mod stale; }; }\nlabels! {}\n",
            &[],
            STALE,
            Some(("labels", CLIENT)),
        ),
        (
            "macro_rules! r#labels { () => { mod stale; }; }\nr#labels! {}\n",
            &[],
            STALE,
            Some(("labels", CLIENT)),
        ),
        (
            "use crate::mounts as labels;\nlabels! {}\n",
            &[],
            STALE,
            Some(("labels", CLIENT)),
        ),
        (
            "use crate::mounts as labels;\n#[cfg(test)]\nmod inner {\n    labels! {}\n}\n",
            &[],
            "client/inner/stale.rs",
            Some(("labels", CLIENT)),
        ),
        (
            "#[cfg(test)]\nmod inner {\n    labels! {}\n}\n",
            &[],
            "client/inner/stale.rs",
            None,
        ),
        (
            "macro_rules! thread_local { () => { mod stale; }; }\nthread_local! {}\n",
            &[],
            STALE,
            Some(("thread_local", CLIENT)),
        ),
        (
            "drawn_group_shards! {}\n",
            elsewhere,
            STALE,
            Some(("drawn_group_shards", "elsewhere.rs")),
        ),
        (
            "labels! {}\n",
            twice,
            STALE,
            Some(("labels", "net/frame_seed_tests.rs")),
        ),
        (
            "labels! {}\n",
            factory,
            STALE,
            Some(("thread_local", "factory.rs")),
        ),
        ("drawn_group_shards! {}\n", &[], STALE, None),
        (
            "labels! { A => \"a\", }\nthread_local! { static A: u8 = const { 0 }; }\n",
            &[],
            STALE,
            None,
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (text, written, keeper, called) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        append_to(&net.join("client.rs"), text);
        for (file, source) in written {
            let path = net.join(file);
            if path.exists() {
                append_to(&path, source);
            } else {
                fs::write(&path, source).expect("the file is written");
            }
        }
        let (missing, plant) = stale_keeper(&scratch, &net, keeper, "c-stale");
        found.push(((text, written), net_rules(&scratch.loaded())));
        let undeclared = || {
            unmounted_in(
                "net",
                keeper,
                "client.rs holds no mod line of the keeper stale",
            )
        };
        let problem = called.map_or_else(undeclared, |(called, ender)| {
            let mut callers: Vec<String> = fs::read_dir(&net)
                .expect("the directory lists")
                .map(|entry| entry.expect("an entry").path())
                .filter(|path| super::rust_file(path))
                .filter(|path| {
                    fs::read_to_string(path)
                        .expect("the source reads")
                        .lines()
                        .any(|line| {
                            line.trim_start()
                                .trim_start_matches("r#")
                                .starts_with(&format!("{called}!"))
                        })
                })
                .map(|path| path.file_name().expect("a name").to_string_lossy().into_owned())
                .collect();
            callers.sort();
            let caller = &callers[0];
            format!(
                "crates/kestrike/src/net/{caller} calls the macro {called} beside or above the keeper stale, and the macro's exemption ended at crates/kestrike/src/{ender}: the check then takes the call as one whose expansion can declare a module it does not read"
            )
        });
        let cited = [vec![problem], missing].concat();
        expected.push(((text, written), (cited, plant)));
    }
    assert_eq!(found, expected);
}

fn nested_tests(depth: usize) -> String {
    format!(
        "#[{}test{}]\nfn nested() {{}}\n",
        "cfg_attr(test, ".repeat(depth - 1),
        ")".repeat(depth - 1)
    )
}

#[test]
fn a_net_or_storage_source_whose_groups_nest_past_the_bound_is_the_rule_s_fault() {
    const BOUND: usize = 128;
    type Nested = fn(usize) -> String;
    let shapes: [(&str, Nested); 3] = [
        ("inline modules", nested_modules),
        ("cfg_attr path", nested_attributes),
        ("cfg_attr test", nested_tests),
    ];
    let net: &[super::Rule] = &[super::net_unit_cited, super::plant_targets];
    let storage: &[super::Rule] = &[super::storage_unit_cited];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, rules) in [("net/client.rs", net), ("storage/gate.rs", storage)] {
        let scratch = Top::new();
        let path = if file.starts_with("net/") {
            with_net(&scratch).join("client.rs")
        } else {
            with_storage(&scratch).join("gate.rs")
        };
        let source = fs::read_to_string(&path).expect("the source reads");
        assert!(source.ends_with('\n'));
        let line = source.matches('\n').count() + 1;
        let fault = format!(
            "unexpected {}: line {line}: its groups nest deeper than {BOUND}",
            path.display()
        );
        for (shape, nested) in shapes {
            for (depth, problems) in [(BOUND, Vec::new()), (BOUND + 1, vec![fault.clone()])] {
                fs::write(&path, format!("{source}{}", nested(depth)))
                    .expect("the source is written");
                let loaded = scratch.loaded();
                for rule in rules {
                    let read = match rule(&loaded) {
                        Ok(problems) => shown(&problems),
                        Err(error) => shown(&[super::problem_of(&error)]),
                    };
                    found.push((file, shape, depth, read));
                    expected.push((file, shape, depth, problems.clone()));
                }
            }
        }
    }
    assert_eq!(found, expected);
}

#[test]
fn a_storage_keeper_is_read_through_every_link_of_its_chain() {
    const HOLDER: &str = "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\n";
    let below_device = [
        ("arena_tests", "arena_tests"),
        ("nic_tests", "nic_tests"),
        ("pool_tests", "pool_tests"),
        ("hardware_tests", "spdk"),
        ("staging_tests", "spdk"),
        ("statistics_model", "spdk"),
    ];
    let below_volume = [
        "helpers_model",
        "hit_checks_model",
        "lifecycle_tests",
        "warm_model",
    ];
    const VOLUME: &str =
        "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\nmod volume;\n";
    const FOR_ORDINARY: &str =
        " for the ordinary build, and the Loom build alone compiles its tests";
    let under_volume = |keeper: &str, words: &str| {
        let words = format!("mod.rs declares the keeper volume{words}");
        unmounted_in("storage", storage_file(keeper), &words)
    };
    let refused = |parent: &str, keeper: &str, link: &str| {
        let words = format!("{parent} declares the keeper {link}{UNREAD}");
        unmounted_in("storage", storage_file(keeper), &words)
    };
    let rows: [(&str, &str, String, Vec<String>); 8] = [
        (
            "device/mod.rs",
            "",
            "#![cfg(any())]\n".to_owned(),
            below_device
                .iter()
                .map(|(keeper, link)| refused("device/mod.rs", keeper, link))
                .collect(),
        ),
        (
            "mod.rs",
            "\nmod volume;\n",
            "\n#[cfg(test)]\nmod volume;\n".to_owned(),
            below_volume
                .iter()
                .map(|keeper| refused("mod.rs", keeper, "volume"))
                .collect(),
        ),
        (
            "mod.rs",
            VOLUME,
            "#[cfg(all(test, not(loom), target_os = \"linux\", target_pointer_width = \"64\"))]\nmod volume;\n".to_owned(),
            vec![
                under_volume("helpers_model", FOR_ORDINARY),
                under_volume("hit_checks_model", FOR_ORDINARY),
                under_volume("warm_model", FOR_ORDINARY),
            ],
        ),
        (
            "mod.rs",
            VOLUME,
            "#[cfg(all(test, loom))]\nmod volume;\n".to_owned(),
            vec![under_volume("lifecycle_tests", LOOM_ALONE_LINE)],
        ),
        (
            "device/spdk/mod.rs",
            "\nmod statistics;\n",
            "\n".to_owned(),
            vec![unmounted_in(
                "storage",
                storage_file("statistics_model"),
                "device/spdk/mod.rs holds no mod line of the keeper statistics",
            )],
        ),
        (
            "mod.rs",
            "#[cfg(test)]\npub(crate) mod record;\n",
            "#[cfg(any())]\npub(crate) mod record;\n".to_owned(),
            vec![refused("mod.rs", "crc32c_tests", "record")],
        ),
        (
            "mod.rs",
            "#[cfg(not(test))]\nmod record;\n",
            "#[cfg(not(loom))]\nmod record;\n".to_owned(),
            vec![unmounted_in(
                "storage",
                storage_file("crc32c_tests"),
                "mod.rs declares the keeper record in several mod lines",
            )],
        ),
        (
            "mod.rs",
            "pub mod portable;\n",
            format!(
                "pub mod portable {{\n    #[cfg(all(test, target_arch = \"aarch64\", target_os = \"linux\", not(miri), not(loom)))]\n    mod segment_v2_barrier_tests;\n    #[cfg(test)]\n    mod segment_v2_tests;\n}}\n{HOLDER}mod portable_file;\n"
            ),
            Vec::new(),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, from, to, problems) in rows {
        let scratch = Top::new();
        let storage = with_storage(&scratch);
        let path = storage.join(file);
        if from.is_empty() {
            let source = fs::read_to_string(&path).expect("the source reads");
            fs::write(&path, format!("{to}{source}")).expect("the source is written");
        } else {
            replace_in(&path, from, &to);
        }
        if to.contains("mod portable {") {
            fs::rename(
                storage.join("portable/mod.rs"),
                storage.join("portable_file.rs"),
            )
            .expect("the file is moved");
        }
        found.push((file, from, rule(&scratch, super::storage_unit_cited)));
        expected.push((file, from, problems));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_path_to_a_default_file_name_beside_a_path_mounted_failover_keeper_is_no_second_mount() {
    let rows = [
        (
            "reconcile_tests.rs",
            "#[path = \"reconcile_tests/creation_replay.rs\"]\nmod other_replay;\n",
        ),
        (
            "planned/request.rs",
            "#[path = \"request/tests.rs\"]\nmod other_tests;\n",
        ),
    ];
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, text) in rows {
        let read = edited(
            &failover.join(file),
            |path| append_to(path, text),
            || rule(&scratch, super::failover_unit_cited),
        );
        found.push((file, read));
        expected.push((file, Vec::new()));
    }
    assert_eq!(found, expected);
}

fn chained(split: &super::Split, directory: &Path, file: &str, prefix: &str) -> Vec<String> {
    let problem = split
        .chained(directory, file, prefix, &mut super::Parents::new())
        .expect("the chain reads");
    shown(&problem.into_iter().collect::<Vec<_>>())
}

#[test]
fn a_path_mounted_keeper_counted_for_the_loom_build_stands_under_a_loom_line() {
    const FILE: &str = "creation_replay_tests.rs";
    const PREFIX: &str = "failover::reconcile_tests::creation_replay::";
    let directory = top().join("crates/kestrike/src/failover");
    let ordinary = super::FAILOVER;
    let loom = super::Split {
        loom: &[FILE],
        ..super::FAILOVER
    };
    let refusal = unmounted(
        FILE,
        "reconcile_tests.rs declares the keeper creation_replay for the ordinary build, and the Loom build alone compiles its tests",
    );
    assert_eq!(
        (
            chained(&ordinary, &directory, FILE, PREFIX),
            chained(&loom, &directory, FILE, PREFIX)
        ),
        (Vec::new(), vec![refusal])
    );
}

#[test]
fn a_keeper_inside_a_production_file_is_read_by_the_line_of_that_file() {
    let directory = top().join("crates/kestrike/src/failover");
    let read = |file: &str, prefix: &str| chained(&super::FAILOVER, &directory, file, prefix);
    let refused = |file: &str, name: &str| {
        vec![unmounted(
            file,
            &format!("mod.rs declares the keeper {name}{UNREAD}"),
        )]
    };
    let found = [
        read("flip.rs", "failover::flip::tests::"),
        read("detect.rs", "failover::detect::tests::"),
        read("flip.rs", "failover::flip::"),
        read(
            "tenure_replay_tests.rs",
            "failover::tenure_replay_tests::tests::",
        ),
        read("tenure_replay_tests.rs", "failover::tenure_replay_tests::"),
    ];
    let expected = [
        Vec::new(),
        Vec::new(),
        refused("flip.rs", "flip"),
        refused("tenure_replay_tests.rs", "tenure_replay_tests"),
        Vec::new(),
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_keeper_in_a_module_named_by_a_reserved_word_is_read_by_its_bare_name() {
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    append_to(&failover.join("mod.rs"), "#[cfg(test)]\nmod r#type;\n");
    let holder = "#[cfg(test)]\n#[path = \"type_tests.rs\"]\nmod tests;\n";
    fs::write(failover.join("type.rs"), holder).expect("the file is written");
    let read = |file: &str, prefix: &str| chained(&super::FAILOVER, &failover, file, prefix);
    assert_eq!(
        (
            read("type.rs", "failover::r#type::"),
            read("type_tests.rs", "failover::r#type::tests::"),
            read("type_tests.rs", "failover::type::tests::"),
        ),
        (Vec::new(), Vec::new(), Vec::new())
    );
}

fn routed_keeper(loaded: &Loaded, file: &'static str, prefix: &'static str) -> Vec<String> {
    let library: Vec<(&str, &str)> = super::FAILOVER_LIBRARY
        .into_iter()
        .chain([(file, prefix)])
        .collect();
    let split = super::Split {
        library: library.leak(),
        ..super::FAILOVER
    };
    let mut named = super::library_named(loaded);
    named.insert(Text::from(format!("{prefix}a_case")));
    let placed = super::Placed {
        named,
        loom: super::loom_named(loaded),
        ..Default::default()
    };
    let routing = split
        .routing(loaded, &placed)
        .expect("the sources read")
        .expect("the root holds its unit_test!");
    shown(&routing.problems)
}

#[test]
fn a_library_prefix_in_another_spelling_than_libtest_lists_is_a_problem() {
    const FILE: &str = "type.rs";
    let other = format!(
        "the prefix failover::type:: of crates/kestrike/src/failover/{FILE}{}",
        super::OTHER_SPELLING
    );
    let rows = [
        ("#[cfg(test)]\nmod r#type;\n", "failover::r#type::", vec![]),
        ("mod r#type;\n", "failover::type::", vec![other]),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (line, prefix, problems) in rows {
        let scratch = Top::new();
        let failover = with_module(&scratch, "failover");
        append_to(&failover.join("mod.rs"), line);
        let keeper = format!("{KEEPER}#[test]\nfn a_case() {{}}\n");
        fs::write(failover.join(FILE), keeper).expect("the file is written");
        found.push((prefix, routed_keeper(&scratch.loaded(), FILE, prefix)));
        expected.push((prefix, problems));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_keeper_in_an_inline_module_of_a_file_named_by_a_reserved_word_stands_in_the_module_it_keeps() {
    const FILE: &str = "type.rs";
    let scratch = Top::new();
    let failover = with_module(&scratch, "failover");
    append_to(&failover.join("mod.rs"), "mod r#type;\n");
    let keeper = format!("#[cfg(test)]\nmod tests {{\n{KEEPER}}}\n");
    fs::write(failover.join(FILE), keeper).expect("the file is written");
    let loaded = scratch.loaded();
    let read = |prefix: &'static str| routed_keeper(&loaded, FILE, prefix);
    let other_place = format!(
        "the unit_test! of crates/kestrike/src/failover/{FILE}{}",
        super::OTHER_PLACE
    );
    assert_eq!(
        (
            read("failover::r#type::tests::"),
            read("failover::r#type::other::"),
        ),
        (Vec::new(), vec![other_place])
    );
}

#[test]
fn a_failover_holder_the_check_cannot_follow_is_a_refusal_that_names_the_first_link() {
    let ordinary = "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\"))]\n";
    let holder = "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\n";
    let reconcile = format!("{ordinary}pub(crate) mod reconcile_tests;\n");
    let moved =
        format!("{ordinary}#[path = \"reconcile_moved.rs\"]\npub(crate) mod reconcile_tests;\n");
    let planned = format!("{holder}pub mod planned;\n");
    let report = format!("{holder}pub mod report;\n");
    let inline = |inner: &str| {
        format!("{holder}pub mod report {{\n{inner}    #[cfg(test)]\n    mod sha256_tests;\n}}\n")
    };
    let below_reconcile: Vec<String> = [
        "creation_replay_tests.rs",
        "loss_replay_tests.rs",
        "standbys_replay_tests.rs",
    ]
    .iter()
    .map(|keeper| {
        unmounted(
            keeper,
            &format!("mod.rs declares the keeper reconcile_tests{UNREAD}"),
        )
    })
    .collect();
    let request = vec![unmounted(
        "planned/request_tests.rs",
        &format!("mod.rs declares the keeper planned{UNREAD}"),
    )];
    let sha256 = vec![unmounted(
        "report/sha256_tests.rs",
        &format!("mod.rs declares the keeper report{UNREAD}"),
    )];
    type Edit<'a> = (&'a str, &'a str, String);
    let rows: [(&str, Vec<Edit>, Vec<String>); 5] = [
        (
            "a holder moved through a path",
            vec![("mod.rs", &reconcile, moved)],
            below_reconcile,
        ),
        (
            "two links at once",
            vec![
                (
                    "mod.rs",
                    &planned,
                    "#[cfg(any())]\npub mod planned;\n".to_owned(),
                ),
                ("planned/mod.rs", "pub mod request;\n", String::new()),
            ],
            request,
        ),
        (
            "an inline holder",
            vec![("mod.rs", &report, inline(""))],
            Vec::new(),
        ),
        (
            "an inner cfg of an inline holder",
            vec![("mod.rs", &report, inline("    #![cfg(any())]\n"))],
            sha256.clone(),
        ),
        (
            "an inner r#cfg of an inline holder",
            vec![("mod.rs", &report, inline("    #![r#cfg(any())]\n"))],
            sha256,
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (row, edits, problems) in rows {
        let scratch = Top::new();
        let failover = with_module(&scratch, "failover");
        for (file, from, to) in &edits {
            replace_in(&failover.join(file), from, to);
            if to.contains("reconcile_moved.rs") {
                fs::rename(
                    failover.join("reconcile_tests.rs"),
                    failover.join("reconcile_moved.rs"),
                )
                .expect("the file is moved");
            }
        }
        let read = match super::failover_unit_cited(&scratch.loaded()) {
            Ok(problems) => shown(&problems),
            Err(error) => shown(&[super::problem_of(&error)]),
        };
        found.push((row, read));
        expected.push((row, problems));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_lint_level_on_a_mod_line_above_a_keeper_of_net_keeps_its_tests() {
    let unread = "crates/kestrike/src/net/mod.rs declares the keeper client under attributes outside the forms this check reads";
    let rows = [
        ("#[allow(dead_code)]\nmod client;\n", true),
        (
            "#[expect(dead_code, reason = \"a reason\")]\nmod client;\n",
            true,
        ),
        (
            "#[warn(missing_docs)]\n#[cfg(test)]\n#[deny(unused)]\nmod client;\n",
            true,
        ),
        ("#[forbid(unsafe_code)]\nmod client;\n", true),
        ("#[cfg_attr(test, allow(dead_code))]\nmod client;\n", false),
        ("#[allow]\nmod client;\n", false),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (line, read) in rows {
        let scratch = Top::new();
        let net = with_net(&scratch);
        replace_in(&net.join("mod.rs"), "\nmod client;\n", &format!("\n{line}"));
        let kept = format!("#[cfg(test)]\n{KEEPER}");
        replace_in(&net.join("client.rs"), &kept, "");
        fs::create_dir(net.join("client")).expect("the directory is made");
        fs::write(net.join("client/route.rs"), kept).expect("the file is written");
        let loaded = scratch.loaded();
        found.push((line, net_rules(&loaded)));
        let cited = if read {
            let moved = moved(&loaded, &["net::client::"], &["net::client::route::"]);
            [vec![LEFT_OUT.to_owned()], moved].concat()
        } else {
            [vec![unread.to_owned()], client_moved(&loaded)].concat()
        };
        expected.push((line, (cited, vec![CLIENT_PLANT.to_owned()])));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_file_that_cannot_keep_is_passed_over_before_a_link_of_its_chain_is_read() {
    let scratch = Top::new();
    let net = with_net(&scratch);
    append_to(&net.join("fetch.rs"), "/*\n");
    fs::create_dir(net.join("fetch")).expect("the directory is made");
    fs::write(net.join("fetch/plain.rs"), "fn plain() {}\n").expect("the file is written");
    assert_eq!(net_rules(&scratch.loaded()), (Vec::new(), Vec::new()));
}

#[test]
fn a_macro_call_ahead_of_a_unit_test_is_a_test_ahead_and_no_module() {
    const ITEM: &str = "macro_rules! unit_test { () => {}; }";
    let rows = [
        ("emits_a_test!();\n", (false, true)),
        ("mod early;\n", (true, false)),
        ("mod early {}\n", (true, false)),
        ("#[test]\nfn early() {}\n", (false, true)),
        ("mod early;\nemits_a_test!();\n", (true, true)),
        ("fn helper() {}\n", (false, false)),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (above, places) in rows {
        let items = super::unit_tests(Path::new("a.rs"), &format!("{above}{ITEM}"))
            .expect("the text reads");
        let read: Vec<(bool, bool)> = items
            .iter()
            .map(|item| (item.after_module, item.after_test))
            .collect();
        found.push((above, read));
        expected.push((above, vec![places]));
    }
    assert_eq!(found, expected);
}

#[test]
fn an_inner_attribute_that_is_no_gate_leaves_a_keeper_a_holder_and_the_root_as_they_are() {
    const ITEM: &str = "macro_rules! unit_test { () => {}; }";
    let rows = [
        "#![allow(dead_code)]\n",
        "#![doc = \"A line.\"]\n",
        "#![expect(unused, reason = \"a reason\")]\n#![rustfmt::skip]\n",
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for inner in rows {
        let whole = Ok(super::Build::Ordinary);
        found.push((
            inner,
            "a.rs",
            (shown_forms(&format!("{inner}{ITEM}")), Vec::new()),
        ));
        expected.push((inner, "a.rs", (vec![whole], Vec::new())));
        for file in ["client.rs", "fetch.rs", "mod.rs"] {
            let scratch = Top::new();
            let net = with_net(&scratch);
            let path = net.join(file);
            let source = fs::read_to_string(&path).expect("the source reads");
            fs::write(&path, format!("{inner}{source}")).expect("the source is written");
            let (cited, plants) = net_rules(&scratch.loaded());
            found.push((inner, file, (Vec::new(), [cited, plants].concat())));
            expected.push((inner, file, (Vec::new(), Vec::new())));
        }
    }
    assert_eq!(found, expected);
}

fn shown_forms(text: &str) -> Vec<Form> {
    selected(text)
        .into_iter()
        .map(|(_, form, _)| form)
        .collect()
}

const CELL_TREES: &str = "device/spdk/hardware_tests";
const SHOWN_TREES: &str = "crates/kestrike/src/storage/device/spdk/hardware_tests";
const CELL_MODULE: &str = "storage::device::spdk::hardware_tests::cell";
const GATED_MODULE: &str = "storage::device::spdk::hardware_tests::gated";
const BATCH_MODULE: &str = "storage::device::spdk::hardware_tests::batch";
const CELL_UNIT_TESTS: [&str; 5] = ["ordinary", "kestrike", "required", "cell_unit", "tests"];

/// `MOVED_CELL` names a synthetic test in `cell::state_tests`, which `cell_unit` builds.
const MOVED_CELL: &str =
    "storage::device::spdk::hardware_tests::cell::state_tests::a_case_no_source_defines";

/// `KEPT_GATED` names a synthetic test in `gated::crash`, which the library's target keeps.
const KEPT_GATED: &str =
    "storage::device::spdk::hardware_tests::gated::crash::a_case_no_record_names";

#[test]
fn a_tree_of_cell_unit_that_loses_its_unit_test_or_hands_it_elsewhere_is_a_problem() {
    let scratch = Top::new();
    let trees = with_storage(&scratch).join(CELL_TREES);
    assert_eq!(rule(&scratch, super::cell_unit_cited), [""; 0]);
    replace_in(
        &trees.join("cell/mod.rs"),
        "$crate::cell_unit_test! {",
        "$crate::library_unit_test! {",
    );
    replace_in(
        &trees.join("gated/mod.rs"),
        UNIT_TEST,
        "macro_rules! other_test {",
    );
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        [
            format!(
                "the unit_test! of {SHOWN_TREES}/cell/mod.rs hands its tests to another macro than cell_unit_test!"
            ),
            format!(
                "{SHOWN_TREES}/gated/mod.rs defines no unit_test! of the modules declared below it"
            ),
        ]
    );
}

#[test]
fn a_keeper_of_cell_unit_s_trees_that_hands_elsewhere_or_leaves_its_list_is_a_problem() {
    let scratch = Top::new();
    let trees = with_storage(&scratch).join(CELL_TREES);
    replace_in(
        &trees.join("cell/commands.rs"),
        "$crate::command_unit_test! {",
        "$crate::cell_unit_test! {",
    );
    replace_in(
        &trees.join("gated/crash.rs"),
        UNIT_TEST,
        "macro_rules! other_test {",
    );
    let state = trees.join("cell/state_tests.rs");
    let source = fs::read_to_string(&state).expect("the source reads");
    fs::write(&state, format!("{KEEPER}{source}")).expect("the source is written");
    let found = rule(&scratch, super::cell_unit_cited);
    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(
        found[0],
        format!(
            "the modules of {CELL_MODULE} that define their own unit_test! are ['binding/kinds.rs', 'commands.rs', 'measure.rs', 'merge.rs', 'plan_tests/composed/measure.rs', 'state_tests.rs'], not ['binding/kinds.rs', 'commands.rs', 'measure.rs', 'merge.rs', 'plan_tests/composed/measure.rs']"
        )
    );
    assert_eq!(
        found[1],
        format!(
            "the unit_test! of {SHOWN_TREES}/cell/commands.rs hands its tests to another macro than command_unit_test!"
        )
    );
    assert_eq!(
        found[2],
        format!(
            "the modules of {GATED_MODULE} that define their own unit_test! are ['commands.rs', 'late_completion/mod.rs'], not ['commands.rs', 'crash.rs', 'late_completion/mod.rs']"
        )
    );
}

#[test]
fn a_unit_test_beside_the_trees_of_cell_unit_is_a_problem_of_storage_unit_s_rule() {
    let scratch = Top::new();
    let trees = with_storage(&scratch).join(CELL_TREES);
    assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
    let beside = trees.join("warm_cycle.rs");
    let source = fs::read_to_string(&beside).expect("the source reads");
    fs::write(&beside, format!("{KEEPER}{source}")).expect("the source is written");
    let found = rule(&scratch, super::storage_unit_cited);
    assert_eq!(found.len(), 1, "{found:?}");
    let (held, expected) = found[0]
        .split_once(", not ")
        .expect("the problem names both lists");
    assert!(
        held.contains("'device/spdk/hardware_tests/warm_cycle.rs'")
            && !expected.contains("warm_cycle.rs")
            && !found[0].contains("hardware_tests/cell/")
            && !found[0].contains("hardware_tests/gated/"),
        "{found:?}"
    );
}

#[test]
fn a_tree_of_cell_unit_whose_mod_line_is_gone_or_gated_is_a_problem() {
    let scratch = Top::new();
    let holder = with_storage(&scratch).join("device/spdk/hardware_tests.rs");
    replace_in(&holder, "\nmod cell;\n", "\n#[cfg(loom)]\nmod cell;\n");
    replace_in(&holder, "\n#[cfg(test)]\nmod gated;\n", "\n");
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        [
            format!(
                "the tree {SHOWN_TREES}/cell/mod.rs has no mount this check reads: {SHOWN_TREES}.rs declares the keeper cell under attributes outside the forms this check reads"
            ),
            format!(
                "the tree {SHOWN_TREES}/gated/mod.rs has no mount this check reads: {SHOWN_TREES}.rs holds no mod line of the keeper gated"
            ),
        ]
    );
}

#[test]
fn a_name_that_reaches_a_test_of_cell_unit_in_another_target_than_its_own_is_a_problem() {
    const INVENTORY: &str = "scripts/test-inventory.json";
    type Change = fn(&mut Value);
    let witness = format!("{GATED_MODULE}::relay_tests");
    let rows: [(&str, Change, String); 8] = [
        (
            INVENTORY,
            |inventory| {
                let path = ["asan", "required", "kestrike", "tests"];
                push_name(inventory, &path, MOVED_CELL);
            },
            format!(
                "the library's asan tests in scripts/test-inventory.json name {MOVED_CELL}, which cell_unit builds"
            ),
        ),
        (
            "scripts/test-registry.json",
            |registry| {
                let mut row = first_row(registry, "miri", "kestrike").clone();
                set(&mut row, "id", MOVED_CELL);
                rows(registry).push(row);
            },
            format!(
                "the registry's miri row of {MOVED_CELL} binds a test of cell_unit to the library's target"
            ),
        ),
        (
            INVENTORY,
            |inventory| push_name(inventory, &CELL_UNIT_TESTS, KEPT_GATED),
            format!(
                "cell_unit's tests in scripts/test-inventory.json name {KEPT_GATED}, which the target does not build"
            ),
        ),
        (
            INVENTORY,
            |inventory| push_name(inventory, &CELL_UNIT_TESTS, MOVED_CELL),
            format!(
                "cell_unit's tests in scripts/test-inventory.json hold {MOVED_CELL}, which no record of the workspace job cites"
            ),
        ),
        (
            INVENTORY,
            |inventory| {
                let path = ["ordinary", "kestrike", "required", "kestrike", "tests"];
                push_name(inventory, &path, MOVED_CELL);
            },
            format!(
                "the library's tests in scripts/test-inventory.json name {MOVED_CELL}, which cell_unit builds"
            ),
        ),
        (
            INVENTORY,
            |inventory| {
                let path = ["ordinary", "kestrike", "required", "kestrike", "modules"];
                push_name(inventory, &path, &format!("{GATED_MODULE}::relay_tests"));
            },
            format!(
                "the library's modules in scripts/test-inventory.json name {witness}, which cell_unit builds"
            ),
        ),
        (
            INVENTORY,
            |inventory| {
                let path = ["ordinary", "kestrike", "required", "cell_unit", "modules"];
                push_name(inventory, &path, "storage");
            },
            format!(
                "cell_unit's modules in scripts/test-inventory.json are ['{BATCH_MODULE}', '{CELL_MODULE}', '{GATED_MODULE}', 'storage'], not ['{BATCH_MODULE}', '{CELL_MODULE}', '{GATED_MODULE}']"
            ),
        ),
        (
            INVENTORY,
            |inventory| push_name(inventory, &["miri_sweep", "tests"], MOVED_CELL),
            format!(
                "the test {MOVED_CELL} of {CELL_MODULE} that a lane runs in the library's target by name builds in cell_unit"
            ),
        ),
    ];
    for (file, change, problem) in rows {
        let scratch = Top::new();
        scratch.edit(file, change);
        assert_eq!(rule(&scratch, super::cell_unit_cited), [problem]);
    }
}

#[test]
fn a_cited_test_of_cell_unit_missing_from_its_entry_is_a_problem() {
    let scratch = Top::new();
    let cited = super::cited(&scratch.loaded());
    let dropped = committed_names(&CELL_UNIT_TESTS)
        .into_iter()
        .find(|test| cited.contains(&Text::from(test.as_str())))
        .expect("a cited cell_unit test");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Array(tests) = at_mut(inventory, &CELL_UNIT_TESTS) {
            tests.retain(|test| !matches!(test, Value::String(name) if *name == dropped.as_str()));
        }
    });
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        [format!(
            "the cited test {dropped} of cell_unit is missing from cell_unit's tests in scripts/test-inventory.json"
        )]
    );
}

#[test]
fn a_catalog_that_cites_no_test_of_cell_unit_is_a_problem() {
    let scratch = Top::new();
    scratch.edit("verification/obligations.json", |catalog| {
        records(catalog).retain(|record| {
            let text = json::indented_in_order(record);
            ![BATCH_MODULE, CELL_MODULE, GATED_MODULE]
                .iter()
                .any(|module| text.contains(&format!("{module}::")))
        });
    });
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Array(tests) = at_mut(inventory, &CELL_UNIT_TESTS) {
            tests.clear();
        }
        push_name(inventory, &CELL_UNIT_TESTS, MOVED_CELL);
    });
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        [
            "no test of cell_unit is cited by a record of the workspace job".to_owned(),
            format!(
                "cell_unit's tests in scripts/test-inventory.json hold {MOVED_CELL}, which no record of the workspace job cites"
            ),
        ]
    );
}

#[test]
fn a_command_s_row_of_cell_unit_that_is_gone_or_differs_from_its_row_of_kestrike_is_a_problem() {
    let owner = format!("{CELL_MODULE}::commands::owner");
    let twin = |row: &Value| {
        field(row, "cfg") == "ordinary"
            && field(row, "target") == "cell_unit"
            && field(row, "id") == owner
    };
    let gone = format!(
        "the registry's ordinary row of {owner} in kestrike has no row of its class and cause in cell_unit"
    );
    let stray = format!(
        "the registry's ordinary row of {owner} in cell_unit has no row of its class and cause in kestrike"
    );
    let scratch = Top::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        rows(registry).retain(|row| !twin(row));
    });
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        std::slice::from_ref(&gone)
    );
    for member in ["class", "cause"] {
        let scratch = Top::new();
        scratch.edit("scripts/test-registry.json", |registry| {
            let row = rows(registry)
                .iter_mut()
                .find(|row| twin(row))
                .expect("the command's row of cell_unit");
            let other = if member == "class" {
                "hardware-privileged"
            } else {
                "another cause"
            };
            set(row, member, other);
        });
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [gone.clone(), stray.clone()],
            "{member}"
        );
    }
    assert_eq!(rule(&Top::new(), super::registry_causes), [""; 0]);
}

#[test]
fn a_plant_whose_proof_cell_unit_builds_names_that_target() {
    let scratch = Top::new();
    let moved = format!("{GATED_MODULE}::relay_tests::a_case");
    let command = format!("{CELL_MODULE}::commands::a_case");
    let kept = format!("{GATED_MODULE}::crash::a_case");
    write_plants(
        &scratch,
        &[
            ("a-net", "net::client::tests::a_case", None),
            ("b-cell", MOVED_CELL, Some("cell_unit")),
            ("c-unnamed", &moved, None),
            ("d-command", &command, Some("cell_unit")),
            ("e-kept", &kept, None),
            ("f-storage", MOVED_CELL, Some("storage_unit")),
        ],
    );
    assert_eq!(
        rule(&scratch, super::plant_targets),
        [
            format!(
                "the plant c-unnamed names another test target than the one that builds its proof {moved}"
            ),
            format!(
                "the plant d-command names another test target than the one that builds its proof {command}"
            ),
            format!(
                "the plant f-storage names another test target than the one that builds its proof {MOVED_CELL}"
            ),
        ]
    );
}

fn name_cell_unit(inventory: &mut Value, modules: &[&str]) {
    let held = ["asan", "required", "cell_unit", "modules"];
    *at_mut(inventory, &held) = super::strings_value(modules);
}

#[test]
fn an_asan_entry_whose_witness_of_failover_unit_leaves_out_a_tree_of_the_target_is_a_problem() {
    const REFUSAL: &str = "the asan entry's witnesses of failover_unit are other than \
                           {'modules': ['failover', 'host'], 'tests': []}";
    let held = ["asan", "required", "failover_unit", "modules"];
    let scratch = Top::new();
    assert_eq!(rule(&scratch, super::asan_entry), [""; 0]);
    let rows: [&[&str]; 4] = [
        &["failover"],
        &["host"],
        &["host", "failover"],
        &["failover", "host", "storage"],
    ];
    for modules in rows {
        scratch.edit("scripts/test-inventory.json", |inventory| {
            *at_mut(inventory, &held) = super::strings_value(modules);
        });
        assert_eq!(rule(&scratch, super::asan_entry), [REFUSAL], "{modules:?}");
    }
}

#[test]
fn an_asan_entry_whose_targets_differ_from_the_sanitized_unit_test_targets_is_a_problem() {
    const PAST: &str =
        "the asan entry's targets past spdk_sys are other than Kestrike's unit-test targets";
    let scratch = Top::new();
    assert_eq!(rule(&scratch, super::asan_entry), [""; 0]);
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Array(targets) = at_mut(inventory, &["asan", "targets"]) {
            targets.retain(|target| !matches!(target, Value::String(name) if *name == "cell_unit"));
        }
        if let Value::Object(required) = at_mut(inventory, &["asan", "required"]) {
            required.remove("cell_unit");
        }
    });
    let found = rule(&scratch, super::asan_entry);
    assert!(found.iter().any(|problem| problem == PAST), "{found:?}");
    let scratch = Top::new();
    scratch.edit("scripts/test-inventory.json", |inventory| {
        let path = ["ordinary", "kestrike", "unit_tests"];
        if let Value::Array(targets) = at_mut(inventory, &path) {
            targets
                .retain(|target| !matches!(target, Value::String(name) if *name == "storage_unit"));
        }
    });
    assert_eq!(rule(&scratch, super::asan_entry), [PAST]);
}

/// For `cell_unit`, the three-tree diagnostics form the comparison baseline. Each other list adds
/// `refusal` as its only new diagnostic.
#[test]
fn an_asan_entry_that_names_cell_unit_with_other_modules_than_the_target_s_three_trees_is_a_problem()
 {
    const ABOVE: &str = "storage::device::spdk::hardware_tests";
    const IO2: &str = "storage::device::spdk::hardware_tests::io2";
    let refusal = format!(
        "the asan entry's witnesses of cell_unit are other than \
         {{'modules': ['{BATCH_MODULE}', '{CELL_MODULE}', '{GATED_MODULE}'], 'tests': []}}"
    );
    let scratch = Top::new();
    let problems_with = |modules: &[&str]| {
        scratch.edit("scripts/test-inventory.json", |inventory| {
            name_cell_unit(inventory, modules);
        });
        let mut found = rule(&scratch, super::asan_entry);
        found.sort();
        found
    };
    let whole = problems_with(&[BATCH_MODULE, CELL_MODULE, GATED_MODULE]);
    assert!(!whole.contains(&refusal), "{whole:?}");
    let mut refused = whole.clone();
    refused.push(refusal.clone());
    refused.sort();
    let rows: [&[&str]; 10] = [
        &[CELL_MODULE, GATED_MODULE],
        &[BATCH_MODULE, GATED_MODULE],
        &[BATCH_MODULE, CELL_MODULE],
        &[ABOVE],
        &[ABOVE, BATCH_MODULE, CELL_MODULE],
        &[BATCH_MODULE, CELL_MODULE, IO2],
        &[BATCH_MODULE, CELL_MODULE, GATED_MODULE, IO2],
        &[ABOVE, BATCH_MODULE, CELL_MODULE, GATED_MODULE],
        &[CELL_MODULE, BATCH_MODULE, GATED_MODULE],
        &[BATCH_MODULE, GATED_MODULE, CELL_MODULE],
    ];
    for modules in rows {
        assert_eq!(problems_with(modules), refused, "{modules:?}");
    }
    problems_with(&[BATCH_MODULE, CELL_MODULE, GATED_MODULE]);
    let tests = ["asan", "required", "cell_unit", "tests"];
    let absent = format!("{CELL_MODULE}::a_test_no_source_defines");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_name(inventory, &tests, &absent);
    });
    let mut named = rule(&scratch, super::asan_entry);
    named.sort();
    assert_eq!(named, refused, "{absent}");
    let mut err = Vec::new();
    let (code, _) = checked(&scratch.scratch.0, &mut err);
    let printed = String::from_utf8_lossy(&err);
    let line = format!("select-tests: {refusal}");
    assert!(
        code == 2 && printed.lines().any(|printed| printed == line),
        "{code}: {printed}"
    );
}

#[test]
fn a_command_module_of_the_batch_or_gated_tree_no_lane_names_is_a_problem() {
    for (module, keeper) in [(BATCH_MODULE, "judged"), (GATED_MODULE, "crash")] {
        let scratch = Top::new();
        scratch.edit("scripts/test-registry.json", |registry| {
            let kept = format!("{module}::{keeper}::");
            rows(registry).retain(|row| {
                !(field(row, "cfg") == "ordinary" && field(row, "id").starts_with(&kept))
            });
        });
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [format!(
                "the module {module}::{keeper}:: of {module} keeps its tests in the library's target and no lane names one there"
            )]
        );
    }
}

const NESTED: [&str; 2] = [
    "storage::device::spdk::hardware_tests::cell::binding::kinds::tests::a_case_no_source_defines",
    "storage::device::spdk::hardware_tests::cell::measure::recovery_tests::a_case_no_source_defines",
];

#[test]
fn a_citation_of_a_test_in_a_module_below_a_command_module_is_cell_unit_s() {
    const INVENTORY: &str = "scripts/test-inventory.json";
    let library = ["ordinary", "kestrike", "required", "kestrike", "tests"];
    for nested in NESTED {
        let scratch = Top::new();
        scratch.edit(INVENTORY, |inventory| {
            push_name(inventory, &CELL_UNIT_TESTS, nested);
        });
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [format!(
                "cell_unit's tests in scripts/test-inventory.json hold {nested}, which no record of the workspace job cites"
            )]
        );
        let scratch = Top::new();
        scratch.edit(INVENTORY, |inventory| {
            push_name(inventory, &library, nested);
        });
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [format!(
                "the library's tests in scripts/test-inventory.json name {nested}, which cell_unit builds"
            )]
        );
        let scratch = Top::new();
        scratch.edit("scripts/test-registry.json", |registry| {
            let mut row = first_row(registry, "miri", "kestrike").clone();
            set(&mut row, "id", nested);
            rows(registry).push(row);
        });
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [format!(
                "the registry's miri row of {nested} binds a test of cell_unit to the library's target"
            )]
        );
    }
}

#[test]
fn a_plant_whose_proof_stands_below_a_command_module_names_cell_unit_and_a_command_s_names_none() {
    let command = format!("{CELL_MODULE}::measure::measure");
    let scratch = Top::new();
    write_plants(
        &scratch,
        &[
            ("a-net", "net::client::tests::a_case", None),
            ("b-nested", NESTED[0], Some("cell_unit")),
            ("c-nested-unnamed", NESTED[1], None),
            ("c-nested-other", NESTED[1], Some("cell_unit")),
            ("c-nested-other-unnamed", NESTED[0], None),
            ("d-command", &command, None),
            ("e-command-named", &command, Some("cell_unit")),
        ],
    );
    assert_eq!(
        rule(&scratch, super::plant_targets),
        [
            format!(
                "the plant c-nested-other-unnamed names another test target than the one that builds its proof {}",
                NESTED[0]
            ),
            format!(
                "the plant c-nested-unnamed names another test target than the one that builds its proof {}",
                NESTED[1]
            ),
            format!(
                "the plant e-command-named names another test target than the one that builds its proof {command}"
            ),
        ]
    );
}

#[test]
fn a_mod_item_below_a_command_module_s_unit_test_is_a_problem() {
    let scratch = Top::new();
    let trees = with_storage(&scratch).join(CELL_TREES);
    assert_eq!(rule(&scratch, super::cell_unit_cited), [""; 0]);
    let commands = trees.join("cell/commands.rs");
    let source = fs::read_to_string(&commands).expect("the source reads");
    fs::write(&commands, format!("{source}\nmod stray_tests;\n")).expect("the source is written");
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        [format!(
            "the unit_test! of {SHOWN_TREES}/cell/commands.rs stands above a mod item, whose tests the library's target and cell_unit would both build"
        )]
    );
}

const LISTED_CALLERS: [&str; 7] = [
    "batch/judged.rs",
    "batch/measure.rs",
    "cell/commands.rs",
    "cell/measure.rs",
    "cell/merge.rs",
    "gated/commands.rs",
    "gated/crash.rs",
];

fn call_ended(file: &str, ender: &str) -> String {
    format!(
        "the unit_test! of {SHOWN_TREES}/{file} stands above a call of the macro thread_local, and the macro's exemption ended at {SHOWN_TREES}/{ender}: the check then takes the call as one whose expansion can declare a module, whose tests the library's target and cell_unit would both build"
    )
}

#[test]
fn an_item_macro_call_below_a_command_module_s_unit_test_that_can_declare_a_module_is_a_problem() {
    let rows: [(&str, &[&str]); 8] = [
        ("include!(\"stray_tests.rs\");\n", &["cell/commands.rs"]),
        (
            "stray_modules! { mod stray_tests; }\n",
            &["cell/commands.rs"],
        ),
        ("crate::stray_modules!();\n", &["cell/commands.rs"]),
        (
            "thread_local! { mod stray_tests; }\n",
            &["cell/commands.rs"],
        ),
        (
            "thread_local! { static STRAY: ::core::cell::Cell<u8> = const { ::core::cell::Cell::new(0) }; }\n",
            &[],
        ),
        (
            "macro_rules! thread_local { () => { mod stray_tests; }; }\nthread_local! {}\n",
            &LISTED_CALLERS,
        ),
        (
            "use crate::stray_modules as thread_local;\nthread_local! {}\n",
            &LISTED_CALLERS,
        ),
        (
            "fn stray() {\n    wrap! { macro_rules! other { () => {}; } }\n}\n",
            &LISTED_CALLERS,
        ),
    ];
    for (planted, refused) in rows {
        let scratch = Top::new();
        let trees = with_storage(&scratch).join(CELL_TREES);
        assert_eq!(rule(&scratch, super::cell_unit_cited), [""; 0]);
        let commands = trees.join("cell/commands.rs");
        let source = fs::read_to_string(&commands).expect("the source reads");
        fs::write(&commands, format!("{source}\n{planted}")).expect("the source is written");
        let expected: Vec<String> = refused
            .iter()
            .map(|file| match refused.len() {
                1 => format!(
                    "the unit_test! of {SHOWN_TREES}/{file} stands above an item macro call whose expansion can declare a module, whose tests the library's target and cell_unit would both build"
                ),
                _ => call_ended(file, "cell/commands.rs"),
            })
            .collect();
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            expected,
            "{planted}"
        );
    }
}

#[test]
fn a_command_module_below_three_links_of_its_tree_is_held_to_each_form_the_check_refuses() {
    const COMPOSED: &str = "cell/plan_tests/composed";
    let keeper = format!("{COMPOSED}/measure.rs");
    let below = |words: &str| format!("the unit_test! of {SHOWN_TREES}/{keeper}{words}");
    let unmounted = |holder: &str, name: &str| {
        format!(
            "the keeper {SHOWN_TREES}/{keeper} has no mount this check reads: {SHOWN_TREES}/{holder} declares the keeper {name}{}",
            super::UNREAD_LINE
        )
    };
    let callers = |own: String, ender: &str| {
        let caller = |file: &&str| call_ended(file, ender);
        let (batch, later) = LISTED_CALLERS.split_at(2);
        let mut expected: Vec<String> = batch.iter().map(caller).collect();
        expected.push(own);
        expected.extend(later.iter().map(caller));
        expected
    };
    let inner = "#![path = \"moved\"]\n";
    let appended = |planted: &'static str| (keeper.clone(), "", planted);
    let rows = [
        (
            appended("mod stray_tests;\n"),
            vec![below(super::MODULE_BELOW)],
        ),
        (
            appended("thread_local! { mod stray_tests; }\n"),
            vec![below(super::CALL_BELOW)],
        ),
        (
            (format!("{COMPOSED}/mod.rs"), inner, ""),
            callers(
                unmounted(&format!("{COMPOSED}/mod.rs"), "measure"),
                &format!("{COMPOSED}/mod.rs"),
            ),
        ),
        (
            ("cell/plan_tests.rs".to_owned(), inner, ""),
            callers(
                unmounted("cell/plan_tests.rs", "composed"),
                "cell/plan_tests.rs",
            ),
        ),
    ];
    for ((file, ahead, behind), expected) in rows {
        let scratch = Top::new();
        let trees = with_storage(&scratch).join(CELL_TREES);
        assert_eq!(rule(&scratch, super::cell_unit_cited), [""; 0]);
        let path = trees.join(&file);
        let source = fs::read_to_string(&path).expect("the source reads");
        fs::write(&path, format!("{ahead}{source}\n{behind}")).expect("the source is written");
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            expected,
            "{file}: {ahead}{behind}"
        );
    }
    let scratch = Top::new();
    let trees = with_storage(&scratch).join(CELL_TREES);
    let elsewhere = scratch.scratch.0.join("elsewhere");
    fs::create_dir(&elsewhere).expect("the directory is made");
    symlink(&elsewhere, trees.join(COMPOSED).join("linked")).expect("the link is made");
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        callers(
            format!("{SHOWN_TREES}/{COMPOSED}/linked{}", super::LINKED),
            &format!("{COMPOSED}/linked"),
        )
    );
    let scratch = Top::new();
    let trees = with_storage(&scratch).join(CELL_TREES);
    let marked = format!("#[cfg(test)]\n{KEEPER}#[test]\nfn a_case() {{}}\n");
    fs::write(trees.join(COMPOSED).join("kept.inc"), marked).expect("the file is written");
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        [format!(
            "{SHOWN_TREES}/{COMPOSED}/kept.inc{}",
            super::OTHER_NAME
        )]
    );
}

#[test]
fn a_command_module_s_unit_test_behind_a_test_or_in_an_inline_module_is_a_problem() {
    const ROOT: &str = "#[cfg(test)]\nmacro_rules! unit_test {\n    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };\n}\n";
    let inline = |attribute: &str| {
        format!(
            "#[{attribute}]\nmod inner {{\n    macro_rules! unit_test {{\n        ($($test:tt)*) => {{ $crate::command_unit_test! {{ $($test)* }} }};\n    }}\n}}\n"
        )
    };
    let rows = [
        (
            format!("#[test]\nfn a_test_above_the_macro() {{}}\n{ROOT}"),
            " stands behind a test of its module",
        ),
        (
            inline("cfg(test)"),
            " stands in another module than the one whose tests it keeps",
        ),
    ];
    for (planted, words) in rows {
        let scratch = Top::new();
        let trees = with_storage(&scratch).join(CELL_TREES);
        assert_eq!(rule(&scratch, super::cell_unit_cited), [""; 0]);
        replace_in(&trees.join("cell/commands.rs"), ROOT, &planted);
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [format!(
                "the unit_test! of {SHOWN_TREES}/cell/commands.rs{words}"
            )],
            "{planted}"
        );
    }
}

#[test]
fn a_loom_guarded_unit_test_on_a_command_module_is_refused_for_its_build() {
    const ROOT: &str = "#[cfg(test)]\nmacro_rules! unit_test {\n    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };\n}\n";
    const GUARDED: &str = "#[cfg(all(test, loom))]\nmod inner {\n    macro_rules! unit_test {\n        ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };\n    }\n}\n";
    for (tree, file) in [
        ("batch", "judged.rs"),
        ("cell", "commands.rs"),
        ("gated", "commands.rs"),
    ] {
        let scratch = Top::new();
        let trees = with_storage(&scratch).join(CELL_TREES);
        assert_eq!(rule(&scratch, super::cell_unit_cited), [""; 0]);
        let path = trees.join(tree).join(file);
        let source = fs::read_to_string(&path).expect("the source reads");
        let root = if source.contains(ROOT) {
            ROOT
        } else {
            ROOT.strip_prefix("#[cfg(test)]\n").expect("the attribute")
        };
        replace_in(&path, root, GUARDED);
        let shown = format!("the unit_test! of {SHOWN_TREES}/{tree}/{file}");
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [
                format!("{shown} stands in another module than the one whose tests it keeps"),
                format!(
                    "{shown} stands in a module of another build than the one that compiles its tests"
                ),
            ],
            "{tree}/{file}"
        );
    }
}

#[test]
fn the_bare_name_of_a_tree_of_cell_unit_is_a_name_the_target_builds() {
    const INVENTORY: &str = "scripts/test-inventory.json";
    let lists = [
        (
            "the library's tests",
            &["ordinary", "kestrike", "required", "kestrike", "tests"][..],
        ),
        (
            "the library's asan tests",
            &["asan", "required", "kestrike", "tests"],
        ),
    ];
    let roots = [BATCH_MODULE, CELL_MODULE, GATED_MODULE];
    let trees: Vec<&str> = super::CELL_UNIT.iter().map(|tree| tree.module).collect();
    assert_eq!(trees, roots);
    for (tree, root) in super::CELL_UNIT.iter().zip(roots) {
        let prefixes = tree.prefixes();
        assert!(prefixes.names_tree(&Text::from(root)), "{root}");
        assert!(!prefixes.builds(&Text::from(root)), "{root}");
        let beside = format!("{root}_beside");
        assert!(
            !prefixes.names_tree(&Text::from(beside.as_str())),
            "{beside}"
        );
        for (list, path) in lists {
            let scratch = Top::new();
            scratch.edit(INVENTORY, |inventory| push_name(inventory, path, root));
            assert_eq!(
                rule(&scratch, super::cell_unit_cited),
                [format!(
                    "{list} in scripts/test-inventory.json name {root}, which cell_unit builds"
                )],
                "{root}"
            );
        }
    }
}

#[test]
fn a_command_s_own_name_is_a_problem_of_both_of_the_library_s_test_lists() {
    const INVENTORY: &str = "scripts/test-inventory.json";
    let lists = [
        (
            "the library's tests",
            &["ordinary", "kestrike", "required", "kestrike", "tests"][..],
        ),
        (
            "the library's asan tests",
            &["asan", "required", "kestrike", "tests"],
        ),
    ];
    let commands = [
        format!("{BATCH_MODULE}::judged::a_case_no_source_defines"),
        format!("{CELL_MODULE}::commands::a_case_no_source_defines"),
        format!("{GATED_MODULE}::commands::a_case_no_source_defines"),
    ];
    for command in &commands {
        for (list, path) in lists {
            let named = |test: &str| {
                format!("{list} in scripts/test-inventory.json name {test}, which cell_unit builds")
            };
            let scratch = Top::new();
            scratch.edit(INVENTORY, |inventory| {
                push_name(inventory, path, command);
            });
            assert_eq!(
                rule(&scratch, super::cell_unit_cited),
                [named(command)],
                "{list}: {command}"
            );
            let nested = command.replace("::a_case", "::tests::a_case");
            let scratch = Top::new();
            scratch.edit(INVENTORY, |inventory| {
                push_name(inventory, path, &nested);
            });
            assert_eq!(
                rule(&scratch, super::cell_unit_cited),
                [named(&nested)],
                "{list}: {nested}"
            );
        }
    }
}

#[test]
fn a_command_s_asan_row_of_cell_unit_is_held_to_a_source_attribute_as_its_ordinary_row_is_not() {
    let owner = format!("{CELL_MODULE}::commands::owner");
    let scratch = Top::new();
    scratch.edit("scripts/test-inventory.json", |inventory| {
        name_cell_unit(inventory, &[BATCH_MODULE, CELL_MODULE, GATED_MODULE]);
    });
    assert_eq!(rule(&scratch, super::registry_causes), [""; 0]);
    let mut cause = String::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        let twin = rows(registry)
            .iter_mut()
            .find(|row| {
                field(row, "cfg") == "ordinary"
                    && field(row, "target") == "cell_unit"
                    && field(row, "id") == owner
            })
            .expect("the command's row of cell_unit");
        cause = field(twin, "cause").to_owned();
        set(twin, "cfg", "asan");
    });
    let shown = Text::from(cause.as_str()).repr();
    assert_eq!(
        rule(&scratch, super::registry_causes),
        [format!(
            "ordinary: the registry's cause {shown} of owner repeats no source ignore attribute"
        )]
    );
}

#[test]
fn a_library_module_witness_at_or_below_a_tree_of_cell_unit_is_a_problem() {
    let path = ["ordinary", "kestrike", "required", "kestrike", "modules"];
    for witness in [
        CELL_MODULE.to_owned(),
        format!("{CELL_MODULE}::commands"),
        BATCH_MODULE.to_owned(),
    ] {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", |inventory| {
            push_name(inventory, &path, &witness);
        });
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [format!(
                "the library's modules in scripts/test-inventory.json name {witness}, which cell_unit builds"
            )]
        );
    }
    let scratch = Top::new();
    scratch.edit("scripts/test-inventory.json", |inventory| {
        push_name(inventory, &path, "storage::device::spdk::hardware_tests");
    });
    assert_eq!(rule(&scratch, super::cell_unit_cited), [""; 0]);
}

#[test]
fn a_command_the_library_keeps_stands_in_neither_of_the_library_s_test_lists() {
    let lists: [(&[&str], &str); 2] = [
        (
            &["ordinary", "kestrike", "required", "kestrike", "tests"],
            "the library's tests",
        ),
        (
            &["asan", "required", "kestrike", "tests"],
            "the library's asan tests",
        ),
    ];
    for (path, list) in lists {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", |inventory| {
            push_name(inventory, path, KEPT_GATED);
        });
        assert_eq!(
            rule(&scratch, super::cell_unit_cited),
            [format!(
                "{list} in scripts/test-inventory.json name {KEPT_GATED}, which cell_unit builds"
            )],
            "{path:?}"
        );
    }
}

#[test]
fn a_unit_test_in_the_io2_trees_is_a_problem_of_storage_unit_s_rule() {
    const ROOT: &str = "macro_rules! unit_test {\n    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };\n}\n";
    for file in ["io2/mod.rs", "io2/measure.rs", "io2_journal/mod.rs"] {
        let scratch = Top::new();
        let trees = with_storage(&scratch).join(CELL_TREES);
        assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
        let path = trees.join(file);
        let source = fs::read_to_string(&path).expect("the source reads");
        assert!(!source.contains(UNIT_TEST), "{file}");
        fs::write(&path, format!("{ROOT}{source}")).expect("the source is written");
        let found = rule(&scratch, super::storage_unit_cited);
        assert_eq!(found.len(), 1, "{found:?}");
        let (held, expected) = found[0]
            .split_once(", not ")
            .expect("the problem names both lists");
        let shown = format!("'device/spdk/hardware_tests/{file}'");
        assert!(
            held.contains(&shown) && !expected.contains(&shown),
            "{found:?}"
        );
    }
}

#[test]
fn a_root_macro_of_cell_unit_in_a_file_of_the_io2_trees_is_a_problem() {
    const LAID: &str = "which the start tree its module is laid over does not define";
    const BESIDE: &str =
        "a root macro of cell_unit, and its module's tests build in the library's target";
    let rows = [
        ("io2/mod.rs", "cell_unit_test", LAID),
        ("io2/measure.rs", "command_unit_test", LAID),
        ("io2/cell_form.start.rs", "command_unit_test", LAID),
        ("io2_ceiling/driver.rs", "cell_unit_test", BESIDE),
        ("io2_journal/mod.rs", "cell_unit_test", BESIDE),
        ("io2_journal/ops_tests.rs", "cell_unit_test", BESIDE),
    ];
    for (file, name, reason) in rows {
        let scratch = Top::new();
        let trees = with_storage(&scratch).join(CELL_TREES);
        assert_eq!(rule(&scratch, super::laid_roots), [""; 0]);
        let path = trees.join(file);
        let source = fs::read_to_string(&path).expect("the source reads");
        let root = format!(
            "macro_rules! unit_test {{\n    ($($test:tt)*) => {{ $crate::{name}! {{ $($test)* }} }};\n}}\n"
        );
        fs::write(&path, format!("{source}\n{root}")).expect("the source is written");
        assert_eq!(
            rule(&scratch, super::laid_roots),
            [format!("{SHOWN_TREES}/{file} names {name}!, {reason}")]
        );
    }
    let scratch = Top::new();
    let trees = with_storage(&scratch).join(CELL_TREES);
    let stand = trees.join("io2/stand.rs");
    let source = fs::read_to_string(&stand).expect("the source reads");
    let passed = "const NAMED: &str = \"cell_unit_test command_unit_test\";\nmacro_rules! unit_test {\n    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };\n}\n";
    fs::write(&stand, format!("{source}\n{passed}")).expect("the source is written");
    let beside = trees.join("warm_cycle.rs");
    let source = fs::read_to_string(&beside).expect("the source reads");
    fs::write(&beside, format!("{source}\ncrate::cell_unit_test! {{}}\n"))
        .expect("the source is written");
    assert_eq!(rule(&scratch, super::laid_roots), [""; 0]);
}

#[test]
fn the_laid_directories_are_the_modules_of_the_baseline_executor_s_kinds() {
    use crate::rust_tokens::{Kind, LiteralKind};
    let path = top().join("crates/kestrike-tools/src/tools/baseline_executor/kind.rs");
    let text = fs::read_to_string(&path).expect("the kinds' source reads");
    let tokens = super::tokens_of(&path, &text).expect("the kinds' source lexes");
    let mut modules = Vec::new();
    for window in tokens.entries().windows(3) {
        let [field, colon, value] = window else {
            continue;
        };
        let named = matches!(field.kind(), Kind::Ident { .. }) && &text[field.range()] == "module";
        let assigned = matches!(colon.kind(), Kind::Punct) && &text[colon.range()] == ":";
        let Kind::Literal {
            kind: LiteralKind::Str,
            content: Some(content),
        } = value.kind()
        else {
            continue;
        };
        if named && assigned {
            modules.push(text[content.clone()].to_owned());
        }
    }
    assert!(
        !modules.is_empty(),
        "premise: a kind of the baseline executor names its module"
    );
    let laid: Vec<String> = (super::LAID.iter())
        .map(|tree| format!("crates/kestrike/src/{tree}"))
        .collect();
    assert_eq!(
        laid, modules,
        "each kind's module of the baseline executor, which it lays over the start tree, is a laid \
         directory of the rule, and the rule lists no other"
    );
    let reasons: Vec<&str> = (super::LAID_TREES.iter())
        .filter(|(trees, _)| trees.iter().eq(super::LAID.iter()))
        .map(|(_, reason)| *reason)
        .collect();
    assert_eq!(
        reasons,
        ["!, which the start tree its module is laid over does not define"],
        "the laid directories stand in one row of the rule's table, beside the start tree's reason"
    );
}

const FAILOVER_UNIT_TESTS: [&str; 5] =
    ["ordinary", "kestrike", "required", "failover_unit", "tests"];

/// A name in a module of `host`, which `failover_unit` builds. No source defines a test of this
/// name, no record cites it and no list of the committed inventory names it.
const HOSTED: &str = "host::serve_tests::a_case_no_source_defines";

/// `unread_in` is the refusal of `name`, a path of `file`, the lane script or the keyops driver, that
/// neither a declaration nor a command explains.
fn unread_in(file: &str, name: &str) -> String {
    format!(
        "{file} names {name} outside a Cargo test command and a declaration that this check reads"
    )
}

/// `no_close` is the refusal of the lane script's list `name`, whose close the check does not see.
fn no_close(name: &str) -> String {
    format!("scripts/rust-lane.sh opens the list {name} and shows this check no close of it")
}

/// `twice` is the refusal of an assignment with `=` behind an earlier one of `name` in the lane script.
fn twice(name: &str) -> String {
    format!("scripts/rust-lane.sh declares {name} a second time with =")
}

/// The routing case of `failover_unit`'s second tree. On the checkout, [`super::Split::routing`]
/// reads `host/mod.rs` as the root that hands the tests of `host` to `failover_unit`, finds no
/// problem, and `failover_unit`'s committed entry lists each test of `host` that a record of the
/// workspace job cites. On a tree whose `host/mod.rs` defines no `unit_test!`, where the tests of
/// `host` build in the library's target, the routing is the root's problem and this case fails.
#[test]
fn the_checkout_hands_the_tests_of_host_to_failover_unit() {
    let scratch = Top::new();
    let loaded = scratch.loaded();
    let placed = super::library_placed(&loaded).expect("the names read");
    let routing = match super::HOST.routing(&loaded, &placed) {
        Ok(Ok(routing)) => routing,
        Ok(Err(problem)) => panic!("{problem}"),
        Err(error) => panic!("{}", super::problem_of(&error)),
    };
    assert_eq!(shown(&routing.problems), [""; 0]);
    assert!(routing.builds(&Text::from(HOSTED)));
    assert!(!routing.builds(&Text::from("failover::route_tests::a_case")));
    let hosted: Vec<String> = routing
        .cited
        .iter()
        .filter(|test| routing.builds(test))
        .map(ToString::to_string)
        .collect();
    assert!(
        !hosted.is_empty(),
        "a record of the workspace job cites a test of host"
    );
    let entry = committed_names(&FAILOVER_UNIT_TESTS);
    let missing: Vec<&String> = hosted.iter().filter(|test| !entry.contains(test)).collect();
    assert_eq!(missing, Vec::<&String>::new());
    assert_eq!(rule(&scratch, super::host_cited), [""; 0]);
    assert_eq!(rule(&scratch, super::failover_unit_cited), [""; 0]);
}

#[test]
fn a_host_root_that_loses_its_unit_test_or_misplaces_it_is_a_problem() {
    const ROOT: &str = "crates/kestrike/src/host/mod.rs";
    const GUARDED: &str = "#[cfg(test)]\nmacro_rules! unit_test {";
    let rows = [
        (
            UNIT_TEST,
            "macro_rules! other_test {".to_owned(),
            format!("{ROOT} defines no unit_test! of the modules declared below it"),
        ),
        (
            "$crate::failover_unit_test! {",
            "$crate::library_unit_test! {".to_owned(),
            format!(
                "the unit_test! of {ROOT} hands its tests to another macro than failover_unit_test!"
            ),
        ),
        (
            GUARDED,
            format!("mod early {{}}\n{GUARDED}"),
            format!("{ROOT} declares a module above its unit_test!"),
        ),
        (
            GUARDED,
            format!("#[test]\nfn early() {{}}\n{GUARDED}"),
            format!("the unit_test! of {ROOT} stands behind a test of its module"),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (text, by, problem) in rows {
        let scratch = Top::new();
        let host = with_module(&scratch, "host");
        assert_eq!(rule(&scratch, super::host_cited), [""; 0]);
        replace_in(&host.join("mod.rs"), text, &by);
        found.push((by.clone(), rule(&scratch, super::host_cited)));
        expected.push((by, vec![problem]));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_file_of_host_that_defines_its_own_unit_test_is_a_problem() {
    let scratch = Top::new();
    let host = with_module(&scratch, "host");
    append_to(&host.join("exit_tests.rs"), KEEPER);
    assert_eq!(
        rule(&scratch, super::host_cited),
        [
            "the modules of host that define their own unit_test! are ['exit_tests.rs', 'link_model.rs'], not ['link_model.rs']"
        ]
    );
}

/// A change of one committed document of a scratch top.
type Change = Box<dyn Fn(&mut Value)>;
/// A document, a change of it and the one problem a rule gives behind the change.
type Placed = (&'static str, Change, String);
/// A document, a change of it and the problems a rule gives behind the change.
type Row = (&'static str, Change, Vec<String>);
/// The problems of each row of a table, by the row's place.
type Read = Vec<(usize, Vec<String>)>;

/// `placements` gives each place that puts a name in the library's target, with the problem the
/// rule of `tree` gives for it where `target` builds the name: a lane's list, the Miri lane's
/// tests, the test of one of its controls, an entry of the orderings record, an `ordinary`, a
/// `miri` and an `asan` row of the registry, a hardware profile, and the library's `tests`,
/// `modules` and asan `tests` in the inventory. `name` is a test of `tree` that `target` builds,
/// and `module` a module of such tests.
fn placements(name: &'static str, module: &'static str, tree: &str, target: &str) -> Vec<Placed> {
    const INVENTORY: &str = "scripts/test-inventory.json";
    const REGISTRY: &str = "scripts/test-registry.json";
    let named = format!(
        "the test {name} of {tree} that a lane runs in the library's target by name builds in {target}"
    );
    let library = |list: &str, held: &str| {
        format!("the library's {list} in {INVENTORY} name {held}, which {target} builds")
    };
    let row = |cfg: &'static str| -> Change {
        Box::new(move |registry| {
            let mut row = first_row(registry, cfg, "kestrike").clone();
            set(&mut row, "id", name);
            rows(registry).push(row);
        })
    };
    let bound = |cfg: &str| {
        format!(
            "the registry's {cfg} row of {name} binds a test of {target} to the library's target"
        )
    };
    let pushed = |path: &'static [&'static str], held: &'static str| -> Change {
        Box::new(move |inventory| push_name(inventory, path, held))
    };
    let profile: Change = Box::new(move |profiles| {
        let path = ["profiles", "clockbound-host", "roles", "host", "cases"];
        let Value::Array(cases) = at_mut(profiles, &path) else {
            panic!("the role holds its cases");
        };
        let mut case = cases[0].clone();
        set(&mut case, "id", name);
        cases.push(case);
    });
    let control: Change = Box::new(move |inventory| {
        let Value::Array(controls) = at_mut(inventory, &["miri", "controls"]) else {
            panic!("the Miri lane holds its controls");
        };
        let mut control = controls[0].clone();
        set(&mut control, "test", name);
        controls.push(control);
    });
    let ordering: Change = Box::new(move |orderings| {
        let Value::Array(rows) = at_mut(orderings, &["rows"]) else {
            panic!("the record holds its rows");
        };
        let Value::Object(row) = &mut rows[0] else {
            panic!("a row of the record is an object");
        };
        let killed = format!(r#"[{{"lane": "loom", "tests": ["{name}"]}}]"#);
        row.insert("kill", parsed(&killed));
    });
    let library_tests = &["ordinary", "kestrike", "required", "kestrike", "tests"];
    let library_modules = &["ordinary", "kestrike", "required", "kestrike", "modules"];
    vec![
        (
            INVENTORY,
            pushed(&["miri_sweep", "tests"], name),
            named.clone(),
        ),
        (INVENTORY, pushed(&["miri", "tests"], name), named.clone()),
        (INVENTORY, control, named.clone()),
        (
            "verification/orderings/expected.json",
            ordering,
            named.clone(),
        ),
        (REGISTRY, row("ordinary"), named.clone()),
        (REGISTRY, row("miri"), bound("miri")),
        (REGISTRY, row("asan"), bound("asan")),
        ("scripts/hardware-profiles.json", profile, named),
        (
            INVENTORY,
            pushed(library_tests, name),
            library("tests", name),
        ),
        (
            INVENTORY,
            pushed(library_modules, module),
            library("modules", module),
        ),
        (
            INVENTORY,
            pushed(&["asan", "required", "kestrike", "tests"], name),
            library("asan tests", name),
        ),
    ]
}

/// `placed` applies each row's change to a scratch top of its own and returns the problems `rule`
/// gives there beside the problems the row expects.
fn placed(rows: Vec<Row>, rule: super::Rule) -> (Read, Read) {
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (at, (file, change, problems)) in rows.into_iter().enumerate() {
        let scratch = Top::new();
        own_copy(&scratch, "verification/barriers");
        own_copy(&scratch, "verification/orderings");
        scratch.edit(file, |value| change(value));
        found.push((
            at,
            shown(&rule(&scratch.loaded()).expect("the rule reads its inputs")),
        ));
        expected.push((at, problems));
    }
    (found, expected)
}

/// A lane's list, a control of the Miri lane, the orderings record, a registry row, a hardware
/// profile and the library's lists of the inventory each place a name in the library's target,
/// which builds no test of `host`.
#[test]
fn a_name_that_places_a_test_of_host_in_the_library_s_target_is_a_problem() {
    let mut rows: Vec<_> = placements(HOSTED, "host::serve_tests", "host", "failover_unit")
        .into_iter()
        .map(|(file, change, problem)| (file, change, vec![problem]))
        .collect();
    rows.push((
        "scripts/test-inventory.json",
        Box::new(|inventory| {
            let path = ["ordinary", "kestrike", "required", "kestrike", "modules"];
            push_name(inventory, &path, "host");
        }),
        vec!["the library's modules in scripts/test-inventory.json name host, which failover_unit builds".to_owned()],
    ));
    let (found, expected) = placed(rows, super::host_cited);
    assert_eq!(found, expected);
}

#[test]
fn a_name_that_places_a_test_of_failover_unit_s_own_tree_in_the_library_s_target_is_a_problem() {
    const MOVED: &str = "failover::lease_tests::a_case_no_source_defines";
    let rows: Vec<_> = placements(MOVED, "failover::lease_tests", "failover", "failover_unit")
        .into_iter()
        .map(|(file, change, problem)| (file, change, vec![problem]))
        .collect();
    let (found, expected) = placed(rows, super::failover_unit_cited);
    assert_eq!(found, expected);
}

/// A path of `host` in the lane script or the keyops driver that neither a declaration nor a
/// command explains is refused as such, in a further assignment of the script as in a further
/// constant of the driver, though the library's target builds no test of `host`.
#[test]
fn a_test_of_host_named_in_the_lane_script_or_the_keyops_driver_is_a_problem() {
    let rows = [
        ("scripts/rust-lane.sh", format!("MOUNT_EXTRA={HOSTED}\n")),
        (
            "crates/kestrike-tools/src/quint_check/keyops.rs",
            format!("const EXTRA: &str = \"{HOSTED}\";\n"),
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, named) in rows {
        let scratch = Top::new();
        with_storage(&scratch);
        assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0], "{file}");
        append_to(&scratch.scratch.0.join(file), &named);
        found.push((file, rule(&scratch, super::storage_unit_cited)));
        expected.push((file, vec![unread_in(file, HOSTED)]));
    }
    assert_eq!(found, expected);
}

/// The library's target builds no test of `host`, so the readers of the lane script and of the
/// keyops driver take a path of `host` at every depth: the root filter, a module, a module filter
/// that ends in `::` and a test directly under `host`, in an append to the lane's list of filters
/// as in any other word. Each row holds its selector on a line of its own, ahead of the script's
/// dispatch of the lanes or behind the driver's
/// last line. A filter of the lane's list is refused with the target that builds it, and a path of any
/// other line as one that no command explains. Quotes that split the path on a line of no command hide
/// none of it. The readers' left
/// boundary stands: `host` behind another segment or inside a longer word starts no path of the tree.
#[test]
fn a_short_selector_of_host_in_the_lane_script_or_the_keyops_driver_is_a_problem() {
    const SCRIPT: &str = "scripts/rust-lane.sh";
    const DRIVER: &str = "crates/kestrike-tools/src/quint_check/keyops.rs";
    let direct = "host::a_case_no_source_defines";
    let rows = [
        (
            SCRIPT,
            "TSAN_FILTERS+=(host::exit_tests::)\n".to_owned(),
            Some("host::exit_tests::"),
        ),
        (
            SCRIPT,
            "TSAN_FILTERS+=(host::)\n".to_owned(),
            Some("host::"),
        ),
        (SCRIPT, format!("MOUNT_EXTRA={direct}\n"), Some(direct)),
        (
            DRIVER,
            format!("const EXTRA: &str = \"{direct}\";\n"),
            Some(direct),
        ),
        (
            SCRIPT,
            "MOUNT_EXTRA=host::exit_tests\n".to_owned(),
            Some("host::exit_tests"),
        ),
        (
            SCRIPT,
            "MOUNT_EXTRA='host'::exit_tests\n".to_owned(),
            Some("host::exit_tests"),
        ),
        (
            SCRIPT,
            "MOUNT_EXTRA=host::r#type\n".to_owned(),
            Some("host::r#type"),
        ),
        (
            SCRIPT,
            "MOUNT_EXTRA=bind::host::batch_tests::a_case\n".to_owned(),
            None,
        ),
        (SCRIPT, "MOUNT_EXTRA=localhost::a_case\n".to_owned(), None),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, text, captured) in rows {
        let scratch = Top::new();
        let problems = if file == DRIVER {
            with_storage(&scratch);
            append_to(&scratch.scratch.0.join(file), &text);
            rule(&scratch, super::storage_unit_cited)
        } else {
            judged(&text)
        };
        let refused = captured.map(|name| {
            if text.starts_with("TSAN_FILTERS") {
                format!(
                    "the test {name} of host that a lane runs in the library's target by name builds in failover_unit"
                )
            } else {
                unread_in(file, name)
            }
        });
        found.push((text.clone(), problems));
        expected.push((text, Vec::from_iter(refused)));
    }
    assert_eq!(found, expected);
}

/// The lane script's reader ends each line at its comment. A name of `host` behind a `#` that
/// starts a shell word outside quotes is no name a lane runs, and the same name in the
/// assignment's value of that line is one. A `#` inside quotes, inside a word, inside a parameter
/// expansion or behind a parenthesis starts no comment, so the name behind it is read.
#[test]
fn a_name_of_host_in_a_trailing_comment_of_a_lane_script_line_is_no_name_a_lane_runs() {
    let rows = [
        (
            format!("MOUNT_EXTRA=1 # {HOSTED} runs in failover_unit\n"),
            false,
        ),
        (
            format!("MOUNT_EXTRA={HOSTED} # the case runs in failover_unit\n"),
            true,
        ),
        (format!("MOUNT_EXTRA=\"a # {HOSTED}\"\n"), true),
        (format!("MOUNT_EXTRA=x#{HOSTED}\n"), true),
        (format!("x=${{y/ #/}} MOUNT_EXTRA={HOSTED}\n"), true),
        (format!("code=${{line%% #*}} MOUNT_EXTRA={HOSTED}\n"), true),
        (
            format!("[[ $line =~ ^[[:space:]]*(#.*)?$ ]] && MOUNT_EXTRA={HOSTED}\n"),
            true,
        ),
        (format!("x=$(true)#{HOSTED}\n"), true),
    ];
    let (found, expected) = lane_lines(rows);
    assert_eq!(found, expected);
}

/// A documentation case is no test of the package's unit and integration test targets: rustdoc
/// builds it from the library's sources, and a Cargo command with `--doc` as its own option runs
/// such cases alone. The lane script's reader so leaves a path unread as such a case's name, on a
/// line of either of two forms alone, which the comment of [`super::documented`] states whole. One
/// is the lane's `step` line with its deadline and its command's word, `test`, any plain words,
/// `--doc` and plain words to the line's end, the path among them, where no word ahead of that
/// `--doc` is `--` or `--doc`. The other is a literal entry of a list: a quoted text that holds a
/// Rust source file's path, a space, a hyphen, a space, the path, a colon and a count, on its line
/// alone, or with the list's name and `=(` glued ahead of it, `)` glued behind it, or both. A line
/// whose code holds the text `--lib` anywhere has neither form. The rule is one for both trees, so
/// a path of `storage` on a line of either form is unread as well.
///
/// Each row holds one line, or two where the second uses or continues the first. The rows but
/// those of `consumed` and the two that name a test of `storage` stand in one script, where `PATH`
/// is a test name of the row's own; each of these others has a script of its own. The row of the
/// form of the lane's step `lab-doc` alone keeps `host::lab`, the name that the step has in the
/// lane. The first table says of each line whether its path is read. A path that is read is refused:
/// where `PLACED` stands in its place, the line's command or its declaration explains it, so the
/// refusal names the target that builds it, and where `PATH` does, no command explains it.
///
/// The rows of `read` up to the one with the word `--=oops` hold a line that the reader follows
/// otherwise than Bash: a quote, a line's end, a `#` that starts no comment behind a form that the
/// reader does not follow, and that word, which is no separator. Each other row of `read` stands for one part
/// of a form, which it breaks. Bash hands the path of many of them to a test executable; the
/// others, as the quoted path, the quoted `--doc` and the array as `[*]`, hold a part of the form
/// and show no path that passed wrongly. The row with a path ahead of `--doc` holds a second one
/// behind it, inside an option's value, which stays unread. The two rows with a `;` glued behind a
/// quoted text break two parts at once, the text around the entry and the word's marks.
///
/// `unread` holds the head of the lane's `doctests` step, an entry in single quotes with a
/// `$` that expands nothing, and an entry that opens a list, stands alone and closes one. `undated` is
/// a documentation step of the kernel
/// package with no deadline, which `place` refuses in words of its own.
///
/// An array in the command's place is one that the script assigns once, by a bare `NAME=(` and a list
/// that is a Cargo
/// command up to its word `cargo`. The lane's own `lab_rustdoc` is, through two arrays more, and an
/// assignment of it in a comment is none. Each of
/// the last eight rows of `read` has an array that is none: one holds a `--` behind its `cargo test`,
/// where Bash hands the path to the test executable, one gets those words by a second assignment,
/// one gets a `--` as an element whose subscript holds brackets of its own,
/// one ends in itself, one opens with an assignment and no `env`, where Bash takes the expanded
/// word for the command's name, one is filled by `read` with the word `echo`, beside which the script
/// holds the text `docword[(cargo)]` and no assignment of the array, one holds an option of `env`
/// behind an assignment, where `env` takes `-u` for the command's name, and one is only added to.
///
/// A line that assigns `TSAN_FILTERS[3]` puts a value in the place of a filter of the lane's list, so
/// it takes a refusal of its own beside the one of its path.
///
/// `consumed` holds seven lines, each judged in a script alone, whose path reaches no
/// documentation run: an option, a word or an expansion takes `--doc` on the way, or a later
/// command cuts the path out of a counted text. Bash hands the path of the first, `placed`, to a
/// command that runs it in the target that builds it, so the reader takes the path with that
/// command's reach and no rule reports it. Each of the others is reported.
#[test]
fn a_path_that_names_a_documentation_case_in_the_lane_script_is_no_name_a_lane_runs() {
    let step = "step extra deadline 1m cargo test -p kestrike";
    let entry = "crates/kestrike/src/host/serve.rs -";
    let rows = [
        (format!("{step} --doc -- a_filter {HOSTED}\n"), false),
        (format!("{step} --lib -- PLACED # --doc x\n"), true),
        (format!("{step} -- PLACED --doc x\n"), true),
        (
            format!("{step} --document-private-items -- PLACED\n"),
            true,
        ),
        (format!("{step} --lib \"a --doc b {HOSTED}\"\n"), true),
        (
            format!("{step} --doc -- a_filter; {step} --lib -- {HOSTED}\n"),
            true,
        ),
        (format!("{step} --lib -- PLACED\n"), true),
        (
            format!("LABEL=${{LABEL:- --doc }} {step} --lib -- {HOSTED}\n"),
            true,
        ),
        (format!("{step} --lib -- -- --doc {HOSTED}\n"), true),
        (format!("{step} --lib -- tag\\ --doc PLACED\n"), true),
        (format!(" --doc b\" {HOSTED}\n"), true),
        (format!("EXTRA_CASES=(\"{entry} {HOSTED}:1\")\n"), false),
        (format!("cases=('x.rs - {HOSTED}')\n"), true),
        (
            format!("EXTRA_CASES=(\"a case of the lab - {HOSTED}:1\")\n"),
            true,
        ),
        (format!("{step} --lib -- {entry} {HOSTED}:1\n"), true),
        (
            "step --doc cargo test -p kestrike --lib -- PLACED\n".to_owned(),
            true,
        ),
        (
            "LABEL=tag\\ --doc cargo test -p kestrike --lib -- PLACED\n".to_owned(),
            true,
        ),
        (
            format!("cargo test -p kestrike --lib $'--' $'--' --doc {HOSTED}\n"),
            true,
        ),
        (
            format!("cargo test -p kestrike --lib $(printf '%.0s%s' --doc {HOSTED})\n"),
            true,
        ),
        (
            format!(
                "s='a b.rs - {HOSTED}:1'; s=${{s%:*}}; cargo test -p kestrike --lib -- \"${{s##* }}\"\n"
            ),
            true,
        ),
        (
            format!("cargo test -p kestrike --lib << --doc -- {HOSTED}\n"),
            true,
        ),
        (format!("EXTRA_CASES=(\"{entry} {HOSTED}:1')\n"), true),
        ("TSAN_FILTERS+=(tag\\ --doc PLACED)\n".to_owned(), true),
        (format!("{step} tag\\ --doc {HOSTED}\n"), true),
        (
            "LABEL=tag\\ --doc cargo test -p kestrike -- PLACED\n".to_owned(),
            true,
        ),
        (
            format!("TSAN_FILTERS+=($(printf '%.0s%s' --doc {HOSTED}))\n"),
            true,
        ),
        (
            format!("TSAN_FILTERS+=($(printf '%.0s%.0s%s' test --doc {HOSTED}))\n"),
            true,
        ),
        (
            format!("{step} $(printf '%.0s%.0s%s' test --doc {HOSTED})\n"),
            true,
        ),
        (
            format!("step x deadline 1m \"${{build[@]}}\" --doc {HOSTED}\n"),
            true,
        ),
        (
            "TSAN_FILTERS+=(step --doc cargo test -p kestrike -- PLACED)\n".to_owned(),
            true,
        ),
        (
            format!("TSAN_FILTERS+=(cargo test -p kestrike $'--' $'--' --doc {HOSTED})\n"),
            true,
        ),
        (
            format!("TSAN_FILTERS+=(cargo test -p kestrike $(printf '%.0s%s' --doc {HOSTED}))\n"),
            true,
        ),
        (
            format!("TSAN_FILTERS+=(cargo test -p kestrike << --doc -- {HOSTED})\n"),
            true,
        ),
        (
            "step lab-doc deadline 1m \"${lab_rustdoc[@]}\" test --locked -p kestrike --doc -- host::lab lab_client LabStop\n"
                .to_owned(),
            false,
        ),
    ];
    let refused = |name: &str, ran: &str| {
        format!("the test {name} of host that a lane runs in {ran} by name builds in failover_unit")
    };
    let unexplained = |name: &str| unread_in(super::LANE_SCRIPT, name);
    let standing = rows.map(|(line, read)| (line.replace(HOSTED, "PATH"), read));
    let read = [
        "step a deadline 1m cargo test -p kestrike <<< $'it\\'s' -- test --doc PATH\n",
        "step a deadline 1m cargo test -p kestrike --lib -- \\\n  test --doc PATH\n",
        "[[ $mode =~ ^(--doc|#) ]] || step unit deadline 1m cargo test -p kestrike --lib -- PATH\n",
        "[[ $mode == @(--doc|#) ]] || step unit deadline 1m cargo test -p kestrike --lib -- PATH\n",
        "step a deadline 1m cargo test -p kestrike --lib `echo -- # x` PATH\n",
        "label=${y:-\"}\" #a}; step a deadline 1m cargo test -p kestrike --lib -- PATH\n",
        "label=\"${mode%\"} #\"}\"; step a deadline 1m cargo test -p kestrike --lib -- PATH\n",
        "seen[a #b]=1; step a deadline 1m cargo test -p kestrike --lib -- PATH\n",
        "step smoke deadline 1m env RUN_LABEL=\"$(git log -1 --format=\"build #%h\")\" cargo test -p kestrike --lib -- PATH\n",
        "step smoke deadline 1m env RUN_LABEL=\"`git log -1 --format=\"build #%h\"`\" cargo test -p kestrike --lib -- PATH\n",
        "step exits deadline 1m cargo test -p kestrike --test storage_unit <<< $'it\\'s #x' -- --skip --doc PATH\n",
        "step extra cargo test -p kestrike --doc --=oops --skip PATH\n",
        "set a deadline 1m cargo test -p kestrike --doc PATH\ncargo test -p kestrike --lib -- \"${!#}\"\n",
        "set -- a cargo test -p kestrike --lib -- --\nstep \"$@\" deadline 1m cargo test -p kestrike --doc PATH\n",
        "step a env -u cargo test -p kestrike --doc PATH\n",
        "set -- 1m cargo test -p kestrike --lib -- --\nstep a deadline \"$@\" cargo test -p kestrike --doc PATH\n",
        "build='cargo test -p kestrike --lib -- --'\nstep a deadline 1m ${build[@]} test --doc PATH\n",
        "step a deadline 1m env test --doc PATH\n",
        "step a deadline 1m \"${lab_rustdoc[*]}\" test --doc PATH\n",
        "NIGHTLY='stable test -p kestrike --lib -- --'\nstep a deadline 1m cargo +$NIGHTLY test --doc PATH\n",
        "set -- stable test -p kestrike --lib -- --\nstep a deadline 1m cargo \"+$@\" test --doc PATH\n",
        "build=(cargo test -p kestrike --lib --)\nstep a deadline 1m \"${build[@]}\" \"+$NIGHTLY\" test --doc PATH\n",
        "step a deadline 1m cargo run test --doc PATH\n",
        "step a deadline 1m cargo \"+$NIGHTLY\" run --doc PATH\n",
        "step a deadline 1m \"${build[@]}\" --skip --doc PATH\n",
        "set -- --lib -- --\nstep a deadline 1m cargo test -p kestrike \"$@\" --doc PATH\n",
        "step a deadline 1m cargo test -p kestrike \"--\" --doc PLACED\n",
        "step a deadline 1m cargo test -p kestrike \\-- --doc PLACED\n",
        "step a deadline 1m cargo test -p kestrike {--,--nocapture} test --skip --doc PATH\n",
        "step a deadline 1m cargo test -p kestrike -- --doc PLACED\n",
        "step a deadline 1m cargo test -p kestrike PATH --doc --target-dir=target/host::serve_tests::beside\n",
        "step --doc deadline 1m cargo test -p kestrike --doc PATH\n",
        "step extra deadline 1m cargo test -p kestrike --lib --doc PATH\n",
        "step a deadline 1m cargo test -p kestrike --doc PATH --lib\n",
        "step a deadline 1m cargo test -p kestrike --doc x; cargo test -p kestrike -- PATH\n",
        "step a deadline 1m cargo test -p kestrike --doc \"PATH\"\n",
        "step a deadline 1m cargo test -p kestrike --doc PATH;TSAN_FILTERS[3]=$_\n",
        "step a deadline 1m cargo test -p kestrike --doc PATH ; TSAN_FILTERS[3]=$_\n",
        "s=(\"x.rs - PATH:1\") ; s=${s%:*} ; cargo test -p kestrike -- \"${s##* }\"\n",
        "s='x.rs - PATH:1'\ns=${s%:*}; cargo test -p kestrike --lib -- \"${s##* }\"\n",
        "x=(\"a\");s=\"x.rs - PATH:1\"\ns=${s%:*}; cargo test -p kestrike --lib -- \"${s##* }\"\n",
        "EXTRA_CASES=(\"a\"\"x.rs - PATH:1\")\n",
        "EXTRA_CASES=(\"$lab.rs - PATH:1\")\n",
        "EXTRA_CASES=(\"`echo soak`/lab.rs - PATH:1\")\n",
        "EXTRA_CASES=(\"a--lib.rs - PATH:1\")\n",
        "EXTRA_CASES=(\"x.rs - PATH:\")\n",
        "EXTRA_CASES=(\"x.rs - PATH:one\")\n",
        "EXTRA_CASES=(\"x.rs - PATH:1\")tail\n",
        "EXTRA_CASES=(\"x.rs - PATH:1\");extra_cases\n",
        "step a deadline 1m cargo \"+$\" test --doc PATH\n",
        "step a deadline 1m \"${[@]}\" test --doc PATH\n",
        "step a deadline 1m cargo \"+$NIGHTLY\" test -p kestrike \"--\" --skip --doc PATH\n",
        "step a deadline 1m \"${build[@]}\" test -p kestrike \"--\" --skip --doc PATH\n",
        "step a deadline 1m cargo test -p kestrike \"--doc\" PATH\n",
        "step a deadline 1m cargo test -p kestrike \\--doc PATH\n",
        "EXTRA_CASES=(\"cost$/x.rs - PATH:1\")\n",
        "EXTRA_CASES=(\"x-.rs - PATH:1\")\n",
        "EXTRA_CASES=(\"x.rs - a PATH:1\")\n",
        "EXTRA_CASES=(\"x.rs - PATH a:1\")\n",
        "held=(cargo test -p kestrike --lib --)\nstep a deadline 1m \"${held[@]}\" test --skip --doc PATH\n",
        "added=(cargo)\nadded+=(test -p kestrike --lib --)\nstep a deadline 1m \"${added[@]}\" test --skip --doc PATH\n",
        "nested=(cargo)\nnested[${#nested[@]}]=--\nstep a deadline 1m \"${nested[@]}\" test --skip --doc PATH\n",
        "ring=(env \"${ring[@]}\")\nstep a deadline 1m \"${ring[@]}\" test --doc PATH\n",
        "doc=(FLAG=on cargo)\nstep a deadline 1m \"${doc[@]}\" test --doc PATH\n",
        "read -r docword rest <<< 'echo docword[(cargo)]'\nstep a deadline 1m \"${docword[@]}\" test --doc PATH\n",
        "mixed=(env FLAG=on -u RUSTFLAGS cargo)\nstep a deadline 1m \"${mixed[@]}\" test --doc PATH\n",
        "grown+=(cargo)\nstep a deadline 1m \"${grown[@]}\" test --doc PATH\n",
    ];
    let unread = [
        "step doctests deadline 6m cargo \"+$NIGHTLY\" test --locked --doc PATH\n",
        "EXTRA_CASES=('cost$/x.rs - PATH:1')\n",
        "EXTRA_CASES=(\"x.rs - PATH:1\"\n",
        "\"x.rs - PATH:12\"\n",
        "\"x.rs - PATH:1\")\n",
    ];
    let undated = "step a cargo test -p kestrike --doc -- PATH\n";
    let rows = (standing.into_iter())
        .chain(read.map(|line| (line.to_owned(), true)))
        .chain(unread.map(|line| (line.to_owned(), false)))
        .chain([(undated.to_owned(), true)]);
    let (mut lines, mut expected, mut others) = (String::new(), Vec::new(), Vec::new());
    for (at, (line, read)) in rows.enumerate() {
        let name = format!("host::serve_tests::row_{at:02}");
        lines += &line.replace("PATH", &name).replace("PLACED", &name);
        if line.contains("PLACED") {
            expected.push(refused(&name, "the library's target"));
        } else if line == undated {
            others.push(refused(&name, "no test target"));
        } else if read {
            others.push(unexplained(&name));
        }
    }
    expected.extend(others);
    expected.extend([twice("TSAN_FILTERS"), twice("TSAN_FILTERS")]);
    let placed = "env -u test -u --doc cargo test -p kestrike --tests -- host::exit_tests::\n";
    let consumed = [
        (placed, None),
        (
            "cargo test -p kestrike --tests {--,--nocapture} test --skip --doc host::exit_tests::\n",
            Some("host::exit_tests::"),
        ),
        (
            "x= y=${x:- test --doc host::exit_tests::} z=${y:6} TSAN_FILTERS[3]=${z/--doc /}\n",
            Some("host::exit_tests::"),
        ),
        (
            "set \"--\" test --doc host::exit_tests::; shift 2; cargo test -p kestrike --tests -- \"$@\"\n",
            Some("host::exit_tests::"),
        ),
        (
            "test --doc = host::exit_tests:: || TSAN_FILTERS[3]=$_\n",
            Some("host::exit_tests::"),
        ),
        (
            ": test --doc host::exit_tests::; TSAN_FILTERS[3]=$_\n",
            Some("host::exit_tests::"),
        ),
        (
            "s='x.rs - host::exit_tests:1'; s=${s%:*}; cargo test -p kestrike --tests -- \"${s##* }\"\n",
            Some("host::exit_tests"),
        ),
    ];
    let reported = consumed.map(|(line, name)| {
        let problem = name.map(unexplained);
        let second = line
            .contains(" TSAN_FILTERS[3]=")
            .then(|| twice("TSAN_FILTERS"));
        (line, problem.into_iter().chain(second).collect::<Vec<_>>())
    });
    let scratch = Top::new();
    append_to(&scratch.scratch.0.join(super::LANE_SCRIPT), placed);
    let mut names = super::script_names(&scratch.scratch.0)
        .expect("the script reads")
        .0;
    names.retain(|name| name.file == super::LANE_SCRIPT);
    let last = names.pop().expect("the script holds a name");
    assert_eq!(
        (
            last.name,
            consumed.map(|(line, _)| (line, judged(line))),
            judged("# lab_rustdoc=(cargo)\n"),
            judged(&lines)
        ),
        (Text::from("host::exit_tests::"), reported, vec![], expected)
    );
    assert!(matches!(
        last.reach,
        super::Reach::Kernel { every: true, .. }
    ));
    for line in [
        format!("{step} --doc -- {MOVED}\n"),
        format!("EXTRA_CASES=(\"crates/kestrike/src/storage/hit.rs - {MOVED}:1\")\n"),
    ] {
        let scratch = Top::new();
        with_storage(&scratch);
        append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), &line);
        assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0], "{line}");
    }
}

/// `judged` puts `lines` into the lane script of a scratch top of its own, ahead of the dispatch of
/// the lanes, and returns what
/// [`super::host_cited`] gives there, and behind it what [`super::storage_unit_cited`] gives,
/// which holds the names that `place` refuses by itself.
fn judged(lines: &str) -> Vec<String> {
    let scratch = Top::new();
    put_ahead(&scratch.scratch.0.join(super::LANE_SCRIPT), lines);
    let loaded = scratch.loaded();
    let rules: [super::Rule; 2] = [super::host_cited, super::storage_unit_cited];
    let problems = |cited: super::Rule| shown(&cited(&loaded).expect("the rule reads its inputs"));
    rules.map(problems).concat()
}

/// `lane_lines` returns what [`judged`] gives for each row's line beside what the row expects: the
/// refusal of `HOSTED` as a path that no command explains where the row says the line's name is read,
/// and no problem where it says the name is unread.
fn lane_lines(rows: impl IntoIterator<Item = (String, bool)>) -> (Read, Read) {
    let refused = unread_in(super::LANE_SCRIPT, HOSTED);
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (at, (line, read)) in rows.into_iter().enumerate() {
        found.push((at, judged(&line)));
        expected.push((at, Vec::from_iter(read.then(|| refused.clone()))));
    }
    (found, expected)
}

/// The lane script's reader ends a line at a line feed. In a script whose every line feed has a
/// carriage return directly ahead of it, as a checkout that converts line endings writes it,
/// that carriage return is part of the line's end; there the reader parts from Bash, which keeps
/// it in the line. Every other carriage return is a character of its line, and so is each one of
/// a script in which a line feed has none ahead of it. One inside a quoted word closes no quote:
/// the `#` behind it in that word starts no comment, and the selector behind the word is read. A
/// comment behind the closed word still ends the line, and a carriage return ahead of the line
/// feed changes no name.
///
/// The second table holds the line ends of both kinds of script. A row marked `true` stands
/// in a copy of the lane script with a carriage return ahead of every line feed, and a row
/// marked `false` in the script as the checkout holds it, with line feeds alone. A row with a line
/// feed at its end stands ahead of the dispatch of the lanes, and the one with none is the script's
/// last line. A carriage
/// return that stays in its line is text: glued behind a closing `)`, where Bash reads
/// `NAME=(a)` with a carriage return behind it as one plain word and no list, in the last word of
/// a command, or taken by a backslash ahead of it. With the registry's rows of the keeper of
/// [`CHURN_CASE`] gone, a line that places the name leaves no problem, and a line that places it
/// nowhere leaves the keeper's problem and the refusal of the name.
/// - A list on one line that ends in CR LF is a declaration to the reader, as on a line that
///   ends in a line feed, where Bash, which keeps the carriage return, reads one plain word.
/// - A list left open over two lines that end in CR LF, whose closing `)` is a word of its own
///   on the second, is one declaration, as the same two lines are with line feeds.
/// - With two carriage returns ahead of the line feed, one belongs to the line's end and one
///   stays glued behind the `)`, so the line declares nothing. A reader that takes every
///   carriage return off a line's end reads a declaration there.
/// - As the script's last line, with a carriage return and no line feed behind it, the list
///   declares nothing, so it takes no refusal as a declaration behind the dispatch of its lane. A
///   reader that takes a carriage return off each piece of a split at line
///   feeds reads a declaration there.
/// - A backslash ahead of a line's end leaves the list with CR LF as it does with a line feed,
///   by the reader's own rule, which follows no backslash into the next line where Bash joins
///   the two: the list ends ahead of the backslash, and the name on the next line stands in no
///   declaration. A reader that takes the carriage return off a line's end behind a closing
///   parenthesis alone reads the backslash as taking the carriage return, the list as open and
///   the name as declared.
/// - A Cargo test command whose last word is the name places it where the line ends in CR LF as
///   every line of the script does. Behind the script of line feeds the same line makes a script
///   of mixed line ends: the carriage return is the commit's own, Bash hands the name on with
///   it, and the name is refused. A reader that takes a carriage return off every line that ends
///   in CR LF places the name there.
/// - The same command with `--list` as its last word runs no test and places nothing, with CR
///   LF as with a line feed. A reader that leaves the carriage return in a command's last word
///   reads no `--list` there and places the name.
/// - A carriage return inside a line that ends in CR LF stays in its line: the `#` behind it
///   starts no comment, and the name behind that is read and refused. A reader that takes
///   another carriage return off the line than the one ahead of the line feed reads a comment
///   there, and no name.
#[test]
fn a_carriage_return_in_a_lane_script_line_ends_no_line() {
    let rows = [
        (
            format!("label='build\rphase # a'; TSAN_FILTERS+=({HOSTED})\n"),
            true,
        ),
        (format!("label='build\rphase' # {HOSTED}\n"), false),
        (format!("MOUNT_EXTRA={HOSTED}\r\n"), true),
    ];
    let (found, expected) = lane_lines(rows);
    assert_eq!(found, expected);
    let unread = format!(
        "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
    );
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let refused = vec![unnamed, unread];
    let unseen = [&refused[..], &[no_close("TSAN_FILTERS")]].concat();
    let command = format!(
        "step extra deadline 1m cargo test --locked -p kestrike --lib -- --exact {CHURN_CASE}"
    );
    let lists = [
        (true, format!("TSAN_FILTERS+=({CHURN_CASE})\r\n"), vec![]),
        (
            true,
            format!("TSAN_FILTERS+=(\r\n{CHURN_CASE} )\r\n"),
            vec![],
        ),
        (false, format!("TSAN_FILTERS+=(\n{CHURN_CASE} )\n"), vec![]),
        (
            true,
            format!("TSAN_FILTERS+=({CHURN_CASE})\r\r\n"),
            refused.clone(),
        ),
        (
            true,
            format!("TSAN_FILTERS+=({CHURN_CASE})\r"),
            refused.clone(),
        ),
        (
            false,
            format!("TSAN_FILTERS+=(index:: \\\n{CHURN_CASE}\n)\n"),
            unseen.clone(),
        ),
        (
            true,
            format!("TSAN_FILTERS+=(index:: \\\r\n{CHURN_CASE}\r\n)\r\n"),
            unseen,
        ),
        (true, format!("{command}\r\n"), vec![]),
        (true, format!("{command} --list\r\n"), refused.clone()),
        (true, format!(" \r# {CHURN_CASE}\r\n"), refused.clone()),
        (false, format!("{command}\r\n"), refused),
    ];
    let found: Vec<_> = lists
        .iter()
        .map(|(converted, lines, _)| (*converted, lines.clone(), sole_lines(lines, *converted)))
        .collect();
    assert_eq!(found, lists);
}

/// `defined` asserts that `file`, a source below `crates`, defines the `fn` that `name` ends in: a
/// case that stands on a real test fails once the test leaves its file.
fn defined(file: &str, name: &str) {
    let source = fs::read_to_string(top().join("crates").join(file)).expect("the source reads");
    let test = name.rsplit("::").next().unwrap_or(name);
    assert!(source.contains(&format!("fn {test}()")), "{file}: {name}");
}

/// `commanded` appends to the lane script of a scratch top of its own one step that runs
/// `cargo test --locked` with `words`, and returns the problems of the four rules that judge a
/// name of the lane script: those of `failover_unit`, of `host`, of `storage_unit` and of
/// `cell_unit`.
fn commanded(words: &str) -> Vec<String> {
    let scratch = Top::new();
    let line = format!("step extra deadline 1m cargo test --locked {words}\n");
    append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), &line);
    let rules: [super::Rule; 4] = [
        super::failover_unit_cited,
        super::host_cited,
        super::storage_unit_cited,
        super::cell_unit_cited,
    ];
    rules
        .into_iter()
        .flat_map(|cited| rule(&scratch, cited))
        .collect()
}

/// A test of the keeper `crates/kestrike/src/storage/churn_tests.rs`, which the library's target
/// keeps. [`witnessed`] holds it to that file.
const CHURN_CASE: &str = "storage::churn_tests::pins_return_their_reader_records";

/// `sole_line` puts `line` into the lane script of a scratch top of its own, where the registry
/// holds no row of the keeper of [`CHURN_CASE`], and returns the problems of `storage_unit`'s
/// rule. A name of that keeper in `line` is then the one name a lane holds of it, so the
/// keeper's problem [`NO_LANE`] shows where the line answers for no keeper. The line stands ahead of
/// the dispatch of the lanes, where a lane reads a declaration, or as the script's last line where
/// no line feed ends it.
fn sole_line(line: &str) -> Vec<String> {
    sole_lines(line, false)
}

/// `sole_lines` gives for `lines` what [`sole_line`] gives for a line. Where `converted` is true
/// it first writes the scratch top's lane script with a carriage return ahead of every line
/// feed, as a checkout that converts line endings writes it.
fn sole_lines(lines: &str, converted: bool) -> Vec<String> {
    witnessed(|script| {
        if converted {
            let text = fs::read_to_string(script).expect("the script reads");
            let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
            fs::write(script, text).expect("the script is written");
        }
        if lines.ends_with('\n') {
            put_ahead(script, lines);
        } else {
            append_to(script, lines);
        }
    })
}

/// `sole_edit` gives for the lane script with `to` in the place of `from` what [`sole_line`] gives
/// for a line.
fn sole_edit(from: &str, to: &str) -> Vec<String> {
    witnessed(|script| replace_in(script, from, to))
}

/// `witnessed` lets `change` edit the lane script of a scratch top of its own, where the registry
/// holds no row of the keeper of [`CHURN_CASE`], and returns the problems of `storage_unit`'s rule.
fn witnessed(change: impl FnOnce(&Path)) -> Vec<String> {
    defined("kestrike/src/storage/churn_tests.rs", CHURN_CASE);
    let scratch = Top::new();
    scratch.edit("scripts/test-registry.json", |registry| {
        rows(registry).retain(|row| !field(row, "id").starts_with("storage::churn_tests::"));
    });
    change(&scratch.scratch.0.join("scripts/rust-lane.sh"));
    rule(&scratch, super::storage_unit_cited)
}

/// `sole_witness` returns what [`sole_line`] gives for one step that runs `cargo test --locked`
/// with `words`.
fn sole_witness(words: &str) -> Vec<String> {
    sole_line(&format!(
        "step extra deadline 1m cargo test --locked {words}\n"
    ))
}

/// A test of `host` that `crates/kestrike/src/host/exit_tests.rs` defines: `failover_unit` builds
/// it and the library's target does not.
const HOST_CASE: &str = "host::exit_tests::each_exit_kind_either_parks_or_ends_the_process";

/// A test of the keeper `crates/kestrike/src/storage/gate.rs`: the library's target builds it and
/// `storage_unit` does not.
const GATE_CASE: &str =
    "storage::gate::tests::contending_takers_and_waiters_never_overlap_and_see_each_other";

/// The reader takes a name with the package and the targets of its command. A test of `host` on a
/// command of the kernel package that selects `failover_unit`, the target that builds it, is
/// placed there, and no rule refuses it.
#[test]
fn a_test_of_host_on_a_command_that_selects_failover_unit_is_no_problem() {
    defined("kestrike/src/host/exit_tests.rs", HOST_CASE);
    let words = format!("-p kestrike --test failover_unit -- --exact {HOST_CASE}");
    assert_eq!(commanded(&words), [""; 0]);
}

/// A command of another package places no test in a target of the kernel package. The package
/// `sim-host` holds a module `host` with a test of its own, and a command of that package's
/// library that names the test is no placement of a kernel test of `host`. The package is read
/// by its whole name: a command of `kestrike-tools`, whose name opens with the kernel package's,
/// places no kernel test either.
#[test]
fn a_name_that_opens_host_on_a_command_of_another_package_is_no_problem() {
    let name = "host::tests::the_host_reports_capacity_and_distinct_nonces";
    defined("sim-host/src/host.rs", name);
    for package in ["sim-host", "kestrike-tools"] {
        let words = format!("-p {package} --lib -- --exact {name}");
        assert_eq!(commanded(&words), [""; 0], "{package}");
    }
}

/// A test that the library's target keeps runs in no other target. A command of the kernel
/// package that selects `storage_unit` alone and names a test of the keeper `gate.rs` selects no
/// test, so the name is refused with the target that builds it.
#[test]
fn a_keeper_s_test_on_a_command_that_selects_another_target_alone_is_a_problem() {
    defined("kestrike/src/storage/gate.rs", GATE_CASE);
    let words = format!("-p kestrike --test storage_unit -- --exact {GATE_CASE}");
    assert_eq!(
        commanded(&words),
        [format!(
            "the test {GATE_CASE} of storage that a lane runs in storage_unit by name builds in the library's target"
        )]
    );
}

/// The library's target builds no test of `host`, so the name that passes on a command of
/// `failover_unit` is refused on a command of the kernel package that selects the library's
/// target alone.
#[test]
fn a_test_of_host_on_a_command_that_selects_the_library_s_target_alone_is_a_problem() {
    defined("kestrike/src/host/exit_tests.rs", HOST_CASE);
    let words = format!("-p kestrike --lib -- --exact {HOST_CASE}");
    assert_eq!(
        commanded(&words),
        [format!(
            "the test {HOST_CASE} of host that a lane runs in the library's target by name builds in failover_unit"
        )]
    );
}

/// Cargo hands a name to the executable of each target its command selects, and the name runs
/// wherever one of them holds it. So a name is placed where one selected target builds it and
/// refused where none does: a test of `storage_unit` passes on a command of the library's target
/// and `storage_unit` and on one of `storage_unit` alone, and is refused on one of the library's
/// target alone. A keeper's test passes on that command of both by the library's target, which
/// the command names beside the test target, and a test of `host` passes on a command of two test
/// targets of which `failover_unit` alone builds it. A test of `cell_unit` is held the same way
/// by its own tree, and a filter above
/// the three trees selects tests of `cell_unit`; on a command of `failover_unit` alone that
/// filter is refused with the library's target and `cell_unit`, each named once though three
/// trees of `cell_unit` stand below it. A command of the measurement cell builds in the
/// library's target and in
/// `cell_unit`: its name passes on a command of either and is refused on one of `storage_unit`
/// alone, with both targets that build it.
#[test]
fn a_name_on_a_command_of_several_targets_is_held_to_the_ones_that_build_it() {
    const MOVED_CASE: &str =
        "storage::hit_tests::a_read_holds_its_lease_s_right_until_its_last_terminal";
    const COMMAND: &str = "storage::device::spdk::hardware_tests::cell::merge::merge";
    defined("kestrike/src/storage/hit_tests.rs", MOVED_CASE);
    defined("kestrike/src/storage/gate.rs", GATE_CASE);
    defined("kestrike/src/host/exit_tests.rs", HOST_CASE);
    defined(
        "kestrike/src/storage/device/spdk/hardware_tests/cell/merge.rs",
        COMMAND,
    );
    let moved = format!(
        "the test {MOVED_CASE} of storage that a lane runs in the library's target by name builds in storage_unit"
    );
    let command = format!(
        "the test {COMMAND} of {CELL_MODULE} that a lane runs in storage_unit by name builds in the library's target and cell_unit"
    );
    let tree = format!(
        "the test {CELL_MODULE} of {CELL_MODULE} that a lane runs in the library's target by name builds in cell_unit"
    );
    let rows = [
        (
            format!("-p kestrike --lib --test storage_unit -- --exact {MOVED_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --test storage_unit -- --exact {MOVED_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --exact {MOVED_CASE}"),
            vec![moved],
        ),
        (
            format!("-p kestrike --lib --test storage_unit -- --exact {GATE_CASE}"),
            vec![],
        ),
        (
            format!(
                "-p kestrike --test storage_unit --test failover_unit -- --exact {HOST_CASE}"
            ),
            vec![],
        ),
        (
            format!("-p kestrike --test cell_unit -- --exact {MOVED_CELL}"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --exact {MOVED_CELL}"),
            vec![format!(
                "the test {MOVED_CELL} of {CELL_MODULE} that a lane runs in the library's target by name builds in cell_unit"
            )],
        ),
        (
            "-p kestrike --test cell_unit -- storage::device::spdk::hardware_tests::".to_owned(),
            vec![],
        ),
        (
            "-p kestrike --test failover_unit -- storage::device::spdk::hardware_tests::"
                .to_owned(),
            vec![
                "the test storage::device::spdk::hardware_tests:: of storage that a lane runs in failover_unit by name builds in the library's target and cell_unit".to_owned(),
            ],
        ),
        (
            format!("-p kestrike --lib -- --ignored --exact {COMMAND}"),
            vec![],
        ),
        (
            format!("-p kestrike --test cell_unit -- --ignored --exact {COMMAND}"),
            vec![],
        ),
        (
            format!("-p kestrike --test storage_unit -- --ignored --exact {COMMAND}"),
            vec![command],
        ),
        (
            format!("-p kestrike --lib -- {CELL_MODULE}"),
            vec![tree.clone()],
        ),
        (
            format!("-p kestrike --lib -- --exact {CELL_MODULE}"),
            vec![tree],
        ),
        (
            format!("-p kestrike --lib -- {CELL_MODULE}::"),
            vec![format!(
                "the test {CELL_MODULE}:: of {CELL_MODULE} that a lane runs in the library's target by name builds in cell_unit"
            )],
        ),
        (
            format!("-p kestrike --test cell_unit -- {CELL_MODULE}"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- {CELL_MODULE}::plan_tests::"),
            vec![format!(
                "the test {CELL_MODULE}::plan_tests:: of {CELL_MODULE} that a lane runs in the library's target by name builds in cell_unit"
            )],
        ),
        (
            format!("-p kestrike --lib -- {GATED_MODULE}::crash::"),
            vec![format!(
                "the test {GATED_MODULE}::crash:: of {GATED_MODULE} that a lane runs in the library's target by name builds in cell_unit"
            )],
        ),
        (
            format!("-p kestrike --lib -- {BATCH_MODULE}::judged"),
            vec![format!(
                "the test {BATCH_MODULE}::judged of {BATCH_MODULE} that a lane runs in the library's target by name builds in cell_unit"
            )],
        ),
        (
            format!("-p kestrike --test cell_unit -- {CELL_MODULE}::plan_tests::"),
            vec![],
        ),
        (
            format!("-p kestrike --lib --test cell_unit -- {GATED_MODULE}::crash::"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --ignored {COMMAND}"),
            vec![],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(words, _)| (words.clone(), commanded(words)))
        .collect();
    assert_eq!(found, rows);
}

/// Cargo's `--tests` and `--all-targets` select the library's target and every test target of
/// the package, so a name on such a command is placed where one of them builds it: a test of
/// `host`, which `failover_unit` alone builds, passes on both, a test that `storage_unit` alone
/// builds and one that `cell_unit` alone builds pass as well, so the selection is every test
/// target and not one beside the library's, and a keeper's test passes by the
/// library's target. `--lib` selects the library's target alone, and so does a command that
/// names no target, since the reader lists no default targets of a package: the test of `host`
/// is refused on each. A test of a keeper that the Loom build alone compiles builds in no target
/// of a lane outside Loom and stays refused on a command of every test target.
#[test]
fn a_plural_target_selector_selects_every_test_target_beside_the_library_s() {
    const LOOM_CASE: &str = "storage::credit_model::two_returns_are_conserved_and_never_hidden";
    const MOVED_CASE: &str =
        "storage::hit_tests::a_read_holds_its_lease_s_right_until_its_last_terminal";
    defined("kestrike/src/host/exit_tests.rs", HOST_CASE);
    defined("kestrike/src/storage/gate.rs", GATE_CASE);
    defined("kestrike/src/storage/hit_tests.rs", MOVED_CASE);
    let in_library = vec![format!(
        "the test {HOST_CASE} of host that a lane runs in the library's target by name builds in failover_unit"
    )];
    let rows = [
        (
            format!("-p kestrike --tests -- --exact {HOST_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --all-targets -- --exact {HOST_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --tests -- --exact {MOVED_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --all-targets -- --exact {MOVED_CELL}"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --exact {HOST_CASE}"),
            in_library.clone(),
        ),
        (format!("-p kestrike -- --exact {HOST_CASE}"), in_library),
        (
            format!("-p kestrike --tests -- --exact {GATE_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --tests -- --exact {LOOM_CASE}"),
            vec![format!("the test {LOOM_CASE}{LOOM_ALONE}")],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(words, _)| (words.clone(), commanded(words)))
        .collect();
    assert_eq!(found, rows);
}

/// The reader takes a Cargo test command by its own words, from the word `cargo` on, with `test`
/// directly behind it or behind one toolchain word. A package
/// and a test target written with `=`, or inside quotes, are read as the bare ones behind a
/// blank. A whole word behind `--skip` is a name the command leaves out, so it places nothing,
/// while the filter beside it is judged; a blank behind a backslash splits no word, so `--skip`
/// inside such a word leaves out nothing, and inside double quotes a backslash ahead of `-` stays
/// in the word, so `"\--skip"` is a filter and leaves out nothing either. A name of the command
/// is a whole word behind its `--`. A blank inside quotes splits no word, so a path beside
/// another word inside one pair of quotes is no word of its own; a path behind `=` in an
/// option's word, also where the same path stands as a word of its own beside it, and a path
/// ahead of the `--` are no such word either. Each stands unexplained
/// and is refused as such, though its command selects the target
/// that builds it, and so is a filter beside a `--skip` with no `--exact`. Under `--exact` a name
/// is a test's whole name, so a
/// module filter is refused there as no test's name, on a command of the library's target and on
/// one of the target that builds the module. A keeper's module without the closing `::` is
/// judged there as a name and not as that module's filter: no keeper keeps a test of that name,
/// so it answers for no keeper and is refused on a command of the library's target. A filter
/// that is a keeper's module whole
/// selects no test of `storage_unit`. A command that names targets and neither the library's nor
/// a test target selects no unit-test executable, and a test of a keeper that the Loom build
/// alone compiles builds in no target of a lane outside Loom: each is refused with what the
/// command selects and what builds the name.
///
/// A name whose quotes or whose backslash split it inside a segment is the name that Bash hands on:
/// it is refused on a command of the library's target and placed on one of the target that builds
/// it, as its plain spelling is. A name in quotes is read once, and not a second time from the line
/// as written. In a word with an expansion glued to a quote the path that the
/// written text shows is refused.
///
/// A name that its command runs no test of by the tests' `#[ignore]` attributes is refused
/// ahead of its placement: an ignored test's whole name, with and without `--exact`, on a command
/// that holds neither `--ignored` nor `--include-ignored`, and under `--ignored` a name that no
/// ignored test has or holds. Either option runs the ignored test, a module's filter under
/// `--ignored` runs the ignored tests of the module, and a command with both options, which the
/// test executable refuses, is no command the reader takes.
#[test]
fn the_reader_takes_a_cargo_test_command_by_its_own_words() {
    const LOOM_CASE: &str = "storage::credit_model::two_returns_are_conserved_and_never_hidden";
    const IGNORED: &str = "storage::churn_tests::churn_replay";
    let unrun = |name: &str, runs: &str, stands: &str| {
        vec![format!(
            "scripts/rust-lane.sh names {name} on a command that runs {runs}, and {stands}: the command runs no test of it"
        )]
    };
    let skipped = || unrun(IGNORED, "no ignored test", "the name is an ignored test's");
    let unread = |name: &str| vec![unread_in(super::LANE_SCRIPT, name)];
    let in_library = |name: &str, target: &str| {
        let tree = name.split("::").next().unwrap_or(name);
        vec![format!(
            "the test {name} of {tree} that a lane runs in the library's target by name builds in {target}"
        )]
    };
    let no_name = |filter: &str| {
        vec![format!(
            "scripts/rust-lane.sh names the filter {filter} where its command takes a test's whole name"
        )]
    };
    let rows = [
        (
            format!("--package=kestrike --test=failover_unit -- --exact {HOST_CASE}"),
            vec![],
        ),
        (
            format!("-p \"kestrike\" --test 'failover_unit' -- --exact \"{HOST_CASE}\""),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- storage::hit_tests:: --skip {HOST_CASE}"),
            unread("storage::hit_tests::"),
        ),
        (
            format!("-p kestrike --lib -- a\\ --skip {HOST_CASE}"),
            in_library(HOST_CASE, "failover_unit"),
        ),
        (
            format!("-p kestrike --lib -- \"\\--skip\" {HOST_CASE}"),
            in_library(HOST_CASE, "failover_unit"),
        ),
        (
            format!("-p kestrike --test failover_unit -- --exact \"{HOST_CASE} x\""),
            unread(HOST_CASE),
        ),
        (
            format!("-p kestrike --test failover_unit -- --logfile={HOST_CASE} {HOST_CASE}"),
            unread(HOST_CASE),
        ),
        (
            format!("-p kestrike --test failover_unit {HOST_CASE}"),
            unread(HOST_CASE),
        ),
        (
            "-p kestrike --lib -- --exact storage::device::".to_owned(),
            no_name("storage::device::"),
        ),
        (
            "-p kestrike --lib -- --exact storage::churn_tests::".to_owned(),
            no_name("storage::churn_tests::"),
        ),
        (
            "-p kestrike --lib -- --exact storage::churn_tests".to_owned(),
            in_library("storage::churn_tests", "storage_unit"),
        ),
        (
            "-p kestrike --test failover_unit -- --exact host::exit_tests::".to_owned(),
            no_name("host::exit_tests::"),
        ),
        (
            "-p kestrike --test storage_unit -- --exact storage::hit_tests::".to_owned(),
            no_name("storage::hit_tests::"),
        ),
        (
            "-p kestrike --test storage_unit -- storage::churn_tests".to_owned(),
            vec!["the test storage::churn_tests of storage that a lane runs in storage_unit by name builds in the library's target".to_owned()],
        ),
        (
            format!("-p kestrike --bins -- --exact {HOST_CASE}"),
            vec![format!(
                "the test {HOST_CASE} of host that a lane runs in no test target by name builds in failover_unit"
            )],
        ),
        (
            format!("-p kestrike --test storage_unit -- --exact {LOOM_CASE}"),
            vec![format!(
                "the test {LOOM_CASE} of storage that a lane runs in storage_unit by name builds in the Loom build alone"
            )],
        ),
        (format!("-p kestrike --lib -- --exact {IGNORED}"), skipped()),
        (format!("-p kestrike --lib -- {IGNORED}"), skipped()),
        (
            format!("-p kestrike --lib -- --ignored --exact {IGNORED}"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --exact {IGNORED} --include-ignored"),
            vec![],
        ),
        (
            "-p kestrike --lib -- --ignored storage::churn_tests::".to_owned(),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --ignored --exact {CHURN_CASE}"),
            unrun(
                CHURN_CASE,
                "the ignored tests alone",
                "no ignored test has that name",
            ),
        ),
        (
            format!("-p kestrike --lib -- --ignored --include-ignored --exact {IGNORED}"),
            unread(IGNORED),
        ),
        (
            format!("-p kestrike --lib -- --exact $X'{HOST_CASE}'"),
            unread(HOST_CASE),
        ),
    ];
    let split = ["'host'::", "ho\"st\"::", "h\\ost::"]
        .into_iter()
        .flat_map(|root| {
            let name = HOST_CASE.replacen("host::", root, 1);
            [
                (
                    format!("-p kestrike --lib -- --exact {name}"),
                    in_library(HOST_CASE, "failover_unit"),
                ),
                (
                    format!("-p kestrike --test failover_unit -- --exact {name}"),
                    vec![],
                ),
            ]
        });
    let rows: Vec<_> = rows.into_iter().chain(split).collect();
    let found: Vec<_> = rows
        .iter()
        .map(|(words, _)| (words.clone(), commanded(words)))
        .collect();
    assert_eq!(found, rows);
    defined("kestrike/src/storage/churn_tests.rs", IGNORED);
    for line in [
        format!("cargo test -p kestrike --test failover_unit -- --exact {HOST_CASE}\n"),
        format!("cargo +nightly test -p kestrike --test failover_unit -- --exact {HOST_CASE}\n"),
        format!("cargo test -p \"kestrike\" --test 'failover_unit' -- --exact \"{HOST_CASE}\"\n"),
    ] {
        let scratch = Top::new();
        append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), &line);
        assert_eq!(rule(&scratch, super::host_cited), [""; 0], "{line}");
        let mut names = super::script_names(&scratch.scratch.0)
            .expect("the script reads")
            .0;
        names.retain(|script| script.name == HOST_CASE);
        assert_eq!(names.len(), 1, "{line}");
    }
}

/// Cargo's `--benches` runs the library's test executable and no test target, so a command of it
/// selects the library's target alone. A library test on it is placed there and answers for its
/// keeper, and a test of `failover_unit` is refused as on a command of `--lib`. `--bench NAME` names
/// a benchmark and no library, and behind the command's `--` the test executable's own `--bench`
/// runs benchmarks in the tests' place: a library test on either is refused.
#[test]
fn a_command_of_benches_selects_the_library_s_target_alone() {
    let rows = [
        (
            format!("-p kestrike --benches -- --exact {GATE_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --benches -- --exact {HOST_CASE}"),
            vec![format!(
                "the test {HOST_CASE} of host that a lane runs in the library's target by name builds in failover_unit"
            )],
        ),
        (
            format!("-p kestrike --bench a_bench -- --exact {GATE_CASE}"),
            vec![format!(
                "the test {GATE_CASE} of storage that a lane runs in no test target by name builds in the library's target"
            )],
        ),
        (
            format!("-p kestrike --benches -- --bench --exact {GATE_CASE}"),
            vec![format!(
                "scripts/rust-lane.sh names {GATE_CASE} outside a Cargo test command and a declaration that this check reads"
            )],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(words, _)| (words.clone(), commanded(words)))
        .collect();
    assert_eq!(found, rows);
    let words = format!("-p kestrike --benches -- --exact {CHURN_CASE}");
    assert_eq!(sole_witness(&words), [""; 0]);
}

/// Cargo leaves the library out of `--benches` where the `[lib]` table of the package's manifest
/// sets `bench` to `false`. The reader takes `--benches` for the library's target and reads no
/// manifest, so the kernel crate's manifest sets no such value.
#[test]
fn the_kernel_crate_s_manifest_keeps_the_library_a_target_of_benches() {
    let manifest = top().join("crates/kestrike/Cargo.toml");
    let manifest = fs::read_to_string(manifest).expect("the manifest reads");
    let manifest = DeTable::parse(&manifest).expect("the manifest is TOML");
    let library = manifest.get_ref().get("lib").map(|table| table.get_ref());
    let bench = library.and_then(|table| table.get("bench"));
    let bench = bench.map(|value| value.get_ref());
    assert!(
        !matches!(bench, Some(DeValue::Boolean(false))),
        "[lib] sets bench to false, and `cargo test --benches` runs no library test"
    );
}

/// A `--test` value names a target by a plain name. Cargo expands a pattern over the package's test
/// targets, which the reader does not list, so it takes no command with one, in either form of the
/// option and for each of a pattern's marks. The name of such a command is one that no command
/// explains: a test of `failover_unit` is refused as such, and a
/// library test beside `--lib` is refused and leaves its keeper's problem, whatever the pattern
/// matches.
#[test]
fn a_command_whose_test_target_is_no_plain_name_explains_no_name() {
    let refused = vec![unread_in(super::LANE_SCRIPT, HOST_CASE)];
    for target in [
        "--test 'failover_*'",
        "--test 'failover_uni?'",
        "--test='failover_[u]nit'",
    ] {
        let words = format!("-p kestrike {target} -- --exact {HOST_CASE}");
        assert_eq!(commanded(&words), refused, "{target}");
    }
    let words = format!("-p kestrike --lib --test 'no_such_*' -- --exact {CHURN_CASE}");
    assert_eq!(
        sole_witness(&words),
        [
            format!("the module storage::churn_tests:: of storage{NO_LANE}"),
            format!(
                "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
            ),
        ]
    );
}

/// A filter that is a keeper's module whole selects the keeper's tests with and without the
/// closing `::`, so on a command of the library's target either spelling answers for the keeper.
/// With the registry's rows of `storage::churn_tests` gone no lane names a test of that keeper:
/// the root filter, which stands above the keepers, leaves its problem, and each spelling of the
/// module's filter takes it away.
#[test]
fn a_keeper_s_module_whole_on_a_command_of_the_library_s_target_answers_for_its_keeper() {
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let filters = [
        ("storage::", vec![unnamed]),
        ("storage::churn_tests::", vec![]),
        ("storage::churn_tests", vec![]),
    ];
    for (filter, problems) in filters {
        let scratch = Top::new();
        scratch.edit("scripts/test-registry.json", |registry| {
            rows(registry).retain(|row| !field(row, "id").starts_with("storage::churn_tests::"));
        });
        let line =
            format!("step extra deadline 1m cargo test --locked -p kestrike --lib -- {filter}\n");
        append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), &line);
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            problems,
            "{filter}"
        );
    }
}

/// A command that the reader does not take explains no name, and the name is refused as such: no
/// package, two packages, a package that is no plain name, a package
/// beside `--workspace` or `--all`, a package option glued to its value or to another short
/// option, which
/// Cargo reads as a second package, an expansion among the command's words, a brace list among
/// them, which
/// Bash would expand into the option of a target or of a second package, a word that holds `*`,
/// `?`, `[` or `~` outside quotes, which Bash can expand into a file's name or a home directory,
/// a redirection behind
/// them, a backslash or an open quote at the line's end, which carries the command's words into
/// the next line, an option of the test executable that takes the next word as its value
/// directly ahead
/// of `--skip`, which leaves the name behind it a filter, and a second `--`, behind which
/// the test executable takes `--skip` and the name as filters. Each of the six options that
/// take a value, and `-Z`, stands in a row of its own. Nor does the command of an option other than
/// `--skip` explain the path directly behind it, which is the option's value. The refusal says nothing
/// of a target: a test of `host` takes the same one on a command that names `failover_unit`, which
/// builds it, and on one of the library's target, which does not, and so does a keeper's test, which
/// that target builds. A word `cargo` that is an operand of the command the shell runs opens no
/// command either: on a line where `env -u cargo -u test` stands ahead of the Cargo command, the
/// words behind the first `cargo` would read as a command of another package, and the filter that
/// the shell hands to the library's executable is refused.
#[test]
fn a_command_that_the_reader_does_not_take_explains_no_name() {
    let unread_host = unread_in(super::LANE_SCRIPT, HOST_CASE);
    let unread = unread_in(super::LANE_SCRIPT, GATE_CASE);
    let valued = |option: &str| {
        (
            format!("-p kestrike --lib -- {option} --skip {HOST_CASE}"),
            vec![unread_host.clone()],
        )
    };
    let rows = [
        (
            format!("--test failover_unit -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike -p sim-host --test failover_unit -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike@0.1.0 --test failover_unit -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("--workspace -p sim-host --lib -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("--all -p sim-host --lib -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p sim-host -pkestrike --lib -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p sim-host -qp kestrike --lib -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-pkestrike -p sim-host --lib -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-qp kestrike -p sim-host --lib -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("{{--workspace,}} -p sim-host --lib -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --lib -- --skip --skip {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --lib -- --logfile --skip {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        valued("--test-threads"),
        valued("--color"),
        valued("--format"),
        valued("--shuffle-seed"),
        valued("-Z"),
        (
            format!("-p kestrike --test failover_unit -- --logfile {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --lib -- --logfile {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --lib --config build.jobs=1 -- --exact {GATE_CASE}"),
            vec![unread.clone()],
        ),
        (
            format!("-p kestrike --lib --config=build.jobs=1 -- --exact {GATE_CASE}"),
            vec![unread.clone()],
        ),
        (
            format!("-p kestrike --lib --target aarch64-unknown-linux-gnu -- --exact {GATE_CASE}"),
            vec![unread.clone()],
        ),
        (
            format!("-p kestrike --lib --manifest-path ../base/Cargo.toml -- --exact {GATE_CASE}"),
            vec![unread.clone()],
        ),
        (
            format!("-p kestrike --lib --target-dir t -- --exact {GATE_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --test \"$TARGET\" -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p sim-host {{-p,kestrike}} --lib -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike {{--test,storage_unit}} -- --exact {GATE_CASE}"),
            vec![unread.clone()],
        ),
        (
            format!("-p kestrike --test failover_unit --target-dir t* -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --test failover_unit --target-dir t? -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --test failover_unit --target-dir t[0] -- --exact {HOST_CASE}"),
            vec![unread_host.clone()],
        ),
        (
            format!(
                "-p kestrike --test failover_unit --target-dir ~/target -- --exact {HOST_CASE}"
            ),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --test failover_unit -- --exact {HOST_CASE} \\"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --test failover_unit -- --exact {HOST_CASE} 'x"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --test failover_unit -- --exact {HOST_CASE} > run.txt"),
            vec![unread_host.clone()],
        ),
        (
            format!("-p kestrike --lib -- -- --skip {HOST_CASE}"),
            vec![unread_host],
        ),
        (
            format!("-p kestrike@0.1.0 --lib -- --exact {GATE_CASE}"),
            vec![unread],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(words, _)| (words.clone(), commanded(words)))
        .collect();
    assert_eq!(found, rows);
    let scratch = Top::new();
    let line =
        "env -u cargo -u test -u -p -u x -- cargo test -p kestrike --tests host::exit_tests::\n";
    append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), line);
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [unread_in(super::LANE_SCRIPT, "host::exit_tests::")],
        "{line}"
    );
}

/// A Cargo test command with `--no-run` ahead of its `--` builds the test executables and runs
/// none. Behind its `--`, `--list` prints the tests' names, `--bench` runs benchmarks in the
/// tests' place, and `--help` or `-h` prints the test executable's usage: none of these runs a
/// test either. The reader takes no such command, also where `--list` stands beside a `--bench`
/// of Cargo ahead of the `--` or beside `--bench` behind it. A command with `--config` is not
/// taken either: the row's value turns the build into the Loom build, which compiles no test of
/// these keepers. Nor is one with Cargo's `-Z` ahead of its `--`, as a word of its own, glued to
/// its value or behind `q` in a group of short options: `-Z help` prints the unstable flags and
/// runs no test, and any other flag builds with other settings than the ones whose lists judge
/// the name. The test executable refuses its own `-Z` behind the `--` on a stable toolchain,
/// whatever its value and however it is spelled, and the reader takes no command with it. Cargo and
/// the test executable end with an error at a value joined to an
/// option that takes none, as in `--tests=oops`, and the reader takes neither command, where it takes
/// one with a value joined to `--message-format` and `--color`. Cargo also refuses a command in which
/// `-p` or `--test` has a flag or nothing for its value, and one with `--doc` beside an option that
/// selects the library's target or a test target. The test executable ends with an error at a value of
/// `--test-threads` that is no positive number, as `auto`, `0` and no text, joined or as the next
/// word, and the reader takes no such command, where it takes one with a count. Each row holds a
/// command's words
/// and two lists of problems.
/// - The first is of the command with a test of the keeper `gate.rs`. On a command that runs no
///   test the name is refused as a path that no command explains, though the command selects the
///   library's target, which builds it; the same command without the word places it and leaves
///   no problem.
/// - The second is of the command with a test of `storage::churn_tests` where the registry's
///   rows of that keeper are gone, so the line holds the one name a lane has of it. The running
///   command answers for the keeper and leaves no problem. On a command that runs no test the
///   keeper keeps its problem that no lane names a test of it, beside the refusal of the path.
///
/// A reader that takes one of these commands leaves no problem where its row expects one.
///
/// The two commands behind the table hold `--doc` beside a test target, with the name in quotes, which
/// keep the line from the form of a documentation step.
#[test]
fn a_command_that_runs_no_test_explains_no_name_and_answers_for_no_keeper() {
    defined("kestrike/src/storage/gate.rs", GATE_CASE);
    let unread = |name: &str| {
        format!(
            "scripts/rust-lane.sh names {name} outside a Cargo test command and a declaration that this check reads"
        )
    };
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let unrun = |words: &'static str| {
        (
            words,
            vec![unread(GATE_CASE)],
            vec![unnamed.clone(), unread(CHURN_CASE)],
        )
    };
    let commands = [
        ("-p kestrike --lib -- --exact", vec![], vec![]),
        unrun("-p kestrike --lib --no-run -- --exact"),
        unrun("-p kestrike --lib -- --list --exact"),
        unrun("-p kestrike --lib --bench a_bench -- --list --exact"),
        unrun("-p kestrike --lib -- --bench --list --exact"),
        unrun("-p kestrike --lib -- --bench --exact"),
        unrun("-p kestrike --lib -- --help --exact"),
        unrun("-p kestrike --lib -- -h --exact"),
        unrun("-p kestrike --lib -- -qh --exact"),
        unrun("-p kestrike --lib -- --h --exact"),
        unrun("-p kestrike --lib --help -- --exact"),
        unrun("-p kestrike --lib -h -- --exact"),
        unrun("-p kestrike --lib -qh -- --exact"),
        unrun("-p kestrike --lib --config 'build.rustflags=[\"--cfg\",\"loom\"]' -- --exact"),
        unrun("-p kestrike --lib -Z help -- --exact"),
        unrun("-p kestrike --lib -Zhelp -- --exact"),
        unrun("-p kestrike --lib -Zunstable-options -- --exact"),
        unrun("-p kestrike --lib -qZ help -- --exact"),
        unrun("-p kestrike --tests=oops -- --exact"),
        unrun("-p kestrike --lib=oops -- --exact"),
        unrun("-p kestrike --benches=oops -- --exact"),
        unrun("-p kestrike --all-targets=oops -- --exact"),
        unrun("-p kestrike --lib --offline=oops -- --exact"),
        unrun("-p kestrike --lib -- --include-ignored=oops --exact"),
        unrun("-p --workspace --lib -- --exact"),
        unrun("-p kestrike --lib --test --no-run -- --exact"),
        unrun("-p kestrike --lib --test= -- --exact"),
        unrun("-p kestrike --lib --doc -- --exact"),
        unrun("-p kestrike --lib -- -Z unstable-options --exact"),
        unrun("-p kestrike --lib -- -Z help --exact"),
        unrun("-p kestrike --lib -- --Z unstable-options --exact"),
        unrun("-p kestrike --lib -- -Zunstable-options --exact"),
        unrun("-p kestrike --lib -- -qZ --skip zz --exact"),
        unrun("-p kestrike --lib -- --test-threads=auto --exact"),
        unrun("-p kestrike --lib -- --test-threads auto --exact"),
        unrun("-p kestrike --lib -- --test-threads=0 --exact"),
        unrun("-p kestrike --lib -- --test-threads= --exact"),
        (
            "-p kestrike --lib -- --test-threads=4 --exact",
            vec![],
            vec![],
        ),
        (
            "-p kestrike --lib -- --test-threads 1 --exact",
            vec![],
            vec![],
        ),
        (
            "-p kestrike --lib --message-format=json -- --color=never --exact",
            vec![],
            vec![],
        ),
        ("-p kestrike --lib -j8 -- --exact", vec![], vec![]),
        ("-p kestrike --lib -Fhttp -- --exact", vec![], vec![]),
    ];
    let found: Vec<_> = commands
        .iter()
        .map(|(command, _, _)| {
            (
                *command,
                commanded(&format!("{command} {GATE_CASE}")),
                sole_witness(&format!("{command} {CHURN_CASE}")),
            )
        })
        .collect();
    assert_eq!(
        (
            found,
            sole_witness(&format!(
                "-p kestrike --doc --tests -- --exact \"{CHURN_CASE}\""
            )),
            commanded("-p kestrike --doc --test storage_unit -- \"storage::hit_tests::\""),
        ),
        (
            commands.to_vec(),
            vec![unnamed, unread(CHURN_CASE)],
            vec![unread("storage::hit_tests::")],
        )
    );
}

/// Behind the command's `--`, an option of the test executable that takes a value takes the next
/// word as that value, so a path in that place is no name that the command selects. With the
/// registry's rows of the keeper of [`CHURN_CASE`] gone, that name as
/// the value of `--logfile` is refused as a path that no command explains and leaves the keeper
/// its problem that no lane names a test of it, where the same name as a filter of the command
/// answers for the keeper and leaves no problem. An option that takes a value as the command's last
/// word has none: the test executable ends with an error, and the name ahead of it is refused. It ends
/// with an error as well for a value of `--test-threads` that is no positive number, as `auto`, so the
/// name ahead of that word is refused, where the same command with a count leaves no problem.
#[test]
fn the_value_of_an_option_of_the_test_executable_answers_for_no_keeper() {
    let unread = format!(
        "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
    );
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let rows = [
        (format!("-p kestrike --lib -- {CHURN_CASE}"), vec![]),
        (
            format!("-p kestrike --lib -- --logfile {CHURN_CASE}"),
            vec![unnamed.clone(), unread.clone()],
        ),
        (
            format!("-p kestrike --lib -- --exact {CHURN_CASE} --test-threads=auto"),
            vec![unnamed.clone(), unread.clone()],
        ),
        (
            format!("-p kestrike --lib -- --exact {CHURN_CASE} --test-threads=2"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --exact {CHURN_CASE} --skip"),
            vec![unnamed, unread],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(words, _)| (words.clone(), sole_witness(words)))
        .collect();
    assert_eq!(found, rows);
}

/// Behind the command's `--`, `--skip` leaves out each test that it names: under `--exact` the test
/// whose name equals its value, and else each test whose name holds it. The reader judges each name of
/// a command by the command's own skips. With the registry's rows of
/// the keeper of [`CHURN_CASE`] gone, the keeper's name beside a `--skip` of another name is the
/// one name a lane holds of it and leaves no problem. Beside a `--skip` of the same name, ahead
/// of it or behind it, also behind a skip of another name, and with no `--exact` beside a `--skip` of a
/// text that the name holds, the command runs no test of it: the keeper keeps its
/// problem that no lane names a test of it, and the line names nothing that is refused.
/// - A skip takes nothing from another name of its command, in either order of the two names.
/// - Under `--exact` a text that the name holds and does not equal leaves nothing out.
/// - The word behind another option that takes a value is that option's own and takes nothing from the
///   name behind it.
/// - A filter with no `--exact` beside a skip is refused where the skip does not hold it, since the
///   skip can leave out each test that the filter opens.
/// - A filter that ends inside a module's name is asked as it stands: `storage::churn` opens the
///   tests of `storage::churn_tests::`, whose names do not hold `churn::`, so beside a skip of that
///   text it is refused like any filter that its skip does not hold, where the keeper's module
///   whole, `storage::churn_tests`, is left out by the skip `churn_tests::`.
///
/// The test executable reads a skip from one word `--skip=VALUE` as well, and
/// the reader compares no such value: it takes no command in which a word behind the `--` opens
/// with `--skip=`. Beside such a word of a text that the name holds, and beside one of the name
/// whole under `--exact`, the keeper keeps its problem and each path of the line is refused,
/// where the same command without the word leaves no problem.
#[test]
fn a_command_that_leaves_out_what_it_names_answers_for_no_keeper() {
    let unread = format!(
        "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
    );
    let unread_of = |name: &str| unread.replace(CHURN_CASE, name);
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let rows = [
        (
            format!(
                "-p kestrike --lib -- --exact {CHURN_CASE} --skip storage::churn_tests::another_name"
            ),
            vec![],
        ),
        (
            "-p kestrike --lib -- storage::churn_tests --skip storage::churn_tests::".to_owned(),
            vec![unnamed.clone()],
        ),
        (
            "-p kestrike --lib -- storage::churn_tests --skip churn_tests::".to_owned(),
            vec![unnamed.clone()],
        ),
        (
            "-p kestrike --lib -- storage::churn --skip churn::".to_owned(),
            vec![unnamed.clone(), unread_of("storage::churn")],
        ),
        (
            "-p kestrike --lib -- storage::churn_tests::pins_return --skip reader_records"
                .to_owned(),
            vec![
                unnamed.clone(),
                unread_of("storage::churn_tests::pins_return"),
            ],
        ),
        (
            format!("-p kestrike --lib -- --exact {CHURN_CASE} --skip {CHURN_CASE}"),
            vec![unnamed.clone()],
        ),
        (
            format!("-p kestrike --lib -- --skip {CHURN_CASE} --exact {CHURN_CASE}"),
            vec![unnamed.clone()],
        ),
        (
            format!("-p kestrike --lib -- {CHURN_CASE} --skip churn_tests"),
            vec![unnamed.clone()],
        ),
        (
            format!("-p kestrike --lib -- --exact {CHURN_CASE} {GATE_CASE} --skip {GATE_CASE}"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --exact {GATE_CASE} {CHURN_CASE} --skip {CHURN_CASE}"),
            vec![unnamed.clone()],
        ),
        (
            format!(
                "-p kestrike --lib -- --exact {CHURN_CASE} --skip {GATE_CASE} --skip {CHURN_CASE}"
            ),
            vec![unnamed.clone()],
        ),
        (
            format!("-p kestrike --lib -- --exact {CHURN_CASE} --skip churn_tests"),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- --logfile a::b {CHURN_CASE}"),
            vec![],
        ),
        (format!("-p kestrike --lib -- {CHURN_CASE}"), vec![]),
        (
            format!("-p kestrike --lib -- {CHURN_CASE} --skip=churn_tests"),
            vec![unnamed.clone(), unread.clone()],
        ),
        (format!("-p kestrike --lib -- --exact {CHURN_CASE}"), vec![]),
        (
            format!("-p kestrike --lib -- --exact {CHURN_CASE} --skip={CHURN_CASE}"),
            vec![unnamed, unread.clone(), unread],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(words, _)| (words.clone(), sole_witness(words)))
        .collect();
    assert_eq!(found, rows);
}

/// A filter is judged apart from a test's whole name: the test executable selects each test
/// whose name holds a filter, and the check reads a filter by the path that it opens from its
/// tree's root. A filter answers for a keeper only where the lists place a test below it in the
/// library's target.
/// - In a tree of commands the lists name the files of commands and cannot tell a command's name
///   from a module that its file declares, whose tests `cell_unit` alone builds. With the
///   registry's rows of the batch tree's file `judged.rs` gone, a whole name of that file under
///   `--exact` is the one name a lane holds of it and leaves no problem. The same path as a
///   filter, which stands merely above whatever opens with it, is placed on the command of the
///   library's target and leaves the file its problem that no lane names a test of it.
/// - A filter that a kept name holds and does not open, as `churn_tests::a_name`, is no path of
///   `storage`, so the reader takes no name from it: with the registry's rows of the keeper of
///   [`CHURN_CASE`] gone it answers for no keeper, though the test executable would select the
///   keeper's test by it, and the keeper keeps its problem. This row holds whatever a filter
///   below a file of commands answers for: it pins that the check reads a filter by the path it
///   opens, against a reader that counts a filter as the test executable's own matching would.
#[test]
fn a_filter_answers_for_a_keeper_only_where_the_lists_place_a_test_below_it() {
    let judged = format!("{BATCH_MODULE}::judged::");
    let unnamed = format!("the module {judged} of {BATCH_MODULE}{NO_LANE}");
    let filters = [
        (
            format!("-- --include-ignored --exact {judged}judged"),
            vec![],
        ),
        (
            format!("-- --include-ignored {judged}judged"),
            vec![unnamed],
        ),
    ];
    defined(
        "kestrike/src/storage/device/spdk/hardware_tests/batch/judged.rs",
        "judged",
    );
    let found: Vec<_> = filters
        .iter()
        .map(|(words, _)| {
            let scratch = Top::new();
            scratch.edit("scripts/test-registry.json", |registry| {
                rows(registry).retain(|row| {
                    !(field(row, "cfg") == "ordinary" && field(row, "id").starts_with(&judged))
                });
            });
            let line =
                format!("step extra deadline 1m cargo test --locked -p kestrike --lib {words}\n");
            append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), &line);
            (words.clone(), rule(&scratch, super::cell_unit_cited))
        })
        .collect();
    assert_eq!(found, filters);
    assert_eq!(
        sole_witness("-p kestrike --lib -- churn_tests::a_name"),
        [format!(
            "the module storage::churn_tests:: of storage{NO_LANE}"
        )]
    );
}

/// The lists place a filter by its text, and the crate's sources say whether a target that they name
/// for it builds a test that it opens. Where none does, the command runs no test of the filter, and
/// the filter is refused:
/// - `storage_unit` builds none below `storage::gate`, whose tests the library's target keeps. On a
///   command of both targets the same filter passes;
/// - below a file of commands the library's target builds that file's own `fn`s alone. The module
///   `recovery_tests` reads as a command by the lists, and `cell_unit` builds each test of it.
///
/// `host/mod.rs` declares `provision` under a `cfg` that the check does not read, so a filter of its
/// tests keeps the lists' judgment and passes.
#[test]
fn a_filter_that_opens_no_test_of_its_command_s_targets_is_a_problem() {
    let refused = |filter: &str, targets: &str| {
        vec![format!(
            "scripts/rust-lane.sh names the filter {filter}, which opens no test of {targets}"
        )]
    };
    let module = format!("{CELL_MODULE}::measure::recovery_tests");
    let rows = [
        (
            "-p kestrike --test storage_unit -- storage::gate::".to_owned(),
            refused("storage::gate::", "storage_unit"),
        ),
        (
            "-p kestrike --lib --test storage_unit -- storage::gate::".to_owned(),
            vec![],
        ),
        (
            format!("-p kestrike --lib -- {module}"),
            refused(&module, "the library's target"),
        ),
        (
            format!("-p kestrike --lib --test cell_unit -- {module}"),
            vec![],
        ),
        (
            "-p kestrike --test failover_unit -- host::provision::".to_owned(),
            vec![],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(words, _)| (words.clone(), commanded(words)))
        .collect();
    assert_eq!(found, rows);
}

/// The sources of a crate of one tree for the walk below a filter, beside its `mod.rs`. `kept.rs` keeps
/// its tests in the library's target.
const WALKED: [(&str, &str); 20] = [
    (
        "tree/mod.rs",
        r#"mod plain;
mod bare;
mod gated;
mod weighed;
mod kept;
#[path = "aside/far.rs"]
mod near;
#[cfg(all(test, loom))]
mod model;
#[cfg(any(test, kani))]
mod other;
#[cfg(test)]
test_module! { mod wrapped; }
mod missing;
mod made;
mod braced;
mod called;
mod quiet;
mod late;
mod standard;
mod cycle;
mod inner {
    mod deep {
        #[test]
        fn case() {}
    }
    mod empty {
        fn case() {}
    }
    mod filed;
}
"#,
    ),
    ("tree/plain.rs", CASE),
    (
        "tree/bare.rs",
        r##"// #[test]
fn case() {}
const QUOTED: &str = "#[test] fn quoted() {}";
fn outer() {
    #[test]
    fn inside() {}
}
"##,
    ),
    ("tree/gated.rs", "#[cfg(unix)]\n#[test]\nfn case() {}\n"),
    (
        "tree/weighed.rs",
        "#[test]\n#[cfg_attr(unix, should_panic)]\nfn case() {}\n",
    ),
    ("tree/kept.rs", CASE),
    ("tree/aside/far.rs", "mod child;\n#[test]\nfn case() {}\n"),
    ("tree/aside/child.rs", CASE),
    ("tree/model.rs", CASE),
    ("tree/other.rs", CASE),
    ("tree/wrapped.rs", CASE),
    (
        "tree/made.rs",
        "macro_rules! cases { ($n:ident) => { #[test] fn $n() {} }; }\ncases!(case);\n",
    ),
    (
        "tree/braced.rs",
        "macro_rules! each { ($($i:item)*) => { $($i)* }; }\neach! { #[test] fn case() {} }\n",
    ),
    ("tree/called.rs", "elsewhere!(case);\n"),
    (
        "tree/quiet.rs",
        "macro_rules! table { ($n:ident) => { const $n: u8 = 0; }; }\ntable!(A);\n",
    ),
    (
        "tree/late.rs",
        "later!(A);\nmacro_rules! later { ($n:ident) => { const $n: u8 = 0; }; }\n",
    ),
    (
        "tree/standard.rs",
        "thread_local! { static A: Vec<u8> = vec![]; }\n",
    ),
    (
        "tree/cycle.rs",
        "#[cfg(test)]\n#[path = \"cycle.rs\"]\nmod again;\n",
    ),
    ("tree/inner/filed.rs", CASE),
    ("tree/aside/mod.rs", CASE),
];

const CASE: &str = "#[test]\nfn case() {}\n";

/// Each row is a filter, the target asked and what the walk finds. It says that no test stands below a
/// filter only where it read each module there whole:
/// - a `fn` is a test by an attribute of its own. One in a comment, a string or a body makes none, and
///   one that a `cfg` or a `cfg_attr` weighs is unread;
/// - a module has the name of its `mod` item, also where a `#[path]` mounts its file, and the modules
///   of that file load from the file's directory;
/// - a module of the Loom build holds no test of another build. One under a `cfg` outside the lists is
///   unread, and so is one whose file does not stand or mounts itself again, where the walk ends;
/// - a macro call is unread where the file does not define the macro ahead of it in a scope around it,
///   and where a test attribute stands
///   in the call's arguments or in the definition. The standard library's `thread_local!` makes none.
#[test]
fn the_walk_below_a_filter_tells_no_test_from_a_form_it_does_not_read() {
    use super::Opened::{Nothing, Test, Unread};
    const LIBRARY: &str = super::IN_LIBRARY;
    const OWN: &str = "tree_unit";
    const TREE: super::Split = super::Split {
        module: "tree",
        target: OWN,
        library: &[("kept.rs", "tree::kept::")],
        loom: &[],
        inner: &[],
        commands: false,
    };
    let macros = format!("{WRAPPER}{KEEPER}");
    let scratch = crate_of(&[&[("mod.rs", &*macros)], &WALKED[..]].concat());
    let loaded = scratch.loaded();
    let rows = [
        ("tree::", OWN, Test),
        ("tree::plain::", OWN, Test),
        ("tree::pla", OWN, Test),
        ("tree::plain::ca", OWN, Test),
        ("tree::plain::other", OWN, Nothing),
        ("tree::plain::", LIBRARY, Nothing),
        ("tree::bare::", OWN, Nothing),
        ("tree::gated::", OWN, Unread),
        ("tree::gated::other", OWN, Nothing),
        ("tree::weighed::", OWN, Unread),
        ("tree::kept::", OWN, Nothing),
        ("tree::kept::", LIBRARY, Test),
        ("tree::near::case", OWN, Test),
        ("tree::near::child::", OWN, Test),
        ("tree::aside::", OWN, Nothing),
        ("tree::model::", OWN, Nothing),
        ("tree::other::", OWN, Unread),
        ("tree::wrapped::", OWN, Test),
        ("tree::missing::", OWN, Unread),
        ("tree::nowhere::", OWN, Nothing),
        ("tree::made::", OWN, Unread),
        ("tree::braced::", OWN, Unread),
        ("tree::called::", OWN, Unread),
        ("tree::quiet::", OWN, Nothing),
        ("tree::late::", OWN, Unread),
        ("tree::standard::", OWN, Nothing),
        ("tree::cycle::", OWN, Unread),
        ("tree::inner::deep::", OWN, Test),
        ("tree::inner::empty::", OWN, Nothing),
        ("tree::inner::filed::", OWN, Test),
    ];
    let found = rows.map(|(filter, target, _)| {
        let opened = super::opened(&loaded, &TREE, filter, &[target]);
        let opened = opened.unwrap_or_else(|error| panic!("{}", super::problem_of(&error)));
        (filter, target, opened)
    });
    assert_eq!(found, rows);
}

/// A filter that is the module of a tree of `cell_unit` whole opens that tree's tests alone. It is
/// refused by the tree's name, and on a command of the library's target and `cell_unit` it answers
/// for no keeper of `storage`, though the file that declares the tree is one.
#[test]
fn a_filter_that_is_a_tree_of_cell_unit_whole_is_judged_by_that_tree() {
    for root in [CELL_MODULE, BATCH_MODULE, GATED_MODULE] {
        assert_eq!(
            commanded(&format!("-p kestrike --test failover_unit -- {root}")),
            [format!(
                "the test {root} of {root} that a lane runs in failover_unit by name builds in the library's target and cell_unit"
            )]
        );
        let scratch = Top::new();
        let line = format!(
            "step extra deadline 1m cargo test --locked -p kestrike --lib --test cell_unit -- {root}\n"
        );
        append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), &line);
        let placed = super::library_placed(&scratch.loaded()).expect("the names read");
        assert_eq!(shown(&placed.shapes), [""; 0], "{root}");
        assert!(!placed.outside.contains(&Text::from(root)), "{root}");
    }
}

/// The ThreadSanitizer step searches the control's report for the frame and hands the frame's
/// text to no test command, so the frame's declaration answers for no keeper. With the
/// registry's rows of the keeper of [`CHURN_CASE`] gone, that name in a declaration of the
/// positive case, whose passing line the step requires of the run of both targets, is the one
/// name a lane holds of the
/// keeper and leaves no problem. In a declaration of the frame the name is still read and held
/// to the control's executable, the library's, which builds it: the line gets no refusal, and
/// the keeper keeps its problem that no lane names a test of it. A name of `storage_unit`'s
/// module in the frame's place is refused as one the library's target does not build. Each row
/// changes the script's own declaration.
#[test]
fn the_frame_s_declaration_answers_for_no_keeper() {
    const FRAME: &str = "TSAN_FRAME=storage::gate::tests::contend";
    const MOVED_CASE: &str =
        "storage::hit_tests::a_read_holds_its_lease_s_right_until_its_last_terminal";
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let moved = format!(
        "the test {MOVED_CASE} of storage that a lane runs in the library's target by name builds in storage_unit"
    );
    let rows = [
        (
            format!("TSAN_POSITIVE={GATE_CASE}"),
            format!("TSAN_POSITIVE={CHURN_CASE}"),
            vec![],
        ),
        (
            FRAME.to_owned(),
            format!("TSAN_FRAME={CHURN_CASE}"),
            vec![unnamed.clone()],
        ),
        (
            FRAME.to_owned(),
            format!("TSAN_FRAME={MOVED_CASE}"),
            vec![moved, unnamed],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(from, to, _)| (from.clone(), to.clone(), sole_edit(from, to)))
        .collect();
    assert_eq!(found, rows);
}

/// The ThreadSanitizer step requires the passing line of the positive case of its run of the filters.
/// That run holds a test whose name holds the text of a filter and does not hold the text of the
/// control, which stands on it behind `--skip`. With the registry's rows of the keeper of
/// [`CHURN_CASE`] gone, that name in the positive case's place is the one name a lane holds of the
/// keeper. Each row changes the script's own declarations.
/// - Under the script's filters, whose first takes every test of `storage`, the name answers for its
///   keeper and leaves no problem. So it does where the one filter that takes it is a text inside the
///   name, which is no path of a tree.
/// - Where no filter takes it, the run holds no test of it: the name is refused by the declaration's
///   variable, and the keeper keeps its problem that no lane names a test of it.
/// - Where the control's value is a text that the name holds, the skip leaves the test out, and the
///   name is refused the same way. With the name itself as the control, the control answers for the
///   keeper, and the positive case alone is refused.
#[test]
fn the_positive_case_answers_only_where_the_run_of_the_filters_holds_it() {
    const ROOT: &str = "TSAN_FILTERS=(storage:: ";
    let positive = format!("TSAN_POSITIVE={GATE_CASE}");
    let named = format!("TSAN_POSITIVE={CHURN_CASE}");
    let own = format!("TSAN_CONTROL={CHURN_CASE}");
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let unrun = |why: &str| {
        format!(
            "scripts/rust-lane.sh declares {CHURN_CASE} as TSAN_POSITIVE, and {why}: the step's run holds no test of that name"
        )
    };
    let untaken = unrun("no filter of TSAN_FILTERS takes it");
    let skipped = unrun("the skip of TSAN_CONTROL leaves it out");
    let rows = [
        (vec![], vec![]),
        (vec![(ROOT, "TSAN_FILTERS=(churn_tests::pins ")], vec![]),
        (
            vec![(ROOT, "TSAN_FILTERS=(")],
            vec![unnamed.clone(), untaken],
        ),
        (
            vec![(CONTROL, "TSAN_CONTROL=churn_tests::pins_return")],
            vec![unnamed, skipped.clone()],
        ),
        (vec![(CONTROL, own.as_str())], vec![skipped]),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(edits, _)| {
            let problems = witnessed(|script| {
                replace_in(script, &positive, &named);
                for (from, to) in edits {
                    replace_in(script, from, to);
                }
            });
            (edits.clone(), problems)
        })
        .collect();
    assert_eq!(found, rows);
}

/// A declaration is an assignment that Bash keeps, in the form of its row: one plain word of
/// text behind `=` for the control, the positive case and the frame, and a list in parentheses
/// behind `=` or `+=` for the filters and the litmus list, with assignments alone behind it on
/// its line. With the registry's rows of the keeper of [`CHURN_CASE`] gone, that name in the
/// control's place and as an element of the filters is the one name a lane holds of the keeper
/// and leaves no problem. A row of the control stands in the place of the script's own declaration of
/// it, and a row of the filters adds to the script's list. Each other row is no declaration, so the
/// name is refused as one that
/// no command explains and the keeper keeps its problem:
/// - an assignment ahead of a command's word, which Bash sets for that command alone, for a
///   plain value and for a list;
/// - a list in the control's place, `+=` on the control, and a plain value added to the filters,
///   which Bash adds to the text of the list's first element, so that it is refused as a second
///   assignment as well;
/// - a substitution among a list's elements, whose `)` would end the list early, and a
///   substitution as a plain value;
/// - a further assignment glued behind the list's closing parenthesis, which is no statement
///   that Bash reads as a list and an assignment, so the elements ahead of it are no
///   declaration either;
/// - a later word that assigns and holds an operator, as `&` behind its value, which puts the
///   line's assignments into a command that keeps none of them;
/// - an element whose quote stays open at its line's end, behind which the reader, which judges
///   each line alone, cannot tell where the list closes.
#[test]
fn a_declaration_is_an_assignment_alone_in_the_form_of_its_row() {
    let unread = format!(
        "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
    );
    let unnamed = format!("the module storage::churn_tests:: of storage{NO_LANE}");
    let refused = vec![unnamed, unread];
    let rows = [
        (format!("TSAN_CONTROL={CHURN_CASE}\n"), vec![]),
        (format!("TSAN_FILTERS+=(index:: {CHURN_CASE})\n"), vec![]),
        (format!("TSAN_CONTROL={CHURN_CASE} true\n"), refused.clone()),
        (
            format!("TSAN_FILTERS+=(index:: {CHURN_CASE}) true\n"),
            refused.clone(),
        ),
        (
            format!("TSAN_CONTROL=(index:: {CHURN_CASE})\n"),
            refused.clone(),
        ),
        (format!("TSAN_CONTROL+={CHURN_CASE}\n"), refused.clone()),
        (
            format!("TSAN_FILTERS+={CHURN_CASE}\n"),
            [&refused[..], &[twice("TSAN_FILTERS")]].concat(),
        ),
        (
            format!("TSAN_FILTERS+=($( : {CHURN_CASE}; ) index::)\n"),
            refused.clone(),
        ),
        (
            format!("TSAN_CONTROL=\"$(: {CHURN_CASE})\"\n"),
            refused.clone(),
        ),
        (
            format!("TSAN_FILTERS+=(index::)TSAN_EXTRA={CHURN_CASE}\n"),
            refused.clone(),
        ),
        (
            format!("TSAN_FILTERS+=({CHURN_CASE} index::)TSAN_EXTRA=x\n"),
            refused.clone(),
        ),
        (
            format!("TSAN_CONTROL={CHURN_CASE} TSAN_EXTRA=x&\n"),
            refused.clone(),
        ),
        (
            format!("TSAN_FILTERS+=(\"index::\\\n\")\nTSAN_EXTRA={CHURN_CASE}\n"),
            [refused, vec![no_close("TSAN_FILTERS")]].concat(),
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(line, _)| {
            let problems = match line.strip_suffix('\n') {
                Some(control) if line.starts_with("TSAN_CONTROL") => sole_edit(CONTROL, control),
                _ => sole_line(line),
            };
            (line.clone(), problems)
        })
        .collect();
    assert_eq!(found, rows);
}

/// A lane reads a declaration only where it stands ahead of the line that dispatches the lane, and a
/// second assignment with `=` puts its value in the place of the one that the lane's step was written
/// for. With the registry's rows of the keeper of [`CHURN_CASE`] gone, that name in a list or in the
/// positive case's place behind the script's last line leaves the keeper's problem, is refused as one
/// that no command explains on whichever line of its list it stands, and the declaration is refused by
/// its variable. So is a second assignment of the positive case ahead of the dispatch. An addition to
/// the filters there is read by the lane and leaves no problem.
///
/// Bash takes a second `=` in each of its forms, and the check finds it in the text of the code, also
/// where it reads no declaration there: with a `;` glued behind the value, with the value of another
/// variable, as a plain value of a list, which takes the place of its first element, behind another
/// command of its line, behind an addition to the same list, and as an element's value, whose
/// subscript holds a pair of brackets of its own or one that the pattern does not read. An addition to
/// one element is none to the list: Bash adds the text to that element, also where a subscript holds
/// an assignment of its own, and it takes a plain value added to a list for the list's first element.
/// One in a comment is none.
#[test]
fn a_declaration_that_its_lane_does_not_read_is_a_problem() {
    const BEHIND: &str = "behind the line that dispatches its lane";
    let refused = |name: &str, why: &str| {
        vec![
            format!("the module storage::churn_tests:: of storage{NO_LANE}"),
            format!(
                "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
            ),
            format!("scripts/rust-lane.sh declares {name} {why}"),
        ]
    };
    let rows = [
        (
            true,
            format!("TSAN_FILTERS+=({CHURN_CASE})\n"),
            refused("TSAN_FILTERS", BEHIND),
        ),
        (
            true,
            format!("TSAN_POSITIVE={CHURN_CASE}\n"),
            refused("TSAN_POSITIVE", BEHIND),
        ),
        (
            true,
            format!("LITMUS_TESTS+=(\n\"{CHURN_CASE} label\"\n)\n"),
            refused("LITMUS_TESTS", BEHIND),
        ),
        (
            false,
            format!("TSAN_POSITIVE={CHURN_CASE}\n"),
            refused("TSAN_POSITIVE", "a second time with ="),
        ),
        (false, format!("TSAN_FILTERS+=({CHURN_CASE})\n"), vec![]),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(behind, lines, _)| {
            let place = if *behind { append_to } else { put_ahead };
            let problems = witnessed(|script| place(script, lines));
            (*behind, lines.clone(), problems)
        })
        .collect();
    let again = |line, name: &str| (line, vec![twice(name)]);
    let seconds = [
        again("TSAN_POSITIVE=index::a_case;\n", "TSAN_POSITIVE"),
        again("TSAN_POSITIVE=$OTHER\n", "TSAN_POSITIVE"),
        again("TSAN_FILTERS=index::\n", "TSAN_FILTERS"),
        again(
            "[ -n \"$CI\" ] || TSAN_POSITIVE=index::a_case\n",
            "TSAN_POSITIVE",
        ),
        again(
            "TSAN_FILTERS+=(index::);TSAN_FILTERS=(net::)\n",
            "TSAN_FILTERS",
        ),
        again(
            "TSAN_FILTERS[${#TSAN_FILTERS[@]}-1]=index::x\n",
            "TSAN_FILTERS",
        ),
        again("TSAN_FILTERS[${a[${b[0]}]}]=index::x\n", "TSAN_FILTERS"),
        again("TSAN_FILTERS[i[0]=0]+=x\n", "TSAN_FILTERS"),
        again("TSAN_FILTERS[0]+=x\n", "TSAN_FILTERS"),
        again("TSAN_FILTERS+=x\n", "TSAN_FILTERS"),
        again("TSAN_POSITIVE[0]+=x\n", "TSAN_POSITIVE"),
        ("# TSAN_POSITIVE=index::a_case\n", vec![]),
    ];
    let judged = seconds.clone().map(|(line, _)| (line, judged(line)));
    assert_eq!((found, judged), (rows.to_vec(), seconds));
}

/// The check finds the dispatch of a lane by its line's first two words, the lane's name closed with
/// `)` and the name. In a script whose dispatch of the ThreadSanitizer lane is worded otherwise
/// nothing shows where that lane reads its variables: each of its four declarations is refused by its
/// variable, and each path that they hold is refused as one that no command explains.
#[test]
fn a_declaration_in_a_script_that_dispatches_its_lane_in_another_form_is_a_problem() {
    let scratch = Top::new();
    let script = scratch.scratch.0.join("scripts/rust-lane.sh");
    replace_in(&script, "  tsan) tsan ;;", "  tsan) step tsan tsan ;;");
    let unread = [
        "storage::",
        "storage::device::spdk::hardware_tests::batch::",
        "storage::device::spdk::hardware_tests::cell::",
        "storage::device::spdk::hardware_tests::gated::",
        &CONTROL["TSAN_CONTROL=".len()..],
        GATE_CASE,
        "storage::gate::tests::contend",
    ]
    .map(|name| {
        format!(
            "scripts/rust-lane.sh names {name} outside a Cargo test command and a declaration that this check reads"
        )
    });
    let refused = [
        "TSAN_FILTERS",
        "TSAN_CONTROL",
        "TSAN_POSITIVE",
        "TSAN_FRAME",
    ]
    .map(|name| {
        format!("scripts/rust-lane.sh declares {name} and holds no line that dispatches its lane")
    });
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [&unread[..], &refused[..]].concat()
    );
}

/// Bash keeps or gives away a list by what stands behind its closing parenthesis, so no line of a
/// list answers for a keeper ahead of that judgment. With the registry's rows of the keeper of
/// [`CHURN_CASE`] gone, that name is the first element of an addition to the filters, and each
/// result is what Bash 5.2 leaves in the array.
/// - Kept, with no problem: a close with nothing, a `;`, a command behind `&&` or `||` or a
///   redirection behind it, the close of a list of several lines, and the close behind an element
///   that holds an expansion, whose own parentheses close nothing of the list.
/// - Given away, so that the keeper keeps its problem and the name is refused as one that no command
///   explains: a command's word behind the close, also on a later line, behind a redirection or behind
///   an element with an expansion; text glued to the close, with and without a further mark; a single
///   `&` or `|` behind it, a single `&` that ends a list of commands behind `&&`, and a line that
///   ends in an operator which takes the next line into that list of commands, where the `&` can
///   stand.
/// - The elements of a list can read as a Cargo test command on a line of their own. Bash runs no
///   such line: the name on it is refused in a list given away, and in a list that is kept where it
///   stands behind an expansion.
/// - A `)` behind a `#` that can open a comment closes nothing that the check can follow, and neither
///   does one behind a backslash that ends a line of the list. Such a list is refused by its
///   variable's name, and no line behind its first is read as a command, as the `cargo test` line that
///   is an element of it.
/// - A line inside a list opens no declaration, though it reads as an assignment of the control: the
///   name joined to it is no element of its own, and the control takes no refusal.
/// - A list that the script's last line leaves open is refused by its variable's name, beside the
///   refusal of its place behind the dispatch.
#[test]
fn a_list_answers_only_where_bash_keeps_it_at_its_close() {
    let refused = vec![
        format!("the module storage::churn_tests:: of storage{NO_LANE}"),
        format!(
            "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
        ),
    ];
    let open = [
        "scripts/rust-lane.sh declares TSAN_FILTERS behind the line that dispatches its lane"
            .to_owned(),
        no_close("TSAN_FILTERS"),
    ];
    let unfollowed = [
        "(NAME $'x' # )\n) true\n",
        "(index:: \\\ncargo test -p kestrike --lib -- --exact NAME\n) true\n",
        "($'x' # a note\ncargo test -p kestrike --lib -- --exact NAME\n) true\n",
    ];
    let given_away = [
        "(NAME\n) true\n",
        "(NAME\n)EXTRA=x\n",
        "(NAME index::)TSAN_EXTRA=x;\n",
        "(NAME index::)&\n",
        "(NAME index::)|\ncat\n",
        "(NAME $X) true\n",
        "(NAME index::) && true &\n",
        "(NAME index::) > /dev/null true\n",
        "(index::\nTSAN_CONTROL=NAME\n)\n",
        "(NAME index::) && : &&\n: &\n",
        "(NAME index::) && : ||\n: &\n",
        "(NAME index::) && : |\ncat &\n",
        "(\ncargo test -p kestrike --lib -- --exact NAME\n) true\n",
        "($X\ncargo test -p kestrike --lib -- --exact NAME\n)\n",
    ];
    let kept = [
        "(NAME index::);\n",
        "(NAME\n)\n",
        "(NAME $X)\n",
        "(NAME $(echo index::) net::)\n",
        "(NAME index::) && true\n",
        "(NAME index::) || true\n",
        "(NAME index::) > /dev/null\n",
    ];
    let rows = (given_away.iter().map(|list| (*list, refused.clone())))
        .chain(kept.iter().map(|list| (*list, vec![])))
        .chain(unfollowed.map(|list| (list, [&refused[..], &open[1..]].concat())))
        .chain([("(NAME", [&refused[..], &open].concat())]);
    let rows: Vec<_> = rows.collect();
    let found: Vec<_> = rows
        .iter()
        .map(|(list, _)| {
            let line = format!("TSAN_FILTERS+={}", list.replace("NAME", CHURN_CASE));
            (*list, sole_line(&line))
        })
        .collect();
    assert_eq!(found, rows);
}

/// The lane script's declaration of the ThreadSanitizer step's control, as the script holds it.
const CONTROL: &str =
    "TSAN_CONTROL=storage::gate::tests::negative_control_a_relaxed_take_races_the_guarded_counter";

/// Bash hands each element of a declaration on whole, with what is joined to a path in it. So a
/// path answers for its keeper only where it is its element's whole text. With the registry's rows
/// of the keeper of [`CHURN_CASE`] gone, each element stands in the script's own declaration, and
/// that keeper's name in it is the one name a lane holds of the keeper. An element with text joined
/// behind the path or ahead of it leaves the keeper's problem, and its path is refused as one that
/// no command explains, in the list of filters as in the control's one word. The keeper's module
/// filter as an element leaves no problem. An element with joined text takes the credit of no other
/// element of its list: beside it the keeper's name answers, and the one problem is the joined
/// element's path.
#[test]
fn a_path_inside_a_declared_element_is_no_name_that_the_lane_hands_on() {
    const FILTERS: &str = "TSAN_FILTERS=(storage:: ";
    let refused = |name: &str| {
        vec![
            format!("the module storage::churn_tests:: of storage{NO_LANE}"),
            format!(
                "scripts/rust-lane.sh names {name} outside a Cargo test command and a declaration that this check reads"
            ),
        ]
    };
    let element = |element: &str| (FILTERS, format!("{FILTERS}{element} "));
    let rows = [
        (
            element("storage::churn_tests-old"),
            refused("storage::churn_tests"),
        ),
        (element(&format!("{CHURN_CASE}.old")), refused(CHURN_CASE)),
        (element(&format!("old-{CHURN_CASE}")), refused(CHURN_CASE)),
        (element("storage::churn_tests::"), vec![]),
        (
            element(&format!("storage::churn_tests-old {CHURN_CASE}")),
            refused("storage::churn_tests")[1..].to_vec(),
        ),
        (
            (CONTROL, format!("TSAN_CONTROL={CHURN_CASE}-old")),
            refused(CHURN_CASE),
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(edit, _)| (edit.clone(), sole_edit(edit.0, &edit.1)))
        .collect();
    assert_eq!(found, rows);
}

/// The readers take a declared name with the targets of the command that runs it, from their
/// table of the lane script's declarations and from the keyops driver's replay constant. Each row
/// puts another name in a declaration's place.
/// - The control runs in the library's executable alone, though it stands behind `--skip` on the
///   run of both targets: a test of `storage_unit` in its place is refused, and so is a module
///   filter, one above the keeper and the keeper's own prefix alike, since the control is a
///   test's whole name and no test's name ends in `::`. Either filter is a text that the positive
///   case's name holds, so the run's skip of it leaves the positive case out, which is refused as
///   well.
/// - The positive case and the filters stand on the run of the library's target and
///   `storage_unit`: a test of `storage_unit` and a filter of its module pass. The step requires
///   the positive case's own passing line, so that name is a test's whole name, and a module
///   filter in its place is refused. A filter in the place of the script's first, which takes every
///   test of `storage`, leaves the positive case to a filter of its own module alone: beside
///   another one no filter takes it, and it is refused.
/// - A filter of `storage::readiness` opens the tests of a module of the Loom build alone, so no
///   target of the filters' run builds one and the filter is refused with the target that the lists
///   name for it. One of `storage::gate` opens tests of the library's target and none of
///   `storage_unit`, and passes on that run by the one target.
/// - The frame opens names of the control's executable: a prefix above the keeper passes and one
///   of `storage_unit`'s module is refused.
/// - An entry of the litmus list, on a line of its own inside the list, and the driver's replay
///   constant run in the library's target under `--ignored` and `--exact`: the root filter of
///   `storage`, which
///   that target would take as a filter, is no test's whole name and is refused, and a test that is
///   not ignored in an entry's place is refused as one that the command does not run, whichever
///   target builds it. The run of the filters and the control's own run no ignored test, so an ignored
///   test's whole name is refused in the place of the positive case, of the control and of a filter.
///   The lane hands on an entry's text ahead of its first space, as Bash's `${entry%% *}` gives it,
///   and reads the rest as a label. An ignored test's path in a label is text that no command
///   explains and is
///   refused as such. So is a path in a comment directly behind the
///   parenthesis that opens the list, a path behind a leading blank, where
///   that expansion hands on no name, and one ahead of a tab, which it does not cut. The same path
///   as an entry's first field leaves no problem.
///   A Cargo test
///   command written into the constant's string is read as no command: its name is text that no
///   command explains and is refused, though the written command selects the target that builds
///   it. The driver hands the constant on whole, and libtest's `--exact` matches a test's full
///   path: with the registry's `ordinary` row of the replayed test gone, the bare name is the one
///   name a lane holds of its keeper and leaves no problem, and the name with text ahead of it,
///   with text behind it or with a blank behind it is refused and leaves the keeper's problem. The
///   driver hands on the literal's value, so the name with its first letter written as an escape is
///   the bare name.
/// - The litmus list ends at its closing parenthesis, the list of filters at its own, and the
///   frame's declaration with its word: a name behind each stands in no declaration and is
///   refused as one no command explains. A further assignment that `;` glues to a declaration,
///   with no blank between them, stands in none either: the reader takes no path of the glued
///   word from the declaration, so the planted filter of `storage::hit_tests` behind the list of
///   filters is refused.
/// - A declaration is a row's name directly ahead of `=` or `+=`, as its line's first word. An
///   assignment to a longer name that opens with a row's name, and a row's name behind another
///   word of its line, declare nothing that the table holds: a keeper's test in either is refused
///   as one no command explains. A row's name behind another word assigns the variable a second time,
///   and so does the script's own declaration behind a glued one: each takes that refusal as well.
#[test]
fn a_declared_name_is_held_to_the_targets_of_the_command_that_runs_it() {
    const SCRIPT: &str = "scripts/rust-lane.sh";
    const DRIVER: &str = "crates/kestrike-tools/src/quint_check/keyops.rs";
    const MOVED_CASE: &str =
        "storage::hit_tests::a_read_holds_its_lease_s_right_until_its_last_terminal";
    const LOOP: &str =
        "\"storage::litmus_tests::a_departed_failure_is_seen_with_its_terminal fill\"";
    const IGNORED: &str = "storage::churn_tests::churn_replay";
    let moved = |name: &str| {
        vec![format!(
            "the test {name} of storage that a lane runs in the library's target by name builds in storage_unit"
        )]
    };
    let unread_of = |name: &str| {
        format!(
            "{SCRIPT} names {name} outside a Cargo test command and a declaration that this check reads"
        )
    };
    let unread = unread_of(GATE_CASE);
    let plain = |file: &str, name: &str| {
        vec![format!(
            "{file} names {name} on a command that runs the ignored tests alone, and no ignored test has that name: the command runs no test of it"
        )]
    };
    let ignored = vec![format!(
        "{SCRIPT} names {IGNORED} on a command that runs no ignored test, and the name is an ignored test's: the command runs no test of it"
    )];
    let no_name = |file: &str, filter: &str| {
        vec![format!(
            "{file} names the filter {filter} where its command takes a test's whole name"
        )]
    };
    let unheld = |why: &str| {
        format!(
            "{SCRIPT} declares {GATE_CASE} as TSAN_POSITIVE, and {why}: the step's run holds no test of that name"
        )
    };
    let skipped = unheld("the skip of TSAN_CONTROL leaves it out");
    let untaken = unheld("no filter of TSAN_FILTERS takes it");
    let rows = [
        (
            SCRIPT,
            CONTROL.to_owned(),
            format!("TSAN_CONTROL={MOVED_CASE}"),
            moved(MOVED_CASE),
        ),
        (
            SCRIPT,
            CONTROL.to_owned(),
            "TSAN_CONTROL=storage::gate::".to_owned(),
            [no_name(SCRIPT, "storage::gate::"), vec![skipped.clone()]].concat(),
        ),
        (
            SCRIPT,
            CONTROL.to_owned(),
            "TSAN_CONTROL=storage::gate::tests::".to_owned(),
            [no_name(SCRIPT, "storage::gate::tests::"), vec![skipped]].concat(),
        ),
        (
            SCRIPT,
            format!("TSAN_POSITIVE={GATE_CASE}"),
            format!("TSAN_POSITIVE={MOVED_CASE}"),
            vec![],
        ),
        (
            SCRIPT,
            format!("TSAN_POSITIVE={GATE_CASE}"),
            "TSAN_POSITIVE=storage::gate::tests::".to_owned(),
            no_name(SCRIPT, "storage::gate::tests::"),
        ),
        (
            SCRIPT,
            "TSAN_FILTERS=(storage:: ".to_owned(),
            "TSAN_FILTERS=(storage::hit_tests:: ".to_owned(),
            vec![untaken.clone()],
        ),
        (
            SCRIPT,
            "TSAN_FILTERS=(storage:: ".to_owned(),
            "TSAN_FILTERS=(storage::readiness:: ".to_owned(),
            vec![
                format!(
                    "{SCRIPT} names the filter storage::readiness::, which opens no test of storage_unit"
                ),
                untaken,
            ],
        ),
        (
            SCRIPT,
            "TSAN_FILTERS=(storage:: ".to_owned(),
            "TSAN_FILTERS=(storage::gate:: ".to_owned(),
            vec![],
        ),
        (
            SCRIPT,
            "TSAN_FRAME=storage::gate::tests::contend".to_owned(),
            "TSAN_FRAME=storage::gate::".to_owned(),
            vec![],
        ),
        (
            SCRIPT,
            "TSAN_FRAME=storage::gate::tests::contend".to_owned(),
            "TSAN_FRAME=storage::hit_tests::a_read".to_owned(),
            moved("storage::hit_tests::a_read"),
        ),
        (
            SCRIPT,
            LOOP.to_owned(),
            "\"storage:: fill\"".to_owned(),
            no_name(SCRIPT, "storage::"),
        ),
        (
            SCRIPT,
            LOOP.to_owned(),
            format!("\"{MOVED_CASE} fill\""),
            plain(SCRIPT, MOVED_CASE),
        ),
        (
            SCRIPT,
            LOOP.to_owned(),
            format!("\"{CHURN_CASE} fill\""),
            plain(SCRIPT, CHURN_CASE),
        ),
        (
            SCRIPT,
            format!("TSAN_POSITIVE={GATE_CASE}"),
            format!("TSAN_POSITIVE={IGNORED}"),
            ignored.clone(),
        ),
        (
            SCRIPT,
            CONTROL.to_owned(),
            format!("TSAN_CONTROL={IGNORED}"),
            ignored.clone(),
        ),
        (
            SCRIPT,
            "TSAN_FILTERS=(storage:: ".to_owned(),
            format!("TSAN_FILTERS=(storage:: {IGNORED} "),
            ignored,
        ),
        (
            SCRIPT,
            "\n)\nLITMUS_ROUNDS=".to_owned(),
            format!("\n)\nLITMUS_EXTRA={GATE_CASE}\nLITMUS_ROUNDS="),
            vec![unread.clone()],
        ),
        (
            SCRIPT,
            "\n)\nLITMUS_ROUNDS=".to_owned(),
            format!("\n)\nLITMUS_TESTS_EXTRA={GATE_CASE}\nLITMUS_ROUNDS="),
            vec![unread.clone()],
        ),
        (
            SCRIPT,
            "\n)\nLITMUS_ROUNDS=".to_owned(),
            format!("\n)\nreadonly TSAN_CONTROL={GATE_CASE}\nLITMUS_ROUNDS="),
            vec![unread.clone(), twice("TSAN_CONTROL")],
        ),
        (
            SCRIPT,
            "native::hosted::)".to_owned(),
            format!("native::hosted::) EXTRA={GATE_CASE}"),
            vec![unread.clone()],
        ),
        (
            SCRIPT,
            "TSAN_FRAME=storage::gate::tests::contend".to_owned(),
            format!("TSAN_FRAME=storage::gate::tests::contend EXTRA={GATE_CASE}"),
            vec![unread.clone()],
        ),
        (
            SCRIPT,
            "native::hosted::)".to_owned(),
            format!("native::hosted::);EXTRA={GATE_CASE}"),
            vec![unread.clone()],
        ),
        (
            SCRIPT,
            "native::hosted::)".to_owned(),
            format!("native::hosted::);TSAN_CONTROL={MOVED_CASE}"),
            vec![
                unread_of(MOVED_CASE),
                unread_of(&CONTROL["TSAN_CONTROL=".len()..]),
                twice("TSAN_CONTROL"),
            ],
        ),
        (
            SCRIPT,
            format!("TSAN_POSITIVE={GATE_CASE}"),
            format!("TSAN_POSITIVE={GATE_CASE};TSAN_CONTROL={MOVED_CASE}"),
            vec![unread.clone(), unread_of(MOVED_CASE), twice("TSAN_CONTROL")],
        ),
        (
            SCRIPT,
            "TSAN_FRAME=storage::gate::tests::contend".to_owned(),
            format!("TSAN_FRAME=storage::gate::tests::contend;EXTRA={GATE_CASE}"),
            vec![unread_of("storage::gate::tests::contend"), unread],
        ),
        (
            SCRIPT,
            "\n)\nLITMUS_ROUNDS=".to_owned(),
            "\n)\nTSAN_FILTERS+=(storage::);TSAN_EXTRA=storage::hit_tests::\nLITMUS_ROUNDS="
                .to_owned(),
            vec![unread_of("storage::"), unread_of("storage::hit_tests::")],
        ),
        (
            DRIVER,
            "\"storage::keyops_replay_tests::generated_keyops_traces_replay\"".to_owned(),
            "\"storage::\"".to_owned(),
            no_name(DRIVER, "storage::"),
        ),
        (
            DRIVER,
            "\"storage::keyops_replay_tests::generated_keyops_traces_replay\"".to_owned(),
            format!("\"cargo test -p kestrike --test storage_unit -- --exact {MOVED_CASE}\""),
            vec![unread_in(DRIVER, MOVED_CASE)],
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, from, to, problems) in rows {
        let scratch = Top::new();
        with_storage(&scratch);
        replace_in(&scratch.scratch.0.join(file), &from, &to);
        found.push((to.clone(), rule(&scratch, super::storage_unit_cited)));
        expected.push((to, problems));
    }
    assert_eq!(found, expected);
    let label = vec![unread_of(IGNORED)];
    let entries = [
        (format!("\n  \"index::a_loop {IGNORED}\"\n"), label.clone()),
        (format!("\n  \"{IGNORED} fill\"\n"), vec![]),
        (format!("\"index::a_loop {IGNORED}\""), label.clone()),
        (format!("\"{IGNORED} fill\""), vec![]),
        (IGNORED.to_owned(), vec![]),
        (format!("\" {IGNORED} fill\""), label.clone()),
        (format!("\"{IGNORED}\tfill\""), label.clone()),
        (format!("\n  \"x.rs - {IGNORED}:1\"\n"), label.clone()),
        (
            format!("# {IGNORED}\n"),
            vec![unread_of(IGNORED), no_close("LITMUS_TESTS")],
        ),
        (format!("\"{IGNORED} {IGNORED}\""), label),
    ];
    defined("kestrike/src/storage/churn_tests.rs", IGNORED);
    let found: Vec<_> = entries
        .iter()
        .map(|(entry, _)| {
            let list = format!("LITMUS_TESTS+=({entry})\n");
            (entry.clone(), judged(&list))
        })
        .collect();
    assert_eq!(found, entries);
    const REPLAYED: &str = "storage::keyops_replay_tests::generated_keyops_traces_replay";
    const COMMITTED: &str = "storage::keyops_replay_tests::committed_keyops_traces_replay";
    let unnamed = format!("the module storage::keyops_replay_tests:: of storage{NO_LANE}");
    let padded = vec![
        unnamed.clone(),
        format!(
            "{DRIVER} names {REPLAYED} outside a Cargo test command and a declaration that this check reads"
        ),
    ];
    let unrun = plain(DRIVER, COMMITTED);
    let values = [
        (format!("\"{REPLAYED}\""), vec![]),
        (
            format!("\"{}\"", REPLAYED.replacen('s', "\\x73", 1)),
            vec![],
        ),
        (format!("\"replay {REPLAYED}\""), padded.clone()),
        (format!("\"{REPLAYED} replay\""), padded.clone()),
        (format!("\"{REPLAYED} \""), padded.clone()),
        (format!("\"{REPLAYED}\".split_at(1).1"), padded),
        (format!("\"{COMMITTED}\""), [vec![unnamed], unrun].concat()),
    ];
    defined("kestrike/src/storage/keyops_replay_tests.rs", COMMITTED);
    let found: Vec<_> = values
        .iter()
        .map(|(value, _)| {
            let scratch = Top::new();
            with_storage(&scratch);
            scratch.edit("scripts/test-registry.json", |registry| {
                for row in self::rows(registry) {
                    if field(row, "cfg") == "ordinary" && field(row, "id") == REPLAYED {
                        set(row, "target", "storage_unit");
                    }
                }
            });
            let driver = scratch.scratch.0.join(DRIVER);
            replace_in(&driver, &format!("\"{REPLAYED}\""), value);
            (value.clone(), rule(&scratch, super::storage_unit_cited))
        })
        .collect();
    assert_eq!(found, values);
}

/// Behind a form that keeps the reader from cutting a comment, a `#` that starts a shell word can open
/// one, also where it stands directly behind an operator, a parenthesis or the backquote that opens a
/// command, or in what the reader takes
/// for an expansion or a quote. With the registry's rows of
/// the keeper of [`CHURN_CASE`] gone, a command that stands behind such a `#`, and a name that stands
/// behind it on a command ahead of it, answer for no keeper and are refused. A command and its name
/// ahead of the `#` answer for the keeper, but not where the `#` is text, as behind an escaped blank,
/// and Bash hands on a word behind it, `--skip` or `--ignored`, by which the command runs no test of
/// the name.
#[test]
fn a_command_behind_a_hash_that_opens_a_word_answers_for_no_keeper() {
    const COMMAND: &str = "cargo test -p kestrike --lib -- --exact";
    let refused = vec![
        format!("the module storage::churn_tests:: of storage{NO_LANE}"),
        format!(
            "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
        ),
    ];
    let rows = [
        (
            format!("seen[0]=1 # {COMMAND} {CHURN_CASE}\n"),
            refused.clone(),
        ),
        (
            format!("seen[0]=1;# {COMMAND} {CHURN_CASE}\n"),
            refused.clone(),
        ),
        (format!("(true)# {COMMAND} {CHURN_CASE}\n"), refused.clone()),
        (format!("x=`# {COMMAND} {CHURN_CASE}\n`\n"), refused.clone()),
        (
            format!("seen=${{1:-{{}} # {COMMAND} {CHURN_CASE}\n"),
            refused.clone(),
        ),
        (
            format!("echo $'\\'' # it's {COMMAND} {CHURN_CASE}\n"),
            refused.clone(),
        ),
        (
            format!("{COMMAND} {CHURN_CASE} \\ # --skip {CHURN_CASE}\n"),
            [&refused[..], &refused[1..]].concat(),
        ),
        (
            format!("{COMMAND} {CHURN_CASE} $'a\\'b # ' --skip {CHURN_CASE}\n"),
            [&refused[..], &refused[1..]].concat(),
        ),
        (
            format!("{COMMAND} {CHURN_CASE} \\ # --ignored\n"),
            refused.clone(),
        ),
        (
            format!("seen[0]=1; {COMMAND} {GATE_CASE} # {CHURN_CASE}\n"),
            refused,
        ),
        (
            format!("seen[0]=1; {COMMAND} {CHURN_CASE} # a note\n"),
            vec![],
        ),
    ];
    let found: Vec<_> = rows
        .iter()
        .map(|(line, _)| (line.clone(), sole_line(line)))
        .collect();
    assert_eq!(found, rows);
}

/// Bash runs a Cargo command that stands on a line only where the words ahead of `cargo` run what
/// follows them. With the registry's rows of the keeper of [`CHURN_CASE`] gone, each line names a test
/// of it behind such words.
/// - Run, with no problem: behind assignments, one of Cargo's own settings among them; behind the
///   script's `step` or `judged` with a name, its `deadline` with a limit and an `env` with its
///   operands, options first; and behind the operator that ends another command, which Bash passes:
///   `true` ahead of `&&` and `false` ahead of `||`.
/// - Not run, so that the name is refused and the keeper keeps its problem: as the words that `printf`
///   formats and `echo` prints, where `cargo` is the value of `env`'s `-u` or the file of a
///   redirection, and behind an assignment that `step` takes for the command's name.
/// - Not run either: behind an `env` whose option stands behind an assignment, where `env` takes
///   `-u` for the command's name and starts no Cargo.
/// - Run by Bash and read as no command: on a line with an assignment ahead of the command, the line's,
///   `env`'s or one that `export` makes for the commands behind it, to a variable from which Cargo takes
///   flags for the compiler. Cargo then builds another crate than the one whose
///   lists judge the name, as the Loom build, which leaves whole modules out, and passes with no
///   test run.
/// - Never reached: behind `false` ahead of `&&`, and behind `true` or `:` ahead of `||`, with
///   operands, behind an assignment, glued to the command ahead of it and with a command that passes
///   between the two.
#[test]
fn a_command_that_the_words_ahead_of_it_do_not_run_answers_for_no_keeper() {
    const COMMAND: &str = "cargo test -p kestrike --lib -- --exact";
    let run = [
        "FLAG=on ",
        "CARGO_TERM_COLOR=never ",
        "step extra deadline 1m env -u RUSTFLAGS FLAG=on ",
        "step extra env -u RUSTFLAGS -u CARGO_ENCODED_RUSTFLAGS FLAG=on OTHER=off ",
        "judged seen ",
        "true && ",
        "false || ",
        "echo x 2>&1 && ",
    ];
    let refused = vec![
        format!("the module storage::churn_tests:: of storage{NO_LANE}"),
        format!(
            "scripts/rust-lane.sh names {CHURN_CASE} outside a Cargo test command and a declaration that this check reads"
        ),
    ];
    let not_run = [
        "printf -v recipe '%s ' ",
        "echo ",
        "step extra env -u ",
        "echo x >& ",
        "step extra FLAG=on ",
        "step extra env FLAG=on -u RUSTFLAGS ",
        "env -u RUSTFLAGS FLAG=on -u CARGO_ENCODED_RUSTFLAGS ",
        "RUSTFLAGS='--cfg loom' ",
        "FLAG=on RUSTFLAGS=--cfg=loom ",
        "CARGO_ENCODED_RUSTFLAGS=--cfg=loom ",
        "CARGO_BUILD_RUSTFLAGS=--cfg=loom ",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS=--cfg=loom ",
        "step extra deadline 1m env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS='--cfg loom' ",
        "export RUSTFLAGS='--cfg loom'; ",
        "false && ",
        "true || ",
        ": || ",
        "false with operands && ",
        "FLAG=on false && ",
        "echo x;false && ",
        "false 2>&1 && ",
        "false && true && ",
    ];
    let rows: Vec<_> = (run.iter().map(|ahead| (*ahead, vec![])))
        .chain(not_run.iter().map(|ahead| (*ahead, refused.clone())))
        .collect();
    let found: Vec<_> = rows
        .iter()
        .map(|(ahead, _)| {
            (
                *ahead,
                sole_line(&format!("{ahead}{COMMAND} {CHURN_CASE}\n")),
            )
        })
        .collect();
    assert_eq!(found, rows);
}

/// Two ends of a segment whose last character continues a Rust identifier and is no letter, no
/// number and no `_`: the middle dot U+00B7 and the Devanagari vowel sign U+093E.
const CONTINUED: [&str; 2] = ["a\u{b7}", "\u{915}\u{93e}"];

/// The script readers' left boundary follows Rust's identifier rule: `host` or `storage` behind a
/// character that continues an identifier is the end of a longer segment and starts no path of
/// its tree. The name of `storage` so stays unread, and its module keeps the problem of a module
/// that no lane names.
#[test]
fn a_tree_s_name_behind_a_character_that_continues_an_identifier_starts_no_path_of_the_tree() {
    for before in CONTINUED {
        let scratch = Top::new();
        let line = format!("MOUNT_EXTRA=index::{before}host::checks::sample\n");
        append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), &line);
        assert_eq!(rule(&scratch, super::host_cited), [""; 0], "{line}");
        let scratch = Top::new();
        with_storage(&scratch);
        scratch.edit("scripts/test-registry.json", |registry| {
            rows(registry).retain(|row| !field(row, "id").starts_with("storage::churn_tests::"));
        });
        let line = format!("TSAN_EXTRA=index::{before}storage::churn_tests::a_name\n");
        append_to(&scratch.scratch.0.join("scripts/rust-lane.sh"), &line);
        assert_eq!(
            rule(&scratch, super::storage_unit_cited),
            [format!(
                "the module storage::churn_tests:: of storage{NO_LANE}"
            )],
            "{line}"
        );
    }
}

/// The script readers' segments follow Rust's identifier rule: a segment that holds a character
/// which continues an identifier and is no letter, no number and no `_`, the middle dot or a
/// Devanagari vowel sign, is read to its end, so the path is refused under its whole name, in
/// the lane script and in a string of the keyops driver.
#[test]
fn a_segment_with_a_character_that_continues_an_identifier_is_read_whole() {
    const SCRIPT: &str = "scripts/rust-lane.sh";
    const DRIVER: &str = "crates/kestrike-tools/src/quint_check/keyops.rs";
    let marked = "\u{915}\u{93f}\u{924}\u{93e}\u{92c}";
    let rows = [
        (SCRIPT, "host::a\u{b7}b::case".to_owned()),
        (SCRIPT, format!("host::{marked}::reads")),
        (DRIVER, "host::a\u{b7}b::case".to_owned()),
        (SCRIPT, format!("storage::{marked}::reads")),
        (SCRIPT, "storage::a\u{b7}b::reads".to_owned()),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (file, name) in rows {
        let scratch = Top::new();
        with_storage(&scratch);
        let named = match file {
            SCRIPT => format!("MOUNT_EXTRA={name}\n"),
            _ => format!("const EXTRA: &str = \"{name}\";\n"),
        };
        append_to(&scratch.scratch.0.join(file), &named);
        found.push((file, rule(&scratch, super::storage_unit_cited)));
        expected.push((file, vec![unread_in(file, &name)]));
    }
    assert_eq!(found, expected);
}

/// [`super::shell_code`] cuts a line at the first `#` that starts a shell word outside quotes and
/// outside a parameter expansion. The rows hold a `#` that starts a word at the line's start,
/// behind a blank and behind `;`; the function's own comment names the other characters. A `#`
/// inside a word, behind a parenthesis, between `${` and the `}` that closes it, inside single or
/// double quotes or behind a backslash is text, and a blank behind a backslash starts no word.
#[test]
fn the_shell_reader_ends_a_line_at_the_first_hash_that_starts_a_word_outside_quotes() {
    let rows = [
        ("a=1 # b", "a=1 "),
        ("# b", ""),
        ("  # b", "  "),
        ("a;# b", "a;"),
        ("a#b r#type $# ${#c} # d", "a#b r#type $# ${#c} "),
        ("\"a # b\" # c", "\"a # b\" "),
        ("'a # b' # c", "'a # b' "),
        ("'# a' \"# b\" # c", "'# a' \"# b\" "),
        ("\"a\\\" # b\" # c", "\"a\\\" # b\" "),
        ("'a\\' # b", "'a\\' "),
        ("a \\# b # c", "a \\# b "),
        ("a\\ # b", "a\\ # b"),
        ("x=${y/ #/} a=b", "x=${y/ #/} a=b"),
        ("code=${line%% #*} a=b", "code=${line%% #*} a=b"),
        ("${a:-${b/ #/}} # c", "${a:-${b/ #/}} "),
        (
            "[[ $line =~ ^[[:space:]]*(#.*)?$ ]] && a=b",
            "[[ $line =~ ^[[:space:]]*(#.*)?$ ]] && a=b",
        ),
        ("x=$(true)#b", "x=$(true)#b"),
        ("(true)#b", "(true)#b"),
        ("x=$(true) # b", "x=$(true) "),
        ("a\r# b", "a\r# b"),
        ("a=b", "a=b"),
    ];
    let found: Vec<&str> = rows
        .iter()
        .map(|(line, _)| super::shell_code(line).0)
        .collect();
    let expected: Vec<&str> = rows.iter().map(|(_, code)| *code).collect();
    assert_eq!(found, expected);
}

/// A `loom` entry places its tests in its own target. One model of the case's own, whose test
/// holds the model's segment, is entered twice with its `target` alone changed: as an entry of
/// another crate's target it places no test in the kernel library's target, and as an entry of
/// the kernel library's target it places a test of `host` there, which the rule refuses.
#[test]
fn a_loom_entry_of_another_crate_s_target_places_no_test_of_host_in_the_library() {
    const NAME: &str = "host::placed_model::a_case_no_source_defines";
    let entry = |target: &str| {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", |inventory| {
            let Value::Object(models) = at_mut(inventory, &["loom"]) else {
                panic!("the inventory holds its loom entries");
            };
            let model = format!(r#"{{"target": "{target}", "tests": ["{NAME}"]}}"#);
            models.insert("placed_model", parsed(&model));
        });
        rule(&scratch, super::host_cited)
    };
    let placed = format!(
        "the test {NAME} of host that a lane runs in the library's target by name builds in failover_unit"
    );
    assert_eq!(
        [entry("kept_threads"), entry("kestrike")],
        [Vec::new(), vec![placed]]
    );
}

/// The kernel library's Loom build alone compiles the tests of a Loom-only keeper, so a name a
/// lane runs under such a keeper is refused unless a `loom` entry of the kernel library's target
/// names it. An entry of another crate's target answers for no test of the kernel crate: a name
/// that an entry of the orderings record of the lane `loom` places, which no source outside Loom
/// holds, is refused alike with and without that entry, whose model's segment the name holds.
#[test]
fn a_loom_entry_of_another_crate_s_target_answers_for_no_name_a_lane_runs_in_the_library() {
    const NAME: &str = "storage::credit_model::foreign_model::a_case_no_source_defines";
    let named = |foreign: bool| {
        let scratch = Top::new();
        killed(&scratch, "loom", NAME);
        scratch.edit("scripts/test-inventory.json", |inventory| {
            if foreign {
                let Value::Object(models) = at_mut(inventory, &["loom"]) else {
                    panic!("the inventory holds its loom entries");
                };
                let model = format!(r#"{{"target": "kept_threads", "tests": ["{NAME}"]}}"#);
                models.insert("foreign_model", parsed(&model));
            }
        });
        rule(&scratch, super::storage_unit_cited)
    };
    let alone = vec![format!("the test {NAME}{LOOM_ALONE}")];
    assert_eq!([named(false), named(true)], [alone.clone(), alone]);
}

#[test]
fn a_cited_test_of_host_missing_from_failover_unit_s_entry_is_a_problem() {
    let scratch = Top::new();
    let cited = super::cited(&scratch.loaded());
    let dropped = committed_names(&FAILOVER_UNIT_TESTS)
        .into_iter()
        .find(|test| test.starts_with("host::") && cited.contains(&Text::from(test.as_str())))
        .expect("failover_unit's committed tests hold a cited test of host");
    scratch.edit("scripts/test-inventory.json", |inventory| {
        if let Value::Array(tests) = at_mut(inventory, &FAILOVER_UNIT_TESTS) {
            tests.retain(|test| !matches!(test, Value::String(name) if *name == dropped.as_str()));
        }
    });
    let missing = format!(
        "the cited test {dropped} of failover_unit is missing from failover_unit's tests in scripts/test-inventory.json"
    );
    assert_eq!(
        rule(&scratch, super::host_cited),
        std::slice::from_ref(&missing)
    );
    assert_eq!(rule(&scratch, super::failover_unit_cited), [""; 0]);
    let found = checked_problems(&scratch);
    assert!(found.contains(&missing), "{found:?}");
}

/// `failover_unit` builds the tests of `failover` less its keepers' and the tests of `host`, so its
/// entry holds a name of `host` as it holds one of `failover`: an uncited one is refused as
/// uncited, and a name outside both trees or under a keeper of `failover` as one the target does
/// not build.
#[test]
fn a_name_in_failover_unit_s_entry_is_held_to_the_target_s_two_trees() {
    let entry = |name: &str| {
        let scratch = Top::new();
        scratch.edit("scripts/test-inventory.json", |inventory| {
            push_name(inventory, &FAILOVER_UNIT_TESTS, name);
        });
        let host = rule(&scratch, super::host_cited);
        (rule(&scratch, super::failover_unit_cited), host)
    };
    let uncited = |name: &str| {
        format!(
            "failover_unit's tests in scripts/test-inventory.json hold {name}, which no record of the workspace job cites"
        )
    };
    let unbuilt = |name: &str| {
        format!(
            "failover_unit's tests in scripts/test-inventory.json name {name}, which the target does not build"
        )
    };
    let kept = "failover::tenure_replay_tests::a_case_no_record_names";
    let rows = [
        (HOSTED, uncited(HOSTED)),
        ("hosted::a_case", unbuilt("hosted::a_case")),
        ("host", unbuilt("host")),
        ("net::put_tests::a_case", unbuilt("net::put_tests::a_case")),
        (kept, unbuilt(kept)),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (name, problem) in rows {
        found.push((name, entry(name)));
        expected.push((name, (vec![problem], Vec::new())));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_plant_whose_proof_is_a_test_of_host_builds_in_failover_unit() {
    let scratch = Top::new();
    write_plants(
        &scratch,
        &[
            ("a-net", "net::put_tests::a_case", Some("net_unit")),
            ("b-host", "host::serve_tests::a_case", Some("failover_unit")),
            ("c-host-unnamed", "host::serve_tests::another_case", None),
            (
                "d-host-elsewhere",
                "host::agent::tests::a_case",
                Some("storage_unit"),
            ),
        ],
    );
    assert_eq!(
        rule(&scratch, super::plant_targets),
        [
            plant_problem("c-host-unnamed", "host::serve_tests::another_case"),
            plant_problem("d-host-elsewhere", "host::agent::tests::a_case"),
        ]
    );
}

fn renamed_out_of_host(value: &mut Value) {
    match value {
        Value::String(name) if name.starts_with(&Text::from("host::")) => {
            *name = crate::text::text!("un", name.clone());
        }
        Value::Array(items) => items.iter_mut().for_each(renamed_out_of_host),
        Value::Object(object) => {
            if let Some(test) = object.get_mut("test") {
                renamed_out_of_host(test);
            }
        }
        _ => {}
    }
}

/// The second tree is held to its citations as the first is: a catalog whose records of the
/// workspace job cite no test of `host` leaves the rule nothing to hold the entry to.
#[test]
fn a_catalog_that_cites_no_test_of_host_is_a_problem() {
    let scratch = Top::new();
    scratch.edit("verification/obligations.json", |catalog| {
        let Value::Array(records) = at_mut(catalog, &["records"]) else {
            panic!("the catalog holds its records");
        };
        for record in records {
            if field(record, "job") == "workspace" {
                renamed_out_of_host(at_mut(record, &["tests"]));
                renamed_out_of_host(at_mut(record, &["controls"]));
            }
        }
    });
    assert_eq!(
        rule(&scratch, super::host_cited),
        ["no test of host in failover_unit is cited by a record of the workspace job"]
    );
}

/// The definition of the wrapping macro that the check holds, in the text of the cache crate's `mod.rs`.
const WRAPPER: &str = "#[cfg(test)]\nmacro_rules! test_module {\n    ($visibility:vis mod $name:ident;) => {\n        unit_test! { #[cfg(any())] fn dropped() {} $visibility mod $name; }\n    };\n}\n";

const NET_ROOT: &str = "#[cfg(test)]\nmacro_rules! unit_test {\n    ($($test:tt)*) => { $crate::net_unit_test! { $($test)* } };\n}\n";

/// `net_library_of` gives the problems that [`super::net_library`] finds in a cache crate of `files`
/// alone, each named below the crate's `src`, and the prefixes of the tests that it takes for the
/// library target's.
fn net_library_of(files: &[(&str, &str)]) -> (Vec<String>, Vec<String>) {
    let found = super::net_library(&crate_of(files).loaded()).expect("the rule reads its inputs");
    let found = found.unwrap_or_else(|problem| panic!("{problem}"));
    (shown(&found.problems), found.kept.into_iter().collect())
}

/// `crate_of` returns a checkout whose cache crate holds `files` alone.
fn crate_of(files: &[(&str, &str)]) -> Top {
    let scratch = Top::new();
    let crates = scratch.scratch.0.join("crates");
    fs::remove_file(&crates).expect("the link is removed");
    for (file, text) in files {
        put(&crates.join("kestrike/src"), file, text.as_bytes());
    }
    scratch
}

#[test]
fn the_cache_crate_defines_the_wrapping_macro_once_in_the_form_the_check_holds() {
    let source = top().join(super::SOURCE);
    assert!(super::wrapper_held(&source).expect("the sources read"));
}

/// The simulation worker's root passes the tokens of each root macro through, once, so a wrapped module
/// compiles in the worker's target whichever unit target keeps its tests. A root macro there that drops its
/// tokens takes that tree's wrapped modules out of the worker, and the worker still builds.
#[test]
fn the_worker_s_root_passes_each_root_macro_s_tokens_through() {
    let root = top().join(super::SOURCE).join("worker.rs");
    let text = fs::read_to_string(root).expect("the root reads");
    for tree in ["library", "net", "failover", "storage", "cell", "command"] {
        let head = format!("macro_rules! {tree}_unit_test {{\n");
        let passed = format!("{head}    ($($test:tt)*) => {{ $($test)* }};\n}}\n");
        assert_eq!(text.matches(&head).count(), 1, "{tree}");
        assert_eq!(text.matches(&passed).count(), 1, "{tree}");
    }
}

/// A source that the walk cannot read, or whose tokens it cannot read, may define the macro a second time, so
/// the definition is held only where each `.rs` file below the sources reads.
#[test]
fn a_source_that_does_not_read_leaves_the_wrapping_macro_unheld() {
    let deep = format!("// test_module\n{}{}\n", "(".repeat(129), ")".repeat(129));
    let rows: [(&[u8], bool); 4] = [
        (b"", true),
        (b"// test_module\n", true),
        (b"// A byte that is no UTF-8: \xff\n", false),
        (deep.as_bytes(), false),
    ];
    for (bytes, held) in rows {
        let scratch = crate_of(&[("mod.rs", WRAPPER)]);
        let source = scratch.scratch.0.join(super::SOURCE);
        put(&source, "beside.rs", bytes);
        let found = super::wrapper_held(&source).expect("the sources list");
        assert_eq!(found, held, "{}", String::from_utf8_lossy(bytes));
    }
}

/// Below the `unit_test!` of `net` a wrapped module has the standing of its plain declaration: no
/// problem, and its tests stay outside the library's target.
#[test]
fn a_wrapped_declaration_stands_as_the_plain_one_does() {
    let gates = [
        "#[cfg(test)]",
        "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\"))]",
    ];
    for gate in gates {
        for visible in ["", "pub ", "pub(crate) ", "pub(in crate::net) "] {
            for declared in [
                format!("{visible}mod probe;"),
                format!("test_module! {{ {visible}mod probe; }}"),
            ] {
                let root = format!("{NET_ROOT}{gate}\n{declared}\n");
                let files = [
                    ("mod.rs", WRAPPER),
                    ("net/mod.rs", &root),
                    ("net/probe.rs", ""),
                ];
                assert_eq!(
                    net_library_of(&files),
                    (vec![], vec![]),
                    "{gate} {declared}"
                );
            }
        }
    }
}

/// Each row breaks one thing that the check holds a wrap to: the macro's one definition, or the one
/// form of a call. A rule that trusts the macro's name passes every row but the last.
#[test]
fn a_wrap_outside_the_form_the_check_holds_is_an_unread_macro_call() {
    const CALL: &str = "#[cfg(test)]\ntest_module! { mod probe; }\n";
    let one_target = WRAPPER.replace("unit_test! {", "$crate::library_unit_test! {");
    let no_cfg = WRAPPER.replace("#[cfg(test)]\n", "");
    let wider_cfg = WRAPPER.replace("cfg(test)", "cfg(any(test, feature = \"measure\"))");
    let twice = format!("{WRAPPER}{WRAPPER}");
    let stacked = format!("#[allow(unused_macros)]\n{WRAPPER}");
    let nested = format!("#[cfg(test)]\nmod inner {{\n{WRAPPER}}}\n");
    let gated = format!("#![cfg(test)]\n{WRAPPER}");
    let other_rules = "mod inner {\n    macro_rules! test_module { () => {}; }\n}\n";
    let elsewhere = "// test_module! stands in another file.\n";
    let definitions = [
        ("", ""),
        (elsewhere, WRAPPER),
        (WRAPPER, WRAPPER),
        (WRAPPER, other_rules),
        (&twice, ""),
        (&one_target, ""),
        (&no_cfg, ""),
        (&wider_cfg, ""),
        (&stacked, ""),
        (&nested, ""),
        (&gated, ""),
    ];
    let calls = [
        "test_module! { mod probe; }\n",
        "#[cfg(any(test, feature = \"measure\"))]\ntest_module! { mod probe; }\n",
        "#[cfg(all(test, loom))]\ntest_module! { mod probe; }\n",
        "#[cfg(all(test, not(loom), target_os = \"linux\", target_pointer_width = \"64\"))]\ntest_module! { mod probe; }\n",
        "#[cfg(all(test, target_arch = \"aarch64\", target_os = \"linux\", not(miri), not(loom)))]\ntest_module! { mod probe; }\n",
        "#[cfg(all(test, loom, target_os = \"linux\", target_pointer_width = \"64\"))]\ntest_module! { mod probe; }\n",
        "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\ntest_module! { mod probe; }\n",
        "#[allow(dead_code)]\n#[cfg(test)]\ntest_module! { mod probe; }\n",
        "/// A line.\n#[cfg(test)]\ntest_module! { mod probe; }\n",
        "#[cfg(test)]\n/// A line.\ntest_module! { mod probe; }\n",
        "#[cfg(test)]\ntest_module! { #[path = \"probe.rs\"] mod probe; }\n",
        "#[cfg(test)]\ntest_module! { mod probe; mod other; }\n",
        "#[cfg(test)]\ntest_module! { mod probe {} }\n",
        "#[cfg(test)]\ntest_module! {mod probe;}\n",
        "#[cfg(test)]\ntest_module! {\n    mod probe;\n}\n",
        "#[cfg(test)]\ntest_module! { mod /* c */ probe; }\n",
        "#[cfg(test)]\ntest_module!( mod probe; );\n",
        "#[cfg(test)]\ncrate::test_module! { mod probe; }\n",
        "#[cfg(test)]\nother_module! { mod probe; }\n",
    ];
    let rows = definitions.map(|(root, probe)| (root, probe, CALL));
    for (root, probe, call) in rows
        .into_iter()
        .chain(calls.map(|call| (WRAPPER, "", call)))
    {
        let net = format!("{NET_ROOT}{call}");
        let files = [
            ("mod.rs", root),
            ("net/mod.rs", &net),
            ("net/probe.rs", probe),
        ];
        let name = if call.contains("other_module") {
            "other_module"
        } else {
            "test_module"
        };
        let problem = format!(
            "{}mod.rs calls the macro {name}{}",
            super::NET,
            super::MACRO_CALL
        );
        assert_eq!(
            net_library_of(&files),
            (vec![problem], vec![]),
            "{root}{probe}{call}"
        );
    }
}

/// The check counts the definitions of the wrapping macro over the `.rs` files below the crate's `src`. A
/// source that the crate loads from elsewhere can hold a second one, which shadows the first at a call. So the
/// check refuses a tree with such a load, in the crate's root, beside the four trees or in one, and names the
/// file. The loads that the crate has, of `.rs` files below its `src`, draw no problem.
#[test]
fn a_source_that_can_define_the_wrapping_macro_out_of_the_check_s_sight_is_a_problem() {
    const OTHER: &str = "macro_rules! test_module { ($($any:tt)*) => {}; }\n";
    let net = format!("{NET_ROOT}#[cfg(test)]\ntest_module! {{ mod probe; }}\n");
    let found = |file: &str, text: &str, linked: bool| {
        let held = |own: &str| if file == own { text } else { "" };
        let scratch = crate_of(&[
            ("mod.rs", &format!("{WRAPPER}{}", held("mod.rs"))),
            ("beside.rs", held("beside.rs")),
            ("deep/inner.rs", held("deep/inner.rs")),
            ("net/mod.rs", &net),
            ("net/probe.rs", ""),
            ("net/held.rs", held("net/held.rs")),
            ("defs.inc", OTHER),
            ("../outside/mod.rs", OTHER),
        ]);
        if linked {
            let link = scratch.scratch.0.join("crates/kestrike/src/linked");
            symlink("../outside", link).expect("the link is made");
        }
        rule(&scratch, super::outside_keepers)
    };
    let refused = |file: &str, words: &str| {
        [format!(
            "crates/kestrike/src/{file}{words}{}",
            super::UNCOUNTED
        )]
    };
    let loads = [
        "#[macro_use]\n#[path = \"DIR/defs.inc\"]\nmod defs;\n",
        "#[macro_use]\n#[path /* a */ = \"DIR/defs.inc\"]\nmod defs;\n",
        "#[cfg_attr(test, macro_use, path = \"DIR/defs.inc\")]\nmod defs;\n",
        "#[macro_use]\n#[path = \"DIR/../outside/mod.rs\"]\nmod defs;\n",
        "#[macro_use]\n#[path = concat!(\"DIR/defs\", \".inc\")]\nmod defs;\n",
        "#[macro_use]\n#[path = \"DIR/../outside\"]\nmod held {\n    #[macro_use]\n    #[path = \"mod.rs\"]\n    mod defs;\n}\n",
        "include!(\"DIR/defs.inc\");\n",
        "::core::include!(\"DIR/../outside/mod.rs\");\n",
        "include!(concat!(env!(\"OUT_DIR\"), \"/defs.rs\"));\n",
        "use core::include as load;\nload!(\"DIR/defs.inc\");\n",
        "macro_rules! load { () => { include!(\"DIR/defs.inc\"); }; }\nload! {}\n",
        "macro_rules! load { () => { include!(\"../defs.rs\"); }; }\n",
    ];
    let walked = [
        "",
        "::core::include!(\"DIR/mod.rs\");\n",
        "#[path = \"DIR/deep/inner.rs\"]\nmod held;\n",
        "macro_rules! load { () => { include!(\"inner.rs\"); }; }\n",
        "// include!(\"defs.inc\");\nconst A: &str = \"#[path = \\\"defs.inc\\\"]\";\n",
    ];
    for file in ["mod.rs", "beside.rs", "deep/inner.rs", "net/held.rs"] {
        let up = if file.contains('/') { "../" } else { "" };
        let away = " loads a source that is no .rs file below the crate's src";
        for text in loads.map(|text| text.replace("DIR/", up)) {
            assert_eq!(
                found(file, &text, false),
                refused(file, away),
                "{file}: {text}"
            );
        }
        for text in walked.map(|text| text.replace("DIR/", up)) {
            assert_eq!(found(file, &text, false), [""; 0], "{file}: {text}");
        }
    }
    let link = " is a link to a directory";
    assert_eq!(found("mod.rs", "", true), refused("linked", link));
}

/// A keeper of `net` below a wrap loses its tests: the library's target drops the module, and the
/// target that compiles it drops the tests. Every target compiles all the same.
#[test]
fn a_keeper_of_net_at_or_below_a_wrapped_link_is_a_problem_and_keeps_no_test() {
    let keeper = format!("#[cfg(test)]\n{KEEPER}");
    let inline = "#[cfg(test)]\nmod inner {\n    #[cfg(test)]\n    LINK\n}\n";
    let rows = [
        ("#[cfg(test)]\nLINK\n", "net/probe.rs", "net::probe::"),
        (
            "#[cfg(test)]\nLINK\n",
            "net/probe/deep.rs",
            "net::probe::deep::",
        ),
        (inline, "net/inner/probe.rs", "net::inner::probe::"),
    ];
    for (declared, file, prefix) in rows {
        let read = |link: &str| {
            let root = format!("{NET_ROOT}{}", declared.replace("LINK", link));
            let between = ("net/probe.rs", "mod deep;\n");
            net_library_of(&[
                ("mod.rs", WRAPPER),
                ("net/mod.rs", &root),
                between,
                (file, &keeper),
            ])
        };
        assert_eq!(
            read("mod probe;"),
            (vec![], vec![prefix.to_owned()]),
            "{file}"
        );
        let problem = format!(
            "{}mod.rs declares the keeper probe{}",
            super::NET,
            super::WRAPPED
        );
        assert_eq!(
            read("test_module! { mod probe; }"),
            (vec![problem], vec![]),
            "{file}"
        );
    }
}

fn wrap_in(path: &Path, name: &str) {
    let plain = format!("\nmod {name};\n");
    replace_in(path, &plain, &format!("\ntest_module! {{ mod {name}; }}\n"));
}

/// `with_storage` holds no `mod.rs` of the cache crate, so the case writes the one it judges by.
#[test]
fn a_keeper_of_storage_at_or_below_a_wrapped_link_is_a_problem() {
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    fs::write(storage.with_file_name("mod.rs"), WRAPPER).expect("the root is written");
    assert_eq!(rule(&scratch, super::storage_unit_cited), [""; 0]);
    wrap_in(&storage.join("mod.rs"), "lookup_tests");
    let link = format!("mod.rs declares the keeper lookup_tests{}", super::WRAPPED);
    assert_eq!(
        rule(&scratch, super::storage_unit_cited),
        [unmounted_in("storage", "lookup_tests.rs", &link)]
    );

    let scratch = Top::new();
    let storage = with_storage(&scratch);
    fs::write(storage.with_file_name("mod.rs"), WRAPPER).expect("the root is written");
    let gate = "#[cfg(any(test, feature = \"measure\"))]\nmod hardware_tests;\n";
    let wrapped = "#[cfg(test)]\ntest_module! { mod hardware_tests; }\n";
    replace_in(&storage.join("device/spdk/mod.rs"), gate, wrapped);
    let link = format!(
        "device/spdk/mod.rs declares the keeper hardware_tests{}",
        super::WRAPPED
    );
    let expected: Vec<String> = ["batch", "cell", "gated"]
        .map(|tree| {
            format!(
                "the tree {SHOWN_TREES}/{tree}/mod.rs has no mount this check reads: crates/kestrike/src/storage/{link}"
            )
        })
        .to_vec();
    assert_eq!(rule(&scratch, super::cell_unit_cited), expected);
}

/// A keeper whose own chain stands plain is mounted once more below another declaration. While that one is
/// plain, both mounts list its tests in the library's target; a wrap there drops the second. The walk below a
/// wrap follows a file, an inline module and a `#[path]`, whatever `cfg` stands on the way, and ends on a
/// cycle; a wrap with no keeper below it draws no problem.
#[test]
fn a_keeper_mounted_again_below_a_wrap_is_a_problem() {
    const AGAIN: &str = "crates/kestrike/src/storage/mod.rs declares the ";
    let twin = "#[path = \"lookup_tests.rs\"]\nmod twin;\n";
    let kept = format!("{AGAIN}keeper again{}", super::WRAPPED);
    let below = "crates/kestrike/src/storage/again.rs calls the macro mounts";
    let open = [super::UNFOLLOWED, below, super::MACRO_MOUNT].concat();
    let excluded = "#[cfg(not(target_os = \"linux\"))]\n";
    let inline = "mod held {\n    #[path = \"../../lookup_tests.rs\"]\n    mod twin;\n}\n";
    let rows = [
        (twin.to_owned(), Some(kept.clone())),
        (
            format!("#[cfg(all(test, loom))]\n{twin}"),
            Some(kept.clone()),
        ),
        (format!("{excluded}{twin}"), Some(kept.clone())),
        (inline.to_owned(), Some(kept.clone())),
        ("mod between;\n".to_owned(), Some(kept)),
        ("#[path = \"childless.rs\"]\nmod twin;\n".to_owned(), None),
        ("#[path = \"again.rs\"]\nmod twin;\n".to_owned(), None),
        (
            "macro_rules! quiet { () => {}; }\nquiet! {}\ncrate::mounts! {}\n".to_owned(),
            Some(format!("{AGAIN}module again{open}")),
        ),
        (
            "macro_rules! pass { ($($t:tt)*) => { $($t)* }; }\npass! { crate::mounts! {} }\n"
                .to_owned(),
            Some(format!("{AGAIN}module again{open}").replace("mounts", "pass")),
        ),
    ];
    let own = "macro_rules! mounts { () => {}; }\n";
    let hidden = [
        format!("{own}crate::mounts! {{}}\n"),
        format!("mounts! {{}}\n{own}"),
        format!("mod inner {{ {own} }}\nmounts! {{}}\n"),
        format!("fn inner() {{ {own} }}\nmounts! {{}}\n"),
        format!("#[cfg(any())]\n/// A.\n{own}mounts! {{}}\n"),
        format!("{own}#[macro_use]\nmod inner {{}}\nmounts! {{}}\n"),
        format!("{own}#[path = \"childless.rs\"]\nmod twin;\nmounts! {{}}\n"),
        "mod inner { crate::mounts! {} }\n".to_owned(),
        "macro_rules! mounts { () => { crate::other! {} }; }\nmounts! {}\n".to_owned(),
    ];
    let refused = Some(format!("{AGAIN}module again{open}"));
    let listed = Some(format!("{AGAIN}module again{open}").replace("mounts", "thread_local"));
    let beside = format!("{own}mounts! {{}}\n#[cfg(test)]\ntest_module! {{ mod childless; }}\n");
    let rows = rows
        .into_iter()
        .chain(hidden.map(|text| (text, refused.clone())))
        .chain([("thread_local! { mod twin; }\n".to_owned(), listed)])
        .chain([(beside, None)]);
    let rows: Vec<_> = rows
        .chain([(format!("{own}mounts! {{}}\n"), None)])
        .collect();
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    fs::write(storage.with_file_name("mod.rs"), WRAPPER).expect("the root is written");
    put(&storage, "childless.rs", b"const A: u8 = 0;\n");
    put(&storage, "again/childless.rs", b"const A: u8 = 0;\n");
    put(
        &storage,
        "again/between.rs",
        twin.replace("lookup", "../lookup").as_bytes(),
    );
    append_to(&storage.join("mod.rs"), "\n#[cfg(test)]\nmod again;\n");
    // A `..` behind an inline module reads from the directory of the file that holds it.
    let write = |text: &str| {
        let [alone, directory] = ["again.rs", "again/mod.rs"].map(|file| storage.join(file));
        let (file, other) = match text == inline {
            true => (directory, alone),
            false => (alone, directory),
        };
        fs::write(file, text).expect("the file is written");
        let _ = fs::remove_file(other);
    };
    let found = || {
        let rules: [super::Rule; 2] = [super::storage_unit_cited, super::outside_keepers];
        rules.map(|judge| rule(&scratch, judge)).concat()
    };
    for (text, _) in &rows {
        write(text);
        assert_eq!(found(), [""; 0], "plain: {text}");
    }
    wrap_in(&storage.join("mod.rs"), "again");
    for (text, problem) in &rows {
        write(text);
        assert_eq!(found(), Vec::from_iter(problem.clone()), "wrapped: {text}");
    }

    // A file that its name mounts loads from the directory of its stem, and one that a `#[path]` mounts from its own.
    write("");
    let holder = "#[cfg(test)]\ntest_module! { mod lookup_tests; }\n";
    put(&storage, "holder.rs", holder.as_bytes());
    put(&storage, "holder/lookup_tests.rs", b"");
    append_to(&storage.join("mod.rs"), "\n#[cfg(test)]\nmod holder;\n");
    assert_eq!(found(), [""; 0]);
    let inner = "mod inner {\n    #[cfg(test)]\n    test_module! { mod arena_tests; }\n}\n";
    let moved = format!("#[path = \"device\"]\n{inner}");
    put(&storage, "holder.rs", moved.as_bytes());
    let declares = "crates/kestrike/src/storage/holder.rs declares the keeper ";
    let problem = |name: &str| [format!("{declares}{name}{}", super::WRAPPED)];
    assert_eq!(found(), problem("arena_tests"));
    put(&storage, "holder.rs", holder.as_bytes());
    let mounted = "\n#[cfg(test)]\n#[path = \"holder.rs\"]\nmod mounted;\n";
    append_to(&storage.join("mod.rs"), mounted);
    assert_eq!(found(), problem("lookup_tests"));
    // A comment in the attribute can hold a quote ahead of the value.
    let commented = mounted.replace("path =", "path /* \" */ =");
    replace_in(&storage.join("mod.rs"), mounted, &commented);
    assert_eq!(found(), problem("lookup_tests"));
    replace_in(&storage.join("mod.rs"), &commented, mounted);
    let moved = "#[cfg(test)]\ntest_module! { mod arena_tests; }\n";
    put(&storage, "device/holder.rs", moved.as_bytes());
    let through = mounted.replace("holder.rs", "device/holder.rs");
    replace_in(&storage.join("mod.rs"), mounted, &through);
    let below = problem("arena_tests").map(|text| text.replace("/holder.rs", "/device/holder.rs"));
    assert_eq!(found(), [below, problem("lookup_tests")].concat());

    let cell = format!("#[path = \"{CELL_TREES}/cell/mod.rs\"]\nmod twin;\n");
    put(&storage, "again.rs", cell.as_bytes());
    let tree = format!("the tree {SHOWN_TREES}/cell/mod.rs is mounted again where ");
    let problem = format!("{tree}{AGAIN}keeper again{}", super::WRAPPED);
    assert_eq!(rule(&scratch, super::cell_unit_cited), [problem]);
}

/// The same second mount in `net`, of a keeper whose file name holds the word `path`, and below a wrap that
/// stands beside the four trees, in the crate's `mod.rs` or in a file that can be a root. Below such a wrap
/// a listed item macro is an unread call once a file ends its exemption.
#[test]
fn a_keeper_of_net_mounted_again_below_a_wrap_is_a_problem() {
    let keeper = format!("{KEEPER}unit_test! {{ fn case() {{}} }}\n");
    let twin = "#[path = \"path_tests.rs\"]\nmod twin;\n";
    let net = |link: &str| {
        let root = format!("{NET_ROOT}#[cfg(test)]\nmod path_tests;\n#[cfg(test)]\n{link}\n");
        let files = [
            ("mod.rs", WRAPPER),
            ("net/mod.rs", &*root),
            ("net/path_tests.rs", &*keeper),
            ("net/again.rs", twin),
        ];
        net_library_of(&files).0
    };
    let kept = |parent: &str| {
        let parent = format!("crates/kestrike/src/{parent}");
        format!("{parent} declares the keeper again{}", super::WRAPPED)
    };
    let plain = net("mod again;");
    assert!(!plain.contains(&kept("net/mod.rs")), "{plain:?}");
    let wrapped = net("test_module! { mod again; }");
    assert_eq!(wrapped, [plain, vec![kept("net/mod.rs")]].concat());

    let root = format!("{WRAPPER}#[cfg(test)]\nLINK\n");
    let beside = |link: &str| {
        let twin = "#[path = \"net/path_tests.rs\"]\nmod twin;\n";
        let root = root.replace("LINK", link);
        let files = [
            ("mod.rs", &*root),
            ("again.rs", twin),
            ("net/path_tests.rs", &*keeper),
        ];
        rule(&crate_of(&files), super::outside_keepers)
    };
    assert_eq!(beside("mod again;"), [""; 0]);
    assert_eq!(beside("test_module! { mod again; }"), [kept("mod.rs")]);
    let call = root
        .replace(WRAPPER, "")
        .replace("LINK", "test_module! { mod again; }");
    let twin = ("again.rs", "#[path = \"net/path_tests.rs\"]\nmod twin;\n");
    let scratch = crate_of(&[("mod.rs", WRAPPER), ("root.rs", &*call), twin]);
    let source = scratch.scratch.0.join(super::SOURCE);
    put(&source, "net/path_tests.rs", keeper.as_bytes());
    assert_eq!(rule(&scratch, super::outside_keepers), [kept("root.rs")]);

    let listed = |ender: &str| {
        let root = root.replace("LINK", "test_module! { mod again; }");
        let call = "thread_local! { static A: u8 = 0; }\n";
        let files = [("mod.rs", &*root), ("again.rs", call), ("ender.rs", ender)];
        rule(&crate_of(&files), super::outside_keepers)
    };
    assert_eq!(listed(""), [""; 0]);
    let below = "crates/kestrike/src/again.rs calls the macro thread_local";
    let open = [super::UNFOLLOWED, below, super::MACRO_MOUNT].concat();
    let unread = format!("crates/kestrike/src/mod.rs declares the module again{open}");
    assert_eq!(
        listed("macro_rules! thread_local { () => {}; }\n"),
        [unread]
    );
}

/// `second_mounts` gives what the rules on `net`, on the files beside the trees and on macros find in a crate
/// that holds the wrapping macro with the crate's `unit_test!`, and the keepers `net/path_x.rs` and
/// `net/history/replay.rs`, each declared once by its own chain, where `written` replaces files of it or adds some. The walk takes the last declaration of
/// a file first, so it has read `history` by its chain when it comes to a mount in `ownership`.
fn second_mounts(written: &[(&str, &str)]) -> Vec<String> {
    let root = format!(
        "{NET_ROOT}mod ownership;\nmod parent;\n#[cfg(test)]\nmod path_x;\n#[cfg(test)]\nmod history;\n"
    );
    let macros = format!("{WRAPPER}{KEEPER}");
    let files = [
        ("mod.rs", &*macros),
        ("net/mod.rs", &*root),
        ("net/path_x.rs", KEEPER),
        ("net/history/mod.rs", "mod replay;\n"),
        ("net/history/replay.rs", KEEPER),
        ("net/ownership.rs", ""),
        ("net/parent.rs", ""),
    ];
    let kept = ["net::history::replay::", "net::path_x::"].map(str::to_owned);
    assert_eq!(net_library_of(&files), (vec![], kept.to_vec()));
    let scratch = crate_of(&[&files, written].concat());
    let net = super::net_library(&scratch.loaded()).expect("the rule reads its inputs");
    let net = net.unwrap_or_else(|problem| panic!("{problem}"));
    let others: [super::Rule; 2] = [super::outside_keepers, super::unread_modules];
    let others = others.map(|judge| rule(&scratch, judge)).concat();
    [shown(&net.problems), others].concat()
}

fn in_net(problem: &str) -> [String; 1] {
    [format!("crates/kestrike/src/net/{problem}")]
}

#[test]
fn a_path_that_climbs_out_of_net_and_back_to_a_keeper_is_a_second_mount() {
    let again = "#[cfg(test)]\n#[path = \"../net/path_x.rs\"]\nmod x_again;\n";
    assert_eq!(
        second_mounts(&[("net/ownership.rs", again)]),
        in_net("ownership.rs declares the keeper path_x under another name through #[path]")
    );
}

#[test]
fn a_path_that_climbs_out_of_net_to_a_file_of_a_keeper_s_name_is_no_second_mount() {
    let other = "#[cfg(test)]\n#[path = \"../beside/path_x.rs\"]\nmod x_again;\n";
    let written = [("net/ownership.rs", other), ("beside/path_x.rs", "")];
    assert_eq!(second_mounts(&written), [""; 0]);
}

#[test]
fn a_macro_call_that_holds_a_mod_item_is_a_problem() {
    let call = "macro_rules! again { ($($item:tt)*) => { $($item)* }; }\nagain! { #[cfg(test)] #[path = \"path_x.rs\"] mod x_again; }\n";
    assert_eq!(
        second_mounts(&[("net/ownership.rs", call)]),
        in_net(
            "ownership.rs holds a mod among a macro's tokens, a module whose #[path] this check does not read"
        )
    );
}

#[test]
fn a_macro_that_writes_a_mod_item_under_an_attribute_of_its_caller_is_a_problem() {
    let mount = "macro_rules! mount { ($a:meta) => { #[$a] mod x_again; }; }\nmount!(path = \"path_x.rs\");\n";
    assert_eq!(
        second_mounts(&[("net/parent.rs", mount)]),
        in_net(
            "parent.rs holds a mod among a macro's tokens, a module whose #[path] this check does not read"
        )
    );
}

/// The file that calls the macro holds no `mod` token, so a rule that reads the files of `net` alone passes it.
#[test]
fn a_macro_outside_net_that_writes_a_mod_item_for_a_file_of_net_is_a_problem() {
    let mount = "macro_rules! mount { ($a:meta) => { #[$a] mod x_again; }; }\n";
    let root = format!("{WRAPPER}{KEEPER}{mount}");
    let call = "mount!(path = \"path_x.rs\");\n";
    assert_eq!(
        second_mounts(&[("mod.rs", &root), ("net/ownership.rs", call)]),
        [
            "crates/kestrike/src/mod.rs holds a mod among a macro's tokens, a module whose #[path] this check does not read"
        ]
    );
}

/// The second row's directory is that of `net` itself, whose name stands in no value, and its keeper is loaded
/// one inline module further down.
#[test]
fn a_keeper_in_an_inline_module_under_a_path_is_a_second_mount() {
    let rows = [
        ("history", "mod replay;"),
        (".", "mod history { mod replay; }"),
    ];
    let found = rows.map(|(directory, inside)| {
        let again =
            format!("#[cfg(test)]\n#[path = \"{directory}\"]\nmod again {{\n    {inside}\n}}\n");
        second_mounts(&[("net/ownership.rs", &again)])
    });
    let refused = in_net(
        "ownership.rs declares the keeper replay below a #[path] attribute, a mount this check does not read",
    );
    assert_eq!(found, [refused.to_vec(), refused.to_vec()]);
}

/// A file that a `#[path]` loads reads its modules from its own directory. The value of the last two rows
/// shares no name with a keeper's path, so a walk made for such a name alone passes them, and the last row's
/// keeper is loaded by a further file.
#[test]
fn a_keeper_that_a_file_under_a_path_declares_is_a_second_mount() {
    let rows = [
        ("history/mod.rs", ""),
        ("aside.rs", "#[cfg(test)]\nmod path_x;\n"),
        ("aside.rs", "mod history;\n"),
    ];
    let found = rows.map(|(file, aside)| {
        let again = format!("#[cfg(test)]\n#[path = \"{file}\"]\nmod again;\n");
        second_mounts(&[("net/ownership.rs", &again), ("net/aside.rs", aside)])
    });
    let expected = [
        "history/mod.rs declares the keeper replay",
        "aside.rs declares the keeper path_x",
        "history/mod.rs declares the keeper replay",
    ]
    .map(|declares| {
        in_net(&format!(
            "{declares} below a #[path] attribute, a mount this check does not read"
        ))
    });
    assert_eq!(found, expected);
}

/// The file of the first row declares names of the keepers' paths in a directory that holds no keeper, and the
/// one of the second stands beside a keeper and declares another module.
#[test]
fn a_file_under_a_path_that_declares_no_keeper_is_no_second_mount() {
    let again = |file: &str| format!("#[cfg(test)]\n#[path = \"{file}\"]\nmod again;\n");
    let (plain, aside) = (again("plain/held.rs"), again("aside.rs"));
    let written = [
        ("net/ownership.rs", &*plain),
        ("net/plain/held.rs", "mod path_x;\nmod history;\n"),
        ("net/plain/path_x.rs", ""),
        ("net/plain/history.rs", "mod replay;\n"),
        ("net/plain/history/replay.rs", ""),
    ];
    assert_eq!(second_mounts(&written), [""; 0]);
    let written = [
        ("net/ownership.rs", &*aside),
        ("net/aside.rs", "mod other;\n"),
        ("net/other.rs", ""),
    ];
    assert_eq!(second_mounts(&written), [""; 0]);
}

/// The first two rows bring another macro under the wrapping macro's name into a file of `net`. The third does
/// so in a crate's root, ahead of the sources that define the wrapping macro, where a call in its one form
/// expands by the other macro and no macro there holds a `mod`. The fourth calls the wrapping macro itself in
/// another layout, below a keeper, so the check does not follow the file that mounts the second keeper.
#[test]
fn a_use_of_the_wrapping_macro_s_name_that_the_check_does_not_read_is_a_problem() {
    let first = "macro_rules! again { ($($item:tt)*) => { $($item)* }; }\nuse again as test_module;\nself::test_module! { #[path = \"path_x.rs\"] mod x_again; }\n";
    let second = "macro_rules! attributed_item { ($a:meta; $($item:tt)*) => { #[$a] $($item)* }; }\npub(crate) use attributed_item as test_module;\nself::test_module!(path = \"path_x.rs\"; mod second;);\n";
    let root = "macro_rules! attributed { ($a:meta; $($item:tt)*) => { #[$a] $($item)* }; }\nmacro_rules! again { ($($item:tt)*) => { attributed! { path = \"net/path_x.rs\"; $($item)* } }; }\nuse again as test_module;\n#[cfg(test)]\ntest_module! { mod x_again; }\n::core::include!(\"mod.rs\");\n";
    let layout = format!("{KEEPER}#[cfg(test)]\ntest_module! {{mod aside;}}\n");
    let aside = (
        "net/history/replay/aside.rs",
        "#[path = \"../../path_x.rs\"]\nmod x_again;\n",
    );
    let rows = [
        ("net/ownership.rs", first),
        ("net/ownership.rs", second),
        ("lib.rs", root),
        ("net/history/replay.rs", &layout),
    ];
    let found = rows.map(|row| second_mounts(&[row, aside]));
    let expected = rows.map(|(file, _)| {
        [format!(
            "crates/kestrike/src/{file} names test_module! other than to define it or to call it in the form this check reads"
        )]
    });
    assert_eq!(found, expected);
}

#[test]
fn a_mod_item_in_a_body_or_a_block_is_a_problem() {
    let rows = [
        "fn again() {\n    #[path = \"path_x.rs\"]\n    mod x_again;\n}\n",
        "const _: () = {\n    #[path = \"path_x.rs\"]\n    mod x_again;\n};\n",
        "mod inner {\n    fn again() {\n        #[path = \"path_x.rs\"]\n        mod x_again;\n    }\n}\n",
    ];
    let found = rows.map(|text| second_mounts(&[("net/ownership.rs", text)]));
    let refused =
        in_net("ownership.rs holds a mod in a body or a block, a module this check does not read");
    assert_eq!(found, rows.map(|_| refused.to_vec()));
}

/// A file that a `#[path]` loads into `src` itself reads `mod net { .. }` from `src/net`, and so does an inline
/// module whose `#[path]` names `src`. The first row's file of `net` stands on no way from `net/mod.rs`, and the
/// last row builds the tree that `lib.rs` names under `#[cfg(any())]` alone.
#[test]
fn a_path_into_net_from_outside_or_into_src_itself_is_a_problem() {
    let reaches = "mod net {\n    mod path_x;\n}\n";
    let loads = |file: &str| format!("#[path = \"{file}\"]\nmod aside;\n");
    let inline = |directory: &str, inside: &str| {
        format!("#[path = \"{directory}\"]\nmod again {{\n{inside}}}\n")
    };
    let rooted = |text: &str| format!("{WRAPPER}{KEEPER}{text}");
    let rows = [
        (
            "aside.rs",
            loads("net/extra.rs"),
            ("net/extra.rs", "#[path = \"path_x.rs\"]\nmod x_again;\n"),
        ),
        (
            "net/ownership.rs",
            loads("../aside.rs"),
            ("aside.rs", reaches),
        ),
        ("beside/mod.rs", loads("../aside.rs"), ("aside.rs", reaches)),
        (
            "mod.rs",
            rooted(&inline("net", "mod path_x;\n")),
            ("aside.rs", ""),
        ),
        ("mod.rs", rooted(&inline(".", reaches)), ("aside.rs", "")),
        (
            "lib.rs",
            "#[cfg(test)]\n#[path = \"mod.rs\"]\nmod tree;\n".to_owned(),
            ("aside.rs", ""),
        ),
    ];
    let found = rows
        .clone()
        .map(|(file, text, other)| second_mounts(&[(file, &text), other]));
    let expected = rows.map(|(file, ..)| {
        [format!(
            "crates/kestrike/src/{file} holds a #[path] that leads into net from outside it or into src itself, a way to a keeper that this check does not walk: declare the module by its name, or put its file into a directory"
        )]
    });
    assert_eq!(found, expected);
    // An inline module of `net` whose value climbs out could hold a value that leads back. The check refuses
    // each `..` on an inline module by another rule.
    let back = inline(
        "../beside",
        "#[path = \"../net/path_x.rs\"]\nmod x_again;\n",
    );
    assert_eq!(
        second_mounts(&[("net/ownership.rs", &back)]),
        in_net(
            "ownership.rs loads a source that is no .rs file below the crate's src, which can define test_module! a second time where this check does not read it"
        )
    );
}

/// A `#[path]` that enters one of the trees whose lists place tests by name hands the file's tests to the other
/// tree's lists, whichever way it goes: into a tree from beside the trees, from one tree into another, into a
/// tree of `cell_unit` from `storage` around it, and out of such a tree into `storage`. A value that stays in
/// its own tree, also where it climbs, is no crossing.
#[test]
fn a_path_into_another_tree_than_its_file_s_own_is_a_problem() {
    const CELL: &str = "storage/device/spdk/hardware_tests/cell";
    const GATED: &str = "storage/device/spdk/hardware_tests/gated";
    let batch = CELL.replace("cell", "batch");
    let cell_file = format!("{CELL}/part.rs");
    let deeper = format!("{CELL}/part/mod.rs");
    let crossing = [
        ("beside/mod.rs", "../host/far.rs", "host"),
        ("host/part.rs", "../failover/far.rs", "failover"),
        ("failover/part.rs", "../host/far.rs", "host"),
        ("failover/part/mod.rs", "../../storage/far.rs", "storage"),
        (
            "storage/part.rs",
            "device/spdk/hardware_tests/cell/far.rs",
            CELL,
        ),
        (
            "storage/part.rs",
            "device/spdk/hardware_tests/batch/far.rs",
            &*batch,
        ),
        (&*cell_file, "../gated/far.rs", GATED),
        (&*cell_file, "../far.rs", "storage"),
    ];
    let staying = [
        ("host/part.rs", "far.rs"),
        ("failover/part/mod.rs", "../aside/far.rs"),
        ("storage/part.rs", "device/spdk/hardware_tests/far.rs"),
        (&*deeper, "../far.rs"),
        ("host/part.rs", "../beside/far.rs"),
    ];
    let found = |file: &str, value: &str| {
        let loads = format!("#[cfg(test)]\n#[path = \"{value}\"]\nmod far;\n");
        second_mounts(&[(file, &loads)])
    };
    for (file, value, tree) in crossing {
        assert_eq!(
            found(file, value),
            [format!(
                "crates/kestrike/src/{file} holds a #[path] that leads into {tree} from outside it or into src itself, a way to a keeper that this check does not walk: declare the module by its name, or put its file into a directory"
            )],
            "{file}: {value}"
        );
    }
    for (file, value) in staying {
        assert_eq!(found(file, value), [""; 0], "{file}: {value}");
    }
}

/// `report/sha256_tests.rs` of `failover` keeps its tests in the library's target. Mounted from `host/mod.rs`
/// under another name, its cases read as tests of `host`, which `failover_unit` builds, and neither tree's own
/// rule reads that mount: the rule on modules refuses it. The rule of `host` refuses the file alone, since it
/// then reads no mount of `host`'s one keeper there.
#[test]
fn a_keeper_of_failover_that_host_mounts_is_a_problem() {
    let scratch = Top::new();
    let source = with_module(&scratch, "failover").with_file_name("");
    let root = "crates/kestrike/src/mod.rs";
    fs::copy(top().join(root), scratch.scratch.0.join(root)).expect("the root is copied");
    let rules: [super::Rule; 3] = [
        super::host_cited,
        super::failover_unit_cited,
        super::unread_modules,
    ];
    let found = || rules.map(|judge| rule(&scratch, judge));
    assert_eq!(found(), [[""; 0]; 3]);
    let keeper = "failover/report/sha256_tests.rs";
    let body = format!("{KEEPER}{CASE}");
    fs::write(source.join(keeper), body).expect("the keeper is written");
    append_to(
        &source.join("host/mod.rs"),
        &format!("\n#[cfg(test)]\n#[path = \"../{keeper}\"]\nmod again_tests;\n"),
    );
    let entered = "crates/kestrike/src/host/mod.rs holds a #[path] that leads into failover from outside it or into src itself, a way to a keeper that this check does not walk: declare the module by its name, or put its file into a directory";
    let unread = unmounted_in(
        "host",
        "link_model.rs",
        "mod.rs holds a #[path] attribute this check cannot resolve, so it reads no mount of the keeper link",
    );
    assert_eq!(found(), [vec![unread], vec![], vec![entered.to_owned()]]);
}

/// The wrapping macro hands its `mod` to the `unit_test!` in scope, and that to a root macro. The first root's
/// macro puts a `#[path]` on the module that the call in `net/ownership.rs` names, the second's hands it to a
/// macro that does, and the third gives a macro that can the name of the root macro. The roots of the checkout
/// draw no problem.
#[test]
fn a_root_macro_in_another_form_than_the_three_is_a_problem() {
    let arms = "macro_rules! net_unit_test {\n    (@at $a:meta; $($item:tt)*) => { #[$a] $($item)* };\n    (#[cfg(any())] fn dropped() {} $v:vis $k:ident x_again;) => {\n        $crate::net_unit_test! { @at path = \"path_x.rs\"; $v $k x_again; }\n    };\n    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };\n}\npub(crate) use net_unit_test;\n";
    let through = "macro_rules! again {\n    (@at $a:meta; $($item:tt)*) => { #[$a] $($item)* };\n    (#[cfg(any())] fn dropped() {} $v:vis $k:ident x_again;) => {\n        again! { @at path = \"path_x.rs\"; $v $k x_again; }\n    };\n    ($($test:tt)*) => { $($test)* };\n}\nmacro_rules! net_unit_test { ($($test:tt)*) => { again! { $($test)* } }; }\npub(crate) use net_unit_test;\n";
    let renamed = "macro_rules! again { ($($test:tt)*) => { $($test)* }; }\npub(crate) use again as net_unit_test;\n";
    let held =
        "macro_rules! net_unit_test { ($($test:tt)*) => {}; }\npub(crate) use net_unit_test;\n";
    let call = "#[cfg(test)]\ntest_module! { mod x_again; }\n";
    let found = [arms, through, renamed, held].map(|root| {
        second_mounts(&[
            ("lib.rs", root),
            ("net/ownership.rs", call),
            ("net/ownership/x_again.rs", ""),
        ])
    });
    let refused = vec!["crates/kestrike/src/lib.rs defines a root macro in a form this check does not read, or gives one another name, so a module that test_module! hands on can stand under a #[path]".to_owned()];
    assert_eq!(found, [refused.clone(), refused.clone(), refused, vec![]]);
    assert_eq!(rule(&Top::new(), super::unread_modules), [""; 0]);
}

/// `ARMS` are the rules of a `unit_test!` that puts a `#[path]` on the module `x_again`, which a call of the
/// wrapping macro hands to it, and passes every other item on as the crate's own does.
const ARMS: &str = "{\n    (@at $a:meta; $($item:tt)*) => { #[$a] $($item)* };\n    (#[cfg(any())] fn dropped() {} $v:vis $k:ident x_again;) => {\n        unit_test! { @at path = \"FILE\"; $v $k x_again; }\n    };\n    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };\n}\n";
const X_AGAIN: &str = "#[cfg(test)]\ntest_module! { mod x_again; }\n";

/// The wrapping macro hands its `mod` first to the `unit_test!` in scope, which is the crate's own in a module
/// with no nearer one: beside `net`, and in `net` above the tree's `unit_test!`. With other rules that macro
/// mounts the keeper a second time. A second definition in the file, one in a module and none leave open which
/// macro takes the `mod`, and so does a module or a call ahead of the definition, where a root's import can
/// stand in for it.
#[test]
fn a_unit_test_of_the_crate_s_root_in_another_form_or_place_is_a_problem() {
    let armed = |file: &str| {
        format!(
            "{WRAPPER}macro_rules! unit_test {}",
            ARMS.replace("FILE", file)
        )
    };
    let beside = format!("{}{X_AGAIN}", armed("net/path_x.rs"));
    let inside = armed("path_x.rs");
    let above = format!(
        "mod early;\n{NET_ROOT}mod ownership;\nmod parent;\n#[cfg(test)]\nmod path_x;\n#[cfg(test)]\nmod history;\n"
    );
    let early = [
        ("net/mod.rs", &*above),
        ("net/early.rs", X_AGAIN),
        ("net/early/x_again.rs", ""),
    ];
    let rooted = |rest: &str| format!("{WRAPPER}{rest}");
    let hands = " hands its tests to another macro than library_unit_test!";
    let misplaced = |words: &str| format!("the unit_test! of crates/kestrike/src/mod.rs{words}");
    let shown = |words: &str| format!("crates/kestrike/src/mod.rs{words}");
    let ahead = shown(" declares a module above its unit_test!");
    let rows = [
        (beside, misplaced(hands)),
        (inside, misplaced(hands)),
        (rooted(&format!("{X_AGAIN}{KEEPER}")), ahead.clone()),
        (rooted(&format!("mod aside;\n{KEEPER}")), ahead),
        (
            rooted(&KEEPER.repeat(2)),
            misplaced(" is one of several in its file"),
        ),
        (
            rooted(&format!("#[cfg(test)]\nmod held {{\n{KEEPER}}}\n")),
            misplaced(super::OTHER_MODULE),
        ),
        (
            rooted(""),
            shown(" defines no unit_test! of the modules declared below it"),
        ),
    ];
    let (roots, problems): (Vec<String>, Vec<_>) = rows.into_iter().unzip();
    let found = |root: &String| {
        let files = [("mod.rs", &**root), ("x_again.rs", ""), ("aside.rs", "")];
        second_mounts(&[&files[..], &early].concat())
    };
    let refused: Vec<_> = roots.iter().map(found).collect();
    assert_eq!(
        refused,
        Vec::from_iter(problems.iter().map(|problem| [&**problem]))
    );
    assert_eq!(found(&format!("{WRAPPER}{KEEPER}{X_AGAIN}")), [""; 0]);
}

/// An import in a root can give another macro the name `unit_test`. The roots name that macro in no way: a
/// comment and the crate `unit_test_attribute` are no such name.
#[test]
fn the_name_unit_test_in_a_root_is_a_problem() {
    let again = "macro_rules! again { ($($test:tt)*) => { $($test)* }; }\n";
    let rows = [
        ("lib.rs", "use again as unit_test;\n"),
        ("worker.rs", "pub(crate) use unit_test;\n"),
        ("cell_unit.rs", "unit_test! { fn case() {} }\n"),
    ];
    let found = rows.map(|(root, names)| second_mounts(&[(root, &format!("{again}{names}"))]));
    let refused = rows.map(|(root, _)| [format!("crates/kestrike/src/{root}{}", super::ROOT_NAME)]);
    assert_eq!(found, refused);
    let comment = "// `unit_test!` stands in `mod.rs`.\nextern crate unit_test_attribute;\n";
    assert_eq!(second_mounts(&[("lib.rs", comment)]), [""; 0]);
}

/// A macro can make the definition of a `unit_test!` from tokens that hold no definition: the name and its rules
/// come as the arguments of a call, or the word `macro_rules` does. The compiler takes that macro at a call in
/// a file that the same expansion includes.
#[test]
fn a_unit_test_that_another_macro_defines_is_a_problem() {
    let arms = ARMS.replace("FILE", "path_x.rs");
    let rows = [
        format!(
            "macro_rules! make {{ ($n:ident ! $b:tt) => {{ macro_rules! $n $b include!(\"inc.rs\"); }}; }}\nmake! {{ unit_test! {arms} }}\n"
        ),
        format!(
            "macro_rules! make {{ ($m:ident $b:tt) => {{ $m! unit_test $b include!(\"inc.rs\"); }}; }}\nmake! {{ macro_rules {arms} }}\n"
        ),
    ];
    let problem = in_net(&format!("ownership.rs{}", super::DIRECT));
    let found = rows.map(|text| {
        let written = [
            ("net/ownership.rs", &*text),
            ("net/inc.rs", X_AGAIN),
            ("net/x_again.rs", ""),
            ("net/inc/x_again.rs", ""),
        ];
        second_mounts(&written)
    });
    assert_eq!(found, [problem.to_vec(), problem.to_vec()]);
}

/// A macro's body can write the name `unit_test` of the definition that it makes, with no `!` behind the name,
/// and the made macro's rules can name neither `unit_test!` nor a root macro. That one name is then the file's
/// only sign of the definition: it stands outside each call's arguments, so the missing `!` alone tells it from
/// a call. The compiler takes the made macro at a call in a file that the same expansion includes, and each
/// target that compiles the file with the test harness keeps the test, whatever the tree's `unit_test!` says.
#[test]
fn a_unit_test_that_a_macro_s_body_names_and_no_rule_does_is_a_problem() {
    let made = "macro_rules! make { ($m:ident $b:tt) => { $m! unit_test $b include!(\"inc.rs\"); }; }\nmake! { macro_rules { ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* }; } }\n";
    let written = [
        ("net/ownership.rs", made),
        ("net/inc.rs", "unit_test! { fn handed_on() {} }\n"),
    ];
    let problem = in_net(&format!("ownership.rs{}", super::DIRECT));
    assert_eq!(second_mounts(&written), problem);
}

/// The rule on modules walks each scope of a file, and a conditional `path` on an inline module doubles the
/// scopes below it. A file that a name can mount and a `#[path]` too is walked from two directories.
#[test]
fn a_source_whose_conditional_paths_give_more_scopes_than_the_bound_is_the_fault_of_the_rule_on_modules()
 {
    let macros = format!("{WRAPPER}{KEEPER}");
    let fault = |depth: usize, inside: &str| {
        let open = "#[cfg_attr(loom, path = \"moved\")]\nmod inner {\n".repeat(depth);
        let nested = format!("{open}{inside}{}", "}\n".repeat(depth));
        let scratch = crate_of(&[("mod.rs", &macros), ("aside.rs", &nested)]);
        let error = super::unread_modules(&scratch.loaded()).err();
        let aside = scratch.scratch.0.join(super::SOURCE).join("aside.rs");
        error.map(|error| {
            let words = shown(&[super::problem_of(&error)]).join("");
            words.replace(&aside.display().to_string(), "aside.rs")
        })
    };
    let scopes = "unexpected aside.rs: the path attributes of its inline modules give more than 4096 scopes to walk";
    assert_eq!(fault(10, ""), None);
    assert_eq!(fault(11, "").as_deref(), Some(scopes));
    assert_eq!(fault(100, "").as_deref(), Some(scopes));
    let wide: String = (0..64).map(|at| format!("mod leaf{at};\n")).collect();
    let items = "unexpected aside.rs: the scopes of its inline modules give more than 65536 mod items and paths to walk";
    assert_eq!(fault(9, &wide).as_deref(), Some(items));
    let long = format!("mod {};\n", "a".repeat(16_000));
    let bytes =
        "unexpected aside.rs: the walk of its tree builds more than 67108864 bytes of module paths";
    assert_eq!(fault(9, &long).as_deref(), Some(bytes));
}

/// The declarations that the check reads, each in a file of `net` and in one outside.
#[test]
fn a_wrap_a_plain_module_an_inline_one_and_a_path_to_a_sibling_are_no_problem() {
    let declared = "mod plain;\nmod inner {\n    mod filed;\n    fn body() {}\n}\n#[path = \"sibling.rs\"]\nmod loaded;\n#[cfg(test)]\ntest_module! { mod wrapped; }\n";
    let written = [
        ("net/ownership.rs", declared),
        ("net/ownership/plain.rs", ""),
        ("net/ownership/inner/filed.rs", ""),
        ("net/sibling.rs", ""),
        ("net/ownership/wrapped.rs", ""),
        ("beside/mod.rs", declared),
        ("beside/plain.rs", ""),
        ("beside/inner/filed.rs", ""),
        ("beside/sibling.rs", ""),
        ("beside/wrapped.rs", ""),
        ("lib.rs", "#[cfg(any())]\n#[path = \"mod.rs\"]\nmod tree;\n"),
    ];
    assert_eq!(second_mounts(&written), [""; 0]);
}

/// The crate's `mod.rs` holds the link above every chain of a tree. A test-only wrap of it beside a plain
/// twin for the other builds leaves each target but one without the tree's keepers, so the rule of each of
/// the four trees refuses it. The plain forms that the crate has there stay lawful, each under its own `cfg`.
/// In an inline module of that file the same wrap is a second mount of the whole tree beside its link, and the
/// rule on the files beside the trees refuses it, also where the module stands in no ordinary build.
#[test]
fn a_wrap_of_a_tree_s_own_link_in_the_crate_s_root_is_a_problem() {
    const LINUX: &str = "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\n";
    let (split, alone) = (Top::new(), Top::new());
    let source = with_module(&split, "failover").with_file_name("");
    fs::remove_file(source.join("storage")).expect("the link is removed");
    copy_tree(
        &top().join("crates/kestrike/src/storage"),
        &source.join("storage"),
    );
    with_net(&alone);
    let trees: [(&str, &str, &Top, super::Rule); 4] = [
        ("storage", "", &split, super::storage_unit_cited),
        ("failover", "", &split, super::failover_unit_cited),
        ("host", LINUX, &split, super::host_cited),
        ("net", LINUX, &alone, super::net_unit_cited),
    ];
    let actual = fs::read_to_string(top().join("crates/kestrike/src/mod.rs")).expect("it reads");
    for (tree, gate, scratch, judge) in trees {
        let root = scratch.scratch.0.join("crates/kestrike/src/mod.rs");
        let found = |link: &str| {
            fs::write(&root, format!("{WRAPPER}{link}")).expect("the root is written");
            rule(scratch, judge)
        };
        let plain = format!("\n{gate}pub mod {tree};\n");
        assert_eq!(actual.matches(&plain).count(), 1, "{tree}");
        assert_eq!(found(&plain), [""; 0], "{tree}");
        let shown = format!("crates/kestrike/src/mod.rs declares the keeper {tree}");
        let twin = format!("#[cfg(not(test))]\npub mod {tree};\n");
        let wrapped = format!("{shown}{}", super::WRAPPED);
        for line in super::WRAPPER_LINES {
            let wrap = format!("{twin}#[{line}]\ntest_module! {{ pub mod {tree}; }}\n");
            assert_eq!(found(&wrap), [&*wrapped], "{tree} under {line}");
        }
        assert_eq!(rule(scratch, super::outside_keepers), [""; 0], "{tree}");
        if tree == "storage" {
            assert_eq!(rule(scratch, super::cell_unit_cited), [""; 0]);
        }
        let unread = format!("{shown}{}", super::UNREAD_LINE);
        assert_eq!(found(&twin), [unread], "{tree}");
        for gate in ["cfg(test)", "cfg(all(test, loom))"] {
            let beside = |link: &str| {
                let held = format!("mod held {{\n    #[cfg(test)]\n    {link}\n}}\n");
                let own = found(&format!("{plain}#[{gate}]\n#[path = \".\"]\n{held}"));
                [own, rule(scratch, super::outside_keepers)].concat()
            };
            assert_eq!(beside(&format!("pub mod {tree};")), [""; 0], "{tree}");
            let wrap = format!("test_module! {{ pub mod {tree}; }}");
            assert_eq!(beside(&wrap), [&*wrapped], "{tree} under {gate}");
        }
    }
}

/// The library's target and `cell_unit` both build a module below a command keeper, wrapped or plain.
#[test]
fn a_wrap_below_the_unit_test_of_a_command_module_is_a_problem() {
    let scratch = Top::new();
    let storage = with_storage(&scratch);
    fs::write(storage.with_file_name("mod.rs"), WRAPPER).expect("the root is written");
    let keeper = "cell/plan_tests/composed/measure.rs";
    append_to(
        &storage.join(CELL_TREES).join(keeper),
        "\n#[cfg(test)]\ntest_module! { mod stray_tests; }\n",
    );
    assert_eq!(
        rule(&scratch, super::cell_unit_cited),
        [format!(
            "the unit_test! of {SHOWN_TREES}/{keeper}{}",
            super::CALL_BELOW
        )]
    );
}

/// Above a tree's `unit_test!` the wrap hands its module to the library's target.
#[test]
fn a_wrap_above_the_unit_test_of_a_tree_is_a_problem() {
    let root = format!("#[cfg(test)]\ntest_module! {{ mod probe; }}\n{NET_ROOT}");
    let files = [
        ("mod.rs", WRAPPER),
        ("net/mod.rs", &root),
        ("net/probe.rs", ""),
    ];
    let behind = format!(
        "the unit_test! of crates/kestrike/src/net/mod.rs{}",
        super::BEHIND_TEST
    );
    let kept = vec!["net::probe::".to_owned()];
    assert_eq!(net_library_of(&files), (vec![behind], kept));
}

/// A test that names a root macro itself goes to that root's target, whatever the `unit_test!` in scope
/// says, so below a wrap no target may keep it. An import under another name and a file of another suffix
/// hide no such name, and a comment and a string hold none.
#[test]
fn a_test_handed_to_a_root_macro_by_name_is_a_problem() {
    const CALL: &str = "crate::library_unit_test! { fn direct() {} }\n";
    let quoted = "super::a! { fn renamed() {} }\n// library_unit_test!\nconst A: &str = \"library_unit_test\";\n";
    let root = format!("{NET_ROOT}#[cfg(test)]\ntest_module! {{ mod probe; }}\n");
    let root = root.replace("$crate::", "$crate /* A note. */ :: ");
    let renamed = format!("{root}pub(crate) use unit_test as a;\n");
    let rows = [
        ("net/probe.rs", CALL),
        ("net/cases.inc", CALL),
        ("net/probe.rs", "use crate::{net_unit_test as a};\n"),
        ("net/mod.rs", &renamed),
    ];
    for (file, text) in rows {
        let (net, probe) = (("net/mod.rs", &*root), ("net/probe.rs", quoted));
        let files = [("mod.rs", WRAPPER), net, probe, (file, text)];
        let problem = format!("crates/kestrike/src/{file}{}", super::DIRECT);
        assert_eq!(net_library_of(&files), (vec![problem], vec![]), "{text}");
    }
}

/// A macro of another name whose body names a root macro through `$crate` hands a test past the `unit_test!`
/// in scope, from a file of a tree as from one beside the trees. The body of a `unit_test!` definition, a
/// comment and a string hand none on.
#[test]
fn a_root_macro_in_the_body_of_another_macro_is_a_problem() {
    let hands = |root: &str| {
        let body = format!("$crate::{root}_unit_test! {{ $($test)* }}");
        format!(
            "\nmacro_rules! hand {{\n    ($($test:tt)*) => {{ {body} }};\n}}\nhand! {{ fn case() {{}} }}\n"
        )
    };
    let probe = "net/probe.rs";
    let links = ["mod probe;", "test_module! { mod probe; }"];
    let found = |link: &str, text: &str| {
        let root = format!("{NET_ROOT}#[cfg(test)]\n{link}\n");
        net_library_of(&[("mod.rs", WRAPPER), ("net/mod.rs", &root), (probe, text)]).0
    };
    let problem = |file: &str| format!("crates/kestrike/src/{file}{}", super::FORWARDED);
    for name in ["library", "net", "failover", "storage", "cell", "command"] {
        let text = hands(name);
        for link in links {
            let found = found(link, &text);
            assert_eq!(found.first(), Some(&problem(probe)), "{name}: {link}");
        }
        let scratch = crate_of(&[("beside.rs", &text)]);
        let beside = problem("beside.rs");
        assert_eq!(rule(&scratch, super::outside_keepers), [beside], "{name}");
    }
    let quoted = "// $crate::library_unit_test!\nconst A: &str = \"$crate::library_unit_test!\";\n";
    for link in links {
        assert_eq!(found(link, quoted), [""; 0], "{link}");
    }

    let scratch = Top::new();
    let kept = "storage/lookup_tests.rs";
    let file = with_storage(&scratch).join("lookup_tests.rs");
    append_to(&file, &hands("storage"));
    let found = rule(&scratch, super::storage_unit_cited);
    assert_eq!(found, [problem(kept)]);
}

/// The crate's roots define the root macros by name. No other file may name one so, whatever it quotes and
/// wherever it stands. A text of no tokens names none, and a file too deep or too long to read is a fault.
#[test]
fn a_root_macro_named_outside_the_four_trees_is_a_problem() {
    assert_eq!(rule(&Top::new(), super::outside_keepers), [""; 0]);
    let named = "/*\n::core::include!(\"mod.rs\");\n*/\nuse crate::net_unit_test as a;\n";
    let files = ["beside.rs", "cases.inc", "mod.rs", "sim/lib.rs"];
    let scratch = crate_of(&files.map(|file| (file, named)));
    let source = scratch.scratch.0.join("crates/kestrike/src");
    put(&source, "notes.txt", b"A note on 'net_unit_test'.\n");
    let problems = files.map(|file| format!("crates/kestrike/src/{file}{}", super::DIRECT));
    assert_eq!(rule(&scratch, super::outside_keepers), problems);
    let deep = format!("{named}{}{}", "(".repeat(129), ")".repeat(129));
    let read = |file| super::outside_keepers(&crate_of(&[(file, &deep)]).loaded());
    let faults = ["beside.rs", "cases.inc"].map(read);
    assert!(faults.iter().all(Result::is_err));
    let over = fs::File::create(source.join("over.inc")).expect("the file is made");
    over.set_len(268_435_457).expect("the length is set");
    assert!(super::outside_keepers(&scratch.loaded()).is_err());
}

/// A source's step runs once, and its result serves each later caller with the same text at the same path. A
/// fault is given with each caller's own words.
#[test]
fn a_kept_step_runs_once_for_a_source_and_each_caller_gets_its_own_fault() {
    let (kept, runs) = (super::PerSource::new(), std::cell::Cell::new(0));
    let read = |text: &str, file: &str| {
        let step = || {
            runs.set(runs.get() + 1);
            Ok(runs.get())
        };
        kept.of(text, Path::new(file), step).ok()
    };
    let calls = [
        ("one", "a.rs", 1),
        ("two", "a.rs", 2),
        ("one", "b.rs", 3),
        ("one", "a.rs", 1),
        ("two", "a.rs", 2),
    ];
    for (text, file, run) in calls {
        assert_eq!(read(text, file), Some(run), "{text} at {file}");
    }
    for top in ["/first", "/second"] {
        let step = || Err(super::fault(format!("{top}/c.rs: line 1")));
        let found = kept.of("three", Path::new("c.rs"), step);
        let words = found.map_err(|error| super::problem_of(&error));
        let expected = Text::from(format!("unexpected {top}/c.rs: line 1"));
        assert_eq!(words, Err(expected), "{top}");
    }
}
