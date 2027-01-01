use std::collections::BTreeMap;
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::process::{Command, Stdio};

use super::{
    Proved, check_config, check_inventory, check_kani_config, check_listed, check_manifests,
    check_surface_in,
};
use crate::environ::{Environ, give, set};
use crate::genmc::refusal::{Code, Error};
use crate::json::{Integer, Value, parse};
use crate::kani::{Declaration, Harness};
use crate::paths::tests::Scratch;
use crate::text::Text;

const PACKAGE: &str = "[package]\nname = \"x\"\n";
const PROOF: &str = concat!("kani", "::", "proof");

fn proved(lead: &str) -> String {
    format!("{lead}#[{PROOF}]\nfn holds() {{}}\n")
}
const DEPENDS: &str = "\n[dependencies]\nspdk-sys = { path = \"../spdk-sys\" }\n";

struct Top(Scratch);

impl std::ops::Deref for Top {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0.0
    }
}

fn scratch() -> Top {
    Top(Scratch::new("kani-surface-tests"))
}

fn isolated() -> Environ {
    let mut environ: Environ = std::env::vars_os()
        .filter(|(name, _)| !name.as_bytes().starts_with(b"GIT_"))
        .collect();
    set(&mut environ, "GIT_CONFIG_NOSYSTEM", "1".into());
    set(&mut environ, "GIT_CONFIG_GLOBAL", "/dev/null".into());
    environ
}

fn put(top: &Path, name: impl AsRef<Path>, bytes: &[u8]) {
    let path = top.join(name);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().expect("a file has a parent"))
        .expect("the parent directories are made");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut file| file.write_all(bytes))
        .expect("the file is written");
}

fn git(top: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    command.arg("-C").arg(top).args(args).env_clear();
    give(&mut command, &isolated());
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("git starts");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn manifests(workspace: &str) -> Top {
    packaged(workspace, PACKAGE)
}

fn packaged(workspace: &str, package: &str) -> Top {
    let top = scratch();
    put(&top, "Cargo.toml", workspace.as_bytes());
    let package = format!("{package}{DEPENDS}");
    put(&top, "crates/kestrike/Cargo.toml", package.as_bytes());
    put(&top, "crates/spdk-sys/Cargo.toml", PACKAGE.as_bytes());
    top
}

fn checkout(files: &[(&str, &str)]) -> Top {
    checkout_of(PACKAGE, files)
}

fn checkout_of(package: &str, files: &[(&str, &str)]) -> Top {
    let top = packaged(PACKAGE, package);
    for (name, text) in files {
        put(&top, name, text.as_bytes());
    }
    git(&top, &["init", "-q"]);
    git(&top, &["add", "-A"]);
    top
}

fn declared(sources: &[&str], harnesses: &[&str]) -> Declaration {
    let one = Harness {
        covers: Integer::from(1u64),
        unreachable: Integer::from(0u64),
        checks: None,
    };
    Declaration {
        declared: Value::Null,
        kani: "0.68.0".to_owned(),
        package: Some(Value::String(Text::from("kestrike"))),
        cbmc: Vec::new(),
        sources: sources.iter().map(|&name| Text::from(name)).collect(),
        harnesses: harnesses
            .iter()
            .map(|&name| (name.to_owned(), one.clone()))
            .collect(),
        profiles: BTreeMap::new(),
        budgets: BTreeMap::new(),
        weights: BTreeMap::new(),
        gaps: Vec::new(),
        closures: BTreeMap::new(),
        trusts: BTreeMap::new(),
    }
}

#[track_caller]
fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Refusal(refusal)) if refusal.code() == Code::ToolFailure => {
            refusal.reason().to_owned()
        }
        other => panic!("a tool failure, not {other:?}"),
    }
}
#[test]
fn a_manifest_line_that_names_kani_refuses_outside_a_comment_and_without_cfg_kani() {
    let refusal = refused(check_manifests(&manifests(
        "[package]\nname = \"x\"\n\n  description = \"KaNi tools\" # kani\n",
    )));
    assert_eq!(
        refusal,
        "Cargo.toml:4 configures Kani: 'description = \"KaNi tools\"'"
    );
    let allowed = "[package]\nname = \"x\" # kani\n[target.'cfg(kani)'.dependencies]\n";
    assert!(check_manifests(&manifests(allowed)).is_ok());
    let top = manifests(PACKAGE);
    std::fs::write(
        top.join("crates/spdk-sys/Cargo.toml"),
        "[package]\r\nname = \"kani\"\r\n",
    )
    .expect("the manifest is rewritten");
    assert_eq!(
        refused(check_manifests(&top)),
        "Cargo.toml:2 configures Kani: 'name = \"kani\"'"
    );
    assert_eq!(
        refused(check_manifests(&manifests("a = 1\u{2028}kani = 2\n"))),
        "Cargo.toml:2 configures Kani: 'kani = 2'"
    );
}

#[test]
fn each_kani_table_refuses_a_manifest_whose_key_spells_kani_by_escapes() {
    for (manifest, table) in [
        (
            "[workspace.metadata.\"\\u006bani\"]\nflags = 1\n",
            "workspace.metadata.kani",
        ),
        (
            "[package]\nname = \"x\"\nmetadata.\"\\u006Bani\".flags = 1\n",
            "package.metadata.kani",
        ),
        ("[[\"\\u006bani\"]]\n", "kani"),
    ] {
        assert_eq!(
            refused(check_manifests(&manifests(manifest))),
            format!("Cargo.toml configures Kani in {table}")
        );
    }
    let other = "[package.metadata.\"\\u006bano\"]\n[workspace.metadata]\nx = 1\n";
    assert!(check_manifests(&manifests(other)).is_ok());
}

#[test]
fn a_dependency_named_kani_by_key_or_package_refuses_in_each_dependency_table() {
    let renamed = |scope: &str| {
        format!(
            "Cargo.toml configures Kani in {scope}: a dependency whose name or package starts \
             with kani gives a crate a name the source rule reads as another crate"
        )
    };
    for (manifest, scope) in [
        (
            "[dependencies]\nk = { package = \"\\u004bANI\" }\n",
            "dependencies.k",
        ),
        (
            "[workspace.dev_dependencies]\n\"\\u212Aani-x\" = \"1\"\n",
            "workspace.dev_dependencies.\u{212A}ani-x",
        ),
        (
            "[target.'cfg(unix)'.build-dependencies]\nk = { package = \"\\u006bani_x\" }\n",
            "target.cfg(unix).build-dependencies.k",
        ),
        (
            "[patch.crates-io]\n\"\\u004bani\" = { path = \"x\" }\n",
            "patch.crates-io.Kani",
        ),
    ] {
        assert_eq!(
            refused(check_manifests(&manifests(manifest))),
            renamed(scope)
        );
    }
    let first = "[dependencies]\nz = { package = \"\\u006bani\" }\n[dependencies.a]\npackage = \"\\u006bani\"\n";
    assert_eq!(
        refused(check_manifests(&manifests(first))),
        renamed("dependencies.z")
    );
    let other = "[dependencies]\nk = { package = \"serde\" }\nj = { package = 1 }\n";
    assert!(check_manifests(&manifests(other)).is_ok());
}

#[test]
fn a_manifest_that_does_not_parse_refuses_with_the_parser_reason() {
    for (manifest, reason) in [
        ("x = 0x\n", "an integer has no digit after its radix prefix"),
        (
            "y = [{ x = 0b }]\n",
            "an integer has no digit after its radix prefix",
        ),
        ("\u{feff}x = 1\n", "a byte order mark opens the document"),
        (
            "x = 1__2\n",
            "`_` may only go between digits, expected nothing",
        ),
    ] {
        assert_eq!(
            refused(check_manifests(&manifests(manifest))),
            format!("Cargo.toml does not parse: {reason}")
        );
    }
}

/// The reader reads TOML 1.1: an inline table with a trailing comma or a line feed inside it and a
/// bare `\e` escape parse, where a TOML 1.0 reader refuses them.
#[test]
fn a_manifest_in_toml_1_1_syntax_parses() {
    for manifest in ["x = { y = 1, }\n", "x = {\n  y = 1\n}\n", "x = \"\\e\"\n"] {
        assert!(
            check_manifests(&manifests(manifest)).is_ok(),
            "{manifest:?}"
        );
    }
}

const SOURCE: &str = "crates/kestrike/src/lib.rs";

#[test]
fn a_manifest_that_is_no_utf8_refuses_and_a_missing_one_is_an_os_error() {
    let top = scratch();
    put(&top, "Cargo.toml", b"[package]\nname = \"\xff\"\n");
    assert_eq!(
        refused(check_manifests(&top)),
        format!(
            "{}/Cargo.toml is not UTF-8: invalid utf-8 sequence of 1 bytes from index 18",
            top.display()
        )
    );
    let absent = scratch();
    put(&absent, "Cargo.toml", PACKAGE.as_bytes());
    match check_manifests(&absent) {
        Err(Error::Os(error)) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
        other => panic!("an OS error, not {other:?}"),
    }
}
#[track_caller]
fn surface(text: &str, sources: &[&str]) -> Result<(), Error> {
    let top = checkout(&[(SOURCE, text)]);
    check_surface_in(&top, &declared(sources, &[]), &isolated(), &[]).map(drop)
}

#[test]
fn a_first_line_that_opens_with_a_shebang_form_refuses() {
    let reason = format!(
        "{SOURCE}:1 starts with a `#!` line other than `#![`, which rustc can drop as a shebang \
         while the comment lexer reads it as code"
    );
    for text in [
        "#!/bin/sh\n// kani\n",
        "#! [allow(x)]\n// kani\n",
        "#!//\n[allow(x)] // kani\n",
        "\u{feff}#!x\n// kani\n",
    ] {
        assert_eq!(refused(surface(text, &[])), reason, "{text:?}");
    }
    assert!(surface("#![allow(x)]\n// kani\n", &[]).is_ok());
    assert!(surface("\u{feff}\u{feff}#!x\n// kani\n", &[]).is_ok());
}

#[test]
fn a_raw_string_glued_to_the_token_before_it_refuses() {
    let reason = format!(
        "{SOURCE}:2 opens a raw string directly after a quote, `#` or non-ASCII character, where \
         rustc can read the `r` as the end of the token before it and the comment lexer reads a \
         raw string"
    );
    for glued in [
        "\"x\"r\"kani\"",
        "'x'r#\"kani\"#",
        "#r\"kani\"",
        "\u{2192}r\"kani\"",
        "\"x\"br\"kani\"",
        "#cr#\"kani\"#",
        "\u{2192}br\"kani\"",
    ] {
        assert_eq!(
            refused(surface(&format!("fn f() {{}}\n{glued}\n"), &[])),
            reason,
            "{glued:?}"
        );
    }
    for apart in [
        "\"x\" r\"kani\"",
        "\"x\" br\"kani\"",
        "(r\"kani\")",
        "\u{e9}r\"kani\"",
    ] {
        assert!(
            surface(&format!("fn f() {{}}\n{apart}\n"), &[]).is_ok(),
            "{apart:?}"
        );
    }
}

#[test]
fn a_block_comment_that_never_closes_refuses() {
    assert_eq!(
        refused(surface("fn f() {}\n/* kani /* */\n", &[])),
        format!("{SOURCE}:2 opens a block comment that never closes")
    );
    assert!(surface("fn f() {}\n/* kani /* */ */\n", &[]).is_ok());
}
#[test]
fn a_whole_word_kanitool_refuses() {
    assert_eq!(
        refused(surface("fn f() {}\n#[kanitool::proof]\nfn g() {}\n", &[])),
        format!(
            "{SOURCE}:2 spells kanitool, the attribute namespace Kani's macros expand to, which \
             reaches Kani without an admitted kani:: name"
        )
    );
    assert!(surface("// kani\nfn kanitools() {}\nfn my_kanitool() {}\n", &[]).is_ok());
}

#[test]
fn an_extern_crate_of_a_name_that_starts_with_kani_refuses() {
    for (text, name) in [
        ("extern crate kani;", "kani"),
        ("extern crate r#kani;", "r#kani"),
        ("extern\u{200e}crate\n kani_x as k;", "kani_x"),
    ] {
        assert_eq!(
            refused(surface(text, &[])),
            format!(
                "{SOURCE}:1 declares extern crate {name}, which can import Kani's macros without \
                 a kani:: path"
            )
        );
    }
    assert!(surface("myextern crate kani;", &[]).is_ok());
}

#[test]
fn kani_as_a_name_refuses() {
    assert_eq!(
        refused(surface("fn f() {}\nuse kani\u{200f}as  k;\n", &[])),
        format!("{SOURCE}:2 spells `kani as NAME`, which imports the crate under another name")
    );
    assert!(surface("use ekani as k;\nuse kani as ;\n", &[]).is_ok());
}

#[test]
fn a_kani_path_refuses_outside_the_declared_sources() {
    let text = "fn f() {}\nfn g() { kani::any(); }\n";
    assert_eq!(
        refused(surface(text, &[])),
        format!("{SOURCE}:2 uses kani:: outside the declared sources")
    );
    assert!(surface(text, &["crates/kestrike/./src//lib.rs"]).is_ok());
    assert!(surface("fn g() { xkani::any(); }\n", &[]).is_ok());
    assert!(surface("fn g() { x\u{b2}kani::any(); }\n", &[]).is_ok());
}

/// `cargo kani --lib` lists and runs the harnesses of the library target alone. A declared source
/// that holds a harness is refused where it is a binary's source under `src/bin`, `src/main.rs`,
/// the root that the manifest names for a binary or a test target, a test under `tests` or a file
/// of the other package. A file of the module tree under `src` passes, and so does a declared
/// source of another target that names `kani` in no path.
#[test]
fn a_harness_in_a_declared_source_outside_the_library_target_refuses() {
    let package = concat!(
        "[package]\nname = \"x\"\n\n",
        "[[bin]]\nname = \"tool\"\npath = \"src/./tool.rs\"\n\n",
        "[[test]]\nname = \"unit\"\npath = \"src/roots/../unit.rs\"\n\n",
        "[[example]]\nname = \"shown\"\npath = \"src/shown.rs\"\n\n",
        "[[bench]]\nname = \"timed\"\npath = \"src/timed.rs\"\n",
    );
    let harness = proved("fn f() {}\n");
    let harness = harness.as_str();
    let outside = [
        "crates/kestrike/src/bin/measure.rs",
        "crates/kestrike/src/bin/measure/main.rs",
        "crates/kestrike/src/main.rs",
        "crates/kestrike/src/tool.rs",
        "crates/kestrike/src/unit.rs",
        "crates/kestrike/src/shown.rs",
        "crates/kestrike/src/timed.rs",
        "crates/kestrike/tests/cli.rs",
        "crates/spdk-sys/src/lib.rs",
    ];
    for source in outside {
        let top = checkout_of(package, &[(source, harness)]);
        assert_eq!(
            refused(check_surface_in(
                &top,
                &declared(&[source], &[]),
                &isolated(),
                &[]
            )),
            format!(
                "{source}:2 uses kani:: outside the sources of the library target, the one \
                 target whose harnesses the lane lists and runs"
            )
        );
        assert_eq!(
            refused(check_surface_in(
                &top,
                &declared(&[], &[]),
                &isolated(),
                &[]
            )),
            format!("{source}:2 uses kani:: outside the declared sources")
        );
        let plain = checkout_of(package, &[(source, "fn kani() {}\n")]);
        assert!(check_surface_in(&plain, &declared(&[source], &[]), &isolated(), &[]).is_ok());
    }
    for source in [
        SOURCE,
        "crates/kestrike/src/net/owner.rs",
        "crates/kestrike/src/binary.rs",
        "crates/kestrike/src/roots/unit.rs",
    ] {
        let top = checkout_of(package, &[(source, harness)]);
        let held = check_surface_in(&top, &declared(&[source], &[]), &isolated(), &[]);
        assert!(held.is_ok(), "{source}: {held:?}");
    }
}

#[test]
fn a_target_path_that_is_absolute_or_climbs_above_the_checkout_refuses_a_declared_source() {
    let source = "crates/kestrike/src/tool.rs";
    let harness = proved("fn f() {}\n");
    let harness = harness.as_str();
    let plain = checkout(&[(source, harness)]);
    let absolute = plain.join(source);
    let named = plain.file_name().and_then(|name| name.to_str()).unwrap();
    let climbing = format!("../../../{named}/{source}");
    for path in [absolute.to_str().unwrap(), climbing.as_str()] {
        let package =
            format!("[package]\nname = \"x\"\n\n[[bin]]\nname = \"tool\"\npath = \"{path}\"\n");
        let top = checkout_of(&package, &[(source, harness)]);
        let refusal = refused(check_surface_in(
            &top,
            &declared(&[source], &[]),
            &isolated(),
            &[],
        ));
        assert_eq!(
            refusal,
            format!(
                "crates/kestrike/Cargo.toml gives the bin target 'tool' the path '{path}', which \
                 is absolute or climbs above the checkout, so the library rule cannot place its \
                 root"
            )
        );
        let unread = checkout_of(&package, &[(source, "fn kani() {}\n")]);
        assert!(check_surface_in(&unread, &declared(&[source], &[]), &isolated(), &[]).is_ok());
    }
    let reentering = concat!(
        "[package]\nname = \"x\"\n\n",
        "[[bin]]\nname = \"tool\"\npath = \"../kestrike/src/tool.rs\"\n",
    );
    let top = checkout_of(reentering, &[(source, harness)]);
    assert_eq!(
        refused(check_surface_in(
            &top,
            &declared(&[source], &[]),
            &isolated(),
            &[]
        )),
        format!(
            "{source}:2 uses kani:: outside the sources of the library target, the one target \
             whose harnesses the lane lists and runs"
        )
    );
}

#[test]
fn a_target_path_through_a_linked_directory_refuses_a_declared_source() {
    let source = "crates/kestrike/src/tool.rs";
    let harness = proved("fn f() {}\n");
    let harness = harness.as_str();
    let package = "[package]\nname = \"x\"\n\n[[bin]]\nname = \"tool\"\npath = \"linked/../linked/tool.rs\"\n";
    let top = checkout_of(package, &[(source, harness)]);
    std::os::unix::fs::symlink("src", top.join("crates/kestrike/linked")).expect("the link");
    git(&top, &["add", "-A"]);
    assert_eq!(
        refused(check_surface_in(
            &top,
            &declared(&[source], &[]),
            &isolated(),
            &[]
        )),
        "crates/kestrike/Cargo.toml gives the bin target 'tool' the path \
         'linked/../linked/tool.rs', which passes through the symbolic link \
         crates/kestrike/linked, so the library rule cannot place its root"
    );
    let unlinked = checkout_of(package, &[(source, harness)]);
    let held = check_surface_in(&unlinked, &declared(&[source], &[]), &isolated(), &[]);
    assert!(held.is_ok(), "{held:?}");
}

#[test]
fn a_manifest_that_does_not_parse_refuses_the_surface_check() {
    let harness = proved("");
    let harness = harness.as_str();
    for package in [
        "[package]\nname = \"x\"\n[[bin]\n",
        "\u{feff}[package]\nname = \"x\"\n",
        "[package]\nname = \"x\"\n\n[package.metadata]\nwidth = 0x\n",
    ] {
        let top = checkout_of(package, &[(SOURCE, harness)]);
        let refusal = refused(check_surface_in(
            &top,
            &declared(&[SOURCE], &[]),
            &isolated(),
            &[],
        ));
        assert!(
            refusal.starts_with("crates/kestrike/Cargo.toml does not parse: "),
            "{package:?}: {refusal}"
        );
        let binary = "crates/kestrike/src/bin/measure.rs";
        for (source, text) in [(SOURCE, "fn kani() {}\n"), (binary, harness)] {
            let top = checkout_of(package, &[(source, text)]);
            let read = check_surface_in(&top, &declared(&[source], &[]), &isolated(), &[]);
            assert_eq!(refused(read), refusal, "{package:?} {source}");
        }
    }
}

const FURTHER: &str = "crates/kept-threads";
const REACHING: &str = concat!(
    "[package]\nname = \"x\"\n\n",
    "[target.'cfg(unix)'.dependencies]\nkept-threads = { path = \"../kept-threads\" }\n",
);

fn further(files: &[(&str, &str)]) -> Top {
    let manifest = format!("{FURTHER}/Cargo.toml");
    let mut held = vec![(manifest.as_str(), PACKAGE)];
    held.extend_from_slice(files);
    checkout_of(REACHING, &held)
}

#[test]
fn a_kani_path_in_a_package_that_a_path_dependency_reaches_refuses() {
    let source = "crates/kept-threads/src/lib.rs";
    let top = further(&[(source, "fn f() {}\nfn g() { kani::any(); }\n")]);
    assert_eq!(
        refused(check_surface_in(
            &top,
            &declared(&[], &[]),
            &isolated(),
            &[]
        )),
        format!("{source}:2 uses kani:: outside the declared sources")
    );
    assert_eq!(
        refused(check_surface_in(
            &top,
            &declared(&[source], &[]),
            &isolated(),
            &[]
        )),
        format!(
            "{source}:2 uses kani:: outside the sources of the library target, the one target \
             whose harnesses the lane lists and runs"
        )
    );
    let configured = further(&[]);
    std::fs::write(
        configured.join(FURTHER).join("Cargo.toml"),
        "[package]\nname = \"x\"\n\n[package.metadata.kani]\n",
    )
    .expect("the manifest is rewritten");
    assert_eq!(
        refused(check_manifests(&configured)),
        "Cargo.toml:4 configures Kani: '[package.metadata.kani]'"
    );
}

#[test]
fn a_path_dependency_on_a_package_outside_the_judge_s_list_refuses_by_the_package() {
    let outside = |manifest: &str, entry: &str| {
        format!(
            "{manifest} names the local package crates/other in {entry}, outside the packages \
             the judge reads, crates/kestrike, crates/spdk-sys, crates/kept-threads: a build of \
             crates/kestrike compiles it, and the judge neither scans nor hashes its sources"
        )
    };
    let package = "crates/kestrike/Cargo.toml";
    let other = "{ path = \"../other\" }";
    for (table, entry) in [
        ("[build-dependencies]", "build-dependencies.other"),
        ("[build_dependencies]", "build_dependencies.other"),
        (
            "[target.'cfg(unix)'.dependencies]",
            "target.cfg(unix).dependencies.other",
        ),
        (
            "[target.x86_64-unknown-linux-gnu.build-dependencies]",
            "target.x86_64-unknown-linux-gnu.build-dependencies.other",
        ),
    ] {
        let text = format!("{PACKAGE}\n{table}\nother = {other}\n");
        let top = packaged(PACKAGE, &text);
        assert_eq!(
            refused(check_manifests(&top)),
            outside(package, entry),
            "{table}"
        );
        assert_eq!(
            refused(check_surface_in(
                &top,
                &declared(&[], &[]),
                &isolated(),
                &[]
            )),
            outside(package, entry),
            "{table}"
        );
    }
    let reached = packaged(PACKAGE, PACKAGE);
    std::fs::write(
        reached.join("crates/spdk-sys/Cargo.toml"),
        format!("{PACKAGE}\n[dependencies]\nother = {{ path = \"./../other/.\" }}\n"),
    )
    .expect("the manifest is rewritten");
    assert_eq!(
        refused(check_manifests(&reached)),
        outside("crates/spdk-sys/Cargo.toml", "dependencies.other")
    );
    let shared = "[workspace]\n\n[workspace.dependencies]\nother = { path = \"crates/other\" }\n";
    let inherits = format!("{PACKAGE}\n[build-dependencies]\nother.workspace = true\n");
    assert_eq!(
        refused(check_manifests(&packaged(shared, &inherits))),
        outside(package, "build-dependencies.other")
    );
    for (table, entry) in [
        ("[patch.crates-io]", "patch.crates-io.other"),
        ("[replace]", "replace.other"),
    ] {
        let workspace = format!("[workspace]\n\n{table}\nother = {{ path = \"crates/other\" }}\n");
        assert_eq!(
            refused(check_manifests(&packaged(&workspace, PACKAGE))),
            outside("Cargo.toml", entry),
            "{table}"
        );
    }
}

#[test]
fn a_dependency_the_build_leaves_out_or_takes_from_a_registry_reaches_no_package() {
    let shared = concat!(
        "[workspace]\n\n[workspace.dependencies]\nplain = \"1\"\n",
        "tabled = { version = \"1\", features = [\"a\"] }\n",
        "spdk-sys = { path = \"crates/spdk-sys\" }\n",
    );
    let package = concat!(
        "[package]\nname = \"x\"\n\n",
        "[dev-dependencies]\nother = { path = \"../other\" }\n\n",
        "[dev_dependencies]\nsecond = { path = \"../second\" }\n\n",
        "[target.'cfg(unix)'.dev-dependencies]\nthird = { path = \"../third\" }\n\n",
        "[build-dependencies]\nplain = { workspace = true }\ntabled.workspace = true\n",
        "versioned = \"1\"\nfetched = { git = \"https://example.invalid/x\" }\n",
        "spdk-sys.workspace = true\n",
    );
    let top = packaged(shared, package);
    assert!(check_manifests(&top).is_ok());
    assert_eq!(
        super::packages(&top).expect("the manifests read"),
        ["crates/kestrike", "crates/spdk-sys"]
    );
    let top = further(&[]);
    assert_eq!(
        super::packages(&top).expect("the manifests read"),
        super::PACKAGES
    );
}

#[test]
fn a_dependency_in_a_form_the_reader_cannot_place_refuses_by_the_entry() {
    let unplaced = |manifest: &str, entry: &str| {
        format!(
            "{manifest} states {entry} in a form the judge cannot place: a dependency is a \
             version text or a table, its path a text and its workspace member true, and a \
             workspace's own entry, a patch and a replacement inherit nothing"
        )
    };
    let package = "crates/kestrike/Cargo.toml";
    for value in [
        "5",
        "[\"1\"]",
        "{ path = 3 }",
        "{ path = [\"../other\"] }",
        "{ workspace = false }",
        "{ workspace = \"true\" }",
    ] {
        let text = format!("{PACKAGE}\n[build-dependencies]\nother = {value}\n");
        assert_eq!(
            refused(check_manifests(&packaged(PACKAGE, &text))),
            unplaced(package, "build-dependencies.other"),
            "{value}"
        );
    }
    for (table, entry) in [
        ("[workspace.dependencies]", "workspace.dependencies.other"),
        ("[patch.crates-io]", "patch.crates-io.other"),
        ("[replace]", "replace.other"),
    ] {
        let workspace = format!("[workspace]\n\n{table}\nother = {{ workspace = true }}\n");
        assert_eq!(
            refused(check_manifests(&packaged(&workspace, PACKAGE))),
            unplaced("Cargo.toml", entry),
            "{table}"
        );
    }
    let inherits = format!("{PACKAGE}\n[build-dependencies]\nother.workspace = true\n");
    assert_eq!(
        refused(check_manifests(&packaged(PACKAGE, &inherits))),
        format!(
            "{package} takes build-dependencies.other from the workspace, and Cargo.toml names \
             no such dependency, so the judge cannot tell whether it is a local package"
        )
    );
    for path in ["/crates/other", "../../../other"] {
        let text = format!("{PACKAGE}\n[build-dependencies]\nother = {{ path = \"{path}\" }}\n");
        let written = Path::new("crates/kestrike").join(path);
        assert_eq!(
            refused(check_manifests(&packaged(PACKAGE, &text))),
            format!(
                "{package} gives build-dependencies.other the path '{}', which is absolute or \
                 climbs above the checkout, so the judge cannot read the package",
                written.display()
            ),
            "{path}"
        );
    }
}

#[test]
fn a_listed_package_with_tracked_files_that_no_path_dependency_reaches_refuses() {
    let source = "crates/kept-threads/src/lib.rs";
    let top = checkout(&[(source, "fn f() {}\n")]);
    assert_eq!(
        refused(check_surface_in(
            &top,
            &declared(&[], &[]),
            &isolated(),
            &[]
        )),
        "git ls-files lists files of crates/kept-threads, a package the judge reads, and \
         no path dependency reaches it from crates/kestrike: the judge's list names a \
         package the build does not compile"
    );
    let reached = checkout_of(REACHING, &[(SOURCE, "fn f() {}\n")]);
    match check_surface_in(&reached, &declared(&[], &[]), &isolated(), &[]) {
        Err(Error::Os(error)) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
        other => panic!("an OS error, not {other:?}"),
    }
    let unheld = checkout(&[(SOURCE, "fn f() {}\n")]);
    assert!(check_surface_in(&unheld, &declared(&[], &[]), &isolated(), &[]).is_ok());
}

#[test]
fn the_check_returns_the_declared_sources_that_spell_a_proof() {
    let made = "crates/kestrike/src/made.rs";
    let helped = "crates/kestrike/src/helped.rs";
    let plain = "crates/kestrike/src/plain.rs";
    let spaced = format!("fn f() {{}}\n#[kani {} proof]\nfn holds() {{}}\n", "::");
    let body =
        format!("macro_rules! made {{ ($name:ident) => {{ #[{PROOF}] fn $name() {{}} }}; }}\n");
    let hidden = format!("fn any() -> u8 {{ kani::any() }}\n// #[{PROOF}]\n");
    let top = checkout(&[
        (SOURCE, spaced.as_str()),
        (made, body.as_str()),
        (helped, hidden.as_str()),
        (plain, "fn kani() {}\n"),
    ]);
    let proved = check_surface_in(
        &top,
        &declared(&[helped, made, plain, SOURCE], &[]),
        &isolated(),
        &[],
    )
    .expect("the sources pass");
    assert_eq!(
        proved,
        [
            (Text::from(SOURCE), vec!["holds".to_owned()]),
            (Text::from(made), Vec::new())
        ]
    );
}

#[test]
fn a_dependency_path_that_a_base_moves_refuses_by_the_entry() {
    let based = |manifest: &str, entry: &str| {
        format!(
            "{manifest} gives {entry} a base, which places its path below a directory that the \
             manifest does not state, so the judge cannot place the package"
        )
    };
    for base in ["workspace", "named"] {
        let text = format!(
            "{PACKAGE}\n[build-dependencies]\nspdk-sys = {{ path = \"../spdk-sys\", base = \
             \"{base}\" }}\n"
        );
        assert_eq!(
            refused(check_manifests(&packaged(PACKAGE, &text))),
            based("crates/kestrike/Cargo.toml", "build-dependencies.spdk-sys"),
            "{base}"
        );
        let workspace = format!(
            "[workspace]\n\n[patch.crates-io]\nspdk-sys = {{ path = \"crates/spdk-sys\", base = \
             \"{base}\" }}\n"
        );
        assert_eq!(
            refused(check_manifests(&packaged(&workspace, PACKAGE))),
            based("Cargo.toml", "patch.crates-io.spdk-sys"),
            "{base}"
        );
    }
}

#[test]
fn a_reached_manifest_that_names_a_workspace_of_its_own_refuses_by_the_manifest() {
    let own = |manifest: &str, key: &str| {
        format!(
            "{manifest} holds {key}, a workspace of its own, and the judge reads the \
             dependencies a workspace gives from the Cargo.toml at the top alone"
        )
    };
    let shared = "[workspace]\n\n[workspace.dependencies]\nother = \"1\"\n";
    let top = packaged(shared, PACKAGE);
    std::fs::write(
        top.join("crates/spdk-sys/Cargo.toml"),
        format!(
            "{PACKAGE}\n[dependencies]\nother.workspace = true\n\n[workspace.dependencies]\nother \
             = {{ path = \"../other\" }}\n"
        ),
    )
    .expect("the manifest is rewritten");
    assert_eq!(
        refused(check_manifests(&top)),
        own("crates/spdk-sys/Cargo.toml", "workspace")
    );
    let pointed = "[package]\nname = \"x\"\nworkspace = \"../..\"\n";
    assert_eq!(
        refused(check_manifests(&packaged(PACKAGE, pointed))),
        own("crates/kestrike/Cargo.toml", "package.workspace")
    );
    assert!(check_manifests(&packaged(shared, PACKAGE)).is_ok());
}

#[test]
fn a_declared_source_outside_the_files_the_judge_scans_refuses_by_its_name() {
    let outside = "crates/other/src/helper.rs";
    let top = checkout(&[
        (SOURCE, "fn f() {}\n"),
        (outside, "fn any() -> u8 { kani::any() }\n"),
    ]);
    assert_eq!(
        refused(check_surface_in(
            &top,
            &declared(&[outside], &[]),
            &isolated(),
            &[]
        )),
        format!(
            "the declared source {outside} stands in the checkout outside the files the judge \
             scans, so no rule reads it"
        )
    );
    for held in [
        "crates/kestrike/src/absent.rs",
        "crates/kestrike/./src//lib.rs",
    ] {
        let read = check_surface_in(&top, &declared(&[held], &[]), &isolated(), &[]);
        assert!(read.is_ok(), "{held}: {read:?}");
    }
}

#[test]
fn a_target_path_whose_link_stands_behind_a_missing_or_plain_component_refuses() {
    let source = "crates/kestrike/src/tool.rs";
    let harness = proved("fn f() {}\n");
    let linked = |path: &str| {
        let package =
            format!("[package]\nname = \"x\"\n\n[[bin]]\nname = \"tool\"\npath = \"{path}\"\n");
        let top = checkout_of(&package, &[(source, harness.as_str())]);
        std::os::unix::fs::symlink("src", top.join("crates/kestrike/linked")).expect("the link");
        git(&top, &["add", "-A"]);
        refused(check_surface_in(
            &top,
            &declared(&[source], &[]),
            &isolated(),
            &[],
        ))
    };
    for lead in ["nope", "Cargo.toml"] {
        let path = format!("{lead}/../linked/tool.rs");
        assert_eq!(
            linked(&path),
            format!(
                "crates/kestrike/Cargo.toml gives the bin target 'tool' the path '{path}', which \
                 passes through the symbolic link crates/kestrike/linked, so the library rule \
                 cannot place its root"
            )
        );
    }
    let climbing = "linked/../../../../tool.rs";
    assert_eq!(
        linked(climbing),
        format!(
            "crates/kestrike/Cargo.toml gives the bin target 'tool' the path '{climbing}', which \
             is absolute or climbs above the checkout, so the library rule cannot place its root"
        )
    );
}

#[test]
fn a_kani_path_in_a_declared_source_continues_with_an_admitted_name() {
    for (text, name) in [
        ("kani::any();\nkani :: stub();", "stub"),
        ("kani::assume\nuse kani::{any};", "{"),
        ("kani::cover!()\nuse kani::*;", "*"),
        ("kani::unwind\nkani::\n", "\n"),
        ("kani::any\nkani::\u{e9}x();", "\u{e9}x"),
    ] {
        assert_eq!(
            refused(surface(text, &[SOURCE])),
            format!(
                "{SOURCE}:2 uses kani::{name}, outside the admitted proof, any, assume, cover, \
                 unwind"
            ),
            "{text:?}"
        );
    }
    assert!(
        surface(
            concat!(
                "kani::pro",
                "of kani::any kani::assume kani::cover kani::unwind"
            ),
            &[SOURCE]
        )
        .is_ok()
    );
}

#[test]
fn a_comment_hides_a_spelling_and_a_string_literal_does_not() {
    assert!(surface("// kani::stub\n/* kanitool */ fn f() {}\n", &[SOURCE]).is_ok());
    assert_eq!(
        refused(surface("let s = \"kani::stub\";\n", &[SOURCE])),
        format!(
            "{SOURCE}:1 uses kani::stub, outside the admitted proof, any, assume, cover, unwind"
        )
    );
}

#[test]
fn a_file_without_kani_or_with_another_extension_skips_every_check() {
    let shebang = "#!/bin/sh\n";
    assert!(surface(shebang, &[]).is_ok());
    let top = checkout(&[("crates/spdk-sys/build.sh", "#!/bin/sh\n# kani\n")]);
    assert!(check_surface_in(&top, &declared(&[], &[]), &isolated(), &[]).is_ok());
    let top = checkout(&[("crates/spdk-sys/build.rs", "#!/bin/sh\n// kani\n")]);
    assert_eq!(
        refused(check_surface_in(
            &top,
            &declared(&[], &[]),
            &isolated(),
            &[]
        )),
        "crates/spdk-sys/build.rs:1 starts with a `#!` line other than `#![`, which rustc can \
         drop as a shebang while the comment lexer reads it as code"
    );
}

#[test]
fn a_tracked_file_the_build_read_outside_the_packages_is_scanned_as_one_inside_them() {
    let outside = "crates/other/src/taken.rs";
    let text = "fn f() {}\nfn g() { kani::any(); }\n";
    let top = checkout(&[(outside, text), ("crates/other/src/unread.rs", text)]);
    let none = declared(&[], &[]);
    assert!(check_surface_in(&top, &none, &isolated(), &[]).is_ok());
    let refusal = format!("{outside}:2 uses kani:: outside the declared sources");
    for read in [outside, "crates/other/src", "crates/other"] {
        assert_eq!(
            refused(check_surface_in(
                &top,
                &none,
                &isolated(),
                &[read.to_owned()]
            )),
            refusal,
            "{read}"
        );
    }
}

#[test]
fn a_path_the_build_read_below_the_top_with_no_tracked_file_refuses_by_the_path() {
    let top = checkout(&[("crates/kestrike/src/lib.rs", "fn f() {}\n")]);
    put(&top, "crates/kestrike/src/untracked.rs", b"fn g() {}\n");
    put(&top, "crates/other/src/untracked.rs", b"fn g() {}\n");
    let none = declared(&[], &[]);
    let tracked = "crates/kestrike/src/lib.rs".to_owned();
    assert!(check_surface_in(&top, &none, &isolated(), std::slice::from_ref(&tracked)).is_ok());
    for path in [
        "crates/kestrike/src/untracked.rs",
        "crates/other/src/untracked.rs",
        "crates/other/src",
        "crates/kestrike/src/absent.rs",
        "crates/kestrike/src/lib.r",
    ] {
        assert_eq!(
            refused(check_surface_in(
                &top,
                &none,
                &isolated(),
                &[tracked.clone(), path.to_owned()]
            )),
            format!(
                "the build read '{path}' below the checkout, and Git tracks no file at or below \
                 it, so no receipt can bind that input"
            )
        );
    }
}

#[test]
fn the_first_rule_in_check_order_decides_the_refusal() {
    assert_eq!(
        refused(surface(
            "kani::stub();\nuse kani as k;\n#[kanitool::x]\n",
            &[SOURCE]
        )),
        format!(
            "{SOURCE}:3 spells kanitool, the attribute namespace Kani's macros expand to, which \
             reaches Kani without an admitted kani:: name"
        )
    );
}
#[track_caller]
fn inventory(listing: &str, harnesses: &[&str]) -> Result<(), Error> {
    check_inventory(
        &declared(&[], harnesses),
        &parse(listing).expect("the listing is JSON"),
    )
}

#[track_caller]
fn joined(listing: &str, proved: &[&str]) -> Result<(), Error> {
    let proved: Vec<Proved> = proved
        .iter()
        .map(|&source| (Text::from(source), Vec::new()))
        .collect();
    check_listed(&proved, &parse(listing).expect("the listing is JSON"))
}

#[test]
fn a_listing_of_another_shape_refuses() {
    let shape = |key: &str, shown: &str| {
        format!(
            "kani-list.json's {key} is {shown}, where `cargo kani list` writes a map of files to \
             lists of harness names"
        )
    };
    assert_eq!(
        refused(inventory("[]", &[])),
        "kani-list.json holds a list, where `cargo kani list` writes an object"
    );
    assert_eq!(
        refused(inventory(r#"{"contract-harnesses": []}"#, &[])),
        shape("contract-harnesses", "[]")
    );
    assert_eq!(
        refused(inventory(
            r#"{"standard-harnesses": {"a.rs": ["h", 1]}}"#,
            &["h"]
        )),
        shape("standard-harnesses", r#"{"a.rs": ["h", 1]}"#)
    );
    let long = format!(
        r#"{{"standard-harnesses": {{"a.rs": "{}"}}}}"#,
        "x".repeat(100)
    );
    assert_eq!(
        refused(inventory(&long, &[])),
        shape(
            "standard-harnesses",
            &format!(r#"{{"a.rs": "{}"#, "x".repeat(70))
        )
    );
}

#[test]
fn a_listing_that_reports_a_contract_harness_refuses_naming_the_first_three() {
    let listing = r#"{"contract-harnesses": {"b.rs": ["d", "b"], "a.rs": ["c", "a"]}, "standard-harnesses": {}}"#;
    assert_eq!(
        refused(inventory(listing, &[])),
        "the package lists the contract harnesses ['a', 'b', 'c']; the declaration names \
         standard harnesses only"
    );
    assert!(inventory(r#"{"contract-harnesses": {"a.rs": []}}"#, &[]).is_ok());
}

#[test]
fn the_listed_harnesses_equal_the_declared_ones() {
    let differ = |missing: &str, extra: &str| {
        format!(
            "the package's harnesses differ from the declaration: missing {missing}, undeclared \
             {extra}"
        )
    };
    let listing = r#"{"standard-harnesses": {"b.rs": ["m::b"], "a.rs": ["m::a", "x"]}}"#;
    assert!(inventory(listing, &["m::a", "m::b", "x"]).is_ok());
    assert_eq!(
        refused(inventory(listing, &["m::a", "m::b", "y", "z"])),
        differ("['y', 'z']", "['x']")
    );
    let twice = r#"{"standard-harnesses": {"b.rs": ["x"], "a.rs": ["x"]}}"#;
    assert_eq!(refused(inventory(twice, &["x"])), differ("[]", "[]"));
    assert_eq!(refused(inventory("{}", &["x"])), differ("['x']", "[]"));
}

#[test]
fn the_listing_s_file_keys_are_the_declared_sources_that_spell_a_proof() {
    let listing = r#"{"standard-harnesses": {"b.rs": ["m::b"], "a.rs": ["m::a"]}}"#;
    assert!(joined(listing, &["a.rs", "b.rs"]).is_ok());
    let unlisted = |source: &str| {
        format!(
            "the declared source {source} spells {PROOF} and kani-list.json lists no harness \
             in it: the Kani build compiles no harness of that source"
        )
    };
    assert_eq!(
        refused(joined(listing, &["a.rs", "b.rs", "src/left_out.rs"])),
        unlisted("src/left_out.rs")
    );
    let emptied = r#"{"standard-harnesses": {"b.rs": ["m::a", "m::b"], "a.rs": []}}"#;
    assert_eq!(
        refused(joined(emptied, &["a.rs", "b.rs"])),
        unlisted("a.rs")
    );
    assert!(joined(emptied, &["b.rs"]).is_ok());
    assert_eq!(
        refused(joined(listing, &["a.rs"])),
        format!(
            "kani-list.json lists a harness in 'b.rs', which is no declared source that spells \
             {PROOF}: the source rule read no harness there"
        )
    );
    let nested = r#"{"standard-harnesses": {"src//b.rs": ["m::b"], "src/./a.rs": ["m::a"]}}"#;
    assert!(joined(nested, &["src/a.rs", "src/b.rs"]).is_ok());
    let stepped = r#"{"standard-harnesses": {"src/sub/../a.rs": ["m::a"]}}"#;
    assert!(joined(stepped, &["src/a.rs"]).is_ok());
    for unplaced in ["/src/a.rs", "../src/a.rs"] {
        let listing = format!(r#"{{"standard-harnesses": {{"{unplaced}": ["m::a"]}}}}"#);
        assert_eq!(
            refused(joined(&listing, &["src/a.rs"])),
            unlisted("src/a.rs")
        );
        assert!(refused(joined(&listing, &[])).starts_with("kani-list.json lists a harness in"));
    }
    for unkeyed in ["{}", "[]", r#"{"standard-harnesses": {}}"#] {
        assert!(joined(unkeyed, &[]).is_ok(), "{unkeyed}");
        assert_eq!(refused(joined(unkeyed, &["a.rs"])), unlisted("a.rs"));
    }
}

#[track_caller]
fn config(text: &str) -> Result<(), Error> {
    let evidence = scratch();
    put(&evidence, "cargo-config.json", text.as_bytes());
    check_kani_config(&super::super::evidence::Evidence::new(&evidence))
}

#[test]
fn a_configuration_that_is_no_object_passes() {
    assert!(config(r#"[{"alias": {"kani": "x"}}]"#).is_ok());
    assert!(config(r#"{"alias": {"kani": "x"}}"#).is_err());
}

#[test]
fn an_alias_that_is_no_table_or_that_sets_kani_refuses() {
    assert_eq!(
        refused(config(r#"{"alias": null}"#)),
        "malformed evidence: the cargo configuration's alias is NoneType, where Cargo records a \
         table"
    );
    assert_eq!(
        refused(config(r#"{"alias": {"kani": ["run", "x"]}}"#)),
        "the cargo configuration sets alias.kani = ['run', 'x'], which runs in place of cargo-kani"
    );
    assert!(config(r#"{"alias": {"kanix": "x"}}"#).is_ok());
}

#[test]
fn an_env_name_that_starts_with_kani_refuses_the_first_in_sorted_order() {
    let sets = |name: &str| {
        format!(
            "the cargo configuration sets env.{name}, which redirects the Cargo-launched Kani \
             processes"
        )
    };
    assert_eq!(
        refused(config(
            r#"{"env": {"KANI_Z": "1", "A": "1", "KANI_HOME": "x"}}"#
        )),
        sets("KANI_HOME")
    );
    assert_eq!(refused(config(r#"{"env": ["KANIX"]}"#)), sets("KANIX"));
    assert!(config(r#"{"env": {"kani_home": "x", "CARGO": "1"}}"#).is_ok());
    assert!(config(r#"{"env": 0}"#).is_ok());
    assert!(config(r#"{"env": "KANI"}"#).is_ok());
    for env in ["5", "[1]", "[\"a\", 1]"] {
        let result = config(&format!(r#"{{"env": {env}}}"#));
        assert!(matches!(result, Err(Error::Type(_))), "{env}: {result:?}");
    }
}

#[test]
fn the_build_shaping_check_and_the_kani_check_rest_on_one_read_of_the_configuration() {
    let directory = scratch();
    let name = "cargo-config.json";
    put(&directory, name, br#"{"env": {"A": "1"}}"#);
    let evidence = super::super::evidence::Evidence::new(&directory);
    assert!(check_config(&evidence).is_ok());
    std::fs::remove_file(directory.join(name)).expect("the file is removed");
    let shaping = br#"{"alias": {"kani": "x"}, "build": {"rustflags": ["-g"]}}"#;
    put(&directory, name, shaping);
    assert!(check_config(&evidence).is_ok(), "the first read stands");
    assert!(
        check_kani_config(&evidence).is_ok(),
        "the first read stands"
    );
    let fresh = super::super::evidence::Evidence::new(&directory);
    assert_eq!(
        refused(check_config(&fresh)),
        "the cargo configuration sets build.rustflags"
    );
}

#[test]
fn the_build_shaping_check_reads_the_configuration_through_the_evidence_reader() {
    let checked = |directory: &Path| {
        refused(check_config(&super::super::evidence::Evidence::new(
            directory,
        )))
    };
    let absent = scratch();
    let none = "the lane left no recorded cargo configuration";
    assert_eq!(checked(&absent), none);
    let irregular = scratch();
    put(&irregular, "cargo-config.json/held", b"");
    assert_eq!(checked(&irregular), none);
    let linked = scratch();
    put(&linked, "held.json", br#"{"build": {"rustflags": ["-g"]}}"#);
    std::os::unix::fs::symlink("held.json", linked.join("cargo-config.json")).expect("linked");
    assert_eq!(
        checked(&linked),
        "cargo-config.json is a symbolic link in the evidence directory"
    );
    let undecoded = scratch();
    put(&undecoded, "cargo-config.json", b"{\xff}");
    assert_eq!(
        checked(&undecoded),
        "the recorded cargo configuration is unreadable: stream did not contain valid UTF-8"
    );
}

#[test]
fn an_unreadable_configuration_refuses() {
    let evidence = scratch();
    assert_eq!(
        refused(check_kani_config(&super::super::evidence::Evidence::new(
            &evidence
        ))),
        format!(
            "unreadable {}/cargo-config.json: No such file or directory (os error 2)",
            evidence.display()
        )
    );
}

#[test]
fn the_projection_of_a_configuration_refuses_as_the_configuration_does_with_null_for_each_value() {
    let projected = |text: &str| {
        let crate::json::Value::Object(raw) = crate::json::parse(text).expect("the case is JSON")
        else {
            panic!("{text} is a table");
        };
        let kept = crate::genmc::configuration::projected(&raw).expect("the case projects");
        crate::json::text_sorted(&crate::json::Value::Object(kept))
    };
    let alias = projected(r#"{"alias": {"kani": ["run", "x"], "b": "build"}}"#);
    assert_eq!(alias, r#"{"alias":{"kani":null}}"#);
    assert_eq!(
        refused(config(&alias)),
        "the cargo configuration sets alias.kani = None, which runs in place of cargo-kani"
    );
    let env = projected(r#"{"env": {"KANI_Z": "1", "A": "1", "KANI_HOME": "x"}}"#);
    assert_eq!(env, r#"{"env":{"A":null,"KANI_HOME":null,"KANI_Z":null}}"#);
    assert_eq!(
        refused(config(&env)),
        "the cargo configuration sets env.KANI_HOME, which redirects the Cargo-launched Kani \
         processes"
    );
    let passing =
        projected(r#"{"alias": {"b": "build"}, "env": {"A": "1"}, "build": {"jobs": 2}}"#);
    assert_eq!(passing, r#"{"env":{"A":null}}"#);
    assert!(config(&passing).is_ok());
}

#[test]
fn a_proof_that_a_cfg_leaves_out_of_the_listing_refuses_by_its_name() {
    let text = format!(
        "#[cfg(kani)]\nmod verification {{\n    #[{PROOF}]\n    fn one() {{}}\n\n    \
         #[cfg(feature = \"absent\")]\n    #[{PROOF}]\n    fn two() {{}}\n}}\n"
    );
    let top = checkout(&[(SOURCE, text.as_str())]);
    let expected = declared(&[SOURCE], &["verification::one"]);
    let listed = |names: &str| {
        parse(&format!(
            r#"{{"standard-harnesses": {{"{SOURCE}": [{names}]}}}}"#
        ))
        .expect("the listing is JSON")
    };
    let listing = listed(r#""verification::one""#);
    assert!(check_inventory(&expected, &listing).is_ok());
    let proved = check_surface_in(&top, &expected, &isolated(), &[]).expect("the source passes");
    assert_eq!(
        refused(check_listed(&proved, &listing)),
        format!(
            "the declared source {SOURCE} spells {PROOF} on 1 of its functions named two, and \
             kani-list.json lists 0 harnesses of that name in it: the Kani build leaves a proof \
             of that source out"
        )
    );
    let both = listed(r#""verification::one", "verification::two""#);
    assert!(check_listed(&proved, &both).is_ok());
}

#[test]
fn the_check_names_each_proof_whose_attribute_stands_on_a_plain_function() {
    let proof = format!("#[{PROOF}]");
    let text = [
        format!("{proof}\nfn first() {{}}\n"),
        format!(
            "{proof}\n#[kani::unwind(3)]\n#[cfg(any())] // fn hidden\npub(crate) fn second() {{}}\n"
        ),
        format!(
            "# [ kani {} proof ] const unsafe extern \"C\" fn third() {{}}\n",
            "::"
        ),
        format!("{proof}\nasync fn r#try() {{}}\n"),
        format!("macro_rules! made {{ ($name:ident) => {{ {proof} fn $name() {{}} }}; }}\n"),
        format!("#[cfg_attr(kani, {PROOF})]\nfn conditional() {{}}\n"),
        format!("{proof}\n#[doc = \"a ] b\"]\nfn bracketed() {{}}\n"),
        format!("use {PROOF};\nfn imported() {{}}\n"),
        format!("{proof}\nstruct S;\nfn behind_another_item() {{}}\n"),
        format!("#[::kani {} proof]\nfn fourth() {{}}\n", "::"),
        format!("#[r#kani {} proof]\nfn fifth() {{}}\n", "::"),
        format!("#[kani {} proof()]\nfn sixth() {{}}\n", "::"),
        format!("const SHOWN: &str = r\"\n{proof}\nfn quoted() {{}}\n\";\n"),
    ]
    .concat();
    let top = checkout(&[(SOURCE, text.as_str())]);
    let proved = check_surface_in(&top, &declared(&[SOURCE], &[]), &isolated(), &[])
        .expect("the source passes");
    let names = [
        "first", "second", "third", "try", "fourth", "fifth", "sixth",
    ]
    .map(str::to_owned);
    assert_eq!(proved, [(Text::from(SOURCE), names.to_vec())]);
}

#[test]
fn a_source_holds_a_listed_harness_for_each_proof_it_names_counted_with_repeats() {
    let short = |spelled: usize, name: &str, listed: usize| {
        format!(
            "the declared source a.rs spells {PROOF} on {spelled} of its functions named {name}, \
             and kani-list.json lists {listed} harnesses of that name in it: the Kani build \
             leaves a proof of that source out"
        )
    };
    let named = |names: &[&str]| -> Vec<Proved> {
        let names = names.iter().map(|&name| name.to_owned()).collect();
        vec![
            (Text::from("a.rs"), names),
            (Text::from("b.rs"), Vec::new()),
        ]
    };
    let held = |listing: &str, names: &[&str]| {
        check_listed(&named(names), &parse(listing).expect("the listing is JSON"))
    };
    let listing =
        r#"{"standard-harnesses": {"a.rs": ["m::x", "n::x", "y"], "b.rs": ["m::z", "x"]}}"#;
    assert!(held(listing, &["x", "y", "x"]).is_ok());
    assert!(held(listing, &[]).is_ok());
    assert_eq!(refused(held(listing, &["x", "x", "x"])), short(3, "x", 2));
    assert_eq!(refused(held(listing, &["y", "z"])), short(1, "z", 0));
    let suffixed = r#"{"standard-harnesses": {"a.rs": ["m::two_x", "x::m"], "b.rs": ["x"]}}"#;
    assert_eq!(refused(held(suffixed, &["x"])), short(1, "x", 0));
    let folded = r#"{"standard-harnesses": {"./a.rs": ["m::x"], "b.rs": ["m::z"]}}"#;
    assert!(held(folded, &["x"]).is_ok());
    let raw = r##"{"standard-harnesses": {"a.rs": ["m::r#try", "check"], "b.rs": ["m::z"]}}"##;
    assert!(held(raw, &["try", "check"]).is_ok());
    assert_eq!(refused(held(raw, &["try", "try"])), short(2, "try", 1));
}

fn judged(evidence: &crate::kani::evidence::Evidence) -> Option<String> {
    match check_config(evidence) {
        Ok(()) => None,
        refusal => Some(refused(refusal)),
    }
}

#[test]
fn a_receipt_binds_the_configuration_bytes_the_check_judged_whether_it_took_or_refused_them() {
    use crate::kani::evidence::Evidence;
    let name = "cargo-config.json";
    let taken: &[u8] = br#"{"env": {"A": "1"}}"#;
    let shaping: &[u8] = br#"{"build": {"rustflags": ["-g"]}}"#;
    let refusal = Some("the cargo configuration sets build.rustflags".to_owned());
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bound = |evidence: &Evidence| {
        let inputs = crate::kani::judge::inputs(&top, evidence, false).expect("the inputs bind");
        inputs.get(name).cloned()
    };
    let digest = |bytes: &[u8]| Some(Value::String(Text::from(crate::python::hexdigest(bytes))));
    for (first, second, verdicts) in [
        (taken, shaping, [None, refusal.clone()]),
        (shaping, taken, [refusal, None]),
    ] {
        let directory = scratch();
        put(&directory, name, first);
        let evidence = Evidence::new(&directory);
        assert_eq!(judged(&evidence), verdicts[0]);
        std::fs::remove_file(directory.join(name)).expect("the file is removed");
        put(&directory, name, second);
        assert_eq!(judged(&evidence), verdicts[0], "the first read stands");
        assert_eq!(
            bound(&evidence),
            digest(first),
            "the receipt binds the bytes judged"
        );
        let fresh = Evidence::new(&directory);
        assert_eq!(judged(&fresh), verdicts[1]);
        assert_eq!(bound(&fresh), digest(second));
    }
}

#[test]
fn a_configuration_whose_bytes_were_taken_refuses_each_check_by_its_whole_line() {
    use crate::kani::evidence::{Entry, Evidence};
    let directory = scratch();
    let name = "cargo-config.json";
    let text: &[u8] = br#"{"env": {"A": "1"}}"#;
    put(&directory, name, text);
    let evidence = Evidence::new(&directory);
    let taken = evidence
        .take(std::ffi::OsStr::new(name))
        .expect("the bytes are taken");
    assert!(matches!(taken, Entry::File { ref bytes, .. } if bytes == text));
    assert_eq!(
        refused(check_config(&evidence)),
        "malformed evidence: the bytes of cargo-config.json were taken"
    );
    let unreadable = format!(
        "unreadable {}/cargo-config.json: its bytes were taken",
        directory.display()
    );
    assert_eq!(refused(evidence.json(name)), unreadable);
    assert_eq!(refused(check_kani_config(&evidence)), unreadable);
    let fresh = Evidence::new(&directory);
    assert!(check_config(&fresh).is_ok());
    assert!(check_kani_config(&fresh).is_ok());
}

#[test]
fn an_entry_that_inherits_from_the_workspace_is_placed_by_the_workspace_s_entry_beside_a_path() {
    let outside = "crates/kestrike/Cargo.toml names the local package crates/other in \
                   build-dependencies.other, outside the packages the judge reads, \
                   crates/kestrike, crates/spdk-sys, crates/kept-threads: a build of \
                   crates/kestrike compiles it, and the judge neither scans nor hashes its sources";
    let shared =
        |entry: &str| format!("[workspace]\n\n[workspace.dependencies]\nother = {entry}\n");
    let inherits = |path: &str| {
        format!(
            "{PACKAGE}\n[build-dependencies]\nother = {{ workspace = true, path = {path:?} }}\n"
        )
    };
    let listed = shared("{ path = \"crates/spdk-sys\" }");
    assert!(check_manifests(&packaged(&listed, &inherits("../other"))).is_ok());
    let registry = shared("\"1\"");
    assert!(check_manifests(&packaged(&registry, &inherits("../other"))).is_ok());
    let unlisted = shared("{ path = \"crates/other\" }");
    assert_eq!(
        refused(check_manifests(&packaged(
            &unlisted,
            &inherits("../spdk-sys")
        ))),
        outside
    );
}

#[test]
fn a_patch_or_a_replacement_in_a_member_s_manifest_reaches_no_package() {
    for table in ["[patch.crates-io]", "[replace]"] {
        let member = format!("{PACKAGE}\n{table}\nother = {{ path = \"../other\" }}\n");
        assert!(
            check_manifests(&packaged(PACKAGE, &member)).is_ok(),
            "{table}"
        );
        let unplaced = format!("{PACKAGE}\n{table}\nother = 1\n");
        assert!(
            check_manifests(&packaged(PACKAGE, &unplaced)).is_ok(),
            "{table}"
        );
        let workspace = format!("[workspace]\n\n{table}\nother = 1\n");
        assert!(
            refused(check_manifests(&packaged(&workspace, PACKAGE)))
                .starts_with("Cargo.toml states "),
            "{table}"
        );
    }
}

#[test]
fn a_declared_source_of_another_extension_is_read_as_a_rust_source_is() {
    let included = "crates/kestrike/src/proofs.inc";
    let stub = "fn f() { kani::stub(); }\n";
    let top = checkout(&[(included, stub)]);
    assert!(check_surface_in(&top, &declared(&[], &[]), &isolated(), &[]).is_ok());
    assert_eq!(
        refused(check_surface_in(
            &top,
            &declared(&[included], &[]),
            &isolated(),
            &[]
        )),
        format!(
            "{included}:1 uses kani::stub, outside the admitted proof, any, assume, cover, unwind"
        )
    );
    let proof = proved("");
    let top = checkout(&[(included, proof.as_str())]);
    let found = check_surface_in(&top, &declared(&[included], &[]), &isolated(), &[])
        .expect("the source passes");
    assert_eq!(found, [(Text::from(included), vec!["holds".to_owned()])]);
}

#[test]
fn a_tracked_link_at_or_below_a_path_the_build_read_refuses_by_its_name() {
    let none = declared(&[], &[]);
    for (link, below) in [
        ("crates/other/src/linked.rs", "crates/other/src"),
        ("crates/kestrike/src/linked.rs", "crates/kestrike/src"),
    ] {
        let top = packaged(PACKAGE, PACKAGE);
        put(&top, Path::new(below).join("real.rs"), b"fn f() {}\n");
        std::os::unix::fs::symlink("real.rs", top.join(link)).expect("the link is made");
        git(&top, &["init", "-q"]);
        git(&top, &["add", "-A"]);
        let real = format!("{below}/real.rs");
        assert!(
            check_surface_in(&top, &none, &isolated(), &[real]).is_ok(),
            "a link the build did not read stands as a tracked file"
        );
        for read in [link, below] {
            assert_eq!(
                refused(check_surface_in(
                    &top,
                    &none,
                    &isolated(),
                    &[read.to_owned()]
                )),
                format!(
                    "'{link}' is a symbolic link among the inputs the build read, and the \
                     judge reads an input through no link"
                ),
                "{read}"
            );
        }
    }
}

#[test]
fn an_input_at_the_top_under_a_name_a_receipt_gives_an_evidence_file_refuses() {
    let none = declared(&[], &[]);
    for name in [
        "Cargo.lock",
        "kani-list.d",
        "kani-2.txt",
        "kani-2.d",
        "report.json",
    ] {
        let top = checkout(&[(name, "held\n"), ("crates/other/Cargo.lock", "held\n")]);
        assert!(check_surface_in(&top, &none, &isolated(), &[]).is_ok());
        let nested = ["crates/other/Cargo.lock".to_owned()];
        assert!(check_surface_in(&top, &none, &isolated(), &nested).is_ok());
        assert_eq!(
            refused(check_surface_in(
                &top,
                &none,
                &isolated(),
                &[name.to_owned()]
            )),
            format!(
                "the build read '{name}' at the checkout's top, and a receipt binds an evidence \
                 file under that name"
            )
        );
    }
}

#[test]
fn a_file_the_record_names_is_scanned_whatever_its_extension_and_a_data_file_passes() {
    let stub = "fn f() { kani::stub(); }\n";
    let none = declared(&[], &[]);
    for included in [
        "crates/kestrike/src/helper.inc",
        "crates/other/src/helper.inc",
    ] {
        let top = checkout(&[(included, stub)]);
        put(&top, "crates/other/data.bin", b"kani\xff");
        git(&top, &["add", "-A"]);
        let inside = included.starts_with("crates/kestrike/");
        assert!(
            check_surface_in(&top, &none, &isolated(), &[]).is_ok(),
            "an unrecorded file of another extension stays unread"
        );
        let read = [included.to_owned(), "crates/other/data.bin".to_owned()];
        assert_eq!(
            refused(check_surface_in(&top, &none, &isolated(), &read)),
            format!("{included}:1 uses kani:: outside the declared sources"),
            "{inside}"
        );
        let data = ["crates/other/data.bin".to_owned()];
        assert!(check_surface_in(&top, &none, &isolated(), &data).is_ok());
    }
}
