//! The fixture runs the lane in its own Git repository.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{self, Value};

use super::role::{RUN, expected_cache};
use crate::pre_push_checks::push::{Run, top};
use crate::restart::executable;
use crate::rust_lane::Lane;
use crate::rust_lane::fixture::{copy_with_cpu, git, git_env, stop_at};
use crate::rust_lane::scan::{field, string};
use crate::rust_lane::tree::{EVIDENCE_LIMIT, Tree, child_access};
use crate::rust_lane_hosts::{AARCH64_CPUINFO, new_file};

pub(super) const SOURCE: &str = "crates/kestrike/src/a";
pub(super) const STORE: &str = "verification/plants";
const SCRIPT: &str = "scripts/rust-lane.sh";

pub(super) type Store = BTreeMap<&'static str, Value>;

pub(super) fn store() -> Store {
    [
        ("r01-caught", json::parse(r#"{"id":"r01-caught","files":["crates/a/src/serve.rs"],"proof":"a::serve_tests::one","expected":["upload"],"miss_cause":{"cause":"workload","evidence":"no run reaches the line"}}"#).unwrap()),
        ("r02-missed", json::parse(r#"{"id":"r02-missed","files":["crates/a/src/serve.rs","crates/a/src/owner.rs"],"proof":"a::owner::tests::two","expected":[],"miss_cause":{"cause":"environment","evidence":"no profile runs the file"}}"#).unwrap()),
    ].into()
}

pub(super) fn updated(record: &Value, changes: &[(&str, Value)]) -> Value {
    let Value::Object(mut record) = record.clone() else {
        panic!("plant record is an object")
    };
    for (key, value) in changes {
        record.insert(*key, value.clone());
    }
    Value::Object(record)
}

pub(super) struct Plants {
    pub(super) lane: Lane,
    pub(super) root: PathBuf,
    pub(super) head: String,
    pub(super) tree: Tree,
    campaign: File,
    store: Store,
}

impl Plants {
    pub(super) fn new(store: &Store, cut: bool) -> Self {
        let cut_run = [("deadline \"${PLANTS_RUN_MINUTES}m\"", "deadline 1")];
        Self::with_swaps(store, if cut { &cut_run } else { &[] })
    }

    pub(super) fn with_swaps(store: &Store, swaps: &[(&str, &str)]) -> Self {
        let lane = Lane::new();
        let root = lane.path("root");
        copy_with_cpu(&lane, &root, AARCH64_CPUINFO, swaps);
        new_file(&root.join("scripts/tool.sh"), LAUNCHER.as_bytes());
        let tree = lane.tree().directory(Path::new("root")).unwrap();
        let path = expected_cache().join("debug/campaign");
        let (parent, leaf) = lane.tree().parent(&path, true).unwrap();
        let campaign = parent.create_held(&leaf, b"").unwrap();
        lane.tree().create(Path::new("cargo-calls"), b"").unwrap();
        let mut result = Self {
            lane,
            root,
            head: String::new(),
            tree,
            campaign,
            store: store.clone(),
        };
        for path in [
            "scripts/verify-receipts.py",
            "scripts/judge-rc11.py",
            "scripts/test-inventory.json",
        ] {
            result.copy_tracked(path);
        }
        for (path, contents) in [
            ("crates/kestrike/src/lib.rs", "mod a;\n"),
            (
                "crates/kestrike/src/a/mod.rs",
                "mod serve_tests;\nmod owner;\n",
            ),
            (
                "crates/kestrike/src/a/serve_tests.rs",
                "#[test]\nfn one() {}\n",
            ),
            (
                "crates/kestrike/src/a/owner.rs",
                "#[cfg(test)]\nmod tests {\n    #[test]\n    fn two() {}\n}\n",
            ),
        ] {
            result.write(path, contents);
        }
        for (name, record) in store {
            result.write(&format!("{STORE}/{name}/plant.json"), &json::text(record));
            result.write(&format!("{STORE}/{name}/plant.patch"), "changed\n");
        }
        result.git(&["init", "--quiet", "--initial-branch=base"]);
        result.head = result.commit("the store");
        result.prepare_tools();
        result
    }

    #[track_caller]
    pub(super) fn git(&self, args: &[&str]) -> String {
        git(&self.lane, &self.root, args)
    }

    #[track_caller]
    pub(super) fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    #[track_caller]
    pub(super) fn copy_tracked(&self, path: &str) {
        let path = Path::new(path);
        let (parent, leaf) = self.tree.parent(path, false).unwrap();
        let bytes = fs::read(top().join(path)).unwrap();
        parent.create(&leaf, &bytes).unwrap();
        assert!(
            parent.bytes(&leaf, EVIDENCE_LIMIT) == bytes,
            "fixture copy of {} differs",
            path.display()
        );
    }

    #[track_caller]
    pub(super) fn write(&self, path: &str, text: &str) {
        let (parent, leaf) = self.tree.parent(Path::new(path), true).unwrap();
        parent.replace(&leaf, text.as_bytes()).unwrap();
    }

    #[track_caller]
    pub(super) fn remove(&self, path: &str) {
        let (parent, leaf) = self.tree.parent(Path::new(path), false).unwrap();
        parent.remove(&leaf).unwrap();
    }

    #[track_caller]
    pub(super) fn append(&self, path: &str, extra: &str) {
        let (parent, leaf) = self.tree.parent(Path::new(path), true).unwrap();
        let mut bytes = parent
            .optional(&leaf, EVIDENCE_LIMIT)
            .unwrap()
            .unwrap_or_default();
        bytes.extend_from_slice(extra.as_bytes());
        parent.replace(&leaf, &bytes).unwrap();
    }

    pub(super) fn bind_role(&self, command: &mut Command) {
        command
            .env("STUB_FIXTURE", self.lane.dir())
            .env("STUB_TREE", self.lane.tree().for_child())
            .env("STUB_CAMPAIGN_FD", child_access(&self.campaign))
            .env("STUB_TEST", std::env::current_exe().unwrap())
            .env("STUB_TEST_CASE", RUN);
    }

    fn prepare_tools(&self) {
        self.lane
            .tree()
            .make_directory(OsStr::new("fallback"))
            .unwrap();
        executable(
            &self.lane.bin().join("cargo"),
            concat!(
                "#!/bin/bash\n",
                "PLANT_LOG=$(printf '%s | target=%s' \"$*\" \"${CARGO_TARGET_DIR:-}\")$'\\n' \\\n",
                "STUB_PLANT_ROLE=build \"$STUB_TEST\" --exact \"$STUB_TEST_CASE\" --nocapture >/dev/null || exit 64\n",
                "exit \"$STUB_BUILD_EXIT\"\n",
            ),
        );
        executable(&self.lane.bin().join("nproc"), "#!/bin/sh\necho 64\n");
        executable(
            &self.lane.bin().join("mktemp"),
            concat!(
                "#!/bin/bash\n[ \"$#\" -eq 2 ] && [ \"$1\" = -d ] || exit 64\n",
                "PLANT_OPERAND=\"$2\" STUB_PLANT_ROLE=allocate \"$STUB_TEST\" --exact \"$STUB_TEST_CASE\" --nocapture 3>&1 >/dev/null || exit 64\n",
            ),
        );
    }

    pub(super) fn score(&self, selected: Option<&[&str]>) -> Value {
        let names: Vec<_> =
            selected.map_or_else(|| self.store.keys().copied().collect(), <[_]>::to_vec);
        let records: Vec<_> = names.iter().enumerate().map(|(index, name)| {
            let result = if index == 0 {
                "\"result\":\"caught\",\"reason\":\"a confirmed violation in upload\"".to_owned()
            } else {
                let cause = json::text(field(&self.store[name], "miss_cause").unwrap());
                format!("\"result\":\"missed\",\"reason\":\"no expected profile; no sweep ran\",\"miss_cause\":{cause}")
            };
            format!("{{\"id\":{},\"proof_exits\":{{\"head\":0,\"plant\":1}},{result}}}", json::text(&string(name)))
        }).collect();
        let selection = selected.map_or(Value::Null, |names| {
            Value::Array(names.iter().map(|name| string(name)).collect())
        });
        json::parse(&format!(
            "{{\"commit\":\"{}\",\"sentence\":\"1 of {} plants at commit {}\",\"plants\":[{}],\"settings\":{{\"campaign_sha256\":\"{}\",\"plants\":{}}}}}",
            self.head, names.len(), self.head, records.join(","), "ab".repeat(32), json::text(&selection),
        )).unwrap()
    }

    pub(super) fn due(&self, base: &[&str]) -> Run {
        let mut words = vec!["plants-due"];
        words.extend_from_slice(base);
        let mut command = self.lane.lane(&self.root, Path::new(SCRIPT), &words);
        git_env(&mut command);
        command
            .env("GIT_CEILING_DIRECTORIES", self.lane.dir())
            .env_remove("STABLE");
        self.lane.run(command)
    }

    #[track_caller]
    pub(super) fn run(&self, score: Option<&Value>, settings: Settings<'_>) -> PlantRun<'_> {
        if self
            .lane
            .tree()
            .optional(Path::new("allocated"), EVIDENCE_LIMIT)
            .unwrap()
            .is_some()
        {
            self.lane.tree().remove(Path::new("allocated")).unwrap();
        }
        let mut words = vec!["plants"];
        words.extend_from_slice(settings.ids);
        let mut command = self.lane.lane(&self.root, Path::new(SCRIPT), &words);
        git_env(&mut command);
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"PLANTS_") {
                command.env_remove(key);
            }
        }
        let evidence = settings
            .evidence
            .map_or_else(|| self.lane.path("evidence"), Path::to_path_buf);
        assert!(
            evidence.starts_with(self.lane.dir()),
            "evidence is inside lane scratch"
        );
        self.bind_role(&mut command);
        command
            .env("EVIDENCE", &evidence)
            .env("GIT_CEILING_DIRECTORIES", self.lane.dir())
            .env_remove("RUSTUP_TOOLCHAIN")
            .env_remove("RUNNER_TEMP")
            .env("HOME", self.lane.path("home"))
            .env("STUB_BUILD_EXIT", settings.build_exit.to_string())
            .env("STUB_SLEEP", settings.sleep.to_string())
            .env("STUB_RUNNER_EXIT", settings.code.to_string())
            .env("STUB_JUDGE_EXIT", settings.judge_exit.to_string())
            .env("STUB_REASON", settings.reason);
        if let Some(rebuilt) = settings.rebuilt {
            command.env("STUB_REBUILT", rebuilt);
        }
        if let Some(score) = score {
            let Value::String(sentence) = field(score, "sentence").unwrap() else {
                panic!("score has a sentence")
            };
            command
                .env("STUB_SCORE", json::text(score))
                .env("STUB_SENTENCE", sentence.to_str().unwrap());
        }
        let mut runner_temp = None;
        let tmp = self.lane.path("tmp");
        let mut tmpdir = Some(tmp.as_os_str());
        for &(name, value) in settings.env {
            assert!(
                !matches!(name, "EVIDENCE") && !name.starts_with("STUB_"),
                "use the fixture settings for {name}"
            );
            match name {
                "RUNNER_TEMP" => runner_temp = value,
                "TMPDIR" => tmpdir = value,
                _ => (),
            }
            if let Some(value) = value {
                command.env(name, value);
            } else {
                command.env_remove(name);
            }
        }
        let temp = runner_temp
            .or(tmpdir)
            .map(Path::new)
            .unwrap_or(Path::new("/tmp"));
        command.env("STUB_TEMPLATE", temp.join("plants.XXXXXX"));
        let step = if settings.stop {
            stop_at(
                &self.lane,
                command,
                &self.lane.path("campaign-ran"),
                libc::SIGTERM,
            )
        } else {
            self.lane.run(command)
        };
        PlantRun {
            step,
            read_evidence: settings.read_evidence.unwrap_or(&evidence).to_owned(),
            evidence,
            lane: &self.lane,
        }
    }
}

#[derive(Default)]
pub(super) struct Settings<'a> {
    pub(super) ids: &'a [&'a str],
    pub(super) code: u8,
    pub(super) build_exit: u8,
    pub(super) sleep: u8,
    pub(super) stop: bool,
    pub(super) rebuilt: Option<&'a str>,
    pub(super) reason: &'a str,
    pub(super) judge_exit: u8,
    pub(super) evidence: Option<&'a Path>,
    pub(super) read_evidence: Option<&'a Path>,
    pub(super) env: &'a [(&'a str, Option<&'a OsStr>)],
}

pub(super) struct PlantRun<'a> {
    step: Run,
    pub(super) evidence: PathBuf,
    read_evidence: PathBuf,
    lane: &'a Lane,
}

impl PlantRun<'_> {
    #[track_caller]
    pub(super) fn expect(&self, code: i32) {
        assert_eq!(self.step.code, Some(code), "{:?}", self.step);
    }

    pub(super) fn read(&self, file: &str) -> String {
        self.lane.read_path(&self.read_evidence.join(file))
    }

    pub(super) fn args(&self) -> Vec<String> {
        self.words("argv")
    }

    pub(super) fn judge(&self) -> Vec<String> {
        self.words("judge")
    }

    fn words(&self, file: &str) -> Vec<String> {
        self.lane
            .read(file)
            .strip_suffix('\0')
            .unwrap()
            .split('\0')
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn calls(&self) -> String {
        let bytes = self
            .lane
            .tree()
            .optional(Path::new("cargo-calls"), EVIDENCE_LIMIT)
            .unwrap_or_else(|error| panic!("cargo-calls: {error}"));
        String::from_utf8(bytes.unwrap_or_default()).expect("cargo-calls holds UTF-8")
    }

    #[track_caller]
    pub(super) fn cache(&self) -> PathBuf {
        let log = self.calls();
        let target = log
            .lines()
            .find_map(|line| {
                line.strip_prefix(
                    "+1.99.0 build --locked -p campaign-supervisor --bin campaign | target=",
                )
            })
            .unwrap_or_else(|| panic!("campaign build missing: {log}"));
        let expected = self.lane.dir().join(expected_cache());
        assert_eq!(Path::new(target), expected, "{log}");
        expected
    }
}

const LAUNCHER: &str = r#"plant_role() {
  STUB_PLANT_ROLE="$1" "$STUB_TEST" --exact "$STUB_TEST_CASE" --nocapture >/dev/null
}
[ "$1" = plant-runner ] || exit 64
shift
if [ "$1" = judge ]; then
  shift
  printf '%s\0' "$@" | plant_role judge || exit 64
  if [ -n "$STUB_REASON" ]; then
    printf '%s\n' "$STUB_REASON"
    exit 1
  fi
  exit "$STUB_JUDGE_EXIT"
fi
printf '%s\0' "$@" | plant_role argv || exit 64
printf '%s\n' "${RUSTUP_TOOLCHAIN:-}" | plant_role toolchain || exit 64
printf '%s\n' "launcher: a line ahead of the runner's" 'work: /work/made' >&2
campaign=
while [ "$#" -gt 0 ]; do
  case $1 in
    --campaign) [ "$#" -ge 2 ] && [ -z "$campaign" ] && [ -n "$2" ] || exit 2; campaign=$2; shift 2 ;;
    --workers|--work) [ "$#" -ge 2 ] || exit 2; shift 2 ;;
    --plant=*) shift ;;
    --plant) [ "$#" -ge 2 ] && [[ $2 != -* ]] || exit 2; shift 2 ;;
    *) exit 2 ;;
  esac
done
PLANT_OPERAND="$campaign" plant_role handoff || exit 64
if [ "$STUB_SLEEP" -ne 0 ]; then sleep "$STUB_SLEEP"; fi
if [ -n "${STUB_SCORE+x}" ]; then
  plant_role score || exit 64
  printf '%s\n' "$STUB_SENTENCE"
fi
exit "$STUB_RUNNER_EXIT"
"#;
