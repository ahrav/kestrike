//! These tests hold [`unescalated`] and [`not_read_only`] to synthetic guide texts, and the matchers
//! of [`unprofiled`], [`miswritten_gate_states`] and [`step_reads_undeclared`] to one text for each
//! of their branches.

use super::scans::{
    miswritten_gate_states, not_read_only, owned, pairs, step_reads_undeclared, unescalated,
    unprofiled,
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
    for (text, wrong) in [
        (
            "`gate.state` reads `halted`, `held` or `done",
            &[("gate.state", "halted"), ("gate.state", "held")][..],
        ),
        ("`gate.state` reads `held`", &[("gate.state", "held")][..]),
        (
            "`zones.gate.state` reads `Held`",
            &[("zones.gate.state", "Held")][..],
        ),
    ] {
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
