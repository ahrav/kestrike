use crate::recipe::{Refusal, SECTION, command, measure_build};

fn recipe(block: &str) -> String {
    format!("# Recipe\n\n{SECTION}\n\nText.\n\n```bash\n{block}\n```\n\n## The kind's receipt\n")
}

fn captured() -> String {
    let line = command();
    format!("measured=\"$({{ {line} 2>&1 1>&3 | units >&2; }} 3>&1 | emitted)\"")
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
    let bare = command();
    let captured = captured();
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
    let line = command();
    let test = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
    assert_eq!(measure_build(&recipe(test)), Err(Refusal::Lines(0)));
    let twice = recipe(&format!("{line}\n{line}"));
    assert_eq!(measure_build(&twice), Err(Refusal::Lines(2)));
    let other = line.replace(" --features measure", "");
    let differing = recipe(&format!("{line}\n{other}"));
    assert_eq!(measure_build(&differing), Err(Refusal::Lines(2)));
}

#[test]
fn a_measure_build_in_another_spelling_counts_beside_the_known_line_and_is_refused_alone() {
    let line = command();
    for other in [
        line.replace("cargo build", "cargo --locked build"),
        line.replace("cargo build", "cargo +stable build"),
        line.replace("cargo ", "\"cargo\" "),
        line.replace("--bin kestrike-measure ", ""),
        line.replace(
            "--features measure --bin kestrike-measure",
            "--features=measure --bins",
        ),
        format!("measured=\"$({line})\""),
        "cargo rustc --bin 'kestrike-measure'".to_owned(),
        line.replace("cargo ", "/usr/bin/cargo "),
        "cargo build --features kestrike/measure,x".to_owned(),
        "cargo build --features=\"measure\" --bins".to_owned(),
        "cargo build --features='x,measure' --bins".to_owned(),
        "cargo build --features='measure' --bins".to_owned(),
        "cargo build -Fmeasure --bins".to_owned(),
    ] {
        let both = recipe(&format!("{line}\n{other}"));
        assert_eq!(measure_build(&both), Err(Refusal::Lines(2)), "{other}");
        let alone = recipe(&other);
        assert_eq!(measure_build(&alone), Err(Refusal::Words(8)), "{other}");
    }
}

#[test]
fn a_measure_line_of_other_words_is_refused_with_its_line() {
    let line = command();
    let whole = captured();
    for other in [
        line.replace(" --features measure", ""),
        line.replace(" --locked", ""),
        line.replace("--features measure", "--features measure,x"),
        line.replace("--bin kestrike-measure", "--bin=kestrike-measure"),
        format!("{line} --config build.jobs=1"),
        format!("{line} \\\n  --offline"),
        format!("{line} 2>&1"),
        format!("{line} --features=x>log"),
        format!("{line} '--config=a>b'"),
        format!("{line} | units; {line}"),
        format!("{line} && {line}"),
        format!("TICK=shipped {line}"),
        format!("# {line}"),
        whole.replace(" 2>&1", " --features=x>log 2>&1"),
        whole.replace("1>&3", "1>&3 --config=x>&3"),
        whole.replace("units >&2;", &format!("units >&2; {line};")),
        whole.replace("emitted)\"", "emitted"),
        whole.replace("measured", "mea-sured"),
        whole.replace("measured", "1measured"),
    ] {
        assert_eq!(
            measure_build(&recipe(&other)),
            Err(Refusal::Words(8)),
            "{other}"
        );
    }
}

#[test]
fn a_comment_in_the_block_neither_ends_the_section_nor_joins_the_line_behind_it() {
    let line = command();
    let other = line.replace(" --locked", "");
    let commented = recipe(&format!("## a build\n# continued \\\n{line}"));
    assert_eq!(measure_build(&commented), Ok(()));
    let second = recipe(&format!("{line}\n## again\n# note\\\n{other}"));
    assert_eq!(measure_build(&second), Err(Refusal::Lines(2)));
    let folded = recipe(&format!("true \\\n  # note \\\n{line}"));
    assert_eq!(measure_build(&folded), Ok(()));
    let titled = format!("```text\n{SECTION}\n```\n{}", recipe(&line));
    assert_eq!(measure_build(&titled), Ok(()));
}

#[test]
fn a_measure_line_outside_the_section_or_its_fences_is_not_read() {
    let line = command();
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
    let line = command();
    let text = format!("{SECTION}\n```bash\necho \\\n```\ntext\n```bash\n{line}\n```\n");
    assert_eq!(measure_build(&text), Ok(()));
    let cut = format!("{SECTION}\n```bash\n{line} \\");
    assert_eq!(measure_build(&cut), Err(Refusal::Words(3)));
}
