//! Each case starts `bash scripts/rust-lane.sh fuzz` in the checkout through [`campaign_fuzz`],
//! which writes the frame run's output, the stand-ins `bin/cargo`, `bin/sim_worker` and `bin/nm`
//! inside the case's scratch directory, and gives the lane 120 seconds.

#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Integer, Object, Value};

use crate::pre_push_checks::push::{Run, top};
use crate::restart::{bounded, executable};
use crate::rust_lane::Lane;
use crate::rust_lane_loom::{SCRIPT, lines_of, removed, units};

/// [`campaign_fuzz`] bounds the lane and the count of the frame seeds by this timeout, each on the
/// monotonic clock from a reading taken before its start.
const FUZZ_LIMIT: Duration = Duration::from_secs(120);

/// The `bin/cargo` stand-in. `@BUILD@`, `@BUILD_EXIT@` and `@FRAME_EXIT@` stand for the build's
/// message, the build's exit and the frame run's exit.
const CAMPAIGN_CARGO: &str = r#"#!/usr/bin/env bash
case " $* " in
  *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;
  *" --test sim_worker "*)
    if [ -n "${CARGO_ENCODED_RUSTFLAGS+set}" ]; then echo "encoded=[$CARGO_ENCODED_RUSTFLAGS] RUSTFLAGS=[$RUSTFLAGS]"; else echo "encoded unset RUSTFLAGS=[$RUSTFLAGS]"; fi > "$STUB_BUILD_ENV"
    echo "units=[${CARGO_PROFILE_RELEASE_CODEGEN_UNITS-unset}]" >> "$STUB_BUILD_ENV"
    echo '@BUILD@'; exit @BUILD_EXIT@ ;;
  *" fuzz run "*" frame "*) [ -z "${STUB_FRAME_ARGS:-}" ] || printf '%s\n' "$@" > "$STUB_FRAME_ARGS"; cat "$STUB_RUN"; exit @FRAME_EXIT@ ;;
  *) cat "$STUB_RUN"; exit 0 ;;
esac
"#;

const NM: &str =
    "#!/usr/bin/env bash\nprintf '0000 T __asan_init\\n0000 T LLVMFuzzerRunDriver\\n'\n";

/// A worker the fuzz lane drives, its plan the directory `STUB_FUZZ_PLAN` names. `--seeds TARGET
/// DIR` writes `DIR/one.input`; the planted control prints its audit and the crash line and exits 1;
/// a timed run prints the seed-corpus line with the count of entries of the directory its last
/// argument names, the run line and the plan's `lines/TARGET`; a seed pass prints a counts line
/// that counts each argument after `--` as both executed and passed. The worker writes every line
/// to standard error.
const FUZZ_WORKER: &str = r#"#!/usr/bin/env bash
if [ "$1" = --seeds ]; then
  printf %s one > "$3/one.input"
  exit 0
fi
target=$2
while [ "$#" -gt 0 ] && [ "$1" != -- ]; do shift; done
[ "$#" -gt 0 ] || exit 1
shift
if [ "$target" = planted ]; then
  echo "fuzz: audited and tore down planted: planted: complete violation" >&2
  echo "==1== ERROR: libFuzzer: deadly signal" >&2
  exit 1
fi
for argument; do
  case $argument in
    -max_total_time=*)
      shopt -s nullglob dotglob
      entries=("${!#}"/*)
      echo "INFO: seed corpus: files: ${#entries[@]} min: 1b max: 1b" >&2
      echo "Done 500 runs in 20 second(s)" >&2
      cat "$STUB_FUZZ_PLAN/lines/$target" >&2 || exit 1
      exit 0 ;;
  esac
done
echo "fuzz: $target executed=$# pass=$# unsuccessful=0 invalid=0 incomplete=0 unsupported=0 failure=0" >&2
"#;

/// When `frame_runs` is `None`, the frame run reports one run past its seed count. With `worker`,
/// `bin/sim_worker` holds that text in place of the default worker, which exits `worker_exit` on
/// `--seeds` and `fuzz_exit` on `--fuzz`.
struct Campaign<'a> {
    build_exit: i32,
    worker_exit: i32,
    fuzz_exit: i32,
    frame_runs: Option<u64>,
    frame_exit: i32,
    worker: Option<&'a str>,
}

const PLAIN: Campaign<'static> = Campaign {
    build_exit: 0,
    worker_exit: 0,
    fuzz_exit: 0,
    frame_runs: Some(1000),
    frame_exit: 0,
    worker: None,
};

/// `campaign_fuzz` runs the fuzz lane past the frame run into its campaign with the stand-ins
/// `campaign` names and `env` laid over the lane's environment, and returns the lane's run and the
/// build's record, empty where the build never ran.
fn campaign_fuzz(lane: &Lane, campaign: &Campaign<'_>, env: &[(&str, &OsStr)]) -> (Run, String) {
    let mut listing = Command::new("git");
    listing
        .args(["-C", "crates/kestrike/fuzz", "ls-files", "corpus/frame"])
        .current_dir(top());
    let listed = bounded(listing, FUZZ_LIMIT);
    let stderr = String::from_utf8_lossy(&listed.stderr);
    assert!(listed.status.success(), "{}: {stderr}", listed.status);
    let stdout = String::from_utf8(listed.stdout).expect("Git lists UTF-8 names");
    let seeds = lines_of(&stdout).len();
    let runs = campaign
        .frame_runs
        .map_or_else(|| (seeds + 1).to_string(), |runs| runs.to_string());
    let run = format!(
        "INFO: seed corpus: files: {seeds} min: 1b max: 1b\nDone {runs} runs in 61 second(s)\n"
    );
    fs::write(lane.path("run"), run).expect("the frame run's output is written");
    let worker = lane.bin().join("sim_worker");
    let default = format!(
        "#!/usr/bin/env bash\ncase \"$1\" in\n  --seeds) touch \"$3/upload.input\"; exit {} ;;\n  --fuzz) exit {} ;;\nesac\nexit 0\n",
        campaign.worker_exit, campaign.fuzz_exit
    );
    executable(&worker, campaign.worker.unwrap_or(&default));
    let mut target = Object::new();
    target.insert("name", Value::String("sim_worker".into()));
    let mut build = Object::new();
    build.insert("reason", Value::String("compiler-artifact".into()));
    build.insert("target", Value::Object(target));
    let named = worker.to_str().expect("the scratch path is UTF-8");
    build.insert("executable", Value::String(named.into()));
    let cargo = CAMPAIGN_CARGO
        .replace("@BUILD@", &json::line(&Value::Object(build)))
        .replace("@BUILD_EXIT@", &campaign.build_exit.to_string())
        .replace("@FRAME_EXIT@", &campaign.frame_exit.to_string());
    executable(&lane.bin().join("cargo"), &cargo);
    executable(&lane.bin().join("nm"), NM);
    let recorded = lane.path("campaign-build-env.txt");
    let mut command = lane.lane(top(), Path::new(SCRIPT), &["fuzz"]);
    command
        .envs(env.iter().copied())
        .env("STUB_RUN", lane.path("run"))
        .env("STUB_BUILD_ENV", &recorded);
    let step = lane.run_within(command, FUZZ_LIMIT);
    let build = match fs::read_to_string(&recorded) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("{}: {error}", recorded.display()),
    };
    (step, build)
}

fn both(step: &Run) -> String {
    format!("{}{}", step.stdout, step.stderr)
}

fn counts(target: &str, checkpoint: &[&str]) -> String {
    let head = format!(
        "fuzz: {target} executed=500 pass=300 unsuccessful=0 invalid=200 incomplete=0 unsupported=0 failure=0"
    );
    std::iter::once(head.as_str())
        .chain(checkpoint.iter().copied())
        .collect::<Vec<_>>()
        .join(" ")
}

fn integer(value: u32) -> Value {
    let digits = value.to_string();
    Value::Integer(Integer::from_digits(false, &digits).expect("decimal digits"))
}

fn at<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().try_fold(value, |value, key| match value {
        Value::Object(members) => members.get(key),
        _ => None,
    })
}

#[test]
fn a_worker_target_credits_only_with_a_generated_pass() {
    let lane = Lane::new();
    let plan = lane.path("plan");
    let lines = plan.join("lines");
    for directory in [&plan, &lines] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    }
    let whole = [
        ("campaign", counts("campaign", &["nonseed_pass=3"])),
        ("record", counts("record", &["nonseed_pass=7"])),
        ("wire", counts("wire", &["nonseed_pass=9"])),
    ];
    let rows = [
        ("every target passes a generated input", None, None),
        (
            "a campaign without a generated pass",
            Some(("campaign", counts("campaign", &["nonseed_pass=0"]))),
            Some("the campaign run earned no credit: no generated input passed the oracle"),
        ),
        (
            "a parser without a generated pass",
            Some(("record", counts("record", &["nonseed_pass=0"]))),
            Some("the record run earned no credit: no generated input passed the oracle"),
        ),
        (
            "a counts line without the checkpoint",
            Some(("wire", counts("wire", &[]))),
            Some("the wire run earned no credit: no generated input passed the oracle"),
        ),
    ];
    for (name, replaced, failure) in rows {
        removed(&lane.path("evidence"));
        for (target, line) in &whole {
            let line = match &replaced {
                Some((at, other)) if at == target => other,
                _ => line,
            };
            fs::write(lines.join(target), format!("{line}\n")).expect("the plan's line is written");
        }
        let campaign = Campaign {
            worker: Some(FUZZ_WORKER),
            ..PLAIN
        };
        let env = [("STUB_FUZZ_PLAN", plan.as_os_str())];
        let (step, _) = campaign_fuzz(&lane, &campaign, &env);
        let Some(failure) = failure else {
            assert_eq!(step.code, Some(0), "{name}: {}", both(&step));
            let text = lane.read("evidence/fuzz.json");
            let recorded = json::parse(&text).unwrap_or_else(|error| panic!("{name}: {error:?}"));
            let campaign = at(&recorded, &["campaign", "nonseed_pass"]);
            assert_eq!(campaign, Some(&integer(3)), "{name}: {text}");
            let record = at(&recorded, &["parsers", "record", "nonseed_pass"]);
            assert_eq!(record, Some(&integer(7)), "{name}: {text}");
            continue;
        };
        assert_eq!(step.code, Some(1), "{name}: {}", both(&step));
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!("{failure}\n"),
            "{name}"
        );
    }
}

#[test]
fn the_frame_run_passes_the_tracked_dictionary_and_its_nonzero_exit_fails_the_lane() {
    let lane = Lane::new();
    let args = lane.path("frame-args.txt");
    let campaign = Campaign {
        frame_exit: 1,
        ..PLAIN
    };
    let (step, recorded) =
        campaign_fuzz(&lane, &campaign, &[("STUB_FRAME_ARGS", args.as_os_str())]);
    assert!(args.exists(), "{}", both(&step));
    let text = lane.read("frame-args.txt");
    let lines = lines_of(&text);
    let dicts: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, arg)| arg.strip_prefix("-dict=").map(|path| (at, path)))
        .collect();
    assert_eq!(dicts.len(), 1, "{dicts:?}");
    let (at, path) = dicts[0];
    let separator = lines.iter().position(|arg| *arg == "--");
    let separator = separator.unwrap_or_else(|| panic!("{lines:?} holds --"));
    assert!(at > separator, "{lines:?}");
    let path = Path::new(path);
    assert!(path.is_absolute(), "{}", path.display());
    assert!(path.exists(), "{}", path.display());
    let same = |path: &Path| fs::metadata(path).map(|meta| (meta.dev(), meta.ino()));
    let tracked = top().join("crates/kestrike/fuzz/frame.dict");
    assert_eq!(
        same(path).ok(),
        Some(same(&tracked).expect("the dictionary is tracked")),
        "{}",
        path.display()
    );
    assert_eq!(step.code, Some(1), "{}", both(&step));
    assert_eq!(lane.read("evidence/exit.txt"), "1\n");
    let failure = "the fuzz run exited 1; crash inputs are in artifacts/\n";
    assert_eq!(lane.read("evidence/failure.txt"), failure);
    assert_eq!(recorded, "", "the campaign build never starts");
}

#[test]
fn a_frame_run_with_no_input_past_its_seeds_fails_the_lane() {
    let lane = Lane::new();
    let campaign = Campaign {
        frame_runs: None,
        ..PLAIN
    };
    let (step, recorded) = campaign_fuzz(&lane, &campaign, &[]);
    assert_ne!(step.code, Some(0), "{}", step.stdout);
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.contains("the run executed no input past its"),
        "{failure}"
    );
    assert_eq!(recorded, "", "the campaign build never starts");
}

#[test]
fn the_instrumented_worker_builds_without_ambient_encoded_rustflags() {
    let lane = Lane::new();
    let campaign = Campaign {
        worker_exit: 1,
        ..PLAIN
    };
    let env = [("CARGO_ENCODED_RUSTFLAGS", OsStr::new("--cfg\x1fx"))];
    let (step, recorded) = campaign_fuzz(&lane, &campaign, &env);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.contains("the worker wrote no campaign seeds"),
        "{failure}"
    );
    assert!(!recorded.is_empty(), "the instrumented build never ran");
    let unset = recorded.starts_with("encoded unset RUSTFLAGS=[-Zsanitizer=address ");
    assert!(unset, "{recorded}");
}

#[test]
fn the_instrumented_worker_builds_at_the_lanes_unit_count_and_the_pins_name_it() {
    let units = units();
    assert_eq!(units.len(), 1, "{units:?}");
    let lane = Lane::new();
    let campaign = Campaign {
        worker_exit: 1,
        ..PLAIN
    };
    let env = [("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", OsStr::new("1"))];
    let (step, recorded) = campaign_fuzz(&lane, &campaign, &env);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.contains("the worker wrote no campaign seeds"),
        "{failure}"
    );
    let unit = format!("units=[{}]", units[0]);
    let lines = lines_of(&recorded);
    assert_eq!(lines.get(1..), Some(&[unit.as_str()][..]), "{recorded}");
    let pins = lane.read("evidence/pins.txt");
    let named = format!(
        "- release codegen units {} (CARGO_PROFILE_RELEASE_CODEGEN_UNITS), the instrumented worker build\n",
        units[0]
    );
    assert!(pins.contains(&named), "{pins}");
}

#[test]
fn an_interrupted_campaign_step_records_its_exit() {
    let lane = Lane::new();
    let build = Campaign {
        build_exit: 124,
        ..PLAIN
    };
    let seeds = Campaign {
        worker_exit: 124,
        ..PLAIN
    };
    for (name, campaign, failure) in [
        ("build", build, "the instrumented worker build exited 124"),
        ("seeds", seeds, "the worker wrote no campaign seeds"),
    ] {
        let (step, _) = campaign_fuzz(&lane, &campaign, &[]);
        assert_eq!(step.code, Some(1), "{name}: {}", step.stderr);
        let recorded = lane.read("evidence/failure.txt");
        assert!(recorded.contains(failure), "{name}: {recorded}");
        assert_eq!(lane.read("evidence/exit.txt"), "124\n", "{name}");
    }
}

#[test]
fn a_seed_pass_without_a_counts_line_fails_with_its_exit_code() {
    let lane = Lane::new();
    let campaign = Campaign {
        fuzz_exit: 2,
        ..PLAIN
    };
    let (step, _) = campaign_fuzz(&lane, &campaign, &[]);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    let named = "the campaign seed pass exited 2 without passing all 1 seeds";
    assert!(failure.contains(named), "{failure}");
    assert_eq!(lane.read("evidence/exit.txt"), "2\n");
}
