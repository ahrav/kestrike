use super::*;

const RECORDED: &str = include_str!("rung_recorded.json");

fn job(load: Load) -> Job {
    Job {
        name: "drive-0-4096".to_owned(),
        word: "rung.img".to_owned(),
        load,
        blocks: vec![("bs", "4096".to_owned())],
        depth: 4,
        queues: 2,
        region: 33_554_432,
        timed: Some((1, 1)),
        rates: None,
        cpus: vec![20, 21],
    }
}

fn made(job: &Job) -> String {
    let stated = job.options().into_iter();
    let stated: Vec<String> = stated
        .map(|(key, value)| format!("{key:?}: {value:?}"))
        .collect();
    let sides = SIDES
        .into_iter()
        .zip(job.load.percents())
        .map(|(name, share)| {
            let count = if share > 0 { 1000 } else { 0 };
            format!(
                "\"{name}\": {{\"total_ios\": {count}, \"io_bytes\": {}, \"runtime\": {count}, \
             \"short_ios\": 0, \"drop_ios\": 0, \"lat_ns\": {{\"N\": {count}, \
             \"bins\": {{\"700\": {}, \"90\": {count}}}}}}}",
                count * 4096,
                0
            )
        });
    format!(
        "{{\"fio version\": \"fio-3.32\", \"jobs\": [{{\"groupid\": 0, \"error\": 0, \
         \"job options\": {{{}}}, {}, \"job_runtime\": 2000, \"usr_cpu\": 1.5, \"sys_cpu\": 2.25, \
         \"iodepth_level\": {{\"1\": 100.0}}}}]}}",
        stated.join(", "),
        sides.collect::<Vec<_>>().join(", ")
    )
}

#[test]
fn a_recorded_mixed_output_reads_to_fio_s_own_percentiles_and_rates() {
    let read = groups(RECORDED.as_bytes(), &[job(Load::Mixed)]).expect("fio's own output");
    let [group] = &read[..] else {
        panic!("one group: {read:?}");
    };
    // The test uses fio's recorded percentiles as its reference values.
    let figures = |side: &Side| [50, 90, 99].map(|percent| side.percentile_ns(percent));
    let [read, write, _] = &group.sides;
    assert_eq!(figures(read), [1_318_912, 1_433_600, 1_548_288].map(Some));
    assert_eq!(figures(write), [1_630_208, 1_728_512, 1_794_048].map(Some));
    assert_eq!((read.requests_per_s, write.requests_per_s), (5_676, 319));
    assert_eq!(format!("{:.6}", group.processor_percent), "0.899550");
    assert_eq!(group.depth_levels.len(), 7);
}

#[test]
fn an_output_that_is_not_the_job_s_is_refused_by_name() {
    let mixed = job(Load::Mixed);
    let text = made(&mixed);
    groups(text.as_bytes(), std::slice::from_ref(&mixed)).expect("the made output reads");
    let write = text.find("\"write\"").expect("a write side");
    let (ahead, behind) = text.split_at(write);
    let writes = |from: &str, to: &str| format!("{ahead}{}", behind.replacen(from, to, 1));
    let cases = [
        (
            text.replace("fio-3.32", "fio-3.33"),
            "the release is Text(\"fio-3.33\")",
        ),
        (
            text.replace("\"error\": 0", "\"error\": 5"),
            "it ended with error 5",
        ),
        (
            text.replace("\"groupid\": 0", "\"groupid\": 1"),
            "error 0 in group 1",
        ),
        (
            text.replace("\"iodepth\": \"4\"", "\"iodepth\": \"8\""),
            "states the option",
        ),
        (
            text.replace("\"rwmixread\": \"95\", ", ""),
            "states the option",
        ),
        (
            text.replace("\"runtime\": \"1\"", "\"runtime\": \"1\", \"sync\": \"1\""),
            "the option",
        ),
        (
            writes("\"N\": 1000", "\"N\": 0"),
            "its write side completed no request",
        ),
        (
            writes("\"total_ios\": 1000", "\"total_ios\": 0"),
            "its write side completed no",
        ),
        (
            writes("\"short_ios\": 0", "\"short_ios\": 1"),
            "a short or a dropped request",
        ),
        (
            writes("\"runtime\": 1000", "\"runtime\": 989"),
            "ran 989 ms of the 1 s asked",
        ),
        (
            text.replace("\"job_runtime\": 2000", "\"job_runtime\": 1900"),
            "ran 950 ms",
        ),
        (
            writes("\"90\": 1000", "\"90\": 999"),
            "holds 999 of 1000 requests in its bins",
        ),
        (format!("{text} trailing"), "bytes behind the value"),
        (format!("another notice\n{text}"), "the output: "),
        (
            text.replace("\"trim\": {\"total_ios\": 0", "\"trim\": {\"total_ios\": 3"),
            "its trim",
        ),
    ];
    for (output, cause) in cases {
        assert_ne!(output, text, "{cause}: the case changes the output");
        let refusal = groups(output.as_bytes(), std::slice::from_ref(&mixed)).expect_err(cause);
        assert!(refusal.contains(cause), "{cause}: {refusal}");
    }
    let two = groups(text.as_bytes(), &[mixed.clone(), mixed]).expect_err("one entry for two");
    assert_eq!(two, "the output holds no list of 2 groups");
}

#[test]
fn counts_at_issue_and_at_completion_differ_by_the_requests_in_flight_at_most() {
    let read = job(Load::Read);
    let issued = |count: u64| {
        let text = made(&read).replace("\"total_ios\": 1000", &format!("\"total_ios\": {count}"));
        groups(text.as_bytes(), std::slice::from_ref(&read)).map(drop)
    };
    assert_eq!(issued(1000 - 8), Ok(()));
    let refusal = issued(1000 - 9).expect_err("one more than two queues of depth 4 hold");
    assert!(
        refusal.contains("differ by 9, above its 8 in flight"),
        "{refusal}"
    );
}

#[test]
fn a_pass_moves_each_whole_block_of_its_region() {
    let pass = Job {
        timed: None,
        region: 4096 * 1000 + 512,
        ..job(Load::Write)
    };
    let text = made(&pass);
    groups(text.as_bytes(), std::slice::from_ref(&pass)).expect("a whole pass");
    let short = text.replace(&(4096 * 1000).to_string(), &(4096 * 999).to_string());
    let refusal = groups(short.as_bytes(), &[pass]).expect_err("a pass short of a block");
    assert!(refusal.contains("and not its whole region"), "{refusal}");
}

#[test]
fn a_rate_of_the_mix_is_paced_on_each_side() {
    let paced = Job {
        rates: Some([95, 5, 0]),
        ..job(Load::Mixed)
    };
    let last = paced.arguments().last();
    assert_eq!(last.as_deref(), Some("--rate_iops=95,5"));
}

const SPDK_RECORDED: &str = include_str!("rung_spdk_recorded.json");

#[test]
fn a_recorded_output_of_spdk_s_engine_reads_to_its_queues_and_fio_s_own_percentiles() {
    let bound = Job {
        name: "read".to_owned(),
        word: "trtype=PCIe traddr=0000.31.00.0 ns=1".to_owned(),
        depth: 32,
        region: 8_589_934_592,
        timed: Some((2, 10)),
        cpus: vec![2, 3],
        ..job(Load::Read)
    };
    let jobs = std::slice::from_ref(&bound);
    let engine = Engine::Spdk { memory_mib: 1024 };
    let read = groups_on(engine, SPDK_RECORDED.as_bytes(), jobs).expect("fio's own output");
    assert_eq!(read[0].queue_ids, [1, 2]);
    let figures = [50, 90, 99].map(|percent| read[0].sides[0].percentile_ns(percent));
    assert_eq!(figures, [115_200, 130_560, 138_240].map(Some));
    assert_eq!(read[0].sides[0].requests_per_s, 568_626);
    let refused = |engine, output: &str| {
        groups_on(engine, output.as_bytes(), jobs).expect_err("another run's output")
    };
    let one = SPDK_RECORDED.split_once('\n').expect("a line").1;
    assert_eq!(
        refused(engine, one),
        "read: the engine names the queues [2] for its 2"
    );
    let other = Engine::Spdk { memory_mib: 1025 };
    assert!(refused(other, SPDK_RECORDED).contains("\"mem_size_mb\""));
    assert!(refused(Engine::Libaio, SPDK_RECORDED).starts_with("the output: "));
}
