use crate::recipe::{Assignment, Refusal, SECTION, measure_assignments};

fn recipe(block: &str) -> String {
    format!("# Recipe\n\n{SECTION}\n\nText.\n\n```bash\n{block}\n```\n\n## The kind's receipt\n")
}

fn tick(value: &str) -> Assignment {
    Assignment {
        name: "TICK".to_owned(),
        value: value.to_owned(),
    }
}

#[test]
fn a_captured_line_that_closes_on_its_last_argument_counts_as_a_measure_line() {
    let plain = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
    let captured =
        "measured=\"$(TICK=shipped cargo test --locked -p kestrike --lib --release --no-run)\"";
    assert_eq!(
        measure_assignments(&recipe(captured)),
        Ok(vec![tick("shipped")])
    );
    let both = recipe(&format!("{plain}\n{captured}"));
    assert_eq!(measure_assignments(&both), Err(Refusal::Lines(2)));
}

#[test]
fn an_argument_beside_the_redirection_or_inside_the_capture_is_refused() {
    for line in [
        "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run 2>&1 --features x | units",
        "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run 2>&1 | units --features x",
        "measured=\"$(TICK=shipped cargo test --locked -p kestrike --lib --release --no-run '--cfg=a)' 2>&1 | units)\"",
        "measured=\"$(TICK=shipped cargo test --locked -p kestrike --lib --release --no-run)",
        "measured=\"$(TICK=shipped cargo test --locked -p kestrike --lib --release --no-run",
    ] {
        let text = recipe(line);
        let at = text.lines().position(|found| found == line).unwrap() + 1;
        assert_eq!(
            measure_assignments(&text),
            Err(Refusal::Arguments(at)),
            "{line}"
        );
    }
}

#[test]
fn the_one_measure_line_gives_its_assignments_through_a_capture_and_a_continuation() {
    let text = recipe(
        "lane=\"$(cargo test --locked -p kestrike --lib --no-run 2>&1 | built)\"\n\
         measured=\"$(TICK=shipped OTHER=1 cargo test -v --locked -p kestrike --lib --release --no-run \\\n  \
         2>&1 | units)\"",
    );
    let other = Assignment {
        name: "OTHER".to_owned(),
        value: "1".to_owned(),
    };
    assert_eq!(measure_assignments(&text), Ok(vec![tick("shipped"), other]));
}

#[test]
fn a_release_build_with_no_assignment_is_no_measure_line() {
    let text = recipe(
        "release=\"$(cargo test --locked -p kestrike --lib --release --no-run \\\n  2>&1 | built)\"\n\
         TICK=shipped cargo test --locked -p kestrike --lib --release --no-run",
    );
    assert_eq!(measure_assignments(&text), Ok(vec![tick("shipped")]));
}

#[test]
fn a_section_with_no_measure_line_is_refused() {
    let text = recipe("cargo test --locked -p kestrike --lib --release --no-run");
    assert_eq!(measure_assignments(&text), Err(Refusal::Lines(0)));
    let refusal = Refusal::Lines(0).to_string();
    assert!(refusal.contains("0 measure build lines"), "{refusal}");
}

#[test]
fn a_section_with_two_measure_lines_is_refused() {
    let line = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
    let text = recipe(&format!("{line}\n{line}"));
    assert_eq!(measure_assignments(&text), Err(Refusal::Lines(2)));
}

#[test]
fn a_measure_line_outside_the_section_or_its_fences_is_not_read() {
    let line = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
    let text = format!(
        "```bash\n{line}\n```\n{SECTION}\n{line}\n```bash\n{line}\n```\n## Next\n```bash\n{line}\n```\n"
    );
    assert_eq!(measure_assignments(&text), Ok(vec![tick("shipped")]));
}

#[test]
fn a_value_the_shell_would_expand_is_refused_with_its_line() {
    let text = recipe("TICK=$HOME cargo test --locked -p kestrike --lib --release --no-run");
    let line = text
        .lines()
        .position(|line| line.starts_with("TICK="))
        .unwrap()
        + 1;
    assert_eq!(measure_assignments(&text), Err(Refusal::Value(line)));
}

#[test]
fn a_recipe_with_no_section_or_two_is_refused() {
    assert_eq!(measure_assignments("# Recipe\n"), Err(Refusal::Section(0)));
    let twice = format!("{}{}", recipe(""), recipe(""));
    assert_eq!(measure_assignments(&twice), Err(Refusal::Section(2)));
}

#[test]
#[ignore = "the recipe's section builds the measure binary and holds no measure build line, so `check build` refuses it"]
fn the_repository_s_recipe_assigns_the_measure_tick_once() {
    let path = crate::custody_tests::repository()
        .join("crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe.md");
    let text = std::fs::read_to_string(path).expect("the recipe reads");
    let assignments = measure_assignments(&text).expect("the recipe holds one measure build line");
    let [found] = assignments.as_slice() else {
        panic!("the measure build line holds {assignments:?}");
    };
    assert!(found.name.starts_with("KESTRIKE_MEASURE_"), "{found:?}");
    assert!(found.name.ends_with("_RUN"), "{found:?}");
    assert_eq!(found.value, "shipped");
}

#[test]
fn a_measure_line_with_other_cargo_arguments_is_refused_with_its_line() {
    for arguments in [
        "--locked -p kestrike --lib --release --no-run --features x",
        "-p kestrike --lib --release --no-run",
        "--locked -p kestrike --lib --release --no-run --config build.jobs=1",
    ] {
        let text = recipe(&format!("TICK=shipped cargo test {arguments} 2>&1 | units"));
        let line = text
            .lines()
            .position(|line| line.starts_with("TICK="))
            .unwrap()
            + 1;
        assert_eq!(
            measure_assignments(&text),
            Err(Refusal::Arguments(line)),
            "{arguments}"
        );
    }
}

#[test]
fn a_continuation_ahead_of_the_closing_fence_keeps_the_fence() {
    let line = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
    let text = format!("{SECTION}\n```bash\necho \\\n```\ntext\n```bash\n{line}\n```\n");
    assert_eq!(measure_assignments(&text), Ok(vec![tick("shipped")]));
}

#[test]
fn an_empty_value_is_refused_with_its_line() {
    let text = recipe("TICK= cargo test --locked -p kestrike --lib --release --no-run");
    let line = text
        .lines()
        .position(|line| line.starts_with("TICK="))
        .unwrap()
        + 1;
    assert_eq!(measure_assignments(&text), Err(Refusal::Value(line)));
}

#[test]
fn a_continuation_joins_inside_its_block_and_another_package_s_build_is_passed_over() {
    let first = "TICK=shipped cargo test --locked -p kestrike --lib --release \\\n  --no-run";
    assert_eq!(
        measure_assignments(&recipe(first)),
        Ok(vec![tick("shipped")])
    );
    let line = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
    let other = "OTHER=1 cargo test --locked -p kestrike-tools --lib --release --no-run";
    let both = recipe(&format!("{other}\n{line}"));
    assert_eq!(measure_assignments(&both), Ok(vec![tick("shipped")]));
    let cut = format!("{SECTION}\n```bash\n{line} \\");
    assert_eq!(measure_assignments(&cut), Err(Refusal::Arguments(3)));
}

#[test]
fn a_leading_token_whose_name_is_no_identifier_is_no_assignment() {
    let build = "cargo test --locked -p kestrike --lib --release --no-run";
    for token in [
        "1TICK=shipped",
        "TI-CK=shipped",
        "--tick=shipped",
        "=shipped",
    ] {
        let text = recipe(&format!("{token} {build}"));
        assert_eq!(
            measure_assignments(&text),
            Err(Refusal::Lines(0)),
            "{token}"
        );
    }
    let text = recipe(&format!("_TICK_2=shipped {build}"));
    let found = Assignment {
        name: "_TICK_2".to_owned(),
        value: "shipped".to_owned(),
    };
    assert_eq!(measure_assignments(&text), Ok(vec![found]));
}
