use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{Place, asked, listed, parse, root, target_roots, targets};
use crate::args::Parsed;
use crate::json;
use crate::paths::tests::Scratch;
use crate::text::Text;

const MANIFEST: &str = "/tree/crates/kestrike/Cargo.toml";

fn target(kind: &str, name: &str, root: &str) -> String {
    format!(r#"{{"kind": {kind}, "name": "{name}", "src_path": "{root}"}}"#)
}

fn package(manifest: &str, targets: &[String]) -> String {
    format!(
        r#"{{"name": "kestrike", "manifest_path": "{manifest}", "targets": [{}]}}"#,
        targets.join(", ")
    )
}

fn answer(packages: &[String]) -> String {
    rooted_at("/tree", packages)
}

fn rooted_at(workspace: &str, packages: &[String]) -> String {
    format!(
        r#"{{"packages": [{}], "version": 1, "workspace_root": "{workspace}"}}"#,
        packages.join(", ")
    )
}

fn read(answer: &str) -> Result<Vec<(String, String)>, String> {
    let place = Place {
        tree: PathBuf::from("/tree"),
        manifest: PathBuf::from(MANIFEST),
    };
    targets(answer.as_bytes(), &place)
        .map(|found| {
            found
                .into_iter()
                .map(|(name, root)| (name.to_string(), root.to_string()))
                .collect()
        })
        .map_err(|reason| reason.to_string())
}

#[test]
fn the_test_targets_of_the_manifest_s_package_are_read_in_the_order_of_their_names() {
    let own = package(
        MANIFEST,
        &[
            target(r#"["lib"]"#, "kestrike", "/tree/crates/kestrike/src/lib.rs"),
            target(
                r#"["test"]"#,
                "net_unit",
                "/tree/crates/kestrike/src/net_unit.rs",
            ),
            target(
                r#"["example"]"#,
                "failover_unit",
                "/tree/crates/kestrike/examples/e.rs",
            ),
            target(
                r#"["test"]"#,
                "failover_unit",
                "/tree/crates/kestrike/src/failover_unit.rs",
            ),
            target(
                r#"["test", "bench"]"#,
                "both",
                "/tree/crates/kestrike/src/both.rs",
            ),
            target(
                r#"["custom-build"]"#,
                "build-script-build",
                "/tree/crates/kestrike/build.rs",
            ),
        ],
    );
    let other = package(
        "/tree/crates/other/Cargo.toml",
        &[target(
            r#"["test"]"#,
            "elsewhere",
            "/tree/crates/other/tests/elsewhere.rs",
        )],
    );
    let found = read(&answer(&[other, own])).expect("the answer reads");
    let expected = [
        (
            "failover_unit",
            "/tree/crates/kestrike/src/failover_unit.rs",
        ),
        ("net_unit", "/tree/crates/kestrike/src/net_unit.rs"),
    ];
    assert_eq!(
        found,
        expected.map(|(name, root)| (name.to_owned(), root.to_owned()))
    );
}

#[test]
fn an_answer_of_another_form_is_refused_with_the_member_it_lacks() {
    let test = target(
        r#"["test"]"#,
        "failover_unit",
        "/tree/crates/kestrike/src/f.rs",
    );
    let own = package(MANIFEST, std::slice::from_ref(&test));
    let whole = answer(std::slice::from_ref(&own));
    assert_eq!(read(&whole).map(|found| found.len()), Ok(1));
    let rows: [(&str, String, &str); 15] = [
        (
            "no JSON",
            String::from("warning: unused"),
            "cargo's answer is no JSON with unique members: ",
        ),
        (
            "a list",
            String::from("[]"),
            "cargo's answer is no JSON object",
        ),
        (
            "a repeated member",
            whole.replace(r#""version": 1"#, r#""packages": []"#),
            "cargo's answer is no JSON with unique members: repeated member packages",
        ),
        (
            "no packages",
            String::from(r#"{"workspace_root": "/tree"}"#),
            "the top of cargo's answer holds no `packages`",
        ),
        (
            "packages that are no list",
            String::from(r#"{"packages": {}, "workspace_root": "/tree"}"#),
            "the top of cargo's answer holds a `packages` that is no list",
        ),
        (
            "a package that is no object",
            String::from(r#"{"packages": [1], "workspace_root": "/tree"}"#),
            "the top of cargo's answer holds a member of `packages` that is no object",
        ),
        (
            "a package without its manifest",
            whole.replace(r#""manifest_path""#, r#""manifest""#),
            "a package of cargo's answer holds no `manifest_path`",
        ),
        (
            "a manifest that is no string",
            whole.replace(&format!("\"{MANIFEST}\""), "7"),
            "a package of cargo's answer holds a `manifest_path` that is no string",
        ),
        (
            "no package of the manifest",
            whole.replace(MANIFEST, "/tree/Cargo.toml"),
            "cargo's answer holds 0 packages of the manifest /tree/crates/kestrike/Cargo.toml",
        ),
        (
            "two packages of the manifest",
            answer(&[own.clone(), own.clone()]),
            "cargo's answer holds 2 packages of the manifest /tree/crates/kestrike/Cargo.toml",
        ),
        (
            "a package without targets",
            whole.replace(r#""targets""#, r#""target""#),
            "the package of cargo's answer holds no `targets`",
        ),
        (
            "a target without a root",
            whole.replace(r#""src_path""#, r#""path""#),
            "a target of cargo's answer holds no `src_path`",
        ),
        (
            "a kind that is no list",
            whole.replace(r#"["test"]"#, r#""test""#),
            "a target of cargo's answer holds a `kind` that is no list",
        ),
        (
            "a kind with a member that is no string",
            whole.replace(r#"["test"]"#, r#"["test", 7]"#),
            "a target of cargo's answer holds a `kind` with a member that is no string",
        ),
        (
            "two test targets of one name",
            answer(&[package(MANIFEST, &[test.clone(), test.clone()])]),
            "cargo's answer holds two test targets named failover_unit",
        ),
    ];
    for (name, text, reason) in rows {
        let refused = read(&text).expect_err(name);
        assert!(refused.starts_with(reason), "{name}: {refused}");
    }
    let bytes = read_bytes(b"\xff").expect_err("bytes that are no UTF-8");
    assert_eq!(bytes, "cargo's answer is no UTF-8");
}

fn read_bytes(answer: &[u8]) -> Result<Vec<(Text, Text)>, Text> {
    let place = Place {
        tree: PathBuf::from("/tree"),
        manifest: PathBuf::from(MANIFEST),
    };
    targets(answer, &place)
}

#[test]
fn an_answer_whose_workspace_root_lies_outside_the_tree_is_refused() {
    let test = target(
        r#"["test"]"#,
        "failover_unit",
        "/tree/crates/kestrike/src/f.rs",
    );
    let own = [package(MANIFEST, std::slice::from_ref(&test))];
    for inside in [
        "/tree",
        "/tree/",
        "/tree/crates",
        "/tree/crates/kestrike",
        "/tree/crates/..",
        "/elsewhere/../tree/./crates",
    ] {
        let found = read(&rooted_at(inside, &own));
        assert_eq!(found.map(|found| found.len()), Ok(1), "{inside}");
    }
    for outside in [
        "/",
        "/elsewhere",
        "/treeside",
        "/tree/..",
        "/tree/crates/../../elsewhere",
        "tree",
        "",
        "/tree\\udc80",
        "/tree/\\ud800",
    ] {
        let refused = read(&rooted_at(outside, &own)).expect_err(outside);
        assert!(
            refused.starts_with("cargo's answer names the workspace root ")
                && refused.ends_with(" outside the tree"),
            "{outside}: {refused}"
        );
    }
    let shown = read(&rooted_at("/elsewhere", &own)).expect_err("a root beside the tree");
    assert_eq!(
        shown,
        "cargo's answer names the workspace root /elsewhere outside the tree"
    );
    let whole = answer(&own);
    let rows = [
        (
            "no workspace root",
            whole.replace(r#""workspace_root""#, r#""workspace""#),
            "the top of cargo's answer holds no `workspace_root`",
        ),
        (
            "a workspace root that is no string",
            whole.replace(r#""workspace_root": "/tree""#, r#""workspace_root": null"#),
            "the top of cargo's answer holds a `workspace_root` that is no string",
        ),
    ];
    for (name, text, reason) in rows {
        assert_eq!(read(&text).expect_err(name), reason, "{name}");
    }
}

fn written(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a file has a parent")).expect("the directory is made");
    fs::write(path, text).expect("the file is written");
}

/// A tree with a crate at `crates/kestrike` whose `src` holds two regular files, a link to one of
/// them, and a link to `/proc/self/environ`. The crate's `behind` link points to `src` and its
/// `deep` link to `src/a`.
fn tree(name: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(name);
    let top = fs::canonicalize(&scratch.0).expect("the scratch resolves");
    let source = top.join("crates/kestrike/src");
    written(&source.join("failover_unit.rs"), "mod a;\n");
    written(&source.join("a/unit.rs"), "");
    symlink("failover_unit.rs", source.join("linked.rs")).expect("the file's link is made");
    symlink("src", top.join("crates/kestrike/behind")).expect("the directory's link is made");
    symlink("src/a", top.join("crates/kestrike/deep")).expect("the deeper link is made");
    symlink("/proc/self/environ", source.join("outside.rs")).expect("the outer link is made");
    (scratch, top)
}

type RootRow<'a> = (&'a str, &'a str, Option<(&'a str, bool)>);

#[test]
fn a_root_is_named_relative_to_the_tree_and_a_walk_starts_at_a_regular_file_reached_by_no_link() {
    let (_scratch, top) = tree("roots-root");
    let long = format!("crates/kestrike/src/{}.rs", "a".repeat(300));
    let rows: [RootRow<'_>; 14] = [
        (
            "a regular file",
            "crates/kestrike/src/failover_unit.rs",
            Some(("crates/kestrike/src/failover_unit.rs", true)),
        ),
        (
            "a dot step and a doubled slash",
            "crates/kestrike/./src//failover_unit.rs",
            Some(("crates/kestrike/src/failover_unit.rs", true)),
        ),
        (
            "an up step inside the tree",
            "crates/kestrike/src/a/../failover_unit.rs",
            Some(("crates/kestrike/src/failover_unit.rs", true)),
        ),
        (
            "a link to a file",
            "crates/kestrike/src/linked.rs",
            Some(("crates/kestrike/src/linked.rs", false)),
        ),
        (
            "a file behind a directory's link",
            "crates/kestrike/behind/failover_unit.rs",
            Some(("crates/kestrike/behind/failover_unit.rs", false)),
        ),
        (
            "an up step behind a link whose text and whose lookup reach one file",
            "crates/kestrike/behind/../src/failover_unit.rs",
            Some(("crates/kestrike/src/failover_unit.rs", true)),
        ),
        (
            "an up step behind a link whose lookup reaches another path than its text",
            "crates/kestrike/deep/../failover_unit.rs",
            Some(("crates/kestrike/failover_unit.rs", false)),
        ),
        (
            "a link that leaves the tree",
            "crates/kestrike/src/outside.rs",
            Some(("crates/kestrike/src/outside.rs", false)),
        ),
        (
            "a directory",
            "crates/kestrike/src/a",
            Some(("crates/kestrike/src/a", false)),
        ),
        (
            "an absent file",
            "crates/kestrike/src/absent.rs",
            Some(("crates/kestrike/src/absent.rs", false)),
        ),
        (
            "a name past the file name limit",
            &long,
            Some((&long, false)),
        ),
        ("a path above the tree", "../elsewhere.rs", None),
        (
            "an up step that leaves and returns",
            "../../../../../../../../../../../../proc/self/environ",
            None,
        ),
        ("the tree itself", "crates/..", None),
    ];
    for (name, path, expected) in rows {
        let named = Text::from_os(top.join(path).as_os_str());
        let found = root(&top, &named).expect(name);
        let found = found.map(|(relative, starts)| (relative.to_string(), starts));
        let expected = expected.map(|(relative, starts)| (relative.to_owned(), starts));
        assert_eq!(found, expected, "{name}");
    }
    let elsewhere = root(&top, &Text::from("/proc/self/environ")).expect("an absolute path");
    assert_eq!(elsewhere, None, "an absolute path outside the tree");
    let relative = root(&top, &Text::from("src/failover_unit.rs")).expect_err("a relative path");
    assert_eq!(
        relative,
        "cargo's answer names the relative root src/failover_unit.rs"
    );
    let lone = Text::from_code_points([0x2f, 0xd800]).expect("a text with a lone surrogate");
    assert_eq!(root(&top, &lone), Ok(None), "a name with a lone surrogate");
}

#[test]
fn the_object_holds_each_test_target_inside_the_tree_with_its_root_and_its_start() {
    let (_scratch, top) = tree("roots-listed");
    let place = Place::of(top.as_os_str(), OsStr::new("crates/kestrike")).expect("the tree stands");
    let manifest = top.join("crates/kestrike/Cargo.toml");
    assert_eq!(
        place,
        Place {
            tree: top.clone(),
            manifest: manifest.clone()
        }
    );
    let at = |path: &str| top.join(path).display().to_string();
    let own = package(
        &manifest.display().to_string(),
        &[
            target(
                r#"["test"]"#,
                "net_unit",
                &at("crates/kestrike/src/linked.rs"),
            ),
            target(
                r#"["test"]"#,
                "failover_unit",
                &at("crates/kestrike/src/failover_unit.rs"),
            ),
            target(r#"["test"]"#, "outer", "/proc/self/environ"),
            target(r#"["lib"]"#, "kestrike", &at("crates/kestrike/src/lib.rs")),
        ],
    );
    let whole = rooted_at(&top.display().to_string(), &[own]);
    let object = listed(whole.as_bytes(), &place).expect("the answer reads");
    assert_eq!(
        json::line(&object),
        r#"{"failover_unit": ["crates/kestrike/src/failover_unit.rs", true], "net_unit": ["crates/kestrike/src/linked.rs", false]}"#
    );
}

#[test]
fn a_tree_that_is_no_directory_and_a_crate_outside_the_tree_are_refused() {
    let (_scratch, top) = tree("roots-place");
    let krate = OsStr::new("crates/kestrike");
    let through = top.join("crates/kestrike/behind/..");
    let place = Place::of(through.as_os_str(), krate).expect("a tree behind a link resolves");
    assert_eq!(place.tree, top.join("crates/kestrike"));
    let file = top.join("crates/kestrike/src/failover_unit.rs");
    for spelled in ["./crates//kestrike/.", "crates/./kestrike"] {
        let place = Place::of(top.as_os_str(), OsStr::new(spelled)).expect(spelled);
        assert_eq!(
            place.manifest,
            top.join("crates/kestrike/Cargo.toml"),
            "{spelled}"
        );
    }
    for whole in [".", ""] {
        let place = Place::of(top.as_os_str(), OsStr::new(whole)).expect("the tree as the crate");
        assert_eq!(place.manifest, top.join("Cargo.toml"), "{whole:?}");
    }
    written(&top.join("outer/Cargo.toml"), "");
    fs::create_dir(top.join("crates/linked")).expect("the crate's directory is made");
    symlink(
        "../../outer/Cargo.toml",
        top.join("crates/linked/Cargo.toml"),
    )
    .expect("the manifest's link is made");
    let inside = Place::of(top.as_os_str(), OsStr::new("crates/linked")).expect("a link inside");
    assert_eq!(inside.manifest, top.join("crates/linked/Cargo.toml"));
    symlink("/proc/self", top.join("crates/away")).expect("the outer crate's link is made");
    fs::create_dir(top.join("crates/lone")).expect("the crate's directory is made");
    symlink("/proc/self/environ", top.join("crates/lone/Cargo.toml")).expect("the link is made");
    let rows: [(&str, &Path, &str, &str); 6] = [
        ("a file", &file, "crates/kestrike", " is no directory"),
        (
            "a manifest that is a link out of the tree",
            &top,
            "crates/lone",
            "the crate's manifest crates/lone/Cargo.toml leaves the checkout through a link",
        ),
        (
            "a crate directory that is a link out of the tree",
            &top,
            "crates/away",
            "the crate's manifest crates/away/Cargo.toml leaves the checkout through a link",
        ),
        (
            "an absent tree",
            &top.join("absent"),
            "crates/kestrike",
            " cannot be resolved: No such file or directory",
        ),
        (
            "an absolute crate",
            &top,
            "/crates/kestrike",
            "the crate's manifest /crates/kestrike/Cargo.toml is absolute",
        ),
        (
            "a crate with an up step",
            &top,
            "crates/../..",
            "the crate's manifest crates/../../Cargo.toml holds a .. component",
        ),
    ];
    for (name, tree, krate, reason) in rows {
        let refused = Place::of(tree.as_os_str(), OsStr::new(krate)).expect_err(name);
        assert!(refused.to_string().ends_with(reason), "{name}: {refused}");
    }
}

fn stand_in(top: &Path, name: &str, body: &str) -> OsString {
    let path = top.join(name);
    crate::fixtures::tests::script(&path, &format!("#!/bin/sh\n{body}\n"));
    path.into_os_string()
}

const MINUTE: Duration = Duration::from_secs(60);

fn environ() -> crate::environ::Environ {
    std::env::vars_os().collect()
}

#[test]
fn cargo_starts_in_the_invoking_directory_with_the_tree_as_its_home_and_the_manifest_named() {
    let (_scratch, top) = tree("roots-asked");
    let place = Place::of(top.as_os_str(), OsStr::new("crates/kestrike")).expect("the tree stands");
    let cargo = stand_in(
        &top,
        "printing",
        r#"printf '%s\n' "$PWD" "$CARGO_HOME" "$@"; cat"#,
    );
    let printed = asked(&place, &environ(), &cargo, MINUTE).expect("the stand-in answers");
    let (here, invoking) = (
        top.display(),
        std::env::current_dir().expect("a working directory"),
    );
    assert_ne!(
        invoking, top,
        "the tree is another directory than the invoking one"
    );
    let invoking = invoking.display();
    let expected = format!(
        "{invoking}\n{here}\nmetadata\n--no-deps\n--format-version\n1\n--offline\n--manifest-path\n\
         {here}/crates/kestrike/Cargo.toml\n"
    );
    assert_eq!(String::from_utf8_lossy(&printed), expected);
}

#[test]
fn a_cargo_that_gives_no_answer_is_reported_with_its_reason() {
    let (_scratch, top) = tree("roots-unanswered");
    let place = Place::of(top.as_os_str(), OsStr::new("crates/kestrike")).expect("the tree stands");
    let noisy = "printf '\\n  error: no such manifest \\nCaused by: x\\n' >&2; echo '{}'; exit 101";
    let refused = asked(
        &place,
        &environ(),
        &stand_in(&top, "refusing", noisy),
        MINUTE,
    )
    .expect_err("an exit of 101");
    assert_eq!(
        refused,
        "cargo metadata exited 101: error: no such manifest"
    );
    let refused = asked(
        &place,
        &environ(),
        &stand_in(&top, "silent", "exit 3"),
        MINUTE,
    )
    .expect_err("an exit of 3");
    assert_eq!(refused, "cargo metadata exited 3");
    let killed = stand_in(&top, "killed", "kill -TERM $$");
    let refused = asked(&place, &environ(), &killed, MINUTE).expect_err("a signal's end");
    assert_eq!(refused, "cargo metadata exited -15");
    let absent = top.join("absent-cargo").into_os_string();
    let refused = asked(&place, &environ(), &absent, MINUTE).expect_err("no program");
    assert_eq!(
        refused,
        "cargo cannot be started: No such file or directory"
    );
    let marker = top.join("started");
    let slow = format!("echo started > '{}'; exec sleep 600", marker.display());
    let begun = std::time::Instant::now();
    let limit = Duration::from_millis(1500);
    let refused = asked(&place, &environ(), &stand_in(&top, "slow", &slow), limit)
        .expect_err("a run past the limit");
    assert_eq!(refused, "cargo ran past 1.5 seconds");
    assert!(marker.is_file(), "the stand-in started");
    assert!(
        begun.elapsed() < Duration::from_secs(120),
        "the limit ended the wait"
    );
}

#[test]
fn the_command_line_takes_a_cargo_a_tree_and_a_crate_and_refuses_another_count() {
    let words = |args: &[&str]| -> Vec<OsString> { args.iter().map(OsString::from).collect() };
    let named = ["/c", "tree", "crates/kestrike"].map(OsString::from);
    for args in [
        &["--cargo=/c", "tree", "crates/kestrike"][..],
        &["tree", "--cargo", "/c", "crates/kestrike"][..],
        &["tree", "--cargo=/c", "--", "crates/kestrike"][..],
        &["tree", "--cargo", "/c", "--", "crates/kestrike"][..],
        &["--cargo=/c", "--", "tree", "crates/kestrike"][..],
        &["tree", "crates/kestrike", "--cargo=/c", "--"][..],
        &["--cargo=/c", "tree", "crates/kestrike", "--"][..],
    ] {
        assert!(
            matches!(parse(&words(args)), Parsed::Run(found) if found == named),
            "{args:?}"
        );
    }
    let dashed = ["/c", "tree", "--x"].map(OsString::from);
    for args in [
        &["--cargo=/c", "tree", "--", "--x"][..],
        &["tree", "--cargo=/c", "--", "--x"][..],
    ] {
        assert!(
            matches!(parse(&words(args)), Parsed::Run(found) if found == dashed),
            "{args:?}"
        );
    }
    let marked = ["/c", "tree", "--"].map(OsString::from);
    for args in [
        &["--cargo=/c", "tree", "--", "--"][..],
        &["tree", "--cargo=/c", "--", "--"][..],
    ] {
        assert!(
            matches!(parse(&words(args)), Parsed::Run(found) if found == marked),
            "{args:?}: a `--` behind the first is a value"
        );
    }
    let tree_marked = ["/c", "--", "crates/kestrike"].map(OsString::from);
    let after = words(&["--cargo=/c", "--", "--", "crates/kestrike"]);
    assert!(matches!(parse(&after), Parsed::Run(found) if found == tree_marked));
    let usage =
        "usage: plant-runner roots [-h] --cargo PATH TREE CRATE\nplant-runner roots: error: ";
    for (args, message) in [
        (
            &[][..],
            "the following arguments are required: --cargo, TREE",
        ),
        (
            &["tree", "crate"][..],
            "the following arguments are required: --cargo",
        ),
        (
            &["--cargo=/c"][..],
            "the following arguments are required: TREE",
        ),
        (
            &["--cargo=/c", "tree"][..],
            "the following arguments are required: CRATE",
        ),
        (
            &["tree", "--cargo=/c", "--"][..],
            "the following arguments are required: CRATE",
        ),
        (
            &["--cargo=/c", "tree", "--"][..],
            "the following arguments are required: CRATE",
        ),
        (
            &["tree", "--cargo=/c", "--", "crate", "more"][..],
            "unrecognized arguments: more",
        ),
        (
            &["tree", "--cargo=/c", "--", "crate", "--"][..],
            "unrecognized arguments: --",
        ),
        (
            &["tree", "--", "--cargo=/c", "crate"][..],
            "the following arguments are required: --cargo",
        ),
        (
            &["--cargo=/c", "tree", "crate", "more"][..],
            "unrecognized arguments: more",
        ),
        (
            &["--cargo=/c", "tree", "--bogus"][..],
            "unrecognized arguments: --bogus",
        ),
        (
            &["--bogus", "--cargo=/c", "tree", "crate"][..],
            "unrecognized arguments: --bogus",
        ),
        (
            &["--bogus", "--cargo=/c", "tree", "crate", "-x"][..],
            "unrecognized arguments: --bogus -x",
        ),
        (
            &["--cargo", "--bogus", "tree", "crate"][..],
            "argument --cargo: expected one argument",
        ),
        (
            &["--bogus"][..],
            "the following arguments are required: --cargo, TREE",
        ),
        (
            &["--cargo=/c", "--bogus"][..],
            "the following arguments are required: TREE",
        ),
    ] {
        let Parsed::Refused { code, text } = parse(&words(args)) else {
            panic!("{args:?} is refused")
        };
        assert_eq!((code, text), (2, format!("{usage}{message}\n")), "{args:?}");
    }
    for args in [
        &["--help"][..],
        &["--help", "-x", "tree"][..],
        &["--bogus", "-h"][..],
    ] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            target_roots(&words(args), &environ(), &mut out, &mut err),
            0,
            "{args:?}"
        );
        let help = String::from_utf8(out).expect("the help is UTF-8");
        let opening = "usage: plant-runner roots [-h] --cargo PATH TREE CRATE\n\nPrint the root";
        assert!(help.starts_with(opening), "{args:?}: {help}");
        assert!(err.is_empty(), "{args:?}");
    }
    for (args, code, reason) in [
        (
            &["--cargo=/c", "/proc/self/environ", "crates"][..],
            2,
            "plant-runner roots: the tree /proc/self/environ is no directory\n",
        ),
        (
            &["--cargo=", "/proc", "crates"][..],
            1,
            "plant-runner roots: the caller names no Cargo\n",
        ),
        (
            &["--cargo=bin/cargo", "/proc", "crates"][..],
            2,
            "plant-runner roots: the Cargo bin/cargo is no absolute path\n",
        ),
    ] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            target_roots(&words(args), &environ(), &mut out, &mut err),
            code,
            "{args:?}"
        );
        assert_eq!(
            (out.as_slice(), String::from_utf8_lossy(&err).as_ref()),
            (&b""[..], reason)
        );
    }
}
