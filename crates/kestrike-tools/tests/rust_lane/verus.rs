//! Each case runs the `verus` lane from its own directory under the scratch directory. That starting
//! directory holds the checkout's Verus declaration, a `Cargo.lock` and a stand-in `scripts/tool.sh`.
//! The stand-in uses the responses a case supplies for `judge-verus command` and
//! `judge-verus identity`; otherwise it runs the tools binary with the checkout's top as its first
//! argument. `Verus::new` adds stand-ins for `curl`, `sha256sum`, `unzip` and `rustup` to the lane's
//! `bin`, and `Verus::run` sets `HOME` to the case's `home` directory.

use std::fs;
use std::path::PathBuf;

use crate::pre_push_checks::push::{Run, top, which};
use crate::restart::executable;

use super::{Lane, made};
use crate::rust_lane_checker_tools::mounting;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const DECLARATION: &str = "verification/verus/expected.json";

/// The stand-in Verus launcher: it writes the dependency file the lane copies and prints a results
/// line.
const LAUNCHER: &str = concat!(
    "#!/usr/bin/env bash\nmkdir -p target/verus\n",
    "printf 'target/verus/kestrike_verus.d: src/lib.rs\\n' > target/verus/kestrike_verus.d\n",
    "echo 'verification results:: 19 verified, 0 errors'\n",
);

const CURL: &str = concat!(
    "echo fetch >> \"$STUB_FETCHES\"\n",
    "[ -z \"${STUB_CURL_EXIT:-}\" ] || exit \"$STUB_CURL_EXIT\"\n",
    "while [ \"$1\" != -o ]; do shift; done\necho archive > \"$2\"\n",
);

const UNZIP: &str = concat!(
    "while [ \"$1\" != -d ]; do shift; done\nmkdir -p \"$2/verus-x86-linux\"\n",
    "cp \"$STUB_LAUNCHER\" \"$2/verus-x86-linux/verus\"\nexit \"${STUB_UNZIP_EXIT:-0}\"\n",
);

struct Verus {
    lane: Lane,
    root: PathBuf,
    prefix: PathBuf,
}

fn pinned(member: &[&str]) -> String {
    let text = fs::read_to_string(top().join(DECLARATION)).expect("the declaration reads");
    let mut value = &kestrike_tools::json::parse(&text).expect("the declaration is JSON");
    for key in ["verus"].iter().chain(member) {
        value = match value {
            kestrike_tools::json::Value::Object(members) => {
                members.get(key).expect("the pin stands")
            }
            other => panic!("an object, not {other:?}"),
        };
    }
    match value {
        kestrike_tools::json::Value::String(pin) => pin.to_string(),
        other => panic!("a string, not {other:?}"),
    }
}

impl Verus {
    fn new() -> Self {
        let lane = Lane::new();
        let root = lane.path("root");
        for directory in [
            "root",
            "root/scripts",
            "root/verification",
            "root/verification/verus",
        ] {
            made(&lane.path(directory));
        }
        fs::write(root.join("Cargo.lock"), "# tracked\n").expect("the lock is written");
        fs::copy(top().join(DECLARATION), root.join(DECLARATION)).expect("the declaration copies");
        let tool = format!(
            concat!(
                "#!/bin/sh\ncase \"$1 $2\" in\n",
                "  \"judge-verus command\") [ -z \"${{STUB_DECL_EXIT:-}}\" ] || {{\n",
                "    printf '%s' \"$STUB_DECL_OUTPUT\"; printf '%s' \"$STUB_DECL_ERROR\" >&2\n",
                "    exit \"$STUB_DECL_EXIT\"; }} ;;\n",
                "  \"judge-verus identity\") [ -z \"${{STUB_IDENTITY_EXIT:-}}\" ] || {{\n",
                "    echo \"identity ${{PATH%%:*}}\" >> \"$STUB_IDENTITIES\"; exit \"$STUB_IDENTITY_EXIT\"; }} ;;\n",
                "  \"judge-verus judge\") [ -z \"${{STUB_AT_JUDGE:-}}\" ] || {{ eval \"$STUB_AT_JUDGE\"; exit 0; }} ;;\n",
                "esac\nexec '{}' '{}' \"$@\"\n",
            ),
            BINARY,
            top().display()
        );
        executable(&root.join("scripts/tool.sh"), &tool);
        let bin = lane.bin();
        let digest = format!(
            "case \"${{1:-}}\" in *verus.zip) echo \"{}  $1\" ;; *) exec '{}' \"$@\" ;; esac\n",
            pinned(&["archive", "sha256"]),
            which("sha256sum").display()
        );
        for (program, body) in [
            ("curl", CURL),
            ("sha256sum", digest.as_str()),
            ("unzip", UNZIP),
            ("rustup", "exit 0\n"),
        ] {
            executable(&bin.join(program), &format!("#!/usr/bin/env bash\n{body}"));
        }
        executable(&lane.path("verus-launcher"), LAUNCHER);
        let prefix = lane
            .path("home/.cache/kestrike-verus")
            .join(pinned(&["version"]));
        Self { lane, root, prefix }
    }

    fn cached(&self) {
        let install = self.prefix.join("verus-x86-linux");
        fs::create_dir_all(&install).expect("the cache is made");
        executable(&install.join("verus"), LAUNCHER);
    }

    fn run(&self, env: &[(&str, &str)]) -> Run {
        let script = top().join("scripts/rust-lane.sh");
        let mut command = self.lane.lane(&self.root, &script, &["verus"]);
        command
            .env("HOME", self.lane.path("home"))
            .env("STUB_FETCHES", self.lane.path("fetches"))
            .env("STUB_LAUNCHER", self.lane.path("verus-launcher"))
            .env("STUB_IDENTITIES", self.lane.path("identities"))
            .envs(env.iter().copied());
        self.lane.run(command)
    }

    fn fetches(&self) -> Vec<String> {
        fs::read_to_string(self.lane.path("fetches"))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    fn failure(&self) -> String {
        self.lane.read("evidence/failure.txt")
    }
}

#[test]
fn a_declared_version_that_names_a_path_outside_the_verus_cache_removes_nothing_and_fetches_nothing()
 {
    for version in ["../../victim", "..", "", "a/../../../victim", "../../fresh"] {
        let verus = Verus::new();
        let declaration = verus.root.join(DECLARATION);
        let text = fs::read_to_string(&declaration).expect("the declaration reads");
        let pin = format!("\"{}\"", pinned(&["version"]));
        fs::write(&declaration, text.replace(&pin, &format!("\"{version}\"")))
            .expect("the declaration is written");
        let outside = verus.lane.path("home/victim");
        let staged = verus.lane.path("home/fresh.partial");
        for kept in [
            &outside,
            &staged,
            &verus.lane.path("home/.cache/kestrike-verus/a"),
        ] {
            fs::create_dir_all(kept).expect("a directory of the case is made");
        }
        let step = verus.run(&[("STUB_IDENTITY_EXIT", "2"), ("STUB_EXIT", "0")]);
        assert_eq!(step.code, Some(1), "{version:?}: {}", step.stderr);
        assert_eq!(
            verus.failure(),
            format!(
                "the declared Verus version {version} names no entry of the tool cache; the lane removes no other path\n"
            )
        );
        assert!(outside.is_dir() && staged.is_dir(), "{version:?}");
        assert!(verus.fetches().is_empty(), "{version:?}");
    }
}

#[test]
fn an_interrupted_verus_extraction_is_fetched_afresh() {
    let verus = Verus::new();
    for attempt in 1..=2 {
        let step = verus.run(&[("STUB_UNZIP_EXIT", "1"), ("STUB_EXIT", "0")]);
        assert_eq!(step.code, Some(1), "{}", step.stderr);
        assert!(
            verus.failure().contains("unpack failed"),
            "{}",
            verus.failure()
        );
        assert_eq!(verus.fetches(), vec!["fetch"; attempt]);
    }
    assert!(
        !verus.prefix.exists(),
        "a partial extraction was published as the cached release"
    );
}

#[test]
fn a_cached_verus_install_off_its_declared_tree_is_fetched_afresh() {
    let verus = Verus::new();
    verus.cached();
    made(&verus.lane.path("evidence"));
    let end = verus.lane.path("evidence/exit.txt");
    fs::write(&end, "0\n").expect("the end of an earlier run");
    let step = verus.run(&[("STUB_CURL_EXIT", "22"), ("STUB_EXIT", "0")]);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(!end.exists(), "the end of an earlier run stands");
    assert_eq!(verus.fetches(), ["fetch"]);
    assert!(
        verus.failure().contains("fetch failed"),
        "{}",
        verus.failure()
    );
}

#[test]
fn a_verus_install_over_a_mount_at_or_below_its_cache_entry_leaves_the_mount_and_fetches_nothing() {
    for below in ["/mounted", ""] {
        let verus = Verus::new();
        verus.cached();
        let Some(startup) = mounting(&verus.lane, below) else {
            return;
        };
        let step = verus.run(&[("BASH_ENV", &startup), ("STUB_EXIT", "0")]);
        assert_eq!(step.code, Some(1), "{}", step.stderr);
        assert_eq!(verus.fetches(), Vec::<String>::new());
        let kept = fs::read_to_string(verus.root.join("kept"));
        assert_eq!(kept.ok().as_deref(), Some("mounted\n"), "{}", step.stderr);
        assert!(
            verus.failure().contains("rm -rf --one-file-system"),
            "{}",
            verus.failure()
        );
    }
}

/// The declaration check runs before the identity step, whose refusal reinstalls the cached release.
/// A refused declaration therefore fails the lane with the declaration's reason and preserves the
/// cached release. A separate control run confirms that an accepted declaration reaches the identity
/// step.
#[test]
fn the_verus_lane_stops_before_running_a_refused_or_empty_command() {
    let verus = Verus::new();
    fs::create_dir_all(verus.prefix.join("verus-x86-linux")).expect("the cache is made");
    let rows = [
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
    ];
    for (code, output, error, reason) in rows {
        let _ = fs::remove_file(verus.lane.path("evidence/failure.txt"));
        let step = verus.run(&[
            ("STUB_DECL_EXIT", code),
            ("STUB_DECL_OUTPUT", output),
            ("STUB_DECL_ERROR", error),
            ("STUB_IDENTITY_EXIT", "2"),
            ("STUB_EXIT", "0"),
        ]);
        assert_ne!(step.code, Some(0), "{output:?} {error:?}");
        let failure = verus.failure();
        assert!(failure.contains(reason), "{output:?} {error:?}: {failure}");
        assert!(!failure.contains("first"), "{failure}");
        assert!(
            !verus.lane.path("identities").exists(),
            "the identity step ran before the declaration check"
        );
        assert!(
            verus.fetches().is_empty(),
            "a refused declaration reinstalled the cached release"
        );
        assert!(verus.prefix.join("verus-x86-linux").is_dir());
        assert!(!verus.lane.path("evidence/verus.txt").exists());
        assert!(!verus.lane.path("evidence/verus.exit").exists());
    }
    let step = verus.run(&[
        ("STUB_DECL_EXIT", "0"),
        ("STUB_DECL_OUTPUT", "verus\n"),
        ("STUB_DECL_ERROR", ""),
        ("STUB_IDENTITY_EXIT", "2"),
        ("STUB_EXIT", "0"),
    ]);
    assert_ne!(step.code, Some(0));
    let identities = verus.lane.read("identities");
    assert_eq!(identities.lines().count(), 2, "{}", verus.failure());
    let host = format!("identity {}", verus.lane.bin().display());
    assert_eq!(identities.lines().collect::<Vec<_>>(), [&host, &host]);
    assert_eq!(verus.fetches(), ["fetch"]);
}

/// The lane copies the dependency file beside the library artifact that the check's message names,
/// even when another `kestrike` unit has a newer dependency file there, and the tool's `judge` then
/// refuses the evidence.
#[test]
fn the_verus_lane_records_the_dep_info_of_this_checks_library_artifact() {
    let verus = Verus::new();
    verus.cached();
    let deps = verus.lane.path("deps");
    made(&deps);
    fs::write(
        deps.join("kestrike-0000000000000001.d"),
        "library check: crates/kestrike/src/lib.rs\n",
    )
    .expect("the dependency file is written");
    let decoy = deps.join("kestrike-0000000000000002.d");
    fs::write(&decoy, "test harness: crates/kestrike/src/lib.rs\n").expect("the decoy is written");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(&decoy)
        .and_then(|file| file.set_modified(later))
        .expect("the decoy's time is set");
    let artifact = |name: &str, file: &str| {
        format!(
            "{{\"reason\": \"compiler-artifact\", \"target\": {{\"name\": \"{name}\", \"kind\": [\"lib\"]}}, \"profile\": {{\"test\": false}}, \"filenames\": [\"{}\"], \"fresh\": true}}\n",
            deps.join(file).display()
        )
    };
    let messages = [
        artifact("libc", "liblibc-0000000000000003.rmeta"),
        artifact("kestrike", "libkestrike-0000000000000001.rmeta"),
        "{\"reason\": \"build-finished\", \"success\": true}\n".to_owned(),
        "    Finished `dev` profile\n".to_owned(),
    ];
    fs::write(verus.lane.path("run"), messages.concat()).expect("the run is written");
    let run = verus.lane.path("run");
    let step = verus.run(&[
        ("STUB_IDENTITY_EXIT", "0"),
        ("STUB_RUN", run.to_str().expect("the scratch path is UTF-8")),
    ]);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(
        verus
            .failure()
            .contains("the Verus judgment refused: unreadable "),
        "{}",
        verus.failure()
    );
    assert!(
        verus.failure().contains("evidence/identity.json: "),
        "{}",
        verus.failure()
    );
    for document in ["evidence/report.json", "evidence/receipt.json"] {
        assert!(verus.lane.path(document).is_file(), "{document}");
    }
    assert_eq!(
        verus.lane.read("evidence/cargo.d"),
        "library check: crates/kestrike/src/lib.rs\n"
    );
    assert_eq!(verus.lane.read("evidence/exit.txt"), "2\n");
    for (at, code) in [(":", 0), ("echo '# resolved' >> Cargo.lock", 1)] {
        let step = verus.run(&[
            ("STUB_IDENTITY_EXIT", "0"),
            ("STUB_RUN", run.to_str().expect("the scratch path is UTF-8")),
            ("STUB_AT_JUDGE", at),
        ]);
        assert_eq!(step.code, Some(code), "{at}: {}", step.stderr);
        let end = fs::read_to_string(verus.lane.path("evidence/exit.txt"));
        let wanted = (code == 0).then_some("0\n");
        assert_eq!(
            end.ok().as_deref(),
            wanted,
            "{at}: the closing check decides"
        );
    }
}

#[test]
fn a_verus_run_that_exits_125_129_or_137_fails_the_lane_ahead_of_its_judgment() {
    let unread = "the exit of the Verus run was not read, or its stop did not complete (125)";
    let stopped = "a stop by SIGHUP (129) or SIGKILL (137)";
    for (code, said) in [
        (125, unread.to_owned()),
        (129, format!("the Verus run ended with 129, {stopped}")),
        (137, format!("the Verus run ended with 137, {stopped}")),
    ] {
        let verus = Verus::new();
        verus.cached();
        let step = verus.run(&[
            ("STUB_DECL_EXIT", "0"),
            ("STUB_DECL_OUTPUT", &format!("sh\n-c\nexit {code}\n")),
            ("STUB_DECL_ERROR", ""),
            ("STUB_IDENTITY_EXIT", "0"),
        ]);
        assert_eq!(step.code, Some(1), "{code}: {}", step.stderr);
        assert_eq!(
            verus.failure(),
            format!("{said}; the lane judges no run behind it; see verus.txt\n")
        );
        assert_eq!(verus.lane.read("evidence/verus.exit"), format!("{code}\n"));
        assert_eq!(verus.lane.read("evidence/exit.txt"), format!("{code}\n"));
        for behind in ["check.txt", "report.json", "receipt.json"] {
            let path = verus.lane.path(&format!("evidence/{behind}"));
            assert!(
                !path.exists(),
                "{code}: {behind} stands behind the refused run"
            );
        }
    }
}
