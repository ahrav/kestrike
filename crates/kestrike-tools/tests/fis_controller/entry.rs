use std::ffi::OsString;
use std::fs;

use kestrike_tools::fis_controller::read;
use kestrike_tools::json::Text;

use crate::fis_support::Inputs;
use crate::fis_support::entered::{Entered, enter, script, table_args, table_expected};
use crate::fis_support::process::Fixture;
use crate::fis_support::rejections::REJECTIONS;

fn no_call(fixture: &Fixture, case: &str) {
    assert_eq!(
        fixture.calls(),
        Vec::<String>::new(),
        "{case}: no call was made"
    );
    fixture.no_failed_role();
    assert!(
        !fixture.at("artifacts").exists(),
        "{case}: no case was started"
    );
}

fn fresh_lock(fixture: &Fixture) {
    match fs::remove_file(fixture.at("custody").join("fis.lock")) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("the lock file is removed: {error}"),
    }
}

/// When multiple chosen profiles fail validation, the campaign reports the first failing profile in
/// file order.
const CAMPAIGN_ORDER: [(&str, &str); 2] = [
    (
        "two chosen profiles out of document order whose phases both pass their cases",
        "rejected input: Rejected: profile fis-read-latency needs up to 5075 s before its case ends, past its 1800 s case; lower effect_timeout_seconds\n",
    ),
    (
        "two chosen profiles out of document order whose cleanups both pass the grace",
        "rejected input: Rejected: profile fis-read-latency needs up to 590 s of cleanup and close-out after a signal, past the 589 s kill grace; lower effect_timeout_seconds or --aws-seconds\n",
    ),
];

#[test]
fn each_row_of_the_rejection_table_is_rejected_input_from_the_entry() {
    let fixture = Fixture::new("entry-table");
    let environ = fixture.environ(&[]);
    for row in REJECTIONS {
        let _ = fs::remove_dir_all(fixture.at("custody"));
        let inputs = Inputs::changed(row.changes);
        let args = table_args(&fixture, &inputs);
        let entered = enter(&args, &environ);
        match table_expected(row, &inputs) {
            Ok(line) => {
                let line = CAMPAIGN_ORDER
                    .iter()
                    .find(|(case, _)| *case == row.case)
                    .map_or(line, |(_, line)| (*line).to_owned());
                assert_eq!(
                    (entered.code, entered.out.as_str(), entered.err.as_str()),
                    (Some(2), line.as_str(), ""),
                    "{}",
                    row.case
                );
            }
            Err(words) => {
                assert_eq!(entered.code, Some(2), "{}: {entered:?}", row.case);
                assert_eq!(entered.out, "", "{}", row.case);
                assert_eq!(entered.error_line(), Some(words.as_str()), "{}", row.case);
            }
        }
        no_call(&fixture, row.case);
    }
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn each_row_of_the_rejection_table_gives_the_script_s_streams_and_code() {
    let mut fixture = Fixture::new("entry-table-script");
    let environ = fixture.environ(&[]);
    let mut differences = Vec::new();
    for row in REJECTIONS {
        let _ = fs::remove_dir_all(fixture.at("custody"));
        let inputs = Inputs::changed(row.changes);
        let args = table_args(&fixture, &inputs);
        let entered = enter(&args, &environ);
        let _ = fs::remove_dir_all(fixture.at("custody"));
        let scripted = script(&mut fixture, &args, &environ);
        let same = entered.code == scripted.code
            && entered.err.is_empty() == scripted.err.is_empty()
            && entered.out == scripted.out
            && entered.error_line() == scripted.error_line();
        if !same {
            differences.push(format!(
                "{}:\n  entry {entered:?}\n  script {scripted:?}",
                row.case
            ));
        }
        no_call(&fixture, row.case);
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn the_default_lane_command_survives_a_space_in_the_interpreter_s_path() {
    let top = std::path::Path::new("/opt/o'brien tools/checkout");
    let args: Vec<OsString> = ["episode", "--operator", "o.json", "--profile", "p"]
        .iter()
        .map(OsString::from)
        .collect();
    let kestrike_tools::args::Parsed::Run(command) = read(top, &Vec::new(), &args) else {
        panic!("the words are read");
    };
    let words = kestrike_tools::shell::split(command.lane()).expect("the default splits");
    assert_eq!(
        words,
        [
            Text::from("python3"),
            Text::from("/opt/o'brien tools/checkout/scripts/hardware-lane.py"),
        ]
    );
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn each_row_of_the_entry_s_own_rejections_gives_the_script_s_streams_and_code() {
    for row in crate::fis_support::entry_rejections::rows() {
        let mut fixture = Fixture::new("entry-own-script");
        let (args, environ) = (row.arrange)(&fixture);
        let entered = enter(&args, &environ);
        let scripted = script(&mut fixture, &args, &environ);
        crate::fis_support::entry_rejections::unlocked(&fixture);
        let norm = |entered: &Entered| (entered.code, fixture.scratch.norm(&entered.out));
        assert_eq!(
            norm(&scripted),
            (Some(2), row.out.to_owned()),
            "{}: {scripted:?}",
            row.case
        );
        let expected = row.entry.unwrap_or(row.out);
        assert_eq!(
            norm(&entered),
            (Some(2), expected.to_owned()),
            "{}",
            row.case
        );
        assert_eq!(
            scripted.err.is_empty(),
            entered.err.is_empty(),
            "{}",
            row.case
        );
    }
}

#[test]
fn each_row_of_the_entry_s_own_rejections_is_rejected_input_with_no_call() {
    for row in crate::fis_support::entry_rejections::rows() {
        let fixture = Fixture::new("entry-own");
        let (args, environ) = (row.arrange)(&fixture);
        let entered = enter(&args, &environ);
        crate::fis_support::entry_rejections::unlocked(&fixture);
        let expected = row.entry.unwrap_or(row.out);
        assert_eq!(
            (
                entered.code,
                fixture.scratch.norm(&entered.out),
                entered.err.as_str()
            ),
            (Some(2), expected.to_owned(), ""),
            "{} (line {})",
            row.case,
            row.line
        );
        assert_eq!(
            fixture.calls(),
            Vec::<String>::new(),
            "{}: no call was made",
            row.case
        );
        fixture.no_failed_role();
        assert!(
            !fixture.at("artifacts").join("fis-e1.case.log").exists(),
            "{}",
            row.case
        );
    }
}

#[test]
fn an_unusable_hardware_manifest_is_rejected_before_any_aws_call() {
    let fixture = Fixture::new("entry-unusable");
    fs::write(fixture.at("torn.json"), r#"{"version": 1, "platforms": "#).expect("written");
    let base = table_args(&fixture, &Inputs::base());
    let at = base
        .iter()
        .position(|arg| arg == "--hardware-manifest")
        .expect("the words name the manifest");
    for name in ["torn.json", "missing.json"] {
        let path = fixture.at(name);
        let mut args = base.clone();
        args[at + 1] = path.clone().into_os_string();
        let entered = enter(&args, &fixture.environ(&[]));
        assert_eq!(entered.code, Some(2), "{name}: {entered:?}");
        let expected = format!(
            "rejected input: Rejected: the hardware manifest {} is unusable",
            path.display()
        );
        assert!(entered.out.contains(&expected), "{name}: {entered:?}");
        assert_eq!(
            fixture.calls(),
            Vec::<String>::new(),
            "the refusal precedes every AWS call"
        );
    }
}

#[test]
fn a_custody_directory_whose_group_and_other_bits_are_set_is_accepted_and_the_run_reaches_the_reservation()
 {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new("entry-custody-bits");
    let custody = fixture.at("custody");
    fs::create_dir(&custody).expect("the custody directory is made");
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    let holder = fs::File::create(custody.join("fis.lock")).expect("the lock opens");
    holder.lock().expect("the lock is taken");
    let entered = enter(
        &table_args(&fixture, &Inputs::base()),
        &fixture.environ(&[]),
    );
    assert_eq!(entered.code, Some(4), "{entered:?}");
    assert_eq!(
        entered.out,
        format!(
            "another sweep or FIS controller holds this host through {}\n",
            custody.join("fis.lock").display()
        )
    );
    assert_eq!(fixture.calls(), Vec::<String>::new());
    drop(holder);
}

fn spelled(args: &mut [OsString], option: &str, path: OsString) {
    let at = args
        .iter()
        .position(|arg| arg == option)
        .expect("the words name the option");
    args[at + 1] = path;
}

#[test]
fn the_files_the_entry_opens_are_named_in_their_pure_form() {
    let fixture = Fixture::new("entry-pure");
    let dir = fixture.state.display().to_string();
    let environ = fixture.environ(&[("KESTRIKE_HARDWARE_PLATFORM", Some("none".into()))]);
    let platform = enter(&table_args(&fixture, &Inputs::base()), &environ);
    assert_eq!(platform.code, Some(2), "{platform:?}");
    for (option, name) in [
        ("--operator", "operator.json"),
        ("--manifest", "fis-profiles.json"),
        ("--hardware-manifest", "hardware-profiles.json"),
    ] {
        for path in [
            format!("{dir}/./{name}"),
            format!("{dir}//{name}"),
            format!("{dir}/{name}/"),
        ] {
            let mut args = table_args(&fixture, &Inputs::base());
            spelled(&mut args, option, path.clone().into());
            let entered = enter(&args, &environ);
            assert_eq!(entered, platform, "{option} {path}");
        }
    }
    let environ = fixture.environ(&[]);
    for (option, shown) in [
        ("--operator", None),
        ("--manifest", None),
        ("--hardware-manifest", Some(())),
    ] {
        let mut args = table_args(&fixture, &Inputs::base());
        spelled(&mut args, option, format!("{dir}/./missing.json").into());
        let entered = enter(&args, &environ);
        let named = format!("No such file or directory: '{dir}/missing.json'");
        let expected = match shown {
            None => format!("rejected input: FileNotFoundError: [Errno 2] {named}\n"),
            Some(()) => format!(
                "rejected input: Rejected: the hardware manifest {dir}/./missing.json is unusable: \
                 [Errno 2] {named}\n"
            ),
        };
        assert_eq!(
            (entered.code, entered.out.as_str()),
            (Some(2), expected.as_str()),
            "{option}"
        );
        no_call(&fixture, option);
    }
    let custody = fixture.at("custody");
    fs::create_dir(&custody).expect("the custody directory is made");
    let holder = fs::File::create(custody.join("fis.lock")).expect("the lock opens");
    holder.lock().expect("the lock is taken");
    let mut args = table_args(&fixture, &Inputs::base());
    spelled(&mut args, "--custody", format!("{dir}/./custody").into());
    let entered = enter(&args, &environ);
    assert_eq!(
        (entered.code, entered.out.as_str()),
        (
            Some(4),
            format!(
                "another sweep or FIS controller holds this host through {dir}/custody/fis.lock\n"
            )
            .as_str()
        )
    );
    drop(holder);
}

#[test]
fn a_signal_recorded_before_a_rejection_stays_in_the_record_and_the_rejection_exits_2() {
    let fixture = Fixture::new("entry-signal-rejected");
    let delivered = crate::fis_support::delivered();
    delivered.deliver(kestrike_tools::host_stop::Signal::Terminate);
    let args = table_args(&fixture, &Inputs::changed(REJECTIONS[0].changes));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = kestrike_tools::fis_controller::entry(
        &crate::fis_support::tree(),
        &args,
        &fixture.environ(&[]),
        &mut out,
        &mut err,
        delivered,
    );
    assert_eq!(code, 2);
    assert_eq!(
        String::from_utf8(out).expect("UTF-8"),
        format!("rejected input: Rejected: {}\n", REJECTIONS[0].sentence)
    );
    assert_eq!(
        delivered.stored(),
        Some(kestrike_tools::host_stop::Signal::Terminate)
    );
}

#[test]
fn help_ahead_of_the_command_s_word_exits_0_with_the_help_on_standard_output() {
    for words in [&["--help"][..], &["-h"], &["--help", "episode"]] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let entered = enter(&args, &Vec::new());
        assert_eq!(
            (entered.code, entered.out.as_str(), entered.err.as_str()),
            (Some(0), kestrike_tools::fis_controller::HELP, ""),
            "{words:?}"
        );
    }
    let entered = enter(&[OsString::from("sweep")], &Vec::new());
    assert_eq!(entered.code, Some(2));
    assert_eq!(
        entered.error_line(),
        Some("argument command: invalid choice: 'sweep' (choose from 'episode', 'campaign')")
    );
}

#[test]
fn a_separator_ahead_of_the_command_s_word_is_read_as_the_word() {
    let invalid = "argument command: invalid choice: '--' (choose from 'episode', 'campaign')";
    let rows: [(&[&str], &str); 5] = [
        (
            &["--", "episode", "--operator", "x", "--profile", "p"],
            invalid,
        ),
        (&["--", "campaign", "--operator", "x"], invalid),
        (&["--", "--"], invalid),
        (
            &["-x", "--", "episode", "--operator", "x", "--profile", "p"],
            invalid,
        ),
        (&["--"], "the following arguments are required: command"),
    ];
    for (words, line) in rows {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let entered = enter(&args, &Vec::new());
        assert_eq!(entered.code, Some(2), "{words:?}");
        assert_eq!(entered.out, "", "{words:?}");
        assert_eq!(entered.error_line(), Some(line), "{words:?}");
    }
}

#[test]
fn a_budget_spelled_in_other_decimal_digits_reads_as_its_ascii_twin() {
    let fixture = Fixture::new("entry-budget-digits");
    let environ = fixture.environ(&[]);
    let mut inputs = Inputs::base();
    inputs.names = vec![Text::from("fis-read-latency"), Text::from("fis-pause")];
    let mut ran = Vec::new();
    for spelled in ["1", "\u{661}", "\u{967}"] {
        let mut args = table_args(&fixture, &inputs);
        args.extend(["--budget-seconds".into(), spelled.into()]);
        fresh_lock(&fixture);
        let entered = enter(&args, &environ);
        assert_eq!(entered.code, Some(2), "{spelled}: {entered:?}");
        assert!(
            entered.out.ends_with(" s, past the 1 s budget\n"),
            "{spelled}: {entered:?}"
        );
        no_call(&fixture, spelled);
        ran.push(entered);
    }
    assert_eq!(ran[0], ran[1]);
    assert_eq!(ran[0], ran[2]);
    let mut args = table_args(&fixture, &inputs);
    args.extend(["--budget-seconds".into(), "1x".into()]);
    let entered = enter(&args, &environ);
    assert_eq!(entered.code, Some(2));
    assert_eq!(
        entered.error_line(),
        Some("argument --budget-seconds: invalid int value: '1x'")
    );
}

#[test]
fn the_reader_gives_the_lane_as_text_and_reads_no_file() {
    let top = std::path::Path::new("/nonexistent/top");
    let args: Vec<OsString> = [
        "campaign",
        "--operator",
        "/nonexistent/operator.json",
        "--lane",
        "/usr/bin/env 'lane stand-in' ''",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    let kestrike_tools::args::Parsed::Run(command) = read(top, &Vec::new(), &args) else {
        panic!("the words are read");
    };
    assert_eq!(
        command.lane(),
        &Text::from("/usr/bin/env 'lane stand-in' ''")
    );
    assert_eq!(
        command.word(),
        kestrike_tools::fis_controller::Word::Campaign
    );
}

#[test]
fn the_request_check_names_each_request_outside_the_nine_shapes_and_clears_its_log() {
    let fixture = Fixture::new("request-check");
    let token = "0123456789abcdef0123456789abcdef";
    let documented = [
        "ec2 describe-volumes --volume-ids vol-0123456789abcdef0 --region us-east-1 --output json"
            .to_owned(),
        format!(
            "fis start-experiment --experiment-template-id EXT1 --client-token start-{token} --tags request=start-{token} --region us-east-1 --output json"
        ),
        "fis list-experiment-templates --region us-east-1 --output json".to_owned(),
    ];
    let outside = [
        "ec2 attach-volume --volume-id vol-0123456789abcdef0 --region us-east-1 --output json"
            .to_owned(),
        format!(
            "fis start-experiment --experiment-template-id EXT1 --client-token start-{token} --tags request=start-{} --region us-east-1 --output json",
            "f".repeat(32)
        ),
        "fis list-experiments --region us-east-1 --output json".to_owned(),
    ];
    let mut log = documented.join("\n");
    log.push('\n');
    fs::write(fixture.at("requests.log"), &log).expect("the log is written");
    assert_eq!(
        fixture.undocumented(),
        Vec::<String>::new(),
        "the nine shapes admit these"
    );
    log.push_str(&outside.join("\n"));
    log.push('\n');
    fs::write(fixture.at("requests.log"), &log).expect("the log is written");
    assert_eq!(fixture.undocumented(), outside.to_vec());
    fixture.clear_requests();
    assert_eq!(fixture.undocumented(), Vec::<String>::new());
}

struct Broken {
    on_write: bool,
}

impl std::io::Write for Broken {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.on_write {
            Err(std::io::Error::from_raw_os_error(libc::EPIPE))
        } else {
            Ok(bytes.len())
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::from_raw_os_error(libc::EPIPE))
    }
}

fn into_broken(
    args: &[OsString],
    environ: &[(OsString, OsString)],
    on_write: bool,
) -> (u8, String) {
    let mut err = Vec::new();
    let code = kestrike_tools::fis_controller::entry(
        &crate::fis_support::tree(),
        args,
        &environ.to_vec(),
        &mut Broken { on_write },
        &mut err,
        crate::fis_support::delivered(),
    );
    (code, String::from_utf8(err).expect("UTF-8"))
}

#[test]
fn a_line_standard_output_refuses_exits_120_with_the_error_on_standard_error() {
    let fixture = Fixture::new("entry-broken-out");
    let environ = fixture.environ(&[]);
    let custody = fixture.at("custody");
    fs::create_dir(&custody).expect("the custody directory is made");
    let holder = fs::File::create(custody.join("fis.lock")).expect("the lock opens");
    holder.lock().expect("the lock is taken");
    let words = |case: &str| match case {
        "help" => vec![OsString::from("--help")],
        "held" => table_args(&fixture, &Inputs::base()),
        _ => table_args(&fixture, &Inputs::changed(REJECTIONS[0].changes)),
    };
    let failed = "fis-controller: standard output: Broken pipe (os error 32)\n";
    for on_write in [true, false] {
        for (case, code) in [("help", 0), ("held", 4), ("rejected", 2)] {
            let args = &words(case);
            assert_eq!(
                into_broken(args, &environ, on_write),
                (120, failed.to_owned()),
                "{case} {on_write}"
            );
            assert_eq!(enter(args, &environ).code, Some(code), "{case}");
        }
    }
    drop(holder);
}

#[test]
fn an_input_file_that_is_no_utf_8_json_is_rejected_input_named_by_its_class() {
    let fixture = Fixture::new("entry-decode");
    let environ = fixture.environ(&[]);
    for (option, bytes, class) in [
        ("--operator", &b"\xff"[..], "UnicodeDecodeError: "),
        ("--operator", b"{", "JSONDecodeError: "),
        ("--manifest", b"\xff", "UnicodeDecodeError: "),
        ("--manifest", b"[", "JSONDecodeError: "),
    ] {
        let mut args = table_args(&fixture, &Inputs::base());
        let path = fixture.at("decoded.json");
        fs::write(&path, bytes).expect("the file is written");
        spelled(&mut args, option, path.into_os_string());
        let entered = enter(&args, &environ);
        assert_eq!(entered.code, Some(2), "{option}: {entered:?}");
        assert!(
            entered.out.starts_with(&format!("rejected input: {class}")),
            "{option}: {entered:?}"
        );
        assert_eq!(entered.err, "", "{option}");
        no_call(&fixture, option);
    }
}

#[test]
fn an_aws_command_that_does_not_split_fails_the_controller_at_its_first_call() {
    let fixture = Fixture::new("entry-aws-split");
    let environ = fixture.environ(&[]);
    let mut args = table_args(&fixture, &Inputs::base());
    spelled(&mut args, "--aws", "aws 'x".into());
    let entered = enter(&args, &environ);
    assert_eq!(entered.code, Some(1), "{entered:?}");
    assert_eq!(
        entered.out,
        "fis-read-latency: INCONCLUSIVE: the controller failed: Stop: No closing quotation\n"
    );
    let receipt = fixture.at("artifacts/fis-fis-read-latency-e1.json");
    let read = crate::fis_support::value(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let section = crate::fis_support::member(&read, &["fis"]);
    assert_eq!(
        crate::fis_support::member(section, &["status"]),
        &kestrike_tools::json::Value::String(Text::from("CONTROLLER_LOST"))
    );
    assert_eq!(fixture.calls(), Vec::<String>::new());
    assert!(
        !fixture.at("artifacts/fis-e1.case.log").exists(),
        "no case started"
    );
    let mut inputs = Inputs::base();
    if let kestrike_tools::json::Value::Object(operator) = &mut inputs.operator {
        operator.insert("volumes", kestrike_tools::json::Value::Array(Vec::new()));
    }
    let mut args = table_args(&fixture, &inputs);
    spelled(&mut args, "--aws", "aws 'x".into());
    fresh_lock(&fixture);
    let entered = enter(&args, &environ);
    assert!(!entered.out.contains("No closing quotation"), "{entered:?}");
    assert!(entered.out.contains("empty target list"), "{entered:?}");
}

#[test]
fn the_stand_ins_named_to_aws_and_lane_split_back_to_their_whole_paths() {
    let fixture = Fixture::new("o'b space");
    for (word, path) in [
        (fixture.aws_word(), &fixture.aws),
        (fixture.lane_word(), &fixture.lane),
    ] {
        let split = kestrike_tools::shell::split(&Text::from(word.as_str())).expect("it splits");
        assert_eq!(split, [Text::from_os(path.as_os_str())], "{word}");
    }
    let args = table_args(&fixture, &Inputs::base());
    let named = |option: &str| {
        let at = args.iter().position(|arg| arg == option).expect("named");
        args[at + 1].clone()
    };
    assert_eq!(named("--aws"), OsString::from(fixture.aws_word()));
    assert_eq!(named("--lane"), OsString::from(fixture.lane_word()));
}

#[test]
fn an_input_file_nested_past_the_reader_s_depth_ends_with_one_line_and_exit_1() {
    let fixture = Fixture::new("entry-depth");
    let environ = fixture.environ(&[]);
    let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
    for option in ["--manifest", "--operator"] {
        for (bytes, code) in [(deep.as_str(), Some(1)), ("[", Some(2))] {
            let mut args = table_args(&fixture, &Inputs::base());
            let path = fixture.at("nested.json");
            fs::write(&path, bytes).expect("the file is written");
            spelled(&mut args, option, path.into_os_string());
            let entered = enter(&args, &environ);
            assert_eq!(entered.code, code, "{option}: {entered:?}");
            if code == Some(1) {
                assert_eq!(entered.out, "", "{option}");
                assert!(
                    entered.err.starts_with("fis-controller: RecursionError: ")
                        && entered.err.lines().count() == 1,
                    "{option}: {entered:?}"
                );
            } else {
                assert!(entered.out.starts_with("rejected input: JSONDecodeError: "));
            }
            no_call(&fixture, option);
        }
    }
}

#[test]
fn a_campaign_reads_its_profiles_from_the_environment_it_is_given() {
    let fixture = Fixture::new("entry-profiles-environ");
    let mut inputs = Inputs::base();
    inputs.names = vec![Text::from("fis-read-latency"), Text::from("fis-pause")];
    let mut args = table_args(&fixture, &inputs);
    let at = args
        .iter()
        .position(|arg| arg == "--profiles")
        .expect("the words name --profiles");
    args.drain(at..at + 2);
    let named = OsString::from("fis-paus");
    assert_ne!(
        std::env::var_os("KESTRIKE_FIS_PROFILES").as_ref(),
        Some(&named),
        "the test process names other profiles"
    );
    let undeclared =
        "rejected input: Rejected: KESTRIKE_FIS_PROFILES names undeclared profiles ['fis-paus']\n";
    let none = "rejected input: Rejected: KESTRIKE_FIS_PROFILES names no profile, so the contract would qualify nothing; name the provisioned profiles\n";
    let rows = [
        (Some(named.clone()), Vec::new(), undeclared),
        (None, Vec::new(), none),
        (
            Some(named),
            vec![OsString::from("--profiles"), OsString::new()],
            none,
        ),
    ];
    for (variable, extra, line) in rows {
        let environ = fixture.environ(&[("KESTRIKE_FIS_PROFILES", variable.clone())]);
        let mut words = args.clone();
        words.extend(extra.iter().cloned());
        fresh_lock(&fixture);
        let entered = enter(&words, &environ);
        assert_eq!(
            (entered.code, entered.out.as_str()),
            (Some(2), line),
            "{variable:?} {extra:?}"
        );
        no_call(&fixture, line);
    }
}

fn current_boot() -> String {
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").expect("the boot reads");
    let boot = boot.trim_end().to_owned();
    assert_eq!(boot.len(), 36, "the boot identity is a UUID: {boot:?}");
    boot
}

fn other_boot() -> String {
    let boot = current_boot();
    let flipped = if boot.starts_with('0') { "1" } else { "0" };
    format!("{flipped}{}", &boot[1..])
}

const UNREADABLE: &str = r#"{"profile": "fis-read", "role": "owner", "episode": "x"}"#;

const DURABLE: &str = r#"{"pgid": 7, "durable": true, "profile": "fis-read", "role": "owner", "episode": "x", "custody": "abandoned"}"#;

fn removable() -> String {
    format!(
        r#"{{"pgid": 7, "boot": "{}", "members": {{}}}}"#,
        other_boot()
    )
}

fn plant(fixture: &Fixture, markers: &[(&str, &str)]) -> std::path::PathBuf {
    let custody = fixture.at("custody");
    fs::create_dir(&custody).expect("the custody directory is made");
    for (name, text) in markers {
        fs::write(custody.join(name), text).expect("the marker is planted");
    }
    custody
}

fn held_line(custody: &std::path::Path, held: &[String]) -> String {
    let listed: Vec<String> = held.iter().map(|text| format!("'{text}'")).collect();
    format!(
        "custody held on this host: [{}]; contain the groups and remove their markers under {} before any FIS profile runs here\n",
        listed.join(", "),
        custody.display()
    )
}

fn both() -> Inputs {
    let mut inputs = Inputs::base();
    inputs.names = vec![Text::from("fis-read-latency"), Text::from("fis-pause")];
    inputs
}

#[test]
fn held_custody_markers_refuse_an_episode_and_a_campaign_with_the_whole_line_and_exit_4() {
    for (label, inputs) in [("episode", Inputs::base()), ("campaign", both())] {
        let fixture = Fixture::new(&format!("entry-held-{label}"));
        let custody = plant(&fixture, &[("a.json", UNREADABLE), ("b.json", DURABLE)]);
        let entered = enter(&table_args(&fixture, &inputs), &fixture.environ(&[]));
        let held = [
            format!("{} (unreadable)", custody.join("a.json").display()),
            format!(
                "fis-read/owner (episode x): abandoned; remove {} once the hazard is confirmed over",
                custody.join("b.json").display()
            ),
        ];
        assert_eq!(entered.code, Some(4), "{label}: {entered:?}");
        assert_eq!(entered.out, held_line(&custody, &held), "{label}");
        assert_eq!(entered.err, "", "{label}");
        no_call(&fixture, label);
    }
}

#[test]
fn the_host_s_reservation_is_taken_before_the_custody_markers_are_read() {
    let fixture = Fixture::new("entry-reservation-order");
    let removable = removable();
    let custody = plant(
        &fixture,
        &[("a.json", UNREADABLE), ("c.json", removable.as_str())],
    );
    let busy = format!(
        "another sweep or FIS controller holds this host through {}\n",
        custody.join("fis.lock").display()
    );
    let holder = fs::File::create(custody.join("fis.lock")).expect("the lock opens");
    holder.lock().expect("the lock is taken");
    let mut undeclared = Inputs::base();
    undeclared.names = vec![Text::from("no-such-profile")];
    let mut undeclared_campaign = both();
    undeclared_campaign.names[1] = Text::from("no-such-profile");
    for (label, inputs) in [
        ("declared", Inputs::base()),
        ("an undeclared profile", undeclared),
        ("a campaign with an undeclared profile", undeclared_campaign),
    ] {
        let entered = enter(&table_args(&fixture, &inputs), &fixture.environ(&[]));
        assert_eq!(
            (entered.code, entered.out.as_str(), entered.err.as_str()),
            (Some(4), busy.as_str(), ""),
            "{label}"
        );
        assert_eq!(
            fs::read_to_string(custody.join("c.json")).expect("the marker stays"),
            removable,
            "{label}: the markers are read behind the reservation"
        );
        no_call(&fixture, label);
    }
    drop(holder);
    fresh_lock(&fixture);
    let entered = enter(
        &table_args(&fixture, &Inputs::base()),
        &fixture.environ(&[]),
    );
    let held = [format!("{} (unreadable)", custody.join("a.json").display())];
    assert_eq!(entered.code, Some(4), "{entered:?}");
    assert_eq!(entered.out, held_line(&custody, &held));
    assert!(
        crate::fis_support::absent(&custody.join("c.json")),
        "with the reservation free the read removes the marker of another boot"
    );
    no_call(&fixture, "the reservation free");
}

#[test]
fn a_platform_refused_before_the_custody_step_leaves_the_custody_directory_unmade() {
    let fixture = Fixture::new("entry-custody-unmade");
    let custody = fixture.at("custody");
    let mut inputs = Inputs::base();
    inputs.names = vec![Text::from("no-such-profile")];
    let args = table_args(&fixture, &inputs);
    let refused = fixture.environ(&[("KESTRIKE_HARDWARE_PLATFORM", Some("no-such-row".into()))]);
    let entered = enter(&args, &refused);
    assert_eq!(entered.code, Some(2), "{entered:?}");
    assert!(
        entered.out.starts_with("rejected input: Rejected: ")
            && !entered.out.contains("no FIS profile"),
        "{entered:?}"
    );
    assert!(crate::fis_support::absent(&custody), "{entered:?}");
    no_call(&fixture, "the platform refused");
    let entered = enter(&args, &fixture.environ(&[]));
    assert_eq!(
        entered.out,
        "rejected input: Rejected: no FIS profile 'no-such-profile'\n"
    );
    assert!(
        custody.is_dir(),
        "the run past the platform makes the custody directory"
    );
    no_call(&fixture, "the platform admitted");
}
