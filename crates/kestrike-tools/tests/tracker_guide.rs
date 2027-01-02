//! The commands of the tracker's guide do what the sentences beside them say.
//!
//! `docs/agents/issue-tracker.md` is read ahead of each tracker operation, and its commands are run as they
//! stand. A command is a code span, or a line of a fenced block, whose first word is `gh`. The rules read a
//! command by its words, as a shell splits them, and not by its blanks. Each takes the guide's text and
//! returns one line for each place it refuses, so the control applies the same rules to a made guide.
//! No case starts a command.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;

use kestrike_tools::readiness::{Block, blocked, spans};

const GUIDE: &str = "docs/agents/issue-tracker.md";

const READS: &str = "## Read Operations";
const CREATES: [&str; 2] = [
    "## Create A Specification",
    "## Create An Implementation Ticket",
];
const GATE: &str = "## Mutation Gate";
const LINK: &str = "](#mutation-gate)";

/// The one command that lists a ticket's comments, whole: every page of them, and of those the comments of each
/// account of type `Bot` and of each that is reported as owner, member or collaborator.
const COMMENTS: [&str; 6] = [
    "gh",
    "api",
    "--paginate",
    "repos/ahrav/kestrike/issues/<number>/comments",
    "--jq",
    r#".[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: .user.login, created_at, body}"#,
];

fn guide() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(GUIDE);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()))
}

/// A command, with the number of its line and the heading of the section it stands in.
struct Command<'a> {
    line: usize,
    section: &'a str,
    text: &'a str,
    words: Vec<String>,
}

impl Command<'_> {
    fn opens(&self, words: &[&str]) -> bool {
        self.words.len() >= words.len() && self.words.iter().zip(words).all(|(a, b)| a == b)
    }

    fn told(&self) -> String {
        format!("line {}: {}", self.line, self.text)
    }
}

/// The words of `command` as a shell splits them: a quoted text belongs to its word, and an unquoted `#` at the
/// start of a word ends the command. A backslash is read as itself, since no command of the guide holds one.
fn words(command: &str) -> Vec<String> {
    let (mut found, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for read in command.chars() {
        match quote {
            Some(open) if read == open => quote = None,
            Some(_) => word.get_or_insert_default().push(read),
            None if read == '\'' || read == '"' => {
                word.get_or_insert_default();
                quote = Some(read);
            }
            None if read.is_whitespace() => found.extend(word.take()),
            None if read == '#' && word.is_none() => break,
            None => word.get_or_insert_default().push(read),
        }
    }
    found.extend(word);
    found
}

fn headings(text: &str) -> Vec<(usize, &str)> {
    blocked(text)
        .into_iter()
        .filter(|(_, line, block)| block.is_none() && line.starts_with("## "))
        .map(|(index, line, _)| (index + 1, line.trim_end()))
        .collect()
}

fn commands(text: &str) -> Vec<Command<'_>> {
    let headings = headings(text);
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
        let above = headings.iter().rev().find(|(at, _)| *at <= index + 1);
        found.extend(texts.into_iter().map(|text| Command {
            line: index + 1,
            section: above.map_or("", |(_, heading)| heading),
            text: text.trim(),
            words: words(text),
        }));
    }
    found.retain(|command| command.opens(&["gh"]));
    found
}

/// Whether `line` shows a link to the mutation gate, with a text: one in a code span or in a comment is none.
fn linked(line: &str) -> bool {
    let (mut shown, mut from) = (String::new(), 0);
    for span in spans(line) {
        shown.push_str(&line[from..span.start]);
        from = span.end;
    }
    shown.push_str(&line[from..]);
    while let Some(open) = shown.find("<!--") {
        let end = shown[open..]
            .find("-->")
            .map_or(shown.len(), |end| open + end + 3);
        shown.replace_range(open..end, "");
    }
    shown
        .split_once(LINK)
        .is_some_and(|(ahead, _)| ahead.rfind('[').is_some_and(|open| open + 1 < ahead.len()))
}

/// Each read of an issue that does not name `body` behind `--json`, or that filters what it prints, and a guide
/// whose read operations hold no read of an issue. Into a pipe `gh` prints the comments alone for `--comments`.
fn bodiless(text: &str) -> Vec<String> {
    let commands = commands(text);
    let views = commands
        .iter()
        .filter(|command| command.opens(&["gh", "issue", "view"]));
    let whole = |command: &&Command| {
        let fields = command.words.iter().skip_while(|word| *word != "--json");
        let named = fields.skip(1).take(1).flat_map(|fields| fields.split(','));
        let filters = ["--jq", "-q", "--template", "-t"];
        let filtered = command.words.iter().any(|word| {
            let option = word
                .split_once('=')
                .map_or(word.as_str(), |(option, _)| option);
            filters.contains(&option)
        });
        named.into_iter().any(|field| field == "body") && !filtered
    };
    let mut refused: Vec<String> = views
        .clone()
        .filter(|command| !whole(command))
        .map(Command::told)
        .collect();
    if !views.clone().any(|command| command.section == READS) {
        refused.push(format!("{READS}: no command reads a ticket"));
    }
    refused
}

/// Each command that prints an issue's comments and is not [`COMMENTS`], and a guide whose read operations lack
/// that one. `gh issue view` prints no account type, so it is refused wherever it asks for comments.
fn unfiltered(text: &str) -> Vec<String> {
    let commands = commands(text);
    let asks = |command: &&Command| {
        let viewed = command.opens(&["gh", "issue", "view"])
            && (command.words.iter()).any(|word| {
                word == "--comments"
                    || word == "-c"
                    || word.split(',').any(|field| field == "comments")
            });
        let listed = command.opens(&["gh", "api"])
            && command.words.iter().any(|word| word.ends_with("/comments"));
        viewed || listed
    };
    let counted = |command: &&Command| command.words == COMMENTS;
    let mut refused: Vec<String> = commands
        .iter()
        .filter(|command| asks(command) && !counted(command))
        .map(Command::told)
        .collect();
    if !(commands.iter()).any(|command| counted(&command) && command.section == READS) {
        refused.push(format!("{READS}: no command lists a ticket's comments"));
    }
    refused
}

/// Each section whose heading opens with `Create` and that shows no link to the mutation gate ahead of its first
/// create command, each such section with no create command, and each of the headings [`CREATES`] and [`GATE`]
/// that the guide lacks.
fn ungated(text: &str) -> Vec<String> {
    let (headings, commands) = (headings(text), commands(text));
    let mut refused = Vec::new();
    for named in CREATES.iter().chain([&GATE]) {
        if !headings.iter().any(|(_, heading)| heading == named) {
            refused.push(format!("no heading {named}"));
        }
    }
    for (from, heading) in headings
        .iter()
        .filter(|(_, heading)| heading.starts_with("## Create"))
    {
        let first = commands.iter().find(|command| {
            command.line > *from
                && command.section == *heading
                && command.opens(&["gh", "issue", "create"])
        });
        let gated = first.is_some_and(|first| {
            blocked(text).into_iter().any(|(index, line, block)| {
                block.is_none() && (*from..first.line).contains(&(index + 1)) && linked(line)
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
    assert_eq!(bodiless(&guide()), Vec::<String>::new());
}

#[test]
fn the_tracker_s_guide_lists_an_issue_s_comments_by_the_type_and_the_association_of_their_account()
{
    assert_eq!(unfiltered(&guide()), Vec::<String>::new());
}

#[test]
fn each_create_section_of_the_tracker_s_guide_links_the_mutation_gate_ahead_of_its_create_command()
{
    assert_eq!(ungated(&guide()), Vec::<String>::new());
}

const MADE: &str = r#"# A made guide

## Read Operations

`gh issue view -R o/r <number> --json title,body`, and `gh issue  view -R o/r <number> --json title`.

`gh issue view -R o/r <number> --comments`

`gh issue view -R o/r <number> --json body,comments`

`gh issue view -R o/r <number> --json title,body --jq .title`

`gh api --paginate repos/ahrav/kestrike/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: .user.login, created_at, body}'`

`gh api repos/ahrav/kestrike/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: .user.login, created_at, body}'`

`gh api --paginate repos/ahrav/kestrike/issues/<number>/comments --jq '.[] | select(.user.type == "Bot" and (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: .user.login, created_at, body}'`

`gh api --paginate repos/ahrav/kestrike/pulls/<number>/comments --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: .user.login, created_at, body}'`

```sh
gh api --paginate repos/ahrav/kestrike/issues/<number>/comments # --jq '.[] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR"))) | {author: .user.login, created_at, body}'
```

## Create A Specification

The [gate](#mutation-gate) comes first.

`gh issue create -R o/r`

## Create An Implementation Ticket

`gh issue create -R o/r`

The [gate](#mutation-gate) comes first.

## Create With A Hidden Link

<!-- The [gate](#mutation-gate) comes first. --> And `[gate](#mutation-gate)` is a word, as [](#mutation-gate) is none.

`gh issue create -R o/r`

## Create With No Command

The [gate](#mutation-gate) comes first.

## Mutation Gate
"#;

#[test]
fn a_made_guide_is_refused_at_each_wrong_place_alone() {
    let lines = |refused: Vec<String>| -> Vec<String> {
        let named = |line: &String| line.split(": ").next().map(str::to_owned);
        refused.iter().filter_map(named).collect()
    };
    assert_eq!(
        bodiless(MADE),
        [
            "line 5: gh issue  view -R o/r <number> --json title",
            "line 7: gh issue view -R o/r <number> --comments",
            "line 11: gh issue view -R o/r <number> --json title,body --jq .title",
        ]
    );
    assert_eq!(
        lines(unfiltered(MADE)),
        [
            "line 7", "line 9", "line 15", "line 17", "line 19", "line 22"
        ]
    );
    assert_eq!(
        ungated(MADE),
        [
            "line 31: ## Create An Implementation Ticket",
            "line 37: ## Create With A Hidden Link",
            "line 43: ## Create With No Command",
        ]
    );
    let moved = MADE.replace("## Read Operations", "## Failure Recovery");
    assert!(bodiless(&moved).contains(&format!("{READS}: no command reads a ticket")));
    assert!(unfiltered(&moved).contains(&format!("{READS}: no command lists a ticket's comments")));
    for named in CREATES.iter().chain([&GATE]) {
        let other = MADE.replace(named, "## Another");
        assert!(
            ungated(&other).contains(&format!("no heading {named}")),
            "{named}"
        );
    }
}
