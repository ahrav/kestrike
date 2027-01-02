//! The build identity describes the release build that actually ran, even when inspection fails on its artifact.
#![cfg(target_os = "linux")]

use std::fs;

use kestrike_tools::json;
use kestrike_tools::python::hexdigest;

use crate::pre_push_checks::push::{Run, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane::scan::{LLVM, Scan, build_env, document, field, string};
use crate::rust_lane_hosts::AARCH64_CPUINFO;

fn inspect(lane: &'static str, machine: &str, objdump: &str) -> (Scan, Run) {
    let scan = Scan::tag_comparison(lane, machine, objdump);
    let mut command = scan.command(&scan.root);
    command
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1")
        .env("CARGO_PROFILE_RELEASE_LTO", "fat");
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
        assert_eq!(env["CARGO_PROFILE_RELEASE_LTO"], "false", "{lane}");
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

/// A selection that fails ends the lane ahead of the callers' cases. The lane's reason names the failed
/// selection and leaves the cause to the line that the selection wrote on standard error.
#[test]
fn a_scan_lane_whose_executable_is_not_selected_ends_behind_the_line_that_says_why() {
    const GONE: &str = "the named executable does not open: No such file or directory";
    for scan in [
        Scan::barriers(AARCH64_CPUINFO, LLVM, false),
        Scan::tag_comparison("tag-compare-aarch64", "aarch64", LLVM),
        Scan::tag_comparison("tag-compare-x86-64", "x86_64", LLVM),
    ] {
        let launcher = scan.root.join("scripts/tool.sh");
        let whole = scan.lane.read_path(&launcher);
        let failed = format!(
            "case \"$1 $2\" in\n  'scan-barriers select' | 'scan-tag-compare select') echo '{GONE}' >&2; exit 2 ;;\nesac\nexec "
        );
        fs::write(&launcher, whole.replacen("exec ", &failed, 1)).unwrap();
        let step = scan.lane.run(scan.command(&scan.root));
        assert_eq!(step.code, Some(1), "{step:?}");
        assert!(step.stderr.contains(GONE), "{step:?}");
        assert_eq!(
            scan.lane.read_path(&scan.evidence.join("failure.txt")),
            "the build's kestrike library-test executable was not selected; the line on standard error says why\n"
        );
        assert!(!scan.evidence.join("callers.txt").exists(), "{step:?}");
    }
}

#[test]
fn a_scan_lane_records_its_end_behind_its_last_check_and_none_where_it_is_killed_behind_its_receipt()
 {
    let report = "{\"credited\": true, \"executable\": \"kestrike-1\"}";
    for scan in [
        Scan::barriers(AARCH64_CPUINFO, LLVM, false),
        Scan::tag_comparison("tag-compare-aarch64", "aarch64", LLVM),
        Scan::tag_comparison("tag-compare-x86-64", "x86_64", LLVM),
    ] {
        let evidence = |name: &str| scan.evidence.join(name);
        let end = || fs::read_to_string(evidence("end.txt")).ok();
        let launcher = scan.root.join("scripts/tool.sh");
        let whole = scan.lane.read_path(&launcher);
        let judged = format!(
            "case \"$1 $2\" in\n  'scan-barriers scan' | 'scan-tag-compare scan')\n    for name in report receipt; do echo '{report}' > \"$EVIDENCE/$name.json\"; done\n    exit 0 ;;\n  \
             'lane-summary barriers' | 'lane-summary tag-compare') eval \"${{AT_SUMMARY-:}}\"; exit 0 ;;\nesac\nexec "
        );
        fs::write(&launcher, whole.replacen("exec ", &judged, 1)).unwrap();
        let seen = format!(
            "#!/bin/bash\n[ ! -e \"$EVIDENCE/end.txt\" ] || : > \"$EVIDENCE/early\"\nexec {} \"$@\"\n",
            shell_word(&which("sha256sum"))
        );
        executable(&scan.lane.bin().join("sha256sum"), &seen);
        fs::File::create_new(scan.root.join("Cargo.lock")).unwrap();
        let step = scan.lane.run(scan.command(&scan.root));
        assert_eq!(step.code, Some(0), "{step:?}");
        assert_eq!(end().as_deref(), Some("0\n"), "{step:?}");
        assert!(!evidence("early").exists(), "a check runs behind the end");
        let mut killed = scan.command(&scan.root);
        killed.env("AT_SUMMARY", "kill -KILL \"$PPID\"");
        let step = scan.lane.run(killed);
        assert_ne!(step.code, Some(0), "{step:?}");
        assert!(evidence("receipt.json").exists(), "{step:?}");
        assert!(!evidence("failure.txt").exists(), "{step:?}");
        assert_eq!(end(), None, "{step:?}");
        let mut changed = scan.command(&scan.root);
        changed.env("AT_SUMMARY", "echo '# resolved' >> Cargo.lock");
        let step = scan.lane.run(changed);
        assert_eq!(step.code, Some(1), "{step:?}");
        assert_eq!(end(), None, "{step:?}");
    }
}
