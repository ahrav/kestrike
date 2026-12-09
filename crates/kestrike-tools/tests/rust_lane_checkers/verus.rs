//! Each Verus lane case keeps its installation cache and build outputs in its own scratch tree.

use std::ffi::OsStr;
use std::fs::{self, File, FileTimes};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;

use super::{
    checkout, cleared, exists, lane_run, made, member, object, parsed, private_top, quoted,
    refuse_evidence_aliases, run_file, string, text, written,
};
use crate::pre_push_checks::push::{Run, which};
use crate::restart::executable;
use crate::rust_lane::Lane;
use crate::rust_lane::fixture::{INIT, git};

struct Verus {
    lane: Lane,
    top: PathBuf,
    prefix: PathBuf,
    launcher: PathBuf,
    fetches: PathBuf,
}

impl Verus {
    fn new() -> Self {
        let lane = Lane::new();
        let top = private_top(&lane);
        let declaration = parsed(&checkout("verification/verus/expected.json"));
        let pin = member(&declaration, "verus");
        let prefix = lane
            .path("home/.cache/kestrike-verus")
            .join(string(member(pin, "version")));
        let launcher = lane.path("verus-launcher");
        let fetches = lane.path("fetches");
        executable(
            &launcher,
            concat!(
                "#!/usr/bin/env bash\nmkdir -p target/verus\n",
                "printf 'target/verus/kestrike_verus.d: src/lib.rs\\n' > target/verus/kestrike_verus.d\n",
                "echo 'verification results:: 19 verified, 0 errors'\n",
            ),
        );
        let checksum = string(member(member(pin, "archive"), "sha256"));
        for (name, stub) in [
            ("curl", concat!(
                "#!/usr/bin/env bash\necho fetch >> \"$STUB_FETCHES\"\n",
                "[ -z \"${STUB_CURL_EXIT:-}\" ] || exit \"$STUB_CURL_EXIT\"\n",
                "while [ \"$#\" -ge 2 ] && [ \"$1\" != -o ]; do shift; done\n",
                "[ \"$#\" -ge 2 ] || exit 92\necho archive > \"$2\"\n",
            ).to_owned()),
            ("sha256sum", format!(
                "#!/usr/bin/env bash\ncase \"${{1:-}}\" in *verus.zip) printf '%s  %s\\n' '{checksum}' \"$1\" ;; *) exec {} \"$@\" ;; esac\n",
                quoted(&which("sha256sum")),
            )),
            ("unzip", concat!(
                "#!/usr/bin/env bash\nwhile [ \"$#\" -ge 2 ] && [ \"$1\" != -d ]; do shift; done\n",
                "[ \"$#\" -ge 2 ] || exit 92\nmkdir -p \"$2/verus-x86-linux\"\n",
                "cp \"$STUB_LAUNCHER\" \"$2/verus-x86-linux/verus\"\nexit \"${STUB_UNZIP_EXIT:-0}\"\n",
            ).to_owned()),
            ("rustup", "#!/usr/bin/env bash\nexit 0\n".to_owned()),
        ] {
            executable(&lane.bin().join(name), &stub);
        }
        Self {
            lane,
            top,
            prefix,
            launcher,
            fetches,
        }
    }

    fn run(&self, more: &[(&str, &OsStr)]) -> Run {
        let home = self.lane.path("home");
        let mut env = vec![
            ("HOME", home.as_os_str()),
            ("GIT_CEILING_DIRECTORIES", self.lane.dir().as_os_str()),
            ("STUB_FETCHES", self.fetches.as_os_str()),
            ("STUB_LAUNCHER", self.launcher.as_os_str()),
        ];
        env.extend_from_slice(more);
        lane_run(
            &self.lane,
            &self.top,
            &["verus"],
            &env,
            Duration::from_secs(120),
        )
    }

    fn cached_binary(&self) -> PathBuf {
        let binary = self.prefix.join("verus-x86-linux");
        made(&binary);
        binary
    }

    fn install_launcher(&self) {
        fs::copy(&self.launcher, self.cached_binary().join("verus"))
            .expect("the launcher is copied");
    }

    fn python(&self, dispatch: &str) {
        executable(
            &self.lane.bin().join("python3"),
            &format!(
                "#!/usr/bin/env bash\n{dispatch}\nexec {} \"$@\"\n",
                quoted(&which("python3"))
            ),
        );
    }
}
#[test]
fn an_interrupted_verus_extraction_is_fetched_afresh() {
    let verus = Verus::new();
    for attempt in 1..=2 {
        let step = verus.run(&[("STUB_UNZIP_EXIT", OsStr::new("1"))]);
        assert_eq!(step.code, Some(1), "{step:?}");
        assert!(
            verus
                .lane
                .read("evidence/failure.txt")
                .contains("unpack failed")
        );
        assert_eq!(
            verus.lane.read_path(&verus.fetches),
            "fetch\n".repeat(attempt)
        );
    }
    assert!(
        !exists(&verus.prefix),
        "a partial extraction was published as the cached release"
    );
}

#[test]
fn a_cached_verus_install_off_its_declared_tree_is_fetched_afresh() {
    let verus = Verus::new();
    verus.install_launcher();
    let step = verus.run(&[("STUB_CURL_EXIT", OsStr::new("22"))]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let fetches = if exists(&verus.fetches) {
        verus.lane.read_path(&verus.fetches)
    } else {
        String::new()
    };
    assert_eq!(fetches, "fetch\n");
    assert!(
        verus
            .lane
            .read("evidence/failure.txt")
            .contains("fetch failed")
    );
}

#[test]
fn the_verus_lane_stops_before_running_a_refused_or_empty_command() {
    let verus = Verus::new();
    let cached = verus.cached_binary();
    let identities = verus.lane.path("identities");
    verus.python(concat!(
        "case \"$1 $2\" in\n",
        "  'scripts/judge-verus.py identity') echo identity >> \"$STUB_IDENTITIES\"; exit 2 ;;\n",
        "  'scripts/judge-verus.py command') printf '%s' \"$STUB_DECL_OUTPUT\"; printf '%s' \"$STUB_DECL_ERROR\" >&2\n",
        "    exit \"$STUB_DECL_EXIT\" ;;\nesac",
    ));
    for (code, output, error, reason) in [
        (
            "2",
            "verus\n",
            "judge-verus: a reason\n",
            "declaration was refused: judge-verus: a reason",
        ),
        (
            "2",
            "verus\n",
            "judge-verus: first\njudge-verus: last\n",
            "declaration was refused: judge-verus: last\n",
        ),
        ("2", "verus\n", "", "declaration was refused"),
        ("0", "", "", "has no executable"),
        ("0", "\n--no-cheating\n", "", "has no executable"),
    ] {
        cleared(&verus.lane.path("evidence/failure.txt"));
        let step = verus.run(&[
            ("STUB_DECL_EXIT", OsStr::new(code)),
            ("STUB_DECL_OUTPUT", OsStr::new(output)),
            ("STUB_DECL_ERROR", OsStr::new(error)),
            ("STUB_EXIT", OsStr::new("0")),
            ("STUB_IDENTITIES", identities.as_os_str()),
        ]);
        assert!(step.code.is_some_and(|code| code != 0), "{step:?}");
        let failure = verus.lane.read("evidence/failure.txt");
        assert!(failure.contains(reason), "{failure:?} lacks {reason:?}");
        assert!(!failure.contains("first"), "{failure}");
        assert!(
            !exists(&identities),
            "the identity step ran before the declaration check"
        );
        assert!(
            !exists(&verus.fetches),
            "a refused declaration reinstalled the cached release"
        );
        assert!(cached.is_dir());
        for name in ["evidence/verus.txt", "evidence/verus.exit"] {
            assert!(
                !exists(&verus.lane.path(name)),
                "{name} stands after a refused declaration"
            );
        }
    }
}
#[test]
fn the_verus_lane_records_the_dep_info_of_this_checks_library_artifact() {
    let verus = Verus::new();
    git(&verus.lane, &verus.top, &INIT);
    git(&verus.lane, &verus.top, &["add", "--", "Cargo.lock"]);
    git(
        &verus.lane,
        &verus.top,
        &["commit", "--quiet", "-m", "lane"],
    );
    let revision = git(&verus.lane, &verus.top, &["rev-parse", "HEAD"]);
    verus.install_launcher();
    verus.python("[ \"${1:-} ${2:-}\" != 'scripts/judge-verus.py identity' ] || exit 0");
    let cpuinfo = fs::read_to_string("/proc/cpuinfo").expect("cpuinfo is readable");
    let field = |key: &str| {
        cpuinfo
            .lines()
            .filter_map(|line| line.split_once(": "))
            .find_map(|(name, value)| (name.trim_end() == key).then_some(value))
    };
    let cpu = field("model name").map_or_else(
        || {
            format!(
                "implementer {} part {}",
                field("CPU implementer").expect("the CPU implementer is named"),
                field("CPU part").expect("the CPU part is named")
            )
        },
        str::to_owned,
    );
    let key = hexdigest(format!("{cpu} 1.99.0").as_bytes());
    let deps = verus
        .lane
        .path("home/.cache/kestrike-target")
        .join(&key[..16])
        .join("debug/deps");
    made(&deps);
    let library = "library check: crates/kestrike/src/lib.rs\n";
    written(&deps.join("kestrike-0000000000000001.d"), library);
    let decoy = deps.join("kestrike-0000000000000002.d");
    written(&decoy, "test harness: crates/kestrike/src/lib.rs\n");
    let later = SystemTime::now()
        .checked_add(Duration::from_secs(60))
        .expect("the future mtime fits");
    File::open(decoy)
        .expect("the decoy is readable")
        .set_times(FileTimes::new().set_accessed(later).set_modified(later))
        .expect("the decoy is newer than the library artifact");
    let mut messages: String = [("libc", "3"), ("kestrike", "1")]
        .into_iter()
        .map(|(name, hash)| {
            let file = deps.join(format!("lib{name}-000000000000000{hash}.rmeta"));
            let artifact = object(vec![
                ("reason", text("compiler-artifact")),
                (
                    "target",
                    object(vec![
                        ("name", text(name)),
                        ("kind", Value::Array(vec![text("lib")])),
                    ]),
                ),
                ("profile", object(vec![("test", Value::Bool(false))])),
                (
                    "filenames",
                    Value::Array(vec![text(file.to_str().expect("the path is UTF-8"))]),
                ),
                ("fresh", Value::Bool(true)),
            ]);
            format!("{}\n", json::line(&artifact))
        })
        .collect();
    messages.push_str(&json::line(&object(vec![
        ("reason", text("build-finished")),
        ("success", Value::Bool(true)),
    ])));
    messages.push_str("\n    Finished `dev` profile\n");
    let run = run_file(&verus.lane, &messages);
    let step = verus.run(&[("STUB_RUN", run.as_os_str())]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = verus.lane.read("evidence/failure.txt");
    assert!(
        failure.contains("the Verus judgment refused"),
        "{failure}\n{step:?}"
    );
    assert_eq!(verus.lane.read("evidence/cargo.d"), library);
    let receipt = receipt_with_log(&verus.lane);
    assert_eq!(string(member(&receipt, "revision")), revision);
}

fn receipt_with_log(lane: &Lane) -> Value {
    let receipt =
        json::parse_unique(&lane.read("evidence/receipt.json")).expect("Verus receipt JSON");
    let recorded = member(member(&receipt, "inputs"), "verus.txt");
    assert_eq!(
        string(recorded),
        hexdigest(&lane.bytes(&lane.path("evidence/verus.txt")))
    );
    receipt
}

#[test]
fn verus_receipt_and_log_require_regular_artifacts_in_the_held_tree() {
    let lane = Lane::new();
    made(&lane.path("evidence"));
    let log = b"verification results:: 19 verified, 0 errors\n";
    let receipt = format!("{{\"inputs\":{{\"verus.txt\":\"{}\"}}}}\n", hexdigest(log));
    let files = [
        ("evidence/receipt.json", receipt.as_bytes()),
        ("evidence/verus.txt", log.as_slice()),
    ];
    for (name, bytes) in files {
        written(&lane.path(name), bytes);
    }
    for (name, bytes) in files {
        refuse_evidence_aliases(&lane, name, bytes, || {
            receipt_with_log(&lane);
        });
    }
}
