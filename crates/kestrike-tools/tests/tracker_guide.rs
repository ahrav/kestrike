//! The tracker's guide keeps the text of its read, and of the step ahead of each create command.
//!
//! `docs/agents/issue-tracker.md` is read ahead of each tracker operation, and its commands are run as they
//! stand. The cases compare its passages with the text held here. They read no Markdown and no shell word, and
//! they start no command: who turns a passage of the guide turns it here as well, on purpose.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;

/// The section "Read Operations", whole.
const READ: &str = r#"
## Read Operations

Read a specification or ticket, and then its comments:

`gh issue view -R ahrav/kestrike <number-or-url> --json title,body,labels,state,url`

`gh api --paginate repos/ahrav/kestrike/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: .user.login, created_at, body}'`

The second command keeps the comments of all `Bot` accounts, and of accounts
reported as OWNER, MEMBER or COLLABORATOR; this does not verify installation.
A comment of another account is no part of the ticket. Do not read a ticket
with `--comments` and without `--json`: into a pipe, that option prints the
comments of every account without the ticket's title and body, and nothing
where the ticket has no comment.

Find an issue by its work-item marker, including closed issues:

`gh issue list -R ahrav/kestrike --state all --search "in:body $MARKER" --json number,title,url,state,createdAt,body`

GitHub search can lag after creation. An empty result does not prove absence.

Every created body ends with:

`Work item: <spec-or-ticket-slug>-<UUIDv4>`

Generate one UUID per item with `uuidgen --random`, the `uuidgen` of
util-linux: a marker wants a UUID of version 4. Show every marker in the
mutation preview. Before applying a preview, search for each marker and require
zero hits. Never reuse a marker across items or previews; the one exception is
the recreate of step 3 of [Failure Recovery](#failure-recovery), which keeps
its item's marker.
"#;

/// The recovery's read of one number, the other command of the guide that views an issue.
const BY_NUMBER: &str = "`gh issue view -R ahrav/kestrike <number> --json number,body`";

/// What stands directly below the heading of each section that creates.
const GATE: &str = "

The read of the highest number that the [Mutation Gate](#mutation-gate) asks
for comes before the run's first create command.

";

fn guide() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/agents/issue-tracker.md");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()))
}

#[test]
fn the_tracker_s_guide_reads_a_ticket_s_body_and_the_comments_that_count_by_the_text_held_here() {
    let guide = guide();
    let from = guide.find("\n## Read Operations\n").expect("the heading");
    let length = guide[from + 1..].find("\n## ").expect("the next heading");
    assert_eq!(&guide[from..from + 1 + length], READ);
    for command in ["gh issue view", "/comments"] {
        let held = READ.matches(command).count() + BY_NUMBER.matches(command).count();
        assert_eq!(guide.matches(command).count(), held, "{command}");
    }
    assert!(guide.contains(BY_NUMBER), "the recovery's read by number");
}

#[test]
fn each_create_section_of_the_tracker_s_guide_opens_with_the_read_that_the_mutation_gate_asks() {
    let guide = guide();
    for section in ["A Specification", "An Implementation Ticket"] {
        let opening = format!("\n## Create {section}{GATE}");
        assert_eq!(guide.matches(&opening).count(), 1, "{section}");
    }
    assert_eq!(guide.matches("\n## Mutation Gate\n").count(), 1);
}
