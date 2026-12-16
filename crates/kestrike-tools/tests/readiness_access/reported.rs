//! Cases that hold each rule of [`scans`](super::scans) to texts written for it: the escalation,
//! parameter and step-effect rules, each branch of the three matchers written as code, and each
//! refusal of the access and escalation scans.

use std::collections::{BTreeMap, BTreeSet};

use super::scans::{
    commands, inherited_access, miswritten_gate_states, not_read_only, owned, pairs, parameters,
    parameters_section, reads_a_state_field, step_reads_undeclared, undeclared, unescalated,
    unlisted, unprofiled,
};

#[test]
fn a_guide_whose_text_names_an_escalation_parameter_that_its_escalation_row_omits_is_reported() {
    let declared = concat!(
        "| Escalation | `{escalation_store}`; `{escalation_owner}` for `coverage-saturated`. |\n",
        "| `coverage-saturated` | ticket | x | y | Observation; escalate to `{escalation_owner}`. |\n",
        "- **Deviation:** escalate to `{escalation_store}`.\n",
    );
    let lacks = |text: &str| unescalated(text).expect("the text holds an Escalation row");
    assert_eq!(lacks(declared), Vec::<String>::new());
    let row = declared.replace("; `{escalation_owner}` for `coverage-saturated`", "");
    assert_eq!(lacks(&row), ["{escalation_owner}"]);
    let step = declared.replace("`{escalation_store}`; ", "");
    assert_eq!(lacks(&step), ["{escalation_store}"]);
    let other = declared.replace(
        "| Escalation | `{escalation_store}`; `{escalation_owner}` for",
        "| Escalation | `{oncall}` for",
    );
    assert_eq!(lacks(&other), ["{escalation_owner}", "{escalation_store}"]);
}

const GUIDE: &str = concat!(
    "### Step G1: Read\n\n- **Effect:** READ-ONLY\n\n### Step G2: Open\n\n{}- **Action:** open it.\n\n",
    "## After the steps\n\n{}\n",
);

fn filled(template: &str, first: &str, second: &str) -> String {
    template.replacen("{}", first, 1).replacen("{}", second, 1)
}

fn found(entries: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    entries
        .iter()
        .map(|(place, values)| ((*place).to_owned(), owned(values)))
        .collect()
}

/// `not_read_only` checks each step's shown Effect fields separately and lists a field behind the
/// steps or inside a fenced block under `elsewhere` where its value differs from `READ-ONLY`.
#[test]
fn a_guide_step_that_states_no_effect_or_another_than_read_only_is_reported() {
    let (stated, other, step) = (
        "- **Effect:** READ-ONLY\n",
        "- **Effect**: READ-ONLY\n",
        "### Step G2: Open",
    );
    for field in [stated, other] {
        assert_eq!(
            not_read_only(&filled(GUIDE, field, "")),
            found(&[]),
            "{field}"
        );
        assert_eq!(
            not_read_only(&filled(GUIDE, field, field)),
            found(&[]),
            "{field}"
        );
    }
    let both = format!("{stated}{other}");
    let fenced = format!("```\n{stated}```\n");
    let commented = format!("<!--\n{stated}-->\n");
    for (field, values) in [
        ("", &[][..]),
        ("- **Effect**: IRREVERSIBLE\n", &["IRREVERSIBLE"][..]),
        ("- **Effect:** REVERSIBLE\n", &["REVERSIBLE"][..]),
        (
            "- **Effect**: READ-ONLY, HIGH-BLAST-RADIUS\n",
            &["READ-ONLY, HIGH-BLAST-RADIUS"][..],
        ),
        (both.as_str(), &["READ-ONLY", "READ-ONLY"][..]),
        (fenced.as_str(), &[][..]),
        (commented.as_str(), &[][..]),
    ] {
        assert_eq!(
            not_read_only(&filled(GUIDE, field, "")),
            found(&[(step, values)]),
            "{field}"
        );
    }
    assert_eq!(
        not_read_only(&filled(GUIDE, "", stated)),
        found(&[(step, &[])])
    );
    assert_eq!(
        not_read_only(&filled(GUIDE, stated, "- **Effect**: REVERSIBLE")),
        found(&[("elsewhere", &["REVERSIBLE"])])
    );
    let inside = format!("{stated}```\n- **Effect:** IRREVERSIBLE\n```\n");
    assert_eq!(
        not_read_only(&filled(GUIDE, &inside, "")),
        found(&[("elsewhere", &["IRREVERSIBLE"])])
    );
    let deeper = GUIDE.replace("### Step", "#### Step");
    assert_eq!(
        not_read_only(&filled(&deeper, stated, "")),
        found(&[("### Step", &[])])
    );
    assert_eq!(
        not_read_only(&filled(&deeper, stated, "- **Effect:** x")),
        found(&[("### Step", &[]), ("elsewhere", &["x"])])
    );
}

#[test]
fn each_branch_of_the_matchers_written_as_code_gives_the_result_of_its_pattern() {
    for (text, found) in [
        ("`jaws ec2 describe-volumes`", &[][..]),
        ("`\u{b2}aws ec2 describe-volumes`", &[][..]),
        ("`\u{e9}aws ec2 describe-volumes`", &[][..]),
        (
            "`\u{301}aws ec2 describe-volumes`",
            &["aws ec2 describe-volumes"][..],
        ),
        ("`_aws ec2 describe-volumes`", &[][..]),
    ] {
        assert_eq!(unprofiled(text), found, "{text:?}");
    }
    let shown = concat!(
        "`aws ec2 describe-volumes --profile {ec2_read_profile}` and the tool `aws` itself\n",
        "```\naws dynamodb scan \\\n  --profile {store_read_profile} --table-name t\n```\n",
    );
    assert_eq!(
        commands(shown),
        [
            owned(&["ec2", "describe-volumes", "--profile", "{ec2_read_profile}"]),
            owned(&[
                "dynamodb",
                "scan",
                "--profile",
                "{store_read_profile}",
                "--table-name",
                "t",
            ]),
        ]
    );
    for (text, field, wrong) in [
        ("`gate.stateX`held` reads", false, &[][..]),
        ("`zones.other` reads `Held`.", false, &[][..]),
        ("`zones.gate.stateX`Held` reads", false, &[][..]),
        (
            "`gate.state` reads `halted`, `held` or `done",
            true,
            &[("gate.state", "halted"), ("gate.state", "held")][..],
        ),
        (
            "`gate.state` reads `held`",
            true,
            &[("gate.state", "held")][..],
        ),
        (
            "`zones.gate.state` reads `Held`",
            true,
            &[("zones.gate.state", "Held")][..],
        ),
    ] {
        assert_eq!(reads_a_state_field(text), field, "{text:?}");
        assert_eq!(miswritten_gate_states(text), pairs(wrong), "{text:?}");
    }
    for (heading, lacks, place) in [
        ("###", "### Step", "### Step"),
        ("### Read", "### Step", "### Step"),
        ("### Step", "{state_dir}", "### Step"),
        ("### Step\u{e9}", "### Step", "### Step"),
        ("### Step\u{301}", "{state_dir}", "### Step\u{301}"),
        ("### Step\u{b2}", "### Step", "### Step"),
        ("### Step_1", "### Step", "### Step"),
        ("###\tStep", "{state_dir}", "###\tStep"),
        ("###  Step", "{state_dir}", "###  Step"),
        ("### \tStep 1", "{state_dir}", "### \tStep 1"),
    ] {
        let text = format!(
            "| Required access | `{{escalation_owner}}`. |\n\n## Procedure\n\n{heading}\n\n- **Action:** `status.json`\n"
        );
        assert_eq!(
            step_reads_undeclared(&text, ""),
            Ok(vec![lacks]),
            "{heading:?}"
        );
        assert_eq!(not_read_only(&text), found(&[(place, &[])]), "{heading:?}");
    }
}

#[test]
fn each_access_and_escalation_scan_refuses_a_text_that_lacks_the_row_or_parent_it_reads() {
    let refused = |result: Result<&str, String>, named: &str| {
        let refusal = result.expect_err(named);
        assert!(refusal.contains(named), "{refusal:?} names {named}");
    };
    let files = BTreeMap::from([("RB-wave".to_owned(), "p.md".to_owned())]);
    let child = "| Required access | As [RB-wave]; x. |\n";
    refused(
        inherited_access(
            "| Required access | As [RB-gone]; x. |\n",
            &BTreeMap::new(),
            &files,
        ),
        "RB-gone",
    );
    refused(inherited_access(child, &BTreeMap::new(), &files), "p.md");
    let rowless = BTreeMap::from([("p.md".to_owned(), "no row\n".to_owned())]);
    refused(inherited_access(child, &rowless, &files), "p.md");
    refused(
        inherited_access("no row\n", &rowless, &files),
        "Required access",
    );
    assert_eq!(
        inherited_access(
            "| Required access | As [RB-wave2]; x. |\n",
            &rowless,
            &files
        ),
        Ok("")
    );
    assert_eq!(undeclared("## Notes\nnothing here\n"), Ok(Vec::new()));
    let read = undeclared("## Notes\nread `status.json`\n").expect_err("a read needs a row");
    assert!(read.contains("Required access"), "{read:?}");
    assert_eq!(
        step_reads_undeclared("## Notes\nread `status.json`\n", ""),
        Ok(vec!["### Step"])
    );
    for body in ["look.", "`status.json`."] {
        let step = format!("### Step 1: Look\n\n- **Action:** {body}\n");
        let refusal = step_reads_undeclared(&step, "").expect_err(body);
        assert!(refusal.contains("Required access"), "{refusal:?}");
    }
    let escalation = unescalated("| Status | x |\n`{escalation_owner}`\n").expect_err("no row");
    assert!(escalation.contains("Escalation"), "{escalation:?}");
    let reference = format!("[a](README.md#a&#{};)\n", "1".repeat(4301));
    let guide = format!("| Required access | x |\n{reference}");
    let step = format!("| Required access | x |\n### Step 1: Look\n\n{reference}");
    assert_eq!(
        undeclared(&guide).expect_err("4,301 digits"),
        step_reads_undeclared(&step, "").expect_err("4,301 digits")
    );
    assert!(
        !undeclared(&guide)
            .expect_err("4,301 digits")
            .contains("Required access")
    );
}

const README: &str = concat!(
    "# Runbooks\n\n`{before}`\n\n## Parameters\n\n",
    "Every name: `{oncall}`, `{state_dir}` and the `{escalation_*}` contacts.\n\n",
    "## Evidence\n\n`{evidence_store}`\n",
);

#[test]
fn a_parameter_that_the_readme_s_section_lists_by_no_name_and_no_family_is_reported() {
    let lacks = |text: &str| unlisted(README, text).expect("the README holds the section");
    assert_eq!(
        lacks("`{oncall}` reads `{state_dir}/status.json`; `{escalation_owner}`, `{escalation_*}`"),
        Vec::<String>::new()
    );
    assert_eq!(
        lacks("`{oncall}` waits `{bind_wait}`, then `{escalations}` and `{state}`"),
        ["bind_wait", "escalations", "state"]
    );
    assert_eq!(
        lacks("`{before}` and `{evidence_store}`"),
        ["before", "evidence_store"]
    );
    assert_eq!(
        parameters_section(README),
        Ok(
            "## Parameters\n\nEvery name: `{oncall}`, `{state_dir}` and the `{escalation_*}` contacts.\n\n"
        )
    );
    let last = README.replace("## Evidence", "### Evidence");
    assert_eq!(unlisted(&last, "`{evidence_store}`"), Ok(Vec::new()));
    assert_eq!(
        parameters(
            "{a1_b} {A} {1a} {a-b} {} {a b} {a*} {*} ${ctrl} \\u{e9} \\u{5c} $ {d} u{e} {\"pk\":{\"S\":\"x\"}}"
        ),
        BTreeSet::from(["a1_b", "a*", "d", "e"])
    );
    for (readme, count) in [
        (
            "# Runbooks\n\n### Parameters\n\n## Parameters and more\n",
            "0 lines",
        ),
        ("## Parameters\n`{a}`\n## Parameters\n`{b}`\n", "2 lines"),
    ] {
        let refusal = unlisted(readme, "`{a}`").expect_err(readme);
        assert!(refusal.starts_with(count), "{refusal:?}");
    }
}
