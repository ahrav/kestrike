//! The walk reports faults for module paths with more than `WALK_NAMES` names, for files
//! outside the walk's directory and for a `path` value with an escape, and `cfg_met` reports one
//! for more than `CFG_ATOMS` atoms.
//! `module_walk` returns the first matching module path before attempting to read a later
//! declaration's missing file.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use super::module_walk::{CFG_ATOMS, ModuleWalk, WALK_NAMES, Walked, cfg_met};
use crate::paths::tests::Scratch;

fn written(top: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create_new(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
}

const ROOT: &str = "\
#![cfg(feature = \"root\")]
#[cfg(unix)]
mod inline {
    #![cfg(feature = \"inner\")]
    #[cfg(target_os = \"linux\")]
    #[test]
    fn held() {}
    #[cfg(any())]
    #[cfg(feature = \"never\")]
    #[test]
    fn held() {}
    #[path = \"named.rs\"]
    mod filed;
    mod plain;
}
#[cfg_attr(unix, path = \"unix.rs\")]
mod either;
#[cfg(any())]
#[cfg(not(a, b))]
mod torn;
mod torn;
::core::include!(\"parts.rs\");
#[cfg(any())]
::core::include!(\"gated.rs\");
mod twice {}
#[path = \"missing.rs\"]
mod twice;
mod both;
";

fn planted(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    written(
        &scratch.0,
        &[
            ("crate/src/lib.rs", ROOT),
            ("crate/src/inline/named.rs", "fn in_named() {}\n"),
            ("crate/src/inline/plain.rs", "fn in_plain() {}\n"),
            ("crate/src/unix.rs", "fn in_unix() {}\n"),
            ("crate/src/either.rs", "fn in_either() {}\n"),
            ("crate/src/torn.rs", ""),
            ("crate/src/parts.rs", "#[cfg(windows)]\nmod parted;\n"),
            ("crate/src/parted.rs", ""),
            ("crate/src/gated.rs", "mod behind_gate;\n"),
            ("crate/src/behind_gate.rs", ""),
            ("crate/src/both.rs", ""),
            ("crate/src/both/mod.rs", ""),
            ("outside.rs", "fn outside() {}\n"),
        ],
    );
    scratch
}

fn text(words: &[&str]) -> Vec<String> {
    words.iter().map(|&word| word.to_owned()).collect()
}

#[test]
fn each_way_to_a_scope_carries_the_conditions_it_passes() {
    let scratch = planted("walk-ways");
    let under = scratch.0.join("crate");
    let root = under.join("src/lib.rs");
    let walk = ModuleWalk::new(&under);
    let resolved = under.canonicalize().unwrap();
    let ways = |names: &[&str]| walk.module_walks(&root, names, true).unwrap();
    let told = |names: &[&str]| -> Vec<(String, Vec<String>, Vec<String>)> {
        ways(names)
            .iter()
            .map(|way| {
                let file = way.file().strip_prefix(&resolved).unwrap();
                (
                    file.to_str().unwrap().to_owned(),
                    way.inline().to_vec(),
                    way.conditions().to_vec(),
                )
            })
            .collect()
    };
    let rooted = "feature = \"root\"";
    let inner = text(&[rooted, "unix", "feature = \"inner\""]);
    assert_eq!(
        told(&["inline"]),
        [("src/lib.rs".to_owned(), text(&["inline"]), inner.clone())]
    );
    assert_eq!(
        told(&["inline", "filed"]),
        [("src/inline/named.rs".to_owned(), text(&[]), inner)]
    );
    assert_eq!(told(&["inline", "plain"]).len(), 1);
    let files =
        |names: &[&str]| -> Vec<String> { told(names).into_iter().map(|way| way.0).collect() };
    assert_eq!(files(&["either"]), ["src/unix.rs", "src/either.rs"]);
    assert_eq!(
        told(&["torn"]),
        [(
            "src/torn.rs".to_owned(),
            text(&[]),
            text(&[rooted, "not(a, b)"])
        )]
    );
    assert_eq!(
        told(&["parted"]),
        [(
            "src/parted.rs".to_owned(),
            text(&[]),
            text(&[rooted, "windows"])
        )]
    );
    assert!(ways(&["behind_gate"]).is_empty());
    assert!(ways(&["both"]).is_empty());
    assert!(ways(&["absent"]).is_empty());
    assert!(ways(&["inline", "absent"]).is_empty());
    let scope = &ways(&["inline"])[0];
    assert_eq!(
        walk.scope_tests(scope, "held", false).unwrap(),
        [text(&["target_os = \"linux\""])]
    );
    assert_eq!(
        walk.scope_tests(scope, "held", true).unwrap(),
        [text(&["any()", "feature = \"never\""])]
    );
    assert!(walk.scope_tests(scope, "absent", false).unwrap().is_empty());
}

#[test]
fn the_first_way_ends_the_walk_ahead_of_a_file_that_cannot_be_read() {
    let scratch = planted("walk-first");
    let under = scratch.0.join("crate");
    let root = under.join("src/lib.rs");
    let walk = ModuleWalk::new(&under);
    let first = walk.module_walk(&root, &["twice"], true).unwrap().unwrap();
    assert_eq!(first.inline(), ["twice"]);
    let fault = walk.module_walks(&root, &["twice"], true).unwrap_err();
    assert_eq!(fault.class(), "Unreadable");
    let reason = fault.reason().to_str().unwrap();
    assert!(reason.contains("missing.rs cannot be read: "), "{reason}");
    assert_eq!(walk.module_walk(&root, &["absent"], true).unwrap(), None);
}

/// A name path, and the files of its ways or the item of its fault.
type Walk<'a> = (&'a [&'a str], Result<&'a [&'a str], &'a str>);

/// `ends` holds what the walk of `root` says of each name path of `rows`: the files of its ways,
/// or its fault.
fn ends(name: &str, root: &str, files: &[&str], rows: &[Walk<'_>]) {
    let scratch = Scratch::new(name);
    let files: Vec<_> = files.iter().map(|&file| (file, "")).collect();
    written(&scratch.0, &[&[("lib.rs", root)], &files[..]].concat());
    let top = scratch.0.canonicalize().unwrap();
    let lib = top.join("lib.rs");
    let walk = ModuleWalk::new(&top);
    for (names, wanted) in rows {
        let said = walk.module_walks(&lib, names, true).map(|ways| {
            let named = |way: &Walked| way.file().strip_prefix(&top).unwrap().to_owned();
            ways.iter().map(named).collect::<Vec<_>>()
        });
        let wanted = wanted
            .map(|files| files.iter().map(PathBuf::from).collect())
            .map_err(|item| format!("Unreadable: {}: {item}", lib.display()));
        assert_eq!(said.map_err(|fault| fault.to_string()), wanted, "{names:?}");
    }
}

/// The compiler decodes a cooked `path` value, and the walk refuses one with an escape by the
/// file, the item and the value. The file of the written spelling and the file that the compiler
/// builds both stand, so a walk that took either would give a way, and one that dropped the value
/// gives no way and no fault. The refusal stands at its own item: the first way ends a walk ahead
/// of a later item's value.
#[test]
fn a_cooked_path_value_with_an_escape_is_a_fault_that_names_the_file_the_item_and_the_value() {
    let root = r#"
#[path = "a\\b.rs"]
mod slash;
#[path = "n\x61med.rs"]
mod hex;
#[path = "n\u{61}med.rs"]
mod unicode;
#[path = "na\
    med.rs"]
mod parted;
#[path = "bl\x6fck"]
mod block {
    mod inner;
}
mod twice {}
#[path = "a\\b.rs"]
mod twice;
"#;
    let files = [
        r"a\\b.rs",
        r"a\b.rs",
        r"n\x61med.rs",
        r"n\u{61}med.rs",
        "na\\\n    med.rs",
        "named.rs",
        r"bl\x6fck/inner.rs",
        "block/inner.rs",
    ];
    let slash = r#"the `path` value "a\\b.rs" of `mod slash` holds a backslash, and the walk decodes no escape"#;
    let refused = |item: &str, value: &str| {
        slash
            .replace("slash`", &format!("{item}`"))
            .replace(r"a\\b.rs", value)
    };
    ends(
        "walk-escapes",
        root,
        &files,
        &[
            (&["slash"], Err(slash)),
            (&["hex"], Err(&refused("hex", r"n\x61med.rs"))),
            (&["unicode"], Err(&refused("unicode", r"n\u{61}med.rs"))),
            (&["parted"], Err(&refused("parted", "na\\\n    med.rs"))),
            (&["block", "inner"], Err(&refused("block", r"bl\x6fck"))),
            (&["twice"], Err(&refused("twice", r"a\\b.rs"))),
        ],
    );
    let scratch = Scratch::new("walk-escape-behind");
    written(&scratch.0, &[("lib.rs", root)]);
    let walk = ModuleWalk::new(&scratch.0);
    let first = walk.module_walk(&scratch.0.join("lib.rs"), &["twice"], true);
    assert_eq!(first.unwrap().unwrap().inline(), ["twice"]);
}

/// A build that meets the `cfg_attr` takes the file of its value, so the default file alone is no
/// answer: a walk that dropped the value would give that file and say nothing of the other.
#[test]
fn an_escaped_path_value_inside_cfg_attr_is_the_same_fault_beside_the_default_file() {
    let root = r#"
#[cfg_attr(unix, path = "a\\b.rs")]
mod either;
"#;
    let refused = r#"the `path` value "a\\b.rs" of `mod either` holds a backslash, and the walk decodes no escape"#;
    let files = [r"a\b.rs", "either.rs"];
    ends(
        "walk-escape-gated",
        root,
        &files,
        &[(&["either"], Err(refused))],
    );
}

/// A `path` redirects a module where it is an attribute that a `cfg_attr` applies, in a nested one
/// too. One that the predicate compares with a string, or that another attribute takes as data,
/// leaves the item its default file, with an escape in the string or without one: a search of the
/// attribute's whole text refuses the escaped ones and takes `other.rs` for a second file.
#[test]
fn a_path_that_a_predicate_compares_or_another_attribute_holds_names_no_file() {
    let root = r#"
#[cfg_attr(path = "a\\b.rs", allow(dead_code))]
mod compared;
#[cfg_attr(path = "other.rs", allow(dead_code))]
mod unescaped;
#[cfg_attr(unix, doc(path = "a\\b.rs"))]
mod held;
#[cfg_attr(any(unix, path = "a\\b.rs"), allow(dead_code), path = "named.rs")]
mod applied;
#[cfg_attr(unix, cfg_attr(path = "other.rs", path = "a\\b.rs"))]
mod nested;
"#;
    let files = [
        "compared.rs",
        "unescaped.rs",
        "held.rs",
        "applied.rs",
        "named.rs",
        "other.rs",
        r"a\b.rs",
        r"a\\b.rs",
    ];
    let refused = r#"the `path` value "a\\b.rs" of `mod nested` holds a backslash, and the walk decodes no escape"#;
    ends(
        "walk-predicate-path",
        root,
        &files,
        &[
            (&["compared"], Ok(&["compared.rs"])),
            (&["unescaped"], Ok(&["unescaped.rs"])),
            (&["held"], Ok(&["held.rs"])),
            (&["applied"], Ok(&["named.rs", "applied.rs"])),
            (&["nested"], Err(refused)),
        ],
    );
}

/// A `path` whose value is no plain string literal redirects its module to no file that the walk can
/// name, and the compiler refuses it where it applies. A walk that took it for no redirect would
/// claim the tests of the default file. An attribute macro under a path that opens with `path` is no
/// such attribute and leaves the default file.
#[test]
fn a_path_that_takes_no_plain_string_literal_is_a_fault_beside_the_default_file() {
    let root = r#"
#[path = "a\\b.rs"x]
mod suffixed;
#[cfg_attr(unix, path = "a\\b.rs"x)]
mod gated;
#[cfg_attr(unix, cfg_attr(unix, path = concat!("other", ".rs")))]
mod called;
#[path]
mod bare;
#[path::marker]
mod marked;
"#;
    let files = [
        "suffixed.rs",
        "gated.rs",
        "called.rs",
        "bare.rs",
        "marked.rs",
        "other.rs",
    ];
    let refused = |item: &str| {
        format!(
            "a `path` of `mod {item}` takes no plain string literal, and the walk reads no other value"
        )
    };
    ends(
        "walk-path-form",
        root,
        &files,
        &[
            (&["suffixed"], Err(&refused("suffixed"))),
            (&["gated"], Err(&refused("gated"))),
            (&["called"], Err(&refused("called"))),
            (&["bare"], Err(&refused("bare"))),
            (&["marked"], Ok(&["marked.rs"])),
        ],
    );
}

/// An edition of the compiler takes two adjacent `#` in a macro's tokens, where the catalog's reader
/// refuses the text. An attribute that can supply no module's file is not held to that reader, so its
/// module keeps its default file. One that can is, and its refusal names the file and the item.
#[test]
fn an_attribute_that_supplies_no_path_is_not_held_to_the_catalog_s_tokens() {
    let root = r#"
#[doc = stringify!(##)]
mod documented;
#[doc = stringify!(## path)]
mod worded;
#[cfg_attr(unix, doc = stringify!(##))]
mod gated;
#[cfg_attr(unix, doc = stringify!(##), path = "other.rs")]
mod applied;
"#;
    let files = [
        "documented.rs",
        "worded.rs",
        "gated.rs",
        "applied.rs",
        "other.rs",
    ];
    let refused = "an attribute of `mod applied`: a `#` stands directly before `#` or `\"`";
    ends(
        "walk-other-attribute",
        root,
        &files,
        &[
            (&["documented"], Ok(&["documented.rs"])),
            (&["worded"], Ok(&["worded.rs"])),
            (&["gated"], Ok(&["gated.rs"])),
            (&["applied"], Err(refused)),
        ],
    );
}

/// The values that the compiler reads as they are written stay read: a cooked one with no
/// backslash, and a raw one, in which a backslash is a character of the name. A refusal of every
/// value with a backslash, or of every cooked value, fails here. The attribute is the same one under
/// the raw name `r#path`: its value is the one way, and the default file beside it is none.
#[test]
fn a_path_value_that_holds_no_escape_gives_its_one_way_cooked_or_raw() {
    let root = r##"
#[path = "named.rs"]
mod cooked;
#[path = r"a\b.rs"]
mod raw;
#[path = r#"c\d.rs"#]
mod hashed;
#[r#path = r"other.rs"]
mod renamed;
"##;
    let files = ["named.rs", r"a\b.rs", r"c\d.rs", "other.rs", "renamed.rs"];
    ends(
        "walk-unescaped",
        root,
        &files,
        &[
            (&["cooked"], Ok(&["named.rs"])),
            (&["raw"], Ok(&[r"a\b.rs"])),
            (&["hashed"], Ok(&[r"c\d.rs"])),
            (&["renamed"], Ok(&["other.rs"])),
        ],
    );
}

#[test]
fn a_file_outside_the_walk_s_directory_and_an_overlong_path_are_faults() {
    let scratch = planted("walk-bounds");
    let under = scratch.0.join("crate");
    written(
        &under,
        &[
            (
                "src/escape.rs",
                "#[path = \"../../outside.rs\"]\nmod out;\n",
            ),
            ("src/chain.rs", "#[path = \"chain.rs\"]\nmod chain;\n"),
        ],
    );
    let walk = ModuleWalk::new(&under);
    let fault = walk
        .module_walks(&under.join("src/escape.rs"), &["out"], true)
        .unwrap_err();
    assert_eq!(fault.class(), "Unreadable");
    let reason = fault.reason().to_str().unwrap();
    assert!(
        reason.contains(" cannot be read: it resolves outside "),
        "{reason}"
    );
    let chain = under.join("src/chain.rs");
    let names = vec!["chain"; WALK_NAMES + 1];
    let ways = walk
        .module_walks(&chain, &names[..WALK_NAMES], true)
        .unwrap();
    assert_eq!(ways.len(), 1);
    let fault = walk.module_walks(&chain, &names, true).unwrap_err();
    assert_eq!(
        (fault.class(), fault.reason().to_str().unwrap()),
        (
            "RecursionError",
            "a module path of 129 names holds more than 128"
        )
    );
    let fault = walk
        .module_walk(&scratch.0.join("outside.rs"), &[], true)
        .unwrap_err();
    assert_eq!(fault.class(), "Unreadable");
}

#[test]
fn conditions_are_met_together_under_one_value_of_a_single_valued_key() {
    let met = |predicates: &[&str], given: &[(&str, Option<&str>)]| {
        let predicates: Vec<String> = predicates.iter().map(|&text| text.to_owned()).collect();
        cfg_met(&predicates, given)
    };
    let test = [("test", None)];
    let linux = [("target_os", Some("linux"))];
    assert!(met(&[], &[]).unwrap());
    assert!(met(&["test", "feature = \"a\"", "feature = \"b\""], &test).unwrap());
    assert!(!met(&["not(test)"], &test).unwrap());
    assert!(met(&["not(test)"], &[]).unwrap());
    assert!(!met(&["unix", "not(unix)"], &test).unwrap());
    assert!(!met(&["target_os = \"linux\"", "target_os = \"macos\""], &test).unwrap());
    assert!(
        met(
            &["any(target_os = \"linux\", target_os = \"macos\")"],
            &test
        )
        .unwrap()
    );
    assert!(!met(&["target_os = \"macos\""], &linux).unwrap());
    assert!(met(&["target_os = \"linux\""], &linux).unwrap());
    assert!(!met(&["any()"], &test).unwrap());
    let fault = met(&["test", "not(a, b)"], &test).unwrap_err();
    assert_eq!(
        (fault.class(), fault.reason().to_str().unwrap()),
        ("Unparsed", "cfg(not(a, b)) does not parse")
    );
    let names: Vec<String> = (0..=CFG_ATOMS).map(|at| format!("option_{at}")).collect();
    let most = format!("any({})", names[..CFG_ATOMS].join(", "));
    assert!(met(&[&most, "test"], &test).unwrap());
    let over = format!("any({})", names.join(", "));
    let fault = met(&[&over], &test).unwrap_err();
    assert_eq!(
        (fault.class(), fault.reason().to_str().unwrap()),
        (
            "ValueError",
            "17 options and key-value pairs stand in the conditions, more than 16"
        )
    );
}
