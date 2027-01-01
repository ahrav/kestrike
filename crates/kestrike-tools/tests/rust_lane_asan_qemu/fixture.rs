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
use crate::rust_lane::{ASKED_OVER, asked_over, cancel::cancel, receipt::credit_command};
use crate::rust_lane_hosts::uname;
use crate::rust_lane_workflows::workflow::job_lane_commands;

const COPIED: &[&str] = &[
    SCRIPT,
    INVENTORY,
    "scripts/test-registry.json",
    "verification/obligations.json",
    "verification/asan/measurement.json",
    "crates/spdk-sys/native/install.sh",
    "crates/spdk-sys/native/patches",
    GENERATED,
];
pub(super) const ARCHIVES: [&str; 2] = ["libspdk_nvme.a", "librte_eal.a"];
pub(super) const BUNDLED: [&str; 3] = [ARCHIVES[0], ARCHIVES[1], "libisal.a"];

pub(super) struct Fixture {
    pub lane: Lane,
    pub root: PathBuf,
    machine: &'static str,
}

#[test]
fn the_native_launcher_uses_its_fixture_when_cdpath_names_another_scripts_directory() {
    let fx = Fixture::new();
    made(&fx.lane.path("shadow/scripts"));
    let mut command = fx.lane.command("bash");
    command
        .args([
            "scripts/tool.sh",
            "qualified-envelope",
            "minutes",
            "asan",
            "build-failover",
        ])
        .current_dir(&fx.root)
        .env("CDPATH", fx.lane.path("shadow"));
    let ran = fx.lane.run(command);
    assert_eq!(
        (ran.code, ran.stdout.as_str()),
        (Some(0), "65\n"),
        "{ran:?}"
    );
}

impl Fixture {
    pub fn new() -> Self {
        Self::on("x86_64")
    }

    pub fn on(machine: &'static str) -> Self {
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
            "#!/usr/bin/env bash\nset -eu\ntop=$(CDPATH= cd -P -- \"${{BASH_SOURCE[0]%/*}}/..\" && pwd -P)\nexec {} \"$top\" \"$@\"\n",
            shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools"))),
        );
        new_file(&root.join("scripts/tool.sh"), launcher.as_bytes());
        std::os::unix::fs::symlink(top().join("scripts"), lane.path("scripts"))
            .expect("link the verifier scripts beside the lane evidence");
        uname(&lane.bin(), machine);
        made(&lane.path("home"));
        Self {
            lane,
            root,
            machine,
        }
    }

    pub fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        write_at(&self.lane, name, bytes);
    }

    pub fn native(&self, sanitized: bool, instrumented: bool) {
        let core = if self.machine == "aarch64" {
            "neoverse-v2"
        } else {
            "x86-64-v2"
        };
        self.native_with(core, &ARCHIVES, sanitized, instrumented, None);
    }

    pub fn runtime(&self) -> String {
        format!(
            "sysroot/lib/rustlib/{}-unknown-linux-gnu/lib/librustc-nightly_rt.asan.a",
            self.machine
        )
    }

    pub fn native_with(
        &self,
        march: &str,
        archives: &[&str],
        sanitized: bool,
        instrumented: bool,
        first_flag: Option<&str>,
    ) {
        Self::install(
            &self.lane,
            march,
            archives,
            sanitized,
            instrumented,
            first_flag,
        );
    }

    fn install(
        lane: &Lane,
        march: &str,
        archives: &[&str],
        sanitized: bool,
        instrumented: bool,
        first_flag: Option<&str>,
    ) {
        write_at(
            lane,
            "install/include/spdk/version.h",
            "#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n#define SPDK_VERSION_PATCH 1\n",
        );
        write_at(
            lane,
            "install/include/spdk/config.h",
            format!("#define SPDK_CONFIG_ARCH {march}\n#undef SPDK_CONFIG_ASAN\n"),
        );
        write_at(
            lane,
            "install/include/rte_build_config.h",
            format!("#define RTE_MACHINE {march}\n"),
        );
        made(&lane.path("install/lib"));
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
        write_at(lane, "install/x.c", source);
        let mut cc = lane.command("cc");
        cc.current_dir(lane.path("install"));
        if instrumented {
            cc.arg("-fsanitize=address");
        }
        cc.args(["-c", "x.c", "-o", "x.o"]);
        success(&lane.run(cc));
        for archive in archives {
            let mut ar = lane.command("ar");
            ar.current_dir(lane.path("install"));
            ar.args(["rcs", &format!("lib/{archive}"), "x.o"]);
            success(&lane.run(ar));
        }
        Self::pkg_config(lane, march, sanitized, first_flag);
    }

    fn pkg_config(lane: &Lane, march: &str, sanitized: bool, first_flag: Option<&str>) {
        let root = lane.path("install/include");
        let lib = lane.path("install/lib");
        let (root, lib) = (root.to_str().unwrap(), lib.to_str().unwrap());
        assert_eq!(
            shell_word(Path::new(root)),
            root,
            "pkg-config prints a bare path"
        );
        let include = format!("-I{root}");
        let first = first_flag.unwrap_or(&include);
        let asan = if sanitized { " -lasan" } else { "" };
        let core = if march.starts_with("neoverse") {
            format!("-mcpu={march}")
        } else {
            format!("-march={march} -mrtm")
        };
        let stub = format!(
            concat!(
                "#!/usr/bin/env bash\n",
                "{5}",
                "case \" $* \" in\n",
                "  *' --variable=includedir spdk_nvme '*) ;;\n",
                "  *' --variable=includedir libdpdk '*) echo {0} ;;\n",
                "  *' --variable=libdir '*) echo {1} ;;\n",
                "  *' --cflags '*) echo '{3} -include rte_config.h {4} ' ;;\n",
                "  *' --static --libs libdpdk '*) echo '-L{1} -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive{2} -lasan2 -lm' ;;\n",
                "  *) echo 25.03.0 ;;\nesac\n",
            ),
            shell_word(Path::new(root)),
            shell_word(Path::new(lib)),
            asan,
            first,
            core,
            ASKED_OVER,
        );
        executable(&lane.bin().join("pkg-config"), &stub);
        // Every step but `qemu` asks over the lane's own `SPDK_PKG_CONFIG_PATH`, also a step that
        // another fixture starts over this install.
        asked_over(lane, &lane.path("pkgconfig"));
        // The lane takes an install as an ASan install by the words of the answer alone. This
        // `grep` fails the lookup of `-lasan` as a whole line, with status 2, and hands every
        // other search to the program behind its own directory, so a lane that asked a `grep`
        // for the word would take a sanitized install for an ordinary one.
        let grep = concat!(
            "#!/usr/bin/env bash\n",
            "[ \"$*\" != '-qxF -- -lasan' ] || exit 2\n",
            "own=${0%/*}\n",
            "rest=:$PATH:\n",
            "rest=${rest//:$own:/:}\n",
            "rest=${rest#:}\n",
            "PATH=${rest%:} exec grep \"$@\"\n",
        );
        executable(&lane.bin().join("grep"), grep);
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

    pub fn rows(&self) -> String {
        let lib = self.lane.path("install/lib");
        let mut names: Vec<String> = fs::read_dir(&lib)
            .unwrap_or_else(|error| panic!("{}: {error}", lib.display()))
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".a"))
            .collect();
        names.sort_unstable();
        let mut sum = self.lane.command("sha256sum");
        sum.args(&names).env("LC_ALL", "C").current_dir(&lib);
        let ran = self.lane.run(sum);
        success(&ran);
        ran.stdout
            .lines()
            .map(|line| format!("Archive: {line}\n"))
            .collect()
    }

    pub fn rows_digest(&self) -> String {
        hexdigest(self.rows().as_bytes())
    }

    /// After this call, the fixture's launcher copies `rows` over the lane's
    /// `native-archive-rows.txt` ahead of each tool start whose first two words are `words`.
    pub fn replace_rows_before(&self, words: &str, rows: &str) {
        self.write("other-rows.txt", rows);
        self.copy_before(
            words,
            &self.lane.path("other-rows.txt"),
            &self.lane.path("evidence/native-archive-rows.txt"),
        );
    }

    /// After this call, the fixture's launcher copies `from` over `to` ahead of each tool start
    /// for which `$1 ${2-} ` starts with `words` followed by a space.
    pub fn copy_before(&self, words: &str, from: &Path, to: &Path) {
        let launcher = self.root.join("scripts/tool.sh");
        let hook = format!(
            "case \"$1 ${{2-}} \" in {}' '*) cp -- {} {} ;; esac\nexec ",
            shell_word(Path::new(words)),
            shell_word(from),
            shell_word(to),
        );
        replaced(
            &launcher,
            file(&launcher).replacen("exec ", &hook, 1).as_bytes(),
        );
    }

    pub fn rebuild(&self, name: &str) {
        write_at(&self.lane, "install/y.c", "int y;\n");
        let mut cc = self.lane.command("cc");
        cc.current_dir(self.lane.path("install"));
        cc.args(["-c", "y.c", "-o", "y.o"]);
        success(&self.lane.run(cc));
        let mut ar = self.lane.command("ar");
        ar.current_dir(self.lane.path("install"));
        ar.args(["rcs", &format!("lib/{name}"), "y.o"]);
        success(&self.lane.run(ar));
    }

    /// Names to the stand-in `pkg-config` the metadata directory that the step `step` asks over:
    /// the `qemu` step asks over the install its artifact reference names, and every other step
    /// over the lane's `SPDK_PKG_CONFIG_PATH`.
    fn asked(&self, step: &str) {
        let over = match step {
            "qemu" => "install/lib/pkgconfig",
            _ => "pkgconfig",
        };
        asked_over(&self.lane, &self.lane.path(over));
    }

    pub fn command(&self, args: &[&str]) -> Command {
        self.asked(args[0]);
        let mut command = self.lane.lane(&self.root, Path::new(SCRIPT), args);
        command
            .env("HOME", self.lane.path("home"))
            .env("RUNNER_TEMP", self.lane.path("tmp"))
            .envs(source_pins());
        command
    }

    pub fn credit(&self, job: &str, expected: i32, env: &[(&str, OsString)]) -> Value {
        let command = credit_command(&self.lane, job, env);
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
        self.asked(job);
        let workflow = read(WORKFLOW);
        let commands = job_lane_commands(&workflow, job)
            .unwrap_or_else(|refusal| panic!("the workflow's lane steps: {refusal}"));
        let mut env = env.to_vec();
        env.extend([
            ("HOME", self.lane.path("home").into()),
            ("RUNNER_TEMP", self.lane.path("tmp").into()),
        ]);
        env.extend(source_pins().map(|(name, commit)| (name, commit.into())));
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

pub(super) fn source_pins() -> [(&'static str, String); 2] {
    let workflow = read(WORKFLOW);
    ["SPDK_COMMIT", "DPDK_COMMIT"].map(|name| {
        let prefix = format!("  {name}: ");
        let mut pinned = workflow
            .lines()
            .filter_map(|line| line.strip_prefix(&prefix));
        let commit = pinned.next().map(str::to_owned);
        assert!(pinned.next().is_none(), "the workflow pins {name} twice");
        (
            name,
            commit.unwrap_or_else(|| panic!("the workflow pins no {name}")),
        )
    })
}

pub(crate) fn install_unsanitized(lane: &Lane) {
    Fixture::install(lane, "x86-64-v2", &ARCHIVES, false, false, None);
}

fn write_at(lane: &Lane, name: &str, bytes: impl AsRef<[u8]>) {
    let path = lane.path(name);
    made(path.parent().unwrap());
    new_file(&path, bytes.as_ref());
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

pub(super) fn replaced(path: &Path, bytes: &[u8]) {
    let staged = path.with_extension("staged");
    new_file(&staged, bytes);
    fs::rename(&staged, path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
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
