//! Each control row changes the committed workflow's text in the places it names and runs one case's
//! check on the result. The check passes on the committed text and panics on the changed text with the
//! row's sentence.

use super::workflow::Workflow;
use super::{
    fenced_reads, generated_diff, isolated_runner, listed_comments, no_nested_quotes, no_shell,
    pinned, posted_summary, rustfmt_alone, token_writes,
};

const MODEL: &str = "            --model claude-opus-5-5\n";
const EFFORT: &str = "            --effort xhigh\n";
const ALLOWED: &str = "            --allowedTools \"Read,Grep,Glob,mcp__github_inline_comment__create_inline_comment\"\n";
const DENIED: &str = "            --disallowedTools \"Bash,Read(./.git/**),Read(//proc/**)\"\n";
const ADD_DIR: &str = "            --add-dir ${{ runner.temp }}/review\n";
const SETTINGS: &str =
    "            --settings '{\"permissions\":{\"blockReadsOutsideWorkingDirectories\":true}}'\n";
const ISSUES: &str = "      issues: read\n";
const BOTS: &str = "          allowed_bots: kestrike-swarm\n";
const TITLE: &str = "          # run: ${{ github.event.pull_request.title }}\n";

/// One changed workflow: each `(from, to)` replaces the one occurrence of `from`, and the check's panic
/// message holds the sentence.
type Row<'a> = (&'a [(&'a str, &'a str)], &'a str);

/// # Panics
///
/// `changed` panics if `from` occurs zero or multiple times in the text produced by the preceding
/// edits.
fn changed(edits: &[(&str, &str)]) -> String {
    let mut text = Workflow::read().text;
    for (from, to) in edits {
        let stands = text.matches(from).count();
        assert_eq!(stands, 1, "{from:?} stands {stands} times");
        text = text.replacen(from, to, 1);
    }
    text
}

/// `refusal` returns `Some(message)` when `Workflow::of` or `check` panics with a `String` or `&str`
/// payload, and `None` for another payload or when `check` returns.
fn refusal(check: fn(&Workflow), text: String) -> Option<String> {
    let refused = std::panic::catch_unwind(|| check(&Workflow::of(text))).err()?;
    let message = refused.downcast_ref::<String>().cloned();
    message.or_else(|| {
        refused
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
    })
}

/// # Panics
///
/// `check` panics on the committed workflow, or a row's changed workflow passes `check` or fails it
/// with a message that lacks the row's sentence.
fn refuses(check: fn(&Workflow), rows: &[Row]) {
    check(&Workflow::read());
    let unheld: Vec<(&Row, Option<String>)> = rows
        .iter()
        .map(|row| (row, refusal(check, changed(row.0))))
        .filter(|(row, message)| !message.as_ref().is_some_and(|said| said.contains(row.1)))
        .collect();
    assert!(unheld.is_empty(), "{unheld:#?}");
}

/// A quote or a backslash inside a list ends or extends the list's word for the action, a dollar sign
/// starts a variable or an expression, and a list outside double quotes ends at its first space.
#[test]
fn a_list_that_is_no_one_double_quoted_word_is_refused() {
    let sentence = "stands in double quotes and holds no double quote, backslash or dollar sign";
    let rows: [Row; 7] = [
        (
            &[("Read(//proc/**)\"", "Read(//proc/**),Write(\"x\")\"")],
            sentence,
        ),
        (&[("Grep,", "Grep(\"x\"),")], sentence),
        (&[("Grep,", "Grep(\\\"x\\\"),")], sentence),
        (
            &[("create_inline_comment\"", "create_inline_comment\\\"")],
            sentence,
        ),
        (
            &[(
                "Read(//proc/**)\"",
                "Read(//proc/**),${{ github.event.pull_request.title }}\"",
            )],
            sentence,
        ),
        (
            &[(
                DENIED,
                "            --disallowedTools 'Bash,Read(./.git/**),Read(//proc/**),' --add-dir '/'\n",
            )],
            sentence,
        ),
        (
            &[(
                DENIED,
                "            --disallowedTools Bash,Read(./.git/**),Read(//proc/**),x --add-dir /\n",
            )],
            sentence,
        ),
    ];
    refuses(no_nested_quotes, &rows);
    let unquoted = "the list of --disallowedTools stands in double quotes";
    refuses(no_shell, &[(rows[5].0, unquoted), (rows[6].0, unquoted)]);
}

/// GitHub reads quoted and comment-suffixed permission levels as their scalar values. It reads a
/// `permissions` flow mapping as scope-to-level pairs, and reads on past a comment line or a blank line
/// inside the mapping.
#[test]
fn a_permission_outside_the_plain_form_is_refused() {
    let form = "is no key, colon, space and plain value at the mapping's indentation";
    let plain =
        "    permissions:\n      contents: read\n      pull-requests: write\n      issues: read\n";
    let rows: [Row; 9] = [
        (&[(ISSUES, "      issues: \"write\"\n")], form),
        (&[(ISSUES, "      issues: 'write'\n")], form),
        (
            &[(ISSUES, "      issues: read\n      actions: write # note\n")],
            form,
        ),
        (&[(ISSUES, "      issues:\n")], form),
        (
            &[(ISSUES, "      issues: read\n# note\n      actions: write\n")],
            form,
        ),
        (
            &[(ISSUES, "      issues: read\n\n      actions: write\n")],
            form,
        ),
        (
            &[(
                plain,
                "    permissions: {contents: read, pull-requests: write, issues: write}\n",
            )],
            "0 lines are \"    permissions:\"",
        ),
        (
            &[(ISSUES, "      issues: read\n      issues: write\n")],
            "names its key a second time",
        ),
        (
            &[(ISSUES, "      issues: admin\n")],
            "grants a level other than `read`, `write` and `none`",
        ),
    ];
    refuses(token_writes, &rows);
}

/// The job's environment admits the key `STABLE` with a bare value or a value in double quotes.
#[test]
fn an_environment_value_in_another_form_is_refused() {
    let form = "is no key, colon, space and plain value at the mapping's indentation";
    let stable = "      STABLE: \"1.99.0\"\n";
    refuses(
        rustfmt_alone,
        &[
            (&[(stable, "      STABLE: '1.99.0'\n")], form),
            (&[(stable, "      STABLE: \"1.99.0\" # pin\n")], form),
            (
                &[(
                    stable,
                    "      STABLE: \"1.99.0\"\n      # note\n      OTHER: x\n",
                )],
                form,
            ),
            (
                &[(
                    stable,
                    "      STABLE: \"1.99.0\"\n      OTHER: ${{ github.sha }}\n",
                )],
                form,
            ),
            (
                &[(
                    stable,
                    "      STABLE: \"1.99.0\"\n      CLAUDE_CODE_SCRIPT_CAPS: x\n",
                )],
                "the job's environment holds `STABLE` alone",
            ),
        ],
    );
}

/// A text search can mistake scalar content for job permissions and miss the job's `issues: write`
/// grant.
#[test]
fn the_permissions_are_read_from_the_job_under_jobs() {
    let copy = "name: |\n  review:\n    permissions:\n      contents: read\n      pull-requests: write\n      \
                issues: read\n";
    let rows: [Row; 1] = [(
        &[
            ("name: claude-code-review\n", copy),
            ("      issues: read\n    #", "      issues: write\n    #"),
        ],
        "the scopes the job's token may write",
    )];
    refuses(token_writes, &rows);
}

/// GitHub takes a quoted key as the name it spells and matches an input's name without regard to case.
#[test]
fn a_quoted_or_recased_non_write_users_input_is_refused() {
    let held = "the action's inputs hold the key `allowed_non_write_users`";
    let key = "starts with no plain key";
    let rows: [Row; 5] = [
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n          \"allowed_non_write_users\": \"*\"\n",
            )],
            held,
        ),
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n          'Allowed_Non_Write_Users' : \"*\"\n",
            )],
            held,
        ),
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n# note\n          \"allowed_non_write_users\": \"*\"\n",
            )],
            held,
        ),
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n          \"allowed\\u005fnon_write_users\": \"*\"\n",
            )],
            key,
        ),
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n          ? allowed_non_write_users\n",
            )],
            key,
        ),
    ];
    refuses(isolated_runner, &rows);
}

/// The action drops a comment line, adds the words of a second `--allowedTools` to the first, and
/// honors an added `--permission-mode bypassPermissions` flag.
#[test]
fn a_block_outside_the_seven_flags_is_refused() {
    let shape = "the arguments pass each flag the cases hold once";
    let comment = "          # --allowedTools \"Read,Grep,Glob,mcp__github_inline_comment__create_inline_comment\"\n          claude_args: |\n";
    let inside = format!("            # {}{ALLOWED}", ALLOWED.trim_start());
    let twice = format!("{ALLOWED}            --allowedTools \"Bash\"\n");
    let alias = format!("{ALLOWED}            --allowed-tools \"Bash\"\n");
    let mode = format!("{SETTINGS}            --permission-mode bypassPermissions\n");
    let rows: [Row; 7] = [
        (
            &[
                ("          claude_args: |\n", comment),
                (
                    "create_inline_comment\"\n            --json",
                    "create_inline_comment,Bash\"\n            --json",
                ),
            ],
            "the rules of --allowedTools",
        ),
        (
            &[(ALLOWED, &inside)],
            "of the arguments is no flag, one space and a value",
        ),
        (&[(ALLOWED, &twice)], shape),
        (&[(ALLOWED, &alias)], shape),
        (&[(SETTINGS, &mode)], shape),
        (&[(MODEL, "")], shape),
        (
            &[(
                "          # File reads",
                "          # claude_args: File reads",
            )],
            "the workflow holds the text `claude_args` 2 times",
        ),
    ];
    refuses(no_shell, &rows);
    let later = format!("{SETTINGS}            --model claude-haiku-4-5\n");
    refuses(pinned, &[(&[(SETTINGS, &later)], shape), rows[4]]);
}

/// The action hands its `settings` input to Claude Code as settings, beside the arguments.
#[test]
fn a_further_input_of_the_action_is_refused() {
    let settings = format!(
        "{BOTS}          settings: '{{\"permissions\":{{\"additionalDirectories\":[\"/\"]}}}}'\n"
    );
    refuses(
        pinned,
        &[(&[(BOTS, &settings)], "the keys of the action's inputs")],
    );
}

/// A substring check accepts widened values that contain the committed value.
#[test]
fn a_widened_value_is_refused() {
    let add_dir = "the whole value of --add-dir";
    let settings = "the whole value of --settings";
    let rows: [Row; 4] = [
        (
            &[(
                ADD_DIR,
                "            --add-dir ${{ runner.temp }}/review/..\n",
            )],
            add_dir,
        ),
        (
            &[(
                ADD_DIR,
                "            --add-dir ${{ runner.temp }}/review /\n",
            )],
            add_dir,
        ),
        (
            &[(
                SETTINGS,
                "            --settings \"{\"permissions\":{\"blockReadsOutsideWorkingDirectories\":true}}\"\n",
            )],
            settings,
        ),
        (
            &[(
                SETTINGS,
                "            --settings '{\"permissions\":{\"blockReadsOutsideWorkingDirectories\":true}}' --add-dir '/'\n",
            )],
            settings,
        ),
    ];
    refuses(fenced_reads, &rows);
    let rows: [Row; 4] = [
        (
            &[(MODEL, "            --model claude-opus-5-5 --add-dir /\n")],
            "the whole value of --model",
        ),
        (
            &[(EFFORT, "            --effort xhigh #\n")],
            "the whole value of --effort",
        ),
        (
            &[(EFFORT, "            --effort xhigh \n")],
            "the whole value of --effort",
        ),
        (
            &[("071210b\n", "071210b0\n")],
            "the first line of the action's step, whole",
        ),
    ];
    refuses(pinned, &rows);
    let schema: Row = (
        &[(
            "\"required\":[\"summary\"]}'",
            "\"required\":[\"summary\"]}' --add-dir '/'",
        )],
        "the whole value of --json-schema",
    );
    refuses(posted_summary, &[schema]);
}

/// A body may hold the text `run:` and a line that starts with `- `.
#[test]
fn an_expression_in_a_body_is_refused_behind_any_line_of_the_body() {
    let held = "the body of the step holds an expression";
    let trusted = "          trusted='[.[][]";
    let run = format!("{TITLE}{trusted}");
    let item = format!(
        "          : <<'EOF'\n          - x\n          ${{{{ github.event.pull_request.title }}}}\n          EOF\n{trusted}"
    );
    let folded = "        run: >\n          set -euo pipefail\n          trusted=";
    refuses(
        listed_comments,
        &[
            (&[(trusted, &run)], held),
            (&[(trusted, &item)], held),
            (
                &[(
                    "        run: |\n          set -euo pipefail\n          trusted=",
                    folded,
                )],
                "0 lines of the step are \"        run: |\"",
            ),
        ],
    );
    let merge_base = "          merge_base=$(gh api";
    let diff = format!("{TITLE}{merge_base}");
    refuses(generated_diff, &[(&[(merge_base, &diff)], held)]);
    let summary = "          jq -er '.summary'";
    let post = format!("{TITLE}{summary}");
    refuses(posted_summary, &[(&[(summary, &post)], held)]);
}

/// `timeout-minutes: 300` starts with the committed line, and a step may carry a timeout of its own.
#[test]
fn a_longer_or_second_timeout_is_refused() {
    let held =
        "one line of the job is `    timeout-minutes: 30`, and the workflow names no other timeout";
    let limit = "    timeout-minutes: 30\n";
    refuses(
        isolated_runner,
        &[
            (&[(limit, "    timeout-minutes: 300\n")], held),
            (&[(limit, "    timeout-minutes: 30 # minutes\n")], held),
            (
                &[(limit, "    timeout-minutes: 30\n    timeout-minutes: 300\n")],
                held,
            ),
            (
                &[(
                    "        id: review\n",
                    "        id: review\n        timeout-minutes: 300\n",
                )],
                held,
            ),
        ],
    );
}

/// Python's line reader cuts a line at U+001C, and YAML and the action read on past it.
#[test]
fn white_space_other_than_spaces_and_line_feeds_is_refused() {
    let held = "white space other than a space and a line feed";
    refuses(
        pinned,
        &[
            (
                &[(EFFORT, "            --effort xhigh\u{1c}--add-dir /\n")],
                held,
            ),
            (&[(EFFORT, "            --effort xhigh\t\n")], held),
            (&[(EFFORT, "            --effort xhigh\u{a0}\n")], held),
        ],
    );
}

/// The step lookup matches the literal `      - name: <name>` line once: a second step of that name, a
/// quoted name and a bare `-` with `name:` on the next line each fail it.
#[test]
fn a_step_is_found_once_at_the_steps_indentation() {
    let name = "      - name: Existing review comments\n";
    refuses(
        listed_comments,
        &[
            (
                &[(
                    name,
                    "      - name: Existing review comments\n        id: one\n      - name: Existing review comments\n",
                )],
                "2 steps of the job start with",
            ),
            (
                &[(name, "      - name: \"Existing review comments\"\n")],
                "0 steps of the job start with",
            ),
            (
                &[(name, "      -\n        name: Existing review comments\n")],
                "starts no step and stands outside a step's keys",
            ),
        ],
    );
}
