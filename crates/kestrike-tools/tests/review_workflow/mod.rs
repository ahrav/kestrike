//! The cases check `.github/workflows/claude-code-review.yml`, the lane workflow's toolchain pin,
//! `REVIEW.md` and the agent guides. The workflow cases read the checkout's files; the reference check's
//! cases build scratch trees under [`scratch_root`]. Two cases run script text from a file with `bash`,
//! using `/bin/sh` stand-ins on the child's `PATH`. Each such case sets the environment and scratch
//! working directory on its own `Command`.

mod references;
mod workflow;

#[cfg(target_os = "linux")]
mod children;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::classes::{WORD, compiled};
use kestrike_tools::text::strip_str;

use crate::pre_push_checks::push::fresh;
use crate::scratch_support::scratch_root;
use references::{LOCAL_ONLY_MARK, OUTSIDE_MARK, guidance_length, heading_anchors, unresolved};
use workflow::{HEAD_SHA, HEAD_SHA_EXPR, NUMBER, REPO, RUNNER_TEMP, Workflow, read, root, spaced};

/// Kilo's review service loads at most this many characters of `REVIEW.md`.
const KILO_GUIDANCE_LIMIT: usize = 10_000;

const POLICY_POSTING_BANS: [&str; 2] = [
    "Stay read-only.",
    "Return review findings without posting comments or mutating issues.",
];

const CONDITION: &str = "github.event.action != 'closed' && \
     (github.event.action != 'edited' || github.event.changes.base != null) && \
     github.event.pull_request.draft == false && \
     github.event.pull_request.head.repo.full_name == github.repository && \
     github.event.pull_request.base.ref == github.event.repository.default_branch";

const ACTION: &str = "anthropics/claude-code-action@";

/// A directory of mode 0700 under a fresh name in [`scratch_root`]; drop removes it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        Self(fresh(scratch_root(), "review-workflow-"))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the case's scratch directory is removed");
        }
    }
}

/// `write` panics if `path` already exists.
fn write(path: &Path, text: &str) {
    use std::io::Write;
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path);
    let mut file = file.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(text.as_bytes())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn directory(path: &Path) {
    fs::create_dir_all(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `base64` encodes `bytes` in the standard alphabet of RFC 4648 with `=` padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for group in bytes.chunks(3) {
        let word = group.iter().enumerate().fold(0_u32, |word, (at, &byte)| {
            word | u32::from(byte) << (16 - 8 * at)
        });
        for at in 0..4 {
            if at <= group.len() {
                let index = (word >> (18 - 6 * at)) & 0x3f;
                encoded.push(char::from(ALPHABET[index as usize]));
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}

#[test]
fn base64_encodes_the_vectors_of_the_standard() {
    assert_eq!(
        [base64(b"f"), base64(b"fo"), base64(b"foobar")],
        ["Zg==", "Zm8=", "Zm9vYmFy"]
    );
}

/// `guidance` returns `REVIEW.md` first, `AGENTS.md` second, then every entry named `*.md` at any depth
/// under `docs/agents/` of the working tree, sorted by path. The walk follows a directory link only at
/// `docs/agents/`.
fn guidance(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.join("docs/agents")];
    while let Some(at) = pending.pop() {
        let listed = fs::read_dir(&at).unwrap_or_else(|error| panic!("{}: {error}", at.display()));
        for entry in listed {
            let entry = entry.unwrap_or_else(|error| panic!("{}: {error}", at.display()));
            let path = entry.path();
            let linked = entry
                .file_type()
                .expect("an entry's type reads")
                .is_symlink();
            if !linked && fs::metadata(&path).is_ok_and(|status| status.is_dir()) {
                pending.push(path.clone());
            }
            if entry.file_name().as_encoded_bytes().ends_with(b".md") {
                found.push(path);
            }
        }
    }
    found.sort();
    [root.join("REVIEW.md"), root.join("AGENTS.md")]
        .into_iter()
        .chain(found)
        .collect()
}

#[test]
fn review_uses_the_isolated_runner_for_same_repository_prs() {
    let workflow = Workflow::read();
    assert!(workflow.text.contains("    runs-on: ubuntu-24.04\n"));
    assert!(workflow.text.contains("    timeout-minutes: 30"));
    assert_eq!(spaced(&workflow.block_after("if: >-")), CONDITION);
    assert!(!workflow.text.contains("allowed_non_write_users:"));
    let admitted = "          allowed_bots: kestrike-swarm";
    let named: Vec<&str> = workflow
        .lines
        .iter()
        .filter(|line| line.to_lowercase().contains("allowed_bots"))
        .map(String::as_str)
        .collect();
    let inputs = workflow.action_inputs();
    let counted = inputs.iter().filter(|line| *line == admitted).count();
    assert_eq!(
        (named, counted),
        (vec![admitted], 1),
        "the pinned action's inputs name one GitHub App whose events start the review"
    );
}

#[test]
fn review_runs_on_a_hosted_runner_without_a_shared_job_lock() {
    let workflow = Workflow::read();
    let (_, job) = workflow
        .text
        .split_once("\njobs:\n")
        .expect("the workflow holds `jobs:`");
    assert!(!compiled(r"(?m)^    concurrency:").is_match(job), "{job}");
    assert!(job.contains("runs-on: ubuntu-24.04\n"));
    assert!(!job.contains("self-hosted"));
}

/// The trigger runs the base branch's copy of the workflow, the job runs for pull requests into the
/// default branch, and the token is a secret of an environment that admits the default branch.
#[test]
fn the_model_token_is_reachable_only_from_the_default_branchs_copy_of_the_workflow() {
    let workflow = Workflow::read();
    let text = &workflow.text;
    let header = text
        .split_once("\njobs:\n")
        .map_or(text.as_str(), |(header, _)| header);
    assert!(header.contains("\non:\n  pull_request_target:\n"));
    assert!(
        !compiled(r"(?m)^  pull_request:").is_match(header),
        "{header}"
    );
    assert!(text.contains("    environment: claude-review\n"));
    assert!(
        text.contains(
            "github.event.pull_request.base.ref == github.event.repository.default_branch"
        )
    );
    let action = workflow.step(ACTION);
    assert!(
        action.contains("claude_code_oauth_token: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}"),
        "{action}"
    );
    assert_eq!(text.matches("secrets.CLAUDE_CODE_OAUTH_TOKEN").count(), 1);
    let named = compiled(&format!(r"secrets\.({WORD}+)"));
    let secrets: HashSet<&str> = named
        .captures_iter(text)
        .map(|found| found.get(1).expect("the group matched").as_str())
        .collect();
    assert_eq!(
        secrets,
        HashSet::from(["GITHUB_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"])
    );
}

#[test]
fn model_and_action_remain_pinned() {
    let workflow = Workflow::read();
    assert!(workflow.text.contains("--model claude-opus-5-5"));
    assert!(workflow.text.contains("--effort xhigh"));
    assert!(
        workflow.text.contains(
            "uses: anthropics/claude-code-action@2dca132ff0e0c4094ce6048b422c6915a071210b"
        )
    );
}

/// Claude Code permits its built-in read-only Bash commands by default, and the action leaves its token
/// in `.git/config` and the job environment, so the workflow denies `Bash` to block shell access to the
/// token.
#[test]
fn model_has_no_shell() {
    let workflow = Workflow::read();
    assert_eq!(
        workflow.rules,
        [
            "Read",
            "Grep",
            "Glob",
            "mcp__github_inline_comment__create_inline_comment"
        ]
    );
    assert!(workflow.denied.iter().any(|rule| rule == "Bash"));
    let shell = compiled(r"`(gh|git|cargo|rustup|rustfmt) ");
    assert!(!shell.is_match(&workflow.prompt), "{}", workflow.prompt);
}

/// `.git/config` holds the action's token, and `/etc`, `$HOME` and runner files hold other credentials,
/// so reads stop at the checkout plus the directory of inputs the workflow writes.
#[test]
fn file_reads_are_fenced_to_the_checkout_and_the_review_directory() {
    let workflow = Workflow::read();
    assert!(workflow.denied.iter().any(|rule| rule == "Read(./.git/**)"));
    assert!(workflow.denied.iter().any(|rule| rule == "Read(//proc/**)"));
    assert!(
        workflow.text.contains(
            r#"--settings '{"permissions":{"blockReadsOutsideWorkingDirectories":true}}'"#
        )
    );
    assert!(
        workflow
            .text
            .contains("--add-dir ${{ runner.temp }}/review")
    );
}

fn after_run(step: &str) -> &str {
    step.split("run:").nth(1).expect("the step holds `run:`")
}

/// `gh pr diff` follows the live pull request and the API diff stops at 300 files, so a step of the
/// workflow diffs the merge base against the event's head with git and fails on a failed command.
#[test]
fn diff_is_generated_by_the_workflow_from_the_event_commits() {
    let workflow = Workflow::read();
    let step = workflow.step_named("Diff of the reviewed commits");
    assert!(step.contains("BASE_SHA: ${{ github.event.pull_request.base.sha }}"));
    assert!(step.contains("HEAD_SHA: ${{ github.event.pull_request.head.sha }}"));
    assert!(!after_run(&step).contains("${{"));
    assert!(step.contains(r#"compare/$BASE_SHA...$HEAD_SHA" --jq .merge_base_commit.sha"#));
    let attributes = r#"printf '\* !diff\\n' > "\$\(git rev-parse --git-path info\)/attributes""#;
    assert!(compiled(attributes).is_match(&step), "{step}");
    let diff = r#"git diff "\$merge_base" "\$HEAD_SHA" > "\$RUNNER_TEMP/review/pr\.diff""#;
    assert!(compiled(diff).is_match(&step), "{step}");
    assert!(step.contains("set -euo pipefail"));
    assert!(!step.contains("--text"));
    assert!(!step.contains("test -s"));
    assert!(
        workflow
            .prompt
            .contains(&format!("{RUNNER_TEMP}/review/pr.diff"))
    );
}

/// `diff_body` returns the lines in the step `Diff of the reviewed commits` after `        run: |` up to
/// the first nonblank line indented by fewer than ten code points, each with its first ten code points
/// cut.
#[cfg(target_os = "linux")]
fn diff_body(workflow: &Workflow) -> String {
    let step = workflow::lines(&workflow.step_named("Diff of the reviewed commits"));
    let start = step.iter().position(|line| line == "        run: |");
    let start = start.expect("the step holds `        run: |`") + 1;
    let mut body = Vec::new();
    for line in &step[start..] {
        if !strip_str(line).is_empty() && workflow::indent(line) < 10 {
            break;
        }
        body.push(line.chars().skip(10).collect::<String>());
    }
    body.join("\n")
}

/// The control run appends a `git` call and a `printf` that carry the token and its header value, and
/// its record and captured output demonstrate that the case detects the credential in a command's
/// arguments and in the output.
#[cfg(target_os = "linux")]
#[test]
fn fetch_auth_is_environment_only_and_scoped_to_fetch() {
    use children::{calls, fetch};
    let token = "workflow-regression-token";
    let auth = &base64(format!("x-access-token:{token}").as_bytes());
    let body = diff_body(&Workflow::read());
    let (result, recorded) = fetch(&body, token);
    let (stdout, stderr) = (
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr),
    );
    assert_eq!(result.status.code(), Some(0), "{stderr}");
    let calls = calls(&recorded.unwrap_or_else(|error| panic!("{error}")));
    let config = std::collections::BTreeMap::from([
        ("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()),
        (
            "GIT_CONFIG_KEY_0".to_owned(),
            "http.https://github.com/.extraheader".to_owned(),
        ),
        (
            "GIT_CONFIG_VALUE_0".to_owned(),
            format!("AUTHORIZATION: basic {auth}"),
        ),
    ]);
    let fetched = ["fetch", "--depth=1", "origin", workflow::BASE_SHA].map(String::from);
    assert_eq!(
        calls[0],
        children::Call {
            argv: fetched.to_vec(),
            config
        }
    );
    assert!(calls.len() > 1, "{calls:?}");
    for call in &calls {
        assert!(!call.argv.join(" ").contains(token), "{call:?}");
        assert!(!call.argv.join(" ").contains(auth), "{call:?}");
    }
    for call in &calls[1..] {
        assert!(call.config.is_empty(), "{call:?}");
    }
    let streams = format!("{stdout}{stderr}");
    assert!(!streams.contains(token), "{streams}");
    assert!(!streams.contains(auth), "{streams}");

    let shown = format!(
        "{body}\ngit log \"$GH_TOKEN\" \"$auth\"\nprintf '%s\\n' \"$GH_TOKEN\" \"$auth\"\n"
    );
    let (control, recorded) = fetch(&shown, token);
    assert_eq!(control.status.code(), Some(0), "{control:?}");
    let control_calls = children::calls(&recorded.unwrap_or_else(|error| panic!("{error}")));
    let last = control_calls.last().expect("the control run calls git");
    let argv = last.argv.join(" ");
    assert!(argv.contains(token) && argv.contains(auth), "{last:?}");
    let control_out = String::from_utf8_lossy(&control.stdout);
    assert!(
        control_out.contains(token) && control_out.contains(auth),
        "{control_out}"
    );
}

/// GitHub returns 30 comments a page, so a finding past the first page would be posted again on a later
/// run.
#[test]
fn existing_comments_are_listed_by_the_workflow_with_pagination() {
    let workflow = Workflow::read();
    let step = workflow.step_named("Existing review comments");
    let comments = format!("repos/{REPO}/pulls/{NUMBER}/comments");
    assert!(step.contains(
        r#"gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER/comments" | jq "$trusted""#
    ));
    assert!(step.contains(
        r#"gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/comments" | jq "$trusted""#
    ));
    assert!(step.contains("PR_NUMBER: ${{ github.event.pull_request.number }}"));
    assert!(!after_run(&step).contains("${{"));
    assert!(step.contains(
        r#"trusted='[.[][] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR")))]'"#
    ));
    let prompt = &workflow.prompt;
    assert!(prompt.contains(&format!("{RUNNER_TEMP}/review/review-comments.json")));
    assert!(prompt.contains(&format!("{RUNNER_TEMP}/review/issue-comments.json")));
    assert!(!prompt.contains(&comments));
}

/// `manifests` returns the paths `crates/*/Cargo.toml` in sorted order: each entry of `crates/` that
/// resolves to a directory whose `Cargo.toml` path resolves.
fn manifests(root: &Path) -> Vec<PathBuf> {
    let crates = root.join("crates");
    let listed = fs::read_dir(&crates);
    let listed = listed.unwrap_or_else(|error| panic!("{}: {error}", crates.display()));
    let mut found: Vec<PathBuf> = listed
        .map(|entry| entry.expect("an entry of crates/ reads").path())
        .filter(|path| fs::metadata(path).is_ok_and(|status| status.is_dir()))
        .map(|path| path.join("Cargo.toml"))
        .filter(|path| fs::metadata(path).is_ok())
        .collect();
    found.sort();
    found
}

/// `cargo fmt` runs `cargo metadata`, which executes the rustc a `.cargo/config.toml` of the pull request
/// names, so the step calls rustfmt itself on the changed files with the toolchain the lanes pin, before
/// the action, in an environment isolated from workflow secrets.
#[test]
fn rust_format_check_runs_rustfmt_alone_with_the_pinned_toolchain() {
    let workflow = Workflow::read();
    let step = workflow.step_named("Rust format check");
    assert!(step.contains(r#"rustup run "$STABLE" rustfmt --check --edition 2024"#));
    assert!(step.contains("git diff -z --name-only"));
    assert!(step.contains("xargs -0"));
    assert!(!step.contains("cargo"));
    assert!(!step.contains("secrets."));
    let lanes = read(&root().join(".github/workflows/agent-checks.yml"));
    let pin = compiled(&format!(
        r#"(?m)^{}*STABLE: "([^"]+)""#,
        kestrike_tools::classes::SPACE
    ));
    let pin = pin.captures(&lanes);
    let pin = pin.expect("rust lanes workflow lacks a STABLE pin");
    let env = workflow.job_env();
    assert_eq!(env.get("STABLE"), Some(&format!("\"{}\"", &pin[1])));
    let install = r#"rustup toolchain install "\$STABLE" --profile minimal --component rustfmt"#;
    assert!(compiled(install).is_match(&workflow.text));
    let manifests = manifests(&root());
    assert!(!manifests.is_empty());
    for manifest in &manifests {
        let text = read(manifest);
        assert!(
            text.contains(r#"edition = "2024""#),
            "{}",
            manifest.display()
        );
    }
    let prompt = &workflow.prompt;
    assert!(prompt.contains(&format!("{RUNNER_TEMP}/review/rustfmt.txt")));
    let order = workflow
        .lines
        .iter()
        .position(|line| line == "      - name: Rust format check");
    let order = order.expect("the line `      - name: Rust format check` stands");
    let action = workflow
        .lines
        .iter()
        .position(|line| line.contains("uses: anthropics/claude-code-action@"));
    let action = action.expect("a line uses the action");
    assert!(order < action, "{order} < {action}");
}

#[test]
fn inline_findings_name_the_head_commit_and_deleted_lines() {
    let workflow = Workflow::read();
    let action = workflow.step(ACTION);
    let classify = compiled(r#"classify_inline_comments: "false""#);
    assert!(classify.is_match(&action), "{action}");
    assert!(workflow.prompt.contains(&format!("commit_id {HEAD_SHA}")));
    assert!(workflow.prompt.contains("side LEFT"));
}

/// The action restores configuration paths including `.claude/**`, `.mcp.json` and `CLAUDE.md` from the
/// base branch and keeps the pull request's copies under `.claude-pr/`.
#[test]
fn prompt_points_at_the_pr_copies_of_restored_configuration() {
    let workflow = Workflow::read();
    assert!(workflow.prompt.contains(".claude-pr/"));
}

#[test]
fn summary_is_structured_output_posted_by_the_workflow() {
    let workflow = Workflow::read();
    let schema = compiled(r"--json-schema '(\{.*\})'").captures(&workflow.text);
    let schema = schema.expect("claude_args lacks --json-schema");
    assert!(
        schema[1]
            .replace(' ', "")
            .contains(r#""required":["summary"]"#)
    );
    assert!(workflow.prompt.contains("`summary` field"));
    assert!(workflow.step(ACTION).contains("id: review"));
    let post = workflow.step_named("Post review summary");
    assert!(post.contains("STRUCTURED_OUTPUT: ${{ steps.review.outputs.structured_output }}"));
    assert!(post.contains("PR_NUMBER: ${{ github.event.pull_request.number }}"));
    assert!(!after_run(&post).contains("${{"));
    let refused = r#"if grep -qF -- "\$GH_TOKEN" "\$RUNNER_TEMP/review-summary\.md"; then"#;
    assert!(compiled(refused).is_match(&post), "{post}");
    assert!(post.contains("exit 1"));
    let comment = r#"gh pr comment "\$PR_NUMBER" --repo "\$GITHUB_REPOSITORY" --body-file "#;
    assert!(compiled(comment).is_match(&post), "{post}");
}

/// The action parses `claude_args` as shell words, so a double quote inside a rule closes the list's
/// quoted argument.
#[test]
fn allowlist_contains_no_nested_quotes() {
    let workflow = Workflow::read();
    let joined = [workflow.rules.as_slice(), workflow.denied.as_slice()]
        .concat()
        .join(",");
    assert!(!joined.contains('"'), "{joined}");
}

/// A newer pending run cancels an older pending run in its group even when its own job is skipped, so an
/// edit that leaves the base unchanged runs in the group with the suffix `-noop`.
#[test]
fn draft_close_and_retarget_cancel_a_running_review() {
    let workflow = Workflow::read();
    let start = workflow
        .lines
        .iter()
        .position(|line| strip_str(line) == "pull_request_target:");
    let start = start.expect("a line is `pull_request_target:`");
    let types = strip_str(&workflow.lines[start + 1]);
    assert!(types.starts_with("types:"), "{types}");
    for event in ["converted_to_draft", "closed", "edited"] {
        assert!(types.contains(event), "{event} in {types}");
    }
    let condition = spaced(&workflow.block_after("if: >-"));
    assert!(
        condition.contains(
            "github.event.action != 'closed' && \
             (github.event.action != 'edited' || github.event.changes.base != null) && \
             github.event.pull_request.draft == false"
        ),
        "{condition}"
    );
    assert!(workflow.text.contains(
        "group: claude-code-review-${{ github.event.pull_request.number }}\
         ${{ github.event.action == 'edited' && github.event.changes.base == null && '-noop' || '' }}"
    ));
    assert!(workflow.text.contains("cancel-in-progress: true"));
}

#[test]
fn model_reachable_token_cannot_write_repository_contents() {
    let workflow = Workflow::read();
    let action = workflow.step(ACTION);
    let token = compiled(r"github_token: \$\{\{ secrets\.GITHUB_TOKEN \}\}");
    assert!(token.is_match(&action), "{action}");
    let grants = workflow.job_permissions();
    assert!(!grants.contains_key("id-token"), "{grants:?}");
    let writes: HashSet<&str> = grants
        .iter()
        .filter(|(_, level)| *level == "write")
        .map(|(scope, _)| scope.as_str())
        .collect();
    assert_eq!(writes, HashSet::from(["pull-requests"]));
    assert_eq!(grants.get("contents").map(String::as_str), Some("read"));
}

#[test]
fn prompt_overrides_review_policy_posting_bans() {
    let workflow = Workflow::read();
    let policy = spaced(&read(&root().join("REVIEW.md")));
    for sentence in POLICY_POSTING_BANS {
        assert!(policy.contains(sentence), "{sentence}");
        let quoted = format!("\"{sentence}\"");
        assert!(workflow.prompt.contains(&quoted), "{sentence}");
    }
}

#[test]
fn checkout_matches_reviewed_head_commit() {
    let workflow = Workflow::read();
    let checkout = workflow.step("actions/checkout@");
    assert!(checkout.contains(&format!("ref: {HEAD_SHA_EXPR}")));
    assert!(checkout.contains("persist-credentials: false"));
    assert!(workflow.prompt.contains(&format!("head commit {HEAD_SHA}")));
}

#[test]
fn review_policy_fits_the_kilo_guidance_limit() {
    let length = guidance_length(&read(&root().join("REVIEW.md")));
    assert!(
        length <= KILO_GUIDANCE_LIMIT,
        "REVIEW.md has {length} characters; Kilo truncates past {KILO_GUIDANCE_LIMIT}"
    );
}

#[test]
fn length_counts_utf16_units() {
    assert_eq!(guidance_length("ab"), 2);
    assert_eq!(guidance_length("\u{1F600}"), 2);
}

#[test]
fn guidance_references_resolve() {
    let root = root();
    for doc in guidance(&root) {
        let shown = doc
            .strip_prefix(&root)
            .expect("a guide stands under the root");
        assert_eq!(
            unresolved(&doc, &root),
            Vec::<String>::new(),
            "{}",
            shown.display()
        );
    }
}

#[test]
fn reference_check_reports_each_broken_or_local_reference() {
    let scratch = Scratch::new();
    let root = scratch.path();
    directory(&root.join("scripts"));
    write(&root.join("scripts/real.py"), "");
    directory(&root.join("docs/policies"));
    write(&root.join("docs/policies/rules.md"), "# Rules\n");
    write(
        &root.join("other.md"),
        "# Other\n\n## Kept `section`\n\n## Kept `section`\n\n\
         ```text\n# Fenced\n```\n\n## Caf\u{e9} [linked](x.md) ##\n",
    );
    let doc = root.join("guide.md");
    write(
        &doc,
        "# Guide\n\n\
         [a](missing.md) [b](#absent) [c](other.md#gone) [d](other.md#fenced)\n\
         [e](other.md#kept-section) [f](other.md#kept-section-1) [g](#guide)\n\
         [h](other.md#caf\u{e9}-linked) [i](<other.md>) [j](https://example.com/x)\n\
         [k](titled.md \"Title\") [l](docs/policies/rules.md)\n\n\
         [ref]: referenced.md\n\n\
         Read `scripts/real.py`, `scripts/gone.py`, `scripts/real.py:3`,\n\
         `docs/policies/rules.md` and `docs/policies/`.\n\n\
         ```text\n[z](fenced-link.md) `scripts/fenced.py`\n```\n",
    );
    let rules = format!("{LOCAL_ONLY_MARK}docs/policies/rules.md");
    assert_eq!(
        unresolved(&doc, root),
        [
            "missing.md",
            "#absent",
            "other.md#gone",
            "other.md#fenced",
            "titled.md",
            &rules,
            "referenced.md",
            "scripts/gone.py",
            &rules,
        ]
    );
}

#[test]
fn reference_check_reports_a_missing_chaos_path_and_a_missing_bare_root() {
    let scratch = Scratch::new();
    let root = scratch.path();
    directory(&root.join("scripts"));
    let doc = root.join("guide.md");
    write(
        &doc,
        "# Guide\n\nRead `chaos/gone.md` under `chaos/`, beside `scripts/`.\n",
    );
    assert_eq!(unresolved(&doc, root), ["chaos/gone.md", "chaos/"]);
}

/// `claim_block` returns the text after the first `sh` fence under `## The readiness claim` of
/// `docs/agents/chaos.md`, up to and with the first line `)`.
#[cfg(target_os = "linux")]
fn claim_block() -> String {
    let guide = read(&root().join("docs/agents/chaos.md"));
    let at = guide
        .find("## The readiness claim")
        .expect("the guide holds the section");
    let section = &guide[at..];
    let fence = section
        .find("```sh\n")
        .expect("the section holds an `sh` fence");
    let block = &section[fence + "```sh\n".len()..];
    let end = block.find("\n)\n").expect("the block holds a line `)`");
    block[..end + "\n)\n".len()].to_owned()
}

#[cfg(target_os = "linux")]
fn names(directory: &Path) -> Vec<String> {
    let listed = fs::read_dir(directory);
    let listed = listed.unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    let mut names: Vec<String> = listed
        .map(|entry| {
            let entry = entry.expect("an entry reads");
            let name = entry.file_name().into_string();
            name.expect("an entry's name reads as UTF-8")
        })
        .collect();
    names.sort();
    names
}

/// Each row renders in a tree of its own. Two control runs differ from a row in one shell function
/// defined ahead of the block: in the failing row a `trap` that arms nothing leaves the temporary file
/// beside the claim, and in the directory row an `mv` that drops `-T` moves the file into the directory.
#[cfg(target_os = "linux")]
#[test]
fn the_guide_renders_the_claim_in_place_of_the_claim_entry() {
    use children::{Claim, render, tree};
    let block = claim_block();
    assert!(block.starts_with("(\n"), "{block}");
    let rows = [
        ("plain", Claim::Plain, false),
        ("link", Claim::Link, false),
        ("directory", Claim::Directory, false),
        ("failing", Claim::Plain, true),
    ];
    for (case, claim, fail) in rows {
        let scratch = tree(claim);
        let root = scratch.path();
        let entry = root.join("chaos/READINESS.md");
        let before = fs::symlink_metadata(&entry).expect("the claim's status reads");
        assert_eq!(
            before.file_type().is_symlink(),
            claim == Claim::Link,
            "{case}"
        );
        let done = render(&scratch, &block, fail);
        let stderr = String::from_utf8_lossy(&done.stderr);
        let expected = if matches!(case, "directory" | "failing") {
            1
        } else {
            0
        };
        assert_eq!(done.status.code(), Some(expected), "{case}: {stderr}");
        assert_eq!(
            (read(&root.join("target.md")), read(&root.join("staged.md"))),
            ("target\n".to_owned(), "staged\n".to_owned()),
            "{case}"
        );
        assert_eq!(
            names(&root.join("chaos")),
            ["READINESS.md", "READINESS.md.new", "tools"],
            "{case}"
        );
        if case == "directory" {
            assert_eq!(names(&entry), Vec::<String>::new(), "{case}");
        } else {
            let status = fs::symlink_metadata(&entry).expect("the claim's status reads");
            assert!(!status.file_type().is_symlink(), "{case}");
            let text = if case == "failing" {
                "old\n"
            } else {
                "rendered\n"
            };
            assert_eq!(read(&entry), text, "{case}");
            if case != "failing" {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&entry).expect("the claim's status reads");
                assert_eq!(mode.permissions().mode() & 0o777, 0o644, "{case}");
            }
        }
    }

    let scratch = tree(Claim::Plain);
    render(&scratch, &format!("trap() {{ :; }}\n{block}"), true);
    let left = names(&scratch.path().join("chaos"));
    assert!(
        left.len() == 4 && left[0].starts_with(".READINESS."),
        "{left:?}"
    );
    let moved = "mv() { local kept=(); for word in \"$@\"; do [ \"$word\" = -T ] || kept+=(\"$word\"); done; command mv \"${kept[@]}\"; }\n";
    let scratch = tree(Claim::Directory);
    let done = render(&scratch, &format!("{moved}{block}"), false);
    let inside = names(&scratch.path().join("chaos/READINESS.md"));
    assert!(
        done.status.success() && inside.len() == 1,
        "{done:?} {inside:?}"
    );
}

#[test]
fn reference_check_reports_a_file_where_a_reference_names_a_directory() {
    let scratch = Scratch::new();
    let root = scratch.path();
    write(&root.join("chaos"), "");
    directory(&root.join("scripts"));
    write(&root.join("scripts/real.py"), "");
    let doc = root.join("guide.md");
    write(
        &doc,
        "# Guide\n\n`chaos/` `scripts/` `scripts/real.py/` [a](chaos/) [b](scripts/) [c](chaos)\n",
    );
    assert_eq!(
        unresolved(&doc, root),
        ["chaos/", "chaos/", "scripts/real.py/"]
    );
}

/// A shorter run or a run with an info string lies inside the block. Taking either as the close would
/// make the real closing fence open a new block, which would hide the references behind it.
#[test]
fn reference_check_closes_a_fence_only_on_a_matching_fence() {
    let scratch = Scratch::new();
    let doc = scratch.path().join("guide.md");
    write(
        &doc,
        "# Guide\n\n\
         ````markdown\n```\n[a](inside-long.md)\n````\n\n\
         [b](after-long.md)\n\n\
         ```markdown\n```text\n[c](inside-info.md)\n```\n\n\
         [d](after-info.md)\n",
    );
    assert_eq!(
        unresolved(&doc, scratch.path()),
        ["after-long.md", "after-info.md"]
    );
}

#[test]
fn reference_check_reports_targets_outside_the_repository() {
    let scratch = Scratch::new();
    let root = scratch.path().join("repo");
    directory(&root.join("scripts"));
    write(&root.join("scripts/real.py"), "");
    write(&scratch.path().join("host.md"), "# Host\n");
    directory(&root.join("docs"));
    let doc = root.join("docs/guide.md");
    write(
        &doc,
        "# Guide\n\n[up](../../host.md) [abs](/scripts/real.py) [gone](/scripts/gone.py)\n",
    );
    let up = format!("{OUTSIDE_MARK}../../host.md");
    assert_eq!(unresolved(&doc, &root), [up.as_str(), "/scripts/gone.py"]);
}

#[test]
fn reference_check_resolves_a_root_reached_through_a_symlink() {
    let scratch = Scratch::new();
    let real = scratch.path().join("real");
    directory(&real.join("scripts"));
    write(&real.join("scripts/real.py"), "");
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("the link is made");
    write(
        &real.join("guide.md"),
        "# Guide\n\n[a](scripts/real.py) `scripts/real.py`\n",
    );
    assert_eq!(
        unresolved(&link.join("guide.md"), &link),
        Vec::<String>::new()
    );
}

/// The reference check treats footnote text as prose and checks the links within it.
#[test]
fn reference_check_reads_footnotes_as_footnotes() {
    let scratch = Scratch::new();
    let doc = scratch.path().join("guide.md");
    write(
        &doc,
        "# Guide\n\nText[^1] and more[^note].\n\n\
         [^1]: Some note\n\
         [^note]: See [x](gone.md).\n\
         [ref]: referenced.md\n",
    );
    assert_eq!(
        unresolved(&doc, scratch.path()),
        ["gone.md", "referenced.md"]
    );
}

/// A clean clone supplies the repository's files alone, so the reference check requires each target to
/// lie inside the root.
#[test]
fn reference_check_rejects_a_target_outside_the_root() {
    let scratch = Scratch::new();
    let root = scratch.path().join("repo");
    directory(&root.join("docs"));
    write(&scratch.path().join("outside.md"), "# Outside\n");
    let doc = root.join("docs/guide.md");
    write(
        &doc,
        "# Guide\n\n[a](../../outside.md) [b](../../outside.md#outside)\n",
    );
    assert_eq!(
        unresolved(&doc, &root),
        [
            format!("{OUTSIDE_MARK}../../outside.md"),
            format!("{OUTSIDE_MARK}../../outside.md#outside"),
        ]
    );
}

#[test]
fn reference_check_reads_an_angle_bracket_destination_with_spaces() {
    let scratch = Scratch::new();
    let root = scratch.path();
    write(&root.join("present guide.md"), "# There\n");
    let doc = root.join("guide.md");
    write(
        &doc,
        "# Guide\n\n[a](<missing guide.md>) [b](<present guide.md#there>)\n\
         [c](<present guide.md#gone> \"Title\")\n\n\
         [r]: <present guide.md#there>\n[s]: <missing guide.md>\n",
    );
    assert_eq!(
        unresolved(&doc, root),
        [
            "missing guide.md",
            "present guide.md#gone",
            "missing guide.md"
        ]
    );
}

/// GitHub suffixes a repeated slug until the result is unused anywhere, so a literal `Foo-1` behind two
/// `Foo` headings becomes `foo-1-1`, and a third `Foo` continues its own counter to `foo-2`.
#[test]
fn heading_anchors_disambiguate_against_every_earlier_anchor() {
    let scratch = Scratch::new();
    let doc = scratch.path().join("guide.md");
    write(
        &doc,
        "# Foo\n\n# Foo\n\n# Foo-1\n\n# Bar-1\n\n# Bar\n\n# Bar\n\n# Foo\n",
    );
    let expected = ["foo", "foo-1", "foo-1-1", "bar-1", "bar", "bar-2", "foo-2"];
    assert_eq!(
        heading_anchors(&doc),
        expected.map(String::from).into_iter().collect()
    );
}

/// A destination may hold one level of balanced parentheses, so the slug keeps the link text alone; an
/// unbalanced `(` leaves the brackets as literal text.
#[test]
fn heading_anchors_drop_a_link_destination_with_balanced_parentheses() {
    let scratch = Scratch::new();
    let doc = scratch.path().join("guide.md");
    write(
        &doc,
        "## [Restore](manual_(ops))\n## [Release](manual_(staging).md) now\n## [Open](x(y) end\n",
    );
    let expected = ["restore", "release-now", "openxy-end"];
    assert_eq!(
        heading_anchors(&doc),
        expected.map(String::from).into_iter().collect()
    );
}
