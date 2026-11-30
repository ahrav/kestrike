use super::{Refusal, byte_rate, fit, job_file, jobs, judge, rounded, split};
use crate::measure::workload::Workload;

const WORKLOAD: &str = include_str!("../../tests/measure/workload.json");
const OUTPUT: &str = include_str!("../../tests/measure/fio.json");

fn workload_with(changes: &[(&str, &str)]) -> Workload {
    let mut text = WORKLOAD.to_owned();
    for (from, to) in changes {
        assert_eq!(text.matches(from).count(), 1, "{from} stands once");
        text = text.replacen(from, to, 1);
    }
    Workload::read(text.as_bytes()).expect("the changed workload reads")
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
    let made = jobs(&made());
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
    let none = jobs(&workload_with(&[
        ("\"miss_share\": 0.25", "\"miss_share\": 0"),
        ("[0, 1]", "[1, 0]"),
    ]));
    assert_eq!(find(&none, "write", "rate").as_deref(), Some("4096"));
    assert_eq!(find(&none, "read-large", "rate_iops").as_deref(), Some("1"));
    let flushed = jobs(&workload_with(&[(
        "\"raw_flush\": false",
        "\"raw_flush\": true",
    )]));
    for name in ["write", "write-rate"] {
        assert_eq!(find(&flushed, name, "fsync").as_deref(), Some("1"));
        assert_eq!(find(&flushed, name, "end_fsync").as_deref(), Some("1"));
        assert_eq!(find(&flushed, name, "iodepth").as_deref(), Some("1"));
        assert_eq!(find(&none, name, "iodepth").as_deref(), Some("2"));
    }
    assert_eq!(find(&flushed, "read", "fsync"), None);
    assert_eq!(find(&flushed, "read", "iodepth").as_deref(), Some("2"));
}

#[test]
fn the_job_file_writes_each_job_as_a_section_of_its_options() {
    let text = job_file(&made()).expect("the made workload fits");
    assert!(text.starts_with("[prefill]\nstonewall=1\ndirect=1\n"));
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
    assert!(unfit(&weights("4096, 1048576", "1000, 1")).contains("class 1 of weight 1"));
    let large = unfit(&weights("4096, 2147483648", "1, 1"));
    assert!(large.contains("a block of 2147483648 bytes"), "{large}");
    let unaligned = unfit(&weights("8192, 12288", "0, 1"));
    assert!(unaligned.contains("writes of 12288 bytes"), "{unaligned}");
    assert_eq!(fit(&weights("8192, 12288", "1, 0")), Ok(()));
    assert_eq!(fit(&weights("8192, 12288", "1, 1")), Ok(()));
    assert_eq!(fit(&weights("4096, 1048576", "0, 1")), Ok(()));
    assert_eq!(fit(&made()), Ok(()));
    let sizes = |count: u64, step: u64| {
        let sizes: Vec<String> = (1..=count).map(|n| (n * step).to_string()).collect();
        sizes.join(", ")
    };
    let ones = |count: usize| vec!["1"; count].join(", ");
    assert_eq!(fit(&weights(&sizes(64, 8192), &ones(64))), Ok(()));
    let floored = format!("8192, {}", sizes(63, 12288));
    let floored = unfit(&weights(&floored, &ones(64)));
    assert!(floored.contains("takes 65 entries"), "{floored}");
}

#[test]
fn a_split_whose_sizes_are_no_multiples_of_the_smallest_starts_with_a_block_of_no_share() {
    let find = |workload: &Workload| {
        let jobs = jobs(workload);
        let read = jobs.iter().find(|job| job.name() == "read").expect("read");
        let option = read.options().iter().find(|(key, _)| *key == "bssplit");
        option.expect("a split").1.clone()
    };
    let mixed = weights("8192, 12288", "1, 1");
    assert_eq!(find(&mixed), "4096/0:8192/50:12288/50");
    let multiples = weights("8192, 16384", "1, 1");
    assert_eq!(find(&multiples), "8192/50:16384/50");
}

#[test]
fn the_made_output_gives_the_seven_raw_lines() {
    let verdict = judge(&made(), OUTPUT.as_bytes()).expect("the output is judged");
    let lines: Vec<String> = verdict
        .lines()
        .iter()
        .map(|line| line.render("made"))
        .collect();
    assert_eq!(
        lines,
        [
            r#"MEASURE {"target": "made.raw-read-p50", "value": 1.581, "low": 1.581, "high": 1.581}"#,
            r#"MEASURE {"target": "made.raw-read-p90", "value": 2.146, "low": 2.146, "high": 2.146}"#,
            r#"MEASURE {"target": "made.raw-read-p99", "value": 2.146, "low": 2.146, "high": 2.146}"#,
            r#"MEASURE {"target": "made.raw-read-large-p99", "value": 1.974, "low": 1.974, "high": 1.974}"#,
            r#"MEASURE {"target": "made.raw-write-p99", "value": 3.883, "low": 3.883, "high": 3.883}"#,
            r#"MEASURE {"target": "made.raw-read-rate", "value": 1046485120, "low": 524288000, "high": 1258291200}"#,
            r#"MEASURE {"target": "made.raw-write-rate", "value": 657847880, "low": 648758272, "high": 671088640}"#,
        ]
    );
    assert!(verdict.notes().is_empty());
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
    assert_eq!(refused(&text), Refusal::Error("write"));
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
    assert_eq!(refused(&cut), Refusal::Jobs(5));
}

#[test]
fn a_job_whose_options_differ_from_the_derivation_is_refused() {
    let changed = nth(
        OUTPUT,
        "\"rate\" : \"3145728\"",
        0,
        "\"rate\" : \"3145729\"",
    );
    assert_eq!(refused(&changed), Refusal::Options("read"));
    let added = nth(
        OUTPUT,
        "\"rw\" : \"write\",",
        1,
        "\"rw\" : \"write\",\n        \"fsync\" : \"1\",",
    );
    assert_eq!(refused(&added), Refusal::Options("write"));
    let device = nth(
        OUTPUT,
        "\"rw\" : \"write\",",
        0,
        "\"rw\" : \"write\",\n        \"filename\" : \"/dev/made\",",
    );
    assert_eq!(refused(&device), Refusal::Options("prefill"));
    let dropped = nth(OUTPUT, ",\n        \"time_based\" : \"1\"", 0, "");
    assert_eq!(refused(&dropped), Refusal::Options("read"));
    let renamed = nth(OUTPUT, "\"iodepth\" : \"2\"", 4, "\"iodepth\" : 2");
    assert_eq!(refused(&renamed), Refusal::Options("write-rate"));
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
        Refusal::Percentile("read-large", "99.000000")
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
    assert_eq!(refused(&text), Refusal::Percentile("write", "99.000000"));
}

#[test]
fn a_rate_job_of_no_runtime_is_refused() {
    let text = nth(OUTPUT, "\"runtime\" : 1001", 0, "\"runtime\" : 0");
    assert_eq!(refused(&text), Refusal::Runtime("write-rate"));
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
}

#[test]
fn a_prefill_that_wrote_less_than_the_span_is_refused() {
    let text = OUTPUT.replacen("\"io_bytes\" : 1073741824", "\"io_bytes\" : 536870912", 1);
    assert_eq!(refused(&text), Refusal::Prefill(536870912));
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
        let jobs = jobs(workload);
        let job = jobs.iter().find(|job| job.name() == name).expect("the job");
        let option = job.options().iter().find(|(option, _)| *option == key);
        option.expect("the option").1.clone()
    };
    let six = workload_with(&[("\"requests_per_second\": 3", "\"requests_per_second\": 6")]);
    assert_eq!(find(&six, "write", "rate"), (2 * 1_048_576).to_string());
    let halves = workload_with(&[("[0, 1]", "[1, 1]")]);
    assert_eq!(find(&halves, "read-large", "rate_iops"), "2");
    assert_eq!(find(&halves, "read", "bssplit"), "4096/50:1048576/50");
}

#[test]
fn an_extra_job_a_percentile_or_a_jobname_of_another_type_is_refused() {
    let start = OUTPUT
        .find("    {\n      \"jobname\" : \"write-rate\"")
        .expect("the last job");
    let end = OUTPUT.rfind("\n  ],").expect("the end of the jobs");
    let last = OUTPUT[start..end].trim_end();
    let extra = format!("{},\n{last}{}", &OUTPUT[..end], &OUTPUT[end..]);
    assert_eq!(refused(&extra), Refusal::Jobs(7));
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
