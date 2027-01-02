//! A matching `[[test]]` table takes precedence over `package.autotests`.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use toml::de::{DeTable, DeValue};

use super::{
    COMPARED, ENTRIES, Kind, Listed, MATCHES, Named, Rooting, candidates, components, declared,
    member, names_library, rooting, rooting_and_harness,
};
use crate::paths::tests::Scratch;
use crate::verify_receipts::fault::Fault;
use crate::verify_receipts::witnesses_tests::written;

const OPEN: &str = "[package]\nname = \"far\"\nedition = \"2024\"\n";
const CLOSED: &str = "[package]\nname = \"far\"\nautotests = false\n";
const FLAT: &[&str] = &["tests/probe.rs"];

fn planted(top: &Path, manifest: &str, files: &[&str]) -> Result<Rooting, Fault> {
    placed(top, manifest, files, "probe")
}

fn placed(top: &Path, manifest: &str, files: &[&str], target: &str) -> Result<Rooting, Fault> {
    written(top, &[("crates/far/Cargo.toml", manifest.as_bytes())]);
    for file in files {
        let name = format!("crates/far/{file}");
        written(top, &[(name.as_str(), b"#[test]\nfn runs() {}\n")]);
    }
    rooting(top, "far", target, Kind::Every)
}

fn asked(manifest: &str, files: &[&str], target: &str) -> Result<Rooting, Fault> {
    let scratch = Scratch::new("rooting-asked");
    placed(&scratch.0, manifest, files, target)
}

fn rooted(manifest: &str, files: &[&str]) -> Result<Rooting, Fault> {
    let scratch = Scratch::new("rooting");
    planted(&scratch.0, manifest, files)
}

fn linked(manifest: &str, files: &[&str], links: &[(&str, &str)]) -> Result<Rooting, Fault> {
    let scratch = Scratch::new("rooting-entries");
    let top = &scratch.0;
    for (name, to) in links {
        let path = top.join("crates/far").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(to, path).unwrap();
    }
    planted(top, manifest, files)
}

fn table(kind: &str, path: &str) -> String {
    format!("\n[[{kind}]]\nname = \"probe\"\npath = {path}\n")
}

fn elsewhere(path: &str) -> Rooting {
    Rooting::Elsewhere(path.to_owned())
}

fn unread(clause: &str) -> Rooting {
    Rooting::Unread(clause.to_owned())
}

/// Plants a `main` alone at each of `files` of the crate `far` under `top`: the root of a
/// binary or an example that a table of the fixture's manifest names.
fn mains(top: &Path, files: &[&str]) {
    for file in files {
        let name = format!("crates/far/{file}");
        written(top, &[(name.as_str(), b"fn main() {}\n")]);
    }
}

#[test]
fn a_target_no_table_declares_is_rooted_by_discovery_alone() {
    let metadata = "\n[package.metadata.x]\nname = \"probe\"\npath = \"src/main.rs\"\n";
    let others = "\n[[bench]]\nname = \"probe\"\npath = \"benches/probe.rs\"\n\n\
                  [[example]]\nname = \"probe\"\npath = \"src/main.rs\"\n\n\
                  [[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
    // Each package holds the files that the tables of `others` name.
    let rooted = |manifest: &str, files: &[&str]| {
        let scratch = Scratch::new("rooting");
        mains(&scratch.0, &["src/main.rs"]);
        let named: &[&str] = &["tests/other.rs", "benches/probe.rs"];
        planted(&scratch.0, manifest, &[files, named].concat())
    };
    let rows = [
        (OPEN.to_owned(), FLAT, Rooting::Tests),
        (OPEN.to_owned(), &[][..], Rooting::Unbuilt),
        (CLOSED.to_owned(), FLAT, Rooting::Unbuilt),
        (format!("{OPEN}autotests = true\n"), FLAT, Rooting::Tests),
        (format!("{OPEN}{metadata}{others}"), FLAT, Rooting::Tests),
        (format!("{CLOSED}{metadata}"), FLAT, Rooting::Unbuilt),
        (format!("{CLOSED}{others}"), FLAT, Rooting::Unbuilt),
    ];
    for (manifest, files, expected) in rows {
        assert_eq!(rooted(&manifest, files), Ok(expected), "{manifest}");
    }
    let spelled = [
        "[package] # note\nname = \"far\"\nautotests = false\n",
        "\u{feff}[ package ]\nname = \"far\"\nautotests = false\n",
        "[package]\nname = \"far\"\nautotests = false # off\n",
        "[package]\n  name=\"far\"\n  autotests=false\n",
        "package.name = \"far\"\npackage.autotests = false\n",
        "package = { name = \"far\", autotests = false }\n",
    ];
    for manifest in spelled {
        assert_eq!(rooted(manifest, FLAT), Ok(Rooting::Unbuilt), "{manifest}");
    }
}

#[test]
fn a_target_one_table_declares_is_rooted_by_that_table() {
    let nested = "tests/nested/main.rs";
    let rows = [
        (
            format!("{OPEN}\n[[test]] # note\nname = \"probe\"\npath = \"{nested}\"\n"),
            elsewhere(nested),
        ),
        (
            format!("{OPEN}\n[[ test ]]\n  name='probe'\n  path = '{nested}' # its root\n"),
            elsewhere(nested),
        ),
        (
            format!("test = [{{ name = \"probe\", path = \"{nested}\" }}]\n\n{OPEN}"),
            elsewhere(nested),
        ),
        (
            format!(
                "{CLOSED}\n# [[test]]\n[[test]] # note\npath = \"tests/probe.rs\"\nname = \"probe\"\n"
            ),
            Rooting::Tests,
        ),
        (
            format!("{CLOSED}\n[[test]]\nname = \"probe\"\n"),
            Rooting::Tests,
        ),
        (
            format!("{CLOSED}{}", table("bin", "\"tools/probe.rs\"")),
            elsewhere("tools/probe.rs"),
        ),
        (
            format!("{CLOSED}{}", table("bin", "\"tests/probe.rs\"")),
            unread(
                "roots the bin target probe at tests/probe.rs, which is a binary's root and \
                 no test target's",
            ),
        ),
        (
            format!("{OPEN}{}", table("test", "\"src/lib.rs\"")),
            Rooting::First,
        ),
        (
            format!("{OPEN}{}", table("test", "\"src/unit.rs\"")),
            Rooting::Source("src/unit.rs".to_owned()),
        ),
        (
            format!("{CLOSED}{}", table("bin", "\"./src/unit.rs\"")),
            Rooting::Source("./src/unit.rs".to_owned()),
        ),
        (
            format!("{CLOSED}{}", table("bin", "\"src/main.rs\"")),
            Rooting::Binary,
        ),
        (
            format!("{OPEN}{}", table("test", "\"./src//main.rs\"")),
            Rooting::Binary,
        ),
    ];
    let sources: &[&str] = &["tests/probe.rs", "src/lib.rs"];
    for (manifest, expected) in rows {
        assert_eq!(rooted(&manifest, sources), Ok(expected), "{manifest}");
    }
    let named = format!("{OPEN}{}", table("test", "\"./src//lib.rs\""));
    let clause = "roots probe at ./src//lib.rs, where no regular file stands";
    assert_eq!(rooted(&named, FLAT), Ok(unread(clause)));
    assert_eq!(rooted(&named, &["src/main.rs"]), Ok(unread(clause)));
}

#[test]
fn a_path_names_the_flat_root_by_its_package_relative_components() {
    let same = [
        r#""tests/probe.rs""#,
        r#""./tests/probe.rs""#,
        r#""tests//probe.rs""#,
        r#""tests/./probe.rs""#,
        r#""tests\u002Fprobe.rs""#,
        "'tests/probe.rs'",
        r#""""tests/probe.rs""""#,
    ];
    for path in same {
        let manifest = format!("{CLOSED}{}", table("test", path));
        assert_eq!(rooted(&manifest, FLAT), Ok(Rooting::Tests), "{path}");
    }
    let other = [
        "/tests/probe.rs",
        "tests/../tests/probe.rs",
        "../far/tests/probe.rs",
        "tests/probe.rs/",
        "tests/probe.rs/.",
        "tests/other.rs",
        "tests/probe/main.rs",
        "Tests/probe.rs",
        "src/deep/unit.rs",
        "src/unit",
        "",
    ];
    for path in other {
        let manifest = format!("{OPEN}{}", table("test", &format!("\"{path}\"")));
        assert_eq!(rooted(&manifest, FLAT), Ok(elsewhere(path)), "{path}");
    }
    let quoted = format!("{OPEN}{}", table("test", r#""""tests/other.rs""""#));
    assert_eq!(rooted(&quoted, FLAT), Ok(elsewhere("tests/other.rs")));
}

/// `Named::kept` uses [`COMPARED`] slice slots regardless of path length. When `count` exceeds
/// [`COMPARED`], `Named::parts()` returns `None`.
#[test]
fn a_path_s_comparison_keeps_three_components_of_a_path_of_any_length() {
    const DEEP: usize = 1 << 16;
    let deep = format!("tests/probe.rs{}", "/a".repeat(DEEP));
    let Named { kept, count } = components(&deep).expect("a relative path that names a file");
    let kept: [&str; COMPARED] = kept;
    assert_eq!(
        (COMPARED, kept, count),
        (3, ["tests", "probe.rs", "a"], DEEP + 2)
    );
    assert_eq!(components(&deep).unwrap().parts(), None);
    let short = components("./tests//probe/main.rs").unwrap();
    assert_eq!(short.parts(), Some(&["tests", "probe", "main.rs"][..]));
    let padded = format!("{}tests{}probe.rs", "./".repeat(DEEP), "/".repeat(DEEP));
    let flat = components(&padded).unwrap();
    assert_eq!(flat.parts(), Some(&["tests", "probe.rs"][..]));
    let absolute = format!("/{deep}");
    let climbing = format!("{deep}/..");
    let open = format!("{deep}/");
    let dotted = format!("{deep}/.");
    for path in [&absolute, &climbing, &open, &dotted] {
        assert_eq!(components(path), None, "{}", &path[path.len() - 8..]);
    }
    let own = |path: &str| format!("{OPEN}{}", table("test", &format!("\"{path}\"")));
    assert_eq!(rooted(&own(&padded), FLAT), Ok(Rooting::Tests));
    for path in [&deep, &absolute, &climbing, &open, &dotted] {
        assert_eq!(rooted(&own(path), FLAT), Ok(elsewhere(path)));
    }
    let other = |path: &str| format!("{OPEN}\n[[test]]\nname = \"other\"\npath = \"{path}\"\n");
    assert_eq!(rooted(&other(&padded), FLAT), Ok(Rooting::Unbuilt));
    let cut = format!(
        "roots the test target other at {} and {} more bytes, where no regular file stands",
        &deep[..256],
        deep.len() - 256
    );
    assert_eq!(rooted(&other(&deep), FLAT), Ok(unread(&cut)));
    let standing = "tests/probe/a/a/other.rs";
    assert_eq!(components(standing).unwrap().parts(), None);
    let found = rooted(&other(standing), &["tests/probe.rs", standing]);
    assert_eq!(found, Ok(Rooting::Tests));
}

#[test]
fn a_declaration_that_roots_no_reader_is_refused_beside_a_flat_file() {
    let untyped = "gives the target probe a path that is no string";
    let twice = "declares the target probe more than once: the [[test]] table probe at \
                 tests/probe.rs and the [[test]] table probe";
    let flat = table("test", "\"tests/probe.rs\"");
    let rows = [
        (table("test", "[\"tests/probe.rs\"]"), untyped.to_owned()),
        (table("test", "5"), untyped.to_owned()),
        (
            table("bin", "{ file = \"src/main.rs\" }"),
            untyped.to_owned(),
        ),
        (
            format!("{flat}{flat}"),
            format!("{twice} at tests/probe.rs"),
        ),
        (
            format!("{flat}\n[[test]]\nname = \"probe\"\n"),
            twice.to_owned(),
        ),
        (
            format!("{flat}{}", table("bin", "\"src/main.rs\"")),
            "declares the target probe more than once: the [[test]] table probe at \
             tests/probe.rs and the [[bin]] table probe at src/main.rs"
                .to_owned(),
        ),
    ];
    for (tables, clause) in rows {
        let clause = clause.as_str();
        let manifest = format!("{OPEN}{tables}");
        let found = rooted(&manifest, FLAT).unwrap();
        assert_eq!(found, unread(clause), "{manifest}");
        let words = found.refusal("far", "probe", "a cited test");
        assert_eq!(words, Some(format!("the manifest of far {clause}")));
    }
}

#[test]
fn a_manifest_that_is_no_package_s_declaration_is_a_fault() {
    let unread = [
        ("[package\n", ""),
        ("name = \"far\"\n", "the manifest holds no [package] table"),
        (
            "package = \"far\"\n",
            "the manifest holds no [package] table",
        ),
        (
            "[package]\nname = \"far\"\nautotests = \"false\"\n",
            "package.autotests is no boolean",
        ),
        (
            "test = [\"probe\"]\n\n[package]\nname = \"far\"\n",
            "test is no array of tables",
        ),
        (
            "[package]\nname = \"far\"\n\n[test]\nname = \"probe\"\n",
            "test is no array of tables",
        ),
        (
            "bin = 5\n\n[package]\nname = \"far\"\n",
            "bin is no array of tables",
        ),
        (
            "[package]\nname = \"far\"\n\n[[test]]\nname = 5\n",
            "a [[test]] table holds no name that is a string",
        ),
        (
            "[package]\nname = \"far\"\n\n[[bin]]\npath = \"src/main.rs\"\n",
            "a [[bin]] table holds no name that is a string",
        ),
    ];
    for (manifest, words) in unread {
        let fault = rooted(manifest, FLAT).unwrap_err();
        assert_eq!(fault.class(), "ValueError", "{manifest:?}: {fault}");
        let reason = fault.reason().to_str().unwrap();
        let tail = format!("crates/far/Cargo.toml: {words}");
        assert!(reason.contains(&tail), "{manifest:?}: {reason}");
    }
    let scratch = Scratch::new("rooting-names");
    written(&scratch.0, &[("crates/far/Cargo.toml", OPEN.as_bytes())]);
    for (krate, target) in [("..", "probe"), ("far", ""), ("far", "a/b")] {
        let fault = rooting(&scratch.0, krate, target, Kind::Every).unwrap_err();
        assert_eq!(fault.class(), "ValueError", "{krate} {target}");
    }
    let fault = rooting(&scratch.0, "absent", "probe", Kind::Every).unwrap_err();
    assert_eq!(fault.class(), "FileNotFoundError");
}

#[test]
fn an_inferred_root_is_the_flat_file_where_it_stands_alone() {
    let pathless = format!("{CLOSED}\n[[test]]\nname = \"probe\"\n");
    let explicit = format!("{CLOSED}{}", table("test", "\"tests/probe.rs\""));
    let nested: &[&str] = &["tests/probe/main.rs"];
    let both: &[&str] = &["tests/probe.rs", "tests/probe/main.rs"];
    let twice = unread("leaves probe to tests/probe.rs and tests/probe/main.rs, which both stand");
    let rows = [
        (OPEN, nested, elsewhere("tests/probe/main.rs")),
        (pathless.as_str(), nested, elsewhere("tests/probe/main.rs")),
        (OPEN, both, twice.clone()),
        (pathless.as_str(), both, twice),
        (pathless.as_str(), FLAT, Rooting::Tests),
        (pathless.as_str(), &[][..], Rooting::Unbuilt),
        (CLOSED, nested, Rooting::Unbuilt),
        (CLOSED, both, Rooting::Unbuilt),
        (explicit.as_str(), both, Rooting::Tests),
    ];
    for (manifest, files, expected) in rows {
        assert_eq!(
            rooted(manifest, files),
            Ok(expected),
            "{manifest} {files:?}"
        );
    }
}

#[test]
fn a_file_that_a_test_table_of_another_name_roots_gives_no_discovered_target() {
    let other = |path: &str| format!("{OPEN}\n[[test]]\nname = \"other\"\npath = \"{path}\"\n");
    let nested: &[&str] = &["tests/probe/main.rs"];
    let both: &[&str] = &["tests/probe.rs", "tests/probe/main.rs"];
    let own = "\n[[test]]\nname = \"probe\"\n";
    let binary = format!("{OPEN}\n[[bin]]\nname = \"other\"\npath = \"tests/probe.rs\"\n");
    let rows = [
        (other("tests/probe.rs"), FLAT, Rooting::Unbuilt),
        (other("./tests//probe.rs"), FLAT, Rooting::Unbuilt),
        (other("tests/probe/main.rs"), nested, Rooting::Unbuilt),
        (other("tests/probe/main.rs"), both, Rooting::Tests),
        (
            other("tests/probe.rs"),
            nested,
            elsewhere("tests/probe/main.rs"),
        ),
        (
            format!("{}{own}", other("tests/probe.rs")),
            FLAT,
            Rooting::Tests,
        ),
        (binary, FLAT, Rooting::Tests),
    ];
    for (manifest, files, expected) in rows {
        assert_eq!(rooted(&manifest, files), Ok(expected), "{manifest}");
    }
    let found = rooted(&other("tests/probe.rs"), FLAT).unwrap();
    let words = "the manifest of far builds no test target probe at tests/probe.rs";
    assert_eq!(
        found.refusal("far", "probe", "a cited test").as_deref(),
        Some(words)
    );
}

#[test]
fn discovery_takes_a_regular_flat_file_or_a_regular_main_of_a_real_directory() {
    let pathless = format!("{CLOSED}\n[[test]]\nname = \"probe\"\n");
    let explicit = format!("{CLOSED}{}", table("test", "\"tests/probe.rs\""));
    let held: &[&str] = &["tests/probe.rs", "held/main.rs"];
    let away: &[&str] = &["held/main.rs", "held/probe.rs"];
    let directory = [("tests/probe", "../held")];
    let flat = [("tests/probe.rs", "../held/probe.rs")];
    let main = [("tests/probe/main.rs", "../../held/main.rs")];
    let both: &[&str] = &["tests/probe.rs", "tests/probe/main.rs"];
    let twice = unread("leaves probe to tests/probe.rs and tests/probe/main.rs, which both stand");
    let link = |path: &str| unread(&format!("leaves probe to {path}, which is a symbolic link"));
    let rows = [
        (OPEN, held, &directory[..], Rooting::Tests),
        (pathless.as_str(), held, &directory[..], Rooting::Tests),
        (OPEN, away, &directory[..], Rooting::Unbuilt),
        (OPEN, FLAT, &[][..], Rooting::Tests),
        (OPEN, both, &[][..], twice),
        (OPEN, away, &flat[..], link("tests/probe.rs")),
        (pathless.as_str(), away, &flat[..], link("tests/probe.rs")),
        (explicit.as_str(), away, &flat[..], Rooting::Tests),
        (OPEN, away, &main[..], link("tests/probe/main.rs")),
        (
            OPEN,
            &["tests/probe.rs/main.rs"][..],
            &[][..],
            unread("leaves probe to tests/probe.rs, which is a directory"),
        ),
        (
            OPEN,
            &["tests/probe/main.rs/mod.rs"][..],
            &[][..],
            unread("leaves probe to tests/probe/main.rs, which is a directory"),
        ),
        (
            OPEN,
            &["tests/probe.rs", "tests/probe/mod.rs"][..],
            &[][..],
            Rooting::Tests,
        ),
    ];
    for (manifest, files, links, expected) in rows {
        let found = linked(manifest, files, links);
        assert_eq!(found, Ok(expected), "{manifest} {files:?} {links:?}");
    }
}

#[test]
fn a_name_that_starts_with_a_dot_is_no_discovered_target() {
    let hidden = |files: &[&str]| {
        let scratch = Scratch::new("rooting-hidden");
        written(&scratch.0, &[("crates/far/Cargo.toml", OPEN.as_bytes())]);
        for file in files {
            let name = format!("crates/far/{file}");
            written(&scratch.0, &[(name.as_str(), b"#[test]\nfn runs() {}\n")]);
        }
        rooting(&scratch.0, "far", ".probe", Kind::Every)
    };
    assert_eq!(hidden(&["tests/.probe.rs"]), Ok(Rooting::Unbuilt));
    assert_eq!(hidden(&["tests/.probe/main.rs"]), Ok(Rooting::Unbuilt));
    assert_eq!(rooted(OPEN, FLAT), Ok(Rooting::Tests));
}

#[test]
fn a_table_of_the_target_s_key_with_required_features_is_unread() {
    let featured = |kind: &str, name: &str, features: &str| {
        format!("\n[[{kind}]]\nname = \"{name}\"\nrequired-features = {features}\n")
    };
    let required = |kind: &str, name: &str| {
        unread(&format!(
            "gives the {kind} target {name} required features, which no reader evaluates"
        ))
    };
    let untyped = |kind: &str, name: &str| {
        unread(&format!(
            "gives the {kind} target {name} a required-features member that is no array"
        ))
    };
    let net = "[\"net\"]";
    let own = format!("{OPEN}{}", featured("test", "probe", net));
    let found = rooted(&own, FLAT).unwrap();
    assert_eq!(found, required("test", "probe"));
    let words = "the manifest of far gives the test target probe required features, which no \
                 reader evaluates";
    let refusal = found.refusal("far", "probe", "a cited test");
    assert_eq!(refusal.as_deref(), Some(words));
    let spelled = format!("{OPEN}{}", featured("test", "pro-be", net));
    let flat: &[&str] = &["tests/pro_be.rs"];
    assert_eq!(
        asked(&spelled, flat, "pro_be"),
        Ok(required("test", "pro-be"))
    );
    let binary = format!("{OPEN}{}", featured("bin", "pro-be", net));
    assert_eq!(
        asked(&binary, flat, "pro_be"),
        Ok(required("bin", "pro-be"))
    );
    let kit = format!(
        "[package]\nname = \"far-kit\"\n{}",
        featured("bin", "far-kit", net)
    );
    assert_eq!(library("far-kit", &kit), Ok(required("bin", "far-kit")));
    let rows = [
        (featured("test", "probe", "[5]"), required("test", "probe")),
        (
            featured("test", "probe", "\"net\""),
            untyped("test", "probe"),
        ),
        (featured("bin", "probe", "5"), untyped("bin", "probe")),
        (
            format!(
                "{}path = \"tests/probe.rs\"\n",
                featured("test", "probe", net)
            ),
            required("test", "probe"),
        ),
        (featured("test", "probe", "[]"), Rooting::Tests),
        (
            format!(
                "{}path = \"tests/probe.rs\"\n",
                featured("test", "probe", "[]")
            ),
            Rooting::Tests,
        ),
        (featured("test", "other", net), Rooting::Tests),
        (featured("bin", "other", "5"), Rooting::Tests),
        (featured("example", "probe", net), Rooting::Tests),
    ];
    // Each package holds the files that Cargo infers for the tables of the last three rows.
    let rooted = |manifest: &str, files: &[&str]| {
        let scratch = Scratch::new("rooting");
        mains(&scratch.0, &["src/bin/other.rs", "examples/probe.rs"]);
        planted(&scratch.0, manifest, &[files, &["tests/other.rs"]].concat())
    };
    for (tables, expected) in rows {
        let manifest = format!("{OPEN}{tables}");
        assert_eq!(rooted(&manifest, FLAT), Ok(expected), "{manifest}");
    }
}

#[test]
fn the_required_features_of_a_binary_whose_tests_are_off_refuse_no_target_of_its_key() {
    let binary = |name: &str, members: &str| {
        format!("{OPEN}\n[[bin]]\nname = \"{name}\"\nrequired-features = [\"net\"]\n{members}")
    };
    let required = |kind: &str, name: &str| {
        unread(&format!(
            "gives the {kind} target {name} required features, which no reader evaluates"
        ))
    };
    let both: &[&str] = &["src/lib.rs", "src/main.rs"];
    let beside: &[&str] = &["tests/probe.rs", "src/bin/probe.rs"];
    let (at, off) = ("path = \"src/main.rs\"\n", "test = false\n");
    for members in [off.to_owned(), format!("{at}{off}")] {
        let manifest = binary("far", &members);
        let found = sourced("far", &manifest, both);
        assert_eq!(found, Ok(Rooting::First), "{manifest}");
        let ungated = manifest.replace("required-features = [\"net\"]\n", "");
        assert_ne!(ungated, manifest);
        assert_eq!(sourced("far", &ungated, both), found, "{ungated}");
    }
    assert_eq!(rooted(&binary("probe", off), beside), Ok(Rooting::Tests));
    for members in ["", "test = true\n", at] {
        let manifest = binary("far", members);
        let found = sourced("far", &manifest, both);
        assert_eq!(found, Ok(required("bin", "far")), "{manifest}");
    }
    let enabled = rooted(&binary("probe", ""), beside);
    assert_eq!(enabled, Ok(required("bin", "probe")));
    let untyped = binary("far", off).replace("[\"net\"]", "5");
    let clause = "gives the bin target far a required-features member that is no array";
    assert_eq!(sourced("far", &untyped, both), Ok(unread(clause)));
    let test = binary("probe", off).replace("[[bin]]", "[[test]]");
    assert_eq!(rooted(&test, FLAT), Ok(required("test", "probe")));
}

/// `rooting` returns [`Rooting::Unread`] for automatic discovery beside a `[[test]]` table of
/// another name whose path makes [`components`] return `None` or whose `path` member has
/// another TOML type.
#[test]
fn a_path_of_another_test_table_that_is_not_comparable_refuses_discovery() {
    let other = |path: &str| format!("{OPEN}\n[[test]]\nname = \"other\"\npath = {path}\n");
    let rooted_at = |path: &str| {
        unread(&format!(
            "roots the test target other at {path}, which is no package-relative file path, \
             and leaves probe to discovery"
        ))
    };
    let scratch = Scratch::new("rooting-claim");
    let absolute = scratch.0.join("crates/far/tests/probe.rs");
    let absolute = absolute.to_str().unwrap();
    let found = planted(&scratch.0, &other(&format!("'{absolute}'")), FLAT).unwrap();
    assert_eq!(found, rooted_at(absolute));
    let words = found.refusal("far", "probe", "a cited test").unwrap();
    let tail = format!(
        "at {absolute}, which is no package-relative file path, and leaves probe to discovery"
    );
    assert!(words.starts_with("the manifest of far roots the test target other at "));
    assert!(words.ends_with(&tail), "{words}");
    let paths = [
        "/tests/probe.rs",
        "tests/../tests/probe.rs",
        "../far/tests/probe.rs",
        "tests/probe.rs/",
        "tests/probe.rs/.",
        "",
    ];
    for path in paths {
        let manifest = other(&format!("\"{path}\""));
        assert_eq!(rooted(&manifest, FLAT), Ok(rooted_at(path)), "{path}");
        assert_eq!(rooted(&manifest, &[]), Ok(rooted_at(path)), "{path}");
    }
    let untyped =
        "gives the test target other a path that is no string and leaves probe to discovery";
    for path in ["5", "[\"tests/probe.rs\"]"] {
        assert_eq!(rooted(&other(path), FLAT), Ok(unread(untyped)), "{path}");
    }
    let own = "\n[[test]]\nname = \"probe\"\n";
    let away = "\"/tests/probe.rs\"";
    let closed = format!("{CLOSED}\n[[test]]\nname = \"other\"\npath = {away}\n");
    let outside = Scratch::new("rooting-outside");
    written(
        &outside.0,
        &[("other.rs", b""), ("tool.rs", b"fn main() {}\n")],
    );
    let standing = |file: &str| format!("\"{}\"", outside.0.join(file).to_str().unwrap());
    let unrooted = |kind: &str| {
        unread(&format!(
            "roots the {kind} target other at /tests/probe.rs, where no regular file stands"
        ))
    };
    let rows = [
        (other("\"tests/other.rs\""), Rooting::Tests),
        (other("\"./tests//deep/other.rs\""), Rooting::Tests),
        (format!("{}{own}", other(away)), unrooted("test")),
        (
            format!("{}{own}", other(&standing("other.rs"))),
            Rooting::Tests,
        ),
        (closed, Rooting::Unbuilt),
        (
            format!("{OPEN}\n[[bin]]\nname = \"other\"\npath = {away}\n"),
            unrooted("bin"),
        ),
        (
            format!(
                "{OPEN}\n[[bin]]\nname = \"other\"\npath = {}\n",
                standing("tool.rs")
            ),
            Rooting::Tests,
        ),
        (
            format!("{OPEN}\n[dependencies.other]\npath = {away}\n"),
            Rooting::Tests,
        ),
    ];
    // Each package holds the files that the tables of the first two rows name.
    let rooted = |manifest: &str, files: &[&str]| {
        let named: &[&str] = &["tests/other.rs", "tests/deep/other.rs"];
        rooted(manifest, &[files, named].concat())
    };
    for (manifest, expected) in rows {
        assert_eq!(rooted(&manifest, FLAT), Ok(expected), "{manifest}");
    }
}

fn sourced(krate: &str, manifest: &str, files: &[&str]) -> Result<Rooting, Fault> {
    let scratch = Scratch::new("rooting-library");
    let name = format!("crates/{krate}/Cargo.toml");
    written(&scratch.0, &[(name.as_str(), manifest.as_bytes())]);
    for file in files {
        let name = format!("crates/{krate}/{file}");
        written(&scratch.0, &[(name.as_str(), b"#[test]\nfn runs() {}\n")]);
    }
    rooting(&scratch.0, krate, &krate.replace('-', "_"), Kind::Every)
}

fn library(krate: &str, manifest: &str) -> Result<Rooting, Fault> {
    sourced(krate, manifest, &["src/lib.rs"])
}

#[test]
fn a_library_is_rooted_at_src_lib_rs_where_it_stands_and_a_plain_package_at_its_main() {
    let main: &[&str] = &["src/main.rs"];
    assert_eq!(sourced("far", OPEN, main), Ok(Rooting::Binary));
    let kit = "[package]\nname = \"far-kit\"\nautobins = true\n";
    assert_eq!(sourced("far-kit", kit, main), Ok(Rooting::Binary));
    assert_eq!(sourced("far", OPEN, &["src/lib.rs"]), Ok(Rooting::First));
    let other = "\n[[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
    let tested = format!("{OPEN}{other}");
    let files: &[&str] = &[
        "src/main.rs",
        "src/bin/tool.rs",
        "src/helper.rs",
        "tests/other.rs",
    ];
    assert_eq!(sourced("far", &tested, files), Ok(Rooting::Binary));
    let binary = "leaves far to the binary at src/main.rs";
    let rows = [
        (
            OPEN.to_owned(),
            &[][..],
            "leaves far to src/lib.rs or src/main.rs, where no regular file stands".to_owned(),
        ),
        (
            OPEN.to_owned(),
            &["src/main.rs/mod.rs", "src/lib.rs/mod.rs"][..],
            "leaves far to src/lib.rs or src/main.rs, where no regular file stands".to_owned(),
        ),
        (
            format!("{OPEN}\n[lib]\ndoctest = false\n"),
            main,
            "roots its library at src/lib.rs, where no regular file stands".to_owned(),
        ),
        (
            format!("{OPEN}\n[lib]\npath = \"src/lib.rs\"\n"),
            &[][..],
            "roots its library at src/lib.rs, where no regular file stands".to_owned(),
        ),
        (
            format!("{OPEN}autobins = false\n"),
            main,
            format!("{binary} and turns the discovery of its binaries off"),
        ),
        (
            format!("{OPEN}\n[[bin]]\nname = \"other\"\npath = \"src/other.rs\"\n"),
            main,
            format!("{binary} beside a [[bin]] table"),
        ),
        (
            OPEN.to_owned(),
            &["src/main.rs", "src/bin/far.rs"][..],
            format!("{binary} beside src/bin/far.rs"),
        ),
    ];
    for (manifest, files, clause) in rows {
        let found = sourced("far", &manifest, files);
        assert_eq!(found, Ok(unread(&clause)), "{manifest} {files:?}");
    }
    let spelled: &[&str] = &["src/main.rs", "src/bin/far-kit/main.rs"];
    let clause = format!(
        "leaves far_kit to the binary at src/main.rs beside {}",
        spelled[1]
    );
    assert_eq!(sourced("far-kit", kit, spelled), Ok(unread(&clause)));
}

#[test]
fn a_target_is_found_under_its_key_and_rooted_by_its_one_unclaimed_candidate() {
    let spelled = |members: &str| format!("\n[[test]]\nname = \"pro-be\"\n{members}");
    let at = "path = \"tests/pro_be.rs\"\n";
    let hyphen: &[&str] = &["tests/pro-be.rs"];
    let flat: &[&str] = &["tests/pro_be.rs"];
    let two = "declares the target pro_be more than once: the";
    let rows = [
        (
            format!("{CLOSED}{}", spelled("")),
            hyphen,
            elsewhere(hyphen[0]),
        ),
        (format!("{CLOSED}{}", spelled(at)), flat, Rooting::Tests),
        (format!("{OPEN}{}", spelled(at)), flat, Rooting::Tests),
        (format!("{CLOSED}{}", spelled("")), flat, Rooting::Unbuilt),
        (OPEN.to_owned(), hyphen, elsewhere(hyphen[0])),
        (OPEN.to_owned(), flat, Rooting::Tests),
        (
            OPEN.to_owned(),
            &["tests/pro-be.rs", "tests/pro_be.rs"][..],
            unread(&format!(
                "{two} inferred test tests/pro-be.rs and the inferred test tests/pro_be.rs"
            )),
        ),
        (
            format!("{OPEN}{}", spelled("")),
            flat,
            unread(&format!(
                "{two} [[test]] table pro-be and the inferred test tests/pro_be.rs"
            )),
        ),
    ];
    for (manifest, files, expected) in rows {
        let found = asked(&manifest, files, "pro_be");
        assert_eq!(found, Ok(expected), "{manifest} {files:?}");
    }
    let other = |path: &str| format!("{OPEN}\n[[test]]\nname = \"other\"\npath = \"{path}\"\n");
    let both: &[&str] = &["tests/probe.rs", "tests/probe/main.rs"];
    let nested = elsewhere("tests/probe/main.rs");
    assert_eq!(rooted(&other("tests/probe.rs"), both), Ok(nested));
    let claimed = other("tests/probe/main.rs");
    assert_eq!(rooted(&claimed, both), Ok(Rooting::Tests));
    let twice = "leaves probe to tests/probe.rs and tests/probe/main.rs, which both stand";
    assert_eq!(rooted(&other("tests/other.rs"), both), Ok(unread(twice)));
}

#[test]
fn a_binary_of_the_key_counts_where_its_tests_are_on_and_owns_its_file_where_they_are_off() {
    let binary = |members: &str| format!("\n[[bin]]\nname = \"probe\"\n{members}");
    let tool = |path: &str| format!("\n[[bin]]\nname = \"tool\"\npath = \"{path}\"\n");
    let source: &[&str] = &["src/bin/probe.rs"];
    let beside: &[&str] = &["tests/probe.rs", "src/bin/probe.rs"];
    let two = "declares the target probe more than once: the";
    let test = "inferred test tests/probe.rs";
    let unsourced = "gives the bin target probe no path, and the reader finds no source for it";
    let outside = Scratch::new("rooting-outside");
    written(&outside.0, &[("tool.rs", b"fn main() {}\n")]);
    let standing = outside.0.join("tool.rs");
    let standing = standing.to_str().unwrap();
    let rows = [
        (
            format!("{OPEN}{}", table("bin", "\"src/probe.rs\"")),
            FLAT,
            unread(&format!(
                "{two} [[bin]] table probe at src/probe.rs and the {test}"
            )),
        ),
        (format!("{OPEN}{}", binary("")), FLAT, unread(unsourced)),
        (
            format!("{OPEN}{}", binary("")),
            beside,
            unread(&format!("{two} [[bin]] table probe and the {test}")),
        ),
        (
            OPEN.to_owned(),
            beside,
            unread(&format!(
                "{two} {test} and the inferred bin src/bin/probe.rs"
            )),
        ),
        (
            format!("{OPEN}{}", binary("test = 1\n")),
            FLAT,
            unread("gives the bin target probe a test member that is no boolean"),
        ),
        (
            format!("{OPEN}{}", tool("/src/bin/probe.rs")),
            beside,
            unread(
                "roots the bin target tool at /src/bin/probe.rs, which is no package-relative \
                 file path, and leaves probe to discovery",
            ),
        ),
        (
            format!("{CLOSED}{}", binary("")),
            &["src/bin/probe.rs", "src/bin/probe/main.rs"][..],
            unread("leaves probe to src/bin/probe.rs and src/bin/probe/main.rs, which both stand"),
        ),
        (
            format!("{CLOSED}{}", binary("")),
            source,
            elsewhere(source[0]),
        ),
        (OPEN.to_owned(), source, elsewhere(source[0])),
        (
            format!("{OPEN}{}", binary("test = false\n")),
            beside,
            Rooting::Tests,
        ),
        (
            format!("{OPEN}{}", binary("test = false\n")),
            FLAT,
            unread(unsourced),
        ),
        (
            format!("{OPEN}{}", tool("./src/bin//probe.rs")),
            beside,
            Rooting::Tests,
        ),
        (
            format!("{OPEN}{}", tool("/src/bin/probe.rs")),
            FLAT,
            unread("roots the bin target tool at /src/bin/probe.rs, where no regular file stands"),
        ),
        (format!("{OPEN}{}", tool(standing)), FLAT, Rooting::Tests),
        (format!("{OPEN}autobins = false\n"), beside, Rooting::Tests),
    ];
    for (manifest, files, expected) in rows {
        let found = rooted(&manifest, files);
        assert_eq!(found, Ok(expected), "{manifest} {files:?}");
    }
    let nested: &[&str] = &["src/bin/pro-be/main.rs"];
    assert_eq!(asked(OPEN, nested, "pro_be"), Ok(elsewhere(nested[0])));
}

#[test]
fn a_binary_whose_tests_are_off_is_set_aside_once_its_path_is_read() {
    let off = |members: &str| format!("{OPEN}\n[[bin]]\nname = \"far\"\n{members}test = false\n");
    let both: &[&str] = &["src/lib.rs", "src/main.rs"];
    let alone: &[&str] = &["src/lib.rs"];
    let features = "required-features = [\"net\"]\n";
    let untyped = unread("gives the target far a path that is no string");
    let unsourced =
        unread("gives the bin target far no path, and the reader finds no source for it");
    let refused = [
        (off(""), alone, unsourced.clone()),
        (off(features), alone, unsourced),
        (off("path = 5\n"), both, untyped.clone()),
        (off("path = [\"src/main.rs\"]\n"), both, untyped.clone()),
        (off(&format!("path = 5\n{features}")), both, untyped),
    ];
    for (manifest, files, expected) in refused {
        let found = sourced("far", &manifest, files);
        assert_eq!(found, Ok(expected), "{manifest} {files:?}");
    }
    let probe = format!("{OPEN}\n[[bin]]\nname = \"probe\"\ntest = false\n");
    let twice: &[&str] = &[
        "tests/probe.rs",
        "src/bin/probe.rs",
        "src/bin/probe/main.rs",
    ];
    let clause = "leaves probe to src/bin/probe.rs and src/bin/probe/main.rs, which both stand";
    assert_eq!(rooted(&probe, twice), Ok(unread(clause)));
    let kept = [
        off(""),
        off(features),
        off("path = \"src/main.rs\"\n"),
        off("path = \"./src//main.rs\"\n"),
    ];
    for manifest in kept {
        let found = sourced("far", &manifest, both);
        assert_eq!(found, Ok(Rooting::First), "{manifest}");
    }
    let kit = "[package]\nname = \"far-kit\"\n\n[[bin]]\nname = \"far-kit\"\ntest = false\n";
    assert_eq!(sourced("far-kit", kit, both), Ok(Rooting::First));
    let beside: &[&str] = &["tests/probe.rs", "src/bin/probe.rs"];
    assert_eq!(rooted(&probe, beside), Ok(Rooting::Tests));
}

fn listings(manifest: &str, files: &[&str], target: &str) -> (Vec<String>, Vec<Rooting>) {
    let scratch = Scratch::new("rooting-listed");
    let rooted = placed(&scratch.0, manifest, files, target);
    let package = scratch.0.join("crates/far");
    let declared = declared(manifest, target).unwrap();
    let mut listings = Vec::new();
    let mut noted = |directory: &Path| {
        let directory = directory.strip_prefix(&package).unwrap();
        listings.push(directory.to_str().unwrap().to_owned());
    };
    let mut listed = Listed::new(&package, target, &mut noted);
    let Ok(found) = candidates(&declared, &mut listed, ("far", target), Kind::Every) else {
        panic!("{manifest} {files:?}: the candidates of {target} are counted");
    };
    let found: Vec<Rooting> = found.into_iter().map(|one| one.rooting).collect();
    match found.as_slice() {
        [] => assert_eq!(rooted, Ok(Rooting::Unbuilt), "{manifest} {files:?}"),
        [one] => assert_eq!(rooted.as_ref(), Ok(one), "{manifest} {files:?}"),
        _ => assert!(matches!(rooted, Ok(Rooting::Unread(_))), "{manifest}"),
    }
    (listings, found)
}

#[test]
fn one_rooting_lists_each_directory_of_its_package_at_most_once() {
    let own = "\n[[test]]\nname = \"probe\"\n";
    let binary = "\n[[bin]]\nname = \"far\"\n";
    let both: &[&str] = &["src/lib.rs", "src/main.rs"];
    let (tests, binaries) = ("tests".to_owned(), "src/bin".to_owned());
    let rows = [
        (
            format!("{OPEN}{own}"),
            FLAT,
            "probe",
            vec![tests.clone(), binaries.clone()],
            vec![Rooting::Tests],
        ),
        (
            format!("{CLOSED}{own}{own}"),
            FLAT,
            "probe",
            vec![tests.clone(), binaries.clone()],
            vec![Rooting::Tests, Rooting::Tests],
        ),
        (
            format!("{OPEN}{binary}test = false\n"),
            both,
            "far",
            vec![binaries.clone(), tests.clone()],
            vec![Rooting::First],
        ),
        (
            OPEN.to_owned(),
            &["src/main.rs"][..],
            "far",
            vec![binaries.clone(), tests.clone()],
            vec![Rooting::Binary],
        ),
        (
            format!("{CLOSED}{}", table("test", "\"tests/probe.rs\"")),
            FLAT,
            "probe",
            vec![binaries.clone()],
            vec![Rooting::Tests],
        ),
        (
            format!("{CLOSED}autobins = false\n"),
            FLAT,
            "probe",
            Vec::new(),
            Vec::new(),
        ),
    ];
    for (manifest, files, target, listed, found) in rows {
        let expected = (listed, found);
        assert_eq!(listings(&manifest, files, target), expected, "{manifest}");
    }
}

#[test]
fn the_targets_of_this_checkout_keep_their_roots() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = |path: &str| Rooting::Source(path.to_owned());
    let rows = [
        ("source-anchors", "source_anchors", Rooting::Binary),
        ("kestrike-reconciler", "kestrike_reconciler", Rooting::First),
        ("kestrike-reconciler", "service", Rooting::Tests),
        ("kestrike-tools", "kestrike_tools", Rooting::First),
        ("kestrike-tools", "tools", Rooting::Tests),
        (
            "campaign-supervisor",
            "custody",
            elsewhere("tests/custody/main.rs"),
        ),
        (
            "campaign-supervisor",
            "sim_launch",
            elsewhere("tests/sim_launch/main.rs"),
        ),
        ("sim-host", "host", elsewhere("tests/host/main.rs")),
        ("kestrike", "kestrike", Rooting::First),
        ("kestrike", "sim_worker", source("src/worker.rs")),
        ("kestrike", "net_unit", source("src/net_unit.rs")),
        ("kestrike", "failover_unit", source("src/failover_unit.rs")),
        ("kestrike", "storage_unit", source("src/storage_unit.rs")),
        ("kestrike", "kernel_tools", Rooting::Tests),
        ("kestrike-aws", "kestrike_aws", Rooting::First),
        ("kestrike-aws", "owner_cli", Rooting::Tests),
        ("spdk-sys", "spdk_sys", Rooting::First),
        ("campaign-monitor", "campaign_monitor", Rooting::First),
        ("sim-host", "sim_host", Rooting::First),
        ("campaign-supervisor", "campaign_supervisor", Rooting::First),
        ("campaign-supervisor", "campaign", Rooting::Binary),
        ("campaign-supervisor", "hardware", Rooting::Tests),
        (
            "kestrike",
            "kestrike_bind",
            elsewhere("src/bin/kestrike-bind.rs"),
        ),
        (
            "kestrike-aws",
            "kestrike_owner",
            elsewhere("src/bin/kestrike-owner/main.rs"),
        ),
    ];
    for (krate, target, expected) in rows {
        let found = rooting(&top, krate, target, Kind::Every);
        assert_eq!(found, Ok(expected), "{krate} {target}");
    }
}

/// A package manifest names its package. A manifest whose `[package]` table holds no `name` is
/// no package Cargo takes, so it gives no target fact: beside a real `src/lib.rs`, and beside
/// a real `src/main.rs`, the rooting is the fault at that manifest that names the missing
/// member, for the library and for a target under `tests` alike, and no directory's name
/// stands in for the package's. The same files with `name = "far"` give the library, and a
/// package whose library carries its own name in its library table is valid.
#[test]
fn a_package_manifest_with_no_name_is_a_fault_and_the_same_files_with_a_name_give_the_library() {
    let missing = "crates/far/Cargo.toml: the [package] table holds no name";
    let nameless = [
        "[package]\n",
        "[package]\nedition = \"2024\"\n\n[lib]\npath = \"src/lib.rs\"\n",
        "[package]\n\n[lib]\nname = \"far\"\n",
    ];
    for manifest in nameless {
        for files in [&["src/lib.rs"][..], &["src/main.rs"][..]] {
            let fault = sourced("far", manifest, files).unwrap_err();
            assert_eq!(fault.class(), "ValueError", "{manifest:?}: {fault}");
            let reason = fault.reason().to_str().unwrap();
            assert!(reason.contains(missing), "{manifest:?}: {reason}");
        }
        let fault = rooted(manifest, FLAT).unwrap_err();
        let reason = fault.reason().to_str().unwrap();
        assert!(reason.contains(missing), "{manifest:?}: {reason}");
    }
    assert_eq!(
        library("far", "[package]\nname = \"far\"\n"),
        Ok(Rooting::First)
    );
    let own = "[package]\nname = \"near\"\n\n[lib]\nname = \"far\"\n";
    assert_eq!(library("far", own), Ok(Rooting::First));
    let typed = rooted("[package]\nname = 5\n", FLAT).unwrap_err();
    let reason = typed.reason().to_str().unwrap();
    assert!(reason.contains("crates/far/Cargo.toml: package.name is no string"));
}

#[test]
fn the_library_is_the_first_root_where_the_manifest_leaves_its_name_and_path() {
    let named = [
        OPEN.to_owned(),
        format!("{OPEN}\n[lib]\ndoctest = false\n"),
        format!("{OPEN}\n[lib]\nname = \"far\"\npath = \"./src//lib.rs\"\n"),
        "[package]\nname = \"near\"\n\n[lib]\nname = \"far\"\n".to_owned(),
    ];
    for manifest in named {
        assert_eq!(library("far", &manifest), Ok(Rooting::First), "{manifest}");
    }
    for name in ["far-kit", "far_kit"] {
        let manifest = format!("[package]\nname = \"{name}\"\n");
        assert_eq!(library("far-kit", &manifest), Ok(Rooting::First), "{name}");
    }
    let test = "\n[[test]]\nname = \"far\"\n";
    let binary = "\n[[bin]]\nname = \"far\"\npath = \"src/main.rs\"\n";
    let twice = "declares the target far more than once: its library and the";
    let refused = [
        (
            format!("{OPEN}\n[lib]\npath = \"src/actual.rs\"\n"),
            "roots its library at src/actual.rs",
        ),
        (
            format!("{OPEN}\n[lib]\npath = \"src/main.rs\"\n"),
            "roots its library at src/main.rs",
        ),
        (
            format!("{OPEN}\n[lib]\npath = [\"src/lib.rs\"]\n"),
            "gives the target far a path that is no string",
        ),
        (
            format!("{OPEN}\n[lib]\nname = \"core\"\n"),
            "names its library core",
        ),
        (
            format!("{OPEN}\n[lib]\nname = \"core\"\n{test}"),
            "names its library core",
        ),
        (
            "[package]\nname = \"near\"\n".to_owned(),
            "names its package near",
        ),
        (
            "[package]\nname = \"near\"\n\n[lib]\nname = \"core\"\n".to_owned(),
            "names its library core",
        ),
    ];
    for (manifest, clause) in refused {
        assert_eq!(library("far", &manifest), Ok(unread(clause)), "{manifest}");
    }
    let refused = [
        (
            format!("{OPEN}{test}"),
            format!("{twice} [[test]] table far"),
        ),
        (
            format!("{OPEN}{binary}"),
            format!("{twice} [[bin]] table far at src/main.rs"),
        ),
        (
            format!("{OPEN}\n[[bin]]\nname = \"far\"\n"),
            "gives the bin target far no path, and the reader finds no source for it".to_owned(),
        ),
        (
            format!("{OPEN}\n[[bin]]\nname = \"far\"\ntest = 0\n"),
            "gives the bin target far a test member that is no boolean".to_owned(),
        ),
    ];
    for (manifest, clause) in refused {
        let clause = clause.as_str();
        assert_eq!(library("far", &manifest), Ok(unread(clause)), "{manifest}");
    }
    let both: &[&str] = &["src/lib.rs", "src/main.rs"];
    let pathless = format!("{OPEN}\n[[bin]]\nname = \"far\"\n");
    let inferred = format!("{twice} inferred bin src/main.rs");
    let rows = [
        (pathless.clone(), format!("{twice} [[bin]] table far")),
        (
            format!("{pathless}test = true\n"),
            format!("{twice} [[bin]] table far"),
        ),
        (OPEN.to_owned(), inferred.clone()),
        (
            format!("{OPEN}\n[[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\n"),
            inferred,
        ),
    ];
    for (manifest, clause) in rows {
        let found = sourced("far", &manifest, both);
        assert_eq!(found, Ok(unread(&clause)), "{manifest}");
    }
    let owned = [
        format!("{pathless}test = false\n"),
        format!("{OPEN}{binary}test = false\n"),
        format!("{OPEN}\n[[bin]]\nname = \"tool\"\npath = \"./src//main.rs\"\n"),
        format!("{OPEN}autobins = false\n"),
    ];
    for manifest in owned {
        let found = sourced("far", &manifest, both);
        assert_eq!(found, Ok(Rooting::First), "{manifest}");
    }
    let disabled = format!("{pathless}test = false\n");
    let unsourced = "gives the bin target far no path, and the reader finds no source for it";
    assert_eq!(library("far", &disabled), Ok(unread(unsourced)));
    let unread = [
        ("[package]\nname = 5\n", "package.name is no string"),
        ("lib = 5\n\n[package]\nname = \"far\"\n", "lib is no table"),
        (
            "[package]\nname = \"far\"\n\n[lib]\nname = 5\n",
            "lib.name is no string",
        ),
    ];
    for (manifest, words) in unread {
        for fault in [library("far", manifest), rooted(manifest, FLAT)] {
            let fault = fault.unwrap_err();
            assert_eq!(fault.class(), "ValueError", "{manifest:?}: {fault}");
            let reason = fault.reason().to_str().unwrap();
            let tail = format!("crates/far/Cargo.toml: {words}");
            assert!(reason.contains(&tail), "{manifest:?}: {reason}");
        }
    }
    let scratch = Scratch::new("rooting-absent");
    let fault = rooting(&scratch.0, "far", "far", Kind::Every).unwrap_err();
    assert_eq!(fault.class(), "FileNotFoundError");
    assert!(names_library("far-kit", "far_kit"));
    assert!(!names_library("far-kit", "far-kit") && !names_library("far", "probe"));
}

/// Cargo builds a library's test executable under the library's key: `lib.name`, or the
/// package name by default, with `-` replaced by `_`. When a binary or integration test
/// shares the library's key, [`rooting`] returns [`Rooting::Unread`] for the duplicate target
/// regardless of the crate directory's name. When only the library matches the key and the
/// key differs from the crate directory's name, [`rooting`] returns [`Rooting::Unread`]
/// identifying the explicit `lib.name` or the default package name. When only a binary
/// matches the key, [`rooting`] returns [`Rooting::Binary`]. When only the library matches
/// and the key equals the crate directory's name, [`rooting`] returns [`Rooting::First`].
#[test]
fn a_library_counts_under_its_own_key_in_a_crate_directory_of_any_name() {
    let renamed = format!("{OPEN}\n[lib]\nname = \"probe\"\n");
    let near = "[package]\nname = \"near\"\n";
    let binary = "\n[[bin]]\nname = \"probe\"\npath = \"src/main.rs\"\n";
    let both: &[&str] = &["src/lib.rs", "src/main.rs"];
    let beside: &[&str] = &["src/lib.rs", "tests/probe.rs"];
    let twice = |target: &str, other: &str| {
        unread(&format!(
            "declares the target {target} more than once: its library and the {other}"
        ))
    };
    let shared = [
        (
            format!("{renamed}{binary}"),
            both,
            "probe",
            twice("probe", "[[bin]] table probe at src/main.rs"),
        ),
        (
            renamed.clone(),
            beside,
            "probe",
            twice("probe", "inferred test tests/probe.rs"),
        ),
        (
            near.to_owned(),
            &["src/lib.rs", "tests/near.rs"][..],
            "near",
            twice("near", "inferred test tests/near.rs"),
        ),
        (
            near.to_owned(),
            both,
            "near",
            twice("near", "inferred bin src/main.rs"),
        ),
        (
            renamed.clone(),
            &["src/lib.rs"][..],
            "probe",
            unread("names its library probe"),
        ),
        (
            format!("{OPEN}\n[lib]\nname = \"pro-be\"\n"),
            &["src/lib.rs", "tests/pro_be.rs"][..],
            "pro_be",
            twice("pro_be", "inferred test tests/pro_be.rs"),
        ),
        (
            near.to_owned(),
            &["src/lib.rs"][..],
            "near",
            unread("names its package near"),
        ),
    ];
    for (manifest, files, target, expected) in shared {
        let found = asked(&manifest, files, target);
        assert_eq!(found, Ok(expected), "{manifest} {files:?}");
    }
    let other = format!("{OPEN}\n[lib]\nname = \"core\"\n");
    let alone = [
        (format!("{OPEN}{binary}"), both, "probe", Rooting::Binary),
        (format!("{other}{binary}"), both, "probe", Rooting::Binary),
        (OPEN.to_owned(), beside, "probe", Rooting::Tests),
        (other, beside, "probe", Rooting::Tests),
        (
            near.to_owned(),
            &["src/main.rs"][..],
            "near",
            Rooting::Binary,
        ),
        (
            near.to_owned(),
            &["tests/near.rs"][..],
            "near",
            Rooting::Tests,
        ),
        (OPEN.to_owned(), &["src/lib.rs"][..], "far", Rooting::First),
    ];
    for (manifest, files, target, expected) in alone {
        let found = asked(&manifest, files, target);
        assert_eq!(found, Ok(expected), "{manifest} {files:?}");
    }
}

/// With `package.autolib = false`, Cargo requires `[lib]` to declare the library even when a
/// `[[bin]]` target shares its name. The `[lib].path` field defaults to `src/lib.rs`. Test
/// target discovery is independent of `package.autolib`.
#[test]
fn a_library_whose_discovery_is_off_is_rooted_by_a_lib_table_alone() {
    let off = "[package]\nname = \"far\"\nautolib = false\n";
    let clause = "turns the discovery of its library off and holds no [lib] table";
    let undeclared = [
        off.to_owned(),
        "package = { name = \"far\", autolib = false }\n".to_owned(),
        format!("{off}\n[[bin]]\nname = \"far\"\npath = \"src/main.rs\"\n"),
    ];
    for manifest in undeclared {
        let found = library("far", &manifest).unwrap();
        assert_eq!(found, unread(clause), "{manifest}");
        let words = found.refusal("far", "far", "a cited test");
        assert_eq!(words, Some(format!("the manifest of far {clause}")));
    }
    let declared = [
        format!("{off}\n[lib]\n"),
        format!("{off}\n[lib]\npath = \"src/lib.rs\"\n"),
        format!("{OPEN}autolib = true\n"),
    ];
    for manifest in declared {
        assert_eq!(library("far", &manifest), Ok(Rooting::First), "{manifest}");
    }
    let moved = format!("{off}\n[lib]\npath = \"src/actual.rs\"\n");
    let elsewhere = unread("roots its library at src/actual.rs");
    assert_eq!(library("far", &moved), Ok(elsewhere));
    assert_eq!(rooted(off, FLAT), Ok(Rooting::Tests));
    let untyped = "[package]\nname = \"far\"\nautolib = \"false\"\n";
    for fault in [library("far", untyped), rooted(untyped, FLAT)] {
        let fault = fault.unwrap_err();
        assert_eq!(fault.class(), "ValueError", "{fault}");
        let reason = fault.reason().to_str().unwrap();
        let tail = "crates/far/Cargo.toml: package.autolib is no boolean";
        assert!(reason.contains(tail), "{reason}");
    }
}

/// TOML ends a line at a line feed or at a carriage return with a line feed behind it. Read
/// with a lone return as a line's end, the first manifest would turn its discovery off.
#[test]
fn a_manifest_with_a_lone_carriage_return_is_refused_and_one_with_crlf_is_read() {
    let lone = "[package]\nname = \"far\" # note\rautotests = false\n";
    let fault = rooted(lone, FLAT).unwrap_err();
    assert_eq!(fault.class(), "ValueError", "{fault}");
    let reason = fault.reason().to_str().unwrap();
    let tail = "crates/far/Cargo.toml: line 2: a carriage return with no line feed behind it";
    assert!(reason.ends_with(tail), "{reason}");
    let closed = "[package]\r\nname = \"far\"\r\nautotests = false\r\n";
    assert_eq!(rooted(closed, FLAT), Ok(Rooting::Unbuilt));
    let open = "[package]\r\nname = \"far\"\r\n";
    assert_eq!(rooted(open, FLAT), Ok(Rooting::Tests));
}

fn selected(manifest: &str, files: &[&str], target: &str, kind: Kind) -> Result<Rooting, Fault> {
    harnessed(manifest, files, target, kind).map(|(rooting, _)| rooting)
}

/// What [`rooting_and_harness`] answers for `target` of the crate `far` under a command of
/// `kind`, in a checkout that holds `manifest` and a test at each of `files`.
fn harnessed(
    manifest: &str,
    files: &[&str],
    target: &str,
    kind: Kind,
) -> Result<(Rooting, bool), Fault> {
    let scratch = Scratch::new("rooting-kinds");
    written(
        &scratch.0,
        &[("crates/far/Cargo.toml", manifest.as_bytes())],
    );
    for file in files {
        let name = format!("crates/far/{file}");
        written(&scratch.0, &[(name.as_str(), b"#[test]\nfn runs() {}\n")]);
    }
    rooting_and_harness(&scratch.0, "far", target, kind)
}

/// A command of one kind builds the targets of that kind alone, so the rooting for it counts
/// no candidate of another kind. Under `--test`, a key that only a `[[bin]]` table holds is
/// no target, where a command that names no kind reads the binary's file; the integration
/// target of the key is rooted under both, and a binary beside it refuses the count across
/// kinds alone. Under `--lib`, the binary that Cargo infers beside the library refuses
/// nothing, and a crate with no library is refused with no answer from its binary.
#[test]
fn a_command_of_one_kind_is_rooted_among_the_targets_of_that_kind_alone() {
    let twice = |found: Result<Rooting, Fault>, target: &str| {
        let head = format!("declares the target {target} more than once");
        assert!(
            matches!(&found, Ok(Rooting::Unread(clause)) if clause.starts_with(&head)),
            "{found:?}"
        );
    };
    let binary = format!("{OPEN}{}", table("bin", "\"src/probe.rs\""));
    let alone = ["src/probe.rs"];
    let source = Rooting::Source("src/probe.rs".to_owned());
    assert_eq!(selected(&binary, &alone, "probe", Kind::Every), Ok(source));
    let unbuilt = Ok(Rooting::Unbuilt);
    assert_eq!(selected(&binary, &alone, "probe", Kind::Test), unbuilt);
    for kind in [Kind::Every, Kind::Test] {
        let found = selected(OPEN, FLAT, "probe", kind);
        assert_eq!(found, Ok(Rooting::Tests), "{kind:?}");
    }
    let both = ["src/probe.rs", "tests/probe.rs"];
    let found = selected(&binary, &both, "probe", Kind::Test);
    assert_eq!(found, Ok(Rooting::Tests));
    twice(selected(&binary, &both, "probe", Kind::Every), "probe");
    let beside = ["src/lib.rs", "src/main.rs"];
    let found = selected(OPEN, &beside, "far", Kind::Library);
    assert_eq!(found, Ok(Rooting::First));
    twice(selected(OPEN, &beside, "far", Kind::Every), "far");
    let found = selected(OPEN, &["src/lib.rs"], "far", Kind::Library);
    assert_eq!(found, Ok(Rooting::First));
    let main = ["src/main.rs"];
    let none = unread("roots no library at src/lib.rs");
    assert_eq!(selected(OPEN, &main, "far", Kind::Library), Ok(none));
    let found = selected(OPEN, &main, "far", Kind::Every);
    assert_eq!(found, Ok(Rooting::Binary));
}

/// A command that names no kind builds a test executable for an example or a bench whose
/// table sets `test = true`, under the table's key. Beside the integration target of that
/// key it is a second test executable of the key, so a test cited under the key has no one
/// target: the rooting names both. A `--test` command builds the integration target alone
/// and is rooted there. An example or a bench whose tests are off, as Cargo has them where
/// the table writes no `test` member, and one of another key build no test executable of
/// the key. A `test` member that is no boolean is refused with its table.
#[test]
fn an_example_or_a_bench_whose_tests_are_on_is_a_second_test_executable_of_its_key() {
    for (kind, directory) in [("example", "examples"), ("bench", "benches")] {
        let file = format!("{directory}/probe.rs");
        let files = ["tests/probe.rs", file.as_str()];
        let tabled =
            |name: &str, setting: &str| format!("{OPEN}\n[[{kind}]]\nname = \"{name}\"\n{setting}");
        let on = tabled("probe", "test = true\n");
        let clause = format!(
            "declares the target probe more than once: the [[{kind}]] table probe and the \
             inferred test tests/probe.rs"
        );
        let found = selected(&on, &files, "probe", Kind::Every);
        assert_eq!(found, Ok(unread(&clause)), "{kind}");
        let found = selected(&on, &files, "probe", Kind::Test);
        assert_eq!(found, Ok(Rooting::Tests), "{kind}");
        for setting in ["", "test = false\n"] {
            let found = selected(&tabled("probe", setting), &files, "probe", Kind::Every);
            assert_eq!(found, Ok(Rooting::Tests), "{kind} {setting:?}");
        }
        let hyphened = format!("{directory}/pro-be.rs");
        let keyed = ["tests/pro_be.rs", hyphened.as_str()];
        let found = selected(
            &tabled("pro-be", "test = true\n"),
            &keyed,
            "pro_be",
            Kind::Every,
        );
        let head = "declares the target pro_be more than once";
        assert!(
            matches!(&found, Ok(Rooting::Unread(clause)) if clause.starts_with(head)),
            "{kind}: {found:?}"
        );
        let other = format!("{directory}/other.rs");
        let apart = ["tests/probe.rs", other.as_str()];
        let found = selected(
            &tabled("other", "test = true\n"),
            &apart,
            "probe",
            Kind::Every,
        );
        assert_eq!(found, Ok(Rooting::Tests), "{kind}");
        let untyped = tabled("probe", "test = \"yes\"\n");
        let clause = format!("gives the {kind} target probe a test member that is no boolean");
        let found = selected(&untyped, &files, "probe", Kind::Every);
        assert_eq!(found, Ok(unread(&clause)), "{kind}");
    }
}

/// An example or a bench whose table sets `test = true` is the one test executable of its
/// key where no library, test or binary stands under that key. A command that names no kind
/// builds it, and no reader takes a root from an example or a bench, so the rooting refuses
/// the key with the table's name. With the table's tests off the key builds no test
/// executable, and a `--test` command counts no example and no bench.
#[test]
fn an_example_or_a_bench_whose_tests_are_on_is_refused_as_the_one_test_executable_of_its_key() {
    for (kind, directory) in [("example", "examples"), ("bench", "benches")] {
        let file = format!("{directory}/probe.rs");
        let files = [file.as_str()];
        let tabled = |setting: &str| format!("{OPEN}\n[[{kind}]]\nname = \"probe\"\n{setting}");
        let clause = format!(
            "builds the {kind} target probe with its tests on as the test executable of \
             probe, and no reader takes a root from an example or a bench"
        );
        let on = tabled("test = true\n");
        let found = selected(&on, &files, "probe", Kind::Every);
        assert_eq!(found, Ok(unread(&clause)), "{kind}");
        let found = selected(&on, &files, "probe", Kind::Test);
        assert_eq!(found, Ok(Rooting::Unbuilt), "{kind}");
        let found = selected(&tabled(""), &files, "probe", Kind::Every);
        assert_eq!(found, Ok(Rooting::Unbuilt), "{kind}");
    }
}

/// A binary runs its own harness by the `[[bin]]` table that roots it: with `harness = false`
/// Cargo builds its test executable without libtest, and with the harness on, or with no
/// `harness` member, libtest runs its `#[test]` functions. The setting is that table's
/// alone. A test target of the binary's key keeps libtest whatever the binary's table sets:
/// beside a binary whose tests are off, and under a `--test` command, which builds no
/// binary. A test target and a binary of one key that both build a test executable are two
/// targets, whatever the binary's table sets.
/// A binary that Cargo infers with no table has no setting. A `harness` of a
/// `[[bin]]` table that is no boolean is a fault that names the table, for a target of any
/// key, since Cargo builds no target of such a manifest.
#[test]
fn a_binary_runs_its_own_harness_by_the_bin_table_that_roots_it_alone() {
    let binary = |path: &str, members: &str| format!("{OPEN}{}{members}", table("bin", path));
    let probe = |members: &str| binary("\"src/probe.rs\"", members);
    let source = || Rooting::Source("src/probe.rs".to_owned());
    let alone: &[&str] = &["src/probe.rs"];
    let both: &[&str] = &["src/probe.rs", "tests/probe.rs"];
    let main: &[&str] = &["src/main.rs"];
    let rows = [
        (
            probe("harness = false\n"),
            alone,
            Kind::Every,
            source(),
            true,
        ),
        (
            probe("harness = true\n"),
            alone,
            Kind::Every,
            source(),
            false,
        ),
        (probe(""), alone, Kind::Every, source(), false),
        (
            binary("\"src/main.rs\"", "harness = false\n"),
            main,
            Kind::Every,
            Rooting::Binary,
            true,
        ),
        (
            probe("test = false\nharness = false\n"),
            both,
            Kind::Every,
            Rooting::Tests,
            false,
        ),
        (
            probe("harness = false\n"),
            both,
            Kind::Test,
            Rooting::Tests,
            false,
        ),
    ];
    for (manifest, files, kind, rooting, custom) in rows {
        let found = harnessed(&manifest, files, "probe", kind);
        assert_eq!(found, Ok((rooting, custom)), "{manifest} {kind:?}");
    }
    let found = harnessed(&probe("harness = false\n"), both, "probe", Kind::Every);
    let twice = "declares the target probe more than once: the [[bin]] table probe at \
                 src/probe.rs and the inferred test tests/probe.rs";
    assert_eq!(found, Ok((unread(twice), false)));
    let found = harnessed(OPEN, main, "far", Kind::Every);
    assert_eq!(found, Ok((Rooting::Binary, false)));
    let tool = format!("{OPEN}\n[[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\nharness = 0\n");
    for (manifest, files, name) in [
        (probe("harness = \"off\"\n"), alone, "probe"),
        (probe("test = false\nharness = []\n"), both, "probe"),
        (tool, FLAT, "tool"),
    ] {
        let fault = harnessed(&manifest, files, "probe", Kind::Every).unwrap_err();
        assert_eq!(fault.class(), "ValueError", "{fault}");
        let reason = fault.reason().to_str().unwrap();
        let tail = format!(
            "crates/far/Cargo.toml: the [[bin]] table {name} holds a harness that is no boolean"
        );
        assert!(reason.ends_with(&tail), "{reason}");
    }
}

/// A `[[test]]` table with `test = false` is no candidate for a command that names no kind,
/// which builds no test executable for it, and still owns its file: the flat file is no
/// inferred target beside the table, and a tested binary of the key then roots the target
/// alone. A `--test` command builds the target it names, so the table roots the target for
/// that command at the flat file and at a file directly in `src`. The table with its tests
/// on, or with no `test` member, roots the target for both commands, and a `test` member
/// that is no boolean is refused for both, as it is for a binary.
#[test]
fn a_test_table_whose_tests_are_off_roots_its_target_for_a_test_command_alone() {
    let test = |members: &str| format!("{OPEN}\n[[test]]\nname = \"probe\"\n{members}");
    let off = test("test = false\n");
    let unbuilt = Ok(Rooting::Unbuilt);
    assert_eq!(selected(&off, FLAT, "probe", Kind::Every), unbuilt);
    let found = selected(&off, FLAT, "probe", Kind::Test);
    assert_eq!(found, Ok(Rooting::Tests));
    let moved = test("path = \"src/probe.rs\"\ntest = false\n");
    let alone = ["src/probe.rs"];
    assert_eq!(selected(&moved, &alone, "probe", Kind::Every), unbuilt);
    let source = || Rooting::Source("src/probe.rs".to_owned());
    let found = selected(&moved, &alone, "probe", Kind::Test);
    assert_eq!(found, Ok(source()));
    let untyped = unread("gives the test target probe a test member that is no boolean");
    for kind in [Kind::Every, Kind::Test] {
        for on in ["", "test = true\n"] {
            let found = selected(&test(on), FLAT, "probe", kind);
            assert_eq!(found, Ok(Rooting::Tests), "{on:?} {kind:?}");
        }
        let found = selected(&test("test = 0\n"), FLAT, "probe", kind);
        assert_eq!(found, Ok(untyped.clone()), "{kind:?}");
    }
    let beside = format!("{off}{}", table("bin", "\"src/probe.rs\""));
    let both = ["src/probe.rs", "tests/probe.rs"];
    let found = selected(&beside, &both, "probe", Kind::Every);
    assert_eq!(found, Ok(source()));
}

/// A target runs its own harness by the table that roots it for the asked kind, whatever
/// kind of table that is: the `[lib]` table for the library, under a command of no kind and
/// under `--lib`, and a `[[test]]` table for its test target, under a command of no kind and
/// under `--test`. With the harness on, with no `harness` member or with no table, libtest
/// runs the target. A table that does not root the target sets nothing for it: a `[[test]]`
/// table with `test = false` and `harness = false` leaves the binary or the library of its
/// key a libtest target for a command of no kind, and roots the target, with its own
/// setting, for the `--test` command that names it; and the library's setting is no setting
/// of a test target of its key. A `harness` of the `[lib]` table that is no boolean is the
/// fault of a `[[bin]]` table's, with `[lib]` named; a `[[test]]` table's is the refusal of
/// the test tables' reader, in that reader's words, behind every fault of the manifest's
/// other tables.
#[test]
fn a_target_runs_its_own_harness_by_the_table_that_roots_it_whatever_its_kind() {
    let library: &[&str] = &["src/lib.rs"];
    let lib = |members: &str| format!("{OPEN}\n[lib]\n{members}");
    for kind in [Kind::Every, Kind::Library] {
        let found = harnessed(&lib("harness = false\n"), library, "far", kind);
        assert_eq!(found, Ok((Rooting::First, true)), "{kind:?}");
        for libtest in [lib("harness = true\n"), lib(""), OPEN.to_owned()] {
            let found = harnessed(&libtest, library, "far", kind);
            assert_eq!(found, Ok((Rooting::First, false)), "{libtest} {kind:?}");
        }
    }
    let test = |members: &str| format!("{OPEN}\n[[test]]\nname = \"probe\"\n{members}");
    for kind in [Kind::Every, Kind::Test] {
        let found = harnessed(&test("harness = false\n"), FLAT, "probe", kind);
        assert_eq!(found, Ok((Rooting::Tests, true)), "{kind:?}");
        for libtest in [test("harness = true\n"), test(""), OPEN.to_owned()] {
            let found = harnessed(&libtest, FLAT, "probe", kind);
            assert_eq!(found, Ok((Rooting::Tests, false)), "{libtest} {kind:?}");
        }
    }

    let aside = |name: &str| {
        let members = "path = \"src/unit.rs\"\ntest = false\nharness = false\n";
        format!("{OPEN}\n[[test]]\nname = \"{name}\"\n{members}")
    };
    let source = |file: &str| Rooting::Source(format!("src/{file}"));
    let beside = format!("{}{}", aside("probe"), table("bin", "\"src/probe.rs\""));
    let files: &[&str] = &["src/probe.rs", "src/unit.rs"];
    let found = harnessed(&beside, files, "probe", Kind::Every);
    assert_eq!(found, Ok((source("probe.rs"), false)));
    let found = harnessed(&beside, files, "probe", Kind::Test);
    assert_eq!(found, Ok((source("unit.rs"), true)));
    let files: &[&str] = &["src/lib.rs", "src/unit.rs"];
    for kind in [Kind::Every, Kind::Library] {
        let found = harnessed(&aside("far"), files, "far", kind);
        assert_eq!(found, Ok((Rooting::First, false)), "{kind:?}");
    }
    let found = harnessed(&aside("far"), files, "far", Kind::Test);
    assert_eq!(found, Ok((source("unit.rs"), true)));
    let own = format!(
        "{}\n[lib]\nharness = false\n",
        aside("far").replace("harness", "doc")
    );
    let found = harnessed(&own, files, "far", Kind::Every);
    assert_eq!(found, Ok((Rooting::First, true)));
    let found = harnessed(&own, files, "far", Kind::Test);
    assert_eq!(found, Ok((source("unit.rs"), false)));

    let tail = |shown: &str| {
        format!("crates/far/Cargo.toml: the {shown} holds a harness that is no boolean")
    };
    for (target, files) in [("far", library), ("probe", FLAT)] {
        let fault = harnessed(&lib("harness = \"false\"\n"), files, target, Kind::Every);
        let fault = fault.unwrap_err();
        assert_eq!(fault.class(), "ValueError", "{fault}");
        let reason = fault.reason().to_str().unwrap();
        assert!(reason.ends_with(&tail("[lib] table")), "{reason}");
        assert!(!reason.starts_with("unreadable input "), "{reason}");
    }
    let untyped = test("harness = \"off\"\n");
    for (target, files) in [("probe", FLAT), ("far", library)] {
        let fault = harnessed(&untyped, files, target, Kind::Every).unwrap_err();
        assert_eq!(fault.class(), "Refusal", "{fault}");
        let reason = fault.reason().to_str().unwrap();
        assert!(reason.starts_with("unreadable input "), "{reason}");
        assert!(reason.ends_with(&tail("[[test]] table probe")), "{reason}");
    }
    let first = format!("{untyped}\n[[bin]]\nname = \"tool\"\nharness = 0\n");
    let fault = harnessed(&first, FLAT, "probe", Kind::Every).unwrap_err();
    assert_eq!(fault.class(), "ValueError", "{fault}");
    let reason = fault.reason().to_str().unwrap();
    assert!(reason.ends_with(&tail("[[bin]] table tool")), "{reason}");
}

/// A library whose `[lib]` table sets `test = false` is no candidate for a command that
/// names no kind, which builds no test executable for it, with its harness on or off, and a
/// `--lib` command builds the library it names whatever the member says, with the table's
/// own harness setting. With its tests on, or with no `test` member, the library roots its
/// target for both commands. Beside a library whose tests are off, a `[[test]]` or a
/// `[[bin]]` table of the library's key roots the target alone for a command of no kind, by
/// its own harness setting and never the library's, where the two are refused as two targets
/// while the library's tests are on; a table whose own tests are off leaves the key with no
/// target. A `test` member of `[lib]` that is no boolean is a fault that names the table,
/// for every target of the crate and every kind.
#[test]
fn a_library_whose_tests_are_off_roots_its_target_for_a_lib_command_alone() {
    let library: &[&str] = &["src/lib.rs"];
    let lib = |members: &str| format!("{OPEN}\n[lib]\n{members}");
    for (harness, custom) in [("", false), ("harness = false\n", true)] {
        let off = lib(&format!("test = false\n{harness}"));
        let found = harnessed(&off, library, "far", Kind::Every);
        assert_eq!(found, Ok((Rooting::Unbuilt, false)), "{harness:?}");
        let found = harnessed(&off, library, "far", Kind::Library);
        assert_eq!(found, Ok((Rooting::First, custom)), "{harness:?}");
        for kind in [Kind::Every, Kind::Library] {
            for on in ["test = true\n", ""] {
                let found = harnessed(&lib(&format!("{on}{harness}")), library, "far", kind);
                let rooted = Ok((Rooting::First, custom));
                assert_eq!(found, rooted, "{on:?} {harness:?} {kind:?}");
            }
        }
    }

    let files: &[&str] = &["src/lib.rs", "src/unit.rs"];
    let source = || Rooting::Source("src/unit.rs".to_owned());
    for kind in ["test", "bin"] {
        let beside = |library: &str, members: &str| {
            let table = format!("[[{kind}]]\nname = \"far\"\npath = \"src/unit.rs\"\n{members}");
            format!("{}\n{table}", lib(library))
        };
        let every = |library: &str, members: &str| {
            harnessed(&beside(library, members), files, "far", Kind::Every)
        };
        assert_eq!(every("test = false\n", ""), Ok((source(), false)), "{kind}");
        let custom = "test = false\nharness = false\n";
        assert_eq!(every(custom, ""), Ok((source(), false)), "{kind}");
        let own = every("test = false\n", "harness = false\n");
        assert_eq!(own, Ok((source(), true)), "{kind}");
        let neither = every("test = false\n", "test = false\n");
        assert_eq!(neither, Ok((Rooting::Unbuilt, false)), "{kind}");
        let found = harnessed(&beside(custom, ""), files, "far", Kind::Library);
        assert_eq!(found, Ok((Rooting::First, true)), "{kind}");
        let twice = every("", "");
        let counted = matches!(&twice, Ok((Rooting::Unread(clause), false))
            if clause.starts_with("declares the target far more than once"));
        assert!(counted, "{kind} {twice:?}");
    }

    let tail = "crates/far/Cargo.toml: the [lib] table holds a test member that is no boolean";
    for (target, files) in [("far", library), ("probe", FLAT)] {
        for kind in [Kind::Every, Kind::Library, Kind::Test] {
            let untyped = lib("test = \"false\"\n");
            let fault = harnessed(&untyped, files, target, kind).unwrap_err();
            assert_eq!(fault.class(), "ValueError", "{fault}");
            let reason = fault.reason().to_str().unwrap();
            assert!(reason.ends_with(tail), "{target} {kind:?} {reason}");
        }
    }
}

/// Under the 2015 edition, which a manifest that writes no `edition` has, a written `test`
/// or `bin` member turns the discovery of further files of that kind off where `[package]`
/// omits `autotests` or `autobins`. A `[[test]]` or `[[bin]]` table of another name, as an
/// empty array, then leaves a target that an inferred file alone would root unbuilt, under
/// the key of a library whose tests are off as under a key no library bears, and a plain
/// package beside a written `bin` member has no binary at `src/main.rs`. The member written
/// `true`, an edition of 2018 or later and a member of the other kind keep the discovery
/// on. An `edition` that the workspace gives is read as the 2015 edition.
#[test]
fn the_2015_edition_infers_no_file_of_a_kind_beside_a_written_member_of_that_kind() {
    let bare = "[package]\nname = \"far\"\n";
    let tested = "\n[[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
    let binary = "\n[[bin]]\nname = \"other\"\npath = \"src/other.rs\"\n";
    let kinds = [
        (
            "test",
            "autotests",
            tested,
            binary,
            "tests/far.rs",
            Rooting::Tests,
        ),
        (
            "bin",
            "autobins",
            binary,
            tested,
            "src/main.rs",
            Rooting::Binary,
        ),
    ];
    for (kind, member, table, unlike, inferred, root) in kinds {
        let files: &[&str] = &["src/lib.rs", inferred, "tests/other.rs"];
        let of = |head: &str, package: &str, tables: &str| {
            let manifest = format!("{head}{bare}{package}\n[lib]\ntest = false\n{tables}");
            let scratch = Scratch::new("rooting-asked");
            mains(&scratch.0, &["src/other.rs"]);
            placed(&scratch.0, &manifest, files, "far")
        };
        let empty = format!("{kind} = []\n\n");
        let off = [
            ("", "", table),
            ("", "edition = \"2015\"\n", table),
            ("", "edition.workspace = true\n", table),
            (empty.as_str(), "", ""),
        ];
        for (head, package, tables) in off {
            let found = of(head, package, tables);
            let shown = format!("{kind} {head:?} {package:?} {tables:?}");
            assert_eq!(found, Ok(Rooting::Unbuilt), "{shown}");
        }
        let written = format!("{member} = true\n");
        let on = [
            ("", "", ""),
            ("", "", unlike),
            ("", written.as_str(), table),
            ("", "edition = \"2018\"\n", table),
            ("", "edition = \"2021\"\n", table),
            ("", "edition = \"2024\"\n", table),
            (empty.as_str(), "edition = \"2021\"\n", ""),
        ];
        for (head, package, tables) in on {
            let found = of(head, package, tables);
            let shown = format!("{kind} {head:?} {package:?} {tables:?}");
            assert_eq!(found, Ok(root.clone()), "{shown}");
        }
    }

    let dated = format!("{bare}edition = \"2015\"\n{tested}");
    let unbuilt = [
        format!("{bare}{tested}"),
        dated,
        format!("test = []\n\n{bare}"),
    ];
    for manifest in unbuilt {
        assert_eq!(rooted(&manifest, FLAT), Ok(Rooting::Unbuilt), "{manifest}");
    }
    let beside = format!("{bare}{binary}");
    let rooted = |manifest: &str, files: &[&str]| {
        let scratch = Scratch::new("rooting");
        mains(&scratch.0, &["src/other.rs"]);
        planted(&scratch.0, manifest, files)
    };
    assert_eq!(rooted(&beside, FLAT), Ok(Rooting::Tests));
    assert_eq!(rooted(bare, FLAT), Ok(Rooting::Tests));

    let main: &[&str] = &["src/main.rs", "tests/other.rs"];
    let off = "leaves far to the binary at src/main.rs and turns the discovery of its binaries off";
    let plain = [
        format!("{bare}{binary}"),
        format!("{bare}edition = \"2015\"\n{binary}"),
        format!("bin = []\n\n{bare}"),
    ];
    for manifest in plain {
        let found = sourced("far", &manifest, main);
        assert_eq!(found, Ok(unread(off)), "{manifest}");
    }
    let later = format!("bin = []\n\n{bare}edition = \"2021\"\n");
    assert_eq!(sourced("far", &later, main), Ok(Rooting::Binary));
    let unlike = format!("{bare}{tested}");
    assert_eq!(sourced("far", &unlike, main), Ok(Rooting::Binary));
}

/// Cargo 1.99.0 stops on a written target table that it finds no one source for, and a
/// build that stops compiles no target of the package, so a root that a reader would take
/// is refused with the table and the places read, for a command of every kind and whatever
/// the table's `test`, `harness` or `required-features` member says. A `[[test]]`,
/// `[[bin]]`, `[[example]]` or `[[bench]]` table with no `path` has its source at the flat
/// place of its name or at the nested one, and a binary of the package's name also at
/// `src/main.rs`: the root stands where exactly one of them holds a regular file, and is
/// refused where none does and where two do. A written `path` is the table's one place: the
/// root is refused where it names no regular file, a directory or a link to nothing among
/// them, and stands behind a link to a regular file. Under the 2015 edition the same
/// places are read and no further one. A `test` or `bin` table of the target's own key
/// whose tests are on is rooted by its own path, a table of that key whose tests are off is
/// read as every other table, and a refusal that stands without this rule keeps its words.
#[test]
fn a_written_table_cargo_finds_no_file_for_refuses_each_root_a_reader_would_take() {
    let package = |tables: &str| format!("{OPEN}\n{tables}");
    let library: &[&str] = &["src/lib.rs"];
    let commands = [
        (Kind::Every, "probe", FLAT, Rooting::Tests),
        (Kind::Test, "probe", FLAT, Rooting::Tests),
        (Kind::Library, "far", library, Rooting::First),
    ];
    let kinds = [
        ("test", "tests"),
        ("bin", "src/bin"),
        ("example", "examples"),
        ("bench", "benches"),
    ];
    let members = [
        "",
        "test = false\n",
        "test = true\n",
        "harness = false\n",
        "required-features = [\"net\"]\n",
    ];
    for (kind, directory) in kinds {
        let flat = format!("{directory}/other.rs");
        let nested = format!("{directory}/other/main.rs");
        let absent = unread(&format!(
            "gives the {kind} target other no path, where no regular file stands at {flat} or \
             {nested}"
        ));
        let twice = unread(&format!(
            "gives the {kind} target other no path, where a regular file stands at both {flat} \
             and {nested}"
        ));
        let gone = format!("{directory}/gone.rs");
        let unrooted = unread(&format!(
            "roots the {kind} target other at {gone}, where no regular file stands"
        ));
        for members in members {
            let bare = package(&format!("[[{kind}]]\nname = \"other\"\n{members}"));
            let pathed = package(&format!(
                "[[{kind}]]\nname = \"other\"\npath = \"{gone}\"\n{members}"
            ));
            let shown = format!("{kind} {members:?}");
            for (command, target, files, root) in &commands {
                let found = selected(&bare, files, target, *command);
                assert_eq!(found, Ok(absent.clone()), "{shown} {command:?}");
                let found = selected(&pathed, files, target, *command);
                assert_eq!(found, Ok(unrooted.clone()), "{shown} {command:?}");
                for place in [&flat, &nested, &gone] {
                    let files = [files[0], place.as_str()];
                    let manifest = if *place == gone { &pathed } else { &bare };
                    let found = selected(manifest, &files, target, *command);
                    assert_eq!(found, Ok(root.clone()), "{shown} {command:?} {place}");
                }
                let both = [files[0], flat.as_str(), nested.as_str()];
                let found = selected(&bare, &both, target, *command);
                assert_eq!(found, Ok(twice.clone()), "{shown} {command:?}");
            }
        }
        let at = format!("{directory}/gone");
        let inside = format!("{at}/part.rs");
        let directed = package(&format!("[[{kind}]]\nname = \"other\"\npath = \"{at}\"\n"));
        let words = format!("roots the {kind} target other at {at}, where no regular file stands");
        let found = asked(&directed, &["tests/probe.rs", inside.as_str()], "probe");
        assert_eq!(found, Ok(unread(&words)), "{kind} directory");
        let found = asked(&directed, &["tests/probe.rs", at.as_str()], "probe");
        assert_eq!(found, Ok(Rooting::Tests), "{kind} file");

        let dated = format!("[package]\nname = \"far\"\n\n[[{kind}]]\nname = \"other\"\n");
        assert_eq!(asked(&dated, library, "far"), Ok(absent), "{kind} 2015");
        let found = asked(&dated, &["src/lib.rs", flat.as_str()], "far");
        assert_eq!(found, Ok(Rooting::First), "{kind} 2015");
    }

    let named = package("[[bin]]\nname = \"far\"\n");
    let places = "src/main.rs or src/bin/far.rs or src/bin/far/main.rs";
    let absent = unread(&format!(
        "gives the bin target far no path, where no regular file stands at {places}"
    ));
    assert_eq!(rooted(&named, FLAT), Ok(absent));
    let found = rooted(&named, &["tests/probe.rs", "src/main.rs"]);
    assert_eq!(found, Ok(Rooting::Tests));
    let found = rooted(&named, &["tests/probe.rs", "src/main.rs", "src/bin/far.rs"]);
    let twice = "gives the bin target far no path, where a regular file stands at both \
                 src/main.rs and src/bin/far.rs";
    assert_eq!(found, Ok(unread(twice)));

    let pathed = package("[[test]]\nname = \"other\"\npath = \"tests/gone.rs\"\n");
    let found = linked(&pathed, FLAT, &[("tests/gone.rs", "probe.rs")]);
    assert_eq!(found, Ok(Rooting::Tests));
    let found = linked(&pathed, FLAT, &[("tests/gone.rs", "nowhere.rs")]);
    let words = "roots the test target other at tests/gone.rs, where no regular file stands";
    assert_eq!(found, Ok(unread(words)));

    let own = package("[[test]]\nname = \"probe\"\npath = \"tests/probe.rs\"\n");
    assert_eq!(rooted(&own, &[]), Ok(Rooting::Tests));
    let aside = package("[[test]]\nname = \"far\"\ntest = false\n");
    let words = "gives the test target far no path, where no regular file stands at \
                 tests/far.rs or tests/far/main.rs";
    assert_eq!(asked(&aside, library, "far"), Ok(unread(words)));
    let closed = format!("{CLOSED}\n[[test]]\nname = \"other\"\n");
    assert_eq!(rooted(&closed, FLAT), Ok(Rooting::Unbuilt));
}

/// A place that names no entry holds no regular file, so the root a reader would take is
/// refused in the table's words and the judgment ends with no fault: a `path` whose name
/// the system takes for too long, one behind a component that is a regular file, and one
/// whose links loop. The clause shows a place of 256 characters whole, and of a longer one
/// its first 256 characters with the count of the bytes it leaves out.
#[test]
fn a_place_the_system_cannot_look_up_holds_no_regular_file_and_is_shown_within_a_bound() {
    let other = |path: &str| format!("{OPEN}\n[[test]]\nname = \"other\"\npath = \"{path}\"\n");
    let unrooted = |shown: &str| {
        unread(&format!(
            "roots the test target other at {shown}, where no regular file stands"
        ))
    };
    let long = format!("tests/{}.rs", "a".repeat(4096));
    let cut = format!("{} and {} more bytes", &long[..256], long.len() - 256);
    assert_eq!(rooted(&other(&long), FLAT), Ok(unrooted(&cut)));
    let wide = "\u{e9}".repeat(300);
    let cut = format!("{} and 88 more bytes", "\u{e9}".repeat(256));
    assert_eq!(rooted(&other(&wide), FLAT), Ok(unrooted(&cut)));
    let whole = format!("tests/{}.rs", "a".repeat(247));
    assert_eq!(whole.len(), 256);
    assert_eq!(rooted(&other(&whole), FLAT), Ok(unrooted(&whole)));
    let below = "tests/probe.rs/part.rs";
    assert_eq!(rooted(&other(below), FLAT), Ok(unrooted(below)));
    let looped = linked(
        &other("tests/loop.rs"),
        FLAT,
        &[("tests/loop.rs", "loop.rs")],
    );
    assert_eq!(looped, Ok(unrooted("tests/loop.rs")));
}

/// The packages below `crates` of `top`, where the rooting takes each crate it is asked for, that
/// stand outside the premise of the strict read of a control's text: a package of the edition 2021
/// or a later one, in each target that states an edition of its own as well, whose library is not
/// named `core` and which no dependency's name gives that name. An edition that a manifest
/// inherits is the workspace's, and a manifest that states none is of 2015. A dependency's name is
/// its key in one of the three tables, of the package or of a target of it.
fn outside_the_premise(top: &Path) -> Vec<String> {
    fn within<'a, 'i>(value: Option<&'a DeValue<'i>>, key: &str) -> Option<&'a DeValue<'i>> {
        match value {
            Some(DeValue::Table(table)) => member(table, key),
            _ => None,
        }
    }
    let read = |path: &Path| fs::read_to_string(path).unwrap();
    let whole = read(&top.join("Cargo.toml"));
    let whole = DeTable::parse(&whole).unwrap();
    let shared = within(member(whole.get_ref(), "workspace"), "package");
    let mut held = Vec::new();
    for entry in fs::read_dir(top.join("crates")).unwrap() {
        let package = entry.unwrap().path();
        let name = package.file_name().unwrap().to_str().unwrap().to_owned();
        let text = read(&package.join("Cargo.toml"));
        let manifest = DeTable::parse(&text).unwrap();
        let manifest = manifest.get_ref();
        let edition = match within(member(manifest, "package"), "edition") {
            Some(DeValue::Table(_)) => within(shared, "edition"),
            stated => stated,
        };
        let late = |edition: Option<&DeValue<'_>>| matches!(edition, Some(DeValue::String(year)) if ["2021", "2024"].contains(&&**year));
        if !late(edition) {
            held.push(format!("{name}: the edition {edition:?}"));
        }
        let library = within(member(manifest, "lib"), "name");
        let library = library.or_else(|| within(member(manifest, "package"), "name"));
        if matches!(library, Some(DeValue::String(library)) if &**library == "core") {
            held.push(format!("{name}: a library `core`"));
        }
        for kind in ["lib", "bin", "test", "example", "bench"] {
            let targets = match member(manifest, kind) {
                Some(DeValue::Array(targets)) => targets.iter().map(|one| one.get_ref()).collect(),
                target => Vec::from_iter(target),
            };
            let own = targets
                .into_iter()
                .map(|target| within(Some(target), "edition"));
            if own.into_iter().any(|own| own.is_some() && !late(own)) {
                held.push(format!("{name}: an earlier edition of a [{kind}]"));
            }
        }
        let mut parts = vec![manifest];
        if let Some(DeValue::Table(targets)) = member(manifest, "target") {
            parts.extend(
                targets
                    .values()
                    .filter_map(|target| match target.get_ref() {
                        DeValue::Table(target) => Some(target),
                        _ => None,
                    }),
            );
        }
        for part in parts {
            for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if within(member(part, kind), "core").is_some() {
                    held.push(format!("{name}: a dependency `core` of [{kind}]"));
                }
            }
        }
    }
    held.sort();
    held
}

/// The strict read of a control's text checks no manifest: an earlier edition reads `cr"` as a
/// name and a plain string and `::core` as a module of the root, and a dependency or the package's
/// own library with the name `core` takes `::core`. This case holds that no package of the checkout
/// that the tools were built from is such a one. It holds nothing for another checkout that an
/// admission judges.
#[test]
fn each_package_of_the_checkout_is_one_that_the_strict_read_of_a_control_s_text_reads() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert_eq!(outside_the_premise(&checkout), [""; 0]);
    let scratch = Scratch::new("rooting-premise");
    let named = |name: &str, rest: &str| format!("[package]\nname = \"{name}\"\n{rest}");
    let manifests = [
        ("absent", ""),
        ("early", "edition = \"2018\"\n"),
        ("inherits", "edition.workspace = true\n"),
        (
            "late",
            "edition = \"2021\"\n[dependencies]\ncore-foundation = \"1\"\n",
        ),
        (
            "renamed",
            "edition = \"2024\"\n[dev-dependencies]\ncore = { package = \"far\", path = \"../far\" }\n",
        ),
        (
            "target",
            "edition = \"2024\"\n[target.'cfg(unix)'.dependencies.core]\npath = \"../far\"\n",
        ),
        ("titled", "edition = \"2024\"\n[lib]\nname = \"core\"\n"),
        (
            "within",
            "edition = \"2024\"\n[[test]]\nname = \"a\"\n[[test]]\nname = \"b\"\nedition = \"2018\"\n",
        ),
    ];
    let workspace =
        "[workspace]\nmembers = [\"crates/*\"]\n[workspace.package]\nedition = \"2018\"\n";
    written(&scratch.0, &[("Cargo.toml", workspace.as_bytes())]);
    for (name, rest) in manifests {
        let path = format!("crates/{name}/Cargo.toml");
        written(&scratch.0, &[(path.as_str(), named(name, rest).as_bytes())]);
    }
    let held = outside_the_premise(&scratch.0);
    let shown: Vec<&str> = held
        .iter()
        .map(|line| line.split(':').next().unwrap())
        .collect();
    assert_eq!(
        shown,
        [
            "absent", "early", "inherits", "renamed", "target", "titled", "within"
        ],
        "{held:?}"
    );
}

/// The class and the reason of the fault of `found`, or the rooting it gives in the place
/// of one.
fn faulted(found: &Result<Rooting, Fault>) -> Result<(&str, &str), &Rooting> {
    match found {
        Ok(rooting) => Err(rooting),
        Err(fault) => Ok((fault.class(), fault.reason().to_str().unwrap())),
    }
}

/// Cargo refuses a package whose name is empty, so a manifest that writes `name = ""` is a
/// fault ahead of every target fact: of a library that names itself, of a written table
/// and of a discovery member of the wrong type, whose own fault stands behind it. A
/// neighbour that names itself reads beside it.
#[test]
fn a_package_with_an_empty_name_is_a_fault_ahead_of_every_target_fact() {
    let empty = "crates/far/Cargo.toml: the [package] table holds an empty name";
    let nameless = [
        "[package]\nname = \"\"\n",
        "[package]\nname = \"\"\n\n[lib]\nname = \"far\"\n",
        "[package]\nname = \"\"\n\n[[test]]\nname = \"probe\"\npath = \"tests/probe.rs\"\n",
        "[package]\nname = \"\"\nautotests = \"false\"\n",
    ];
    for manifest in nameless {
        for (files, target) in [(&["src/lib.rs"][..], "far"), (FLAT, "probe")] {
            let found = asked(manifest, files, target);
            let told = faulted(&found).map(|(class, reason)| (class, reason.contains(empty)));
            assert_eq!(told, Ok(("ValueError", true)), "{manifest:?} {target}");
        }
    }
    let scratch = Scratch::new("rooting-neighbours");
    let near = "[package]\nname = \"near\"\n";
    written(&scratch.0, &[("crates/near/Cargo.toml", near.as_bytes())]);
    written(&scratch.0, &[("crates/near/src/lib.rs", b"")]);
    let found = placed(&scratch.0, nameless[0], &["src/lib.rs"], "far");
    assert_eq!(faulted(&found).map(|(class, _)| class), Ok("ValueError"));
    let found = rooting(&scratch.0, "near", "near", Kind::Every);
    assert_eq!(found, Ok(Rooting::First));
}

/// An `edition` that Cargo takes for no package is a fault of the manifest, with no table
/// written as with one: a text outside the editions of the reader's list, and a value that
/// is neither a text nor the table that inherits the workspace's. An edition of the list,
/// an absent one and an inherited one are read.
#[test]
fn an_edition_that_cargo_takes_for_no_package_is_a_fault_of_the_manifest() {
    let bare = "[package]\nname = \"far\"\n";
    let unknown = "crates/far/Cargo.toml: package.edition names no edition the reader takes";
    let untyped = "crates/far/Cargo.toml: package.edition is neither a string nor inherited \
                   from the workspace";
    let refused = [
        ("edition = \"2027\"\n", unknown),
        ("edition = \"\"\n", unknown),
        ("edition = \"2021 \"\n", unknown),
        ("edition = 2021\n", untyped),
        ("edition = true\n", untyped),
        ("edition = [\"2021\"]\n", untyped),
        ("edition = { workspace = false }\n", untyped),
        ("edition = { version = \"2021\" }\n", untyped),
    ];
    let table = "\n[[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
    for (edition, words) in refused {
        for tables in ["", table] {
            let manifest = format!("{bare}{edition}{tables}");
            let found = rooted(&manifest, &["tests/probe.rs", "tests/other.rs"]);
            let told = faulted(&found).map(|(class, reason)| (class, reason.contains(words)));
            assert_eq!(told, Ok(("ValueError", true)), "{manifest:?}");
        }
    }
    let read = [
        "",
        "edition = \"2015\"\n",
        "edition = \"2018\"\n",
        "edition = \"2021\"\n",
        "edition = \"2024\"\n",
        "edition.workspace = true\n",
        "edition = { workspace = true }\n",
    ];
    for edition in read {
        let manifest = format!("{bare}{edition}");
        assert_eq!(rooted(&manifest, FLAT), Ok(Rooting::Tests), "{manifest:?}");
    }
}

/// The command of a lane's entry names its package, `-p <crate>`, and Cargo selects the
/// package of that name, whatever directory holds it. Two packages whose directories and
/// names are swapped so give a `--test` command of one directory's name the test target
/// of the other directory, and the rooting of the directory's own manifest is refused
/// unless that manifest names the command's package. A command that names no package
/// builds each package's targets and is rooted as before, and a library that its `[lib]`
/// table names keeps the rule of that table.
#[test]
fn a_test_target_of_a_lane_s_command_is_rooted_in_the_package_the_command_names() {
    let scratch = Scratch::new("rooting-swapped");
    let top = &scratch.0;
    for (directory, name) in [("left", "right"), ("right", "left"), ("own", "own")] {
        let manifest = format!("[package]\nname = \"{name}\"\nedition = \"2024\"\n");
        let path = format!("crates/{directory}/Cargo.toml");
        written(top, &[(path.as_str(), manifest.as_bytes())]);
        let path = format!("crates/{directory}/tests/probe.rs");
        written(top, &[(path.as_str(), b"#[test]\nfn runs() {}\n")]);
    }
    let swapped = |directory: &str, name: &str| {
        unread(&format!(
            "names its package {name}, which a command on the package {directory} does not \
             build"
        ))
    };
    let found = rooting(top, "left", "probe", Kind::Test);
    assert_eq!(found, Ok(swapped("left", "right")));
    let found = rooting(top, "right", "probe", Kind::Test);
    assert_eq!(found, Ok(swapped("right", "left")));
    assert_eq!(rooting(top, "own", "probe", Kind::Test), Ok(Rooting::Tests));
    for directory in ["left", "right", "own"] {
        let found = rooting(top, directory, "probe", Kind::Every);
        assert_eq!(found, Ok(Rooting::Tests), "{directory}");
    }
    let titled = "[package]\nname = \"near\"\n\n[lib]\nname = \"far\"\n";
    let found = selected(titled, &["src/lib.rs"], "far", Kind::Library);
    assert_eq!(found, Ok(Rooting::First));
}

/// A lookup of the library alone compares no path of a test: a `--lib` command builds the
/// library whatever file another `[[test]]` table names, so the library is rooted beside
/// such a table whose path is a string that no discovery can compare, an absolute path
/// or one that climbs, to a file that stands. The refusal stays where the comparison is
/// needed, for a `--test` command and for a command that names no kind, and the library
/// stays refused beside a table that Cargo takes no manifest with: a `path` of another
/// type, and a path with no regular file behind it.
#[test]
fn a_library_alone_is_rooted_beside_another_table_s_path_that_is_not_compared() {
    let outside = Scratch::new("rooting-outside");
    written(&outside.0, &[("other.rs", b"")]);
    let absolute = format!("'{}'", outside.0.join("other.rs").to_str().unwrap());
    let other = |path: &str| format!("{OPEN}\n[[test]]\nname = \"other\"\npath = {path}\n");
    let files: &[&str] = &["src/lib.rs", "tests/other.rs"];
    let uncompared = |found: Result<Rooting, Fault>| {
        let tail = "which is no package-relative file path, and leaves far to discovery";
        matches!(&found, Ok(Rooting::Unread(clause)) if clause.ends_with(tail))
    };
    for path in [absolute.as_str(), "\"../far/tests/other.rs\""] {
        let manifest = other(path);
        let found = selected(&manifest, files, "far", Kind::Library);
        assert_eq!(found, Ok(Rooting::First), "{path}");
        for kind in [Kind::Every, Kind::Test] {
            let found = selected(&manifest, files, "far", kind);
            assert!(uncompared(found.clone()), "{path} {kind:?}: {found:?}");
        }
    }
    let untyped = "gives the test target other a path that is no string and leaves far to \
                   discovery";
    let found = selected(&other("5"), files, "far", Kind::Library);
    assert_eq!(found, Ok(unread(untyped)));
    let absent = "roots the test target other at /tests/other.rs, where no regular file stands";
    let found = selected(&other("\"/tests/other.rs\""), files, "far", Kind::Library);
    assert_eq!(found, Ok(unread(absent)));
}

/// A `[[bin]]` table whose path is the flat test file of its key builds a binary from
/// that file and no test target, so its refusal names the binary's table by its kind
/// and states the path once.
#[test]
fn a_binary_s_table_at_the_flat_test_file_is_refused_by_its_kind() {
    let manifest = format!("{CLOSED}{}", table("bin", "\"tests/probe.rs\""));
    let found = rooted(&manifest, FLAT).unwrap();
    let words = found.refusal("far", "probe", "a cited test");
    let named = "the manifest of far roots the bin target probe at tests/probe.rs, which is \
                 a binary's root and no test target's";
    assert_eq!(words.as_deref(), Some(named));
    let spelled = format!("{CLOSED}{}", table("bin", "\"./tests//probe.rs\""));
    let found = rooted(&spelled, FLAT).unwrap();
    let words = found.refusal("far", "probe", "a cited test").unwrap();
    assert_eq!(words.matches("tests//probe.rs").count(), 1, "{words}");
    assert!(words.contains("the bin target probe"), "{words}");
    // A test's table at that file roots the target, and a binary's at another file is
    // read where it stands.
    let test = format!("{CLOSED}{}", table("test", "\"tests/probe.rs\""));
    assert_eq!(rooted(&test, FLAT), Ok(Rooting::Tests));
    let binary = format!("{CLOSED}{}", table("bin", "\"tools/probe.rs\""));
    assert_eq!(
        rooted(&binary, &["tools/probe.rs"]),
        Ok(elsewhere("tools/probe.rs"))
    );
}

/// The manifest and each file that discovery infers are held to the checkout: a
/// `Cargo.toml` that is a link out of the checkout, and a `tests` directory that is one,
/// are refused with the path, and the same links to a manifest and a directory inside
/// the checkout are read.
#[test]
fn a_manifest_or_a_discovery_directory_linked_out_of_the_checkout_is_refused() {
    let outside = Scratch::new("rooting-outside");
    let source = b"#[test]\nfn runs() {}\n";
    written(
        &outside.0,
        &[("Cargo.toml", OPEN.as_bytes()), ("tests/probe.rs", source)],
    );
    let refused = |found: &Result<Rooting, Fault>, path: &str| {
        let told = faulted(found).map(|(_, reason)| {
            reason.contains(path) && reason.contains("the file resolves outside the checkout")
        });
        assert_eq!(told, Ok(true), "{path}: {found:?}");
    };
    let manifest = Scratch::new("rooting-linked");
    let package = manifest.0.join("crates/far");
    written(&manifest.0, &[("crates/far/tests/probe.rs", source)]);
    symlink(outside.0.join("Cargo.toml"), package.join("Cargo.toml")).unwrap();
    for kind in [Kind::Every, Kind::Test] {
        let found = rooting(&manifest.0, "far", "probe", kind);
        refused(&found, "crates/far/Cargo.toml");
    }
    let directory = Scratch::new("rooting-linked");
    let package = directory.0.join("crates/far");
    written(&directory.0, &[("crates/far/Cargo.toml", OPEN.as_bytes())]);
    symlink(outside.0.join("tests"), package.join("tests")).unwrap();
    for kind in [Kind::Every, Kind::Test] {
        let found = rooting(&directory.0, "far", "probe", kind);
        refused(&found, "crates/far/tests/probe.rs");
    }
    let inside = Scratch::new("rooting-linked");
    let package = inside.0.join("crates/far");
    written(
        &inside.0,
        &[
            ("shared/Cargo.toml", OPEN.as_bytes()),
            ("shared/tests/probe.rs", source),
        ],
    );
    fs::create_dir_all(&package).unwrap();
    symlink("../../shared/Cargo.toml", package.join("Cargo.toml")).unwrap();
    symlink("../../shared/tests", package.join("tests")).unwrap();
    for kind in [Kind::Every, Kind::Test] {
        let found = rooting(&inside.0, "far", "probe", kind);
        assert_eq!(found, Ok(Rooting::Tests), "{kind:?}");
    }
}

/// One discovery directory is listed within two budgets: [`ENTRIES`] entries, and
/// [`MATCHES`] roots of the key. A directory at either budget reads as one below it, and
/// one entry or one match more is a fault that names the directory.
#[test]
fn a_discovery_directory_is_listed_within_an_entry_budget_and_a_match_budget() {
    let scratch = Scratch::new("rooting-budget");
    let top = &scratch.0;
    written(top, &[("crates/far/Cargo.toml", OPEN.as_bytes())]);
    let tests = top.join("crates/far/tests");
    written(top, &[("crates/far/tests/probe.rs", b"")]);
    for at in 1..ENTRIES {
        fs::write(tests.join(format!("note-{at}.txt")), b"").unwrap();
    }
    assert_eq!(
        rooting(top, "far", "probe", Kind::Every),
        Ok(Rooting::Tests)
    );
    fs::write(tests.join("one-more.txt"), b"").unwrap();
    let over = |found: &Result<Rooting, Fault>, words: &str| {
        let told = faulted(found)
            .map(|(_, reason)| reason.contains("crates/far/tests'") && reason.contains(words));
        assert_eq!(told, Ok(true), "{found:?}");
    };
    let found = rooting(top, "far", "probe", Kind::Every);
    over(&found, &format!("holds more than {ENTRIES} entries"));

    // The spellings of one key of four separators: sixteen files, and a directory.
    let colliding = Scratch::new("rooting-budget");
    let top = &colliding.0;
    written(top, &[("crates/far/Cargo.toml", OPEN.as_bytes())]);
    let tests = top.join("crates/far/tests");
    fs::create_dir_all(&tests).unwrap();
    for spelling in 0..MATCHES {
        let separator = |at: usize| if spelling >> at & 1 == 0 { '_' } else { '-' };
        let name: String = ["a", "b", "c", "d", "e"]
            .iter()
            .enumerate()
            .map(|(at, part)| match at {
                0 => (*part).to_owned(),
                _ => format!("{}{part}", separator(at - 1)),
            })
            .collect();
        fs::write(tests.join(format!("{name}.rs")), b"").unwrap();
    }
    let found = rooting(top, "far", "a_b_c_d_e", Kind::Every);
    let counted = "declares the target a_b_c_d_e more than once";
    let twice = matches!(&found, Ok(Rooting::Unread(clause)) if clause.starts_with(counted));
    assert!(twice, "{found:?}");
    written(top, &[("crates/far/tests/a_b_c_d_e/main.rs", b"")]);
    let found = rooting(top, "far", "a_b_c_d_e", Kind::Every);
    over(
        &found,
        &format!("holds more than {MATCHES} roots of the key a_b_c_d_e"),
    );
}

/// The rooting parses a manifest on a thread with a stack of its own, so the depth of a
/// manifest's tables is no depth of its caller's stack. A manifest of 80 nested inline
/// tables, each under a key of 80 parts, holds a tree of some 6,400 tables, whose parse
/// and drop on a stack of 256 KiB would end the process: through `rooting` on a thread of
/// that stack it is read, and the target beside it is rooted.
#[test]
fn a_deep_manifest_is_read_through_the_rooting_on_a_small_stack() {
    use crate::paths::tests::{SMALL_STACK, on_stack};

    let key = ["k"; 80].join(".");
    let mut nested = "1".to_owned();
    for _ in 0..80 {
        nested = format!("{{ {key} = {nested} }}");
    }
    let manifest = format!("at = {nested}\n\n{OPEN}");
    let scratch = Scratch::new("rooting-deep");
    let top = scratch.0.clone();
    on_stack(SMALL_STACK, move || {
        assert_eq!(planted(&top, &manifest, FLAT), Ok(Rooting::Tests));
    });
}
