use std::ffi::OsString;

use serde_json::json;

use std::path::Path;

use super::*;
use crate::words;

const PATH: &str = "index::geometry::tests::tiny_domain_geometry_matches_independent_arithmetic";
const LOOM_PATH: &str = "storage::durable_prefix_model::a_return_follows_the_persistence";
const METADATA: &str = r#"{"packages": [{"name": "kestrike", "targets": [{"name": "kestrike", "kind": ["lib"]}, {"name": "storage_unit", "kind": ["test"]}]}, {"name": "kestrike-tools", "targets": [{"name": "kestrike_tools", "kind": ["lib"]}, {"name": "tools", "kind": ["test"]}]}], "version": 1}"#;

fn split(words: &str) -> Vec<String> {
    words.split(' ').map(str::to_owned).collect()
}

fn launched(words: &[String]) -> Vec<OsString> {
    ["judge", "verification/judges/workspace-judge"]
        .into_iter()
        .map(OsString::from)
        .chain(words.iter().map(OsString::from))
        .chain(["--receipt", "r"].into_iter().map(OsString::from))
        .collect()
}

fn plan(lane: &Lane, words: &str) -> Plan {
    let parsed = words::parse(lane.selectors, launched(&split(words)));
    (lane.plan)(
        &parsed.expect("the words parse").selected,
        Path::new("/"),
        &crate::judge::CONTRACT,
        &|_| None,
    )
    .expect("a plan")
}

#[test]
fn each_lane_runs_the_contracts_commands() {
    let path = PATH;
    let workspace = json!({
        "env": {
            "CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG": "line-tables-only",
            "CARGO_PROFILE_DEV_DEBUG": "line-tables-only",
            "CARGO_PROFILE_DEV_OPT_LEVEL": "1",
            "KESTRIKE_REQUIRE_BODY": "1",
        },
        "phases": {
            "cargo-version": ["cargo", "+1.99.0", "--version"],
            "rustc-version": ["rustc", "+1.99.0", "--version"],
            "cargo-metadata": ["cargo", "+1.99.0", "metadata", "--locked", "--no-deps", "--format-version", "1"],
            "build": ["cargo", "+1.99.0", "test", "--locked", "--workspace", "--lib", "--no-run"],
            "run": ["cargo", "+1.99.0", "test", "--locked", "--workspace", "--lib", "--", "--exact", path,
                "--test-threads=1", "--show-output"],
        },
    });
    let words = format!("sample-geometry --package kestrike --target lib --test {PATH}");
    assert_eq!(plan(&WORKSPACE, &words).command(), workspace);
    let unit = "sample-unit --package kestrike --target test:storage_unit --test a::b";
    assert_eq!(
        plan(&WORKSPACE, unit).command()["phases"]["build"],
        json!([
            "cargo",
            "+1.99.0",
            "test",
            "--locked",
            "--workspace",
            "--test",
            "storage_unit",
            "--no-run"
        ])
    );
    let module = "durable_prefix_model";
    let loom = json!({
        "env": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "RUSTFLAGS": "--cfg loom"},
        "phases": {
            "cargo-version": ["cargo", "+1.99.0", "--version"],
            "rustc-version": ["rustc", "+1.99.0", "--version"],
            "loom-tree": ["cargo", "+1.99.0", "tree", "--locked", "-p", "kestrike", "-i", "loom", "--target",
                "all", "--depth", "0"],
            "cargo-metadata": ["cargo", "+1.99.0", "metadata", "--locked", "--no-deps", "--format-version", "1"],
            "build": ["cargo", "+1.99.0", "test", "--locked", "-p", "kestrike", "--lib", "--release", module,
                "--no-run"],
            "run": ["cargo", "+1.99.0", "test", "--locked", "-p", "kestrike", "--lib", "--release", module, "--",
                "--exact", LOOM_PATH, "--show-output"],
        },
    });
    let words = format!("sample-prefix --package kestrike --module {module} --test {LOOM_PATH}");
    assert_eq!(plan(&LOOM, &words).command(), loom);
}

fn binding(package: &str, kind: Kind) -> Binding {
    Binding {
        argv: Vec::new(),
        package: package.to_owned(),
        kind,
    }
}

#[test]
fn the_metadata_probe_binds_a_row_to_its_own_packages_target() {
    let unit = Kind::Test("storage_unit".to_owned());
    assert_eq!(
        bound(&binding("kestrike", Kind::Lib), METADATA),
        Ok("kestrike".to_owned())
    );
    assert_eq!(
        bound(&binding("kestrike-tools", Kind::Lib), METADATA),
        Ok("kestrike_tools".to_owned())
    );
    assert_eq!(
        bound(&binding("kestrike", unit.clone()), METADATA),
        Ok("storage_unit".to_owned())
    );
    let refused = |package: &str, kind: Kind, metadata: &str| {
        bound(&binding(package, kind), metadata)
            .expect_err("a refused binding")
            .detail
    };
    let elsewhere = refused("kestrike-tools", unit.clone(), METADATA);
    assert!(
        elsewhere.contains("belongs to kestrike, not kestrike-tools"),
        "{elsewhere}"
    );
    let twice = METADATA.replace(
        r#"{"name": "tools", "kind": ["test"]}"#,
        r#"{"name": "storage_unit", "kind": ["test"]}"#,
    );
    let shared = refused("kestrike", unit.clone(), &twice);
    assert!(shared.contains("2 targets answer"), "{shared}");
    let absent = refused("kestrike-sim", Kind::Lib, METADATA);
    assert!(absent.contains("0 members named kestrike-sim"), "{absent}");
    let none = refused("kestrike", Kind::Test("net_unit".to_owned()), METADATA);
    assert!(
        none.contains("no member holds a test target net_unit"),
        "{none}"
    );
    for broken in [
        "not json",
        r#"{"packages": 3}"#,
        r#"{"packages": [{"name": "kestrike"}]}"#,
    ] {
        let detail = refused("kestrike", Kind::Lib, broken);
        assert!(
            detail.contains("cargo-metadata probe's output"),
            "{broken}: {detail}"
        );
    }
    let numbered = METADATA.replace(
        r#""kind": ["test"]}]}, {"name": "kestrike-tools""#,
        r#""kind": [7]}]}, {"name": "kestrike-tools""#,
    );
    let detail = refused("kestrike", unit.clone(), &numbered);
    assert!(detail.contains("kind that is no string"), "{detail}");
    let shared = METADATA.replace(
        r#"{"name": "kestrike_tools", "kind": ["lib"]}"#,
        r#"{"name": "kestrike", "kind": ["lib"]}"#,
    );
    let detail = refused("kestrike", Kind::Lib, &shared);
    assert!(detail.contains("2 targets answer"), "{detail}");
}

#[test]
fn a_version_line_names_its_tool_first() {
    assert_eq!(
        cargo_version("cargo 1.99.0 (5f94df478 2026-08-27)\n"),
        Some(("cargo 1.99.0 (5f94df478 2026-08-27)", "1.99.0"))
    );
    assert_eq!(
        cargo_version("rustdoc 1.99.0 (5f94df478 2026-08-27)\n"),
        None
    );
    assert_eq!(rustc_version("rustc 1.99.0\nmore\n"), None);
    assert_eq!(
        loom_version("loom v0.7.2\n[dev-dependencies]\n"),
        Some(("loom v0.7.2", "0.7.2"))
    );
}
