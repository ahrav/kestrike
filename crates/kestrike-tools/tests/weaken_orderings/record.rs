use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use kestrike_tools::genmc::{package_sources, read_decoded};
use kestrike_tools::json::{self, Integer, Object, Text, Value};
use kestrike_tools::orderings::check::check_built;
use kestrike_tools::orderings::sites::EXTERNAL;

use super::check::listing;
use super::{scratch, tool};
use crate::paths::tests::Scratch;

const SOURCES: &str = "crates/kestrike/src";
const RECORD: &str = "built/debug/deps/kestrike-0123456789abcdef.d";
const LIBRARY: &str = "/built/debug/deps/libkestrike-0123456789abcdef.rlib";
const PRODUCTION: &str =
    "; no file is excluded, and each file the declarations would exclude counts as production";

/// `BASE` is the expected output of `check` for `TRANSCRIBER` when invoked without `--record`.
const BASE: &str = r#"{
  "refusals": [],
  "rows": {},
  "unrun": [],
  "sites": 0,
  "excluded": [
    "crates/kestrike/src/live/leaf.rs"
  ],
  "credited": false
}
"#;

type Sources = &'static [(&'static str, &'static str)];

const TRANSCRIBER: Sources = &[
    (
        "mod.rs",
        "#[macro_use]\nmod definitions;\nmod live;\n#[cfg(test)]\n#[path = \"live/leaf.rs\"]\nmod helper;\n",
    ),
    (
        "definitions/mod.rs",
        "macro_rules! load {\n    () => {\n        ::core::include!(\"payload.rs\");\n    };\n}\n",
    ),
    ("definitions/payload.rs", "fn made() {}\n"),
    ("live/mod.rs", "load!();\n"),
    ("live/payload.rs", "mod leaf;\n"),
    ("live/leaf.rs", ""),
];

const RAW_MOD: Sources = &[
    (
        "mod.rs",
        "#[path = \"x/d.rs\"]\nmod d;\n#[cfg(test)]\n#[path = \"x/mod/leaf.rs\"]\nmod helper;\n",
    ),
    ("x/d.rs", "mod r#mod;\n"),
    ("x/mod.rs", "mod leaf;\n"),
    ("x/mod/leaf.rs", ""),
];

const ATTRIBUTE_MACRO: Sources = &[
    (
        "mod.rs",
        "mod other;\n#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n",
    ),
    (
        "other/mod.rs",
        "#[relocate::to(\"../real/target.rs\")]\nmod live;\n",
    ),
    ("real/target.rs", ""),
];

const RENAMED_INCLUDE: Sources = &[
    (
        "mod.rs",
        "mod storage;\n#[cfg(test)]\n#[path = \"storage/leaf.rs\"]\nmod helper;\n",
    ),
    (
        "storage/mod.rs",
        "use ::core::include as splice;\nsplice!(\"decls.rs\");\n",
    ),
    ("storage/decls.rs", "mod leaf;\n"),
    ("storage/leaf.rs", ""),
];

const BARE_SLOT: Sources = &[
    (
        "mod.rs",
        "mod p;\n#[path = \"p/d/s.rs\"]\nmod s;\n#[cfg(test)]\n#[path = \"p/d/foo/leaf.rs\"]\nmod helper;\n",
    ),
    ("p/mod.rs", "mod d {\n    mod foo;\n}\n"),
    (
        "p/d/foo.rs",
        "mod leaf;\n#[cfg(any())]\n#[path = \"s.rs\"]\nmod back;\n",
    ),
    ("p/d/s.rs", "#[path = \"foo.rs\"]\nmod foo;\nmod early;\n"),
    ("p/d/early.rs", ""),
    ("p/d/leaf.rs", ""),
    ("p/d/foo/leaf.rs", ""),
];

/// `built(later)` is `later` minutes after the record's modification time.
fn built(later: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + 60 * later)
}

fn written(path: &Path, text: &str, time: SystemTime) {
    fs::create_dir_all(path.parent().expect("a file has a parent")).expect("made");
    fs::write(path, text).expect("the file is written");
    let file = fs::File::options().write(true).open(path).expect("opens");
    file.set_modified(time).expect("the time is set");
}

/// `linked` makes `link` a link to `target` and sets the link's own modification time to
/// `time` rounded down to a whole second.
fn linked(target: &str, link: &Path, time: SystemTime) {
    symlink(target, link).expect("linked");
    let name = CString::new(link.as_os_str().as_bytes()).expect("a path without NUL");
    let since = time.duration_since(SystemTime::UNIX_EPOCH);
    let stamp = libc::timespec {
        tv_sec: libc::time_t::try_from(since.expect("a time after 1970").as_secs()).expect("fits"),
        tv_nsec: 0,
    };
    let times = [stamp; 2];
    // SAFETY: `name` is a NUL-terminated path and `times` holds the two times the call reads;
    // both outlive the call.
    let set = unsafe {
        libc::utimensat(
            libc::AT_FDCWD,
            name.as_ptr(),
            times.as_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    assert_eq!(set, 0, "{}: {}", link.display(), io::Error::last_os_error());
}

/// A scratch checkout whose kernel package includes one file of the crate.
struct Tree {
    scratch: Scratch,
    top: PathBuf,
    leaf: String,
}

impl Tree {
    /// `listed` puts the leaf among the catalog's `files`.
    fn new(label: &str, leaf: &str, listed: bool, sources: Sources) -> Self {
        let scratch = scratch(label);
        let top = scratch.0.join("top");
        let leaf = format!("{SOURCES}/{leaf}");
        let files = if listed {
            format!("\"{leaf}\"")
        } else {
            String::new()
        };
        let kernel = format!("#[path = \"../../{leaf}\"]\nmod held;\n");
        let inputs = [
            (
                "verification/orderings/expected.json",
                format!("{{\"files\": [{files}], \"rows\": []}}\n"),
            ),
            (
                "verification/genmc/expected.json",
                "{\"package\": \"package\", \"cases\": {}, \"bindings\": []}\n".to_owned(),
            ),
            (
                "verification/rc11/expected.json",
                "{\"tests\": {}}\n".to_owned(),
            ),
            (
                "verification/obligations.json",
                "{\"records\": []}\n".to_owned(),
            ),
            ("package/src/k.rs", kernel),
            (
                "crates/kestrike/src/lib.rs",
                "::core::include!(\"mod.rs\");\n".to_owned(),
            ),
        ];
        for (path, text) in &inputs {
            written(&top.join(path), text, built(0));
        }
        for (path, text) in sources {
            written(&top.join(SOURCES).join(path), text, built(0));
        }
        Self { scratch, top, leaf }
    }

    fn record(&self) -> PathBuf {
        self.scratch.0.join(RECORD)
    }

    /// Writes the record of a library build that read `listed`, each path copied verbatim.
    fn build(&self, listed: &[&str]) {
        let paths = listed.join(" ");
        let mut text = format!("/built/debug/deps/kestrike-0123456789abcdef.d: {paths}\n\n");
        text.push_str(&format!("{LIBRARY}: {paths}\n\n"));
        for path in listed {
            text.push_str(&format!("{path}:\n"));
        }
        written(&self.record(), &text, built(0));
    }

    /// `checked` returns the exit code and stdout from `check`, started in the scratch directory.
    /// When `recorded` is true, it passes [`RECORD`], a path relative to that directory, via
    /// `--record`.
    fn checked(&self, recorded: bool) -> (Option<i32>, String) {
        let args: &[&str] = if recorded {
            &["check", "--record", RECORD]
        } else {
            &["check"]
        };
        let run = tool(&self.top, args, &self.scratch.0);
        let printed = String::from_utf8(run.stdout).expect("UTF-8");
        (run.status.code(), printed)
    }

    fn refuted(&self) -> String {
        format!(
            "{} is excluded as a file that test-only items alone load, and the build record lists \
             it: a build of a library of the kernel crate's name read it, which the caller vouches \
             is this checkout's and outside cfg(test)",
            self.leaf
        )
    }

    fn lacked(&self) -> String {
        format!(
            "{} is listed and the kernel package includes no production file there",
            self.leaf
        )
    }
}

fn texts(items: &[&str]) -> Value {
    let items = items.iter().map(|item| Value::String(Text::from(*item)));
    Value::Array(items.collect())
}

/// The report of a tree with no row: its `scope file` refusals, its excluded files, its stop and
/// its record's line.
fn report(refused: &[&str], excluded: &[&str], stop: Option<&str>, record: Option<&str>) -> Value {
    let refusal = |message: &&str| {
        let mut entry = Object::new();
        entry.insert("refusal", Value::String(Text::from("scope file")));
        entry.insert("message", Value::String(Text::from(*message)));
        Value::Object(entry)
    };
    let mut report = Object::new();
    report.insert(
        "refusals",
        Value::Array(refused.iter().map(refusal).collect()),
    );
    report.insert("rows", Value::Object(Object::new()));
    report.insert("unrun", Value::Array(Vec::new()));
    report.insert("sites", Value::Integer(Integer::from(0_usize)));
    report.insert("excluded", texts(excluded));
    if let Some(stop) = stop {
        report.insert("stop", Value::String(Text::from(stop)));
    }
    if let Some(record) = record {
        report.insert("record", Value::String(Text::from(record)));
    }
    report.insert("credited", Value::Bool(false));
    Value::Object(report)
}

fn printed(report: &Value) -> String {
    format!("{}\n", json::indented_in_order(report))
}

/// `all` returns the source paths for a library build record: `{SOURCES}/lib.rs` first, then the
/// paths in `sources` in order.
fn all(sources: Sources) -> Vec<String> {
    let root = [format!("{SOURCES}/lib.rs")];
    let named = sources.iter().map(|(path, _)| format!("{SOURCES}/{path}"));
    root.into_iter().chain(named).collect()
}

/// In each tree the declarations exclude a file that the compiler builds outside `cfg(test)`.
/// `check` exits 0 with no record and with a record that lists the tree's other sources, and exits
/// 1 with the refusal when the record lists the file as the compiler spells it. The run that
/// refuses preserves the listing of the scratch directory, which holds the checkout and the record.
#[test]
fn the_record_refuses_each_excluded_file_it_lists() {
    let rows: [(&str, &str, Sources, &str); 4] = [
        ("transcriber", "live/leaf.rs", TRANSCRIBER, "live/leaf.rs"),
        ("raw-mod", "x/mod/leaf.rs", RAW_MOD, "x/mod/leaf.rs"),
        (
            "attribute-macro",
            "real/target.rs",
            ATTRIBUTE_MACRO,
            "other/../real/target.rs",
        ),
        (
            "renamed-include",
            "storage/leaf.rs",
            RENAMED_INCLUDE,
            "storage/leaf.rs",
        ),
    ];
    for (label, leaf, sources, spelled) in rows {
        let tree = Tree::new(&format!("record-{label}"), leaf, false, sources);
        let excluded = [tree.leaf.as_str()];
        let expected = printed(&report(&[], &excluded, None, None));
        assert_eq!(tree.checked(false), (Some(0), expected), "{label}");
        let all = all(sources);
        let others = all.iter().filter(|path| **path != tree.leaf);
        let mut listed: Vec<&str> = others.map(String::as_str).collect();
        tree.build(&listed);
        let expected = printed(&report(&[], &excluded, None, Some(RECORD)));
        assert_eq!(tree.checked(true), (Some(0), expected), "{label}");
        let spelled = format!("{SOURCES}/{spelled}");
        listed.push(&spelled);
        tree.build(&listed);
        let refuted = tree.refuted();
        let expected = printed(&report(&[&refuted], &excluded, None, Some(RECORD)));
        let ahead = listing(&tree.scratch.0);
        assert_eq!(tree.checked(true), (Some(1), expected), "{label}");
        assert_eq!(listing(&tree.scratch.0), ahead, "{label}");
    }
}

#[test]
fn a_check_with_no_record_prints_the_classification_s_report() {
    let tree = Tree::new("record-none", "live/leaf.rs", false, TRANSCRIBER);
    assert_eq!(tree.checked(false), (Some(0), BASE.to_owned()));
}

/// A `macro` item stops every exclusion, so the classification counts the leaf as production and
/// a record that lists the leaf adds only `record` to the report. In the control, the
/// declarations exclude the leaf, so `check` refuses the leaf under the same record, ahead of the
/// refusal of the listed file that the check gives with no record. With a source newer than the
/// record, `check` gives the refusal it gives with no record and the stale record's line.
#[test]
fn a_record_under_a_stop_adds_its_member_alone() {
    let tree = Tree::new("record-stop", "live/leaf.rs", true, TRANSCRIBER);
    let all = all(TRANSCRIBER);
    let listed: Vec<&str> = all.iter().map(String::as_str).collect();
    tree.build(&listed);
    let (refuted, lacked) = (tree.refuted(), tree.lacked());
    let excluded = [tree.leaf.as_str()];
    let expected = printed(&report(&[&lacked], &excluded, None, None));
    assert_eq!(tree.checked(false), (Some(1), expected));
    let expected = printed(&report(&[&refuted, &lacked], &excluded, None, Some(RECORD)));
    assert_eq!(tree.checked(true), (Some(1), expected));
    let newer = tree.top.join(SOURCES).join("live/mod.rs");
    written(&newer, "load!();\n", built(1));
    let line = format!(
        "{RECORD}: stale and not used, since {SOURCES}/live/mod.rs is newer than the record or \
         cannot be inspected"
    );
    let expected = printed(&report(&[&lacked], &excluded, None, Some(&line)));
    assert_eq!(tree.checked(true), (Some(1), expected));
    written(&newer, "load!();\n", built(0));
    let stopper = tree.top.join(SOURCES).join("stopper.rs");
    written(&stopper, "macro made() {}\n", built(0));
    let stop = format!("{SOURCES}/stopper.rs:1: a `macro` item{PRODUCTION}");
    let expected = printed(&report(&[], &[], Some(&stop), None));
    assert_eq!(tree.checked(false), (Some(0), expected));
    let expected = printed(&report(&[], &[], Some(&stop), Some(RECORD)));
    assert_eq!(tree.checked(true), (Some(0), expected));
}

/// When a listed source is newer than the record, `check` exits 0 and adds a stale-record
/// diagnostic to the baseline report: the member `record`, which names the first newer source in
/// the record's order. In the control every source is as old as the record, and the record
/// refuses the leaf.
#[test]
fn a_stale_record_is_named_and_not_used() {
    let tree = Tree::new("record-stale", "live/leaf.rs", false, TRANSCRIBER);
    let all = all(TRANSCRIBER);
    let listed: Vec<&str> = all.iter().map(String::as_str).collect();
    tree.build(&listed);
    let (code, control) = tree.checked(true);
    assert_eq!(code, Some(1), "{control}");
    for newer in ["live/payload.rs", "live/mod.rs"] {
        let path = tree.top.join(SOURCES).join(newer);
        let text = fs::read_to_string(&path).expect("reads");
        written(&path, &text, built(1));
    }
    let line = format!(
        "{RECORD}: stale and not used, since {SOURCES}/live/mod.rs is newer than the record or \
         cannot be inspected"
    );
    let excluded = [tree.leaf.as_str()];
    let expected = printed(&report(&[], &excluded, None, Some(&line)));
    assert_eq!(tree.checked(true), (Some(0), expected));
}

/// `check` exits 2 and prints a report of one member, `error`, for a record it cannot take: a
/// missing file, an empty file, a file with malformed dependency syntax, a test build's record,
/// a record whose one listed file is missing and is no crate source,
/// and a record that lists a crate path that leaves the checkout by `..` or through a link. A
/// missing record gives its error ahead of the error of a missing catalog. In the control the
/// record lists only the leaf, and `check` refuses the leaf and exits 1.
#[test]
fn a_record_the_check_cannot_take_exits_2_with_its_sentence() {
    let tree = Tree::new("record-refused", "live/leaf.rs", false, TRANSCRIBER);
    let record = tree.record();
    let error = |sentence: String| {
        let mut report = Object::new();
        report.insert("error", Value::String(Text::from(sentence)));
        printed(&Value::Object(report))
    };
    let refused = |label: &str, sentence: String| {
        assert_eq!(tree.checked(true), (Some(2), error(sentence)), "{label}");
    };
    let unreadable = |reason: &str| format!("unreadable build record: {RECORD} {reason}");
    refused("no file", unreadable("is no regular file"));
    let bare = tool(
        &tree.scratch.0,
        &["check", "--record", RECORD],
        &tree.scratch.0,
    );
    let expected = error(unreadable("is no regular file"));
    assert_eq!(String::from_utf8(bare.stdout).expect("UTF-8"), expected);
    written(&record, "", built(0));
    refused("an empty file", unreadable("is empty"));
    written(&record, "fn made() {}\n", built(0));
    let rule = "is no dependency file of one build: line 1 is no rule";
    refused("a Rust source", unreadable(rule));
    let executable = format!("/built/debug/deps/kestrike-0f: {0}\n\n{0}:\n", tree.leaf);
    written(&record, &executable, built(0));
    let library = "holds no rule for libkestrike-<hex>.rlib, the output of a build of the kernel \
                   crate's library";
    refused("a test build's record", unreadable(library));
    tree.build(&["gone.rs"]);
    let unsourced = unreadable("lists no source under crates/kestrike/src");
    refused("a missing file and no crate source", unsourced);
    let outside = tree.scratch.0.join("outside");
    written(&outside.join("out.rs"), "", built(0));
    symlink(&outside, tree.top.join(SOURCES).join("away")).expect("linked");
    symlink("loop.rs", tree.top.join(SOURCES).join("loop.rs")).expect("linked");
    let rows = [
        ("../../../../outside/out.rs", "holds a .. component"),
        ("away/out.rs", "leaves the checkout through a link"),
        (
            "loop.rs",
            "cannot be followed to a place under the checkout",
        ),
    ];
    for (path, reason) in rows {
        let listed = format!("{SOURCES}/{path}");
        tree.build(&[&tree.leaf, &listed]);
        let sentence =
            format!("a path outside the checkout: {RECORD}: the listed path {listed} {reason}");
        refused(path, sentence);
    }
    for link in ["away", "loop.rs"] {
        fs::remove_file(tree.top.join(SOURCES).join(link)).expect("removed");
    }
    tree.build(&[&tree.leaf]);
    let excluded = [tree.leaf.as_str()];
    let expected = printed(&report(&[&tree.refuted()], &excluded, None, Some(RECORD)));
    assert_eq!(tree.checked(true), (Some(1), expected));
}

/// `p/mod.rs` loads `p/d/foo.rs` through the inline module `d`, so the compiler builds
/// `p/d/foo/leaf.rs` outside `cfg(test)`, and a path attribute of `p/d/s.rs` loads `foo.rs` too.
/// The classification counts the leaf as production, so `check` exits 0 with an empty `excluded`
/// list without a record, with a record of every source and with a record that leaves the leaf
/// out. In the control `p/mod.rs` is empty, and `check` excludes the leaf and refuses its listing
/// because the leaf lies outside the production module tree; the record of every source then
/// refuses the leaf as well.
#[test]
fn a_leaf_below_an_inline_module_is_production_with_and_without_a_record() {
    let tree = Tree::new("record-bare-slot", "p/d/foo/leaf.rs", true, BARE_SLOT);
    let expected = printed(&report(&[], &[], None, None));
    assert_eq!(tree.checked(false), (Some(0), expected));
    let all = all(BARE_SLOT);
    let others = all.iter().filter(|path| **path != tree.leaf);
    let others: Vec<&str> = others.map(String::as_str).collect();
    let listed: Vec<&str> = all.iter().map(String::as_str).collect();
    let expected = printed(&report(&[], &[], None, Some(RECORD)));
    for built in [&others, &listed] {
        tree.build(built);
        assert_eq!(tree.checked(true), (Some(0), expected.clone()));
    }
    written(&tree.top.join(SOURCES).join("p/mod.rs"), "", built(0));
    let (refuted, lacked) = (tree.refuted(), tree.lacked());
    let excluded = [tree.leaf.as_str()];
    let expected = printed(&report(&[&lacked], &excluded, None, None));
    assert_eq!(tree.checked(false), (Some(1), expected));
    let expected = printed(&report(&[&refuted, &lacked], &excluded, None, Some(RECORD)));
    assert_eq!(tree.checked(true), (Some(1), expected));
}

/// The kernel package includes `leaf.rs` by a path attribute of `k.rs` and by its link
/// `linked.rs`, and `other.rs` by `second.rs`; the crate's `mod.rs` declares both files under
/// `cfg(test)`. The record lists
/// `mod.rs` and `leaf.rs`, so `check` reports one refusal for `leaf.rs` and leaves `other.rs` and
/// the `excluded` list as the check with no record has them.
#[test]
fn a_record_refuses_each_listed_exclusion_once_and_no_other() {
    const TWO: Sources = &[
        (
            "mod.rs",
            "#[cfg(test)]\n#[path = \"leaf.rs\"]\nmod a;\n#[cfg(test)]\n#[path = \"other.rs\"]\nmod b;\n",
        ),
        ("leaf.rs", ""),
        ("other.rs", ""),
    ];
    let tree = Tree::new("record-once", "leaf.rs", false, TWO);
    let second = format!("#[path = \"../../{SOURCES}/other.rs\"]\nmod other;\n");
    written(&tree.top.join("package/src/second.rs"), &second, built(0));
    let linked = tree.top.join("package/src/linked.rs");
    symlink(tree.top.join(&tree.leaf), linked).expect("linked");
    let other = format!("{SOURCES}/other.rs");
    let excluded = [tree.leaf.as_str(), tree.leaf.as_str(), other.as_str()];
    let expected = printed(&report(&[], &excluded, None, None));
    assert_eq!(tree.checked(false), (Some(0), expected));
    let root = format!("{SOURCES}/mod.rs");
    tree.build(&[&root, &tree.leaf]);
    let expected = printed(&report(&[&tree.refuted()], &excluded, None, Some(RECORD)));
    assert_eq!(tree.checked(true), (Some(1), expected));
}

/// The record lists every source, the excluded leaf through the link `alias.rs`, and
/// `d/../../input.rs`, which is the top's `input.rs` because `d` is a link to `sub/deep`. While
/// both links and `input.rs` are as old as the record, `check` refuses the leaf and exits 1.
/// With `input.rs` newer than the record, and again with `alias.rs` made anew to the same
/// target, `check` exits 0 with the report it gives without a record and the stale record's
/// line, which names the listed path.
#[test]
fn a_newer_link_or_a_newer_file_behind_a_link_leaves_the_record_unused() {
    let tree = Tree::new("record-links", "live/leaf.rs", false, TRANSCRIBER);
    let alias = tree.top.join("alias.rs");
    linked(&tree.leaf, &alias, built(0));
    fs::create_dir_all(tree.top.join("sub/deep")).expect("made");
    linked("sub/deep", &tree.top.join("d"), built(0));
    written(&tree.top.join("input.rs"), "", built(0));
    let all = all(TRANSCRIBER);
    let others = all.iter().filter(|path| **path != tree.leaf);
    let mut listed: Vec<&str> = others.map(String::as_str).collect();
    listed.extend(["alias.rs", "d/../../input.rs"]);
    tree.build(&listed);
    let excluded = [tree.leaf.as_str()];
    let used = printed(&report(&[&tree.refuted()], &excluded, None, Some(RECORD)));
    let unused = |listed: &str| {
        let line = format!(
            "{RECORD}: stale and not used, since {listed} is newer than the record or cannot be \
             inspected"
        );
        printed(&report(&[], &excluded, None, Some(&line)))
    };
    assert_eq!(tree.checked(true), (Some(1), used.clone()));
    written(&tree.top.join("input.rs"), "", built(1));
    assert_eq!(tree.checked(true), (Some(0), unused("d/../../input.rs")));
    written(&tree.top.join("input.rs"), "", built(0));
    assert_eq!(tree.checked(true), (Some(1), used));
    fs::remove_file(&alias).expect("removed");
    linked(&tree.leaf, &alias, built(1));
    assert_eq!(tree.checked(true), (Some(0), unused("alias.rs")));
}

/// The record lists the excluded leaf
/// by an absolute path through `alias`, a link to the top whose own time is later than the
/// record's, and `check` refuses the leaf with the top given as `alias` from the scratch
/// directory or as that link's absolute path. With the top given as the
/// empty string and as `.` from the top itself, `check` refuses the leaf under a record of
/// relative paths, and reads that record stale once it also lists `out.rs`, a link in the top
/// with the record's time to a newer file outside the top, or `Cargo.toml`, a file at the top
/// newer than the record.
#[test]
fn a_relative_or_an_empty_top_reads_the_record_as_the_top_s_own_path_does() {
    let tree = Tree::new("record-tops", "live/leaf.rs", false, TRANSCRIBER);
    let place = fs::canonicalize(&tree.scratch.0).expect("the scratch directory's place");
    let alias = place.join("alias");
    linked("top", &alias, built(1));
    let all = all(TRANSCRIBER);
    let others = all.iter().filter(|path| **path != tree.leaf);
    let mut listed: Vec<&str> = others.map(String::as_str).collect();
    let spelled = alias.join(&tree.leaf);
    let spelled = spelled.to_str().expect("UTF-8").replace(' ', "\\ ");
    listed.push(&spelled);
    tree.build(&listed);
    let excluded = [tree.leaf.as_str()];
    let record = ["check", "--record", RECORD];
    let expected = printed(&report(&[&tree.refuted()], &excluded, None, Some(RECORD)));
    for top in [Path::new("alias"), alias.as_path()] {
        let run = tool(top, &record, &place);
        let printed = String::from_utf8(run.stdout).expect("UTF-8");
        assert_eq!((run.status.code(), printed), (Some(1), expected.clone()));
    }
    let listed: Vec<&str> = all.iter().map(String::as_str).collect();
    written(&tree.scratch.0.join("outside/out.rs"), "", built(1));
    linked("../outside/out.rs", &tree.top.join("out.rs"), built(0));
    let given = format!("../{RECORD}");
    written(&tree.top.join("Cargo.toml"), "", built(1));
    let unused = |listed: &str| {
        let line = format!(
            "{given}: stale and not used, since {listed} is newer than the record or cannot be \
             inspected"
        );
        printed(&report(&[], &excluded, None, Some(&line)))
    };
    let used = printed(&report(&[&tree.refuted()], &excluded, None, Some(&given)));
    let rows = [
        (None, 1, used),
        (Some("out.rs"), 0, unused("out.rs")),
        (Some("Cargo.toml"), 0, unused("Cargo.toml")),
    ];
    for (also, code, expected) in rows {
        let listed: Vec<&str> = listed.iter().copied().chain(also).collect();
        tree.build(&listed);
        for top in ["", "."] {
            let run = tool(Path::new(top), &["check", "--record", &given], &tree.top);
            let printed = String::from_utf8(run.stdout).expect("UTF-8");
            assert_eq!((run.status.code(), printed), (Some(code), expected.clone()));
        }
    }
}

/// `check_built` reads the record against the root it checks. Two checkouts hold the same files,
/// and the second's `live/mod.rs` is newer than the first's record: the library refuses the leaf
/// for the first checkout and reads the record as stale for the second.
#[test]
fn the_library_reads_the_record_against_the_root_it_checks() {
    let first = Tree::new("record-root-first", "live/leaf.rs", false, TRANSCRIBER);
    let second = Tree::new("record-root-second", "live/leaf.rs", false, TRANSCRIBER);
    let all = all(TRANSCRIBER);
    let listed: Vec<&str> = all.iter().map(String::as_str).collect();
    first.build(&listed);
    let newer = second.top.join(SOURCES).join("live/mod.rs");
    written(&newer, "load!();\n", built(1));
    let record = first.record();
    let given = record.to_str().expect("UTF-8");
    let judged = |tree: &Tree| {
        let read = |path: &str| read_decoded(&tree.top, path);
        check_built(
            &read,
            &tree.top,
            &tree.top,
            EXTERNAL,
            &package_sources,
            &record,
        )
    };
    let excluded = [first.leaf.as_str()];
    let expected = report(&[&first.refuted()], &excluded, None, Some(given));
    assert_eq!(judged(&first), (expected, 1));
    let line = format!(
        "{given}: stale and not used, since {SOURCES}/live/mod.rs is newer than the record or \
         cannot be inspected"
    );
    let expected = report(&[], &excluded, None, Some(&line));
    assert_eq!(judged(&second), (expected, 0));
}
