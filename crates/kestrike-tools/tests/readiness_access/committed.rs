//! Cases that hold every committed runbook and guide to the rules of [`scans`](super::scans), with
//! the texts written for the profile, gate-state, step-access and guide-access rules.
//!
//! The tree is the checkout two directories above this crate. The profile case reads every file
//! directly in the runbook directory whose name ends in `.md`, and the parameter case reads the
//! same files. "Every indexed runbook" is the sorted set of files the runbook index names, which
//! the gate-state, step-access, escalation and header cases read, and "the guides" are the files of
//! its entries of kind `investigation`, which the guide-access case reads. The escalation case reads
//! procedures beside guides, since each runbook's Escalation row says where to go when a step
//! deviates.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use kestrike_tools::readiness as rd;
use kestrike_tools::temp_dir::make_temp_dir;

use super::scans::{
    GATE_STATES, HEADER_ROW, NAMED_ID, NO_STATUS_READ, SEALED_ONLY, array, commands, committed,
    document, entries, escalation_parameters, field, guides, indexed_files, indexed_runbooks,
    inherited_access, markdown_files, member, miswritten_gate_states, not_read_only, owned, pairs,
    parameters, parameters_section, reads_a_state_field, root, step_reads_undeclared, string,
    text_at, undeclared, unescalated, unlisted, unprofiled,
};

const ALARMS: &str = "crates/kestrike/src/failover/report/alarms.json";
const STATUS_CONTRACT: &str = "crates/kestrike/src/failover/report/status_contract.json";

fn index() -> String {
    format!("{}index.json", rd::RUNBOOKS)
}

#[test]
fn a_committed_runbook_passes_its_read_profile_first_to_every_aws_command() {
    let texts: BTreeMap<PathBuf, String> = markdown_files(&root().join(rd::RUNBOOKS))
        .into_iter()
        .map(|path| {
            let name = path.file_name().expect("a listed entry has a name");
            (Path::new(rd::RUNBOOKS).join(name), text_at(&path))
        })
        .collect();
    let orphans = Path::new(rd::RUNBOOKS).join("RB-orphan-cleanup.md");
    let orphans = texts
        .get(&orphans)
        .unwrap_or_else(|| panic!("{orphans:?} is read"));
    assert!(
        !commands(orphans).is_empty(),
        "RB-orphan-cleanup.md shows no aws command"
    );
    let found: BTreeMap<&Path, Vec<String>> = texts
        .iter()
        .map(|(name, text)| (name.as_path(), unprofiled(text)))
        .filter(|(_, found)| !found.is_empty())
        .collect();
    assert_eq!(found, BTreeMap::new());
    for (text, found) in PROFILED {
        assert_eq!(unprofiled(text), *found, "{text:?}");
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `markdown_files` compares the bytes of each name with `.md`, so a name outside UTF-8 that ends
/// in `.md` is listed and read.
#[test]
fn the_runbook_listing_takes_each_name_that_ends_in_md_whatever_its_bytes() {
    let parent = crate::scratch_support::scratch_root();
    let scratch = Scratch(
        make_temp_dir("kestrike-tools-readiness-access-", parent)
            .expect("the scratch directory is made"),
    );
    fs::set_permissions(&scratch.0, Permissions::from_mode(0o700))
        .expect("the scratch directory takes mode 0700");
    let command = b"`aws ec2 describe-volumes`\n";
    for name in [
        &b"README.md"[..],
        b".hidden.md",
        b"index.json",
        b"notes.mdx",
        b"\xff.txt",
        b"\xff.md",
        b"\x80.md",
        "\u{e9}.md".as_bytes(),
    ] {
        let path = scratch.0.join(OsStr::from_bytes(name));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut file| {
                file.set_permissions(Permissions::from_mode(0o600))?;
                file.write_all(command)
            })
            .unwrap_or_else(|error| panic!("{path:?}: {error}"));
    }
    let found: Vec<(Vec<u8>, Vec<String>)> = markdown_files(&scratch.0)
        .iter()
        .map(|path| {
            let name = path.file_name().expect("a listed entry has a name");
            (name.as_bytes().to_vec(), unprofiled(&text_at(path)))
        })
        .collect();
    let expected = |name: &[u8]| (name.to_vec(), owned(&["aws ec2 describe-volumes"]));
    assert_eq!(
        found,
        [
            expected(b".hidden.md"),
            expected(b"README.md"),
            expected("\u{e9}.md".as_bytes()),
            expected(b"\x80.md"),
            expected(b"\xff.md"),
        ]
    );
}

const PROFILED: &[(&str, &[&str])] = &[
    (
        concat!(
            "(`crates/kestrike-aws/src/ec2/pages.rs`): `aws ec2 describe-volumes ",
            "--profile {ec2_read_profile} --region {region}`\n```\naws dynamodb ",
            "scan \\\n  --profile {store_read_profile} \\\n  --table-name ",
            "{store_table}\n```\n",
        ),
        &[],
    ),
    (
        "`aws  ec2\tdescribe-volumes  --profile\t{ec2_read_profile}`",
        &[],
    ),
    (
        "run `aws ec2 describe-volumes` first",
        &["aws ec2 describe-volumes"],
    ),
    ("`aws\tec2 describe-volumes`", &["aws ec2 describe-volumes"]),
    (
        "`aws --region {region} ec2 describe-volumes --profile {ec2_read_profile}`",
        &["aws --region {region} ec2 describe-volumes --profile {ec2_read_profile}"],
    ),
    (
        "`aws ec2 describe-volumes --profile={ec2_read_profile}`",
        &["aws ec2 describe-volumes --profile={ec2_read_profile}"],
    ),
    (
        "`aws ec2 describe-volumes -r x`",
        &["aws ec2 describe-volumes -r x"],
    ),
    (
        "aws ec2 describe-volumes \\\n  --region {region} --profile {ec2_read_profile}\n",
        &["aws ec2 describe-volumes --region {region} --profile {ec2_read_profile}"],
    ),
    (
        "`aws ec2 describe-instance-status --include-all-instances`",
        &["aws ec2 describe-instance-status --include-all-instances"],
    ),
    (
        "`aws sts get-caller-identity`",
        &["aws sts get-caller-identity"],
    ),
    (
        "`aws ec2 --no-verify-ssl --profile {ec2_read_profile} describe-volumes`",
        &["aws ec2 --no-verify-ssl --profile {ec2_read_profile} describe-volumes"],
    ),
    (
        "`aws dynamodb scan --profile {ec2_read_profile} --table-name {store_table}`",
        &["aws dynamodb scan --profile {ec2_read_profile} --table-name {store_table}"],
    ),
    (
        concat!(
            "`aws ec2 describe-instance-status --include-all-instances --profile ",
            "{ec2_read_profile}`",
        ),
        &[concat!(
            "aws ec2 describe-instance-status --include-all-instances --profile ",
            "{ec2_read_profile}",
        )],
    ),
    (
        "`aws ec2 describe-volumes --profile {ec2_read_profile} && aws dynamodb scan`",
        &["aws dynamodb scan"],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} --region ",
            "{region} && aws dynamodb scan --profile {store_read_profile} ",
            "--table-name {store_table}`",
        ),
        &[],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} | aws ",
            "dynamodb scan --profile {ec2_read_profile}`",
        ),
        &["aws dynamodb scan --profile {ec2_read_profile}"],
    ),
    (
        "`aws ec2 describe-volumes && aws dynamodb scan --profile {store_read_profile}`",
        &["aws ec2 describe-volumes &&"],
    ),
    (
        "`aws ec2 describe-volumes --profile {ec2_read_profile}; aws dynamodb scan`",
        &[
            "aws ec2 describe-volumes --profile {ec2_read_profile};",
            "aws dynamodb scan",
        ],
    ),
    (
        "aws ec2 describe-volumes --profile {ec2_read_profile} && \\\n  aws dynamodb scan\n",
        &["aws dynamodb scan"],
    ),
    (
        "```\naws\nec2 describe-volumes --profile {ec2_read_profile}\n```\n",
        &["aws"],
    ),
    (
        "aws \t\ndynamodb scan --profile {store_read_profile}\n",
        &["aws"],
    ),
    (
        "aws ec2 describe-volumes --profile {ec2_read_profile} && aws",
        &["aws"],
    ),
    ("the `aws` tool takes `--profile {ec2_read_profile}`", &[]),
    (
        "`aws dynamodb scan; --profile {store_read_profile}`",
        &["aws dynamodb scan; --profile {store_read_profile}"],
    ),
    (
        "`aws ec2 describe-volumes& --profile {ec2_read_profile}`",
        &["aws ec2 describe-volumes& --profile {ec2_read_profile}"],
    ),
    (
        "`aws ec2 describe-volumes| --profile {ec2_read_profile}`",
        &["aws ec2 describe-volumes| --profile {ec2_read_profile}"],
    ),
    (
        "`aws ec2 describe-volumes) --profile {ec2_read_profile}`",
        &["aws ec2 describe-volumes) --profile {ec2_read_profile}"],
    ),
    (
        "`aws ec2 Describe-Volumes --profile {ec2_read_profile}`",
        &["aws ec2 Describe-Volumes --profile {ec2_read_profile}"],
    ),
    (
        "`aws ec2 describe-ipv6-pools --profile {ec2_read_profile}`",
        &[],
    ),
    (
        "```\naw\\\ns ec2 describe-volumes\n```\n",
        &["aws ec2 describe-volumes"],
    ),
    (
        "aws ec2 describe-volumes\\\n--profile {ec2_read_profile}\n",
        &["aws ec2 describe-volumes--profile {ec2_read_profile}"],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} --filters ",
            "'Name=tag:team,Values=aws platform'`",
        ),
        &[],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} | jq ",
            "'.x | select(.y == \"aws z\")'`",
        ),
        &["aws z\")'"],
    ),
    (
        "`aws ec2 describe-volumes --profile {ec2_read_profile} # then aws dynamodb scan`",
        &["aws dynamodb scan"],
    ),
    (
        "`aws ec2 describe-images --profile {ec2_read_profile} --owners aws`",
        &[],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} > out.json ",
            "2>&1 && aws dynamodb scan`",
        ),
        &["aws dynamodb scan"],
    ),
    (
        "`sudo aws ec2 describe-volumes`",
        &["aws ec2 describe-volumes"],
    ),
    (
        "`aws ec2 describe-volumes --profile {ec2_read_profile} --filters Name=a,Values=it's`",
        &[],
    ),
    (
        concat!(
            "`aws dynamodb scan --profile {store_read_profile} --segment ",
            "0#1 && aws ec2 describe-volumes`",
        ),
        &["aws ec2 describe-volumes"],
    ),
    (
        "`aws ec2 describe-volumes --profile {ec2_read_profile} --filters '' aws`",
        &[],
    ),
    (
        "`aws ec2 describe_volumes --profile {ec2_read_profile}`",
        &["aws ec2 describe_volumes --profile {ec2_read_profile}"],
    ),
    (
        "`aws ec2 describe-volumes --profile {ec2_read_profile} && sudo aws dynamodb scan`",
        &["aws dynamodb scan"],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} --volume-ids ",
            "$(aws dynamodb scan)`",
        ),
        &["aws dynamodb scan)"],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} --volume-ids ",
            "\"$(aws dynamodb scan --table-name {store_table})\"`",
        ),
        &["aws dynamodb scan --table-name {store_table})\""],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile}; sh -c ",
            "'aws dynamodb scan --table-name {store_table}'`",
        ),
        &[
            "aws ec2 describe-volumes --profile {ec2_read_profile}; sh -c '",
            "aws dynamodb scan --table-name {store_table}'",
        ],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} | ssh ",
            "{host} 'aws dynamodb scan'`",
        ),
        &["aws dynamodb scan'"],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} && eval ",
            "\"aws dynamodb scan\"`",
        ),
        &["aws dynamodb scan\""],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} && /usr/local/bin/aws ",
            "dynamodb scan`",
        ),
        &["aws dynamodb scan"],
    ),
    (
        "`ids=\"$(aws dynamodb scan --table-name {store_table})\"`",
        &["aws dynamodb scan --table-name {store_table})\""],
    ),
    (
        "`ids=\"$(aws ec2 describe-volumes --profile {ec2_read_profile} --region {region})\"`",
        &[],
    ),
    (
        concat!(
            "`sh -c 'aws dynamodb scan --profile {store_read_profile} --table-name ",
            "{store_table}'`",
        ),
        &[],
    ),
    (
        "`echo 'aws ec2 describe-volumes'`",
        &["aws ec2 describe-volumes'"],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} --filters ",
            "Name=owner-alias,Values=self,aws other`",
        ),
        &[],
    ),
    (
        concat!(
            "`aws ec2 describe-images --profile {ec2_read_profile} --owner-alias=aws ",
            "--region {region}`",
        ),
        &[],
    ),
    (
        concat!(
            "`aws ec2 describe-volumes --profile {ec2_read_profile} --filters ",
            "'Name=description,Values=x' --note 'aws platform team'`",
        ),
        &["aws platform team'"],
    ),
    (
        "`aws ec2 describe-volumes --profile {ec2_read_profile} && 'aws' dynamodb scan`",
        &[],
    ),
    (
        "`aws ec2 describe-volumes --filters Name=owner-alias,Values=aws self`",
        &["aws ec2 describe-volumes --filters Name=owner-alias,Values=aws self"],
    ),
];

#[test]
fn a_committed_runbook_writes_a_gate_state_in_the_form_of_the_field_it_reads() {
    let contract = document(STATUS_CONTRACT);
    let holder = format!("{STATUS_CONTRACT}: labels.\"gate.state\"");
    let labels = member(
        member(&contract, "labels", STATUS_CONTRACT),
        "gate.state",
        &holder,
    );
    let mut labels: Vec<&str> = array(labels, &holder)
        .iter()
        .map(|label| string(label, &holder))
        .collect();
    labels.sort_unstable();
    let mut states: Vec<String> = GATE_STATES
        .iter()
        .map(|name| name.to_lowercase())
        .chain(owned(SEALED_ONLY))
        .collect();
    states.sort_unstable();
    assert_eq!(labels, states, "{STATUS_CONTRACT}: labels.\"gate.state\"");
    let texts = indexed_runbooks(&indexed_files());
    let wave = format!("{}RB-wave.md", rd::RUNBOOKS);
    let handoff = format!("{}RB-handoff.md", rd::RUNBOOKS);
    for name in [&wave, &handoff] {
        assert!(texts.contains_key(name), "{name} is no indexed runbook");
    }
    assert!(
        reads_a_state_field(&texts[&wave]),
        "{wave} shows no `gate.state` field"
    );
    let wrong: BTreeMap<String, Vec<(String, String)>> = texts
        .into_iter()
        .map(|(name, text)| (name, miswritten_gate_states(&text)))
        .filter(|(_, wrong)| !wrong.is_empty())
        .collect();
    assert_eq!(wrong, BTreeMap::new());
    for (text, wrong) in GATE_TEXTS {
        assert_eq!(miswritten_gate_states(text), pairs(wrong), "{text:?}");
    }
}

const GATE_TEXTS: &[(&str, &[(&str, &str)])] = &[
    ("`gate.state` reads `halted`.", &[("gate.state", "halted")]),
    (
        "`gate.state` reads `Halted`, `held` or\n  `done` with no admission.",
        &[("gate.state", "held"), ("gate.state", "done")],
    ),
    (
        concat!(
            "`gate.state` moves to `admitting`, then `verifying`; the first ",
            "admission is the canary.",
        ),
        &[("gate.state", "admitting"), ("gate.state", "verifying")],
    ),
    (
        "`gate.state` `Idle` and `idle`, or `Done`.",
        &[("gate.state", "idle")],
    ),
    (
        "`gate.state` reads `Halted`, or `held`, and `done`.",
        &[("gate.state", "held"), ("gate.state", "done")],
    ),
    (
        "`zones.gate.state` reads `Halted`.",
        &[("zones.gate.state", "Halted")],
    ),
    (
        "`zones.gate.state` reads `halted` and `gate.state` reads `Halted`.",
        &[],
    ),
    (
        "`zones.gate.state` reads `halted` and `gate.state` reads `halted`.",
        &[("gate.state", "halted")],
    ),
    (
        "`gate.state` reads `Held`, `Halted` or `zones.gate.state` reads `Done`.",
        &[("zones.gate.state", "Done")],
    ),
    (
        "`gate.state` and `zones.gate.state` read `Halted`.",
        &[("zones.gate.state", "Halted")],
    ),
    (
        concat!(
            "`gate.state` `Idle` or `Done`, read from `status.json`; the ",
            "entry reads `entries.hold` `held`.",
        ),
        &[],
    ),
    (
        "`gate.state` reads one of five states. `admitting`: the tick admitted a restart.",
        &[],
    ),
    (
        "`gate.state` in `status.json` reads `halted`.",
        &[("gate.state", "halted")],
    ),
    (
        "`gate.state`, which `status.json` prints, reads `Halted`, `held` or `done`.",
        &[("gate.state", "held"), ("gate.state", "done")],
    ),
    (
        "`gate.state` of `{state_dir}/status.json` moves to `admitting`.",
        &[("gate.state", "admitting")],
    ),
    ("`gate.state` in `status.json` reads `Halted`.", &[]),
    (
        "`gate.state` and `gate.reason` of `status.json` read `halted` and `wave-halted`.",
        &[],
    ),
    (
        "`gate.state` stands in `status.json`. The sealed status reads `halted`.",
        &[],
    ),
    ("`gate.state` reads `HALTED`.", &[("gate.state", "HALTED")]),
    (
        "`zones.gate.state` reads `HALTED`, `halted` or `hEld`.",
        &[("zones.gate.state", "HALTED"), ("zones.gate.state", "hEld")],
    ),
    (
        "`gate.state` reads `Halted`, `HELD` or `done`.",
        &[("gate.state", "HELD"), ("gate.state", "done")],
    ),
    ("`gate.state` reads `HALTING` with `Wave-Halted`.", &[]),
    (
        concat!(
            "`gate.state` ([reading the status](README.md#reading-the-reconciler-status)) ",
            "reads `halted`.",
        ),
        &[("gate.state", "halted")],
    ),
    (
        concat!(
            "`zones.gate.state`, read as [the README](../failover/README.md#status) ",
            "says, is `Held` or `done`.",
        ),
        &[("zones.gate.state", "Held")],
    ),
    (
        concat!(
            "`gate.state` is read as [the README](README.md) says. The sealed ",
            "status reads `halted`.",
        ),
        &[],
    ),
    (
        "``gate.state`` reads ``halted``.",
        &[("gate.state", "halted")],
    ),
    (
        "`` zones.gate.state `` reads ``` Held ``` or `done`.",
        &[("zones.gate.state", "Held")],
    ),
    (
        "``gate.state`` reads ``Halted``, then `` `halted` `` in a sample.",
        &[],
    ),
    (
        "`zones.gate.state` reads `Absent`.",
        &[("zones.gate.state", "Absent")],
    ),
    (
        "`zones.gate.state` reads `absent`, then `Idle`.",
        &[("zones.gate.state", "Idle")],
    ),
    ("`gate.state` reads `absent`.", &[("gate.state", "absent")]),
    (
        "`gate.state` reads `Absent` or `halted`.",
        &[("gate.state", "Absent"), ("gate.state", "halted")],
    ),
    (
        "`gate.state` reads `Held`/`halted`.",
        &[("gate.state", "halted")],
    ),
    (
        "`gate.state` reads `Held` (`halted` after a halt) & `done`.",
        &[("gate.state", "halted"), ("gate.state", "done")],
    ),
    (
        "`zones.gate.state` reads `held`; later `Done`.",
        &[("zones.gate.state", "Done")],
    ),
    (
        "`gate.state` reads `Idle`, while the hold reads `held`.",
        &[("gate.state", "held")],
    ),
    (
        "`gate.state` reads `Idle`, while `entries.hold` reads `held`.",
        &[],
    ),
    ("The gate reads `halted` with `progress-unverified`.", &[]),
];
fn runbook(action: &str, access: &str) -> String {
    [
        "| Required access | ",
        access,
        ". |\n\n## Procedure\n\n### Step 1: Read\n\n- **Action:** ",
        action,
        "\n",
    ]
    .concat()
}

fn read(action: &str) -> String {
    runbook(action, "`{escalation_owner}`")
}

fn head(text: &str) -> String {
    text.split_once("- **Action:**")
        .map_or(text, |(head, _)| head)
        .to_owned()
}

fn labelled() -> Vec<(&'static str, String, &'static [&'static str])> {
    let state = "`{state_dir}`";
    vec![
        (
            "a denied read of the status",
            read(&format!("{NO_STATUS_READ} either")),
            &[],
        ),
        (
            "the denial on two lines",
            read("The shard rows of `status.json` are no such\n  list either"),
            &[],
        ),
        (
            "no step heading",
            read("`status.json`").replace("### Step 1: Read", "Read"),
            &["### Step"],
        ),
        (
            "a heading of another word",
            runbook("`status.json`", state).replace("### Step 1", "### Steps"),
            &["### Step"],
        ),
        (
            "a level-four heading",
            runbook("`status.json`", state).replace("### Step", "#### Step"),
            &["### Step"],
        ),
        (
            "a heading inside a line",
            runbook("`status.json`", state).replace("### Step", "See ### Step"),
            &["### Step"],
        ),
        ("a heading with no body", head(&read("x")), &["### Step"]),
        (
            "a heading that names a read and has no body",
            head(&runbook("x", state)).replace("Read", "Read `status.json`"),
            &["### Step"],
        ),
        (
            "headings with no body",
            head(&read("x")) + "### Step 2: Act\n",
            &["### Step"],
        ),
        (
            "a read in a later step",
            read("x") + "\n### Step 2: Read `status.json`\n\n- **Action:** y\n",
            &["{state_dir}"],
        ),
        (
            "a read in a step's heading",
            read("x").replace("Read", "Read `status.json`"),
            &["{state_dir}"],
        ),
        (
            "an empty step ahead of an appendix",
            head(&read("x")) + "## Appendix\n\nNotes.\n",
            &["### Step"],
        ),
        (
            "a step that holds a level-four heading alone",
            head(&read("x")) + "#### Details\n",
            &["### Step"],
        ),
        (
            "a step whose text stands under a level-four heading",
            head(&read("x")) + "#### Details\n\n- **Action:** `status.json`\n",
            &["{state_dir}"],
        ),
        (
            "an empty step ahead of one with a body",
            head(&read("x")) + "### Step 2: Act\n\n- **Action:** `status.json`\n",
            &["{state_dir}"],
        ),
        (
            "a read in an appendix behind the steps",
            read("x") + "\n## Appendix\n\n`status.json`\n",
            &["{state_dir}"],
        ),
        (
            "a step heading inside a fenced block alone",
            read("x").replace("### Step 1: Read\n", "```\n### Step 1: Read\n") + "```\n",
            &["### Step"],
        ),
        (
            "a step heading inside a block fenced by tildes alone",
            read("x").replace("### Step 1: Read\n", "~~~\n### Step 1: Read\n") + "~~~\n",
            &["### Step"],
        ),
        (
            "a step whose body is one fenced block",
            read("x").replace("- **Action:** x\n", "```\naws ec2 describe-volumes\n```\n"),
            &["### Step"],
        ),
        (
            "a step whose fenced block holds a line that starts with #",
            read("x").replace(
                "- **Action:** x\n",
                "```\n# read the volumes\naws ec2 describe-volumes\n```\n",
            ),
            &["### Step"],
        ),
        (
            "a fenced example ahead of the first step",
            read("x").replace(
                "## Procedure\n",
                "## Procedure\n\n```\n### Step 9: Shown\n`status.json`\n```\n",
            ),
            &[],
        ),
        (
            "a step heading inside a longer fenced block that holds a shorter fence line",
            read("x").replace("### Step 1: Read\n", "````\n```\n### Step 1: Read\n")
                + "```\n````\n",
            &["### Step"],
        ),
        (
            "a step heading inside a comment block",
            read("x").replace("### Step 1: Read\n", "<!--\n### Step 1: Read\n") + "-->\n",
            &["### Step"],
        ),
        (
            "a line continued right behind the word aws",
            read("run\n\n```\naws \\\nec2 describe-volumes --profile {ec2_read_profile}\n```"),
            &["{ec2_read_role}"],
        ),
        (
            "a step that holds a comment on one line alone",
            head(&read("x")) + "<!-- to be written -->\n",
            &["### Step"],
        ),
        (
            "a step that holds a comment block alone",
            head(&read("x")) + "<!--\nto be written\n-->\n",
            &["### Step"],
        ),
        (
            "a step that holds an anchor alone",
            head(&read("x")) + "<a id=\"read\"></a>\n",
            &["### Step"],
        ),
        (
            "a step heading behind three blanks",
            read("`status.json`").replace("### Step 1: Read", "   ### Step 1: Read"),
            &["{state_dir}"],
        ),
        (
            "a step heading behind a quote marker",
            runbook("`status.json`", state).replace("### Step 1: Read", "> ### Step 1: Read"),
            &["### Step"],
        ),
        (
            "a step with a field and a fenced command",
            read("run\n\n```\naws ec2 describe-volumes\n```"),
            &["{ec2_read_role}"],
        ),
        (
            "a read inside a comment block of a step",
            read("x") + "\n<!--\n`status.json`\n-->\n",
            &["{state_dir}"],
        ),
        (
            "a status link behind ./",
            read("[the status](./README.md#reading-the-reconciler-status)"),
            &["{state_dir}"],
        ),
        (
            "a status link in angle brackets",
            read("[the status](<README.md#reading-the-reconciler-status>)"),
            &["{state_dir}"],
        ),
        (
            "a status link with a title",
            read("[the status](README.md#reading-the-reconciler-status \"the status\")"),
            &["{state_dir}"],
        ),
        (
            "a store-record link behind ./",
            read("[a record](./README.md#reading-a-store-record)"),
            &["{store_read_role}"],
        ),
        (
            "a directory-edit link behind ./",
            read("[the edit](./README.md#editing-the-directory-file)"),
            &["{directory_file}", "{directory_lock}"],
        ),
        (
            "a host-report link behind ./",
            read("[a report](./README.md#reading-a-host-report)"),
            &["{report_viewer}"],
        ),
        (
            "a link to another section of the README",
            read("[the rules](./README.md#rules-every-runbook-follows)"),
            &[],
        ),
        (
            "the README named with no section",
            read("see [the README](README.md) and README.md"),
            &[],
        ),
        (
            "a step that holds a link reference definition alone",
            head(&read("x")) + "[note]: https://example.invalid\n",
            &[],
        ),
        (
            "a step that holds a rule alone",
            head(&read("x")) + "---\n",
            &[],
        ),
        (
            "a step that holds an empty list marker alone",
            head(&read("x")) + "-\n",
            &[],
        ),
    ]
}

const ACTIONS: &[(&str, &[&str])] = &[
    ("`aws ec2 describe-volumes`", &["{ec2_read_role}"]),
    (
        "the read under\n  `--profile {ec2_read_profile}`",
        &["{ec2_read_role}"],
    ),
    ("`aws dynamodb scan`", &["{store_read_role}"]),
    (
        "[a record](README.md#reading-a-store-record)",
        &["{store_read_role}"],
    ),
    ("the shard-record\n  read", &["{store_read_role}"]),
    ("read every shard\n  record", &["{store_read_role}"]),
    ("edit `{directory_file}`", &["{directory_file}"]),
    (
        "[the edit](README.md#editing-the-directory-file)",
        &["{directory_file}", "{directory_lock}"],
    ),
    (
        "the operator hold with\n  [RB-zone-hold](RB-zone-hold.md)",
        &["{directory_file}", "{directory_lock}"],
    ),
    ("take `{directory_lock}`", &["{directory_lock}"]),
    ("`status.json`", &["{state_dir}"]),
    (
        "[the status](README.md#reading-the-reconciler-status)",
        &["{state_dir}"],
    ),
    ("the journal under `{state_dir}`", &["{state_dir}"]),
    ("`{origin_rate_source}`", &["{origin_rate_source}"]),
    (
        "[a report](README.md#reading-a-host-report)",
        &["{report_viewer}"],
    ),
];

#[test]
fn a_committed_runbook_declares_the_read_role_of_each_read_its_steps_make() {
    let files = indexed_files();
    let texts = indexed_runbooks(&files);
    let mut missing = BTreeMap::new();
    for (name, text) in &texts {
        let lacks = inherited_access(text, &texts, &files)
            .and_then(|inherited| step_reads_undeclared(text, inherited))
            .unwrap_or_else(|unread| panic!("{name}: {unread}"));
        if !lacks.is_empty() {
            missing.insert(name.as_str(), lacks);
        }
    }
    assert_eq!(missing, BTreeMap::new());
    let files = BTreeMap::from([
        (
            "RB-stop".to_owned(),
            format!("{}routes/RB-stop.md", rd::RUNBOOKS),
        ),
        (
            "RB-wave".to_owned(),
            format!("{}wave/main.md", rd::RUNBOOKS),
        ),
    ]);
    let planted = BTreeMap::from([
        (
            files["RB-stop"].clone(),
            "| Required access | As [RB-wave](../wave/main.md); the stop. |\n".to_owned(),
        ),
        (
            files["RB-wave"].clone(),
            "| Required access | `{state_dir}` of the wave. |\n".to_owned(),
        ),
    ]);
    assert_eq!(
        inherited_access(&planted[&files["RB-stop"]], &planted, &files),
        Ok("| Required access | `{state_dir}` of the wave. |")
    );
    assert_eq!(
        inherited_access(&planted[&files["RB-wave"]], &planted, &files),
        Ok("")
    );
    for (action, roles) in ACTIONS {
        let declared = roles
            .iter()
            .map(|role| format!("`{role}`"))
            .collect::<Vec<_>>();
        for (text, inherited, lacks) in [
            (read(action), String::new(), roles.to_vec()),
            (
                runbook(action, &declared.join("; ")),
                String::new(),
                Vec::new(),
            ),
            (read(action), roles.join("; "), Vec::new()),
        ] {
            assert_eq!(
                step_reads_undeclared(&text, &inherited),
                Ok(lacks),
                "{action:?}"
            );
        }
    }
    for (label, text, lacks) in labelled() {
        assert_eq!(
            step_reads_undeclared(&text, ""),
            Ok(lacks.to_vec()),
            "{label}"
        );
    }
}

#[test]
fn each_committed_guide_declares_the_read_role_of_each_read_its_text_makes() {
    let entries = entries();
    let guides: Vec<(&str, String)> = guides(&entries)
        .map(|file| (file, committed(file)))
        .collect();
    let lacking: BTreeMap<&str, Vec<&str>> = guides
        .iter()
        .map(|(file, text)| {
            let lacks = undeclared(text).unwrap_or_else(|unread| panic!("{file}: {unread}"));
            (*file, lacks)
        })
        .filter(|(_, lacks)| !lacks.is_empty())
        .collect();
    assert_eq!(lacking, BTreeMap::new());
    assert!(
        guides.iter().any(|(_, text)| {
            let ahead = text
                .split_once("### Step")
                .map_or(text.as_str(), |(ahead, _)| ahead);
            ahead.contains("(README.md#reading-a-store-record)")
        }),
        "no guide of {} cites the store-record section ahead of its first step: {:?}",
        index(),
        guides.iter().map(|(file, _)| file).collect::<Vec<_>>()
    );
    let lacks = |text: &str| undeclared(text).unwrap_or_else(|unread| panic!("{text:?}: {unread}"));
    let (store, report, state, ec2) = (
        "{store_read_role}",
        "{report_viewer}",
        "{state_dir}",
        "{ec2_read_role}",
    );
    let table = concat!(
        "| Required access | `{report_viewer}`; `{state_dir}`. |\n| `handoff-due` | ticket | x | ",
        "`entries.roll_due`, the shard record's standby | Observation |\n### Step G1\n",
    );
    assert_eq!(lacks(table), [store]);
    let linked = table.replace(
        "the shard record's standby",
        "[a record](README.md#reading-a-store-record)",
    );
    assert_eq!(lacks(&linked), [store]);
    for spelled in [
        "(./README.md#reading-a-store-record)",
        "(<README.md#reading-a-store-record>)",
        "(README.md#reading-a-store-record \"a record\")",
    ] {
        let respelled = linked.replace("(README.md#reading-a-store-record)", spelled);
        assert_eq!(lacks(&respelled), [store], "{spelled}");
    }
    let declared = table.replace("`{state_dir}`.", "`{state_dir}`; `{store_read_role}`.");
    assert_eq!(lacks(&declared), Vec::<&str>::new());
    let reported = table
        .replace("`{report_viewer}`; ", "")
        .replace("x", "`status.json`")
        .replace(
            "### Step G1",
            "([a report](README.md#reading-a-host-report))",
        );
    assert_eq!(lacks(&reported), [store, report]);
    let wrapped = table.replace("the shard record's standby |", "x |")
        + "It reads the shard record's\nstandby.\n";
    assert_eq!(lacks(&wrapped), [store]);
    for mark in [
        "`status.json`",
        "[the status](README.md#reading-the-reconciler-status)",
        "the journal under `{state_dir}`",
    ] {
        let status = table
            .replace("; `{state_dir}`", "")
            .replace("the shard record's standby", mark);
        assert_eq!(lacks(&status), [state], "{mark}");
        let declared = status.replace("`{report_viewer}`.", "`{report_viewer}`; `{state_dir}`.");
        assert_eq!(lacks(&declared), Vec::<&str>::new(), "{mark}");
    }
    for mark in [
        "`aws ec2 describe-volumes --volume-ids <volume>`",
        "`--profile {ec2_read_profile}`",
    ] {
        let listed = table.replace("the shard record's standby", mark);
        assert_eq!(lacks(&listed), [ec2], "{mark}");
        let declared = listed.replace("`{state_dir}`.", "`{state_dir}`; `{ec2_read_role}`.");
        assert_eq!(lacks(&declared), Vec::<&str>::new(), "{mark}");
    }
}

#[test]
fn each_committed_guide_declares_in_its_escalation_row_each_escalation_parameter_its_text_names() {
    let entries = entries();
    let files: BTreeMap<&str, String> = entries
        .iter()
        .map(|entry| field(entry, "file"))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|file| (file, committed(file)))
        .collect();
    let lacking: BTreeMap<&str, Vec<String>> = files
        .iter()
        .map(|(file, text)| {
            let lacks = unescalated(text).unwrap_or_else(|unread| panic!("{file}: {unread}"));
            (*file, lacks)
        })
        .filter(|(_, lacks)| !lacks.is_empty())
        .collect();
    assert_eq!(lacking, BTreeMap::new());
    assert!(
        files
            .values()
            .any(|text| escalation_parameters(text).len() > 1),
        "no file of {} names two escalation parameters: {:?}",
        index(),
        files.keys().collect::<Vec<_>>()
    );
    let guides: BTreeSet<&str> = guides(&entries).collect();
    assert!(
        guides.len() < files.len(),
        "the files of entries of kind investigation in {} against all its files: {guides:?} against {:?}",
        index(),
        files.keys().collect::<Vec<_>>()
    );
}

/// The test checks `.md` files directly under the runbook directory, including `README.md`. The
/// README's `## Parameters` section must cover every parameter used outside the section. Each
/// entry must match at least one such use; a trailing `*` matches by prefix.
#[test]
fn the_readme_s_parameters_list_every_parameter_the_runbook_directory_uses() {
    let directory = root().join(rd::RUNBOOKS);
    let readme = text_at(&directory.join("README.md"));
    let section =
        parameters_section(&readme).unwrap_or_else(|unread| panic!("README.md: {unread}"));
    let texts: BTreeMap<PathBuf, String> = markdown_files(&directory)
        .into_iter()
        .map(|path| {
            let name = path.file_name().expect("a listed entry has a name");
            (PathBuf::from(name), text_at(&path).replace(section, ""))
        })
        .collect();
    let lacking: BTreeMap<&Path, Vec<String>> = texts
        .iter()
        .map(|(name, text)| {
            let lacks = unlisted(&readme, text).unwrap_or_else(|unread| panic!("{unread}"));
            (name.as_path(), lacks)
        })
        .filter(|(_, lacks)| !lacks.is_empty())
        .collect();
    assert_eq!(lacking, BTreeMap::new());
    let used: BTreeSet<&str> = texts.values().flat_map(|text| parameters(text)).collect();
    for name in [
        "oncall",
        "escalation_owner",
        "bind_wait",
        "wave_hosts",
        "since",
    ] {
        assert!(used.contains(name), "no runbook is read to use {{{name}}}");
    }
    let idle: Vec<&str> = parameters(section)
        .into_iter()
        .filter(|listed| match listed.strip_suffix('*') {
            Some(family) => !used.iter().any(|name| name.starts_with(family)),
            None => !used.contains(listed),
        })
        .collect();
    assert_eq!(idle, Vec::<&str>::new());
}

#[test]
fn each_committed_runbook_header_agrees_with_its_index_entries() {
    let catalog = document(ALARMS);
    let rows = format!("{ALARMS}: \"rows\"");
    let severities: BTreeMap<&str, &str> = array(member(&catalog, "rows", ALARMS), &rows)
        .iter()
        .map(|row| {
            let id = string(member(row, "id", ALARMS), &format!("{ALARMS}: \"id\""));
            let severity = member(row, "severity", ALARMS);
            (
                id,
                string(severity, &format!("{ALARMS}: \"severity\" of {id}")),
            )
        })
        .collect();
    let entries = entries();
    let mut by_file: Vec<(&str, Vec<_>)> = Vec::new();
    for entry in &entries {
        let file = field(entry, "file");
        match by_file.iter_mut().find(|(path, _)| *path == file) {
            Some((_, group)) => group.push(entry),
            None => by_file.push((file, vec![entry])),
        }
    }
    for (path, group) in by_file {
        let text = committed(path);
        let header: BTreeMap<&str, &str> = HEADER_ROW
            .captures_iter(&text)
            .filter_map(|row| Some((row.get(1)?.as_str(), row.get(2)?.as_str())))
            .collect();
        let cell = |name: &str| {
            *header
                .get(name)
                .unwrap_or_else(|| panic!("{path}: the header has no {name} row"))
        };
        let ids = |cell: &str| -> BTreeSet<String> {
            NAMED_ID
                .captures_iter(cell)
                .map(|found| found[1].to_owned())
                .collect()
        };
        let statuses: BTreeSet<&str> = group.iter().map(|entry| field(entry, "status")).collect();
        assert_eq!(
            BTreeSet::from([cell("Status")]),
            statuses,
            "{path}: its Status row against the \"status\" of its entries in {}",
            index()
        );
        let named = ids(cell("Entry points"));
        let alarms: BTreeSet<String> = group
            .iter()
            .flat_map(|entry| {
                let holder = format!("{}index.json: \"alarms\" of {path}", rd::RUNBOOKS);
                let alarms = entry
                    .get("alarms")
                    .unwrap_or_else(|| panic!("{holder}: an entry has none"));
                array(alarms, &holder)
                    .iter()
                    .map(|alarm| string(alarm, &holder).to_owned())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(
            alarms.is_subset(&named),
            "{path}: the \"alarms\" of its entries in {} against its Entry points row: {alarms:?} against {named:?}",
            index()
        );
        let admitted: BTreeSet<String> = ids(cell("Entry conditions"))
            .into_iter()
            .filter(|id| severities.contains_key(id.as_str()))
            .collect();
        if !admitted.is_empty() {
            let paging: BTreeSet<String> = named
                .iter()
                .filter(|id| severities.get(id.as_str()) == Some(&"page"))
                .cloned()
                .collect();
            assert!(
                paging.is_subset(&admitted),
                "{path}: the alarms of its Entry points row whose \"severity\" in {ALARMS} is page against its Entry conditions row: {paging:?} against {admitted:?}"
            );
        }
        if group
            .iter()
            .all(|entry| field(entry, "kind") == "investigation")
        {
            assert_eq!(
                cell("Highest effect and overlays"),
                "READ-ONLY",
                "{path}: its Highest effect and overlays row"
            );
            assert_eq!(
                not_read_only(&text),
                Vec::new(),
                "{path}: the Effect fields of its steps"
            );
        }
    }
}

#[test]
fn an_index_path_with_a_trailing_slash_or_dot_reads_the_file_it_spells() {
    let text = committed(&index());
    for spelled in [format!("{}/", index()), format!("{}/.", index())] {
        assert_eq!(committed(&spelled), text, "{spelled}");
    }
}
