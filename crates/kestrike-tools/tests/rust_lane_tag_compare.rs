//! The build identity describes the release build that actually ran, even when inspection fails on its artifact.
#![cfg(target_os = "linux")]

use kestrike_tools::json;
use kestrike_tools::python::hexdigest;

use crate::pre_push_checks::push::Run;
use crate::rust_lane::scan::{LLVM, Scan, build_env, document, field, string};

fn inspect(lane: &'static str, machine: &str, objdump: &str) -> (Scan, Run) {
    let scan = Scan::tag_comparison(lane, machine, objdump);
    let mut command = scan.command(&scan.root);
    command.env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1");
    let step = scan.lane.run(command);
    (scan, step)
}

#[test]
fn the_tag_compare_lane_binds_the_release_build_and_refuses_another_host_or_objdump() {
    for (lane, machine, flags, features) in [
        (
            "tag-compare-aarch64",
            "aarch64",
            "-C symbol-mangling-version=v0 -C target-feature=+lse",
            r#"["neon", "aes", "lse"]"#,
        ),
        (
            "tag-compare-x86-64",
            "x86_64",
            "-C symbol-mangling-version=v0",
            r#"["neon", "aes"]"#,
        ),
    ] {
        let (scan, step) = inspect(lane, machine, LLVM);
        assert_eq!(step.code, Some(1), "{step:?}");
        assert!(
            scan.lane
                .read_path(&scan.evidence.join("failure.txt"))
                .contains("the inspection exited 2 before writing report.json"),
            "{step:?}"
        );
        let identity = document(&scan.lane, &scan.evidence.join("identity.json"));
        assert_eq!(field(&identity, "rustflags"), Some(&string(flags)));
        assert_eq!(
            field(&identity, "target_features"),
            Some(&json::parse(features).unwrap())
        );
        let env = build_env(&scan);
        assert_eq!(env["RUSTFLAGS"], flags);
        assert!(!env.contains_key("CARGO_ENCODED_RUSTFLAGS"));
        if machine == "aarch64" {
            assert_eq!(field(&identity, "profile"), Some(&string("release")));
            assert_eq!(field(&identity, "lto"), Some(&string("false")));
            let sha = hexdigest(&scan.lane.bytes(&scan.exe));
            assert_eq!(field(&identity, "sha256"), Some(&string(&sha)));
            let profile = field(&identity, "profile_env").unwrap();
            assert!(field(profile, "CARGO_PROFILE_RELEASE_LTO").is_some());
            assert_eq!(env["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"], "16");
            assert_eq!(field(&identity, "codegen_units"), Some(&string("16")));
            assert_eq!(
                field(profile, "CARGO_PROFILE_RELEASE_CODEGEN_UNITS"),
                Some(&string("16"))
            );
            assert!(
                scan.lane
                    .read_path(&scan.evidence.join("pins.txt"))
                    .contains("- objdump LLVM (http://llvm.org/):   LLVM version 22.1.8")
            );
        }
    }
    for (lane, machine, objdump, message) in [
        (
            "tag-compare-x86-64",
            "aarch64",
            LLVM,
            "tag-compare-x86-64 inspects x86-64 code; this host is aarch64",
        ),
        (
            "tag-compare-aarch64",
            "x86_64",
            LLVM,
            "tag-compare-aarch64 inspects aarch64 code; this host is x86_64",
        ),
        (
            "tag-compare-aarch64",
            "aarch64",
            "LLVM version 15.0.7\n",
            "the runner requires LLVM 22.1.8",
        ),
    ] {
        let (scan, step) = inspect(lane, machine, objdump);
        assert_eq!(step.code, Some(1), "{step:?}");
        let failure = scan.lane.read_path(&scan.evidence.join("failure.txt"));
        assert!(failure.contains(message), "{failure}");
        assert!(!scan.evidence.join("build.json").exists());
    }
}
