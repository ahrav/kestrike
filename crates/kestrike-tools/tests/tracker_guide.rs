//! The tracker's guide keeps the text of its read, and of the step ahead of each create command.
//!
//! `docs/agents/issue-tracker.md` is read ahead of each tracker operation, and its commands are run as they
//! stand. The cases compare two passages with the text held here, and find a section by its heading's line, which is
//! none inside a code block. They read no shell word and start no command: who turns a passage of the guide turns it
//! here as well, on purpose. A wrong read in another section of the guide is not seen.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;

/// The section "Read Operations", whole.
const READ: &str = r#"
## Read Operations

Read a specification or ticket, and then its comments:

`gh issue view -R ahrav/kestrike <number-or-url> --json title,body,labels,state,url`

`gh api --paginate repos/ahrav/kestrike/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: {login: .user.login}, authorAssociation: .author_association, body, createdAt: .created_at, url: .html_url}'`

The second command keeps the comments of all `Bot` accounts, and of accounts
reported as OWNER, MEMBER or COLLABORATOR; this does not verify installation.
A comment of another account is no part of the ticket. Each comment stands under
the names that `gh issue view --json comments` gives it, but the login of a
`Bot` account ends in `[bot]`. The list comes in pages, so a comment that is
deleted during the read can hide another one. Do not read a ticket with `--comments`
and without `--json`: into a pipe, that option prints the comments of every
account without the ticket's title and body, and nothing where the ticket has no
comment.

For the ticket and those comments as one object, whose member `comments` is an
empty list where there is none, run both reads and join them with `jq`, a
program of its own that `gh` does not bring. A read that fails ends the recipe
with its status, and no object is printed:

```bash
TICKET=$(gh issue view -R ahrav/kestrike <number> --json title,body,labels,state,url) &&
  COMMENTS=$(gh api --paginate repos/ahrav/kestrike/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: {login: .user.login}, authorAssociation: .author_association, body, createdAt: .created_at, url: .html_url}') &&
  printf '%s\n' "$TICKET" "$COMMENTS" | jq -s '.[0] + {comments: .[1:]}'
```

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
    let length = guide[from + 1..].find("\n## ");
    let end = length.map_or(guide.len(), |length| from + 1 + length);
    assert_eq!(&guide[from..end], READ);
}

#[test]
fn each_create_section_of_the_tracker_s_guide_opens_with_the_read_that_the_mutation_gate_asks() {
    let guide: String = guide().split("\n```").step_by(2).collect();
    let sections = guide.split("\n## Create").skip(1);
    let sections: Vec<_> = sections
        .filter(|section| !section.starts_with(char::is_alphanumeric))
        .filter_map(|section| section.split_once('\n'))
        .collect();
    assert!(
        sections.len() >= 2,
        "a specification's and a ticket's: {}",
        sections.len()
    );
    for (title, below) in sections {
        assert!(below.starts_with(&GATE[1..]), "Create{title}");
    }
    assert_eq!(guide.matches("\n## Mutation Gate\n").count(), 1);
}
