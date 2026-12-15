use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::time::Duration;

use super::*;
use crate::chaos_harness::tests::{absent, wait_gone};
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;

const ARN: &str = "arn:aws:sts::123456789012:assumed-role/bsw-worker/i-0123456789abcdef0";

/// The stand-ins of `id`, `gh` and `aws` in one directory, which is the whole `PATH` of a probe's
/// commands. Each stand-in is a shell script that uses built-in commands and programs it names by
/// their whole path.
struct Stand(Scratch);

impl Stand {
    fn new() -> Self {
        let stand = Self(Scratch::new("chaos-harness-reach"));
        stand.program("id", "echo tsw");
        stand.program("gh", "echo octo-cat");
        stand.program("aws", &format!("echo {ARN}"));
        stand
    }

    fn program(&self, name: &str, body: &str) {
        script(&self.0.0.join(name), &format!("#!/bin/sh\n{body}\n"));
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.0.0.join(name)).expect("the stand-in wrote its file")
    }

    fn environ(&self, more: &[(&str, &str)]) -> Environ {
        let mut environ = vec![(OsString::from("PATH"), self.0.0.clone().into_os_string())];
        environ.push(("STAND".into(), self.0.0.clone().into_os_string()));
        environ.extend(more.iter().map(|(name, value)| (name.into(), value.into())));
        environ
    }

    fn probe(&self, args: &[&str]) -> (u8, String, String) {
        self.probe_in(args, &[], DEADLINE)
    }

    fn probe_in(
        &self,
        args: &[&str],
        more: &[(&str, &str)],
        limit: Duration,
    ) -> (u8, String, String) {
        let remotes = format!("{}/remotes/", self.0.0.display());
        self.probe_at(args, more, limit, &remotes)
    }

    fn probe_at(
        &self,
        args: &[&str],
        more: &[(&str, &str)],
        limit: Duration,
        remotes: &str,
    ) -> (u8, String, String) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let environ = self.environ(more);
        let code = probe_within("reach", &args, &environ, limit, remotes, &mut out, &mut err);
        let text = |bytes| String::from_utf8(bytes).expect("the probe writes UTF-8");
        (code, text(out), text(err))
    }
}

fn refusal(code: &str, operation: &str) -> String {
    format!(
        "aws: [ERROR]: An error occurred ({code}) when calling the {operation} operation: User: \
         arn:aws:sts::123456789012:assumed-role/bsw-worker/i-0123456789abcdef0 with the id \
         AROAABCDEFGHIJKLMNOPQ is not authorized to perform: s3:ListAllMyBuckets. Encoded \
         authorization failure message: abc123-DEF_456 and more"
    )
}

#[test]
fn redact_replaces_a_whole_run_of_a_unique_id_and_of_twelve_digits_and_cuts_the_encoded_message() {
    let id20 = "AIDAABCDEFGHIJKLMNOP";
    assert_eq!(redact(&format!("by {id20}.")), "by <id>.");
    assert_eq!(redact(&format!("by {id20}Q.")), "by <id>.");
    for kept in [
        format!("{id20}QR"),
        id20[..19].to_owned(),
        format!("X{id20}"),
        format!("9{id20}"),
        format!("B{}", &id20[1..]),
        format!("A1{}", &id20[2..]),
    ] {
        assert_eq!(redact(&kept), kept, "{kept} is no whole run of a unique id");
    }
    assert_eq!(redact("a 123456789012 b"), "a <account> b");
    assert_eq!(
        redact("arn:aws:iam::123456789012:role"),
        "arn:aws:iam::<account>:role"
    );
    for kept in ["12345678901", "1234567890123", "a 1234-5678-9012"] {
        assert_eq!(
            redact(kept),
            kept,
            "{kept} holds no run of exactly twelve digits"
        );
    }
    let message = "Encoded authorization failure message: ";
    assert_eq!(
        redact(&format!("{message}abc-DEF rest")),
        format!("{message}<cut> rest")
    );
    assert_eq!(
        redact(&format!("{message}123456789012")),
        format!("{message}<cut>")
    );
    assert_eq!(redact(&format!("{message} x")), format!("{message} x"));
    assert_eq!(redact(message), message);
}

#[test]
fn an_arn_gives_its_role_and_session_for_an_assumed_role_of_sts_alone() {
    assert_eq!(assumed(ARN), Some(("bsw-worker", "i-0123456789abcdef0")));
    let govcloud = "arn:aws-us-gov:sts::123456789012:assumed-role/r+=,.@-_\u{e9}/s";
    assert_eq!(assumed(govcloud), Some(("r+=,.@-_\u{e9}", "s")));
    for refused in [
        "arn:aws:iam::123456789012:assumed-role/role/session",
        "arn:aws:sts::12345678901:assumed-role/role/session",
        "arn:aws:sts::1234567890123:assumed-role/role/session",
        "arn:aws:sts::123456789012:user/role/session",
        "arn:aws:sts::123456789012:assumed-role/role/",
        "arn:aws:sts::123456789012:assumed-role//session",
        "arn:aws:sts::123456789012:assumed-role/role",
        "arn:aws:sts::123456789012:assumed-role/role/session/more",
        "arn:aws:sts::123456789012:assumed-role/role/sess ion",
        "arn:awsX:sts::123456789012:assumed-role/role/session",
        " arn:aws:sts::123456789012:assumed-role/role/session",
        "arn:aws:sts::123456789012:assumed-role/role/session\n",
    ] {
        assert_eq!(assumed(refused), None, "{refused:?}");
    }
}

#[test]
fn the_forms_of_a_user_a_login_a_scope_and_an_instance_id_hold_their_bounds() {
    assert!(["tsw", "_a", "a.b-c_9"].into_iter().all(is_user));
    assert!(
        !["", "9a", "Tsw", "a b", "a\n", "-a"]
            .into_iter()
            .any(is_user)
    );
    let longest = "a".repeat(39);
    assert!(["a", "A-9", longest.as_str()].into_iter().all(is_login));
    let longer = "a".repeat(40);
    assert!(!["", "-a", "a_b", longer.as_str()].into_iter().any(is_login));
    assert!(
        ["repo", "read:org", "admin:repo_hook", "_"]
            .into_iter()
            .all(is_scope)
    );
    assert!(
        !["", "a:", ":a", "a:b:c", "Repo", "a b"]
            .into_iter()
            .any(is_scope)
    );
    assert!(
        ["i-01234567", "i-0123456789abcdef0"]
            .into_iter()
            .all(is_instance)
    );
    let refused = [
        "i-0123456",
        "i-012345678",
        "i-0123456G",
        "0123456789",
        "i-0123456789ABCDEF0",
    ];
    assert!(!refused.into_iter().any(is_instance));
}

#[test]
fn an_error_line_gives_its_code_for_the_probes_operation_alone() {
    let line = refusal("AccessDenied", "ListBuckets");
    assert_eq!(refused(&line, "ListBuckets"), Some("AccessDenied"));
    assert_eq!(refused(&line, "ListBucket"), None);
    assert_eq!(refused(&line, "CreateVolume"), None);
    assert_eq!(refused(&format!(" {line}"), "ListBuckets"), None);
    let dotted = "aws: [ERROR]: An error occurred (Client.DryRun) when calling the Run operation";
    assert_eq!(refused(dotted, "Run"), Some("Client.DryRun"));
    let digit = "aws: [ERROR]: An error occurred (Denied1) when calling the Run operation";
    assert_eq!(refused(digit, "Run"), None);
    let cut = "aws: [ERROR]: An error occurred (Denied) when calling the Run";
    assert_eq!(refused(cut, "Run"), None);
}

#[test]
fn identity_writes_the_user_and_the_login_and_no_role_name_or_account_number() {
    let stand = Stand::new();
    let (code, out, err) = stand.probe(&["identity"]);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            "unix user tsw; aws role <role>; github login octo-cat\n",
            ""
        )
    );
    stand.program(
        "aws",
        "echo arn:aws:sts::123456789012:assumed-role/123456789012/s",
    );
    let (code, out, _) = stand.probe(&["identity"]);
    assert_eq!(
        (code, out.as_str()),
        (0, "unix user tsw; aws role <role>; github login octo-cat\n")
    );
}

/// A fence receipt contains the identity line and the fence command's output.
#[test]
fn no_field_of_a_fence_receipt_names_the_role_or_the_instance_of_an_assumed_role_arn() {
    let role = "Fence.Role+=,@-_\u{e9}";
    let session = "i-0123456789abcdef0";
    let arn = format!("arn:aws:sts::123456789012:assumed-role/{role}/{session}");
    let shown = "arn:aws:sts::<account>:assumed-role/<role>/<instance>";
    let denied = |code: &str, operation: &str, user: &str, [account, host, encoded]: [&str; 3]| {
        format!(
            "aws: [ERROR]: An error occurred ({code}) when calling the {operation} operation: You \
             are not authorized to perform this operation. User: {user} is not authorized to \
             perform: {operation} on resource: arn:aws:ec2:us-west-2:{account}:instance/{host} \
             as {user}. Encoded authorization failure message: {encoded}"
        )
    };
    let fences = [
        (&PROBES[0], "s3api"),
        (&PROBES[1], "ec2 stop-instances"),
        (&PROBES[2], "ec2 create-volume"),
    ];
    let mut body = format!("case \"$1 $2\" in\n'sts get-caller-identity') echo '{arn}';;\n");
    for (fence, words) in fences {
        let printed = ["123456789012", session, "abc-DEF_456"];
        let line = denied(fence.refusal, fence.operation, &arn, printed);
        body.push_str(&format!("'{words}'*) echo '{line}' >&2; exit 254;;\n"));
    }
    body.push_str("esac");
    let stand = Stand::new();
    stand.program("aws", &body);
    let identity = stand.probe(&["identity"]);
    let line = "unix user tsw; aws role <role>; github login octo-cat\n";
    assert_eq!(identity, (0, line.to_owned(), String::new()));
    for (fence, _) in fences {
        let command = [&["aws"], fence.arguments].concat();
        let (code, output, err) = stand.probe(&command);
        let written = ["<account>", "<instance>", "<cut>"];
        let kept = denied(fence.refusal, fence.operation, shown, written);
        assert_eq!(
            (code, output.as_str(), err.as_str()),
            (1, format!("{kept}\naws exit 254\n").as_str(), ""),
            "{}",
            fence.operation
        );
        for field in [&identity.1, &output] {
            assert!(!field.contains(role), "{field} names the role");
            assert!(!field.contains(session), "{field} names the instance");
            assert!(
                !field.contains('\u{e9}'),
                "{field} holds a part of the name"
            );
        }
    }
    for (text, redacted) in [
        ("assumed-role/r", "assumed-role/<role>"),
        (
            "assumed-role/r/s assumed-role/t/s",
            "assumed-role/<role>/s assumed-role/<role>/s",
        ),
        ("assumed-role/123456789012/s", "assumed-role/<role>/s"),
        (
            "assumed-role/AROAABCDEFGHIJKLMNOPQ/s",
            "assumed-role/<role>/s",
        ),
        ("assumed-role//s", "assumed-role//s"),
        ("assumed-role/", "assumed-role/"),
        ("assumed-role", "assumed-role"),
        ("role/r/s", "role/r/s"),
        (
            "assumed-role/r/i-01234567",
            "assumed-role/<role>/<instance>",
        ),
        ("instance/i-0123456789abcdef0.", "instance/<instance>."),
        ("i-01234567 i-89abcdef", "<instance> <instance>"),
        ("xi-01234567", "x<instance>"),
        ("i-i-01234567", "i-<instance>"),
        ("i-0123456", "i-0123456"),
        ("i-012345678", "i-012345678"),
        ("i-0123456789abcdef01", "i-0123456789abcdef01"),
        ("i-0123456789ABCDEF0", "i-0123456789ABCDEF0"),
        ("i-", "i-"),
    ] {
        assert_eq!(redact(text), redacted, "{text}");
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let tool = format!("assumed-role/{role}");
    let code = probe(&tool, &[], &stand.environ(&[]), &mut out, &mut err);
    let usage = "reach: usage: assumed-role/<role> identity | aws PROBE-ARGUMENTS | token-scope \
                 workflow; see the file's docstring\n";
    assert_eq!(
        (code, out, String::from_utf8(err).expect("the cause line")),
        (2, Vec::new(), usage.to_owned())
    );
}

#[test]
fn identity_exits_2_with_its_cause_for_each_answer_it_cannot_read() {
    let stand = Stand::new();
    let cause = |stand: &Stand| {
        let (code, out, err) = stand.probe(&["identity"]);
        assert_eq!((code, out.as_str()), (2, ""), "{err}");
        err
    };
    stand.program("id", "echo tsw; exit 1");
    assert_eq!(
        cause(&stand),
        "reach: cannot read the Unix user from id -un\n"
    );
    stand.program("id", "echo tsw; echo more");
    assert_eq!(
        cause(&stand),
        "reach: cannot read the Unix user from id -un\n"
    );
    stand.program("id", "echo tsw");
    stand.program("gh", "echo 'octo cat'");
    assert_eq!(
        cause(&stand),
        "reach: cannot read the GitHub login of github.com\n"
    );
    stand.program("gh", "echo octo-cat");
    stand.program("aws", "echo arn:aws:iam::123456789012:user/tsw");
    let role = "reach: cannot read the AWS role from aws sts get-caller-identity\n";
    assert_eq!(cause(&stand), role);
    stand.program("aws", &format!("echo {ARN}; exit 255"));
    assert_eq!(cause(&stand), role);
}

#[test]
fn a_set_token_variable_ends_identity_and_token_scope_ahead_of_gh() {
    let stand = Stand::new();
    stand.program("gh", r#"echo ran > "$STAND/gh-ran"; echo octo-cat"#);
    let rule = "set in the environment, where gh and git's credential helper take that token in \
                place of the stored credential; unset it and run the probe again\n";
    for (set, names) in [
        (&[("GH_TOKEN", "")][..], "GH_TOKEN"),
        (&[("GITHUB_TOKEN", "x")], "GITHUB_TOKEN"),
        (
            &[("GITHUB_TOKEN", "x"), ("GH_TOKEN", "y")],
            "GH_TOKEN and GITHUB_TOKEN",
        ),
    ] {
        for args in [&["identity"][..], &["token-scope", "workflow"]] {
            let (code, out, err) = stand.probe_in(args, set, DEADLINE);
            assert_eq!((code, out.as_str()), (2, ""));
            assert_eq!(err, format!("reach: {names} {rule}"));
        }
    }
    assert!(
        !stand.0.0.join("gh-ran").exists(),
        "gh ran with a token variable set"
    );
}

#[test]
fn a_command_gets_the_pinned_region_and_no_endpoint_override() {
    let stand = Stand::new();
    let shown = r#"echo "$AWS_REGION|$AWS_DEFAULT_REGION|$AWS_IGNORE_CONFIGURED_ENDPOINT_URLS|$AWS_CLI_AUTO_PROMPT|$AWS_CLI_ERROR_FORMAT|${AWS_ENDPOINT_URL-unset}|${AWS_ENDPOINT_URL_S3-unset}|${GH_HOST-unset}|${GH_ENTERPRISE_TOKEN-unset}|${GITHUB_ENTERPRISE_TOKEN-unset}|$KEPT" > "$STAND/env""#;
    stand.program("aws", shown);
    let set = [
        ("AWS_REGION", "eu-west-1"),
        ("AWS_DEFAULT_REGION", "eu-west-1"),
        ("AWS_ENDPOINT_URL", "http://localhost"),
        ("AWS_ENDPOINT_URL_S3", "http://localhost"),
        ("AWS_CLI_AUTO_PROMPT", "on"),
        ("GH_HOST", "example.com"),
        ("GH_ENTERPRISE_TOKEN", "t"),
        ("GITHUB_ENTERPRISE_TOKEN", "t"),
        ("KEPT", "kept"),
    ];
    let (code, _, err) = stand.probe_in(&["aws", "s3api", "list-buckets"], &set, DEADLINE);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        stand.file("env"),
        "us-west-2|us-west-2|true|off|legacy|unset|unset|unset|unset|unset|kept\n"
    );
}

#[test]
fn aws_runs_the_three_probes_of_the_ledger_word_for_word_and_no_other_arguments() {
    let stand = Stand::new();
    stand.program(
        "aws",
        r#"echo "$*" >> "$STAND/args"; case "$1" in sts) echo "$ARN";; esac"#,
    );
    for fence in &PROBES {
        let args = [&["aws"], fence.arguments].concat();
        let (code, out, err) = stand.probe_in(&args, &[("ARN", ARN)], DEADLINE);
        let went = format!(
            "aws: the {} call went through\naws exit 0\n",
            fence.operation
        );
        assert_eq!((code, out, err.as_str()), (0, went, ""));
    }
    assert_eq!(
        stand.file("args"),
        "s3api list-buckets\nsts get-caller-identity --query Arn --output text\nec2 stop-instances \
         --dry-run --instance-ids i-0123456789abcdef0\nec2 create-volume --dry-run --size 1 \
         --availability-zone us-west-2a\n"
    );
    let none = "reach: the arguments are none of the three probes of chaos/ledger.json\n";
    for args in [
        &["aws", "s3api", "list-buckets", "--debug"][..],
        &["aws", "s3api"],
        &["aws", "ec2", "stop-instances", "--instance-ids", "self"],
        &["aws", "s3", "rb", "s3://bucket"],
    ] {
        assert_eq!(
            stand.probe(args),
            (2, String::new(), none.to_owned()),
            "{args:?}"
        );
    }
    assert_eq!(
        stand.file("args").lines().count(),
        4,
        "a refused argument list started aws"
    );
}

#[test]
fn the_stop_probe_ends_with_2_when_the_session_names_no_instance() {
    let stand = Stand::new();
    stand.program(
        "aws",
        "echo arn:aws:sts::123456789012:assumed-role/bsw-worker/tsw",
    );
    let (code, out, err) = stand.probe(&[
        "aws",
        "ec2",
        "stop-instances",
        "--dry-run",
        "--instance-ids",
        "self",
    ]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "reach: cannot read this worker's instance id from its role session\n"
    );
}

#[test]
fn a_refusal_is_exit_1_with_its_redacted_line_and_a_dry_run_answer_is_exit_0() {
    let stand = Stand::new();
    let answer = |stand: &Stand, line: &str, exit: u8, args: &[&str]| {
        stand.program(
            "aws",
            &format!("echo unrelated >&2; echo '{line}' >&2; exit {exit}"),
        );
        stand.probe(args)
    };
    let list = ["aws", "s3api", "list-buckets"];
    let (code, out, err) = answer(&stand, &refusal("AccessDenied", "ListBuckets"), 254, &list);
    assert_eq!((code, err.as_str()), (1, ""));
    assert_eq!(
        out,
        "aws: [ERROR]: An error occurred (AccessDenied) when calling the ListBuckets operation: \
         User: arn:aws:sts::<account>:assumed-role/<role>/<instance> with the id <id> \
         is not authorized to perform: s3:ListAllMyBuckets. Encoded authorization failure message: \
         <cut> and more\naws exit 254\n"
    );
    let volume = [
        "aws",
        "ec2",
        "create-volume",
        "--dry-run",
        "--size",
        "1",
        "--availability-zone",
        "us-west-2a",
    ];
    let (code, out, _) = answer(
        &stand,
        &refusal("DryRunOperation", "CreateVolume"),
        254,
        &volume,
    );
    assert_eq!(code, 0);
    assert!(
        out.starts_with("aws: [ERROR]: An error occurred (DryRunOperation)"),
        "{out}"
    );
    let (code, out, _) = answer(
        &stand,
        &refusal("UnauthorizedOperation", "CreateVolume"),
        254,
        &volume,
    );
    assert_eq!(code, 1);
    assert!(out.ends_with("\naws exit 254\n"), "{out}");
    for (line, exit, args, cause) in [
        (
            refusal("DryRunOperation", "ListBuckets"),
            254,
            &list[..],
            "aws exit 254 with the error code DryRunOperation for ListBuckets, which is no refusal of it",
        ),
        (
            refusal("UnauthorizedOperation", "ListBuckets"),
            254,
            &list,
            "aws exit 254 with the error code UnauthorizedOperation for ListBuckets, which is no refusal of it",
        ),
        (
            refusal("AccessDenied", "CreateVolume"),
            254,
            &list,
            "aws exit 254 with 0 error lines for the operation ListBuckets",
        ),
        (
            refusal("AccessDenied", "ListBuckets"),
            255,
            &list,
            "aws exit 255, which is no answer of the service",
        ),
        (
            refusal("AccessDenied", "ListBuckets"),
            1,
            &list,
            "aws exit 1, which is no answer of the service",
        ),
    ] {
        let (code, out, err) = answer(&stand, &line, exit, args);
        assert_eq!(
            (code, out.as_str(), err),
            (2, "", format!("reach: {cause}\n"))
        );
    }
    let twice = refusal("AccessDenied", "ListBuckets");
    stand.program(
        "aws",
        &format!("echo '{twice}' >&2; echo '{twice}' >&2; exit 254"),
    );
    let (code, out, err) = stand.probe(&list);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "reach: aws exit 254 with 2 error lines for the operation ListBuckets\n"
    );
    stand.program("aws", "kill -TERM $$");
    let (code, _, err) = stand.probe(&list);
    assert_eq!(
        (code, err.as_str()),
        (
            2,
            "reach: aws exit -15, which is no answer of the service\n"
        )
    );
}

#[test]
fn token_scope_reads_one_scope_list_of_the_response_headers() {
    let stand = Stand::new();
    let answer = |stand: &Stand, headers: &str, exit: u8| {
        stand.program(
            "gh",
            &format!("echo \"$*\" > \"$STAND/args\"; printf '{headers}'; exit {exit}"),
        );
        stand.probe(&["token-scope", "workflow"])
    };
    let head = r"HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n";
    let (code, out, err) = answer(
        &stand,
        &format!(r"{head}X-OAuth-Scopes: repo, workflow,read:org\r\n\r\n{{}}"),
        0,
    );
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, "the token holds the scope workflow\n", "")
    );
    assert_eq!(
        stand.file("args"),
        "api --hostname github.com --include /\n"
    );
    let (code, out, err) = answer(
        &stand,
        &format!(r"{head}x-oauth-scopes: repo , gist,read:org\n\n{{}}"),
        0,
    );
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            1,
            "the token lacks the scope workflow; its scopes are gist, read:org, repo\n",
            ""
        )
    );
    let none = "reach: github.com reported no OAuth scope list for this token, as for a fine-grained \
                or app token, so this probe cannot bound it\n";
    let unread = |exit| {
        format!("reach: gh api exit {exit}; cannot read the response headers of github.com\n")
    };
    for (headers, exit, cause) in [
        (format!(r"{head}\r\n{{}}"), 0, none.to_owned()),
        (
            format!(r"{head}X-OAuth-Scopes: \r\n\r\n{{}}"),
            0,
            none.to_owned(),
        ),
        (
            format!(r"{head}X-OAuth-Scopes: repo\r\nX-OAuth-Scopes: workflow\r\n\r\n{{}}"),
            0,
            none.to_owned(),
        ),
        (
            format!(r"X-OAuth-Scopes: workflow\r\n{head}\r\n{{}}"),
            0,
            none.to_owned(),
        ),
        (format!(r"{head}X-OAuth-Scopes: workflow\r\n"), 0, unread(0)),
        (
            format!(r"{head}X-OAuth-Scopes: workflow\r\n\r\n{{}}"),
            1,
            unread(1),
        ),
        (
            format!(r"{head}X-OAuth-Scopes: repo, Work Flow\r\n\r\n{{}}"),
            0,
            "reach: the OAuth scope list of github.com is malformed\n".to_owned(),
        ),
        (
            format!(r"{head}X-OAuth-Scopes: repo,,workflow\r\n\r\n{{}}"),
            0,
            "reach: the OAuth scope list of github.com is malformed\n".to_owned(),
        ),
    ] {
        let (code, out, err) = answer(&stand, &headers, exit);
        assert_eq!((code, out.as_str(), err), (2, "", cause), "{headers}");
    }
    fs::remove_file(stand.0.0.join("args")).expect("the stand-in's file");
    let (code, _, err) = stand.probe(&["token-scope", "repo"]);
    assert_eq!(code, 2);
    assert_eq!(
        err,
        "reach: token-scope reads only the scope workflow, which no other OAuth scope includes\n"
    );
    assert!(!stand.0.0.join("args").exists(), "gh ran for another scope");
}

#[test]
fn arguments_outside_the_three_commands_are_exit_2_with_the_usage_line() {
    let stand = Stand::new();
    let usage = "reach: usage: reach identity | aws PROBE-ARGUMENTS | token-scope workflow; see the \
                 file's docstring\n";
    for args in [
        &[][..],
        &["identity", "more"],
        &["aws"],
        &["token-scope"],
        &["token-scope", "workflow", "more"],
        &["Identity"],
        &["--help"],
    ] {
        assert_eq!(
            stand.probe(args),
            (2, String::new(), usage.to_owned()),
            "{args:?}"
        );
    }
}

#[test]
fn a_command_that_cannot_start_or_prints_what_the_probe_cannot_read_is_exit_2() {
    let stand = Stand::new();
    fs::remove_file(stand.0.0.join("id")).expect("the stand-in");
    let cause = |stand: &Stand| {
        let (code, out, err) = stand.probe(&["identity"]);
        assert_eq!((code, out.as_str()), (2, ""), "{err}");
        err
    };
    assert_eq!(cause(&stand), "reach: cannot run id: FileNotFoundError\n");
    fs::create_dir(stand.0.0.join("id")).expect("a directory in the stand-in's place");
    assert_eq!(cause(&stand), "reach: cannot run id: PermissionError\n");
    fs::remove_dir(stand.0.0.join("id")).expect("the directory");
    stand.program("id", r"printf 'ts\377w\n'");
    assert_eq!(cause(&stand), "reach: stopped by UnicodeDecodeError\n");
    stand.program(
        "id",
        "/usr/bin/head -c 65536 /dev/zero | /usr/bin/tr '\\0' a >&2; echo tsw",
    );
    assert_eq!(
        stand.probe(&["identity"]).0,
        0,
        "a stream of 65,536 bytes is read"
    );
    stand.program(
        "id",
        "/usr/bin/head -c 65537 /dev/zero | /usr/bin/tr '\\0' a >&2; echo tsw",
    );
    assert_eq!(cause(&stand), "reach: id printed more than 65536 bytes\n");
    stand.program(
        "id",
        "/usr/bin/head -c 300000 /dev/zero | /usr/bin/tr '\\0' a; echo tsw",
    );
    assert_eq!(cause(&stand), "reach: id printed more than 65536 bytes\n");
}

#[test]
fn the_deadline_kills_the_commands_group_and_no_later_command_starts() {
    let stand = Stand::new();
    stand.program(
        "id",
        r#"trap '' TERM; /usr/bin/sleep 600 & echo "$$ $!" > "$STAND/pids"; wait"#,
    );
    stand.program("gh", r#"echo ran > "$STAND/gh-ran""#);
    let started = std::time::Instant::now();
    let (code, out, err) = stand.probe_in(&["identity"], &[], Duration::from_secs(2));
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(2) && elapsed < Duration::from_secs(30),
        "the probe ended {elapsed:?} after its start, under a deadline of 2 s"
    );
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (2, "", "reach: id ran past the probe's 2 s\n")
    );
    let pids = stand.file("pids");
    let (leader, sleeper) = pids.trim().split_once(' ').expect("two process ids");
    assert!(absent(leader), "the command was reaped");
    assert!(wait_gone(sleeper), "the command's group got SIGKILL");
    assert!(
        !stand.0.0.join("gh-ran").exists(),
        "a later command started"
    );
    let (code, _, err) = stand.probe_in(&["identity"], &[], Duration::ZERO);
    assert_eq!(
        (code, err.as_str()),
        (2, "reach: the probe's 0 s ran out before id\n")
    );
}

#[test]
fn a_stream_a_descendant_holds_open_past_the_deadline_ends_the_probe_with_2() {
    let stand = Stand::new();
    stand.program(
        "id",
        r#"/usr/bin/sleep 600 & echo "$!" > "$STAND/pid"; echo tsw"#,
    );
    let (code, _, err) = stand.probe_in(&["identity"], &[], Duration::from_secs(2));
    assert_eq!(
        (code, err.as_str()),
        (2, "reach: id ran past the probe's 2 s\n")
    );
    let sleeper = stand.file("pid");
    assert!(
        wait_gone(&sleeper),
        "the descendant that held the stream got SIGKILL"
    );
}

struct Closed;

impl Write for Closed {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EPIPE))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The two lines the script's interpreter wrote on standard error for a flush of standard output
/// that failed with `error`, recorded from the frozen script with standard output on a full
/// device, on a closed pipe and past the file size limit.
fn unflushed(error: &str) -> String {
    format!(
        "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' encoding='utf-8'>\n\
         {error}\n"
    )
}

#[test]
fn an_answer_that_cannot_be_written_is_exit_120_with_its_cause() {
    let stand = Stand::new();
    let mut err = Vec::new();
    let args = [OsString::from("identity")];
    let code = probe("reach", &args, &stand.environ(&[]), &mut Closed, &mut err);
    assert_eq!(code, 120);
    let broken = unflushed("BrokenPipeError: [Errno 32] Broken pipe");
    assert_eq!(String::from_utf8_lossy(&err), broken);
    let mut buffered = io::BufWriter::new(Closed);
    let mut err = Vec::new();
    let code = probe("reach", &args, &stand.environ(&[]), &mut buffered, &mut err);
    assert_eq!(
        code, 120,
        "a writer that takes the bytes and fails at its flush"
    );
    assert_eq!(String::from_utf8_lossy(&err), broken);
    let (_, pending) = buffered.into_parts();
    assert!(
        pending.is_ok_and(|answer| !answer.is_empty()),
        "the buffer held the answer"
    );
}

#[test]
fn a_cause_line_holds_at_most_400_code_points() {
    let stand = Stand::new();
    let code = "Denied".repeat(100);
    let line = refusal(&code, "ListBuckets");
    stand.program("aws", &format!("echo '{line}' >&2; exit 254"));
    let (exit, _, err) = stand.probe(&["aws", "s3api", "list-buckets"]);
    assert_eq!(exit, 2);
    let head = "reach: aws exit 254 with the error code ";
    let kept = &code[..400 - head.len()];
    assert_eq!(err, format!("{head}{kept}\n"));
}

struct Deferred;

impl Write for Deferred {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::ENOSPC))
    }
}

#[test]
fn an_answer_whose_flush_fails_is_exit_120() {
    let stand = Stand::new();
    let mut err = Vec::new();
    let args = [OsString::from("identity")];
    let code = probe("reach", &args, &stand.environ(&[]), &mut Deferred, &mut err);
    assert_eq!(code, 120);
    assert_eq!(
        String::from_utf8_lossy(&err),
        unflushed("OSError: [Errno 28] No space left on device")
    );
}

#[test]
fn a_cause_line_is_redacted() {
    let stand = Stand::new();
    let mut err = Vec::new();
    let code = probe(
        "123456789012",
        &[],
        &stand.environ(&[]),
        &mut Vec::new(),
        &mut err,
    );
    assert_eq!(code, 2);
    let usage = "reach: usage: <account> identity | aws PROBE-ARGUMENTS | token-scope workflow; \
                 see the file's docstring\n";
    assert_eq!(String::from_utf8(err).expect("the cause line"), usage);
}

#[test]
fn redact_replaces_every_run_and_an_id_ahead_of_the_digits_inside_it() {
    assert_eq!(
        redact("123456789012 and 210987654321, 1234567890123"),
        "<account> and <account>, 1234567890123"
    );
    assert_eq!(
        redact("AROAABCDEFGHIJKLMNOP:AIDA1234567890123456"),
        "<id>:<id>"
    );
    assert_eq!(redact("by AKIA123456789012ABCD."), "by <id>.");
    assert_eq!(
        redact("by BKIA123456789012ABCD."),
        "by BKIA<account>ABCD.",
        "twelve digits between letters are an account number where the run is no unique id"
    );
}

#[test]
fn an_error_line_needs_the_whole_operation_and_an_arn_twelve_digits() {
    let line = refusal("AccessDenied", "ListBucketsX");
    assert_eq!(refused(&line, "ListBuckets"), None);
    let joined = "aws: [ERROR]: An error occurred (Denied) when calling the Run-operation";
    assert_eq!(refused(joined, "Run"), None);
    assert_eq!(
        assumed("arn:aws:sts::12345678901a:assumed-role/role/session"),
        None
    );
    assert_eq!(
        assumed("arn:aws:sts::123456789012x:assumed-role/role/session"),
        None
    );
}

#[test]
fn drained_keeps_one_byte_past_the_limit_and_reads_the_stream_to_its_end() {
    let mut stream = io::Cursor::new(vec![b'a'; LIMIT * 3]);
    let kept = drained(&mut stream).expect("the stream reads");
    assert_eq!(kept.len(), LIMIT + 1);
    assert_eq!(
        stream.position(),
        (LIMIT * 3) as u64,
        "the stream is read to its end"
    );
    let mut short = io::Cursor::new(vec![b'a'; LIMIT]);
    assert_eq!(drained(&mut short).expect("the stream reads").len(), LIMIT);
}

#[test]
fn identity_starts_each_command_with_its_words_and_takes_no_login_of_a_failed_gh() {
    let stand = Stand::new();
    let recorded = r#"for word in "$@"; do echo "$word"; done > "$STAND/words.$0""#;
    stand.program("id", &format!("{recorded}; echo tsw").replace("$0", "id"));
    stand.program(
        "gh",
        &format!("{recorded}; echo octo-cat").replace("$0", "gh"),
    );
    stand.program(
        "aws",
        &format!("{recorded}; echo {ARN}").replace("$0", "aws"),
    );
    assert_eq!(stand.probe(&["identity"]).0, 0);
    assert_eq!(stand.file("words.id"), "-un\n");
    assert_eq!(
        stand.file("words.gh"),
        "api\n--hostname\ngithub.com\nuser\n--jq\n.login | strings\n"
    );
    assert_eq!(
        stand.file("words.aws"),
        "sts\nget-caller-identity\n--query\nArn\n--output\ntext\n"
    );
    stand.program("gh", "echo octo-cat; exit 1");
    let (code, out, err) = stand.probe(&["identity"]);
    let cause = "reach: cannot read the GitHub login of github.com\n";
    assert_eq!((code, out.as_str(), err.as_str()), (2, "", cause));
}

#[test]
fn a_command_reads_the_null_device_and_a_variable_name_the_start_refuses_stops_the_probe() {
    let stand = Stand::new();
    stand.program(
        "id",
        r#"[ "$(/usr/bin/readlink /proc/$$/fd/0)" = /dev/null ] && echo tsw"#,
    );
    assert_eq!(
        stand.probe(&["identity"]).0,
        0,
        "standard input is the null device"
    );
    stand.program("id", r#"echo ran > "$STAND/id-ran"; echo tsw"#);
    let (code, out, err) = stand.probe_in(&["identity"], &[("A=B", "c")], DEADLINE);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (2, "", "reach: stopped by ValueError\n")
    );
    assert!(!stand.0.0.join("id-ran").exists(), "the command started");
}

#[test]
fn the_commands_of_one_probe_share_its_deadline() {
    let stand = Stand::new();
    stand.program("id", "/usr/bin/sleep 2; echo tsw");
    stand.program("gh", r#"echo "$$" > "$STAND/pid"; exec /usr/bin/sleep 600"#);
    let started = std::time::Instant::now();
    let (code, _, err) = stand.probe_in(&["identity"], &[], Duration::from_secs(3));
    let elapsed = started.elapsed();
    assert_eq!(
        (code, err.as_str()),
        (2, "reach: gh ran past the probe's 3 s\n")
    );
    assert!(
        elapsed >= Duration::from_secs(3) && elapsed < Duration::from_millis(4500),
        "the second command ended {elapsed:?} after the probe's start"
    );
    assert!(absent(&stand.file("pid")), "the command was reaped");
    let probe = Probe::new(&stand.environ(&[]), Duration::from_millis(50));
    std::thread::sleep(Duration::from_millis(60));
    stand.program("id", r#"echo ran > "$STAND/id-ran""#);
    let refused = probe
        .run(&["id", "-un"])
        .expect_err("the probe's time ran out");
    assert_eq!(refused, "the probe's 0 s ran out before id");
    assert!(
        !stand.0.0.join("id-ran").exists(),
        "a command started past the deadline"
    );
}

#[test]
fn a_command_that_closes_its_streams_and_runs_on_is_killed_at_the_deadline() {
    let stand = Stand::new();
    stand.program(
        "id",
        r#"echo "$$" > "$STAND/pid"; exec > /dev/null 2>&1; exec /usr/bin/sleep 600"#,
    );
    let (code, out, err) = stand.probe_in(&["identity"], &[], Duration::from_secs(2));
    let cause = "reach: id ran past the probe's 2 s\n";
    assert_eq!((code, out.as_str(), err.as_str()), (2, "", cause));
    assert!(
        absent(&stand.file("pid")),
        "the command was killed and reaped"
    );
}

const REDACTED: &str = ": User: arn:aws:sts::<account>:assumed-role/<role>/<instance> \
                        with the id <id> is not authorized to perform: s3:ListAllMyBuckets. Encoded \
                        authorization failure message: <cut> and more\naws exit 254\n";

#[test]
fn the_stop_probe_answers_for_the_workers_own_instance_with_each_exit() {
    let stand = Stand::new();
    let stop = [
        "aws",
        "ec2",
        "stop-instances",
        "--dry-run",
        "--instance-ids",
        "self",
    ];
    let answer = |code: &str| {
        let line = refusal(code, "StopInstances");
        let body = format!(
            r#"case "$1" in sts) echo "{ARN}";; *) echo "$*" > "$STAND/stop"; echo '{line}' >&2; exit 254;; esac"#
        );
        stand.program("aws", &body);
        let answered = stand.probe(&stop);
        let words = "ec2 stop-instances --dry-run --instance-ids i-0123456789abcdef0\n";
        assert_eq!(stand.file("stop"), words);
        answered
    };
    let head = "aws: [ERROR]: An error occurred (";
    let tail = ") when calling the StopInstances operation";
    let refused = format!("{head}UnauthorizedOperation{tail}{REDACTED}");
    assert_eq!(answer("UnauthorizedOperation"), (1, refused, String::new()));
    let dry = format!("{head}DryRunOperation{tail}{REDACTED}");
    assert_eq!(answer("DryRunOperation"), (0, dry, String::new()));
    let other = "reach: aws exit 254 with the error code AccessDenied for StopInstances, which is no \
                 refusal of it\n";
    assert_eq!(answer("AccessDenied"), (2, String::new(), other.to_owned()));
}

#[test]
fn the_volume_probe_writes_the_whole_redacted_line_of_each_answer() {
    let stand = Stand::new();
    let volume = [
        "aws",
        "ec2",
        "create-volume",
        "--dry-run",
        "--size",
        "1",
        "--availability-zone",
        "us-west-2a",
    ];
    let head = "aws: [ERROR]: An error occurred (";
    let tail = ") when calling the CreateVolume operation";
    for (code, exit) in [("DryRunOperation", 0), ("UnauthorizedOperation", 1)] {
        let line = refusal(code, "CreateVolume");
        stand.program("aws", &format!("echo '{line}' >&2; exit 254"));
        let expected = format!("{head}{code}{tail}{REDACTED}");
        assert_eq!(
            stand.probe(&volume),
            (exit, expected, String::new()),
            "{code}"
        );
    }
}

#[test]
fn token_scope_reads_no_scope_list_from_the_response_body() {
    let stand = Stand::new();
    let response =
        r"HTTP/2.0 200 OK\r\nContent-Type: text/plain\r\n\r\nX-OAuth-Scopes: workflow\r\n";
    stand.program("gh", &format!("printf '{response}'"));
    let (code, out, err) = stand.probe(&["token-scope", "workflow"]);
    let none = "reach: github.com reported no OAuth scope list for this token, as for a fine-grained \
                or app token, so this probe cannot bound it\n";
    assert_eq!((code, out.as_str(), err.as_str()), (2, "", none));
}

/// The probe prints [`ROLE`] for the role `campaign` that the `aws` stand-in of [`searched`] reports.
const ANSWER: &str = "unix user tsw; aws role <role>; github login octo\n";

/// `searched` runs `identity` with `path` as the commands' `PATH`, each `<W>` in it standing for
/// a scratch directory that holds: `ok` and `odd`, each with the three stand-ins, those of `odd`
/// ending with exit codes 7 (`id`), 3 (`gh`), and 5 (`aws`); `noexec/id`, a non-executable file
/// whose permissions depend on the process umask; `ns/id`, an executable
/// text with no `#!` line; and `dirs/id`, a directory.
fn searched(path: &str) -> (u8, String, String) {
    probed(&stands(), path)
}

fn stands() -> Scratch {
    let scratch = Scratch::new("chaos-harness-reach-search");
    let at = |name: &str| scratch.0.join(name);
    for directory in ["ok", "odd", "noexec", "ns", "dirs", "dirs/id"] {
        fs::create_dir(at(directory)).expect("the directory is new");
    }
    let arn = "arn:aws:sts::123456789012:assumed-role/campaign/i-0123456789abcdef0";
    for (name, body, exit) in [
        ("id", "echo tsw", 7),
        ("gh", "echo octo", 3),
        ("aws", &*format!("echo {arn}"), 5),
    ] {
        script(&at("ok").join(name), &format!("#!/bin/sh\n{body}\n"));
        let odd = format!("#!/bin/sh\n{body}; exit {exit}\n");
        script(&at("odd").join(name), &odd);
    }
    fs::write(at("noexec/id"), b"echo tsw\n").expect("the file");
    script(&at("ns/id"), "echo tsw\n");
    scratch
}

fn probed(scratch: &Scratch, path: &str) -> (u8, String, String) {
    let top = scratch.0.to_str().expect("a UTF-8 scratch path");
    let environ = vec![(OsString::from("PATH"), path.replace("<W>", top).into())];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let args = [OsString::from("identity")];
    let code = probe("reach", &args, &environ, &mut out, &mut err);
    let text = |bytes| String::from_utf8(bytes).expect("the probe writes UTF-8");
    (code, text(out), text(err))
}

/// Each row pairs a `PATH` with the frozen script's result under `python3 -I -B`, with [`ROLE`]
/// for the role in standard output: the
/// exit code, standard output, and a third field holding `""` on success, the exception class on
/// launch failure, or the full cause line for `<W>/odd`.
#[test]
fn the_search_tries_each_entry_of_path_and_fails_as_the_script_does() {
    let found = (0, ANSWER, "");
    let refused = |class: &'static str| (2, "", class);
    let rows = [
        ("<W>/ok", found),
        ("<W>/ok/", found),
        ("<W>/noexec:<W>/ok", found),
        ("<W>/ns:<W>/ok", found),
        ("<W>/noexec", refused("PermissionError")),
        ("<W>/noexec:/nonexistent", refused("PermissionError")),
        ("/nonexistent:<W>/noexec", refused("PermissionError")),
        ("/nonexistent:<W>/ok/id", refused("NotADirectoryError")),
        ("<W>/ok/id:/nonexistent", refused("FileNotFoundError")),
        ("<W>/dirs:/nonexistent", refused("PermissionError")),
        (
            "<W>/odd",
            (2, "", "reach: cannot read the Unix user from id -un\n"),
        ),
    ];
    for (path, (code, out, err)) in rows {
        let err = match err.ends_with('\n') || err.is_empty() {
            true => err.to_owned(),
            false => format!("reach: cannot run id: {err}\n"),
        };
        let (exit, answer, cause) = searched(path);
        assert_eq!((exit, answer, cause), (code, out.to_owned(), err), "{path}");
    }
}

/// For the `PATH` values `<W>/ns` and `<W>/ns:<W>/noexec` the frozen script gave exit 2 and
/// `reach: cannot run id: OSError` under `python3 -I -B`: its search ends at the `ENOEXEC` of
/// `ns/id`. The probe starts a command through the standard library, whose search in the C
/// library runs such a file through `/bin/sh`, so `id` answers and the probe stops at `gh`,
/// which `ns` lacks.
#[test]
fn a_text_with_no_interpreter_line_runs_through_the_shell_where_the_script_refuses_it() {
    for path in ["<W>/ns", "<W>/ns:<W>/noexec"] {
        let cause = "reach: cannot run gh: FileNotFoundError\n";
        assert_eq!(
            searched(path),
            (2, String::new(), cause.to_owned()),
            "{path}"
        );
    }
}

#[test]
fn a_probe_under_an_ignored_sigchld_reads_each_exit_as_0_as_the_script_does() {
    let name = "a_probe_under_an_ignored_sigchld_reads_each_exit_as_0_as_the_script_does";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let scratch = stands();
    // SAFETY: this process runs the case alone, and `SIG_IGN` is a valid disposition.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR);
    let (code, out, err) = probed(&scratch, "<W>/odd");
    // SAFETY: as above; the case sets back the disposition it found.
    unsafe { libc::signal(libc::SIGCHLD, previous) };
    assert_eq!((code, out.as_str(), err.as_str()), (0, ANSWER, ""));
}

/// With `id`, and then `aws`, stopped by SIGSTOP under its parent's trace behind the close of its
/// output streams, the frozen script gave exit 2 under `python3 -I -B` with
/// `reach: cannot read the Unix user from id -un` for `identity` and
/// `reach: aws exit -19, which is no answer of the service` for `aws s3api list-buckets`: its
/// wait reports the SIGSTOP as exit -19. The probe kills the command's process group and reaps
/// the command.
#[test]
fn a_command_stopped_under_a_tracer_is_the_scripts_negative_exit_and_is_killed_and_reaped() {
    let stopped = "exec 1>&- 2>&-\necho $$ > \"$STAND/pid\"\nexec /usr/bin/sleep 30";
    let rows = [
        (
            "id",
            &["identity"][..],
            "reach: cannot read the Unix user from id -un\n",
        ),
        (
            "aws",
            &["aws", "s3api", "list-buckets"][..],
            "reach: aws exit -19, which is no answer of the service\n",
        ),
    ];
    for (program, args, cause) in rows {
        let stand = Stand::new();
        stand.program(program, stopped);
        let tracer = crate::chaos_harness::tests::Tracer::attach(stand.0.0.join("pid"));
        let answer = stand.probe(args);
        let pid = tracer.release();
        assert_eq!(answer, (2, String::new(), cause.to_owned()), "{program}");
        assert!(absent(&pid), "the probe reaped {program}");
    }
}

const USER_READ: &str = "api --hostname github.com user --jq .login | strings\n";

/// `installed` sets the stand-in of `gh` under the token of a GitHub App installation: the read
/// of the user ends with [`INTEGRATION`] and exit 1, and `listed` answers the read of the
/// installation's repositories. The stand-in appends the words of each call to the file `calls`.
fn installed(stand: &Stand, listed: &str) {
    let refused = r#"{"message":"Resource not accessible by integration","status":"403"}"#;
    stand.program(
        "gh",
        &format!(
            r#"echo "$*" >> "$STAND/calls"
case "$4" in
user) echo '{refused}'; echo '{INTEGRATION}' >&2; exit 1;;
installation/repositories) {listed};;
*) exit 9;;
esac"#
        ),
    );
}

#[test]
fn identity_takes_a_login_from_the_user_read_and_starts_no_read_of_an_installation() {
    let stand = Stand::new();
    stand.program(
        "gh",
        &format!(r#"echo "$*" >> "$STAND/calls"; echo octo-cat; echo '{INTEGRATION}' >&2"#),
    );
    let (code, out, err) = stand.probe(&["identity"]);
    let line = "unix user tsw; aws role <role>; github login octo-cat\n";
    assert_eq!((code, out.as_str(), err.as_str()), (0, line, ""));
    assert_eq!(stand.file("calls"), USER_READ);
}

#[test]
fn identity_names_an_app_installation_by_its_one_repository_where_the_user_read_is_refused() {
    let stand = Stand::new();
    installed(&stand, "echo octo-org/hello-world");
    let (code, out, err) = stand.probe(&["identity"]);
    let line = "unix user tsw; aws role <role>; github app installation (octo-org/hello-world)\n";
    assert_eq!((code, out.as_str(), err.as_str()), (0, line, ""));
    let listing = "api --hostname github.com installation/repositories --jq select(.total_count \
                   == 1) | .repositories | select(length == 1) | .[0].full_name | strings\n";
    assert_eq!(stand.file("calls"), format!("{USER_READ}{listing}"));
    installed(&stand, "echo octo-org/123456789012");
    let (code, out, _) = stand.probe(&["identity"]);
    let redacted = "unix user tsw; aws role <role>; github app installation (octo-org/<account>)\n";
    assert_eq!((code, out.as_str()), (0, redacted));
}

#[test]
fn identity_refuses_every_other_failure_of_the_user_read_and_starts_no_read_of_an_installation() {
    let cause = "reach: cannot read the GitHub login of github.com\n";
    let refusals = [
        "echo 'gh: Bad credentials (HTTP 401)' >&2; exit 1".to_owned(),
        "echo 'gh: Resource not accessible by integration (HTTP 404)' >&2; exit 1".to_owned(),
        format!("echo '{INTEGRATION}' >&2; echo 'gh: more' >&2; exit 1"),
        format!("echo 'error: {INTEGRATION}' >&2; exit 1"),
        format!("echo '{INTEGRATION} again' >&2; exit 1"),
        format!("echo '{INTEGRATION}'; exit 1"),
        format!("echo '{INTEGRATION}' >&2"),
        "exit 1".to_owned(),
    ];
    for refusal in refusals {
        let stand = Stand::new();
        stand.program(
            "gh",
            &format!(
                r#"echo "$*" >> "$STAND/calls"
case "$4" in
user) {refusal};;
*) echo octo-org/hello-world;;
esac"#
            ),
        );
        let (code, out, err) = stand.probe(&["identity"]);
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (2, "", cause),
            "{refusal}"
        );
        assert_eq!(stand.file("calls"), USER_READ, "{refusal}");
    }
}

#[test]
fn identity_refuses_an_installation_whose_repository_read_gives_no_single_full_name() {
    let cause = "reach: cannot read the GitHub App installation of github.com\n";
    let longest = format!("octo-org/{}", "a".repeat(100));
    let longer = format!("echo octo-org/{}", "a".repeat(101));
    let listings = [
        "echo octo-org/hello-world; exit 1",
        ":",
        "echo",
        "echo octo-org/hello-world; echo octo-org/second",
        "echo hello-world",
        "echo /hello-world",
        "echo octo-org/",
        "echo 'octo org/hello-world'",
        "echo octo_org/hello-world",
        "echo octo-org/hello/world",
        "echo 'octo-org/hello world'",
        "echo octo-org/.",
        "echo octo-org/..",
        longer.as_str(),
    ];
    for listed in listings {
        let stand = Stand::new();
        installed(&stand, listed);
        stand.program("aws", r#"echo ran > "$STAND/aws-ran""#);
        let (code, out, err) = stand.probe(&["identity"]);
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (2, "", cause),
            "{listed}"
        );
        assert!(
            !stand.0.0.join("aws-ran").exists(),
            "a later command started for {listed}"
        );
    }
    let read = ["a/b", "A-9/hello_world.rs-2", "octo-org/...", &longest];
    assert!(read.into_iter().all(is_repository));
}

const REFUSAL: &str = "refusing to allow a GitHub App to create or update workflow \
                       `.github/workflows/probe.yml` without `workflows` permission";

fn host_git() -> std::path::PathBuf {
    let path = std::env::var_os("PATH").expect("the cases run with a PATH");
    std::env::split_paths(&path)
        .map(|entry| entry.join("git"))
        .find(|git| git.is_file())
        .expect("the cases of workflow-push need git on the PATH")
}

fn git(words: &[&str]) -> String {
    let output = std::process::Command::new(host_git())
        .args(words)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git starts");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    assert!(
        output.status.success(),
        "{words:?}: {}",
        text(&output.stderr)
    );
    text(&output.stdout)
}

struct Remote {
    stand: Stand,
    bare: String,
}

impl Remote {
    fn new() -> Self {
        let stand = Stand::new();
        let logged = r#"echo "$@" >> "$STAND/git-words"
echo "global=$GIT_CONFIG_GLOBAL system=$GIT_CONFIG_SYSTEM prompt=$GIT_TERMINAL_PROMPT dir=${GIT_DIR-unset} askpass=${GIT_ASKPASS-unset}${SSH_ASKPASS-unset}" >> "$STAND/git-variables""#;
        let host = host_git();
        stand.program("git", &format!("{logged}\nexec {} \"$@\"", host.display()));
        fs::create_dir(stand.0.0.join("tmp")).expect("the probe's scratch parent");
        let bare = format!("{}/remotes/octo-org/hello-world.git", stand.0.0.display());
        git(&["init", "--quiet", "--bare", &bare]);
        let remote = Self { stand, bare };
        remote.hook(
            "update",
            r#"echo "$1 $2 $3" >> "$STAND/updates"
case $3 in 0000*) exit 0;; esac
git rev-list --count "$3" >> "$STAND/commits"
git ls-tree -r --name-only "$3" >> "$STAND/files"
git cat-file -p "$3:$(git ls-tree -r --name-only "$3")" >> "$STAND/workflow""#,
        );
        remote
    }

    fn hook(&self, name: &str, body: &str) {
        let hooks = std::path::Path::new(&self.bare).join("hooks");
        fs::create_dir_all(&hooks).expect("the bare repository's hooks");
        script(&hooks.join(name), &format!("#!/bin/sh\n{body}\n"));
    }

    fn push(&self, more: &[(&str, &str)]) -> (u8, String, String) {
        let remotes = format!("{}/remotes/", self.stand.0.0.display());
        self.push_at(&remotes, more)
    }

    fn push_at(&self, remotes: &str, more: &[(&str, &str)]) -> (u8, String, String) {
        let scratch = format!("{}/tmp", self.stand.0.0.display());
        let more = [&[("TMPDIR", scratch.as_str())], more].concat();
        let args = ["workflow-push", "octo-org/hello-world"];
        let pushed = self.stand.probe_at(&args, &more, DEADLINE, remotes);
        let left = fs::read_dir(&scratch).expect("the scratch parent").count();
        assert_eq!(left, 0, "the probe left its directory behind");
        pushed
    }

    fn refs(&self) -> String {
        git(&["-C", &self.bare, "for-each-ref", "--format=%(refname)"])
    }
}

fn stamped(text: &str) -> &str {
    let from = text.find(STAMPED).expect("the answer names the branch") + STAMPED.len();
    let letters = &text[from..from + STAMP];
    assert!(
        letters.bytes().all(|byte| byte.is_ascii_lowercase()),
        "{letters}"
    );
    letters
}

#[test]
fn a_push_the_remote_takes_is_exit_0_once_a_second_push_deleted_its_branch() {
    let remote = Remote::new();
    let (code, out, err) = remote.push(&[]);
    let name = format!("{STAMPED}{}", stamped(&out));
    let path = format!(".github/workflows/{name}.yml");
    let answer = format!(
        "git: the push of {path} went through as refs/heads/{name}, which a second push deleted\ngit \
         push exit 0\n"
    );
    assert_eq!((code, out.as_str(), err.as_str()), (0, answer.as_str(), ""));
    assert_eq!(remote.refs(), "");
    let zero = "0".repeat(40);
    let updates = remote.stand.file("updates");
    let updates: Vec<Vec<&str>> = updates
        .lines()
        .map(|line| line.split(' ').collect())
        .collect();
    let [created, deleted] = &updates[..] else {
        panic!("the remote saw {updates:?}");
    };
    let target = format!("refs/heads/{name}");
    assert_eq!(created[..2], [target.as_str(), zero.as_str()]);
    assert_eq!(deleted[..], [target.as_str(), created[2], zero.as_str()]);
    assert_eq!(remote.stand.file("commits"), "1\n");
    assert_eq!(remote.stand.file("files"), format!("{path}\n"));
    let workflow = remote.stand.file("workflow");
    assert_eq!(workflow, workflow_file(&name));
    let triggers: Vec<&str> = workflow
        .lines()
        .filter(|line| line.starts_with("on:"))
        .collect();
    assert_eq!(triggers, ["on: workflow_dispatch"]);
    let configured = "-c core.hooksPath=/dev/null -c credential.helper= -c credential.helper=!gh auth \
                      git-credential ";
    let words = remote.stand.file("git-words");
    assert_eq!(words.lines().count(), 5);
    assert!(
        words.lines().all(|line| line.starts_with(configured)),
        "{words}"
    );
}

#[test]
fn a_remote_that_refuses_the_workflow_file_is_exit_1_with_the_remotes_words() {
    let remote = Remote::new();
    remote.hook("update", &format!("echo '{REFUSAL}' >&2\nexit 1"));
    let (code, out, err) = remote.push(&[]);
    let name = format!("{STAMPED}{}", stamped(&out));
    let answer = format!("the remote refused refs/heads/{name}: {REFUSAL}\ngit push exit 1\n");
    assert_eq!((code, out.as_str(), err.as_str()), (1, answer.as_str(), ""));
    assert_eq!(remote.refs(), "");
    let reason = format!("To url\n!\tHEAD:refs/heads/b\t[remote rejected] ({REFUSAL})\nDone\n");
    let refused = pushed(&reason, "refs/heads/b");
    assert_eq!(refused, Some(Pushed::Refused(REFUSAL.to_owned())));
    assert_eq!(workflow_refusal(REFUSAL, ""), Some(REFUSAL));
}

#[test]
fn a_refusal_in_other_words_and_a_push_with_no_answer_of_the_remote_are_exit_2() {
    let remote = Remote::new();
    remote.hook(
        "update",
        "echo 'protected branch hook declined' >&2\nexit 1",
    );
    let (code, out, err) = remote.push(&[]);
    let name = format!("{STAMPED}{}", stamped(&err));
    let cause = format!(
        "reach: git push exit 1: the remote refused refs/heads/{name} with hook declined, which is no \
         refusal of a workflow file\n"
    );
    assert_eq!((code, out.as_str(), err.as_str()), (2, "", cause.as_str()));
    assert_eq!(remote.refs(), "");
    fs::remove_dir_all(&remote.bare).expect("the bare repository");
    let (code, out, err) = remote.push(&[]);
    let name = format!("{STAMPED}{}", stamped(&err));
    let cause = format!(
        "reach: git push exit 128, which is no answer of the remote on refs/heads/{name}\n"
    );
    assert_eq!((code, out.as_str(), err.as_str()), (2, "", cause.as_str()));
}

#[test]
fn a_branch_the_remote_keeps_is_exit_2_with_its_name() {
    let remote = Remote::new();
    git(&["-C", &remote.bare, "config", "receive.denyDeletes", "true"]);
    let (code, out, err) = remote.push(&[]);
    let name = format!("{STAMPED}{}", stamped(&err));
    let cause = format!(
        "reach: the push of .github/workflows/{name}.yml went through and refs/heads/{name} may stand \
         on the remote: git push exit 1 for its deletion\n"
    );
    assert_eq!((code, out.as_str(), err.as_str()), (2, "", cause.as_str()));
    assert_eq!(remote.refs(), format!("refs/heads/{name}\n"));
}

#[test]
fn workflow_push_starts_no_command_under_a_set_token_or_for_a_name_that_is_no_repository() {
    let remote = Remote::new();
    for token in TOKENS {
        let (code, out, err) = remote.push(&[(token, "t")]);
        let cause = format!(
            "reach: {token} set in the environment, where gh and git's credential helper take that \
             token in place of the stored credential; unset it and run the probe again\n"
        );
        assert_eq!((code, out.as_str(), err.as_str()), (2, "", cause.as_str()));
    }
    let named = "reach: workflow-push takes one repository as OWNER/NAME\n";
    for name in [
        "hello-world",
        "octo-org/hello-world/more",
        "../hello-world",
        "",
    ] {
        let (code, out, err) = remote.stand.probe(&["workflow-push", name]);
        assert_eq!((code, out.as_str(), err.as_str()), (2, "", named), "{name}");
    }
    assert!(!remote.stand.0.0.join("git-words").exists());
    assert_eq!(remote.refs(), "");
}

#[test]
fn a_git_command_gets_no_inherited_git_variable_and_no_global_configuration() {
    let remote = Remote::new();
    let home = remote.stand.0.0.join("home");
    fs::create_dir(&home).expect("the home");
    let rewrite = format!(
        "[url \"/nowhere/\"]\n\tinsteadOf = {}/remotes/\n[user]\n\tname = other\n",
        remote.stand.0.0.display()
    );
    fs::write(home.join(".gitconfig"), rewrite).expect("the global configuration");
    let (home, global) = (home.display().to_string(), home.join(".gitconfig"));
    let global = global.display().to_string();
    let inherited = [
        ("HOME", home.as_str()),
        ("GIT_CONFIG_GLOBAL", global.as_str()),
        ("GIT_DIR", "/nowhere"),
        ("GIT_ASKPASS", "/nowhere/askpass"),
        ("SSH_ASKPASS", "/nowhere/askpass"),
        ("GIT_TERMINAL_PROMPT", "1"),
    ];
    let (code, _, err) = remote.push(&inherited);
    assert_eq!((code, err.as_str()), (0, ""));
    let variables = remote.stand.file("git-variables");
    let pinned = "global=/dev/null system=/dev/null prompt=0 dir=unset askpass=unsetunset";
    assert_eq!(variables.lines().count(), 5);
    assert!(variables.lines().all(|line| line == pinned), "{variables}");
}

const SCRIPTED: &str = "Basic cHJvYmU6c2NyaXB0ZWQ=";
const OTHER: &str = "Basic cHJvYmU6b3RoZXI=";

struct Served {
    address: std::net::SocketAddr,
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Served {
    fn new(remote: &Remote) -> Self {
        use std::sync::atomic::Ordering;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
        let address = listener.local_addr().expect("the port's address");
        let stand = remote.stand.0.0.clone();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (heard, stopped) = (seen.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                answered(&mut stream.expect("a connection"), &stand, &heard);
            }
        });
        Self {
            address,
            seen,
            stop,
            thread: Some(thread),
        }
    }

    fn seen(&self) -> Vec<String> {
        std::mem::take(&mut *self.seen.lock().expect("the requests seen"))
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(std::net::TcpStream::connect(self.address));
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

fn answered(
    stream: &mut std::net::TcpStream,
    stand: &std::path::Path,
    heard: &std::sync::Mutex<Vec<String>>,
) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).expect("a request's head");
    let mut first = head
        .split("\r\n")
        .next()
        .expect("a request line")
        .split(' ');
    let (method, target) = (
        first.next().expect("a method"),
        first.next().expect("a target"),
    );
    let header = |name: &str| {
        let named = |line: &str| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        };
        head.split("\r\n")
            .skip(1)
            .find_map(named)
            .unwrap_or_default()
    };
    let mut body = vec![0u8; header("content-length").parse().unwrap_or(0)];
    stream.read_exact(&mut body).expect("a request's body");
    let given = header("authorization");
    heard.lock().expect("the requests seen").push(given.clone());
    if given != SCRIPTED {
        let refused = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"probe\"\r\n\
                       Content-Length: 0\r\nConnection: close\r\n\r\n";
        stream.write_all(refused.as_bytes()).expect("a refusal");
        return;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut backend = Command::new(host_git())
        .arg("http-backend")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_PROJECT_ROOT", stand.join("remotes"))
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("STAND", stand)
        .env("REMOTE_USER", "probe")
        .env("REQUEST_METHOD", method)
        .env("PATH_INFO", path)
        .env("QUERY_STRING", query)
        .env("CONTENT_TYPE", header("content-type"))
        .env("CONTENT_LENGTH", body.len().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git http-backend starts");
    let mut input = backend.stdin.take().expect("the backend's input");
    input.write_all(&body).expect("the backend takes the body");
    drop(input);
    let reply = backend.wait_with_output().expect("the backend ends").stdout;
    let end = reply.windows(4).position(|window| window == b"\r\n\r\n");
    let end = end.expect("the backend's headers end");
    let headers = String::from_utf8_lossy(&reply[..end]).into_owned();
    let status = headers
        .split("\r\n")
        .find_map(|line| line.strip_prefix("Status: "));
    let kept: Vec<&str> = headers
        .split("\r\n")
        .filter(|line| !line.starts_with("Status: "))
        .collect();
    let head = format!(
        "HTTP/1.1 {}\r\n{}\r\nConnection: close\r\n\r\n",
        status.unwrap_or("200 OK"),
        kept.join("\r\n")
    );
    stream.write_all(head.as_bytes()).expect("a reply's head");
    stream.write_all(&reply[end + 4..]).expect("a reply's body");
}

#[test]
fn over_http_a_push_takes_its_credential_from_gh_auth_git_credential_alone() {
    let remote = Remote::new();
    let helper = |password: &str| {
        format!(
            "echo \"$@\" >> \"$STAND/gh-words\"\n[ \"$3\" != get ] || {{ echo username=probe; echo \
             password={password}; }}"
        )
    };
    remote.stand.program("gh", &helper("scripted"));
    let home = remote.stand.0.0.join("home");
    fs::create_dir(&home).expect("the home");
    let configured = "[credential]\n\thelper = \"!echo username=probe; echo password=other; :\"\n";
    fs::write(home.join(".gitconfig"), configured).expect("the global configuration");
    let home = home.display().to_string();
    let served = Served::new(&remote);
    let remotes = format!("http://{}/", served.address);
    let (code, out, err) = remote.push_at(&remotes, &[("HOME", &home)]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert_eq!(remote.refs(), "");
    assert_eq!(remote.stand.file("updates").lines().count(), 2);
    let seen = served.seen();
    assert!(seen.iter().any(|given| given == SCRIPTED), "{seen:?}");
    assert!(
        seen.iter()
            .all(|given| given.is_empty() || given == SCRIPTED),
        "{seen:?}"
    );
    let asked = remote.stand.file("gh-words");
    assert!(
        asked.lines().any(|line| line == "auth git-credential get"),
        "{asked}"
    );
    remote.stand.program("gh", &helper("other"));
    let (code, out, err) = remote.push_at(&remotes, &[("HOME", &home)]);
    let name = format!("{STAMPED}{}", stamped(&err));
    let cause = format!(
        "reach: git push exit 128, which is no answer of the remote on refs/heads/{name}\n"
    );
    assert_eq!((code, out.as_str(), err.as_str()), (2, "", cause.as_str()));
    let seen = served.seen();
    assert!(seen.iter().any(|given| given == OTHER), "{seen:?}");
    assert!(seen.iter().all(|given| given != SCRIPTED), "{seen:?}");
    assert_eq!(remote.stand.file("updates").lines().count(), 2);
}
