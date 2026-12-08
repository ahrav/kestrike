use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::Command;

use kestrike_tools::python::hexdigest;

use super::*;
use crate::pre_push_checks::push::Run;
use crate::restart::{executable, shell_word};
use crate::rust_lane::{cancel::cancel, own_path};
use crate::rust_lane_hosts::uname;
use crate::rust_lane_workflows::workflow::lane_commands;

const COPIED: &[&str] = &[
    SCRIPT,
    INVENTORY,
    "scripts/test-registry.json",
    "scripts/select-tests.py",
    "verification/obligations.json",
    "verification/asan/measurement.json",
    "crates/spdk-sys/native/install.sh",
    "crates/spdk-sys/native/patches",
    GENERATED,
];
pub(super) const ARCHIVES: [&str; 2] = ["libspdk_nvme.a", "librte_eal.a"];

pub(super) struct Fixture {
    pub lane: Lane,
    pub root: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        let lane = Lane::new();
        let root = lane.path("top");
        let mut listing = lane.command("git");
        listing
            .args(["ls-files", "-z", "--"])
            .args(COPIED)
            .current_dir(top());
        let output = crate::restart::bounded(listing, LIMIT);
        assert!(output.status.success(), "{output:?}");
        for path in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
        {
            let path = Path::new(OsStr::from_bytes(path));
            let to = root.join(path);
            made(to.parent().unwrap());
            fs::copy(top().join(path), &to)
                .unwrap_or_else(|error| panic!("{}: {error}", to.display()));
        }
        let launcher = format!(
            concat!(
                "#!/usr/bin/env bash\nset -eu\n",
                "case \"${{1:-}} ${{2:-}}\" in\n",
                "  'qualified-envelope minutes')\n",
                "    case ${{STUB_ASAN_MINUTES:-}} in\n",
                "      unmeasured) echo 'qualified-envelope: the measurement lacks build_failover_seconds: the build-failover step is unmeasured and has no deadline' >&2; exit 1 ;;\n",
                "      17) echo 17; exit 0 ;;\n",
                "    esac ;;\n",
                "  'qualified-envelope asan')\n",
                "    if [ \"${{STUB_ASAN_ENVELOPE:-}}\" = refused ]; then echo 'qualified-envelope: a stub refusal' >&2; exit 1; fi ;;\n",
                "esac\n",
                "exec {} \"$(pwd -P)\" \"$@\"\n",
            ),
            shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools"))),
        );
        new_file(&root.join("scripts/tool.sh"), launcher.as_bytes());
        uname(&lane.bin(), "x86_64");
        made(&lane.path("home"));
        Self { lane, root }
    }

    pub fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        let path = self.lane.path(name);
        made(path.parent().unwrap());
        new_file(&path, bytes.as_ref());
    }

    pub fn native(&self, sanitized: bool, instrumented: bool) {
        self.native_with("x86-64-v2", &ARCHIVES, sanitized, instrumented, None);
    }

    pub fn native_with(
        &self,
        march: &str,
        archives: &[&str],
        sanitized: bool,
        instrumented: bool,
        first_flag: Option<&str>,
    ) {
        self.write("install/include/spdk/version.h", "#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n#define SPDK_VERSION_PATCH 1\n");
        self.write(
            "install/include/spdk/config.h",
            format!("#define SPDK_CONFIG_ARCH {march}\n#undef SPDK_CONFIG_ASAN\n"),
        );
        self.write(
            "install/include/rte_build_config.h",
            format!("#define RTE_MACHINE {march}\n"),
        );
        made(&self.lane.path("install/lib"));
        let mut source = String::from("int x;\nint f(int *p) { return p[1]; }\n");
        if instrumented {
            for id in 0..8000 {
                writeln!(source, "extern int zz_{id}(void);").unwrap();
            }
            source.push_str("int many(void) { int s = 0;\n");
            for id in 0..8000 {
                writeln!(source, "s += zz_{id}();").unwrap();
            }
            source.push_str("return s; }");
        }
        self.write("install/x.c", source);
        let mut cc = self.lane.command("cc");
        cc.current_dir(self.lane.path("install"));
        if instrumented {
            cc.arg("-fsanitize=address");
        }
        cc.args(["-c", "x.c", "-o", "x.o"]);
        success(&self.lane.run(cc));
        for archive in archives {
            let mut ar = self.lane.command("ar");
            ar.current_dir(self.lane.path("install"));
            ar.args(["rcs", &format!("lib/{archive}"), "x.o"]);
            success(&self.lane.run(ar));
        }
        self.pkg_config(march, sanitized, first_flag);
    }

    fn pkg_config(&self, march: &str, sanitized: bool, first_flag: Option<&str>) {
        let root = self.lane.path("install/include");
        let lib = self.lane.path("install/lib");
        let (root, lib) = (root.to_str().unwrap(), lib.to_str().unwrap());
        assert_eq!(
            shell_word(Path::new(root)),
            root,
            "pkg-config prints a bare path"
        );
        let include = format!("-I{root}");
        let first = first_flag.unwrap_or(&include);
        let asan = if sanitized { " -lasan" } else { "" };
        let stub = format!(
            concat!(
                "#!/usr/bin/env bash\n",
                "[ \"$PKG_CONFIG_LIBDIR\" = \"$SPDK_PKG_CONFIG_PATH\" ] || exit 1\n",
                "case \" $* \" in\n",
                "  *' --variable=includedir spdk_nvme '*) ;;\n",
                "  *' --variable=includedir libdpdk '*) echo {0} ;;\n",
                "  *' --variable=libdir '*) echo {1} ;;\n",
                "  *' --cflags '*) echo '{3} -include rte_config.h -march={4} -mrtm ' ;;\n",
                "  *' --static --libs libdpdk '*) echo '-L{1} -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive{2} -lm' ;;\n",
                "  *) echo 25.03.0 ;;\nesac\n",
            ),
            shell_word(Path::new(root)),
            shell_word(Path::new(lib)),
            asan,
            first,
            march,
        );
        executable(&self.lane.bin().join("pkg-config"), &stub);
    }

    pub fn archives_digest(&self) -> String {
        let mut sum = self.lane.command("sha256sum");
        sum.args(ARCHIVES)
            .env("LC_ALL", "C")
            .current_dir(self.lane.path("install/lib"));
        let ran = self.lane.run(sum);
        success(&ran);
        hexdigest(ran.stdout.as_bytes())
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = self.lane.lane(&self.root, Path::new(SCRIPT), args);
        command
            .env("HOME", self.lane.path("home"))
            .env("RUNNER_TEMP", self.lane.path("tmp"));
        command
    }

    pub fn credit(&self, job: &str, expected: i32, env: &[(&str, OsString)]) -> Value {
        let workflow = workflow_jobs(&read(WORKFLOW));
        let section = workflow
            .get(job)
            .split_once("\n      - name: Obligation receipt and credit\n")
            .expect("the workflow names its credit step")
            .1;
        let steps = run_values(section.split("\n      - ").next().unwrap());
        assert_eq!(steps.len(), 1, "one workflow credit step for {job}");
        let step = steps[0]
            .strip_suffix("--evidence evidence")
            .expect("the workflow passes its evidence path last");
        let mut command = self.lane.command("bash");
        command
            .args(["-c", &format!("{step}--evidence \"$EVIDENCE\"")])
            .current_dir(top())
            .envs(env.iter().cloned())
            .env("PATH", own_path());
        let ran = self.lane.run_within(command, TWO_MINUTES);
        assert_eq!(ran.code, Some(expected), "credit: {ran:?}");
        let credit = parsed(&ran.stdout);
        assert_eq!(
            number(&credit, "code"),
            usize::try_from(expected).unwrap(),
            "{credit:?}"
        );
        credit
    }

    pub fn summarized(&self, job: &str) -> String {
        let mut command = self.lane.lane(top(), Path::new(SCRIPT), &["summary", job]);
        command.env("HOME", self.lane.path("home"));
        success(&self.lane.run(command));
        self.lane.read("summary.md")
    }

    pub fn cancel(&self, job: &str, env: &[(&str, OsString)]) -> String {
        let workflow = read(WORKFLOW);
        let commands = lane_commands(&workflow);
        let mut env = env.to_vec();
        env.extend([
            ("HOME", self.lane.path("home").into()),
            ("RUNNER_TEMP", self.lane.path("tmp").into()),
        ]);
        let borrowed: Vec<_> = env
            .iter()
            .map(|(key, value)| (*key, value.as_os_str()))
            .collect();
        assert_eq!(
            cancel(&self.lane, job, commands.get(job), &self.root, &borrowed),
            []
        );
        assert_eq!(self.lane.read("evidence/exit.txt"), "143\n");
        let pins = self.lane.read("evidence/pins.txt");
        contains(&pins, "rustc 1.99.0");
        pins
    }
}

pub(super) fn made(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(super) fn success(run: &Run) {
    assert_eq!(run.code, Some(0), "{run:?}");
}

pub(super) fn refusal_codes(credit: &Value, expected: &[&str], case: &str) {
    use std::collections::BTreeSet;
    let codes: BTreeSet<_> = array(member(credit, "refusals"))
        .iter()
        .map(|row| string(row, "code"))
        .collect();
    assert_eq!(
        codes,
        expected.iter().copied().collect(),
        "{case}: {credit:?}"
    );
}
