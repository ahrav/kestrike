use std::fs::DirBuilder;
use std::os::fd::AsFd;
use std::os::unix::fs::DirBuilderExt;

use kestrike_tools::git::caller_environ;
use kestrike_tools::research_artifacts::scan;

use super::{ALLOWED, HASH, Repo, TOOL, summary};
use crate::pre_push_checks::push::{Run, finished, spawn_with_input};
use crate::restart::{expect_child, started_again};

const ADMISSIONS: &str = "verification/end-to-end-benchmarks.json";

const PACKAGE: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";

const KEYS: &str = "is not an object with the keys manifest, name and reason alone";

fn bench() -> String {
    format!("{PACKAGE}\n[[bench]]\nname = \"paths\"\npath = \"src/bench.rs\"\nharness = false\n")
}

/// `quoted` writes `text` as a JSON string, escaping `"`, `\` and each control character.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", u32::from(control)));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// `object` writes the pairs of `members` as a JSON object, each value already written as JSON.
fn object(members: &[(&str, String)]) -> String {
    let members: Vec<String> = members
        .iter()
        .map(|(key, value)| format!("{}: {value}", quoted(key)))
        .collect();
    format!("{{{}}}", members.join(", "))
}

/// `admitted` is the admissions file for `entries`: three strings are a manifest, a name and a
/// reason, and two are a path and a reason.
fn admitted(entries: &[&[&str]]) -> String {
    let entries: Vec<String> = entries
        .iter()
        .map(|entry| {
            let keys: &[&str] = if entry.len() == 3 {
                &["manifest", "name", "reason"]
            } else {
                &["path", "reason"]
            };
            let members: Vec<(&str, String)> = keys
                .iter()
                .zip(entry.iter())
                .map(|(key, value)| (*key, quoted(value)))
                .collect();
            object(&members)
        })
        .collect();
    list_of(&entries)
}

fn commit_index(repo: &Repo, message: &str) {
    repo.git(&["commit", "-q", "-m", message]);
}

/// `unjudged` asserts that the scan of `HEAD` exits 2 with nothing on standard output and one line
/// on standard error that opens with `{TOOL}: ` and `message`.
fn unjudged(repo: &Repo, message: &str) {
    let run = repo.scan(&[]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{message}: {}",
        run.stderr
    );
    let prefix = format!("{TOOL}: {message}");
    assert!(
        run.stderr.starts_with(&prefix)
            && run.stderr.ends_with('\n')
            && run.stderr.matches('\n').count() == 1,
        "{message}: {}",
        run.stderr
    );
}

#[test]
fn a_planted_bench_target_is_refused() {
    let repo = Repo::new("planted");
    repo.commit(&[("crates/demo/Cargo.toml", bench())]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml paths"]);
}

#[test]
fn every_manifest_of_the_tree_is_read() {
    let repo = Repo::new("every-manifest");
    repo.commit(&[
        (
            "Cargo.toml",
            "[workspace]\n\n[[bench]]\nname = \"root\"\n".to_owned(),
        ),
        (
            "tools/own/workspace/Cargo.toml",
            format!("{PACKAGE}\n[workspace]\n\n[[bench]]\nname = \"nested\"\n"),
        ),
    ]);
    repo.refused(&[
        "bench-target:Cargo.toml root",
        "bench-target:tools/own/workspace/Cargo.toml nested",
    ]);
}

#[test]
fn an_inline_array_and_a_lone_table_declare_bench_targets_too() {
    let repo = Repo::new("inline");
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("bench = [{{ name = \"first\" }}, {{ name = \"second\" }}]\n{PACKAGE}"),
    )]);
    repo.refused(&[
        "bench-target:crates/demo/Cargo.toml first",
        "bench-target:crates/demo/Cargo.toml second",
    ]);
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("{PACKAGE}\n[bench]\nname = \"lone\"\n"),
    )]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml lone"]);
    repo.commit(&[("crates/demo/Cargo.toml", format!("bench = true\n{PACKAGE}"))]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml (unnamed)"]);
}

#[test]
fn a_bench_target_without_a_name_is_refused_unnamed() {
    let repo = Repo::new("unnamed");
    let manifest =
        format!("{PACKAGE}\n[[bench]]\npath = \"src/bench.rs\"\n\n[[bench]]\nname = 7\n");
    repo.commit(&[("crates/demo/Cargo.toml", manifest)]);
    repo.refused(&[
        "bench-target:crates/demo/Cargo.toml (unnamed)",
        "bench-target:crates/demo/Cargo.toml (unnamed)",
    ]);
}

#[test]
fn a_name_that_holds_a_line_break_prints_quoted_on_one_line() {
    let repo = Repo::new("line-break");
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("{PACKAGE}\n[[bench]]\nname = \"a\\nrefuses forged:line\"\n"),
    )]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml 'a\\nrefuses forged:line'"]);
}

#[test]
fn refusals_print_sorted_and_one_file_can_be_refused_twice() {
    let repo = Repo::new("sorted");
    repo.commit(&[
        ("crates/demo/Cargo.toml", bench()),
        ("crates/demo/benches/perf.data", "\n".to_owned()),
        ("a.folded", "\n".to_owned()),
    ]);
    repo.refused(&[
        "bench-target:crates/demo/Cargo.toml paths",
        "benches-path:crates/demo/benches/perf.data lies under a benches directory",
        "profile-output:a.folded is named as folded stacks",
        "profile-output:crates/demo/benches/perf.data is named as perf data",
    ]);
}

#[test]
fn the_head_s_tree_is_judged_and_not_the_worktree_or_the_index() {
    let repo = Repo::new("head-tree");
    let planted = repo.commit(&[("crates/demo/Cargo.toml", bench())]);
    repo.commit(&[("crates/demo/Cargo.toml", ALLOWED.to_owned())]);
    repo.write(b"crates/demo/benches/hot.rs", b"fn main() {}\n");
    repo.write(b"staged.folded", b"\n");
    repo.git(&["add", "--", "staged.folded"]);
    repo.passes();
    let run = repo.scan(&["--head", &planted]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(1),
            "refuses bench-target:crates/demo/Cargo.toml paths\n",
            summary(&planted, 1)
        )
    );
}

#[test]
fn a_replaced_head_is_judged_by_its_own_tree() {
    let repo = Repo::new("replaced-manifest");
    let planted = repo.commit(&[("crates/demo/Cargo.toml", bench())]);
    repo.git(&["replace", &planted, &repo.base]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml paths"]);
}

#[test]
fn an_admitted_end_to_end_benchmark_passes_and_the_same_tree_without_its_admission_is_refused() {
    let repo = Repo::new("admitted");
    let refused = [
        "bench-target:crates/demo/Cargo.toml serve",
        "benches-path:crates/demo/benches/serve.rs lies under a benches directory",
        "benches-path:crates/demo/benches/serve/load.rs lies under a benches directory",
    ];
    repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"serve\"\nharness = false\n"),
        ),
        ("crates/demo/benches/serve.rs", "fn main() {}\n".to_owned()),
        ("crates/demo/benches/serve/load.rs", "\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/Cargo.toml", "serve", "drives a whole GET"]]),
        ),
    ]);
    repo.passes();
    repo.commit(&[(ADMISSIONS, admitted(&[]))]);
    repo.refused(&refused);
    repo.git(&["rm", "-q", "--", ADMISSIONS]);
    commit_index(&repo, "no admissions file");
    repo.refused(&refused);
}

#[test]
fn an_admission_admits_its_own_target_and_paths_alone() {
    let repo = Repo::new("own-target");
    let mut files: Vec<(&str, String)> = vec![
        (
            "crates/demo/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"serve\"\n\n[[bench]]\nname = \"hot\"\n"),
        ),
        (
            "crates/other/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"serve\"\n"),
        ),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/Cargo.toml", "serve", "drives a whole GET"]]),
        ),
    ];
    for path in [
        "crates/demo/benches/serve.rs",
        "crates/demo/benches/server.rs",
        "crates/demo/benches/serve.tsv",
        "crates/demo/benches/served/x.rs",
        "crates/other/benches/serve.rs",
        "crates/demo/nested/benches/serve.rs",
        "crates/demo/benches/serve/perf.data",
    ] {
        files.push((path, "\n".to_owned()));
    }
    repo.commit(&files);
    repo.refused(&[
        "bench-target:crates/demo/Cargo.toml hot",
        "bench-target:crates/other/Cargo.toml serve",
        "benches-path:crates/demo/benches/serve.tsv lies under a benches directory",
        "benches-path:crates/demo/benches/served/x.rs lies under a benches directory",
        "benches-path:crates/demo/benches/server.rs lies under a benches directory",
        "benches-path:crates/demo/nested/benches/serve.rs lies under a benches directory",
        "benches-path:crates/other/benches/serve.rs lies under a benches directory",
        "profile-output:crates/demo/benches/serve/perf.data is named as perf data",
    ]);
}

#[test]
fn an_admission_of_the_root_manifest_covers_the_root_s_benches() {
    let repo = Repo::new("root-benches");
    repo.commit(&[
        ("benches/serve.rs", "\n".to_owned()),
        (
            "Cargo.toml",
            format!("{PACKAGE}\n[workspace]\nmembers = [\"crates/*\"]\n"),
        ),
        (
            ADMISSIONS,
            admitted(&[&["Cargo.toml", "serve", "drives a whole GET"]]),
        ),
    ]);
    repo.passes();
}

#[test]
fn an_admission_that_admits_nothing_is_refused() {
    let repo = Repo::new("admits-nothing");
    repo.commit(&[(
        ADMISSIONS,
        admitted(&[
            &["crates/demo/Cargo.toml", "serve", "drives a whole GET"],
            &["crates/gone/Cargo.toml", "old", "its crate left"],
        ]),
    )]);
    repo.refused(&[
        "stale-admission:crates/demo/Cargo.toml serve admits no bench target and no path",
        "stale-admission:crates/gone/Cargo.toml old admits no bench target and no path",
    ]);
    repo.commit(&[("crates/demo/benches/serve/load.rs", "\n")]);
    repo.refused(&[
        "stale-admission:crates/gone/Cargo.toml old admits no bench target and no path",
    ]);
    repo.commit(&[(
        "crates/gone/Cargo.toml",
        format!("{PACKAGE}\n[[bench]]\nname = \"old\"\npath = \"src/old.rs\"\n"),
    )]);
    repo.passes();
}

#[test]
fn an_admission_whose_manifest_the_tree_lacks_admits_no_path() {
    let repo = Repo::new("lacks-manifest");
    repo.commit(&[
        ("pkg/benches/foo.rs", "fn main() {}\n".to_owned()),
        ("pkg/benches/foo/load.rs", "\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[&["pkg/Cargo.toml", "foo", "drives a whole GET"]]),
        ),
    ]);
    repo.refused(&[
        "benches-path:pkg/benches/foo.rs lies under a benches directory",
        "benches-path:pkg/benches/foo/load.rs lies under a benches directory",
        "stale-admission:pkg/Cargo.toml foo admits no bench target and no path",
    ]);
    repo.commit(&[("pkg/Cargo.toml", PACKAGE)]);
    repo.passes();
}

#[test]
fn a_manifest_or_an_admissions_file_that_is_a_link_gives_no_verdict() {
    let repo = Repo::new("links");
    let entry = admitted(&[&["pkg/Cargo.toml", "foo", "drives a whole GET"]]);
    repo.commit(&[
        ("pkg/benches/foo.rs", "fn main() {}\n"),
        (ADMISSIONS, entry.as_str()),
    ]);
    repo.stage("120000", &repo.blob(b"x=1"), b"pkg/Cargo.toml");
    commit_index(&repo, "a manifest that is a link whose text is TOML");
    unjudged(
        &repo,
        "pkg/Cargo.toml is a link or a submodule, and no regular file\n",
    );
    repo.git(&["rm", "-q", "--cached", "--", "pkg/Cargo.toml", ADMISSIONS]);
    repo.write(b"elsewhere.json", entry.as_bytes());
    repo.git(&["add", "--", "elsewhere.json"]);
    repo.stage(
        "120000",
        &repo.blob(b"{\"admitted\": []}"),
        ADMISSIONS.as_bytes(),
    );
    commit_index(
        &repo,
        "an admissions file that is a link whose text is JSON",
    );
    unjudged(
        &repo,
        &format!("{ADMISSIONS} is a link or a submodule, and no regular file\n"),
    );
}

#[test]
fn an_entry_admits_no_path_that_is_a_link() {
    let repo = Repo::new("link-paths");
    repo.commit(&[
        ("pkg/Cargo.toml", PACKAGE.to_owned()),
        ("pkg/benches/foo/load.rs", "\n".to_owned()),
        ("tools/bench/run.sh", "\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[
                &["pkg/Cargo.toml", "foo", "drives a whole GET"],
                &["tools/bench/", "starts the whole GET"],
            ]),
        ),
    ]);
    repo.passes();
    let link = repo.blob(b"/outside/bench.rs");
    for name in ["pkg/benches/foo.rs", "tools/bench/outside.rs"] {
        repo.stage("120000", &link, name.as_bytes());
    }
    commit_index(&repo, "links under the admitted paths");
    repo.refused(&[
        "bench-path:tools/bench/outside.rs has a component named bench",
        "benches-path:pkg/benches/foo.rs lies under a benches directory",
    ]);
    repo.git(&[
        "rm",
        "-q",
        "--",
        "pkg/benches/foo/load.rs",
        "tools/bench/run.sh",
    ]);
    commit_index(&repo, "the links alone");
    repo.refused(&[
        "bench-path:tools/bench/outside.rs has a component named bench",
        "benches-path:pkg/benches/foo.rs lies under a benches directory",
        "stale-admission:pkg/Cargo.toml foo admits no bench target and no path",
        "stale-admission:tools/bench/ admits no path the scan refuses",
    ]);
}

#[test]
fn a_target_entry_admits_no_path_that_cargo_builds_no_target_from() {
    let repo = Repo::new("cargo-builds");
    let manifest = |rest: &str| ("pkg/Cargo.toml", format!("{PACKAGE}{rest}"));
    let file = "benches-path:pkg/benches/foo.rs lies under a benches directory";
    let stale = "stale-admission:pkg/Cargo.toml foo admits no bench target and no path";
    repo.commit(&[
        ("pkg/benches/foo.rs", "fn main() {}\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[&["pkg/Cargo.toml", "foo", "drives a whole GET"]]),
        ),
        (
            "pkg/Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n".to_owned(),
        ),
    ]);
    repo.refused(&[file, stale]);
    repo.commit(&[manifest("autobenches = false\n")]);
    repo.refused(&[file, stale]);
    repo.commit(&[manifest(
        "autobenches = false\n\n[[bench]]\nname = \"other\"\n",
    )]);
    repo.refused(&["bench-target:pkg/Cargo.toml other", file, stale]);
    repo.commit(&[manifest(
        "autobenches = false\n\n[[bench]]\nname = \"foo\"\n",
    )]);
    repo.passes();
    repo.commit(&[manifest("autobenches = true\n")]);
    repo.passes();
    repo.commit(&[
        manifest("\n[[bench]]\nname = \"foo\"\npath = \"src/e2e.rs\"\n"),
        ("pkg/src/e2e.rs", "fn main() {}\n".to_owned()),
    ]);
    repo.refused(&[file]);
    repo.commit(&[
        manifest("\n[[bench]]\nname = \"foo\"\npath = \"benches/foo.rs\"\n"),
        ("pkg/benches/foo/load.rs", "\n".to_owned()),
    ]);
    repo.passes();
    repo.commit(&[
        manifest("\n[[bench]]\nname = \"foo\"\npath = \"benches/foo/main.rs\"\n"),
        ("pkg/benches/foo/main.rs", "fn main() {}\n".to_owned()),
    ]);
    repo.refused(&[file]);
    repo.commit(&[manifest(
        "\n[[bench]]\nname = \"foo\"\npath = \"benches/foo/../../src/e2e.rs\"\n",
    )]);
    repo.refused(&[
        file,
        "benches-path:pkg/benches/foo/load.rs lies under a benches directory",
        "benches-path:pkg/benches/foo/main.rs lies under a benches directory",
    ]);
    repo.git(&["rm", "-q", "--", "pkg/benches/foo.rs"]);
    repo.commit(&[manifest(
        "\n[[bench]]\nname = \"foo\"\npath = \"benches/foo/main.rs\"\n",
    )]);
    repo.passes();
}

#[test]
fn a_benchmark_crate_in_a_dependency_table_is_refused() {
    let repo = Repo::new("crates");
    repo.commit(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\ndivan = \"0.1\"\n"
                .to_owned(),
        ),
        (
            "crates/demo/Cargo.toml",
            format!(
                "{PACKAGE}\n[dependencies]\nserde = \"1\"\niai_callgrind = \"0.14\"\n\n\
                 [dev-dependencies]\ncriterion = {{ version = \"0.5\", features = [\"html_reports\"] }}\n\
                 harness = {{ package = \"tango-bench\", version = \"0.6\" }}\n\n\
                 [build-dependencies]\nbencher = \"0.1\"\n\n\
                 [target.'cfg(unix)'.dev-dependencies]\nCriterion2 = \"2\"\n"
            ),
        ),
    ]);
    repo.refused(&[
        "bench-crate:Cargo.toml divan in workspace.dependencies",
        "bench-crate:crates/demo/Cargo.toml Criterion2 in target.cfg(unix).dev-dependencies",
        "bench-crate:crates/demo/Cargo.toml bencher in build-dependencies",
        "bench-crate:crates/demo/Cargo.toml criterion in dev-dependencies",
        "bench-crate:crates/demo/Cargo.toml iai_callgrind in dependencies",
        "bench-crate:crates/demo/Cargo.toml tango-bench in dev-dependencies",
    ]);
}

#[test]
fn a_crate_beside_the_benchmark_crates_passes() {
    let repo = Repo::new("near-crates");
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!(
            "{PACKAGE}\n[dependencies]\nserde = \"1\"\ncriterion-plot = \"0.5\"\n\
             workbench = {{ path = \"../workbench\" }}\n\
             criterion = {{ package = \"our-criteria\", version = \"1\" }}\n\
             \n[features]\ncriterion = []\n\n[package.metadata.divan]\ndivan = \"x\"\n"
        ),
    )]);
    repo.passes();
}

#[test]
fn an_entry_admits_a_path_a_line_and_a_crate_as_it_admits_a_bench_target() {
    let repo = Repo::new("entry-admits");
    let feature = format!("{HASH}![feature(test)]\n");
    let line = format!("{HASH}[bench]\nfn load() {{}}\n");
    repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!(
                "{PACKAGE}\n[[bench]]\nname = \"serve\"\nharness = false\n\n\
                 [dev-dependencies]\ncriterion = \"0.5\"\n"
            ),
        ),
        ("crates/demo/benches/serve.rs", feature),
        ("crates/demo/src/bench/load.rs", line),
        ("tools/bench", "\n".to_owned()),
        (
            "crates/other/Cargo.toml",
            format!("{PACKAGE}\n[dev-dependencies]\ncriterion = \"0.5\"\n"),
        ),
        (
            ADMISSIONS,
            admitted(&[
                &["crates/demo/Cargo.toml", "serve", "drives a whole GET"],
                &["crates/demo/src/bench/", "the load of the whole GET"],
                &["tools/bench", "starts the whole GET"],
            ]),
        ),
    ]);
    repo.refused(&["bench-crate:crates/other/Cargo.toml criterion in dev-dependencies"]);
    repo.commit(&[(
        ADMISSIONS,
        admitted(&[
            &["crates/demo/src/bench", "no directory without its /"],
            &["tools/", "admits what the scan refuses below it"],
        ]),
    )]);
    repo.refused(&[
        "bench-crate:crates/demo/Cargo.toml criterion in dev-dependencies",
        "bench-crate:crates/other/Cargo.toml criterion in dev-dependencies",
        "bench-line:crates/demo/benches/serve.rs line 1 holds #![feature(test)]",
        "bench-line:crates/demo/src/bench/load.rs line 1 holds #[bench]",
        "bench-path:crates/demo/src/bench/load.rs has a component named bench",
        "bench-target:crates/demo/Cargo.toml serve",
        "benches-path:crates/demo/benches/serve.rs lies under a benches directory",
        "stale-admission:crates/demo/src/bench admits no path the scan refuses",
    ]);
}

#[test]
fn a_path_entry_that_admits_nothing_the_scan_refuses_is_refused() {
    let repo = Repo::new("path-nothing");
    repo.commit(&[
        ("crates/demo/perf.data", "\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[
                &["crates/demo/src/lib.rs", "a file no clause refuses"],
                &["crates/gone/bench/", "its directory left"],
                &[
                    "crates/demo/perf.data",
                    "a profiler's output has no admission",
                ],
            ]),
        ),
    ]);
    repo.refused(&[
        "profile-output:crates/demo/perf.data is named as perf data",
        "stale-admission:crates/demo/perf.data admits no path the scan refuses",
        "stale-admission:crates/demo/src/lib.rs admits no path the scan refuses",
        "stale-admission:crates/gone/bench/ admits no path the scan refuses",
    ]);
}

#[test]
fn a_benchmark_crate_the_workspace_declares_for_an_admitted_target_is_refused_at_the_root() {
    let repo = Repo::new("workspace-crate");
    let member = format!("{PACKAGE}\n[[bench]]\nname = \"serve\"\nharness = false\n");
    repo.commit(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\ncriterion = \"0.5\"\n"
                .to_owned(),
        ),
        (
            "crates/demo/Cargo.toml",
            format!("{member}\n[dev-dependencies]\ncriterion.workspace = true\n"),
        ),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/Cargo.toml", "serve", "drives a whole GET"]]),
        ),
    ]);
    repo.refused(&["bench-crate:Cargo.toml criterion in workspace.dependencies"]);
    repo.commit(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n".to_owned(),
        ),
        (
            "crates/demo/Cargo.toml",
            format!("{member}\n[dev-dependencies]\ncriterion = \"0.5\"\n"),
        ),
    ]);
    repo.passes();
}

#[test]
fn an_entry_for_the_root_manifest_admits_no_crate_of_the_workspace_table() {
    let repo = Repo::new("root-crate");
    let root = format!(
        "{PACKAGE}\n[[bench]]\nname = \"serve\"\n\n[dev-dependencies]\ndivan = \"0.1\"\n\n\
         [workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\ncriterion = \"0.5\"\n"
    );
    repo.commit(&[
        ("Cargo.toml", root),
        ("benches/serve.rs", "fn main() {}\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[&["Cargo.toml", "serve", "drives a whole GET"]]),
        ),
    ]);
    repo.refused(&["bench-crate:Cargo.toml criterion in workspace.dependencies"]);
}

#[test]
fn a_crate_alone_keeps_no_target_entry_in_use() {
    let repo = Repo::new("crate-alone");
    repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!("{PACKAGE}\n[dev-dependencies]\ndivan = \"0.1\"\n"),
        ),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/Cargo.toml", "serve", "drives a whole GET"]]),
        ),
    ]);
    repo.refused(&[
        "bench-crate:crates/demo/Cargo.toml divan in dev-dependencies",
        "stale-admission:crates/demo/Cargo.toml serve admits no bench target and no path",
    ]);
}

/// `entry` starts with `manifest` = `"crates/demo/Cargo.toml"`, `name` = `"serve"` and `reason` =
/// `"drives a whole GET"`. It applies `changes` in order using each supplied value verbatim,
/// replacing existing values and appending new keys, and it omits members whose final value is empty.
fn entry(changes: &[(&str, &str)]) -> String {
    let mut members = vec![
        ("manifest", quoted("crates/demo/Cargo.toml")),
        ("name", quoted("serve")),
        ("reason", quoted("drives a whole GET")),
    ];
    for &(key, value) in changes {
        match members.iter_mut().find(|(name, _)| *name == key) {
            Some(member) => member.1 = value.to_owned(),
            None => members.push((key, value.to_owned())),
        }
    }
    members.retain(|(_, value)| !value.is_empty());
    object(&members)
}

#[test]
fn an_admissions_file_off_its_form_gives_no_verdict() {
    let repo = Repo::new("off-form");
    let file = ADMISSIONS;
    let shape = format!("{file} is not an object whose one key `admitted` holds a list\n");
    let keys =
        |at: usize| format!("{file}: entry {at} {KEYS}, or with the keys path and reason alone\n");
    let at0 = |why: &str| format!("{file}: entry 0 {why}\n");
    let whole = entry(&[]);
    let path =
        |path: &str, reason: &str| object(&[("path", quoted(path)), ("reason", quoted(reason))]);
    let mut cases: Vec<(String, String)> = vec![
        (
            "not json".to_owned(),
            format!("{file} is not JSON: expected a value at byte 0\n"),
        ),
        (format!("[{whole}]"), shape.clone()),
        (
            format!("{{\"admitted\": [{whole}], \"note\": \"\"}}"),
            shape.clone(),
        ),
        (format!("{{\"admitted\": {{\"serve\": {whole}}}}}"), shape),
        (list_of(&[quoted("serve")]), keys(0)),
        (
            list_of(&["[\"manifest\", \"name\", \"reason\"]".to_owned()]),
            keys(0),
        ),
        (list_of(&[whole.clone(), entry(&[("reason", "")])]), keys(1)),
        (list_of(&[entry(&[("owner", "\"x\"")])]), keys(0)),
        (
            list_of(&[entry(&[("reason", "[\"a\"]")])]),
            at0("holds a value that is not a string"),
        ),
        (
            list_of(&[entry(&[("name", &quoted(" \t"))])]),
            at0("names no target"),
        ),
        (
            list_of(&[entry(&[("reason", &quoted(" \n"))])]),
            at0("gives no reason"),
        ),
        (
            list_of(&[entry(&[("manifest", &quoted("crates/demo"))])]),
            at0("names a manifest that is no Cargo.toml path"),
        ),
        (
            list_of(&[entry(&[("manifest", &quoted("crates/demo/NotCargo.toml"))])]),
            at0("names a manifest that is no Cargo.toml path"),
        ),
        (
            list_of(&[whole.clone(), entry(&[("reason", &quoted("again"))])]),
            format!("{file}: entry 1 repeats serve of crates/demo/Cargo.toml\n"),
        ),
        (
            list_of(&[entry(&[("path", &quoted("crates/demo/benches/"))])]),
            keys(0),
        ),
        (
            list_of(&[object(&[("path", quoted("crates/demo/benches/"))])]),
            keys(0),
        ),
        (
            list_of(&[object(&[
                ("path", quoted("crates/demo/benches/")),
                ("name", quoted("serve")),
            ])]),
            keys(0),
        ),
        (
            list_of(&[object(&[
                ("path", "[\"crates/demo/benches/\"]".to_owned()),
                ("reason", quoted("a")),
            ])]),
            at0("holds a value that is not a string"),
        ),
        (
            list_of(&[path("crates/demo/benches/", " ")]),
            at0("gives no reason"),
        ),
    ];
    for refused in [
        "",
        "/",
        "/crates/demo/benches/",
        "crates//benches/",
        "crates/demo/benches//",
        "./crates/demo/benches/",
        "crates/demo/../demo/benches/",
    ] {
        cases.push((
            list_of(&[path(refused, "a")]),
            at0("names a path that is no path from the top of the tree"),
        ));
    }
    cases.push((
        list_of(&[
            path("crates/demo/benches/", "a"),
            path("crates/demo/benches/", "again"),
        ]),
        format!("{file}: entry 1 repeats crates/demo/benches/\n"),
    ));
    repo.commit(&[serve_target()]);
    for (text, message) in &cases {
        repo.commit(&[(ADMISSIONS, text)]);
        unjudged(&repo, message);
    }
    repo.commit(&[(ADMISSIONS, &b"{\"admitted\": [], \"\xff\": 1}"[..])]);
    unjudged(
        &repo,
        &format!("{file}: invalid utf-8 sequence of 1 bytes from index 18\n"),
    );
    repo.commit(&[(ADMISSIONS, list_of(&[whole]))]);
    repo.passes();
}

#[test]
fn a_manifest_the_scan_cannot_read_gives_no_verdict() {
    let repo = Repo::new("unread-manifest");
    repo.commit(&[("crates/demo/Cargo.toml", "[package\n")]);
    unjudged(
        &repo,
        "crates/demo/Cargo.toml is not TOML: unclosed table, expected `]`\n",
    );
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        &b"[package]\nname = \"\xff\"\n"[..],
    )]);
    unjudged(
        &repo,
        "crates/demo/Cargo.toml: invalid utf-8 sequence of 1 bytes from index 18\n",
    );
}

/// A carriage return and a line feed inside a multi-line string read as a line feed, so the target
/// `a\nb` is refused and the entry for `a\r\nb` admits nothing.
#[test]
fn a_target_named_across_a_carriage_return_is_refused_as_a_line_feed() {
    let repo = Repo::new("crlf-name");
    repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"\"\"a\r\nb\"\"\"\n"),
        ),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/Cargo.toml", "a\r\nb", "r"]]),
        ),
    ]);
    repo.refused(&[
        "bench-target:crates/demo/Cargo.toml 'a\\nb'",
        "stale-admission:crates/demo/Cargo.toml 'a\\r\\nb' admits no bench target and no path",
    ]);
}

#[test]
fn a_manifest_over_the_bound_gives_no_verdict_and_one_at_the_bound_is_judged() {
    let repo = Repo::new("bound");
    let content = format!("{PACKAGE}\n[[bench]]\nname = \"edge\"");
    let mut at_bound = vec![b'#'];
    at_bound.resize((1 << 20) - content.len() - 1, b' ');
    at_bound.push(b'\n');
    at_bound.extend_from_slice(content.as_bytes());
    repo.commit(&[("crates/demo/Cargo.toml", &at_bound)]);
    let (run, starts) = logged(&repo, &[], "at");
    let head = repo.git(&["rev-parse", "HEAD"]);
    super::assert_refused(
        &run,
        &head,
        &["bench-target:crates/demo/Cargo.toml edge"],
        "at",
    );
    let root = read_of(&repo, "Cargo.toml");
    let demo = read_of(&repo, "crates/demo/Cargo.toml");
    assert_eq!(starts, [BATCH.to_owned(), root.clone(), demo]);
    let mut over = vec![b' '];
    over.extend_from_slice(&at_bound);
    repo.commit(&[("crates/demo/Cargo.toml", &over)]);
    let (run, starts) = logged(&repo, &[], "over");
    let line = format!(
        "{TOOL}: crates/demo/Cargo.toml holds 1048577 bytes, over the 1048576 the scan reads\n"
    );
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (Some(2), "", line)
    );
    assert_eq!(starts, [BATCH.to_owned(), root]);
}

#[test]
fn a_submodule_at_a_manifest_s_path_gives_no_verdict() {
    let repo = Repo::new("gitlink");
    repo.stage("160000", &repo.base, b"pkg/Cargo.toml");
    commit_index(&repo, "a submodule named as a manifest");
    unjudged(
        &repo,
        "pkg/Cargo.toml is a link or a submodule, and no regular file\n",
    );
}

/// The manifest lists each harness crate in `dependencies`, `criterion` in `dev_dependencies` and
/// `divan` in `build_dependencies`. Lowercasing U+212A makes the quoted key match `benchmarking`,
/// and the refusal line keeps U+212A.
#[test]
fn each_harness_crate_is_refused_in_each_dependency_table() {
    let repo = Repo::new("harness-crates");
    let names = [
        "bencher",
        "benchmarking",
        "brunch",
        "codspeed",
        "codspeed-bencher-compat",
        "codspeed-criterion-compat",
        "codspeed-divan-compat",
        "criterion",
        "criterion-cycles-per-byte",
        "criterion-perf-events",
        "criterion2",
        "divan",
        "easybench",
        "glassbench",
        "gungraun",
        "iai",
        "iai-callgrind",
        "microbench",
        "tango-bench",
    ];
    let mut manifest = format!("{PACKAGE}\n[dependencies]\n");
    for name in names {
        manifest.push_str(&format!("{name} = \"1\"\n"));
    }
    manifest.push_str(
        "\"benchmar\u{212a}ing\" = \"1\"\n\n[dev_dependencies]\ncriterion = \"1\"\n\n\
         [build_dependencies]\ndivan = \"1\"\n",
    );
    repo.commit(&[("crates/demo/Cargo.toml", manifest)]);
    let mut lines: Vec<String> = names
        .iter()
        .map(|name| format!("bench-crate:crates/demo/Cargo.toml {name} in dependencies"))
        .collect();
    lines.extend([
        "bench-crate:crates/demo/Cargo.toml benchmar\u{212a}ing in dependencies".to_owned(),
        "bench-crate:crates/demo/Cargo.toml criterion in dev_dependencies".to_owned(),
        "bench-crate:crates/demo/Cargo.toml divan in build_dependencies".to_owned(),
    ]);
    lines.sort();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    repo.refused(&lines);
}

#[test]
fn a_path_entry_s_escaped_surrogate_admits_the_path_that_holds_its_byte() {
    let repo = Repo::new("surrogate-entry");
    repo.commit(&[(&b"tools/bench/\xff.rs"[..], &b"\n"[..])]);
    repo.refused(&["bench-path:'tools/bench/\\udcff.rs' has a component named bench"]);
    repo.commit(&[(
        ADMISSIONS,
        r#"{"admitted": [{"path": "tools/bench/\udcff.rs", "reason": "r"}]}"#,
    )]);
    repo.passes();
}

#[test]
fn a_trailing_comma_in_an_inline_table_declares_a_bench_target() {
    let repo = Repo::new("trailing-comma");
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("bench = [{{ name = \"a\", }}]\n{PACKAGE}"),
    )]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml a"]);
}

fn nested(depth: usize) -> String {
    format!("{}{}", "[".repeat(depth), "]".repeat(depth))
}

#[test]
fn arrays_nested_81_deep_give_no_verdict_and_80_deep_are_judged() {
    let repo = Repo::new("nesting");
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!(
            "{PACKAGE}\n[package.metadata]\nx = {}\n\n[[bench]]\nname = \"deep\"\n",
            nested(80)
        ),
    )]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml deep"]);
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("{PACKAGE}\n[package.metadata]\nx = {}\n", nested(81)),
    )]);
    unjudged(
        &repo,
        "crates/demo/Cargo.toml is not TOML: cannot recurse further; max recursion depth met\n",
    );
    repo.commit(&[("crates/demo/Cargo.toml", "[".repeat(1 << 20))]);
    unjudged(
        &repo,
        "crates/demo/Cargo.toml is not TOML: unquoted keys cannot be empty, expected letters, \
         numbers, `-`, `_`\n",
    );
}

/// The parser keeps the digits of an integer as text, so a manifest that holds `x = 0x` is judged
/// on its bench target.
#[test]
fn an_integer_kept_as_text_hides_no_bench_target() {
    let repo = Repo::new("integer-text");
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("{PACKAGE}x = 0x\n\n[[bench]]\nname = \"hex\"\n"),
    )]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml hex"]);
}

#[test]
fn a_manifest_whose_blob_the_store_lacks_gives_no_verdict() {
    let repo = Repo::new("lost-blob");
    repo.commit(&[("crates/demo/Cargo.toml", format!("{PACKAGE}# lost\n"))]);
    let id = repo.git(&["rev-parse", "HEAD:crates/demo/Cargo.toml"]);
    let object = repo.repo.join(".git/objects").join(&id[..2]).join(&id[2..]);
    std::fs::remove_file(&object).expect("the loose object is removed");
    unjudged(
        &repo,
        &format!(
            "crates/demo/Cargo.toml: git cat-file blob {id}: fatal: git cat-file {id}: bad file\n"
        ),
    );
}

fn serve_target() -> (&'static str, String) {
    (
        "crates/demo/Cargo.toml",
        format!("{PACKAGE}\n[[bench]]\nname = \"serve\"\n"),
    )
}

#[test]
fn a_repeated_key_of_the_admissions_file_takes_its_last_value() {
    let repo = Repo::new("repeated-key");
    let serve = entry(&[]);
    repo.commit(&[
        serve_target(),
        (
            ADMISSIONS,
            format!("{{\"admitted\": [{serve}], \"admitted\": []}}"),
        ),
    ]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml serve"]);
    repo.commit(&[(
        ADMISSIONS,
        format!("{{\"admitted\": [], \"admitted\": [{serve}]}}"),
    )]);
    repo.passes();
    let path = r#"{"path": "x", "path": "tools/bench/a.rs", "reason": "r"}"#;
    repo.commit(&[
        ("tools/bench/a.rs", "\n".to_owned()),
        (ADMISSIONS, list_of(&[serve.clone(), path.to_owned()])),
    ]);
    repo.passes();
    let blank = r#"{"path": "tools/bench/a.rs", "reason": "r", "reason": " "}"#;
    repo.commit(&[(ADMISSIONS, list_of(&[blank.to_owned()]))]);
    unjudged(&repo, &format!("{ADMISSIONS}: entry 0 gives no reason\n"));
    let separator = list_of(&[entry(&[("name", &quoted("\u{1c}"))])]);
    repo.commit(&[(ADMISSIONS, separator)]);
    unjudged(&repo, &format!("{ADMISSIONS}: entry 0 names no target\n"));
}

fn list_of(entries: &[String]) -> String {
    format!("{{\"admitted\": [{}]}}", entries.join(", "))
}

#[test]
fn an_escaped_surrogate_admits_only_the_byte_it_stands_for() {
    let repo = Repo::new("surrogate-control");
    repo.commit(&[
        (&b"tools/bench/\xff.rs"[..], &b"\n"[..]),
        (
            ADMISSIONS.as_bytes(),
            &br#"{"admitted": [{"path": "tools/bench/\udcfe.rs", "reason": "r"}]}"#[..],
        ),
    ]);
    repo.refused(&[
        "bench-path:'tools/bench/\\udcff.rs' has a component named bench",
        "stale-admission:'tools/bench/\\udcfe.rs' admits no path the scan refuses",
    ]);
    repo.commit(&[
        (&b"p\xff/Cargo.toml"[..], PACKAGE.as_bytes()),
        (&b"p\xff/benches/foo.rs"[..], &b"\n"[..]),
        (
            ADMISSIONS.as_bytes(),
            &br#"{"admitted": [{"manifest": "p\udcff/Cargo.toml", "name": "foo", "reason": "r"}, {"path": "tools/bench/\udcff.rs", "reason": "r"}]}"#[..],
        ),
    ]);
    repo.passes();
    repo.commit(&[(
        ADMISSIONS.as_bytes(),
        &br#"{"admitted": [{"manifest": "p\udcfe/Cargo.toml", "name": "foo", "reason": "r"}, {"path": "tools/bench/\udcff.rs", "reason": "r"}]}"#[..],
    )]);
    repo.refused(&[
        "benches-path:'p\\udcff/benches/foo.rs' lies under a benches directory",
        "stale-admission:'p\\udcfe/Cargo.toml' foo admits no bench target and no path",
    ]);
}

#[test]
fn the_admissions_file_gives_its_line_ahead_of_the_manifests_which_go_in_listing_order() {
    let repo = Repo::new("unread-order");
    repo.commit(&[("Cargo.toml", "[package\n"), (ADMISSIONS, "[]")]);
    unjudged(
        &repo,
        &format!("{ADMISSIONS} is not an object whose one key `admitted` holds a list\n"),
    );
    repo.commit(&[
        ("Cargo.toml", "[workspace]\n"),
        (ADMISSIONS, "{\"admitted\": []}"),
    ]);
    repo.commit(&[
        ("b/Cargo.toml", "[package\n"),
        ("a/Cargo.toml", "[package\n"),
    ]);
    unjudged(
        &repo,
        "a/Cargo.toml is not TOML: unclosed table, expected `]`\n",
    );
}

#[test]
fn a_replaced_manifest_or_admissions_blob_is_judged_by_its_own_bytes() {
    let repo = Repo::new("replaced-blob");
    repo.commit(&[
        ("crates/demo/Cargo.toml", bench()),
        (ADMISSIONS, admitted(&[])),
    ]);
    let planted = repo.git(&["rev-parse", "HEAD:crates/demo/Cargo.toml"]);
    let allowed = repo.git(&[
        "rev-parse",
        &format!("{}:crates/demo/Cargo.toml", repo.base),
    ]);
    repo.git(&["replace", &planted, &allowed]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml paths"]);
    let empty = repo.git(&["rev-parse", &format!("HEAD:{ADMISSIONS}")]);
    let admits = repo
        .blob(admitted(&[&["crates/demo/Cargo.toml", "paths", "drives a whole GET"]]).as_bytes());
    repo.git(&["replace", &empty, &admits]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml paths"]);
}

#[test]
fn an_admissions_file_over_the_bound_gives_no_verdict_and_one_at_the_bound_is_judged() {
    let repo = Repo::new("admissions-bound");
    let mut at_bound = admitted(&[&["missing.rs", "r"]]).into_bytes();
    at_bound.pop();
    at_bound.resize((1 << 20) - 1, b' ');
    at_bound.push(b'}');
    repo.commit(&[(ADMISSIONS, &at_bound)]);
    let (run, starts) = logged(&repo, &[], "at");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let stale = ["stale-admission:missing.rs admits no path the scan refuses"];
    super::assert_refused(&run, &head, &stale, "at");
    let reads = [
        BATCH.to_owned(),
        read_of(&repo, ADMISSIONS),
        read_of(&repo, "Cargo.toml"),
        read_of(&repo, "crates/demo/Cargo.toml"),
    ];
    assert_eq!(starts, reads);
    let mut over = vec![b' '];
    over.extend_from_slice(&at_bound);
    repo.commit(&[(ADMISSIONS, &over)]);
    let (run, starts) = logged(&repo, &[], "over");
    let line =
        format!("{TOOL}: {ADMISSIONS} holds 1048577 bytes, over the 1048576 the scan reads\n");
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (Some(2), "", line)
    );
    assert_eq!(starts, [BATCH]);
}

/// The arguments of the lookup that resolves every blob the scan reads, as Git's trace writes them.
const BATCH: &str = "cat-file '--batch-check=%(objectname)' -Z";

/// `read_of` is the trace's arguments of the read of the blob at `path` in `HEAD`.
fn read_of(repo: &Repo, path: &str) -> String {
    format!(
        "cat-file blob {}",
        repo.git(&["rev-parse", &format!("HEAD:{path}")])
    )
}

/// `logged` scans with `args` and Git's trace appended to `{name}.log` in the scratch directory, and
/// returns the run and the arguments of each `cat-file` that Git started, in order.
fn logged(repo: &Repo, args: &[&str], name: &str) -> (Run, Vec<String>) {
    let log = repo.temp.join(format!("{name}.log"));
    assert!(log.is_absolute(), "{}", log.display());
    let mut command = repo.tool(args, &repo.repo);
    command.env("GIT_TRACE", &log);
    let run = finished(spawn_with_input(&mut command, ""));
    let trace = std::fs::read_to_string(&log).expect("the trace reads");
    let starts = trace
        .lines()
        .filter_map(|line| line.split_once("trace: built-in: git "))
        .map(|(_, words)| words)
        .filter(|words| words.starts_with("cat-file "))
        .map(str::to_owned)
        .collect();
    (run, starts)
}

#[test]
fn a_value_nested_to_the_bound_and_a_dotted_key_of_81_parts_give_no_verdict() {
    let repo = Repo::new("deep-value");
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("x = {}", "[".repeat((1 << 20) - 4)),
    )]);
    unjudged(
        &repo,
        "crates/demo/Cargo.toml is not TOML: cannot recurse further; max recursion depth met\n",
    );
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("{}a = 1\n{PACKAGE}", "a.".repeat(80)),
    )]);
    unjudged(
        &repo,
        "crates/demo/Cargo.toml is not TOML: recursion limit\n",
    );
}

#[test]
fn an_entry_named_as_the_folded_line_feed_admits_the_target_named_across_a_carriage_return() {
    let repo = Repo::new("crlf-admitted");
    repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"\"\"a\r\nb\"\"\"\n"),
        ),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/Cargo.toml", "a\nb", "r"]]),
        ),
    ]);
    repo.passes();
}

#[test]
fn two_entries_that_cover_one_path_are_both_used() {
    let repo = Repo::new("two-covering");
    repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!("{PACKAGE}\n[dev-dependencies]\ncriterion = \"0.5\"\n"),
        ),
        ("crates/demo/benches/serve.rs", "fn main() {}\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[
                &["crates/demo/Cargo.toml", "serve", "drives a whole GET"],
                &["crates/demo/benches/", "the whole GET's sources"],
            ]),
        ),
    ]);
    repo.passes();
    repo.commit(&[(
        ADMISSIONS,
        admitted(&[&["crates/demo/benches/", "the whole GET's sources"]]),
    )]);
    repo.refused(&["bench-crate:crates/demo/Cargo.toml criterion in dev-dependencies"]);
}

/// With `autobenches = 0`, the scan admits `benches/foo.rs` by its entry. It reports the `bench`
/// array item `1` as `(unnamed)` and `{ name = "a" }` as `a`, refuses `criterion` whose `package` is
/// an integer, and reads the `path` of the later of two targets named `foo`.
#[test]
fn each_value_type_reads_as_the_reference_reads_it() {
    let repo = Repo::new("value-types");
    repo.commit(&[
        ("pkg/Cargo.toml", format!("{PACKAGE}autobenches = 0\n")),
        ("pkg/benches/foo.rs", "\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[&["pkg/Cargo.toml", "foo", "drives a whole GET"]]),
        ),
    ]);
    repo.passes();
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!(
            "bench = [1, {{ name = \"a\" }}]\n{PACKAGE}\n[dependencies]\n\
             criterion = {{ package = 1 }}\n"
        ),
    )]);
    repo.refused(&[
        "bench-crate:crates/demo/Cargo.toml criterion in dependencies",
        "bench-target:crates/demo/Cargo.toml (unnamed)",
        "bench-target:crates/demo/Cargo.toml a",
    ]);
    let twice = |first: &str, second: &str| {
        (
            "pkg/Cargo.toml",
            format!(
                "{PACKAGE}\n[[bench]]\nname = \"foo\"{first}\n\n[[bench]]\nname = \"foo\"{second}\n"
            ),
        )
    };
    repo.commit(&[
        ("crates/demo/Cargo.toml", PACKAGE.to_owned()),
        twice("\npath = \"src/x.rs\"", ""),
    ]);
    repo.passes();
    repo.commit(&[twice("", "\npath = \"src/x.rs\"")]);
    repo.refused(&["benches-path:pkg/benches/foo.rs lies under a benches directory"]);
}

fn nested_admissions(depth: usize) -> String {
    format!(
        "{{\"admitted\": {}{}, \"admitted\": []}}",
        "[".repeat(depth - 1),
        "]".repeat(depth - 1)
    )
}

#[test]
fn a_value_a_repeated_key_replaces_counts_toward_the_admissions_depth() {
    let repo = Repo::new("replaced-depth");
    repo.commit(&[(ADMISSIONS, nested_admissions(992))]);
    repo.passes();
    repo.commit(&[(ADMISSIONS, nested_admissions(993))]);
    unjudged(
        &repo,
        &format!("{ADMISSIONS} is not JSON: nesting deeper than 992 levels\n"),
    );
}

#[test]
fn a_carriage_return_the_fold_leaves_gives_no_verdict() {
    let repo = Repo::new("cr-cr-lf");
    repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"\"\"\r\r\nserve\"\"\"\n"),
        ),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/Cargo.toml", "serve", "r"]]),
        ),
    ]);
    let line =
        "crates/demo/Cargo.toml is not TOML: a carriage return stands outside a line break\n";
    unjudged(&repo, line);
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        "[package]\r\r\nname = \"demo\"\r\r\n",
    )]);
    unjudged(&repo, line);
}

#[test]
fn a_bench_line_behind_a_space_outside_ascii_keeps_no_path_entry_in_use() {
    let repo = Repo::new("credited");
    let separated = format!("\u{1f}{HASH}[bench]\nfn hot() {{}}\n");
    repo.commit(&[
        ("crates/demo/src/hot.rs", separated),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/src/hot.rs", "r"], &["crates/demo/src/", "r"]]),
        ),
    ]);
    repo.refused(&[
        "stale-admission:crates/demo/src/ admits no path the scan refuses",
        "stale-admission:crates/demo/src/hot.rs admits no path the scan refuses",
    ]);
    let wide = format!("\u{3000}{HASH}[bench]\nfn hot() {{}}\n");
    repo.commit(&[("crates/demo/src/hot.rs", wide)]);
    repo.refused(&[
        "stale-admission:crates/demo/src/ admits no path the scan refuses",
        "stale-admission:crates/demo/src/hot.rs admits no path the scan refuses",
    ]);
    let later = format!("\u{1f}{HASH}[bench]\nfn hot() {{}}\n {HASH}[bench]\nfn two() {{}}\n");
    repo.commit(&[("crates/demo/src/hot.rs", later)]);
    repo.passes();
    let near = format!("\u{1f}{HASH}[bench]\nfn hot() {{}}\n {HASH} feature x\n");
    let mixed = format!(" \u{1f}{HASH}[bench]\nfn hot() {{}}\n");
    for refused in [near, mixed] {
        repo.commit(&[("crates/demo/src/hot.rs", refused)]);
        repo.refused(&[
            "stale-admission:crates/demo/src/ admits no path the scan refuses",
            "stale-admission:crates/demo/src/hot.rs admits no path the scan refuses",
        ]);
    }
    for prefix in ["", "\t"] {
        let first = format!("{prefix}{HASH}[bench]\nfn hot() {{}}\n");
        repo.commit(&[("crates/demo/src/hot.rs", first)]);
        repo.passes();
    }
}

/// `literal_tree` writes a tree of `rows`, each a mode, a name and an object id, in the order given
/// with `git hash-object -t tree --literally`, and returns a commit of it.
fn literal_tree(repo: &Repo, rows: &[(&str, &[u8], &str)]) -> String {
    let mut bytes = Vec::new();
    for (mode, name, id) in rows {
        bytes.extend_from_slice(format!("{mode} ").as_bytes());
        bytes.extend_from_slice(name);
        bytes.push(0);
        bytes.extend((0..id.len()).step_by(2).map(|at| {
            u8::from_str_radix(&id[at..at + 2], 16).expect("an object id is hexadecimal")
        }));
    }
    let file = repo.temp.join("tree");
    std::fs::write(&file, &bytes).expect("the tree is written");
    let tree = repo.git(&[
        std::ffi::OsStr::new("hash-object"),
        std::ffi::OsStr::new("-t"),
        std::ffi::OsStr::new("tree"),
        std::ffi::OsStr::new("--literally"),
        std::ffi::OsStr::new("-w"),
        file.as_os_str(),
    ]);
    repo.git(&["commit-tree", &tree, "-m", "a literal tree"])
}

type Rows<'a> = Vec<(&'a str, &'a [u8], &'a str)>;

fn scan_literal(repo: &Repo, rows: &[(&str, &[u8], &str)]) -> Run {
    let commit = literal_tree(repo, rows);
    repo.scan(&["--head", &commit])
}

#[test]
fn a_manifest_the_tree_lists_twice_gives_no_verdict() {
    let repo = Repo::new("listed-twice");
    let id = repo.blob(PACKAGE.as_bytes());
    let link = repo.blob(b"elsewhere");
    let not_json = repo.blob(b"not json");
    let twice = |path: &str| format!("{TOOL}: git ls-tree: the tree lists {path} twice\n");
    let file = |name: &'static str, id: &str| ("100644", name.as_bytes(), id.to_owned());
    let verification = |rows: &[(&str, &[u8], String)]| {
        let rows: Vec<(&str, &[u8], &str)> =
            rows.iter().map(|(m, n, i)| (*m, *n, i.as_str())).collect();
        let commit = literal_tree(&repo, &rows);
        repo.git(&["rev-parse", &format!("{commit}^{{tree}}")])
    };
    let json = "end-to-end-benchmarks.json";
    let doubled = verification(&[file(json, &id), file(json, &id)]);
    let off_form = verification(&[file(json, &not_json)]);
    let arms: [(Rows, String); 4] = [
        (
            vec![
                ("100644", b"Cargo.toml", &id),
                ("100644", b"Cargo.toml", &id),
            ],
            twice("Cargo.toml"),
        ),
        (
            vec![
                ("120000", b"Cargo.toml", &link),
                ("100644", b"Cargo.toml", &id),
            ],
            twice("Cargo.toml"),
        ),
        (
            vec![("40000", b"verification", &doubled)],
            twice(ADMISSIONS),
        ),
        (
            vec![
                ("100644", b"Cargo.toml", &id),
                ("100644", b"Cargo.toml", &id),
                ("40000", b"verification", &off_form),
            ],
            format!("{TOOL}: {ADMISSIONS} is not JSON: expected a value at byte 0\n"),
        ),
    ];
    for (rows, line) in arms {
        let run = scan_literal(&repo, &rows);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (Some(2), "", line)
        );
    }
}

#[test]
fn the_deepest_manifest_the_parser_takes_is_judged() {
    let repo = Repo::new("deepest");
    let key = vec!["k"; 80].join(".");
    let mut value = "1".to_owned();
    for _ in 0..80 {
        value = format!("{{ {key} = {value} }}");
    }
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!("{PACKAGE}\n[package.metadata]\nx = {value}\n\n[[bench]]\nname = \"deep\"\n"),
    )]);
    repo.refused(&["bench-target:crates/demo/Cargo.toml deep"]);
}

/// The variable that names the token directory the child of the small-stack case claims.
const STACK_ROLE: &str = "SCAN_RESEARCH_ARTIFACTS_STACK_ROLE";

/// The child of the test executable scans `HEAD` from a thread with a stack of 256 KiB, so an overflow
/// of that stack ends the child and fails the case. `HEAD` holds the deepest manifest the TOML parser
/// takes, beside a bench target, and an admissions file nested 992 levels deep that admits nothing.
#[test]
fn a_caller_on_a_small_stack_reads_the_deepest_manifest_and_admissions_file() {
    if started_again(STACK_ROLE).is_some() {
        let caller = std::thread::Builder::new()
            .stack_size(256 << 10)
            .spawn(|| {
                let (stdout, stderr) = (std::io::stdout(), std::io::stderr());
                let head = std::ffi::OsStr::new("HEAD");
                scan(&caller_environ(), head, stdout.as_fd(), stderr.as_fd())
            })
            .expect("the caller's thread starts");
        assert_eq!(caller.join().expect("the caller returns"), 1);
        return;
    }
    let repo = Repo::new("small-stack");
    let key = vec!["k"; 80].join(".");
    let mut value = "1".to_owned();
    for _ in 0..80 {
        value = format!("{{ {key} = {value} }}");
    }
    let nested = format!(
        "{{\"admitted\": {}{}, \"admitted\": []}}",
        "[".repeat(991),
        "]".repeat(991)
    );
    let head = repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!("{PACKAGE}\n[package.metadata]\nx = {value}\n\n[[bench]]\nname = \"deep\"\n"),
        ),
        (ADMISSIONS, nested),
    ]);
    let place = repo.temp.join("role");
    DirBuilder::new()
        .mode(0o700)
        .create(&place)
        .expect("the role's directory is made");
    expect_child(&place);
    let id = crate::case_id(
        module_path!(),
        "a_caller_on_a_small_stack_reads_the_deepest_manifest_and_admissions_file",
    );
    let mut command = repo.command(std::env::current_exe().expect("the test executable is known"));
    command
        .args(["--exact", &id, "--nocapture", "--test-threads", "1"])
        .env(STACK_ROLE, &place);
    let run = finished(spawn_with_input(&mut command, ""));
    let shown = format!("{:?}\n{}{}", run.code, run.stdout, run.stderr);
    assert_eq!(run.code, Some(0), "{shown}");
    assert!(run.stdout.contains("1 passed"), "{shown}");
    assert!(
        run.stdout
            .contains("refuses bench-target:crates/demo/Cargo.toml deep\n"),
        "{shown}"
    );
    assert!(run.stderr.contains(&summary(&head, 1)), "{shown}");
}

#[test]
fn a_table_that_holds_a_line_feed_prints_quoted_on_one_line() {
    let repo = Repo::new("table-line-feed");
    repo.commit(&[(
        "crates/demo/Cargo.toml",
        format!(
            "{PACKAGE}\n[target.\"a\\nrefuses forged:line\".dependencies]\ncriterion = \"1\"\n"
        ),
    )]);
    repo.refused(&[
        "bench-crate:crates/demo/Cargo.toml criterion in 'target.a\\nrefuses forged:line.dependencies'",
    ]);
}

#[test]
fn a_path_entry_admits_no_bench_target_and_no_harness_crate_of_the_manifest_it_covers() {
    let repo = Repo::new("path-manifest");
    repo.commit(&[
        (
            "tools/bench/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"e2e\"\n\n[dependencies]\ncriterion = \"1\"\n"),
        ),
        (ADMISSIONS, admitted(&[&["tools/bench/Cargo.toml", "r"]])),
    ]);
    repo.refused(&[
        "bench-crate:tools/bench/Cargo.toml criterion in dependencies",
        "bench-target:tools/bench/Cargo.toml e2e",
    ]);
}

#[test]
fn a_source_outside_the_target_s_directory_admits_nothing_below_it() {
    let repo = Repo::new("outside-source");
    let refused = "benches-path:pkg/benches/foo/load.rs lies under a benches directory";
    repo.commit(&[
        (
            "pkg/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"foo\"\npath = \"src/e2e.rs\"\n"),
        ),
        ("pkg/benches/foo/load.rs", "\n".to_owned()),
        (
            ADMISSIONS,
            admitted(&[&["pkg/Cargo.toml", "foo", "drives a whole GET"]]),
        ),
    ]);
    repo.refused(&[refused]);
    repo.commit(&[(
        "pkg/Cargo.toml",
        format!("{PACKAGE}\n[[bench]]\nname = \"foo\"\npath = \"benches/foobar/main.rs\"\n"),
    )]);
    repo.refused(&[refused]);
}

#[test]
fn a_target_table_harness_crate_of_an_admitted_manifest_passes() {
    let repo = Repo::new("target-crate");
    repo.commit(&[
        (
            "crates/demo/Cargo.toml",
            format!(
                "{PACKAGE}\n[[bench]]\nname = \"serve\"\n\n\
                 [target.'cfg(unix)'.dev-dependencies]\ncriterion = \"0.5\"\n"
            ),
        ),
        (
            ADMISSIONS,
            admitted(&[&["crates/demo/Cargo.toml", "serve", "drives a whole GET"]]),
        ),
    ]);
    repo.passes();
}

#[test]
fn the_admissions_checks_run_in_order_entry_by_entry() {
    let repo = Repo::new("check-order");
    repo.commit(&[
        (
            "a/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"x\"\n\n[[bench]]\nname = \"y\"\n"),
        ),
        (
            "b/Cargo.toml",
            format!("{PACKAGE}\n[[bench]]\nname = \"x\"\n"),
        ),
    ]);
    let rows = [
        (
            list_of(&[entry(&[("name", "7"), ("reason", &quoted(" "))])]),
            "entry 0 holds a value that is not a string",
        ),
        (
            list_of(&[entry(&[("name", &quoted(" ")), ("reason", &quoted(" "))])]),
            "entry 0 names no target",
        ),
        (
            list_of(&[entry(&[("reason", &quoted(" "))]), "7".to_owned()]),
            "entry 0 gives no reason",
        ),
        (
            list_of(&[entry(&[]), entry(&[]), "7".to_owned()]),
            "entry 1 repeats serve of crates/demo/Cargo.toml",
        ),
        (
            list_of(&[entry(&[("manifest", "7"), ("reason", "")])]),
            &format!("entry 0 {KEYS}, or with the keys path and reason alone"),
        ),
        (
            list_of(&[entry(&[("name", &quoted(" ")), ("reason", "7")])]),
            "entry 0 holds a value that is not a string",
        ),
        (
            list_of(&[r#"{"path": 7, "reason": " "}"#.to_owned()]),
            "entry 0 holds a value that is not a string",
        ),
        (
            list_of(&[r#"{"path": "/x", "reason": " "}"#.to_owned()]),
            "entry 0 gives no reason",
        ),
        (
            list_of(&[entry(&[
                ("manifest", &quoted("x.toml")),
                ("reason", &quoted(" ")),
            ])]),
            "entry 0 gives no reason",
        ),
        (
            list_of(&[entry(&[
                ("manifest", &quoted("x.toml")),
                ("name", &quoted(" ")),
            ])]),
            "entry 0 names no target",
        ),
    ];
    for (text, line) in rows {
        repo.commit(&[(ADMISSIONS, text)]);
        unjudged(&repo, &format!("{ADMISSIONS}: {line}\n"));
    }
    repo.commit(&[(
        ADMISSIONS,
        admitted(&[
            &["a/Cargo.toml", "x", "r"],
            &["a/Cargo.toml", "y", "r"],
            &["b/Cargo.toml", "x", "r"],
        ]),
    )]);
    repo.passes();
}

#[test]
fn the_index_and_the_worktree_copies_of_a_manifest_and_the_admissions_file_change_no_verdict() {
    let repo = Repo::new("dirty-copies");
    let head = repo.commit(&[
        ("crates/demo/Cargo.toml", bench()),
        (ADMISSIONS, admitted(&[])),
    ]);
    let admits = admitted(&[&["crates/demo/Cargo.toml", "paths", "drives a whole GET"]]);
    repo.write(ADMISSIONS.as_bytes(), admits.as_bytes());
    repo.write(b"crates/demo/Cargo.toml", ALLOWED.as_bytes());
    repo.git(&["add", "--", ADMISSIONS, "crates/demo/Cargo.toml"]);
    let stale = admitted(&[&["x/", "r"]]);
    repo.write(ADMISSIONS.as_bytes(), stale.as_bytes());
    let worktree = format!("{PACKAGE}\n[[bench]]\nname = \"worktree\"\n");
    repo.write(b"crates/demo/Cargo.toml", worktree.as_bytes());
    let run = repo.scan(&[]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(1),
            "refuses bench-target:crates/demo/Cargo.toml paths\n",
            summary(&head, 1)
        )
    );
}

fn constant_at(containers: usize, constant: &str) -> String {
    format!(
        "{{\"admitted\": {}{constant}{}, \"admitted\": []}}",
        "[".repeat(containers - 1),
        "]".repeat(containers - 1)
    )
}

/// The depth check counts non-finite constants inside values that a later `admitted` or `reason` key
/// replaces. `null`, `1`, and the string `"NaN"` add zero levels.
#[test]
fn a_non_finite_constant_counts_one_level_below_its_container() {
    let repo = Repo::new("constant-depth");
    let line = format!("{ADMISSIONS} is not JSON: nesting deeper than 992 levels\n");
    for constant in ["NaN", "Infinity", "-Infinity"] {
        repo.commit(&[(ADMISSIONS, constant_at(991, constant))]);
        repo.passes();
        repo.commit(&[(ADMISSIONS, constant_at(992, constant))]);
        unjudged(&repo, &line);
    }
    for leaf in ["null", "1", "\"NaN\""] {
        repo.commit(&[(ADMISSIONS, constant_at(992, leaf))]);
        repo.passes();
    }
    let in_entry = |arrays: usize| {
        let reason = format!("{}NaN{}", "[".repeat(arrays), "]".repeat(arrays));
        format!(
            "{{\"admitted\": [{{\"path\": \"bench/\", \"reason\": {reason}, \"reason\": \"r\"}}]}}"
        )
    };
    repo.commit(&[
        ("bench/a.txt", "\n".to_owned()),
        (ADMISSIONS, in_entry(988)),
    ]);
    repo.passes();
    repo.commit(&[(ADMISSIONS, in_entry(989))]);
    unjudged(&repo, &line);
}

#[test]
fn brackets_and_escapes_inside_a_string_leave_the_admissions_depth_as_it_stands() {
    let repo = Repo::new("string-depth");
    let line = format!("{ADMISSIONS} is not JSON: nesting deeper than 992 levels\n");
    let openers = format!("\"{}\"", "[".repeat(1000));
    for string in [r#""]]}}""#, r#""\"]""#, r#""\\""#, r#""[{\\""#, &openers] {
        let nested = |depth: usize| {
            format!(
                "{{\"admitted\": {string}, \"admitted\": {}{}, \"admitted\": []}}",
                "[".repeat(depth - 1),
                "]".repeat(depth - 1)
            )
        };
        repo.commit(&[(ADMISSIONS, nested(992))]);
        repo.passes();
        repo.commit(&[(ADMISSIONS, nested(993))]);
        unjudged(&repo, &line);
    }
}

#[test]
fn a_dotted_key_that_extends_an_array_of_tables_is_judged() {
    let repo = Repo::new("extends-array");
    for (form, table) in [
        ("[a]\narr.inner.value = 1\n", "long"),
        ("[a.arr.inner]\nvalue = 1\n", "header"),
    ] {
        let manifest = format!("{PACKAGE}\n[[a.arr]]\n\n{form}");
        repo.commit(&[("crates/demo/Cargo.toml", &manifest)]);
        repo.passes();
        let manifest = format!("{manifest}\n[[bench]]\nname = \"serve\"\n");
        repo.commit(&[("crates/demo/Cargo.toml", manifest)]);
        let run = repo.scan(&[]);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (
                Some(1),
                "refuses bench-target:crates/demo/Cargo.toml serve\n"
            ),
            "{table}: {}",
            run.stderr
        );
    }
}

/// `scan_with` scans `HEAD` with `LC_ALL` set to `locale`.
fn scan_with(repo: &Repo, locale: &str) -> Run {
    let mut command = repo.tool(&[], &repo.repo);
    command.env("LC_ALL", locale);
    finished(spawn_with_input(&mut command, ""))
}

#[test]
fn a_bench_line_with_a_byte_outside_ascii_ahead_of_its_keyword_keeps_no_path_entry_in_use() {
    let repo = Repo::new("keyword-credit");
    let entries = admitted(&[&["crates/demo/src/hot.rs", "r"], &["crates/demo/src/", "r"]]);
    let stale = [
        "refuses stale-admission:crates/demo/src/ admits no path the scan refuses\n",
        "refuses stale-admission:crates/demo/src/hot.rs admits no path the scan refuses\n",
    ]
    .concat();
    for space in ["\u{2002}", "\u{a0}"] {
        let hot = format!("{HASH}[{space}bench]\nfn hot() {{}}\n");
        let head = repo.commit(&[
            ("crates/demo/src/hot.rs", hot.clone()),
            (ADMISSIONS, admitted(&[])),
        ]);
        let line = format!("bench-line:crates/demo/src/hot.rs line 1 holds {HASH}[bench]");
        for locale in ["C", "C.UTF-8"] {
            let run = scan_with(&repo, locale);
            super::assert_refused(&run, &head, &[&line], &format!("{space:?} {locale}"));
        }
        let head = repo.commit(&[
            ("crates/demo/src/hot.rs", hot),
            (ADMISSIONS, entries.clone()),
        ]);
        for locale in ["C", "C.UTF-8"] {
            let run = scan_with(&repo, locale);
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr),
                (Some(1), stale.as_str(), summary(&head, 2)),
                "{space:?} {locale}"
            );
        }
    }
    repo.commit(&[(
        "crates/demo/src/hot.rs",
        format!("{HASH}[ bench]\nfn hot() {{}}\n"),
    )]);
    for locale in ["C", "C.UTF-8"] {
        let run = scan_with(&repo, locale);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (Some(0), "", ""),
            "{locale}"
        );
    }
}

fn tree_of(repo: &Repo, rows: &[(&str, &[u8], &str)]) -> String {
    let commit = literal_tree(repo, rows);
    repo.git(&["rev-parse", &format!("{commit}^{{tree}}")])
}

#[test]
fn a_manifest_whose_path_names_another_object_than_its_record_gives_no_verdict() {
    let repo = Repo::new("lookup");
    let top = repo.blob(b"[workspace]\n\n[[bench]]\nname = \"top\"\n");
    let own = repo.blob(b"[workspace]\n\n[[bench]]\nname = \"own\"\n");
    let inner = tree_of(&repo, &[("100644", b"Cargo.toml", &own)]);
    for (name, judged) in [(".", false), ("d", true)] {
        let entries = admitted(&[
            &[&format!("{name}/Cargo.toml"), "own", "r"],
            &["Cargo.toml", "top", "r"],
        ]);
        let entries = repo.blob(entries.as_bytes());
        let verification = tree_of(
            &repo,
            &[("100644", b"end-to-end-benchmarks.json", &entries)],
        );
        let mut rows = vec![("100644", b"Cargo.toml".as_slice(), top.as_str())];
        rows.insert(usize::from(judged), ("40000", name.as_bytes(), &inner));
        rows.push(("40000", b"verification", &verification));
        let commit = literal_tree(&repo, &rows);
        let (run, starts) = logged(&repo, &["--head", &commit], name);
        let line = format!(
            "{TOOL}: ./Cargo.toml: {commit}:./Cargo.toml names {top}, and the listing {own}\n"
        );
        let mut reads = vec![BATCH.to_owned(), format!("cat-file blob {entries}")];
        let expected = if judged {
            reads.extend([top.as_str(), own.as_str()].map(|id| format!("cat-file blob {id}")));
            (Some(0), "", String::new())
        } else {
            (Some(2), "", line)
        };
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            expected,
            "{name}"
        );
        assert_eq!(starts, reads, "{name}");
    }
    let shadow = repo.blob(b"a blob of the directory's name\n");
    let crates = tree_of(&repo, &[("100644", b"Cargo.toml", &own)]);
    for (rows, path) in [
        (
            vec![
                ("100644", b"crates".as_slice(), shadow.as_str()),
                ("40000", b"crates", &crates),
            ],
            "crates/Cargo.toml",
        ),
        (
            vec![
                ("40000", b"zzz".as_slice(), inner.as_str()),
                ("100644", b"Cargo.toml", &top),
            ],
            "Cargo.toml",
        ),
    ] {
        let commit = literal_tree(&repo, &rows);
        let run = repo.scan(&["--head", &commit]);
        let line = format!(
            "{TOOL}: {path}: git rev-parse --verify --default {commit}:{path}: fatal: Needed a \
             single revision\n"
        );
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (Some(2), "", line)
        );
    }
    let commit = literal_tree(&repo, &[("40000", b"crates", &crates)]);
    let run = repo.scan(&["--head", &commit]);
    super::assert_refused(
        &run,
        &commit,
        &["bench-target:crates/Cargo.toml own"],
        "control",
    );
    let commit = literal_tree(
        &repo,
        &[("100644", b"Cargo.toml", &top), ("40000", b"zzz", &inner)],
    );
    let run = repo.scan(&["--head", &commit]);
    let refused = [
        "bench-target:Cargo.toml top",
        "bench-target:zzz/Cargo.toml own",
    ];
    super::assert_refused(&run, &commit, &refused, "sorted");
}

/// A literal tree whose blob `verification` stands ahead of the directory that holds the admissions
/// file lists that file, and Git's lookup of `<commit>:<path>` meets the blob and fails.
#[test]
fn an_admissions_file_whose_path_names_no_object_gives_no_verdict() {
    let repo = Repo::new("admissions-lookup");
    let top = repo.blob(b"[workspace]\n\n[[bench]]\nname = \"top\"\n");
    let entries = repo.blob(admitted(&[]).as_bytes());
    let verification = tree_of(
        &repo,
        &[("100644", b"end-to-end-benchmarks.json", &entries)],
    );
    let shadow = repo.blob(b"a blob of the directory's name\n");
    let commit = literal_tree(
        &repo,
        &[
            ("100644", b"Cargo.toml", &top),
            ("100644", b"verification", &shadow),
            ("40000", b"verification", &verification),
        ],
    );
    let (run, starts) = logged(&repo, &["--head", &commit], "shadowed");
    let line = format!(
        "{TOOL}: {ADMISSIONS}: git rev-parse --verify --default {commit}:{ADMISSIONS}: fatal: Needed a \
         single revision\n"
    );
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (Some(2), "", line)
    );
    assert_eq!(starts, [BATCH]);
    let commit = literal_tree(
        &repo,
        &[
            ("100644", b"Cargo.toml", &top),
            ("40000", b"verification", &verification),
        ],
    );
    let (run, starts) = logged(&repo, &["--head", &commit], "control");
    super::assert_refused(&run, &commit, &["bench-target:Cargo.toml top"], "control");
    let reads = [BATCH.to_owned()]
        .into_iter()
        .chain([entries, top].map(|id| format!("cat-file blob {id}")))
        .collect::<Vec<_>>();
    assert_eq!(starts, reads);
}

/// The path `Cargo.toml..HEAD:pkg/Cargo.toml` spells a range whose two ends resolve in the tree
/// itself, and the lookup reads it as one name.
#[test]
fn a_manifest_path_that_spells_a_range_is_looked_up_as_one_name() {
    let repo = Repo::new("range-path");
    repo.commit(&[
        ("Cargo.toml", "[workspace]\n"),
        ("pkg/Cargo.toml", "[workspace]\n"),
        ("Cargo.toml..HEAD:pkg/Cargo.toml", "[workspace]\n"),
    ]);
    repo.passes();
}

/// The path `left..right/Cargo.toml` spells a range once a branch named `right/Cargo.toml` stands
/// beside the file `left`; the scan passes the tree with and without that branch.
#[test]
fn a_manifest_path_that_spells_a_range_beside_a_branch_is_looked_up_as_one_name() {
    let repo = Repo::new("range-branch");
    repo.commit(&[("left", "\n"), ("left..right/Cargo.toml", "[workspace]\n")]);
    repo.passes();
    repo.git(&["branch", "right/Cargo.toml"]);
    repo.passes();
}

/// A blob record whose id names an annotated tag lists the tag's size, and the scan refuses the blob
/// the tag names by the bytes it reads.
#[test]
fn a_tag_in_a_blob_record_is_bounded_by_the_bytes_read() {
    let repo = Repo::new("tag-bound");
    let tagged = |name: &str, content: &[u8]| {
        let blob = repo.blob(content);
        repo.git(&["tag", "-a", "-m", "t", name, &blob]);
        repo.git(&["rev-parse", name])
    };
    let content = format!("{PACKAGE}\n[[bench]]\nname = \"edge\"");
    let mut at_bound = vec![b' '; (1 << 20) - content.len()];
    at_bound.extend_from_slice(content.as_bytes());
    let mut over = vec![b' '];
    over.extend_from_slice(&at_bound);
    let at = tagged("manifest-at", &at_bound);
    let commit = literal_tree(&repo, &[("100644", b"Cargo.toml", &at)]);
    super::assert_refused(
        &repo.scan(&["--head", &commit]),
        &commit,
        &["bench-target:Cargo.toml edge"],
        "at",
    );
    let over_tag = tagged("manifest-over", &over);
    let commit = literal_tree(&repo, &[("100644", b"Cargo.toml", &over_tag)]);
    let run = repo.scan(&["--head", &commit]);
    let line = format!("{TOOL}: Cargo.toml holds 1048577 bytes, over the 1048576 the scan reads\n");
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (Some(2), "", line)
    );
    let mut text = vec![b' '; (1 << 20) - 2];
    text.splice(0..0, *b"{\"admitted\": []");
    text.truncate((1 << 20) - 1);
    text.push(b'}');
    let mut too_long = vec![b' '];
    too_long.extend_from_slice(&text);
    for (name, content, code) in [
        ("admissions-at", &text, Some(0)),
        ("admissions-over", &too_long, Some(2)),
    ] {
        let tag = tagged(name, content);
        let verification = tree_of(&repo, &[("100644", b"end-to-end-benchmarks.json", &tag)]);
        let commit = literal_tree(&repo, &[("40000", b"verification", &verification)]);
        let run = repo.scan(&["--head", &commit]);
        let line =
            format!("{TOOL}: {ADMISSIONS} holds 1048577 bytes, over the 1048576 the scan reads\n");
        let line = if code == Some(0) { String::new() } else { line };
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (code, "", line),
            "{name}"
        );
    }
}

#[test]
fn a_manifest_the_scan_cannot_read_gives_its_line_ahead_of_a_missing_top() {
    let repo = Repo::new("read-ahead-of-top");
    let outside = repo.temp.join("outside");
    DirBuilder::new()
        .mode(0o700)
        .create(&outside)
        .expect("the directory is made");
    let scan = || {
        let mut command = repo.tool(&[], &outside);
        command
            .env("GIT_DIR", repo.repo.join(".git"))
            .env("GIT_WORK_TREE", repo.temp.join("missing"));
        finished(spawn_with_input(&mut command, ""))
    };
    repo.commit(&[("crates/demo/Cargo.toml", "[package\n")]);
    let run = scan();
    let prefix = format!("{TOOL}: crates/demo/Cargo.toml is not TOML: ");
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    assert!(run.stderr.starts_with(&prefix), "{}", run.stderr);
    repo.commit(&[("crates/demo/Cargo.toml", ALLOWED)]);
    let run = scan();
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(1), ""),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr
            .starts_with(&format!("{TOOL}: the work tree's top ")),
        "{}",
        run.stderr
    );
}
