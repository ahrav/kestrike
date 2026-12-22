use kestrike_tools::python::hexdigest;

use super::fixture::{ARCHIVES, Fixture, source_pins, success};
use super::*;
use crate::pre_push_checks::push::Run;

fn preflight(fx: &Fixture, locale: Option<&str>) -> Run {
    let mut command = fx.command(&["preflight"]);
    command.env("STUB_EXIT", "0").env_remove("GITHUB_OUTPUT");
    if let Some(locale) = locale {
        command.env("LC_ALL", locale);
    }
    fx.lane.run_within(command, TWO_MINUTES)
}

#[test]
fn preflight_records_the_selected_install_and_refuses_an_unrecorded_one() {
    let fx = Fixture::new();
    fx.native(false, false);
    let step = preflight(&fx, None);
    let native = fx.lane.read("evidence/native.txt");
    assert!(
        native.contains(&format!(
            "record {GENERATED}/installs/{PORTABLE} with generated {GENERATED}/outputs/"
        )),
        "{}",
        step.stderr
    );
    let output = Regex::new(&format!(
        "generated ({GENERATED}/outputs/[0-9a-f]{{16}}) for"
    ))
    .unwrap()
    .captures(&native)
    .unwrap();
    assert!(
        fx.root
            .join(&output[1])
            .join("bindings.rs")
            .try_exists()
            .unwrap(),
        "{}",
        &output[1]
    );
    assert!(
        Regex::new("- install compilers (GCC|clang)")
            .unwrap()
            .is_match(&native)
    );
    contains(
        &native,
        "#define SPDK_CONFIG_ARCH x86-64-v2;#define RTE_MACHINE x86-64-v2",
    );
    let listing = fx.lane.read("evidence/native-archives.txt");
    let archive = fx.lane.bytes(&fx.lane.path("install/lib/libspdk_nvme.a"));
    contains(
        &listing,
        &format!("{}  libspdk_nvme.a\n", hexdigest(&archive)),
    );
    contains(
        &native,
        &format!(
            "- install archives 2 with sha256 {} ",
            hexdigest(listing.as_bytes())
        ),
    );
    contains(&native, "is evidence for x86_64 alone");
    contains(
        &native,
        "renamed, shared or static duplicates are outside its evidence",
    );
    contains(&fx.lane.read("summary.md"), native.lines().next().unwrap());

    for (march, sanitized, selected) in [
        ("x86-64-v3", false, None),
        ("x86-64-v3", true, None),
        (
            "x86-64-v2",
            true,
            Some("x86_64-unknown-linux-gnu-x86-64-v2-asan"),
        ),
        ("native", true, Some("x86_64-unknown-linux-gnu-native-asan")),
        ("native", false, Some("x86_64-unknown-linux-gnu-native")),
    ] {
        let fx = Fixture::new();
        fx.native_with(march, &ARCHIVES, sanitized, sanitized, None);
        let step = preflight(&fx, None);
        if let Some(selected) = selected {
            let native = fx.lane.read("evidence/native.txt");
            assert!(
                native.contains(&format!("record {GENERATED}/installs/{selected} with")),
                "{}",
                step.stderr
            );
        } else {
            assert_eq!(step.code, Some(1), "{step:?}");
            contains(
                &fx.lane.read("evidence/failure.txt"),
                "0 install records name",
            );
        }
    }

    let fx = Fixture::new();
    fx.native_with("x86-64-v2", &ARCHIVES, false, false, Some("-include"));
    let step = preflight(&fx, None);
    assert_eq!(step.code, Some(1), "{step:?}");
    contains(
        &fx.lane.read("evidence/failure.txt"),
        "flags open with -include, not its include root",
    );
}

#[test]
fn preflight_passes_each_record_with_the_committed_lineage_under_the_workflow_s_commits() {
    let committed = file(top().join(GENERATED).join("installs").join(BUILT));
    let lineage: String = committed
        .lines()
        .filter(|line| line.starts_with("Source: ") || line.starts_with("Patches: "))
        .map(|line| format!("{line}\n"))
        .collect();
    let [(_, spdk), (_, dpdk)] = source_pins();
    let source = format!("Source: SPDK {spdk} DPDK {dpdk}\nPatches: ");
    assert!(lineage.starts_with(&source), "{committed}");
    assert_eq!(lineage.lines().count(), 2, "{committed}");
    for (march, sanitized, selected) in [
        ("x86-64-v2", false, PORTABLE),
        ("x86-64-v2", true, "x86_64-unknown-linux-gnu-x86-64-v2-asan"),
        ("native", false, "x86_64-unknown-linux-gnu-native"),
        ("native", true, "x86_64-unknown-linux-gnu-native-asan"),
    ] {
        let fx = Fixture::new();
        fx.native_with(march, &ARCHIVES, sanitized, sanitized, None);
        let record = fx.root.join(GENERATED).join("installs").join(selected);
        let mut recorded = file(&record);
        if !recorded.contains("\nSource: ") {
            recorded.push_str(&lineage);
            std::fs::write(&record, &recorded)
                .unwrap_or_else(|error| panic!("{}: {error}", record.display()));
        }
        let step = preflight(&fx, None);
        let native = fx.lane.read("evidence/native.txt");
        let line = format!(
            "- install record lineage {}",
            hexdigest(recorded.as_bytes())
        );
        assert!(
            native.contains(&line),
            "{selected}: {native}{}",
            step.stderr
        );
        let mut command = fx.command(&["preflight"]);
        command
            .env("STUB_EXIT", "0")
            .env_remove("GITHUB_OUTPUT")
            .env("SPDK_COMMIT", "0".repeat(40));
        let step = fx.lane.run_within(command, TWO_MINUTES);
        assert_eq!(step.code, Some(1), "{selected}: {step:?}");
        contains(
            &fx.lane.read("evidence/failure.txt"),
            "records a lineage this install does not measure",
        );
    }
}

#[test]
fn preflight_lists_the_archives_in_byte_order_under_a_collating_locale() {
    const LOCALE: &str = "en_US.UTF-8";
    const ARCHIVES: [&str; 4] = [
        "libspdk_nvme.a",
        "libspdk_ut_mock.a",
        "libspdk_util.a",
        "librte_eal.a",
    ];
    let fx = Fixture::new();
    fx.native_with("x86-64-v2", &ARCHIVES, false, false, None);
    let mut command = fx.lane.command("bash");
    command
        .args(["-c", "printf '%s\\n' libspdk_*.a"])
        .current_dir(fx.lane.path("install/lib"))
        .env("LC_ALL", LOCALE);
    let expanded = fx.lane.run(command);
    success(&expanded);
    if expanded
        .stdout
        .split_whitespace()
        .eq(ARCHIVES[..3].iter().copied())
    {
        eprintln!(
            "skipped: {LOCALE} is unavailable or collates libspdk_ut_mock.a and libspdk_util.a in byte order"
        );
        return;
    }
    let step = preflight(&fx, Some(LOCALE));
    let listing = fx.lane.read("evidence/native-archives.txt");
    let names: Vec<_> = listing
        .lines()
        .map(|line| line.split_whitespace().nth(1).unwrap())
        .collect();
    assert_eq!(names, ARCHIVES, "{}", step.stderr);
}
