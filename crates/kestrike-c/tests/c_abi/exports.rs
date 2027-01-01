//! Compares the whole defined dynamic symbol set, including names without the interface prefix.

use std::collections::BTreeSet;

use super::*;

const DECLARED: &[&str] = &[
    "kestrike_version",
    "kestrike_start",
    "kestrike_stop",
    "kestrike_handle",
    "kestrike_now_us",
    "kestrike_counters",
    "kestrike_counters_peers",
    "kestrike_get",
    "kestrike_invalidate",
    "kestrike_lend",
    "kestrike_lent_write",
    "kestrike_lent_put",
    "kestrike_lent_release",
    "kestrike_take",
    "kestrike_wait",
    "kestrike_cancel",
    "kestrike_completion_release",
    "kestrike_rekey",
];

fn listing(library: &Path) -> String {
    output(
        Command::new("nm")
            .args(["-D", "--defined-only", "-j"])
            .arg(library),
    )
}

fn compare(names: &str) -> (Vec<&str>, Vec<&str>) {
    let declared: BTreeSet<_> = DECLARED.iter().copied().collect();
    let defined: BTreeSet<_> = names.lines().collect();
    (
        declared.difference(&defined).copied().collect(),
        defined.difference(&declared).copied().collect(),
    )
}

#[test]
fn compiled_records_and_shipped_exports_match_the_pins() {
    #[cfg(target_arch = "aarch64")]
    super::records::check_header();
    let names = listing(shipped::library());
    assert_eq!(compare(&names), (vec![], vec![]), "(missing, extra)");
}

#[test]
fn a_lost_definition_is_reported_as_missing() {
    let names = listing(shipped::library());
    let (kept, lost): (Vec<_>, Vec<_>) =
        names.lines().partition(|name| *name != "kestrike_version");
    assert_eq!(lost, ["kestrike_version"]);
    assert_eq!(
        compare(&kept.join("\n")),
        (vec!["kestrike_version"], vec![])
    );
}

#[test]
fn one_more_export_is_an_extra_definition() {
    let own = Scratch::new();
    own.plant("src/lib.rs", "one-export-more.patch");
    let original = crate_dir();
    let copy = own.0.join("crates/kestrike-c");
    let workspace = original.parent().unwrap().parent().unwrap();
    for file in ["Cargo.toml", "Cargo.lock"] {
        fs::copy(workspace.join(file), own.0.join(file)).unwrap();
    }
    fs::copy(original.join("build.rs"), copy.join("build.rs")).unwrap();
    // Keep the release profile and the crate's link recipe. Only its relative
    // dependency path moves: the unmodified cache crate stays in the checkout.
    let manifest = fs::read_to_string(original.join("Cargo.toml")).unwrap();
    let dependency = original.with_file_name("kestrike");
    fs::write(
        copy.join("Cargo.toml"),
        manifest.replace("\"../kestrike\"", &format!("{dependency:?}")),
    )
    .unwrap();
    let target = own.0.join("target");
    output(
        Command::new(env!("CARGO"))
            .current_dir(original)
            .args([
                "build",
                "--offline",
                "--release",
                "--lib",
                "--manifest-path",
            ])
            .arg(copy.join("Cargo.toml"))
            .env("CARGO_TARGET_DIR", &target)
            .env("CARGO_BUILD_BUILD_DIR", &target),
    );
    let names = listing(&target.join("release/libkestrike_c.so"));
    assert_eq!(compare(&names), (vec![], vec!["kestrike_planted"]));
}
