use crate::recipe::{ARGUMENTS, Refusal, SECTION, measure_build};

fn recipe(block: &str) -> String {
    format!("# Recipe\n\n{SECTION}\n\nText.\n\n```bash\n{block}\n```\n\n## The kind's receipt\n")
}

fn build() -> String {
    format!("cargo build {}", ARGUMENTS.join(" "))
}

fn placed(text: &str, part: &str) -> usize {
    let at = text.lines().position(|line| line.contains(part));
    at.expect("the line stands") + 1
}

#[test]
fn the_repository_s_recipe_builds_the_measure_binary_once() {
    let path = crate::custody_tests::repository()
        .join("crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe.md");
    let text = std::fs::read_to_string(path).expect("the recipe reads");
    assert_eq!(measure_build(&text), Ok(()));
}

#[test]
fn the_one_measure_line_reads_bare_and_through_a_capture_and_a_continuation() {
    let bare = build();
    let captured = format!("measured=\"$({{ {bare} 2>&1 1>&3 | units >&2; }} 3>&1 | emitted)\"");
    let continued = captured.replace(" --message-format", " \\\n  --message-format");
    assert!(continued.contains("\\\n"));
    for block in [&bare, &captured, &continued] {
        assert_eq!(measure_build(&recipe(block)), Ok(()), "{block}");
    }
    let beside = format!("cargo build --locked --release -p kestrike --bin kestrike-bind\n{bare}");
    assert_eq!(measure_build(&recipe(&beside)), Ok(()));
}

#[test]
fn a_section_with_no_measure_line_or_two_is_refused_with_the_count() {
    let line = build();
    let test = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
    assert_eq!(measure_build(&recipe(test)), Err(Refusal::Lines(0)));
    let twice = recipe(&format!("{line}\n{line}"));
    assert_eq!(measure_build(&twice), Err(Refusal::Lines(2)));
    let other = line.replace(" --features measure", "");
    let differing = recipe(&format!("{line}\n{other}"));
    assert_eq!(measure_build(&differing), Err(Refusal::Lines(2)));
    let refusal = Refusal::Lines(0).to_string();
    assert!(refusal.contains("0 measure build lines"), "{refusal}");
}

#[test]
fn a_measure_line_of_other_words_is_refused_with_its_line() {
    let line = build();
    for other in [
        line.replace(" --features measure", ""),
        line.replace(" --locked", ""),
        line.replace("--features measure", "--features measure,x"),
        line.replace("--bin kestrike-measure", "--bin=kestrike-measure"),
        format!("{line} --config build.jobs=1"),
        format!("{line} 2>&1 --features x | units"),
        format!("{line} 2>&1 x | units"),
        format!("{line} '--cfg=a'"),
        format!("TICK=shipped {line}"),
        format!("env TICK=shipped {line}"),
        format!("mea-sured=\"$({{ {line} 2>&1 | units; }}\""),
        format!("# {line}"),
    ] {
        let text = recipe(&other);
        let at = placed(&text, "cargo build");
        assert_eq!(measure_build(&text), Err(Refusal::Words(at)), "{other}");
    }
}

#[test]
fn a_measure_line_outside_the_section_or_its_fences_is_not_read() {
    let line = build();
    let around = |inside: &str| {
        format!(
            "```bash\n{line}\n```\n{SECTION}\n{line}\n```bash\n{inside}\n```\n## Next\n```bash\n{line}\n```\n"
        )
    };
    assert_eq!(measure_build(&around(&line)), Ok(()));
    assert_eq!(measure_build(&around("true")), Err(Refusal::Lines(0)));
}

#[test]
fn a_recipe_with_no_section_or_two_is_refused() {
    assert_eq!(measure_build("# Recipe\n"), Err(Refusal::Section(0)));
    let twice = format!("{}{}", recipe(""), recipe(""));
    assert_eq!(measure_build(&twice), Err(Refusal::Section(2)));
}

#[test]
fn a_continuation_ahead_of_the_closing_fence_keeps_the_fence() {
    let line = build();
    let text = format!("{SECTION}\n```bash\necho \\\n```\ntext\n```bash\n{line}\n```\n");
    assert_eq!(measure_build(&text), Ok(()));
    let cut = format!("{SECTION}\n```bash\n{line} \\");
    assert_eq!(measure_build(&cut), Err(Refusal::Words(3)));
}
