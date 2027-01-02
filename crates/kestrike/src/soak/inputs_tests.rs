use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;

use super::{
    Given, INPUT_NAMES, InForce, Misspelled, edits, environment_refusal, misspelled, no_iommu,
};

const OFF: Given<bool> = default(false);

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567-dirty";

const fn default<T: Copy>(value: T) -> Given<T> {
    Given {
        value,
        given: false,
    }
}

const fn stated<T: Copy>(value: T) -> Given<T> {
    Given { value, given: true }
}

fn changed(name: &str) -> [String; 6] {
    let (head, last) = name.split_at(name.len() - 1);
    let (body, before) = head.split_at(head.len() - 1);
    [
        head.to_owned(),
        format!("{name}{last}"),
        format!("{body}{last}{before}"),
        name.to_ascii_lowercase(),
        name.replacen("KESTRIKE_", "KESTRIK_", 1),
        body.to_owned(),
    ]
}

#[test]
fn every_input_name_passes_and_so_does_a_name_far_from_all_of_them() {
    assert_eq!(misspelled(INPUT_NAMES), None);
    let far = [
        "PATH",
        "HOME",
        "SOAK_SECONDS",
        "KESTRIKE_SERVE_SECONDS",
        "KESTRIKE_SOAK_STORE_HELD",
        "KESTRIKE_CELL_SHAPE",
        "KESTRIKE_SOAK_S",
        "KESTRIKE_SOAK_XYZ",
        "KESTRIKE_",
        "",
    ];
    assert_eq!(misspelled(far), None);
    assert_eq!(misspelled(INPUT_NAMES.iter().chain(&far)), None);
}

#[test]
fn a_name_within_two_edits_of_an_input_is_reported_with_the_nearest_input() {
    for input in INPUT_NAMES {
        for given in changed(input) {
            // `KESTRIKE_N_RES` stands one edit from `KESTRIKE_N_REG` and from `KESTRIKE_N_RESV`.
            // `KESTRIKE_N_RE` and `KESTRIKE_N_RET` each stand one edit from `KESTRIKE_N_REG` and two
            // from `KESTRIKE_N_RESV` and `KESTRIKE_N_RETRY`, respectively.
            let nearest = match given.as_str() {
                "KESTRIKE_N_RES" => vec!["KESTRIKE_N_REG", "KESTRIKE_N_RESV"],
                "KESTRIKE_N_RE" | "KESTRIKE_N_RET" => vec!["KESTRIKE_N_REG"],
                _ => vec![input],
            };
            assert_eq!(
                misspelled([given.as_str()]),
                Some(Misspelled {
                    given: OsString::from(&given),
                    inputs: nearest
                }),
                "{given}"
            );
        }
    }
}

#[test]
fn the_first_reported_name_in_the_given_order_is_returned() {
    let names = [
        "PATH",
        "KESTRIKE_MAPPINGS",
        "KESTRIKE_SOAK_SEEDS",
        "KESTRIKE_T_AP",
    ];
    assert_eq!(
        misspelled(names).map(|found| found.given),
        Some(OsString::from("KESTRIKE_SOAK_SEEDS"))
    );
    let reversed = names.iter().rev();
    assert_eq!(
        misspelled(reversed).map(|found| found.given),
        Some(OsString::from("KESTRIKE_T_AP"))
    );
}

#[test]
fn a_near_name_is_read_by_its_bytes_and_printed_on_one_line_with_each_byte_outside_print_escaped() {
    let line = |name: &[u8]| misspelled([OsStr::from_bytes(name)]).map(|found| found.to_string());
    let near = |given: &str, input: &str| {
        Some(format!(
            "{given} is set and is no input of this command; the nearest input by spelling is {input}"
        ))
    };
    for (name, given, input) in [
        (
            &b"KESTRIKE_SOAK_SEC\xc3\x96NDS"[..],
            r"KESTRIKE_SOAK_SEC\xc3\x96NDS",
            "KESTRIKE_SOAK_SECONDS",
        ),
        (
            b"KESTRIKE_SOAK_SECOND\xff",
            r"KESTRIKE_SOAK_SECOND\xff, a name that is not UTF-8,",
            "KESTRIKE_SOAK_SECONDS",
        ),
        (
            b"KESTRIKE_DEVICE_ACCEPTANC\xc3\x89",
            r"KESTRIKE_DEVICE_ACCEPTANC\xc3\x89",
            "KESTRIKE_DEVICE_ACCEPTANCE",
        ),
        (
            b"KESTRIKE_SOAK_SEED\n",
            r"KESTRIKE_SOAK_SEED\n",
            "KESTRIKE_SOAK_SEED",
        ),
        (
            b"KESTRIKE_SOAK_SEED\x1b",
            r"KESTRIKE_SOAK_SEED\x1b",
            "KESTRIKE_SOAK_SEED",
        ),
    ] {
        assert_eq!(line(name), near(given, input), "{given}");
    }
    for far in [
        &b"LC_\xff"[..],
        b"KESTRIKE_SOAK_SECO\xff\xfe\xfd",
        "PÄTH".as_bytes(),
    ] {
        assert_eq!(line(far), None, "{}", far.escape_ascii());
    }
}

#[test]
fn the_line_holds_the_name_found_and_each_nearest_input_s_name() {
    let line = misspelled(["KESTRIKE_N_RES"]).unwrap().to_string();
    assert_eq!(
        line,
        "KESTRIKE_N_RES is set and is no input of this command; the nearest input by spelling is KESTRIKE_N_REG or KESTRIKE_N_RESV"
    );
}

#[test]
fn edits_counts_an_insertion_a_removal_a_replacement_and_an_exchange_as_one_each() {
    for (given, input, count) in [
        ("abc", "ABC", Some(0)),
        ("ABC", "ABC", Some(0)),
        ("abc", "ABXC", Some(1)),
        ("abxc", "ABC", Some(1)),
        ("abc", "AXC", Some(1)),
        ("abc", "ACB", Some(1)),
        ("abcd", "BADC", Some(2)),
        ("CA", "ABC", Some(2)),
        ("ABC", "CA", Some(2)),
        ("KESTRIKE_SOAK_SEDXE", "KESTRIKE_SOAK_SEED", Some(2)),
        ("KESTRIKE_ASK_SEED", "KESTRIKE_SOAK_SEED", Some(2)),
        ("KESTRIKE_SOAK_SENCDS", "KESTRIKE_SOAK_SECONDS", Some(2)),
        ("ABC", "XYZ", None),
        ("abcd", "AB", Some(2)),
        ("abcd", "WXYZ", None),
        ("abcde", "AB", None),
        ("", "ABC", None),
        ("", "AB", Some(2)),
    ] {
        assert_eq!(
            edits(given.as_bytes(), input.as_bytes()),
            count,
            "{given} {input}"
        );
    }
}

const HELP: &str = include_str!("../../help/kestrike-soak.txt");

#[test]
fn the_help_text_names_the_inputs_of_the_list_alone_and_the_binary_s_source_the_build_s_variable_beside_them()
 {
    for (text, source, build) in [
        (
            "the source",
            include_str!("../bin/kestrike-soak.rs"),
            Some(crate::version::VARIABLE),
        ),
        ("the help text", HELP, None),
    ] {
        let mut inputs = INPUT_NAMES.to_vec();
        inputs.extend(build);
        inputs.sort_unstable();
        let mut named: Vec<&str> = source
            .match_indices("KESTRIKE_")
            .map(|(start, _)| {
                let rest = &source[start..];
                let end = rest
                    .find(|byte: char| {
                        !(byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == '_')
                    })
                    .unwrap_or(rest.len());
                &rest[..end]
            })
            .collect();
        named.sort_unstable();
        named.dedup();
        assert_eq!(named, inputs, "{text}");
    }
}

#[test]
fn the_help_text_states_each_input_s_bound_the_defaults_and_the_starting_values() {
    let whole = HELP.split_whitespace().collect::<Vec<_>>().join(" ");
    for phrase in [
        "KESTRIKE_N_REG=<registrants, 1 to 4094> \\ KESTRIKE_N_RESV=2 \\",
        "KESTRIKE_T_REPORT=<microseconds, 1 or more> \\ KESTRIKE_T_PA=<microseconds, 1 or more> \\",
        "KESTRIKE_N_RETRY=<count, 1 to 4294967295> \\",
        "[KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>] \\ [KESTRIKE_SOAK_SEED=<number; 1>] [KESTRIKE_ALLOW_NO_IOMMU=1] \\",
        "KESTRIKE_N_REG a count of registrants from 1 to 4,094, so the Extended Report of `64 + 64 * (N_REG + 1)` bytes fits the driver's largest command of 262,144 bytes. A Report is conclusive for a volume record's pairs when `N_REG >= 8`.",
        "The attach also refuses a Report larger than the largest transfer the device grants.",
        "`kestrike-soak` reports the refusal on a line that starts `kestrike-soak: attach shape: ` and exits 2 once the controller's stop is proven and the teardown behind it has ended inside its 30 seconds. The process parks, and returns no exit status, where the stop stays unproven and where that teardown passes its 30 seconds. A stop error takes the refusal's place.",
        "Ahead of that check, the controller attach of a volume whose ownership is by NVMe reservations refuses a device whose effective limits do not hold the reservation share: a queue that grants 2 commands or fewer, or a largest transfer below the Report's bytes. That refusal reads `kestrike-soak: attach: SpdkAttachError::ReservationLimits` and exits 2 once the attach's rollback has disabled and detached the controller; where the rollback leaves the controller attached, the process parks.",
        "The soak run maps its DMA arena from 2 MiB hugepages on NUMA node 0, three on kind `nvme`, six on `ebs` and eleven on `hdd`. The count on `ebs` holds at every `KESTRIKE_N_REG` the run admits: the two reservation buffers of that arena hold 4 KiB each up to 62 registrants and at most 256 KiB each, at 4,094, and the arenas of `nvme` and `hdd` hold no reservation buffer.",
        "The limit is the soft `RLIMIT_MEMLOCK` of the running thread. A thread that holds `CAP_IPC_LOCK` effective in the initial user namespace has no such limit; the capability in a child user namespace keeps the soft limit.",
        "A proven stop can end the same way: the unregistration, the detach and the environment's finish run under one deadline of 30 seconds, and a teardown that passes it parks the process, which then returns no exit status either.",
        "KESTRIKE_N_RESV a count of reservation commands, exactly 2.",
        "KESTRIKE_T_REPORT the Report's deadline, 1 or more microseconds.",
        "KESTRIKE_T_PA the deadline of a Register or an Acquire, 1 or more microseconds,",
        "KESTRIKE_N_RETRY the `N_retry` count of the serving bounds, from 1 to 4,294,967,295.",
        "KESTRIKE_REPORT_PERIOD_US the period between Report submissions, 1 or more microseconds.",
        "KESTRIKE_CLOCK_ERROR_US the serving clock's error bound, 0 or more microseconds.",
        "KESTRIKE_SERVING_WINDOW_US the serving window after a Report's submission, in microseconds above the larger of the period and `T_REPORT`, plus `T_REPORT` plus the clock error.",
        "One Report is pending at a time, so a Report that takes longer than the period delays the next submission until it completes.",
        "The bound assumes each Report reaches certification within `T_REPORT`, the next submission occurs as soon as both the period has elapsed and the pending Report has completed, and the clock error stays within `KESTRIKE_CLOCK_ERROR_US`.",
        "A scheduling stall of arbitrary length delays a submission past that point, and the window can then close between two Reports that each meet their deadline.",
        "The bound leaves no room for the run's own turn between a Report's completion and the next submission, for a full device queue, or for a refused submit, which waits one more period: choose a window above the bound by more than those.",
        "under which six soaks of 60 seconds passed on one `io2` volume, from the gated owner case",
        "`N_REG` 2, `N_RESV` 2, `T_REPORT` and `T_PA` 1,000,000, `N_RETRY` 1, a window of 10,000,000, a period of 100,000 and a clock error of 0.",
    ] {
        assert_eq!(whole.matches(phrase).count(), 1, "{phrase}");
    }
}

#[test]
fn the_selector_beside_an_input_of_the_soak_run_is_refused_and_beside_its_own_inputs_passes() {
    let selector = "KESTRIKE_DEVICE_ACCEPTANCE";
    let own = [
        selector,
        "KESTRIKE_MAPPINGS",
        "KESTRIKE_ALLOW_NO_IOMMU",
        "PATH",
    ];
    assert_eq!(environment_refusal(own), None);
    let soak = INPUT_NAMES.iter().filter(|name| **name != selector);
    assert_eq!(environment_refusal(soak), None);
    let soak_only = [
        "KESTRIKE_SOAK_RECEIPT",
        "KESTRIKE_N_REG",
        "KESTRIKE_N_RESV",
        "KESTRIKE_T_REPORT",
        "KESTRIKE_T_PA",
        "KESTRIKE_N_RETRY",
        "KESTRIKE_SERVING_WINDOW_US",
        "KESTRIKE_REPORT_PERIOD_US",
        "KESTRIKE_CLOCK_ERROR_US",
        "KESTRIKE_SOAK_SECONDS",
        "KESTRIKE_SOAK_SEED",
    ];
    for input in soak_only {
        assert_eq!(
            environment_refusal(own.iter().chain(&[input])),
            Some(format!(
                "KESTRIKE_DEVICE_ACCEPTANCE is set beside {input}, an input of the soak run; the device acceptance mode takes KESTRIKE_MAPPINGS and KESTRIKE_ALLOW_NO_IOMMU alone, so unset KESTRIKE_DEVICE_ACCEPTANCE for a soak run or the soak run's inputs for the device acceptance mode"
            )),
            "{input}"
        );
    }
    assert_eq!(
        environment_refusal([selector, "KESTRIKE_SOAK_SEDE", "KESTRIKE_SOAK_SEED"]),
        misspelled(["KESTRIKE_SOAK_SEDE"]).map(|found| found.to_string()),
        "a misspelled name is named first"
    );
}

#[test]
fn the_inputs_in_force_name_each_value_and_whether_the_environment_gave_it() {
    let given = |name: &'static str| {
        let value = match name {
            "KESTRIKE_SOAK_SEED" => "9",
            "KESTRIKE_N_REG" => "3",
            "KESTRIKE_N_RESV" => "2",
            "KESTRIKE_T_REPORT" => "10",
            "KESTRIKE_T_PA" => "20",
            "KESTRIKE_N_RETRY" => "1",
            "KESTRIKE_SERVING_WINDOW_US" => "1000",
            "KESTRIKE_REPORT_PERIOD_US" => "100",
            "KESTRIKE_CLOCK_ERROR_US" => "0",
            _ => return None,
        };
        Some(value.into())
    };
    let taken = InForce::soak(Some(REVISION), default(60), stated(9), OFF, given);
    assert_eq!(
        taken.receipt_line(),
        "{\"envelope\": {\"version\": 1, \"section\": \"inputs\"}, \"inputs\": {\"mode\": \"soak\", \
         \"revision\": \"0123456789abcdef0123456789abcdef01234567-dirty\", \
         \"KESTRIKE_SOAK_SECONDS\": {\"value\": 60, \"given\": false}, \
         \"KESTRIKE_SOAK_SEED\": {\"value\": 9, \"given\": true}, \
         \"KESTRIKE_ALLOW_NO_IOMMU\": {\"value\": false, \"given\": false}, \
         \"KESTRIKE_N_REG\": {\"value\": 3, \"given\": true}, \
         \"KESTRIKE_N_RESV\": {\"value\": 2, \"given\": true}, \
         \"KESTRIKE_T_REPORT\": {\"value\": 10, \"given\": true}, \
         \"KESTRIKE_T_PA\": {\"value\": 20, \"given\": true}, \
         \"KESTRIKE_N_RETRY\": {\"value\": 1, \"given\": true}, \
         \"KESTRIKE_SERVING_WINDOW_US\": {\"value\": 1000, \"given\": true}, \
         \"KESTRIKE_REPORT_PERIOD_US\": {\"value\": 100, \"given\": true}, \
         \"KESTRIKE_CLOCK_ERROR_US\": {\"value\": 0, \"given\": true}}}\n"
    );
    let taken = InForce::soak(None, stated(7), default(1), stated(true), |_| None);
    assert_eq!(
        taken.to_string(),
        "inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=7 (given); KESTRIKE_SOAK_SEED=1 (default); KESTRIKE_ALLOW_NO_IOMMU=on (given)"
    );
    for (value, shown) in [
        (None, "off (default)"),
        (Some("1"), "on (given)"),
        (Some("0"), "off (given)"),
        (Some(""), "off (given)"),
        (Some("true"), "off (given)"),
    ] {
        let taken = InForce::acceptance(no_iommu(value.map(OsStr::new)));
        assert_eq!(
            taken.to_string(),
            format!("inputs in force: mode acceptance; KESTRIKE_ALLOW_NO_IOMMU={shown}"),
            "{value:?}"
        );
        let (on, given) = (shown.starts_with("on"), shown.ends_with("(given)"));
        assert_eq!(
            taken.receipt_line(),
            format!(
                "{{\"envelope\": {{\"version\": 1, \"section\": \"inputs\"}}, \"inputs\": {{\"mode\": \"acceptance\", \"KESTRIKE_ALLOW_NO_IOMMU\": {{\"value\": {on}, \"given\": {given}}}}}}}\n"
            ),
            "{value:?}"
        );
    }
}

/// Leaves the process in a directory that no path names any more, where a relative path has no absolute form.
pub(in super::super) fn nowhere() {
    let gone = std::env::temp_dir().join(format!("kestrike-soak-gone-{}", std::process::id()));
    std::fs::create_dir(&gone).unwrap();
    std::env::set_current_dir(&gone).unwrap();
    std::fs::remove_dir(&gone).unwrap();
}

/// The case sets its own working directory, so nothing of the host stands in what it asks. The digests are
/// `sha256sum`'s of the whole paths. In the receipt a plain byte costs 1, a line feed 3 (`\\n`) and a byte outside
/// ASCII 5 (`\\xc3`): 511 and one of 5 pass 512, and so do 1 and 171 of 3.
#[test]
fn a_path_of_the_inputs_stands_on_one_line_absolute_and_marked_where_it_was_cut_at_512_bytes() {
    const LONG: &str = "1151d078ea6c65208efe94a64223f2fd1d48bad00d0e353d658372e98e13dcaa";
    const SPLIT: &str = "d47a825c0a5d9de1c27d763beb173e80bd74dc49decb11ba2d58972adeee83c9";
    const FEEDS: &str = "a4c030f5cd93c4ac65089183262db1e29d5fffc19049cbf4fbe1c8e6befb2cd5";
    fn stands(given: &[u8], printed: &str) {
        for name in ["KESTRIKE_MAPPINGS", "KESTRIKE_SOAK_RECEIPT"] {
            let taken = InForce::soak(None, default(60), default(1), OFF, |read| {
                (read == name).then(|| OsStr::from_bytes(given).to_owned())
            });
            let line = taken.to_string();
            assert!(
                line.ends_with(&format!("; {name}=\"{printed}\" (given)")),
                "{printed}: {line}"
            );
            let value = printed.replace('\\', r"\\");
            let line = taken.receipt_line();
            assert!(
                line.ends_with(&format!(
                    ", \"{name}\": {{\"value\": \"{value}\", \"given\": true}}}}}}\n"
                )),
                "{printed}: {line}"
            );
        }
    }
    crate::exact_child::run(
        "soak::inputs::tests::a_path_of_the_inputs_stands_on_one_line_absolute_and_marked_where_it_was_cut_at_512_bytes",
        std::time::Duration::from_secs(60),
        || {
            std::env::set_current_dir("/").unwrap();
            let whole = "/".to_owned() + &"d".repeat(511);
            let (long, split) = (whole.clone() + "d", whole[..511].to_owned() + "\u{e9}");
            let feeds = "/".to_owned() + &"\n".repeat(171);
            stands(b"/state/mappings", "/state/mappings");
            stands(b"state/mappings", "/state/mappings");
            stands(b"/a\nb/mappings", r"/a\nb/mappings");
            stands(b"/a\xffb/mappings", r"/a\xffb/mappings");
            stands(
                "/a\u{fffd}b/mappings".as_bytes(),
                r"/a\xef\xbf\xbdb/mappings",
            );
            stands(whole.as_bytes(), &whole);
            let cut = |bytes, digest| format!(" [cut from {bytes} bytes, SHA-256 {digest}]");
            stands(long.as_bytes(), &(whole.clone() + &cut(513, LONG)));
            stands(
                split.as_bytes(),
                &(whole[..511].to_owned() + &cut(513, SPLIT)),
            );
            let kept = "/".to_owned() + &r"\n".repeat(170);
            stands(feeds.as_bytes(), &(kept + &cut(172, FEEDS)));
            nowhere();
            stands(b"state/mappings", "state/mappings [no absolute form]");
        },
    );
}

#[test]
fn the_receipt_s_inputs_line_names_the_build_by_the_word_that_version_prints_for_it() {
    for (revision, word) in [(Some(REVISION), REVISION), (None, "unrecorded")] {
        assert_eq!(
            crate::version::text("kestrike-soak", revision, &[]),
            format!("kestrike-soak {word}\n"),
            "premise: the answer to --version of a build whose command gave {revision:?}"
        );
        let line = InForce::soak(revision, default(60), default(1), OFF, |_| None).receipt_line();
        assert!(
            line.starts_with(&format!(
                "{{\"envelope\": {{\"version\": 1, \"section\": \"inputs\"}}, \"inputs\": {{\"mode\": \"soak\", \
                 \"revision\": \"{word}\", \"KESTRIKE_SOAK_SECONDS\": "
            )),
            "the line of a build whose command gave {revision:?}: {line}"
        );
    }
    let quoted = InForce::soak(
        Some("a\", \"mode\": \"b"),
        default(60),
        default(1),
        OFF,
        |_| None,
    );
    let line = quoted.receipt_line();
    assert!(
        line.contains("\"revision\": \"a\\\", \\\"mode\\\": \\\"b\", \"KESTRIKE_SOAK_SECONDS\": "),
        "a text outside the revision's form stands as one JSON string: {line}"
    );
    assert_eq!(line.matches("\"mode\": ").count(), 1, "{line}");
}

#[test]
fn the_help_text_states_the_span_of_the_shipped_run_and_each_witness_of_the_lifecycle_line() {
    use super::super::{SMOKE, SMOKE_BOUND, Witnesses};
    let whole = HELP.split_whitespace().collect::<Vec<_>>().join(" ");
    let (mebibytes, body) = (SMOKE_BOUND.raw_bytes >> 20, SMOKE.body_cap);
    assert_eq!(
        (mebibytes << 20, body % 1000),
        (SMOKE_BOUND.raw_bytes, 0),
        "premise: the span is whole mebibytes and the body cap whole thousands"
    );
    const AT_THE_CLOSE: &str =
        "a_report_basis_close_ends_an_aged_fill_whose_queued_successes_it_collects_with_no_failure";
    assert_eq!(
        include_str!("reach_tests.rs")
            .matches(&format!("fn {AT_THE_CLOSE}() {{"))
            .count(),
        1,
        "premise: `reach_tests.rs` holds the case of a close that ends a fill older than its patience with no failure"
    );
    assert!(
        !whole.contains("each fill ended"),
        "a pass holds a fill that the close ended unpublished at twice its patience (`{AT_THE_CLOSE}` of \
         `reach_tests.rs`), so the help bounds the fills a run published and no other"
    );
    let seconds = SMOKE.patience.as_secs();
    let span = format!(
        "A run's storage spans the first {mebibytes} MiB of the volume and holds at most {} records of up to {},000 \
         bytes there at a time: a pass shows nothing of a byte that no record and no metadata of the run took, \
         inside that span or behind it, and of its speed only that each fill the run published took at most \
         {seconds} seconds and that each read had its verdict by the end of the deadline collection behind its {seconds} seconds.",
        SMOKE.keys,
        body / 1000,
    );
    assert_eq!(whole.matches(&span).count(), 1, "{span}");
    let shown = format!("{:?}", Witnesses::default());
    let fields = shown
        .strip_prefix("Witnesses { ")
        .and_then(|rest| rest.strip_suffix(" }"))
        .unwrap_or_else(|| panic!("the witnesses print as a struct: {shown}"));
    let names: Vec<&str> = fields
        .split(", ")
        .map(|field| field.strip_suffix(": false").unwrap_or(field))
        .collect();
    assert_eq!(names.len(), 5, "the help counts five marks: {names:?}");
    for name in names {
        assert_eq!(whole.matches(&format!("`{name}`: ")).count(), 1, "{name}");
    }
}

/// The help names the three exits of a deadline's taking, what spends its bound, what the shipped driver's
/// connect rules out, both results of a completion that the taking left at the device, and the act of
/// `Stalled`, each in a sentence that stands in it once, word for word. It states an idle take by the whole
/// predicate and names no driver that hands nothing over: a take whose pick took a completion that ends no
/// command hands nothing over and is not idle.
#[test]
fn the_help_text_names_the_three_exits_of_a_deadline_s_taking_and_both_results_of_its_bound() {
    let whole = HELP.split_whitespace().collect::<Vec<_>>().join(" ");
    for sentence in [
        "A take is idle where it takes no completion from the device, applies none and leaves no read it took \
         waiting for its check.",
        "The taking has three exits: an idle take, a ledger with no read left to judge, and a bound.",
        "The bound: the soak makes at most one take more than the commands the volume held behind the poll, the \
         cancelled ones among them.",
        "A take spends one of that bound however many completions it takes, and a take that takes only \
         completions which end no command spends one and ends none: a completion of no command, one part of a read \
         or a write that the driver itself split, whose end pushes nothing until the command's last part, and a \
         completion that the library answers by writing its command again, which it does on no controller \
         the shipped driver connects, since that connect asks for no retry.",
        "The bound leaves room for one such take, so two of them can end the taking while a read's completion \
         still stands posted at the device, and a device of kind `hdd` whose reads or writes the driver splits \
         is a sound device that can bring a run there.",
        "Two things leave at the device a completion that stood posted while the soak took: a taking that ends \
         at its bound, and a driver whose take is idle while a completion waits, one that takes no completion \
         from the device, applies none and leaves none waiting, which ends the taking as an idle device does.",
        "The read then fails `Stalled` though its completion stood posted, or the close cancels it with its \
         bytes unchecked, which records no failure, and the printed lines cannot tell such a read from a real \
         stall.",
        "`Stalled` keeps its act either way: keep the volume, start no run and escalate.",
    ] {
        assert_eq!(whole.matches(sentence).count(), 1, "{sentence}");
    }
    assert!(
        !whole.contains("hands nothing over"),
        "the help states an idle take by what it took, applied and left waiting"
    );
}
