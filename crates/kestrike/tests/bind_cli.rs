//! `kestrike-bind` validates its arguments before any effect. These tests
//! spawn the built binary through `CARGO_BIN_EXE_kestrike-bind`.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::process::{Command, Output};

#[path = "../src/scratch.rs"]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
mod local_fs;

fn scratch(name: &str) -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    scratch::own_dir(
        &scratch::temp_base(owner),
        &format!("bind-cli-{name}"),
        0o700,
    )
}

fn bind(args: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kestrike-bind"))
        .env_clear()
        .args(args)
        .output()
        .unwrap()
}

/// `--release` accepts `--other-state-dir`: the request passes argument
/// validation and stops at a later check with status 1 rather than usage
/// status 2: the privilege check, or behind it the release's check that its
/// state directory, which this case leaves absent, exists.
#[test]
fn release_accepts_other_owners_state_directories() {
    let dir = scratch("release-others");
    let (own, other) = (dir.join("own"), dir.join("other"));
    let output = bind(&[
        "--release".as_ref(),
        "--state-dir".as_ref(),
        own.as_os_str(),
        "--other-state-dir".as_ref(),
        other.as_os_str(),
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(!stderr.contains("choose one action"), "{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// Every invalid request exits 2 with the usage line before the privilege
/// check, so the isolated state directory it names stays absent and the
/// process exits ahead of every kernel and metadata step: a bind with a
/// volume or an ENI but no manifest, a release with a volume, an ENI, a
/// manifest, `--allow-no-iommu` or a peer, a missing
/// action, an ENI without peers or peers without an ENI, a missing value
/// for a path or textual option, an unknown option, a non-UTF-8 option name,
/// volume, ENI or peer, a volume, ENI or peer outside its grammar, and a
/// single-valued option given twice. Every case names the isolated state
/// directory first, so every case runs against that directory.
#[test]
fn every_invalid_request_exits_with_usage_before_any_effect() {
    let dir = scratch("invalid");
    let state = dir.join("state");
    let manifest = dir.join("manifest.json");
    let non_utf8 = OsStr::from_bytes(b"\xff");
    let common: [&OsStr; 2] = ["--state-dir".as_ref(), state.as_os_str()];
    let cases: Vec<Vec<&OsStr>> = vec![
        vec!["--volume".as_ref(), "vol-0123456789abcdef0".as_ref()],
        vec![
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
        ],
        vec!["--release".as_ref(), "--allow-no-iommu".as_ref()],
        vec![
            "--release".as_ref(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec!["--release".as_ref(), "--peer".as_ref(), "10.0.0.2".as_ref()],
        vec![],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec!["--release".as_ref(), "--other-state-dir".as_ref()],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
        ],
        vec![
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--wc-manifest".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "foo".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "--release".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-xyz".as_ref(),
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--volume".as_ref(),
            "vol-0fedcba9876543210".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec!["--release".as_ref(), "--bogus".as_ref()],
        vec!["--release".as_ref(), non_utf8],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            non_utf8,
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            non_utf8,
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            non_utf8,
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            "not-an-address".as_ref(),
        ],
    ];
    for case in cases {
        let args: Vec<&OsStr> = common.iter().copied().chain(case.iter().copied()).collect();
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case:?}: {stderr}");
        assert!(
            stderr.contains("; give --wc-manifest"),
            "{case:?}: {stderr}"
        );
        assert!(!state.exists(), "{case:?} created the state directory");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A request whose words do not go together opens its line with the word at fault, ahead of the usage: a
/// release names each word of a bind that stands beside it, in the usage's order, an ENI with no peer and a
/// peer with no ENI each name the word they lack, and a kind or a serial with no volume names the volume. Only
/// a request that names no action is told to choose one. A tool that answers each of these requests with the
/// same words fails here.
#[test]
fn a_request_whose_words_do_not_go_together_names_the_word_at_fault() {
    const VOLUME: &str = "vol-0123456789abcdef0";
    const ENI: &str = "eni-0123456789abcdef0";
    let dir = scratch("faults");
    let state = dir.join("state");
    let cases: [(&[&str], &str); 16] = [
        (
            &["--release", "--wc-manifest", "m"],
            "--release takes no --wc-manifest",
        ),
        (
            &["--release", "--volume", VOLUME],
            "--release takes no --volume",
        ),
        (
            &[
                "--release",
                "--wc-manifest",
                "m",
                "--kind",
                "ebs",
                "--volume",
                VOLUME,
            ],
            "--release takes no --volume, --kind or --wc-manifest",
        ),
        (
            &["--release", "--peer", "10.0.0.2", "--eni", ENI],
            "--release takes no --eni or --peer",
        ),
        (
            &["--release", "--peer", "10.0.0.2"],
            "--release takes no --peer",
        ),
        (
            &["--release", "--allow-no-iommu"],
            "--release takes no --allow-no-iommu",
        ),
        (&["--release", "--kind", "ebs"], "--release takes no --kind"),
        (
            &["--release", "--serial", "AWS1"],
            "--release takes no --serial",
        ),
        (
            &["--wc-manifest", "m", "--eni", ENI],
            "--eni needs at least one --peer",
        ),
        (
            &["--wc-manifest", "m", "--volume", VOLUME, "--eni", ENI],
            "--eni needs at least one --peer",
        ),
        (
            &[
                "--wc-manifest",
                "m",
                "--volume",
                VOLUME,
                "--peer",
                "10.0.0.2",
            ],
            "--peer needs --eni",
        ),
        (
            &["--wc-manifest", "m", "--peer", "10.0.0.2"],
            "--peer needs --eni",
        ),
        (&["--kind", "ebs"], "--kind and --serial need --volume"),
        (&[], "choose one action"),
        (&["--wc-manifest", "m"], "choose one action"),
        (&["--allow-no-iommu"], "choose one action"),
    ];
    for (case, fault) in cases {
        let args: Vec<&OsStr> = [OsStr::new("--state-dir"), state.as_os_str()]
            .into_iter()
            .chain(case.iter().map(OsStr::new))
            .collect();
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case:?}: {stderr}");
        assert!(
            stderr.starts_with(&format!("kestrike-bind: {fault}; give --wc-manifest")),
            "{case:?}: {stderr}"
        );
        assert!(!state.exists(), "{case:?} created the state directory");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// `--help` and `-h`, each as the only argument, print the head comment of the tool's source file on standard
/// output and exit 0 with nothing on standard error, unprivileged: each line of the comment in its order,
/// without its `//!` and without the lines that open and close a code block, and no line of the source behind
/// the comment. A tool that refuses the word, prints its usage line alone, prints on standard error, or prints
/// another text than the comment the source file holds fails here.
#[test]
fn a_help_word_alone_prints_the_head_comment_and_exits_0() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/bin/kestrike-bind.rs");
    let source = fs::read_to_string(source).unwrap();
    let comment: String = source
        .lines()
        .filter(|line| line.starts_with("//!"))
        .map(|line| &line["//!".len()..])
        .filter(|line| !line.starts_with(" ```"))
        .map(|line| format!("{}\n", line.strip_prefix(' ').unwrap_or(line)))
        .collect();
    for word in ["--help", "-h"] {
        let output = bind(&[word.as_ref()]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{word}: {stderr}");
        assert_eq!(stderr, "", "{word}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout, comment, "{word}");
        assert!(
            stdout.starts_with("Binds the configured EBS volume's NVMe controller"),
            "{word}: {stdout}"
        );
        for held in [
            "\nkestrike-bind --release [--state-dir /run/kestrike] [--other-state-dir <dir>...]\n",
            "\nkestrike-bind --help\n",
            "So a deployment that binds an ENI holds these for the bind tool",
            "leaves its record as the file `mappings` in the\nstate directory",
            "prints `released` and exits 0",
        ] {
            assert!(stdout.contains(held), "{word}: {held}");
        }
        for marker in ["//!", "```", "fn main"] {
            assert!(!stdout.contains(marker), "{word}: {marker}");
        }
    }
}

/// The help heads one list item with each refusal a bind or a release prints as its line: every variant of
/// `BindError`, in backquotes, but the volume's identity, which stands under the words `identity: <cause>` its
/// line opens with, and the driver step's, whose two sentences the help quotes; and every variant of
/// `EniError`. The variants are read from each enum's source. A variant with no item of its own, as one that
/// gains no words there, fails here, and so does a read of the sources that finds another count of variants
/// than each enum holds.
#[test]
fn the_help_names_each_refusal_code_of_a_bind_a_release_and_an_eni() {
    let variants = |file: &str, opening: &str| -> Vec<String> {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(file);
        let source = fs::read_to_string(source).unwrap();
        let (_, body) = source.split_once(opening).expect(opening);
        let (body, _) = body.split_once("\n}\n").expect("the enum's closing brace");
        body.lines()
            .filter_map(|line| line.strip_prefix("    "))
            .filter(|line| line.starts_with(|first: char| first.is_ascii_uppercase()))
            .map(|line| {
                line.chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect()
            })
            .collect()
    };
    let binds = variants("src/bind/binder.rs", "pub enum BindError {\n");
    let enis = variants("src/bind/eni.rs", "pub enum EniError {\n");
    assert_eq!(
        (binds.len(), enis.len()),
        (19, 12),
        "premise: {binds:?} {enis:?}"
    );
    let output = bind(&["--help".as_ref()]);
    let help = String::from_utf8(output.stdout).unwrap();
    for code in binds.iter().chain(&enis) {
        let entry = match code.as_str() {
            "Step" => continue,
            "Identity" => "\n- `identity: <cause>`:".to_owned(),
            code => format!("\n- `{code}`:"),
        };
        assert_eq!(help.matches(&entry).count(), 1, "{entry}");
    }
    for sentence in [
        "`Identity(OpenFile(\"<namespace>\"))`",
        "`<step> failed`",
        "`<step> did not take effect`",
    ] {
        assert!(help.contains(sentence), "{sentence}");
    }
}

/// A help word beside another word is an unknown argument: the request exits 2 with the usage line, which
/// names the help, and prints no help. A tool that prints its help for a request that also names an action, or
/// runs that action, fails here.
#[test]
fn a_help_word_beside_another_word_exits_with_usage() {
    let dir = scratch("help");
    let state = dir.join("state");
    for (case, word) in [
        (&["--release", "--help"][..], "--help"),
        (&["--help", "--release"], "--help"),
        (&["-h", "--release"], "-h"),
        (&["--help", "--help"], "--help"),
    ] {
        let args: Vec<&OsStr> = (case.iter().map(OsStr::new))
            .chain([OsStr::new("--state-dir"), state.as_os_str()])
            .collect();
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case:?}: {stderr}");
        assert!(output.stdout.is_empty(), "{case:?}");
        assert!(
            stderr.starts_with(&format!(
                "kestrike-bind: unknown argument {word}; give --wc-manifest"
            )) && stderr.ends_with("; kestrike-bind --help prints the help\n"),
            "{case:?}: {stderr}"
        );
        assert!(!state.exists(), "{case:?} created the state directory");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// An empty value of an option that takes a path names no file and no directory: the request exits 2 with a
/// line that opens with the option, ahead of the privilege check and of any effect, whichever action it
/// names. A tool that takes the empty value on to its checks, where it reads as no path or as the working
/// directory, fails here: unprivileged it exits 1 at the privilege check.
#[test]
fn an_empty_path_value_exits_with_usage_that_names_its_option() {
    const VOLUME: &str = "vol-0123456789abcdef0";
    let dir = scratch("empty-paths");
    let state = dir.join("state");
    let state = state.to_str().expect("premise: a scratch path in UTF-8");
    for (case, option) in [
        (&["--release", "--state-dir", ""][..], "--state-dir"),
        (
            &["--wc-manifest", "m", "--volume", VOLUME, "--state-dir", ""],
            "--state-dir",
        ),
        (
            &["--release", "--state-dir", state, "--other-state-dir", ""],
            "--other-state-dir",
        ),
        (
            &[
                "--state-dir",
                state,
                "--wc-manifest",
                "",
                "--volume",
                VOLUME,
            ],
            "--wc-manifest",
        ),
    ] {
        let args: Vec<&OsStr> = case.iter().map(OsStr::new).collect();
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case:?}: {stderr}");
        assert!(
            stderr.starts_with(&format!(
                "kestrike-bind: {option} needs a path, and the value given is empty; give --wc-manifest"
            )),
            "{case:?}: {stderr}"
        );
        assert!(
            !dir.join("state").exists(),
            "{case:?} created the state directory"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A release of a state directory that does not exist makes no directory. The request passes the argument
/// check and exits 1 with the directory still absent: for an unprivileged user at the privilege check, for
/// root outside the host's PID namespace at that check, and for root inside it with a line that names the
/// directory as it was given. A tool that makes the directory for a release and then reports a record it did
/// not find fails here where the case runs as root in the host's PID namespace; the other two runs end ahead
/// of the directory and hold the status and the absent directory alone.
#[test]
fn a_release_of_a_state_directory_that_does_not_exist_makes_none_and_names_it() {
    let dir = scratch("release-absent");
    let state = dir.join("mistyped").join("kestrike");
    let output = bind(&[
        "--release".as_ref(),
        "--state-dir".as_ref(),
        state.as_os_str(),
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(output.stdout.is_empty(), "{stderr}");
    assert!(
        !dir.join("mistyped").exists(),
        "the release made a directory: {stderr}"
    );
    let ahead_of_the_directory = stderr == "kestrike-bind: must run as root\n"
        || stderr == "kestrike-bind: must run in the host's PID namespace\n"
        || stderr.starts_with("kestrike-bind: cannot identify the PID namespace: ");
    if !ahead_of_the_directory {
        assert_eq!(
            stderr,
            format!(
                "kestrike-bind: the state directory {state:?} does not exist; the requested release was not \
                 performed\n"
            )
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_kind_or_serial_outside_its_grammar_twice_without_a_volume_or_with_release_exits_with_usage() {
    let dir = scratch("kind-serial");
    let state = dir.join("state");
    let manifest = dir.join("manifest.json");
    let bind_volume = |extra: &[&str]| -> Vec<OsString> {
        let mut args: Vec<OsString> = ["--state-dir".into(), state.clone().into_os_string()].into();
        args.extend(["--wc-manifest".into(), manifest.clone().into_os_string()]);
        args.extend(["--volume", "vol-0123456789abcdef0"].map(OsString::from));
        args.extend(extra.iter().map(OsString::from));
        args
    };
    let long = "A".repeat(21);
    let mut cases: Vec<Vec<OsString>> = [
        &["--kind", "ssd"][..],
        &["--kind", "EBS"],
        &["--kind", ""],
        &["--kind"],
        &["--kind", "ebs", "--kind", "ebs"],
        &["--kind", "nvme", "--kind", "hdd"],
        &["--serial", ""],
        &["--serial", "AWS 1"],
        &["--serial", "AWS=1"],
        &["--serial", long.as_str()],
        &["--serial"],
        &["--serial", "AWS1", "--serial", "AWS1"],
    ]
    .iter()
    .map(|extra| bind_volume(extra))
    .collect();
    cases.push(
        bind_volume(&["--serial"])
            .into_iter()
            .chain([OsString::from_vec(b"\xff".to_vec())])
            .collect(),
    );
    cases.push(
        bind_volume(&["--kind"])
            .into_iter()
            .chain([OsString::from_vec(b"\xff".to_vec())])
            .collect(),
    );
    let state_arg = || ["--state-dir".into(), state.clone().into_os_string()];
    for extra in [
        &["--release", "--kind", "ebs"][..],
        &["--release", "--serial", "AWS1"],
        &[
            "--wc-manifest",
            "m",
            "--kind",
            "nvme",
            "--eni",
            "eni-0123456789abcdef0",
            "--peer",
            "10.0.0.2",
        ],
        &[
            "--wc-manifest",
            "m",
            "--serial",
            "AWS1",
            "--eni",
            "eni-0123456789abcdef0",
            "--peer",
            "10.0.0.2",
        ],
        &[
            "--release",
            "--volume",
            "vol-0123456789abcdef0",
            "--kind",
            "ebs",
        ],
        &[
            "--wc-manifest",
            "m",
            "--serial",
            "AWS1",
            "--volume",
            "vol-0123456789ABCDEF0",
        ],
        &[
            "--wc-manifest",
            "m",
            "--volume",
            "vol-0123456789abcdef01",
            "--kind",
            "nvme",
            "--serial",
            "AWS1",
        ],
        &[
            "--wc-manifest",
            "m",
            "--volume",
            "vol0123456789abcdef01",
            "--kind",
            "nvme",
            "--serial",
            "AWS1",
        ],
        &[
            "--wc-manifest",
            "m",
            "--kind",
            "hdd",
            "--serial",
            "AWS1F2E3D4C5B6A7980",
            "--volume",
            "vol-0123456789abcdef01",
        ],
    ] {
        cases.push(
            state_arg()
                .into_iter()
                .chain(extra.iter().map(OsString::from))
                .collect(),
        );
    }
    for case in cases {
        let args: Vec<&OsStr> = case.iter().map(OsString::as_os_str).collect();
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case:?}: {stderr}");
        assert!(
            stderr.contains("; give --wc-manifest")
                && stderr.contains("[--kind <ebs|nvme|hdd>] [--serial <text>]"),
            "{case:?}: {stderr}"
        );
        assert!(!state.exists(), "{case:?} created the state directory");
        if case.iter().any(|arg| arg == "--eni") {
            assert!(
                stderr.contains("--kind and --serial need --volume"),
                "{case:?}: {stderr}"
            );
        }
        if case.len() >= 2
            && case[case.len() - 2] == "--kind"
            && case[case.len() - 1].to_str().is_none()
        {
            assert!(stderr.contains("--kind needs UTF-8"), "{case:?}: {stderr}");
        }
        if case.iter().any(|arg| {
            arg == "vol-0123456789ABCDEF0"
                || arg == "vol-0123456789abcdef01"
                || arg == "vol0123456789abcdef01"
        }) {
            assert!(
                stderr.contains(
                    "--volume with --serial needs vol or vol- followed by 1 to 17 lowercase hexadecimal digits"
                ),
                "{case:?}: {stderr}"
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A non-UTF-8 path value passes argument validation as a path: a release
/// whose state directory names bytes that are not UTF-8, and a bind whose
/// manifest and state directory do, each stop at a later check with status
/// 1, with the privilege check's message when the test runs unprivileged.
#[test]
fn non_utf8_paths_and_valid_requests_pass_argument_validation() {
    let dir = scratch("paths");
    let state = dir.join(OsString::from_vec(b"state-\xff".to_vec()));
    let manifest = dir.join(OsString::from_vec(b"manifest-\xfe.json".to_vec()));
    for args in [
        vec![
            "--release".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--kind".as_ref(),
            "nvme".as_ref(),
            "--serial".as_ref(),
            "AWS1F2E3D4C5B6A7980".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol0123456789abcdef0".as_ref(),
            "--kind".as_ref(),
            "nvme".as_ref(),
            "--serial".as_ref(),
            "AWS1F2E3D4C5B6A7980".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0".as_ref(),
            "--kind".as_ref(),
            "nvme".as_ref(),
            "--serial".as_ref(),
            "AWS1F2E3D4C5B6A7980".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef01".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789ABCDEF0".as_ref(),
            "--kind".as_ref(),
            "hdd".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
    ] {
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(
            !stderr.contains("; give --wc-manifest"),
            "{args:?}: {stderr}"
        );
        // SAFETY: reads the effective user ID.
        if unsafe { libc::geteuid() } != 0 {
            assert!(stderr.contains("must run as root"), "{args:?}: {stderr}");
            assert!(!state.exists());
        }
    }
    let _ = fs::remove_dir_all(&dir);
}
