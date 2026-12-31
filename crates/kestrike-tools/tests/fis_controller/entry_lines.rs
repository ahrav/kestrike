use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use kestrike_tools::args::Parsed;
use kestrike_tools::fis_controller::{HELP, positive_seconds, read};
use kestrike_tools::json::Text;

use crate::fis_support::Inputs;
use crate::fis_support::entered::{UNREADABLE, enter, enter_bytes, spelled, table_args};
use crate::fis_support::process::{Fixture, volume};
use crate::fis_support::window::{ignores, passed, role, window};

fn quoted(path: &Path) -> Vec<u8> {
    Text::from_os(path.as_os_str()).repr().into_bytes()
}

/// The entry writes the path byte `0xff` as the escape `\udcff` in three messages: the host
/// reservation, the held custody markers, and the rejection. The list of held markers and the
/// system error's quoted name write the byte as the same escape.
#[test]
fn a_path_byte_outside_utf_8_stands_as_its_escape_in_each_line_the_entry_writes() {
    let fixture = Fixture::new("entry-bytes");
    let environ = fixture.environ(&[]);
    let named = |name: &[u8]| {
        let mut path = fixture.state.clone().into_os_string().into_vec();
        path.push(b'/');
        path.extend_from_slice(name);
        PathBuf::from(OsString::from_vec(path))
    };
    let run = |custody: &Path| {
        let mut args = table_args(&fixture, &Inputs::base());
        spelled(&mut args, "--custody", custody.as_os_str().to_owned());
        let (code, out, err) = enter_bytes(&args, &environ);
        (code, out.escape_ascii().to_string(), err)
    };
    let escaped = |parts: &[&[u8]]| parts.concat().escape_ascii().to_string();
    // The scratch directory's own path holds no byte the entry escapes, so a line holds it as it
    // stands, ahead of the name as the line spells it.
    let spelled_under = |name: &[u8]| [fixture.state.as_os_str().as_bytes(), b"/", name].concat();
    let custody = named(b"custody-\xff");
    let raw = custody.as_os_str().as_bytes();
    assert!(std::str::from_utf8(raw).is_err(), "the name is no UTF-8");

    fs::create_dir(&custody).expect("the custody directory is made");
    let lock = custody.join("fis.lock");
    let holder = fs::File::create(&lock).expect("the lock opens");
    holder.lock().expect("the lock is taken");
    let busy = escaped(&[
        b"another sweep or FIS controller holds this host through ",
        &spelled_under(b"custody-\\udcff/fis.lock"),
        b"\n",
    ]);
    assert_eq!(
        run(&custody),
        (4, busy, Vec::new()),
        "the reservation's line"
    );
    drop(holder);
    fs::remove_file(&lock).expect("the lock file is removed");

    fs::write(custody.join("a.json"), UNREADABLE).expect("the marker is planted");
    let mut marker = Text::from_os(custody.join("a.json").as_os_str());
    marker.push_str(" (unreadable)");
    let held = escaped(&[
        b"custody held on this host: [",
        marker.repr().as_bytes(),
        b"]; contain the groups and remove their markers under ",
        &spelled_under(b"custody-\\udcff"),
        b" before any FIS profile runs here\n",
    ]);
    assert!(
        marker.repr().contains("\\udcff"),
        "the list writes the byte as Python's repr does: {}",
        marker.repr()
    );
    assert_eq!(
        run(&custody),
        (4, held, Vec::new()),
        "the held markers' line"
    );

    let file = named(b"file-\xff");
    fs::write(&file, "").expect("the file is written");
    let rejected = escaped(&[
        b"rejected input: Rejected: the custody directory ",
        &spelled_under(b"file-\\udcff"),
        b" is unusable: [Errno 20] Not a directory: ",
        &quoted(&file),
        b"\n",
    ]);
    assert_eq!(
        run(&file),
        (2, rejected, Vec::new()),
        "the rejection's line"
    );
    assert_eq!(fixture.calls(), Vec::<String>::new());
}

/// A name that holds a carriage return and a line feed, U+2028 and the no-break space U+00A0.
const FEEDS: &str = "a\r\nb\u{2028}c\u{a0}d";

/// [`FEEDS`] as a line of the entry holds it: the carriage return, the line feed and U+2028, at
/// each of which a reader of lines ends a line, as Python's `repr` escapes them, and U+00A0, which
/// ends no line, as it stands.
const FED: &str = "a\\r\\nb\\u2028c\u{a0}d";

/// The rejection is one line whatever a name in its reason holds. The hardware manifest declares
/// an empty profile under [`FEEDS`], and the manifest check's refusal names that profile as the
/// manifest does. An entry that writes the line as it stands writes more than one line here. One
/// that replaces a line feed alone leaves the carriage return and U+2028, and one that writes the
/// line through `Text::repr` writes U+00A0 as `\xa0`.
#[test]
fn a_manifest_name_that_holds_a_line_feed_leaves_the_rejection_on_one_line() {
    let fixture = Fixture::new("entry-fed-name");
    let mut manifest = crate::fis_support::value(
        &fs::read_to_string(&fixture.hardware_manifest).expect("the manifest reads"),
    );
    crate::fis_support::place(&mut manifest, &["profiles", FEEDS], Some("{}"));
    let path = fixture.at("named.json");
    fs::write(&path, kestrike_tools::json::line(&manifest)).expect("the manifest is written");
    let mut args = table_args(&fixture, &Inputs::base());
    spelled(
        &mut args,
        "--hardware-manifest",
        path.clone().into_os_string(),
    );
    let entered = enter(&args, &fixture.environ(&[]));
    let line = format!(
        "rejected input: Rejected: the hardware manifest {} is unusable: malformed hardware \
         manifest: profile {FED}\n",
        path.display()
    );
    assert_eq!(
        (entered.code, entered.out.as_str(), entered.err.as_str()),
        (Some(2), line.as_str(), "")
    );
    assert_eq!(fixture.calls(), Vec::<String>::new());
}

/// A custody directory of `fixture` whose name holds [`FEEDS`], and its path as a line of the
/// entry holds it.
fn fed_custody(fixture: &Fixture) -> (PathBuf, String) {
    let custody = fixture.at(&format!("custody-{FEEDS}"));
    fs::create_dir(&custody).expect("the custody directory is made");
    let shown = format!("{}/custody-{FED}", fixture.state.display());
    (custody, shown)
}

/// The line of a host that another controller holds is one line whatever the `--custody` path
/// holds. An entry that writes the path as it stands writes more than one line here.
#[test]
fn a_custody_path_that_holds_a_line_feed_leaves_the_reserved_host_s_line_whole() {
    let fixture = Fixture::new("entry-fed-reserved");
    let (custody, shown) = fed_custody(&fixture);
    let holder = fs::File::create(custody.join("fis.lock")).expect("the lock opens");
    holder.lock().expect("the lock is taken");
    let mut args = table_args(&fixture, &Inputs::base());
    spelled(&mut args, "--custody", custody.into_os_string());
    let entered = enter(&args, &fixture.environ(&[]));
    let line =
        format!("another sweep or FIS controller holds this host through {shown}/fis.lock\n");
    assert_eq!(
        (entered.code, entered.out.as_str(), entered.err.as_str()),
        (Some(4), line.as_str(), "")
    );
    assert_eq!(fixture.calls(), Vec::<String>::new());
    drop(holder);
}

/// The line of held custody markers is one line whatever the `--custody` path holds. The list
/// names each marker as Python's `repr` writes it, U+00A0 as `\xa0`, and the path behind `under`
/// stands as [`FED`]. An entry that writes that path as it stands writes more than one line here.
#[test]
fn a_custody_path_that_holds_a_line_feed_leaves_the_held_markers_line_whole() {
    let fixture = Fixture::new("entry-fed-held");
    let (custody, shown) = fed_custody(&fixture);
    fs::write(custody.join("a.json"), UNREADABLE).expect("the marker is planted");
    let mut marker = Text::from_os(custody.join("a.json").as_os_str());
    marker.push_str(" (unreadable)");
    let listed = marker.repr();
    assert!(
        listed.contains("custody-a\\r\\nb\\u2028c\\xa0d/a.json"),
        "the list writes each of the four as an escape: {listed}"
    );
    let mut args = table_args(&fixture, &Inputs::base());
    spelled(&mut args, "--custody", custody.into_os_string());
    let entered = enter(&args, &fixture.environ(&[]));
    let line = format!(
        "custody held on this host: [{listed}]; contain the groups and remove their markers under \
         {shown} before any FIS profile runs here\n"
    );
    assert_eq!(
        (entered.code, entered.out.as_str(), entered.err.as_str()),
        (Some(4), line.as_str(), "")
    );
    assert_eq!(fixture.calls(), Vec::<String>::new());
}

const EPISODE_USAGE: &str = "usage: fis-controller episode [-h] --operator OPERATOR [--manifest MANIFEST] \
[--artifacts ARTIFACTS] [--episode EPISODE] [--observer OBSERVER] [--aws AWS] [--lane LANE] \
[--hardware-manifest HARDWARE_MANIFEST] [--poll POLL] [--custody CUSTODY] \
[--kill-grace-seconds KILL_GRACE_SECONDS] [--aws-seconds AWS_SECONDS] --profile PROFILE\n";

const CAMPAIGN_USAGE: &str = "usage: fis-controller campaign [-h] --operator OPERATOR [--manifest MANIFEST] \
[--artifacts ARTIFACTS] [--episode EPISODE] [--observer OBSERVER] [--aws AWS] [--lane LANE] \
[--hardware-manifest HARDWARE_MANIFEST] [--poll POLL] [--custody CUSTODY] \
[--kill-grace-seconds KILL_GRACE_SECONDS] [--aws-seconds AWS_SECONDS] [--profiles PROFILES] \
[--budget-seconds BUDGET_SECONDS]\n";

const OPTIONS: &str = "
optional arguments:
  -h, --help            show this help message and exit
  --operator OPERATOR
  --manifest MANIFEST
  --artifacts ARTIFACTS
  --episode EPISODE
  --observer OBSERVER
  --aws AWS
  --lane LANE
  --hardware-manifest HARDWARE_MANIFEST
                        the hardware manifest the case runs under and its
                        receipt is judged against
  --poll POLL
  --custody CUSTODY
  --kill-grace-seconds KILL_GRACE_SECONDS
                        the caller's kill grace after a signal, which the
                        cleanup of every admitted contract fits
  --aws-seconds AWS_SECONDS
                        seconds one AWS CLI call may take; each cleanup window
                        allows one such call
";

#[test]
fn help_behind_a_command_s_word_is_that_word_s_own_usage_and_options() {
    let episode = format!("{EPISODE_USAGE}{OPTIONS}  --profile PROFILE\n");
    let campaign = format!(
        "{CAMPAIGN_USAGE}{OPTIONS}  --profiles PROFILES\n  --budget-seconds BUDGET_SECONDS\n"
    );
    let rows: [(&[&str], &str); 5] = [
        (&["episode", "--help"], &episode),
        (&["campaign", "-h"], &campaign),
        (&["episode", "--operator", "o.json", "-h"], &episode),
        (&["campaign", "--help", "--budget-seconds", "x"], &campaign),
        (&["-h", "campaign"], HELP),
    ];
    for (words, help) in rows {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let entered = enter(&args, &Vec::new());
        assert_eq!(
            (entered.code, entered.out.as_str(), entered.err.as_str()),
            (Some(0), help, ""),
            "{words:?}"
        );
    }
    assert_ne!(episode, campaign);
    assert_ne!(episode, HELP);
}

/// The command line `args`, as the debug text of what the reader gives, or the error line of the
/// reader's refusal.
fn reads(args: &[&str]) -> Result<String, String> {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    match read(Path::new("/top"), &Vec::new(), &args) {
        Parsed::Run(command) => Ok(format!("{command:?}")),
        Parsed::Refused { code: 2, text } => Err(text
            .lines()
            .find_map(|line| {
                line.split_once(": error: ")
                    .map(|(_, words)| words.to_owned())
            })
            .expect("a refusal holds its error line")),
        other => panic!("{args:?} is read or refused, not {other:?}"),
    }
}

/// [`reads`] of `campaign --operator o.json` with the words `rest` behind it.
fn campaign(rest: &[&str]) -> Result<String, String> {
    reads(&[&["campaign", "--operator", "o.json"], rest].concat())
}

/// [`reads`] of `episode --operator o.json --profile p` with the words `rest` behind it.
fn episode(rest: &[&str]) -> Result<String, String> {
    reads(&[&["episode", "--operator", "o.json", "--profile", "p"], rest].concat())
}

/// [`campaign`] of `option` and `given` attached in one word, `option=given`.
fn command(option: &str, given: &str) -> Result<String, String> {
    campaign(&[&format!("{option}={given}")])
}

/// The duration parser accepts decimal digits from other scripts and underscores between two
/// digits. A misplaced underscore triggers a refusal, and the refusal names the text as it was
/// given.
#[test]
fn a_duration_in_other_decimal_digits_or_with_underscores_reads_as_its_ascii_twin() {
    let twins = [
        ("6_0", "60"),
        ("1_000", "1000"),
        ("\u{666}\u{660}", "60"),
        ("\u{967}.\u{968}", "1.2"),
        ("1_0.2_5e0_1", "10.25e01"),
        ("\u{661}_\u{660}", "10"),
        ("\u{a0}7\u{2003}", "7"),
        ("+\u{ff11}e\u{ff12}", "1e2"),
    ];
    for option in ["--poll", "--aws-seconds", "--kill-grace-seconds"] {
        for (given, twin) in twins {
            assert_eq!(
                command(option, given),
                command(option, twin),
                "{option}={given}"
            );
            assert!(command(option, twin).is_ok(), "{option}={twin}");
        }
    }
    for (option, given, field) in [
        ("--poll", "\u{967}.\u{968}", "poll: 1.2,"),
        ("--poll", "1_0.2_5e0_1", "poll: 102.5,"),
        ("--aws-seconds", "1_0.2_5e0_1", "aws_seconds: 102.5,"),
        ("--aws-seconds", "\u{666}_\u{660}", "aws_seconds: 60.0,"),
        (
            "--kill-grace-seconds",
            "\u{967}.\u{968}",
            "kill_grace_seconds: 1.2,",
        ),
        (
            "--kill-grace-seconds",
            "+\u{ff11}e\u{ff12}",
            "kill_grace_seconds: 100.0,",
        ),
    ] {
        let read = command(option, given).expect("the spelling is read");
        assert!(read.contains(field), "{option}={given}: {read}");
    }
    assert_ne!(command("--poll", "6_0"), command("--poll", "6"));
    assert_eq!(
        positive_seconds(&Text::from("\u{666}_\u{660}")).ok(),
        Some(60.0)
    );

    let refused =
        |kind: &str, given: &str| format!("invalid {kind} value: {}", Text::from(given).repr());
    for given in [
        "_5", "5_", "1__0", "1_.5", "1._5", "1_e5", "1e_5", "in_f", "\u{2167}", "6\u{a0}0",
    ] {
        assert_eq!(
            command("--poll", given),
            Err(format!(
                "argument --poll: {}",
                refused("positive_seconds", given)
            )),
            "{given}"
        );
        assert_eq!(
            command("--aws-seconds", given),
            Err(format!(
                "argument --aws-seconds: {}",
                refused("finite_seconds", given)
            )),
            "{given}"
        );
    }
    let below = "-\u{665}";
    for option in ["--poll", "--aws-seconds", "--kill-grace-seconds"] {
        assert_eq!(
            command(option, below),
            Err(format!(
                "argument {option}: '{below}' is not a finite duration of zero or more seconds"
            ))
        );
    }
    assert_eq!(
        command("--poll", "\u{660}_\u{660}"),
        Err("argument --poll: '\u{660}_\u{660}' is not a duration above zero".to_owned())
    );
    assert_eq!(
        command("--aws-seconds", "1_0e9_99"),
        Err(
            "argument --aws-seconds: '1_0e9_99' is not a finite duration of zero or more seconds"
                .to_owned()
        )
    );
}

/// A hyphen ahead of a decimal digit of another script, as a word of its own behind an option, is
/// that option's value, under `campaign` and under `episode`. Each duration option refuses the
/// number below zero by its own sentence, and the budget reads it as its ASCII twin, a number below
/// zero. Control: a hyphen ahead of a letter, or ahead of a digit that Unicode assigned after
/// version 13.0, is no number, and the option is refused for its missing argument.
#[test]
fn a_negative_number_in_other_decimal_digits_as_a_word_of_its_own_is_the_option_s_value() {
    let durations = ["--poll", "--aws-seconds", "--kill-grace-seconds"];
    let below = "-\u{665}";
    for option in durations {
        let refusal = Err(format!(
            "argument {option}: '{below}' is not a finite duration of zero or more seconds"
        ));
        assert_eq!(campaign(&[option, below]), refusal, "campaign {option}");
        assert_eq!(episode(&[option, below]), refusal, "episode {option}");
    }
    let budget = campaign(&["--budget-seconds", below]);
    assert_eq!(budget, campaign(&["--budget-seconds", "-5"]));
    assert_eq!(budget, campaign(&["--budget-seconds=-5"]));
    let read = budget.expect("the budget is read");
    let negative = r#"budget_seconds: Integer { negative: true, digits: "5" }"#;
    assert!(read.contains(negative), "{read}");
    for word in ["-x", "-\u{1e4f5}"] {
        let missing = |option: &str| Err(format!("argument {option}: expected one argument"));
        for option in durations {
            assert_eq!(
                campaign(&[option, word]),
                missing(option),
                "{option} {word}"
            );
            assert_eq!(episode(&[option, word]), missing(option), "{option} {word}");
        }
        assert_eq!(
            campaign(&["--budget-seconds", word]),
            missing("--budget-seconds"),
            "{word}"
        );
    }
}

const UNSTARTED: &str = "fis_controller::entry_lines::a_controller_that_cannot_start_or_reap_a_child_starts_no_lane_and_reads_no_revision";

/// `refuse_children` puts this process into the state `role` names: SIGCHLD ignored, descriptor 0
/// closed, descriptor 0 close-on-exec, or as it stands. The state is the whole process's, so a case
/// calls `refuse_children` inside a window.
fn refuse_children(role: &str) {
    let status = match role {
        "ignored" => {
            // SAFETY: `SIGCHLD` names a valid signal, and `SIG_IGN` is a valid disposition for it.
            let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
            i32::from(previous == libc::SIG_ERR)
        }
        // SAFETY: `close` takes the descriptor by value. The window's standard input is the null
        // device, and this process holds it through descriptor 0 alone.
        "closed" => unsafe { libc::close(libc::STDIN_FILENO) },
        // SAFETY: `fcntl` takes the descriptor and its two integers by value.
        "cloexec" => unsafe { libc::fcntl(libc::STDIN_FILENO, libc::F_SETFD, libc::FD_CLOEXEC) },
        "open" => 0,
        other => panic!("no window plays {other}"),
    };
    assert_eq!(status, 0, "{role}: {}", std::io::Error::last_os_error());
}

/// The controller rejects an ignored SIGCHLD disposition before the first target check. If
/// descriptor 0 is closed or close-on-exec, the controller completes its first target check and
/// stops at the revision read. Each ends `INCONCLUSIVE` with exit 1 and a receipt, and starts
/// neither a lane nor `git`. Control arm: the same entry in a window left as it started reads the
/// revision and starts its lane. The lane's stand-in reads the revision too once the controller
/// has abandoned it, through the same stand-in for `git`, so that stand-in writes whether the
/// lane's mark `lane-ran` stood when it ran, and the control arm holds one read ahead of the mark:
/// a controller that reads no revision leaves a log of reads behind the mark alone. Each arm is a
/// window of its own, since the state is the whole
/// process's.
#[test]
fn a_controller_that_cannot_start_or_reap_a_child_starts_no_lane_and_reads_no_revision() {
    let Some(role) = role() else {
        for role in ["ignored", "closed", "cloexec", "open"] {
            passed(
                role,
                &window(UNSTARTED, role, &["--default-signal=CHLD"], &[]),
            );
        }
        return;
    };
    let fixture = Fixture::new("entry-unstarted");
    let described = kestrike_tools::json::line(&crate::fis_support::role_aws::object(vec![(
        "Volumes",
        kestrike_tools::json::Value::Array(vec![volume(&[])]),
    )]));
    assert!(!described.contains('\''), "the reply holds no quote");
    let aws = fixture.at("describes");
    crate::restart::executable(
        &aws,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$1 $2\" >> \"${{0%/*}}/calls.log\"\nprintf '%s\\n' '{described}'\n"
        ),
    );
    let first = fixture.at("first");
    fs::create_dir(&first).expect("the directory is made");
    crate::restart::executable(
        &first.join("git"),
        "#!/bin/sh\nwhen=ahead\n[ ! -e \"${0%/*}/../lane-ran\" ] || when=behind\nprintf '%s\\n' \"$when\" >> \"${0%/*}/../git.log\"\nprintf '%s\\n' 0123456789abcdef0123456789abcdef01234567\n",
    );
    let mut path = first.into_os_string();
    path.push(":");
    path.push(fixture.path_variable());
    let environ = fixture.environ(&[("PATH", Some(path))]);
    let mut args = table_args(&fixture, &Inputs::base());
    let word = kestrike_tools::shell::join([&Text::from_os(aws.as_os_str())]);
    spelled(&mut args, "--aws", word.to_os().expect("a path"));

    refuse_children(&role);
    assert_eq!(ignores(libc::SIGCHLD), role == "ignored");
    let entered = enter(&args, &environ);
    let (lane, git) = (
        fixture.at("lane-ran").exists(),
        fs::read_to_string(fixture.at("git.log")).ok(),
    );
    let failed = "fis-read-latency: INCONCLUSIVE: the controller failed: ";
    match role.as_str() {
        "open" => {
            let ahead = git
                .as_deref()
                .is_some_and(|reads| reads.lines().any(|read| read == "ahead"));
            assert!(
                lane && ahead,
                "the control reads the revision ahead of its lane's start and starts the lane: \
                 {git:?} {entered:?}"
            );
            assert!(!entered.out.starts_with(failed), "{entered:?}");
            assert_eq!(
                fixture.calls().first().map(String::as_str),
                Some("ec2 describe-volumes")
            );
        }
        "ignored" => {
            assert_eq!(entered.code, Some(1), "{entered:?}");
            assert!(
                entered.out.starts_with(&format!("{failed}Stop: "))
                    && entered.out.contains("SIGCHLD"),
                "{entered:?}"
            );
            assert!(
                !lane && git.is_none(),
                "no lane and no revision: {entered:?}"
            );
            assert_eq!(
                fixture.calls(),
                Vec::<String>::new(),
                "no call: {entered:?}"
            );
        }
        _ => {
            assert_eq!(entered.code, Some(1), "{entered:?}");
            let refusal = format!(
                "{failed}OSError: the standard descriptors are not all open and inheritable ("
            );
            assert!(
                entered.out.starts_with(&refusal)
                    && entered.out.ends_with("), so no child is started\n"),
                "{entered:?}"
            );
            let state = if role == "cloexec" {
                "(close-on-exec: 0)"
            } else {
                "(closed: 0)"
            };
            assert!(entered.out.contains(state), "{role}: {entered:?}");
            assert!(
                !lane && git.is_none(),
                "no lane and no revision: {entered:?}"
            );
            assert_eq!(fixture.calls(), ["ec2 describe-volumes"], "{entered:?}");
        }
    }
    let receipt = fixture.at("artifacts/fis-fis-read-latency-e1.json");
    assert!(
        receipt.exists(),
        "the episode wrote its receipt: {entered:?}"
    );
}
