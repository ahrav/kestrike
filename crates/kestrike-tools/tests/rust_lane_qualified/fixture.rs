use std::fmt::Write;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::Value;

use crate::pre_push_checks::push::{Run, top};
use crate::restart::{executable, shell_word};
use crate::rust_lane::Lane;
use crate::rust_lane::receipt::{credit, items, member, parsed, string, words};
use crate::rust_lane_hosts::{new_dir, new_file};
use crate::rust_lane_workflows::workflow::read;

static FIXTURES: LazyLock<Value> = LazyLock::new(|| parsed(include_str!("fixtures.json")));
static WITNESSES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let recorded = read("crates/kestrike-tools/src/selector/pattern_recorded.json");
    words(member(&parsed(&recorded), "lines"))
});

#[derive(Clone, Copy)]
pub(super) enum Output {
    Passing,
    Zero,
    Cut,
    Failed,
    Bare,
    Capped,
}

pub(super) struct Fixture<'a> {
    pub(super) lane: Lane,
    pub(super) home: PathBuf,
    pub(super) selection: Vec<String>,
    job: &'a str,
    target: String,
    listed: Vec<String>,
    ignored: Vec<String>,
}

impl<'a> Fixture<'a> {
    pub(super) fn new(job: &'a str) -> Self {
        let lane = Lane::new();
        for child in ["scripts", "verification", "crates", ".github", "Cargo.toml"] {
            symlink(top().join(child), lane.path(child))
                .unwrap_or_else(|error| panic!("{child}: {error}"));
        }
        let lock = fs::read(top().join("Cargo.lock")).expect("read the workspace lock");
        new_file(&lane.path("Cargo.lock"), &lock);
        let home = lane.path("home");
        new_dir(&home);
        native(&lane);
        let inventory = parsed(&read("scripts/test-inventory.json"));
        let spec = member(member(&inventory, "qualified"), job);
        let selection: Vec<_> = items(member(spec, "rows"))
            .iter()
            .flat_map(|row| words(member(row, "tests")))
            .collect();
        let target = string(member(spec, "target"));
        let registry = parsed(&read("scripts/test-registry.json"));
        let ignored: Vec<_> = items(member(&registry, "rows"))
            .iter()
            .filter(|row| {
                string(member(row, "cfg")) == "ordinary" && string(member(row, "target")) == target
            })
            .map(|row| string(member(row, "id")))
            .collect();
        let mut listed = if member(spec, "ignored") == &Value::Bool(true) {
            vec![]
        } else {
            selection.clone()
        };
        listed.push("filler::an_unselected_case".into());
        listed.extend(ignored.iter().cloned());
        Self {
            lane,
            home,
            selection,
            job,
            target,
            listed,
            ignored,
        }
    }

    fn expected(&self, field: &str) -> &'static Value {
        member(member(&FIXTURES, self.job), field)
    }

    pub(super) fn obligations(&self) -> Vec<String> {
        words(self.expected("obligations"))
    }
    pub(super) fn command(&self) -> String {
        string(self.expected("command"))
    }
    pub(super) fn title(&self) -> String {
        string(self.expected("title"))
    }

    fn listing(header: &str, names: &[String]) -> String {
        let mut listed = format!("{header}\n");
        for name in names {
            writeln!(listed, "{name}: test").unwrap();
        }
        writeln!(listed, "\n{} tests, 0 benchmarks", names.len()).unwrap();
        listed
    }

    fn outcomes(&self, witnesses: bool) -> String {
        let Value::Object(placed) = self.expected("witnesses") else {
            panic!("case witness table")
        };
        let mut out = String::new();
        for test in &self.selection {
            let lines = if witnesses {
                placed.get(test).map(witness_lines).unwrap_or_default()
            } else {
                vec![]
            };
            if self.target == "net_unit" && !lines.is_empty() {
                write!(out, "test {test} ... ").unwrap();
                for line in lines {
                    writeln!(out, "{line}").unwrap();
                }
                out.push_str("ok\n");
            } else {
                for line in lines {
                    writeln!(out, "{line}").unwrap();
                }
                writeln!(out, "test {test} ... ok").unwrap();
            }
        }
        out
    }
    fn output(&self, kind: Output, header: &str) -> String {
        let passed = self.selection.len();
        let filtered = self
            .listed
            .len()
            .checked_sub(passed)
            .expect("selected IDs are listed");
        match kind {
            Output::Zero => format!(
                "{header}\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n"
            ),
            Output::Cut => format!("{header}\n\nrunning 1 test\nlong-run: churn: seed 10\n"),
            Output::Failed => format!(
                concat!(
                    "{}\n\nrunning 3 tests\ntest long_run::the_long_run_gate_passes ... FAILED\n",
                    "test scaled::every_seed_passes_on_one_engine_each ... ok\n",
                    "test scaled::every_larger_geometry_passes_on_one_engine_each ... ok\n\n",
                    "test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; {} filtered out; finished in 0.00s\n"
                ),
                header, filtered
            ),
            Output::Passing | Output::Bare | Output::Capped => {
                let lines = if matches!(kind, Output::Capped) {
                    "serve-search-shallow: Incomplete Totals { alphabet: 12, depth: 5 }\n"
                } else {
                    ""
                };
                let outcomes = self.outcomes(matches!(kind, Output::Passing));
                format!(
                    "{header}\n\nrunning {passed} tests\n{lines}{outcomes}\ntest result: ok. {passed} passed; 0 failed; 0 ignored; 0 measured; {filtered} filtered out; finished in 0.00s\n"
                )
            }
        }
    }

    pub(super) fn run(&self, kind: Output, exit: u32) -> (Run, Value) {
        let lane = &self.lane;
        let header = string(self.expected("header"));
        let stubs = [
            (
                "STUB_LIST",
                "stub-list.txt",
                Self::listing(&header, &self.listed),
            ),
            (
                "STUB_IGNORED",
                "stub-ignored.txt",
                Self::listing(&header, &self.ignored),
            ),
            ("STUB_RUN", "stub-run.txt", self.output(kind, &header)),
        ];
        let mut command = lane.lane(lane.dir(), Path::new("scripts/rust-lane.sh"), &[self.job]);
        for (name, file, contents) in stubs {
            let path = lane.path(file);
            new_file(&path, contents.as_bytes());
            command.env(name, path);
        }
        command
            .env("HOME", &self.home)
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env("STUB_RUN_EXIT", exit.to_string())
            .env("STUB_ENV", lane.path("cargo-calls.txt"))
            .env("STUB_ENV_DUMP", lane.path("cargo-env.txt"));
        let step = lane.run_within(command, Duration::from_secs(120));
        (step, credit(lane, lane.dir(), self.job))
    }

    pub(super) fn summary(&self) -> String {
        let lane = &self.lane;
        let step = lane.run(lane.lane(
            lane.dir(),
            Path::new("scripts/rust-lane.sh"),
            &["summary", self.job],
        ));
        assert_eq!(step.code, Some(0), "{step:?}");
        lane.read("summary.md")
    }
}

fn witness_lines(spans: &Value) -> Vec<&'static str> {
    items(spans)
        .iter()
        .flat_map(|span| {
            let [Value::Integer(first), Value::Integer(end)] = items(span) else {
                panic!("witness span: {span:?}")
            };
            let first: usize = first.to_string().parse().expect("first line index");
            let end: usize = end.to_string().parse().expect("exclusive end line index");
            assert!(first < end, "empty witness span: {span:?}");
            WITNESSES[first..end].iter().map(String::as_str)
        })
        .collect()
}

fn native(lane: &Lane) {
    let include = lane.path("install/include");
    let lib = lane.path("install/lib");
    for relative in [
        "install",
        "install/include",
        "install/include/spdk",
        "install/lib",
    ] {
        new_dir(&lane.path(relative));
    }
    new_file(&include.join("spdk/version.h"), b"#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n#define SPDK_VERSION_PATCH 1\n");
    new_file(
        &include.join("spdk/config.h"),
        b"#define SPDK_CONFIG_ARCH x86-64-v2\n#undef SPDK_CONFIG_ASAN\n",
    );
    new_file(
        &include.join("rte_build_config.h"),
        b"#define RTE_MACHINE x86-64-v2\n",
    );
    let install = lane.path("install");
    new_file(
        &install.join("x.c"),
        b"int x;\nint f(int *p) { return p[1]; }\n",
    );
    let mut cc = lane.command("cc");
    cc.current_dir(&install).args(["-c", "x.c", "-o", "x.o"]);
    let compiled = lane.run(cc);
    assert_eq!(compiled.code, Some(0), "{compiled:?}");
    for archive in ["libspdk_nvme.a", "librte_eal.a"] {
        let mut ar = lane.command("ar");
        ar.current_dir(&install)
            .args(["rcs"])
            .arg(lib.join(archive))
            .arg("x.o");
        let archived = lane.run(ar);
        assert_eq!(archived.code, Some(0), "{archived:?}");
    }
    let include = shell_word(&include);
    let lib = shell_word(&lib);
    let script = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "[ \"$PKG_CONFIG_LIBDIR\" = \"$SPDK_PKG_CONFIG_PATH\" ] || exit 1\n",
            "case \" $* \" in\n",
            "  *' --variable=includedir spdk_nvme '*) ;;\n",
            "  *' --variable=includedir libdpdk '*) echo {} ;;\n",
            "  *' --variable=libdir '*) echo {} ;;\n",
            "  *' --cflags '*) echo -I{}' -include rte_config.h -march=x86-64-v2 -mrtm ' ;;\n",
            "  *' --static --libs libdpdk '*) echo -L{}'/lib -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive -lm' ;;\n",
            "  *) echo 25.03.0 ;;\nesac\n",
        ),
        include,
        lib,
        include,
        shell_word(&install)
    );
    executable(&lane.bin().join("pkg-config"), &script);
}
