//! A barrier scan that exits 2 still records the scanned revision in both identity.json and report.json.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::symlink;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;

use crate::pre_push_checks::push::top;
use crate::rust_lane::scan::{
    LLVM, Scan, TEST_PROFILE, X86_CPUINFO, build_env, document, field, string,
};
use crate::rust_lane_hosts::{AARCH64_CPUINFO, new_dir};

#[test]
fn the_barrier_scan_requires_the_pinned_demangler_before_building() {
    for (demangler, llvm, message) in [
        (
            LLVM,
            "99.0.0",
            "llvm-cxxfilt-99 is missing from PATH; provision LLVM 99.0.0 on the runner",
        ),
        (
            "LLVM (http://llvm.org/):\n  LLVM version 22.1.7\n",
            "22.1.8",
            "the runner requires LLVM 22.1.8",
        ),
        ("", "22.1.8", "the runner requires LLVM 22.1.8"),
    ] {
        let scan = Scan::barriers(AARCH64_CPUINFO, demangler, false);
        let mut command = scan.command(&scan.root);
        command.env("LLVM", llvm);
        let step = scan.lane.run(command);
        assert_eq!(step.code, Some(1), "{step:?}");
        let failure = scan.lane.read_path(&scan.evidence.join("failure.txt"));
        assert!(failure.contains(message), "{failure}");
        assert!(!scan.evidence.join("build.json").exists());
    }
    let scan = fixture(AARCH64_CPUINFO);
    let step = scan.lane.run(scan.command(&scan.root));
    assert!(
        scan.lane
            .read_path(&scan.evidence.join("failure.txt"))
            .contains("the barrier scan exited 2"),
        "{step:?}"
    );
    let report = document(&scan.lane, &scan.evidence.join("report.json"));
    let demangler = field(&report, "demangler").unwrap();
    let command = Value::Array(vec![string("./scan-bin/llvm-cxxfilt-22")]);
    assert_eq!(field(demangler, "command"), Some(&command));
    assert_eq!(
        field(demangler, "version"),
        Some(&json::parse(r#"["LLVM (http://llvm.org/):", "  LLVM version 22.1.8"]"#).unwrap())
    );
}

#[test]
fn the_lane_pins_name_the_aarch64_core_and_keep_the_x86_cache_key() {
    for (cpuinfo, cpu) in [
        (AARCH64_CPUINFO, "implementer 0x41 part 0xd40"),
        (X86_CPUINFO, "Intel(R) Xeon(R) Platinum 8375C CPU @ 2.90GHz"),
    ] {
        let scan = fixture(cpuinfo);
        let step = scan.lane.run(scan.command(&scan.root));
        let path = scan.evidence.join("pins.txt");
        assert!(path.exists(), "{step:?}");
        let pins = scan.lane.read_path(&path);
        let key = hexdigest(format!("{cpu} 1.99.0").as_bytes());
        assert!(pins.contains(&format!("; CPU {cpu}\n")), "{pins}");
        assert!(
            pins.contains(&format!("- host and toolchain key {}\n", &key[..16])),
            "{pins}"
        );
    }
    let scan = fixture("processor\t: 0\n");
    let step = scan.lane.run(scan.command(&scan.root));
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(
        scan.lane
            .read_path(&scan.evidence.join("failure.txt"))
            .contains("names no CPU model"),
        "{step:?}"
    );
    assert!(!scan.evidence.join("pins.txt").exists());
}

fn fixture(cpu: &str) -> Scan {
    Scan::barriers(cpu, LLVM, false)
}

#[test]
fn the_barrier_identity_names_the_scanned_build_and_binds_its_revision() {
    let scan = fixture(AARCH64_CPUINFO);
    let step = scan.lane.run(scan.command(&scan.root));
    assert_eq!(step.code, Some(1), "{step:?}");
    let evidence = &scan.evidence;
    assert!(
        scan.lane
            .read_path(&evidence.join("failure.txt"))
            .contains("the barrier scan exited 2"),
        "{step:?}"
    );
    let identity = document(&scan.lane, &evidence.join("identity.json"));
    let mut git = scan.lane.command("git");
    crate::rust_lane::fixture::git_env(&mut git);
    git.current_dir(top()).args(["rev-parse", "HEAD"]);
    let git = scan.lane.run(git);
    assert_eq!(git.code, Some(0), "{git:?}");
    let revision = git.stdout.trim();
    let ci = json::parse(
        r#"{"GITHUB_RUN_ID": "4242", "GITHUB_RUN_ATTEMPT": "2", "GITHUB_JOB": "barriers"}"#,
    )
    .unwrap();
    assert_eq!(field(&identity, "profile"), Some(&string("test")));
    assert_eq!(
        json::text_sorted(field(&identity, "cargo_profile").unwrap()),
        json::text_sorted(&json::parse(TEST_PROFILE).unwrap())
    );
    assert_eq!(field(&identity, "lto"), Some(&string("false")));
    assert_eq!(field(&identity, "revision"), Some(&string(revision)));
    assert_eq!(
        json::text_sorted(field(&identity, "ci").unwrap()),
        json::text_sorted(&ci)
    );
    let flags = "-C symbol-mangling-version=v0 -C target-feature=+lse";
    assert_eq!(field(&identity, "rustflags"), Some(&string(flags)));
    let env = build_env(&scan);
    assert_eq!(env["RUSTFLAGS"], flags);
    assert!(!env.contains_key("CARGO_ENCODED_RUSTFLAGS"));
    assert_eq!(
        field(&identity, "target_features"),
        Some(&json::parse(r#"["neon", "lse"]"#).unwrap())
    );
    assert_eq!(
        json::text_sorted(
            field(
                &document(&scan.lane, &evidence.join("report.json")),
                "identity"
            )
            .unwrap()
        ),
        json::text_sorted(&identity)
    );
    assert!(scan.lane.read("summary.md").contains(&format!("- revision {revision}, run 4242 attempt 2; the scan gates rust-gate and credits no obligation record\n")));
}

#[test]
fn a_barrier_lane_records_its_end_only_behind_a_scan_that_exits_0() {
    let scan = fixture(AARCH64_CPUINFO);
    let launcher = scan.root.join("scripts/tool.sh");
    let whole = scan.lane.read_path(&launcher);
    let end = scan.evidence.join("end.txt");
    let summary = || scan.lane.read("summary.md");
    let report = "{\"credited\": true, \"executable\": \"kestrike-1\"}";
    for (exit, heading, code) in [(0, "credited (exit 0)", 0), (120, "red (exit 120)", 1)] {
        let ended = format!(
            "[ \"$1 $2\" != 'scan-barriers scan' ] || {{ echo '{report}' > \"$EVIDENCE/report.json\"; exit {exit}; }}\nexec "
        );
        fs::write(&launcher, whole.replacen("exec ", &ended, 1)).unwrap();
        fs::write(scan.lane.path("summary.md"), "").unwrap();
        let step = scan.lane.run(scan.command(&scan.root));
        assert_eq!(step.code, Some(code), "{step:?}");
        let written = summary();
        assert!(
            written.contains(&format!("### Barrier scan: {heading}\n")),
            "{written}"
        );
        let recorded = fs::read_to_string(&end).ok();
        assert_eq!(
            recorded.as_deref(),
            (exit == 0).then_some("0\n"),
            "{step:?}"
        );
    }
}

#[test]
fn a_barrier_run_replaces_the_summary_of_an_earlier_run_in_its_evidence_and_keeps_a_job_s() {
    for named in [None, Some("../evidence/summary.md"), Some("../job.md")] {
        let scan = fixture(AARCH64_CPUINFO);
        let own = named != Some("../job.md");
        let summary = match own {
            true => scan.evidence.join("summary.md"),
            false => scan.lane.path("job.md"),
        };
        fs::create_dir_all(&scan.evidence).unwrap();
        fs::write(&summary, "### Barrier scan: credited (exit 0)\n").unwrap();
        let mut command = scan.command(&scan.root);
        match named {
            None => command.env_remove("GITHUB_STEP_SUMMARY"),
            Some(named) => command.env("GITHUB_STEP_SUMMARY", named),
        };
        let step = scan.lane.run(command);
        let written = scan.lane.read_path(&summary);
        assert!(
            written.contains("### Barrier scan: red (exit 2)\n"),
            "{step:?}: {written}"
        );
        let kept = written.contains("credited (exit 0)");
        assert_eq!(kept, !own, "{written}");
    }
}

#[test]
fn a_barrier_scan_that_ends_ahead_of_its_report_prints_no_report_of_an_earlier_run() {
    let scan = fixture(AARCH64_CPUINFO);
    let judged = "run 4242 attempt 2; the scan gates rust-gate";
    let printed = || scan.lane.read("summary.md").matches(judged).count();
    let first = scan.lane.run(scan.command(&scan.root));
    assert_eq!(printed(), 1, "{first:?}");
    let launcher = scan.root.join("scripts/tool.sh");
    let whole = scan.lane.read_path(&launcher);
    let ended = "[ \"$1 $2\" != 'scan-barriers scan' ] || exit 1\nexec ";
    fs::write(&launcher, whole.replacen("exec ", ended, 1)).unwrap();
    let second = scan.lane.run(scan.command(&scan.root));
    assert_eq!(second.code, Some(1), "{second:?}");
    assert_eq!(
        scan.lane.read_path(&scan.evidence.join("failure.txt")),
        "the barrier scan exited 1 before writing report.json; see scan.txt\n"
    );
    assert_eq!(printed(), 1, "{second:?}");
    assert!(!scan.evidence.join("report.json").exists());
}

#[test]
fn a_relative_evidence_with_a_parent_step_reaches_the_judges_writer_folded_and_a_link_stays_refused()
 {
    for (aliased, doubled) in [(false, false), (false, true), (true, false)] {
        let scan = Scan::barriers(AARCH64_CPUINFO, LLVM, aliased);
        let start = if aliased {
            let start = scan.lane.path("alias");
            symlink(&scan.root, &start).unwrap();
            start
        } else {
            scan.root.clone()
        };
        let named = if doubled {
            format!(
                "..//../{}/evidence",
                scan.lane.dir().file_name().unwrap().to_str().unwrap()
            )
        } else {
            "../evidence".into()
        };
        let mut command = scan.command(&start);
        command.env("EVIDENCE", named);
        if aliased {
            command.env("PWD", &start);
        }
        let step = scan.lane.run(command);
        assert_eq!(step.code, Some(1), "{step:?}");
        if aliased {
            assert_eq!(build_env(&scan)["PWD"], start.to_str().unwrap());
            assert!(!scan.lane.path("evidence").exists());
        }
        let evidence = &scan.evidence;
        assert!(
            scan.lane
                .read_path(&evidence.join("failure.txt"))
                .contains("the barrier scan exited 2"),
            "{step:?}"
        );
        assert_eq!(
            json::text_sorted(
                field(
                    &document(&scan.lane, &evidence.join("report.json")),
                    "identity"
                )
                .unwrap()
            ),
            json::text_sorted(&document(&scan.lane, &evidence.join("identity.json")))
        );
    }
    for relative in [false, true] {
        let scan = fixture(AARCH64_CPUINFO);
        let linked = scan.lane.path("linked");
        new_dir(&linked);
        symlink(&linked, &scan.evidence).unwrap();
        let mut command = scan.command(&scan.root);
        if relative {
            command.env("EVIDENCE", "../evidence");
        }
        let step = scan.lane.run(command);
        assert_eq!(step.code, Some(2), "{step:?}");
        assert!(
            step.stderr
                .starts_with("barriers: the evidence path is a symbolic link"),
            "{step:?}"
        );
        assert_eq!(fs::read_dir(&linked).unwrap().count(), 0, "{step:?}");
    }
}
