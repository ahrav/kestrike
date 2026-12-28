use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{self, Value};

use crate::pre_push_checks::push::top;
use crate::restart::{executable, shell_word};
use crate::rust_lane::fixture::{copy_with_cpu, git_env};
use crate::rust_lane::{Lane, led_by};
use crate::rust_lane_hosts::{AARCH64_CPUINFO, native_pins, new_dir, new_file, uname};

pub(crate) const LLVM: &str = "LLVM (http://llvm.org/):\n  LLVM version 22.1.8\n";
pub(crate) const X86_CPUINFO: &str = "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Intel(R) Xeon(R) Platinum 8375C CPU @ 2.90GHz\n";
pub(crate) const TEST_PROFILE: &str = r#"{"opt_level": "1", "debuginfo": "line-tables-only", "debug_assertions": true, "overflow_checks": true, "test": true}"#;
const RELEASE_PROFILE: &str = r#"{"opt_level": "3", "debuginfo": 0, "debug_assertions": false, "overflow_checks": false, "test": true}"#;
const LSE: &str = "previous=; for argument; do [ \"$previous $argument\" != '-C target-feature=+lse' ] || echo 'target_feature=\"lse\"'; previous=$argument; done";

pub(crate) struct Scan {
    pub lane: Lane,
    pub root: PathBuf,
    pub evidence: PathBuf,
    pub exe: PathBuf,
    ci: (&'static str, &'static str, &'static str),
    /// A scratch directory that holds the include root that the stand-in `pkg-config` prints:
    /// the name of the scan's own directory holds spaces, and the lane reads an install's
    /// include root as one word of `pkg-config`'s answer.
    _pins: crate::scratch_support::Own,
}

enum Inspection<'a> {
    Barriers { demangler: &'a str },
    TagComparison { job: &'static str, objdump: &'a str },
}

impl Scan {
    pub(crate) fn barriers(cpuinfo: &str, demangler: &str, aliased: bool) -> Self {
        Self::new(
            cpuinfo,
            "aarch64",
            Inspection::Barriers { demangler },
            aliased,
        )
    }

    pub(crate) fn tag_comparison(job: &'static str, machine: &str, objdump: &str) -> Self {
        let cpuinfo = if machine == "aarch64" {
            AARCH64_CPUINFO
        } else {
            X86_CPUINFO
        };
        Self::new(
            cpuinfo,
            machine,
            Inspection::TagComparison { job, objdump },
            false,
        )
    }

    fn new(cpuinfo: &str, machine: &str, inspection: Inspection<'_>, aliased: bool) -> Self {
        let lane = Lane::new_named("rust lane scan-");
        let parent = if aliased {
            lane.path("actual")
        } else {
            lane.dir().to_owned()
        };
        if aliased {
            new_dir(&parent);
        }
        let root = parent.join("root");
        let evidence = parent.join("evidence");
        copy_with_cpu(&lane, &root, cpuinfo, &[]);
        let pins = crate::scratch_support::Own::new();
        native_pins(&pins.0, &lane.bin());
        uname(&lane.bin(), machine);
        symlink(top().join("verification"), root.join("verification")).unwrap();
        symlink(lane.bin(), root.join("scan-bin")).unwrap();
        let (ci, demangler) = match inspection {
            Inspection::Barriers { demangler } => (("barriers", "4242", "2"), demangler),
            Inspection::TagComparison { job, .. } => ((job, "4243", "1"), LLVM),
        };
        executable(
            &root.join("scripts/tool.sh"),
            &format!(
                "#!/usr/bin/env bash\nexec {} {} \"$@\"\n",
                shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools"))),
                shell_word(top())
            ),
        );
        let tag = matches!(inspection, Inspection::TagComparison { .. });
        let exe = lane.path(if tag {
            "kestrike-0000000000000002"
        } else {
            "kestrike-0000000000000001"
        });
        let callers = if tag {
            1
        } else {
            let manifest =
                fs::read_to_string(top().join("verification/barriers/expected.json")).unwrap();
            let expected = json::parse_unique(&manifest).unwrap();
            let Some(Value::Array(callers)) = field(&expected, "callers") else {
                panic!("the barrier manifest names its callers")
            };
            callers.len()
        };
        executable(
            &exe,
            &format!(
                "#!/usr/bin/env bash\necho 'test result: ok. {callers} passed; 0 failed; 0 ignored; 0 measured; 900 filtered out; finished in 0.01s'\n"
            ),
        );
        let artifact = |exe: &Value, profile: &str| {
            format!(
                r#"{{"reason": "compiler-artifact", "executable": {}, "profile": {profile}, "target": {{"name": "kestrike", "kind": ["lib"]}}}}"#,
                json::text(exe)
            )
        };
        let mut build = String::new();
        if !tag {
            build.push_str(&artifact(
                &Value::Null,
                &TEST_PROFILE.replace("\"test\": true", "\"test\": false"),
            ));
            build.push('\n');
        }
        build.push_str(&artifact(
            &string(exe.to_str().unwrap()),
            if tag { RELEASE_PROFILE } else { TEST_PROFILE },
        ));
        build.push_str("\n{\"reason\": \"build-finished\", \"success\": true}\n");
        new_file(&lane.path("build.json"), build.as_bytes());
        let features = if tag {
            "'target_feature=\"neon\"' 'target_feature=\"aes\"'"
        } else {
            "'target_arch=\"aarch64\"' 'target_feature=\"neon\"'"
        };
        executable(
            &lane.bin().join("rustc"),
            &format!(
                "#!/usr/bin/env bash\ncase \" $* \" in\n  *' --print cfg '*) printf '%s\\n' {features}\n    {LSE} ;;\n  *) echo \"rustc ${{1#+}} (stub)\" ;;\nesac\n"
            ),
        );
        version_tool(&lane, "llvm-cxxfilt-22", demangler, "exec cat");
        if let Inspection::TagComparison { objdump, .. } = inspection {
            version_tool(&lane, "llvm-objdump-22", objdump, "exit 3");
        }
        Self {
            lane,
            root,
            evidence,
            exe,
            ci,
            _pins: pins,
        }
    }

    pub(crate) fn command(&self, start: &Path) -> Command {
        let (kind, run, attempt) = self.ci;
        let mut command = self
            .lane
            .lane(start, Path::new("scripts/rust-lane.sh"), &[kind]);
        git_env(&mut command);
        command
            .env("PATH", led_by(Path::new("./scan-bin")))
            .env("HOME", self.lane.path("home"))
            .env("EVIDENCE", &self.evidence)
            .env("STUB_RUN", self.lane.path("build.json"))
            .env("STUB_ENV_DUMP", self.lane.path("cargo-env.txt"))
            .env("GITHUB_RUN_ID", run)
            .env("GITHUB_RUN_ATTEMPT", attempt)
            .env("GITHUB_JOB", kind)
            .env("CARGO_ENCODED_RUSTFLAGS", "-Ctarget-feature=-lse");
        command
    }
}

fn version_tool(lane: &Lane, name: &str, version: &str, otherwise: &str) {
    let version = shell_word(Path::new(version));
    executable(
        &lane.bin().join(name),
        &format!(
            "#!/usr/bin/env bash\n[ \"$*\" != --version ] || {{ printf '%s' {version}; exit 0; }}\n{otherwise}\n"
        ),
    );
}

#[track_caller]
pub(crate) fn document(lane: &Lane, path: &Path) -> Value {
    json::parse_unique(&lane.read_path(path))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[track_caller]
pub(crate) fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Object(object) = value else {
        panic!("expected an object, got {value:?}")
    };
    object.get(key)
}

pub(crate) fn string(value: &str) -> Value {
    Value::String(value.into())
}

pub(crate) fn build_env(scan: &Scan) -> BTreeMap<String, String> {
    scan.lane
        .read("cargo-env.txt")
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.into(), value.into()))
        .collect()
}
