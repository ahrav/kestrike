use std::ffi::OsString;
use std::fs;

use kestrike_tools::fis_controller::{read, read_with_lane};
use kestrike_tools::json::Text;

use crate::fis_support::Inputs;
use crate::fis_support::entered::{
    Entered, UNREADABLE, enter, spelled, table_args, table_expected,
};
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
            Text::from("bash"),
            Text::from("/opt/o'brien tools/checkout/scripts/tool.sh"),
            Text::from("hardware-lane"),
        ]
    );
}

/// When `--lane` is omitted, the library reader returns the checkout's launcher command as the
/// lane, and the tool's root passes its own executable. `--lane` names the lane for both callers.
#[test]
fn each_caller_s_default_lane_stands_where_the_words_name_none() {
    let top = std::path::Path::new("/nonexistent/top");
    let lane_of = |words: &[&str], lane: Option<Text>| {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        match read_with_lane(top, &Vec::new(), &args, lane) {
            kestrike_tools::args::Parsed::Run(command) => command.lane().clone(),
            _ => panic!("the words are read"),
        }
    };
    let unnamed = ["campaign", "--operator", "o.json"];
    let named = [
        "campaign",
        "--operator",
        "o.json",
        "--lane",
        "/bin/true lane",
    ];
    let own = kestrike_tools::tools::fis_controller::own_lane(top).expect("the executable's path");
    let executable = std::env::current_exe().expect("the executable");
    assert_eq!(
        kestrike_tools::shell::split(&own).expect("the root's lane splits"),
        [
            Text::from_os(executable.as_os_str()),
            Text::from("/nonexistent/top"),
            Text::from("hardware-lane"),
        ]
    );
    let launcher = Text::from("bash /nonexistent/top/scripts/tool.sh hardware-lane");
    assert_eq!(lane_of(&unnamed, None), launcher);
    assert_eq!(lane_of(&unnamed, Some(own.clone())), own);
    for lane in [None, Some(own)] {
        assert_eq!(lane_of(&named, lane), Text::from("/bin/true lane"));
    }
}

#[test]
fn each_row_of_the_entry_s_own_rejections_is_rejected_input_with_no_call() {
    let labels = ["entry-own", "entry-o'wn \"q"];
    for (row, label) in crate::fis_support::entry_rejections::rows()
        .into_iter()
        .flat_map(|row| labels.map(|label| (row, label)))
    {
        let fixture = Fixture::new(label);
        let (args, environ) = (row.arrange)(&fixture);
        let entered = enter(&args, &environ);
        crate::fis_support::entry_rejections::unlocked(&fixture);
        assert_eq!(
            (entered.code, entered.out, entered.err.as_str()),
            (Some(2), fixture.scratch.filled(row.out), ""),
            "{} (line {}) under {label}",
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
        let named = format!(
            "No such file or directory: {}",
            Text::from(format!("{dir}/missing.json").as_str()).repr()
        );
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
fn a_separator_or_a_negative_number_ahead_of_the_command_s_word_is_read_as_the_word() {
    let invalid = "argument command: invalid choice: '--' (choose from 'episode', 'campaign')";
    let digit = "argument command: invalid choice: '-\u{663}' (choose from 'episode', 'campaign')";
    let rows: [(&[&str], &str); 7] = [
        (&["-\u{663}", "-h"], digit),
        (&["-\u{663}", "episode", "-h"], digit),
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
        "uncaught" => {
            let mut args = table_args(&fixture, &Inputs::base());
            let path = fixture.at("nested.json");
            fs::write(&path, "[".repeat(992)).expect("the file is written");
            spelled(&mut args, "--manifest", path.into_os_string());
            args
        }
        _ => table_args(&fixture, &Inputs::changed(REJECTIONS[0].changes)),
    };
    let failed = "fis-controller: standard output: Broken pipe (os error 32)\n";
    for on_write in [true, false] {
        for (case, code) in [("help", 0), ("held", 4), ("rejected", 2), ("uncaught", 1)] {
            let args = &words(case);
            let (broken, err) = into_broken(args, &environ, on_write);
            let entered = enter(args, &environ);
            assert_eq!(entered.code, Some(code), "{case}");
            assert_eq!(
                (broken, err),
                (120, format!("{}{failed}", entered.err)),
                "{case} {on_write}: the run's own lines, then the failed stream's"
            );
        }
    }
    drop(holder);
}

#[test]
fn a_verdict_an_unrun_or_the_matrix_line_that_standard_output_refuses_is_rejected_input() {
    let fixture = Fixture::new("entry-refused-line");
    let environ = fixture.environ(&[]);
    let mut inputs = Inputs::base();
    inputs.names = vec![Text::from("fis-read-latency"), Text::from("fis-pause")];
    crate::fis_support::place(&mut inputs.operator, &["volumes"], Some("[]"));
    let args = table_args(&fixture, &inputs);
    let verdict = "fis-read-latency: INVALID: empty target list\n";
    let unrun = "- fis-write-latency: unrun; this host is not provisioned for it\n";
    let rejected = "rejected input: BrokenPipeError: [Errno 32] Broken pipe\n";
    let rows = [
        ("fis-read-latency: ", String::new()),
        ("- fis-write-latency: unrun", verdict.to_owned()),
        ("- the matrix credits", String::new()),
    ];
    for (refused, before) in rows {
        fresh_lock(&fixture);
        let mut out = crate::fis_support::close_out::Refusing::of(Some(refused), 0);
        let mut err = Vec::new();
        let code = kestrike_tools::fis_controller::entry(
            &crate::fis_support::tree(),
            &args,
            &environ.clone(),
            &mut out,
            &mut err,
            crate::fis_support::delivered(),
        );
        let taken = String::from_utf8(out.taken).expect("UTF-8");
        assert_eq!(code, 2, "{refused}: {taken}");
        assert!(taken.ends_with(rejected), "{refused}: {taken}");
        if refused.starts_with("- the matrix") {
            assert!(
                taken.starts_with(verdict) && taken.contains(unrun),
                "{taken}"
            );
            assert_eq!(taken.matches("unrun").count(), 5, "{taken}");
        } else {
            assert_eq!(taken, format!("{before}{rejected}"), "{refused}");
        }
    }
    fresh_lock(&fixture);
    let whole = enter(&args, &environ);
    assert_eq!(whole.code, Some(2), "{whole:?}");
    assert!(
        whole.out.starts_with(verdict) && whole.out.contains(unrun),
        "{whole:?}"
    );
    assert!(whole.out.ends_with("; 5 unrun\n"), "{whole:?}");
    assert!(!whole.out.contains("rejected input"), "{whole:?}");
    assert_eq!(fixture.calls(), Vec::<String>::new());

    // A standard output that takes each write and fails each flush. No line is flushed behind its
    // write, so the campaign passes the unrun line of `fis-write-latency`, runs `fis-pause` behind
    // it and ends at the run's last flush: standard error holds the receipt's line of each of the
    // two profiles in the order they ran, then the failed stream's line. A campaign that flushes
    // behind each line ends at that unrun line, with the first receipt's line alone.
    fresh_lock(&fixture);
    let receipt = |profile: &str| {
        let name = format!("fis-{profile}-e1-{profile}.json");
        format!(
            "receipt: {}\n",
            fixture.at("artifacts").join(name).display()
        )
    };
    assert_eq!(
        into_broken(&args, &environ, false),
        (
            120,
            format!(
                "{}{}fis-controller: standard output: Broken pipe (os error 32)\n",
                receipt("fis-read-latency"),
                receipt("fis-pause")
            )
        ),
        "a flush that fails ends the campaign at its last flush alone"
    );
    assert_eq!(fixture.calls(), Vec::<String>::new());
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
        ("--operator", b"\xff\xfe{\x00}\x00", "UnicodeDecodeError: "),
        ("--manifest", b"\xff\xfe{\x00}\x00", "UnicodeDecodeError: "),
        ("--operator", b"{\x00}\x00", "JSONDecodeError: "),
        (
            "--manifest",
            b"\x00\x00\xfe\xff\x00\x00\x00{\x00\x00\x00}",
            "UnicodeDecodeError: ",
        ),
        ("--operator", b"\xef\xbb\xbf{}", "JSONDecodeError: "),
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

    let mut inputs = Inputs::base();
    crate::fis_support::place(&mut inputs.operator, &["volumes"], Some("[]"));
    let mut args = table_args(&fixture, &inputs);
    let at = args
        .iter()
        .position(|arg| arg == "--manifest")
        .expect("the words name the manifest");
    let admitted = fs::read_to_string(&args[at + 1]).expect("the manifest reads");
    let control = enter(&args, &environ);
    assert_eq!(
        (control.code, control.out.as_str()),
        (Some(2), "fis-read-latency: INVALID: empty target list\n"),
        "the manifest in UTF-8 is admitted and the episode ends with a receipt"
    );
    let receipt = fixture.at("artifacts/fis-fis-read-latency-e1.json");
    assert!(receipt.exists(), "{control:?}");
    fs::remove_file(&receipt).expect("the receipt is removed");
    let mut wide = vec![0xff, 0xfe];
    wide.extend(admitted.encode_utf16().flat_map(u16::to_le_bytes));
    let path = fixture.at("wide.json");
    fs::write(&path, wide).expect("the file is written");
    spelled(&mut args, "--manifest", path.into_os_string());
    fresh_lock(&fixture);
    let entered = enter(&args, &environ);
    assert_eq!(entered.code, Some(2), "{entered:?}");
    assert!(
        entered
            .out
            .starts_with("rejected input: UnicodeDecodeError: "),
        "the same manifest in UTF-16 is rejected ahead of the reservation: {entered:?}"
    );
    assert!(!receipt.exists(), "no receipt: {entered:?}");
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

fn nested_line(entered: &Entered, at: usize) {
    assert_eq!(entered.code, Some(1), "{entered:?}");
    assert_eq!(entered.out, "", "{entered:?}");
    assert_eq!(
        entered.err,
        format!(
            "fis-controller: RecursionError: an array or an object is nested 992 deep at byte {at}\n"
        )
    );
}

/// The profiles file and the operator file are read to a nesting of 991 arrays or objects, and a
/// file that opens a 992nd ends the run with one line and exit 1 before the custody directory is
/// made: brackets alone, a constant inside them, or a syntax error behind them. A bracket inside a
/// string opens nothing, and a file the reader refuses ahead of its 992nd bracket is rejected
/// input. The profiles file is read behind a byte-order mark, which the operator file's read
/// refuses.
#[test]
fn an_input_file_nested_992_deep_ends_with_one_line_and_exit_1_and_one_nested_991_deep_is_read() {
    let fixture = Fixture::new("entry-depth");
    let environ = fixture.environ(&[]);
    let open = |depth: usize| "[".repeat(depth);
    let arrays = |depth: usize, inner: &str| format!("{}{inner}{}", open(depth), "]".repeat(depth));
    let objects = |depth: usize| {
        format!(
            "{}{{}}{}",
            "{\"a\":".repeat(depth - 1),
            "}".repeat(depth - 1)
        )
    };
    let quoted = format!("[\"{}\\\"{}\"]", open(600), "{".repeat(600));
    for option in ["--manifest", "--operator"] {
        let run = |text: &str| {
            let mut args = table_args(&fixture, &Inputs::base());
            let path = fixture.at("nested.json");
            fs::write(&path, text).expect("the file is written");
            spelled(&mut args, option, path.into_os_string());
            let entered = enter(&args, &environ);
            no_call(&fixture, option);
            assert!(
                !fixture.at("custody").exists(),
                "{option}: the run ended before the custody directory"
            );
            entered
        };
        for refused in [
            arrays(992, ""),
            arrays(994, ""),
            arrays(1000, ""),
            arrays(1001, ""),
            arrays(2000, ""),
            arrays(992, "NaN"),
            arrays(992, "Infinity"),
            arrays(992, "-Infinity"),
            arrays(993, "1"),
            arrays(994, "null"),
            format!("{}1 2", open(992)),
            format!("{}\"abc", open(992)),
            format!("{}x", open(992)),
            open(992),
        ] {
            nested_line(&run(&refused), 991);
        }
        nested_line(&run(&objects(992)), 5 * 991);
        let marked = run(&format!("\u{feff}{}", arrays(992, "")));
        if option == "--manifest" {
            nested_line(&marked, 991);
        } else {
            assert_eq!(marked.code, Some(2), "a byte-order mark: {marked:?}");
        }
        let read = if option == "--manifest" {
            "rejected input: Rejected: the FIS profiles file is not an object\n"
        } else {
            "rejected input: Rejected: the operator contract is list, not an object\n"
        };
        for inner in [
            "",
            "NaN",
            "Infinity",
            "-Infinity",
            "1",
            "\"a\"",
            "true",
            "null",
        ] {
            let entered = run(&arrays(991, inner));
            assert_eq!(
                (entered.code, entered.out.as_str(), entered.err.as_str()),
                (Some(2), read, ""),
                "{option}: {inner:?} inside 991 arrays is read, and the check names what it read"
            );
        }
        let entered = run(&quoted);
        assert_eq!(
            (entered.code, entered.out.as_str(), entered.err.as_str()),
            (Some(2), read, ""),
            "{option}: brackets inside a string open nothing"
        );
        for (taken, class) in [
            (objects(991), "Rejected"),
            (format!("{}1 2", open(991)), "JSONDecodeError"),
            (format!("{}\"abc", open(991)), "JSONDecodeError"),
            (format!("{}x", open(991)), "JSONDecodeError"),
            (format!("[x{}", open(992)), "JSONDecodeError"),
        ] {
            let entered = run(&taken);
            assert_eq!(entered.code, Some(2), "{option}: {entered:?}");
            assert!(
                entered
                    .out
                    .starts_with(&format!("rejected input: {class}: "))
                    && entered.err.is_empty(),
                "{option}: {entered:?}"
            );
        }
    }
}

/// A profiles file that every check admits, with one more member that nests arrays `arrays` deep.
fn with_member(fixture: &Fixture, inputs: &Inputs, arrays: usize) -> Vec<OsString> {
    let args = table_args(fixture, inputs);
    let line = kestrike_tools::json::line(&inputs.profiles);
    let body = line.strip_suffix('}').expect("the profiles are an object");
    let nested = format!("{}{}", "[".repeat(arrays), "]".repeat(arrays));
    fs::write(
        fixture.at("fis-profiles.json"),
        format!("{body}, \"unread\": {nested}}}"),
    )
    .expect("the profiles are written");
    args
}

#[test]
fn a_profiles_file_with_an_unread_member_nested_992_deep_is_refused_before_the_reservation() {
    let fixture = Fixture::new("entry-depth-member");
    let environ = fixture.environ(&[]);
    let mut inputs = Inputs::base();
    inputs.names = vec![Text::from("fis-read-latency"), Text::from("fis-pause")];
    crate::fis_support::place(&mut inputs.operator, &["volumes"], Some("[]"));
    let entered = enter(&with_member(&fixture, &inputs, 991), &environ);
    assert_eq!(entered.code, Some(1), "{entered:?}");
    assert_eq!(entered.out, "", "{entered:?}");
    assert!(
        entered.err.starts_with(
            "fis-controller: RecursionError: an array or an object is nested 992 deep at byte "
        ) && entered.err.lines().count() == 1,
        "{entered:?}"
    );
    no_call(&fixture, "a member nested 992 deep");
    assert!(
        !fixture.at("custody").exists(),
        "the run ended before the reservation"
    );

    let control = enter(&with_member(&fixture, &inputs, 990), &environ);
    assert_eq!(control.code, Some(2), "{control:?}");
    assert!(
        control
            .out
            .starts_with("fis-read-latency: INVALID: empty target list\n")
            && control.out.ends_with("; 5 unrun\n"),
        "a member nested 991 deep is read and the campaign runs: {control:?}"
    );
    assert!(
        fixture.at("custody").join("fis.lock").exists(),
        "the control took the reservation"
    );
}

/// The words of a campaign over two profiles under calls of 3,000,000 s, past the range of a call's
/// timeout, with the bounds the checks then need.
fn wide_calls(fixture: &Fixture) -> Vec<OsString> {
    let mut inputs = Inputs::base();
    inputs.names = vec![Text::from("fis-read-latency"), Text::from("fis-pause")];
    inputs.aws_seconds = 3_000_000.0;
    inputs.grace = 1e12;
    for name in ["fis-read-latency", "fis-pause"] {
        let case = &["profiles", name, "case_seconds"];
        crate::fis_support::place(&mut inputs.profiles, case, Some("1000000000000"));
    }
    let mut args = table_args(fixture, &inputs);
    spelled(&mut args, "--budget-seconds", "100000000000000".into());
    args
}

fn receipts(fixture: &Fixture) -> Vec<String> {
    let Ok(entries) = fs::read_dir(fixture.at("artifacts")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| {
            let name = entry.expect("the entry reads").file_name();
            name.to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}

/// A program that starts and reads no state of a fixture. The entry starts the `--aws` child under
/// the test process's own environment, so a stand-in of the fixture would look for a state the
/// case did not give it.
const STARTS: &str = "/usr/bin/true";

#[test]
fn a_call_limit_past_its_range_is_no_reply_where_the_aws_command_names_no_program() {
    let fixture = Fixture::new("entry-wide o'absent");
    let environ = fixture.environ(&[]);
    let mut args = wide_calls(&fixture);
    let absent = fixture.at("no-such-aws");
    let quoted = kestrike_tools::shell::join([&Text::from_os(absent.as_os_str())]);
    assert_eq!(
        kestrike_tools::shell::split(&quoted).expect("the word splits"),
        [Text::from_os(absent.as_os_str())],
        "the option names one program, the absent path"
    );
    spelled(&mut args, "--aws", quoted.to_os().expect("a path"));
    let entered = enter(&args, &environ);
    assert_eq!(entered.code, Some(1), "{entered:?}");
    assert_eq!(
        entered.out,
        "fis-read-latency: INCONCLUSIVE: the volumes could not be described\n\
         - fis-write-latency: unrun; this host is not provisioned for it\n\
         fis-pause: INCONCLUSIVE: the volumes could not be described\n\
         - fis-family-stop: unrun; this host is not provisioned for it\n\
         - fis-read-latency-multi-attach: unrun; this host is not provisioned for it\n\
         - fis-write-latency-multi-attach: unrun; this host is not provisioned for it\n\
         - fis-family-stop-multi-attach: unrun; this host is not provisioned for it\n\
         - the matrix credits only with every profile HELD; 5 unrun\n"
    );
    assert_eq!(
        receipts(&fixture),
        [
            "fis-fis-pause-e1-fis-pause.json",
            "fis-fis-read-latency-e1-fis-read-latency.json"
        ]
    );
    assert_eq!(entered.err.matches("receipt: ").count(), 2, "{entered:?}");
    assert_eq!(fixture.calls(), Vec::<String>::new());

    let fixture = Fixture::new("entry-wide-started");
    let environ = fixture.environ(&[]);
    let mut args = wide_calls(&fixture);
    assert!(fs::metadata(STARTS).is_ok(), "{STARTS} stands on this host");
    spelled(&mut args, "--aws", STARTS.into());
    let started = enter(&args, &environ);
    assert_eq!(
        (started.code, started.out.as_str(), started.err.as_str()),
        (
            Some(1),
            "",
            "fis-controller: OverflowError: a call of 3000000 s passes the range of the call's timeout\n"
        ),
        "a command that starts gives the limit's overflow"
    );
    assert_eq!(receipts(&fixture), Vec::<String>::new());
}

/// A region that holds U+0000 makes each request one that an argument cannot carry. Such a request
/// still meets the check of the `--aws` command: with an open quotation the controller fails at its
/// first call, whatever the call's seconds, and with a command that splits the describe reads as no
/// reply.
#[test]
fn a_request_no_argument_can_carry_still_fails_on_an_aws_command_that_does_not_split() {
    let fixture = Fixture::new("entry-nul-region");
    let environ = fixture.environ(&[]);
    let mut inputs = Inputs::base();
    let region = &["region"];
    crate::fis_support::place(&mut inputs.operator, region, Some("\"us-east-\\u00001\""));
    let failed =
        "fis-read-latency: INCONCLUSIVE: the controller failed: Stop: No closing quotation\n";
    let unanswered = "fis-read-latency: INCONCLUSIVE: the volumes could not be described\n";
    for (aws, seconds, line) in [
        (Some("aws 'x"), None, failed),
        (Some("aws 'x"), Some("0"), failed),
        (None, None, unanswered),
        (None, Some("0"), unanswered),
    ] {
        let mut args = table_args(&fixture, &inputs);
        if let Some(aws) = aws {
            spelled(&mut args, "--aws", aws.into());
        }
        if let Some(seconds) = seconds {
            spelled(&mut args, "--aws-seconds", seconds.into());
        }
        fresh_lock(&fixture);
        let entered = enter(&args, &environ);
        assert_eq!(
            (entered.code, entered.out.as_str()),
            (Some(1), line),
            "{aws:?} {seconds:?}: {entered:?}"
        );
        let receipt = fixture.at("artifacts/fis-fis-read-latency-e1.json");
        let read =
            crate::fis_support::value(&fs::read_to_string(&receipt).expect("the receipt reads"));
        let status = crate::fis_support::member(&read, &["fis", "status"]);
        let expected = if aws.is_some() {
            "CONTROLLER_LOST"
        } else {
            "NOT_STARTED"
        };
        assert_eq!(
            status,
            &kestrike_tools::json::Value::String(Text::from(expected)),
            "{aws:?} {seconds:?}"
        );
        assert_eq!(fixture.calls(), Vec::<String>::new(), "{aws:?} {seconds:?}");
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

const DURABLE: &str = r#"{"pgid": 7, "durable": true, "profile": "fis-read", "role": "owner", "episode": "x", "custody": "abandoned"}"#;

fn removable() -> String {
    format!(
        r#"{{"pgid": 7, "boot": "{}", "members": {{}}}}"#,
        other_boot()
    )
}

pub(super) fn plant(fixture: &Fixture, markers: &[(&str, &str)]) -> std::path::PathBuf {
    let custody = fixture.at("custody");
    fs::create_dir(&custody).expect("the custody directory is made");
    for (name, text) in markers {
        fs::write(custody.join(name), text).expect("the marker is planted");
    }
    custody
}

fn held_line(custody: &std::path::Path, held: &[String]) -> String {
    let listed: Vec<String> = held
        .iter()
        .map(|text| Text::from(text.as_str()).repr())
        .collect();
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
fn a_marker_at_an_episode_s_name_ends_the_entry_held_and_stays_as_it_stood() {
    for (label, inputs) in [("episode", Inputs::base()), ("campaign", both())] {
        let fixture = Fixture::new(&format!("entry-held-at-the-name-{label}"));
        let name = if inputs.names.len() > 1 {
            format!("fis-{}-{}.json", inputs.episode, inputs.names[0])
        } else {
            format!("fis-{}.json", inputs.episode)
        };
        let custody = plant(&fixture, &[(name.as_str(), DURABLE)]);
        let marker = custody.join(&name);
        let entered = enter(&table_args(&fixture, &inputs), &fixture.environ(&[]));
        let held = [format!(
            "fis-read/owner (episode x): abandoned; remove {} once the hazard is confirmed over",
            marker.display()
        )];
        assert_eq!(entered.code, Some(4), "{label}: {entered:?}");
        assert_eq!(entered.out, held_line(&custody, &held), "{label}");
        assert_eq!(entered.err, "", "{label}");
        assert_eq!(
            fs::read_to_string(&marker).expect("the marker stays"),
            DURABLE,
            "{label}: the marker at the episode's name stands as it stood"
        );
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

#[test]
fn a_runner_that_is_root_drops_the_row_of_mode_0500_alone() {
    use crate::fis_support::entry_rejections::{ENTRY_REJECTIONS, rows_for};
    let mode = "a custody directory of mode 0500";
    let cases = |root: bool| -> Vec<&str> { rows_for(root).iter().map(|row| row.case).collect() };
    let all: Vec<&str> = ENTRY_REJECTIONS.iter().map(|row| row.case).collect();
    assert_eq!(cases(false), all);
    assert!(all.contains(&mode));
    let kept: Vec<&str> = all.iter().copied().filter(|case| *case != mode).collect();
    assert_eq!(cases(true), kept);
    use crate::fis_support::entry_rejections::{SKIPPED_FOR_ROOT, skipped};
    assert_eq!(skipped(true), Some(SKIPPED_FOR_ROOT));
    assert_eq!(skipped(false), None);
}

/// The entry's exit code and standard output for `args`, with `err` as its standard error.
fn into_err(
    args: &[OsString],
    environ: &[(OsString, OsString)],
    err: &mut dyn std::io::Write,
) -> (u8, String) {
    let mut out = Vec::new();
    let code = kestrike_tools::fis_controller::entry(
        &crate::fis_support::tree(),
        args,
        &environ.to_vec(),
        &mut out,
        err,
        crate::fis_support::delivered(),
    );
    (code, String::from_utf8(out).expect("UTF-8"))
}

fn into_broken_err(args: &[OsString], environ: &[(OsString, OsString)]) -> (u8, String) {
    into_err(args, environ, &mut Broken { on_write: true })
}

/// The base episode's words with `--aws` naming the absent `no-such-aws`, so the episode ends
/// `INCONCLUSIVE` at the target check with a receipt.
fn undescribed(fixture: &Fixture) -> Vec<OsString> {
    let absent = fixture.at("no-such-aws");
    let quoted = kestrike_tools::shell::join([&Text::from_os(absent.as_os_str())]);
    let mut args = table_args(fixture, &Inputs::base());
    spelled(&mut args, "--aws", quoted.to_os().expect("a path"));
    args
}

#[test]
fn a_line_standard_error_refuses_changes_the_exit_where_its_write_is_checked() {
    let fixture = Fixture::new("entry-broken-err");
    let environ = fixture.environ(&[]);
    let refused = [OsString::from("sweep")];
    assert_eq!(enter(&refused, &environ).code, Some(2));
    assert_eq!(
        into_broken_err(&refused, &environ),
        (120, String::new()),
        "a refused command line whose text standard error refuses"
    );
    assert_eq!(
        into_err(&refused, &environ, &mut Broken { on_write: false }),
        (120, String::new()),
        "a refused command line whose text standard error takes and whose flush fails"
    );

    let mut nested = table_args(&fixture, &Inputs::base());
    let path = fixture.at("nested.json");
    fs::write(&path, "[".repeat(992)).expect("the file is written");
    spelled(&mut nested, "--manifest", path.into_os_string());
    let whole = enter(&nested, &environ);
    assert_eq!(whole.code, Some(1), "{whole:?}");
    assert!(whole.err.starts_with("fis-controller: RecursionError: "));
    assert_eq!(
        into_broken_err(&nested, &environ),
        (120, String::new()),
        "the line of an uncaught error that standard error refuses"
    );

    let args = undescribed(&fixture);
    let verdict = "fis-read-latency: INCONCLUSIVE: the volumes could not be described\n";
    let rejected = "rejected input: BrokenPipeError: [Errno 32] Broken pipe\n";
    fresh_lock(&fixture);
    let whole = enter(&args, &environ);
    assert_eq!((whole.code, whole.out.as_str()), (Some(1), verdict));
    assert!(whole.err.starts_with("receipt: "), "{whole:?}");
    let receipt = fixture.at("artifacts/fis-fis-read-latency-e1.json");
    let written = fs::read(&receipt).expect("the control wrote its receipt");
    let custody = crate::fis_support::listing(&fixture.at("custody"));
    fs::remove_file(&receipt).expect("the control's receipt is removed");
    fresh_lock(&fixture);
    assert_eq!(
        into_broken_err(&args, &environ),
        (120, format!("{verdict}{rejected}")),
        "the receipt's line that standard error refuses is rejected input, and the run exits 120"
    );
    assert_eq!(
        fs::read(&receipt).expect("the receipt is written"),
        written,
        "the receipt holds the bytes the control wrote"
    );
    assert_eq!(
        crate::fis_support::listing(&fixture.at("custody")),
        custody,
        "the custody directory holds what the control left"
    );

    fs::remove_file(&receipt).expect("the receipt of the run before is removed");
    fs::create_dir(&receipt).expect("a directory stands at the receipt's name");
    fs::write(receipt.join("kept"), "").expect("the directory holds a file");
    fresh_lock(&fixture);
    let whole = enter(&args, &environ);
    assert_eq!((whole.code, whole.out.as_str()), (Some(1), verdict));
    assert!(whole.err.starts_with("receipt unwritten: "), "{whole:?}");
    fresh_lock(&fixture);
    assert_eq!(
        into_broken_err(&args, &environ),
        (120, rejected.to_owned()),
        "the line of an unwritten receipt that standard error refuses"
    );

    let help = [OsString::from("--help")];
    let mut named = Vec::new();
    let code = kestrike_tools::fis_controller::entry(
        &crate::fis_support::tree(),
        &help,
        &environ.clone(),
        &mut Broken { on_write: true },
        &mut named,
        crate::fis_support::delivered(),
    );
    let named = String::from_utf8(named).expect("UTF-8");
    assert_eq!(code, 120, "{named}");
    assert!(
        named.starts_with("fis-controller: standard output: "),
        "{named}"
    );
    let code = kestrike_tools::fis_controller::entry(
        &crate::fis_support::tree(),
        &help,
        &environ.clone(),
        &mut Broken { on_write: true },
        &mut Broken { on_write: true },
        crate::fis_support::delivered(),
    );
    assert_eq!(
        code, 120,
        "the line that names a failed standard output is written with its result unchecked"
    );
}

#[test]
fn a_run_that_writes_no_line_on_standard_error_keeps_its_exit_where_the_stream_refuses() {
    let rejected = Fixture::new("entry-broken-err-rejected");
    let marked = Fixture::new("entry-broken-err-marked");
    let custody = plant(&marked, &[("a.json", "no json")]);
    let held = [format!("{} (unreadable)", custody.join("a.json").display())];
    let locked = Fixture::new("entry-broken-err-locked");
    let lock = plant(&locked, &[]).join("fis.lock");
    let holder = fs::File::create(&lock).expect("the lock opens");
    holder.lock().expect("the lock is taken");
    let rows = [
        (
            &rejected,
            Inputs::changed(REJECTIONS[0].changes),
            2,
            format!("rejected input: Rejected: {}\n", REJECTIONS[0].sentence),
            false,
        ),
        (
            &marked,
            Inputs::base(),
            4,
            held_line(&custody, &held),
            false,
        ),
        (
            &locked,
            Inputs::base(),
            4,
            format!(
                "another sweep or FIS controller holds this host through {}\n",
                lock.display()
            ),
            true,
        ),
    ];
    for (fixture, inputs, code, line, lock_held) in rows {
        let args = table_args(fixture, &inputs);
        let environ = fixture.environ(&[]);
        let whole = enter(&args, &environ);
        assert_eq!(
            (whole.code, whole.out.as_str(), whole.err.as_str()),
            (Some(i32::from(code)), line.as_str(), ""),
            "the run writes its line on standard output alone"
        );
        if !lock_held {
            fresh_lock(fixture);
        }
        assert_eq!(
            into_broken_err(&args, &environ),
            (code, line.clone()),
            "a standard error that takes no write leaves a run that writes none there as it was"
        );
        if !lock_held {
            fresh_lock(fixture);
        }
        assert_eq!(
            into_err(&args, &environ, &mut Broken { on_write: false }),
            (code, line),
            "a standard error whose flush fails is left unflushed by a run that writes no line"
        );
    }
    drop(holder);
}

/// The full device, opened for writing without following a link or blocking, and checked on the
/// opened descriptor to be the character device 1:7.
pub(super) fn full_device() -> fs::File {
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
    let full = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open("/dev/full")
        .expect("the full device opens for writing");
    let status = full
        .metadata()
        .expect("the opened descriptor's status reads");
    assert!(
        status.file_type().is_char_device() && status.rdev() == libc::makedev(1, 7),
        "/dev/full is the character device 1:7"
    );
    full
}

#[test]
fn a_receipt_line_the_full_device_refuses_is_rejected_input_with_the_device_s_error_and_exit_120() {
    let fixture = Fixture::new("entry-full-err");
    let environ = fixture.environ(&[]);
    let args = undescribed(&fixture);
    let verdict = "fis-read-latency: INCONCLUSIVE: the volumes could not be described\n";
    let whole = enter(&args, &environ);
    assert_eq!((whole.code, whole.out.as_str()), (Some(1), verdict));
    assert!(whole.err.starts_with("receipt: "), "{whole:?}");
    fresh_lock(&fixture);
    assert_eq!(
        into_err(&args, &environ, &mut full_device()),
        (
            120,
            format!("{verdict}rejected input: OSError: [Errno 28] No space left on device\n")
        )
    );
}

/// Standard error that keeps each formatted line it is handed as one record, or refuses each
/// with `EPIPE`. It takes every other write into `pieces`.
struct Formatted {
    lines: Vec<String>,
    pieces: Vec<u8>,
    refuses: bool,
}

impl Formatted {
    fn of(refuses: bool) -> Self {
        Self {
            lines: Vec::new(),
            pieces: Vec::new(),
            refuses,
        }
    }
}

impl std::io::Write for Formatted {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.pieces.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn write_fmt(&mut self, line: std::fmt::Arguments<'_>) -> std::io::Result<()> {
        if self.refuses {
            return Err(std::io::Error::from_raw_os_error(libc::EPIPE));
        }
        self.lines.push(line.to_string());
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn each_line_of_standard_error_reaches_the_stream_as_one_formatted_write() {
    let fixture = Fixture::new("entry-formatted-err");
    let environ = fixture.environ(&[]);
    let mut nested = table_args(&fixture, &Inputs::base());
    let path = fixture.at("nested.json");
    fs::write(&path, "[".repeat(992)).expect("the file is written");
    spelled(&mut nested, "--manifest", path.into_os_string());
    let mut inputs = Inputs::base();
    inputs.names = vec![
        Text::from("fis-read-latency"),
        Text::from("fis-write-latency"),
    ];
    let mut campaign = table_args(&fixture, &inputs);
    let absent = fixture.at("no-such-aws");
    let quoted = kestrike_tools::shell::join([&Text::from_os(absent.as_os_str())]);
    spelled(&mut campaign, "--aws", quoted.to_os().expect("a path"));
    let first = "fis-read-latency: INCONCLUSIVE: the volumes could not be described\n";
    let second = "fis-write-latency: INCONCLUSIVE: the volumes could not be described\n";
    let rejected = "rejected input: BrokenPipeError: [Errno 32] Broken pipe\n";
    let receipt = |profile: &str| format!("fis-{profile}-e1-{profile}.json");
    let line = |profile: &str| {
        let path = fixture.at("artifacts").join(receipt(profile));
        format!("receipt: {}\n", path.display())
    };
    let uncaught = "fis-controller: RecursionError: an array or an object is nested 992 deep at \
                    byte 991\n";
    let both = ["fis-read-latency", "fis-write-latency"];
    for (args, code, records, refused_out, written) in [
        (&nested, 1, vec![uncaught.to_owned()], String::new(), 0),
        (
            &campaign,
            1,
            both.map(line).to_vec(),
            format!("{first}{rejected}"),
            1,
        ),
    ] {
        fresh_lock(&fixture);
        let mut taken = Formatted::of(false);
        let (taken_code, out) = into_err(args, &environ, &mut taken);
        assert_eq!(taken_code, code, "{out}{:?}", taken.lines);
        assert_eq!(taken.lines, records, "one formatted write for each line");
        assert_eq!(taken.pieces, b"", "no line reached the stream in pieces");
        if written == 1 {
            assert_eq!(out.lines().take(2).collect::<Vec<_>>().join("\n") + "\n", {
                format!("{first}{second}")
            });
            assert_eq!(receipts(&fixture), both.map(receipt));
        }
        for (flushes, what) in [
            (true, "an error of the formatted write alone"),
            (false, "an error of the flush behind a line the stream took"),
        ] {
            fresh_lock(&fixture);
            if written == 1 {
                fs::remove_dir_all(fixture.at("artifacts")).expect("the receipts are removed");
            }
            let ran = if flushes {
                into_err(args, &environ, &mut Formatted::of(true))
            } else {
                into_err(args, &environ, &mut Broken { on_write: false })
            };
            assert_eq!(ran, (120, refused_out.clone()), "{what}");
            assert_eq!(
                receipts(&fixture),
                both[..written]
                    .iter()
                    .map(|profile| receipt(profile))
                    .collect::<Vec<_>>(),
                "{what}: the profile behind the failed line wrote no receipt"
            );
        }
    }
}

#[test]
fn a_custody_marker_nested_past_the_reader_s_depth_reads_as_unreadable_and_holds_the_host() {
    let marker = |arrays: usize| {
        format!(
            r#"{{"pgid": 7, "boot": "{}", "members": {{}}, "unread": {}{}}}"#,
            other_boot(),
            "[".repeat(arrays),
            "]".repeat(arrays)
        )
    };
    let mut inputs = Inputs::base();
    crate::fis_support::place(&mut inputs.operator, &["volumes"], Some("[]"));

    let fixture = Fixture::new("entry-marker-depth");
    let custody = plant(&fixture, &[("deep.json", marker(1000).as_str())]);
    let entered = enter(&table_args(&fixture, &inputs), &fixture.environ(&[]));
    let held = [format!(
        "{} (unreadable)",
        custody.join("deep.json").display()
    )];
    assert_eq!(
        (entered.code, entered.out.as_str()),
        (Some(4), held_line(&custody, &held).as_str()),
        "a marker nested 1,001 deep: {entered:?}"
    );
    assert!(custody.join("deep.json").exists(), "the marker stays");

    let control = Fixture::new("entry-marker-depth-read");
    let custody = plant(&control, &[("deep.json", marker(999).as_str())]);
    let entered = enter(&table_args(&control, &inputs), &control.environ(&[]));
    assert_eq!(
        (entered.code, entered.out.as_str()),
        (Some(2), "fis-read-latency: INVALID: empty target list\n"),
        "a marker nested 1,000 deep is read: {entered:?}"
    );
    assert!(
        crate::fis_support::absent(&custody.join("deep.json")),
        "the read removes the marker of another boot"
    );
}

#[test]
fn an_aws_command_that_does_not_split_fails_ahead_of_the_start_of_a_call_past_its_range() {
    let fixture = Fixture::new("entry-wide-unsplit");
    let environ = fixture.environ(&[]);
    let mut args = wide_calls(&fixture);
    spelled(&mut args, "--aws", "aws 'x".into());
    let entered = enter(&args, &environ);
    assert_eq!(entered.code, Some(1), "{entered:?}");
    assert!(
        entered.out.starts_with(
            "fis-read-latency: INCONCLUSIVE: the controller failed: Stop: No closing quotation\n"
        ),
        "the command's check comes ahead of the start: {entered:?}"
    );
    assert_eq!(fixture.calls(), Vec::<String>::new());
}

/// A scratch directory whose name holds the byte 0xff is filled as the tool's texts write the path:
/// the byte as the escape `\udcff`, bare and inside the quoted form. The path's display text holds
/// U+FFFD in the byte's place, which no filled text does. Control: the directory above it is filled
/// with its own text where that is UTF-8.
#[test]
fn a_scratch_name_outside_utf_8_is_filled_with_the_byte_s_escape() {
    use std::os::unix::ffi::OsStrExt;

    use crate::fis_support::filled;
    let outer = crate::paths::tests::Scratch::within(
        crate::scratch_support::scratch_root(),
        "fis-filled-bytes",
    );
    let inner = outer.0.join(std::ffi::OsStr::from_bytes(b"n\xff"));
    fs::create_dir(&inner).expect("the directory is made");
    assert!(
        inner.display().to_string().ends_with("/n\u{fffd}"),
        "the display text loses the byte"
    );
    let bare = filled(&inner, "<d>/m");
    assert!(bare.ends_with("/n\\udcff/m"), "{bare}");
    let quoted = filled(&inner, "'<d>/m'");
    let last = quoted
        .chars()
        .last()
        .expect("a quoted path is no empty text");
    assert!(last == '\'' || last == '"', "{quoted}");
    assert!(
        quoted[..quoted.len() - 1].ends_with("/n\\udcff/m"),
        "{quoted}"
    );
    assert!(!format!("{bare}{quoted}").contains('\u{fffd}'));
    if let Some(plain) = outer.0.to_str() {
        assert_eq!(filled(&outer.0, "<d>/m"), format!("{plain}/m"));
    }
}

#[test]
fn a_quoted_path_is_filled_once_where_the_scratch_directory_s_name_holds_the_placeholder() {
    let scratch = crate::fis_support::Folder::new("a <d> 'q");
    let directory = scratch.path().display().to_string();
    assert!(directory.contains("<d>"), "{directory}");
    let quoted = Text::from(format!("{directory}/m").as_str()).repr();
    assert_eq!(
        scratch.filled("x <d>/m '<d>/m' <d>"),
        format!("x {directory}/m {quoted} {directory}")
    );
}
