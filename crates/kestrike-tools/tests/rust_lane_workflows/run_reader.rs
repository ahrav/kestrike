use super::workflow::{self, job_lane_commands, lane_commands, own_lane_commands};
use super::{FIRST, FOLDED, OPEN, SECOND, fis};

const SECOND_START: &str = "two run values start the lane fis";
const UNKEYED: &str =
    "a step the run reader cannot place, a line of a form the reader cannot place";

fn command(text: &str) -> Result<Option<String>, String> {
    lane_commands(text).map(|commands| commands.find("fis").map(str::to_owned))
}

fn behind(planted: &str) -> Result<Option<String>, String> {
    fis(&[OPEN, FIRST, SECOND, planted])
}

#[test]
fn a_property_on_a_step_s_first_key_leaves_the_key_column_at_the_property() {
    for planted in [
        "      - &two name: two\n        run: bash scripts/rust-lane.sh fis",
        "      - &two run: >-\n          bash scripts/rust-lane.sh fis",
        "      - !!map run: >-\n          bash scripts/rust-lane.sh fis",
        "      - name: two\n        &key run: >-\n          bash scripts/rust-lane.sh fis",
    ] {
        assert_eq!(behind(planted), Err(SECOND_START.to_owned()), "{planted:?}");
    }
    assert_eq!(
        fis(&["        &key run: >-", FIRST, SECOND]),
        Ok(Some(FOLDED.to_owned()))
    );
    assert_eq!(
        command(&format!(
            "jobs:\n  fis:\n    steps:\n      - &one run: >-\n{FIRST}\n{SECOND}\n"
        )),
        Ok(Some(FOLDED.to_owned()))
    );
    let nested = concat!(
        "jobs:\n  fis:\n    steps:\n",
        "      - &one name: one\n",
        "        env:\n",
        "             run: bash scripts/rust-lane.sh fis --planted\n",
        "        run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(
        command(nested),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
    assert_eq!(
        behind("      - &two run: bash scripts/rust-lane.sh fis\n          --planted"),
        Err("the step of the lane fis: the run value continues on a deeper line".to_owned())
    );
}

#[test]
fn a_steps_key_behind_node_properties_opens_the_job_s_steps() {
    let sound = Some("bash scripts/rust-lane.sh fis".to_owned());
    for key in ["&s steps:", "!!str steps:", "&s !!str steps:"] {
        let text =
            format!("jobs:\n  fis:\n    {key}\n      - run: bash scripts/rust-lane.sh fis\n");
        assert_eq!(command(&text), Ok(sound.clone()), "{key}");
        let twice = format!("{text}      - run: bash scripts/rust-lane.sh fis --planted\n");
        assert_eq!(command(&twice), Err(SECOND_START.to_owned()), "{key}");
        let elsewhere = format!(
            "jobs:\n  a:\n    steps:\n      - run: bash scripts/rust-lane.sh fis --planted\n{}",
            &text[5..]
        );
        assert_eq!(command(&elsewhere), Err(SECOND_START.to_owned()), "{key}");
    }
    assert_eq!(
        command("jobs:\n  fis:\n    &s steps: [{run: x}]\n"),
        Err("a step the run reader cannot place, a steps key with a value behind its colon: [{run: x}]".to_owned())
    );
}

#[test]
fn a_key_the_run_reader_cannot_read_is_refused() {
    assert_eq!(
        behind("      - run\t: bash scripts/rust-lane.sh fis --planted"),
        Err(SECOND_START.to_owned())
    );
    assert_eq!(
        command("jobs:\n  fis:\n    steps\t:\n      - run: bash scripts/rust-lane.sh fis\n"),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
    for (planted, line) in [
        (
            "      - \"r\\x75n\": bash scripts/rust-lane.sh fis --planted",
            "\"r\\x75n\": bash scripts/rust-lane.sh fis --planted",
        ),
        (
            "      - ? run\n        : bash scripts/rust-lane.sh fis --planted",
            "? run",
        ),
        ("      - <<: *first", "<<: *first"),
        ("      - name: two\n        run.x: y", "run.x: y"),
        (
            "      - run:bash scripts/rust-lane.sh fis --planted",
            "run:bash scripts/rust-lane.sh fis --planted",
        ),
    ] {
        assert_eq!(
            behind(planted),
            Err(format!("{UNKEYED}: {line}")),
            "{planted:?}"
        );
    }
    let matrix = concat!(
        "jobs:\n  steps:\n    strategy:\n      matrix:\n        steps:\n        - a\n",
        "    steps:\n    - run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(
        command(matrix),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
}

#[test]
fn an_ambiguous_line_break_anywhere_in_the_text_is_refused() {
    for code in ['\u{85}', '\u{2028}', '\u{2029}'] {
        let refusal = format!(
            "the workflow holds U+{:04X}, a character the run reader refuses",
            u32::from(code)
        );
        for text in [
            format!(
                "jobs:\n  fis:\n    steps:\n      - name: FIS{code}\n        run: bash scripts/rust-lane.sh fis\n"
            ),
            format!(
                "jobs:\n  fis:\n    steps:\n      # note{code}\n      - run: bash scripts/rust-lane.sh fis\n"
            ),
            format!(
                "# note{code}\njobs:\n  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n"
            ),
        ] {
            assert_eq!(command(&text), Err(refusal.clone()), "{text:?}");
        }
        let header = format!(
            "jobs:\n  fis:\n    steps:\n      - run: >-{code}          bash scripts/rust-lane.sh fis\n"
        );
        assert_eq!(command(&header), Err(refusal.clone()), "{header:?}");
    }
    assert_eq!(
        command("jobs:\n  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n"),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
}

#[test]
fn a_flow_or_alias_node_below_a_dash_or_a_steps_key_is_refused() {
    let flow = "a step the run reader cannot place, a step of a flow or alias form";
    for (planted, node) in [
        (
            "      -\n        {run: bash scripts/rust-lane.sh fis --planted}",
            "{run: bash scripts/rust-lane.sh fis --planted}",
        ),
        (
            "      - &two\n        {run: bash scripts/rust-lane.sh fis --planted}",
            "{run: bash scripts/rust-lane.sh fis --planted}",
        ),
        ("      - # note\n        *first", "*first"),
        ("      -\n        [run, x]", "[run, x]"),
    ] {
        assert_eq!(
            behind(planted),
            Err(format!("{flow}: {node}")),
            "{planted:?}"
        );
    }
    let below = "a step the run reader cannot place, a steps value below its key of another form than a block sequence";
    for node in ["[{run: bash scripts/rust-lane.sh fis}]", "*steps"] {
        let sound = "jobs:\n  a:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n";
        assert_eq!(
            command(&format!("{sound}  fis:\n    steps:\n      {node}\n")),
            Err(format!("{below}: {node}")),
            "{node}"
        );
    }
}

#[test]
fn only_a_job_s_own_steps_key_opens_a_steps_sequence() {
    let sound = Some("bash scripts/rust-lane.sh fis".to_owned());
    let env = "jobs:\n  fis:\n    env:\n      steps: one\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n";
    assert_eq!(command(env), Ok(sound.clone()));
    let scalar = concat!(
        "jobs:\n  fis:\n    env:\n      NOTE: |\n        steps:\n",
        "          - run: bash scripts/rust-lane.sh fis --planted\n",
        "    steps:\n      - run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(command(scalar), Ok(sound.clone()));
    let sibling = concat!(
        "jobs:\n  other:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n",
        "  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh toolchains\n",
    );
    assert_eq!(command(sibling), Ok(sound.clone()));
    let own = |text: &str| {
        job_lane_commands(text, "fis").map(|commands| commands.find("fis").map(str::to_owned))
    };
    assert_eq!(own(sibling), Ok(None));
    let swapped = concat!(
        "jobs:\n  other:\n    steps:\n      - run: bash scripts/rust-lane.sh toolchains\n",
        "  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(own(swapped), Ok(sound));
}

#[test]
fn a_run_value_behind_a_comment_line_is_refused() {
    let refusal =
        "a step the run reader cannot place, the run value continues behind a comment line";
    for comment in ["        # note", "      # note", "# note"] {
        let planted =
            format!("      - run:\n{comment}\n          bash scripts/rust-lane.sh fis --planted");
        assert_eq!(
            behind(&planted),
            Err(format!(
                "{refusal}: bash scripts/rust-lane.sh fis --planted"
            )),
            "{planted:?}"
        );
    }
    let header =
        "      - run:\n        # note\n          >-\n            bash scripts/rust-lane.sh fis";
    assert_eq!(
        behind(header),
        Err(format!("{refusal}: >- bash scripts/rust-lane.sh fis"))
    );
    assert_eq!(
        fis(&[OPEN, FIRST, SECOND, "        # note"]),
        Ok(Some(FOLDED.to_owned()))
    );
    let plain = format!("        run: {FOLDED}");
    assert_eq!(
        fis(&[&plain, "      # note", ""]),
        Ok(Some(FOLDED.to_owned()))
    );
}

#[test]
fn a_last_line_of_white_space_outside_ascii_is_refused() {
    let edge = "the step of the lane fis: a line of the run value holds white space outside ASCII";
    let plain = format!("        run: {FOLDED}");
    for refused in [
        &[OPEN, FIRST, SECOND, "          \u{a0}"][..],
        &[OPEN, FIRST, SECOND, "          \u{3000}"],
        &[&plain, "          \u{a0}"],
    ] {
        assert_eq!(fis(refused), Err(edge.to_owned()), "{refused:?}");
    }
    assert_eq!(
        fis(&[OPEN, FIRST, SECOND, "", "   "]),
        Ok(Some(FOLDED.to_owned()))
    );
}

#[test]
fn a_plain_run_value_ends_at_its_comment() {
    let lane = "bash scripts/rust-lane.sh fis";
    for (value, read) in [
        (
            "bash scripts/rust-lane.sh fis # then bash scripts/rust-lane.sh loom",
            lane,
        ),
        ("bash scripts/rust-lane.sh fis\t# note", lane),
        (
            "bash scripts/rust-lane.sh fis \"x # y\"",
            "bash scripts/rust-lane.sh fis \"x",
        ),
        (
            "bash scripts/rust-lane.sh fis a#b $#",
            "bash scripts/rust-lane.sh fis a#b $#",
        ),
    ] {
        let line = format!("        run: {value}");
        assert_eq!(fis(&[&line]), Ok(Some(read.to_owned())), "{value}");
    }
    let kept = [
        OPEN,
        FIRST,
        "          bash scripts/rust-lane.sh fis # kept",
    ];
    assert_eq!(fis(&kept), Ok(Some(format!("{FOLDED} # kept"))));
    assert_eq!(
        fis(&["        run: # bash scripts/rust-lane.sh fis"]),
        Err("the step of the lane fis: the run value opens with a YAML indicator".to_owned())
    );
}

#[test]
fn a_run_value_whose_text_can_hide_its_lane_is_refused_where_it_names_none() {
    let refused = "a run value the reader cannot read";
    for (planted, refusal, text) in [
        (
            "      - run: *fis",
            "the run value opens with a YAML indicator",
            "*fis",
        ),
        (
            "      - run: \"bash scripts/rust-lane.sh\\x20fis --planted\"",
            "the run value opens with a YAML indicator",
            "\"bash scripts/rust-lane.sh\\x20fis --planted\"",
        ),
        (
            "      - run: \"bash scripts/rust-lane.sh\\tfis\"",
            "the run value opens with a YAML indicator",
            "\"bash scripts/rust-lane.sh\\tfis\"",
        ),
        (
            "      - run:\n          *fis",
            "the run value continues on a deeper line",
            "*fis",
        ),
    ] {
        assert_eq!(
            behind(planted),
            Err(format!("{refused}, {refusal}: {text}")),
            "{planted:?}"
        );
    }
    let literal = "      - run: |\n          echo done\n          bash scripts/build.sh";
    assert_eq!(behind(literal), Ok(Some(FOLDED.to_owned())));
}

#[cfg(target_os = "linux")]
#[test]
fn the_credit_step_keeps_each_character_of_its_line_until_the_run_reader_judges_it() {
    let text = |command: &str| {
        format!(
            "name: x\njobs:\n  miri:\n    steps:\n      - name: Obligation receipt and credit\n        run: {command}\n      - name: after\n        run: true\n"
        )
    };
    let sound = "bash scripts/rust-lane.sh summary miri evidence";
    assert_eq!(workflow::credit(&text(sound), "miri"), sound);
    for code in ['\u{2028}', '\u{2029}', '\u{85}', '\u{1c}'] {
        let planted = text(&format!(
            "bash scripts/rust-lane.sh summary miri{code}evidence"
        ));
        let refusal = std::panic::catch_unwind(|| workflow::credit(&planted, "miri"))
            .expect_err("the credit step is refused");
        assert_eq!(
            refusal.downcast_ref::<String>().map(String::as_str),
            Some(
                format!(
                    "{} holds U+{:04X}, which the run reader refuses",
                    workflow::WORKFLOW,
                    u32::from(code)
                )
                .as_str()
            ),
            "{code:?}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_credit_step_in_a_job_s_block_scalar_supplies_no_command() {
    let note = concat!(
        "name: x\njobs:\n  miri:\n    note: |\n",
        "      - name: Obligation receipt and credit\n        run: bash scripts/fake.sh\n",
        "    steps:\n",
    );
    for steps in [
        "      - name: build\n        run: true\n",
        "      - name: other\n        run: bash scripts/fake.sh\n",
    ] {
        let text = format!("{note}{steps}");
        let refusal = std::panic::catch_unwind(|| workflow::credit(&text, "miri"))
            .expect_err("the credit text in the block scalar is refused");
        let message = refusal.downcast_ref::<String>().map_or("", String::as_str);
        assert!(
            message.contains("miri has one credit step"),
            "{text}: {message}"
        );
    }
    let real = format!(
        "{note}      - name: Obligation receipt and credit\n        run: bash scripts/real.sh\n"
    );
    assert_eq!(workflow::credit(&real, "miri"), "bash scripts/real.sh");
    let used =
        format!("{real}      - name: Obligation receipt and credit\n        uses: ./credit\n");
    let refusal = std::panic::catch_unwind(|| workflow::credit(&used, "miri"))
        .expect_err("a second credit step is refused");
    let message = refusal.downcast_ref::<String>().map_or("", String::as_str);
    assert!(message.contains("miri has one credit step"), "{message}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_credit_reader_refuses_a_line_it_cannot_place_and_a_credit_command_of_a_refused_form() {
    let refused = |text: &str| {
        std::panic::catch_unwind(|| workflow::credit(text, "miri"))
            .expect_err("the credit step is refused")
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default()
    };
    let head = "name: x\njobs:\n  miri:\n    steps:\n";
    let credit = "      - name: Obligation receipt and credit\n";
    let flow = format!("{head}{credit}        run: bash scripts/real.sh\n      - {{run: true}}\n");
    assert_eq!(
        refused(&flow),
        format!(
            "{}: Some(\"a step of a flow or alias form\"): {{run: true}}",
            workflow::WORKFLOW
        )
    );
    for (run, refusal, text) in [
        (
            "\"bash scripts/real.sh\"",
            "the run value opens with a YAML indicator",
            "\"bash scripts/real.sh\"",
        ),
        (
            "|\n          bash scripts/real.sh",
            "the run block is no `>-` block",
            "bash scripts/real.sh",
        ),
        (
            "bash\n          scripts/real.sh",
            "the run value continues on a deeper line",
            "bash scripts/real.sh",
        ),
    ] {
        let planted = format!("{head}{credit}        run: {run}\n");
        assert_eq!(
            refused(&planted),
            format!("miri's credit step: {refusal}: {text}"),
            "{run}"
        );
    }
    let noted = format!(
        "{head}      - name: Obligation receipt and credit # the receipt\n        run: bash scripts/real.sh # note\n"
    );
    assert_eq!(workflow::credit(&noted, "miri"), "bash scripts/real.sh");
}

#[cfg(target_os = "linux")]
#[test]
fn each_job_that_credits_a_receipt_holds_one_credit_step_that_names_the_job() {
    let text = workflow::read(workflow::WORKFLOW);
    let jobs = workflow::workflow_jobs(&text);
    let credited: Vec<&str> = jobs
        .iter()
        .filter(|(_, body)| {
            body.contains("Obligation receipt and credit")
                || body.contains("verify-receipts credit")
        })
        .map(|(job, _)| job)
        .collect();
    for job in ["workspace", "fuzz", "quint"] {
        assert!(credited.contains(&job), "{job} among {credited:?}");
    }
    for job in credited {
        let command = workflow::credit(&text, job);
        assert_eq!(credit_job(&command), Ok(job), "{command}");
    }
}

/// The verifier's options that the committed credit steps name.
#[cfg(target_os = "linux")]
const CREDIT_OPTIONS: [&str; 4] = ["--job", "--module", "--receipt", "--evidence"];

/// `credit_job` requires exactly one literal `--job` and permits each other option in
/// [`CREDIT_OPTIONS`] at most once.
#[cfg(target_os = "linux")]
fn credit_job(command: &str) -> Result<&str, String> {
    let words: Vec<&str> = command
        .strip_prefix("bash scripts/tool.sh verify-receipts credit ")
        .ok_or("the command does not start the verifier's credit")?
        .split_ascii_whitespace()
        .collect();
    let option = |word: &&str| word.starts_with('-');
    let options: Vec<&str> = words.iter().copied().filter(option).collect();
    if let Some(other) = options
        .iter()
        .find(|option| !CREDIT_OPTIONS.contains(option))
    {
        return Err(format!(
            "the credit command holds {other}, which no credit step names"
        ));
    }
    if let Some(twice) = CREDIT_OPTIONS
        .iter()
        .find(|name| options.iter().filter(|option| option == name).count() > 1)
    {
        return Err(format!("the credit command holds {twice} twice"));
    }
    let plain = |word: &str| {
        let path = |c: char| c.is_ascii_alphanumeric() || "_./-".contains(c);
        !word.is_empty() && word.chars().all(path)
    };
    let value = |word: &&str| {
        let variable = word
            .strip_prefix("\"$")
            .and_then(|behind| behind.strip_suffix('"'));
        plain(word)
            || variable.is_some_and(|name| plain(name) && !name.starts_with(['.', '/', '-']))
    };
    if let Some(other) = words.iter().find(|word| !(option(word) || value(word))) {
        return Err(format!(
            "the credit command holds {other}, which is no option and no value the reader reads"
        ));
    }
    for pair in words.chunks(2) {
        if !option(&pair[0]) {
            return Err(format!(
                "the credit command holds {} behind no option",
                pair[0]
            ));
        }
        if pair.get(1).is_none_or(option) {
            return Err(format!("the credit command gives {} no value", pair[0]));
        }
    }
    if !options.contains(&"--evidence") {
        return Err("the credit command names no --evidence".to_owned());
    }
    words
        .iter()
        .position(|word| *word == "--job")
        .and_then(|at| words.get(at + 1))
        .copied()
        .ok_or_else(|| "the credit command gives --job no value".to_owned())
}

#[cfg(target_os = "linux")]
#[test]
fn a_credit_command_names_one_job_in_options_written_whole_and_once() {
    let text = workflow::read(workflow::WORKFLOW);
    let sound = "credit --job fuzz --evidence evidence\n";
    assert_eq!(text.matches(sound).count(), 1, "{sound:?}");
    let planted = |arguments: &str| {
        workflow::credit(
            &text.replacen(sound, &format!("credit {arguments}\n"), 1),
            "fuzz",
        )
    };
    assert_eq!(
        credit_job(&planted("--job fuzz --evidence evidence")),
        Ok("fuzz")
    );
    for (arguments, refusal) in [
        (
            "--job fuzz --evidence evidence --job miri",
            "the credit command holds --job twice",
        ),
        (
            "--job fuzz --evidence evidence --jo miri",
            "the credit command holds --jo, which no credit step names",
        ),
        (
            "--job fuzz --evidence evidence --job=miri",
            "the credit command holds --job=miri, which no credit step names",
        ),
        (
            "--job fuzz --evidence evidence --help",
            "the credit command holds --help, which no credit step names",
        ),
        (
            "--job fuzz --evidence evidence -h",
            "the credit command holds -h, which no credit step names",
        ),
        (
            "--evidence evidence",
            "the credit command gives --job no value",
        ),
        (
            "--evidence evidence --job",
            "the credit command gives --job no value",
        ),
        (
            "--job --evidence evidence",
            "the credit command gives --job no value",
        ),
        (
            "--job fuzz --evidence evidence '--help'",
            "the credit command holds '--help', which is no option and no value the reader reads",
        ),
        (
            "--job fuzz --evidence evidence \\--help",
            "the credit command holds \\--help, which is no option and no value the reader reads",
        ),
        (
            "--job fuzz --evidence evidence $EXTRA",
            "the credit command holds $EXTRA, which is no option and no value the reader reads",
        ),
        (
            "--job fuzz --evidence evidence || true",
            "the credit command holds ||, which is no option and no value the reader reads",
        ),
        (
            "--job fuzz \"$EXTRA\" --evidence evidence",
            "the credit command holds \"$EXTRA\" behind no option",
        ),
        (
            "--job fuzz --evidence evidence extra",
            "the credit command holds extra behind no option",
        ),
        (
            "--job fuzz --evidence",
            "the credit command gives --evidence no value",
        ),
        ("--job fuzz", "the credit command names no --evidence"),
        (
            "--job fuzz --receipt evidence/receipt.json",
            "the credit command names no --evidence",
        ),
    ] {
        let command = planted(arguments);
        assert_eq!(credit_job(&command), Err(refusal.to_owned()), "{command}");
    }
    assert_eq!(
        credit_job("bash scripts/tool.sh verify-receipts gate --job fuzz"),
        Err("the command does not start the verifier's credit".to_owned())
    );
    assert_eq!(
        credit_job(&planted("--job miri --evidence evidence")),
        Ok("miri")
    );
    assert_eq!(
        credit_job(&planted("--evidence evidence --job fuzz")),
        Ok("fuzz")
    );
}

#[test]
fn a_document_start_line_opens_the_workflow() {
    let text = "---\njobs:\n  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n";
    assert_eq!(
        command(text),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
    assert_eq!(
        command(&format!("# note\n--- # start\n{}", &text[4..])),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
    assert_eq!(
        command(&format!("{text}---\n")),
        Err(format!("{UNKEYED}: ---"))
    );
    assert_eq!(
        command(&format!("---#note\n{}", &text[4..])),
        Err(format!("{UNKEYED}: ---#note"))
    );
}

#[test]
fn a_value_another_job_holds_leaves_one_job_s_lanes_readable() {
    let text = concat!(
        "jobs:\n  other:\n    steps:\n      - run: \"echo done\"\n",
        "  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(
        job_lane_commands(text, "fis").map(|commands| commands.find("fis").map(str::to_owned)),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
    assert_eq!(
        command(text),
        Err("a run value the reader cannot read, the run value opens with a YAML indicator: \"echo done\"".to_owned())
    );
    let flow = concat!(
        "jobs:\n  other:\n    steps:\n      - {run: bash scripts/rust-lane.sh fis --planted}\n",
        "  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(
        job_lane_commands(flow, "fis").map(|commands| commands.find("fis").map(str::to_owned)),
        Err(
            "a step the run reader cannot place, a step of a flow or alias form: \
             {run: bash scripts/rust-lane.sh fis --planted}"
                .to_owned()
        )
    );
}

#[test]
fn a_key_left_of_its_mapping_s_first_key_is_refused() {
    let job =
        "jobs:\n  fis:\n      env: x\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n";
    assert_eq!(command(job), Err(format!("{UNKEYED}: steps:")));
    let jobs = concat!(
        "jobs:\n    other:\n      steps:\n        - run: bash scripts/rust-lane.sh toolchains\n",
        "  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(command(jobs), Err(format!("{UNKEYED}: fis:")));
    let step = concat!(
        "jobs:\n  fis:\n    steps:\n      - name: one\n",
        "       run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(
        command(step),
        Err(format!("{UNKEYED}: run: bash scripts/rust-lane.sh fis"))
    );
}

#[test]
fn a_repeated_jobs_key_job_name_or_steps_key_is_read_again() {
    let fis = "bash scripts/rust-lane.sh fis";
    let planted = format!("{fis} --planted");
    let job =
        |name: &str, command: &str| format!("  {name}:\n    steps:\n      - run: {command}\n");
    for twice in [
        format!("jobs:\n{}jobs:\n{}", job("a", fis), job("b", &planted)),
        format!("jobs:\n{}{}", job("fis", fis), job("fis", &planted)),
        format!(
            "jobs:\n{}    steps:\n      - run: {planted}\n",
            job("fis", fis)
        ),
    ] {
        assert_eq!(command(&twice), Err(SECOND_START.to_owned()), "{twice}");
    }
    for later in [
        format!("jobs:\n{}jobs:\n{}", job("a", "true"), job("fis", fis)),
        format!("jobs:\n{}{}", job("fis", "true"), job("fis", fis)),
        format!(
            "jobs:\n{}    steps:\n      - run: {fis}\n",
            job("fis", "true")
        ),
    ] {
        assert_eq!(command(&later), Ok(Some(fis.to_owned())), "{later}");
    }
}

#[test]
fn a_jobs_key_or_a_job_with_a_value_behind_its_colon_is_refused() {
    let other =
        "a step the run reader cannot place, a jobs key or a job with a value behind its colon";
    let sound = "jobs:\n  a:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n";
    for (text, tail) in [
        (
            "jobs: {fis: {steps: [{run: bash scripts/rust-lane.sh fis}]}}\n".to_owned(),
            "{fis: {steps: [{run: bash scripts/rust-lane.sh fis}]}}",
        ),
        (
            "jobs: &jobs\n  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n"
                .to_owned(),
            "&jobs",
        ),
        (
            format!(
                "{sound}  fis: {{steps: [{{run: bash scripts/rust-lane.sh fis --planted}}]}}\n"
            ),
            "{steps: [{run: bash scripts/rust-lane.sh fis --planted}]}",
        ),
        (format!("{sound}  fis: *a\n"), "*a"),
    ] {
        assert_eq!(command(&text), Err(format!("{other}: {tail}")), "{text}");
    }
    let noted = concat!(
        "jobs: # the lanes\n  fis: # the lane\n",
        "    steps:\n      - run: bash scripts/rust-lane.sh fis\n",
    );
    assert_eq!(
        command(noted),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
}

#[test]
fn the_step_mapping_reader_ends_a_plain_value_at_its_comment() {
    let job = concat!(
        "    steps:\n      - name: \"a # b\"\n",
        "        run: bash scripts/rust-lane.sh fis # note\n",
        "        if: always()\t# note\n",
    );
    let steps = workflow::steps(job).expect("the steps read");
    assert_eq!(steps[0].get("run"), "bash scripts/rust-lane.sh fis");
    assert_eq!(steps[0].get("if"), "always()");
    assert_eq!(steps[0].get("name"), "\"a # b\"");
}

#[test]
fn the_unknown_call_scan_refuses_a_value_whose_lane_it_cannot_read() {
    for planted in [
        super::CALLS.replace(
            "run: bash scripts/rust-lane.sh  litmus",
            "run: \"bash scripts/rust-lane.sh\\x20lane-typo\"",
        ),
        super::CALLS.replace(
            "# scripts/rust-lane.sh has",
            "# scripts/rust-lane.sh\u{2028}has",
        ),
    ] {
        assert_ne!(planted, super::CALLS);
        assert!(
            std::panic::catch_unwind(|| super::unknown_calls(&planted)).is_err(),
            "{planted}"
        );
    }
    assert!(super::unknown_calls(super::CALLS).is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn a_credit_step_is_counted_by_the_name_a_runner_reads_and_no_other_step_names_the_verifier() {
    let refused = |text: &str| {
        std::panic::catch_unwind(|| workflow::credit(text, "miri"))
            .expect_err("the credit step is refused")
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default()
    };
    let run = "        run: bash scripts/tool.sh verify-receipts credit --job miri\n";
    let credit = format!(
        "name: x\njobs:\n  miri:\n    steps:\n      - name: Obligation receipt and credit\n{run}"
    );
    assert_eq!(
        workflow::credit(&credit, "miri"),
        "bash scripts/tool.sh verify-receipts credit --job miri"
    );
    for name in [
        "\"Obligation receipt and credit\"",
        "'Obligation receipt and credit'",
        "'Obligation receipt and credit' # again",
    ] {
        let message = refused(&format!("{credit}      - name: {name}\n{run}"));
        assert!(
            message.contains("miri has one credit step"),
            "{name}: {message}"
        );
    }
    assert_eq!(
        refused(&format!("{credit}      - name: Tail\n{run}")),
        "miri names the verifier in the step \"Tail\", which is no credit step"
    );
    for (name, line) in [
        ("\"a\\x20b\"", "name: \"a\\x20b\""),
        (">-\n          folded", "name: >-"),
        ("&anchor a", "name: &anchor a"),
        ("one\n          two", "name: one"),
    ] {
        assert_eq!(
            refused(&format!(
                "{credit}      - name: {name}\n        run: true\n"
            )),
            format!(
                "{}: Some(\"a step name of another form than a plain or a quoted value on one \
                 line\"): {line}",
                workflow::WORKFLOW
            ),
            "{name}"
        );
    }
}

#[test]
fn a_value_that_leaves_a_quote_or_a_flow_collection_open_is_refused() {
    let fis = Ok(Some("bash scripts/rust-lane.sh fis".to_owned()));
    let step = |planted: &str| {
        format!(
            "jobs:\n  fis:\n    steps:\n      - name: one\n{planted}        run: bash scripts/rust-lane.sh fis\n"
        )
    };
    for (planted, line) in [
        ("        env: {A: \"x\n", "env: {A: \"x"),
        ("        env:\n          A: \"x\n", "A: \"x"),
        ("        env:\n          A: 'x\n", "A: 'x"),
        ("        with: [a,\n", "with: [a,"),
        ("        if: \"always()\n", "if: \"always()"),
        ("        with:\n          - \"x\\\"\n", "- \"x\\\""),
        ("        env: {A: 1, # }\n", "env: {A: 1, # }"),
        ("        with: [a,# ]\n", "with: [a,# ]"),
        ("        with: {a: b', c: '}\n", "with: {a: b', c: '}"),
        ("        env:\n          A.B: \"x\n", "A.B: \"x"),
        ("        env:\n          \"a b\": [x\n", "\"a b\": [x"),
        ("        env:\n          ? a\n          : 'x\n", ": 'x"),
    ] {
        assert_eq!(
            command(&step(planted)),
            Err(format!(
                "a step the run reader cannot place, a value that leaves a quote or a flow \
                 collection open at its line's end: {line}"
            )),
            "{planted:?}"
        );
    }
    for planted in [
        "        env: {A: \"x\", B: 'y''s', C: [1, {d: 2}]} # closed\n",
        "        with:\n          script: |\n            echo \"open\n            [also open\n",
        "        env:\n          A: it's\n          B: a[0\n",
        "        env: {A: it's, B: a#b}\n",
        "        with:\n          - \"a: [b\"\n          - x # : \"\n",
        "        env:\n          A.B: |\n            \"open\n",
    ] {
        assert_eq!(command(&step(planted)), fis, "{planted:?}");
    }
}

#[test]
fn a_step_or_a_defaults_key_that_names_a_shell_is_refused() {
    let steps = "    steps:\n      - run: bash scripts/rust-lane.sh fis\n";
    let step = "a step the run reader cannot place, a step that names its shell";
    let defaults = "a step the run reader cannot place, a defaults key that names the run shell \
                    or that the reader cannot read";
    for (text, refusal) in [
        (
            format!("jobs:\n  fis:\n{steps}        shell: python\n"),
            format!("{step}: shell: python"),
        ),
        (
            "jobs:\n  fis:\n    steps:\n      - shell: sh\n        run: bash scripts/rust-lane.sh fis\n".to_owned(),
            format!("{step}: shell: sh"),
        ),
        (
            format!("defaults:\n  run:\n    shell: sh\njobs:\n  fis:\n{steps}"),
            format!("{defaults}: shell: sh"),
        ),
        (
            format!("jobs:\n  fis:\n    defaults:\n      run:\n        shell: pwsh\n{steps}"),
            format!("{defaults}: shell: pwsh"),
        ),
        (
            format!("defaults: {{run: {{shell: sh}}}}\njobs:\n  fis:\n{steps}"),
            format!("{defaults}: {{run: {{shell: sh}}}}"),
        ),
        (
            format!("defaults:\n  run: {{shell: sh}}\njobs:\n  fis:\n{steps}"),
            format!("{defaults}: {{shell: sh}}"),
        ),
    ] {
        assert_eq!(command(&text), Err(refusal), "{text}");
    }
    let placed = format!("defaults:\n  run:\n    working-directory: x\njobs:\n  fis:\n{steps}");
    assert_eq!(
        command(&placed),
        Ok(Some("bash scripts/rust-lane.sh fis".to_owned()))
    );
}

#[test]
fn a_run_value_that_names_the_lane_script_in_another_form_than_a_plain_call_is_refused() {
    let two = |planted: &str| {
        format!(
            "jobs:\n  fis:\n    steps:\n      - run: bash scripts/rust-lane.sh fis\n      - run: {planted}\n"
        )
    };
    for (planted, piece) in [
        (
            "bash \"scripts/rust-lane.sh\" fis",
            "scripts/rust-lane.sh\" fis",
        ),
        (
            "bash 'scripts/rust-lane.sh' fis",
            "scripts/rust-lane.sh' fis",
        ),
        ("bash \"scripts\"/rust-lane.sh fis", "rust-lane.sh fis"),
        (
            "bash scripts/rust-lane.sh \"fis\"",
            "scripts/rust-lane.sh \"fis\"",
        ),
        (
            "bash scripts/rust-lane.sh 'fis'",
            "scripts/rust-lane.sh 'fis'",
        ),
        (
            "bash scripts/rust-lane.sh $LANE",
            "scripts/rust-lane.sh $LANE",
        ),
        (
            "bash scripts/rust-lane.sh fis\"\"",
            "scripts/rust-lane.sh fis\"\"",
        ),
        (
            "|\n          bash scripts/rust-lane.sh \\\n            fis",
            "scripts/rust-lane.sh \\",
        ),
    ] {
        assert_eq!(
            command(&two(planted)),
            Err(format!(
                "a run value names the lane script in a form the reader cannot read: {piece}"
            )),
            "{planted:?}"
        );
    }
    for sound in [
        "wc -l scripts/rust-lane.sh",
        "bash scripts/rust-lane.sh; echo done",
        "bash scripts/rust-lane.sh toolchains && echo \"$MODULE\"",
    ] {
        assert_eq!(
            command(&two(sound)),
            Ok(Some("bash scripts/rust-lane.sh fis".to_owned())),
            "{sound:?}"
        );
    }
}

#[test]
fn a_lane_that_starts_in_another_job_than_its_own_is_refused() {
    let job =
        |name: &str, command: &str| format!("  {name}:\n    steps:\n      - run: {command}\n");
    let fis = "bash scripts/rust-lane.sh fis";
    let quint = "bash scripts/rust-lane.sh quint";
    let own = format!("jobs:\n{}{}", job("fis", fis), job("quint-shard", quint));
    let read = own_lane_commands(&[&own]).expect("each lane starts in its own job");
    assert_eq!(
        read.iter().collect::<Vec<_>>(),
        [("fis", fis), ("quint", quint)]
    );
    for (moved, refusal) in [
        (
            format!("jobs:\n{}{}", job("hardware", fis), job("fis", "true")),
            "the lane fis starts in the job hardware, where the job fis runs it",
        ),
        (
            format!("jobs:\n{}", job("quint", quint)),
            "the lane quint starts in the job quint, where the job quint-shard runs it",
        ),
    ] {
        assert_eq!(
            own_lane_commands(&[&moved]).err().as_deref(),
            Some(refusal),
            "{moved}"
        );
    }
}
