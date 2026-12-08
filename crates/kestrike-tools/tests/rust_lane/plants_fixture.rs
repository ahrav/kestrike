//! The fixture runs the lane in its own Git repository.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{self, Value};

use crate::pre_push_checks::push::{Run, top, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane::Lane;
use crate::rust_lane::fixture::{copy_with_cpu, git, git_env, stop_at};
use crate::rust_lane::scan::{field, read, string};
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
    store: Store,
}

impl Plants {
    pub(super) fn new(store: &Store, cut: bool) -> Self {
        let lane = Lane::new();
        let root = lane.path("root");
        let cut_run = [("deadline \"${PLANTS_RUN_MINUTES}m\"", "deadline 1")];
        copy_with_cpu(
            &lane,
            &root,
            AARCH64_CPUINFO,
            if cut { &cut_run } else { &[] },
        );
        let verifier = "scripts/verify-receipts.py";
        let bytes = fs::read(top().join(verifier)).expect("the tracked verifier reads");
        new_file(&root.join(verifier), &bytes);
        assert!(
            fs::read(root.join(verifier)).unwrap() == bytes,
            "the fixture verifier matches the tracked bytes"
        );
        for name in ["judge-rc11.py", "test-inventory.json"] {
            let path = Path::new("scripts").join(name);
            symlink(top().join(&path), root.join(path)).unwrap();
        }
        new_file(&root.join("scripts/tool.sh"), LAUNCHER.as_bytes());
        let mut result = Self {
            lane,
            root,
            head: String::new(),
            store: store.clone(),
        };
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

    pub(super) fn git(&self, args: &[&str]) -> String {
        git(&self.lane, &self.root, args)
    }

    pub(super) fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    pub(super) fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if path.is_file() {
            fs::remove_file(&path).unwrap();
        }
        new_file(&path, text.as_bytes());
    }

    pub(super) fn remove(&self, path: &str) {
        let path = self.root.join(path);
        if path.is_dir() {
            fs::remove_dir_all(path).unwrap();
        } else {
            fs::remove_file(path).unwrap();
        }
    }

    pub(super) fn append(&self, path: &str, extra: &str) {
        let held = self.root.join(path);
        let mut text = if held.exists() {
            read(&held)
        } else {
            String::new()
        };
        text.push_str(extra);
        self.write(path, &text);
    }

    fn prepare_tools(&self) {
        executable(
            &self.lane.bin().join("cargo"),
            concat!(
                "#!/bin/bash\n",
                "printf '%s | target=%s\\n' \"$*\" \"$CARGO_TARGET_DIR\" >> \"$STUB_FIXTURE/cargo-calls\"\n",
                "mkdir -p \"$CARGO_TARGET_DIR/debug\" || exit 64\n",
                "printf '#!/bin/sh\\n' > \"$CARGO_TARGET_DIR/debug/campaign\" || exit 64\n",
                "exit \"$STUB_BUILD_EXIT\"\n",
            ),
        );
        executable(&self.lane.bin().join("nproc"), "#!/bin/sh\necho 64\n");
        let mktemp = shell_word(&which("mktemp"));
        executable(
            &self.lane.bin().join("mktemp"),
            &format!(
                concat!(
                    "#!/bin/bash\n[ \"$#\" -eq 2 ] && [ \"$1\" = -d ] || exit 64\n",
                    "case $2 in\n",
                    "  /tmp/plants.XXXXXX)\n",
                    "    printf '%s\\n' \"$2\" > \"$STUB_FIXTURE/fallback-template\" || exit 64\n",
                    "    exec {} -d \"$STUB_FIXTURE/tmp/plants.XXXXXX\" ;;\n",
                    "  \"$STUB_FIXTURE/\"*/plants.XXXXXX) exec {} \"$@\" ;;\n",
                    "  *) exit 64 ;;\nesac\n",
                ),
                mktemp, mktemp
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
        command.env_remove("STABLE");
        self.lane.run(command)
    }

    pub(super) fn run(&self, score: Option<&Value>, settings: Settings<'_>) -> PlantRun {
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
        command
            .env("EVIDENCE", &evidence)
            .env_remove("RUSTUP_TOOLCHAIN")
            .env_remove("RUNNER_TEMP")
            .env("HOME", self.lane.path("home"))
            .env("STUB_FIXTURE", self.lane.dir())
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
        for &(name, value) in settings.env {
            if let Some(value) = value {
                command.env(name, value);
            } else {
                command.env_remove(name);
            }
        }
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
            evidence,
            dir: self.lane.dir().to_owned(),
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
    pub(super) env: &'a [(&'a str, Option<&'a OsStr>)],
}

pub(super) struct PlantRun {
    step: Run,
    pub(super) evidence: PathBuf,
    dir: PathBuf,
}

impl PlantRun {
    pub(super) fn expect(&self, code: i32) {
        assert_eq!(self.step.code, Some(code), "{:?}", self.step);
    }

    pub(super) fn read(&self, file: &str) -> String {
        read(&self.evidence.join(file))
    }

    pub(super) fn args(&self) -> Vec<String> {
        self.words("argv")
    }

    pub(super) fn judge(&self) -> Vec<String> {
        self.words("judge")
    }

    fn words(&self, file: &str) -> Vec<String> {
        read(&self.dir.join(file))
            .strip_suffix('\0')
            .unwrap()
            .split('\0')
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn calls(&self) -> String {
        let path = self.dir.join("cargo-calls");
        match fs::read_to_string(path) {
            Ok(calls) => calls,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("cargo-calls: {error}"),
        }
    }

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
        assert!(target.ends_with("-plants"), "{log}");
        PathBuf::from(target)
    }
}

const LAUNCHER: &str = r#"[ "$1" = plant-runner ] || exit 64
shift
if [ "$1" = judge ]; then
  shift
  printf '%s\0' "$@" > "$STUB_FIXTURE/judge" || exit 64
  if [ -n "$STUB_REASON" ]; then
    printf '%s\n' "$STUB_REASON"
    exit 1
  fi
  exit "$STUB_JUDGE_EXIT"
fi
printf '%s\0' "$@" > "$STUB_FIXTURE/argv" || exit 64
printf '%s\n' "${RUSTUP_TOOLCHAIN:-}" > "$STUB_FIXTURE/toolchain" || exit 64
printf '%s\n' "launcher: a line ahead of the runner's" 'work: /work/made' >&2
campaign=
while [ "$#" -gt 0 ]; do
  case $1 in
    --campaign) [ "$#" -ge 2 ] || exit 2; campaign=$2; shift 2 ;;
    --workers|--work) [ "$#" -ge 2 ] || exit 2; shift 2 ;;
    --plant=*) shift ;;
    --plant) [ "$#" -ge 2 ] && [[ $2 != -* ]] || exit 2; shift 2 ;;
    *) exit 2 ;;
  esac
done
if [ -n "${STUB_REBUILT+x}" ]; then
  printf '%s' "$STUB_REBUILT" > "$CARGO_TARGET_DIR/debug/campaign" || exit 64
fi
cat "$campaign" > "$STUB_FIXTURE/campaign-ran" || exit 64
if [ "$STUB_SLEEP" -ne 0 ]; then sleep "$STUB_SLEEP"; fi
if [ -n "${STUB_SCORE+x}" ]; then
  mkdir -p target/plants || exit 64
  printf '%s' "$STUB_SCORE" > target/plants/score.json || exit 64
  printf '%s\n' "$STUB_SENTENCE"
fi
exit "$STUB_RUNNER_EXIT"
"#;
