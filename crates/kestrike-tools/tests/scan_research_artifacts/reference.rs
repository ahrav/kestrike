use super::{HASH, Repo, TOOL};
use crate::pre_push_checks::push::{BINARY, finished, spawn_with_input, top};

/// The names each profiler row matches, with the kind the row reports.
const PROFILES: [(&str, &str); 19] = [
    ("perf.data", "perf data"),
    ("perf.data.old", "perf data"),
    ("flamegraph.svg", "a flame graph"),
    ("serve-flamegraph.svg", "a flame graph"),
    ("out.folded", "folded stacks"),
    ("perf.script.folded", "folded stacks"),
    ("callgrind.out", "Callgrind output"),
    ("callgrind.out.4242", "Callgrind output"),
    ("cachegrind.out", "Cachegrind output"),
    ("cachegrind.out.4242", "Cachegrind output"),
    ("massif.out", "Massif output"),
    ("massif.out.4242", "Massif output"),
    ("dhat-heap.json", "DHAT output"),
    ("dhat.out", "DHAT output"),
    ("dhat.out.4242", "DHAT output"),
    ("heaptrack.serve.4242.gz", "a heaptrack record"),
    ("heaptrack.serve.4242.zst", "a heaptrack record"),
    ("default.profraw", "an LLVM profile"),
    ("merged.profdata", "an LLVM profile"),
];

/// The profiler rows pass these lookalike names.
const NEAR_MISSES: [&str; 26] = [
    "perf.database",
    "perf.data.md",
    "perf_data",
    "xperf.data",
    "flamegraph.rs",
    "flamegraph.svg.md",
    "folded",
    "folded.txt",
    "unfolded.txt",
    "callgrind.rs",
    "callgrind.output",
    "xcallgrind.out",
    "cachegrind.rs",
    "cachegrind.output",
    "massif.rs",
    "massif.output",
    "dhat-heap.json.md",
    "dhat-heap.jsonl",
    "dhat.output",
    "heaptrack.rs",
    "heaptrack.serve.4242",
    "heaptrack.gz",
    "profraw",
    "profdata.rs",
    "profile.rs",
    "profiles.json",
];

#[test]
fn a_tree_the_rule_allows_passes() {
    let repo = Repo::new("allows");
    repo.commit(&[
        ("crates/demo/src/worker.rs", "fn main() {}\n"),
        ("crates/demo/src/workbench.rs", "\n"),
        ("crates/demo/src/benches.rs", "\n"),
        ("crates/demo/benches", "a file, not a directory\n"),
        ("crates/demo/tests/bench.rs", "struct Bench;\n"),
        ("docs/benches.md/notes", "\n"),
        (
            "crates/demo/src/quoted.rs",
            "const PATH: &str = \"crates/demo/benches/bench.rs\";\n",
        ),
        ("docs/Cargo.toml.md", "[[bench]]\nname = \"in prose\"\n"),
        (
            "crates/demo/fixtures/manifest.toml",
            "[[bench]]\nname = \"fixture\"\n",
        ),
        (
            "crates/demo/fixtures/NotCargo.toml",
            "[[bench]]\nname = \"another name\"\n",
        ),
    ]);
    repo.passes();
}

#[test]
fn a_path_under_a_benches_directory_is_refused() {
    let repo = Repo::new("benches");
    repo.commit(&[
        ("crates/demo/benches/hot.rs", "fn main() {}\n"),
        ("crates/demo/benches/hot/baseline.tsv", "1\n"),
        ("docs/benches/notes.md", "\n"),
    ]);
    repo.refused(&[
        "benches-path:crates/demo/benches/hot.rs lies under a benches directory",
        "benches-path:crates/demo/benches/hot/baseline.tsv lies under a benches directory",
        "benches-path:docs/benches/notes.md lies under a benches directory",
    ]);
}

#[test]
fn each_profiler_output_name_is_refused_with_its_kind() {
    let repo = Repo::new("profiles");
    for (name, kind) in PROFILES {
        repo.git(&["checkout", "-q", "--detach", &repo.base]);
        repo.commit(&[(&format!("crates/demo/{name}"), "\n")]);
        repo.refused(&[&format!(
            "profile-output:crates/demo/{name} is named as {kind}"
        )]);
    }
    repo.git(&["checkout", "-q", "--detach", &repo.base]);
    repo.commit(&[("perf.data", "\n")]);
    repo.refused(&["profile-output:perf.data is named as perf data"]);
}

#[test]
fn a_name_beside_a_profiler_s_passes() {
    let repo = Repo::new("near-profiles");
    let near: Vec<(String, &str)> = NEAR_MISSES
        .iter()
        .map(|name| (format!("crates/demo/{name}"), "\n"))
        .collect();
    let near: Vec<(&str, &str)> = near
        .iter()
        .map(|(name, text)| (name.as_str(), *text))
        .collect();
    repo.commit(&near);
    let kept: Vec<(String, &str)> = PROFILES
        .iter()
        .map(|(name, _)| (format!("{name}/kept.txt"), "\n"))
        .collect();
    let kept: Vec<(&str, &str)> = kept
        .iter()
        .map(|(name, text)| (name.as_str(), *text))
        .collect();
    repo.commit(&kept);
    repo.passes();
}

#[test]
fn the_whole_tree_is_judged_from_a_directory_inside_the_checkout() {
    let repo = Repo::new("inside");
    repo.commit(&[("a.folded", "\n"), ("docs/benches/notes.md", "\n")]);
    let run = repo.scan_in(&[], &repo.repo.join("crates/demo"));
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (
            Some(1),
            "refuses benches-path:docs/benches/notes.md lies under a benches directory\n\
             refuses profile-output:a.folded is named as folded stacks\n"
        ),
        "{}",
        run.stderr
    );
}

#[test]
fn a_path_with_a_component_named_bench_or_benchmarks_is_refused() {
    let repo = Repo::new("components");
    repo.commit(&[
        ("crates/demo/src/bench/mod.rs", "\n"),
        ("crates/demo/src/bench/baseline.tsv", "1\n"),
        ("tools/benchmarks/run.sh", "\n"),
        ("scripts/bench", "\n"),
        ("docs/benchmarks", "\n"),
    ]);
    repo.refused(&[
        "bench-path:crates/demo/src/bench/baseline.tsv has a component named bench",
        "bench-path:crates/demo/src/bench/mod.rs has a component named bench",
        "bench-path:docs/benchmarks has a component named benchmarks",
        "bench-path:scripts/bench has a component named bench",
        "bench-path:tools/benchmarks/run.sh has a component named benchmarks",
    ]);
}

#[test]
fn a_name_beside_bench_and_benchmarks_passes() {
    let repo = Repo::new("near-components");
    repo.commit(&[
        ("crates/demo/src/bench.rs", "\n"),
        ("crates/demo/src/workbench/mod.rs", "\n"),
        ("crates/demo/src/bench_marks/mod.rs", "\n"),
        ("docs/benchmarks.md", "\n"),
        ("docs/benchmark/notes.md", "\n"),
        ("crates/demo/src/Bench/mod.rs", "\n"),
        ("crates/demo/src/test-bench/mod.rs", "\n"),
    ]);
    repo.passes();
}

#[test]
fn a_rust_file_with_a_bench_attribute_or_the_test_feature_is_refused_at_its_first_line() {
    let repo = Repo::new("attributes");
    let hot = format!(
        "fn warm() {{}}\n\n    {HASH}[bench]\nfn hot(b: &mut Bencher) {{}}\n{HASH}[bench]\nfn two() {{}}\n"
    );
    let lib = format!("{HASH}![feature(test)]\nextern crate test;\n");
    let gated = format!("//! Gated.\n{HASH}![feature(allocator_api, test)]\n");
    let spaced = format!("{HASH} [ bench ] fn spaced() {{}}\n");
    repo.commit(&[
        ("crates/demo/src/hot.rs", &hot),
        ("crates/demo/src/lib.rs", &lib),
        ("crates/demo/src/gated.rs", &gated),
        ("crates/demo/src/spaced.rs", &spaced),
    ]);
    repo.refused(&[
        "bench-line:crates/demo/src/gated.rs line 2 holds #![feature(test)]",
        "bench-line:crates/demo/src/hot.rs line 3 holds #[bench]",
        "bench-line:crates/demo/src/lib.rs line 1 holds #![feature(test)]",
        "bench-line:crates/demo/src/spaced.rs line 1 holds #[bench]",
    ]);
}

#[test]
fn a_line_beside_a_bench_attribute_passes() {
    let repo = Repo::new("near-attributes");
    let lib = format!(
        "{HASH}![feature(allocator_api)]\n{HASH}![feature(test_2018_feature)]\n\
         {HASH}![cfg_attr(test, feature(strict_provenance))]\n"
    );
    let quoted = format!(
        "// {HASH}[bench]\n/// {HASH}![feature(test)]\nconst A: &str = \"{HASH}[bench]\";\n\
         {HASH}[benchmark]\n{HASH}[bench_only]\nfn f() {{}} {HASH}[bench]\n\
         {HASH}[cfg(feature = \"test\")]\n{HASH}[doc = \"{HASH}[bench]\"]\n"
    );
    let prose = format!("{HASH}[bench]\n{HASH}![feature(test)]\n");
    let notes = format!("{HASH}[bench]\n");
    repo.commit(&[
        ("crates/demo/src/lib.rs", &lib),
        ("crates/demo/src/quoted.rs", &quoted),
        ("docs/howto.md", &prose),
        ("crates/demo/src/notes.txt", &notes),
    ]);
    repo.passes();
}

#[test]
fn a_bench_line_is_read_from_a_directory_inside_the_checkout() {
    let repo = Repo::new("line-inside");
    let hot = format!("{HASH}[bench]\nfn hot() {{}}\n");
    repo.commit(&[("tools/own/src/hot.rs", &hot)]);
    let run = repo.scan_in(&[], &repo.repo.join("crates/demo"));
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (
            Some(1),
            "refuses bench-line:tools/own/src/hot.rs line 1 holds #[bench]\n"
        ),
        "{}",
        run.stderr
    );
}

#[test]
fn a_bench_line_is_read_whatever_the_reader_s_git_configuration_and_attributes() {
    let repo = Repo::new("configured");
    let hot = format!("fn warm() {{}}\n{HASH}[bench]\nfn hot() {{}}\n");
    repo.commit(&[("crates/demo/src/hot.rs", &hot)]);
    std::fs::write(
        repo.temp.join("global"),
        "[color]\n\tui = always\n\tgrep = always\n[grep]\n\tcolumn = true\n\tfullName = true\n\
         \tpatternType = fixed\n",
    )
    .expect("the configuration is written");
    repo.write(b".gitattributes", b"*.rs -diff\n");
    repo.write(b".git/info/attributes", b"*.rs binary\n");
    repo.refused(&["bench-line:crates/demo/src/hot.rs line 2 holds #[bench]"]);
}

#[test]
fn a_head_git_cannot_read_gives_no_verdict() {
    let repo = Repo::new("unread");
    for head in ["no-such-rev".to_owned(), format!("{}^{{tree}}", repo.base)] {
        let run = repo.scan(&["--head", &head]);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (Some(2), ""),
            "{head}: {}",
            run.stderr
        );
        assert!(
            run.stderr.contains(&format!("{TOOL}: git rev-parse")),
            "{head}: {}",
            run.stderr
        );
    }
}

#[test]
fn this_checkout_s_head_passes_the_research_artifact_scan() {
    let mut command = std::process::Command::new(BINARY);
    command
        .env_clear()
        .envs(std::env::vars_os().filter(|(key, _)| !key.as_encoded_bytes().starts_with(b"GIT_")))
        .current_dir(top())
        .arg(".")
        .arg(TOOL);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(0), ""),
        "{}",
        run.stderr
    );
}
