use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{
    Reader, Refusal, c_literals, include_defects, kernel_texts, loads, normpath, references,
    scope_files,
};
use crate::genmc::{WALK_DEPTH, package_sources, read_decoded};
use crate::json::{self, Text, Value};
use crate::paths::pure;
use crate::paths::tests::Scratch;
use crate::rust_tokens;

const STORAGE: &str = "crates/kestrike/src/storage/mod.rs";
const TREE: &str = "crates/kestrike/src/mod.rs";
pub(crate) const LIB: &str = "crates/kestrike/src/lib.rs";
pub(crate) const SPLICE: &str = "::core::include!(\"mod.rs\");\n";
const CREDIT: &str = "crates/kestrike/src/storage/credit.rs";
const STEPS: &str = "crates/kestrike/src/storage/credit_steps.rs";
const FILL: &str = "crates/kestrike/src/storage/fill.rs";
const PACKAGE: &str = "verification/genmc/packages/kernels";
const FILL_MODEL: &str = "storage::fill_model::two_owners_on_one_key_and_a_servicer";
pub(crate) const ROUTE_MODEL: &str =
    "net::client::route::route_model::a_read_racing_a_rebind_takes_one_binding_whole";
pub(crate) const CLIENT: &str = "crates/kestrike/src/net/client.rs";
const GRACE_MODEL: &str =
    "storage::grace_model::pinned_readers_never_observe_a_released_anchor_or_a_reused_slot";
const MACRO_TOKENS: &str =
    "a module declaration inside a macro's tokens, which the scope rule cannot read";

/// The model source of `test` through `read`, whose every path stands under this checkout.
pub(crate) fn module_source(test: &str, read: Reader<'_>) -> Option<String> {
    super::module_source(test, &top(), read).expect("no path leaves the checkout")
}

/// The model source's path and text for `test` through `read`, whose every path stands under this
/// checkout.
fn module_file(test: &str, read: Reader<'_>) -> Option<(String, String)> {
    super::module_file(test, &top(), read).expect("no path leaves the checkout")
}

/// The site of `failure` in the model source of `test` through `read`, whose every path stands under
/// this checkout.
pub(crate) fn loom_site(test: &str, failure: &str, read: Reader<'_>) -> Option<(String, usize)> {
    super::loom_site(test, failure, &top(), read).expect("no path leaves the checkout")
}

pub(crate) fn diagnostic_sites(text: &str) -> Vec<(String, usize)> {
    super::diagnostic_sites(text).expect("the text is Rust")
}

pub(crate) fn diagnostics(text: &str) -> Vec<String> {
    let sites = diagnostic_sites(text);
    sites.into_iter().map(|(content, _)| content).collect()
}

pub(crate) fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The path holders that [`super::surveyed`] lists under `tree`, the checkout root of the walk too.
fn path_holders(tree: &Path, read: Reader<'_>) -> io::Result<Vec<String>> {
    super::surveyed(tree, tree, read, 1).map(|survey| survey.holders)
}

pub(crate) fn committed(path: &str) -> String {
    read_decoded(&top(), path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .replace("\r\n", "\n")
}

/// The committed text of `path` with its one `old` replaced by `new`.
pub(crate) fn planted(path: &str, old: &str, new: &str) -> String {
    let text = committed(path);
    assert_eq!(text.matches(old).count(), 1, "{old:?} in {path}");
    text.replacen(old, new, 1)
}

/// The committed text of [`CLIENT`] with the one macro invocation among its items, `thread_local!`,
/// opened as an inline module.
pub(crate) fn client_without_invocation() -> Plant {
    text(planted(CLIENT, "thread_local! {", "mod planted {"))
}

/// A planted text, or a read the reader refuses.
#[derive(Clone)]
pub(crate) enum Plant {
    Text(String),
    Refused,
}

/// A reader that gives each plant by path and the committed file otherwise.
pub(crate) fn reader(plants: Vec<(&str, Plant)>) -> impl Fn(&str) -> io::Result<String> {
    let plants: BTreeMap<String, Plant> = plants
        .into_iter()
        .map(|(path, plant)| (path.to_owned(), plant))
        .collect();
    move |path: &str| match plants.get(path) {
        Some(Plant::Text(text)) => Ok(text.clone()),
        Some(Plant::Refused) => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        None => read_decoded(&top(), path),
    }
}

/// A model source row: its label, its plants, the test, and the model source's text.
type SourceRow<'r> = (&'r str, Vec<(&'r str, Plant)>, &'r str, Option<String>);

/// The bare files, the path attributes with their names, and the refusal sentences a reading adds.
type Added = (Vec<String>, Vec<(String, Vec<String>)>, Vec<String>);

pub(crate) fn text(plant: String) -> Plant {
    Plant::Text(plant)
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("the copy's directory is made");
    for entry in fs::read_dir(from).expect("the package lists") {
        let entry = entry.expect("the entry reads");
        if entry.file_name() == "target" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type().expect("the entry's type reads").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("the file copies");
        }
    }
}

/// A copy of the kernel package under a planted checkout root with one more source, `src/planted.rs`: `text`,
/// with `{up}` the path from the source to the root, or one that includes each of `extra` by `#[path]`.
pub(crate) fn planted_package(extra: &[&str], text: Option<&str>) -> Scratch {
    let scratch = Scratch::new("sources");
    let package = root_of(&scratch).join(PACKAGE);
    copy_tree(&top().join(PACKAGE), &package);
    let up = "../".repeat(Path::new(PACKAGE).join("src").iter().count());
    let source = text.map_or_else(
        || {
            extra
                .iter()
                .enumerate()
                .map(|(index, path)| format!("#[path = \"{{up}}{path}\"]\nmod m{index};\n"))
                .collect()
        },
        str::to_owned,
    );
    fs::write(package.join("src/planted.rs"), source.replace("{up}", &up))
        .expect("the planted source is written");
    scratch
}

/// The checkout root of a planted package: a directory of its own inside the scratch directory, so the
/// root's parent, where an include outside the checkout resolves, holds nothing else.
pub(crate) fn root_of(scratch: &Scratch) -> PathBuf {
    scratch.0.join("top")
}

pub(crate) fn package_of(scratch: &Scratch) -> PathBuf {
    root_of(scratch).join(PACKAGE)
}

fn messages(refusals: &[Refusal]) -> Vec<&str> {
    refusals.iter().map(Refusal::message).collect()
}

fn scope_messages(root: &Path, plants: Vec<(&str, Plant)>) -> Vec<String> {
    let read = reader(plants);
    let scope = scope_files(&root.join(PACKAGE), root, &read, &top(), &package_sources)
        .expect("the scope reads");
    messages(scope.refusals())
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// A test's model source follows a bare, a path and an inline declaration, a commented decoy loads
/// nothing, a path declaration moves the source, and no source stands for an undeclared module, a
/// dropped declaration, one inside an unexpanded macro, or one a parent declares twice. Each row is one
/// reading: its plants, the test, and the path whose committed or planted text is its model source.
#[test]
fn a_loom_model_source_follows_inline_and_path_declared_modules() {
    let readiness = "crates/kestrike/src/storage/readiness.rs";
    let authority = "storage::readiness::authority_model::withdrawal_and_serving_publication_preserve_both_word_fields";
    let live = "crates/kestrike/src/storage/fill_model_v2.rs";
    let stale = "crates/kestrike/src/storage/fill_model_stale.rs";
    let stale_live =
        "#[cfg(all(test, loom))]\n#[path = \"fill_model_stale.rs\"]\nmod stale_model;\n";
    let decoyed = format!(
        "/*\n#[path = \"decoy.rs\"]\nmod authority_model;\n*/\n{}",
        committed(readiness)
    );
    let moved = planted(
        STORAGE,
        "\nmod fill_model;\n",
        "\n#[path = \"fill_model_v2.rs\"]\nmod fill_model;\n",
    );
    let in_macro = format!(
        "macro_rules! decoy {{\n    () => {{\n#[path = \"fill_model_stale.rs\"]\nmod fill_model;\n    }};\n}}\n{}{stale_live}",
        committed(STORAGE)
    );
    let in_comment = format!(
        "/*\n#[path = \"fill_model_stale.rs\"]\nmod fill_model;\n*/\n{}{stale_live}",
        committed(STORAGE)
    );
    let twice = planted(
        STORAGE,
        "#[cfg(all(test, loom))]\nmod fill_model;",
        "#[cfg(all(test, loom, any()))]\n#[path = \"fill_model_stale.rs\"]\nmod fill_model;\n#[cfg(all(test, loom))]\nmod fill_model;",
    );
    let beside = format!(
        "#[cfg(any())]\n#[path = \"authority_model_stale.rs\"]\nmod authority_model;\n{}",
        committed(readiness)
    );
    let stale_model = || (stale, text("// A stale model.\n".to_owned()));
    let rows: Vec<SourceRow<'_>> = vec![
        (
            "an inline module",
            vec![],
            authority,
            Some(committed(readiness)),
        ),
        (
            "a path declaration below a macro invocation among a module file's items",
            vec![],
            ROUTE_MODEL,
            None,
        ),
        (
            "a path declaration",
            vec![(CLIENT, client_without_invocation())],
            ROUTE_MODEL,
            Some(committed("crates/kestrike/src/net/client/route_model.rs")),
        ),
        (
            "a bare declaration",
            vec![],
            FILL_MODEL,
            Some(committed("crates/kestrike/src/storage/fill_model.rs")),
        ),
        ("an undeclared module", vec![], "undeclared::a_test", None),
        (
            "a commented decoy",
            vec![(readiness, text(decoyed.clone()))],
            authority,
            Some(decoyed),
        ),
        (
            "a moved module",
            vec![
                (STORAGE, text(moved)),
                (live, text("// The live model.\n".to_owned())),
            ],
            FILL_MODEL,
            Some("// The live model.\n".to_owned()),
        ),
        (
            "a dropped declaration",
            vec![(STORAGE, text(planted(STORAGE, "\nmod fill_model;\n", "\n")))],
            FILL_MODEL,
            None,
        ),
        (
            "a path declaration among a macro's tokens",
            vec![(STORAGE, text(in_macro.clone())), stale_model()],
            FILL_MODEL,
            Some(committed("crates/kestrike/src/storage/fill_model.rs")),
        ),
        (
            "a path declaration among the tokens of a macro invoked as an item",
            vec![
                (STORAGE, text(format!("{in_macro}decoy!();\n"))),
                stale_model(),
            ],
            FILL_MODEL,
            None,
        ),
        (
            "a path declaration in a comment",
            vec![(STORAGE, text(in_comment)), stale_model()],
            FILL_MODEL,
            Some(committed("crates/kestrike/src/storage/fill_model.rs")),
        ),
        (
            "a declaration in an unexpanded macro",
            vec![(
                STORAGE,
                text(planted(
                    STORAGE,
                    "\nmod fill_model;\n",
                    "\nmacro_rules! decoy {\n    () => {\n        mod fill_model;\n    };\n}\n",
                )),
            )],
            FILL_MODEL,
            None,
        ),
        (
            "a module declared twice",
            vec![(STORAGE, text(twice)), stale_model()],
            FILL_MODEL,
            None,
        ),
        (
            "a path declaration beside an inline module",
            vec![
                (readiness, text(beside)),
                (
                    "crates/kestrike/src/storage/authority_model_stale.rs",
                    text("// A stale model.\n".to_owned()),
                ),
            ],
            authority,
            None,
        ),
    ];
    for (label, plants, test, expected) in rows {
        let read = reader(plants);
        assert_eq!(module_source(test, &read), expected, "{label}");
    }
}

/// A `check!` message is a `c"..."` literal that is the call's last argument: the same literal in a
/// comment, outside a `check!` call or in its condition is none, and a plain string beside it leaves it
/// one.
#[test]
fn a_genmc_failure_spelled_c_only_in_a_comment_is_refused() {
    let literal = "c\"a follower's record was freed or reissued under it\"";
    let plain = &literal[1..];
    let call = format!("check!(false, {literal})");
    let kernel = committed(&format!("{PACKAGE}/src/join_kernel.rs"));
    assert_eq!(kernel.matches(&call).count(), 1);
    let rows = [
        (
            "a comment",
            format!("check!(false, {plain} /* {literal} */)"),
            0,
        ),
        (
            "the literal outside check!",
            format!("check!(false, {plain}); let _stale = ({literal})"),
            0,
        ),
        (
            "the literal in the condition",
            format!("check!({literal}.is_empty(), c\"another message\")"),
            0,
        ),
        (
            "a plain duplicate beside it",
            format!("check!(false, {literal}); let _plain = ({plain})"),
            1,
        ),
    ];
    for (label, new, count) in rows {
        let found = c_literals(&kernel.replacen(&call, &new, 1))
            .iter()
            .filter(|message| *message == "a follower's record was freed or reissued under it")
            .count();
        assert_eq!(found, count, "{label}");
    }
}

/// A word edge stands beside a word character of any script: a name a word character extends is no
/// `check!` and no assertion, and a `c` prefix a word character precedes is no C string. Each row is a
/// text and the messages and the (content, line) sites it gives.
#[test]
fn a_word_character_outside_ascii_bounds_each_name() {
    let checks = "check!(false, c\"one\");\ncheck!(x, c\"two\" , );\n\u{e9}check!(x, c\"three\");\n \
                  check!(\u{e9}, xc\"four\");\ncheck!(x, \u{b2}c\"five\");\n";
    assert_eq!(c_literals(checks), ["one", "two"]);
    let asserts = "assert!(x, \"a\");\n\u{e9}assert!(x, \"f\");\n\nmy_assert!(x, \"e\");\n\
                   x . \n expect (\"d\");\n";
    assert_eq!(
        diagnostic_sites(asserts),
        [("a".to_owned(), 1), ("d".to_owned(), 6)]
    );
    let stray = "\u{b2}panic!(\"g\");\n";
    let refused = super::diagnostic_sites(stray);
    assert_eq!(
        refused.as_ref().err().map(|refusal| refusal.line()),
        Some(1)
    );
    assert_eq!(refused.err(), rust_tokens::read(stray).err());
}

/// An `include!` call, spelled whole or through a renamed import, is refused by the planted source's line.
#[test]
fn an_include_macro_in_a_package_source_is_refused() {
    for source in [
        "include!(\"{up}crates/kestrike/src/storage/slot.rs\");\n",
        "use std::include as inc;\ninc!(\"{up}crates/kestrike/src/storage/slot.rs\");\n",
    ] {
        let scratch = planted_package(&[], Some(source));
        let package = package_of(&scratch);
        let kernels = kernel_texts(&package, &root_of(&scratch)).expect("the package reads");
        let defects = include_defects(&package, &kernels).expect("the includes resolve");
        assert_eq!(
            messages(&defects),
            [
                "kernels/src/planted.rs:1: an include! macro, whose source the scope rule does not read"
            ],
            "{source}"
        );
    }
}

/// A path attribute the include scanner misses, a scanner match outside live code, an escaped include
/// path and an include that is no Rust source of the package are each refused by line.
#[test]
fn a_path_attribute_the_include_scanner_misses_is_refused() {
    let slot = "{up}crates/kestrike/src/storage/slot.rs";
    let missed = "kernels/src/planted.rs:1: a path attribute the include scanner misses";
    let rows: [(&str, String, Vec<String>); 5] = [
        ("a raw string", format!("#[path = r\"{slot}\"]\nmod m0;\n"), vec![missed.to_owned()]),
        ("other spacing", format!("#[path  =  \"{slot}\"]\nmod m0;\n"), vec![missed.to_owned()]),
        ("a conditional attribute", format!("#[cfg_attr(kernel = \"x\", path = \"{slot}\")]\nmod m0;\n"), vec![missed.to_owned()]),
        (
            "a commented include beside a missed one",
            format!("/*\n#[path = \"{{up}}{CREDIT}\"]\n*/\n#[path = r\"{slot}\"]\nmod m0;\n"),
            vec![
                "kernels/src/planted.rs:4: a path attribute the include scanner misses".to_owned(),
                "kernels/src/planted.rs:2: the include scanner reads a path attribute outside live code".to_owned(),
            ],
        ),
        (
            "an escaped include",
            "#[path = \"{up}crates/kestrike/src/storage/sl\\x6ft.rs\"]\nmod m0;\n".to_owned(),
            vec!["kernels/src/planted.rs:1: the include path '../../../../../crates/kestrike/src/storage/sl\\\\x6ft.rs' holds an escape".to_owned()],
        ),
    ];
    for (label, source, expected) in rows {
        let scratch = planted_package(&[], Some(&source));
        let package = package_of(&scratch);
        let kernels = kernel_texts(&package, &root_of(&scratch)).expect("the package reads");
        let defects = include_defects(&package, &kernels).expect("the includes resolve");
        assert_eq!(messages(&defects), expected, "{label}");
    }
    let scratch = planted_package(&[], Some("#[path = \"extra.inc\"]\nmod extra;\n"));
    let package = package_of(&scratch);
    fs::write(
        package.join("src/extra.inc"),
        "#[path = \"../../../../../../crates/kestrike/src/storage/slot.rs\"]\nmod m0;\n",
    )
    .expect("the include is written");
    let kernels = kernel_texts(&package, &root_of(&scratch)).expect("the package reads");
    let defects = include_defects(&package, &kernels).expect("the includes resolve");
    assert_eq!(
        messages(&defects),
        [
            "kernels/src/planted.rs:1: the include 'extra.inc' is no Rust source of the package the scan reads"
        ]
    );
}

/// A `mod` keyword or a path attribute among a macro's tokens is refused on the macro's line, whether
/// the macro is a definition or an invocation; a macro that declares no module is no refusal. Each row
/// appends a text to the module file, the moved one where it redirects `fill`, and names the line of the
/// refusal after the file's own lines.
#[test]
fn a_module_declaration_inside_a_macro_is_refused() {
    let moved = planted(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    let base = committed(STORAGE);
    let rows: [(&str, &str, &str, usize); 12] = [
        (
            "an unexpanded definition beside a redirected module",
            &moved,
            "macro_rules! decoy {\n    () => {\n        mod fill;\n    };\n}\n",
            1,
        ),
        (
            "a definition in parentheses",
            &moved,
            "macro_rules! decoy (\n    () => {\n        mod fill;\n    };\n);\n",
            1,
        ),
        (
            "a definition named by a raw identifier",
            &moved,
            "macro_rules! r#decoy {\n    () => {\n        mod fill;\n    };\n}\n",
            1,
        ),
        (
            "a definition with a spaced bang",
            &moved,
            "macro_rules ! decoy {\n    () => {\n        mod fill;\n    };\n}\n",
            1,
        ),
        (
            "an invocation that drops its tokens",
            &moved,
            "ignore! {\n    mod fill;\n}\n",
            1,
        ),
        (
            "an invocation in parentheses",
            &moved,
            "const _DECOY: &str = stringify!(mod fill;);\n",
            1,
        ),
        (
            "an invoked definition beside a test-only declaration",
            &base,
            "macro_rules! live {\n    () => {\n        #[cfg(not(test))]\n        mod credit_steps;\n    };\n}\nlive!();\n",
            1,
        ),
        (
            "a path attribute in a definition",
            &base,
            "macro_rules! live {\n    () => {\n        #[path = \"credit_steps.rs\"]\n        mod steps_live;\n    };\n}\nlive!();\n",
            1,
        ),
        (
            "a module named by a fragment",
            &base,
            "macro_rules! declare {\n    ($name:ident) => {\n        mod $name;\n    };\n}\ndeclare!(credit_steps);\n",
            1,
        ),
        (
            "a module whose `;` the macro supplies",
            &base,
            "#[cfg(not(all(test, loom)))]\ndeclare!(mod credit_steps);\n",
            2,
        ),
        (
            "a module a macro declares from an inline block",
            &base,
            "macro_rules! child {\n    ($kw:tt $name:ident $body:tt) => {\n        $kw $name;\n    };\n}\nchild!(mod credit_steps {});\n",
            6,
        ),
        (
            "an inline module in a definition",
            &base,
            "macro_rules! plain {\n    () => {\n        mod inner {}\n    };\n}\nplain!();\n",
            1,
        ),
    ];
    for (label, file, appended, offset) in rows {
        let source = format!("{file}{appended}");
        let declared = loads(
            &top(),
            STORAGE,
            "crates/kestrike/src/storage",
            &source,
            false,
        );
        let line = file.matches('\n').count() + offset;
        let expected = format!("{STORAGE}:{line}: {MACRO_TOKENS}");
        assert_eq!(messages(&declared.refusals), [expected.as_str()], "{label}");
    }
    let plain = format!(
        "{base}macro_rules! plain {{\n    () => {{\n        fn helper() {{}}\n    }};\n}}\nplain!();\n"
    );
    assert_eq!(
        loads(
            &top(),
            STORAGE,
            "crates/kestrike/src/storage",
            &plain,
            false
        )
        .refusals,
        []
    );
}

/// The files the reading of `appended` after the committed module file adds to its bare declarations,
/// and the path attributes it adds.
fn added(root: &Path, file: &str, appended: &str) -> Added {
    let child = "crates/kestrike/src/storage";
    let base = loads(root, STORAGE, child, file, false);
    let source = format!("{file}{appended}");
    let declared = loads(root, STORAGE, child, &source, false);
    let bare = declared.bare.difference(&base.bare).cloned().collect();
    let attributed = declared
        .attributed
        .iter()
        .filter(|(path, names)| base.attributed.get(*path) != Some(*names))
        .map(|(path, names)| (path.clone(), names.iter().cloned().collect()))
        .collect();
    let refusals = messages(&declared.refusals)
        .into_iter()
        .map(str::to_owned)
        .collect();
    (bare, attributed, refusals)
}

/// A declaration inside an inline module loads from that module's directory, a bare one and a path
/// attribute alike, and a path attribute may climb out of it. A path attribute that traverses a
/// missing directory declares nothing.
#[test]
fn a_declaration_in_an_inline_module_loads_from_that_modules_directory() {
    let (_scratch, root, crate_dir) = scratch_crate("sources-inline-climb");
    fs::create_dir_all(crate_dir.join("storage/nested/deeper")).expect("the directories are made");
    let moved = planted(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    let base = committed(STORAGE);
    let storage = |rest: &str| format!("crates/kestrike/src/storage/{rest}");
    let rows: [(&str, &str, &str, Added); 5] = [
        (
            "a bare declaration in an inline module",
            &moved,
            "mod inner {\n    mod fill;\n}\n",
            (
                vec![storage("inner/fill.rs"), storage("inner/fill/mod.rs")],
                vec![],
                vec![],
            ),
        ),
        (
            "a nested declaration",
            &base,
            "mod nested {\n    mod credit_steps;\n}\n",
            (
                vec![
                    storage("nested/credit_steps.rs"),
                    storage("nested/credit_steps/mod.rs"),
                ],
                vec![],
                vec![],
            ),
        ),
        (
            "a nested path attribute",
            &base,
            "mod nested {\n    #[path = \"credit_steps.rs\"]\n    mod steps;\n}\n",
            (
                vec![],
                vec![(
                    storage("nested/credit_steps.rs"),
                    vec!["nested::steps".to_owned()],
                )],
                vec![],
            ),
        ),
        (
            "a path attribute that climbs",
            &base,
            "mod nested {\n    mod deeper {\n        #[path = \"../../credit_steps.rs\"]\n        mod steps;\n    }\n}\n",
            (
                vec![],
                vec![(STEPS.to_owned(), vec!["nested::deeper::steps".to_owned()])],
                vec![],
            ),
        ),
        (
            "a path attribute that climbs out of directories the checkout lacks",
            &base,
            "mod absent {\n    mod deeper {\n        #[path = \"../../credit_steps.rs\"]\n        mod steps;\n    }\n}\n",
            (vec![], vec![], vec![]),
        ),
    ];
    for (label, file, appended, expected) in rows {
        assert_eq!(added(&root, file, appended), expected, "{label}");
    }
}

/// A module named by a raw identifier loads its file by the name without `r#`, as a bare declaration,
/// a path attribute and an inline module; among a macro's tokens it is refused.
#[test]
fn a_module_declared_by_a_raw_identifier_loads_its_file() {
    let (_scratch, root, crate_dir) = scratch_crate("sources-raw-identifier");
    fs::create_dir_all(crate_dir.join("storage/storage")).expect("the directories are made");
    let base = committed(STORAGE);
    let line = base.matches('\n').count() + 1;
    let rows: [(&str, &str, Added); 4] = [
        (
            "a path attribute",
            "#[cfg(not(test))]\n#[path = \"credit_steps.rs\"]\nmod r#steps;\n",
            (
                vec![],
                vec![(STEPS.to_owned(), vec!["steps".to_owned()])],
                vec![],
            ),
        ),
        (
            "an inline module",
            "#[cfg(not(test))]\nmod r#storage {\n    #[path = \"../credit_steps.rs\"]\n    mod steps;\n}\n",
            (
                vec![],
                vec![(STEPS.to_owned(), vec!["storage::steps".to_owned()])],
                vec![],
            ),
        ),
        (
            "a declaration",
            "#[cfg(not(test))]\nmod r#planted_steps;\n",
            (
                vec![
                    "crates/kestrike/src/storage/planted_steps.rs".to_owned(),
                    "crates/kestrike/src/storage/planted_steps/mod.rs".to_owned(),
                ],
                vec![],
                vec![],
            ),
        ),
        (
            "a declaration among a macro's tokens",
            "ignore! {\n    mod r#credit_steps;\n}\n",
            (
                vec![],
                vec![],
                vec![format!("{STORAGE}:{line}: {MACRO_TOKENS}")],
            ),
        ),
    ];
    for (label, appended, expected) in rows {
        assert_eq!(added(&root, &base, appended), expected, "{label}");
    }
    let live = format!("{base}#[cfg(not(test))]\nmod r#credit_steps;\n");
    let read = reader(vec![(STORAGE, text(live))]);
    let scope = scope_files(
        &top().join(PACKAGE),
        &top(),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert!(scope.included().iter().any(|path| path == STEPS));
    let raw = planted(STORAGE, "\nmod fill;\n", "\nmod r#fill;\n");
    let child = "crates/kestrike/src/storage";
    assert_eq!(
        loads(&top(), STORAGE, child, &raw, false),
        loads(&top(), STORAGE, child, &base, false)
    );
}

/// A directory module stands as its parent's declaration does: production under a live one, excluded
/// under a test-only one.
#[test]
fn a_directory_module_is_classified_by_its_parent() {
    let include = "crates/kestrike/src/storage/planted/mod.rs";
    let scratch = planted_package(&[include], None);
    let rows = [
        (
            "a live declaration",
            "\nmod slot;\nmod planted;\n",
            (true, false),
        ),
        (
            "a test-only declaration",
            "\nmod slot;\n#[cfg(test)]\nmod planted;\n",
            (false, true),
        ),
    ];
    for (label, declaration, expected) in rows {
        let read = reader(vec![(
            STORAGE,
            text(planted(STORAGE, "\nmod slot;\n", declaration)),
        )]);
        let scope = scope_files(
            &package_of(&scratch),
            &root_of(&scratch),
            &read,
            &top(),
            &package_sources,
        )
        .expect("the scope reads");
        let standing = (
            scope.included().iter().any(|path| path == include),
            scope.excluded().iter().any(|path| path == include),
        );
        assert_eq!(standing, expected, "{label}");
    }
}

/// A file that only a path attribute in another directory's source declares is refused.
#[test]
fn a_file_declared_only_from_another_directory_is_refused() {
    let holder = "crates/kestrike/src/failover/reconcile_tests.rs";
    let moved = planted(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    let decoyed = format!(
        "{}\n#[path = \"../storage/fill.rs\"]\nmod decoy;\n",
        committed(holder)
    );
    let found = scope_messages(
        &top(),
        vec![(STORAGE, text(moved)), (holder, text(decoyed))],
    );
    let expected = format!(
        "{FILL} is declared only by a path attribute outside its module files and the crate root, in a \
         file whose place in the crate the scope rule does not read"
    );
    assert!(found.contains(&expected), "{found:?}");
}

/// An include that no module file declares is refused with the module files searched: its directory's
/// `mod.rs` and sibling first, then the files the crate's path attributes name there. A module file
/// that would declare it and cannot be read is refused with the reader's error.
#[test]
fn an_include_no_module_file_declares_is_refused() {
    let include = "crates/kestrike/src/storage/undeclared.rs";
    let scratch = planted_package(&[include], None);
    let found = scope_messages(&root_of(&scratch), vec![]);
    let head = format!(
        "the kernel package includes {include} and no module file declares it through declarations \
         that reach the crate root; searched ['{STORAGE}', 'crates/kestrike/src/storage.rs', "
    );
    let undeclared: Vec<&String> = found
        .iter()
        .filter(|message| message.starts_with(&head))
        .collect();
    assert_eq!(undeclared.len(), 1, "{found:?}");
    assert!(undeclared[0].ends_with("] and the crate's path attributes"));
    let refused = scope_messages(&root_of(&scratch), vec![(STORAGE, Plant::Refused)]);
    let expected = format!(
        "{STORAGE} cannot be read to classify {include}: {}",
        io::Error::from(io::ErrorKind::PermissionDenied)
    );
    assert!(refused.contains(&expected), "{refused:?}");
    let prefix = format!("{STORAGE} cannot be read to classify ");
    assert!(
        refused.iter().all(|message| message.starts_with(&prefix)),
        "{refused:?}"
    );
    let extra = "crates/kestrike/src/storage/extra.rs";
    let scratch = planted_package(&[extra], None);
    let elsewhere = format!(
        "{}\n#[cfg(test)]\n#[path = \"tests/extra.rs\"]\nmod extra;\n",
        committed(STORAGE)
    );
    let found = scope_messages(&root_of(&scratch), vec![(STORAGE, text(elsewhere))]);
    let head = format!("the kernel package includes {extra} and no module file declares it");
    assert_eq!(
        found
            .iter()
            .filter(|message| message.starts_with(&head))
            .count(),
        1,
        "{found:?}"
    );
    let scratch = planted_package(&["undeclared.rs"], None);
    let found = scope_messages(&root_of(&scratch), vec![]);
    let head = "the kernel package includes undeclared.rs and no module file declares it";
    assert_eq!(
        found
            .iter()
            .filter(|message| message.starts_with(head))
            .count(),
        1,
        "{found:?}"
    );
}

/// An include that resolves outside the checkout is refused by its resolved path.
#[test]
fn an_include_outside_the_repository_is_refused() {
    let scratch = planted_package(&["../outside.rs"], None);
    let found = scope_messages(&root_of(&scratch), vec![]);
    let outside = scratch.0.join("outside.rs");
    let expected = format!(
        "the kernel package includes {}, outside the repository",
        outside.display()
    );
    assert_eq!(found, [expected]);
    let read = reader(vec![]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert_eq!(
        scope
            .refusals()
            .iter()
            .map(Refusal::name)
            .collect::<Vec<_>>(),
        ["scope file"]
    );
}

/// The committed obligation records, with one loom control also listed under its record's tests.
fn records_with_control_tested(control: &str) -> Value {
    let mut records =
        json::parse(&committed("verification/obligations.json")).expect("the records parse");
    let Value::Object(object) = &mut records else {
        panic!("the records are an object");
    };
    let Some(Value::Array(list)) = object.get_mut("records") else {
        panic!("the records hold a list");
    };
    let record = list
        .iter_mut()
        .find_map(|record| match record {
            Value::Object(record) => {
                let controls = match record.get("controls") {
                    Some(Value::Array(controls)) => controls.clone(),
                    _ => Vec::new(),
                };
                controls
                    .iter()
                    .any(|entry| matches!(entry, Value::Object(entry) if entry.get("test") == Some(&Value::String(Text::from(control)))))
                    .then_some(record)
            }
            _ => None,
        })
        .expect("a loom record lists the control");
    let Some(Value::Array(tests)) = record.get_mut("tests") else {
        panic!("the record lists its tests");
    };
    tests.push(Value::String(Text::from(control)));
    records
}

/// A loom control that its record also lists under `tests` is no positive loom test and stays a twin.
#[test]
fn a_control_also_listed_under_tests_is_no_positive_test() {
    let control =
        "storage::fill_model::negative_control_a_relaxed_departure_loses_the_owners_last_write";
    let declared = json::parse(&committed("verification/genmc/expected.json"))
        .expect("the declaration parses");
    let litmus =
        json::parse(&committed("verification/rc11/expected.json")).expect("the litmus list parses");
    let found = references(
        &declared,
        &litmus,
        &records_with_control_tested(control),
        &top(),
    )
    .expect("the references read");
    let name = Text::from(control);
    let standing = (
        found
            .positive("loom")
            .expect("loom has positive tests")
            .contains(&name),
        found.twins("loom").expect("loom has twins").contains(&name),
    );
    assert_eq!(standing, (false, true));
}

/// A declaration whose members have another shape reads no references.
#[test]
fn a_record_list_of_another_shape_reads_no_references() {
    let declared = json::parse(&committed("verification/genmc/expected.json"))
        .expect("the declaration parses");
    let litmus =
        json::parse(&committed("verification/rc11/expected.json")).expect("the litmus list parses");
    let records = json::parse("{\"records\": [\"loom\"]}").expect("the plant parses");
    assert!(matches!(
        references(&declared, &litmus, &records, &top()),
        Err(super::ReferenceError::Shape(_))
    ));
}

/// A declaration in a comment or a string declares nothing: the credit steps, which only a test-only
/// declaration loads, stay excluded and nothing is refused.
#[test]
fn a_commented_declaration_declares_nothing() {
    let source = planted(
        STORAGE,
        "\nmod credit;\n",
        "\n// mod credit_steps;\n// #[path = \"credit_steps.rs\"]\nconst _DECLARED: &str = \"mod credit_steps;\";\nmod credit;\n",
    );
    let read = reader(vec![(STORAGE, text(source))]);
    let scope = scope_files(
        &top().join(PACKAGE),
        &top(),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert_eq!(
        (scope.excluded(), scope.refusals()),
        (&[STEPS.to_owned()][..], &[][..])
    );
}

/// The grace model's message literals hold `anchor released twice` in two assertions, so no one
/// assertion names a failure that holds it.
#[test]
fn a_loom_failure_two_message_literals_hold_is_refused() {
    let model = committed("crates/kestrike/src/storage/grace_model.rs");
    let holding = diagnostics(&model)
        .iter()
        .filter(|content| *content == "protection violated: anchor released twice")
        .count();
    assert_eq!(holding, 2);
    let read = reader(vec![]);
    assert_eq!(loom_site(GRACE_MODEL, "anchor released twice", &read), None);
}

/// A planted assertion whose message extends another's makes two message literals hold the shorter
/// text, so only the longer names one assertion.
#[test]
fn a_loom_failure_another_message_literal_extends_is_refused() {
    let model = "crates/kestrike/src/storage/grace_model.rs";
    let anchor = "\"protection violated: anchor released under a pinned reader\"";
    let extended = planted(
        model,
        anchor,
        &format!(
            "{anchor});\n        assert!(false, \"protection violated: anchor released under a pinned reader twice\""
        ),
    );
    let holding = diagnostics(&extended)
        .iter()
        .filter(|content| content.contains("anchor released under a pinned reader"))
        .count();
    assert_eq!(holding, 2);
    let read = reader(vec![(model, text(extended))]);
    let site = |failure: &str| loom_site(GRACE_MODEL, failure, &read).is_some();
    assert_eq!(
        (
            site("anchor released under a pinned reader"),
            site("anchor released under a pinned reader twice")
        ),
        (false, true)
    );
}

/// A macro fragment leaves the assertion arguments unsplit, so each string literal directly in the
/// assertion group or in the body of a repetition there is a candidate of `message_literals`. When
/// both a candidate and a parsed message contain the failure text, `loom_site` returns `None`. When
/// only the parsed message contains the failure text, `loom_site` returns that assertion's site.
#[test]
fn a_loom_failure_an_unsplit_assertion_also_holds_is_refused() {
    let model = "crates/kestrike/src/storage/grace_model.rs";
    let anchor = "\"protection violated: anchor released under a pinned reader\"";
    let site = |literal: &str| {
        let extended = planted(
            model,
            anchor,
            &format!("{anchor});\n        assert!(true $( && $b, \"{literal}\")?"),
        );
        let (_, candidates) = super::message_literals(&extended).expect("the text is Rust");
        assert_eq!(candidates, [literal.to_owned()]);
        let read = reader(vec![(model, text(extended))]);
        loom_site(GRACE_MODEL, "anchor released under a pinned reader", &read)
    };
    let source = committed(model);
    let lines: Vec<&str> = source.lines().collect();
    let held = lines
        .iter()
        .position(|line| line.contains(anchor))
        .expect("the model holds the anchor");
    let assertion = lines[..held]
        .iter()
        .rposition(|line| line.contains("assert!("))
        .expect("the anchor's assertion");
    assert_eq!(
        (
            site("protection violated: anchor released under a pinned reader"),
            site("another text")
        ),
        (None, Some((model.to_owned(), assertion + 1)))
    );
}

/// A `should_panic` attribute's `expected` text is no message literal, nor is a plain string outside
/// any message: the scan model holds `torn copy of B` only in an attribute and `"A"` only as a value.
/// The fill model's departure message stays the message literal of one assertion with its attributes
/// replaced by a bare `#[should_panic]`, and its site is the line of the assertion's name.
#[test]
fn a_loom_failure_only_an_attribute_holds_is_refused() {
    let scan = committed("crates/kestrike/src/index/scan_model.rs");
    assert!(scan.contains("#[should_panic(expected = \"torn copy of B\")]"));
    assert!(
        !diagnostics(&scan)
            .iter()
            .any(|content| content.contains("torn copy of B") || content == "A")
    );
    let failure = "a departed record whose owner had not ended";
    let model = "crates/kestrike/src/storage/fill_model.rs";
    let attribute = format!("#[should_panic(expected = \"{failure}\")]");
    let source = committed(model);
    assert!(source.contains(&attribute));
    let literal = source
        .lines()
        .position(|line| line.contains(&format!("\"protection violated: {failure}\"")))
        .expect("the model asserts the departure");
    let named = source
        .lines()
        .take(literal + 1)
        .enumerate()
        .filter(|(_, line)| line.contains("assert!("))
        .map(|(at, _)| at + 1)
        .last();
    let read = reader(vec![(
        model,
        text(source.replace(&attribute, "#[should_panic]")),
    )]);
    assert_eq!(
        loom_site(FILL_MODEL, failure, &read),
        named.map(|line| (model.to_owned(), line))
    );
}

#[test]
fn a_message_is_counted_once_across_lines_and_behind_each_sampled_gap() {
    let source = "assert!(\n    cond,\n    \"far from its macro name\" \n);\n\
                  assert!(c, \"\u{fc}n\u{ef}code\", \"k\");\n";
    let found: Vec<usize> = diagnostic_sites(source)
        .into_iter()
        .map(|(_, line)| line)
        .collect();
    assert_eq!(found, [1, 5]);
    let rows = [
        (
            "a comment of 24 code points",
            format!("assert!/*{}*/(x, \"m\");\n", "\u{fc}".repeat(20)),
            1,
        ),
        (
            "33 spaces",
            format!("assert!{}(x, \"n\");\n", " ".repeat(33)),
            1,
        ),
        (
            "34 spaces",
            format!("assert!{}(x, \"o\");\n", " ".repeat(34)),
            1,
        ),
    ];
    for (label, source, count) in rows {
        assert_eq!(diagnostic_sites(&source).len(), count, "{label}");
    }
}

/// A directory named like a source is no kernel text, and neither is a source under build state.
#[test]
fn a_directory_named_like_a_source_is_skipped() {
    let scratch = planted_package(&[], Some(""));
    let package = package_of(&scratch);
    fs::create_dir(package.join("src/spare.rs")).expect("the directory is made");
    fs::create_dir_all(package.join("target/debug")).expect("the build directory is made");
    fs::write(package.join("target/debug/built.rs"), "").expect("the build output is written");
    let names: Vec<String> = kernel_texts(&package, &root_of(&scratch))
        .expect("the package reads")
        .into_keys()
        .collect();
    let mut expected: Vec<String> = kernel_texts(&top().join(PACKAGE), &top())
        .expect("the committed package reads")
        .into_keys()
        .collect();
    expected.push("src/planted.rs".to_owned());
    expected.sort();
    assert_eq!(names, expected);
}

/// A link that loops and that no include names is passed over like a directory named like a source;
/// an include that resolves to it is the loop error of the include's resolution.
#[test]
fn a_symlink_loop_in_the_kernel_package_is_never_accepted() {
    let scratch = planted_package(&[], Some("#[path = \"loop.rs\"]\nmod looped;\n"));
    let package = package_of(&scratch);
    symlink("loop.rs", package.join("src/loop.rs")).expect("the loop is made");
    let kernels = kernel_texts(&package, &root_of(&scratch)).expect("the package reads");
    assert!(!kernels.contains_key("src/loop.rs"));
    let error = include_defects(&package, &kernels).expect_err("the include's lookup loops");
    assert!(
        error.to_string().starts_with("symlink loop from "),
        "{error}"
    );
}

/// A model support file and the credit steps the package includes stand as excluded, since only
/// test-only items declare them, and nothing is refused.
#[test]
fn a_model_support_file_the_package_includes_is_excluded() {
    let scratch = planted_package(
        &["crates/kestrike/src/storage/credit_model.rs", CREDIT],
        None,
    );
    let read = reader(vec![]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert_eq!(
        (scope.excluded(), scope.refusals()),
        (
            &[
                "crates/kestrike/src/storage/credit_model.rs".to_owned(),
                STEPS.to_owned()
            ][..],
            &[][..]
        )
    );
}

/// The kernel texts a run judges its GenMC cases with are the committed package's own `.rs` files a
/// case build compiles, each with its file's text.
#[test]
fn each_kernel_text_is_its_committed_file() {
    let package = top().join(PACKAGE);
    let kernels = kernel_texts(&package, &top()).expect("the committed package reads");
    let mut compiled: Vec<String> = crate::genmc::package_sources(&package, &top())
        .expect("the package's sources list")
        .iter()
        .filter_map(|path| path.strip_prefix(&package).ok())
        .filter_map(Path::to_str)
        .filter(|path| path.ends_with(".rs"))
        .map(str::to_owned)
        .collect();
    compiled.sort();
    assert_eq!(kernels.keys().cloned().collect::<Vec<_>>(), compiled);
    for (path, source) in &kernels {
        assert_eq!(source, &committed(&format!("{PACKAGE}/{path}")), "{path}");
    }
}

/// The GenMC failures of the catalog's `kill` and `unrun` entries with each case's name.
fn cataloged_genmc_failures() -> Vec<(String, String)> {
    let catalog = json::parse(&committed("verification/orderings/expected.json"))
        .expect("the catalog parses");
    let field = |value: &Value, key: &str| match value {
        Value::Object(object) => object.get(key).cloned(),
        _ => None,
    };
    let Some(Value::Array(rows)) = field(&catalog, "rows") else {
        panic!("the catalog holds rows");
    };
    let mut found = Vec::new();
    for row in &rows {
        let entries = match (
            field(row, "kill"),
            field(row, "unrun").and_then(|unrun| field(&unrun, "needs")),
        ) {
            (Some(Value::Array(kill)), _) => kill,
            (_, Some(Value::Array(needs))) => needs,
            _ => continue,
        };
        for entry in &entries {
            let (
                Some(Value::String(lane)),
                Some(Value::String(failure)),
                Some(Value::Array(tests)),
            ) = (
                field(entry, "lane"),
                field(entry, "failure"),
                field(entry, "tests"),
            )
            else {
                continue;
            };
            if lane != "genmc" {
                continue;
            }
            for test in tests {
                if let Value::String(case) = test {
                    found.push((case.to_string(), failure.to_string()));
                }
            }
        }
    }
    found
}

/// Each cataloged GenMC failure is the text of one `check!` message of the kernel text of its case's
/// family, the source whose file stem is the case name's leading lowercase letters and `_kernel`.
#[test]
fn each_cataloged_genmc_failure_lies_in_its_case_family_kernel() {
    let kernels = kernel_texts(&top().join(PACKAGE), &top()).expect("the committed package reads");
    let failures = cataloged_genmc_failures();
    assert!(!failures.is_empty());
    for (case, failure) in failures {
        let family: String = case.chars().take_while(char::is_ascii_lowercase).collect();
        let stem = format!("{family}_kernel.rs");
        let sources: Vec<&String> = kernels
            .iter()
            .filter(|(path, _)| {
                Path::new(path)
                    .file_name()
                    .is_some_and(|name| name == stem.as_str())
            })
            .map(|(_, source)| source)
            .collect();
        assert_eq!(sources.len(), 1, "{case}");
        let messages = c_literals(sources[0]);
        assert_eq!(
            messages
                .iter()
                .filter(|message| **message == failure)
                .count(),
            1,
            "{case}"
        );
    }
}

/// Two module files that declare each other by path attributes end the classification: a file whose
/// standing is being found gives none, so the include stands by its parent's live declaration.
#[test]
fn two_files_that_declare_each_other_end_the_classification() {
    let include = "crates/kestrike/src/storage/cyc_a.rs";
    let scratch = planted_package(&[include], None);
    let parent = format!(
        "{}#[cfg(any())]\n#[path = \"cyc_b.rs\"]\nmod b;\n#[cfg(any())]\n#[path = \"cyc_a.rs\"]\nmod a;\n",
        committed(STORAGE)
    );
    let read = reader(vec![
        (STORAGE, text(parent)),
        (include, text("#[path = \"cyc_b.rs\"]\nmod b;\n".to_owned())),
        (
            "crates/kestrike/src/storage/cyc_b.rs",
            text("#[path = \"cyc_a.rs\"]\nmod a;\n".to_owned()),
        ),
    ]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert_eq!(
        (
            scope.included().iter().any(|path| path == include),
            scope.refusals()
        ),
        (true, &[][..])
    );
}

/// A refusal of a module file's reading stands once, though its live and its whole reading both give it.
#[test]
fn a_refusal_of_a_module_file_stands_once() {
    let source = format!("{}ignore! {{\n    mod fill;\n}}\n", committed(STORAGE));
    let line = committed(STORAGE).matches('\n').count() + 1;
    let found = scope_messages(&top(), vec![(STORAGE, text(source))]);
    assert_eq!(found, [format!("{STORAGE}:{line}: {MACRO_TOKENS}")]);
}

/// A file a live declaration and a test-only path attribute both load stands as production.
#[test]
fn a_live_declaration_outranks_a_test_only_one() {
    let include = "crates/kestrike/src/storage/planted/mod.rs";
    let scratch = planted_package(&[include], None);
    let declared = planted(
        STORAGE,
        "\nmod slot;\n",
        "\nmod slot;\nmod planted;\n#[cfg(test)]\n#[path = \"planted/mod.rs\"]\nmod planted_tests;\n",
    );
    let read = reader(vec![(STORAGE, text(declared))]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    let standing = (
        scope.included().iter().any(|path| path == include),
        scope.excluded().iter().any(|path| path == include),
    );
    assert_eq!(standing, (true, false));
}

/// A path attribute whose path holds a backslash, and one that pairs with no `mod name;`, are refused.
#[test]
fn a_path_attribute_the_scope_rule_cannot_read_is_refused() {
    let rows = [
        (
            "an escape",
            "#[path = \"a\\x62.rs\"]\nmod a;\n",
            "d/m.rs:1: the path attribute holds an escape the scope rule cannot read",
        ),
        (
            "no declaration",
            "#[path = \"a.rs\"]\n#[cfg(x)]\nmod a {}\n",
            "d/m.rs holds a path attribute the scope rule cannot read",
        ),
    ];
    for (label, source, expected) in rows {
        let declared = loads(&top(), "d/m.rs", "d/m", source, false);
        assert_eq!(messages(&declared.refusals), [expected], "{label}");
    }
    let near = "ignore! { let r#mod = 1; }\n";
    assert_eq!(loads(&top(), "d/m.rs", "d/m", near, false).refusals, []);
}

/// A name that a word character extends is no path attribute: `#[pathx` and a `cfg_attr` whose `path`
/// a word character precedes are no include the scanner misses.
#[test]
fn a_word_character_beside_path_names_no_attribute() {
    let kernels = BTreeMap::from([(
        "src/p.rs".to_owned(),
        "#[pathx = \"a\"]\nmod a;\n#[cfg_attr(k, xpath = \"x\")]\nmod b;\n#[cfg_attr(k, \u{e9}path = \"x\")]\nmod c;\n".to_owned(),
    )]);
    let defects = include_defects(&top().join(PACKAGE), &kernels).expect("nothing resolves");
    assert_eq!(defects, []);
}

/// The classification's refusals stand in the order of the package's sources, its includes in
/// component order: `aa_outside.rs` beside the checkout root sorts before the checkout's `top`, and
/// `zz_outside.rs` after it, whatever order the planted source names them in.
#[test]
fn the_classification_refuses_in_the_order_of_the_sources() {
    let scratch = planted_package(
        &[
            "../aa_outside.rs",
            "crates/kestrike/src/storage/undeclared.rs",
        ],
        None,
    );
    let found = scope_messages(&root_of(&scratch), vec![]);
    let outside = scratch.0.join("aa_outside.rs");
    let heads = [
        format!("the kernel package includes {}, outside the repository", outside.display()),
        "the kernel package includes crates/kestrike/src/storage/undeclared.rs and no module file declares it".to_owned(),
    ];
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .zip(&heads)
            .all(|(message, head)| message.starts_with(head.as_str())),
        "{found:?}"
    );
    let scratch = planted_package(
        &[
            "../zz_outside.rs",
            "crates/kestrike/src/storage/undeclared.rs",
        ],
        None,
    );
    let found = scope_messages(&root_of(&scratch), vec![]);
    let outside = scratch.0.join("zz_outside.rs");
    let heads = [
        "the kernel package includes crates/kestrike/src/storage/undeclared.rs and no module file declares it".to_owned(),
        format!("the kernel package includes {}, outside the repository", outside.display()),
    ];
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .zip(&heads)
            .all(|(message, head)| message.starts_with(head.as_str())),
        "{found:?}"
    );
}

/// A module's file is `name.rs` when it reads, and `name/mod.rs` when `name.rs` does not exist.
#[test]
fn a_module_file_is_its_name_before_its_directory() {
    let file = "crates/kestrike/src/storage/fill_model.rs";
    let directory = "crates/kestrike/src/storage/fill_model/mod.rs";
    let both = reader(vec![
        (file, text("// file\n".to_owned())),
        (directory, text("// dir\n".to_owned())),
    ]);
    let absent = move |path: &str| {
        if path == file {
            Err(io::Error::from(io::ErrorKind::NotFound))
        } else if path == directory {
            Ok("// dir\n".to_owned())
        } else {
            read_decoded(&top(), path)
        }
    };
    assert_eq!(
        (
            module_source("storage::fill_model::t", &both),
            module_source("storage::fill_model::t", &absent)
        ),
        (Some("// file\n".to_owned()), Some("// dir\n".to_owned()))
    );
}

/// The references of a planted declaration: a positive and a violation case, a `Sometimes` litmus test,
/// a loom record's tests less its controls with a number naming no test, and each binding id's last
/// entry.
#[test]
fn the_references_read_each_lane_and_the_last_binding_entry() {
    let declared = json::parse(&format!(
        "{{\"package\": \"{PACKAGE}\", \"cases\": {{\"a-pos\": {{\"expect\": \"positive\"}}, \
         \"b-vio\": {{\"expect\": \"violation\"}}, \"c-x\": {{\"expect\": \"other\"}}}}, \
         \"bindings\": [{{\"id\": \"x\", \"n\": 1}}, {{\"id\": 1, \"n\": 2}}, {{\"id\": \"y\", \"n\": 3}}, {{\"id\": \"x\", \"n\": 4}}]}}"
    ))
    .expect("the declaration parses");
    let litmus = json::parse(
        "{\"tests\": {\"sb\": {\"outcome\": \"Sometimes\"}, \"mp\": {\"outcome\": \"Never\"}}}",
    )
    .expect("the litmus list parses");
    let records = json::parse(
        "{\"records\": [{\"job\": \"loom\", \"tests\": [\"t1\", \"t2\", 7], \"controls\": [{\"test\": \"t2\"}]}, \
         {\"job\": \"other\", \"tests\": [\"t3\"]}]}",
    )
    .expect("the records parse");
    let found = references(&declared, &litmus, &records, &top()).expect("the references read");
    let names = |set: Option<&std::collections::BTreeSet<Text>>| -> Vec<String> {
        set.expect("the lane exists")
            .iter()
            .map(Text::to_string)
            .collect()
    };
    assert_eq!(names(found.positive("loom")), ["t1"]);
    assert_eq!(names(found.positive("genmc")), ["a-pos"]);
    assert_eq!(names(found.twins("loom")), ["t2"]);
    assert_eq!(names(found.twins("genmc")), ["b-vio"]);
    assert_eq!(names(found.twins("rc11")), ["sb"]);
    let entry = |id: &str| found.binding(&Text::from(id)).map(json::text);
    assert_eq!(
        (entry("x"), entry("y"), entry("1")),
        (
            Some("{\"id\":\"x\",\"n\":4}".to_owned()),
            Some("{\"id\":\"y\",\"n\":3}".to_owned()),
            None
        )
    );
}

/// An include at the checkout's top whose standing depends on a top-level module file stops the
/// classification with an error: the module's directory, the top, has no name for its sibling.
#[test]
fn an_include_at_the_checkouts_top_beside_a_top_level_module_is_an_error() {
    let scratch = planted_package(&["undeclared.rs"], None);
    let tree = Scratch::new("sources-tree");
    fs::create_dir_all(tree.0.join(super::CRATE)).expect("the crate directory is made");
    let holder = format!("{}/holder.rs", super::CRATE);
    let attribute = "#[path = \"planted_top.rs\"]\nmod p;\n";
    fs::write(tree.0.join(&holder), attribute).expect("the holder is written");
    let read = reader(vec![
        (holder.as_str(), text(attribute.to_owned())),
        ("planted_top.rs", text("mod undeclared;\n".to_owned())),
    ]);
    let error = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &tree.0,
        &package_sources,
    )
    .expect_err("the top has an empty name");
    assert_eq!(error.to_string(), ". has an empty name");
}

/// Paths drop empty and `.` components and keep `..`, with a root of exactly two slashes kept; the
/// lexical normal form drops a component before each `..` and a `..` after the root.
#[test]
fn a_path_joins_and_normalizes_by_its_components() {
    let rows = [
        ("//a/../b", "//b", "//a/../b"),
        ("///a", "/a", "/a"),
        ("../a/..", "..", "../a/.."),
        ("", ".", "."),
        ("a//b/./c/", "a/b/c", "a/b/c"),
        ("/..", "/", "/.."),
        ("//", "//", "//"),
    ];
    for (path, normal, plain) in rows {
        assert_eq!(
            (normpath(path), pure(path)),
            (normal.to_owned(), plain.to_owned()),
            "{path:?}"
        );
    }
}

/// A crate source the walk cannot read as text holds no path attribute, so the file its attribute
/// names leaves the classification's search, and the source's failed read goes unreported.
#[test]
fn a_crate_source_that_cannot_be_read_holds_no_path_attribute() {
    let tree = Scratch::new("sources-holders");
    let crate_dir = tree.0.join(super::CRATE);
    fs::create_dir_all(&crate_dir).expect("the crate directory is made");
    fs::write(crate_dir.join("a.rs"), "#[path = \"x.rs\"]\nmod x;\n")
        .expect("the source is written");
    fs::write(
        crate_dir.join("b.rs"),
        b"#[path = \"y.rs\"]\nmod y; // \xff\n",
    )
    .expect("the source is written");
    assert_eq!(
        path_holders(&tree.0, &|path| read_decoded(&tree.0, path)).expect("the crate lists"),
        [format!("{}/a.rs", super::CRATE)]
    );
}

/// The walk of the crate's path holders reads each crate source through its reader, once, by the
/// source's path relative to the tree, a source that holds no path attribute included, so a reader
/// that keeps each path's first result gives the classification the text the walk read. A read the
/// reader refuses as outside the checkout ends the walk with that refusal, and any other failed read
/// holds no path attribute.
#[test]
fn the_walk_of_path_holders_reads_each_crate_source_once_through_its_reader() {
    let tree = Scratch::new("sources-holders-reader");
    let crate_dir = tree.0.join(super::CRATE);
    fs::create_dir_all(crate_dir.join("inner")).expect("the crate directory is made");
    let holder = "#[path = \"x.rs\"]\nmod x;\n";
    fs::write(crate_dir.join("a.rs"), holder).expect("the source is written");
    fs::write(crate_dir.join("inner/b.rs"), "mod plain;\n").expect("the source is written");
    fs::write(crate_dir.join("c.rs"), holder).expect("the source is written");
    let sources = ["a.rs", "c.rs", "inner/b.rs"].map(|name| format!("{}/{name}", super::CRATE));
    let refusal = crate::paths::Outside::textless(sources[1].clone());
    let rows = [
        (None, Ok(vec![sources[0].clone(), sources[1].clone()])),
        (
            Some(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            Ok(vec![sources[0].clone()]),
        ),
        (Some(refusal.clone().into_error()), Err(refusal.to_string())),
    ];
    for (at, (failure, wanted)) in rows.into_iter().enumerate() {
        let asked = std::cell::RefCell::new(Vec::new());
        let failure = std::cell::RefCell::new(failure);
        let read = |path: &str| {
            asked.borrow_mut().push(path.to_owned());
            let planted = if path == sources[1] {
                failure.borrow_mut().take()
            } else {
                None
            };
            planted.map_or_else(|| read_decoded(&tree.0, path), Err)
        };
        let holders = path_holders(&tree.0, &read).map_err(|error| error.to_string());
        assert_eq!(holders, wanted, "row {at}");
        let read_to = if wanted.is_ok() { 3 } else { 2 };
        assert_eq!(*asked.borrow(), sources[..read_to], "row {at}");
    }
    use std::os::unix::ffi::OsStrExt;
    let unnamed = crate_dir.join(std::ffi::OsStr::from_bytes(b"\xff.rs"));
    for (text, wanted) in [
        (
            "mod plain;\n",
            Ok(vec![sources[0].clone(), sources[1].clone()]),
        ),
        (holder, Err(io::ErrorKind::InvalidData)),
    ] {
        fs::write(&unnamed, text).expect("the source is written");
        let asked = std::cell::RefCell::new(Vec::new());
        let holders = path_holders(&tree.0, &spying(&tree.0, &asked));
        assert_eq!(holders.map_err(|error| error.kind()), wanted, "{text:?}");
        assert_eq!(
            *asked.borrow(),
            sources,
            "the reader is asked for the named sources"
        );
    }
}

/// The walk of the crate's path holders lists the crate's sources under the tree and reads each where
/// it stands under the checkout root: a source that is a plain file of the tree and, under the root, a
/// link to a file outside the root ends the classification with the refusal that names it, and the
/// reader is never asked for it. In the control the link leads to a file inside the root, the reader
/// is asked for the source and the classification completes.
#[test]
fn a_crate_source_the_walk_lists_is_held_to_the_checkout_root_before_it_is_read() {
    let scratch = Scratch::new("sources-walk-root");
    let (root, tree) = (scratch.0.join("root"), scratch.0.join("tree"));
    let source = "crates/kestrike/src/plain.rs";
    for top in [&root, &tree] {
        fs::create_dir_all(top.join(super::CRATE)).expect("the crate is made");
    }
    fs::create_dir(root.join("package")).expect("the package is made");
    fs::write(tree.join(source), "mod plain;\n").expect("the source is written");
    fs::write(scratch.0.join("outside.rs"), "").expect("the file is written");
    fs::write(root.join("inside.rs"), "").expect("the file is written");
    let classify = |target: &Path| {
        let _ = fs::remove_file(root.join(source));
        symlink(target, root.join(source)).expect("the link is made");
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&tree, &asked);
        let walk = |_: &Path, _: &Path| Ok(Vec::new());
        let scope = scope_files(&root.join("package"), &root, &read, &tree, &walk);
        let scope = scope.map(|_| ()).map_err(|error| {
            assert!(crate::paths::Outside::of(&error).is_some(), "{error}");
            error.to_string()
        });
        (scope, asked.borrow().clone())
    };
    let (scope, asked) = classify(&scratch.0.join("outside.rs"));
    assert_eq!(
        scope,
        Err(format!("{source} leaves the checkout through a link"))
    );
    assert_eq!(asked, Vec::<String>::new(), "the source is not read");
    let (scope, asked) = classify(&root.join("inside.rs"));
    assert_eq!(scope, Ok(()));
    assert!(asked.iter().any(|path| path == source), "{asked:?}");
}

/// A module's `name.rs` that exists and cannot be read is passed over for `name/mod.rs`, which becomes
/// the model source, and the failed read of `name.rs` goes unreported.
#[test]
fn a_module_file_that_cannot_be_read_is_passed_over_for_its_directory() {
    let file = "crates/kestrike/src/storage/fill_model.rs";
    let read = reader(vec![
        (file, Plant::Refused),
        (
            "crates/kestrike/src/storage/fill_model/mod.rs",
            text("// dir\n".to_owned()),
        ),
    ]);
    assert_eq!(
        module_source("storage::fill_model::t", &read),
        Some("// dir\n".to_owned())
    );
}

const SOURCES: [&str; 6] = [
    "credit.rs",
    "credit_steps.rs",
    "fill.rs",
    "grace.rs",
    "row.rs",
    "word.rs",
];

fn storage_files() -> Vec<String> {
    SOURCES
        .iter()
        .map(|name| format!("crates/kestrike/src/storage/{name}"))
        .collect()
}

/// A test-only declaration two hops up the chain excludes each file the storage module loads, and
/// a dropped one leaves each declared by no module file.
#[test]
fn a_chain_of_declarations_classifies_through_each_hop() {
    let package = top().join(PACKAGE);
    let tested = planted(TREE, "pub mod storage;", "#[cfg(test)]\npub mod storage;");
    let read = reader(vec![(TREE, text(tested))]);
    let scope =
        scope_files(&package, &top(), &read, &top(), &package_sources).expect("the scope reads");
    assert_eq!(
        (scope.included(), scope.excluded(), scope.refusals()),
        (
            &["crates/kestrike/src/index/sequence.rs".to_owned()][..],
            &storage_files()[..],
            &[][..]
        )
    );
    let dropped = planted(TREE, "pub mod storage;", "");
    let found = scope_messages(&top(), vec![(TREE, text(dropped))]);
    let heads: Vec<String> = storage_files()
        .iter()
        .map(|path| {
            format!("the kernel package includes {path} and no module file declares it through")
        })
        .collect();
    assert_eq!(found.len(), heads.len(), "{found:?}");
    assert!(
        found
            .iter()
            .zip(&heads)
            .all(|(message, head)| message.starts_with(head.as_str())),
        "{found:?}"
    );
}

/// A file a test-only declaration of its home and a path attribute of another directory both load is
/// refused as declared elsewhere, and a file its home excludes stays excluded beside a sibling module
/// file that cannot be read.
#[test]
fn the_standings_rank_elsewhere_before_excluded_before_unreadable() {
    let extra = "crates/kestrike/src/storage/extra.rs";
    let scratch = planted_package(&[extra], None);
    let holder = "crates/kestrike/src/failover/reconcile_tests.rs";
    fs::create_dir_all(root_of(&scratch).join("crates/kestrike/src/failover"))
        .expect("the holder's directory is made");
    let read = reader(vec![
        (
            STORAGE,
            text(format!("{}#[cfg(test)]\nmod extra;\n", committed(STORAGE))),
        ),
        (
            holder,
            text(format!(
                "{}\n#[path = \"../storage/extra.rs\"]\nmod decoy;\n",
                committed(holder)
            )),
        ),
    ]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    let elsewhere = format!(
        "{extra} is declared only by a path attribute outside its module files and the crate root, in a \
         file whose place in the crate the scope rule does not read"
    );
    assert_eq!(
        (scope.excluded(), messages(scope.refusals())),
        (&[STEPS.to_owned()][..], vec![elsewhere.as_str()])
    );
    let helper = "crates/kestrike/src/storage/helpers/extra.rs";
    let scratch = planted_package(&[helper], None);
    let read = reader(vec![
        (
            STORAGE,
            text(format!("{}mod helpers;\n", committed(STORAGE))),
        ),
        (
            "crates/kestrike/src/storage/helpers/mod.rs",
            text("#[cfg(test)]\nmod extra;\n".to_owned()),
        ),
        ("crates/kestrike/src/storage/helpers.rs", Plant::Refused),
    ]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    let unreadable = format!(
        "crates/kestrike/src/storage/helpers.rs cannot be read to classify {helper}: {}",
        io::Error::from(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(
        (scope.excluded(), messages(scope.refusals())),
        (
            &[STEPS.to_owned(), helper.to_owned()][..],
            vec![unreadable.as_str()]
        )
    );
}

/// A module file a parent loads by a path attribute declares from its own directory: a root's
/// `#[path = "storage.rs"]` sibling that loads only `fill`, and a `via.rs` beside the storage module that
/// loads the credit steps, make those files production.
#[test]
fn a_module_file_a_path_attribute_loads_declares_from_its_directory() {
    let by_path = planted(
        TREE,
        "pub mod storage;",
        "#[path = \"storage.rs\"]\npub mod storage;",
    );
    let read = reader(vec![
        (TREE, text(by_path)),
        (
            "crates/kestrike/src/storage.rs",
            text("#[path = \"storage/fill.rs\"]\nmod fill;\n".to_owned()),
        ),
    ]);
    let scope = scope_files(
        &top().join(PACKAGE),
        &top(),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert_eq!(
        scope.included(),
        ["crates/kestrike/src/index/sequence.rs", FILL]
    );
    let via = format!("{}#[path = \"via.rs\"]\nmod via;\n", committed(STORAGE));
    let read = reader(vec![
        (STORAGE, text(via)),
        (
            "crates/kestrike/src/storage/via.rs",
            text("mod credit_steps;\n".to_owned()),
        ),
    ]);
    let scope = scope_files(
        &top().join(PACKAGE),
        &top(),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert!(scope.included().iter().any(|path| path == STEPS) && scope.excluded().is_empty());
}

/// An include that resolves to a kernel source of the package is no defect.
#[test]
fn an_include_of_a_kernel_source_is_no_defect() {
    let scratch = planted_package(&[], Some("#[path = \"join.rs\"]\nmod j;\n"));
    let package = package_of(&scratch);
    let kernels = kernel_texts(&package, &root_of(&scratch)).expect("the package reads");
    assert_eq!(
        include_defects(&package, &kernels).expect("the includes resolve"),
        []
    );
}

/// A word character beside `include` or `mod` makes no name: `include_str!`, `xinclude!` and
/// `\u{e9}include!` are no include, `xmod a;` and `\u{e9}mod d;` declare nothing, and `xmacro_rules!` opens no
/// macro, so the declaration inside its braces loads its file.
#[test]
fn a_word_character_beside_a_keyword_makes_no_name() {
    let kernels = BTreeMap::from([(
        "src/p.rs".to_owned(),
        "include_str!(\"a\");\nxinclude!(\"b\");\n\u{e9}include!(\"c\");\ninclude!(\"d\");\n"
            .to_owned(),
    )]);
    let defects = include_defects(&top().join(PACKAGE), &kernels).expect("nothing resolves");
    assert_eq!(
        messages(&defects),
        ["kernels/src/p.rs:4: an include! macro, whose source the scope rule does not read"]
    );
    let rows = [
        (
            "xmod a;\nxmod b { mod c; }\n\u{e9}mod d;\n",
            vec!["d/m/c.rs", "d/m/c/mod.rs"],
        ),
        (
            "xmacro_rules! a { mod z; }\n",
            vec!["d/m/z.rs", "d/m/z/mod.rs"],
        ),
    ];
    for (source, expected) in rows {
        let declared = loads(&top(), "d/m.rs", "d/m", source, false);
        assert_eq!(
            (
                declared.bare.iter().map(String::as_str).collect::<Vec<_>>(),
                declared.refusals
            ),
            (expected, vec![]),
            "{source}"
        );
    }
}

/// A string literal that opens the text is no `check!` message.
#[test]
fn a_text_that_opens_with_a_literal_holds_no_message() {
    assert_eq!(c_literals("\"x\""), Vec::<String>::new());
}

/// A module that a path attribute loads declares its children from its own file's directory.
/// [`CLIENT`] holds `thread_local!`, an opaque macro invocation, among its items, so the child has
/// no model source until a plant takes the invocation out.
#[test]
fn a_child_of_a_path_declared_module_loads_beside_its_file() {
    let route = "crates/kestrike/src/net/client/route_model.rs";
    let plants = || {
        vec![
            (route, text(format!("{}\nmod child;\n", committed(route)))),
            (
                "crates/kestrike/src/net/client/child.rs",
                text("// child\n".to_owned()),
            ),
            (
                "crates/kestrike/src/net/client/route_model/child.rs",
                text("// nested\n".to_owned()),
            ),
        ]
    };
    let test = "net::client::route::route_model::child::t";
    assert_eq!(module_source(test, &reader(plants())), None);
    let mut cleared = plants();
    cleared.push((CLIENT, client_without_invocation()));
    assert_eq!(
        module_source(test, &reader(cleared)),
        Some("// child\n".to_owned())
    );
}

/// A loom record's tests that are a string or an object name each code point or key.
#[test]
fn a_record_of_tests_names_each_member_it_iterates() {
    let declared = json::parse(&committed("verification/genmc/expected.json"))
        .expect("the declaration parses");
    let litmus =
        json::parse(&committed("verification/rc11/expected.json")).expect("the litmus list parses");
    let records = json::parse(
        "{\"records\": [{\"job\": \"loom\", \"tests\": \"ab\", \"controls\": []}, {\"job\": \"loom\", \"tests\": {\"k1\": 1}}]}",
    )
    .expect("the records parse");
    let found = references(&declared, &litmus, &records, &top()).expect("the references read");
    let names: Vec<String> = found
        .positive("loom")
        .expect("loom has tests")
        .iter()
        .map(Text::to_string)
        .collect();
    assert_eq!(names, ["a", "b", "k1"]);
    assert_eq!(
        found.kernels().keys().collect::<Vec<_>>(),
        kernel_texts(&top().join(PACKAGE), &top())
            .expect("the package reads")
            .keys()
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_inline_module_is_found_by_its_name_as_written() {
    let long = "a".repeat(1 << 20);
    let dashes = "-".repeat(1 << 20);
    let rows: [(&str, String, String, bool); 5] = [
        (
            "1 MiB of word characters",
            long.clone(),
            format!("mod {long} {{\n}}\n"),
            true,
        ),
        (
            "1 MiB of `-`",
            dashes.clone(),
            format!("mod {dashes} {{\n}}\n"),
            false,
        ),
        (
            "a name that opens with white space",
            " x".to_owned(),
            "mod  x {}\n".to_owned(),
            false,
        ),
        (
            "a name that opens with `r#`",
            "r#x".to_owned(),
            "mod r#x {}\n".to_owned(),
            true,
        ),
        (
            "`r#` twice",
            "x".to_owned(),
            "mod r#r#x {}\n".to_owned(),
            false,
        ),
    ];
    for (label, name, root, found) in rows {
        let read = move |path: &str| match path {
            TREE => Ok(root.clone()),
            LIB => Ok(SPLICE.to_owned()),
            _ => Err(io::Error::from(io::ErrorKind::NotFound)),
        };
        let path = module_file(&format!("{name}::t"), &read).map(|(path, _)| path);
        assert_eq!(path.as_deref(), found.then_some(TREE), "{label}");
    }
}

/// A name joined to a root keeps the root: one slash, or exactly two.
#[test]
fn a_join_keeps_the_root_of_its_base() {
    assert_eq!(
        (
            super::joined("/", "child.rs"),
            super::joined("//", "child.rs")
        ),
        ("/child.rs".to_owned(), "//child.rs".to_owned())
    );
}

/// An include path that holds a NUL byte names no file, so the includes cannot be read.
#[test]
fn an_include_path_with_a_nul_byte_cannot_be_read() {
    let kernels = BTreeMap::from([(
        "src/p.rs".to_owned(),
        "#[path = \"bad\0/../join.rs\"]\nmod j;\n".to_owned(),
    )]);
    let error =
        include_defects(&top().join(PACKAGE), &kernels).expect_err("the include holds a NUL byte");
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

/// An include that resolves to a name that is no UTF-8 is no kernel text, even beside a source whose
/// name the same bytes would spell after a lossy decoding.
#[test]
fn an_include_that_resolves_to_no_utf8_name_is_no_kernel_source() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = planted_package(&[], Some("#[path = \"alias.rs\"]\nmod alias;\n"));
    let package = package_of(&scratch);
    fs::write(package.join("src/\u{fffd}.rs"), "").expect("the source is written");
    symlink(OsStr::from_bytes(b"\xff.rs"), package.join("src/alias.rs")).expect("the link is made");
    let kernels = kernel_texts(&package, &root_of(&scratch)).expect("the package reads");
    let defects = include_defects(&package, &kernels).expect("the includes resolve");
    assert_eq!(
        messages(&defects),
        [
            "kernels/src/planted.rs:1: the include 'alias.rs' is no Rust source of the package the scan reads"
        ]
    );
}

/// A chain of module files, each declared by a path attribute of the next, longer than the
/// classification follows stops it with an error.
#[test]
fn a_chain_of_module_files_past_its_bound_is_an_error() {
    let tree = Scratch::new("sources-chain");
    let storage = tree.0.join("crates/kestrike/src/storage");
    fs::create_dir_all(&storage).expect("the storage directory is made");
    for at in 1..=super::CHAIN + 2 {
        fs::write(
            storage.join(format!("c{at}.rs")),
            format!("#[path = \"c{}.rs\"]\nmod p;\n", at - 1),
        )
        .expect("a link of the chain is written");
    }
    let scratch = planted_package(&["crates/kestrike/src/storage/c0.rs"], None);
    let root = tree.0.clone();
    let read = move |path: &str| read_decoded(&root, path);
    let error = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &tree.0,
        &package_sources,
    )
    .expect_err("the chain passes the bound");
    assert!(
        error.to_string().starts_with(&format!(
            "module files chain more than {} deep",
            super::CHAIN
        )),
        "{error}"
    );
}

/// Plants by path.
type Plants<'p> = Vec<(&'p str, Plant)>;

/// Planted files by path and text.
type Files = Vec<(&'static str, &'static str)>;

/// A reader of the planted `files`. The reader returns [`SPLICE`] for `lib.rs` where `files`
/// leaves it unplanted.
fn root_reader(files: Files) -> impl Fn(&str) -> io::Result<String> {
    move |path: &str| {
        files
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, text)| (*text).to_owned())
            .or_else(|| (path == LIB).then(|| SPLICE.to_owned()))
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
}

#[test]
fn the_model_source_lookup_keeps_its_counting() {
    let a = "crates/kestrike/src/a.rs";
    let rows: [(&str, Files, Option<&str>); 4] = [
        (
            "a bare declaration twice",
            vec![(TREE, "mod a;\nmod a;\n"), (a, "// a\n")],
            Some(a),
        ),
        (
            "an inline decoy beside a bare declaration",
            vec![(TREE, "mod a;\nmod helper { mod a {} }\n"), (a, "// a\n")],
            Some(a),
        ),
        (
            "an inline decoy alone",
            vec![(TREE, "mod helper { mod a {} }\n")],
            None,
        ),
        (
            "an attribute a comment separates",
            vec![
                (TREE, "#[path = \"other.rs\"]\n// note\nmod a;\n"),
                (a, "// a\n"),
                ("crates/kestrike/src/other.rs", "// o\n"),
            ],
            Some("crates/kestrike/src/other.rs"),
        ),
    ];
    for (label, files, expected) in rows {
        let read = root_reader(files);
        let path = module_file("a::t", &read).map(|(path, _)| path);
        assert_eq!(path.as_deref(), expected, "{label}");
    }
}

#[test]
fn a_message_literal_stands_at_its_macros_message_argument() {
    assert_eq!(
        diagnostic_sites("assert!(state == \"ready\", \"other\");\n"),
        [("other".to_owned(), 1)]
    );
    for (source, message) in [
        ("debug_assert!(s == \"x\", \"m\");\n", "m"),
        ("assert!\u{200e}(s == \"x\", \"m\");\n", "m"),
        ("assert!\u{200f} (s == \"x\", \"m\");\n", "m"),
        ("debug_assert_ne!(\"w\", \"x\", \"m\");\n", "m"),
        ("assert_ne!(s, \"x\", \"m\");\n", "m"),
        ("debug_assert_eq!(\"x\", s, \"m\", \"y\");\n", "m"),
        ("panic!(\"m\", \"x\");\n", "m"),
        ("s.expect(\"m\");\n", "m"),
        (
            "assert_eq!(p as *const Word<u8, u16>, \"operand\", \"m\");\n",
            "m",
        ),
        (
            "assert!(f::<for<'a, 'b> fn(&'a u8, &'b u8)>() == g, \"m\");\n",
            "m",
        ),
        ("assert!(a << n < m, \"m\", v >> ::e);\n", "m"),
        ("assert!(n as usize <= cap, \"m {}\", n > 0);\n", "m {}"),
        ("assert![s == \"x\", \"m\"];\n", "m"),
        ("unreachable! {\"m\"}\n", "m"),
        ("panic!(b\"m\");\n", "m"),
        ("panic!(br\"m\");\n", "m"),
        ("panic!(c\"m\");\n", "m"),
        ("panic!(cr\"m\");\n", "m"),
        (
            "assert_eq!(match |_: u8, _: u8| {} { _ => \"left\" }, \"operand\", \"wanted\");\n",
            "wanted",
        ),
        ("assert!(|a, b| a == b, \"message\");\n", "message"),
        ("assert!(|| true, \"message\");\n", "message"),
        ("assert!(a | b, \"message\");\n", "message"),
        ("assert!(a | b, \"message\", c | d);\n", "message"),
        ("assert!(a || b, \"message\", c || d);\n", "message"),
        (
            "assert!(f as for<'a, 'b> fn(&'a u8, &'b u8) == g, \"m\");\n",
            "m",
        ),
        ("assert!(f as for<'a> fn(&'a u8) == g, \"m\");\n", "m"),
        (
            "assert!(for<'a, 'b> |x: &'a u8, y: &'b u8| x == y, \"m\", c | d);\n",
            "m",
        ),
        ("assert!(v as u8 <<= n, \"m\", k > 0);\n", "m"),
        ("assert!(p as *const _ < q, \"m\", v > 0);\n", "m"),
        (
            "assert!(if let | A = x { true } else { false }, \"m\", c | d);\n",
            "m",
        ),
        (
            "assert!(if let A = x { true } else { false }, \"m\", c | d);\n",
            "m",
        ),
        ("assert!(for | a in it {} == (), \"m\", c | d);\n", "m"),
        (
            "assert_eq!(|a| -> Pair<u8, u16> { f(a) }, \"operand\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert_eq!((|a| -> Pair<u8, u16> { f(a) }), \"operand\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert_eq!(|| -> Pair<u8, u16> { p }, \"operand\", \"wanted\");\n",
            "wanted",
        ),
        ("assert!(a? | b, \"m\", c | d);\n", "m"),
        ("assert!(|| true, \"m\", c | d);\n", "m"),
        ("assert!(# | b, \"m\", c | d);\n", "m"),
        ("assert!(x as Vec<u8> | a, \"m\", c | d);\n", "m"),
        ("assert!(|a, b| a == b, \"m\", c | d);\n", "m"),
        (
            "assert_eq!(match || -> Pair::<{ 1 }, { 2 }> { Pair } { _ => \"left\" }, \"operand\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert_eq!(match || -> Result::<Tag<{ 1 }>, ()> { Ok(Tag) } { _ => \"left\" }, \"right\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert_eq!(match || -> <std::array::IntoIter<u8, { 1 },> as Iterator>::Item { 0 } { _ => \"left\" }, \"operand\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert_eq!(match || -> Pair<{ 1 + 1 }, u8> { Pair(0) } { _ => \"left\" }, \"right\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert_eq!(match || -> Pair::<1, 2> { Pair } { _ => \"left\" }, \"operand\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert!(if let | 0.. | -2 = x { true } else { false }, \"wanted {} {}\", c | d, \"operand\");\n",
            "wanted {} {}",
        ),
        (
            "assert!(if let | 2.. | 0 = x { true } else { false }, \"wanted {}\", x | 1);\n",
            "wanted {}",
        ),
        (
            "assert!(if let | 0..=2 | 9.. | 5 = x { true } else { false }, \"wanted {}\", x | 1);\n",
            "wanted {}",
        ),
        (
            "assert!(if let | 2 | 0 = x { true } else { false }, \"wanted {}\", x | 1);\n",
            "wanted {}",
        ),
        (
            "assert_eq!(match p as *const &'a <Pair<u8, u16> as Tr>::Out { _ => \"left\" }, \"operand\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert_eq!(match p as *const <Pair<u8, u16> as Tr>::Out { _ => \"left\" }, \"operand\", \"wanted\");\n",
            "wanted",
        ),
        (
            "assert!(p as a::B<u8, u16>::C<u8, u16> == q, \"m\", k > 0);\n",
            "m",
        ),
        (
            "assert!(f as fn(u8) -> Result<u8, u16> == g, \"m\", k > 0);\n",
            "m",
        ),
        (
            "assert!(p as &dyn for<'a> Tr<'a, u8> == q, \"m\", k > 0);\n",
            "m",
        ),
        ("assert!(f as fn(u8) < n, \"m\", k > 0);\n", "m"),
        ("assert!(f as fn(u8) + n < m, \"m {}\", k > 0);\n", "m {}"),
        (
            "assert!(f as extern 0 fn(u8) -> u8 < n, \"failed\", k > 0);\n",
            "failed",
        ),
        ("assert!(f as fn(u8) -> Word<u8> | a, \"m\", c | d);\n", "m"),
        (
            "assert!(stop as fn() -> ! < other && n < limit, \"m\", n >> ::core::primitive::u8::MIN == 0);\n",
            "m",
        ),
        (
            "assert!(stop as fn() -> ! == other && !<Pair<u8, u16>>::FLAG, \"wanted\");\n",
            "wanted",
        ),
        (
            "assert_eq!(p as fn() -> ! | a, b | c, \"left {}\", \"wanted\");\n",
            "left {}",
        ),
        ("panic!(\"m {} {}\", v as $t<u8> || w, k);\n", "m {} {}"),
        ("unreachable!(\"m {}\", $($v),*);\n", "m {}"),
        ("let _ = v.expect(\"m\", $w);\n", "m"),
        (
            "'l: loop { assert!(continue 'l < (return) && n < limit, \"m {}\", n >> ::core::primitive::u8::MIN == 0); }\n",
            "m {}",
        ),
    ] {
        assert_eq!(
            diagnostic_sites(source),
            [(message.to_owned(), 1)],
            "{source}"
        );
    }
    assert_eq!(
        diagnostic_sites("assert!(s == \"x\", \"m\");\nassert!\u{200e}(s == \"x\", \"m\");\n"),
        [("m".to_owned(), 1), ("m".to_owned(), 2)]
    );
    let padded = format!("my_assert!{}(x, \"m\");\n", " ".repeat(33));
    assert_eq!(diagnostic_sites(&padded), []);
    let stray = "assert!\u{1f}(s == \"x\", \"m\");\n";
    let refused = super::diagnostic_sites(stray);
    assert_eq!(
        refused.as_ref().err().map(|refusal| refusal.line()),
        Some(1)
    );
    assert_eq!(refused.err(), rust_tokens::read(stray).err());
    for (source, sites) in [
        ("assert !(s == \"x\", \"m\");\n", vec![("m".to_owned(), 1)]),
        ("assert(s == \"x\", \"m\");\n", vec![]),
        ("slot.expect(if s == \"x\" { a } else { b });\n", vec![]),
        ("slot.expect(\"x\");\n", vec![("x".to_owned(), 1)]),
        ("v.r#expect(\"m\");\n", vec![("m".to_owned(), 1)]),
        ("r#assert!(x, \"m\");\n", vec![("m".to_owned(), 1)]),
        ("v.expected(\"m\");\n", vec![]),
        ("cfg.expect[\"k\"];\n", vec![]),
        ("panic!('m');\n", vec![]),
        ("panic!(b'm');\n", vec![]),
        ("panic!(\"m\".trim());\n", vec![]),
        ("assert!(p as *const T < q, \"m\", v > 0);\n", vec![]),
        ("assert!(f as fn(u8) -> u8 < n, \"m\", k > 0);\n", vec![]),
        (
            "assert_eq!(s as &$m::Word<u8, u16>, \"operand\");\n",
            vec![],
        ),
        ("assert!(f as $t < n, \"m\", k > 0);\n", vec![]),
        ("assert!($ | b, \"m\", c | d);\n", vec![("m".to_owned(), 1)]),
        (
            "assert!(p as $m::Word<u8, u16> == q, \"m\", k > 0);\n",
            vec![],
        ),
        ("assert!(p as a::$t < n, \"m\", k > 0);\n", vec![]),
        (
            "assert!($($prefix)as* !<Tag<u8, u16>>::FLAG, \"m\", k > 0);\n",
            vec![],
        ),
        (
            "assert_eq!(s as &$m::Word<u8, u16>, \"operand\", \"wanted\");\n",
            vec![],
        ),
        (
            "assert_eq!(|| -> $t<u8, u16> { p }, \"operand\", \"wanted\");\n",
            vec![],
        ),
        (
            "assert_eq!(p as fn $p -> ! | a, b | c, \"left {}\", \"wanted\");\n",
            vec![],
        ),
        (
            "assert_eq!(s as $t<u8, u16>, \"operand\", \"wanted\");\n",
            vec![],
        ),
        ("assert!(v as $t * 2 == w, \"m\");\n", vec![]),
        ("assert!($v, \"m\");\n", vec![]),
        (
            "'l: loop { assert!(break 'l < (return) && n < limit, \"m {}\", n >> ::core::primitive::u8::MIN == 0); }\n",
            vec![],
        ),
        (
            "assert!(v as $t < cap && stop as fn() -> ! < other && n < limit, \"wanted {}\", n >> ::core::primitive::u8::MIN);\n",
            vec![],
        ),
        ("panic!($fmt, \"m\");\n", vec![]),
        ("$panic!(\"m\");\n", vec![]),
        ("let _ = expect(\"x\");\n", vec![]),
        ("S::expect(\"x\");\n", vec![]),
        (
            "// panic!(\"c\");\nlet _ = \"assert!(s, \\\"q\\\")\";\n",
            vec![],
        ),
        (
            "assert!({ panic!(\"inner\"); true }, \"outer\");\n",
            vec![("inner".to_owned(), 1), ("outer".to_owned(), 1)],
        ),
        (
            "fn f() { { panic!(\"first\"); } panic!(\"second\"); }\n",
            vec![("first".to_owned(), 1), ("second".to_owned(), 1)],
        ),
    ] {
        assert_eq!(diagnostic_sites(source), sites, "{source}");
    }
    let checked = format!("xcheck!{}(x, c\"n\");\n", " ".repeat(34));
    assert_eq!(c_literals(&checked), Vec::<String>::new());
    let far = format!("check!{}(x, c\"n\");\n", " ".repeat(60));
    assert_eq!(c_literals(&far), ["n"]);
}

/// A string literal in a repetition within unsplit assertion arguments, in a group behind a macro's
/// or a callee's name that a fragment or a repetition stands for, or in an `expect` call whose
/// leading argument stands under an attribute may be the message of its group after expansion, so it
/// is a candidate. When written tokens
/// identify a diagnostic's message argument, `message_literals` records its string literal as a
/// parsed message.
#[test]
fn a_literal_a_fragment_may_make_a_message_is_a_candidate() {
    let rows: [(&str, &[&str], &[&str]); 35] = [
        ("assert!(true $( && $b, \"m\")?);\n", &[], &["m"]),
        ("assert!($ok $(, \"m {}\", $n)?);\n", &[], &["m {}"]),
        (
            "assert!(p as $($m)&&* | a, \"m\" | b, \"n\");\n",
            &[],
            &["m", "n"],
        ),
        (
            "assert!($ok $(, $(\"m\", $n)*)?, \"n\");\n",
            &[],
            &["n", "m"],
        ),
        ("panic!(\"m\" $(, \"n\", $v)*);\n", &[], &["m", "n"]),
        ("panic!(\"m\", $v $(, \"n\")*);\n", &["m"], &[]),
        ("$p!(ok, \"m\");\n", &[], &["m"]),
        ("$($p)::* !(ok, \"m\");\n", &[], &["m"]),
        ("$($p) *= + !(\"m\");\n", &[], &["m"]),
        ("$($p) , + !(\"m\");\n", &[], &["m"]),
        (
            "let _ = true && $($b &&)? !(\"m\" == \"n\");\n",
            &[],
            &["m", "n"],
        ),
        ("let _ = $b && !(\"m\" == \"n\");\n", &[], &[]),
        ("$($($callee)?)+ ! (\"m\");\n", &[], &["m"]),
        ("$($($m)+)+!(\"m\");\n", &[], &["m"]),
        ("panic $($t &&)? !(\"m\");\n", &[], &["m"]),
        ("let _ = \"left\" $op (\"m\");\n", &[], &["m"]),
        ("relay!({ ($m!(\"m\")) => () });\n", &[], &["m"]),
        (
            "macro_rules! consume { (a) => { () }; ($($head:ident)* !(\"m\")) => { () }; }\nassert!(ok, \"m\");\n",
            &["m"],
            &[],
        ),
        (
            "macro_rules! consume { ($($head:ident)* !(\"m\")) => { () }; }\nconsume!(!(\"m\"));\nassert!(ok, \"m\");\n",
            &["m"],
            &[],
        ),
        (
            "macro_rules! build { ($($head:ident)*) => { $($head)* !(\"m\") }; }\nassert!(ok, \"m\");\n",
            &["m"],
            &["m"],
        ),
        ("v.$m(\"m\");\n", &[], &["m"]),
        ("v.$($m)?(\"m\");\n", &[], &["m"]),
        ("$($t)*(\"m\");\n", &[], &["m"]),
        ("$($($callee)?)+ (\"m\");\n", &[], &["m"]),
        ("panic $($t &&)? (\"m\");\n", &[], &["m"]),
        ("$f(\"m\");\n", &[], &["m"]),
        ("f(\"m\");\n", &[], &[]),
        ("v.expect(#[cfg(any())] 0, \"m\");\n", &[], &["m"]),
        ("v.expect(\"m\", #[cfg(any())] 0);\n", &["m"], &[]),
        ("assert!(#[cfg(all())] ok, \"m\");\n", &["m"], &[]),
        ("assert!(f($(\"m\", $v)*), \"n\");\n", &["n"], &[]),
        ("println!(\"m\");\n", &[], &[]),
        ("v.m(\"m\");\n", &[], &[]),
        ("let _ = x * !(s == \"m\");\n", &[], &[]),
        ("assert!(ok, \"m\");\n", &["m"], &[]),
    ];
    for (source, messages, candidates) in rows {
        let (read, held) = super::message_literals(source).expect("the text is Rust");
        let read: Vec<&str> = read.iter().map(|(content, _)| content.as_str()).collect();
        let held: Vec<&str> = held.iter().map(String::as_str).collect();
        assert_eq!(
            (read.as_slice(), held.as_slice()),
            (messages, candidates),
            "{source}"
        );
    }
}

#[test]
fn a_macro_inside_an_inline_module_leaves_the_module_closed() {
    for body in [
        "assert!(true);",
        "let _ = vec![1];",
        "let _ = matches! { 1, 1 };",
    ] {
        let source = format!("mod helpers {{ fn f() {{ {body} }} }}\nmod x;\n");
        let declared = loads(&top(), "d/m.rs", "d/m", &source, false);
        assert_eq!(
            declared.bare.iter().map(String::as_str).collect::<Vec<_>>(),
            ["d/m/x.rs", "d/m/x/mod.rs"],
            "{body}"
        );
        assert_eq!(declared.refusals, [], "{body}");
    }
    let unclosed = "mod helpers { fn f() { assert!(true;\nmod x;\n";
    let declared = loads(&top(), "d/m.rs", "d/m", unclosed, false);
    assert!(declared.bare.is_empty(), "{:?}", declared.bare);
    assert_eq!(
        messages(&declared.refusals),
        [format!(
            "d/m.rs:1: {}",
            crate::rust_tokens::read(unclosed)
                .expect_err("three brackets stay open")
                .reason()
        )]
    );
}

#[test]
fn a_bare_child_of_an_inline_module_stands_as_its_inline_module_does() {
    let include = "crates/kestrike/src/storage/nested/probe.rs";
    for (attribute, expected) in [("", (true, false)), ("#[cfg(test)]\n", (false, true))] {
        let parent = format!(
            "{}{attribute}mod nested {{\n    mod probe;\n}}\n",
            committed(STORAGE)
        );
        assert_eq!(
            standing(include, vec![(STORAGE, text(parent))]),
            (expected, vec![]),
            "{attribute:?}"
        );
    }
}

/// A path holder that cannot be read loses its path attributes without a refusal: the file only it
/// declares stands declared by no module file.
#[test]
fn an_unreadable_path_holder_declares_nothing() {
    let holder = "crates/kestrike/src/failover/reconcile_tests.rs";
    let moved = planted(
        STORAGE,
        "\nmod fill;\n",
        "\n#[path = \"fill_v2.rs\"]\nmod fill;\n",
    );
    let found = scope_messages(
        &top(),
        vec![(STORAGE, text(moved)), (holder, Plant::Refused)],
    );
    let head = format!("the kernel package includes {FILL} and no module file declares it");
    assert_eq!(
        found
            .iter()
            .filter(|message| message.starts_with(&head))
            .count(),
        1,
        "{found:?}"
    );
    assert!(
        !found.iter().any(|message| message.contains(holder)),
        "{found:?}"
    );
}

/// A kernel source named exactly `.rs` is a kernel text, while its includes stay unread: the
/// production file it includes is neither classified nor refused.
#[test]
fn a_source_named_dot_rs_is_a_kernel_text_with_unread_includes() {
    let scratch = planted_package(&[], Some(""));
    let package = package_of(&scratch);
    fs::write(
        package.join("src/.rs"),
        "#[path = \"../../../../../crates/kestrike/src/storage/slot.rs\"]\nmod s;\n",
    )
    .expect("the source is written");
    let kernels = kernel_texts(&package, &root_of(&scratch)).expect("the package reads");
    let read = reader(vec![]);
    let scope = scope_files(
        &package,
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    let slot = "crates/kestrike/src/storage/slot.rs";
    assert_eq!(
        (
            kernels.contains_key("src/.rs"),
            scope.included().iter().any(|path| path == slot),
            scope.refusals().is_empty()
        ),
        (true, false, true)
    );
}

/// Word characters on either side of `mod` among a macro's tokens make no keyword, and a macro nested
/// in another's tokens is refused once, on the outer macro's line.
#[test]
fn a_keyword_among_macro_tokens_needs_its_word_edges() {
    let edged = loads(
        &top(),
        "crates/kestrike/src/mod.rs",
        "crates/kestrike/src",
        "m!{ xmod modx \u{e9}mod mod\u{e9} }\n",
        false,
    );
    assert_eq!(
        (
            edged.bare.len(),
            edged.attributed.len(),
            edged.refusals.len()
        ),
        (0, 0, 0)
    );
    let nested = loads(
        &top(),
        "crates/kestrike/src/mod.rs",
        "crates/kestrike/src",
        "\nouter! {\n inner! { mod x; }\n}\n",
        false,
    );
    assert_eq!(
        (nested.bare.len(), messages(&nested.refusals)),
        (
            0,
            vec![format!("crates/kestrike/src/mod.rs:2: {MACRO_TOKENS}").as_str()]
        )
    );
}

#[test]
fn the_check_and_expect_readings_keep_their_delimiters() {
    let found = (
        c_literals("check![a, c\"x\"];"),
        c_literals("check!{a, c\"x\"};"),
        c_literals("check!(a, c\"x\");"),
    );
    let message = vec!["x".to_owned()];
    assert_eq!(found, (message.clone(), message.clone(), message));
    assert_eq!(c_literals("check!(a, c\"x\"];"), Vec::<String>::new());
    assert_eq!(
        diagnostic_sites("x.\x0c\nexpect(\"m\");\n"),
        [("m".to_owned(), 2)]
    );
    for mark in ['\u{200e}', '\u{200f}', '\u{85}', ' '] {
        assert_eq!(
            diagnostic_sites(&format!("let a = 1;\nvalue.{mark}\nexpect(\"m\");\n")),
            [("m".to_owned(), 3)],
            "{mark:?}"
        );
    }
}

/// A loom control of one record subtracts the same test listed under another record's tests.
#[test]
fn a_control_subtracts_across_every_loom_record() {
    let declared = json::parse(&committed("verification/genmc/expected.json"))
        .expect("the declaration parses");
    let litmus =
        json::parse(&committed("verification/rc11/expected.json")).expect("the litmus list parses");
    let records = json::parse(
        "{\"records\": [{\"job\": \"loom\", \"tests\": [\"t4\", \"t5\"]}, {\"job\": \"loom\", \"tests\": [\"t6\"], \"controls\": [{\"test\": \"t4\"}]}]}",
    )
    .expect("the records parse");
    let found = references(&declared, &litmus, &records, &top()).expect("the references read");
    let names = |set: Option<&std::collections::BTreeSet<Text>>| -> Vec<String> {
        set.expect("the lane exists")
            .iter()
            .map(Text::to_string)
            .collect()
    };
    assert_eq!(
        (names(found.positive("loom")), names(found.twins("loom"))),
        (
            vec!["t5".to_owned(), "t6".to_owned()],
            vec!["t4".to_owned()]
        )
    );
}

/// A root's `lib.rs` declares a crate file live, and a live declaration of a file's home outranks a
/// path attribute of another directory's source: each file stands as production with no refusal.
#[test]
fn a_root_and_a_live_home_declaration_make_production() {
    let planted_file = "crates/kestrike/src/planted.rs";
    let scratch = planted_package(&[planted_file], None);
    let read = reader(vec![(
        LIB,
        text(format!("{}\nmod planted;\n", committed(LIB))),
    )]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert_eq!(
        (
            scope.included().iter().any(|path| path == planted_file),
            scope.refusals()
        ),
        (true, &[][..])
    );
    let extra = "crates/kestrike/src/storage/extra.rs";
    let scratch = planted_package(&[extra], None);
    let holder = "crates/kestrike/src/failover/reconcile_tests.rs";
    fs::create_dir_all(root_of(&scratch).join("crates/kestrike/src/failover"))
        .expect("the holder's directory is made");
    let read = reader(vec![
        (STORAGE, text(format!("{}mod extra;\n", committed(STORAGE)))),
        (
            holder,
            text(format!(
                "{}\n#[path = \"../storage/extra.rs\"]\nmod decoy;\n",
                committed(holder)
            )),
        ),
    ]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert_eq!(
        (
            scope.included().iter().any(|path| path == extra),
            scope.refusals()
        ),
        (true, &[][..])
    );
}

/// A root that loads `storage.rs` by a path attribute makes that file the storage module: with the
/// storage module's own text there, the files it declares bare stand declared by no module file, since
/// they load from beside `storage.rs`.
#[test]
fn a_sibling_module_file_declares_from_its_own_directory() {
    let by_path = planted(
        TREE,
        "pub mod storage;",
        "#[path = \"storage.rs\"]\npub mod storage;",
    );
    let found = scope_messages(
        &top(),
        vec![
            (TREE, text(by_path)),
            ("crates/kestrike/src/storage.rs", text(committed(STORAGE))),
        ],
    );
    let head = format!("the kernel package includes {FILL} and no module file declares it");
    assert_eq!(
        found
            .iter()
            .filter(|message| message.starts_with(&head))
            .count(),
        1,
        "{found:?}"
    );
}

/// A header that is empty matches at each place its edges allow, and each match takes the next body.
#[test]
fn an_empty_header_takes_a_body_at_each_edge() {
    assert_eq!(
        crate::genmc::bodies("fn a() {x} fn b{y}", ""),
        ["{x}", "{x}", "{x}", "{y}"]
    );
}

/// A source path's empty and `.` components name nothing: `Cargo.toml/` and `Cargo.toml/.` read the file.
#[test]
fn a_source_path_reads_without_its_empty_components() {
    let file = read_decoded(&top(), "Cargo.toml").expect("the manifest reads");
    let found = (
        read_decoded(&top(), "Cargo.toml/").ok(),
        read_decoded(&top(), "Cargo.toml/.").ok(),
    );
    assert_eq!(found, (Some(file.clone()), Some(file)));
}

/// The declaration names the kernel package, read under the checkout root: a package of its own is
/// read, a source of it that is no UTF-8 cannot be read, a name `os.fsencode` refuses names no package,
/// and a surrogate escape names the directory of that byte.
#[test]
fn the_references_read_the_package_the_declaration_names() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("sources-references");
    fs::create_dir_all(scratch.0.join("selected/src")).expect("the package is made");
    fs::write(scratch.0.join("selected/src/chosen.rs"), "a\r\nb\n").expect("the source is written");
    let litmus = json::parse("{\"tests\": {}}").expect("the litmus list parses");
    let records = json::parse("{\"records\": []}").expect("the records parse");
    let declared = |package: &str| {
        json::parse(&format!(
            "{{\"package\": \"{package}\", \"cases\": {{}}, \"bindings\": []}}"
        ))
        .expect("the declaration parses")
    };
    let found = references(&declared("selected"), &litmus, &records, &scratch.0)
        .expect("the references read");
    assert_eq!(
        found.kernels(),
        &BTreeMap::from([("src/chosen.rs".to_owned(), "a\nb\n".to_owned())])
    );
    let empty = references(&declared("\\ud800"), &litmus, &records, &scratch.0)
        .expect("the references read");
    assert!(empty.kernels().is_empty());
    fs::create_dir_all(scratch.0.join(OsStr::from_bytes(b"\xff/src")))
        .expect("the byte directory is made");
    fs::write(scratch.0.join(OsStr::from_bytes(b"\xff/src/x.rs")), "x\n")
        .expect("the source is written");
    let escaped = references(&declared("\\udcff"), &litmus, &records, &scratch.0)
        .expect("the references read");
    assert_eq!(escaped.kernels().keys().collect::<Vec<_>>(), ["src/x.rs"]);
    fs::write(scratch.0.join("selected/src/chosen.rs"), b"\xff\n").expect("the source is written");
    let error = references(&declared("selected"), &litmus, &records, &scratch.0)
        .expect_err("the source is no UTF-8");
    assert!(
        matches!(error, super::ReferenceError::Kernel(ref error) if error.kind() == io::ErrorKind::InvalidData),
        "{error}"
    );
    let package = scratch.0.join("selected");
    assert_eq!(
        (
            kernel_texts(&package, &scratch.0)
                .map_err(|error| error.kind())
                .err(),
            crate::genmc::package_sources(&package, &scratch.0)
                .map_err(|error| error.kind())
                .err()
        ),
        (
            Some(io::ErrorKind::InvalidData),
            Some(io::ErrorKind::InvalidData)
        )
    );
}

/// A reader of the files under `root` that keeps each path it is asked for in `asked`.
fn spying<'a>(
    root: &'a Path,
    asked: &'a std::cell::RefCell<Vec<String>>,
) -> impl Fn(&str) -> io::Result<String> + 'a {
    move |path: &str| {
        asked.borrow_mut().push(path.to_owned());
        read_decoded(root, path)
    }
}

/// A path attribute whose target is absolute or climbs out of the checkout, and a crate source that is
/// a link to a file outside the checkout, are refused before the read: the model source lookup, given a
/// plain reader, returns the refusal, which names the attribute as its module file wrote it or the link
/// by its path, and the reader is never asked for the file. In each control the same declaration names a
/// file inside the checkout, which the reader is asked for and which is the model source.
#[test]
fn a_tracked_path_or_link_out_of_the_checkout_is_refused_unread() {
    let scratch = Scratch::new("sources-outside");
    let root = scratch.0.join("top");
    let crate_dir = root.join(super::CRATE);
    fs::create_dir_all(crate_dir.join("inside")).expect("the crate is made");
    fs::create_dir_all(scratch.0.join("outside")).expect("the outside is made");
    let outside = scratch.0.join("outside/m.rs");
    let outside_file = outside.clone();
    fs::write(&outside, "// outside\n").expect("the file is written");
    fs::write(crate_dir.join("inside/m.rs"), "// inside\n").expect("the file is written");
    written(&crate_dir, &[("lib.rs", SPLICE)]);
    let absolute = outside.display().to_string();
    let module = "crates/kestrike/src/mod.rs";
    let link = "crates/kestrike/src/m.rs";
    let inside = "crates/kestrike/src/inside/m.rs";
    // (label, the root module's text, the link's target, the refusal, the control's module text, the
    // control's link target, the control's model source by the name the compiler records and by the
    // path the reader is asked for)
    type Row<'r> = (
        &'r str,
        String,
        Option<&'r Path>,
        String,
        &'r str,
        Option<&'r Path>,
        (&'r str, &'r str),
    );
    let inside_file = crate_dir.join("inside/m.rs");
    let rows: [Row<'_>; 4] = [
        (
            "an absolute target",
            format!("#[path = \"{absolute}\"]\nmod m;\n"),
            None,
            format!(
                "{module}:1: the target {absolute} of the path attribute '{absolute}' is absolute"
            ),
            "#[path = \"inside/m.rs\"]\nmod m;\n",
            None,
            (inside, inside),
        ),
        (
            "a target that climbs out",
            "\n#[path = \"../../../../outside/m.rs\"]\nmod m;\n".to_owned(),
            None,
            format!(
                "{module}:2: the target ../outside/m.rs of the path attribute \
                 '../../../../outside/m.rs' holds a .. component"
            ),
            "\n#[path = \"../src/inside/m.rs\"]\nmod m;\n",
            None,
            ("crates/kestrike/src/../src/inside/m.rs", inside),
        ),
        (
            "a linked crate source",
            "mod m;\n".to_owned(),
            Some(&outside),
            format!("{link} leaves the checkout through a link"),
            "mod m;\n",
            Some(&inside_file),
            (link, link),
        ),
        (
            "a path attribute that names a link",
            "#[path = \"m.rs\"]\nmod m;\n".to_owned(),
            Some(&outside),
            format!(
                "{module}:1: the target {link} of the path attribute 'm.rs' leaves the checkout \
                 through a link"
            ),
            "#[path = \"m.rs\"]\nmod m;\n",
            Some(&inside_file),
            (link, link),
        ),
    ];
    for (label, text, target, refusal, control, control_target, (name, asked_for)) in rows {
        let arrange = |text: &str, target: Option<&Path>| {
            fs::write(crate_dir.join("mod.rs"), text).expect("the module is written");
            let _ = fs::remove_file(crate_dir.join("m.rs"));
            if let Some(target) = target {
                symlink(target, crate_dir.join("m.rs")).expect("the link is made");
            }
        };
        arrange(&text, target);
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&root, &asked);
        let outside = super::module_file("m::t", &root, &read).expect_err(label);
        assert_eq!(outside.to_string(), refusal, "{label}");
        let read_first = asked.borrow();
        assert_eq!(read_first[0], module, "{label}");
        assert!(
            read_first[1..].iter().all(|path| path == LIB),
            "{label}: only the root and its wrapper are read"
        );
        drop(read_first);
        arrange(control, control_target);
        asked.borrow_mut().clear();
        assert_eq!(
            super::module_file("m::t", &root, &read).expect(label),
            Some((name.to_owned(), "// inside\n".to_owned())),
            "{label}"
        );
        assert!(
            asked.borrow().iter().any(|path| path == asked_for),
            "{label}"
        );
    }
    let _ = fs::remove_file(crate_dir.join("m.rs"));

    // A directory link before a `..`: the compiler opens the link's target first, so the attribute's
    // file is the one beside that target, and the file of the same collapsed name in the crate is a
    // lookalike that is never asked for.
    fs::create_dir_all(crate_dir.join("inside/deep")).expect("the directory is made");
    fs::write(crate_dir.join("m.rs"), "// lookalike\n").expect("the lookalike is written");
    fs::write(
        crate_dir.join("mod.rs"),
        "#[path = \"hop/../m.rs\"]\nmod m;\n",
    )
    .expect("the module is written");
    let asked = std::cell::RefCell::new(Vec::new());
    let read = spying(&root, &asked);
    symlink(scratch.0.join("outside"), crate_dir.join("hop")).expect("the link is made");
    let outside = super::module_file("m::t", &root, &read).expect_err("the hop leaves");
    assert_eq!(
        outside.to_string(),
        format!(
            "{module}:1: the target {link} of the path attribute 'hop/../m.rs' leaves the checkout \
             through a link"
        )
    );
    assert_eq!(*asked.borrow(), [module], "the lookalike is not read");
    fs::remove_file(crate_dir.join("hop")).expect("the link is removed");
    symlink("inside/deep", crate_dir.join("hop")).expect("the link is made");
    let hopped = "crates/kestrike/src/hop/../m.rs";
    asked.borrow_mut().clear();
    assert_eq!(
        super::module_file("m::t", &root, &read).expect("the hop stays inside"),
        Some((hopped.to_owned(), "// inside\n".to_owned())),
        "the file beside the link's target, not the lookalike"
    );
    assert_eq!(*asked.borrow(), [module, LIB, inside, inside]);
    fs::remove_file(crate_dir.join("hop")).expect("the link is removed");

    // The same attribute with `hop` a link to a directory whose name is no UTF-8: the compiler opens
    // the file beside that directory, which no repository path names, so the attribute is refused and
    // the lookalike is not read in its place. The control is the link to `inside/deep` above.
    let unnamed = crate_dir.join(std::ffi::OsStr::from_bytes(b"\xff"));
    fs::create_dir_all(unnamed.join("deep")).expect("the directory is made");
    fs::write(unnamed.join("m.rs"), "// the file the compiler opens\n").expect("written");
    symlink(unnamed.join("deep"), crate_dir.join("hop")).expect("the link is made");
    asked.borrow_mut().clear();
    let outside = super::module_file("m::t", &root, &read).expect_err("the place has no name");
    assert_eq!(
        outside.to_string(),
        format!(
            "{module}:1: the target {link} of the path attribute 'hop/../m.rs' cannot be followed \
             to a place under the checkout"
        )
    );
    assert_eq!(*asked.borrow(), [module], "the lookalike is not read");
    fs::remove_file(crate_dir.join("hop")).expect("the link is removed");
    fs::remove_file(crate_dir.join("m.rs")).expect("the lookalike is removed");

    // A target whose text climbs out of the checkout is decided by its walk: through `hop`, a link to
    // a directory one level down, the walk leaves the checkout and the attribute is refused by its
    // `..` components. Through a link five levels down the same text stays in the crate, which the
    // case of the files the compiler opens holds.
    fs::write(
        crate_dir.join("mod.rs"),
        "#[path = \"hop/../../../../../model.rs\"]\nmod m;\n",
    )
    .expect("the module is written");
    symlink("inside", crate_dir.join("hop")).expect("the link is made");
    asked.borrow_mut().clear();
    let outside = super::module_file("m::t", &root, &read).expect_err("the walk leaves");
    assert_eq!(
        outside.to_string(),
        format!(
            "{module}:1: the target ../model.rs of the path attribute \
             'hop/../../../../../model.rs' holds a .. component"
        )
    );
    assert_eq!(*asked.borrow(), [module]);
    fs::remove_file(crate_dir.join("hop")).expect("the link is removed");

    // Two attributes of one file that collapse to one target: the refusal names the attribute of the
    // module the test's path names, by its own line and spelling.
    fs::write(
        crate_dir.join("mod.rs"),
        "#[path = \"../../../../outside/m.rs\"]\nmod a;\n#[path = \"./../../../../outside/m.rs\"]\nmod b;\n",
    )
    .expect("the module is written");
    let outside = super::module_file("b::t", &root, &read).expect_err("the target climbs out");
    assert_eq!(
        outside.to_string(),
        format!(
            "{module}:3: the target ../outside/m.rs of the path attribute \
             './../../../../outside/m.rs' holds a .. component"
        )
    );

    // A module file that is a link loop is no file, and the lookup goes on to `m/mod.rs`; a link that
    // leaves the checkout is refused though that file stands.
    fs::create_dir_all(crate_dir.join("m")).expect("the directory is made");
    fs::write(crate_dir.join("m/mod.rs"), "// the directory module\n").expect("written");
    fs::write(crate_dir.join("mod.rs"), "mod m;\n").expect("the module is written");
    symlink("m.rs/../../../../../outside/m.rs", crate_dir.join("m.rs")).expect("the loop is made");
    assert!(crate::paths::within(&root, &crate_dir.join("m.rs")).is_ok());
    assert_eq!(
        super::module_file("m::t", &root, &read).expect("a loop is no path out"),
        Some((
            "crates/kestrike/src/m/mod.rs".to_owned(),
            "// the directory module\n".to_owned()
        ))
    );
    fs::remove_file(crate_dir.join("m.rs")).expect("the loop is removed");
    symlink(&outside_file, crate_dir.join("m.rs")).expect("the link is made");
    assert_eq!(
        super::module_file("m::t", &root, &read)
            .expect_err("the link leaves")
            .to_string(),
        format!("{link} leaves the checkout through a link")
    );
}

/// The walk of the crate's path holders refuses a crate source that is a link to a file outside the
/// tree before it reads it: the reader is never asked for the link, and the classification ends with
/// the refusal, its reader asked for the one source the walk lists ahead of the link and for nothing
/// else. Links to out-of-tree directories and missing out-of-tree targets trigger the same
/// refusal. Each control changes the link's target to a file inside the tree: one with the same
/// text under the source directory, and one beside the crate whose path attribute names an
/// absolute target. For both, `scope_files` succeeds, `path_holders` returns only
/// `crates/kestrike/src/inside/held.rs`, and both readers receive requests only for that path
/// and the root `mod.rs`.
#[test]
fn a_crate_link_out_of_the_tree_ends_the_classification_unread() {
    let scratch = Scratch::new("sources-outside-holder");
    let root = scratch.0.join("top");
    let crate_dir = root.join(super::CRATE);
    fs::create_dir_all(crate_dir.join("inside")).expect("the crate is made");
    fs::create_dir_all(root.join("package")).expect("the package is made");
    fs::create_dir_all(scratch.0.join("outside-dir")).expect("the directory is made");
    let holder = "#[path = \"x.rs\"]\nmod x;\n";
    fs::write(scratch.0.join("outside.rs"), holder).expect("the file is written");
    fs::write(crate_dir.join("inside/held.rs"), holder).expect("the file is written");
    fs::write(crate_dir.join("mod.rs"), "").expect("the root is written");
    let absolute = "#[path = \"/nowhere/x.rs\"]\nmod x;\n";
    fs::write(root.join("beside.rs"), absolute).expect("the file is written");
    let link = "crates/kestrike/src/m.rs";
    let refusal = format!("{link} leaves the checkout through a link");
    let classify = |target: &Path| {
        let _ = fs::remove_file(crate_dir.join("m.rs"));
        symlink(target, crate_dir.join("m.rs")).expect("the link is made");
        let opened = std::cell::RefCell::new(Vec::new());
        let holders = path_holders(&root, &spying(&root, &opened));
        let holders = holders.map_err(|error| error.to_string());
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&root, &asked);
        let scope = scope_files(&root.join("package"), &root, &read, &root, &package_sources);
        let scope = scope.map(|_| ()).map_err(|error| error.to_string());
        (holders, opened.into_inner(), scope, asked.borrow().clone())
    };
    let ahead = "crates/kestrike/src/inside/held.rs";
    for target in ["outside.rs", "outside-dir", "missing.rs"] {
        let (holders, opened, scope, asked) = classify(&scratch.0.join(target));
        assert_eq!(holders, Err(refusal.clone()), "{target}");
        assert_eq!(opened, [ahead], "{target}: the link is not read");
        assert_eq!(scope, Err(refusal.clone()), "{target}");
        assert_eq!(asked, [ahead], "{target}: no holder is read again");
    }
    let read = [ahead, "crates/kestrike/src/mod.rs"];
    for target in [crate_dir.join("inside/held.rs"), root.join("beside.rs")] {
        let (holders, opened, scope, asked) = classify(&target);
        let label = target.display();
        assert_eq!(holders, Ok(vec![ahead.to_owned()]), "{label}");
        assert_eq!(opened, read, "{label}: the walk asks for no link");
        assert_eq!(scope, Ok(()), "{label}");
        assert_eq!(asked, read, "{label}: the classification asks for no link");
    }
}

/// The crate's source directory and the kernel package are held to the checkout before they are listed:
/// a link at `crates/kestrike/src`, at a directory above it, or at the package's path that leads to a
/// directory outside the checkout is refused by its own name, though that directory holds no Rust
/// source a later check could refuse. In the control each link leads to a directory inside the
/// checkout, and the walks list it.
#[test]
fn a_linked_source_directory_out_of_the_checkout_is_refused_before_it_is_listed() {
    let scratch = Scratch::new("sources-outside-directory");
    let root = scratch.0.join("top");
    fs::create_dir_all(root.join("real/kestrike/src")).expect("the crate is made");
    fs::create_dir_all(root.join("real-package/src")).expect("the package is made");
    fs::create_dir_all(scratch.0.join("outside/kestrike/src")).expect("the outside is made");
    fs::write(scratch.0.join("outside/notes.txt"), "").expect("the file is written");
    let holders = |target: &Path| {
        let _ = fs::remove_file(root.join("crates"));
        symlink(target, root.join("crates")).expect("the link is made");
        path_holders(&root, &|path| read_decoded(&root, path)).map_err(|error| error.to_string())
    };
    assert_eq!(
        holders(&scratch.0.join("outside")),
        Err("crates/kestrike/src leaves the checkout through a link".to_owned())
    );
    assert_eq!(holders(Path::new("real")), Ok(Vec::new()));
    let walks = |target: &Path| {
        let _ = fs::remove_file(root.join("package"));
        symlink(target, root.join("package")).expect("the link is made");
        [
            kernel_texts(&root.join("package"), &root).map(|_| ()),
            package_sources(&root.join("package"), &root).map(|_| ()),
        ]
        .map(|walked| walked.map_err(|error| error.to_string()))
    };
    for walked in walks(&scratch.0.join("outside")) {
        assert_eq!(
            walked,
            Err("package leaves the checkout through a link".to_owned())
        );
    }
    assert_eq!(walks(Path::new("real-package")), [Ok(()), Ok(())]);
}

/// A module file that the classification looks for by a path attribute's name, and that no walk lists,
/// is read where it stands under the checkout: `gen.inc`, which a root's path attribute names, is a link
/// to a file outside the checkout, and the classification of a file the kernel package includes from
/// that directory ends with the refusal of the link, the reader never asked for it. In the control the
/// link names a file inside the checkout, the reader is asked for it and the classification completes.
/// The classification ends at that refusal: the package's walk, which would fail, is not reached where a
/// holder is refused first, at the request the walk of the crate's sources makes for it or at the one
/// the classification makes once that walk has read it.
#[test]
fn a_module_file_the_classification_names_is_refused_outside_the_checkout() {
    let scratch = Scratch::new("sources-outside-module");
    let root = scratch.0.join("top");
    let crate_dir = root.join(super::CRATE);
    fs::create_dir_all(&crate_dir).expect("the crate is made");
    fs::create_dir_all(root.join("package/src")).expect("the package is made");
    fs::write(scratch.0.join("outside.inc"), "mod held;\n").expect("the file is written");
    fs::write(crate_dir.join("inside.inc"), "mod held;\n").expect("the file is written");
    fs::write(crate_dir.join("held.rs"), "").expect("the file is written");
    fs::write(
        crate_dir.join("mod.rs"),
        "#[path = \"gen.inc\"]\nmod generated;\nmod held;\n",
    )
    .expect("the root is written");
    fs::write(
        root.join("package/src/k.rs"),
        "#[path = \"../../crates/kestrike/src/held.rs\"]\nmod held;\n",
    )
    .expect("the kernel is written");
    let link = "crates/kestrike/src/gen.inc";
    let classify = |target: &Path| {
        let _ = fs::remove_file(crate_dir.join("gen.inc"));
        symlink(target, crate_dir.join("gen.inc")).expect("the link is made");
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&root, &asked);
        let scope = scope_files(&root.join("package"), &root, &read, &root, &package_sources);
        let scope = scope.map_err(|error| {
            assert!(crate::paths::Outside::of(&error).is_some(), "{error}");
            error.to_string()
        });
        (scope, asked.borrow().clone())
    };
    let (scope, asked) = classify(&scratch.0.join("outside.inc"));
    assert_eq!(
        scope.map(|_| ()),
        Err(format!(
            "crates/kestrike/src/mod.rs:1: the target {link} of the path attribute 'gen.inc' \
             leaves the checkout through a link"
        ))
    );
    assert!(!asked.iter().any(|path| path == link), "{asked:?}");
    let (scope, asked) = classify(&crate_dir.join("inside.inc"));
    let scope = scope.expect("the classification completes");
    assert_eq!(scope.included(), ["crates/kestrike/src/held.rs"]);
    assert!(asked.iter().any(|path| path == link), "{asked:?}");

    let walked = std::cell::Cell::new(false);
    let failing = |_: &Path, _: &Path| {
        walked.set(true);
        Err(io::Error::other("the walk fails"))
    };
    let refused = crate::paths::confined(&root, Path::new("/elsewhere"))
        .expect_err("an absolute path")
        .into_error()
        .to_string();
    for from in [1, 2] {
        let requests = std::cell::Cell::new(0);
        let refusing = |path: &str| {
            if path == "crates/kestrike/src/mod.rs" {
                requests.set(requests.get() + 1);
            }
            if path == "crates/kestrike/src/mod.rs" && requests.get() >= from {
                Err(crate::paths::confined(&root, Path::new("/elsewhere"))
                    .expect_err("an absolute path")
                    .into_error())
            } else {
                read_decoded(&root, path)
            }
        };
        let found = scope_files(&root.join("package"), &root, &refusing, &root, &failing)
            .expect_err("the refusal or the package walk ends the classification");
        if from == 1 {
            assert_eq!(found.to_string(), refused, "from request {from}");
            assert!(!walked.get(), "the classification ended at the refusal");
        } else {
            assert_eq!(found.to_string(), "the walk fails", "from request {from}");
            assert!(
                walked.get(),
                "the classification went on to the package walk"
            );
        }
        assert_eq!(requests.get(), 1, "the source is asked for once");
    }
}

#[test]
fn a_module_file_the_reader_refuses_names_no_module_file() {
    let scratch = Scratch::new("sources-refused-names");
    let root = scratch.0.join("top");
    let crate_dir = root.join(super::CRATE);
    let holderless = scratch.0.join("holderless");
    fs::create_dir_all(&crate_dir).expect("the crate is made");
    fs::create_dir_all(holderless.join(super::CRATE)).expect("the tree is made");
    fs::create_dir_all(root.join("package/src")).expect("the package is made");
    fs::write(scratch.0.join("outside.inc"), "mod held;\n").expect("the file is written");
    symlink(scratch.0.join("outside.inc"), crate_dir.join("gen.inc")).expect("the link is made");
    fs::write(crate_dir.join("held.rs"), "").expect("the file is written");
    fs::write(
        root.join("package/src/k.rs"),
        "#[path = \"../../crates/kestrike/src/held.rs\"]\nmod held;\n",
    )
    .expect("the kernel is written");
    let link = "crates/kestrike/src/gen.inc";
    let classify = |file: &str, text: &str, tree: &Path| {
        fs::write(crate_dir.join(file), text).expect("the module is written");
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&root, &asked);
        let scope = scope_files(&root.join("package"), &root, &read, tree, &package_sources)
            .map(|scope| {
                let refusals: Vec<String> = scope
                    .refusals()
                    .iter()
                    .map(|refusal| refusal.message().to_owned())
                    .collect();
                (refusals, scope.included().to_vec())
            })
            .map_err(|error| error.to_string());
        let asked = asked.borrow().clone();
        (scope, asked)
    };
    let sentence = |file: &str, text: &str| {
        let refusal = crate::rust_tokens::read(text).expect_err("the comment stays open");
        format!(
            "{}/{file}:{}: {}",
            super::CRATE,
            refusal.line(),
            refusal.reason()
        )
    };
    let root_text =
        |end: &str| format!("#[path = \"gen.inc\"]\nmod generated;\nmod held;\n{end}\n");
    let open = root_text("/* open");
    let (scope, _) = classify("mod.rs", &open, &holderless);
    assert_eq!(scope, Ok((vec![sentence("mod.rs", &open)], Vec::new())));
    let (scope, _) = classify("mod.rs", &root_text("// open"), &holderless);
    assert_eq!(
        scope,
        Err(format!(
            "crates/kestrike/src/mod.rs:1: the target {link} of the path attribute 'gen.inc' \
             leaves the checkout through a link"
        ))
    );

    fs::write(crate_dir.join("mod.rs"), "mod held;\n").expect("the root is written");
    let open = "#[path = \"gen.inc\"]\nmod generated;\n/* open\n";
    let (scope, _) = classify("holder.rs", open, &root);
    assert_eq!(
        scope,
        Ok((
            vec![sentence("holder.rs", open)],
            vec!["crates/kestrike/src/held.rs".to_owned()]
        ))
    );
    let (scope, _) = classify(
        "holder.rs",
        "#[path = \"gen.inc\"]\nmod generated;\n// open\n",
        &root,
    );
    assert_eq!(
        scope,
        Err(format!(
            "crates/kestrike/src/holder.rs:1: the target {link} of the path attribute 'gen.inc' \
             leaves the checkout through a link"
        ))
    );

    fs::write(crate_dir.join("mod.rs"), "").expect("the root is written");
    let (scope, _) = classify(
        "holder.rs",
        "#[path = \"absent.inc\"]\nmod absent;\n/* open\n",
        &root,
    );
    let roots = ["mod.rs", "lib.rs", "main.rs"].map(|file| format!("'{}/{file}'", super::CRATE));
    assert_eq!(
        scope,
        Ok((
            vec![format!(
                "the kernel package includes crates/kestrike/src/held.rs and no module file \
                 declares it through declarations that reach the crate root; searched [{}, \
                 'crates/kestrike/src/absent.inc'] and the crate's path attributes",
                roots.join(", ")
            )],
            Vec::new()
        ))
    );
}

/// A path attribute whose target ends in `..` names no module file: the classification asks for no
/// `<directory>/..`, and a crate source that holds one, in a comment or in code, leaves the report as it
/// is without it.
#[test]
fn a_path_attribute_that_ends_in_a_parent_step_names_no_module_file() {
    let scratch = Scratch::new("sources-parent-name");
    let root = scratch.0.join("top");
    let crate_dir = root.join(super::CRATE);
    fs::create_dir_all(crate_dir.join("sub")).expect("the crate is made");
    fs::create_dir_all(root.join("package/src")).expect("the package is made");
    fs::write(crate_dir.join("sub/held.rs"), "").expect("the file is written");
    fs::write(crate_dir.join("sub/mod.rs"), "mod held;\n").expect("the file is written");
    fs::write(
        root.join("package/src/k.rs"),
        "#[path = \"../../crates/kestrike/src/sub/held.rs\"]\nmod held;\n",
    )
    .expect("the kernel is written");
    let classify = |holder: &str| {
        fs::write(crate_dir.join("mod.rs"), format!("mod sub;\n{holder}"))
            .expect("the root is written");
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&root, &asked);
        let scope = scope_files(&root.join("package"), &root, &read, &root, &package_sources)
            .expect("the classification completes");
        (
            scope.included().to_vec(),
            messages(scope.refusals())
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
            asked.borrow().clone(),
        )
    };
    let plain = classify("");
    for holder in [
        "/* #[path = \"..\"]\nmod up; */\n",
        "#[path = \"sub/..\"]\nmod up;\n",
    ] {
        let (included, refusals, asked) = classify(holder);
        assert_eq!((&included, &refusals), (&plain.0, &plain.1), "{holder}");
        assert!(
            !asked.iter().any(|path| path.ends_with("..")),
            "{holder}: {asked:?}"
        );
    }
    assert_eq!(plain.0, ["crates/kestrike/src/sub/held.rs"]);
}

/// A file of the kernel package that is a link to a file outside the checkout is refused in the walk,
/// before the read, by the kernel texts and by the package's source list: the linked file holds bytes
/// that are no UTF-8, which a read would report, and each walk returns the refusal that names the link
/// by its path under the checkout. In the control the same link names those bytes inside the checkout,
/// and each walk reads them and reports them.
#[test]
fn a_package_link_out_of_the_checkout_is_refused_in_the_walk() {
    let scratch = Scratch::new("sources-outside-package");
    let root = scratch.0.join("top");
    let package = root.join("package");
    fs::create_dir_all(package.join("src")).expect("the package is made");
    fs::create_dir_all(root.join("elsewhere")).expect("the checkout is made");
    fs::write(scratch.0.join("outside.rs"), b"\xff\n").expect("the file is written");
    fs::write(root.join("elsewhere/in.rs"), b"\xff\n").expect("the file is written");
    let walks = |target: &Path| {
        let _ = fs::remove_file(package.join("src/out.rs"));
        symlink(target, package.join("src/out.rs")).expect("the link is made");
        [
            kernel_texts(&package, &root).map(|_| ()),
            package_sources(&package, &root).map(|_| ()),
        ]
        .map(|walked| {
            let error = walked.expect_err("the walk stops");
            let outside = crate::paths::Outside::of(&error).is_some();
            (outside, error.kind(), error.to_string())
        })
    };
    for (outside, kind, sentence) in walks(&scratch.0.join("outside.rs")) {
        assert!(outside, "{sentence}");
        assert_eq!(kind, io::ErrorKind::InvalidInput);
        assert_eq!(
            sentence,
            "package/src/out.rs leaves the checkout through a link"
        );
    }
    for (outside, kind, sentence) in walks(&root.join("elsewhere/in.rs")) {
        assert!(!outside, "{sentence}");
        assert_eq!(kind, io::ErrorKind::InvalidData, "{sentence}");
    }
    for target in ["missing.rs", "directory"] {
        fs::create_dir_all(scratch.0.join("directory")).expect("the directory is made");
        for (outside, _, sentence) in walks(&scratch.0.join(target)) {
            assert!(outside, "{target}: {sentence}");
            assert_eq!(
                sentence,
                "package/src/out.rs leaves the checkout through a link"
            );
        }
    }
    // The refusal names the first link out in the order of the paths, and comes before any read: the
    // source `src/a.rs`, which stands before both links, holds bytes a read would report.
    fs::write(package.join("src/a.rs"), b"\xff\n").expect("the source is written");
    symlink(scratch.0.join("outside.rs"), package.join("src/b.rs")).expect("the link is made");
    for (outside, _, sentence) in walks(&scratch.0.join("outside.rs")) {
        assert!(outside, "{sentence}");
        assert_eq!(
            sentence,
            "package/src/b.rs leaves the checkout through a link"
        );
    }
    fs::remove_file(package.join("src/a.rs")).expect("the source is removed");
    fs::remove_file(package.join("src/b.rs")).expect("the link is removed");
    fs::remove_file(package.join("src/out.rs")).expect("the link is removed");
    fs::write(package.join("Cargo.lock"), "").expect("the file is written");
    symlink(scratch.0.join("outside.rs"), package.join("target")).expect("the link is made");
    assert!(kernel_texts(&package, &root).expect("reads").is_empty());
    let _ = fs::remove_file(package.join("Cargo.lock"));
    symlink(scratch.0.join("outside.rs"), package.join("Cargo.lock")).expect("the link is made");
    assert!(kernel_texts(&package, &root).expect("reads").is_empty());
    let error = package_sources(&package, &root).expect_err("the walk stops");
    assert_eq!(
        error.to_string(),
        "package/Cargo.lock leaves the checkout through a link"
    );
}

/// A declared kernel package that is absolute, holds a `..` component or is a link out of the checkout
/// is refused before its directory is read: the directory outside holds a source that is no UTF-8,
/// which a read would report, and the references end with the refusal that names the package as the
/// declaration wrote it. In the control the declaration names a package inside the checkout with the
/// same source, which is read and reported.
#[test]
fn a_declared_package_out_of_the_checkout_is_refused_unread() {
    let scratch = Scratch::new("sources-outside-declared");
    let root = scratch.0.join("top");
    for directory in [root.join("inside/src"), scratch.0.join("sibling/src")] {
        fs::create_dir_all(&directory).expect("the package is made");
        fs::write(directory.join("a.rs"), b"\xff\n").expect("the source is written");
    }
    symlink(scratch.0.join("sibling"), root.join("linked")).expect("the link is made");
    let litmus = json::parse("{\"tests\": {}}").expect("the litmus list parses");
    let records = json::parse("{\"records\": []}").expect("the records parse");
    let read = |package: &str| {
        let mut declared = json::parse("{\"cases\": {}, \"bindings\": []}").expect("parses");
        let Value::Object(object) = &mut declared else {
            panic!("the declaration is an object");
        };
        object.insert("package", Value::String(Text::from(package)));
        references(&declared, &litmus, &records, &root).expect_err("the package is not read")
    };
    let absolute = scratch.0.join("sibling").display().to_string();
    for (package, reason) in [
        ("../sibling", "holds a .. component"),
        ("inside/../inside", "holds a .. component"),
        ("..", "holds a .. component"),
        (absolute.as_str(), "is absolute"),
        ("linked", "leaves the checkout through a link"),
    ] {
        let error = read(package);
        assert!(error.is_outside(), "{package}: {error}");
        assert_eq!(
            error.to_string(),
            format!(
                "the GenMC declaration's package {} {reason}",
                Text::from(package).repr()
            )
        );
    }
    // A package whose text holds a lone surrogate has no form as a path, and its spelling still decides.
    for (package, shown, reason) in [
        ("../\\ud800", "'../\\ud800'", "holds a .. component"),
        ("/\\ud800", "'/\\ud800'", "is absolute"),
    ] {
        let declared = json::parse(&format!(
            "{{\"package\": \"{package}\", \"cases\": {{}}, \"bindings\": []}}"
        ))
        .expect("the declaration parses");
        let error = references(&declared, &litmus, &records, &root).expect_err("refused");
        assert!(error.is_outside(), "{package}: {error}");
        assert_eq!(
            error.to_string(),
            format!("the GenMC declaration's package {shown} {reason}")
        );
    }
    let error = read("inside");
    assert!(!error.is_outside(), "{error}");
    assert!(
        matches!(error, super::ReferenceError::Kernel(ref error) if error.kind() == io::ErrorKind::InvalidData),
        "{error}"
    );
}

/// The catalog check's count of a failure's `check!` messages and the judge's `check_line` read one text
/// of a kernel file, its bytes as they decode: a lone carriage return ends no line there, so a check
/// that follows one inside a line comment is no invocation for either, and with a line feed in its place
/// both find the one invocation. The kernel texts keep reading a carriage return as a line end.
#[test]
fn the_check_messages_and_the_check_line_read_one_text_of_a_kernel() {
    let scratch = Scratch::new("sources-messages");
    let root = scratch.0.join("top");
    fs::create_dir_all(root.join("verification/genmc")).expect("the checkout is made");
    fs::create_dir_all(root.join("package/src")).expect("the package is made");
    fs::write(
        root.join("verification/genmc/expected.json"),
        "{\"package\": \"package\"}",
    )
    .expect("the declaration is written");
    let litmus = json::parse("{\"tests\": {}}").expect("the litmus list parses");
    let records = json::parse("{\"records\": []}").expect("the records parse");
    let declared = json::parse("{\"package\": \"package\", \"cases\": {}, \"bindings\": []}")
        .expect("the declaration parses");
    let file = json::parse("{\"file\": \"src/k.rs\"}").expect("JSON");
    let read = |kernel: &str| {
        fs::write(root.join("package/src/k.rs"), kernel).expect("the kernel is written");
        let found = references(&declared, &litmus, &records, &root).expect("the references read");
        let line = crate::genmc::case::check_line(&root, &file, &Value::String("m".into()));
        (
            found.messages("src/k.rs").to_vec(),
            found.kernels()["src/k.rs"].clone(),
            line.map_err(|error| error.to_string()),
        )
    };
    let (messages, text, line) = read("// note\rcheck!(a, c\"m\");\n");
    assert_eq!(messages, Vec::<String>::new());
    assert_eq!(text, "// note\ncheck!(a, c\"m\");\n");
    assert_eq!(
        line,
        Err("the check 'm' is the message of 0 check! invocations in src/k.rs".to_owned())
    );
    let (messages, _, line) = read("// note\ncheck!(a, c\"m\");\n");
    assert_eq!((messages, line), (vec!["m".to_owned()], Ok(2)));
    let (messages, _, line) = read("let q = '\r';\r\ncheck!(a, c\"m\");\n");
    assert_eq!((messages, line), (vec!["m".to_owned()], Ok(2)));
}

/// The model source's path is the file its test path reaches: the parent that opens an inline module,
/// a path declaration's target, a bare declaration's file, and a moved declaration's new target.
/// The path declaration's test has no model source while [`CLIENT`] holds `thread_local!`, an opaque
/// macro invocation, among its items.
#[test]
fn a_model_source_names_the_file_it_reaches() {
    assert_eq!(module_file(ROUTE_MODEL, &reader(vec![])), None);
    let moved = planted(
        STORAGE,
        "\nmod fill_model;\n",
        "\n#[path = \"fill_model_v2.rs\"]\nmod fill_model;\n",
    );
    let live = "crates/kestrike/src/storage/fill_model_v2.rs";
    let rows: [(&str, Plants<'_>, &str, &str); 4] = [
        (
            "an inline module",
            vec![],
            "storage::readiness::authority_model::withdrawal_and_serving_publication_preserve_both_word_fields",
            "crates/kestrike/src/storage/readiness.rs",
        ),
        (
            "a path declaration",
            vec![(CLIENT, client_without_invocation())],
            ROUTE_MODEL,
            "crates/kestrike/src/net/client/route_model.rs",
        ),
        (
            "a bare declaration",
            vec![],
            FILL_MODEL,
            "crates/kestrike/src/storage/fill_model.rs",
        ),
        (
            "a moved declaration",
            vec![
                (STORAGE, text(moved)),
                (live, text("// The live model.\n".to_owned())),
            ],
            FILL_MODEL,
            live,
        ),
    ];
    for (label, plants, test, path) in rows {
        let read = reader(plants);
        assert_eq!(
            module_file(test, &read).map(|(found, _)| found).as_deref(),
            Some(path),
            "{label}"
        );
    }
}

/// The kernel texts of a planted package: its `.rs` files with `\r\n` read as `\n`, a directory named
/// like a source, other files and build state aside.
#[test]
fn the_kernel_texts_are_the_packages_sources() {
    let scratch = Scratch::new("sources-kernels");
    let package = scratch.0.join("package");
    for directory in ["ops/src", "spare.rs", "target"] {
        fs::create_dir_all(package.join(directory)).expect("the directory is made");
    }
    fs::write(package.join("build.rs"), "fn main() {}\r\n").expect("the source is written");
    fs::write(package.join("ops/src/lib.rs"), "// ops\n").expect("the source is written");
    fs::write(package.join("ops/Cargo.toml"), "[package]\n").expect("the manifest is written");
    fs::write(package.join("target/x.rs"), "// built\n").expect("the output is written");
    assert_eq!(
        kernel_texts(&package, &scratch.0).expect("the package reads"),
        BTreeMap::from([
            ("build.rs".to_owned(), "fn main() {}\n".to_owned()),
            ("ops/src/lib.rs".to_owned(), "// ops\n".to_owned()),
        ])
    );
}

/// When package source discovery follows `src/extra.rs` to `slot.rs`, the classifier treats `slot.rs`
/// as a production include.
#[test]
fn a_link_is_classified_by_the_name_it_resolves_to() {
    let scratch = planted_package(&[], None);
    let root = root_of(&scratch);
    let slot = "crates/kestrike/src/storage/slot.rs";
    fs::create_dir_all(root.join("crates/kestrike/src/storage"))
        .expect("the crate directory is made");
    fs::write(root.join(slot), "// slot\n").expect("the file is written");
    symlink(
        format!("../../../../../{slot}"),
        package_of(&scratch).join("src/extra.rs"),
    )
    .expect("the link is made");
    let read = reader(vec![]);
    let scope = scope_files(
        &package_of(&scratch),
        &root,
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert_eq!(
        (
            scope.included().iter().any(|path| path == slot),
            scope.refusals()
        ),
        (true, &[][..])
    );
}

/// Two module files that declare each other, where only the first has a live declaration from its
/// directory's module file, leave the second declared by no module file in either order of the
/// includes: the classification searches the module files the crate's committed sources name.
#[test]
fn a_file_only_a_planted_module_declares_stands_undeclared_in_any_order() {
    let first = "crates/kestrike/src/storage/s_a.rs";
    let second = "crates/kestrike/src/storage/s_b.rs";
    let plants = || {
        vec![
            (STORAGE, text(format!("{}mod s_a;\n", committed(STORAGE)))),
            (first, text("#[path = \"s_b.rs\"]\nmod b;\n".to_owned())),
            (second, text("#[path = \"s_a.rs\"]\nmod a;\n".to_owned())),
        ]
    };
    let head = format!("the kernel package includes {second} and no module file declares it");
    for order in [[first, second], [second, first]] {
        let scratch = planted_package(&order, None);
        let read = reader(plants());
        let scope = scope_files(
            &package_of(&scratch),
            &root_of(&scratch),
            &read,
            &top(),
            &package_sources,
        )
        .expect("the scope reads");
        let refused = messages(scope.refusals())
            .iter()
            .filter(|message| message.starts_with(&head))
            .count();
        assert_eq!(
            (scope.included().iter().any(|path| path == first), refused),
            (true, 1),
            "{order:?}"
        );
    }
}

/// Build state is set aside after its entries are looked up, so a source under `target` in a directory
/// the process may list and not search stops the reading of the package's sources and texts.
#[test]
fn a_source_under_build_state_is_looked_up_before_it_is_set_aside() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("sources-target");
    let locked = scratch.0.join("package/target/locked");
    fs::create_dir_all(&locked).expect("the build directory is made");
    fs::write(locked.join("x.rs"), "").expect("the output is written");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).expect("the mode is set");
    let package = scratch.0.join("package");
    let found = (
        kernel_texts(&package, &scratch.0)
            .map_err(|error| error.kind())
            .err(),
        crate::genmc::package_sources(&package, &scratch.0)
            .map_err(|error| error.kind())
            .err(),
    );
    let searchable = fs::metadata(locked.join("x.rs")).is_ok();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("the mode is restored");
    if searchable {
        eprintln!(
            "a_source_under_build_state_is_looked_up_before_it_is_set_aside: this process searches a mode-644 directory; the reading is checked"
        );
        assert_eq!(found, (None, None));
        return;
    }
    assert_eq!(
        found,
        (
            Some(io::ErrorKind::PermissionDenied),
            Some(io::ErrorKind::PermissionDenied)
        )
    );
}

/// The model source is read twice, once to choose the file and once for its text, so a reader whose
/// second read differs gives the second text.
#[test]
fn a_model_source_is_read_again_for_its_text() {
    use std::cell::Cell;
    let file = "crates/kestrike/src/a.rs";
    let reads = Cell::new(0);
    let read = |path: &str| -> io::Result<String> {
        match path {
            TREE => Ok("mod a;\n".to_owned()),
            LIB => Ok(SPLICE.to_owned()),
            _ if path == file => {
                reads.set(reads.get() + 1);
                Ok(format!("// read {}\n", reads.get()))
            }
            _ => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    };
    assert_eq!(
        module_file("a::t", &read),
        Some((file.to_owned(), "// read 2\n".to_owned()))
    );
}

/// Each declaration member of another shape than the references read reads no references, one
/// member changed at a time; empty string controls read as none.
#[test]
fn a_declaration_of_another_shape_reads_no_references() {
    let valid_declared = "{\"package\": \"none\", \"cases\": {\"a\": {\"expect\": \"positive\"}}, \"bindings\": [{\"id\": \"x\"}]}";
    let valid_litmus = "{\"tests\": {\"sb\": {\"outcome\": \"Sometimes\"}}}";
    let valid_records = "{\"records\": [{\"job\": \"loom\", \"tests\": [\"t\"], \"controls\": [{\"test\": \"c\"}]}]}";
    let rows: [(&str, &str, &str, &str); 12] = [
        ("records no object", valid_declared, valid_litmus, "[]"),
        (
            "a record that is a string",
            valid_declared,
            valid_litmus,
            "{\"records\": [\"loom\"]}",
        ),
        (
            "null controls",
            valid_declared,
            valid_litmus,
            "{\"records\": [{\"job\": \"loom\", \"tests\": [], \"controls\": null}]}",
        ),
        (
            "a control with no test",
            valid_declared,
            valid_litmus,
            "{\"records\": [{\"job\": \"loom\", \"tests\": [], \"controls\": [{}]}]}",
        ),
        (
            "a test that is an array",
            valid_declared,
            valid_litmus,
            "{\"records\": [{\"job\": \"loom\", \"tests\": [[1]]}]}",
        ),
        (
            "a loom record with no tests",
            valid_declared,
            valid_litmus,
            "{\"records\": [{\"job\": \"loom\"}]}",
        ),
        (
            "cases no object",
            "{\"package\": \"none\", \"cases\": [], \"bindings\": []}",
            valid_litmus,
            valid_records,
        ),
        (
            "a case with no expect",
            "{\"package\": \"none\", \"cases\": {\"a\": {}}, \"bindings\": []}",
            valid_litmus,
            valid_records,
        ),
        (
            "litmus tests no object",
            valid_declared,
            "{\"tests\": []}",
            valid_records,
        ),
        (
            "a litmus test with no outcome",
            valid_declared,
            "{\"tests\": {\"sb\": {}}}",
            valid_records,
        ),
        (
            "a binding id that is an array",
            "{\"package\": \"none\", \"cases\": {}, \"bindings\": [{\"id\": [1]}]}",
            valid_litmus,
            valid_records,
        ),
        (
            "a package that is no string",
            "{\"package\": 1, \"cases\": {}, \"bindings\": []}",
            valid_litmus,
            valid_records,
        ),
    ];
    let parsed = |text: &str| json::parse(text).expect("the plant parses");
    for (label, declared, litmus, records) in rows {
        let found = references(&parsed(declared), &parsed(litmus), &parsed(records), &top());
        assert!(
            matches!(found, Err(super::ReferenceError::Shape(_))),
            "{label}"
        );
    }
    let empty = "{\"records\": [{\"job\": \"loom\", \"tests\": [\"t\"], \"controls\": \"\"}]}";
    let found = references(
        &parsed(valid_declared),
        &parsed(valid_litmus),
        &parsed(empty),
        &top(),
    )
    .expect("empty string controls read");
    assert_eq!(found.positive("loom").map(|set| set.len()), Some(1));
}

/// A scratch checkout with the crate's source directory made, and that directory.
fn scratch_crate(label: &str) -> (Scratch, PathBuf, PathBuf) {
    let scratch = Scratch::new(label);
    let root = scratch.0.join("top");
    let crate_dir = root.join(super::CRATE);
    fs::create_dir_all(&crate_dir).expect("the crate is made");
    written(&crate_dir, &[("lib.rs", SPLICE)]);
    (scratch, root, crate_dir)
}

#[test]
fn a_model_source_that_is_no_rust_is_unread_with_its_line() {
    let (_scratch, root, crate_dir) = scratch_crate("sources-no-rust");
    let model = |space: &str| {
        format!(
            "fn t() {{\n    let held = true;\n   {space}assert!(held, \"the slot is held\");\n}}\n"
        )
    };
    let read = |path: &str| read_decoded(&root, path);
    written(
        &crate_dir,
        &[("mod.rs", "mod m;\n"), ("m.rs", &model("\u{a0}"))],
    );
    let unread = super::loom_site("m::t", "the slot is held", &root, &read)
        .expect_err("U+00A0 is no white space");
    let reason = rust_tokens::read(&model("\u{a0}"))
        .expect_err("U+00A0 is no white space")
        .reason()
        .to_string();
    assert_eq!(
        unread,
        super::Unread::NoRust {
            file: "crates/kestrike/src/m.rs".to_owned(),
            line: 3,
            reason: reason.clone(),
        }
    );
    assert_eq!(
        unread.to_string(),
        format!("crates/kestrike/src/m.rs:3: {reason}")
    );
    written(&crate_dir, &[("m.rs", &model(" "))]);
    assert_eq!(
        super::loom_site("m::t", "the slot is held", &root, &read),
        Ok(Some(("crates/kestrike/src/m.rs".to_owned(), 3)))
    );
}

/// Writes each `(path, text)` under `directory`, with the directories above it.
fn written(directory: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let file = directory.join(path);
        fs::create_dir_all(file.parent().expect("a file has a parent")).expect("made");
        fs::write(file, text).expect("the file is written");
    }
}

/// Two path attributes of one module whose targets collapse to one text are each held to the checkout
/// by their own spelling, and name a model source only where both reach one place. With `hop` a link
/// out of the checkout the second spelling is refused by its own line; with `hop` a link to another
/// directory of the crate the two reach two files and the module has no model source. In both the
/// reader is asked for the root module alone. In the control `hop` is a directory of the crate, both
/// spellings reach `m.rs`, and the reader is asked for it.
#[test]
fn every_spelling_of_a_path_attribute_is_held_to_the_checkout() {
    let (scratch, root, crate_dir) = scratch_crate("sources-spellings");
    written(
        &crate_dir,
        &[
            ("m.rs", "// the model\n"),
            ("inside/m.rs", "// another place\n"),
            ("inside/deep/x", ""),
            (
                "mod.rs",
                "#[cfg(a)]\n#[path = \"m.rs\"]\nmod m;\n#[cfg(not(a))]\n#[path = \"hop/../m.rs\"]\nmod m;\n",
            ),
        ],
    );
    written(&scratch.0, &[("outside/m.rs", "// outside\n")]);
    let module = "crates/kestrike/src/mod.rs";
    let model = "crates/kestrike/src/m.rs";
    let asked = std::cell::RefCell::new(Vec::new());
    let read = spying(&root, &asked);
    let hop = crate_dir.join("hop");

    symlink(scratch.0.join("outside"), &hop).expect("the link is made");
    let outside = super::module_file("m::t", &root, &read).expect_err("the second spelling leaves");
    assert_eq!(
        outside.to_string(),
        format!(
            "{module}:5: the target {model} of the path attribute 'hop/../m.rs' leaves the checkout \
             through a link"
        )
    );
    assert_eq!(*asked.borrow(), [module], "nothing outside is read");

    fs::remove_file(&hop).expect("the link is removed");
    symlink("inside/deep", &hop).expect("the link is made");
    asked.borrow_mut().clear();
    assert_eq!(
        super::module_file("m::t", &root, &read).expect("both spellings stand inside"),
        None,
        "two spellings that reach two files name no model source"
    );
    assert_eq!(*asked.borrow(), [module]);

    fs::remove_file(&hop).expect("the link is removed");
    fs::create_dir(&hop).expect("the directory is made");
    asked.borrow_mut().clear();
    assert_eq!(
        super::module_file("m::t", &root, &read).expect("both spellings reach one file"),
        None,
        "two spellings of one file record two names"
    );
    assert_eq!(*asked.borrow(), [module]);

    written(
        &root.join(super::CRATE),
        &[(
            "mod.rs",
            "#[cfg(a)]\n#[path = \"m.rs\"]\nmod m;\n#[cfg(not(a))]\n#[path = \"m.rs\"]\nmod m;\n",
        )],
    );
    asked.borrow_mut().clear();
    assert_eq!(
        super::module_file("m::t", &root, &read).expect("one spelling stands inside"),
        Some((model.to_owned(), "// the model\n".to_owned()))
    );
    assert!(asked.borrow().iter().any(|path| path == model));
}

/// A path attribute behind an inline module is its module file's own, whatever the module holds: a
/// macro call inside the module keeps both of its brackets in the reading, so the module closes where
/// it is written. Each row is a root module that declares `m` by two path attributes under opposite
/// `cfg`s with an inline module between them, and the second attribute's absolute target is refused
/// by its line, with the root module alone read. The first row's inline module holds no macro call;
/// the others hold one in each form of bracket.
#[test]
fn a_path_attribute_behind_an_inline_module_is_its_files_own() {
    let module = "crates/kestrike/src/mod.rs";
    for (label, body) in [
        ("no macro call", "let _ = 1;"),
        ("a call in round brackets", "assert!(true);"),
        ("a call in square brackets", "let _ = vec![1];"),
        ("a call in curly brackets", "let _ = matches! { 1, 1 };"),
    ] {
        let (_scratch, root, crate_dir) = scratch_crate("sources-behind-inline");
        let text = format!(
            "#[cfg(not(loom))]\n#[path = \"a.rs\"]\nmod m;\nmod other {{ fn f() {{ {body} }} }}\n\
             #[cfg(loom)]\n#[path = \"/nowhere/m.rs\"]\nmod m;\n"
        );
        written(&crate_dir, &[("a.rs", "// a\n"), ("mod.rs", &text)]);
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&root, &asked);
        let refused = super::module_file("m::t", &root, &read)
            .expect_err(&format!("{label}: the absolute target is refused"));
        assert_eq!(
            refused.to_string(),
            format!(
                "{module}:6: the target /nowhere/m.rs of the path attribute '/nowhere/m.rs' is \
                 absolute"
            ),
            "{label}"
        );
        assert_eq!(
            *asked.borrow(),
            [module],
            "{label}: the root module alone is read"
        );
    }
}

/// A path attribute loads the file the compiler opens, under the name the compiler records for it, and
/// the module's children load beside that name: the attribute's path is followed from its module
/// file's directory with each link before the `..` after it, a link at the file's own name is followed
/// by the read alone, and the name keeps each `..`, each `.` and each empty component as written,
/// while a child's name starts at the directory of its parent's name, where a `.` and an empty
/// component before the file's own name are gone. Each row is a crate that the compiler
/// was run on, with a file it must not load beside each one it loads: the file of the collapsed name,
/// the child beside the collapsed name, and the child beside a link's target.
#[test]
fn a_path_attribute_loads_the_file_and_the_children_the_compiler_opens() {
    // (label, the files, the links as (name, target), the tests as (test, name, text))
    type Row<'r> = (
        &'r str,
        &'r [(&'r str, &'r str)],
        &'r [(&'r str, &'r str)],
        &'r [(&'r str, &'r str, &'r str)],
    );
    let rows: [Row<'_>; 7] = [
        (
            "a directory link before a parent step",
            &[
                ("mod.rs", "#[path = \"hop/../m.rs\"]\nmod m;\n"),
                ("inside/m.rs", "mod child;\n// inside/m.rs\n"),
                ("inside/child.rs", "// inside/child.rs\n"),
                ("m.rs", "mod child;\n// the collapsed name\n"),
                ("child.rs", "// beside the collapsed name\n"),
                ("inside/deep/child.rs", "// inside the link's target\n"),
            ],
            &[("hop", "inside/deep")],
            &[
                ("m::t", "hop/../m.rs", "mod child;\n// inside/m.rs\n"),
                ("m::child::t", "hop/../child.rs", "// inside/child.rs\n"),
            ],
        ),
        (
            "a file that is a link",
            &[
                ("mod.rs", "#[path = \"m.rs\"]\nmod m;\n"),
                (
                    "implementation/m.rs",
                    "mod child;\n// implementation/m.rs\n",
                ),
                ("child.rs", "// beside the link\n"),
                ("implementation/child.rs", "// beside the link's target\n"),
            ],
            &[("m.rs", "implementation/m.rs")],
            &[
                ("m::t", "m.rs", "mod child;\n// implementation/m.rs\n"),
                ("m::child::t", "child.rs", "// beside the link\n"),
            ],
        ),
        (
            "a directory link before a parent step and a file that is a link",
            &[
                ("mod.rs", "#[path = \"hop/../m.rs\"]\nmod m;\n"),
                ("inside/deep/x", ""),
                (
                    "inside/implementation/m.rs",
                    "mod child;\n// the link's target\n",
                ),
                ("inside/child.rs", "// beside the link\n"),
                (
                    "inside/implementation/child.rs",
                    "// beside the link's target\n",
                ),
                ("child.rs", "// beside the collapsed name\n"),
            ],
            &[
                ("hop", "inside/deep"),
                ("inside/m.rs", "implementation/m.rs"),
            ],
            &[
                ("m::t", "hop/../m.rs", "mod child;\n// the link's target\n"),
                ("m::child::t", "hop/../child.rs", "// beside the link\n"),
            ],
        ),
        (
            "a target whose text climbs out of the checkout and whose walk stays in the crate",
            &[
                (
                    "mod.rs",
                    "#[path = \"hop/../../../../../model.rs\"]\nmod m;\n",
                ),
                ("a/b/c/d/e/x", ""),
                ("model.rs", "// the model\n"),
            ],
            &[("hop", "a/b/c/d/e")],
            &[("m::t", "hop/../../../../../model.rs", "// the model\n")],
        ),
        (
            "a directory before a parent step",
            &[
                ("mod.rs", "#[path = \"sub/../m.rs\"]\nmod m;\n"),
                ("sub/x", ""),
                ("m.rs", "// the model\n"),
            ],
            &[],
            &[("m::t", "sub/../m.rs", "// the model\n")],
        ),
        (
            "a target that starts with a current-directory step",
            &[
                ("mod.rs", "#[path = \"./m.rs\"]\nmod m;\n"),
                ("m.rs", "mod child;\n// the model\n"),
                ("child.rs", "// the child\n"),
            ],
            &[],
            &[
                ("m::t", "./m.rs", "mod child;\n// the model\n"),
                ("m::child::t", "child.rs", "// the child\n"),
            ],
        ),
        (
            "a target with an empty component and current-directory steps",
            &[
                ("mod.rs", "#[path = \".//sub/./n.rs\"]\nmod n;\n"),
                ("sub/n.rs", "mod child;\n// the model\n"),
                ("sub/child.rs", "// the child\n"),
            ],
            &[],
            &[
                ("n::t", ".//sub/./n.rs", "mod child;\n// the model\n"),
                ("n::child::t", ".//sub/child.rs", "// the child\n"),
            ],
        ),
    ];
    for (label, files, links, tests) in rows {
        let (_scratch, root, crate_dir) = scratch_crate("sources-compiler");
        written(&crate_dir, files);
        for (name, target) in links {
            symlink(target, crate_dir.join(name)).expect("the link is made");
        }
        let read = |path: &str| read_decoded(&root, path);
        for (test, name, text) in tests {
            assert_eq!(
                super::module_file(test, &root, &read).expect(label),
                Some((format!("{}/{name}", super::CRATE), (*text).to_owned())),
                "{label}: {test}"
            );
        }
    }
}

/// A path attribute with a directory link before a parent step declares, for the classification, the
/// file the compiler opens: that file stands as production, and the file of the collapsed name, which
/// the crate does not build, is declared by no module file. In the control `hop` is a directory of the
/// crate, so the collapsed name is the file the compiler opens, and the two standings change places.
#[test]
fn a_path_attribute_through_a_directory_link_declares_the_file_the_compiler_opens() {
    let (_scratch, root, crate_dir) = scratch_crate("sources-declared-place");
    written(
        &crate_dir,
        &[
            ("mod.rs", "#[path = \"hop/../held.rs\"]\nmod held;\n"),
            ("inside/deep/x", ""),
            ("inside/held.rs", ""),
            ("held.rs", ""),
        ],
    );
    let classify = |included: &str| {
        let kernel = format!("#[path = \"../../{included}\"]\nmod held;\n");
        written(&root, &[("package/src/k.rs", kernel.as_str())]);
        let read = |path: &str| read_decoded(&root, path);
        let scope = scope_files(&root.join("package"), &root, &read, &root, &package_sources)
            .expect("the classification completes");
        let refusals: Vec<String> = messages(scope.refusals())
            .into_iter()
            .map(str::to_owned)
            .collect();
        (scope.included().to_vec(), refusals)
    };
    let opened = "crates/kestrike/src/inside/held.rs";
    let collapsed = "crates/kestrike/src/held.rs";
    let undeclared = |file: &str, (included, refusals): (Vec<String>, Vec<String>)| {
        let head = format!("the kernel package includes {file} and no module file declares it");
        assert_eq!(included, Vec::<String>::new(), "{file}");
        assert!(
            matches!(refusals.as_slice(), [refusal] if refusal.starts_with(&head)),
            "{file}: {refusals:?}"
        );
    };
    let hop = crate_dir.join("hop");
    symlink("inside/deep", &hop).expect("the link is made");
    assert_eq!(classify(opened), (vec![opened.to_owned()], vec![]));
    undeclared(collapsed, classify(collapsed));
    fs::remove_file(&hop).expect("the link is removed");
    fs::create_dir(&hop).expect("the directory is made");
    assert_eq!(classify(collapsed), (vec![collapsed.to_owned()], vec![]));
    undeclared(opened, classify(opened));
}

/// The site of a loom failure carries the name the compiler records for its model source, which a
/// panic prints: for a path attribute, its module file's directory joined with the target as written,
/// each `..` kept. A panic that reports that name at the site's line is a kill, and one that reports
/// the file's place by its links is none. The file of the collapsed name holds the assertion one line
/// lower, so the site's line shows which file was read.
#[test]
fn a_loom_site_carries_the_name_a_panic_reports_for_a_path_attribute() {
    use crate::orderings::verdicts::{Verdict, loom_result};
    let (_scratch, root, crate_dir) = scratch_crate("sources-panic-name");
    let failure = "the slot is held";
    written(
        &crate_dir,
        &[
            ("mod.rs", "#[path = \"hop/../m.rs\"]\nmod m;\n"),
            ("inside/deep/x", ""),
            (
                "inside/m.rs",
                "fn t() {\n    assert!(held, \"the slot is held\");\n}\n",
            ),
            (
                "m.rs",
                "fn t() {\n\n    assert!(held, \"the slot is held\");\n}\n",
            ),
        ],
    );
    symlink("inside/deep", crate_dir.join("hop")).expect("the link is made");
    let read = |path: &str| read_decoded(&root, path);
    let recorded = "crates/kestrike/src/hop/../m.rs";
    let site = super::loom_site("m::t", failure, &root, &read).expect("the model stands inside");
    assert_eq!(site, Some((recorded.to_owned(), 2)));
    let judged = |file: &str| {
        let output = format!(
            "   Compiling kestrike v0.1.0\nrunning 1 test\ntest m::t ... FAILED\nthread 'm::t' (7) \
             panicked at {file}:2:5:\n{failure}\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; \
             0 measured; 0 filtered out\n"
        );
        let site = site.as_ref().map(|(name, line)| (name.as_str(), *line));
        loom_result(&output, Some(101), failure, true, site)
            .expect("the run is read")
            .0
    };
    assert_eq!(judged(recorded), Verdict::Killed);
    assert_eq!(
        judged("crates/kestrike/src/inside/m.rs"),
        Verdict::NoVerdict
    );
}

/// The site of a loom failure keeps a `.` and an empty component of a path attribute's target as
/// written, as the compiler records them: a panic that reports the target's own spelling at the
/// site's line is a kill, and one that reports the same file without those components is none.
#[test]
fn a_loom_site_keeps_the_current_directory_steps_of_a_path_attribute() {
    use crate::orderings::verdicts::{Verdict, loom_result};
    let failure = "the slot is held";
    let model = "fn t() {\n    assert!(held, \"the slot is held\");\n}\n";
    for (target, file, collapsed) in [
        ("./m.rs", "m.rs", "crates/kestrike/src/m.rs"),
        (".//sub/./n.rs", "sub/n.rs", "crates/kestrike/src/sub/n.rs"),
    ] {
        let (_scratch, root, crate_dir) = scratch_crate("sources-panic-steps");
        let declaration = format!("#[path = \"{target}\"]\nmod m;\n");
        written(&crate_dir, &[("mod.rs", &declaration), (file, model)]);
        let read = |path: &str| read_decoded(&root, path);
        let recorded = format!("crates/kestrike/src/{target}");
        let site =
            super::loom_site("m::t", failure, &root, &read).expect("the model stands inside");
        assert_eq!(site, Some((recorded.clone(), 2)), "{target}");
        let judged = |file: &str| {
            let output = format!(
                "   Compiling kestrike v0.1.0\nrunning 1 test\ntest m::t ... FAILED\nthread 'm::t' \
                 (7) panicked at {file}:2:5:\n{failure}\ntest result: FAILED. 0 passed; 1 failed; 0 \
                 ignored; 0 measured; 0 filtered out\n"
            );
            let site = site.as_ref().map(|(name, line)| (name.as_str(), *line));
            loom_result(&output, Some(101), failure, true, site)
                .expect("the run is read")
                .0
        };
        assert_eq!(judged(&recorded), Verdict::Killed, "{target}");
        assert_eq!(judged(collapsed), Verdict::NoVerdict, "{target}");
    }
}

fn lookup(files: Files, test: &str) -> Result<Option<String>, String> {
    recorded(files, test).0
}

fn absolute(line: usize, target: &str) -> Result<Option<String>, String> {
    Err(format!(
        "{TREE}:{line}: the target {target} of the path attribute '{target}' is absolute"
    ))
}

#[test]
fn the_lookup_reads_declarations_as_the_compiler_reads_them() {
    let m = "crates/kestrike/src/m.rs";
    let real = "crates/kestrike/src/models/real.rs";
    let found = |path: &str| Ok(Some(path.to_owned()));
    type Row<'r> = (&'r str, Files, &'r str, Result<Option<String>, String>);
    let rows: Vec<Row<'_>> = vec![
        (
            "a shebang line before a path attribute",
            vec![(TREE, "#!/*\n#[path = \"/nowhere/m.rs\"]\nmod m;\n")],
            "m::t",
            absolute(2, "/nowhere/m.rs"),
        ),
        (
            "an inner attribute before a path attribute",
            vec![(
                TREE,
                "#![allow(unused)]\n#[path = \"/nowhere/m.rs\"]\nmod m;\n",
            )],
            "m::t",
            absolute(2, "/nowhere/m.rs"),
        ),
        (
            "a path attribute inside an inline module",
            vec![
                (TREE, "mod group { #[path = \"model.inc\"] mod model; }\n"),
                ("crates/kestrike/src/group/model.inc", "// model\n"),
            ],
            "group::model::t",
            found("crates/kestrike/src/group/model.inc"),
        ),
        (
            "the inline module itself",
            vec![(TREE, "mod group { #[path = \"model.inc\"] mod model; }\n")],
            "group::t",
            found(TREE),
        ),
        (
            "a raw target beside a decoy",
            vec![
                (TREE, "#[path = r\"models/real.rs\"]\nmod m;\n"),
                (m, "// decoy\n"),
                (real, "// real\n"),
            ],
            "m::t",
            found(real),
        ),
        (
            "a raw path name beside a decoy",
            vec![
                (TREE, "#[r#path = \"models/real.rs\"]\nmod m;\n"),
                (m, "// decoy\n"),
                (real, "// real\n"),
            ],
            "m::t",
            found(real),
        ),
        (
            "a cooked target beside a decoy",
            vec![
                (TREE, "#[path = \"models/real.rs\"]\nmod m;\n"),
                (m, "// decoy\n"),
                (real, "// real\n"),
            ],
            "m::t",
            found(real),
        ),
        (
            "a doc comment between a path attribute and its declaration",
            vec![
                (TREE, "#[path = \"models/real.rs\"]\n/// note\nmod m;\n"),
                (m, "// decoy\n"),
                (real, "// real\n"),
            ],
            "m::t",
            found(real),
        ),
        (
            "a target outside the checkout inside an inline module",
            vec![(
                TREE,
                "mod group { #[path = \"/nowhere/model.rs\"] mod model; }\n",
            )],
            "group::model::t",
            absolute(1, "/nowhere/model.rs"),
        ),
    ];
    for (label, files, test, expected) in rows {
        assert_eq!(lookup(files, test), expected, "{label}");
    }
}

#[test]
fn the_lookup_counts_each_place_of_a_module() {
    let m = "crates/kestrike/src/m.rs";
    let model = "crates/kestrike/src/model.rs";
    let safe = "crates/kestrike/src/safe.rs";
    let n = "crates/kestrike/src/m/n.rs";
    let b = "crates/kestrike/src/a/b.rs";
    let a = "crates/kestrike/src/a.rs";
    let found = |path: &str| Ok(Some(path.to_owned()));
    type Row<'r> = (&'r str, Files, &'r str, Result<Option<String>, String>);
    let rows: Vec<Row<'_>> = vec![
        (
            "a cfg_attr target outside the checkout",
            vec![
                (
                    TREE,
                    "#[cfg_attr(loom, path = \"/nowhere/model.rs\")]\nmod m;\n",
                ),
                (m, ""),
            ],
            "m::t",
            absolute(1, "/nowhere/model.rs"),
        ),
        (
            "a direct target outside the checkout",
            vec![(TREE, "#[path = \"/nowhere/model.rs\"]\nmod m;\n"), (m, "")],
            "m::t",
            absolute(1, "/nowhere/model.rs"),
        ),
        (
            "a second path attribute outside the checkout",
            vec![
                (
                    TREE,
                    "#[path = \"safe.rs\"]\n#[path = \"/nowhere/m.rs\"]\nmod m;\n",
                ),
                (safe, ""),
            ],
            "m::t",
            absolute(2, "/nowhere/m.rs"),
        ),
        (
            "the first path attribute alone",
            vec![(TREE, "#[path = \"safe.rs\"]\nmod m;\n"), (safe, "")],
            "m::t",
            found(safe),
        ),
        (
            "a cfg_attr target inside the checkout",
            vec![
                (TREE, "#[cfg_attr(loom, path = \"model.rs\")]\nmod m;\n"),
                (m, ""),
                (model, ""),
            ],
            "m::t",
            Ok(None),
        ),
        (
            "a direct target inside the checkout",
            vec![
                (TREE, "#[path = \"model.rs\"]\nmod m;\n"),
                (m, ""),
                (model, ""),
            ],
            "m::t",
            found(model),
        ),
        (
            "an inline module declared twice",
            vec![
                (
                    TREE,
                    "#[cfg(a)]\nmod m { mod n; }\n#[cfg(not(a))]\nmod m { mod n; }\n",
                ),
                (n, ""),
            ],
            "m::n::t",
            found(n),
        ),
        (
            "an inline module declared twice with two forms of its child",
            vec![
                (
                    TREE,
                    "#[cfg(a)]\nmod m { mod n; }\n#[cfg(not(a))]\nmod m { mod n {} }\n",
                ),
                (n, ""),
            ],
            "m::n::t",
            Ok(None),
        ),
        (
            "a declaration among a macro's tokens",
            vec![(TREE, "mod group { declare!(model); }\n")],
            "group::model::t",
            Ok(None),
        ),
        (
            "a declaration beside the macro",
            vec![
                (TREE, "mod group { mod model; }\n"),
                ("crates/kestrike/src/group/model.rs", ""),
            ],
            "group::model::t",
            found("crates/kestrike/src/group/model.rs"),
        ),
        (
            "an inline module a path attribute moves",
            vec![
                (TREE, "#[path = \"d\"]\nmod a { mod b; }\n"),
                (b, ""),
                ("crates/kestrike/src/d/b.rs", ""),
            ],
            "a::b::t",
            Ok(None),
        ),
        (
            "an inline module in place",
            vec![(TREE, "mod a { mod b; }\n"), (b, "")],
            "a::b::t",
            found(b),
        ),
        (
            "a cfg_attr target with an escape",
            vec![
                (TREE, "#[cfg_attr(loom, path = \"a\\x62.rs\")]\nmod m;\n"),
                (m, ""),
            ],
            "m::t",
            Ok(None),
        ),
        (
            "a bare declaration alone",
            vec![(TREE, "mod m;\n"), (m, "")],
            "m::t",
            found(m),
        ),
        (
            "a test module asked with `r#`",
            vec![(TREE, "mod m {}\n")],
            "r#m::t",
            found(TREE),
        ),
        (
            "a raw declaration asked without `r#`",
            vec![(TREE, "mod r#m;\n"), (m, "")],
            "m::t",
            found(m),
        ),
        (
            "a declaration inside a macro under an inline prefix",
            vec![
                (TREE, "mod group { m!(mod model;); }\n"),
                ("crates/kestrike/src/group/model.rs", ""),
            ],
            "group::model::t",
            Ok(None),
        ),
        (
            "a path declaration inside a macro under an inline prefix",
            vec![
                (
                    TREE,
                    "mod g { emit! { #[path = \"real.rs\"] mod model; } }\n",
                ),
                ("crates/kestrike/src/g/real.rs", ""),
            ],
            "g::model::t",
            Ok(None),
        ),
        (
            "an inline module inside a macro under an inline prefix",
            vec![
                (TREE, "mod g { m! { mod model { } } }\n"),
                ("crates/kestrike/src/g/model.rs", ""),
            ],
            "g::model::t",
            found(TREE),
        ),
        (
            "a target outside the checkout before an escaped one",
            vec![(
                TREE,
                "#[path = \"/nowhere/m.rs\"]\n#[path = \"a\\x62.rs\"]\nmod m;\n",
            )],
            "m::t",
            absolute(1, "/nowhere/m.rs"),
        ),
        (
            "a target outside the checkout behind an escaped one",
            vec![(
                TREE,
                "#[path = \"a\\x62.rs\"]\n#[path = \"/nowhere/m.rs\"]\nmod m;\n",
            )],
            "m::t",
            absolute(2, "/nowhere/m.rs"),
        ),
        (
            "a path attribute under a comment that ends in another",
            vec![
                (TREE, "// #[path = \"x\"]\n#[path = \"model.rs\"]\nmod m;\n"),
                (m, ""),
                (model, ""),
            ],
            "m::t",
            found(model),
        ),
        (
            "a block-local inline module beside a bare one",
            vec![
                (TREE, "mod group { fn h() { mod model {} } mod model; }\n"),
                ("crates/kestrike/src/group/model.rs", ""),
            ],
            "group::model::t",
            found("crates/kestrike/src/group/model.rs"),
        ),
        (
            "a declaration among an attribute's arguments",
            vec![
                (TREE, "#[doc(#[path = \"model.rs\"] mod m;)]\nfn f() {}\n"),
                (model, ""),
            ],
            "m::t",
            Ok(None),
        ),
        (
            "a flat module named mod",
            vec![
                (TREE, "mod g { mod r#mod; }\n"),
                ("crates/kestrike/src/g/mod.rs", "mod child;\n"),
                ("crates/kestrike/src/g/mod/child.rs", ""),
                ("crates/kestrike/src/g/child.rs", ""),
            ],
            "g::r#mod::child::t",
            found("crates/kestrike/src/g/mod/child.rs"),
        ),
        (
            "an inner path attribute at a module file's top",
            vec![
                (TREE, "mod a;\n"),
                ("crates/kestrike/src/a.rs", "#![path = \"d\"]\nmod b;\n"),
                (b, ""),
            ],
            "a::b::t",
            Ok(None),
        ),
        (
            "no inner path attribute at a module file's top",
            vec![
                (TREE, "mod a;\n"),
                ("crates/kestrike/src/a.rs", "mod b;\n"),
                (b, ""),
            ],
            "a::b::t",
            found(b),
        ),
        (
            "path in an inline module's cfg_attr predicate",
            vec![
                (
                    TREE,
                    "mod a { #![cfg_attr(path = \"x\", allow(unused))] mod b; }\n",
                ),
                (b, ""),
            ],
            "a::b::t",
            found(b),
        ),
        (
            "a component holding a slash",
            vec![(TREE, "#[path = \"d\"]\nmod a { mod b; }\n"), (b, "")],
            "a/b::t",
            Ok(None),
        ),
        (
            "two spellings of one name outside ASCII",
            vec![(
                TREE,
                "mod g {\n#[path = \"x.rs\"]\nmod caf\u{65}\u{301};\n}\n",
            )],
            "g::caf\u{e9}::t",
            Ok(None),
        ),
        (
            "a relative target below a moved inline module",
            vec![(
                TREE,
                "#[path = \"deep/nested\"]\nmod a { #[path = \"../../../../../m.rs\"] mod b; }\n",
            )],
            "a::b::t",
            Ok(None),
        ),
        (
            "an absolute target below a moved inline module",
            vec![(
                TREE,
                "#[path = \"deep\"]\nmod a { #[path = \"/nowhere/m.rs\"] mod b; }\n",
            )],
            "a::b::t",
            absolute(2, "/nowhere/m.rs"),
        ),
        (
            "a cfg_attr spelling before a direct one",
            vec![
                (
                    TREE,
                    "#[cfg_attr(x, path = \"./model.rs\")]\n#[path = \"model.rs\"]\nmod m;\n",
                ),
                (model, ""),
            ],
            "m::t",
            Ok(None),
        ),
        (
            "a suffixed target",
            vec![
                (TREE, "#[path = \"model.rs\"x]\nmod m;\n"),
                (m, ""),
                (model, ""),
            ],
            "m::t",
            Ok(None),
        ),
        (
            "a suffixed raw target",
            vec![
                (TREE, "#[path = r#\"model.rs\"#x]\nmod m;\n"),
                (m, ""),
                (model, ""),
            ],
            "m::t",
            Ok(None),
        ),
        (
            "a path attribute without a value",
            vec![(TREE, "#[path]\nmod m;\n"), (m, ""), (model, "")],
            "m::t",
            Ok(None),
        ),
        (
            "the unsuffixed target",
            vec![
                (TREE, "#[path = \"model.rs\"]\nmod m;\n"),
                (m, ""),
                (model, ""),
            ],
            "m::t",
            found(model),
        ),
        (
            "a malformed path attribute under cfg_attr",
            vec![
                (TREE, "#[cfg_attr(loom, path = \"model.rs\"x)]\nmod m;\n"),
                (m, ""),
                (model, ""),
            ],
            "m::t",
            found(m),
        ),
        (
            "two spellings of one target under opposite cfgs",
            vec![
                (
                    TREE,
                    "#[cfg(a)]\n#[path = \"./model.rs\"]\nmod m;\n#[cfg(not(a))]\n#[path = \"model.rs\"]\nmod m;\n",
                ),
                (model, ""),
            ],
            "m::t",
            Ok(None),
        ),
        (
            "one spelling of one target under opposite cfgs",
            vec![
                (
                    TREE,
                    "#[cfg(a)]\n#[path = \"model.rs\"]\nmod m;\n#[cfg(not(a))]\n#[path = \"model.rs\"]\nmod m;\n",
                ),
                (model, ""),
            ],
            "m::t",
            found(model),
        ),
        (
            "two spellings of one target under an inline module",
            vec![
                (
                    TREE,
                    "mod g {\n#[cfg(a)]\n#[path = \"./x.rs\"]\nmod m;\n#[cfg(not(a))]\n#[path = \"x.rs\"]\nmod m;\n}\n",
                ),
                ("crates/kestrike/src/g/x.rs", ""),
            ],
            "g::m::t",
            Ok(None),
        ),
        (
            "one spelling of one target under an inline module",
            vec![
                (
                    TREE,
                    "mod g {\n#[cfg(a)]\n#[path = \"x.rs\"]\nmod m;\n#[cfg(not(a))]\n#[path = \"x.rs\"]\nmod m;\n}\n",
                ),
                ("crates/kestrike/src/g/x.rs", ""),
            ],
            "g::m::t",
            found("crates/kestrike/src/g/x.rs"),
        ),
        (
            "a file reached under an inline module",
            vec![
                (TREE, "mod a { mod b; }\n"),
                (b, "mod c;\n"),
                ("crates/kestrike/src/a/b/c.rs", ""),
            ],
            "a::b::c::t",
            found("crates/kestrike/src/a/b/c.rs"),
        ),
        (
            "a bare declaration beside an inline one among a macro's tokens",
            vec![(TREE, "mod a;\nm! { mod a {} }\n"), (a, "")],
            "a::t",
            Ok(None),
        ),
        (
            "a bare declaration beside another name among a macro's tokens",
            vec![(TREE, "mod a;\nm! { mod x {} }\n"), (a, "")],
            "a::t",
            Ok(None),
        ),
        (
            "an ASCII component beside a declaration spelled with U+212A",
            vec![
                (TREE, "mod \u{212a};\n"),
                ("crates/kestrike/src/K.rs", ""),
                ("crates/kestrike/src/\u{212a}.rs", ""),
            ],
            "K::t",
            Ok(None),
        ),
        (
            "an ASCII component beside its own declaration",
            vec![
                (TREE, "mod K;\n"),
                ("crates/kestrike/src/K.rs", ""),
                ("crates/kestrike/src/\u{212a}.rs", ""),
            ],
            "K::t",
            found("crates/kestrike/src/K.rs"),
        ),
        (
            "a component of U+03A9 beside a declaration spelled with U+2126",
            vec![
                (TREE, "mod \u{2126};\n"),
                ("crates/kestrike/src/\u{3a9}.rs", ""),
                ("crates/kestrike/src/\u{2126}.rs", ""),
            ],
            "\u{3a9}::t",
            Ok(None),
        ),
        (
            "a component of U+2126 beside its own declaration",
            vec![
                (TREE, "mod \u{2126};\n"),
                ("crates/kestrike/src/\u{2126}.rs", ""),
            ],
            "\u{2126}::t",
            found("crates/kestrike/src/\u{2126}.rs"),
        ),
        (
            "a path declaration beside the same name among a macro's tokens under an inline module",
            vec![
                (
                    TREE,
                    "mod g { #[path = \"x.rs\"] mod a; m! { mod a {} } }\n",
                ),
                ("crates/kestrike/src/g/x.rs", ""),
            ],
            "g::a::t",
            Ok(None),
        ),
        (
            "a path declaration under an inline module beside another name among a macro's tokens",
            vec![
                (
                    TREE,
                    "mod g { #[path = \"x.rs\"] mod a; m! { mod b {} } }\n",
                ),
                ("crates/kestrike/src/g/x.rs", ""),
            ],
            "g::a::t",
            Ok(None),
        ),
        (
            "an inline declaration among a macro's tokens alone",
            vec![(TREE, "m! { mod a {} }\n"), (a, "")],
            "a::t",
            Ok(None),
        ),
        (
            "a nested cfg_attr target outside the checkout",
            vec![
                (
                    TREE,
                    "#[cfg_attr(a, cfg_attr(b, path = \"/nowhere/model.rs\"))]\nmod m;\n",
                ),
                (m, ""),
            ],
            "m::t",
            absolute(1, "/nowhere/model.rs"),
        ),
        (
            "a cfg_attr target outside the checkout behind another item",
            vec![
                (
                    TREE,
                    "#[cfg_attr(loom, allow(dead_code), path = \"/nowhere/model.rs\")]\nmod m;\n",
                ),
                (m, ""),
            ],
            "m::t",
            absolute(1, "/nowhere/model.rs"),
        ),
        (
            "an inner path attribute of an inline module",
            vec![
                (TREE, "mod a { #![path = \"d\"] mod b; }\n"),
                (b, ""),
                ("crates/kestrike/src/d/b.rs", ""),
            ],
            "a::b::t",
            Ok(None),
        ),
        (
            "a cfg_attr path attribute of an inline module",
            vec![
                (TREE, "#[cfg_attr(loom, path = \"d\")]\nmod a { mod b; }\n"),
                (b, ""),
                ("crates/kestrike/src/d/b.rs", ""),
            ],
            "a::b::t",
            Ok(None),
        ),
        (
            "a moved inline module around another inline module",
            vec![
                (TREE, "#[path = \"d\"]\nmod a { mod c { mod b; } }\n"),
                ("crates/kestrike/src/a/c/b.rs", ""),
                ("crates/kestrike/src/d/c/b.rs", ""),
            ],
            "a::c::b::t",
            Ok(None),
        ),
        (
            "an inner path attribute atop a file an outer path chose",
            vec![
                (TREE, "#[path = \"models/a.rs\"]\nmod a;\n"),
                (
                    "crates/kestrike/src/models/a.rs",
                    "#![path = \"x\"]\nmod b;\n",
                ),
                ("crates/kestrike/src/models/b.rs", ""),
                (b, ""),
                ("crates/kestrike/src/models/x/b.rs", ""),
            ],
            "a::b::t",
            found("crates/kestrike/src/models/b.rs"),
        ),
        (
            "an inner cfg_attr path atop a file an outer path chose",
            vec![
                (TREE, "#[path = \"models/a.rs\"]\nmod a;\n"),
                (
                    "crates/kestrike/src/models/a.rs",
                    "#![cfg_attr(loom, path = \"x\")]\nmod b;\n",
                ),
                ("crates/kestrike/src/models/b.rs", ""),
                (b, ""),
            ],
            "a::b::t",
            found("crates/kestrike/src/models/b.rs"),
        ),
        (
            "an inner path attribute atop a file a bare declaration chose",
            vec![
                (TREE, "mod a;\n"),
                (a, "#![path = \"x\"]\nmod b;\n"),
                (b, ""),
            ],
            "a::b::t",
            Ok(None),
        ),
        (
            "a relative target below a moved inline module beside an inline twin",
            vec![(
                TREE,
                "#[path = \"deep/nested\"]\nmod a { #[cfg(x)] #[path = \"../../../../../m.rs\"] mod b; #[cfg(not(x))] mod b {} }\n",
            )],
            "a::b::t",
            Ok(None),
        ),
        (
            "an absolute target below a moved inline module beside an inline twin",
            vec![(
                TREE,
                "#[path = \"deep\"]\nmod a { #[cfg(x)] #[path = \"/nowhere/m.rs\"] mod b; #[cfg(not(x))] mod b {} }\n",
            )],
            "a::b::t",
            absolute(2, "/nowhere/m.rs"),
        ),
        (
            "an absolute target of a name outside ASCII beside another such name",
            vec![(
                TREE,
                "#[path = \"/nowhere/m.rs\"]\nmod \u{e9};\nmod \u{fc};\n",
            )],
            "\u{e9}::t",
            absolute(1, "/nowhere/m.rs"),
        ),
        (
            "an inner cfg_attr path attribute of an inline module",
            vec![
                (TREE, "mod a { #![cfg_attr(loom, path = \"d\")] mod b; }\n"),
                (b, ""),
                ("crates/kestrike/src/d/b.rs", ""),
            ],
            "a::b::t",
            Ok(None),
        ),
        (
            "an inner cfg_attr of another item in an inline module",
            vec![
                (TREE, "mod a { #![cfg_attr(loom, allow(x))] mod b; }\n"),
                (b, ""),
            ],
            "a::b::t",
            found(b),
        ),
        (
            "an inner cfg_attr path atop a file a bare declaration chose",
            vec![
                (TREE, "mod a;\n"),
                (a, "#![cfg_attr(loom, path = \"d\")]\nmod b;\n"),
                (b, ""),
            ],
            "a::b::t",
            Ok(None),
        ),
        (
            "an inner cfg_attr of another item atop a file a bare declaration chose",
            vec![
                (TREE, "mod a;\n"),
                (a, "#![cfg_attr(loom, allow(x))]\nmod b;\n"),
                (b, ""),
            ],
            "a::b::t",
            found(b),
        ),
        (
            "targets outside the checkout in two inline bodies under opposite cfgs",
            vec![(
                TREE,
                "#[cfg(a)]\nmod g { #[path = \"/nowhere/a.rs\"] mod m; }\n#[cfg(not(a))]\nmod g { #[path = \"/nowhere/b.rs\"] mod m; }\n",
            )],
            "g::m::t",
            absolute(2, "/nowhere/a.rs"),
        ),
        (
            "a nested cfg_attr target before a later one",
            vec![(
                TREE,
                "#[cfg_attr(a, cfg_attr(b, path = \"/nowhere/first.rs\"), path = \"/nowhere/second.rs\")]\nmod m;\n",
            )],
            "m::t",
            absolute(1, "/nowhere/first.rs"),
        ),
        (
            "an inline module around another inline module",
            vec![
                (TREE, "mod a { mod c { mod b; } }\n"),
                ("crates/kestrike/src/a/c/b.rs", ""),
                ("crates/kestrike/src/d/c/b.rs", ""),
            ],
            "a::c::b::t",
            found("crates/kestrike/src/a/c/b.rs"),
        ),
        (
            "an unsuffixed raw target",
            vec![
                (TREE, "#[path = r#\"model.rs\"#]\nmod m;\n"),
                (m, ""),
                (model, ""),
            ],
            "m::t",
            found(model),
        ),
        (
            "an inline module in a flat module file",
            vec![
                (TREE, "mod a;\n"),
                (a, "mod c { mod b; }\n"),
                ("crates/kestrike/src/a/c/b.rs", ""),
                ("crates/kestrike/src/c/b.rs", ""),
            ],
            "a::c::b::t",
            found("crates/kestrike/src/a/c/b.rs"),
        ),
        (
            "a path attribute in an inline module of a flat module file",
            vec![
                (TREE, "mod a;\n"),
                (a, "mod c { #[path = \"x.rs\"] mod b; }\n"),
                ("crates/kestrike/src/a/c/x.rs", ""),
                ("crates/kestrike/src/c/x.rs", ""),
            ],
            "a::c::b::t",
            found("crates/kestrike/src/a/c/x.rs"),
        ),
        (
            "an ASCII declaration beside its U+212A spelling among a macro's tokens",
            vec![
                (
                    TREE,
                    "#[cfg(not(loom))]\nmod K;\n#[cfg(loom)]\nemit! { mod \u{212a} {} }\n",
                ),
                ("crates/kestrike/src/K.rs", ""),
            ],
            "K::t",
            Ok(None),
        ),
        (
            "an ASCII declaration beside another name among a macro's tokens",
            vec![
                (
                    TREE,
                    "#[cfg(not(loom))]\nmod K;\n#[cfg(loom)]\nemit! { mod x {} }\n",
                ),
                ("crates/kestrike/src/K.rs", ""),
            ],
            "K::t",
            Ok(None),
        ),
        (
            "a target outside the checkout on a sibling spelled with U+212A",
            vec![(TREE, "#[path = \"/nowhere/model.rs\"]\nmod \u{212a};\n")],
            "K::t",
            absolute(1, "/nowhere/model.rs"),
        ),
        (
            "a path declaration beside its U+212A spelling under opposite cfgs",
            vec![
                (
                    TREE,
                    "#[cfg(a)]\n#[path = \"one.rs\"]\nmod K;\n#[cfg(not(a))]\n#[path = \"two.rs\"]\nmod \u{212a};\n",
                ),
                ("crates/kestrike/src/one.rs", ""),
                ("crates/kestrike/src/two.rs", ""),
            ],
            "K::t",
            Ok(None),
        ),
        (
            "a path declaration beside another name under opposite cfgs",
            vec![
                (
                    TREE,
                    "#[cfg(a)]\n#[path = \"one.rs\"]\nmod K;\n#[cfg(not(a))]\n#[path = \"two.rs\"]\nmod x;\n",
                ),
                ("crates/kestrike/src/one.rs", ""),
                ("crates/kestrike/src/two.rs", ""),
            ],
            "K::t",
            found("crates/kestrike/src/one.rs"),
        ),
        (
            "a path attribute without a value on an inline module",
            vec![(TREE, "#[path]\nmod a { mod b; }\n"), (b, "")],
            "a::b::t",
            Ok(None),
        ),
        (
            "an inner path attribute without a value",
            vec![(TREE, "mod a { #![path] mod b; }\n"), (b, "")],
            "a::b::t",
            Ok(None),
        ),
        (
            "a suffixed target on an inline module",
            vec![(TREE, "#[path = \"x\"y]\nmod a { mod b; }\n"), (b, "")],
            "a::b::t",
            Ok(None),
        ),
        (
            "an inner attribute without a value that names no path",
            vec![(TREE, "mod a { #![allow] mod b; }\n"), (b, "")],
            "a::b::t",
            found(b),
        ),
        (
            "a usable outer path before an inner path attribute without a value",
            vec![(TREE, "#[path = \"d\"]\nmod a { #![path] mod b; }\n")],
            "a::t",
            found(TREE),
        ),
        (
            "a file module inside an inline module among a macro's tokens",
            vec![(TREE, "mod g { m! { mod model { mod inner; } } }\n")],
            "g::model::inner::t",
            Ok(None),
        ),
        (
            "a macro of the file that declares its argument as a file",
            vec![(
                TREE,
                "macro_rules! declare { ($n:ident) => { mod $n; }; }\nmod g { declare!(model); }\n",
            )],
            "g::model::t",
            Ok(None),
        ),
        (
            "a macro of the file that declares its argument inline",
            vec![(
                TREE,
                "macro_rules! declare { ($n:ident) => { mod $n {} }; }\nmod g { declare!(model); }\n",
            )],
            "g::model::t",
            Ok(None),
        ),
        (
            "a macro of the file that declares a file, invoked under an inline module",
            vec![(
                TREE,
                "macro_rules! d { () => { mod model; }; }\nmod g { d!(); }\n",
            )],
            "g::model::t",
            Ok(None),
        ),
        (
            "a macro of the file that declares an inline module, invoked under an inline module",
            vec![(
                TREE,
                "macro_rules! d { () => { mod model {} }; }\nmod g { d!(); }\n",
            )],
            "g::model::t",
            Ok(None),
        ),
        (
            "a path declaration beside another spelling outside ASCII among a macro's tokens",
            vec![
                (
                    TREE,
                    "#[path = \"x.rs\"]\nmod \u{e9};\nm! { mod e\u{301} {} }\n",
                ),
                ("crates/kestrike/src/x.rs", ""),
            ],
            "\u{e9}::t",
            Ok(None),
        ),
        (
            "a path declaration outside ASCII beside an ASCII name among a macro's tokens",
            vec![
                (TREE, "#[path = \"x.rs\"]\nmod \u{e9};\nm! { mod x {} }\n"),
                ("crates/kestrike/src/x.rs", ""),
            ],
            "\u{e9}::t",
            Ok(None),
        ),
        (
            "a declaration beside an invocation of the file's macro inside a function body",
            vec![
                (
                    TREE,
                    "macro_rules! emit { () => { mod model {} }; }\nfn f() { emit!(); }\nmod model;\n",
                ),
                (model, ""),
            ],
            "model::t",
            found(model),
        ),
        (
            "a declaration beside its name among a macro's tokens inside a function body",
            vec![(TREE, "fn f() { m! { mod a {} } }\nmod a;\n"), (a, "")],
            "a::t",
            found(a),
        ),
        (
            "a macro of the file that declares its argument by a path, under an inline module",
            vec![
                (
                    TREE,
                    "macro_rules! declare { ($n:ident) => { #[path = \"real.rs\"] mod $n; }; }\n\
                     mod g { #[cfg(not(loom))] mod model; #[cfg(loom)] declare!(model); }\n",
                ),
                ("crates/kestrike/src/g/model.rs", ""),
            ],
            "g::model::t",
            Ok(None),
        ),
        (
            "a macro of the file that declares its argument by a path, at the file's top",
            vec![
                (
                    TREE,
                    "macro_rules! declare { ($n:ident) => { #[path = \"real.rs\"] mod $n; }; }\n\
                     #[cfg(not(loom))]\nmod model;\n#[cfg(loom)]\ndeclare!(model);\n",
                ),
                (model, ""),
            ],
            "model::t",
            Ok(None),
        ),
        (
            "a macro of the file named with U+212A and invoked with `K`",
            vec![(
                TREE,
                "macro_rules! ma\u{212a}e { () => { #[path = \"actual.rs\"] mod model; }; }\n\
                 mod group { maKe!(); }\n",
            )],
            "group::model::t",
            Ok(None),
        ),
        (
            "a macro of the file that declares an optional argument by a path",
            vec![(
                TREE,
                "macro_rules! declare { ($($n:ident)?) => { #[path = \"real.rs\"] mod $($n)?; }; }\n\
                 mod g { declare!(model); }\n",
            )],
            "g::model::t",
            Ok(None),
        ),
        (
            "a declaration in a file that defines no macro",
            vec![(TREE, "mod model;\n"), (model, "")],
            "model::t",
            found(model),
        ),
        (
            "a declaration beside a macro of the file whose tokens hold no `mod`",
            vec![
                (
                    TREE,
                    "macro_rules! emit { () => { fn made() {} }; }\nemit!();\nmod model;\n",
                ),
                (model, ""),
            ],
            "model::t",
            Ok(None),
        ),
    ];
    for (label, files, test, expected) in rows {
        assert_eq!(lookup(files, test), expected, "{label}");
    }
    let emitted = |invoked: &str| {
        let declared = format!(
            "macro_rules! emit {{ () => {{ mod model {{}} }}; }}\n#[cfg(loom)]\n{invoked}!();\n\
             #[cfg(not(loom))]\nmod model;\n"
        );
        recorded(vec![(TREE, declared.leak()), (model, "")], "model::t")
    };
    for invoked in ["emit", "other", "core::compile_error"] {
        let (found, asked) = emitted(invoked);
        assert_eq!(found, Ok(None), "{invoked}");
        assert_eq!(asked, [TREE], "{invoked}");
    }
    let (found, asked) = emitted("::core::compile_error");
    assert_eq!(found, Ok(Some(model.to_owned())));
    assert!(asked.iter().any(|path| path == model), "{asked:?}");
    let (_scratch, root, crate_dir) = scratch_crate("sources-climbing");
    written(&root, &[("model.rs", "")]);
    let climbing = |steps: usize| {
        let target = format!("{}model.rs", "../".repeat(steps));
        let declared = format!("mod group {{ #[path = \"{target}\"] mod model; }}\n");
        written(&crate_dir, &[("mod.rs", &declared)]);
        let asked = std::cell::RefCell::new(Vec::new());
        let found = super::module_file("group::model::t", &root, &spying(&root, &asked))
            .map(|found| found.map(|(path, _)| path))
            .map_err(|unread| unread.to_string());
        (target, found, asked.take())
    };
    let leaves = |target: &str| {
        Err(format!(
            "{TREE}:1: the target ../model.rs of the path attribute '{target}' holds a .. component"
        ))
    };
    let (_, found, asked) = climbing(4);
    assert_eq!(found, Ok(None), "no directory stands at group");
    assert_eq!(asked, [TREE, LIB]);
    let (target, found, asked) = climbing(5);
    assert_eq!(found, leaves(&target), "no directory stands at group");
    assert_eq!(asked, [TREE, LIB]);
    fs::create_dir(crate_dir.join("group")).expect("the directory is made");
    let (target, found, asked) = climbing(4);
    let inside = format!("crates/kestrike/src/group/{target}");
    assert_eq!(found, Ok(Some(inside)));
    assert!(asked.iter().any(|path| path == "model.rs"), "{asked:?}");
    let (target, found, asked) = climbing(5);
    assert_eq!(found, leaves(&target));
    assert_eq!(asked, [TREE, LIB]);
}

/// A macro invocation that starts an item of the module the lookup stands in is opaque unless its
/// path is `::core::compile_error` and its tokens hold no `mod`: a module declared once beside an
/// opaque invocation has no model source.
#[test]
fn a_declared_module_beside_an_item_macro_invocation_has_no_model_source() {
    let model = "crates/kestrike/src/model.rs";
    let rows: [(&str, &str, bool); 44] = [
        ("a macro another file defines", "emit!();", false),
        ("an include", "include!(\"decls.rs\");", false),
        (
            "a macro of the file that invokes another",
            "macro_rules! route { () => { actual!(); }; }\nroute!();",
            false,
        ),
        (
            "an invocation handed `mod` and the name apart",
            "#[cfg(loom)]\ndeclare!(mod, model);\n#[cfg(not(loom))]",
            false,
        ),
        (
            "a qualified thread local",
            "std::thread_local! { static A: u8 = const { 0 }; }",
            false,
        ),
        (
            "an invocation behind an outer attribute",
            "#[cfg(test)]\nthread_local! { static A: u8 = const { 0 }; }",
            false,
        ),
        (
            "an invocation behind a doc comment",
            "/// Made here.\nemit!();",
            false,
        ),
        (
            "an invocation behind an item's brace group",
            "fn f() {}\nemit! {}",
            false,
        ),
        (
            "an invocation behind an item's `;`",
            "use a::b;\nemit![];",
            false,
        ),
        ("a path of two names", "a::emit!();", false),
        ("a path of three names", "a::b::emit!();", false),
        ("a path from the crate root", "::a::emit!();", false),
        ("a path behind `$crate`", "$crate::emit!();", false),
        (
            "a shadowed definition",
            "macro_rules! emit { () => { mod model {} }; }\nmacro_rules! emit { () => {}; }\nemit!();",
            false,
        ),
        (
            "a definition inside a function",
            "fn f() { macro_rules! emit { () => { mod model {} }; } }\nemit!();",
            false,
        ),
        (
            "the cleared path without its leading `::`",
            "core::compile_error!(\"no\");",
            false,
        ),
        (
            "the cleared macro by its bare name",
            "compile_error!(\"no\");",
            false,
        ),
        (
            "the cleared path with a raw name",
            "::r#core::compile_error!(\"no\");",
            false,
        ),
        (
            "the cleared path with `mod` among its tokens",
            "::core::compile_error!(mod);",
            false,
        ),
        (
            "the cleared path beside a second invocation",
            "::core::compile_error!(\"no\");\nemit!();",
            false,
        ),
        (
            "the cleared path with `mod` inside two groups of its tokens",
            "::core::compile_error!({ (mod) });",
            false,
        ),
        (
            "the cleared path with `mod` in a string literal",
            "::core::compile_error!(\"mod\");",
            true,
        ),
        (
            "a raw keyword as a macro's name",
            "#[cfg(any())]\nr#impl! {}",
            false,
        ),
        (
            "a keyword before `!` and a brace group behind an attribute",
            "#[cfg(any())]\nimpl ! {}",
            true,
        ),
        (
            "a keyword before `!` and a brace group behind a parenthesis group",
            "impl Fn(u8) for ! {}",
            true,
        ),
        (
            "an invocation in a constant's initializer",
            "macro_rules! emit { () => { { mod model {} } }; }\nconst MADE: () = emit!();",
            true,
        ),
        (
            "an invocation in a constant's initializer that holds the module's name",
            "const MADE: () = emit! { mod model {} };",
            true,
        ),
        (
            "a shadowed definition that nothing invokes",
            "macro_rules! emit { () => { mod model {} }; }\nmacro_rules! emit { () => {}; }",
            true,
        ),
        (
            "a definition inside a function that nothing invokes",
            "fn f() { macro_rules! emit { () => { mod model {} }; } }",
            true,
        ),
        (
            "an invocation in a type alias",
            "type Made = emit!();",
            true,
        ),
        (
            "an invocation in an impl's header",
            "impl Tr for emit!() {}",
            true,
        ),
        (
            "a never type before an impl's body",
            "impl Tr for ! {}",
            true,
        ),
        (
            "an invocation inside an impl's body",
            "impl S { emit!(); }",
            true,
        ),
        (
            "an invocation in another inline module",
            "mod other { emit!(); }",
            true,
        ),
        (
            "a keyword before `::` and a macro's name in an impl's header",
            "impl Fn(u8) for ::m!() {}",
            true,
        ),
        (
            "a name before `::` and a macro's name in an impl's header",
            "impl Fn(u8) for a::m!() {}",
            true,
        ),
        (
            "a keyword before `::` and a macro's name behind an attribute",
            "#[cfg(any())]\nimpl ::m!() {}",
            true,
        ),
        (
            "a keyword before `::` and a path of two names in an impl's header",
            "impl Fn(u8) for ::a::m!() {}",
            true,
        ),
        ("a path of one name from the crate root", "::m!();", false),
        ("a path behind `crate`", "crate::emit!();", false),
        ("a path behind `self`", "self::emit!();", false),
        ("a path behind `super`", "super::emit!();", false),
        ("a path behind `Self`", "Self::emit!();", false),
        ("a path behind a raw keyword", "r#for::emit!();", false),
    ];
    for (label, beside, found) in rows {
        let tree = format!("{beside}\nmod model;\n");
        let expected = found.then(|| model.to_owned());
        assert_eq!(
            lookup(vec![(TREE, tree.leak()), (model, "")], "model::t"),
            Ok(expected),
            "{label}"
        );
    }
}

/// The lookup reads the item invocations of the one module it stands in, a file's top or an entered
/// inline module. A name that nothing declares under an inline module ends the walk in the enclosing
/// file where every item invocation of that module is cleared, or where the name is the last module
/// of the path and the one opaque invocation holds `mod`, the name and a brace group in which each
/// `mod` stands before a name and a brace group, holds a name directly behind each of its `mod`s,
/// and holds each name like the sought one in that brace form alone.
#[test]
fn the_lookup_reads_the_item_invocations_of_the_module_it_stands_in() {
    let child = "crates/kestrike/src/m.rs";
    let below = "crates/kestrike/src/m/model.rs";
    let nested = "crates/kestrike/src/g/model.rs";
    let deep = "crates/kestrike/src/a/g/model.rs";
    let storage = "crates/kestrike/src/storage.rs";
    let found = |path: &str| Ok(Some(path.to_owned()));
    let inline = |tree: &'static str| vec![(TREE, tree), (nested, "")];
    let two_deep = |tree: &'static str| vec![(TREE, tree), (deep, "")];
    type Row<'r> = (&'r str, Files, &'r str, Result<Option<String>, String>);
    let rows: Vec<Row<'_>> = vec![
        (
            "a macro of the parent file invoked in the child",
            vec![
                (
                    TREE,
                    "macro_rules! emit { () => { mod model {} }; }\nmod m;\n",
                ),
                (child, "emit!();\nmod model;\n"),
                (below, ""),
            ],
            "m::model::t",
            Ok(None),
        ),
        (
            "a macro of a file the parent loads, invoked in the child",
            vec![
                (TREE, "#[macro_use]\nmod macros;\nmod m;\n"),
                (child, "emit!();\nmod model;\n"),
                (below, ""),
            ],
            "m::model::t",
            Ok(None),
        ),
        (
            "a child that invokes no macro",
            vec![
                (TREE, "#[macro_use]\nmod macros;\nmod m;\n"),
                (child, "mod model;\n"),
                (below, ""),
            ],
            "m::model::t",
            found(below),
        ),
        (
            "the cleared path under a `cfg` beside a public module",
            vec![
                (
                    TREE,
                    "#[cfg(all(\n    target_arch = \"aarch64\",\n    not(target_feature = \"lse\")\n))]\n\
                     ::core::compile_error!(\n    \"the lse target feature is required\"\n);\n\npub mod storage;\n",
                ),
                (storage, ""),
            ],
            "storage::t",
            found(storage),
        ),
        (
            "an invocation among the file's items above an inline module",
            inline("emit!();\nmod g { mod model; }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "an invocation in a sibling inline module",
            inline("mod other { emit!(); }\nmod g { mod model; }\n"),
            "g::model::t",
            found(nested),
        ),
        (
            "an invocation in the inline module asked",
            inline("mod g { emit!(); mod model; }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "an invocation inside a function of the inline module asked",
            inline("mod g { fn f() { emit!(); } mod model; }\n"),
            "g::model::t",
            found(nested),
        ),
        (
            "an undeclared name beside `mod` and the name handed apart",
            inline("mod g { declare!(mod, model); }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body beside a second invocation",
            inline("mod g { m! { mod model { } } n!(); }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body beside a cleared invocation",
            inline("mod g { m! { mod model { } } ::core::compile_error!(\"no\"); }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "an undeclared name beside a cleared invocation alone",
            inline("mod g { ::core::compile_error!(\"no\"); }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "an undeclared name under an inline module without an invocation",
            inline("mod g { fn f() {} }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "two invocations that each hold the brace body",
            inline("mod g { m! { mod model {} } m! { mod model {} } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body beside the name's file form in one invocation",
            inline("mod g { m! { mod model {} mod model; } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body beside another name's file form",
            inline("mod g { m! { mod model {} mod other; } }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "a brace body that holds an inline module",
            inline("mod g { m! { mod model { mod inner {} } } }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "a brace body that holds a module named by a metavariable",
            inline("mod g { m! { mod model { mod $n {} } } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body that holds `mod` before a `;` two groups down",
            inline("mod g { m! { mod model { fn f() { mod inner; } } } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body whose name is spelled with U+212A",
            inline("mod g { m! { mod \u{212a} {} } }\n"),
            "g::K::t",
            found(TREE),
        ),
        (
            "a brace body beside its U+212A spelling in the file form",
            inline("mod g { m! { mod K {} mod \u{212a}; } }\n"),
            "g::K::t",
            Ok(None),
        ),
        (
            "a brace body outside ASCII beside another such name in the file form",
            inline("mod g { m! { mod \u{e9} {} mod e\u{301}; } }\n"),
            "g::\u{e9}::t",
            Ok(None),
        ),
        (
            "a brace body outside ASCII beside an ASCII name in the file form",
            inline("mod g { m! { mod \u{e9} {} mod x; } }\n"),
            "g::\u{e9}::t",
            found(TREE),
        ),
        (
            "a macro of the parent file that the child leaves uninvoked",
            vec![
                (
                    TREE,
                    "macro_rules! emit { () => { mod model {} }; }\nmod m;\n",
                ),
                (child, "mod model;\n"),
                (below, ""),
            ],
            "m::model::t",
            found(below),
        ),
        (
            "an invocation two inline modules down, in the module asked",
            two_deep("mod a { mod g { emit!(); mod model; } }\n"),
            "a::g::model::t",
            Ok(None),
        ),
        (
            "an invocation in a module of the same name under another parent",
            two_deep("mod b { mod g { emit!(); } }\nmod a { mod g { mod model; } }\n"),
            "a::g::model::t",
            found(deep),
        ),
        (
            "an invocation in a second body of the inline module asked",
            inline("#[cfg(a)]\nmod g { emit!(); }\n#[cfg(not(a))]\nmod g { mod model; }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "an undeclared name beside an invocation in a constant's initializer that holds its file form",
            inline("mod g { const MADE: () = emit! { mod model; }; }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "an undeclared name under an inline module beside a definition that holds `mod`",
            inline("macro_rules! d { () => { mod model; }; }\nmod g { fn f() {} }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "a brace body of another name alone",
            inline("mod g { m! { mod other {} } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a parenthesis group behind the name",
            inline("mod g { m! { mod model () } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a square group behind the name",
            inline("mod g { m! { mod model [] } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "`mod` in a group of its own before the name and a brace group",
            inline("mod g { m! { (mod) model {} } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "`mod` and the name in a group of their own before a brace group",
            inline("mod g { m! { (mod model) {} } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "another name's file form ahead of the brace body",
            inline("mod g { m! { mod other; mod model {} } }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "a brace body beside `mod` and the name handed apart",
            inline("mod g { m! { mod model {} mod, model } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body beside a module named by a metavariable",
            inline("mod g { m! { mod model {} mod $n; } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a module sought below a brace body that holds an invocation",
            inline("mod g { m! { mod model { declare!(deep); } } }\n"),
            "g::model::deep::t",
            Ok(None),
        ),
        (
            "a module sought below a brace body that holds it inline",
            inline("mod g { m! { mod model { mod inner {} } } }\n"),
            "g::model::inner::t",
            Ok(None),
        ),
        (
            "a brace body of another name outside ASCII",
            inline("mod g { m! { mod \u{fc} {} } }\n"),
            "g::\u{e9}::t",
            Ok(None),
        ),
        (
            "a brace body of the sought name outside ASCII",
            inline("mod g { m! { mod \u{fc} {} } }\n"),
            "g::\u{fc}::t",
            found(TREE),
        ),
        (
            "a brace body of the sought name inside another module's brace body",
            inline("mod g { m! { mod outer { mod model {} } } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body that holds another module's brace body",
            inline("mod g { m! { mod outer { mod model {} } } }\n"),
            "g::outer::t",
            found(TREE),
        ),
        (
            "a brace body of the sought name inside a function's body",
            inline("mod g { m! { fn f() { mod model {} } } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body that holds a module of its own name",
            inline("mod g { m! { mod model { mod model {} } } }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "a brace body beside `mod` before `_`",
            inline("mod g { m! { mod model {} mod _; } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body beside `mod` before a keyword and the name",
            inline("mod g { m! { mod model {} mod as model } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body beside `mod` before a raw keyword",
            inline("mod g { m! { mod model {} mod r#as; } }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "a brace body behind a keyword, sought by its raw name",
            inline("mod g { m! { mod type {} } }\n"),
            "g::r#type::case",
            Ok(None),
        ),
        (
            "a brace body behind a raw keyword, sought by its raw name",
            inline("mod g { m! { mod r#type {} } }\n"),
            "g::r#type::case",
            found(TREE),
        ),
        (
            "a brace body beside the name's file form inside another module's brace body",
            inline("mod g { m! { mod model {} mod other { mod model; } } }\n"),
            "g::model::t",
            Ok(None),
        ),
        (
            "a brace body beside the name's brace body inside another module's brace body",
            inline("mod g { m! { mod model {} mod other { mod model {} } } }\n"),
            "g::model::t",
            found(TREE),
        ),
        (
            "a brace body beside a module named by a metavariable inside another module's brace body",
            inline("mod g { m! { mod model {} mod other { mod $n {} } } }\n"),
            "g::model::t",
            Ok(None),
        ),
    ];
    for (label, files, test, expected) in rows {
        assert_eq!(lookup(files, test), expected, "{label}");
    }
}

/// The file [`super::module_file`] finds for `test`, and each path it asks its reader for in
/// order. The reader gives `tree` for `mod.rs` and `wrapper` for `lib.rs`, fails with `NotFound`
/// for a `None` one, and gives an empty text for every other path.
fn at_root(
    tree: Option<&str>,
    wrapper: Option<&str>,
    test: &str,
) -> (Result<Option<String>, String>, Vec<String>) {
    let asked = std::cell::RefCell::new(Vec::new());
    let read = |path: &str| -> io::Result<String> {
        asked.borrow_mut().push(path.to_owned());
        let held = match path {
            TREE => tree,
            LIB => wrapper,
            _ => Some(""),
        };
        held.map(str::to_owned)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    };
    let found = super::module_file(test, &top(), &read)
        .map(|found| found.map(|(path, _)| path))
        .map_err(|unread| unread.to_string());
    (found, asked.take())
}

/// The items of the crate root are those of `mod.rs` and of each root wrapper. A module declared
/// once at the root qualifies for lookup when each wrapper is readable, holds
/// `::core::include!("mod.rs");` as the sole opaque item invocation at its top, and declares at its
/// top only modules whose names are distinct from the sought name under the lookup rule. The rule
/// treats U+212A as `K` and considers two non-ASCII names a match.
#[test]
fn an_item_of_a_root_wrapper_counts_at_the_crate_root() {
    let model = "crates/kestrike/src/model.rs";
    let no_rust = "fn t() {\u{a0}}\n";
    let reason = rust_tokens::read(no_rust)
        .expect_err("U+00A0 is no white space")
        .reason()
        .to_string();
    let steps = [
        ("mod model;\n", "model::t", "model", model),
        ("mod g { fn t() {} }\n", "g::t", "g", TREE),
    ];
    for (tree, test, name, file) in steps {
        let wrapper = LIB;
        let looked = |held: Option<String>| at_root(Some(tree), held.as_deref(), test);
        let rows: [(&str, Option<String>, Result<bool, String>); 23] = [
            ("the include alone", Some(SPLICE.to_owned()), Ok(true)),
            ("the committed wrapper", Some(committed(wrapper)), Ok(true)),
            (
                "a declaration of another name under a false `cfg`",
                Some(format!(
                    "{SPLICE}#[cfg(any())]\n#[path = \"mod.rs\"]\nmod tree;\n"
                )),
                Ok(true),
            ),
            (
                "the cleared path beside the include",
                Some(format!("{SPLICE}::core::compile_error!(\"no\");\n")),
                Ok(true),
            ),
            (
                "a second item invocation",
                Some(format!("{SPLICE}emit!();\n")),
                Ok(false),
            ),
            (
                "the include without its leading path",
                Some("include!(\"mod.rs\");\n".to_owned()),
                Ok(false),
            ),
            (
                "the include without its leading `::`",
                Some("core::include!(\"mod.rs\");\n".to_owned()),
                Ok(false),
            ),
            (
                "the include by another crate's path",
                Some("::std::include!(\"mod.rs\");\n".to_owned()),
                Ok(false),
            ),
            (
                "the include in braces",
                Some("::core::include! { \"mod.rs\" }\n".to_owned()),
                Ok(false),
            ),
            (
                "the include in braces before a `;`",
                Some("::core::include! { \"mod.rs\" };\n".to_owned()),
                Ok(false),
            ),
            (
                "the include without its `;`",
                Some("::core::include!(\"mod.rs\")\n".to_owned()),
                Ok(false),
            ),
            (
                "the include of another file",
                Some("::core::include!(\"tree.rs\");\n".to_owned()),
                Ok(false),
            ),
            (
                "the include of a raw string",
                Some("::core::include!(r\"mod.rs\");\n".to_owned()),
                Ok(false),
            ),
            (
                "the include with a comma behind its string",
                Some("::core::include!(\"mod.rs\",);\n".to_owned()),
                Ok(false),
            ),
            ("the include twice", Some(SPLICE.repeat(2)), Ok(false)),
            (
                "a declaration of the sought name under a false `cfg`",
                Some(format!("{SPLICE}#[cfg(any())]\nmod {name};\n")),
                Ok(false),
            ),
            (
                "a declaration of the sought name inside an inline module",
                Some(format!("{SPLICE}mod other {{ mod {name}; }}\n")),
                Ok(true),
            ),
            (
                "an inline module of the sought name inside a function",
                Some(format!("{SPLICE}fn f() {{ mod {name} {{}} }}\n")),
                Ok(true),
            ),
            (
                "an item invocation inside an inline module",
                Some(format!("{SPLICE}mod other {{ emit!(); }}\n")),
                Ok(true),
            ),
            (
                "the include inside an inline module beside an item invocation",
                Some(format!("mod other {{ {SPLICE} }}\nemit!();\n")),
                Ok(false),
            ),
            (
                "a function beside the include",
                Some(format!("{SPLICE}fn t() {{}}\n")),
                Ok(true),
            ),
            ("a wrapper that cannot be read", None, Ok(false)),
            (
                "a wrapper that is no Rust",
                Some(no_rust.to_owned()),
                Err(format!("{wrapper}:1: {reason}")),
            ),
        ];
        for (label, held, expected) in rows {
            let followed = expected == Ok(true) && file != TREE;
            let expected = expected.map(|found| found.then(|| file.to_owned()));
            let (found, asked) = looked(held);
            assert_eq!(found, expected, "{wrapper}: {test}: {label}");
            let reads = if followed {
                vec![TREE, LIB, file, file]
            } else {
                vec![TREE, LIB]
            };
            assert_eq!(asked, reads, "{wrapper}: {test}: {label}");
        }
        let rewritten = [SPLICE.to_owned(), format!("{SPLICE}emit!();\n")];
        for held in [&rewritten[0], &rewritten[1], &rewritten[0]] {
            let expected = (*held == SPLICE).then(|| file.to_owned());
            assert_eq!(
                looked(Some(held.clone())).0,
                Ok(expected),
                "{wrapper}: {test}"
            );
        }
    }
    let alike = [
        ("K", "\u{212a}", false),
        ("K", "L", true),
        ("\u{e9}", "\u{fc}", false),
        ("\u{e9}", "x", true),
    ];
    for (sought, held, found) in alike {
        let file = format!("crates/kestrike/src/{sought}.rs");
        let (tree, wrapper) = (format!("mod {sought};\n"), format!("{SPLICE}mod {held};\n"));
        assert_eq!(
            at_root(Some(&tree), Some(&wrapper), &format!("{sought}::t")).0,
            Ok(found.then_some(file)),
            "{sought} beside {held} at the wrapper's top"
        );
    }
}

/// `lib.rs` is the library target's root by `crates/kestrike/Cargo.toml`: Cargo builds that target
/// from `src/lib.rs` when `package.autolib` is omitted or Boolean and the manifest has a `lib` table
/// with an implicit `path` or one that normalizes to `src/lib.rs`, or has no `lib` table and
/// `autolib` is omitted or `true`. The test targets Linux because the manifest reader
/// `measurement_frame::manifest_roots` is Linux-only.
#[cfg(target_os = "linux")]
#[test]
fn the_root_wrappers_are_the_files_that_include_the_module_tree() {
    let rooted = |manifest: &str| {
        let document = toml::de::DeTable::parse(manifest).expect("the manifest is TOML");
        let document = document.get_ref();
        let discovered = document
            .get("package")
            .and_then(|package| package.get_ref().get("autolib"))
            .map_or(Some(true), |autolib| autolib.get_ref().as_bool());
        let roots = crate::measurement_frame::manifest_roots(manifest).expect("the reader runs");
        discovered.is_some_and(|discovered| {
            roots.library() && (discovered || document.contains_key("lib"))
        })
    };
    assert!(
        rooted(&committed("crates/kestrike/Cargo.toml")),
        "the manifest gives the library target another root than src/lib.rs, or none"
    );
    let rows = [
        ("", true),
        ("autolib = true\n", true),
        ("[lib]\ndoctest = false\n", true),
        ("[lib]\npath = \"src/lib.rs\"\n", true),
        ("autolib = false\n[lib]\ndoctest = false\n", true),
        ("autolib = false\n[lib]\npath = \"src/lib.rs\"\n", true),
        ("autolib = false\n", false),
        ("autolib = \"true\"\n", false),
        ("autolib = \"true\"\n[lib]\npath = \"src/lib.rs\"\n", false),
        ("[lib]\npath = \"src/worker.rs\"\n", false),
        ("[lib]\npath = 1\n", false),
        ("[[lib]]\ndoctest = false\n", false),
    ];
    for (rest, root) in rows {
        let manifest = format!("[package]\nname = \"p\"\n{rest}");
        assert_eq!(rooted(&manifest), root, "{manifest}");
    }
    assert_eq!(super::WRAPPERS, ["lib.rs"]);
    assert!(committed(LIB).contains(SPLICE));
}

#[test]
fn a_test_named_at_the_crate_root_is_held_to_the_root_wrapper() {
    let no_rust = format!("{SPLICE}const A: u8 =\u{a0}1;\n");
    let reason = rust_tokens::read(&no_rust)
        .expect_err("U+00A0 is no white space")
        .reason()
        .to_string();
    let plain = Some("fn t() {}\n");
    let found = || Ok(Some(TREE.to_owned()));
    type Row<'r> = (
        &'r str,
        Option<&'r str>,
        Option<String>,
        Result<Option<String>, String>,
    );
    let rows: Vec<Row<'_>> = vec![
        ("the include alone", plain, Some(SPLICE.to_owned()), found()),
        (
            "the cleared path beside the include",
            plain,
            Some(format!("{SPLICE}::core::compile_error!(\"no\");\n")),
            found(),
        ),
        (
            "a declaration beside the include",
            plain,
            Some(format!("{SPLICE}mod t {{}}\n")),
            found(),
        ),
        (
            "a function inside an inline module of the wrapper",
            plain,
            Some(format!("{SPLICE}mod m {{ fn t() {{}} }}\n")),
            found(),
        ),
        (
            "a function pointer type beside the include",
            plain,
            Some(format!("{SPLICE}type Callback = fn();\n")),
            found(),
        ),
        (
            "an item invocation in `mod.rs`",
            Some("emit!();\nfn t() {}\n"),
            Some(SPLICE.to_owned()),
            found(),
        ),
        ("a wrapper that cannot be read", plain, None, Ok(None)),
        (
            "a second item invocation",
            plain,
            Some(format!("{SPLICE}emit!();\n")),
            Ok(None),
        ),
        (
            "a wrapper without the include",
            plain,
            Some("fn f() {}\n".to_owned()),
            Ok(None),
        ),
        ("the include twice", plain, Some(SPLICE.repeat(2)), Ok(None)),
        (
            "the include without its leading `::`",
            plain,
            Some("core::include!(\"mod.rs\");\n".to_owned()),
            Ok(None),
        ),
        (
            "the include inside an inline module beside an item invocation",
            plain,
            Some(format!("mod other {{ {SPLICE} }}\nemit!();\n")),
            Ok(None),
        ),
        (
            "a function beside the include",
            plain,
            Some(format!("{SPLICE}fn t() {{}}\n")),
            Ok(None),
        ),
        (
            "a function beside the include and another function in `mod.rs`",
            Some("fn other() {}\n"),
            Some(format!("{SPLICE}fn t() {{}}\n")),
            Ok(None),
        ),
        (
            "a wrapper that is no Rust",
            plain,
            Some(no_rust.clone()),
            Err(format!("{LIB}:2: {reason}")),
        ),
        (
            "a `mod.rs` that cannot be read",
            None,
            Some(SPLICE.to_owned()),
            Ok(None),
        ),
    ];
    for test in ["t", ""] {
        for (label, tree, wrapper, expected) in &rows {
            let (found, asked) = at_root(*tree, wrapper.as_deref(), test);
            assert_eq!(found, *expected, "{test:?}: {label}");
            let reads = if tree.is_some() {
                vec![TREE, LIB]
            } else {
                vec![TREE]
            };
            assert_eq!(asked, reads, "{test:?}: {label}");
        }
        let read = |path: &str| match path {
            TREE => Ok("fn t() {}\n".to_owned()),
            LIB => Ok(SPLICE.to_owned()),
            _ => Err(io::Error::from(io::ErrorKind::NotFound)),
        };
        assert_eq!(
            super::module_file(test, &top(), &read),
            Ok(Some((TREE.to_owned(), "fn t() {}\n".to_owned()))),
            "{test:?}"
        );
    }
}

#[test]
fn a_module_that_the_root_wrapper_alone_declares_has_no_model_source() {
    let model = "crates/kestrike/src/model.rs";
    let declaring = format!("{SPLICE}mod model;\n");
    assert_eq!(
        at_root(Some(""), Some(&declaring), "model::t"),
        (Ok(None), vec![TREE.to_owned()])
    );
    let (found, asked) = at_root(Some("mod model;\n"), Some(SPLICE), "model::t");
    assert_eq!(found, Ok(Some(model.to_owned())));
    assert_eq!(asked, [TREE, LIB, model, model]);
}

#[test]
fn a_refused_root_leaves_its_path_include_unreadable() {
    let include = "crates/kestrike/src/planted_sub/planted_extra.rs";
    let scratch = planted_package(&[include], None);
    let classify = |end: &str| {
        let root = format!(
            "{}#[path = \"planted_sub/planted_extra.rs\"]\nmod planted;\n{end}\n",
            committed(TREE)
        );
        let read = reader(vec![
            (TREE, text(root.clone())),
            (include, text(String::new())),
        ]);
        let scope = scope_files(
            &package_of(&scratch),
            &root_of(&scratch),
            &read,
            &top(),
            &package_sources,
        )
        .expect("the scope reads");
        let refusals: Vec<String> = messages(scope.refusals())
            .into_iter()
            .map(str::to_owned)
            .collect();
        (
            root,
            scope.included().contains(&include.to_owned()),
            refusals,
        )
    };
    let (root, included, refusals) = classify("/* open");
    let refusal = crate::rust_tokens::read(&root).expect_err("the comment stays open");
    assert!(!included);
    assert_eq!(
        refusals,
        [format!("{TREE}:{}: {}", refusal.line(), refusal.reason())]
    );
    let (_, included, refusals) = classify("// open");
    assert!(included);
    assert_eq!(refusals, Vec::<String>::new());

    let home = "crates/kestrike/src/planted_sub/mod.rs";
    let open = "mod planted_extra;\n/* open\n";
    let refusal = crate::rust_tokens::read(open).expect_err("the comment stays open");
    let read = reader(vec![
        (
            TREE,
            text(format!(
                "{}#[path = \"planted_sub/planted_extra.rs\"]\nmod planted;\n",
                committed(TREE)
            )),
        ),
        (home, text(open.to_owned())),
        (include, text(String::new())),
    ]);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    assert!(scope.included().contains(&include.to_owned()));
    assert_eq!(
        messages(scope.refusals()),
        [format!("{home}:2: {}", refusal.reason()).as_str()]
    );
}

#[test]
fn a_declaration_the_name_filter_passes_over_refuses_its_module_file() {
    let classify = |name: &str| {
        let include = format!("crates/kestrike/src/{name}/leaf.rs");
        let scratch = planted_package(&[&include], None);
        let root = format!(
            "{}mod {name} {{ mod leaf; }}\n#[cfg(test)]\n#[path = \"{name}/leaf.rs\"]\nmod helper;\n",
            committed(TREE)
        );
        let line = root.lines().count() - 3;
        let read = reader(vec![(TREE, text(root)), (&include, text(String::new()))]);
        let scope = scope_files(
            &package_of(&scratch),
            &root_of(&scratch),
            &read,
            &top(),
            &package_sources,
        )
        .expect("the scope reads");
        let refusals: Vec<String> = messages(scope.refusals())
            .into_iter()
            .map(str::to_owned)
            .collect();
        (
            scope.included().contains(&include),
            refusals,
            format!("{TREE}:{line}: a module declaration whose name the scope rule cannot read"),
            scope.stop().map(str::to_owned),
            line_of_stop(&format!("{TREE}:{line}"), super::FOREIGN),
        )
    };
    let (included, refusals, refusal, stop, named) = classify("a\u{b7}b");
    assert!(included);
    assert_eq!(refusals, [refusal]);
    assert_eq!(stop, Some(named));
    let (included, refusals, _, stop, _) = classify("ab");
    assert!(included);
    assert_eq!(refusals, Vec::<String>::new());
    assert_eq!(stop, None);
}

#[test]
fn a_module_file_with_one_refusal_and_no_declarations_is_read() {
    let include = "crates/kestrike/src/storage/planted_x.rs";
    let scratch = planted_package(&[include], None);
    let unread = |planted: &str| {
        let read = reader(vec![
            (STORAGE, text(planted.to_owned())),
            (include, text(String::new())),
        ]);
        scope_files(
            &package_of(&scratch),
            &root_of(&scratch),
            &read,
            &top(),
            &package_sources,
        )
        .expect("the scope reads")
        .unread()
        .contains(STORAGE)
    };
    assert!(!unread("m! { mod x; }\n"));
    assert!(unread("/* open\n"));
}

#[test]
fn a_module_file_the_two_readings_lex_apart_is_refused_where_it_is_read_live() {
    let child = "crates/kestrike/src/storage";
    let apart =
        "fn stray() { let _ = stringify!(\"a\"r\"\\\" /* \"); } // */ #[cfg(test)]\nmod fill;\n";
    let alike = "fn stray() { let _ = stringify!(\"a\" r\"b\"); } // #[cfg(test)]\nmod fill;\n";
    let sentence = format!(
        "{STORAGE}:1: the token reader and the test-only reading lex this file differently"
    );
    let refused = loads(&top(), STORAGE, child, apart, true);
    assert_eq!(messages(&refused.refusals), [sentence.as_str()]);
    assert!(refused.bare.is_empty());
    let dropped = "#!/*\nmod steps;\n";
    let at_two = sentence.replace(":1: ", ":2: ");
    let refused = loads(&top(), STORAGE, child, dropped, true);
    assert_eq!(messages(&refused.refusals), [at_two.as_str()]);
    assert!(refused.bare.is_empty());
    let full = loads(&top(), STORAGE, child, dropped, false);
    assert_eq!(full.refusals, vec![]);
    assert_eq!(
        full.bare.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "crates/kestrike/src/storage/steps.rs",
            "crates/kestrike/src/storage/steps/mod.rs"
        ]
    );
    for (source, live) in [(apart, false), (alike, true), (alike, false)] {
        let read = loads(&top(), STORAGE, child, source, live);
        assert_eq!(read.refusals, vec![], "{source:?} live {live}");
        assert!(
            read.bare.iter().any(|path| path == FILL),
            "{source:?} live {live}"
        );
    }
    let include = "crates/kestrike/src/storage/planted_x.rs";
    let scratch = planted_package(&[include], None);
    let unread = |planted: &str| {
        let read = reader(vec![
            (STORAGE, text(planted.to_owned())),
            (include, text(String::new())),
        ]);
        scope_files(
            &package_of(&scratch),
            &root_of(&scratch),
            &read,
            &top(),
            &package_sources,
        )
        .expect("the scope reads")
        .unread()
        .contains(STORAGE)
    };
    assert!(unread(apart));
    assert!(!unread(alike));
}

#[test]
fn a_macro_holding_a_raw_path_attribute_is_refused() {
    let child = "crates/kestrike/src/storage";
    let refusal = in_macro(1);
    for live in [false, true] {
        let raw = loads(
            &top(),
            STORAGE,
            child,
            "m! { #[r#path = \"x.rs\"] fn f() {} }\n",
            live,
        );
        assert_eq!(messages(&raw.refusals), [refusal.as_str()], "live {live}");
        let plain = loads(
            &top(),
            STORAGE,
            child,
            "m! { #[allow(unused)] fn f() {} }\n",
            live,
        );
        assert_eq!(plain.refusals, vec![], "live {live}");
    }
}

#[test]
fn a_path_among_a_macro_s_tokens_in_a_cfg_attr_is_no_path_attribute() {
    let child = "crates/kestrike/src/storage";
    let unread = format!("{STORAGE} holds a path attribute the scope rule cannot read");
    let marker = in_macro(1);
    let read = |source: &str, live: bool| loads(&top(), STORAGE, child, source, live);
    for live in [false, true] {
        let stringified = read(
            "#[cfg_attr(loom, doc = stringify!(path = \"x\"))]\nmod steps;\n",
            live,
        );
        assert_eq!(stringified.refusals, vec![], "live {live}");
        assert_eq!(
            stringified
                .bare
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "crates/kestrike/src/storage/steps.rs",
                "crates/kestrike/src/storage/steps/mod.rs"
            ],
            "live {live}"
        );
        let direct = read("#[cfg_attr(loom, path = \"x\")]\nmod steps;\n", live);
        assert_eq!(messages(&direct.refusals), [unread.as_str()], "live {live}");
        let in_a_macro = read(
            "m! { #[cfg_attr(loom, doc = stringify!([] path = \"x\"))] fn f() {} }\n",
            live,
        );
        assert_eq!(in_a_macro.refusals, vec![], "live {live}");
        let marked = read("m! { #[cfg_attr(loom, path = \"x\")] fn f() {} }\n", live);
        assert_eq!(messages(&marked.refusals), [marker.as_str()], "live {live}");
    }
}

fn in_macro(line: usize) -> String {
    format!("{STORAGE}:{line}: {MACRO_TOKENS}")
}

#[test]
fn the_macro_refusals_of_a_module_file_stand_in_source_order() {
    let child = "crates/kestrike/src/storage";
    for live in [false, true] {
        let declared = loads(
            &top(),
            STORAGE,
            child,
            "mod a { m!(mod x;); }\nn!(mod y;);\n",
            live,
        );
        assert_eq!(
            messages(&declared.refusals),
            [in_macro(1), in_macro(2)],
            "live {live}"
        );
    }
}

#[test]
fn the_classification_reads_each_declaration_the_lexer_yields() {
    let child = "crates/kestrike/src/storage";
    let steps = vec![
        "crates/kestrike/src/storage/steps.rs",
        "crates/kestrike/src/storage/steps/mod.rs",
    ];
    let inline_steps = vec![
        "crates/kestrike/src/storage/g/steps.rs",
        "crates/kestrike/src/storage/g/steps/mod.rs",
    ];
    let unpaired = format!("{STORAGE} holds a path attribute the scope rule cannot read");
    let escape = |line: usize| {
        format!("{STORAGE}:{line}: the path attribute holds an escape the scope rule cannot read")
    };
    let unnamed =
        format!("{STORAGE}:1: a module declaration whose name the scope rule cannot read");
    let attributed = "#[path = \"credit_steps.rs\"]\nmod steps;\n";
    let labeled = |name: &str| {
        format!(
            "fn f() -> bool {{\n    'a: {{\n        break 'a {name}!{{\n            {attributed}            \
             true\n        }}\n    }}\n}}\n"
        )
    };
    type Row = (
        &'static str,
        String,
        Vec<&'static str>,
        Vec<&'static str>,
        Vec<String>,
    );
    let rows: Vec<Row> = vec![
        (
            "a macro on a dropped first line",
            format!("#!m!(\n{attributed}"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a plain dropped first line",
            format!("#!/usr/bin/env run\n{attributed}"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a label before `!`",
            labeled(""),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a macro's name before `!`",
            labeled("m"),
            vec![],
            vec![],
            vec![in_macro(3)],
        ),
        (
            "a number before `!`, a text the compiler rejects behind its lexer",
            format!("0!{{\n{attributed}}}\n"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a doc comment between `!` and a group, a text the compiler rejects behind its lexer",
            format!("m! /** d */ {{\n{attributed}}}\n"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a doc comment between a name and `!`, a text the compiler rejects behind its lexer",
            format!("m /** d */ !{{\n{attributed}}}\n"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a group directly behind `!`",
            format!("m! {{\n{attributed}}}\n"),
            vec![],
            vec![],
            vec![in_macro(1)],
        ),
        (
            "U+200E behind `mod`",
            "mod\u{200e}steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![],
        ),
        (
            "a space behind `mod`",
            "mod steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![],
        ),
        (
            "a dropped first line with a space inside `/*`",
            "#!/ *\nmod steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![],
        ),
        (
            "a balanced macro on a dropped first line",
            format!("#!m!(mod hidden;)\n{attributed}"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a literal between `!` and a group, a text the compiler rejects behind its lexer",
            format!("m! \"gap\" {{\n{attributed}}}\n"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a suffixed literal before `!`, a text the compiler rejects behind its lexer",
            format!("\"text\"suffix! {{\n{attributed}}}\n"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a literal between a macro_rules name and its group, a text the compiler rejects \
             behind its lexer",
            format!("macro_rules! m \"gap\" {{\n{attributed}}}\n"),
            vec![],
            vec![STEPS],
            vec![],
        ),
        (
            "a macro_rules group behind its name",
            format!("macro_rules! m {{\n{attributed}}}\n"),
            vec![],
            vec![],
            vec![in_macro(1)],
        ),
        (
            "a doc comment between a name and `!` among an attribute's arguments, a text the \
             compiler rejects behind its lexer",
            "#[doc(bar /** d */ !(mod hidden;))]\nmod steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![],
        ),
        (
            "a macro among an attribute's arguments beside a declaration",
            "#[doc(bar !(mod hidden;))]\nmod steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![in_macro(1)],
        ),
        (
            "U+200E between `mod` and an inline name",
            "mod\u{200e}g { mod steps; }\n".to_owned(),
            inline_steps.clone(),
            vec![],
            vec![],
        ),
        (
            "U+200F between an inline name and its group",
            "mod g\u{200f}{ mod steps; }\n".to_owned(),
            inline_steps.clone(),
            vec![],
            vec![],
        ),
        (
            "a space between an inline name and its group",
            "mod g { mod steps; }\n".to_owned(),
            inline_steps.clone(),
            vec![],
            vec![],
        ),
        (
            "U+200F before a bare name",
            "mod\u{200f}steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![],
        ),
        (
            "U+00B7 in a name",
            "mod a\u{b7}b;\n".to_owned(),
            vec![],
            vec![],
            vec![unnamed.clone()],
        ),
        (
            "U+203F in a name",
            "mod a\u{203f}b;\n".to_owned(),
            vec![],
            vec![],
            vec![unnamed.clone()],
        ),
        (
            "a name of letters alone",
            "mod ab;\n".to_owned(),
            vec![
                "crates/kestrike/src/storage/ab.rs",
                "crates/kestrike/src/storage/ab/mod.rs",
            ],
            vec![],
            vec![],
        ),
        (
            "a combining mark in an inline name",
            "mod cafe\u{301} { mod steps; }\n".to_owned(),
            vec![],
            vec![],
            vec![unnamed.clone()],
        ),
        (
            "a path declaration among an attribute's arguments",
            "#[doc(#[path = \"credit_steps.rs\"] mod steps;)]\nfn f() {}\n".to_owned(),
            vec![],
            vec![],
            vec![unpaired.clone()],
        ),
        (
            "a bare declaration among an attribute's arguments",
            "#[doc(mod steps;)]\nfn f() {}\n".to_owned(),
            vec![],
            vec![],
            vec![],
        ),
        (
            "a macro among an attribute's arguments",
            "#[doc(m!(mod steps;))]\nfn f() {}\n".to_owned(),
            vec![],
            vec![],
            vec![in_macro(1)],
        ),
        (
            "a declaration among an inner attribute's arguments",
            "#![doc(mod x;)]\nmod steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![],
        ),
        (
            "a macro in an attribute's value",
            "#[doc = m!(mod steps;)]\nfn f() {}\nmod steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![in_macro(1)],
        ),
        (
            "a raw cfg_attr path",
            "#[r#cfg_attr(loom, path = \"x\")]\nmod steps;\n".to_owned(),
            steps.clone(),
            vec![],
            vec![unpaired.clone()],
        ),
        (
            "a raw cfg_attr path among a macro's tokens",
            "m! { #[r#cfg_attr(loom, path = \"x\")] fn f() {} }\n".to_owned(),
            vec![],
            vec![],
            vec![in_macro(1)],
        ),
        (
            "an escape in an inline body before one at the top",
            "mod g { #[path = \"a\\x62.rs\"] mod m; }\n#[path = \"c\\x64.rs\"]\nmod n;\n"
                .to_owned(),
            vec![],
            vec![],
            vec![escape(1), escape(2)],
        ),
    ];
    for (label, source, bare, attributed, refusals) in rows {
        for live in [false, true] {
            let declared = loads(&top(), STORAGE, child, &source, live);
            assert_eq!(
                (
                    declared.bare.iter().map(String::as_str).collect::<Vec<_>>(),
                    declared
                        .attributed
                        .keys()
                        .map(String::as_str)
                        .collect::<Vec<_>>(),
                    messages(&declared.refusals)
                ),
                (
                    bare.clone(),
                    attributed.clone(),
                    refusals.iter().map(String::as_str).collect::<Vec<_>>()
                ),
                "{label}, live {live}"
            );
        }
    }
}

#[test]
fn a_module_file_that_is_no_rust_ends_the_lookup() {
    let a = "crates/kestrike/src/a.rs";
    let open = "mod a;\n/* open\n";
    let refusal = crate::rust_tokens::read(open).expect_err("the comment stays open");
    assert_eq!(refusal.line(), 2);
    let read = root_reader(vec![(TREE, open), (a, "")]);
    assert_eq!(
        super::module_file("a::t", &top(), &read),
        Err(super::Unread::NoRust {
            file: TREE.to_owned(),
            line: 2,
            reason: refusal.reason().to_string(),
        })
    );
    let children = |asked: &[String], parent: &str| {
        let stem = parent.strip_suffix(".rs").unwrap_or(parent);
        asked
            .iter()
            .filter(|path| {
                path.starts_with(&format!("{stem}.")) || path.starts_with(&format!("{stem}/"))
            })
            .count()
    };
    let (found, asked) = recorded(vec![(TREE, open), (a, "")], "a::t");
    assert_eq!(found, Err(format!("{TREE}:2: {}", refusal.reason())));
    assert_eq!(asked, [TREE]);
    assert_eq!(children(&asked, "crates/kestrike/src/a.rs"), 0);
    let (found, asked) = recorded(vec![(TREE, "mod a;\n// open\n"), (a, "")], "a::t");
    assert_eq!(found, Ok(Some(a.to_owned())));
    assert!(asked.iter().any(|path| path == a), "{asked:?}");
    let aa = "crates/kestrike/src/a/a.rs";
    let (found, asked) = recorded(vec![(TREE, "mod a;\n"), (a, open), (aa, "")], "a::a::t");
    assert_eq!(found, Err(format!("{a}:2: {}", refusal.reason())));
    assert_eq!(children(&asked, aa), 0, "{asked:?}");
    let (found, asked) = recorded(
        vec![(TREE, "mod a;\n"), (a, "mod a;\n"), (aa, "")],
        "a::a::t",
    );
    assert_eq!(found, Ok(Some(aa.to_owned())));
    assert!(asked.iter().any(|path| path == aa), "{asked:?}");
    let b = "crates/kestrike/src/b.rs";
    let beside = || vec![(TREE, "mod a;\nmod b;\n"), (a, ""), (b, open)];
    let (found, asked) = recorded(beside(), "a::t");
    assert_eq!(found, Ok(Some(a.to_owned())));
    assert_eq!(children(&asked, b), 0, "{asked:?}");
    let (found, asked) = recorded(beside(), "b::t");
    assert_eq!(found, Ok(Some(b.to_owned())));
    assert!(asked.iter().any(|path| path == b), "{asked:?}");
}

fn recorded(files: Files, test: &str) -> (Result<Option<String>, String>, Vec<String>) {
    let asked = std::cell::RefCell::new(Vec::new());
    let planted = root_reader(files);
    let read = |path: &str| {
        asked.borrow_mut().push(path.to_owned());
        planted(path)
    };
    let found = super::module_file(test, &top(), &read)
        .map(|found| found.map(|(path, _)| path))
        .map_err(|unread| unread.to_string());
    (found, asked.take())
}

#[test]
fn the_classification_pairs_a_path_attribute_with_its_declaration() {
    let child = "crates/kestrike/src/storage";
    let cannot = format!("{STORAGE} holds a path attribute the scope rule cannot read");
    let rows = [
        ("nothing between", "\n", [true, true]),
        ("a comment between", "\n// note\n", [false, false]),
        (
            "an outer attribute between",
            "\n#[allow(dead_code)]\n",
            [true, true],
        ),
        ("a doc comment between", "\n/// note\n", [false, false]),
        ("U+200E behind the attribute", "\u{200e}\n", [false, false]),
    ];
    for (label, between, paired) in rows {
        let source = format!("#[path = \"credit_steps.rs\"]{between}mod steps;\n");
        for (live, paired) in [false, true].into_iter().zip(paired) {
            let declared = loads(&top(), STORAGE, child, &source, live);
            let expected: (Vec<&str>, Vec<&str>) = if paired {
                (vec![STEPS], vec![])
            } else {
                (vec![], vec![cannot.as_str()])
            };
            assert_eq!(
                (
                    declared.attributed.keys().map(String::as_str).collect(),
                    messages(&declared.refusals)
                ),
                expected,
                "{label}, live {live}"
            );
            assert!(declared.bare.is_empty(), "{label}, live {live}");
        }
    }
    for live in [false, true] {
        let unattributed = loads(&top(), STORAGE, child, "\n// note\nmod steps;\n", live);
        assert_eq!(
            unattributed
                .bare
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "crates/kestrike/src/storage/steps.rs",
                "crates/kestrike/src/storage/steps/mod.rs"
            ],
            "live {live}"
        );
    }
    let tested = "#[path = \"credit_steps.rs\"]\n#[cfg(test)]\nmod steps;\n";
    let live = loads(&top(), STORAGE, child, tested, true);
    assert_eq!((live.attributed.len(), live.refusals), (0, vec![]));
    let all = loads(&top(), STORAGE, child, tested, false);
    assert_eq!((all.attributed.len(), all.refusals), (1, vec![]));
    for refused in [
        "// #[path = \"x\"]\n#[path = \"credit_steps.rs\"]\nmod steps;\n",
        "/// #[path = \"x\"]\n#[path = \"credit_steps.rs\"]\nmod steps;\n",
        "#[path = \"credit_steps.rs\"]\n#[path = \"fill.rs\"]\nmod steps;\n",
        "#![path = \"credit_steps.rs\"]\nmod steps;\n",
        "#[path = \"credit_steps.rs\"]\nfn steps() {}\n",
        "#[path = \"credit_steps.rs\"]\nmod steps {}\n",
        "#[cfg_attr(loom, path = \"credit_steps.rs\")]\nmod steps;\n",
    ] {
        for live in [false, true] {
            let declared = loads(&top(), STORAGE, child, refused, live);
            assert_eq!(
                messages(&declared.refusals),
                [cannot.as_str()],
                "{refused:?}, live {live}"
            );
        }
    }
    let raw = loads(
        &top(),
        STORAGE,
        child,
        "#[r#path = \"credit_steps.rs\"]\nmod steps;\n",
        false,
    );
    assert_eq!(
        (
            raw.bare.len(),
            raw.attributed.len(),
            messages(&raw.refusals)
        ),
        (0, 0, vec![cannot.as_str()])
    );
    let escaped = loads(
        &top(),
        STORAGE,
        child,
        "#[cfg_attr(x, path = \"a\\x62.rs\")]\nmod a;\n",
        false,
    );
    assert_eq!(
        messages(&escaped.refusals),
        [
            format!("{STORAGE}:1: the path attribute holds an escape the scope rule cannot read"),
            cannot.clone()
        ]
    );
}

#[test]
fn the_classification_credits_names_of_letters_numbers_and_underscores() {
    let child = "crates/kestrike/src/storage";
    let read = |source: &str, live: bool| {
        let declared = loads(&top(), STORAGE, child, source, live);
        let refusals: Vec<String> = declared
            .refusals
            .iter()
            .map(|refusal| refusal.message.clone())
            .collect();
        (declared.bare.into_iter().collect::<Vec<_>>(), refusals)
    };
    let unnamed =
        format!("{STORAGE}:1: a module declaration whose name the scope rule cannot read");
    for live in [false, true] {
        for refused in ["mod e\u{301};\n", "mod \u{212a};\n"] {
            assert_eq!(
                read(refused, live),
                (vec![], vec![unnamed.clone()]),
                "{refused:?}, live {live}"
            );
        }
        for name in ["\u{e9}", "\u{2126}"] {
            let files = vec![
                format!("crates/kestrike/src/storage/{name}.rs"),
                format!("crates/kestrike/src/storage/{name}/mod.rs"),
            ];
            assert_eq!(
                read(&format!("mod {name};\n"), live),
                (files, vec![]),
                "{name}, live {live}"
            );
        }
    }
}

const LONE: &str = "a carriage return with no line feed behind it";

#[test]
fn the_lookup_refuses_a_file_with_a_lone_carriage_return_beside_its_crlf_control() {
    let model = "crates/kestrike/src/model.rs";
    let other = "crates/kestrike/src/other.rs";
    let below = "crates/kestrike/src/g.rs";
    let asserting = "fn t() {\n    assert!(held, \"the record holds\");\n}\n";
    let hidden = "// note\r/*\nemit!();\n// */\n";
    type Files<'f> = Vec<(&'f str, String)>;
    let looked = |files: &Files<'_>, test: &str, end: &str| {
        let read = |path: &str| -> io::Result<String> {
            files
                .iter()
                .find(|(file, _)| *file == path)
                .map(|(_, text)| text.replace('\r', end))
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        };
        let file = super::module_file(test, &top(), &read)
            .map(|found| found.map(|(path, _)| path))
            .map_err(|unread| unread.to_string());
        let site = super::loom_site(test, "the record holds", &top(), &read)
            .map_err(|unread| unread.to_string());
        (file, site)
    };
    let tree = |text: &str| (TREE, text.to_owned());
    let lib = (LIB, SPLICE.to_owned());
    let plain = (model, asserting.to_owned());
    type Row<'f> = (&'f str, Files<'f>, &'f str, &'f str, usize, &'f str, usize);
    let rows: [Row<'_>; 8] = [
        (
            "an item invocation of a module file hidden behind a line comment",
            vec![
                tree(&format!("{hidden}mod model;\n")),
                lib.clone(),
                plain.clone(),
            ],
            "model::t",
            TREE,
            1,
            model,
            2,
        ),
        (
            "an item invocation of the root wrapper hidden behind a line comment",
            vec![
                tree("mod model;\n"),
                (LIB, format!("{SPLICE}{hidden}")),
                plain.clone(),
            ],
            "model::t",
            LIB,
            2,
            model,
            2,
        ),
        (
            "a path attribute behind a line comment",
            vec![
                tree("// note\r#[path = \"other.rs\"]\nmod model;\n"),
                lib.clone(),
                plain.clone(),
                (other, format!("\n{asserting}")),
            ],
            "model::t",
            TREE,
            1,
            other,
            3,
        ),
        (
            "a module file below the root",
            vec![
                tree("mod g;\n"),
                lib.clone(),
                (below, "// a\rb\nmod model;\n".to_owned()),
                ("crates/kestrike/src/g/model.rs", asserting.to_owned()),
            ],
            "g::model::t",
            below,
            1,
            "crates/kestrike/src/g/model.rs",
            2,
        ),
        (
            "a model source above the assertion a failure names",
            vec![
                tree("mod model;\n"),
                lib.clone(),
                (model, format!("// a\rb\n{asserting}")),
            ],
            "model::t",
            model,
            1,
            model,
            4,
        ),
        (
            "between two tokens outside a comment",
            vec![tree("mod\rmodel;\n"), lib.clone(), plain.clone()],
            "model::t",
            TREE,
            1,
            model,
            2,
        ),
        (
            "the last byte of a model source",
            vec![
                tree("mod model;\n"),
                lib.clone(),
                (model, format!("{asserting}\r")),
            ],
            "model::t",
            model,
            4,
            model,
            2,
        ),
        (
            "the last byte of the root wrapper",
            vec![
                tree("mod model;\n"),
                (LIB, format!("{SPLICE}\r")),
                plain.clone(),
            ],
            "model::t",
            LIB,
            2,
            model,
            2,
        ),
    ];
    for (label, files, test, refused, line, found, at) in rows {
        let unread = format!("{refused}:{line}: {LONE}");
        assert_eq!(
            looked(&files, test, "\r"),
            (Err(unread.clone()), Err(unread)),
            "{label}"
        );
        let fed = looked(&files, test, "\n");
        let site = (found.to_owned(), at);
        assert_eq!(
            fed,
            (Ok(Some(found.to_owned())), Ok(Some(site))),
            "{label} with line feeds"
        );
        assert_eq!(looked(&files, test, "\r\n"), fed, "{label}'s control");
    }
}

#[test]
fn a_file_on_disk_with_a_lone_carriage_return_is_refused_through_the_decoding_reader() {
    let (_scratch, root, crate_dir) = scratch_crate("sources-lone-return");
    let read = |path: &str| read_decoded(&root, path);
    let model = "fn t() {\n    // a\rb\n    assert!(held, \"the slot is held\");\n}\n";
    let looked = |end: &str| {
        written(
            &crate_dir,
            &[("mod.rs", "mod m;\n"), ("m.rs", &model.replace('\r', end))],
        );
        super::loom_site("m::t", "the slot is held", &root, &read)
            .map_err(|unread| unread.to_string())
    };
    assert_eq!(
        looked("\r"),
        Err(format!("crates/kestrike/src/m.rs:2: {LONE}"))
    );
    let fed = looked("\n");
    assert_eq!(fed, Ok(Some(("crates/kestrike/src/m.rs".to_owned(), 4))));
    assert_eq!(looked("\r\n"), fed);
}

/// `standing` returns `((production, excluded), refusals)` for `include`, the one file that
/// `src/planted.rs` adds to a copy of the kernel package, with every refusal of the classification.
/// The scope reader gives each plant by its path.
fn standing(include: &str, plants: Vec<(&str, Plant)>) -> ((bool, bool), Vec<String>) {
    let scratch = planted_package(&[include], None);
    let read = reader(plants);
    let scope = scope_files(
        &package_of(&scratch),
        &root_of(&scratch),
        &read,
        &top(),
        &package_sources,
    )
    .expect("the scope reads");
    let listed = (
        scope.included().iter().any(|path| path == include),
        scope.excluded().iter().any(|path| path == include),
    );
    let refusals = messages(scope.refusals())
        .into_iter()
        .map(str::to_owned)
        .collect();
    (listed, refusals)
}

/// A bare declaration inside the inline modules of a module file above the included file's directory
/// loads the file relative to that module file's load base. The file takes the module file's
/// standing even when a test-only path attribute in the crate root names the same file. Each row
/// contains a label, the included file's path, the crate-root declarations, the module file's path,
/// its source, and the expected `(production, excluded)` pair. In the controls, every chain of
/// declarations that reaches the file passes a test-only item, so the scope classifies the file as
/// excluded. A
/// `scope_parent/mod.rs` read failure makes the scope report that path and still classify the
/// included file as excluded. The scope refuses a macro in `scope_parent/mod.rs` whose tokens
/// contain `mod` when the path attribute is test-only and skips reading the macro when the path
/// attribute is live. A path attribute
/// inside the inline module of `scope_parent/mod.rs` gives the refusal of a file declared outside
/// its module files.
#[test]
fn an_inline_module_of_a_module_file_above_declares_its_file() {
    let parent = "crates/kestrike/src/scope_parent/mod.rs";
    let sibling = "crates/kestrike/src/scope_parent.rs";
    let leaf = "crates/kestrike/src/scope_parent/ab/leaf.rs";
    let alias = "#[cfg(test)]\n#[path = \"scope_parent/ab/leaf.rs\"]\nmod helper;\n";
    let live = format!("mod scope_parent;\n{alias}");
    let inline = "mod ab { mod leaf; }\n";
    type Row<'r> = (&'r str, &'r str, &'r str, &'r str, &'r str, (bool, bool));
    let rows: [Row<'_>; 11] = [
        (
            "an inline module of a directory's module file beside a test-only alias",
            leaf,
            &live,
            parent,
            inline,
            (true, false),
        ),
        (
            "an inline module of a directory's module file alone",
            leaf,
            "mod scope_parent;\n",
            parent,
            inline,
            (true, false),
        ),
        (
            "an inline module of a sibling module file",
            leaf,
            &live,
            sibling,
            inline,
            (true, false),
        ),
        (
            "two inline modules, one inside the other",
            "crates/kestrike/src/scope_parent/a/b/leaf.rs",
            "mod scope_parent;\n#[cfg(test)]\n#[path = \"scope_parent/a/b/leaf.rs\"]\nmod helper;\n",
            parent,
            "mod a { mod b { mod leaf; } }\n",
            (true, false),
        ),
        (
            "a directory module under an inline module",
            "crates/kestrike/src/scope_parent/ab/leaf/mod.rs",
            "mod scope_parent;\n#[cfg(test)]\n#[path = \"scope_parent/ab/leaf/mod.rs\"]\nmod helper;\n",
            parent,
            inline,
            (true, false),
        ),
        (
            "the inline module in a root",
            "crates/kestrike/src/ab/leaf.rs",
            "mod ab { mod leaf; }\n#[cfg(test)]\n#[path = \"ab/leaf.rs\"]\nmod helper;\n",
            parent,
            "// no declaration\n",
            (true, false),
        ),
        (
            "a control: the module file declares nothing",
            leaf,
            &live,
            parent,
            "// no declaration\n",
            (false, true),
        ),
        (
            "a control: the inline module is test-only",
            leaf,
            &live,
            parent,
            "#[cfg(test)]\nmod ab { mod leaf; }\n",
            (false, true),
        ),
        (
            "a control: the module file is test-only",
            leaf,
            &format!("#[cfg(test)]\nmod scope_parent;\n{alias}"),
            parent,
            inline,
            (false, true),
        ),
        (
            "a control: no root declares the module file",
            leaf,
            alias,
            parent,
            inline,
            (false, true),
        ),
        (
            "a control: the inline module has another name",
            leaf,
            &live,
            parent,
            "mod abc { mod leaf; }\n",
            (false, true),
        ),
    ];
    for (label, include, declarations, module, held, expected) in rows {
        let root = format!("{}{declarations}", committed(TREE));
        let plants = vec![(TREE, text(root)), (module, text(held.to_owned()))];
        assert_eq!(standing(include, plants), (expected, vec![]), "{label}");
    }
    let rooted = |declarations: &str, held: &str| {
        let root = format!("{}{declarations}", committed(TREE));
        vec![(TREE, text(root)), (parent, text(held.to_owned()))]
    };
    let in_a_macro = "m! { mod other; }\n";
    assert_eq!(
        standing(leaf, rooted(&live, in_a_macro)),
        ((false, true), vec![format!("{parent}:1: {MACRO_TOKENS}")])
    );
    let by_path = "#[path = \"scope_parent/ab/leaf.rs\"]\nmod helper;\n";
    assert_eq!(
        standing(leaf, rooted(by_path, in_a_macro)),
        ((true, false), vec![])
    );
    let unread = vec![
        (TREE, text(format!("{}{live}", committed(TREE)))),
        (parent, Plant::Refused),
    ];
    let refusal = format!(
        "{parent} cannot be read to classify {leaf}: {}",
        io::Error::from(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(standing(leaf, unread), ((false, true), vec![refusal]));
    let (_scratch, root, crate_dir) = scratch_crate("sources-inline-attribute");
    let attributed = "mod ab {\n    #[path = \"leaf.rs\"]\n    mod other;\n}\n";
    written(
        &crate_dir,
        &[
            ("mod.rs", live.as_str()),
            ("scope_parent/mod.rs", attributed),
            ("scope_parent/ab/leaf.rs", ""),
        ],
    );
    let elsewhere = format!(
        "{leaf} is declared only by a path attribute outside its module files and the crate root, in \
         a file whose place in the crate the scope rule does not read"
    );
    assert_eq!(classified(&root, leaf), (vec![], vec![], vec![elsewhere]));
}

/// `Stands` selects the filesystem state of the component immediately before `..`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    Nothing,
    File,
    DanglingLink,
    LinkToFile,
    Directory,
    LinkToDirectory,
}

const STANDS: [Stands; 6] = [
    Stands::Nothing,
    Stands::File,
    Stands::DanglingLink,
    Stands::LinkToFile,
    Stands::Directory,
    Stands::LinkToDirectory,
];

impl Stands {
    /// `Stands::Nothing` leaves `directory` unchanged. `LinkToFile` and `LinkToDirectory` create
    /// targets named `a_file` and `a_directory`, respectively, beside `entry`.
    fn make(self, directory: &Path, entry: &str) {
        let at = directory.join(entry);
        match self {
            Stands::Nothing => {}
            Stands::File => fs::write(&at, "").expect("the file is written"),
            Stands::DanglingLink => symlink("nowhere", &at).expect("the link is made"),
            Stands::LinkToFile => {
                fs::write(at.with_file_name("a_file"), "").expect("the file is written");
                symlink("a_file", &at).expect("the link is made");
            }
            Stands::Directory => fs::create_dir_all(&at).expect("the directory is made"),
            Stands::LinkToDirectory => {
                fs::create_dir_all(at.with_file_name("a_directory"))
                    .expect("the directory is made");
                symlink("a_directory", &at).expect("the link is made");
            }
        }
    }

    fn is_directory(self) -> bool {
        matches!(self, Stands::Directory | Stands::LinkToDirectory)
    }
}

/// The model source lookup names a file through a `..` of a path attribute only where the component
/// the `..` cancels is a directory, links followed. Each row holds a label, the crate's files, the
/// entry made as each [`Stands`] value in turn, the test, and the name the lookup returns where that
/// entry is a directory or a link to one. For `Nothing`, `File`, `DanglingLink` and `LinkToFile` the
/// lookup returns `Ok(None)`.
#[test]
fn the_lookup_takes_a_parent_step_across_a_directory_alone() {
    type Row<'r> = (&'r str, &'r [(&'r str, &'r str)], &'r str, &'r str, &'r str);
    let rows: [Row<'_>; 6] = [
        (
            "a path attribute inside an inline module",
            &[
                (
                    "mod.rs",
                    "mod group { #[path = \"../../../../model.rs\"] mod model; }\n",
                ),
                ("../../../model.rs", "// the model\n"),
            ],
            "group",
            "group::model::t",
            "group/../../../../model.rs",
        ),
        (
            "a path attribute at a module file's top",
            &[
                ("mod.rs", "#[path = \"missing/../parent.rs\"]\nmod a;\n"),
                ("parent.rs", "// the parent\n"),
            ],
            "missing",
            "a::t",
            "missing/../parent.rs",
        ),
        (
            "a child of the file a path attribute names",
            &[
                ("mod.rs", "#[path = \"missing/../parent.rs\"]\nmod a;\n"),
                ("parent.rs", "mod child;\n"),
                ("child.rs", "// the child\n"),
            ],
            "missing",
            "a::child::t",
            "missing/../child.rs",
        ),
        (
            "a child of the file a path attribute names, under an inner path attribute",
            &[
                ("mod.rs", "#[path = \"missing/../parent.rs\"]\nmod a;\n"),
                ("parent.rs", "#![path = \"moved\"]\nmod child;\n"),
                ("child.rs", "// the child\n"),
                ("moved/child.rs", "// the moved child\n"),
            ],
            "missing",
            "a::child::t",
            "missing/../child.rs",
        ),
        (
            "two parent steps, the first across the entry",
            &[
                ("mod.rs", "#[path = \"sub/missing/../../m.rs\"]\nmod a;\n"),
                ("sub/x", ""),
                ("m.rs", "// the model\n"),
            ],
            "sub/missing",
            "a::t",
            "sub/missing/../../m.rs",
        ),
        (
            "two parent steps, the second across the entry",
            &[
                ("mod.rs", "#[path = \"sub/../missing/../m.rs\"]\nmod a;\n"),
                ("sub/x", ""),
                ("m.rs", "// the model\n"),
            ],
            "missing",
            "a::t",
            "sub/../missing/../m.rs",
        ),
    ];
    for (label, files, entry, test, name) in rows {
        for stands in STANDS {
            let (_scratch, root, crate_dir) = scratch_crate("sources-parent-step");
            written(&crate_dir, files);
            stands.make(&crate_dir, entry);
            let read = |path: &str| read_decoded(&root, path);
            let found = super::module_file(test, &root, &read)
                .map(|found| found.map(|(path, _)| path))
                .map_err(|unread| unread.to_string());
            let expected = stands
                .is_directory()
                .then(|| format!("{}/{name}", super::CRATE));
            assert_eq!(found, Ok(expected), "{label}: {stands:?}");
        }
    }
}

/// `classified` returns `(production, excluded, refusals)` of the scratch checkout `root` whose
/// kernel source file `package/src/k.rs` declares `included` as module `held`.
fn classified(root: &Path, included: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (included, excluded, refusals, _) = stopped(root, included);
    (included, excluded, refusals)
}

fn line_of_stop(place: &str, construct: &str) -> String {
    format!(
        "{place}: {construct}; no file is excluded, and each file the declarations would exclude \
         counts as production"
    )
}

/// `stopped` returns `(production, excluded, refusals, stop)` of the scratch checkout `root` whose
/// kernel source file `package/src/k.rs` declares `included` as module `held`.
fn stopped(root: &Path, included: &str) -> (Vec<String>, Vec<String>, Vec<String>, Option<String>) {
    stopped_through(root, included, &|path| read_decoded(root, path))
}

/// [`stopped`] with `read` as the classification's reader of the files under `root`.
fn stopped_through(
    root: &Path,
    included: &str,
    read: Reader<'_>,
) -> (Vec<String>, Vec<String>, Vec<String>, Option<String>) {
    let kernel = format!("#[path = \"../../{included}\"]\nmod held;\n");
    written(root, &[("package/src/k.rs", kernel.as_str())]);
    let scope = scope_files(&root.join("package"), root, read, root, &package_sources)
        .expect("the classification completes");
    let refusals = messages(scope.refusals())
        .into_iter()
        .map(str::to_owned)
        .collect();
    (
        scope.included().to_vec(),
        scope.excluded().to_vec(),
        refusals,
        scope.stop().map(str::to_owned),
    )
}

/// The classification gives a path attribute a place through a `..` only where the component the
/// `..` cancels is a directory, links followed. Each row holds a label, the root module's source,
/// the entry varied across [`Stands`], and whether a test-only path attribute also names `held.rs`.
/// Where the entry is a directory or a link to one, `held.rs` is production. For `Nothing`, `File`,
/// `DanglingLink` and `LinkToFile` the classification lists `held.rs` as excluded beside a test-only
/// path attribute, and otherwise refuses it as declared by no module file.
#[test]
fn the_classification_takes_a_parent_step_across_a_directory_alone() {
    let held = "crates/kestrike/src/held.rs";
    let alias = "#[cfg(test)]\n#[path = \"held.rs\"]\nmod helper;\n";
    let rows = [
        (
            "a path attribute at the root's top",
            "#[path = \"missing/../held.rs\"]\nmod held;\n".to_owned(),
            "missing",
            false,
        ),
        (
            "a path attribute inside an inline module",
            "mod group {\n    #[path = \"../held.rs\"]\n    mod held;\n}\n".to_owned(),
            "group",
            false,
        ),
        (
            "a path attribute beside a test-only one",
            format!("#[path = \"missing/../held.rs\"]\nmod held;\n{alias}"),
            "missing",
            true,
        ),
    ];
    for (label, module, entry, aliased) in rows {
        for stands in STANDS {
            let (_scratch, root, crate_dir) = scratch_crate("sources-parent-place");
            written(&crate_dir, &[("mod.rs", &module), ("held.rs", "")]);
            stands.make(&crate_dir, entry);
            let (included, excluded, refusals) = classified(&root, held);
            let label = format!("{label}: {stands:?}");
            if stands.is_directory() {
                assert_eq!(
                    (included, excluded),
                    (vec![held.to_owned()], vec![]),
                    "{label}"
                );
                assert_eq!(refusals, Vec::<String>::new(), "{label}");
            } else if aliased {
                let linked = matches!(stands, Stands::DanglingLink | Stands::LinkToFile);
                let expected = if linked {
                    (vec![held.to_owned()], vec![])
                } else {
                    (vec![], vec![held.to_owned()])
                };
                assert_eq!((included, excluded), expected, "{label}");
                assert_eq!(refusals, Vec::<String>::new(), "{label}");
            } else {
                let head =
                    format!("the kernel package includes {held} and no module file declares it");
                assert_eq!((included, excluded), (vec![], vec![]), "{label}");
                assert!(
                    matches!(refusals.as_slice(), [refusal] if refusal.starts_with(&head)),
                    "{label}: {refusals:?}"
                );
            }
        }
    }
}

/// Each row holds a label, the root module's source, the links as `(name, target)`, and the
/// outcome for `real/target.rs`: `Some(true)` for production, `Some(false)` for excluded, and
/// `None` for a file that no module file declares, which stands in neither list. In the rows
/// without a test-only declaration the link is the only candidate for declaring
/// `real/target.rs`: `Some(true)` means the link loads that file, and `None` that it loads another
/// file. Beside a test-only declaration a link under the source directory stops the exclusion, and
/// the file is production whatever its link loads.
#[test]
fn a_path_attribute_that_names_a_link_declares_the_file_the_link_leads_to() {
    let target = "crates/kestrike/src/real/target.rs";
    let tested = "#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n";
    let bare = "#[cfg(test)]\nmod real {\n    mod target;\n}\n";
    let live = "#[path = \"alias.rs\"]\nmod live;\n";
    let one: &[(&str, &str)] = &[("alias.rs", "real/target.rs")];
    type Row<'r> = (&'r str, String, &'r [(&'r str, &'r str)], Option<bool>);
    let rows: [Row<'_>; 11] = [
        ("the link alone", live.to_owned(), one, Some(true)),
        (
            "a bare declaration of the link alone",
            "mod alias;\n".to_owned(),
            one,
            Some(true),
        ),
        (
            "the link beside a test-only path attribute",
            format!("{live}{tested}"),
            one,
            Some(true),
        ),
        (
            "the link beside a test-only bare declaration",
            format!("{live}{bare}"),
            one,
            Some(true),
        ),
        (
            "a link that leads to a link, alone",
            live.to_owned(),
            &[("alias.rs", "middle.rs"), ("middle.rs", "real/target.rs")],
            Some(true),
        ),
        (
            "a link behind a directory link and a parent step, alone",
            "#[path = \"hop/../alias.rs\"]\nmod live;\n".to_owned(),
            &[("hop", "real"), ("alias.rs", "real/target.rs")],
            Some(true),
        ),
        (
            "the link under a test-only path attribute",
            format!("#[cfg(test)]\n{live}{tested}"),
            one,
            Some(true),
        ),
        (
            "a control: the test-only path attribute alone, with no link",
            tested.to_owned(),
            &[],
            Some(false),
        ),
        (
            "a control: the link leads to another file, alone",
            live.to_owned(),
            &[("alias.rs", "real/other.rs")],
            None,
        ),
        (
            "a control: a bare declaration of a link to another file, alone",
            "mod alias;\n".to_owned(),
            &[("alias.rs", "real/other.rs")],
            None,
        ),
        (
            "the link leads to another file beside a test-only path attribute",
            format!("{live}{tested}"),
            &[("alias.rs", "real/other.rs")],
            Some(true),
        ),
    ];
    for (label, module, links, production) in rows {
        let (_scratch, root, crate_dir) = scratch_crate("sources-link-target");
        let files = [
            ("mod.rs", module.as_str()),
            ("real/target.rs", ""),
            ("real/other.rs", ""),
        ];
        written(&crate_dir, &files);
        for (name, to) in links {
            symlink(to, crate_dir.join(name)).expect("the link is made");
        }
        let listed = vec![target.to_owned()];
        let (included, excluded, refusals) = classified(&root, target);
        let head = format!("the kernel package includes {target} and no module file declares it");
        match production {
            Some(true) => assert_eq!((included, excluded), (listed, vec![]), "{label}"),
            Some(false) => assert_eq!((included, excluded), (vec![], listed), "{label}"),
            None => assert_eq!((included, excluded), (vec![], vec![]), "{label}"),
        }
        assert_eq!(
            refusals
                .iter()
                .map(|found| found.starts_with(&head))
                .collect::<Vec<_>>(),
            vec![true; usize::from(production.is_none())],
            "{label}: {refusals:?}"
        );
    }
}

/// When the outermost `cfg_attr` predicate contains `path`, the scope rule records `mod steps;`
/// under it as bare and accepts a macro whose tokens hold the predicate. A `path` and `=` behind the
/// predicate, or in the predicate of a `cfg_attr` inside another, draws the path attribute refusal
/// at a declaration and the macro refusal inside a macro's tokens.
#[test]
fn path_in_the_predicate_of_a_cfg_attr_is_a_configuration_option() {
    let child = "crates/kestrike/src/storage";
    let cannot = format!("{STORAGE} holds a path attribute the scope rule cannot read");
    let bare = [
        "crates/kestrike/src/storage/steps.rs",
        "crates/kestrike/src/storage/steps/mod.rs",
    ];
    let rows = [
        (
            "#[cfg_attr(path = \"x\", allow(dead_code))]\nmod steps;\n",
            None,
        ),
        (
            "#[cfg_attr(not(path = \"x\"), allow(dead_code))]\nmod steps;\n",
            None,
        ),
        (
            "#[cfg_attr(any(path, path = \"x\"), allow(dead_code))]\nmod steps;\n",
            None,
        ),
        (
            "#[cfg_attr(r#path = \"x\", allow(dead_code))]\nmod steps;\n",
            None,
        ),
        (
            "#[cfg_attr(any(r#loom, path = \"x\"), allow(dead_code))]\nmod steps;\n",
            None,
        ),
        (
            "#[cfg_attr(r#loom, path = \"y.rs\")]\nmod steps;\n",
            Some(&cannot),
        ),
        (
            "#[cfg_attr(loom, cfg_attr(path = \"x\", allow(dead_code)))]\nmod steps;\n",
            Some(&cannot),
        ),
        (
            "#[cfg_attr(path = \"x\", path = \"y.rs\")]\nmod steps;\n",
            Some(&cannot),
        ),
        (
            "#[cfg_attr(path = \"x\", doc(path = \"y.rs\"))]\nmod steps;\n",
            Some(&cannot),
        ),
        (
            "#[cfg_attr(path = \"x\", cfg_attr(loom, path = \"y.rs\"))]\nmod steps;\n",
            Some(&cannot),
        ),
    ];
    for (source, refusal) in rows {
        for live in [false, true] {
            let declared = loads(&top(), STORAGE, child, source, live);
            let expected: Vec<&str> = refusal.map(String::as_str).into_iter().collect();
            assert_eq!(
                messages(&declared.refusals),
                expected,
                "{source:?}, live {live}"
            );
            assert_eq!(
                declared.bare.iter().map(String::as_str).collect::<Vec<_>>(),
                bare,
                "{source:?}, live {live}"
            );
            assert!(declared.attributed.is_empty(), "{source:?}, live {live}");
        }
    }
    let marker = in_macro(1);
    let macros = [
        (
            "m! { #[cfg_attr(path = \"x\", allow(dead_code))] fn f() {} }\n",
            None,
        ),
        (
            "m! { #[cfg_attr(not(path = \"x\"), allow(dead_code))] fn f() {} }\n",
            None,
        ),
        (
            "m! { #[cfg_attr(any(r#loom, path = \"x\"), allow(dead_code))] fn f() {} }\n",
            None,
        ),
        (
            "m! { #[cfg_attr(path = \"x\", path = \"y.rs\")] fn f() {} }\n",
            Some(&marker),
        ),
    ];
    for (source, refusal) in macros {
        for live in [false, true] {
            let declared = loads(&top(), STORAGE, child, source, live);
            let expected: Vec<&str> = refusal.map(String::as_str).into_iter().collect();
            assert_eq!(
                messages(&declared.refusals),
                expected,
                "{source:?}, live {live}"
            );
        }
    }
    let include = "crates/kestrike/src/storage/planted_steps.rs";
    let declared = format!(
        "{}#[cfg_attr(path = \"x\", allow(dead_code))]\nmod planted_steps;\n",
        committed(STORAGE)
    );
    assert_eq!(
        standing(include, vec![(STORAGE, text(declared))]),
        ((true, false), vec![])
    );
}

/// The classification refuses a root file, a module file or a path holder that holds a lone `\r`
/// at the line of that `\r`, ahead of the token reader's own refusal, where it reads the file's
/// tokens. Each row holds a label, the included file, the crate's files with `\r` at the line end
/// under test, and the `(production, excluded, refusals)` for `\r` and for `\n` or `\r\n`.
#[test]
fn the_classification_refuses_a_lone_carriage_return_where_it_reads_tokens() {
    let held = "crates/kestrike/src/held.rs";
    let below = "crates/kestrike/src/sub/held.rs";
    let holder = "crates/kestrike/src/other/h.rs";
    let nbsp = "fn f() {\u{a0}}\n";
    let reason = rust_tokens::read(nbsp)
        .expect_err("U+00A0 is no white space")
        .reason()
        .to_string();
    let lone = |file: &str, line: usize| vec![format!("{file}:{line}: {LONE}")];
    let elsewhere = format!(
        "{held} is declared only by a path attribute outside its module files and the crate root, in \
         a file whose place in the crate the scope rule does not read"
    );
    let decoy = "// a\rb\n#[path = \"../held.rs\"]\nmod decoy;\n";
    let lender = format!("// a\rb\n#[path = \"junk.rs\"]\nmod junk;\n{nbsp}");
    let production = |file: &str, refusals: Vec<String>| (vec![file.to_owned()], vec![], refusals);
    type Outcome = (Vec<String>, Vec<String>, Vec<String>);
    type Row<'r> = (&'r str, &'r str, Vec<(&'r str, String)>, Outcome, Outcome);
    let rows: Vec<Row<'_>> = vec![
        (
            "the root module file",
            held,
            vec![("mod.rs", "// a\rb\nmod held;\n".to_owned())],
            (vec![], vec![], lone(TREE, 1)),
            production(held, vec![]),
        ),
        (
            "the root wrapper",
            held,
            vec![
                ("mod.rs", "mod held;\n".to_owned()),
                ("lib.rs", format!("{SPLICE}// a\rb\n")),
            ],
            production(held, lone(LIB, 2)),
            production(held, vec![]),
        ),
        (
            "a path holder the classification parses",
            held,
            vec![("mod.rs", String::new()), ("other/h.rs", decoy.to_owned())],
            (vec![], vec![], lone(holder, 1)),
            (vec![], vec![], vec![elsewhere.clone()]),
        ),
        (
            "a path holder the classification parses, with a token the reader refuses",
            held,
            vec![
                ("mod.rs", String::new()),
                ("other/h.rs", format!("{decoy}{nbsp}")),
            ],
            (vec![], vec![], lone(holder, 1)),
            (vec![], vec![], vec![format!("{holder}:5: {reason}")]),
        ),
        (
            "a module file with a token the reader refuses",
            below,
            vec![
                ("mod.rs", "mod sub;\n".to_owned()),
                ("sub/mod.rs", format!("// a\rb\nmod held;\n{nbsp}")),
            ],
            (vec![], vec![], lone("crates/kestrike/src/sub/mod.rs", 1)),
            (
                vec![],
                vec![],
                vec![format!("crates/kestrike/src/sub/mod.rs:4: {reason}")],
            ),
        ),
        (
            "a path holder that lends a name, with a token the reader refuses",
            held,
            vec![
                ("mod.rs", "mod held;\n".to_owned()),
                ("junk.rs", String::new()),
                ("other/h.rs", lender.clone()),
            ],
            production(held, lone(holder, 1)),
            production(held, vec![format!("{holder}:5: {reason}")]),
        ),
    ];
    for (label, included, files, returned, fed) in rows {
        for (end, expected) in [("\r", &returned), ("\n", &fed), ("\r\n", &fed)] {
            let (_scratch, root, crate_dir) = scratch_crate("sources-lone-classified");
            for (path, text) in &files {
                written(&crate_dir, &[(path, &text.replace('\r', end))]);
            }
            written(&crate_dir, &[("held.rs", ""), ("sub/held.rs", "")]);
            assert_eq!(&classified(&root, included), expected, "{label}: {end:?}");
        }
    }
}

/// A path attribute whose literal holds `\n` or `\r\n` loads the file named with `\n`, which is
/// production. If the literal contains a lone `\r`, the classifier refuses the module file at that
/// line.
#[test]
fn a_path_literal_split_by_a_line_end_loads_the_file_its_bytes_name() {
    let split = "crates/kestrike/src/held\n.rs";
    for (end, expected) in [
        ("\n", (vec![split.to_owned()], vec![], vec![])),
        ("\r\n", (vec![split.to_owned()], vec![], vec![])),
        ("\r", (vec![], vec![], vec![format!("{TREE}:1: {LONE}")])),
    ] {
        let (_scratch, root, crate_dir) = scratch_crate("sources-split-literal");
        let module = format!("#[path = \"held{end}.rs\"]\nmod held;\n");
        written(&crate_dir, &[("mod.rs", &module), ("held\n.rs", "")]);
        assert_eq!(classified(&root, split), expected, "{end:?}");
    }
}

/// The search for path holders lists `split.rs`, whose `cfg_attr` holds `\n`, `\r\n` or a lone `\r`
/// between `path` and `=`, and passes over `plain.rs`, which holds `path =` behind the same line
/// end in a line comment. For a source with a non-UTF-8 filename, the result depends on its
/// contents: with the text of `plain.rs` the search lists `split.rs` alone, and with the text of
/// `split.rs` it returns an error of kind `InvalidData`.
#[test]
fn the_search_for_path_holders_reads_an_attribute_across_each_line_end() {
    let split = format!("{}/split.rs", super::CRATE);
    for end in ["\n", "\r\n", "\r"] {
        let (_scratch, root, crate_dir) = scratch_crate("sources-holder-line-end");
        let attribute = format!("#[cfg_attr(loom, path{end}= \"x.rs\")]\nmod x;\n");
        let plain = format!("mod plain;{end}// path = \"x.rs\"\n");
        written(
            &crate_dir,
            &[("split.rs", &attribute), ("plain.rs", &plain)],
        );
        let read = |path: &str| read_decoded(&root, path);
        let holders = |unnamed: Option<&str>| {
            let file = crate_dir.join(std::ffi::OsStr::from_bytes(b"\xff.rs"));
            match unnamed {
                Some(text) => fs::write(&file, text).expect("the source is written"),
                None => fs::remove_file(&file).expect("the source is removed"),
            }
            path_holders(&root, &read).map_err(|error| error.kind())
        };
        assert_eq!(holders(Some(&plain)), Ok(vec![split.clone()]), "{end:?}");
        assert_eq!(
            holders(Some(&attribute)),
            Err(io::ErrorKind::InvalidData),
            "{end:?}"
        );
        assert_eq!(holders(None), Ok(vec![split.clone()]), "{end:?}");
    }
}

/// `assigned` reads the groups that hold `path` directly before `=` at any depth and charges
/// their direct entries: none in a text without one, every group around one at 4,000 levels of
/// nesting, and the attribute's own group for one that stands ahead of 4,000 nested heads. Only
/// the nested `cfg_attr` text yields `Some((1, UNJUDGED))` as its stop.
#[test]
fn the_reading_of_path_before_an_equals_sign_adds_each_groups_entries_once() {
    let heads = 4_000;
    let nested = format!("{}{}", "#[a(".repeat(heads), ")]".repeat(heads));
    let rows = [
        (
            "attribute heads nested in their arguments",
            format!("{nested}\nfn f() {{}}\n"),
            0,
            None,
        ),
        (
            "`cfg_attr` heads nested in their lists, around one path",
            format!(
                "{} path = \"x\"{}\nmod m;\n",
                "#[cfg_attr(a, ".repeat(heads),
                ")]".repeat(heads)
            ),
            6 * heads + 1,
            Some((1, super::UNJUDGED)),
        ),
        (
            "attribute heads nested inside a macro's tokens",
            format!("m! {{ {nested} }}\n"),
            0,
            None,
        ),
        (
            "one path attribute ahead of the nested heads",
            format!("#[path = \"x.rs\"]\nmod m;\n{nested}\nfn f() {{}}\n"),
            3,
            None,
        ),
    ];
    for (label, text, charged, stop) in rows {
        let tokens = rust_tokens::read(&text).expect("the text is Rust");
        let (_, read) = super::assigned(&text, &tokens);
        assert_eq!(read, charged, "{label}");
        assert!(read <= tokens.entries().len(), "{label}");
        assert_eq!(super::held(&text).stop, stop, "{label}");
    }
}

/// The search charges at most `3 * text.len()` bytes behind the `cfg_attr` heads of a text, with and
/// without the predicates passed over, and each row pins the count it charges: each row repeats one
/// head 4,000 times, and the fourth holds one `path =` before the one `]`, which the first head
/// takes as its attribute.
#[test]
fn the_search_for_path_attributes_reads_a_bounded_count_of_bytes() {
    let heads = 4_000;
    let nested = format!("{} path = \"x\"]", "#[cfg_attr(a, ".repeat(heads));
    let rows = [
        (
            "heads that no bracket closes",
            "#[cfg_attr(".repeat(heads),
            0,
            [87_978, 91_977],
        ),
        (
            "heads that no bracket closes behind a lone carriage return",
            format!("// a\rb\n{}", "#[cfg_attr(loom, ".repeat(heads)),
            0,
            [135_978, 155_978],
        ),
        (
            "heads before one distant bracket",
            format!("{}]", "#[cfg_attr(any(a, b), c ".repeat(heads)),
            0,
            [191_978, 231_978],
        ),
        (
            "heads before one path and one bracket",
            nested,
            1,
            [112_000, 112_002],
        ),
        (
            "heads with a Unicode white space between `#` and `[`",
            "#\u{85}[cfg_attr(".repeat(heads),
            0,
            [103_974, 107_973],
        ),
    ];
    for (label, text, attributes, charged) in rows {
        for predicates in [false, true] {
            let (found, read) = super::scanned(&text, predicates);
            assert_eq!(
                read,
                charged[usize::from(predicates)],
                "{label}, predicates {predicates}"
            );
            let spans: Vec<(usize, usize)> = (0..attributes).map(|_| (0, text.len() - 5)).collect();
            assert_eq!(found, spans, "{label}, predicates {predicates}");
            assert!(
                read <= 3 * text.len(),
                "{label}, predicates {predicates}: {read} bytes read of {}",
                text.len()
            );
        }
        assert_eq!(super::path_attributes(&text).len(), attributes, "{label}");
    }
}

fn keys(root: &Path, source: &str) -> (Vec<String>, Vec<String>) {
    let declared = loads(root, TREE, super::CRATE, source, false);
    assert_eq!(declared.refusals, vec![], "{source:?}");
    (
        declared.attributed.keys().cloned().collect(),
        declared.led[1].iter().cloned().collect(),
    )
}

#[test]
fn a_link_whose_target_holds_a_parent_step_is_followed_as_the_system_follows_it() {
    let model = "crates/kestrike/src/real/model.rs";
    let between = "#[path = \"hop/model.rs\"]\nmod a;\n";
    let last = "#[path = \"alias.rs\"]\nmod a;\n";
    for stands in STANDS {
        let (_scratch, root, crate_dir) = scratch_crate("sources-link-step");
        written(&crate_dir, &[("real/model.rs", "// the model\n")]);
        stands.make(&crate_dir, "missing");
        symlink("missing/../real", crate_dir.join("hop")).expect("the link is made");
        symlink("missing/../real/model.rs", crate_dir.join("alias.rs")).expect("the link is made");
        let looked = |module: &str| {
            written(&crate_dir, &[("mod.rs", module)]);
            let asked = std::cell::RefCell::new(Vec::new());
            let found = super::module_file("a::t", &root, &spying(&root, &asked))
                .map(|found| found.map(|(path, _)| path))
                .map_err(|unread| unread.to_string());
            (found, asked.take().iter().any(|path| path == model))
        };
        let named = |name: &str| Ok(Some(format!("{}/{name}", super::CRATE)));
        if stands.is_directory() {
            assert_eq!(looked(between), (named("hop/model.rs"), true), "{stands:?}");
            assert_eq!(looked(last).0, named("alias.rs"), "{stands:?}");
            assert_eq!(
                keys(&root, between),
                (vec![model.to_owned()], vec![]),
                "{stands:?}"
            );
            let alias = format!("{}/alias.rs", super::CRATE);
            assert_eq!(
                keys(&root, last),
                (vec![alias], vec![model.to_owned()]),
                "{stands:?}"
            );
        } else {
            assert_eq!(looked(between), (Ok(None), false), "{stands:?}");
            assert_eq!(looked(last).0, Ok(None), "{stands:?}");
            assert_eq!(keys(&root, between), (vec![], vec![]), "{stands:?}");
            assert_eq!(keys(&root, last).1, Vec::<String>::new(), "{stands:?}");
        }
    }
}

#[test]
fn a_target_spelled_as_a_directory_names_no_module_file() {
    let plain = format!("{}/x.rs", super::CRATE);
    for directory in [false, true] {
        for (target, file) in [("x.rs", !directory), ("x.rs/", false), ("x.rs/.", false)] {
            let (_scratch, root, crate_dir) = scratch_crate("sources-directory-spelling");
            let module = format!("#[path = \"{target}\"]\nmod a;\n");
            written(&crate_dir, &[("mod.rs", &module)]);
            if directory {
                fs::create_dir(crate_dir.join("x.rs")).expect("the directory is made");
            } else {
                written(&crate_dir, &[("x.rs", "// the model\n")]);
            }
            let read = |path: &str| read_decoded(&root, path);
            let found = super::module_file("a::t", &root, &read)
                .map(|found| found.map(|(path, _)| path))
                .map_err(|unread| unread.to_string());
            let label = format!("{target:?}, a directory: {directory}");
            assert_eq!(found, Ok(file.then(|| plain.clone())), "{label}");
            let expected: Vec<String> = (target == "x.rs")
                .then(|| plain.clone())
                .into_iter()
                .collect();
            assert_eq!(keys(&root, &module).0, expected, "{label}");
        }
    }
}

/// A paired path attribute whose target is absolute or climbs out of the checkout ends the
/// classification before the classifier requests the target from the reader. An absolute target
/// that names the checkout's own `held.rs` triggers the absolute-path rejection when the
/// checkout's path fits a cooked literal as written. Where that path holds `\` or `"`, as it
/// does under the directory `back\slash`, the literal carries an escape: the attribute stops
/// every exclusion as `UNJUDGED` and `held.rs` counts as production.
#[test]
fn the_classification_holds_each_paired_path_attribute_to_the_checkout() {
    let held = "crates/kestrike/src/held.rs";
    let tested = "#[cfg(test)]\n#[path = \"held.rs\"]\nmod helper;\n";
    let classify = |planted: &dyn Fn(&Path) -> String, holder: &str, top: &str| {
        let scratch = Scratch::new("sources-paired-outside");
        let root = scratch.0.join(top);
        let root_module = planted(&root);
        written(
            &root.join(super::CRATE),
            &[
                ("lib.rs", SPLICE),
                ("mod.rs", root_module.as_str()),
                ("held.rs", ""),
                ("other/h.rs", holder),
            ],
        );
        let kernel = format!("#[path = \"../../{held}\"]\nmod held;\n");
        written(&root, &[("package/src/k.rs", kernel.as_str())]);
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&root, &asked);
        let scope = scope_files(&root.join("package"), &root, &read, &root, &package_sources)
            .map(|scope| {
                let stop = scope.stop().map(str::to_owned);
                (scope.included().to_vec(), scope.excluded().to_vec(), stop)
            })
            .map_err(|error| {
                assert!(crate::paths::Outside::of(&error).is_some(), "{error}");
                error.to_string()
            });
        let asked = asked.take();
        let outside = |path: &String| path.starts_with('/') || path.contains("outside");
        assert!(!asked.iter().any(outside), "{asked:?}");
        let plain = !root.to_string_lossy().contains(['\\', '"', '\r']);
        (scope, plain)
    };
    let nowhere = |_: &Path| format!("#[path = \"/nowhere/held.rs\"]\nmod live;\n{tested}");
    let (scope, _) = classify(&nowhere, "", "top");
    assert_eq!(
        scope,
        Err(format!(
            "{TREE}:1: the target /nowhere/held.rs of the path attribute '/nowhere/held.rs' is \
             absolute"
        ))
    );
    let same_file = |root: &Path| {
        let absolute = root.join(held).to_string_lossy().into_owned();
        let literal = absolute.replace('\\', "\\\\").replace('"', "\\\"");
        format!("#[path = \"{literal}\"]\nmod live;\n{tested}")
    };
    let unjudged = line_of_stop(&format!("{TREE}:1"), super::UNJUDGED);
    let escaped = Ok((vec![held.to_owned()], vec![], Some(unjudged)));
    let (scope, plain) = classify(&same_file, "", "top");
    if plain {
        assert_eq!(
            scope.map_err(
                |error| error.starts_with(&format!("{TREE}:1: the target /"))
                    && error.contains(&format!("/{held} of the path attribute "))
                    && error.ends_with(" is absolute")
            ),
            Err(true)
        );
    } else {
        assert_eq!(scope.map_err(|_| true), escaped);
    }
    let (scope, plain) = classify(&same_file, "", "back\\slash");
    assert!(!plain);
    assert_eq!(scope.map_err(|_| true), escaped);
    let aliased = |_: &Path| tested.to_owned();
    let climbing = "#[path = \"../../../../../outside/held.rs\"]\nmod live;\n";
    let (scope, _) = classify(&aliased, climbing, "top");
    assert_eq!(
        scope,
        Err(
            "crates/kestrike/src/other/h.rs:1: the target ../outside/held.rs of the path attribute \
             '../../../../../outside/held.rs' holds a .. component"
                .to_owned()
        )
    );
    let confined = |_: &Path| format!("#[path = \"held.rs\"]\nmod live;\n{tested}");
    assert_eq!(
        classify(&confined, "", "top").0,
        Ok((vec![held.to_owned()], vec![], None))
    );
    assert_eq!(
        classify(&aliased, "", "top").0,
        Ok((vec![], vec![held.to_owned()], None))
    );
}

#[test]
fn a_linked_module_file_s_children_load_beside_the_link() {
    let beside_link = "crates/kestrike/src/child.rs";
    let beside_target = "crates/kestrike/src/real/child.rs";
    let (_scratch, root, crate_dir) = scratch_crate("sources-link-children");
    written(
        &crate_dir,
        &[
            (
                "mod.rs",
                "#[path = \"alias.rs\"]\nmod live;\n#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n",
            ),
            ("real/target.rs", "mod child;\n"),
            ("real/child.rs", ""),
            ("child.rs", ""),
        ],
    );
    symlink("real/target.rs", crate_dir.join("alias.rs")).expect("the link is made");
    assert_eq!(
        classified(&root, beside_link),
        (vec![beside_link.to_owned()], vec![], vec![])
    );
    let (included, excluded, refusals, stop) = stopped(&root, beside_target);
    assert_eq!(
        (included, excluded, refusals),
        (vec![beside_target.to_owned()], vec![], vec![])
    );
    assert_eq!(
        stop,
        Some(line_of_stop("crates/kestrike/src/alias.rs", super::LINK))
    );
    fs::remove_file(crate_dir.join("alias.rs")).expect("the link is removed");
    fs::write(crate_dir.join("alias.rs"), "mod child;\n").expect("the file is written");
    assert_eq!(
        stopped(&root, beside_target),
        (vec![], vec![beside_target.to_owned()], vec![], None)
    );
}

#[test]
fn a_module_file_outside_the_source_directory_declares_through_its_inline_modules() {
    let leaf = "crates/kestrike/shared/ab/leaf.rs";
    let alias = "#[cfg(test)]\n#[path = \"../shared/ab/leaf.rs\"]\nmod helper;\n";
    let away = |line: usize| {
        Some(line_of_stop(
            &format!("crates/kestrike/src/mod.rs:{line}"),
            super::AWAY,
        ))
    };
    for (parent, expected) in [
        (
            "#[path = \"../shared/parent.rs\"]\nmod parent;\n",
            (vec![leaf.to_owned()], vec![], vec![], away(1)),
        ),
        (
            "#[cfg(test)]\n#[path = \"../shared/parent.rs\"]\nmod parent;\n",
            (vec![leaf.to_owned()], vec![], vec![], away(2)),
        ),
        ("", (vec![leaf.to_owned()], vec![], vec![], away(2))),
        (
            "#[path = \"../shared/mod.rs\"]\nmod parent;\n",
            (vec![leaf.to_owned()], vec![], vec![], away(1)),
        ),
        (
            "#[cfg(test)]\n#[path = \"../shared/mod.rs\"]\nmod parent;\n",
            (vec![leaf.to_owned()], vec![], vec![], away(2)),
        ),
    ] {
        let (_scratch, root, crate_dir) = scratch_crate("sources-outside-src");
        let inline = "mod ab { mod leaf; }\n";
        written(
            &crate_dir,
            &[
                ("mod.rs", format!("{parent}{alias}").as_str()),
                ("../shared/parent.rs", inline),
                ("../shared/mod.rs", inline),
                ("../shared/ab/leaf.rs", ""),
            ],
        );
        assert_eq!(stopped(&root, leaf), expected, "{parent:?}");
    }
    let (_scratch, root, crate_dir) = scratch_crate("sources-outside-src");
    written(
        &crate_dir,
        &[
            ("mod.rs", "#[path = \"../shared/mod.rs\"]\nmod parent;\n"),
            ("../shared/mod.rs", "mod ab { mod leaf; }\n"),
            ("../shared/ab/leaf.rs", ""),
        ],
    );
    assert_eq!(
        stopped(&root, leaf),
        (vec![leaf.to_owned()], vec![], vec![], away(1)),
        "the live parent alone, with no test-only declaration of the leaf"
    );
}

#[test]
fn a_directory_with_a_dot_in_its_name_has_no_sibling_module_file() {
    let dotted = "crates/kestrike/src/parent.v2/group/leaf.rs";
    let plain = "crates/kestrike/src/parent/group/leaf.rs";
    let (_scratch, root, crate_dir) = scratch_crate("sources-dotted-directory");
    written(
        &crate_dir,
        &[
            (
                "mod.rs",
                "mod parent;\n#[cfg(test)]\n#[path = \"parent.v2/group/leaf.rs\"]\nmod helper;\n",
            ),
            ("parent.rs", "mod group { mod leaf; }\n"),
            ("parent/group/leaf.rs", ""),
            ("parent.v2/group/leaf.rs", ""),
        ],
    );
    assert_eq!(
        classified(&root, dotted),
        (vec![], vec![dotted.to_owned()], vec![])
    );
    assert_eq!(
        classified(&root, plain),
        (vec![plain.to_owned()], vec![], vec![])
    );
}

#[test]
fn a_module_file_above_that_is_a_path_holder_gives_its_bare_declaration_its_own_standing() {
    let leaf = "crates/kestrike/src/scope_parent/ab/leaf.rs";
    let alias =
        "mod scope_parent;\n#[cfg(test)]\n#[path = \"scope_parent/ab/leaf.rs\"]\nmod helper;\n";
    let other = "#[path = \"x/leaf.rs\"]\nmod other;\n";
    for (attribute, expected) in [
        ("", (vec![leaf.to_owned()], vec![], vec![])),
        ("#[cfg(test)]\n", (vec![], vec![leaf.to_owned()], vec![])),
    ] {
        let (_scratch, root, crate_dir) = scratch_crate("sources-holder-above");
        let parent = format!("{attribute}mod ab {{ mod leaf; }}\n{other}");
        written(
            &crate_dir,
            &[
                ("mod.rs", alias),
                ("scope_parent/mod.rs", parent.as_str()),
                ("scope_parent/ab/leaf.rs", ""),
            ],
        );
        assert_eq!(classified(&root, leaf), expected, "{attribute:?}");
    }
}

#[test]
fn a_path_named_module_file_above_declares_from_the_directory_it_stands_in() {
    let elsewhere = |leaf: &str| {
        format!(
            "{leaf} is declared only by a path attribute outside its module files and the crate \
             root, in a file whose place in the crate the scope rule does not read"
        )
    };
    type Outcome = (Vec<String>, Vec<String>, Vec<String>);
    type Row<'r> = (
        &'r str,
        &'r str,
        &'r [(&'r str, &'r str)],
        fn(&str) -> Outcome,
    );
    let rows: [Row<'_>; 6] = [
        (
            "a path-named module file in a directory above",
            "crates/kestrike/src/scope_parent/ab/leaf.rs",
            &[
                (
                    "mod.rs",
                    "mod scope_parent;\n#[cfg(test)]\n#[path = \"scope_parent/ab/leaf.rs\"]\nmod helper;\n",
                ),
                ("scope_parent/mod.rs", "#[path = \"host.rs\"]\nmod host;\n"),
                ("scope_parent/host.rs", "mod ab { mod leaf; }\n"),
            ],
            |leaf| (vec![leaf.to_owned()], vec![], vec![]),
        ),
        (
            "the same under a test-only path attribute",
            "crates/kestrike/src/scope_parent/ab/leaf.rs",
            &[
                (
                    "mod.rs",
                    "mod scope_parent;\n#[cfg(test)]\n#[path = \"scope_parent/ab/leaf.rs\"]\nmod helper;\n",
                ),
                (
                    "scope_parent/mod.rs",
                    "#[cfg(test)]\n#[path = \"host.rs\"]\nmod host;\n",
                ),
                ("scope_parent/host.rs", "mod ab { mod leaf; }\n"),
            ],
            |leaf| (vec![], vec![leaf.to_owned()], vec![]),
        ),
        (
            "a path-named module file in the crate's source directory",
            "crates/kestrike/src/ab/leaf.rs",
            &[
                (
                    "mod.rs",
                    "#[path = \"host.rs\"]\nmod host;\n#[cfg(test)]\n#[path = \"ab/leaf.rs\"]\nmod helper;\n",
                ),
                ("host.rs", "mod ab { mod leaf; }\n"),
            ],
            |leaf| (vec![leaf.to_owned()], vec![], vec![]),
        ),
        (
            "the same under a test-only path attribute",
            "crates/kestrike/src/ab/leaf.rs",
            &[
                (
                    "mod.rs",
                    "#[cfg(test)]\n#[path = \"host.rs\"]\nmod host;\n#[cfg(test)]\n#[path = \"ab/leaf.rs\"]\nmod helper;\n",
                ),
                ("host.rs", "mod ab { mod leaf; }\n"),
            ],
            |leaf| (vec![], vec![leaf.to_owned()], vec![]),
        ),
        (
            "a path attribute inside an inline module of a path-named module file above",
            "crates/kestrike/src/a/ab/leaf.rs",
            &[
                (
                    "mod.rs",
                    "#[path = \"a/x.rs\"]\nmod x;\n#[cfg(test)]\n#[path = \"a/ab/leaf.rs\"]\nmod helper;\n",
                ),
                (
                    "a/x.rs",
                    "mod ab {\n    #[path = \"leaf.rs\"]\n    mod y;\n}\n",
                ),
            ],
            |_| (vec![], vec![], vec![]),
        ),
        (
            "the same module file with a bare declaration in place of the path attribute",
            "crates/kestrike/src/a/ab/leaf.rs",
            &[
                (
                    "mod.rs",
                    "#[path = \"a/x.rs\"]\nmod x;\n#[cfg(test)]\n#[path = \"a/ab/leaf.rs\"]\nmod helper;\n",
                ),
                ("a/x.rs", "mod ab {\n    mod leaf;\n}\n"),
            ],
            |leaf| (vec![leaf.to_owned()], vec![], vec![]),
        ),
    ];
    for (at, (label, leaf, files, expected)) in rows.into_iter().enumerate() {
        let (_scratch, root, crate_dir) = scratch_crate("sources-path-named-above");
        written(&crate_dir, files);
        written(&root, &[(leaf, "")]);
        let mut expected = expected(leaf);
        if at == 4 {
            expected.2.push(elsewhere(leaf));
        }
        assert_eq!(classified(&root, leaf), expected, "{label}");
    }
}

#[test]
fn a_file_a_link_under_the_source_directory_leads_to_is_never_excluded() {
    let target = "crates/kestrike/src/real/target.rs";
    let tested = "mod other;\n#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n";
    type Row<'r> = (&'r str, &'r str, Option<(&'r str, &'r str)>, bool);
    let rows: [Row<'_>; 7] = [
        (
            "a live path attribute in a holder outside the target's directory names a link",
            "#[path = \"alias.rs\"]\nmod live;\n",
            Some(("other/alias.rs", "../real/target.rs")),
            true,
        ),
        (
            "the same holder, its target a regular file",
            "#[path = \"alias.rs\"]\nmod live;\n",
            None,
            false,
        ),
        (
            "a live bare declaration in a module file outside the directories searched",
            "mod alias;\n",
            Some(("other/alias.rs", "../real/target.rs")),
            true,
        ),
        (
            "the same module file, its target a regular file",
            "mod alias;\n",
            None,
            false,
        ),
        (
            "a live bare declaration through a link to the target's directory",
            "mod group { mod target; }\n",
            Some(("other/group", "../real")),
            true,
        ),
        (
            "the same module file, the directory a real one",
            "mod group { mod target; }\n",
            None,
            false,
        ),
        (
            "a link the system cannot follow, its target's text across a missing entry",
            "mod alias;\n",
            Some(("other/alias.rs", "missing/../../real/target.rs")),
            true,
        ),
    ];
    for (label, module, link, production) in rows {
        let (_scratch, root, crate_dir) = scratch_crate("sources-linked-guard");
        written(
            &crate_dir,
            &[
                ("mod.rs", tested),
                ("other/mod.rs", module),
                ("real/target.rs", ""),
            ],
        );
        match link {
            Some((name, to)) => symlink(to, crate_dir.join(name)).expect("the link is made"),
            None => written(
                &crate_dir,
                &[("other/alias.rs", ""), ("other/group/target.rs", "")],
            ),
        }
        let listed = vec![target.to_owned()];
        let expected = if production {
            (listed, vec![], vec![])
        } else {
            (vec![], listed, vec![])
        };
        assert_eq!(classified(&root, target), expected, "{label}");
    }
}

#[test]
fn an_undeclared_file_names_the_module_files_read_above_it() {
    let leaf = "crates/kestrike/src/scope_parent/ab/leaf.rs";
    let (_scratch, root, crate_dir) = scratch_crate("sources-undeclared-above");
    written(
        &crate_dir,
        &[
            (
                "mod.rs",
                "mod scope_parent;\n#[path = \"named.rs\"]\nmod named;\n",
            ),
            ("named.rs", ""),
            ("scope_parent/mod.rs", ""),
            ("scope_parent/ab/leaf.rs", ""),
        ],
    );
    let searched = [
        "scope_parent/ab/mod.rs",
        "scope_parent/ab.rs",
        "scope_parent/ab/named.rs",
        "scope_parent/mod.rs",
        "mod.rs",
        "lib.rs",
        "named.rs",
    ]
    .map(|file| format!("'{}/{file}'", super::CRATE));
    let sentence = format!(
        "the kernel package includes {leaf} and no module file declares it through declarations \
         that reach the crate root; searched [{}] and the crate's path attributes",
        searched.join(", ")
    );
    assert_eq!(classified(&root, leaf), (vec![], vec![], vec![sentence]));
}

#[test]
fn the_search_for_path_holders_reads_a_predicate_as_a_path_attribute() {
    let (_scratch, root, crate_dir) = scratch_crate("sources-holder-predicate");
    written(
        &crate_dir,
        &[
            (
                "only.rs",
                "#[cfg_attr(path = \"x\", allow(dead_code))]\nmod x;\n",
            ),
            (
                "paren.rs",
                "#[cfg_attr(feature = \"(\", path = \"x.rs\")]\nmod x;\n",
            ),
            ("plain.rs", "#[cfg_attr(loom, allow(dead_code))]\nmod x;\n"),
        ],
    );
    let read = |path: &str| read_decoded(&root, path);
    let holders = path_holders(&root, &read).map_err(|error| error.kind());
    let listed = ["only.rs", "paren.rs"].map(|name| format!("{}/{name}", super::CRATE));
    assert_eq!(holders, Ok(listed.to_vec()));
}

#[test]
fn a_path_holder_no_search_above_visits_keeps_the_refusal_of_its_bare_declaration() {
    let leaf = "crates/kestrike/src/scope_parent/ab/leaf.rs";
    let alias =
        "mod scope_parent;\n#[cfg(test)]\n#[path = \"scope_parent/ab/leaf.rs\"]\nmod helper;\n";
    let holder = "mod ab { mod leaf; }\n#[path = \"x/leaf.rs\"]\nmod other;\n";
    let elsewhere = format!(
        "{leaf} is declared only by a path attribute outside its module files and the crate root, in \
         a file whose place in the crate the scope rule does not read"
    );
    for (name, expected) in [
        (
            "scope_parent/lib.rs",
            (vec![], vec![], vec![elsewhere.clone()]),
        ),
        (
            "scope_parent/main.rs",
            (vec![], vec![], vec![elsewhere.clone()]),
        ),
        (
            "scope_parent/mod.rs",
            (vec![leaf.to_owned()], vec![], vec![]),
        ),
    ] {
        let (_scratch, root, crate_dir) = scratch_crate("sources-unvisited-holder");
        written(
            &crate_dir,
            &[
                ("mod.rs", alias),
                (name, holder),
                ("scope_parent/ab/leaf.rs", ""),
            ],
        );
        assert_eq!(classified(&root, leaf), expected, "{name}");
    }
}

#[test]
fn a_module_file_a_path_attribute_above_loads_passes_its_refusal_to_its_children() {
    let child = "crates/kestrike/src/a/ab/child.rs";
    let elsewhere = format!(
        "{child} is declared only by a path attribute outside its module files and the crate root, \
         in a file whose place in the crate the scope rule does not read"
    );
    let alias = "#[cfg(test)]\n#[path = \"a/ab/child.rs\"]\nmod helper;\n";
    for (loader, expected) in [
        (
            "mod ab {\n    #[path = \"leaf.rs\"]\n    mod y;\n}\n",
            (vec![], vec![], vec![elsewhere.clone()]),
        ),
        ("", (vec![], vec![child.to_owned()], vec![])),
    ] {
        let (_scratch, root, crate_dir) = scratch_crate("sources-attribute-above-parent");
        written(
            &crate_dir,
            &[
                (
                    "mod.rs",
                    format!("#[path = \"a/x.rs\"]\nmod x;\n{alias}").as_str(),
                ),
                ("a/x.rs", loader),
                ("a/ab/leaf.rs", "mod child;\n"),
                ("a/ab/child.rs", ""),
            ],
        );
        assert_eq!(classified(&root, child), expected, "{loader:?}");
    }
}

#[test]
fn a_path_holder_the_search_by_name_cannot_judge_excludes_no_file() {
    let target = "crates/kestrike/src/real/target.rs";
    let tested = "mod other;\n#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n";
    let elsewhere = format!(
        "{target} is declared only by a path attribute outside its module files and the crate root, \
         in a file whose place in the crate the scope rule does not read"
    );
    let production = || (vec![target.to_owned()], vec![], vec![]);
    let rows = [
        (
            "an escape in the literal",
            "#[path = \"../real/t\\x61rget.rs\"]\nmod live;\n",
            production(),
        ),
        (
            "an escape in a cfg_attr literal",
            "#[cfg_attr(all(), path = \"../real/t\\x61rget.rs\")]\nmod live;\n",
            production(),
        ),
        (
            "a path attribute on an inline module",
            "#[path = \"../real\"]\nmod moved { mod target; }\n",
            production(),
        ),
        (
            "the literal written plainly",
            "#[path = \"../real/target.rs\"]\nmod live;\n",
            (vec![], vec![], vec![elsewhere]),
        ),
        (
            "a plain path attribute of another file",
            "#[path = \"../real/other.rs\"]\nmod live;\n",
            (vec![], vec![target.to_owned()], vec![]),
        ),
        (
            "a path attribute in a comment alone",
            "// a #[path] attribute loads a file\nmod plain;\n",
            (vec![], vec![target.to_owned()], vec![]),
        ),
    ];
    for (label, holder, expected) in rows {
        let (_scratch, root, crate_dir) = scratch_crate("sources-unjudged-holder");
        written(
            &crate_dir,
            &[
                ("mod.rs", tested),
                ("other/mod.rs", holder),
                ("real/target.rs", ""),
            ],
        );
        assert_eq!(classified(&root, target), expected, "{label}");
    }
}

/// `Outcome` describes the expected outcome for a tree's included file.
#[derive(Clone, Copy)]
enum Outcome {
    /// `Stopped` expects production with no refusal and a stop's line for this place under the
    /// crate's source directory and this construct.
    Stopped(&'static str, &'static str),
    /// `Excluded` expects the scope to exclude the file and return `None` for the stop.
    Excluded,
    /// `Production` expects production with no refusal and `None` for the stop.
    Production,
}

/// Each `Tree` contains a label, the files under the crate's source directory, the links
/// as `(name, target)`, the included file under the crate's source directory, and the outcome. In a
/// link's name and target `{beside}` stands for a directory beside the checkout and `{src}` for
/// the crate's source directory.
type Tree = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static [(&'static str, &'static str)],
    &'static str,
    Outcome,
);

const ALIASED: &str = "mod other;\n#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n";
const PLAIN: &str = "mod plain;\n";

/// `held_to` builds each tree in a scratch checkout and compares what [`stopped`] returns for its
/// included file with the tree's [`Outcome`].
fn held_to(trees: &[Tree]) {
    for (label, files, links, included, outcome) in trees {
        let (scratch, root, crate_dir) = scratch_crate("sources-stop");
        let beside = scratch.0.join("beside");
        fs::create_dir_all(&beside).expect("the directory beside the checkout is made");
        written(&crate_dir, files);
        let placed = |text: &str| {
            for (mark, base) in [("{beside}", &beside), ("{src}", &crate_dir)] {
                if let Some(rest) = text.strip_prefix(mark) {
                    let rest = rest.trim_start_matches('/');
                    return if rest.is_empty() {
                        base.clone()
                    } else {
                        base.join(rest)
                    };
                }
            }
            PathBuf::from(text)
        };
        for (name, to) in *links {
            let name = crate_dir.join(placed(name));
            fs::create_dir_all(name.parent().expect("a link has a parent")).expect("made");
            symlink(placed(to), name).expect("the link is made");
        }
        let file = format!("{}/{included}", super::CRATE);
        let listed = vec![file.clone()];
        let expected = match outcome {
            Outcome::Stopped(place, construct) => {
                let place = format!("{}/{place}", super::CRATE);
                (
                    listed,
                    vec![],
                    vec![],
                    Some(line_of_stop(&place, construct)),
                )
            }
            Outcome::Excluded => (vec![], listed, vec![], None),
            Outcome::Production => (listed, vec![], vec![], None),
        };
        assert_eq!(stopped(&root, &file), expected, "{label}");
    }
}

const DEEP: &str =
    "mod top { mod crates { mod kestrike { mod src { mod real { mod target; } } } } }\n";
const COMMENTED: &str = "#[path = \"../real/other.rs\"]\nmod plain;\n#[/* c */ path = \"../real\"]\nmod moved { mod target; }\n";
const EMITTED: &str =
    "macro_rules! m { () => { #[path = \"../real/t\\x61rget.rs\"] mod live; } }\nm!();\n";
const ENTERED: &str = "#[path = \"../shared/entry.rs\"]\nmod entry;\n#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n";
const TESTED: &str = "#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n";
const SHARED: [(&str, &str); 3] = [
    (
        "../shared/entry.rs",
        "#[path = \"nested/mod.rs\"]\nmod nested;\n",
    ),
    (
        "../shared/nested/mod.rs",
        "#[path = \"../../src/real/target.rs\"]\nmod live;\n",
    ),
    ("real/target.rs", ""),
];

/// Each tree expecting `Outcome::Stopped` holds a live declaration of `real/target.rs` that the
/// search by name does not find, beside a test-only path attribute of that file, and one construct
/// the stop names. Each tree expecting `Outcome::Excluded` is the control of the tree before it.
#[test]
fn a_construct_the_classification_does_not_judge_stops_every_exclusion() {
    let trees: [Tree; 10] = [
        (
            "a link to the checkout's top",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", DEEP),
                ("real/target.rs", ""),
            ],
            &[("other/top", "../../../..")],
            "real/target.rs",
            Outcome::Stopped("other/top", super::LINK),
        ),
        (
            "its control: the same module file over real directories",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", DEEP),
                ("real/target.rs", ""),
                ("other/top/crates/kestrike/src/real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
        (
            "a comment before `path`, beside a plain path attribute",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", COMMENTED),
                ("real/other.rs", ""),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:3", super::UNJUDGED),
        ),
        (
            "its control: the plain path attribute alone",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "#[path = \"../real/other.rs\"]\nmod plain;\n",
                ),
                ("real/other.rs", ""),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
        (
            "a macro whose tokens hold a path attribute with an escape",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", EMITTED),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::MADE),
        ),
        (
            "its control: a macro whose tokens hold a function",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "macro_rules! m { () => { fn made() {} } }\nm!();\n",
                ),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
        (
            "a link that leaves the tree and enters it again",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", "mod jump { mod back { mod target; } }\n"),
                ("real/target.rs", ""),
            ],
            &[("{beside}/back", "{src}/real"), ("other/jump", "{beside}")],
            "real/target.rs",
            Outcome::Stopped("other/jump", super::LINK),
        ),
        (
            "its control: the same module file over real directories",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", "mod jump { mod back { mod target; } }\n"),
                ("real/target.rs", ""),
                ("other/jump/back/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
        (
            "a module file outside the source directory that loads a `mod.rs` by a path attribute",
            &[("mod.rs", ENTERED), SHARED[0], SHARED[1], SHARED[2]],
            &[],
            "real/target.rs",
            Outcome::Stopped("mod.rs:1", super::AWAY),
        ),
        (
            "its control: no path attribute loads the module file outside",
            &[("mod.rs", TESTED), SHARED[0], SHARED[1], SHARED[2]],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
    ];
    held_to(&trees);
}

const HOSTED: &str = "#[path = \"other/host.rs\"]\nmod host;\n#[cfg(test)]\n#[path = \"data/leaf.rs\"]\nmod helper;\n";
const BRIDGED: &str = "#[path = \"loader/bridge.inc\"]\nmod bridge;\n#[cfg(test)]\n#[path = \"data/leaf.rs\"]\nmod helper;\n";
const LEAFED: &str = "mod other;\n#[cfg(test)]\n#[path = \"real/leaf.rs\"]\nmod helper;\n";
const MOVED: &str = "#[path = \"../data\"]\nmod moved { mod leaf; }\n";
const RETURNED: &str = "#[path = \"../real/t\\x61rget.rs\"]\rmod live;\n";
const UNLEXED: &str = "#[path = \"../real/t\\x61rget.rs\"]\nmod live;\nfn f() {\u{a0}}\n";

/// Each tree expecting `Outcome::Stopped` holds a live declaration of its included file that the
/// search by name does not find, beside a test-only path attribute of that file. Each tree
/// expecting `Outcome::Excluded` serves as the control for the immediately preceding group of
/// `Outcome::Stopped` trees.
#[test]
fn a_path_attribute_or_a_source_the_tokens_cannot_judge_stops_every_exclusion() {
    let trees: [Tree; 10] = [
        (
            "a path attribute inside an inline module of a file that a path attribute loads",
            &[
                ("mod.rs", HOSTED),
                (
                    "other/host.rs",
                    "mod child { #[path = \"../../data/leaf.rs\"] mod live; }\n",
                ),
                ("other/child/keep", ""),
                ("data/leaf.rs", ""),
            ],
            &[],
            "data/leaf.rs",
            Outcome::Stopped("other/host.rs:1", super::NESTED),
        ),
        (
            "its control: a bare declaration inside the inline module",
            &[
                ("mod.rs", HOSTED),
                ("other/host.rs", "mod child { mod live; }\n"),
                ("other/child/keep", ""),
                ("other/child/live.rs", ""),
                ("data/leaf.rs", ""),
            ],
            &[],
            "data/leaf.rs",
            Outcome::Excluded,
        ),
        (
            "a module file whose name ends in `.inc`",
            &[
                ("mod.rs", BRIDGED),
                ("loader/bridge.inc", MOVED),
                ("data/leaf.rs", ""),
            ],
            &[],
            "data/leaf.rs",
            Outcome::Stopped("mod.rs:1", super::SUFFIX),
        ),
        (
            "its control: no path attribute names the module file",
            &[
                (
                    "mod.rs",
                    "#[cfg(test)]\n#[path = \"data/leaf.rs\"]\nmod helper;\n",
                ),
                ("loader/bridge.inc", MOVED),
                ("data/leaf.rs", ""),
            ],
            &[],
            "data/leaf.rs",
            Outcome::Excluded,
        ),
        (
            "a `cfg_attr` with a member whose literal holds a closing bracket",
            &[
                ("mod.rs", LEAFED),
                (
                    "other/mod.rs",
                    "#[cfg_attr(all(), doc = \"]\", path = \"../real/\\x6ceaf.rs\")]\nmod live;\n",
                ),
                ("real/leaf.rs", ""),
            ],
            &[],
            "real/leaf.rs",
            Outcome::Stopped("other/mod.rs:1", super::UNJUDGED),
        ),
        (
            "its control: the `cfg_attr` without its path",
            &[
                ("mod.rs", LEAFED),
                (
                    "other/mod.rs",
                    "#[cfg_attr(all(), doc = \"]\")]\nmod live;\n",
                ),
                ("other/live.rs", ""),
                ("real/leaf.rs", ""),
            ],
            &[],
            "real/leaf.rs",
            Outcome::Excluded,
        ),
        (
            "a lone carriage return between an escaped path attribute and its declaration",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", RETURNED),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::RETURN),
        ),
        (
            "a lone carriage return between a path attribute and its inline module",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "#[path = \"../real\"]\rmod moved { mod target; }\n",
                ),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::RETURN),
        ),
        (
            "a token the reader refuses behind an escaped path attribute",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", UNLEXED),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:3", super::REFUSED),
        ),
        (
            "their control: a module file that declares another module",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", PLAIN),
                ("other/plain.rs", ""),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
    ];
    held_to(&trees);
}

const REAL: &str = "mod real;\n#[cfg(test)]\n#[path = \"real/target.rs\"]\nmod helper;\n";

#[test]
fn each_further_form_of_a_construct_stops_and_a_bare_declaration_is_read_by_its_tokens() {
    let trees: [Tree; 11] = [
        (
            "a link to a regular file of the source directory",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", PLAIN),
                ("other/plain.rs", ""),
                ("real/target.rs", ""),
                ("real/other.rs", ""),
            ],
            &[("other/alias.rs", "../real/other.rs")],
            "real/target.rs",
            Outcome::Stopped("other/alias.rs", super::LINK),
        ),
        (
            "a raw string literal in a path attribute, whose module file declares the target",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", "#[path = r\"../real/x.rs\"]\nmod x;\n"),
                ("real/x.rs", "mod target;\n"),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::UNJUDGED),
        ),
        (
            "a macro invocation whose tokens hold `mod`, its definition outside the tree",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", "make! { mod live; }\n"),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::MADE),
        ),
        (
            "a path attribute to a file outside the source directory that declares nothing",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "#[path = \"../../shared/empty.rs\"]\nmod empty;\n",
                ),
                ("../shared/empty.rs", ""),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::AWAY),
        ),
        (
            "a `cfg_attr` of a predicate and one path, whose module file declares the target",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "#[cfg_attr(all(), path = \"../real/x.rs\")]\nmod x;\n",
                ),
                ("real/x.rs", "mod target;\n"),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::UNJUDGED),
        ),
        (
            "a `cfg_attr` whose predicate holds `path` and `=`",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "#[cfg_attr(path = \"x\", allow(dead_code))]\nmod steps;\n",
                ),
                ("other/steps.rs", ""),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::UNJUDGED),
        ),
        (
            "their control: a module file that declares another module",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", PLAIN),
                ("other/plain.rs", ""),
                ("other/alias.rs", ""),
                ("../shared/empty.rs", ""),
                ("real/x.rs", ""),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
        (
            "a comment between `mod` and the name",
            &[
                ("mod.rs", REAL),
                ("real/mod.rs", "mod /* c */ target;\n"),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Production,
        ),
        (
            "a raw identifier for the name",
            &[
                ("mod.rs", REAL),
                ("real/mod.rs", "mod r#target;\n"),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Production,
        ),
        (
            "`mod` and the name on two lines",
            &[
                ("mod.rs", REAL),
                ("real/mod.rs", "mod\ntarget;\n"),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Production,
        ),
        (
            "their control: the module file declares another module",
            &[
                ("mod.rs", REAL),
                ("real/mod.rs", PLAIN),
                ("real/plain.rs", ""),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
    ];
    held_to(&trees);
}

const TARGETED: &str = "mod other;\n#[cfg(test)]\n#[path = \"other/target.rs\"]\nmod helper;\n";
const CROSSED: &str = "mod a { pub macro emit() { mod target; } }\nmod b { super::a::emit!(); }\n#[cfg(test)]\n#[path = \"b/target.rs\"]\nmod helper;\n";
const IDLE: &str = "mod a { pub macro emit() { mod target; } }\nmod b { mod plain; }\n#[cfg(test)]\n#[path = \"b/target.rs\"]\nmod helper;\n";

/// The compiler places a module that a `macro` item declares in the module that invokes it, so
/// `emit!()` in `b` loads `b/target.rs`. The stop names `MACRO_ITEM` at the word `macro`, invoked
/// or not, and `LOOSE` at a `mod` among an attribute's arguments. The stop names `MADE` for the
/// same tokens in a `macro_rules!` definition and in a macro invocation. `r#mod` and `r#macro`
/// are names, so their tree excludes the file.
#[test]
fn a_mod_keyword_of_no_module_the_tokens_show_stops_every_exclusion() {
    let trees: [Tree; 5] = [
        (
            "a `macro` item whose body holds `mod` before a fragment",
            &[
                ("mod.rs", REAL),
                (
                    "real/mod.rs",
                    "macro emit($name:ident) { mod $name; }\nemit!(target);\n",
                ),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("real/mod.rs:1", super::MACRO_ITEM),
        ),
        (
            "a `macro` item of one inline module, invoked in another",
            &[("mod.rs", CROSSED), ("b/target.rs", "")],
            &[],
            "b/target.rs",
            Outcome::Stopped("mod.rs:1", super::MACRO_ITEM),
        ),
        (
            "the same `macro` item with no invocation",
            &[("mod.rs", IDLE), ("b/plain.rs", ""), ("b/target.rs", "")],
            &[],
            "b/target.rs",
            Outcome::Stopped("mod.rs:1", super::MACRO_ITEM),
        ),
        (
            "a `mod` among the arguments of an attribute",
            &[
                ("mod.rs", TARGETED),
                (
                    "other/mod.rs",
                    "fn first() {}\n#[support::load(mod target;)]\nfn marker() {}\n",
                ),
                ("other/target.rs", ""),
            ],
            &[],
            "other/target.rs",
            Outcome::Stopped("other/mod.rs:2", super::LOOSE),
        ),
        (
            "their control: `r#mod` and `r#macro` as names, and no keyword outside a declaration",
            &[
                ("mod.rs", TARGETED),
                (
                    "other/mod.rs",
                    "mod plain;\nfn marker(r#mod: u8, r#macro: u8) -> u8 { r#mod + r#macro }\n",
                ),
                ("other/plain.rs", ""),
                ("other/target.rs", ""),
            ],
            &[],
            "other/target.rs",
            Outcome::Excluded,
        ),
    ];
    held_to(&trees);
    let rules = "macro_rules! emit { ($name:ident) => { mod $name; } }\nemit!(target);\n";
    let invoked = "fn first() {}\nsupport::load! { mod target; }\nfn marker() {}\n";
    let controls = [
        ("a `macro_rules!` definition", REAL, "real", rules, 1),
        ("a macro invocation", TARGETED, "other", invoked, 2),
    ];
    for (label, top, directory, text, line) in controls {
        let (_scratch, root, crate_dir) = scratch_crate("sources-stop-macro");
        let module = format!("{directory}/mod.rs");
        let leaf = format!("{directory}/target.rs");
        written(&crate_dir, &[("mod.rs", top), (&module, text), (&leaf, "")]);
        let target = format!("{}/{leaf}", super::CRATE);
        let place = format!("{}/{module}:{line}", super::CRATE);
        assert_eq!(
            stopped(&root, &target),
            (
                vec![target.clone()],
                vec![],
                vec![format!("{place}: {MACRO_TOKENS}")],
                Some(line_of_stop(&place, super::MADE))
            ),
            "the control: the same tokens in {label}"
        );
    }
}

/// The stop names `UNJUDGED` at an attribute whose tokens hold `path` directly before `=`, at each
/// depth of the file's tokens: among a macro's tokens in parentheses and in braces, and in a block
/// behind `return !`, which the classifier reads as a macro invocation.
#[test]
fn an_attribute_that_holds_path_and_an_equals_sign_stops_at_any_depth() {
    let trees: [Tree; 4] = [
        (
            "an attribute among a macro's tokens in parentheses",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "fn first() {}\ndiscard!(#[doc(path = \"x\")] fn unused() {});\n",
                ),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:2", super::UNJUDGED),
        ),
        (
            "a `cfg_attr` whose predicate holds `path` and `=`, among a macro's tokens in braces",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "sink! { #[cfg_attr(path = \"x\", allow(dead_code))] }\n",
                ),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::UNJUDGED),
        ),
        (
            "the same `cfg_attr` in a block behind `return !`",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "fn f() -> bool {\n    return !{\n        #[cfg_attr(path = \"x\", allow(dead_code))]\n        fn helper() {}\n        true\n    };\n}\n",
                ),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:3", super::UNJUDGED),
        ),
        (
            "their control: the attribute holds `route` and `=` at each of the three places",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "discard!(#[doc(route = \"x\")] fn unused() {});\nsink! { #[cfg_attr(route = \"x\", allow(dead_code))] }\nfn f() -> bool {\n    return !{\n        #[cfg_attr(route = \"x\", allow(dead_code))]\n        fn helper() {}\n        true\n    };\n}\n",
                ),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
    ];
    held_to(&trees);
}

/// The compiler treats an opening `#!/bin/sh` as a shebang and skips the entire line, including
/// the text `#[path = "decoy.rs"]`, and the token reader does the same: the tree excludes the
/// file.
#[test]
fn a_first_line_the_compiler_drops_holds_no_construct() {
    let trees: [Tree; 2] = [
        (
            "a path attribute behind `#!/bin/sh` on the first line",
            &[
                ("mod.rs", ALIASED),
                (
                    "other/mod.rs",
                    "#!/bin/sh #[path = \"decoy.rs\"]\nfn f() {}\n",
                ),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Excluded,
        ),
        (
            "its control: the attribute opens the first line",
            &[
                ("mod.rs", ALIASED),
                ("other/mod.rs", "#[path = \"decoy.rs\"]\nfn f() {}\n"),
                ("real/target.rs", ""),
            ],
            &[],
            "real/target.rs",
            Outcome::Stopped("other/mod.rs:1", super::UNJUDGED),
        ),
    ];
    held_to(&trees);
}

/// A link at `crates/kestrike/src` or at `crates/kestrike` stops every exclusion, and the stop
/// names the link by its own path. The compiler builds `real/target.rs` through the live
/// `mod real;` of the root, and the file counts as production under its resolved path. The
/// classifier skips enumeration of the linked directory, so the reader skips `unlisted.rs`, a
/// source of that directory that no declaration names. In the control the source directory is
/// a regular directory, so enumeration sends `unlisted.rs` to the reader.
#[test]
fn a_link_at_or_above_the_source_directory_stops_every_exclusion() {
    let root_text = "#[cfg(test)]\nmod real { mod target; }\n#[cfg(not(test))]\nmod real;\n";
    let files = [
        ("lib.rs", SPLICE),
        ("mod.rs", root_text),
        ("real/mod.rs", "mod target;\n"),
        ("real/target.rs", ""),
        ("unlisted.rs", "fn unlisted() {}\n"),
    ];
    let unlisted = "crates/kestrike/src/unlisted.rs".to_owned();
    let rows = [
        ("real-src", "crates/kestrike/src", "../../real-src"),
        ("real-kestrike/src", "crates/kestrike", "../real-kestrike"),
    ];
    for (place, link, to) in rows {
        let scratch = Scratch::new("sources-stop-above");
        let root = scratch.0.join("top");
        written(&root.join(place), &files);
        let link_path = root.join(link);
        fs::create_dir_all(link_path.parent().expect("a link has a parent")).expect("made");
        symlink(to, &link_path).expect("the link is made");
        let asked = std::cell::RefCell::new(Vec::new());
        let read = spying(&root, &asked);
        assert_eq!(
            stopped_through(&root, "crates/kestrike/src/real/target.rs", &read),
            (
                vec![format!("{place}/real/target.rs")],
                vec![],
                vec![],
                Some(line_of_stop(link, super::LINK))
            ),
            "a link at {link}"
        );
        let asked = asked.take();
        let named = asked.iter().any(|path| path.ends_with("unlisted.rs"));
        assert!(!named, "a link at {link}: {asked:?}");
    }
    let (_scratch, root, crate_dir) = scratch_crate("sources-stop-above");
    written(&crate_dir, &files);
    let target = "crates/kestrike/src/real/target.rs";
    let asked = std::cell::RefCell::new(Vec::new());
    let read = spying(&root, &asked);
    assert_eq!(
        stopped_through(&root, target, &read),
        (vec![target.to_owned()], vec![], vec![], None),
        "the control: a real source directory"
    );
    let asked = asked.take();
    assert!(asked.contains(&unlisted), "the control: {asked:?}");
}

const JAMO: &str = "mod \u{1100}\u{1161} { mod leaf; }\n#[cfg(test)]\n#[path = \"\u{ac00}/leaf.rs\"]\nmod helper;\n";
const LATIN: &str = "mod ga { mod leaf; }\n#[cfg(test)]\n#[path = \"ga/leaf.rs\"]\nmod helper;\n";

/// The compiler normalizes a module's name to NFC, so an inline module spelled U+1100 U+1161 loads
/// its children from the directory named U+AC00. The stop names `FOREIGN` at the line of a module
/// whose name holds a character outside ASCII.
#[test]
fn a_module_name_outside_ascii_stops_every_exclusion() {
    let trees: [Tree; 2] = [
        (
            "an inline module whose name the compiler normalizes to another spelling",
            &[("mod.rs", JAMO), ("\u{ac00}/leaf.rs", "")],
            &[],
            "\u{ac00}/leaf.rs",
            Outcome::Stopped("mod.rs:1", super::FOREIGN),
        ),
        (
            "its control: the same tree with an ASCII name",
            &[("mod.rs", LATIN), ("ga/leaf.rs", "")],
            &[],
            "ga/leaf.rs",
            Outcome::Production,
        ),
    ];
    held_to(&trees);
}

#[test]
fn the_stop_and_the_declarations_come_from_one_text_once_a_read_succeeds() {
    let holder = "crates/kestrike/src/other/mod.rs";
    let target = "crates/kestrike/src/real/target.rs";
    let classify = |fails_first: bool| {
        let (_scratch, root, crate_dir) = scratch_crate("sources-stop-once");
        let files = [
            ("mod.rs", ALIASED),
            ("other/mod.rs", "#[path = \"plain.rs\"]\nmod plain;\n"),
            ("other/plain.rs", ""),
            ("real/target.rs", ""),
        ];
        written(&crate_dir, &files);
        let kernel = format!("#[path = \"../../{target}\"]\nmod held;\n");
        written(&root, &[("package/src/k.rs", kernel.as_str())]);
        let asked = std::cell::RefCell::new(Vec::new());
        let read = |path: &str| {
            let earlier = asked
                .borrow()
                .iter()
                .filter(|(seen, _)| seen == path)
                .count();
            let answer = match (path == holder, earlier) {
                (true, 0) if fails_first => Err(io::Error::other("the first read fails")),
                (true, 0) => read_decoded(&root, path),
                (true, _) => Ok(RETURNED.replace('\r', "\n")),
                (false, _) => read_decoded(&root, path),
            };
            asked.borrow_mut().push((path.to_owned(), answer.is_ok()));
            answer
        };
        let scope = scope_files(&root.join("package"), &root, &read, &root, &package_sources)
            .expect("the classification completes");
        let asked = asked.into_inner();
        let again = asked.iter().enumerate().any(|(at, (path, answered))| {
            *answered && asked[at + 1..].iter().any(|(later, _)| later == path)
        });
        let calls = asked.iter().filter(|(path, _)| path == holder).count();
        (
            calls,
            again,
            scope.included().to_vec(),
            scope.excluded().to_vec(),
            scope.stop().map(str::to_owned),
        )
    };
    let (calls, again, included, excluded, stop) = classify(false);
    assert_eq!(calls, 1);
    assert!(!again, "a path whose read succeeded is asked for once");
    assert_eq!((included, excluded), (vec![], vec![target.to_owned()]));
    assert_eq!(stop, None);
    let (_, again, included, excluded, stop) = classify(true);
    assert!(!again, "a path whose read succeeded is asked for once");
    assert_eq!((included, excluded), (vec![target.to_owned()], vec![]));
    assert_eq!(stop, Some(line_of_stop(holder, super::UNREAD)));
}

const INCLUDER: &str = "mod sandbox;\n#[cfg(test)]\n#[path = \"driver/leaf.rs\"]\nmod helper;\n";
const LEAF_ALIAS: &str = "#[cfg(test)]\n#[path = \"driver/leaf.rs\"]\nmod helper;\n";
const ENTRY: &str = "#[path = \"sub/entry.rs\"]\nmod entry;\n#[cfg(test)]\n#[path = \"sub/leaf.rs\"]\nmod helper;\n";
const SPLICED: &str = "::core::include!(\"mod.rs\");\n";

/// The compiler loads a module that an included file declares from that file's directory, so
/// `driver/declarations.rs` with `mod leaf;` loads `driver/leaf.rs` wherever it is included. The
/// stop names `INCLUDES` at an `include!` unless its one plain literal names a surveyed source
/// whose tokens hold neither `mod` nor `path` before `=`. The splice of the root's `mod.rs` at the
/// top of a file that stands directly in the source directory is the root's own wrapper.
#[test]
fn an_include_whose_file_may_hold_a_module_stops_every_exclusion() {
    let trees: [Tree; 7] = [
        (
            "an included file that declares a module",
            &[
                ("mod.rs", INCLUDER),
                (
                    "sandbox.rs",
                    "::core::include!(\"driver/declarations.rs\");\n",
                ),
                ("driver/declarations.rs", "mod leaf;\n"),
                ("driver/leaf.rs", ""),
            ],
            &[],
            "driver/leaf.rs",
            Outcome::Stopped("sandbox.rs:1", super::INCLUDES),
        ),
        (
            "its control: the included file holds a function",
            &[
                ("mod.rs", INCLUDER),
                (
                    "sandbox.rs",
                    "::core::include!(\"driver/declarations.rs\");\n",
                ),
                ("driver/declarations.rs", "fn made() {}\n"),
                ("driver/leaf.rs", ""),
            ],
            &[],
            "driver/leaf.rs",
            Outcome::Excluded,
        ),
        (
            "an argument that is a macro invocation",
            &[
                ("mod.rs", INCLUDER),
                (
                    "sandbox.rs",
                    "::core::include!(concat!(\"driver/\", \"declarations.rs\"));\n",
                ),
                ("driver/declarations.rs", "fn made() {}\n"),
                ("driver/leaf.rs", ""),
            ],
            &[],
            "driver/leaf.rs",
            Outcome::Stopped("sandbox.rs:1", super::INCLUDES),
        ),
        (
            "an included file whose name does not end in `.rs`",
            &[
                ("mod.rs", INCLUDER),
                (
                    "sandbox.rs",
                    "::core::include!(\"driver/declarations.inc\");\n",
                ),
                ("driver/declarations.inc", "fn made() {}\n"),
                ("driver/leaf.rs", ""),
            ],
            &[],
            "driver/leaf.rs",
            Outcome::Stopped("sandbox.rs:1", super::INCLUDES),
        ),
        (
            "the splice of the root at the top of a second file of the source directory",
            &[
                ("mod.rs", LEAF_ALIAS),
                ("worker.rs", SPLICED),
                ("driver/leaf.rs", ""),
            ],
            &[],
            "driver/leaf.rs",
            Outcome::Excluded,
        ),
        (
            "the same line in a file of a subdirectory, beside a `mod.rs` that declares a module",
            &[
                ("mod.rs", ENTRY),
                ("sub/entry.rs", SPLICED),
                ("sub/mod.rs", "mod leaf;\n"),
                ("sub/leaf.rs", ""),
            ],
            &[],
            "sub/leaf.rs",
            Outcome::Stopped("sub/entry.rs:1", super::INCLUDES),
        ),
        (
            "the same tokens inside an inline module of a file of the source directory",
            &[
                ("mod.rs", LEAF_ALIAS),
                ("worker.rs", "mod inner { ::core::include!(\"mod.rs\"); }\n"),
                ("driver/leaf.rs", ""),
            ],
            &[],
            "driver/leaf.rs",
            Outcome::Stopped("worker.rs:1", super::INCLUDES),
        ),
    ];
    held_to(&trees);
}

const BINARY_ALIAS: &str = "#[cfg(test)]\n#[path = \"bin/util/shared.rs\"]\nmod helper;\n";

/// Cargo builds each file of `src/bin` as a crate root, and as a root `bin/tool.rs` loads
/// `bin/util/shared.rs` for `mod util { pub mod shared; }`. The stop names `BINARY` at a module
/// declaration with no body in a source under `bin`. An inline module there that holds a function
/// alone leaves the file excluded.
#[test]
fn a_binary_root_that_declares_a_module_file_stops_every_exclusion() {
    let trees: [Tree; 2] = [
        (
            "a binary root whose inline module declares a module file",
            &[
                ("mod.rs", BINARY_ALIAS),
                (
                    "bin/tool.rs",
                    "fn main() {}\nmod util { pub mod shared; }\n",
                ),
                ("bin/util/shared.rs", ""),
            ],
            &[],
            "bin/util/shared.rs",
            Outcome::Stopped("bin/tool.rs:2", super::BINARY),
        ),
        (
            "its control: the inline module holds a function alone",
            &[
                ("mod.rs", BINARY_ALIAS),
                (
                    "bin/tool.rs",
                    "fn main() {}\nmod util { pub fn made() {} }\n",
                ),
                ("bin/util/shared.rs", ""),
            ],
            &[],
            "bin/util/shared.rs",
            Outcome::Excluded,
        ),
    ];
    held_to(&trees);
}

/// The included file of the program's tree, which the crate's `mod.rs` declares under a test gate
/// alone.
const LEAF: &str = "crates/kestrike/src/real/target.rs";

/// The root of a program whose files stand outside the crate's source directory: its one module
/// declaration behind doc comments, and a `main` that forwards.
const SHIM: &str = "//! The program.\n\n#[path = \"../../program/mod.rs\"]\nmod program;\n\nfn main() -> std::process::ExitCode {\n    program::main()\n}\n";

/// The stop's place for [`SHIM`] at `bin/tool.rs`: the line of its path attribute.
const SHIM_PLACE: &str = "crates/kestrike/src/bin/tool.rs:3";

/// The program's module file: two files of another crate's directory by path attributes, the
/// first behind a second attribute, a bare child and a bare child under a test gate.
const PROGRAM: &str = "#[expect(dead_code, reason = \"an item the program does not use\")]\n#[path = \"../../tools/drive/client.rs\"]\nmod client;\n#[path = \"../../tools/drive/plan.rs\"]\nmod plan;\n\nmod adapter;\n\n#[cfg(test)]\nmod adapter_tests;\n\npub(crate) use adapter::main;\n";

const MODULE: &str = "../program/mod.rs";
const ADAPTER: &str = "../program/adapter.rs";
const GRANDCHILD: &str = "../program/adapter/grandchild.rs";

/// A tree of the end-to-end program's shape, each file under the crate's source directory: the
/// root [`SHIM`] first, then the crate's `mod.rs`, the leaf, and the files the root reaches. The
/// grandchild holds an ordering.
const PROGRAM_TREE: [(&str, &str); 9] = [
    ("bin/tool.rs", SHIM),
    ("mod.rs", TESTED),
    ("real/target.rs", ""),
    (MODULE, PROGRAM),
    (ADAPTER, ADAPTED),
    (
        GRANDCHILD,
        "use std::sync::atomic::{AtomicU8, Ordering};\n\npub(crate) fn read(word: &AtomicU8) -> u8 {\n    word.load(Ordering::SeqCst)\n}\n",
    ),
    ("../program/adapter_tests.rs", ""),
    ("../../tools/drive/client.rs", ""),
    ("../../tools/drive/plan.rs", ""),
];

/// The scratch checkout of `tree` with each file of `changes` written over it and each link of
/// `links` made as `(name, target)`, every path under the crate's source directory.
fn program_checkout(
    tree: &[(&str, &str)],
    changes: &[(&str, &str)],
    links: &[(&str, &str)],
) -> (Scratch, PathBuf) {
    let (scratch, root, crate_dir) = scratch_crate("sources-program");
    written(&crate_dir, tree);
    written(&crate_dir, changes);
    for (name, to) in links {
        symlink(to, crate_dir.join(name)).expect("the link is made");
    }
    (scratch, root)
}

/// What [`stopped`] returns for [`LEAF`] under a stop at `place` that names `construct`.
fn leaf_under(
    place: &str,
    construct: &str,
) -> (Vec<String>, Vec<String>, Vec<String>, Option<String>) {
    let stop = line_of_stop(place, construct);
    (vec![LEAF.to_owned()], vec![], vec![], Some(stop))
}

/// The reader follows the root's one declaration through every file it reaches, finds each
/// outside the crate's source directory, and excludes the leaf as the same tree without the root
/// does. A reader that keeps the stop for every binary root that declares a module file lists
/// the leaf as production under the stop. The ordering in the grandchild is no finding of the
/// classification: it adds no refusal. `include_str!` and `include_bytes!` in a reached file load
/// no Rust source and keep the exclusion: a reader that takes every name that starts with
/// `include` for the macro `include!` stops there. A `main` that states `()` as its return type
/// forwards as one that states another type: a reader that takes the parentheses of the type
/// for a second item keeps the stop.
#[test]
fn a_binary_root_of_the_program_s_shape_excludes_what_the_tree_without_it_excludes() {
    let excluded = (vec![], vec![LEAF.to_owned()], vec![], None);
    let (_scratch, root) = program_checkout(&PROGRAM_TREE[1..], &[], &[]);
    assert_eq!(stopped(&root, LEAF), excluded, "the tree without the root");
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[], &[]);
    assert_eq!(stopped(&root, LEAF), excluded, "the tree with the root");
    let plain = "#[path = \"../../program/mod.rs\"]\nmod program;\n\nfn main() -> std::process::ExitCode {\n    program::main()\n}\n";
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[("bin/tool.rs", plain)], &[]);
    assert_eq!(stopped(&root, LEAF), excluded, "a root with no doc comment");
    let unit = "#[path = \"../../program/mod.rs\"]\nmod program;\n\nfn main() -> () {\n    program::main()\n}\n";
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[("bin/tool.rs", unit)], &[]);
    assert_eq!(stopped(&root, LEAF), excluded, "a `main` that returns `()`");
    let bare =
        "#[path = \"../../program/mod.rs\"]\nmod program;\n\nfn main() {\n    program::main()\n}\n";
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[("bin/tool.rs", bare)], &[]);
    assert_eq!(
        stopped(&root, LEAF),
        excluded,
        "a `main` with no return type"
    );
    let texts = "const TEXT: &str = include_str!(\"notes.txt\");\nconst BYTES: &[u8] = include_bytes!(\"notes.txt\");\n";
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[(GRANDCHILD, texts)], &[]);
    assert_eq!(stopped(&root, LEAF), excluded, "a reached file's texts");
}

/// `crates/kestrike/mod.rs`, a file no module declares, has the name of the root's target and
/// loads the leaf by a path attribute. The tree without the root never searches that file and
/// excludes the leaf, and so does the tree with the exempt root: its declaration names no file
/// for the search by name. A reader that keeps an exempt root among the path holders searches
/// `crates/kestrike/mod.rs` for the name `mod.rs` and refuses the leaf as declared elsewhere. A
/// root that keeps its stop is a path holder as every binary root is: with the grandchild
/// returning into the crate, the stop stands beside that refusal. So is a root whose walk
/// passes and whose exemption the package undoes by including a file it reaches: the leaf,
/// classified first, gets the same refusal under the root's stop. A reader that leaves every
/// root whose walk passes out of the path holders lists the leaf there as production.
#[test]
fn an_exempt_binary_root_names_no_file_for_the_search_by_name() {
    let unrelated = ("../mod.rs", "#[path = \"src/real/target.rs\"]\nmod live;\n");
    let excluded = (vec![], vec![LEAF.to_owned()], vec![], None);
    let (_scratch, root) = program_checkout(&PROGRAM_TREE[1..], &[unrelated], &[]);
    assert_eq!(stopped(&root, LEAF), excluded, "the tree without the root");
    let returned = (
        GRANDCHILD,
        "#[path = \"../../src/real/target.rs\"]\nmod live;\n",
    );
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[unrelated, returned], &[]);
    let elsewhere = format!(
        "{LEAF} is declared only by a path attribute outside its module files and the crate root, in \
         a file whose place in the crate the scope rule does not read"
    );
    let stop = line_of_stop(SHIM_PLACE, super::BINARY);
    assert_eq!(
        stopped(&root, LEAF),
        (vec![], vec![], vec![elsewhere.clone()], Some(stop.clone())),
        "a root that keeps its stop"
    );
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[unrelated], &[]);
    let later = [LEAF, "crates/kestrike/program/adapter_tests.rs"];
    let (production, left_out, refusals, stopped_at) = ordered(&root, &later);
    assert_eq!(
        (production, left_out, refusals.first(), stopped_at),
        (vec![], vec![], Some(&elsewhere), Some(stop)),
        "a root whose exemption the package undoes"
    );
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[unrelated], &[]);
    assert_eq!(stopped(&root, LEAF), excluded, "the tree with the root");
}

/// The search by name reads the module file beside a conventional directory for the names its
/// path attributes declare. For the directory `bin/tool` that file is the root `bin/tool.rs`,
/// and an exempt root's one attribute names a file of the program, outside the crate's source
/// directory: it lends no name. The root forwards to `entry.rs`, the crate's `mod.rs` declares
/// `bin/tool/leaf.rs` under a test gate, and a directory `bin/tool/entry.rs` stands beside the
/// leaf. The leaf is excluded with no refusal, as in the tree without the root: a reader that
/// takes the root's name into the search reads that directory as a module file and refuses.
#[test]
fn an_exempt_binary_root_lends_no_name_to_the_search_of_its_own_directory() {
    let leaf = "crates/kestrike/src/bin/tool/leaf.rs";
    let forward = "#[path = \"../../program/entry.rs\"]\nmod program;\n\nfn main() -> std::process::ExitCode {\n    program::main()\n}\n";
    let entry = "pub(crate) fn main() -> std::process::ExitCode {\n    std::process::ExitCode::SUCCESS\n}\n";
    let tree = [
        ("bin/tool.rs", forward),
        (
            "mod.rs",
            "#[cfg(test)]\n#[path = \"bin/tool/leaf.rs\"]\nmod helper;\n",
        ),
        ("bin/tool/leaf.rs", ""),
        ("bin/tool/entry.rs/keep", ""),
        ("../program/entry.rs", entry),
    ];
    let excluded = (vec![], vec![leaf.to_owned()], vec![], None);
    let (_scratch, root) = program_checkout(&tree[1..], &[], &[]);
    assert_eq!(stopped(&root, leaf), excluded, "the tree without the root");
    let (_scratch, root) = program_checkout(&tree, &[], &[]);
    assert_eq!(stopped(&root, leaf), excluded, "the tree with the root");
}

/// One changed tree: its label, the files written over the program's tree and the links made.
type Changed = (
    &'static str,
    Vec<(&'static str, String)>,
    Vec<(&'static str, &'static str)>,
);

/// [`stopped`] for [`LEAF`] in the program's tree under one row's changes.
fn changed(row: &Changed) -> (Vec<String>, Vec<String>, Vec<String>, Option<String>) {
    let (_, changes, links) = row;
    let changes: Vec<(&str, &str)> = changes
        .iter()
        .map(|(file, text)| (*file, text.as_str()))
        .collect();
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &changes, links);
    stopped(&root, LEAF)
}

const ADAPTED: &str = "mod grandchild;\n\npub(crate) fn main() -> std::process::ExitCode {\n    std::process::ExitCode::SUCCESS\n}\n";

/// Each row changes the program's tree at one load, and the binary root's stop stands as it reads
/// for every binary root that declares a module file, with the leaf as production. A reader that
/// lifts the stop by the root's text alone, or that reads the first outside file and no further,
/// excludes the leaf in the rows that return into the crate; one that follows a link, takes the
/// first of two candidate files, or passes over a load it cannot place excludes it in the others.
/// One that knows `include!` by its own name alone excludes it in the two rows that give the
/// macro another name, where the compiler loads the leaf into the binary. One that takes the
/// bare children of every file but `mod.rs` from the file's stem directory reads, in the row of
/// a path-loaded `client.rs`, the empty file there and not the child the compiler loads.
/// In the rows that return to the leaf, the leaf is also a file the package includes; the row that
/// returns to another file of the crate holds the rule on the crate's source directory by itself.
#[test]
fn a_load_the_walk_cannot_prove_out_of_the_crate_keeps_the_binary_root_s_stop() {
    let module = |more: &str| vec![(MODULE, format!("{PROGRAM}{more}"))];
    let adapter = |more: &str| vec![(ADAPTER, format!("{ADAPTED}{more}"))];
    let one = |file: &'static str, text: &str| vec![(file, text.to_owned())];
    let and = |mut changes: Vec<(&'static str, String)>, file: &'static str| {
        changes.push((file, String::new()));
        changes
    };
    let rows: Vec<Changed> = vec![
        (
            "a return into the crate from the first outside file",
            module("#[path = \"../src/real/target.rs\"]\nmod live;\n"),
            vec![],
        ),
        (
            "a return into the crate to a file the kernel package does not include",
            and(
                module("#[path = \"../src/real/other.rs\"]\nmod live;\n"),
                "real/other.rs",
            ),
            vec![],
        ),
        (
            "a return from the grandchild",
            one(
                GRANDCHILD,
                "#[path = \"../../src/real/target.rs\"]\nmod live;\n",
            ),
            vec![],
        ),
        (
            "a return from a file of the other crate's directory",
            one(
                "../../tools/drive/client.rs",
                "#[path = \"../../kestrike/src/real/target.rs\"]\nmod live;\n",
            ),
            vec![],
        ),
        (
            "a return by a declaration under a test gate",
            module("#[cfg(test)]\n#[path = \"../src/real/target.rs\"]\nmod live;\n"),
            vec![],
        ),
        (
            "a return from the file that a declaration under a test gate loads",
            one(
                "../program/adapter_tests.rs",
                "#[path = \"../src/real/target.rs\"]\nmod live;\n",
            ),
            vec![],
        ),
        (
            "a return by a bare declaration, `mod src;` beside the crate's source directory",
            vec![
                (
                    MODULE,
                    format!("{PROGRAM}#[path = \"../beside.rs\"]\nmod beside;\n"),
                ),
                ("../beside.rs", "mod src;\n".to_owned()),
            ],
            vec![],
        ),
        (
            "a return from the bare child of a path-loaded file of another name than `mod.rs`",
            vec![
                ("../../tools/drive/client.rs", "mod extra;\n".to_owned()),
                (
                    "../../tools/drive/extra.rs",
                    "#[path = \"../../kestrike/src/real/target.rs\"]\nmod live;\n".to_owned(),
                ),
                ("../../tools/drive/client/extra.rs", String::new()),
            ],
            vec![],
        ),
        (
            "an `include!`",
            one(GRANDCHILD, "include!(\"extra.rs\");\n"),
            vec![],
        ),
        (
            "an `include!` of the leaf under a name that a `use` gives the macro",
            one(
                GRANDCHILD,
                "use std::include as inc;\ninc!(\"../../src/real/target.rs\");\n",
            ),
            vec![],
        ),
        (
            "an `include!` of the leaf by a macro that is handed the word `include`",
            one(
                GRANDCHILD,
                "macro_rules! pull {\n    ($name:ident, $file:literal) => {\n        $name!($file);\n    };\n}\npull!(include, \"../../src/real/target.rs\");\n",
            ),
            vec![],
        ),
        (
            "a macro whose tokens hold `mod`",
            one(
                GRANDCHILD,
                "macro_rules! made {\n    () => {\n        mod live;\n    };\n}\n",
            ),
            vec![],
        ),
        (
            "an inline module that declares a file, beside a file of that name at the top's place",
            and(
                and(
                    adapter("mod inner {\n    mod leaf;\n}\n"),
                    "../program/adapter/inner/leaf.rs",
                ),
                "../program/adapter/leaf.rs",
            ),
            vec![],
        ),
        (
            "an inline module that holds a path attribute, beside its target at the top's place",
            and(
                and(
                    adapter("mod inner {\n    #[path = \"leaf.rs\"]\n    mod leaf;\n}\n"),
                    "../program/adapter/inner/leaf.rs",
                ),
                "../program/leaf.rs",
            ),
            vec![],
        ),
        (
            "a declaration inside a function's body",
            and(
                adapter("fn f() {\n    #[path = \"leaf.rs\"]\n    mod leaf;\n}\n"),
                "../program/leaf.rs",
            ),
            vec![],
        ),
        (
            "a path attribute that names a missing file",
            module("#[path = \"absent.rs\"]\nmod absent;\n"),
            vec![],
        ),
        (
            "a bare declaration with neither of its files",
            module("mod absent;\n"),
            vec![],
        ),
        (
            "a bare declaration with both of its files",
            and(vec![], "../program/adapter/mod.rs"),
            vec![],
        ),
        (
            "a file that is a link",
            module("mod linked;\n"),
            vec![("../program/linked.rs", "adapter_tests.rs")],
        ),
        (
            "a file reached through a linked directory",
            and(
                module("#[path = \"hop/leaf.rs\"]\nmod leaf;\n"),
                "../../tools/drive/leaf.rs",
            ),
            vec![("../program/hop", "../../tools/drive")],
        ),
        (
            "a target inside the crate's source directory only by a link",
            module("#[path = \"hop/target.rs\"]\nmod live;\n"),
            vec![("../program/hop", "../src/real")],
        ),
        (
            "a file the token reader refuses",
            one(GRANDCHILD, "fn f() {\u{a0}}\n"),
            vec![],
        ),
        (
            "a carriage return with no line feed behind it",
            one(GRANDCHILD, "// a\rb\n"),
            vec![],
        ),
        (
            "a file that two declarations reach",
            module("#[path = \"adapter_tests.rs\"]\nmod again;\n"),
            vec![],
        ),
        (
            "a path in a `cfg_attr`",
            and(
                module("#[cfg_attr(all(), path = \"plain.rs\")]\nmod plain;\n"),
                "../program/plain.rs",
            ),
            vec![],
        ),
        (
            "a path attribute with a raw literal",
            and(
                module("#[path = r\"plain.rs\"]\nmod plain;\n"),
                "../program/plain.rs",
            ),
            vec![],
        ),
        (
            "a path attribute whose target's name does not end in `.rs`",
            and(
                module("#[path = \"plain.inc\"]\nmod plain;\n"),
                "../program/plain.inc",
            ),
            vec![],
        ),
    ];
    for row in &rows {
        assert_eq!(
            changed(row),
            leaf_under(SHIM_PLACE, super::BINARY),
            "{}",
            row.0
        );
    }
}

/// The rows of `rows` whose changed tree does not give `expected`, by their labels.
fn differing(
    rows: &[Changed],
    expected: &(Vec<String>, Vec<String>, Vec<String>, Option<String>),
) -> Vec<&'static str> {
    let differs = rows.iter().filter(|row| changed(row) != *expected);
    differs.map(|row| row.0).collect()
}

/// A source the survey reads can hand the macro `include!` to the binary under words no
/// reached file spells: a re-export under another name, a re-export through a path, and a
/// macro whose definition holds the word and loads a file beside its caller. The binary then
/// compiles a file the walk never reads, so no root of the package is exempt: a reader that
/// looks for the word in the reached files alone excludes the leaf. The word as a field, an
/// argument or a local hands the macro to nobody and leaves the exemption: a reader that
/// counts every use of the word stops a tree whose tests name a variable so.
#[test]
fn a_crate_source_that_can_lend_the_macro_include_leaves_no_binary_root_exempt() {
    let lent = |library: &str, reached: &str| {
        vec![
            ("lib.rs", library.to_owned()),
            (GRANDCHILD, reached.to_owned()),
        ]
    };
    let beside = "#[macro_export]\nmacro_rules! load_beside {\n    () => {\n        include!(\"target.rs\");\n    };\n}\n";
    let mut loaded = lent(beside, "kestrike::load_beside!();\n");
    loaded.push(("target.rs", String::new()));
    loaded.push((
        "../program/adapter/target.rs",
        "#[path = \"../../src/real/target.rs\"]\nmod live;\n".to_owned(),
    ));
    let rows: [Changed; 5] = [
        (
            "a re-export under another name, called through the crate's path",
            lent(
                "pub use std::include as load_file;\n",
                "kestrike::load_file!(\"../../src/real/target.rs\");\n",
            ),
            vec![],
        ),
        (
            "a re-export under its own name through a path, called by that name",
            lent(
                "pub mod lent {\n    pub use std::include;\n}\n",
                "kestrike::lent::include!(\"../../src/real/target.rs\");\n",
            ),
            vec![],
        ),
        (
            "a re-export under its own name through a path, with no call in a reached file",
            vec![("lib.rs", "pub use std::include;\n".to_owned())],
            vec![],
        ),
        (
            "a macro whose definition calls `include!`, so its caller loads a file beside itself",
            loaded,
            vec![],
        ),
        (
            "a macro whose definition hands the word on",
            lent(
                "#[macro_export]\nmacro_rules! load_through {\n    ($file:literal) => {\n        $crate::call!(include, $file);\n    };\n}\n",
                "kestrike::load_through!(\"../../src/real/target.rs\");\n",
            ),
            vec![],
        ),
    ];
    let kept = leaf_under(SHIM_PLACE, super::BINARY);
    assert_eq!(differing(&rows, &kept), Vec::<&str>::new());
    let named = "pub struct Chosen {\n    pub include: bool,\n}\n\npub fn pick(include: bool) -> Chosen {\n    let kept = include;\n    assert!(kept == include);\n    Chosen { include }\n}\n";
    let inside: [Changed; 1] = [(
        "the word as a field, an argument and a local",
        vec![("lib.rs", named.to_owned())],
        vec![],
    )];
    let excluded = (vec![], vec![LEAF.to_owned()], vec![], None);
    assert_eq!(differing(&inside, &excluded), Vec::<&str>::new());
}

/// In a reached file a macro call loads no source only where the walk can say which macro it
/// is without the compiler's name resolution: a macro of the standard library that loads no
/// Rust source, called by its bare name in a file that gives that name to nothing else. A
/// macro of another crate, whose definition the check does not read, can call `include!` for
/// its caller, so each of these calls keeps the root's stop: a reader that reads the reached
/// file for the word `include` alone excludes the leaf. The calls of the program's own files
/// are of the first kind, and a `!` before a parenthesis behind a keyword is no call: a
/// reader that keeps the stop for every macro call, or for every name before `!`, stops the
/// program's tree.
#[test]
fn a_macro_call_the_walk_cannot_bind_keeps_the_binary_root_s_stop() {
    let one = |text: &str| vec![(GRANDCHILD, text.to_owned())];
    let rows: [Changed; 7] = [
        (
            "a macro of another crate, called through its path",
            one("other::load!(\"../../src/real/target.rs\");\n"),
            vec![],
        ),
        (
            "a macro of another crate, imported under its own name",
            one("use other::load;\nload!(\"../../src/real/target.rs\");\n"),
            vec![],
        ),
        (
            "a name of the standard library's that an import gives another macro",
            one("use other::load as vec;\nvec!(\"../../src/real/target.rs\");\n"),
            vec![],
        ),
        (
            "a name of the standard library's that another crate's macro carries",
            one("use other::vec;\nvec!(\"../../src/real/target.rs\");\n"),
            vec![],
        ),
        (
            "a name of the standard library's under a glob import",
            one("use other::*;\nvec!(\"../../src/real/target.rs\");\n"),
            vec![],
        ),
        (
            "a name of the standard library's called through a path",
            one("other::vec!(\"../../src/real/target.rs\");\n"),
            vec![],
        ),
        (
            "a name of the standard library's that the file defines, which pastes a call",
            one(
                "use other::load;\nmacro_rules! vec {\n    ($name:ident $bang:tt $file:literal) => {\n        $name $bang($file);\n    };\n}\nvec!(load ! \"../../src/real/target.rs\");\n",
            ),
            vec![],
        ),
    ];
    let kept = leaf_under(SHIM_PLACE, super::BINARY);
    assert_eq!(differing(&rows, &kept), Vec::<&str>::new());
    let plain = "use std::fmt::Write as _;\n\npub(crate) fn told(count: usize) -> String {\n    let mut line = String::new();\n    if !(count > 0) {\n        return format!(\"{}\", !(count == 0));\n    }\n    assert!(matches!(count, 1..));\n    assert_eq!(vec![count].len(), 1);\n    write!(line, \"{}\", format_args!(\"{count}\")).expect(\"a string takes it\");\n    writeln!(line).expect(\"a string takes it\");\n    if cfg!(test) && line.is_empty() {\n        panic!(\"{}\", include_str!(\"grandchild.rs\"));\n    }\n    line\n}\n";
    let inside: [Changed; 1] = [(
        "the standard library's macros of the program's files, and `!` behind a keyword",
        one(plain),
        vec![],
    )];
    let excluded = (vec![], vec![LEAF.to_owned()], vec![], None);
    assert_eq!(differing(&inside, &excluded), Vec::<&str>::new());
}

/// The check's reader refuses one file the root reaches, and the root's stop stands. A reader that
/// passes over a reached file it cannot read excludes the leaf.
#[test]
fn a_reached_file_the_reader_refuses_keeps_the_binary_root_s_stop() {
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[], &[]);
    let read = |path: &str| {
        if path == "crates/kestrike/program/adapter.rs" {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        read_decoded(&root, path)
    };
    assert_eq!(
        stopped_through(&root, LEAF, &read),
        leaf_under(SHIM_PLACE, super::BINARY)
    );
}

/// A path attribute of the program's module file names `leaf.rs`, which is a directory. The
/// walk follows regular files alone: the root's stop stands, and the check's reader is asked
/// for the module file and never for the directory. A walk that opens whatever stands at the
/// name, and reads the failure as the stop, asks the reader for it.
#[test]
fn a_reached_directory_keeps_the_binary_root_s_stop_unread() {
    let declared = format!("{PROGRAM}#[path = \"leaf.rs\"]\nmod leaf;\n");
    let changes = [(MODULE, declared.as_str()), ("../program/leaf.rs/keep", "")];
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &changes, &[]);
    let asked = std::cell::RefCell::new(Vec::new());
    assert_eq!(
        stopped_through(&root, LEAF, &spying(&root, &asked)),
        leaf_under(SHIM_PLACE, super::BINARY)
    );
    let asked = asked.into_inner();
    let module = "crates/kestrike/program/mod.rs".to_owned();
    let directory = "crates/kestrike/program/leaf.rs".to_owned();
    assert!(asked.contains(&module), "{asked:?}");
    assert!(!asked.contains(&directory), "{asked:?}");
}

/// A bare declaration of the program's module file has `locked.rs` beside a directory `locked`.
/// While that directory holds no `mod.rs`, `locked.rs` is the declaration's one file and the
/// leaf is excluded. With `mod.rs` in it and every lookup inside it refused, the walk cannot
/// tell that `locked.rs` is the one file, and the root's stop stands. A reader that takes a
/// failed lookup for a missing file follows `locked.rs` alone and excludes the leaf. Under a
/// user whose lookups pass a directory's mode the case returns behind its control.
#[test]
fn a_bare_declaration_whose_other_file_cannot_be_looked_up_keeps_the_binary_root_s_stop() {
    use std::os::unix::fs::PermissionsExt;
    let declared = format!("{PROGRAM}mod locked;\n");
    let changes = [
        (MODULE, declared.as_str()),
        ("../program/locked.rs", ""),
        ("../program/locked/keep", ""),
    ];
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &changes, &[]);
    assert_eq!(
        stopped(&root, LEAF),
        (vec![], vec![LEAF.to_owned()], vec![], None)
    );
    let locked = Listable(root.join("crates/kestrike/program/locked"));
    fs::write(locked.0.join("mod.rs"), "").expect("the file is written");
    fs::set_permissions(&locked.0, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let refused = fs::symlink_metadata(locked.0.join("mod.rs"))
        .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied);
    if !refused {
        eprintln!("skipped: this user looks up an entry of a directory of mode 0000");
        return;
    }
    let found = stopped(&root, LEAF);
    drop(locked);
    assert_eq!(found, leaf_under(SHIM_PLACE, super::BINARY));
}

/// The production files, the excluded files and the stop of the program's tree, with one more
/// file under another crate's directory, whose kernel source includes the leaf and `beside`.
fn program_scope(beside: &str) -> (Vec<String>, Vec<String>, Option<String>) {
    let spare = [("../../tools/drive/spare.rs", "")];
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &spare, &[]);
    let kernel = format!(
        "#[path = \"../../{LEAF}\"]\nmod held;\n#[path = \"../../{beside}\"]\nmod beside;\n"
    );
    written(&root, &[("package/src/k.rs", kernel.as_str())]);
    let read = |path: &str| read_decoded(&root, path);
    let scope = scope_files(&root.join("package"), &root, &read, &root, &package_sources)
        .expect("the classification completes");
    (
        scope.included().to_vec(),
        scope.excluded().to_vec(),
        scope.stop().map(str::to_owned),
    )
}

/// The root's stop stands where the kernel package includes a file the root reaches or the root
/// itself: the catalog classifies neither through the root's walk. In the control the package
/// includes a file of the other crate's directory that the root does not reach, and the leaf is
/// excluded. The package's own walk lists both reached files ahead of the leaf, so the last tree
/// lists a reached file behind the leaf: the leaf, classified first, is production there too
/// and nothing is excluded. A reader that puts the stop back at the reached file and leaves a
/// file it has already listed as excluded where it stands excludes the leaf. A path of the
/// package at which no entry stands, as a text that the check's reader alone holds has one, is
/// a reached file under no spelling and undoes nothing: a reader that takes every path its
/// directories do not list for a reached file stops there.
#[test]
fn a_reached_file_the_kernel_package_includes_keeps_the_binary_root_s_stop() {
    let stop = line_of_stop(SHIM_PLACE, super::BINARY);
    for beside in [
        "crates/kestrike/program/adapter_tests.rs",
        "crates/kestrike/src/bin/tool.rs",
    ] {
        assert_eq!(
            program_scope(beside),
            (vec![LEAF.to_owned()], vec![], Some(stop.clone())),
            "{beside}"
        );
    }
    assert_eq!(
        program_scope("crates/tools/drive/spare.rs"),
        (vec![], vec![LEAF.to_owned()], None),
        "the control"
    );
    assert_eq!(
        program_scope("crates/tools/drive/absent.rs"),
        (vec![], vec![LEAF.to_owned()], None),
        "a path at which no entry stands"
    );
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &[], &[]);
    let later = [LEAF, "crates/kestrike/program/adapter_tests.rs"];
    let (included, excluded, _, stopped) = ordered(&root, &later);
    assert_eq!(
        (included, excluded, stopped),
        (vec![LEAF.to_owned()], vec![], Some(stop)),
        "a reached file listed behind the leaf"
    );
}

/// A directory of mode 0311 opens each of its entries by name and refuses its listing, so no
/// listing shows how it spells an entry. The classification compares paths as texts, and a file
/// system that folds case opens `SRC/real/target.rs` as the leaf: where a path it compares is
/// not held to the names its directories list, the root's stop stands. The kernel source
/// includes the leaf and `crates/apart/spare.rs`, which the root does not reach. With every
/// directory listed the leaf is excluded; with the program's directory unlisted the walk
/// cannot hold a reached file to its name, and with `crates/apart` unlisted the classification
/// cannot tell the included file from a reached one under another spelling. A reader that
/// opens those files and never lists their directories excludes the leaf in both. A path
/// attribute can open its target through a directory that its `..` leaves again:
/// `blind/step/../../safe.rs` opens `safe.rs` beside the module by way of `blind`. With `blind`
/// listed the leaf is excluded; with it unlisted the walk cannot hold the name `step` to a
/// spelling, and the stop stands. A reader that holds the target's place to its listings, and
/// not each name the load traverses, excludes the leaf. Under a user who lists a directory of
/// mode 0311 the case returns behind its control.
#[test]
fn a_compared_path_whose_directory_cannot_be_listed_keeps_the_binary_root_s_stop() {
    use std::os::unix::fs::PermissionsExt;
    let spare = [("../../apart/spare.rs", "")];
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &spare, &[]);
    let kernel = format!(
        "#[path = \"../../{LEAF}\"]\nmod held;\n#[path = \"../../crates/apart/spare.rs\"]\nmod beside;\n"
    );
    written(&root, &[("package/src/k.rs", kernel.as_str())]);
    let scope = |root: &Path| {
        let read = |path: &str| read_decoded(root, path);
        let scope = scope_files(&root.join("package"), root, &read, root, &package_sources)
            .expect("the classification completes");
        (scope.excluded().to_vec(), scope.stop().map(str::to_owned))
    };
    assert_eq!(scope(&root), (vec![LEAF.to_owned()], None), "the control");
    let stop = line_of_stop(SHIM_PLACE, super::BINARY);
    for unlisted in ["crates/kestrike/program", "crates/apart"] {
        let directory = Listable(root.join(unlisted));
        let mode = fs::Permissions::from_mode(0o311);
        fs::set_permissions(&directory.0, mode).expect("the mode is set");
        if fs::read_dir(&directory.0).is_ok() {
            eprintln!("skipped: this user lists a directory of mode 0311");
            return;
        }
        let found = scope(&root);
        drop(directory);
        assert_eq!(found, (vec![], Some(stop.clone())), "{unlisted}");
    }
    let detour = format!("{PROGRAM}#[path = \"blind/step/../../safe.rs\"]\nmod safe;\n");
    let changes = [
        (MODULE, detour.as_str()),
        ("../program/safe.rs", ""),
        ("../program/blind/step/keep", ""),
    ];
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &changes, &[]);
    let kernel = format!("#[path = \"../../{LEAF}\"]\nmod held;\n");
    written(&root, &[("package/src/k.rs", kernel.as_str())]);
    let listed = (vec![LEAF.to_owned()], None);
    assert_eq!(scope(&root), listed, "a detour through a listed directory");
    let directory = Listable(root.join("crates/kestrike/program/blind"));
    fs::set_permissions(&directory.0, fs::Permissions::from_mode(0o311)).expect("the mode is set");
    let found = scope(&root);
    drop(directory);
    assert_eq!(
        found,
        (vec![], Some(stop)),
        "a detour through an unlisted directory"
    );
}

/// A path the kernel package includes is held against the reached files by the lookup of the
/// whole path, and a listing of one of its directories answers for nothing else. Below a
/// directory of mode 0311 the path `child/absent.rs` names no entry: the lookup says so, and
/// the leaf is excluded as it is with every directory listed. A reader that asks the first
/// directory it cannot list whether its next component stands keeps the stop for a file that
/// is not there. In a directory of mode 0444 the name `target.rs` is listed and cannot be
/// looked up; it is a link to a reached file. The lookup's answer is unknown, and no file is
/// excluded: the root's stop is back, and the classification of that file then ends with the
/// refusal of a directory it cannot search. A reader that takes the listed name for the file's
/// spelling excludes the leaf. Under a user who lists a directory of mode 0311 the case
/// returns behind its control.
#[test]
fn a_package_path_is_held_by_its_whole_lookup_and_by_no_prefix_s_listing() {
    use std::os::unix::fs::PermissionsExt;
    let scope = |root: &Path, beside: &str| {
        let kernel = format!(
            "#[path = \"../../{LEAF}\"]\nmod held;\n#[path = \"../../{beside}\"]\nmod beside;\n"
        );
        written(root, &[("package/src/k.rs", kernel.as_str())]);
        let read = |path: &str| read_decoded(root, path);
        scope_files(&root.join("package"), root, &read, root, &package_sources)
            .map(|scope| (scope.excluded().to_vec(), scope.stop().map(str::to_owned)))
            .map_err(|error| error.to_string())
    };
    let excluded = Ok((vec![LEAF.to_owned()], None));
    let keep = [("../../apart/child/keep", "")];
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &keep, &[]);
    let absent = "crates/apart/child/absent.rs";
    assert_eq!(scope(&root, absent), excluded, "an absent path, listed");
    let apart = Listable(root.join("crates/apart"));
    fs::set_permissions(&apart.0, fs::Permissions::from_mode(0o311)).expect("the mode is set");
    if fs::read_dir(&apart.0).is_ok() {
        eprintln!("skipped: this user lists a directory of mode 0311");
        return;
    }
    let below = scope(&root, absent);
    drop(apart);
    let link = [(
        "../../apart/target.rs",
        "../kestrike/program/adapter_tests.rs",
    )];
    let (_scratch, root) = program_checkout(&PROGRAM_TREE, &keep, &link);
    let apart = Listable(root.join("crates/apart"));
    fs::set_permissions(&apart.0, fs::Permissions::from_mode(0o444)).expect("the mode is set");
    let unknown = scope(&root, "crates/apart/target.rs");
    drop(apart);
    assert_eq!(
        below, excluded,
        "an absent path below an unlisted directory"
    );
    let stop = line_of_stop(SHIM_PLACE, super::BINARY);
    let refused = "crates/apart/mod.rs cannot be followed to a place under the checkout";
    assert!(
        unknown == Ok((vec![], Some(stop))) || unknown == Err(refused.to_owned()),
        "a listed link that cannot be looked up: {unknown:?}"
    );
}

/// A path attribute of a reached file whose target leaves the checkout ends the classification
/// with the refusal that a crate source's attribute gets, named by the reached file and its line.
/// In the control the target stands at the checkout's top and the leaf is excluded. The escape is
/// the error also where the same file holds a load that keeps the root's stop: an `include!` or
/// a path attribute that names no file ahead of the escaping attribute, or an inline module
/// around it. A walk that tests a file for such a load before it has placed each of the file's
/// path attributes reads the root's stop there. The attribute inside the inline module loads
/// from `adapter/grandchild/inner`, the directory the compiler gives it in a file that a bare
/// declaration loads: six `..` reach the checkout's top from there, where four do from the
/// file's own directory. With the target at the checkout's top each of those files keeps the
/// stop. An inline module with a path attribute of its own moves the directory its children
/// load from to that attribute's literal, taken from the file's own directory: under
/// `#[path = "."]` four `..` reach the checkout's top and five leave it, and under
/// `#[path = "one/two/three"]` seven reach it and eight leave it. A walk that takes the
/// module's name for its directory reads the stop for the first escape and ends with the
/// error for the second target, which stands in the checkout.
#[test]
fn a_reached_file_s_path_attribute_out_of_the_checkout_ends_the_classification() {
    let scope = |text: &str| {
        let changes = [(GRANDCHILD, text), ("../../../far.rs", "")];
        let (_scratch, root) = program_checkout(&PROGRAM_TREE, &changes, &[]);
        let kernel = format!("#[path = \"../../{LEAF}\"]\nmod held;\n");
        written(&root, &[("package/src/k.rs", kernel.as_str())]);
        let read = |path: &str| read_decoded(&root, path);
        scope_files(&root.join("package"), &root, &read, &root, &package_sources)
            .map(|scope| (scope.excluded().to_vec(), scope.stop().map(str::to_owned)))
    };
    let far = |ups: usize| format!("#[path = \"{}far.rs\"]\nmod far;\n", "../".repeat(ups));
    let error = scope(&far(5)).expect_err("the target leaves the checkout");
    assert!(crate::paths::Outside::of(&error).is_some(), "{error}");
    let place = "crates/kestrike/program/adapter/grandchild.rs:1: the target ";
    assert!(error.to_string().starts_with(place), "{error}");
    assert_eq!(
        scope(&far(4)).expect("the target stands in the checkout"),
        (vec![LEAF.to_owned()], None)
    );
    let stop = line_of_stop(SHIM_PLACE, super::BINARY);
    let forms = [
        ("include!(\"local.rs\");\n", "", 4, 2),
        ("#[path = \"absent/../gone.rs\"]\nmod gone;\n", "", 4, 3),
        ("mod inner {\n", "}\n", 6, 2),
    ];
    for (lead, tail, top, _) in forms {
        let text = format!("{lead}{}{tail}", far(top));
        assert_eq!(
            scope(&text).expect("the target stands in the checkout"),
            (vec![], Some(stop.clone())),
            "{lead}"
        );
    }
    for (lead, tail, top, line) in forms {
        let text = format!("{lead}{}{tail}", far(top + 1));
        let error = scope(&text).expect_err(lead);
        assert!(crate::paths::Outside::of(&error).is_some(), "{error}");
        let place = format!("crates/kestrike/program/adapter/grandchild.rs:{line}: the target ");
        assert!(error.to_string().starts_with(&place), "{error}");
    }
    let moved = [
        ("#[path = \".\"]\nmod inner {\n", 4),
        ("#[path = \"one/two/three\"]\nmod inner {\n", 7),
    ];
    let mut differing = Vec::new();
    for (lead, top) in moved {
        let inside = scope(&format!("{lead}{}}}\n", far(top)));
        if !inside.is_ok_and(|found| found == (vec![], Some(stop.clone()))) {
            differing.push((lead, "inside"));
        }
        let place = "crates/kestrike/program/adapter/grandchild.rs:3: the target ";
        let outside = scope(&format!("{lead}{}}}\n", far(top + 1)));
        let refused = outside.is_err_and(|error| {
            crate::paths::Outside::of(&error).is_some() && error.to_string().starts_with(place)
        });
        if !refused {
            differing.push((lead, "outside"));
        }
    }
    assert_eq!(differing, vec![]);
}

/// A lone carriage return in a reached file keeps the root's stop, and the file's path
/// attributes are placed all the same, so the escape on its first line ends the
/// classification: a walk that returns the stop as soon as it finds the carriage return reads
/// the stop where the target leaves the checkout. With the target inside the checkout the
/// same file keeps the stop: a walk that passes over the carriage return excludes the leaf. A
/// line comment runs across a lone carriage return to the line feed, so an attribute's words
/// behind one are comment: a walk that reads the carriage return as a line's end places a
/// target that no declaration loads and ends with the error.
#[test]
fn a_reached_file_that_holds_a_lone_carriage_return_has_its_path_attributes_placed() {
    let scope = |text: &str| {
        let changes = [(GRANDCHILD, text), ("../../../far.rs", "")];
        let (_scratch, root) = program_checkout(&PROGRAM_TREE, &changes, &[]);
        let kernel = format!("#[path = \"../../{LEAF}\"]\nmod held;\n");
        written(&root, &[("package/src/k.rs", kernel.as_str())]);
        let read = |path: &str| read_decoded(&root, path);
        scope_files(&root.join("package"), &root, &read, &root, &package_sources)
            .map(|scope| (scope.excluded().to_vec(), scope.stop().map(str::to_owned)))
    };
    let far = |ups: usize| format!("#[path = \"{}far.rs\"]\nmod far; \r", "../".repeat(ups));
    let stop = line_of_stop(SHIM_PLACE, super::BINARY);
    assert_eq!(
        scope(&far(4)).expect("the target stands in the checkout"),
        (vec![], Some(stop.clone())),
        "the target inside"
    );
    let comment = format!("// a note\r{}", far(5));
    assert_eq!(
        scope(&comment).expect("a comment holds no attribute"),
        (vec![], Some(stop)),
        "the attribute's words in a comment"
    );
    let error = scope(&far(5)).expect_err("the target leaves the checkout");
    assert!(crate::paths::Outside::of(&error).is_some(), "{error}");
    let place = "crates/kestrike/program/adapter/grandchild.rs:1: the target ";
    assert!(error.to_string().starts_with(place), "{error}");
}

/// One root: its label, the files written into the program's tree without its root, the stop's
/// place under the crate's source directory and the construct the stop names.
type Rooted = (
    &'static str,
    Vec<(&'static str, String)>,
    &'static str,
    &'static str,
);

/// Each row writes one root into the program's tree without its own, and the stop names that
/// root by the construct it holds: the same declaration outside `bin` or in a directory below it, a
/// second declaration, a bare one, a gate or a second attribute on it, a visibility, a
/// declaration inside an inline module or a body, and a root that holds more than its
/// declaration and a `main` that forwards. A reader that lifts the stop wherever a path
/// attribute's target stands outside the crate's source directory excludes the leaf in each.
/// A `main` whose body names the module's `main` ahead of an empty brace group holds a struct
/// literal and no call: a reader that takes any group for the call's arguments lifts the stop.
/// Between the parameters of `main` and its body the shape holds a return type behind `->` or
/// nothing: a reader that passes any words there lifts the stop for a `where` clause. The
/// return type is `()` or `std::process::ExitCode` and nothing more, and `main` takes no
/// parameter: a reader that passes any words behind `->`, any group there or any parameter
/// lifts the stop for a `where` clause behind `()`, for a type whose inner group holds a brace
/// group, where an item can stand, and for a parameter under a `cfg`.
#[test]
fn a_binary_root_of_another_shape_keeps_its_stop() {
    let declared = "#[path = \"../../program/mod.rs\"]\nmod program;\n";
    let forward = "\nfn main() -> std::process::ExitCode {\n    program::main()\n}\n";
    let root = |text: String| vec![("bin/tool.rs", text)];
    let and = |mut changes: Vec<(&'static str, String)>, file: &'static str| {
        changes.push((file, String::new()));
        changes
    };
    let rows: Vec<Rooted> = vec![
        (
            "the root's text in a source outside `bin`",
            vec![(
                "tool.rs",
                format!("#[path = \"../program/mod.rs\"]\nmod program;\n{forward}"),
            )],
            "tool.rs:1",
            super::AWAY,
        ),
        (
            "the root's text in a directory below `bin`",
            vec![(
                "bin/deep/tool.rs",
                format!("#[path = \"../../../program/mod.rs\"]\nmod program;\n{forward}"),
            )],
            "bin/deep/tool.rs:1",
            super::BINARY,
        ),
        (
            "a second declaration",
            and(
                root(format!("{declared}mod second;\n{forward}")),
                "bin/second.rs",
            ),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a bare declaration",
            and(root(format!("mod program;\n{forward}")), "bin/program.rs"),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a test gate on the declaration",
            root(format!("#[cfg(test)]\n{declared}{forward}")),
            "bin/tool.rs:2",
            super::BINARY,
        ),
        (
            "a `cfg_attr` beside the path attribute",
            root(format!(
                "#[cfg_attr(test, allow(unused))]\n{declared}{forward}"
            )),
            "bin/tool.rs:2",
            super::BINARY,
        ),
        (
            "the path in a `cfg_attr`",
            root(format!(
                "#[cfg_attr(all(), path = \"../../program/mod.rs\")]\nmod program;\n{forward}"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a visibility on the declaration",
            root(format!(
                "#[path = \"../../program/mod.rs\"]\npub mod program;\n{forward}"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "the declaration inside an inline module",
            root(
                "mod inner {\n    #[path = \"../../../program/mod.rs\"]\n    pub mod program;\n}\n\nfn main() -> std::process::ExitCode {\n    inner::program::main()\n}\n"
                    .to_owned(),
            ),
            "bin/tool.rs:2",
            super::BINARY,
        ),
        (
            "the declaration inside `main`'s body",
            root(
                "fn main() -> std::process::ExitCode {\n    #[path = \"../../program/mod.rs\"]\n    mod program;\n    program::main()\n}\n"
                    .to_owned(),
            ),
            "bin/tool.rs:2",
            super::BINARY,
        ),
        (
            "a second item",
            root(format!("{declared}{forward}\nfn spare() {{}}\n")),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a second function whose body is `main`'s",
            root(format!(
                "{declared}{forward}\nfn again() -> std::process::ExitCode {{\n    program::main()\n}}\n"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "an inner attribute",
            root(format!("#![allow(unused)]\n{declared}{forward}")),
            "bin/tool.rs:2",
            super::BINARY,
        ),
        (
            "a `main` that does more than forward",
            root(format!(
                "{declared}\nfn main() -> std::process::ExitCode {{\n    let code = program::main();\n    code\n}}\n"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "an empty struct literal where the call stands",
            root(format!(
                "{declared}\nfn main() -> program::main {{\n    program::main {{}}\n}}\n"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a `where` clause where a return type may stand",
            root(format!(
                "{declared}\nfn main() where u8: Copy {{\n    program::main()\n}}\n"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a `where` clause behind the unit return type",
            root(format!(
                "{declared}\nfn main() -> () where u8: Copy {{\n    program::main()\n}}\n"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a return type with a brace group inside another group",
            root(format!(
                "{declared}\nfn main() -> [u8; {{ 0 }}] {{\n    program::main()\n}}\n"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a parameter behind a `cfg` attribute",
            root(format!(
                "{declared}\nfn main(#[cfg(any())] spare: u8) -> std::process::ExitCode {{\n    program::main()\n}}\n"
            )),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "an `include!` beside the declaration",
            root(format!("{declared}{forward}include!(\"extra.rs\");\n")),
            "bin/tool.rs:1",
            super::BINARY,
        ),
        (
            "a target inside the crate's source directory",
            and(
                root(format!(
                    "#[path = \"../real/other.rs\"]\nmod program;\n{forward}"
                )),
                "real/other.rs",
            ),
            "bin/tool.rs:1",
            super::BINARY,
        ),
    ];
    for (label, changes, place, construct) in rows {
        let changes: Vec<(&str, &str)> = changes
            .iter()
            .map(|(file, text)| (*file, text.as_str()))
            .collect();
        let (_scratch, root) = program_checkout(&PROGRAM_TREE[1..], &changes, &[]);
        let place = format!("{}/{place}", super::CRATE);
        assert_eq!(
            stopped(&root, LEAF),
            leaf_under(&place, construct),
            "{label}"
        );
    }
}

#[test]
fn a_link_to_a_directory_of_module_files_stops_the_exclusion_of_a_file_they_declare() {
    let (_scratch, root, crate_dir) = scratch_crate("sources-stop-entry");
    let target = "crates/kestrike/real/target.rs";
    written(
        &crate_dir,
        &[
            (
                "mod.rs",
                "mod entry;\n#[cfg(test)]\n#[path = \"../real/target.rs\"]\nmod helper;\n",
            ),
            ("../shared/mod.rs", "mod alias;\n"),
            ("../real/target.rs", ""),
        ],
    );
    symlink("../shared", crate_dir.join("entry")).expect("the link is made");
    symlink("../real/target.rs", crate_dir.join("../shared/alias.rs")).expect("the link is made");
    let stop = line_of_stop("crates/kestrike/src/entry", super::LINK);
    assert_eq!(
        stopped(&root, target),
        (vec![target.to_owned()], vec![], vec![], Some(stop))
    );
}

/// Sets the directory's mode to 0755 when dropped, so that the scratch checkout can be removed.
struct Listable(PathBuf);

impl Drop for Listable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// A directory of mode 0311 refuses its listing, and the stop names it as `HIDDEN` ahead of the
/// link it holds. If `fs::read_dir` succeeds on it, the test skips its assertions.
#[test]
fn a_directory_that_cannot_be_listed_stops_every_exclusion() {
    use std::os::unix::fs::PermissionsExt;
    let (_scratch, root, crate_dir) = scratch_crate("sources-stop-hidden");
    let leaf = "crates/kestrike/src/real/leaf.rs";
    written(
        &crate_dir,
        &[
            ("mod.rs", LEAFED),
            ("other.rs", "mod alias;\n"),
            ("other/keep", ""),
            ("real/leaf.rs", ""),
        ],
    );
    let alias = crate_dir.join("other/alias.rs");
    symlink("../real/leaf.rs", &alias).expect("the link is made");
    let other = Listable(crate_dir.join("other"));
    let production = |stop: String| (vec![leaf.to_owned()], vec![], vec![], Some(stop));
    fs::set_permissions(&other.0, fs::Permissions::from_mode(0o311)).expect("the mode is set");
    if fs::read_dir(&other.0).is_ok() {
        eprintln!("skipped: this user lists a directory of mode 0311");
        return;
    }
    let hidden = stopped(&root, leaf);
    drop(other);
    let directory = line_of_stop("crates/kestrike/src/other", super::HIDDEN);
    assert_eq!(hidden, production(directory));
    let link = line_of_stop("crates/kestrike/src/other/alias.rs", super::LINK);
    assert_eq!(stopped(&root, leaf), production(link));
    fs::remove_file(&alias).expect("the link is removed");
    fs::write(&alias, "").expect("the file is written");
    assert_eq!(
        stopped(&root, leaf),
        (vec![], vec![leaf.to_owned()], vec![], None)
    );
}

/// A directory of mode 0444 lists its entries and refuses a lookup of each. The stop names the
/// directory as `UNSEARCHED` where its listing gives each entry's type, and as `HIDDEN` where
/// the type of an entry needs a lookup; the case reads which from its own listing of the
/// directory. A directory of mode 0311 stops as `HIDDEN` and one of mode
/// 0755 excludes the file. Under a user whose lookups pass mode bits the case returns early and
/// asserts nothing.
#[test]
fn a_directory_that_cannot_be_searched_stops_every_exclusion() {
    use std::os::unix::fs::PermissionsExt;
    let target = "crates/kestrike/src/real/target.rs";
    let rows = [
        (0o444, Some(super::UNSEARCHED)),
        (0o311, Some(super::HIDDEN)),
        (0o755, None),
    ];
    for (mode, construct) in rows {
        let (_scratch, root, crate_dir) = scratch_crate("sources-stop-unsearched");
        let files = [
            ("mod.rs", ALIASED),
            ("other/mod.rs", PLAIN),
            ("other/plain.rs", ""),
            ("real/target.rs", ""),
        ];
        written(&crate_dir, &files);
        let other = Listable(crate_dir.join("other"));
        fs::set_permissions(&other.0, fs::Permissions::from_mode(mode)).expect("the mode is set");
        if mode == 0o444 && fs::symlink_metadata(other.0.join("mod.rs")).is_ok() {
            eprintln!("skipped: this user looks up an entry of a directory of mode 0444");
            return;
        }
        let typed = fs::read_dir(&other.0).is_ok_and(|mut entries| {
            entries.all(|entry| entry.is_ok_and(|entry| entry.file_type().is_ok()))
        });
        let construct = match construct {
            Some(super::UNSEARCHED) if !typed => Some(super::HIDDEN),
            construct => construct,
        };
        let found = stopped(&root, target);
        drop(other);
        let expected = match construct {
            Some(construct) => {
                let stop = line_of_stop("crates/kestrike/src/other", construct);
                (vec![target.to_owned()], vec![], vec![], Some(stop))
            }
            None => (vec![], vec![target.to_owned()], vec![], None),
        };
        assert_eq!(found, expected, "mode {mode:o}");
    }
}

/// The compiler loads a path attribute inside an inline module from the file's own directory
/// joined with the module's name where a path attribute loaded the file, and from the file's stem
/// directory otherwise. The classification places the target from both and refuses one that
/// either placement puts outside the checkout. With one `..` fewer both stay inside, and the
/// attribute stops as `NESTED`. Six `..` put the target outside from the file's own directory
/// alone. With `child` under the stem directory a link out of the checkout, the target `x.rs`
/// is outside from the stem directory alone, and with no such link it stops as `NESTED`.
#[test]
fn a_path_attribute_inside_an_inline_module_is_held_to_the_checkout_from_both_directories() {
    let host = |target: &str| format!("mod child {{ #[path = \"{target}\"] mod live; }}\n");
    let classify = |target: &str, linked: bool| {
        let (scratch, root, crate_dir) = scratch_crate("sources-stop-both");
        let text = host(target);
        let files = [
            ("mod.rs", HOSTED),
            ("other/host.rs", text.as_str()),
            ("other/child/keep", ""),
            ("data/leaf.rs", ""),
        ];
        written(&crate_dir, &files);
        if linked {
            let outside = scratch.0.join("outside");
            fs::create_dir_all(crate_dir.join("other/host")).expect("the directory is made");
            fs::create_dir(&outside).expect("the directory is made");
            symlink(&outside, crate_dir.join("other/host/child")).expect("the link is made");
        }
        let kernel = "#[path = \"../../crates/kestrike/src/data/leaf.rs\"]\nmod held;\n";
        written(&root, &[("package/src/k.rs", kernel)]);
        let read = |path: &str| read_decoded(&root, path);
        scope_files(&root.join("package"), &root, &read, &root, &package_sources)
            .map(|scope| (scope.included().to_vec(), scope.stop().map(str::to_owned)))
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        classify("../../../../../../outside.rs", false),
        Err(
            "crates/kestrike/src/other/host.rs:1: the target ../outside.rs of the path attribute \
             '../../../../../../outside.rs' holds a .. component"
                .to_owned()
        )
    );
    let stop = line_of_stop("crates/kestrike/src/other/host.rs:1", super::NESTED);
    assert_eq!(
        classify("../../../../../outside.rs", false),
        Ok((
            vec!["crates/kestrike/src/data/leaf.rs".to_owned()],
            Some(stop.clone())
        ))
    );
    assert_eq!(
        classify("x.rs", true),
        Err("crates/kestrike/src/other/host.rs:1: the target \
             crates/kestrike/src/other/host/child/x.rs of the path attribute 'x.rs' leaves the \
             checkout through a link"
            .to_owned())
    );
    assert_eq!(
        classify("x.rs", false),
        Ok((
            vec!["crates/kestrike/src/data/leaf.rs".to_owned()],
            Some(stop)
        ))
    );
}

#[test]
fn a_judged_path_attribute_out_of_the_checkout_is_refused_wherever_it_stands() {
    let unrelated = "#[path = \"/nowhere/x.rs\"]\nmod unrelated;\n";
    let rows = [
        (
            "a holder whose text lacks the included file's name",
            unrelated.to_owned(),
            Err("/nowhere/x.rs"),
        ),
        (
            "a holder whose text holds the included file's name",
            "#[path = \"/nowhere/target.rs\"]\nmod unrelated;\n".to_owned(),
            Err("/nowhere/target.rs"),
        ),
        (
            "the first holder with an escaped path attribute behind the absolute one",
            format!("{unrelated}{RETURNED}").replace('\r', "\n"),
            Err("/nowhere/x.rs"),
        ),
        (
            "a control: the attribute names a file of the source directory",
            "#[path = \"../real/x.rs\"]\nmod unrelated;\n".to_owned(),
            Ok(()),
        ),
    ];
    for (label, holder, expected) in rows {
        let (_scratch, root, crate_dir) = scratch_crate("sources-stop-outside");
        let files = [
            ("mod.rs", ALIASED),
            ("other/mod.rs", holder.as_str()),
            ("real/target.rs", ""),
        ];
        written(&crate_dir, &files);
        let kernel = "#[path = \"../../crates/kestrike/src/real/target.rs\"]\nmod held;\n";
        written(&root, &[("package/src/k.rs", kernel)]);
        let read = |path: &str| read_decoded(&root, path);
        let found = scope_files(&root.join("package"), &root, &read, &root, &package_sources)
            .map(|_| ())
            .map_err(|error| error.to_string());
        let expected = expected.map_err(|target| {
            format!(
                "crates/kestrike/src/other/mod.rs:1: the target {target} of the path attribute \
                 '{target}' is absolute"
            )
        });
        assert_eq!(found, expected, "{label}");
    }
}

/// Each call writes forty sources whose texts no earlier call has judged, so [`super::judged`]
/// computes each on the threads the count allows.
#[test]
fn the_survey_gives_one_result_for_every_count_of_workers() {
    use super::Digest as _;
    let survey = |workers: usize| {
        let (_scratch, root, crate_dir) = scratch_crate("sources-stop-workers");
        let mut pending = Vec::new();
        for at in 0..40 {
            let held = match at {
                7 => "make! { mod live; }\n".to_owned(),
                23 => "#[path = r\"x.rs\"]\nmod x;\n".to_owned(),
                31 => "#[path = \"/nowhere/x.rs\"]\nmod x;\n".to_owned(),
                35 => "#[path = \"/nowhere/y.rs\"]\nmod y;\n".to_owned(),
                _ => format!("#[path = \"m{at}.rs\"]\nmod m;\n"),
            };
            let text = format!("// {workers} workers, source {at}\n{held}");
            written(&crate_dir, &[(&format!("d{at:02}/f.rs"), &text)]);
            pending.push((super::Sha256::digest(text.as_bytes()).into(), text));
        }
        let read = |path: &str| read_decoded(&root, path);
        let found = super::surveyed(&root, &root, &read, workers).expect("the walk completes");
        let outside = found.outside.map(|outside| outside.to_string());
        let each: Vec<_> = super::judged(&pending, workers)
            .iter()
            .map(|held| {
                let includes = held.includes.clone();
                (
                    held.stop,
                    held.paths.clone(),
                    includes,
                    held.declares,
                    held.loads,
                )
            })
            .collect();
        (found.holders, found.stop, outside, each)
    };
    let one = survey(1);
    let holders: Vec<String> = (0..40)
        .filter(|at| *at != 7)
        .map(|at| format!("crates/kestrike/src/d{at:02}/f.rs"))
        .collect();
    let stop = line_of_stop("crates/kestrike/src/d07/f.rs:2", super::MADE);
    let outside = "crates/kestrike/src/d31/f.rs:2: the target /nowhere/x.rs of the path attribute \
                   '/nowhere/x.rs' is absolute";
    assert_eq!(
        (&one.0, &one.1, &one.2),
        (&holders, &Some(stop), &Some(outside.to_owned()))
    );
    assert_eq!(one.3.len(), 40);
    assert_eq!(
        one.3[7],
        (Some((2, super::MADE)), vec![], vec![], true, None)
    );
    assert_eq!(one.3[23].0, Some((2, super::UNJUDGED)));
    let judged = (2, String::new(), "m0.rs".to_owned(), Some(vec![]));
    assert_eq!(one.3[0], (None, vec![judged], vec![], true, Some(2)));
    for workers in [2, 8, 64] {
        assert_eq!(survey(workers), one, "{workers} workers");
    }

    let text = "#[path = \"../../x.rs\"]\nmod x;\n";
    let key: [u8; 32] = super::Sha256::digest(text.as_bytes()).into();
    let placed = |file: &str| {
        let (_scratch, root, crate_dir) = scratch_crate("sources-stop-placed");
        written(&crate_dir, &[(file, text)]);
        let read = |path: &str| read_decoded(&root, path);
        let found = super::surveyed(&root, &root, &read, 1).expect("the walk completes");
        let kept = super::HELD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(&key);
        assert!(kept, "the text's result is kept behind its first survey");
        (found.holders, found.stop)
    };
    let deep = (vec!["crates/kestrike/src/a/b/f.rs".to_owned()], None);
    let away = line_of_stop("crates/kestrike/src/a/f.rs:1", super::AWAY);
    let shallow = (vec!["crates/kestrike/src/a/f.rs".to_owned()], Some(away));
    assert_eq!(placed("a/b/f.rs"), deep);
    assert_eq!(placed("a/f.rs"), shallow);
    assert_eq!(placed("a/b/f.rs"), deep);
}

/// `ordered` returns `(production, excluded, refusals, stop)` of the scratch checkout `root` for a
/// package whose walk lists the files `included` in that order.
fn ordered(
    root: &Path,
    included: &[&str],
) -> (Vec<String>, Vec<String>, Vec<String>, Option<String>) {
    fs::create_dir_all(root.join("package")).expect("the package is made");
    let read = |path: &str| read_decoded(root, path);
    let walk = |_: &Path, top: &Path| Ok(included.iter().map(|path| top.join(path)).collect());
    let scope = scope_files(&root.join("package"), root, &read, root, &walk)
        .expect("the classification completes");
    let refusals = messages(scope.refusals())
        .into_iter()
        .map(str::to_owned)
        .collect();
    (
        scope.included().to_vec(),
        scope.excluded().to_vec(),
        refusals,
        scope.stop().map(str::to_owned),
    )
}

const CFG_ROOT: &str = "mod a;\n#[cfg(test)]\n#[path = \"leaf.rs\"]\nmod helper;\n";
const CFG_A: &str = "#[path = \"b.rs\"]\nmod b;\nmod g;\n";
const CFG_B: &str = "mod leaf;\n#[cfg(any())]\n#[path = \"a.rs\"]\nmod back;\n";
const LATER_ROOT: &str = "mod a;\n#[cfg(test)]\n#[path = \"leaf.rs\"]\nmod helper;\n#[cfg(test)]\n#[path = \"z.rs\"]\nmod z;\n";
const SECOND_ROOT: &str = "mod c;\n#[cfg(test)]\n#[path = \"a.rs\"]\nmod helper;\n";
const PLAIN_ROOT: &str = "mod p;\nmod q;\n#[cfg(test)]\n#[path = \"p/y/leaf.rs\"]\nmod helper;\n";

/// In each tree a module file on an included file's chain declares a child whose declaration
/// prompts a lookup of the parent's standing while the parent's search is open. Each included
/// file takes one standing alone and in every order of the package's files. In the first tree
/// the child's declaration of its parent is disabled, in the second the name search resolves a
/// bare declaration to a file in the declarer's directory, and in the third the two files
/// declare each other by live path attributes; a live chain from the root loads each included
/// file of these three. In the fourth tree the search of `b.rs` looks up the open `a.rs` and
/// then starts the search of `z.rs`, which completes, so the outer search stays partial behind
/// a complete inner one. In the fifth tree `c.rs` loads `a.rs` only when a path attribute loads
/// `c.rs`, and the one such attribute stands in `f.rs`, which `c.rs` itself loads: `a.rs` is
/// excluded beside its test-only alias.
#[test]
fn a_standing_found_while_a_declaring_file_is_open_is_found_again() {
    type Tree<'t> = (&'t str, &'t [(&'t str, &'t str)], &'t [(&'t str, bool)]);
    let trees: [Tree<'_>; 5] = [
        (
            "a declarer that a disabled path attribute of its child names",
            &[
                ("mod.rs", CFG_ROOT),
                ("a.rs", CFG_A),
                ("b.rs", CFG_B),
                ("a/g.rs", ""),
                ("leaf.rs", ""),
            ],
            &[("a/g.rs", true), ("leaf.rs", true)],
        ),
        (
            "two module files of one directory that name each other",
            &[
                ("mod.rs", PLAIN_ROOT),
                ("p/mod.rs", "#[path = \"x.rs\"]\nmod x;\n"),
                ("p/x.rs", "mod y;\nmod other;\n"),
                ("p/y.rs", "mod x;\nmod leaf;\n"),
                ("p/y/x.rs", ""),
                ("p/y/leaf.rs", ""),
                ("p/other.rs", ""),
                ("q/mod.rs", "#[path = \"y.rs\"]\nmod y;\n"),
                ("q/y.rs", ""),
            ],
            &[("p/other.rs", true), ("p/y/leaf.rs", true)],
        ),
        (
            "two module files that declare each other by live path attributes",
            &[
                ("mod.rs", CFG_ROOT),
                ("a.rs", CFG_A),
                ("b.rs", "mod leaf;\n#[path = \"a.rs\"]\nmod back;\n"),
                ("a/g.rs", ""),
                ("leaf.rs", ""),
            ],
            &[("a/g.rs", true), ("leaf.rs", true)],
        ),
        (
            "a declarer open ahead of a file whose own search is complete",
            &[
                ("mod.rs", LATER_ROOT),
                ("a.rs", CFG_A),
                ("b.rs", CFG_B),
                ("z.rs", "#[path = \"b.rs\"]\nmod again;\n"),
                ("a/g.rs", ""),
                ("leaf.rs", ""),
            ],
            &[("a/g.rs", true), ("leaf.rs", true)],
        ),
        (
            "a file that only a second load of its declarer would load",
            &[
                ("mod.rs", SECOND_ROOT),
                ("c.rs", "mod a;\n#[path = \"f.rs\"]\nmod m;\n"),
                ("c/a.rs", ""),
                ("f.rs", "#[cfg(any())]\n#[path = \"c.rs\"]\nmod back;\n"),
                ("a.rs", ""),
            ],
            &[("c.rs", true), ("f.rs", true), ("a.rs", false)],
        ),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (label, files, included) in trees {
        let (_scratch, root, crate_dir) = scratch_crate("sources-kept-standing");
        written(&crate_dir, files);
        let paths: Vec<(String, bool)> = included
            .iter()
            .map(|(file, production)| (format!("{}/{file}", super::CRATE), *production))
            .collect();
        let mut orders: Vec<Vec<usize>> = (0..paths.len()).map(|at| vec![at]).collect();
        let mut whole = vec![Vec::new()];
        for _ in 0..paths.len() {
            whole = whole
                .iter()
                .flat_map(|order: &Vec<usize>| {
                    let rest = (0..paths.len()).filter(|at| !order.contains(at));
                    rest.map(|at| order.iter().copied().chain([at]).collect())
                })
                .collect();
        }
        orders.extend(whole);
        for order in orders {
            let listed: Vec<&str> = order.iter().map(|at| paths[*at].0.as_str()).collect();
            let standing = |production: bool| -> Vec<String> {
                let chosen = order.iter().filter(|at| paths[**at].1 == production);
                chosen.map(|at| paths[*at].0.clone()).collect()
            };
            found.push((label, listed.join(" then "), ordered(&root, &listed)));
            let stands = (standing(true), standing(false), vec![], None);
            expected.push((label, listed.join(" then "), stands));
        }
    }
    assert_eq!(found, expected);
}

/// `p/mod.rs` loads `p/d/foo.rs` through the inline module `d`, so the `mod leaf;` of `foo.rs`
/// loads `p/d/foo/leaf.rs` in production. `p/d/s.rs`, which a path attribute of the root loads,
/// loads `foo.rs` by a path attribute too, and that load gives `mod leaf;` the file
/// `p/d/leaf.rs`. The path attribute gives `foo.rs` a production standing in its own directory,
/// and the classifier still searches `p/mod.rs` for a bare declaration of `foo.rs`: `foo/leaf.rs` is
/// production despite its test-only alias in all three arrangements. In
/// the control, `p/mod.rs` is empty, so only the path attribute loads `foo.rs` and
/// `foo/leaf.rs` is excluded in each arrangement.
#[test]
fn a_module_file_a_path_attribute_loads_takes_its_bare_standing_from_a_directory_above() {
    let early = format!("{}/p/d/early.rs", super::CRATE);
    let leaf = format!("{}/p/d/foo/leaf.rs", super::CRATE);
    let arrangements = [vec![&early, &leaf], vec![&leaf, &early], vec![&leaf]];
    let classify = |above: &str| {
        let (_scratch, root, crate_dir) = scratch_crate("sources-bare-above");
        let tested = "mod p;\n#[path = \"p/d/s.rs\"]\nmod s;\n#[cfg(test)]\n#[path = \"p/d/foo/leaf.rs\"]\nmod helper;\n";
        let back = "mod leaf;\n#[cfg(any())]\n#[path = \"s.rs\"]\nmod back;\n";
        written(
            &crate_dir,
            &[
                ("mod.rs", tested),
                ("p/mod.rs", above),
                ("p/d/foo.rs", back),
                ("p/d/s.rs", "#[path = \"foo.rs\"]\nmod foo;\nmod early;\n"),
                ("p/d/early.rs", ""),
                ("p/d/leaf.rs", ""),
                ("p/d/foo/leaf.rs", ""),
            ],
        );
        arrangements.clone().map(|listed| {
            let listed: Vec<&str> = listed.into_iter().map(String::as_str).collect();
            ordered(&root, &listed)
        })
    };
    let stands = |production: &[&String], excluded: &[&String]| {
        let owned = |files: &[&String]| -> Vec<String> {
            files.iter().map(|file| (*file).clone()).collect()
        };
        (owned(production), owned(excluded), Vec::new(), None)
    };
    assert_eq!(
        classify("mod d {\n    mod foo;\n}\n"),
        [
            stands(&[&early, &leaf], &[]),
            stands(&[&leaf, &early], &[]),
            stands(&[&leaf], &[]),
        ]
    );
    assert_eq!(
        classify(""),
        [
            stands(&[&early], &[&leaf]),
            stands(&[&early], &[&leaf]),
            stands(&[], &[&leaf]),
        ]
    );
}

/// Module files that each declare every other by a live path attribute give one partial search
/// for each order in which the declarations reach them. With seven such files the classification
/// completes and the leaf that the last of them declares is production beside a test-only
/// alias; with eight files, classification fails because the number of partial searches exceeds
/// 10,000, the value of [`super::PARTIAL`] that the error and the help print.
#[test]
fn module_files_that_all_declare_each_other_end_the_classification() {
    let classify = |count: usize| {
        let (_scratch, root, crate_dir) = scratch_crate("sources-kept-cycle");
        let tested =
            "#[path = \"f0.rs\"]\nmod f0;\n#[cfg(test)]\n#[path = \"leaf.rs\"]\nmod helper;\n";
        written(&crate_dir, &[("mod.rs", tested), ("leaf.rs", "")]);
        for at in 0..count {
            let mut text: String = (0..count)
                .filter(|other| *other != at)
                .map(|other| format!("#[path = \"f{other}.rs\"]\nmod m{other};\n"))
                .collect();
            if at + 1 == count {
                text.push_str("mod leaf;\n");
            }
            written(&crate_dir, &[(&format!("f{at}.rs"), text.as_str())]);
        }
        fs::create_dir_all(root.join("package")).expect("the package is made");
        let read = |path: &str| read_decoded(&root, path);
        let walk = |_: &Path, top: &Path| Ok(vec![top.join(super::CRATE).join("leaf.rs")]);
        scope_files(&root.join("package"), &root, &read, &root, &walk)
            .map(|scope| (scope.included().to_vec(), scope.excluded().to_vec()))
            .map_err(|error| error.to_string())
    };
    let leaf = format!("{}/leaf.rs", super::CRATE);
    assert_eq!(classify(7), Ok((vec![leaf], vec![])));
    let error = classify(8).expect_err("the searches pass the bound");
    let bound = "module files declare each other in more than 10000 searches at ";
    assert!(error.starts_with(bound), "{error}");
}

/// The token reader detects both `make! { mod live; }` and the `macro` item. In
/// the last two rows the survey detects the `include!` and the token reading detects the `macro`
/// item, so the survey compares line numbers across detectors.
#[test]
fn the_stop_names_the_construct_on_the_earliest_line_of_a_source() {
    let include = "::core::include!(\"missing.rs\");\n";
    let rows = [
        ("make! { mod live; }\nmacro late() {}\n", super::MADE),
        ("macro early() {}\nmake! { mod live; }\n", super::MACRO_ITEM),
        (&*format!("{include}macro late() {{}}\n"), super::INCLUDES),
        (
            &*format!("macro early() {{}}\n{include}"),
            super::MACRO_ITEM,
        ),
    ];
    for (text, construct) in rows {
        let (_scratch, root, crate_dir) = scratch_crate("sources-stop-lines");
        written(&crate_dir, &[("other/two.rs", text)]);
        let read = |path: &str| read_decoded(&root, path);
        let found = super::surveyed(&root, &root, &read, 1).expect("the walk completes");
        let stop = line_of_stop("crates/kestrike/src/other/two.rs:1", construct);
        assert_eq!(found.stop, Some(stop), "{text:?}");
    }
}

#[test]
fn the_survey_reads_a_source_at_the_walks_depth_and_stops_past_it() {
    let nested = |depth: usize| {
        let (scratch, root, crate_dir) = scratch_crate("sources-stop-depth");
        let mut deep = crate_dir.clone();
        let mut place = String::from(super::CRATE);
        for _ in 0..depth {
            deep.push("d");
            place.push_str("/d");
        }
        fs::create_dir_all(&deep).expect("the nested directories are made");
        fs::write(deep.join("leaf.rs"), "macro leaf() {}\n").expect("the source is written");
        let read = |path: &str| read_decoded(&root, path);
        let found = super::surveyed(&root, &root, &read, 1);
        fs::remove_file(deep.join("leaf.rs")).expect("the source is removed");
        for _ in 0..depth {
            fs::remove_dir(&deep).expect("the directory is removed");
            deep.pop();
        }
        drop(scratch);
        (
            found.map(|survey| survey.stop),
            format!("{place}/leaf.rs:1"),
        )
    };
    let (found, place) = nested(WALK_DEPTH);
    let stop = line_of_stop(&place, super::MACRO_ITEM);
    assert_eq!(found.map_err(|error| error.to_string()), Ok(Some(stop)));
    let (found, _) = nested(WALK_DEPTH + 1);
    let error = found.expect_err("the nesting passes the depth").to_string();
    let bound = format!("nests directories more than {WALK_DEPTH} deep");
    assert!(error.ends_with(&bound), "{error}");
}

/// For `\xFF.rs`, the survey bypasses its reader, which takes UTF-8 paths: the reader receives a
/// request for `lib.rs` alone, and the stop names the source's `macro` item under the lossy
/// form of its name. The function control distinguishes a construct-triggered stop from a
/// filename-triggered stop.
#[test]
fn a_source_whose_name_is_no_utf8_is_read_from_the_tree_and_stops_by_its_construct() {
    let (_scratch, root, crate_dir) = scratch_crate("sources-stop-unnamed");
    let unnamed = crate_dir.join(std::ffi::OsStr::from_bytes(b"\xff.rs"));
    let survey = |text: &str| {
        fs::write(&unnamed, text).expect("the source is written");
        let asked = std::cell::RefCell::new(Vec::new());
        let found = super::surveyed(&root, &root, &spying(&root, &asked), 1);
        (found.expect("the walk completes").stop, asked.take())
    };
    let stop = line_of_stop("crates/kestrike/src/\u{fffd}.rs:1", super::MACRO_ITEM);
    assert_eq!(
        survey("macro unnamed() {}\n"),
        (Some(stop), vec![LIB.to_owned()])
    );
    assert_eq!(survey("fn unnamed() {}\n"), (None, vec![LIB.to_owned()]));
}

/// The one path attribute that declares `real/target.rs` stands in the text behind the link
/// `other/spare.rs`, which the survey skips: the classification refuses the included file as
/// declared by no module file, and the stop names the link. With `other/spare.rs` a regular
/// file of the same text, the refusal names a declaration outside the file's module files.
/// In the leaf fixture, `other/mod.rs` declares `other/spare.rs`, whose link target names
/// `other/x.rs` by a path
/// attribute, and `x.rs` declares the included leaf. The survey stops at the link and the
/// classification reports the leaf as undeclared. When `other/spare.rs` is a regular file, the
/// classification refuses the leaf as declared outside its module files.
#[test]
fn a_file_that_only_a_skipped_links_text_declares_is_refused_as_undeclared() {
    let target = "crates/kestrike/src/real/target.rs";
    let declaring = "#[path = \"../real/target.rs\"]\nmod live;\n";
    let files = [
        ("mod.rs", "mod other;\n"),
        ("other/mod.rs", ""),
        ("real/target.rs", ""),
        ("../holder.inc", declaring),
    ];
    let (_scratch, root, crate_dir) = scratch_crate("sources-link-declares");
    written(&crate_dir, &files);
    symlink("../../holder.inc", crate_dir.join("other/spare.rs")).expect("the link is made");
    let undeclared = format!(
        "the kernel package includes {target} and no module file declares it through \
         declarations that reach the crate root; searched ['crates/kestrike/src/real/mod.rs', \
         'crates/kestrike/src/real.rs', 'crates/kestrike/src/mod.rs', \
         'crates/kestrike/src/lib.rs'] and the crate's path attributes"
    );
    let stop = line_of_stop("crates/kestrike/src/other/spare.rs", super::LINK);
    assert_eq!(
        stopped(&root, target),
        (vec![], vec![], vec![undeclared], Some(stop))
    );
    let (_scratch, root, crate_dir) = scratch_crate("sources-link-declares");
    written(&crate_dir, &files);
    written(&crate_dir, &[("other/spare.rs", declaring)]);
    let elsewhere = format!(
        "{target} is declared only by a path attribute outside its module files and the crate \
         root, in a file whose place in the crate the scope rule does not read"
    );
    assert_eq!(
        stopped(&root, target),
        (vec![], vec![], vec![elsewhere], None)
    );

    let leaf = "crates/kestrike/src/other/leaf.rs";
    let naming = "#[path = \"x.rs\"]\nmod x;\n";
    let files = [
        ("mod.rs", "mod other;\n"),
        ("other/mod.rs", "mod spare;\n"),
        ("other/x.rs", "mod leaf;\n"),
        ("other/leaf.rs", ""),
        ("../named.inc", naming),
    ];
    let (_scratch, root, crate_dir) = scratch_crate("sources-link-names");
    written(&crate_dir, &files);
    symlink("../../named.inc", crate_dir.join("other/spare.rs")).expect("the link is made");
    let undeclared = format!(
        "the kernel package includes {leaf} and no module file declares it through \
         declarations that reach the crate root; searched ['crates/kestrike/src/other/mod.rs', \
         'crates/kestrike/src/other.rs', 'crates/kestrike/src/mod.rs', \
         'crates/kestrike/src/lib.rs'] and the crate's path attributes"
    );
    let stop = line_of_stop("crates/kestrike/src/other/spare.rs", super::LINK);
    assert_eq!(
        stopped(&root, leaf),
        (vec![], vec![], vec![undeclared], Some(stop))
    );
    let (_scratch, root, crate_dir) = scratch_crate("sources-link-names");
    written(&crate_dir, &files);
    written(&crate_dir, &[("other/spare.rs", naming)]);
    let elsewhere = format!(
        "{leaf} is declared only by a path attribute outside its module files and the crate \
         root, in a file whose place in the crate the scope rule does not read"
    );
    assert_eq!(
        stopped(&root, leaf),
        (vec![], vec![], vec![elsewhere], None)
    );
    // The link stands at `other/mod.rs`, a name the search for the leaf's declaration opens: the
    // text behind it declares the leaf, which is production, and the stop names the link.
    let files = [
        ("mod.rs", "mod other;\n"),
        ("other/leaf.rs", ""),
        ("../direct.inc", "mod leaf;\n"),
    ];
    let (_scratch, root, crate_dir) = scratch_crate("sources-link-opened");
    written(&crate_dir, &files);
    symlink("../../direct.inc", crate_dir.join("other/mod.rs")).expect("the link is made");
    let stop = line_of_stop("crates/kestrike/src/other/mod.rs", super::LINK);
    assert_eq!(
        stopped(&root, leaf),
        (vec![leaf.to_owned()], vec![], vec![], Some(stop))
    );
}

#[test]
fn the_help_gives_each_bound_of_the_classification_its_constant() {
    let help = include_str!("../tools/weaken_orderings/help.md");
    let folded = help.split_whitespace().collect::<Vec<_>>().join(" ");
    let chain = format!(
        "`module files chain more than {} deep at FILE`",
        super::CHAIN
    );
    let partial = format!(
        "`module files declare each other in more than {} searches at FILE`",
        super::PARTIAL
    );
    assert!(folded.contains(&chain), "{chain}");
    assert!(folded.contains(&partial), "{partial}");
}
