use super::{
    DEVICES_MAX, Devices, Refusal, Unlike, byte_rate, fit, flushed, job_file, jobs, judge, rounded,
    shape_fit, shape_job_file, shape_jobs, shape_judge, split,
};
use crate::measure::reader::{FaultKind, Value, parse};
use crate::measure::workload::{Shape, Workload};

const WORKLOAD: &str = include_str!("../../tests/measure/workload.json");
const OUTPUT: &str = include_str!("../../tests/measure/fio.json");
const FLUSHED: &str = include_str!("../../tests/measure/fio-flush-mixed.out");
const RESTARTED: &str = include_str!("../../tests/measure/fio-flush-restarts.out");
const PACED: &str = include_str!("../../tests/measure/fio-flush-paced.out");
const THREE: &str = include_str!("../../tests/measure/fio-three-sizes.out");
const NOTICE: &str = "fio: bs_unaligned may not work with raw io\n";

fn workload_with(changes: &[(&str, &str)]) -> Workload {
    let mut text = WORKLOAD.to_owned();
    for (from, to) in changes {
        assert_eq!(text.matches(from).count(), 1, "{from} stands once");
        text = text.replacen(from, to, 1);
    }
    Workload::read(text.as_bytes()).expect("the changed workload reads")
}

fn admitted(workload: &Workload) -> Vec<super::Job> {
    assert_eq!(fit(workload), Ok(()), "the workload is admitted");
    jobs(workload)
}

fn made() -> Workload {
    workload_with(&[])
}

fn weights(sizes: &str, weights: &str) -> Workload {
    let metadata = vec!["0"; sizes.split(',').count()].join(", ");
    let large = sizes.rsplit(", ").next().expect("a size");
    workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            &format!("\"large_object_bytes\": {large}"),
        ),
        ("[4096, 1048576]", &format!("[{sizes}]")),
        ("[64, 256]", &format!("[{metadata}]")),
        ("[0, 1]", &format!("[{weights}]")),
    ])
}

fn nth(text: &str, from: &str, at: usize, to: &str) -> String {
    let (offset, _) = text
        .match_indices(from)
        .nth(at)
        .expect("the text holds the match");
    format!("{}{to}{}", &text[..offset], &text[offset + from.len()..])
}

#[test]
fn each_size_rounds_up_to_a_multiple_of_4096() {
    let cases = [
        (1, 4096),
        (4096, 4096),
        (4097, 8192),
        (5000, 8192),
        (1_048_576, 1_048_576),
    ];
    for (bytes, size) in cases {
        assert_eq!(rounded(bytes), size, "{bytes}");
    }
    assert_eq!(rounded(u64::MAX), (u128::from(u64::MAX) + 1));
}

#[test]
fn the_split_takes_whole_percents_by_the_largest_remainder_and_leaves_out_a_class_of_none() {
    type Case<'a> = (&'a str, &'a str, &'a [(u128, u128)]);
    let cases: [Case; 5] = [
        (
            "5000, 12288, 1048576",
            "1, 1, 1",
            &[(8192, 34), (12288, 33), (1_048_576, 33)],
        ),
        ("4096, 8192", "1, 2", &[(4096, 33), (8192, 67)]),
        ("4096, 8192", "25, 75", &[(4096, 25), (8192, 75)]),
        ("4096, 1048576", "1, 1000", &[(1_048_576, 100)]),
        (
            "4096, 8192, 12288",
            "1, 1, 2",
            &[(4096, 25), (8192, 25), (12288, 50)],
        ),
    ];
    for (sizes, given, expected) in cases {
        let workload = weights(sizes, given);
        assert_eq!(split(&workload), expected, "{sizes} at {given}");
        let percents: u128 = split(&workload).iter().map(|share| share.1).sum();
        assert_eq!(percents, 100);
    }
    assert_eq!(split(&made()), [(1_048_576, 100)]);
}

#[test]
fn a_byte_rate_is_the_request_rate_times_the_mean_size_rounded_up() {
    let split = [(8192, 34), (12288, 33), (1_048_576, 33)];
    assert_eq!(byte_rate(&split, 13), 4_587_316);
    assert_eq!(byte_rate(&[(1_048_576, 100)], 3), 3_145_728);
}

#[test]
fn the_jobs_derive_their_rates_depths_and_times_from_the_workload() {
    let find = |jobs: &[super::Job], name: &str, key: &str| -> Option<String> {
        let job = jobs
            .iter()
            .find(|job| job.name() == name)
            .expect("the job stands");
        let option = job.options().iter().find(|(option, _)| *option == key);
        option.map(|(_, value)| value.clone())
    };
    let made = admitted(&made());
    let names: Vec<&str> = made.iter().map(|job| job.name()).collect();
    assert_eq!(
        names,
        [
            "prefill",
            "read",
            "read-large",
            "write",
            "read-rate",
            "write-rate"
        ]
    );
    for job in &made {
        assert_eq!(
            job.options()[0],
            ("stonewall", "1".to_owned()),
            "{}",
            job.name()
        );
        assert_eq!(find(&made, job.name(), "fsync"), None);
        assert_eq!(find(&made, job.name(), "filename"), None);
        assert_eq!(find(&made, job.name(), "size"), None);
    }
    assert_eq!(find(&made, "read", "rate").as_deref(), Some("3145728"));
    assert_eq!(find(&made, "read-large", "rate_iops").as_deref(), Some("3"));
    assert_eq!(find(&made, "write", "rate").as_deref(), Some("1048576"));
    assert_eq!(find(&made, "read", "bwavgtime").as_deref(), Some("200"));
    assert_eq!(
        find(&made, "read-rate", "bwavgtime").as_deref(),
        Some("100")
    );
    assert_eq!(find(&made, "read-rate", "rate"), None);
    assert_eq!(find(&made, "prefill", "bwavgtime"), None);
    assert_eq!(find(&made, "prefill", "runtime"), None);
    let none = admitted(&workload_with(&[
        ("\"miss_share\": 0.25", "\"miss_share\": 0.001"),
        ("[0, 1]", "[3, 1]"),
        ("\"volume_gib\": 1", "\"volume_gib\": 32"),
    ]));
    assert_eq!(find(&none, "write", "bs").as_deref(), Some("4096"));
    assert_eq!(find(&none, "write", "rate").as_deref(), Some("3072"));
    let large = "write-1048576";
    assert_eq!(find(&none, large, "bs").as_deref(), Some("1048576"));
    assert_eq!(find(&none, large, "rate").as_deref(), Some("262144"));
    assert_eq!(find(&none, large, "stonewall"), None);
    for name in ["read", "read-1048576", "write", large] {
        let grouped = find(&none, name, "group_reporting");
        assert_eq!(grouped.as_deref(), Some("1"), "{name}");
        assert_eq!(find(&none, name, "bssplit"), None, "{name}");
    }
    for name in ["read-rate", "write-rate"] {
        assert_eq!(find(&none, name, "group_reporting"), None, "{name}");
        let split = find(&none, name, "bssplit");
        assert_eq!(split.as_deref(), Some("4096/75:1048576/25"), "{name}");
    }
    assert_eq!(find(&none, "read-large", "rate_iops").as_deref(), Some("1"));
    let flush_jobs = admitted(&workload_with(&[(
        "\"raw_flush\": false",
        "\"raw_flush\": true",
    )]));
    for name in ["write", "write-rate"] {
        assert_eq!(find(&flush_jobs, name, "iodepth").as_deref(), Some("1"));
    }
    for name in ["write", large, "write-rate"] {
        assert_eq!(find(&none, name, "iodepth").as_deref(), Some("2"));
    }
    assert_eq!(
        find(&flush_jobs, "write", "rate").as_deref(),
        Some("1048576")
    );
    assert_eq!(find(&flush_jobs, "write", "sync").as_deref(), Some("dsync"));
    assert_eq!(find(&flush_jobs, "write", "fsync"), None);
    assert_eq!(find(&flush_jobs, "write", "end_fsync"), None);
    assert_eq!(find(&flush_jobs, "write-rate", "rate"), None);
    assert_eq!(find(&flush_jobs, "write-rate", "sync"), None);
    assert_eq!(
        find(&flush_jobs, "write-rate", "fsync").as_deref(),
        Some("1")
    );
    let ended = find(&flush_jobs, "write-rate", "end_fsync");
    assert_eq!(ended.as_deref(), Some("1"));
    for name in ["prefill", "read", "read-large", "read-rate"] {
        for key in ["sync", "fsync", "end_fsync"] {
            assert_eq!(find(&flush_jobs, name, key), None, "{name} {key}");
        }
    }
    assert_eq!(find(&flush_jobs, "read", "iodepth").as_deref(), Some("2"));
}

#[test]
fn the_job_file_writes_each_job_as_a_section_of_its_options() {
    let made = made();
    let text = job_file(&made).expect("the made workload fits");
    let head = format!(
        "[prefill]\nstonewall=1\ndescription=workload_sha256={}\ndirect=1\n",
        made.sha256()
    );
    assert!(text.starts_with(&head));
    assert!(text.ends_with("runtime=1\ntime_based=1\n"));
    assert_eq!(text.matches("\n\n[").count(), 5);
}

fn unfit(workload: &Workload) -> String {
    let refusal = fit(workload).expect_err("the workload is refused");
    assert_eq!(job_file(workload).expect_err("no job file"), refusal);
    assert_eq!(
        judge(workload, OUTPUT.as_bytes()).expect_err("no verdict"),
        refusal
    );
    refusal.to_string()
}

#[test]
fn a_workload_whose_jobs_cannot_run_as_stated_is_refused_by_both_words() {
    let lost = unfit(&weights("4096, 1048576", "1000, 1"));
    assert!(
        lost.contains("class 1 of weight 1 and 1048576 bytes"),
        "{lost}"
    );
    let both = unfit(&weights("4096, 8192, 1048576", "1, 1, 1000"));
    let named = "class 0 of weight 1 and 4096 bytes, class 1 of weight 1 and 8192 bytes take";
    assert!(both.contains(named), "{both}");
    for (sizes, given, block) in [
        ("4096, 1052672", "1, 1", "1052672"),
        ("2097152, 4096", "1, 1", "2097152"),
        ("4096, 1073741824", "1, 1", "1073741824"),
    ] {
        let refused = unfit(&weights(sizes, given));
        let expected = format!("a block of {block} bytes is larger than 1/1024 of the span");
        assert!(refused.contains(&expected), "{sizes} at {given}: {refused}");
    }
    let large = unfit(&weights("4096, 2147483648", "1, 1"));
    assert!(large.contains("a block of 2147483648 bytes"), "{large}");
    let unaligned = unfit(&weights("8192, 12288", "0, 1"));
    assert!(unaligned.contains("writes of 12288 bytes"), "{unaligned}");
    let no_large = "sizes: the class of large_object_bytes has weight 0, so the raw mode has no large read to measure";
    assert_eq!(unfit(&weights("8192, 12288", "1, 0")), no_large);
    let oversized = unfit(&weights("4096, 2097152", "1, 0"));
    let block = "a block of 2097152 bytes is larger than 1/1024 of the span";
    assert!(oversized.contains(block), "{oversized}");
    let no_write = "rates: miss_share is 0, so the raw mode has no write to measure";
    let unwritten = workload_with(&[("\"miss_share\": 0.25", "\"miss_share\": 0")]);
    assert_eq!(unfit(&unwritten), no_write);
    assert_eq!(fit(&weights("8192, 12288", "1, 1")), Ok(()));
    assert_eq!(fit(&weights("4096, 1048576", "0, 1")), Ok(()));
    assert_eq!(fit(&made()), Ok(()));
    let sizes = |count: u64, step: u64| {
        let sizes: Vec<String> = (1..=count).map(|n| (n * step).to_string()).collect();
        sizes.join(", ")
    };
    let ones = |count: usize| vec!["1"; count].join(", ");
    assert_eq!(fit(&sized(2, &sizes(63, 4096), &ones(63))), Ok(()));
    let full = unfit(&sized(2, &sizes(64, 4096), &ones(64)));
    assert!(full.contains("takes 64 entries"), "{full}");
}

#[test]
fn a_split_whose_sizes_are_no_multiples_of_the_smallest_holds_no_entry_of_no_share_and_reads_unaligned()
 {
    let options = |workload: &Workload| {
        let jobs = admitted(workload);
        let named = ["read-rate", "write-rate"];
        let split: Vec<(String, Option<String>)> = named
            .iter()
            .map(|name| {
                let job = jobs
                    .iter()
                    .find(|job| job.name() == *name)
                    .expect("the job");
                let value = |key: &str| {
                    let found = job.options().iter().find(|(option, _)| *option == key);
                    found.map(|(_, value)| value.clone())
                };
                (value("bssplit").expect("a split"), value("bs_unaligned"))
            })
            .collect();
        split
    };
    let mixed = weights("8192, 15743, 241011, 8076", "1, 1, 1, 1");
    for (split, unaligned) in options(&mixed) {
        assert_eq!(split, "8192/50:16384/25:241664/25");
        assert!(
            split.split(':').all(|entry| !entry.ends_with("/0")),
            "{split}"
        );
        assert_eq!(unaligned.as_deref(), Some("1"));
    }
    let text = job_file(&mixed).expect("the mixed workload fits");
    assert_eq!(text.matches("bs_unaligned=1\n").count(), 2);
    let jobs: Vec<&str> = text.split("\n\n").collect();
    let paced: Vec<&&str> = jobs.iter().filter(|job| job.contains("\nrate=")).collect();
    let blocks = ["8192", "16384", "241664", "8192", "16384", "241664"];
    assert_eq!(
        paced.len(),
        blocks.len(),
        "one job a size of positive share"
    );
    for (job, block) in paced.iter().zip(blocks) {
        assert!(job.contains(&format!("\nbs={block}\n")), "{job}");
        assert!(!job.contains("bs_unaligned"), "{job}");
        assert!(!job.contains("bssplit"), "{job}");
    }
    assert!(!text.contains("/0:") && !text.contains("/0\n"));
    for (split, unaligned) in options(&weights("8192, 16384", "1, 1")) {
        assert_eq!(split, "8192/50:16384/50");
        assert_eq!(unaligned, None);
    }
}

#[test]
fn one_unaligned_notice_a_split_section_ahead_of_the_json_is_read_only_where_the_job_file_sets_bs_unaligned()
 {
    let noted = |count: usize| format!("{}{OUTPUT}", NOTICE.repeat(count));
    for count in [1, 4] {
        assert!(
            matches!(refused(&noted(count)), Refusal::Unreadable(_)),
            "{count} notices ahead of an aligned workload's output"
        );
    }
    let mixed = flushed_mixed();
    let json = FLUSHED
        .strip_prefix(NOTICE.repeat(2).as_str())
        .expect("two notices stand ahead of the JSON");
    let derived = |count: usize| {
        let output = format!("{}{json}", NOTICE.repeat(count));
        judge(&mixed, output.as_bytes())
    };
    let accepted = derived(2);
    assert!(accepted.is_ok(), "{accepted:?}");
    assert_eq!(derived(0), accepted, "the JSON alone");
    for count in [1, 3, 4, 5, 8] {
        let refused = derived(count);
        assert!(
            matches!(refused, Err(Refusal::Unreadable(_))),
            "{count} notices"
        );
        assert_ne!(refused, accepted, "{count} notices");
    }
    let behind = format!("{NOTICE}{{{NOTICE}{}", &json[1..]);
    assert!(matches!(
        judge(&mixed, behind.as_bytes()),
        Err(Refusal::Unreadable(_))
    ));
    let other = format!("{NOTICE}fio: another notice\n{json}");
    assert!(matches!(
        judge(&mixed, other.as_bytes()),
        Err(Refusal::Unreadable(_))
    ));
}

#[test]
fn the_made_output_gives_the_seven_raw_lines() {
    let verdict = judge(&made(), OUTPUT.as_bytes()).expect("the output is judged");
    let text = verdict.text();
    assert_eq!(text, include_str!("../../tests/measure/raw-measures.txt"));
    assert!(verdict.notes().is_empty());
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(names, super::MEASURES);
}

fn refused(output: &str) -> Refusal {
    judge(&made(), output.as_bytes()).expect_err("the output is refused")
}

#[test]
fn an_output_that_is_no_json_object_of_the_shape_is_refused() {
    assert!(matches!(refused("fio-3.32\n"), Refusal::Unreadable(_)));
    assert!(matches!(
        refused(&format!("note: x\n{OUTPUT}")),
        Refusal::Unreadable(_)
    ));
    assert_eq!(refused("[]"), Refusal::Shape("output".to_owned()));
    let no_jobs = OUTPUT.replacen("\"jobs\" :", "\"tasks\" :", 1);
    assert_eq!(refused(&no_jobs), Refusal::Shape("output.jobs".to_owned()));
    let no_side = nth(OUTPUT, "\"read\" : {", 1, "\"reads\" : {");
    assert_eq!(
        refused(&no_side),
        Refusal::Shape("output.jobs[1].read".to_owned())
    );
    let text = nth(
        OUTPUT,
        "\"io_bytes\" : 1049624576",
        0,
        "\"io_bytes\" : \"1049624576\"",
    );
    assert_eq!(
        refused(&text),
        Refusal::Shape("output.jobs[4].read.io_bytes".to_owned())
    );
}

#[test]
fn a_global_option_other_than_the_device_and_the_span_is_refused() {
    let extra = OUTPUT.replacen("\"size\" :", "\"rate\" : \"1\",\n    \"size\" :", 1);
    assert_eq!(refused(&extra), Refusal::Global("rate".to_owned()));
    let device = OUTPUT.replacen("/dev/made", "/dev/other", 1);
    assert!(judge(&made(), device.as_bytes()).is_ok());
}

#[test]
fn a_reported_size_other_than_the_volume_is_refused() {
    for size in ["\"1G\"", "\"2147483648\"", "1073741824"] {
        let text = OUTPUT.replacen(
            "\"size\" : \"1073741824\"",
            &format!("\"size\" : {size}"),
            1,
        );
        assert_eq!(refused(&text), Refusal::Size, "{size}");
    }
    let absent = OUTPUT.replacen(",\n    \"size\" : \"1073741824\"", "", 1);
    assert_eq!(refused(&absent), Refusal::Size);
}

#[test]
fn a_job_with_an_error_is_refused() {
    let text = nth(OUTPUT, "\"error\" : 0", 3, "\"error\" : 5");
    assert_eq!(refused(&text), Refusal::Error("write".to_owned()));
}

#[test]
fn a_missing_job_or_a_job_of_another_name_is_refused() {
    let renamed = nth(
        OUTPUT,
        "\"jobname\" : \"read-large\"",
        0,
        "\"jobname\" : \"read-big\"",
    );
    assert_eq!(refused(&renamed), Refusal::Name(2));
    let start = OUTPUT
        .find("    {\n      \"jobname\" : \"write-rate\"")
        .expect("the last job");
    let end = OUTPUT.rfind("\n  ],").expect("the end of the jobs");
    let cut = format!(
        "{}{}",
        OUTPUT[..start].trim_end().trim_end_matches(','),
        &OUTPUT[end..]
    );
    assert_eq!(refused(&cut), Refusal::Jobs(5, 6));
}

#[test]
fn a_job_whose_options_differ_from_the_derivation_is_refused() {
    let changed = nth(
        OUTPUT,
        "\"rate\" : \"3145728\"",
        0,
        "\"rate\" : \"3145729\"",
    );
    assert_eq!(
        refused(&changed),
        Refusal::Options("read".to_owned(), Unlike::default())
    );
    let added = nth(
        OUTPUT,
        "\"rw\" : \"write\",",
        1,
        "\"rw\" : \"write\",\n        \"fsync\" : \"1\",",
    );
    assert_eq!(
        refused(&added),
        Refusal::Options("write".to_owned(), Unlike::default())
    );
    let device = nth(
        OUTPUT,
        "\"rw\" : \"write\",",
        0,
        "\"rw\" : \"write\",\n        \"filename\" : \"/dev/made\",",
    );
    assert_eq!(
        refused(&device),
        Refusal::Options("prefill".to_owned(), Unlike::default())
    );
    let dropped = nth(OUTPUT, ",\n        \"time_based\" : \"1\"", 0, "");
    assert_eq!(
        refused(&dropped),
        Refusal::Options("read".to_owned(), Unlike::default())
    );
    let renamed = nth(OUTPUT, "\"iodepth\" : \"2\"", 4, "\"iodepth\" : 2");
    assert_eq!(
        refused(&renamed),
        Refusal::Options("write-rate".to_owned(), Unlike::default())
    );
    let mistyped = |output: &str| {
        let marked = member(output, "prefill", "sync", "total_ios", MARK);
        marked.replace(&MARK.to_string(), "\"0\"")
    };
    assert_eq!(
        refused(&mistyped(OUTPUT)),
        Refusal::Shape("output.jobs[0].sync.total_ios".to_owned()),
        "a sync count of the first entry that is no number"
    );
    assert_eq!(
        refused(&mistyped(&renamed)),
        Refusal::Options("write-rate".to_owned(), Unlike::default()),
        "the options of the last entry are held ahead of any entry's sides"
    );
}

#[test]
fn a_refusal_of_a_job_s_options_names_the_first_that_differs_with_both_values() {
    let stamp = "workload_sha256=37bd711137ac7c49a1ef8d76651c215a12478f64e10f886a2c6677e0c63540fc";
    let other = stamp.replacen("37bd", "47bd", 1);
    let rate = ("\"rate\" : \"3145728\"", "\"rate\" : \"3145729\"");
    let cases = [
        (
            nth(OUTPUT, rate.0, 0, "\"rate\" : \"1\\nMEASURE \\\"x\\\"\""),
            "read",
            "rate=3145728",
            "rate=1\\nMEASURE \\\"x\\\"".to_owned(),
        ),
        (
            nth(OUTPUT, rate.0, 0, rate.1),
            "read",
            "rate=3145728",
            "rate=3145729".to_owned(),
        ),
        (
            nth(
                &nth(OUTPUT, rate.0, 0, rate.1),
                "\"iodepth\" : \"2\"",
                0,
                "\"iodepth\" : \"3\"",
            ),
            "read",
            "rate=3145728",
            "rate=3145729".to_owned(),
        ),
        (
            nth(
                OUTPUT,
                "\"rw\" : \"write\",",
                0,
                "\"rw\" : \"write\",\n\"filename\" : \"/dev/made\",",
            ),
            "prefill",
            "bs=1048576",
            "filename=/dev/made".to_owned(),
        ),
        (
            nth(
                OUTPUT,
                "\"bs\" : \"1048576\"",
                0,
                "\"bs\" : \"1048576\",\n\"fsync\" : \"1\"",
            ),
            "prefill",
            "no option",
            "fsync=1".to_owned(),
        ),
        (
            nth(OUTPUT, ",\n        \"time_based\" : \"1\"", 0, ""),
            "read",
            "time_based=1",
            "no option".to_owned(),
        ),
        (
            nth(OUTPUT, "\"iodepth\" : \"2\"", 4, "\"iodepth\" : 2"),
            "write-rate",
            "iodepth=2",
            "iodepth with a value that is no text".to_owned(),
        ),
        (
            nth(
                OUTPUT,
                &format!("\"desc\" : \"{stamp}\""),
                1,
                &format!("\"desc\" : \"{other}\""),
            ),
            "read",
            &format!("description={stamp}"),
            format!("desc={other}"),
        ),
    ];
    for (output, job, file, found) in cases {
        let line = format!(
            "job {job}: its options are not the job file's: at the first that differs the job \
             file gives {file} and the output gives {found}"
        );
        assert_eq!(refused(&output).to_string(), line);
    }
}

#[test]
fn an_absent_percentile_is_refused() {
    let key = nth(
        OUTPUT,
        "\"99.000000\" : 1974272",
        0,
        "\"99.500000\" : 1974272",
    );
    assert_eq!(
        refused(&key),
        Refusal::Percentile("read-large".to_owned(), "99.000000")
    );
    let at = OUTPUT
        .find("\"jobname\" : \"write\"")
        .expect("the write job");
    let object = OUTPUT[at..].find("\"percentile\" :").expect("a percentile") + at;
    let text = format!(
        "{}\"percentiles\" :{}",
        &OUTPUT[..object],
        &OUTPUT[object + 14..]
    );
    assert_eq!(
        refused(&text),
        Refusal::Percentile("write".to_owned(), "50.000000")
    );
}

fn percentile(output: &str, job: &str, side: &str, key: &str, to: &str) -> String {
    let at = output
        .find(&format!("\"jobname\" : \"{job}\""))
        .expect("the job stands");
    let side_at = output[at..]
        .find(&format!("\"{side}\" : {{"))
        .expect("the side stands")
        + at;
    let from = output[side_at..]
        .find(&format!("\"{key}\" : "))
        .expect("the percentile stands")
        + side_at;
    let end = from + output[from..].find(['\n', ',']).expect("the member ends");
    format!("{}{to}{}", &output[..from], &output[end..])
}

#[test]
fn each_latency_job_holds_its_three_percentiles_in_order() {
    for (job, side, p50, p90, p99) in [
        ("read", "read", 1_581_056u128, 2_146_304u128, 2_146_304u128),
        ("read-large", "read", 1_597_440, 1_974_272, 1_974_272),
        ("write", "write", 3_620_864, 3_883_008, 3_883_008),
        ("prefill", "write", 3_162_112, 3_293_184, 3_522_560),
        ("read-rate", "read", 1_630_208, 3_817_472, 4_423_680),
        ("write-rate", "write", 3_162_112, 3_293_184, 3_489_792),
    ] {
        let set = |key: &str, value: u128| {
            let member = format!("\"{key}\" : {value}");
            percentile(OUTPUT, job, side, key, &member)
        };
        assert_eq!(set("50.000000", p50), OUTPUT, "{job}");
        assert_eq!(set("90.000000", p90), OUTPUT, "{job}");
        assert_eq!(set("99.000000", p99), OUTPUT, "{job}");
        let below = set("99.000000", p90 - 1);
        let judged = judge(&made(), below.as_bytes());
        assert_eq!(
            judged,
            Err(Refusal::Order(job.to_owned())),
            "{job}: p99 below p90"
        );
        let low = set("90.000000", p50 - 1);
        let judged = judge(&made(), low.as_bytes());
        assert_eq!(
            judged,
            Err(Refusal::Order(job.to_owned())),
            "{job}: p90 below p50"
        );
        let level = set("50.000000", p90);
        let judged = judge(&made(), level.as_bytes());
        assert!(judged.is_ok(), "{job}: equal percentiles: {judged:?}");
        let upper = set("99.000000", p90);
        let judged = judge(&made(), upper.as_bytes());
        assert!(judged.is_ok(), "{job}: p99 equal to p90: {judged:?}");
        for key in ["50.000000", "90.000000", "99.000000"] {
            let renamed = percentile(OUTPUT, job, side, key, "\"1.000000\" : 1");
            assert_eq!(
                refused(&renamed),
                Refusal::Percentile(job.to_owned(), key),
                "{job} without {key}"
            );
        }
    }
}

#[test]
fn a_latency_job_whose_side_moved_no_request_is_refused() {
    for (job, side) in [("read", "read"), ("read-large", "read"), ("write", "write")] {
        let idle = moved(OUTPUT, job, side, 0, 0);
        assert_eq!(refused(&idle), Refusal::NoBytes(job.to_owned()), "{job}");
    }
    assert_eq!(
        Refusal::NoBytes("read".to_owned()).to_string(),
        "job read: its side moved no request"
    );
    for (job, side, requests) in [
        ("prefill", "write", 1024u128),
        ("read", "read", 6),
        ("read-large", "read", 6),
        ("write", "write", 2),
        ("read-rate", "read", 1001),
        ("write-rate", "write", 628),
    ] {
        assert_eq!(sampled(OUTPUT, job, side, requests), OUTPUT, "{job}");
        for other in [requests - 1, requests + 1] {
            let output = sampled(OUTPUT, job, side, other);
            assert_eq!(refused(&output), Refusal::Samples(job.to_owned()), "{job}");
        }
    }
    for (job, side) in [
        ("prefill", "write"),
        ("read-rate", "read"),
        ("write-rate", "write"),
    ] {
        let renamed = percentile(OUTPUT, job, side, "90.000000", "\"1.000000\" : 1");
        let absent = Refusal::Percentile(job.to_owned(), "90.000000");
        assert_eq!(refused(&renamed), absent, "{job}");
    }
    assert_eq!(
        Refusal::Samples("read".to_owned()).to_string(),
        "job read: lat_ns.N is not the count of its side's requests"
    );
}

#[test]
fn a_rate_job_whose_side_holds_no_bandwidth_sample_is_refused() {
    for (job, side) in [("read-rate", "read"), ("write-rate", "write")] {
        let empty = member(OUTPUT, job, side, "bw_samples", 0);
        let empty = member(&empty, job, side, "bw_min", 0);
        let empty = member(&empty, job, side, "bw_max", 0);
        assert_ne!(empty, OUTPUT);
        assert_eq!(refused(&empty), Refusal::Windows(job.to_owned()), "{job}");
        let one = member(OUTPUT, job, side, "bw_samples", 1);
        assert!(
            judge(&made(), one.as_bytes()).is_ok(),
            "{job} with one sample"
        );
    }
    assert_eq!(
        Refusal::Windows("read-rate".to_owned()).to_string(),
        "job read-rate: bw_samples is 0"
    );
}

#[test]
fn a_split_is_unaligned_by_its_sizes_of_positive_share_alone() {
    let unaligned = weights("4096, 8192, 12288", "0, 1, 1");
    assert_eq!(fit(&unaligned), Ok(()));
    let split = option_of(&unaligned, "read-rate", "bssplit");
    assert_eq!(split.as_deref(), Some("8192/50:12288/50"));
    for name in ["read-rate", "write-rate"] {
        let option = option_of(&unaligned, name, "bs_unaligned");
        assert_eq!(option.as_deref(), Some("1"), "{name}");
    }
    let paced = ["read", "read-12288", "write", "write-12288"];
    for name in paced {
        let option = option_of(&unaligned, name, "bs_unaligned");
        assert_eq!(option, None, "{name}: a job of one size");
    }
    let text = job_file(&unaligned).expect("the workload fits");
    assert_eq!(text.matches("bs_unaligned=1\n").count(), 2);
    assert!(!text.contains("4096/"), "the class of no share is left out");
    assert!(
        !text.contains("bs=4096\n"),
        "no job for the class of no share"
    );
    let aligned = weights("4096, 8192, 16384", "0, 1, 1");
    assert_eq!(fit(&aligned), Ok(()));
    for name in [
        "read",
        "read-16384",
        "write",
        "write-16384",
        "read-rate",
        "write-rate",
    ] {
        assert_eq!(option_of(&aligned, name, "bs_unaligned"), None, "{name}");
    }
}

#[test]
fn a_filename_that_names_no_one_device_is_refused() {
    let device = "\"filename\" : \"/dev/made\"";
    for name in ["\"\"", "\"/dev/a:/dev/b\""] {
        let text = OUTPUT.replacen(device, &format!("\"filename\" : {name}"), 1);
        assert_eq!(refused(&text), Refusal::Device, "{name}");
    }
    let absent = OUTPUT.replacen(&format!("{device},"), "", 1);
    assert_eq!(refused(&absent), Refusal::Device);
    let escaped = OUTPUT.replacen(device, "\"filename\" : \"/dev/a\\\\:b\"", 1);
    assert!(judge(&made(), escaped.as_bytes()).is_ok());
    let dollars = OUTPUT.replacen(
        device,
        "\"filename\" : \"/dev/made$ncpus${N}$pagesize$mb_memory\"",
        1,
    );
    assert!(judge(&made(), dollars.as_bytes()).is_ok());
}

#[test]
fn a_file_name_with_a_byte_that_is_no_utf_8_is_refused_as_unreadable() {
    let device = "\"filename\" : \"/dev/made";
    let at = OUTPUT
        .find(device)
        .expect("the golden output names /dev/made")
        + device.len();
    let mut output = OUTPUT.as_bytes().to_vec();
    output.insert(at, 0xFF);
    let judged = judge(&made(), &output);
    assert!(
        matches!(&judged, Err(Refusal::Unreadable(fault))
            if fault.kind() == &FaultKind::NotUtf8 && fault.at() == at),
        "{judged:?}"
    );
}

#[test]
fn a_prefill_that_wrote_less_than_the_span_is_refused() {
    let text = OUTPUT.replacen("\"io_bytes\" : 1073741824", "\"io_bytes\" : 536870912", 1);
    assert_eq!(
        refused(&text),
        Refusal::Prefill("prefill".to_owned(), 536870912)
    );
    let texts = [
        (
            Refusal::Prefill("prefill".to_owned(), 536870912),
            "job prefill: 536870912 bytes written, not the span",
        ),
        (
            Refusal::Prefill("prefill-1".to_owned(), 1),
            "job prefill-1: 1 bytes written, not the span",
        ),
        (
            Refusal::Group("read-rate-1".to_owned(), 2, 1),
            "job read-rate-1: groupid is 2 and its section's index is 1",
        ),
    ];
    for (refusal, text) in texts {
        assert_eq!(refusal.to_string(), text);
    }
}

#[test]
fn a_member_of_another_type_is_refused_with_its_path() {
    let filename = OUTPUT.replacen("\"filename\" : \"/dev/made\"", "\"filename\" : 7", 1);
    let path = "output.global options.filename";
    assert_eq!(refused(&filename), Refusal::Shape(path.to_owned()));
    let absent = OUTPUT.replacen("\"global options\" :", "\"options\" :", 1);
    let path = "output.global options";
    assert_eq!(refused(&absent), Refusal::Shape(path.to_owned()));
    let at = OUTPUT.find("\"jobname\" : \"read\"").expect("the read job");
    let latency = OUTPUT[at..].find("\"lat_ns\" : {").expect("lat_ns") + at;
    let text = format!(
        "{}\"lat_ns\" : 7, \"x\" : {{{}",
        &OUTPUT[..latency],
        &OUTPUT[latency + 12..]
    );
    let path = "output.jobs[1].read.lat_ns";
    assert_eq!(refused(&text), Refusal::Shape(path.to_owned()));
    let decimal = nth(
        OUTPUT,
        "\"50.000000\" : 1581056",
        0,
        "\"50.000000\" : 1581056.5",
    );
    let path = "output.jobs[1].read.lat_ns.percentile.50.000000";
    assert_eq!(refused(&decimal), Refusal::Shape(path.to_owned()));
}

#[test]
fn a_latency_floors_its_nanoseconds_to_microseconds_and_each_quantile_reads_its_key() {
    let text = nth(
        OUTPUT,
        "\"99.000000\" : 2146304",
        0,
        "\"99.000000\" : 2200999",
    );
    let text = nth(
        &text,
        "\"50.000000\" : 1581056",
        0,
        "\"50.000000\" : 1581999",
    );
    let verdict = judge(&made(), text.as_bytes()).expect("judged");
    let values: Vec<(&str, u128)> = verdict
        .lines()
        .iter()
        .map(|line| (line.name(), line.value()))
        .take(3)
        .collect();
    assert_eq!(
        values,
        [
            ("raw-read-p50", 1581),
            ("raw-read-p90", 2146),
            ("raw-read-p99", 2200)
        ]
    );
}

#[test]
fn the_write_and_large_read_rates_round_their_requests_up() {
    let find = |workload: &Workload, name: &str, key: &str| -> String {
        let jobs = admitted(workload);
        let job = jobs.iter().find(|job| job.name() == name).expect("the job");
        let option = job.options().iter().find(|(option, _)| *option == key);
        option.expect("the option").1.clone()
    };
    let six = workload_with(&[("\"requests_per_second\": 3", "\"requests_per_second\": 6")]);
    assert_eq!(find(&six, "write", "rate"), (2 * 1_048_576).to_string());
    let halves = workload_with(&[
        ("[0, 1]", "[1, 1]"),
        ("\"volume_gib\": 1", "\"volume_gib\": 32"),
    ]);
    assert_eq!(find(&halves, "read-large", "rate_iops"), "2");
    assert_eq!(find(&halves, "read-rate", "bssplit"), "4096/50:1048576/50");
    for (name, block, rate) in [
        ("read", "4096", "6144"),
        ("read-1048576", "1048576", "1572864"),
        ("write", "4096", "2048"),
        ("write-1048576", "1048576", "524288"),
    ] {
        assert_eq!(find(&halves, name, "bs"), block, "{name}");
        assert_eq!(
            find(&halves, name, "rate"),
            rate,
            "{name}: half its section's cap"
        );
    }
}

#[test]
fn an_extra_job_a_percentile_or_a_jobname_of_another_type_is_refused() {
    let start = OUTPUT
        .find("    {\n      \"jobname\" : \"write-rate\"")
        .expect("the last job");
    let end = OUTPUT.rfind("\n  ],").expect("the end of the jobs");
    let last = OUTPUT[start..end].trim_end();
    let extra = format!("{},\n{last}{}", &OUTPUT[..end], &OUTPUT[end..]);
    assert_eq!(refused(&extra), Refusal::Jobs(7, 6));
    let at = OUTPUT.find("\"jobname\" : \"read\"").expect("the read job");
    let object = OUTPUT[at..]
        .find("\"percentile\" : {")
        .expect("a percentile")
        + at;
    let text = format!(
        "{}\"percentile\" : 7, \"x\" : {{{}",
        &OUTPUT[..object],
        &OUTPUT[object + 16..]
    );
    let path = "output.jobs[1].read.lat_ns.percentile";
    assert_eq!(refused(&text), Refusal::Shape(path.to_owned()));
    let name = nth(OUTPUT, "\"jobname\" : \"read\"", 0, "\"jobname\" : 7");
    assert_eq!(
        refused(&name),
        Refusal::Shape("output.jobs[1].jobname".to_owned())
    );
}

#[test]
fn the_split_hands_two_leftover_percents_to_the_first_classes_of_the_largest_remainder() {
    let workload = weights(
        "4096, 8192, 12288, 16384, 20480, 24576, 28672",
        "1, 1, 1, 1, 1, 1, 1",
    );
    let percents: Vec<u128> = split(&workload).iter().map(|share| share.1).collect();
    assert_eq!(percents, [15, 15, 14, 14, 14, 14, 14]);
    let workload = weights("4096, 8192, 12288", "1, 3, 3");
    let percents: Vec<u128> = split(&workload).iter().map(|share| share.1).collect();
    assert_eq!(percents, [14, 43, 43]);
    let workload = weights("4096, 8192, 12288", "6, 1, 1");
    let percents: Vec<u128> = split(&workload).iter().map(|share| share.1).collect();
    assert_eq!(
        percents,
        [75, 13, 12],
        "the leftover percent goes to the largest remainder, not the largest weight"
    );
}

#[test]
fn depth_times_and_span_come_each_from_its_own_field() {
    let workload = workload_with(&[
        ("\"concurrency\": 2", "\"concurrency\": 3"),
        ("\"steady_s\": 2", "\"steady_s\": 5"),
        ("\"saturation_s\": 1", "\"saturation_s\": 7"),
        ("\"volume_gib\": 1", "\"volume_gib\": 4"),
    ]);
    let jobs = admitted(&workload);
    let option = |name: &str, key: &str| {
        let job = jobs.iter().find(|job| job.name() == name).expect("the job");
        let found = job.options().iter().find(|(option, _)| *option == key);
        found.map(|(_, value)| value.clone())
    };
    for (name, seconds) in [
        ("read", "5"),
        ("read-large", "5"),
        ("write", "5"),
        ("read-rate", "7"),
        ("write-rate", "7"),
    ] {
        assert_eq!(option(name, "iodepth").as_deref(), Some("3"), "{name}");
        assert_eq!(option(name, "runtime").as_deref(), Some(seconds), "{name}");
        let average = format!("{seconds}00");
        assert_eq!(option(name, "bwavgtime"), Some(average), "{name}");
    }
    assert_eq!(judge(&workload, OUTPUT.as_bytes()), Err(Refusal::Size));
}

#[test]
fn the_large_read_rounds_its_block_up_to_a_multiple_of_4096() {
    let jobs = admitted(&weights("4096, 5000", "1, 1"));
    let large = jobs
        .iter()
        .find(|job| job.name() == "read-large")
        .expect("read-large");
    let block = large.options().iter().find(|(key, _)| *key == "bs");
    assert_eq!(block.map(|(_, value)| value.as_str()), Some("8192"));
    let read = jobs
        .iter()
        .find(|job| job.name() == "read-rate")
        .expect("read-rate");
    let split = read.options().iter().find(|(key, _)| *key == "bssplit");
    assert_eq!(
        split.map(|(_, value)| value.as_str()),
        Some("4096/50:8192/50")
    );
}

#[test]
fn a_flushed_workload_refuses_the_unflushed_output_and_one_of_its_options_with_no_sync() {
    let raw_flush = workload_with(&[("\"raw_flush\": false", "\"raw_flush\": true")]);
    let text = stamped(&raw_flush, OUTPUT);
    assert_ne!(text, OUTPUT);
    assert_eq!(
        judge(&raw_flush, text.as_bytes()),
        Err(Refusal::Options("write".to_owned(), Unlike::default()))
    );
    let no_sync = output_of(&raw_flush);
    let dsync = ",\n        \"sync\" : \"dsync\"";
    let fsync = ",\n        \"fsync\" : \"1\",\n        \"end_fsync\" : \"1\"";
    assert_eq!(no_sync.matches(dsync).count(), 1, "the rated write job");
    let legacy = no_sync.replacen(dsync, fsync, 1);
    assert_eq!(
        judge(&raw_flush, legacy.as_bytes()),
        Err(Refusal::Options("write".to_owned(), Unlike::default())),
        "a rated write job that holds fsync and end_fsync"
    );
    assert_eq!(
        judge(&raw_flush, no_sync.as_bytes()),
        Err(Refusal::Sync("write-rate".to_owned()))
    );
    assert_eq!(
        Refusal::Sync("write-rate".to_owned()).to_string(),
        "job write-rate: sync.total_ios is outside the window its writes and passes give"
    );
}

#[test]
fn an_option_of_another_name_with_the_same_value_is_refused() {
    let renamed = nth(OUTPUT, "\"iodepth\" : \"2\"", 0, "\"iodeptx\" : \"2\"");
    assert_eq!(
        refused(&renamed),
        Refusal::Options("read".to_owned(), Unlike::default())
    );
}

#[test]
fn a_rate_line_reads_io_bytes_over_runtime_and_clamps_its_bounds() {
    let stale = OUTPUT
        .replace("\"bw_bytes\" : 1046485120", "\"bw_bytes\" : 1")
        .replace("\"bw_bytes\" : 657847880", "\"bw_bytes\" : 1");
    let below = nth(&stale, "\"bw_min\" : 512000", 0, "\"bw_min\" : 1100000");
    let verdict = judge(&made(), below.as_bytes()).expect("judged");
    let text = verdict.text();
    let rate = text
        .lines()
        .find(|line| line.contains("raw-read-rate"))
        .expect("the read rate");
    assert_eq!(
        rate,
        r#"MEASURE {"target": "made.raw-read-rate", "value": 1046485120, "low": 1046485120, "high": 1258291200}"#
    );
}

#[test]
fn a_rate_job_of_no_runtime_or_of_reversed_bandwidth_bounds_is_refused_in_both_directions() {
    let cases = [
        (
            "\"runtime\" : 1003",
            "\"runtime\" : 0",
            Refusal::Runtime("read-rate".to_owned()),
        ),
        (
            "\"runtime\" : 1001",
            "\"runtime\" : 0",
            Refusal::Runtime("write-rate".to_owned()),
        ),
        (
            "\"bw_min\" : 512000",
            "\"bw_min\" : 1228801",
            Refusal::Bandwidth("read-rate".to_owned()),
        ),
        (
            "\"bw_min\" : 633553",
            "\"bw_min\" : 655361",
            Refusal::Bandwidth("write-rate".to_owned()),
        ),
    ];
    for (from, to, refusal) in cases {
        assert_eq!(OUTPUT.matches(from).count(), 1, "{from}");
        let text = OUTPUT.replacen(from, to, 1);
        assert_eq!(refused(&text), refusal, "{to}");
        let (job, side, empty) = match &refusal {
            Refusal::Runtime(job) if job == "read-rate" => ("read-rate", "read", refusal.clone()),
            Refusal::Runtime(_) => ("write-rate", "write", refusal.clone()),
            Refusal::Bandwidth(job) if job == "read-rate" => (
                "read-rate",
                "read",
                Refusal::NoBytes("read-rate".to_owned()),
            ),
            _ => (
                "write-rate",
                "write",
                Refusal::NoBytes("write-rate".to_owned()),
            ),
        };
        let emptied = moved(&text, job, side, 0, 0);
        assert_eq!(refused(&emptied), empty, "{to} with no request");
    }
    let level = OUTPUT.replacen("\"bw_min\" : 512000", "\"bw_min\" : 1228800", 1);
    let verdict = judge(&made(), level.as_bytes()).expect("equal bandwidth bounds are judged");
    let rate = verdict
        .lines()
        .iter()
        .find(|line| line.name() == "raw-read-rate")
        .expect("the read rate");
    assert_eq!(
        (rate.value(), rate.low(), rate.high()),
        (1_046_485_120, 1_046_485_120, 1_258_291_200)
    );
}

#[test]
fn a_backslash_escapes_the_colon_behind_it_and_no_other_byte() {
    let device = "\"filename\" : \"/dev/made\"";
    for name in [r"/dev/a\\\\:b", r"/dev/a\\:b\\:c", r"/dev/a\\\\b"] {
        let text = OUTPUT.replacen(device, &format!("\"filename\" : \"{name}\""), 1);
        assert!(judge(&made(), text.as_bytes()).is_ok(), "{name}");
    }
    for name in [":/dev/a", "/dev/a:", r"/dev/a\\\\b:c", "/dev/a::b"] {
        let text = OUTPUT.replacen(device, &format!("\"filename\" : \"{name}\""), 1);
        assert_eq!(refused(&text), Refusal::Device, "{name}");
    }
}

fn member(output: &str, job: &str, side: &str, key: &str, value: u128) -> String {
    let at = output
        .find(&format!("\"jobname\" : \"{job}\""))
        .expect("the job stands");
    let side_at = output[at..]
        .find(&format!("\"{side}\" : {{"))
        .expect("the side stands")
        + at;
    let from = output[side_at..]
        .find(&format!("\"{key}\" : "))
        .expect("the key stands");
    let start = side_at + from + key.len() + 5;
    let end = start + output[start..].find(',').expect("a comma ends the value");
    format!("{}{value}{}", &output[..start], &output[end..])
}

fn top(output: &str, job: &str, key: &str) -> std::ops::Range<usize> {
    let at = output
        .find(&format!("\"jobname\" : \"{job}\""))
        .expect("the job stands");
    let key = format!("\n      \"{key}\" : ");
    let start = at + output[at..].find(&key).expect("the key stands") + key.len();
    start..start + output[start..].find(',').expect("a comma ends the value")
}

fn whole(output: &str, job: &str, key: &str, value: u128) -> String {
    let at = top(output, job, key);
    format!("{}{value}{}", &output[..at.start], &output[at.end..])
}

fn sampled(output: &str, job: &str, side: &str, samples: u128) -> String {
    let counted = latency(output, job, side, "N", samples);
    if counted == output {
        return counted;
    }
    let longest = match samples {
        0 => 0,
        _ => output[figure(output, job, side, "max")]
            .parse::<u128>()
            .expect("a longest sample"),
    };
    let counted = latency(&counted, job, side, "max", longest);
    let counted = latency(&counted, job, side, "mean", format!("{longest}.000000"));
    match samples {
        0 => latency(&counted, job, side, "min", 0),
        _ => counted,
    }
}

fn figure(output: &str, job: &str, side: &str, key: &str) -> std::ops::Range<usize> {
    let at = output
        .find(&format!("\"jobname\" : \"{job}\""))
        .expect("the job stands");
    let side_at = output[at..]
        .find(&format!("\"{side}\" : {{"))
        .expect("the side stands")
        + at;
    let latency = output[side_at..]
        .find("\"lat_ns\" : {")
        .expect("the latency stands")
        + side_at;
    let member = format!("\"{key}\" : ");
    let start =
        output[latency..].find(&member).expect("the member stands") + latency + member.len();
    start..start + output[start..].find(['\n', ',']).expect("the member ends")
}

fn latency(
    output: &str,
    job: &str,
    side: &str,
    key: &str,
    value: impl std::fmt::Display,
) -> String {
    let at = figure(output, job, side, key);
    format!("{}{value}{}", &output[..at.start], &output[at.end..])
}

fn stalled(output: &str, job: &str, side: &str, nanos: u128) -> String {
    let output = latency(output, job, side, "max", nanos);
    latency(&output, job, side, "mean", format!("{nanos}.000000"))
}

fn synced(output: &str, job: &str, syncs: u128) -> String {
    let counted = member(output, job, "sync", "total_ios", syncs);
    sampled(&counted, job, "sync", syncs)
}

fn moved(output: &str, job: &str, side: &str, requests: u128, bytes: u128) -> String {
    let counted = member(output, job, side, "total_ios", requests);
    let counted = member(&counted, job, side, "io_bytes", bytes);
    sampled(&counted, job, side, requests)
}

#[test]
fn a_rated_section_above_its_rate_by_more_than_one_percent_and_one_request_is_refused() {
    for (job, side, unit, rate, at, each) in [
        ("read", "read", "bytes", 3 * MIB, 7u128, MIB),
        ("read-large", "read", "requests", 3, 7, 1),
        ("write", "write", "bytes", MIB, 3, MIB),
    ] {
        let within = moved(OUTPUT, job, side, at, at * MIB);
        let judged = judge(&made(), within.as_bytes());
        assert!(judged.is_ok(), "{job} with {at} requests: {judged:?}");
        let above = moved(OUTPUT, job, side, at + 1, (at + 1) * MIB);
        let limit = (rate * 101 * 2001 + each * 100_000) / 100_000;
        assert!(at * each <= limit && limit < (at + 1) * each, "{job}");
        let over = Refusal::OverRate(job.to_owned(), (at + 1) * each, 2001, limit, unit);
        assert_eq!(refused(&above), over, "{job} with one request more");
        let raised = whole(&above, job, "job_runtime", 4003);
        let raised = member(&raised, job, side, "runtime", 4004);
        let raised = stalled(&raised, job, side, 2_100_000_000);
        assert_eq!(refused(&raised), over, "{job} with both runtimes doubled");
        let stretched = whole(&within, job, "job_runtime", 4003);
        let stretched = member(&stretched, job, side, "runtime", 4004);
        let stretched = stalled(&stretched, job, side, 2_100_000_000);
        let judged = judge(&made(), stretched.as_bytes());
        assert!(
            judged.is_ok(),
            "{job} at its rate with 4003 and 4004 ms behind a long request: {judged:?}"
        );
        let late = member(&within, job, side, "runtime", 1985);
        let judged = judge(&made(), late.as_bytes());
        assert!(
            judged.is_ok(),
            "{job} with a side that started late: {judged:?}"
        );
    }
    let refusal = Refusal::OverRate("read".to_owned(), 8_388_608, 2001, 7_406_123, "bytes");
    assert_eq!(
        refusal.to_string(),
        "job read: 8388608 bytes in 2001 ms are above 7406123, its rate plus 1 percent and its slack"
    );
}

#[test]
fn a_filename_fio_would_rewrite_is_refused() {
    let device = "\"filename\" : \"/dev/made\"";
    for name in [
        "/dev/made;x",
        "/dev/made#x",
        " /dev/made",
        "/dev/made ",
        "/dev/ma\\u0000de",
        "/dev/ma\\tde",
    ] {
        let text = OUTPUT.replacen(device, &format!("\"filename\" : \"{name}\""), 1);
        assert_eq!(refused(&text), Refusal::Device, "{name}");
    }
}

#[test]
fn a_latency_of_no_sample_or_of_falling_percentiles_is_refused() {
    let first = OUTPUT.find("\"jobname\" : \"read\"").expect("the read job");
    let none = sampled(OUTPUT, "read", "read", 0);
    assert_eq!(refused(&none), Refusal::Samples("read".to_owned()));
    let p90 = OUTPUT[first..].find("\"90.000000\" : ").expect("p90") + first + 14;
    let p90_end = p90 + OUTPUT[p90..].find(',').expect("a comma");
    let falling = format!("{}1000{}", &OUTPUT[..p90], &OUTPUT[p90_end..]);
    assert_eq!(refused(&falling), Refusal::Order("read".to_owned()));
}

#[test]
fn a_timed_job_whose_job_runtime_is_short_of_its_seconds_is_refused() {
    for (job, side, millis) in [
        ("read", "read", 2000u128),
        ("read-large", "read", 2000),
        ("write", "write", 2000),
        ("read-rate", "read", 1000),
        ("write-rate", "write", 1000),
    ] {
        let edge = whole(OUTPUT, job, "job_runtime", millis - 1);
        let edge = member(&edge, job, side, "runtime", millis - 5);
        let judged = judge(&made(), edge.as_bytes());
        assert!(judged.is_ok(), "{job}: {judged:?}");
        let short = whole(&edge, job, "job_runtime", millis - 2);
        assert_eq!(refused(&short), Refusal::Short(job.to_owned()), "{job}");
    }
    assert_eq!(
        Refusal::Short("read".to_owned()).to_string(),
        "job read: job_runtime is below its configured seconds less 1 ms, counted once for each job of its entry"
    );
}

#[test]
fn a_side_whose_runtime_is_above_the_jobs_is_refused_ahead_of_its_rate() {
    let doubled = member(OUTPUT, "read", "read", "io_bytes", 12_582_912);
    let doubled = member(&doubled, "read", "read", "total_ios", 12);
    assert!(matches!(refused(&doubled), Refusal::OverRate(job, ..) if job == "read"));
    let stretched = member(&doubled, "read", "read", "runtime", 4004);
    assert_eq!(refused(&stretched), Refusal::Overrun("read".to_owned()));
    for (job, side, total) in [
        ("read", "read", 2001u128),
        ("read-large", "read", 2001),
        ("write", "write", 2003),
        ("read-rate", "read", 1002),
        ("write-rate", "write", 1000),
    ] {
        let at = member(OUTPUT, job, side, "runtime", total + 1);
        assert_eq!(
            at, OUTPUT,
            "{job}: the made side ran one millisecond past its job"
        );
        let past = member(OUTPUT, job, side, "runtime", total + 2);
        assert_eq!(whole(OUTPUT, job, "job_runtime", total), OUTPUT, "{job}");
        assert_eq!(refused(&past), Refusal::Overrun(job.to_owned()), "{job}");
    }
    assert_eq!(
        Refusal::Overrun("read".to_owned()).to_string(),
        "job read: runtime is above job_runtime plus 1 ms, less its configured seconds less 1 ms for each other job of its entry"
    );
}

#[test]
fn a_write_share_under_one_request_a_second_runs_at_one() {
    let workload = workload_with(&[("\"miss_share\": 0.25", "\"miss_share\": 0.001")]);
    assert_eq!(fit(&workload), Ok(()));
    let jobs = admitted(&workload);
    let write = jobs
        .iter()
        .find(|job| job.name() == "write")
        .expect("write");
    let rate = write.options().iter().find(|(key, _)| *key == "rate");
    assert_eq!(rate.map(|(_, value)| value.as_str()), Some("1048576"));
}

#[test]
fn every_section_forbids_fio_to_create_or_lay_out_a_file_at_the_device_path() {
    let text = job_file(&made()).expect("the made workload fits");
    let sections = text.matches("\n[").count() + 1;
    assert_eq!(sections, 6);
    let held = "\nallow_file_create=0\ncreate_on_open=1\nioengine=libaio\n";
    assert_eq!(text.matches(held).count(), sections);
    assert_eq!(text.matches("create_on_open").count(), sections);
}

fn option_of(workload: &Workload, name: &str, key: &str) -> Option<String> {
    let jobs = admitted(workload);
    let job = jobs
        .iter()
        .find(|job| job.name() == name)
        .expect("the job stands");
    let found = job.options().iter().find(|(option, _)| *option == key);
    found.map(|(_, value)| value.clone())
}

#[test]
fn the_large_read_follows_large_object_bytes_where_it_is_not_the_last_class() {
    let workload = workload_with(&[
        ("[4096, 1048576]", "[1048576, 524288]"),
        ("[0, 1]", "[1, 1]"),
    ]);
    assert_eq!(fit(&workload), Ok(()));
    assert_eq!(
        option_of(&workload, "read-large", "bs").as_deref(),
        Some("1048576")
    );
    assert_eq!(
        option_of(&workload, "read-large", "rate_iops").as_deref(),
        Some("2")
    );
}

#[test]
fn a_rate_of_a_fraction_above_one_half_past_a_whole_rounds_up() {
    let workload = workload_with(&[
        ("[0, 1]", "[3, 2]"),
        ("\"miss_share\": 0.25", "\"miss_share\": 0.4"),
        ("\"volume_gib\": 1", "\"volume_gib\": 32"),
    ]);
    assert_eq!(
        option_of(&workload, "read-large", "rate_iops").as_deref(),
        Some("2")
    );
    let rates = ["write", "write-1048576"].map(|name| option_of(&workload, name, "rate"));
    let stated = ["4916", "838861"].map(|rate| Some(rate.to_owned()));
    assert_eq!(
        rates, stated,
        "2 writes a second: 1.2 of 4,096 bytes and 0.8 of 1,048,576 bytes, each byte rate \
         rounded up"
    );
    let sizes = split(&workload);
    assert_eq!(sizes, [(4096, 60), (1_048_576, 40)]);
    assert_eq!(
        byte_rate(&sizes, 2) + 1,
        4916 + 838_861,
        "the two rates, each rounded up, stand one byte above the split's byte rate"
    );
}

#[test]
fn the_write_rate_line_reads_io_bytes_over_runtime_and_clamps_its_upper_bound() {
    let below = nth(OUTPUT, "\"bw_max\" : 655360", 0, "\"bw_max\" : 640000");
    let verdict = judge(&made(), below.as_bytes()).expect("judged");
    let text = verdict.text();
    let rate = text
        .lines()
        .find(|line| line.contains("raw-write-rate"))
        .expect("the write rate");
    assert_eq!(
        rate,
        r#"MEASURE {"target": "made.raw-write-rate", "value": 657847880, "low": 648758272, "high": 657847880}"#
    );
}

#[test]
fn classes_that_round_to_one_block_share_one_split_entry() {
    assert_eq!(split(&weights("8192, 8076", "1, 1")), [(8192, 100)]);
    assert_eq!(
        split(&weights("8076, 16384, 8192", "1, 2, 1")),
        [(8192, 50), (16384, 50)]
    );
    let lost = unfit(&weights("4096, 4000, 1048576", "1, 1, 1000"));
    assert!(
        lost.contains("class 0+1 of weight 2 and 4096 bytes"),
        "{lost}"
    );
}

#[test]
fn the_reserved_name_dash_is_no_device() {
    let text = OUTPUT.replacen("\"filename\" : \"/dev/made\"", "\"filename\" : \"-\"", 1);
    assert_eq!(refused(&text), Refusal::Device);
}

#[test]
fn a_rare_class_merged_into_its_block_and_a_colliding_split_rate_follow_the_group() {
    let merged = weights("2048, 4096", "1, 300");
    assert_eq!(split(&merged), [(4096, 100)]);
    assert_eq!(fit(&merged), Ok(()));
    let colliding = weights("8076, 8192, 16384", "1, 1, 2");
    assert_eq!(split(&colliding), [(8192, 50), (16384, 50)]);
    let rates = ["read", "read-16384"].map(|name| option_of(&colliding, name, "rate"));
    let halves = ["12288", "24576"].map(|rate| Some(rate.to_owned()));
    assert_eq!(rates, halves, "1.5 requests a second of each size");
    assert_eq!(byte_rate(&[(8192, 50), (16384, 50)], 3), 12_288 + 24_576);
    let sizes: Vec<String> = (1..=64).map(|n| (4000 + n).to_string()).collect();
    let ones = vec!["1"; 64].join(", ");
    let one_block = weights(&sizes.join(", "), &ones);
    assert_eq!(split(&one_block), [(4096, 100)]);
}

#[test]
fn an_output_without_allow_file_create_or_create_on_open_is_refused() {
    let dropped = nth(OUTPUT, "        \"allow_file_create\" : \"0\",\n", 1, "");
    assert_eq!(
        refused(&dropped),
        Refusal::Options("read".to_owned(), Unlike::default())
    );
    let laid_out = nth(OUTPUT, "        \"create_on_open\" : \"1\",\n", 3, "");
    assert_eq!(
        refused(&laid_out),
        Refusal::Options("write".to_owned(), Unlike::default())
    );
}

#[test]
fn falling_percentiles_within_one_microsecond_are_refused() {
    let first = OUTPUT.find("\"jobname\" : \"read\"").expect("the read job");
    let p50 = OUTPUT[first..].find("\"50.000000\" : ").expect("p50") + first + 14;
    let p50_end = p50 + OUTPUT[p50..].find(',').expect("a comma");
    let p90 = OUTPUT[first..].find("\"90.000000\" : ").expect("p90") + first + 14;
    let p90_end = p90 + OUTPUT[p90..].find(',').expect("a comma");
    let text = format!(
        "{}2000999{}2000500{}",
        &OUTPUT[..p50],
        &OUTPUT[p50_end..p90],
        &OUTPUT[p90_end..]
    );
    assert_eq!(refused(&text), Refusal::Order("read".to_owned()));
    assert!(
        OUTPUT[p90_end..].starts_with(",\n            \"99.000000\" : 2146304\n"),
        "the 99th percentile stands above the two edited values"
    );
    let tail = nth(
        OUTPUT,
        "\"99.000000\" : 2146304",
        0,
        "\"99.000000\" : 2146303",
    );
    assert_eq!(
        refused(&tail),
        Refusal::Order("read".to_owned()),
        "the 99th percentile one nanosecond below the 90th"
    );
    let above = format!("{}2146305{}", &OUTPUT[..p90], &OUTPUT[p90_end..]);
    assert_ne!(above, OUTPUT);
    assert_eq!(
        refused(&above),
        Refusal::Order("read".to_owned()),
        "the 90th percentile one nanosecond above the 99th"
    );
}

#[test]
fn each_rate_job_alone_is_refused_for_a_short_runtime_and_for_no_bytes() {
    for (job, side, requests) in [
        ("read-rate", "read", 1001u128),
        ("write-rate", "write", 628),
    ] {
        let short = whole(OUTPUT, job, "job_runtime", 998);
        assert_eq!(refused(&short), Refusal::Short(job.to_owned()), "{job}");
        let empty = moved(OUTPUT, job, side, 0, 0);
        assert_eq!(refused(&empty), Refusal::NoBytes(job.to_owned()), "{job}");
        let unread = member(OUTPUT, job, side, "io_bytes", 0);
        assert_eq!(
            refused(&unread),
            Refusal::Counts(job.to_owned(), 0, requests),
            "{job}"
        );
    }
}

#[test]
fn a_split_whose_tail_can_force_over_1_in_100_of_a_pass_is_refused_by_both_words() {
    let skewed = weights("4096, 1048576", "1, 99");
    assert_eq!(
        unfit(&skewed),
        "sizes: a pass over the span of 1073741824 bytes can write 255 of its at least 1024 writes in sizes its end forces, more than 1 in 100"
    );
    assert_eq!(
        fit(&sized(1_638_375, "4096, 268435456", "1, 1")),
        Ok(()),
        "65535 * 100 * 2^28 bytes equal the span"
    );
    let under = unfit(&sized(1_638_374, "4096, 268435456", "1, 1"));
    assert!(
        under.contains("can write 65535 of its at least 6553496 writes"),
        "{under}"
    );
    assert_eq!(fit(&sized(12, "8192, 1028096", "99, 1")), Ok(()));
    let fractional = unfit(&sized(11, "8192, 1028096", "99, 1"));
    assert!(
        fractional.contains("can write 125 of its at least 11488 writes"),
        "{fractional}"
    );
    assert_eq!(fit(&weights("8192, 12288", "1, 1")), Ok(()));
    let trial = weights("8192, 15743, 241011, 8076", "1, 1, 1, 1");
    assert_eq!(fit(&trial), Ok(()));
    assert_eq!(fit(&made()), Ok(()));
}
fn listed(job: &super::Job) -> String {
    let options = job.options().iter();
    let options: Vec<String> = options
        .map(|(key, value)| format!("        \"{key}\" : \"{value}\""))
        .collect();
    options.join(",\n")
}

fn output_of(workload: &Workload) -> String {
    let span = (u128::from(workload.volume_gib()) << 30).to_string();
    let mut text = OUTPUT.to_owned();
    for (from, to) in [
        (
            "\"size\" : \"1073741824\"",
            format!("\"size\" : \"{span}\""),
        ),
        (
            "\"io_bytes\" : 1073741824",
            format!("\"io_bytes\" : {span}"),
        ),
    ] {
        assert_eq!(text.matches(from).count(), 1, "{from} stands once");
        text = text.replacen(from, &to, 1);
    }
    let jobs = admitted(workload);
    for section in super::entries(&jobs) {
        let (first, last) = (&section[0], &section[section.len() - 1]);
        text.replace_range(options_at(&text, first.name()), &listed(last));
        let stamp = first.options().iter().find(|pair| pair.0 == "description");
        let stamp = &stamp.expect("a job holds its description").1;
        text.replace_range(desc_at(&text, first.name()), stamp);
        let ran = run_time(&text, first.name()) * section.len() as u128;
        text = whole(&text, first.name(), "job_runtime", ran);
    }
    text
}

fn options_at(output: &str, job: &str) -> std::ops::Range<usize> {
    let at = output
        .find(&format!("\"jobname\" : \"{job}\""))
        .expect("the job stands");
    let open = "\"job options\" : {\n";
    let start = output[at..].find(open).expect("the job's options") + at + open.len();
    start..start + output[start..].find("\n      }").expect("the options end")
}

fn desc_at(output: &str, job: &str) -> std::ops::Range<usize> {
    let at = output
        .find(&format!("\"jobname\" : \"{job}\""))
        .expect("the job stands");
    let open = "\n      \"desc\" : \"";
    let start = output[at..].find(open).expect("the job's desc") + at + open.len();
    start..start + output[start..].find('"').expect("the desc ends")
}

fn run_time(output: &str, job: &str) -> u128 {
    let ran = &output[top(output, job, "job_runtime")];
    ran.parse().expect("a run time")
}

#[test]
fn a_rated_section_may_pass_its_rate_by_two_blocks_of_each_size_or_one_request_and_no_more() {
    let workload = workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            "\"large_object_bytes\": 8192",
        ),
        ("[4096, 1048576]", "[4096, 8192]"),
        ("[0, 1]", "[1, 1]"),
        ("\"requests_per_second\": 3", "\"requests_per_second\": 1"),
        ("\"steady_s\": 2", "\"steady_s\": 1"),
    ]);
    assert_eq!(output_of(&made()), OUTPUT);
    let rates = ["read", "read-8192"].map(|name| option_of(&workload, name, "rate"));
    let halves = ["2048", "4096"].map(|rate| Some(rate.to_owned()));
    assert_eq!(rates, halves, "half a request a second of each size");
    let large = option_of(&workload, "read-large", "rate_iops");
    assert_eq!(large.as_deref(), Some("1"));
    let mut paced = output_of(&workload);
    for (job, side, jobs) in [
        ("read", "read", 2),
        ("read-large", "read", 1),
        ("write", "write", 2),
    ] {
        paced = whole(&paced, job, "job_runtime", jobs * 1000);
        paced = member(&paced, job, side, "runtime", 1001);
    }
    let paced = moved(&paced, "read-large", "read", 2, 16_384);
    let paced = moved(&paced, "write", "write", 2, 12_288);
    let paced = moved(&paced, "read-rate", "read", 1001, 1001 * 8192);
    let paced = moved(&paced, "write-rate", "write", 628, 628 * 8192);
    let judged = |requests: u128, bytes: u128| {
        let output = moved(&paced, "read", "read", requests, bytes);
        judge(&workload, output.as_bytes())
    };
    assert!(judged(2, 12_288).is_ok(), "two requests of 12,288 bytes");
    let both = judged(4, 28_672);
    assert!(
        both.is_ok(),
        "6,144 bytes a second for 1,001 ms and two blocks of each size hold 30,787: {both:?}"
    );
    assert_eq!(
        judged(4, 32_768),
        Err(Refusal::OverRate(
            "read".to_owned(),
            32_768,
            1001,
            30_787,
            "bytes"
        ))
    );
    let five = judged(5, 28_672);
    assert!(
        five.is_ok(),
        "two requests of slack for each size: {five:?}"
    );
    assert_eq!(
        judged(6, 28_672),
        Err(Refusal::OverRequests("read".to_owned(), 6, 1001, 5))
    );
    let two = moved(&paced, "read", "read", 2, 12_288);
    let three = moved(&two, "read-large", "read", 3, 24_576);
    assert_eq!(
        judge(&workload, three.as_bytes()),
        Err(Refusal::OverRate(
            "read-large".to_owned(),
            3,
            1000,
            2,
            "requests"
        ))
    );
    assert_eq!(
        Refusal::OverRate("read-large".to_owned(), 4, 2001, 3, "requests").to_string(),
        "job read-large: 4 requests in 2001 ms are above 3, its rate plus 1 percent and its slack",
        "a rate of 1 a second, where 4 requests in 2001 ms floor to 1 a second"
    );
    assert_eq!(super::most(1, 1, 2001), Some(3));
}

#[test]
fn each_rated_section_is_judged_at_its_bound_and_refused_one_unit_above_it() {
    let workload = workload_with(&[("\"steady_s\": 2", "\"steady_s\": 100")]);
    let cases = [
        ("read", "read", 304u128, MIB),
        ("read-large", "read", 304, 1),
        ("write", "write", 102, MIB),
    ];
    let mut long = output_of(&workload);
    for (job, side, bound, _) in cases {
        long = whole(&long, job, "job_runtime", 100_000);
        long = member(&long, job, side, "runtime", 100_001);
        long = moved(&long, job, side, bound, bound * MIB);
    }
    assert!(judge(&workload, long.as_bytes()).is_ok());
    for (job, side, bound, each) in cases {
        let at = moved(&long, job, side, bound, bound * MIB);
        let judged = judge(&workload, at.as_bytes());
        assert!(judged.is_ok(), "{job} at {bound} requests: {judged:?}");
        let past = moved(&long, job, side, bound + 1, (bound + 1) * MIB);
        match judge(&workload, past.as_bytes()) {
            Err(Refusal::OverRate(name, count, window, limit, _)) => {
                assert_eq!(
                    (name.as_str(), count, window),
                    (job, (bound + 1) * each, 100_000)
                );
                assert!(bound * each <= limit && limit < count, "{job}: {limit}");
            }
            other => panic!("{job} at {bound} requests and one: {other:?}"),
        }
    }
}

#[test]
fn a_rate_bound_past_u128_is_above_every_count() {
    let above = |count: u128, slack: u128, rate: u128, runtime: u128| {
        super::most(slack, rate, runtime).is_some_and(|most| count > most)
    };
    let most = u128::from(u64::MAX);
    assert!(!above(most, 0, u128::MAX / 100, most));
    assert!(!above(most, u128::MAX / 1000, 1, 1));
    assert!(above(most, 0, 1, 1000));
    assert!(above(u128::MAX / 1000, 0, 1, 1000));
    let scaled = u128::MAX / 202;
    assert!(scaled.checked_mul(101).is_some() && scaled.checked_mul(303).is_none());
    assert!(!above(most, 0, scaled, 3), "the product with the runtime");
    assert!(
        !above(1, 0, 1 << 100, 1 << 28),
        "a product of 101 * 2^128, which wraps to 0"
    );
    let whole = u128::MAX / 101;
    assert!((whole * 101).checked_add(100_000).is_none());
    assert!(!above(most, 1, whole, 1), "the sum with the slack");
    assert!(above(u128::MAX / 1000, 0, whole - 1, 1));
}

fn stamped(workload: &Workload, output: &str) -> String {
    output.replace(made().sha256(), workload.sha256())
}

#[test]
fn an_output_of_another_workload_files_job_file_is_refused() {
    let digest = "9999999999999999999999999999999999999999999999999999999999999999";
    let cases = [
        (
            "\"kind\": \"made\"",
            "\"kind\": \"other\"".to_owned(),
            "other",
        ),
        ("\"seeds\": [6, 5]", "\"seeds\": [6, 4]".to_owned(), "made"),
        (digest, digest.replacen('9', "8", 1), "made"),
        (
            "\"restart_span_s\": 3",
            "\"restart_span_s\": 4".to_owned(),
            "made",
        ),
    ];
    for (from, to, kind) in cases {
        let other = workload_with(&[(from, &to)]);
        assert_eq!(admitted(&other).len(), admitted(&made()).len());
        assert_eq!(
            judge(&other, OUTPUT.as_bytes()),
            Err(Refusal::Options("prefill".to_owned(), Unlike::default())),
            "{to}"
        );
        let own = stamped(&other, OUTPUT);
        let verdict = judge(&other, own.as_bytes()).expect("its own output is judged");
        let prefix = format!("MEASURE {{\"target\": \"{kind}.raw-");
        assert_eq!(verdict.text().matches(&prefix).count(), 7, "{to}");
    }
}

#[test]
fn each_job_of_an_output_holds_the_workload_files_digest() {
    let made = made();
    let member = format!(
        "        \"description\" : \"workload_sha256={}\",\n",
        made.sha256()
    );
    assert_eq!(OUTPUT.matches(&member).count(), 6);
    let other = member.replacen("workload_sha256=3", "workload_sha256=4", 1);
    assert_ne!(other, member);
    for (at, job) in admitted(&made).iter().enumerate() {
        let name = job.name();
        let absent = nth(OUTPUT, &member, at, "");
        assert_eq!(
            refused(&absent),
            Refusal::Options(name.to_owned(), Unlike::default()),
            "{name}"
        );
        let changed = nth(OUTPUT, &member, at, &other);
        assert_eq!(
            refused(&changed),
            Refusal::Options(name.to_owned(), Unlike::default()),
            "{name}"
        );
        let desc = desc_at(OUTPUT, name);
        let mut restamped = OUTPUT.to_owned();
        restamped.replace_range(desc.start..desc.start, "0");
        assert_eq!(
            refused(&restamped),
            Refusal::Options(name.to_owned(), Unlike::default()),
            "{name}: a desc of another text"
        );
        let mut longer = OUTPUT.to_owned();
        longer.replace_range(desc.end..desc.end, "0");
        assert_eq!(
            refused(&longer),
            Refusal::Options(name.to_owned(), Unlike::default()),
            "{name}: a desc that begins with the description"
        );
        for (other, digest) in redigested(OUTPUT, desc.clone()) {
            assert_eq!(
                refused(&other),
                Refusal::Options(name.to_owned(), Unlike::default()),
                "{name}: another digit in the {digest} digest of its desc"
            );
        }
        let mut cased = OUTPUT.to_owned();
        let (label, digest) = OUTPUT[desc.clone()].split_once('=').expect("a label");
        let upper = format!("{label}={}", digest.to_ascii_uppercase());
        assert_ne!(upper, OUTPUT[desc.clone()]);
        cased.replace_range(desc.clone(), &upper);
        assert_eq!(
            refused(&cased),
            Refusal::Options(name.to_owned(), Unlike::default()),
            "{name}: the digest of its desc in capital letters"
        );
        let mut shorter = OUTPUT.to_owned();
        shorter.replace_range(desc.end - 1..desc.end, "");
        assert_eq!(
            refused(&shorter),
            Refusal::Options(name.to_owned(), Unlike::default()),
            "{name}: a desc one digit short of the description"
        );
        let mut empty = OUTPUT.to_owned();
        empty.replace_range(desc.clone(), "");
        assert_eq!(
            refused(&empty),
            Refusal::Options(name.to_owned(), Unlike::default()),
            "{name}: an empty desc"
        );
        let opening = ",\n      \"desc\" : \"";
        let mut bare = OUTPUT.to_owned();
        bare.replace_range(desc.start - opening.len()..desc.end + 1, "");
        assert_eq!(
            refused(&bare),
            Refusal::Options(name.to_owned(), Unlike::default()),
            "{name}: no desc"
        );
    }
}

#[test]
fn every_section_of_the_job_file_holds_the_workload_files_digest_behind_stonewall() {
    let made = made();
    let text = job_file(&made).expect("the made workload fits");
    let line = format!(
        "]\nstonewall=1\ndescription=workload_sha256={}\ndirect=1\n",
        made.sha256()
    );
    assert_eq!(text.matches(&line).count(), 6);
    assert_eq!(text.matches("description=").count(), 6);
    let other = workload_with(&[("\"kind\": \"made\"", "\"kind\": \"other\"")]);
    let renamed = job_file(&other).expect("the renamed workload fits");
    assert_ne!(renamed, text);
    assert_eq!(renamed.replace(other.sha256(), made.sha256()), text);
}

fn sized(volume_gib: u64, sizes: &str, shares: &str) -> Workload {
    let metadata = vec!["0"; sizes.split(',').count()].join(", ");
    let large = sizes.rsplit(", ").next().expect("a size");
    workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            &format!("\"large_object_bytes\": {large}"),
        ),
        ("[4096, 1048576]", &format!("[{sizes}]")),
        ("[64, 256]", &format!("[{metadata}]")),
        ("[0, 1]", &format!("[{shares}]")),
        (
            "\"volume_gib\": 1",
            &format!("\"volume_gib\": {volume_gib}"),
        ),
    ])
}

#[test]
fn a_span_beyond_fios_range_or_a_block_beyond_one_transfer_is_refused_by_both_words() {
    assert_eq!(fit(&sized(8_589_934_591, "4096, 1048576", "0, 1")), Ok(()));
    let span = unfit(&sized(8_589_934_592, "4096, 1048576", "0, 1"));
    assert_eq!(
        span,
        "sizes: the span of 9223372036854775808 bytes is above 9223372036854775807, the largest size fio reads"
    );
    assert_eq!(fit(&sized(1 << 27, "4096, 2147418112", "1, 1")), Ok(()));
    let block = unfit(&sized(1 << 27, "4096, 2147422208", "1, 1"));
    assert_eq!(
        block,
        "sizes: a block of 2147422208 bytes is above the block limit of 2147418112 bytes"
    );
    let large = unfit(&sized(1 << 27, "4096, 8192, 2147422208", "1, 1, 0"));
    assert_eq!(large, block);
}

#[test]
fn a_side_that_reports_a_short_transfer_is_refused_in_every_job() {
    let names = [
        "prefill",
        "read",
        "read-large",
        "write",
        "read-rate",
        "write-rate",
    ];
    for job in names {
        for side in ["read", "write", "trim"] {
            let short = member(OUTPUT, job, side, "short_ios", 1);
            assert_ne!(short, OUTPUT);
            let named = Refusal::Partial(job.to_owned(), side, "short_ios");
            assert_eq!(refused(&short), named, "{job} {side}");
        }
    }
}

#[test]
fn a_timed_side_whose_bytes_do_not_fit_its_requests_is_refused() {
    for (job, side, requests, bytes) in [
        ("read", "read", 6u128, 6_291_456u128),
        ("read-large", "read", 6, 6_291_456),
        ("write", "write", 2, 2_097_152),
        ("read-rate", "read", 1001, 1_049_624_576),
        ("write-rate", "write", 628, 658_505_728),
    ] {
        assert_eq!(moved(OUTPUT, job, side, requests, bytes), OUTPUT, "{job}");
        for other in [0, bytes - 1, bytes + 1] {
            let output = member(OUTPUT, job, side, "io_bytes", other);
            let refusal = Refusal::Counts(job.to_owned(), other, requests);
            assert_eq!(refused(&output), refusal, "{job} with {other} bytes");
        }
    }
    let workload = flushed_mixed();
    assert_eq!(moved(FLUSHED, "read", "read", 6, 61_440), FLUSHED);
    for bytes in [6 * 8192, 6 * 12_288] {
        let output = member(FLUSHED, "read", "read", "io_bytes", bytes);
        let judged = judge(&workload, output.as_bytes());
        assert!(judged.is_ok(), "six requests of {bytes} bytes: {judged:?}");
    }
    for bytes in [6 * 8192 - 1, 6 * 12_288 + 1] {
        let output = member(FLUSHED, "read", "read", "io_bytes", bytes);
        assert_eq!(
            judge(&workload, output.as_bytes()),
            Err(Refusal::Counts("read".to_owned(), bytes, 6))
        );
    }
    assert_eq!(
        moved(FLUSHED, "read-rate", "read", 2701, 27_652_096),
        FLUSHED
    );
    let unblocked = member(FLUSHED, "read-rate", "read", "io_bytes", 27_652_096 + 4095);
    assert_eq!(
        judge(&workload, unblocked.as_bytes()),
        Err(Refusal::Counts("read-rate".to_owned(), 27_656_191, 2701)),
        "a total that is no multiple of 4,096 bytes"
    );
    let blocked = member(FLUSHED, "read-rate", "read", "io_bytes", 27_652_096 + 4096);
    assert!(judge(&workload, blocked.as_bytes()).is_ok());
    let unwritten = member(FLUSHED, "write", "write", "total_ios", 0);
    assert_eq!(
        judge(&workload, unwritten.as_bytes()),
        Err(Refusal::Counts("write".to_owned(), 20_480, 0))
    );
    assert_eq!(
        Refusal::Counts("read".to_owned(), 5, 6).to_string(),
        "job read: 5 bytes do not fit 6 requests of its block sizes"
    );
}

fn flushed_mixed() -> Workload {
    workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            "\"large_object_bytes\": 12288",
        ),
        ("[4096, 1048576]", "[8192, 12288]"),
        ("[0, 1]", "[1, 1]"),
        ("\"raw_flush\": false", "\"raw_flush\": true"),
    ])
}

#[test]
fn a_flushed_fio_run_of_a_mixed_split_is_judged_behind_its_two_notices() {
    let workload = flushed_mixed();
    let json = FLUSHED
        .strip_prefix(NOTICE.repeat(2).as_str())
        .expect("two notices stand ahead of the JSON");
    assert!(json.starts_with("{\n  \"fio version\" : \"fio-3.32\","));
    let verdict = judge(&workload, FLUSHED.as_bytes()).expect("the run is judged");
    assert_eq!(
        verdict.text(),
        include_str!("../../tests/measure/raw-measures-flush-mixed.txt")
    );
    for (job, side, ran, requests, bytes) in [
        ("read", "read", 4001u128, 6u128, 61_440u128),
        ("write", "write", 4000, 2, 20_480),
    ] {
        assert_eq!(moved(FLUSHED, job, side, requests, bytes), FLUSHED);
        assert_eq!(run_time(FLUSHED, job), ran, "{job}: the sum of two jobs");
        let options = &json[options_at(json, job)];
        assert!(options.contains("\"group_reporting\" : \"1\""), "{job}");
        assert!(
            options.contains("\"bs\" : \"12288\""),
            "{job}: the last job's"
        );
        assert!(!options.contains("stonewall"), "{job}: the last job's");
    }
}

#[test]
fn a_recorded_fio_run_of_three_sizes_is_judged_with_each_rated_section_as_one_entry() {
    let workload = workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            "\"large_object_bytes\": 241664",
        ),
        ("[4096, 1048576]", "[8192, 16384, 241664]"),
        ("[64, 256]", "[64, 64, 256]"),
        ("[0, 1]", "[2, 1, 1]"),
        ("\"requests_per_second\": 3", "\"requests_per_second\": 40"),
        ("\"steady_s\": 2", "\"steady_s\": 5"),
    ]);
    assert_eq!(split(&workload), [(8192, 50), (16_384, 25), (241_664, 25)]);
    assert_eq!(admitted(&workload).len(), 10, "three jobs a rated section");
    let verdict = judge(&workload, THREE.as_bytes()).expect("the run is judged");
    assert_eq!(
        verdict.text(),
        include_str!("../../tests/measure/raw-measures-three-sizes.txt")
    );
    let json = THREE
        .strip_prefix(NOTICE.repeat(2).as_str())
        .expect("two notices stand ahead of the JSON");
    assert_eq!(json.matches("\"jobname\" : ").count(), 6, "six entries");
    let writes = (51u128, 3_559_424u128);
    for (job, side, requests, bytes, ran) in [
        ("read", "read", 200u128, 13_721_600u128, 15_001u128),
        ("write", "write", writes.0, writes.1, 15_005),
    ] {
        assert_eq!(moved(THREE, job, side, requests, bytes), THREE, "{job}");
        assert_eq!(run_time(THREE, job), ran, "{job}: the sum of three jobs");
        let options = &json[options_at(json, job)];
        assert!(
            options.contains("\"bs\" : \"241664\""),
            "{job}: the third job's"
        );
        assert!(options.contains("\"group_reporting\" : \"1\""), "{job}");
        assert!(!options.contains("stonewall"), "{job}: the third job's");
        let stamp = format!("workload_sha256={}", workload.sha256());
        assert_eq!(&json[desc_at(json, job)], stamp, "{job}");
    }
    let sizes = split(&workload);
    let (requests, bytes) = writes;
    let total = |counts: [u128; 3]| -> u128 {
        let issued = sizes.iter().zip(counts);
        issued.map(|(share, count)| share.0 * count).sum()
    };
    let mut choices = Vec::new();
    for first in 0..=requests {
        for second in 0..=requests - first {
            let counts = [first, second, requests - first - second];
            if total(counts) == bytes {
                choices.push(counts);
            }
        }
    }
    assert_eq!(
        choices,
        [[25, 13, 13]],
        "the one choice of 51 writes that gives the recorded bytes: each write job issued its \
         first request at its start, 25, 13 and 13 where 25, 12.5 and 12.5 are asked"
    );
}

#[test]
fn a_recorded_entry_of_two_jobs_is_held_to_its_first_name_its_stamp_and_its_last_options() {
    let workload = flushed_mixed();
    let jobs = admitted(&workload);
    let replaced = |at: std::ops::Range<usize>, to: &str| {
        let mut output = FLUSHED.to_owned();
        output.replace_range(at, to);
        judge(&workload, output.as_bytes()).map(|verdict| verdict.lines().len())
    };
    for (section, entry) in [("read", 1usize), ("write", 3)] {
        let refused = Err(Refusal::Options(section.to_owned(), Unlike::default()));
        let last = format!("{section}-12288");
        let (first, last) = (
            jobs.iter().find(|job| job.name() == section),
            jobs.iter().find(|job| job.name() == last),
        );
        let (first, last) = (first.expect("a first job"), last.expect("a last job"));
        let options = options_at(FLUSHED, section);
        assert_eq!(&FLUSHED[options.clone()], listed(last), "{section}");
        assert_eq!(
            replaced(options.clone(), &listed(first)),
            refused,
            "{section}: the options of its first job"
        );
        let reported = &FLUSHED[options.clone()];
        let rate = last.options().iter().find(|pair| pair.0 == "rate");
        let rate = format!("\"rate\" : \"{}\"", rate.expect("a rate").1);
        assert_eq!(reported.matches(&rate).count(), 1);
        let changed = reported.replace(&rate, "\"rate\" : \"1\"");
        assert_eq!(replaced(options.clone(), &changed), refused, "{section}");
        let group = "        \"group_reporting\" : \"1\",\n";
        assert_eq!(reported.matches(group).count(), 1);
        let dropped = reported.replace(group, "");
        assert_eq!(replaced(options.clone(), &dropped), refused, "{section}");
        let desc = desc_at(FLUSHED, section);
        let stamp = &FLUSHED[desc.clone()];
        assert_eq!(stamp, format!("workload_sha256={}", workload.sha256()));
        let other = stamp.replace("workload_sha256=", "workload_sha256=0");
        assert_eq!(replaced(desc.clone(), &other), refused, "{section}");
        assert_eq!(replaced(desc.end..desc.end, "0"), refused, "{section}");
        for (other, _) in redigested(FLUSHED, desc.clone()) {
            let judged = judge(&workload, other.as_bytes()).map(|verdict| verdict.lines().len());
            assert_eq!(judged, refused, "{section}: another digit in its desc");
        }
        let quoted = desc.start - 1..desc.end + 1;
        assert_eq!(replaced(quoted.clone(), "5"), refused, "{section}");
        let member = ",\n      \"desc\" : ";
        let absent = quoted.start - member.len()..quoted.end;
        assert_eq!(&FLUSHED[absent.start..quoted.start], member);
        assert_eq!(replaced(absent, ""), refused, "{section}: no desc");
        let name = format!("\"jobname\" : \"{section}\"");
        let named = FLUSHED.find(&name).expect("the entry's name");
        let renamed = format!("\"jobname\" : \"{section}-12288\"");
        assert_eq!(
            replaced(named..named + name.len(), &renamed),
            Err(Refusal::Name(entry)),
            "{section}: the name of its last job"
        );
    }
    let start = FLUSHED
        .find("    {\n      \"jobname\" : \"write-rate\"")
        .expect("the last entry");
    let end = FLUSHED.rfind("\n  ],").expect("the end of the jobs");
    let kept = FLUSHED[..start].trim_end().trim_end_matches(',').len();
    assert_eq!(jobs.len(), 8, "the job file holds eight jobs");
    assert_eq!(replaced(kept..end, ""), Err(Refusal::Jobs(5, 6)));
    assert_eq!(
        Refusal::Jobs(5, 6).to_string(),
        "jobs: 5 entries where fio reports 6 for the job file"
    );
}

#[test]
fn a_write_rate_job_in_its_first_pass_holds_its_syncs_to_its_writes_or_one_fewer() {
    let workload = flushed_mixed();
    let (job, writes, syncs) = ("write-rate", 949u128, 948u128);
    let stands = synced(FLUSHED, job, syncs);
    assert_eq!(stands, FLUSHED, "the run's count");
    let stands = member(FLUSHED, job, "write", "total_ios", writes);
    assert_eq!(stands, FLUSHED, "the run's writes");
    for held in [writes, writes - 1] {
        let output = synced(FLUSHED, job, held);
        let judged = judge(&workload, output.as_bytes());
        assert!(judged.is_ok(), "{held} syncs: {judged:?}");
    }
    for other in [writes - 2, writes + 1] {
        let output = synced(FLUSHED, job, other);
        assert_eq!(
            judge(&workload, output.as_bytes()),
            Err(Refusal::Sync(job.to_owned())),
            "{other} syncs"
        );
    }
}

#[test]
fn a_job_that_holds_an_option_of_fio_s_rate_check_takes_sync_dsync_and_one_with_none_takes_fsync() {
    let dsync = vec![("sync", "dsync".to_owned())];
    // This list stands apart from `RATES`, so a key dropped from the constant fails here.
    for key in ["rate", "rate_iops", "rate_min", "ratemin", "rate_iops_min"] {
        for value in ["0", "1", "1k", ",500k"] {
            let options = [("rw", "write".to_owned()), (key, value.to_owned())];
            assert_eq!(flushed(&options), dsync, "{key}={value}");
        }
    }
    let unrated = [("rw", "write".to_owned()), ("iodepth", "1".to_owned())];
    let fsync = vec![("fsync", "1".to_owned()), ("end_fsync", "1".to_owned())];
    assert_eq!(flushed(&unrated), fsync);
}

#[test]
fn a_flushed_output_whose_rated_write_lacks_sync_dsync_or_holds_another_value_is_refused() {
    let workload = flushed_mixed();
    let option = ",\n        \"sync\" : \"dsync\"";
    assert_eq!(
        FLUSHED.matches(option).count(),
        1,
        "the options of the rated write section's last job"
    );
    assert!(judge(&workload, FLUSHED.as_bytes()).is_ok());
    for replacement in ["", ",\n        \"sync\" : \"none\""] {
        let output = FLUSHED.replacen(option, replacement, 1);
        assert_eq!(
            judge(&workload, output.as_bytes()),
            Err(Refusal::Options("write".to_owned(), Unlike::default())),
            "{replacement:?}"
        );
    }
}

#[test]
fn a_sync_in_the_rated_write_job_of_a_flushed_workload_is_refused() {
    let workload = flushed_mixed();
    for job in ["write", "write-12288"] {
        let sync = option_of(&workload, job, "sync");
        assert_eq!(sync.as_deref(), Some("dsync"), "{job}");
    }
    assert_eq!(member(FLUSHED, "write", "write", "total_ios", 2), FLUSHED);
    assert_eq!(synced(FLUSHED, "write", 0), FLUSHED, "the run's count");
    let four = moved(FLUSHED, "write", "write", 4, 40_960);
    let judged = judge(&workload, four.as_bytes());
    assert!(judged.is_ok(), "four writes in two jobs: {judged:?}");
    for (output, writes) in [(FLUSHED, 2u128), (four.as_str(), 4)] {
        for syncs in 1..=writes + 1 {
            let output = synced(output, "write", syncs);
            assert_eq!(
                judge(&workload, output.as_bytes()),
                Err(Refusal::Idle("write".to_owned())),
                "{syncs} syncs of {writes} writes in two jobs"
            );
        }
    }
    let counted = member(FLUSHED, "write", "sync", "total_ios", 1);
    assert_eq!(
        judge(&workload, counted.as_bytes()),
        Err(Refusal::Idle("write".to_owned())),
        "a sync with no latency sample"
    );
    assert_eq!(sampled(FLUSHED, "write", "sync", 0), FLUSHED);
    let sample = sampled(FLUSHED, "write", "sync", 1);
    assert_eq!(
        judge(&workload, sample.as_bytes()),
        Err(Refusal::Idle("write".to_owned())),
        "a sync latency sample with no sync"
    );
}

#[test]
fn the_random_generators_notices_ahead_of_the_json_are_refused_as_unreadable() {
    let notices = "fio: file /dev/made exceeds 32-bit tausworthe random generator.\n\
                   fio: Switching to tausworthe64. Use the random_generator= option to get rid of this warning.\n";
    let noted = format!("{notices}{OUTPUT}");
    assert!(matches!(refused(&noted), Refusal::Unreadable(_)));
}

#[test]
fn a_random_section_of_more_than_u32_max_least_blocks_names_the_64_bit_generator() {
    let generator = |workload: &Workload, name: &str| option_of(workload, name, "random_generator");
    let sections = [
        "prefill",
        "read",
        "read-large",
        "write",
        "read-rate",
        "write-rate",
    ];
    let at = sized(4_294_967_295, "4096, 1073741824", "0, 1");
    assert_eq!(fit(&at), Ok(()), "2^32 - 1 blocks of 1 GiB");
    for name in sections {
        assert_eq!(generator(&at, name), None, "{name} at 2^32 - 1 blocks");
    }
    let past = sized(4_294_967_296, "4096, 1073741824", "0, 1");
    assert_eq!(fit(&past), Ok(()), "2^32 blocks of 1 GiB");
    for name in sections {
        let random = ["read", "read-large", "read-rate"].contains(&name);
        let expected = random.then(|| "tausworthe64".to_owned());
        assert_eq!(generator(&past, name), expected, "{name} at 2^32 blocks");
    }
    let text = job_file(&past).expect("the workload fits");
    assert_eq!(
        text.matches("\nnorandommap=1\nrandom_generator=tausworthe64\n")
            .count(),
        3
    );
    let mixed = sized(16_384, "4096, 1048576", "1, 1");
    assert_eq!(fit(&mixed), Ok(()), "2^32 blocks of 4096 bytes");
    assert_eq!(generator(&mixed, "read").as_deref(), Some("tausworthe64"));
    assert_eq!(
        generator(&mixed, "read-1048576"),
        None,
        "2^24 blocks of 1 MiB in the job of that size"
    );
    assert_eq!(
        generator(&mixed, "read-rate").as_deref(),
        Some("tausworthe64")
    );
    assert_eq!(
        generator(&mixed, "read-large"),
        None,
        "2^24 blocks of 1 MiB"
    );
    let under = sized(16_383, "4096, 1048576", "1, 1");
    for name in sections {
        assert_eq!(generator(&under, name), None, "{name} under 2^32 blocks");
    }
    let output = output_of(&mixed);
    let member = "        \"random_generator\" : \"tausworthe64\",\n";
    assert_eq!(
        output.matches(member).count(),
        1,
        "the read section reports the options of its last job"
    );
    let dropped = nth(&output, member, 0, "");
    assert_eq!(
        judge(&mixed, dropped.as_bytes()),
        Err(Refusal::Options("read-rate".to_owned(), Unlike::default()))
    );
    assert!(
        !job_file(&made())
            .expect("fits")
            .contains("random_generator")
    );
}

fn restarted() -> Workload {
    workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            "\"large_object_bytes\": 491520",
        ),
        ("[4096, 1048576]", "[245760, 491520]"),
        ("[0, 1]", "[1, 1]"),
        ("\"raw_flush\": false", "\"raw_flush\": true"),
        ("\"saturation_s\": 1", "\"saturation_s\": 30"),
    ])
}

#[test]
fn a_write_rate_job_that_restarts_its_pass_counts_one_more_sync_at_each_restart() {
    let workload = restarted();
    let verdict = judge(&workload, RESTARTED.as_bytes()).expect("the run is judged");
    assert_eq!(verdict.lines().len(), 7);
    let stands = moved(RESTARTED, "write-rate", "write", 8788, 3_237_888_000);
    let stands = synced(&stands, "write-rate", 8790);
    assert_eq!(
        stands, RESTARTED,
        "the run began its pass again three times"
    );
    for (syncs, held) in [(8786, false), (8787, true), (8791, true), (8792, false)] {
        let output = synced(RESTARTED, "write-rate", syncs);
        let judged = judge(&workload, output.as_bytes());
        match held {
            true => assert!(judged.is_ok(), "{syncs} syncs: {judged:?}"),
            false => assert_eq!(
                judged,
                Err(Refusal::Sync("write-rate".to_owned())),
                "{syncs} syncs"
            ),
        }
    }
    for (writes, bytes, low, high) in [
        (3000u128, 4368 * 245_760, 2999u128, 3000u128),
        (3000, 4369 * 245_760, 2999, 3001),
        (6000, 8738 * 245_760, 5999, 6002),
    ] {
        let edge = moved(RESTARTED, "write-rate", "write", writes, bytes);
        for (syncs, held) in [
            (low - 1, false),
            (low, true),
            (high, true),
            (high + 1, false),
        ] {
            let output = synced(&edge, "write-rate", syncs);
            let judged = judge(&workload, output.as_bytes());
            match held {
                true => assert!(judged.is_ok(), "{bytes} bytes, {syncs} syncs: {judged:?}"),
                false => assert_eq!(
                    judged,
                    Err(Refusal::Sync("write-rate".to_owned())),
                    "{syncs} syncs"
                ),
            }
        }
    }
}

#[test]
fn a_flushed_split_whose_passes_end_at_the_span_gains_no_sync_at_a_restart() {
    let workload = workload_with(&[
        ("\"raw_flush\": false", "\"raw_flush\": true"),
        ("\"saturation_s\": 1", "\"saturation_s\": 9"),
    ]);
    let mut output = output_of(&workload);
    for (job, side) in [("read-rate", "read"), ("write-rate", "write")] {
        output = whole(&output, job, "job_runtime", 9002);
        output = member(&output, job, side, "runtime", 9003);
    }
    output = moved(&output, "write-rate", "write", 2414, 2414 << 20);
    for (syncs, held) in [(2412, false), (2413, true), (2414, true), (2415, false)] {
        let output = synced(&output, "write-rate", syncs);
        let judged = judge(&workload, output.as_bytes());
        match held {
            true => assert!(judged.is_ok(), "{syncs} syncs: {judged:?}"),
            false => assert_eq!(
                judged,
                Err(Refusal::Sync("write-rate".to_owned())),
                "{syncs} syncs"
            ),
        }
    }
}

#[test]
fn a_flushed_section_of_one_job_a_size_is_judged_with_no_sync_and_refused_with_any() {
    let span = 1u128 << 30;
    for (small, large) in [(503_808u128, 1_007_616u128), (524_288, 1_048_576)] {
        let workload = workload_with(&[
            (
                "\"large_object_bytes\": 1048576",
                &format!("\"large_object_bytes\": {large}"),
            ),
            ("[4096, 1048576]", &format!("[{small}, {large}]")),
            ("[0, 1]", "[1, 1]"),
            (
                "\"requests_per_second\": 3",
                "\"requests_per_second\": 3000",
            ),
            ("\"raw_flush\": false", "\"raw_flush\": true"),
        ]);
        assert_eq!(fit(&workload), Ok(()));
        let names = ["write".to_owned(), format!("write-{large}")];
        let option = |name: &String, key: &str| option_of(&workload, name, key);
        let rates = names.each_ref().map(|name| option(name, "rate"));
        let stated = [375 * small, 375 * large].map(|rate| Some(rate.to_string()));
        assert_eq!(rates, stated, "375 writes a second of each size");
        for name in &names {
            assert_eq!(option(name, "sync").as_deref(), Some("dsync"), "{name}");
            assert_eq!(option(name, "fsync"), None, "{name}");
        }
        let written = 750 * (small + large);
        assert!(
            written > span && 750 * large < span - large,
            "the section moves more than the span's bytes and each job less than a pass"
        );
        let mut output = output_of(&workload);
        for (job, side, requests, bytes) in [
            ("read", "read", 6000u128, 3000 * (small + large)),
            ("read-large", "read", 3000, 3000 * large),
            ("write", "write", 1500, written),
            ("read-rate", "read", 1001, 1001 * small),
            ("write-rate", "write", 628, 628 * small),
        ] {
            output = moved(&output, job, side, requests, bytes);
        }
        output = synced(&output, "write-rate", 628);
        let judged = judge(&workload, output.as_bytes());
        assert!(
            judged.is_ok(),
            "{small}: 1500 writes in two jobs and no sync: {judged:?}"
        );
        for syncs in [1u128, 1498, 1500, 1501] {
            let output = synced(&output, "write", syncs);
            assert_eq!(
                judge(&workload, output.as_bytes()),
                Err(Refusal::Idle("write".to_owned())),
                "{small}: {syncs} syncs of 1500 writes in two jobs"
            );
        }
    }
}

#[test]
fn a_write_job_of_one_size_that_can_move_more_than_a_pass_s_whole_blocks_is_refused_by_both_words()
{
    let rated = |sizes: (u32, u32), rate: u32| {
        workload_with(&[
            (
                "\"large_object_bytes\": 1048576",
                &format!("\"large_object_bytes\": {}", sizes.1),
            ),
            ("[4096, 1048576]", &format!("[{}, {}]", sizes.0, sizes.1)),
            ("[0, 1]", "[1, 1]"),
            (
                "\"requests_per_second\": 3",
                &format!("\"requests_per_second\": {rate}"),
            ),
        ])
    };
    let uneven = (503_808, 1_007_616);
    let span = 1u128 << 30;
    assert_eq!(span / 1_007_616, 1065, "whole blocks of a pass");
    assert_eq!(
        span % 1_007_616,
        630_784,
        "the block behind them ends past the span"
    );
    let at = rated(uneven, 4204);
    assert_eq!(fit(&at), Ok(()), "1,051 writes a second");
    let rate = option_of(&at, "write-1007616", "rate").expect("a rate");
    assert_eq!(rate, "529502208");
    assert_eq!(
        super::most(2 * 1_007_616, 529_502_208, 2001),
        Some(1_072_144_489)
    );
    for rate in [4205, 4208] {
        assert_eq!(
            fit(&rated(uneven, rate)),
            Ok(()),
            "1,052 writes a second: 1,073,162,690 bytes at the rate plus 1 percent and two \
             blocks, the 1,065 whole blocks of a pass and 51,650 bytes of the next"
        );
    }
    assert_eq!(
        unfit(&rated(uneven, 4209)),
        "sizes: writes of 1007616 bytes leave a remainder of the span of 1073741824 bytes, and \
         the write job of that size can move a block past the 1073111040 bytes of a pass's \
         whole blocks in 2001 ms",
        "1,053 writes a second: 1,074,180,891 bytes, 1,066 blocks"
    );
    let next = 1066 * 1_007_616u128;
    assert_eq!(next, 1_074_118_656, "the end of the block behind a pass");
    for (bound, crossed) in [
        (Some(1_073_111_041), false),
        (Some(next - 1), false),
        (Some(next), true),
        (Some(next + 1), true),
        (None, true),
    ] {
        assert_eq!(
            super::crosses(bound, 1_007_616, span),
            crossed,
            "a bound of {bound:?} bytes"
        );
    }
    let skewed = |rate: u32| {
        workload_with(&[
            (
                "\"large_object_bytes\": 1048576",
                "\"large_object_bytes\": 1007616",
            ),
            ("[4096, 1048576]", "[524288, 503808, 1007616]"),
            ("[64, 256]", "[64, 64, 256]"),
            ("[0, 1]", "[1, 98, 1]"),
            (
                "\"requests_per_second\": 3",
                &format!("\"requests_per_second\": {rate}"),
            ),
        ])
    };
    assert_eq!(span % 524_288, 0, "the first size divides the span");
    assert_eq!(span / 503_808, 2131, "whole blocks of a pass of the second");
    let at = skewed(4300);
    assert_eq!(fit(&at), Ok(()), "1,075 writes a second: 2,131 blocks");
    let rate = |job: &str| option_of(&at, job, "rate").expect("a rate");
    assert_eq!(
        (rate("write-503808"), rate("write-1007616")),
        ("530761728".to_owned(), "10831872".to_owned()),
        "98 and 1 percent of 1,075 writes a second: the last and largest size moves 23 of \
         its 1,065 blocks"
    );
    assert_eq!(
        unfit(&skewed(4301)),
        "sizes: writes of 503808 bytes leave a remainder of the span of 1073741824 bytes, and \
         the write job of that size can move a block past the 1073614848 bytes of a pass's \
         whole blocks in 2001 ms",
        "1,076 writes a second: 1,074,680,213 bytes, 2,133 blocks of the second of three sizes"
    );
    let first = (503_808, 1_048_576);
    assert_eq!(
        span % 1_048_576,
        0,
        "the second of two sizes divides the span"
    );
    assert_eq!(
        fit(&rated(first, 8428)),
        Ok(()),
        "2,107 writes a second: 2,131 blocks"
    );
    assert_eq!(
        unfit(&rated(first, 8429)),
        "sizes: writes of 503808 bytes leave a remainder of the span of 1073741824 bytes, and \
         the write job of that size can move a block past the 1073614848 bytes of a pass's \
         whole blocks in 2001 ms",
        "2,108 writes a second: 2,132 blocks of the first of two sizes"
    );
    assert_eq!(
        fit(&rated((524_288, 1_048_576), 1_000_000)),
        Ok(()),
        "sizes that divide the span end each pass at the span's end"
    );
    let sole = unfit(&weights("503808", "1"));
    assert_eq!(
        sole,
        "sizes: writes of 503808 bytes leave a remainder of the span of 1073741824 bytes"
    );
}

#[test]
fn a_sequential_write_section_that_draws_its_sizes_names_its_seed() {
    let seed = |workload: &Workload, name: &str| option_of(workload, name, "randseed");
    let tailed = weights("503808, 1007616", "59, 41");
    assert_eq!(fit(&tailed), Ok(()));
    assert_ne!((1u128 << 30) % 503_808, 0, "a pass ends short of the span");
    assert_eq!(seed(&tailed, "write-rate").as_deref(), Some("137"));
    for name in [
        "prefill",
        "read",
        "read-1007616",
        "read-large",
        "write",
        "write-1007616",
        "read-rate",
    ] {
        assert_eq!(seed(&tailed, name), None, "{name}");
    }
    let text = job_file(&tailed).expect("the workload fits");
    let seeded = "\nrw=write\nbssplit=503808/59:1007616/41\nrandseed=137\n";
    assert_eq!(text.matches(seeded).count(), 1);
    assert_eq!(text.matches("randseed").count(), 1);
    for name in [
        "prefill",
        "read",
        "read-large",
        "write",
        "read-rate",
        "write-rate",
    ] {
        assert_eq!(seed(&made(), name), None, "{name} of one size");
    }
    let output = output_of(&tailed);
    let member = "        \"randseed\" : \"137\",\n";
    assert_eq!(output.matches(member).count(), 1);
    let dropped = nth(&output, member, 0, "");
    assert_eq!(
        judge(&tailed, dropped.as_bytes()),
        Err(Refusal::Options("write-rate".to_owned(), Unlike::default()))
    );
}

#[test]
fn the_prefill_holds_its_requests_to_its_bytes_and_its_block() {
    assert_eq!(moved(OUTPUT, "prefill", "write", 1024, 1 << 30), OUTPUT);
    for requests in [1u128, 1023, 1025] {
        let output = moved(OUTPUT, "prefill", "write", requests, 1 << 30);
        let refusal = Refusal::Counts("prefill".to_owned(), 1 << 30, requests);
        assert_eq!(refused(&output), refusal, "{requests} requests");
    }
}

#[test]
fn a_side_the_job_does_not_drive_reports_no_request() {
    let sides = [
        ("prefill", "read"),
        ("read", "write"),
        ("read-large", "write"),
        ("write", "read"),
        ("read-rate", "write"),
        ("write-rate", "read"),
    ];
    for (job, side) in sides {
        for key in ["total_ios", "io_bytes"] {
            let output = member(OUTPUT, job, side, key, 4096);
            assert_ne!(output, OUTPUT);
            assert_eq!(
                refused(&output),
                Refusal::Idle(job.to_owned()),
                "{job} {side} {key}"
            );
        }
        for key in ["total_ios", "io_bytes"] {
            let output = member(OUTPUT, job, "trim", key, 4096);
            assert_eq!(
                refused(&output),
                Refusal::Idle(job.to_owned()),
                "{job} trim {key}"
            );
        }
        let synced = synced(OUTPUT, job, 1);
        assert_eq!(
            refused(&synced),
            Refusal::Idle(job.to_owned()),
            "{job} sync"
        );
    }
    let workload = flushed_mixed();
    let synced = synced(FLUSHED, "read", 1);
    assert_eq!(
        judge(&workload, synced.as_bytes()),
        Err(Refusal::Idle("read".to_owned())),
        "a sync in a job that holds no fsync"
    );
    assert_eq!(
        Refusal::Idle("read".to_owned()).to_string(),
        "job read: a side the job does not drive reports requests"
    );
}

#[test]
fn a_flushed_pass_that_ends_at_the_span_by_its_draws_gains_no_sync() {
    let workload = flushed_mixed();
    let wrapped = moved(FLUSHED, "write-rate", "write", 132_072, 1_081_933_824);
    for (syncs, held) in [
        (132_070, false),
        (132_071, true),
        (132_073, true),
        (132_074, false),
    ] {
        let output = synced(&wrapped, "write-rate", syncs);
        let judged = judge(&workload, output.as_bytes());
        match held {
            true => assert!(judged.is_ok(), "{syncs} syncs: {judged:?}"),
            false => assert_eq!(
                judged,
                Err(Refusal::Sync("write-rate".to_owned())),
                "{syncs} syncs"
            ),
        }
    }
}

#[test]
fn a_side_whose_runtime_is_below_its_jobs_by_over_one_percent_of_its_seconds_is_refused() {
    let inflated = member(OUTPUT, "read-rate", "read", "runtime", 1);
    assert_eq!(refused(&inflated), Refusal::Behind("read-rate".to_owned()));
    for (job, side, total, tolerance) in [
        ("read", "read", 2001u128, 20u128),
        ("read-large", "read", 2001, 20),
        ("write", "write", 2003, 20),
        ("read-rate", "read", 1002, 10),
        ("write-rate", "write", 1000, 10),
    ] {
        assert_eq!(whole(OUTPUT, job, "job_runtime", total), OUTPUT, "{job}");
        let at = member(OUTPUT, job, side, "runtime", total - tolerance);
        let judged = judge(&made(), at.as_bytes());
        assert!(judged.is_ok(), "{job} at its tolerance: {judged:?}");
        let text = judged.expect("judged").text();
        assert_eq!(text.lines().count(), 7, "{job}");
        let rate = match job {
            "read-rate" => Some(("raw-read-rate", 1_049_624_576u128)),
            "write-rate" => Some(("raw-write-rate", 658_505_728)),
            _ => None,
        };
        if let Some((measure, bytes)) = rate {
            let value = bytes * 1000 / (total - tolerance);
            let line = format!("\"target\": \"made.{measure}\", \"value\": {value},");
            assert!(text.contains(&line), "{job}: {line} in {text}");
        }
        let below = member(OUTPUT, job, side, "runtime", total - tolerance - 1);
        assert_eq!(refused(&below), Refusal::Behind(job.to_owned()), "{job}");
    }
    assert_eq!(
        Refusal::Behind("read".to_owned()).to_string(),
        "job read: job_runtime is above its runtime plus 1 percent of its seconds, counted once for each job of its entry"
    );
}

#[test]
fn a_rated_section_below_its_rate_by_more_than_one_percent_and_one_request_is_refused() {
    let workload = workload_with(&[("\"steady_s\": 2", "\"steady_s\": 100")]);
    let cases = [
        ("read", "read", "bytes", MIB, 296u128),
        ("read-large", "read", "requests", 1, 296),
        ("write", "write", "bytes", MIB, 98),
    ];
    let mut long = output_of(&workload);
    for (job, side, _, _, bound) in cases {
        long = whole(&long, job, "job_runtime", 100_000);
        long = member(&long, job, side, "runtime", 100_001);
        long = moved(&long, job, side, bound + 2, (bound + 2) * MIB);
    }
    assert!(judge(&workload, long.as_bytes()).is_ok());
    for (job, side, unit, each, bound) in cases {
        let at = moved(&long, job, side, bound, bound * MIB);
        let judged = judge(&workload, at.as_bytes());
        assert!(judged.is_ok(), "{job} at {bound} requests: {judged:?}");
        let under = moved(&long, job, side, bound - 1, (bound - 1) * MIB);
        let limit = bound * each;
        assert_eq!(
            judge(&workload, under.as_bytes()),
            Err(Refusal::UnderRate(
                job.to_owned(),
                limit - each,
                100,
                limit,
                unit
            )),
            "{job} one request below its bound"
        );
    }
    for (job, side, unit, each, bound) in cases {
        for (total, runtime) in [(100_900, 100_901), (99_999, 99_999)] {
            let late = whole(&long, job, "job_runtime", total);
            let late = member(&late, job, side, "runtime", runtime);
            let under = moved(&late, job, side, bound - 1, (bound - 1) * MIB);
            let limit = bound * each;
            assert_eq!(
                judge(&workload, under.as_bytes()),
                Err(Refusal::UnderRate(
                    job.to_owned(),
                    limit - each,
                    100,
                    limit,
                    unit
                )),
                "{job} below its bound in {total} ms: the seconds are the section's, not fio's"
            );
        }
    }
    for (job, side) in [("read", "read"), ("read-large", "read")] {
        let slow = moved(OUTPUT, job, side, 4, 4 * MIB);
        assert!(
            matches!(refused(&slow), Refusal::UnderRate(name, ..) if name == job),
            "{job} with four requests in two seconds"
        );
        let held = moved(OUTPUT, job, side, 5, 5 * MIB);
        assert!(judge(&made(), held.as_bytes()).is_ok(), "{job} with five");
    }
    assert_eq!(
        Refusal::UnderRate("read".to_owned(), 4_194_304, 2, 5_179_966, "bytes").to_string(),
        "job read: 4194304 bytes in 2 s are below 5179966, its rate less 1 percent and its slack"
    );
}

#[test]
fn an_under_rate_refusal_names_its_count_its_seconds_and_the_least_count_judged() {
    let section = |seconds: u128, (total, runtime): (u128, u128), counts: [u128; 3]| {
        let steady = format!("\"steady_s\": {seconds}");
        let workload = workload_with(&[("\"steady_s\": 2", &steady)]);
        let rated = [("read", "read"), ("read-large", "read"), ("write", "write")];
        let mut output = output_of(&workload);
        for ((job, side), count) in rated.into_iter().zip(counts) {
            output = whole(&output, job, "job_runtime", total);
            output = member(&output, job, side, "runtime", runtime);
            output = moved(&output, job, side, count, count * MIB);
        }
        (workload, output)
    };
    let one = section(1, (999, 999), [2; 3]);
    let short = (made(), OUTPUT.to_owned());
    let long = section(100, (100_000, 100_001), [296, 296, 98]);
    let cases = [
        (&one, 1, "read", "read", "bytes", MIB, 2, 2_065_695),
        (&one, 1, "read-large", "read", "requests", 1, 2, 2),
        (&short, 2, "read", "read", "bytes", MIB, 5, 5_179_966),
        (&short, 2, "read-large", "read", "requests", 1, 5, 5),
        (&long, 100, "read", "read", "bytes", MIB, 296, 296 * MIB),
        (&long, 100, "read-large", "read", "requests", 1, 296, 296),
        (&long, 100, "write", "write", "bytes", MIB, 98, 98 * MIB),
    ];
    for ((workload, output), seconds, job, side, unit, each, least, limit) in cases {
        let at = moved(output, job, side, least, least * MIB);
        let judged = judge(workload, at.as_bytes());
        assert!(
            judged.is_ok(),
            "{job} in {seconds} s at {least}: {judged:?}"
        );
        assert!(least * each >= limit && (least - 1) * each < limit, "{job}");
        let mut below = moved(output, job, side, least - 1, (least - 1) * MIB);
        if least - 1 == 1 {
            let sample = below[figure(&below, job, side, "max")].parse();
            below = level(&below, job, side, sample.expect("a longest sample"));
        }
        let count = (least - 1) * each;
        let refusal = Refusal::UnderRate(job.to_owned(), count, seconds, limit, unit);
        let text = format!(
            "job {job}: {count} {unit} in {seconds} s are below {limit}, its rate less 1 percent \
             and its slack"
        );
        assert_eq!(refusal.to_string(), text);
        assert_eq!(judge(workload, below.as_bytes()), Err(refusal), "{job}");
    }
}

#[test]
fn the_percentiles_of_one_latency_sample_are_one_value_in_each_job_that_can_hold_one() {
    let slow = workload_with(&[("\"requests_per_second\": 3", "\"requests_per_second\": 1")]);
    let mut paced = output_of(&slow);
    for job in ["read", "read-large"] {
        paced = moved(&paced, job, "read", 2, 2 << 20);
    }
    let judged = judge(&slow, paced.as_bytes());
    assert!(
        judged.is_ok(),
        "two requests of each capped read: {judged:?}"
    );
    let golden = (made(), OUTPUT.to_owned());
    let slow = (slow, paced);
    for ((workload, output), job, side, p99) in [
        (&golden, "write", "write", 3_883_008u128),
        (&golden, "read-rate", "read", 4_423_680),
        (&golden, "write-rate", "write", 3_489_792),
        (&slow, "read", "read", 2_146_304),
        (&slow, "read-large", "read", 1_974_272),
    ] {
        let one = moved(output, job, side, 1, 1 << 20);
        let judged = judge(workload, one.as_bytes());
        assert_eq!(
            judged,
            Err(Refusal::Order(job.to_owned())),
            "{job}: one sample of three values"
        );
        let level = level(&one, job, side, p99);
        let judged = judge(workload, level.as_bytes());
        assert!(judged.is_ok(), "{job}: one sample of one value: {judged:?}");
        let raised = format!("\"99.000000\" : {}", p99 + 1);
        let raised = percentile(&level, job, side, "99.000000", &raised);
        let judged = judge(workload, raised.as_bytes());
        assert_eq!(
            judged,
            Err(Refusal::Order(job.to_owned())),
            "{job}: one sample whose p99 alone differs"
        );
        let lowered = format!("\"50.000000\" : {}", p99 - 1);
        let lowered = percentile(&level, job, side, "50.000000", &lowered);
        let judged = judge(workload, lowered.as_bytes());
        assert_eq!(
            judged,
            Err(Refusal::Order(job.to_owned())),
            "{job}: one sample whose p50 alone differs"
        );
        let lifted = format!("\"90.000000\" : {}", p99 + 1);
        let lifted = percentile(&level, job, side, "90.000000", &lifted);
        let judged = judge(workload, lifted.as_bytes());
        assert_eq!(
            judged,
            Err(Refusal::Order(job.to_owned())),
            "{job}: one sample whose p90 alone is raised"
        );
    }
}

fn paced() -> Workload {
    workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            "\"large_object_bytes\": 12288",
        ),
        ("[4096, 1048576]", "[8192, 12288]"),
        ("[0, 1]", "[1, 4]"),
        ("\"raw_flush\": false", "\"raw_flush\": true"),
    ])
}

#[test]
fn a_section_of_one_job_a_size_takes_two_blocks_of_each_size_of_slack_on_both_sides() {
    let workload = paced();
    let rates = ["write", "write-12288"].map(|name| option_of(&workload, name, "rate"));
    let stated = ["1639", "9831"].map(|rate| Some(rate.to_owned()));
    assert_eq!(rates, stated, "0.2 and 0.8 writes a second, rounded up");
    let verdict = judge(&workload, PACED.as_bytes()).expect("the run is judged");
    assert_eq!(verdict.lines().len(), 7);
    assert_eq!(moved(PACED, "write", "write", 4, 45_056), PACED);
    assert_eq!(synced(PACED, "write", 0), PACED);
    assert_eq!(run_time(PACED, "write"), 4000);
    assert_eq!(
        super::most(8192 + 12_288, 1639 + 9831, 2001),
        Some(43_660),
        "one block of each size holds less than the 45,056 bytes the run wrote"
    );
    let at = moved(PACED, "write", "write", 5, 61_440);
    let judged = judge(&workload, at.as_bytes());
    assert!(judged.is_ok(), "61,440 bytes in 2001 ms: {judged:?}");
    let past = moved(PACED, "write", "write", 6, 69_632);
    assert_eq!(
        judge(&workload, past.as_bytes()),
        Err(Refusal::OverRate(
            "write".to_owned(),
            69_632,
            2001,
            64_140,
            "bytes"
        ))
    );
    assert_eq!(moved(PACED, "read", "read", 7, 77_824), PACED);
    let held = moved(PACED, "read", "read", 3, 32_768);
    let judged = judge(&workload, held.as_bytes());
    assert!(judged.is_ok(), "32,768 bytes in 2 s: {judged:?}");
    let under = moved(PACED, "read", "read", 3, 24_576);
    assert_eq!(
        judge(&workload, under.as_bytes()),
        Err(Refusal::UnderRate(
            "read".to_owned(),
            24_576,
            2,
            27_168,
            "bytes"
        ))
    );
}

fn capped(flush: bool) -> (Workload, String) {
    let flushed = format!("\"raw_flush\": {flush}");
    let workload = workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            "\"large_object_bytes\": 241011",
        ),
        ("[4096, 1048576]", "[8192, 15743, 241011, 8076]"),
        ("[64, 256]", "[48, 48, 48, 0]"),
        ("[0, 1]", "[1, 1, 1, 1]"),
        ("\"requests_per_second\": 3", "\"requests_per_second\": 200"),
        ("\"miss_share\": 0.25", "\"miss_share\": 0.05"),
        ("\"steady_s\": 2", "\"steady_s\": 30"),
        ("\"raw_flush\": false", &flushed),
    ]);
    assert_eq!(split(&workload), [(8192, 50), (16_384, 25), (241_664, 25)]);
    let rates = [
        ("read", "rate"),
        ("read-16384", "rate"),
        ("read-241664", "rate"),
        ("read-large", "rate_iops"),
        ("write", "rate"),
        ("write-16384", "rate"),
        ("write-241664", "rate"),
    ];
    let rates = rates.map(|(job, key)| option_of(&workload, job, key));
    let stated = [
        "819200", "819200", "12083200", "50", "40960", "40960", "604160",
    ];
    assert_eq!(
        rates,
        stated.map(|rate| Some(rate.to_owned())),
        "200 reads a second as 100, 50 and 50 of the three sizes, 50 large reads, and 10 writes \
         as 5, 2.5 and 2.5"
    );
    let sizes = split(&workload);
    assert_eq!(byte_rate(&sizes, 200), 819_200 + 819_200 + 12_083_200);
    assert_eq!(byte_rate(&sizes, 10), 40_960 + 40_960 + 604_160);
    let mut output = output_of(&workload);
    for (job, side, jobs, requests, bytes) in [
        ("read", "read", 3u128, 6000u128, 411_648_000u128),
        ("read-large", "read", 1, 1500, 362_496_000),
        ("write", "write", 3, 300, 20_582_400),
    ] {
        output = whole(&output, job, "job_runtime", jobs * 30_001);
        output = member(&output, job, side, "runtime", 30_002);
        output = moved(&output, job, side, requests, bytes);
    }
    output = moved(&output, "read-rate", "read", 1001, 1001 * 8192);
    output = moved(&output, "write-rate", "write", 628, 628 * 8192);
    if flush {
        output = synced(&output, "write-rate", 628);
    }
    (workload, output)
}

#[test]
fn a_byte_paced_split_inside_its_byte_band_is_refused_for_requests_outside_their_band() {
    let (workload, capped) = capped(false);
    let judged = |job: &str, side: &str, requests: u128, bytes: u128| {
        let output = moved(&capped, job, side, requests, bytes);
        let judged = judge(&workload, output.as_bytes());
        judged
            .map(|verdict| verdict.lines().len())
            .map_err(|refusal| refusal.to_string())
    };
    assert_eq!(
        judged("read", "read", 6000, 411_648_000),
        Ok(7),
        "each rated section at its cap"
    );
    let inside = |bytes: u128, rate: u128| bytes.abs_diff(rate * 30) * 100 < rate * 30;
    assert!(inside(411_701_248, 13_721_600) && inside(20_705_280, 686_080));
    let refused = [
        judged("read", "read", 5882, 411_701_248),
        judged("write", "write", 313, 20_705_280),
    ];
    let reasons = [
        "job read: 5882 requests in 30 s are below 5934, its request cap less 1 percent and its \
         slack",
        "job write: 313 requests in 30001 ms are above 309, its request cap plus 1 percent and \
         its slack",
    ];
    assert_eq!(
        refused,
        reasons.map(|reason| Err(reason.to_owned())),
        "196 reads a second where the cap is 200, and 10.4 writes a second where it is 10, each \
         in bytes within 1 percent of its byte rate"
    );
}

#[test]
fn a_byte_paced_split_is_judged_at_each_bound_of_its_request_cap_and_refused_one_request_past_it() {
    let (workload, capped) = capped(false);
    for (job, side, bytes, low, high) in [
        ("read", "read", 411_648_000u128, 5934u128, 6066u128),
        ("write", "write", 20_582_400, 291, 309),
    ] {
        let judged = |output: &str, requests: u128| {
            let output = moved(output, job, side, requests, bytes);
            judge(&workload, output.as_bytes()).map(|verdict| verdict.lines().len())
        };
        for requests in [low, high] {
            assert_eq!(
                judged(&capped, requests),
                Ok(7),
                "{job} at {requests} requests"
            );
        }
        assert_eq!(
            judged(&capped, low - 1),
            Err(Refusal::UnderRequests(job.to_owned(), low - 1, 30, low)),
            "{job} one request below 99 percent of its cap less two requests a size"
        );
        let over = Refusal::OverRequests(job.to_owned(), high + 1, 30_001, high);
        assert_eq!(
            judged(&capped, high + 1),
            Err(over.clone()),
            "{job} one request above 101 percent of its cap and two requests a size"
        );
        let doubled = whole(&capped, job, "job_runtime", 3 * 60_002);
        let doubled = member(&doubled, job, side, "runtime", 60_003);
        let doubled = moved(&doubled, job, side, high + 1, bytes);
        let doubled = stalled(&doubled, job, side, 31_000_000_000);
        assert_eq!(
            judge(&workload, doubled.as_bytes()).map(|verdict| verdict.lines().len()),
            Err(over),
            "{job} with both runtimes doubled behind a request of 31 s: the window ends at the \
             section's seconds and 1 ms"
        );
        let early = whole(&capped, job, "job_runtime", 3 * 29_999);
        let early = member(&early, job, side, "runtime", 30_000);
        assert_eq!(judged(&early, high - 1), Ok(7), "{job} in 29,999 ms");
        assert_eq!(
            judged(&early, high),
            Err(Refusal::OverRequests(
                job.to_owned(),
                high,
                29_999,
                high - 1
            )),
            "{job}: three jobs of 29,999 ms hold one request fewer than three of 30,001 ms"
        );
        assert_eq!(judged(&early, low), Ok(7), "{job} in 29,999 ms");
        let brief = member(&early, job, side, "runtime", 29_701);
        assert_eq!(judged(&brief, low), Ok(7), "{job} with a side of 29,701 ms");
        assert_eq!(
            judged(&brief, low - 1),
            Err(Refusal::UnderRequests(job.to_owned(), low - 1, 30, low)),
            "{job}: the lower bound stands over the section's 30 s, whatever its job_runtime \
             and its side's 29 whole seconds"
        );
    }
}

fn ebs() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../verification/measurement/targets/workload-ebs.json"
    );
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("the workload file {path}: {:?}", error.kind()))
}

#[test]
fn each_rated_section_of_the_ebs_job_file_issues_its_request_cap_in_its_size_split() {
    let workload = Workload::read(ebs().as_bytes()).expect("the ebs workload reads");
    let text = job_file(&workload).expect("the ebs workload fits");
    let split = split(&workload);
    assert_eq!(split, [(8192, 50), (16_384, 25), (241_664, 25)]);
    let rate = u128::from(workload.requests_per_second());
    let share = workload.miss_share();
    let writes = rate * u128::from(share.numerator()) / u128::from(share.denominator());
    assert_eq!((rate, writes), (1200, 60));
    let jobs = sections(&text);
    let value = |job: &(String, Vec<(String, String)>), key: &str| {
        let option = job.1.iter().find(|(name, _)| name == key);
        option.map(|(_, value)| value.clone())
    };
    let number = |job: &(String, Vec<(String, String)>), key: &str| {
        value(job, key).map(|value| value.parse::<u128>().expect("a number"))
    };
    for (section, cap) in [("read", rate), ("write", writes)] {
        let first = jobs.iter().position(|job| job.0 == section);
        let first = first.expect("the section stands");
        let behind = &jobs[first + split.len()];
        assert_eq!(
            value(behind, "stonewall").as_deref(),
            Some("1"),
            "{section}: the next section begins behind one job a size"
        );
        let mut requests = 0;
        let members = jobs[first..first + split.len()].iter().zip(&split);
        for (at, (job, &(size, percent))) in members.enumerate() {
            let name = match at {
                0 => section.to_owned(),
                _ => format!("{section}-{size}"),
            };
            assert_eq!(job.0, name);
            assert_eq!(value(job, "stonewall").is_some(), at == 0, "{name}");
            let grouped = value(job, "group_reporting");
            assert_eq!(grouped.as_deref(), Some("1"), "{name}");
            assert_eq!(number(job, "bs"), Some(size), "{name}");
            for key in ["bssplit", "rate_iops", "randseed", "bs_unaligned"] {
                assert_eq!(value(job, key), None, "{name}: {key}");
            }
            let bytes = number(job, "rate").expect("a byte rate");
            assert_eq!(bytes % size, 0, "{name}: whole requests a second");
            assert_eq!(
                bytes / size * 100,
                cap * percent,
                "{name}: {percent} percent of {cap} requests a second"
            );
            requests += bytes / size;
        }
        assert_eq!(requests, cap, "{section}: its jobs issue its request cap");
    }
    let large = jobs.iter().find(|job| job.0 == "read-large");
    let large = large.expect("read-large stands");
    assert_eq!(number(large, "rate_iops"), Some(300));
    assert_eq!(number(large, "bs"), Some(241_664));
    assert_eq!(value(large, "group_reporting"), None);
    assert_eq!(
        jobs.len(),
        10,
        "three jobs in read and in write, and four sections of one"
    );
}

#[test]
fn a_section_of_one_job_a_size_holds_the_sum_of_its_jobs_run_times_to_each_bound() {
    let (workload, capped) = capped(false);
    let judged = |total: u128, runtime: u128| {
        let output = whole(&capped, "read", "job_runtime", total);
        let output = member(&output, "read", "read", "runtime", runtime);
        judge(&workload, output.as_bytes()).map(|verdict| verdict.lines().len())
    };
    let read = || "read".to_owned();
    assert_eq!(judged(90_003, 30_002), Ok(7), "three jobs of 30,001 ms");
    assert_eq!(
        judged(30_001, 30_002),
        Err(Refusal::Short(read())),
        "the run time of one job of the three"
    );
    assert_eq!(
        judged(89_996, 30_000),
        Err(Refusal::Short(read())),
        "89,996 ms are below three times 29,999 ms"
    );
    assert_eq!(judged(89_997, 30_000), Ok(7), "three jobs of 29,999 ms");
    assert_eq!(
        judged(89_997, 30_001),
        Err(Refusal::Overrun(read())),
        "no job of the three ran 30,001 ms"
    );
    assert_eq!(judged(90_003, 30_006), Ok(7), "one job of 30,005 ms");
    assert_eq!(judged(90_003, 30_007), Err(Refusal::Overrun(read())));
    assert_eq!(judged(90_003, 29_701), Ok(7));
    assert_eq!(
        judged(90_003, 29_700),
        Err(Refusal::Behind(read())),
        "three runtimes of 29,700 ms and 1 percent of 30 s give 90,000 ms"
    );
    assert_eq!(judged(90_900, 30_300), Ok(7), "1 percent past its seconds");
    assert_eq!(judged(91_200, 30_300), Err(Refusal::Overtime(read())));
    assert_eq!(
        judged(90_906, 30_300),
        Ok(7),
        "three times 30,300 ms and the longest request of 2,132,358 ns"
    );
    assert_eq!(judged(90_907, 30_300), Err(Refusal::Overtime(read())));
}

#[test]
fn a_section_of_one_job_a_size_holds_its_side_s_runtime_to_one_job_s_seconds_and_grace() {
    let (workload, capped) = capped(true);
    for (job, side) in [("read", "read"), ("write", "write")] {
        let output = stalled(&capped, job, side, 5_000_000);
        let judged = |runtime: u128| {
            let output = whole(&output, job, "job_runtime", 90_400);
            let output = member(&output, job, side, "runtime", runtime);
            judge(&workload, output.as_bytes()).map(|verdict| verdict.lines().len())
        };
        let limit = 30_000 + 300 + 5;
        assert_eq!(
            judged(limit + 1),
            Ok(7),
            "{job}: a side of its seconds, 1 percent, its longest request and 1 ms"
        );
        assert_eq!(
            judged(limit + 2),
            Err(Refusal::Overtime(job.to_owned())),
            "{job}: a sum of 90,400 ms stands inside three times that limit"
        );
    }
}

#[test]
fn a_byte_rate_gives_back_the_request_rate_it_was_derived_from() {
    let splits: [&[(u128, u128)]; 4] = [
        &[(4096, 100)],
        &[(4096, 1), (8192, 99)],
        &[(8192, 34), (12_288, 33), (1_048_576, 33)],
        &[(8192, 50), (16_384, 25), (241_664, 25)],
    ];
    for split in splits {
        for requests in [1u128, 2, 3, 7, 13, 60, 200, 1200, 999_999, 1_000_000] {
            let bytes = byte_rate(split, requests);
            assert_eq!(
                super::request_rate(split, bytes),
                requests,
                "{split:?} at {requests} requests a second"
            );
        }
    }
    let rounded = splits[2];
    assert_eq!(byte_rate(rounded, 13), 4_587_316);
    assert!(
        4_587_316 * 100 > 13 * super::weighted(rounded),
        "rounded up"
    );
    assert_eq!(super::request_rate(rounded, 4_587_315), 12);
    let many: Vec<(u128, u128)> = (1..=63)
        .map(|at| (at * 4096, 1 + u128::from(at <= 37)))
        .collect();
    assert_eq!(many.iter().map(|share| share.1).sum::<u128>(), 100);
    let splits = [&[(4096, 60), (1_048_576, 40)][..], rounded, &many[..]];
    for split in splits {
        for requests in [1u128, 2, 3, 7, 13, 1_000_000] {
            let each = split
                .iter()
                .map(|(size, percent)| requests * percent * size);
            let summed: u128 = each.map(|bytes| bytes.div_ceil(100)).sum();
            assert_eq!(
                super::request_rate(split, summed),
                requests,
                "{} jobs of one size at {requests} requests a second",
                split.len()
            );
        }
    }
    let summed: u128 = rounded
        .iter()
        .map(|(size, percent)| (13 * percent * size).div_ceil(100))
        .sum();
    assert_eq!(summed, 4_587_317, "each job's rate rounds up on its own");
}

#[test]
fn a_split_of_two_sizes_below_its_request_floor_inside_its_byte_band_is_refused() {
    let workload = workload_with(&[
        (
            "\"large_object_bytes\": 1048576",
            "\"large_object_bytes\": 16384",
        ),
        ("[4096, 1048576]", "[8192, 16384]"),
        ("[0, 1]", "[1, 1]"),
        ("\"requests_per_second\": 3", "\"requests_per_second\": 5"),
    ]);
    assert_eq!(fit(&workload), Ok(()));
    assert_eq!(split(&workload).len(), 2);
    let mut output = output_of(&workload);
    for (job, side, requests, bytes) in [
        ("read", "read", 6u128, 73_728u128),
        ("read-large", "read", 6, 98_304),
        ("write", "write", 4, 49_152),
        ("read-rate", "read", 1001, 1001 * 8192),
        ("write-rate", "write", 628, 628 * 8192),
    ] {
        output = moved(&output, job, side, requests, bytes);
    }
    assert_eq!(super::lowest(2 * (8192 + 16_384), 61_440, 2), 72_500);
    let judged = judge(&workload, output.as_bytes());
    assert!(judged.is_ok(), "three reads of each size: {judged:?}");
    let five = moved(&output, "read", "read", 5, 73_728);
    assert_eq!(
        judge(&workload, five.as_bytes()),
        Err(Refusal::UnderRequests("read".to_owned(), 5, 2, 6)),
        "one read of 8,192 bytes and four of 16,384 move the same 73,728 bytes"
    );
}

#[test]
fn a_split_of_multiples_of_its_least_block_moves_whole_least_blocks() {
    let workload = weights("8192, 16384", "1, 1");
    assert_eq!(fit(&workload), Ok(()));
    let mut output = output_of(&workload);
    for (job, side, requests, bytes) in [
        ("read", "read", 6u128, 73_728u128),
        ("read-large", "read", 4, 65_536),
        ("write", "write", 2, 24_576),
        ("read-rate", "read", 1001, 1001 * 8192),
        ("write-rate", "write", 628, 628 * 8192),
    ] {
        output = moved(&output, job, side, requests, bytes);
    }
    let judged = judge(&workload, output.as_bytes());
    assert!(judged.is_ok(), "{judged:?}");
    let between = moved(&output, "read", "read", 6, 77_824);
    assert_eq!(
        judge(&workload, between.as_bytes()),
        Err(Refusal::Counts("read".to_owned(), 77_824, 6)),
        "a total between two multiples of 8,192 bytes"
    );
    let one = moved(&output, "write", "write", 1, 12_288);
    assert_eq!(
        judge(&workload, one.as_bytes()),
        Err(Refusal::Counts("write".to_owned(), 12_288, 1)),
        "one request of neither size"
    );
    let most = moved(&output, "read", "read", 10, 81_920);
    let judged = judge(&workload, most.as_bytes());
    assert!(judged.is_ok(), "ten reads of 8,192 bytes: {judged:?}");
    let many = moved(&output, "read", "read", 11, 90_112);
    assert_eq!(
        judge(&workload, many.as_bytes()),
        Err(Refusal::OverRequests("read".to_owned(), 11, 2001, 10)),
        "eleven reads of 8,192 bytes, inside the byte band of 23,839 to 123,654"
    );
    let few = moved(&output, "read", "read", 1, 16_384);
    assert_eq!(
        judge(&workload, few.as_bytes()),
        Err(Refusal::UnderRate(
            "read".to_owned(),
            16_384,
            2,
            23_839,
            "bytes"
        )),
        "one read of 16,384 bytes"
    );
}

#[test]
fn a_side_that_reports_a_dropped_request_is_refused_in_every_job() {
    let names = [
        "prefill",
        "read",
        "read-large",
        "write",
        "read-rate",
        "write-rate",
    ];
    for job in names {
        for side in ["read", "write", "trim"] {
            let dropped = member(OUTPUT, job, side, "drop_ios", 1);
            assert_ne!(dropped, OUTPUT);
            let named = Refusal::Partial(job.to_owned(), side, "drop_ios");
            assert_eq!(refused(&dropped), named, "{job} {side}");
        }
    }
    assert_eq!(
        Refusal::Partial("read".to_owned(), "trim", "drop_ios").to_string(),
        "job read: trim.drop_ios is above 0"
    );
}

#[test]
fn the_percentiles_of_one_latency_sample_are_one_value() {
    let one = moved(OUTPUT, "write", "write", 1, 1 << 20);
    assert_eq!(refused(&one), Refusal::Order("write".to_owned()));
    let mut level = one.clone();
    for key in ["50.000000", "90.000000"] {
        level = percentile(
            &level,
            "write",
            "write",
            key,
            &format!("\"{key}\" : 3883008"),
        );
    }
    let judged = judge(&made(), level.as_bytes());
    assert!(judged.is_ok(), "{judged:?}");
}

#[test]
fn a_splits_total_is_its_requests_of_the_least_block_and_whole_steps_between_its_sizes() {
    let workload = weights("8192, 24576", "1, 1");
    assert_eq!(fit(&workload), Ok(()));
    let mut output = output_of(&workload);
    for (job, side, requests, bytes) in [
        ("read", "read", 6u128, 81_920u128),
        ("read-large", "read", 4, 98_304),
        ("write", "write", 2, 32_768),
        ("read-rate", "read", 1001, 1001 * 8192),
        ("write-rate", "write", 628, 628 * 8192),
    ] {
        output = moved(&output, job, side, requests, bytes);
    }
    let judged = judge(&workload, output.as_bytes());
    assert!(judged.is_ok(), "{judged:?}");
    let odd = moved(&output, "read", "read", 6, 90_112);
    assert_eq!(
        judge(&workload, odd.as_bytes()),
        Err(Refusal::Counts("read".to_owned(), 90_112, 6)),
        "eleven units of 8,192 bytes in six requests of one or three units"
    );
}

#[test]
fn a_write_rate_jobs_sync_samples_equal_its_syncs() {
    let workload = flushed_mixed();
    let (job, syncs) = ("write-rate", 948u128);
    assert_eq!(sampled(FLUSHED, job, "sync", syncs), FLUSHED);
    for other in [0, syncs - 1, syncs + 1] {
        let output = sampled(FLUSHED, job, "sync", other);
        assert_eq!(
            judge(&workload, output.as_bytes()),
            Err(Refusal::Samples(job.to_owned())),
            "{other} sync samples"
        );
    }
}

/// fio reports `job_runtime` in whole milliseconds, rounded down, so at queue depth 1 disjoint
/// request intervals total less than `job_runtime` plus 1 ms. A `write-rate` job whose write and
/// sync samples sum to that or more has write and sync intervals that overlap somewhere.
#[test]
fn the_write_and_sync_samples_of_a_recorded_write_rate_job_exceed_its_run_time() {
    let job = "write-rate";
    let read = |output: &str, side: &str, key: &str| -> u128 {
        let text = &output[figure(output, job, side, key)];
        let digits = text.split('.').next().expect("a figure");
        digits.parse().expect("a count or whole nanoseconds")
    };
    let spent = |output: &str, side: &str| read(output, side, "N") * read(output, side, "mean");
    let overlap = |output: &str, runtime_ms: u128| {
        spent(output, "write") + spent(output, "sync") >= (runtime_ms + 1) * 1_000_000
    };
    let completed = |output: &str| -> u128 {
        let at = output.find(&format!("\"jobname\" : \"{job}\""));
        let at = at.expect("the job stands");
        let side = at + output[at..].find("\"write\" : {").expect("the side stands");
        let clat = side + output[side..].find("\"clat_ns\" : {").expect("a clat_ns");
        let member = "\"min\" : ";
        let start = clat + output[clat..].find(member).expect("a min") + member.len();
        let end = start + output[start..].find(',').expect("the member ends");
        output[start..end].parse().expect("whole nanoseconds")
    };
    for (name, output, runtime_ms) in [
        ("mixed", FLUSHED, 1000u128),
        ("restarts", RESTARTED, 30_001),
        ("paced", PACED, 1000),
    ] {
        let stands = whole(output, job, "job_runtime", runtime_ms);
        assert_eq!(stands, output, "{name}: the run's time");
        let options = &output[options_at(output, job)];
        assert!(
            options.contains("\"iodepth\" : \"1\""),
            "{name}: the job holds one request at a time"
        );
        assert!(
            overlap(output, runtime_ms),
            "{name}: samples timed each from its own start fit the run's time, which fio \
             reports in whole milliseconds, rounded down"
        );
        assert!(
            read(output, "sync", "min") >= completed(output),
            "{name}: a sync sample starts at the issue stamp of a write and ends behind that \
             write's completion, so the shortest of them is at or above the shortest clat_ns"
        );
    }
    assert_eq!(
        completed(FLUSHED),
        522_025,
        "the shortest completion of a write"
    );
    assert_eq!(
        read(FLUSHED, "sync", "min"),
        522_661,
        "the shortest sync sample"
    );
    let fitted = latency(FLUSHED, job, "sync", "mean", "134532.000000");
    assert_eq!(
        spent(&fitted, "write") + spent(&fitted, "sync"),
        1_000_499_609,
        "949 writes of 919,877 ns and 948 syncs of 134,532 ns"
    );
    assert!(
        !overlap(&fitted, 1000),
        "samples that sum to less than 1,001 ms fit a run of 1,000 ms and show no overlap"
    );
}

#[test]
fn a_timed_job_that_ran_past_its_seconds_by_more_than_its_longest_request_is_refused() {
    let long = whole(OUTPUT, "read-rate", "job_runtime", 1_000_000);
    let long = member(&long, "read-rate", "read", "runtime", 1_000_000);
    assert_eq!(refused(&long), Refusal::Overtime("read-rate".to_owned()));
    let bound = |workload: &Workload, base: &str, job: &str, side: &str, held: &[u128]| {
        let at = |total: u128| {
            let output = whole(base, job, "job_runtime", total);
            let output = member(&output, job, side, "runtime", total + 1);
            judge(workload, output.as_bytes())
        };
        for &total in held {
            let judged = at(total);
            assert!(judged.is_ok(), "{job} at {total} ms: {judged:?}");
        }
        let past = held[held.len() - 1] + 1;
        assert_eq!(
            at(past),
            Err(Refusal::Overtime(job.to_owned())),
            "{job} at {past} ms"
        );
    };
    let slow = latency(OUTPUT, "read-rate", "read", "max", 5_000_000);
    bound(&made(), &slow, "read-rate", "read", &[1015]);
    let workload = flushed_mixed();
    let recorded = judge(&workload, FLUSHED.as_bytes());
    let longest = &FLUSHED[figure(FLUSHED, "write", "write", "max")];
    assert_eq!(longest, "1947285", "the longest write of the rated section");
    let idle = &FLUSHED[figure(FLUSHED, "write", "sync", "max")];
    assert_eq!(idle, "0", "the rated section issues no sync");
    let unread = latency(FLUSHED, "write", "sync", "max", 9_000_000);
    for (total, side, held) in [
        (4043u128, 2022u128, true),
        (4044, 2022, false),
        (4043, 2023, false),
    ] {
        let output = whole(&unread, "write", "job_runtime", total);
        let output = member(&output, "write", "write", "runtime", side);
        let judged = judge(&workload, output.as_bytes());
        match held {
            true => assert_eq!(
                judged, recorded,
                "the rated write section at {total} ms and {side} ms: two jobs of 2 s, each \
                 with 20 ms and its longest write, and a sync maximum of 9 ms that no sync \
                 of the section gave"
            ),
            false => assert_eq!(
                judged,
                Err(Refusal::Overtime("write".to_owned())),
                "{total} ms and {side} ms"
            ),
        }
    }
    let busy = latency(OUTPUT, "read", "read", "max", 962_000);
    let busy = latency(&busy, "read", "read", "min", 500_000);
    let busy = latency(&busy, "read", "read", "mean", "700000.000000");
    bound(&made(), &busy, "read", "read", &[2005, 2020]);
    let busy = latency(FLUSHED, "write-rate", "write", "max", 887_000);
    let busy = latency(&busy, "write-rate", "write", "mean", "850000.000000");
    let busy = latency(&busy, "write-rate", "sync", "max", 6_198_000);
    let busy = synced(&busy, "write-rate", 949);
    bound(&workload, &busy, "write-rate", "write", &[1009, 1017]);
    assert_eq!(
        Refusal::Overtime("read".to_owned()).to_string(),
        "job read: job_runtime is above one job's limit less 1 ms, counted once for each job of its entry, or its runtime is above one job's limit: seconds * 1000 + 1 ms with its longest request and 1 percent of its seconds; for write-rate under raw_flush the sync's longest latency as well, and a further 1 percent of its seconds where its syncs are below the most its writes and passes give"
    );
}

const MARK: u128 = 987_654_321_987_654_321;

#[test]
fn a_write_rate_job_whose_syncs_leave_room_for_an_uncounted_final_sync_takes_1_percent_more() {
    let first = latency(FLUSHED, "write-rate", "write", "max", 1_500_000);
    let first = latency(&first, "write-rate", "sync", "max", 2_500_000);
    let again = moved(RESTARTED, "write-rate", "write", 8788, 3_237_888_000);
    assert_eq!(
        again, RESTARTED,
        "three passes begun again: 8,791 syncs at the most"
    );
    let again = latency(&again, "write-rate", "write", "max", 11_500_000);
    let again = latency(&again, "write-rate", "sync", "max", 18_500_000);
    let recorded = moved(PACED, "write-rate", "write", 935, 10_706_944);
    let recorded = synced(&recorded, "write-rate", 934);
    assert_eq!(recorded, PACED, "the recording ends on a write");
    let longest = |side: &str| &PACED[figure(PACED, "write-rate", side, "max")];
    assert_eq!(
        (longest("write"), longest("sync")),
        ("10615017", "10618924"),
        "the recorded maxima: 1,031 ms without the final sync's 10 ms"
    );
    let short = latency(RESTARTED, "write-rate", "write", "max", 11_500_000);
    let pass = 4369 * 245_760u128;
    assert_eq!(pass, 1_073_725_440, "the whole least blocks of a pass");
    let bases = [
        (6000u128, 2 * pass - 245_760),
        (4369, 2 * pass - 245_760),
        (4369, pass),
    ];
    let [begun, mixed, ended] = bases.map(|(writes, bytes)| {
        let output = moved(&short, "write-rate", "write", writes, bytes);
        latency(&output, "write-rate", "sync", "max", 18_500_000)
    });
    for (workload, output, syncs, total, held) in [
        (flushed_mixed(), &first, 949u128, 1014u128, true),
        (flushed_mixed(), &first, 949, 1015, false),
        (flushed_mixed(), &first, 948, 1024, true),
        (flushed_mixed(), &first, 948, 1025, false),
        (restarted(), &again, 8791, 30_330, true),
        (restarted(), &again, 8791, 30_331, false),
        (restarted(), &again, 8790, 30_630, true),
        (restarted(), &again, 8790, 30_631, false),
        (restarted(), &again, 8788, 30_630, true),
        (restarted(), &again, 8788, 30_631, false),
        (paced(), &recorded, 935, 1031, true),
        (paced(), &recorded, 935, 1032, false),
        (paced(), &recorded, 934, 1032, true),
        (paced(), &recorded, 934, 1041, true),
        (paced(), &recorded, 934, 1042, false),
        (restarted(), &begun, 6001, 30_330, true),
        (restarted(), &begun, 6001, 30_331, false),
        (restarted(), &begun, 6000, 30_331, true),
        (restarted(), &mixed, 4370, 30_330, true),
        (restarted(), &mixed, 4370, 30_331, false),
        (restarted(), &mixed, 4369, 30_630, true),
        (restarted(), &mixed, 4369, 30_631, false),
        (restarted(), &ended, 4370, 30_331, false),
        (restarted(), &ended, 4369, 30_630, true),
    ] {
        let output = synced(output, "write-rate", syncs);
        let output = whole(&output, "write-rate", "job_runtime", total);
        let output = member(&output, "write-rate", "write", "runtime", total + 1);
        let judged = judge(&workload, output.as_bytes());
        match held {
            true => assert!(judged.is_ok(), "{syncs} syncs at {total} ms: {judged:?}"),
            false => assert_eq!(
                judged,
                Err(Refusal::Overtime("write-rate".to_owned())),
                "{syncs} syncs at {total} ms"
            ),
        }
    }
    let alone = whole(&recorded, "write-rate", "job_runtime", 1042);
    let alone = member(&alone, "write-rate", "write", "runtime", 1042);
    assert_eq!(
        judge(&paced(), alone.as_bytes()),
        Err(Refusal::Overtime("write-rate".to_owned())),
        "job_runtime alone past the limit, beside a side's runtime that the limit takes"
    );
}

fn unshaped(marked: &str, key: &str) -> [String; 2] {
    let value = format!("\"{key}\" : {MARK}");
    assert_eq!(marked.matches(&value).count(), 1, "{key} is marked once");
    [
        marked.replacen(&value, &format!("\"{key}\" : \"7\""), 1),
        marked.replacen(&value, &format!("\"no {key}\" : 7"), 1),
    ]
}

#[test]
fn a_missing_or_mistyped_member_that_the_judge_reads_is_refused_with_its_path() {
    let names = [
        "prefill",
        "read",
        "read-large",
        "write",
        "read-rate",
        "write-rate",
    ];
    let mut cases = Vec::new();
    for (at, job) in names.into_iter().enumerate() {
        let path = format!("output.jobs[{at}]");
        for side in ["read", "write", "trim"] {
            for key in ["short_ios", "drop_ios", "total_ios", "io_bytes"] {
                let marked = member(OUTPUT, job, side, key, MARK);
                cases.push((false, marked, format!("{path}.{side}.{key}"), key));
            }
        }
        let marked = member(OUTPUT, job, "sync", "total_ios", MARK);
        cases.push((false, marked, format!("{path}.sync.total_ios"), "total_ios"));
        let marked = latency(OUTPUT, job, "sync", "N", MARK);
        cases.push((false, marked, format!("{path}.sync.lat_ns.N"), "N"));
        let side = match job {
            "prefill" | "write" | "write-rate" => "write",
            _ => "read",
        };
        let marked = latency(OUTPUT, job, side, "N", MARK);
        cases.push((false, marked, format!("{path}.{side}.lat_ns.N"), "N"));
        if at > 0 {
            let marked = member(OUTPUT, job, side, "runtime", MARK);
            cases.push((false, marked, format!("{path}.{side}.runtime"), "runtime"));
            let marked = whole(OUTPUT, job, "job_runtime", MARK);
            cases.push((false, marked, format!("{path}.job_runtime"), "job_runtime"));
            for key in ["max", "min", "mean"] {
                let marked = latency(OUTPUT, job, side, key, MARK);
                cases.push((false, marked, format!("{path}.{side}.lat_ns.{key}"), key));
            }
        }
        if at > 3 {
            let marked = member(OUTPUT, job, side, "bw_samples", MARK);
            let path = format!("{path}.{side}.bw_samples");
            cases.push((false, marked, path, "bw_samples"));
        }
    }
    for key in ["max", "N", "min", "mean"] {
        let marked = latency(FLUSHED, "write-rate", "sync", key, MARK);
        let path = format!("output.jobs[5].sync.lat_ns.{key}");
        cases.push((true, marked, path, key));
    }
    assert_eq!(cases.len(), 6 * 15 + 5 * 5 + 2 + 4);
    for (flush, marked, path, key) in cases {
        let workload = match flush {
            true => flushed_mixed(),
            false => made(),
        };
        for output in unshaped(&marked, key) {
            assert_eq!(
                judge(&workload, output.as_bytes()),
                Err(Refusal::Shape(path.clone())),
                "{path}"
            );
        }
    }
}

#[test]
fn a_splits_step_is_the_greatest_common_divisor_of_its_sizes_distances_from_the_least() {
    let apart = weights("8192, 20480", "1, 1");
    assert_eq!(fit(&apart), Ok(()));
    let three = weights("4096, 8192, 16384", "1, 1, 1");
    assert_eq!(fit(&three), Ok(()));
    for (workload, least, held, off, large) in [
        (&apart, 8192u128, 12_288u128, 8192u128, 4u128),
        (&three, 4096, 4096, 2048, 2),
    ] {
        let mut output = output_of(workload);
        for (job, side, requests) in [
            ("read", "read", 6u128),
            ("read-large", "read", large),
            ("write", "write", 2),
            ("read-rate", "read", 1001),
            ("write-rate", "write", 628),
        ] {
            let block = match job {
                "read-large" => option_of(workload, "read-large", "bs")
                    .map(|value| value.parse::<u128>().expect("a block"))
                    .expect("bs"),
                _ => least,
            };
            output = moved(&output, job, side, requests, requests * block);
        }
        let judged = judge(workload, output.as_bytes());
        assert!(judged.is_ok(), "{least}: {judged:?}");
        let stepped = moved(&output, "read", "read", 6, 6 * least + held);
        let judged = judge(workload, stepped.as_bytes());
        assert!(judged.is_ok(), "one step above: {judged:?}");
        let between = moved(&output, "read", "read", 6, 6 * least + off);
        assert_eq!(
            judge(workload, between.as_bytes()),
            Err(Refusal::Counts("read".to_owned(), 6 * least + off, 6))
        );
    }
}

#[test]
fn an_unflushed_job_that_reports_a_sync_sample_is_refused() {
    for job in [
        "prefill",
        "read",
        "read-large",
        "write",
        "read-rate",
        "write-rate",
    ] {
        assert_eq!(sampled(OUTPUT, job, "sync", 0), OUTPUT, "{job}");
        let output = sampled(OUTPUT, job, "sync", 1);
        assert_eq!(refused(&output), Refusal::Idle(job.to_owned()), "{job}");
    }
    let workload = flushed_mixed();
    let output = sampled(FLUSHED, "read", "sync", 1);
    assert_eq!(
        judge(&workload, output.as_bytes()),
        Err(Refusal::Idle("read".to_owned())),
        "the read job of a flushed workload holds no fsync"
    );
}

#[test]
fn an_output_of_another_fio_release_is_refused() {
    let version = "\"fio version\" : \"fio-3.32\"";
    for (output, workload) in [
        (OUTPUT, made()),
        (FLUSHED, flushed_mixed()),
        (PACED, paced()),
    ] {
        assert_eq!(output.matches(version).count(), 1);
        assert!(judge(&workload, output.as_bytes()).is_ok());
    }
    for release in ["fio-3.33", "fio-3.3", "fio-3.32-1", "3.32", ""] {
        let other = OUTPUT.replacen(version, &format!("\"fio version\" : \"{release}\""), 1);
        assert_eq!(refused(&other), Refusal::Release(release.to_owned()));
    }
    let path = Refusal::Shape("output.fio version".to_owned());
    let absent = OUTPUT.replacen(version, "\"version\" : \"fio-3.32\"", 1);
    assert_eq!(refused(&absent), path);
    let number = OUTPUT.replacen(version, "\"fio version\" : 332", 1);
    assert_eq!(refused(&number), path);
    assert_eq!(
        Refusal::Release("fio-3.36".to_owned()).to_string(),
        "output: fio version is \"fio-3.36\" where the judge takes \"fio-3.32\""
    );
}

#[test]
fn a_side_the_job_does_not_drive_holds_no_latency_sample() {
    let sides = [
        ("prefill", "read"),
        ("read", "write"),
        ("read-large", "write"),
        ("write", "read"),
        ("read-rate", "write"),
        ("write-rate", "read"),
    ];
    for (job, side) in sides {
        for side in [side, "trim"] {
            assert_eq!(sampled(OUTPUT, job, side, 0), OUTPUT, "{job} {side}");
            let output = sampled(OUTPUT, job, side, 1);
            assert_eq!(
                refused(&output),
                Refusal::Idle(job.to_owned()),
                "{job} {side}"
            );
        }
    }
    let workload = flushed_mixed();
    for side in ["read", "trim"] {
        let output = sampled(FLUSHED, "write-rate", side, 1);
        assert_eq!(
            judge(&workload, output.as_bytes()),
            Err(Refusal::Idle("write-rate".to_owned())),
            "the {side} side of a flushed write job"
        );
    }
}

fn level(output: &str, job: &str, side: &str, nanos: u128) -> String {
    let mut output = latency(output, job, side, "min", nanos);
    output = latency(&output, job, side, "max", nanos);
    output = latency(&output, job, side, "mean", format!("{nanos}.000000"));
    for key in ["50.000000", "90.000000", "99.000000"] {
        output = percentile(&output, job, side, key, &format!("\"{key}\" : {nanos}"));
    }
    output
}

fn three_sizes() -> (Workload, String) {
    let workload = weights("8192, 20480, 28672", "1, 1, 1");
    assert_eq!(fit(&workload), Ok(()));
    let mut output = output_of(&workload);
    for (job, side, requests, block) in [
        ("read", "read", 6u128, 20_480u128),
        ("read-large", "read", 2, 28_672),
        ("write", "write", 2, 20_480),
        ("read-rate", "read", 1001, 8192),
        ("write-rate", "write", 628, 8192),
    ] {
        output = moved(&output, job, side, requests, requests * block);
    }
    output = level(&output, "read-rate", "read", 2_000_000);
    output = level(&output, "write-rate", "write", 3_000_000);
    let judged = judge(&workload, output.as_bytes());
    assert!(judged.is_ok(), "{judged:?}");
    (workload, output)
}

#[test]
fn a_splits_total_is_a_sum_of_exactly_its_requests_of_its_sizes() {
    let (workload, output) = three_sizes();
    for (job, side) in [("read-rate", "read"), ("write-rate", "write")] {
        for (requests, bytes, held) in [
            (1u128, 12_288u128, false),
            (2, 24_576, false),
            (2, 28_672, true),
            (3, 81_920, false),
            (4, 90_112, true),
            (1003, 1003 * 8192 + 5014 * 4096, false),
            (1004, 1004 * 8192 + 5014 * 4096, true),
        ] {
            let output = moved(&output, job, side, requests, bytes);
            let judged = judge(&workload, output.as_bytes());
            match held {
                true => assert!(judged.is_ok(), "{job} {requests} {bytes}: {judged:?}"),
                false => assert_eq!(
                    judged,
                    Err(Refusal::Counts(job.to_owned(), bytes, requests)),
                    "{job}: {requests} requests with {bytes} bytes"
                ),
            }
        }
    }
}

fn sums(sizes: &[u128], requests: u128) -> std::collections::BTreeSet<u128> {
    let mut sums = std::collections::BTreeSet::from([0]);
    for _ in 0..requests {
        sums = sums
            .iter()
            .flat_map(|sum| sizes.iter().map(move |size| sum + size))
            .collect();
    }
    sums
}

#[test]
fn the_judge_takes_exactly_the_totals_that_some_choice_of_three_sizes_gives() {
    let (workload, output) = three_sizes();
    for requests in 1..=6u128 {
        let given = sums(&[8192, 20_480, 28_672], requests);
        for bytes in (requests * 8192..=requests * 28_672).step_by(4096) {
            let output = moved(&output, "read-rate", "read", requests, bytes);
            let judged = judge(&workload, output.as_bytes());
            match given.contains(&bytes) {
                true => assert!(judged.is_ok(), "{requests} {bytes}: {judged:?}"),
                false => assert_eq!(
                    judged,
                    Err(Refusal::Counts("read-rate".to_owned(), bytes, requests)),
                    "{requests} requests with {bytes} bytes"
                ),
            }
        }
    }
}

#[test]
fn an_output_that_raises_both_runtimes_and_the_longest_request_alone_is_refused() {
    let stalled = 1_000_000_000_000u128;
    let long = whole(OUTPUT, "read-rate", "job_runtime", 1_000_000);
    let long = member(&long, "read-rate", "read", "runtime", 1_000_000);
    let forged = latency(&long, "read-rate", "read", "max", stalled);
    let mean = "2001015.745255";
    assert_eq!(
        refused(&forged),
        Refusal::Longest(
            "read-rate".to_owned(),
            "read",
            stalled,
            1001,
            mean.to_owned(),
            1_296_393
        )
    );
    let summed = 1001 * 2_001_015_745_255 + (stalled - 5_881_665) * 1_000_000;
    let raised = format!(
        "{}.{:06}",
        summed / 1001 / 1_000_000,
        summed / 1001 % 1_000_000
    );
    assert_eq!(raised, "1000996138.957043");
    let stall = latency(&forged, "read-rate", "read", "mean", &raised);
    let judged = judge(&made(), stall.as_bytes());
    assert!(judged.is_ok(), "a stall that the mean holds: {judged:?}");
    let workload = flushed_mixed();
    let long = whole(FLUSHED, "write-rate", "job_runtime", 1_000_000);
    let long = member(&long, "write-rate", "write", "runtime", 1_000_000);
    let forged = latency(&long, "write-rate", "sync", "max", stalled);
    let mean = "1052463.754219";
    assert_eq!(
        judge(&workload, forged.as_bytes()),
        Err(Refusal::Longest(
            "write-rate".to_owned(),
            "sync",
            stalled,
            948,
            mean.to_owned(),
            522_661
        ))
    );
    assert_eq!(
        Refusal::Longest("read".to_owned(), "read", 9, 2, "3.500000".to_owned(), 1).to_string(),
        "job read: read.lat_ns.max of 9 does not agree with its N of 2, its mean of 3.500000 and \
         its min of 1"
    );
    assert_eq!(
        Refusal::Longest("read".to_owned(), "read", 0, 0, "0.000000".to_owned(), 1).to_string(),
        "job read: read.lat_ns.N is 0, where fio writes a min, a mean and a max of 0: min of 1, \
         mean of 0.000000, max of 0"
    );
}

#[test]
fn a_latency_maximum_is_held_to_its_count_its_mean_and_its_minimum_plus_1_ns_a_sample() {
    let bound = (1001 * 2_001_015_745_255u128 - 1000 * 1_296_393_000_000) / 1_000_000 + 1001;
    assert_eq!(bound, 706_624_762);
    let met = latency(OUTPUT, "read-rate", "read", "max", bound);
    let judged = judge(&made(), met.as_bytes());
    assert!(judged.is_ok(), "the bound met: {judged:?}");
    let passed = latency(OUTPUT, "read-rate", "read", "max", bound + 1);
    let mean = "2001015.745255".to_owned();
    assert_eq!(
        refused(&passed),
        Refusal::Longest(
            "read-rate".to_owned(),
            "read",
            bound + 1,
            1001,
            mean,
            1_296_393
        )
    );
    let one = moved(OUTPUT, "write", "write", 1, 1 << 20);
    let one = level(&one, "write", "write", 3_883_008);
    assert!(judge(&made(), one.as_bytes()).is_ok(), "one sample");
    let above = latency(&one, "write", "write", "max", 3_883_009);
    assert!(judge(&made(), above.as_bytes()).is_ok(), "1 ns above it");
    let beyond = latency(&one, "write", "write", "max", 3_883_010);
    let mean = "3883008.000000".to_owned();
    assert_eq!(
        refused(&beyond),
        Refusal::Longest("write".to_owned(), "write", 3_883_010, 1, mean, 3_883_008)
    );
}

#[test]
fn a_latency_summary_whose_minimum_mean_and_maximum_are_out_of_order_is_refused() {
    let read = |max: u128, mean: &str, min: u128| {
        Refusal::Longest("read".to_owned(), "read", max, 6, mean.to_owned(), min)
    };
    for max in [0u128, 1_439_564] {
        let lowered = latency(OUTPUT, "read", "read", "max", max);
        assert_eq!(
            refused(&lowered),
            read(max, "1673123.833333", 1_439_565),
            "a maximum of {max} below the minimum"
        );
    }
    let level = level(OUTPUT, "read", "read", 2_000_000);
    for (mean, held) in [
        ("2000000.000000", true),
        ("1999999.000000", true),
        ("1999998.999999", false),
        ("1999998.000000", false),
        ("2000001.000000", true),
        ("2000001.000001", false),
        ("2000002.000000", false),
    ] {
        let output = latency(&level, "read", "read", "mean", mean);
        let judged = judge(&made(), output.as_bytes());
        match held {
            true => assert!(judged.is_ok(), "a mean of {mean}: {judged:?}"),
            false => assert_eq!(judged, Err(read(2_000_000, mean, 2_000_000))),
        }
    }
    let under = latency(&level, "read", "read", "max", 1_999_999);
    assert_eq!(
        refused(&under),
        read(1_999_999, "2000000.000000", 2_000_000),
        "a maximum 1 ns below the minimum and the mean"
    );
    let workload = flushed_mixed();
    let lowered = latency(FLUSHED, "write-rate", "sync", "max", 522_660);
    let mean = "1052463.754219".to_owned();
    assert_eq!(
        judge(&workload, lowered.as_bytes()),
        Err(Refusal::Longest(
            "write-rate".to_owned(),
            "sync",
            522_660,
            948,
            mean,
            522_661
        )),
        "a maximum 1 ns below the minimum"
    );
}

#[test]
fn a_latency_object_of_no_sample_holds_a_minimum_a_mean_and_a_maximum_of_0() {
    let workload = flushed_mixed();
    let one = moved(FLUSHED, "write-rate", "write", 1, 12_288);
    let one = level(&one, "write-rate", "write", 1_000_000);
    let unsynced = member(&one, "write-rate", "sync", "total_ios", 0);
    let unsynced = latency(&unsynced, "write-rate", "sync", "N", 0);
    let stale = "1052463.754219";
    let refusal = |max: u128, mean: &str, min: u128| {
        let job = "write-rate".to_owned();
        Err(Refusal::Longest(job, "sync", max, 0, mean.to_owned(), min))
    };
    assert_eq!(
        judge(&workload, unsynced.as_bytes()),
        refusal(9_987_169, stale, 522_661)
    );
    let cleared = latency(&unsynced, "write-rate", "sync", "max", 0);
    assert_eq!(
        judge(&workload, cleared.as_bytes()),
        refusal(0, stale, 522_661),
        "a minimum and a mean above 0"
    );
    let no_minimum = latency(&cleared, "write-rate", "sync", "min", 0);
    assert_eq!(
        judge(&workload, no_minimum.as_bytes()),
        refusal(0, stale, 0),
        "a mean above 0"
    );
    let no_mean = latency(&cleared, "write-rate", "sync", "mean", "0.000000");
    assert_eq!(
        judge(&workload, no_mean.as_bytes()),
        refusal(0, "0.000000", 522_661),
        "a minimum above 0"
    );
    let least = latency(&no_minimum, "write-rate", "sync", "mean", "0.000001");
    assert_eq!(
        judge(&workload, least.as_bytes()),
        refusal(0, "0.000001", 0),
        "the least mean above 0"
    );
    let empty = latency(&no_minimum, "write-rate", "sync", "mean", "0.000000");
    let judged = judge(&workload, empty.as_bytes());
    assert!(judged.is_ok(), "one write with no sync: {judged:?}");
    let longest = latency(&empty, "write-rate", "sync", "max", 1);
    assert_eq!(
        judge(&workload, longest.as_bytes()),
        refusal(1, "0.000000", 0),
        "a maximum of 1 ns alone above 0"
    );
}

#[test]
fn a_driven_side_of_no_sample_holds_a_minimum_a_mean_and_a_maximum_of_0() {
    let idle = member(OUTPUT, "read-rate", "read", "total_ios", 0);
    let idle = member(&idle, "read-rate", "read", "io_bytes", 0);
    let idle = latency(&idle, "read-rate", "read", "N", 0);
    let job = || "read-rate".to_owned();
    assert_eq!(
        refused(&idle),
        Refusal::Longest(
            job(),
            "read",
            5_881_665,
            0,
            "2001015.745255".to_owned(),
            1_296_393
        ),
        "the summary of 1,001 samples left under an N of 0"
    );
    let cleared = latency(&idle, "read-rate", "read", "max", 0);
    let cleared = latency(&cleared, "read-rate", "read", "min", 0);
    for (min, mean, max) in [
        (1u128, "0.000000", 0u128),
        (0, "0.000001", 0),
        (0, "0.000000", 1),
    ] {
        let output = latency(&cleared, "read-rate", "read", "min", min);
        let output = latency(&output, "read-rate", "read", "mean", mean);
        let output = latency(&output, "read-rate", "read", "max", max);
        assert_eq!(
            refused(&output),
            Refusal::Longest(job(), "read", max, 0, mean.to_owned(), min),
            "a mean of {mean} and a maximum of {max}"
        );
    }
    let zeros = latency(&cleared, "read-rate", "read", "mean", "0.000000");
    assert_eq!(
        refused(&zeros),
        Refusal::NoBytes(job()),
        "a summary of zeros passes the rule and the side then holds no request"
    );
}

#[test]
fn a_latency_mean_in_another_form_than_six_decimals_is_refused_with_its_path() {
    let path = Refusal::Shape("output.jobs[4].read.lat_ns.mean".to_owned());
    for form in [
        "2001015",
        "2001015.74525",
        "2001015.7452550",
        "2001015.745255e0",
        "2.001015745255e6",
        "-2001015.745255",
        "\"2001015.745255\"",
        "null",
    ] {
        let output = latency(OUTPUT, "read-rate", "read", "mean", form);
        assert_eq!(refused(&output), path, "{form}");
    }
    let whole = u128::MAX;
    for (mean, held) in [
        (format!("{}.000000", whole / 1_000_000), false),
        (format!("{whole}.000000"), false),
        (format!("{whole}0.000000"), false),
        ("5881665.000000".to_owned(), true),
    ] {
        let output = latency(OUTPUT, "read-rate", "read", "mean", &mean);
        let judged = judge(&made(), output.as_bytes());
        let refusal = Refusal::Longest(
            "read-rate".to_owned(),
            "read",
            5_881_665,
            1001,
            mean,
            1_296_393,
        );
        match held {
            true => assert!(judged.is_ok(), "{judged:?}"),
            false => assert_eq!(judged, Err(refusal)),
        }
    }
}

#[test]
fn the_fewest_terms_of_a_split_agree_with_every_choice_of_its_sizes() {
    let blocks: Vec<u128> = (1..=10).map(|block| block * 4096).collect();
    let mut splits = 0;
    for chosen in 0u32..1 << blocks.len() {
        if !(3..=5).contains(&chosen.count_ones()) {
            continue;
        }
        splits += 1;
        let sizes: Vec<u128> = (0..blocks.len())
            .filter(|at| chosen >> at & 1 == 1)
            .map(|at| blocks[at])
            .collect();
        let split: Vec<(u128, u128)> = sizes.iter().map(|&size| (size, 1)).collect();
        let spread = super::spread(&split);
        let last = 3 * spread.reach() + 2 * spread.terms[spread.terms.len() - 1];
        let whole = super::table(&spread.terms, last).expect("the table is reserved");
        let reach = &whole[..=spread.reach() as usize];
        for requests in 0..=6u128 {
            let given = sums(&sizes, requests);
            for bytes in (0..=requests * sizes[sizes.len() - 1] + 4096).step_by(2048) {
                let rest = spread.sum(requests, bytes).map(|sum| spread.parts(sum).1);
                let own = &whole[..=rest.unwrap_or(0) as usize];
                for counts in [own, reach, &whole[..]] {
                    assert_eq!(
                        spread.gives(requests, bytes, counts),
                        given.contains(&bytes),
                        "{sizes:?}: {requests} requests with {bytes} bytes"
                    );
                }
            }
        }
        for (sum, &count) in whole.iter().enumerate() {
            let fewest = (count != super::UNREACHED).then_some(u128::from(count));
            assert_eq!(
                spread.fewest(sum as u128, reach),
                fewest,
                "{sizes:?}: {sum}"
            );
            let rest = spread.parts(sum as u128).1 as usize;
            assert_eq!(spread.fewest(sum as u128, &whole[..rest]), None);
        }
    }
    assert_eq!(splits, 120 + 210 + 252);
}

#[test]
fn a_split_of_two_sizes_takes_every_total_on_its_step_inside_its_range() {
    let workload = weights("8192, 24576", "1, 1");
    assert_eq!(fit(&workload), Ok(()));
    let mut output = output_of(&workload);
    for (job, side, requests, block) in [
        ("read", "read", 6u128, 16_384u128),
        ("read-large", "read", 4, 24_576),
        ("write", "write", 2, 16_384),
        ("read-rate", "read", 1001, 8192),
        ("write-rate", "write", 628, 8192),
    ] {
        output = moved(&output, job, side, requests, requests * block);
    }
    output = level(&output, "read-rate", "read", 2_000_000);
    for requests in 1..=6u128 {
        for larger in 0..=requests {
            let bytes = requests * 8192 + larger * 16_384;
            let output = moved(&output, "read-rate", "read", requests, bytes);
            let judged = judge(&workload, output.as_bytes());
            assert!(judged.is_ok(), "{requests} {bytes}: {judged:?}");
        }
        for bytes in [requests * 8192 + 8192, requests * 24_576 + 16_384] {
            let output = moved(&output, "read-rate", "read", requests, bytes);
            assert_eq!(
                judge(&workload, output.as_bytes()),
                Err(Refusal::Counts("read-rate".to_owned(), bytes, requests))
            );
        }
    }
    let apart = sized(1 << 25, "4096, 1073741824", "1, 1");
    assert_eq!(fit(&apart), Ok(()));
    let spread = super::spread(&split(&apart));
    assert_eq!((spread.reach(), spread.entries()), (0, 1));
    let larger = (1u128 << 30) - 4096;
    assert_eq!(super::table(&spread.terms, 0), Ok(vec![0]));
    assert!(spread.gives(3, 3 * 4096 + 2 * larger, &[0]));
    assert!(!spread.gives(3, 3 * 4096 + 4 * larger, &[0]));
    assert!(!spread.gives(3, 3 * 4096 + larger / 2, &[0]));
}

#[test]
fn a_split_of_three_sizes_whose_table_passes_4194304_entries_is_refused_by_both_words() {
    let held = sized(2048, "4096, 8388608, 8400896", "1, 1, 1");
    assert_eq!(fit(&held), Ok(()));
    let spread = super::spread(&split(&held));
    assert_eq!(spread.terms, [2047, 2050]);
    assert_eq!(spread.entries(), 4_194_304);
    let edge = sized(2048, "4096, 8392704, 8396800", "1, 1, 1");
    let spread = super::spread(&split(&edge));
    assert_eq!(spread.terms, [2048, 2049]);
    assert_eq!(spread.entries(), 4_194_305);
    let reason = "sizes: the largest size of the split stands 2049 steps of 4096 bytes above the \
                  least and the second largest 2048 steps, so the check of a byte total takes a \
                  table of 4194305 entries, above 4194304";
    assert_eq!(fit(&edge), Err(Refusal::Unfit(reason.to_owned())));
    assert_eq!(job_file(&edge), Err(Refusal::Unfit(reason.to_owned())));
    assert_eq!(
        judge(&edge, OUTPUT.as_bytes()),
        Err(Refusal::Unfit(reason.to_owned()))
    );
    for sizes in ["8192, 15743, 241011, 8076", "8240, 15791, 241059, 8076"] {
        let trial = weights(sizes, "1, 1, 1, 1");
        assert_eq!(fit(&trial), Ok(()), "{sizes}");
        assert_eq!(super::spread(&split(&trial)).reach(), 112, "{sizes}");
    }
}

#[test]
fn the_four_split_jobs_of_an_output_read_one_table_as_each_would_read_its_own() {
    let (workload, output) = three_sizes();
    let spread = super::spread(&split(&workload));
    assert_eq!((spread.terms.clone(), spread.reach()), (vec![3, 5], 12));
    let jobs = [
        ("read", "read"),
        ("write", "write"),
        ("read-rate", "read"),
        ("write-rate", "write"),
    ];
    let mut verdicts = 0;
    for (deep, deep_side) in [jobs[2], jobs[3]] {
        for steps in [0u128, 8, 12] {
            let held = moved(&output, deep, deep_side, 4, 4 * 8192 + steps * 4096);
            for (job, side) in jobs.into_iter().filter(|(job, _)| *job != deep) {
                for requests in 1..=4u128 {
                    for bytes in (requests * 8192..=requests * 28_672).step_by(4096) {
                        let sum = spread.sum(requests, bytes).expect("a total on the step");
                        let own = super::table(&spread.terms, spread.parts(sum).1);
                        let own = own.expect("the table is reserved");
                        let output = moved(&held, job, side, requests, bytes);
                        let counted = Err(Refusal::Counts(job.to_owned(), bytes, requests));
                        let judged = judge(&workload, output.as_bytes());
                        assert_eq!(
                            judged == counted,
                            !spread.gives(requests, bytes, &own),
                            "{job} with {requests} requests and {bytes} bytes beside {deep} at \
                             {steps} steps: {judged:?}"
                        );
                        verdicts += 1;
                    }
                }
            }
        }
    }
    assert_eq!(verdicts, 2 * 3 * 3 * (6 + 11 + 16 + 21));
}

#[test]
fn a_runtime_stretched_to_the_widest_maximum_its_latency_summary_allows_is_judged() {
    let bound = 706_624_762u128;
    let widest = latency(OUTPUT, "read-rate", "read", "max", bound);
    for (total, held) in [(1716u128, true), (1717, false)] {
        let output = whole(&widest, "read-rate", "job_runtime", total);
        let output = member(&output, "read-rate", "read", "runtime", total);
        let judged = judge(&made(), output.as_bytes());
        match held {
            false => assert_eq!(
                judged,
                Err(Refusal::Overtime("read-rate".to_owned())),
                "{total} ms"
            ),
            true => {
                let verdict = judged.expect("the stretched runtime is judged");
                let rate = verdict
                    .lines()
                    .iter()
                    .find(|line| line.name() == "raw-read-rate")
                    .expect("the read rate");
                assert_eq!(rate.value(), 611_669_333, "{total} ms");
            }
        }
    }
    let recorded = judge(&made(), OUTPUT.as_bytes()).expect("the recorded output is judged");
    let rate = recorded
        .lines()
        .iter()
        .find(|line| line.name() == "raw-read-rate")
        .expect("the read rate");
    assert_eq!(rate.value(), 1_046_485_120);
    let beyond = latency(&widest, "read-rate", "read", "max", bound + 1);
    let beyond = whole(&beyond, "read-rate", "job_runtime", 1716);
    let beyond = member(&beyond, "read-rate", "read", "runtime", 1716);
    let mean = "2001015.745255".to_owned();
    assert_eq!(
        refused(&beyond),
        Refusal::Longest(
            "read-rate".to_owned(),
            "read",
            bound + 1,
            1001,
            mean,
            1_296_393
        )
    );
}

#[test]
fn a_split_of_one_size_takes_its_requests_times_that_size_alone() {
    let one = super::spread(&split(&made()));
    assert_eq!((one.least, one.largest, one.step), (1 << 20, 1 << 20, 0));
    assert!(one.terms.is_empty());
    assert_eq!((one.reach(), one.entries()), (0, 1));
    let counts = super::table(&one.terms, 1).expect("the table is reserved");
    assert_eq!(counts, [0, super::UNREACHED]);
    assert_eq!(one.fewest(0, &counts), Some(0));
    assert_eq!(one.fewest(1, &counts), None);
    assert_eq!(one.sum(3, 3 << 20), Some(0));
    assert!(one.gives(3, 3 << 20, &counts));
    for bytes in [0, (3 << 20) - 4096, (3 << 20) + 4096, 4 << 20] {
        assert_eq!(one.sum(3, bytes), None, "{bytes}");
        assert!(!one.gives(3, bytes, &counts), "{bytes}");
    }
}

#[test]
fn a_table_of_fewest_terms_that_is_not_reserved_is_named_with_its_entries() {
    let entries = u128::from(u64::MAX) + 1;
    assert_eq!(super::table(&[1], entries - 1), Err(entries));
    let entries = isize::MAX as u128 / 4 + 2;
    assert_eq!(super::table(&[1], entries - 1), Err(entries));
    let wide = super::Spread {
        least: 4096,
        largest: 4096 * ((1 << 31) + 2),
        step: 4096,
        terms: vec![1 << 31, (1 << 31) + 1],
    };
    assert_eq!(wide.reach(), 1 << 62);
    let sum = wide.sum(1 << 40, (4096 << 40) + (4096 << 62));
    assert_eq!(sum, Some(1 << 62));
    assert_eq!(wide.parts(1 << 62), (0, 1 << 62));
    assert_eq!(super::table(&wide.terms, 1 << 62), Err((1 << 62) + 1));
    assert_eq!(
        Refusal::Table(4_194_304).to_string(),
        "jobs: no memory for the 4194304 entries that the check of the splits' byte totals takes"
    );
}

const SHAPE: &str = include_str!("../../tests/measure/shape.json");
const DEVICES: &str = include_str!("../../tests/measure/devices.txt");
const SHAPED: &str = include_str!("../../tests/measure/fio-shape.json");
const MIB: u128 = 1 << 20;

fn shape_of(from: &str, to: &str) -> Shape {
    assert_eq!(SHAPE.matches(from).count(), 1, "{from} stands once");
    Shape::read(SHAPE.replacen(from, to, 1).as_bytes()).expect("the changed shape reads")
}

fn shape() -> Shape {
    shape_of("{", "{")
}

fn devices() -> Devices {
    Devices::read(DEVICES.as_bytes()).expect("the devices file reads")
}

fn shape_refused(output: &str) -> Refusal {
    let judged = shape_judge(&made(), &shape(), &devices(), None, output.as_bytes());
    judged.expect_err("the output is refused")
}

#[test]
fn a_devices_file_reads_its_names_in_order_and_refuses_every_other_form() {
    assert_eq!(devices().names(), ["stand-in-0", "stand-in\\:1"]);
    let most: String = (0..DEVICES_MAX).map(|at| format!("/dev/d{at}\n")).collect();
    let read = Devices::read(most.as_bytes()).expect("64 names read");
    assert_eq!(read.names().len(), DEVICES_MAX);
    assert_eq!(read.names()[63], "/dev/d63");
    let past = format!("{most}/dev/d64\n");
    let cases: [(&[u8], &str); 21] = [
        (b"", "holds no name"),
        (b"\xef\xbb\xbf/dev/a\n", "begins with a byte order mark"),
        (b"\xef\xbb\xbf", "begins with a byte order mark"),
        (b"\xef\xbb\xbf\n", "begins with a byte order mark"),
        (
            b"\xef\xbb\xbf/dev/a\n/dev/b\n",
            "begins with a byte order mark",
        ),
        (
            b"/dev/a\n\xef\xbb\xbf/dev/b\n",
            "line 2: holds a byte order mark",
        ),
        (b"/dev/\xef\xbb\xbfa\n", "line 1: holds a byte order mark"),
        (b"/dev/a\r\n", "line 1: \"/dev/a\\r\" names no one device"),
        (b"/dev/a${N}\n", "line 1: \"/dev/a${N}\" holds a $"),
        (b"/dev/a$b\n", "line 1: \"/dev/a$b\" holds a $"),
        (
            b"/dev/a\n/dev/b\n/dev/a\n",
            "line 3: \"/dev/a\" repeats a name",
        ),
        (b"/dev/a", "its last line ends with no line feed"),
        (b"/dev/a\n/dev/b", "its last line ends with no line feed"),
        (b"/dev/a\n/dev/a\n", "line 2: \"/dev/a\" repeats a name"),
        (b"\n", "line 1: \"\" names no one device"),
        (b"/dev/a\n\n", "line 2: \"\" names no one device"),
        (b"/dev/a:b\n", "line 1: \"/dev/a:b\" names no one device"),
        (b" /dev/a\n", "line 1: \" /dev/a\" names no one device"),
        (b"-\n", "line 1: \"-\" names no one device"),
        (b"/dev/a#\n", "line 1: \"/dev/a#\" names no one device"),
        (b"/dev/\xff\n", "is not UTF-8"),
    ];
    for (bytes, reason) in cases {
        let refusal = Devices::read(bytes).expect_err("the file is refused");
        assert_eq!(refusal, Refusal::Listed(reason.to_owned()), "{bytes:?}");
    }
    let refusal = Devices::read(past.as_bytes()).expect_err("65 names are refused");
    assert_eq!(refusal.to_string(), "holds more than 64 names");
    let longest = format!("/{}\n", "a".repeat(4094));
    let read = Devices::read(longest.as_bytes()).expect("a name of 4095 bytes reads");
    assert_eq!(read.names()[0].len(), 4095);
    let escaped = format!("/dev/a\n/{}a\n", "\\:".repeat(2047));
    let long = format!("/dev/a\n/{}\n", "a".repeat(4095));
    for text in [escaped, long] {
        let refusal = Devices::read(text.as_bytes()).expect_err("4096 bytes are refused");
        assert_eq!(refusal.to_string(), "line 2: is above 4095 bytes");
    }
    let wide = format!("/{}", "\u{e9}".repeat(2047));
    assert_eq!(wide.len(), 4095);
    let read = Devices::read(format!("{wide}\n").as_bytes()).expect("4095 bytes read");
    assert_eq!(read.names(), [wide.as_str()]);
    for more in ["a", "$"] {
        let text = format!("{wide}{more}\n");
        let refusal = Devices::read(text.as_bytes()).expect_err("4096 bytes are refused");
        assert_eq!(refusal.to_string(), "line 1: is above 4095 bytes", "{more}");
    }
    let kept = [
        "/dev/a", "/dev/A", "./a", "a/../b", "/dev/a/", "//dev//a", "a b", "a.", "~a",
    ];
    let listed: String = kept.iter().map(|name| format!("{name}\n")).collect();
    let read = Devices::read(listed.as_bytes()).expect("each name reads");
    assert_eq!(read.names(), kept);
}

#[test]
fn the_shape_judge_reads_past_no_unaligned_notice_ahead_of_the_json() {
    let judged = shape_judge(&made(), &shape(), &devices(), None, SHAPED.as_bytes());
    assert!(judged.is_ok(), "{judged:?}");
    for count in 1..=6 {
        let noted = format!("{}{SHAPED}", NOTICE.repeat(count));
        let refusal = shape_refused(&noted);
        assert!(
            matches!(refusal, Refusal::Unreadable(_)),
            "{count}: {refusal:?}"
        );
    }
}

#[test]
fn both_words_refuse_a_shape_or_workload_the_raw_mode_at_a_shape_cannot_run() {
    let flushed = workload_with(&[("\"raw_flush\": false", "\"raw_flush\": true")]);
    let cases = [
        (
            made(),
            shape_of("8192", "6000"),
            "buffer_bytes of 6000 is no positive multiple",
        ),
        (
            made(),
            shape_of("8192", "0"),
            "buffer_bytes of 0 is no positive multiple",
        ),
        (
            made(),
            shape_of("8192", "2147483648"),
            "above the block limit of 2147418112",
        ),
        (
            made(),
            shape_of("8192", "6144"),
            "buffer_bytes of 6144 is no positive multiple",
        ),
        (
            made(),
            shape_of("8192", "1073745920"),
            "writes of 1073745920 bytes leave a remainder of the span of 1073741824 bytes",
        ),
        (
            made(),
            shape_of("8192", "12288"),
            "writes of 12288 bytes leave a remainder of the span of 1073741824 bytes",
        ),
        (
            made(),
            shape_of("\"read_commands\": 3", "\"read_commands\": 0"),
            "read_commands is 0",
        ),
        (
            made(),
            shape_of("\"read_commands\": 3", "\"read_commands\": 5"),
            "table_depth of 5 less 5 read_commands leaves a write depth below 1",
        ),
        (
            made(),
            shape_of("\"read_commands\": 3", "\"read_commands\": 6"),
            "table_depth of 5 less 6 read_commands leaves a write depth below 1",
        ),
        (
            made(),
            shape_of("\"read_commands\": 3", "\"read_commands\": 65539"),
            "table_depth of 5 less 65539 read_commands leaves a write depth below 1",
        ),
        (
            made(),
            shape_of("\"read_commands\": 3", "\"read_commands\": 4294967295"),
            "table_depth of 5 less 4294967295 read_commands leaves a write depth below 1",
        ),
        (flushed, shape(), "raw_flush is true"),
    ];
    for (workload, shape, reason) in cases {
        let Err(Refusal::Unfit(text)) = shape_fit(&workload, &shape) else {
            panic!("{reason}: the pair is admitted");
        };
        assert!(text.contains(reason), "{reason}: {text}");
        let printed = shape_job_file(&workload, &shape, &devices());
        assert_eq!(printed, Err(Refusal::Unfit(text.clone())), "{reason}");
        let judged = shape_judge(&workload, &shape, &devices(), None, SHAPED.as_bytes());
        assert_eq!(judged, Err(Refusal::Unfit(text)), "{reason}");
    }
    let least = shape_of("\"read_commands\": 3", "\"read_commands\": 4");
    assert_eq!(shape_fit(&made(), &least), Ok(()));
    assert_eq!(shape_fit(&made(), &shape_of("8192", "1073741824")), Ok(()));
    let wide = workload_with(&[("\"volume_gib\": 1", "\"volume_gib\": 32767")]);
    assert_eq!(shape_fit(&wide, &shape_of("8192", "2147418112")), Ok(()));
    let Err(Refusal::Unfit(text)) = shape_fit(&wide, &shape_of("8192", "2147422208")) else {
        panic!("a block above the block limit and below the span is admitted");
    };
    assert!(
        text.starts_with("shape: buffer_bytes of 2147422208 is above"),
        "{text}"
    );
    let most = workload_with(&[("\"volume_gib\": 1", "\"volume_gib\": 8589934591")]);
    assert_eq!(shape_fit(&most, &shape()), Ok(()));
    let past = workload_with(&[("\"volume_gib\": 1", "\"volume_gib\": 8589934592")]);
    let Err(Refusal::Unfit(text)) = shape_fit(&past, &shape()) else {
        panic!("a span above the largest size fio reads is admitted");
    };
    assert!(
        text.starts_with("sizes: the span of 9223372036854775808 bytes is above"),
        "{text}"
    );
}

/// `sections` reads a job file's text into each job's name and its options in order.
fn sections(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut jobs: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        match line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            Some(name) => jobs.push((name.to_owned(), Vec::new())),
            None => {
                let (key, value) = line.split_once('=').expect("an option line");
                let job = jobs.last_mut().expect("an option inside a job");
                job.1.push((key.to_owned(), value.to_owned()));
            }
        }
    }
    jobs
}

#[test]
fn each_job_at_a_shape_holds_its_section_s_block_and_depth_its_device_and_both_digests() {
    let text = shape_job_file(&made(), &shape(), &devices()).expect("the job file derives");
    let jobs = sections(&text);
    let names: Vec<&str> = jobs.iter().map(|job| job.0.as_str()).collect();
    let order = [
        "prefill-0",
        "prefill-1",
        "read-rate-0",
        "read-rate-1",
        "write-rate-0",
    ];
    assert_eq!(names, [&order[..], &["write-rate-1"]].concat());
    let stamp = format!(
        "workload_sha256={} shape_sha256={}",
        made().sha256(),
        shape().sha256()
    );
    let common = [
        ("direct", "1"),
        ("allow_file_create", "0"),
        ("create_on_open", "1"),
        ("ioengine", "libaio"),
        ("lat_percentiles", "1"),
        ("clat_percentiles", "0"),
        ("percentile_list", "50:90:99"),
    ];
    for (at, (name, options)) in jobs.iter().enumerate() {
        let device = devices().names()[at % 2].clone();
        let value = |key: &str| {
            let found = options.iter().filter(|(name, _)| name == key);
            let values: Vec<&str> = found.map(|(_, value)| value.as_str()).collect();
            values.join(",")
        };
        let first = at % 2 == 0;
        assert_eq!(value("stonewall"), if first { "1" } else { "" }, "{name}");
        assert_eq!(
            options.first().map(|option| option.0 == "stonewall"),
            Some(first)
        );
        assert_eq!(value("description"), stamp, "{name}");
        assert_eq!(
            options.last(),
            Some(&("filename".to_owned(), device.clone()))
        );
        for (key, given) in common {
            assert_eq!(value(key), given, "{name} {key}");
        }
        let (rw, bs, depth) = match at / 2 {
            0 => ("write", "1048576", ""),
            1 => ("randread", "8192", "3"),
            _ => ("write", "8192", "2"),
        };
        assert_eq!(
            (value("rw"), value("bs")),
            (rw.to_owned(), bs.to_owned()),
            "{name}"
        );
        assert_eq!(value("iodepth"), depth, "{name}");
        let timed = at >= 2;
        assert_eq!(value("runtime"), if timed { "1" } else { "" }, "{name}");
        assert_eq!(value("time_based"), if timed { "1" } else { "" }, "{name}");
        assert_eq!(value("bwavgtime"), if timed { "100" } else { "" }, "{name}");
        let random = if rw == "randread" { "1" } else { "" };
        assert_eq!(value("norandommap"), random, "{name}");
        assert_eq!(value("random_generator"), "", "{name}");
        let keys =
            11 + usize::from(first) + if timed { 3 } else { 0 } + usize::from(!depth.is_empty());
        assert_eq!(options.len(), keys + random.len(), "{name}: {options:?}");
    }
    for (gib, generators) in [("4294967295", 0), ("4294967296", 2)] {
        let wide = workload_with(&[("\"volume_gib\": 1", &format!("\"volume_gib\": {gib}"))]);
        let shape = shape_of("8192", "1073741824");
        let text = shape_job_file(&wide, &shape, &devices()).expect("derives");
        let found = text.matches("random_generator=tausworthe64\n").count();
        assert_eq!(found, generators, "{gib}");
        assert_eq!(text.matches("\nbs=1073741824\n").count(), 4, "{gib}");
    }
    for (reads, table, writes, seconds, window) in [
        ("4", "11", "7", "9", "900"),
        ("300", "65535", "65235", "86400", "8640000"),
        ("65534", "65535", "1", "300", "30000"),
    ] {
        let saturation = format!("\"saturation_s\": {seconds}");
        let lasting = workload_with(&[("\"saturation_s\": 1", &saturation)]);
        let commands = format!("\"read_commands\": {reads}");
        let deep = SHAPE.replacen("\"read_commands\": 3", &commands, 1);
        let depth = format!("\"table_depth\": {table}");
        let deep = deep.replacen("\"table_depth\": 5", &depth, 1);
        let deep = Shape::read(deep.as_bytes()).expect("the deeper shape reads");
        let text = shape_job_file(&lasting, &deep, &devices()).expect("derives");
        assert_eq!(sections(&text).len(), 6);
        for (at, (name, options)) in sections(&text).iter().enumerate() {
            let value = |key: &str| {
                options
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|o| &o.1[..])
            };
            let (depth, seconds, window) = match at / 2 {
                0 => (None, None, None),
                1 => (Some(reads), Some(seconds), Some(window)),
                _ => (Some(writes), Some(seconds), Some(window)),
            };
            assert_eq!(value("iodepth"), depth, "{name}");
            assert_eq!(value("runtime"), seconds, "{name}");
            assert_eq!(value("bwavgtime"), window, "{name}");
            let block = if at < 2 { "1048576" } else { "8192" };
            assert_eq!(value("bs"), Some(block), "{name}");
        }
    }
    let one = Devices::read(b"/dev/one\n").expect("one name reads");
    let one = sections(&shape_job_file(&made(), &shape(), &one).expect("derives"));
    assert_eq!(one.len(), 3);
    assert!(one.iter().all(|(_, options)| options[0].0 == "stonewall"));
    for count in [3, DEVICES_MAX] {
        let listed: String = (0..count).map(|at| format!("/dev/d{at}\n")).collect();
        let many = Devices::read(listed.as_bytes()).expect("the names read");
        let jobs = sections(&shape_job_file(&made(), &shape(), &many).expect("derives"));
        assert_eq!(jobs.len(), 3 * count);
        for (at, (name, options)) in jobs.iter().enumerate() {
            let section = ["prefill", "read-rate", "write-rate"][at / count];
            let device = at % count;
            assert_eq!(*name, format!("{section}-{device}"));
            let walls = options.iter().filter(|option| option.0 == "stonewall");
            assert_eq!(walls.count(), usize::from(device == 0), "{name}");
            let filename = ("filename".to_owned(), format!("/dev/d{device}"));
            assert_eq!(options.last(), Some(&filename), "{name}");
        }
    }
}

fn picked(output: &str, kept: &[usize]) -> String {
    let starts: Vec<usize> = output
        .match_indices("    {\n      \"jobname\"")
        .map(|(at, _)| at)
        .collect();
    let end = output
        .rfind("\n  ],\n  \"disk_util\"")
        .expect("the end of the jobs");
    let object = |at: usize| {
        let stop = starts.get(at + 1).copied().unwrap_or(end);
        output[starts[at]..stop].trim_end().trim_end_matches(',')
    };
    let jobs: Vec<&str> = kept.iter().map(|&at| object(at)).collect();
    format!(
        "{}{}{}",
        &output[..starts[0]],
        jobs.join(",\n"),
        &output[end..]
    )
}

/// The search for `from` starts at the job's `jobname` member and runs to the end of the output,
/// so `from` must stand in that job's own object.
fn within(output: &str, job: &str, from: &str, to: &str) -> String {
    let at = output
        .find(&format!("\"jobname\" : \"{job}\""))
        .expect("the job stands");
    let found = at + output[at..].find(from).expect("the text stands in the job");
    format!("{}{to}{}", &output[..found], &output[found + from.len()..])
}

/// `field` reads a whole number of one job's side in a parsed fio output.
fn field(root: &Value, job: &str, side: &str, key: &str) -> u128 {
    let find = |value: &Value, key: &str| -> Value {
        let Value::Object(members) = value else {
            panic!("{key}: no object");
        };
        let found = members.iter().find(|(name, _)| name == key);
        found.unwrap_or_else(|| panic!("{key} stands")).1.clone()
    };
    let Value::Array(jobs) = find(root, "jobs") else {
        panic!("jobs is an array");
    };
    let named = |value: &&Value| find(value, "jobname") == Value::Text(job.to_owned());
    let reported = jobs.iter().find(named).expect("the job stands");
    match find(&find(reported, side), key) {
        Value::Integer(value) => u128::from(value),
        other => panic!("{job} {side} {key}: {other:?}"),
    }
}

#[test]
fn each_summed_line_is_the_sum_of_its_devices_rates_and_each_note_names_its_device() {
    let verdict = shape_judge(&made(), &shape(), &devices(), None, SHAPED.as_bytes())
        .expect("the recorded output is judged");
    let root = parse(SHAPED.as_bytes()).expect("the output parses");
    let lines = verdict.lines();
    assert_eq!(lines.len(), 2);
    let mut notes = Vec::new();
    for (line, (section, side)) in lines
        .iter()
        .zip([("read-rate", "read"), ("write-rate", "write")])
    {
        assert_eq!(line.name(), format!("raw-shape-{section}"));
        let (mut value, mut low, mut high) = (0, 0, 0);
        for (at, device) in devices().names().iter().enumerate() {
            let job = format!("{section}-{at}");
            let figure = |key| field(&root, &job, side, key);
            let rate = figure("io_bytes") * 1000 / figure("runtime");
            value += rate;
            low += figure("bw_min") * 1024;
            high += figure("bw_max") * 1024;
            notes.push(format!("job {job} on {device:?}: {rate} bytes a second"));
        }
        assert!(value > 0, "{section}");
        let widened = (low.min(value), high.max(value));
        assert_eq!(
            (line.value(), line.low(), line.high()),
            (value, widened.0, widened.1)
        );
    }
    assert_eq!(verdict.notes(), notes);
    assert_eq!(verdict.kind(), "made");
    let narrow = member(SHAPED, "read-rate-0", "read", "bw_min", 41000);
    let narrow = member(&narrow, "read-rate-0", "read", "bw_max", 41000);
    let judged =
        shape_judge(&made(), &shape(), &devices(), None, narrow.as_bytes()).expect("judged");
    let read = &judged.lines()[0];
    assert_eq!(
        (read.value(), read.low(), read.high()),
        (84849805, 84254720, 84849805)
    );
    let mut wide = SHAPED.to_owned();
    for job in ["read-rate-0", "read-rate-1"] {
        wide = member(&wide, job, "read", "bw_min", 42000);
        wide = member(&wide, job, "read", "bw_max", 42000);
    }
    let judged = shape_judge(&made(), &shape(), &devices(), None, wide.as_bytes()).expect("judged");
    let read = &judged.lines()[0];
    assert_eq!(
        (read.value(), read.low(), read.high()),
        (84849805, 84849805, 86016000)
    );
    let slow = member(SHAPED, "read-rate-1", "read", "runtime", 991);
    let slow = member(&slow, "write-rate-1", "write", "runtime", 991);
    let judged = shape_judge(&made(), &shape(), &devices(), None, slow.as_bytes()).expect("judged");
    let values: Vec<u128> = judged.lines().iter().map(|line| line.value()).collect();
    assert_eq!(values, [42408535 + 42869537, 18020763 + 18202607]);
    let note = "job read-rate-1 on \"stand-in\\\\:1\": 42869537 bytes a second";
    assert_eq!(judged.notes()[1], note);
    let note = "job write-rate-1 on \"stand-in\\\\:1\": 18202607 bytes a second";
    assert_eq!(judged.notes()[3], note);
    let one = Devices::read(b"stand-in-0\n").expect("one name reads");
    let alone = picked(SHAPED, &[0, 2, 4]);
    let judged = shape_judge(&made(), &shape(), &one, None, alone.as_bytes()).expect("judged");
    let mut expected = Vec::new();
    for (section, side) in [("read-rate", "read"), ("write-rate", "write")] {
        let figure = |key| field(&root, &format!("{section}-0"), side, key);
        let rate = figure("io_bytes") * 1000 / figure("runtime");
        let window = (figure("bw_min") * 1024, figure("bw_max") * 1024);
        let name = format!("raw-shape-{section}");
        expected.push((name, rate, window.0.min(rate), window.1.max(rate)));
    }
    let lines: Vec<(String, u128, u128, u128)> = judged
        .lines()
        .iter()
        .map(|line| {
            (
                line.name().to_owned(),
                line.value(),
                line.low(),
                line.high(),
            )
        })
        .collect();
    assert_eq!(lines, expected);
    let notes = [
        "job read-rate-0 on \"stand-in-0\": 42408535 bytes a second",
        "job write-rate-0 on \"stand-in-0\": 18020763 bytes a second",
    ];
    assert_eq!(judged.notes(), notes);
    let three = Devices::read(b"stand-in-0\nstand-in\\:1\nthird\n").expect("three names read");
    let mut tripled = picked(SHAPED, &[0, 1, 1, 2, 3, 3, 4, 5, 5]);
    for section in ["prefill", "read-rate", "write-rate"] {
        let second = format!("\"jobname\" : \"{section}-1\"");
        let third = format!("\"jobname\" : \"{section}-2\"");
        tripled = nth(&tripled, &second, 1, &third);
        let named = "\"filename\" : \"stand-in\\\\:1\"";
        let renamed = "\"filename\" : \"third\"";
        tripled = within(&tripled, &format!("{section}-2"), named, renamed);
    }
    let mut tripled = moved(&tripled, "read-rate-2", "read", 5000, 5000 * 8192);
    tripled = moved(&tripled, "write-rate-1", "write", 2190, 2190 * 8192);
    tripled = moved(&tripled, "write-rate-2", "write", 2100, 2100 * 8192);
    for (job, side, runtime, least, greatest) in [
        ("read-rate-1", "read", 999, 41280, 41760),
        ("read-rate-2", "read", 997, 40100, 40900),
        ("write-rate-1", "write", 998, 17100, 17790),
        ("write-rate-2", "write", 995, 16500, 17900),
    ] {
        tripled = member(&tripled, job, side, "runtime", runtime);
        tripled = member(&tripled, job, side, "bw_min", least);
        tripled = member(&tripled, job, side, "bw_max", greatest);
    }
    let judged = shape_judge(&made(), &shape(), &three, None, tripled.as_bytes()).expect("judged");
    let reported = parse(tripled.as_bytes()).expect("the output of three devices parses");
    let mut notes = Vec::new();
    for (line, (section, side)) in judged
        .lines()
        .iter()
        .zip([("read-rate", "read"), ("write-rate", "write")])
    {
        let (mut value, mut low, mut high) = (0, 0, 0);
        let mut figures = Vec::new();
        for (at, device) in three.names().iter().enumerate() {
            let job = format!("{section}-{at}");
            let own = ["io_bytes", "runtime", "bw_min", "bw_max"]
                .map(|key| field(&reported, &job, side, key));
            let rate = own[0] * 1000 / own[1];
            value += rate;
            low += own[2] * 1024;
            high += own[3] * 1024;
            notes.push(format!("job {job} on {device:?}: {rate} bytes a second"));
            let apart = |other: &[u128; 4]| own.iter().zip(other).all(|(one, two)| one != two);
            assert!(
                figures.iter().all(apart),
                "{job}: {own:?} among {figures:?}"
            );
            figures.push(own);
        }
        assert_eq!(figures.len(), 3, "{section}");
        assert_eq!(
            (line.value(), line.low(), line.high()),
            (value, low.min(value), high.max(value)),
            "{section}"
        );
    }
    assert_eq!(judged.notes(), notes);
    assert_eq!(notes.len(), 6);
    let lines = judged.lines();
    let lines = lines
        .iter()
        .map(|line| (line.value(), line.low(), line.high()));
    let summed = [
        (126018022, 125521920, 127242240),
        (53286843, 52190208, 54706176),
    ];
    assert_eq!(lines.collect::<Vec<(u128, u128, u128)>>(), summed);
    let note = "job read-rate-2 on \"third\": 41083249 bytes a second";
    assert_eq!(judged.notes()[2], note);
    let note = "job write-rate-2 on \"third\": 17289648 bytes a second";
    assert_eq!(judged.notes()[5], note);
}

#[test]
fn the_recorded_output_is_refused_with_each_one_replacement() {
    let digest = format!("\"description\" : \"workload_sha256={}", made().sha256());
    let last = SHAPED
        .find("    {\n      \"jobname\" : \"write-rate-1\"")
        .expect("the last job");
    let end = SHAPED
        .rfind("\n  ],\n  \"disk_util\"")
        .expect("the end of the jobs");
    let cut = format!(
        "{}{}",
        SHAPED[..last].trim_end().trim_end_matches(','),
        &SHAPED[end..]
    );
    let global = "\"global options\" : {\n    \"size\"";
    let named = "\"global options\" : {\n    \"filename\" : \"stand-in-0\",\n    \"size\"";
    let merged = whole(SHAPED, "read-rate-0", "groupid", 0);
    let merged = whole(&merged, "read-rate-1", "groupid", 0);
    let inflated = latency(SHAPED, "read-rate-0", "read", "N", 10000);
    let inflated = latency(&inflated, "read-rate-0", "read", "max", 1_000_000_000);
    let inflated = whole(&inflated, "read-rate-0", "job_runtime", 2000);
    let inflated = member(&inflated, "read-rate-0", "read", "runtime", 2000);
    let at = SHAPED
        .find("\"jobname\" : \"read-rate-1\"")
        .expect("the job");
    let pair = "\"direct\" : \"1\",\n        \"allow_file_create\" : \"0\",";
    let swapped = "\"allow_file_create\" : \"0\",\n        \"direct\" : \"1\",";
    let reordered = format!(
        "{}{}",
        &SHAPED[..at],
        SHAPED[at..].replacen(pair, swapped, 1)
    );
    let cases = [
        (
            nth(SHAPED, "\"bs\" : \"8192\"", 1, "\"bs\" : \"16384\""),
            Refusal::Options("read-rate-1".to_owned(), Unlike::default()),
        ),
        (
            nth(SHAPED, "\"bs\" : \"1048576\"", 1, "\"bs\" : \"8192\""),
            Refusal::Options("prefill-1".to_owned(), Unlike::default()),
        ),
        (
            nth(SHAPED, "\"iodepth\" : \"2\"", 1, "\"iodepth\" : \"3\""),
            Refusal::Options("write-rate-1".to_owned(), Unlike::default()),
        ),
        (
            nth(SHAPED, "\"iodepth\" : \"3\"", 0, "\"iodepth\" : \"5\""),
            Refusal::Options("read-rate-0".to_owned(), Unlike::default()),
        ),
        (
            nth(
                SHAPED,
                "\"filename\" : \"stand-in-0\"",
                1,
                "\"filename\" : \"stand-in-2\"",
            ),
            Refusal::Options("read-rate-0".to_owned(), Unlike::default()),
        ),
        (
            nth(
                SHAPED,
                "\"filename\" : \"stand-in\\\\:1\"",
                2,
                "\"filename\" : \"stand-in-0\"",
            ),
            Refusal::Options("write-rate-1".to_owned(), Unlike::default()),
        ),
        (
            nth(SHAPED, &digest, 3, &digest.replace("=3", "=4")),
            Refusal::Options("read-rate-1".to_owned(), Unlike::default()),
        ),
        (
            nth(SHAPED, "shape_sha256=e", 0, "shape_sha256=f"),
            Refusal::Options("prefill-0".to_owned(), Unlike::default()),
        ),
        (
            nth(SHAPED, "\"stonewall\" : \"1\",\n", 2, ""),
            Refusal::Options("write-rate-0".to_owned(), Unlike::default()),
        ),
        (cut, Refusal::Jobs(5, 6)),
        (
            nth(
                SHAPED,
                "\"jobname\" : \"read-rate-1\"",
                0,
                "\"jobname\" : \"read-rate-9\"",
            ),
            Refusal::Name(3),
        ),
        (
            nth(SHAPED, "\"error\" : 0", 4, "\"error\" : 5"),
            Refusal::Error("write-rate-0".to_owned()),
        ),
        (
            moved(SHAPED, "prefill-1", "write", 1023, 1023 * MIB),
            Refusal::Prefill("prefill-1".to_owned(), 1023 * MIB),
        ),
        (
            SHAPED.replacen(global, named, 1),
            Refusal::Global("filename".to_owned()),
        ),
        (
            moved(SHAPED, "prefill-0", "write", 1023, 1023 * MIB),
            Refusal::Prefill("prefill-0".to_owned(), 1023 * MIB),
        ),
        (
            member(SHAPED, "write-rate-1", "write", "bw_samples", 0),
            Refusal::Windows("write-rate-1".to_owned()),
        ),
        (
            member(SHAPED, "read-rate-1", "read", "bw_min", 41761),
            Refusal::Bandwidth("read-rate-1".to_owned()),
        ),
        (
            whole(SHAPED, "read-rate-1", "job_runtime", 998),
            Refusal::Short("read-rate-1".to_owned()),
        ),
        (
            member(SHAPED, "write-rate-1", "read", "total_ios", 1),
            Refusal::Idle("write-rate-1".to_owned()),
        ),
        (
            whole(SHAPED, "read-rate-1", "groupid", 2),
            Refusal::Group("read-rate-1".to_owned(), 2, 1),
        ),
        (merged, Refusal::Group("read-rate-0".to_owned(), 0, 1)),
        (
            whole(SHAPED, "prefill-1", "groupid", 1),
            Refusal::Group("prefill-1".to_owned(), 1, 0),
        ),
        (
            latency(SHAPED, "read-rate-0", "read", "N", 10000),
            Refusal::Samples("read-rate-0".to_owned()),
        ),
        (inflated, Refusal::Samples("read-rate-0".to_owned())),
        (
            latency(SHAPED, "prefill-1", "write", "N", 1),
            Refusal::Samples("prefill-1".to_owned()),
        ),
        (
            latency(SHAPED, "write-rate-1", "write", "N", 1),
            Refusal::Samples("write-rate-1".to_owned()),
        ),
        (
            reordered,
            Refusal::Options("read-rate-1".to_owned(), Unlike::default()),
        ),
        (picked(SHAPED, &[1, 0, 2, 3, 4, 5]), Refusal::Name(0)),
        (
            nth(SHAPED, "\"groupid\" : 1", 1, "\"groupid\" : \"1\""),
            Refusal::Shape("output.jobs[3].groupid".to_owned()),
        ),
        (
            nth(SHAPED, "\"groupid\" : 1,\n", 1, ""),
            Refusal::Shape("output.jobs[3].groupid".to_owned()),
        ),
    ];
    for (at, (output, refusal)) in cases.into_iter().enumerate() {
        assert_ne!(output, SHAPED, "case {at}");
        assert_eq!(shape_refused(&output), refusal, "case {at}");
    }
    let held = latency(SHAPED, "read-rate-0", "read", "max", 1_000_000_000);
    let held = whole(&held, "read-rate-0", "job_runtime", 2000);
    let held = member(&held, "read-rate-0", "read", "runtime", 2000);
    let refusal = shape_refused(&held);
    assert!(
        matches!(&refusal, Refusal::Longest(job, "read", ..) if job == "read-rate-0"),
        "{refusal:?}"
    );
}

#[test]
fn an_output_of_another_workload_shape_or_devices_file_fails_at_a_job_s_options() {
    let judged = |workload: &Workload, shape: &Shape, devices: &Devices| {
        shape_judge(workload, shape, devices, None, SHAPED.as_bytes())
    };
    let options = |job: &str| Err(Refusal::Options(job.to_owned(), Unlike::default()));
    let other = workload_with(&[("\"kind\": \"made\"", "\"kind\": \"other\"")]);
    assert_eq!(judged(&other, &shape(), &devices()), options("prefill-0"));
    let wider = shape_of("\"read_ops\": 8", "\"read_ops\": 9");
    assert_eq!(judged(&made(), &wider, &devices()), options("prefill-0"));
    let swapped = Devices::read(b"stand-in\\:1\nstand-in-0\n").expect("the names read");
    assert_eq!(judged(&made(), &shape(), &swapped), options("prefill-0"));
    let renamed = Devices::read(b"stand-in-0\nstand-in\\:2\n").expect("the names read");
    assert_eq!(judged(&made(), &shape(), &renamed), options("prefill-1"));
    let three = Devices::read(b"stand-in-0\nstand-in\\:1\n/dev/c\n").expect("the names read");
    assert_eq!(judged(&made(), &shape(), &three), Err(Refusal::Jobs(6, 9)));
    assert!(judged(&made(), &shape(), &devices()).is_ok());
    let nine = workload_with(&[("\"saturation_s\": 1", "\"saturation_s\": 9")]);
    let longer = SHAPED
        .replace(made().sha256(), nine.sha256())
        .replace("\"runtime\" : \"1\"", "\"runtime\" : \"9\"")
        .replace("\"bwavgtime\" : \"100\"", "\"bwavgtime\" : \"900\"");
    let refusal = shape_judge(&nine, &shape(), &devices(), None, longer.as_bytes());
    assert_eq!(refusal, Err(Refusal::Short("read-rate-0".to_owned())));
    let refusal = shape_judge(&made(), &shape(), &devices(), None, longer.as_bytes());
    assert_eq!(refusal, options("prefill-0"));
    let desc = desc_at(SHAPED, "read-rate-1");
    let mut restamped = SHAPED.to_owned();
    restamped.replace_range(desc.start..desc.start, "0");
    let refusal = shape_judge(&made(), &shape(), &devices(), None, restamped.as_bytes());
    assert_eq!(refusal, options("read-rate-1"), "a desc of another text");
    let mut longer = SHAPED.to_owned();
    longer.replace_range(desc.end..desc.end, "0");
    let refusal = shape_judge(&made(), &shape(), &devices(), None, longer.as_bytes());
    assert_eq!(
        refusal,
        options("read-rate-1"),
        "a desc with one more digit"
    );
    let others = redigested(SHAPED, desc);
    let digests: Vec<&str> = others.iter().map(|(_, digest)| *digest).collect();
    assert_eq!(digests, ["workload_sha256", "shape_sha256"]);
    for (other, digest) in others {
        let refusal = shape_judge(&made(), &shape(), &devices(), None, other.as_bytes());
        assert_eq!(refusal, options("read-rate-1"), "another {digest}");
    }
}

fn redigested(output: &str, desc: std::ops::Range<usize>) -> Vec<(String, &'static str)> {
    let mut others = Vec::new();
    for digest in ["workload_sha256", "shape_sha256"] {
        let Some(at) = output[desc.clone()].find(&format!("{digest}=")) else {
            continue;
        };
        let digit = desc.start + at + digest.len() + 1;
        let swap = match &output[digit..digit + 1] {
            "0" => "1",
            _ => "0",
        };
        let mut other = output.to_owned();
        other.replace_range(digit..digit + 1, swap);
        others.push((other, digest));
    }
    assert!(!others.is_empty(), "the desc holds a digest to replace");
    others
}

fn near(text: &str) -> Vec<String> {
    let others = [
        format!("{text}0"),
        format!("{text} "),
        format!(" {text}"),
        text.to_uppercase(),
    ];
    others.into_iter().filter(|other| other != text).collect()
}

#[test]
fn an_output_of_another_release_other_global_options_or_more_jobs_is_refused_at_a_shape() {
    let size = "\"global options\" : {\n    \"size\" : \"1073741824\"\n  }";
    assert_eq!(SHAPED.matches(size).count(), 1);
    let global = |members: &str| {
        let options = format!("\"global options\" : {{{members}\n  }}");
        SHAPED.replacen(size, &options, 1)
    };
    let release = |text: &str| {
        let version = format!("\"fio version\" : \"{text}\"");
        SHAPED.replacen("\"fio version\" : \"fio-3.32\"", &version, 1)
    };
    let cases = [
        (release("fio-3.33"), Refusal::Release("fio-3.33".to_owned())),
        (
            release("fio-3.32-1"),
            Refusal::Release("fio-3.32-1".to_owned()),
        ),
        (global(""), Refusal::Size),
        (global("\n    \"size\" : \"1073741825\""), Refusal::Size),
        (global("\n    \"size\" : 1073741824"), Refusal::Size),
        (global("\n    \"size\" : \"01073741824\""), Refusal::Size),
        (global("\n    \"size\" : \"+1073741824\""), Refusal::Size),
        (global("\n    \"size\" : \"1g\""), Refusal::Size),
        (
            global("\n    \"size\" : \"1073741824\",\n    \"direct\" : \"1\""),
            Refusal::Global("direct".to_owned()),
        ),
        (
            global("\n    \"bs\" : \"8192\",\n    \"size\" : \"1073741824\""),
            Refusal::Global("bs".to_owned()),
        ),
        (picked(SHAPED, &[0, 1, 2, 3, 4, 5, 5]), Refusal::Jobs(7, 6)),
        (picked(SHAPED, &[0, 1, 2, 3, 4, 5, 0]), Refusal::Jobs(7, 6)),
    ];
    for (at, (output, refusal)) in cases.into_iter().enumerate() {
        assert_ne!(output, SHAPED, "case {at}");
        assert_eq!(shape_refused(&output), refusal, "case {at}");
    }
    for other in near("fio-3.32") {
        assert_eq!(shape_refused(&release(&other)), Refusal::Release(other));
    }
    for other in near("1073741824") {
        let output = global(&format!("\n    \"size\" : \"{other}\""));
        assert_eq!(shape_refused(&output), Refusal::Size, "{other:?}");
    }
}

const SHAPED_JOBS: [&str; 6] = [
    "prefill-0",
    "prefill-1",
    "read-rate-0",
    "read-rate-1",
    "write-rate-0",
    "write-rate-1",
];

#[test]
fn every_job_of_the_recorded_output_is_held_to_each_option_of_the_derivation() {
    let expected = shape_jobs(&made(), &shape(), &devices());
    let names: Vec<&str> = expected.iter().map(|job| job.name()).collect();
    assert_eq!(names, SHAPED_JOBS);
    let mut held = 0;
    for job in &expected {
        let name = job.name();
        let refused = |output: String, what: &str| {
            assert_ne!(output, SHAPED, "{name}: {what}");
            let refusal = shape_refused(&output);
            assert_eq!(
                refusal,
                Refusal::Options(name.to_owned(), Unlike::default()),
                "{name}: {what}"
            );
        };
        let escaped = |value: &str| value.replace('\\', "\\\\");
        let lines: Vec<String> = job
            .options()
            .iter()
            .map(|(key, value)| format!("\"{key}\" : \"{}\"", escaped(value)))
            .collect();
        for (at, (line, (key, value))) in lines.iter().zip(job.options()).enumerate() {
            let value = escaped(value);
            for other in near(&value) {
                let other = format!("\"{key}\" : \"{other}\"");
                refused(within(SHAPED, name, line, &other), &other);
            }
            for other in near(key) {
                let renamed = format!("\"{other}\" : \"{value}\"");
                refused(within(SHAPED, name, line, &renamed), &renamed);
            }
            let Some(next) = lines.get(at + 1) else {
                let absent = format!(",\n        {line}");
                refused(within(SHAPED, name, &absent, ""), "the last option absent");
                let more = format!("{line},\n        \"thread\" : \"1\"");
                refused(
                    within(SHAPED, name, line, &more),
                    "an option behind the last",
                );
                held += 1;
                continue;
            };
            let absent = format!("{line},\n        ");
            refused(within(SHAPED, name, &absent, ""), &format!("{key} absent"));
            let pair = format!("{line},\n        {next}");
            let swapped = format!("{next},\n        {line}");
            refused(
                within(SHAPED, name, &pair, &swapped),
                &format!("{key} behind the next"),
            );
            held += 1;
        }
    }
    assert_eq!(held, 12 + 11 + 17 + 16 + 16 + 15);
}

#[test]
fn every_job_of_the_recorded_output_is_held_to_its_name_error_group_sides_and_bytes() {
    let root = parse(SHAPED.as_bytes()).expect("the output parses");
    for (at, job) in SHAPED_JOBS.into_iter().enumerate() {
        let name = || job.to_owned();
        let driven = if job.starts_with("read") {
            "read"
        } else {
            "write"
        };
        let refused = |output: String| {
            assert_ne!(output, SHAPED, "{job}");
            shape_refused(&output)
        };
        let named = format!("\"jobname\" : \"{job}\"");
        for other in near(job) {
            let renamed = format!("\"jobname\" : \"{other}\"");
            assert_eq!(refused(nth(SHAPED, &named, 0, &renamed)), Refusal::Name(at));
        }
        let group = at / 2;
        let requests = field(&root, job, driven, "total_ios");
        let bytes = field(&root, job, driven, "io_bytes");
        for more in [1, 1 << 8, 1 << 16, 1 << 32] {
            let failed = nth(SHAPED, "\"error\" : 0", at, &format!("\"error\" : {more}"));
            assert_eq!(refused(failed), Refusal::Error(name()), "{more}");
            let other = group as u128 + more;
            assert_eq!(
                refused(whole(SHAPED, job, "groupid", other)),
                Refusal::Group(name(), other, group)
            );
            for side in ["read", "write", "trim"] {
                for key in ["short_ios", "drop_ios"] {
                    assert_eq!(
                        refused(member(SHAPED, job, side, key, more)),
                        Refusal::Partial(name(), side, key)
                    );
                }
                if side == driven {
                    let counted = latency(SHAPED, job, side, "N", requests + more);
                    assert_eq!(refused(counted), Refusal::Samples(name()), "{more}");
                    continue;
                }
                for output in [
                    member(SHAPED, job, side, "total_ios", more),
                    member(SHAPED, job, side, "io_bytes", more),
                    latency(SHAPED, job, side, "N", more),
                ] {
                    assert_eq!(refused(output), Refusal::Idle(name()), "{job} {side}");
                }
            }
            for output in [
                member(SHAPED, job, "sync", "total_ios", more),
                latency(SHAPED, job, "sync", "N", more),
            ] {
                assert_eq!(refused(output), Refusal::Idle(name()), "{job} sync");
            }
        }
        if at >= 2 {
            for more in [4096, 1 << 32] {
                let output = member(SHAPED, job, driven, "io_bytes", bytes + more);
                assert_eq!(
                    refused(output),
                    Refusal::Counts(name(), bytes + more, requests)
                );
            }
            continue;
        }
        assert_eq!((requests, bytes), (1024, 1024 * MIB), "{job}");
        for wrote in [1023, 1025, 1024 + (1 << 12), 1024 + (1 << 22)] {
            let output = moved(SHAPED, job, "write", wrote, wrote * MIB);
            assert_eq!(refused(output), Refusal::Prefill(name(), wrote * MIB));
        }
        let fewer = moved(SHAPED, job, "write", 1023, bytes);
        assert_eq!(refused(fewer), Refusal::Counts(name(), bytes, 1023));
    }
    let one = Devices::read(b"stand-in-0\n").expect("one name reads");
    let alone = picked(SHAPED, &[0, 2, 4]);
    for (group, job) in ["prefill-0", "read-rate-0", "write-rate-0"]
        .into_iter()
        .enumerate()
    {
        let other = group as u128 + 1;
        let regrouped = whole(&alone, job, "groupid", other);
        assert_eq!(
            shape_judge(&made(), &shape(), &one, None, regrouped.as_bytes()),
            Err(Refusal::Group(job.to_owned(), other, group))
        );
    }
    let high = whole(SHAPED, "read-rate-0", "groupid", (1 << 32) + 1);
    let text = "job read-rate-0: groupid is 4294967297 and its section's index is 1";
    assert_eq!(shape_refused(&high).to_string(), text);
}

#[test]
fn a_missing_or_mistyped_member_that_the_shape_judge_reads_is_refused_with_its_path() {
    let mut cases = Vec::new();
    for (at, job) in SHAPED_JOBS.into_iter().enumerate() {
        let path = format!("output.jobs[{at}]");
        for key in ["error", "groupid"] {
            let marked = whole(SHAPED, job, key, MARK);
            cases.push((marked, format!("{path}.{key}"), key));
        }
        for side in ["read", "write", "trim"] {
            for key in ["short_ios", "drop_ios", "total_ios", "io_bytes"] {
                let marked = member(SHAPED, job, side, key, MARK);
                cases.push((marked, format!("{path}.{side}.{key}"), key));
            }
            let marked = latency(SHAPED, job, side, "N", MARK);
            cases.push((marked, format!("{path}.{side}.lat_ns.N"), "N"));
        }
        let marked = member(SHAPED, job, "sync", "total_ios", MARK);
        cases.push((marked, format!("{path}.sync.total_ios"), "total_ios"));
        let marked = latency(SHAPED, job, "sync", "N", MARK);
        cases.push((marked, format!("{path}.sync.lat_ns.N"), "N"));
        if at < 2 {
            continue;
        }
        let side = if job.starts_with("read") {
            "read"
        } else {
            "write"
        };
        let marked = whole(SHAPED, job, "job_runtime", MARK);
        cases.push((marked, format!("{path}.job_runtime"), "job_runtime"));
        for key in ["runtime", "bw_min", "bw_max", "bw_samples"] {
            let marked = member(SHAPED, job, side, key, MARK);
            cases.push((marked, format!("{path}.{side}.{key}"), key));
        }
        for key in ["max", "min", "mean"] {
            let marked = latency(SHAPED, job, side, key, MARK);
            cases.push((marked, format!("{path}.{side}.lat_ns.{key}"), key));
        }
    }
    assert_eq!(cases.len(), 6 * 19 + 4 * 8);
    for (marked, path, key) in cases {
        for output in unshaped(&marked, key) {
            assert_eq!(
                shape_judge(&made(), &shape(), &devices(), None, output.as_bytes()),
                Err(Refusal::Shape(path.clone())),
                "{path}"
            );
        }
    }
    for (at, job) in SHAPED_JOBS.into_iter().enumerate() {
        let named = format!("      \"jobname\" : \"{job}\",\n");
        assert_eq!(SHAPED.matches(&named).count(), 1, "{job} is named once");
        for other in ["", "      \"jobname\" : 7,\n"] {
            let output = SHAPED.replacen(&named, other, 1);
            assert_eq!(
                shape_judge(&made(), &shape(), &devices(), None, output.as_bytes()),
                Err(Refusal::Shape(format!("output.jobs[{at}].jobname"))),
                "{job}: {other:?}"
            );
        }
    }
}

#[test]
fn every_timed_job_of_the_recorded_output_is_held_to_the_run_time_bounds_and_its_windows() {
    let root = parse(SHAPED.as_bytes()).expect("the output parses");
    let mut bounds = Vec::new();
    for job in &SHAPED_JOBS[2..] {
        let name = || (*job).to_owned();
        let driven = if job.starts_with("read") {
            "read"
        } else {
            "write"
        };
        let refused = |output: String| {
            assert_ne!(output, SHAPED, "{job}");
            shape_refused(&output)
        };
        let stopped = member(SHAPED, job, driven, "runtime", 0);
        assert_eq!(refused(stopped), Refusal::Runtime(name()));
        let short = whole(SHAPED, job, "job_runtime", 998);
        assert_eq!(refused(short), Refusal::Short(name()));
        let level = whole(SHAPED, job, "job_runtime", 1000);
        let above = member(&level, job, driven, "runtime", 1002);
        assert_eq!(refused(above), Refusal::Overrun(name()));
        let below = member(&level, job, driven, "runtime", 989);
        assert_eq!(refused(below), Refusal::Behind(name()));
        let late = whole(SHAPED, job, "job_runtime", 2000);
        let late = member(&late, job, driven, "runtime", 2000);
        assert_eq!(refused(late), Refusal::Overtime(name()));
        let longest = &SHAPED[figure(SHAPED, job, driven, "max")];
        let longest = longest.parse::<u128>().expect("a longest sample");
        let bound = (1_000_000_000 + 10_000_000 + longest) / 1_000_000;
        let last = whole(SHAPED, job, "job_runtime", bound);
        let last = member(&last, job, driven, "runtime", bound - 10);
        let judged = shape_judge(&made(), &shape(), &devices(), None, last.as_bytes());
        assert!(judged.is_ok(), "{job} at {bound} ms: {judged:?}");
        let past = whole(SHAPED, job, "job_runtime", bound + 1);
        let past = member(&past, job, driven, "runtime", bound - 9);
        assert_eq!(refused(past), Refusal::Overtime(name()), "{bound} ms");
        bounds.push(bound);
        let none = moved(SHAPED, job, driven, 0, 0);
        assert_eq!(refused(none), Refusal::NoBytes(name()));
        let unsampled = member(SHAPED, job, driven, "bw_samples", 0);
        assert_eq!(refused(unsampled), Refusal::Windows(name()));
        let most = field(&root, job, driven, "bw_max");
        let reversed = member(SHAPED, job, driven, "bw_min", most + 1);
        assert_eq!(refused(reversed), Refusal::Bandwidth(name()));
        let refusal = refused(latency(SHAPED, job, driven, "max", 1_000_000_000));
        assert!(
            matches!(&refusal, Refusal::Longest(found, side, ..) if found == job && *side == driven),
            "{refusal:?}"
        );
    }
    assert_eq!(bounds, [1010, 1011, 1011, 1012]);
}

#[test]
fn the_present_mode_judges_an_output_whose_groupid_is_absent_or_mistyped_as_the_made_one() {
    let made_lines = judge(&made(), OUTPUT.as_bytes()).expect("the output is judged");
    let mut absent = OUTPUT.to_owned();
    let mut mistyped = OUTPUT.to_owned();
    let mut wrong = OUTPUT.to_owned();
    for group in 0..6 {
        let member = format!("      \"groupid\" : {group},\n");
        assert_eq!(OUTPUT.matches(&member).count(), 1, "{member}");
        absent = absent.replacen(&member, "", 1);
        let text = format!("      \"groupid\" : \"{group}\",\n");
        mistyped = mistyped.replacen(&member, &text, 1);
        let other = format!("      \"groupid\" : {},\n", group + 7);
        wrong = wrong.replacen(&member, &other, 1);
    }
    assert!(!absent.contains("groupid"), "{absent}");
    assert_eq!(mistyped.matches("\"groupid\" : \"").count(), 6);
    for group in 7..13 {
        let other = format!("      \"groupid\" : {group},\n");
        assert_eq!(wrong.matches(&other).count(), 1, "{other}");
    }
    for output in [absent, mistyped, wrong] {
        let judged = judge(&made(), output.as_bytes());
        assert_eq!(judged.as_ref(), Ok(&made_lines));
    }
}
