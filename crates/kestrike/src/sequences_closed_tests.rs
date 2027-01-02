//! Each row of [`ENTRIES`] identifies an owner-sequence entry point that must remain crate-private.
//!
//! In the row's declaring file, the visibility rule requires exactly one `fn` with the recorded name directly
//! inside an inherent `impl` for the recorded type, and requires `pub(crate)` ahead of that `fn`.
//!
//! The name rule scans Rust files in each crate directory under `crates`, in its `src`, `tests`, `examples`,
//! and `benches` trees, and in the kernel crate's fuzz targets.
//!
//! For a source of the library's tree outside `src/bin`, the name rule reads only paths and `use` trees that
//! start at `kestrike`: the unit-test targets compile that tree as their own crate and link the library under
//! that name.
//!
//! A source names a row by `TYPE::NAME`. A source also names a row of a sequence type by `MODULE::TYPE`, by
//! `TYPE` in a `use` group behind `MODULE::`, and by `MODULE::*`. A source also names `take_over` by the method
//! call `.take_over`.
//!
//! The name rule matches identifiers outside comments and string literals. The name rule permits references to
//! `ServingAuthority::new` and `Client::bump`.
//!
//! The name rule checks references in the listed forms; the visibility rule checks declared visibility.
//! A passing run means the name rule finds zero matches and each declaration listed in [`ENTRIES`] has
//! `pub(crate)` visibility. Review judges whether every ungated composition is closed.
//!
//! Each later entry point in an owner sequence requires `pub(crate)` visibility and a row in [`ENTRIES`].
//!
//! The case that judges the checkout holds `ONE_TREE` of the closed-clients guard from its first statement to
//! its end: [`read`] gives it a copy of the workspace's sources of its own, and the lock bounds how many of those
//! copies stand at once in the test process, whose peak resident memory the workspace lane holds to
//! `LIBRARY_PEAK_MIB` of `scripts/rust-lane.sh`, to the copies of one case. A new case that holds such a copy
//! takes it.

use std::fs;
use std::path::Path;
use std::sync::PoisonError;

use crate::clients_closed_tests::{Files, ONE_TREE, workspace};
use crate::oracle::guard_tests::{sources, tokens};

const LIBRARY: &str = "crates/kestrike/src/";
const BINARIES: &str = "crates/kestrike/src/bin/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// The `Sequence` payload names the module that declares the sequence type recorded in `Entry::owner`.
    Sequence(&'static str),
    Associated,
    Method,
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    file: &'static str,
    owner: &'static str,
    name: &'static str,
    form: Form,
}

const fn entry(file: &'static str, owner: &'static str, name: &'static str, form: Form) -> Entry {
    Entry {
        file,
        owner,
        name,
        form,
    }
}

const ENTRIES: [Entry; 12] = [
    entry("failover/fresh.rs", "Fresh", "run", Form::Sequence("fresh")),
    entry(
        "failover/restart.rs",
        "Restart",
        "run",
        Form::Sequence("restart"),
    ),
    entry(
        "failover/takeover.rs",
        "Takeover",
        "nominated",
        Form::Sequence("takeover"),
    ),
    entry(
        "failover/takeover.rs",
        "Takeover",
        "at_mark",
        Form::Sequence("takeover"),
    ),
    entry(
        "failover/takeover.rs",
        "Takeover",
        "run",
        Form::Sequence("takeover"),
    ),
    entry(
        "failover/takeover.rs",
        "Takeover",
        "run_vetted",
        Form::Sequence("takeover"),
    ),
    entry(
        "failover/single_reach.rs",
        "Restart",
        "run",
        Form::Sequence("single_reach"),
    ),
    entry(
        "failover/single_reach.rs",
        "Fresh",
        "run",
        Form::Sequence("single_reach"),
    ),
    entry(
        "storage/volume/authority.rs",
        "ServingAuthority",
        "restarted",
        Form::Associated,
    ),
    entry(
        "storage/volume/authority.rs",
        "ServingAuthority",
        "activated",
        Form::Associated,
    ),
    entry(
        "storage/store/client.rs",
        "Client",
        "take_over",
        Form::Method,
    ),
    entry(
        "failover/fresh_resume.rs",
        "Fresh",
        "resume",
        Form::Sequence("fresh"),
    ),
];

fn read() -> Files {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("a crate stands two directories below its workspace's root");
    let mut files = workspace();
    let mut found = Vec::new();
    for member in fs::read_dir(root.join("crates")).unwrap() {
        let member = member.unwrap().path();
        if !member.is_dir() {
            continue;
        }
        for tree in ["tests", "examples", "benches", "fuzz/fuzz_targets"] {
            if member.join(tree).is_dir() {
                sources(root, &member.join(tree), &mut found);
            }
        }
        for entry in fs::read_dir(&member).unwrap() {
            let path = entry.unwrap().path();
            let kind = fs::symlink_metadata(&path).unwrap().file_type();
            if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                found.push((name, fs::read_to_string(&path).unwrap()));
            }
        }
    }
    for (name, text) in found {
        assert!(
            files.insert(name.clone(), text).is_none(),
            "{name}: read twice"
        );
    }
    files
}

fn past_angles<'t, 's>(rest: &'t [&'s str]) -> &'t [&'s str] {
    if rest.first() != Some(&"<") {
        return rest;
    }
    let mut depth = 0_usize;
    for (at, token) in rest.iter().enumerate() {
        match *token {
            "<" => depth += 1,
            ">" => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &rest[at + 1..];
        }
    }
    &[]
}

fn reaches(rest: &[&str], name: &str) -> bool {
    let rest = past_angles(rest);
    let rest = rest.strip_prefix(&[">"]).unwrap_or(rest);
    let Some(rest) = rest.strip_prefix(&["::"]) else {
        return false;
    };
    let rest = match rest.first() {
        Some(&"<") => match past_angles(rest).strip_prefix(&["::"]) {
            Some(rest) => rest,
            None => return false,
        },
        _ => rest,
    };
    rest.first() == Some(&name)
}

fn holds(rest: &[&str], owner: &str) -> bool {
    let item = |token: &str| token == owner || token == "*";
    match rest {
        [first, ..] if item(first) => true,
        ["{", group @ ..] => {
            let (mut depth, mut before) = (1_usize, "{");
            for token in group {
                match *token {
                    "{" => depth += 1,
                    "}" => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    return false;
                }
                if depth == 1 && item(token) && matches!(before, "{" | ",") {
                    return true;
                }
                before = token;
            }
            false
        }
        _ => false,
    }
}

fn names(tokens: &[&str], entry: &Entry) -> bool {
    (0..tokens.len()).any(|at| {
        let rest = &tokens[at..];
        if rest[0] == entry.owner && reaches(&rest[1..], entry.name) {
            return true;
        }
        match entry.form {
            Form::Sequence(module) => {
                rest.starts_with(&[module, "::"]) && holds(&rest[2..], entry.owner)
            }
            Form::Associated => false,
            Form::Method => rest.starts_with(&[".", entry.name]),
        }
    })
}

fn rooted<'t, 's>(tokens: &'t [&'s str]) -> Vec<&'t [&'s str]> {
    let mut found = Vec::new();
    for (at, pair) in tokens.windows(2).enumerate() {
        if pair != ["kestrike", "::"] {
            continue;
        }
        let (mut depth, mut end) = (0_usize, tokens.len());
        for (offset, token) in tokens[at..].iter().enumerate() {
            let grouped = offset > 0 && tokens[at + offset - 1] == "::";
            match *token {
                "{" if grouped => depth += 1,
                "<" => depth += 1,
                "}" | ">" if depth > 0 => depth -= 1,
                ";" => end = at + offset,
                "(" | ")" | "=" | "[" | "]" | "{" | "}" | "," if depth == 0 => end = at + offset,
                _ => {}
            }
            if end < tokens.len() {
                break;
            }
        }
        found.push(&tokens[at..end]);
    }
    found
}

fn declarations<'s>(tokens: &[&'s str], entry: &Entry) -> Vec<Vec<&'s str>> {
    let (mut found, mut depth, mut inherent, mut at) = (Vec::new(), 0_usize, false, 0);
    while at < tokens.len() {
        match tokens[at] {
            "impl" if depth == 0 => {
                let Some(open) = tokens[at..].iter().position(|token| *token == "{") else {
                    break;
                };
                let header = &tokens[at + 1..at + open];
                inherent = header.contains(&entry.owner) && !header.contains(&"for");
                (depth, at) = (1, at + open);
            }
            "{" => depth += 1,
            "}" => depth = depth.saturating_sub(1),
            "fn" if inherent && depth == 1 && tokens.get(at + 1) == Some(&entry.name) => {
                found.push(tokens[at.saturating_sub(4)..at].to_vec());
            }
            _ => {}
        }
        inherent &= depth > 0;
        at += 1;
    }
    found
}

fn undeclared(path: &str, source: &str, entry: &Entry) -> Option<String> {
    let found = declarations(&tokens(source), entry);
    let private = found
        .iter()
        .filter(|ahead| ahead[..] == ["pub", "(", "crate", ")"]);
    let (count, private) = (found.len(), private.count());
    let Entry { owner, name, .. } = entry;
    (count != 1 || private != 1).then(|| {
        format!("{path}: {owner}::{name} has {count} declarations, {private} of them pub(crate)")
    })
}

fn finding(path: &str, entry: &Entry) -> String {
    let Entry {
        file, owner, name, ..
    } = entry;
    format!("{path} names {owner}::{name} of {file}")
}

fn named(path: &str, source: &str) -> Vec<String> {
    let tree = path.starts_with(LIBRARY) && !path.starts_with(BINARIES);
    if tree && !source.contains("kestrike") {
        return Vec::new();
    }
    let tokens = tokens(source);
    let read = match tree {
        true => rooted(&tokens),
        false => vec![&tokens[..]],
    };
    let named = |entry: &&Entry| {
        read.iter().any(|tokens| names(tokens, entry))
            || (tree
                && read.iter().any(|path| path.contains(&entry.owner))
                && names(&tokens, entry))
    };
    let mut found: Vec<String> = (ENTRIES.iter().filter(named))
        .map(|entry| finding(path, entry))
        .collect();
    if tree && tokens.windows(2).any(|pair| pair == ["kestrike", "as"]) {
        found.push(format!("{path} gives the library another name"));
    }
    found
}

fn findings(files: &Files) -> Vec<String> {
    let mut found = Vec::new();
    for entry in &ENTRIES {
        let path = format!("{LIBRARY}{}", entry.file);
        match files.get(&path) {
            Some(source) => found.extend(undeclared(&path, source, entry)),
            None => found.push(format!("{path}: the file of a row is not read")),
        }
    }
    for (path, source) in files.iter().filter(|(path, _)| path.ends_with(".rs")) {
        found.extend(named(path, source));
    }
    found
}

const OUTSIDE: [&str; 7] = [
    "crates/kestrike-aws/src/planted.rs",
    "crates/kestrike-aws/src/bin/kestrike-owner/planted.rs",
    "crates/kestrike-reconciler/tests/planted.rs",
    "crates/kestrike-c/examples/planted.rs",
    "crates/kestrike-tools/build.rs",
    "crates/kestrike/src/bin/kestrike-planted.rs",
    "crates/kestrike/tests/planted.rs",
];

const TREE: &str = "crates/kestrike/src/failover_unit.rs";

fn home(entry: &Entry) -> String {
    match entry.form {
        Form::Sequence(module) => format!("kestrike::failover::{module}"),
        Form::Associated => "kestrike::storage".to_owned(),
        Form::Method => "kestrike::storage::store".to_owned(),
    }
}

fn plants(entry: &Entry) -> Vec<String> {
    let Entry { owner, name, .. } = *entry;
    let home = home(entry);
    let mut plants = vec![
        format!("fn planted() {{\n    let _ = {home}::{owner}::{name};\n}}\n"),
        format!("use {home}::{owner};\nfn planted() {{\n    let _ = {owner}::{name};\n}}\n"),
        format!("fn planted() {{\n    let _ = <{home}::{owner}>::{name};\n}}\n"),
    ];
    match entry.form {
        Form::Sequence(module) => plants.extend([
            format!("use {home}::{owner};\nfn planted(sequence: &{owner}) {{\n    sequence.run();\n}}\n"),
            format!("use {home}::{{self, {owner}}};\n"),
            format!("use {home}::*;\n"),
            format!("use kestrike::failover::{{{module}::{owner}, records}};\n"),
        ]),
        Form::Associated => {}
        Form::Method => plants.extend([
            format!("fn planted<S, L>(client: &mut {home}::{owner}<S, L>) {{\n    client.{name}();\n}}\n"),
            format!("fn planted<S, L>() {{\n    let _ = {home}::{owner}::<S, L>::{name};\n}}\n"),
        ]),
    }
    plants
}

#[test]
fn no_source_compiled_outside_the_library_names_an_entry_point_of_an_owner_sequence() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let files = read();
    assert_eq!(findings(&files), [""; 0]);
    let kinds = [
        "crates/kestrike-aws/src/bin/kestrike-owner/",
        "crates/kestrike-aws/tests/",
        "crates/kestrike-tools/src/",
        "crates/kestrike-tools/tests/",
        "crates/kestrike-tools/build.rs",
        "crates/kestrike/build.rs",
        "crates/kestrike/tests/",
        "crates/kestrike/fuzz/fuzz_targets/",
        "crates/kestrike/src/bin/kestrike-measure.rs",
        "crates/kestrike/src/failover_unit.rs",
        "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/",
    ];
    for kind in kinds {
        let read = |path: &&String| path.starts_with(kind) && path.ends_with(".rs");
        assert!(
            files.keys().any(|path| read(&path)),
            "no source under {kind}"
        );
    }
    let restarted = &ENTRIES[8];
    let mut named = files.clone();
    named.insert(OUTSIDE[0].to_owned(), plants(restarted)[0].clone());
    assert_eq!(findings(&named), [finding(OUTSIDE[0], restarted)]);
    let fresh = format!("{LIBRARY}{}", ENTRIES[0].file);
    let public = crate::clients_closed_tests::edited(files, &fresh, |text| {
        text.replacen("pub(crate) fn run", "pub fn run", 1)
    });
    let refused = format!("{fresh}: Fresh::run has 1 declarations, 0 of them pub(crate)");
    assert_eq!(findings(&public), [refused]);
}

#[test]
fn a_source_that_names_an_entry_point_fails_the_name_rule_by_its_row() {
    for entry in &ENTRIES {
        for text in plants(entry) {
            for place in OUTSIDE.iter().chain([&TREE]) {
                let found = named(place, &text);
                let expected = finding(place, entry);
                assert!(found.contains(&expected), "{place}: {text}: {found:?}");
            }
        }
    }
}

#[test]
fn a_sequence_row_named_through_a_renamed_module_fails_the_name_rule_by_its_type_and_name() {
    let renamed: [(&str, &str, &[&str]); 9] = [
        (
            "kestrike::failover::fresh",
            "Fresh::run",
            &["failover/fresh.rs", "failover/single_reach.rs"],
        ),
        (
            "kestrike::failover::restart",
            "Restart::run",
            &["failover/restart.rs", "failover/single_reach.rs"],
        ),
        (
            "kestrike::failover::takeover",
            "Takeover::nominated",
            &["failover/takeover.rs"],
        ),
        (
            "kestrike::failover::takeover",
            "Takeover::at_mark",
            &["failover/takeover.rs"],
        ),
        (
            "kestrike::failover::takeover",
            "Takeover::run",
            &["failover/takeover.rs"],
        ),
        (
            "kestrike::failover::takeover",
            "Takeover::run_vetted",
            &["failover/takeover.rs"],
        ),
        (
            "kestrike::failover::single_reach",
            "Restart::run",
            &["failover/restart.rs", "failover/single_reach.rs"],
        ),
        (
            "kestrike::failover::single_reach",
            "Fresh::run",
            &["failover/fresh.rs", "failover/single_reach.rs"],
        ),
        (
            "kestrike::failover::fresh",
            "Fresh::resume",
            &["failover/fresh_resume.rs"],
        ),
    ];
    let sequences: Vec<(String, String)> = (ENTRIES.iter())
        .filter(|entry| matches!(entry.form, Form::Sequence(_)))
        .map(|entry| (home(entry), format!("{}::{}", entry.owner, entry.name)))
        .collect();
    let planted: Vec<(String, String)> = (renamed.iter())
        .map(|(module, row, _)| ((*module).to_owned(), (*row).to_owned()))
        .collect();
    assert_eq!(planted, sequences);
    let mut wrong = Vec::new();
    for (module, row, files) in renamed {
        let text =
            format!("use {module} as renamed;\nfn planted() {{\n    let _ = renamed::{row};\n}}\n");
        for place in OUTSIDE {
            let expected: Vec<String> = (files.iter())
                .map(|file| format!("{place} names {row} of {file}"))
                .collect();
            let found = named(place, &text);
            if found != expected {
                wrong.push(format!("{place}: {module}: {row}: {found:?}"));
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
}

#[test]
fn a_declaration_outside_pub_crate_fails_the_visibility_rule_by_its_row() {
    for entry in &ENTRIES {
        let Entry { owner, name, .. } = *entry;
        let path = format!("{LIBRARY}{}", entry.file);
        let other = format!("impl Other {{\n    pub fn {name}() {{}}\n}}\n");
        let display = format!("impl Display for {owner} {{\n    fn {name}() {{}}\n}}\n");
        let declared = |ahead: &str| {
            format!(
                "impl<'a> {owner}<'a> {{\n    {ahead} fn {name}(&self) {{\n        fn {name}() {{}}\n    }}\n}}\n"
            )
        };
        let judged =
            |source: String| undeclared(&path, &format!("{other}{source}{display}"), entry);
        assert_eq!(judged(declared("pub(crate)")), None, "{owner}::{name}");
        for ahead in ["pub", "", "pub(super)", "pub(in crate::failover)"] {
            let refused =
                format!("{path}: {owner}::{name} has 1 declarations, 0 of them pub(crate)");
            assert_eq!(judged(declared(ahead)), Some(refused), "{ahead}");
        }
        let absent = format!("{path}: {owner}::{name} has 0 declarations, 0 of them pub(crate)");
        assert_eq!(judged(String::new()), Some(absent));
        let twice = format!("{path}: {owner}::{name} has 2 declarations, 1 of them pub(crate)");
        let both = format!("{}{}", declared("pub(crate)"), declared("pub"));
        assert_eq!(judged(both), Some(twice));
    }
}

#[test]
fn a_source_that_names_no_row_in_a_form_the_rule_reads_passes() {
    let public = [
        "use kestrike::storage::{ServingAuthority, Session};\nfn planted(session: Session) -> ServingAuthority {\n    ServingAuthority::new(session)\n}\n",
        "use kestrike::storage::store::Client;\nfn planted<S, L>(client: &mut Client<S, L>) {\n    let _ = Client::<S, L>::bump;\n    client.bump();\n}\n",
        "use kestrike::failover::fresh::Refusals;\nuse kestrike::failover::restart::{Check, LocalSource};\nuse kestrike::failover::single_reach::SingleReachCheck;\nuse kestrike::failover::takeover::Next;\n",
        "fn planted(start: Start) {\n    let _ = (Role::Fresh, Rerun::Takeover, Kind::Restart);\n    start.run();\n}\n",
    ];
    for text in public {
        for place in OUTSIDE.iter().chain([&TREE]) {
            assert_eq!(named(place, text), [""; 0], "{place}: {text}");
        }
    }
    for entry in &ENTRIES {
        let Entry { owner, name, .. } = *entry;
        let home = home(entry);
        let unread = [
            format!("// {home}::{owner}::{name} and use {home}::{owner};\n"),
            format!(
                "/// ```\n/// use {home}::{owner};\n/// let _ = {owner}::{name};\n/// ```\nfn planted() {{}}\n"
            ),
            format!("/* {home}::{owner}::{name} */\n"),
            format!("const TEXT: &str = \"{home}::{owner}::{name}\";\n"),
            format!("const TEXT: &str = r#\"use {home}::{owner}; client.{name}()\"#;\n"),
        ];
        for text in unread {
            for place in OUTSIDE.iter().chain([&TREE]) {
                assert_eq!(named(place, &text), [""; 0], "{place}: {text}");
            }
        }
        let own = home.replacen("kestrike", "crate", 1);
        let inside = format!(
            "use {own}::{owner};\nfn planted(client: &mut Client) {{\n    let _ = {owner}::{name};\n    client.{name}();\n}}\n"
        );
        assert_eq!(named(TREE, &inside), [""; 0], "{inside}");
        assert!(named(OUTSIDE[0], &inside).contains(&finding(OUTSIDE[0], entry)));
    }
    let renamed = "use kestrike as library;\n";
    assert_eq!(
        named(TREE, renamed),
        [format!("{TREE} gives the library another name")]
    );
    assert_eq!(named(OUTSIDE[0], renamed), [""; 0]);
}
