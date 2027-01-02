//! The commands of the tracker's guide do what the sentences beside them say.
//!
//! `docs/agents/issue-tracker.md` is read ahead of each tracker operation, and its commands are run as they
//! stand. A command is a code span that opens with `gh`, or a line of a fenced block that does. Each rule
//! takes the guide's text and returns one line for each place it refuses, so the control applies the same
//! rules to a made guide.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;

use kestrike_tools::readiness::{Block, blocked, spans};

const GUIDE: &str = "docs/agents/issue-tracker.md";

const VIEW: &str = "gh issue view ";
const CREATE: &str = "gh issue create ";
const GATE: &str = "](#mutation-gate)";

/// The filter that keeps the comments of installed apps and of the repository's own accounts.
const COUNTED: &str = r#"select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR")))"#;

fn guide() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(GUIDE);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()))
}

/// The commands of `text` with the number of each one's line, in order.
fn commands(text: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    for (index, line, block) in blocked(text) {
        let texts: Vec<&str> = match block {
            None => spans(line)
                .into_iter()
                .map(|span| line[span].trim_matches('`'))
                .collect(),
            Some(Block::Fence) => vec![line],
            Some(Block::Comment) => Vec::new(),
        };
        let named = texts.into_iter().map(str::trim);
        found.extend(
            named
                .filter(|text| text.starts_with("gh "))
                .map(|text| (index + 1, text)),
        );
    }
    found
}

/// The fields that `command` asks for behind `--json`, none where it has no such option.
fn fields(command: &str) -> Vec<&str> {
    let mut words = command.split_whitespace();
    match words.find(|word| *word == "--json") {
        Some(_) => words.next().unwrap_or_default().split(',').collect(),
        None => Vec::new(),
    }
}

/// Each read of an issue that does not name `body` behind `--json`. Into a pipe `gh` prints the comments alone
/// for `--comments`, so the guide asks for what it reads by the name of the field.
fn bodiless(text: &str) -> Vec<String> {
    commands(text)
        .into_iter()
        .filter(|(_, command)| command.starts_with(VIEW) && !fields(command).contains(&"body"))
        .map(|(line, command)| format!("line {line}: {command}"))
        .collect()
}

fn lists_comments(command: &str) -> bool {
    command.starts_with("gh api ")
        && command
            .split_whitespace()
            .any(|word| word.starts_with("repos/") && word.ends_with("/comments"))
}

/// Each command that prints an issue's comments without the filter [`COUNTED`]. `gh issue view` prints no account
/// type, so it is refused wherever it asks for comments.
fn unfiltered(text: &str) -> Vec<String> {
    commands(text)
        .into_iter()
        .filter(|(_, command)| {
            let viewed = command.starts_with(VIEW)
                && (command.contains(" --comments") || fields(command).contains(&"comments"));
            viewed || lists_comments(command) && !command.contains(COUNTED)
        })
        .map(|(line, command)| format!("line {line}: {command}"))
        .collect()
}

/// Each section whose heading opens with `Create` and that links the mutation gate nowhere ahead of its first
/// create command, and each such section with no create command.
fn ungated(text: &str) -> Vec<String> {
    let lines: Vec<(usize, &str, Option<Block>)> = blocked(text);
    let created: Vec<usize> = commands(text)
        .into_iter()
        .filter(|(_, command)| command.starts_with(CREATE))
        .map(|(line, _)| line)
        .collect();
    let headings: Vec<(usize, &str)> = lines
        .iter()
        .filter(|(_, line, block)| block.is_none() && line.starts_with("## "))
        .map(|&(index, line, _)| (index + 1, line))
        .collect();
    let mut refused = Vec::new();
    for (place, &(from, heading)) in headings.iter().enumerate() {
        if !heading.starts_with("## Create") {
            continue;
        }
        let end = headings
            .get(place + 1)
            .map_or(lines.len() + 1, |next| next.0);
        let first = created.iter().find(|line| (from..end).contains(line));
        let gated = first.is_some_and(|first| {
            lines.iter().any(|(index, line, _)| {
                (from..*first).contains(&(index + 1)) && line.contains(GATE)
            })
        });
        if !gated {
            refused.push(format!("line {from}: {heading}"));
        }
    }
    refused
}

#[test]
fn each_read_of_an_issue_in_the_tracker_s_guide_prints_its_body() {
    let text = guide();
    assert!(
        commands(&text)
            .iter()
            .any(|(_, command)| command.starts_with(VIEW)),
        "{GUIDE} gives a command that reads an issue"
    );
    assert_eq!(bodiless(&text), Vec::<String>::new());
}

#[test]
fn the_tracker_s_guide_lists_an_issue_s_comments_by_the_type_and_the_association_of_their_account()
{
    let text = guide();
    assert_eq!(unfiltered(&text), Vec::<String>::new());
    assert!(
        commands(&text)
            .iter()
            .any(|(_, command)| lists_comments(command)),
        "{GUIDE} gives a command that lists an issue's comments"
    );
}

#[test]
fn each_create_section_of_the_tracker_s_guide_links_the_mutation_gate_ahead_of_its_create_command()
{
    let text = guide();
    assert!(
        text.contains("\n## Create"),
        "{GUIDE} holds a section that creates"
    );
    assert_eq!(ungated(&text), Vec::<String>::new());
}

const MADE: &str = r#"# A made guide

## Read

`gh issue view -R o/r <number> --json title,body`, and `gh issue view -R o/r <number> --json title`.

`gh issue view -R o/r <number> --comments`

`gh issue view -R o/r <number> --json body,comments --jq '.comments |= map(.authorAssociation)'`

`gh api --paginate repos/o/r/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | .body'`

`gh api repos/o/r/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" and (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | .body'`

```sh
gh api repos/o/r/issues/<number>/comments
```

## Create With The Gate

The [gate](#mutation-gate) comes first.

`gh issue create -R o/r`

## Create With The Gate Behind

`gh issue create -R o/r`

The [gate](#mutation-gate) comes first.

## Create With No Command

The [gate](#mutation-gate) comes first.
"#;

#[test]
fn a_made_guide_is_refused_at_each_wrong_place_alone() {
    assert_eq!(
        bodiless(MADE),
        [
            "line 5: gh issue view -R o/r <number> --json title",
            "line 7: gh issue view -R o/r <number> --comments",
        ]
    );
    assert_eq!(
        unfiltered(MADE),
        [
            "line 7: gh issue view -R o/r <number> --comments",
            "line 9: gh issue view -R o/r <number> --json body,comments --jq '.comments |= map(.authorAssociation)'",
            "line 13: gh api repos/o/r/issues/<number>/comments --jq '.[] | select(.user.type == \"Bot\" and (.author_association | IN(\"OWNER\", \"MEMBER\", \"COLLABORATOR\"))) | .body'",
            "line 16: gh api repos/o/r/issues/<number>/comments",
        ]
    );
    assert_eq!(
        ungated(MADE),
        [
            "line 25: ## Create With The Gate Behind",
            "line 31: ## Create With No Command",
        ]
    );
}
