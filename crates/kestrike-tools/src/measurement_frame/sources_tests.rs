use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{resolve, source_problem};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::sources_support::{Replayed, recorded, replayed};
use crate::measurement_frame::test_support::members;
use crate::measurement_frame::tracked_tree::{environ, git, starts};
use crate::paths::tests::Scratch;
use crate::text::{Text, text};

fn items(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn word(value: Option<&Value>) -> &str {
    match value {
        Some(Value::String(text)) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn pairs(tree: &'static Object, key: &str) -> Vec<(&'static str, &'static str)> {
    items(tree.get(key))
        .iter()
        .map(|pair| match items(Some(pair)) {
            [first, second] => (word(Some(first)), word(Some(second))),
            other => panic!("{key} holds pairs, not {other:?}"),
        })
        .collect()
}

/// A recorded file's text holds each byte that is no UTF-8 as the surrogate U+DC00 plus the byte.
fn bytes(value: &Value) -> Vec<u8> {
    match value {
        Value::String(text) => text
            .to_os()
            .expect("a recorded file's text encodes as bytes")
            .into_vec(),
        other => panic!("a text, not {other:?}"),
    }
}

fn case(name: &str) -> &'static [Value] {
    items(Some(recorded("cases")))
        .iter()
        .map(members)
        .find(|case| word(case.get("name")) == name)
        .map(|case| items(case.get("trees")))
        .unwrap_or_else(|| panic!("the recorded cases hold {name}"))
}

/// One recorded tree, written under its own scratch directory: `root` is `<scratch>/<tree>`, and
/// the replaying stand-ins stand beside it.
struct Planted {
    scratch: Scratch,
    root: PathBuf,
    stand_ins: Replayed,
}

fn planted(tree: &'static Object) -> Planted {
    let scratch = Scratch::new("sources");
    let root = scratch.0.join(word(tree.get("tree")));
    fs::create_dir(&root).expect("the tree is made");
    let stand_ins = replayed(&scratch.0);
    let named = |text: &str| {
        text.replace("<root>", root.to_str().expect("a scratch path is UTF-8"))
            .replace(
                "<above>",
                scratch.0.to_str().expect("a scratch path is UTF-8"),
            )
    };
    for (path, text) in pairs(tree, "above") {
        fs::write(scratch.0.join(path), text).expect("the file above is written");
    }
    for file in items(tree.get("files")) {
        let [path, text] = items(Some(file)) else {
            panic!("a file is a path and its text, not {file:?}");
        };
        let path = root.join(word(Some(path)));
        fs::create_dir_all(path.parent().expect("a file has a directory")).expect("it is made");
        fs::write(path, bytes(text)).expect("the file is written");
    }
    for (link, target) in pairs(tree, "links") {
        symlink(named(target), root.join(link)).expect("the link is made");
    }
    for fifo in items(tree.get("fifos")) {
        let path = CString::new(root.join(word(Some(fifo))).as_os_str().as_bytes())
            .expect("a scratch path holds no NUL");
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let made = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
        assert_eq!(
            made,
            0,
            "the FIFO is made: {}",
            std::io::Error::last_os_error()
        );
    }
    git(&root, &["init", "--quiet"]);
    git(&root, &["add", "--all"]);
    for path in items(tree.get("untracked")) {
        git(
            &root,
            &["rm", "--cached", "--quiet", "--", word(Some(path))],
        );
    }
    Planted {
        scratch,
        root,
        stand_ins,
    }
}

impl Planted {
    fn sources(&self, tree: &Object) -> Sources {
        let sources = Sources::new(self.root.clone(), self.root.clone(), environ())
            .with_cargo(self.stand_ins.cargo.clone().into());
        match tree.get("limit") {
            Some(Value::Null) => sources,
            Some(Value::Integer(limit)) => {
                sources.with_blob_limit(limit.to_string().parse().expect("a limit fits"))
            }
            other => panic!("a limit is null or an integer, not {other:?}"),
        }
    }

    fn named(&self, problem: Option<Text>) -> Option<Text> {
        let root = Text::from_os(self.root.as_os_str());
        problem.map(|problem| problem.replace(&root, &Text::from("<root>")))
    }

    /// `asked` returns the library's problem for the recorded `ask`, with the root written `<root>`.
    fn asked(&self, sources: &mut Sources, ask: &Object) -> Result<Option<Text>, Refusal> {
        let source = ask.get("source").expect("an ask holds its source");
        let found = match ask.get("resolve") {
            None => source_problem(sources, source)?,
            Some(direct) => {
                let direct = members(direct);
                let producer = flag(direct.get("producer").expect("a direct ask names producer"));
                let content = word(direct.get("content")).as_bytes();
                let target = match direct.get("target") {
                    Some(Value::Null) => None,
                    target => Some(spelled(&self.root.join(word(target)))),
                };
                resolve(sources, source, producer, Some(content), target.as_ref())?
            }
        };
        Ok(self.named(found))
    }
}

fn spelled(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

fn flag(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        other => panic!("a flag is a boolean, not {other:?}"),
    }
}

/// `cut` keeps the written form of `problem` through the first occurrence of `upto` to omit the
/// system's or the interpreter's own text behind it, and keeps `problem` whole without an `upto`.
fn cut(problem: Option<Text>, upto: Option<&str>) -> Option<Text> {
    match (problem, upto) {
        (Some(problem), Some(upto)) => {
            let problem = problem.to_string();
            let end = problem
                .find(upto)
                .unwrap_or_else(|| panic!("{problem:?} holds {upto:?}"));
            Some(Text::from(&problem[..end + upto.len()]))
        }
        (problem, _) => problem,
    }
}

/// `answers` plants each tree of the recorded case `name` and asserts with [`answered`] that each
/// of its asks gives the script's recorded result on the same tree.
fn answers(name: &str) {
    for tree in case(name).iter().map(members) {
        answered(tree, &planted(tree));
    }
}

/// `answered` asserts that each ask of the recorded `tree` gives the script's recorded result on
/// `planted`. It compares the problems code point by code point, and only through the first `upto`
/// of their written form when the ask specifies one.
fn answered(tree: &'static Object, planted: &Planted) {
    let label = word(tree.get("label"));
    let asks = items(tree.get("asks"));
    let unrun = |ask: &Object| ask.get("unrun").is_some_and(flag);
    let absent = planted.scratch.0.join("absent-cargo");
    let shown = Text::from_os(absent.as_os_str());
    let mut sources = planted.sources(tree);
    if asks.iter().map(members).any(unrun) {
        sources = sources.with_cargo(absent.clone().into());
    }
    for ask in asks.iter().map(members) {
        let upto = ask.get("upto").map(|upto| word(Some(upto)));
        let found = planted
            .asked(&mut sources, ask)
            .map(|found| found.map(|problem| problem.replace(&shown, &Text::from("cargo"))));
        if unrun(ask) {
            fs::hard_link(&planted.stand_ins.cargo, &absent)
                .expect("the working cargo takes the path that named no file");
        }
        let found = found.unwrap_or_else(|fault| panic!("{label}: {ask:?} faults: {fault:?}"));
        let expected = match ask.get("problem") {
            Some(Value::Null) => None,
            Some(Value::String(problem)) => Some(problem.clone()),
            other => panic!("a recorded problem is null or a text, not {other:?}"),
        };
        assert_eq!(cut(found, upto), cut(expected, upto), "{label}: {ask:?}");
    }
}

#[test]
fn source_anchors_outside_the_repository_loops_fifos_and_docstrings_are_refused() {
    answers("source_anchors_outside_the_repository_loops_fifos_and_docstrings_are_refused");
}

#[test]
fn a_producer_inside_a_cfg_test_item_is_refused_and_the_item_after_it_resolves() {
    answers("a_producer_inside_a_cfg_test_item_is_refused_and_the_item_after_it_resolves");
}

#[test]
fn text_that_is_no_rust_declaration_is_refused_and_the_declaration_beside_it_resolves() {
    answers("text_that_is_no_rust_declaration_is_refused_and_the_declaration_beside_it_resolves");
}

#[test]
fn a_producer_in_a_module_its_parent_gates_is_refused() {
    answers("a_producer_in_a_module_its_parent_gates_is_refused");
}

#[test]
fn a_module_declared_with_a_path_attribute_is_placed_by_the_line_that_declares_it() {
    answers("a_module_declared_with_a_path_attribute_is_placed_by_the_line_that_declares_it");
}

#[test]
fn a_manifest_that_places_a_target_elsewhere_makes_no_root_of_the_default_file() {
    answers("a_manifest_that_places_a_target_elsewhere_makes_no_root_of_the_default_file");
}

#[test]
fn a_file_under_src_bin_is_a_root_only_where_its_manifest_builds_it() {
    answers("a_file_under_src_bin_is_a_root_only_where_its_manifest_builds_it");
}

#[test]
fn a_pathless_bin_is_a_root_only_where_one_tracked_file_gives_its_name() {
    answers("a_pathless_bin_is_a_root_only_where_one_tracked_file_gives_its_name");
}

#[test]
fn a_dot_named_file_under_src_bin_is_a_root_only_where_a_bin_names_its_path() {
    answers("a_dot_named_file_under_src_bin_is_a_root_only_where_a_bin_names_its_path");
}

#[test]
fn a_file_git_does_not_track_declares_no_module() {
    answers("a_file_git_does_not_track_declares_no_module");
}

#[test]
fn a_source_that_is_neither_rust_nor_python_is_refused() {
    answers("a_source_that_is_neither_rust_nor_python_is_refused");
}

#[test]
fn a_rust_source_is_refused_when_the_lister_does_not_run() {
    answers("a_rust_source_is_refused_when_the_lister_does_not_run");
}

#[test]
fn an_over_limit_source_file_is_refused() {
    answers("an_over_limit_source_file_is_refused");
}

#[test]
fn each_test_of_a_source_fires_alone_beside_a_source_that_resolves() {
    answers("each_test_of_a_source_fires_alone_beside_a_source_that_resolves");
}

#[test]
fn a_variant_is_found_among_variants_alone() {
    answers("a_variant_is_found_among_variants_alone");
}

#[test]
fn a_scoped_symbol_stands_for_each_visibility_of_its_row() {
    answers("a_scoped_symbol_stands_for_each_visibility_of_its_row");
}

#[test]
fn a_gated_row_fails_a_producer_and_serves_a_campaign() {
    answers("a_gated_row_fails_a_producer_and_serves_a_campaign");
}

#[test]
fn given_content_is_judged_in_the_given_target() {
    answers("given_content_is_judged_in_the_given_target");
}

#[test]
fn a_linked_or_untracked_source_resolves_by_its_target() {
    answers("a_linked_or_untracked_source_resolves_by_its_target");
}

#[test]
fn a_source_that_is_no_utf_8_outside_its_symbol_is_judged_by_its_replaced_text() {
    let name = "a_source_that_is_no_utf_8_outside_its_symbol_is_judged_by_its_replaced_text";
    for tree in case(name).iter().map(members) {
        let planted = planted(tree);
        let mut sources = [0, 0];
        for file in items(tree.get("files")) {
            let [path, text] = items(Some(file)) else {
                panic!("a file is a path and its text, not {file:?}");
            };
            let path = word(Some(path));
            let kinds = [path.ends_with(".rs"), path.ends_with(".py")];
            let written = fs::read(planted.root.join(path)).expect("the planted file is read");
            assert_eq!(written, bytes(text), "{path} holds its recorded bytes");
            assert_eq!(
                String::from_utf8(written).is_err(),
                kinds.contains(&true),
                "each source of the tree holds bytes that are no UTF-8: {path:?}"
            );
            for (count, kind) in sources.iter_mut().zip(kinds) {
                *count += usize::from(kind);
            }
        }
        assert_eq!(sources, [1, 1], "the tree holds a Rust and a Python source");
        answered(tree, &planted);
    }
}

/// The case's tree tracks `crates/é/src/store.rs` and `crates/é/src/stér.rs`. Each Rust producer
/// whose path spells the bytes of `é` as surrogate escapes names one of those files and has a
/// recorded problem that quotes the escaped path, and the Rust producer of the same file and symbol
/// in the decoded spelling resolves.
#[test]
fn a_source_cited_by_the_escapes_of_its_bytes_is_placed_by_its_spelled_text() {
    let name = "a_source_cited_by_the_escapes_of_its_bytes_is_placed_by_its_spelled_text";
    let member =
        |ask: &'static Object, key: &str| match members(ask.get("source").expect("a source"))
            .get(key)
        {
            Some(Value::String(text)) => text,
            other => panic!("{key} is a text, not {other:?}"),
        };
    let rust = Text::from(".rs");
    let mut refused = 0;
    for tree in case(name).iter().map(members) {
        let asks: Vec<&Object> = items(tree.get("asks")).iter().map(members).collect();
        for ask in &asks {
            let path = member(ask, "path");
            let decoded = Text::from_os(&path.to_os().expect("a recorded path encodes"));
            if decoded == *path || *member(ask, "kind") != "producer" || !path.ends_with(&rust) {
                continue;
            }
            let twin = asks
                .iter()
                .find(|twin| {
                    *member(twin, "path") == decoded
                        && ["kind", "symbol"]
                            .iter()
                            .all(|key| member(twin, key) == member(ask, key))
                })
                .expect("the decoded spelling is asked beside the escaped one");
            assert_eq!(twin.get("problem"), Some(&Value::Null), "{decoded:?}");
            let Some(Value::String(problem)) = ask.get("problem") else {
                panic!("the escaped spelling {path:?} has a recorded problem");
            };
            assert!(problem.contains(path), "{problem:?}");
            refused += 1;
        }
    }
    assert_eq!(
        refused, 3,
        "an escaped folder, an escaped file name and an escaped folder behind a parent step"
    );
    answers(name);
}

/// Each ask of the case names a directory or a file over the tree's limit, so its read is refused
/// in the escaped and in the decoded spelling. The refusal quotes the citation as given, with its
/// parent step when present, and names the resolved path inside `PosixPath(...)`. A Rust producer
/// under the escaped folder gets the read's refusal, since the read comes before the walk.
#[test]
fn a_refused_read_of_a_source_cited_by_escapes_names_the_path_as_spelled() {
    let name = "a_refused_read_of_a_source_cited_by_escapes_names_the_path_as_spelled";
    let mut asks = 0;
    for tree in case(name).iter().map(members) {
        for ask in items(tree.get("asks")).iter().map(members) {
            let Some(Value::String(problem)) = ask.get("problem") else {
                panic!("each read of the case is refused: {ask:?}");
            };
            let shown = problem.to_string();
            let (cited, read) = shown
                .split_once(" PosixPath('<root>/crates/")
                .expect("the refusal names the file it read");
            let path = match members(ask.get("source").expect("a source")).get("path") {
                Some(Value::String(path)) => path.to_string(),
                other => panic!("a path is a text, not {other:?}"),
            };
            assert_eq!(
                cited,
                format!("source {path}"),
                "the citation stands as given"
            );
            assert!(
                !read.contains(".."),
                "{shown}: the resolved path holds no parent step"
            );
            assert!(ask.get("upto").is_none(), "the whole sentence is compared");
            asks += 1;
        }
    }
    assert_eq!(asks, 6);
    answers(name);
}

fn anchor(path: &str, symbol: &str) -> Value {
    let mut anchor = Object::new();
    anchor.insert("path", Value::String(Text::from(path)));
    anchor.insert("symbol", Value::String(Text::from(symbol)));
    Value::Object(anchor)
}

fn given() -> (Planted, Sources) {
    let tree = members(&case("given_content_is_judged_in_the_given_target")[0]);
    let planted = planted(tree);
    let sources = planted.sources(tree);
    (planted, sources)
}

#[test]
fn empty_content_with_a_path_that_does_not_resolve_starts_no_lister() {
    let (planted, mut sources) = given();
    let gone = resolve(
        &mut sources,
        &anchor("gone.rs", "pub fn real"),
        true,
        Some(b""),
        None,
    )
    .expect("the anchor resolves without a fault");
    let gone = gone.map(|problem| problem.to_string());
    assert!(
        gone.as_deref()
            .is_some_and(|problem| problem.starts_with("path gone.rs does not resolve: ")),
        "{gone:?}"
    );
    assert_eq!(starts(&planted.stand_ins.rust_log), Vec::<String>::new());
    let held = resolve(
        &mut sources,
        &anchor("src/lib.rs", "pub fn real"),
        true,
        Some(b""),
        None,
    )
    .expect("the anchor resolves without a fault");
    assert_eq!(
        held,
        Some(Text::from(
            "src/lib.rs declares no 'pub fn real' outside docstrings and test items"
        ))
    );
    assert_eq!(starts(&planted.stand_ins.rust_log).len(), 1);
}

#[test]
fn an_anchor_that_is_no_object_is_a_fault() {
    let (_planted, mut sources) = given();
    let listed = Value::Array(vec![Value::String(Text::from("src/lib.rs"))]);
    let fault = resolve(&mut sources, &listed, false, None, None).expect_err("a list faults");
    assert_eq!(fault.kind(), Kind::Fault);
    assert_eq!(
        fault.sentence().to_string(),
        "an anchor to resolve is no object"
    );
    let found = resolve(
        &mut sources,
        &anchor("src/lib.rs", "pub fn real"),
        false,
        None,
        None,
    );
    assert_eq!(found.expect("an object resolves"), None);
}

#[test]
fn a_campaign_target_outside_the_root_is_a_fault() {
    let (planted, mut sources) = given();
    let outside = planted.scratch.0.join("outside.rs");
    fs::write(&outside, "pub fn real() {}\n").expect("the file outside is written");
    let content: &[u8] = b"pub fn real() {}\n";
    let source = anchor("src/lib.rs", "pub fn real");
    let fault = resolve(
        &mut sources,
        &source,
        false,
        Some(content),
        Some(&spelled(&outside)),
    )
    .expect_err("a target outside the root faults");
    assert_eq!(fault.kind(), Kind::Fault);
    assert_eq!(
        fault.sentence().to_string(),
        format!(
            "the source {} is not below the root",
            Text::from_os(outside.as_os_str()).repr()
        )
    );
    let inside = planted.root.join("src/lib.rs");
    let found = resolve(
        &mut sources,
        &source,
        false,
        Some(content),
        Some(&spelled(&inside)),
    );
    assert_eq!(found.expect("a target below the root resolves"), None);
}

#[test]
fn a_given_target_that_climbs_out_of_the_root_is_a_fault() {
    let (planted, mut sources) = given();
    let outside = planted.scratch.0.join("outside.rs");
    let inside = planted.root.join("src/lib.rs");
    let content = fs::read(&inside).expect("the source is read");
    fs::write(&outside, &content).expect("the file outside is written");
    let source = anchor("src/lib.rs", "pub fn real");
    for climbing in [
        planted.root.join("..").join("outside.rs"),
        planted.root.join("src/../../outside.rs"),
        planted.root.join("src/../src/lib.rs"),
    ] {
        let fault = resolve(
            &mut sources,
            &source,
            false,
            Some(&content),
            Some(&spelled(&climbing)),
        )
        .expect_err("a target that climbs out of the root faults");
        assert_eq!(fault.kind(), Kind::Fault);
        assert_eq!(
            fault.sentence().to_string(),
            format!(
                "the source {} is not below the root",
                Text::from_os(climbing.as_os_str()).repr()
            )
        );
    }
    let found = resolve(
        &mut sources,
        &source,
        false,
        Some(&content),
        Some(&spelled(&inside)),
    );
    assert_eq!(found.expect("a target below the root resolves"), None);
}

#[test]
fn a_target_equal_to_the_root_is_a_fault() {
    let scratch = Scratch::new("sources");
    let root = scratch.0.join("root.rs");
    fs::create_dir(&root).expect("the root is made");
    let stand_ins = replayed(&scratch.0);
    let mut sources =
        Sources::new(root.clone(), root.clone(), environ()).with_cargo(stand_ins.cargo.into());
    let content: &[u8] = b"pub fn real() {}\n";
    let source = anchor("lib.rs", "pub fn real");
    let fault = resolve(
        &mut sources,
        &source,
        false,
        Some(content),
        Some(&spelled(&root)),
    )
    .expect_err("a target that is the root faults");
    assert_eq!(fault.kind(), Kind::Fault);
    assert_eq!(
        fault.sentence().to_string(),
        format!(
            "the source {} is not below the root",
            Text::from_os(root.as_os_str()).repr()
        )
    );
    let inside = root.join("lib.rs");
    let found = resolve(
        &mut sources,
        &source,
        false,
        Some(content),
        Some(&spelled(&inside)),
    );
    assert_eq!(found.expect("a target below the root resolves"), None);
}

#[test]
fn a_given_target_under_two_leading_slashes_is_a_fault() {
    let (planted, mut sources) = given();
    let content: &[u8] = b"pub fn real() {}\n";
    let source = anchor("src/lib.rs", "pub fn real");
    let inside = spelled(&planted.root.join("src/lib.rs"));
    let doubled = text!("/", &inside);
    assert!(doubled.as_bytes().starts_with(b"//") && !doubled.as_bytes().starts_with(b"///"));
    for producer in [false, true] {
        let fault = resolve(
            &mut sources,
            &source,
            producer,
            Some(content),
            Some(&doubled),
        )
        .expect_err("a target under two leading slashes faults");
        assert_eq!(fault.kind(), Kind::Fault);
        assert_eq!(
            fault.sentence().to_string(),
            format!("the source {} is not below the root", doubled.repr())
        );
        let found = resolve(
            &mut sources,
            &source,
            producer,
            Some(content),
            Some(&inside),
        );
        assert_eq!(found.expect("a target under one slash resolves"), None);
    }
}

#[test]
fn a_given_target_that_encodes_to_no_path_is_a_problem_of_the_read() {
    let (planted, mut sources) = given();
    let lone = Text::from_code_points([0xd800]).expect("a surrogate is a code point");
    let target = text!(&planted.root, "/src/", lone, ".rs");
    assert_eq!(target.to_os(), None);
    let source = anchor("src/lib.rs", "pub fn real");
    for producer in [false, true] {
        let found = resolve(&mut sources, &source, producer, None, Some(&target));
        assert_eq!(
            found.expect("the read's problem is no fault"),
            Some(text!(
                "source src/lib.rs PosixPath(",
                target.repr(),
                ") is unreadable: surrogates not allowed"
            )),
            "producer {producer}"
        );
    }
    assert_eq!(starts(&planted.stand_ins.rust_log), Vec::<String>::new());
    let inside = spelled(&planted.root.join("src/lib.rs"));
    let found = resolve(&mut sources, &source, false, None, Some(&inside));
    assert_eq!(found.expect("a target that encodes resolves"), None);
}

/// The built tool makes its sources with `checkout_sources`. An anchor on a Python file is refused
/// there with one fixed sentence, and the stand-in named `python3` that leads the given `PATH` is
/// not started. A tool that looked `python3` up on that `PATH` would start the stand-in, take its
/// reply and find the anchor valid. The case then starts the stand-in's own file under the name
/// `spy` and reads its line in the log: a stand-in that wrote its start to no file the case reads
/// would leave the log empty there too.
#[test]
fn the_built_tool_s_sources_refuse_a_python_anchor_and_start_no_interpreter() {
    let scratch = Scratch::new("sources");
    let (root, bin) = (scratch.0.join("root"), scratch.0.join("bin"));
    for directory in [&root, &bin] {
        fs::create_dir(directory).expect("a directory of the case is made");
    }
    fs::write(root.join("tool.py"), "def real():\n    pass\n").expect("the source is written");
    let log = scratch.0.join("started.log");
    crate::fixtures::tests::script(
        &bin.join("python3"),
        &format!(
            "#!/bin/sh\necho python3 >> {}\n/usr/bin/cat > /dev/null\nprintf 'declared\\ndef real\\n'\n",
            crate::measurement_frame::test_support::shell_word(&log)
        ),
    );
    let spy = bin.join("spy");
    fs::hard_link(bin.join("python3"), &spy).expect("the stand-in takes a second name");
    let mut given = environ();
    crate::environ::set(&mut given, "PATH", bin.into_os_string());
    let mut sources =
        crate::measurement_frame::checkout_sources(&root, given).expect("the top resolves");
    for producer in [false, true] {
        let found = resolve(
            &mut sources,
            &anchor("tool.py", "def real"),
            producer,
            None,
            None,
        );
        assert_eq!(
            found.expect("the refusal is no fault"),
            Some(Text::from(
                "source tool.py is a Python file, and this check reads Rust sources alone"
            )),
            "producer {producer}"
        );
    }
    // A cited path that ends in `.py` is refused by its own text, whatever stands at it: no
    // file, an empty file outside the root, and a link to a Rust source that declares the symbol.
    fs::write(root.join("lib.rs"), "pub fn real() {}\n").expect("the Rust source is written");
    fs::write(scratch.0.join("outside.py"), "").expect("the file outside is written");
    std::os::unix::fs::symlink("lib.rs", root.join("alias.py")).expect("the link is made");
    for (path, symbol, problem) in [
        (
            "absent.py",
            "def real",
            "source absent.py is a Python file, and this check reads Rust sources alone",
        ),
        (
            "../outside.py",
            "def real",
            "source ../outside.py is a Python file, and this check reads Rust sources alone",
        ),
        (
            "alias.py",
            "fn real",
            "source alias.py is a Python file, and this check reads Rust sources alone",
        ),
    ] {
        let found = resolve(&mut sources, &anchor(path, symbol), false, None, None);
        assert_eq!(
            found.expect("the refusal is no fault"),
            Some(Text::from(problem)),
            "{path}"
        );
    }
    assert_eq!(starts(&log), Vec::<String>::new());
    let ran = std::process::Command::new(&spy)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the stand-in starts under its second name");
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(starts(&log), ["python3"]);
}

/// A producer and a campaign anchor on a path that ends in `.py` each get the one sentence: for a
/// file the tree holds, for a path to no file, for an absolute path outside the root and for a name
/// that is `.py` alone, at the root and below a directory. The case plants no file at the last
/// four. A check that read the source ahead of its suffix would give the read's refusal for the
/// path to no file, and one that still parsed the file would find `def real` in `tool.py` and call
/// both of its anchors valid. A check that resolved the path ahead of judging its text would give
/// the absolute path the resolution's refusal, and one that asked for a last name longer than
/// `.py` would give it to both names that are `.py` alone.
#[test]
fn a_python_anchor_is_refused_for_a_producer_and_a_campaign_whether_or_not_its_file_exists() {
    let scratch = Scratch::new("sources");
    let root = scratch.0.join("root");
    fs::create_dir(&root).expect("the root is made");
    fs::write(root.join("tool.py"), "def real():\n    pass\n").expect("the source is written");
    assert!(!root.join("gone.py").exists());
    let mut sources = Sources::new(root.clone(), root, environ());
    let source = |kind: &str, path: &str| {
        let mut source = Object::new();
        source.insert("kind", Value::String(Text::from(kind)));
        if kind == "campaign" {
            source.insert("computation", Value::String(Text::from("reads the file")));
        }
        source.insert("path", Value::String(Text::from(path)));
        source.insert("symbol", Value::String(Text::from("def real")));
        Value::Object(source)
    };
    for (path, sentence) in [
        (
            "tool.py",
            "source tool.py is a Python file, and this check reads Rust sources alone",
        ),
        (
            "gone.py",
            "source gone.py is a Python file, and this check reads Rust sources alone",
        ),
        (
            "/outside/tool.py",
            "source /outside/tool.py is a Python file, and this check reads Rust sources alone",
        ),
        (
            ".py",
            "source .py is a Python file, and this check reads Rust sources alone",
        ),
        (
            "a/.py",
            "source a/.py is a Python file, and this check reads Rust sources alone",
        ),
    ] {
        for kind in ["producer", "campaign"] {
            let found = source_problem(&mut sources, &source(kind, path));
            assert_eq!(
                found.expect("the refusal is no fault"),
                Some(Text::from(sentence)),
                "{kind} {path}"
            );
        }
    }
}

/// A producer's call that gives the anchor's target, as the sizing worksheet's does, gets the one
/// sentence for a cited path that ends in `.py` though the target names a Rust source that declares
/// the symbol, and starts no lister. The tree holds no file at the cited path. A check that judged
/// a producer's anchor through its target first would read the Rust source and call the anchor
/// valid, as the same call is for the path `src/lib.rs`.
#[test]
fn a_producer_s_python_path_is_refused_ahead_of_the_target_its_caller_gives() {
    let (planted, mut sources) = given();
    let target = spelled(&planted.root.join("src/lib.rs"));
    assert!(!planted.root.join("src/lib.py").exists());
    let found = resolve(
        &mut sources,
        &anchor("src/lib.py", "pub fn real"),
        true,
        None,
        Some(&target),
    );
    assert_eq!(
        found.expect("the refusal is no fault"),
        Some(Text::from(
            "source src/lib.py is a Python file, and this check reads Rust sources alone"
        ))
    );
    assert_eq!(starts(&planted.stand_ins.rust_log), Vec::<String>::new());
    let found = resolve(
        &mut sources,
        &anchor("src/lib.rs", "pub fn real"),
        true,
        None,
        Some(&target),
    );
    assert_eq!(found.expect("the Rust path resolves"), None);
}

/// A path that ends in `.rs` and resolves through a link to a file whose name ends in `.py` gets
/// the Python file's sentence, which names the link as cited, for a target named `tool.py` and for
/// one named `.py` alone, and no lister starts. Each target holds a Rust declaration of the symbol.
/// The cited text ends in `.rs`, so the test of the cited path passes both links, and the test of
/// the resolved path's last name alone can give that sentence. A check that asked for a resolved
/// name longer than `.py` would call the target `.py` a source that is neither kind, a check with
/// no test of the resolved name would say so of both targets, and one that took the kind from the
/// cited path's ending would start the lister on the target's bytes and call the anchor valid.
#[test]
fn an_rs_link_to_a_file_named_for_python_is_refused_as_a_python_file() {
    let (planted, mut sources) = given();
    for (link, target, sentence) in [
        (
            "alias.rs",
            "tool.py",
            "source alias.rs is a Python file, and this check reads Rust sources alone",
        ),
        (
            "dot.rs",
            ".py",
            "source dot.rs is a Python file, and this check reads Rust sources alone",
        ),
    ] {
        fs::write(planted.root.join(target), "pub fn real() {}\n").expect("the target is written");
        symlink(target, planted.root.join(link)).expect("the link is made");
        for producer in [false, true] {
            let found = resolve(
                &mut sources,
                &anchor(link, "pub fn real"),
                producer,
                None,
                None,
            );
            assert_eq!(
                found.expect("the refusal is no fault"),
                Some(Text::from(sentence)),
                "{link} producer {producer}"
            );
        }
        assert_eq!(
            starts(&planted.stand_ins.rust_log),
            Vec::<String>::new(),
            "{link}"
        );
    }
}
